//! YAML preview (formats/yaml_view.rs)

#![forbid(unsafe_code)]

use crate::formats::data_tree::DataKind;
use crate::formats::data_tree::{DataTree, DataTreeNode};
use crate::formats::text_outline::OutlineRows;
use crate::formats::text_outline::TextOutline;
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::PreviewStyle;
use crate::preview::preview_doc::{self as pd, count_text, DocWriter, OwnedDoc, PreviewFold};
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, CStr};

const NO_BLOCK: c_uint = c_uint::MAX;
const MAX_DEPTH: usize = 128;

/// What yaml_view_append() found
#[derive(Clone, Copy, Default)]
pub struct YamlViewInfo {
    pub n_documents: c_uint,
    /// b'm' for a mapping, b's' for a sequence, 0 for a scalar
    pub root: u8,
    pub n_root: c_uint,
    pub level: c_int,
    pub cut: bool,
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
    row: Option<DataTreeNode>,
}

struct Parser<'a> {
    text: &'a [u8],
    /// The first error: "line 3, column 7: bad indentation"
    error: RefCell<Option<Vec<u8>>>,
    cut: bool,
    at_cut: bool,
    outline: TextOutline,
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
    root: u8,
    n_root: c_uint,
    any_token: bool,
    tree: Option<DataTree>,
    value_row: Option<DataTreeNode>,
    value_text: Vec<u8>,
    value_style: PreviewStyle,
    block_folded: bool,
}

fn is_blank(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

fn is_word(s: &[u8], words: &[&[u8]]) -> bool {
    words.contains(&s)
}

fn scalar_style(s: &[u8]) -> PreviewStyle {
    const KEYWORDS: &[&[u8]] = &[
        b"null", b"Null", b"NULL", b"~", b"true", b"True", b"TRUE", b"false", b"False", b"FALSE", b"yes", b"Yes",
        b"YES", b"no", b"No", b"NO", b"on", b"On", b"ON", b"off", b"Off", b"OFF",
    ];
    const NUMBERS: &[&[u8]] =
        &[b".inf", b".Inf", b".INF", b"-.inf", b"+.inf", b"-.Inf", b"+.Inf", b".nan", b".NaN", b".NAN"];
    if is_word(s, KEYWORDS) {
        return PreviewStyle::Keyword;
    }
    if is_word(s, NUMBERS) {
        return PreviewStyle::Number;
    }
    let mut number = !s.is_empty()
        && (s[0].is_ascii_digit()
            || (matches!(s[0], b'-' | b'+' | b'.') && s.len() > 1 && (s[1].is_ascii_digit() || s[1] == b'.')));
    if number {
        number = s.iter().all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'+' | b'-' | b'.' | b':'));
    }
    if number {
        PreviewStyle::Number
    } else {
        PreviewStyle::String
    }
}

impl<'a> Parser<'a> {
    fn new(text: &'a [u8], cut: bool, tree: Option<DataTree>) -> Self {
        Self {
            text,
            error: RefCell::new(None),
            cut,
            at_cut: false,
            outline: TextOutline::new(text),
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
            value_row: None,
            value_text: Vec::new(),
            value_style: PreviewStyle::Plain,
            block_folded: false,
        }
    }

    fn fail_at(&self, pos: usize, what: &CStr) -> bool {
        let mut error = self.error.borrow_mut();
        if error.is_none() {
            let (mut line, mut col): (c_uint, c_uint) = (1, 1);
            for &b in &self.text[..pos.min(self.text.len())] {
                if b == b'\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
            }
            let args = [glib::Arg::U(line), glib::Arg::U(col), glib::Arg::S(what.to_bytes())];
            // The message was a C string
            *error = Some(glib::until_nul(&glib::printf(&tr("line %1$u, column %2$u: %3$s"), &args)).to_vec());
        }
        false
    }

    fn add_token(&mut self, start: usize, end: usize, style: PreviewStyle) {
        self.outline.add_token(start, end, style);
        self.any_token |= end > start;
    }

    fn line_end(&self, pos: usize) -> usize {
        let mut end = self.text[pos..].iter().position(|&b| b == b'\n').map_or(self.text.len(), |r| pos + r);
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
        pos < end
            && (self.text[pos] == b'?' || self.text[pos] == b':')
            && (pos + 1 == end || is_blank(self.text[pos + 1]))
    }

    fn end_of_line(&mut self, pos: usize) -> bool {
        let end = self.line_end(pos);
        let pos = self.skip_blanks(pos, end);
        if pos < end && self.text[pos] == b'#' {
            self.add_token(pos, end, PreviewStyle::Comment);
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
                i += if (c == b'"' && self.text[i] == b'\\') || (c == b'\'' && self.text[i] == b'\'') { 2 } else { 1 };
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

    fn parent_row(&self) -> Option<DataTreeNode> {
        self.open.last().and_then(|n| n.row)
    }

    fn flush_value(&mut self) {
        if let (Some(row), Some(tree)) = (self.value_row.take(), self.tree.as_mut()) {
            tree.set_value(row, &self.value_text, self.value_style);
        }
    }

    fn start_value(&mut self, parent: Option<DataTreeNode>, key: Option<&[u8]>, path: &[u8]) {
        let Some(parent) = parent.filter(|_| self.tree.is_some()) else { return };
        self.flush_value();
        let path = (!path.is_empty()).then_some(path);
        self.value_row = self.tree.as_mut().map(|tree| tree.add(parent, DataKind::Value, key, path));
        self.value_text.clear();
        self.value_style = PreviewStyle::Plain;
    }

    fn add_value_text(&mut self, start: usize, end: usize, style: PreviewStyle, separator: &[u8]) {
        if self.value_row.is_none() {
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

    fn document_row(&mut self, kind: DataKind, path: &[u8]) -> Option<DataTreeNode> {
        let doc = self.doc;
        let many_docs = self.many_docs;
        let tree = self.tree.as_mut()?;
        if !many_docs {
            return Some(tree.root());
        }
        let root = tree.root();
        Some(tree.add(root, kind, Some(format!("{doc}").as_bytes()), Some(path)))
    }

    fn push(
        &mut self,
        kind: NodeKind,
        indent: c_int,
        path: &[u8],
        depth: c_int,
        first: c_uint,
        key: Option<&[u8]>,
    ) -> bool {
        if self.open.len() >= MAX_DEPTH {
            let line_start = self.outline.line_start(first);
            return self.fail_at(line_start, &tr("nested too deeply"));
        }
        let block = if depth > 0 {
            self.outline.add_block(
                first,
                first,
                Some(path),
                depth,
                if kind == NodeKind::Map { OutlineRows::Keys } else { OutlineRows::Items },
                0,
                false,
            )
        } else {
            NO_BLOCK
        };
        let row_kind = if kind == NodeKind::Map { DataKind::Object } else { DataKind::Array };
        let parent = self.parent_row();
        let row = if depth == 0 {
            self.document_row(row_kind, path)
        } else {
            match (parent, self.tree.as_mut()) {
                (Some(parent), Some(tree)) => Some(tree.add(parent, row_kind, key, Some(path))),
                _ => None,
            }
        };
        self.open.push(Node { kind, indent, path: path.to_vec(), depth, block, count: 0, row });
        true
    }

    fn pop(&mut self) {
        let Some(node) = self.open.pop() else { return };
        if node.block != NO_BLOCK {
            self.outline.block(node.block).count = node.count;
        } else if self.doc == 0 {
            self.root = if node.kind == NodeKind::Map { b'm' } else { b's' };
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

    fn pending_empty(&mut self) {
        if self.pending {
            let parent = self.parent_row();
            let key = std::mem::take(&mut self.pending_key);
            let path = std::mem::take(&mut self.pending_path);
            self.start_value(parent, Some(&key), &path);
            self.flush_value();
        }
    }

    fn close_all(&mut self) {
        self.pending_empty();
        self.flush_value();
        while !self.open.is_empty() {
            self.pop();
        }
        self.clear_pending();
        self.root_seen = false;
        self.scalar_doc = false;
    }

    fn extend(&mut self, line: c_uint) {
        for node in &self.open {
            if node.block != NO_BLOCK {
                let block = self.outline.block(node.block);
                block.last = block.last.max(line);
            }
        }
    }

    fn skip_properties(&mut self, mut pos: usize) -> usize {
        let end = self.line_end(pos);
        while pos < end && (self.text[pos] == b'&' || self.text[pos] == b'!') {
            let start = pos;
            while pos < end && !is_blank(self.text[pos]) {
                pos += 1;
            }
            self.add_token(start, pos, PreviewStyle::Keyword);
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

    fn scan_flow(&mut self, pos: usize, items: &mut c_uint) -> Option<usize> {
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
                self.add_token(i, end, PreviewStyle::String);
                item |= depth == 1;
                i = end;
            } else if c == b'#' && i > pos && (is_blank(self.text[i - 1]) || self.text[i - 1] == b'\n') {
                let end = self.line_end(i);
                self.add_token(i, end, PreviewStyle::Comment);
                i = end;
            } else if is_blank(c) || c == b'\n' || c == b'\r' {
                i += 1;
            } else {
                let start = i;
                // Note: unlike C's strchr(",[]{}\n\r", '\0'), handle NUL safely without spinning forever
                while i < self.text.len()
                    && !matches!(self.text[i], b',' | b'[' | b']' | b'{' | b'}' | b'\n' | b'\r')
                    && !(self.text[i] == b':'
                        && (i + 1 >= self.text.len()
                            || matches!(self.text[i + 1], b' ' | b'\t' | b'\n' | b'\r' | b',' | b']' | b'}' | 0)))
                {
                    i += 1;
                }
                let mut end = i;
                while end > start && is_blank(self.text[end - 1]) {
                    end -= 1;
                }
                let key = i < self.text.len() && self.text[i] == b':';
                let style = if key { PreviewStyle::Key } else { scalar_style(&self.text[start..end]) };
                self.add_token(start, end, style);
                i += usize::from(key);
                item |= depth == 1;
            }
        }
        None
    }

    fn parse_value(&mut self, line: c_uint, mut pos: usize, path: &[u8], owner: c_int, depth: c_int) -> bool {
        let end = self.line_end(pos);
        let c = self.text[pos];
        if c == b'|' || c == b'>' {
            let start = pos;
            pos += 1;
            while pos < end && (self.text[pos] == b'-' || self.text[pos] == b'+' || self.text[pos].is_ascii_digit()) {
                pos += 1;
            }
            self.add_token(start, pos, PreviewStyle::Keyword);
            self.block_folded = c == b'>';
            self.value_style = PreviewStyle::String;
            self.block_indent = owner;
            self.block_path = path.to_vec();
            return self.end_of_line(pos);
        }
        if matches!(c, b'"' | b'\'' | b'[' | b'{') {
            let flow = c == b'[' || c == b'{';
            let mut items = 0u32;
            let close = if flow { self.scan_flow(pos, &mut items) } else { self.scan_quoted(pos) };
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
                self.add_token(pos, close, PreviewStyle::String);
            }
            self.add_value_text(pos, close, if flow { PreviewStyle::Plain } else { PreviewStyle::String }, b"");
            let last = self.outline.line_at(close.saturating_sub(1));
            for l in (line + 1)..=last {
                let start = self.outline.line_start(l);
                self.outline.set_path(start, path);
            }
            if flow && last > line {
                self.outline.add_block(
                    line,
                    last,
                    Some(path),
                    depth,
                    if c == b'{' { OutlineRows::Keys } else { OutlineRows::Items },
                    items,
                    true,
                );
            }
            if last > line {
                self.resume = self.outline.line_start(last + 1);
                self.extend(last);
            }
            return self.at_cut || self.end_of_line(close);
        }
        if c == b'*' {
            let start = pos;
            while pos < end && !is_blank(self.text[pos]) {
                pos += 1;
            }
            self.add_token(start, pos, PreviewStyle::Keyword);
            self.add_value_text(start, pos, PreviewStyle::Keyword, b"");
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
        self.add_token(stop, end, PreviewStyle::Comment);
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

    fn start_scalar_document(&mut self, prefix: &[u8]) {
        let Some(root) = self.tree.as_ref().map(DataTree::root) else { return };
        let key = self.many_docs.then(|| format!("{}", self.doc).into_bytes());
        self.start_value(Some(root), key.as_deref(), prefix);
    }

    fn parse_entry(&mut self, line: c_uint, pos: usize, indent: c_int) -> bool {
        let end = self.line_end(pos);
        let item = self.is_item(pos, end);
        if self.pending {
            let below =
                indent > self.pending_indent || (indent == self.pending_indent && item && self.pending_same_seq);
            let rest = if below { self.skip_properties(pos) } else { pos };
            if rest > pos && (rest >= end || self.text[rest] == b'#') {
                self.add_token(rest, end, PreviewStyle::Comment);
                return true;
            }
            if below && indent > self.pending_indent && !item && self.scan_key(rest).is_none() {
                let path = self.pending_path.clone();
                let key = self.pending_key.clone();
                let owner = self.pending_indent;
                let depth = self.pending_depth;
                self.outline.set_path(pos, &path);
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
                    self.outline.add_heading(self.heading_start, self.heading_end, self.heading_level);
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
                self.outline.set_path(pos, &path);
            }
            let column = indent + (rest - pos) as c_int;
            if rest >= end || self.text[rest] == b'#' {
                self.add_token(rest, end, PreviewStyle::Comment);
                self.expect_block(indent, false, &path, depth + 1, line, &index);
                return true;
            } else if rest_item || rest_key.is_some() {
                let kind = if rest_item { NodeKind::Seq } else { NodeKind::Map };
                return self.push(kind, column, &path, depth + 1, line, Some(&index))
                    && self.parse_entry(line, rest, column);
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
        self.add_token(pos, key_end, PreviewStyle::Key);
        let (path, depth, row) = {
            let node = self.open.last_mut().unwrap();
            node.count += 1;
            (Self::key_path(&node.path, &self.text[pos..key_end]), node.depth, node.row)
        };
        self.outline.set_path(pos, &path);
        if depth == 0 {
            self.outline.add_heading(pos, key_end, 1);
        }
        let after_blanks = self.skip_blanks(after, end);
        let rest = self.skip_properties(after_blanks);
        let name = &self.text[pos..key_end];
        if rest >= end || self.text[rest] == b'#' {
            self.add_token(rest, end, PreviewStyle::Comment);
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

    fn has_many_documents(&self) -> bool {
        let mut markers = 0u32;
        let mut content_before = false;
        let n_lines = self.outline.n_lines();
        for l in 0..n_lines {
            let start = self.outline.line_start(l);
            let end = self.line_end(start);
            let marker = end - start >= 3
                && self.text[start..start + 3] == *b"---"
                && (end - start == 3 || is_blank(self.text[start + 3]));
            markers += u32::from(marker);
            let first = self.skip_blanks(start, end);
            if !marker && markers == 0 && first < end && self.text[first] != b'#' && self.text[first] != b'%' {
                content_before = true;
            }
        }
        markers + u32::from(content_before) > 1
    }

    fn parse_document(&mut self) -> bool {
        self.many_docs = self.has_many_documents();
        let n_lines = self.outline.n_lines();
        for line in 0..n_lines {
            if self.at_cut {
                break;
            }
            let mut start = self.outline.line_start(line);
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
                self.add_token(pos, end, PreviewStyle::String);
                let sep = if self.block_folded { b" ".as_slice() } else { b"\n".as_slice() };
                self.add_value_text(pos, end, PreviewStyle::String, sep);
                self.outline.set_path(start, &self.block_path);
                self.extend(line);
                continue;
            }
            self.block_indent = -1;
            if self.text[pos] == b'#' {
                self.add_token(pos, end, PreviewStyle::Comment);
                continue;
            }
            let marker = indent == 0
                && end - pos >= 3
                && (self.text[pos..pos + 3] == *b"---" || self.text[pos..pos + 3] == *b"...")
                && (end - pos == 3 || is_blank(self.text[pos + 3]));
            if marker {
                let starts = self.text[pos] == b'-';
                self.add_token(pos, pos + 3, PreviewStyle::Keyword);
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
                        self.add_token(rest, end, PreviewStyle::Comment);
                    }
                }
                continue;
            }
            if indent == 0 && self.text[pos] == b'%' && !self.doc_started {
                self.add_token(pos, end, PreviewStyle::Keyword);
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
                self.add_token(pos, text_end, PreviewStyle::String);
                self.add_value_text(pos, text_end, PreviewStyle::String, b" ");
                self.add_token(stop, end, PreviewStyle::Comment);
                if !self.scalar_doc && !self.plain_path.is_empty() {
                    self.outline.set_path(start, &self.plain_path);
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

fn parse_text(mut slice: &[u8], cut: bool, tree: Option<DataTree>) -> (Parser<'_>, bool) {
    if cut {
        let mut len = slice.len();
        while len > 0 && slice[len - 1] != b'\n' {
            len -= 1;
        }
        slice = &slice[..len];
    }
    let mut p = Parser::new(slice, cut, tree);
    let ok = p.parse_document();
    (p, ok)
}

fn note_long(doc: &mut DocWriter, fold: Option<&PreviewFold>, level: c_int) {
    if fold.is_none_or(|f| f.level == pd::FOLD_AUTO) && level != pd::FOLD_OPEN {
        doc.note(
            tr("Long document: the deeper levels are folded (Tab folds or opens a block, Shift+Tab changes the level)")
                .as_bytes(),
        );
    }
}

/// The coloured YAML of text (cut: it stops before the end of the file),
/// folded at the level of fold; what was found, or the error
/// ("line 3, column 7: bad indentation")
pub fn yaml_view_append(
    doc: &mut DocWriter,
    text: &[u8],
    cut: bool,
    fold: Option<&PreviewFold>,
) -> Result<YamlViewInfo, Vec<u8>> {
    let (mut p, ok) = parse_text(text, cut, None);
    if !ok {
        return Err(p.error.take().unwrap_or_default());
    }
    let result = YamlViewInfo {
        n_documents: p.n_documents.max(1),
        root: p.root,
        n_root: p.n_root,
        level: p.outline.level(fold),
        cut: p.at_cut,
    };
    note_long(doc, fold, result.level);
    p.outline.print(doc, fold, result.level);
    if cut {
        doc.append_styled(PreviewStyle::Comment, "…\n".as_bytes());
    }
    Ok(result)
}

fn append_summary(doc: &mut DocWriter, info: &YamlViewInfo, note: Option<&[u8]>, body: &OwnedDoc) {
    doc.set_layout(true, false);
    let n = if info.n_documents > 1 { info.n_documents } else { info.n_root };
    let count = count_text(n as u64);
    let line = if info.n_documents > 1 {
        glib::printf_s(&ntr("YAML · %s document\n", "YAML · %s documents\n", info.n_documents as u64), &count)
    } else if info.root == b'm' {
        glib::printf_s(&ntr("YAML · %s key\n", "YAML · %s keys\n", info.n_root as u64), &count)
    } else if info.root == b's' {
        glib::printf_s(&ntr("YAML · %s item\n", "YAML · %s items\n", info.n_root as u64), &count)
    } else {
        b"YAML\n".to_vec()
    };
    doc.append_styled(PreviewStyle::Dim, &line);
    if let Some(note) = note {
        doc.note(note);
    }
    doc.append(b"\n");
    doc.append_doc(body);
}

/// The summary line, the note, then the coloured YAML; or the error
pub fn yaml_view_build(
    doc: &mut DocWriter,
    text: &[u8],
    cut: bool,
    fold: Option<&PreviewFold>,
    note: Option<&[u8]>,
) -> Result<(), Vec<u8>> {
    let mut body = OwnedDoc::new();
    let info = yaml_view_append(&mut body.writer(), text, cut, fold)?;
    append_summary(doc, &info, note, &body);
    Ok(())
}

/// The summary line, the note, then the documents as a tree; or the error
pub fn yaml_view_build_tree(
    doc: &mut DocWriter,
    text: &[u8],
    cut: bool,
    fold: Option<&PreviewFold>,
    note: Option<&[u8]>,
) -> Result<(), Vec<u8>> {
    let (mut p, ok) = parse_text(text, cut, Some(DataTree::new()));
    if !ok {
        return Err(p.error.take().unwrap_or_default());
    }
    let mut tree = p.tree.take().unwrap_or_default();
    let mut info =
        YamlViewInfo { n_documents: p.n_documents.max(1), root: p.root, n_root: p.n_root, level: 0, cut: p.at_cut };
    drop(p);
    if cut {
        tree.set_cut(tree.root());
    }
    let mut body = OwnedDoc::new();
    info.level = tree.level(fold);
    note_long(&mut body.writer(), fold, info.level);
    tree.print(&mut body.writer(), fold, info.level);
    append_summary(doc, &info, note, &body);
    Ok(())
}
