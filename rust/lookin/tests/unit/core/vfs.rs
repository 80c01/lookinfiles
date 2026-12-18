//! vfs: the "ssh" run is this test program again (through a small script
//! that adds the suite's -p), which then serves SFTP on its standard input
//! and output (support/sftp_test_server.rs) over the files of a temporary
//! folder; the master connection's socket is a plain file, so ssh_session
//! takes it as open.

use crate::support::sftp_test_server::{server_main, Server};
use crate::support::{cstr, owned, setenv, skip, Suite};
use gio::ffi as gi;
use glib::ffi as gl;
use lookin::core::ssh_session::{ssh_session_control_path, ssh_session_set_program, SshTarget};
use lookin::core::vfs::*;
use lookin::core::vfs_cache::{vfs_cache_copy, vfs_cache_dir, vfs_cache_trim};
use lookin::core::vfs_watch::{vfs_watch_forget, vfs_watch_free, vfs_watch_new, vfs_watch_poll, vfs_watch_stamp};
use lookin::explorer::dir_scan::{dir_scan_node_free, dir_scan_read, DirScanEntry};
use lookin::preview::preview_cache::FileStamp;
use lookin::preview::preview_source::{preview_source_close, preview_source_local, preview_source_open, preview_source_read,
                                      preview_source_stamp};
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "vfs",
    display: false,
    init: Some(init),
    fini: Some(fini),
    cases: &[
        ("remote_path", remote_path),
        ("list", list),
        ("threads", threads),
        ("dir_scan", dir_scan),
        ("preview_source", preview_source),
        ("write_ops", write_ops),
        ("cache", cache),
        ("watch", watch),
    ],
};

// GIOErrorEnum (gio/gioenums.h)
use gtk4::gio::ffi::G_IO_ERROR_NOT_FOUND;
use gtk4::gio::ffi::G_IO_ERROR_EXISTS;
use gtk4::gio::ffi::G_IO_ERROR_IS_DIRECTORY;
use gtk4::gio::ffi::G_IO_ERROR_NO_SPACE;
use gtk4::gio::ffi::G_IO_ERROR_PERMISSION_DENIED;
use gtk4::gio::ffi::G_IO_ERROR_NOT_SUPPORTED;
use gtk4::gio::ffi::G_IO_ERROR_NOT_CONNECTED;
// GFileTest (glib/gfileutils.h)
const G_FILE_TEST_IS_REGULAR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_REGULAR as c_int;
const G_FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;
const G_FILE_TEST_EXISTS: c_int = gtk4::glib::ffi::G_FILE_TEST_EXISTS as c_int;
// DirScanSort (src/explorer/dir_scan.h)
const DIR_SCAN_SORT_NAME: c_int = 0;

static ROOT: OnceLock<PathBuf> = OnceLock::new();
static RUNTIME: OnceLock<PathBuf> = OnceLock::new();

fn root() -> &'static Path {
    ROOT.get().unwrap()
}

/// Called as ssh: "... -s <destination> sftp"
fn is_ssh_call(args: &[String]) -> bool {
    let n = args.len();
    n >= 3 && args[n - 1] == "sftp" && args[n - 3] == "-s"
}

fn init() {
    let args: Vec<String> = std::env::args().collect();
    if is_ssh_call(&args) {
        // serve_stdio()
        server_main(Server { fd: 0, out_fd: 1, ..Server::default() });
        std::process::exit(0);
    }
    let runtime = crate::support::tmp_dir("vfs-run-XXXXXX");
    setenv("XDG_RUNTIME_DIR", runtime.to_str().unwrap()); // the sockets' folder
    setenv("XDG_CACHE_HOME", runtime.to_str().unwrap()); // the copies'
    // This program again, for this suite (its init then serves)
    let program = runtime.join("ssh-as-test");
    let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
    std::fs::write(&program, format!("#!/bin/sh\nexec '{}' -p /vfs \"$@\"\n", exe.display())).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let p = cstr(program.to_str().unwrap());
    // SAFETY: a C string, copied
    unsafe { ssh_session_set_program(p.as_ptr()) };
    ROOT.set(crate::support::tmp_dir("vfs-XXXXXX")).unwrap();
    RUNTIME.set(runtime).unwrap();
}

fn fini() {
    // SAFETY: no session in use any more
    unsafe { vfs_shutdown() };
    let _ = std::process::Command::new("rm").arg("-rf").arg(root()).arg(RUNTIME.get().unwrap()).status();
}

fn target() -> SshTarget {
    SshTarget { host: c"vfs-test-host".as_ptr(), user: null(), port: 0, identity_file: null() }
}

/// The master connection taken as open: its socket path exists
fn fake_master() -> Option<PathBuf> {
    let t = target();
    // SAFETY: a valid target; the path is g_malloc'd
    let sock = unsafe { owned(ssh_session_control_path(&t)) }?;
    std::fs::write(&sock, "").unwrap();
    Some(sock.into())
}

fn c(p: &Path) -> CString {
    cstr(p.to_str().unwrap())
}

fn s<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() {
        return None;
    }
    // SAFETY: a NUL-terminated string kept by its owner
    Some(unsafe { CStr::from_ptr(p) }.to_str().unwrap())
}

fn mount(local: &str, remote: &Path) {
    let (l, r, t) = (cstr(local), c(remote), target());
    // SAFETY: valid strings and target, copied
    unsafe { vfs_mount(l.as_ptr(), &t, r.as_ptr()) };
}

fn unmount(local: &str) {
    let l = cstr(local);
    // SAFETY: a valid string
    unsafe { vfs_unmount(l.as_ptr()) };
}

fn is_remote(path: &str) -> bool {
    let p = cstr(path);
    // SAFETY: a valid string
    unsafe { vfs_is_remote(p.as_ptr()) != 0 }
}

fn file_test(path: &str, test: c_int) -> bool {
    let p = cstr(path);
    // SAFETY: a valid string
    unsafe { vfs_file_test(p.as_ptr(), test) != 0 }
}

type Err = *mut c_void;

fn assert_no_error(err: Err) {
    if !err.is_null() {
        // SAFETY: a GError
        panic!("unexpected error: {:?}", unsafe { CStr::from_ptr((*(err as *mut gl::GError)).message) });
    }
}

/// err is G_IO_ERROR code (g_assert_error)
fn assert_error(err: Err, code: c_int) {
    assert!(!err.is_null(), "an error expected");
    let e = err as *mut gl::GError;
    // SAFETY: a GError
    unsafe {
        assert_eq!((*e).domain, gi::g_io_error_quark());
        assert_eq!((*e).code, code, "{:?}", CStr::from_ptr((*e).message));
    }
}

fn clear_error(err: &mut Err) {
    if !err.is_null() {
        // SAFETY: an owned GError
        unsafe { gl::g_error_free(err.cast()) };
        *err = null_mut();
    }
}

fn list_of(path: &str, err: &mut Err) -> *mut gl::GPtrArray {
    let p = cstr(path);
    // SAFETY: a valid string; the list is the caller's
    unsafe { vfs_list(p.as_ptr(), null_mut(), err).cast() }
}

unsafe fn entry<'a>(list: *mut gl::GPtrArray, i: usize) -> &'a VfsEntry {
    unsafe { &*(*(*list).pdata.add(i) as *const VfsEntry) }
}

unsafe fn bytes<'a>(b: *mut c_void) -> &'a [u8] {
    unsafe {
        let mut n: usize = 0;
        let d = gl::g_bytes_get_data(b.cast(), &mut n);
        if n == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(d as *const u8, n)
        }
    }
}

fn remote_path() {
    let cases: &[(Option<&str>, &str, &str)] = &[
        (Some("~"), "", "."),
        (Some("~"), "a/b", "a/b"),
        (Some("~/"), "a", "a"),
        (Some("~/proj"), "", "proj"),
        (Some("~/proj"), "x", "proj/x"),
        (Some("/srv/"), "a", "/srv/a"),
        (Some("/"), "", "/"),
        (Some("/"), "etc", "/etc"),
        (Some(""), "a", "a"),
        (None, "", "."),
    ];
    for &(r, rel, out) in cases {
        let rc = r.map(cstr);
        let relc = cstr(rel);
        // SAFETY: valid strings (root may be NULL)
        let got = unsafe { owned(vfs_remote_path(rc.as_ref().map_or(null(), |x| x.as_ptr()), relc.as_ptr())) };
        assert_eq!(got.as_deref(), Some(out), "{r:?} {rel:?}");
    }
}

fn list() {
    let Some(sock) = fake_master() else {
        skip("no multiplexing here");
        return;
    };
    let root = root();
    let sub = root.join("sub");
    std::fs::create_dir(&sub).unwrap();
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
    let file = root.join("file.txt");
    std::fs::write(&file, "12345").unwrap();
    std::os::unix::fs::symlink(&sub, root.join("to-sub")).unwrap();
    std::os::unix::fs::symlink("/no/such/target", root.join("dangling")).unwrap();

    let m = "/virtual/machine";
    mount(m, root);
    assert!(is_remote(m));
    assert!(is_remote("/virtual/machine/sub"));
    assert!(!is_remote("/virtual/machine2"));
    assert!(!is_remote("/virtual"));

    let mut err: Err = null_mut();
    // SAFETY: lists, entries and bytes of the case
    unsafe {
        let list = list_of("/virtual/machine/", &mut err);
        assert_no_error(err);
        assert!(!list.is_null());
        assert_eq!((*list).len, 4);
        let mut items: Vec<&VfsEntry> = (0..4).map(|i| entry(list, i)).collect();
        items.sort_by(|a, b| CStr::from_ptr(a.name).cmp(CStr::from_ptr(b.name)));
        let e = items[0];
        assert_eq!(s(e.name), Some("dangling"));
        assert!(e.is_link != 0);
        assert_eq!(e.is_dir, 0);
        let e = items[1];
        assert_eq!(s(e.name), Some("file.txt"));
        assert_eq!(e.is_dir, 0);
        assert_eq!(e.size, 5);
        assert!(e.mtime > 0);
        let e = items[2];
        assert_eq!(s(e.name), Some("sub"));
        assert!(e.is_dir != 0);
        let e = items[3];
        assert_eq!(s(e.name), Some("to-sub"));
        assert!(e.is_link != 0);
        assert!(e.is_dir != 0); // the target's
        drop(items);
        gl::g_ptr_array_unref(list);

        // What the listing said, at once
        let mut peek: VfsEntry = std::mem::zeroed();
        assert!(vfs_peek(c"/virtual/machine/file.txt".as_ptr(), &mut peek) != 0);
        assert!(peek.name.is_null());
        assert_eq!(peek.size, 5);
        assert_eq!(peek.is_dir, 0);
        assert_eq!(vfs_peek(c"/virtual/machine/sub/never-listed".as_ptr(), &mut peek), 0);

        let list = list_of("/virtual/machine/sub", &mut err);
        assert_no_error(err);
        assert_eq!((*list).len, 0);
        gl::g_ptr_array_unref(list);

        assert!(file_test("/virtual/machine/sub", G_FILE_TEST_IS_DIR));
        assert!(file_test("/virtual/machine/to-sub", G_FILE_TEST_IS_DIR)); // followed
        assert!(!file_test("/virtual/machine/file.txt", G_FILE_TEST_IS_DIR));
        assert!(file_test("/virtual/machine/file.txt", G_FILE_TEST_IS_REGULAR));
        assert!(file_test("/virtual/machine/file.txt", G_FILE_TEST_EXISTS));
        assert!(!file_test("/virtual/machine/nope", G_FILE_TEST_EXISTS));
        assert!(file_test(root.to_str().unwrap(), G_FILE_TEST_IS_DIR)); // a local path

        let mut info: VfsEntry = std::mem::zeroed();
        assert!(vfs_stat(c"/virtual/machine/to-sub".as_ptr(), &mut info, null_mut(), &mut err) != 0);
        assert!(info.is_dir != 0); // followed
        assert!(vfs_stat(c"/virtual/machine/file.txt".as_ptr(), &mut info, null_mut(), &mut err) != 0);
        assert_eq!(info.is_dir, 0);
        assert_eq!(info.size, 5);
        assert_eq!(vfs_stat(c"/virtual/machine/nope".as_ptr(), &mut info, null_mut(), &mut err), 0);
        assert_error(err, G_IO_ERROR_NOT_FOUND);
        assert_eq!(vfs_error_is_connection(err), 0);
        clear_error(&mut err);

        let mut size: u64 = 0;
        let b = vfs_read(c"/virtual/machine/file.txt".as_ptr(), u64::MAX, &mut size, null_mut(), &mut err);
        assert_no_error(err);
        assert_eq!(bytes(b), b"12345");
        assert_eq!(size, 5);
        gl::g_bytes_unref(b.cast());
        let b = vfs_read(c"/virtual/machine/file.txt".as_ptr(), 2, &mut size, null_mut(), &mut err);
        assert_eq!(bytes(b), b"12");
        assert_eq!(size, 5);
        gl::g_bytes_unref(b.cast());
        assert!(vfs_read(c"/virtual/machine/sub".as_ptr(), 10, null_mut(), null_mut(), &mut err).is_null()); // a folder
        assert!(!err.is_null());
        clear_error(&mut err);

        assert!(list_of("/virtual/machine/missing", &mut err).is_null());
        assert_error(err, G_IO_ERROR_NOT_FOUND);
        clear_error(&mut err);
        assert!(list_of("/elsewhere", &mut err).is_null());
        assert_error(err, G_IO_ERROR_NOT_SUPPORTED);
        clear_error(&mut err);
    }

    // Without the master connection: at once, no ssh run
    std::fs::remove_file(&sock).unwrap();
    unmount(m);
    mount(m, root); // a new mount: a new connection
    let start = Instant::now();
    assert!(list_of(m, &mut err).is_null());
    assert_error(err, G_IO_ERROR_NOT_CONNECTED);
    // SAFETY: a GError
    assert!(unsafe { vfs_error_is_connection(err) } != 0);
    clear_error(&mut err);
    assert!(start.elapsed() < Duration::from_secs(5));

    unmount(m);
    assert!(!is_remote(m));
}

/// From several threads at once, as the explorer's workers
fn list_in_thread() -> u32 {
    let mut ok = 0;
    for _ in 0..5 {
        // SAFETY: a valid string, no error asked
        let list: *mut gl::GPtrArray = unsafe { vfs_list(c"/virtual/m2".as_ptr(), null_mut(), null_mut()).cast() };
        if !list.is_null() {
            // SAFETY: a list of the call
            unsafe {
                if (*list).len == 3 {
                    ok += 1;
                }
                gl::g_ptr_array_unref(list);
            }
        }
    }
    ok
}

fn threads() {
    let Some(sock) = fake_master() else {
        skip("no multiplexing here");
        return;
    };
    let dir = root().join("m2");
    std::fs::create_dir(&dir).unwrap();
    for i in 0..3 {
        std::fs::write(dir.join(format!("f{i}")), "").unwrap();
    }
    mount("/virtual/m2", &dir);
    let threads: Vec<_> = (0..4).map(|_| std::thread::Builder::new().name("lister".into()).spawn(list_in_thread).unwrap()).collect();
    for t in threads {
        assert_eq!(t.join().unwrap(), 5);
    }
    unmount("/virtual/m2");
    let _ = std::fs::remove_file(&sock);
}

unsafe fn scan_entry<'a>(node: *mut lookin::explorer::dir_scan::DirScanNode, i: usize) -> &'a DirScanEntry {
    unsafe { &*((*(*node).entries).data as *const DirScanEntry).add(i) }
}

/// The explorer's listing: over SFTP while the master is open, else
/// unreadable, never the local folder the machine is seen at (here with
/// other files)
fn dir_scan() {
    let Some(sock) = fake_master() else {
        skip("no multiplexing here");
        return;
    };
    let remote = root().join("ds-remote");
    let mnt = root().join("ds-mount");
    std::fs::create_dir(&remote).unwrap();
    std::fs::create_dir(&mnt).unwrap();
    for name in ["b.txt", "a.txt", ".hidden"] {
        std::fs::write(remote.join(name), "x").unwrap();
    }
    std::fs::create_dir(remote.join("zdir")).unwrap();
    std::fs::write(mnt.join("on-the-mount"), "").unwrap();
    let m = mnt.to_str().unwrap();
    mount(m, &remote);

    let mc = c(&mnt);
    // SAFETY: the nodes of the case
    unsafe {
        let node = dir_scan_read(mc.as_ptr(), 0, DIR_SCAN_SORT_NAME, null_mut(), null_mut());
        assert_eq!((*node).unreadable, 0);
        assert_eq!((*(*node).entries).len, 3); // no .hidden
        assert_eq!(s(scan_entry(node, 0).name), Some("zdir")); // folders first
        assert!(scan_entry(node, 0).is_dir != 0);
        assert_eq!(s(scan_entry(node, 1).name), Some("a.txt"));
        assert_eq!(scan_entry(node, 1).size, 1);
        dir_scan_node_free(node);

        let missing = c(&mnt.join("missing"));
        let node = dir_scan_read(missing.as_ptr(), 0, DIR_SCAN_SORT_NAME, null_mut(), null_mut());
        assert!((*node).unreadable != 0);
        dir_scan_node_free(node);

        let _ = std::fs::remove_file(&sock); // no master (and a new connection): unreadable, never the local folder
        unmount(m);
        mount(m, &remote);
        let node = dir_scan_read(mc.as_ptr(), 0, DIR_SCAN_SORT_NAME, null_mut(), null_mut());
        assert!((*node).unreadable != 0);
        dir_scan_node_free(node);
    }
    unmount(m);
}

/// The preview's reads: over SFTP, nothing when no session can serve
fn preview_source() {
    let Some(sock) = fake_master() else {
        skip("no multiplexing here");
        return;
    };
    let remote = root().join("ps-remote");
    let mnt = root().join("ps-mount");
    std::fs::create_dir(&remote).unwrap();
    std::fs::create_dir(&mnt).unwrap();
    std::fs::write(remote.join("f.txt"), "remote text").unwrap();
    std::fs::write(mnt.join("f.txt"), "mount").unwrap();
    let m = mnt.to_str().unwrap();
    mount(m, &remote);

    let mf = c(&mnt.join("f.txt"));
    // SAFETY: the sources of the case, a buffer of 64 bytes
    unsafe {
        let mut st: FileStamp = std::mem::zeroed();
        assert!(preview_source_stamp(mf.as_ptr(), &mut st) != 0);
        assert_eq!(st.size, 11); // the remote file's
        let src = preview_source_open(mf.as_ptr(), 0, null_mut());
        assert!(!src.is_null());
        let mut buf = [0u8; 64];
        let mut n = preview_source_read(src, buf.as_mut_ptr().cast(), 6);
        n += preview_source_read(src, buf[n..].as_mut_ptr().cast(), buf.len() - n);
        assert_eq!(preview_source_read(src, buf.as_mut_ptr().cast(), buf.len()), 0);
        preview_source_close(src);
        assert_eq!(&buf[..n], b"remote text");
        let missing = c(&mnt.join("nope"));
        assert_eq!(preview_source_stamp(missing.as_ptr(), &mut st), 0);
        assert!(preview_source_open(missing.as_ptr(), 1, null_mut()).is_null());

        let _ = std::fs::remove_file(&sock); // no session: nothing, never the local file
        unmount(m);
        mount(m, &remote);
        assert_eq!(preview_source_stamp(mf.as_ptr(), &mut st), 0);
        assert!(preview_source_open(mf.as_ptr(), 1, null_mut()).is_null());
    }
    unmount(m);
}

fn write_ops() {
    let Some(_sock) = fake_master() else {
        skip("no multiplexing here");
        return;
    };
    let remote = root().join("w-remote");
    std::fs::create_dir(&remote).unwrap();
    let m = "/virtual/w";
    mount(m, &remote);
    let mut err: Err = null_mut();

    // SAFETY: valid strings, the bytes of the case
    unsafe {
        let text = gl::g_bytes_new_static(c"saved\n".as_ptr().cast(), 6);
        assert!(vfs_write(c"/virtual/w/a.txt".as_ptr(), text.cast(), 0o644, &mut err) != 0);
        assert_no_error(err);
        let a = remote.join("a.txt");
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "saved\n");

        assert!(vfs_mkdir_with_parents(c"/virtual/w/x/y/z".as_ptr(), 0o755, &mut err) != 0);
        assert_no_error(err);
        assert!(remote.join("x/y/z").is_dir());
        assert!(vfs_mkdir_with_parents(c"/virtual/w/x/y".as_ptr(), 0o755, &mut err) != 0); // already there
        assert_eq!(vfs_mkdir_with_parents(c"/virtual/w/a.txt".as_ptr(), 0o755, &mut err), 0); // a file
        assert_error(err, G_IO_ERROR_EXISTS);
        clear_error(&mut err);
        assert!(vfs_write(c"/virtual/w/x/y/f".as_ptr(), text.cast(), 0o644, &mut err) != 0);

        assert!(vfs_rename(c"/virtual/w/a.txt".as_ptr(), c"/virtual/w/b.txt".as_ptr(), 0, &mut err) != 0);
        assert_no_error(err);
        assert!(!a.exists());
        assert_eq!(vfs_rename(c"/virtual/w/b.txt".as_ptr(), c"/elsewhere/b.txt".as_ptr(), 0, &mut err), 0);
        assert_error(err, G_IO_ERROR_NOT_SUPPORTED);
        clear_error(&mut err);

        assert!(vfs_remove(c"/virtual/w/b.txt".as_ptr(), &mut err) != 0);
        let x = remote.join("x");
        std::os::unix::fs::symlink(&remote, remote.join("x/y/to-remote")).unwrap(); // removed, not followed
        assert!(vfs_delete_tree(c"/virtual/w/x".as_ptr(), &mut err) != 0);
        assert_no_error(err);
        assert!(std::fs::symlink_metadata(&x).is_err());
        assert!(remote.is_dir());
        assert_eq!(vfs_delete_tree(c"/virtual/w/none".as_ptr(), &mut err), 0);
        assert_error(err, G_IO_ERROR_NOT_FOUND);
        clear_error(&mut err);
        assert_eq!(vfs_delete_tree(c"/virtual/w/".as_ptr(), &mut err), 0); // never the machine's folder
        assert_error(err, G_IO_ERROR_PERMISSION_DENIED);
        clear_error(&mut err);
        assert!(remote.is_dir());
        gl::g_bytes_unref(text);
    }
    unmount(m);
}

fn copy_movie() -> Option<String> {
    // SAFETY: a valid string; the path is g_malloc'd
    unsafe { owned(vfs_cache_copy(c"/virtual/c/movie.mkv".as_ptr(), u64::MAX, null_mut(), null_mut())) }
}

/// Sets the date of each copy's stamp in the cache: by the file it holds,
/// dates[i] for names[i]; returns the bytes of all the copies
fn date_copies(names: &[&str], dates: &[i64]) -> u64 {
    // SAFETY: a g_malloc'd path
    let base = PathBuf::from(unsafe { owned(vfs_cache_dir()) }.unwrap());
    let mut total = 0;
    for sub in std::fs::read_dir(&base).unwrap() {
        let dir = sub.unwrap().path();
        for (name, &date) in names.iter().zip(dates) {
            if dir.join(name).exists() {
                let stamp = c(&dir.join(".stamp"));
                let t = libc::utimbuf { actime: date as libc::time_t, modtime: date as libc::time_t };
                // SAFETY: a valid path and time
                assert_eq!(unsafe { libc::utime(stamp.as_ptr(), &t) }, 0);
            }
        }
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for f in rd {
                if let Ok(md) = std::fs::metadata(f.unwrap().path()) {
                    total += md.len();
                }
            }
        }
    }
    total
}

fn cache_copy(path: &str, max: u64, err: &mut Err) -> Option<String> {
    let p = cstr(path);
    // SAFETY: a valid string; the path is g_malloc'd
    unsafe { owned(vfs_cache_copy(p.as_ptr(), max, null_mut(), err)) }
}

fn cache() {
    let Some(_sock) = fake_master() else {
        skip("no multiplexing here");
        return;
    };
    let remote = root().join("c-remote");
    std::fs::create_dir(&remote).unwrap();
    let rf = remote.join("pic.png");
    std::fs::write(&rf, "first").unwrap();
    mount("/virtual/c", &remote);
    let mut err: Err = null_mut();

    let local = cache_copy("/virtual/c/pic.png", 1000, &mut err).unwrap();
    assert_no_error(err);
    assert!(local.ends_with("/pic.png")); // its own name: readers go by the extension
    assert_eq!(std::fs::read_to_string(&local).unwrap(), "first");

    // The same file: the copy is used again (marked to see it)
    std::fs::write(&local, "kept!").unwrap();
    let again = cache_copy("/virtual/c/pic.png", 1000, &mut err).unwrap();
    assert_eq!(again, local);
    assert_eq!(std::fs::read_to_string(&again).unwrap(), "kept!");

    // A copy cut short: made again
    std::fs::write(&local, "fir").unwrap();
    let again = cache_copy("/virtual/c/pic.png", 1000, &mut err).unwrap();
    assert_eq!(std::fs::read_to_string(&again).unwrap(), "first");
    assert!(cache_copy("/virtual/c", u64::MAX, &mut err).is_none());
    assert_error(err, G_IO_ERROR_IS_DIRECTORY);
    clear_error(&mut err);

    // Changed: copied again
    std::fs::write(&rf, "second version").unwrap();
    let again = cache_copy("/virtual/c/pic.png", 1000, &mut err).unwrap();
    assert_eq!(std::fs::read_to_string(&again).unwrap(), "second version");

    assert!(cache_copy("/virtual/c/pic.png", 3, &mut err).is_none());
    assert_error(err, G_IO_ERROR_NO_SPACE);
    clear_error(&mut err);
    assert!(cache_copy("/virtual/c/none", 1000, &mut err).is_none());
    assert_error(err, G_IO_ERROR_NOT_FOUND);
    clear_error(&mut err);

    // Preview: a copy for a remote file, nothing for a local one
    let rfc = c(&rf);
    // SAFETY: valid strings; the paths are g_malloc'd
    unsafe {
        let via = owned(preview_source_local(c"/virtual/c/pic.png".as_ptr(), 0, null_mut(), null_mut()));
        assert_eq!(via.as_deref(), Some(local.as_str()));
        assert!(preview_source_local(rfc.as_ptr(), 0, null_mut(), null_mut()).is_null());
    }

    // A large file: copied a piece at a time
    let rbig = remote.join("movie.mkv");
    let big_len = 8 * 1024 * 1024 * 2 + 12345; // more than two pieces
    let big: Vec<u8> = (0..big_len).map(|i: usize| (i.wrapping_mul(31).wrapping_add(i / 4099)) as u8).collect();
    std::fs::write(&rbig, &big).unwrap();
    let lbig = cache_copy("/virtual/c/movie.mkv", u64::MAX, &mut err).unwrap();
    assert_no_error(err);
    assert!(std::fs::read(&lbig).unwrap() == big);

    // Two workers copying the same changed file at once: one copy, whole
    std::fs::write(&rbig, &big[..big_len - 7]).unwrap();
    let t1 = std::thread::Builder::new().name("copy1".into()).spawn(copy_movie).unwrap();
    let t2 = std::thread::Builder::new().name("copy2".into()).spawn(copy_movie).unwrap();
    let l1 = t1.join().unwrap();
    let l2 = t2.join().unwrap();
    assert!(l1.is_some());
    assert_eq!(l1, l2);
    assert!(std::fs::read(l1.unwrap()).unwrap() == big[..big_len - 7]);
    let _ = std::fs::remove_file(&rbig);

    // Trim: the oldest go first
    std::fs::write(remote.join("b.bin"), "0123456789").unwrap();
    let local2 = cache_copy("/virtual/c/b.bin", 1000, &mut err);
    assert!(local2.is_some());
    let local2 = local2.unwrap();
    assert_eq!(vfs_cache_trim(u64::MAX), 0);
    // The least recently used goes first: pic.png, then b.bin
    let total = date_copies(&["pic.png", "movie.mkv", "b.bin"], &[1000, 3000, 2000]);
    assert_eq!(vfs_cache_trim(total - 1), 1);
    assert!(!Path::new(&local).exists());
    assert!(Path::new(&local2).exists());
    assert_eq!(vfs_cache_trim(0), 2); // movie.mkv, b.bin
    assert!(!Path::new(&local).exists());
    assert!(!Path::new(&local2).exists());

    unmount("/virtual/c");
}

thread_local! {
    static WATCH_CALLS: Cell<u32> = const { Cell::new(0) };
}

unsafe extern "C" fn on_watch_changed(_data: *mut c_void) {
    WATCH_CALLS.set(WATCH_CALLS.get() + 1);
}

/// Run the main loop until the calls reach n (10 s at most)
fn wait_calls(n: u32) {
    let end = Instant::now() + Duration::from_secs(10);
    while WATCH_CALLS.get() < n && Instant::now() < end {
        crate::support::iterate(false);
    }
}

fn spin_iterations(n: usize) {
    for _ in 0..n {
        crate::support::iterate(false);
    }
}

fn stamp(path: &CStr, exists: &mut c_int, size: Option<&mut i64>, mtime: Option<&mut i64>) -> bool {
    let sp = size.map_or(null_mut(), |s| s as *mut i64);
    let mp = mtime.map_or(null_mut(), |m| m as *mut i64);
    // SAFETY: valid pointers or NULL
    unsafe { vfs_watch_stamp(path.as_ptr(), exists, sp, mp) != 0 }
}

fn watch() {
    let Some(_sock) = fake_master() else {
        skip("no multiplexing here");
        return;
    };
    let remote = root().join("wa-remote");
    std::fs::create_dir(&remote).unwrap();
    let rf = remote.join("f");
    std::fs::write(&rf, "one").unwrap();
    mount("/virtual/wa", &remote);
    let f = c"/virtual/wa/f";

    let mut exists: c_int = 0;
    let mut size: i64 = 0;
    let mut mtime: i64 = 0;
    assert!(stamp(f, &mut exists, Some(&mut size), Some(&mut mtime)));
    assert!(exists != 0);
    assert_eq!(size, 3);

    WATCH_CALLS.set(0);
    // SAFETY: valid strings; the watches of the case
    unsafe {
        let w = vfs_watch_new(f.as_ptr(), Some(on_watch_changed), null_mut());
        spin_iterations(50); // the first reading
        std::thread::sleep(Duration::from_millis(300));
        spin_iterations(50);
        assert_eq!(WATCH_CALLS.get(), 0); // unchanged

        std::fs::write(&rf, "three").unwrap();
        vfs_watch_poll(w);
        wait_calls(1);
        assert_eq!(WATCH_CALLS.get(), 1);
        assert!(stamp(f, &mut exists, Some(&mut size), None)); // the watch's reading
        assert_eq!(size, 5);

        std::fs::remove_file(&rf).unwrap(); // removed: a change too
        vfs_watch_poll(w);
        wait_calls(2);
        assert_eq!(WATCH_CALLS.get(), 2);
        assert!(stamp(f, &mut exists, None, None));
        assert_eq!(exists, 0);

        // Without a watch: the last reading until forgotten
        vfs_watch_free(w);
        std::fs::write(&rf, "back again").unwrap();
        assert!(stamp(f, &mut exists, None, None));
        assert_eq!(exists, 0);
        vfs_watch_forget(f.as_ptr());
        assert!(stamp(f, &mut exists, Some(&mut size), None));
        assert!(exists != 0);
        assert_eq!(size, 10);
        assert_eq!(WATCH_CALLS.get(), 2); // freed: no call

        // A path never read: the first reading is not a change
        vfs_watch_forget(f.as_ptr());
        let w = vfs_watch_new(f.as_ptr(), Some(on_watch_changed), null_mut());
        spin_iterations(50);
        std::thread::sleep(Duration::from_millis(300));
        spin_iterations(50);
        assert!(stamp(f, &mut exists, Some(&mut size), None)); // read by the watch
        assert_eq!(size, 10);
        assert_eq!(WATCH_CALLS.get(), 2);
        vfs_watch_free(w);
    }
    unmount("/virtual/wa");
}
