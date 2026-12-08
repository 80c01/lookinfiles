//! Vim motions and text objects on GtkTextIter (src/vim/vim_motion.h)

use super::vim_text::{at_line, end_of, start_of, It};
use crate::glib::Gboolean;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use std::ffi::c_int;

/// Character class for word motions: 0 blank, 1 punctuation, 2 keyword
pub fn char_class(c: u32, big: bool) -> c_int {
    if c == b' ' as u32 || c == b'\t' as u32 || c == 0 || c == b'\n' as u32 || c == b'\r' as u32 || c == 0xA0 {
        return 0;
    }
    if big {
        return 2;
    }
    // SAFETY: plain Unicode tests
    unsafe {
        if c == b'_' as u32 || glib::g_unichar_isalnum(c) != 0 {
            return 2;
        }
        if c >= 0x100 && glib::g_unichar_ispunct(c) == 0 && glib::g_unichar_isspace(c) == 0 {
            return 2;
        }
    }
    1
}

#[no_mangle]
pub extern "C" fn vim_char_class(c: u32, big: Gboolean) -> c_int {
    char_class(c, big != 0)
}

pub(super) fn is_blank(c: u32) -> bool {
    c == b' ' as u32 || c == b'\t' as u32 || c == 0xA0
}

/// On a newline character (not the buffer end)
pub(super) fn on_newline(it: &It) -> bool {
    it.ends_line() && !it.is_end()
}

fn on_empty_line(it: &It) -> bool {
    it.starts_line() && it.ends_line()
}

fn char_width(c: u32, vcol: c_int, tabstop: c_int) -> c_int {
    if c == b'\t' as u32 {
        return tabstop - (vcol % tabstop);
    }
    // SAFETY: a plain Unicode test
    if unsafe { glib::g_unichar_iswide(c) } != 0 {
        2
    } else {
        1
    }
}

/// Virtual (screen) column of iter, tabs expanded with tabstop
pub fn vcol(iter: &It, mut tabstop: c_int) -> c_int {
    if tabstop <= 0 {
        tabstop = 8;
    }
    let mut p = *iter;
    p.set_line_off(0);
    let mut v = 0;
    while p.cmp(iter) < 0 {
        v += char_width(p.ch(), v, tabstop);
        p.fwd();
    }
    v
}

/// Virtual column just after the character at iter
pub fn vcol_end(iter: &It, mut tabstop: c_int) -> c_int {
    if tabstop <= 0 {
        tabstop = 8;
    }
    let v = vcol(iter, tabstop);
    if iter.ends_line() {
        return v + 1;
    }
    v + char_width(iter.ch(), v, tabstop)
}

/// Move iter on its line to the character covering vcol (or the line end)
pub fn set_vcol(iter: &mut It, vc: c_int, mut tabstop: c_int) {
    if tabstop <= 0 {
        tabstop = 8;
    }
    iter.set_line_off(0);
    let mut v = 0;
    while !iter.ends_line() {
        let w = char_width(iter.ch(), v, tabstop);
        if v + w > vc {
            break;
        }
        v += w;
        iter.fwd();
    }
}

/// To the newline of the line (buffer end on the last line)
pub fn line_end(iter: &mut It) {
    if !iter.ends_line() {
        iter.fwd_to_line_end();
    }
}

/// To the first non-blank character of the line (its end when blank)
pub fn first_nonblank(iter: &mut It) {
    iter.set_line_off(0);
    while !iter.ends_line() && is_blank(iter.ch()) {
        iter.fwd();
    }
}

/// Normal-mode position: back from the line end onto the last character
pub fn clamp_normal(iter: &mut It) {
    if iter.ends_line() && !iter.starts_line() {
        iter.back();
    }
}

/// # Safety
/// `buf` is a GtkTextBuffer.
pub unsafe fn line_is_empty(buf: *mut gtk::GtkTextBuffer, line: c_int) -> bool {
    at_line(buf, line).ends_line()
}

/// Only spaces / tabs
///
/// # Safety
/// `buf` is a GtkTextBuffer.
pub unsafe fn line_is_blank(buf: *mut gtk::GtkTextBuffer, line: c_int) -> bool {
    let mut it = at_line(buf, line);
    first_nonblank(&mut it);
    it.ends_line()
}

/// Width of the leading whitespace of a line, in columns
///
/// # Safety
/// `buf` is a GtkTextBuffer.
pub unsafe fn line_indent(buf: *mut gtk::GtkTextBuffer, line: c_int, tabstop: c_int) -> c_int {
    let mut it = at_line(buf, line);
    first_nonblank(&mut it);
    vcol(&it, tabstop)
}

/// Run f on a copy of the C iterator, written back
unsafe fn with_iter<R>(iter: *mut gtk::GtkTextIter, f: impl FnOnce(&mut It) -> R) -> R {
    let mut it = It::of(iter);
    let r = f(&mut it);
    *iter = it.0;
    r
}

/// # Safety
/// `iter` is a GtkTextIter (every exported function of this module).
#[no_mangle]
pub unsafe extern "C" fn vim_iter_vcol(iter: *const gtk::GtkTextIter, tabstop: c_int) -> c_int {
    vcol(&It::of(iter), tabstop)
}

#[no_mangle]
pub unsafe extern "C" fn vim_iter_set_vcol(iter: *mut gtk::GtkTextIter, vc: c_int, tabstop: c_int) {
    with_iter(iter, |it| set_vcol(it, vc, tabstop))
}

#[no_mangle]
pub unsafe extern "C" fn vim_iter_vcol_end(iter: *const gtk::GtkTextIter, tabstop: c_int) -> c_int {
    vcol_end(&It::of(iter), tabstop)
}

#[no_mangle]
pub unsafe extern "C" fn vim_iter_line_start(iter: *mut gtk::GtkTextIter) {
    gtk::gtk_text_iter_set_line_offset(iter, 0);
}

#[no_mangle]
pub unsafe extern "C" fn vim_iter_line_end(iter: *mut gtk::GtkTextIter) {
    with_iter(iter, line_end)
}

#[no_mangle]
pub unsafe extern "C" fn vim_iter_first_nonblank(iter: *mut gtk::GtkTextIter) {
    with_iter(iter, first_nonblank)
}

#[no_mangle]
pub unsafe extern "C" fn vim_iter_clamp_normal(iter: *mut gtk::GtkTextIter) {
    with_iter(iter, clamp_normal)
}

#[no_mangle]
pub unsafe extern "C" fn vim_iter_at_line_end(iter: *const gtk::GtkTextIter) -> Gboolean {
    gtk::gtk_text_iter_ends_line(iter)
}

/// # Safety
/// `buf` is a GtkTextBuffer.
#[no_mangle]
pub unsafe extern "C" fn vim_line_is_empty(buf: *mut gtk::GtkTextBuffer, line: c_int) -> Gboolean {
    line_is_empty(buf, line) as Gboolean
}

/// # Safety
/// `buf` is a GtkTextBuffer.
#[no_mangle]
pub unsafe extern "C" fn vim_line_is_blank(buf: *mut gtk::GtkTextBuffer, line: c_int) -> Gboolean {
    line_is_blank(buf, line) as Gboolean
}

/// # Safety
/// `buf` is a GtkTextBuffer.
#[no_mangle]
pub unsafe extern "C" fn vim_line_indent(buf: *mut gtk::GtkTextBuffer, line: c_int, tabstop: c_int) -> c_int {
    line_indent(buf, line, tabstop)
}

// ---------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------

pub(super) fn cls_at(it: &It, big: bool) -> c_int {
    if it.ends_line() {
        return 0;
    }
    char_class(it.ch(), big)
}

/// w W (for_operator: dw / cw stop at the end of the line)
pub fn word_forward(iter: &mut It, mut count: c_int, big: bool, for_operator: bool) -> bool {
    let mut moved = false;
    if count < 1 {
        count = 1;
    }
    for i in 0..count {
        let before = *iter;
        if iter.is_end() {
            break;
        }
        let start_line = iter.line();
        let sc = cls_at(iter, big);
        if sc != 0 {
            while !iter.ends_line() && cls_at(iter, big) == sc {
                iter.fwd();
            }
        }
        let last = i == count - 1;
        while !iter.is_end() {
            if iter.ends_line() {
                if for_operator && last && iter.line() == start_line && !iter.same(&before) {
                    break; // dw on the last word of a line keeps the newline
                }
                iter.fwd();
                if on_empty_line(iter) {
                    break;
                }
                continue;
            }
            if is_blank(iter.ch()) {
                iter.fwd();
                continue;
            }
            break;
        }
        if iter.same(&before) {
            break;
        }
        moved = true;
    }
    moved
}

/// e E
pub fn word_end(iter: &mut It, mut count: c_int, big: bool) -> bool {
    let mut moved = false;
    if count < 1 {
        count = 1;
    }
    for _ in 0..count {
        let mut p = *iter;
        p.fwd();
        while !p.is_end() && (p.ends_line() || is_blank(p.ch())) {
            p.fwd();
        }
        if p.is_end() {
            break;
        }
        let sc = cls_at(&p, big);
        loop {
            let mut next = p;
            next.fwd();
            if next.ends_line() || cls_at(&next, big) != sc {
                break;
            }
            p = next;
        }
        *iter = p;
        moved = true;
    }
    moved
}

/// b B
pub fn word_backward(iter: &mut It, mut count: c_int, big: bool) -> bool {
    let mut moved = false;
    if count < 1 {
        count = 1;
    }
    for _ in 0..count {
        let mut p = *iter;
        if !p.back() {
            break;
        }
        let mut stop_empty = false;
        loop {
            if on_newline(&p) {
                if p.starts_line() {
                    stop_empty = true;
                    break;
                }
                if !p.back() {
                    break;
                }
                continue;
            }
            if is_blank(p.ch()) {
                if !p.back() {
                    break;
                }
                continue;
            }
            break;
        }
        if !stop_empty {
            let sc = cls_at(&p, big);
            loop {
                let mut prev = p;
                if !prev.back() {
                    break;
                }
                if prev.ends_line() || cls_at(&prev, big) != sc {
                    break;
                }
                p = prev;
            }
        }
        *iter = p;
        moved = true;
    }
    moved
}

/// ge gE
pub fn word_end_backward(iter: &mut It, mut count: c_int, big: bool) -> bool {
    let mut moved = false;
    if count < 1 {
        count = 1;
    }
    for _ in 0..count {
        let mut p = *iter;
        let sc = cls_at(&p, big);
        let mut ok = true;
        if sc != 0 {
            loop {
                if !p.back() {
                    ok = false;
                    break;
                }
                if p.ends_line() || cls_at(&p, big) != sc {
                    break;
                }
            }
        } else if !p.back() {
            ok = false;
        }
        if !ok {
            break;
        }
        loop {
            if on_newline(&p) {
                if p.starts_line() {
                    break;
                }
                if !p.back() {
                    break;
                }
                continue;
            }
            if is_blank(p.ch()) {
                if !p.back() {
                    break;
                }
                continue;
            }
            break;
        }
        *iter = p;
        moved = true;
    }
    moved
}

#[no_mangle]
pub unsafe extern "C" fn vim_motion_word_forward(iter: *mut gtk::GtkTextIter, count: c_int, big: Gboolean, for_operator: Gboolean) -> Gboolean {
    with_iter(iter, |it| word_forward(it, count, big != 0, for_operator != 0)) as Gboolean
}

#[no_mangle]
pub unsafe extern "C" fn vim_motion_word_end(iter: *mut gtk::GtkTextIter, count: c_int, big: Gboolean) -> Gboolean {
    with_iter(iter, |it| word_end(it, count, big != 0)) as Gboolean
}

#[no_mangle]
pub unsafe extern "C" fn vim_motion_word_backward(iter: *mut gtk::GtkTextIter, count: c_int, big: Gboolean) -> Gboolean {
    with_iter(iter, |it| word_backward(it, count, big != 0)) as Gboolean
}

#[no_mangle]
pub unsafe extern "C" fn vim_motion_word_end_backward(iter: *mut gtk::GtkTextIter, count: c_int, big: Gboolean) -> Gboolean {
    with_iter(iter, |it| word_end_backward(it, count, big != 0)) as Gboolean
}

// ---------------------------------------------------------------------------
// Characters, brackets, paragraphs, sentences
// ---------------------------------------------------------------------------

/// f F t T on the current line
pub fn find_char(iter: &mut It, c: u32, mut count: c_int, forward: bool, till: bool, skip_adjacent: bool) -> bool {
    if count < 1 {
        count = 1;
    }
    let mut p = *iter;
    if till && skip_adjacent {
        let mut q = p;
        let ok = if forward {
            q.fwd();
            !q.ends_line()
        } else {
            !q.starts_line() && q.back()
        };
        if ok && q.ch() == c {
            p = q;
        }
    }
    for _ in 0..count {
        loop {
            if forward {
                if p.ends_line() {
                    return false;
                }
                p.fwd();
                if p.ends_line() {
                    return false;
                }
            } else {
                if p.starts_line() {
                    return false;
                }
                p.back();
            }
            if p.ch() == c {
                break;
            }
        }
    }
    if till {
        if forward {
            p.back();
        } else {
            p.fwd();
        }
    }
    *iter = p;
    true
}

#[no_mangle]
pub unsafe extern "C" fn vim_motion_find_char(
    iter: *mut gtk::GtkTextIter,
    c: u32,
    count: c_int,
    forward: Gboolean,
    till: Gboolean,
    skip_adjacent: Gboolean,
) -> Gboolean {
    with_iter(iter, |it| find_char(it, c, count, forward != 0, till != 0, skip_adjacent != 0)) as Gboolean
}

/// The partner of a bracket and whether it opens
fn bracket_partner(c: u32) -> Option<(u32, bool)> {
    Some(match char::from_u32(c)? {
        '(' => (')' as u32, true),
        '[' => (']' as u32, true),
        '{' => ('}' as u32, true),
        ')' => ('(' as u32, false),
        ']' => ('[' as u32, false),
        '}' => ('{' as u32, false),
        _ => return None,
    })
}

/// From p on c, find its partner (nested pairs skipped)
pub(super) fn find_partner(p: &mut It, c: u32, partner: u32, forward: bool) -> bool {
    let mut depth = 0;
    let mut q = *p;
    loop {
        let ok = if forward { q.fwd() } else { q.back() };
        if !ok || q.is_end() {
            return false;
        }
        let ch = q.ch();
        if ch == c {
            depth += 1;
        } else if ch == partner {
            if depth == 0 {
                *p = q;
                return true;
            }
            depth -= 1;
        }
    }
}

/// % : jump to the matching bracket
pub fn match_pair(iter: &mut It) -> bool {
    let mut p = *iter;
    let mut found = None;
    while !p.ends_line() {
        found = bracket_partner(p.ch());
        if found.is_some() {
            break;
        }
        p.fwd();
    }
    let Some((partner, is_open)) = found else { return false };
    let c = p.ch();
    if !find_partner(&mut p, c, partner, is_open) {
        return false;
    }
    *iter = p;
    true
}

#[no_mangle]
pub unsafe extern "C" fn vim_motion_match_pair(iter: *mut gtk::GtkTextIter) -> Gboolean {
    with_iter(iter, match_pair) as Gboolean
}

/// [( [{ ]) ]} : the count-th unmatched open / close bracket
pub fn unmatched(iter: &mut It, bracket: u32, mut count: c_int) -> bool {
    let Some((partner, is_open)) = bracket_partner(bracket) else { return false };
    if count < 1 {
        count = 1;
    }
    let mut p = *iter;
    for i in 0..count {
        // An open bracket is searched backward, a close one forward
        if !find_partner(&mut p, partner, bracket, !is_open) {
            if i > 0 {
                *iter = p;
                return true;
            }
            return false;
        }
    }
    *iter = p;
    true
}

#[no_mangle]
pub unsafe extern "C" fn vim_motion_unmatched(iter: *mut gtk::GtkTextIter, bracket: u32, count: c_int) -> Gboolean {
    with_iter(iter, |it| unmatched(it, bracket, count)) as Gboolean
}

/// { } : previous / next empty line
pub fn paragraph(iter: &mut It, mut count: c_int, forward: bool) -> bool {
    let buf = iter.buffer();
    // SAFETY: the iterator's buffer
    unsafe {
        let last = gtk::gtk_text_buffer_get_line_count(buf) - 1;
        let mut line = iter.line();
        if count < 1 {
            count = 1;
        }
        let mut to_edge = false;
        for _ in 0..count {
            if forward {
                while line < last && line_is_empty(buf, line) {
                    line += 1;
                }
                while line < last && !line_is_empty(buf, line) {
                    line += 1;
                }
                if line >= last && !line_is_empty(buf, last) {
                    to_edge = true;
                    break;
                }
            } else {
                while line > 0 && line_is_empty(buf, line) {
                    line -= 1;
                }
                while line > 0 && !line_is_empty(buf, line) {
                    line -= 1;
                }
                if line == 0 {
                    to_edge = true;
                    break;
                }
            }
        }
        let p = if to_edge {
            if forward {
                end_of(buf)
            } else {
                start_of(buf)
            }
        } else {
            at_line(buf, line)
        };
        if p.same(iter) {
            return false;
        }
        *iter = p;
    }
    true
}

#[no_mangle]
pub unsafe extern "C" fn vim_motion_paragraph(iter: *mut gtk::GtkTextIter, count: c_int, forward: Gboolean) -> Gboolean {
    with_iter(iter, |it| paragraph(it, count, forward != 0)) as Gboolean
}

fn is_sentence_end_char(c: u32) -> bool {
    c == b'.' as u32 || c == b'!' as u32 || c == b'?' as u32
}

fn is_closing_char(c: u32) -> bool {
    c == b')' as u32 || c == b']' as u32 || c == b'"' as u32 || c == b'\'' as u32
}

/// Does a sentence start at p?
pub(super) fn sentence_starts_at(p: &It) -> bool {
    if p.is_start() {
        return true;
    }
    if on_empty_line(p) {
        return true;
    }
    let c = p.ch();
    if p.is_end() || is_blank(c) || on_newline(p) {
        return false;
    }
    let mut q = *p;
    let mut saw_space = false;
    let mut saw_empty_line = false;
    while q.back() {
        if on_newline(&q) {
            saw_space = true;
            if q.starts_line() {
                saw_empty_line = true;
            }
            continue;
        }
        if is_blank(q.ch()) {
            saw_space = true;
            continue;
        }
        break;
    }
    if saw_empty_line {
        return true;
    }
    if !saw_space {
        return false;
    }
    if q.is_start() && is_blank(q.ch()) {
        return true;
    }
    while is_closing_char(q.ch()) {
        if !q.back() {
            return false;
        }
    }
    is_sentence_end_char(q.ch())
}

/// ( ) : previous / next sentence start
pub fn sentence(iter: &mut It, mut count: c_int, forward: bool) -> bool {
    if count < 1 {
        count = 1;
    }
    let mut p = *iter;
    let mut moved = false;
    for _ in 0..count {
        let mut q = p;
        let mut found = false;
        if forward {
            while q.fwd() {
                if sentence_starts_at(&q) {
                    found = true;
                    break;
                }
            }
            if !found {
                q.fwd_to_end();
                found = !q.same(&p);
            }
        } else {
            while q.back() {
                if sentence_starts_at(&q) {
                    found = true;
                    break;
                }
            }
            if !found && !q.same(&p) {
                found = true;
            }
        }
        if !found {
            break;
        }
        p = q;
        moved = true;
    }
    if moved {
        *iter = p;
    }
    moved
}

#[no_mangle]
pub unsafe extern "C" fn vim_motion_sentence(iter: *mut gtk::GtkTextIter, count: c_int, forward: Gboolean) -> Gboolean {
    with_iter(iter, |it| sentence(it, count, forward != 0)) as Gboolean
}

