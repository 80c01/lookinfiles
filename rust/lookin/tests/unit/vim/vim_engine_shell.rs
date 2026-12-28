//! Shell commands: :!cmd, :[range]!cmd, the ! operator, :w !cmd, :r !cmd

use crate::support::vim_typing::{buffer, shown, type_keys};
use crate::support::Suite;
use lookin::vim::vim_engine::{VimEngine, VimHost};
use std::cell::RefCell;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "vim_engine_shell",
    display: false,
    cases: if cfg!(windows) {
        &[]
    } else {
        &[
            ("filter", filter),
            ("failure", failure),
            ("output", output),
            ("write_to", write_to),
            ("file_name", file_name),
        ]
    },
    ..Suite::BASE
};

#[derive(Default)]
struct Messages(RefCell<Vec<(String, bool)>>, Option<&'static str>);

impl VimHost for Messages {
    fn file_name(&self) -> Option<Vec<u8>> {
        self.1.map(|n| n.as_bytes().to_vec())
    }

    fn message(&self, text: &[u8], error: bool) {
        self.0.borrow_mut().push((String::from_utf8_lossy(text).into_owned(), error));
    }
}

/// The text after the keys, and the last message
fn run(text: &str, keys: &str) -> (String, String, bool) {
    let host = Rc::new(Messages::default());
    let e = VimEngine::new(&buffer(text), Some(host.clone()));
    type_keys(&e, keys);
    let (m, error) = host.0.borrow().last().cloned().unwrap_or_default();
    (shown(&e), m, error)
}

#[track_caller]
fn check(text: &str, keys: &str, want: &str) {
    assert_eq!(run(text, keys).0, want, "{keys}");
}

fn filter() {
    check("|c\nb\na\nz", ":1,3!sort<CR>", "|a\nb\nc\nz");
    check("|c\nb\na", ":%!sort<CR>", "|a\nb\nc");
    check("c\n|b\na\nz", "!jsort<CR>", "c\n|a\nb\nz");
    check("c\nb\n|a\nz", "!2ksort<CR>", "|a\nb\nc\nz");
    check("|a b", "!!tr a-z A-Z<CR>", "|A B");
    check("|b\na\nz", "Vj!sort<CR>", "|a\nb\nz");
    check("|a\nb", "!!tr a-z A-Z<CR>j.", "A\n|B"); // repeated
    check("|a\nb", "!!tr a-z A-Z<CR>u", "|a\nb"); // one undo step
    check("|a\nb", "!!tr a-z<Esc>x", "|\nb"); // given up: the x is a plain one
    check("|a\nb\nc", ":1,2!grep c || true<CR>", "|c"); // no output: no lines
    check("|a", ":.!sed s/$/x/ | sed s/^/y/<CR>", "|yax"); // the bar is of the command
    check("|é", ":.!cat<CR>", "|é");
    check("|a", ":.!printf '1\\n2\\n'<CR>", "|1\n2");
    check("|a\nb", ":.!cat<CR>jp", "a\n|b"); // the registers stay empty
}

fn failure() {
    // The lines stay
    let (text, m, error) = run("|a\nb", ":%!echo out; echo oops >&2; exit 3<CR>");
    assert_eq!((text.as_str(), m.as_str(), error), ("|a\nb", "oops", true));
    let (text, m, _) = run("|a\nb", ":%!grep nothing<CR>");
    assert_eq!((text.as_str(), m.as_str()), ("|a\nb", "shell returned 1"));
    assert_eq!(run("|a", ":!<CR>").1, "E471: Argument required");
    assert_eq!(run("|a", ":!!<CR>").1, "E34: No previous command");
    // The rest of the line does not run, and is part of the command
    check("|a\nb", ":1!exit 1<CR>", "|a\nb");
}

/// The name of the file is one word of the shell, never a command
fn file_name() {
    for name in ["/t/a.c", "/t/a b's $(echo no) `echo no` \"q\" \\ ;x.c"] {
        let said = |keys: &str| {
            let host = Rc::new(Messages(RefCell::default(), Some(name)));
            let e = VimEngine::new(&buffer("|a"), Some(host.clone()));
            type_keys(&e, keys);
            let said = host.0.borrow().last().cloned().unwrap_or_default().0;
            said
        };
        assert_eq!(said(":!printf %s %<CR>".replace("%s", "\\%s").as_str()), name);
        assert_eq!(said(":!printf \\%s \"%\"<CR>"), name);
        assert_eq!(said(":!printf \\%s '%'<CR>"), name);
        assert_eq!(said(":!printf \\%s \\\"%<CR>"), format!("\"{name}"));
    }
}

fn output() {
    assert_eq!(run("|a", ":!echo one; echo two<CR>"), ("|a".into(), "one\ntwo".into(), false));
    assert_eq!(run("|a", ":!echo one<CR>:!!<CR>").1, "one");
    assert_eq!(run("|a", ":!echo one<CR>:!!; echo two<CR>").1, "one\ntwo");
    assert!(run("|a", ":!seq 30<CR>").1.ends_with("\n20\n(10 more lines)"));
    check("|a", ":r !echo one<CR>", "a\n|one");
}

fn write_to() {
    let (text, m, _) = run("a\n|b\nc", ":w !cat -n | tail -1<CR>");
    assert_eq!((text.as_str(), m.trim_start()), ("a\n|b\nc", "3\tc"));
    assert_eq!(run("a\n|b\nc", ":2w !cat<CR>").1, "b");
}
