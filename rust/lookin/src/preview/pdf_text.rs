//! The text of a PDF page and where each character is (preview/pdf_text.rs):
//! the search and the selection of the rendered pages (pdf_find.rs,
//! pdf_select.rs) work on it. Pure: no widget, no poppler.

#![forbid(unsafe_code)]

use crate::glib::{unichar_isalnum, unichar_tolower};

/// x1, y1, x2, y2 in PDF points from the top left of the page
pub type Rect = [f32; 4];

/// The text of a page
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageText {
    pub chars: Vec<char>,
    /// Where each character is (none: only the text was read)
    pub rects: Vec<Rect>,
    /// The characters as they are searched (fold())
    pub folded: Vec<u32>,
}

/// A character as it is searched: lower case, any white space as a space (a
/// line break of the page is one)
fn fold_char(c: char) -> u32 {
    if c.is_whitespace() {
        ' ' as u32
    } else {
        unichar_tolower(c as u32)
    }
}

/// A search text as the pages are searched
pub fn fold(term: &str) -> Vec<u32> {
    term.chars().map(fold_char).collect()
}

/// Where needle starts in hay, in order (matches do not overlap)
pub fn find_all(hay: &[u32], needle: &[u32]) -> Vec<usize> {
    let mut found = Vec::new();
    let Some(&first) = needle.first() else { return found };
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        if hay[i] == first && hay[i..i + needle.len()] == *needle {
            found.push(i);
            i += needle.len();
        } else {
            i += 1;
        }
    }
    found
}

/// Distance from v to low..high
fn away(v: f32, low: f32, high: f32) -> f32 {
    (low - v).max(v - high).max(0.0)
}

impl PageText {
    /// The text and the place of each character; those without one (or
    /// places without a character) are dropped
    pub fn new(text: &str, rects: Vec<Rect>) -> PageText {
        let mut chars: Vec<char> = text.chars().collect();
        let mut rects = rects;
        if !rects.is_empty() {
            let n = chars.len().min(rects.len());
            chars.truncate(n);
            rects.truncate(n);
        }
        let folded = chars.iter().map(|&c| fold_char(c)).collect();
        PageText { chars, rects, folded }
    }

    /// The character nearest to a point (its line first: right of a short
    /// line is that line), None on a page without text
    fn nearest(&self, x: f32, y: f32) -> Option<usize> {
        let mut best: Option<(f32, usize)> = None;
        for (i, r) in self.rects.iter().enumerate() {
            let (dx, dy) = (away(x, r[0], r[2]), 4.0 * away(y, r[1], r[3]));
            let d = dx * dx + dy * dy;
            if best.is_none_or(|(b, _)| d < b) {
                best = Some((d, i));
            }
        }
        best.map(|(_, i)| i)
    }

    /// The place between two characters nearest to a point (0: before the
    /// first one)
    pub fn caret(&self, x: f32, y: f32) -> usize {
        let Some(i) = self.nearest(x, y) else { return 0 };
        let r = self.rects[i];
        if self.chars[i] != '\n' && x > (r[0] + r[2]) / 2.0 {
            i + 1
        } else {
            i
        }
    }

    /// The word at a point (a lone character when it is not in a word)
    pub fn word(&self, x: f32, y: f32) -> (usize, usize) {
        let Some(i) = self.nearest(x, y) else { return (0, 0) };
        let in_word = |c: char| c == '_' || unichar_isalnum(c as u32);
        if !in_word(self.chars[i]) {
            return (i, i + 1);
        }
        let start = self.chars[..i].iter().rposition(|&c| !in_word(c)).map_or(0, |p| p + 1);
        let end = self.chars[i..].iter().position(|&c| !in_word(c)).map_or(self.chars.len(), |p| i + p);
        (start, end)
    }

    /// The line at a point, without its line break
    pub fn line(&self, x: f32, y: f32) -> (usize, usize) {
        let Some(i) = self.nearest(x, y) else { return (0, 0) };
        let start = self.chars[..i].iter().rposition(|&c| c == '\n').map_or(0, |p| p + 1);
        let end = self.chars[i..].iter().position(|&c| c == '\n').map_or(self.chars.len(), |p| i + p);
        (start, end)
    }

    /// The text of start..end
    pub fn text(&self, start: usize, end: usize) -> String {
        let end = end.min(self.chars.len());
        self.chars[start.min(end)..end].iter().collect()
    }

    /// What to paint for start..end: a rectangle per stretch of a line
    pub fn areas(&self, start: usize, end: usize) -> Vec<Rect> {
        let end = end.min(self.rects.len());
        let mut out: Vec<Rect> = Vec::new();
        let mut joined = false; // the last area goes on
        for i in start.min(end)..end {
            if self.chars[i] == '\n' {
                joined = false;
                continue;
            }
            let r = self.rects[i];
            match out.last_mut().filter(|_| joined) {
                // The same line: their heights overlap by half
                Some(a) if r[3].min(a[3]) - r[1].max(a[1]) >= 0.5 * (r[3] - r[1]).min(a[3] - a[1]) => {
                    *a = [a[0].min(r[0]), a[1].min(r[1]), a[2].max(r[2]), a[3].max(r[3])];
                }
                _ => out.push(r),
            }
            joined = true;
        }
        out
    }
}
