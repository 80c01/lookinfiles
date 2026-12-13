//! TOML preview (src/formats/toml_view.h)

use crate::preview::preview_doc::{self as pd, PreviewDoc, PreviewFold};
use crate::formats::data_tree::{self as dt, DataTree, DataTreeNode};
use crate::formats::text_outline::{self as to, TextOutline};
use crate::gettext::{ntr, tr};
use crate::glib::{self, cstring, Gboolean};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;

const MAX_DEPTH: c_int = 128;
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

/// TomlViewInfo
#[repr(C)]
pub struct TomlViewInfo {
    n_tables: c_uint,
    n_keys: c_uint,
    level: c_int,
    cut: Gboolean,
}

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn preview_doc_count(n: u64) -> *mut c_char;
    fn preview_doc_append_doc(doc: *mut PreviewDoc, other: *const PreviewDoc);
}

/// A table header still open: the tables after it may be under it
struct Section {
    /// The key parts of its header, as written
    parts: Vec<Vec<u8>>,
    path: Vec<u8>,
    block: c_uint,
    /// Its row in the tree, if one is built
    row: *mut DataTreeNode,
}

struct Parser<'a> {
    text: &'a [u8],
    pos: usize,
    error: *mut *mut c_void,
    /// The end of the cut text was reached inside a value
    at_cut: bool,
    cut: bool,
    outline: *mut TextOutline,
    /// Something was coloured (comments only: still TOML)
    any_token: bool,
    /// Innermost last
    open: Vec<Section>,
    /// Path of an array of tables -> entries so far
    array_counts: HashMap<Vec<u8>, c_uint>,
    n_tables: c_uint,
    n_keys: c_uint,
    /// The tree (toml_view_build_tree()), NULL for the text
    tree: *mut DataTree,
    /// Path -> row of the tables made so far
    rows: HashMap<Vec<u8>, *mut DataTreeNode>,
}

/// C string of a path or key (they hold no NUL: parts are cut at one)
fn c(s: &[u8]) -> CString {
    cstring(s)
}

/// path[index]
fn indexed(path: &[u8], index: c_uint) -> Vec<u8> {
    let mut out = path.to_vec();
    out.extend(format!("[{index}]").into_bytes());
    out
}

fn join_path(prefix: &[u8], parts: &[Vec<u8>], from: usize) -> Vec<u8> {
    let mut path = prefix.to_vec();
    for part in &parts[from..] {
        if !path.is_empty() {
            path.push(b'.');
        }
        path.extend_from_slice(part);
    }
    path
}

impl Parser<'_> {
    /// The byte at i, NUL past the end
    fn at(&self, i: usize) -> u8 {
        self.text.get(i).copied().unwrap_or(0)
    }

    fn at_end(&self) -> bool {
        self.pos >= self.text.len()
    }

    fn cur(&self) -> u8 {
        self.at(self.pos)
    }

    fn fail(&mut self, what: &CStr) -> bool {
        // SAFETY: error is NULL or a GError location
        unsafe {
            if !self.error.is_null() && (*self.error).is_null() {
                let (mut line, mut col): (c_uint, c_uint) = (1, 1);
                for &b in &self.text[..self.pos.min(self.text.len())] {
                    if b == b'\n' {
                        line += 1;
                        col = 1;
                    } else {
                        col += 1;
                    }
                }
                let message = glib::take(glib::g_strdup_printf(tr("line %1$u, column %2$u: %3$s").as_ptr(), line, col, what.as_ptr())).unwrap_or_default();
                let message = cstring(&message);
                g_set_error_literal(self.error, g_io_error_quark(), IO_ERROR_INVALID_DATA, message.as_ptr());
            }
        }
        false
    }

    fn line_at(&self, pos: usize) -> c_uint {
        // SAFETY: the outline of this text
        unsafe { to::text_outline_line_at(self.outline, pos) }
    }

    fn add_token(&mut self, start: usize, end: usize, style: c_int) {
        // SAFETY: the outline of this text
        unsafe { to::text_outline_add_token(self.outline, start, end, style) };
        self.any_token |= end > start;
    }

    /// The path of the line holding pos, unless it has one already
    fn note_path(&mut self, pos: usize, path: &[u8]) {
        let p = c(path);
        // SAFETY: the outline of this text, a C string
        unsafe { to::text_outline_set_path(self.outline, pos, p.as_ptr()) };
    }

    fn block_mut(&mut self, index: c_uint) -> &mut to::TextOutlineBlock {
        // SAFETY: index names a block of the outline
        unsafe { &mut *to::text_outline_block(self.outline, index) }
    }

    fn starts_with(&self, prefix: &[u8]) -> bool {
        self.pos + prefix.len() <= self.text.len() && &self.text[self.pos..self.pos + prefix.len()] == prefix
    }

    fn skip_blanks(&mut self) {
        while !self.at_end() && (self.cur() == b' ' || self.cur() == b'\t') {
            self.pos += 1;
        }
    }

    fn skip_comment(&mut self) {
        let start = self.pos;
        self.pos = self.text[self.pos..].iter().position(|&b| b == b'\n').map_or(self.text.len(), |k| self.pos + k);
        let mut end = self.pos;
        if end > start && self.text[end - 1] == b'\r' {
            end -= 1;
        }
        self.add_token(start, end, STYLE_COMMENT);
    }

    /// Blanks, line breaks and comments (inside arrays)
    fn skip_space(&mut self) {
        loop {
            self.skip_blanks();
            if self.at_end() {
                return;
            }
            match self.cur() {
                b'\n' | b'\r' => self.pos += 1,
                b'#' => self.skip_comment(),
                _ => return,
            }
        }
    }

    /// A string of any of the four kinds
    fn parse_string(&mut self) -> bool {
        let start = self.pos;
        let quote = self.cur();
        let multi = (quote == b'"' && self.starts_with(b"\"\"\"")) || (quote == b'\'' && self.starts_with(b"'''"));
        self.pos += if multi { 3 } else { 1 };
        loop {
            if self.at_end() {
                self.add_token(start, self.text.len(), STYLE_STRING);
                if multi && self.cut {
                    self.at_cut = true;
                    return true;
                }
                self.pos = start;
                return self.fail(&tr("unterminated string"));
            }
            let ch = self.cur();
            if ch == b'\\' && quote == b'"' {
                self.pos += 2;
                continue;
            }
            if !multi && (ch == b'\n' || ch == b'\r') {
                self.pos = start;
                return self.fail(&tr("unterminated string"));
            }
            if ch == quote && (!multi || (self.pos + 2 < self.text.len() && self.at(self.pos + 1) == quote && self.at(self.pos + 2) == quote)) {
                self.pos += if multi { 3 } else { 1 };
                // """a "quoted" word"""": up to two quotes before the closing ones
                let mut extra = 0;
                while multi && extra < 2 && !self.at_end() && self.cur() == quote {
                    self.pos += 1;
                    extra += 1;
                }
                break;
            }
            self.pos += 1;
        }
        self.add_token(start, self.pos, STYLE_STRING);
        true
    }

    /// A dotted key into parts ("a", "\"b.c\"")
    fn parse_key(&mut self, parts: &mut Vec<Vec<u8>>) -> bool {
        let len = self.text.len();
        loop {
            self.skip_blanks();
            let start = self.pos;
            if !self.at_end() && (self.cur() == b'"' || self.cur() == b'\'') {
                let quote = self.cur();
                let rest = &self.text[self.pos + 1..];
                let mut close = rest.iter().position(|&b| b == quote).map(|k| self.pos + 1 + k);
                let nl = rest.iter().position(|&b| b == b'\n').map(|k| self.pos + 1 + k);
                while let Some(cl) = close.filter(|&cl| quote == b'"' && self.text[cl - 1] == b'\\') {
                    close = self.text[cl + 1..len].iter().position(|&b| b == quote).map(|k| cl + 1 + k);
                }
                match close {
                    Some(cl) if nl.map_or(true, |nl| nl >= cl) => self.pos = cl + 1,
                    _ => return self.fail(&tr("unterminated string")),
                }
            } else {
                while !self.at_end() && (self.cur().is_ascii_alphanumeric() || self.cur() == b'_' || self.cur() == b'-') {
                    self.pos += 1;
                }
                if self.pos == start {
                    return self.fail(&tr("expected a key"));
                }
            }
            // g_strndup(): up to a NUL
            let part = &self.text[start..self.pos];
            parts.push(part[..part.iter().position(|&b| b == 0).unwrap_or(part.len())].to_vec());
            self.skip_blanks();
            if self.at_end() || self.cur() != b'.' {
                return true;
            }
            self.pos += 1;
        }
    }

    // --- Tree ---

    /// The table or array row at path under parent (named key), made if
    /// missing
    fn table_row(&mut self, parent: *mut DataTreeNode, key: &[u8], path: &[u8], kind: c_int) -> *mut DataTreeNode {
        if let Some(&row) = self.rows.get(path) {
            return row;
        }
        let (k, p) = (c(key), c(path));
        // SAFETY: a node of the tree, C strings
        let row = unsafe { dt::data_tree_add(parent, kind, k.as_ptr(), p.as_ptr()) };
        self.rows.insert(path.to_vec(), row);
        row
    }

    /// The tables named by parts[from, to) under row (at path prefix):
    /// a.b.c = 1 and [a.b.c] make a and b if they are not there yet
    fn walk_tables(&mut self, mut row: *mut DataTreeNode, prefix: &[u8], parts: &[Vec<u8>], from: usize, to: usize) -> *mut DataTreeNode {
        let mut path = prefix.to_vec();
        for part in &parts[from..to] {
            if !path.is_empty() {
                path.push(b'.');
            }
            path.extend_from_slice(part);
            row = self.table_row(row, part, &path, TREE_OBJECT);
        }
        row
    }

    /// The row a statement of the current table goes under
    fn section_row(&self, section: Option<usize>) -> *mut DataTreeNode {
        if self.tree.is_null() {
            return null_mut();
        }
        match section {
            Some(i) => self.open[i].row,
            // SAFETY: the tree
            None => unsafe { dt::data_tree_root(self.tree) },
        }
    }

    /// Numbers, dates and times, booleans, inf and nan
    fn parse_scalar(&mut self) -> bool {
        let stop = |b: u8| b",]}# \t\r\n".contains(&b);
        let start = self.pos;
        while !self.at_end() && !stop(self.cur()) {
            self.pos += 1;
        }
        // A date and a time separated by a space: 1979-05-27 07:32:00
        if self.pos - start == 10 && self.at(start + 4) == b'-' && self.pos + 1 < self.text.len() && self.cur() == b' ' && self.at(self.pos + 1).is_ascii_digit() {
            self.pos += 1;
            while !self.at_end() && !stop(self.cur()) {
                self.pos += 1;
            }
        }
        let word = &self.text[start..self.pos];
        if word == b"true" || word == b"false" {
            self.add_token(start, self.pos, STYLE_KEYWORD);
            return true;
        }
        let number = !word.is_empty()
            && (word[0].is_ascii_digit() || word[0] == b'+' || word[0] == b'-' || word == b"inf" || word == b"nan")
            && word.iter().all(|&b| b.is_ascii_alphanumeric() || b"_+-.: ".contains(&b));
        if !number {
            self.pos = start;
            return self.fail(&tr("expected a value"));
        }
        self.add_token(start, self.pos, STYLE_NUMBER);
        true
    }

    /// An array or inline table: items until close, a block when on several
    /// lines
    fn parse_container(&mut self, path: &[u8], depth: c_int, row: *mut DataTreeNode) -> bool {
        let table = self.cur() == b'{';
        let close = if table { b'}' } else { b']' };
        let first = self.line_at(self.pos);
        let mut count: c_uint = 0;
        if depth > MAX_DEPTH {
            return self.fail(&tr("nested too deeply"));
        }
        self.pos += 1;
        loop {
            self.skip_space();
            if self.at_end() {
                if !self.cut {
                    return self.fail(&if table { tr("missing }") } else { tr("missing ]") });
                }
                self.at_cut = true;
                if !row.is_null() {
                    // SAFETY: a node of the tree
                    unsafe { dt::data_tree_set_cut(row) };
                }
                break;
            }
            if self.cur() == close {
                self.note_path(self.pos, path);
                self.pos += 1;
                break;
            }
            let ok = if table {
                let mut parts = Vec::new();
                let key_start = self.pos;
                let mut ok = self.parse_key(&mut parts);
                if ok {
                    let key_path = join_path(path, &parts, 0);
                    let under = if row.is_null() { null_mut() } else { self.walk_tables(row, path, &parts, 0, parts.len() - 1) };
                    let key = parts[parts.len() - 1].clone();
                    let mut key_end = self.pos;
                    while key_end > key_start && (self.text[key_end - 1] == b' ' || self.text[key_end - 1] == b'\t') {
                        key_end -= 1;
                    }
                    self.add_token(key_start, key_end, STYLE_KEY);
                    self.note_path(key_start, &key_path);
                    self.skip_blanks();
                    ok = if !self.at_end() && self.cur() == b'=' { true } else { self.fail(&tr("expected =")) };
                    if ok {
                        self.pos += 1;
                        self.skip_blanks();
                        ok = self.parse_value(&key_path, depth + 1, under, &key);
                    }
                }
                ok
            } else {
                let item_path = indexed(path, count);
                self.note_path(self.pos, &item_path);
                self.parse_value(&item_path, depth + 1, row, count.to_string().as_bytes())
            };
            if !ok {
                return false;
            }
            count += 1;
            if self.at_cut {
                break;
            }
            self.skip_space();
            if !self.at_end() && self.cur() == b',' {
                self.pos += 1;
            } else if !self.at_end() && self.cur() != close {
                return self.fail(&if table { tr("expected , or }") } else { tr("expected , or ]") });
            }
        }
        let last = self.line_at(self.pos.saturating_sub(1));
        if last > first {
            let p = c(path);
            // SAFETY: the outline of this text, a C string
            unsafe { to::text_outline_add_block(self.outline, first, last, p.as_ptr(), depth, if table { OUTLINE_KEYS } else { OUTLINE_ITEMS }, count, 1) };
        }
        true
    }

    /// A value; its row goes under parent (NULL: no tree), named key
    fn parse_value(&mut self, path: &[u8], depth: c_int, parent: *mut DataTreeNode, key: &[u8]) -> bool {
        if self.at_end() || matches!(self.cur(), b'\n' | b'\r' | b'#') {
            return self.fail(&tr("expected a value"));
        }
        let ch = self.cur();
        if ch == b'[' || ch == b'{' {
            let row = if parent.is_null() {
                null_mut()
            } else {
                let (k, p) = (c(key), c(path));
                // SAFETY: a node of the tree, C strings
                unsafe { dt::data_tree_add(parent, if ch == b'{' { TREE_OBJECT } else { TREE_ARRAY }, k.as_ptr(), p.as_ptr()) }
            };
            return self.parse_container(path, depth, row);
        }
        let start = self.pos;
        let string = ch == b'"' || ch == b'\'';
        if !(if string { self.parse_string() } else { self.parse_scalar() }) {
            return false;
        }
        if !parent.is_null() {
            // C read one byte past the text when a cut string ended in a
            // backslash: the value stops at the end of the text
            let n = self.pos.min(self.text.len()) - start;
            let word = &self.text[start..start + n];
            let keyword = !string && (word == b"true" || word == b"false");
            let style = if string { STYLE_STRING } else if keyword { STYLE_KEYWORD } else { STYLE_NUMBER };
            let (k, p) = (c(key), c(path));
            // SAFETY: a node of the tree, C strings; the value is n bytes of the text
            unsafe {
                let node = dt::data_tree_add(parent, TREE_VALUE, k.as_ptr(), p.as_ptr());
                dt::data_tree_set_value(node, self.text.as_ptr().add(start).cast(), n as isize, style);
            }
        }
        true
    }

    fn current(&self) -> Option<usize> {
        self.open.len().checked_sub(1)
    }

    /// [table] or [[array of tables]]
    fn parse_header(&mut self) -> bool {
        let array = self.starts_with(b"[[");
        let start = self.pos;
        self.pos += if array { 2 } else { 1 };
        self.skip_blanks();
        let name_start = self.pos;
        let mut parts = Vec::new();
        if !self.parse_key(&mut parts) {
            return false;
        }
        let mut name_end = self.pos;
        while name_end > name_start && (self.text[name_end - 1] == b' ' || self.text[name_end - 1] == b'\t') {
            name_end -= 1;
        }
        if !self.starts_with(if array { b"]]" } else { b"]" }) {
            return self.fail(&if array { tr("expected ]]") } else { tr("expected ]") });
        }
        self.add_token(start, name_start, STYLE_KEYWORD);
        self.add_token(name_start, name_end, STYLE_KEY);
        self.add_token(self.pos, self.pos + if array { 2 } else { 1 }, STYLE_KEYWORD);
        self.pos += if array { 2 } else { 1 };

        // The tables it is not under are closed
        while let Some(last) = self.open.last() {
            let under = last.parts.len() < parts.len() && last.parts.iter().zip(&parts).all(|(a, b)| a == b);
            if under {
                break;
            }
            self.open.pop();
        }
        let parent = self.current();
        let (prefix, from) = match parent {
            Some(i) => (self.open[i].path.clone(), self.open[i].parts.len()),
            None => (Vec::new(), 0),
        };
        let mut path = join_path(&prefix, &parts, from);
        let mut row = null_mut();
        if !self.tree.is_null() {
            // The tables before its last part, then the table (an entry of the
            // array of tables)
            let under = self.walk_tables(self.section_row(parent), &prefix, &parts, from, parts.len() - 1);
            let name = parts[parts.len() - 1].clone();
            row = self.table_row(under, &name, &path, if array { TREE_ARRAY } else { TREE_OBJECT });
            if array {
                // SAFETY: a node of the tree
                let index = unsafe { dt::data_tree_n_children(row) };
                let (k, e) = (c(index.to_string().as_bytes()), c(&indexed(&path, index)));
                // SAFETY: a node of the tree, C strings
                row = unsafe { dt::data_tree_add(row, TREE_OBJECT, k.as_ptr(), e.as_ptr()) };
            }
        }
        if array {
            let count = self.array_counts.entry(path.clone()).or_insert(0);
            let index = *count;
            *count += 1;
            path = indexed(&path, index);
        }
        if let Some(i) = parent {
            let block = self.open[i].block;
            self.block_mut(block).count += 1;
        }
        let line = self.line_at(start);
        let depth = self.open.len() as c_int + 1;
        self.note_path(start, &path);
        let p = c(&path);
        // SAFETY: the outline of this text, a C string
        let block = unsafe {
            to::text_outline_add_heading(self.outline, name_start, name_end, depth.min(6));
            to::text_outline_add_block(self.outline, line, line, p.as_ptr(), depth, OUTLINE_KEYS, 0, 0)
        };
        self.open.push(Section { parts, path, block, row });
        self.n_tables += 1;
        true
    }

    /// key = value in the current table
    fn parse_pair(&mut self) -> bool {
        let section = self.current();
        let mut parts = Vec::new();
        let start = self.pos;
        if !self.parse_key(&mut parts) {
            return false;
        }
        let mut end = self.pos;
        while end > start && (self.text[end - 1] == b' ' || self.text[end - 1] == b'\t') {
            end -= 1;
        }
        self.add_token(start, end, STYLE_KEY);
        let prefix = section.map_or(Vec::new(), |i| self.open[i].path.clone());
        let path = join_path(&prefix, &parts, 0);
        let under = if self.tree.is_null() { null_mut() } else { self.walk_tables(self.section_row(section), &prefix, &parts, 0, parts.len() - 1) };
        let key = parts[parts.len() - 1].clone();
        self.note_path(start, &path);
        let mut ok = if !self.at_end() && self.cur() == b'=' { true } else { self.fail(&tr("expected =")) };
        if ok {
            self.pos += 1;
            self.skip_blanks();
            let depth = if section.is_some() { self.open.len() as c_int + 1 } else { 1 };
            ok = self.parse_value(&path, depth, under, &key);
        }
        if let (true, Some(i)) = (ok, section) {
            let block = self.open[i].block;
            self.block_mut(block).count += 1;
        }
        self.n_keys += ok as c_uint;
        ok
    }

    /// After a statement: blanks, a comment, the end of the line
    fn end_statement(&mut self) -> bool {
        self.skip_blanks();
        if !self.at_end() && self.cur() == b'#' {
            self.skip_comment();
        }
        if !self.at_end() && self.cur() == b'\r' {
            self.pos += 1;
        }
        if !self.at_end() && self.cur() != b'\n' {
            return self.fail(&tr("expected the end of the line"));
        }
        if !self.at_end() {
            self.pos += 1;
        }
        true
    }

    fn parse_document(&mut self) -> bool {
        if self.text.starts_with(b"\xEF\xBB\xBF") {
            self.pos = 3;
        }
        while !self.at_end() {
            self.skip_blanks();
            if self.at_end() {
                break;
            }
            let ch = self.cur();
            if ch == b'#' || ch == b'\r' || ch == b'\n' {
                // A comment or a blank line
                if !self.end_statement() {
                    return false;
                }
                continue;
            }
            if !(if ch == b'[' { self.parse_header() } else { self.parse_pair() }) {
                return false;
            }
            // The open tables reach this statement
            let last = self.line_at(self.pos.saturating_sub(1));
            for i in 0..self.open.len() {
                let block = self.block_mut(self.open[i].block);
                block.last = block.last.max(last);
            }
            if self.at_cut {
                break;
            }
            if !self.end_statement() {
                return false;
            }
        }
        if self.n_tables == 0 && self.n_keys == 0 && !self.any_token {
            return self.fail(&tr("empty document"));
        }
        true
    }
}

impl Drop for Parser<'_> {
    fn drop(&mut self) {
        // SAFETY: the outline is owned
        unsafe { to::text_outline_free(self.outline) };
    }
}

/// Parse text (the tree too if tree is not NULL)
///
/// # Safety
/// `text` holds len bytes; `error` is NULL or a GError location.
unsafe fn parse_text<'a>(text: *const c_char, len: usize, cut: bool, tree: *mut DataTree, error: *mut *mut c_void) -> (Parser<'a>, bool) {
    let mut bytes: &[u8] = if text.is_null() || len == 0 { &[] } else { std::slice::from_raw_parts(text.cast(), len) };
    if cut {
        // The last line is incomplete
        let keep = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |k| k + 1);
        bytes = &bytes[..keep];
    }
    let outline = to::text_outline_new(if bytes.is_empty() { c"".as_ptr() } else { bytes.as_ptr().cast() }, bytes.len());
    let mut p = Parser {
        text: bytes,
        pos: 0,
        error,
        at_cut: false,
        cut,
        outline,
        any_token: false,
        open: Vec::new(),
        array_counts: HashMap::new(),
        n_tables: 0,
        n_keys: 0,
        tree,
        rows: HashMap::new(),
    };
    let ok = p.parse_document();
    (p, ok)
}

unsafe fn note_long(doc: *mut PreviewDoc, fold: *const PreviewFold, level: c_int) {
    if (fold.is_null() || (*fold).level == pd::FOLD_AUTO) && level != pd::FOLD_OPEN {
        pd::preview_doc_note(doc, tr("Long document: the deeper levels are folded (Tab folds or opens a block, Shift+Tab changes the level)").as_ptr());
    }
}

/// # Safety
/// `doc` is a PreviewDoc; `text` holds len bytes; `fold` is NULL or a
/// PreviewFold; `info` NULL or a TomlViewInfo; `error` NULL or a GError
/// location.
#[no_mangle]
pub unsafe extern "C" fn toml_view_append(doc: *mut PreviewDoc, text: *const c_char, len: usize, cut: Gboolean, fold: *const PreviewFold, info: *mut TomlViewInfo, error: *mut *mut c_void) -> Gboolean {
    let (p, ok) = parse_text(text, len, cut != 0, null_mut(), error);
    if ok {
        let level = to::text_outline_level(p.outline, fold);
        if !info.is_null() {
            *info = TomlViewInfo { n_tables: p.n_tables, n_keys: p.n_keys, level, cut: p.at_cut as Gboolean };
        }
        note_long(doc, fold, level);
        to::text_outline_print(p.outline, doc, fold, level);
        if cut != 0 {
            // The rest was not read
            pd::preview_doc_append(doc, STYLE_COMMENT, "…\n\0".as_ptr().cast());
        }
    }
    ok as Gboolean
}

/// The dimmed summary line ("TOML · 4 tables"), the note, then body
unsafe fn append_summary(doc: *mut PreviewDoc, n_tables: c_uint, n_keys: c_uint, note: *const c_char, body: *mut PreviewDoc) {
    pd::set_layout(doc, true, false);
    let (n, format) = if n_tables > 0 {
        (n_tables, ntr("TOML · %s table\n", "TOML · %s tables\n", n_tables as u64))
    } else {
        (n_keys, ntr("TOML · %s key\n", "TOML · %s keys\n", n_keys as u64))
    };
    let count = glib::take(preview_doc_count(n as u64)).unwrap_or_default();
    let line = cstring(&glib::printf_s(&format, &count));
    pd::preview_doc_append(doc, pd::STYLE_DIM, line.as_ptr());
    if !note.is_null() {
        pd::preview_doc_note(doc, note);
    }
    pd::append(doc, b"\n");
    // With its fold points and paths
    preview_doc_append_doc(doc, body);
}

/// # Safety
/// As toml_view_append(); `note` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn toml_view_build(doc: *mut PreviewDoc, text: *const c_char, len: usize, cut: Gboolean, fold: *const PreviewFold, note: *const c_char, error: *mut *mut c_void) -> Gboolean {
    let body = pd::preview_doc_new();
    let mut info = TomlViewInfo { n_tables: 0, n_keys: 0, level: 0, cut: 0 };
    let ok = toml_view_append(body, text, len, cut, fold, &mut info, error) != 0;
    if ok {
        append_summary(doc, info.n_tables, info.n_keys, note, body);
    }
    pd::preview_doc_free(body);
    ok as Gboolean
}

/// # Safety
/// As toml_view_build().
#[no_mangle]
pub unsafe extern "C" fn toml_view_build_tree(doc: *mut PreviewDoc, text: *const c_char, len: usize, cut: Gboolean, fold: *const PreviewFold, note: *const c_char, error: *mut *mut c_void) -> Gboolean {
    let tree = dt::data_tree_new();
    let (p, ok) = parse_text(text, len, cut != 0, tree, error);
    let (n_tables, n_keys) = (p.n_tables, p.n_keys);
    drop(p);
    if ok {
        if cut != 0 {
            dt::data_tree_set_cut(dt::data_tree_root(tree));
        }
        let body = pd::preview_doc_new();
        let level = dt::data_tree_level(tree, fold);
        note_long(body, fold, level);
        dt::data_tree_print(tree, body, fold, level);
        append_summary(doc, n_tables, n_keys, note, body);
        pd::preview_doc_free(body);
    }
    dt::data_tree_free(tree);
    ok as Gboolean
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        let parts = vec![b"a".to_vec(), b"\"b.c\"".to_vec()];
        assert_eq!(join_path(b"", &parts, 0), b"a.\"b.c\"");
        assert_eq!(join_path(b"x", &parts, 1), b"x.\"b.c\"");
        assert_eq!(indexed(b"deps", 2), b"deps[2]");
    }
}
