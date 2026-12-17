//! file_save: in-place saves keep links, modes and read-only files.

use crate::support::{cstr, set_contents, skip, tmp_dir, Suite};
use lookin::editor::file_save::file_save_text;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "file_save",
    display: false,
    cases: &[
        ("new_and_existing", new_and_existing),
        #[cfg(not(windows))]
        ("mode_kept", mode_kept),
        #[cfg(not(windows))]
        ("symlink_kept", symlink_kept),
        #[cfg(not(windows))]
        ("read_only_refused", read_only_refused),
    ],
    ..Suite::BASE
};

/// file_save_text(), its error kept (freed by the caller) when asked
fn save(path: &std::path::Path, text: &str, len: isize, err: Option<&mut *mut glib::ffi::GError>) -> bool {
    let (p, t) = (cstr(path.to_str().unwrap()), cstr(text));
    let e = err.map_or(null_mut(), |e| e as *mut *mut glib::ffi::GError);
    // SAFETY: C strings, NULL or an error location
    unsafe { file_save_text(p.as_ptr(), t.as_ptr(), len, e.cast()) != 0 }
}

fn read_all(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).expect("readable")
}

fn new_and_existing() {
    let dir = tmp_dir("file-save-XXXXXX");
    let path = dir.join("a.txt");
    assert!(save(&path, "one", -1, None));
    assert_eq!(read_all(&path), "one");
    assert!(save(&path, "two\r\nlines", 5, None));
    assert_eq!(read_all(&path), "two\r\n");
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

#[cfg(not(windows))]
fn mode_kept() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmp_dir("file-save-XXXXXX");
    let path = dir.join("run.sh");
    set_contents(&path, "#!/bin/sh\n");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o750)).unwrap();
    assert!(save(&path, "#!/bin/sh\necho hi\n", -1, None));
    let st = std::fs::metadata(&path).unwrap();
    assert_eq!(st.permissions().mode() & 0o777, 0o750);
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

#[cfg(not(windows))]
fn symlink_kept() {
    let dir = tmp_dir("file-save-XXXXXX");
    let real = dir.join("real.txt");
    let link = dir.join("link.txt");
    set_contents(&real, "old");
    std::os::unix::fs::symlink("real.txt", &link).unwrap(); // relative target
    assert!(save(&link, "new", -1, None));
    let target = std::fs::read_link(&link).unwrap();
    assert_eq!(target.to_str(), Some("real.txt")); // still a link
    assert_eq!(read_all(&real), "new");
    std::fs::remove_file(&link).unwrap();
    std::fs::remove_file(&real).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

#[cfg(not(windows))]
fn read_only_refused() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: no precondition
    if unsafe { libc::geteuid() } == 0 {
        skip("root writes read-only files");
        return;
    }
    let dir = tmp_dir("file-save-XXXXXX");
    let path = dir.join("ro.txt");
    set_contents(&path, "keep");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
    let mut err: *mut glib::ffi::GError = null_mut();
    assert!(!save(&path, "lost", -1, Some(&mut err)));
    // SAFETY: the error set by the save, freed once
    unsafe {
        assert!(!err.is_null());
        assert_eq!((*err).domain, glib::ffi::g_file_error_quark());
        assert_eq!((*err).code, glib::ffi::G_FILE_ERROR_ACCES);
        glib::ffi::g_error_free(err);
    }
    assert_eq!(read_all(&path), "keep");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}
