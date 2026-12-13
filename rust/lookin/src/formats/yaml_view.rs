//! YAML preview (src/formats/yaml_view.h)

use crate::preview::preview_doc::{self as pd, PreviewDoc, PreviewFold};
use crate::formats::data_tree::{self as dt, DataTree, DataTreeNode};
use crate::formats::text_outline::{self as to, TextOutline};
use crate::gettext::{ntr, tr};
use crate::glib::{self, cstring, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

const NO_BLOCK: c_uint = c_uint::MAX;
const MAX_DEPTH: usize = 128;
const STYLE_PLAIN: c_int = pd::STYLE_PLAIN;
const STYLE_DIM: c_int = pd::STYLE_DIM;
const STYLE_KEY: c_int = pd::STYLE_KEY;
const STYLE_STRING: c_int = 12;
const STYLE_NUMBER: c_int = 13;
const STYLE_KEYWORD: c_int = 14;
const STYLE_COMMENT: c_int = pd::STYLE_COMMENT;
const OUTLINE_KEYS: c_int = 0;
const OUTLINE_ITEMS: c_int = 1;
const TREE_OBJECT: c_int = 0;
const TREE_ARRAY: c_int = 1;
const TREE_VALUE: c_int = 2;
const IO_ERROR_INVALID_DATA: c_int = 35;

/// YamlViewInfo
#[repr(C)]
#[derive(Clone, Copy)]
pub struct YamlViewInfo {
    pub n_documents: c_uint,
    pub root: c_char,
    pub n_root: c_uint,
    pub level: c_int,
    pub cut: Gboolean,
}

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn preview_doc_count(n: u64) -> *mut c_char;
    fn preview_doc_append_doc(doc: *mut PreviewDoc, other: *const PreviewDoc);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NodeKind {
    Map,
    Seq,
}

struct Node {
    kind: NodeKind,
    indent: c_int,
    path: Vec<u8>,
    depth: c_int,
    block: c_uint,
    count: c_uint,
    row: *mut DataTreeNode,
}

struct Parser<'a> {
    text: &'a [u8],
    error: *mut *mut c_void,
    cut: bool,
    at_cut: bool,
    outline: *mut TextOutline,
    open: Vec<Node>,
    pending: bool,
    pending_indent: c_int,
    pending_same_seq: bool,
    pending_path: Vec<u8>,
    pending_key: Vec<u8>,
    pending_depth: c_int,
    pending_line: c_uint,
    heading_start: usize,
    heading_end: usize,
    heading_level: c_int,
    plain_indent: c_int,
    plain_path: Vec<u8>,
    block_indent: c_int,
    block_path: Vec<u8>,
    resume: usize,
    scalar_doc: bool,
    root_seen: bool,
    doc_started: bool,
    many_docs: bool,
    doc: c_uint,
    n_documents: c_uint,
    root: c_char,
    n_root: c_uint,
    any_token: bool,
    tree: *mut DataTree,
    value_row: *mut DataTreeNode,
    value_text: Vec<u8>,
    value_style: c_int,
    block_folded: bool,
}

impl Drop for Parser<'_> {
    fn drop(&mut self) {
        // SAFETY: owned outline
        unsafe { to::text_outline_free(self.outline) };
    }
}

fn is_blank(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

fn is_word(s: &[u8], words: &[&[u8]]) -> bool {
    words.contains(&s)
}

fn scalar_style(s: &[u8]) -> c_int {
    const KEYWORDS: &[&[u8]] = &[
        b"null", b"Null", b"NULL", b"~", b"true", b"True", b"TRUE", b"false", b"False", b"FALSE", b"yes", b"Yes", b"YES", b"no", b"No", b"NO", b"on", b"On",
        b"ON", b"off", b"Off", b"OFF",
    ];
    const NUMBERS: &[&[u8]] = &[b".inf", b".Inf", b".INF", b"-.inf", b"+.inf", b"-.Inf", b"+.Inf", b".nan", b".NaN", b".NAN"];
    if is_word(s, KEYWORDS) {
        return STYLE_KEYWORD;
    }
    if is_word(s, NUMBERS) {
        return STYLE_NUMBER;
    }
    let mut number = !s.is_empty()
        && (s[0].is_ascii_digit()
            || (matches!(s[0], b'-' | b'+' | b'.') && s.len() > 1 && (s[1].is_ascii_digit() || s[1] == b'.')));
    if number {
        number = s.iter().all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'+' | b'-' | b'.' | b':'));
    }
    if number {
        STYLE_NUMBER
    } else {
        STYLE_STRING
    }
}

impl<'a> Parser<'a> {
    unsafe fn new(text: &'a [u8], cut: bool, tree: *mut DataTree, error: *mut *mut c_void) -> Self {
        let ptr = if text.is_empty() { c"".as_ptr() } else { text.as_ptr().cast() };
        Self {
            text,
            error,
            cut,
            at_cut: false,
            outline: to::text_outline_new(ptr, text.len()),
            open: Vec::new(),
            pending: false,
            pending_indent: 0,
            pending_same_seq: false,
            pending_path: Vec::new(),
            pending_key: Vec::new(),
            pending_depth: 0,
            pending_line: 0,
            heading_start: 0,
            heading_end: 0,
            heading_level: 0,
            plain_indent: -1,
            plain_path: Vec::new(),
            block_indent: -1,
            block_path: Vec::new(),
            resume: 0,
            scalar_doc: false,
            root_seen: false,
            doc_started: false,
            many_docs: false,
            doc: 0,
            n_documents: 0,
            root: 0,
            n_root: 0,
            any_token: false,
            tree,
            value_row: null_mut(),
            value_text: Vec::new(),
            value_style: STYLE_PLAIN,
            block_folded: false,
        }
    }

    fn fail_at(&self, pos: usize, what: &CStr) -> bool {
        // SAFETY: error is NULL or a GError location
        unsafe {
            if !self.error.is_null() && (*self.error).is_null() {
                let (mut line, mut col): (c_uint, c_uint) = (1, 1);
                for &b in &self.text[..pos.min(self.text.len())] {
                    if b == b'\n' {
                        line += 1;
                        col = 1;
                    } else {
                        col += 1;
                    }
                }
                let message = glib::take(glib::g_strdup_printf(tr("line %1$u, column %2$u: %3$s").as_ptr(), line, col, what.as_ptr()))
                    .unwrap_or_default();
                let message = cstring(&message);
                g_set_error_literal(self.error, g_io_error_quark(), IO_ERROR_INVALID_DATA, message.as_ptr());
            }
        }
        false
    }

    unsafe fn add_token(&mut self, start: usize, end: usize, style: c_int) {
        to::text_outline_add_token(self.outline, start, end, style);
        self.any_token |= end > start;
    }

    fn line_end(&self, pos: usize) -> usize {
        let mut end = self.text[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(self.text.len(), |r| pos + r);
        if end > pos && self.text[end - 1] == b'\r' {
            end -= 1;
        }
        end
    }

    fn skip_blanks(&self, mut pos: usize, end: usize) -> usize {
        while pos < end && is_blank(self.text[pos]) {
            pos += 1;
        }
        pos
    }

    fn is_item(&self, pos: usize, end: usize) -> bool {
        pos < end && self.text[pos] == b'-' && (pos + 1 == end || is_blank(self.text[pos + 1]))
    }

    fn is_complex_key(&self, pos: usize, end: usize) -> bool {
        pos < end && (self.text[pos] == b'?' || self.text[pos] == b':') && (pos + 1 == end || is_blank(self.text[pos + 1]))
    }

    unsafe fn end_of_line(&mut self, pos: usize) -> bool {
        let end = self.line_end(pos);
        let pos = self.skip_blanks(pos, end);
        if pos < end && self.text[pos] == b'#' {
            self.add_token(pos, end, STYLE_COMMENT);
        } else if pos < end {
            return self.fail_at(pos, &tr("expected the end of the line"));
        }
        true
    }

    fn scan_key(&self, pos: usize) -> Option<(usize, usize)> {
        let end = self.line_end(pos);
        let c = self.text.get(pos).copied().unwrap_or(0);
        let key_end;
        let colon;
        if c == b'"' || c == b'\'' {
            let mut i = pos + 1;
            while i < end && !(self.text[i] == c && !(c == b'\'' && i + 1 < end && self.text[i + 1] == b'\'')) {
                i += if (c == b'"' && self.text[i] == b'\\') || (c == b'\'' && self.text[i] == b'\'') {
                    2
                } else {
                    1
                };
            }
            if i >= end {
                return None;
            }
            key_end = i + 1;
            colon = self.skip_blanks(i + 1, end);
            if colon >= end || self.text[colon] != b':' {
                return None;
            }
        } else {
            if c == 0 || b"?[]{},&*!|>%@`#".contains(&c) {
                return None;
            }
            let mut found = end;
            for j in pos..end {
                if self.text[j] == b'#' && j > pos && is_blank(self.text[j - 1]) {
                    return None;
                }
                if self.text[j] == b':' && (j + 1 == end || is_blank(self.text[j + 1])) {
                    found = j;
                    break;
                }
            }
            if found >= end {
                return None;
            }
            colon = found;
            let mut ke = colon;
            while ke > pos && is_blank(self.text[ke - 1]) {
                ke -= 1;
            }
            key_end = ke;
        }
        if colon + 1 < end && !is_blank(self.text[colon + 1]) {
            return None;
        }
        Some((key_end, colon + 1))
    }

    fn key_path(parent: &[u8], key: &[u8]) -> Vec<u8> {
        if parent.is_empty() {
            key.to_vec()
        } else {
            let mut p = Vec::with_capacity(parent.len() + 1 + key.len());
            p.extend_from_slice(parent);
            p.push(b'.');
            p.extend_from_slice(key);
            p
        }
    }

    fn parent_row(&self) -> *mut DataTreeNode {
        self.open.last().map_or(null_mut(), |n| n.row)
    }

    unsafe fn flush_value(&mut self) {
        if !self.value_row.is_null() {
            let ptr = if self.value_text.is_empty() {
                c"".as_ptr()
            } else {
                self.value_text.as_ptr().cast()
            };
            dt::data_tree_set_value(self.value_row, ptr, self.value_text.len() as isize, self.value_style);
            self.value_row = null_mut();
        }
    }

    unsafe fn start_value(&mut self, parent: *mut DataTreeNode, key: Option<&[u8]>, path: &[u8]) {
        if self.tree.is_null() || parent.is_null() {
            return;
        }
        self.flush_value();
        let key_c = key.map(cstring);
        let key_ptr = key_c.as_ref().map_or(std::ptr::null(), |k| k.as_ptr());
        let path_c = (!path.is_empty()).then(|| cstring(path));
        let path_ptr = path_c.as_ref().map_or(std::ptr::null(), |p| p.as_ptr());
        self.value_row = dt::data_tree_add(parent, TREE_VALUE, key_ptr, path_ptr);
        self.value_text.clear();
        self.value_style = STYLE_PLAIN;
    }

    fn add_value_text(&mut self, start: usize, end: usize, style: c_int, separator: &[u8]) {
        if self.value_row.is_null() {
            return;
        }
        if !self.value_text.is_empty() {
            self.value_text.extend_from_slice(separator);
        } else {
            self.value_style = style;
        }
        self.value_text.extend_from_slice(&self.text[start..end]);
    }

    fn document_prefix(&self) -> Vec<u8> {
        if self.many_docs {
            format!("[{}]", self.doc).into_bytes()
        } else {
            Vec::new()
        }
    }

    unsafe fn document_row(&self, kind: c_int, path: &[u8]) -> *mut DataTreeNode {
        if self.tree.is_null() {
            return null_mut();
        }
        if !self.many_docs {
            return dt::data_tree_root(self.tree);
        }
        let key = cstring(format!("{}", self.doc).as_bytes());
        let path_c = cstring(path);
        dt::data_tree_add(dt::data_tree_root(self.tree), kind, key.as_ptr(), path_c.as_ptr())
    }

    unsafe fn push(&mut self, kind: NodeKind, indent: c_int, path: &[u8], depth: c_int, first: c_uint, key: Option<&[u8]>) -> bool {
        if self.open.len() >= MAX_DEPTH {
            let line_start = to::text_outline_line_start(self.outline, first);
            return self.fail_at(line_start, &tr("nested too deeply"));
        }
        let path_c = cstring(path);
        let block = if depth > 0 {
            to::text_outline_add_block(
                self.outline,
                first,
                first,
                path_c.as_ptr(),
                depth,
                if kind == NodeKind::Map { OUTLINE_KEYS } else { OUTLINE_ITEMS },
                0,
                0,
            )
        } else {
            NO_BLOCK
        };
        let row_kind = if kind == NodeKind::Map { TREE_OBJECT } else { TREE_ARRAY };
        let parent = self.parent_row();
        let row = if depth == 0 {
            self.document_row(row_kind, path)
        } else if !parent.is_null() {
            let key_c = key.map(cstring);
            let key_ptr = key_c.as_ref().map_or(std::ptr::null(), |k| k.as_ptr());
            dt::data_tree_add(parent, row_kind, key_ptr, path_c.as_ptr())
        } else {
            null_mut()
        };
        self.open.push(Node {
            kind,
            indent,
            path: path.to_vec(),
            depth,
            block,
            count: 0,
            row,
        });
        true
    }

    unsafe fn pop(&mut self) {
        let Some(node) = self.open.pop() else { return };
        if node.block != NO_BLOCK {
            (*to::text_outline_block(self.outline, node.block)).count = node.count;
        } else if self.doc == 0 {
            self.root = if node.kind == NodeKind::Map { b'm' } else { b's' } as c_char;
            self.n_root = node.count;
        }
    }

    fn clear_pending(&mut self) {
        self.pending = false;
        self.pending_path.clear();
        self.pending_key.clear();
        self.plain_indent = -1;
        self.block_indent = -1;
    }

    unsafe fn pending_empty(&mut self) {
        if self.pending {
            let parent = self.parent_row();
            let key = std::mem::take(&mut self.pending_key);
            let path = std::mem::take(&mut self.pending_path);
            self.start_value(parent, Some(&key), &path);
            self.flush_value();
        }
    }

    unsafe fn close_all(&mut self) {
        self.pending_empty();
        self.flush_value();
        while !self.open.is_empty() {
            self.pop();
        }
        self.clear_pending();
        self.root_seen = false;
        self.scalar_doc = false;
    }

    unsafe fn extend(&self, line: c_uint) {
        for node in &self.open {
            if node.block != NO_BLOCK {
                let block = &mut *to::text_outline_block(self.outline, node.block);
                block.last = block.last.max(line);
            }
        }
    }

    unsafe fn skip_properties(&mut self, mut pos: usize) -> usize {
        let end = self.line_end(pos);
        while pos < end && (self.text[pos] == b'&' || self.text[pos] == b'!') {
            let start = pos;
            while pos < end && !is_blank(self.text[pos]) {
                pos += 1;
            }
            self.add_token(start, pos, STYLE_KEYWORD);
            pos = self.skip_blanks(pos, end);
        }
        pos
    }

    fn scan_quoted(&self, pos: usize) -> Option<usize> {
        let quote = self.text[pos];
        let mut i = pos + 1;
        while i < self.text.len() {
            let c = self.text[i];
            if quote == b'"' && c == b'\\' {
                i += 2;
            } else if c == quote && quote == b'\'' && i + 1 < self.text.len() && self.text[i + 1] == b'\'' {
                i += 2;
            } else if c == quote {
                return Some(i + 1);
            } else {
                i += 1;
            }
        }
        None
    }

    unsafe fn scan_flow(&mut self, pos: usize, items: &mut c_uint) -> Option<usize> {
        let mut depth = 0i32;
        let mut i = pos;
        let mut item = false;
        *items = 0;
        while i < self.text.len() {
            let c = self.text[i];
            if c == b'[' || c == b'{' {
                item |= depth == 1;
                depth += 1;
                i += 1;
            } else if c == b']' || c == b'}' {
                depth -= 1;
                i += 1;
                if depth == 0 {
                    *items += u32::from(item);
                    return Some(i);
                }
            } else if c == b',' {
                if depth == 1 {
                    *items += u32::from(item);
                    item = false;
                }
                i += 1;
            } else if c == b'"' || c == b'\'' {
                let end = self.scan_quoted(i)?;
                self.add_token(i, end, STYLE_STRING);
                item |= depth == 1;
                i = end;
            } else if c == b'#' && i > pos && (is_blank(self.text[i - 1]) || self.text[i - 1] == b'\n') {
                let end = self.line_end(i);
                self.add_token(i, end, STYLE_COMMENT);
                i = end;
            } else if is_blank(c) || c == b'\n' || c == b'\r' {
                i += 1;
            } else {
                let start = i;
                // Note: unlike C's strchr(",[]{}\n\r", '\0'), handle NUL safely without spinning forever
                while i < self.text.len()
                    && !matches!(self.text[i], b',' | b'[' | b']' | b'{' | b'}' | b'\n' | b'\r')
                    && !(self.text[i] == b':'
                        && (i + 1 >= self.text.len() || matches!(self.text[i + 1], b' ' | b'\t' | b'\n' | b'\r' | b',' | b']' | b'}' | 0)))
                {
                    i += 1;
                }
                let mut end = i;
                while end > start && is_blank(self.text[end - 1]) {
                    end -= 1;
                }
                let key = i < self.text.len() && self.text[i] == b':';
                let style = if key { STYLE_KEY } else { scalar_style(&self.text[start..end]) };
                self.add_token(start, end, style);
                i += usize::from(key);
                item |= depth == 1;
            }
        }
        None
    }

    unsafe fn parse_value(&mut self, line: c_uint, mut pos: usize, path: &[u8], owner: c_int, depth: c_int) -> bool {
        let end = self.line_end(pos);
        let c = self.text[pos];
        if c == b'|' || c == b'>' {
            let start = pos;
            pos += 1;
            while pos < end && (self.text[pos] == b'-' || self.text[pos] == b'+' || self.text[pos].is_ascii_digit()) {
                pos += 1;
            }
            self.add_token(start, pos, STYLE_KEYWORD);
            self.block_folded = c == b'>';
            self.value_style = STYLE_STRING;
            self.block_indent = owner;
            self.block_path = path.to_vec();
            return self.end_of_line(pos);
        }
        if matches!(c, b'"' | b'\'' | b'[' | b'{') {
            let flow = c == b'[' || c == b'{';
            let mut items = 0u32;
            let close = if flow {
                self.scan_flow(pos, &mut items)
            } else {
                self.scan_quoted(pos)
            };
            let close = match close {
                Some(cl) => cl,
                None => {
                    if !self.cut {
                        let msg = if flow {
                            if c == b'[' {
                                tr("missing ]")
                            } else {
                                tr("missing }")
                            }
                        } else {
                            tr("unterminated string")
                        };
                        return self.fail_at(pos, &msg);
                    }
                    self.at_cut = true;
                    self.text.len()
                }
            };
            if !flow {
                self.add_token(pos, close, STYLE_STRING);
            }
            self.add_value_text(pos, close, if flow { STYLE_PLAIN } else { STYLE_STRING }, b"");
            let last = to::text_outline_line_at(self.outline, close.saturating_sub(1));
            let path_c = cstring(path);
            for l in (line + 1)..=last {
                to::text_outline_set_path(self.outline, to::text_outline_line_start(self.outline, l), path_c.as_ptr());
            }
            if flow && last > line {
                to::text_outline_add_block(
                    self.outline,
                    line,
                    last,
                    path_c.as_ptr(),
                    depth,
                    if c == b'{' { OUTLINE_KEYS } else { OUTLINE_ITEMS },
                    items,
                    1,
                );
            }
            if last > line {
                self.resume = to::text_outline_line_start(self.outline, last + 1);
                self.extend(last);
            }
            return self.at_cut || self.end_of_line(close);
        }
        if c == b'*' {
            let start = pos;
            while pos < end && !is_blank(self.text[pos]) {
                pos += 1;
            }
            self.add_token(start, pos, STYLE_KEYWORD);
            self.add_value_text(start, pos, STYLE_KEYWORD, b"");
            return self.end_of_line(pos);
        }
        let mut stop = pos;
        while stop < end && !(self.text[stop] == b'#' && stop > pos && is_blank(self.text[stop - 1])) {
            stop += 1;
        }
        let mut text_end = stop;
        while text_end > pos && is_blank(self.text[text_end - 1]) {
            text_end -= 1;
        }
        let style = scalar_style(&self.text[pos..text_end]);
        self.add_token(pos, text_end, style);
        self.add_value_text(pos, text_end, style, b" ");
        self.add_token(stop, end, STYLE_COMMENT);
        self.plain_indent = owner;
        self.plain_path = path.to_vec();
        true
    }

    fn expect_block(&mut self, indent: c_int, same_seq: bool, path: &[u8], depth: c_int, line: c_uint, key: &[u8]) {
        self.pending = true;
        self.pending_key = key.to_vec();
        self.pending_indent = indent;
        self.pending_same_seq = same_seq;
        self.pending_path = path.to_vec();
        self.pending_depth = depth;
        self.pending_line = line;
    }

    unsafe fn start_scalar_document(&mut self, prefix: &[u8]) {
        if self.tree.is_null() {
            return;
        }
        let key = self.many_docs.then(|| format!("{}", self.doc).into_bytes());
        self.start_value(dt::data_tree_root(self.tree), key.as_deref(), prefix);
    }

    unsafe fn parse_entry(&mut self, line: c_uint, pos: usize, indent: c_int) -> bool {
        let end = self.line_end(pos);
        let item = self.is_item(pos, end);
        if self.pending {
            let below = indent > self.pending_indent || (indent == self.pending_indent && item && self.pending_same_seq);
            let rest = if below { self.skip_properties(pos) } else { pos };
            if rest > pos && (rest >= end || self.text[rest] == b'#') {
                self.add_token(rest, end, STYLE_COMMENT);
                return true;
            }
            if below && indent > self.pending_indent && !item && self.scan_key(rest).is_none() {
                let path = self.pending_path.clone();
                let key = self.pending_key.clone();
                let owner = self.pending_indent;
                let depth = self.pending_depth;
                to::text_outline_set_path(self.outline, pos, cstring(&path).as_ptr());
                self.start_value(self.parent_row(), Some(&key), &path);
                self.clear_pending();
                return self.parse_value(line, rest, &path, owner, depth);
            }
            if below {
                let kind = if item { NodeKind::Seq } else { NodeKind::Map };
                let path = self.pending_path.clone();
                let key = self.pending_key.clone();
                let depth = self.pending_depth;
                let p_line = self.pending_line;
                if !self.push(kind, indent, &path, depth, p_line, Some(&key)) {
                    return false;
                }
                if self.heading_level > 0 {
                    to::text_outline_add_heading(self.outline, self.heading_start, self.heading_end, self.heading_level);
                }
            } else {
                self.pending_empty();
            }
            self.pending_path.clear();
            self.pending_key.clear();
            self.pending = false;
        }
        self.heading_level = 0;
        while let Some(top) = self.open.last() {
            if top.indent > indent || (top.indent == indent && (top.kind == NodeKind::Seq) != item) {
                self.pop();
            } else {
                break;
            }
        }
        let key_match = if !item { self.scan_key(pos) } else { None };
        if self.open.is_empty() {
            if self.root_seen {
                return self.fail_at(pos, &tr("bad indentation"));
            }
            self.root_seen = true;
            let prefix = self.document_prefix();
            if !item && key_match.is_none() && self.is_complex_key(pos, end) {
                return self.fail_at(pos, &tr("complex keys are not supported"));
            }
            if !item && key_match.is_none() {
                self.scalar_doc = true;
                self.start_scalar_document(&prefix);
                let rest = self.skip_properties(pos);
                return self.parse_value(line, rest, &prefix, -1, 1);
            }
            let kind = if item { NodeKind::Seq } else { NodeKind::Map };
            if !self.push(kind, indent, &prefix, 0, line, None) {
                return false;
            }
        }
        let node_indent = self.open.last().unwrap().indent;
        if node_indent != indent {
            return self.fail_at(pos, &tr("bad indentation"));
        }
        if self.open.last().unwrap().kind == NodeKind::Seq {
            let (idx_val, path, depth, row) = {
                let node = self.open.last_mut().unwrap();
                let idx_val = node.count;
                node.count += 1;
                let mut path = node.path.clone();
                path.extend_from_slice(format!("[{idx_val}]").as_bytes());
                (idx_val, path, node.depth, node.row)
            };
            let index = format!("{idx_val}").into_bytes();
            let after_dash = self.skip_blanks(pos + 1, end);
            let rest = self.skip_properties(after_dash);
            let rest_item = self.is_item(rest, end);
            let rest_key = self.scan_key(rest);
            if !rest_item && rest_key.is_none() {
                to::text_outline_set_path(self.outline, pos, cstring(&path).as_ptr());
            }
            let column = indent + (rest - pos) as c_int;
            if rest >= end || self.text[rest] == b'#' {
                self.add_token(rest, end, STYLE_COMMENT);
                self.expect_block(indent, false, &path, depth + 1, line, &index);
                return true;
            } else if rest_item || rest_key.is_some() {
                let kind = if rest_item { NodeKind::Seq } else { NodeKind::Map };
                return self.push(kind, column, &path, depth + 1, line, Some(&index)) && self.parse_entry(line, rest, column);
            } else {
                self.start_value(row, Some(&index), &path);
                return self.parse_value(line, rest, &path, indent, depth + 1);
            }
        }
        let Some((key_end, after)) = key_match else {
            if self.is_complex_key(pos, end) {
                return self.fail_at(pos, &tr("complex keys are not supported"));
            }
            return self.fail_at(pos, &tr("expected a key"));
        };
        self.add_token(pos, key_end, STYLE_KEY);
        let (path, depth, row) = {
            let node = self.open.last_mut().unwrap();
            node.count += 1;
            (Self::key_path(&node.path, &self.text[pos..key_end]), node.depth, node.row)
        };
        to::text_outline_set_path(self.outline, pos, cstring(&path).as_ptr());
        if depth == 0 {
            to::text_outline_add_heading(self.outline, pos, key_end, 1);
        }
        let after_blanks = self.skip_blanks(after, end);
        let rest = self.skip_properties(after_blanks);
        let name = &self.text[pos..key_end];
        if rest >= end || self.text[rest] == b'#' {
            self.add_token(rest, end, STYLE_COMMENT);
            self.expect_block(indent, true, &path, depth + 1, line, name);
            if depth > 0 {
                self.heading_start = pos;
                self.heading_end = key_end;
                self.heading_level = (depth + 1).min(6);
            }
            true
        } else {
            self.start_value(row, Some(name), &path);
            self.parse_value(line, rest, &path, indent, depth + 1)
        }
    }

    unsafe fn has_many_documents(&self) -> bool {
        let mut markers = 0u32;
        let mut content_before = false;
        let n_lines = to::text_outline_n_lines(self.outline);
        for l in 0..n_lines {
            let start = to::text_outline_line_start(self.outline, l);
            let end = self.line_end(start);
            let marker = end - start >= 3 && self.text[start..start + 3] == *b"---" && (end - start == 3 || is_blank(self.text[start + 3]));
            markers += u32::from(marker);
            let first = self.skip_blanks(start, end);
            if !marker && markers == 0 && first < end && self.text[first] != b'#' && self.text[first] != b'%' {
                content_before = true;
            }
        }
        markers + u32::from(content_before) > 1
    }

    unsafe fn parse_document(&mut self) -> bool {
        self.many_docs = self.has_many_documents();
        let n_lines = to::text_outline_n_lines(self.outline);
        for line in 0..n_lines {
            if self.at_cut {
                break;
            }
            let mut start = to::text_outline_line_start(self.outline, line);
            if start < self.resume {
                continue;
            }
            let end = self.line_end(start);
            if line == 0 && end - start >= 3 && self.text.starts_with(b"\xEF\xBB\xBF") {
                start += 3;
            }
            let mut pos = start;
            while pos < end && self.text[pos] == b' ' {
                pos += 1;
            }
            let indent = (pos - start) as c_int;
            if pos < end && self.text[pos] == b'\t' {
                let next = self.skip_blanks(pos, end);
                if next < end && self.block_indent < 0 {
                    return self.fail_at(pos, &tr("tabs are not allowed in indentation"));
                }
            }
            if self.skip_blanks(pos, end) >= end {
                continue;
            }
            if self.block_indent >= 0 && indent > self.block_indent {
                self.add_token(pos, end, STYLE_STRING);
                let sep = if self.block_folded { b" ".as_slice() } else { b"\n".as_slice() };
                self.add_value_text(pos, end, STYLE_STRING, sep);
                let block_path_c = cstring(&self.block_path);
                to::text_outline_set_path(self.outline, start, block_path_c.as_ptr());
                self.extend(line);
                continue;
            }
            self.block_indent = -1;
            if self.text[pos] == b'#' {
                self.add_token(pos, end, STYLE_COMMENT);
                continue;
            }
            let marker = indent == 0
                && end - pos >= 3
                && (self.text[pos..pos + 3] == *b"---" || self.text[pos..pos + 3] == *b"...")
                && (end - pos == 3 || is_blank(self.text[pos + 3]));
            if marker {
                let starts = self.text[pos] == b'-';
                self.add_token(pos, pos + 3, STYLE_KEYWORD);
                self.close_all();
                if starts {
                    self.doc += u32::from(self.doc_started);
                    self.doc_started = true;
                    self.n_documents = self.doc + 1;
                    let after_marker = self.skip_blanks(pos + 3, end);
                    let rest = self.skip_properties(after_marker);
                    if rest < end && self.text[rest] != b'#' {
                        self.root_seen = true;
                        self.scalar_doc = true;
                        let prefix = self.document_prefix();
                        self.start_scalar_document(&prefix);
                        if !self.parse_value(line, rest, &prefix, -1, 1) {
                            return false;
                        }
                    } else {
                        self.add_token(rest, end, STYLE_COMMENT);
                    }
                }
                continue;
            }
            if indent == 0 && self.text[pos] == b'%' && !self.doc_started {
                self.add_token(pos, end, STYLE_KEYWORD);
                continue;
            }
            if !self.doc_started {
                self.doc_started = true;
                self.n_documents = 1;
            }
            if self.scalar_doc || (self.plain_indent >= 0 && indent > self.plain_indent) {
                if !self.scalar_doc && self.scan_key(pos).is_some() {
                    return self.fail_at(pos, &tr("bad indentation"));
                }
                let mut stop = pos;
                while stop < end && !(self.text[stop] == b'#' && stop > pos && is_blank(self.text[stop - 1])) {
                    stop += 1;
                }
                let mut text_end = stop;
                while text_end > pos && is_blank(self.text[text_end - 1]) {
                    text_end -= 1;
                }
                self.add_token(pos, text_end, STYLE_STRING);
                self.add_value_text(pos, text_end, STYLE_STRING, b" ");
                self.add_token(stop, end, STYLE_COMMENT);
                if !self.scalar_doc && !self.plain_path.is_empty() {
                    to::text_outline_set_path(self.outline, start, cstring(&self.plain_path).as_ptr());
                }
                self.extend(line);
                continue;
            }
            self.plain_indent = -1;
            if !self.parse_entry(line, pos, indent) {
                return false;
            }
            self.extend(line);
        }
        self.close_all();
        if !self.any_token {
            return self.fail_at(0, &tr("empty document"));
        }
        true
    }
}

unsafe fn parse_text<'a>(text: *const c_char, mut len: usize, cut: bool, tree: *mut DataTree, error: *mut *mut c_void) -> (Parser<'a>, bool) {
    let mut slice = if text.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(text.cast(), len)
    };
    if cut {
        while len > 0 && slice[len - 1] != b'\n' {
            len -= 1;
        }
        slice = &slice[..len];
    }
    let mut p = Parser::new(slice, cut, tree, error);
    let ok = p.parse_document();
    (p, ok)
}

unsafe fn note_long(doc: *mut PreviewDoc, fold: *const PreviewFold, level: c_int) {
    if (fold.is_null() || (*fold).level == pd::FOLD_AUTO) && level != pd::FOLD_OPEN {
        pd::preview_doc_note(
            doc,
            tr("Long document: the deeper levels are folded (Tab folds or opens a block, Shift+Tab changes the level)").as_ptr(),
        );
    }
}

/// # Safety
/// `doc` is a `PreviewDoc`; `text` holds `len` bytes (or is NULL with `len == 0`);
/// `fold` is NULL or a `PreviewFold`; `info` NULL or a `YamlViewInfo`; `error`
/// NULL or a `GError*` location.
#[no_mangle]
pub unsafe extern "C" fn yaml_view_append(
    doc: *mut PreviewDoc,
    text: *const c_char,
    len: usize,
    cut: Gboolean,
    fold: *const PreviewFold,
    info: *mut YamlViewInfo,
    error: *mut *mut c_void,
) -> Gboolean {
    let (p, ok) = parse_text(text, len, cut != 0, null_mut(), error);
    if ok {
        let result = YamlViewInfo {
            n_documents: p.n_documents.max(1),
            root: p.root,
            n_root: p.n_root,
            level: to::text_outline_level(p.outline, fold),
            cut: p.at_cut as Gboolean,
        };
        if !info.is_null() {
            *info = result;
        }
        note_long(doc, fold, result.level);
        to::text_outline_print(p.outline, doc, fold, result.level);
        if cut != 0 {
            pd::preview_doc_append(doc, STYLE_COMMENT, c"…\n".as_ptr());
        }
    }
    ok as Gboolean
}

unsafe fn append_summary(doc: *mut PreviewDoc, info: &YamlViewInfo, note: *const c_char, body: *mut PreviewDoc) {
    pd::set_layout(doc, true, false);
    let n = if info.n_documents > 1 { info.n_documents } else { info.n_root };
    let count = glib::take(preview_doc_count(n as u64)).unwrap_or_default();
    if info.n_documents > 1 {
        let line = cstring(&glib::printf_s(&ntr("YAML · %s document\n", "YAML · %s documents\n", info.n_documents as u64), &count));
        pd::preview_doc_append(doc, STYLE_DIM, line.as_ptr());
    } else if info.root == b'm' as c_char {
        let line = cstring(&glib::printf_s(&ntr("YAML · %s key\n", "YAML · %s keys\n", info.n_root as u64), &count));
        pd::preview_doc_append(doc, STYLE_DIM, line.as_ptr());
    } else if info.root == b's' as c_char {
        let line = cstring(&glib::printf_s(&ntr("YAML · %s item\n", "YAML · %s items\n", info.n_root as u64), &count));
        pd::preview_doc_append(doc, STYLE_DIM, line.as_ptr());
    } else {
        pd::preview_doc_append(doc, STYLE_DIM, c"YAML\n".as_ptr());
    }
    if !note.is_null() {
        pd::preview_doc_note(doc, note);
    }
    pd::append(doc, b"\n");
    preview_doc_append_doc(doc, body);
}

/// # Safety
/// As `yaml_view_append()`; `note` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn yaml_view_build(
    doc: *mut PreviewDoc,
    text: *const c_char,
    len: usize,
    cut: Gboolean,
    fold: *const PreviewFold,
    note: *const c_char,
    error: *mut *mut c_void,
) -> Gboolean {
    let body = pd::preview_doc_new();
    let mut info = YamlViewInfo {
        n_documents: 0,
        root: 0,
        n_root: 0,
        level: 0,
        cut: 0,
    };
    let ok = yaml_view_append(body, text, len, cut, fold, &mut info, error) != 0;
    if ok {
        append_summary(doc, &info, note, body);
    }
    pd::preview_doc_free(body);
    ok as Gboolean
}

/// # Safety
/// As `yaml_view_build()`.
#[no_mangle]
pub unsafe extern "C" fn yaml_view_build_tree(
    doc: *mut PreviewDoc,
    text: *const c_char,
    len: usize,
    cut: Gboolean,
    fold: *const PreviewFold,
    note: *const c_char,
    error: *mut *mut c_void,
) -> Gboolean {
    let tree = dt::data_tree_new();
    let (p, ok) = parse_text(text, len, cut != 0, tree, error);
    let mut info = YamlViewInfo {
        n_documents: p.n_documents.max(1),
        root: p.root,
        n_root: p.n_root,
        level: 0,
        cut: p.at_cut as Gboolean,
    };
    drop(p);
    if ok {
        if cut != 0 {
            dt::data_tree_set_cut(dt::data_tree_root(tree));
        }
        let body = pd::preview_doc_new();
        info.level = dt::data_tree_level(tree, fold);
        note_long(body, fold, info.level);
        dt::data_tree_print(tree, body, fold, info.level);
        append_summary(doc, &info, note, body);
        pd::preview_doc_free(body);
    }
    dt::data_tree_free(tree);
    ok as Gboolean
}
