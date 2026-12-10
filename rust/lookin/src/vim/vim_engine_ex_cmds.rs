//! Vim engine: the Ex commands other than :substitute and :global, and
//! vim_engine_ex() (vim_engine_ex.c)

use super::vim_engine::*;
use super::vim_engine_ex::{ex_global, ex_substitute, highlight_search, parse_count, resolve_range};
use super::vim_engine_ops::{align_lines, delete_lines, join_lines, put_lines, shift_lines};
use super::vim_ex::{parse as ex_parse, Cmd};
use super::vim_keys::{ctrl, to_display};
use super::vim_motion::{clamp_normal, line_end};
use super::vim_text::{at_mark, find_prev_char, get_char, next, push_char};
use crate::glib::{ascii_casecmp, ascii_strtoll, atoi, cstr, cstring, strip, take, until_nul};
use crate::vim_cat;
use gtk4::glib::ffi as glib;
use std::cmp::Ordering;
use std::ffi::{c_char, c_int};
use std::ptr::{null, null_mut};

extern "C" {
    fn g_spawn_check_wait_status(status: c_int, error: *mut *mut std::ffi::c_void) -> crate::glib::Gboolean;
    fn g_spawn_exit_error_quark() -> glib::GQuark;
}

/// # Safety (every function)
/// `e` is a live engine.
unsafe fn feed_one(e: E, key: u32) {
    feed_internal(e, &utf8(key));
}

/// "[x] [count]" arguments of :d and :y
fn reg_and_count(args: &[u8]) -> (u32, c_int) {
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

unsafe fn target_line(e: E, args: &[u8]) -> Result<c_int, Vec<u8>> {
    let t = ex_parse(args)?;
    if t.naddr == 0 {
        return Err(b"E14: Invalid address".to_vec());
    }
    resolve_range(e, &t).map(|(_, l2)| l2)
}

unsafe fn lines_with_newline(e: E, l1: c_int, l2: c_int) -> Vec<u8> {
    let mut s = Vec::new();
    for l in l1..=l2 {
        s.extend_from_slice(&line_text(e, l));
        s.push(b'\n');
    }
    s
}

fn compare_lines(x: &[u8], y: &[u8], flags: &[u8]) -> Ordering {
    if flags.contains(&b'n') {
        let num = |s: &[u8]| s.iter().position(|&c| c.is_ascii_digit() || c == b'-');
        let (px, py) = (num(x), num(y));
        if px.is_some() != py.is_some() {
            return if px.is_some() { Ordering::Greater } else { Ordering::Less }; // lines without number first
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

unsafe fn ex_sort(e: E, l1: c_int, l2: c_int, reverse: bool, flags: &[u8]) {
    let mut lines: Vec<Vec<u8>> = (l1..=l2).map(|l| line_text(e, l)).collect();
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
    let mut s = iter_line(e, l1);
    let mut t = iter_line(e, l2);
    line_end(&mut t);
    delete(e, &mut s, &mut t);
    insert_text(e, &mut s, &out);
    set_cursor_line(e, l1, true);
}

unsafe fn ex_retab(e: E, l1: c_int, l2: c_int, args: &[u8]) {
    let old_ts = (*e).opt.tabstop;
    let mut new_ts = parse_count(args);
    if new_ts <= 0 {
        new_ts = old_ts;
    }
    let et = (*e).opt.expandtab != 0;
    for l in l1..=l2 {
        let text = line_text(e, l);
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
                for _ in 0..w {
                    expanded.push(b' ');
                }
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
            for _ in 0..indent / new_ts {
                out.push(b'\t');
            }
            for _ in 0..indent % new_ts {
                out.push(b' ');
            }
        } else {
            for _ in 0..indent {
                out.push(b' ');
            }
        }
        let body = until_nul(&expanded);
        let mut skipped = 0;
        while (skipped as usize) < body.len() && body[skipped as usize] == b' ' && skipped < indent {
            skipped += 1;
        }
        out.extend_from_slice(&body[skipped as usize..]);
        if out != until_nul(&text) {
            let mut s = iter_line(e, l);
            let mut t = s;
            line_end(&mut t);
            delete(e, &mut s, &mut t);
            insert_text(e, &mut s, &out);
        }
    }
    (*e).opt.tabstop = new_ts;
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

unsafe fn ex_registers(e: E, filter: &[u8]) {
    let mut out = b"Type Name Content".to_vec();
    for &p in b"\"0123456789abcdefghijklmnopqrstuvwxyz-.:/+*" {
        if !filter.is_empty() && !filter.contains(&p) {
            continue;
        }
        let Some((text, ty)) = reg_get(e, p as u32) else { continue };
        if text.is_empty() {
            continue;
        }
        let shown = display_text(&text, 70);
        let t = if ty == REG_LINE {
            b'l'
        } else if ty == REG_BLOCK {
            b'b'
        } else {
            b'c'
        };
        out.extend_from_slice(&vim_cat!(b"\n  ", [t], b"  \"", [p], b"   ", shown));
    }
    message(e, false, &out);
}

unsafe fn ex_marks(e: E) {
    let mut out = b"mark line  col file/text".to_vec();
    for &p in b"'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ\"[]^.<>" {
        let Some(it) = get_mark(e, p as u32) else { continue };
        let line = line_text(e, it.line());
        let shown = display_text(strip(&line), 50);
        let row = format!(" {} {:6} {:4} ", p as char, it.line() + 1, it.line_off());
        out.extend_from_slice(&vim_cat!(b"\n", row, shown));
    }
    message(e, false, &out);
}

unsafe fn ex_jumps(e: E) {
    let mut out = b" jump line  col text".to_vec();
    let n = (*e).jumps.len() as c_int;
    for i in (n - 20).max(0)..n {
        let it = at_mark((*e).buf, (&(*e).jumps)[i as usize]);
        let line = line_text(e, it.line());
        let shown = display_text(strip(&line), 50);
        let row = format!("{:4} {:5} {:4} ", ((*e).jump_pos - i).abs(), it.line() + 1, it.line_off());
        out.extend_from_slice(&vim_cat!(b"\n", row, shown));
    }
    message(e, false, &out);
}

// :set

#[derive(PartialEq)]
enum OptKind {
    Bool,
    Int,
    Clipboard,
}

#[derive(PartialEq, Clone, Copy)]
enum Field {
    IgnoreCase,
    SmartCase,
    HlSearch,
    IncSearch,
    WrapScan,
    ExpandTab,
    AutoIndent,
    AutoRead,
    FixEol,
    ShiftWidth,
    TabStop,
    SoftTabStop,
    TextWidth,
    UnnamedPlus,
}

struct OptDef {
    name: &'static [u8],
    abbr: &'static [u8],
    kind: OptKind,
    field: Field,
}

const OPTIONS: &[OptDef] = &[
    OptDef { name: b"ignorecase", abbr: b"ic", kind: OptKind::Bool, field: Field::IgnoreCase },
    OptDef { name: b"smartcase", abbr: b"scs", kind: OptKind::Bool, field: Field::SmartCase },
    OptDef { name: b"hlsearch", abbr: b"hls", kind: OptKind::Bool, field: Field::HlSearch },
    OptDef { name: b"incsearch", abbr: b"is", kind: OptKind::Bool, field: Field::IncSearch },
    OptDef { name: b"wrapscan", abbr: b"ws", kind: OptKind::Bool, field: Field::WrapScan },
    OptDef { name: b"expandtab", abbr: b"et", kind: OptKind::Bool, field: Field::ExpandTab },
    OptDef { name: b"autoindent", abbr: b"ai", kind: OptKind::Bool, field: Field::AutoIndent },
    OptDef { name: b"autoread", abbr: b"ar", kind: OptKind::Bool, field: Field::AutoRead },
    OptDef { name: b"fixendofline", abbr: b"fixeol", kind: OptKind::Bool, field: Field::FixEol },
    OptDef { name: b"shiftwidth", abbr: b"sw", kind: OptKind::Int, field: Field::ShiftWidth },
    OptDef { name: b"tabstop", abbr: b"ts", kind: OptKind::Int, field: Field::TabStop },
    OptDef { name: b"softtabstop", abbr: b"sts", kind: OptKind::Int, field: Field::SoftTabStop },
    OptDef { name: b"textwidth", abbr: b"tw", kind: OptKind::Int, field: Field::TextWidth },
    OptDef { name: b"clipboard", abbr: b"cb", kind: OptKind::Clipboard, field: Field::UnnamedPlus },
];

unsafe fn field(e: E, f: Field) -> *mut c_int {
    let o = &mut (*e).opt;
    match f {
        Field::IgnoreCase => &mut o.ignorecase,
        Field::SmartCase => &mut o.smartcase,
        Field::HlSearch => &mut o.hlsearch,
        Field::IncSearch => &mut o.incsearch,
        Field::WrapScan => &mut o.wrapscan,
        Field::ExpandTab => &mut o.expandtab,
        Field::AutoIndent => &mut o.autoindent,
        Field::AutoRead => &mut o.autoread,
        Field::FixEol => &mut o.fixendofline,
        Field::ShiftWidth => &mut o.shiftwidth,
        Field::TabStop => &mut o.tabstop,
        Field::SoftTabStop => &mut o.softtabstop,
        Field::TextWidth => &mut o.textwidth,
        Field::UnnamedPlus => &mut o.unnamedplus,
    }
}

fn find_option(name: &[u8]) -> Option<&'static OptDef> {
    OPTIONS.iter().find(|o| o.name == name || o.abbr == name)
}

unsafe fn option_value(e: E, o: &OptDef) -> Vec<u8> {
    let v = *field(e, o.field);
    match o.kind {
        OptKind::Bool => vim_cat!(if v != 0 { b"".as_slice() } else { b"no" }, o.name),
        OptKind::Int => vim_cat!(o.name, b"=", v.to_string()),
        OptKind::Clipboard => vim_cat!(b"clipboard=", if v != 0 { b"unnamedplus".as_slice() } else { b"" }),
    }
}

unsafe fn ex_set(e: E, args: &[u8]) {
    if args.is_empty() || args == b"all" {
        let mut out = Vec::new();
        for o in OPTIONS {
            if !out.is_empty() {
                out.extend_from_slice(b"  ");
            }
            out.extend_from_slice(&option_value(e, o));
        }
        message(e, false, &out);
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
            o = find_option(&name[2..]).filter(|o| o.kind == OptKind::Bool);
            neg = o.is_some();
        }
        if o.is_none() && name.starts_with(b"inv") {
            o = find_option(&name[3..]).filter(|o| o.kind == OptKind::Bool);
            inv = o.is_some();
        }
        let Some(o) = o else {
            // Options of the view (number, wrap, mode...) belong to the host
            let r = host_ex(e, b"set", false, w, true);
            let (handled, err) = r.unwrap_or((false, None));
            if !handled {
                match err {
                    Some(err) => message(e, true, &err),
                    None => message(e, true, &vim_cat!(b"E518: Unknown option: ", w)),
                }
                break;
            }
            continue;
        };
        let f = field(e, o.field);
        if query || (o.kind != OptKind::Bool && value.is_none()) {
            if !shown.is_empty() {
                shown.extend_from_slice(b"  ");
            }
            shown.extend_from_slice(&option_value(e, o));
        } else if o.kind == OptKind::Bool {
            *f = (if toggle || inv { *f == 0 } else { !neg }) as c_int;
        } else if o.kind == OptKind::Int {
            let v = atoi(value.as_deref().unwrap_or_default());
            *f = match op {
                b'+' => (*f).wrapping_add(v),
                b'-' => (*f).wrapping_sub(v),
                b'^' => (*f).wrapping_mul(v),
                _ => v,
            };
            if *f < 0 && o.field != Field::SoftTabStop {
                *f = 0;
            }
            if *f < -1 {
                *f = -1;
            }
            if o.field == Field::TabStop && *f <= 0 {
                *f = 8;
            }
        } else {
            *f = value.as_deref().is_some_and(|v| v.windows(7).any(|x| x == b"unnamed")) as c_int;
        }
        if !query {
            host_ex(e, b"set", false, w, false);
        }
    }
    if !shown.is_empty() {
        message(e, false, &vim_cat!(b"  ", shown));
    }
    (*e).hl_active = (*e).hl_active && (*e).opt.hlsearch != 0;
    highlight_search(e);
}

unsafe fn ex_normal(e: E, c: &Cmd, l1: c_int, l2: c_int) {
    let keys = c.args.clone();
    if keys.is_empty() {
        return;
    }
    if c.naddr == 0 {
        feed_internal(e, &keys);
        vim_engine_reset(e);
        return;
    }
    let mut marks = Vec::new();
    for l in l1..=l2 {
        let it = iter_line(e, l);
        marks.push(create_mark(e, &it));
    }
    for &m in &marks {
        let mut it = at_mark((*e).buf, m);
        it.set_line_off(0);
        place_cursor(e, &it);
        feed_internal(e, &keys);
        vim_engine_reset(e);
    }
    for &m in &marks {
        delete_mark(e, m);
    }
}

unsafe fn expand_file_wildcards(e: E, cmd: &[u8]) -> Result<Vec<u8>, Vec<u8>> {
    let fname = host_file_name(e);
    let mut s = Vec::new();
    let mut i = 0;
    while i < cmd.len() {
        let c = cmd[i];
        if c == b'\\' && cmd.get(i + 1) == Some(&b'%') {
            s.push(b'%');
            i += 1;
        } else if c == b'%' {
            match &fname {
                Some(f) if !f.is_empty() => s.extend_from_slice(f),
                _ => return Err(b"E499: Empty file name for '%'".to_vec()),
            }
        } else {
            s.push(c);
        }
        i += 1;
    }
    Ok(s)
}

fn path_is_absolute(p: &[u8]) -> bool {
    let c = cstring(p);
    // SAFETY: c is a C string
    unsafe { glib::g_path_is_absolute(c.as_ptr()) != 0 }
}

fn dirname(p: &[u8]) -> Vec<u8> {
    let c = cstring(p);
    // SAFETY: c is a C string; GLib returns a new one
    unsafe { take(glib::g_path_get_dirname(c.as_ptr())).unwrap_or_default() }
}

unsafe fn gerror_message(err: *mut glib::GError) -> Vec<u8> {
    cstr((*err).message).unwrap_or_default().to_vec()
}

/// Output of a shell command for :r !cmd (None: an error was shown)
unsafe fn run_shell(e: E, arg: &[u8]) -> Option<Vec<u8>> {
    let cmd = match expand_file_wildcards(e, arg) {
        Ok(c) => c,
        Err(err) => {
            message(e, true, &err);
            return None;
        }
    };
    let dir = host_file_name(e).filter(|f| path_is_absolute(f)).map(|f| cstring(&dirname(&f)));
    let (shell, flag) = if cfg!(windows) {
        // No /bin/sh: a POSIX sh on PATH (Git for Windows, MSYS2), else cmd
        match take(glib::g_find_program_in_path(c"sh".as_ptr())) {
            Some(sh) => (sh, c"-c"),
            None => (cstr(glib::g_getenv(c"COMSPEC".as_ptr())).unwrap_or(b"cmd.exe").to_vec(), c"/c"),
        }
    } else {
        (b"/bin/sh".to_vec(), c"-c")
    };
    let (shell, cmd) = (cstring(&shell), cstring(&cmd));
    let mut argv = [shell.as_ptr() as *mut c_char, flag.as_ptr() as *mut c_char, cmd.as_ptr() as *mut c_char, null_mut()];
    let mut out: *mut c_char = null_mut();
    let mut err_out: *mut c_char = null_mut();
    let mut status = 0;
    let mut gerr: *mut glib::GError = null_mut();
    let ok = glib::g_spawn_sync(
        dir.as_ref().map_or(null(), |d| d.as_ptr()),
        argv.as_mut_ptr(),
        null_mut(),
        glib::G_SPAWN_SEARCH_PATH,
        None,
        null_mut(),
        (&mut out as *mut *mut c_char).cast(),
        (&mut err_out as *mut *mut c_char).cast(),
        &mut status,
        &mut gerr,
    ) != 0;
    let out = take(out);
    let err_out = take(err_out);
    if !ok {
        let why = if gerr.is_null() { b"unknown error".to_vec() } else { gerror_message(gerr) };
        message(e, true, &vim_cat!(b"Cannot execute shell: ", why));
        if !gerr.is_null() {
            glib::g_error_free(gerr);
        }
        return None;
    }
    let mut wait_err: *mut glib::GError = null_mut();
    if g_spawn_check_wait_status(status, (&mut wait_err as *mut *mut glib::GError).cast()) == 0 {
        match &err_out {
            Some(eo) if !eo.is_empty() => {
                let trimmed = strip(eo);
                if !trimmed.is_empty() {
                    let first = trimmed.split(|&c| c == b'\n').next().unwrap_or_default();
                    message(e, true, first);
                }
            }
            _ => {
                if !wait_err.is_null() {
                    if (*wait_err).domain == g_spawn_exit_error_quark() {
                        message(e, true, &vim_cat!(b"shell returned ", (*wait_err).code.to_string()));
                    } else {
                        message(e, true, &gerror_message(wait_err));
                    }
                }
            }
        }
        if !wait_err.is_null() {
            glib::g_error_free(wait_err);
        }
    }
    Some(out.unwrap_or_default())
}

unsafe fn ex_read(e: E, c: &Cmd, l2: c_int) {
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
            message(e, true, b"E471: Argument required");
            return;
        }
        let Some(out) = run_shell(e, arg) else { return };
        // strlen(out): the output up to a NUL
        content = until_nul(&out).to_vec();
        raw_len = content.len();
    } else {
        let mut path = arg.to_vec();
        if path.is_empty() {
            match host_file_name(e) {
                Some(f) if !f.is_empty() => path = f,
                _ => {
                    message(e, true, b"E32: No file name");
                    return;
                }
            }
        }
        if !path_is_absolute(&path) {
            if let Some(f) = host_file_name(e).filter(|f| path_is_absolute(f)) {
                let (d, p) = (cstring(&dirname(&f)), cstring(&path));
                let parts = [d.as_ptr(), p.as_ptr(), null()];
                path = take(glib::g_build_filenamev(parts.as_ptr() as *mut *mut c_char)).unwrap_or_default();
            }
        }
        let cp = cstring(&path);
        let mut data: *mut c_char = null_mut();
        let mut len = 0usize;
        let mut gerr: *mut glib::GError = null_mut();
        if glib::g_file_get_contents(cp.as_ptr(), (&mut data as *mut *mut c_char).cast(), &mut len, &mut gerr) == 0 {
            message(e, true, &vim_cat!(b"E484: Can't open file ", path));
            if !gerr.is_null() {
                glib::g_error_free(gerr);
            }
            return;
        }
        content = if data.is_null() { Vec::new() } else { std::slice::from_raw_parts(data as *const u8, len).to_vec() };
        glib::g_free(data.cast());
        raw_len = len;
    }
    if content.first().is_none_or(|&c| c == 0) {
        return;
    }
    let content = if !crate::glib::utf8_valid(&content[..raw_len]) { crate::glib::make_valid(&content[..raw_len]) } else { content };
    let content = until_nul(&content);
    let text = if content.ends_with(b"\n") { content.to_vec() } else { vim_cat!(content, b"\n") };
    put_lines(e, l2, &text);
    set_cursor_line(e, (l2 + 1).max(0), true);
}

unsafe fn ex_print(e: E, l1: c_int, l2: c_int) {
    let mut out = Vec::new();
    let mut l = l1;
    while l <= l2 && l <= l1 + 20 {
        if !out.is_empty() {
            out.push(b'\n');
        }
        out.extend_from_slice(&line_text(e, l));
        l += 1;
    }
    message(e, false, &out);
    set_cursor_line(e, l2, true);
}

/// # Safety
/// `e` is an engine; `line` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn vim_engine_ex(e: E, line: *const c_char) {
    if let Some(l) = cstr(line) {
        ex_line(e, &l.to_vec());
    }
}

/// vim_engine_ex() of bytes
pub unsafe fn ex_line(e: E, line: &[u8]) {
    let line = until_nul(line);
    let start = line.iter().position(|&c| c != b' ' && c != b':').unwrap_or(line.len());
    let trimmed = &line[start..];
    if trimmed.is_empty() {
        return;
    }
    if (*e).global_depth == 0 {
        (*e).last_ex = Some(Z::new(trimmed));
    }
    let c = match ex_parse(line) {
        Ok(c) => c,
        Err(err) => {
            message(e, true, &err[..]);
            return;
        }
    };
    let name = c.name.as_slice();
    let whole_default = matches!(name, b"global" | b"vglobal" | b"sort" | b"retab");
    let (mut l1, mut l2);
    if c.naddr == 0 && whole_default {
        l1 = 0;
        l2 = last_line(e);
    } else {
        match resolve_range(e, &c) {
            Ok((a, b)) => (l1, l2) = (a, b),
            Err(err) => {
                message(e, true, &err);
                return;
            }
        }
    }
    let last = last_line(e);
    let allow_zero = name == b"put" || name == b"read" || name.is_empty();
    if l2 > last || (l1 < 0 && !allow_zero) || l1 < -1 {
        if name.is_empty() {
            // :N past the end goes to the last line
            l2 = l2.clamp(0, last.max(0)).min(last);
        } else {
            message(e, true, b"E16: Invalid range");
            return;
        }
    }

    begin_user_action(e);
    match name {
        b"" => {
            push_jump(e);
            set_cursor_line(e, l2.max(0), true);
        }
        b"substitute" | b"&" | b"&&" | b"~" => ex_substitute(e, &c, l1, l2),
        b"global" | b"vglobal" => ex_global(e, &c, l1, l2, c.bang || name[0] == b'v'),
        b"delete" | b"yank" => {
            let (reg, count) = reg_and_count(&c.args);
            if count > 0 {
                l1 = l2;
                l2 = l1.wrapping_add(count - 1).min(last);
            }
            let n = l2 - l1 + 1;
            if name[0] == b'd' {
                delete_lines(e, l1, l2, reg, true);
                if n > 2 {
                    message(e, false, &vim_cat!(n.to_string(), b" fewer lines"));
                }
            } else {
                let text = lines_with_newline(e, l1, l2);
                reg_set(e, reg, &text, REG_LINE, REG_YANK);
                if n > 2 {
                    message(e, false, &vim_cat!(n.to_string(), b" lines yanked"));
                }
            }
        }
        b"put" => {
            let (reg, _) = reg_and_count(&c.args);
            match reg_get(e, reg) {
                None => message(e, true, b"E353: Nothing in register"),
                Some((t, _)) => {
                    let text = if t.ends_with(b"\n") { t } else { vim_cat!(t, b"\n") };
                    let after = if c.bang { l2 - 1 } else { l2 };
                    put_lines(e, after, &text);
                    let nl = text.iter().filter(|&&x| x == b'\n').count() as c_int;
                    set_cursor_line(e, after + nl, true);
                }
            }
        }
        b"read" => ex_read(e, &c, l2),
        b"move" | b"copy" => match target_line(e, &c.args) {
            Err(err) => message(e, true, &err),
            Ok(t) if t > last => message(e, true, b"E16: Invalid range"),
            Ok(t) if name[0] == b'm' && t >= l1 && t < l2 => message(e, true, b"E134: Cannot move a range of lines into itself"),
            Ok(mut t) => {
                let text = lines_with_newline(e, l1, l2);
                let n = l2 - l1 + 1;
                if name[0] == b'm' {
                    if t != l2 && t != l1 - 1 {
                        delete_lines(e, l1, l2, b'_' as u32, false);
                        if t > l2 {
                            t -= n;
                        }
                        put_lines(e, t, &text);
                    }
                } else {
                    put_lines(e, t, &text);
                }
                set_cursor_line(e, t + n, true);
            }
        },
        b"join" => {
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
                join_lines(e, l1, l2, !c.bang);
            }
        }
        b">" | b"<" => {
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
            shift_lines(e, l1, l2, if name[0] == b'>' { amount } else { -amount });
            set_cursor_line(e, l2, true);
        }
        b"normal" => ex_normal(e, &c, l1, l2),
        b"sort" => ex_sort(e, l1, l2, c.bang, &c.args),
        b"nohlsearch" => {
            (*e).hl_active = false;
            highlight_search(e);
        }
        b"set" => ex_set(e, &c.args),
        b"registers" => ex_registers(e, &c.args),
        b"marks" => ex_marks(e),
        b"jumps" => ex_jumps(e),
        b"mark" => {
            if c.args.is_empty() {
                message(e, true, b"E471: Argument required");
            } else {
                let it = iter_line(e, l2);
                set_mark(e, c.args[0] as u32, &it);
            }
        }
        b"undo" | b"redo" => {
            end_user_action(e);
            feed_one(e, if name[0] == b'u' { b'u' as u32 } else { ctrl(b'r') });
            begin_user_action(e);
        }
        b"center" | b"right" | b"left" => {
            let mut w = parse_count(&c.args);
            if name[0] != b'l' && w <= 0 {
                w = if (*e).opt.textwidth > 0 { (*e).opt.textwidth } else { 80 };
            }
            align_lines(e, l1, l2, name[0], w);
            set_cursor_line(e, l2, true);
        }
        b"retab" => ex_retab(e, l1, l2, &c.args),
        b"print" => ex_print(e, l1, l2),
        b"=" => message(e, false, (if c.naddr == 0 { last + 1 } else { l2 + 1 }).to_string().as_bytes()),
        b"file" => feed_one(e, ctrl(b'g')),
        _ => match host_ex(e, name, c.bang, &c.args, true) {
            Some((true, None)) => {}
            Some((_, Some(err))) => message(e, true, &err),
            _ => message(e, true, b"E492: Not an editor command"),
        },
    }
    end_user_action(e);
    if (*e).mode == MODE_NORMAL {
        let it = cursor(e);
        let mut c2 = it;
        clamp_normal(&mut c2);
        if !c2.same(&it) {
            place_cursor(e, &c2);
        }
    }
}
