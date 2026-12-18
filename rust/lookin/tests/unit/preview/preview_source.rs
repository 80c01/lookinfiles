//! preview_source: local files, and remote ones through a mount whose
//! "ssh" run is this test program again (through a small script that adds
//! the suite's -p), serving SFTP over a temporary folder
//! (support/sftp_test_server.rs, as the vfs suite).

use crate::support::sftp_test_server::{server_main, Server};
use crate::support::{cstr, owned, setenv, skip, tmp_dir, Suite};
use gio::ffi as gio_ffi;
use glib::ffi::{g_clear_error, g_main_context_acquire, g_main_context_release, GError};
use lookin::core::ssh_session::{ssh_session_control_path, ssh_session_set_program, SshTarget};
use lookin::core::vfs::{vfs_mount, vfs_shutdown, vfs_unmount};
use lookin::preview::preview_cache::FileStamp;
use lookin::preview::preview_source::*;
use std::ffi::{c_void, CString};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

pub const SUITE: Suite = Suite {
    name: "preview_source",
    init: Some(init),
    fini: Some(fini),
    cases: &[("local", local), ("remote", remote)],
    ..Suite::BASE
};

/// PREVIEW_BYTES (core/app_types.h)
const PREVIEW_BYTES: usize = 64 * 1024;

static ROOT: OnceLock<PathBuf> = OnceLock::new();
static RUNTIME: OnceLock<PathBuf> = OnceLock::new();

fn root() -> &'static Path {
    ROOT.get().unwrap()
}

fn runtime() -> &'static Path {
    RUNTIME.get().unwrap()
}

fn target() -> SshTarget {
    SshTarget { host: c"preview-source-host".as_ptr(), user: null(), port: 0, identity_file: null() }
}

/// Called as ssh: "... -s <destination> sftp"
fn is_ssh_call(args: &[String]) -> bool {
    let n = args.len();
    n >= 3 && args[n - 1] == "sftp" && args[n - 3] == "-s"
}

fn init() {
    let args: Vec<String> = std::env::args().collect();
    if is_ssh_call(&args) {
        server_main(Server { fd: 0, out_fd: 1, ..Server::default() });
        std::process::exit(0);
    }
    let runtime = tmp_dir("preview-source-run-XXXXXX");
    setenv("XDG_RUNTIME_DIR", runtime.to_str().unwrap()); // the sockets' folder
    setenv("XDG_CACHE_HOME", runtime.to_str().unwrap()); // the copies'
    // This program again, for this suite (its init then serves)
    let program = runtime.join("ssh-as-test");
    let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
    std::fs::write(&program, format!("#!/bin/sh\nexec '{}' -p /preview_source \"$@\"\n", exe.display())).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let p = cstr(program.to_str().unwrap());
    // SAFETY: a C string, copied
    unsafe { ssh_session_set_program(p.as_ptr()) };
    ROOT.set(tmp_dir("preview-source-XXXXXX")).unwrap();
    RUNTIME.set(runtime).unwrap();
}

fn fini() {
    // SAFETY: no session in use any more
    unsafe { vfs_shutdown() };
    let _ = std::process::Command::new("rm").arg("-rf").arg(root()).arg(runtime()).status();
}

/// The master connection taken as open: its socket path exists
fn fake_master() -> Option<String> {
    let t = target();
    // SAFETY: a valid target; the path is g_malloc'd
    let sock = unsafe { owned(ssh_session_control_path(&t)) };
    if let Some(s) = &sock {
        std::fs::write(s, "").unwrap();
    }
    sock
}

fn make_file(name: &str, len: usize, mtime: i64) -> PathBuf {
    let path = root().join(name);
    let body: Vec<u8> = (0..len).map(|i| b'a' + (i % 26) as u8).collect();
    std::fs::write(&path, body).unwrap();
    let p = cstr(path.to_str().unwrap());
    let t = libc::utimbuf { actime: mtime as libc::time_t, modtime: mtime as libc::time_t };
    // SAFETY: a C string and a utimbuf
    assert_eq!(unsafe { libc::utime(p.as_ptr(), &t) }, 0);
    path
}

fn read(src: *mut PreviewSource, buf: &mut [u8], n: usize) -> usize {
    // SAFETY: an open source; buf holds n bytes at least
    unsafe { preview_source_read(src, buf.as_mut_ptr().cast(), n) }
}

/// All the bytes of src, read n at a time
fn read_all(src: *mut PreviewSource, n: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = vec![0u8; n + 1];
    loop {
        let got = read(src, &mut buf, n);
        if got == 0 {
            break;
        }
        out.extend_from_slice(&buf[..got]);
    }
    assert_eq!(read(src, &mut buf, n), 0); // still the end
    out
}

fn c(path: &str) -> CString {
    cstr(path)
}

fn stamp(path: &str, st: &mut FileStamp) -> bool {
    let p = c(path);
    // SAFETY: a C string and a stamp
    unsafe { preview_source_stamp(p.as_ptr(), st) != 0 }
}

fn open(path: &str, head: bool) -> *mut PreviewSource {
    let p = c(path);
    // SAFETY: a C string
    unsafe { preview_source_open(p.as_ptr(), head as i32, null_mut()) }
}

fn close(src: *mut PreviewSource) {
    // SAFETY: NULL or an open source
    unsafe { preview_source_close(src) };
}

fn image_file(path: &str) -> Option<String> {
    let p = c(path);
    // SAFETY: a C string; the copy handed over
    unsafe { owned(preview_source_image_file(p.as_ptr())) }
}

fn local_copy(path: &str, player: bool, error: *mut *mut GError) -> Option<String> {
    let p = c(path);
    // SAFETY: a C string; NULL or an error location; the copy handed over
    unsafe { owned(preview_source_local(p.as_ptr(), player as i32, null_mut(), error as *mut *mut c_void)) }
}

/// The error's domain is G_IO_ERROR and its code code
fn assert_io_error(e: *mut GError, code: i32) {
    assert!(!e.is_null());
    // SAFETY: a live error
    unsafe {
        assert_eq!((*e).domain, gio_ffi::g_io_error_quark());
        assert_eq!((*e).code, code);
    }
}

fn local() {
    let path = make_file("local.txt", 100000, 1700000000);
    let ps = path.to_str().unwrap();
    let mut st = FileStamp::default();
    assert!(stamp(ps, &mut st));
    assert_eq!(st.size, 100000);
    assert_eq!(st.mtime_ns, 1700000000i64 * 1000000000);
    assert_ne!(st.inode, 0);
    // A local file is read to its end, head or not
    for head in [false, true] {
        let src = open(ps, head);
        assert!(!src.is_null());
        let all = read_all(src, 7000);
        assert_eq!(all.len(), 100000);
        assert_eq!(all[99999], b'a' + (99999 % 26) as u8);
        close(src);
    }
    // Not a file to copy or to open as a picture
    assert_eq!(local_copy(ps, false, null_mut()), None);
    assert_eq!(image_file(ps).as_deref(), Some(ps));
    assert_eq!(image_file(root().to_str().unwrap()), None); // a folder
    let missing = root().join("missing");
    let ms = missing.to_str().unwrap();
    assert!(!stamp(ms, &mut st));
    assert!(open(ms, true).is_null());
    assert_eq!(image_file(ms), None);
    // NULL
    // SAFETY: NULL is allowed for each
    unsafe {
        assert!(preview_source_open(null(), 1, null_mut()).is_null());
        assert!(preview_source_image_file(null()).is_null());
        assert!(preview_source_local(null(), 1, null_mut(), null_mut()).is_null());
        preview_source_close(null_mut());
    }
}

fn truncate(path: &Path, len: i64) {
    let p = c(path.to_str().unwrap());
    // SAFETY: a C string
    assert_eq!(unsafe { libc::truncate(p.as_ptr(), len) }, 0);
}

fn remote() {
    let Some(sock) = fake_master() else {
        skip("no multiplexing here");
        return;
    };
    let t = target();
    let (mnt, rootc) = (c("/virtual/ps"), c(root().to_str().unwrap()));
    let _path = make_file("remote.bin", 100000, 1700000005);
    // SAFETY: valid strings and target (copied by vfs_mount)
    unsafe { vfs_mount(mnt.as_ptr(), &t, rootc.as_ptr()) };
    let rpath = "/virtual/ps/remote.bin";

    let mut st = FileStamp { size: 7, mtime_ns: 7, inode: 7 };
    assert!(stamp(rpath, &mut st));
    assert_eq!(st.size, 100000);
    assert_eq!(st.mtime_ns, 1700000005i64 * 1000000000);
    assert_eq!(st.inode, 0);

    // head: its first PREVIEW_BYTES only; else all of it
    let src = open(rpath, true);
    assert!(!src.is_null());
    let part = read_all(src, 3000);
    assert_eq!(part.len(), PREVIEW_BYTES);
    close(src);
    let src = open(rpath, false);
    // Read at once: a read gets all it asks for while there is enough
    let mut first = vec![0u8; 70000];
    assert_eq!(read(src, &mut first, 70000), 70000);
    assert_eq!(first[69999], b'a' + (69999 % 26) as u8);
    let all = read_all(src, 65537);
    assert_eq!(all.len(), 30000);
    assert_eq!(all[0], b'a' + (70000 % 26) as u8);
    // A read of 0 bytes reads nothing
    // SAFETY: an open source, 0 bytes asked
    assert_eq!(unsafe { preview_source_read(src, null_mut(), 0) }, 0);
    close(src);

    // A copy in the cache, with the same bytes
    let mut error: *mut GError = null_mut();
    let copy = local_copy(rpath, false, &mut error);
    assert!(error.is_null());
    let copy = copy.expect("a copy");
    assert!(copy.starts_with(runtime().to_str().unwrap()));
    assert_eq!(std::fs::read(&copy).unwrap().len(), 100000);

    // A picture: none on the thread owning the main context (no wait for
    // the network there), a copy elsewhere
    // SAFETY: the default context, released below
    unsafe { assert!(g_main_context_acquire(null_mut()) != 0) };
    assert_eq!(image_file(rpath), None);
    // SAFETY: acquired above
    unsafe { g_main_context_release(null_mut()) };
    let copy = image_file(rpath).expect("a copy");
    assert!(copy.starts_with(runtime().to_str().unwrap()));

    // A folder, a missing file: no copy, an error saying why
    assert_eq!(local_copy("/virtual/ps", true, &mut error), None);
    assert_io_error(error, gio_ffi::G_IO_ERROR_IS_DIRECTORY);
    // SAFETY: an error location
    unsafe { g_clear_error(&mut error) };
    assert_eq!(local_copy("/virtual/ps/missing", false, &mut error), None);
    assert!(!error.is_null());
    // SAFETY: an error location
    unsafe { g_clear_error(&mut error) };
    assert!(!stamp("/virtual/ps/missing", &mut st));
    assert!(open("/virtual/ps/missing", false).is_null());

    // The copy limits: 16 MB for a picture, 64 MB, 512 MB for a player
    let big = root().join("big.bin");
    let f = std::fs::File::create(&big).unwrap();
    f.set_len((64 << 20) + 1).unwrap();
    drop(f);
    assert_eq!(image_file("/virtual/ps/big.bin"), None);
    assert_eq!(local_copy("/virtual/ps/big.bin", false, &mut error), None);
    assert_io_error(error, gio_ffi::G_IO_ERROR_NO_SPACE);
    // SAFETY: an error location
    unsafe { g_clear_error(&mut error) };
    let copy = local_copy("/virtual/ps/big.bin", true, &mut error);
    assert!(error.is_null());
    assert!(copy.is_some());
    truncate(&big, (512 << 20) + 1);
    assert_eq!(local_copy("/virtual/ps/big.bin", true, &mut error), None);
    assert_io_error(error, gio_ffi::G_IO_ERROR_NO_SPACE);
    // SAFETY: an error location
    unsafe { g_clear_error(&mut error) };
    std::fs::remove_file(&big).unwrap();

    // No session: nothing, never the local file
    std::fs::remove_file(&sock).unwrap();
    // SAFETY: valid strings and target
    unsafe {
        vfs_unmount(mnt.as_ptr());
        vfs_mount(mnt.as_ptr(), &t, rootc.as_ptr());
    }
    assert!(!stamp(rpath, &mut st));
    assert!(open(rpath, true).is_null());
    // SAFETY: a C string
    unsafe { vfs_unmount(mnt.as_ptr()) };
}
