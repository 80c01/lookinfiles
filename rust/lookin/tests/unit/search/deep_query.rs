//! deep_query: the criteria of a deep search.

use crate::support::Suite;
use glib::DateTime;
use lookin::search::deep_query::*;
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "deep_query",
    display: false,
    cases: &[
        ("size", size_case),
        ("date", date_case),
        ("name", name),
        ("extensions", extensions),
        ("family", family),
        ("kind_size_date", kind_size_date),
        ("exclude", exclude),
        ("check", check_case),
    ],
    ..Suite::BASE
};

// DeepKind (search/deep_query.rs)
const DEEP_KIND_ANY: c_int = 0;
use lookin::search::deep_query::{DEEP_KIND_FILES, DEEP_KIND_FOLDERS};
// FileFamily (core/file_types.rs)
const FILE_FAMILY_IMAGES: c_int = 1;
const FILE_FAMILY_VIDEOS: c_int = 2;

fn size(text: &str, v: &mut i64) -> bool {
    match deep_query_parse_size(text.as_bytes()) {
        Some(size) => {
            *v = size;
            true
        }
        None => false,
    }
}

type Dt = DateTime;

/// A UTC time
fn utc(y: c_int, m: c_int, d: c_int, h: c_int, min: c_int) -> Dt {
    DateTime::new(&glib::TimeZone::utc(), y, m, d, h, min, 0.0).unwrap()
}

fn unix(t: &Dt) -> i64 {
    t.to_unix()
}

fn date(text: &str, now: &Dt, end_of_day: bool, v: &mut i64) -> bool {
    match deep_query_parse_date(text.as_bytes(), now, end_of_day) {
        Some(t) => {
            *v = t;
            true
        }
        None => false,
    }
}

fn new_query() -> DeepQuery {
    DeepQuery::default()
}

fn clear(q: &mut DeepQuery) {
    *q = DeepQuery::default();
}

fn dup(s: &str) -> Option<Vec<u8>> {
    Some(s.as_bytes().to_vec())
}

fn check(q: &DeepQuery) -> Option<String> {
    deep_query_check(q).map(|w| String::from_utf8(w).unwrap())
}

/// A compiled query
struct Filter(DeepFilter);

impl Filter {
    fn matches(&self, name: &str, is_dir: bool, size: u64, mtime: i64) -> bool {
        self.0.match_entry(name.as_bytes(), is_dir, size, mtime)
    }
    fn excluded(&self, rel: &str, is_dir: bool) -> bool {
        self.0.excluded(rel.as_bytes(), is_dir)
    }
    fn has_content(&self) -> bool {
        self.0.has_content()
    }
}

fn filter(q: &DeepQuery) -> Filter {
    Filter(DeepFilter::new(q).expect("a filter"))
}

fn m(q: &DeepQuery, name: &str, is_dir: bool, size: u64, mtime: i64) -> bool {
    filter(q).matches(name, is_dir, size, mtime)
}

fn size_case() {
    let mut v: i64 = 0;
    assert!(size("", &mut v));
    assert_eq!(v, -1);
    assert!(size("  ", &mut v));
    assert_eq!(v, -1);
    assert!(size("42", &mut v));
    assert_eq!(v, 42);
    assert!(size("500k", &mut v));
    assert_eq!(v, 500 * 1024);
    assert!(size("1.5 MB", &mut v));
    assert_eq!(v, 1536 * 1024);
    assert!(size("2G", &mut v));
    assert_eq!(v, 2147483648);
    assert!(size("3 KiB", &mut v));
    assert_eq!(v, 3072);
    assert!(size("10b", &mut v));
    assert_eq!(v, 10);
    assert!(!size("abc", &mut v));
    assert!(!size("10 x", &mut v));
    assert!(!size("-5", &mut v));
}

fn date_case() {
    let now = utc(2026, 11, 19, 15, 30);
    let base = unix(&now);
    let mut v: i64 = 1;
    assert!(date("", &now, false, &mut v));
    assert_eq!(v, 0);
    assert!(date("7d", &now, false, &mut v));
    assert_eq!(v, base - 7 * 86400);
    assert!(date("3 h", &now, false, &mut v));
    assert_eq!(v, base - 3 * 3600);
    assert!(date("30min", &now, false, &mut v));
    assert_eq!(v, base - 1800);
    assert!(date("2w", &now, false, &mut v));
    assert_eq!(v, base - 14 * 86400);
    // Months and years by the calendar
    let t = utc(2026, 5, 19, 15, 30);
    assert!(date("6m", &now, false, &mut v));
    assert_eq!(v, unix(&t));
    let t = utc(2025, 11, 19, 15, 30);
    assert!(date("1 year", &now, false, &mut v));
    assert_eq!(v, unix(&t));
    // Days: their start, or the start of the next one
    let day = utc(2026, 11, 1, 0, 0);
    let nov1 = unix(&day);
    assert!(date("2026-11-01", &now, false, &mut v));
    assert_eq!(v, nov1);
    assert!(date("2026-11-01", &now, true, &mut v));
    assert_eq!(v, nov1 + 86400);
    assert!(date("2026-11-01 14:30", &now, true, &mut v));
    assert_eq!(v, nov1 + 14 * 3600 + 1800);
    let today = base - (15 * 3600 + 1800);
    assert!(date("Today", &now, false, &mut v));
    assert_eq!(v, today);
    assert!(date("today", &now, true, &mut v));
    assert_eq!(v, today + 86400);
    assert!(date("yesterday", &now, false, &mut v));
    assert_eq!(v, today - 86400);
    assert!(date("yesterday", &now, true, &mut v));
    assert_eq!(v, today);
    assert!(!date("2026-13-01", &now, false, &mut v));
    assert!(!date("7 lightyears", &now, false, &mut v));
    assert!(!date("soon", &now, false, &mut v));
    assert!(!date("2026-11-01 25:00", &now, false, &mut v));
}

fn name() {
    let mut q = new_query();
    assert!(m(&q, "anything", false, 0, 0));
    assert!(m(&q, "folder", true, 0, 0));
    // A part of the name, any case
    q.name = dup("Report");
    assert!(m(&q, "2026-annual-report.pdf", false, 0, 0));
    assert!(m(&q, "REPORTS", true, 0, 0));
    assert!(!m(&q, "notes.txt", false, 0, 0));
    // A pattern of the whole name
    q.name = dup("img_????.JPG");
    assert!(m(&q, "IMG_0042.jpg", false, 0, 0));
    assert!(!m(&q, "IMG_42.jpg", false, 0, 0));
    assert!(!m(&q, "old-IMG_0042.jpg", false, 0, 0));
    q.name = dup("*.tar.gz");
    assert!(m(&q, "backup.tar.gz", false, 0, 0));
    assert!(!m(&q, "backup.tgz", false, 0, 0));
    clear(&mut q);
    // Accents compare folded
    q.name = dup("ÉTÉ");
    assert!(m(&q, "photos-été.png", false, 0, 0));
    clear(&mut q);
}

fn extensions() {
    let mut q = new_query();
    q.extensions = dup(" c, .H ; *.md tar.gz");
    assert!(m(&q, "main.c", false, 0, 0));
    assert!(m(&q, "MAIN.C", false, 0, 0));
    assert!(m(&q, "x.h", false, 0, 0));
    assert!(m(&q, "README.md", false, 0, 0));
    assert!(m(&q, "a.tar.gz", false, 0, 0));
    assert!(!m(&q, "a.gz", false, 0, 0));
    assert!(!m(&q, "main.cpp", false, 0, 0));
    assert!(!m(&q, ".c", false, 0, 0)); // a hidden name, no extension
    assert!(!m(&q, "src.c", true, 0, 0)); // folders have none
    clear(&mut q);
    q.extensions = dup(" , ");
    assert!(m(&q, "folder", true, 0, 0)); // nothing given
    clear(&mut q);
}

fn family() {
    let mut q = new_query();
    assert_eq!(q.family, -1);
    q.family = FILE_FAMILY_IMAGES;
    assert!(m(&q, "IMG_0042.JPG", false, 0, 0));
    assert!(m(&q, "drawing.svg", false, 0, 0));
    assert!(!m(&q, "clip.mp4", false, 0, 0));
    assert!(!m(&q, "pictures", true, 0, 0)); // folders have none
                                             // With the name: both
    q.name = dup("holiday");
    assert!(m(&q, "holiday-1.png", false, 0, 0));
    assert!(!m(&q, "holiday.mp4", false, 0, 0));
    assert!(!m(&q, "work.png", false, 0, 0));
    q.name = None;
    // Never with extensions
    q.extensions = dup("xcf");
    let why = check(&q);
    assert!(why.is_some());
    assert!(DeepFilter::new(&q).is_none());
    clear(&mut q);
    q.family = FILE_FAMILY_VIDEOS;
    assert!(m(&q, "clip.mkv", false, 0, 0));
    clear(&mut q);
}

fn kind_size_date() {
    let mut q = new_query();
    q.kind = DEEP_KIND_FOLDERS;
    assert!(m(&q, "src", true, 0, 0));
    assert!(!m(&q, "a.c", false, 0, 0));
    q.kind = DEEP_KIND_FILES;
    assert!(!m(&q, "src", true, 0, 0));
    assert!(m(&q, "a.c", false, 0, 0));
    q.kind = DEEP_KIND_ANY;
    // Sizes: inclusive, files only
    q.min_size = 100;
    q.max_size = 200;
    assert!(!m(&q, "a", false, 99, 0));
    assert!(m(&q, "a", false, 100, 0));
    assert!(m(&q, "a", false, 200, 0));
    assert!(!m(&q, "a", false, 201, 0));
    assert!(!m(&q, "d", true, 150, 0));
    q.min_size = -1;
    q.max_size = -1;
    // Dates: from after (included) to before (excluded), folders too
    q.after = 1000;
    q.before = 2000;
    assert!(!m(&q, "a", false, 0, 999));
    assert!(m(&q, "a", false, 0, 1000));
    assert!(m(&q, "d", true, 0, 1999));
    assert!(!m(&q, "a", false, 0, 2000));
    q.after = 0;
    q.before = 0;
    // A content: files only
    q.content = dup("needle");
    let f = filter(&q);
    assert!(f.has_content());
    assert!(!f.matches("d", true, 0, 0));
    assert!(f.matches("a", false, 0, 0));
    drop(f);
    clear(&mut q);
    let f = filter(&q);
    assert!(!f.has_content());
}

fn exclude() {
    let mut q = new_query();
    let f = filter(&q);
    assert!(!f.excluded("node_modules", true));
    drop(f);
    q.exclude = dup("node_modules, build/, *.o");
    let f = filter(&q);
    assert!(f.excluded("node_modules", true));
    assert!(f.excluded("web/node_modules", true));
    assert!(f.excluded("build", true)); // a folder by its trailing slash
    assert!(!f.excluded("build", false));
    assert!(f.excluded("src/a.o", false));
    assert!(!f.excluded("src/a.c", false));
    drop(f);
    clear(&mut q);
}

fn check_case() {
    let mut q = new_query();
    assert_eq!(check(&q), None);
    q.min_size = 10;
    q.max_size = 5;
    let why = check(&q);
    assert!(why.is_some());
    assert!(DeepFilter::new(&q).is_none());
    q.min_size = -1;
    q.max_size = -1;
    q.after = 20;
    q.before = 10;
    let why = check(&q);
    assert!(why.is_some());
    q.after = 0;
    q.before = 0;
    q.content = dup("(");
    assert_eq!(check(&q), None); // literal
    q.content_opts.regex = true;
    let why = check(&q);
    assert!(why.is_some());
    clear(&mut q);
}
