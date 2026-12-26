//! Read-only access to OLE2 compound files (office/ole_reader.rs)

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::glib::{self, cstring, io_error};
use ::gio::IOErrorEnum;
use std::ffi::{CStr, CString};

/// OleEntryType
/// A folder or a file of the container
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OleEntryKind {
    Storage,
    Stream,
}

const MAGIC: &[u8; 8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";
const FREESECT: u32 = 0xFFFF_FFFF;
const ENDOFCHAIN: u32 = 0xFFFF_FFFE;
const NOSTREAM: u32 = 0xFFFF_FFFF;
const MAX_DIR_ENTRIES: usize = 65536;
const MAX_DEPTH: i32 = 32;
// OleEntryType
const STORAGE: u8 = 1;
const STREAM: u8 = 2;
const ROOT: u8 = 5;
/// An entry of the directory, in tree order
#[derive(Clone, Copy, Debug)]
pub struct OleEntryInfo<'a> {
    pub name: &'a CStr,
    /// "Storage/Stream"
    pub path: Option<&'a CStr>,
    pub type_: OleEntryKind,
    /// 0 for a storage
    pub size: u64,
    /// 0 at the top
    pub depth: i32,
}

/// An error of the reader
pub type OleError = ::glib::Error;

struct DirEntry {
    name: CString,
    path: Option<CString>,
    type_: u8,
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: u64,
    clsid: [u8; 16],
    depth: i32,
}

/// A compound file open for reading
pub struct OleReader {
    /// The mapped file or the bytes given
    data: ::glib::Bytes,
    len: usize,
    shift: u32,
    ssz: usize,
    n_sectors: u32,
    mini_cutoff: u32,
    fat: Vec<u32>,
    minifat: Vec<u32>,
    dir: Vec<DirEntry>,
    /// Indexes of dir in tree order, the root left out
    order: Vec<u32>,
    ministream: Option<Vec<u8>>,
}

const MINI_SHIFT: u32 = 6;

fn u16le(p: &[u8]) -> u16 {
    u16::from_le_bytes([p[0], p[1]])
}

fn u32le(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

/// "damaged compound file: <what>"
fn fail(what: &str) -> OleError {
    io_error(IOErrorEnum::InvalidData, &glib::printf_s(&tr("damaged compound file: %s"), what.as_bytes()))
}

/// A set of sector numbers
struct Seen(Vec<u8>);

impl Seen {
    fn new(n: u32) -> Self {
        Seen(vec![0; n as usize / 8 + 1])
    }

    /// Whether s was there, then marks it
    fn check(&mut self, s: u32) -> bool {
        let (byte, bit) = (s as usize / 8, 1u8 << (s % 8));
        let was = self.0[byte] & bit != 0;
        self.0[byte] |= bit;
        was
    }
}

impl OleReader {
    fn buf(&self) -> &[u8] {
        &self.data[..self.len]
    }

    /// Sector s, None when it is outside the file
    fn sector(&self, s: u32) -> Option<&[u8]> {
        if s >= self.n_sectors {
            return None;
        }
        let off = (s as usize + 1) << self.shift;
        self.buf().get(off..off.checked_add(self.ssz)?)
    }

    /// Bytes of a regular chain, at most limit bytes (None when damaged)
    fn read_chain(&self, start: u32, limit: usize) -> Result<Vec<u8>, OleError> {
        let mut out = Vec::new();
        let mut seen = Seen::new(self.fat.len() as u32);
        let mut s = start;
        while s != ENDOFCHAIN && out.len() < limit {
            let p = if (s as usize) < self.fat.len() { self.sector(s) } else { None };
            let Some(p) = p else {
                return Err(fail(&tr("sector out of range")));
            };
            if seen.check(s) {
                return Err(fail(&tr("loop in a sector chain")));
            }
            out.extend_from_slice(&p[..self.ssz.min(limit - out.len())]);
            s = self.fat[s as usize];
        }
        Ok(out)
    }

    fn load_fat(&mut self, h: &[u8]) -> Result<(), OleError> {
        let n_fat_sectors = u32le(&h[0x2C..]);
        let difat_start = u32le(&h[0x44..]);
        let n_difat = u32le(&h[0x48..]);
        if n_fat_sectors == 0 || n_fat_sectors > self.n_sectors {
            return Err(fail(&tr("bad FAT size")));
        }
        let per = (self.ssz / 4) as u32;
        let mut fat_sectors: Vec<u32> = Vec::with_capacity(n_fat_sectors as usize);
        for i in 0..109 {
            if fat_sectors.len() >= n_fat_sectors as usize {
                break;
            }
            fat_sectors.push(u32le(&h[0x4C + i * 4..]));
        }
        let mut d = difat_start;
        let mut i = 0;
        while i < n_difat && fat_sectors.len() < n_fat_sectors as usize {
            let Some(p) = self.sector(d) else {
                return Err(fail(&tr("DIFAT sector out of range")));
            };
            for j in 0..per as usize - 1 {
                if fat_sectors.len() >= n_fat_sectors as usize {
                    break;
                }
                fat_sectors.push(u32le(&p[j * 4..]));
            }
            d = u32le(&p[(per as usize - 1) * 4..]);
            i += 1;
        }
        if fat_sectors.len() < n_fat_sectors as usize {
            return Err(fail(&tr("incomplete DIFAT")));
        }
        let mut fat = Vec::with_capacity(n_fat_sectors.wrapping_mul(per) as usize);
        for &fs in &fat_sectors {
            let Some(p) = self.sector(fs) else {
                return Err(fail(&tr("FAT sector out of range")));
            };
            fat.extend((0..per as usize).map(|j| u32le(&p[j * 4..])));
        }
        self.fat = fat;
        Ok(())
    }

    fn load_dir(&mut self, start: u32) -> Result<(), OleError> {
        let raw = self.read_chain(start, MAX_DIR_ENTRIES * 128)?;
        let n = raw.len() / 128;
        if n == 0 {
            return Err(fail(&tr("empty directory")));
        }
        self.dir = raw
            .chunks_exact(128)
            .map(|e| {
                let mut size = u32le(&e[0x78..]) as u64;
                if self.shift == 12 {
                    size |= (u32le(&e[0x7C..]) as u64) << 32;
                }
                let mut clsid = [0u8; 16];
                clsid.copy_from_slice(&e[0x50..0x60]);
                DirEntry {
                    name: utf16_name(e, u16le(&e[0x40..])),
                    path: None,
                    type_: e[0x42],
                    left: u32le(&e[0x44..]),
                    right: u32le(&e[0x48..]),
                    child: u32le(&e[0x4C..]),
                    start: u32le(&e[0x74..]),
                    size,
                    clsid,
                    depth: 0,
                }
            })
            .collect();
        if self.dir[0].type_ != ROOT {
            return Err(fail(&tr("no root entry")));
        }
        Ok(())
    }

    /// Children of a storage (the nodes of its sibling tree), sorted by name
    fn children_of(&self, child: u32, seen: &mut [bool]) -> Vec<u32> {
        let mut out = Vec::new();
        let mut stack = Vec::new();
        if child != NOSTREAM {
            stack.push(child);
        }
        while let Some(i) = stack.pop() {
            if i as usize >= self.dir.len() || seen[i as usize] {
                continue; // out of range or loop
            }
            seen[i as usize] = true;
            let d = &self.dir[i as usize];
            if d.type_ == STORAGE || d.type_ == STREAM {
                out.push(i);
            }
            if d.left != NOSTREAM {
                stack.push(d.left);
            }
            if d.right != NOSTREAM {
                stack.push(d.right);
            }
        }
        out.sort_by(|&a, &b| ascii_casecmp(self.dir[a as usize].name.as_bytes(), self.dir[b as usize].name.as_bytes()));
        out
    }

    fn walk(&mut self, child: u32, prefix: Option<CString>, depth: i32, seen: &mut [bool]) {
        if depth > MAX_DEPTH {
            return;
        }
        for i in self.children_of(child, seen) {
            let d = &mut self.dir[i as usize];
            let path = match &prefix {
                Some(p) => cstring(&[p.as_bytes(), b"/", d.name.as_bytes()].concat()),
                None => d.name.clone(),
            };
            d.path = Some(path.clone());
            d.depth = depth;
            self.order.push(i);
            let (type_, kid) = (d.type_, d.child);
            if type_ == STORAGE {
                self.walk(kid, Some(path), depth + 1, seen);
            }
        }
    }

    fn entry(&self, i: u32) -> Option<&DirEntry> {
        self.order.get(i as usize).map(|&k| &self.dir[k as usize])
    }

    fn find(&self, path: &[u8]) -> Option<usize> {
        self.order.iter().position(|&k| {
            self.dir[k as usize].path.as_ref().is_some_and(|p| ascii_casecmp(p.as_bytes(), path).is_eq())
        })
    }
}

/// g_ascii_strcasecmp()
fn ascii_casecmp(a: &[u8], b: &[u8]) -> std::cmp::Ordering {
    a.iter().map(u8::to_ascii_lowercase).cmp(b.iter().map(u8::to_ascii_lowercase))
}

/// The name of an entry: UTF-16LE of bytes bytes, its final NUL left out
fn utf16_name(p: &[u8], bytes: u16) -> CString {
    if !(2..=64).contains(&bytes) {
        return CString::default();
    }
    let n = bytes as usize / 2 - 1;
    let w: Vec<u16> = (0..n).map(|i| u16le(&p[i * 2..])).collect();
    let s = glib::utf16_to_utf8(&w);
    let s = s.unwrap_or_else(|| w.iter().map(|&c| if c < 0x80 { c as u8 } else { b'?' }).collect());
    cstring(glib::until_nul(&s))
}

fn open_buffer(data: ::glib::Bytes) -> Result<OleReader, OleError> {
    let len = data.len();
    let mut ole = OleReader {
        data,
        len,
        shift: 9,
        ssz: 512,
        n_sectors: 0,
        mini_cutoff: 4096,
        fat: Vec::new(),
        minifat: Vec::new(),
        dir: Vec::new(),
        order: Vec::new(),
        ministream: None,
    };
    let buf = ole.buf();
    if buf.len() < 512 || &buf[..8] != MAGIC {
        return Err(io_error(IOErrorEnum::InvalidData, tr("not a compound file").as_bytes()));
    }
    let h = buf[..512].to_vec();
    let shift = u16le(&h[0x1E..]) as u32;
    if u16le(&h[0x1C..]) != 0xFFFE || (shift != 9 && shift != 12) || u16le(&h[0x20..]) != 6 {
        return Err(fail(&tr("unsupported header")));
    }
    ole.shift = shift;
    ole.ssz = 1 << shift;
    ole.mini_cutoff = u32le(&h[0x38..]);
    if ole.mini_cutoff == 0 || ole.mini_cutoff > 0x10000 {
        ole.mini_cutoff = 4096;
    }
    ole.n_sectors = if ole.len <= ole.ssz { 0 } else { ((ole.len - 1) / ole.ssz).min(u32::MAX as usize - 1) as u32 };
    ole.load_fat(&h)?;
    ole.load_dir(u32le(&h[0x30..]))?;
    // Mini FAT
    let minifat_start = u32le(&h[0x3C..]);
    if minifat_start != ENDOFCHAIN && minifat_start != FREESECT {
        let raw = ole.read_chain(minifat_start, u32le(&h[0x40..]) as usize * ole.ssz)?;
        ole.minifat = raw.chunks_exact(4).map(u32le).collect();
    }
    let mut seen = vec![false; ole.dir.len()];
    seen[0] = true;
    let child = ole.dir[0].child;
    ole.walk(child, None, 0, &mut seen);
    Ok(ole)
}

impl OleReader {
    /// The compound file at path (mapped, not read)
    pub fn open(path: &CStr) -> Result<OleReader, OleError> {
        open_buffer(glib::map_file(path)?)
    }

    /// The compound file in data (a reference is kept)
    pub fn from_bytes(data: &::glib::Bytes) -> Result<OleReader, OleError> {
        open_buffer(data.clone())
    }

    /// Its entries, storages and streams, the root left out
    pub fn n_entries(&self) -> u32 {
        self.order.len() as u32
    }

    /// Entry i in tree order
    pub fn info(&self, i: u32) -> Option<OleEntryInfo<'_>> {
        let d = self.entry(i)?;
        Some(OleEntryInfo {
            name: &d.name,
            path: d.path.as_deref(),
            type_: if d.type_ == STREAM { OleEntryKind::Stream } else { OleEntryKind::Storage },
            size: if d.type_ == STREAM { d.size } else { 0 },
            depth: d.depth,
        })
    }

    /// The index of the entry at path ("Storage/Stream", ASCII case ignored)
    pub fn index_of(&self, path: &[u8]) -> Option<u32> {
        self.find(path).map(|i| i as u32)
    }

    /// Whether there is an entry at path
    pub fn has(&self, path: &[u8]) -> bool {
        self.find(path).is_some()
    }

    /// The CLSID of the root, None when it is all zeros
    pub fn root_clsid(&self) -> Option<&[u8; 16]> {
        Some(&self.dir[0].clsid).filter(|c| c.iter().any(|&b| b != 0))
    }

    /// The bytes of a stream from the mini stream
    fn read_mini(&mut self, start: u32, size: usize) -> Result<Vec<u8>, OleError> {
        if self.ministream.is_none() {
            let (rs, rsize) = (self.dir[0].start, self.dir[0].size);
            self.ministream = Some(self.read_chain(rs, rsize.min(u32::MAX as u64) as usize)?);
        }
        let mini = self.ministream.as_deref().unwrap_or_default();
        let msz = 1usize << MINI_SHIFT;
        let mut out = Vec::with_capacity(size + 1);
        let mut seen = Seen::new(self.minifat.len() as u32);
        let mut s = start;
        while out.len() < size {
            let off = (s as usize) << MINI_SHIFT;
            if s == ENDOFCHAIN || s as usize >= self.minifat.len() || off + msz > mini.len() || seen.check(s) {
                return Err(fail(&tr("mini stream chain")));
            }
            out.extend_from_slice(&mini[off..off + msz.min(size - out.len())]);
            s = self.minifat[s as usize];
        }
        Ok(out)
    }

    /// The bytes of stream i, when it holds at most max_size bytes
    pub fn read_entry(&mut self, i: u32, max_size: usize) -> Result<Vec<u8>, OleError> {
        let Some(d) = self.entry(i) else {
            return Err(io_error(IOErrorEnum::NotFound, tr("no such stream").as_bytes()));
        };
        if d.type_ != STREAM {
            return Err(io_error(IOErrorEnum::IsDirectory, &glib::printf_s(&tr("%s is a storage"), d.name.as_bytes())));
        }
        if d.size > max_size as u64 {
            let size = glib::format_size(d.size);
            let m =
                glib::printf(&tr("%1$s is too large (%2$s)"), &[glib::Arg::S(d.name.as_bytes()), glib::Arg::S(&size)]);
            return Err(io_error(IOErrorEnum::NoSpace, &m));
        }
        let (size, start) = (d.size as usize, d.start);
        if size < self.mini_cutoff as usize {
            return self.read_mini(start, size);
        }
        let v = self.read_chain(start, size)?;
        if v.len() < size {
            return Err(fail(&tr("stream shorter than its size")));
        }
        Ok(v)
    }

    /// The bytes of the stream at path, when it holds at most max_size bytes
    pub fn read(&mut self, path: &[u8], max_size: usize) -> Result<Vec<u8>, OleError> {
        let Some(i) = self.find(path) else {
            return Err(io_error(IOErrorEnum::NotFound, &glib::printf_s(&tr("no stream %s"), path)));
        };
        self.read_entry(i as u32, max_size)
    }
}
