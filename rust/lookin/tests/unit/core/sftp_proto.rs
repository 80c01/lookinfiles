//! sftp_proto: packets written as SFTP v3 bytes, read back, reads past the
//! end, attributes with extended pairs, the errors of status replies.

use crate::support::{owned, Suite};
use glib::ffi::{g_error_free, GError};
use lookin::core::sftp_proto::{
    sftp_attrs_is_dir, sftp_attrs_is_reg, sftp_get_attrs, sftp_get_data, sftp_get_str, sftp_get_u32, sftp_get_u64, sftp_get_u8,
    sftp_packet_begin, sftp_packet_finish, sftp_put_attrs, sftp_put_str, sftp_put_u32, sftp_put_u64, sftp_reader_init, sftp_status_error,
    SftpAttrs, SftpReader,
};
use std::ffi::c_void;

pub const SUITE: Suite = Suite {
    name: "sftp_proto",
    display: false,
    cases: &[("write", write), ("read", read), ("attrs", attrs), ("status", status)],
    ..Suite::BASE
};

// src/core/sftp_proto.h
const SFTP_OPEN: u8 = 3;
const SFTP_EOF: u32 = 1;
const SFTP_NO_SUCH_FILE: u32 = 2;
const SFTP_FAILURE: u32 = 4;
const SFTP_CONNECTION_LOST: u32 = 7;
const SFTP_ATTR_SIZE: u32 = 0x01;
const SFTP_ATTR_PERMISSIONS: u32 = 0x04;
const SFTP_ATTR_EXTENDED: u32 = 0x8000_0000;
const SFTP_S_IFDIR: u32 = 0o040000;

// GIOErrorEnum (gio/gioenums.h)
const G_IO_ERROR_FAILED: i32 = 0;
const G_IO_ERROR_NOT_FOUND: i32 = 1;
const G_IO_ERROR_CONNECTION_CLOSED: i32 = 44;

extern "C" {
    fn g_io_error_quark() -> u32;
}

/// SftpReader of src/core/sftp_proto.h (its Rust fields are crate-private)
#[repr(C)]
struct Reader {
    p: *const u8,
    left: usize,
    ok: i32,
}

impl Reader {
    fn new(data: *const u8, len: usize) -> Reader {
        let mut r = Reader { p: std::ptr::null(), left: 0, ok: 0 };
        // SAFETY: data is NULL or holds len bytes, kept by the case while r is used
        unsafe { sftp_reader_init(r.ptr(), data.cast(), len) };
        r
    }
    fn ptr(&mut self) -> *mut SftpReader {
        self as *mut Reader as *mut SftpReader
    }
}

fn attrs_new(flags: u32, permissions: u32) -> SftpAttrs {
    SftpAttrs { flags, size: 0, uid: 0, gid: 0, permissions, atime: 0, mtime: 0 }
}

fn write() {
    // SAFETY: a packet of our own, finished once; C strings or NULL
    unsafe {
        let b = sftp_packet_begin(SFTP_OPEN);
        sftp_put_u32(b, 0x01020304);
        sftp_put_u64(b, 0x0a0b0c0d0e0f1011);
        sftp_put_str(b, c"ab".as_ptr());
        sftp_put_str(b, std::ptr::null());
        let a = attrs_new(SFTP_ATTR_PERMISSIONS | SFTP_ATTR_EXTENDED, 0o644);
        sftp_put_attrs(b, &a);
        sftp_put_attrs(b, std::ptr::null());
        let bytes = sftp_packet_finish(b) as *mut glib::ffi::GBytes;
        let want: &[u8] = &[
            0, 0, 0, 35, SFTP_OPEN, 1, 2, 3, 4, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10, 0x11, 0, 0, 0, 2, b'a', b'b', 0, 0, 0, 0, 0, 0, 0, 4, 0,
            0, 0x01, 0xa4, 0, 0, 0, 0,
        ];
        let mut n = 0usize;
        let p = glib::ffi::g_bytes_get_data(bytes, &mut n) as *const u8;
        assert_eq!(std::slice::from_raw_parts(p, n), want);
        glib::ffi::g_bytes_unref(bytes);
    }
}

fn read() {
    let data: [u8; 16] = [7, 0, 0, 0, 3, b'h', 0xff, b'i', 0, 0, 0, 1, 0, 0, 0, 2];
    let mut r = Reader::new(data.as_ptr(), data.len());
    // SAFETY: a reader over data, alive
    unsafe {
        let mut u8_ = 0u8;
        assert!(sftp_get_u8(r.ptr(), &mut u8_) != 0);
        assert_eq!(u8_, 7);
        let s = owned(sftp_get_str(r.ptr()));
        assert_eq!(s.as_deref(), Some("h\u{fffd}i")); // the invalid byte replaced
        let mut v = 0u64;
        assert!(sftp_get_u64(r.ptr(), &mut v) != 0);
        assert_eq!(v, 0x100000002);
        let mut x = 0u32;
        assert!(sftp_get_u32(r.ptr(), &mut x) == 0); // past the end
        assert!(r.ok == 0);
        let mut r = Reader::new(data.as_ptr(), data.len());
        let mut d: *const u8 = std::ptr::null();
        let mut len = 0u32;
        assert!(sftp_get_data(r.ptr(), &mut d, &mut len) == 0); // 0x07000000 bytes
        assert!(sftp_get_u8(r.ptr(), &mut u8_) == 0); // later reads fail too
        let r = Reader::new(std::ptr::null(), 10);
        assert_eq!(r.left, 0);
    }
}

fn attrs() {
    // SAFETY: a byte array of our own, read while alive
    unsafe {
        let b = glib::ffi::g_byte_array_new();
        let bp = b as *mut c_void;
        sftp_put_u32(bp, SFTP_ATTR_SIZE | SFTP_ATTR_PERMISSIONS | SFTP_ATTR_EXTENDED);
        sftp_put_u64(bp, 42);
        sftp_put_u32(bp, SFTP_S_IFDIR | 0o755);
        sftp_put_u32(bp, 2); // two extended pairs
        for _ in 0..4 {
            sftp_put_str(bp, c"x".as_ptr());
        }
        sftp_put_u32(bp, 99);
        let mut r = Reader::new((*b).data, (*b).len as usize);
        let mut a = attrs_new(0, 0);
        assert!(sftp_get_attrs(r.ptr(), &mut a) != 0);
        assert_eq!(a.flags, SFTP_ATTR_SIZE | SFTP_ATTR_PERMISSIONS);
        assert_eq!(a.size, 42);
        assert!(sftp_attrs_is_dir(&a) != 0);
        assert!(sftp_attrs_is_reg(&a) == 0);
        let mut next = 0u32;
        assert!(sftp_get_u32(r.ptr(), &mut next) != 0);
        assert_eq!(next, 99);
        a.flags = 0;
        assert!(sftp_attrs_is_dir(&a) == 0); // no permissions
        glib::ffi::g_byte_array_unref(b);
    }
}

/// The error of a status: (domain is G_IO_ERROR, code, message)
fn status_error(code: u32, message: Option<&std::ffi::CStr>) -> (bool, i32, String) {
    // SAFETY: NULL or a C string; the error handed over, freed here
    unsafe {
        let e = sftp_status_error(code, message.map_or(std::ptr::null(), |m| m.as_ptr())) as *mut GError;
        assert!(!e.is_null());
        let out = ((*e).domain == g_io_error_quark(), (*e).code, crate::support::borrowed((*e).message).unwrap().to_string());
        g_error_free(e);
        out
    }
}

fn status() {
    let (io, code, message) = status_error(SFTP_NO_SUCH_FILE, Some(c"gone"));
    assert!(io);
    assert_eq!(code, G_IO_ERROR_NOT_FOUND);
    assert_eq!(message, "no such file or folder");
    let (io, code, message) = status_error(SFTP_FAILURE, Some(c"disk full"));
    assert!(io);
    assert_eq!(code, G_IO_ERROR_FAILED);
    assert_eq!(message, "disk full");
    let (_, _, message) = status_error(SFTP_EOF, Some(c"eof"));
    assert_eq!(message, "end of file");
    let (io, code, _) = status_error(SFTP_CONNECTION_LOST, None);
    assert!(io);
    assert_eq!(code, G_IO_ERROR_CONNECTION_CLOSED);
}
