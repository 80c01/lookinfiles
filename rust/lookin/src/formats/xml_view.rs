//! XML pretty-printing for the preview (src/formats/xml_view.h)

use crate::preview::preview_doc::{self as pd, PreviewDoc, PreviewFold};
use crate::formats::data_tree::{self as dt, DataTreeNode};
use crate::gettext::{ntr, tr};
use crate::glib::{self, cstring, Gboolean};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};

const MAX_DEPTH: usize = 256;
const INLINE_WIDTH: usize = 100;
const MAX_LINES: u32 = 10000;
const STYLE_PLAIN: c_int = pd::STYLE_PLAIN;
const STYLE_DIM: c_int = pd::STYLE_DIM;
const STYLE_KEY: c_int = pd::STYLE_KEY;
const STYLE_STRING: c_int = 12;
const STYLE_KEYWORD: c_int = 14;
const STYLE_COMMENT: c_int = pd::STYLE_COMMENT;
const STYLE_OUTLINE1: c_int = pd::STYLE_OUTLINE1;
const TREE_OBJECT: c_int = 0;
const TREE_VALUE: c_int = 2;
const IO_ERROR_INVALID_DATA: c_int = 35;

/// XmlViewInfo
#[repr(C)]
#[derive(Clone, Copy)]
pub struct XmlViewInfo {
    pub n_elements: c_uint,
    pub root: [c_char; 64],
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
    error: *mut *mut c_void,
    cut: bool,
    at_cut: bool,
    n_elements: c_uint,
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
    fn new(text: &'a [u8], cut: bool, error: *mut *mut c_void) -> Self {
        Self {
            text,
            pos: 0,
            error,
            cut,
            at_cut: false,
            n_elements: 0,
            nodes: Vec::new(),
        }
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
                let message = glib::take(glib::g_strdup_printf(tr("line %1$u, column %2$u: %3$s").as_ptr(), line, col, what.as_ptr()))
                    .unwrap_or_default();
                let message = cstring(&message);
                g_set_error_literal(self.error, g_io_error_quark(), IO_ERROR_INVALID_DATA, message.as_ptr());
            }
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

    fn parse_section(&mut self, kind: XmlType, end: &[u8], unterminated: &CStr) -> Option<usize> {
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
            n.name_len == name_len && self.text[n.name_start..n.name_start + n.name_len] == self.text[name_start..name_start + name_len]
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
            let what = cstring(&glib::printf_s(&fmt, raw_name));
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
                let end = self.text[self.pos..]
                    .iter()
                    .position(|&b| b == b'<')
                    .map_or(self.text.len(), |r| self.pos + r);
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
                let what = cstring(&glib::printf_s(&tr("missing </%s>"), name));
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

    fn count_lines(&self, idx: usize) -> c_uint {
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

    fn count_elements(&self, idx: usize) -> c_uint {
        self.nodes[idx]
            .children
            .iter()
            .filter(|&&c| self.nodes[c].kind == XmlType::Element)
            .count() as c_uint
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
            lines += if self.nodes[c].kind == XmlType::Element {
                1
            } else {
                self.count_lines(c) as u64
            };
            self.count_block_lines(c, depth + 1, per_depth);
        }
        per_depth[depth] += lines;
    }

    unsafe fn resolve_level(&self, top: &[usize], fold: *const PreviewFold) -> c_int {
        if let Some(f) = fold.as_ref() {
            if f.level != pd::FOLD_AUTO {
                return f.level;
            }
        }
        let mut per_depth = Vec::new();
        let mut base = 0u64;
        for &idx in top {
            base += if self.nodes[idx].kind == XmlType::Element {
                1
            } else {
                self.count_lines(idx) as u64
            };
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
                level = d as c_int + 1;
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

struct Printer<'a, 'b> {
    p: &'a Parser<'b>,
    doc: *mut PreviewDoc,
    lines: u32,
    stopped: bool,
    fold: *const PreviewFold,
    level: c_int,
    path: Vec<u8>,
    line_start: c_int,
}

impl Printer<'_, '_> {
    unsafe fn newline(&mut self, indent: usize) {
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

    unsafe fn append_flat(&self, text: &[u8], style: c_int) {
        let start = pd::preview_doc_offset(self.doc);
        let mut flat = text.to_vec();
        for b in &mut flat {
            if matches!(*b, b'\n' | b'\r' | b'\t') {
                *b = b' ';
            }
        }
        if !flat.is_empty() {
            pd::append(self.doc, &flat);
        }
        pd::preview_doc_add_span(self.doc, start, pd::preview_doc_offset(self.doc), style);
    }

    unsafe fn print_start_tag(&self, idx: usize, outline: bool) {
        let s = self.p.node_slice(idx);
        let name = self.p.node_name(idx);
        pd::append(self.doc, b"<");
        let outline_start = pd::preview_doc_offset(self.doc);
        self.append_flat(name, STYLE_KEYWORD);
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
            pd::append(self.doc, b" ");
            self.append_flat(&s[attr_start..i], STYLE_KEY);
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
            pd::append(self.doc, b"=");
            self.append_flat(&s[val_start..i], STYLE_STRING);
        }
        if outline {
            pd::preview_doc_add_span(self.doc, outline_start, pd::preview_doc_offset(self.doc), STYLE_OUTLINE1);
        }
        pd::append(self.doc, if self.p.nodes[idx].empty_tag { b"/>" } else { b">" });
    }

    unsafe fn print_end_tag(&self, idx: usize) {
        if self.p.nodes[idx].cut {
            pd::preview_doc_append(self.doc, STYLE_COMMENT, c"…".as_ptr());
            return;
        }
        pd::append(self.doc, b"</");
        self.append_flat(self.p.node_name(idx), STYLE_KEYWORD);
        pd::append(self.doc, b">");
    }

    unsafe fn print_lines(&mut self, idx: usize, indent: usize) {
        let kind = self.p.nodes[idx].kind;
        let style = match kind {
            XmlType::Text => STYLE_PLAIN,
            XmlType::Cdata => STYLE_STRING,
            XmlType::Comment => STYLE_COMMENT,
            _ => STYLE_DIM,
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
                    pd::preview_doc_add_path(self.doc, self.line_start, cstring(&self.path).as_ptr());
                }
                let start = pd::preview_doc_offset(self.doc);
                if b > a {
                    pd::append(self.doc, &s[a..b]);
                }
                pd::preview_doc_add_span(self.doc, start, pd::preview_doc_offset(self.doc), style);
                first = false;
            }
            p = nl.map_or(s.len(), |r| p + r + 1);
        }
    }

    unsafe fn print_folded(&self, idx: usize, outline: bool) {
        self.print_start_tag(idx, outline);
        pd::preview_doc_append(self.doc, STYLE_COMMENT, c"…".as_ptr());
        self.print_end_tag(idx);
        let n = self.p.count_elements(idx);
        if n > 0 {
            let fmt = ntr("  %u element", "  %u elements", n as u64);
            let count = cstring(&glib::printf_u(&fmt, &[n]));
            pd::preview_doc_append(self.doc, STYLE_COMMENT, count.as_ptr());
        }
    }

    unsafe fn print_children(&mut self, children: &[usize], depth: usize, first_on_line: bool) {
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

    unsafe fn print_element(&mut self, idx: usize, depth: usize) {
        if self.stopped {
            return;
        }
        let line_start = self.line_start;
        let outline = depth == 1;
        let path_c = cstring(&self.path);
        pd::preview_doc_add_path(self.doc, line_start, path_c.as_ptr());
        let node = &self.p.nodes[idx];
        if node.empty_tag {
            self.print_start_tag(idx, outline);
            return;
        }
        if node.children.is_empty() || self.p.fits_inline(idx) {
            self.print_start_tag(idx, outline);
            if !node.children.is_empty() {
                let text_idx = node.children[0];
                let style = if self.p.nodes[text_idx].kind == XmlType::Cdata {
                    STYLE_STRING
                } else {
                    STYLE_PLAIN
                };
                self.append_flat(self.p.node_slice(text_idx), style);
            }
            self.print_end_tag(idx);
            return;
        }
        if pd::preview_fold_is_folded(self.fold, path_c.as_ptr(), depth as c_int, self.level) != 0 {
            self.print_folded(idx, outline);
            pd::preview_doc_add_fold(self.doc, line_start, pd::preview_doc_offset(self.doc), path_c.as_ptr(), 1);
            return;
        }
        self.print_start_tag(idx, outline);
        self.print_children(&node.children, depth + 1, false);
        if !self.stopped {
            self.newline(depth);
            pd::preview_doc_add_path(self.doc, self.line_start, path_c.as_ptr());
            self.print_end_tag(idx);
            pd::preview_doc_add_fold(self.doc, line_start, pd::preview_doc_offset(self.doc), path_c.as_ptr(), 0);
        }
    }
}

fn copy_root_name(dst: &mut [c_char; 64], name: &[u8]) {
    let n = glib::until_nul(name).len().min(63);
    for (d, &s) in dst[..n].iter_mut().zip(&name[..n]) {
        *d = s as c_char;
    }
    dst[n] = 0;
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
/// `fold` is NULL or a `PreviewFold`; `info` NULL or an `XmlViewInfo`; `error`
/// NULL or a `GError*` location.
#[no_mangle]
pub unsafe extern "C" fn xml_view_append(
    doc: *mut PreviewDoc,
    text: *const c_char,
    len: usize,
    cut: Gboolean,
    fold: *const PreviewFold,
    info: *mut XmlViewInfo,
    error: *mut *mut c_void,
) -> Gboolean {
    let bytes = if text.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(text.cast(), len)
    };
    let mut p = Parser::new(bytes, cut != 0, error);
    let Some(top) = p.parse_document() else { return 0 };

    let mut result = XmlViewInfo {
        n_elements: p.n_elements,
        root: [0; 64],
        level: 0,
        cut: p.at_cut as Gboolean,
    };
    for &idx in &top {
        if p.nodes[idx].kind == XmlType::Element {
            copy_root_name(&mut result.root, p.node_name(idx));
            break;
        }
    }
    result.level = p.resolve_level(&top, fold);
    if !info.is_null() {
        *info = result;
    }

    note_long(doc, fold, result.level);
    let mut pr = Printer {
        p: &p,
        doc,
        lines: 0,
        stopped: false,
        fold,
        level: result.level,
        path: Vec::new(),
        line_start: pd::preview_doc_offset(doc),
    };
    pr.print_children(&top, 0, true);
    pd::append(doc, b"\n");
    if pr.stopped {
        let note = cstring(&glib::printf_u(&tr("… (stopped after %u lines)"), &[MAX_LINES]));
        pd::preview_doc_note(doc, note.as_ptr());
    }
    1
}

unsafe fn append_summary(doc: *mut PreviewDoc, info: &XmlViewInfo, note: *const c_char, body: *mut PreviewDoc) {
    pd::set_layout(doc, true, false);
    let count = glib::take(preview_doc_count(info.n_elements as u64)).unwrap_or_default();
    let count_c = cstring(&count);
    let fmt = ntr("XML · <%1$s> · %2$s element\n", "XML · <%1$s> · %2$s elements\n", info.n_elements as u64);
    let line = glib::take(glib::g_strdup_printf(fmt.as_ptr(), info.root.as_ptr(), count_c.as_ptr())).unwrap_or_default();
    pd::preview_doc_append(doc, STYLE_DIM, cstring(&line).as_ptr());
    if !note.is_null() {
        pd::preview_doc_note(doc, note);
    }
    pd::append(doc, b"\n");
    preview_doc_append_doc(doc, body);
}

/// # Safety
/// As `xml_view_append()`; `note` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn xml_view_build(
    doc: *mut PreviewDoc,
    text: *const c_char,
    len: usize,
    cut: Gboolean,
    fold: *const PreviewFold,
    note: *const c_char,
    error: *mut *mut c_void,
) -> Gboolean {
    let body = pd::preview_doc_new();
    let mut info = XmlViewInfo {
        n_elements: 0,
        root: [0; 64],
        level: 0,
        cut: 0,
    };
    let ok = xml_view_append(body, text, len, cut, fold, &mut info, error) != 0;
    if ok {
        append_summary(doc, &info, note, body);
    }
    pd::preview_doc_free(body);
    ok as Gboolean
}

// --- Tree ---

unsafe fn add_attributes(p: &Parser, row: *mut DataTreeNode, idx: usize, path: &mut Vec<u8>) -> c_uint {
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
        let key_c = cstring(&key);
        let path_c = cstring(path);
        let attr_row = dt::data_tree_add(row, TREE_VALUE, key_c.as_ptr(), path_c.as_ptr());
        let val = &s[val_start..i];
        let val_ptr = if val.is_empty() { c"".as_ptr() } else { val.as_ptr().cast() };
        dt::data_tree_set_value(attr_row, val_ptr, val.len() as isize, STYLE_STRING);
        path.truncate(path_len);
        n += 1;
    }
}

unsafe fn set_text_value(p: &Parser, row: *mut DataTreeNode, idx: usize) {
    let mut slice = p.node_slice(idx);
    let is_cdata = p.nodes[idx].kind == XmlType::Cdata;
    if is_cdata && slice.len() >= 12 {
        slice = &slice[9..slice.len() - 3];
    }
    let ptr = if slice.is_empty() { c"".as_ptr() } else { slice.as_ptr().cast() };
    dt::data_tree_set_value(row, ptr, slice.len() as isize, if is_cdata { STYLE_STRING } else { STYLE_PLAIN });
}

fn has_attributes(p: &Parser, idx: usize) -> bool {
    let s = p.node_slice(idx);
    let mut i = 1 + p.nodes[idx].name_len;
    while i < s.len() && is_space(s[i]) {
        i += 1;
    }
    s.get(i).is_some_and(|&c| c != b'>' && c != b'/')
}

unsafe fn add_element(p: &Parser, parent: *mut DataTreeNode, idx: usize, step: &[u8], path: &mut Vec<u8>) {
    let key = &step[1..];
    let key_c = cstring(key);
    let path_c = cstring(path);
    let attributes = has_attributes(p, idx);
    let children = &p.nodes[idx].children;
    let only = (children.len() == 1).then(|| children[0]);
    let text = only.is_some_and(|c| matches!(p.nodes[c].kind, XmlType::Text | XmlType::Cdata));
    if !attributes && !p.nodes[idx].cut && (children.is_empty() || text) {
        let row = dt::data_tree_add(parent, TREE_VALUE, key_c.as_ptr(), path_c.as_ptr());
        if let Some(only_idx) = only.filter(|_| text) {
            set_text_value(p, row, only_idx);
        }
        return;
    }
    let row = dt::data_tree_add(parent, TREE_OBJECT, key_c.as_ptr(), path_c.as_ptr());
    if p.nodes[idx].cut {
        dt::data_tree_set_cut(row);
    }
    let n_attributes = add_attributes(p, row, idx, path);
    add_nodes(p, row, children, path);
    let n = p.count_elements(idx);
    let summary = if n > 0 {
        glib::printf_u(&ntr("%u element", "%u elements", n as u64), &[n])
    } else if n_attributes > 0 {
        glib::printf_u(&ntr("%u attribute", "%u attributes", n_attributes as u64), &[n_attributes])
    } else {
        Vec::new()
    };
    dt::data_tree_set_summary(row, cstring(&summary).as_ptr());
}

unsafe fn add_nodes(p: &Parser, parent: *mut DataTreeNode, nodes: &[usize], path: &mut Vec<u8>) {
    let steps = p.path_steps(nodes);
    let path_len = path.len();
    for (i, &child) in nodes.iter().enumerate() {
        match p.nodes[child].kind {
            XmlType::Element => {
                let step = steps[i].as_deref().unwrap_or_default();
                path.extend_from_slice(step);
                add_element(p, parent, child, step, path);
                path.truncate(path_len);
            }
            XmlType::Text | XmlType::Cdata => {
                let key = if p.nodes[child].kind == XmlType::Text { c"#text" } else { c"#cdata" };
                let row = dt::data_tree_add(parent, TREE_VALUE, key.as_ptr(), cstring(path).as_ptr());
                set_text_value(p, row, child);
            }
            XmlType::Comment => {
                let row = dt::data_tree_add(parent, TREE_VALUE, c"#comment".as_ptr(), cstring(path).as_ptr());
                let slice = p.node_slice(child);
                let ptr = if slice.is_empty() { c"".as_ptr() } else { slice.as_ptr().cast() };
                dt::data_tree_set_value(row, ptr, slice.len() as isize, STYLE_COMMENT);
            }
            _ => {}
        }
    }
}

/// # Safety
/// As `xml_view_build()`.
#[no_mangle]
pub unsafe extern "C" fn xml_view_build_tree(
    doc: *mut PreviewDoc,
    text: *const c_char,
    len: usize,
    cut: Gboolean,
    fold: *const PreviewFold,
    note: *const c_char,
    error: *mut *mut c_void,
) -> Gboolean {
    let bytes = if text.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(text.cast(), len)
    };
    let mut p = Parser::new(bytes, cut != 0, error);
    let Some(top) = p.parse_document() else { return 0 };

    let mut info = XmlViewInfo {
        n_elements: p.n_elements,
        root: [0; 64],
        level: 0,
        cut: p.at_cut as Gboolean,
    };
    let tree = dt::data_tree_new();
    let root = dt::data_tree_root(tree);
    for &idx in &top {
        if p.nodes[idx].kind != XmlType::Element {
            continue;
        }
        let name = p.node_name(idx);
        copy_root_name(&mut info.root, name);
        let mut path = Vec::with_capacity(1 + name.len());
        path.push(b'/');
        path.extend_from_slice(name);
        add_attributes(&p, root, idx, &mut path);
        add_nodes(&p, root, &p.nodes[idx].children, &mut path);
        if p.nodes[idx].cut {
            dt::data_tree_set_cut(root);
        }
        break;
    }

    let body = pd::preview_doc_new();
    let level = dt::data_tree_level(tree, fold);
    note_long(body, fold, level);
    dt::data_tree_print(tree, body, fold, level);
    append_summary(doc, &info, note, body);
    pd::preview_doc_free(body);
    dt::data_tree_free(tree);
    1
}
