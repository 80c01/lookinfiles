//! trash_restore: put back files moved to the trash.

use crate::support::{cstr, owned, Suite};
use lookin::explorer::trash_restore::{trash_find_item, trash_info_parse, trash_restore, trash_win_find_item, trash_win_info_parse};
use std::cell::RefCell;
use std::ffi::c_char;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "trash_restore",
    display: false,
    cases: &[
        ("parse", parse),
        ("find_newest", find_newest),
        ("win_parse", win_parse),
        ("win_find_newest", win_find_newest),
        ("trash_and_restore", trash_and_restore),
    ],
    init: Some(init),
    fini: Some(fini),
};

/// G_IO_ERROR_EXISTS (gio/gioenums.h)
use gtk4::gio::ffi::G_IO_ERROR_EXISTS;

thread_local! {
    static HOME: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

/// What G_TEST_OPTION_ISOLATE_DIRS gave the C test: the home and XDG
/// folders in a temporary folder of the suite (the home trash under its
/// XDG_DATA_HOME, on the same disk as the file)
fn init() {
    let home = crate::support::tmp_dir("trash_restore_XXXXXX");
    for (var, sub) in [
        ("HOME", "home"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "data"),
        ("XDG_STATE_HOME", "state"),
        ("XDG_RUNTIME_DIR", "runtime"),
    ] {
        let d = home.join(sub);
        std::fs::create_dir_all(&d).unwrap();
        crate::support::setenv(var, d.to_str().unwrap());
    }
    crate::support::setenv("XDG_CONFIG_DIRS", home.join("system-config").to_str().unwrap());
    crate::support::setenv("XDG_DATA_DIRS", home.join("system-data").to_str().unwrap());
    HOME.set(home);
}

fn fini() {
    let _ = std::fs::remove_dir_all(HOME.with_borrow(PathBuf::clone));
}

fn write_file(dir: &Path, name: &str, text: &[u8]) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(name), text).unwrap();
}

/// path with native separators (the parser returns local file names)
fn native(path: &str) -> String {
    path.replace('/', std::path::MAIN_SEPARATOR_STR)
}

fn info_parse(contents: &str, topdir: Option<&str>) -> (bool, Option<String>, Option<String>) {
    let (c, t) = (cstr(contents), topdir.map(cstr));
    let (mut path, mut date): (*mut c_char, *mut c_char) = (null_mut(), null_mut());
    // SAFETY: C strings or NULL; two out strings (g_malloc'd or NULL)
    unsafe {
        let ok = trash_info_parse(c.as_ptr(), t.as_ref().map_or(null(), |t| t.as_ptr()), &mut path, &mut date) != 0;
        (ok, owned(path), owned(date))
    }
}

fn parse() {
    let want = native("/home/u/a b.txt");
    let want_mount = native("/media/usb/docs/x");
    let (ok, path, date) = info_parse("[Trash Info]\nPath=/home/u/a%20b.txt\nDeletionDate=2026-10-31T10:00:00\n", None);
    assert!(ok);
    assert_eq!(path.as_deref(), Some(want.as_str()));
    assert_eq!(date.as_deref(), Some("2026-10-31T10:00:00"));

    // Relative paths belong to a mount's trash only
    assert!(!info_parse("[Trash Info]\nPath=docs/x\n", None).0);
    let (ok, path, date) = info_parse("[Trash Info]\nPath=docs/x\n", Some("/media/usb"));
    assert!(ok);
    assert_eq!(path.as_deref(), Some(want_mount.as_str()));
    assert_eq!(date.as_deref(), Some(""));

    let (ok, path, _) = info_parse("garbage", None);
    assert!(!ok);
    assert_eq!(path, None);
}

fn tmp() -> PathBuf {
    // SAFETY: GLib's static temporary folder
    PathBuf::from(unsafe { crate::support::borrowed(glib::ffi::g_get_tmp_dir()) }.unwrap())
}

fn find_newest() {
    let trash = tmp().join("trash-find");
    let info_dir = trash.join("info");
    let files_dir = trash.join("files");
    write_file(&info_dir, "a.txt.trashinfo", b"[Trash Info]\nPath=/w/a.txt\nDeletionDate=2026-10-30T09:00:00\n");
    write_file(&info_dir, "a.2.txt.trashinfo", b"[Trash Info]\nPath=/w/a.txt\nDeletionDate=2026-10-31T09:00:00\n");
    write_file(&info_dir, "b.txt.trashinfo", b"[Trash Info]\nPath=/w/b.txt\nDeletionDate=2026-10-31T11:00:00\n");
    write_file(&files_dir, "a.txt", b"old");
    write_file(&files_dir, "a.2.txt", b"new");

    let t = cstr(trash.to_str().unwrap());
    let mut info: *mut c_char = null_mut();
    // SAFETY: C strings, an out string
    let (item, info_s) = unsafe { (owned(trash_find_item(t.as_ptr(), null(), c"/w/a.txt".as_ptr(), &mut info)), owned(info)) };
    let want = files_dir.join("a.2.txt");
    assert_eq!(item.as_deref(), want.to_str());
    assert!(info_s.unwrap().ends_with("a.2.txt.trashinfo"));

    let mut info: *mut c_char = null_mut();
    // SAFETY: as above
    assert!(unsafe { trash_find_item(t.as_ptr(), null(), c"/w/c.txt".as_ptr(), &mut info) }.is_null());
    assert!(info.is_null());
}

/// Bytes of a Recycle Bin $I file (version 1: path in 260 units; 2:
/// counted)
fn win_info(version: u64, time: u64, path: &str) -> Vec<u8> {
    let mut b = Vec::new();
    for v in [version, 1234, time] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    let wide: Vec<u16> = path.encode_utf16().collect();
    let n = wide.len();
    let units = if version == 1 { 260 } else { n + 1 };
    if version == 2 {
        b.extend_from_slice(&(units as u32).to_le_bytes());
    }
    for i in 0..units {
        let c = if i < n { wide[i] } else { 0 };
        b.extend_from_slice(&c.to_le_bytes());
    }
    b
}

fn win_parse_of(data: &[u8]) -> (bool, Option<String>, u64) {
    let mut path: *mut c_char = null_mut();
    let mut time = 0u64;
    // SAFETY: data holds len bytes; two out locations
    unsafe {
        let ok = trash_win_info_parse(data.as_ptr(), data.len(), &mut path, &mut time) != 0;
        (ok, owned(path), time)
    }
}

fn win_parse() {
    let b = win_info(2, 133000000000000000, "C:\\Users\\été\\a.txt");
    let (ok, path, time) = win_parse_of(&b);
    assert!(ok);
    assert_eq!(path.as_deref(), Some("C:\\Users\\été\\a.txt"));
    assert_eq!(time, 133000000000000000);
    // A count past the end of the data
    let (ok, path, _) = win_parse_of(&b[..b.len() - 4]);
    assert!(!ok);
    assert_eq!(path, None);

    let b = win_info(1, 42, "D:\\old.doc");
    assert_eq!(b.len(), 24 + 520);
    let (ok, path, time) = win_parse_of(&b);
    assert!(ok);
    assert_eq!(path.as_deref(), Some("D:\\old.doc"));
    assert_eq!(time, 42);

    let b = win_info(3, 42, "D:\\x");
    assert!(!win_parse_of(&b).0);
    assert!(!win_parse_of(b"short").0);
}

fn win_find_newest() {
    let bin = tmp().join("recycle-find");
    write_file(&bin, "$IAAAAAA.txt", &win_info(2, 100, "C:\\Work\\a.txt"));
    write_file(&bin, "$RAAAAAA.txt", b"old");
    // Same file, case and slashes differing, deleted later
    write_file(&bin, "$IBBBBBB.txt", &win_info(1, 200, "c:/work/A.TXT"));
    write_file(&bin, "$RBBBBBB.txt", b"new");
    // Newer still, but its $R file is gone
    write_file(&bin, "$ICCCCCC.txt", &win_info(2, 300, "C:\\Work\\a.txt"));
    write_file(&bin, "$IDDDDDD.txt", &win_info(2, 400, "C:\\Work\\b.txt"));
    write_file(&bin, "$RDDDDDD.txt", b"b");

    let b = cstr(bin.to_str().unwrap());
    let mut info: *mut c_char = null_mut();
    // SAFETY: C strings, an out string
    let (item, info_s) = unsafe { (owned(trash_win_find_item(b.as_ptr(), c"C:\\Work\\a.txt".as_ptr(), &mut info)), owned(info)) };
    let want = bin.join("$RBBBBBB.txt");
    assert_eq!(item.as_deref(), want.to_str());
    assert!(info_s.unwrap().ends_with("$IBBBBBB.txt"));

    let mut info: *mut c_char = null_mut();
    // SAFETY: as above
    assert!(unsafe { trash_win_find_item(b.as_ptr(), c"C:\\Work\\c.txt".as_ptr(), &mut info) }.is_null());
    assert!(info.is_null());
}

/// g_file_trash() then trash_restore() (dirs isolated: the home trash is
/// under the test's XDG_DATA_HOME, on the same disk as the file)
fn trash_and_restore() {
    // SAFETY: GLib's static data folder
    let dir = PathBuf::from(unsafe { crate::support::borrowed(glib::ffi::g_get_user_data_dir()) }.unwrap()).join("work");
    write_file(&dir, "note.txt", b"hello");
    let path = dir.join("note.txt");
    let p = cstr(path.to_str().unwrap());
    // SAFETY: GIO on a path; the error is freed
    unsafe {
        let file = gio::ffi::g_file_new_for_path(p.as_ptr());
        let mut err: *mut glib::ffi::GError = null_mut();
        if gio::ffi::g_file_trash(file, null_mut(), &mut err) == 0 {
            glib::ffi::g_test_skip((*err).message);
            glib::ffi::g_clear_error(&mut err);
        } else {
            assert!(!path.exists());
            assert!(trash_restore(p.as_ptr(), (&mut err as *mut *mut glib::ffi::GError).cast()) != 0);
            assert!(err.is_null());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello");
            // Nothing left to restore, and an existing file is never
            // overwritten
            assert!(trash_restore(p.as_ptr(), (&mut err as *mut *mut glib::ffi::GError).cast()) == 0);
            assert!(!err.is_null());
            assert_eq!((*err).domain, gio::ffi::g_io_error_quark());
            assert_eq!((*err).code, G_IO_ERROR_EXISTS);
            glib::ffi::g_clear_error(&mut err);
        }
        glib::gobject_ffi::g_object_unref(file.cast());
    }
}
