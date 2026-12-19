//! vim_motion: motions on GtkTextIter, and the text objects (their C cases
//! were in test_vim_regex.c, at /vim_motion/textobjects: the path kept).
//! Texts mark the cursor with '|'.

use crate::support::{cstr, Suite};
use gtk4::glib::translate::FromGlibPtrFull;
use gtk4::prelude::*;
use gtk4::TextBuffer;
use lookin::vim::vim_motion::{
    char_class as vim_char_class, clamp_normal, find_char, first_nonblank, line_end, line_indent, line_is_blank,
    line_is_empty, match_pair, paragraph, sentence, set_vcol, unmatched, vcol as vim_vcol, vcol_end, word_backward,
    word_end, word_end_backward, word_forward,
};
use lookin::vim::vim_motion_textobj::textobj as vim_textobj;
use lookin::vim::vim_text::It;
use std::ffi::c_int;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "vim_motion",
    display: false,
    cases: &[
        ("char_class", char_class),
        ("vcol", vcol),
        ("lines", lines),
        ("words", words),
        ("find", find),
        ("brackets", brackets),
        ("paragraphs_sentences", paragraphs_sentences),
        ("textobjects", textobjects),
    ],
    ..Suite::BASE
};

/// A buffer of text without its '|', and an iterator where it was
fn buffer_with(text: &str) -> (TextBuffer, It) {
    let cur = text.find('|').map_or(0, |i| text[..i].chars().count());
    let s = cstr(&text.replacen('|', "", 1));
    // SAFETY: a new buffer (GTK need not be initialized for one), taken over; a C string
    let buf = unsafe {
        let buf = gtk4::ffi::gtk_text_buffer_new(null_mut());
        gtk4::ffi::gtk_text_buffer_set_text(buf, s.as_ptr(), -1);
        TextBuffer::from_glib_full(buf)
    };
    let it = It(buf.iter_at_offset(cur as c_int));
    (buf, it)
}

#[derive(Clone, Copy)]
enum Kind {
    WFwd,
    WFwdOp,
    WEnd,
    WBack,
    WEndBack,
    Find,
    Match,
    Unmatched,
    Para,
    Sent,
}

/// Offset after the motion, -1 when it fails
fn mv(text: &str, kind: Kind, count: c_int, flag: bool, c: u32) -> c_int {
    let (_buf, mut it) = buffer_with(text);
    let ok = match kind {
        Kind::WFwd => word_forward(&mut it, count, flag, false),
        Kind::WFwdOp => word_forward(&mut it, count, flag, true),
        Kind::WEnd => word_end(&mut it, count, flag),
        Kind::WBack => word_backward(&mut it, count, flag),
        Kind::WEndBack => word_end_backward(&mut it, count, flag),
        Kind::Find => find_char(&mut it, c, count, flag, false, false),
        Kind::Match => match_pair(&mut it),
        Kind::Unmatched => unmatched(&mut it, c, count),
        Kind::Para => paragraph(&mut it, count, flag),
        Kind::Sent => sentence(&mut it, count, flag),
    };
    if ok { it.off() } else { -1 }
}

fn char_class() {
    assert_eq!(vim_char_class(b' ' as u32, false), 0);
    assert_eq!(vim_char_class(0xA0, false), 0);
    assert_eq!(vim_char_class(b'\n' as u32, true), 0);
    assert_eq!(vim_char_class(b'a' as u32, false), 2);
    assert_eq!(vim_char_class(b'_' as u32, false), 2);
    assert_eq!(vim_char_class(b'.' as u32, false), 1);
    assert_eq!(vim_char_class(b'.' as u32, true), 2);
    assert_eq!(vim_char_class(0x65E5, false), 2); // 日
    assert_eq!(vim_char_class(0x3002, false), 1); // 。
}

fn vcol() {
    let (_buf, mut it) = buffer_with("\tab日|c");
    assert_eq!(vim_vcol(&it, 8), 12);
    assert_eq!(vim_vcol(&it, 0), 12);
    assert_eq!(vim_vcol(&it, 4), 8);
    assert_eq!(vcol_end(&it, 4), 9);
    it.set_line_off(3);
    assert_eq!(vcol_end(&it, 4), 8); // wide
    set_vcol(&mut it, 7, 4);
    assert_eq!(it.line_off(), 3);
    set_vcol(&mut it, 2, 4);
    assert_eq!(it.line_off(), 0);
    set_vcol(&mut it, 99, 4);
    assert!(it.ends_line());
    assert_eq!(vcol_end(&it, 4), 10);
}

fn lines() {
    let (buf, it) = buffer_with("  \tx|y\n\n \t\nab");
    let b = buf.as_ptr();
    // SAFETY: the live buffer
    unsafe {
        assert!(!line_is_empty(b, 0));
        assert!(line_is_empty(b, 1));
        assert!(line_is_blank(b, 2));
        assert!(!line_is_empty(b, 2));
        assert_eq!(line_indent(b, 0, 4), 4);
        assert_eq!(line_indent(b, 3, 4), 0);
    }
    let mut p = it;
    first_nonblank(&mut p);
    assert_eq!(p.off(), 3);
    line_end(&mut p);
    assert_eq!(p.off(), 5);
    clamp_normal(&mut p);
    assert_eq!(p.off(), 4);
    p.set_line_off(0);
    assert_eq!(p.off(), 0);
    let mut p = It(buf.iter_at_line(1).unwrap());
    clamp_normal(&mut p); // empty line: stays
    assert_eq!(p.off(), 6);
}

fn words() {
    assert_eq!(mv("|foo.bar baz", Kind::WFwd, 1, false, 0), 3);
    assert_eq!(mv("|foo.bar baz", Kind::WFwd, 1, true, 0), 8);
    assert_eq!(mv("|foo.bar baz", Kind::WFwd, 3, false, 0), 8);
    assert_eq!(mv("fo|o\n\nbar", Kind::WFwd, 1, false, 0), 4); // stops on the empty line
    assert_eq!(mv("fo|o  \nbar", Kind::WFwdOp, 1, false, 0), 5); // dw keeps the newline
    assert_eq!(mv("fo|o  \nbar", Kind::WFwd, 1, false, 0), 6);
    assert_eq!(mv("fo|o\nbar baz", Kind::WFwdOp, 2, false, 0), 8); // only the last word keeps it
    assert_eq!(mv("foo ba|r", Kind::WFwd, 1, false, 0), 7);
    assert_eq!(mv("foo bar|", Kind::WFwd, 1, false, 0), -1);
    assert_eq!(mv("|foo bar", Kind::WEnd, 1, false, 0), 2);
    assert_eq!(mv("fo|o bar", Kind::WEnd, 1, false, 0), 6);
    assert_eq!(mv("|a.b c", Kind::WEnd, 1, true, 0), 2);
    assert_eq!(mv("foo ba|r", Kind::WEnd, 1, false, 0), -1);
    assert_eq!(mv("foo b|ar", Kind::WBack, 1, false, 0), 4);
    assert_eq!(mv("foo |bar", Kind::WBack, 1, false, 0), 0);
    assert_eq!(mv("a.b |c", Kind::WBack, 1, true, 0), 0);
    assert_eq!(mv("foo\n\n|bar", Kind::WBack, 1, false, 0), 4); // the empty line
    assert_eq!(mv("|foo", Kind::WBack, 1, false, 0), -1);
    assert_eq!(mv("foo b|ar", Kind::WEndBack, 1, false, 0), 2);
    assert_eq!(mv("foo bar b|az", Kind::WEndBack, 2, false, 0), 2);
    assert_eq!(mv("f|oo", Kind::WEndBack, 1, false, 0), -1);
}

fn find() {
    assert_eq!(mv("|a b a b", Kind::Find, 1, true, b'b' as u32), 2);
    assert_eq!(mv("|a b a b", Kind::Find, 2, true, b'b' as u32), 6);
    assert_eq!(mv("|a b a b", Kind::Find, 3, true, b'b' as u32), -1);
    assert_eq!(mv("|a b\nb", Kind::Find, 2, true, b'b' as u32), -1);
    assert_eq!(mv("a b a |b", Kind::Find, 1, false, b'a' as u32), 4);
    let (_buf, mut it) = buffer_with("|a b a b");
    assert!(find_char(&mut it, b'b' as u32, 1, true, true, false));
    assert_eq!(it.off(), 1); // t stops before
    assert!(find_char(&mut it, b'b' as u32, 1, true, true, true));
    assert_eq!(it.off(), 5); // ; skips the adjacent one
    assert!(find_char(&mut it, b'a' as u32, 1, false, true, false));
    assert_eq!(it.off(), 5); // T stops after
}

fn brackets() {
    assert_eq!(mv("|x (a [b] c) d", Kind::Match, 1, false, 0), 10);
    assert_eq!(mv("x (a [b] c|) d", Kind::Match, 1, false, 0), 2);
    assert_eq!(mv("x (a [|b] c) d", Kind::Match, 1, false, 0), 5);
    assert_eq!(mv("|x (a", Kind::Match, 1, false, 0), -1);
    assert_eq!(mv("no |brackets", Kind::Match, 1, false, 0), -1);
    assert_eq!(mv("{ ( |a ) }", Kind::Unmatched, 1, false, b'(' as u32), 2);
    assert_eq!(mv("{ ( |a ) }", Kind::Unmatched, 1, false, b'}' as u32), 8);
    assert_eq!(mv("( ( |a ) )", Kind::Unmatched, 2, false, b')' as u32), 8);
    assert_eq!(mv("( ( |a ) )", Kind::Unmatched, 5, false, b')' as u32), 8); // as far as it goes
    assert_eq!(mv("|a ) )", Kind::Unmatched, 1, false, b'(' as u32), -1);
    assert_eq!(mv("|a", Kind::Unmatched, 1, false, b'x' as u32), -1);
}

fn paragraphs_sentences() {
    assert_eq!(mv("|a\nb\n\nc\n\nd", Kind::Para, 1, true, 0), 4);
    assert_eq!(mv("|a\nb\n\nc\n\nd", Kind::Para, 2, true, 0), 7);
    assert_eq!(mv("|a\nb\n\nc\n\nd", Kind::Para, 3, true, 0), 9); // the end
    assert_eq!(mv("a\nb\n\nc\n\n|d", Kind::Para, 1, false, 0), 7);
    assert_eq!(mv("a\n|b", Kind::Para, 1, false, 0), 0);
    assert_eq!(mv("|a", Kind::Para, 1, false, 0), -1);
    assert_eq!(mv("|One. Two! Three", Kind::Sent, 1, true, 0), 5);
    assert_eq!(mv("|One. Two! Three", Kind::Sent, 2, true, 0), 10);
    assert_eq!(mv("|(One.) Two", Kind::Sent, 1, true, 0), 7);
    assert_eq!(mv("|One.\" Two", Kind::Sent, 1, true, 0), 6);
    assert_eq!(mv("|One.' Two", Kind::Sent, 1, true, 0), 6);
    assert_eq!(mv("|a.b c", Kind::Sent, 1, true, 0), 5); // no space after the dot
    assert_eq!(mv("One. Two. Thr|ee", Kind::Sent, 1, false, 0), 10);
    assert_eq!(mv("One.\n\n|Two", Kind::Sent, 1, false, 0), 5);
    assert_eq!(mv("|One", Kind::Sent, 1, false, 0), -1);
}

/// Text object on text with '|' at the cursor: the selected text
fn textobj(text: &str, obj: char, around: bool, count: c_int) -> Option<String> {
    let (buf, it) = buffer_with(text);
    let (mut a, mut b) = (it, it);
    let mut lw = false;
    // SAFETY: the live buffer
    let found = unsafe { vim_textobj(buf.as_ptr(), obj as u32, around, count, &mut a, &mut b, &mut lw) };
    found.then(|| String::from_utf8(a.slice(&b)).unwrap())
}

/// ASSERT_OBJ() of the C (test_vim_regex.c)
fn assert_obj(text: &str, obj: char, around: bool, count: c_int, expected: Option<&str>) {
    assert_eq!(textobj(text, obj, around, count).as_deref(), expected);
}

fn textobjects() {
    assert_obj("foo b|ar baz", 'w', false, 1, Some("bar"));
    assert_obj("foo b|ar baz", 'w', true, 1, Some("bar "));
    assert_obj("foo b|ar", 'w', true, 1, Some(" bar"));
    assert_obj("foo b|ar baz", 'w', false, 3, Some("bar baz"));
    assert_obj("a.b|c.d", 'W', false, 1, Some("a.bc.d"));
    assert_obj("x \"a|b\" y", '"', false, 1, Some("ab"));
    assert_obj("x \"a|b\" y", '"', true, 1, Some("\"ab\" "));
    assert_obj("|x \"ab\" y", '"', false, 1, Some("ab"));
    assert_obj("x 'a\\'|b'", '\'', false, 1, Some("a\\'b"));
    assert_obj("f(a, (b|), c)", '(', false, 1, Some("b"));
    assert_obj("f(a, (b|), c)", '(', false, 2, Some("a, (b), c"));
    assert_obj("f(a, (b|), c)", 'b', true, 1, Some("(b)"));
    assert_obj("|(a)", '(', false, 1, Some("a"));
    assert_obj("(a|)", ')', true, 1, Some("(a)"));
    assert_obj("x [1, |2]", '[', false, 1, Some("1, 2"));
    assert_obj("<div>a<b>|c</b></div>", 't', false, 1, Some("c"));
    assert_obj("<div>a<b>|c</b></div>", 't', false, 2, Some("a<b>c</b>"));
    assert_obj("<div>a<b>c</b>|</div>", 't', true, 1, Some("<div>a<b>c</b></div>"));
    assert_obj("a\n|b\n\nc", 'p', false, 1, Some("a\nb\n"));
    assert_obj("a\n|b\n\nc", 'p', true, 1, Some("a\nb\n\n"));
    assert_obj("One. T|wo. Three.", 's', false, 1, Some("Two."));
    assert_obj("One. T|wo. Three.", 's', true, 1, Some("Two. "));
    assert_obj("x (|", '(', false, 1, None);
}
