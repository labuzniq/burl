use std::{io, os::unix::fs::MetadataExt, path::Path};

use crate::{
    disk::{Found, Reader, What},
    model::{Entry, FileId, Kind},
    volumes::Volumes,
};

/// The directories directly inside `path`, by name.
/// Those on another disk and second ways to the same directory are among them.
pub fn directories(path: &Path) -> io::Result<Vec<Entry>> {
    let volumes = Volumes::load();
    let mut entries = Vec::new();
    Reader::new().read(path, |found| {
        if let What::Dir { mounted, .. } = found.what {
            let kind = volumes.kind(&path.join(found.name), mounted);
            entries.push(entry(path, &found, kind));
        }
    })?;
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

pub(crate) fn entry(dir: &Path, found: &Found, kind: Kind) -> Entry {
    let mut id = found.id;
    // getattrlistbulk returns the id of the directory that a firmlink or a mount point covers.
    // lstat returns the visible one, but it can block on another disk that does not answer.
    if let What::Dir { mounted, firmlink } = found.what
        && (mounted || firmlink)
        && kind != Kind::OtherDisk
        && let Ok(visible) = dir.join(found.name).symlink_metadata()
    {
        id = FileId {
            device: visible.dev() as i32,
            inode: visible.ino(),
        };
    }
    Entry {
        name: found.name.to_owned(),
        id,
        kind,
    }
}
