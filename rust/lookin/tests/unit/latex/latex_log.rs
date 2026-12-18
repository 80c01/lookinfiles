//! latex_log: messages of a TeX log.

use crate::support::{borrowed, cstr, Suite};
use glib::ffi::g_ptr_array_unref;
use lookin::glib::GPtrArray;
use lookin::latex::latex_log::*;
use std::ffi::{c_char, c_int};
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "latex_log",
    display: false,
    cases: &[
        ("file_line_error", file_line_error),
        ("bang_error", bang_error),
        ("warnings", warnings),
        ("badboxes", badboxes),
        ("wrapped_lines", wrapped_lines),
        ("empty", empty),
    ],
    ..Suite::BASE
};

/// LatexMessageKind (latex_log.h)
const LATEX_MSG_ERROR: c_int = 0;
const LATEX_MSG_WARNING: c_int = 1;
const LATEX_MSG_BADBOX: c_int = 2;

/// The messages of a log, unreferenced when dropped
struct Msgs(*mut GPtrArray);

impl Drop for Msgs {
    fn drop(&mut self) {
        // SAFETY: the array of latex_log_parse()
        unsafe { g_ptr_array_unref(self.0.cast()) };
    }
}

impl Msgs {
    fn len(&self) -> u32 {
        // SAFETY: a live array
        unsafe { (*self.0).len }
    }

    fn msg(&self, i: u32) -> &LatexMessage {
        assert!(i < self.len());
        // SAFETY: an index below the length of an array of LatexMessage
        unsafe { &*(*(*self.0).pdata.add(i as usize) as *const LatexMessage) }
    }

    fn count(&self, kind: c_int) -> u32 {
        // SAFETY: a live array
        unsafe { latex_log_count(self.0, kind) }
    }
}

fn parse(log: &str) -> Msgs {
    let l = cstr(log);
    // SAFETY: a C string
    Msgs(unsafe { latex_log_parse(l.as_ptr(), -1) })
}

fn text(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a C string of a live message
    unsafe { borrowed(p) }
}

fn file_line_error() {
    let log = "This is pdfTeX, Version 3.141592653-2.6-1.40.25 (TeX Live 2023) (preloaded format=pdflatex)\n\
(./main.tex\n\
LaTeX2e <2022-11-01> patch level 1\n\
(/usr/share/texlive/texmf-dist/tex/latex/base/article.cls\n\
Document Class: article 2022/07/02 v1.4n Standard LaTeX document class\n\
(/usr/share/texlive/texmf-dist/tex/latex/base/size10.clo))\n\
(./main.aux)\n\
./main.tex:5: Undefined control sequence.\n\
l.5 Hello \\foo\n              {} world\n\
\n\
./main.tex:7: LaTeX Error: Environment itemz undefined.\n\
\n\
See the LaTeX manual or LaTeX Companion for explanation.\n\
Type  H <return>  for immediate help.\n \
...                                              \n\
\n\
l.7 \\begin{itemz}\n                \n\
[1] (./main.aux) )\n";
    let msgs = parse(log);
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs.msg(0).kind, LATEX_MSG_ERROR);
    assert_eq!(text(msgs.msg(0).file), Some("./main.tex"));
    assert_eq!(msgs.msg(0).line, 5);
    assert_eq!(text(msgs.msg(0).text), Some("Undefined control sequence."));
    assert_eq!(text(msgs.msg(0).context), Some("Hello \\foo {} world"));
    assert_eq!(text(msgs.msg(1).text), Some("LaTeX Error: Environment itemz undefined."));
    assert_eq!(msgs.msg(1).line, 7);
    assert_eq!(text(msgs.msg(1).context), Some("\\begin{itemz}"));
    assert_eq!(msgs.count(LATEX_MSG_ERROR), 2);
    assert_eq!(msgs.count(LATEX_MSG_WARNING), 0);
}

/// Without -file-line-error: "! message", the file from the nesting
fn bang_error() {
    let log = "(./main.tex (./chapters/intro.tex\n\
! Missing $ inserted.\n\
<inserted text> \n                $\n\
l.3 x^\n      2\n\
) (./chapters/end.tex)\n\
! Emergency stop.\n\
<*> main.tex\n";
    let msgs = parse(log);
    assert_eq!(msgs.len(), 2);
    assert_eq!(text(msgs.msg(0).file), Some("./chapters/intro.tex"));
    assert_eq!(msgs.msg(0).line, 3);
    assert_eq!(text(msgs.msg(0).text), Some("Missing $ inserted."));
    assert_eq!(text(msgs.msg(0).context), Some("x^ 2"));
    // intro.tex and end.tex are closed: back in main.tex
    assert_eq!(text(msgs.msg(1).file), Some("./main.tex"));
    assert_eq!(msgs.msg(1).line, 0);
}

fn warnings() {
    let log = "(./main.tex (./sec.tex\n\
LaTeX Warning: Reference `fig:x' on page 1 undefined on input line 12.\n\
\n\
Package hyperref Warning: Token not allowed in a PDF string (Unicode):\n\
(hyperref)                removing `math shift' on input line 20.\n\
\n\
Package hyperref Warning: Token not allowed in a PDF string (Unicode):\n\
(hyperref)                removing `math shift' on input line 20.\n\
\n\
)\n\
LaTeX Font Warning: Font shape `OT1/cmr/bx/sc' undefined\n\
(Font)              using `OT1/cmr/bx/n' instead on input line 30.\n\
\n\
LaTeX Warning: There were undefined references.\n\
)\n";
    let msgs = parse(log);
    assert_eq!(msgs.len(), 4);
    assert_eq!(msgs.msg(0).kind, LATEX_MSG_WARNING);
    assert_eq!(text(msgs.msg(0).text), Some("Reference `fig:x' on page 1 undefined"));
    assert_eq!(text(msgs.msg(0).file), Some("./sec.tex"));
    assert_eq!(msgs.msg(0).line, 12);
    assert_eq!(text(msgs.msg(1).text), Some("Token not allowed in a PDF string (Unicode): removing `math shift'"));
    assert_eq!(msgs.msg(1).line, 20);
    assert_eq!(text(msgs.msg(2).text), Some("Font shape `OT1/cmr/bx/sc' undefined using `OT1/cmr/bx/n' instead"));
    assert_eq!(text(msgs.msg(2).file), Some("./main.tex"));
    assert_eq!(msgs.msg(2).line, 30);
    assert_eq!(text(msgs.msg(3).text), Some("There were undefined references."));
    assert_eq!(msgs.msg(3).line, 0);
}

/// The box content shown after a bad box has parentheses that are not files
fn badboxes() {
    let log = "(./main.tex\n\
Overfull \\hbox (15.2pt too wide) in paragraph at lines 8--10\n\
[]\\OT1/cmr/m/n/10 A (very long) line (with paren\n\
\n\
Underfull \\vbox (badness 10000) has occurred while \\output is active []\n\
\n\
Underfull \\hbox (badness 10000) detected at line 14\n\
[]\n\
\n\
./main.tex:20: Undefined control sequence.\n\
l.20 \\x\n\
\n";
    let msgs = parse(log);
    assert_eq!(msgs.len(), 4);
    assert_eq!(msgs.msg(0).kind, LATEX_MSG_BADBOX);
    assert_eq!(text(msgs.msg(0).text), Some("Overfull \\hbox (15.2pt too wide)"));
    assert_eq!(msgs.msg(0).line, 8);
    assert_eq!(text(msgs.msg(1).text), Some("Underfull \\vbox (badness 10000)"));
    assert_eq!(msgs.msg(1).line, 0);
    assert_eq!(text(msgs.msg(2).file), Some("./main.tex"));
    assert_eq!(msgs.msg(2).line, 14);
    assert_eq!(msgs.count(LATEX_MSG_BADBOX), 3);
    assert_eq!(msgs.msg(3).kind, LATEX_MSG_ERROR);
}

/// Lines of 79 characters continue on the next line
fn wrapped_lines() {
    let mut log = String::from("(");
    let dir = "d".repeat(79 - 1 - "/a/".len());
    log.push_str(&format!("/a/{dir}\n"));
    log.push_str("/chapter.tex\n");
    let warning = "LaTeX Warning: Citation `k' on page 2 undefined ";
    let text_ = "w".repeat(79 - warning.len() - 1);
    log.push_str(&format!("{warning}{text_} \n"));
    log.push_str("on input line 4.\n");
    // SAFETY: the bytes of log and their count
    let msgs = Msgs(unsafe { latex_log_parse(log.as_ptr().cast(), log.len() as isize) });
    assert_eq!(msgs.len(), 1);
    let file = format!("/a/{dir}/chapter.tex");
    assert_eq!(text(msgs.msg(0).file), Some(file.as_str()));
    assert_eq!(msgs.msg(0).line, 4);
}

fn empty() {
    // SAFETY: NULL and no length
    let msgs = Msgs(unsafe { latex_log_parse(null(), 0) });
    assert_eq!(msgs.len(), 0);
    drop(msgs);
    let msgs = parse("No pages of output.\n");
    assert_eq!(msgs.len(), 0);
    assert_eq!(msgs.count(LATEX_MSG_ERROR), 0);
}
