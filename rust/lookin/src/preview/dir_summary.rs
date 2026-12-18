//! Overview of one directory level for the directory preview
//! (preview/dir_summary.rs)

use crate::gettext::{ntr, tr};
use crate::core::file_types::file_kind_from_name;
use crate::glib::{self, cstring};
use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_long, CStr, CString};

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
}

/// g_utf8_collate() of two names
fn collate(a: &CStr, b: &CStr) -> std::cmp::Ordering {
    // SAFETY: C strings
    unsafe { g_utf8_collate(a.as_ptr(), b.as_ptr()) }.cmp(&0)
}

/// The FileKind of a name (file_types.rs)
fn kind_of(name: &CStr) -> usize {
    file_kind_from_name(name.to_bytes()) as usize
}

/// An entry of a directory
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DirSummaryEntry {
    pub name: CString,
    pub is_dir: bool,
    /// 0 for a folder
    pub size: u64,
    pub mtime: i64,
}

/// One level of a directory: its entries (at most DIR_SUMMARY_SCAN_LIMIT)
/// and their totals
#[derive(Clone, Debug)]
pub struct DirSummary {
    pub entries: Vec<DirSummaryEntry>,
    pub n_dirs: u32,
    pub n_files: u32,
    pub total_size: u64,
    pub newest_mtime: i64,
    /// Entries were left out
    pub truncated: bool,
    /// The best README among the files
    pub readme: Option<CString>,
    /// Files by FileKind
    pub kinds: [u32; KIND_LAST + 1],
}

impl Default for DirSummary {
    fn default() -> Self {
        DirSummary {
            entries: Vec::new(),
            n_dirs: 0,
            n_files: 0,
            total_size: 0,
            newest_mtime: 0,
            truncated: false,
            readme: None,
            kinds: [0; KIND_LAST + 1],
        }
    }
}

/// DirGitCounts
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DirGitCounts {
    pub modified: u32,
    pub added: u32,
    pub untracked: u32,
    pub deleted: u32,
    pub renamed: u32,
    pub conflicts: u32,
}

/// Same entries, README and truncation (both None: the same too)
pub fn dir_summary_equal(a: Option<&DirSummary>, b: Option<&DirSummary>) -> bool {
    let (Some(a), Some(b)) = (a, b) else { return a.is_none() && b.is_none() };
    a.entries == b.entries && a.truncated == b.truncated && a.readme == b.readme
}

impl DirSummary {
    /// An entry added; false when the summary is full (then truncated)
    pub fn add(&mut self, name: &[u8], is_dir: bool, size: u64, mtime: i64) -> bool {
        if self.entries.len() >= SCAN_LIMIT as usize {
            self.truncated = true;
            return false;
        }
        let name = cstring(name);
        if is_dir {
            self.n_dirs += 1;
        } else {
            self.n_files += 1;
            self.total_size = self.total_size.wrapping_add(size);
            self.kinds[kind_of(&name)] += 1;
            let rank = dir_summary_readme_rank(Some(name.to_bytes()));
            if rank > 0 && rank > dir_summary_readme_rank(self.readme.as_deref().map(CStr::to_bytes)) {
                self.readme = Some(name.clone());
            }
        }
        if mtime > self.newest_mtime {
            self.newest_mtime = mtime;
        }
        self.entries.push(DirSummaryEntry { name, is_dir, size: if is_dir { 0 } else { size }, mtime });
        true
    }

    /// The entries sorted (DirSummarySort), folders first
    pub fn sort(&mut self, sort: c_int) {
        // g_array_sort_with_data() is a stable merge sort, as sort_by()
        self.entries.sort_by(|a, b| compare_entries(a, b, sort));
    }

    /// "3 documents · 2 images · 1 other", None without a file of those kinds
    pub fn kinds_line(&self) -> Option<Vec<u8>> {
        let k = &self.kinds;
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
            return None;
        }
        if other > 0 {
            out.extend_from_slice(" · ".as_bytes());
            out.extend(glib::printf_u(&ntr("%u other", "%u others", other as u64), &[other]));
        }
        Some(out)
    }
}

/// Extension without the dot, "" if none (a leading dot is not an extension)
fn name_extension(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&c| c == b'.') {
        Some(i) if i > 0 => &name[i + 1..],
        _ => b"",
    }
}

fn compare_entries(a: &DirSummaryEntry, b: &DirSummaryEntry, sort: c_int) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    if a.is_dir != b.is_dir {
        return if a.is_dir { Less } else { Greater };
    }
    let res = match sort {
        SORT_DATE => b.mtime.cmp(&a.mtime),
        SORT_SIZE => b.size.cmp(&a.size),
        SORT_EXT => glib::casefold(name_extension(a.name.to_bytes()))
            .cmp(&glib::casefold(name_extension(b.name.to_bytes()))),
        _ => Equal,
    };
    if res != Equal {
        return res;
    }
    collate(&a.name, &b.name)
}

/// How good a README name is: 4 for README.md... 0 for another name
pub fn dir_summary_readme_rank(name: Option<&[u8]>) -> c_int {
    let Some(n) = name else { return 0 };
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

/// The status letter of a git badge's markup ("M", "U"...), 0 if none
pub fn dir_summary_git_letter(badge: Option<&[u8]>) -> u8 {
    badge.map_or(0, git_letter)
}

/// The changes below dir among statuses (full path -> badge markup): a
/// folder holding changes counts as its files
pub fn dir_summary_count_git(statuses: &[(&[u8], &[u8])], dir: &[u8]) -> DirGitCounts {
    let mut c = DirGitCounts::default();
    let mut prefix = dir.to_vec();
    if !prefix.ends_with(b"/") {
        prefix.push(b'/');
    }
    // Paths below dir, and the set of their parents (rolled-up directories)
    let mut below: Vec<(&[u8], &[u8])> = Vec::new();
    let mut parents: HashSet<Vec<u8>> = HashSet::new();
    for &(path, badge) in statuses {
        if path.len() > prefix.len() && path.starts_with(&prefix) {
            below.push((path, badge));
            parents.insert(glib::dirname(path));
        }
    }
    for (path, badge) in below {
        if parents.contains(path) {
            continue; // a directory with changes below it
        }
        match git_letter(badge) {
            b'M' => c.modified += 1,
            b'A' => c.added += 1,
            b'U' => c.untracked += 1,
            b'D' => c.deleted += 1,
            b'R' => c.renamed += 1,
            b'!' => c.conflicts += 1,
            _ => {}
        }
    }
    c
}

fn printf_int(format: &CStr, n: i64) -> Vec<u8> {
    glib::printf(format, &[glib::Arg::D(n as c_int)])
}

/// How long ago mtime is from now: "just now", "5 min ago"... a date past
/// 30 days; "" for no time
pub fn dir_summary_format_age(mtime: i64, now: i64) -> Vec<u8> {
    if mtime <= 0 {
        return Vec::new();
    }
    let delta = now.wrapping_sub(mtime);
    if delta < 60 {
        return tr("just now").as_bytes().to_vec(); // includes dates slightly in the future
    }
    if delta < 3600 {
        return printf_int(&tr("%d min ago"), delta / 60);
    }
    if delta < 86400 {
        return printf_int(&tr("%d h ago"), delta / 3600);
    }
    if delta < 2 * 86400 {
        return tr("yesterday").as_bytes().to_vec();
    }
    if delta < 30 * 86400 {
        return printf_int(&tr("%d days ago"), delta / 86400);
    }
    gtk4::glib::DateTime::from_unix_local(mtime)
        .ok()
        .and_then(|dt| dt.format("%Y-%m-%d").ok())
        .map_or(Vec::new(), |t| t.as_str().as_bytes().to_vec())
}

/// g_utf8_next_char(): the length of the sequence a lead byte starts
fn skip(lead: u8) -> usize {
    match lead {
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        0xf8..=0xfb => 5,
        0xfc..=0xfd => 6,
        _ => 1,
    }
}

/// Byte offset of each character of s (up to a NUL), then where it ends
fn char_starts(s: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut p = 0;
    while p < s.len() && s[p] != 0 {
        out.push(p);
        p += skip(s[p]);
    }
    out.push(p.min(s.len()));
    out
}

/// Characters of text (up to a NUL) as g_utf8_strlen() counts them
pub fn dir_summary_strlen(text: &[u8]) -> c_long {
    (char_starts(text).len() - 1) as c_long
}

/// text padded with spaces to width characters (on the left when
/// align_right), or cut to width - 1 and an ellipsis; "" for a width of 0
pub fn dir_summary_pad(text: &[u8], width: c_long, align_right: bool) -> Vec<u8> {
    if width <= 0 {
        return Vec::new();
    }
    let starts = char_starts(text);
    let bytes = &text[..starts[starts.len() - 1]];
    let len = (starts.len() - 1) as c_long;
    if len > width {
        // Keep width - 1 characters and an ellipsis
        let mut out = bytes[..starts[(width - 1) as usize]].to_vec();
        out.extend_from_slice("…".as_bytes());
        return out;
    }
    let pad = vec![b' '; (width - len) as usize];
    if align_right {
        [&pad[..], bytes].concat()
    } else {
        [bytes, &pad[..]].concat()
    }
}
