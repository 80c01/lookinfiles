//! Vim engine: the pairs around a text (ys, cs, ds, gS in Visual mode), as
//! in the vim-surround plugin

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_engine_ops::{operator_range, shift_lines};
use super::vim_engine_visual::{exit_visual, visual_range};
use super::vim_motion::{first_nonblank, line_end};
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

/// The pair around the cursor: its two sides
fn find_pair(e: &VimEngine, key: u32) -> Option<[(It, It); 2]> {
    let cur = cursor(e);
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
fn replace_pair(e: &VimEngine, sides: [(It, It); 2], with: (&str, &str)) {
    let at = sides[0].0.off();
    let sides = sides.map(|(s, t)| (s.off(), t.off()));
    for ((s, t), text) in sides.into_iter().zip([with.0, with.1]).rev() {
        // The end first: the offsets before it stay right
        let (mut s, mut t) = (iter_at(e, s), iter_at(e, t));
        delete(e, &mut s, &mut t);
        insert_text(e, &mut s, text.as_bytes());
    }
    let it = iter_at(e, at);
    set_cursor(e, &it);
    remember_column(e);
}

/// Put a pair around a range; lines get it on lines of their own
fn add_pair(e: &VimEngine, r: &VimRange, (open, close): (&str, &str)) {
    if r.ty == RegType::Line {
        let ind = String::from_utf8_lossy(&line_indent_text(e, r.line1)).into_owned();
        let mut t = iter_line(e, r.line2);
        line_end(&mut t);
        insert_text(e, &mut t, format!("\n{ind}{}", close.trim()).as_bytes());
        shift_lines(e, r.line1, r.line2, 1);
        let mut s = iter_line(e, r.line1);
        insert_text(e, &mut s, format!("{ind}{}\n", open.trim()).as_bytes());
        set_cursor_line(e, r.line1, true);
        return;
    }
    let (s, mut t) = (iter_at(e, r.start), iter_at(e, r.end));
    // The blanks at the end stay out (ysaw)
    while t > s {
        let mut p = t;
        p.back();
        if !is_blank_char(p.ch()) && p.ch() != b'\n' as u32 {
            break;
        }
        t = p;
    }
    replace_pair(e, [(s, s), (t, t)], (open, close));
}

/// ys, cs, ds, gS: keys is the whole command
pub fn exec_surround(e: &VimEngine, cmd: &VimCmd, keys: &[u32]) {
    let tag: String = keys
        .get(cmd.tag as usize..)
        .unwrap_or_default()
        .iter()
        .filter_map(|&k| char::from_u32(k))
        .take_while(|&c| c != '>' && c != '\u{E002}')
        .collect();
    let with = pair(cmd.with, &tag);
    let visual = is_visual(e.mode.get());
    let op = if visual { b'v' } else { cmd.op[0] as u8 };
    let done = match (op, with) {
        (b'd', _) => find_pair(e, cmd.arg).map(|sides| replace_pair(e, sides, ("", ""))),
        (b'c', Some((a, b))) => find_pair(e, cmd.arg).map(|sides| replace_pair(e, sides, (&a, &b))),
        (b'v', Some((a, b))) => {
            let r = visual_range(e);
            exit_visual(e);
            (r.ty != RegType::Block).then(|| add_pair(e, &r, (&a, &b)))
        }
        (_, Some((a, b))) => {
            let range = if cmd.key[0] == 0 {
                // yss: the text of the line
                let mut s = cursor(e);
                first_nonblank(&mut s);
                let mut t = s;
                line_end(&mut t);
                Some(VimRange { ty: RegType::Char, start: s.off(), end: t.off(), ..VimRange::default() })
            } else {
                // An operator that changes the text and keeps the registers
                operator_range(e, &VimCmd { kind: CmdKind::Operator, op: [b'g' as u32, b'~' as u32], ..*cmd })
                    .map(|(r, _)| r)
            };
            range.filter(|r| r.ty != RegType::Block).map(|r| add_pair(e, &r, (&a, &b)))
        }
        _ => None,
    };
    if done.is_none() {
        beep(e);
    } else if !visual {
        let mut dot = Vec::new();
        for &k in keys {
            push_char(&mut dot, k);
        }
        *e.shared.dot.borrow_mut() = dot;
        e.shared.dot_visual.set(false);
        e.shared.dot_count.set(0);
        e.shared.dot_reg.set(0);
    }
}
