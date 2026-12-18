//! git_lib: work trees opened, patch lines printed as git prints them,
//! git's default date format.

use crate::support::{cstr, owned, tmp_dir, Suite};
use glib::ffi::{g_string_free, g_string_new, GString};
use lookin::git::git_lib::{git_lib_open, git_lib_patch_line, git_lib_ready, git_lib_signature_date};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "git_lib",
    display: false,
    cases: &[("patch_line", patch_line), ("signature_date", signature_date), ("open", open)],
    ..Suite::BASE
};

// libgit2 (git2/diff.h, git2/types.h)
const GIT_DIFF_LINE_ADDITION: c_char = b'+' as c_char;
const GIT_DIFF_LINE_DELETION: c_char = b'-' as c_char;
const GIT_DIFF_LINE_DEL_EOFNL: c_char = b'<' as c_char;
const GIT_DIFF_LINE_FILE_HDR: c_char = b'F' as c_char;
const GIT_DIFF_LINE_HUNK_HDR: c_char = b'H' as c_char;

/// git_diff_file
#[repr(C)]
#[derive(Default)]
struct DiffFile {
    id: [u8; 20],
    path: usize,
    size: u64,
    flags: u32,
    mode: u16,
    id_abbrev: u16,
}

/// git_diff_delta
#[repr(C)]
#[derive(Default)]
struct DiffDelta {
    status: c_int,
    flags: u32,
    similarity: u16,
    nfiles: u16,
    old_file: DiffFile,
    new_file: DiffFile,
}

/// git_diff_line
#[repr(C)]
struct DiffLine {
    origin: c_char,
    old_lineno: c_int,
    new_lineno: c_int,
    num_lines: c_int,
    content_len: usize,
    content_offset: i64,
    content: *const c_char,
}

/// git_time
#[repr(C)]
struct GitTime {
    time: i64,
    offset: c_int,
    sign: c_char,
}

extern "C" {
    fn git_repository_init(out: *mut *mut c_void, path: *const c_char, is_bare: c_uint) -> c_int;
    fn git_repository_free(repo: *mut c_void);
}

fn print(out: *mut GString, delta: &DiffDelta, origin: c_char, content: &str) {
    let line = DiffLine {
        origin,
        old_lineno: 0,
        new_lineno: 0,
        num_lines: 0,
        content_len: content.len(),
        content_offset: 0,
        content: content.as_ptr().cast(),
    };
    // SAFETY: a delta and a line laid out as libgit2's, out a GString
    let r = unsafe { git_lib_patch_line((delta as *const DiffDelta).cast(), null(), (&line as *const DiffLine).cast(), out.cast()) };
    assert_eq!(r, 0);
}

fn patch_line() {
    let mut delta = DiffDelta::default();
    // SAFETY: a new GString, freed at the end
    let out = unsafe { g_string_new(null()) };
    // Empty on both sides: no "---" / "+++", up to the first empty row
    print(out, &delta, GIT_DIFF_LINE_FILE_HDR, "diff --git a/e b/e\nnew file mode 100644\n--- /dev/null\n+++ b/e\n+++x\n\nafter\n");
    delta.new_file.size = 3;
    print(out, &delta, GIT_DIFF_LINE_FILE_HDR, "--- a/f\n+++ b/f\n");
    print(out, &delta, GIT_DIFF_LINE_HUNK_HDR, "@@ -1 +1 @@ \t\r\n");
    print(out, &delta, GIT_DIFF_LINE_DELETION, "old\n");
    print(out, &delta, GIT_DIFF_LINE_ADDITION, "new\n");
    print(out, &delta, GIT_DIFF_LINE_DEL_EOFNL, "\n\\ No newline at end of file\n");
    // SAFETY: out is a GString with a NUL-terminated text
    unsafe {
        assert_eq!(
            CStr::from_ptr((*out).str).to_str().unwrap(),
            "diff --git a/e b/e\nnew file mode 100644\n+++x\n\
--- a/f\n+++ b/f\n\
@@ -1 +1 @@\n\
-old\n+new\n\
\n\\ No newline at end of file\n"
        );
        g_string_free(out, 1);
    }
}

fn date(time: i64, offset: c_int) -> String {
    let when = GitTime { time, offset, sign: if offset < 0 { b'-' } else { b'+' } as c_char };
    // SAFETY: a git_time; the result is handed over
    unsafe { owned(git_lib_signature_date((&when as *const GitTime).cast())) }.unwrap()
}

fn signature_date() {
    assert_eq!(date(1793883792, 60), "Thu Nov 5 14:03:12 2026 +0100");
    assert_eq!(date(0, -330), "Wed Dec 31 18:30:00 1969 -0530");
    assert_eq!(date(0, 0), "Thu Jan 1 00:00:00 1970 +0000");
    assert_eq!(date(i64::MAX, 0), "");
}

fn lib_open(path: Option<&std::path::Path>) -> *mut c_void {
    let p = path.map(|p| cstr(p.to_str().unwrap()));
    // SAFETY: NULL or a C string
    unsafe { git_lib_open(p.as_ref().map_or(null(), |p| p.as_ptr())) }
}

fn open() {
    let dir = tmp_dir("git_lib_test_XXXXXX");
    let work = dir.join("work");
    let bare = dir.join("bare.git");
    let sub = work.join("sub");
    git_lib_ready();
    let (work_c, bare_c) = (cstr(work.to_str().unwrap()), cstr(bare.to_str().unwrap()));
    // SAFETY: libgit2 is ready; valid paths
    unsafe {
        let mut r = null_mut();
        assert_eq!(git_repository_init(&mut r, work_c.as_ptr(), 0), 0);
        git_repository_free(r);
        assert_eq!(git_repository_init(&mut r, bare_c.as_ptr(), 1), 0);
        git_repository_free(r);
    }
    std::fs::create_dir(&sub).unwrap();
    let r = lib_open(Some(&work));
    assert!(!r.is_null());
    // SAFETY: the repository opened
    unsafe { git_repository_free(r) };
    assert!(lib_open(Some(&sub)).is_null()); // no search upwards
    assert!(lib_open(Some(&bare)).is_null());
    assert!(lib_open(None).is_null());
    let _ = std::fs::remove_dir_all(&dir);
}
