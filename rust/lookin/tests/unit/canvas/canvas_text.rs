//! canvas_text: the style tags in bit order and their properties, styles at
//! a place and over a selection, toggling a style (on the selection, or
//! pending at the cursor), presets, indent levels, checkboxes (toggled,
//! inserted, clicked), lists going on with Enter and the keys of a text
//! box.

use crate::support::display::{no_display, window};
use crate::support::text::{iter, iter_at, select_range, set_text};
use crate::support::widget_tree::{sink, unref};
use crate::support::{cstr, owned, setenv, Suite};
use glib::translate::{from_glib_borrow, from_glib_none, Borrowed};
use gtk4::prelude::ObjectType;
use gtk4::{TextBuffer, TextView};
use glib::gobject_ffi as go;
use gtk4::ffi as g;
use gtk4::ffi::GtkTextBuffer;
use gtk4::gdk::ffi as gdk;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_text::*;
use lookin::canvas::canvas_text::CANVAS_TEXT_STYLE_COUNT;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "canvas_text",
    display: true,
    cases: &[
        ("tags", tags),
        ("styles", styles),
        ("toggle", toggle),
        ("presets_indent", presets_indent),
        ("checkbox_lists", checkbox_lists),
        ("enter_keys", enter_keys),
        ("click", click),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

/// The text without hidden characters
fn text_of(b: *mut GtkTextBuffer) -> String {
    let (mut s, mut e) = (iter(), iter());
    // SAFETY: a live buffer; the text handed over
    unsafe {
        g::gtk_text_buffer_get_bounds(b, &mut s, &mut e);
        owned(g::gtk_text_buffer_get_text(b, &s, &e, 0)).unwrap_or_default()
    }
}

/// The buffer as a gtk4-rs object
fn tb(b: *mut GtkTextBuffer) -> Borrowed<TextBuffer> {
    // SAFETY: a live buffer of the case
    unsafe { from_glib_borrow(b) }
}

/// The view as a gtk4-rs object
fn tv_of(v: *mut g::GtkTextView) -> Borrowed<TextView> {
    // SAFETY: a live view of the case
    unsafe { from_glib_borrow(v) }
}

fn styles_at(b: *mut GtkTextBuffer, offset: i32) -> c_uint {
    let it = iter_at(b, offset);
    // SAFETY: an iterator of the buffer
    canvas_text_styles_at(&tb(b), &unsafe { from_glib_none(&it as *const g::GtkTextIter) })
}

fn cursor_at(b: *mut GtkTextBuffer, offset: i32) {
    select_range(b, offset, offset);
}

/// A property of an object read with g_object_get() into a T
fn prop<T: Default>(o: *mut c_void, name: &str) -> T {
    let n = cstr(name);
    let mut v = T::default();
    // SAFETY: a live object; the property is of the C type of T
    unsafe { go::g_object_get(o.cast(), n.as_ptr(), &mut v as *mut T, null::<c_char>()) };
    v
}

fn prop_str(o: *mut c_void, name: &str) -> Option<String> {
    let p: usize = prop(o, name);
    // SAFETY: a g_malloc'd string or NULL, handed over
    unsafe { owned(p as *mut c_char) }
}

fn margin_of_line(b: *mut GtkTextBuffer, line: i32) -> i32 {
    let mut it = iter();
    let mut best = 0;
    // SAFETY: a live buffer, its tags
    unsafe {
        g::gtk_text_buffer_get_iter_at_line(b, &mut it, line);
        let tags = g::gtk_text_iter_get_tags(&it);
        let mut l = tags;
        while !l.is_null() {
            let t = (*l).data;
            let name = prop_str(t, "name");
            let margin: c_int = prop(t, "left-margin");
            let set: c_int = prop(t, "left-margin-set");
            if name.is_some_and(|n| n.starts_with("indent_")) && set != 0 {
                best = best.max(margin);
            }
            l = (*l).next;
        }
        glib::ffi::g_slist_free(tags);
    }
    best
}

fn style_tag(b: *mut GtkTextBuffer, k: c_uint) -> *mut g::GtkTextTag {
    // The table keeps the tag
    canvas_text_style_tag(&tb(b), k).map_or(null_mut(), |t| t.as_ptr())
}

fn tag_name(k: usize) -> &'static str {
    CANVAS_TEXT_STYLE_TAGS[k].to_str().unwrap()
}

fn new_buffer() -> *mut GtkTextBuffer {
    // SAFETY: GTK started
    unsafe { g::gtk_text_buffer_new(null_mut()) }
}

fn tags() {
    if no_display() {
        return;
    }
    let b = new_buffer();
    assert!(style_tag(b, CANVAS_TEXT_STYLE_COUNT).is_null());
    for k in 0..CANVAS_TEXT_STYLE_COUNT {
        let tag = style_tag(b, k);
        assert!(!tag.is_null());
        assert_eq!(prop_str(tag.cast(), "name").as_deref(), Some(tag_name(k as usize)));
        assert_eq!(style_tag(b, k), tag); // made once
    }
    let weight: c_int = prop(style_tag(b, 5).cast(), "weight");
    let scale: f64 = prop(style_tag(b, 5).cast(), "scale");
    assert_eq!(weight, 700);
    assert!((scale - 2.0).abs() <= 1e-9);
    let scale: f64 = prop(style_tag(b, 6).cast(), "scale");
    assert!((scale - 1.5).abs() <= 1e-9);
    let strike: c_int = prop(style_tag(b, 3).cast(), "strikethrough");
    assert_ne!(strike, 0);
    canvas_text_ensure_tags(&tb(b));
    // SAFETY: a live buffer and its tag table
    unsafe {
        let table = g::gtk_text_buffer_get_tag_table(b);
        for level in 1..=6 {
            let name = cstr(&format!("indent_{level}"));
            let tag = g::gtk_text_tag_table_lookup(table, name.as_ptr());
            assert!(!tag.is_null());
            let margin: c_int = prop(tag.cast(), "left-margin");
            assert_eq!(margin, level * 24);
        }
        assert_eq!(g::gtk_text_tag_table_get_size(table), CANVAS_TEXT_STYLE_COUNT as c_int + 6);
    }
    unref(b);
}

fn apply_styles(b: *mut GtkTextBuffer, s: i32, e: i32, st: c_uint) {
    canvas_text_apply_styles(&tb(b), s, e, st);
}

fn active(b: *mut GtkTextBuffer, pending: c_uint) -> c_uint {
    canvas_text_active_styles(&tb(b), pending)
}

fn styles() {
    if no_display() {
        return;
    }
    let b = new_buffer();
    set_text(b, "hello world\nnext");
    apply_styles(b, 0, 5, (1 << 0) | (1 << 16));
    assert_eq!(styles_at(b, 0), (1 << 0) | (1 << 16));
    assert_eq!(styles_at(b, 4), (1 << 0) | (1 << 16));
    assert_eq!(styles_at(b, 5), 0);
    // Over a selection: the styles of all of it
    select_range(b, 0, 5);
    assert_eq!(active(b, 0), (1 << 0) | (1 << 16));
    select_range(b, 0, 6);
    assert_eq!(active(b, 0), 0);
    // At the cursor: the previous character's, pending toggling them
    cursor_at(b, 5);
    assert_eq!(active(b, 0), (1 << 0) | (1 << 16));
    assert_eq!(active(b, 1 << 0), 1 << 16);
    cursor_at(b, 0);
    assert_eq!(active(b, 1 << 2), 1 << 2);
    // Not across a line break
    apply_styles(b, 11, 12, 1 << 1);
    cursor_at(b, 12);
    assert_eq!(active(b, 0), 0);
    unref(b);
}

fn toggle_style(b: *mut GtkTextBuffer, pending: Option<&mut c_uint>, st: c_uint) {
    canvas_text_toggle_style(&tb(b), pending, st);
}

fn toggle() {
    if no_display() {
        return;
    }
    let b = new_buffer();
    set_text(b, "abcdef");
    let mut pending: c_uint = 0;
    cursor_at(b, 2);
    toggle_style(b, Some(&mut pending), 1 << 1);
    assert_eq!(pending, 1 << 1);
    toggle_style(b, Some(&mut pending), 1 << 1);
    assert_eq!(pending, 0);
    toggle_style(b, None, 1 << 1); // no pending: nothing
    select_range(b, 1, 4);
    toggle_style(b, Some(&mut pending), 1 << 2);
    assert_eq!(pending, 0);
    assert_ne!(styles_at(b, 1) & (1 << 2), 0);
    assert_ne!(styles_at(b, 3) & (1 << 2), 0);
    assert_eq!(styles_at(b, 4) & (1 << 2), 0);
    // All of it styled: the style goes
    toggle_style(b, Some(&mut pending), 1 << 2);
    assert_eq!(styles_at(b, 1) & (1 << 2), 0);
    // Partly styled: all of it gets the style
    apply_styles(b, 1, 2, 1 << 3);
    toggle_style(b, Some(&mut pending), 1 << 3);
    assert_ne!(styles_at(b, 3) & (1 << 3), 0);
    // Two bits: the lowest one
    select_range(b, 0, 1);
    toggle_style(b, Some(&mut pending), (1 << 0) | (1 << 4));
    assert_eq!(styles_at(b, 0), 1 << 0);
    unref(b);
}

fn indent(b: *mut GtkTextBuffer, step: i32) {
    canvas_text_indent(&tb(b), step);
}

fn preset(b: *mut GtkTextBuffer, p: CanvasPreset) {
    canvas_text_apply_preset(&tb(b), p);
}

fn presets_indent() {
    if no_display() {
        return;
    }
    let b = new_buffer();
    set_text(b, "title\nbody text\nlast");
    // Indents need their tags: none without them
    cursor_at(b, 8);
    indent(b, 1);
    assert_eq!(margin_of_line(b, 1), 0);
    canvas_text_ensure_tags(&tb(b));
    cursor_at(b, 2);
    preset(b, CANVAS_PRESET_H1);
    assert_eq!(styles_at(b, 0), 1 << 5);
    assert_eq!(styles_at(b, 4), 1 << 5);
    assert_eq!(styles_at(b, 6), 0);
    preset(b, CANVAS_PRESET_H2);
    assert_eq!(styles_at(b, 4), 1 << 6);
    preset(b, CANVAS_PRESET_BODY);
    assert_eq!(styles_at(b, 4), 0);
    cursor_at(b, 8);
    preset(b, CANVAS_PRESET_QUOTE);
    assert_eq!(styles_at(b, 7), (1 << 1) | (1 << 12));
    assert_eq!(margin_of_line(b, 1), 24);
    assert_eq!(margin_of_line(b, 0), 0);
    // Indent up to 6 levels and back to none
    for _ in 0..8 {
        indent(b, 1);
    }
    assert_eq!(margin_of_line(b, 1), 6 * 24);
    indent(b, -1);
    assert_eq!(margin_of_line(b, 1), 5 * 24);
    for _ in 0..8 {
        indent(b, -1);
    }
    assert_eq!(margin_of_line(b, 1), 0);
    // A selection over lines: each of them
    select_range(b, 2, 18);
    indent(b, 1);
    assert_eq!(margin_of_line(b, 0), 24);
    assert_eq!(margin_of_line(b, 1), 24);
    assert_eq!(margin_of_line(b, 2), 24);
    unref(b);
}

fn checkbox_lists() {
    if no_display() {
        return;
    }
    let b = new_buffer();
    set_text(b, "todo");
    cursor_at(b, 2);
    assert!(canvas_text_toggle_checkbox(&tb(b)));
    assert_eq!(text_of(b), "- [ ] todo");
    canvas_text_toggle_checkbox(&tb(b));
    assert_eq!(text_of(b), "- [X] todo");
    canvas_text_toggle_checkbox(&tb(b));
    assert_eq!(text_of(b), "- [ ] todo");
    set_text(b, "a\nb");
    cursor_at(b, 3);
    canvas_text_insert_list(&tb(b), "1. ");
    assert_eq!(text_of(b), "a\n1. b");
    unref(b);
}

fn enter_keys() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started; the view sunk and dropped at the end
    unsafe {
        let view = g::gtk_text_view_new();
        let tv: *mut g::GtkTextView = view.cast();
        let b = g::gtk_text_view_get_buffer(tv);
        let cases: [(&str, bool, &str); 10] = [
            ("- [ ] item", true, "- [ ] item\n- [ ] "),
            ("- [x] done", true, "- [x] done\n- [ ] "),
            ("- [ ] ", true, ""),
            ("* point", true, "* point\n* "),
            ("  - sub", true, "  - sub\n- "),
            ("- ", true, ""),
            ("9. nine", true, "9. nine\n10. "),
            ("12. ", true, ""),
            ("123456. far", false, "123456. far"),
            ("plain", false, "plain"),
        ];
        for (line, handled, after) in cases {
            set_text(b, line);
            let mut end = iter();
            g::gtk_text_buffer_get_end_iter(b, &mut end);
            g::gtk_text_buffer_place_cursor(b, &end);
            assert_eq!(canvas_text_handle_enter(&tv_of(tv)), handled);
            assert_eq!(text_of(b), after);
        }
        // The keys
        let mut pending: c_uint = 0;
        set_text(b, "x");
        let key = |p: &mut c_uint, k: c_uint, m: gdk::GdkModifierType| canvas_text_key(&tv_of(tv), Some(p), k, m);
        assert!(key(&mut pending, gdk::GDK_KEY_b as c_uint, gdk::GDK_CONTROL_MASK));
        assert_eq!(pending, 1 << 0);
        assert!(!key(&mut pending, gdk::GDK_KEY_b as c_uint, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK));
        assert!(!key(&mut pending, gdk::GDK_KEY_s as c_uint, gdk::GDK_CONTROL_MASK));
        assert!(key(&mut pending, gdk::GDK_KEY_S as c_uint, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK));
        assert_eq!(pending, (1 << 0) | (1 << 3));
        assert!(key(&mut pending, gdk::GDK_KEY_H as c_uint, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK));
        assert_eq!(pending, (1 << 0) | (1 << 3) | (1 << 7));
        assert!(!key(&mut pending, gdk::GDK_KEY_b as c_uint, 0));
        assert!(key(&mut pending, gdk::GDK_KEY_space as c_uint, gdk::GDK_CONTROL_MASK));
        assert_eq!(text_of(b), "- [ ] x");
        assert!(key(&mut pending, gdk::GDK_KEY_1 as c_uint, gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK));
        assert_ne!(styles_at(b, 0) & (1 << 5), 0);
        assert!(!key(&mut pending, gdk::GDK_KEY_Return as c_uint, gdk::GDK_CONTROL_MASK));
        unref(sink(view));
    }
}

fn click() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started; the window destroyed at the end
    unsafe {
        let view = g::gtk_text_view_new();
        let tv: *mut g::GtkTextView = view.cast();
        g::gtk_widget_set_size_request(view, 300, 100);
        let b = g::gtk_text_view_get_buffer(tv);
        set_text(b, "- [ ] a task with some words");
        let win = window(view);
        // Next to the box (the character after it): toggled; far right on the
        // line: not
        let at = |offset: i32| {
            let it = iter_at(b, offset);
            let mut r = gdk::GdkRectangle { x: 0, y: 0, width: 0, height: 0 };
            g::gtk_text_view_get_iter_location(tv, &it, &mut r);
            let (mut wx, mut wy) = (0, 0);
            g::gtk_text_view_buffer_to_window_coords(tv, g::GTK_TEXT_WINDOW_WIDGET, r.x, r.y, &mut wx, &mut wy);
            ((wx + 1) as f64, (wy + 1) as f64)
        };
        let (x, y) = at(5);
        assert!(canvas_text_click_checkbox(&tv_of(tv), x, y));
        assert_eq!(text_of(b), "- [X] a task with some words");
        let (x, y) = at(20);
        assert!(!canvas_text_click_checkbox(&tv_of(tv), x, y));
        g::gtk_window_destroy(win.cast());
    }
}
