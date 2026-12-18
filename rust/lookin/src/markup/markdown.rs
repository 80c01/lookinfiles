//! The Markdown renderer (markup/markdown.rs): its text tags, and
//! Markdown parsed (markdown_parse) and shown in a text buffer (md_show)
//!
//! Written on the C API of GTK, as the C was.

use crate::markup::html_tags::{tag_make, TagVal, FONT_SCALE_CODE, FONT_SCALE_H1, FONT_SCALE_H2, FONT_SCALE_H3,
                               FONT_SCALE_H4, FONT_SCALE_H5, FONT_SCALE_H6, FONT_SCALE_SMALL, STYLE_ITALIC,
                               WEIGHT_BOLD, WRAP_NONE};
use gtk4::glib::translate::from_glib_none;
use crate::markup::markdown_parse::markdown_parse;
use crate::markup::md_show::md_out_show;
use gtk4::ffi as gtk;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::ffi::{c_char, CStr, CString};
use std::ptr::null;

use crate::core::app_types::TEXT_SCROLLBAR_CLEARANCE;
use gtk4::pango::ffi::PANGO_SCALE;
use gtk4::ffi::GTK_JUSTIFY_CENTER as JUSTIFY_CENTER;

use TagVal::{D, I, S};

/// The text tags of the Markdown renderer, created once per buffer
///
/// # Safety
/// `buffer` is a GtkTextBuffer.
pub unsafe extern "C" fn ensure_markdown_tags(buffer: *mut gtk::GtkTextBuffer) {
    let tt = gtk::gtk_text_buffer_get_tag_table(buffer);

    // Colours and fonts as roles ("@accent"): they follow theme changes
    let create = |name: &CStr, props: &[(&CStr, TagVal)]| {
        tag_make(&from_glib_none(buffer), name, true, props);
    };

    // VS Code Markdown preview look (Dark+): headings in the text colour with
    // a rule under h1/h2, quiet lists, padded code panels, quotes with a bar.
    // Tags created later win: base spacing first, highlighting tags last.
    create(c"md_body", &[(c"pixels-inside-wrap", I(4))]);
    // a display formula ($$...$$), centred
    create(c"md_math_display", &[(c"justification", I(JUSTIFY_CENTER)), (c"pixels-above-lines", I(6)),
                                 (c"pixels-below-lines", I(6))]);
    create(c"md_gap", &[(c"size-points", D(8.0))]); // blank line between blocks
    create(c"md_block_gap", &[(c"size-points", D(7.0))]); // extra space around code panels
    let heading = |scale: f64, fg: &'static CStr, above: i32, below: i32| {
        [(c"scale", D(scale)), (c"weight", I(600)), (c"foreground", S(fg)), (c"pixels-above-lines", I(above)),
         (c"pixels-below-lines", I(below))]
    };
    create(c"md_h1", &heading(FONT_SCALE_H1, c"@fg_strong", 16, 6));
    create(c"md_h2", &heading(FONT_SCALE_H2, c"@fg_strong", 16, 6));
    create(c"md_h3", &heading(FONT_SCALE_H3, c"@fg_strong", 14, 4));
    create(c"md_h4", &heading(FONT_SCALE_H4, c"@fg_strong", 12, 4));
    create(c"md_h5", &heading(FONT_SCALE_H5, c"@fg_strong", 10, 4));
    create(c"md_h6", &heading(FONT_SCALE_H6, c"@fg_muted", 10, 4));

    // Thin full-width line (under h1/h2, horizontal rule): a line holding a
    // space in a tiny font, with a paragraph background (GtkTextView paints no
    // background on a line without characters)
    create(c"md_rule", &[(c"size-points", D(1.0)), (c"paragraph-background", S(c"@rule"))]);
    create(c"md_hr", &[(c"size-points", D(1.6)), (c"paragraph-background", S(c"@rule"))]);
    create(c"md_bold", &[(c"weight", I(WEIGHT_BOLD))]);
    create(c"md_italic", &[(c"style", I(STYLE_ITALIC))]);
    create(c"md_bold_italic", &[(c"weight", I(WEIGHT_BOLD)), (c"style", I(STYLE_ITALIC))]);
    create(c"md_strike", &[(c"strikethrough", I(1)), (c"foreground", S(c"@fg_subtle"))]);
    create(c"md_inline_code", &[(c"family", S(c"@font_code")), (c"scale", D(FONT_SCALE_CODE)),
                                (c"background", S(c"@bg_code_inline")), (c"foreground", S(c"@syn_escape"))]);

    // Code block: padded panel
    create(c"md_code_block", &[(c"family", S(c"@font_code")), (c"scale", D(FONT_SCALE_CODE)),
                               (c"foreground", S(c"@fg_text")), (c"paragraph-background", S(c"@bg_block")),
                               (c"left-margin", I(10)),
                               (c"indent", I(16)), // every code line is a paragraph: 16 px inner padding
                               (c"right-margin", I(16 + TEXT_SCROLLBAR_CLEARANCE)), (c"wrap-mode", I(WRAP_NONE)),
                               (c"pixels-inside-wrap", I(0)), (c"pixels-above-lines", I(1)),
                               (c"pixels-below-lines", I(1))]);

    // Padding lines above and below the code (VS Code: 16 px). Code and
    // padding lines share the same margins: a paragraph background starts at
    // its line's left margin, so different margins would notch the panel.
    create(c"md_code_label", &[(c"foreground", S(c"@fg_subtle")), (c"style", I(STYLE_ITALIC)),
                               (c"scale", D(FONT_SCALE_SMALL)), (c"left-margin", I(10))]);
    create(c"md_code_pad", &[(c"size-points", D(10.0)), (c"left-margin", I(10)),
                             (c"right-margin", I(16 + TEXT_SCROLLBAR_CLEARANCE)),
                             (c"paragraph-background", S(c"@bg_block"))]);
    create(c"md_quote", &[(c"foreground", S(c"@fg_muted")), (c"paragraph-background", S(c"@bg_block")),
                          (c"left-margin", I(10)), (c"pixels-above-lines", I(0)), (c"pixels-below-lines", I(0))]);
    create(c"md_quote_bar", &[(c"foreground", S(c"@accent"))]);
    create(c"md_list_bullet", &[(c"foreground", S(c"@fg"))]);

    // Disc / circle / square list markers, sized like VS Code's (the plain
    // bullet glyph is much smaller)
    create(c"md_list_disc", &[(c"foreground", S(c"@fg")), (c"scale", D(0.62)), (c"rise", I(PANGO_SCALE))]);
    create(c"md_list_task_done", &[(c"foreground", S(c"@fg"))]);
    create(c"md_list_task_todo", &[(c"foreground", S(c"@fg"))]);
    // In-progress task ([/] or [-]): half-filled box, VS Code's warning amber
    create(c"md_list_task_running", &[(c"foreground", S(c"@warning"))]);
    create(c"md_link", &[(c"foreground", S(c"@link"))]);
    let table = |weight: Option<i32>, fg: &'static CStr| {
        let mut v = vec![(c"family", S(c"@font_code")), (c"scale", D(FONT_SCALE_CODE))];
        if let Some(w) = weight {
            v.push((c"weight", I(w)));
        }
        v.extend_from_slice(&[(c"foreground", S(fg)), (c"wrap-mode", I(WRAP_NONE)), (c"left-margin", I(10)),
                              (c"pixels-inside-wrap", I(0)), (c"pixels-above-lines", I(1)),
                              (c"pixels-below-lines", I(1))]);
        v
    };
    create(c"md_table", &table(None, c"@fg"));
    create(c"md_table_header", &table(Some(WEIGHT_BOLD), c"@fg_strong"));
    create(c"md_table_border", &table(None, c"@rule"));

    // GitHub alerts: coloured bar and title, body like a quote
    create(c"md_alert_note", &[(c"foreground", S(c"@link")), (c"weight", I(600))]);
    create(c"md_alert_tip", &[(c"foreground", S(c"@success")), (c"weight", I(600))]);
    create(c"md_alert_important", &[(c"foreground", S(c"@syn_control")), (c"weight", I(600))]);
    create(c"md_alert_warning", &[(c"foreground", S(c"@warning")), (c"weight", I(600))]);
    create(c"md_alert_caution", &[(c"foreground", S(c"@error")), (c"weight", I(600))]);
    create(c"md_image", &[(c"foreground", S(c"@syn_variable")), (c"style", I(STYLE_ITALIC))]);
    create(c"md_preview_banner", &[(c"family", S(c"@font_code")), (c"scale", D(FONT_SCALE_SMALL)),
                                   (c"foreground", S(c"@syn_function")), (c"background", S(c"@bg_code_inline")),
                                   (c"pixels-above-lines", I(4)), (c"pixels-below-lines", I(8))]);

    // List items: the marker sits at the start of the line and a tab stop
    // puts the text at a fixed position, so the first line and the wrapped
    // lines start at the same x whatever the marker width (VS Code: 2em per
    // level). md_li_*: left-margin = marker x, negative indent = hanging lines.
    const KINDS: [(&str, i32); 3] = [("ul", 16), ("ol", 24), ("task", 20)];
    for d in 0..8 {
        let text_x = 34 + d * 24;
        for (kind, w) in KINDS {
            let tname = CString::new(format!("md_li_{kind}_d{d}")).unwrap_or_default();
            if gtk::gtk_text_tag_table_lookup(tt, tname.as_ptr()).is_null() {
                let tabs = pango::pango_tab_array_new_with_positions(1, 1, pango::PANGO_TAB_LEFT, w);
                let tag = gtk::gtk_text_buffer_create_tag(buffer, tname.as_ptr(), null::<c_char>());
                gobject::g_object_set(tag.cast(), c"left-margin".as_ptr(), text_x - w, c"indent".as_ptr(), -w,
                                      c"tabs".as_ptr(), tabs, null::<c_char>());
                pango::pango_tab_array_free(tabs);
            }
        }
        // Continuation paragraph of a list item: aligned with the item text
        for k in 0..2 {
            let tname = CString::new(format!("md_li_p_{}_d{d}", if k == 0 { "ul" } else { "ol" })).unwrap_or_default();
            if gtk::gtk_text_tag_table_lookup(tt, tname.as_ptr()).is_null() {
                let tag = gtk::gtk_text_buffer_create_tag(buffer, tname.as_ptr(), null::<c_char>());
                gobject::g_object_set(tag.cast(), c"left-margin".as_ptr(), text_x, c"indent".as_ptr(), 0,
                                      c"pixels-above-lines".as_ptr(), 6, c"pixels-below-lines".as_ptr(), 4,
                                      null::<c_char>());
            }
        }
    }
}

/// Parse and show Markdown in buffer. With a view, tables are grid widgets
/// anchored in the text; without (NULL), text tables.
///
/// # Safety
/// `buffer` is a GtkTextBuffer, `view` NULL or its view; the strings NULL or
/// C strings.
pub unsafe extern "C" fn render_markdown_to_buffer(buffer: *mut gtk::GtkTextBuffer, view: *mut gtk::GtkTextView,
                                                   markdown_text: *const c_char, doc_path: *const c_char,
                                                   is_preview: i32, file_name: *const c_char, total_size: i64) {
    let md = markdown_parse(crate::glib::cstr(markdown_text).unwrap_or_default(), crate::glib::cstr(doc_path), is_preview != 0,
                            crate::glib::cstr(file_name), total_size, !view.is_null());
    md_out_show(&gtk4::glib::translate::from_glib_none(buffer),
                    Option::as_ref(&*gtk4::glib::translate::from_glib_borrow::<_, Option<gtk4::TextView>>(view)), &md);
}
