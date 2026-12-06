use std::{
    error,
    ffi::{OsStr, OsString},
    fmt, io,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::ffi::OsStringExt,
    },
    path::{self, Path, PathBuf},
    sync::LazyLock,
    vec,
};

use objc2_foundation::{NSFileManager, NSURL};
use regex::{Captures, Regex};
use rustix::{
    fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, Stat, fstat, openat, statat, unlinkat},
    io::Errno,
};
use unicode_normalization::UnicodeNormalization;

use crate::{
    model::{FileId, Kind, Located},
    volumes::mount_points,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Trash,
    Erase,
}

#[derive(Debug)]
pub enum Stopped {
    Refused(Refusal),
    Failed(Failure),
}

/// Removes `entry` if it is still the one that the question showed, and if nothing is mounted on it
/// or inside it now.
pub fn remove(how: How, entry: &Located) -> Result<(), Stopped> {
    let target = Target::new(&entry.path, entry.id, &entry.kind, &mount_points())
        .map_err(Stopped::Refused)?;
    match how {
        How::Trash => trash(target).map(drop),
        How::Erase => erase(target),
    }
    .map_err(Stopped::Failed)
}

pub fn is_administrator() -> bool {
    unsafe { libc::geteuid() == 0 }
}

/// One entry that may be removed. [`Target::new`] is the only way to make one.
#[derive(Debug)]
pub struct Target {
    path: PathBuf,
    id: FileId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Administrator,
    Root,
    MountPoint,
    HoldsMountPoint(PathBuf),
    OtherDisk,
    SameAs(PathBuf),
}

impl Refusal {
    pub fn of(kind: &Kind) -> Result<(), Refusal> {
        match kind {
            Kind::OtherDisk => Err(Refusal::OtherDisk),
            Kind::SameAs(first) => Err(Refusal::SameAs(first.clone())),
            Kind::File | Kind::Dir => Ok(()),
        }
    }
}

#[derive(Debug)]
pub struct Failure {
    /// The entry that could not be removed: the target or something below it.
    pub path: PathBuf,
    pub cause: Cause,
    pub partly_gone: bool,
}

#[derive(Debug)]
pub enum Cause {
    Replaced,
    OtherVolume,
    AlreadyInTrash,
    Io(io::Error),
    TrashRefused(String),
}

impl Target {
    /// Checks the entry at `path`, which the question showed with `id` and `kind`.
    ///
    /// Entries are compared by their identity on the disk, so another spelling of a path hides nothing.
    /// This reads the disk and can wait for a volume that does not answer.
    pub fn new(
        path: &Path,
        id: FileId,
        kind: &Kind,
        mount_points: &[PathBuf],
    ) -> Result<Self, Refusal> {
        if is_administrator() {
            return Err(Refusal::Administrator);
        }
        Refusal::of(kind)?;
        let path = resolve_parent(path);
        let ids = [Some(id), FileId::at(&path).ok()];
        let is_target = |other: &Path| FileId::at(other).is_ok_and(|id| ids.contains(&Some(id)));
        if is_target(Path::new("/")) {
            return Err(Refusal::Root);
        }
        let mount_points: Vec<_> = mount_points
            .iter()
            .map(|mount| mount.canonicalize().unwrap_or_else(|_| mount.clone()))
            .collect();
        if mount_points.iter().any(|mount| is_target(mount)) {
            return Err(Refusal::MountPoint);
        }
        match mount_points
            .into_iter()
            .find(|mount| mount.ancestors().skip(1).any(is_target))
        {
            Some(mount) => Err(Refusal::HoldsMountPoint(mount)),
            None => Ok(Self { path, id }),
        }
    }

    fn stat(&self) -> Result<Stat, Failure> {
        match FileId::at(&self.path) {
            Ok(id) if id == self.id => statat(CWD, &self.path, AtFlags::SYMLINK_NOFOLLOW)
                .map_err(|error| self.untouched(error.into())),
            Ok(_) => Err(self.untouched(Cause::Replaced)),
            Err(error) => Err(self.untouched(Cause::Io(error))),
        }
    }

    fn untouched(&self, cause: Cause) -> Failure {
        Failure {
            path: self.path.clone(),
            cause,
            partly_gone: false,
        }
    }
}

/// Moves the entry to the Trash and returns its path there, if macOS tells it.
///
/// A symbolic link is moved itself, never what it points to.
pub fn trash(target: Target) -> Result<Option<PathBuf>, Failure> {
    let url =
        NSURL::from_file_path(&target.path).ok_or_else(|| target.untouched(Errno::INVAL.into()))?;
    let mut trashed = None;
    target.stat()?;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut trashed))
        .map_err(|error| {
            target.untouched(Cause::TrashRefused(
                error.localizedDescription().to_string(),
            ))
        })?;
    if FileId::at(&target.path).is_ok_and(|id| id == target.id) {
        return Err(target.untouched(Cause::AlreadyInTrash));
    }
    Ok(trashed.and_then(|url| url.to_file_path()))
}

/// Deletes the entry and everything below it for good, and stops at the first failure.
///
/// A symbolic link is deleted itself, never what it points to. Other volumes are left alone.
pub fn erase(target: Target) -> Result<(), Failure> {
    let stat = target.stat()?;
    let mut eraser = Eraser {
        device: stat.st_dev,
        path: target.path,
        erased_any: false,
    };
    eraser.erase(&stat).map_err(|cause| Failure {
        path: eraser.path,
        cause,
        partly_gone: eraser.erased_any,
    })
}

/// Says whether the person typed the name of the entry.
///
/// Both are compared as [`shown_name`] gives them, so what is on the screen can be typed and the
/// real name can be pasted. Composed and decomposed letters are equal, and so is an emoji with and
/// without the character that asks for its colors.
pub fn name_matches(typed: &str, name: &OsStr) -> bool {
    let [typed, name] =
        [typed.as_ref(), name].map(|name| shown_name(name).replace(['\u{fe0e}', '\u{fe0f}'], ""));
    !typed.is_empty() && typed.nfc().eq(name.nfc())
}

/// The name in a form that a terminal can show and a person can type.
///
/// Each character that is invisible or changes the direction of the text becomes `?`, unless it is
/// part of an emoji, and so does each byte sequence that is not UTF-8. Each kind of space becomes a
/// plain one.
pub fn shown_name(name: &OsStr) -> String {
    static EMOJI_OR_INVISIBLE: LazyLock<Regex> = LazyLock::new(|| {
        let one = r"\p{Extended_Pictographic}\p{Emoji_Modifier}?[\u{fe0e}\u{fe0f}]?";
        let emoji = format!(r"{one}(?:\u{{200d}}{one})*|[0-9#*]\u{{fe0f}}\u{{20e3}}");
        Regex::new(&format!(
            r"(?<emoji>{emoji})|\p{{Default_Ignorable_Code_Point}}"
        ))
        .unwrap()
    });
    let name = name.to_string_lossy();
    let name = EMOJI_OR_INVISIBLE.replace_all(&name, |found: &Captures| {
        let emoji = found.name("emoji");
        emoji.map_or("?", |emoji| emoji.as_str()).to_owned()
    });
    let shown = |c: char| match c {
        char::REPLACEMENT_CHARACTER => '?',
        c if c.is_control() => '?',
        c if c.is_whitespace() => ' ',
        c => c,
    };
    name.chars().map(shown).collect()
}

struct Eraser {
    device: i32,
    path: PathBuf,
    erased_any: bool,
}

struct Level {
    identity: (i32, u64),
    names: vec::IntoIter<OsString>,
}

impl Eraser {
    fn erase(&mut self, stat: &Stat) -> Result<(), Cause> {
        let target = self.path.clone();
        if !is_dir(stat) {
            return self.unlink(CWD, &target, AtFlags::empty());
        }
        let mut dir = open(CWD, &target, identity(stat))?;
        let mut levels = vec![Level::read(&dir, stat)?];
        while let Some(level) = levels.last_mut() {
            if let Some(name) = level.names.next() {
                self.path.push(&name);
                if let Some((below, level)) = unless_gone(self.enter_or_unlink(&dir, &name))? {
                    dir = below;
                    levels.push(level);
                    continue;
                }
            } else {
                levels.pop();
                let Some(above) = levels.last() else {
                    break;
                };
                dir = open(&dir, "..".as_ref(), above.identity)?;
                let name = self.path.file_name().unwrap_or_default().to_owned();
                unless_gone(self.unlink(dir.as_fd(), name.as_ref(), AtFlags::REMOVEDIR))?;
            }
            self.path.pop();
        }
        self.unlink(CWD, &target, AtFlags::REMOVEDIR)
    }

    fn enter_or_unlink(
        &mut self,
        dir: &OwnedFd,
        name: &OsStr,
    ) -> Result<Option<(OwnedFd, Level)>, Cause> {
        let stat = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if stat.st_dev != self.device {
            return Err(Cause::OtherVolume);
        }
        if !is_dir(&stat) {
            self.unlink(dir.as_fd(), name.as_ref(), AtFlags::empty())?;
            return Ok(None);
        }
        let below = open(dir, name.as_ref(), identity(&stat))?;
        let level = Level::read(&below, &stat)?;
        Ok(Some((below, level)))
    }

    fn unlink(&mut self, dir: BorrowedFd, name: &Path, flags: AtFlags) -> Result<(), Cause> {
        unlinkat(dir, name, flags)?;
        self.erased_any = true;
        Ok(())
    }
}

impl Level {
    fn read(dir: &OwnedFd, stat: &Stat) -> Result<Level, Cause> {
        let mut names = Vec::new();
        for entry in Dir::read_from(dir)? {
            let name = entry?.file_name().to_bytes().to_owned();
            if name != b"." && name != b".." {
                names.push(OsString::from_vec(name));
            }
        }
        Ok(Level {
            identity: identity(stat),
            names: names.into_iter(),
        })
    }
}

fn open(dir: impl AsFd, name: &Path, expected: (i32, u64)) -> Result<OwnedFd, Cause> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let opened = openat(dir, name, flags, Mode::empty())?;
    if identity(&fstat(&opened)?) == expected {
        Ok(opened)
    } else {
        Err(Cause::Replaced)
    }
}

fn unless_gone<T: Default>(result: Result<T, Cause>) -> Result<T, Cause> {
    match result {
        Err(Cause::Io(error)) if error.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        result => result,
    }
}

fn is_dir(stat: &Stat) -> bool {
    FileType::from_raw_mode(stat.st_mode) == FileType::Directory
}

fn resolve_parent(path: &Path) -> PathBuf {
    let path = path::absolute(path).unwrap_or_else(|_| path.to_owned());
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => parent.canonicalize().map(|parent| parent.join(name)),
        _ => path.canonicalize(),
    }
    .unwrap_or(path)
}

fn identity(stat: &Stat) -> (i32, u64) {
    (stat.st_dev, stat.st_ino)
}

impl From<Errno> for Cause {
    fn from(error: Errno) -> Self {
        Self::Io(error.into())
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Administrator => {
                f.write_str("burl has administrator rights now, and they are only for measuring")
            }
            Self::Root => f.write_str("this is the root of the disk"),
            Self::MountPoint => f.write_str("a volume is mounted here"),
            Self::HoldsMountPoint(mount) => {
                let mount = shown_name(mount.as_os_str());
                write!(f, "a volume is mounted inside it, at {mount}")
            }
            Self::OtherDisk => f.write_str("this is another disk"),
            Self::SameAs(first) => {
                let first = shown_name(first.as_os_str());
                write!(f, "this is a second way to {first}")
            }
        }
    }
}

impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Replaced => f.write_str("something else is now at this path"),
            Self::OtherVolume => f.write_str("another volume is mounted here"),
            Self::AlreadyInTrash => f.write_str("it is already in the Trash"),
            // macOS returns EDEADLK for a directory that it would have to download first.
            Self::Io(error) if error.raw_os_error() == Some(libc::EDEADLK) => {
                f.write_str("its content is only in iCloud, and burl does not download it")
            }
            Self::Io(error) => write!(f, "{error}"),
            Self::TrashRefused(message) => f.write_str(&shown_name(message.as_ref())),
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let path = shown_name(self.path.as_os_str());
        write!(f, "cannot remove {path}: {}", self.cause)?;
        if self.partly_gone {
            f.write_str("; part of the directory is already gone")?;
        }
        Ok(())
    }
}

impl error::Error for Refusal {}
impl error::Error for Failure {}
