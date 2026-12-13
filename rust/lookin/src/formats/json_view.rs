//! JSON pretty-printing for the preview (src/formats/json_view.h)

use crate::preview::preview_doc::{self as pd, PreviewDoc, PreviewFold};
use crate::formats::data_tree::{self as dt, DataTreeNode};
use crate::gettext::{ntr, tr};
use crate::glib::{self, cstring, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

/// Most lines written; the rest is replaced by a note
const MAX_LINES: u32 = 10000;
const MAX_DEPTH: u32 = 256;
const STYLE_KEY: c_int = pd::STYLE_KEY;
const STYLE_STRING: c_int = 12;
const STYLE_NUMBER: c_int = 13;
const STYLE_KEYWORD: c_int = 14;
const STYLE_COMMENT: c_int = pd::STYLE_COMMENT;
const TREE_OBJECT: c_int = 0;
const TREE_ARRAY: c_int = 1;
const TREE_VALUE: c_int = 2;
const IO_ERROR_INVALID_DATA: c_int = 35;

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_ascii_strtoull(nptr: *const c_char, endptr: *mut *mut c_char, base: c_uint) -> u64;
    fn g_ascii_strtod(nptr: *const c_char, endptr: *mut *mut c_char) -> f64;
    fn g_unichar_validate(ch: u32) -> Gboolean;
    fn preview_doc_count(n: u64) -> *mut c_char;
    fn preview_doc_append_doc(doc: *mut PreviewDoc, other: *const PreviewDoc);
}

/// JsonViewInfo
#[repr(C)]
pub struct JsonViewInfo {
    lines: Gboolean,
    n_values: c_uint,
    root: c_char,
    n_root_items: c_uint,
    level: c_int,
    cut: Gboolean,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Object = 0,
    Array = 1,
    String = 2,
    Number = 3,
    Keyword = 4,
}

/// A JsonValue: its token and key point into the parsed text, which the
/// caller keeps alive
pub struct JsonValue {
    kind: Kind,
    /// Raw token (strings with their quotes)
    text: *const u8,
    len: usize,
    /// Member name as written (quoted or not), or NULL
    key: *const u8,
    key_len: usize,
    /// Objects and arrays
    children: Option<Vec<Box<JsonValue>>>,
    /// Container that the end of a cut text left open
    cut: bool,
}

fn raw<'a>(p: *const u8, len: usize) -> &'a [u8] {
    if p.is_null() || len == 0 {
        &[]
    } else {
        // SAFETY: p points to len bytes of the text the caller keeps alive
        unsafe { std::slice::from_raw_parts(p, len) }
    }
}

impl JsonValue {
    fn token(&self) -> &[u8] {
        raw(self.text, self.len)
    }

    fn key(&self) -> Option<&[u8]> {
        (!self.key.is_null()).then(|| raw(self.key, self.key_len))
    }

    fn is_scalar(&self) -> bool {
        self.children.is_none()
    }

    fn items(&self) -> &[Box<JsonValue>] {
        self.children.as_deref().unwrap_or(&[])
    }
}

// --- Parsing ---

struct Parser<'a> {
    text: &'a [u8],
    /// May go one past the end after a backslash ending the text, as in C
    pos: usize,
    error: *mut *mut c_void,
    /// The text stops before the end of the file
    cut: bool,
    /// Parsing reached the end of the cut text
    at_cut: bool,
}

fn is_word_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$' | b'-' | b'+' | b'.')
}

impl<'a> Parser<'a> {
    fn new(text: &'a [u8], cut: bool, error: *mut *mut c_void) -> Self {
        Self { text, pos: 0, error, cut, at_cut: false }
    }

    fn at(&self, i: usize) -> Option<u8> {
        self.text.get(i).copied()
    }

    fn more(&self) -> bool {
        self.pos < self.text.len()
    }

    fn fail(&mut self, what: &CStr) -> bool {
        // SAFETY: error is NULL or a GError location
        if !self.error.is_null() && unsafe { (*self.error).is_null() } {
            let (mut line, mut col) = (1u32, 1u32);
            for &c in &self.text[..self.pos.min(self.text.len())] {
                if c == b'\n' {
                    line = line.wrapping_add(1);
                    col = 1;
                } else {
                    col = col.wrapping_add(1);
                }
            }
            // SAFETY: a format taking two unsigned ints and a string
            let message = unsafe { glib::take(glib::g_strdup_printf(tr("line %1$u, column %2$u: %3$s").as_ptr(), line, col, what.as_ptr())) }.unwrap_or_default();
            let message = cstring(&message);
            // SAFETY: as above
            unsafe { g_set_error_literal(self.error, g_io_error_quark(), IO_ERROR_INVALID_DATA, message.as_ptr()) };
        }
        false
    }

    /// At the end of a cut text: what is open stops here, without an error
    fn at_cut(&mut self) -> bool {
        if self.cut && self.pos >= self.text.len() {
            self.at_cut = true;
        }
        self.at_cut
    }

    /// Skip blanks and comments; stop_at_newline: stop before a line break
    fn skip_space(&mut self, stop_at_newline: bool) {
        while let Some(c) = self.at(self.pos) {
            if c == b'\n' && stop_at_newline {
                return;
            }
            if matches!(c, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else if c == b'/' && self.at(self.pos + 1) == Some(b'/') {
                while self.at(self.pos).is_some_and(|c| c != b'\n') {
                    self.pos += 1;
                }
            } else if c == b'/' && self.at(self.pos + 1) == Some(b'*') {
                // g_strstr_len(): the search also stops at a NUL
                let from = self.pos + 2;
                let rest = &self.text[from..];
                let rest = &rest[..rest.iter().position(|&b| b == 0).unwrap_or(rest.len())];
                self.pos = match rest.windows(2).position(|w| w == b"*/") {
                    Some(i) => from + i + 2,
                    None => self.text.len(),
                };
            } else if c == 0xEF && self.pos + 2 < self.text.len() && self.text[self.pos + 1] == 0xBB && self.text[self.pos + 2] == 0xBF {
                self.pos += 3; // byte order mark
            } else {
                return;
            }
        }
    }

    fn scan_string(&mut self) -> bool {
        let quote = self.text[self.pos];
        self.pos += 1;
        while let Some(c) = self.at(self.pos) {
            if c == b'\\' {
                self.pos += 2;
                continue;
            }
            self.pos += 1;
            if c == quote {
                return true;
            }
            if c == b'\n' {
                break;
            }
        }
        if self.at_cut() {
            return false;
        }
        self.fail(&tr("unterminated string"))
    }

    fn leaf(&self, kind: Kind, start: usize) -> Box<JsonValue> {
        Box::new(JsonValue { kind, text: self.text[start..].as_ptr(), len: self.pos - start, key: null(), key_len: 0, children: None, cut: false })
    }

    fn parse_container(&mut self, depth: u32) -> Option<Box<JsonValue>> {
        let object = self.text[self.pos] == b'{';
        let close = if object { b'}' } else { b']' };
        let mut node = Box::new(JsonValue {
            kind: if object { Kind::Object } else { Kind::Array },
            text: null(),
            len: 0,
            key: null(),
            key_len: 0,
            children: Some(Vec::new()),
            cut: false,
        });
        self.pos += 1;
        loop {
            self.skip_space(false);
            if self.at_cut() {
                node.cut = true;
                return Some(node);
            }
            if !self.more() {
                self.fail(&if object { tr("missing }") } else { tr("missing ]") });
                return None;
            }
            if self.text[self.pos] == close {
                self.pos += 1;
                return Some(node);
            }
            let (mut key, mut key_len) = (null(), 0);
            if object {
                let start = self.pos;
                let c = self.text[self.pos];
                if c == b'"' || c == b'\'' {
                    if !self.scan_string() {
                        if self.at_cut {
                            node.cut = true;
                            return Some(node);
                        }
                        return None;
                    }
                } else {
                    while self.at(self.pos).is_some_and(is_word_char) {
                        self.pos += 1;
                    }
                    if self.pos == start {
                        self.fail(&tr("expected a member name"));
                        return None;
                    }
                }
                key = self.text[start..].as_ptr();
                key_len = self.pos - start;
                self.skip_space(false);
                if self.at_cut() {
                    node.cut = true;
                    return Some(node);
                }
                if self.at(self.pos) != Some(b':') {
                    self.fail(&tr("expected :"));
                    return None;
                }
                self.pos += 1;
            }
            let Some(mut child) = self.parse_value(depth + 1) else {
                if self.at_cut {
                    node.cut = true;
                    return Some(node);
                }
                return None;
            };
            child.key = key;
            child.key_len = key_len;
            let child_cut = child.cut;
            if let Some(children) = node.children.as_mut() {
                children.push(child);
            }
            if child_cut {
                node.cut = true;
                return Some(node);
            }
            self.skip_space(false);
            match self.at(self.pos) {
                Some(b',') => self.pos += 1,
                Some(c) if c != close => {
                    self.fail(&if object { tr("expected , or }") } else { tr("expected , or ]") });
                    return None;
                }
                _ => {}
            }
        }
    }

    fn parse_value(&mut self, depth: u32) -> Option<Box<JsonValue>> {
        self.skip_space(false);
        if self.at_cut() {
            return None;
        }
        if !self.more() {
            self.fail(&tr("expected a value"));
            return None;
        }
        if depth > MAX_DEPTH {
            self.fail(&tr("nested too deeply"));
            return None;
        }
        let c = self.text[self.pos];
        if c == b'{' || c == b'[' {
            return self.parse_container(depth);
        }
        let start = self.pos;
        let kind;
        if c == b'"' || c == b'\'' {
            if !self.scan_string() {
                return None;
            }
            kind = Kind::String;
        } else if c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.') {
            while self.at(self.pos).is_some_and(is_word_char) {
                self.pos += 1;
            }
            kind = Kind::Number;
        } else if c.is_ascii_alphabetic() {
            while self.at(self.pos).is_some_and(|c| c.is_ascii_alphabetic()) {
                self.pos += 1;
            }
            if self.at_cut() {
                return None; // the word may go on after the cut
            }
            let w = &self.text[start..self.pos];
            if !matches!(w, b"true" | b"null" | b"false" | b"NaN" | b"Infinity") {
                self.pos = start;
                self.fail(&tr("unexpected word"));
                return None;
            }
            kind = Kind::Keyword;
        } else {
            self.fail(&tr("unexpected character"));
            return None;
        }
        if self.at_cut() {
            return None; // a number may go on after the cut
        }
        Some(self.leaf(kind, start))
    }
}

/// The values of a document (several for JSON Lines), None with error set
/// when it is not JSON; the flag: the cut text ended inside a value
fn parse_document(text: &[u8], cut: bool, error: *mut *mut c_void) -> Option<(Vec<Box<JsonValue>>, bool)> {
    let mut p = Parser::new(text, cut, error);
    let mut values = Vec::new();
    let mut ok = true;
    loop {
        p.skip_space(false);
        if !p.more() {
            break;
        }
        let Some(node) = p.parse_value(0) else {
            ok = p.at_cut; // a value cut before it shows anything
            break;
        };
        let node_cut = node.cut;
        values.push(node);
        if node_cut {
            break;
        }
        // JSON Lines: the next value starts on another line
        p.skip_space(true);
        if p.at(p.pos).is_some_and(|c| c != b'\n') {
            ok = p.fail(&tr("unexpected text after the value"));
            break;
        }
    }
    if ok && values.is_empty() {
        p.at_cut = false;
        ok = p.fail(&tr("empty document"));
    }
    ok.then_some((values, p.at_cut))
}

// --- Printing ---

struct Printer {
    doc: *mut PreviewDoc,
    lines: u32,
    stopped: bool,
    fold: *const PreviewFold,
    /// Fold level in effect (PREVIEW_FOLD_AUTO resolved)
    level: c_int,
    /// Id of the value being printed ("$.a[2]")
    path: Vec<u8>,
    /// Offset of the start of the current line
    line_start: c_int,
    /// Members of the outer object go to the tagbar
    outline: bool,
}

/// Arrays of a few short scalars stay on one line
fn fits_inline(node: &JsonValue) -> bool {
    if node.kind != Kind::Array || node.items().is_empty() || node.cut {
        return false;
    }
    let mut width = 0usize;
    for child in node.items() {
        if !child.is_scalar() {
            return false;
        }
        width += child.len + 2;
    }
    width <= 72
}

/// A container written on several lines (the ones that fold)
fn is_block(node: &JsonValue) -> bool {
    !node.is_scalar() && !node.items().is_empty() && !fits_inline(node)
}

fn is_identifier(name: &[u8]) -> bool {
    match name.split_first() {
        Some((&first, rest)) => {
            (first.is_ascii_alphabetic() || first == b'_' || first == b'$') && rest.iter().all(|&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$')
        }
        None => false,
    }
}

/// Append the path step of a child: ".name", ["odd name"] or [index]
fn path_push(path: &mut Vec<u8>, child: &JsonValue, index: usize) {
    let Some(key) = child.key() else {
        path.extend_from_slice(format!("[{index}]").as_bytes());
        return;
    };
    let quoted = key.len() >= 2 && (key[0] == b'"' || key[0] == b'\'');
    if quoted && is_identifier(&key[1..key.len() - 1]) {
        path.push(b'.');
        path.extend_from_slice(&key[1..key.len() - 1]);
    } else if !quoted && is_identifier(key) {
        path.push(b'.');
        path.extend_from_slice(key);
    } else {
        path.push(b'[');
        if !quoted {
            path.push(b'"');
        }
        path.extend_from_slice(key);
        if !quoted {
            path.push(b'"');
        }
        path.push(b']');
    }
}

fn scalar_style(node: &JsonValue) -> c_int {
    match node.kind {
        Kind::String => STYLE_STRING,
        Kind::Number => STYLE_NUMBER,
        _ => STYLE_KEYWORD,
    }
}

impl Printer {
    unsafe fn newline(&mut self, indent: u32) {
        self.lines += 1;
        if self.lines >= MAX_LINES {
            self.stopped = true;
        }
        pd::append(self.doc, b"\n");
        self.line_start = pd::preview_doc_offset(self.doc);
        for _ in 0..indent {
            pd::append(self.doc, b"  ");
        }
    }

    unsafe fn print_scalar(&mut self, node: &JsonValue) {
        let start = pd::preview_doc_offset(self.doc);
        pd::append(self.doc, node.token());
        pd::preview_doc_add_span(self.doc, start, pd::preview_doc_offset(self.doc), scalar_style(node));
    }

    unsafe fn print_folded(&mut self, node: &JsonValue) {
        let object = node.kind == Kind::Object;
        pd::append(self.doc, if object { "{…}" } else { "[…]" }.as_bytes());
        let start = pd::preview_doc_offset(self.doc);
        let n = node.items().len() as u32;
        let format = if object { ntr("  %u key", "  %u keys", n as u64) } else { ntr("  %u item", "  %u items", n as u64) };
        pd::append(self.doc, glib::until_nul(&glib::printf_u(&format, &[n])));
        pd::preview_doc_add_span(self.doc, start, pd::preview_doc_offset(self.doc), STYLE_COMMENT);
    }

    unsafe fn print_node(&mut self, node: &JsonValue, indent: u32) {
        if self.stopped {
            return;
        }
        let line_start = self.line_start;
        let path = cstring(&self.path);
        pd::preview_doc_add_path(self.doc, line_start, path.as_ptr()); // every value starts its line
        if let Some(key) = node.key() {
            let start = pd::preview_doc_offset(self.doc);
            pd::append(self.doc, key);
            let end = pd::preview_doc_offset(self.doc);
            pd::preview_doc_add_span(self.doc, start, end, STYLE_KEY);
            if self.outline && indent == 1 {
                let quoted = key[0] == b'"' || key[0] == b'\'';
                let (s, e) = if quoted { (start + 1, end - 1) } else { (start, end) };
                pd::preview_doc_add_span(self.doc, s, e, pd::STYLE_OUTLINE1);
            }
            pd::append(self.doc, b": ");
        }
        if node.is_scalar() {
            self.print_scalar(node);
            return;
        }
        let object = node.kind == Kind::Object;
        let items = node.items();
        if items.is_empty() {
            pd::append(self.doc, if object { b"{" } else { b"[" });
            if node.cut {
                pd::preview_doc_append(self.doc, STYLE_COMMENT, c"…".as_ptr());
            } else {
                pd::append(self.doc, if object { b"}" } else { b"]" });
            }
            return;
        }
        if fits_inline(node) {
            pd::append(self.doc, b"[");
            for (i, child) in items.iter().enumerate() {
                if i > 0 {
                    pd::append(self.doc, b", ");
                }
                self.print_scalar(child);
            }
            pd::append(self.doc, b"]");
            return;
        }
        if pd::preview_fold_is_folded(self.fold, path.as_ptr(), indent as c_int, self.level) != 0 {
            self.print_folded(node);
            pd::preview_doc_add_fold(self.doc, line_start, pd::preview_doc_offset(self.doc), path.as_ptr(), 1);
            return;
        }
        pd::append(self.doc, if object { b"{" } else { b"[" });
        let path_len = self.path.len();
        for (i, child) in items.iter().enumerate() {
            if self.stopped {
                break;
            }
            self.newline(indent + 1);
            path_push(&mut self.path, child, i);
            self.print_node(child, indent + 1);
            self.path.truncate(path_len);
            if i + 1 < items.len() {
                pd::append(self.doc, b",");
            }
        }
        if !self.stopped {
            self.newline(indent);
            pd::preview_doc_add_path(self.doc, self.line_start, path.as_ptr());
            if node.cut {
                pd::preview_doc_append(self.doc, STYLE_COMMENT, c"…".as_ptr()); // the rest was not read
            } else {
                pd::append(self.doc, if object { b"}" } else { b"]" });
            }
            pd::preview_doc_add_fold(self.doc, line_start, pd::preview_doc_offset(self.doc), path.as_ptr(), 0);
        }
    }
}

/// Lines added by the blocks at each depth when they are open
fn count_block_lines(node: &JsonValue, depth: usize, per_depth: &mut Vec<u64>) {
    if !is_block(node) {
        return;
    }
    if per_depth.len() <= depth {
        per_depth.resize(depth + 1, 0);
    }
    per_depth[depth] += node.items().len() as u64 + 1;
    for child in node.items() {
        count_block_lines(child, depth + 1, per_depth);
    }
}

/// The level in effect: PREVIEW_FOLD_AUTO opens everything that fits in
/// MAX_LINES, so long documents open folded below some depth
unsafe fn resolve_level(values: &[Box<JsonValue>], fold: *const PreviewFold) -> c_int {
    if !fold.is_null() && (*fold).level != pd::FOLD_AUTO {
        return (*fold).level;
    }
    let mut per_depth = Vec::new();
    for v in values {
        count_block_lines(v, 0, &mut per_depth);
    }
    let base = 2 * values.len() as u64 - 1; // a line per value, blank lines between
    let total = base + per_depth.iter().sum::<u64>();
    let mut level = pd::FOLD_OPEN;
    if total >= MAX_LINES as u64 {
        level = 1;
        let mut lines = base;
        for d in 0..per_depth.len().saturating_sub(1) {
            lines += per_depth[d];
            if lines >= MAX_LINES as u64 {
                break;
            }
            level = d as c_int + 1;
        }
    }
    level
}

/// What the summary line and the fold level need
fn document_info(values: &[Box<JsonValue>], at_end: bool) -> JsonViewInfo {
    let first = &values[0];
    JsonViewInfo {
        lines: (values.len() > 1) as Gboolean,
        n_values: values.len() as c_uint,
        root: match first.kind {
            Kind::Object => b'{' as c_char,
            Kind::Array => b'[' as c_char,
            _ => 0,
        },
        n_root_items: first.children.as_ref().map_or(0, |c| c.len() as c_uint),
        level: 0,
        cut: at_end as Gboolean,
    }
}

unsafe fn note_long(doc: *mut PreviewDoc, fold: *const PreviewFold, level: c_int) {
    if (fold.is_null() || (*fold).level == pd::FOLD_AUTO) && level != pd::FOLD_OPEN {
        pd::preview_doc_note(doc, tr("Long document: the deeper levels are folded (Tab folds or opens a block, Shift+Tab changes the level)").as_ptr());
    }
}

unsafe fn text_slice<'a>(text: *const c_char, len: usize) -> &'a [u8] {
    if text.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(text.cast(), len)
    }
}

/// # Safety
/// `doc` is a PreviewDoc; `text` holds len bytes; `info` NULL or a
/// JsonViewInfo; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn json_view_append(doc: *mut PreviewDoc, text: *const c_char, len: usize, info: *mut JsonViewInfo, error: *mut *mut c_void) -> Gboolean {
    json_view_append_folded(doc, text, len, 0, null(), info, error)
}

/// # Safety
/// As json_view_append(); `fold` is NULL or a PreviewFold.
#[no_mangle]
pub unsafe extern "C" fn json_view_append_folded(doc: *mut PreviewDoc, text: *const c_char, len: usize, cut: Gboolean, fold: *const PreviewFold, info: *mut JsonViewInfo, error: *mut *mut c_void) -> Gboolean {
    let Some((values, at_end)) = parse_document(text_slice(text, len), cut != 0, error) else {
        return 0;
    };
    let mut result = document_info(&values, at_end);
    result.level = resolve_level(&values, fold);
    let (lines, root, level) = (result.lines != 0, result.root, result.level);
    if !info.is_null() {
        *info = result;
    }
    note_long(doc, fold, level);
    let mut pr = Printer {
        doc,
        lines: 0,
        stopped: false,
        fold,
        level,
        path: Vec::new(),
        line_start: pd::preview_doc_offset(doc),
        outline: !lines && root == b'{' as c_char,
    };
    for (i, v) in values.iter().enumerate() {
        if pr.stopped {
            break;
        }
        if i > 0 {
            pd::append(doc, b"\n");
            pr.newline(0);
        }
        pr.path.clear();
        pr.path.push(b'$');
        if lines {
            pr.path.extend_from_slice(format!("[{i}]").as_bytes());
        }
        pr.print_node(v, 0);
    }
    pd::append(doc, b"\n");
    if pr.stopped {
        let note = cstring(&glib::printf_u(&tr("… (stopped after %u lines)"), &[MAX_LINES]));
        pd::preview_doc_note(doc, note.as_ptr());
    }
    1
}

/// The dimmed summary line ("Object · 12 keys"), the note, then body
unsafe fn append_summary(doc: *mut PreviewDoc, info: &JsonViewInfo, note: *const c_char, body: *mut PreviewDoc) {
    pd::set_layout(doc, true, false);
    let lines = info.lines != 0;
    let n = if lines { info.n_values } else { info.n_root_items };
    let count = glib::take(preview_doc_count(n as u64)).unwrap_or_default();
    let format = if lines {
        Some(ntr("JSON Lines · %s record\n", "JSON Lines · %s records\n", info.n_values as u64))
    } else if info.root == b'{' as c_char {
        Some(ntr("Object · %s key\n", "Object · %s keys\n", info.n_root_items as u64))
    } else if info.root == b'[' as c_char {
        Some(ntr("Array · %s item\n", "Array · %s items\n", info.n_root_items as u64))
    } else {
        None
    };
    if let Some(format) = format {
        let line = cstring(&glib::printf_s(&format, &count));
        pd::preview_doc_append(doc, pd::STYLE_DIM, line.as_ptr());
    }
    if !note.is_null() {
        pd::preview_doc_note(doc, note);
    }
    if !pd::text(doc).is_empty() {
        pd::append(doc, b"\n");
    }
    // With its fold points and paths
    preview_doc_append_doc(doc, body);
}

/// # Safety
/// As json_view_append_folded(); `note` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn json_view_build(doc: *mut PreviewDoc, text: *const c_char, len: usize, cut: Gboolean, fold: *const PreviewFold, note: *const c_char, error: *mut *mut c_void) -> Gboolean {
    let body = pd::preview_doc_new();
    let mut info = JsonViewInfo { lines: 0, n_values: 0, root: 0, n_root_items: 0, level: 0, cut: 0 };
    let ok = json_view_append_folded(body, text, len, cut, fold, &mut info, error) != 0;
    if ok {
        append_summary(doc, &info, note, body);
    }
    pd::preview_doc_free(body);
    ok as Gboolean
}

// --- Tree ---

/// The row of node under parent, named key, at path
unsafe fn add_row(parent: *mut DataTreeNode, node: &JsonValue, key: *const c_char, path: &mut Vec<u8>) {
    let kind = match node.kind {
        Kind::Object => TREE_OBJECT,
        Kind::Array => TREE_ARRAY,
        _ => TREE_VALUE,
    };
    let row = dt::data_tree_add(parent, kind, key, cstring(path).as_ptr());
    if kind == TREE_VALUE {
        dt::data_tree_set_value(row, node.text.cast(), node.len as isize, scalar_style(node));
        return;
    }
    if node.cut {
        dt::data_tree_set_cut(row);
    }
    add_children(row, node, path);
}

/// Members by name, items by index
unsafe fn add_children(row: *mut DataTreeNode, node: &JsonValue, path: &mut Vec<u8>) {
    let path_len = path.len();
    for (i, child) in node.items().iter().enumerate() {
        let key = if child.key.is_null() { i.to_string().into_bytes() } else { dup_key(child) };
        path_push(path, child, i);
        add_row(row, child, cstring(&key).as_ptr(), path);
        path.truncate(path_len);
    }
}

/// # Safety
/// As json_view_build().
#[no_mangle]
pub unsafe extern "C" fn json_view_build_tree(doc: *mut PreviewDoc, text: *const c_char, len: usize, cut: Gboolean, fold: *const PreviewFold, note: *const c_char, error: *mut *mut c_void) -> Gboolean {
    let Some((values, at_end)) = parse_document(text_slice(text, len), cut != 0, error) else {
        return 0;
    };
    let info = document_info(&values, at_end);
    let tree = dt::data_tree_new();
    let root = dt::data_tree_root(tree);
    let mut path = b"$".to_vec();
    if info.lines != 0 {
        for (i, v) in values.iter().enumerate() {
            path = format!("$[{i}]").into_bytes();
            let key = cstring(i.to_string().as_bytes());
            add_row(root, v, key.as_ptr(), &mut path);
        }
    } else {
        let value = &values[0];
        if value.children.is_some() {
            add_children(root, value, &mut path); // the members of the document are the first level
            if value.cut {
                dt::data_tree_set_cut(root);
            }
        } else {
            add_row(root, value, null(), &mut path);
        }
    }
    drop(values);
    let body = pd::preview_doc_new();
    let level = dt::data_tree_level(tree, fold);
    note_long(body, fold, level);
    dt::data_tree_print(tree, body, fold, level);
    append_summary(doc, &info, note, body);
    pd::preview_doc_free(body);
    dt::data_tree_free(tree);
    1
}

// --- Reading values ---

/// g_ascii_strtoull(hex, NULL, 16) of the 4 bytes at text[from..]
fn hex4(text: &[u8], from: usize) -> u32 {
    let mut hex = [0u8; 5];
    hex[..4].copy_from_slice(&text[from..from + 4]);
    // SAFETY: a NUL-terminated buffer; (gunichar) cast of the result
    unsafe { g_ascii_strtoull(hex.as_ptr().cast(), null_mut(), 16) as u32 }
}

/// Unescaped content of a quoted string token (may hold a NUL, where C
/// callers stop)
fn unescape_string(text: &[u8]) -> Vec<u8> {
    let len = text.len();
    let mut out = Vec::with_capacity(len);
    let end = len.saturating_sub(1); // closing quote
    let mut i = 1;
    while i < end {
        let c = text[i];
        if c != b'\\' || i + 1 >= end {
            out.push(c);
            i += 1;
            continue;
        }
        i += 1;
        let c = text[i];
        match c {
            b'n' => out.push(b'\n'),
            b't' => out.push(b'\t'),
            b'r' => out.push(b'\r'),
            b'b' => out.push(8),
            b'f' => out.push(12),
            b'u' => {
                if i + 4 <= end && i + 4 <= len {
                    let mut cp = hex4(text, i + 1);
                    i += 4;
                    if (0xD800..=0xDBFF).contains(&cp) && i + 6 < len && text[i + 1] == b'\\' && text[i + 2] == b'u' {
                        let lo = hex4(text, i + 3);
                        if (0xDC00..=0xDFFF).contains(&lo) {
                            cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00);
                            i += 6;
                        }
                    }
                    // SAFETY: a plain function of a code point
                    if unsafe { g_unichar_validate(cp) } != 0 && cp != 0 {
                        if let Some(ch) = char::from_u32(cp) {
                            out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
                        }
                    }
                }
            }
            _ => out.push(c),
        }
        i += 1;
    }
    out
}

fn key_equals(node: &JsonValue, key: &[u8]) -> bool {
    match node.key() {
        None => false,
        Some(k) if k[0] == b'"' || k[0] == b'\'' => k.len() == key.len() + 2 && &k[1..key.len() + 1] == key,
        Some(k) => k == key,
    }
}

fn dup_key(member: &JsonValue) -> Vec<u8> {
    match member.key() {
        Some(k) if k[0] == b'"' || k[0] == b'\'' => unescape_string(k),
        Some(k) => glib::until_nul(k).to_vec(),
        None => Vec::new(),
    }
}

fn dup_string(value: &JsonValue) -> Option<Vec<u8>> {
    if !value.is_scalar() {
        return None;
    }
    Some(if value.kind == Kind::String { unescape_string(value.token()) } else { glib::until_nul(value.token()).to_vec() })
}

/// # Safety
/// `text` holds len bytes, kept alive until json_value_free(); `error` is
/// NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn json_value_parse(text: *const c_char, len: usize, error: *mut *mut c_void) -> *mut JsonValue {
    let mut p = Parser::new(text_slice(text, len), false, error);
    let Some(node) = p.parse_value(0) else {
        return null_mut();
    };
    p.skip_space(false);
    if p.more() {
        p.fail(&tr("unexpected text after the value"));
        return null_mut();
    }
    Box::into_raw(node)
}

/// # Safety
/// `value` is NULL or from json_value_parse().
#[no_mangle]
pub unsafe extern "C" fn json_value_free(value: *mut JsonValue) {
    if !value.is_null() {
        drop(Box::from_raw(value));
    }
}

/// # Safety
/// `value` is a JsonValue (C crashed on NULL: KEYWORD here).
#[no_mangle]
pub unsafe extern "C" fn json_value_get_type(value: *const JsonValue) -> c_int {
    value.as_ref().map_or(Kind::Keyword, |v| v.kind) as c_int
}

/// # Safety
/// `value` is NULL or a JsonValue; `key` a C string.
#[no_mangle]
pub unsafe extern "C" fn json_value_get(value: *const JsonValue, key: *const c_char) -> *const JsonValue {
    let Some(v) = value.as_ref() else {
        return null();
    };
    if v.kind != Kind::Object || key.is_null() {
        return null();
    }
    let key = CStr::from_ptr(key).to_bytes();
    v.items().iter().find(|c| key_equals(c, key)).map_or(null(), |c| &**c as *const JsonValue)
}

/// # Safety
/// `value` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn json_value_get_length(value: *const JsonValue) -> c_uint {
    value.as_ref().and_then(|v| v.children.as_ref()).map_or(0, |c| c.len() as c_uint)
}

/// # Safety
/// `value` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn json_value_get_item(value: *const JsonValue, index: c_uint) -> *const JsonValue {
    match value.as_ref().and_then(|v| v.children.as_ref()).and_then(|c| c.get(index as usize)) {
        Some(c) => &**c,
        None => null(),
    }
}

/// # Safety
/// `member` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn json_value_dup_key(member: *const JsonValue) -> *mut c_char {
    match member.as_ref() {
        Some(m) if !m.key.is_null() => glib::strdup(&dup_key(m)),
        _ => null_mut(),
    }
}

/// # Safety
/// `value` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn json_value_dup_string(value: *const JsonValue) -> *mut c_char {
    value.as_ref().and_then(dup_string).map_or(null_mut(), |s| glib::strdup(&s))
}

/// # Safety
/// `value` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn json_value_dup_text(value: *const JsonValue) -> *mut c_char {
    let Some(v) = value.as_ref() else {
        return null_mut();
    };
    match v.kind {
        Kind::String => json_value_dup_string(v),
        Kind::Array => {
            let mut out = Vec::new();
            for part in v.items().iter().filter_map(|c| dup_string(c)) {
                out.extend_from_slice(glib::until_nul(&part));
            }
            glib::strdup(&out)
        }
        _ => null_mut(),
    }
}

/// # Safety
/// `value` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn json_value_get_number(value: *const JsonValue) -> f64 {
    match value.as_ref() {
        Some(v) if v.kind == Kind::Number => g_ascii_strtod(cstring(v.token()).as_ptr(), null_mut()),
        _ => 0.0,
    }
}

/// json_value_get_type() values (JsonValueType)
pub const OBJECT: c_int = Kind::Object as c_int;
pub const ARRAY: c_int = Kind::Array as c_int;
pub const STRING: c_int = Kind::String as c_int;
pub const NUMBER: c_int = Kind::Number as c_int;
pub const KEYWORD: c_int = Kind::Keyword as c_int;

/// The member key of v (NULL when v is NULL or has none)
///
/// # Safety
/// `v` is NULL or a JsonValue.
pub unsafe fn member(v: *const JsonValue, key: &CStr) -> *const JsonValue {
    json_value_get(v, key.as_ptr())
}

/// A whole number >= 0 member of v, or -1
///
/// # Safety
/// `v` is NULL or a JsonValue.
pub unsafe fn whole_member(v: *const JsonValue, key: &CStr) -> c_int {
    let m = member(v, key);
    if m.is_null() || json_value_get_type(m) != NUMBER {
        return -1;
    }
    let d = json_value_get_number(m);
    if d >= 0.0 && d < c_int::MAX as f64 {
        d as c_int
    } else {
        -1
    }
}

/// text (up to a NUL) as a JSON string, double-quoted
fn append_quoted(out: &mut Vec<u8>, text: &[u8]) {
    out.push(b'"');
    for &c in glib::until_nul(text) {
        match c {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            c if c < 0x20 => out.extend_from_slice(format!("\\u{c:04x}").as_bytes()),
            c => out.push(c),
        }
    }
    out.push(b'"');
}

fn append_json(out: &mut Vec<u8>, v: &JsonValue) {
    match v.kind {
        Kind::Object | Kind::Array => {
            let object = v.kind == Kind::Object;
            out.push(if object { b'{' } else { b'[' });
            for (i, c) in v.items().iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                if object {
                    append_quoted(out, &dup_key(c));
                    out.push(b':');
                }
                append_json(out, c);
            }
            out.push(if object { b'}' } else { b']' });
        }
        Kind::String => {
            let t = v.token();
            if t.len() >= 2 && t[0] == b'"' {
                out.extend_from_slice(t);
            } else {
                append_quoted(out, &dup_string(v).unwrap_or_default());
            }
        }
        Kind::Number | Kind::Keyword => {
            let t = v.token();
            if matches!(t, b"NaN" | b"Infinity" | b"-Infinity") {
                out.extend_from_slice(b"null");
            } else {
                out.extend_from_slice(t);
            }
        }
    }
}

/// # Safety
/// `value` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn json_value_to_json(value: *const JsonValue) -> *mut c_char {
    let Some(v) = value.as_ref() else {
        return glib::strdup(b"null");
    };
    let mut out = Vec::new();
    append_json(&mut out, v);
    glib::strdup(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescape() {
        assert_eq!(unescape_string(b"\"a\\nb\""), b"a\nb");
        assert_eq!(unescape_string(b"\"\\u00e9\""), "é".as_bytes());
        assert_eq!(unescape_string(b"\"\\ud83d\\ude00\""), "😀".as_bytes());
        assert_eq!(unescape_string(b"\"x\\\""), b"x\\");
    }

    #[test]
    fn identifiers() {
        assert!(is_identifier(b"a_1"));
        assert!(!is_identifier(b"1a"));
        assert!(!is_identifier(b""));
    }
}
