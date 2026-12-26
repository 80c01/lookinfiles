//! Vim engine: the Ex commands other than :substitute and :global, and
//! vim_engine_ex() (vim_engine_ex.c)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_engine_ex::parse_count;
use super::vim_engine_shell::{dirname, path_bytes, path_is_absolute, path_of};
use super::vim_error::VimError;
use super::vim_ex::{parse as ex_parse, Cmd};
use super::vim_keys::{ctrl, to_display};
use super::vim_text::{find_prev_char, get_char, next, push_char};
use crate::glib::{ascii_casecmp, ascii_strtoll, atoi, strip, until_nul};
use crate::vim::vim_engine::RegOp;
use crate::vim::vim_engine::RegType;
use crate::vim::vim_engine::VimMode;
use crate::vim::vim_text::push_n;
use crate::vim_cat;
use std::cmp::Ordering;

impl VimEngine {
    fn feed_one(&self, key: u32) {
        self.feed_internal(&utf8(key));
    }
}

/// "[x] [count]" arguments of :d and :y
fn reg_and_count(args: &[u8]) -> (u32, i32) {
    let mut p = 0;
    while p < args.len() && args[p] == b' ' {
        p += 1;
    }
    let mut reg = 0;
    if p < args.len() && !args[p].is_ascii_digit() {
        reg = args[p] as u32;
        p += 1;
    }
    (reg, parse_count(&args[p..]))
}

impl VimEngine {
    fn target_line(&self, args: &[u8]) -> Result<i32, VimError> {
        let t = ex_parse(args)?;
        if t.naddr == 0 {
            return Err("E14: Invalid address".into());
        }
        self.resolve_range(&t).map(|(_, l2)| l2)
    }

    fn lines_with_newline(&self, l1: i32, l2: i32) -> Vec<u8> {
        let mut s = Vec::new();
        for l in l1..=l2 {
            s.extend_from_slice(&self.line_text(l));
            s.push(b'\n');
        }
        s
    }
}

fn compare_lines(x: &[u8], y: &[u8], flags: &[u8]) -> Ordering {
    if flags.contains(&b'n') {
        let num = |s: &[u8]| s.iter().position(|&c| c.is_ascii_digit() || c == b'-');
        let (px, py) = (num(x), num(y));
        if px.is_some() != py.is_some() {
            return if px.is_some() { Ordering::Greater } else { Ordering::Less };
            // lines without number first
        }
        let vx = px.map_or(0, |p| ascii_strtoll(&x[p..]).0);
        let vy = py.map_or(0, |p| ascii_strtoll(&y[p..]).0);
        return vx.cmp(&vy);
    }
    if flags.contains(&b'i') {
        return ascii_casecmp(x, y);
    }
    x.cmp(y)
}

impl VimEngine {
    fn ex_sort(&self, l1: i32, l2: i32, reverse: bool, flags: &[u8]) {
        let mut lines: Vec<Vec<u8>> = (l1..=l2).map(|l| self.line_text(l)).collect();
        lines.sort_by(|a, b| compare_lines(a, b, flags));
        let unique = flags.contains(&b'u');
        let mut out = Vec::new();
        let mut prev: Option<usize> = None;
        let mut kept = 0;
        for i in 0..lines.len() {
            let idx = if reverse { lines.len() - 1 - i } else { i };
            let t = &lines[idx];
            if unique {
                if let Some(p) = prev {
                    if compare_lines(&lines[p], t, flags) == Ordering::Equal {
                        continue;
                    }
                }
            }
            if kept > 0 {
                out.push(b'\n');
            }
            out.extend_from_slice(t);
            prev = Some(idx);
            kept += 1;
        }
        let mut s = self.iter_line(l1);
        let mut t = self.iter_line(l2);
        t.line_end();
        self.delete(&mut s, &mut t);
        self.insert_text(&mut s, &out);
        self.set_cursor_line(l1, true);
    }

    fn ex_retab(&self, l1: i32, l2: i32, args: &[u8]) {
        let old_ts = self.opt.get().tabstop;
        let mut new_ts = parse_count(args);
        if new_ts <= 0 {
            new_ts = old_ts;
        }
        let et = self.opt.get().expandtab;
        for l in l1..=l2 {
            let text = self.line_text(l);
            if !text.contains(&b'\t') && et {
                continue;
            }
            // Expand tabs with the old tabstop, then rebuild the indent
            let mut expanded = Vec::new();
            let mut v = 0;
            let mut leading = true;
            let mut indent = 0;
            let mut i = 0;
            while i < text.len() && text[i] != 0 {
                let ch = get_char(&text, i);
                if ch == b'\t' as u32 && (et || leading) {
                    let w = old_ts - (v % old_ts);
                    push_n(&mut expanded, b' ', w);
                    v += w;
                } else {
                    if ch != b' ' as u32 && ch != b'\t' as u32 {
                        leading = false;
                    }
                    push_char(&mut expanded, ch);
                    v += 1;
                }
                if leading {
                    indent = v;
                }
                i = next(&text, i);
            }
            let mut out = Vec::new();
            if !et {
                push_n(&mut out, b'\t', indent / new_ts);
                push_n(&mut out, b' ', indent % new_ts);
            } else {
                push_n(&mut out, b' ', indent);
            }
            let body = until_nul(&expanded);
            let mut skipped = 0;
            while (skipped as usize) < body.len() && body[skipped as usize] == b' ' && skipped < indent {
                skipped += 1;
            }
            out.extend_from_slice(&body[skipped as usize..]);
            if out != until_nul(&text) {
                let mut s = self.iter_line(l);
                let mut t = s;
                t.line_end();
                self.delete(&mut s, &mut t);
                self.insert_text(&mut s, &out);
            }
        }
        self.opt.set(VimOptions { tabstop: new_ts, ..self.opt.get() });
    }
}

fn display_text(text: &[u8], max: usize) -> Vec<u8> {
    let shown = to_display(text);
    let mut s = Vec::new();
    for &c in until_nul(&shown) {
        if c == b'\n' {
            s.extend_from_slice(b"^J");
        } else {
            s.push(c);
        }
    }
    if s.len() > max {
        let cut = find_prev_char(&s, max).unwrap_or(max);
        s.truncate(cut);
        s.extend_from_slice("…".as_bytes());
    }
    s
}

impl VimEngine {
    fn ex_registers(&self, filter: &[u8]) {
        let mut out = b"Type Name Content".to_vec();
        for &p in b"\"0123456789abcdefghijklmnopqrstuvwxyz-.:/+*" {
            if !filter.is_empty() && !filter.contains(&p) {
                continue;
            }
            let Some((text, ty)) = self.reg_get(p as u32) else { continue };
            if text.is_empty() {
                continue;
            }
            let shown = display_text(&text, 70);
            let t = if ty == RegType::Line {
                b'l'
            } else if ty == RegType::Block {
                b'b'
            } else {
                b'c'
            };
            out.extend_from_slice(&vim_cat!(b"\n  ", [t], b"  \"", [p], b"   ", shown));
        }
        self.message(false, &out);
    }

    fn ex_marks(&self) {
        let mut out = b"mark line  col file/text".to_vec();
        for &p in b"'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ\"[]^.<>" {
            let Some(it) = self.get_mark(p as u32) else { continue };
            let line = self.line_text(it.line());
            let shown = display_text(strip(&line), 50);
            let row = format!(" {} {:6} {:4} ", p as char, it.line() + 1, it.line_off());
            out.extend_from_slice(&vim_cat!(b"\n", row, shown));
        }
        self.message(false, &out);
    }

    fn ex_jumps(&self) {
        let mut out = b" jump line  col text".to_vec();
        let n = self.jumps.borrow().len() as i32;
        for i in (n - 20).max(0)..n {
            let m = self.jumps.borrow()[i as usize].clone();
            let it = self.mark_iter(&m);
            let line = self.line_text(it.line());
            let shown = display_text(strip(&line), 50);
            let row = format!("{:4} {:5} {:4} ", (self.jump_pos.get() - i).abs(), it.line() + 1, it.line_off());
            out.extend_from_slice(&vim_cat!(b"\n", row, shown));
        }
        self.message(false, &out);
    }
}

// :set

/// An option of `:set`: where its value is
#[derive(Clone, Copy)]
enum OptField {
    Bool(fn(&mut VimOptions) -> &mut bool),
    Int(fn(&mut VimOptions) -> &mut i32),
    /// clipboard: whether it is unnamedplus
    Clipboard(fn(&mut VimOptions) -> &mut bool),
}

struct OptDef {
    name: &'static [u8],
    abbr: &'static [u8],
    field: OptField,
}

const OPTIONS: &[OptDef] = &[
    OptDef { name: b"ignorecase", abbr: b"ic", field: OptField::Bool(|o| &mut o.ignorecase) },
    OptDef { name: b"smartcase", abbr: b"scs", field: OptField::Bool(|o| &mut o.smartcase) },
    OptDef { name: b"hlsearch", abbr: b"hls", field: OptField::Bool(|o| &mut o.hlsearch) },
    OptDef { name: b"incsearch", abbr: b"is", field: OptField::Bool(|o| &mut o.incsearch) },
    OptDef { name: b"wrapscan", abbr: b"ws", field: OptField::Bool(|o| &mut o.wrapscan) },
    OptDef { name: b"expandtab", abbr: b"et", field: OptField::Bool(|o| &mut o.expandtab) },
    OptDef { name: b"autoindent", abbr: b"ai", field: OptField::Bool(|o| &mut o.autoindent) },
    OptDef { name: b"autoread", abbr: b"ar", field: OptField::Bool(|o| &mut o.autoread) },
    OptDef { name: b"fixendofline", abbr: b"fixeol", field: OptField::Bool(|o| &mut o.fixendofline) },
    OptDef { name: b"shiftwidth", abbr: b"sw", field: OptField::Int(|o| &mut o.shiftwidth) },
    OptDef { name: b"tabstop", abbr: b"ts", field: OptField::Int(|o| &mut o.tabstop) },
    OptDef { name: b"softtabstop", abbr: b"sts", field: OptField::Int(|o| &mut o.softtabstop) },
    OptDef { name: b"textwidth", abbr: b"tw", field: OptField::Int(|o| &mut o.textwidth) },
    OptDef { name: b"scrolloff", abbr: b"so", field: OptField::Int(|o| &mut o.scrolloff) },
    OptDef { name: b"timeoutlen", abbr: b"tm", field: OptField::Int(|o| &mut o.timeoutlen) },
    OptDef { name: b"clipboard", abbr: b"cb", field: OptField::Clipboard(|o| &mut o.unnamedplus) },
];

impl OptDef {
    fn is_bool(&self) -> bool {
        matches!(self.field, OptField::Bool(_))
    }
}

/// The new value of a number option: `:set name=v`, `+=`, `-=`, `^=`
fn int_value(o: &OptDef, old: i32, op: u8, v: i32) -> i32 {
    let v = match op {
        b'+' => old.wrapping_add(v),
        b'-' => old.wrapping_sub(v),
        b'^' => old.wrapping_mul(v),
        _ => v,
    };
    match o.name {
        b"softtabstop" => v.max(-1),
        b"tabstop" if v <= 0 => 8,
        _ => v.max(0),
    }
}

fn find_option(name: &[u8]) -> Option<&'static OptDef> {
    OPTIONS.iter().find(|o| o.name == name || o.abbr == name)
}

impl VimEngine {
    fn option_value(&self, o: &OptDef) -> Vec<u8> {
        let opts = &mut self.opt.get();
        match o.field {
            OptField::Bool(f) => vim_cat!(if *f(opts) { b"".as_slice() } else { b"no" }, o.name),
            OptField::Int(f) => vim_cat!(o.name, b"=", f(opts).to_string()),
            OptField::Clipboard(f) => vim_cat!(b"clipboard=", if *f(opts) { b"unnamedplus".as_slice() } else { b"" }),
        }
    }

    /// :set; local: :setlocal, not for the next files
    fn ex_set(&self, args: &[u8], local: bool) {
        if args.is_empty() || args == b"all" {
            let mut out = Vec::new();
            for o in OPTIONS {
                if !out.is_empty() {
                    out.extend_from_slice(b"  ");
                }
                out.extend_from_slice(&self.option_value(o));
            }
            self.message(false, &out);
            return;
        }
        let mut shown = Vec::new();
        for w in args.split(|&c| c == b' ') {
            if w.is_empty() {
                continue;
            }
            let mut name = w.to_vec();
            let mut value: Option<Vec<u8>> = None;
            let mut op = 0u8;
            if let Some(eq) = name.iter().position(|&c| c == b'=' || c == b':') {
                value = Some(name[eq + 1..].to_vec());
                if eq > 0 && matches!(name[eq - 1], b'+' | b'-' | b'^') {
                    op = name[eq - 1];
                    name.truncate(eq - 1);
                } else {
                    op = b'=';
                    name.truncate(eq);
                }
            }
            let len = name.len();
            let query = len > 0 && name[len - 1] == b'?';
            let toggle = len > 0 && name[len - 1] == b'!';
            if query || toggle {
                name.truncate(len - 1);
            }
            let (mut neg, mut inv) = (false, false);
            let mut o = find_option(&name);
            if o.is_none() && name.starts_with(b"no") {
                o = find_option(&name[2..]).filter(|o| o.is_bool());
                neg = o.is_some();
            }
            if o.is_none() && name.starts_with(b"inv") {
                o = find_option(&name[3..]).filter(|o| o.is_bool());
                inv = o.is_some();
            }
            let Some(o) = o else {
                // Options of the view (number, wrap, mode...) belong to the host
                let r = host_ex(self, b"set", false, w, true);
                let (handled, err) = r.unwrap_or((false, None));
                if !handled {
                    match err {
                        Some(err) => self.message(true, err.message().as_bytes()),
                        None => self.message(true, &vim_cat!(b"E518: Unknown option: ", w)),
                    }
                    break;
                }
                if !local && !w.ends_with(b"?") && !w.ends_with(b"!") && !w.starts_with(b"inv") {
                    let mut sets = self.shared.view_sets.borrow_mut();
                    sets.retain(|s| s != w);
                    sets.push(w.to_vec());
                }
                continue;
            };
            let mut opts = self.opt.get();
            let shows = query || (!o.is_bool() && value.is_none());
            if shows {
                if !shown.is_empty() {
                    shown.extend_from_slice(b"  ");
                }
                shown.extend_from_slice(&self.option_value(o));
            }
            // The next files take the value too
            let mut next = self.shared.options.get();
            match o.field {
                OptField::Bool(f) | OptField::Clipboard(f) => {
                    let old = *f(&mut opts);
                    let new = match &value {
                        _ if shows => old,
                        Some(v) if !o.is_bool() => v.windows(7).any(|x| x == b"unnamed"),
                        _ if toggle || inv => !old,
                        _ => !neg,
                    };
                    *f(&mut opts) = new;
                    *f(&mut next) = new;
                }
                OptField::Int(f) => {
                    let old = *f(&mut opts);
                    let new =
                        if shows { old } else { int_value(o, old, op, atoi(value.as_deref().unwrap_or_default())) };
                    *f(&mut opts) = new;
                    *f(&mut next) = new;
                }
            }
            self.opt.set(opts);
            if !local {
                self.shared.options.set(next);
            }
            if !query {
                host_ex(self, b"set", false, w, false);
            }
        }
        if !shown.is_empty() {
            self.message(false, &vim_cat!(b"  ", shown));
        }
        self.hl_active.set(self.hl_active.get() && self.opt.get().hlsearch);
        self.highlight_search();
    }

    fn ex_normal(&self, c: &Cmd, l1: i32, l2: i32) {
        let keys = c.args.clone();
        if keys.is_empty() {
            return;
        }
        if c.naddr == 0 {
            self.feed_internal(&keys);
            self.reset();
            return;
        }
        let mut marks = Vec::new();
        for l in l1..=l2 {
            let it = self.iter_line(l);
            marks.push(self.create_mark(&it));
        }
        for m in &marks {
            let mut it = self.mark_iter(m);
            it.set_line_off(0);
            self.place_cursor(&it);
            self.feed_internal(&keys);
            self.reset();
        }
        for m in &marks {
            self.delete_mark(m);
        }
    }

    fn ex_read(&self, c: &Cmd, l2: i32) {
        let mut is_cmd = c.bang;
        let mut arg: &[u8] = &c.args;
        let skip_blank = |a: &[u8]| -> usize { a.iter().position(|&x| x != b' ' && x != b'\t').unwrap_or(a.len()) };
        arg = &arg[skip_blank(arg)..];
        if !is_cmd && arg.first() == Some(&b'!') {
            is_cmd = true;
            arg = &arg[1..];
            arg = &arg[skip_blank(arg)..];
        }
        let content: Vec<u8>;
        let raw_len;
        if is_cmd {
            if arg.is_empty() {
                self.message(true, b"E471: Argument required");
                return;
            }
            let Some(out) = self.run_shell(arg, None) else { return };
            // strlen(out): the output up to a NUL
            content = until_nul(&out).to_vec();
            raw_len = content.len();
        } else {
            let mut path = arg.to_vec();
            if path.is_empty() {
                match self.host_file_name() {
                    Some(f) if !f.is_empty() => path = f,
                    _ => {
                        self.message(true, b"E32: No file name");
                        return;
                    }
                }
            }
            if !path_is_absolute(&path) {
                if let Some(f) = self.host_file_name().filter(|f| path_is_absolute(f)) {
                    let built = path_of(&dirname(&f)).join(path_of(&path));
                    path = path_bytes(&built);
                }
            }
            match gtk4::glib::file_get_contents(path_of(&path)) {
                Ok(data) => {
                    raw_len = data.len();
                    content = data.to_vec();
                }
                Err(_) => {
                    self.message(true, &vim_cat!(b"E484: Can't open file ", path));
                    return;
                }
            }
        }
        if content.first().is_none_or(|&c| c == 0) {
            return;
        }
        let content = if !crate::glib::utf8_valid(&content[..raw_len]) {
            crate::glib::make_valid(&content[..raw_len])
        } else {
            content
        };
        let content = until_nul(&content);
        let text = if content.ends_with(b"\n") { content.to_vec() } else { vim_cat!(content, b"\n") };
        self.put_lines(l2, &text);
        self.set_cursor_line((l2 + 1).max(0), true);
    }

    fn ex_print(&self, l1: i32, l2: i32) {
        let mut out = Vec::new();
        let mut l = l1;
        while l <= l2 && l <= l1 + 20 {
            if !out.is_empty() {
                out.push(b'\n');
            }
            out.extend_from_slice(&self.line_text(l));
            l += 1;
        }
        self.message(false, &out);
        self.set_cursor_line(l2, true);
    }

    /// vim_engine_ex() of bytes
    pub fn ex_line(&self, line: &[u8]) {
        let line = until_nul(line);
        let start = line.iter().position(|&c| c != b' ' && c != b':').unwrap_or(line.len());
        let trimmed = &line[start..];
        if trimmed.is_empty() {
            return;
        }
        if self.global_depth.get() == 0 {
            *self.shared.last_ex.borrow_mut() = Some(Z::new(trimmed));
        }
        self.ex_chain(line);
    }

    /// Run the commands of a line, separated by "|", up to the first that fails
    pub fn ex_chain(&self, line: &[u8]) {
        self.begin_user_action(); // one undo step
        self.run_chain(line);
        self.end_user_action();
    }

    fn run_chain(&self, line: &[u8]) {
        let mut line = line.to_vec();
        loop {
            let c = match ex_parse(&line) {
                Ok(c) => c,
                Err(err) => {
                    self.message(true, err.message().as_bytes());
                    return;
                }
            };
            let had_beeped = self.beeped.replace(false);
            // "| cmd": the empty command before it is not a jump
            if !(c.naddr == 0 && c.name.is_empty() && c.next.is_some()) {
                self.ex_command(&c);
            }
            let failed = self.beeped.get();
            self.beeped.set(failed || had_beeped);
            let Some(next) = c.next.filter(|n| !failed && n.iter().any(|&b| b != b' ' && b != b'\t')) else { return };
            if let Some(asking) = self.confirm.borrow_mut().as_mut() {
                asking.next = next;
                return;
            }
            // The next command would change this file, not the one now shown
            let leaves = matches!(c.name.as_slice(), b"tabnext" | b"tabprevious" | b"tag")
                || (c.name == b"edit" && !c.args.is_empty());
            if leaves {
                self.message(true, &vim_cat!(b"Not run after :", c.name, b": ", strip(&next)));
                return;
            }
            if matches!(c.name.as_slice(), b"quit" | b"qall" | b"close" | b"wq" | b"wqall" | b"xit" | b"xall") {
                return; // the tab closes
            }
            line = next;
        }
    }

    /// The lines command c acts on; None: a wrong range, told
    fn command_lines(&self, c: &Cmd) -> Option<(i32, i32)> {
        let name = c.name.as_slice();
        let whole_default = matches!(name, b"global" | b"vglobal" | b"sort" | b"retab");
        let (l1, mut l2);
        if c.naddr == 0 && whole_default {
            l1 = 0;
            l2 = self.last_line();
        } else {
            match self.resolve_range(c) {
                Ok((a, b)) => (l1, l2) = (a, b),
                Err(err) => {
                    self.message(true, err.message().as_bytes());
                    return None;
                }
            }
        }
        let last = self.last_line();
        let allow_zero = name == b"put" || name == b"read" || name.is_empty();
        if l2 > last || (l1 < 0 && !allow_zero) || l1 < -1 {
            if name.is_empty() {
                // :N past the end goes to the last line
                l2 = l2.clamp(0, last.max(0)).min(last);
            } else {
                self.message(true, b"E16: Invalid range");
                return None;
            }
        }
        Some((l1, l2))
    }

    /// :delete, :yank
    fn ex_delete_or_yank(&self, c: &Cmd, mut l1: i32, mut l2: i32) {
        let name = c.name.as_slice();
        let last = self.last_line();
        let (reg, count) = reg_and_count(&c.args);
        if count > 0 {
            l1 = l2;
            l2 = l1.wrapping_add(count - 1).min(last);
        }
        let n = l2 - l1 + 1;
        if name[0] == b'd' {
            self.push_jump();
            self.delete_lines(l1, l2, reg, true);
            if n > 2 {
                self.message(false, &vim_cat!(n.to_string(), b" fewer lines"));
            }
        } else {
            let text = self.lines_with_newline(l1, l2);
            self.reg_set(reg, &text, RegType::Line, RegOp::Yank);
            if n > 2 {
                self.message(false, &vim_cat!(n.to_string(), b" lines yanked"));
            }
        }
    }

    /// :put
    fn ex_put(&self, c: &Cmd, l2: i32) {
        let (reg, _) = reg_and_count(&c.args);
        match self.reg_get(reg) {
            None => self.message(true, b"E353: Nothing in register"),
            Some((t, _)) => {
                let text = if t.ends_with(b"\n") { t } else { vim_cat!(t, b"\n") };
                let after = if c.bang { l2 - 1 } else { l2 };
                self.put_lines(after, &text);
                let nl = text.iter().filter(|&&x| x == b'\n').count() as i32;
                self.set_cursor_line(after + nl, true);
            }
        }
    }

    /// :join
    fn ex_join(&self, c: &Cmd, mut l1: i32, mut l2: i32) {
        let last = self.last_line();
        let count = parse_count(&c.args);
        if count > 0 {
            l1 = l2;
            l2 = l1.wrapping_add(count - 1);
        } else if l1 == l2 {
            l2 = l1 + 1;
        }
        if l2 > last {
            l2 = last;
        }
        if l2 > l1 {
            self.join_lines(l1, l2, !c.bang);
            self.set_cursor_line(l1, true);
        }
    }

    /// :> and :<
    fn ex_shift(&self, c: &Cmd, mut l1: i32, mut l2: i32) {
        let name = c.name.as_slice();
        let last = self.last_line();
        let mut amount = 1;
        let mut p = 0;
        while p < c.args.len() && (c.args[p] == name[0] || c.args[p] == b' ') {
            if c.args[p] == name[0] {
                amount += 1;
            }
            p += 1;
        }
        let count = parse_count(&c.args[p..]);
        if count > 0 {
            l1 = l2;
            l2 = l1.wrapping_add(count - 1).min(last);
        }
        self.push_jump();
        self.shift_lines(l1, l2, if name[0] == b'>' { amount } else { -amount });
        self.set_cursor_line(l2, true);
    }

    /// :move, :copy
    fn ex_move_or_copy(&self, c: &Cmd, l1: i32, l2: i32) {
        let name = c.name.as_slice();
        let last = self.last_line();
        match self.target_line(&c.args) {
            Err(err) => self.message(true, err.message().as_bytes()),
            Ok(t) if t > last => self.message(true, b"E16: Invalid range"),
            Ok(t) if name[0] == b'm' && t >= l1 && t < l2 => {
                self.message(true, b"E134: Cannot move a range of lines into itself")
            }
            Ok(mut t) => {
                let text = self.lines_with_newline(l1, l2);
                let n = l2 - l1 + 1;
                if name[0] == b'm' {
                    if t != l2 && t != l1 - 1 {
                        self.delete_lines(l1, l2, b'_' as u32, false);
                        if t > l2 {
                            t -= n;
                        }
                        self.put_lines(t, &text);
                    }
                } else {
                    self.put_lines(t, &text);
                }
                self.set_cursor_line(t + n, true);
            }
        }
    }

    /// Run one command
    fn ex_command(&self, c: &Cmd) {
        let name = c.name.as_slice();
        let Some((l1, l2)) = self.command_lines(c) else { return };
        let last = self.last_line();

        let part = c.naddr > 0 && (l1 > 0 || l2 < last); // not the whole text
        if self.ex_map(name, c.bang, &c.args) {
            return;
        }
        self.begin_user_action();
        match name {
            b"" => {
                self.push_jump();
                self.set_cursor_line(l2.max(0), true);
            }
            b"substitute" | b"&" | b"&&" | b"~" => self.ex_substitute(c, l1, l2),
            b"global" | b"vglobal" => self.ex_global(c, l1, l2, c.bang || name[0] == b'v'),
            b"delete" | b"yank" => self.ex_delete_or_yank(c, l1, l2),
            b"put" => self.ex_put(c, l2),
            b"read" => self.ex_read(c, l2),
            b"move" | b"copy" => self.ex_move_or_copy(c, l1, l2),
            b"join" => self.ex_join(c, l1, l2),
            b">" | b"<" => self.ex_shift(c, l1, l2),
            b"normal" => self.ex_normal(c, l1, l2),
            b"sort" => self.ex_sort(l1, l2, c.bang, &c.args),
            b"nohlsearch" => {
                self.hl_active.set(false);
                self.highlight_search();
            }
            b"set" => self.ex_set(&c.args, c.typed.starts_with(b"setl")),
            b"registers" => self.ex_registers(&c.args),
            b"marks" => self.ex_marks(),
            b"jumps" => self.ex_jumps(),
            b"mark" => {
                if c.args.is_empty() {
                    self.message(true, b"E471: Argument required");
                } else {
                    let it = self.iter_line(l2);
                    self.set_mark(c.args[0] as u32, &it);
                }
            }
            b"undo" | b"redo" => {
                self.end_user_action();
                self.feed_one(if name[0] == b'u' { b'u' as u32 } else { ctrl(b'r') });
                self.begin_user_action();
            }
            b"center" | b"right" | b"left" => {
                let mut w = parse_count(&c.args);
                if name[0] != b'l' && w <= 0 {
                    w = if self.opt.get().textwidth > 0 { self.opt.get().textwidth } else { 80 };
                }
                self.align_lines(l1, l2, name[0], w);
                self.set_cursor_line(l2, true);
            }
            b"retab" => self.ex_retab(l1, l2, &c.args),
            b"print" => self.ex_print(l1, l2),
            b"=" => self.message(false, (if c.naddr == 0 { last + 1 } else { l2 + 1 }).to_string().as_bytes()),
            b"file" => self.feed_one(ctrl(b'g')),
            b"!" => self.ex_filter(&c.args, (c.naddr > 0).then_some((l1, l2))),
            b"write" if c.args.starts_with(b"!") => {
                let (l1, l2) = if c.naddr > 0 { (l1, l2) } else { (0, last) };
                self.write_to_command(&c.args[1..], l1, l2);
            }
            b"write" if part => {
                if let Err(err) = self.host().write_lines(l1, l2, &c.args, c.bang) {
                    self.host_error(err.message().as_bytes());
                }
            }
            b"update" | b"saveas" | b"wq" | b"xit" if part => {
                self.message(true, b"E481: No range allowed (:w file writes a part of the text)")
            }
            _ => match host_ex(self, name, c.bang, &c.args, true) {
                Some((true, None)) => {}
                Some((_, Some(err))) => self.host_error(err.message().as_bytes()),
                _ => self.message(true, b"E492: Not an editor command"),
            },
        }
        self.end_user_action();
        if self.mode.get() == VimMode::Normal {
            let it = self.cursor();
            let mut c2 = it;
            c2.clamp_normal();
            if !c2.same(&it) {
                self.place_cursor(&c2);
            }
        }
    }
}
