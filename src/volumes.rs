use std::{
    collections::HashMap,
    ffi::{CStr, OsStr},
    fs, mem,
    os::unix::{
        ffi::OsStrExt,
        fs::{FileTypeExt, MetadataExt},
    },
    path::{Path, PathBuf},
    ptr,
};

use crate::model::Kind;

const DATA: &str = "/System/Volumes/Data";

pub(crate) struct Volumes {
    mounts: Vec<Mount>,
    short_paths: HashMap<PathBuf, PathBuf>,
}

struct Mount {
    source: PathBuf,
    path: PathBuf,
    volume: Option<ApfsVolume>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ApfsVolume {
    container: u32,
    index: u32,
}

pub fn mount_points() -> Vec<PathBuf> {
    mounts().into_iter().map(|mount| mount.path).collect()
}

/// macOS gives the device number of a disk that left to the next one, but it makes a new node in
/// `/dev` for each disk that comes, and an inode there is never used again. A volume that has no
/// node, such as a network volume, keeps its device number.
pub(crate) fn lasting_number(device: i32) -> u64 {
    let nodes = mounts()
        .into_iter()
        .filter_map(|mount| mount.source.symlink_metadata().ok());
    nodes
        .filter(|node| node.file_type().is_block_device())
        .find(|node| node.rdev() as i32 == device)
        .map_or(device as u64, |node| node.ino())
}

impl Volumes {
    pub fn load() -> Volumes {
        let firmlinks = fs::read_to_string("/usr/share/firmlinks").unwrap_or_default();
        Volumes {
            mounts: mounts(),
            short_paths: short_paths(&firmlinks, |short| short.symlink_metadata().is_ok()),
        }
    }

    pub fn kind(&self, path: &Path, mounted: bool) -> Kind {
        if let Some(short) = self.short_paths.get(path) {
            return Kind::SameAs(short.clone());
        }
        if !mounted {
            return Kind::Dir;
        }
        let volume = self.volume_at(path);
        if volume.is_none() || volume.map(|v| v.container) != self.startup_container() {
            return Kind::OtherDisk;
        }
        match self.mounts.iter().find(|mount| mount.volume == volume) {
            Some(first) if first.path != path => Kind::SameAs(first.path.clone()),
            _ => Kind::Dir,
        }
    }

    fn startup_container(&self) -> Option<u32> {
        self.volume_at(Path::new("/")).map(|v| v.container)
    }

    fn volume_at(&self, path: &Path) -> Option<ApfsVolume> {
        let top = self.mounts.iter().rev().find(|mount| mount.path == path);
        top.and_then(|mount| mount.volume)
    }
}

impl ApfsVolume {
    // macOS names a volume /dev/disk3s1, the snapshot it starts from /dev/disk3s1s1,
    // and any other mounted snapshot name@/dev/disk3s1.
    fn parse(filesystem: &str, source: &str) -> Option<ApfsVolume> {
        if filesystem != "apfs" {
            return None;
        }
        let (_, disk) = source.rsplit_once("/dev/disk")?;
        let mut numbers = disk.split('s').map(str::parse);
        Some(ApfsVolume {
            container: numbers.next()?.ok()?,
            index: numbers.next()?.ok()?,
        })
    }
}

// macOS lists firmlinks that are not in use, so the short path may not exist.
fn short_paths(firmlinks: &str, exists: impl Fn(&Path) -> bool) -> HashMap<PathBuf, PathBuf> {
    firmlinks
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(short, _)| exists(Path::new(short)))
        .map(|(short, target)| (Path::new(DATA).join(target), PathBuf::from(short)))
        .collect()
}

fn mounts() -> Vec<Mount> {
    let count = unsafe { libc::getfsstat(ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    let capacity = usize::try_from(count).unwrap_or(0) + 16;
    let mut table: Vec<libc::statfs> = Vec::with_capacity(capacity);
    unsafe {
        let filled = libc::getfsstat(
            table.as_mut_ptr(),
            (capacity * mem::size_of::<libc::statfs>()) as i32,
            libc::MNT_NOWAIT,
        );
        table.set_len(usize::try_from(filled).unwrap_or(0));
    }
    table
        .iter()
        .map(|mount| {
            let text = |field: &[libc::c_char]| unsafe {
                CStr::from_ptr(field.as_ptr()).to_bytes().to_vec()
            };
            let filesystem = text(&mount.f_fstypename);
            let source = text(&mount.f_mntfromname);
            Mount {
                source: PathBuf::from(OsStr::from_bytes(&source)),
                path: PathBuf::from(OsStr::from_bytes(&text(&mount.f_mntonname))),
                volume: ApfsVolume::parse(
                    &String::from_utf8_lossy(&filesystem),
                    &String::from_utf8_lossy(&source),
                ),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volumes() -> Volumes {
        let mounts = [
            ("apfs", "/dev/disk3s1s1", "/"),
            ("devfs", "devfs", "/dev"),
            ("apfs", "/dev/disk3s6", "/System/Volumes/VM"),
            ("apfs", "/dev/disk3s4", "/System/Volumes/Update"),
            ("apfs", "/dev/disk1s1", "/System/Volumes/iSCPreboot"),
            ("apfs", "/dev/disk3s5", "/System/Volumes/Data"),
            ("autofs", "map auto_home", "/System/Volumes/Data/home"),
            ("apfs", "/dev/disk3s1", "/System/Volumes/Update/mnt1"),
            ("apfs", "backup@/dev/disk3s5", "/Volumes/Snapshot"),
            ("hfs", "/dev/disk3s7", "/Volumes/Image"),
            ("apfs", "/dev/disk30s1", "/Volumes/Stick"),
        ];
        Volumes {
            mounts: mounts
                .map(|(filesystem, source, path)| Mount {
                    source: source.into(),
                    path: path.into(),
                    volume: ApfsVolume::parse(filesystem, source),
                })
                .into(),
            short_paths: short_paths(
                "/Users\tUsers\n/usr/local\tusr/local\n/pkg\tpkg\n",
                |short| short != Path::new("/pkg"),
            ),
        }
    }

    fn mounted(path: &str) -> Kind {
        volumes().kind(Path::new(path), true)
    }

    fn plain(path: &str) -> Kind {
        volumes().kind(Path::new(path), false)
    }

    #[test]
    fn volumes_of_the_startup_disk_are_part_of_the_total() {
        assert_eq!(mounted("/System/Volumes/VM"), Kind::Dir);
        assert_eq!(mounted("/System/Volumes/Data"), Kind::Dir);
    }

    #[test]
    fn everything_else_that_is_mounted_is_another_disk() {
        for path in [
            "/dev",
            "/System/Volumes/iSCPreboot",
            "/System/Volumes/Data/home",
            "/Volumes/Image",
            "/Volumes/Stick",
            "/Volumes/MountedAfterTheTableWasRead",
        ] {
            assert_eq!(mounted(path), Kind::OtherDisk, "{path}");
        }
    }

    #[test]
    fn a_volume_counts_once() {
        assert_eq!(
            mounted("/System/Volumes/Update/mnt1"),
            Kind::SameAs("/".into())
        );
        assert_eq!(
            mounted("/Volumes/Snapshot"),
            Kind::SameAs("/System/Volumes/Data".into())
        );
    }

    #[test]
    fn a_firmlink_counts_at_its_short_path() {
        assert_eq!(plain("/Users"), Kind::Dir);
        assert_eq!(
            plain("/System/Volumes/Data/Users"),
            Kind::SameAs("/Users".into())
        );
        assert_eq!(
            plain("/System/Volumes/Data/usr/local"),
            Kind::SameAs("/usr/local".into())
        );
        assert_eq!(plain("/System/Volumes/Data/usr"), Kind::Dir);
    }

    #[test]
    fn a_firmlink_that_is_not_in_use_hides_nothing() {
        assert_eq!(plain("/System/Volumes/Data/pkg"), Kind::Dir);
    }
}
