use std::{
    ffi::OsStr,
    fs::{self, Permissions},
    io::{Error, ErrorKind},
    os::unix::{
        ffi::OsStrExt,
        fs::{PermissionsExt, symlink},
    },
    path::{Path, PathBuf},
    process::Command,
    thread,
};

use burl::{
    model::{FileId, Kind, Located},
    remove::{
        Cause, How, Refusal, Stopped, Target, erase, name_matches, remove, shown_name, trash,
    },
};
use rustix::{
    fs::{CWD, Mode, OFlags, mkdirat, openat},
    process::{Resource, getrlimit, setrlimit},
};
use tempfile::TempDir;

fn temp() -> (TempDir, PathBuf) {
    let temp = tempfile::Builder::new()
        .prefix("burl-test-")
        .tempdir()
        .unwrap();
    let root = temp.path().canonicalize().unwrap();
    (temp, root)
}

fn id(path: &Path) -> FileId {
    FileId::at(path).unwrap()
}

fn check(path: &Path, mount_points: &[PathBuf]) -> Result<Target, Refusal> {
    Target::new(path, id(path), &Kind::Dir, mount_points)
}

fn located(path: &Path) -> Located {
    Located {
        path: path.to_owned(),
        id: id(path),
        kind: Kind::Dir,
    }
}

fn target(path: &Path) -> Target {
    check(path, &[]).unwrap()
}

fn dir_with_file(path: &Path) -> PathBuf {
    fs::create_dir_all(path).unwrap();
    let file = path.join("file");
    fs::write(&file, "content").unwrap();
    file
}

fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

#[test]
fn refuses_the_root_in_any_spelling() {
    for root in ["/", "/usr/..", "//"] {
        assert_eq!(check(Path::new(root), &[]).unwrap_err(), Refusal::Root);
    }
}

#[test]
fn refuses_a_mount_point_and_the_directories_that_hold_it() {
    let (_temp, root) = temp();
    let mount = root.join("a/b/mount");
    fs::create_dir_all(&mount).unwrap();
    fs::create_dir(root.join("a/beside")).unwrap();
    let mounts = [PathBuf::from("/"), mount.clone()];

    assert_eq!(check(&mount, &mounts).unwrap_err(), Refusal::MountPoint);
    for holder in ["a/b", "a"] {
        assert_eq!(
            check(&root.join(holder), &mounts).unwrap_err(),
            Refusal::HoldsMountPoint(mount.clone())
        );
    }
    assert!(check(&root.join("a/beside"), &mounts).is_ok());
}

#[test]
fn a_symlinked_parent_does_not_hide_a_mount_point() {
    let (_temp, root) = temp();
    let real = root.join("real/holder/mount");
    fs::create_dir_all(&real).unwrap();
    symlink(root.join("real"), root.join("link")).unwrap();
    let linked = root.join("link/holder/mount");

    for (path, mount) in [(&real, &linked), (&linked, &real)] {
        let mounts = [mount.clone()];
        assert_eq!(check(path, &mounts).unwrap_err(), Refusal::MountPoint);
        assert_eq!(
            check(path.parent().unwrap(), &mounts).unwrap_err(),
            Refusal::HoldsMountPoint(real.clone())
        );
    }
}

#[test]
fn a_firmlink_spelling_does_not_hide_a_mount_point() {
    let (_temp, root) = temp();
    let short = root.join("holder/mount");
    fs::create_dir_all(&short).unwrap();
    let long = Path::new("/System/Volumes/Data").join(short.strip_prefix("/").unwrap());
    assert!(exists(&long));

    for (path, mount) in [(&short, &long), (&long, &short)] {
        let mounts = [mount.clone()];
        assert_eq!(check(path, &mounts).unwrap_err(), Refusal::MountPoint);
        assert!(matches!(
            check(path.parent().unwrap(), &mounts),
            Err(Refusal::HoldsMountPoint(_))
        ));
    }
}

#[test]
fn refuses_another_disk_and_a_second_way_to_a_directory() {
    let (_temp, root) = temp();
    let first = PathBuf::from("/first");

    assert_eq!(
        Target::new(&root, id(&root), &Kind::OtherDisk, &[]).unwrap_err(),
        Refusal::OtherDisk
    );
    assert_eq!(
        Target::new(&root, id(&root), &Kind::SameAs(first.clone()), &[]).unwrap_err(),
        Refusal::SameAs(first)
    );
}

#[test]
fn a_replaced_entry_stays() {
    for act in [|t| erase(t).unwrap_err(), |t| trash(t).unwrap_err()] {
        let (_temp, root) = temp();
        let path = root.join("burl-test-replaced");
        dir_with_file(&path);
        let target = target(&path);
        fs::rename(&path, root.join("moved")).unwrap();
        let new_file = dir_with_file(&path);

        let failure = act(target);

        assert!(matches!(failure.cause, Cause::Replaced));
        assert_eq!(failure.path, path);
        assert!(!failure.partly_gone);
        assert!(exists(&new_file));
    }
}

#[test]
fn a_missing_entry_is_an_error() {
    for act in [|t| erase(t).unwrap_err(), |t| trash(t).unwrap_err()] {
        let (_temp, root) = temp();
        let path = root.join("burl-test-missing");
        fs::write(&path, "").unwrap();
        let target = target(&path);
        fs::remove_file(&path).unwrap();

        let failure = act(target);

        assert!(matches!(failure.cause, Cause::Io(e) if e.kind() == ErrorKind::NotFound));
        assert!(!failure.partly_gone);
    }
}

#[test]
fn erases_a_nested_tree_and_nothing_beside_it() {
    let (_temp, root) = temp();
    let outside = dir_with_file(&root.join("outside"));
    let tree = root.join("tree");
    dir_with_file(&tree.join("a/b/c"));
    dir_with_file(&tree.join(".hidden"));
    fs::create_dir(tree.join("empty")).unwrap();
    symlink(root.join("outside"), tree.join("a/link")).unwrap();
    symlink("nowhere", tree.join("dangling")).unwrap();
    for n in 0..2000 {
        fs::write(tree.join(format!("a/{n}")), "").unwrap();
    }

    erase(target(&tree)).unwrap();

    assert!(!exists(&tree));
    assert!(exists(&outside));
}

#[test]
fn erases_a_tree_that_is_deeper_than_the_open_files_and_the_stack_allow() {
    let (_temp, root) = temp();
    let tree = root.join("tree");
    fs::create_dir(&tree).unwrap();
    let mut below = openat(CWD, &tree, OFlags::RDONLY, Mode::empty()).unwrap();
    for _ in 0..600 {
        mkdirat(&below, "d", Mode::RWXU).unwrap();
        mkdirat(&below, "e", Mode::RWXU).unwrap();
        below = openat(&below, "d", OFlags::RDONLY, Mode::empty()).unwrap();
    }
    drop(below);
    let target = target(&tree);

    let mut open_files = getrlimit(Resource::Nofile);
    open_files.current = Some(256);
    setrlimit(Resource::Nofile, open_files).unwrap();
    let small_stack = thread::Builder::new().stack_size(128 * 1024);
    let erased = small_stack.spawn(|| erase(target)).unwrap();

    erased.join().unwrap().unwrap();
    assert!(!exists(&tree));
}

#[test]
fn erases_a_link_and_not_the_directory_behind_it() {
    let (_temp, root) = temp();
    let file = dir_with_file(&root.join("dir"));
    let link = root.join("link");
    for spelling in ["link", "link/"] {
        symlink(root.join("dir"), &link).unwrap();
        let target = Target::new(&root.join(spelling), id(&link), &Kind::File, &[]).unwrap();

        erase(target).unwrap();

        assert!(!exists(&link));
        assert!(exists(&file));
    }
}

#[test]
fn a_read_only_directory_stops_the_erase() {
    let (_temp, root) = temp();
    let tree = root.join("tree");
    let locked = tree.join("locked");
    let file = dir_with_file(&locked);
    fs::set_permissions(&locked, Permissions::from_mode(0o555)).unwrap();

    let failure = erase(target(&tree)).unwrap_err();

    assert_eq!(failure.path, file);
    assert!(matches!(&failure.cause, Cause::Io(e) if e.kind() == ErrorKind::PermissionDenied));
    assert!(!failure.partly_gone);
    assert!(exists(&file));

    fs::set_permissions(&locked, Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_failure_says_that_part_of_the_directory_is_gone() {
    let (_temp, root) = temp();
    let tree = root.join("tree");
    let locked = tree.join("locked");
    let writable = locked.join("writable");
    let file = dir_with_file(&writable);
    fs::set_permissions(&locked, Permissions::from_mode(0o555)).unwrap();

    let failure = erase(target(&tree)).unwrap_err();

    assert_eq!(failure.path, writable);
    assert!(failure.partly_gone);
    assert!(!exists(&file));
    let message = failure.to_string();
    assert!(message.contains(writable.to_str().unwrap()), "{message}");
    assert!(message.contains("already gone"), "{message}");

    fs::set_permissions(&locked, Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn trash_moves_a_directory_with_its_content() {
    let (_temp, root) = temp();
    let path = root.join(root.file_name().unwrap());
    dir_with_file(&path);
    let before = id(&path);

    let trashed = trash(target(&path)).unwrap().unwrap();

    let after = id(&trashed);
    let content = fs::read_to_string(trashed.join("file"));
    assert_eq!(after, before);
    fs::remove_dir_all(&trashed).unwrap();
    assert_eq!(content.unwrap(), "content");
    assert!(!exists(&path));
}

#[test]
fn trash_moves_a_link_and_not_the_directory_behind_it() {
    let (_temp, root) = temp();
    let file = dir_with_file(&root.join("dir"));
    let link = root.join(root.file_name().unwrap());
    symlink(root.join("dir"), &link).unwrap();
    let before = id(&link);

    let trashed = trash(target(&link)).unwrap().unwrap();

    assert_eq!(id(&trashed), before);
    fs::remove_file(&trashed).unwrap();
    assert!(!exists(&link));
    assert!(exists(&file));
}

#[test]
fn an_entry_in_the_trash_cannot_be_trashed_again() {
    let (_temp, root) = temp();
    let path = root.join(root.file_name().unwrap());
    fs::write(&path, "").unwrap();
    let before = id(&path);
    let trashed = trash(target(&path)).unwrap().unwrap();
    assert_eq!(id(&trashed), before);

    let again = trash(target(&trashed));

    fs::remove_file(&trashed).unwrap();
    assert!(matches!(again.unwrap_err().cause, Cause::AlreadyInTrash));
}

#[test]
fn a_failed_trash_leaves_the_entry() {
    let (_temp, root) = temp();
    let locked = root.join("locked");
    let file = dir_with_file(&locked);
    fs::set_permissions(&locked, Permissions::from_mode(0o555)).unwrap();

    let failure = trash(target(&file)).unwrap_err();

    assert!(matches!(&failure.cause, Cause::TrashRefused(message) if !message.is_empty()));
    assert_eq!(failure.path, file);
    assert!(!failure.partly_gone);
    assert!(exists(&file));

    fs::set_permissions(&locked, Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn composed_and_decomposed_names_match() {
    let composed = "P\u{159}\u{ed}loha";
    let decomposed = "Pr\u{30c}i\u{301}loha";
    for typed in [composed, decomposed] {
        for name in [composed, decomposed] {
            assert!(name_matches(typed, OsStr::new(name)));
        }
    }
    assert!(!name_matches("Priloha", OsStr::new(decomposed)));
}

#[test]
fn only_the_whole_name_matches() {
    let name = OsStr::new("Old Photos");
    assert!(name_matches("Old Photos", name));
    for typed in ["", "Old", "old photos", "Old Photos ", " Old Photos"] {
        assert!(!name_matches(typed, name), "{typed:?}");
    }
    assert!(!name_matches("", OsStr::new("")));
}

#[test]
fn a_name_is_typed_as_it_is_shown() {
    for (name, shown) in [
        (&b"Icon\r"[..], "Icon?"),
        (b"a\x1b[31mb\nc", "a?[31mb?c"),
        (b"bad\xffbyte", "bad?byte"),
    ] {
        let name = OsStr::from_bytes(name);
        assert_eq!(shown_name(name), shown);
        assert!(name_matches(shown, name));
    }
    assert!(!name_matches("Icon", OsStr::new("Icon\r")));
}

#[test]
fn a_name_with_invisible_characters_can_be_typed_and_pasted() {
    for (name, shown) in [
        ("10.00\u{202f}AM.png", "10.00 AM.png"),
        ("a\u{a0}b", "a b"),
        ("\u{200e}Chat", "?Chat"),
        ("gpj.\u{202e}txt", "gpj.?txt"),
    ] {
        assert_eq!(shown_name(name.as_ref()), shown);
        assert!(name_matches(shown, name.as_ref()));
        assert!(name_matches(name, name.as_ref()));
    }
}

#[test]
fn every_character_that_cannot_be_seen_is_a_question_mark() {
    for invisible in [
        '\u{ad}',
        '\u{34f}',
        '\u{115f}',
        '\u{180e}',
        '\u{200b}',
        '\u{200c}',
        '\u{200d}',
        '\u{2060}',
        '\u{3164}',
        '\u{fe00}',
        '\u{fe0f}',
        '\u{feff}',
        '\u{e0020}',
        '\u{e0100}',
    ] {
        let name = format!("a{invisible}1{invisible}");
        assert_eq!(shown_name(name.as_ref()), "a?1?", "{invisible:?}");
        assert!(name_matches("a?1?", name.as_ref()));
        assert!(name_matches(&name, name.as_ref()));
        assert!(!name_matches("a1", name.as_ref()));
    }
}

#[test]
fn an_emoji_is_shown_whole() {
    for emoji in [
        "\u{2764}\u{fe0f}",
        "\u{260e}\u{fe0e}",
        "1\u{fe0f}\u{20e3}",
        "\u{1f3f3}\u{fe0f}\u{200d}\u{1f308}",
        "\u{1f469}\u{1f3fd}\u{200d}\u{2695}\u{fe0f}",
        "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
    ] {
        let name = format!("x{emoji}y");
        assert_eq!(shown_name(name.as_ref()), name);
        assert!(name_matches(&name, name.as_ref()));
    }
    for (name, shown) in [
        ("\u{1f600}\u{200d}", "\u{1f600}?"),
        ("\u{2764}\u{fe0f}\u{fe0f}", "\u{2764}\u{fe0f}?"),
    ] {
        assert_eq!(shown_name(name.as_ref()), shown);
        assert!(name_matches(shown, name.as_ref()));
    }
    assert!(name_matches("\u{2764}", "\u{2764}\u{fe0f}".as_ref()));
    assert!(name_matches("\u{2764}\u{fe0f}", "\u{2764}".as_ref()));
}

#[test]
fn a_directory_that_is_only_in_icloud_is_told_in_plain_words() {
    let cause = Cause::Io(Error::from_raw_os_error(libc::EDEADLK));
    let words = "its content is only in iCloud, and burl does not download it";
    assert_eq!(cause.to_string(), words);
}

#[test]
fn an_entry_is_removed_after_a_look_at_the_disk() {
    let (_temp, root) = temp();
    let path = root.join("tree");
    dir_with_file(&path);
    let entry = located(&path);
    let beside = dir_with_file(&root.join("beside"));

    remove(How::Erase, &entry).unwrap();

    assert!(!exists(&path));
    assert!(exists(&beside));
    let new_file = dir_with_file(&path);
    for how in [How::Erase, How::Trash] {
        let stopped = remove(how, &entry).unwrap_err();
        assert!(matches!(stopped, Stopped::Failed(f) if matches!(f.cause, Cause::Replaced)));
    }
    assert!(exists(&new_file));
}

#[test]
fn a_volume_that_was_mounted_after_the_question_stops_the_removal() {
    let (_temp, root) = temp();
    let tree = root.join("tree");
    let file = dir_with_file(&tree);
    let mount = tree.join("mount");
    fs::create_dir(&mount).unwrap();
    let entry = located(&tree);
    let image = root.join("image.dmg");
    let hdiutil = |words: &str, paths: &[&Path]| {
        let mut command = Command::new("hdiutil");
        command.args(words.split(' ')).args(paths).arg("-quiet");
        assert!(command.status().unwrap().success());
    };
    hdiutil("create -size 2m -fs HFS+", &[&image]);
    hdiutil("attach -nobrowse -mountpoint", &[&mount, &image]);

    let stopped = [How::Erase, How::Trash].map(|how| remove(how, &entry));

    hdiutil("detach", &[&mount]);
    for stopped in stopped {
        let refusal = Refusal::HoldsMountPoint(mount.clone());
        assert!(matches!(stopped, Err(Stopped::Refused(r)) if r == refusal));
    }
    assert!(exists(&file));
}
