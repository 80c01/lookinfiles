//! Unit tests of preview_doc_view (rust/lookin/src/preview/preview_doc_view.rs):
//! a styled document shown in a text view (its tags, the view's wrapping and
//! font), argument spans (font, family, scale bounds, colours made readable,
//! highlights, paragraphs; malformed ones ignored), images (decoded and
//! scaled to the view, pixels, undecodable ones left as their placeholder),
//! the cursor at the top or the end, the top of slides kept across a new
//! drawing, insert at the end of a buffer, HTML and Markdown sources handed
//! to their renderers. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::gui::{buffer_text, pixbuf, prop};
use crate::support::{iterate, Suite};
use gtk4::gdk::RGBA;
use gtk4::glib::Bytes;
use gtk4::prelude::*;
use gtk4::{Justification, ScrolledWindow, TextBuffer, TextTag, TextView, Window, WrapMode};
use lookin::gtk_glue::get_data_ptr;
use lookin::preview::preview_doc::{PreviewDoc, PreviewParagraph};
use lookin::preview::preview_doc_view::*;
use lookin::theme::palette::{palette_color, ROLES};
use std::ffi::c_int;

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

// PreviewStyle, PreviewDocFormat, PreviewAlign (preview/preview_doc.rs)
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
    win: Window,
    sw: ScrolledWindow,
    view: TextView,
    buffer: TextBuffer,
}

fn now() -> i64 {
    gtk4::glib::monotonic_time()
}

fn usleep(us: u64) {
    gtk4::glib::usleep(us as _);
}

fn spin_frames(w: &TextView) {
    for _ in 0..20 {
        while iterate(false) {}
        if w.width() > 0 {
            break;
        }
        usleep(5000);
    }
}

fn setup(width: c_int) -> Fixture {
    let win = Window::new();
    win.set_default_size(width, 300);
    let view = TextView::new();
    let sw = ScrolledWindow::new();
    sw.set_child(Some(&view));
    win.set_child(Some(&sw));
    view.set_left_margin(0);
    view.set_right_margin(0);
    win.present();
    let f = Fixture { win, sw, buffer: view.buffer(), view };
    let cap = now() + 5_000_000;
    while f.view.width() < width - 50 && now() < cap {
        iterate(false);
        usleep(1000);
    }
    f
}

fn teardown(f: Fixture) {
    f.win.destroy();
}

fn lookup(f: &Fixture, name: &str) -> Option<TextTag> {
    f.buffer.tag_table().lookup(name)
}

#[track_caller]
fn tag(f: &Fixture, name: &str) -> TextTag {
    lookup(f, name).expect("a tag")
}

fn table_size(f: &Fixture) -> c_int {
    f.buffer.tag_table().size()
}

fn has_tag(f: &Fixture, offset: c_int, name: &str) -> bool {
    lookup(f, name).is_some_and(|t| f.buffer.iter_at_offset(offset).has_tag(&t))
}

/// The name of a tag
fn tag_name(t: &TextTag) -> String {
    t.name().map_or(String::new(), String::from)
}

/// The tag named prefix:arg:<background> on offset, or None
fn find_arg_tag(f: &Fixture, offset: c_int, prefix: &str) -> Option<TextTag> {
    f.buffer.iter_at_offset(offset).tags().into_iter().filter(|t| tag_name(t).starts_with(prefix)).last()
}

#[track_caller]
fn arg_tag_at(f: &Fixture, offset: c_int, prefix: &str) -> TextTag {
    find_arg_tag(f, offset, prefix).expect("a tag")
}

fn get_int(t: &TextTag, name: &str) -> c_int {
    prop(t, name)
}

fn get_double(t: &TextTag, name: &str) -> f64 {
    prop(t, name)
}

fn cursor(f: &Fixture) -> c_int {
    f.buffer.iter_at_mark(&f.buffer.get_insert()).offset()
}

fn text(f: &Fixture) -> String {
    buffer_text(&f.buffer, true)
}

fn png_bytes(w: c_int, h: c_int) -> Bytes {
    Bytes::from_owned(pixbuf(w, h, true, 0x336699ff).save_to_bufferv("png", &[]).expect("a PNG"))
}

/// Width of the paintable at offset, or -1
fn paintable_width(f: &Fixture, offset: c_int) -> c_int {
    f.buffer.iter_at_offset(offset).paintable().map_or(-1, |p| p.intrinsic_width())
}

fn append(doc: &mut PreviewDoc, style: c_int, t: &str) {
    doc.append_styled(style, t.as_bytes());
}

fn arg_span(doc: &mut PreviewDoc, start: c_int, end: c_int, style: c_int, arg: &str) {
    doc.add_arg_span(start, end, style, arg.as_bytes());
}

fn span(doc: &mut PreviewDoc, start: c_int, end: c_int, style: c_int) {
    doc.add_span(start, end, style);
}

fn image(doc: &mut PreviewDoc, bytes: &Bytes, max: c_int) {
    doc.add_image(bytes, max);
}

fn show(f: &Fixture, doc: &PreviewDoc, path: Option<&str>, name: Option<&str>, size: i64) {
    preview_doc_show(&f.view, doc, path.map(str::as_bytes), name.map(str::as_bytes), size);
}

/// The minimap draws the buffer as pages
fn paged(f: &Fixture) -> bool {
    !get_data_ptr(&f.buffer, c"minimap_paged").is_null()
}

fn styles() {
    if no_display() {
        return;
    }
    let f = setup(600);
    let mut doc = PreviewDoc::new();
    append(&mut doc, PREVIEW_STYLE_TITLE, "Title"); // 0..5
    append(&mut doc, PREVIEW_STYLE_PLAIN, " ");
    append(&mut doc, PREVIEW_STYLE_CODE, "code"); // 6..10
    append(&mut doc, PREVIEW_STYLE_OUTLINE6, "h6"); // 10..12
    append(&mut doc, PREVIEW_STYLE_TABLE, "grid"); // 12..16
    append(&mut doc, PREVIEW_STYLE_SUBSCRIPT, "2"); // 16
    append(&mut doc, PREVIEW_STYLE_PLAIN, " after");
    doc.monospace = false;
    doc.wrap = true;
    show(&f, &doc, Some("/a.doc"), Some("a.doc"), 10);
    assert_eq!(text(&f), "Title codeh6grid2 after");
    assert!(has_tag(&f, 0, "pd_title"));
    assert!(!has_tag(&f, 5, "pd_title"));
    assert!(has_tag(&f, 6, "pd_code"));
    assert!(has_tag(&f, 10, "pd_outline_h6"));
    assert!(has_tag(&f, 12, "pd_table"));
    assert!(has_tag(&f, 16, "pd_sub"));
    assert!(!has_tag(&f, 17, "pd_sub"));
    // Their looks
    let title = &tag(&f, "pd_title");
    assert_eq!(get_int(title, "weight"), 700);
    assert_eq!(get_double(title, "scale"), 1.2);
    assert_eq!(tag(&f, "pd_table").wrap_mode(), WrapMode::None);
    let sub = &tag(&f, "pd_sub");
    assert_eq!(get_int(sub, "rise"), -2 * PANGO_SCALE);
    assert_eq!(get_double(sub, "scale"), 0.75);
    assert_eq!(get_int(&tag(&f, "pd_indent2"), "left-margin"), 10 + 112);
    // (the C read both into one variable: the last one, weight-set, counts)
    let h6 = &tag(&f, "pd_outline_h6");
    assert!(!h6.is_weight_set());
    assert_eq!(f.view.wrap_mode(), WrapMode::WordChar);
    assert!(!f.view.is_monospace());
    // The preview's padding, the scroll bar cleared
    assert_eq!(f.view.left_margin(), 10);
    assert_eq!(f.view.right_margin(), 10 + 14);
    assert_eq!(cursor(&f), 0);
    assert_eq!(get_int(&tag(&f, "pd_h1"), "pixels-above-lines"), 8);
    drop(doc);

    // No wrapping, monospace; the end in view
    let mut doc = PreviewDoc::new();
    append(&mut doc, PREVIEW_STYLE_PLAIN, "one\ntwo\n");
    doc.wrap = false;
    doc.monospace = true;
    doc.scroll_to_end = true;
    show(&f, &doc, None, None, 0);
    assert_eq!(f.view.wrap_mode(), WrapMode::None);
    assert!(f.view.is_monospace());
    assert_eq!(cursor(&f), 8);
    assert!(!paged(&f));
    drop(doc);
    teardown(f);
}

fn args() {
    if no_display() {
        return;
    }
    let f = setup(600);
    let mut doc = PreviewDoc::new();
    append(&mut doc, PREVIEW_STYLE_PLAIN, "abcdefghijklmnop");
    arg_span(&mut doc, 0, 1, PREVIEW_STYLE_FONT, "Serif Bold 9");
    arg_span(&mut doc, 1, 2, PREVIEW_STYLE_FAMILY, "@font_code");
    arg_span(&mut doc, 2, 3, PREVIEW_STYLE_SCALE, "1.5");
    arg_span(&mut doc, 3, 4, PREVIEW_STYLE_SCALE, "0.2"); // out of range
    arg_span(&mut doc, 4, 5, PREVIEW_STYLE_SCALE, "10"); // out of range
    arg_span(&mut doc, 5, 6, PREVIEW_STYLE_COLOR, "#000080");
    arg_span(&mut doc, 6, 7, PREVIEW_STYLE_COLOR, "#zz"); // malformed
    arg_span(&mut doc, 7, 8, PREVIEW_STYLE_HIGHLIGHT, "#ffff00");
    let para = PreviewParagraph { align: PREVIEW_ALIGN_RIGHT, left: 10, right: -5, indent: 7, above: 3, below: -1 };
    doc.add_paragraph_span(8, 9, &para);
    arg_span(&mut doc, 9, 10, PREVIEW_STYLE_PARAGRAPH, "9 0 0 0 0 0"); // malformed
    arg_span(&mut doc, 10, 11, PREVIEW_STYLE_BOLD, "1 20 10 5 2 2"); // takes no argument
    arg_span(&mut doc, 11, 12, PREVIEW_STYLE_SCALE, "0.21");
    arg_span(&mut doc, 12, 13, PREVIEW_STYLE_SCALE, "9.99");
    show(&f, &doc, None, None, 0);
    assert_eq!(prop::<Option<String>>(&arg_tag_at(&f, 0, "pd_font:Serif Bold 9:"), "font").as_deref(), Some("Serif Bold 9"));
    // A document's family is its own (no palette role)
    assert_eq!(prop::<Option<String>>(&arg_tag_at(&f, 1, "pd_family:"), "family").as_deref(), Some("@font_code"));
    assert_eq!(get_double(&arg_tag_at(&f, 2, "pd_scale:1.5:"), "scale"), 1.5);
    assert!(find_arg_tag(&f, 3, "pd_scale").is_none());
    assert!(find_arg_tag(&f, 4, "pd_scale").is_none());
    assert!(find_arg_tag(&f, 11, "pd_scale:0.21").is_some());
    assert!(find_arg_tag(&f, 12, "pd_scale:9.99").is_some());
    // Navy made readable on the dark view: still blue, lighter
    let bg_view = palette_color(pal("bg_view"));
    let color_name = format!("pd_color:#000080:{bg_view}");
    let color_tag = &arg_tag_at(&f, 5, "pd_color:#000080:");
    // Named with the background it was made readable on
    assert_eq!(tag_name(color_tag), color_name);
    let rgba = prop::<Option<RGBA>>(color_tag, "foreground-rgba").expect("a colour");
    assert!(rgba.blue() > rgba.red());
    assert!(rgba.blue() as f64 > 128.0 / 255.0 + 0.01);
    assert!(find_arg_tag(&f, 6, "pd_color").is_none());
    // Yellow highlight: the dark background colour stands out on it
    let hl = &arg_tag_at(&f, 7, "pd_highlight:#ffff00:");
    let back = prop::<Option<RGBA>>(hl, "background-rgba").unwrap();
    let fore = prop::<Option<RGBA>>(hl, "foreground-rgba").unwrap();
    assert_eq!(back.red(), 1.0);
    assert_eq!(back.blue(), 0.0);
    assert!(fore.red() < 0.5);
    let p = &arg_tag_at(&f, 8, "pd_para:");
    assert_eq!(p.justification(), Justification::Right);
    assert_eq!(get_int(p, "left-margin"), 10 + 10);
    assert_eq!(get_int(p, "right-margin"), 10 + 14);
    assert_eq!(get_int(p, "indent"), 7);
    assert_eq!(get_int(p, "pixels-above-lines"), 3);
    assert_eq!(get_int(p, "pixels-below-lines"), 0);
    assert!(find_arg_tag(&f, 9, "pd_para").is_none());
    assert!(find_arg_tag(&f, 10, "pd_").is_none());
    // Shown again: the same tags (looked up, not made twice)
    let before = table_size(&f);
    show(&f, &doc, None, None, 0);
    assert_eq!(table_size(&f), before);
    drop(doc);
    teardown(f);
}

fn images() {
    if no_display() {
        return;
    }
    let f = setup(600);
    // 600 - 2 * 10 - 14 = 566 available
    let avail = f.view.width() - 2 * 10 - 14;
    assert!(avail >= 160);
    let mut doc = PreviewDoc::new();
    let big = png_bytes(2000, 10);
    let small = png_bytes(40, 10);
    append(&mut doc, PREVIEW_STYLE_PLAIN, "a");
    image(&mut doc, &big, 0); // 1: the view's width
    image(&mut doc, &big, 100); // 2: its own limit
    image(&mut doc, &small, 0); // 3: as it is
    let junk = Bytes::from_static(b"junk");
    image(&mut doc, &junk, 0); // 4: left as its placeholder
    let (pw, ph) = (1000, 4);
    let stride = pw * 4;
    let pixels = Bytes::from_owned(vec![0u8; (stride * ph) as usize]);
    doc.add_pixels(&pixels, pw, ph, stride, 0); // 5: scaled to the view
    doc.add_pixels(&pixels, 50, ph, stride, 0); // 6: narrower: as it is
    image(&mut doc, &big, 1500); // 7: its own limit wider than the view's
    append(&mut doc, PREVIEW_STYLE_PLAIN, "z");
    span(&mut doc, 8, 9, PREVIEW_STYLE_BOLD);
    span(&mut doc, 0, 1, PREVIEW_STYLE_ITALIC);
    doc.image_zoom = 0.5;
    show(&f, &doc, None, None, 0);
    let zoomed = (avail as f64 * 0.5) as c_int;
    assert_eq!(paintable_width(&f, 1), zoomed);
    assert_eq!(paintable_width(&f, 2), 100);
    assert_eq!(paintable_width(&f, 3), 40);
    assert_eq!(paintable_width(&f, 4), -1);
    assert_eq!(paintable_width(&f, 5), zoomed);
    assert_eq!(paintable_width(&f, 6), 50);
    assert_eq!(paintable_width(&f, 7), zoomed);
    assert_eq!(f.buffer.char_count(), 9);
    assert!(has_tag(&f, 8, "pd_bold"));
    // Inserted at the end of a buffer: no limit but their own
    f.buffer.set_text("xy");
    preview_doc_insert(&f.buffer, &doc);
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
    drop(doc);
    teardown(f);

    // 160 px available or more: scaled to the view
    let f = setup(300);
    let avail = f.view.width() - 2 * 10 - 14;
    assert!(avail >= 160);
    assert!(avail < 400);
    let mut doc = PreviewDoc::new();
    let big = png_bytes(1000, 10);
    image(&mut doc, &big, 0);
    show(&f, &doc, None, None, 0);
    assert_eq!(paintable_width(&f, 0), avail);
    drop(doc);
    teardown(f);

    // A narrow view: images at their own sizes
    let f = setup(150);
    let mut doc = PreviewDoc::new();
    let big = png_bytes(300, 10);
    image(&mut doc, &big, 0);
    show(&f, &doc, None, None, 0);
    assert_eq!(paintable_width(&f, 0), 300);
    drop(doc);
    teardown(f);
}

fn keep_top(f: &Fixture, path: &str) {
    preview_doc_keep_top(&f.view, Some(path.as_bytes()));
}

/// keep_top(), with the offset kept as after a scroll to it
fn keep_top_at(f: &Fixture, path: &str, offset: c_int) {
    keep_top(f, path);
    preview_doc_set_kept_top(&f.buffer, path.as_bytes(), offset);
}

fn kept_top() {
    if no_display() {
        return;
    }
    let f = setup(400);
    let mut doc = PreviewDoc::new();
    for i in 0..300 {
        append(&mut doc, PREVIEW_STYLE_PLAIN, &format!("slide line {i}\n"));
    }
    doc.paged = true;
    show(&f, &doc, Some("/s.pptx"), None, 0);
    assert!(paged(&f));
    // Scrolled down: the line at the top kept
    let v = f.sw.vadjustment();
    let cap = now() + 5_000_000;
    while v.upper() < 2000.0 && now() < cap {
        iterate(false);
    }
    v.set_value(v.upper() / 2.0);
    spin_frames(&f.view);
    let rect = f.view.visible_rect();
    let kept = f.view.line_at_y(rect.y()).0.offset();
    assert!(kept > 0);
    keep_top(&f, "/s.pptx");
    assert_eq!(preview_doc_kept_top(&f.buffer), Some((b"/s.pptx".to_vec(), kept)));
    // Another path: forgotten, the cursor at the top
    show(&f, &doc, Some("/other.pptx"), None, 0);
    assert_eq!(preview_doc_kept_top(&f.buffer), None);
    assert_eq!(cursor(&f), 0);
    // The same path: the cursor at the kept line
    keep_top_at(&f, "/s.pptx", kept);
    show(&f, &doc, Some("/s.pptx"), None, 0);
    assert_eq!(cursor(&f), kept);
    assert_eq!(preview_doc_kept_top(&f.buffer), None);
    // Not paged: forgotten
    keep_top_at(&f, "/s.pptx", kept);
    doc.paged = false;
    show(&f, &doc, Some("/s.pptx"), None, 0);
    assert_eq!(cursor(&f), 0);
    assert!(!paged(&f));
    drop(doc);
    teardown(f);
}

fn source_doc(format: c_int, src: &str) -> PreviewDoc {
    PreviewDoc::new_source(format, src.as_bytes())
}

fn sources() {
    if no_display() {
        return;
    }
    let f = setup(400);
    f.view.set_monospace(true);
    let doc = source_doc(PREVIEW_DOC_HTML, "<h1>Big</h1><p>text</p>");
    show(&f, &doc, None, Some("x.html"), 10);
    let t = text(&f);
    assert!(t.contains("Big"));
    assert!(!t.contains("<h1>"));
    assert!(!f.view.is_monospace());
    assert_eq!(f.view.wrap_mode(), WrapMode::WordChar);
    assert!(lookup(&f, "html_h1").is_some());
    drop(doc);
    let doc = source_doc(PREVIEW_DOC_MARKDOWN, "# Head\n\n*em*\n");
    show(&f, &doc, None, Some("x.md"), 10);
    let t = text(&f);
    assert!(t.contains("Head"));
    assert!(!t.contains("# Head"));
    assert_eq!(f.view.wrap_mode(), WrapMode::WordChar);
    drop(doc);
    teardown(f);
}
