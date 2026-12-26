//! Vim engine: command line, search, Ex ranges, :substitute and :global
//! (vim_engine_ex.c; the other Ex commands are in vim_engine_ex_cmds.rs)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_error::VimError;
use super::vim_ex::{split_pattern, split_search, Addr, Cmd, SearchOffset, COMMAND_NAMES};
use super::vim_keys::{ctrl, is_ctrl, to_display, KEY_CR, KEY_ESC};
use super::vim_motion::char_class;
use super::vim_regex::{
    compile as regex_compile, count as regex_count, expand, is_match, match_offsets, search as regex_search,
    tag_matches,
};
use super::vim_text::{gstring, push_char, It};
use crate::glib::{atoi, until_nul, utf8_strlen};
use crate::vim::vim_engine::ScrollCursor;
use crate::vim::vim_engine::VimMode;
use crate::vim::vim_ex::AddrKind;
use crate::vim_cat;
use gtk4::glib::{Regex, RegexMatchFlags};
use gtk4::prelude::*;
use std::cell::RefCell;

// ---------------------------------------------------------------------------
// Search
// ---------------------------------------------------------------------------

impl VimEngine {
    pub fn compile(&self, pattern: &[u8], quiet: bool) -> Option<Regex> {
        // smartcase is for the patterns typed, not for * and #
        let star =
            self.shared.last_star.get() && self.shared.last_pat.borrow().as_ref().is_some_and(|z| z.b() == pattern);
        let re = regex_compile(pattern, self.opt.get().ignorecase, self.opt.get().smartcase && !star);
        if re.is_none() && !quiet {
            self.message(true, &vim_cat!(b"E486: Invalid pattern: ", pattern));
        }
        re
    }

    /// The count-th match of pattern from `from` (None: not found)
    pub fn search(&self, pattern: &[u8], forward: bool, count: i32, from: &It, quiet: bool) -> Option<It> {
        let re = self.compile(pattern, quiet)?;
        let mut pos = *from;
        let mut any_wrap = false;
        for _ in 0..count.max(1) {
            let mut wrapped = false;
            let Some((ms, _)) = regex_search(self.gbuf(), &re, &pos, forward, self.opt.get().wrapscan, &mut wrapped)
            else {
                if !quiet {
                    if self.opt.get().wrapscan {
                        self.message(true, &vim_cat!(b"E486: Pattern not found: ", pattern));
                    } else {
                        let msg = vim_cat!(
                            if forward { b"E385".as_slice() } else { b"E384" },
                            b": Search hit ",
                            if forward { b"BOTTOM".as_slice() } else { b"TOP" },
                            b" without match for: ",
                            pattern
                        );
                        self.message(true, &msg);
                    }
                }
                return None;
            };
            any_wrap = any_wrap || wrapped;
            pos = ms;
        }
        if !quiet {
            let (total, index) = regex_count(self.gbuf(), &re, Some(&pos));
            self.report_match(pattern, forward, any_wrap, index, total);
        }
        drop(re);
        self.hl_active.set(true);
        self.highlight_search();
        Some(pos)
    }

    /// "/pattern  [2/7]", or that the search went past an end of the text
    fn report_match(&self, pattern: &[u8], forward: bool, wrapped: bool, index: i32, total: i32) {
        let counts = vim_cat!(b"  [", index.to_string(), b"/", total.to_string(), b"]");
        if wrapped {
            let msg = vim_cat!(
                b"search hit ",
                if forward { b"BOTTOM".as_slice() } else { b"TOP" },
                b", continuing at ",
                if forward { b"TOP".as_slice() } else { b"BOTTOM" },
                counts
            );
            self.message(false, &msg);
        } else {
            self.message(false, &vim_cat!(if forward { b"/" } else { b"?" }, pattern, counts));
        }
    }

    /// Where the last search with its offset goes from here: at a match (again:
    /// n and N, which look from where the offset led)
    pub fn search_offset(&self, pattern: &[u8], forward: bool, count: i32, from: &It, again: bool) -> Option<It> {
        let o = self.shared.last_offset.get();
        if o == SearchOffset::default() {
            return self.search(pattern, forward, count, from, false);
        }
        let re = self.compile(pattern, false)?;
        let all = match_offsets(self.gbuf(), &re);
        let len = all.len() as i32;
        let at = if o.line && again {
            from.line()
        } else if again {
            from.off() - o.n
        } else {
            from.off()
        };
        let place = |m: &(i32, i32)| {
            if o.line && again {
                self.iter_at(m.0).line()
            } else if o.end {
                (m.1 - 1).max(m.0)
            } else {
                m.0
            }
        };
        // The first match past the place, then count more of them
        let first = if forward {
            all.iter().position(|m| place(m) > at).map_or(len, |i| i as i32)
        } else {
            all.iter().rposition(|m| place(m) < at).map_or(-1, |i| i as i32)
        };
        let index = if forward { first + count.max(1) - 1 } else { first - count.max(1) + 1 };
        let wrapped = index < 0 || index >= len;
        if len == 0 || (wrapped && !self.opt.get().wrapscan) {
            self.message(true, &vim_cat!(b"E486: Pattern not found: ", pattern));
            return None;
        }
        let m = all[index.rem_euclid(len) as usize];
        self.report_match(pattern, forward, wrapped, index.rem_euclid(len) + 1, len);
        self.hl_active.set(true);
        self.highlight_search();
        if o.line {
            let line = self.iter_at(m.0).line().saturating_add(o.n);
            return Some(self.iter_line(line.clamp(0, self.last_line())));
        }
        let base = if o.end { (m.1 - 1).max(m.0) } else { m.0 };
        Some(self.iter_at(base.saturating_add(o.n).clamp(0, self.char_count())))
    }
}

/// Matches highlighted at most
const MAX_MATCHES: i32 = 20000;
/// Lines highlighted around the match while the pattern is typed: more than
/// a screen
const TYPED_LINES: i32 = 300;

impl VimEngine {
    /// Highlight the matches again after a change: in the lines changed only
    pub fn highlight_changes(&self) {
        let changed = self.changed.get();
        let last = self.shared.last_pat.borrow().clone();
        let (Some((from, to)), Some(z)) = (changed, last) else { return self.highlight_search() };
        // A match may go over a line break
        let many_lines = [&b"\\n"[..], b"\\_", b"\\s\\+$"].iter().any(|x| z.b().windows(x.len()).any(|w| w == *x));
        if many_lines || !self.opt.get().hlsearch {
            return self.highlight_search();
        }
        let lines = (self.iter_at(from).line(), self.iter_at(to).line());
        let re = self.compile(z.b(), true);
        tag_matches(self.gbuf(), re.as_ref(), &self.tag_search, MAX_MATCHES, Some(lines));
        self.highlight_done();
    }

    fn highlight_done(&self) {
        self.buffer_dirty.set(false);
        self.changed.set(None);
    }

    pub fn highlight_search(&self) {
        if self.global_depth.get() > 0 || self.replaying.get() > 0 {
            // Once, at the end of :g or of the macro
            self.buffer_dirty.set(true);
            self.highlight_all.set(true);
            return;
        }
        self.highlight_all.set(false);
        let last = self.shared.last_pat.borrow().clone();
        let pat = match &last {
            Some(z) if self.hl_active.get() && self.opt.get().hlsearch => z.b().to_vec(),
            _ => {
                self.remove_tag_everywhere(&self.tag_search);
                return;
            }
        };
        let re = self.compile(&pat, true);
        tag_matches(self.gbuf(), re.as_ref(), &self.tag_search, MAX_MATCHES, None);
        self.highlight_done();
    }

    pub fn word_under_cursor(&self) -> Option<(It, It)> {
        let p = self.cursor();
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
}

// ---------------------------------------------------------------------------
// Command line
// ---------------------------------------------------------------------------

impl VimEngine {
    fn history(&self, prompt: u32) -> &RefCell<Vec<Vec<u8>>> {
        if prompt == b':' as u32 {
            &self.shared.hist_cmd
        } else if prompt == b'=' as u32 {
            &self.shared.hist_expr
        } else {
            &self.shared.hist_search
        }
    }

    pub fn history_add(&self, prompt: u32, text: &[u8]) {
        let text = crate::glib::until_nul(text);
        if text.is_empty() {
            return;
        }
        let mut h = self.history(prompt).borrow_mut();
        if let Some(i) = h.iter().position(|x| x == text) {
            h.remove(i);
        }
        h.push(text.to_vec());
        if h.len() > 200 {
            h.remove(0);
        }
    }

    pub fn cmdline_open(&self, prompt: u32, text: Option<&[u8]>) {
        let text = crate::glib::until_nul(text.unwrap_or_default()).to_vec();
        let cur = self.cursor();
        self.cl_prompt.set(prompt);
        self.cl_count.set(0);
        self.cl_return_mode.set(if self.mode.get() == VimMode::Cmdline { VimMode::Normal } else { self.mode.get() });
        self.cl_origin.set(cur.off());
        self.hist_pos.set(self.history(prompt).borrow().len() as i32);
        *self.cl_prefill.borrow_mut() = Some(text.clone());
        self.mode.set(VimMode::Cmdline);
        // Set before the host runs (it may read it)
        self.cl_internal.set(false);
        if self.replaying.get() > 0 || !self.host().cmdline_open(prompt, &text) {
            self.cl_internal.set(true);
            *self.cl_text.borrow_mut() = text;
            self.cl_left.set(0);
        }
        self.state_changed();
    }

    fn clear_incsearch(&self) {
        self.remove_tag_everywhere(&self.tag_incsearch);
    }

    fn close_cmdline(&self) {
        self.cl_prompt.set(0);
        self.mode.set(self.cl_return_mode.get());
        self.clear_incsearch();
    }

    fn restore_origin(&self) {
        let it = self.iter_at(self.cl_origin.get());
        self.place_cursor(&it);
    }

    fn record_cmdline(&self, text: &[u8], end_key: u32) {
        if self.shared.rec_reg.get() == 0 || self.replaying.get() > 0 || self.cl_internal.get() {
            return;
        }
        let mut typed = text;
        let prefill = self.cl_prefill.borrow().clone();
        if let Some(pre) = &prefill {
            if text.starts_with(pre) {
                typed = &text[pre.len()..];
            }
        }
        let typed = typed.to_vec();
        self.shared.rec.borrow_mut().extend_from_slice(&typed);
        push_char(&mut self.shared.rec.borrow_mut(), end_key);
    }

    /// The host's command line was submitted (Enter)
    pub fn cmdline_submit(&self, text: &[u8]) {
        if self.mode.get() != VimMode::Cmdline {
            return;
        }
        let text = until_nul(text).to_vec();
        let prompt = self.cl_prompt.get();
        self.record_cmdline(&text, KEY_CR);
        self.restore_origin();
        self.close_cmdline();
        if prompt == b'=' as u32 {
            self.history_add(prompt, &text);
            self.insert_value(&text);
            self.state_changed();
            return;
        }
        if prompt == b':' as u32 {
            self.history_add(b':' as u32, &text);
            let filter = self.cl_filter.take();
            let beeped = self.beeped.replace(false);
            self.ex_line(&text);
            // !{motion}cmd: . repeats it with the same command
            let prefill = self.cl_prefill.borrow().clone().unwrap_or_default();
            if let Some((cmd, typed)) = filter.zip(text.strip_prefix(prefill.as_slice())).filter(|_| !self.beeped.get())
            {
                let mut typed = typed.to_vec();
                push_char(&mut typed, KEY_CR);
                self.start_recording_dot(&cmd, Some(&typed));
            }
            self.beeped.set(self.beeped.get() || beeped);
            self.refresh_highlight();
            self.state_changed();
            return;
        }
        let last = self.shared.last_pat.borrow().clone();
        let (typed, offset) = split_search(&text, prompt as u8);
        let again = typed.is_empty();
        let star = again && self.shared.last_star.get();
        let pat = if again {
            match &last {
                Some(z) => z.b().to_vec(),
                None => {
                    self.message(true, b"E35: No previous regular expression");
                    self.cl_has_op.set(false);
                    self.state_changed();
                    return;
                }
            }
        } else {
            typed
        };
        self.history_add(b'/' as u32, if text.is_empty() { &pat } else { &text });
        *self.shared.last_pat.borrow_mut() = Some(Z::new(&pat));
        self.shared.last_offset.set(offset);
        self.shared.last_star.set(star);
        self.shared.last_fwd.set(prompt == b'/' as u32);
        let from = self.cursor();
        match self.search_offset(&pat, self.shared.last_fwd.get(), self.cl_count.get(), &from, false) {
            Some(m) => self.run_motion_after_search(&m),
            None => self.cl_has_op.set(false),
        }
        self.state_changed();
    }

    /// The host's command line was cancelled (Esc)
    pub fn cmdline_cancel(&self) {
        if self.mode.get() != VimMode::Cmdline {
            return;
        }
        if self.shared.rec_reg.get() != 0 && self.replaying.get() == 0 && !self.cl_internal.get() {
            push_char(&mut self.shared.rec.borrow_mut(), KEY_ESC);
        }
        self.restore_origin();
        self.close_cmdline();
        self.cl_has_op.set(false);
        self.cl_filter.set(None);
        self.highlight_search();
        if self.mode.get().is_visual() {
            self.update_visual();
        }
        self.state_changed();
    }

    /// The host's command line text changed (incremental search)
    pub fn cmdline_changed(&self, text: &[u8]) {
        if self.mode.get() != VimMode::Cmdline
            || (self.cl_prompt.get() != b'/' as u32 && self.cl_prompt.get() != b'?' as u32)
        {
            return;
        }
        if !self.opt.get().incsearch {
            return;
        }
        self.clear_incsearch();
        self.restore_origin();
        let (text, _) = split_search(until_nul(text), self.cl_prompt.get() as u8);
        let text = text.as_slice();
        if text.is_empty() {
            self.highlight_search();
            self.state_changed();
            return;
        }
        let Some(re) = self.compile(text, true) else { return };
        let from = self.cursor();
        let mut wrapped = false;
        if let Some((ms, me)) = regex_search(
            self.gbuf(),
            &re,
            &from,
            self.cl_prompt.get() == b'/' as u32,
            self.opt.get().wrapscan,
            &mut wrapped,
        ) {
            self.buf.apply_tag(&self.tag_incsearch, &ms.0, &me.0);
            self.place_cursor(&ms);
        }
        if self.opt.get().hlsearch {
            // Here only: the whole text once the pattern is typed
            let line = self.cursor_line();
            self.remove_tag_everywhere(&self.tag_search);
            tag_matches(
                self.gbuf(),
                Some(&re),
                &self.tag_search,
                MAX_MATCHES,
                Some((line - TYPED_LINES, line + TYPED_LINES)),
            );
        }
        drop(re);
        self.state_changed();
    }

    /// The older (dir < 0) or newer history entry starting with prefix (None:
    /// no more)
    pub fn cmdline_history(&self, dir: i32, prefix: &[u8]) -> Option<Vec<u8>> {
        let h = self.history(self.cl_prompt.get()).borrow().clone();
        let mut pos = self.hist_pos.get();
        let pre = until_nul(prefix);
        loop {
            pos += if dir < 0 { -1 } else { 1 };
            if pos < 0 {
                return None;
            }
            if pos >= h.len() as i32 {
                if self.hist_pos.get() >= h.len() as i32 {
                    return None;
                }
                self.hist_pos.set(h.len() as i32);
                return Some(pre.to_vec());
            }
            let entry = &h[pos as usize];
            if entry.starts_with(pre) {
                self.hist_pos.set(pos);
                return Some(entry.clone());
            }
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

impl VimEngine {
    fn resolve_address(&self, a: &Addr, base: i32) -> Result<i32, VimError> {
        let last = self.last_line();
        let l;
        match a.kind {
            AddrKind::Number => l = a.number.wrapping_sub(1),
            AddrKind::Current | AddrKind::None => l = base,
            AddrKind::Last => l = last,
            AddrKind::Mark => match self.get_mark(a.mark) {
                Some(it) => l = it.line(),
                None => return Err("E20: Mark not set".into()),
            },
            _ => {
                let pat = match &a.pattern {
                    Some(p) => {
                        *self.shared.last_pat.borrow_mut() = Some(Z::new(p));
                        self.shared.last_star.set(false);
                        self.shared.last_pat.borrow().as_ref().map(|z| z.b().to_vec()).unwrap_or_default()
                    }
                    None => match self.shared.last_pat.borrow().as_ref() {
                        Some(z) => z.b().to_vec(),
                        None => return Err("E35: No previous regular expression".into()),
                    },
                };
                let fwd = a.kind == AddrKind::SearchFwd || a.kind == AddrKind::SearchNext;
                let Some(re) = self.compile(&pat, true) else {
                    return Err(vim_cat!(b"E486: Pattern not found: ", pat).into());
                };
                let mut from = self.iter_line(base);
                if fwd {
                    from.line_end();
                }
                let mut wrapped = false;
                let found = regex_search(self.gbuf(), &re, &from, fwd, self.opt.get().wrapscan, &mut wrapped);
                match found {
                    Some((ms, _)) => l = ms.line(),
                    None => return Err(vim_cat!(b"E486: Pattern not found: ", pat).into()),
                }
            }
        }
        Ok(l.wrapping_add(a.offset))
    }

    /// Lines of the range (0-based); default: the current line
    pub fn resolve_range(&self, c: &Cmd) -> Result<(i32, i32), VimError> {
        let cur = self.cursor_line();
        if c.naddr == 0 {
            return Ok((cur, cur));
        }
        let a = self.resolve_address(&c.addr[0], cur)?;
        let b = if c.naddr == 1 { a } else { self.resolve_address(&c.addr[1], if c.semicolon { a } else { cur })? };
        Ok((a.min(b), a.max(b)))
    }
}

// ---------------------------------------------------------------------------
// :substitute
// ---------------------------------------------------------------------------

impl VimEngine {
    fn do_substitute(&self, mut l1: i32, mut l2: i32, pattern: &[u8], rep: &[u8], flags: &[u8], count: i32) {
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
        if ask && !count_only && self.global_depth.get() > 0 {
            // Its answers come later, :global goes on at once
            self.message(true, b"The c flag of :s cannot be used in :global");
            return;
        }
        let last = self.last_line();
        if count > 0 {
            l1 = l2;
            l2 = l1.wrapping_add(count - 1).min(last);
        }
        if l1 < 0 || l2 > last {
            self.message(true, b"E16: Invalid range");
            return;
        }
        let ic = if icase >= 0 { icase == 1 } else { self.opt.get().ignorecase };
        let sc = if icase >= 0 { false } else { self.opt.get().smartcase };
        let Some(re) = regex_compile(pattern, ic, sc) else {
            self.message(true, &vim_cat!(b"E486: Invalid pattern: ", pattern));
            return;
        };
        let rs = self.iter_line(l1);
        let mut rt = self.iter_line(l2);
        rt.line_end();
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
                let len = utf8_strlen(&text[ms as usize..me as usize]) as i32;
                edits.push(SubEdit { start: chars, end: chars + len, line: line_idx, text: t });
            }
            let _ = mi.next();
        }
        drop(mi);
        drop(re);
        let n = edits.len() as i32;
        let s_of = |k: i32| if k == 1 { b"".as_slice() } else { b"s" };
        if n == 0 {
            // In :global, a line without a match is no error
            if !no_error && self.global_depth.get() == 0 {
                self.message(true, &vim_cat!(b"E486: Pattern not found: ", pattern));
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
            self.message(false, &msg);
        } else if ask {
            self.begin_change(); // one undo step for all the answers
            self.confirm_stale.set(false);
            *self.confirm.borrow_mut() = Some(Confirm { edits, last_line: -1, ..Default::default() });
            self.confirm_ask();
        } else {
            let mut last_mark: Option<gtk4::TextMark> = None;
            for ed in edits.iter().rev() {
                let mut a = self.iter_at(ed.start);
                let mut b = self.iter_at(ed.end);
                self.delete(&mut a, &mut b);
                if last_mark.is_none() {
                    last_mark = Some(self.create_mark(&a));
                }
                self.insert_text(&mut a, &ed.text);
            }
            if let Some(last_mark) = last_mark {
                let lm = self.mark_iter(&last_mark);
                self.set_mark(b'.' as u32, &lm);
                self.set_cursor_line(lm.line(), true);
                self.delete_mark(&last_mark);
            }
            self.report_substitutions(n, lines_changed);
        }
    }

    /// "3 substitutions on 2 lines", from three on; false: nothing said
    fn report_substitutions(&self, n: i32, lines: i32) -> bool {
        if lines <= 2 && n <= 2 {
            return false;
        }
        let s_of = |k: i32| if k == 1 { b"".as_slice() } else { b"s" };
        self.message(
            false,
            &vim_cat!(n.to_string(), b" substitution", s_of(n), b" on ", lines.to_string(), b" line", s_of(lines)),
        );
        true
    }
}

// ---------------------------------------------------------------------------
// :substitute with the c flag: a question per match
// ---------------------------------------------------------------------------

impl VimEngine {
    /// Show the match asked about and the question
    fn confirm_ask(&self) {
        let shown = self
            .confirm
            .borrow()
            .as_ref()
            .and_then(|c| c.edits.get(c.at).map(|ed| (ed.start + c.delta, ed.end + c.delta, ed.text.clone())));
        let Some((start, end, text)) = shown else { return };
        self.clear_incsearch();
        let (s, t) = (self.iter_at(start), self.iter_at(end));
        self.buf.apply_tag(&self.tag_incsearch, &s.0, &t.0);
        self.place_cursor(&s);
        self.state_changed();
        self.message(false, &vim_cat!(b"replace with ", to_display(&text), b" (y/n/a/q/l/^E/^Y)?"));
    }

    /// Replace the match asked about and go to the next one
    fn confirm_replace(&self) {
        let Some(mut c) = self.confirm.take() else { return };
        if let Some(ed) = c.edits.get(c.at) {
            let start = ed.start + c.delta;
            let (mut a, mut b) = (self.iter_at(start), self.iter_at(ed.end + c.delta));
            self.delete(&mut a, &mut b);
            self.insert_text(&mut a, &ed.text);
            c.delta += (a.off() - start) - (ed.end - ed.start);
            c.done += 1;
            if ed.line != c.last_line {
                c.lines += 1;
                c.last_line = ed.line;
            }
            c.last = Some(start);
            c.at += 1;
        }
        *self.confirm.borrow_mut() = Some(c);
    }

    /// An answer to the question; false: a key for the application
    pub fn confirm_key(&self, key: u32) -> bool {
        let left = |e: &VimEngine| e.confirm.borrow().as_ref().is_some_and(|c| c.at < c.edits.len());
        match key {
            _ if key == b'y' as u32 => self.confirm_replace(),
            _ if key == b'n' as u32 => {
                if let Some(c) = self.confirm.borrow_mut().as_mut() {
                    c.at += 1;
                }
            }
            _ if key == b'a' as u32 => {
                while left(self) {
                    self.confirm_replace();
                }
            }
            _ if key == b'l' as u32 => {
                self.confirm_replace();
                self.confirm_done();
                return true;
            }
            _ if key == b'q' as u32 || key == KEY_ESC || key == ctrl(b'c') => {
                self.confirm_done();
                return true;
            }
            _ if key == ctrl(b'e') || key == ctrl(b'y') => {
                self.host().scroll(ScrollCursor::Lines, if key == ctrl(b'e') { 1 } else { -1 });
                return true;
            }
            _ => return !is_ctrl(key) || key == ctrl(b'w'), // asked again by the text still shown
        }
        if left(self) {
            self.confirm_ask();
        } else {
            self.confirm_done();
        }
        true
    }

    /// The questions are answered: the commands after "|" run
    fn confirm_done(&self) {
        let next = self.confirm.borrow_mut().as_mut().map(|c| std::mem::take(&mut c.next)).unwrap_or_default();
        self.confirm_end();
        if !next.is_empty() {
            self.ex_chain(&next);
            self.state_changed();
        }
    }

    /// No more questions: the replacements done are one undo step
    pub fn confirm_end(&self) {
        let Some(c) = self.confirm.take() else { return };
        self.clear_incsearch();
        if let Some(last) = c.last {
            let it = self.iter_at(last);
            self.set_mark(b'.' as u32, &it);
            self.set_cursor_line(it.line(), true);
        } else {
            self.clamp_cursor();
            self.remember_column();
        }
        self.end_change();
        if !self.report_substitutions(c.done, c.lines) {
            self.message(false, b""); // the question goes away
        }
        self.highlight_search();
        self.state_changed();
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

pub fn parse_count(s: &[u8]) -> i32 {
    let mut i = 0;
    while i < s.len() && s[i] == b' ' {
        i += 1;
    }
    if i >= s.len() || !s[i].is_ascii_digit() {
        return 0;
    }
    atoi(&s[i..])
}

impl VimEngine {
    pub fn ex_substitute(&self, c: &Cmd, l1: i32, l2: i32) {
        let name = c.name.as_slice();
        let (pattern, rep, rest): (Vec<u8>, Vec<u8>, Vec<u8>);
        let split = if name == b"substitute" { split_pattern(&c.args, true) } else { None };
        if let Some((p, r, rs)) = split {
            let p = if p.is_empty() {
                self.shared.last_pat.borrow().as_ref().map(|z| z.b().to_vec()).unwrap_or_default()
            } else {
                p
            };
            pattern = p;
            rep = expand_tilde(&r.unwrap_or_default(), self.shared.sub_rep.borrow().as_deref());
            rest = rs;
        } else {
            // :s [flags], :&, :&&, :~ repeat the last substitution
            let mut r = c.args.clone();
            if name == b"&&" {
                r = vim_cat!(b"&", r);
            }
            let p = if name == b"~" {
                self.shared.last_pat.borrow().as_ref().map(|z| z.b().to_vec())
            } else {
                self.shared.sub_pat.borrow().clone()
            };
            let (Some(p), Some(sr)) = (p, self.shared.sub_rep.borrow().clone()) else {
                self.message(true, b"E35: No previous regular expression");
                return;
            };
            pattern = p;
            rep = sr;
            rest = r;
        }
        if pattern.is_empty() {
            self.message(true, b"E35: No previous regular expression");
            return;
        }
        let mut flags = Vec::new();
        let mut r = 0;
        if rest.first() == Some(&b'&') {
            flags.extend_from_slice(self.shared.sub_flags.borrow().as_deref().unwrap_or_default());
            r += 1;
        }
        while r < rest.len() && b"gcenriI#lp".contains(&rest[r]) {
            flags.push(rest[r]);
            r += 1;
        }
        let count = parse_count(&rest[r..]);
        *self.shared.sub_pat.borrow_mut() = Some(pattern.clone());
        *self.shared.sub_rep.borrow_mut() = Some(rep.clone());
        *self.shared.sub_flags.borrow_mut() = Some(flags.clone());
        *self.shared.last_pat.borrow_mut() = Some(Z::new(&pattern));
        self.shared.last_star.set(false);
        self.hl_active.set(true);
        self.do_substitute(l1, l2, &pattern, &rep, &flags, count);
        self.highlight_search();
    }

    pub fn substitute_repeat(&self, l1: i32, l2: i32, keep_flags: bool, _whole: bool) {
        let (Some(pat), Some(rep)) = (self.shared.sub_pat.borrow().clone(), self.shared.sub_rep.borrow().clone())
        else {
            self.message(true, b"E35: No previous regular expression");
            return;
        };
        let flags = if keep_flags { self.shared.sub_flags.borrow().clone().unwrap_or_default() } else { Vec::new() };
        self.begin_user_action();
        self.do_substitute(l1, l2, &pat, &rep, &flags, 0);
        self.end_user_action();
    }
}

// ---------------------------------------------------------------------------
// :global
// ---------------------------------------------------------------------------

impl VimEngine {
    pub fn ex_global(&self, c: &Cmd, l1: i32, l2: i32, invert: bool) {
        if self.global_depth.get() > 0 {
            self.message(true, b"E147: Cannot do :global recursive");
            return;
        }
        let Some((pattern, _, rest)) = split_pattern(&c.args, false) else {
            self.message(true, b"E476: Invalid command");
            return;
        };
        let pattern = if pattern.is_empty() {
            self.shared.last_pat.borrow().as_ref().map(|z| z.b().to_vec()).unwrap_or_default()
        } else {
            pattern
        };
        let Some(re) = self.compile(&pattern, false) else { return };
        *self.shared.last_pat.borrow_mut() = Some(Z::new(&pattern));
        self.shared.last_star.set(false);
        self.push_jump();
        let mut marks = Vec::new();
        for l in l1..=l2 {
            let hit = is_match(&re, &self.line_text(l));
            if hit != invert {
                let it = self.iter_line(l);
                marks.push(self.create_mark(&it));
            }
        }
        drop(re);
        let cmd: &[u8] = if rest.is_empty() { b"p" } else { &rest };
        self.global_depth.set(self.global_depth.get() + 1);
        for m in &marks {
            let mut it = self.mark_iter(m);
            it.set_line_off(0);
            self.place_cursor(&it);
            self.ex_line(cmd);
        }
        self.global_depth.set(self.global_depth.get() - 1);
        if self.highlight_all.get() || self.hl_active.get() {
            self.highlight_search(); // the pattern is another one
        }
        for m in &marks {
            self.delete_mark(m);
        }
        if marks.is_empty() {
            self.message(true, &vim_cat!(b"E486: Pattern not found: ", pattern));
        }
    }
}
