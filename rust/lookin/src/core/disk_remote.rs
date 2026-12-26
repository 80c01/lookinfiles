//! The tree of a remote machine's folder for a disk usage scan (see
//! disk_scan.rs): find's records kept by folder.
#![forbid(unsafe_code)]

use crate::glib;
use std::collections::{BTreeMap, HashMap};

/// What an entry of a folder is
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskKind {
    File,
    Dir,
    Symlink,
    /// A device, a socket, a pipe...
    Special,
}

/// What a scan reads of an entry (its lstat())
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskStat {
    pub kind: DiskKind,
    pub size: u64,
    /// Bytes used on disk
    pub disk: u64,
    pub mtime: i64,
    pub dev: u64,
    pub ino: u64,
    pub nlink: u64,
}

/// The kind of find's %y type
fn kind_of(kind: u8) -> DiskKind {
    match kind {
        b'f' => DiskKind::File,
        b'd' => DiskKind::Dir,
        b'l' => DiskKind::Symlink,
        _ => DiskKind::Special,
    }
}

/// The records of a listing by folder: rel -> (name -> its stat)
#[derive(Default)]
pub struct DiskRemoteListing {
    dirs: HashMap<Vec<u8>, BTreeMap<Vec<u8>, DiskStat>>,
    root: Option<DiskStat>,
}

/// The shell command listing the folder, then every entry below it
pub fn disk_remote_command(one_filesystem: bool) -> String {
    let text = format!(
        "find \"$PWD\" -maxdepth 0 -printf '%y %s %b %T@ %D %i %n .\\0' 2>/dev/null && \
         find \"$PWD\" -mindepth 1{} -printf '%y %s %b %T@ %D %i %n %P\\0' 2>/dev/null; exit 0",
        if one_filesystem { " -xdev" } else { "" }
    );
    text.to_string()
}

pub fn disk_remote_listing_new() -> DiskRemoteListing {
    DiskRemoteListing::default()
}

impl DiskRemoteListing {
    /// Add one record: "<type> <size> <blocks> <mtime> <dev> <inode> <links>
    /// <path>" (cut at a NUL); its path when it is one
    pub fn add<'a>(&mut self, record: &'a [u8]) -> Option<&'a [u8]> {
        let record = glib::until_nul(record);
        if record.get(1) != Some(&b' ') {
            return None;
        }
        let mut p = 2;
        let mut v = [0u64; 6];
        for (i, slot) in v.iter_mut().enumerate() {
            let (value, read) = glib::ascii_strtoull(&record[p..], 10);
            if read == 0 {
                return None;
            }
            *slot = value;
            let mut end = p + read;
            if i == 2 && record.get(end) == Some(&b'.') {
                // the date's fraction
                while end < record.len() && record[end] != b' ' {
                    end += 1;
                }
            }
            if record.get(end) != Some(&b' ') {
                return None;
            }
            p = end + 1;
        }
        if p >= record.len() {
            return None;
        }
        let path = &record[p..];
        let (dir, name) = match path.iter().rposition(|&c| c == b'/') {
            Some(slash) => (&path[..slash], &path[slash + 1..]),
            None => (&b""[..], path),
        };
        // %b counts blocks of 512 bytes
        let st = DiskStat {
            kind: kind_of(record[0]),
            size: v[0],
            disk: v[1].wrapping_mul(512),
            mtime: v[2] as i64,
            dev: v[3],
            ino: v[4],
            nlink: v[5],
        };
        if path == b"." {
            self.root = Some(st);
        } else {
            self.dirs.entry(dir.to_vec()).or_default().insert(name.to_vec(), st);
        }
        Some(path)
    }

    /// The folder itself, None if "." was not listed
    pub fn root(&self) -> Option<&DiskStat> {
        self.root.as_ref()
    }

    /// The entries of the folder rel (name -> its stat), None when none
    pub fn dir(&self, rel: &[u8]) -> Option<&BTreeMap<Vec<u8>, DiskStat>> {
        self.dirs.get(rel)
    }

    /// The stat of name in the folder rel
    pub fn find(&self, rel: &[u8], name: &[u8]) -> Option<&DiskStat> {
        self.dirs.get(rel)?.get(name)
    }
}
