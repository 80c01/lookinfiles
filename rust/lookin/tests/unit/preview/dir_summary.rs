//! dir_summary: directory overview totals, sorting, relative dates and
//! column padding.

use crate::support::Suite;
use lookin::preview::dir_summary::*;
use std::ffi::{c_int, c_long, CString};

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

use lookin::preview::dir_summary::DIR_SUMMARY_SCAN_LIMIT;
// DirSummarySort (preview/dir_summary.rs)
use lookin::preview::dir_summary::{DIR_SUMMARY_SORT_DATE, DIR_SUMMARY_SORT_EXT, DIR_SUMMARY_SORT_NAME,
                                   DIR_SUMMARY_SORT_SIZE};

type Ds = DirSummary;

fn new() -> Ds {
    DirSummary::default()
}

fn free(s: Ds) {
    drop(s);
}

fn add(s: &mut Ds, name: &str, is_dir: bool, size: u64, mtime: i64) -> bool {
    s.add(name.as_bytes(), is_dir, size, mtime)
}

fn d(s: &Ds) -> &DirSummary {
    s
}

fn entries(s: &Ds) -> &[DirSummaryEntry] {
    &s.entries
}

fn st(p: &Option<CString>) -> Option<&str> {
    p.as_deref().map(|p| p.to_str().unwrap())
}

fn name_at(s: &Ds, i: usize) -> Option<&str> {
    entries(&s)[i].name.to_str().ok()
}

fn totals() {
    let mut s = new();
    add(&mut s, "src", true, 4096, 100);
    add(&mut s, "a.c", false, 1000, 300);
    add(&mut s, "b.h", false, 24, 200);
    assert_eq!(d(&s).n_dirs, 1);
    assert_eq!(d(&s).n_files, 2);
    assert_eq!(d(&s).total_size, 1024); // directory sizes are not counted
    assert_eq!(d(&s).newest_mtime, 300);
    assert!(!d(&s).truncated);
    assert_eq!(entries(&s)[0].size, 0);
    free(s);
}

fn limit() {
    let mut s = new();
    for _ in 0..DIR_SUMMARY_SCAN_LIMIT {
        assert!(add(&mut s, "f", false, 1, 1));
    }
    assert!(!d(&s).truncated);
    assert!(!add(&mut s, "extra", false, 1, 1));
    assert!(d(&s).truncated);
    assert_eq!(entries(&s).len(), DIR_SUMMARY_SCAN_LIMIT as usize);
    free(s);
}

fn sample() -> Ds {
    let mut s = new();
    add(&mut s, "b.txt", false, 10, 50);
    add(&mut s, "zdir", true, 0, 10);
    add(&mut s, "a.md", false, 300, 20);
    add(&mut s, "adir", true, 0, 90);
    add(&mut s, "c.c", false, 20, 80);
    s
}

fn sort_by(s: &mut Ds, how: c_int) {
    s.sort(how);
}

fn sort() {
    let mut s = sample();
    sort_by(&mut s, DIR_SUMMARY_SORT_NAME);
    assert_eq!(name_at(&s, 0), Some("adir"));
    assert_eq!(name_at(&s, 1), Some("zdir"));
    assert_eq!(name_at(&s, 2), Some("a.md"));
    assert_eq!(name_at(&s, 4), Some("c.c"));

    sort_by(&mut s, DIR_SUMMARY_SORT_DATE);
    assert_eq!(name_at(&s, 0), Some("adir")); // directories stay first
    assert_eq!(name_at(&s, 2), Some("c.c"));
    assert_eq!(name_at(&s, 4), Some("a.md"));

    sort_by(&mut s, DIR_SUMMARY_SORT_SIZE);
    assert_eq!(name_at(&s, 2), Some("a.md"));
    assert_eq!(name_at(&s, 4), Some("b.txt"));

    sort_by(&mut s, DIR_SUMMARY_SORT_EXT);
    assert_eq!(name_at(&s, 2), Some("c.c"));
    assert_eq!(name_at(&s, 3), Some("a.md"));
    assert_eq!(name_at(&s, 4), Some("b.txt"));
    free(s);
}

fn format_age(mtime: i64, now: i64) -> String {
    String::from_utf8(dir_summary_format_age(mtime, now)).unwrap()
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
    String::from_utf8(dir_summary_pad(text.unwrap_or_default().as_bytes(), width, right)).unwrap()
}

fn pad() {
    assert_eq!(pad_of(Some("ab"), 4, false), "ab  ");
    assert_eq!(pad_of(Some("ab"), 4, true), "  ab");
    assert_eq!(pad_of(Some("abcdef"), 4, false), "abc…");
    assert_eq!(pad_of(Some("éèàù"), 4, false), "éèàù"); // counts characters, not bytes
    assert_eq!(pad_of(None, 2, false), "  ");
}

fn rank(name: &str) -> c_int {
    dir_summary_readme_rank(Some(name.as_bytes()))
}

fn readme() {
    assert_eq!(rank("readme.MD"), 4);
    assert_eq!(rank("README.org"), 3);
    assert_eq!(rank("README.rst"), 0);
    assert_eq!(rank("notes.md"), 0);

    let mut s = new();
    add(&mut s, "README.txt", false, 1, 1);
    assert_eq!(st(&d(&s).readme), Some("README.txt"));
    add(&mut s, "README.md", false, 1, 1);
    add(&mut s, "README.org", false, 1, 1);
    add(&mut s, "README", true, 0, 1); // a directory is not a README
    assert_eq!(st(&d(&s).readme), Some("README.md"));
    free(s);

    let mut s = new();
    add(&mut s, "main.c", false, 1, 1);
    assert_eq!(st(&d(&s).readme), None);
    free(s);
}

fn badge(c: &str) -> String {
    format!("<span foreground=\"#e2c08d\" weight=\"bold\">{c}</span>")
}

fn git_letter(b: Option<&str>) -> u8 {
    dir_summary_git_letter(b.map(str::as_bytes))
}

fn count_git(statuses: &[(&[u8], &[u8])], dir: &str) -> DirGitCounts {
    dir_summary_count_git(statuses, dir.as_bytes())
}

fn git() {
    assert_eq!(git_letter(Some(&badge("M"))), b'M');
    assert_eq!(git_letter(Some(&badge("!"))), b'!');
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
    let values: Vec<String> = rows.iter().map(|r| badge(r.1)).collect();
    let st: Vec<(&[u8], &[u8])> = rows.iter().zip(&values).map(|(r, v)| (r.0.as_bytes(), v.as_bytes())).collect();

    let c = count_git(&st, "/r/docs");
    assert_eq!(c.modified, 1);
    assert_eq!(c.untracked, 2);
    assert_eq!(c.deleted, 1);
    assert_eq!(c.added, 0);

    let c = count_git(&st, "/r/");
    assert_eq!(c.modified, 2);
    assert_eq!(c.added, 1);

    let c = count_git(&[], "/r");
    assert_eq!(c.modified, 0);
}

fn kinds_line(s: &Ds) -> Option<String> {
    s.kinds_line().map(|l| String::from_utf8(l).unwrap())
}

fn kinds() {
    let mut s = new();
    add(&mut s, "main.c", false, 1, 1);
    add(&mut s, "docs", true, 0, 1);
    assert_eq!(kinds_line(&s), None); // only "other": no line

    add(&mut s, "README.md", false, 1, 1);
    add(&mut s, "guide.pdf", false, 1, 1);
    add(&mut s, "logo.png", false, 1, 1);
    add(&mut s, "song.mp3", false, 1, 1);
    assert_eq!(kinds_line(&s).as_deref(), Some("2 documents · 1 image · 1 audio file · 1 other"));
    free(s);
}

fn eq(a: Option<&Ds>, b: Option<&Ds>) -> bool {
    dir_summary_equal(a, b)
}

/// Equal summaries list the same entries in the same order
fn equal() {
    let mut a = new();
    let mut b = new();
    assert!(eq(Some(&a), Some(&b)));
    add(&mut a, "x.txt", false, 10, 100);
    assert!(!eq(Some(&a), Some(&b)));
    add(&mut b, "x.txt", false, 10, 100);
    assert!(eq(Some(&a), Some(&b)));
    let mut c = new();
    add(&mut c, "x.txt", false, 11, 100); // grew
    assert!(!eq(Some(&a), Some(&c)));
    assert!(!eq(Some(&a), None));
    assert!(eq(None, None));
    free(a);
    free(b);
    free(c);
}
