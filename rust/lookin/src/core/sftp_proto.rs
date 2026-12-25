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

impl SftpReader<'_> {
    /// No read failed
    pub fn ok(&self) -> bool {
        self.ok
    }

    /// The bytes not read yet
    pub fn left(&self) -> usize {
        self.data.len()
    }
}

fn has_type(a: &SftpAttrs, kind: u32) -> bool {
    a.flags & ATTR_PERMISSIONS != 0 && a.permissions & S_IFMT == kind
}

pub fn sftp_attrs_is_dir(a: &SftpAttrs) -> bool {
    has_type(a, S_IFDIR)
}

pub fn sftp_attrs_is_reg(a: &SftpAttrs) -> bool {
    has_type(a, S_IFREG)
}

pub fn sftp_attrs_is_link(a: &SftpAttrs) -> bool {
    has_type(a, S_IFLNK)
}

/// A packet being written: its length (set by sftp_packet_finish()), its
/// type, then the fields
pub struct SftpPacket(Vec<u8>);

pub fn sftp_packet_begin(kind: u8) -> SftpPacket {
    let mut b = Vec::with_capacity(64);
    b.extend_from_slice(&[0, 0, 0, 0, kind]);
    SftpPacket(b)
}

pub fn sftp_put_u32(b: &mut SftpPacket, v: u32) {
    b.0.extend_from_slice(&v.to_be_bytes());
}

pub fn sftp_put_u64(b: &mut SftpPacket, v: u64) {
    sftp_put_u32(b, (v >> 32) as u32);
    sftp_put_u32(b, v as u32);
}

/// A string: its length then its bytes
pub fn sftp_put_data(b: &mut SftpPacket, data: &[u8]) {
    sftp_put_u32(b, data.len() as u32);
    b.0.extend_from_slice(data);
}

/// A string (cut at a NUL, as a C string)
pub fn sftp_put_str(b: &mut SftpPacket, s: &[u8]) {
    sftp_put_data(b, glib::until_nul(s));
}

/// Attributes; None: none
pub fn sftp_put_attrs(b: &mut SftpPacket, a: Option<&SftpAttrs>) {
    let Some(a) = a else {
        sftp_put_u32(b, 0);
        return;
    };
    let flags = a.flags & !ATTR_EXTENDED;
    sftp_put_u32(b, flags);
    if flags & ATTR_SIZE != 0 {
        sftp_put_u64(b, a.size);
    }
    if flags & ATTR_UIDGID != 0 {
        sftp_put_u32(b, a.uid);
        sftp_put_u32(b, a.gid);
    }
    if flags & ATTR_PERMISSIONS != 0 {
        sftp_put_u32(b, a.permissions);
    }
    if flags & ATTR_ACMODTIME != 0 {
        sftp_put_u32(b, a.atime);
        sftp_put_u32(b, a.mtime);
    }
}

/// Sets the length: the packet's bytes
pub fn sftp_packet_finish(b: SftpPacket) -> Bytes {
    let mut v = b.0;
    let len = (v.len() as u32).wrapping_sub(4);
    v[..4].copy_from_slice(&len.to_be_bytes());
    Bytes::from_owned(v)
}

pub fn sftp_reader_init(data: &[u8]) -> SftpReader<'_> {
    SftpReader { data, ok: true }
}

/// The next n bytes; a failure past the end, and for every later read
fn take<'a>(r: &mut SftpReader<'a>, n: usize) -> Option<&'a [u8]> {
    if !r.ok || r.data.len() < n {
        r.ok = false;
        return None;
    }
    let (head, rest) = r.data.split_at(n);
    r.data = rest;
    Some(head)
}

pub fn sftp_get_u8(r: &mut SftpReader, v: &mut u8) -> bool {
    let Some(x) = take(r, 1) else { return false };
    *v = x[0];
    true
}

pub fn sftp_get_u32(r: &mut SftpReader, v: &mut u32) -> bool {
    let Some(x) = take(r, 4) else { return false };
    *v = u32::from_be_bytes([x[0], x[1], x[2], x[3]]);
    true
}

pub fn sftp_get_u64(r: &mut SftpReader, v: &mut u64) -> bool {
    let (mut hi, mut lo) = (0u32, 0u32);
    if !sftp_get_u32(r, &mut hi) || !sftp_get_u32(r, &mut lo) {
        return false;
    }
    *v = ((hi as u64) << 32) | lo as u64;
    true
}

/// A string, in the packet
pub fn sftp_get_data<'a>(r: &mut SftpReader<'a>) -> Option<&'a [u8]> {
    let mut n = 0u32;
    if !sftp_get_u32(r, &mut n) {
        return None;
    }
    take(r, n as usize)
}

/// A string as a new UTF-8 text (invalid bytes replaced, cut at a NUL)
pub fn sftp_get_str(r: &mut SftpReader) -> Option<CString> {
    sftp_get_data(r).map(|d| glib::cstring(&glib::make_valid(d)))
}

pub fn sftp_get_attrs(r: &mut SftpReader, a: &mut SftpAttrs) -> bool {
    *a = SftpAttrs::default();
    if !sftp_get_u32(r, &mut a.flags) {
        return false;
    }
    if a.flags & ATTR_SIZE != 0 {
        sftp_get_u64(r, &mut a.size);
    }
    if a.flags & ATTR_UIDGID != 0 {
        sftp_get_u32(r, &mut a.uid);
        sftp_get_u32(r, &mut a.gid);
    }
    if a.flags & ATTR_PERMISSIONS != 0 {
        sftp_get_u32(r, &mut a.permissions);
    }
    if a.flags & ATTR_ACMODTIME != 0 {
        sftp_get_u32(r, &mut a.atime);
        sftp_get_u32(r, &mut a.mtime);
    }
    if a.flags & ATTR_EXTENDED != 0 {
        // name, value pairs: skipped
        let mut count = 0u32;
        sftp_get_u32(r, &mut count);
        let mut i = 0u32;
        while i < count && r.ok {
            sftp_get_data(r);
            sftp_get_data(r);
            i += 1;
        }
        a.flags &= !ATTR_EXTENDED;
    }
    r.ok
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
    let text =
        if own { fallback.to_string_lossy().into_owned() } else { String::from_utf8_lossy(message).into_owned() };
    gtk4::glib::Error::new(gcode, &text)
}
