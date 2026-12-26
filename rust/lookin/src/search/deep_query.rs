//! The criteria of a deep search (search/deep_query.rs)

use crate::core::file_types::file_family_from_name;
use crate::core::file_types::FileFamily;
use crate::core::path_globs::PathGlobs;
use crate::gettext::tr;
use crate::glib::{self, cstring};
use crate::search::text_search::text_search_check;
use gtk4::glib::DateTime;
use std::ffi::c_char;

/// The entries a search keeps
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntryFilter {
    Any,
    Files,
    Folders,
}

impl EntryFilter {
    pub const ALL: [EntryFilter; 3] = [EntryFilter::Any, EntryFilter::Files, EntryFilter::Folders];

    /// The filter at index of the drop-down (Any past the last)
    pub fn from_index(index: u32) -> EntryFilter {
        Self::ALL.get(index as usize).copied().unwrap_or(EntryFilter::Any)
    }
}

extern "C" {
    fn g_pattern_spec_new(pattern: *const c_char) -> *mut PatternSpecRaw;
    fn g_pattern_spec_free(pspec: *mut PatternSpecRaw);
    fn g_pattern_spec_match(
        pspec: *mut PatternSpecRaw,
        len: usize,
        string: *const c_char,
        reversed: *const c_char,
    ) -> bool;
}

pub use crate::search::text_search::TextSearchOptions;

/// The criteria of a deep search; a text is None when not given
#[derive(Clone, Debug, PartialEq)]
pub struct DeepQuery {
    /// A part of the name, or a pattern of it (* and ?)
    pub name: Option<Vec<u8>>,
    /// "c, h, md"
    pub extensions: Option<Vec<u8>>,
    /// A FileFamily, -1 for any
    pub family: Option<FileFamily>,
    /// Paths left out (path_globs)
    pub exclude: Option<Vec<u8>>,
    pub content: Option<Vec<u8>>,
    pub content_opts: TextSearchOptions,
    /// 0, EntryFilter::Files or EntryFilter::Folders
    pub kind: EntryFilter,
    /// Bytes, -1 for no limit
    pub min_size: i64,
    pub max_size: i64,
    /// Unix times, 0 for no limit
    pub after: i64,
    pub before: i64,
    pub hidden: bool,
    pub one_filesystem: bool,
    /// 0 for no limit
    pub max_depth: i32,
}

impl Default for DeepQuery {
    fn default() -> Self {
        DeepQuery {
            name: None,
            extensions: None,
            family: None,
            exclude: None,
            content: None,
            content_opts: TextSearchOptions::default(),
            kind: EntryFilter::Any,
            min_size: -1,
            max_size: -1,
            after: 0,
            before: 0,
            hidden: false,
            one_filesystem: false,
            max_depth: 0,
        }
    }
}

/// A text not given or only spaces
fn blank(s: Option<&[u8]>) -> bool {
    s.is_none_or(|b| glib::until_nul(b).iter().all(|&c| glib::is_space(c)))
}

/// g_ascii_strdown() then g_strstrip()
fn down_strip(s: &[u8]) -> Vec<u8> {
    glib::strip(&glib::until_nul(s).to_ascii_lowercase()).to_vec()
}

/// A size typed ("42", "500k", "1.5 MB", "3 KiB"): its bytes, -1 when
/// blank, None when it is no size
pub fn deep_query_parse_size(text: &[u8]) -> Option<i64> {
    if blank(Some(text)) {
        return Some(-1);
    }
    let s = down_strip(text);
    let (v, used) = glib::ascii_strtod(&s);
    let rest = &s[used..];
    if used == 0 || v < 0.0 {
        return None;
    }
    let mut i = rest.iter().take_while(|&&c| c == b' ').count();
    let k = 1024.0f64;
    let scale = match rest.get(i) {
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
    (i == rest.len() && v * scale < 9.0e18).then_some((v * scale + 0.5) as i64)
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
fn time_ago(s: &[u8], now: &DateTime) -> Option<i64> {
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
        0 => now.add_months(-(n as i32)),
        -1 => now.add_years(-(n as i32)),
        _ => now.add_seconds(-(n as f64) * seconds as f64),
    };
    t.ok().map(|t| t.to_unix())
}

/// The start of the day of t, plus days
fn day_start(t: &DateTime, days: i32) -> i64 {
    DateTime::new(&t.timezone(), t.year(), t.month(), t.day_of_month(), 0, 0, 0.0)
        .and_then(|d| d.add_days(days))
        .map_or(0, |d| d.to_unix())
}

/// sscanf()'s %d: spaces, a sign, digits (as strtol() then a cast to int)
fn scan_int(s: &[u8], i: &mut usize) -> Option<i32> {
    let mut j = *i;
    while j < s.len() && matches!(s[j], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        j += 1;
    }
    let neg = s.get(j) == Some(&b'-');
    if matches!(s.get(j), Some(b'-' | b'+')) {
        j += 1;
    }
    let start = j;
    let mut v: i64 = 0;
    while j < s.len() && s[j].is_ascii_digit() {
        v = v.saturating_mul(10).saturating_add((s[j] - b'0') as i64);
        j += 1;
    }
    if j == start {
        return None;
    }
    *i = j;
    Some((if neg { v.saturating_neg() } else { v }) as i32)
}

/// sscanf(s, "%d-%d-%d %d:%d%"): the fields read and their count
fn scan_date(s: &[u8]) -> (usize, [i32; 5]) {
    let mut v = [0 as i32; 5];
    let mut i = 0;
    for (n, sep) in [(0, b'-'), (1, b'-'), (2, b' '), (3, b':'), (4, 0)] {
        let Some(x) = scan_int(s, &mut i) else { return (n, v) };
        v[n] = x;
        match sep {
            b' ' => {
                while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
                    i += 1;
                }
            }
            0 => return (if i < s.len() { 6 } else { 5 }, v), // %c: any byte left
            c => {
                if s.get(i) != Some(&c) {
                    return (n + 1, v);
                }
                i += 1;
            }
        }
    }
    (5, v)
}

/// A date typed ("2026-11-01", "2026-11-01 14:30", "today", "yesterday",
/// "7d", "3h", "6m"...) from now: its Unix time (the end of the day with
/// end_of_day), 0 when blank, None when it is no date
pub fn deep_query_parse_date(text: &[u8], now: &DateTime, end_of_day: bool) -> Option<i64> {
    if blank(Some(text)) {
        return Some(0);
    }
    let s = down_strip(text);
    if s == b"today" {
        return Some(day_start(now, end_of_day as i32));
    }
    if s == b"yesterday" {
        return Some(day_start(now, if end_of_day { 0 } else { -1 }));
    }
    if s.first().is_some_and(u8::is_ascii_digit) && !s.contains(&b'-') {
        return time_ago(&s, now);
    }
    let (n, [y, mo, d, h, mi]) = scan_date(&s);
    if (n == 3 || n == 5)
        && (1..=9999).contains(&y)
        && (1..=12).contains(&mo)
        && (1..=31).contains(&d)
        && (0..24).contains(&h)
        && (0..60).contains(&mi)
    {
        if let Ok(t) = DateTime::new(&now.timezone(), y, mo, d, h, mi, 0.0) {
            return Some(if n == 3 && end_of_day { day_start(&t, 1) } else { t.to_unix() });
        }
    }
    None
}

impl DeepQuery {
    /// Why the query cannot run (criteria in conflict, an invalid regular
    /// expression), None when it can
    pub fn check(&self) -> Option<Vec<u8>> {
        if self.family.is_some() && !blank(self.extensions.as_deref()) {
            return Some(tr("Give extensions or a category, not both").into_bytes());
        }
        if self.min_size >= 0 && self.max_size >= 0 && self.min_size > self.max_size {
            return Some(tr("The minimum size is over the maximum").into_bytes());
        }
        if self.after > 0 && self.before > 0 && self.after >= self.before {
            return Some(tr("The first date is not before the second").into_bytes());
        }
        if !blank(self.content.as_deref()) {
            if let Some(why) = text_search_check(self.content.as_deref().unwrap_or_default(), &self.content_opts) {
                // TRANSLATORS: %s is the error of the regular expression
                return Some(glib::printf_s(&tr("Invalid regular expression: %s"), &why));
            }
        }
        None
    }
}

/// GPatternSpec (opaque)
#[repr(C)]
struct PatternSpecRaw {
    _private: [u8; 0],
}

/// A GPatternSpec, freed when dropped
struct PatternSpec(*mut PatternSpecRaw);

impl PatternSpec {
    fn new(pattern: &[u8]) -> PatternSpec {
        let c = cstring(pattern);
        // SAFETY: a C string; a new spec, ours
        PatternSpec(unsafe { g_pattern_spec_new(c.as_ptr()) })
    }

    /// g_pattern_spec_match() of the whole string (cut at a NUL)
    fn matches(&self, s: &[u8]) -> bool {
        let c = cstring(s);
        // SAFETY: a live spec and a C string of that length
        unsafe { g_pattern_spec_match(self.0, c.as_bytes().len(), c.as_ptr(), std::ptr::null()) }
    }
}

impl Drop for PatternSpec {
    fn drop(&mut self) {
        // SAFETY: our spec, freed once
        unsafe { g_pattern_spec_free(self.0) }
    }
}

/// The query compiled
pub struct DeepFilter {
    q: DeepQuery,
    /// Substring of the name, case folded
    name_fold: Option<Vec<u8>>,
    /// Or a GPatternSpec of the whole name, case folded
    name_glob: Option<PatternSpec>,
    /// ".", ".tar.gz": case folded
    exts: Option<Vec<Vec<u8>>>,
    exclude: Option<PathGlobs>,
    content: bool,
}

/// g_utf8_make_valid() then g_utf8_casefold()
fn fold(s: &[u8]) -> Vec<u8> {
    glib::casefold(&glib::make_valid(s))
}

impl DeepFilter {
    /// None when the query cannot run (DeepQuery::check())
    pub fn new(q: &DeepQuery) -> Option<DeepFilter> {
        if q.check().is_some() {
            return None;
        }
        let mut f =
            DeepFilter { q: q.clone(), name_fold: None, name_glob: None, exts: None, exclude: None, content: false };
        if !blank(q.name.as_deref()) {
            let folded = fold(glib::strip(glib::until_nul(q.name.as_deref().unwrap_or_default())));
            if folded.iter().any(|&c| c == b'*' || c == b'?') {
                f.name_glob = Some(PatternSpec::new(&folded));
            } else {
                f.name_fold = Some(folded);
            }
        }
        if !blank(q.extensions.as_deref()) {
            let exts: Vec<Vec<u8>> = glib::until_nul(q.extensions.as_deref().unwrap_or_default())
                .split(|&c| c == b',' || c == b' ' || c == b';')
                .filter_map(|p| {
                    let start = p.iter().position(|&c| c != b'*').unwrap_or(p.len()); // "*."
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
        f.exclude = q.exclude.as_deref().and_then(|e| PathGlobs::from_bytes(glib::until_nul(e)));
        f.content = !blank(q.content.as_deref());
        Some(f)
    }

    /// rel (a path in the folder searched) is left out
    pub fn excluded(&self, rel: &[u8], is_dir: bool) -> bool {
        let Some(globs) = &self.exclude else { return false };
        let r = glib::until_nul(rel);
        if !is_dir {
            return globs.matches_bytes(r);
        }
        // "build/" matches a folder by what is under it
        globs.matches_bytes(&[r, b"/"].concat())
    }

    /// The files are searched for a text
    pub fn has_content(&self) -> bool {
        self.content
    }

    /// An entry passes the criteria but the content
    pub fn match_entry(&self, name: &[u8], is_dir: bool, size: u64, mtime: i64) -> bool {
        let nm = glib::until_nul(name);
        let q = &self.q;
        // Criteria of files only: folders never pass them
        let family = q.family.is_some();
        let files_only = q.kind == EntryFilter::Files
            || self.exts.is_some()
            || family
            || self.content
            || q.min_size >= 0
            || q.max_size >= 0;
        if if is_dir { files_only } else { q.kind == EntryFilter::Folders } {
            return false;
        }
        if !is_dir {
            if q.min_size >= 0 && size < q.min_size as u64 {
                return false;
            }
            if q.max_size >= 0 && size > q.max_size as u64 {
                return false;
            }
        }
        if q.after > 0 && mtime < q.after {
            return false;
        }
        if q.before > 0 && mtime >= q.before {
            return false;
        }
        if self.name_fold.is_none() && self.name_glob.is_none() && self.exts.is_none() && !family {
            return true;
        }
        let folded = fold(nm);
        let mut ok = true;
        if let Some(sub) = &self.name_fold {
            ok = folded.windows(sub.len()).any(|w| w == &sub[..]);
        }
        if ok {
            if let Some(glob) = &self.name_glob {
                ok = glob.matches(&folded);
            }
        }
        if ok && family {
            ok = Some(file_family_from_name(nm)) == q.family;
        }
        if ok {
            if let Some(exts) = &self.exts {
                // not the whole name: "." is no C file
                ok = exts.iter().any(|e| folded.len() > e.len() && folded.ends_with(e));
            }
        }
        ok
    }
}
