//! Vim engine: command line, search, Ex ranges, :substitute and :global
//! (vim_engine_ex.c; the other Ex commands are in vim_engine_ex_cmds.rs)

use super::vim_engine::*;
use gtk4::prelude::*;
use std::cell::RefCell;
use super::vim_engine_ex_cmds::ex_line;
use super::vim_engine_visual::update_visual;
use super::vim_ex::{split_pattern, Addr, Cmd, COMMAND_NAMES};
use super::vim_ex::{ADDR_CURRENT, ADDR_LAST, ADDR_MARK, ADDR_NONE, ADDR_NUMBER, ADDR_SEARCH_FWD, ADDR_SEARCH_NEXT};
use super::vim_keys::{KEY_CR, KEY_ESC};
use super::vim_motion::{char_class, line_end};
use super::vim_regex::{compile as regex_compile, count as regex_count, expand, is_match, search as regex_search, tag_matches};
use super::vim_text::{gstring, push_char, It};
use crate::glib::{atoi, cstr, strdup, utf8_strlen, until_nul};
use crate::vim_cat;
use gtk4::glib::{Regex, RegexMatchFlags};
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;

// ---------------------------------------------------------------------------
// Search
// ---------------------------------------------------------------------------

/// # Safety (every function)
/// `e` is a live engine.
pub fn compile(e: &VimEngine, pattern: &[u8], quiet: bool) -> Option<Regex> {
    let re = regex_compile(pattern, e.opt.get().ignorecase != 0, e.opt.get().smartcase != 0);
    if re.is_none() && !quiet {
        message(e, true, &vim_cat!(b"E486: Invalid pattern: ", pattern));
    }
    re
}

/// The count-th match of pattern from `from` (None: not found)
pub fn search(e: &VimEngine, pattern: &[u8], forward: bool, count: c_int, from: &It, quiet: bool) -> Option<It> {
    let re = compile(e, pattern, quiet)?;
    let mut pos = *from;
    let mut any_wrap = false;
    for _ in 0..count.max(1) {
        let mut wrapped = false;
        let Some((ms, _)) = regex_search(&gbuf(e), &re, &pos, forward, e.opt.get().wrapscan != 0, &mut wrapped) else {
            if !quiet {
                if e.opt.get().wrapscan != 0 {
                    message(e, true, &vim_cat!(b"E486: Pattern not found: ", pattern));
                } else {
                    let msg = vim_cat!(
                        if forward { b"E385".as_slice() } else { b"E384" },
                        b": Search hit ",
                        if forward { b"BOTTOM".as_slice() } else { b"TOP" },
                        b" without match for: ",
                        pattern
                    );
                    message(e, true, &msg);
                }
            }
            return None;
        };
        any_wrap = any_wrap || wrapped;
        pos = ms;
    }
    if !quiet {
        let (total, index) = regex_count(&gbuf(e), &re, Some(&pos));
        let counts = vim_cat!(b"  [", index.to_string(), b"/", total.to_string(), b"]");
        if any_wrap {
            let msg = vim_cat!(
                b"search hit ",
                if forward { b"BOTTOM".as_slice() } else { b"TOP" },
                b", continuing at ",
                if forward { b"TOP".as_slice() } else { b"BOTTOM" },
                counts
            );
            message(e, false, &msg);
        } else {
            message(e, false, &vim_cat!(if forward { b"/" } else { b"?" }, pattern, counts));
        }
    }
    drop(re);
    e.hl_active.set(true);
    highlight_search(e);
    Some(pos)
}

pub fn highlight_search(e: &VimEngine) {
    let last = e.last_pat.borrow().clone();
    let pat = match &last {
        Some(z) if e.hl_active.get() && e.opt.get().hlsearch != 0 => z.b().to_vec(),
        _ => {
            remove_tag_everywhere(e, &e.tag_search);
            return;
        }
    };
    let re = compile(e, &pat, true);
    tag_matches(gbuf(e), re.as_ref(), &e.tag_search, 20000);
    e.buffer_dirty.set(false);
}

pub fn word_under_cursor(e: &VimEngine) -> Option<(It, It)> {
    let p = cursor(e);
    let mut want = 2;
    let mut q = p;
    while !q.ends_line() && char_class(q.ch(), false) != 2 {
        q.fwd();
    }
    if q.ends_line() {
        // No keyword: the non-blank text under or after the cursor
        q = p;
        while !q.ends_line() && char_class(q.ch(), false) == 0 {
            q.fwd();
        }
        if q.ends_line() {
            return None;
        }
        want = 1;
    }
    let mut ws = q;
    while !ws.starts_line() {
        let mut prev = ws;
        prev.back();
        if char_class(prev.ch(), false) != want {
            break;
        }
        ws = prev;
    }
    let mut we = q;
    while !we.ends_line() && char_class(we.ch(), false) == want {
        we.fwd();
    }
    Some((ws, we))
}

// ---------------------------------------------------------------------------
// Command line
// ---------------------------------------------------------------------------

fn history(e: &VimEngine, prompt: u32) -> &RefCell<Vec<Vec<u8>>> {
    if prompt == b':' as u32 {
        &e.hist_cmd
    } else {
        &e.hist_search
    }
}

pub fn history_add(e: &VimEngine, prompt: u32, text: &[u8]) {
    let text = crate::glib::until_nul(text);
    if text.is_empty() {
        return;
    }
    let mut h = history(e, prompt).borrow_mut();
    if let Some(i) = h.iter().position(|x| x == text) {
        h.remove(i);
    }
    h.push(text.to_vec());
    if h.len() > 200 {
        h.remove(0);
    }
}

pub fn cmdline_open(e: &VimEngine, prompt: u32, text: Option<&[u8]>) {
    let text = crate::glib::until_nul(text.unwrap_or_default()).to_vec();
    let cur = cursor(e);
    e.cl_prompt.set(prompt);
    e.cl_return_mode.set(if e.mode.get() == MODE_CMDLINE { MODE_NORMAL } else { e.mode.get() });
    e.cl_origin.set(cur.off());
    e.hist_pos.set(history(e, prompt).borrow().len() as c_int);
    *e.cl_prefill.borrow_mut() = Some(text.clone());
    e.mode.set(MODE_CMDLINE);
    match e.host.get().cmdline_open {
        Some(f) if e.replaying.get() <= 0 => {
            e.cl_internal.set(false);
            let t = crate::glib::cstring(&text);
            // SAFETY: the host's callback with its data and a C string
            unsafe { f(e.hd.get(), prompt, t.as_ptr()) };
        }
        _ => {
            e.cl_internal.set(true);
            *e.cl_text.borrow_mut() = text;
        }
    }
    state_changed(e);
}

fn clear_incsearch(e: &VimEngine) {
    remove_tag_everywhere(e, &e.tag_incsearch);
}

fn close_cmdline(e: &VimEngine) {
    e.cl_prompt.set(0);
    e.mode.set(e.cl_return_mode.get());
    clear_incsearch(e);
}

fn restore_origin(e: &VimEngine) {
    let it = iter_at(e, e.cl_origin.get());
    place_cursor(e, &it);
}

fn record_cmdline(e: &VimEngine, text: &[u8], end_key: u32) {
    if e.rec_reg.get() == 0 || e.replaying.get() > 0 || e.cl_internal.get() {
        return;
    }
    let mut typed = text;
    let prefill = e.cl_prefill.borrow().clone();
    if let Some(pre) = &prefill {
        if text.starts_with(pre) {
            typed = &text[pre.len()..];
        }
    }
    let typed = typed.to_vec();
    e.rec.borrow_mut().extend_from_slice(&typed);
    push_char(&mut e.rec.borrow_mut(), end_key);
}

/// # Safety
/// `e` is an engine; `text` NULL or a C string.
pub unsafe extern "C" fn vim_engine_cmdline_submit(e: E, text: *const c_char) {
    // SAFETY: e is a live engine; text NULL or a C string (caller's contract)
    unsafe { cmdline_submit(&*e, cstr(text).unwrap_or_default()) }
}

/// The host's command line was submitted (Enter)
pub fn cmdline_submit(e: &VimEngine, text: &[u8]) {
    if e.mode.get() != MODE_CMDLINE {
        return;
    }
    let text = until_nul(text).to_vec();
    let prompt = e.cl_prompt.get();
    record_cmdline(e, &text, KEY_CR);
    restore_origin(e);
    close_cmdline(e);
    if prompt == b':' as u32 {
        history_add(e, b':' as u32, &text);
        ex_line(e, &text);
        state_changed(e);
        return;
    }
    let last = e.last_pat.borrow().clone();
    let pat = if text.is_empty() {
        match &last {
            Some(z) => z.b().to_vec(),
            None => {
                message(e, true, b"E35: No previous regular expression");
                e.cl_has_op.set(false);
                state_changed(e);
                return;
            }
        }
    } else {
        text
    };
    history_add(e, b'/' as u32, &pat);
    *e.last_pat.borrow_mut() = Some(Z::new(&pat));
    e.last_fwd.set(prompt == b'/' as u32);
    let from = cursor(e);
    match search(e, &pat, e.last_fwd.get(), 1, &from, false) {
        Some(m) => run_motion_after_search(e, &m),
        None => e.cl_has_op.set(false),
    }
    state_changed(e);
}

/// # Safety
/// `e` is an engine.
pub unsafe extern "C" fn vim_engine_cmdline_cancel(e: E) {
    // SAFETY: e is a live engine (caller's contract)
    cmdline_cancel(unsafe { &*e });
}

/// The host's command line was cancelled (Esc)
pub fn cmdline_cancel(e: &VimEngine) {
    if e.mode.get() != MODE_CMDLINE {
        return;
    }
    if e.rec_reg.get() != 0 && e.replaying.get() == 0 && !e.cl_internal.get() {
        push_char(&mut e.rec.borrow_mut(), KEY_ESC);
    }
    restore_origin(e);
    close_cmdline(e);
    e.cl_has_op.set(false);
    highlight_search(e);
    if e.mode.get() != MODE_NORMAL {
        update_visual(e);
    }
    state_changed(e);
}

/// # Safety
/// `e` is an engine; `text` NULL or a C string.
pub unsafe extern "C" fn vim_engine_cmdline_changed(e: E, text: *const c_char) {
    // SAFETY: e is a live engine; text NULL or a C string (caller's contract)
    unsafe { cmdline_changed(&*e, cstr(text).unwrap_or_default()) }
}

/// The host's command line text changed (incremental search)
pub fn cmdline_changed(e: &VimEngine, text: &[u8]) {
    if e.mode.get() != MODE_CMDLINE || (e.cl_prompt.get() != b'/' as u32 && e.cl_prompt.get() != b'?' as u32) {
        return;
    }
    if e.opt.get().incsearch == 0 {
        return;
    }
    clear_incsearch(e);
    restore_origin(e);
    let text = until_nul(text);
    if text.is_empty() {
        highlight_search(e);
        state_changed(e);
        return;
    }
    let Some(re) = compile(e, text, true) else { return };
    let from = cursor(e);
    let mut wrapped = false;
    if let Some((ms, me)) = regex_search(&gbuf(e), &re, &from, e.cl_prompt.get() == b'/' as u32, e.opt.get().wrapscan != 0, &mut wrapped) {
        e.buf.apply_tag(&e.tag_incsearch, &ms.0, &me.0);
        place_cursor(e, &ms);
    }
    if e.opt.get().hlsearch != 0 {
        tag_matches(gbuf(e), Some(&re), &e.tag_search, 20000);
    }
    drop(re);
    state_changed(e);
}

/// # Safety
/// `e` is an engine; `prefix` NULL or a C string.
pub unsafe extern "C" fn vim_engine_cmdline_history(e: E, dir: c_int, prefix: *const c_char) -> *mut c_char {
    // SAFETY: e is a live engine; prefix NULL or a C string (caller's contract)
    let h = unsafe { cmdline_history(&*e, dir, cstr(prefix).unwrap_or_default()) };
    h.map_or(null_mut(), |h| strdup(&h))
}

/// The older (dir < 0) or newer history entry starting with prefix (None:
/// no more)
pub fn cmdline_history(e: &VimEngine, dir: c_int, prefix: &[u8]) -> Option<Vec<u8>> {
    let h = history(e, e.cl_prompt.get()).borrow().clone();
    let mut pos = e.hist_pos.get();
    let pre = until_nul(prefix);
    loop {
        pos += if dir < 0 { -1 } else { 1 };
        if pos < 0 {
            return None;
        }
        if pos >= h.len() as c_int {
            if e.hist_pos.get() >= h.len() as c_int {
                return None;
            }
            e.hist_pos.set(h.len() as c_int);
            return Some(pre.to_vec());
        }
        let entry = &h[pos as usize];
        if entry.starts_with(pre) {
            e.hist_pos.set(pos);
            return Some(entry.clone());
        }
    }
}

const OPTION_NAMES: &[&[u8]] = &[
    b"autoindent", b"autoread", b"clipboard", b"expandtab", b"fixendofline", b"hlsearch", b"ignorecase", b"incsearch", b"nonumber",
    b"number", b"shiftwidth", b"smartcase", b"softtabstop", b"tabstop", b"textwidth", b"wrap", b"wrapscan",
];

/// Names starting with typed, each with prefix in front (sorted later)
fn add_matches(out: &mut Vec<Vec<u8>>, prefix: &[u8], typed: &[u8], names: &[&[u8]]) {
    for name in names {
        if !prefix.is_empty() && name.starts_with(prefix) {
            continue; // no "nono..."
        }
        if name.starts_with(typed) {
            out.push(vim_cat!(prefix, name));
        }
    }
}

/// # Safety
/// `text` NULL or a C string; `word_start` NULL or valid.
pub unsafe extern "C" fn vim_engine_cmdline_matches(_e: E, text: *const c_char, word_start: *mut usize) -> *mut *mut c_char {
    if !word_start.is_null() {
        *word_start = 0;
    }
    let Some(text) = cstr(text) else { return null_mut() };
    let Some((m, word)) = cmdline_matches(text) else { return null_mut() };
    if !word_start.is_null() {
        *word_start = word;
    }
    let refs: Vec<&[u8]> = m.iter().map(Vec::as_slice).collect();
    crate::glib::strv(&refs)
}

/// Completions of the command line text, sorted, and the byte where the
/// completed word starts (None: nothing to complete)
pub fn cmdline_matches(text: &[u8]) -> Option<(Vec<Vec<u8>>, usize)> {
    let space = text.iter().rposition(|&c| c == b' ');
    let mut m = Vec::new();
    let word;
    if text.starts_with(b"set ") || text.starts_with(b"se ") {
        word = space.unwrap_or(0) + 1;
        let w = &text[word..];
        add_matches(&mut m, b"", w, OPTION_NAMES);
        if w.starts_with(b"no") {
            add_matches(&mut m, b"no", &w[2..], OPTION_NAMES);
        }
    } else if space.is_none() {
        // Command name after an optional range
        word = text.iter().position(|c| c.is_ascii_alphabetic()).unwrap_or(text.len());
        let names: Vec<&[u8]> = COMMAND_NAMES.iter().map(|n| n.as_bytes()).collect();
        add_matches(&mut m, b"", &text[word..], &names);
    } else {
        return None;
    }
    if m.is_empty() {
        return None;
    }
    m.sort();
    Some((m, word))
}

// ---------------------------------------------------------------------------
// Ex ranges
// ---------------------------------------------------------------------------

fn resolve_address(e: &VimEngine, a: &Addr, base: c_int) -> Result<c_int, Vec<u8>> {
    let last = last_line(e);
    let l;
    match a.kind {
        ADDR_NUMBER => l = a.number.wrapping_sub(1),
        ADDR_CURRENT | ADDR_NONE => l = base,
        ADDR_LAST => l = last,
        ADDR_MARK => match get_mark(e, a.mark) {
            Some(it) => l = it.line(),
            None => return Err(b"E20: Mark not set".to_vec()),
        },
        _ => {
            let pat = match &a.pattern {
                Some(p) => {
                    *e.last_pat.borrow_mut() = Some(Z::new(p));
                    e.last_pat.borrow().as_ref().map(|z| z.b().to_vec()).unwrap_or_default()
                }
                None => match e.last_pat.borrow().as_ref() {
                    Some(z) => z.b().to_vec(),
                    None => return Err(b"E35: No previous regular expression".to_vec()),
                },
            };
            let fwd = a.kind == ADDR_SEARCH_FWD || a.kind == ADDR_SEARCH_NEXT;
            let Some(re) = compile(e, &pat, true) else {
                return Err(vim_cat!(b"E486: Pattern not found: ", pat));
            };
            let mut from = iter_line(e, base);
            if fwd {
                line_end(&mut from);
            }
            let mut wrapped = false;
            let found = regex_search(&gbuf(e), &re, &from, fwd, e.opt.get().wrapscan != 0, &mut wrapped);
            match found {
                Some((ms, _)) => l = ms.line(),
                None => return Err(vim_cat!(b"E486: Pattern not found: ", pat)),
            }
        }
    }
    Ok(l.wrapping_add(a.offset))
}

/// Lines of the range (0-based); default: the current line
pub fn resolve_range(e: &VimEngine, c: &Cmd) -> Result<(c_int, c_int), Vec<u8>> {
    let cur = cursor_line(e);
    if c.naddr == 0 {
        return Ok((cur, cur));
    }
    let a = resolve_address(e, &c.addr[0], cur)?;
    let b = if c.naddr == 1 { a } else { resolve_address(e, &c.addr[1], if c.semicolon { a } else { cur })? };
    Ok((a.min(b), a.max(b)))
}

// ---------------------------------------------------------------------------
// :substitute
// ---------------------------------------------------------------------------

struct SubEdit {
    start: usize, // byte offsets in the range text
    end: usize,
    text: Vec<u8>,
}

fn do_substitute(e: &VimEngine, mut l1: c_int, mut l2: c_int, pattern: &[u8], rep: &[u8], flags: &[u8], count: c_int) {
    let (mut global, mut count_only, mut no_error) = (false, false, false);
    let mut icase = -1;
    for &f in flags {
        match f {
            b'g' => global = !global,
            b'n' => count_only = true,
            b'e' => no_error = true,
            b'i' => icase = 1,
            b'I' => icase = 0,
            _ => {}
        }
    }
    let last = last_line(e);
    if count > 0 {
        l1 = l2;
        l2 = l1.wrapping_add(count - 1).min(last);
    }
    if l1 < 0 || l2 > last {
        message(e, true, b"E16: Invalid range");
        return;
    }
    let ic = if icase >= 0 { icase == 1 } else { e.opt.get().ignorecase != 0 };
    let sc = if icase >= 0 { false } else { e.opt.get().smartcase != 0 };
    let Some(re) = regex_compile(pattern, ic, sc) else {
        message(e, true, &vim_cat!(b"E486: Invalid pattern: ", pattern));
        return;
    };
    let rs = iter_line(e, l1);
    let mut rt = iter_line(e, l2);
    line_end(&mut rt);
    let base = rs.off();
    let subject = gstring(&rs.slice(&rt));
    let mut text = subject.as_bytes().to_vec();
    text.push(0);
    let mut edits: Vec<SubEdit> = Vec::new();
    let (mut lines_changed, mut last_line_done, mut line_idx) = (0, -1, 0);
    let mut scan = 0usize;
    let mi = re.match_full(subject.as_gstr(), 0, RegexMatchFlags::DEFAULT).ok();
    while let Some(mi) = mi.as_ref().filter(|mi| mi.matches()) {
        let (ms, me) = mi.fetch_pos(0).unwrap_or((0, 0));
        while scan < ms as usize {
            if text[scan] == b'\n' {
                line_idx += 1;
            }
            scan += 1;
        }
        if global || line_idx != last_line_done {
            if line_idx != last_line_done {
                lines_changed += 1;
            }
            last_line_done = line_idx;
            let t = if count_only { Vec::new() } else { expand(rep, mi) };
            edits.push(SubEdit { start: ms as usize, end: me as usize, text: t });
        }
        let _ = mi.next();
    }
    drop(mi);
    drop(re);
    let n = edits.len() as c_int;
    let s_of = |k: c_int| if k == 1 { b"".as_slice() } else { b"s" };
    if n == 0 {
        if !no_error {
            message(e, true, &vim_cat!(b"E486: Pattern not found: ", pattern));
        }
    } else if count_only {
        let msg = vim_cat!(
            n.to_string(),
            b" match",
            if n == 1 { b"".as_slice() } else { b"es" },
            b" on ",
            lines_changed.to_string(),
            b" line",
            s_of(lines_changed)
        );
        message(e, false, &msg);
    } else {
        let mut last_mark: Option<gtk4::TextMark> = None;
        for ed in edits.iter().rev() {
            let cs = utf8_strlen(&text[..ed.start]) as c_int;
            let ce = utf8_strlen(&text[..ed.end]) as c_int;
            let mut a = iter_at(e, base + cs);
            let mut b = iter_at(e, base + ce);
            delete(e, &mut a, &mut b);
            if last_mark.is_none() {
                last_mark = Some(create_mark(e, &a));
            }
            insert_text(e, &mut a, &ed.text);
        }
        if let Some(last_mark) = last_mark {
            let lm = mark_iter(e, &last_mark);
            set_mark(e, b'.' as u32, &lm);
            set_cursor_line(e, lm.line(), true);
            delete_mark(e, &last_mark);
        }
        if lines_changed > 2 || n > 2 {
            let msg = vim_cat!(n.to_string(), b" substitution", s_of(n), b" on ", lines_changed.to_string(), b" line", s_of(lines_changed));
            message(e, false, &msg);
        }
    }
}

/// ~ in a replacement is the previous replacement
fn expand_tilde(rep: &[u8], prev: Option<&[u8]>) -> Vec<u8> {
    let mut s = Vec::new();
    let mut i = 0;
    while i < rep.len() && rep[i] != 0 {
        let c = rep[i];
        if c == b'\\' && i + 1 < rep.len() && rep[i + 1] != 0 {
            s.push(c);
            i += 1;
            s.push(rep[i]);
        } else if c == b'~' {
            s.extend_from_slice(prev.unwrap_or_default());
        } else {
            s.push(c);
        }
        i += 1;
    }
    s
}

pub fn parse_count(s: &[u8]) -> c_int {
    let mut i = 0;
    while i < s.len() && s[i] == b' ' {
        i += 1;
    }
    if i >= s.len() || !s[i].is_ascii_digit() {
        return 0;
    }
    atoi(&s[i..])
}

pub fn ex_substitute(e: &VimEngine, c: &Cmd, l1: c_int, l2: c_int) {
    let name = c.name.as_slice();
    let (pattern, rep, rest): (Vec<u8>, Vec<u8>, Vec<u8>);
    let split = if name == b"substitute" { split_pattern(&c.args, true).ok() } else { None };
    if let Some((p, r, rs)) = split {
        let p = if p.is_empty() { e.last_pat.borrow().as_ref().map(|z| z.b().to_vec()).unwrap_or_default() } else { p };
        pattern = p;
        rep = expand_tilde(&r.unwrap_or_default(), e.sub_rep.borrow().as_deref());
        rest = rs;
    } else {
        // :s [flags], :&, :&&, :~ repeat the last substitution
        let mut r = c.args.clone();
        if name == b"&&" {
            r = vim_cat!(b"&", r);
        }
        let p = if name == b"~" { e.last_pat.borrow().as_ref().map(|z| z.b().to_vec()) } else { e.sub_pat.borrow().clone() };
        let (Some(p), Some(sr)) = (p, e.sub_rep.borrow().clone()) else {
            message(e, true, b"E35: No previous regular expression");
            return;
        };
        pattern = p;
        rep = sr;
        rest = r;
    }
    if pattern.is_empty() {
        message(e, true, b"E35: No previous regular expression");
        return;
    }
    let mut flags = Vec::new();
    let mut r = 0;
    if rest.first() == Some(&b'&') {
        flags.extend_from_slice(e.sub_flags.borrow().as_deref().unwrap_or_default());
        r += 1;
    }
    while r < rest.len() && b"gcenriI#lp".contains(&rest[r]) {
        flags.push(rest[r]);
        r += 1;
    }
    let count = parse_count(&rest[r..]);
    *e.sub_pat.borrow_mut() = Some(pattern.clone());
    *e.sub_rep.borrow_mut() = Some(rep.clone());
    *e.sub_flags.borrow_mut() = Some(flags.clone());
    *e.last_pat.borrow_mut() = Some(Z::new(&pattern));
    e.hl_active.set(true);
    do_substitute(e, l1, l2, &pattern, &rep, &flags, count);
    highlight_search(e);
}

pub fn substitute_repeat(e: &VimEngine, l1: c_int, l2: c_int, keep_flags: bool, _whole: bool) {
    let (Some(pat), Some(rep)) = (e.sub_pat.borrow().clone(), e.sub_rep.borrow().clone()) else {
        message(e, true, b"E35: No previous regular expression");
        return;
    };
    let flags = if keep_flags { e.sub_flags.borrow().clone().unwrap_or_default() } else { Vec::new() };
    begin_user_action(e);
    do_substitute(e, l1, l2, &pat, &rep, &flags, 0);
    end_user_action(e);
}

// ---------------------------------------------------------------------------
// :global
// ---------------------------------------------------------------------------

pub fn ex_global(e: &VimEngine, c: &Cmd, l1: c_int, l2: c_int, invert: bool) {
    if e.global_depth.get() > 0 {
        message(e, true, b"E147: Cannot do :global recursive");
        return;
    }
    let Ok((pattern, _, rest)) = split_pattern(&c.args, false) else {
        message(e, true, b"E476: Invalid command");
        return;
    };
    let pattern = if pattern.is_empty() { e.last_pat.borrow().as_ref().map(|z| z.b().to_vec()).unwrap_or_default() } else { pattern };
    let Some(re) = compile(e, &pattern, false) else { return };
    *e.last_pat.borrow_mut() = Some(Z::new(&pattern));
    let mut marks = Vec::new();
    for l in l1..=l2 {
        let hit = is_match(&re, &line_text(e, l));
        if hit != invert {
            let it = iter_line(e, l);
            marks.push(create_mark(e, &it));
        }
    }
    drop(re);
    let cmd: &[u8] = if rest.is_empty() { b"p" } else { &rest };
    e.global_depth.set(e.global_depth.get() + 1);
    for m in &marks {
        let mut it = mark_iter(e, m);
        it.set_line_off(0);
        place_cursor(e, &it);
        ex_line(e, cmd);
    }
    e.global_depth.set(e.global_depth.get() - 1);
    for m in &marks {
        delete_mark(e, m);
    }
    if marks.is_empty() {
        message(e, true, &vim_cat!(b"E486: Pattern not found: ", pattern));
    }
}
