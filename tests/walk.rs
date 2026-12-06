use std::{
    collections::HashMap,
    ffi::OsStr,
    fs::{self, File, Permissions},
    io::Write,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::{self, Receiver},
    time::Duration,
};

use burl::{
    listing,
    model::{BigFile, Entry, FileId, Kind, Measure, Report, RowId, Size},
    walk::Walk,
};
use tempfile::TempDir;

const MB: usize = 1_000_000;

struct Tree {
    _dir: TempDir,
    root: PathBuf,
}

impl Tree {
    fn new() -> Tree {
        let dir = TempDir::new().unwrap();
        let root = dir.path().canonicalize().unwrap();
        Tree { _dir: dir, root }
    }

    fn path(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    fn dir(&self, path: &str) -> PathBuf {
        let path = self.path(path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn file(&self, path: &str, bytes: usize) -> u64 {
        let path = self.path(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut file = File::create(&path).unwrap();
        file.write_all(&vec![7; bytes]).unwrap();
        file.sync_all().unwrap();
        on_disk(&path)
    }

    fn clone(&self, from: &str, to: &str) {
        let status = Command::new("cp")
            .arg("-c")
            .args([self.path(from), self.path(to)])
            .status();
        assert!(status.unwrap().success());
    }
}

fn on_disk(path: &Path) -> u64 {
    path.symlink_metadata().unwrap().blocks() * 512
}

struct Outcome {
    entries: Vec<(Entry, Option<Measure>)>,
    settled: HashMap<RowId, Measure>,
    total: Measure,
    biggest: Vec<BigFile>,
    finished: Vec<(PathBuf, Size)>,
    other_disks: Vec<PathBuf>,
}

impl Outcome {
    fn of(root: &Path) -> Outcome {
        let (send, reports) = mpsc::channel();
        let _walk = Walk::start(root.to_owned(), move |report| send.send(report).unwrap());
        let Report::Listed(entries) = next(&reports) else {
            panic!("the first report was not the listing");
        };
        let mut outcome = Outcome {
            settled: HashMap::new(),
            total: Measure::Counting(Size::default()),
            biggest: Vec::new(),
            finished: Vec::new(),
            other_disks: Vec::new(),
            entries,
        };
        while let Measure::Counting(_) = outcome.total {
            let Report::Progress {
                rows,
                total,
                biggest,
                finished_below,
                other_disks,
            } = next(&reports)
            else {
                panic!("the directory was listed twice");
            };
            outcome.settled.extend(rows);
            outcome.total = total;
            outcome.biggest = biggest.unwrap_or(outcome.biggest);
            outcome.finished.extend(finished_below);
            outcome.other_disks.extend(other_disks);
        }
        assert!(reports.recv_timeout(Duration::from_secs(10)).is_err());
        outcome
    }

    fn entry(&self, name: &str) -> (RowId, &Entry, Option<Measure>) {
        let index = self
            .entries
            .iter()
            .position(|(entry, _)| entry.name == name)
            .unwrap();
        let (entry, listed) = &self.entries[index];
        (RowId(index as u32), entry, *listed)
    }

    fn row(&self, name: &str) -> Measure {
        let (id, _, listed) = self.entry(name);
        self.settled.get(&id).copied().or(listed).unwrap()
    }

    fn finished(&self, path: &Path) -> Option<Size> {
        let mut found = self.finished.iter().filter(|(other, _)| other == path);
        let size = found.next().map(|(_, size)| *size);
        assert!(found.next().is_none());
        size
    }
}

fn next(reports: &Receiver<Report>) -> Report {
    reports.recv_timeout(Duration::from_secs(60)).unwrap()
}

fn complete(bytes: u64) -> Measure {
    Measure::Final(Size {
        bytes,
        unread_dirs: 0,
    })
}

#[test]
fn a_directory_is_the_sum_of_everything_below_it() {
    let tree = Tree::new();
    let top = tree.file("top", 5000);
    let a = tree.file("a/one", 2 * MB);
    let deep = tree.file("a/b/c/d/two", 3 * MB);
    let small = tree.file("a/small/three", 10);
    tree.dir("empty");

    let outcome = Outcome::of(&tree.root);

    assert_eq!(outcome.total, complete(top + a + deep + small));
    assert_eq!(outcome.row("a"), complete(a + deep + small));
    assert_eq!(outcome.row("empty"), complete(0));
    let (_, entry, listed) = outcome.entry("top");
    assert_eq!((&entry.kind, listed), (&Kind::File, Some(complete(top))));
    assert_eq!(entry.id, FileId::at(&tree.path("top")).unwrap());

    let size = |bytes| {
        Some(Size {
            bytes,
            unread_dirs: 0,
        })
    };
    assert_eq!(outcome.finished(&tree.path("a")), size(a + deep + small));
    assert_eq!(outcome.finished(&tree.path("a/b")), size(deep));
    assert_eq!(outcome.finished(&tree.path("a/b/c/d")), size(deep));
    assert_eq!(outcome.finished(&tree.path("a/small")), None);
    assert_eq!(outcome.finished(&tree.root), None);
}

#[test]
fn an_empty_directory_takes_no_space() {
    let tree = Tree::new();
    let outcome = Outcome::of(&tree.root);
    assert!(outcome.entries.is_empty());
    assert_eq!(outcome.total, complete(0));
}

#[test]
fn a_directory_with_many_entries_is_read_to_its_end() {
    let tree = Tree::new();
    let dir = tree.dir("many");
    for index in 0..5000 {
        File::create(dir.join(format!("a file with a long name {index:0100}"))).unwrap();
    }
    assert_eq!(Outcome::of(&dir).entries.len(), 5000);
}

#[test]
fn hard_links_count_once_in_each_total() {
    let tree = Tree::new();
    let shared = tree.file("a/x/file", 2 * MB);
    let own = tree.file("b/own", 4096);
    tree.dir("a/y");
    for link in ["a/y/link", "b/link", "link"] {
        fs::hard_link(tree.path("a/x/file"), tree.path(link)).unwrap();
    }

    let outcome = Outcome::of(&tree.root);

    assert_eq!(outcome.total, complete(shared + own));
    assert_eq!(outcome.row("a"), complete(shared));
    assert_eq!(outcome.row("b"), complete(shared + own));
    assert_eq!(outcome.row("link"), complete(shared));
    for dir in ["a", "a/x", "a/y"] {
        assert_eq!(
            outcome.finished(&tree.path(dir)).unwrap().bytes,
            shared,
            "{dir}"
        );
    }
}

#[test]
fn clones_count_once_in_each_total() {
    let tree = Tree::new();
    let shared = tree.file("a/x/file", 2 * MB);
    let copied = tree.file("b/copy", 2 * MB);
    tree.dir("a/y");
    tree.clone("a/x/file", "a/y/clone");
    tree.clone("a/y/clone", "b/clone of a clone");
    fs::hard_link(tree.path("a/y/clone"), tree.path("b/link to a clone")).unwrap();

    let outcome = Outcome::of(&tree.root);

    assert_eq!(outcome.row("a"), complete(shared));
    assert_eq!(outcome.row("b"), complete(shared + copied));
    assert_eq!(outcome.total, complete(shared + copied));
}

#[test]
fn an_unreadable_directory_marks_every_total_above_it() {
    let tree = Tree::new();
    let seen = tree.file("a/b/seen", 2 * MB);
    let beside = tree.file("beside/file", 4096);
    let locked = [tree.dir("a/b/locked"), tree.dir("locked row")];
    for dir in &locked {
        fs::set_permissions(dir, Permissions::from_mode(0o000)).unwrap();
    }

    let outcome = Outcome::of(&tree.root);
    for dir in &locked {
        fs::set_permissions(dir, Permissions::from_mode(0o700)).unwrap();
    }

    let marked = Size {
        bytes: seen,
        unread_dirs: 1,
    };
    assert_eq!(outcome.finished(&tree.path("a/b")), Some(marked));
    assert_eq!(outcome.row("a"), Measure::Final(marked));
    assert_eq!(outcome.row("beside"), complete(beside));
    assert_eq!(outcome.row("locked row"), Measure::NoAccess);
    assert_eq!(
        outcome.total,
        Measure::Final(Size {
            bytes: seen + beside,
            unread_dirs: 2
        })
    );
}

#[test]
fn a_root_that_cannot_be_read_has_one_report() {
    let tree = Tree::new();
    let locked = tree.dir("locked");
    fs::set_permissions(&locked, Permissions::from_mode(0o000)).unwrap();

    for root in [&locked, &tree.path("missing")] {
        let (send, reports) = mpsc::channel();
        let _walk = Walk::start(root.clone(), move |report| send.send(report).unwrap());
        let all: Vec<Report> = reports.iter().collect();
        assert!(
            matches!(
                all.as_slice(),
                [Report::Progress { rows, total: Measure::NoAccess, .. }] if rows.is_empty()
            ),
            "{all:?}"
        );
    }
    fs::set_permissions(&locked, Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn symbolic_links_are_not_followed() {
    let tree = Tree::new();
    let file = tree.file("a/file", 4096);
    symlink(&tree.root, tree.path("a/loop")).unwrap();
    symlink(tree.path("a"), tree.path("link")).unwrap();

    let outcome = Outcome::of(&tree.root);

    assert_eq!(outcome.entry("link").1.kind, Kind::File);
    assert_eq!(outcome.total, complete(file));
}

#[test]
fn a_dropped_walk_stops_even_when_a_report_is_stuck() {
    let tree = Tree::new();
    tree.file("a/b/file", 4096);
    let (send, reports) = mpsc::channel();
    let (release, stuck) = mpsc::channel::<()>();
    let walk = Walk::start(tree.root.clone(), move |report| {
        send.send(report).unwrap();
        let _ = stuck.recv();
    });
    assert!(matches!(next(&reports), Report::Listed(_)));

    drop(walk);
    release.send(()).unwrap();

    assert_eq!(
        reports.recv_timeout(Duration::from_secs(10)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
}

#[test]
fn a_huge_row_does_not_delay_the_tiny_ones() {
    let tree = Tree::new();
    let huge = 1000;
    let tiny: Vec<String> = (0..10).map(|index| format!("tiny {index}")).collect();
    for row in &tiny {
        tree.file(&format!("{row}/a/b/c/d/e/f/g/h/file"), MB);
    }
    tree.file("shared", MB);
    for index in 0..huge {
        let dir = tree.dir(&format!("huge/{}/{}/{index}", index % 10, index / 10 % 10));
        fs::hard_link(tree.path("shared"), dir.join("file")).unwrap();
    }

    let outcome = Outcome::of(&tree.root);

    let place = |row: &str| {
        let path = tree.path(row);
        let mut finished = outcome.finished.iter();
        finished.position(|(other, _)| *other == path).unwrap()
    };
    assert!(place("huge") > huge);
    for row in &tiny {
        assert!(place(row) < huge / 2, "{row} was number {}", place(row));
    }
}

#[test]
fn the_biggest_files_are_the_largest_200_and_a_shared_file_is_there_once() {
    let tree = Tree::new();
    for index in 0..250 {
        tree.file(&format!("dir {}/{index}", index % 7), 4096 * (index + 1));
    }
    fs::hard_link(tree.path("dir 4/249"), tree.path("link")).unwrap();
    tree.clone("dir 3/248", "clone");

    let biggest = Outcome::of(&tree.root).biggest;

    let sizes: Vec<u64> = biggest.iter().map(|file| file.bytes).collect();
    let expected: Vec<u64> = (51..=250).rev().map(|blocks| blocks * 4096).collect();
    assert_eq!(sizes, expected);
    for file in &biggest {
        assert!(file.path.starts_with(&tree.root));
        assert_eq!(file.id, FileId::at(&file.path).unwrap());
    }
}

#[test]
fn the_sidebar_lists_directories_by_name() {
    let tree = Tree::new();
    for dir in ["b", ".hidden", "a", "c"] {
        tree.dir(dir);
    }
    tree.file("file", 1);
    symlink(tree.path("a"), tree.path("link")).unwrap();

    let entries = listing::directories(&tree.root).unwrap();

    let names: Vec<&OsStr> = entries.iter().map(|entry| entry.name.as_os_str()).collect();
    assert_eq!(names, [".hidden", "a", "b", "c"]);
    assert!(entries.iter().all(|entry| entry.kind == Kind::Dir));
    assert!(listing::directories(&tree.path("missing")).is_err());
}

#[test]
fn the_startup_disk_shows_second_ways_and_other_disks() {
    let kind = |dir: &str, name: &str| {
        let entries = listing::directories(Path::new(dir)).unwrap();
        let entry = entries.into_iter().find(|entry| entry.name == name);
        entry.unwrap().kind
    };
    assert_eq!(kind("/", "Users"), Kind::Dir);
    assert_eq!(kind("/", "dev"), Kind::OtherDisk);
    assert_eq!(kind("/System/Volumes", "Data"), Kind::Dir);
    assert_eq!(
        kind("/System/Volumes/Data", "Users"),
        Kind::SameAs("/Users".into())
    );
}

#[test]
fn a_disk_image_that_macos_shows_inside_a_volume_is_another_disk() {
    let kinds = |dir: &str| -> Vec<Kind> {
        let entries = listing::directories(Path::new(dir)).unwrap();
        entries.into_iter().map(|entry| entry.kind).collect()
    };
    let image = kinds("/System/Volumes/Preboot/Cryptexes/OS");
    assert!(!image.is_empty());
    assert!(image.iter().all(|kind| *kind == Kind::OtherDisk));

    let inside = kinds("/System/Volumes/Preboot/Cryptexes/OS/System");
    assert!(!inside.is_empty());
    assert!(inside.iter().all(|kind| *kind == Kind::Dir));

    let walked = Outcome::of(Path::new("/System/Volumes/Preboot/Cryptexes"));
    let left_out = Path::new("/System/Volumes/Preboot/Cryptexes/OS/System");
    assert!(walked.other_disks.iter().any(|disk| disk == left_out));
}

#[test]
fn an_entry_has_the_id_that_lstat_returns() {
    for dir in ["/", "/usr", "/System/Volumes"].map(Path::new) {
        let (send, reports) = mpsc::channel();
        let walk = Walk::start(dir.into(), move |report| drop(send.send(report)));
        let Report::Listed(rows) = next(&reports) else {
            panic!("the first report was not the listing");
        };
        drop(walk);
        let rows = rows.into_iter().map(|(entry, _)| entry);
        let entries = rows.chain(listing::directories(dir).unwrap());
        for entry in entries.filter(|entry| entry.kind != Kind::OtherDisk) {
            let path = dir.join(&entry.name);
            let on_disk = FileId::at(&path).unwrap();
            assert_eq!(entry.id, on_disk, "{}", path.display());
        }
    }
}

fn hdiutil(words: &str, paths: &[&Path]) {
    let mut command = Command::new("hdiutil");
    command.args(words.split(' ')).args(paths).arg("-quiet");
    assert!(command.status().unwrap().success());
}

struct Mounted<'a>(&'a Path);

impl<'a> Mounted<'a> {
    fn new(image: &Path, at: &'a Path) -> Mounted<'a> {
        hdiutil("attach -nobrowse -mountpoint", &[at, image]);
        Mounted(at)
    }
}

impl Drop for Mounted<'_> {
    fn drop(&mut self) {
        hdiutil("detach -force", &[self.0]);
    }
}

#[test]
fn a_file_on_fat32_has_its_size_and_the_id_that_lstat_returns() {
    let tree = Tree::new();
    let (image, card) = (tree.path("card.dmg"), tree.dir("card"));
    hdiutil(
        "create -size 40m -layout NONE -fs",
        &["MS-DOS FAT32".as_ref(), &image],
    );
    let _mounted = Mounted::new(&image, &card);
    let film = tree.file("card/d/film", 2 * MB);
    let small = tree.file("card/d/sub/small", 10);
    File::create(tree.path("card/d/empty")).unwrap();

    let outcome = Outcome::of(&tree.path("card/d"));

    assert_eq!(outcome.row("film"), complete(film));
    assert_eq!(outcome.row("empty"), complete(0));
    assert!(matches!(outcome.row("sub"), Measure::Final(size) if size.bytes >= small));
    for (entry, _) in &outcome.entries {
        let on_disk = FileId::at(&tree.path("card/d").join(&entry.name)).unwrap();
        assert_eq!(entry.id, on_disk, "{:?}", entry.name);
    }
}

#[test]
fn an_exact_copy_of_a_disk_at_the_same_path_has_other_ids() {
    let tree = Tree::new();
    let [one, two] = ["one.dmg", "two.dmg"].map(|image| tree.path(image));
    let card = tree.dir("card");
    hdiutil("create -size 2m -layout NONE -fs HFS+", &[&one]);
    let mounted = Mounted::new(&one, &card);
    tree.file("card/photos/one", 10);
    drop(mounted);
    fs::copy(&one, &two).unwrap();

    let [first, second] = [one, two].map(|image| {
        let _mounted = Mounted::new(&image, &card);
        let entries = listing::directories(&card).unwrap();
        let photos = entries.into_iter().find(|entry| entry.name == "photos");
        photos.unwrap().id
    });

    assert_eq!((first.inode, first.created), (second.inode, second.created));
    assert_ne!(first, second);
}
