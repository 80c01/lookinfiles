//! Unit tests of markdown (rust/lookin/src/markup/markdown.rs): the
//! Markdown tags with their values (headings, code panel margins, list
//! markers, list tags of each depth with their tab stop, alerts), tags
//! already there kept, a role colour following the palette, and Markdown
//! rendered into a buffer (tables as grids with a view, as text without).
//! Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{cstr, owned, setenv, Suite};
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::translate::FromGlibPtrNone;
use gtk4::prelude::*;
use lookin::markup::markdown::{ensure_markdown_tags, render_markdown_to_buffer};
use lookin::theme::palette::{palette_reset, palette_set, ROLES};
use lookin::theme::text_tags::text_tags_refresh_all;
use std::ffi::c_int;
use std::mem::MaybeUninit;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "markdown",
    display: true,
    cases: &[("tags", tags), ("kept_and_roles", kept_and_roles), ("render", render)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

/// PAL_<NAME> (src/theme/palette.h): the index of the role in ROLES
fn pal(name: &str) -> c_int {
    ROLES.iter().position(|r| r.0.to_str() == Ok(name)).expect("a role") as c_int
}

fn new_buffer() -> *mut g::GtkTextBuffer {
    // SAFETY: GTK is started
    unsafe { g::gtk_text_buffer_new(null_mut()) }
}

fn unref<T>(p: *mut T) {
    // SAFETY: a reference the case holds
    unsafe { gobject::g_object_unref(p.cast()) };
}

fn ensure(buf: *mut g::GtkTextBuffer) {
    // SAFETY: a live buffer
    unsafe { ensure_markdown_tags(buf) };
}

fn lookup(buf: *mut g::GtkTextBuffer, name: &str) -> *mut g::GtkTextTag {
    let n = cstr(name);
    // SAFETY: a live buffer
    unsafe { g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(buf), n.as_ptr()) }
}

fn table_size(buf: *mut g::GtkTextBuffer) -> i32 {
    // SAFETY: a live buffer
    unsafe { g::gtk_text_tag_table_get_size(g::gtk_text_buffer_get_tag_table(buf)) }
}

fn tag_ptr(buf: *mut g::GtkTextBuffer, name: &str) -> *mut g::GtkTextTag {
    let t = lookup(buf, name);
    assert!(!t.is_null());
    t
}

fn tag(buf: *mut g::GtkTextBuffer, name: &str) -> gtk4::TextTag {
    // SAFETY: a tag of the table (a new reference taken)
    unsafe { gtk4::TextTag::from_glib_none(tag_ptr(buf, name)) }
}

/// gtk_text_buffer_create_tag(buf, name, prop, value, NULL)
fn create_tag(buf: *mut g::GtkTextBuffer, name: &str, prop: &str, value: i32) -> *mut g::GtkTextTag {
    let n = cstr(name);
    // SAFETY: a live buffer; the table keeps its reference
    unsafe {
        let t = g::gtk_text_tag_new(n.as_ptr());
        gtk4::TextTag::from_glib_none(t).set_property(prop, value);
        g::gtk_text_tag_table_add(g::gtk_text_buffer_get_tag_table(buf), t);
        gobject::g_object_unref(t.cast());
        t
    }
}

fn tags() {
    if no_display() {
        return;
    }
    palette_reset();
    let buf = new_buffer();
    ensure(buf);
    let h3 = tag(buf, "md_h3");
    assert_eq!(h3.property::<f64>("scale"), 1.25);
    assert_eq!(h3.property::<i32>("weight"), 600);
    assert_eq!(h3.property::<i32>("pixels-above-lines"), 14);
    assert_eq!(h3.property::<i32>("pixels-below-lines"), 4);
    let code = tag(buf, "md_code_block");
    assert_eq!(code.property::<i32>("left-margin"), 10);
    assert_eq!(code.property::<i32>("right-margin"), 30);
    assert_eq!(code.property::<i32>("indent"), 16);
    let disc = tag(buf, "md_list_disc");
    assert_eq!(disc.property::<i32>("rise"), gtk4::pango::SCALE);
    assert_eq!(disc.property::<f64>("scale"), 0.62);
    assert_eq!(tag(buf, "md_math_display").property::<gtk4::Justification>("justification"), gtk4::Justification::Center);
    assert_eq!(tag(buf, "md_table_header").property::<i32>("weight"), gtk4::pango::ffi::PANGO_WEIGHT_BOLD);
    // List tags: marker at text_x - width, text at the tab stop
    let ol2 = tag(buf, "md_li_ol_d2");
    assert_eq!(ol2.property::<i32>("left-margin"), 34 + 2 * 24 - 24);
    assert_eq!(ol2.property::<i32>("indent"), -24);
    let tabs: Option<gtk4::pango::TabArray> = ol2.property("tabs");
    let tabs = tabs.expect("tabs");
    let (_align, pos) = tabs.tab(0);
    assert_eq!(pos, 24);
    assert!(tabs.is_positions_in_pixels());
    let pul7 = tag(buf, "md_li_p_ul_d7");
    assert_eq!(pul7.property::<i32>("left-margin"), 34 + 7 * 24);
    assert_eq!(pul7.property::<i32>("pixels-above-lines"), 6);
    assert_eq!(pul7.property::<i32>("pixels-below-lines"), 4);
    assert!(lookup(buf, "md_li_ul_d8").is_null());
    unref(buf);
}

fn kept_and_roles() {
    if no_display() {
        return;
    }
    palette_reset();
    let buf = new_buffer();
    let mine = create_tag(buf, "md_h1", "weight", 300);
    create_tag(buf, "md_li_task_d1", "left-margin", 5);
    ensure(buf);
    assert!(tag_ptr(buf, "md_h1") == mine);
    assert_eq!(tag(buf, "md_h1").property::<i32>("weight"), 300);
    assert_eq!(tag(buf, "md_li_task_d1").property::<i32>("left-margin"), 5);
    let size = table_size(buf);
    ensure(buf);
    assert_eq!(table_size(buf), size);

    // SAFETY: a valid role and colour string
    assert!(unsafe { palette_set(pal("success"), c"#123456".as_ptr()) } != 0);
    text_tags_refresh_all();
    let c: gtk4::gdk::RGBA = tag(buf, "md_alert_tip").property("foreground-rgba");
    assert_eq!(c.to_str().as_str(), "rgb(18,52,86)");
    palette_reset();
    text_tags_refresh_all();
    unref(buf);
}

fn bounds_text(buf: *mut g::GtkTextBuffer) -> String {
    // SAFETY: a live buffer; the iterators are filled by GTK
    unsafe {
        let mut a = MaybeUninit::<g::GtkTextIter>::uninit();
        let mut b = MaybeUninit::<g::GtkTextIter>::uninit();
        g::gtk_text_buffer_get_bounds(buf, a.as_mut_ptr(), b.as_mut_ptr());
        owned(g::gtk_text_buffer_get_text(buf, a.as_ptr(), b.as_ptr(), 0)).unwrap()
    }
}

fn render() {
    if no_display() {
        return;
    }
    // SAFETY: GTK is started; the view's floating reference is sunk
    let view = unsafe {
        let v = g::gtk_text_view_new();
        gobject::g_object_ref_sink(v.cast());
        v.cast::<g::GtkTextView>()
    };
    // SAFETY: a live view
    let buf = unsafe { g::gtk_text_view_get_buffer(view) };
    ensure(buf);
    let md = cstr("# Head\n\n| a | b |\n|---|---|\n| 1 | 2 |\n");
    // SAFETY: a live buffer and view, C strings
    unsafe { render_markdown_to_buffer(buf, view, md.as_ptr(), null(), 0, null(), 0) };
    let text = bounds_text(buf);
    assert!(text.starts_with("Head\n"));
    assert!(!text.contains("│")); // a grid
    let mut anchored = false;
    // SAFETY: iterators of the live buffer
    unsafe {
        let mut it = MaybeUninit::<g::GtkTextIter>::uninit();
        g::gtk_text_buffer_get_start_iter(buf, it.as_mut_ptr());
        let mut it = it.assume_init();
        while g::gtk_text_iter_is_end(&it) == 0 {
            anchored |= !g::gtk_text_iter_get_child_anchor(&it).is_null();
            g::gtk_text_iter_forward_char(&mut it);
        }
        assert!(anchored);
        g::gtk_text_buffer_get_start_iter(buf, &mut it);
        assert!(g::gtk_text_iter_has_tag(&it, tag_ptr(buf, "md_h1")) != 0);
    }

    let plain = new_buffer();
    ensure(plain);
    // SAFETY: a live buffer, C strings
    unsafe { render_markdown_to_buffer(plain, null_mut(), md.as_ptr(), null(), 1, c"x.md".as_ptr(), 12345) };
    let text = bounds_text(plain);
    assert!(text.contains("[ PREVIEW ] x.md (12345 bytes total)"));
    assert!(text.contains("│ a   │ b   │"));
    unref(plain);
    unref(view);
}
