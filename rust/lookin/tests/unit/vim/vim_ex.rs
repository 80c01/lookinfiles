//! vim_ex: Ex command line parsing

use crate::support::Suite;
use lookin::vim::vim_ex::{parse, split_pattern as split_pat, Cmd};
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "vim_ex",
    display: false,
    cases: &[
        ("names", names),
        ("bang_args", bang_args),
        ("ranges", ranges),
        ("split_pattern", split_pattern),
        ("bar", bar),
    ],
    ..Suite::BASE
};

// VimAddrKind of vim/vim_ex.rs
const VIM_ADDR_NUMBER: c_int = 1;
const VIM_ADDR_CURRENT: c_int = 2;
const VIM_ADDR_LAST: c_int = 3;
const VIM_ADDR_MARK: c_int = 4;
const VIM_ADDR_SEARCH_FWD: c_int = 5;
const VIM_ADDR_SEARCH_BWD: c_int = 6;

fn s(v: &[u8]) -> Option<&str> {
    std::str::from_utf8(v).ok()
}

fn so(v: &Option<Vec<u8>>) -> Option<&str> {
    v.as_deref().and_then(|v| std::str::from_utf8(v).ok())
}

fn parse_ok(line: &str) -> Cmd {
    match parse(line.as_bytes()) {
        Ok(c) => c,
        Err(err) => panic!("parse failed: {line} ({})", String::from_utf8_lossy(&err)),
    }
}

fn names() {
    const CASES: &[(&str, &str)] = &[
        ("w", "write"),
        ("wq", "wq"),
        ("x", "xit"),
        ("q!", "quit"),
        ("s/a/b/", "substitute"),
        ("%s#a#b#g", "substitute"),
        ("se nu", "set"),
        ("set", "set"),
        ("sor", "sort"),
        ("noh", "nohlsearch"),
        ("norm! x", "normal"),
        ("g/x/d", "global"),
        ("v/x/d", "vglobal"),
        ("d", "delete"),
        ("y a", "yank"),
        ("pu", "put"),
        ("m0", "move"),
        ("t.", "copy"),
        ("co$", "copy"),
        ("ma a", "mark"),
        ("marks", "marks"),
        ("ka", "mark"),
        ("j!", "join"),
        ("reg", "registers"),
        ("di", "registers"),
        ("red", "redo"),
        ("u", "undo"),
        ("r", "read"),
        ("r! ls", "read"),
        ("read", "read"),
        ("read! echo 1", "read"),
        ("ce 40", "center"),
        ("ri", "right"),
        ("le", "left"),
        ("ret", "retab"),
        ("&&", "&&"),
        (">", ">"),
        ("<<", "<"),
        ("sg", "substitute"),
        ("tabn", "tabnext"),
        ("bp", "tabprevious"),
        ("sav x", "saveas"),
        ("e!", "edit"),
        ("chec", "checktime"),
        ("checktime", "checktime"),
        ("", ""),
        ("12", ""),
        ("sp", "split"),
        ("vs", "vsplit"),
        ("vsplit", "vsplit"),
        ("on", "only"),
        ("clo", "close"),
        ("Prob", "Problems"),
        ("Problems", "Problems"),
        ("WSym", "WSymbols"),
        ("Ren", "Rename"),
    ];
    for &(line, name) in CASES {
        let c = parse_ok(line);
        assert_eq!(s(&c.name), Some(name), "{line}");
    }
    let err = parse(b"frobnicate").unwrap_err();
    assert!(String::from_utf8_lossy(&err).contains("E492"));
}

fn bang_args() {
    let mut c = parse_ok("q!");
    assert!(c.bang);
    assert_eq!(s(&c.args), Some(""));
    c = parse_ok("w  foo.txt ");
    assert!(!c.bang);
    assert_eq!(s(&c.args), Some("foo.txt"));
    c = parse_ok("norm Ax ");
    assert_eq!(s(&c.args), Some("Ax "));
    c = parse_ok("ka");
    assert_eq!(s(&c.args), Some("a"));
    c = parse_ok("r! ls -la");
    assert!(c.bang);
    assert_eq!(s(&c.args), Some("ls -la"));
    c = parse_ok("read! echo hello");
    assert!(c.bang);
    assert_eq!(s(&c.args), Some("echo hello"));
}

fn ranges() {
    let mut c = parse_ok("%d");
    assert!(c.whole);
    assert_eq!(c.naddr, 2);

    c = parse_ok("3,5d");
    assert_eq!(c.naddr, 2);
    assert_eq!(c.addr[0].kind, VIM_ADDR_NUMBER);
    assert_eq!(c.addr[0].number, 3);
    assert_eq!(c.addr[1].number, 5);

    c = parse_ok(".,$s/a/b/");
    assert_eq!(c.addr[0].kind, VIM_ADDR_CURRENT);
    assert_eq!(c.addr[1].kind, VIM_ADDR_LAST);
    assert_eq!(s(&c.args), Some("/a/b/"));

    c = parse_ok("'<,'>s/x/y/");
    assert_eq!(c.addr[0].kind, VIM_ADDR_MARK);
    assert_eq!(c.addr[0].mark, '<' as u32);
    assert_eq!(c.addr[1].mark, '>' as u32);

    c = parse_ok(".+2,$-1d");
    assert_eq!(c.addr[0].offset, 2);
    assert_eq!(c.addr[1].offset, -1);

    c = parse_ok("+,++d");
    assert_eq!(c.addr[0].offset, 1);
    assert_eq!(c.addr[1].offset, 2);

    c = parse_ok("/foo/,/bar\\/x/d");
    assert_eq!(c.addr[0].kind, VIM_ADDR_SEARCH_FWD);
    assert_eq!(so(&c.addr[0].pattern), Some("foo"));
    assert_eq!(so(&c.addr[1].pattern), Some("bar/x"));

    c = parse_ok("?x?;+3p");
    assert_eq!(c.addr[0].kind, VIM_ADDR_SEARCH_BWD);
    assert!(c.semicolon);

    c = parse_ok("*d");
    assert_eq!(c.addr[0].mark, '<' as u32);

    c = parse_ok("12");
    assert_eq!(c.naddr, 1);
    assert_eq!(c.addr[0].number, 12);
}

/// "|" starts another command, but where it belongs to the first one
fn bar() {
    const CASES: &[(&str, &str, Option<&str>)] = &[
        ("d | w", "", Some(" w")),
        ("w a\\|b|q", "a|b", Some("q")),
        ("| d", "", Some(" d")),
        ("2|d", "", Some("d")),
        ("s/a|b/c|d/g | w", "/a|b/c|d/g ", Some(" w")),
        ("s/a/b | w", "/a/b | w", None),
        ("s g|w", "g", Some("w")),
        ("sg|w", "g", Some("w")),
        ("&&|w", "", Some("w")),
        ("g/x/s/a/b/ | d", "/x/s/a/b/ | d", None),
        ("normal A|", "A|", None),
        ("r !ls | sort", "!ls | sort", None),
        ("r! ls | sort", "ls | sort", None),
        ("r x | w", "x ", Some(" w")),
    ];
    for &(line, args, next) in CASES {
        let c = parse_ok(line);
        assert_eq!(s(&c.args).map(str::trim_end), Some(args.trim_end()), "{line}");
        assert_eq!(so(&c.next), next, "{line}");
    }
}

/// split_pattern(): (ok, pattern, replacement, rest); want_rep keeps the
/// replacement
fn split(text: &str, want_rep: bool, with_rep: bool) -> (bool, Option<String>, Option<String>, Option<String>) {
    let st = |v: Vec<u8>| String::from_utf8(v).ok();
    match split_pat(text.as_bytes(), with_rep) {
        Ok((pat, rep, rest)) => (true, st(pat), rep.filter(|_| want_rep).and_then(st), st(rest)),
        Err(rest) => (false, None, None, st(rest)),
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
