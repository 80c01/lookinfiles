//! Unit tests of md_show (rust/lookin/src/markup/md_show.rs): an MdOut shown
//! in a text buffer: its text, its tags by name (unknown names skipped), its
//! links (the old ones forgotten), pictures, glyphs and formulas as
//! paintables in place of their characters (a formula lowered by a rise
//! tag), a table as a grid with a view and nothing without, code coloured
//! like the editor (md_hl_* tags). Needs a display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{cstr, owned, setenv, Suite};
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::translate::FromGlibPtrNone;
use gtk4::prelude::*;
use lookin::markup::markdown::ensure_markdown_tags;
use lookin::markup::markdown_link::{markdown_link_add, markdown_link_attach, markdown_link_count, markdown_link_get};
use lookin::markup::md_out::*;
use lookin::markup::md_show::md_out_show;
use std::ffi::CStr;
use std::mem::MaybeUninit;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "md_show",
    display: true,
    cases: &[("text_tags_links", text_tags_links), ("objects", objects), ("table_view", table_view), ("code", code)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn iter_at(buffer: *mut g::GtkTextBuffer, offset: i32) -> g::GtkTextIter {
    // SAFETY: a live buffer; the iterator is filled by GTK
    unsafe {
        let mut it = MaybeUninit::<g::GtkTextIter>::uninit();
        g::gtk_text_buffer_get_iter_at_offset(buffer, it.as_mut_ptr(), offset);
        it.assume_init()
    }
}

fn bounds(buffer: *mut g::GtkTextBuffer) -> (g::GtkTextIter, g::GtkTextIter) {
    // SAFETY: a live buffer; the iterators are filled by GTK
    unsafe {
        let mut a = MaybeUninit::<g::GtkTextIter>::uninit();
        let mut b = MaybeUninit::<g::GtkTextIter>::uninit();
        g::gtk_text_buffer_get_bounds(buffer, a.as_mut_ptr(), b.as_mut_ptr());
        (a.assume_init(), b.assume_init())
    }
}

fn has_tag_at(buffer: *mut g::GtkTextBuffer, offset: i32, name: &str) -> bool {
    let it = iter_at(buffer, offset);
    let n = cstr(name);
    // SAFETY: a live buffer and one of its iterators
    unsafe {
        let tag = g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(buffer), n.as_ptr());
        !tag.is_null() && g::gtk_text_iter_has_tag(&it, tag) != 0
    }
}

fn paintable_at(buffer: *mut g::GtkTextBuffer, offset: i32) -> *mut gtk4::gdk::ffi::GdkPaintable {
    let it = iter_at(buffer, offset);
    // SAFETY: an iterator of a live buffer
    unsafe { g::gtk_text_iter_get_paintable(&it) }
}

fn ensure(buffer: *mut g::GtkTextBuffer) {
    // SAFETY: a live buffer
    unsafe { ensure_markdown_tags(buffer) };
}

fn append(md: &mut MdOut, text: &str) {
    md_out_append(md, text.as_bytes());
}

/// The names of the tags at offset with their object
fn tags_at(buffer: *mut g::GtkTextBuffer, offset: i32) -> Vec<(Option<String>, gtk4::TextTag)> {
    let it = iter_at(buffer, offset);
    let mut out = Vec::new();
    // SAFETY: an iterator of a live buffer; the list is freed here
    unsafe {
        let tags = g::gtk_text_iter_get_tags(&it);
        let mut l = tags;
        while !l.is_null() {
            let t = gtk4::TextTag::from_glib_none((*l).data as *mut g::GtkTextTag);
            out.push((t.property::<Option<String>>("name"), t));
            l = (*l).next;
        }
        glib::ffi::g_slist_free(tags);
    }
    out
}

fn text_tags_links() {
    if no_display() {
        return;
    }
    // SAFETY: GTK is started; the view is held by the case
    let view = unsafe {
        let v = g::gtk_text_view_new().cast::<g::GtkTextView>();
        gobject::g_object_ref_sink(v.cast());
        markdown_link_attach(&gtk4::glib::translate::from_glib_none(v), |_, _| {});
        v
    };
    // SAFETY: a live view
    let buffer = unsafe { g::gtk_text_view_get_buffer(view) };
    ensure(buffer);
    // SAFETY: a live buffer and its iterators, C strings
    unsafe {
        g::gtk_text_buffer_set_text(buffer, c"old text".as_ptr(), -1);
        let (a, b) = bounds(buffer);
        let rb: gtk4::TextBuffer = gtk4::glib::translate::from_glib_none(buffer);
        let (a, b) = (rb.iter_at_offset(g::gtk_text_iter_get_offset(&a)), rb.iter_at_offset(g::gtk_text_iter_get_offset(&b)));
        markdown_link_add(&rb, &a, &b, b"old.md");
    }

    let mut md = md_out_new();
    md_out_append_tagged(&mut md, b"Bold", Some(b"md_bold"));
    append(&mut md, " and ");
    let start = md_out_offset(&md);
    append(&mut md, "link");
    md_out_link_from(&mut md, start, b"http://x.org");
    md_out_append_tagged(&mut md, b" odd", Some(b"no_such_tag"));
    // SAFETY: a live buffer and its view
    unsafe { md_out_show(buffer, view, &md) };

    let (a, b) = bounds(buffer);
    // SAFETY: iterators of the buffer; a new string handed over
    let text = unsafe { owned(g::gtk_text_buffer_get_text(buffer, &a, &b, 1)) };
    assert_eq!(text.as_deref(), Some("Bold and link odd"));
    assert!(has_tag_at(buffer, 0, "md_bold"));
    assert!(has_tag_at(buffer, 3, "md_bold"));
    assert!(!has_tag_at(buffer, 4, "md_bold"));
    assert!(!has_tag_at(buffer, 14, "md_bold"));
    // SAFETY: a live buffer and its iterators
    unsafe {
        assert!(g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(buffer), c"no_such_tag".as_ptr()).is_null());
        let rb: gtk4::TextBuffer = gtk4::glib::translate::from_glib_none(buffer);
        assert_eq!(markdown_link_count(&rb), 1);
        let (url, a, b) = markdown_link_get(&rb, 0).unwrap();
        assert_eq!(url, b"http://x.org");
        assert_eq!(a.offset(), 9);
        assert_eq!(b.offset(), 13);
        gobject::g_object_unref(view.cast());
    }
}

/// A table of one row of one cell "x": (rows, aligns)
fn one_cell() -> (Vec<Vec<Vec<u8>>>, Vec<Vec<u8>>) {
    (vec![vec![b"x".to_vec()]], Vec::new())
}

fn objects() {
    if no_display() {
        return;
    }
    // SAFETY: GTK is started
    let buffer = unsafe { g::gtk_text_buffer_new(null_mut()) };
    ensure(buffer);
    let mut md = md_out_new();
    append(&mut md, "a");
    let pix = gtk4::gdk_pixbuf::Pixbuf::new(gtk4::gdk_pixbuf::Colorspace::Rgb, false, 8, 30, 20).expect("a pixbuf");
    md_out_add_image(&mut md, pix.upcast_ref());
    md_out_add_glyph(&mut md, Some(b"note"), None);
    md_out_add_math(&mut md, Some(b"a_{i_j}"), false);
    let (rows, aligns) = one_cell();
    md_out_add_table(&mut md, rows, aligns, 1);
    append(&mut md, "z");
    // SAFETY: a live buffer, no view
    unsafe { md_out_show(buffer, null_mut(), &md) };

    let p = paintable_at(buffer, 1);
    assert!(!p.is_null());
    // SAFETY: a live paintable
    assert_eq!(unsafe { gtk4::gdk::ffi::gdk_paintable_get_intrinsic_width(p) }, 30);
    assert!(!paintable_at(buffer, 2).is_null()); // the glyph, then a space
    let math = paintable_at(buffer, 4);
    assert!(!math.is_null());
    // SAFETY: a live GObject; its type name is static
    assert_eq!(unsafe { CStr::from_ptr(gobject::g_type_name_from_instance(math.cast())) }.to_str(), Ok("MathPaintable"));
    // lowered: a rise tag of its descent
    let mut rise = 0;
    for (name, tag) in tags_at(buffer, 4) {
        if let Some(n) = name.as_deref().and_then(|n| n.strip_prefix("md_math_rise_")) {
            rise = tag.property::<i32>("rise");
            // atoi() of the rest
            let digits: String = n.chars().take_while(|c| c.is_ascii_digit()).collect();
            assert_eq!(rise, -digits.parse::<i32>().unwrap_or(0) * gtk4::pango::SCALE);
        }
    }
    assert!(rise < 0);
    assert_eq!(rise % gtk4::pango::SCALE, 0);
    // No view: the table's character goes, nothing in its place
    let (a, b) = bounds(buffer);
    // SAFETY: iterators of the buffer; a new string handed over
    let text = unsafe { owned(g::gtk_text_buffer_get_slice(buffer, &a, &b, 0)) }.unwrap();
    assert!(text.ends_with("\nz"));
    assert_eq!(text.chars().count(), 7); // a, image, glyph, space, math, (table gone) \n z
    // SAFETY: the buffer of the case
    unsafe { gobject::g_object_unref(buffer.cast()) };
}

fn table_view() {
    if no_display() {
        return;
    }
    // SAFETY: GTK is started; the widgets go into the test's window; the
    // rows handed over
    unsafe {
        let sw = g::gtk_scrolled_window_new();
        let view = g::gtk_text_view_new().cast::<g::GtkTextView>();
        g::gtk_scrolled_window_set_child(sw.cast(), view.cast());
        let win = window(sw);
        let buffer = g::gtk_text_view_get_buffer(view);
        ensure(buffer);
        let mut md = md_out_new();
        let (rows, aligns) = one_cell();
        md_out_add_table(&mut md, rows, aligns, 1);
        md_out_show(buffer, view, &md);
        let it = iter_at(buffer, 0);
        assert!(!g::gtk_text_iter_get_child_anchor(&it).is_null());
        g::gtk_window_destroy(win.cast());
    }
}

#[cfg(have_gsv)]
fn code() {
    use lookin::theme::text_style::text_style_refresh_scheme;
    if no_display() {
        return;
    }
    text_style_refresh_scheme(1);
    // SAFETY: GTK is started
    let buffer = unsafe { g::gtk_text_buffer_new(null_mut()) };
    ensure(buffer);
    let mut md = md_out_new();
    let code = b"int main(void) { return 0; }\n";
    append(&mut md, "> ");
    let start = md_out_offset(&md);
    md_out_append(&mut md, code);
    md_out_add_code(&mut md, start, Some(code), Some(b"C{.line-numbers}"));
    // SAFETY: a live buffer, no view
    unsafe { md_out_show(buffer, null_mut(), &md) };
    // "int": a keyword colour
    let coloured = tags_at(buffer, 2).iter().any(|(n, _)| n.as_deref().is_some_and(|n| n.starts_with("md_hl_")));
    assert!(coloured);
    // "> " is not code
    assert!(tags_at(buffer, 0).is_empty());
    // SAFETY: the buffer of the case
    unsafe { gobject::g_object_unref(buffer.cast()) };
}

#[cfg(not(have_gsv))]
fn code() {}
