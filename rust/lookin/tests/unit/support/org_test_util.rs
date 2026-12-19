//! Helpers for the Org-mode unit tests (tests/org_test_util.h of the C): a
//! text with a cursor marker "‸" is turned into lines + OrgPos, and back.

use lookin::org::org_doc::{col_to_byte, Lines, OrgPos};
use std::ffi::c_int;

pub const CARET: &str = "\u{2038}"; // ‸

/// The text as the lines of the safe Org modules (org_lines_new(): split at
/// newlines, one empty line for an empty text)
pub fn lines_vec(text: &str) -> Lines {
    if text.is_empty() {
        return vec![Vec::new()];
    }
    text.split('\n').map(|l| l.as_bytes().to_vec()).collect()
}

/// The lines of a text with a cursor marker, *pos set to the marker
pub fn doc_vec(text: &str, pos: &mut OrgPos) -> Lines {
    let mut p = OrgPos::default();
    let plain = match text.find(CARET) {
        Some(c) => {
            let before = &text[..c];
            p.line = before.bytes().filter(|&b| b == b'\n').count() as c_int;
            let ls = before.rfind('\n').map_or(0, |i| i + 1);
            p.col = before[ls..].chars().count() as c_int;
            format!("{}{}", before, &text[c + CARET.len()..])
        }
        None => text.to_string(),
    };
    (pos.line, pos.col) = (p.line, p.col);
    lines_vec(&plain)
}

/// Lines joined with the caret put back at pos
pub fn doc_vec_text(lines: &[Vec<u8>], pos: &OrgPos) -> String {
    let mut s = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            s.push(b'\n');
        }
        if i as c_int == pos.line {
            let b = if pos.col > 0 { col_to_byte(l, pos.col) } else { 0 };
            s.extend_from_slice(&l[..b]);
            s.extend_from_slice(CARET.as_bytes());
            s.extend_from_slice(&l[b..]);
        } else {
            s.extend_from_slice(l);
        }
    }
    String::from_utf8(s).unwrap()
}
