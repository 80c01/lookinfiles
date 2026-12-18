//! Overview of one directory level for the directory preview
//! (preview/dir_summary.rs)

use crate::gettext::{ntr, tr};
use crate::glib::{self, cstr, Gboolean, GArray, GHashTable, GHashTableIter};
use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_long, c_void, CStr};
use std::ptr::null_mut;
use crate::core::file_types::file_kind_from_name;

/// Entries kept at most: a larger directory is reported as truncated
pub const DIR_SUMMARY_SCAN_LIMIT: u32 = 5000;

/// DirSummarySort
pub const DIR_SUMMARY_SORT_NAME: c_int = 0;
pub const DIR_SUMMARY_SORT_DATE: c_int = 1;
pub const DIR_SUMMARY_SORT_SIZE: c_int = 2;
pub const DIR_SUMMARY_SORT_EXT: c_int = 3;

const SCAN_LIMIT: u32 = 5000;
// DirSummarySort
use crate::explorer::dir_scan::{SORT_DATE, SORT_EXT, SORT_SIZE};
// FileKind
const KIND_LAST: usize = 40;
const KIND_IMAGE: usize = 4;
const KIND_VIDEO: usize = 6;
const KIND_AUDIO: usize = 7;
/// Markdown, HTML, Org, PDF, document, spreadsheet, presentation, ebook,
/// notebook, RTF
const DOC_KINDS: [usize; 10] = [1, 2, 3, 5, 10, 11, 12, 13, 23, 30];

extern "C" {
    fn g_utf8_collate(a: *const c_char, b: *const c_char) -> c_int;
    fn g_utf8_offset_to_pointer(s: *const c_char, offset: c_long) -> *const c_char;
    fn g_date_time_format(datetime: *mut glib::GDateTime, format: *const c_char) -> *mut c_char;
}

/// DirSummaryEntry
#[repr(C)]
pub struct DirSummaryEntry {
    pub name: *mut c_char,
    pub is_dir: Gboolean,
    pub size: u64,
    pub mtime: i64,
}

/// DirSummary
#[repr(C)]
pub struct DirSummary {
    pub entries: *mut GArray,
    pub n_dirs: u32,
    pub n_files: u32,
    pub total_size: u64,
    pub newest_mtime: i64,
    pub truncated: Gboolean,
    pub readme: *mut c_char,
    pub kinds: [u32; KIND_LAST + 1],
}

/// DirGitCounts
#[repr(C)]
pub struct DirGitCounts {
    pub modified: u32,
    pub added: u32,
    pub untracked: u32,
    pub deleted: u32,
    pub renamed: u32,
    pub conflicts: u32,
}

unsafe fn entries<'a>(s: &DirSummary) -> &'a mut [DirSummaryEntry] {
    let a = &*s.entries;
    if a.len == 0 {
        &mut []
    } else {
        std::slice::from_raw_parts_mut(a.data.cast(), a.len as usize)
    }
}

unsafe fn strcmp0(a: *const c_char, b: *const c_char) -> bool {
    cstr(a) == cstr(b)
}

pub extern "C" fn dir_summary_new() -> *mut DirSummary {
    // SAFETY: a zeroed DirSummary (as g_new0) with an empty array
    unsafe {
        let s = glib::g_malloc0(std::mem::size_of::<DirSummary>()) as *mut DirSummary;
        (*s).entries = glib::g_array_new(0, 0, std::mem::size_of::<DirSummaryEntry>() as u32);
        s
    }
}

/// # Safety
/// `s` is NULL or from dir_summary_new().
pub unsafe extern "C" fn dir_summary_free(s: *mut DirSummary) {
    let Some(r) = s.as_mut() else { return };
    for e in entries(r) {
        glib::g_free(e.name.cast());
    }
    glib::g_array_unref(r.entries);
    glib::g_free(r.readme.cast());
    glib::g_free(s.cast());
}

/// # Safety
/// `a` and `b` are NULL or DirSummaries.
pub unsafe extern "C" fn dir_summary_equal(a: *const DirSummary, b: *const DirSummary) -> Gboolean {
    let (Some(a), Some(b)) = (a.as_ref(), b.as_ref()) else { return (a == b) as Gboolean };
    let (ea, eb) = (entries(a), entries(b));
    if ea.len() != eb.len() || a.truncated != b.truncated || !strcmp0(a.readme, b.readme) {
        return 0;
    }
    ea.iter()
        .zip(eb.iter())
        .all(|(x, y)| x.is_dir == y.is_dir && x.size == y.size && x.mtime == y.mtime && strcmp0(x.name, y.name)) as Gboolean
}

/// # Safety
/// `s` is a DirSummary; `name` a C string.
pub unsafe extern "C" fn dir_summary_add(s: *mut DirSummary, name: *const c_char, is_dir: Gboolean, size: u64, mtime: i64) -> Gboolean {
    let s = &mut *s;
    if (*s.entries).len >= SCAN_LIMIT {
        s.truncated = 1;
        return 0;
    }
    let e = DirSummaryEntry {
        name: glib::g_strdup(name),
        is_dir,
        size: if is_dir != 0 { 0 } else { size },
        mtime,
    };
    glib::g_array_append_vals(s.entries, (&e as *const DirSummaryEntry).cast(), 1);
    if is_dir != 0 {
        s.n_dirs += 1;
    } else {
        s.n_files += 1;
        s.total_size = s.total_size.wrapping_add(size);
        s.kinds[file_kind_from_name(cstr(name).unwrap_or_default()) as usize] += 1;
        let rank = dir_summary_readme_rank(name);
        if rank > 0 && rank > dir_summary_readme_rank(s.readme) {
            glib::g_free(s.readme.cast());
            s.readme = glib::g_strdup(name);
        }
    }
    if mtime > s.newest_mtime {
        s.newest_mtime = mtime;
    }
    1
}

/// Extension without the dot, "" if none (a leading dot is not an extension)
fn name_extension(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&c| c == b'.') {
        Some(i) if i > 0 => &name[i + 1..],
        _ => b"",
    }
}

unsafe fn casefold(s: &[u8]) -> Vec<u8> {
    glib::take(glib::g_utf8_casefold(s.as_ptr().cast(), s.len() as isize)).unwrap_or_default()
}

unsafe fn compare_entries(a: &DirSummaryEntry, b: &DirSummaryEntry, sort: c_int) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    if (a.is_dir != 0) != (b.is_dir != 0) {
        return if a.is_dir != 0 { Less } else { Greater };
    }
    let res = match sort {
        SORT_DATE => b.mtime.cmp(&a.mtime),
        SORT_SIZE => b.size.cmp(&a.size),
        SORT_EXT => {
            let na = cstr(a.name).unwrap_or_default();
            let nb = cstr(b.name).unwrap_or_default();
            casefold(name_extension(na)).cmp(&casefold(name_extension(nb)))
        }
        _ => Equal,
    };
    if res != Equal {
        return res;
    }
    g_utf8_collate(a.name, b.name).cmp(&0)
}

/// # Safety
/// `s` is a DirSummary.
pub unsafe extern "C" fn dir_summary_sort(s: *mut DirSummary, sort: c_int) {
    // g_array_sort_with_data() is a stable merge sort, as sort_by()
    entries(&*s).sort_by(|a, b| compare_entries(a, b, sort));
}

/// # Safety
/// `s` is a DirSummary.
pub unsafe extern "C" fn dir_summary_kinds_line(s: *const DirSummary) -> *mut c_char {
    let k = &(*s).kinds;
    let docs: u32 = DOC_KINDS.iter().map(|&i| k[i]).sum();
    let other: u32 = (0..=KIND_LAST).filter(|i| !DOC_KINDS.contains(i) && ![KIND_IMAGE, KIND_VIDEO, KIND_AUDIO].contains(i)).map(|i| k[i]).sum();
    let (images, videos, audios) = (k[KIND_IMAGE], k[KIND_VIDEO], k[KIND_AUDIO]);
    let parts = [
        (docs, ntr("%u document", "%u documents", docs as u64)),
        (images, ntr("%u image", "%u images", images as u64)),
        (videos, ntr("%u video", "%u videos", videos as u64)),
        (audios, ntr("%u audio file", "%u audio files", audios as u64)),
    ];
    let mut out = Vec::new();
    for (n, format) in &parts {
        if *n > 0 {
            if !out.is_empty() {
                out.extend_from_slice(" · ".as_bytes());
            }
            out.extend(glib::printf_u(format, &[*n]));
        }
    }
    if out.is_empty() {
        return null_mut();
    }
    if other > 0 {
        out.extend_from_slice(" · ".as_bytes());
        out.extend(glib::printf_u(&ntr("%u other", "%u others", other as u64), &[other]));
    }
    glib::strdup(&out)
}

/// # Safety
/// `name` is NULL or a C string.
pub unsafe extern "C" fn dir_summary_readme_rank(name: *const c_char) -> c_int {
    let Some(n) = cstr(name) else { return 0 };
    let is = |s: &str| n.eq_ignore_ascii_case(s.as_bytes());
    if is("README.md") || is("README.markdown") {
        4
    } else if is("README.org") {
        3
    } else if is("README") {
        2
    } else if is("README.txt") {
        1
    } else {
        0
    }
}

fn git_letter(badge: &[u8]) -> u8 {
    let p = match badge.iter().position(|&c| c == b'>') {
        Some(i) => &badge[i + 1..],
        None => badge,
    };
    match p.first() {
        Some(&c) if c != b'<' => c,
        _ => 0,
    }
}

/// # Safety
/// `badge` is NULL or a C string.
pub unsafe extern "C" fn dir_summary_git_letter(badge: *const c_char) -> c_char {
    cstr(badge).map_or(0, git_letter) as c_char
}

/// # Safety
/// `statuses` is NULL or a GHashTable of C strings to C strings; `dir` NULL
/// or a C string; `counts` points to a DirGitCounts.
pub unsafe extern "C" fn dir_summary_count_git(statuses: *mut GHashTable, dir: *const c_char, counts: *mut DirGitCounts) {
    let c = &mut *counts;
    *c = DirGitCounts { modified: 0, added: 0, untracked: 0, deleted: 0, renamed: 0, conflicts: 0 };
    let Some(dir) = cstr(dir) else { return };
    if statuses.is_null() {
        return;
    }
    let mut prefix = dir.to_vec();
    if !prefix.ends_with(b"/") {
        prefix.push(b'/');
    }
    // Paths below dir, and the set of their parents (rolled-up directories)
    let mut below: Vec<(&[u8], *const c_char)> = Vec::new();
    let mut parents: HashSet<Vec<u8>> = HashSet::new();
    let mut iter: GHashTableIter = std::mem::zeroed();
    glib::g_hash_table_iter_init(&mut iter, statuses);
    let (mut key, mut value): (*mut c_void, *mut c_void) = (null_mut(), null_mut());
    while glib::g_hash_table_iter_next(&mut iter, &mut key, &mut value) != 0 {
        let Some(path) = cstr(key.cast()) else { continue };
        if path.len() > prefix.len() && path.starts_with(&prefix) {
            below.push((path, value.cast()));
            parents.insert(glib::take(glib::g_path_get_dirname(key.cast())).unwrap_or_default());
        }
    }
    for (path, badge) in below {
        if parents.contains(path) {
            continue; // a directory with changes below it
        }
        match cstr(badge).map_or(0, git_letter) {
            b'M' => c.modified += 1,
            b'A' => c.added += 1,
            b'U' => c.untracked += 1,
            b'D' => c.deleted += 1,
            b'R' => c.renamed += 1,
            b'!' => c.conflicts += 1,
            _ => {}
        }
    }
}

unsafe fn printf_int(format: &CStr, n: i64) -> *mut c_char {
    glib::g_strdup_printf(format.as_ptr(), n as c_int)
}

/// # Safety
/// No requirement: plain values.
pub unsafe extern "C" fn dir_summary_format_age(mtime: i64, now: i64) -> *mut c_char {
    if mtime <= 0 {
        return glib::strdup(b"");
    }
    let delta = now.wrapping_sub(mtime);
    if delta < 60 {
        return glib::strdup(tr("just now").as_bytes()); // includes dates slightly in the future
    }
    if delta < 3600 {
        return printf_int(&tr("%d min ago"), delta / 60);
    }
    if delta < 86400 {
        return printf_int(&tr("%d h ago"), delta / 3600);
    }
    if delta < 2 * 86400 {
        return glib::strdup(tr("yesterday").as_bytes());
    }
    if delta < 30 * 86400 {
        return printf_int(&tr("%d days ago"), delta / 86400);
    }
    let dt = glib::g_date_time_new_from_unix_local(mtime);
    if dt.is_null() {
        return glib::strdup(b"");
    }
    let text = g_date_time_format(dt, c"%Y-%m-%d".as_ptr());
    glib::g_date_time_unref(dt);
    text
}

/// # Safety
/// `text` is NULL or a C string.
pub unsafe extern "C" fn dir_summary_pad(text: *const c_char, width: c_long, align_right: Gboolean) -> *mut c_char {
    let text = if text.is_null() { c"".as_ptr() } else { text };
    if width <= 0 {
        return glib::strdup(b"");
    }
    let bytes = cstr(text).unwrap_or_default();
    let len = glib::g_utf8_strlen(text, -1);
    if len > width {
        // Keep width - 1 characters and an ellipsis
        let cut = g_utf8_offset_to_pointer(text, width - 1).offset_from(text) as usize;
        let mut out = bytes[..cut].to_vec();
        out.extend_from_slice("…".as_bytes());
        return glib::strdup(&out);
    }
    let pad = vec![b' '; (width - len) as usize];
    let out = if align_right != 0 { [&pad[..], bytes].concat() } else { [bytes, &pad[..]].concat() };
    glib::strdup(&out)
}
