//! sftp_proto and sftp_client: the client talks to a small SFTP v3 server,
//! in a thread at the other end of a socket pair, working on the files of a
//! temporary folder (POSIX calls, as OpenSSH's sftp-server).

use crate::support::sftp_test_server::{server_main, zero_attrs, Reader, Server, SFTP_ATTR_PERMISSIONS, SFTP_ATTR_SIZE, SFTP_FAILURE,
                                       SFTP_NO_SUCH_FILE, SFTP_STAT};
use crate::support::{cstr, owned, Suite};
use gio::ffi as gi;
use glib::ffi as gl;
use glib::gobject_ffi as go;
use lookin::core::sftp_client::*;
use lookin::core::sftp_proto::{
    sftp_attrs_is_dir, sftp_attrs_is_reg, sftp_get_attrs, sftp_get_str, sftp_get_u32, sftp_get_u64, sftp_get_u8, sftp_packet_begin,
    sftp_packet_finish, sftp_put_attrs, sftp_put_str, sftp_put_u32, sftp_put_u64, sftp_status_error, SftpAttrs,
};
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "sftp",
    display: false,
    cases: &[
        ("proto", proto),
        ("files", files),
        ("files_posix_rename", files_posix_rename),
        ("short_reads", short_reads),
        ("connection_lost", connection_lost),
        ("cancel", cancel),
    ],
    ..Suite::BASE
};

// GIOErrorEnum (gio/gioenums.h)
use gtk4::gio::ffi::G_IO_ERROR_FAILED;
use gtk4::gio::ffi::G_IO_ERROR_NOT_FOUND;
use gtk4::gio::ffi::G_IO_ERROR_CLOSED;
use gtk4::gio::ffi::G_IO_ERROR_CANCELLED;
use gtk4::gio::ffi::G_IO_ERROR_CONNECTION_CLOSED;

/// SftpEntry of src/core/sftp_client.h (its Rust fields are crate-private)
#[repr(C)]
struct Entry {
    name: *mut c_char,
    attrs: SftpAttrs,
}

// --- The client side ---

struct Pair {
    thread: Option<std::thread::JoinHandle<()>>,
    conn: *mut gi::GSocketConnection,
    client: *mut SftpClient,
}

fn pair_new(short_reads: bool, posix_rename: bool, die_after: i32) -> Pair {
    let mut fds = [0 as c_int; 2];
    // SAFETY: fds holds two descriptors
    assert_eq!(unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, fds.as_mut_ptr()) }, 0);
    let server = Server { fd: fds[1], out_fd: fds[1], short_reads, posix_rename, die_after };
    let thread = std::thread::Builder::new().name("sftp-server".into()).spawn(move || server_main(server)).unwrap();
    // SAFETY: fds[0] is ours; the socket and connection are owned here
    unsafe {
        let sock = gi::g_socket_new_from_fd(fds[0], null_mut());
        assert!(!sock.is_null());
        let conn = gi::g_socket_connection_factory_create_connection(sock);
        go::g_object_unref(sock.cast());
        let client = sftp_client_new(gi::g_io_stream_get_input_stream(conn.cast()).cast(),
                                     gi::g_io_stream_get_output_stream(conn.cast()).cast());
        Pair { thread: Some(thread), conn, client }
    }
}

fn pair_free(mut p: Pair) {
    // SAFETY: the pair's own client and connection
    unsafe {
        sftp_client_free(p.client);
        for _ in 0..20 {
            gl::g_main_context_iteration(null_mut(), 0);
        }
        gi::g_io_stream_close(p.conn.cast(), null_mut(), null_mut());
        go::g_object_unref(p.conn.cast());
    }
    p.thread.take().unwrap().join().unwrap();
}

thread_local! {
    static RESULT: Cell<*mut c_void> = const { Cell::new(null_mut()) };
}

unsafe extern "C" fn on_done(_src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    assert!(data.is_null());
    // SAFETY: a GAsyncResult, kept
    RESULT.set(unsafe { go::g_object_ref(res.cast()) }.cast());
}

fn done() -> Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void)> {
    Some(on_done)
}

fn wait_for() -> *mut c_void {
    while RESULT.get().is_null() {
        // SAFETY: the default context, main thread
        unsafe { gl::g_main_context_iteration(null_mut(), 1) };
    }
    RESULT.replace(null_mut())
}

unsafe fn unref(r: *mut c_void) {
    unsafe { go::g_object_unref(r.cast()) };
}

unsafe fn finish_plain(err: &mut *mut gl::GError) -> bool {
    unsafe {
        let r = wait_for();
        let ok = sftp_client_finish(r, (err as *mut *mut gl::GError).cast()) != 0;
        unref(r);
        ok
    }
}

fn p(path: &Path) -> std::ffi::CString {
    cstr(path.to_str().unwrap())
}

unsafe fn do_mkdir(c: *mut SftpClient, path: &Path, err: &mut *mut gl::GError) -> bool {
    unsafe {
        sftp_client_mkdir_async(c, p(path).as_ptr(), 0o755, null_mut(), done(), null_mut());
        finish_plain(err)
    }
}

unsafe fn do_write(c: *mut SftpClient, path: &Path, data: *mut gl::GBytes, mode: u32, err: &mut *mut gl::GError) -> bool {
    unsafe {
        sftp_client_write_async(c, p(path).as_ptr(), data.cast(), mode, null_mut(), done(), null_mut());
        finish_plain(err)
    }
}

unsafe fn do_rename(c: *mut SftpClient, from: &Path, to: &Path, replace: bool, err: &mut *mut gl::GError) -> bool {
    unsafe {
        sftp_client_rename_async(c, p(from).as_ptr(), p(to).as_ptr(), replace as c_int, null_mut(), done(), null_mut());
        finish_plain(err)
    }
}

unsafe fn do_read(c: *mut SftpClient, path: &Path, max: u64, size: *mut u64, err: &mut *mut gl::GError) -> *mut gl::GBytes {
    unsafe {
        sftp_client_read_async(c, p(path).as_ptr(), max, null_mut(), done(), null_mut());
        let r = wait_for();
        let b = sftp_client_read_finish(r, size, (err as *mut *mut gl::GError).cast());
        unref(r);
        b.cast()
    }
}

unsafe fn do_read_range(c: *mut SftpClient, path: &Path, off: u64, max: u64, size: *mut u64, err: &mut *mut gl::GError) -> *mut gl::GBytes {
    unsafe {
        sftp_client_read_range_async(c, p(path).as_ptr(), off, max, null_mut(), done(), null_mut());
        let r = wait_for();
        let b = sftp_client_read_finish(r, size, (err as *mut *mut gl::GError).cast());
        unref(r);
        b.cast()
    }
}

unsafe fn bytes<'a>(b: *mut gl::GBytes) -> &'a [u8] {
    unsafe {
        let mut n: usize = 0;
        let d = gl::g_bytes_get_data(b, &mut n);
        if n == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(d as *const u8, n)
        }
    }
}

/// A range of path as read back matches contents
unsafe fn check_range(c: *mut SftpClient, path: &Path, contents: *mut gl::GBytes, off: u64, max: u64) {
    unsafe {
        let mut err: *mut gl::GError = null_mut();
        let mut size: u64 = 0;
        let part = do_read_range(c, path, off, max, &mut size, &mut err);
        assert_no_error(err);
        let d = bytes(contents);
        let total = d.len() as u64;
        let want = if off >= total { 0 } else { (total - off).min(max) as usize };
        assert_eq!(size, total);
        let from = off.min(total) as usize;
        assert_eq!(bytes(part), &d[from..from + want]);
        gl::g_bytes_unref(part);
    }
}

unsafe fn do_stat(c: *mut SftpClient, path: &Path, follow: bool, a: &mut SftpAttrs, err: &mut *mut gl::GError) -> bool {
    unsafe {
        sftp_client_stat_async(c, p(path).as_ptr(), follow as c_int, null_mut(), done(), null_mut());
        let r = wait_for();
        let ok = sftp_client_stat_finish(r, a, (err as *mut *mut gl::GError).cast()) != 0;
        unref(r);
        ok
    }
}

unsafe fn do_list(c: *mut SftpClient, path: &Path, err: &mut *mut gl::GError) -> *mut gl::GPtrArray {
    unsafe {
        sftp_client_list_async(c, p(path).as_ptr(), null_mut(), done(), null_mut());
        let r = wait_for();
        let list = sftp_client_list_finish(r, (err as *mut *mut gl::GError).cast());
        unref(r);
        list.cast()
    }
}

fn pattern(n: usize) -> *mut gl::GBytes {
    let d: Vec<u8> = (0..n).map(|i| ((i * 7 + i / 251) & 0xff) as u8).collect();
    // SAFETY: d holds n bytes, copied
    unsafe { gl::g_bytes_new(d.as_ptr().cast(), n) }
}

fn tmp_dir() -> PathBuf {
    crate::support::tmp_dir("sftp-XXXXXX")
}

fn rm_rf(path: &Path) {
    let _ = std::process::Command::new("rm").arg("-rf").arg(path).status();
}

fn assert_no_error(err: *mut gl::GError) {
    if !err.is_null() {
        // SAFETY: a GError
        panic!("unexpected error: {:?}", unsafe { CStr::from_ptr((*err).message) });
    }
}

fn io_error_quark() -> u32 {
    // SAFETY: a plain getter
    unsafe { gio::ffi::g_io_error_quark() }
}

/// err is G_IO_ERROR code (g_assert_error)
fn assert_error(err: *mut gl::GError, code: c_int) {
    assert!(!err.is_null(), "an error expected");
    // SAFETY: a GError
    unsafe {
        assert_eq!((*err).domain, io_error_quark());
        assert_eq!((*err).code, code, "{:?}", CStr::from_ptr((*err).message));
    }
}

fn clear_error(err: &mut *mut gl::GError) {
    if !err.is_null() {
        // SAFETY: an owned GError
        unsafe { gl::g_error_free(*err) };
        *err = null_mut();
    }
}

// --- Tests ---

fn proto() {
    // SAFETY: packets and readers of the case
    unsafe {
        let b = sftp_packet_begin(SFTP_STAT);
        sftp_put_u32(b, 7);
        sftp_put_str(b, c"/a b".as_ptr());
        sftp_put_u64(b, 0x0102030405060708);
        let a = SftpAttrs { flags: SFTP_ATTR_SIZE | SFTP_ATTR_PERMISSIONS, size: 42, permissions: 0o100644, ..zero_attrs() };
        sftp_put_attrs(b, &a);
        let pkt = sftp_packet_finish(b) as *mut gl::GBytes;
        let d = bytes(pkt);
        let n = d.len();
        assert_eq!(u32::from_be_bytes([d[0], d[1], d[2], d[3]]) as usize, n - 4);

        let mut r = Reader::new(d[4..].as_ptr(), n - 4);
        let mut kind: u8 = 0;
        let mut id: u32 = 0;
        let mut big: u64 = 0;
        assert!(sftp_get_u8(r.ptr(), &mut kind) != 0);
        assert_eq!(kind, SFTP_STAT);
        assert!(sftp_get_u32(r.ptr(), &mut id) != 0);
        assert_eq!(id, 7);
        assert_eq!(owned(sftp_get_str(r.ptr())).as_deref(), Some("/a b"));
        assert!(sftp_get_u64(r.ptr(), &mut big) != 0);
        assert_eq!(big, 0x0102030405060708);
        let mut back = zero_attrs();
        assert!(sftp_get_attrs(r.ptr(), &mut back) != 0);
        assert_eq!(back.size, 42);
        assert!(sftp_attrs_is_reg(&back) != 0);
        assert_eq!(sftp_attrs_is_dir(&back), 0);
        assert_eq!(r.left, 0);
        assert_eq!(sftp_get_u8(r.ptr(), &mut kind), 0); // past the end
        assert_eq!(r.ok, 0);
        gl::g_bytes_unref(pkt);

        // A string longer than the packet
        let bad: [u8; 5] = [0, 0, 0, 9, b'a'];
        let mut r = Reader::new(bad.as_ptr(), bad.len());
        assert!(sftp_get_str(r.ptr()).is_null());

        let e = sftp_status_error(SFTP_NO_SUCH_FILE, c"No such file".as_ptr()) as *mut gl::GError;
        assert_error(e, G_IO_ERROR_NOT_FOUND);
        gl::g_error_free(e);
        let e = sftp_status_error(SFTP_FAILURE, c"disk on fire".as_ptr()) as *mut gl::GError;
        assert_error(e, G_IO_ERROR_FAILED);
        assert_eq!(CStr::from_ptr((*e).message).to_str(), Ok("disk on fire"));
        gl::g_error_free(e);
    }
}

fn files() {
    run_files(false);
}

fn files_posix_rename() {
    run_files(true);
}

fn run_files(posix_rename: bool) {
    let root = tmp_dir();
    let pair = pair_new(false, posix_rename, 0);
    let c = pair.client;
    let mut err: *mut gl::GError = null_mut();
    // SAFETY: the client of the pair, the bytes and lists of the case
    unsafe {
        // Realpath
        sftp_client_realpath_async(c, p(&root).as_ptr(), null_mut(), done(), null_mut());
        let r = wait_for();
        let real = owned(sftp_client_realpath_finish(r, (&mut err as *mut *mut gl::GError).cast()));
        unref(r);
        assert_no_error(err);
        assert!(Path::new(real.as_deref().unwrap()).is_absolute());
        assert_eq!(sftp_client_has_extension(c, c"posix-rename@openssh.com".as_ptr()) != 0, posix_rename);

        // A folder, files in it
        let dir = root.join("sub");
        assert!(do_mkdir(c, &dir, &mut err));
        assert!(!do_mkdir(c, &dir, &mut err)); // already there
        clear_error(&mut err);
        let big = dir.join("big.bin");
        let contents = pattern(1200 * 1000 + 17); // more than a window of chunks
        assert!(do_write(c, &big, contents, 0o644, &mut err));
        assert_no_error(err);
        assert_eq!(std::fs::read(&big).unwrap(), bytes(contents));

        let mut size: u64 = 0;
        let back = do_read(c, &big, u64::MAX, &mut size, &mut err);
        assert_no_error(err);
        assert_eq!(bytes(back), bytes(contents));
        assert_eq!(size, bytes(contents).len() as u64);
        gl::g_bytes_unref(back);
        let back = do_read(c, &big, 1000, &mut size, &mut err); // the start only
        assert_eq!(bytes(back).len(), 1000);
        assert_eq!(size, bytes(contents).len() as u64);
        assert_eq!(bytes(back), &bytes(contents)[..1000]);
        gl::g_bytes_unref(back);

        check_range(c, &big, contents, 0, 10);
        check_range(c, &big, contents, 777777, 300000); // across chunks
        check_range(c, &big, contents, 1200000, u64::MAX); // the tail
        check_range(c, &big, contents, 5000000, 100); // past the end: nothing

        let empty = dir.join("empty");
        let none = gl::g_bytes_new(null(), 0);
        assert!(do_write(c, &empty, none, 0o600, &mut err));
        let back = do_read(c, &empty, u64::MAX, &mut size, &mut err);
        assert_no_error(err);
        assert_eq!(bytes(back).len(), 0);
        gl::g_bytes_unref(back);
        gl::g_bytes_unref(none);

        // Stat, list
        let mut a = zero_attrs();
        assert!(do_stat(c, &dir, true, &mut a, &mut err));
        assert!(sftp_attrs_is_dir(&a) != 0);
        assert!(do_stat(c, &big, false, &mut a, &mut err));
        assert_eq!(a.size, bytes(contents).len() as u64);
        assert!(!do_stat(c, Path::new("/no/such/file"), true, &mut a, &mut err));
        assert_error(err, G_IO_ERROR_NOT_FOUND);
        clear_error(&mut err);

        for i in 0..7 {
            // several READDIR replies
            std::fs::write(dir.join(format!("f{i}")), "x").unwrap();
        }
        let list = do_list(c, &dir, &mut err);
        assert_no_error(err);
        assert_eq!((*list).len, 9); // big.bin, empty, f0..f6; no "." nor ".."
        let mut saw_big = false;
        for i in 0..(*list).len as usize {
            let e = &*(*(*list).pdata.add(i) as *const Entry);
            let name = CStr::from_ptr(e.name).to_str().unwrap();
            assert!(name != "." && name != "..");
            if name == "big.bin" {
                saw_big = true;
                assert!(sftp_attrs_is_reg(&e.attrs) != 0);
                assert_eq!(e.attrs.size, bytes(contents).len() as u64);
            }
        }
        assert!(saw_big);
        gl::g_ptr_array_unref(list);
        assert!(do_list(c, Path::new("/no/such/folder"), &mut err).is_null());
        assert_error(err, G_IO_ERROR_NOT_FOUND);
        clear_error(&mut err);

        // Rewrite: the mode stays, no temporary file is left
        std::fs::set_permissions(&big, std::fs::Permissions::from_mode(0o640)).unwrap();
        let small = gl::g_bytes_new_static(c"hello\n".as_ptr().cast(), 6);
        assert!(do_write(c, &big, small, 0o644, &mut err));
        assert_no_error(err);
        let st = std::fs::metadata(&big).unwrap();
        assert_eq!(st.mode() & 0o777, 0o640);
        assert_eq!(st.size(), 6);
        let list = do_list(c, &dir, &mut err);
        assert_eq!((*list).len, 9);
        gl::g_ptr_array_unref(list);

        // Through a link: the link stays a link
        let link = dir.join("link");
        std::os::unix::fs::symlink(&big, &link).unwrap();
        let via = gl::g_bytes_new_static(c"via link\n".as_ptr().cast(), 9);
        assert!(do_write(c, &link, via, 0o644, &mut err));
        assert_no_error(err);
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&big).unwrap(), "via link\n");
        gl::g_bytes_unref(via);

        // Rename: not over a file unless asked
        let moved = dir.join("moved");
        assert!(do_rename(c, &empty, &moved, false, &mut err));
        assert!(!empty.exists());
        let f0 = dir.join("f0");
        assert!(!do_rename(c, &moved, &f0, false, &mut err));
        clear_error(&mut err);
        assert!(do_rename(c, &moved, &f0, true, &mut err));
        assert_no_error(err);
        assert_eq!(std::fs::metadata(&f0).unwrap().size(), 0);

        // Remove
        sftp_client_remove_async(c, p(&f0).as_ptr(), null_mut(), done(), null_mut());
        assert!(finish_plain(&mut err));
        assert!(!f0.exists());
        sftp_client_rmdir_async(c, p(&dir).as_ptr(), null_mut(), done(), null_mut());
        assert!(!finish_plain(&mut err)); // not empty
        clear_error(&mut err);

        gl::g_bytes_unref(small);
        gl::g_bytes_unref(contents);
    }
    pair_free(pair);
    rm_rf(&root);
}

/// A server that sends less than asked: the client asks for the rest
fn short_reads() {
    let root = tmp_dir();
    let pair = pair_new(true, true, 0);
    let mut err: *mut gl::GError = null_mut();
    let path = root.join("f");
    // SAFETY: the client of the pair, the bytes of the case
    unsafe {
        let contents = pattern(100 * 1000 + 3);
        let d = bytes(contents);
        std::fs::write(&path, d).unwrap();
        let back = do_read(pair.client, &path, u64::MAX, null_mut(), &mut err);
        assert_no_error(err);
        assert_eq!(bytes(back), d);
        gl::g_bytes_unref(back);
        check_range(pair.client, &path, contents, 12345, 40000);
        check_range(pair.client, &path, contents, 99000, 1 << 20); // past the end: what is there
        let back = do_read(pair.client, &path, 70 * 1000 + 1, null_mut(), &mut err);
        assert_eq!(bytes(back).len(), 70 * 1000 + 1);
        assert_eq!(bytes(back), &d[..70 * 1000 + 1]);
        gl::g_bytes_unref(back);
        gl::g_bytes_unref(contents);
    }
    pair_free(pair);
    rm_rf(&root);
}

/// The server hangs up: what was asked fails, and what comes after
fn connection_lost() {
    let root = tmp_dir();
    let pair = pair_new(false, false, 2); // INIT, one request, then gone
    let mut err: *mut gl::GError = null_mut();
    let mut a = zero_attrs();
    // SAFETY: the clients of the pairs
    unsafe {
        let c = pair.client;
        assert!(do_stat(c, &root, true, &mut a, &mut err));
        assert!(sftp_client_is_open(c) != 0);
        assert!(!do_stat(c, &root, true, &mut a, &mut err));
        assert_error(err, G_IO_ERROR_CONNECTION_CLOSED);
        clear_error(&mut err);
        assert_eq!(sftp_client_is_open(c), 0);
        assert!(!sftp_client_error(c).is_null());
        assert!(do_list(c, &root, &mut err).is_null()); // after: at once
        assert_error(err, G_IO_ERROR_CONNECTION_CLOSED);
        clear_error(&mut err);
    }
    pair_free(pair);

    // Freed with a request running: it fails with G_IO_ERROR_CLOSED
    let mut pair = pair_new(false, false, 0);
    // SAFETY: as above
    unsafe {
        sftp_client_stat_async(pair.client, p(&root).as_ptr(), 1, null_mut(), done(), null_mut());
        sftp_client_free(pair.client);
        pair.client = null_mut();
        let r = wait_for();
        assert_eq!(sftp_client_stat_finish(r, &mut a, (&mut err as *mut *mut gl::GError).cast()), 0);
        assert_error(err, G_IO_ERROR_CLOSED);
        clear_error(&mut err);
        unref(r);
    }
    pair_free(pair);
    rm_rf(&root);
}

/// A cancelled read still closes its file and reports the cancel
fn cancel() {
    let root = tmp_dir();
    let pair = pair_new(false, false, 0);
    let path = root.join("f");
    // SAFETY: the client of the pair, the objects of the case
    unsafe {
        let contents = pattern(2 * 1000 * 1000);
        std::fs::write(&path, bytes(contents)).unwrap();
        let cancel = gi::g_cancellable_new();
        sftp_client_read_async(pair.client, p(&path).as_ptr(), u64::MAX, cancel.cast(), done(), null_mut());
        gi::g_cancellable_cancel(cancel);
        let r = wait_for();
        let mut err: *mut gl::GError = null_mut();
        assert!(sftp_client_read_finish(r, null_mut(), (&mut err as *mut *mut gl::GError).cast()).is_null());
        assert_error(err, G_IO_ERROR_CANCELLED);
        clear_error(&mut err);
        unref(r);
        assert!(sftp_client_is_open(pair.client) != 0); // the connection goes on
        let back = do_read(pair.client, &path, 10, null_mut(), &mut err);
        assert_eq!(bytes(back).len(), 10);
        gl::g_bytes_unref(back);
        go::g_object_unref(cancel.cast());
        gl::g_bytes_unref(contents);
    }
    pair_free(pair);
    rm_rf(&root);
}
