use std::{
    collections::BTreeMap,
    env,
    ffi::{OsStr, OsString},
    fs::{self, DirBuilder, OpenOptions},
    io::{self, Write},
    ops::{Bound, RangeInclusive},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{DirBuilderExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::model::{Remembered, Size};

const MAGIC: &[u8; 8] = b"burl\0\0\0\x01";
const SMALLEST_SAVED: u64 = 1_000_000;

#[derive(Default)]
pub struct Memory {
    sizes: BTreeMap<OsString, Remembered>,
}

impl Memory {
    pub fn file() -> Option<PathBuf> {
        Some(PathBuf::from(env::var_os("HOME")?).join("Library/Caches/burl/sizes"))
    }

    /// A missing or damaged file means that nothing is remembered.
    pub fn load(file: &Path) -> Memory {
        let sizes = fs::read(file).ok().and_then(|bytes| parse(&bytes));
        Memory {
            sizes: sizes.unwrap_or_default(),
        }
    }

    pub fn get(&self, path: &Path) -> Option<Remembered> {
        self.sizes.get(path.as_os_str()).copied()
    }

    pub fn record(&mut self, path: PathBuf, remembered: Remembered) {
        self.sizes.insert(path.into_os_string(), remembered);
    }

    /// Forgets `path`, every directory below it and every directory above it.
    pub fn forget(&mut self, path: &Path) {
        for above in path.ancestors() {
            self.sizes.remove(above.as_os_str());
        }
        self.forget_tree(path);
    }

    pub fn forget_tree(&mut self, path: &Path) {
        self.sizes.remove(path.as_os_str());
        self.forget_below(path, |_, _| true);
    }

    /// Forgets the directories below `path` that a walk which ran during `walk` did not find.
    /// Those on `other_disks` stay, because the walk did not look there.
    pub fn forget_unseen(
        &mut self,
        path: &Path,
        walk: RangeInclusive<SystemTime>,
        other_disks: &[PathBuf],
    ) {
        self.forget_below(path, |below, remembered| {
            !walk.contains(&remembered.at)
                && !other_disks.iter().any(|disk| below.starts_with(disk))
        });
    }

    fn forget_below(&mut self, path: &Path, goes: impl Fn(&Path, &Remembered) -> bool) {
        let mut below = path.as_os_str().to_owned();
        if path.parent().is_some() {
            below.push("/");
        }
        let from = (Bound::Excluded(below.as_os_str()), Bound::Unbounded);
        let gone: Vec<OsString> = self
            .sizes
            .range::<OsStr, _>(from)
            .take_while(|(path, _)| path.as_bytes().starts_with(below.as_bytes()))
            .filter(|(path, remembered)| goes(Path::new(path), remembered))
            .map(|(path, _)| path.clone())
            .collect();
        for path in gone {
            self.sizes.remove(&path);
        }
    }

    /// Writes the directories of 1 MB or more.
    pub fn save(&self, file: &Path) -> io::Result<()> {
        if let Some(folder) = file.parent() {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(folder)?;
        }
        let unfinished = file.with_extension(process::id().to_string());
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&unfinished)?
            .write_all(&self.encode())?;
        fs::rename(unfinished, file)
    }

    fn encode(&self) -> Vec<u8> {
        let mut records = Vec::new();
        for (path, Remembered { size, at }) in &self.sizes {
            if size.bytes < SMALLEST_SAVED {
                continue;
            }
            let at = at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
            records.extend((path.len() as u32).to_le_bytes());
            records.extend(path.as_bytes());
            records.extend(size.bytes.to_le_bytes());
            records.extend(size.unread_dirs.to_le_bytes());
            records.extend(at.to_le_bytes());
        }
        [&MAGIC[..], &checksum(&records).to_le_bytes(), &records].concat()
    }
}

fn parse(bytes: &[u8]) -> Option<BTreeMap<OsString, Remembered>> {
    let mut rest = bytes.strip_prefix(MAGIC)?;
    if u64::from_le_bytes(take(&mut rest)?) != checksum(rest) {
        return None;
    }
    let mut sizes = Vec::new();
    while !rest.is_empty() {
        let length = u32::from_le_bytes(take(&mut rest)?) as usize;
        let (path, after) = rest.split_at_checked(length)?;
        rest = after;
        let size = Size {
            bytes: u64::from_le_bytes(take(&mut rest)?),
            unread_dirs: u32::from_le_bytes(take(&mut rest)?),
        };
        let since_epoch = Duration::from_secs(u64::from_le_bytes(take(&mut rest)?));
        let at = UNIX_EPOCH.checked_add(since_epoch)?;
        sizes.push((OsString::from_vec(path.to_vec()), Remembered { size, at }));
    }
    Some(sizes.into_iter().collect())
}

fn take<const N: usize>(bytes: &mut &[u8]) -> Option<[u8; N]> {
    let (taken, rest) = bytes.split_first_chunk()?;
    *bytes = rest;
    Some(*taken)
}

fn checksum(bytes: &[u8]) -> u64 {
    let mix = |hash: u64, word: u64| (hash ^ word).wrapping_mul(0x0100_0000_01b3).rotate_left(29);
    let (words, rest) = bytes.as_chunks();
    let hash = words.iter().fold(bytes.len() as u64, |hash, word| {
        mix(hash, u64::from_le_bytes(*word))
    });
    rest.iter()
        .fold(hash, |hash, byte| mix(hash, (*byte).into()))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn seconds(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    fn remembered(bytes: u64, at: u64) -> Remembered {
        Remembered {
            size: Size {
                bytes,
                unread_dirs: 2,
            },
            at: seconds(at),
        }
    }

    fn memory(entries: &[(&str, u64, u64)]) -> Memory {
        let mut memory = Memory::default();
        for (path, bytes, at) in entries {
            memory.record(path.into(), remembered(*bytes, *at));
        }
        memory
    }

    fn paths(memory: &Memory) -> Vec<&str> {
        memory.sizes.keys().filter_map(|p| p.to_str()).collect()
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let folder = env::temp_dir().join(format!("burl-{}-{name}", process::id()));
            let _ = fs::remove_dir_all(&folder);
            Folder(folder)
        }

        fn file(&self) -> PathBuf {
            self.0.join("burl/sizes")
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_saved_size_comes_back() {
        let folder = Folder::new("round-trip");
        let odd = PathBuf::from(OsString::from_vec(b"/a/\xff\n b".to_vec()));
        let mut memory = memory(&[("/", 9_000_000, 5), ("/a", 1_000_000, 6)]);
        memory.record(odd.clone(), remembered(2_000_000, 7));
        memory.save(&folder.file()).unwrap();

        let loaded = Memory::load(&folder.file());
        assert_eq!(loaded.sizes, memory.sizes);
        assert_eq!(loaded.get(&odd), Some(remembered(2_000_000, 7)));
    }

    #[test]
    fn only_directories_of_one_megabyte_are_saved() {
        let folder = Folder::new("smallest");
        let memory = memory(&[("/big", 1_000_000, 5), ("/small", 999_999, 5)]);
        assert!(memory.get(Path::new("/small")).is_some());
        memory.save(&folder.file()).unwrap();
        assert_eq!(paths(&Memory::load(&folder.file())), ["/big"]);
    }

    #[test]
    fn only_the_person_can_read_the_file_and_no_other_file_is_left() {
        let folder = Folder::new("mode");
        let memory = memory(&[("/a", 1_000_000, 5)]);
        memory.save(&folder.file()).unwrap();
        memory.save(&folder.file()).unwrap();
        let mode = fs::metadata(folder.file()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let files = fs::read_dir(folder.file().parent().unwrap()).unwrap();
        assert_eq!(files.count(), 1);
    }

    #[test]
    fn damaged_or_missing_bytes_mean_nothing_is_remembered() {
        let folder = Folder::new("damaged");
        assert!(paths(&Memory::load(&folder.file())).is_empty());

        let good = memory(&[("/a", 1_000_000, 5), ("/b", 2_000_000, 6)]).encode();
        assert_eq!(parse(&good).unwrap().len(), 2);
        for length in 0..good.len() {
            assert_eq!(parse(&good[..length]), None, "cut at {length}");
        }
        for index in 0..good.len() {
            let mut damaged = good.clone();
            damaged[index] ^= 0x10;
            assert_eq!(parse(&damaged), None, "damaged at {index}");
        }
    }

    #[test]
    fn forget_takes_the_directory_and_what_is_below_and_above_it() {
        let mut memory = memory(&[
            ("/", 1, 5),
            ("/a", 1, 5),
            ("/a/b", 1, 5),
            ("/a/b/c", 1, 5),
            ("/a/b-side", 1, 5),
            ("/a/bc", 1, 5),
            ("/d", 1, 5),
        ]);
        memory.forget(Path::new("/a/b"));
        assert_eq!(paths(&memory), ["/a/b-side", "/a/bc", "/d"]);
    }

    #[test]
    fn a_walk_forgets_the_directories_it_did_not_find() {
        let mut sizes = memory(&[
            ("/a", 1, 5),
            ("/a/gone", 1, 5),
            ("/a/gone with a wrong date", 1, 99),
            ("/a/new", 1, 9),
            ("/b", 1, 5),
        ]);
        sizes.forget_unseen(Path::new("/a"), seconds(8)..=seconds(9), &[]);
        assert_eq!(paths(&sizes), ["/a", "/a/new", "/b"]);
        sizes.forget_unseen(Path::new("/"), seconds(8)..=seconds(9), &[]);
        assert_eq!(paths(&sizes), ["/a/new"]);
    }
}
