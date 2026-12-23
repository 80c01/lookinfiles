//! gn, g; and g,, gf, Ctrl+^

use crate::support::vim_typing::{buffer, shown, type_keys};
use crate::support::Suite;
use lookin::vim::vim_engine::{VimEngine, VimHost};
use lookin::vim::vim_engine_goto::file_name_at;
use std::cell::RefCell;
use std::ffi::c_int;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "vim_engine_goto",
    display: false,
    cases: &[("match_text", match_text), ("changes", changes), ("names", names), ("files", files)],
    ..Suite::BASE
};

#[track_caller]
fn check(text: &str, keys: &str, want: &str) {
    let e = VimEngine::new(&buffer(text), None);
    type_keys(&e, keys);
    assert_eq!(shown(&e), want, "{keys}");
}

fn match_text() {
    check("|foo bar foo bar foo", "/bar<CR>cgnX<Esc>", "foo |X foo bar foo");
    check("|foo bar foo bar foo", "/bar<CR>cgnX<Esc>.", "foo X foo |X foo");
    check("|a foo b foo", "/foo<CR>ggdgn", "a | b foo");
    check("|a foo b foo", "/foo<CR>lldgn", "a | b foo"); // the match at the cursor
    check("|a foo b foo", "/foo<CR>$dgN", "a foo b| ");
    check("|a foo b foo", "/foo<CR>gggnd", "a | b foo");
    check("|a foo b foo", "/foo<CR>gggngnd", "a| ");
    check("|é foo é foo x", "/foo<CR>$gUgn", "é |FOO é foo x"); // wraps
    check("a |b", "dgn", "a |b"); // no pattern
    check("a |b", "gn", "a |b");
}

fn changes() {
    check("|one\ntwo\nthree\nfour", "xjjxggg;", "ne\ntwo\n|hree\nfour");
    check("|one\ntwo\nthree\nfour", "xjjxGg;g;", "|ne\ntwo\nhree\nfour");
    check("|one\ntwo\nthree\nfour", "xjjxGg;g;g,", "ne\ntwo\n|hree\nfour");
    check("|one\ntwo\nthree\nfour", "xjjxG9g;", "|ne\ntwo\nhree\nfour");
    check("|one\ntwo\nthree\nfour", "Axyz<Esc>Gg;", "onexy|z\ntwo\nthree\nfour");
    check("one\n|two", "g;", "one\n|two");
    // They follow the text
    check("one\n|two\nthree", "xggOnew<Esc>jjjg;g;", "new\none\n|wo\nthree");
}

fn names() {
    let at = |line: &str, col| file_name_at(line, col).map(|(f, n)| (f, n.unwrap_or(0)));
    let is = |f: &str, n: c_int| Some((f.to_string(), n));
    assert_eq!(at("see src/a.c.", 6), is("src/a.c", 0));
    assert_eq!(at("see src/a.c:12:5: error", 4), is("src/a.c", 12));
    assert_eq!(at("#include <b/c.h>", 9), is("b/c.h", 0));
    assert_eq!(at("(\"é/à.txt\")", 0), is("é/à.txt", 0));
    assert_eq!(at("box:/tmp/x", 5), is("box:/tmp/x", 0));
    assert_eq!(at("a  ()", 2), None);
    assert_eq!(at("", 0), None);
}

#[derive(Default)]
struct Files {
    opened: RefCell<Vec<(String, Option<c_int>)>>,
    messages: RefCell<Vec<String>>,
}

impl VimHost for Files {
    fn file_name(&self) -> Option<Vec<u8>> {
        Some(b"/d/now".to_vec())
    }
    fn open_file(&self, name: &[u8], line: Option<c_int>) -> bool {
        self.opened.borrow_mut().push((String::from_utf8_lossy(name).into_owned(), line));
        name != b"none"
    }
    fn message(&self, text: &[u8], _error: bool) {
        self.messages.borrow_mut().push(String::from_utf8_lossy(text).into_owned());
    }
}

fn files() {
    let host = Rc::new(Files::default());
    let e = VimEngine::new(&buffer("|a.c:3 none"), Some(host.clone()));
    type_keys(&e, "gfgF$gf");
    let opened = |l: &[(&str, Option<c_int>)]| {
        assert_eq!(host.opened.take(), l.iter().map(|(n, l)| (n.to_string(), *l)).collect::<Vec<_>>());
    };
    opened(&[("a.c", None), ("a.c", Some(3)), ("none", None)]);
    assert_eq!(host.messages.take().last().unwrap(), "E447: Can't find file \"none\" in path");
    type_keys(&e, "<C-^>");
    opened(&[]);
    assert_eq!(host.messages.take().last().unwrap(), "E23: No alternate file");
    for f in ["/d/first", "/d/now", "/d/now"] {
        e.shared.visit(f.as_bytes());
    }
    type_keys(&e, "<C-^>");
    opened(&[("/d/first", None)]);
    type_keys(&e, "\"#P");
    assert_eq!(shown(&e), "a.c:3 non/d/firs|te");
}
