//! git_stats: the counting, then the reading of a repository made with
//! libgit2 (no git program needed).

use crate::support::{borrowed, cstr, tmp_dir, Suite};
use lookin::git::git_stats::*;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "git_stats",
    display: false,
    cases: &[("days", days), ("add", add), ("months_backwards", months_backwards), ("read", read)],
    ..Suite::BASE
};

/// 2026-11-16 was a Monday
const MON_2026_11_16_UTC: i64 = 1794787200;

// libgit2 (git2.h); a git_oid in a buffer large enough for any hash
type Oid = [u8; 64];
extern "C" {
    fn git_libgit2_init() -> c_int;
    fn git_libgit2_shutdown() -> c_int;
    fn git_repository_init(out: *mut *mut c_void, path: *const c_char, is_bare: c_uint) -> c_int;
    fn git_repository_free(repo: *mut c_void);
    fn git_repository_index(out: *mut *mut c_void, repo: *mut c_void) -> c_int;
    fn git_index_write_tree(out: *mut Oid, index: *mut c_void) -> c_int;
    fn git_index_free(index: *mut c_void);
    fn git_tree_lookup(out: *mut *mut c_void, repo: *mut c_void, id: *const Oid) -> c_int;
    fn git_tree_free(tree: *mut c_void);
    fn git_signature_new(out: *mut *mut c_void, name: *const c_char, email: *const c_char, time: i64, offset: c_int) -> c_int;
    fn git_signature_free(sig: *mut c_void);
    fn git_revparse_single(out: *mut *mut c_void, repo: *mut c_void, spec: *const c_char) -> c_int;
    fn git_object_free(obj: *mut c_void);
    #[allow(clippy::too_many_arguments)]
    fn git_commit_create(
        id: *mut Oid,
        repo: *mut c_void,
        update_ref: *const c_char,
        author: *const c_void,
        committer: *const c_void,
        encoding: *const c_char,
        message: *const c_char,
        tree: *const c_void,
        parent_count: usize,
        parents: *const *const c_void,
    ) -> c_int;
}

fn add_one(s: *mut GitStats, time: i64, offset: c_int, who: &str) {
    let w = cstr(who);
    // SAFETY: live statistics, a C string
    unsafe { git_stats_add(s, time, offset, w.as_ptr()) };
}

fn days() {
    assert_eq!(git_stats_day_of(0, 0), 0);
    assert_eq!(git_stats_day_of(86399, 0), 0);
    assert_eq!(git_stats_day_of(-1, 0), -1);
    // 23:30 UTC is the next day one hour east
    assert_eq!(git_stats_day_of(86400 - 1800, 60), 1);
    assert_eq!(git_stats_weekday(0), 3); // Thursday
    assert_eq!(git_stats_weekday(-1), 2);
    assert_eq!(git_stats_weekday(git_stats_day_of(MON_2026_11_16_UTC, 0)), 0);
}

/// Month i of the statistics (g_array_index(months, guint, i))
fn month(s: *const GitStats, i: usize) -> c_uint {
    // SAFETY: i < len of the months of live statistics
    unsafe { *((*(*s).months).data as *const c_uint).add(i) }
}

fn add() {
    let s = git_stats_new();
    // Monday 09:00 UTC, by Ada; the same moment is 10:00 in UTC+1
    add_one(s, MON_2026_11_16_UTC + 9 * 3600, 0, "Ada");
    add_one(s, MON_2026_11_16_UTC + 9 * 3600, 60, "Ada");
    // Sunday 2026-09-06 23:00 UTC by Bob: Monday 01:00 two hours east
    let sunday = MON_2026_11_16_UTC - 71 * 86400 + 23 * 3600;
    add_one(s, sunday, 0, "Bob");
    add_one(s, sunday, 120, "Bob");
    add_one(s, sunday, 0, "Bob");
    // SAFETY: live statistics, freed at the end
    unsafe {
        git_stats_finish(s);
        let st = &*s;
        assert_eq!(st.commits, 5);
        assert_eq!(st.first, sunday);
        assert_eq!(st.last, MON_2026_11_16_UTC + 9 * 3600);
        assert_eq!(st.punch[0][9], 1);
        assert_eq!(st.punch[0][10], 1);
        assert_eq!(st.punch[6][23], 2);
        assert_eq!(st.punch[0][1], 1);
        // Months: September to November 2026, October empty
        assert_eq!(st.first_month, 2026 * 12 + 8);
        assert_eq!((*st.months).len, 3);
        assert_eq!(month(s, 0), 3);
        assert_eq!(month(s, 1), 0);
        assert_eq!(month(s, 2), 2);
        let monday = git_stats_day_of(MON_2026_11_16_UTC, 0);
        assert_eq!(git_stats_on_day(s, monday), 2);
        assert_eq!(git_stats_on_day(s, monday + 1), 0);
        // Bob first: more commits
        assert_eq!((*st.authors).len, 2);
        let bob = &*(*(*st.authors).pdata as *const GitAuthorStats);
        assert_eq!(borrowed(bob.name), Some("Bob"));
        assert_eq!(bob.commits, 3);
        let ada = &*(*(*st.authors).pdata.add(1) as *const GitAuthorStats);
        assert_eq!(ada.commits, 2);
        git_stats_free(s);
    }
}

/// A month before the first one counted grows the array at its start
fn months_backwards() {
    let s = git_stats_new();
    add_one(s, MON_2026_11_16_UTC, 0, "a");
    add_one(s, MON_2026_11_16_UTC - 365 * 86400, 0, "a"); // 2025-11
    // SAFETY: live statistics, freed at the end
    unsafe {
        assert_eq!((*s).first_month, 2025 * 12 + 10);
        assert_eq!((*(*s).months).len, 13);
        assert_eq!(month(s, 0), 1);
        assert_eq!(month(s, 12), 1);
        git_stats_free(s);
    }
}

/// Commit the (empty) index on HEAD by name at time
fn commit(repo: *mut c_void, name: &str, time: i64) {
    let n = cstr(name);
    // SAFETY: a repository; every object made is freed
    unsafe {
        let (mut index, mut tree, mut sig, mut parent) = (null_mut(), null_mut(), null_mut(), null_mut());
        let (mut tree_id, mut id): (Oid, Oid) = ([0; 64], [0; 64]);
        assert_eq!(git_repository_index(&mut index, repo), 0);
        assert_eq!(git_index_write_tree(&mut tree_id, index), 0);
        assert_eq!(git_tree_lookup(&mut tree, repo, &tree_id), 0);
        assert_eq!(git_signature_new(&mut sig, n.as_ptr(), c"x@example.org".as_ptr(), time, 0), 0);
        let count = if git_revparse_single(&mut parent, repo, c"HEAD".as_ptr()) == 0 { 1 } else { 0 };
        let parents = [parent as *const c_void];
        assert_eq!(git_commit_create(&mut id, repo, c"HEAD".as_ptr(), sig, sig, null(), c"c".as_ptr(), tree, count, parents.as_ptr()), 0);
        git_object_free(parent);
        git_signature_free(sig);
        git_tree_free(tree);
        git_index_free(index);
    }
}

fn read_stats(dir: &std::path::Path, cancel: *mut c_void) -> *mut GitStats {
    let d = cstr(dir.to_str().unwrap());
    // SAFETY: a C string, cancel NULL or a cancellable
    unsafe { git_stats_read(d.as_ptr(), cancel) }
}

fn read() {
    // SAFETY: plain libgit2 call
    unsafe { git_libgit2_init() };
    let dir = tmp_dir("git_stats_test_XXXXXX");
    let d = cstr(dir.to_str().unwrap());
    let mut repo = null_mut();
    // SAFETY: libgit2 initialized; the statistics and repository are freed
    unsafe {
        assert_eq!(git_repository_init(&mut repo, d.as_ptr(), 0), 0);
        let empty = read_stats(&dir, null_mut());
        assert!(!empty.is_null());
        assert_eq!((*empty).commits, 0);
        git_stats_free(empty);
        commit(repo, "Ada", MON_2026_11_16_UTC + 3600);
        commit(repo, "Bob", MON_2026_11_16_UTC + 7200);
        commit(repo, "Ada", MON_2026_11_16_UTC + 10800);
        let s = read_stats(&dir, null_mut());
        assert!(!s.is_null());
        assert_eq!((*s).commits, 3);
        assert_eq!((*s).punch[0][1], 1);
        assert_eq!((*s).punch[0][3], 1);
        assert_eq!(borrowed((*(*(*(*s).authors).pdata as *const GitAuthorStats)).name), Some("Ada"));
        git_stats_free(s);
        let cancel = gtk4::gio::ffi::g_cancellable_new();
        gtk4::gio::ffi::g_cancellable_cancel(cancel);
        assert!(read_stats(&dir, cancel.cast()).is_null());
        glib::gobject_ffi::g_object_unref(cancel.cast());
        git_repository_free(repo);
    }
    let plain = tmp_dir("git_stats_plain_XXXXXX");
    assert!(read_stats(&plain, null_mut()).is_null());
    let _ = std::fs::remove_dir_all(&plain);
    let _ = std::fs::remove_dir_all(&dir);
    // SAFETY: plain libgit2 call
    unsafe { git_libgit2_shutdown() };
}
