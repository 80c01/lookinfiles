//! Unified diffs and patches for the preview (src/formats/diff_view.h)

use crate::preview::preview_doc::{
    self as pd, preview_doc_append, preview_text_width, PreviewDoc, STYLE_ADDED, STYLE_BOLD, STYLE_DIM, STYLE_ERROR, STYLE_FILE, STYLE_HUNK, STYLE_PLAIN,
    STYLE_REMOVED, STYLE_SUCCESS, STYLE_TITLE,
};
use crate::gettext::ntr;
use crate::glib::{self, cstr, strdup, GArray, Gboolean};
use std::ffi::{c_char, c_int, c_uint, CString};
use std::ptr::null_mut;

/// DiffFileStat
#[repr(C)]
pub struct DiffFileStat {
    pub path: *mut c_char,
    pub added: c_uint,
    pub removed: c_uint,
    pub binary: Gboolean,
}

/// DiffSummary
#[repr(C)]
pub struct DiffSummary {
    pub files: *mut GArray,
    pub subject: *mut c_char,
    pub added: c_uint,
    pub removed: c_uint,
}

#[derive(Clone, Copy, PartialEq)]
enum Line {
    Text,
    File,
    Meta,
    Hunk,
    Context,
    Added,
    Removed,
    NoNewline,
    Binary,
}

#[derive(Default)]
struct State {
    old_left: i32,
    new_left: i32,
    in_file: bool,
}

/// A file of the summary
#[derive(Debug, Default, PartialEq)]
pub struct FileStat {
    pub path: Vec<u8>,
    pub added: u32,
    pub removed: u32,
    pub binary: bool,
}

/// The summary of a diff
#[derive(Debug, Default, PartialEq)]
pub struct Summary {
    pub files: Vec<FileStat>,
    pub subject: Option<Vec<u8>>,
    pub added: u32,
    pub removed: u32,
}

/// "@@ -a,b +c,d @@": the old and new line counts (1 when omitted)
fn parse_hunk(line: &[u8]) -> Option<(i32, i32)> {
    let p = line.strip_prefix(b"@@ -")?;
    let count = |s: &[u8]| -> (i32, usize) {
        let (_, n) = glib::strtol(s);
        if s.get(n) == Some(&b',') {
            let (v, m) = glib::strtol(&s[n + 1..]);
            (v as i32, if m == 0 { n } else { n + 1 + m })
        } else {
            (1, n)
        }
    };
    let (old, end) = count(p);
    let rest = &p[end..];
    let plus = rest.windows(2).position(|w| w == b" +")?;
    let (new, _) = count(&rest[plus + 2..]);
    Some((old, new))
}

fn classify(st: &mut State, line: &[u8]) -> Line {
    let first = line.first().copied().unwrap_or(0);
    if st.old_left > 0 || st.new_left > 0 {
        match first {
            b'+' => {
                st.new_left -= 1;
                return Line::Added;
            }
            b'-' => {
                st.old_left -= 1;
                return Line::Removed;
            }
            b' ' | 0 => {
                st.old_left -= 1;
                st.new_left -= 1;
                return Line::Context;
            }
            b'\\' => return Line::NoNewline,
            _ => {
                // hunk shorter than announced
                st.old_left = 0;
                st.new_left = 0;
            }
        }
    }
    if let Some((old, new)) = parse_hunk(line) {
        st.old_left = old;
        st.new_left = new;
        st.in_file = true;
        return Line::Hunk;
    }
    if first == b'\\' {
        return Line::NoNewline;
    }
    let has = |p: &str| line.starts_with(p.as_bytes());
    if has("diff ") || has("Index: ") {
        st.in_file = true;
        return Line::File;
    }
    if has("--- ") || has("+++ ") {
        st.in_file = true;
        return Line::Meta;
    }
    if has("Binary files ") || has("GIT binary patch") {
        return Line::Binary;
    }
    const META: [&str; 10] =
        ["index ", "new file mode", "deleted file mode", "old mode", "new mode", "similarity index", "dissimilarity index", "rename ", "copy ", "===="];
    if st.in_file && META.iter().any(|p| has(p)) {
        return Line::Meta;
    }
    if has("From ") || has("-- ") {
        st.in_file = false; // next patch of a series, or the signature
    }
    Line::Text
}

/// Path of a "--- a/x" / "+++ b/x" line: prefix stripped, date after a tab dropped
fn header_path(line: &[u8]) -> Vec<u8> {
    let p = &line[4..];
    let p = &p[..p.iter().position(|&c| c == b'\t').unwrap_or(p.len())];
    let p = &p[..p.iter().rposition(|&c| !glib::is_space(c)).map_or(0, |e| e + 1)];
    match p {
        [b'a' | b'b', b'/', rest @ ..] => rest.to_vec(),
        _ => p.to_vec(),
    }
}

/// Path of "diff --git a/x b/y" (y) or "Index: x"
fn file_line_path(line: &[u8]) -> Vec<u8> {
    if let Some(rest) = line.strip_prefix(b"Index: ") {
        return glib::strip(rest).to_vec();
    }
    let b = line.windows(3).position(|w| w == b" b/");
    if let (true, Some(b)) = (line.starts_with(b"diff --git "), b) {
        return line[b + 3..].to_vec();
    }
    line.iter().rposition(|&c| c == b' ').map_or(line.to_vec(), |l| line[l + 1..].to_vec())
}

/// The lines of text, a final '\r' of each dropped
fn lines(text: &[u8]) -> Vec<&[u8]> {
    text.split(|&c| c == b'\n').map(|l| l.strip_suffix(b"\r").unwrap_or(l)).collect()
}

pub fn summarize(text: &[u8]) -> Option<Summary> {
    let mut s = Summary::default();
    let mut st = State::default();
    let (mut hunks, mut file_from_header) = (false, false); // current file came from diff/Index:
    for line in lines(text) {
        let ty = classify(&mut st, line);
        match ty {
            Line::File => {
                s.files.push(FileStat { path: file_line_path(line), ..Default::default() });
                file_from_header = true;
            }
            Line::Meta => {
                if line.starts_with(b"--- ") && !file_from_header {
                    s.files.push(FileStat { path: header_path(line), ..Default::default() });
                } else if line.starts_with(b"+++ ") {
                    if let Some(f) = s.files.last_mut() {
                        let path = header_path(line);
                        if path != b"/dev/null" {
                            f.path = path;
                        }
                        file_from_header = false;
                    }
                }
            }
            Line::Hunk => {
                hunks = true;
                file_from_header = false;
            }
            Line::Added => {
                if let Some(f) = s.files.last_mut() {
                    f.added = f.added.wrapping_add(1);
                }
                s.added = s.added.wrapping_add(1);
            }
            Line::Removed => {
                if let Some(f) = s.files.last_mut() {
                    f.removed = f.removed.wrapping_add(1);
                }
                s.removed = s.removed.wrapping_add(1);
            }
            Line::Binary => {
                if let Some(f) = s.files.last_mut() {
                    f.binary = true;
                }
            }
            Line::Text => {
                if s.subject.is_none() {
                    s.subject = line.strip_prefix(b"Subject: ").map(<[u8]>::to_vec);
                }
            }
            _ => {}
        }
    }
    let binary = s.files.iter().any(|f| f.binary);
    (!s.files.is_empty() && (hunks || binary)).then_some(s)
}

/// # Safety
/// `text` is NULL or a C string (len 0: empty).
#[no_mangle]
pub unsafe extern "C" fn diff_summarize(text: *const c_char, len: usize) -> *mut DiffSummary {
    let text = if len > 0 { cstr(text).unwrap_or_default() } else { &[] };
    let Some(s) = summarize(text) else { return null_mut() };
    let files = glib::g_array_new(0, 1, std::mem::size_of::<DiffFileStat>() as u32);
    for f in &s.files {
        let cf = DiffFileStat { path: strdup(&f.path), added: f.added, removed: f.removed, binary: f.binary as Gboolean };
        glib::g_array_append_vals(files, (&cf as *const DiffFileStat).cast(), 1);
    }
    let out = glib::g_malloc0(std::mem::size_of::<DiffSummary>()) as *mut DiffSummary;
    *out = DiffSummary { files, subject: s.subject.as_ref().map_or(null_mut(), |v| strdup(v)), added: s.added, removed: s.removed };
    out
}

extern "C" {
    fn g_array_free(array: *mut GArray, free_segment: Gboolean) -> *mut c_char;
}

/// # Safety
/// `summary` is NULL or from diff_summarize().
#[no_mangle]
pub unsafe extern "C" fn diff_summary_free(summary: *mut DiffSummary) {
    if summary.is_null() {
        return;
    }
    let files = (*summary).files;
    for i in 0..(*files).len as usize {
        glib::g_free((*((*files).data as *mut DiffFileStat).add(i)).path.cast());
    }
    g_array_free(files, 1);
    glib::g_free((*summary).subject.cast());
    glib::g_free(summary.cast());
}

unsafe fn append(doc: *mut PreviewDoc, style: c_int, text: &[u8]) {
    let t = CString::new(glib::until_nul(text)).unwrap_or_default();
    preview_doc_append(doc, style, t.as_ptr());
}

fn text_width(text: &[u8]) -> u32 {
    let t = CString::new(glib::until_nul(text)).unwrap_or_default();
    // SAFETY: t is a C string
    unsafe { preview_text_width(t.as_ptr()) }
}

unsafe fn append_counts(doc: *mut PreviewDoc, added: u32, removed: u32) {
    append(doc, STYLE_SUCCESS, format!("+{added}").as_bytes());
    append(doc, STYLE_PLAIN, b" ");
    append(doc, STYLE_ERROR, format!("−{removed}").as_bytes());
}

unsafe fn append_summary(doc: *mut PreviewDoc, s: &Summary) {
    if let Some(subject) = &s.subject {
        append(doc, STYLE_TITLE, subject);
        pd::append(doc, b"\n");
    }
    let start = pd::preview_doc_offset(doc);
    let n = s.files.len() as u32;
    append(doc, STYLE_PLAIN, &glib::printf_u(&ntr("%u file changed, ", "%u files changed, ", n as u64), &[n]));
    append_counts(doc, s.added, s.removed);
    pd::append(doc, b"\n");
    pd::preview_doc_add_span(doc, start, pd::preview_doc_offset(doc), STYLE_BOLD);
    let width = s.files.iter().map(|f| text_width(&f.path)).max().unwrap_or(0).min(60);
    for f in &s.files {
        append(doc, STYLE_PLAIN, b"  ");
        append(doc, STYLE_FILE, &f.path);
        for _ in text_width(&f.path)..width + 2 {
            pd::append(doc, b" ");
        }
        if f.binary {
            append(doc, STYLE_DIM, b"binary");
        } else {
            append_counts(doc, f.added, f.removed);
        }
        pd::append(doc, b"\n");
    }
    pd::append(doc, b"\n");
}

/// # Safety
/// `doc` is a PreviewDoc; `text` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn diff_view_append(doc: *mut PreviewDoc, text: *const c_char, len: usize) -> Gboolean {
    let all = cstr(text).unwrap_or_default();
    let Some(summary) = summarize(if len > 0 { all } else { &[] }) else { return 0 };
    append_summary(doc, &summary);
    let mut st = State::default();
    let mut ls = lines(all);
    if all.is_empty() || all.ends_with(b"\n") {
        ls.pop(); // text ends with a line break
    }
    for (i, &line) in ls.iter().enumerate() {
        let style = match classify(&mut st, line) {
            Line::File => {
                if i > 0 && !ls[i - 1].is_empty() {
                    pd::append(doc, b"\n");
                }
                STYLE_FILE
            }
            Line::Meta | Line::NoNewline | Line::Binary => STYLE_DIM,
            Line::Hunk => STYLE_HUNK,
            Line::Added => STYLE_ADDED,
            Line::Removed => STYLE_REMOVED,
            Line::Text if line.starts_with(b"Subject: ") => STYLE_BOLD,
            Line::Text if line.starts_with(b"From ") || line.starts_with(b"From: ") || line.starts_with(b"Date: ") => STYLE_DIM,
            _ => STYLE_PLAIN,
        };
        // Whole-line backgrounds cover the line break too
        let start = pd::preview_doc_offset(doc);
        pd::append(doc, line);
        pd::append(doc, b"\n");
        pd::preview_doc_add_span(doc, start, pd::preview_doc_offset(doc), style);
    }
    1
}
