//! Draws the summary of a row without file content (preview/summary_view.rs):
//! a preview_summary (notebook, bookmark folder, trash, remote machine or
//! folder) in a text view, in the style of the directory preview: title
//! with the row's icon, dimmed fields, section bands, items with their
//! icons, keys in bold. Columns are aligned with tab stops measured in the
//! view's font, so the view keeps its proportional font.

#![forbid(unsafe_code)]

use crate::markup::html_tags::{tag_make, TagVal};
use crate::preview::preview_summary::PREVIEW_SUMMARY_NAME_MAX;
use crate::preview::preview_summary::{
    PreviewSummaryLine, PREVIEW_SUMMARY_FIELD, PREVIEW_SUMMARY_HEADING, PREVIEW_SUMMARY_ITEM, PREVIEW_SUMMARY_KEY,
    PREVIEW_SUMMARY_NOTE, PREVIEW_SUMMARY_TEXT, PREVIEW_SUMMARY_TITLE,
};
use crate::theme::fonts::FONT_SCALE_TITLE;
use crate::theme::icons::{glyph_paintable_new, text_insert_file_icon_at, text_insert_glyph_at};
use gtk4::pango;
use gtk4::prelude::*;
use std::ffi::c_int;

/// Space between two aligned columns
const COLUMN_GAP: &str = "    ";
/// Items and keys under their heading
const INDENT: &str = "  ";

const TITLE: c_int = PREVIEW_SUMMARY_TITLE;
const FIELD: c_int = PREVIEW_SUMMARY_FIELD;
const HEADING: c_int = PREVIEW_SUMMARY_HEADING;
const ITEM: c_int = PREVIEW_SUMMARY_ITEM;
const KEY: c_int = PREVIEW_SUMMARY_KEY;
const NOTE: c_int = PREVIEW_SUMMARY_NOTE;
const TEXT: c_int = PREVIEW_SUMMARY_TEXT;

fn ensure_tags(buffer: &gtk4::TextBuffer) {
    use TagVal::{D, I, S};
    if buffer.tag_table().lookup("sum_title").is_some() {
        return;
    }
    // Same look as the directory preview header and sections
    tag_make(
        buffer,
        c"sum_title",
        false,
        &[
            (c"weight", I(600)),
            (c"scale", D(FONT_SCALE_TITLE)),
            (c"foreground", S(c"@fg_strong")),
            (c"pixels-below-lines", I(4)),
        ],
    );
    tag_make(buffer, c"sum_dim", false, &[(c"foreground", S(c"@fg_subtle"))]);
    tag_make(
        buffer,
        c"sum_section",
        false,
        &[
            (c"weight", I(600)),
            (c"foreground", S(c"@fg_strong")),
            (c"paragraph-background", S(c"@bg_block")),
            (c"pixels-above-lines", I(6)),
            (c"pixels-below-lines", I(6)),
        ],
    );
    tag_make(buffer, c"sum_key", false, &[(c"weight", I(600)), (c"foreground", S(c"@fg_strong"))]);
    tag_make(buffer, c"sum_row", false, &[(c"pixels-above-lines", I(2)), (c"pixels-below-lines", I(2))]);
    // Their tab stops are set for each summary
    for name in ["sum_tabs_fields", "sum_tabs_items", "sum_tabs_keys"] {
        buffer.create_tag(Some(name), &[]);
    }
}

/// Width in pixels of text in the view's font (bold if asked)
fn text_width(view: &gtk4::TextView, text: &str, bold: bool) -> c_int {
    let layout = view.create_pango_layout(Some(text));
    if bold {
        let attrs = pango::AttrList::new();
        attrs.insert(pango::AttrInt::new_weight(pango::Weight::Semibold));
        layout.set_attributes(Some(&attrs));
    }
    layout.pixel_size().0
}

/// Width of an icon inserted before a text (the icon and its space)
fn icon_width(view: &gtk4::TextView) -> c_int {
    glyph_paintable_new(Some(b"folder")).intrinsic_width() + text_width(view, " ", false)
}

/// One tab stop at x pixels on the paragraphs of tag
fn set_tab(buffer: &gtk4::TextBuffer, tag: &str, x: c_int) {
    let Some(t) = buffer.tag_table().lookup(tag) else { return };
    let mut tabs = pango::TabArray::new(1, true);
    tabs.set_tab(0, pango::TabAlign::Left, x);
    t.set_tabs(Some(&tabs));
}

fn text_of(s: &[u8]) -> String {
    String::from_utf8_lossy(crate::glib::until_nul(s)).into_owned()
}

/// Tab stops of the label / value, name / detail and key / action columns,
/// from the widest entry of each kind
fn set_columns(view: &gtk4::TextView, buffer: &gtk4::TextBuffer, lines: &[PreviewSummaryLine]) {
    let gap = text_width(view, COLUMN_GAP, false);
    let indent = text_width(view, INDENT, false);
    let icon = icon_width(view);
    let (mut fields, mut items, mut keys) = (0, 0, 0);
    for line in lines {
        match line.kind {
            FIELD => fields = fields.max(text_width(view, &text_of(&line.text), false)),
            ITEM => {
                // Very long names are not used to place the column
                let name: String = text_of(&line.text).chars().take(PREVIEW_SUMMARY_NAME_MAX as usize).collect();
                items = items.max(text_width(view, &name, false));
            }
            KEY => keys = keys.max(text_width(view, &text_of(&line.text), true)),
            _ => {}
        }
    }
    set_tab(buffer, "sum_tabs_fields", fields + gap);
    set_tab(buffer, "sum_tabs_items", indent + icon + items + gap);
    set_tab(buffer, "sum_tabs_keys", indent + keys + gap);
}

fn insert(buffer: &gtk4::TextBuffer, it: &mut gtk4::TextIter, text: &[u8], tags: &[&str]) {
    buffer.insert_with_tags_by_name(it, &text_of(text), tags);
}

fn insert_icon(buffer: &gtk4::TextBuffer, it: &mut gtk4::TextIter, line: &PreviewSummaryLine, tag: &str) {
    if let Some(glyph) = &line.glyph {
        text_insert_glyph_at(buffer, it, glyph.to_bytes(), Some(tag));
    } else if let Some(icon) = &line.file_icon {
        text_insert_file_icon_at(buffer, it, icon.to_bytes(), false, Some(tag));
    }
}

/// Replace the text of view with lines; empty for none
pub fn summary_view_render(view: &gtk4::TextView, lines: Option<&[PreviewSummaryLine]>) {
    let buffer = view.buffer();
    buffer.set_text("");
    let Some(lines) = lines else { return };
    ensure_tags(&buffer);
    set_columns(view, &buffer, lines);

    let mut it = buffer.start_iter();
    let it = &mut it;
    let b = &buffer;
    let (nl, tab, indent) = (&b"\n"[..], &b"\t"[..], INDENT.as_bytes());
    let mut previous = TITLE;
    for (i, line) in lines.iter().enumerate() {
        let detail = line.detail.as_deref();
        // A blank line closes the header (title and fields)
        if i > 0 && previous == FIELD && line.kind != FIELD {
            insert(b, it, nl, &[]);
        }
        match line.kind {
            TITLE => {
                insert_icon(b, it, line, "sum_title");
                insert(b, it, &line.text, &["sum_title"]);
                insert(b, it, nl, &["sum_title"]);
            }
            FIELD => {
                insert(b, it, &line.text, &["sum_dim", "sum_tabs_fields"]);
                insert(b, it, tab, &["sum_tabs_fields"]);
                insert(b, it, detail.unwrap_or_default(), &["sum_tabs_fields"]);
                insert(b, it, nl, &["sum_tabs_fields"]);
            }
            HEADING => {
                if previous != FIELD && previous != TITLE {
                    insert(b, it, nl, &[]);
                }
                insert(b, it, &line.text, &["sum_section"]);
                insert(b, it, nl, &["sum_section"]);
            }
            ITEM => {
                insert(b, it, indent, &["sum_tabs_items", "sum_row"]);
                insert_icon(b, it, line, "sum_tabs_items");
                insert(b, it, &line.text, &["sum_tabs_items", "sum_row"]);
                if let Some(detail) = detail {
                    insert(b, it, tab, &["sum_tabs_items", "sum_row"]);
                    insert(b, it, detail, &["sum_tabs_items", "sum_row", "sum_dim"]);
                }
                insert(b, it, nl, &["sum_tabs_items", "sum_row"]);
            }
            KEY => {
                insert(b, it, indent, &["sum_tabs_keys", "sum_row"]);
                insert(b, it, &line.text, &["sum_tabs_keys", "sum_row", "sum_key"]);
                insert(b, it, tab, &["sum_tabs_keys", "sum_row"]);
                insert(b, it, detail.unwrap_or_default(), &["sum_tabs_keys", "sum_row"]);
                insert(b, it, nl, &["sum_tabs_keys", "sum_row"]);
            }
            NOTE => {
                insert(b, it, indent, &["sum_dim"]);
                insert(b, it, &line.text, &["sum_dim"]);
                insert(b, it, nl, &["sum_dim"]);
            }
            TEXT => insert(b, it, &line.text, &[]),
            _ => {}
        }
        previous = line.kind;
    }
}
