//! Read-only access to the entries of a ZIP archive (stored or deflated,
//! ZIP64 included, no encryption) (formats/zip_reader.rs)

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::glib::{self, io_error};
use ::gio::prelude::*;
use ::gio::IOErrorEnum;
use std::collections::HashMap;

const EOCD_SIZE: usize = 22; // end of central directory record
const EOCD_MAX_COMMENT: usize = 0xFFFF;
const ZIP64_LOCATOR_SIZE: usize = 20;
const ZIP64_EOCD_SIZE: usize = 56;
const CENTRAL_HEADER_SIZE: usize = 46;
const LOCAL_HEADER_SIZE: usize = 30;
const MAX_CENTRAL_DIR: u64 = 64 * 1024 * 1024;

const METHOD_STORED: u16 = 0;
const METHOD_DEFLATED: u16 = 8;
const FLAG_ENCRYPTED: u16 = 0x0001;

/// An error of the reader
pub type ZipError = ::glib::Error;

struct Entry {
    name: Vec<u8>,
    flags: u16,
    method: u16,
    comp_size: u64,
    size: u64,
    local_offset: u64,
    dos_time: u16,
    dos_date: u16,
}

/// An archive open for reading
pub struct ZipReader {
    /// Seekable
    stream: ::gio::InputStream,
    archive_size: u64,
    /// In central directory order
    entries: Vec<Entry>,
    /// Name -> index in entries (first one wins)
    by_name: HashMap<Vec<u8>, usize>,
}

/// An entry of the archive
#[derive(Clone, Copy, Debug)]
pub struct ZipEntry<'a> {
    pub name: &'a [u8],
    pub size: u64,
    pub compressed_size: u64,
    pub method: u16,
    pub encrypted: bool,
    pub is_dir: bool,
    /// Unix time, -1 when the DOS date is not valid
    pub mtime: i64,
}

fn u16_at(p: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([p[i], p[i + 1]])
}

fn u32_at(p: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]])
}

fn u64_at(p: &[u8], i: usize) -> u64 {
    u32_at(p, i) as u64 | ((u32_at(p, i + 4) as u64) << 32)
}

/// "Not a valid ZIP archive: what"
fn invalid(what: String) -> ZipError {
    io_error(IOErrorEnum::InvalidData, &glib::printf_s(&tr("Not a valid ZIP archive: %s"), what.as_bytes()))
}

impl ZipReader {
    /// Read exactly buf.len() bytes at offset
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), ZipError> {
        let len = buf.len() as u64;
        if offset > self.archive_size || len > self.archive_size - offset {
            return Err(invalid(tr("data past the end of the file")));
        }
        let seekable =
            self.stream.dynamic_cast_ref::<::gio::Seekable>().ok_or_else(|| invalid(tr("truncated file")))?;
        seekable.seek(offset as i64, ::glib::SeekType::Set, None::<&::gio::Cancellable>)?;
        let (got, partial) = self.stream.read_all(&mut *buf, None::<&::gio::Cancellable>)?;
        if let Some(e) = partial {
            return Err(e);
        }
        if got != buf.len() {
            return Err(invalid(tr("truncated file")));
        }
        Ok(())
    }

    /// Offset and size of the central directory, and its number of entries
    fn find_central_dir(&self) -> Result<(u64, u64, u64), ZipError> {
        let tail_len = self.archive_size.min((EOCD_SIZE + EOCD_MAX_COMMENT) as u64) as usize;
        if tail_len < EOCD_SIZE {
            return Err(invalid(tr("file too short")));
        }
        let tail_start = self.archive_size - tail_len as u64;
        let mut tail = vec![0u8; tail_len];
        self.read_at(tail_start, &mut tail)?;
        // The record is at the end, followed by a comment of the length it gives
        let mut found = None;
        for i in (0..=tail_len - EOCD_SIZE).rev() {
            if &tail[i..i + 4] == b"PK\x05\x06" {
                if i + EOCD_SIZE + u16_at(&tail, i + 20) as usize == tail_len {
                    found = Some(i);
                    break;
                }
                // Tolerate trailing junk if nothing better
                found = found.or(Some(i));
            }
        }
        let Some(found) = found else {
            return Err(invalid(tr("no end of central directory")));
        };
        let eocd = &tail[found..];
        let eocd_pos = tail_start + found as u64;
        let mut n_entries = u16_at(eocd, 10) as u64;
        let mut cd_size = u32_at(eocd, 12) as u64;
        let mut cd_offset = u32_at(eocd, 16) as u64;
        if n_entries == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF {
            let mut loc = [0u8; ZIP64_LOCATOR_SIZE];
            let mut rec = [0u8; ZIP64_EOCD_SIZE];
            if eocd_pos < ZIP64_LOCATOR_SIZE as u64
                || self.read_at(eocd_pos - ZIP64_LOCATOR_SIZE as u64, &mut loc).is_err()
                || &loc[..4] != b"PK\x06\x07"
            {
                return Err(invalid(tr("missing ZIP64 locator")));
            }
            self.read_at(u64_at(&loc, 8), &mut rec)?;
            if &rec[..4] != b"PK\x06\x06" {
                return Err(invalid(tr("bad ZIP64 end of central directory")));
            }
            n_entries = u64_at(&rec, 32);
            cd_size = u64_at(&rec, 40);
            cd_offset = u64_at(&rec, 48);
        }
        if cd_offset > self.archive_size || cd_size > self.archive_size - cd_offset {
            return Err(invalid(tr("central directory past the end of the file")));
        }
        if cd_size > MAX_CENTRAL_DIR || n_entries > cd_size / CENTRAL_HEADER_SIZE as u64 {
            return Err(invalid(tr("central directory too large")));
        }
        Ok((cd_offset, cd_size, n_entries))
    }

    fn read_central_dir(&mut self) -> Result<(), ZipError> {
        let (cd_offset, cd_size, n_entries) = self.find_central_dir()?;
        let mut cd = vec![0u8; cd_size as usize];
        self.read_at(cd_offset, &mut cd)?;
        let mut pos = 0;
        for _ in 0..n_entries {
            if pos + CENTRAL_HEADER_SIZE > cd.len() || &cd[pos..pos + 4] != b"PK\x01\x02" {
                return Err(invalid(tr("damaged central directory")));
            }
            let h = &cd[pos..];
            let name_len = u16_at(h, 28) as usize;
            let extra_len = u16_at(h, 30) as usize;
            let comment_len = u16_at(h, 32) as usize;
            let total = CENTRAL_HEADER_SIZE + name_len + extra_len + comment_len;
            if pos + total > cd.len() {
                return Err(invalid(tr("damaged central directory")));
            }
            let name = glib::make_valid(&h[CENTRAL_HEADER_SIZE..CENTRAL_HEADER_SIZE + name_len]);
            let mut e = Entry {
                name: name.clone(),
                flags: u16_at(h, 8),
                method: u16_at(h, 10),
                comp_size: u32_at(h, 20) as u64,
                size: u32_at(h, 24) as u64,
                local_offset: u32_at(h, 42) as u64,
                dos_time: u16_at(h, 12),
                dos_date: u16_at(h, 14),
            };
            let extra = &h[CENTRAL_HEADER_SIZE + name_len..CENTRAL_HEADER_SIZE + name_len + extra_len];
            e.apply_zip64_extra(extra);
            self.by_name.entry(name).or_insert(self.entries.len());
            self.entries.push(e);
            pos += total;
        }
        Ok(())
    }

    fn lookup(&self, name: &[u8]) -> Option<&Entry> {
        self.by_name.get(name).map(|&i| &self.entries[i])
    }

    fn from_stream(stream: ::gio::InputStream) -> Result<ZipReader, ZipError> {
        let mut zip = ZipReader { stream, archive_size: 0, entries: Vec::new(), by_name: HashMap::new() };
        let not_seekable = || io_error(IOErrorEnum::NotSupported, tr("Stream is not seekable").as_bytes());
        let seekable =
            zip.stream.dynamic_cast_ref::<::gio::Seekable>().filter(|s| s.can_seek()).ok_or_else(not_seekable)?;
        seekable.seek(0, ::glib::SeekType::End, None::<&::gio::Cancellable>)?;
        zip.archive_size = seekable.tell() as u64;
        zip.read_central_dir()?;
        Ok(zip)
    }

    /// The archive at path
    pub fn open(path: &[u8]) -> Result<ZipReader, ZipError> {
        let stream = ::gio::File::for_path(glib::path_from_bytes(path)).read(None::<&::gio::Cancellable>)?;
        Self::from_stream(stream.upcast())
    }

    /// The archive in data (a reference is kept)
    pub fn from_bytes(data: &::glib::Bytes) -> Result<ZipReader, ZipError> {
        Self::from_stream(::gio::MemoryInputStream::from_bytes(data).upcast())
    }

    /// Its entries, in central directory order
    pub fn n_entries(&self) -> u32 {
        self.entries.len() as u32
    }

    /// The name of entry i
    pub fn name(&self, i: u32) -> Option<&[u8]> {
        self.entries.get(i as usize).map(|e| e.name.as_slice())
    }

    /// Entry i
    pub fn info(&self, i: u32) -> Option<ZipEntry<'_>> {
        let e = self.entries.get(i as usize)?;
        // DOS date and time: local time, 2-second precision
        let year = 1980 + (e.dos_date >> 9) as i32;
        let month = ((e.dos_date >> 5) & 0x0F) as i32;
        let day = (e.dos_date & 0x1F) as i32;
        let hour = (e.dos_time >> 11) as i32;
        let minute = ((e.dos_time >> 5) & 0x3F) as i32;
        let mut mtime = -1;
        if (1..=12).contains(&month) && (1..=31).contains(&day) && hour < 24 && minute < 60 {
            if let Ok(dt) = ::glib::DateTime::from_utc(year, month, day, hour, minute, (e.dos_time & 0x1F) as f64 * 2.0)
            {
                mtime = dt.to_unix();
            }
        }
        Some(ZipEntry {
            name: &e.name,
            size: e.size,
            compressed_size: e.comp_size,
            method: e.method,
            encrypted: e.flags & FLAG_ENCRYPTED != 0,
            is_dir: e.name.ends_with(b"/"),
            mtime,
        })
    }

    /// Whether there is an entry of that name
    pub fn has(&self, name: &[u8]) -> bool {
        self.lookup(name).is_some()
    }

    /// The uncompressed size of an entry
    pub fn size(&self, name: &[u8]) -> Option<u64> {
        self.lookup(name).map(|e| e.size)
    }

    /// The bytes of an entry, when it holds at most max_size bytes
    pub fn read(&self, name: &[u8], max_size: usize) -> Result<Vec<u8>, ZipError> {
        let with_name = |format: String| glib::printf_s(&format, name);
        let Some(e) = self.lookup(name) else {
            return Err(io_error(IOErrorEnum::NotFound, &with_name(tr("No entry %s in the archive"))));
        };
        if e.flags & FLAG_ENCRYPTED != 0 {
            return Err(io_error(IOErrorEnum::NotSupported, &with_name(tr("ZIP entry %s is encrypted"))));
        }
        if e.method != METHOD_STORED && e.method != METHOD_DEFLATED {
            let msg = glib::printf(
                &tr("ZIP entry %1$s uses an unsupported compression method (%2$u)"),
                &[glib::Arg::S(name), glib::Arg::U(e.method as u32)],
            );
            return Err(io_error(IOErrorEnum::NotSupported, &msg));
        }
        if e.size > max_size as u64 {
            let size = glib::format_size(e.size);
            let msg =
                glib::printf(&tr("ZIP entry %1$s is too large (%2$s)"), &[glib::Arg::S(name), glib::Arg::S(&size)]);
            return Err(io_error(IOErrorEnum::MessageTooLarge, &msg));
        }
        // DEFLATE never grows data by more than a few bytes per 16 KB block
        if (e.method == METHOD_STORED && e.comp_size != e.size)
            || (e.method == METHOD_DEFLATED && e.comp_size > e.size.wrapping_add(e.size / 64).wrapping_add(1024))
        {
            return Err(io_error(IOErrorEnum::InvalidData, &with_name(tr("Damaged ZIP entry %s: inconsistent sizes"))));
        }
        let mut local = [0u8; LOCAL_HEADER_SIZE];
        self.read_at(e.local_offset, &mut local)?;
        if &local[..4] != b"PK\x03\x04" {
            return Err(invalid(tr("bad local file header")));
        }
        let data_offset = e
            .local_offset
            .wrapping_add(LOCAL_HEADER_SIZE as u64 + u16_at(&local, 26) as u64 + u16_at(&local, 28) as u64);
        let size = e.size as usize;
        if e.method == METHOD_STORED {
            let mut out = vec![0u8; size];
            self.read_at(data_offset, &mut out)?;
            return Ok(out);
        }
        let mut input = vec![0u8; e.comp_size as usize];
        self.read_at(data_offset, &mut input)?;
        // A spare byte, so that data longer than announced is detected
        let mut out = vec![0u8; size + 1];
        inflate_raw(&input, &mut out, size, name)?;
        out.truncate(size);
        Ok(out)
    }
}

/// Raw DEFLATE data -> exactly size bytes in out (out has a spare byte so
/// that data longer than announced is detected)
fn inflate_raw(input: &[u8], out: &mut [u8], size: usize, name: &[u8]) -> Result<(), ZipError> {
    let damaged = |format: String| io_error(IOErrorEnum::InvalidData, &glib::printf_s(&format, name));
    let conv = ::gio::ZlibDecompressor::new(::gio::ZlibCompressorFormat::Raw);
    let (mut in_pos, mut out_pos) = (0usize, 0usize);
    loop {
        let (res, nread, nwritten) =
            match conv.convert(&input[in_pos..], &mut out[out_pos..size + 1], ::gio::ConverterFlags::INPUT_AT_END) {
                Ok(r) => r,
                Err(err) => {
                    let msg = glib::printf(
                        &tr("Damaged ZIP entry %1$s: %2$s"),
                        &[glib::Arg::S(name), glib::Arg::S(err.message().as_bytes())],
                    );
                    return Err(io_error(IOErrorEnum::InvalidData, &msg));
                }
            };
        in_pos += nread;
        out_pos += nwritten;
        if out_pos > size {
            return Err(damaged(tr("Damaged ZIP entry %s: more data than announced")));
        }
        if res == ::gio::ConverterResult::Finished {
            if out_pos != size {
                return Err(damaged(tr("Damaged ZIP entry %s: less data than announced")));
            }
            return Ok(());
        }
        if nread == 0 && nwritten == 0 {
            return Err(damaged(tr("Damaged ZIP entry %s: truncated data")));
        }
    }
}

impl Entry {
    /// ZIP64 extended information extra field: 64-bit values for the fields
    /// set to 0xFFFFFFFF
    fn apply_zip64_extra(&mut self, extra: &[u8]) {
        let (need_size, need_comp, need_offset) =
            (self.size == 0xFFFF_FFFF, self.comp_size == 0xFFFF_FFFF, self.local_offset == 0xFFFF_FFFF);
        let mut i = 0;
        while i + 4 <= extra.len() {
            let id = u16_at(extra, i);
            let dlen = u16_at(extra, i + 2) as usize;
            if dlen > extra.len() - i - 4 {
                return;
            }
            let d = &extra[i + 4..i + 4 + dlen];
            if id == 0x0001 {
                let mut k = 0;
                if need_size && k + 8 <= dlen {
                    self.size = u64_at(d, k);
                    k += 8;
                }
                if need_comp && k + 8 <= dlen {
                    self.comp_size = u64_at(d, k);
                    k += 8;
                }
                if need_offset && k + 8 <= dlen {
                    self.local_offset = u64_at(d, k);
                }
                return;
            }
            i += 4 + dlen;
        }
    }
}
