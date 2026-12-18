//! Unit tests of md_show (rust/lookin/src/markup/md_show.rs): an MdOut shown
//! in a text buffer: its text, its tags by name (unknown names skipped), its
//! links (the old ones forgotten), pictures, glyphs and formulas as
//! paintables in place of their characters (a formula lowered by a rise
//! tag), a table as a grid with a view and nothing without, code coloured
//! like the editor (md_hl_* tags). Needs a display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{setenv, Suite};
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use lookin::markup::markdown::ensure_markdown_tags;
use lookin::markup::markdown_link::{markdown_link_add, markdown_link_attach, markdown_link_count, markdown_link_get};
use lookin::markup::md_out::*;
use lookin::markup::md_show::md_out_show;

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

fn has_tag_at(buffer: &gtk4::TextBuffer, offset: i32, name: &str) -> bool {
    let it = buffer.iter_at_offset(offset);
    buffer.tag_table().lookup(name).is_some_and(|tag| it.has_tag(&tag))
}

fn paintable_at(buffer: &gtk4::TextBuffer, offset: i32) -> Option<gtk4::gdk::Paintable> {
    buffer.iter_at_offset(offset).paintable()
}

fn ensure(buffer: &gtk4::TextBuffer) {
    // SAFETY: a live buffer
    unsafe { ensure_markdown_tags(buffer.to_glib_none().0) };
}

fn append(md: &mut MdOut, text: &str) {
    md_out_append(md, text.as_bytes());
}

/// The names of the tags at offset with their object
fn tags_at(buffer: &gtk4::TextBuffer, offset: i32) -> Vec<(Option<String>, gtk4::TextTag)> {
    buffer.iter_at_offset(offset).tags().into_iter().map(|t| (t.name().map(|n| n.to_string()), t)).collect()
}

fn text_of(buffer: &gtk4::TextBuffer) -> String {
    let (a, b) = buffer.bounds();
    buffer.text(&a, &b, true).to_string()
}

fn text_tags_links() {
    if no_display() {
        return;
    }
    let view = gtk4::TextView::new();
    markdown_link_attach(&view, |_, _| {});
    let buffer = view.buffer();
    ensure(&buffer);
    buffer.set_text("old text");
    let (a, b) = buffer.bounds();
    markdown_link_add(&buffer, &a, &b, b"old.md");

    let mut md = md_out_new();
    md_out_append_tagged(&mut md, b"Bold", Some(b"md_bold"));
    append(&mut md, " and ");
    let start = md_out_offset(&md);
    append(&mut md, "link");
    md_out_link_from(&mut md, start, b"http://x.org");
    md_out_append_tagged(&mut md, b" odd", Some(b"no_such_tag"));
    md_out_show(&buffer, Some(&view), &md);

    assert_eq!(text_of(&buffer), "Bold and link odd");
    assert!(has_tag_at(&buffer, 0, "md_bold"));
    assert!(has_tag_at(&buffer, 3, "md_bold"));
    assert!(!has_tag_at(&buffer, 4, "md_bold"));
    assert!(!has_tag_at(&buffer, 14, "md_bold"));
    assert!(buffer.tag_table().lookup("no_such_tag").is_none());
    assert_eq!(markdown_link_count(&buffer), 1);
    let (url, a, b) = markdown_link_get(&buffer, 0).unwrap();
    assert_eq!(url, b"http://x.org");
    assert_eq!(a.offset(), 9);
    assert_eq!(b.offset(), 13);
}

/// A table of one row of one cell "x": (rows, aligns)
fn one_cell() -> (Vec<Vec<Vec<u8>>>, Vec<Vec<u8>>) {
    (vec![vec![b"x".to_vec()]], Vec::new())
}

fn objects() {
    if no_display() {
        return;
    }
    let buffer = gtk4::TextBuffer::new(None);
    ensure(&buffer);
    let mut md = md_out_new();
    append(&mut md, "a");
    let pix = gtk4::gdk_pixbuf::Pixbuf::new(gtk4::gdk_pixbuf::Colorspace::Rgb, false, 8, 30, 20).expect("a pixbuf");
    md_out_add_image(&mut md, pix.upcast_ref());
    md_out_add_glyph(&mut md, Some(b"note"), None);
    md_out_add_math(&mut md, Some(b"a_{i_j}"), false);
    let (rows, aligns) = one_cell();
    md_out_add_table(&mut md, rows, aligns, 1);
    append(&mut md, "z");
    md_out_show(&buffer, None, &md);

    let p = paintable_at(&buffer, 1).expect("the picture");
    assert_eq!(p.intrinsic_width(), 30);
    assert!(paintable_at(&buffer, 2).is_some()); // the glyph, then a space
    let math = paintable_at(&buffer, 4).expect("the formula");
    assert_eq!(math.type_().name(), "MathPaintable");
    // lowered: a rise tag of its descent
    let mut rise = 0;
    for (name, tag) in tags_at(&buffer, 4) {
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
    let (a, b) = buffer.bounds();
    let text = buffer.slice(&a, &b, false).to_string();
    assert!(text.ends_with("\nz"));
    assert_eq!(text.chars().count(), 7); // a, image, glyph, space, math, (table gone) \n z
}

fn table_view() {
    if no_display() {
        return;
    }
    let sw = gtk4::ScrolledWindow::new();
    let view = gtk4::TextView::new();
    sw.set_child(Some(&view));
    let sw_ptr: *mut gtk4::ffi::GtkWidget = sw.upcast_ref::<gtk4::Widget>().to_glib_none().0;
    // SAFETY: a new widget without a parent
    let win: gtk4::Window = unsafe { from_glib_none(window(sw_ptr).cast::<gtk4::ffi::GtkWindow>()) };
    let buffer = view.buffer();
    ensure(&buffer);
    let mut md = md_out_new();
    let (rows, aligns) = one_cell();
    md_out_add_table(&mut md, rows, aligns, 1);
    md_out_show(&buffer, Some(&view), &md);
    assert!(buffer.iter_at_offset(0).child_anchor().is_some());
    win.destroy();
}

#[cfg(have_gsv)]
fn code() {
    use lookin::theme::text_style::text_style_refresh_scheme;
    if no_display() {
        return;
    }
    text_style_refresh_scheme(1);
    let buffer = gtk4::TextBuffer::new(None);
    ensure(&buffer);
    let mut md = md_out_new();
    let code = b"int main(void) { return 0; }\n";
    append(&mut md, "> ");
    let start = md_out_offset(&md);
    md_out_append(&mut md, code);
    md_out_add_code(&mut md, start, Some(code), Some(b"C{.line-numbers}"));
    md_out_show(&buffer, None, &md);
    // "int": a keyword colour
    let coloured = tags_at(&buffer, 2).iter().any(|(n, _)| n.as_deref().is_some_and(|n| n.starts_with("md_hl_")));
    assert!(coloured);
    // "> " is not code
    assert!(tags_at(&buffer, 0).is_empty());
}

#[cfg(not(have_gsv))]
fn code() {}
