//! sftp_proto: packets written as SFTP v3 bytes, read back, reads past the
//! end, attributes with extended pairs, the errors of status replies.

use crate::support::Suite;
use gtk4::glib::translate::IntoGlib;
use lookin::core::sftp_proto::{
    sftp_attrs_is_dir, sftp_attrs_is_reg, sftp_get_attrs, sftp_get_data, sftp_get_str, sftp_get_u32, sftp_get_u64, sftp_get_u8,
    sftp_packet_begin, sftp_packet_finish, sftp_put_attrs, sftp_put_str, sftp_put_u32, sftp_put_u64, sftp_reader_init, sftp_status_error,
    SftpAttrs,
};

pub const SUITE: Suite = Suite {
    name: "sftp_proto",
    display: false,
    cases: &[("write", write), ("read", read), ("attrs", attrs), ("status", status)],
    ..Suite::BASE
};

// core/sftp_proto.rs
use lookin::core::sftp_proto::{SFTP_EOF, SFTP_FAILURE, SFTP_NO_SUCH_FILE, SFTP_OPEN};
const SFTP_CONNECTION_LOST: u32 = 7;
use lookin::core::sftp_proto::{SFTP_ATTR_PERMISSIONS, SFTP_ATTR_SIZE};
const SFTP_ATTR_EXTENDED: u32 = 0x8000_0000;
const SFTP_S_IFDIR: u32 = 0o040000;

// GIOErrorEnum (gio/gioenums.h)
use gtk4::gio::ffi::G_IO_ERROR_FAILED;
use gtk4::gio::ffi::G_IO_ERROR_NOT_FOUND;
use gtk4::gio::ffi::G_IO_ERROR_CONNECTION_CLOSED;

fn attrs_new(flags: u32, permissions: u32) -> SftpAttrs {
    SftpAttrs { flags, size: 0, uid: 0, gid: 0, permissions, atime: 0, mtime: 0 }
}

fn write() {
    let mut b = sftp_packet_begin(SFTP_OPEN);
    sftp_put_u32(&mut b, 0x01020304);
    sftp_put_u64(&mut b, 0x0a0b0c0d0e0f1011);
    sftp_put_str(&mut b, b"ab");
    sftp_put_str(&mut b, b""); // NULL in C
    let a = attrs_new(SFTP_ATTR_PERMISSIONS | SFTP_ATTR_EXTENDED, 0o644);
    sftp_put_attrs(&mut b, Some(&a));
    sftp_put_attrs(&mut b, None);
    let bytes = sftp_packet_finish(b);
    let want: &[u8] = &[
        0, 0, 0, 35, SFTP_OPEN, 1, 2, 3, 4, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10, 0x11, 0, 0, 0, 2, b'a', b'b', 0, 0, 0, 0, 0, 0, 0, 4, 0,
        0, 0x01, 0xa4, 0, 0, 0, 0,
    ];
    assert_eq!(&bytes[..], want);
}

fn read() {
    let data: [u8; 16] = [7, 0, 0, 0, 3, b'h', 0xff, b'i', 0, 0, 0, 1, 0, 0, 0, 2];
    let mut r = sftp_reader_init(&data);
    let mut u8_ = 0u8;
    assert!(sftp_get_u8(&mut r, &mut u8_));
    assert_eq!(u8_, 7);
    let s = sftp_get_str(&mut r).map(|s| s.into_string().unwrap());
    assert_eq!(s.as_deref(), Some("h\u{fffd}i")); // the invalid byte replaced
    let mut v = 0u64;
    assert!(sftp_get_u64(&mut r, &mut v));
    assert_eq!(v, 0x100000002);
    let mut x = 0u32;
    assert!(!sftp_get_u32(&mut r, &mut x)); // past the end
    assert!(!r.ok());
    let mut r = sftp_reader_init(&data);
    assert!(sftp_get_data(&mut r).is_none()); // 0x07000000 bytes
    assert!(!sftp_get_u8(&mut r, &mut u8_)); // later reads fail too
    let r = sftp_reader_init(&[]);
    assert_eq!(r.left(), 0);
}

fn attrs() {
    // The fields after a packet's head (length, type)
    let mut b = sftp_packet_begin(0);
    sftp_put_u32(&mut b, SFTP_ATTR_SIZE | SFTP_ATTR_PERMISSIONS | SFTP_ATTR_EXTENDED);
    sftp_put_u64(&mut b, 42);
    sftp_put_u32(&mut b, SFTP_S_IFDIR | 0o755);
    sftp_put_u32(&mut b, 2); // two extended pairs
    for _ in 0..4 {
        sftp_put_str(&mut b, b"x");
    }
    sftp_put_u32(&mut b, 99);
    let bytes = sftp_packet_finish(b);
    let mut r = sftp_reader_init(&bytes[5..]);
    let mut a = attrs_new(0, 0);
    assert!(sftp_get_attrs(&mut r, &mut a));
    assert_eq!(a.flags, SFTP_ATTR_SIZE | SFTP_ATTR_PERMISSIONS);
    assert_eq!(a.size, 42);
    assert!(sftp_attrs_is_dir(&a));
    assert!(!sftp_attrs_is_reg(&a));
    let mut next = 0u32;
    assert!(sftp_get_u32(&mut r, &mut next));
    assert_eq!(next, 99);
    a.flags = 0;
    assert!(!sftp_attrs_is_dir(&a)); // no permissions
}

/// The error of a status: (domain is G_IO_ERROR, code, message)
fn status_error(code: u32, message: Option<&std::ffi::CStr>) -> (bool, i32, String) {
    let e = sftp_status_error(code, message.map_or(&b""[..], |m| m.to_bytes()));
    let kind = e.kind::<gtk4::gio::IOErrorEnum>();
    (kind.is_some(), kind.map_or(-1, |k| k.into_glib()), e.message().to_string())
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
