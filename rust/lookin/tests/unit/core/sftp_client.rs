//! sftp_proto and sftp_client: the client talks to a small SFTP v3 server,
//! in a thread at the other end of a socket pair, working on the files of a
//! temporary folder (POSIX calls, as OpenSSH's sftp-server).

use crate::support::sftp_test_server::{server_main, zero_attrs, Server, SFTP_ATTR_PERMISSIONS, SFTP_ATTR_SIZE, SFTP_FAILURE,
                                       SFTP_NO_SUCH_FILE, SFTP_STAT};
use crate::support::{cstr, Suite};
use gio::{prelude::*, IOErrorEnum};
use glib::{Bytes, Error};
use lookin::core::sftp_client::{Sftp, SftpStat};
use lookin::core::sftp_proto::{
    sftp_attrs_is_dir, sftp_attrs_is_reg, sftp_get_attrs, sftp_get_str, sftp_get_u32, sftp_get_u64, sftp_get_u8, sftp_packet_begin,
    sftp_packet_finish, sftp_put_attrs, sftp_put_str, sftp_put_u32, sftp_put_u64, sftp_reader_init, sftp_status_error, SftpAttrs,
};
use std::cell::RefCell;
use std::ffi::CString;
use std::os::fd::IntoRawFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::rc::Rc;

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

// --- The client side ---

struct Pair {
    thread: std::thread::JoinHandle<()>,
    conn: gio::SocketConnection,
    client: Sftp,
}

fn pair_new(short_reads: bool, posix_rename: bool, die_after: i32) -> Pair {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let fd = theirs.into_raw_fd(); // closed by the server
    let server = Server { fd, out_fd: fd, short_reads, posix_rename, die_after };
    let thread = std::thread::Builder::new().name("sftp-server".into()).spawn(move || server_main(server)).unwrap();
    let conn = gio::Socket::from_fd(ours.into()).unwrap().connection_factory_create_connection();
    let client = Sftp::new(conn.input_stream(), conn.output_stream());
    Pair { thread, conn, client }
}

fn pair_free(p: Pair) {
    drop(p.client);
    for _ in 0..20 {
        crate::support::iterate(false);
    }
    let _ = p.conn.close(gio::Cancellable::NONE);
    p.thread.join().unwrap();
}

/// What a call gives, never before it returns
fn wait<T: 'static>(call: impl FnOnce(Box<dyn FnOnce(T)>)) -> T {
    let slot = Rc::new(RefCell::new(None));
    let s = Rc::clone(&slot);
    call(Box::new(move |r| assert!(s.replace(Some(r)).is_none())));
    assert!(slot.borrow().is_none());
    while slot.borrow().is_none() {
        crate::support::iterate(true);
    }
    slot.take().unwrap()
}

type Res<T> = Result<T, Error>;

fn p(path: &Path) -> CString {
    cstr(path.to_str().unwrap())
}

fn do_mkdir(c: &Sftp, path: &Path) -> Res<()> {
    wait(|done| c.mkdir(&p(path), 0o755, done))
}

fn do_write(c: &Sftp, path: &Path, data: &[u8], mode: u32) -> Res<()> {
    wait(|done| c.write(&p(path), &Bytes::from(data), mode, done))
}

fn do_rename(c: &Sftp, from: &Path, to: &Path, replace: bool) -> Res<()> {
    wait(|done| c.rename(&p(from), &p(to), replace, done))
}

fn do_read_range(c: &Sftp, path: &Path, off: u64, max: u64) -> Res<(Bytes, u64)> {
    wait(|done| c.read(&p(path), off, max, None, done))
}

fn do_read(c: &Sftp, path: &Path, max: u64) -> Res<(Bytes, u64)> {
    do_read_range(c, path, 0, max)
}

/// A range of path as read back matches contents
#[track_caller]
fn check_range(c: &Sftp, path: &Path, contents: &[u8], off: u64, max: u64) {
    let (part, size) = do_read_range(c, path, off, max).unwrap();
    let total = contents.len() as u64;
    let from = off.min(total);
    assert_eq!(size, total);
    assert!(part[..] == contents[from as usize..(from + max.min(total - from)) as usize]);
}

fn do_stat(c: &Sftp, path: &Path) -> Res<SftpStat> {
    wait(|done| c.stat(&p(path), done))
}

fn do_list(c: &Sftp, path: &Path) -> Res<Vec<(Vec<u8>, SftpStat)>> {
    wait(|done| c.list(&p(path), done))
}

fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(|i| ((i * 7 + i / 251) & 0xff) as u8).collect()
}

fn tmp_dir() -> PathBuf {
    crate::support::tmp_dir("sftp-XXXXXX")
}

fn rm_rf(path: &Path) {
    let _ = std::process::Command::new("rm").arg("-rf").arg(path).status();
}

/// r is the error code (g_assert_error)
#[track_caller]
fn assert_error<T>(r: Res<T>, code: IOErrorEnum) {
    let e = r.err().expect("an error");
    assert!(e.matches(code), "{e:?}");
}

// --- Tests ---

fn proto() {
    let mut b = sftp_packet_begin(SFTP_STAT);
    sftp_put_u32(&mut b, 7);
    sftp_put_str(&mut b, b"/a b");
    sftp_put_u64(&mut b, 0x0102030405060708);
    let a = SftpAttrs { flags: SFTP_ATTR_SIZE | SFTP_ATTR_PERMISSIONS, size: 42, permissions: 0o100644, ..zero_attrs() };
    sftp_put_attrs(&mut b, Some(&a));
    let d = sftp_packet_finish(b);
    let n = d.len();
    assert_eq!(u32::from_be_bytes([d[0], d[1], d[2], d[3]]) as usize, n - 4);

    let mut r = sftp_reader_init(&d[4..]);
    let mut kind: u8 = 0;
    let mut id: u32 = 0;
    let mut big: u64 = 0;
    assert!(sftp_get_u8(&mut r, &mut kind));
    assert_eq!(kind, SFTP_STAT);
    assert!(sftp_get_u32(&mut r, &mut id));
    assert_eq!(id, 7);
    assert_eq!(sftp_get_str(&mut r).as_deref(), Some(c"/a b"));
    assert!(sftp_get_u64(&mut r, &mut big));
    assert_eq!(big, 0x0102030405060708);
    let mut back = zero_attrs();
    assert!(sftp_get_attrs(&mut r, &mut back));
    assert_eq!(back.size, 42);
    assert!(sftp_attrs_is_reg(&back));
    assert!(!sftp_attrs_is_dir(&back));
    assert_eq!(r.left(), 0);
    assert!(!sftp_get_u8(&mut r, &mut kind)); // past the end
    assert!(!r.ok());

    // A string longer than the packet
    let bad: [u8; 5] = [0, 0, 0, 9, b'a'];
    let mut r = sftp_reader_init(&bad);
    assert!(sftp_get_str(&mut r).is_none());

    let e = sftp_status_error(SFTP_NO_SUCH_FILE, b"No such file");
    assert!(e.matches(gio::IOErrorEnum::NotFound));
    let e = sftp_status_error(SFTP_FAILURE, b"disk on fire");
    assert!(e.matches(gio::IOErrorEnum::Failed));
    assert_eq!(e.message(), "disk on fire");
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
    let c = &pair.client;
    // Realpath
    let real: Res<CString> = wait(|done| c.realpath(&p(&root), done));
    assert!(Path::new(real.unwrap().to_str().unwrap()).is_absolute());
    assert!(c.is_ready());
    assert_eq!(c.has_extension(b"posix-rename@openssh.com"), posix_rename);

    // A folder, files in it
    let dir = root.join("sub");
    do_mkdir(c, &dir).unwrap();
    assert!(do_mkdir(c, &dir).is_err()); // already there
    let big = dir.join("big.bin");
    let contents = pattern(1200 * 1000 + 17); // more than a window of chunks
    let total = contents.len() as u64;
    do_write(c, &big, &contents, 0o644).unwrap();
    assert!(std::fs::read(&big).unwrap() == contents);

    let (back, size) = do_read(c, &big, u64::MAX).unwrap();
    assert!(back[..] == contents[..]);
    assert_eq!(size, total);
    let (back, size) = do_read(c, &big, 1000).unwrap(); // the start only
    assert_eq!(size, total);
    assert_eq!(back[..], contents[..1000]);

    check_range(c, &big, &contents, 0, 10);
    check_range(c, &big, &contents, 777777, 300000); // across chunks
    check_range(c, &big, &contents, 1200000, u64::MAX); // the tail
    check_range(c, &big, &contents, 5000000, 100); // past the end: nothing

    let empty = dir.join("empty");
    do_write(c, &empty, b"", 0o600).unwrap();
    assert_eq!(std::fs::metadata(&empty).unwrap().mode() & 0o777, 0o600);
    assert_eq!(do_read(c, &empty, u64::MAX).unwrap(), (Bytes::from_static(b""), 0));

    // Stat, list
    assert!(do_stat(c, &dir).unwrap().is_dir);
    let a: Res<SftpStat> = wait(|done| c.lstat(&p(&big), done));
    assert_eq!(a.unwrap().size, Some(total as i64));
    assert_error(do_stat(c, Path::new("/no/such/file")), IOErrorEnum::NotFound);

    for i in 0..7 {
        // several READDIR replies
        std::fs::write(dir.join(format!("f{i}")), "x").unwrap();
    }
    let list = do_list(c, &dir).unwrap();
    assert_eq!(list.len(), 9); // big.bin, empty, f0..f6; no "." nor ".."
    assert!(list.iter().all(|(name, _)| name != b"." && name != b".."));
    let (_, a) = list.iter().find(|(name, _)| name == b"big.bin").unwrap();
    assert!(!a.is_dir && !a.is_link);
    assert_eq!(a.size, Some(total as i64));
    assert!(a.mtime.is_some_and(|t| t > 0));
    assert_error(do_list(c, Path::new("/no/such/folder")), IOErrorEnum::NotFound);

    // Rewrite: the mode stays, no temporary file is left
    std::fs::set_permissions(&big, std::fs::Permissions::from_mode(0o640)).unwrap();
    do_write(c, &big, b"hello\n", 0o644).unwrap();
    let st = std::fs::metadata(&big).unwrap();
    assert_eq!(st.mode() & 0o777, 0o640);
    assert_eq!(st.size(), 6);
    assert_eq!(do_list(c, &dir).unwrap().len(), 9);

    // Through a link: the link stays a link
    let link = dir.join("link");
    std::os::unix::fs::symlink(&big, &link).unwrap();
    let a: Res<SftpStat> = wait(|done| c.lstat(&p(&link), done));
    assert!(a.unwrap().is_link);
    assert!(!do_stat(c, &link).unwrap().is_link); // followed
    do_write(c, &link, b"via link\n", 0o644).unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert_eq!(std::fs::read_to_string(&big).unwrap(), "via link\n");

    // Rename: not over a file unless asked
    let moved = dir.join("moved");
    do_rename(c, &empty, &moved, false).unwrap();
    assert!(!empty.exists());
    let f0 = dir.join("f0");
    assert!(do_rename(c, &moved, &f0, false).is_err());
    do_rename(c, &moved, &f0, true).unwrap();
    assert_eq!(std::fs::metadata(&f0).unwrap().size(), 0);

    // Remove
    let removed: Res<()> = wait(|done| c.remove(&p(&f0), done));
    removed.unwrap();
    assert!(!f0.exists());
    let removed: Res<()> = wait(|done| c.rmdir(&p(&dir), done));
    assert!(removed.is_err()); // not empty

    // A write that fails leaves nothing
    assert_error(do_write(c, &root.join("none/f"), b"x", 0o644), IOErrorEnum::NotFound);
    pair_free(pair);
    rm_rf(&root);
}

/// A server that sends less than asked: the client asks for the rest
fn short_reads() {
    let root = tmp_dir();
    let pair = pair_new(true, true, 0);
    let c = &pair.client;
    let path = root.join("f");
    let contents = pattern(100 * 1000 + 3);
    std::fs::write(&path, &contents).unwrap();
    assert!(do_read(c, &path, u64::MAX).unwrap().0[..] == contents[..]);
    check_range(c, &path, &contents, 12345, 40000);
    check_range(c, &path, &contents, 99000, 1 << 20); // past the end: what is there
    let back = do_read(c, &path, 70 * 1000 + 1).unwrap().0;
    assert_eq!(back.len(), 70 * 1000 + 1);
    assert!(back[..] == contents[..70 * 1000 + 1]);
    pair_free(pair);
    rm_rf(&root);
}

/// The server hangs up: what was asked fails, and what comes after
fn connection_lost() {
    let root = tmp_dir();
    let pair = pair_new(false, false, 2); // INIT, one request, then gone
    let c = &pair.client;
    do_stat(c, &root).unwrap();
    assert!(c.is_open());
    // G_IO_ERROR_CONNECTION_CLOSED is G_IO_ERROR_BROKEN_PIPE
    assert_error(do_stat(c, &root), IOErrorEnum::BrokenPipe);
    assert!(!c.is_open() && !c.is_ready());
    assert_error(do_list(c, &root), IOErrorEnum::BrokenPipe); // after: at once
    assert_error(do_write(c, &root.join("f"), b"x", 0o644), IOErrorEnum::BrokenPipe);
    pair_free(pair);

    // Dropped with a request running: it fails with G_IO_ERROR_CLOSED
    let Pair { thread, conn, client } = pair_new(false, false, 0);
    let slot = Rc::new(RefCell::new(None));
    let s = Rc::clone(&slot);
    client.stat(&p(&root), move |r| assert!(s.replace(Some(r)).is_none()));
    drop(client);
    for _ in 0..20 {
        crate::support::iterate(false);
    }
    assert_error(slot.take().expect("a reply"), IOErrorEnum::Closed);
    let _ = conn.close(gio::Cancellable::NONE);
    thread.join().unwrap();
    rm_rf(&root);
}

/// A cancelled read still closes its file and reports the cancel
fn cancel() {
    let root = tmp_dir();
    let pair = pair_new(false, false, 0);
    let c = &pair.client;
    let path = root.join("f");
    std::fs::write(&path, pattern(2 * 1000 * 1000)).unwrap();
    let cancel = gio::Cancellable::new();
    let read: Res<(Bytes, u64)> = wait(|done| {
        c.read(&p(&path), 0, u64::MAX, Some(&cancel), done);
        cancel.cancel();
    });
    assert_error(read, IOErrorEnum::Cancelled);
    assert!(c.is_open()); // the connection goes on
    assert_eq!(do_read(c, &path, 10).unwrap().0.len(), 10);
    pair_free(pair);
    rm_rf(&root);
}
