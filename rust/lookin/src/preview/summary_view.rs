//! Draws the summary of a row without file content (preview/summary_view.rs):
//! a preview_summary (notebook, bookmark folder, trash, remote machine or
//! folder) in a text view, in the style of the directory preview: title
//! with the row's icon, dimmed fields, section bands, items with their
//! icons, keys in bold. Columns are aligned with tab stops measured in the
//! view's font, so the view keeps its proportional font.
//!
//! Written on the C API of GTK, as the C was.

use crate::markup::html_tags::{tag_make, TagVal};
use gtk4::glib::translate::from_glib_none;
use crate::preview::preview_summary::PreviewSummaryLine;
use crate::theme::icons::{glyph_paintable, text_insert_file_icon, text_insert_glyph};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::ffi::{c_char, c_int, c_long, CStr};
use std::ptr::null;

type Widget = gtk::GtkWidget;

extern "C" {
    fn g_utf8_substring(s: *const c_char, start: c_long, end: c_long) -> *mut c_char;
}

/// Space between two aligned columns
const COLUMN_GAP: &CStr = c"    ";
/// Items and keys under their heading
const INDENT: &CStr = c"  ";
use crate::theme::fonts::FONT_SCALE_TITLE;
use crate::preview::preview_summary::PREVIEW_SUMMARY_NAME_MAX;

/// PreviewSummaryKind (preview_summary.rs)
const TITLE: c_int = 0;
const FIELD: c_int = 1;
const HEADING: c_int = 2;
const ITEM: c_int = 3;
const KEY: c_int = 4;
const NOTE: c_int = 5;
const TEXT: c_int = 6;

unsafe fn ensure_tags(buffer: *mut gtk::GtkTextBuffer) {
    use TagVal::{D, I, S};
    let tt = gtk::gtk_text_buffer_get_tag_table(buffer);
    if !gtk::gtk_text_tag_table_lookup(tt, c"sum_title".as_ptr()).is_null() {
        return;
    }
    // Same look as the directory preview header and sections
    tag_make(&from_glib_none(buffer), c"sum_title", false,
             &[(c"weight", I(600)), (c"scale", D(FONT_SCALE_TITLE)), (c"foreground", S(c"@fg_strong")),
               (c"pixels-below-lines", I(4))]);
    tag_make(&from_glib_none(buffer), c"sum_dim", false, &[(c"foreground", S(c"@fg_subtle"))]);
    tag_make(&from_glib_none(buffer), c"sum_section", false,
             &[(c"weight", I(600)), (c"foreground", S(c"@fg_strong")), (c"paragraph-background", S(c"@bg_block")),
               (c"pixels-above-lines", I(6)), (c"pixels-below-lines", I(6))]);
    tag_make(&from_glib_none(buffer), c"sum_key", false, &[(c"weight", I(600)), (c"foreground", S(c"@fg_strong"))]);
    tag_make(&from_glib_none(buffer), c"sum_row", false, &[(c"pixels-above-lines", I(2)), (c"pixels-below-lines", I(2))]);
    // Their tab stops are set for each summary
    gtk::gtk_text_buffer_create_tag(buffer, c"sum_tabs_fields".as_ptr(), null::<c_char>());
    gtk::gtk_text_buffer_create_tag(buffer, c"sum_tabs_items".as_ptr(), null::<c_char>());
    gtk::gtk_text_buffer_create_tag(buffer, c"sum_tabs_keys".as_ptr(), null::<c_char>());
}

/// Width in pixels of text in the view's font (bold if asked)
unsafe fn text_width(view: *mut Widget, text: *const c_char, bold: bool) -> c_int {
    let layout = gtk::gtk_widget_create_pango_layout(view, text);
    if bold {
        let attrs = pango::pango_attr_list_new();
        pango::pango_attr_list_insert(attrs, pango::pango_attr_weight_new(pango::PANGO_WEIGHT_SEMIBOLD));
        pango::pango_layout_set_attributes(layout, attrs);
        pango::pango_attr_list_unref(attrs);
    }
    let mut width: c_int = 0;
    pango::pango_layout_get_pixel_size(layout, &mut width, std::ptr::null_mut());
    gobject::g_object_unref(layout.cast());
    width
}

/// Width of an icon inserted before a text (the icon and its space)
unsafe fn icon_width(view: *mut Widget) -> c_int {
    let icon = glyph_paintable(c"folder".as_ptr());
    let width = gtk4::gdk::ffi::gdk_paintable_get_intrinsic_width(icon) + text_width(view, c" ".as_ptr(), false);
    gobject::g_object_unref(icon.cast());
    width
}

/// One tab stop at x pixels on the paragraphs of tag
unsafe fn set_tab(buffer: *mut gtk::GtkTextBuffer, tag: &CStr, x: c_int) {
    let t = gtk::gtk_text_tag_table_lookup(gtk::gtk_text_buffer_get_tag_table(buffer), tag.as_ptr());
    let tabs = pango::pango_tab_array_new_with_positions(1, 1, pango::PANGO_TAB_LEFT, x);
    gobject::g_object_set(t.cast(), c"tabs".as_ptr(), tabs, null::<c_char>());
    pango::pango_tab_array_free(tabs);
}

unsafe fn lines_of<'a>(lines: *mut glib::GPtrArray) -> &'a [*mut PreviewSummaryLine] {
    if (*lines).len == 0 {
        return &[];
    }
    std::slice::from_raw_parts((*lines).pdata as *const *mut PreviewSummaryLine, (*lines).len as usize)
}

/// Tab stops of the label / value, name / detail and key / action columns,
/// from the widest entry of each kind
unsafe fn set_columns(view: *mut Widget, buffer: *mut gtk::GtkTextBuffer, lines: *mut glib::GPtrArray) {
    let gap = text_width(view, COLUMN_GAP.as_ptr(), false);
    let indent = text_width(view, INDENT.as_ptr(), false);
    let icon = icon_width(view);
    let (mut fields, mut items, mut keys) = (0, 0, 0);
    for &line in lines_of(lines) {
        let line = &*line;
        match line.kind {
            FIELD => fields = fields.max(text_width(view, line.text, false)),
            ITEM => {
                // Very long names are not used to place the column (the end
                // of g_utf8_substring() must not pass the end of the text)
                let len = glib::g_utf8_strlen(line.text, -1).min(PREVIEW_SUMMARY_NAME_MAX);
                let name = g_utf8_substring(line.text, 0, len);
                items = items.max(text_width(view, name, false));
                glib::g_free(name.cast());
            }
            KEY => keys = keys.max(text_width(view, line.text, true)),
            _ => {}
        }
    }
    set_tab(buffer, c"sum_tabs_fields", fields + gap);
    set_tab(buffer, c"sum_tabs_items", indent + icon + items + gap);
    set_tab(buffer, c"sum_tabs_keys", indent + keys + gap);
}

unsafe fn insert(buffer: *mut gtk::GtkTextBuffer, it: *mut gtk::GtkTextIter, text: *const c_char, tags: &[&CStr]) {
    let tag = |i: usize| tags.get(i).map_or(null(), |t| t.as_ptr());
    gtk::gtk_text_buffer_insert_with_tags_by_name(buffer, it, text, -1, tag(0), tag(1), tag(2), null::<c_char>());
}

unsafe fn insert_icon(buffer: *mut gtk::GtkTextBuffer, it: *mut gtk::GtkTextIter, line: &PreviewSummaryLine, tag: &CStr) {
    if !line.glyph.is_null() {
        text_insert_glyph(buffer, it, line.glyph, tag.as_ptr());
    } else if !line.file_icon.is_null() {
        text_insert_file_icon(buffer, it, line.file_icon, 0, tag.as_ptr());
    }
}

/// Replace the text of view with lines (PreviewSummaryLine); empty for NULL
///
/// # Safety
/// `view` a GtkTextView; `lines` NULL or a GPtrArray of PreviewSummaryLine.
pub unsafe extern "C" fn summary_view_render(view: *mut Widget, lines: *mut glib::GPtrArray) {
    let buffer = gtk::gtk_text_view_get_buffer(view.cast());
    gtk::gtk_text_buffer_set_text(buffer, c"".as_ptr(), 0);
    if lines.is_null() {
        return;
    }
    ensure_tags(buffer);
    set_columns(view, buffer, lines);

    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_start_iter(buffer, &mut it);
    let it = &mut it as *mut gtk::GtkTextIter;
    let nl = c"\n".as_ptr();
    let tab = c"\t".as_ptr();
    let or_empty = |s: *mut c_char| if s.is_null() { c"".as_ptr() } else { s as *const c_char };
    let mut previous = TITLE;
    for (i, &line) in lines_of(lines).iter().enumerate() {
        let line = &*line;
        // A blank line closes the header (title and fields)
        if i > 0 && previous == FIELD && line.kind != FIELD {
            insert(buffer, it, nl, &[]);
        }
        match line.kind {
            TITLE => {
                insert_icon(buffer, it, line, c"sum_title");
                insert(buffer, it, line.text, &[c"sum_title"]);
                insert(buffer, it, nl, &[c"sum_title"]);
            }
            FIELD => {
                insert(buffer, it, line.text, &[c"sum_dim", c"sum_tabs_fields"]);
                insert(buffer, it, tab, &[c"sum_tabs_fields"]);
                insert(buffer, it, or_empty(line.detail), &[c"sum_tabs_fields"]);
                insert(buffer, it, nl, &[c"sum_tabs_fields"]);
            }
            HEADING => {
                if previous != FIELD && previous != TITLE {
                    insert(buffer, it, nl, &[]);
                }
                insert(buffer, it, line.text, &[c"sum_section"]);
                insert(buffer, it, nl, &[c"sum_section"]);
            }
            ITEM => {
                insert(buffer, it, INDENT.as_ptr(), &[c"sum_tabs_items", c"sum_row"]);
                insert_icon(buffer, it, line, c"sum_tabs_items");
                insert(buffer, it, line.text, &[c"sum_tabs_items", c"sum_row"]);
                if !line.detail.is_null() {
                    insert(buffer, it, tab, &[c"sum_tabs_items", c"sum_row"]);
                    insert(buffer, it, line.detail, &[c"sum_tabs_items", c"sum_row", c"sum_dim"]);
                }
                insert(buffer, it, nl, &[c"sum_tabs_items", c"sum_row"]);
            }
            KEY => {
                insert(buffer, it, INDENT.as_ptr(), &[c"sum_tabs_keys", c"sum_row"]);
                insert(buffer, it, line.text, &[c"sum_tabs_keys", c"sum_row", c"sum_key"]);
                insert(buffer, it, tab, &[c"sum_tabs_keys", c"sum_row"]);
                insert(buffer, it, or_empty(line.detail), &[c"sum_tabs_keys", c"sum_row"]);
                insert(buffer, it, nl, &[c"sum_tabs_keys", c"sum_row"]);
            }
            NOTE => {
                insert(buffer, it, INDENT.as_ptr(), &[c"sum_dim"]);
                insert(buffer, it, line.text, &[c"sum_dim"]);
                insert(buffer, it, nl, &[c"sum_dim"]);
            }
            TEXT => insert(buffer, it, line.text, &[]),
            _ => {}
        }
        previous = line.kind;
    }
}
