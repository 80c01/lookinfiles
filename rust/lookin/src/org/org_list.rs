//! Org-mode plain lists (src/org/org_doc.h, "Lists and checkboxes"):
//! items, bullets, checkboxes and statistics cookies ([2/3], [66%]) on an
//! array of lines. The structure of headings is org_doc's, reached through
//! its C functions.

use super::org_doc::{org_col_to_byte, org_entry_end, org_heading_level, org_heading_parent, org_line, org_subtree_end, org_utf8_width};
use crate::glib::{self, GPtrArray, Gboolean};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;

/// OrgPos (org_doc.h)
#[repr(C)]
pub struct OrgPos {
    line: c_int,
    col: c_int, // characters
}

/// OrgSwap (org_doc.h)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct OrgSwap {
    start: c_int,
    mid: c_int,
    end: c_int,
}

/// OrgItem (org_doc.h)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct OrgItem {
    indent: c_int,         // leading whitespace characters
    bullet: [c_char; 12],  // "-", "+", "*", "1." or "1)" as written
    ordered: Gboolean,
    number: c_int,
    pub(crate) checkbox: c_char, // ' ', 'X', '-' or 0 when none
    pub(crate) content: c_int,   // byte offset of the item text
}

/// OrgHeading (org_doc.h)
#[repr(C)]
struct OrgHeading {
    level: c_int,
    keyword: *mut c_char,
    priority: c_char,
    title: *mut c_char,
    tags: *mut c_char,
}

/// OrgTodoConfig (org_doc.h): only passed through
type OrgTodoConfig = c_void;

extern "C" {
    fn org_heading_parse(line: *const c_char, cfg: *const OrgTodoConfig, h: *mut OrgHeading) -> Gboolean;
    fn org_heading_clear(h: *mut OrgHeading);
    fn org_heading_build(h: *const OrgHeading) -> *mut c_char;
    fn org_todo_is_done(cfg: *const OrgTodoConfig, word: *const c_char) -> Gboolean;
    fn g_ptr_array_insert(array: *mut GPtrArray, index: c_int, data: *mut c_void);
}

impl OrgItem {
    const NONE: OrgItem = OrgItem { indent: 0, bullet: [0; 12], ordered: 0, number: 0, checkbox: 0, content: 0 };

    fn bullet(&self) -> &[u8] {
        let n = self.bullet.iter().position(|&c| c == 0).unwrap_or(12);
        // SAFETY: c_char and u8 have the same layout
        unsafe { std::slice::from_raw_parts(self.bullet.as_ptr().cast(), n) }
    }

    /// The last character of the bullet: '.' or ')' when ordered
    fn delim(&self) -> u8 {
        self.bullet().last().copied().unwrap_or(0)
    }
}

// ---- Lines ----

fn n_lines(lines: *mut GPtrArray) -> c_int {
    // SAFETY: a lines array
    unsafe { (*lines).len as c_int }
}

/// Line i, "" when out of range; valid until the line is replaced
fn ln<'a>(lines: *mut GPtrArray, i: c_int) -> &'a [u8] {
    // SAFETY: org_line() gives a C string of the array or ""
    unsafe { CStr::from_ptr(org_line(lines, i)).to_bytes() }
}

/// Lines that hold content: a final empty line never belongs to an item
fn limit(lines: *mut GPtrArray) -> c_int {
    let n = n_lines(lines);
    if n > 1 && ln(lines, n - 1).is_empty() {
        n - 1
    } else {
        n
    }
}

fn set_line(lines: *mut GPtrArray, i: c_int, text: &[u8]) {
    set_line_ptr(lines, i, glib::strdup(text));
}

fn set_line_ptr(lines: *mut GPtrArray, i: c_int, text: *mut c_char) {
    // SAFETY: i is a line of the array, which owns its strings
    unsafe {
        let slot = (*lines).pdata.add(i as usize);
        glib::g_free(*slot);
        *slot = text.cast();
    }
}

fn insert_line(lines: *mut GPtrArray, i: c_int, text: &[u8]) {
    // SAFETY: the array takes the new string
    unsafe { g_ptr_array_insert(lines, i, glib::strdup(text).cast()) }
}

fn swap_blocks(lines: *mut GPtrArray, start: c_int, mid: c_int, end: c_int) {
    // SAFETY: [start, end) are lines of the array
    unsafe {
        let all = std::slice::from_raw_parts_mut((*lines).pdata.add(start as usize), (end - start) as usize);
        all.rotate_left((mid - start) as usize);
    }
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
    let s = glib::cstring(s);
    // SAFETY: a C string
    unsafe { org_utf8_width(s.as_ptr()) }
}

fn clamp_pos(lines: *mut GPtrArray, pos: &mut OrgPos) {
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

fn set_msg(msg: *mut *mut c_char, text: &[u8]) {
    if !msg.is_null() {
        // SAFETY: *msg is NULL or a string of GLib
        unsafe {
            glib::g_free((*msg).cast());
            *msg = glib::strdup(text);
        }
    }
}

fn heading_level(s: &[u8]) -> c_int {
    let s = glib::cstring(s);
    // SAFETY: a C string
    unsafe { org_heading_level(s.as_ptr()) }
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
            it.ordered = 1;
            it.number = p[..d].iter().fold(0i32, |n, &c| n.wrapping_mul(10).wrapping_add(i32::from(c - b'0')));
            blen = d + 1;
        }
    }
    if blen == 0 {
        return None;
    }
    for (k, &c) in p[..blen].iter().enumerate() {
        it.bullet[k] = c as c_char;
    }
    let mut q = b + blen;
    while at(line, q) == b' ' {
        q += 1;
    }
    if at(line, q) == b'[' && matches!(at(line, q + 1), b' ' | b'X' | b'x' | b'-') && at(line, q + 2) == b']' && (at(line, q + 3) == b' ' || at(line, q + 3) == 0) {
        it.checkbox = if at(line, q + 1) == b'x' { b'X' } else { at(line, q + 1) } as c_char;
        q += 3;
        while at(line, q) == b' ' {
            q += 1;
        }
    }
    it.content = q as c_int;
    Some(it)
}

fn parse_at(lines: *mut GPtrArray, i: c_int) -> Option<OrgItem> {
    item_parse(ln(lines, i))
}

/// # Safety
/// `line` NULL or a C string; `it` valid.
#[no_mangle]
pub unsafe extern "C" fn org_item_parse(line: *const c_char, it: *mut OrgItem) -> Gboolean {
    *it = OrgItem::NONE;
    if line.is_null() {
        return 0;
    }
    let line = CStr::from_ptr(line).to_bytes();
    match item_parse(line) {
        Some(parsed) => {
            *it = parsed;
            1
        }
        None => {
            (*it).indent = indent_of(line); // set before the bullet is looked at
            0
        }
    }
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

fn set_checkbox(lines: *mut GPtrArray, i: c_int, c: u8) {
    let Some(b) = checkbox_byte(ln(lines, i)) else { return };
    let mut l = ln(lines, i).to_vec();
    l[b + 1] = c;
    set_line(lines, i, &l);
}

fn item_end(lines: *mut GPtrArray, i: c_int) -> c_int {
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
///
/// # Safety
/// `lines` a lines array.
#[no_mangle]
pub unsafe extern "C" fn org_item_end(lines: *mut GPtrArray, i: c_int) -> c_int {
    item_end(lines, i)
}

fn item_at(lines: *mut GPtrArray, line: c_int) -> c_int {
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
///
/// # Safety
/// `lines` a lines array.
#[no_mangle]
pub unsafe extern "C" fn org_item_at(lines: *mut GPtrArray, line: c_int) -> c_int {
    item_at(lines, line)
}

fn item_parent(lines: *mut GPtrArray, i: c_int) -> c_int {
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

/// # Safety
/// `lines` a lines array.
#[no_mangle]
pub unsafe extern "C" fn org_item_parent(lines: *mut GPtrArray, i: c_int) -> c_int {
    item_parent(lines, i)
}

fn item_prev_sibling(lines: *mut GPtrArray, i: c_int) -> c_int {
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

fn item_next_sibling(lines: *mut GPtrArray, i: c_int) -> c_int {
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

fn item_first_sibling(lines: *mut GPtrArray, mut i: c_int) -> c_int {
    loop {
        let p = item_prev_sibling(lines, i);
        if p < 0 {
            return i;
        }
        i = p;
    }
}

/// Replace the bullet of item line i with bullet; keep the cursor in place
fn set_bullet(lines: *mut GPtrArray, pos: Option<&mut OrgPos>, i: c_int, bullet: &[u8]) {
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

fn renumber_list(lines: *mut GPtrArray, i: c_int) {
    if parse_at(lines, i).is_none() {
        return;
    }
    let mut j = item_first_sibling(lines, i);
    if !parse_at(lines, j).is_some_and(|it| it.ordered != 0) {
        return;
    }
    let mut n = 1;
    while j >= 0 {
        let Some(it) = parse_at(lines, j).filter(|it| it.ordered != 0) else { break };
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
///
/// # Safety
/// `lines` a lines array.
#[no_mangle]
pub unsafe extern "C" fn org_renumber_list(lines: *mut GPtrArray, i: c_int) {
    renumber_list(lines, i);
}

/// # Safety
/// `lines` a lines array; `pos` a position.
#[no_mangle]
pub unsafe extern "C" fn org_insert_item(lines: *mut GPtrArray, pos: *mut OrgPos, checkbox: Gboolean) -> Gboolean {
    let pos = &mut *pos;
    let i = item_at(lines, pos.line);
    if i < 0 {
        return 0;
    }
    let l = ln(lines, i).to_vec();
    let it = item_parse(&l).unwrap_or(OrgItem::NONE);
    let mut bullet = if it.ordered != 0 { it.number.wrapping_add(1).to_string().into_bytes() } else { it.bullet().to_vec() };
    if it.ordered != 0 {
        bullet.push(it.delim());
    }
    let ib = indent_bytes(&l);
    let mut prefix = l[..ib].to_vec();
    prefix.extend_from_slice(&bullet);
    prefix.push(b' ');
    if checkbox != 0 || it.checkbox != 0 {
        prefix.extend_from_slice(b"[ ] ");
    }
    let lc = glib::cstring(&l);
    let col_b = org_col_to_byte(lc.as_ptr(), pos.col) as usize;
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
    1
}

/// Shift lines [from, to) by delta columns (negative removes leading spaces)
fn shift_lines(lines: *mut GPtrArray, from: c_int, to: c_int, delta: c_int) {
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

/// # Safety
/// `lines` a lines array; `pos` a position; `msg` NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn org_indent_item(lines: *mut GPtrArray, pos: *mut OrgPos, dir: c_int, msg: *mut *mut c_char) -> Gboolean {
    let pos = &mut *pos;
    let i = item_at(lines, pos.line);
    if i < 0 {
        return 0;
    }
    let ind = indent_of(ln(lines, i));
    let e = item_end(lines, i);
    let (target, other);
    if dir > 0 {
        other = item_prev_sibling(lines, i);
        if other < 0 {
            set_msg(msg, b"Cannot indent the first item of a list");
            return 0;
        }
        let p = parse_at(lines, other).unwrap_or(OrgItem::NONE);
        target = p.indent + p.bullet().len() as c_int + 1;
    } else {
        other = item_parent(lines, i);
        if other < 0 {
            set_msg(msg, b"Cannot outdent beyond margin");
            return 0;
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
    1
}

/// # Safety
/// `lines` a lines array; `pos` a position; `swap`, `msg` NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn org_move_item(lines: *mut GPtrArray, pos: *mut OrgPos, dir: c_int, swap: *mut OrgSwap, msg: *mut *mut c_char) -> Gboolean {
    let pos = &mut *pos;
    let i = item_at(lines, pos.line);
    if i < 0 {
        return 0;
    }
    let sw;
    if dir < 0 {
        let p = item_prev_sibling(lines, i);
        if p < 0 {
            set_msg(msg, b"Cannot move this item further up");
            return 0;
        }
        sw = OrgSwap { start: p, mid: i, end: item_end(lines, i) };
        pos.line -= i - p;
    } else {
        let n = item_next_sibling(lines, i);
        if n < 0 {
            set_msg(msg, b"Cannot move this item further down");
            return 0;
        }
        let e2 = item_end(lines, n);
        sw = OrgSwap { start: i, mid: n, end: e2 };
        pos.line += e2 - n;
    }
    swap_blocks(lines, sw.start, sw.mid, sw.end);
    if !swap.is_null() {
        *swap = sw;
    }
    renumber_list(lines, sw.start);
    1
}

fn cycle_bullet(lines: *mut GPtrArray, pos: &mut OrgPos, dir: c_int) -> bool {
    const BULLETS: [&[u8]; 5] = [b"-", b"+", b"*", b"1.", b"1)"];
    let n = BULLETS.len() as c_int;
    let i = item_at(lines, pos.line);
    if i < 0 {
        return false;
    }
    let it = parse_at(lines, i).unwrap_or(OrgItem::NONE);
    let cur = if it.ordered != 0 {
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
///
/// # Safety
/// `lines` a lines array; `pos` a position.
#[no_mangle]
pub unsafe extern "C" fn org_cycle_bullet(lines: *mut GPtrArray, pos: *mut OrgPos, dir: c_int) -> Gboolean {
    cycle_bullet(lines, &mut *pos, dir) as Gboolean
}

/// Turn a plain line into "- " item, or cycle an item's bullet
///
/// # Safety
/// `lines` a lines array; `pos` a position.
#[no_mangle]
pub unsafe extern "C" fn org_ctrl_c_minus(lines: *mut GPtrArray, pos: *mut OrgPos) -> Gboolean {
    let pos = &mut *pos;
    if item_at(lines, pos.line) == pos.line {
        return cycle_bullet(lines, pos, 1) as Gboolean;
    }
    let l = ln(lines, pos.line);
    if is_blank(l) || heading_level(l) > 0 {
        return 0;
    }
    let b = indent_bytes(l);
    let mut text = l[..b].to_vec();
    text.extend_from_slice(b"- ");
    text.extend_from_slice(&l[b..]);
    set_line(lines, pos.line, &text);
    if pos.col >= b as c_int {
        pos.col += 2;
    }
    1
}

/// Direct sub-items of item i (their indent is the first sub-item's):
/// (done, total, partial) of their checkboxes
fn item_children_stats(lines: *mut GPtrArray, i: c_int) -> (c_int, c_int, c_int) {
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
        if c.checkbox == b'X' as c_char {
            done += 1;
        }
        if c.checkbox == b'-' as c_char {
            partial += 1;
        }
    }
    (done, total, partial)
}

/// Toggle the checkbox of the item on the cursor line (sub-items follow,
/// parents become [-] / [X])
///
/// # Safety
/// `lines` a lines array; `pos` a position; `msg` NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn org_toggle_checkbox(lines: *mut GPtrArray, pos: *mut OrgPos, msg: *mut *mut c_char) -> Gboolean {
    let i = item_at(lines, (*pos).line);
    let it = if i < 0 { None } else { parse_at(lines, i) };
    let Some(it) = it.filter(|it| it.checkbox != 0) else {
        set_msg(msg, b"No checkbox here");
        return 0;
    };
    let c = if it.checkbox == b'X' as c_char { b' ' } else { b'X' };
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
        set_checkbox(lines, p, if done == total { b'X' } else if done == 0 && partial == 0 { b' ' } else { b'-' });
        p = item_parent(lines, p);
    }
    1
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
unsafe fn heading_stats(lines: *mut GPtrArray, h: c_int, cfg: *const OrgTodoConfig) -> (c_int, c_int) {
    let ee = org_entry_end(lines, h);
    let boxes = |j: c_int| parse_at(lines, j).filter(|it| it.checkbox != 0);
    if let Some(min_ind) = (h + 1..ee).filter_map(boxes).map(|it| it.indent).min() {
        let at_min: Vec<OrgItem> = (h + 1..ee).filter_map(boxes).filter(|it| it.indent == min_ind).collect();
        let done = at_min.iter().filter(|it| it.checkbox == b'X' as c_char).count();
        return (done as c_int, at_min.len() as c_int);
    }
    let (mut done, mut total) = (0, 0);
    let se = org_subtree_end(lines, h);
    for j in h + 1..se {
        if heading_level(ln(lines, j)) == 0 || org_heading_parent(lines, j) != h {
            continue;
        }
        let mut c = OrgHeading { level: 0, keyword: null_mut(), priority: 0, title: null_mut(), tags: null_mut() };
        org_heading_parse(org_line(lines, j), cfg, &mut c);
        if !c.keyword.is_null() {
            total += 1;
            if org_todo_is_done(cfg, c.keyword) != 0 {
                done += 1;
            }
        }
        org_heading_clear(&mut c);
    }
    (done, total)
}

/// Update the statistics cookies of the document: whether a line changed
///
/// # Safety
/// `lines` a lines array; `cfg` the TODO keywords.
#[no_mangle]
pub unsafe extern "C" fn org_update_statistics(lines: *mut GPtrArray, cfg: *const OrgTodoConfig) -> Gboolean {
    let mut changed = false;
    let mut i = 0;
    while i < n_lines(lines) {
        let l = ln(lines, i);
        if !l.contains(&b'[') || find_cookie(l, 0).is_none() {
            i += 1;
            continue;
        }
        let heading = heading_level(l) > 0;
        let (done, total) = if heading {
            heading_stats(lines, i, cfg)
        } else if item_parse(l).is_some() {
            let (done, total, _) = item_children_stats(lines, i);
            (done, total)
        } else {
            i += 1;
            continue;
        };
        let mut out = Vec::new();
        let mut from = 0;
        while let Some((s, e, pct)) = find_cookie(l, from) {
            out.extend_from_slice(&l[from..s]);
            let cookie = if pct { format!("[{}%]", if total > 0 { done.wrapping_mul(100) / total } else { 0 }) } else { format!("[{done}/{total}]") };
            out.extend_from_slice(cookie.as_bytes());
            from = e;
        }
        out.extend_from_slice(&l[from..]);
        if out != l {
            changed = true;
            let mut rebuilt = null_mut();
            if heading {
                let mut hd = OrgHeading { level: 0, keyword: null_mut(), priority: 0, title: null_mut(), tags: null_mut() };
                let text = glib::cstring(&out);
                org_heading_parse(text.as_ptr(), cfg, &mut hd);
                if !hd.tags.is_null() {
                    rebuilt = org_heading_build(&hd);
                }
                org_heading_clear(&mut hd);
            }
            if rebuilt.is_null() {
                set_line(lines, i, &out);
            } else {
                set_line_ptr(lines, i, rebuilt);
            }
        }
        i += 1;
    }
    changed as Gboolean
}
