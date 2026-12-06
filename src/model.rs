use std::{
    ffi::OsString,
    fs::Metadata,
    io,
    os::macos::fs::MetadataExt,
    path::{Path, PathBuf},
    time::SystemTime,
};

use serde::{Deserialize, Serialize};

use crate::volumes;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub bytes: u64,
    pub unread_dirs: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Measure {
    Counting(Size),
    Final(Size),
    NoAccess,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remembered {
    pub size: Size,
    pub at: SystemTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FileId {
    /// See [`volumes::lasting_number`]. Two disks that take turns have the same device and inode numbers.
    pub volume: u64,
    pub inode: u64,
    /// Nanoseconds since 1970. A volume that is formatted again keeps its number.
    pub created: i64,
}

impl FileId {
    /// What is at `path` now. A symbolic link is not followed.
    pub fn at(path: &Path) -> io::Result<FileId> {
        let metadata = path.symlink_metadata()?;
        let volume = volumes::lasting_number(metadata.st_dev() as i32);
        Ok(FileId::on(volume, &metadata))
    }

    pub(crate) fn on(volume: u64, metadata: &Metadata) -> FileId {
        FileId {
            volume,
            inode: metadata.st_ino(),
            created: nanoseconds(metadata.st_birthtime(), metadata.st_birthtime_nsec()),
        }
    }
}

pub(crate) fn nanoseconds(seconds: i64, rest: i64) -> i64 {
    seconds.wrapping_mul(1_000_000_000).wrapping_add(rest)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    File,
    Dir,
    OtherDisk,
    SameAs(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub name: OsString,
    pub id: FileId,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Located {
    pub path: PathBuf,
    pub id: FileId,
    pub kind: Kind,
}

impl Entry {
    pub fn inside(&self, dir: &Path) -> Located {
        Located {
            path: dir.join(&self.name),
            id: self.id,
            kind: self.kind.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RowId(pub u32);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BigFile {
    pub path: PathBuf,
    pub id: FileId,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Report {
    Listed(Vec<(Entry, Option<Measure>)>),
    Progress {
        rows: Vec<(RowId, Measure)>,
        total: Measure,
        biggest: Option<Vec<BigFile>>,
        finished_below: Vec<(PathBuf, Size)>,
        other_disks: Vec<PathBuf>,
    },
}

impl Report {
    pub fn ends_walk(&self) -> bool {
        match self {
            Report::Listed(_)
            | Report::Progress {
                total: Measure::Counting(_),
                ..
            } => false,
            Report::Progress {
                total: Measure::Final(_) | Measure::NoAccess,
                ..
            } => true,
        }
    }
}
