//! The pieces of a deep search on a remote machine
//! (search/deep_search_remote.rs)

#![forbid(unsafe_code)]

use crate::glib;
use crate::search::deep_query::{DeepQuery, TextSearchOptions};
use crate::search::text_search::TextMatcher;
use std::collections::HashMap;

/// One record of the find command: its type ('f', 'd', 'l'...; 'r' for
/// the folder searched), size, modification time and path in the folder
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeepRemoteEntry<'a> {
    pub type_: u8,
    pub size: u64,
    pub mtime: i64,
    pub rel: &'a [u8],
}

/// The matches of grep in one file: their count (up to the maximum, more
/// then set) and the first one
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeepRemoteMatch {
    pub count: u32,
    pub more: bool,
    pub line: i32,
    pub column: i32,
    pub length: i32,
    pub text: Vec<u8>,
}

impl DeepQuery {
    /// The find command listing the folder for the query (records ended by a
    /// NUL, deep_remote_parse_entry())
    pub fn find_command(&self) -> Vec<u8> {
        // First a record of the folder itself ('r'): it could be read
        let mut s = String::from("printf 'r 0 0 .\\0'; find \"$PWD\" -mindepth 1");
        if self.max_depth > 0 {
            s += &format!(" -maxdepth {}", self.max_depth);
        }
        if self.one_filesystem {
            s += " -xdev";
        }
        s += " \\( -path /proc -o -path /sys -o -path /dev";
        if !self.hidden {
            s += " -o -name '.*'";
        }
        s += " \\) -prune -o -printf '%y %s %T@ %P\\0' 2>/dev/null; exit 0";
        s.into_bytes()
    }
}

/// One record of the find command (cut at a NUL), None when malformed
pub fn deep_remote_parse_entry(record: &[u8]) -> Option<DeepRemoteEntry<'_>> {
    let r = glib::until_nul(record);
    if r.len() < 2 || r[1] != b' ' {
        return None;
    }
    let (size, used) = glib::ascii_strtoull(&r[2..], 10);
    let end = 2 + used;
    if r.get(end) != Some(&b' ') {
        return None;
    }
    // "1700000000.123": the seconds
    let (mtime, used) = glib::ascii_strtoll(&r[end + 1..]);
    let end = end + 1 + used;
    let sp = r[end..].iter().position(|&c| c == b' ')?;
    let rel = end + sp + 1;
    if rel >= r.len() {
        return None;
    }
    Some(DeepRemoteEntry { type_: r[0], size, mtime, rel: &r[rel..] })
}

/// The matches in the lines grep printed ("path\0line:text\n"), by path
pub fn deep_remote_parse_matches(
    d: &[u8],
    query: &[u8],
    opts: &TextSearchOptions,
    max_count: u32,
) -> HashMap<Vec<u8>, DeepRemoteMatch> {
    let mut found: HashMap<Vec<u8>, DeepRemoteMatch> = HashMap::new();
    let Some(mut tm) = TextMatcher::new(query, opts) else { return found };
    let mut refs = Vec::new();
    let mut p = 0;
    while p < d.len() {
        let Some(nl) = d[p..].iter().position(|&c| c == b'\n').map(|i| p + i) else { break }; // cut short
        let start = p;
        p = nl + 1;
        let Some(nul) = d[start..nl].iter().position(|&c| c == 0).map(|i| start + i) else { continue };
        let path = &d[start..nul];
        let mut q = nul + 1;
        let mut line: i32 = 0;
        while q < nl && d[q].is_ascii_digit() {
            line = line.wrapping_mul(10).wrapping_add((d[q] - b'0') as i32);
            q += 1;
        }
        if q >= nl || d[q] != b':' || line <= 0 {
            continue;
        }
        q += 1;
        if found.get(path).is_some_and(|m| m.more) {
            continue;
        }
        refs.clear();
        tm.search_text(path, line - 1, &d[q..nl], &mut refs);
        let Some(first) = refs.first() else { continue };
        let m = found.entry(path.to_vec()).or_insert_with(|| DeepRemoteMatch {
            line: first.line,
            column: first.column,
            length: first.length,
            text: first.text.clone(),
            ..DeepRemoteMatch::default()
        });
        m.count = m.count.wrapping_add(refs.len() as u32);
        if m.count >= max_count {
            m.count = max_count;
            m.more = true;
        }
    }
    found
}
