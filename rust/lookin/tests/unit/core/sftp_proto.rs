//! sftp_proto: packets written as SFTP v3 bytes, read back, reads past the
//! end, attributes with extended pairs, the errors of status replies.

use crate::support::Suite;
use gtk4::glib::translate::IntoGlib;
use lookin::core::sftp_proto::{sftp_status_error, SftpAttrs, SftpPacket, SftpReader};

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
use gtk4::gio::ffi::G_IO_ERROR_CONNECTION_CLOSED;
use gtk4::gio::ffi::G_IO_ERROR_FAILED;
use gtk4::gio::ffi::G_IO_ERROR_NOT_FOUND;

fn attrs_new(flags: u32, permissions: u32) -> SftpAttrs {
    SftpAttrs { flags, size: 0, uid: 0, gid: 0, permissions, atime: 0, mtime: 0 }
}

fn write() {
    let mut b = SftpPacket::new(SFTP_OPEN);
    b.put_u32(0x01020304);
    b.put_u64(0x0a0b0c0d0e0f1011);
    b.put_str(b"ab");
    b.put_str(b""); // NULL in C
    let a = attrs_new(SFTP_ATTR_PERMISSIONS | SFTP_ATTR_EXTENDED, 0o644);
    b.put_attrs(Some(&a));
    b.put_attrs(None);
    let bytes = b.finish();
    let want: &[u8] = &[
        0, 0, 0, 35, SFTP_OPEN, 1, 2, 3, 4, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10, 0x11, 0, 0, 0, 2, b'a', b'b', 0,
        0, 0, 0, 0, 0, 0, 4, 0, 0, 0x01, 0xa4, 0, 0, 0, 0,
    ];
    assert_eq!(&bytes[..], want);
}

fn read() {
    let data: [u8; 16] = [7, 0, 0, 0, 3, b'h', 0xff, b'i', 0, 0, 0, 1, 0, 0, 0, 2];
    let mut r = SftpReader::new(&data);
    let u8_ = r.get_u8().unwrap();
    assert_eq!(u8_, 7);
    let s = r.get_str().map(|s| s.into_string().unwrap());
    assert_eq!(s.as_deref(), Some("h\u{fffd}i")); // the invalid byte replaced
    let v = r.get_u64().unwrap();
    assert_eq!(v, 0x100000002);
    assert!(r.get_u32().is_none()); // past the end
    assert!(!r.ok());
    let mut r = SftpReader::new(&data);
    assert!(r.get_data().is_none()); // 0x07000000 bytes
    assert!(r.get_u8().is_none()); // later reads fail too
    let r = SftpReader::new(&[]);
    assert_eq!(r.left(), 0);
}

fn attrs() {
    // The fields after a packet's head (length, type)
    let mut b = SftpPacket::new(0);
    b.put_u32(SFTP_ATTR_SIZE | SFTP_ATTR_PERMISSIONS | SFTP_ATTR_EXTENDED);
    b.put_u64(42);
    b.put_u32(SFTP_S_IFDIR | 0o755);
    b.put_u32(2); // two extended pairs
    for _ in 0..4 {
        b.put_str(b"x");
    }
    b.put_u32(99);
    let bytes = b.finish();
    let mut r = SftpReader::new(&bytes[5..]);
    let mut a = r.get_attrs().unwrap();
    assert_eq!(a.flags, SFTP_ATTR_SIZE | SFTP_ATTR_PERMISSIONS);
    assert_eq!(a.size, 42);
    assert!(a.is_dir());
    assert!(!a.is_reg());
    let next = r.get_u32().unwrap();
    assert_eq!(next, 99);
    a.flags = 0;
    assert!(!a.is_dir()); // no permissions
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
