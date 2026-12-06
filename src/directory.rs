use std::{
    cmp::Reverse,
    ffi::OsStr,
    mem,
    path::{Path, PathBuf},
    time::SystemTime,
};

use crate::{
    memory::Memory,
    model::{BigFile, Entry, Kind, Measure, Remembered, Report, Size},
};

pub(crate) struct Directory {
    pub path: PathBuf,
    pub total: Shown,
    pub rows: Option<Rows>,
    pub biggest: Vec<BigRow>,
    pub since: SystemTime,
    other_disks: Vec<PathBuf>,
}

pub(crate) struct Rows {
    by_id: Vec<Row>,
    largest_first: Vec<usize>,
}

pub(crate) struct Row {
    pub entry: Entry,
    pub shown: Shown,
}

pub(crate) struct BigRow {
    pub file: BigFile,
    pub shown: Shown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    Nothing,
    Counting(Size),
    Ended(Remembered),
    NoAccess,
}

impl Directory {
    pub fn new(path: PathBuf, memory: &Memory, now: SystemTime) -> Directory {
        Directory {
            total: Shown::remembered(memory, &path),
            path,
            rows: None,
            biggest: Vec::new(),
            since: now,
            other_disks: Vec::new(),
        }
    }

    pub fn shown(&self, path: &Path) -> Option<Shown> {
        if self.path == path {
            return Some(self.total);
        }
        let name = path.strip_prefix(&self.path).ok()?.as_os_str();
        let rows = self.rows.as_ref()?;
        if let Some(place) = rows.place(name) {
            return rows.get(place).map(|row| row.shown);
        }
        let mut files = self.biggest.iter();
        files.find(|row| row.file.path == path).map(|row| row.shown)
    }

    pub fn forget_removed(&mut self, path: &Path, partly: bool) {
        let changed = |other: &Path| other.starts_with(path) || path.starts_with(other);
        if !changed(&self.path) {
            return;
        }
        self.total = Shown::Nothing;
        self.biggest.retain(|row| !row.file.path.starts_with(path));
        if let Some(Rows { mut by_id, .. }) = self.rows.take() {
            by_id.retain(|row| partly || self.path.join(&row.entry.name) != path);
            for row in &mut by_id {
                if changed(&self.path.join(&row.entry.name)) {
                    row.shown = Shown::Nothing;
                }
            }
            self.rows = Some(Rows::new(by_id));
        }
    }

    pub fn ended_by(&mut self, report: Report, memory: &mut Memory, now: SystemTime) -> bool {
        match report {
            Report::Listed(entries) => {
                let row = |(entry, measure): (Entry, Option<Measure>)| {
                    let mut shown = match entry.kind {
                        Kind::Dir => Shown::remembered(memory, &self.path.join(&entry.name)),
                        _ => Shown::Nothing,
                    };
                    if let Some(measure) = measure {
                        shown.update(measure, now);
                    }
                    Row { entry, shown }
                };
                self.rows = Some(Rows::new(entries.into_iter().map(row).collect()));
                self.biggest.clear();
                self.other_disks.clear();
                false
            }
            Report::Progress {
                rows: changed,
                total,
                biggest,
                finished_below,
                other_disks,
            } => {
                let mut finished = finished_below;
                if let Some(rows) = self.rows.as_mut().filter(|_| !changed.is_empty()) {
                    for (id, measure) in changed {
                        let Some(row) = rows.by_id.get_mut(id.0 as usize) else {
                            continue;
                        };
                        row.shown.update(measure, now);
                        match (measure, &row.entry.kind) {
                            (Measure::Final(size), Kind::Dir) => {
                                finished.push((row.entry.name.clone().into(), size));
                            }
                            (Measure::NoAccess, _) => {
                                memory.forget_tree(&self.path.join(&row.entry.name));
                            }
                            _ => {}
                        }
                    }
                    rows.sort();
                }
                if let Some(biggest) = biggest {
                    let before = mem::take(&mut self.biggest);
                    let row = |file: BigFile| {
                        let mut before = before.iter();
                        let known = before.find(|row| row.file.id == file.id && row.file == file);
                        let shown = known.map_or(Shown::file(file.bytes, now), |row| row.shown);
                        BigRow { file, shown }
                    };
                    self.biggest = biggest.into_iter().map(row).collect();
                }
                self.total.update(total, now);
                if let Measure::Final(size) = total {
                    finished.push((self.path.clone(), size));
                }
                for (path, size) in finished {
                    memory.record(self.path.join(path), Remembered { size, at: now });
                }
                self.other_disks.extend(other_disks);
                match total {
                    Measure::Counting(_) => false,
                    Measure::Final(_) => {
                        memory.forget_unseen(&self.path, self.since..=now, &self.other_disks);
                        true
                    }
                    Measure::NoAccess => {
                        memory.forget_tree(&self.path);
                        self.rows = None;
                        self.biggest.clear();
                        true
                    }
                }
            }
        }
    }
}

impl Rows {
    fn new(by_id: Vec<Row>) -> Rows {
        let mut rows = Rows {
            largest_first: (0..by_id.len()).collect(),
            by_id,
        };
        rows.sort();
        rows
    }

    fn sort(&mut self) {
        self.largest_first.sort_by_key(|&index| {
            let row = &self.by_id[index];
            (Reverse(row.shown.bytes()), &row.entry.name)
        });
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Row> {
        self.largest_first.iter().map(|&index| &self.by_id[index])
    }

    pub fn get(&self, place: usize) -> Option<&Row> {
        self.largest_first
            .get(place)
            .map(|&index| &self.by_id[index])
    }

    pub fn place(&self, name: &OsStr) -> Option<usize> {
        self.iter().position(|row| row.entry.name == name)
    }
}

impl Shown {
    fn file(bytes: u64, now: SystemTime) -> Shown {
        let size = Size {
            bytes,
            unread_dirs: 0,
        };
        Shown::Ended(Remembered { size, at: now })
    }

    pub fn remembered(memory: &Memory, path: &Path) -> Shown {
        memory.get(path).map_or(Shown::Nothing, Shown::Ended)
    }

    pub fn size(&self) -> Option<Size> {
        match self {
            Shown::Counting(size) | Shown::Ended(Remembered { size, .. }) => Some(*size),
            Shown::Nothing | Shown::NoAccess => None,
        }
    }

    pub fn bytes(&self) -> u64 {
        self.size().unwrap_or_default().bytes
    }

    fn update(&mut self, measure: Measure, now: SystemTime) {
        *self = match (measure, &self) {
            (Measure::Counting(_), Shown::Ended(_)) => return,
            (Measure::Counting(size), _) => Shown::Counting(size),
            (Measure::Final(size), _) => Shown::Ended(Remembered { size, at: now }),
            (Measure::NoAccess, _) => Shown::NoAccess,
        };
    }
}
