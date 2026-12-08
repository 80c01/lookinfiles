//! Vim engine: command line, search, Ex ranges, :substitute and :global
//! (vim_engine_ex.c; the other Ex commands are in vim_engine_ex_cmds.rs)

use super::vim_engine::*;
use super::vim_engine_ex_cmds::ex_line;
use super::vim_engine_visual::update_visual;
use super::vim_ex::{split_pattern, vim_ex_command_names, Addr, Cmd};
use super::vim_ex::{ADDR_CURRENT, ADDR_LAST, ADDR_MARK, ADDR_NONE, ADDR_NUMBER, ADDR_SEARCH_FWD, ADDR_SEARCH_NEXT};
use super::vim_keys::{KEY_CR, KEY_ESC};
use super::vim_motion::{char_class, line_end};
use super::vim_regex::{compile as regex_compile, count as regex_count, expand, search as regex_search, vim_regex_tag_matches};
use super::vim_text::{push_char, It};
use crate::glib::{atoi, cstr, strdup, utf8_strlen};
use crate::vim_cat;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;

// ---------------------------------------------------------------------------
// Search
// ---------------------------------------------------------------------------

/// # Safety (every function)
/// `e` is a live engine.
pub unsafe fn compile(e: E, pattern: &[u8], quiet: bool) -> *mut glib::GRegex {
    let mut err: *mut glib::GError = null_mut();
    let re = regex_compile(pattern, (*e).opt.ignorecase != 0, (*e).opt.smartcase != 0, &mut err);
    if re.is_null() {
        if !quiet {
            message(e, true, &vim_cat!(b"E486: Invalid pattern: ", pattern));
        }
        if !err.is_null() {
            glib::g_error_free(err);
        }
    }
    re
}

/// The count-th match of pattern from `from` (None: not found)
pub unsafe fn search(e: E, pattern: &[u8], forward: bool, count: c_int, from: &It, quiet: bool) -> Option<It> {
    let re = compile(e, pattern, quiet);
    if re.is_null() {
        return None;
    }
    let mut pos = *from;
    let mut any_wrap = false;
    for _ in 0..count.max(1) {
        let mut wrapped = false;
        let Some((ms, _)) = regex_search((*e).buf, re, &pos, forward, (*e).opt.wrapscan != 0, &mut wrapped) else {
            if !quiet {
                if (*e).opt.wrapscan != 0 {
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
            glib::g_regex_unref(re);
            return None;
        };
        any_wrap = any_wrap || wrapped;
        pos = ms;
    }
    if !quiet {
        let (total, index) = regex_count((*e).buf, re, Some(&pos));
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
    glib::g_regex_unref(re);
    (*e).hl_active = true;
    highlight_search(e);
    Some(pos)
}

pub unsafe fn highlight_search(e: E) {
    let pat = match &(*e).last_pat {
        Some(z) if (*e).hl_active && (*e).opt.hlsearch != 0 => z.b().to_vec(),
        _ => {
            remove_tag_everywhere(e, (*e).tag_search);
            return;
        }
    };
    let re = compile(e, &pat, true);
    vim_regex_tag_matches((*e).buf, re, (*e).tag_search, 20000);
    if !re.is_null() {
        glib::g_regex_unref(re);
    }
    (*e).buffer_dirty = false;
}

pub unsafe fn word_under_cursor(e: E) -> Option<(It, It)> {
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

unsafe fn history(e: E, prompt: u32) -> &'static mut Vec<Vec<u8>> {
    if prompt == b':' as u32 {
        &mut (*e).hist_cmd
    } else {
        &mut (*e).hist_search
    }
}

pub unsafe fn history_add(e: E, prompt: u32, text: &[u8]) {
    let text = crate::glib::until_nul(text);
    if text.is_empty() {
        return;
    }
    let h = history(e, prompt);
    if let Some(i) = h.iter().position(|x| x == text) {
        h.remove(i);
    }
    h.push(text.to_vec());
    if h.len() > 200 {
        h.remove(0);
    }
}

pub unsafe fn cmdline_open(e: E, prompt: u32, text: Option<&[u8]>) {
    let text = crate::glib::until_nul(text.unwrap_or_default()).to_vec();
    let cur = cursor(e);
    (*e).cl_prompt = prompt;
    (*e).cl_return_mode = if (*e).mode == MODE_CMDLINE { MODE_NORMAL } else { (*e).mode };
    (*e).cl_origin = cur.off();
    (*e).hist_pos = history(e, prompt).len() as c_int;
    (*e).cl_prefill = Some(text.clone());
    (*e).mode = MODE_CMDLINE;
    match (*e).host.cmdline_open {
        Some(f) if (*e).replaying <= 0 => {
            (*e).cl_internal = false;
            let t = crate::glib::cstring(&text);
            f((*e).hd, prompt, t.as_ptr());
        }
        _ => {
            (*e).cl_internal = true;
            (*e).cl_text = text;
        }
    }
    state_changed(e);
}

unsafe fn clear_incsearch(e: E) {
    remove_tag_everywhere(e, (*e).tag_incsearch);
}

unsafe fn close_cmdline(e: E) {
    (*e).cl_prompt = 0;
    (*e).mode = (*e).cl_return_mode;
    clear_incsearch(e);
}

unsafe fn restore_origin(e: E) {
    let it = iter_at(e, (*e).cl_origin);
    place_cursor(e, &it);
}

unsafe fn record_cmdline(e: E, text: &[u8], end_key: u32) {
    if (*e).rec_reg == 0 || (*e).replaying > 0 || (*e).cl_internal {
        return;
    }
    let mut typed = text;
    if let Some(pre) = &(*e).cl_prefill {
        if text.starts_with(pre) {
            typed = &text[pre.len()..];
        }
    }
    let typed = typed.to_vec();
    (*e).rec.extend_from_slice(&typed);
    push_char(&mut (*e).rec, end_key);
}

/// # Safety
/// `e` is an engine; `text` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn vim_engine_cmdline_submit(e: E, text: *const c_char) {
    if (*e).mode != MODE_CMDLINE {
        return;
    }
    let text = cstr(text).unwrap_or_default().to_vec();
    let prompt = (*e).cl_prompt;
    record_cmdline(e, &text, KEY_CR);
    restore_origin(e);
    close_cmdline(e);
    if prompt == b':' as u32 {
        history_add(e, b':' as u32, &text);
        ex_line(e, &text);
        state_changed(e);
        return;
    }
    let pat = if text.is_empty() {
        match &(*e).last_pat {
            Some(z) => z.b().to_vec(),
            None => {
                message(e, true, b"E35: No previous regular expression");
                (*e).cl_has_op = false;
                state_changed(e);
                return;
            }
        }
    } else {
        text
    };
    history_add(e, b'/' as u32, &pat);
    (*e).last_pat = Some(Z::new(&pat));
    (*e).last_fwd = prompt == b'/' as u32;
    let from = cursor(e);
    match search(e, &pat, (*e).last_fwd, 1, &from, false) {
        Some(m) => run_motion_after_search(e, &m),
        None => (*e).cl_has_op = false,
    }
    state_changed(e);
}

/// # Safety
/// `e` is an engine.
#[no_mangle]
pub unsafe extern "C" fn vim_engine_cmdline_cancel(e: E) {
    if (*e).mode != MODE_CMDLINE {
        return;
    }
    if (*e).rec_reg != 0 && (*e).replaying == 0 && !(*e).cl_internal {
        push_char(&mut (*e).rec, KEY_ESC);
    }
    restore_origin(e);
    close_cmdline(e);
    (*e).cl_has_op = false;
    highlight_search(e);
    if (*e).mode != MODE_NORMAL {
        update_visual(e);
    }
    state_changed(e);
}

/// # Safety
/// `e` is an engine; `text` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn vim_engine_cmdline_changed(e: E, text: *const c_char) {
    if (*e).mode != MODE_CMDLINE || ((*e).cl_prompt != b'/' as u32 && (*e).cl_prompt != b'?' as u32) {
        return;
    }
    if (*e).opt.incsearch == 0 {
        return;
    }
    clear_incsearch(e);
    restore_origin(e);
    let text = cstr(text).unwrap_or_default();
    if text.is_empty() {
        highlight_search(e);
        state_changed(e);
        return;
    }
    let re = compile(e, text, true);
    if re.is_null() {
        return;
    }
    let from = cursor(e);
    let mut wrapped = false;
    if let Some((ms, me)) = regex_search((*e).buf, re, &from, (*e).cl_prompt == b'/' as u32, (*e).opt.wrapscan != 0, &mut wrapped) {
        gtk::gtk_text_buffer_apply_tag((*e).buf, (*e).tag_incsearch, ms.p(), me.p());
        place_cursor(e, &ms);
    }
    if (*e).opt.hlsearch != 0 {
        vim_regex_tag_matches((*e).buf, re, (*e).tag_search, 20000);
    }
    glib::g_regex_unref(re);
    state_changed(e);
}

/// # Safety
/// `e` is an engine; `prefix` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn vim_engine_cmdline_history(e: E, dir: c_int, prefix: *const c_char) -> *mut c_char {
    let h = history(e, (*e).cl_prompt);
    let mut pos = (*e).hist_pos;
    let pre = cstr(prefix).unwrap_or_default();
    loop {
        pos += if dir < 0 { -1 } else { 1 };
        if pos < 0 {
            return null_mut();
        }
        if pos >= h.len() as c_int {
            if (*e).hist_pos >= h.len() as c_int {
                return null_mut();
            }
            (*e).hist_pos = h.len() as c_int;
            return strdup(pre);
        }
        let entry = &h[pos as usize];
        if entry.starts_with(pre) {
            (*e).hist_pos = pos;
            return strdup(entry);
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
#[no_mangle]
pub unsafe extern "C" fn vim_engine_cmdline_matches(_e: E, text: *const c_char, word_start: *mut usize) -> *mut *mut c_char {
    if !word_start.is_null() {
        *word_start = 0;
    }
    let Some(text) = cstr(text) else { return null_mut() };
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
        let mut names: Vec<&[u8]> = Vec::new();
        let mut p = vim_ex_command_names();
        while !(*p).is_null() {
            names.push(cstr(*p).unwrap_or_default());
            p = p.add(1);
        }
        add_matches(&mut m, b"", &text[word..], &names);
    } else {
        return null_mut();
    }
    if m.is_empty() {
        return null_mut();
    }
    m.sort();
    if !word_start.is_null() {
        *word_start = word;
    }
    let refs: Vec<&[u8]> = m.iter().map(Vec::as_slice).collect();
    crate::glib::strv(&refs)
}

// ---------------------------------------------------------------------------
// Ex ranges
// ---------------------------------------------------------------------------

unsafe fn resolve_address(e: E, a: &Addr, base: c_int) -> Result<c_int, Vec<u8>> {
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
                    (*e).last_pat = Some(Z::new(p));
                    (*e).last_pat.as_ref().map(|z| z.b().to_vec()).unwrap_or_default()
                }
                None => match &(*e).last_pat {
                    Some(z) => z.b().to_vec(),
                    None => return Err(b"E35: No previous regular expression".to_vec()),
                },
            };
            let fwd = a.kind == ADDR_SEARCH_FWD || a.kind == ADDR_SEARCH_NEXT;
            let re = compile(e, &pat, true);
            if re.is_null() {
                return Err(vim_cat!(b"E486: Pattern not found: ", pat));
            }
            let mut from = iter_line(e, base);
            if fwd {
                line_end(&mut from);
            }
            let mut wrapped = false;
            let found = regex_search((*e).buf, re, &from, fwd, (*e).opt.wrapscan != 0, &mut wrapped);
            glib::g_regex_unref(re);
            match found {
                Some((ms, _)) => l = ms.line(),
                None => return Err(vim_cat!(b"E486: Pattern not found: ", pat)),
            }
        }
    }
    Ok(l.wrapping_add(a.offset))
}

/// Lines of the range (0-based); default: the current line
pub unsafe fn resolve_range(e: E, c: &Cmd) -> Result<(c_int, c_int), Vec<u8>> {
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

unsafe fn do_substitute(e: E, mut l1: c_int, mut l2: c_int, pattern: &[u8], rep: &[u8], flags: &[u8], count: c_int) {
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
    let mut err: *mut glib::GError = null_mut();
    let ic = if icase >= 0 { icase == 1 } else { (*e).opt.ignorecase != 0 };
    let sc = if icase >= 0 { false } else { (*e).opt.smartcase != 0 };
    let re = regex_compile(pattern, ic, sc, &mut err);
    if re.is_null() {
        message(e, true, &vim_cat!(b"E486: Invalid pattern: ", pattern));
        if !err.is_null() {
            glib::g_error_free(err);
        }
        return;
    }
    let rs = iter_line(e, l1);
    let mut rt = iter_line(e, l2);
    line_end(&mut rt);
    let base = rs.off();
    let mut text = rs.slice(&rt);
    text.push(0);
    let mut edits: Vec<SubEdit> = Vec::new();
    let mut mi: *mut glib::GMatchInfo = null_mut();
    let (mut lines_changed, mut last_line_done, mut line_idx) = (0, -1, 0);
    let mut scan = 0usize;
    glib::g_regex_match_full(re, text.as_ptr().cast(), -1, 0, 0, &mut mi, null_mut());
    while glib::g_match_info_matches(mi) != 0 {
        let (mut ms, mut me) = (0, 0);
        glib::g_match_info_fetch_pos(mi, 0, &mut ms, &mut me);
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
        glib::g_match_info_next(mi, null_mut());
    }
    glib::g_match_info_free(mi);
    glib::g_regex_unref(re);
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
        let mut last_mark: *mut gtk::GtkTextMark = null_mut();
        for ed in edits.iter().rev() {
            let cs = utf8_strlen(&text[..ed.start]) as c_int;
            let ce = utf8_strlen(&text[..ed.end]) as c_int;
            let mut a = iter_at(e, base + cs);
            let mut b = iter_at(e, base + ce);
            delete(e, &mut a, &mut b);
            if last_mark.is_null() {
                last_mark = create_mark(e, &a);
            }
            insert_text(e, &mut a, &ed.text);
        }
        let lm = super::vim_text::at_mark((*e).buf, last_mark);
        set_mark(e, b'.' as u32, &lm);
        set_cursor_line(e, lm.line(), true);
        delete_mark(e, last_mark);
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

pub unsafe fn ex_substitute(e: E, c: &Cmd, l1: c_int, l2: c_int) {
    let name = c.name.as_slice();
    let (pattern, rep, rest): (Vec<u8>, Vec<u8>, Vec<u8>);
    let split = if name == b"substitute" { split_pattern(&c.args, true).ok() } else { None };
    if let Some((p, r, rs)) = split {
        let p = if p.is_empty() { (*e).last_pat.as_ref().map(|z| z.b().to_vec()).unwrap_or_default() } else { p };
        pattern = p;
        rep = expand_tilde(&r.unwrap_or_default(), (*e).sub_rep.as_deref());
        rest = rs;
    } else {
        // :s [flags], :&, :&&, :~ repeat the last substitution
        let mut r = c.args.clone();
        if name == b"&&" {
            r = vim_cat!(b"&", r);
        }
        let p = if name == b"~" { (*e).last_pat.as_ref().map(|z| z.b().to_vec()) } else { (*e).sub_pat.clone() };
        let (Some(p), Some(sr)) = (p, (*e).sub_rep.clone()) else {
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
        if let Some(f) = &(*e).sub_flags {
            flags.extend_from_slice(f);
        }
        r += 1;
    }
    while r < rest.len() && b"gcenriI#lp".contains(&rest[r]) {
        flags.push(rest[r]);
        r += 1;
    }
    let count = parse_count(&rest[r..]);
    (*e).sub_pat = Some(pattern.clone());
    (*e).sub_rep = Some(rep.clone());
    (*e).sub_flags = Some(flags.clone());
    (*e).last_pat = Some(Z::new(&pattern));
    (*e).hl_active = true;
    do_substitute(e, l1, l2, &pattern, &rep, &flags, count);
    highlight_search(e);
}

pub unsafe fn substitute_repeat(e: E, l1: c_int, l2: c_int, keep_flags: bool, _whole: bool) {
    let (Some(pat), Some(rep)) = ((*e).sub_pat.clone(), (*e).sub_rep.clone()) else {
        message(e, true, b"E35: No previous regular expression");
        return;
    };
    let flags = if keep_flags { (*e).sub_flags.clone().unwrap_or_default() } else { Vec::new() };
    begin_user_action(e);
    do_substitute(e, l1, l2, &pat, &rep, &flags, 0);
    end_user_action(e);
}

// ---------------------------------------------------------------------------
// :global
// ---------------------------------------------------------------------------

pub unsafe fn ex_global(e: E, c: &Cmd, l1: c_int, l2: c_int, invert: bool) {
    if (*e).global_depth > 0 {
        message(e, true, b"E147: Cannot do :global recursive");
        return;
    }
    let Ok((pattern, _, rest)) = split_pattern(&c.args, false) else {
        message(e, true, b"E476: Invalid command");
        return;
    };
    let pattern = if pattern.is_empty() { (*e).last_pat.as_ref().map(|z| z.b().to_vec()).unwrap_or_default() } else { pattern };
    let re = compile(e, &pattern, false);
    if re.is_null() {
        return;
    }
    (*e).last_pat = Some(Z::new(&pattern));
    let mut marks = Vec::new();
    for l in l1..=l2 {
        let text = crate::glib::cstring(&line_text(e, l));
        let hit = glib::g_regex_match(re, text.as_ptr(), 0, null_mut()) != 0;
        if hit != invert {
            let it = iter_line(e, l);
            marks.push(create_mark(e, &it));
        }
    }
    glib::g_regex_unref(re);
    let cmd: &[u8] = if rest.is_empty() { b"p" } else { &rest };
    (*e).global_depth += 1;
    for &m in &marks {
        let mut it = super::vim_text::at_mark((*e).buf, m);
        it.set_line_off(0);
        place_cursor(e, &it);
        ex_line(e, cmd);
    }
    (*e).global_depth -= 1;
    for &m in &marks {
        delete_mark(e, m);
    }
    if marks.is_empty() {
        message(e, true, &vim_cat!(b"E486: Pattern not found: ", pattern));
    }
}
