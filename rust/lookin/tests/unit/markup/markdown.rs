//! Unit tests of markdown (rust/lookin/src/markup/markdown.rs): the
//! Markdown tags with their values (headings, code panel margins, list
//! markers, list tags of each depth with their tab stop, alerts), tags
//! already there kept, a role colour following the palette, and Markdown
//! rendered into a buffer (tables as grids with a view, as text without).
//! Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use lookin::markup::markdown::{ensure_markdown_tags, render_markdown_to_buffer};
use lookin::theme::palette::{palette_reset, palette_set, ROLES};
use lookin::theme::text_tags::text_tags_refresh_all;
use std::ffi::c_int;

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

fn new_buffer() -> gtk4::TextBuffer {
    gtk4::TextBuffer::new(None)
}

fn ensure(buf: &gtk4::TextBuffer) {
    ensure_markdown_tags(buf);
}

fn lookup(buf: &gtk4::TextBuffer, name: &str) -> Option<gtk4::TextTag> {
    buf.tag_table().lookup(name)
}

fn table_size(buf: &gtk4::TextBuffer) -> i32 {
    buf.tag_table().size()
}

fn tag(buf: &gtk4::TextBuffer, name: &str) -> gtk4::TextTag {
    lookup(&buf, name).expect("the tag")
}

/// gtk_text_buffer_create_tag(&buf, name, prop, value, NULL)
fn create_tag(buf: &gtk4::TextBuffer, name: &str, prop: &str, value: i32) -> gtk4::TextTag {
    let t = gtk4::TextTag::new(Some(name));
    t.set_property(prop, value);
    buf.tag_table().add(&t);
    t
}

fn tags() {
    if no_display() {
        return;
    }
    palette_reset();
    let buf = new_buffer();
    ensure(&buf);
    let h3 = tag(&buf, "md_h3");
    assert_eq!(h3.property::<f64>("scale"), 1.25);
    assert_eq!(h3.property::<i32>("weight"), 600);
    assert_eq!(h3.property::<i32>("pixels-above-lines"), 14);
    assert_eq!(h3.property::<i32>("pixels-below-lines"), 4);
    let code = tag(&buf, "md_code_block");
    assert_eq!(code.property::<i32>("left-margin"), 10);
    assert_eq!(code.property::<i32>("right-margin"), 30);
    assert_eq!(code.property::<i32>("indent"), 16);
    let disc = tag(&buf, "md_list_disc");
    assert_eq!(disc.property::<i32>("rise"), gtk4::pango::SCALE);
    assert_eq!(disc.property::<f64>("scale"), 0.62);
    assert_eq!(tag(&buf, "md_math_display").property::<gtk4::Justification>("justification"), gtk4::Justification::Center);
    assert_eq!(tag(&buf, "md_table_header").property::<i32>("weight"), gtk4::pango::ffi::PANGO_WEIGHT_BOLD);
    // List tags: marker at text_x - width, text at the tab stop
    let ol2 = tag(&buf, "md_li_ol_d2");
    assert_eq!(ol2.property::<i32>("left-margin"), 34 + 2 * 24 - 24);
    assert_eq!(ol2.property::<i32>("indent"), -24);
    let tabs: Option<gtk4::pango::TabArray> = ol2.property("tabs");
    let tabs = tabs.expect("tabs");
    let (_align, pos) = tabs.tab(0);
    assert_eq!(pos, 24);
    assert!(tabs.is_positions_in_pixels());
    let pul7 = tag(&buf, "md_li_p_ul_d7");
    assert_eq!(pul7.property::<i32>("left-margin"), 34 + 7 * 24);
    assert_eq!(pul7.property::<i32>("pixels-above-lines"), 6);
    assert_eq!(pul7.property::<i32>("pixels-below-lines"), 4);
    assert!(lookup(&buf, "md_li_ul_d8").is_none());
}

fn kept_and_roles() {
    if no_display() {
        return;
    }
    palette_reset();
    let buf = new_buffer();
    let mine = create_tag(&buf, "md_h1", "weight", 300);
    create_tag(&buf, "md_li_task_d1", "left-margin", 5);
    ensure(&buf);
    assert!(tag(&buf, "md_h1") == mine);
    assert_eq!(tag(&buf, "md_h1").property::<i32>("weight"), 300);
    assert_eq!(tag(&buf, "md_li_task_d1").property::<i32>("left-margin"), 5);
    let size = table_size(&buf);
    ensure(&buf);
    assert_eq!(table_size(&buf), size);

    // SAFETY: a valid role and colour string
    assert!(unsafe { palette_set(pal("success"), c"#123456".as_ptr()) } != 0);
    text_tags_refresh_all();
    let c: gtk4::gdk::RGBA = tag(&buf, "md_alert_tip").property("foreground-rgba");
    assert_eq!(c.to_str().as_str(), "rgb(18,52,86)");
    palette_reset();
    text_tags_refresh_all();
}

fn bounds_text(buf: &gtk4::TextBuffer) -> String {
    let (a, b) = buf.bounds();
    buf.text(&a, &b, false).to_string()
}

fn render() {
    if no_display() {
        return;
    }
    let view = gtk4::TextView::new();
    let buf = view.buffer();
    ensure(&buf);
    let md = b"# Head\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
    render_markdown_to_buffer(&buf, Some(&view), md, None, false, None, 0);
    let text = bounds_text(&buf);
    assert!(text.starts_with("Head\n"));
    assert!(!text.contains("│")); // a grid
    let mut anchored = false;
    let mut it = buf.start_iter();
    while !it.is_end() {
        anchored |= it.child_anchor().is_some();
        it.forward_char();
    }
    assert!(anchored);
    assert!(buf.start_iter().has_tag(&tag(&buf, "md_h1")));

    let plain = new_buffer();
    ensure(&plain);
    render_markdown_to_buffer(&plain, None, md, None, true, Some(b"x.md"), 12345);
    let text = bounds_text(&plain);
    assert!(text.contains("[ PREVIEW ] x.md (12345 bytes total)"));
    assert!(text.contains("│ a   │ b   │"));
}
