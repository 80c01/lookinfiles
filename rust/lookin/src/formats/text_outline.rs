//! A text shown as written, with what a parser found in it
//! (src/formats/text_outline.h)

use crate::capi::preview_doc::{self as pd, preview_doc_add_fold, preview_doc_add_path, preview_doc_note, preview_fold_is_folded, PreviewDoc, PreviewFold};
use crate::gettext::{ntr, tr};
use crate::glib::{self, Gboolean};
use std::ffi::{c_char, c_int, c_uint, CString};

/// TEXT_OUTLINE_MAX_LINES
const MAX_LINES: usize = 10000;
const KEYS: c_int = 0;
const STYLE_COMMENT: c_int = 15;
const STYLE_OUTLINE1: c_int = 42;
/// PREVIEW_FOLD_AUTO, PREVIEW_FOLD_OPEN
const FOLD_AUTO: c_int = 0;
const FOLD_OPEN: c_int = c_int::MAX;

/// TextOutlineBlock
#[repr(C)]
pub struct TextOutlineBlock {
    pub first: c_uint,
    pub last: c_uint,
    pub id: *mut c_char,
    pub depth: c_int,
    pub kind: c_int,
    pub count: c_uint,
    pub ellipsis: Gboolean,
}

#[derive(Clone, Copy)]
struct Token {
    start: usize,
    end: usize,
    style: c_int,
}

/// TextOutline (opaque to C)
pub struct TextOutline {
    text: *const u8,
    len: usize,
    line_starts: Vec<usize>,
    tokens: Vec<Token>,
    headings: Vec<Token>,
    blocks: Vec<TextOutlineBlock>,
    line_paths: Vec<Option<CString>>,
}

impl TextOutline {
    fn text(&self) -> &[u8] {
        if self.len == 0 {
            &[]
        } else {
            // SAFETY: the caller keeps the text alive for the outline
            unsafe { std::slice::from_raw_parts(self.text, self.len) }
        }
    }

    fn line_at(&self, pos: usize) -> usize {
        let (mut lo, mut hi) = (0, self.line_starts.len());
        while lo + 1 < hi {
            let mid = lo + (hi - lo) / 2;
            if self.line_starts[mid] <= pos {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    }
}

impl Drop for TextOutline {
    fn drop(&mut self) {
        for b in &self.blocks {
            // SAFETY: from strdup()
            unsafe { glib::g_free(b.id.cast()) };
        }
    }
}

/// # Safety
/// `text` holds len bytes and outlives the outline.
#[no_mangle]
pub unsafe extern "C" fn text_outline_new(text: *const c_char, len: usize) -> *mut TextOutline {
    let mut o = TextOutline {
        text: text.cast(),
        len: if text.is_null() { 0 } else { len },
        line_starts: Vec::new(),
        tokens: Vec::new(),
        headings: Vec::new(),
        blocks: Vec::new(),
        line_paths: Vec::new(),
    };
    let t = o.text();
    let mut starts = Vec::new();
    for i in 0..=t.len() {
        if i == 0 || t[i - 1] == b'\n' {
            if i == t.len() && i > 0 {
                break; // no line after the final break
            }
            starts.push(i);
        }
    }
    o.line_paths = starts.iter().map(|_| None).collect();
    o.line_starts = starts;
    Box::into_raw(Box::new(o))
}

/// # Safety
/// `o` is NULL or from text_outline_new().
#[no_mangle]
pub unsafe extern "C" fn text_outline_free(o: *mut TextOutline) {
    if !o.is_null() {
        drop(Box::from_raw(o));
    }
}

/// # Safety
/// `o` is from text_outline_new().
#[no_mangle]
pub unsafe extern "C" fn text_outline_n_lines(o: *const TextOutline) -> c_uint {
    (*o).line_starts.len() as c_uint
}

/// # Safety
/// `o` is from text_outline_new().
#[no_mangle]
pub unsafe extern "C" fn text_outline_line_at(o: *const TextOutline, pos: usize) -> c_uint {
    (*o).line_at(pos) as c_uint
}

/// # Safety
/// `o` is from text_outline_new().
#[no_mangle]
pub unsafe extern "C" fn text_outline_line_start(o: *const TextOutline, line: c_uint) -> usize {
    (*o).line_starts.get(line as usize).copied().unwrap_or((*o).len)
}

/// # Safety
/// `o` is from text_outline_new().
#[no_mangle]
pub unsafe extern "C" fn text_outline_add_token(o: *mut TextOutline, start: usize, end: usize, style: c_int) {
    if end > start {
        (*o).tokens.push(Token { start, end, style });
    }
}

/// # Safety
/// `o` is from text_outline_new(); `path` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn text_outline_set_path(o: *mut TextOutline, pos: usize, path: *const c_char) {
    let o = &mut *o;
    let line = o.line_at(pos);
    if let Some(slot @ None) = o.line_paths.get_mut(line) {
        *slot = glib::cstr(path).map(|p| CString::new(p).unwrap_or_default());
    }
}

/// # Safety
/// `o` is from text_outline_new().
#[no_mangle]
pub unsafe extern "C" fn text_outline_add_heading(o: *mut TextOutline, start: usize, end: usize, level: c_int) {
    if end > start {
        (*o).headings.push(Token { start, end, style: STYLE_OUTLINE1 + level.clamp(1, 6) - 1 });
    }
}

/// # Safety
/// `o` is from text_outline_new(); `id` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn text_outline_add_block(
    o: *mut TextOutline,
    first: c_uint,
    last: c_uint,
    id: *const c_char,
    depth: c_int,
    kind: c_int,
    count: c_uint,
    ellipsis: Gboolean,
) -> c_uint {
    let id = glib::cstr(id).map_or(std::ptr::null_mut(), glib::strdup);
    (*o).blocks.push(TextOutlineBlock { first, last, id, depth, kind, count, ellipsis });
    ((*o).blocks.len() - 1) as c_uint
}

/// # Safety
/// `o` is from text_outline_new(); index names a block.
#[no_mangle]
pub unsafe extern "C" fn text_outline_block(o: *mut TextOutline, index: c_uint) -> *mut TextOutlineBlock {
    (*o).blocks.as_mut_ptr().add(index as usize)
}

/// # Safety
/// `o` is from text_outline_new(); `fold` is NULL or a PreviewFold.
#[no_mangle]
pub unsafe extern "C" fn text_outline_level(o: *mut TextOutline, fold: *const PreviewFold) -> c_int {
    if let Some(f) = fold.as_ref().filter(|f| f.level != FOLD_AUTO) {
        return f.level;
    }
    let o = &*o;
    let n_lines = o.line_starts.len() as u64;
    if n_lines < MAX_LINES as u64 {
        return FOLD_OPEN;
    }
    let max_depth = o.blocks.iter().map(|b| b.depth).fold(0, c_int::max);
    for level in (2..=max_depth).rev() {
        // the blocks at this depth fold, and those inside them
        let hidden: u64 = o.blocks.iter().filter(|b| b.depth == level).map(|b| b.last.wrapping_sub(b.first) as u64).sum();
        if n_lines.wrapping_sub(hidden) < MAX_LINES as u64 {
            return level;
        }
    }
    1
}

/// Spans of the ranges (from *next on) that reach [start, end)
unsafe fn apply_ranges(doc: *mut PreviewDoc, text: &[u8], ranges: &[Token], next: &mut usize, start: usize, end: usize, base: c_int) {
    while *next < ranges.len() && ranges[*next].end <= start {
        *next += 1;
    }
    for token in &ranges[*next..] {
        if token.start >= end {
            break;
        }
        let (a, b) = (token.start.max(start), token.end.min(end));
        if b > a {
            let from = base + glib::utf8_strlen(&text[start..a]) as c_int;
            let to = from + glib::utf8_strlen(&text[a..b]) as c_int;
            pd::preview_doc_add_span(doc, from, to, token.style);
        }
    }
}

unsafe fn print_folded(doc: *mut PreviewDoc, block: &TextOutlineBlock) {
    let n = block.count as u64;
    let format = if block.kind == KEYS { ntr("  %u key", "  %u keys", n) } else { ntr("  %u item", "  %u items", n) };
    let count = glib::printf_u(&format, &[block.count]);
    let start = pd::preview_doc_offset(doc);
    pd::append(doc, if block.ellipsis != 0 { "…".as_bytes() } else { b"" });
    pd::append(doc, &count);
    pd::preview_doc_add_span(doc, start, pd::preview_doc_offset(doc), STYLE_COMMENT);
}

/// # Safety
/// `o` is from text_outline_new(); `doc` a PreviewDoc; `fold` NULL or a
/// PreviewFold.
#[no_mangle]
pub unsafe extern "C" fn text_outline_print(o: *mut TextOutline, doc: *mut PreviewDoc, fold: *const PreviewFold, level: c_int) -> Gboolean {
    let o = &mut *o;
    o.blocks.sort_by(|x, y| x.first.cmp(&y.first).then(x.depth.cmp(&y.depth)));
    o.headings.sort_by(|x, y| x.start.cmp(&y.start));
    let text = o.text();
    let mut pending: Vec<(usize, c_int)> = Vec::new(); // open blocks shown: index, start
    let (mut next_token, mut next_heading, mut b, mut shown) = (0usize, 0usize, 0usize, 0usize);
    let mut stopped = false;
    let n_lines = o.line_starts.len();
    let mut i = 0;
    while i < n_lines {
        if shown >= MAX_LINES {
            stopped = true;
            break;
        }
        shown += 1;
        let line_start = pd::preview_doc_offset(doc);
        if let Some(path) = &o.line_paths[i] {
            preview_doc_add_path(doc, line_start, path.as_ptr());
        }
        let mut folded: Option<usize> = None;
        while b < o.blocks.len() && o.blocks[b].first as usize == i {
            let block = &o.blocks[b];
            if folded.is_none() && block.last > block.first {
                if preview_fold_is_folded(fold, block.id, block.depth, level) != 0 {
                    folded = Some(b);
                } else {
                    pending.push((b, line_start));
                }
            }
            b += 1;
        }
        let start = o.line_starts[i];
        let mut end = if i + 1 < n_lines { o.line_starts[i + 1] } else { o.len };
        while end > start && (text[end - 1] == b'\n' || text[end - 1] == b'\r') {
            end -= 1;
        }
        pd::append(doc, &text[start..end]);
        apply_ranges(doc, text, &o.tokens, &mut next_token, start, end, line_start);
        apply_ranges(doc, text, &o.headings, &mut next_heading, start, end, line_start);
        match folded {
            Some(f) => {
                let block = &o.blocks[f];
                print_folded(doc, block);
                preview_doc_add_fold(doc, line_start, pd::preview_doc_offset(doc), block.id, 1);
                i = block.last as usize + 1;
                while b < o.blocks.len() && (o.blocks[b].first as usize) < i {
                    b += 1;
                }
            }
            None => i += 1,
        }
        let mut k = pending.len();
        while k > 0 {
            k -= 1;
            let (index, open_start) = pending[k];
            if (o.blocks[index].last as usize) < i {
                preview_doc_add_fold(doc, open_start, pd::preview_doc_offset(doc), o.blocks[index].id, 0);
                pending.remove(k);
            }
        }
        pd::append(doc, b"\n");
    }
    if stopped {
        let note = CString::new(glib::printf_u(&tr("… (stopped after %u lines)"), &[MAX_LINES as c_uint])).unwrap_or_default();
        preview_doc_note(doc, note.as_ptr());
    }
    stopped as Gboolean
}
