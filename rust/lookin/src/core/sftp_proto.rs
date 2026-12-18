//! SFTP v3 packet encoding (src/core/sftp_proto.h): attributes, packets
//! written ("uint32 length, byte type, ...", big-endian) and read, and the
//! GError of a status reply. Pure, no I/O.

use crate::gettext::tr;
use crate::glib::Gboolean;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;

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

// GIOErrorEnum
use gtk4::gio::ffi::G_IO_ERROR_FAILED as IO_ERROR_FAILED;
use gtk4::gio::ffi::G_IO_ERROR_NOT_FOUND as IO_ERROR_NOT_FOUND;
use gtk4::gio::ffi::G_IO_ERROR_PERMISSION_DENIED as IO_ERROR_PERMISSION_DENIED;
use gtk4::gio::ffi::G_IO_ERROR_NOT_SUPPORTED as IO_ERROR_NOT_SUPPORTED;
use gtk4::gio::ffi::G_IO_ERROR_CONNECTION_CLOSED as IO_ERROR_CONNECTION_CLOSED;

type GError = c_void;

/// SftpAttrs (sftp_proto.h)
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SftpAttrs {
    pub flags: u32,
    pub size: u64,
    pub uid: u32,
    pub gid: u32,
    pub permissions: u32,
    pub atime: u32,
    pub mtime: u32,
}

/// SftpReader (sftp_proto.h)
#[repr(C)]
pub struct SftpReader {
    pub(crate) p: *const u8,
    pub(crate) left: usize,
    pub(crate) ok: Gboolean,
}

#[repr(C)]
struct GByteArray {
    data: *mut u8,
    len: u32,
}

extern "C" {
    fn g_byte_array_sized_new(reserved: u32) -> *mut GByteArray;
    fn g_byte_array_append(array: *mut GByteArray, data: *const u8, len: u32) -> *mut GByteArray;
    fn g_byte_array_free_to_bytes(array: *mut GByteArray) -> *mut c_void;
    fn g_utf8_make_valid(s: *const c_char, len: isize) -> *mut c_char;
    fn g_io_error_quark() -> u32;
    fn g_error_new_literal(domain: u32, code: c_int, message: *const c_char) -> *mut GError;
}

fn has_type(a: &SftpAttrs, kind: u32) -> Gboolean {
    (a.flags & ATTR_PERMISSIONS != 0 && a.permissions & S_IFMT == kind) as Gboolean
}

/// # Safety
/// `a` valid attributes.
pub unsafe extern "C" fn sftp_attrs_is_dir(a: *const SftpAttrs) -> Gboolean {
    has_type(&*a, S_IFDIR)
}

/// # Safety
/// `a` valid attributes.
pub unsafe extern "C" fn sftp_attrs_is_reg(a: *const SftpAttrs) -> Gboolean {
    has_type(&*a, S_IFREG)
}

/// # Safety
/// `a` valid attributes.
pub unsafe extern "C" fn sftp_attrs_is_link(a: *const SftpAttrs) -> Gboolean {
    has_type(&*a, S_IFLNK)
}

unsafe fn append(b: *mut c_void, bytes: &[u8]) {
    g_byte_array_append(b.cast(), bytes.as_ptr(), bytes.len() as u32);
}

/// A GByteArray holding the head of a packet: the length (set by
/// sftp_packet_finish()) and the type
pub extern "C" fn sftp_packet_begin(kind: u8) -> *mut c_void {
    // SAFETY: a new array
    unsafe {
        let b = g_byte_array_sized_new(64);
        append(b.cast(), &[0, 0, 0, 0, kind]);
        b.cast()
    }
}

/// # Safety
/// `b` a GByteArray.
pub unsafe extern "C" fn sftp_put_u32(b: *mut c_void, v: u32) {
    append(b, &v.to_be_bytes());
}

/// # Safety
/// `b` a GByteArray.
pub unsafe extern "C" fn sftp_put_u64(b: *mut c_void, v: u64) {
    sftp_put_u32(b, (v >> 32) as u32);
    sftp_put_u32(b, v as u32);
}

/// A string: its length then its bytes
///
/// # Safety
/// `b` a GByteArray; `data` holds len bytes.
pub unsafe extern "C" fn sftp_put_data(b: *mut c_void, data: *const c_void, len: usize) {
    sftp_put_u32(b, len as u32);
    if len > 0 {
        g_byte_array_append(b.cast(), data.cast(), len as u32);
    }
}

/// # Safety
/// `b` a GByteArray; `s` NULL or a C string.
pub unsafe extern "C" fn sftp_put_str(b: *mut c_void, s: *const c_char) {
    let bytes = if s.is_null() { &b""[..] } else { CStr::from_ptr(s).to_bytes() };
    sftp_put_data(b, bytes.as_ptr().cast(), bytes.len());
}

/// # Safety
/// `b` a GByteArray; `a` NULL (none) or attributes.
pub unsafe extern "C" fn sftp_put_attrs(b: *mut c_void, a: *const SftpAttrs) {
    let Some(a) = a.as_ref() else {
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

/// Sets the length; the array becomes the packet
///
/// # Safety
/// `b` from sftp_packet_begin(), not used afterwards.
pub unsafe extern "C" fn sftp_packet_finish(b: *mut c_void) -> *mut c_void {
    let a = b.cast::<GByteArray>();
    let len = (*a).len.wrapping_sub(4);
    std::ptr::copy_nonoverlapping(len.to_be_bytes().as_ptr(), (*a).data, 4);
    g_byte_array_free_to_bytes(a)
}

/// # Safety
/// `r` a reader; `data` NULL or len bytes that outlive the reads.
pub unsafe extern "C" fn sftp_reader_init(r: *mut SftpReader, data: *const c_void, len: usize) {
    *r = SftpReader { p: data.cast(), left: if data.is_null() { 0 } else { len }, ok: 1 };
}

/// The next n bytes; a failure past the end, and for every later read
unsafe fn take(r: &mut SftpReader, n: usize) -> Option<*const u8> {
    if r.ok == 0 || r.left < n {
        r.ok = 0;
        return None;
    }
    let p = r.p;
    r.p = r.p.wrapping_add(n);
    r.left -= n;
    Some(p)
}

/// # Safety
/// `r` an initialised reader; `v` valid.
pub unsafe extern "C" fn sftp_get_u8(r: *mut SftpReader, v: *mut u8) -> Gboolean {
    let Some(x) = take(&mut *r, 1) else { return 0 };
    *v = *x;
    1
}

/// # Safety
/// `r` an initialised reader; `v` valid.
pub unsafe extern "C" fn sftp_get_u32(r: *mut SftpReader, v: *mut u32) -> Gboolean {
    let Some(x) = take(&mut *r, 4) else { return 0 };
    *v = u32::from_be_bytes(*x.cast::<[u8; 4]>());
    1
}

/// # Safety
/// `r` an initialised reader; `v` valid.
pub unsafe extern "C" fn sftp_get_u64(r: *mut SftpReader, v: *mut u64) -> Gboolean {
    let (mut hi, mut lo) = (0u32, 0u32);
    if sftp_get_u32(r, &mut hi) == 0 || sftp_get_u32(r, &mut lo) == 0 {
        return 0;
    }
    *v = (hi as u64) << 32 | lo as u64;
    1
}

/// A string, pointing into the packet
///
/// # Safety
/// `r` an initialised reader; `data`, `len` valid.
pub unsafe extern "C" fn sftp_get_data(r: *mut SftpReader, data: *mut *const u8, len: *mut u32) -> Gboolean {
    let mut n = 0u32;
    if sftp_get_u32(r, &mut n) == 0 {
        return 0;
    }
    let Some(p) = take(&mut *r, n as usize) else { return 0 };
    *data = p;
    *len = n;
    1
}

/// A string as a new UTF-8 text (invalid bytes replaced), NULL on failure
///
/// # Safety
/// `r` an initialised reader.
pub unsafe extern "C" fn sftp_get_str(r: *mut SftpReader) -> *mut c_char {
    let (mut data, mut len) = (std::ptr::null(), 0u32);
    if sftp_get_data(r, &mut data, &mut len) == 0 {
        return null_mut();
    }
    g_utf8_make_valid(data.cast(), len as isize)
}

/// # Safety
/// `r` an initialised reader; `a` valid.
pub unsafe extern "C" fn sftp_get_attrs(r: *mut SftpReader, a: *mut SftpAttrs) -> Gboolean {
    *a = SftpAttrs::default();
    let a = &mut *a;
    if sftp_get_u32(r, &mut a.flags) == 0 {
        return 0;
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
        let (mut d, mut n) = (std::ptr::null(), 0u32);
        let mut i = 0u32;
        while i < count && (*r).ok != 0 {
            sftp_get_data(r, &mut d, &mut n);
            sftp_get_data(r, &mut d, &mut n);
            i += 1;
        }
        a.flags &= !ATTR_EXTENDED;
    }
    (*r).ok
}

/// The GError of a status reply that is not SFTP_OK
///
/// # Safety
/// `message` NULL or a C string.
pub unsafe extern "C" fn sftp_status_error(code: u32, message: *const c_char) -> *mut GError {
    let (gcode, fallback) = match code {
        NO_SUCH_FILE => (IO_ERROR_NOT_FOUND, tr("no such file or folder")),
        PERMISSION_DENIED => (IO_ERROR_PERMISSION_DENIED, tr("permission denied")),
        OP_UNSUPPORTED => (IO_ERROR_NOT_SUPPORTED, tr("the remote machine does not support this operation")),
        NO_CONNECTION | CONNECTION_LOST => (IO_ERROR_CONNECTION_CLOSED, tr("the connection to the remote machine was lost")),
        EOF => (IO_ERROR_FAILED, tr("end of file")),
        _ => (IO_ERROR_FAILED, tr("the remote operation failed")),
    };
    // The server's text (English) only says more for a plain failure
    let own = gcode != IO_ERROR_FAILED || code == EOF || message.is_null() || *message == 0;
    g_error_new_literal(g_io_error_quark(), gcode, if own { fallback.as_ptr() } else { message })
}
