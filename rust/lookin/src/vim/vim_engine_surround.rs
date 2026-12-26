//! Vim engine: the pairs around a text (ys, cs, ds, gS in Visual mode), as
//! in the vim-surround plugin

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_motion_textobj::textobj;
use super::vim_parse::VimCmd;
use super::vim_text::{push_char, It};
use crate::vim::vim_engine::RegType;
use crate::vim::vim_parse::CmdKind;

/// What goes before and after the text for the key typed (tag: what follows
/// < or t); None: not a pair
fn pair(key: u32, tag: &str) -> Option<(String, String)> {
    let c = char::from_u32(key)?;
    let two = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
    match c {
        '(' => two("( ", " )"),
        ')' | 'b' => two("(", ")"),
        '[' => two("[ ", " ]"),
        ']' | 'r' => two("[", "]"),
        '{' => two("{ ", " }"),
        '}' | 'B' => two("{", "}"),
        '>' | 'a' => two("<", ">"),
        '<' | 't' => {
            let name = tag.split_whitespace().next()?;
            two(&format!("<{tag}>"), &format!("</{name}>"))
        }
        c if c.is_ascii_punctuation() => two(&c.to_string(), &c.to_string()),
        _ => None,
    }
}

impl VimEngine {
    /// The pair around the cursor: its two sides
    fn find_pair(&self, key: u32) -> Option<[(It, It); 2]> {
        let cur = self.cursor();
        let object = match char::from_u32(key)? {
            'r' => '[' as u32,
            'a' => '<' as u32,
            _ => key,
        };
        let find = |around: bool| {
            let (mut s, mut t, mut lines) = (cur, cur, false);
            textobj(object, around, 1, &mut s, &mut t, &mut lines).then_some((s, t))
        };
        let (mut open, mut close);
        if b"\"'`".iter().any(|&q| object == q as u32) {
            let (s, t) = find(false)?;
            (open, close) = ((s, s), (t, t));
            open.0.back();
            close.1.fwd();
        } else if object == b't' as u32 {
            let ((s, t), (is, it)) = (find(true)?, find(false)?);
            (open, close) = ((s, is), (it, t));
        } else if "()b[]{}B<>".contains(char::from_u32(object)?) {
            let (s, t) = find(true)?;
            (open, close) = ((s, s), (t, t));
            open.1.fwd();
            close.0.back();
            // Not the next pair of the line: the one around the cursor
            if s > cur {
                return None;
            }
            // The opening bracket stands for the blanks inside too
            if "([{<".contains(char::from_u32(key)?) {
                while open.1 < close.0 && is_blank_char(open.1.ch()) {
                    open.1.fwd();
                }
                while close.0 > open.1 {
                    let mut p = close.0;
                    p.back();
                    if !is_blank_char(p.ch()) {
                        break;
                    }
                    close.0 = p;
                }
            }
        } else {
            // Another character: the nearest ones on the line
            let (mut s, mut t) = (cur, cur);
            while s.ch() != object || s.ends_line() {
                if s.starts_line() || !s.back() {
                    return None;
                }
            }
            if t.same(&s) {
                t.fwd();
            }
            while t.ch() != object {
                if t.ends_line() || !t.fwd() {
                    return None;
                }
            }
            (open, close) = ((s, s), (t, t));
            open.1.fwd();
            close.1.fwd();
        }
        Some([open, close])
    }

    /// Replace the two sides of a pair
    fn replace_pair(&self, sides: [(It, It); 2], with: (&str, &str)) {
        let at = sides[0].0.off();
        let sides = sides.map(|(s, t)| (s.off(), t.off()));
        for ((s, t), text) in sides.into_iter().zip([with.0, with.1]).rev() {
            // The end first: the offsets before it stay right
            let (mut s, mut t) = (self.iter_at(s), self.iter_at(t));
            self.delete(&mut s, &mut t);
            self.insert_text(&mut s, text.as_bytes());
        }
        let it = self.iter_at(at);
        self.set_cursor(&it);
        self.remember_column();
    }

    /// Put a pair around a range; lines get it on lines of their own
    fn add_pair(&self, r: &VimRange, (open, close): (&str, &str)) {
        if r.ty == RegType::Line {
            let ind = String::from_utf8_lossy(&self.line_indent_text(r.line1)).into_owned();
            let mut t = self.iter_line(r.line2);
            t.line_end();
            self.insert_text(&mut t, format!("\n{ind}{}", close.trim()).as_bytes());
            self.shift_lines(r.line1, r.line2, 1);
            let mut s = self.iter_line(r.line1);
            self.insert_text(&mut s, format!("{ind}{}\n", open.trim()).as_bytes());
            self.set_cursor_line(r.line1, true);
            return;
        }
        let (s, mut t) = (self.iter_at(r.start), self.iter_at(r.end));
        // The blanks at the end stay out (ysaw)
        while t > s {
            let mut p = t;
            p.back();
            if !is_blank_char(p.ch()) && p.ch() != b'\n' as u32 {
                break;
            }
            t = p;
        }
        self.replace_pair([(s, s), (t, t)], (open, close));
    }

    /// ys, cs, ds, gS: keys is the whole command
    pub fn exec_surround(&self, cmd: &VimCmd, keys: &[u32]) {
        let tag: String = keys
            .get(cmd.tag as usize..)
            .unwrap_or_default()
            .iter()
            .filter_map(|&k| char::from_u32(k))
            .take_while(|&c| c != '>' && c != '\u{E002}')
            .collect();
        let with = pair(cmd.with, &tag);
        let visual = self.mode.get().is_visual();
        let op = if visual { b'v' } else { cmd.op[0] as u8 };
        let done = match (op, with) {
            (b'd', _) => self.find_pair(cmd.arg).map(|sides| self.replace_pair(sides, ("", ""))),
            (b'c', Some((a, b))) => self.find_pair(cmd.arg).map(|sides| self.replace_pair(sides, (&a, &b))),
            (b'v', Some((a, b))) => {
                let r = self.visual_range();
                self.exit_visual();
                (r.ty != RegType::Block).then(|| self.add_pair(&r, (&a, &b)))
            }
            (_, Some((a, b))) => {
                let range = if cmd.key[0] == 0 {
                    // yss: the text of the line
                    let mut s = self.cursor();
                    s.first_nonblank();
                    let mut t = s;
                    t.line_end();
                    Some(VimRange { ty: RegType::Char, start: s.off(), end: t.off(), ..VimRange::default() })
                } else {
                    // An operator that changes the text and keeps the registers
                    self.operator_range(&VimCmd { kind: CmdKind::Operator, op: [b'g' as u32, b'~' as u32], ..*cmd })
                        .map(|(r, _)| r)
                };
                range.filter(|r| r.ty != RegType::Block).map(|r| self.add_pair(&r, (&a, &b)))
            }
            _ => None,
        };
        if done.is_none() {
            self.beep();
        } else if !visual {
            let mut dot = Vec::new();
            for &k in keys {
                push_char(&mut dot, k);
            }
            *self.shared.dot.borrow_mut() = dot;
            self.shared.dot_visual.set(false);
            self.shared.dot_count.set(0);
            self.shared.dot_reg.set(0);
        }
    }
}
