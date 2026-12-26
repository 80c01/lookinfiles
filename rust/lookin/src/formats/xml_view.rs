//! XML pretty-printing for the preview (formats/xml_view.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::formats::data_tree::DataKind;
use crate::formats::data_tree::{DataTree, DataTreeNode};
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::PreviewStyle;
use crate::preview::preview_doc::{self as pd, count_text, fold_is_folded, DocWriter, OwnedDoc, PreviewFold};
use std::collections::HashMap;

const MAX_DEPTH: usize = 256;
const INLINE_WIDTH: usize = 100;
const MAX_LINES: u32 = 10000;

/// What xml_view_append() found
#[derive(Clone, Default)]
pub struct XmlViewInfo {
    pub n_elements: u32,
    /// The name of the root element (63 bytes at most)
    pub root: Vec<u8>,
    pub level: i32,
    pub cut: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum XmlType {
    Element,
    Text,
    Comment,
    Cdata,
    Pi,
    Doctype,
}

struct XmlNode {
    kind: XmlType,
    start: usize,
    len: usize,
    name_start: usize,
    name_len: usize,
    children: Vec<usize>,
    empty_tag: bool,
    cut: bool,
}

struct Parser<'a> {
    text: &'a [u8],
    pos: usize,
    /// The first error: "line 3, column 7: missing >"
    error: Option<ParseError>,
    cut: bool,
    at_cut: bool,
    n_elements: u32,
    nodes: Vec<XmlNode>,
}

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r')
}

fn is_name_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c == b':' || c >= 0x80
}

fn is_name_char(c: u8) -> bool {
    is_name_start(c) || c.is_ascii_digit() || c == b'-' || c == b'.'
}

impl<'a> Parser<'a> {
    fn new(text: &'a [u8], cut: bool) -> Self {
        Self { text, pos: 0, error: None, cut, at_cut: false, n_elements: 0, nodes: Vec::new() }
    }

    fn push_node(&mut self, kind: XmlType, start: usize, len: usize) -> usize {
        let idx = self.nodes.len();
        self.nodes.push(XmlNode {
            kind,
            start,
            len,
            name_start: 0,
            name_len: 0,
            children: Vec::new(),
            empty_tag: false,
            cut: false,
        });
        idx
    }

    fn fail(&mut self, what: &str) -> bool {
        if self.error.is_none() {
            let (mut line, mut col): (u32, u32) = (1, 1);
            for &b in &self.text[..self.pos.min(self.text.len())] {
                if b == b'\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
            }
            let args = [glib::Arg::U(line), glib::Arg::U(col), glib::Arg::S(what.as_bytes())];
            let message = glib::printf(&tr("line %1$u, column %2$u: %3$s"), &args);
            self.error = Some(message.into());
        }
        false
    }

    fn at_cut(&mut self) -> bool {
        if self.cut && self.pos >= self.text.len() {
            self.at_cut = true;
        }
        self.at_cut
    }

    fn starts_with(&self, prefix: &[u8]) -> bool {
        self.text[self.pos..].starts_with(prefix)
    }

    fn skip_spaces(&mut self) -> bool {
        let start = self.pos;
        while self.pos < self.text.len() && is_space(self.text[self.pos]) {
            self.pos += 1;
        }
        self.pos > start
    }

    fn scan_name(&mut self) -> usize {
        let start = self.pos;
        if self.pos < self.text.len() && is_name_start(self.text[self.pos]) {
            while self.pos < self.text.len() && is_name_char(self.text[self.pos]) {
                self.pos += 1;
            }
        }
        self.pos - start
    }

    /// Match g_strstr_len(text + pos, len - pos, end): stops at first NUL byte
    fn skip_past(&mut self, end: &[u8]) -> bool {
        let rest = glib::until_nul(&self.text[self.pos..]);
        if let Some(rel) = rest.windows(end.len()).position(|w| w == end) {
            self.pos += rel + end.len();
            true
        } else {
            self.pos = self.text.len();
            false
        }
    }

    fn skip_declaration(&mut self) -> bool {
        let mut subset = false;
        let mut quote = 0u8;
        self.pos += 2;
        while self.pos < self.text.len() {
            let c = self.text[self.pos];
            if quote != 0 {
                if c == quote {
                    quote = 0;
                }
            } else if c == b'"' || c == b'\'' {
                quote = c;
            } else if c == b'[' {
                subset = true;
            } else if c == b']' {
                subset = false;
            } else if c == b'>' && !subset {
                self.pos += 1;
                return true;
            }
            self.pos += 1;
        }
        false
    }

    fn parse_start_tag(&mut self) -> Option<usize> {
        let start = self.pos;
        self.pos += 1;
        let name_start = self.pos;
        let name_len = self.scan_name();
        if name_len == 0 {
            if !self.at_cut() {
                self.fail(&tr("expected a tag name"));
            }
            return None;
        }
        let mut empty_tag = false;
        loop {
            let spaced = self.skip_spaces();
            if self.at_cut() {
                return None;
            }
            if self.pos >= self.text.len() {
                self.fail(&tr("missing >"));
                return None;
            }
            let c = self.text[self.pos];
            if c == b'>' {
                self.pos += 1;
                break;
            }
            if c == b'/' {
                self.pos += 1;
                if self.at_cut() {
                    return None;
                }
                if self.pos < self.text.len() && self.text[self.pos] == b'>' {
                    self.pos += 1;
                    empty_tag = true;
                    break;
                }
                self.fail(&tr("expected />"));
                return None;
            }
            if !spaced || self.scan_name() == 0 {
                self.fail(&tr("expected an attribute name"));
                return None;
            }
            self.skip_spaces();
            if self.at_cut() {
                return None;
            }
            if self.pos >= self.text.len() || self.text[self.pos] != b'=' {
                self.fail(&tr("expected ="));
                return None;
            }
            self.pos += 1;
            self.skip_spaces();
            if self.at_cut() {
                return None;
            }
            let quote = self.text.get(self.pos).copied().unwrap_or(0);
            if quote != b'"' && quote != b'\'' {
                self.fail(&tr("expected a quoted value"));
                return None;
            }
            if let Some(rel) = self.text[self.pos + 1..].iter().position(|&b| b == quote) {
                self.pos = self.pos + 1 + rel + 1;
            } else {
                self.pos = self.text.len();
                if !self.at_cut() {
                    self.fail(&tr("unterminated value"));
                }
                return None;
            }
        }
        let idx = self.push_node(XmlType::Element, start, self.pos - start);
        self.nodes[idx].name_start = name_start;
        self.nodes[idx].name_len = name_len;
        self.nodes[idx].empty_tag = empty_tag;
        self.n_elements += 1;
        Some(idx)
    }

    fn parse_section(&mut self, kind: XmlType, end: &[u8], unterminated: &str) -> Option<usize> {
        let start = self.pos;
        if !self.skip_past(end) {
            if !self.at_cut() {
                self.pos = start;
                self.fail(unterminated);
            }
            return None;
        }
        Some(self.push_node(kind, start, self.pos - start))
    }

    fn parse_end_tag(&mut self, open: &mut Vec<usize>) -> bool {
        let start = self.pos;
        self.pos += 2;
        let name_start = self.pos;
        let name_len = self.scan_name();
        self.skip_spaces();
        if self.at_cut() {
            return false;
        }
        if name_len == 0 || self.pos >= self.text.len() || self.text[self.pos] != b'>' {
            return self.fail(&tr("expected >"));
        }
        self.pos += 1;
        let current = open.last().copied();
        let matches = current.is_some_and(|idx| {
            let n = &self.nodes[idx];
            n.name_len == name_len
                && self.text[n.name_start..n.name_start + n.name_len] == self.text[name_start..name_start + name_len]
        });
        if !matches {
            self.pos = start;
            let raw_name = match current {
                Some(idx) => {
                    let n = &self.nodes[idx];
                    &self.text[n.name_start..n.name_start + n.name_len]
                }
                None => &self.text[name_start..name_start + name_len],
            };
            let fmt = if current.is_some() { tr("expected </%s>") } else { tr("unexpected </%s>") };
            let what = glib::lossy(&glib::printf_s(&fmt, raw_name));
            return self.fail(&what);
        }
        open.pop();
        true
    }

    fn parse_document(&mut self) -> Option<Vec<usize>> {
        let mut top = Vec::new();
        let mut open: Vec<usize> = Vec::new();
        let mut ok = true;
        if self.text.starts_with(b"\xEF\xBB\xBF") {
            self.pos = 3;
        }
        while ok && self.pos < self.text.len() {
            let parent = open.last().copied();
            let mut node = None;
            if self.text[self.pos] != b'<' {
                let end =
                    self.text[self.pos..].iter().position(|&b| b == b'<').map_or(self.text.len(), |r| self.pos + r);
                let mut start = self.pos;
                while start < end && is_space(self.text[start]) {
                    start += 1;
                }
                let mut stop = end;
                while stop > start && is_space(self.text[stop - 1]) {
                    stop -= 1;
                }
                self.pos = end;
                if stop > start && parent.is_none() {
                    self.pos = start;
                    ok = self.fail(&tr("text outside the root element"));
                } else if stop > start {
                    node = Some(self.push_node(XmlType::Text, start, stop - start));
                }
            } else if self.starts_with(b"<!--") {
                node = self.parse_section(XmlType::Comment, b"-->", &tr("unterminated comment"));
                ok = node.is_some() || self.at_cut;
            } else if self.starts_with(b"<![CDATA[") {
                node = self.parse_section(XmlType::Cdata, b"]]>", &tr("unterminated CDATA section"));
                ok = node.is_some() || self.at_cut;
            } else if self.starts_with(b"<?") {
                node = self.parse_section(XmlType::Pi, b"?>", &tr("unterminated processing instruction"));
                ok = node.is_some() || self.at_cut;
            } else if self.starts_with(b"<!") {
                let start = self.pos;
                if self.skip_declaration() {
                    node = Some(self.push_node(XmlType::Doctype, start, self.pos - start));
                } else if !self.at_cut() {
                    self.pos = start;
                    ok = self.fail(&tr("missing >"));
                }
            } else if self.starts_with(b"</") {
                ok = self.parse_end_tag(&mut open) || self.at_cut;
            } else {
                node = self.parse_start_tag();
                ok = node.is_some() || self.at_cut;
                if let Some(idx) = node {
                    if !self.nodes[idx].empty_tag {
                        if open.len() >= MAX_DEPTH {
                            ok = self.fail(&tr("nested too deeply"));
                        } else {
                            open.push(idx);
                        }
                    }
                }
            }
            if let Some(idx) = node {
                if self.nodes[idx].kind == XmlType::Cdata && parent.is_none() {
                    self.pos = self.nodes[idx].start;
                    ok = self.fail(&tr("text outside the root element"));
                } else if let Some(p_idx) = parent {
                    self.nodes[p_idx].children.push(idx);
                } else {
                    top.push(idx);
                }
            }
            if self.at_cut {
                break;
            }
        }
        if ok && !open.is_empty() {
            if self.cut {
                self.at_cut = true;
                for &idx in &open {
                    self.nodes[idx].cut = true;
                }
            } else {
                let current = &self.nodes[*open.last().unwrap()];
                let name = &self.text[current.name_start..current.name_start + current.name_len];
                let what = glib::lossy(&glib::printf_s(&tr("missing </%s>"), name));
                ok = self.fail(&what);
            }
        }
        if ok && self.n_elements == 0 {
            self.at_cut = false;
            ok = self.fail(&tr("no XML element"));
        }
        ok.then_some(top)
    }

    fn node_slice(&self, idx: usize) -> &[u8] {
        let n = &self.nodes[idx];
        &self.text[n.start..n.start + n.len]
    }

    fn node_name(&self, idx: usize) -> &[u8] {
        let n = &self.nodes[idx];
        &self.text[n.name_start..n.name_start + n.name_len]
    }

    fn count_lines(&self, idx: usize) -> u32 {
        let raw = self.nodes[idx].kind == XmlType::Cdata;
        let s = self.node_slice(idx);
        let mut n = 0u32;
        let mut p = 0;
        while p < s.len() {
            let nl = s[p..].iter().position(|&b| b == b'\n');
            let stop = nl.map_or(s.len(), |r| p + r);
            let blank = s[p..stop].iter().all(|&b| is_space(b));
            if raw || !blank {
                n += 1;
            }
            p = nl.map_or(s.len(), |r| p + r + 1);
        }
        n.max(1)
    }

    fn fits_inline(&self, idx: usize) -> bool {
        let n = &self.nodes[idx];
        if n.children.len() != 1 || n.cut {
            return false;
        }
        let child = &self.nodes[n.children[0]];
        (child.kind == XmlType::Text || child.kind == XmlType::Cdata)
            && !self.text[child.start..child.start + child.len].contains(&b'\n')
            && n.len + child.len + n.name_len + 3 <= INLINE_WIDTH
    }

    fn is_block(&self, idx: usize) -> bool {
        let n = &self.nodes[idx];
        n.kind == XmlType::Element && !n.empty_tag && !n.children.is_empty() && !self.fits_inline(idx)
    }

    fn count_elements(&self, idx: usize) -> u32 {
        self.nodes[idx].children.iter().filter(|&&c| self.nodes[c].kind == XmlType::Element).count() as u32
    }

    fn count_block_lines(&self, idx: usize, depth: usize, per_depth: &mut Vec<u64>) {
        if !self.is_block(idx) {
            return;
        }
        if per_depth.len() <= depth {
            per_depth.resize(depth + 1, 0);
        }
        let mut lines = 1u64;
        for &c in &self.nodes[idx].children {
            lines += if self.nodes[c].kind == XmlType::Element { 1 } else { self.count_lines(c) as u64 };
            self.count_block_lines(c, depth + 1, per_depth);
        }
        per_depth[depth] += lines;
    }

    fn resolve_level(&self, top: &[usize], fold: Option<&PreviewFold>) -> i32 {
        if let Some(f) = fold {
            if f.level != pd::FOLD_AUTO {
                return f.level;
            }
        }
        let mut per_depth = Vec::new();
        let mut base = 0u64;
        for &idx in top {
            base += if self.nodes[idx].kind == XmlType::Element { 1 } else { self.count_lines(idx) as u64 };
            self.count_block_lines(idx, 0, &mut per_depth);
        }
        let total: u64 = base + per_depth.iter().sum::<u64>();
        let mut level = pd::FOLD_OPEN;
        if total >= MAX_LINES as u64 {
            level = 1;
            let mut lines = base;
            for d in 0..per_depth.len().saturating_sub(1) {
                lines += per_depth[d];
                if lines >= MAX_LINES as u64 {
                    break;
                }
                level = d as i32 + 1;
            }
        }
        level
    }

    fn path_steps(&self, children: &[usize]) -> Vec<Option<Vec<u8>>> {
        let mut totals: HashMap<&[u8], u32> = HashMap::new();
        for &idx in children {
            if self.nodes[idx].kind == XmlType::Element {
                *totals.entry(self.node_name(idx)).or_insert(0) += 1;
            }
        }
        let mut seen: HashMap<&[u8], u32> = HashMap::new();
        children
            .iter()
            .map(|&idx| {
                if self.nodes[idx].kind != XmlType::Element {
                    return None;
                }
                let name = self.node_name(idx);
                let index = {
                    let e = seen.entry(name).or_insert(0);
                    *e += 1;
                    *e
                };
                let mut step = Vec::with_capacity(name.len() + 16);
                step.push(b'/');
                step.extend_from_slice(name);
                if totals[name] > 1 {
                    step.extend_from_slice(format!("[{index}]").as_bytes());
                }
                Some(step)
            })
            .collect()
    }
}

struct Printer<'a, 'b, 'd, 'w> {
    p: &'a Parser<'b>,
    doc: &'d mut DocWriter<'w>,
    lines: u32,
    stopped: bool,
    fold: Option<&'a PreviewFold>,
    level: i32,
    path: Vec<u8>,
    line_start: i32,
}

impl Printer<'_, '_, '_, '_> {
    fn newline(&mut self, indent: usize) {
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

    fn append_flat(&mut self, text: &[u8], style: PreviewStyle) {
        let start = self.doc.offset();
        let mut flat = text.to_vec();
        for b in &mut flat {
            if matches!(*b, b'\n' | b'\r' | b'\t') {
                *b = b' ';
            }
        }
        if !flat.is_empty() {
            self.doc.append(&flat);
        }
        let end = self.doc.offset();
        self.doc.add_span(start, end, style);
    }

    fn print_start_tag(&mut self, idx: usize, outline: bool) {
        let s = self.p.node_slice(idx);
        let name = self.p.node_name(idx);
        self.doc.append(b"<");
        let outline_start = self.doc.offset();
        self.append_flat(name, PreviewStyle::Keyword);
        let mut i = 1 + name.len();
        loop {
            while i < s.len() && is_space(s[i]) {
                i += 1;
            }
            if i >= s.len() || s[i] == b'/' || s[i] == b'>' {
                break;
            }
            let attr_start = i;
            while i < s.len() && is_name_char(s[i]) {
                i += 1;
            }
            self.doc.append(b" ");
            self.append_flat(&s[attr_start..i], PreviewStyle::Key);
            while i < s.len() && s[i] != b'"' && s[i] != b'\'' {
                i += 1;
            }
            let val_start = i;
            if i < s.len() {
                if let Some(rel) = s[i + 1..].iter().position(|&b| b == s[i]) {
                    i = i + 1 + rel + 1;
                } else {
                    i = s.len();
                }
            }
            self.doc.append(b"=");
            self.append_flat(&s[val_start..i], PreviewStyle::String);
        }
        if outline {
            let end = self.doc.offset();
            self.doc.add_span(outline_start, end, PreviewStyle::Outline1);
        }
        self.doc.append(if self.p.nodes[idx].empty_tag { b"/>" } else { b">" });
    }

    fn print_end_tag(&mut self, idx: usize) {
        if self.p.nodes[idx].cut {
            self.doc.append_styled(PreviewStyle::Comment, "…".as_bytes());
            return;
        }
        self.doc.append(b"</");
        self.append_flat(self.p.node_name(idx), PreviewStyle::Keyword);
        self.doc.append(b">");
    }

    fn print_lines(&mut self, idx: usize, indent: usize) {
        let kind = self.p.nodes[idx].kind;
        let style = match kind {
            XmlType::Text => PreviewStyle::Plain,
            XmlType::Cdata => PreviewStyle::String,
            XmlType::Comment => PreviewStyle::Comment,
            _ => PreviewStyle::Dim,
        };
        let raw = kind == XmlType::Cdata;
        let mut first = true;
        let s = self.p.node_slice(idx);
        let mut p = 0;
        while p < s.len() && !self.stopped {
            let nl = s[p..].iter().position(|&b| b == b'\n');
            let stop = nl.map_or(s.len(), |r| p + r);
            let mut a = p;
            let mut b = stop;
            if !raw {
                while a < b && is_space(s[a]) {
                    a += 1;
                }
                while b > a && is_space(s[b - 1]) {
                    b -= 1;
                }
            } else if b > a && s[b - 1] == b'\r' {
                b -= 1;
            }
            if raw || b > a {
                if !first {
                    self.newline(if raw { 0 } else { indent });
                }
                if !self.path.is_empty() {
                    self.doc.add_path(self.line_start, &self.path);
                }
                let start = self.doc.offset();
                if b > a {
                    self.doc.append(&s[a..b]);
                }
                let end = self.doc.offset();
                self.doc.add_span(start, end, style);
                first = false;
            }
            p = nl.map_or(s.len(), |r| p + r + 1);
        }
    }

    fn print_folded(&mut self, idx: usize, outline: bool) {
        self.print_start_tag(idx, outline);
        self.doc.append_styled(PreviewStyle::Comment, "…".as_bytes());
        self.print_end_tag(idx);
        let n = self.p.count_elements(idx);
        if n > 0 {
            let fmt = ntr("  %u element", "  %u elements", n as u64);
            self.doc.append_styled(PreviewStyle::Comment, &glib::printf_u(&fmt, &[n]));
        }
    }

    fn print_children(&mut self, children: &[usize], depth: usize, first_on_line: bool) {
        let steps = self.p.path_steps(children);
        let path_len = self.path.len();
        for (i, &child) in children.iter().enumerate() {
            if self.stopped {
                break;
            }
            if i > 0 || !first_on_line {
                self.newline(depth);
            }
            if self.p.nodes[child].kind == XmlType::Element {
                if let Some(step) = steps[i].as_deref() {
                    self.path.extend_from_slice(step);
                }
                self.print_element(child, depth);
                self.path.truncate(path_len);
            } else {
                self.print_lines(child, depth);
            }
        }
    }

    fn print_element(&mut self, idx: usize, depth: usize) {
        if self.stopped {
            return;
        }
        let line_start = self.line_start;
        let outline = depth == 1;
        let path = glib::until_nul(&self.path).to_vec();
        self.doc.add_path(line_start, &path);
        let p = self.p;
        let node = &p.nodes[idx];
        if node.empty_tag {
            self.print_start_tag(idx, outline);
            return;
        }
        if node.children.is_empty() || self.p.fits_inline(idx) {
            self.print_start_tag(idx, outline);
            if !node.children.is_empty() {
                let text_idx = node.children[0];
                let style =
                    if p.nodes[text_idx].kind == XmlType::Cdata { PreviewStyle::String } else { PreviewStyle::Plain };
                self.append_flat(p.node_slice(text_idx), style);
            }
            self.print_end_tag(idx);
            return;
        }
        if fold_is_folded(self.fold, Some(&path), depth as i32, self.level) {
            self.print_folded(idx, outline);
            let end = self.doc.offset();
            self.doc.add_fold(line_start, end, Some(&path), true);
            return;
        }
        self.print_start_tag(idx, outline);
        self.print_children(&node.children, depth + 1, false);
        if !self.stopped {
            self.newline(depth);
            self.doc.add_path(self.line_start, &path);
            self.print_end_tag(idx);
            let end = self.doc.offset();
            self.doc.add_fold(line_start, end, Some(&path), false);
        }
    }
}

/// The root name kept: 63 bytes at most, up to a NUL
fn root_name(name: &[u8]) -> Vec<u8> {
    let name = glib::until_nul(name);
    name[..name.len().min(63)].to_vec()
}

fn note_long(doc: &mut DocWriter, fold: Option<&PreviewFold>, level: i32) {
    if fold.is_none_or(|f| f.level == pd::FOLD_AUTO) && level != pd::FOLD_OPEN {
        doc.note(
            tr("Long document: the deeper levels are folded (Tab folds or opens a block, Shift+Tab changes the level)")
                .as_bytes(),
        );
    }
}

/// The pretty-printed XML of text (cut: it stops before the end of the
/// file), folded at the level of fold; what was found, or the error
/// ("line 3, column 7: missing >")
pub fn xml_view_append(
    doc: &mut DocWriter,
    bytes: &[u8],
    cut: bool,
    fold: Option<&PreviewFold>,
) -> Result<XmlViewInfo, ParseError> {
    let mut p = Parser::new(bytes, cut);
    let Some(top) = p.parse_document() else { return Err(p.error.unwrap_or_default()) };

    let mut result = XmlViewInfo { n_elements: p.n_elements, root: Vec::new(), level: 0, cut: p.at_cut };
    for &idx in &top {
        if p.nodes[idx].kind == XmlType::Element {
            result.root = root_name(p.node_name(idx));
            break;
        }
    }
    result.level = p.resolve_level(&top, fold);

    note_long(doc, fold, result.level);
    let line_start = doc.offset();
    let mut pr =
        Printer { p: &p, doc, lines: 0, stopped: false, fold, level: result.level, path: Vec::new(), line_start };
    pr.print_children(&top, 0, true);
    let stopped = pr.stopped;
    doc.append(b"\n");
    if stopped {
        doc.note(&glib::printf_u(&tr("… (stopped after %u lines)"), &[MAX_LINES]));
    }
    Ok(result)
}

fn append_summary(doc: &mut DocWriter, info: &XmlViewInfo, note: Option<&[u8]>, body: &OwnedDoc) {
    doc.set_layout(true, false);
    let count = count_text(info.n_elements as u64);
    let fmt = ntr("XML · <%1$s> · %2$s element\n", "XML · <%1$s> · %2$s elements\n", info.n_elements as u64);
    doc.append_styled(PreviewStyle::Dim, &glib::printf_strs(&fmt, &[&info.root, &count]));
    if let Some(note) = note {
        doc.note(note);
    }
    doc.append(b"\n");
    doc.append_doc(body);
}

/// The summary line, the note, then the pretty-printed XML; or the error
pub fn xml_view_build(
    doc: &mut DocWriter,
    text: &[u8],
    cut: bool,
    fold: Option<&PreviewFold>,
    note: Option<&[u8]>,
) -> Result<(), ParseError> {
    let mut body = OwnedDoc::new();
    let info = xml_view_append(&mut body.writer(), text, cut, fold)?;
    append_summary(doc, &info, note, &body);
    Ok(())
}

// --- Tree ---

impl DataTree {
    fn add_attributes(&mut self, p: &Parser, row: DataTreeNode, idx: usize, path: &mut Vec<u8>) -> u32 {
        let s = p.node_slice(idx);
        let mut i = 1 + p.nodes[idx].name_len;
        let path_len = path.len();
        let mut n = 0u32;
        loop {
            while i < s.len() && is_space(s[i]) {
                i += 1;
            }
            if i >= s.len() || s[i] == b'>' || s[i] == b'/' {
                return n;
            }
            let name_start = i;
            while i < s.len() && is_name_char(s[i]) {
                i += 1;
            }
            let mut key = Vec::with_capacity(1 + (i - name_start));
            key.push(b'@');
            key.extend_from_slice(&s[name_start..i]);
            while i < s.len() && s[i] != b'"' && s[i] != b'\'' {
                i += 1;
            }
            if i >= s.len() {
                return n;
            }
            let val_start = i;
            if let Some(rel) = s[i + 1..].iter().position(|&b| b == s[i]) {
                i = i + 1 + rel + 1;
            } else {
                i = s.len();
            }
            path.push(b'/');
            path.extend_from_slice(&key);
            let attr_row = self.add(row, DataKind::Value, Some(&key), Some(path));
            self.set_value(attr_row, &s[val_start..i], PreviewStyle::String);
            path.truncate(path_len);
            n += 1;
        }
    }

    fn set_text_value(&mut self, p: &Parser, row: DataTreeNode, idx: usize) {
        let mut slice = p.node_slice(idx);
        let is_cdata = p.nodes[idx].kind == XmlType::Cdata;
        if is_cdata && slice.len() >= 12 {
            slice = &slice[9..slice.len() - 3];
        }
        self.set_value(row, slice, if is_cdata { PreviewStyle::String } else { PreviewStyle::Plain });
    }
}

impl Parser<'_> {
    fn has_attributes(&self, idx: usize) -> bool {
        let s = self.node_slice(idx);
        let mut i = 1 + self.nodes[idx].name_len;
        while i < s.len() && is_space(s[i]) {
            i += 1;
        }
        s.get(i).is_some_and(|&c| c != b'>' && c != b'/')
    }
}

impl DataTree {
    fn add_element(&mut self, p: &Parser, parent: DataTreeNode, idx: usize, step: &[u8], path: &mut Vec<u8>) {
        let key = &step[1..];
        let attributes = p.has_attributes(idx);
        let children = &p.nodes[idx].children;
        let only = (children.len() == 1).then(|| children[0]);
        let text = only.is_some_and(|c| matches!(p.nodes[c].kind, XmlType::Text | XmlType::Cdata));
        if !attributes && !p.nodes[idx].cut && (children.is_empty() || text) {
            let row = self.add(parent, DataKind::Value, Some(key), Some(path));
            if let Some(only_idx) = only.filter(|_| text) {
                self.set_text_value(p, row, only_idx);
            }
            return;
        }
        let row = self.add(parent, DataKind::Object, Some(key), Some(path));
        if p.nodes[idx].cut {
            self.set_cut(row);
        }
        let n_attributes = self.add_attributes(p, row, idx, path);
        self.add_nodes(p, row, children, path);
        let n = p.count_elements(idx);
        let summary = if n > 0 {
            glib::printf_u(&ntr("%u element", "%u elements", n as u64), &[n])
        } else if n_attributes > 0 {
            glib::printf_u(&ntr("%u attribute", "%u attributes", n_attributes as u64), &[n_attributes])
        } else {
            Vec::new()
        };
        self.set_summary(row, Some(&summary));
    }

    fn add_nodes(&mut self, p: &Parser, parent: DataTreeNode, nodes: &[usize], path: &mut Vec<u8>) {
        let steps = p.path_steps(nodes);
        let path_len = path.len();
        for (i, &child) in nodes.iter().enumerate() {
            match p.nodes[child].kind {
                XmlType::Element => {
                    let step = steps[i].as_deref().unwrap_or_default();
                    path.extend_from_slice(step);
                    self.add_element(p, parent, child, step, path);
                    path.truncate(path_len);
                }
                XmlType::Text | XmlType::Cdata => {
                    let key: &[u8] = if p.nodes[child].kind == XmlType::Text { b"#text" } else { b"#cdata" };
                    let row = self.add(parent, DataKind::Value, Some(key), Some(path));
                    self.set_text_value(p, row, child);
                }
                XmlType::Comment => {
                    let row = self.add(parent, DataKind::Value, Some(b"#comment"), Some(path));
                    self.set_value(row, p.node_slice(child), PreviewStyle::Comment);
                }
                _ => {}
            }
        }
    }
}

/// The summary line, the note, then the elements as a tree; or the error
pub fn xml_view_build_tree(
    doc: &mut DocWriter,
    bytes: &[u8],
    cut: bool,
    fold: Option<&PreviewFold>,
    note: Option<&[u8]>,
) -> Result<(), ParseError> {
    let mut p = Parser::new(bytes, cut);
    let Some(top) = p.parse_document() else { return Err(p.error.unwrap_or_default()) };

    let mut info = XmlViewInfo { n_elements: p.n_elements, root: Vec::new(), level: 0, cut: p.at_cut };
    let mut tree = DataTree::new();
    let root = tree.root();
    for &idx in &top {
        if p.nodes[idx].kind != XmlType::Element {
            continue;
        }
        let name = p.node_name(idx);
        info.root = root_name(name);
        let mut path = Vec::with_capacity(1 + name.len());
        path.push(b'/');
        path.extend_from_slice(name);
        tree.add_attributes(&p, root, idx, &mut path);
        tree.add_nodes(&p, root, &p.nodes[idx].children, &mut path);
        if p.nodes[idx].cut {
            tree.set_cut(root);
        }
        break;
    }

    let mut body = OwnedDoc::new();
    let level = tree.level(fold);
    note_long(&mut body.writer(), fold, level);
    tree.print(&mut body.writer(), fold, level);
    append_summary(doc, &info, note, &body);
    Ok(())
}
