//! SFTP v3 packet encoding (core/sftp_proto.rs): attributes, packets
//! written ("uint32 length, byte type, ...", big-endian) and read, and the
//! GError of a status reply. Pure, no I/O.

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::glib;
use gtk4::glib::Bytes;
use std::ffi::CString;

pub const SFTP_INIT: u8 = 1;
pub const SFTP_VERSION: u8 = 2;
pub const SFTP_OPEN: u8 = 3;
pub const SFTP_CLOSE: u8 = 4;
pub const SFTP_READ: u8 = 5;
pub const SFTP_WRITE: u8 = 6;
pub const SFTP_LSTAT: u8 = 7;
pub const SFTP_FSTAT: u8 = 8;
pub const SFTP_FSETSTAT: u8 = 10;
pub const SFTP_OPENDIR: u8 = 11;
pub const SFTP_READDIR: u8 = 12;
pub const SFTP_REMOVE: u8 = 13;
pub const SFTP_MKDIR: u8 = 14;
pub const SFTP_RMDIR: u8 = 15;
pub const SFTP_REALPATH: u8 = 16;
pub const SFTP_STAT: u8 = 17;
pub const SFTP_RENAME: u8 = 18;
pub const SFTP_STATUS: u8 = 101;
pub const SFTP_HANDLE: u8 = 102;
pub const SFTP_DATA: u8 = 103;
pub const SFTP_NAME: u8 = 104;
pub const SFTP_ATTRS: u8 = 105;
pub const SFTP_EXTENDED: u8 = 200;
pub const SFTP_OK: u32 = 0;
pub const SFTP_EOF: u32 = 1;
pub const SFTP_NO_SUCH_FILE: u32 = 2;
pub const SFTP_PERMISSION_DENIED: u32 = 3;
pub const SFTP_FAILURE: u32 = 4;
pub const SFTP_OPEN_READ: u32 = 0x01;
pub const SFTP_OPEN_WRITE: u32 = 0x02;
pub const SFTP_OPEN_CREAT: u32 = 0x08;
pub const SFTP_OPEN_TRUNC: u32 = 0x10;
pub const SFTP_OPEN_EXCL: u32 = 0x20;
pub const SFTP_ATTR_SIZE: u32 = 0x01;
pub const SFTP_ATTR_PERMISSIONS: u32 = 0x04;
pub const SFTP_ATTR_ACMODTIME: u32 = 0x08;

const ATTR_SIZE: u32 = 0x01;
const ATTR_UIDGID: u32 = 0x02;
const ATTR_PERMISSIONS: u32 = 0x04;
const ATTR_ACMODTIME: u32 = 0x08;
const ATTR_EXTENDED: u32 = 0x8000_0000;
const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;
const S_IFREG: u32 = 0o100000;
const S_IFLNK: u32 = 0o120000;

// Status codes
const EOF: u32 = 1;
const NO_SUCH_FILE: u32 = 2;
const PERMISSION_DENIED: u32 = 3;
const NO_CONNECTION: u32 = 6;
const CONNECTION_LOST: u32 = 7;
const OP_UNSUPPORTED: u32 = 8;

/// SftpAttrs (sftp_proto.rs)
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct SftpAttrs {
    pub flags: u32,
    pub size: u64,
    pub uid: u32,
    pub gid: u32,
    pub permissions: u32,
    pub atime: u32,
    pub mtime: u32,
}

/// The fields of a packet read in turn: once a read fails (past the end),
/// every later one fails too
pub struct SftpReader<'a> {
    data: &'a [u8],
    ok: bool,
}

impl<'a> SftpReader<'a> {
    /// A reader of the fields of a packet
    pub fn new(data: &'a [u8]) -> SftpReader<'a> {
        SftpReader { data, ok: true }
    }

    /// No read failed
    pub fn ok(&self) -> bool {
        self.ok
    }

    /// The bytes not read yet
    pub fn left(&self) -> usize {
        self.data.len()
    }

    /// The next n bytes; a failure past the end, and for every later read
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if !self.ok || self.data.len() < n {
            self.ok = false;
            return None;
        }
        let (head, rest) = self.data.split_at(n);
        self.data = rest;
        Some(head)
    }

    pub fn get_u8(&mut self) -> Option<u8> {
        self.take(1).map(|x| x[0])
    }

    pub fn get_u32(&mut self) -> Option<u32> {
        self.take(4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]]))
    }

    pub fn get_u64(&mut self) -> Option<u64> {
        let (hi, lo) = (self.get_u32()?, self.get_u32()?);
        Some(((hi as u64) << 32) | lo as u64)
    }

    /// A string, in the packet
    pub fn get_data(&mut self) -> Option<&'a [u8]> {
        let n = self.get_u32()?;
        self.take(n as usize)
    }

    /// A string as a new UTF-8 text (invalid bytes replaced, cut at a NUL)
    pub fn get_str(&mut self) -> Option<CString> {
        self.get_data().map(|d| glib::cstring(&glib::make_valid(d)))
    }

    pub fn get_attrs(&mut self) -> Option<SftpAttrs> {
        let mut a = SftpAttrs { flags: self.get_u32()?, ..Default::default() };
        if a.flags & ATTR_SIZE != 0 {
            a.size = self.get_u64()?;
        }
        if a.flags & ATTR_UIDGID != 0 {
            (a.uid, a.gid) = (self.get_u32()?, self.get_u32()?);
        }
        if a.flags & ATTR_PERMISSIONS != 0 {
            a.permissions = self.get_u32()?;
        }
        if a.flags & ATTR_ACMODTIME != 0 {
            (a.atime, a.mtime) = (self.get_u32()?, self.get_u32()?);
        }
        if a.flags & ATTR_EXTENDED != 0 {
            // name, value pairs: skipped
            for _ in 0..self.get_u32()? {
                self.get_data()?;
                self.get_data()?;
            }
            a.flags &= !ATTR_EXTENDED;
        }
        Some(a)
    }
}

impl SftpAttrs {
    fn has_type(&self, kind: u32) -> bool {
        self.flags & ATTR_PERMISSIONS != 0 && self.permissions & S_IFMT == kind
    }

    pub fn is_dir(&self) -> bool {
        self.has_type(S_IFDIR)
    }

    pub fn is_reg(&self) -> bool {
        self.has_type(S_IFREG)
    }

    pub fn is_link(&self) -> bool {
        self.has_type(S_IFLNK)
    }
}

/// A packet being written: its length (set by SftpPacket::finish()), its
/// type, then the fields
pub struct SftpPacket(Vec<u8>);

impl SftpPacket {
    /// A packet of type kind, without fields yet
    pub fn new(kind: u8) -> SftpPacket {
        let mut b = Vec::with_capacity(64);
        b.extend_from_slice(&[0, 0, 0, 0, kind]);
        SftpPacket(b)
    }

    pub fn put_u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_be_bytes());
    }

    pub fn put_u64(&mut self, v: u64) {
        self.put_u32((v >> 32) as u32);
        self.put_u32(v as u32);
    }

    /// A string: its length then its bytes
    pub fn put_data(&mut self, data: &[u8]) {
        self.put_u32(data.len() as u32);
        self.0.extend_from_slice(data);
    }

    /// A string (cut at a NUL, as a C string)
    pub fn put_str(&mut self, s: &[u8]) {
        self.put_data(glib::until_nul(s));
    }

    /// Attributes; None: none
    pub fn put_attrs(&mut self, a: Option<&SftpAttrs>) {
        let Some(a) = a else {
            self.put_u32(0);
            return;
        };
        let flags = a.flags & !ATTR_EXTENDED;
        self.put_u32(flags);
        if flags & ATTR_SIZE != 0 {
            self.put_u64(a.size);
        }
        if flags & ATTR_UIDGID != 0 {
            self.put_u32(a.uid);
            self.put_u32(a.gid);
        }
        if flags & ATTR_PERMISSIONS != 0 {
            self.put_u32(a.permissions);
        }
        if flags & ATTR_ACMODTIME != 0 {
            self.put_u32(a.atime);
            self.put_u32(a.mtime);
        }
    }

    /// Sets the length: the packet's bytes
    pub fn finish(self) -> Bytes {
        let mut v = self.0;
        let len = (v.len() as u32).wrapping_sub(4);
        v[..4].copy_from_slice(&len.to_be_bytes());
        Bytes::from_owned(v)
    }
}

/// The error of a status reply that is not SFTP_OK (message: the server's)
pub fn sftp_status_error(code: u32, message: &[u8]) -> gtk4::glib::Error {
    let (gcode, fallback) = match code {
        NO_SUCH_FILE => (gtk4::gio::IOErrorEnum::NotFound, tr("no such file or folder")),
        PERMISSION_DENIED => (gtk4::gio::IOErrorEnum::PermissionDenied, tr("permission denied")),
        OP_UNSUPPORTED => {
            (gtk4::gio::IOErrorEnum::NotSupported, tr("the remote machine does not support this operation"))
        }
        // G_IO_ERROR_CONNECTION_CLOSED is G_IO_ERROR_BROKEN_PIPE
        NO_CONNECTION | CONNECTION_LOST => {
            (gtk4::gio::IOErrorEnum::BrokenPipe, tr("the connection to the remote machine was lost"))
        }
        EOF => (gtk4::gio::IOErrorEnum::Failed, tr("end of file")),
        _ => (gtk4::gio::IOErrorEnum::Failed, tr("the remote operation failed")),
    };
    // The server's text (English) only says more for a plain failure
    let message = glib::until_nul(message);
    let own = gcode != gtk4::gio::IOErrorEnum::Failed || code == EOF || message.is_empty();
    let text = if own { fallback.to_string() } else { String::from_utf8_lossy(message).into_owned() };
    gtk4::glib::Error::new(gcode, &text)
}
