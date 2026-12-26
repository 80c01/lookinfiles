//! A text shown as written, with what a parser found in it
//! (formats/text_outline.rs)

#![forbid(unsafe_code)]

use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::PreviewStyle;
use crate::preview::preview_doc::{fold_is_folded, DocWriter, PreviewFold, FOLD_AUTO, FOLD_OPEN};

/// The lines printed at most
pub const MAX_LINES: usize = 10000;

/// What the outline lists
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OutlineRows {
    Keys,
    Items,
}

/// A block that folds: lines first..=last
#[derive(Debug)]
pub struct TextOutlineBlock {
    pub first: u32,
    pub last: u32,
    /// Its fold id (up to a NUL)
    pub id: Option<Vec<u8>>,
    pub depth: i32,
    pub kind: OutlineRows,
    pub count: u32,
    pub ellipsis: bool,
}

#[derive(Clone, Copy)]
struct Token {
    start: usize,
    end: usize,
    style: PreviewStyle,
}

/// A text (copied), and the styles, headings, paths and blocks of its lines
pub struct TextOutline {
    text: Vec<u8>,
    line_starts: Vec<usize>,
    tokens: Vec<Token>,
    headings: Vec<Token>,
    blocks: Vec<TextOutlineBlock>,
    line_paths: Vec<Option<Vec<u8>>>,
}

impl TextOutline {
    pub fn new(text: &[u8]) -> Self {
        let mut starts = Vec::new();
        for i in 0..=text.len() {
            if i == 0 || text[i - 1] == b'\n' {
                if i == text.len() && i > 0 {
                    break; // no line after the final break
                }
                starts.push(i);
            }
        }
        TextOutline {
            text: text.to_vec(),
            line_paths: starts.iter().map(|_| None).collect(),
            line_starts: starts,
            tokens: Vec::new(),
            headings: Vec::new(),
            blocks: Vec::new(),
        }
    }

    fn line_index(&self, pos: usize) -> usize {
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

    pub fn n_lines(&self) -> u32 {
        self.line_starts.len() as u32
    }

    /// The line of a byte offset
    pub fn line_at(&self, pos: usize) -> u32 {
        self.line_index(pos) as u32
    }

    /// The byte offset of a line (the text's length past the last one)
    pub fn line_start(&self, line: u32) -> usize {
        self.line_starts.get(line as usize).copied().unwrap_or(self.text.len())
    }

    /// A style on the bytes start..end
    pub fn add_token(&mut self, start: usize, end: usize, style: PreviewStyle) {
        if end > start {
            self.tokens.push(Token { start, end, style });
        }
    }

    /// The path of the line of pos (up to a NUL), when it has none yet
    pub fn set_path(&mut self, pos: usize, path: &[u8]) {
        let line = self.line_index(pos);
        if let Some(slot @ None) = self.line_paths.get_mut(line) {
            *slot = Some(glib::until_nul(path).to_vec());
        }
    }

    /// A heading (level 1 to 6) on the bytes start..end
    pub fn add_heading(&mut self, start: usize, end: usize, level: i32) {
        if end > start {
            self.headings.push(Token { start, end, style: PreviewStyle::outline(level) });
        }
    }

    /// A block of lines that folds; its index
    #[allow(clippy::too_many_arguments)]
    pub fn add_block(
        &mut self,
        first: u32,
        last: u32,
        id: Option<&[u8]>,
        depth: i32,
        kind: OutlineRows,
        count: u32,
        ellipsis: bool,
    ) -> u32 {
        let id = id.map(|i| glib::until_nul(i).to_vec());
        self.blocks.push(TextOutlineBlock { first, last, id, depth, kind, count, ellipsis });
        (self.blocks.len() - 1) as u32
    }

    /// A block of OdpTextContext::add_block()
    pub fn block(&mut self, index: u32) -> &mut TextOutlineBlock {
        &mut self.blocks[index as usize]
    }

    /// The fold level to print with: the one asked, else the deepest that
    /// keeps the text under MAX_LINES lines
    pub fn level(&self, fold: Option<&PreviewFold>) -> i32 {
        if let Some(f) = fold.filter(|f| f.level != FOLD_AUTO) {
            return f.level;
        }
        let n_lines = self.line_starts.len() as u64;
        if n_lines < MAX_LINES as u64 {
            return FOLD_OPEN;
        }
        let max_depth = self.blocks.iter().map(|b| b.depth).fold(0, i32::max);
        for level in (2..=max_depth).rev() {
            // the blocks at this depth fold, and those inside them
            let hidden: u64 =
                self.blocks.iter().filter(|b| b.depth == level).map(|b| b.last.wrapping_sub(b.first) as u64).sum();
            if n_lines.wrapping_sub(hidden) < MAX_LINES as u64 {
                return level;
            }
        }
        1
    }
}

/// Spans of the ranges (from *next on) that reach [start, end)
fn apply_ranges(
    doc: &mut DocWriter,
    text: &[u8],
    ranges: &[Token],
    next: &mut usize,
    start: usize,
    end: usize,
    base: i32,
) {
    while *next < ranges.len() && ranges[*next].end <= start {
        *next += 1;
    }
    for token in &ranges[*next..] {
        if token.start >= end {
            break;
        }
        let (a, b) = (token.start.max(start), token.end.min(end));
        if b > a {
            let from = base + glib::utf8_strlen(&text[start..a]) as i32;
            let to = from + glib::utf8_strlen(&text[a..b]) as i32;
            doc.add_span(from, to, token.style);
        }
    }
}

fn print_folded(doc: &mut DocWriter, block: &TextOutlineBlock) {
    let n = block.count as u64;
    let format = if block.kind == OutlineRows::Keys {
        ntr("  %u key", "  %u keys", n)
    } else {
        ntr("  %u item", "  %u items", n)
    };
    let count = glib::printf_u(&format, &[block.count]);
    let start = doc.offset();
    doc.append(if block.ellipsis { "…".as_bytes() } else { b"" });
    doc.append(&count);
    let end = doc.offset();
    doc.add_span(start, end, PreviewStyle::Comment);
}

impl TextOutline {
    /// Writes the text, its blocks folded at level (or as toggled); true
    /// when it stopped at MAX_LINES lines
    pub fn print(&mut self, doc: &mut DocWriter, fold: Option<&PreviewFold>, level: i32) -> bool {
        self.print_entries(doc, fold, level)
    }

    fn print_entries(&mut self, doc: &mut DocWriter, fold: Option<&PreviewFold>, level: i32) -> bool {
        self.blocks.sort_by(|x, y| x.first.cmp(&y.first).then(x.depth.cmp(&y.depth)));
        self.headings.sort_by_key(|x| x.start);
        let text = &self.text[..];
        let mut pending: Vec<(usize, i32)> = Vec::new(); // open blocks shown: index, start
        let (mut next_token, mut next_heading, mut b, mut shown) = (0usize, 0usize, 0usize, 0usize);
        let mut stopped = false;
        let n_lines = self.line_starts.len();
        let mut i = 0;
        while i < n_lines {
            if shown >= MAX_LINES {
                stopped = true;
                break;
            }
            shown += 1;
            let line_start = doc.offset();
            if let Some(path) = &self.line_paths[i] {
                doc.add_path(line_start, path);
            }
            let mut folded: Option<usize> = None;
            while b < self.blocks.len() && self.blocks[b].first as usize == i {
                let block = &self.blocks[b];
                if folded.is_none() && block.last > block.first {
                    if fold_is_folded(fold, block.id.as_deref(), block.depth, level) {
                        folded = Some(b);
                    } else {
                        pending.push((b, line_start));
                    }
                }
                b += 1;
            }
            let start = self.line_starts[i];
            let mut end = if i + 1 < n_lines { self.line_starts[i + 1] } else { text.len() };
            while end > start && (text[end - 1] == b'\n' || text[end - 1] == b'\r') {
                end -= 1;
            }
            doc.append(&text[start..end]);
            apply_ranges(doc, text, &self.tokens, &mut next_token, start, end, line_start);
            apply_ranges(doc, text, &self.headings, &mut next_heading, start, end, line_start);
            match folded {
                Some(f) => {
                    let block = &self.blocks[f];
                    print_folded(doc, block);
                    let end = doc.offset();
                    doc.add_fold(line_start, end, block.id.as_deref(), true);
                    i = block.last as usize + 1;
                    while b < self.blocks.len() && (self.blocks[b].first as usize) < i {
                        b += 1;
                    }
                }
                None => i += 1,
            }
            let mut k = pending.len();
            while k > 0 {
                k -= 1;
                let (index, open_start) = pending[k];
                if (self.blocks[index].last as usize) < i {
                    let end = doc.offset();
                    doc.add_fold(open_start, end, self.blocks[index].id.as_deref(), false);
                    pending.remove(k);
                }
            }
            doc.append(b"\n");
        }
        if stopped {
            doc.note(&glib::printf_u(&tr("… (stopped after %u lines)"), &[MAX_LINES as u32]));
        }
        stopped
    }
}
