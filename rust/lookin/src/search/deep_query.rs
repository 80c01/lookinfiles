//! The criteria of a deep search (src/search/deep_query.h)

use crate::core::path_globs::{path_globs_free, path_globs_match, path_globs_new, PathGlobs};
use crate::gettext::tr;
use crate::glib::{self, cstr, cstring, Gboolean, GDateTime};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

// DeepKind
const KIND_FILES: c_int = 1;
const KIND_FOLDERS: c_int = 2;
const FILE_FAMILY_COUNT: c_int = 8;

extern "C" {
    fn sscanf(s: *const c_char, format: *const c_char, ...) -> c_int;
    fn file_family_from_name(name: *const c_char) -> c_int;
    fn text_search_check(query: *const c_char, opts: *const TextSearchOptions) -> *mut c_char;
    fn g_date_time_add_months(dt: *mut GDateTime, months: c_int) -> *mut GDateTime;
    fn g_date_time_add_years(dt: *mut GDateTime, years: c_int) -> *mut GDateTime;
    fn g_date_time_add_seconds(dt: *mut GDateTime, seconds: f64) -> *mut GDateTime;
    fn g_date_time_new(tz: *mut c_void, y: c_int, m: c_int, d: c_int, h: c_int, min: c_int, s: f64) -> *mut GDateTime;
    fn g_date_time_get_timezone(dt: *mut GDateTime) -> *mut c_void;
    fn g_date_time_get_year(dt: *mut GDateTime) -> c_int;
    fn g_date_time_get_month(dt: *mut GDateTime) -> c_int;
    fn g_date_time_get_day_of_month(dt: *mut GDateTime) -> c_int;
    fn g_pattern_spec_new(pattern: *const c_char) -> *mut c_void;
    fn g_pattern_spec_free(pspec: *mut c_void);
    fn g_pattern_spec_match(pspec: *mut c_void, len: usize, string: *const c_char, reversed: *const c_char) -> Gboolean;
}

/// TextSearchOptions (text_search.h)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TextSearchOptions {
    pub match_case: Gboolean,
    pub whole_word: Gboolean,
    pub regex: Gboolean,
    pub fuzzy: Gboolean,
}

/// DeepQuery
#[repr(C)]
pub struct DeepQuery {
    pub name: *mut c_char,
    pub extensions: *mut c_char,
    pub family: c_int,
    pub exclude: *mut c_char,
    pub content: *mut c_char,
    pub content_opts: TextSearchOptions,
    pub kind: c_int,
    pub min_size: i64,
    pub max_size: i64,
    pub after: i64,
    pub before: i64,
    pub hidden: Gboolean,
    pub one_filesystem: Gboolean,
    pub max_depth: c_int,
}

const EMPTY: DeepQuery = DeepQuery {
    name: null_mut(),
    extensions: null_mut(),
    family: -1,
    exclude: null_mut(),
    content: null_mut(),
    content_opts: TextSearchOptions { match_case: 0, whole_word: 0, regex: 0, fuzzy: 0 },
    kind: 0,
    min_size: -1,
    max_size: -1,
    after: 0,
    before: 0,
    hidden: 0,
    one_filesystem: 0,
    max_depth: 0,
};

/// # Safety
/// `q` points to a DeepQuery (its strings are not freed).
#[no_mangle]
pub unsafe extern "C" fn deep_query_init(q: *mut DeepQuery) {
    std::ptr::write(q, EMPTY);
}

/// # Safety
/// `q` is NULL or an initialized DeepQuery.
#[no_mangle]
pub unsafe extern "C" fn deep_query_clear(q: *mut DeepQuery) {
    let Some(r) = q.as_mut() else { return };
    for p in [r.name, r.extensions, r.exclude, r.content] {
        glib::g_free(p.cast());
    }
    deep_query_init(q);
}

/// # Safety
/// `dst` points to a DeepQuery (overwritten), `src` to an initialized one.
#[no_mangle]
pub unsafe extern "C" fn deep_query_copy(dst: *mut DeepQuery, src: *const DeepQuery) {
    let s = &*src;
    std::ptr::write(
        dst,
        DeepQuery {
            name: glib::g_strdup(s.name),
            extensions: glib::g_strdup(s.extensions),
            exclude: glib::g_strdup(s.exclude),
            content: glib::g_strdup(s.content),
            ..std::ptr::read(src)
        },
    );
}

unsafe fn blank(s: *const c_char) -> bool {
    cstr(s).map_or(true, |b| b.iter().all(|&c| glib::is_space(c)))
}

/// g_ascii_strdown() then g_strstrip()
fn down_strip(s: &[u8]) -> Vec<u8> {
    glib::strip(&s.to_ascii_lowercase()).to_vec()
}

/// # Safety
/// `text` is NULL or a C string; `out` points to an i64.
#[no_mangle]
pub unsafe extern "C" fn deep_query_parse_size(text: *const c_char, out: *mut i64) -> Gboolean {
    *out = -1;
    if blank(text) {
        return 1;
    }
    let s = cstring(&down_strip(cstr(text).unwrap_or_default()));
    let mut end: *mut c_char = null_mut();
    let v = glib::g_ascii_strtod(s.as_ptr(), &mut end);
    let rest = &s.as_bytes()[end.offset_from(s.as_ptr()) as usize..];
    let mut ok = end.cast_const() != s.as_ptr() && v >= 0.0;
    let mut scale = 1.0f64;
    if ok {
        let mut i = rest.iter().take_while(|&&c| c == b' ').count();
        let k = 1024.0f64;
        scale = match rest.get(i) {
            Some(b'k') => k,
            Some(b'm') => k * k,
            Some(b'g') => k * k * k,
            Some(b't') => k * k * k * k,
            _ => 1.0,
        };
        if scale > 1.0 {
            i += 1;
            if rest.get(i) == Some(&b'i') {
                i += 1; // KiB, MiB
            }
        }
        if rest.get(i) == Some(&b'b') {
            i += 1;
        }
        ok = i == rest.len() && v * scale < 9.0e18;
    }
    if ok {
        *out = (v * scale + 0.5) as i64;
    }
    ok as Gboolean
}

/// Units of a time ago: seconds, 0 for months, -1 for years
const UNITS: [(&[u8], i64); 23] = [
    (b"s", 1),
    (b"sec", 1),
    (b"second", 1),
    (b"seconds", 1),
    (b"min", 60),
    (b"mins", 60),
    (b"minute", 60),
    (b"minutes", 60),
    (b"h", 3600),
    (b"hour", 3600),
    (b"hours", 3600),
    (b"d", 86400),
    (b"day", 86400),
    (b"days", 86400),
    (b"w", 604800),
    (b"week", 604800),
    (b"weeks", 604800),
    (b"m", 0),
    (b"month", 0),
    (b"months", 0),
    (b"y", -1),
    (b"year", -1),
    (b"years", -1),
];

/// "7d", "30min", "1 year"...: the time that far back from now (months and
/// years by the calendar)
unsafe fn time_ago(s: &[u8], now: *mut GDateTime) -> Option<i64> {
    let (n, used) = glib::ascii_strtoull(s, 10);
    if used == 0 || n > 100000 {
        return None;
    }
    let mut end = &s[used..];
    while let [b' ', rest @ ..] = end {
        end = rest;
    }
    let &(_, seconds) = UNITS.iter().find(|(unit, _)| *unit == end)?;
    let t = match seconds {
        0 => g_date_time_add_months(now, -(n as c_int)),
        -1 => g_date_time_add_years(now, -(n as c_int)),
        _ => g_date_time_add_seconds(now, -(n as f64) * seconds as f64),
    };
    if t.is_null() {
        return None;
    }
    let out = glib::g_date_time_to_unix(t);
    glib::g_date_time_unref(t);
    Some(out)
}

/// The start of the day of t, plus days
unsafe fn day_start(t: *mut GDateTime, days: c_int) -> i64 {
    let d = g_date_time_new(g_date_time_get_timezone(t), g_date_time_get_year(t), g_date_time_get_month(t), g_date_time_get_day_of_month(t), 0, 0, 0.0);
    let moved = glib::g_date_time_add_days(d, days);
    let out = glib::g_date_time_to_unix(moved);
    glib::g_date_time_unref(moved);
    glib::g_date_time_unref(d);
    out
}

/// # Safety
/// `text` is NULL or a C string; `now` a GDateTime; `out` points to an i64.
#[no_mangle]
pub unsafe extern "C" fn deep_query_parse_date(text: *const c_char, now: *mut GDateTime, end_of_day: Gboolean, out: *mut i64) -> Gboolean {
    *out = 0;
    if blank(text) {
        return 1;
    }
    let s = down_strip(cstr(text).unwrap_or_default());
    let eod = end_of_day != 0;
    if s == b"today" {
        *out = day_start(now, eod as c_int);
        return 1;
    }
    if s == b"yesterday" {
        *out = day_start(now, if eod { 0 } else { -1 });
        return 1;
    }
    if s.first().is_some_and(u8::is_ascii_digit) && !s.contains(&b'-') {
        return match time_ago(&s, now) {
            Some(t) => {
                *out = t;
                1
            }
            None => 0,
        };
    }
    let (mut y, mut mo, mut d, mut h, mut mi) = (0 as c_int, 0 as c_int, 0 as c_int, 0 as c_int, 0 as c_int);
    let mut tail: c_char = 0;
    let cs = cstring(&s);
    let n = sscanf(cs.as_ptr(), c"%d-%d-%d %d:%d%c".as_ptr(), &mut y, &mut mo, &mut d, &mut h, &mut mi, &mut tail);
    if (n == 3 || n == 5) && (1..=9999).contains(&y) && (1..=12).contains(&mo) && (1..=31).contains(&d) && (0..24).contains(&h) && (0..60).contains(&mi) {
        let t = g_date_time_new(g_date_time_get_timezone(now), y, mo, d, h, mi, 0.0);
        if !t.is_null() {
            *out = glib::g_date_time_to_unix(t);
            if n == 3 && eod {
                *out = day_start(t, 1);
            }
            glib::g_date_time_unref(t);
            return 1;
        }
    }
    0
}

/// # Safety
/// `q` points to an initialized DeepQuery.
#[no_mangle]
pub unsafe extern "C" fn deep_query_check(q: *const DeepQuery) -> *mut c_char {
    let q = &*q;
    if q.family >= 0 && !blank(q.extensions) {
        return glib::strdup(tr("Give extensions or a category, not both").as_bytes());
    }
    if q.min_size >= 0 && q.max_size >= 0 && q.min_size > q.max_size {
        return glib::strdup(tr("The minimum size is over the maximum").as_bytes());
    }
    if q.after > 0 && q.before > 0 && q.after >= q.before {
        return glib::strdup(tr("The first date is not before the second").as_bytes());
    }
    if !blank(q.content) {
        let why = text_search_check(q.content, &q.content_opts);
        if !why.is_null() {
            // TRANSLATORS: %s is the error of the regular expression
            let text = glib::g_strdup_printf(tr("Invalid regular expression: %s").as_ptr(), why);
            glib::g_free(why.cast());
            return text;
        }
    }
    null_mut()
}

/// DeepFilter (opaque to C): the query compiled
pub struct DeepFilter {
    q: DeepQuery,
    /// Substring of the name, case folded
    name_fold: Option<Vec<u8>>,
    /// Or a GPatternSpec of the whole name, case folded
    name_glob: *mut c_void,
    /// ".c", ".tar.gz": case folded
    exts: Option<Vec<Vec<u8>>>,
    exclude: *mut PathGlobs,
    content: bool,
}

impl Drop for DeepFilter {
    fn drop(&mut self) {
        // SAFETY: what the filter owns
        unsafe {
            deep_query_clear(&mut self.q);
            if !self.name_glob.is_null() {
                g_pattern_spec_free(self.name_glob);
            }
            path_globs_free(self.exclude);
        }
    }
}

/// g_utf8_make_valid() then g_utf8_casefold()
unsafe fn fold(s: &[u8]) -> Vec<u8> {
    let valid = glib::make_valid(s);
    glib::take(glib::g_utf8_casefold(valid.as_ptr().cast(), valid.len() as isize)).unwrap_or_default()
}

/// # Safety
/// `q` points to an initialized DeepQuery.
#[no_mangle]
pub unsafe extern "C" fn deep_filter_new(q: *const DeepQuery) -> *mut DeepFilter {
    let why = deep_query_check(q);
    if !why.is_null() {
        glib::g_free(why.cast());
        return null_mut();
    }
    let qr = &*q;
    let mut f = Box::new(DeepFilter { q: EMPTY, name_fold: None, name_glob: null_mut(), exts: None, exclude: null_mut(), content: false });
    deep_query_copy(&mut f.q, q);
    if !blank(qr.name) {
        let folded = fold(glib::strip(cstr(qr.name).unwrap_or_default()));
        if folded.iter().any(|&c| c == b'*' || c == b'?') {
            f.name_glob = g_pattern_spec_new(cstring(&folded).as_ptr());
        } else {
            f.name_fold = Some(folded);
        }
    }
    if !blank(qr.extensions) {
        let exts: Vec<Vec<u8>> = cstr(qr.extensions)
            .unwrap_or_default()
            .split(|&c| c == b',' || c == b' ' || c == b';')
            .filter_map(|p| {
                let start = p.iter().position(|&c| c != b'*').unwrap_or(p.len()); // "*.c"
                let p = &p[start..];
                let start = p.iter().position(|&c| c != b'.').unwrap_or(p.len());
                let e = &p[start..];
                (!e.is_empty()).then(|| [&b"."[..], &fold(e)].concat())
            })
            .collect();
        if !exts.is_empty() {
            f.exts = Some(exts);
        }
    }
    f.exclude = path_globs_new(qr.exclude);
    f.content = !blank(qr.content);
    Box::into_raw(f)
}

/// # Safety
/// `f` is NULL or from deep_filter_new().
#[no_mangle]
pub unsafe extern "C" fn deep_filter_free(f: *mut DeepFilter) {
    if !f.is_null() {
        drop(Box::from_raw(f));
    }
}

/// # Safety
/// `f` is NULL or a DeepFilter; `rel` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn deep_filter_excluded(f: *const DeepFilter, rel: *const c_char, is_dir: Gboolean) -> Gboolean {
    let (Some(f), Some(r)) = (f.as_ref(), cstr(rel)) else { return 0 };
    if f.exclude.is_null() {
        return 0;
    }
    if is_dir == 0 {
        return path_globs_match(f.exclude, rel);
    }
    // "build/" matches a folder by what is under it
    path_globs_match(f.exclude, cstring(&[r, b"/"].concat()).as_ptr())
}

/// # Safety
/// `f` is NULL or a DeepFilter.
#[no_mangle]
pub unsafe extern "C" fn deep_filter_has_content(f: *const DeepFilter) -> Gboolean {
    f.as_ref().is_some_and(|f| f.content) as Gboolean
}

/// # Safety
/// `f` is NULL or a DeepFilter; `name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn deep_filter_match_entry(f: *const DeepFilter, name: *const c_char, is_dir: Gboolean, size: u64, mtime: i64) -> Gboolean {
    let (Some(f), Some(nm)) = (f.as_ref(), cstr(name)) else { return 0 };
    let q = &f.q;
    // Criteria of files only: folders never pass them
    let family = q.family >= 0 && q.family < FILE_FAMILY_COUNT;
    let files_only = q.kind == KIND_FILES || f.exts.is_some() || family || f.content || q.min_size >= 0 || q.max_size >= 0;
    if if is_dir != 0 { files_only } else { q.kind == KIND_FOLDERS } {
        return 0;
    }
    if is_dir == 0 {
        if q.min_size >= 0 && size < q.min_size as u64 {
            return 0;
        }
        if q.max_size >= 0 && size > q.max_size as u64 {
            return 0;
        }
    }
    if q.after > 0 && mtime < q.after {
        return 0;
    }
    if q.before > 0 && mtime >= q.before {
        return 0;
    }
    if f.name_fold.is_none() && f.name_glob.is_null() && f.exts.is_none() && !family {
        return 1;
    }
    let folded = fold(nm);
    let mut ok = true;
    if let Some(sub) = &f.name_fold {
        ok = folded.windows(sub.len()).any(|w| w == &sub[..]);
    }
    if ok && !f.name_glob.is_null() {
        let c = cstring(&folded);
        ok = g_pattern_spec_match(f.name_glob, folded.len(), c.as_ptr(), std::ptr::null()) != 0;
    }
    if ok && family {
        ok = file_family_from_name(name) == q.family;
    }
    if ok {
        if let Some(exts) = &f.exts {
            // not the whole name: ".c" is no C file
            ok = exts.iter().any(|e| folded.len() > e.len() && folded.ends_with(e));
        }
    }
    ok as Gboolean
}
