//! Unit tests of summary_view (rust/lookin/src/preview/summary_view.rs): the
//! text of each kind of line, its tags, the blank line closing the header,
//! the icons, the tab stops measured from the widest entry of each column,
//! a second render replacing the first, NULL emptying the view. Needs a
//! display: skipped without one.

use crate::support::display::no_display;
use crate::support::gui::tags_at;
use crate::support::{cstr, setenv, Suite};
use gtk4::prelude::*;
use gtk4::{TextBuffer, TextTag, TextView};
use lookin::preview::preview_summary::*;
use lookin::preview::summary_view::summary_view_render;
use std::ffi::c_int;

pub const SUITE: Suite =
    Suite { name: "summary_view", display: true, cases: &[("render", render)], init: Some(init), ..Suite::BASE };

fn init() {
    setenv("LANGUAGE", "C");
}

fn add(
    lines: &mut Vec<PreviewSummaryLine>,
    kind: c_int,
    text: &str,
    detail: Option<&str>,
    glyph: Option<&str>,
    file_icon: Option<&str>,
) {
    lines.push(PreviewSummaryLine {
        kind,
        text: text.as_bytes().to_vec(),
        detail: detail.map(|d| d.as_bytes().to_vec()),
        glyph: glyph.map(cstr),
        file_icon: file_icon.map(cstr),
    });
}

/// The text of buffer, its pictures as U+FFFC
fn slice(buffer: &TextBuffer) -> String {
    buffer.slice(&buffer.start_iter(), &buffer.end_iter(), true).into()
}

#[track_caller]
fn tag(buffer: &TextBuffer, tag: &str) -> TextTag {
    buffer.tag_table().lookup(tag).expect("a tag")
}

/// The tags at the offset of the first occurrence of what, by name
fn has_tag_at(buffer: &TextBuffer, what: &str, name: &str) -> bool {
    tag(buffer, name);
    let text = slice(buffer);
    let at = text.find(what).expect("text found");
    tags_at(buffer, text[..at].chars().count() as i32).iter().any(|t| t == name)
}

fn tab_of(buffer: &TextBuffer, name: &str) -> i32 {
    let tabs: Option<gtk4::pango::TabArray> = tag(buffer, name).property("tabs");
    let tabs = tabs.expect("tabs");
    assert_eq!(tabs.size(), 1);
    assert!(tabs.is_positions_in_pixels());
    let (align, x) = tabs.tab(0);
    assert_eq!(align, gtk4::pango::TabAlign::Left);
    x
}

fn width_of(view: &TextView, text: &str) -> i32 {
    view.create_pango_layout(Some(text)).pixel_size().0
}

fn render() {
    if no_display() {
        return;
    }
    let view = &TextView::new();
    let buffer = &view.buffer();
    let mut lines = Vec::new();
    add(&mut lines, PREVIEW_SUMMARY_TITLE, "My Notes", None, Some("notebook"), None);
    add(&mut lines, PREVIEW_SUMMARY_FIELD, "Kind", Some("Notebook"), None, None);
    add(&mut lines, PREVIEW_SUMMARY_FIELD, "Longer field", None, None, None);
    add(&mut lines, PREVIEW_SUMMARY_HEADING, "Notes", None, None, None);
    add(&mut lines, PREVIEW_SUMMARY_ITEM, "first.md", Some("Markdown"), None, Some("first.md"));
    add(&mut lines, PREVIEW_SUMMARY_ITEM, "second", None, Some("folder"), None);
    add(&mut lines, PREVIEW_SUMMARY_HEADING, "Shortcuts", None, None, None);
    add(&mut lines, PREVIEW_SUMMARY_KEY, "Enter", Some("Open"), None, None);
    add(&mut lines, PREVIEW_SUMMARY_KEY, "Ctrl+Shift+F", None, None, None);
    add(&mut lines, PREVIEW_SUMMARY_NOTE, "(empty)", None, None, None);
    add(&mut lines, PREVIEW_SUMMARY_TEXT, "Kept *as is*", None, None, None);
    summary_view_render(view, Some(&lines));

    // Icons are one U+FFFC each: the title's, two items'
    assert_eq!(
        slice(buffer),
        concat!(
            "\u{fffc} My Notes\n",
            "Kind\tNotebook\n",
            "Longer field\t\n",
            "\n",
            "Notes\n",
            "  \u{fffc} first.md\tMarkdown\n",
            "  \u{fffc} second\n",
            "\n",
            "Shortcuts\n",
            "  Enter\tOpen\n",
            "  Ctrl+Shift+F\t\n",
            "  (empty)\n",
            "Kept *as is*"
        )
    );
    assert!(buffer.start_iter().paintable().is_some());

    assert!(has_tag_at(buffer, "My Notes", "sum_title"));
    assert!(has_tag_at(buffer, "Kind", "sum_dim"));
    assert!(has_tag_at(buffer, "Kind", "sum_tabs_fields"));
    assert!(!has_tag_at(buffer, "Notebook", "sum_dim"));
    assert!(has_tag_at(buffer, "Notebook", "sum_tabs_fields"));
    assert!(has_tag_at(buffer, "Shortcuts", "sum_section"));
    assert!(has_tag_at(buffer, "first.md", "sum_row"));
    assert!(has_tag_at(buffer, "first.md", "sum_tabs_items"));
    assert!(has_tag_at(buffer, "Markdown", "sum_dim"));
    assert!(has_tag_at(buffer, "Enter", "sum_key"));
    assert!(has_tag_at(buffer, "Enter", "sum_tabs_keys"));
    assert!(!has_tag_at(buffer, "Open", "sum_key"));
    assert!(has_tag_at(buffer, "(empty)", "sum_dim"));
    assert!(!has_tag_at(buffer, "Kept", "sum_dim"));

    // The tag looks
    let title = tag(buffer, "sum_title");
    assert_eq!(title.property::<i32>("weight"), 600);
    assert!((title.property::<f64>("scale") - 1.2).abs() <= 1e-9);
    let section = tag(buffer, "sum_section");
    assert_eq!(section.property::<i32>("pixels-above-lines"), 6);
    assert_eq!(section.property::<i32>("pixels-below-lines"), 6);
    assert_eq!(tag(buffer, "sum_row").property::<i32>("pixels-above-lines"), 2);

    // Tab stops past the widest entry of each column
    let fields = tab_of(buffer, "sum_tabs_fields");
    let items = tab_of(buffer, "sum_tabs_items");
    let keys = tab_of(buffer, "sum_tabs_keys");
    let gap = width_of(view, "    ");
    assert_eq!(fields, width_of(view, "Longer field") + gap);
    assert!(items > width_of(view, "  ") + width_of(view, "first.md") + gap); // and the icon
    assert!(keys > width_of(view, "  ") + width_of(view, "Ctrl+Shift+F") + gap); // bold

    // A second render replaces the text; NULL empties it
    lines.clear();
    add(&mut lines, PREVIEW_SUMMARY_FIELD, "Only", Some("field"), None, None);
    add(&mut lines, PREVIEW_SUMMARY_NOTE, "note", None, None, None);
    add(&mut lines, PREVIEW_SUMMARY_HEADING, "Head", None, None, None);
    add(
        &mut lines,
        PREVIEW_SUMMARY_ITEM,
        "a name longer than forty characters for the column, surely",
        None,
        None,
        None,
    );
    summary_view_render(view, Some(&lines));
    assert_eq!(
        slice(buffer),
        "Only\tfield\n\n  note\n\nHead\n  a name longer than forty characters for the column, surely\n"
    );
    // Long names: only their first 40 characters place the column
    let items = tab_of(buffer, "sum_tabs_items");
    let forty: String = "a name longer than forty characters for the column, surely".chars().take(40).collect();
    let gap_icon = width_of(view, "  ") + width_of(view, &forty) + gap;
    assert!(items > gap_icon);
    assert!(items < gap_icon + 64); // the icon, not the whole name

    // A heading right under the title: no blank line
    lines.clear();
    add(&mut lines, PREVIEW_SUMMARY_TITLE, "Trash", None, None, None);
    add(&mut lines, PREVIEW_SUMMARY_HEADING, "Items", None, None, None);
    summary_view_render(view, Some(&lines));
    assert_eq!(slice(buffer), "Trash\nItems\n");

    summary_view_render(view, None);
    assert_eq!(buffer.char_count(), 0);
}
