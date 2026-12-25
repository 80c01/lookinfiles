//! Vim engine: command line, search, Ex ranges, :substitute and :global
//! (vim_engine_ex.c; the other Ex commands are in vim_engine_ex_cmds.rs)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_engine_ex_cmds::{ex_chain, ex_line};
use super::vim_engine_expr::insert_value;
use super::vim_engine_visual::update_visual;
use super::vim_ex::{split_pattern, split_search, Addr, Cmd, SearchOffset, COMMAND_NAMES};
use super::vim_ex::{ADDR_CURRENT, ADDR_LAST, ADDR_MARK, ADDR_NONE, ADDR_NUMBER, ADDR_SEARCH_FWD, ADDR_SEARCH_NEXT};
use super::vim_keys::{ctrl, is_ctrl, to_display, KEY_CR, KEY_ESC};
use super::vim_motion::{char_class, line_end};
use super::vim_regex::{
    compile as regex_compile, count as regex_count, expand, is_match, match_offsets, search as regex_search,
    tag_matches,
};
use super::vim_text::{gstring, push_char, It};
use crate::glib::{atoi, until_nul, utf8_strlen};
use crate::vim_cat;
use gtk4::glib::{Regex, RegexMatchFlags};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::c_int;

// ---------------------------------------------------------------------------
// Search
// ---------------------------------------------------------------------------

pub fn compile(e: &VimEngine, pattern: &[u8], quiet: bool) -> Option<Regex> {
    // smartcase is for the patterns typed, not for * and #
    let star = e.shared.last_star.get() && e.shared.last_pat.borrow().as_ref().is_some_and(|z| z.b() == pattern);
    let re = regex_compile(pattern, e.opt.get().ignorecase != 0, e.opt.get().smartcase != 0 && !star);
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
        let Some((ms, _)) = regex_search(gbuf(e), &re, &pos, forward, e.opt.get().wrapscan != 0, &mut wrapped) else {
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
        let (total, index) = regex_count(gbuf(e), &re, Some(&pos));
        report_match(e, pattern, forward, any_wrap, index, total);
    }
    drop(re);
    e.hl_active.set(true);
    highlight_search(e);
    Some(pos)
}

/// "/pattern  [2/7]", or that the search went past an end of the text
fn report_match(e: &VimEngine, pattern: &[u8], forward: bool, wrapped: bool, index: c_int, total: c_int) {
    let counts = vim_cat!(b"  [", index.to_string(), b"/", total.to_string(), b"]");
    if wrapped {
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

/// Where the last search with its offset goes from here: at a match (again:
/// n and N, which look from where the offset led)
pub fn search_offset(e: &VimEngine, pattern: &[u8], forward: bool, count: c_int, from: &It, again: bool) -> Option<It> {
    let o = e.shared.last_offset.get();
    if o == SearchOffset::default() {
        return search(e, pattern, forward, count, from, false);
    }
    let re = compile(e, pattern, false)?;
    let all = match_offsets(gbuf(e), &re);
    let len = all.len() as c_int;
    let at = if o.line && again {
        from.line()
    } else if again {
        from.off() - o.n
    } else {
        from.off()
    };
    let place = |m: &(c_int, c_int)| {
        if o.line && again {
            iter_at(e, m.0).line()
        } else if o.end {
            (m.1 - 1).max(m.0)
        } else {
            m.0
        }
    };
    // The first match past the place, then count more of them
    let first = if forward {
        all.iter().position(|m| place(m) > at).map_or(len, |i| i as c_int)
    } else {
        all.iter().rposition(|m| place(m) < at).map_or(-1, |i| i as c_int)
    };
    let index = if forward { first + count.max(1) - 1 } else { first - count.max(1) + 1 };
    let wrapped = index < 0 || index >= len;
    if len == 0 || (wrapped && e.opt.get().wrapscan == 0) {
        message(e, true, &vim_cat!(b"E486: Pattern not found: ", pattern));
        return None;
    }
    let m = all[index.rem_euclid(len) as usize];
    report_match(e, pattern, forward, wrapped, index.rem_euclid(len) + 1, len);
    e.hl_active.set(true);
    highlight_search(e);
    if o.line {
        let line = iter_at(e, m.0).line().saturating_add(o.n);
        return Some(iter_line(e, line.clamp(0, last_line(e))));
    }
    let base = if o.end { (m.1 - 1).max(m.0) } else { m.0 };
    Some(iter_at(e, base.saturating_add(o.n).clamp(0, char_count(e))))
}

/// Matches highlighted at most
const MAX_MATCHES: c_int = 20000;
/// Lines highlighted around the match while the pattern is typed: more than
/// a screen
const TYPED_LINES: c_int = 300;

/// Highlight the matches again after a change: in the lines changed only
pub fn highlight_changes(e: &VimEngine) {
    let changed = e.changed.get();
    let last = e.shared.last_pat.borrow().clone();
    let (Some((from, to)), Some(z)) = (changed, last) else { return highlight_search(e) };
    // A match may go over a line break
    let many_lines = [&b"\\n"[..], b"\\_", b"\\s\\+$"].iter().any(|x| z.b().windows(x.len()).any(|w| w == *x));
    if many_lines || e.opt.get().hlsearch == 0 {
        return highlight_search(e);
    }
    let lines = (iter_at(e, from).line(), iter_at(e, to).line());
    let re = compile(e, z.b(), true);
    tag_matches(gbuf(e), re.as_ref(), &e.tag_search, MAX_MATCHES, Some(lines));
    highlight_done(e);
}

fn highlight_done(e: &VimEngine) {
    e.buffer_dirty.set(false);
    e.changed.set(None);
}

pub fn highlight_search(e: &VimEngine) {
    if e.global_depth.get() > 0 || e.replaying.get() > 0 {
        // Once, at the end of :g or of the macro
        e.buffer_dirty.set(true);
        e.highlight_all.set(true);
        return;
    }
    e.highlight_all.set(false);
    let last = e.shared.last_pat.borrow().clone();
    let pat = match &last {
        Some(z) if e.hl_active.get() && e.opt.get().hlsearch != 0 => z.b().to_vec(),
        _ => {
            remove_tag_everywhere(e, &e.tag_search);
            return;
        }
    };
    let re = compile(e, &pat, true);
    tag_matches(gbuf(e), re.as_ref(), &e.tag_search, MAX_MATCHES, None);
    highlight_done(e);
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
        &e.shared.hist_cmd
    } else if prompt == b'=' as u32 {
        &e.shared.hist_expr
    } else {
        &e.shared.hist_search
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
    e.cl_count.set(0);
    e.cl_return_mode.set(if e.mode.get() == MODE_CMDLINE { MODE_NORMAL } else { e.mode.get() });
    e.cl_origin.set(cur.off());
    e.hist_pos.set(history(e, prompt).borrow().len() as c_int);
    *e.cl_prefill.borrow_mut() = Some(text.clone());
    e.mode.set(MODE_CMDLINE);
    // Set before the host runs (it may read it)
    e.cl_internal.set(false);
    if e.replaying.get() > 0 || !host(e).cmdline_open(prompt, &text) {
        e.cl_internal.set(true);
        *e.cl_text.borrow_mut() = text;
        e.cl_left.set(0);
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
    if e.shared.rec_reg.get() == 0 || e.replaying.get() > 0 || e.cl_internal.get() {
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
    e.shared.rec.borrow_mut().extend_from_slice(&typed);
    push_char(&mut e.shared.rec.borrow_mut(), end_key);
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
    if prompt == b'=' as u32 {
        history_add(e, prompt, &text);
        insert_value(e, &text);
        state_changed(e);
        return;
    }
    if prompt == b':' as u32 {
        history_add(e, b':' as u32, &text);
        let filter = e.cl_filter.take();
        let beeped = e.beeped.replace(false);
        ex_line(e, &text);
        // !{motion}cmd: . repeats it with the same command
        let prefill = e.cl_prefill.borrow().clone().unwrap_or_default();
        if let Some((cmd, typed)) = filter.zip(text.strip_prefix(prefill.as_slice())).filter(|_| !e.beeped.get()) {
            let mut typed = typed.to_vec();
            push_char(&mut typed, KEY_CR);
            start_recording_dot(e, &cmd, Some(&typed));
        }
        e.beeped.set(e.beeped.get() || beeped);
        refresh_highlight(e);
        state_changed(e);
        return;
    }
    let last = e.shared.last_pat.borrow().clone();
    let (typed, offset) = split_search(&text, prompt as u8);
    let again = typed.is_empty();
    let star = again && e.shared.last_star.get();
    let pat = if again {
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
        typed
    };
    history_add(e, b'/' as u32, if text.is_empty() { &pat } else { &text });
    *e.shared.last_pat.borrow_mut() = Some(Z::new(&pat));
    e.shared.last_offset.set(offset);
    e.shared.last_star.set(star);
    e.shared.last_fwd.set(prompt == b'/' as u32);
    let from = cursor(e);
    match search_offset(e, &pat, e.shared.last_fwd.get(), e.cl_count.get(), &from, false) {
        Some(m) => run_motion_after_search(e, &m),
        None => e.cl_has_op.set(false),
    }
    state_changed(e);
}

/// The host's command line was cancelled (Esc)
pub fn cmdline_cancel(e: &VimEngine) {
    if e.mode.get() != MODE_CMDLINE {
        return;
    }
    if e.shared.rec_reg.get() != 0 && e.replaying.get() == 0 && !e.cl_internal.get() {
        push_char(&mut e.shared.rec.borrow_mut(), KEY_ESC);
    }
    restore_origin(e);
    close_cmdline(e);
    e.cl_has_op.set(false);
    e.cl_filter.set(None);
    highlight_search(e);
    if is_visual(e.mode.get()) {
        update_visual(e);
    }
    state_changed(e);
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
    let (text, _) = split_search(until_nul(text), e.cl_prompt.get() as u8);
    let text = text.as_slice();
    if text.is_empty() {
        highlight_search(e);
        state_changed(e);
        return;
    }
    let Some(re) = compile(e, text, true) else { return };
    let from = cursor(e);
    let mut wrapped = false;
    if let Some((ms, me)) =
        regex_search(gbuf(e), &re, &from, e.cl_prompt.get() == b'/' as u32, e.opt.get().wrapscan != 0, &mut wrapped)
    {
        e.buf.apply_tag(&e.tag_incsearch, &ms.0, &me.0);
        place_cursor(e, &ms);
    }
    if e.opt.get().hlsearch != 0 {
        // Here only: the whole text once the pattern is typed
        let line = cursor_line(e);
        remove_tag_everywhere(e, &e.tag_search);
        tag_matches(gbuf(e), Some(&re), &e.tag_search, MAX_MATCHES, Some((line - TYPED_LINES, line + TYPED_LINES)));
    }
    drop(re);
    state_changed(e);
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
    b"autoindent",
    b"autoread",
    b"clipboard",
    b"expandtab",
    b"fixendofline",
    b"hlsearch",
    b"ignorecase",
    b"incsearch",
    b"nonumber",
    b"number",
    b"relativenumber",
    b"scrolloff",
    b"shiftwidth",
    b"smartcase",
    b"softtabstop",
    b"tabstop",
    b"textwidth",
    b"wrap",
    b"wrapscan",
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
                    *e.shared.last_pat.borrow_mut() = Some(Z::new(p));
                    e.shared.last_star.set(false);
                    e.shared.last_pat.borrow().as_ref().map(|z| z.b().to_vec()).unwrap_or_default()
                }
                None => match e.shared.last_pat.borrow().as_ref() {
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
            let found = regex_search(gbuf(e), &re, &from, fwd, e.opt.get().wrapscan != 0, &mut wrapped);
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

fn do_substitute(e: &VimEngine, mut l1: c_int, mut l2: c_int, pattern: &[u8], rep: &[u8], flags: &[u8], count: c_int) {
    let (mut global, mut count_only, mut no_error, mut ask) = (false, false, false, false);
    let mut icase = -1;
    for &f in flags {
        match f {
            b'g' => global = !global,
            b'n' => count_only = true,
            b'e' => no_error = true,
            b'c' => ask = true,
            b'i' => icase = 1,
            b'I' => icase = 0,
            _ => {}
        }
    }
    if ask && !count_only && e.global_depth.get() > 0 {
        // Its answers come later, :global goes on at once
        message(e, true, b"The c flag of :s cannot be used in :global");
        return;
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
    let (mut scan, mut chars) = (0usize, base);
    let mi = re.match_full(subject.as_gstr(), 0, RegexMatchFlags::DEFAULT).ok();
    while let Some(mi) = mi.as_ref().filter(|mi| mi.matches()) {
        let (ms, me) = mi.fetch_pos(0).unwrap_or((0, 0));
        while scan < ms as usize {
            if text[scan] == b'\n' {
                line_idx += 1;
            }
            if text[scan] & 0xC0 != 0x80 {
                chars += 1; // not a continuation byte
            }
            scan += 1;
        }
        if global || line_idx != last_line_done {
            if line_idx != last_line_done {
                lines_changed += 1;
            }
            last_line_done = line_idx;
            let t = if count_only { Vec::new() } else { expand(rep, mi) };
            let len = utf8_strlen(&text[ms as usize..me as usize]) as c_int;
            edits.push(SubEdit { start: chars, end: chars + len, line: line_idx, text: t });
        }
        let _ = mi.next();
    }
    drop(mi);
    drop(re);
    let n = edits.len() as c_int;
    let s_of = |k: c_int| if k == 1 { b"".as_slice() } else { b"s" };
    if n == 0 {
        // In :global, a line without a match is no error
        if !no_error && e.global_depth.get() == 0 {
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
    } else if ask {
        begin_change(e); // one undo step for all the answers
        e.confirm_stale.set(false);
        *e.confirm.borrow_mut() = Some(Confirm { edits, last_line: -1, ..Default::default() });
        confirm_ask(e);
    } else {
        let mut last_mark: Option<gtk4::TextMark> = None;
        for ed in edits.iter().rev() {
            let mut a = iter_at(e, ed.start);
            let mut b = iter_at(e, ed.end);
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
        report_substitutions(e, n, lines_changed);
    }
}

/// "3 substitutions on 2 lines", from three on; false: nothing said
fn report_substitutions(e: &VimEngine, n: c_int, lines: c_int) -> bool {
    if lines <= 2 && n <= 2 {
        return false;
    }
    let s_of = |k: c_int| if k == 1 { b"".as_slice() } else { b"s" };
    message(
        e,
        false,
        &vim_cat!(n.to_string(), b" substitution", s_of(n), b" on ", lines.to_string(), b" line", s_of(lines)),
    );
    true
}

// ---------------------------------------------------------------------------
// :substitute with the c flag: a question per match
// ---------------------------------------------------------------------------

/// Show the match asked about and the question
fn confirm_ask(e: &VimEngine) {
    let shown = e
        .confirm
        .borrow()
        .as_ref()
        .and_then(|c| c.edits.get(c.at).map(|ed| (ed.start + c.delta, ed.end + c.delta, ed.text.clone())));
    let Some((start, end, text)) = shown else { return };
    clear_incsearch(e);
    let (s, t) = (iter_at(e, start), iter_at(e, end));
    e.buf.apply_tag(&e.tag_incsearch, &s.0, &t.0);
    place_cursor(e, &s);
    state_changed(e);
    message(e, false, &vim_cat!(b"replace with ", to_display(&text), b" (y/n/a/q/l/^E/^Y)?"));
}

/// Replace the match asked about and go to the next one
fn confirm_replace(e: &VimEngine) {
    let Some(mut c) = e.confirm.take() else { return };
    if let Some(ed) = c.edits.get(c.at) {
        let start = ed.start + c.delta;
        let (mut a, mut b) = (iter_at(e, start), iter_at(e, ed.end + c.delta));
        delete(e, &mut a, &mut b);
        insert_text(e, &mut a, &ed.text);
        c.delta += (a.off() - start) - (ed.end - ed.start);
        c.done += 1;
        if ed.line != c.last_line {
            c.lines += 1;
            c.last_line = ed.line;
        }
        c.last = Some(start);
        c.at += 1;
    }
    *e.confirm.borrow_mut() = Some(c);
}

/// An answer to the question; false: a key for the application
pub fn confirm_key(e: &VimEngine, key: u32) -> bool {
    let left = |e: &VimEngine| e.confirm.borrow().as_ref().is_some_and(|c| c.at < c.edits.len());
    match key {
        _ if key == b'y' as u32 => confirm_replace(e),
        _ if key == b'n' as u32 => {
            if let Some(c) = e.confirm.borrow_mut().as_mut() {
                c.at += 1;
            }
        }
        _ if key == b'a' as u32 => {
            while left(e) {
                confirm_replace(e);
            }
        }
        _ if key == b'l' as u32 => {
            confirm_replace(e);
            confirm_done(e);
            return true;
        }
        _ if key == b'q' as u32 || key == KEY_ESC || key == ctrl(b'c') => {
            confirm_done(e);
            return true;
        }
        _ if key == ctrl(b'e') || key == ctrl(b'y') => {
            host(e).scroll(SCROLL_LINES, if key == ctrl(b'e') { 1 } else { -1 });
            return true;
        }
        _ => return !is_ctrl(key) || key == ctrl(b'w'), // asked again by the text still shown
    }
    if left(e) {
        confirm_ask(e);
    } else {
        confirm_done(e);
    }
    true
}

/// The questions are answered: the commands after "|" run
fn confirm_done(e: &VimEngine) {
    let next = e.confirm.borrow_mut().as_mut().map(|c| std::mem::take(&mut c.next)).unwrap_or_default();
    confirm_end(e);
    if !next.is_empty() {
        ex_chain(e, &next);
        state_changed(e);
    }
}

/// No more questions: the replacements done are one undo step
pub fn confirm_end(e: &VimEngine) {
    let Some(c) = e.confirm.take() else { return };
    clear_incsearch(e);
    if let Some(last) = c.last {
        let it = iter_at(e, last);
        set_mark(e, b'.' as u32, &it);
        set_cursor_line(e, it.line(), true);
    } else {
        clamp_cursor(e);
        remember_column(e);
    }
    end_change(e);
    if !report_substitutions(e, c.done, c.lines) {
        message(e, false, b""); // the question goes away
    }
    highlight_search(e);
    state_changed(e);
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
        let p = if p.is_empty() {
            e.shared.last_pat.borrow().as_ref().map(|z| z.b().to_vec()).unwrap_or_default()
        } else {
            p
        };
        pattern = p;
        rep = expand_tilde(&r.unwrap_or_default(), e.shared.sub_rep.borrow().as_deref());
        rest = rs;
    } else {
        // :s [flags], :&, :&&, :~ repeat the last substitution
        let mut r = c.args.clone();
        if name == b"&&" {
            r = vim_cat!(b"&", r);
        }
        let p = if name == b"~" {
            e.shared.last_pat.borrow().as_ref().map(|z| z.b().to_vec())
        } else {
            e.shared.sub_pat.borrow().clone()
        };
        let (Some(p), Some(sr)) = (p, e.shared.sub_rep.borrow().clone()) else {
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
        flags.extend_from_slice(e.shared.sub_flags.borrow().as_deref().unwrap_or_default());
        r += 1;
    }
    while r < rest.len() && b"gcenriI#lp".contains(&rest[r]) {
        flags.push(rest[r]);
        r += 1;
    }
    let count = parse_count(&rest[r..]);
    *e.shared.sub_pat.borrow_mut() = Some(pattern.clone());
    *e.shared.sub_rep.borrow_mut() = Some(rep.clone());
    *e.shared.sub_flags.borrow_mut() = Some(flags.clone());
    *e.shared.last_pat.borrow_mut() = Some(Z::new(&pattern));
    e.shared.last_star.set(false);
    e.hl_active.set(true);
    do_substitute(e, l1, l2, &pattern, &rep, &flags, count);
    highlight_search(e);
}

pub fn substitute_repeat(e: &VimEngine, l1: c_int, l2: c_int, keep_flags: bool, _whole: bool) {
    let (Some(pat), Some(rep)) = (e.shared.sub_pat.borrow().clone(), e.shared.sub_rep.borrow().clone()) else {
        message(e, true, b"E35: No previous regular expression");
        return;
    };
    let flags = if keep_flags { e.shared.sub_flags.borrow().clone().unwrap_or_default() } else { Vec::new() };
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
    let pattern = if pattern.is_empty() {
        e.shared.last_pat.borrow().as_ref().map(|z| z.b().to_vec()).unwrap_or_default()
    } else {
        pattern
    };
    let Some(re) = compile(e, &pattern, false) else { return };
    *e.shared.last_pat.borrow_mut() = Some(Z::new(&pattern));
    e.shared.last_star.set(false);
    push_jump(e);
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
    if e.highlight_all.get() || e.hl_active.get() {
        highlight_search(e); // the pattern is another one
    }
    for m in &marks {
        delete_mark(e, m);
    }
    if marks.is_empty() {
        message(e, true, &vim_cat!(b"E486: Pattern not found: ", pattern));
    }
}
