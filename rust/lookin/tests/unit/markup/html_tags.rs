//! Unit tests of html_tags (rust/lookin/src/markup/html_tags.rs): the tags
//! of the HTML preview made with their properties (scale, weight, roles,
//! margins, wrap), the list tags of each depth, a second call and a tag
//! already there kept as they are, a role colour following a palette
//! change. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, setenv, Suite};
use gtk4::ffi as g;
use gtk4::glib::translate::FromGlibPtrNone;
use gtk4::prelude::*;
use lookin::markup::html_tags::ensure_html_tags;
use lookin::theme::fonts::fonts_family;
use lookin::theme::palette::{palette_reset, palette_set, ROLES};
use lookin::theme::text_tags::text_tags_refresh_all;
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "html_tags",
    display: true,
    cases: &[("tags", tags), ("kept", kept), ("roles", roles)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

// FONT_SCALE_H1, FONT_SCALE_H5 and FontRole FONT_CODE (src/theme/fonts.h)
use lookin::theme::fonts::FONT_SCALE_H1;
use lookin::markup::html_tags::FONT_SCALE_H5;
use lookin::theme::fonts::FONT_CODE;

/// PAL_<NAME> (src/theme/palette.h): the index of the role in ROLES
fn pal(name: &str) -> c_int {
    ROLES.iter().position(|r| r.0.to_str() == Ok(name)).expect("a role") as c_int
}

fn new_buffer() -> *mut g::GtkTextBuffer {
    // SAFETY: GTK is started
    unsafe { g::gtk_text_buffer_new(std::ptr::null_mut()) }
}

fn unref(buf: *mut g::GtkTextBuffer) {
    // SAFETY: the reference of new_buffer()
    unsafe { glib::gobject_ffi::g_object_unref(buf.cast()) };
}

fn ensure(buf: *mut g::GtkTextBuffer) {
    // SAFETY: a live buffer
    unsafe { ensure_html_tags(buf) };
}

fn table(buf: *mut g::GtkTextBuffer) -> *mut g::GtkTextTagTable {
    // SAFETY: a live buffer
    unsafe { g::gtk_text_buffer_get_tag_table(buf) }
}

fn lookup(buf: *mut g::GtkTextBuffer, name: &str) -> *mut g::GtkTextTag {
    let n = cstr(name);
    // SAFETY: a live table
    unsafe { g::gtk_text_tag_table_lookup(table(buf), n.as_ptr()) }
}

fn table_size(buf: *mut g::GtkTextBuffer) -> i32 {
    // SAFETY: a live table
    unsafe { g::gtk_text_tag_table_get_size(table(buf)) }
}

fn tag(buf: *mut g::GtkTextBuffer, name: &str) -> gtk4::TextTag {
    let t = lookup(buf, name);
    assert!(!t.is_null());
    // SAFETY: a tag of the table (a new reference taken)
    unsafe { gtk4::TextTag::from_glib_none(t) }
}

fn fg(t: &gtk4::TextTag) -> String {
    let c: gtk4::gdk::RGBA = t.property("foreground-rgba");
    c.to_str().to_string()
}

fn tags() {
    if no_display() {
        return;
    }
    palette_reset();
    let buf = new_buffer();
    ensure(buf);
    let h1 = tag(buf, "html_h1");
    assert_eq!(h1.property::<f64>("scale"), FONT_SCALE_H1);
    assert_eq!(h1.property::<i32>("weight"), gtk4::pango::ffi::PANGO_WEIGHT_BOLD);
    assert_eq!(h1.property::<i32>("pixels-above-lines"), 14);
    assert_eq!(h1.property::<i32>("pixels-below-lines"), 6);
    assert_eq!(tag(buf, "html_h5").property::<f64>("scale"), FONT_SCALE_H5);
    let pre = tag(buf, "html_pre");
    assert_eq!(pre.property::<i32>("left-margin"), 24);
    assert_eq!(pre.property::<gtk4::WrapMode>("wrap-mode"), gtk4::WrapMode::None);
    assert_eq!(tag(buf, "html_quote").property::<gtk4::pango::Style>("style"), gtk4::pango::Style::Italic);
    assert!(tag(buf, "html_strike").property::<bool>("strikethrough"));
    let family: Option<String> = tag(buf, "html_code").property("family");
    // SAFETY: the font role's family, kept by fonts
    assert_eq!(family.as_deref(), unsafe { borrowed(fonts_family(FONT_CODE)) });
    assert_eq!(tag(buf, "html_sub").property::<f64>("scale"), 0.8);
    // Lists: depth 3
    let ul3 = tag(buf, "html_li_ul_d3");
    assert_eq!(ul3.property::<i32>("left-margin"), 78);
    assert_eq!(ul3.property::<i32>("indent"), -14);
    let task0 = tag(buf, "html_li_task_d0");
    assert_eq!(task0.property::<i32>("left-margin"), 18);
    assert_eq!(task0.property::<i32>("indent"), -17);
    let pol7 = tag(buf, "html_li_p_ol_d7");
    assert_eq!(pol7.property::<i32>("left-margin"), 18 + 7 * 20 + 19);
    assert_eq!(pol7.property::<i32>("indent"), 0);
    assert_eq!(pol7.property::<i32>("pixels-above-lines"), 6);
    assert!(lookup(buf, "html_li_ul_d8").is_null());
    assert_eq!(table_size(buf), 38 + 40);
    unref(buf);
}

fn kept() {
    if no_display() {
        return;
    }
    let buf = new_buffer();
    // SAFETY: a live buffer; GTK copies the name
    let mine = unsafe {
        let t = g::gtk_text_tag_new(c"html_h2".as_ptr());
        let tt = gtk4::TextTag::from_glib_none(t);
        tt.set_property("weight", 300i32);
        g::gtk_text_tag_table_add(table(buf), t);
        glib::gobject_ffi::g_object_unref(t.cast());
        let t2 = g::gtk_text_tag_new(c"html_li_ol_d2".as_ptr());
        gtk4::TextTag::from_glib_none(t2).set_property("left-margin", 5i32);
        g::gtk_text_tag_table_add(table(buf), t2);
        glib::gobject_ffi::g_object_unref(t2.cast());
        t
    };
    ensure(buf);
    assert!(lookup(buf, "html_h2") == mine);
    assert_eq!(tag(buf, "html_h2").property::<i32>("weight"), 300);
    assert_eq!(tag(buf, "html_li_ol_d2").property::<i32>("left-margin"), 5);
    let code = lookup(buf, "html_code");
    assert!(!code.is_null());
    let size = table_size(buf);
    ensure(buf);
    assert!(lookup(buf, "html_code") == code);
    assert_eq!(table_size(buf), size);
    unref(buf);
}

fn roles() {
    if no_display() {
        return;
    }
    palette_reset();
    let buf = new_buffer();
    ensure(buf);
    // SAFETY: a valid role and colour string
    assert!(unsafe { palette_set(pal("link"), c"#123456".as_ptr()) } != 0);
    text_tags_refresh_all();
    assert_eq!(fg(&tag(buf, "html_link")), "rgb(18,52,86)");
    palette_reset();
    text_tags_refresh_all();
    assert_ne!(fg(&tag(buf, "html_link")), "rgb(18,52,86)");
    unref(buf);
}
