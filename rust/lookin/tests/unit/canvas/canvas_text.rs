//! canvas_text: the style tags in bit order and their properties, styles at
//! a place and over a selection, toggling a style (on the selection, or
//! pending at the cursor), presets, indent levels, checkboxes (toggled,
//! inserted, clicked), lists going on with Enter and the keys of a text
//! box.

use crate::support::display::no_display;
use crate::support::gui::{buffer_text, window};
use crate::support::{gdk_key, gdk_mods};
use crate::support::{setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{TextBuffer, TextTag, TextView, TextWindowType};
use lookin::canvas::canvas_doc::CanvasStyles;
use lookin::canvas::canvas_text::TextPreset;
use lookin::canvas::canvas_text::*;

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
fn text_of(b: &TextBuffer) -> String {
    buffer_text(b, false)
}

fn styles_at(b: &TextBuffer, offset: i32) -> CanvasStyles {
    canvas_text_styles_at(b, &b.iter_at_offset(offset))
}

fn select_range(b: &TextBuffer, start: i32, end: i32) {
    b.select_range(&b.iter_at_offset(start), &b.iter_at_offset(end));
}

fn cursor_at(b: &TextBuffer, offset: i32) {
    select_range(b, offset, offset);
}

fn margin_of_line(b: &TextBuffer, line: i32) -> i32 {
    let tags = b.iter_at_line(line).unwrap().tags();
    let indents = tags.iter().filter(|t| t.name().is_some_and(|n| n.starts_with("indent_")) && t.is_left_margin_set());
    indents.map(TextTag::left_margin).max().unwrap_or(0)
}

fn style_tag(b: &TextBuffer, k: u32) -> TextTag {
    canvas_text_style_tag(b, CanvasStyles::from_bits_retain(1 << k)).expect("a tag")
}

fn tag_name(k: usize) -> &'static str {
    CANVAS_TEXT_STYLE_TAGS[k]
}

fn tags() {
    if no_display() {
        return;
    }
    let b = &TextBuffer::new(None);
    assert!(canvas_text_style_tag(b, CanvasStyles::empty()).is_none());
    for k in 0..CANVAS_TEXT_STYLE_TAGS.len() as u32 {
        let tag = style_tag(b, k);
        assert_eq!(tag.name().as_deref(), Some(tag_name(k as usize)));
        assert!(style_tag(b, k) == tag); // made once
    }
    assert_eq!(style_tag(b, 5).weight(), 700);
    assert!((style_tag(b, 5).scale() - 2.0).abs() <= 1e-9);
    assert!((style_tag(b, 6).scale() - 1.5).abs() <= 1e-9);
    assert!(style_tag(b, 3).is_strikethrough());
    canvas_text_ensure_tags(b);
    let table = b.tag_table();
    for level in 1..=6 {
        let tag = table.lookup(&format!("indent_{level}")).expect("a tag");
        assert_eq!(tag.left_margin(), level * 24);
    }
    assert_eq!(table.size(), CANVAS_TEXT_STYLE_TAGS.len() as i32 + 6);
}

fn styles() {
    if no_display() {
        return;
    }
    let b = &TextBuffer::new(None);
    b.set_text("hello world\nnext");
    canvas_text_apply_styles(b, 0, 5, CanvasStyles::BOLD | CanvasStyles::WARNING);
    assert_eq!(styles_at(b, 0), CanvasStyles::BOLD | CanvasStyles::WARNING);
    assert_eq!(styles_at(b, 4), CanvasStyles::BOLD | CanvasStyles::WARNING);
    assert_eq!(styles_at(b, 5), CanvasStyles::empty());
    // Over a selection: the styles of all of it
    select_range(b, 0, 5);
    assert_eq!(canvas_text_active_styles(b, CanvasStyles::empty()), CanvasStyles::BOLD | CanvasStyles::WARNING);
    select_range(b, 0, 6);
    assert_eq!(canvas_text_active_styles(b, CanvasStyles::empty()), CanvasStyles::empty());
    // At the cursor: the previous character's, pending toggling them
    cursor_at(b, 5);
    assert_eq!(canvas_text_active_styles(b, CanvasStyles::empty()), CanvasStyles::BOLD | CanvasStyles::WARNING);
    assert_eq!(canvas_text_active_styles(b, CanvasStyles::BOLD), CanvasStyles::WARNING);
    cursor_at(b, 0);
    assert_eq!(canvas_text_active_styles(b, CanvasStyles::UNDERLINE), CanvasStyles::UNDERLINE);
    // Not across a line break
    canvas_text_apply_styles(b, 11, 12, CanvasStyles::ITALIC);
    cursor_at(b, 12);
    assert_eq!(canvas_text_active_styles(b, CanvasStyles::empty()), CanvasStyles::empty());
}

fn toggle() {
    if no_display() {
        return;
    }
    let b = &TextBuffer::new(None);
    b.set_text("abcdef");
    let mut pending = CanvasStyles::empty();
    cursor_at(b, 2);
    canvas_text_toggle_style(b, Some(&mut pending), CanvasStyles::ITALIC);
    assert_eq!(pending, CanvasStyles::ITALIC);
    canvas_text_toggle_style(b, Some(&mut pending), CanvasStyles::ITALIC);
    assert_eq!(pending, CanvasStyles::empty());
    canvas_text_toggle_style(b, None, CanvasStyles::ITALIC); // no pending: nothing
    select_range(b, 1, 4);
    canvas_text_toggle_style(b, Some(&mut pending), CanvasStyles::UNDERLINE);
    assert_eq!(pending, CanvasStyles::empty());
    assert!(styles_at(b, 1).contains(CanvasStyles::UNDERLINE));
    assert!(styles_at(b, 3).contains(CanvasStyles::UNDERLINE));
    assert!(!styles_at(b, 4).contains(CanvasStyles::UNDERLINE));
    // All of it styled: the style goes
    canvas_text_toggle_style(b, Some(&mut pending), CanvasStyles::UNDERLINE);
    assert!(!styles_at(b, 1).contains(CanvasStyles::UNDERLINE));
    // Partly styled: all of it gets the style
    canvas_text_apply_styles(b, 1, 2, CanvasStyles::STRIKE);
    canvas_text_toggle_style(b, Some(&mut pending), CanvasStyles::STRIKE);
    assert!(styles_at(b, 3).contains(CanvasStyles::STRIKE));
    // Two bits: the lowest one
    select_range(b, 0, 1);
    canvas_text_toggle_style(b, Some(&mut pending), CanvasStyles::BOLD | CanvasStyles::CODE);
    assert_eq!(styles_at(b, 0), CanvasStyles::BOLD);
}

fn presets_indent() {
    if no_display() {
        return;
    }
    let b = &TextBuffer::new(None);
    b.set_text("title\nbody text\nlast");
    // Indents need their tags: none without them
    cursor_at(b, 8);
    canvas_text_indent(b, 1);
    assert_eq!(margin_of_line(b, 1), 0);
    canvas_text_ensure_tags(b);
    cursor_at(b, 2);
    canvas_text_apply_preset(b, TextPreset::H1);
    assert_eq!(styles_at(b, 0), CanvasStyles::HEADING);
    assert_eq!(styles_at(b, 4), CanvasStyles::HEADING);
    assert_eq!(styles_at(b, 6), CanvasStyles::empty());
    canvas_text_apply_preset(b, TextPreset::H2);
    assert_eq!(styles_at(b, 4), CanvasStyles::SUBHEADING);
    canvas_text_apply_preset(b, TextPreset::Body);
    assert_eq!(styles_at(b, 4), CanvasStyles::empty());
    cursor_at(b, 8);
    canvas_text_apply_preset(b, TextPreset::Quote);
    assert_eq!(styles_at(b, 7), CanvasStyles::ITALIC | CanvasStyles::MUTED);
    assert_eq!(margin_of_line(b, 1), 24);
    assert_eq!(margin_of_line(b, 0), 0);
    // Indent up to 6 levels and back to none
    for _ in 0..8 {
        canvas_text_indent(b, 1);
    }
    assert_eq!(margin_of_line(b, 1), 6 * 24);
    canvas_text_indent(b, -1);
    assert_eq!(margin_of_line(b, 1), 5 * 24);
    for _ in 0..8 {
        canvas_text_indent(b, -1);
    }
    assert_eq!(margin_of_line(b, 1), 0);
    // A selection over lines: each of them
    select_range(b, 2, 18);
    canvas_text_indent(b, 1);
    assert_eq!(margin_of_line(b, 0), 24);
    assert_eq!(margin_of_line(b, 1), 24);
    assert_eq!(margin_of_line(b, 2), 24);
}

fn checkbox_lists() {
    if no_display() {
        return;
    }
    let b = &TextBuffer::new(None);
    b.set_text("todo");
    cursor_at(b, 2);
    assert!(canvas_text_toggle_checkbox(b));
    assert_eq!(text_of(b), "- [ ] todo");
    canvas_text_toggle_checkbox(b);
    assert_eq!(text_of(b), "- [X] todo");
    canvas_text_toggle_checkbox(b);
    assert_eq!(text_of(b), "- [ ] todo");
    b.set_text("a\nb");
    cursor_at(b, 3);
    canvas_text_insert_list(b, "1. ");
    assert_eq!(text_of(b), "a\n1. b");
}

fn enter_keys() {
    if no_display() {
        return;
    }
    let view = &TextView::new();
    let b = &view.buffer();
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
        b.set_text(line);
        b.place_cursor(&b.end_iter());
        assert_eq!(canvas_text_handle_enter(view), handled);
        assert_eq!(text_of(b), after);
    }
    // The keys
    let mut pending = CanvasStyles::empty();
    b.set_text("x");
    let key = |p: &mut CanvasStyles, k: i32, m: gdk::GdkModifierType| {
        canvas_text_key(view, Some(p), gdk_key(k as u32), gdk_mods(m))
    };
    assert!(key(&mut pending, gdk::GDK_KEY_b, gdk::GDK_CONTROL_MASK));
    assert_eq!(pending, CanvasStyles::BOLD);
    assert!(!key(&mut pending, gdk::GDK_KEY_b, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK));
    assert!(!key(&mut pending, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK));
    assert!(key(&mut pending, gdk::GDK_KEY_S, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK));
    assert_eq!(pending, CanvasStyles::BOLD | CanvasStyles::STRIKE);
    assert!(key(&mut pending, gdk::GDK_KEY_H, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK));
    assert_eq!(pending, CanvasStyles::BOLD | CanvasStyles::STRIKE | CanvasStyles::HIGHLIGHT);
    assert!(!key(&mut pending, gdk::GDK_KEY_b, 0));
    assert!(key(&mut pending, gdk::GDK_KEY_space, gdk::GDK_CONTROL_MASK));
    assert_eq!(text_of(b), "- [ ] x");
    assert!(key(&mut pending, gdk::GDK_KEY_1, gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK));
    assert!(styles_at(b, 0).contains(CanvasStyles::HEADING));
    assert!(!key(&mut pending, gdk::GDK_KEY_Return, gdk::GDK_CONTROL_MASK));
}

fn click() {
    if no_display() {
        return;
    }
    let view = &TextView::new();
    view.set_size_request(300, 100);
    let b = &view.buffer();
    b.set_text("- [ ] a task with some words");
    let win = window(view);
    // Next to the box (the character after it): toggled; far right on the
    // line: not
    let at = |offset: i32| {
        let r = view.iter_location(&b.iter_at_offset(offset));
        let (x, y) = view.buffer_to_window_coords(TextWindowType::Widget, r.x(), r.y());
        ((x + 1) as f64, (y + 1) as f64)
    };
    let (x, y) = at(5);
    assert!(canvas_text_click_checkbox(view, x, y));
    assert_eq!(text_of(b), "- [X] a task with some words");
    let (x, y) = at(20);
    assert!(!canvas_text_click_checkbox(view, x, y));
    win.destroy();
}
