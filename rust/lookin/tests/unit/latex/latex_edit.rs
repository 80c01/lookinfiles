//! latex_edit: LaTeX environments for the editor.

use crate::support::{cstr, owned, Suite};
use lookin::latex::latex_edit::*;
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "latex_edit",
    display: false,
    cases: &[
        ("token_at", token_at),
        ("partner", partner),
        ("partner_unbalanced", partner_unbalanced),
        ("verbatim", verbatim),
        ("enclosing", enclosing),
        ("env_to_close", env_to_close),
        ("valid_name", valid_name),
    ],
    ..Suite::BASE
};

/// Offset of the n-th (0-based) occurrence of needle in text
fn at(text: &str, needle: &str, n: usize) -> usize {
    let mut from = 0;
    for i in 0.. {
        let p = from + text[from..].find(needle).expect("needle in text");
        if i == n {
            return p;
        }
        from = p + 1;
    }
    unreachable!()
}

fn tok() -> LatexEnvToken {
    LatexEnvToken { begin: 0, start: 0, end: 0, name_start: 0, name_end: 0 }
}

fn name_of<'a>(text: &'a str, t: &LatexEnvToken) -> &'a str {
    &text[t.name_start..t.name_end]
}

fn token(text: &str, offset: usize, name_only: bool, t: &mut LatexEnvToken) -> bool {
    // SAFETY: text and its length, a token
    unsafe { latex_edit_token_at(text.as_ptr().cast(), text.len(), offset, name_only.into(), t) != 0 }
}

fn partner_of(text: &str, t: &LatexEnvToken, p: &mut LatexEnvToken) -> bool {
    // SAFETY: text and its length, two tokens
    unsafe { latex_edit_partner(text.as_ptr().cast(), text.len(), t, p) != 0 }
}

fn enclosing_at(text: &str, offset: usize, b: &mut LatexEnvToken, e: &mut LatexEnvToken, closed: &mut i32) -> bool {
    // SAFETY: text and its length, three locations
    unsafe { latex_edit_enclosing(text.as_ptr().cast(), text.len(), offset, b, e, closed) != 0 }
}

fn token_at() {
    let text = "a \\begin{itemize} b \\end {itemize}\n% \\begin{x}\n\\beginx{y} \\endgraf{z}\n";
    let mut t = tok();
    // In the name, at both ends
    assert!(token(text, at(text, "itemize", 0), true, &mut t));
    assert!(t.begin != 0);
    assert_eq!(t.start, 2);
    assert_eq!(t.end, at(text, " b ", 0));
    assert_eq!(name_of(text, &t), "itemize");
    assert!(token(text, at(text, "} b", 0), true, &mut t));
    // On the command word: only when not name_only
    assert!(!token(text, 4, true, &mut t));
    assert!(token(text, 4, false, &mut t));
    // \end with a space before its brace
    assert!(token(text, at(text, "itemize", 1) + 2, true, &mut t));
    assert!(t.begin == 0);
    // Comments, other commands, plain text
    assert!(!token(text, at(text, "{x}", 0) + 1, false, &mut t));
    assert!(!token(text, at(text, "{y}", 0) + 1, false, &mut t));
    assert!(!token(text, at(text, "{z}", 0) + 1, false, &mut t));
    assert!(!token(text, 0, false, &mut t));
}

fn partner() {
    let text = "\\begin{a}\n \\begin{b}\n  \\begin{a}\n  \\end{a}\n \\end{b}\n% \\end{a}\n\\end{a}\n\\end{c}\n";
    let (mut t, mut p) = (tok(), tok());
    // The outer a: past the inner a and the commented \end
    assert!(token(text, 1, false, &mut t));
    assert!(partner_of(text, &t, &mut p));
    assert!(p.begin == 0);
    assert_eq!(p.start, at(text, "\\end{a}", 2));
    // And back
    assert!(partner_of(text, &p, &mut t));
    assert_eq!(t.start, 0);
    // The inner a
    assert!(token(text, at(text, "\\begin{a}", 1), false, &mut t));
    assert!(partner_of(text, &t, &mut p));
    assert_eq!(p.start, at(text, "\\end{a}", 0));
    // An \end without its \begin
    assert!(token(text, at(text, "\\end{c}", 0), false, &mut t));
    assert!(!partner_of(text, &t, &mut p));
}

fn partner_unbalanced() {
    // b is never closed: the \end{a} still closes a
    let text = "\\begin{a}\n\\begin{b}\n\\end{a}\n";
    let (mut t, mut p) = (tok(), tok());
    assert!(token(text, 0, false, &mut t));
    assert!(partner_of(text, &t, &mut p));
    assert_eq!(p.start, at(text, "\\end{a}", 0));
    assert!(token(text, at(text, "\\begin{b}", 0), false, &mut t));
    assert!(!partner_of(text, &t, &mut p));
}

fn verbatim() {
    let text = "\\begin{a}\n\\begin{verbatim}\n\\end{a}\n\\end{verbatim}\n\\end{a}\n";
    let (mut t, mut p) = (tok(), tok());
    assert!(token(text, 0, false, &mut t));
    assert!(partner_of(text, &t, &mut p));
    assert_eq!(p.start, at(text, "\\end{a}", 1));
    assert!(token(text, at(text, "\\begin{verbatim}", 0), false, &mut t));
    assert!(partner_of(text, &t, &mut p));
    assert_eq!(p.start, at(text, "\\end{verbatim}", 0));
}

fn enclosing() {
    let text = "x\n\\begin{a}\n p\n \\begin{b} q \\end{b}\n r\n\\end{a}\n\\begin{c}\n s";
    let (mut b, mut e) = (tok(), tok());
    let mut closed = 0;
    assert!(!enclosing_at(text, 0, &mut b, &mut e, &mut closed));
    assert!(enclosing_at(text, at(text, "p", 0), &mut b, &mut e, &mut closed));
    assert!(closed != 0);
    assert_eq!(b.start, at(text, "\\begin{a}", 0));
    assert_eq!(e.start, at(text, "\\end{a}", 0));
    assert!(enclosing_at(text, at(text, "q", 0), &mut b, &mut e, &mut closed));
    assert_eq!(b.start, at(text, "\\begin{b}", 0));
    assert!(enclosing_at(text, at(text, "r", 0), &mut b, &mut e, &mut closed));
    assert_eq!(b.start, at(text, "\\begin{a}", 0));
    // Inside an \end: still in its environment
    assert!(enclosing_at(text, at(text, "\\end{a}", 0) + 3, &mut b, &mut e, &mut closed));
    assert_eq!(b.start, at(text, "\\begin{a}", 0));
    // An environment left open
    assert!(enclosing_at(text, at(text, "s", 0), &mut b, &mut e, &mut closed));
    assert!(closed == 0);
    assert_eq!(b.start, at(text, "\\begin{c}", 0));
}

/// ASSERT_CLOSE
fn close(text: &str, offset: usize, expected: Option<&str>) {
    // SAFETY: text and its length; the result is handed over
    let got = unsafe { owned(latex_edit_env_to_close(text.as_ptr().cast(), text.len(), offset)) };
    assert_eq!(got.as_deref(), expected, "{text:?} at {offset}");
}

fn env_to_close() {
    let t1 = "  \\begin{itemize}";
    close(t1, t1.len(), Some("itemize"));
    let t2 = "\\begin{tabular}{|l|c|} \nnext";
    close(t2, at(t2, "\n", 0), Some("tabular"));
    let t3 = "\\begin{figure}[htbp]";
    close(t3, t3.len(), Some("figure"));
    // Already closed, text after it, inside it, unfinished arguments
    let t4 = "\\begin{itemize}\n\\item a\n\\end{itemize}\n";
    close(t4, at(t4, "\n", 0), None);
    let t5 = "\\begin{center} text";
    close(t5, t5.len(), None);
    close(t5, 10, None);
    let t6 = "\\begin{tabular}{l";
    close(t6, t6.len(), None);
    // A new list before a closed one of the same name
    let t7 = "\\begin{enumerate}\n\\begin{enumerate}\n\\end{enumerate}\n";
    close(t7, at(t7, "\n", 0), Some("enumerate"));
    // Commented out, an \end on the line
    let t8 = "% \\begin{proof}";
    close(t8, t8.len(), None);
    let t9 = "\\begin{a}\\end{a}";
    close(t9, t9.len(), None);
}

fn valid(name: Option<&str>, len: isize) -> bool {
    let n = name.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { latex_edit_valid_name(n.as_ref().map_or(null(), |n| n.as_ptr()), len) != 0 }
}

fn valid_name() {
    assert!(valid(Some("align*"), -1));
    assert!(valid(Some("my-env_2"), -1));
    assert!(!valid(Some(""), -1));
    assert!(!valid(Some("a b"), -1));
    assert!(!valid(Some("a}"), -1));
    assert!(!valid(None, -1));
    assert!(valid(Some("abc}"), 3));
}
