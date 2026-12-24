//! vfs: the "ssh" run is this test program again (through a small script
//! that adds the suite's -p), which then serves SFTP on its standard input
//! and output (support/sftp_test_server.rs) over the files of a temporary
//! folder; the master connection's socket is a plain file, so ssh_session
//! takes it as open.

use crate::support::sftp_test_server::{server_main, Server};
use crate::support::{cstr, setenv, skip, Suite};
use gio::IOErrorEnum;
use gtk4::prelude::CancellableExt;
use lookin::core::ssh_session::{ssh_session_control_path, ssh_session_set_program, SshTarget};
use lookin::core::vfs::*;
use lookin::core::vfs_cache::{vfs_cache_copy, vfs_cache_dir, vfs_cache_trim};
use lookin::core::vfs_watch::{vfs_watch_forget, vfs_watch_new, vfs_watch_poll, vfs_watch_stamp};
use lookin::explorer::dir_scan::dir_scan_read;
use lookin::preview::preview_cache::FileStamp;
use lookin::preview::preview_source::{preview_source_local, preview_source_stamp, PreviewSource};
use std::cell::Cell;
use std::ffi::{c_int, CStr, CString};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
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
// GFileTest (glib/gfileutils.h)
const G_FILE_TEST_IS_REGULAR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_REGULAR as c_int;
const G_FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;
const G_FILE_TEST_EXISTS: c_int = gtk4::glib::ffi::G_FILE_TEST_EXISTS as c_int;
// DirScanSort (explorer/dir_scan.rs)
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
        ssh_session_set_program(Some(p.to_bytes()));
    ROOT.set(crate::support::tmp_dir("vfs-XXXXXX")).unwrap();
    RUNTIME.set(runtime).unwrap();
}

fn fini() {
    vfs_shutdown();
    let _ = std::process::Command::new("rm").arg("-rf").arg(root()).arg(RUNTIME.get().unwrap()).status();
}

fn target() -> SshTarget {
    SshTarget::new(b"vfs-test-host", None, 0, None)
}

/// The master connection taken as open: its socket path exists
fn fake_master() -> Option<PathBuf> {
    let sock = ssh_session_control_path(&target())?;
    std::fs::write(&sock, "").unwrap();
    Some(sock)
}

fn c(p: &Path) -> CString {
    cstr(p.to_str().unwrap())
}

fn mount(local: &str, remote: &Path) {
    vfs_mount(local.as_bytes(), &target(), remote.to_str().map(str::as_bytes));
}

fn unmount(local: &str) {
    vfs_unmount(local.as_bytes());
}

fn is_remote(path: &str) -> bool {
    vfs_is_remote(path.as_bytes())
}

fn file_test(path: &str, test: c_int) -> bool {
    vfs_file_test(path.as_bytes(), test)
}

/// r is the error code (g_assert_error)
#[track_caller]
fn assert_error<T>(r: Result<T, glib::Error>, code: IOErrorEnum) -> glib::Error {
    let e = r.err().expect("an error");
    assert!(e.matches(code), "{e:?}");
    e
}

fn list_of(path: &str) -> Result<Vec<VfsListEntry>, glib::Error> {
    vfs_list_entries(path.as_bytes(), None)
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
        // None: a NULL root in C
        let got = vfs_remote_path(r.unwrap_or_default().as_bytes(), rel.as_bytes());
        assert_eq!(String::from_utf8(got).as_deref(), Ok(out), "{r:?} {rel:?}");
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

    let mut items = list_of("/virtual/machine/").unwrap();
    assert_eq!(items.len(), 4);
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let e = &items[0];
    assert_eq!(e.name, b"dangling");
    assert!(e.is_link);
    assert!(!e.is_dir);
    let e = &items[1];
    assert_eq!(e.name, b"file.txt");
    assert!(!e.is_dir);
    assert_eq!(e.size, 5);
    assert!(e.mtime > 0);
    let e = &items[2];
    assert_eq!(e.name, b"sub");
    assert!(e.is_dir);
    let e = &items[3];
    assert_eq!(e.name, b"to-sub");
    assert!(e.is_link);
    assert!(e.is_dir); // the target's

    // What the listing said, at once
    let peek = vfs_peek(b"/virtual/machine/file.txt").unwrap();
    assert_eq!(peek.size, 5);
    assert!(!peek.is_dir);
    assert!(vfs_peek(b"/virtual/machine/sub/never-listed").is_none());

    assert!(list_of("/virtual/machine/sub").unwrap().is_empty());

    assert!(file_test("/virtual/machine/sub", G_FILE_TEST_IS_DIR));
    assert!(file_test("/virtual/machine/to-sub", G_FILE_TEST_IS_DIR)); // followed
    assert!(!file_test("/virtual/machine/file.txt", G_FILE_TEST_IS_DIR));
    assert!(file_test("/virtual/machine/file.txt", G_FILE_TEST_IS_REGULAR));
    assert!(file_test("/virtual/machine/file.txt", G_FILE_TEST_EXISTS));
    assert!(!file_test("/virtual/machine/nope", G_FILE_TEST_EXISTS));
    assert!(file_test(root.to_str().unwrap(), G_FILE_TEST_IS_DIR)); // a local path

    assert!(vfs_stat(b"/virtual/machine/to-sub", None).unwrap().is_dir); // followed
    let info = vfs_stat(b"/virtual/machine/file.txt", None).unwrap();
    assert!(!info.is_dir);
    assert_eq!(info.size, 5);
    let e = assert_error(vfs_stat(b"/virtual/machine/nope", None), IOErrorEnum::NotFound);
    assert!(!vfs_error_is_connection(&e));
    let cancel = gio::Cancellable::new();
    cancel.cancel();
    assert_error(list_of_cancelled("/virtual/machine", &cancel), IOErrorEnum::Cancelled);

    let f = b"/virtual/machine/file.txt";
    let read = |max| vfs_read(f, max, None).map(|(b, size)| (b.to_vec(), size)).unwrap();
    assert_eq!(read(u64::MAX), (b"12345".to_vec(), 5));
    assert_eq!(read(2), (b"12".to_vec(), 5));
    assert_eq!(&vfs_read_range(f, 3, 10, None).unwrap().0[..], b"45");
    assert!(vfs_read(b"/virtual/machine/sub", 10, None).is_err()); // a folder
    assert_eq!(vfs_file_contents(f, u64::MAX).unwrap(), b"12345");
    assert_eq!(vfs_file_contents(f, 5).unwrap(), b"12345");
    assert_error(vfs_file_contents(f, 4), IOErrorEnum::NoSpace);

    assert_error(list_of("/virtual/machine/missing"), IOErrorEnum::NotFound);
    assert_error(list_of("/elsewhere"), IOErrorEnum::NotSupported);

    // Without the master connection: at once, no ssh run
    std::fs::remove_file(&sock).unwrap();
    unmount(m);
    mount(m, root); // a new mount: a new connection
    let start = Instant::now();
    let e = assert_error(list_of(m), IOErrorEnum::NotConnected);
    assert!(vfs_error_is_connection(&e));
    assert!(start.elapsed() < Duration::from_secs(5));

    unmount(m);
    assert!(!is_remote(m));
}

/// A listing already cancelled
fn list_of_cancelled(path: &str, cancel: &gio::Cancellable) -> Result<Vec<VfsListEntry>, glib::Error> {
    vfs_list_entries(path.as_bytes(), Some(cancel))
}

/// From several threads at once, as the explorer's workers
fn list_in_thread() -> usize {
    (0..5).filter(|_| list_of("/virtual/m2").is_ok_and(|l| l.len() == 3)).count()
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
    let node = dir_scan_read(mc.to_bytes(), false, DIR_SCAN_SORT_NAME, None, None);
    assert!(!node.unreadable);
    assert_eq!(node.entries.len(), 3); // no .hidden
    assert_eq!(node.entries[0].name.to_str().ok(), Some("zdir")); // folders first
    assert!(node.entries[0].is_dir);
    assert_eq!(node.entries[1].name.to_str().ok(), Some("a.txt"));
    assert_eq!(node.entries[1].size, 1);

    let missing = c(&mnt.join("missing"));
    let node = dir_scan_read(missing.to_bytes(), false, DIR_SCAN_SORT_NAME, None, None);
    assert!(node.unreadable);

    let _ = std::fs::remove_file(&sock); // no master (and a new connection): unreadable, never the local folder
    unmount(m);
    mount(m, &remote);
    let node = dir_scan_read(mc.to_bytes(), false, DIR_SCAN_SORT_NAME, None, None);
    assert!(node.unreadable);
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
    let mf = mf.to_bytes();
    let st: FileStamp = preview_source_stamp(mf).expect("a stamp");
    assert_eq!(st.size, 11); // the remote file's
    let mut src = PreviewSource::open(mf, false, None).expect("a source");
    let mut buf = [0u8; 64];
    let mut n = src.read(&mut buf[..6]);
    n += src.read(&mut buf[n..]);
    assert_eq!(src.read(&mut buf), 0);
    drop(src);
    assert_eq!(&buf[..n], b"remote text");
    let missing = c(&mnt.join("nope"));
    assert!(preview_source_stamp(missing.to_bytes()).is_none());
    assert!(PreviewSource::open(missing.to_bytes(), true, None).is_none());

    let _ = std::fs::remove_file(&sock); // no session: nothing, never the local file
    unmount(m);
    mount(m, &remote);
    assert!(preview_source_stamp(mf).is_none());
    assert!(PreviewSource::open(mf, true, None).is_none());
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
    vfs_write_contents(b"/virtual/w/a.txt", b"saved\n", 0o644).unwrap();
    let a = remote.join("a.txt");
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "saved\n");

    vfs_mkdir_with_parents(b"/virtual/w/x/y/z", 0o755).unwrap();
    assert!(remote.join("x/y/z").is_dir());
    vfs_mkdir_with_parents(b"/virtual/w/x/y", 0o755).unwrap(); // already there
    assert_error(vfs_mkdir_with_parents(b"/virtual/w/a.txt", 0o755), IOErrorEnum::Exists); // a file
    vfs_write_contents(b"/virtual/w/x/y/f", b"saved\n", 0o644).unwrap();

    vfs_rename(b"/virtual/w/a.txt", b"/virtual/w/b.txt", false).unwrap();
    assert!(!a.exists());
    assert_error(vfs_rename(b"/virtual/w/b.txt", b"/elsewhere/b.txt", false), IOErrorEnum::NotSupported);

    vfs_remove(b"/virtual/w/b.txt").unwrap();
    let x = remote.join("x");
    std::os::unix::fs::symlink(&remote, remote.join("x/y/to-remote")).unwrap(); // removed, not followed
    vfs_delete_tree(b"/virtual/w/x").unwrap();
    assert!(std::fs::symlink_metadata(&x).is_err());
    assert!(remote.is_dir());
    assert_error(vfs_delete_tree(b"/virtual/w/none"), IOErrorEnum::NotFound);
    assert_error(vfs_delete_tree(b"/virtual/w/"), IOErrorEnum::PermissionDenied); // never the machine's folder
    assert!(remote.is_dir());
    unmount(m);
}

fn copy_movie() -> Option<String> {
    vfs_cache_copy(b"/virtual/c/movie.mkv", u64::MAX, None).ok().map(|p| String::from_utf8(p).unwrap())
}

/// Sets the date of each copy's stamp in the cache: by the file it holds,
/// dates[i] for names[i]; returns the bytes of all the copies
fn date_copies(names: &[&str], dates: &[i64]) -> u64 {
    let base = PathBuf::from(String::from_utf8(vfs_cache_dir()).unwrap());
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

fn cache_copy(path: &str, max: u64) -> Result<String, glib::Error> {
    vfs_cache_copy(path.as_bytes(), max, None).map(|p| String::from_utf8(p).unwrap())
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
    let local = cache_copy("/virtual/c/pic.png", 1000).unwrap();
    assert!(local.ends_with("/pic.png")); // its own name: readers go by the extension
    assert_eq!(std::fs::read_to_string(&local).unwrap(), "first");

    // The same file: the copy is used again (marked to see it)
    std::fs::write(&local, "kept!").unwrap();
    let again = cache_copy("/virtual/c/pic.png", 1000).unwrap();
    assert_eq!(again, local);
    assert_eq!(std::fs::read_to_string(&again).unwrap(), "kept!");

    // A copy cut short: made again
    std::fs::write(&local, "fir").unwrap();
    let again = cache_copy("/virtual/c/pic.png", 1000).unwrap();
    assert_eq!(std::fs::read_to_string(&again).unwrap(), "first");
    assert_error(cache_copy("/virtual/c", u64::MAX), IOErrorEnum::IsDirectory);

    // Changed: copied again
    std::fs::write(&rf, "second version").unwrap();
    let again = cache_copy("/virtual/c/pic.png", 1000).unwrap();
    assert_eq!(std::fs::read_to_string(&again).unwrap(), "second version");

    assert_error(cache_copy("/virtual/c/pic.png", 3), IOErrorEnum::NoSpace);
    assert_error(cache_copy("/virtual/c/none", 1000), IOErrorEnum::NotFound);

    // Preview: a copy for a remote file, nothing for a local one
    let rfc = c(&rf);
    let via = preview_source_local(b"/virtual/c/pic.png", false, None).ok().flatten();
    assert_eq!(via.as_deref(), Some(local.as_bytes()));
    assert!(preview_source_local(rfc.to_bytes(), false, None).ok().flatten().is_none());

    // A large file: copied a piece at a time
    let rbig = remote.join("movie.mkv");
    let big_len = 8 * 1024 * 1024 * 2 + 12345; // more than two pieces
    let big: Vec<u8> = (0..big_len).map(|i: usize| (i.wrapping_mul(31).wrapping_add(i / 4099)) as u8).collect();
    std::fs::write(&rbig, &big).unwrap();
    let lbig = cache_copy("/virtual/c/movie.mkv", u64::MAX).unwrap();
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
    let local2 = cache_copy("/virtual/c/b.bin", 1000).unwrap();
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

fn on_watch_changed() -> Box<dyn Fn()> {
    Box::new(|| WATCH_CALLS.set(WATCH_CALLS.get() + 1))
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
    let Some((e, sz, mt)) = vfs_watch_stamp(path.to_bytes()) else { return false };
    *exists = e as c_int;
    if let Some(s) = size {
        *s = sz;
    }
    if let Some(m) = mtime {
        *m = mt;
    }
    true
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
    {
        let w = vfs_watch_new(f.to_bytes(), on_watch_changed());
        spin_iterations(50); // the first reading
        std::thread::sleep(Duration::from_millis(300));
        spin_iterations(50);
        assert_eq!(WATCH_CALLS.get(), 0); // unchanged

        std::fs::write(&rf, "three").unwrap();
        vfs_watch_poll(&w);
        wait_calls(1);
        assert_eq!(WATCH_CALLS.get(), 1);
        assert!(stamp(f, &mut exists, Some(&mut size), None)); // the watch's reading
        assert_eq!(size, 5);

        std::fs::remove_file(&rf).unwrap(); // removed: a change too
        vfs_watch_poll(&w);
        wait_calls(2);
        assert_eq!(WATCH_CALLS.get(), 2);
        assert!(stamp(f, &mut exists, None, None));
        assert_eq!(exists, 0);

        // Without a watch: the last reading until forgotten
        drop(w);
        std::fs::write(&rf, "back again").unwrap();
        assert!(stamp(f, &mut exists, None, None));
        assert_eq!(exists, 0);
        vfs_watch_forget(f.to_bytes());
        assert!(stamp(f, &mut exists, Some(&mut size), None));
        assert!(exists != 0);
        assert_eq!(size, 10);
        assert_eq!(WATCH_CALLS.get(), 2); // freed: no call

        // A path never read: the first reading is not a change
        vfs_watch_forget(f.to_bytes());
        let w = vfs_watch_new(f.to_bytes(), on_watch_changed());
        spin_iterations(50);
        std::thread::sleep(Duration::from_millis(300));
        spin_iterations(50);
        assert!(stamp(f, &mut exists, Some(&mut size), None)); // read by the watch
        assert_eq!(size, 10);
        assert_eq!(WATCH_CALLS.get(), 2);
        drop(w);
    }
    unmount("/virtual/wa");
}
