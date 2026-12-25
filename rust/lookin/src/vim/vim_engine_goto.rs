//! Vim engine: the match as a text (gn), the places changed (g; and g,), the
//! file under the cursor (gf) and the alternate file (Ctrl+^)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_engine_ex::{compile, highlight_search};
use super::vim_motion::clamp_normal;
use super::vim_regex::match_offsets;
use super::vim_text::It;
use crate::vim::vim_engine::RegType;
use std::ffi::c_int;

/// The match of the last search at the cursor, else the next one (forward)
/// or the previous one; past: not one whose end is at the cursor
pub fn match_near(e: &VimEngine, forward: bool, past: bool) -> Option<(It, It)> {
    let Some(pat) = e.shared.last_pat.borrow().as_ref().map(|z| z.b().to_vec()) else {
        message(e, true, b"E35: No previous regular expression");
        return None;
    };
    let re = compile(e, &pat, false)?;
    let at = cursor(e).off();
    let extra = c_int::from(past);
    let all = match_offsets(gbuf(e), &re);
    let wrap = e.opt.get().wrapscan;
    let found = if forward {
        all.iter().find(|m| m.1 > at + extra).or(all.first().filter(|_| wrap))
    } else {
        all.iter().rev().find(|m| m.0 <= at - extra).or(all.last().filter(|_| wrap))
    };
    let Some(&(s, t)) = found else {
        message(e, true, &crate::vim_cat!(b"E486: Pattern not found: ", pat));
        return None;
    };
    e.hl_active.set(true);
    highlight_search(e);
    Some((iter_at(e, s), iter_at(e, t)))
}

/// The text of an operator on gn / gN
pub fn match_range(e: &VimEngine, forward: bool) -> Option<VimRange> {
    let (s, t) = match_near(e, forward, false)?;
    let mut last = t;
    if t > s {
        last.back();
    }
    Some(VimRange {
        ty: RegType::Char,
        start: s.off(),
        end: t.off(),
        cursor: s.off(),
        line1: s.line(),
        line2: last.line(),
        ..VimRange::default()
    })
}

/// g; (older) and g,: the places changed
pub fn goto_change(e: &VimEngine, count: c_int, older: bool) {
    let len = e.changes.borrow().len() as c_int;
    let pos = e.change_pos.get().min(len);
    let target = if older { (pos - count).max(0) } else { (pos + count).min(len - 1) };
    let err: &[u8] = if len == 0 {
        b"E664: Changelist is empty"
    } else if older && pos == 0 {
        b"E662: At start of changelist"
    } else if !older && pos >= len - 1 {
        b"E663: At end of changelist"
    } else {
        b""
    };
    if !err.is_empty() {
        message(e, true, err);
        return beep(e);
    }
    e.change_pos.set(target);
    let m = e.changes.borrow()[target as usize].clone();
    let mut it = mark_iter(e, &m);
    clamp_normal(&mut it);
    set_cursor(e, &it);
    remember_column(e);
}

/// The file name at a character of a line, or after it, and the line number
/// that follows it (name:12)
pub fn file_name_at(line: &str, column: usize) -> Option<(String, Option<c_int>)> {
    let in_name = |c: char| c.is_alphanumeric() || "/.-_+,#$%~@:\\".contains(c);
    let chars: Vec<char> = line.chars().collect();
    let mut from = (column..chars.len()).find(|&i| in_name(chars[i]))?;
    while from > 0 && in_name(chars[from - 1]) {
        from -= 1;
    }
    let name: String = chars[from..].iter().take_while(|&&c| in_name(c)).collect();
    let name = name.trim_end_matches(['.', ',', ':']);
    let mut parts = name.split(':');
    let mut file = parts.next().unwrap_or_default().to_string();
    let mut number = None;
    for p in parts {
        if number.is_none() {
            number = p.parse().ok();
            if number.is_none() {
                file = format!("{file}:{p}"); // machine:/path
            }
        }
    }
    (!file.is_empty()).then_some((file, number))
}

/// gf, and gF: at the line that follows the name
pub fn goto_file(e: &VimEngine, at_line: bool) {
    let cur = cursor(e);
    let (mut s, mut t) = (cur, cur);
    s.set_line_off(0);
    super::vim_motion::line_end(&mut t);
    let text = String::from_utf8_lossy(&s.slice(&t)).into_owned();
    let Some((name, line)) = file_name_at(&text, cur.line_off() as usize) else {
        message(e, true, b"E446: No file name under cursor");
        return beep(e);
    };
    if !host(e).open_file(name.as_bytes(), line.filter(|_| at_line)) {
        message(e, true, format!("E447: Can't find file \"{name}\" in path").as_bytes());
        beep(e);
    }
}

/// Ctrl+^: the file edited before this one
pub fn goto_alternate(e: &VimEngine) {
    let Some(path) = e.shared.alternate(host_file_name(e).as_deref()) else {
        message(e, true, b"E23: No alternate file");
        return beep(e);
    };
    if !host(e).open_file(&path, None) {
        message(e, true, &crate::vim_cat!(b"E447: Can't find file \"", path, b"\" in path"));
        beep(e);
    }
}
