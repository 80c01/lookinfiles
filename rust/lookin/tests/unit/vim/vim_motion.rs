//! vim_motion: motions on GtkTextIter, and the text objects (their C cases
//! were in test_vim_regex.c, at /vim_motion/textobjects: the path kept).
//! Texts mark the cursor with '|'.

use crate::support::{cstr, owned, Suite};
use gtk4::ffi::{
    gtk_text_buffer_get_iter_at_line, gtk_text_buffer_get_iter_at_offset, gtk_text_buffer_new, gtk_text_buffer_set_text,
    gtk_text_iter_get_line_offset, gtk_text_iter_get_offset, gtk_text_iter_get_slice, gtk_text_iter_set_line_offset,
    GtkTextBuffer, GtkTextIter,
};
use lookin::vim::vim_motion::{
    vim_char_class, vim_iter_at_line_end, vim_iter_clamp_normal, vim_iter_first_nonblank, vim_iter_line_end, vim_iter_line_start,
    vim_iter_set_vcol, vim_iter_vcol, vim_iter_vcol_end, vim_line_indent, vim_line_is_blank, vim_line_is_empty,
    vim_motion_find_char, vim_motion_match_pair, vim_motion_paragraph, vim_motion_sentence, vim_motion_unmatched,
    vim_motion_word_backward, vim_motion_word_end, vim_motion_word_end_backward, vim_motion_word_forward,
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
fn buffer_with(text: &str, at: &mut GtkTextIter) -> *mut GtkTextBuffer {
    let cur = text.find('|').map_or(0, |i| text[..i].chars().count());
    let s = cstr(&text.replacen('|', "", 1));
    // SAFETY: a new buffer; a C string; an iterator of ours
    unsafe {
        let buf = gtk_text_buffer_new(null_mut());
        gtk_text_buffer_set_text(buf, s.as_ptr(), -1);
        gtk_text_buffer_get_iter_at_offset(buf, at, cur as c_int);
        buf
    }
}

fn unref(buf: *mut GtkTextBuffer) {
    // SAFETY: a buffer of buffer_with(), freed once
    unsafe { glib::gobject_ffi::g_object_unref(buf.cast()) };
}

fn new_iter() -> GtkTextIter {
    // SAFETY: a plain struct, set by GTK before use
    unsafe { std::mem::zeroed() }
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
    let mut it = new_iter();
    let buf = buffer_with(text, &mut it);
    let flag = flag as i32;
    // SAFETY: an iterator of the live buffer
    let ok = unsafe {
        match kind {
            Kind::WFwd => vim_motion_word_forward(&mut it, count, flag, 0),
            Kind::WFwdOp => vim_motion_word_forward(&mut it, count, flag, 1),
            Kind::WEnd => vim_motion_word_end(&mut it, count, flag),
            Kind::WBack => vim_motion_word_backward(&mut it, count, flag),
            Kind::WEndBack => vim_motion_word_end_backward(&mut it, count, flag),
            Kind::Find => vim_motion_find_char(&mut it, c, count, flag, 0, 0),
            Kind::Match => vim_motion_match_pair(&mut it),
            Kind::Unmatched => vim_motion_unmatched(&mut it, c, count),
            Kind::Para => vim_motion_paragraph(&mut it, count, flag),
            Kind::Sent => vim_motion_sentence(&mut it, count, flag),
        }
    } != 0;
    // SAFETY: an iterator of the live buffer
    let off = if ok { unsafe { gtk_text_iter_get_offset(&it) } } else { -1 };
    unref(buf);
    off
}

fn char_class() {
    assert_eq!(vim_char_class(b' ' as u32, 0), 0);
    assert_eq!(vim_char_class(0xA0, 0), 0);
    assert_eq!(vim_char_class(b'\n' as u32, 1), 0);
    assert_eq!(vim_char_class(b'a' as u32, 0), 2);
    assert_eq!(vim_char_class(b'_' as u32, 0), 2);
    assert_eq!(vim_char_class(b'.' as u32, 0), 1);
    assert_eq!(vim_char_class(b'.' as u32, 1), 2);
    assert_eq!(vim_char_class(0x65E5, 0), 2); // 日
    assert_eq!(vim_char_class(0x3002, 0), 1); // 。
}

fn vcol() {
    let mut it = new_iter();
    let buf = buffer_with("\tab日|c", &mut it);
    // SAFETY: an iterator of the live buffer
    unsafe {
        assert_eq!(vim_iter_vcol(&it, 8), 12);
        assert_eq!(vim_iter_vcol(&it, 0), 12);
        assert_eq!(vim_iter_vcol(&it, 4), 8);
        assert_eq!(vim_iter_vcol_end(&it, 4), 9);
        gtk_text_iter_set_line_offset(&mut it, 3);
        assert_eq!(vim_iter_vcol_end(&it, 4), 8); // wide
        vim_iter_set_vcol(&mut it, 7, 4);
        assert_eq!(gtk_text_iter_get_line_offset(&it), 3);
        vim_iter_set_vcol(&mut it, 2, 4);
        assert_eq!(gtk_text_iter_get_line_offset(&it), 0);
        vim_iter_set_vcol(&mut it, 99, 4);
        assert!(vim_iter_at_line_end(&it) != 0);
        assert_eq!(vim_iter_vcol_end(&it, 4), 10);
    }
    unref(buf);
}

fn lines() {
    let mut it = new_iter();
    let buf = buffer_with("  \tx|y\n\n \t\nab", &mut it);
    // SAFETY: the live buffer and its iterators
    unsafe {
        assert!(vim_line_is_empty(buf.cast(), 0) == 0);
        assert!(vim_line_is_empty(buf.cast(), 1) != 0);
        assert!(vim_line_is_blank(buf.cast(), 2) != 0);
        assert!(vim_line_is_empty(buf.cast(), 2) == 0);
        assert_eq!(vim_line_indent(buf.cast(), 0, 4), 4);
        assert_eq!(vim_line_indent(buf.cast(), 3, 4), 0);
        let mut p = it;
        vim_iter_first_nonblank(&mut p);
        assert_eq!(gtk_text_iter_get_offset(&p), 3);
        vim_iter_line_end(&mut p);
        assert_eq!(gtk_text_iter_get_offset(&p), 5);
        vim_iter_clamp_normal(&mut p);
        assert_eq!(gtk_text_iter_get_offset(&p), 4);
        vim_iter_line_start(&mut p);
        assert_eq!(gtk_text_iter_get_offset(&p), 0);
        gtk_text_buffer_get_iter_at_line(buf, &mut p, 1);
        vim_iter_clamp_normal(&mut p); // empty line: stays
        assert_eq!(gtk_text_iter_get_offset(&p), 6);
    }
    unref(buf);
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
    let mut it = new_iter();
    let buf = buffer_with("|a b a b", &mut it);
    // SAFETY: an iterator of the live buffer
    unsafe {
        assert!(vim_motion_find_char(&mut it, b'b' as u32, 1, 1, 1, 0) != 0);
        assert_eq!(gtk_text_iter_get_offset(&it), 1); // t stops before
        assert!(vim_motion_find_char(&mut it, b'b' as u32, 1, 1, 1, 1) != 0);
        assert_eq!(gtk_text_iter_get_offset(&it), 5); // ; skips the adjacent one
        assert!(vim_motion_find_char(&mut it, b'a' as u32, 1, 0, 1, 0) != 0);
        assert_eq!(gtk_text_iter_get_offset(&it), 5); // T stops after
    }
    unref(buf);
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
    let mut it0 = new_iter();
    let buf = buffer_with(text, &mut it0);
    let mut lw = false;
    // SAFETY: iterators of the live buffer; the slice handed over
    let out = unsafe {
        let (mut a, mut b) = (It::of(&it0), It::of(&it0));
        if vim_textobj(buf.cast(), obj as u32, around, count, &mut a, &mut b, &mut lw) {
            owned(gtk_text_iter_get_slice(a.p(), b.p()))
        } else {
            None
        }
    };
    unref(buf);
    out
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
