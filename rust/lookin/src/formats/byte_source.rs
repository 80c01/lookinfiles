//! Reads at any offset of a file or of bytes in memory, for the binary
//! formats whose parts are far apart (formats/byte_source.rs): only what is
//! asked is read, however large the file is.

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::gettext::tr;
use crate::glib;
use std::io::{Cursor, Read, Seek, SeekFrom};

trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

/// A file or bytes, read at offsets
pub struct ByteSource<'a> {
    input: Box<dyn ReadSeek + 'a>,
    len: u64,
}

impl<'a> ByteSource<'a> {
    /// The file at path
    pub fn open(path: &[u8]) -> Result<ByteSource<'static>, ParseError> {
        let open = || {
            let file = std::fs::File::open(glib::path_from_bytes(glib::until_nul(path))).ok()?;
            let len = file.metadata().ok()?.len();
            Some(ByteSource { input: Box::new(file), len })
        };
        open().ok_or_else(|| tr("Cannot open the file").into())
    }

    /// Bytes in memory
    pub fn from_bytes(data: &'a [u8]) -> Self {
        ByteSource { input: Box::new(Cursor::new(data)), len: data.len() as u64 }
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The len bytes at offset; None when the file ends before
    pub fn read(&mut self, offset: u64, len: usize) -> Option<Vec<u8>> {
        // (checked first: a damaged length allocates nothing)
        if offset.checked_add(len as u64)? > self.len {
            return None;
        }
        self.input.seek(SeekFrom::Start(offset)).ok()?;
        let mut data = vec![0u8; len];
        self.input.read_exact(&mut data).ok()?;
        Some(data)
    }

    /// The bytes at offset, at most max: fewer at the end of the file
    pub fn read_up_to(&mut self, offset: u64, max: usize) -> Vec<u8> {
        let len = self.len.saturating_sub(offset).min(max as u64) as usize;
        self.read(offset, len).unwrap_or_default()
    }

    /// The text at offset up to its NUL, at most max bytes
    pub fn read_name(&mut self, offset: u64, max: usize) -> Option<Vec<u8>> {
        let data = self.read_up_to(offset, max);
        (!data.is_empty()).then(|| glib::until_nul(&data).to_vec())
    }
}

/// The numbers of a record, in one byte order; None past its end
#[derive(Clone, Copy)]
pub struct Fields<'a> {
    pub data: &'a [u8],
    pub big_endian: bool,
}

impl<'a> Fields<'a> {
    /// A little-endian record
    pub fn le(data: &'a [u8]) -> Self {
        Fields { data, big_endian: false }
    }

    /// A big-endian record
    pub fn be(data: &'a [u8]) -> Self {
        Fields { data, big_endian: true }
    }

    fn number(&self, offset: usize, len: usize) -> Option<u64> {
        let bytes = self.data.get(offset..offset.checked_add(len)?)?;
        let add = |v: u64, b: &u8| (v << 8) | u64::from(*b);
        Some(if self.big_endian { bytes.iter().fold(0, add) } else { bytes.iter().rev().fold(0, add) })
    }

    pub fn u8(&self, offset: usize) -> Option<u8> {
        self.data.get(offset).copied()
    }

    pub fn u16(&self, offset: usize) -> Option<u16> {
        self.number(offset, 2).map(|v| v as u16)
    }

    pub fn u32(&self, offset: usize) -> Option<u32> {
        self.number(offset, 4).map(|v| v as u32)
    }

    pub fn u64(&self, offset: usize) -> Option<u64> {
        self.number(offset, 8)
    }
}
