use std::{
    collections::{HashMap, VecDeque},
    io, mem,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread,
    time::Duration,
};

use crate::{
    disk::{Dir, Found, Reader, Storage, What},
    listing,
    model::{BigFile, Kind, Measure, Report, RowId, Size},
    volumes::Volumes,
};

const THREADS: usize = 4;
const REPORT_EVERY: Duration = Duration::from_millis(50);
const BIGGEST_FILES: usize = 200;
const REMEMBERED_FROM_BYTES: u64 = 1_000_000;

/// One measurement of one directory and everything below it. Dropping it stops the measurement.
pub struct Walk {
    stopped: Arc<AtomicBool>,
}

impl Walk {
    /// Measures `root`, an absolute path without symbolic links, and passes each report to `sink`
    /// on a thread of the walk.
    ///
    /// `Listed` comes first, and a [`RowId`] is the index in it. Files in it are final.
    /// Then comes a `Progress` about every 50 ms with the rows that changed, until one has a
    /// `total` that is not `Counting`. If `root` cannot be read, that one is the only report.
    /// `biggest` is sorted from the largest and is `None` when it did not change.
    /// `finished_below` has the rows too, but not `root`. `other_disks` has the directories that the
    /// walk left out because they are on another disk. All paths start with `root`.
    ///
    /// A report that `sink` already has when the walk is dropped still runs to its end.
    pub fn start(root: PathBuf, sink: impl Fn(Report) + Send + 'static) -> Walk {
        let stopped = Arc::new(AtomicBool::new(false));
        let walk = Walk {
            stopped: stopped.clone(),
        };
        thread::spawn(move || measure(&root, &sink, stopped));
        walk
    }
}

impl Drop for Walk {
    fn drop(&mut self) {
        self.stopped.store(true, Relaxed);
    }
}

struct Crew {
    stopped: Arc<AtomicBool>,
    volumes: Volumes,
    state: Mutex<State>,
    work_added: Condvar,
    ended: Condvar,
}

fn measure(root: &Path, sink: &impl Fn(Report), stopped: Arc<AtomicBool>) {
    let volumes = Volumes::load();
    let mut rows = Vec::new();
    let scanned = scan(root, &mut Reader::new(), &volumes, 0, |found, kind| {
        let measure = match found.what {
            What::File { bytes, .. } => Some(Measure::Final(Size {
                bytes,
                unread_dirs: 0,
            })),
            What::Dir(_) => None,
            What::Unreadable => Some(Measure::NoAccess),
        };
        rows.push((listing::entry(root, found, kind.clone()), measure));
    });
    if stopped.load(Relaxed) {
        return;
    }
    let Ok(scanned) = scanned else {
        sink(Report::Progress {
            rows: Vec::new(),
            total: Measure::NoAccess,
            biggest: None,
            finished_below: Vec::new(),
            other_disks: Vec::new(),
        });
        return;
    };

    let ids = (0..)
        .zip(&rows)
        .filter(|(_, (entry, _))| entry.kind == Kind::Dir)
        .map(|(index, _)| RowId(index));
    let crew = Arc::new(Crew {
        stopped,
        volumes,
        state: Mutex::new(State::new(ids, scanned)),
        work_added: Condvar::new(),
        ended: Condvar::new(),
    });
    for _ in 0..THREADS {
        let crew = crew.clone();
        thread::spawn(move || crew.work());
    }
    sink(Report::Listed(rows));
    crew.report(sink);
}

impl Crew {
    fn work(&self) {
        let mut reader = Reader::new();
        let mut state = self.state.lock().unwrap();
        while !self.stopped.load(Relaxed) && state.rows_left > 0 {
            let Some(job) = state.next_job() else {
                state = self.work_added.wait(state).unwrap();
                continue;
            };
            let floor = state.biggest.floor;
            drop(state);
            let scanned = scan(&job.path, &mut reader, &self.volumes, floor, |_, _| {});
            state = self.state.lock().unwrap();
            state.record(job, scanned);
            self.work_added.notify_all();
            if state.rows_left == 0 {
                self.ended.notify_one();
            }
        }
    }

    fn report(&self, sink: &impl Fn(Report)) {
        loop {
            let (mut state, _) = self
                .ended
                .wait_timeout_while(self.state.lock().unwrap(), REPORT_EVERY, |state| {
                    state.rows_left > 0
                })
                .unwrap();
            if self.stopped.load(Relaxed) {
                self.work_added.notify_all();
                return;
            }
            let ended = state.rows_left == 0;
            let progress = state.progress();
            drop(state);
            sink(progress);
            if ended {
                return;
            }
        }
    }
}

#[derive(Default)]
struct Scanned {
    tally: Tally,
    dirs: Vec<PathBuf>,
    other_disks: Vec<PathBuf>,
    biggest: Biggest,
}

fn scan(
    dir: &Path,
    reader: &mut Reader,
    volumes: &Volumes,
    floor: u64,
    mut each: impl FnMut(&Found, &Kind),
) -> io::Result<Scanned> {
    let mut scanned = Scanned::default();
    scanned.biggest.floor = floor;
    reader.read(dir, |found| {
        let kind = match found.what {
            What::File { bytes, shared } => {
                scanned.tally.add_file(bytes, shared);
                scanned.biggest.offer(bytes, shared, || BigFile {
                    path: dir.join(found.name),
                    id: found.id,
                    bytes,
                });
                Kind::File
            }
            What::Dir(Dir { mounted, .. }) => {
                let path = dir.join(found.name);
                let kind = volumes.kind(&path, mounted);
                match kind {
                    Kind::Dir => scanned.dirs.push(path),
                    Kind::OtherDisk => scanned.other_disks.push(path),
                    Kind::File | Kind::SameAs(_) => {}
                }
                kind
            }
            What::Unreadable => {
                scanned.tally.unread_dirs += 1;
                Kind::File
            }
        };
        each(&found, &kind);
    })?;
    Ok(scanned)
}

#[derive(Default)]
struct Tally {
    unshared_bytes: u64,
    shared_bytes: u64,
    shared: HashMap<Storage, u64>,
    unread_dirs: u32,
}

impl Tally {
    fn size(&self) -> Size {
        Size {
            bytes: self.unshared_bytes + self.shared_bytes,
            unread_dirs: self.unread_dirs,
        }
    }

    fn add_file(&mut self, bytes: u64, shared: Option<Storage>) {
        match shared {
            None => self.unshared_bytes += bytes,
            Some(storage) => {
                let counted = self.shared.entry(storage).or_default();
                let more = bytes.saturating_sub(*counted);
                *counted += more;
                self.shared_bytes += more;
            }
        }
    }

    fn add(&mut self, other: &Tally) {
        self.unshared_bytes += other.unshared_bytes;
        self.unread_dirs += other.unread_dirs;
        for (storage, bytes) in &other.shared {
            self.add_file(*bytes, Some(*storage));
        }
    }

    fn absorb(&mut self, mut other: Tally) {
        if other.shared.len() > self.shared.len() {
            mem::swap(self, &mut other);
        }
        self.add(&other);
    }
}

#[derive(Default)]
struct Biggest {
    files: Vec<(BigFile, Option<Storage>)>,
    floor: u64,
}

impl Biggest {
    fn offer(
        &mut self,
        bytes: u64,
        shared: Option<Storage>,
        file: impl FnOnce() -> BigFile,
    ) -> bool {
        if bytes <= self.floor
            || (shared.is_some() && self.files.iter().any(|(_, other)| *other == shared))
        {
            return false;
        }
        let place = self.files.partition_point(|(file, _)| file.bytes >= bytes);
        self.files.insert(place, (file(), shared));
        self.files.truncate(BIGGEST_FILES);
        if self.files.len() == BIGGEST_FILES {
            self.floor = self.files[BIGGEST_FILES - 1].0.bytes;
        }
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct NodeId(u64);

struct Node {
    path: PathBuf,
    parent: Option<NodeId>,
    dirs_left: usize,
    tally: Tally,
}

struct Job {
    path: PathBuf,
    parent: Option<NodeId>,
    row: usize,
}

struct Row {
    id: RowId,
    waiting: Vec<Job>,
    tally: Tally,
    measure: Measure,
    changed: bool,
}

struct State {
    rows: Vec<Row>,
    rows_left: usize,
    turns: VecDeque<usize>,
    nodes: HashMap<NodeId, Node>,
    next_node: u64,
    total: Tally,
    biggest: Biggest,
    biggest_changed: bool,
    finished: Vec<(PathBuf, Size)>,
    other_disks: Vec<PathBuf>,
}

impl State {
    fn new(ids: impl Iterator<Item = RowId>, root: Scanned) -> State {
        let rows: Vec<Row> = ids
            .zip(root.dirs)
            .enumerate()
            .map(|(row, (id, path))| Row {
                id,
                waiting: vec![Job {
                    path,
                    parent: None,
                    row,
                }],
                tally: Tally::default(),
                measure: Measure::Counting(Size::default()),
                changed: false,
            })
            .collect();
        State {
            rows_left: rows.len(),
            turns: (0..rows.len()).collect(),
            rows,
            nodes: HashMap::new(),
            next_node: 0,
            total: root.tally,
            biggest: root.biggest,
            biggest_changed: true,
            finished: Vec::new(),
            other_disks: root.other_disks,
        }
    }

    fn next_job(&mut self) -> Option<Job> {
        let row = self.turns.pop_front()?;
        let waiting = &mut self.rows[row].waiting;
        let job = waiting.pop();
        if !waiting.is_empty() {
            self.turns.push_back(row);
        }
        job
    }

    fn record(&mut self, job: Job, scanned: io::Result<Scanned>) {
        let mut unread = false;
        let Scanned {
            tally,
            dirs,
            other_disks,
            biggest,
        } = scanned.unwrap_or_else(|error| {
            unread = error.kind() != io::ErrorKind::NotFound;
            let mut nothing = Scanned::default();
            nothing.tally.unread_dirs = unread.into();
            nothing
        });

        self.other_disks.extend(other_disks);
        self.total.add(&tally);
        for (file, shared) in biggest.files {
            self.biggest_changed |= self.biggest.offer(file.bytes, shared, || file);
        }
        let row = &mut self.rows[job.row];
        row.tally.add(&tally);
        row.measure = Measure::Counting(row.tally.size());
        row.changed = true;

        if unread && job.parent.is_none() {
            row.measure = Measure::NoAccess;
            self.rows_left -= 1;
        } else if dirs.is_empty() {
            self.end(job, tally);
        } else {
            self.open(job, tally, dirs);
        }
    }

    fn open(&mut self, job: Job, tally: Tally, dirs: Vec<PathBuf>) {
        let id = NodeId(self.next_node);
        self.next_node += 1;
        let waiting = &mut self.rows[job.row].waiting;
        if waiting.is_empty() {
            self.turns.push_back(job.row);
        }
        let node = Node {
            path: job.path,
            parent: job.parent,
            dirs_left: dirs.len(),
            tally,
        };
        self.nodes.insert(id, node);
        waiting.extend(dirs.into_iter().map(|path| Job {
            path,
            parent: Some(id),
            row: job.row,
        }));
    }

    fn end(&mut self, job: Job, mut tally: Tally) {
        let Job {
            mut path,
            mut parent,
            row,
        } = job;
        while let Some(id) = parent {
            self.remember(path, tally.size());
            let node = self.nodes.get_mut(&id).unwrap();
            let counted_in_row = node.parent.is_none();
            if !counted_in_row {
                node.tally.absorb(tally);
            }
            node.dirs_left -= 1;
            if node.dirs_left > 0 {
                return;
            }
            let node = self.nodes.remove(&id).unwrap();
            (path, parent, tally) = (node.path, node.parent, node.tally);
        }
        let size = mem::take(&mut self.rows[row].tally).size();
        self.rows[row].measure = Measure::Final(size);
        self.rows_left -= 1;
        self.remember(path, size);
    }

    fn remember(&mut self, path: PathBuf, size: Size) {
        if size.bytes >= REMEMBERED_FROM_BYTES {
            self.finished.push((path, size));
        }
    }

    fn progress(&mut self) -> Report {
        let size = self.total.size();
        Report::Progress {
            rows: self
                .rows
                .iter_mut()
                .filter_map(|row| mem::take(&mut row.changed).then_some((row.id, row.measure)))
                .collect(),
            total: if self.rows_left == 0 {
                Measure::Final(size)
            } else {
                Measure::Counting(size)
            },
            biggest: mem::take(&mut self.biggest_changed).then(|| {
                let files = self.biggest.files.iter();
                files.map(|(file, _)| file.clone()).collect()
            }),
            finished_below: mem::take(&mut self.finished),
            other_disks: mem::take(&mut self.other_disks),
        }
    }
}
