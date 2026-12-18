//! vim_ex: Ex command line parsing

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::vim::vim_ex::{vim_ex_cmd_clear, vim_ex_parse, vim_ex_split_pattern, VimExCmd};
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "vim_ex",
    display: false,
    cases: &[("names", names), ("bang_args", bang_args), ("ranges", ranges), ("split_pattern", split_pattern)],
    ..Suite::BASE
};

// VimAddrKind of src/vim/vim_ex.h
const VIM_ADDR_NUMBER: c_int = 1;
const VIM_ADDR_CURRENT: c_int = 2;
const VIM_ADDR_LAST: c_int = 3;
const VIM_ADDR_MARK: c_int = 4;
const VIM_ADDR_SEARCH_FWD: c_int = 5;
const VIM_ADDR_SEARCH_BWD: c_int = 6;

/// A parsed command, cleared when dropped (vim_ex_cmd_clear() of the C)
struct Cmd(VimExCmd);

impl Drop for Cmd {
    fn drop(&mut self) {
        // SAFETY: a command of vim_ex_parse(), cleared once
        unsafe { vim_ex_cmd_clear(&mut self.0) };
    }
}

fn s(p: *mut c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of a live command
    unsafe { borrowed(p) }
}

fn parse_ok(line: &str) -> Cmd {
    let l = cstr(line);
    // SAFETY: a plain C struct, set by vim_ex_parse()
    let mut c: VimExCmd = unsafe { std::mem::zeroed() };
    let mut err: *mut c_char = null_mut();
    // SAFETY: a C string; outputs of ours
    let ok = unsafe { vim_ex_parse(l.as_ptr(), &mut c, &mut err) } != 0;
    if !ok {
        // SAFETY: the message handed over
        eprintln!("parse failed: {line} ({:?})", unsafe { owned(err) });
    }
    assert!(ok);
    assert!(err.is_null());
    Cmd(c)
}

fn names() {
    const CASES: &[(&str, &str)] = &[
        ("w", "write"), ("wq", "wq"), ("x", "xit"), ("q!", "quit"), ("s/a/b/", "substitute"),
        ("%s#a#b#g", "substitute"), ("se nu", "set"), ("set", "set"), ("sor", "sort"),
        ("noh", "nohlsearch"), ("norm! x", "normal"), ("g/x/d", "global"), ("v/x/d", "vglobal"),
        ("d", "delete"), ("y a", "yank"), ("pu", "put"), ("m0", "move"), ("t.", "copy"),
        ("co$", "copy"), ("ma a", "mark"), ("marks", "marks"), ("ka", "mark"), ("j!", "join"),
        ("reg", "registers"), ("di", "registers"), ("red", "redo"), ("u", "undo"),
        ("r", "read"), ("r! ls", "read"), ("read", "read"), ("read! echo 1", "read"),
        ("ce 40", "center"), ("ri", "right"), ("le", "left"), ("ret", "retab"), ("&&", "&&"),
        (">", ">"), ("<<", "<"), ("sg", "substitute"), ("tabn", "tabnext"), ("bp", "tabprevious"),
        ("sav x", "saveas"), ("e!", "edit"), ("chec", "checktime"), ("checktime", "checktime"), ("", ""), ("12", ""),
        ("sp", "split"), ("vs", "vsplit"), ("vsplit", "vsplit"), ("on", "only"), ("clo", "close"),
        ("Prob", "Problems"), ("Problems", "Problems"), ("WSym", "WSymbols"), ("Ren", "Rename"),
    ];
    for &(line, name) in CASES {
        let c = parse_ok(line);
        assert_eq!(s(c.0.name), Some(name), "{line}");
    }
    // SAFETY: as in parse_ok(); nothing to clear on a failure
    let mut c: VimExCmd = unsafe { std::mem::zeroed() };
    let mut err: *mut c_char = null_mut();
    // SAFETY: a C string; outputs of ours; the message handed over
    unsafe {
        assert!(vim_ex_parse(c"frobnicate".as_ptr(), &mut c, &mut err) == 0);
        assert!(owned(err).unwrap().contains("E492"));
    }
}

fn bang_args() {
    let mut c = parse_ok("q!");
    assert!(c.0.bang != 0);
    assert_eq!(s(c.0.args), Some(""));
    c = parse_ok("w  foo.txt ");
    assert!(c.0.bang == 0);
    assert_eq!(s(c.0.args), Some("foo.txt"));
    c = parse_ok("norm Ax ");
    assert_eq!(s(c.0.args), Some("Ax "));
    c = parse_ok("ka");
    assert_eq!(s(c.0.args), Some("a"));
    c = parse_ok("r! ls -la");
    assert!(c.0.bang != 0);
    assert_eq!(s(c.0.args), Some("ls -la"));
    c = parse_ok("read! echo hello");
    assert!(c.0.bang != 0);
    assert_eq!(s(c.0.args), Some("echo hello"));
}

fn ranges() {
    let mut c = parse_ok("%d");
    assert!(c.0.whole != 0);
    assert_eq!(c.0.naddr, 2);

    c = parse_ok("3,5d");
    assert_eq!(c.0.naddr, 2);
    assert_eq!(c.0.addr[0].kind, VIM_ADDR_NUMBER);
    assert_eq!(c.0.addr[0].number, 3);
    assert_eq!(c.0.addr[1].number, 5);

    c = parse_ok(".,$s/a/b/");
    assert_eq!(c.0.addr[0].kind, VIM_ADDR_CURRENT);
    assert_eq!(c.0.addr[1].kind, VIM_ADDR_LAST);
    assert_eq!(s(c.0.args), Some("/a/b/"));

    c = parse_ok("'<,'>s/x/y/");
    assert_eq!(c.0.addr[0].kind, VIM_ADDR_MARK);
    assert_eq!(c.0.addr[0].mark, '<' as u32);
    assert_eq!(c.0.addr[1].mark, '>' as u32);

    c = parse_ok(".+2,$-1d");
    assert_eq!(c.0.addr[0].offset, 2);
    assert_eq!(c.0.addr[1].offset, -1);

    c = parse_ok("+,++d");
    assert_eq!(c.0.addr[0].offset, 1);
    assert_eq!(c.0.addr[1].offset, 2);

    c = parse_ok("/foo/,/bar\\/x/d");
    assert_eq!(c.0.addr[0].kind, VIM_ADDR_SEARCH_FWD);
    assert_eq!(s(c.0.addr[0].pattern), Some("foo"));
    assert_eq!(s(c.0.addr[1].pattern), Some("bar/x"));

    c = parse_ok("?x?;+3p");
    assert_eq!(c.0.addr[0].kind, VIM_ADDR_SEARCH_BWD);
    assert!(c.0.semicolon != 0);

    c = parse_ok("*d");
    assert_eq!(c.0.addr[0].mark, '<' as u32);

    c = parse_ok("12");
    assert_eq!(c.0.naddr, 1);
    assert_eq!(c.0.addr[0].number, 12);
}

/// vim_ex_split_pattern(): (ok, pattern, replacement, rest); want_rep
/// passes a replacement location
fn split(text: &str, want_rep: bool, with_rep: bool) -> (bool, Option<String>, Option<String>, Option<String>) {
    let t = cstr(text);
    let (mut pat, mut rep, mut rest): (*mut c_char, *mut c_char, *mut c_char) = (null_mut(), null_mut(), null_mut());
    // SAFETY: a C string; outputs handed over (NULL when not set)
    unsafe {
        let ok = vim_ex_split_pattern(t.as_ptr(), &mut pat, if want_rep { &mut rep } else { null_mut() }, &mut rest, with_rep.into())
            != 0;
        (ok, owned(pat), owned(rep), owned(rest))
    }
}

fn split_pattern() {
    let (ok, pat, rep, rest) = split("/a\\/b/c\\1/g 3", true, true);
    assert!(ok);
    assert_eq!(pat.as_deref(), Some("a/b"));
    assert_eq!(rep.as_deref(), Some("c\\1"));
    assert_eq!(rest.as_deref(), Some("g 3"));
    let (ok, pat, rep, rest) = split("#x#y", true, true);
    assert!(ok);
    assert_eq!(pat.as_deref(), Some("x"));
    assert_eq!(rep.as_deref(), Some("y"));
    assert_eq!(rest.as_deref(), Some(""));
    let (ok, pat, _, rest) = split("/x/normal Ay", false, false);
    assert!(ok);
    assert_eq!(pat.as_deref(), Some("x"));
    assert_eq!(rest.as_deref(), Some("normal Ay"));
    assert!(!split("g", true, true).0);
}
