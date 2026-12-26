//! What C-s, C-M-s, M-% and C-M-% look for in a buffer: a text or a regular
//! expression.
#![forbid(unsafe_code)]

use crate::editor::editor_emacs_base::isearch_flags;
use crate::editor::emacs_regex::{compile, has_upper, matches, Match};
use gtk4::glib::Regex;
use gtk4::prelude::*;
use gtk4::TextBuffer;
use std::ffi::c_int;

pub enum Search {
    Text(String),
    Regexp(Regex),
}

impl Search {
    /// Err: what is wrong in the expression
    pub fn new(query: &str, regexp: bool) -> Result<Search, String> {
        Ok(if regexp { Search::Regexp(compile(query)?) } else { Search::Text(query.to_string()) })
    }

    /// The matches from an offset on that end at end at most (None: of the
    /// text), as many as max
    pub fn all(&self, b: &TextBuffer, from: c_int, end: Option<c_int>, max: usize) -> Vec<Match> {
        let mut out = Vec::new();
        if max == 0 || end.is_some_and(|e| from > e) {
            return out;
        }
        match self {
            Search::Text(q) => {
                let (mut it, limit) = (b.iter_at_offset(from), end.map(|e| b.iter_at_offset(e)));
                while out.len() < max {
                    let Some((s, mut e)) = it.forward_search(q, isearch_flags(q), limit.as_ref()) else { break };
                    out.push(Match {
                        start: s.offset(),
                        end: e.offset(),
                        groups: vec![Some(b.text(&s, &e, true).to_string())],
                    });
                    if s == e && !e.forward_char() {
                        break;
                    }
                    it = e;
                }
            }
            Search::Regexp(re) => {
                let to = end.map_or_else(|| b.end_iter(), |e| b.iter_at_offset(e));
                // As many characters as the buffer has: pictures and hidden text too
                let text = b.slice(&b.start_iter(), &to, true);
                matches(re, text.as_gstr(), from, !to.ends_line(), |m| {
                    out.push(m);
                    out.len() < max
                });
            }
        }
        out
    }

    /// The first match from an offset on
    pub fn forward(&self, b: &TextBuffer, from: c_int, end: Option<c_int>) -> Option<Match> {
        self.all(b, from, end, 1).pop()
    }

    /// The last match before an offset: a text ends there at most; an
    /// expression starts before it, whole as the search shows it (Emacs cuts
    /// it there: the last "a" only for a+)
    pub fn backward(&self, b: &TextBuffer, from: c_int) -> Option<Match> {
        match self {
            Search::Text(q) => {
                let (s, e) = b.iter_at_offset(from).backward_search(q, isearch_flags(q), None)?;
                Some(Match { start: s.offset(), end: e.offset(), groups: Vec::new() })
            }
            Search::Regexp(re) => {
                let text = b.slice(&b.start_iter(), &b.end_iter(), true);
                let mut last = None;
                matches(re, text.as_gstr(), 0, false, |m| {
                    let before = m.start < from;
                    if before {
                        last = Some(m);
                    }
                    before
                });
                last
            }
        }
    }
}

/// Whether a query has a capital: the case then matters
pub fn capital(query: &str, regexp: bool) -> bool {
    if regexp {
        has_upper(query)
    } else {
        query.chars().any(char::is_uppercase)
    }
}
