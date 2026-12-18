//! dir_summary: directory overview totals, sorting, relative dates and
//! column padding.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::glib::array_items;
use lookin::preview::dir_summary::*;
use std::ffi::{c_char, c_int, c_long};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "dir_summary",
    display: false,
    cases: &[
        ("totals", totals),
        ("limit", limit),
        ("sort", sort),
        ("age", age),
        ("pad", pad),
        ("readme", readme),
        ("git", git),
        ("kinds", kinds),
        ("equal", equal),
    ],
    ..Suite::BASE
};

/// DIR_SUMMARY_SCAN_LIMIT (src/preview/dir_summary.h)
const DIR_SUMMARY_SCAN_LIMIT: u32 = 5000;
// DirSummarySort (src/preview/dir_summary.h)
const DIR_SUMMARY_SORT_NAME: c_int = 0;
const DIR_SUMMARY_SORT_DATE: c_int = 1;
const DIR_SUMMARY_SORT_SIZE: c_int = 2;
const DIR_SUMMARY_SORT_EXT: c_int = 3;

type Ds = *mut DirSummary;

fn new() -> Ds {
    dir_summary_new()
}

fn free(s: Ds) {
    // SAFETY: a summary of dir_summary_new()
    unsafe { dir_summary_free(s) };
}

fn add(s: Ds, name: &str, is_dir: bool, size: u64, mtime: i64) -> bool {
    let n = cstr(name);
    // SAFETY: a live summary, a C string
    unsafe { dir_summary_add(s, n.as_ptr(), is_dir.into(), size, mtime) != 0 }
}

fn d(s: Ds) -> &'static DirSummary {
    // SAFETY: a live summary, read while it lives
    unsafe { &*s }
}

fn entries(s: Ds) -> &'static [DirSummaryEntry] {
    // SAFETY: the GArray of DirSummaryEntry of a live summary
    unsafe { array_items(d(s).entries) }
}

fn st(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of a live summary
    unsafe { borrowed(p) }
}

fn name_at(s: Ds, i: usize) -> Option<&'static str> {
    st(entries(s)[i].name)
}

fn totals() {
    let s = new();
    add(s, "src", true, 4096, 100);
    add(s, "a.c", false, 1000, 300);
    add(s, "b.h", false, 24, 200);
    assert_eq!(d(s).n_dirs, 1);
    assert_eq!(d(s).n_files, 2);
    assert_eq!(d(s).total_size, 1024); // directory sizes are not counted
    assert_eq!(d(s).newest_mtime, 300);
    assert!(d(s).truncated == 0);
    assert_eq!(entries(s)[0].size, 0);
    free(s);
}

fn limit() {
    let s = new();
    for _ in 0..DIR_SUMMARY_SCAN_LIMIT {
        assert!(add(s, "f", false, 1, 1));
    }
    assert!(d(s).truncated == 0);
    assert!(!add(s, "extra", false, 1, 1));
    assert!(d(s).truncated != 0);
    assert_eq!(entries(s).len(), DIR_SUMMARY_SCAN_LIMIT as usize);
    free(s);
}

fn sample() -> Ds {
    let s = new();
    add(s, "b.txt", false, 10, 50);
    add(s, "zdir", true, 0, 10);
    add(s, "a.md", false, 300, 20);
    add(s, "adir", true, 0, 90);
    add(s, "c.c", false, 20, 80);
    s
}

fn sort_by(s: Ds, how: c_int) {
    // SAFETY: a live summary
    unsafe { dir_summary_sort(s, how) };
}

fn sort() {
    let s = sample();
    sort_by(s, DIR_SUMMARY_SORT_NAME);
    assert_eq!(name_at(s, 0), Some("adir"));
    assert_eq!(name_at(s, 1), Some("zdir"));
    assert_eq!(name_at(s, 2), Some("a.md"));
    assert_eq!(name_at(s, 4), Some("c.c"));

    sort_by(s, DIR_SUMMARY_SORT_DATE);
    assert_eq!(name_at(s, 0), Some("adir")); // directories stay first
    assert_eq!(name_at(s, 2), Some("c.c"));
    assert_eq!(name_at(s, 4), Some("a.md"));

    sort_by(s, DIR_SUMMARY_SORT_SIZE);
    assert_eq!(name_at(s, 2), Some("a.md"));
    assert_eq!(name_at(s, 4), Some("b.txt"));

    sort_by(s, DIR_SUMMARY_SORT_EXT);
    assert_eq!(name_at(s, 2), Some("c.c"));
    assert_eq!(name_at(s, 3), Some("a.md"));
    assert_eq!(name_at(s, 4), Some("b.txt"));
    free(s);
}

fn format_age(mtime: i64, now: i64) -> String {
    // SAFETY: a g_malloc'd string
    unsafe { owned(dir_summary_format_age(mtime, now)) }.unwrap()
}

fn check_age(delta: i64, expected: &str) {
    let now = 2000000000;
    assert_eq!(format_age(now - delta, now), expected);
}

fn age() {
    check_age(5, "just now");
    check_age(-30, "just now");
    check_age(5 * 60, "5 min ago");
    check_age(3 * 3600 + 10, "3 h ago");
    check_age(30 * 3600, "yesterday");
    check_age(4 * 86400, "4 days ago");
    assert_eq!(format_age(0, 1000), "");
    let date = format_age(1000000000, 2000000000);
    assert_eq!(date.len(), 10); // YYYY-MM-DD
    assert!(date.starts_with("2001-09-"));
}

fn pad_of(text: Option<&str>, width: c_long, right: bool) -> String {
    let t = text.map(cstr);
    // SAFETY: NULL or a C string; the result is g_malloc'd
    unsafe { owned(dir_summary_pad(t.as_ref().map_or(null(), |t| t.as_ptr()), width, right.into())) }.unwrap()
}

fn pad() {
    assert_eq!(pad_of(Some("ab"), 4, false), "ab  ");
    assert_eq!(pad_of(Some("ab"), 4, true), "  ab");
    assert_eq!(pad_of(Some("abcdef"), 4, false), "abc…");
    assert_eq!(pad_of(Some("éèàù"), 4, false), "éèàù"); // counts characters, not bytes
    assert_eq!(pad_of(None, 2, false), "  ");
}

fn rank(name: &str) -> c_int {
    let n = cstr(name);
    // SAFETY: a C string
    unsafe { dir_summary_readme_rank(n.as_ptr()) }
}

fn readme() {
    assert_eq!(rank("readme.MD"), 4);
    assert_eq!(rank("README.org"), 3);
    assert_eq!(rank("README.rst"), 0);
    assert_eq!(rank("notes.md"), 0);

    let s = new();
    add(s, "README.txt", false, 1, 1);
    assert_eq!(st(d(s).readme), Some("README.txt"));
    add(s, "README.md", false, 1, 1);
    add(s, "README.org", false, 1, 1);
    add(s, "README", true, 0, 1); // a directory is not a README
    assert_eq!(st(d(s).readme), Some("README.md"));
    free(s);

    let s = new();
    add(s, "main.c", false, 1, 1);
    assert_eq!(st(d(s).readme), None);
    free(s);
}

fn badge(c: &str) -> String {
    format!("<span foreground=\"#e2c08d\" weight=\"bold\">{c}</span>")
}

fn git_letter(b: Option<&str>) -> c_char {
    let c = b.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { dir_summary_git_letter(c.as_ref().map_or(null(), |c| c.as_ptr())) }
}

fn count_git(statuses: *mut glib::ffi::GHashTable, dir: &str) -> DirGitCounts {
    let d = cstr(dir);
    let mut c = DirGitCounts { modified: 9, added: 9, untracked: 9, deleted: 9, renamed: 9, conflicts: 9 };
    // SAFETY: NULL or a table of path to badge, a C string, counts to fill
    unsafe { dir_summary_count_git(statuses.cast(), d.as_ptr(), &mut c) };
    c
}

fn git() {
    assert_eq!(git_letter(Some(&badge("M"))), b'M' as c_char);
    assert_eq!(git_letter(Some(&badge("!"))), b'!' as c_char);
    assert_eq!(git_letter(Some("")), 0);
    assert_eq!(git_letter(None), 0);

    let rows = [
        ("/r/docs", "M"), // rolled up
        ("/r/docs/a.md", "M"),
        ("/r/docs/sub", "U"), // rolled up
        ("/r/docs/sub/x", "U"),
        ("/r/docs/sub/y", "U"),
        ("/r/docs/old", "D"),
        ("/r/docs2/b", "M"), // sibling, not below
        ("/r/src/c.c", "A"),
    ];
    let keys: Vec<_> = rows.iter().map(|r| cstr(r.0)).collect();
    let values: Vec<_> = rows.iter().map(|r| cstr(&badge(r.1))).collect();
    // SAFETY: a table of the strings above, kept alive until it is destroyed
    let st = unsafe {
        let st = glib::ffi::g_hash_table_new(Some(glib::ffi::g_str_hash), Some(glib::ffi::g_str_equal));
        for (k, v) in keys.iter().zip(&values) {
            glib::ffi::g_hash_table_insert(st, k.as_ptr() as *mut _, v.as_ptr() as *mut _);
        }
        st
    };

    let c = count_git(st, "/r/docs");
    assert_eq!(c.modified, 1);
    assert_eq!(c.untracked, 2);
    assert_eq!(c.deleted, 1);
    assert_eq!(c.added, 0);

    let c = count_git(st, "/r/");
    assert_eq!(c.modified, 2);
    assert_eq!(c.added, 1);

    let c = count_git(null_mut(), "/r");
    assert_eq!(c.modified, 0);
    // SAFETY: the table made above
    unsafe { glib::ffi::g_hash_table_destroy(st) };
}

fn kinds_line(s: Ds) -> Option<String> {
    // SAFETY: a live summary; the line is NULL or g_malloc'd
    unsafe { owned(dir_summary_kinds_line(s)) }
}

fn kinds() {
    let s = new();
    add(s, "main.c", false, 1, 1);
    add(s, "docs", true, 0, 1);
    assert_eq!(kinds_line(s), None); // only "other": no line

    add(s, "README.md", false, 1, 1);
    add(s, "guide.pdf", false, 1, 1);
    add(s, "logo.png", false, 1, 1);
    add(s, "song.mp3", false, 1, 1);
    assert_eq!(kinds_line(s).as_deref(), Some("2 documents · 1 image · 1 audio file · 1 other"));
    free(s);
}

fn eq(a: Ds, b: Ds) -> bool {
    // SAFETY: live summaries or NULL
    unsafe { dir_summary_equal(a, b) != 0 }
}

/// Equal summaries list the same entries in the same order
fn equal() {
    let a = new();
    let b = new();
    assert!(eq(a, b));
    add(a, "x.txt", false, 10, 100);
    assert!(!eq(a, b));
    add(b, "x.txt", false, 10, 100);
    assert!(eq(a, b));
    let c = new();
    add(c, "x.txt", false, 11, 100); // grew
    assert!(!eq(a, c));
    assert!(!eq(a, null_mut()));
    assert!(eq(null_mut(), null_mut()));
    free(a);
    free(b);
    free(c);
}
