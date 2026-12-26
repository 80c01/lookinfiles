//! Vim engine: the match as a text (gn), the places changed (g; and g,), the
//! file under the cursor (gf) and the alternate file (Ctrl+^)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_regex::match_offsets;
use super::vim_text::It;
use crate::vim::vim_engine::RegType;

impl VimEngine {
    /// The match of the last search at the cursor, else the next one (forward)
    /// or the previous one; past: not one whose end is at the cursor
    pub fn match_near(&self, forward: bool, past: bool) -> Option<(It, It)> {
        let Some(pat) = self.shared.last_pat.borrow().as_ref().map(|z| z.b().to_vec()) else {
            self.message(true, b"E35: No previous regular expression");
            return None;
        };
        let re = self.compile(&pat, false)?;
        let at = self.cursor().off();
        let extra = i32::from(past);
        let all = match_offsets(self.gbuf(), &re);
        let wrap = self.opt.get().wrapscan;
        let found = if forward {
            all.iter().find(|m| m.1 > at + extra).or(all.first().filter(|_| wrap))
        } else {
            all.iter().rev().find(|m| m.0 <= at - extra).or(all.last().filter(|_| wrap))
        };
        let Some(&(s, t)) = found else {
            self.message(true, &crate::vim_cat!(b"E486: Pattern not found: ", pat));
            return None;
        };
        self.hl_active.set(true);
        self.highlight_search();
        Some((self.iter_at(s), self.iter_at(t)))
    }

    /// The text of an operator on gn / gN
    pub fn match_range(&self, forward: bool) -> Option<VimRange> {
        let (s, t) = self.match_near(forward, false)?;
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
    pub fn goto_change(&self, count: i32, older: bool) {
        let len = self.changes.borrow().len() as i32;
        let pos = self.change_pos.get().min(len);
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
            self.message(true, err);
            return self.beep();
        }
        self.change_pos.set(target);
        let m = self.changes.borrow()[target as usize].clone();
        let mut it = self.mark_iter(&m);
        it.clamp_normal();
        self.set_cursor(&it);
        self.remember_column();
    }
}

/// The file name at a character of a line, or after it, and the line number
/// that follows it (name:12)
pub fn file_name_at(line: &str, column: usize) -> Option<(String, Option<i32>)> {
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

impl VimEngine {
    /// gf, and gF: at the line that follows the name
    pub fn goto_file(&self, at_line: bool) {
        let cur = self.cursor();
        let (mut s, mut t) = (cur, cur);
        s.set_line_off(0);
        t.line_end();
        let text = String::from_utf8_lossy(&s.slice(&t)).into_owned();
        let Some((name, line)) = file_name_at(&text, cur.line_off() as usize) else {
            self.message(true, b"E446: No file name under cursor");
            return self.beep();
        };
        if !self.host().open_file(name.as_bytes(), line.filter(|_| at_line)) {
            self.message(true, format!("E447: Can't find file \"{name}\" in path").as_bytes());
            self.beep();
        }
    }

    /// Ctrl+^: the file edited before this one
    pub fn goto_alternate(&self) {
        let Some(path) = self.shared.alternate(self.host_file_name().as_deref()) else {
            self.message(true, b"E23: No alternate file");
            return self.beep();
        };
        if !self.host().open_file(&path, None) {
            self.message(true, &crate::vim_cat!(b"E447: Can't find file \"", path, b"\" in path"));
            self.beep();
        }
    }
}
