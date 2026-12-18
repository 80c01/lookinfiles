//! JSON pretty-printing for the preview (formats/json_view.rs), and the
//! JSON values the protocols read (LSP, DAP, Jupyter). The parser and the
//! printer are safe Rust; the json_value_* functions at the end are the
//! C-shaped API of the modules not moved yet, small wrappers of the safe
//! methods of JsonValue.

use crate::preview::preview_doc::{self as pd, count_text, fold_is_folded, DocWriter, OwnedDoc, PreviewFold};
use crate::formats::data_tree::{DataTree, DataTreeNode};
use crate::gettext::{ntr, tr};
use crate::glib;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};
use std::sync::Arc;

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

/// What json_view_append() found
#[derive(Clone, Copy, Default)]
pub struct JsonViewInfo {
    /// JSON Lines: several values
    pub lines: bool,
    pub n_values: c_uint,
    /// b'{', b'[' or 0 for a scalar
    pub root: u8,
    pub n_root_items: c_uint,
    pub level: c_int,
    /// The cut text ended inside a value
    pub cut: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Object = 0,
    Array = 1,
    String = 2,
    Number = 3,
    Keyword = 4,
}

/// A JSON value: its token and key are ranges of the parsed text, which
/// every value of a document shares
pub struct JsonValue {
    kind: Kind,
    src: Arc<[u8]>,
    /// Raw token (strings with their quotes): start and length
    token: (usize, usize),
    /// Member name as written (quoted or not)
    key: Option<(usize, usize)>,
    /// Objects and arrays
    children: Option<Vec<Box<JsonValue>>>,
    /// Container that the end of a cut text left open
    cut: bool,
}

impl JsonValue {
    fn token(&self) -> &[u8] {
        &self.src[self.token.0..self.token.0 + self.token.1]
    }

    fn key(&self) -> Option<&[u8]> {
        self.key.map(|(start, len)| &self.src[start..start + len])
    }

    fn is_scalar(&self) -> bool {
        self.children.is_none()
    }

    fn items(&self) -> &[Box<JsonValue>] {
        self.children.as_deref().unwrap_or(&[])
    }
}

// --- Parsing ---

struct Parser {
    text: Arc<[u8]>,
    /// May go one past the end after a backslash ending the text, as in C
    pos: usize,
    /// The first error ("line 3, column 7: missing }")
    error: Option<Vec<u8>>,
    /// The text stops before the end of the file
    cut: bool,
    /// Parsing reached the end of the cut text
    at_cut: bool,
}

fn is_word_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$' | b'-' | b'+' | b'.')
}

impl Parser {
    fn new(text: &[u8], cut: bool) -> Self {
        Self { text: Arc::from(text), pos: 0, error: None, cut, at_cut: false }
    }

    fn at(&self, i: usize) -> Option<u8> {
        self.text.get(i).copied()
    }

    fn more(&self) -> bool {
        self.pos < self.text.len()
    }

    fn fail(&mut self, what: &CStr) -> bool {
        if self.error.is_none() {
            let (mut line, mut col) = (1u32, 1u32);
            for &c in &self.text[..self.pos.min(self.text.len())] {
                if c == b'\n' {
                    line = line.wrapping_add(1);
                    col = 1;
                } else {
                    col = col.wrapping_add(1);
                }
            }
            let args = [glib::Arg::U(line), glib::Arg::U(col), glib::Arg::S(what.to_bytes())];
            // The message was a C string
            self.error = Some(glib::until_nul(&glib::printf(&tr("line %1$u, column %2$u: %3$s"), &args)).to_vec());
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
        Box::new(JsonValue { kind, src: self.text.clone(), token: (start, self.pos - start), key: None, children: None, cut: false })
    }

    fn parse_container(&mut self, depth: u32) -> Option<Box<JsonValue>> {
        let object = self.text[self.pos] == b'{';
        let close = if object { b'}' } else { b']' };
        let mut node = Box::new(JsonValue {
            kind: if object { Kind::Object } else { Kind::Array },
            src: self.text.clone(),
            token: (0, 0),
            key: None,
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
            let mut key = None;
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
                key = Some((start, self.pos - start));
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

/// The values of a document (several for JSON Lines), or the error when it
/// is not JSON; the flag: the cut text ended inside a value
fn parse_document(text: &[u8], cut: bool) -> Result<(Vec<Box<JsonValue>>, bool), Vec<u8>> {
    let mut p = Parser::new(text, cut);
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
    if ok {
        Ok((values, p.at_cut))
    } else {
        Err(p.error.unwrap_or_default())
    }
}

// --- Printing ---

struct Printer<'d, 'w, 'f> {
    doc: &'d mut DocWriter<'w>,
    lines: u32,
    stopped: bool,
    fold: Option<&'f PreviewFold>,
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
        width += child.token.1 + 2;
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

impl Printer<'_, '_, '_> {
    fn newline(&mut self, indent: u32) {
        self.lines += 1;
        if self.lines >= MAX_LINES {
            self.stopped = true;
        }
        self.doc.append(b"\n");
        self.line_start = self.doc.offset();
        for _ in 0..indent {
            self.doc.append(b"  ");
        }
    }

    fn print_scalar(&mut self, node: &JsonValue) {
        let start = self.doc.offset();
        self.doc.append(node.token());
        let end = self.doc.offset();
        self.doc.add_span(start, end, scalar_style(node));
    }

    fn print_folded(&mut self, node: &JsonValue) {
        let object = node.kind == Kind::Object;
        self.doc.append(if object { "{…}" } else { "[…]" }.as_bytes());
        let start = self.doc.offset();
        let n = node.items().len() as u32;
        let format = if object { ntr("  %u key", "  %u keys", n as u64) } else { ntr("  %u item", "  %u items", n as u64) };
        self.doc.append(glib::until_nul(&glib::printf_u(&format, &[n])));
        let end = self.doc.offset();
        self.doc.add_span(start, end, STYLE_COMMENT);
    }

    fn print_node(&mut self, node: &JsonValue, indent: u32) {
        if self.stopped {
            return;
        }
        let line_start = self.line_start;
        // The paths were C strings
        let path = glib::until_nul(&self.path).to_vec();
        self.doc.add_path(line_start, &path); // every value starts its line
        if let Some(key) = node.key() {
            let start = self.doc.offset();
            self.doc.append(key);
            let end = self.doc.offset();
            self.doc.add_span(start, end, STYLE_KEY);
            if self.outline && indent == 1 {
                let quoted = key[0] == b'"' || key[0] == b'\'';
                let (s, e) = if quoted { (start + 1, end - 1) } else { (start, end) };
                self.doc.add_span(s, e, pd::STYLE_OUTLINE1);
            }
            self.doc.append(b": ");
        }
        if node.is_scalar() {
            self.print_scalar(node);
            return;
        }
        let object = node.kind == Kind::Object;
        let items = node.items();
        if items.is_empty() {
            self.doc.append(if object { b"{" } else { b"[" });
            if node.cut {
                self.doc.append_styled(STYLE_COMMENT, "…".as_bytes());
            } else {
                self.doc.append(if object { b"}" } else { b"]" });
            }
            return;
        }
        if fits_inline(node) {
            self.doc.append(b"[");
            for (i, child) in items.iter().enumerate() {
                if i > 0 {
                    self.doc.append(b", ");
                }
                self.print_scalar(child);
            }
            self.doc.append(b"]");
            return;
        }
        if fold_is_folded(self.fold, Some(&path), indent as c_int, self.level) {
            self.print_folded(node);
            let end = self.doc.offset();
            self.doc.add_fold(line_start, end, Some(&path), true);
            return;
        }
        self.doc.append(if object { b"{" } else { b"[" });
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
                self.doc.append(b",");
            }
        }
        if !self.stopped {
            self.newline(indent);
            self.doc.add_path(self.line_start, &path);
            if node.cut {
                self.doc.append_styled(STYLE_COMMENT, "…".as_bytes()); // the rest was not read
            } else {
                self.doc.append(if object { b"}" } else { b"]" });
            }
            let end = self.doc.offset();
            self.doc.add_fold(line_start, end, Some(&path), false);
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
fn resolve_level(values: &[Box<JsonValue>], fold: Option<&PreviewFold>) -> c_int {
    if let Some(fold) = fold.filter(|f| f.level != pd::FOLD_AUTO) {
        return fold.level;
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
        lines: values.len() > 1,
        n_values: values.len() as c_uint,
        root: match first.kind {
            Kind::Object => b'{',
            Kind::Array => b'[',
            _ => 0,
        },
        n_root_items: first.children.as_ref().map_or(0, |c| c.len() as c_uint),
        level: 0,
        cut: at_end,
    }
}

fn note_long(doc: &mut DocWriter, fold: Option<&PreviewFold>, level: c_int) {
    if fold.is_none_or(|f| f.level == pd::FOLD_AUTO) && level != pd::FOLD_OPEN {
        doc.note(tr("Long document: the deeper levels are folded (Tab folds or opens a block, Shift+Tab changes the level)").as_bytes());
    }
}

/// The coloured JSON of text, every block open unless it is long; what
/// was found, or the error ("line 3, column 7: missing }")
pub fn json_view_append(doc: &mut DocWriter, text: &[u8]) -> Result<JsonViewInfo, Vec<u8>> {
    json_view_append_folded(doc, text, false, None)
}

/// As json_view_append(), cut: the text stops before the end of the file;
/// the blocks folded as fold says
pub fn json_view_append_folded(doc: &mut DocWriter, text: &[u8], cut: bool, fold: Option<&PreviewFold>) -> Result<JsonViewInfo, Vec<u8>> {
    let (values, at_end) = parse_document(text, cut)?;
    let mut result = document_info(&values, at_end);
    result.level = resolve_level(&values, fold);
    let (lines, root, level) = (result.lines, result.root, result.level);
    note_long(doc, fold, level);
    let line_start = doc.offset();
    let mut pr = Printer { doc, lines: 0, stopped: false, fold, level, path: Vec::new(), line_start, outline: !lines && root == b'{' };
    for (i, v) in values.iter().enumerate() {
        if pr.stopped {
            break;
        }
        if i > 0 {
            pr.doc.append(b"\n");
            pr.newline(0);
        }
        pr.path.clear();
        pr.path.push(b'$');
        if lines {
            pr.path.extend_from_slice(format!("[{i}]").as_bytes());
        }
        pr.print_node(v, 0);
    }
    let stopped = pr.stopped;
    doc.append(b"\n");
    if stopped {
        doc.note(&glib::printf_u(&tr("… (stopped after %u lines)"), &[MAX_LINES]));
    }
    Ok(result)
}

/// The dimmed summary line ("Object · 12 keys"), the note, then body
fn append_summary(doc: &mut DocWriter, info: &JsonViewInfo, note: Option<&[u8]>, body: &OwnedDoc) {
    doc.set_layout(true, false);
    let lines = info.lines;
    let n = if lines { info.n_values } else { info.n_root_items };
    let count = count_text(n as u64);
    let format = if lines {
        Some(ntr("JSON Lines · %s record\n", "JSON Lines · %s records\n", info.n_values as u64))
    } else if info.root == b'{' {
        Some(ntr("Object · %s key\n", "Object · %s keys\n", info.n_root_items as u64))
    } else if info.root == b'[' {
        Some(ntr("Array · %s item\n", "Array · %s items\n", info.n_root_items as u64))
    } else {
        None
    };
    if let Some(format) = format {
        doc.append_styled(pd::STYLE_DIM, &glib::printf_s(&format, &count));
    }
    if let Some(note) = note {
        doc.note(note);
    }
    if !doc.text().is_empty() {
        doc.append(b"\n");
    }
    // With its fold points and paths
    doc.append_doc(body);
}

/// The summary line, the note, then the coloured JSON; or the error
pub fn json_view_build(doc: &mut DocWriter, text: &[u8], cut: bool, fold: Option<&PreviewFold>, note: Option<&[u8]>) -> Result<(), Vec<u8>> {
    let mut body = OwnedDoc::new();
    let info = json_view_append_folded(&mut body.writer(), text, cut, fold)?;
    append_summary(doc, &info, note, &body);
    Ok(())
}

// --- Tree ---

/// The row of node under parent, named key, at path
fn add_row(tree: &mut DataTree, parent: DataTreeNode, node: &JsonValue, key: Option<&[u8]>, path: &mut Vec<u8>) {
    let kind = match node.kind {
        Kind::Object => TREE_OBJECT,
        Kind::Array => TREE_ARRAY,
        _ => TREE_VALUE,
    };
    let row = tree.add(parent, kind, key, Some(path));
    if kind == TREE_VALUE {
        tree.set_value(row, node.token(), scalar_style(node));
        return;
    }
    if node.cut {
        tree.set_cut(row);
    }
    add_children(tree, row, node, path);
}

/// Members by name, items by index
fn add_children(tree: &mut DataTree, row: DataTreeNode, node: &JsonValue, path: &mut Vec<u8>) {
    let path_len = path.len();
    for (i, child) in node.items().iter().enumerate() {
        let key = if child.key.is_none() { i.to_string().into_bytes() } else { dup_key(child) };
        path_push(path, child, i);
        add_row(tree, row, child, Some(&key), path);
        path.truncate(path_len);
    }
}

/// The summary line, the note, then the values as a tree; or the error
pub fn json_view_build_tree(doc: &mut DocWriter, text: &[u8], cut: bool, fold: Option<&PreviewFold>, note: Option<&[u8]>) -> Result<(), Vec<u8>> {
    let (values, at_end) = parse_document(text, cut)?;
    let info = document_info(&values, at_end);
    let mut tree = DataTree::new();
    let root = tree.root();
    let mut path = b"$".to_vec();
    if info.lines {
        for (i, v) in values.iter().enumerate() {
            path = format!("$[{i}]").into_bytes();
            add_row(&mut tree, root, v, Some(i.to_string().as_bytes()), &mut path);
        }
    } else {
        let value = &values[0];
        if value.children.is_some() {
            add_children(&mut tree, root, value, &mut path); // the members of the document are the first level
            if value.cut {
                tree.set_cut(root);
            }
        } else {
            add_row(&mut tree, root, value, None, &mut path);
        }
    }
    drop(values);
    let mut body = OwnedDoc::new();
    let level = tree.level(fold);
    note_long(&mut body.writer(), fold, level);
    tree.print(&mut body.writer(), fold, level);
    append_summary(doc, &info, note, &body);
    Ok(())
}

// --- Reading values ---

/// g_ascii_strtoull(hex, NULL, 16) of the 4 bytes at text[from..], cast
/// to a gunichar
fn hex4(text: &[u8], from: usize) -> u32 {
    glib::ascii_strtoull(&text[from..from + 4], 16).0 as u32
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
                    // g_unichar_validate(): below 0x110000, not a surrogate
                    if let Some(ch) = char::from_u32(cp).filter(|_| cp != 0) {
                        out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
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

/// json_value_get_type() values (JsonValueType)
pub const OBJECT: c_int = Kind::Object as c_int;
pub const ARRAY: c_int = Kind::Array as c_int;
pub const STRING: c_int = Kind::String as c_int;
pub const NUMBER: c_int = Kind::Number as c_int;
pub const KEYWORD: c_int = Kind::Keyword as c_int;

impl JsonValue {
    /// One JSON value (JSON5 accepted: comments, single quotes, bare
    /// names), or the error ("line 3, column 7: missing }")
    pub fn parse(text: &[u8]) -> Result<Box<JsonValue>, Vec<u8>> {
        let mut p = Parser::new(text, false);
        let Some(node) = p.parse_value(0) else {
            return Err(p.error.unwrap_or_default());
        };
        p.skip_space(false);
        if p.more() {
            p.fail(&tr("unexpected text after the value"));
            return Err(p.error.unwrap_or_default());
        }
        Ok(node)
    }

    /// OBJECT, ARRAY, STRING, NUMBER or KEYWORD
    pub fn kind(&self) -> c_int {
        self.kind as c_int
    }

    /// The member of an object named key (none for other values)
    pub fn get(&self, key: &[u8]) -> Option<&JsonValue> {
        if self.kind != Kind::Object {
            return None;
        }
        self.items().iter().find(|c| key_equals(c, key)).map(|c| &**c)
    }

    /// Members of an object, items of an array (0 for a scalar)
    pub fn len(&self) -> usize {
        self.items().len()
    }

    pub fn is_empty(&self) -> bool {
        self.items().is_empty()
    }

    /// A member or an item by index
    pub fn item(&self, index: usize) -> Option<&JsonValue> {
        self.items().get(index).map(|c| &**c)
    }

    /// The name of a member, unescaped (none for an item)
    pub fn key_text(&self) -> Option<Vec<u8>> {
        self.key.is_some().then(|| dup_key(self))
    }

    /// A scalar as text: a string unescaped, other tokens as written
    pub fn string(&self) -> Option<Vec<u8>> {
        dup_string(self)
    }

    /// A string, or the strings of an array joined (as Jupyter writes
    /// multi-line text); none for other values
    pub fn text(&self) -> Option<Vec<u8>> {
        match self.kind {
            Kind::String => self.string(),
            Kind::Array => {
                let mut out = Vec::new();
                for part in self.items().iter().filter_map(|c| dup_string(c)) {
                    out.extend_from_slice(glib::until_nul(&part));
                }
                Some(out)
            }
            _ => None,
        }
    }

    /// A number (0 for other values)
    pub fn number(&self) -> f64 {
        if self.kind == Kind::Number {
            glib::ascii_strtod(self.token()).0
        } else {
            0.0
        }
    }

    /// A whole number >= 0 member, or -1
    pub fn whole_member(&self, key: &[u8]) -> c_int {
        let Some(m) = self.get(key).filter(|m| m.kind == Kind::Number) else { return -1 };
        let d = m.number();
        if d >= 0.0 && d < c_int::MAX as f64 {
            d as c_int
        } else {
            -1
        }
    }

    /// The value as strict JSON (NaN and Infinity written null)
    pub fn to_json(&self) -> Vec<u8> {
        let mut out = Vec::new();
        append_json(&mut out, self);
        out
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

// --- The C-shaped API of the modules not moved yet ---

/// The bytes of a pointer and a length (none for NULL)
///
/// # Safety
/// `text` is NULL or holds len bytes.
unsafe fn text_slice<'a>(text: *const c_char, len: usize) -> &'a [u8] {
    if text.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(text.cast(), len)
    }
}

/// # Safety
/// `text` holds len bytes (copied); `error` is NULL or a GError location.
pub unsafe extern "C" fn json_value_parse(text: *const c_char, len: usize, error: *mut *mut c_void) -> *mut JsonValue {
    match JsonValue::parse(text_slice(text, len)) {
        Ok(v) => Box::into_raw(v),
        Err(message) => {
            glib::set_gerror(error, glib::io_error(gtk4::gio::IOErrorEnum::InvalidData, &message));
            null_mut()
        }
    }
}

/// # Safety
/// `value` is NULL or from json_value_parse().
pub unsafe extern "C" fn json_value_free(value: *mut JsonValue) {
    if !value.is_null() {
        drop(Box::from_raw(value));
    }
}

/// # Safety
/// `value` is a JsonValue (C crashed on NULL: KEYWORD here).
pub unsafe extern "C" fn json_value_get_type(value: *const JsonValue) -> c_int {
    value.as_ref().map_or(KEYWORD, JsonValue::kind)
}

/// # Safety
/// `value` is NULL or a JsonValue; `key` NULL or a C string.
pub unsafe extern "C" fn json_value_get(value: *const JsonValue, key: *const c_char) -> *const JsonValue {
    match (value.as_ref(), glib::cstr(key)) {
        (Some(v), Some(key)) => v.get(key).map_or(null(), |c| c as *const JsonValue),
        _ => null(),
    }
}

/// # Safety
/// `value` is NULL or a JsonValue.
pub unsafe extern "C" fn json_value_get_length(value: *const JsonValue) -> c_uint {
    value.as_ref().map_or(0, |v| v.len() as c_uint)
}

/// # Safety
/// `value` is NULL or a JsonValue.
pub unsafe extern "C" fn json_value_get_item(value: *const JsonValue, index: c_uint) -> *const JsonValue {
    value.as_ref().and_then(|v| v.item(index as usize)).map_or(null(), |c| c as *const JsonValue)
}

/// # Safety
/// `member` is NULL or a JsonValue.
pub unsafe extern "C" fn json_value_dup_key(member: *const JsonValue) -> *mut c_char {
    member.as_ref().and_then(JsonValue::key_text).map_or(null_mut(), |k| glib::strdup(&k))
}

/// # Safety
/// `value` is NULL or a JsonValue.
pub unsafe extern "C" fn json_value_dup_string(value: *const JsonValue) -> *mut c_char {
    value.as_ref().and_then(JsonValue::string).map_or(null_mut(), |s| glib::strdup(&s))
}

/// # Safety
/// `value` is NULL or a JsonValue.
pub unsafe extern "C" fn json_value_dup_text(value: *const JsonValue) -> *mut c_char {
    value.as_ref().and_then(JsonValue::text).map_or(null_mut(), |s| glib::strdup(&s))
}

/// # Safety
/// `value` is NULL or a JsonValue.
pub unsafe extern "C" fn json_value_get_number(value: *const JsonValue) -> f64 {
    value.as_ref().map_or(0.0, JsonValue::number)
}

/// The member key of v (NULL when v is NULL or has none)
///
/// # Safety
/// `v` is NULL or a JsonValue.
pub unsafe fn member(v: *const JsonValue, key: &CStr) -> *const JsonValue {
    v.as_ref().and_then(|v| v.get(key.to_bytes())).map_or(null(), |c| c as *const JsonValue)
}

/// A whole number >= 0 member of v, or -1
///
/// # Safety
/// `v` is NULL or a JsonValue.
pub unsafe fn whole_member(v: *const JsonValue, key: &CStr) -> c_int {
    v.as_ref().map_or(-1, |v| v.whole_member(key.to_bytes()))
}

/// # Safety
/// `value` is NULL or a JsonValue.
pub unsafe extern "C" fn json_value_to_json(value: *const JsonValue) -> *mut c_char {
    glib::strdup(&value.as_ref().map_or_else(|| b"null".to_vec(), JsonValue::to_json))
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
