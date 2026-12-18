//! Unit tests of preview_doc_view (rust/lookin/src/preview/preview_doc_view.rs):
//! a styled document shown in a text view (its tags, the view's wrapping and
//! font), argument spans (font, family, scale bounds, colours made readable,
//! highlights, paragraphs; malformed ones ignored), images (decoded and
//! scaled to the view, pixels, undecodable ones left as their placeholder),
//! the cursor at the top or the end, the top of slides kept across a new
//! drawing, insert at the end of a buffer, HTML and Markdown sources handed
//! to their renderers. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, iterate, owned, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::gdk_pixbuf::ffi as pixbuf;
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::preview::preview_doc::{preview_doc_add_arg_span, preview_doc_add_image, preview_doc_add_paragraph_span,
                                   preview_doc_add_pixels, preview_doc_add_span, preview_doc_append,
                                   preview_doc_free, preview_doc_new, preview_doc_new_source, PreviewDoc,
                                   PreviewParagraph};
use lookin::preview::preview_doc_view::{preview_doc_insert, preview_doc_keep_top, preview_doc_show};
use lookin::theme::palette::{palette_color, ROLES};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "preview_doc_view",
    display: true,
    cases: &[
        ("styles", styles),
        ("args", args),
        ("images", images),
        ("kept_top", kept_top),
        ("sources", sources),
    ],
    ..Suite::BASE
};

// PreviewStyle, PreviewDocFormat, PreviewAlign (src/preview/preview_doc.h)
const PREVIEW_STYLE_PLAIN: c_int = 0;
const PREVIEW_STYLE_TITLE: c_int = 1;
const PREVIEW_STYLE_BOLD: c_int = 4;
const PREVIEW_STYLE_ITALIC: c_int = 5;
const PREVIEW_STYLE_CODE: c_int = 28;
const PREVIEW_STYLE_FONT: c_int = 33;
const PREVIEW_STYLE_SUBSCRIPT: c_int = 35;
const PREVIEW_STYLE_TABLE: c_int = 36;
const PREVIEW_STYLE_FAMILY: c_int = 37;
const PREVIEW_STYLE_SCALE: c_int = 38;
const PREVIEW_STYLE_COLOR: c_int = 39;
const PREVIEW_STYLE_HIGHLIGHT: c_int = 40;
const PREVIEW_STYLE_PARAGRAPH: c_int = 41;
const PREVIEW_STYLE_OUTLINE6: c_int = 47;
use lookin::preview::preview_doc::{PREVIEW_DOC_HTML, PREVIEW_DOC_MARKDOWN};
const PREVIEW_ALIGN_RIGHT: c_int = 2;
use gtk4::pango::ffi::PANGO_SCALE;

/// PAL_<NAME> (src/theme/palette.h): the index of the role in ROLES
fn pal(name: &str) -> c_int {
    ROLES.iter().position(|r| r.0.to_str() == Ok(name)).expect("a role") as c_int
}

struct Fixture {
    win: *mut g::GtkWidget,
    sw: *mut g::GtkWidget,
    view: *mut g::GtkWidget,
    buffer: *mut g::GtkTextBuffer,
}

fn now() -> i64 {
    // SAFETY: a plain GLib call
    unsafe { glib::g_get_monotonic_time() }
}

fn usleep(us: u64) {
    // SAFETY: a plain GLib call
    unsafe { glib::g_usleep(us as _) };
}

fn width_of(w: *mut g::GtkWidget) -> c_int {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_width(w) }
}

fn spin_frames(w: *mut g::GtkWidget) {
    for _ in 0..20 {
        while iterate(false) {}
        if width_of(w) > 0 {
            break;
        }
        usleep(5000);
    }
}

fn setup(width: c_int) -> Fixture {
    // SAFETY: GTK is started
    let f = unsafe {
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), width, 300);
        let view = g::gtk_text_view_new();
        let sw = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(sw.cast(), view);
        g::gtk_window_set_child(win.cast(), sw);
        g::gtk_text_view_set_left_margin(view.cast(), 0);
        g::gtk_text_view_set_right_margin(view.cast(), 0);
        g::gtk_window_present(win.cast());
        let buffer = g::gtk_text_view_get_buffer(view.cast());
        Fixture { win, sw, view, buffer }
    };
    let cap = now() + 5_000_000;
    while width_of(f.view) < width - 50 && now() < cap {
        iterate(false);
        usleep(1000);
    }
    f
}

fn teardown(f: Fixture) {
    // SAFETY: the fixture's window
    unsafe { g::gtk_window_destroy(f.win.cast()) };
}

fn view(f: &Fixture) -> *mut g::GtkTextView {
    f.view.cast()
}

fn iter() -> g::GtkTextIter {
    // SAFETY: a plain structure, filled by GTK before use
    unsafe { std::mem::zeroed() }
}

fn lookup(f: &Fixture, name: &str) -> *mut g::GtkTextTag {
    let n = cstr(name);
    // SAFETY: a live buffer
    unsafe { g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(f.buffer), n.as_ptr()) }
}

fn table_size(f: &Fixture) -> c_int {
    // SAFETY: a live buffer
    unsafe { g::gtk_text_tag_table_get_size(g::gtk_text_buffer_get_tag_table(f.buffer)) }
}

fn has_tag(f: &Fixture, offset: c_int, name: &str) -> bool {
    let mut it = iter();
    let tag = lookup(f, name);
    // SAFETY: a live buffer and tag
    unsafe {
        g::gtk_text_buffer_get_iter_at_offset(f.buffer, &mut it, offset);
        !tag.is_null() && g::gtk_text_iter_has_tag(&it, tag) != 0
    }
}

/// The name of a tag
fn tag_name(t: *mut g::GtkTextTag) -> Option<String> {
    let mut name: *mut c_char = null_mut();
    // SAFETY: a live tag; a string property, handed over; NULL-terminated
    unsafe {
        gobject::g_object_get(t.cast(), c"name".as_ptr(), &mut name as *mut *mut c_char, null::<c_char>());
        owned(name)
    }
}

/// The tag named prefix:arg:<background> on offset, or NULL
fn arg_tag_at(f: &Fixture, offset: c_int, prefix: &str) -> *mut g::GtkTextTag {
    let mut it = iter();
    let mut found = null_mut();
    // SAFETY: a live buffer; the list freed here, its tags kept by the table
    unsafe {
        g::gtk_text_buffer_get_iter_at_offset(f.buffer, &mut it, offset);
        let tags = g::gtk_text_iter_get_tags(&it);
        let mut l = tags;
        while !l.is_null() {
            let t = (*l).data as *mut g::GtkTextTag;
            if tag_name(t).is_some_and(|n| n.starts_with(prefix)) {
                found = t;
            }
            l = (*l).next;
        }
        glib::g_slist_free(tags);
    }
    found
}

fn get_int(t: *mut g::GtkTextTag, prop: &str) -> c_int {
    let p = cstr(prop);
    let mut v: c_int = 0;
    // SAFETY: a live tag; an int, enum or boolean property; NULL-terminated
    unsafe { gobject::g_object_get(t.cast(), p.as_ptr(), &mut v as *mut c_int, null::<c_char>()) };
    v
}

fn get_double(t: *mut g::GtkTextTag, prop: &str) -> f64 {
    let p = cstr(prop);
    let mut v: f64 = 0.0;
    // SAFETY: a live tag; a double property; NULL-terminated
    unsafe { gobject::g_object_get(t.cast(), p.as_ptr(), &mut v as *mut f64, null::<c_char>()) };
    v
}

fn get_string(t: *mut g::GtkTextTag, prop: &str) -> Option<String> {
    let p = cstr(prop);
    let mut v: *mut c_char = null_mut();
    // SAFETY: a live tag; a string property, handed over; NULL-terminated
    unsafe {
        gobject::g_object_get(t.cast(), p.as_ptr(), &mut v as *mut *mut c_char, null::<c_char>());
        owned(v)
    }
}

/// A GdkRGBA property (copied)
fn get_rgba(t: *mut g::GtkTextTag, prop: &str) -> Option<gdk::GdkRGBA> {
    let p = cstr(prop);
    let mut v: *mut gdk::GdkRGBA = null_mut();
    // SAFETY: a live tag; a boxed property, copied then freed; NULL-terminated
    unsafe {
        gobject::g_object_get(t.cast(), p.as_ptr(), &mut v as *mut *mut gdk::GdkRGBA, null::<c_char>());
        if v.is_null() {
            return None;
        }
        let c = *v;
        gdk::gdk_rgba_free(v);
        Some(c)
    }
}

fn cursor(f: &Fixture) -> c_int {
    let mut it = iter();
    // SAFETY: a live buffer
    unsafe {
        g::gtk_text_buffer_get_iter_at_mark(f.buffer, &mut it, g::gtk_text_buffer_get_insert(f.buffer));
        g::gtk_text_iter_get_offset(&it)
    }
}

fn text(f: &Fixture) -> String {
    let (mut a, mut b) = (iter(), iter());
    // SAFETY: a live buffer; the text handed over
    unsafe {
        g::gtk_text_buffer_get_bounds(f.buffer, &mut a, &mut b);
        owned(g::gtk_text_buffer_get_text(f.buffer, &a, &b, 1)).unwrap()
    }
}

fn png_bytes(w: c_int, h: c_int) -> *mut glib::GBytes {
    let mut buf: *mut u8 = null_mut();
    let mut len: usize = 0;
    // SAFETY: a new pixbuf; its PNG handed over to the bytes
    unsafe {
        let pix = pixbuf::gdk_pixbuf_new(pixbuf::GDK_COLORSPACE_RGB, 1, 8, w, h);
        pixbuf::gdk_pixbuf_fill(pix, 0x336699ff);
        assert!(pixbuf::gdk_pixbuf_save_to_buffer(pix, &mut buf, &mut len, c"png".as_ptr(), null_mut(),
                                                  null::<c_char>()) != 0);
        gobject::g_object_unref(pix.cast());
        glib::g_bytes_new_take(buf.cast(), len)
    }
}

fn unref_bytes(b: *mut glib::GBytes) {
    // SAFETY: our reference
    unsafe { glib::g_bytes_unref(b) };
}

/// Width of the paintable at offset, or -1
fn paintable_width(f: &Fixture, offset: c_int) -> c_int {
    let mut it = iter();
    // SAFETY: a live buffer
    unsafe {
        g::gtk_text_buffer_get_iter_at_offset(f.buffer, &mut it, offset);
        let p = g::gtk_text_iter_get_paintable(&it);
        if p.is_null() {
            -1
        } else {
            gdk::gdk_paintable_get_intrinsic_width(p)
        }
    }
}

fn append(doc: *mut PreviewDoc, style: c_int, t: &str) {
    let c = cstr(t);
    // SAFETY: a live doc
    unsafe { preview_doc_append(doc, style, c.as_ptr()) };
}

fn arg_span(doc: *mut PreviewDoc, start: c_int, end: c_int, style: c_int, arg: &str) {
    let c = cstr(arg);
    // SAFETY: a live doc
    unsafe { preview_doc_add_arg_span(doc, start, end, style, c.as_ptr()) };
}

fn span(doc: *mut PreviewDoc, start: c_int, end: c_int, style: c_int) {
    // SAFETY: a live doc
    unsafe { preview_doc_add_span(doc, start, end, style) };
}

fn image(doc: *mut PreviewDoc, bytes: *mut glib::GBytes, max: c_int) {
    // SAFETY: a live doc; the bytes referenced by it
    unsafe { preview_doc_add_image(doc, bytes.cast(), max) };
}

fn show(f: &Fixture, doc: *mut PreviewDoc, path: Option<&str>, name: Option<&str>, size: i64) {
    let (p, n) = (path.map(cstr), name.map(cstr));
    // SAFETY: a live view and doc; strings or NULL
    unsafe {
        preview_doc_show(view(f), doc, p.as_ref().map_or(null(), |c| c.as_ptr()),
                         n.as_ref().map_or(null(), |c| c.as_ptr()), size)
    };
}

fn free_doc(doc: *mut PreviewDoc) {
    // SAFETY: a doc of preview_doc_new*(), freed once
    unsafe { preview_doc_free(doc) };
}

fn data(f: &Fixture, key: &str) -> *mut c_void {
    let k = cstr(key);
    // SAFETY: a live buffer
    unsafe { gobject::g_object_get_data(f.buffer.cast(), k.as_ptr()) }
}

fn set_data(f: &Fixture, key: &str, v: *mut c_void) {
    let k = cstr(key);
    // SAFETY: a live buffer
    unsafe { gobject::g_object_set_data(f.buffer.cast(), k.as_ptr(), v) };
}

fn wrap_mode(f: &Fixture) -> c_int {
    // SAFETY: a live view
    unsafe { g::gtk_text_view_get_wrap_mode(view(f)) }
}

fn monospace(f: &Fixture) -> bool {
    // SAFETY: a live view
    unsafe { g::gtk_text_view_get_monospace(view(f)) != 0 }
}

fn styles() {
    if no_display() {
        return;
    }
    let f = setup(600);
    let doc = preview_doc_new();
    append(doc, PREVIEW_STYLE_TITLE, "Title"); // 0..5
    append(doc, PREVIEW_STYLE_PLAIN, " ");
    append(doc, PREVIEW_STYLE_CODE, "code"); // 6..10
    append(doc, PREVIEW_STYLE_OUTLINE6, "h6"); // 10..12
    append(doc, PREVIEW_STYLE_TABLE, "grid"); // 12..16
    append(doc, PREVIEW_STYLE_SUBSCRIPT, "2"); // 16
    append(doc, PREVIEW_STYLE_PLAIN, " after");
    // SAFETY: a live doc
    unsafe {
        (*doc).monospace = 0;
        (*doc).wrap = 1;
    }
    show(&f, doc, Some("/a.doc"), Some("a.doc"), 10);
    assert_eq!(text(&f), "Title codeh6grid2 after");
    assert!(has_tag(&f, 0, "pd_title"));
    assert!(!has_tag(&f, 5, "pd_title"));
    assert!(has_tag(&f, 6, "pd_code"));
    assert!(has_tag(&f, 10, "pd_outline_h6"));
    assert!(has_tag(&f, 12, "pd_table"));
    assert!(has_tag(&f, 16, "pd_sub"));
    assert!(!has_tag(&f, 17, "pd_sub"));
    // Their looks
    let title = lookup(&f, "pd_title");
    assert_eq!(get_int(title, "weight"), 700);
    assert_eq!(get_double(title, "scale"), 1.2);
    assert_eq!(get_int(lookup(&f, "pd_table"), "wrap-mode"), g::GTK_WRAP_NONE);
    let sub = lookup(&f, "pd_sub");
    assert_eq!(get_int(sub, "rise"), -2 * PANGO_SCALE);
    assert_eq!(get_double(sub, "scale"), 0.75);
    assert_eq!(get_int(lookup(&f, "pd_indent2"), "left-margin"), 10 + 112);
    // (the C read both into one variable: the last one, weight-set, counts)
    let h6 = lookup(&f, "pd_outline_h6");
    assert_eq!(get_int(h6, "weight-set"), 0);
    assert_eq!(wrap_mode(&f), g::GTK_WRAP_WORD_CHAR);
    assert!(!monospace(&f));
    // The preview's padding, the scroll bar cleared
    // SAFETY: a live view
    unsafe {
        assert_eq!(g::gtk_text_view_get_left_margin(view(&f)), 10);
        assert_eq!(g::gtk_text_view_get_right_margin(view(&f)), 10 + 14);
    }
    assert_eq!(cursor(&f), 0);
    assert_eq!(get_int(lookup(&f, "pd_h1"), "pixels-above-lines"), 8);
    free_doc(doc);

    // No wrapping, monospace; the end in view
    let doc = preview_doc_new();
    append(doc, PREVIEW_STYLE_PLAIN, "one\ntwo\n");
    // SAFETY: a live doc
    unsafe {
        (*doc).wrap = 0;
        (*doc).monospace = 1;
        (*doc).scroll_to_end = 1;
    }
    show(&f, doc, None, None, 0);
    assert_eq!(wrap_mode(&f), g::GTK_WRAP_NONE);
    assert!(monospace(&f));
    assert_eq!(cursor(&f), 8);
    assert!(data(&f, "minimap_paged").is_null());
    free_doc(doc);
    teardown(f);
}

fn args() {
    if no_display() {
        return;
    }
    let f = setup(600);
    let doc = preview_doc_new();
    append(doc, PREVIEW_STYLE_PLAIN, "abcdefghijklmnop");
    arg_span(doc, 0, 1, PREVIEW_STYLE_FONT, "Serif Bold 9");
    arg_span(doc, 1, 2, PREVIEW_STYLE_FAMILY, "@font_code");
    arg_span(doc, 2, 3, PREVIEW_STYLE_SCALE, "1.5");
    arg_span(doc, 3, 4, PREVIEW_STYLE_SCALE, "0.2"); // out of range
    arg_span(doc, 4, 5, PREVIEW_STYLE_SCALE, "10"); // out of range
    arg_span(doc, 5, 6, PREVIEW_STYLE_COLOR, "#000080");
    arg_span(doc, 6, 7, PREVIEW_STYLE_COLOR, "#zz"); // malformed
    arg_span(doc, 7, 8, PREVIEW_STYLE_HIGHLIGHT, "#ffff00");
    let para = PreviewParagraph { align: PREVIEW_ALIGN_RIGHT, left: 10, right: -5, indent: 7, above: 3, below: -1 };
    // SAFETY: a live doc
    unsafe { preview_doc_add_paragraph_span(doc, 8, 9, &para) };
    arg_span(doc, 9, 10, PREVIEW_STYLE_PARAGRAPH, "9 0 0 0 0 0"); // malformed
    arg_span(doc, 10, 11, PREVIEW_STYLE_BOLD, "1 20 10 5 2 2"); // takes no argument
    arg_span(doc, 11, 12, PREVIEW_STYLE_SCALE, "0.21");
    arg_span(doc, 12, 13, PREVIEW_STYLE_SCALE, "9.99");
    show(&f, doc, None, None, 0);
    assert_eq!(get_string(arg_tag_at(&f, 0, "pd_font:Serif Bold 9:"), "font").as_deref(), Some("Serif Bold 9"));
    // A document's family is its own (no palette role)
    assert_eq!(get_string(arg_tag_at(&f, 1, "pd_family:"), "family").as_deref(), Some("@font_code"));
    assert_eq!(get_double(arg_tag_at(&f, 2, "pd_scale:1.5:"), "scale"), 1.5);
    assert!(arg_tag_at(&f, 3, "pd_scale").is_null());
    assert!(arg_tag_at(&f, 4, "pd_scale").is_null());
    assert!(!arg_tag_at(&f, 11, "pd_scale:0.21").is_null());
    assert!(!arg_tag_at(&f, 12, "pd_scale:9.99").is_null());
    // Navy made readable on the dark view: still blue, lighter
    // SAFETY: palette strings live for the program
    let bg_view = unsafe { borrowed(palette_color(pal("bg_view"))) }.unwrap();
    let color_name = format!("pd_color:#000080:{bg_view}");
    let color_tag = arg_tag_at(&f, 5, "pd_color:#000080:");
    // Named with the background it was made readable on
    assert_eq!(tag_name(color_tag).as_deref(), Some(color_name.as_str()));
    let rgba = get_rgba(color_tag, "foreground-rgba").expect("a colour");
    assert!(rgba.blue > rgba.red);
    assert!(rgba.blue as f64 > 128.0 / 255.0 + 0.01);
    assert!(arg_tag_at(&f, 6, "pd_color").is_null());
    // Yellow highlight: the dark background colour stands out on it
    let hl = arg_tag_at(&f, 7, "pd_highlight:#ffff00:");
    let back = get_rgba(hl, "background-rgba").unwrap();
    let fore = get_rgba(hl, "foreground-rgba").unwrap();
    assert_eq!(back.red, 1.0);
    assert_eq!(back.blue, 0.0);
    assert!(fore.red < 0.5);
    let p = arg_tag_at(&f, 8, "pd_para:");
    assert_eq!(get_int(p, "justification"), g::GTK_JUSTIFY_RIGHT);
    assert_eq!(get_int(p, "left-margin"), 10 + 10);
    assert_eq!(get_int(p, "right-margin"), 10 + 14);
    assert_eq!(get_int(p, "indent"), 7);
    assert_eq!(get_int(p, "pixels-above-lines"), 3);
    assert_eq!(get_int(p, "pixels-below-lines"), 0);
    assert!(arg_tag_at(&f, 9, "pd_para").is_null());
    assert!(arg_tag_at(&f, 10, "pd_").is_null());
    // Shown again: the same tags (looked up, not made twice)
    let before = table_size(&f);
    show(&f, doc, None, None, 0);
    assert_eq!(table_size(&f), before);
    free_doc(doc);
    teardown(f);
}

fn images() {
    if no_display() {
        return;
    }
    let f = setup(600);
    // 600 - 2 * 10 - 14 = 566 available
    let avail = width_of(f.view) - 2 * 10 - 14;
    assert!(avail >= 160);
    let doc = preview_doc_new();
    let big = png_bytes(2000, 10);
    let small = png_bytes(40, 10);
    append(doc, PREVIEW_STYLE_PLAIN, "a");
    image(doc, big, 0); // 1: the view's width
    image(doc, big, 100); // 2: its own limit
    image(doc, small, 0); // 3: as it is
    // SAFETY: static data
    let junk = unsafe { glib::g_bytes_new_static(c"junk".as_ptr().cast(), 4) };
    image(doc, junk, 0); // 4: left as its placeholder
    let (pw, ph) = (1000, 4);
    let stride = pw * 4;
    // SAFETY: a zeroed block handed over to the bytes
    let pixels = unsafe {
        let px = glib::g_malloc0((stride * ph) as usize);
        glib::g_bytes_new_take(px, (stride * ph) as usize)
    };
    // SAFETY: a live doc; the bytes referenced by it
    unsafe {
        preview_doc_add_pixels(doc, pixels.cast(), pw, ph, stride, 0); // 5: scaled to the view
        preview_doc_add_pixels(doc, pixels.cast(), 50, ph, stride, 0); // 6: narrower: as it is
    }
    image(doc, big, 1500); // 7: its own limit wider than the view's
    append(doc, PREVIEW_STYLE_PLAIN, "z");
    span(doc, 8, 9, PREVIEW_STYLE_BOLD);
    span(doc, 0, 1, PREVIEW_STYLE_ITALIC);
    // SAFETY: a live doc
    unsafe { (*doc).image_zoom = 0.5 };
    show(&f, doc, None, None, 0);
    let zoomed = (avail as f64 * 0.5) as c_int;
    assert_eq!(paintable_width(&f, 1), zoomed);
    assert_eq!(paintable_width(&f, 2), 100);
    assert_eq!(paintable_width(&f, 3), 40);
    assert_eq!(paintable_width(&f, 4), -1);
    assert_eq!(paintable_width(&f, 5), zoomed);
    assert_eq!(paintable_width(&f, 6), 50);
    assert_eq!(paintable_width(&f, 7), zoomed);
    // SAFETY: a live buffer
    assert_eq!(unsafe { g::gtk_text_buffer_get_char_count(f.buffer) }, 9);
    assert!(has_tag(&f, 8, "pd_bold"));
    // Inserted at the end of a buffer: no limit but their own
    // SAFETY: a live buffer and doc
    unsafe {
        g::gtk_text_buffer_set_text(f.buffer, c"xy".as_ptr(), -1);
        preview_doc_insert(f.buffer, doc);
    }
    assert_eq!(paintable_width(&f, 3), 2000);
    assert_eq!(paintable_width(&f, 4), 100);
    assert_eq!(paintable_width(&f, 7), 1000);
    assert_eq!(paintable_width(&f, 9), 1500);
    // Its spans moved with it
    assert!(has_tag(&f, 10, "pd_bold"));
    assert!(!has_tag(&f, 8, "pd_bold"));
    assert!(has_tag(&f, 2, "pd_italic"));
    assert!(!has_tag(&f, 1, "pd_italic"));
    assert!(!has_tag(&f, 3, "pd_italic"));
    free_doc(doc);
    unref_bytes(big);
    unref_bytes(small);
    unref_bytes(junk);
    unref_bytes(pixels);
    teardown(f);

    // 160 px available or more: scaled to the view
    let f = setup(300);
    let avail = width_of(f.view) - 2 * 10 - 14;
    assert!(avail >= 160);
    assert!(avail < 400);
    let doc = preview_doc_new();
    let big = png_bytes(1000, 10);
    image(doc, big, 0);
    show(&f, doc, None, None, 0);
    assert_eq!(paintable_width(&f, 0), avail);
    free_doc(doc);
    unref_bytes(big);
    teardown(f);

    // A narrow view: images at their own sizes
    let f = setup(150);
    let doc = preview_doc_new();
    let big = png_bytes(300, 10);
    image(doc, big, 0);
    show(&f, doc, None, None, 0);
    assert_eq!(paintable_width(&f, 0), 300);
    free_doc(doc);
    unref_bytes(big);
    teardown(f);
}

fn keep_top(f: &Fixture, path: &str) {
    let p = cstr(path);
    // SAFETY: a live view
    unsafe { preview_doc_keep_top(view(f), p.as_ptr()) };
}

fn kept_top() {
    if no_display() {
        return;
    }
    let f = setup(400);
    let doc = preview_doc_new();
    for i in 0..300 {
        append(doc, PREVIEW_STYLE_PLAIN, &format!("slide line {i}\n"));
    }
    // SAFETY: a live doc
    unsafe { (*doc).paged = 1 };
    show(&f, doc, Some("/s.pptx"), None, 0);
    assert!(!data(&f, "minimap_paged").is_null());
    // Scrolled down: the line at the top kept
    // SAFETY: a live scrolled window
    let v = unsafe { g::gtk_scrolled_window_get_vadjustment(f.sw.cast()) };
    let upper = || {
        // SAFETY: a live adjustment
        unsafe { g::gtk_adjustment_get_upper(v) }
    };
    let cap = now() + 5_000_000;
    while upper() < 2000.0 && now() < cap {
        iterate(false);
    }
    // SAFETY: a live adjustment
    unsafe { g::gtk_adjustment_set_value(v, upper() / 2.0) };
    spin_frames(f.view);
    let mut top = iter();
    // SAFETY: a live view
    let kept = unsafe {
        let mut rect: gdk::GdkRectangle = std::mem::zeroed();
        g::gtk_text_view_get_visible_rect(view(&f), &mut rect);
        g::gtk_text_view_get_iter_at_location(view(&f), &mut top, rect.x, rect.y);
        g::gtk_text_iter_get_offset(&top)
    };
    assert!(kept > 0);
    keep_top(&f, "/s.pptx");
    // SAFETY: the string data of the buffer
    assert_eq!(unsafe { borrowed(data(&f, "kept_top_path").cast()) }, Some("/s.pptx"));
    assert_eq!(data(&f, "kept_top") as isize as c_int, kept);
    // Another path: forgotten, the cursor at the top
    show(&f, doc, Some("/other.pptx"), None, 0);
    assert!(data(&f, "kept_top_path").is_null());
    assert_eq!(cursor(&f), 0);
    // The same path: the cursor at the kept line
    keep_top(&f, "/s.pptx");
    set_data(&f, "kept_top", kept as isize as *mut c_void);
    show(&f, doc, Some("/s.pptx"), None, 0);
    assert_eq!(cursor(&f), kept);
    assert!(data(&f, "kept_top_path").is_null());
    // Not paged: forgotten
    keep_top(&f, "/s.pptx");
    set_data(&f, "kept_top", kept as isize as *mut c_void);
    // SAFETY: a live doc
    unsafe { (*doc).paged = 0 };
    show(&f, doc, Some("/s.pptx"), None, 0);
    assert_eq!(cursor(&f), 0);
    assert!(data(&f, "minimap_paged").is_null());
    free_doc(doc);
    teardown(f);
}

fn source_doc(format: c_int, src: &str) -> *mut PreviewDoc {
    let c = cstr(src);
    // SAFETY: a g_strdup'd source handed over
    unsafe { preview_doc_new_source(format, glib::g_strdup(c.as_ptr())) }
}

fn sources() {
    if no_display() {
        return;
    }
    let f = setup(400);
    // SAFETY: a live view
    unsafe { g::gtk_text_view_set_monospace(view(&f), 1) };
    let doc = source_doc(PREVIEW_DOC_HTML, "<h1>Big</h1><p>text</p>");
    show(&f, doc, None, Some("x.html"), 10);
    let t = text(&f);
    assert!(t.contains("Big"));
    assert!(!t.contains("<h1>"));
    assert!(!monospace(&f));
    assert_eq!(wrap_mode(&f), g::GTK_WRAP_WORD_CHAR);
    assert!(!lookup(&f, "html_h1").is_null());
    free_doc(doc);
    let doc = source_doc(PREVIEW_DOC_MARKDOWN, "# Head\n\n*em*\n");
    show(&f, doc, None, Some("x.md"), 10);
    let t = text(&f);
    assert!(t.contains("Head"));
    assert!(!t.contains("# Head"));
    assert_eq!(wrap_mode(&f), g::GTK_WRAP_WORD_CHAR);
    free_doc(doc);
    teardown(f);
}
