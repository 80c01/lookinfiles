//! Org-mode plain lists (org/org_doc.rs, "Lists and checkboxes"):
//! items, bullets, checkboxes and statistics cookies ([2/3], [66%]) on an
//! array of lines. The structure of headings is org_doc's, reached through
//! its C functions.

#![forbid(unsafe_code)]

use crate::org::org_doc::{
    col_to_byte, heading_level, heading_rebuilt_with_tags, heading_todo_state, lines_entry_end, lines_heading_parent,
    lines_subtree_end, Lines, OrgPos, OrgSwap, OrgTodoConfig,
};
use std::ffi::c_int;

/// OrgItem (org_doc.rs)
#[derive(Clone, Copy, Debug)]
pub struct OrgItem {
    pub indent: c_int,    // leading whitespace characters
    pub bullet: [u8; 12], // "-", "+", "*", "1." or "1)" as written
    pub ordered: bool,
    pub number: c_int,
    pub checkbox: u8,   // b' ', b'X', b'-' or 0 when none
    pub content: c_int, // byte offset of the item text
}

impl OrgItem {
    const NONE: OrgItem = OrgItem { indent: 0, bullet: [0; 12], ordered: false, number: 0, checkbox: 0, content: 0 };

    pub fn bullet(&self) -> &[u8] {
        let n = self.bullet.iter().position(|&c| c == 0).unwrap_or(12);
        &self.bullet[..n]
    }

    /// The last character of the bullet: '.' or ')' when ordered
    fn delim(&self) -> u8 {
        self.bullet().last().copied().unwrap_or(0)
    }
}

// ---- Lines ----

fn n_lines(lines: &[Vec<u8>]) -> c_int {
    lines.len() as c_int
}

/// Line i, "" when out of range
fn ln(lines: &[Vec<u8>], i: c_int) -> &[u8] {
    if i < 0 {
        return b"";
    }
    lines.get(i as usize).map_or(b"", |l| l.as_slice())
}

/// Lines that hold content: a final empty line never belongs to an item
fn limit(lines: &[Vec<u8>]) -> c_int {
    let n = n_lines(lines);
    if n > 1 && ln(lines, n - 1).is_empty() {
        n - 1
    } else {
        n
    }
}

/// (lines hold no NUL: a C string of the C ended there)
fn set_line(lines: &mut Lines, i: c_int, text: &[u8]) {
    lines[i as usize] = crate::glib::until_nul(text).to_vec();
}

fn insert_line(lines: &mut Lines, i: c_int, text: &[u8]) {
    lines.insert(i as usize, crate::glib::until_nul(text).to_vec());
}

fn swap_blocks(lines: &mut Lines, start: c_int, mid: c_int, end: c_int) {
    lines[start as usize..end as usize].rotate_left((mid - start) as usize);
}

fn is_blank(s: &[u8]) -> bool {
    s.iter().all(|&c| c == b' ' || c == b'\t')
}

/// Leading whitespace width (tab = 8 columns)
fn indent_of(s: &[u8]) -> c_int {
    s.iter().take_while(|&&c| c == b' ' || c == b'\t').map(|&c| if c == b'\t' { 8 } else { 1 }).sum()
}

/// Byte length of the leading whitespace
fn indent_bytes(s: &[u8]) -> usize {
    s.iter().take_while(|&&c| c == b' ' || c == b'\t').count()
}

fn width(s: &[u8]) -> c_int {
    crate::org::org_doc::width(crate::glib::until_nul(s))
}

fn clamp_pos(lines: &[Vec<u8>], pos: &mut OrgPos) {
    if pos.line < 0 {
        pos.line = 0;
    }
    if pos.line >= n_lines(lines) {
        pos.line = n_lines(lines) - 1;
    }
    let w = width(ln(lines, pos.line));
    if pos.col < 0 {
        pos.col = 0;
    }
    if pos.col > w {
        pos.col = w;
    }
}

fn set_msg(msg: &mut Option<Vec<u8>>, text: &[u8]) {
    *msg = Some(text.to_vec());
}

/// The byte i of s, NUL past its end (as a C string reads)
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

// ---- Items ----

fn item_parse(line: &[u8]) -> Option<OrgItem> {
    let b = indent_bytes(line);
    let mut it = OrgItem { indent: indent_of(line), ..OrgItem::NONE };
    let p = &line[b..];
    let mut blen = 0;
    if (at(p, 0) == b'-' || at(p, 0) == b'+' || (at(p, 0) == b'*' && b > 0)) && (at(p, 1) == b' ' || at(p, 1) == 0) {
        blen = 1;
    } else if at(p, 0).is_ascii_digit() {
        let mut d = 0;
        while at(p, d).is_ascii_digit() && d < 9 {
            d += 1;
        }
        if (at(p, d) == b'.' || at(p, d) == b')') && (at(p, d + 1) == b' ' || at(p, d + 1) == 0) {
            it.ordered = true;
            it.number = p[..d].iter().fold(0i32, |n, &c| n.wrapping_mul(10).wrapping_add(i32::from(c - b'0')));
            blen = d + 1;
        }
    }
    if blen == 0 {
        return None;
    }
    for (k, &c) in p[..blen].iter().enumerate() {
        it.bullet[k] = c;
    }
    let mut q = b + blen;
    while at(line, q) == b' ' {
        q += 1;
    }
    if at(line, q) == b'['
        && matches!(at(line, q + 1), b' ' | b'X' | b'x' | b'-')
        && at(line, q + 2) == b']'
        && (at(line, q + 3) == b' ' || at(line, q + 3) == 0)
    {
        it.checkbox = if at(line, q + 1) == b'x' { b'X' } else { at(line, q + 1) };
        q += 3;
        while at(line, q) == b' ' {
            q += 1;
        }
    }
    it.content = q as c_int;
    Some(it)
}

fn parse_at(lines: &[Vec<u8>], i: c_int) -> Option<OrgItem> {
    item_parse(ln(lines, i))
}

/// The item of a line (up to a NUL), None when it is no item
pub fn org_item_parse(line: &[u8]) -> Option<OrgItem> {
    item_parse(crate::glib::until_nul(line))
}

/// Byte offset of the '[' of the item's checkbox
fn checkbox_byte(line: &[u8]) -> Option<usize> {
    let it = item_parse(line).filter(|it| it.checkbox != 0)?;
    let mut q = indent_bytes(line) + it.bullet().len();
    while at(line, q) == b' ' {
        q += 1;
    }
    Some(q)
}

fn set_checkbox(lines: &mut Lines, i: c_int, c: u8) {
    let Some(b) = checkbox_byte(ln(lines, i)) else { return };
    let mut l = ln(lines, i).to_vec();
    l[b + 1] = c;
    set_line(lines, i, &l);
}

fn item_end(lines: &[Vec<u8>], i: c_int) -> c_int {
    let limit = limit(lines);
    let ind = indent_of(ln(lines, i));
    let mut last = i;
    let mut blanks = 0;
    for j in i + 1..limit {
        let l = ln(lines, j);
        if is_blank(l) {
            blanks += 1;
            if blanks >= 2 {
                break;
            }
            continue;
        }
        blanks = 0;
        if heading_level(l) > 0 || indent_of(l) <= ind {
            break;
        }
        last = j;
    }
    last + 1
}

/// End (exclusive) of item i with its continuation lines and sub-items
pub fn org_item_end(lines: &[Vec<u8>], i: c_int) -> c_int {
    item_end(lines, i)
}

fn item_at(lines: &[Vec<u8>], line: c_int) -> c_int {
    if parse_at(lines, line).is_some() {
        return line;
    }
    let mut j = line - 1;
    while j >= 0 && j > line - 2000 {
        let l = ln(lines, j);
        if heading_level(l) > 0 {
            return -1;
        }
        if !is_blank(l) {
            if let Some(it) = item_parse(l) {
                if item_end(lines, j) > line {
                    return j;
                }
                if it.indent == 0 {
                    return -1;
                }
            } else if indent_of(l) == 0 {
                return -1;
            }
        }
        j -= 1;
    }
    -1
}

/// Item at or containing line, -1 if none
pub fn org_item_at(lines: &[Vec<u8>], line: c_int) -> c_int {
    item_at(lines, line)
}

fn item_parent(lines: &[Vec<u8>], i: c_int) -> c_int {
    let ind = indent_of(ln(lines, i));
    for j in (0..i).rev() {
        let l = ln(lines, j);
        if is_blank(l) {
            continue;
        }
        if heading_level(l) > 0 {
            return -1;
        }
        if indent_of(l) >= ind {
            continue;
        }
        if item_parse(l).is_some() && item_end(lines, j) > i {
            return j;
        }
        return -1;
    }
    -1
}

/// The parent item of item i, -1 if none
pub fn org_item_parent(lines: &[Vec<u8>], i: c_int) -> c_int {
    item_parent(lines, i)
}

fn item_prev_sibling(lines: &[Vec<u8>], i: c_int) -> c_int {
    let ind = indent_of(ln(lines, i));
    for j in (0..i).rev() {
        let l = ln(lines, j);
        if is_blank(l) {
            continue;
        }
        if heading_level(l) > 0 {
            return -1;
        }
        let li = indent_of(l);
        if li > ind {
            continue;
        }
        if li == ind && item_parse(l).is_some() && item_end(lines, j) + 1 >= i {
            return j;
        }
        return -1;
    }
    -1
}

fn item_next_sibling(lines: &[Vec<u8>], i: c_int) -> c_int {
    let ind = indent_of(ln(lines, i));
    let mut k = item_end(lines, i);
    let limit = limit(lines);
    if k < limit && is_blank(ln(lines, k)) {
        k += 1;
    }
    if k < limit && parse_at(lines, k).is_some_and(|it| it.indent == ind) {
        return k;
    }
    -1
}

fn item_first_sibling(lines: &[Vec<u8>], mut i: c_int) -> c_int {
    loop {
        let p = item_prev_sibling(lines, i);
        if p < 0 {
            return i;
        }
        i = p;
    }
}

/// Replace the bullet of item line i with bullet; keep the cursor in place
fn set_bullet(lines: &mut Lines, pos: Option<&mut OrgPos>, i: c_int, bullet: &[u8]) {
    let l = ln(lines, i);
    let Some(it) = item_parse(l) else { return };
    let b = indent_bytes(l);
    let old_len = it.bullet().len();
    let mut text = l[..b].to_vec();
    text.extend_from_slice(bullet);
    text.extend_from_slice(&l[b + old_len..]);
    set_line(lines, i, &text);
    if let Some(pos) = pos {
        if pos.line == i && pos.col > b as c_int {
            pos.col += bullet.len() as c_int - old_len as c_int;
            clamp_pos(lines, pos);
        }
    }
}

fn renumber_list(lines: &mut Lines, i: c_int) {
    if parse_at(lines, i).is_none() {
        return;
    }
    let mut j = item_first_sibling(lines, i);
    if !parse_at(lines, j).is_some_and(|it| it.ordered) {
        return;
    }
    let mut n = 1;
    while j >= 0 {
        let Some(it) = parse_at(lines, j).filter(|it| it.ordered) else { break };
        let mut b = n.to_string().into_bytes();
        b.push(it.delim());
        n += 1;
        if b != it.bullet() {
            set_bullet(lines, None, j, &b);
        }
        j = item_next_sibling(lines, j);
    }
}

/// Renumber the ordered list containing item i
pub fn org_renumber_list(lines: &mut Lines, i: c_int) {
    renumber_list(lines, i);
}

/// A new item after the one at the cursor (before it with the cursor
/// before its bullet; the text after the cursor goes into it)
pub fn org_insert_item(lines: &mut Lines, pos: &mut OrgPos, checkbox: bool) -> bool {
    let i = item_at(lines, pos.line);
    if i < 0 {
        return false;
    }
    let l = ln(lines, i).to_vec();
    let it = item_parse(&l).unwrap_or(OrgItem::NONE);
    let mut bullet = if it.ordered { it.number.wrapping_add(1).to_string().into_bytes() } else { it.bullet().to_vec() };
    if it.ordered {
        bullet.push(it.delim());
    }
    let ib = indent_bytes(&l);
    let mut prefix = l[..ib].to_vec();
    prefix.extend_from_slice(&bullet);
    prefix.push(b' ');
    if checkbox || it.checkbox != 0 {
        prefix.extend_from_slice(b"[ ] ");
    }
    // org_col_to_byte()
    let col_b = if pos.col > 0 { col_to_byte(&l, pos.col) } else { 0 };
    let mut rest: Vec<u8> = Vec::new();
    let at_line = if pos.line == i && col_b <= ib {
        i // before the bullet: new item above
    } else {
        let end = item_end(lines, i);
        if pos.line == i && col_b as c_int >= it.content && at(&l, col_b) != 0 {
            rest = l[col_b..].trim_ascii_start().to_vec();
            set_line(lines, i, l[..col_b].trim_ascii_end());
        }
        end
    };
    let mut text = prefix.clone();
    text.extend_from_slice(&rest);
    insert_line(lines, at_line, &text);
    pos.line = at_line;
    pos.col = width(&prefix);
    renumber_list(lines, at_line);
    true
}

/// Shift lines [from, to) by delta columns (negative removes leading spaces)
fn shift_lines(lines: &mut Lines, from: c_int, to: c_int, delta: c_int) {
    for j in from..to {
        let l = ln(lines, j);
        if is_blank(l) {
            continue;
        }
        if delta > 0 {
            let mut text = vec![b' '; delta as usize];
            text.extend_from_slice(l);
            set_line(lines, j, &text);
        } else {
            let mut k = 0;
            while (k as c_int) < -delta && (at(l, k) == b' ' || at(l, k) == b'\t') {
                k += 1;
            }
            let text = l[k..].to_vec();
            set_line(lines, j, &text);
        }
    }
}

/// Indent (dir > 0) or outdent the item at the cursor with its sub-items
pub fn org_indent_item(lines: &mut Lines, pos: &mut OrgPos, dir: c_int, msg: &mut Option<Vec<u8>>) -> bool {
    let i = item_at(lines, pos.line);
    if i < 0 {
        return false;
    }
    let ind = indent_of(ln(lines, i));
    let e = item_end(lines, i);
    let (target, other);
    if dir > 0 {
        other = item_prev_sibling(lines, i);
        if other < 0 {
            set_msg(msg, b"Cannot indent the first item of a list");
            return false;
        }
        let p = parse_at(lines, other).unwrap_or(OrgItem::NONE);
        target = p.indent + p.bullet().len() as c_int + 1;
    } else {
        other = item_parent(lines, i);
        if other < 0 {
            set_msg(msg, b"Cannot outdent beyond margin");
            return false;
        }
        target = indent_of(ln(lines, other));
    }
    let delta = target - ind;
    shift_lines(lines, i, e, delta);
    if pos.line >= i && pos.line < e {
        pos.col += delta;
        clamp_pos(lines, pos);
    }
    renumber_list(lines, i);
    renumber_list(lines, other);
    true
}

/// Move the item at the cursor over its previous (dir < 0) or next
/// sibling; swap: the blocks swapped
pub fn org_move_item(
    lines: &mut Lines,
    pos: &mut OrgPos,
    dir: c_int,
    swap: Option<&mut OrgSwap>,
    msg: &mut Option<Vec<u8>>,
) -> bool {
    let i = item_at(lines, pos.line);
    if i < 0 {
        return false;
    }
    let sw;
    if dir < 0 {
        let p = item_prev_sibling(lines, i);
        if p < 0 {
            set_msg(msg, b"Cannot move this item further up");
            return false;
        }
        sw = OrgSwap { start: p, mid: i, end: item_end(lines, i) };
        pos.line -= i - p;
    } else {
        let n = item_next_sibling(lines, i);
        if n < 0 {
            set_msg(msg, b"Cannot move this item further down");
            return false;
        }
        let e2 = item_end(lines, n);
        sw = OrgSwap { start: i, mid: n, end: e2 };
        pos.line += e2 - n;
    }
    swap_blocks(lines, sw.start, sw.mid, sw.end);
    if let Some(swap) = swap {
        *swap = sw;
    }
    renumber_list(lines, sw.start);
    true
}

fn cycle_bullet(lines: &mut Lines, pos: &mut OrgPos, dir: c_int) -> bool {
    const BULLETS: [&[u8]; 5] = [b"-", b"+", b"*", b"1.", b"1)"];
    let n = BULLETS.len() as c_int;
    let i = item_at(lines, pos.line);
    if i < 0 {
        return false;
    }
    let it = parse_at(lines, i).unwrap_or(OrgItem::NONE);
    let cur = if it.ordered {
        if it.delim() == b'.' {
            3
        } else {
            4
        }
    } else {
        match it.bullet().first() {
            Some(b'-') => 0,
            Some(b'+') => 1,
            _ => 2,
        }
    };
    let mut next = cur;
    loop {
        next = (next + if dir >= 0 { 1 } else { -1 } + n) % n;
        if !(next == 2 && it.indent == 0) {
            break; // "*" at column 0 would be a heading
        }
    }
    let mut j = item_first_sibling(lines, i);
    while j >= 0 {
        set_bullet(lines, Some(&mut *pos), j, BULLETS[next as usize]);
        j = item_next_sibling(lines, j);
    }
    renumber_list(lines, i);
    true
}

/// Cycle the bullet of the whole list ("-" "+" "*" "1." "1)")
pub fn org_cycle_bullet(lines: &mut Lines, pos: &mut OrgPos, dir: c_int) -> bool {
    cycle_bullet(lines, pos, dir)
}

/// Turn a plain line into "- " item, or cycle an item's bullet
pub fn org_ctrl_c_minus(lines: &mut Lines, pos: &mut OrgPos) -> bool {
    if item_at(lines, pos.line) == pos.line {
        return cycle_bullet(lines, pos, 1);
    }
    let l = ln(lines, pos.line);
    if is_blank(l) || heading_level(l) > 0 {
        return false;
    }
    let b = indent_bytes(l);
    let mut text = l[..b].to_vec();
    text.extend_from_slice(b"- ");
    text.extend_from_slice(&l[b..]);
    set_line(lines, pos.line, &text);
    if pos.col >= b as c_int {
        pos.col += 2;
    }
    true
}

/// Direct sub-items of item i (their indent is the first sub-item's):
/// (done, total, partial) of their checkboxes
fn item_children_stats(lines: &[Vec<u8>], i: c_int) -> (c_int, c_int, c_int) {
    let e = item_end(lines, i);
    let mut child_ind = -1;
    let (mut done, mut total, mut partial) = (0, 0, 0);
    for j in i + 1..e {
        let Some(c) = parse_at(lines, j) else { continue };
        if child_ind < 0 {
            child_ind = c.indent;
        }
        if c.indent != child_ind || c.checkbox == 0 {
            continue;
        }
        total += 1;
        if c.checkbox == b'X' {
            done += 1;
        }
        if c.checkbox == b'-' {
            partial += 1;
        }
    }
    (done, total, partial)
}

/// Toggle the checkbox of the item on the cursor line (sub-items follow,
/// parents become [-] / [X])
pub fn org_toggle_checkbox(lines: &mut Lines, pos: &OrgPos, msg: &mut Option<Vec<u8>>) -> bool {
    let i = item_at(lines, pos.line);
    let it = if i < 0 { None } else { parse_at(lines, i) };
    let Some(it) = it.filter(|it| it.checkbox != 0) else {
        set_msg(msg, b"No checkbox here");
        return false;
    };
    let c = if it.checkbox == b'X' { b' ' } else { b'X' };
    set_checkbox(lines, i, c);
    let e = item_end(lines, i);
    for j in i + 1..e {
        set_checkbox(lines, j, c);
    }
    // Parents follow their children: all [X], none [ ], else [-]
    let mut p = item_parent(lines, i);
    while p >= 0 {
        if parse_at(lines, p).unwrap_or(OrgItem::NONE).checkbox == 0 {
            break;
        }
        let (done, total, partial) = item_children_stats(lines, p);
        if total == 0 {
            break;
        }
        set_checkbox(
            lines,
            p,
            if done == total {
                b'X'
            } else if done == 0 && partial == 0 {
                b' '
            } else {
                b'-'
            },
        );
        p = item_parent(lines, p);
    }
    true
}

/// The next statistics cookie in s from byte from: [n/m] or [p%]; its
/// start, end and whether it is a percentage
fn find_cookie(s: &[u8], from: usize) -> Option<(usize, usize, bool)> {
    let mut search = from;
    while let Some(off) = s[search..].iter().position(|&c| c == b'[') {
        let p = search + off;
        let mut q = p + 1;
        while at(s, q).is_ascii_digit() {
            q += 1;
        }
        if at(s, q) == b'%' && at(s, q + 1) == b']' {
            return Some((p, q + 2, true));
        }
        if at(s, q) == b'/' {
            q += 1;
            while at(s, q).is_ascii_digit() {
                q += 1;
            }
            if at(s, q) == b']' {
                return Some((p, q + 1, false));
            }
        }
        search = p + 1;
    }
    None
}

/// (done, total) of a heading: its first level of checkboxes, else its
/// child headings with a TODO keyword
fn heading_stats(lines: &[Vec<u8>], h: c_int, cfg: Option<&OrgTodoConfig>) -> (c_int, c_int) {
    let ee = lines_entry_end(lines, h);
    let boxes = |j: c_int| parse_at(lines, j).filter(|it| it.checkbox != 0);
    if let Some(min_ind) = (h + 1..ee).filter_map(boxes).map(|it| it.indent).min() {
        let at_min: Vec<OrgItem> = (h + 1..ee).filter_map(boxes).filter(|it| it.indent == min_ind).collect();
        let done = at_min.iter().filter(|it| it.checkbox == b'X').count();
        return (done as c_int, at_min.len() as c_int);
    }
    let (mut done, mut total) = (0, 0);
    let se = lines_subtree_end(lines, h);
    for j in h + 1..se {
        if heading_level(ln(lines, j)) == 0 || lines_heading_parent(lines, j) != h {
            continue;
        }
        if let Some(is_done) = heading_todo_state(ln(lines, j), cfg) {
            total += 1;
            if is_done {
                done += 1;
            }
        }
    }
    (done, total)
}

/// Update the statistics cookies of the document: whether a line changed
pub fn org_update_statistics(lines: &mut Lines, cfg: Option<&OrgTodoConfig>) -> bool {
    let mut changed = false;
    let mut i = 0;
    while i < n_lines(lines) {
        let l = ln(lines, i).to_vec();
        if !l.contains(&b'[') || find_cookie(&l, 0).is_none() {
            i += 1;
            continue;
        }
        let heading = heading_level(&l) > 0;
        let (done, total) = if heading {
            heading_stats(lines, i, cfg)
        } else if item_parse(&l).is_some() {
            let (done, total, _) = item_children_stats(lines, i);
            (done, total)
        } else {
            i += 1;
            continue;
        };
        let mut out = Vec::new();
        let mut from = 0;
        while let Some((s, e, pct)) = find_cookie(&l, from) {
            out.extend_from_slice(&l[from..s]);
            let cookie = if pct {
                format!("[{}%]", if total > 0 { done.wrapping_mul(100) / total } else { 0 })
            } else {
                format!("[{done}/{total}]")
            };
            out.extend_from_slice(cookie.as_bytes());
            from = e;
        }
        out.extend_from_slice(&l[from..]);
        if out != l {
            changed = true;
            let rebuilt = if heading { heading_rebuilt_with_tags(&out, cfg) } else { None };
            set_line(lines, i, rebuilt.as_deref().unwrap_or(&out));
        }
        i += 1;
    }
    changed
}
