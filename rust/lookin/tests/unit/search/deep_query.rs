//! deep_query: the criteria of a deep search.

use crate::support::{cstr, owned, Suite};
use lookin::search::deep_query::*;
use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;
use std::ptr::null_mut;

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

// DeepKind (src/search/deep_query.h)
const DEEP_KIND_ANY: c_int = 0;
const DEEP_KIND_FILES: c_int = 1;
const DEEP_KIND_FOLDERS: c_int = 2;
// FileFamily (src/core/file_types.h)
const FILE_FAMILY_IMAGES: c_int = 1;
const FILE_FAMILY_VIDEOS: c_int = 2;

fn size(text: &str, v: &mut i64) -> bool {
    let t = cstr(text);
    // SAFETY: a C string and an out location
    unsafe { deep_query_parse_size(t.as_ptr(), v) != 0 }
}

type Dt = *mut glib::ffi::GDateTime;

/// A UTC time (g_date_time_new(utc, ...))
fn utc(y: c_int, m: c_int, d: c_int, h: c_int, min: c_int) -> Dt {
    // SAFETY: GLib's UTC zone, unreferenced once the time is made
    unsafe {
        let tz = glib::ffi::g_time_zone_new_utc();
        let t = glib::ffi::g_date_time_new(tz, y, m, d, h, min, 0.0);
        glib::ffi::g_time_zone_unref(tz);
        t
    }
}

fn unix(t: Dt) -> i64 {
    // SAFETY: a live time
    unsafe { glib::ffi::g_date_time_to_unix(t) }
}

fn unref(t: Dt) {
    // SAFETY: a time the case made
    unsafe { glib::ffi::g_date_time_unref(t) };
}

fn date(text: &str, now: Dt, end_of_day: bool, v: &mut i64) -> bool {
    let t = cstr(text);
    // SAFETY: a C string, a live time, an out location
    unsafe { deep_query_parse_date(t.as_ptr(), now.cast(), end_of_day.into(), v) != 0 }
}

fn new_query() -> DeepQuery {
    let mut q = MaybeUninit::<DeepQuery>::uninit();
    // SAFETY: deep_query_init() fills every field
    unsafe {
        deep_query_init(q.as_mut_ptr());
        q.assume_init()
    }
}

fn clear(q: &mut DeepQuery) {
    // SAFETY: an initialized query
    unsafe { deep_query_clear(q) };
}

fn dup(s: &str) -> *mut c_char {
    let c = cstr(s);
    // SAFETY: a C string copied with g_malloc (the query frees it)
    unsafe { glib::ffi::g_strdup(c.as_ptr()) }
}

fn free(p: *mut c_char) {
    // SAFETY: a string of g_strdup() or NULL
    unsafe { glib::ffi::g_free(p.cast()) };
}

fn check(q: &DeepQuery) -> Option<String> {
    // SAFETY: an initialized query; the reason is NULL or g_malloc'd
    unsafe { owned(deep_query_check(q)) }
}

/// A compiled query, freed when dropped
struct Filter(*mut DeepFilter);

impl Drop for Filter {
    fn drop(&mut self) {
        // SAFETY: a filter of deep_filter_new()
        unsafe { deep_filter_free(self.0) };
    }
}

impl Filter {
    fn matches(&self, name: &str, is_dir: bool, size: u64, mtime: i64) -> bool {
        let n = cstr(name);
        // SAFETY: a live filter, a C string
        unsafe { deep_filter_match_entry(self.0, n.as_ptr(), is_dir.into(), size, mtime) != 0 }
    }
    fn excluded(&self, rel: &str, is_dir: bool) -> bool {
        let r = cstr(rel);
        // SAFETY: a live filter, a C string
        unsafe { deep_filter_excluded(self.0, r.as_ptr(), is_dir.into()) != 0 }
    }
    fn has_content(&self) -> bool {
        // SAFETY: a live filter
        unsafe { deep_filter_has_content(self.0) != 0 }
    }
}

fn filter(q: &DeepQuery) -> Filter {
    // SAFETY: an initialized query
    let f = unsafe { deep_filter_new(q) };
    assert!(!f.is_null());
    Filter(f)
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
    let base = unix(now);
    let mut v: i64 = 1;
    assert!(date("", now, false, &mut v));
    assert_eq!(v, 0);
    assert!(date("7d", now, false, &mut v));
    assert_eq!(v, base - 7 * 86400);
    assert!(date("3 h", now, false, &mut v));
    assert_eq!(v, base - 3 * 3600);
    assert!(date("30min", now, false, &mut v));
    assert_eq!(v, base - 1800);
    assert!(date("2w", now, false, &mut v));
    assert_eq!(v, base - 14 * 86400);
    // Months and years by the calendar
    let t = utc(2026, 5, 19, 15, 30);
    assert!(date("6m", now, false, &mut v));
    assert_eq!(v, unix(t));
    unref(t);
    let t = utc(2025, 11, 19, 15, 30);
    assert!(date("1 year", now, false, &mut v));
    assert_eq!(v, unix(t));
    unref(t);
    // Days: their start, or the start of the next one
    let day = utc(2026, 11, 1, 0, 0);
    let nov1 = unix(day);
    unref(day);
    assert!(date("2026-11-01", now, false, &mut v));
    assert_eq!(v, nov1);
    assert!(date("2026-11-01", now, true, &mut v));
    assert_eq!(v, nov1 + 86400);
    assert!(date("2026-11-01 14:30", now, true, &mut v));
    assert_eq!(v, nov1 + 14 * 3600 + 1800);
    let today = base - (15 * 3600 + 1800);
    assert!(date("Today", now, false, &mut v));
    assert_eq!(v, today);
    assert!(date("today", now, true, &mut v));
    assert_eq!(v, today + 86400);
    assert!(date("yesterday", now, false, &mut v));
    assert_eq!(v, today - 86400);
    assert!(date("yesterday", now, true, &mut v));
    assert_eq!(v, today);
    assert!(!date("2026-13-01", now, false, &mut v));
    assert!(!date("7 lightyears", now, false, &mut v));
    assert!(!date("soon", now, false, &mut v));
    assert!(!date("2026-11-01 25:00", now, false, &mut v));
    unref(now);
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
    free(q.name);
    // A pattern of the whole name
    q.name = dup("img_????.JPG");
    assert!(m(&q, "IMG_0042.jpg", false, 0, 0));
    assert!(!m(&q, "IMG_42.jpg", false, 0, 0));
    assert!(!m(&q, "old-IMG_0042.jpg", false, 0, 0));
    free(q.name);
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
    free(q.name);
    q.name = null_mut();
    // Never with extensions
    q.extensions = dup("xcf");
    let why = check(&q);
    assert!(why.is_some());
    // SAFETY: a query
    assert!(unsafe { deep_filter_new(&q) }.is_null());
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
    // SAFETY: a query
    assert!(unsafe { deep_filter_new(&q) }.is_null());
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
    q.content_opts.regex = 1;
    let why = check(&q);
    assert!(why.is_some());
    clear(&mut q);
}
