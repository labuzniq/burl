use std::{io, path::Path};

use crate::{
    disk::{Reader, What},
    model::Entry,
    volumes::Volumes,
};

/// The directories directly inside `path`, by name.
/// Those on another disk and second ways to the same directory are among them.
pub fn directories(path: &Path) -> io::Result<Vec<Entry>> {
    let volumes = Volumes::load();
    let mut entries = Vec::new();
    Reader::new().read(path, |found| {
        if let What::Dir { mounted } = found.what {
            entries.push(Entry {
                name: found.name.to_owned(),
                id: found.id,
                kind: volumes.kind(&path.join(found.name), mounted),
            });
        }
    })?;
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}
