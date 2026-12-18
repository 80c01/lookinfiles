//! git_lib: work trees opened, patch lines printed as git prints them,
//! git's default date format.

use crate::support::{cstr, tmp_dir, Suite};
use lookin::git::git_lib::{git_lib_open, git_lib_patch_text, git_lib_ready, git_lib_signature_date, GitRepo};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "git_lib",
    display: false,
    cases: &[("patch_line", patch_line), ("signature_date", signature_date), ("open", open)],
    ..Suite::BASE
};

// libgit2 (git2/diff.h)
const GIT_DIFF_LINE_ADDITION: u8 = b'+';
const GIT_DIFF_LINE_DELETION: u8 = b'-';
const GIT_DIFF_LINE_DEL_EOFNL: u8 = b'<';
const GIT_DIFF_LINE_FILE_HDR: u8 = b'F';
const GIT_DIFF_LINE_HUNK_HDR: u8 = b'H';

extern "C" {
    fn git_repository_init(out: *mut *mut c_void, path: *const c_char, is_bare: c_uint) -> c_int;
    fn git_repository_free(repo: *mut c_void);
}

/// The sizes of the delta's files: both 0, no content
#[derive(Default)]
struct Delta {
    old_size: u64,
    new_size: u64,
}

fn print(out: &mut Vec<u8>, delta: &Delta, origin: u8, content: &str) {
    git_lib_patch_text(out, origin, content.as_bytes(), delta.old_size == 0 && delta.new_size == 0);
}

fn patch_line() {
    let mut delta = Delta::default();
    let mut out = Vec::new();
    let out = &mut out;
    // Empty on both sides: no "---" / "+++", up to the first empty row
    print(out, &delta, GIT_DIFF_LINE_FILE_HDR, "diff --git a/e b/e\nnew file mode 100644\n--- /dev/null\n+++ b/e\n+++x\n\nafter\n");
    delta.new_size = 3;
    print(out, &delta, GIT_DIFF_LINE_FILE_HDR, "--- a/f\n+++ b/f\n");
    print(out, &delta, GIT_DIFF_LINE_HUNK_HDR, "@@ -1 +1 @@ \t\r\n");
    print(out, &delta, GIT_DIFF_LINE_DELETION, "old\n");
    print(out, &delta, GIT_DIFF_LINE_ADDITION, "new\n");
    print(out, &delta, GIT_DIFF_LINE_DEL_EOFNL, "\n\\ No newline at end of file\n");
    assert_eq!(
        std::str::from_utf8(out).unwrap(),
        "diff --git a/e b/e\nnew file mode 100644\n+++x\n\
--- a/f\n+++ b/f\n\
@@ -1 +1 @@\n\
-old\n+new\n\
\n\\ No newline at end of file\n"
    );
}

fn date(time: i64, offset: c_int) -> String {
    git_lib_signature_date(time, offset)
}

fn signature_date() {
    assert_eq!(date(1793883792, 60), "Thu Nov 5 14:03:12 2026 +0100");
    assert_eq!(date(0, -330), "Wed Dec 31 18:30:00 1969 -0530");
    assert_eq!(date(0, 0), "Thu Jan 1 00:00:00 1970 +0000");
    assert_eq!(date(i64::MAX, 0), "");
}

fn lib_open(path: &std::path::Path) -> Option<GitRepo> {
    git_lib_open(path.to_str().unwrap().as_bytes())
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
    assert!(lib_open(&work).is_some()); // freed when dropped
    assert!(lib_open(&sub).is_none()); // no search upwards
    assert!(lib_open(&bare).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
