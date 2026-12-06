use std::{
    ffi::OsStr,
    fs::{File, Metadata, OpenOptions},
    io,
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    },
    path::Path,
    sync::Once,
};

use libc::{
    ATTR_BIT_MAP_COUNT, ATTR_CMN_CRTIME, ATTR_CMN_DEVID, ATTR_CMN_FILEID, ATTR_CMN_FLAGS,
    ATTR_CMN_NAME, ATTR_CMN_OBJTYPE, ATTR_CMN_RETURNED_ATTRS, ATTR_CMNEXT_CLONEID,
    ATTR_CMNEXT_EXT_FLAGS, ATTR_DIR_MOUNTSTATUS, ATTR_FILE_ALLOCSIZE, ATTR_FILE_LINKCOUNT,
    FSOPT_ATTR_CMN_EXTENDED,
};

use crate::{
    model::{FileId, nanoseconds},
    volumes,
};

const ATTR_CMN_ERROR: u32 = 0x2000_0000;
const EF_MAY_SHARE_BLOCKS: u64 = 1;
const SF_FIRMLINK: u32 = 0x0080_0000;
const VDIR: u32 = 2;
const APFS_ROOT_DIR: u64 = 2;
const BUFFER_BYTES: usize = 128 * 1024;

pub struct Found<'a> {
    pub name: &'a OsStr,
    pub id: FileId,
    pub what: What,
}

#[derive(Clone, Copy)]
pub enum What {
    File { bytes: u64, shared: Option<Storage> },
    Dir(Dir),
    Unreadable,
}

#[derive(Clone, Copy)]
pub struct Dir {
    pub mounted: bool,
    pub firmlink: bool,
    grafted: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Storage {
    device: i32,
    id: u64,
}

pub struct Reader {
    buffer: Vec<u8>,
    volumes: Vec<(i32, u64)>,
}

impl Reader {
    pub fn new() -> Reader {
        never_download();
        Reader {
            buffer: vec![0; BUFFER_BYTES],
            volumes: Vec::new(),
        }
    }

    pub fn read(&mut self, path: &Path, each: impl FnMut(Found)) -> io::Result<()> {
        match self.read_local(path, each) {
            // macOS refuses to open a directory that it would have to download with EDEADLK.
            Err(error) if error.raw_os_error() == Some(libc::EDEADLK) => Ok(()),
            result => result,
        }
    }

    fn read_local(&mut self, path: &Path, mut each: impl FnMut(Found)) -> io::Result<()> {
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)?;
        let mut below_image_root = None;
        loop {
            let count = match fill(&dir, &mut self.buffer) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                result => result?,
            };
            if count == 0 {
                return Ok(());
            }
            let mut rest = self.buffer.as_slice();
            for _ in 0..count {
                let length = u32::from_ne_bytes(*rest.first_chunk().unwrap()) as usize;
                let (record, next) = rest.split_at(length);
                let Parsed {
                    mut found,
                    device,
                    in_full,
                } = parse(&record[4..]);
                found.id.volume = volume_number(&mut self.volumes, device);
                if !in_full && let Ok(metadata) = path.join(found.name).symlink_metadata() {
                    found.take_from(&metadata);
                }
                if let What::Dir(child) = &mut found.what
                    && child.grafted
                {
                    child.mounted |=
                        !*below_image_root.get_or_insert_with(|| is_below_image_root(&dir));
                }
                each(found);
                rest = next;
            }
        }
    }
}

fn volume_number(known: &mut Vec<(i32, u64)>, device: i32) -> u64 {
    if let Some((_, number)) = known.iter().find(|(other, _)| *other == device) {
        return *number;
    }
    let number = volumes::lasting_number(device);
    known.push((device, number));
    number
}

impl Found<'_> {
    fn take_from(&mut self, metadata: &Metadata) {
        self.id = FileId::on(self.id.volume, metadata);
        if !metadata.is_dir() {
            let bytes = metadata.blocks() * 512;
            self.what = What::File {
                bytes,
                shared: (bytes > 0 && metadata.nlink() > 1).then(|| Storage {
                    device: metadata.dev() as i32,
                    id: metadata.ino(),
                }),
            };
        }
    }
}

fn fill(dir: &File, buffer: &mut [u8]) -> io::Result<usize> {
    let mut wanted = libc::attrlist {
        bitmapcount: ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: ATTR_CMN_RETURNED_ATTRS
            | ATTR_CMN_ERROR
            | ATTR_CMN_NAME
            | ATTR_CMN_DEVID
            | ATTR_CMN_OBJTYPE
            | ATTR_CMN_CRTIME
            | ATTR_CMN_FLAGS
            | ATTR_CMN_FILEID,
        volattr: 0,
        dirattr: ATTR_DIR_MOUNTSTATUS,
        fileattr: ATTR_FILE_LINKCOUNT | ATTR_FILE_ALLOCSIZE,
        forkattr: ATTR_CMNEXT_CLONEID | ATTR_CMNEXT_EXT_FLAGS,
    };
    let count = unsafe {
        libc::getattrlistbulk(
            dir.as_raw_fd(),
            (&raw mut wanted).cast(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            FSOPT_ATTR_CMN_EXTENDED.into(),
        )
    };
    usize::try_from(count).map_err(|_| io::Error::last_os_error())
}

struct Parsed<'a> {
    found: Found<'a>,
    device: i32,
    in_full: bool,
}

// macOS packs the attributes in this order and leaves out the ones that a volume does not have.
// FAT has no allocated size. FAT and exFAT have no id of their own for an empty file, so macOS makes
// one up, and another one for lstat.
fn parse(record: &[u8]) -> Parsed<'_> {
    let mut fields = Fields(record);
    let common = fields.u32();
    let _volume = fields.u32();
    let dir = fields.u32();
    let file = fields.u32();
    let extended = fields.u32();

    let error = fields.u32_if(common & ATTR_CMN_ERROR);
    let name = if common & ATTR_CMN_NAME != 0 {
        fields.name()
    } else {
        OsStr::new("")
    };
    let device = fields.u32_if(common & ATTR_CMN_DEVID).unwrap_or(0) as i32;
    let object = fields.u32_if(common & ATTR_CMN_OBJTYPE);
    let created = (common & ATTR_CMN_CRTIME != 0)
        .then(|| nanoseconds(fields.u64() as i64, fields.u64() as i64));
    let flags = fields.u32_if(common & ATTR_CMN_FLAGS).unwrap_or(0);
    let inode = fields.u64_if(common & ATTR_CMN_FILEID).unwrap_or(0);
    let mount_status = fields.u32_if(dir & ATTR_DIR_MOUNTSTATUS).unwrap_or(0);
    let links = fields.u32_if(file & ATTR_FILE_LINKCOUNT).unwrap_or(1);
    let bytes = fields.u64_if(file & ATTR_FILE_ALLOCSIZE);
    let clone = fields.u64_if(extended & ATTR_CMNEXT_CLONEID);
    let sharing = fields.u64_if(extended & ATTR_CMNEXT_EXT_FLAGS).unwrap_or(0);

    let what = match (object, bytes) {
        (Some(VDIR), _) => What::Dir(Dir {
            mounted: mount_status != 0,
            firmlink: flags & SF_FIRMLINK != 0,
            grafted: clone.is_some_and(|id| differs(id, inode)),
        }),
        (Some(_), Some(bytes)) => What::File {
            bytes,
            shared: (bytes > 0 && (links > 1 || sharing & EF_MAY_SHARE_BLOCKS != 0)).then(|| {
                Storage {
                    device,
                    id: clone.filter(|id| *id != 0).unwrap_or(inode),
                }
            }),
        },
        _ => What::Unreadable,
    };
    let failed = error.unwrap_or(0) != 0;
    let is_dir = object == Some(VDIR);
    let in_full = created.is_some() && (is_dir || clone.is_some() || bytes.unwrap_or(0) > 0);
    Parsed {
        found: Found {
            name,
            id: FileId {
                volume: 0,
                inode,
                created: created.unwrap_or(0),
            },
            what: if failed { What::Unreadable } else { what },
        },
        device,
        in_full: in_full || failed || mount_status != 0,
    }
}

// macOS shows the content of some disk images, such as the cryptexes of the system, inside a
// volume without mounting them. The image file already takes the space. Only in such an image does
// a directory have a clone id that is not its file id: the clone id is the file id in the image.
fn is_below_image_root(dir: &File) -> bool {
    let mut wanted = libc::attrlist {
        bitmapcount: ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: ATTR_CMN_FILEID,
        volattr: 0,
        dirattr: 0,
        fileattr: 0,
        forkattr: ATTR_CMNEXT_CLONEID,
    };
    let mut record = [0u8; 20];
    let result = unsafe {
        libc::fgetattrlist(
            dir.as_raw_fd(),
            (&raw mut wanted).cast(),
            record.as_mut_ptr().cast(),
            record.len(),
            FSOPT_ATTR_CMN_EXTENDED,
        )
    };
    let mut fields = Fields(&record[4..]);
    let inode = fields.u64();
    let clone = fields.u64();
    result == 0 && clone != APFS_ROOT_DIR && differs(clone, inode)
}

fn differs(clone: u64, inode: u64) -> bool {
    clone != 0 && clone != inode
}

struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let (field, rest) = self.0.split_first_chunk().unwrap();
        self.0 = rest;
        *field
    }

    fn u32(&mut self) -> u32 {
        u32::from_ne_bytes(self.take())
    }

    fn u64(&mut self) -> u64 {
        u64::from_ne_bytes(self.take())
    }

    fn u32_if(&mut self, returned: u32) -> Option<u32> {
        (returned != 0).then(|| self.u32())
    }

    fn u64_if(&mut self, returned: u32) -> Option<u64> {
        (returned != 0).then(|| self.u64())
    }

    fn name(&mut self) -> &'a OsStr {
        let reference = self.0;
        let start = self.u32() as usize;
        let length_with_nul = self.u32() as usize;
        OsStr::from_bytes(&reference[start..start + length_with_nul - 1])
    }
}

fn never_download() {
    const IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES: i32 = 3;
    const IOPOL_SCOPE_PROCESS: i32 = 0;
    const IOPOL_MATERIALIZE_DATALESS_FILES_OFF: i32 = 1;
    unsafe extern "C" {
        fn setiopolicy_np(kind: i32, scope: i32, policy: i32) -> i32;
    }
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let result = unsafe {
            setiopolicy_np(
                IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES,
                IOPOL_SCOPE_PROCESS,
                IOPOL_MATERIALIZE_DATALESS_FILES_OFF,
            )
        };
        assert_eq!(result, 0, "macOS did not turn off iCloud downloads");
    });
}
