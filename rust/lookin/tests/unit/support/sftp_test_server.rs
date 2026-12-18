//! A small SFTP v3 server for the suites (tests/sftp_test_server.h before):
//! POSIX calls on the paths asked, as OpenSSH's sftp-server; server_main()
//! serves until its input closes.

use glib::ffi as gl;
use lookin::core::sftp_proto::{
    sftp_get_attrs, sftp_get_data, sftp_get_str, sftp_get_u32, sftp_get_u64, sftp_get_u8, sftp_packet_begin, sftp_packet_finish,
    sftp_put_attrs, sftp_put_data, sftp_put_str, sftp_put_u32, sftp_reader_init, SftpAttrs, SftpReader,
};
use std::ffi::{c_char, c_int, c_void, CStr, CString};

// src/core/sftp_proto.h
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
pub const SFTP_OP_UNSUPPORTED: u32 = 8;
pub const SFTP_OPEN_READ: u32 = 0x01;
pub const SFTP_OPEN_WRITE: u32 = 0x02;
pub const SFTP_OPEN_APPEND: u32 = 0x04;
pub const SFTP_OPEN_CREAT: u32 = 0x08;
pub const SFTP_OPEN_TRUNC: u32 = 0x10;
pub const SFTP_OPEN_EXCL: u32 = 0x20;
pub const SFTP_ATTR_SIZE: u32 = 0x01;
pub const SFTP_ATTR_UIDGID: u32 = 0x02;
pub const SFTP_ATTR_PERMISSIONS: u32 = 0x04;
pub const SFTP_ATTR_ACMODTIME: u32 = 0x08;

/// SftpReader of src/core/sftp_proto.h (its Rust fields are crate-private)
#[repr(C)]
pub struct Reader {
    pub p: *const u8,
    pub left: usize,
    pub ok: c_int,
}

impl Reader {
    /// A reader of the len bytes at data (kept alive by the caller)
    pub fn new(data: *const u8, len: usize) -> Reader {
        let mut r = Reader { p: std::ptr::null(), left: 0, ok: 0 };
        // SAFETY: data is NULL or holds len bytes, kept by the caller while r is used
        unsafe { sftp_reader_init(r.ptr(), data.cast(), len) };
        r
    }
    pub fn ptr(&mut self) -> *mut SftpReader {
        self as *mut Reader as *mut SftpReader
    }
}

/// The server's settings
#[derive(Clone, Copy, Default)]
pub struct Server {
    /// requests come in there
    pub fd: c_int,
    /// replies go there (fd for a socket)
    pub out_fd: c_int,
    /// DATA of at most 1000 bytes
    pub short_reads: bool,
    /// announce posix-rename@openssh.com
    pub posix_rename: bool,
    /// > 0: hang up after that many packets
    pub die_after: i32,
}

struct Handle {
    fd: c_int,
    dir: *mut libc::DIR,
    path: Option<CString>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle's own descriptors
        unsafe {
            if self.fd >= 0 {
                libc::close(self.fd);
            }
            if !self.dir.is_null() {
                libc::closedir(self.dir);
            }
        }
    }
}

fn read_full(fd: c_int, buf: &mut [u8]) -> bool {
    let mut done = 0;
    while done < buf.len() {
        // SAFETY: the rest of buf
        let r = unsafe { libc::read(fd, buf[done..].as_mut_ptr().cast(), buf.len() - done) };
        if r < 0 && errno() == libc::EINTR {
            continue;
        }
        if r <= 0 {
            return false;
        }
        done += r as usize;
    }
    true
}

unsafe fn write_bytes(fd: c_int, b: *mut c_void) {
    unsafe {
        let b = b as *mut gl::GBytes;
        let mut n: usize = 0;
        let mut p = gl::g_bytes_get_data(b, &mut n) as *const u8;
        while n > 0 {
            let w = libc::write(fd, p.cast(), n);
            if w < 0 && errno() == libc::EINTR {
                continue;
            }
            if w <= 0 {
                break;
            }
            p = p.add(w as usize);
            n -= w as usize;
        }
        gl::g_bytes_unref(b);
    }
}

fn errno() -> c_int {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn errno_status(e: c_int) -> u32 {
    if e == libc::ENOENT || e == libc::ENOTDIR {
        return SFTP_NO_SUCH_FILE;
    }
    if e == libc::EACCES || e == libc::EPERM {
        return SFTP_PERMISSION_DENIED;
    }
    SFTP_FAILURE
}

unsafe fn status(id: u32, code: u32) -> *mut c_void {
    unsafe {
        let b = sftp_packet_begin(SFTP_STATUS);
        sftp_put_u32(b, id);
        sftp_put_u32(b, code);
        sftp_put_str(b, if code == SFTP_OK { c"Success".as_ptr() } else { c"Failure".as_ptr() });
        sftp_put_str(b, c"".as_ptr());
        sftp_packet_finish(b)
    }
}

fn stat_attrs(st: &libc::stat) -> SftpAttrs {
    SftpAttrs {
        flags: SFTP_ATTR_SIZE | SFTP_ATTR_UIDGID | SFTP_ATTR_PERMISSIONS | SFTP_ATTR_ACMODTIME,
        size: st.st_size as u64,
        uid: st.st_uid,
        gid: st.st_gid,
        permissions: st.st_mode,
        atime: st.st_atime as u32,
        mtime: st.st_mtime as u32,
    }
}

/// Attributes with every field 0
pub fn zero_attrs() -> SftpAttrs {
    SftpAttrs::default()
}

unsafe fn attrs_reply(id: u32, rc: c_int, st: &libc::stat) -> *mut c_void {
    unsafe {
        if rc != 0 {
            return status(id, errno_status(errno()));
        }
        let a = stat_attrs(st);
        let b = sftp_packet_begin(SFTP_ATTRS);
        sftp_put_u32(b, id);
        sftp_put_attrs(b, &a);
        sftp_packet_finish(b)
    }
}

unsafe fn handle_reply_of(id: u32, handles: &mut Vec<Handle>, h: Handle) -> *mut c_void {
    handles.push(h);
    let index = (handles.len() - 1) as u32;
    unsafe {
        let b = sftp_packet_begin(SFTP_HANDLE);
        sftp_put_u32(b, id);
        sftp_put_data(b, (&index as *const u32).cast(), size_of::<u32>());
        sftp_packet_finish(b)
    }
}

unsafe fn get_handle<'a>(r: &mut Reader, handles: &'a mut [Handle]) -> Option<&'a mut Handle> {
    let mut d: *const u8 = std::ptr::null();
    let mut n: u32 = 0;
    unsafe {
        if sftp_get_data(r.ptr(), &mut d, &mut n) == 0 || n as usize != size_of::<u32>() {
            return None;
        }
        let index = std::ptr::read_unaligned(d as *const u32);
        handles.get_mut(index as usize)
    }
}

/// The C string read (owned), None when the packet is short
unsafe fn get_str(r: &mut Reader) -> Option<CString> {
    unsafe {
        let p = sftp_get_str(r.ptr());
        if p.is_null() {
            return None;
        }
        let s = CStr::from_ptr(p).to_owned();
        gl::g_free(p.cast());
        Some(s)
    }
}

fn path_ptr(p: &Option<CString>) -> *const c_char {
    p.as_ref().map_or(std::ptr::null(), |s| s.as_ptr())
}

unsafe fn serve_one(s: &Server, kind: u8, id: u32, r: &mut Reader, handles: &mut Vec<Handle>) -> *mut c_void {
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        match kind {
            SFTP_OPEN => {
                let path = get_str(r);
                let mut pflags: u32 = 0;
                let mut a = zero_attrs();
                sftp_get_u32(r.ptr(), &mut pflags);
                sftp_get_attrs(r.ptr(), &mut a);
                let mut flags = if pflags & SFTP_OPEN_READ != 0 && pflags & SFTP_OPEN_WRITE != 0 {
                    libc::O_RDWR
                } else if pflags & SFTP_OPEN_WRITE != 0 {
                    libc::O_WRONLY
                } else {
                    libc::O_RDONLY
                };
                if pflags & SFTP_OPEN_CREAT != 0 {
                    flags |= libc::O_CREAT;
                }
                if pflags & SFTP_OPEN_TRUNC != 0 {
                    flags |= libc::O_TRUNC;
                }
                if pflags & SFTP_OPEN_EXCL != 0 {
                    flags |= libc::O_EXCL;
                }
                if pflags & SFTP_OPEN_APPEND != 0 {
                    flags |= libc::O_APPEND;
                }
                let mode = if a.flags & SFTP_ATTR_PERMISSIONS != 0 { a.permissions & 0o7777 } else { 0o666 };
                let fd = libc::open(path_ptr(&path), flags, mode as libc::c_uint);
                if fd < 0 {
                    status(id, errno_status(errno()))
                } else {
                    handle_reply_of(id, handles, Handle { fd, dir: std::ptr::null_mut(), path: None })
                }
            }
            SFTP_OPENDIR => {
                let path = get_str(r);
                let d = libc::opendir(path_ptr(&path));
                if d.is_null() {
                    status(id, errno_status(errno()))
                } else {
                    handle_reply_of(id, handles, Handle { fd: -1, dir: d, path })
                }
            }
            SFTP_CLOSE => {
                let Some(h) = get_handle(r, handles) else { return status(id, SFTP_FAILURE) };
                if h.fd >= 0 {
                    libc::close(h.fd);
                }
                if !h.dir.is_null() {
                    libc::closedir(h.dir);
                }
                h.fd = -1;
                h.dir = std::ptr::null_mut();
                status(id, SFTP_OK)
            }
            SFTP_READ => {
                let h = get_handle(r, handles).map(|h| h.fd);
                let mut off: u64 = 0;
                let mut len: u32 = 0;
                sftp_get_u64(r.ptr(), &mut off);
                sftp_get_u32(r.ptr(), &mut len);
                let fd = match h {
                    Some(fd) if fd >= 0 => fd,
                    _ => return status(id, SFTP_FAILURE),
                };
                if s.short_reads {
                    len = len.min(1000);
                }
                let mut buf = vec![0u8; len as usize];
                let n = libc::pread(fd, buf.as_mut_ptr().cast(), len as usize, off as libc::off_t);
                if n < 0 {
                    status(id, errno_status(errno()))
                } else if n == 0 {
                    status(id, SFTP_EOF)
                } else {
                    let b = sftp_packet_begin(SFTP_DATA);
                    sftp_put_u32(b, id);
                    sftp_put_data(b, buf.as_ptr().cast(), n as usize);
                    sftp_packet_finish(b)
                }
            }
            SFTP_WRITE => {
                let h = get_handle(r, handles).map(|h| h.fd);
                let mut off: u64 = 0;
                let mut d: *const u8 = std::ptr::null();
                let mut n: u32 = 0;
                sftp_get_u64(r.ptr(), &mut off);
                sftp_get_data(r.ptr(), &mut d, &mut n);
                let fd = match h {
                    Some(fd) if fd >= 0 => fd,
                    _ => return status(id, SFTP_FAILURE),
                };
                let ok = libc::pwrite(fd, d.cast(), n as usize, off as libc::off_t) == n as isize;
                status(id, if ok { SFTP_OK } else { errno_status(errno()) })
            }
            SFTP_FSTAT => {
                let fd = match get_handle(r, handles).map(|h| h.fd) {
                    Some(fd) if fd >= 0 => fd,
                    _ => return status(id, SFTP_FAILURE),
                };
                let rc = libc::fstat(fd, &mut st);
                attrs_reply(id, rc, &st)
            }
            SFTP_FSETSTAT => {
                let h = get_handle(r, handles).map(|h| h.fd);
                let mut a = zero_attrs();
                sftp_get_attrs(r.ptr(), &mut a);
                let fd = match h {
                    Some(fd) if fd >= 0 => fd,
                    _ => return status(id, SFTP_FAILURE),
                };
                let rc = if a.flags & SFTP_ATTR_PERMISSIONS != 0 { libc::fchmod(fd, a.permissions & 0o7777) } else { 0 };
                status(id, if rc == 0 { SFTP_OK } else { errno_status(errno()) })
            }
            SFTP_READDIR => {
                let Some(h) = get_handle(r, handles) else { return status(id, SFTP_FAILURE) };
                if h.dir.is_null() {
                    return status(id, SFTP_FAILURE);
                }
                let names: *mut c_void = gl::g_byte_array_new().cast();
                let mut count: u32 = 0;
                // A few a time: several READDIRs
                while count < 3 {
                    let de = libc::readdir(h.dir);
                    if de.is_null() {
                        break;
                    }
                    let name = (*de).d_name.as_ptr();
                    let base = CStr::from_ptr(h.path.as_ref().unwrap().as_ptr()).to_bytes();
                    let mut full = base.to_vec();
                    full.push(b'/');
                    full.extend_from_slice(CStr::from_ptr(name).to_bytes());
                    let full = CString::new(full).unwrap();
                    let mut a = zero_attrs();
                    if libc::lstat(full.as_ptr(), &mut st) == 0 {
                        a = stat_attrs(&st);
                    }
                    sftp_put_str(names, name);
                    sftp_put_str(names, name); // longname
                    sftp_put_attrs(names, &a);
                    count += 1;
                }
                let out = if count == 0 {
                    status(id, SFTP_EOF)
                } else {
                    let b = sftp_packet_begin(SFTP_NAME);
                    sftp_put_u32(b, id);
                    sftp_put_u32(b, count);
                    let n = names as *mut gl::GByteArray;
                    gl::g_byte_array_append(b.cast(), (*n).data, (*n).len);
                    sftp_packet_finish(b)
                };
                gl::g_byte_array_unref(names.cast());
                out
            }
            SFTP_LSTAT | SFTP_STAT => {
                let path = get_str(r);
                let rc = if kind == SFTP_STAT { libc::stat(path_ptr(&path), &mut st) } else { libc::lstat(path_ptr(&path), &mut st) };
                attrs_reply(id, rc, &st)
            }
            SFTP_REMOVE => {
                let path = get_str(r);
                status(id, if libc::unlink(path_ptr(&path)) == 0 { SFTP_OK } else { errno_status(errno()) })
            }
            SFTP_RMDIR => {
                let path = get_str(r);
                status(id, if libc::rmdir(path_ptr(&path)) == 0 { SFTP_OK } else { errno_status(errno()) })
            }
            SFTP_MKDIR => {
                let path = get_str(r);
                let mut a = zero_attrs();
                sftp_get_attrs(r.ptr(), &mut a);
                let mode = if a.flags & SFTP_ATTR_PERMISSIONS != 0 { a.permissions & 0o7777 } else { 0o777 };
                status(id, if libc::mkdir(path_ptr(&path), mode as libc::mode_t) == 0 { SFTP_OK } else { errno_status(errno()) })
            }
            SFTP_REALPATH => {
                let path = get_str(r);
                let resolved = libc::realpath(path_ptr(&path), std::ptr::null_mut());
                if resolved.is_null() {
                    status(id, errno_status(errno()))
                } else {
                    let b = sftp_packet_begin(SFTP_NAME);
                    sftp_put_u32(b, id);
                    sftp_put_u32(b, 1);
                    sftp_put_str(b, resolved);
                    sftp_put_str(b, resolved);
                    sftp_put_attrs(b, std::ptr::null());
                    libc::free(resolved.cast());
                    sftp_packet_finish(b)
                }
            }
            SFTP_RENAME => {
                // As sftp-server: never over an existing file
                let path = get_str(r);
                let to = get_str(r);
                if libc::lstat(path_ptr(&to), &mut st) == 0 {
                    status(id, SFTP_FAILURE)
                } else {
                    let ok = libc::rename(path_ptr(&path), path_ptr(&to)) == 0;
                    status(id, if ok { SFTP_OK } else { errno_status(errno()) })
                }
            }
            SFTP_EXTENDED => {
                let name = get_str(r);
                if s.posix_rename && name.as_deref() == Some(c"posix-rename@openssh.com") {
                    let path = get_str(r);
                    let to = get_str(r);
                    let ok = libc::rename(path_ptr(&path), path_ptr(&to)) == 0;
                    status(id, if ok { SFTP_OK } else { errno_status(errno()) })
                } else {
                    status(id, SFTP_OP_UNSUPPORTED)
                }
            }
            _ => status(id, SFTP_OP_UNSUPPORTED),
        }
    }
}

/// Serve until the input closes (run it in a thread of its own), then
/// close the descriptors
pub fn server_main(s: Server) {
    let mut handles: Vec<Handle> = Vec::new();
    let mut count = 0;
    loop {
        let mut head = [0u8; 4];
        if !read_full(s.fd, &mut head) {
            break;
        }
        let len = u32::from_be_bytes(head) as usize;
        let mut body = vec![0u8; len];
        if !read_full(s.fd, &mut body) {
            break;
        }
        if s.die_after > 0 {
            count += 1;
            if count > s.die_after {
                break;
            }
        }
        let mut r = Reader::new(body.as_ptr(), len);
        let mut kind: u8 = 0;
        // SAFETY: r reads body, alive here; the packets are the server's own
        unsafe {
            sftp_get_u8(r.ptr(), &mut kind);
            if kind == SFTP_INIT {
                let b = sftp_packet_begin(SFTP_VERSION);
                sftp_put_u32(b, 3);
                if s.posix_rename {
                    sftp_put_str(b, c"posix-rename@openssh.com".as_ptr());
                    sftp_put_str(b, c"1".as_ptr());
                }
                write_bytes(s.out_fd, sftp_packet_finish(b));
            } else {
                let mut id: u32 = 0;
                sftp_get_u32(r.ptr(), &mut id);
                write_bytes(s.out_fd, serve_one(&s, kind, id, &mut r, &mut handles));
            }
        }
    }
    // SAFETY: the server's own descriptors
    unsafe {
        libc::close(s.fd);
        if s.out_fd != s.fd {
            libc::close(s.out_fd);
        }
    }
    drop(handles);
}
