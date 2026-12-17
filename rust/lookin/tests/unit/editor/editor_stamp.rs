//! editor_stamp: metadata stamps and external change detection (size,
//! mtime, atomic replace, removal).

use crate::support::{cstr, set_contents, tmp_dir, Suite};
use lookin::editor::editor_stamp::{editor_stamp_changed, editor_stamp_equal, editor_stamp_read, EditorStamp};
use std::ffi::CString;
use std::path::Path;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "editor_stamp",
    display: false,
    cases: &[
        ("missing_and_invalid", missing_and_invalid),
        ("size_mtime_and_removal", size_mtime_and_removal),
        #[cfg(not(windows))]
        ("atomic_replace_inode", atomic_replace_inode),
    ],
    ..Suite::BASE
};

fn c(p: &Path) -> CString {
    cstr(p.to_str().unwrap())
}

fn read(path: Option<&CString>, st: &mut EditorStamp) -> bool {
    // SAFETY: NULL or a C string, a valid stamp
    unsafe { editor_stamp_read(path.map_or(null(), |p| p.as_ptr()), st) != 0 }
}

fn changed(path: &CString, base: &EditorStamp, cur: Option<&mut EditorStamp>) -> bool {
    // SAFETY: a C string, valid stamps
    unsafe { editor_stamp_changed(path.as_ptr(), base, cur.map_or(null_mut(), |c| c as *mut _)) != 0 }
}

fn equal(a: &EditorStamp, b: &EditorStamp) -> bool {
    // SAFETY: valid stamps
    unsafe { editor_stamp_equal(a, b) != 0 }
}

fn missing_and_invalid() {
    let mut st = EditorStamp::default();
    assert!(!read(None, &mut st));
    assert_eq!(st.valid, 0);
    assert_eq!(st.exists, 0);

    assert!(!read(Some(&cstr("")), &mut st));
    assert_eq!(st.valid, 0);

    let dir = tmp_dir("editor-stamp-XXXXXX");
    let missing = dir.join("nope.txt");
    let m = c(&missing);
    let (mut s1, mut s2) = (EditorStamp::default(), EditorStamp::default());
    assert!(!read(Some(&m), &mut s1));
    assert_ne!(s1.valid, 0);
    assert_eq!(s1.exists, 0);
    assert!(!changed(&m, &s1, Some(&mut s2)));
    assert!(equal(&s1, &s2));

    // Creating the file flips exists from FALSE to TRUE
    set_contents(&missing, "hi");
    assert!(changed(&m, &s1, Some(&mut s2)));
    assert_ne!(s2.exists, 0);

    std::fs::remove_file(&missing).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn size_mtime_and_removal() {
    let dir = tmp_dir("editor-stamp-XXXXXX");
    let path = dir.join("doc.txt");
    let p = c(&path);
    set_contents(&path, "hello");

    let (mut base, mut cur) = (EditorStamp::default(), EditorStamp::default());
    assert!(read(Some(&p), &mut base));
    assert_ne!(base.valid, 0);
    assert_ne!(base.exists, 0);
    assert_eq!(base.file.size, 5);
    assert!(!changed(&p, &base, Some(&mut cur)));
    assert!(equal(&base, &cur));

    // Size change
    set_contents(&path, "hello world");
    assert!(changed(&p, &base, Some(&mut cur)));
    assert_eq!(cur.file.size, 11);
    base = cur;

    // Same size, explicit mtime bump
    let base_sec = base.file.mtime_ns / 1_000_000_000;
    let tb = libc::utimbuf { actime: (base_sec + 5) as libc::time_t, modtime: (base_sec + 5) as libc::time_t };
    // SAFETY: a C string and a valid utimbuf
    assert_eq!(unsafe { libc::utime(p.as_ptr(), &tb) }, 0);
    assert!(changed(&p, &base, Some(&mut cur)));
    base = cur;
    assert!(!changed(&p, &base, None));

    // Removal
    std::fs::remove_file(&path).unwrap();
    assert!(changed(&p, &base, Some(&mut cur)));
    assert_ne!(cur.valid, 0);
    assert_eq!(cur.exists, 0);

    std::fs::remove_dir(&dir).unwrap();
}

#[cfg(not(windows))]
fn atomic_replace_inode() {
    let dir = tmp_dir("editor-stamp-XXXXXX");
    let path = dir.join("a.txt");
    let tmp = dir.join("a.tmp");
    let p = c(&path);
    set_contents(&path, "same!");

    let (mut base, mut cur) = (EditorStamp::default(), EditorStamp::default());
    assert!(read(Some(&p), &mut base));

    // Write a brand new file of the exact same size and rename over target
    set_contents(&tmp, "diff!");
    std::fs::rename(&tmp, &path).unwrap();
    assert!(changed(&p, &base, Some(&mut cur)));
    assert_ne!(cur.file.inode, base.file.inode);

    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}
