//! Ex command line parsing (src/vim/vim_ex.h)

use crate::glib::{self, cstr, strdup, Gboolean};
use std::ffi::{c_char, c_int};

pub const ADDR_NONE: c_int = 0;
pub const ADDR_NUMBER: c_int = 1;
pub const ADDR_CURRENT: c_int = 2;
pub const ADDR_LAST: c_int = 3;
pub const ADDR_MARK: c_int = 4;
pub const ADDR_SEARCH_FWD: c_int = 5;
pub const ADDR_SEARCH_BWD: c_int = 6;
pub const ADDR_SEARCH_NEXT: c_int = 7;
pub const ADDR_SEARCH_PREV: c_int = 8;

/// VimAddr
#[repr(C)]
pub struct VimAddr {
    pub kind: c_int,
    pub number: c_int,
    pub mark: u32,
    pub pattern: *mut c_char,
    pub offset: c_int,
}

/// VimExCmd
#[repr(C)]
pub struct VimExCmd {
    pub naddr: c_int,
    pub addr: [VimAddr; 2],
    pub semicolon: Gboolean,
    pub whole: Gboolean,
    pub name: *mut c_char,
    pub typed: *mut c_char,
    pub bang: Gboolean,
    pub args: *mut c_char,
}

/// An address while parsing
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Addr {
    pub kind: c_int,
    pub number: i32,
    pub mark: u32,
    pub pattern: Option<Vec<u8>>,
    pub offset: i32,
}

/// A parsed command
#[derive(Default, Debug, PartialEq)]
pub struct Cmd {
    pub naddr: i32,
    pub addr: [Addr; 2],
    pub semicolon: bool,
    pub whole: bool,
    pub name: Vec<u8>,
    pub typed: Vec<u8>,
    pub bang: bool,
    pub args: Vec<u8>,
}

/// (name, shortest abbreviation, canonical name of an alias); order
/// matters when abbreviations overlap: the first match wins
const EX_NAMES: &[(&str, usize, Option<&str>)] = &[
    ("substitute", 1, None),
    ("set", 2, None),
    ("setlocal", 4, Some("set")),
    ("saveas", 3, None),
    ("sort", 3, None),
    ("write", 1, None),
    ("wq", 2, None),
    ("wall", 2, None),
    ("wqall", 3, None),
    ("xit", 1, None),
    ("xall", 2, None),
    ("exit", 3, Some("xit")),
    ("quit", 1, None),
    ("qall", 2, None),
    ("quitall", 5, Some("qall")),
    ("edit", 1, None),
    ("enew", 3, None),
    ("checktime", 4, None),
    ("update", 2, None),
    ("undo", 1, None),
    ("delete", 1, None),
    ("display", 2, Some("registers")),
    ("yank", 1, None),
    ("print", 1, None),
    ("put", 2, None),
    ("move", 1, None),
    ("mark", 2, None),
    ("marks", 4, None),
    ("copy", 2, None),
    ("t", 1, Some("copy")),
    ("center", 2, None),
    ("join", 1, None),
    ("jumps", 2, None),
    ("global", 1, None),
    ("vglobal", 1, None),
    ("normal", 4, None),
    ("nohlsearch", 3, None),
    ("registers", 3, None),
    ("redo", 3, None),
    ("read", 1, None),
    ("retab", 3, None),
    ("right", 2, None),
    ("left", 2, None),
    ("k", 1, Some("mark")),
    ("tabnext", 4, None),
    ("tabprevious", 4, None),
    ("tabNext", 4, Some("tabprevious")),
    ("bnext", 2, Some("tabnext")),
    ("bprevious", 2, Some("tabprevious")),
    ("bNext", 2, Some("tabprevious")),
    ("file", 1, None),
    ("help", 1, None),
    ("tag", 2, None),
    ("Symbols", 3, None),
    ("WSymbols", 4, None),
    ("References", 3, None),
    ("Problems", 4, None),
    ("Rename", 3, None),
    ("Format", 3, None),
    ("CodeAction", 5, None),
    ("Implementation", 4, None),
    ("TypeDefinition", 3, None),
    ("Tagbar", 6, Some("TagbarToggle")),
    ("TagbarToggle", 7, None),
    ("split", 2, None),
    ("vsplit", 2, None),
    ("only", 2, None),
    ("close", 3, None),
];

struct Names([*const c_char; 58]);
// SAFETY: pointers to static string literals, never written
unsafe impl Sync for Names {}

macro_rules! names {
    ($($n:literal),*) => { Names([$(concat!($n, "\0").as_ptr() as *const c_char,)* std::ptr::null()]) };
}

static COMMAND_NAMES: Names = names!(
    "substitute", "set", "saveas", "sort", "write", "wq", "wall", "wqall", "xit", "xall", "quit", "qall", "edit", "enew", "checktime", "update",
    "undo", "delete", "yank", "print", "put", "move", "mark", "marks", "copy", "center", "join", "jumps", "global", "vglobal", "normal",
    "nohlsearch", "registers", "redo", "read", "retab", "right", "left", "tabnext", "tabprevious", "file", "help", "tag", "Symbols", "WSymbols",
    "References", "Problems", "Rename", "Format", "CodeAction", "Implementation", "TypeDefinition", "TagbarToggle", "split", "vsplit", "only",
    "close"
);

#[no_mangle]
pub extern "C" fn vim_ex_command_names() -> *const *const c_char {
    COMMAND_NAMES.0.as_ptr()
}

fn expand_name(typed: &[u8]) -> Option<&'static str> {
    let canon = |&(n, _, full): &(&'static str, usize, Option<&'static str>)| full.unwrap_or(n);
    EX_NAMES
        .iter()
        .find(|e| e.0.as_bytes() == typed)
        .or_else(|| EX_NAMES.iter().find(|e| typed.len() >= e.1 && e.0.as_bytes().starts_with(typed)))
        .map(canon)
}

fn skip_blanks(s: &[u8], mut p: usize) -> usize {
    while matches!(s.get(p), Some(b' ' | b'\t')) {
        p += 1;
    }
    p
}

/// Text from p up to the unescaped delimiter ("\delim" becomes delim), and
/// the offset after the delimiter
fn read_delimited(s: &[u8], mut p: usize, delim: u8) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    while p < s.len() && s[p] != delim {
        if s[p] == b'\\' && p + 1 < s.len() {
            if s[p + 1] != delim {
                out.push(b'\\');
            }
            out.push(s[p + 1]);
            p += 2;
            continue;
        }
        out.push(s[p]);
        p += 1;
    }
    if p < s.len() {
        p += 1;
    }
    (out, p)
}

fn digits(s: &[u8], p: &mut usize) -> i32 {
    let mut n: i32 = 0;
    while let Some(&c) = s.get(*p).filter(|c| c.is_ascii_digit()) {
        n = n.wrapping_mul(10).wrapping_add((c - b'0') as i32);
        *p += 1;
    }
    n
}

fn parse_offsets(s: &[u8], mut p: usize, a: &mut Addr, any: &mut bool) -> usize {
    loop {
        let mut q = skip_blanks(s, p);
        match s.get(q) {
            Some(&c @ (b'+' | b'-')) => {
                let sign = if c == b'-' { -1 } else { 1 };
                q += 1;
                let n = if s.get(q).is_some_and(u8::is_ascii_digit) { digits(s, &mut q) } else { 1 };
                a.offset = a.offset.wrapping_add(sign * n);
                *any = true;
                p = q;
            }
            Some(c) if c.is_ascii_digit() && *any => {
                // ".5" means ".+5"
                a.offset = a.offset.wrapping_add(digits(s, &mut q));
                p = q;
            }
            _ => return p,
        }
    }
}

fn parse_address(s: &[u8], p: usize) -> (Addr, bool, usize) {
    let mut a = Addr::default();
    let mut found = true;
    let mut p = skip_blanks(s, p);
    match s.get(p) {
        Some(c) if c.is_ascii_digit() => {
            a.kind = ADDR_NUMBER;
            a.number = digits(s, &mut p);
        }
        Some(b'.') => {
            a.kind = ADDR_CURRENT;
            p += 1;
        }
        Some(b'$') => {
            a.kind = ADDR_LAST;
            p += 1;
        }
        Some(b'\'') if p + 1 < s.len() => {
            a.kind = ADDR_MARK;
            a.mark = s[p + 1] as u32;
            p += 2;
        }
        Some(&d @ (b'/' | b'?')) => {
            a.kind = if d == b'/' { ADDR_SEARCH_FWD } else { ADDR_SEARCH_BWD };
            let (pat, next) = read_delimited(s, p + 1, d);
            a.pattern = (!pat.is_empty()).then_some(pat);
            p = next;
        }
        Some(b'\\') if matches!(s.get(p + 1), Some(b'/' | b'?')) => {
            a.kind = if s[p + 1] == b'/' { ADDR_SEARCH_NEXT } else { ADDR_SEARCH_PREV };
            p += 2;
        }
        Some(b'+' | b'-') => a.kind = ADDR_CURRENT,
        _ => found = false,
    }
    if found {
        p = parse_offsets(s, p, &mut a, &mut found);
    }
    (a, found, p)
}

/// Parse one command line, or the error message
pub fn parse(line: &[u8]) -> Result<Cmd, Vec<u8>> {
    let mut cmd = Cmd::default();
    let s = line;
    // Leading colons and blanks are ignored (":::s" is ":s")
    let mut p = s.iter().take_while(|&&c| matches!(c, b':' | b' ' | b'\t')).count();
    match s.get(p) {
        Some(b'%') => {
            cmd.whole = true;
            cmd.naddr = 2;
            cmd.addr[0] = Addr { kind: ADDR_NUMBER, number: 1, ..Default::default() };
            cmd.addr[1] = Addr { kind: ADDR_LAST, ..Default::default() };
            p += 1;
        }
        Some(b'*') => {
            cmd.naddr = 2;
            cmd.addr[0] = Addr { kind: ADDR_MARK, mark: '<' as u32, ..Default::default() };
            cmd.addr[1] = Addr { kind: ADDR_MARK, mark: '>' as u32, ..Default::default() };
            p += 1;
        }
        _ => {
            let (a, found, next) = parse_address(s, p);
            cmd.addr[0] = a;
            p = next;
            if found {
                cmd.naddr = 1;
            }
            loop {
                let q = skip_blanks(s, p);
                let Some(&sep @ (b',' | b';')) = s.get(q) else { break };
                if cmd.naddr == 0 {
                    cmd.addr[0].kind = ADDR_CURRENT;
                    cmd.naddr = 1;
                }
                cmd.semicolon = sep == b';';
                if cmd.naddr == 2 {
                    cmd.addr[0] = std::mem::take(&mut cmd.addr[1]);
                }
                let (mut a, found, next) = parse_address(s, q + 1);
                if !found {
                    a.kind = ADDR_CURRENT;
                }
                cmd.addr[1] = a;
                cmd.naddr = 2;
                p = next;
            }
        }
    }
    p = skip_blanks(s, p);
    // Command name
    if matches!(s.get(p), None | Some(b'|' | b'"')) {
        return Ok(cmd);
    }
    let name_start = p;
    match s[p] {
        b'&' => {
            p += 1;
            if s.get(p) == Some(&b'&') {
                p += 1;
            }
        }
        b'<' | b'>' | b'=' | b'!' | b'~' | b'#' => p += 1,
        _ => {
            while s.get(p).is_some_and(u8::is_ascii_alphabetic) {
                p += 1;
            }
        }
    }
    let mut typed = s[name_start..p].to_vec();
    let mut full: Option<Vec<u8>> = None;
    if matches!(typed.first(), Some(b'&' | b'<' | b'>' | b'=' | b'~')) {
        full = Some(typed.clone());
    } else if !typed.is_empty() {
        full = expand_name(&typed).map(|n| n.as_bytes().to_vec());
        if full.is_none() && typed[0] == b'k' && typed.len() == 2 {
            // :ka sets mark a
            full = Some(b"mark".to_vec());
            p = name_start + 1;
            typed.truncate(1);
        }
        if full.is_none() && typed[0] == b's' && typed[1..].iter().all(|c| b"gcieInp#lr&".contains(c)) {
            // :sg, :si... are :s with flags
            full = Some(b"substitute".to_vec());
            p = name_start + 1;
            typed.truncate(1);
        }
    }
    let Some(full) = full else {
        let mut e = b"E492: Not an editor command: ".to_vec();
        e.extend_from_slice(&s[skip_blanks(s, 0)..]);
        return Err(e);
    };
    cmd.name = full;
    cmd.typed = typed;
    if s.get(p) == Some(&b'!') && cmd.name != b"!" {
        cmd.bang = true;
        p += 1;
    }
    p = skip_blanks(s, p);
    cmd.args = s[p..].to_vec();
    // Trailing blanks are not part of the arguments (except for :normal)
    if cmd.name != b"normal" {
        while cmd.args.last().is_some_and(|&c| glib::is_space(c)) {
            cmd.args.pop();
        }
    }
    Ok(cmd)
}

/// A :s / :g argument "/pat/rep/flags": pattern, replacement and rest;
/// Err(rest) when no delimiter starts the text
#[allow(clippy::type_complexity)]
pub fn split_pattern(args: &[u8], with_replacement: bool) -> Result<(Vec<u8>, Option<Vec<u8>>, Vec<u8>), Vec<u8>> {
    let Some(&delim) = args.first() else { return Err(Vec::new()) };
    if delim.is_ascii_alphanumeric() || matches!(delim, b' ' | b'\\' | b'"' | b'|') {
        return Err(args.to_vec());
    }
    let (pat, p) = read_delimited(args, 1, delim);
    // The replacement keeps its backslashes (\1, \r, \&...) except before delim
    let (rep, p) = if with_replacement {
        let (r, p) = read_delimited(args, p, delim);
        (Some(r), p)
    } else {
        (None, p)
    };
    Ok((pat, rep, args[p..].to_vec()))
}

fn dup_opt(v: &Option<Vec<u8>>) -> *mut c_char {
    v.as_ref().map_or(std::ptr::null_mut(), |v| strdup(v))
}

fn to_c(a: &Addr) -> VimAddr {
    VimAddr { kind: a.kind, number: a.number, mark: a.mark, pattern: dup_opt(&a.pattern), offset: a.offset }
}

const EMPTY_ADDR: VimAddr = VimAddr { kind: 0, number: 0, mark: 0, pattern: std::ptr::null_mut(), offset: 0 };

/// # Safety
/// `cmd` points to a VimExCmd; `line` and `error` are NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn vim_ex_parse(line: *const c_char, cmd: *mut VimExCmd, error: *mut *mut c_char) -> Gboolean {
    let c = &mut *cmd;
    *c = VimExCmd {
        naddr: 0,
        addr: [EMPTY_ADDR, EMPTY_ADDR],
        semicolon: 0,
        whole: 0,
        name: std::ptr::null_mut(),
        typed: std::ptr::null_mut(),
        bang: 0,
        args: std::ptr::null_mut(),
    };
    if !error.is_null() {
        *error = std::ptr::null_mut();
    }
    match parse(cstr(line).unwrap_or_default()) {
        Ok(p) => {
            c.naddr = p.naddr;
            c.addr = [to_c(&p.addr[0]), to_c(&p.addr[1])];
            c.semicolon = p.semicolon as Gboolean;
            c.whole = p.whole as Gboolean;
            c.name = strdup(&p.name);
            c.typed = strdup(&p.typed);
            c.bang = p.bang as Gboolean;
            c.args = strdup(&p.args);
            1
        }
        Err(e) => {
            if !error.is_null() {
                *error = strdup(&e);
            }
            0
        }
    }
}

/// # Safety
/// `cmd` points to a VimExCmd filled by vim_ex_parse() or zeroed.
#[no_mangle]
pub unsafe extern "C" fn vim_ex_cmd_clear(cmd: *mut VimExCmd) {
    let c = &mut *cmd;
    glib::g_free(c.addr[0].pattern.cast());
    glib::g_free(c.addr[1].pattern.cast());
    glib::g_free(c.name.cast());
    glib::g_free(c.typed.cast());
    glib::g_free(c.args.cast());
    std::ptr::write_bytes(cmd, 0, 1);
}

/// # Safety
/// `args` is NULL or a C string; the out pointers are NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn vim_ex_split_pattern(
    args: *const c_char,
    pattern: *mut *mut c_char,
    replacement: *mut *mut c_char,
    rest: *mut *mut c_char,
    with_replacement: Gboolean,
) -> Gboolean {
    let set = |out: *mut *mut c_char, v: *mut c_char| {
        if out.is_null() {
            glib::g_free(v.cast());
        } else {
            *out = v;
        }
    };
    match split_pattern(cstr(args).unwrap_or_default(), with_replacement != 0) {
        Ok((pat, rep, r)) => {
            set(pattern, strdup(&pat));
            set(replacement, dup_opt(&rep));
            set(rest, strdup(&r));
            1
        }
        Err(r) => {
            set(pattern, std::ptr::null_mut());
            set(replacement, std::ptr::null_mut());
            set(rest, strdup(&r));
            0
        }
    }
}
