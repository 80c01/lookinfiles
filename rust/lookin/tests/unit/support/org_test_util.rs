//! Helpers for the Org-mode unit tests (tests/org_test_util.h of the C): a
//! text with a cursor marker "‸" is turned into lines + OrgPos, and back.

use crate::support::cstr;
use glib::ffi::{g_ptr_array_unref, GPtrArray};
use lookin::org::org_doc::{org_col_to_byte, org_lines_new};
use std::ffi::{c_char, c_int, CStr};

pub const CARET: &str = "\u{2038}"; // ‸

/// OrgPos of org/org_doc.rs (its Rust fields are private)
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct OrgPos {
    pub line: c_int,
    pub col: c_int, // characters
}

impl OrgPos {
    /// As the OrgPos* of the C functions
    pub fn ptr<T>(&mut self) -> *mut T {
        (self as *mut OrgPos).cast()
    }
}

/// org_lines_new() of text, as the C GPtrArray
pub fn lines_new(text: &str) -> *mut GPtrArray {
    let t = cstr(text);
    // SAFETY: a C string; the array handed over
    unsafe { org_lines_new(t.as_ptr()).cast() }
}

pub fn doc_new(text: &str, pos: &mut OrgPos) -> *mut GPtrArray {
    pos.line = 0;
    pos.col = 0;
    let plain = match text.find(CARET) {
        Some(c) => {
            let before = &text[..c];
            pos.line = before.bytes().filter(|&b| b == b'\n').count() as c_int;
            let ls = before.rfind('\n').map_or(0, |i| i + 1);
            pos.col = before[ls..].chars().count() as c_int;
            format!("{}{}", before, &text[c + CARET.len()..])
        }
        None => text.to_string(),
    };
    lines_new(&plain)
}

/// Line i of an array of C strings
pub fn line(lines: *mut GPtrArray, i: u32) -> &'static CStr {
    // SAFETY: an array of org_lines_new(), i < len; the line outlives the use
    unsafe { CStr::from_ptr(*(*lines).pdata.add(i as usize) as *const c_char) }
}

/// Lines joined with the caret put back at pos; frees lines
pub fn doc_text(lines: *mut GPtrArray, pos: &OrgPos) -> String {
    let mut s = Vec::new();
    // SAFETY: an array of org_lines_new()
    let len = unsafe { (*lines).len };
    for i in 0..len {
        let l = line(lines, i);
        if i > 0 {
            s.push(b'\n');
        }
        if i as c_int == pos.line {
            // SAFETY: a C string
            let b = unsafe { org_col_to_byte(l.as_ptr(), pos.col) } as usize;
            s.extend_from_slice(&l.to_bytes()[..b]);
            s.extend_from_slice(CARET.as_bytes());
            s.extend_from_slice(&l.to_bytes()[b..]);
        } else {
            s.extend_from_slice(l.to_bytes());
        }
    }
    // SAFETY: the array handed over, freed once
    unsafe { g_ptr_array_unref(lines) };
    String::from_utf8(s).unwrap()
}

/// The text as the lines of the safe Org modules (org_lines_new(): split at
/// newlines, one empty line for an empty text)
pub fn lines_vec(text: &str) -> lookin::org::org_doc::Lines {
    if text.is_empty() {
        return vec![Vec::new()];
    }
    text.split('\n').map(|l| l.as_bytes().to_vec()).collect()
}

/// doc_new() as lines of the safe Org modules
pub fn doc_vec(text: &str, pos: &mut lookin::org::org_doc::OrgPos) -> lookin::org::org_doc::Lines {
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

/// doc_text() of lines of the safe Org modules
pub fn doc_vec_text(lines: &[Vec<u8>], pos: &lookin::org::org_doc::OrgPos) -> String {
    let mut s = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            s.push(b'\n');
        }
        if i as c_int == pos.line {
            let b = if pos.col > 0 { lookin::org::org_doc::col_to_byte(l, pos.col) } else { 0 };
            s.extend_from_slice(&l[..b]);
            s.extend_from_slice(CARET.as_bytes());
            s.extend_from_slice(&l[b..]);
        } else {
            s.extend_from_slice(l);
        }
    }
    String::from_utf8(s).unwrap()
}
