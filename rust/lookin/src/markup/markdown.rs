//! The Markdown renderer (markup/markdown.rs): its text tags, and
//! Markdown parsed (markdown_parse) and shown in a text buffer (md_show)

#![forbid(unsafe_code)]

use crate::markup::html_tags::{
    tag_make, TagVal, FONT_SCALE_CODE, FONT_SCALE_H1, FONT_SCALE_H2, FONT_SCALE_H3, FONT_SCALE_H4, FONT_SCALE_H5,
    FONT_SCALE_H6, FONT_SCALE_SMALL, STYLE_ITALIC, WEIGHT_BOLD, WRAP_NONE,
};
use crate::markup::markdown_parse::markdown_parse;
use crate::markup::md_show::md_out_show;
use gtk4::prelude::*;

use crate::core::app_types::TEXT_SCROLLBAR_CLEARANCE;
const PANGO_SCALE: i32 = gtk4::pango::SCALE;
const JUSTIFY_CENTER: i32 = gtk4::ffi::GTK_JUSTIFY_CENTER;

use TagVal::{D, I, S};

/// The text tags of the Markdown renderer, created once per buffer
pub fn ensure_markdown_tags(buffer: &gtk4::TextBuffer) {
    let tt = buffer.tag_table();

    // Colours and fonts as roles ("@accent"): they follow theme changes
    let create = |name: &str, props: &[(&str, TagVal)]| {
        tag_make(buffer, name, true, props);
    };

    // VS Code Markdown preview look (Dark+): headings in the text colour with
    // a rule under h1/h2, quiet lists, padded code panels, quotes with a bar.
    // Tags created later win: base spacing first, highlighting tags last.
    create("md_body", &[("pixels-inside-wrap", I(4))]);
    // a display formula ($$...$$), centred
    create(
        "md_math_display",
        &[("justification", I(JUSTIFY_CENTER)), ("pixels-above-lines", I(6)), ("pixels-below-lines", I(6))],
    );
    create("md_gap", &[("size-points", D(8.0))]); // blank line between blocks
    create("md_block_gap", &[("size-points", D(7.0))]); // extra space around code panels
    let heading = |scale: f64, fg: &'static str, above: i32, below: i32| {
        [
            ("scale", D(scale)),
            ("weight", I(600)),
            ("foreground", S(fg)),
            ("pixels-above-lines", I(above)),
            ("pixels-below-lines", I(below)),
        ]
    };
    create("md_h1", &heading(FONT_SCALE_H1, "@fg_strong", 16, 6));
    create("md_h2", &heading(FONT_SCALE_H2, "@fg_strong", 16, 6));
    create("md_h3", &heading(FONT_SCALE_H3, "@fg_strong", 14, 4));
    create("md_h4", &heading(FONT_SCALE_H4, "@fg_strong", 12, 4));
    create("md_h5", &heading(FONT_SCALE_H5, "@fg_strong", 10, 4));
    create("md_h6", &heading(FONT_SCALE_H6, "@fg_muted", 10, 4));

    // Thin full-width line (under h1/h2, horizontal rule): a line holding a
    // space in a tiny font, with a paragraph background (GtkTextView paints no
    // background on a line without characters)
    create("md_rule", &[("size-points", D(1.0)), ("paragraph-background", S("@rule"))]);
    create("md_hr", &[("size-points", D(1.6)), ("paragraph-background", S("@rule"))]);
    create("md_bold", &[("weight", I(WEIGHT_BOLD))]);
    create("md_italic", &[("style", I(STYLE_ITALIC))]);
    create("md_bold_italic", &[("weight", I(WEIGHT_BOLD)), ("style", I(STYLE_ITALIC))]);
    create("md_strike", &[("strikethrough", I(1)), ("foreground", S("@fg_subtle"))]);
    create(
        "md_inline_code",
        &[
            ("family", S("@font_code")),
            ("scale", D(FONT_SCALE_CODE)),
            ("background", S("@bg_code_inline")),
            ("foreground", S("@syn_escape")),
        ],
    );

    // Code block: padded panel
    create(
        "md_code_block",
        &[
            ("family", S("@font_code")),
            ("scale", D(FONT_SCALE_CODE)),
            ("foreground", S("@fg_text")),
            ("paragraph-background", S("@bg_block")),
            ("left-margin", I(10)),
            ("indent", I(16)), // every code line is a paragraph: 16 px inner padding
            ("right-margin", I(16 + TEXT_SCROLLBAR_CLEARANCE)),
            ("wrap-mode", I(WRAP_NONE)),
            ("pixels-inside-wrap", I(0)),
            ("pixels-above-lines", I(1)),
            ("pixels-below-lines", I(1)),
        ],
    );

    // Padding lines above and below the code (VS Code: 16 px). Code and
    // padding lines share the same margins: a paragraph background starts at
    // its line's left margin, so different margins would notch the panel.
    create(
        "md_code_label",
        &[
            ("foreground", S("@fg_subtle")),
            ("style", I(STYLE_ITALIC)),
            ("scale", D(FONT_SCALE_SMALL)),
            ("left-margin", I(10)),
        ],
    );
    create(
        "md_code_pad",
        &[
            ("size-points", D(10.0)),
            ("left-margin", I(10)),
            ("right-margin", I(16 + TEXT_SCROLLBAR_CLEARANCE)),
            ("paragraph-background", S("@bg_block")),
        ],
    );
    create(
        "md_quote",
        &[
            ("foreground", S("@fg_muted")),
            ("paragraph-background", S("@bg_block")),
            ("left-margin", I(10)),
            ("pixels-above-lines", I(0)),
            ("pixels-below-lines", I(0)),
        ],
    );
    create("md_quote_bar", &[("foreground", S("@accent"))]);
    create("md_list_bullet", &[("foreground", S("@fg"))]);

    // Disc / circle / square list markers, sized like VS Code's (the plain
    // bullet glyph is much smaller)
    create("md_list_disc", &[("foreground", S("@fg")), ("scale", D(0.62)), ("rise", I(PANGO_SCALE))]);
    create("md_list_task_done", &[("foreground", S("@fg"))]);
    create("md_list_task_todo", &[("foreground", S("@fg"))]);
    // In-progress task ([/] or [-]): half-filled box, VS Code's warning amber
    create("md_list_task_running", &[("foreground", S("@warning"))]);
    create("md_link", &[("foreground", S("@link"))]);
    let table = |weight: Option<i32>, fg: &'static str| {
        let mut v = vec![("family", S("@font_code")), ("scale", D(FONT_SCALE_CODE))];
        if let Some(w) = weight {
            v.push(("weight", I(w)));
        }
        v.extend_from_slice(&[
            ("foreground", S(fg)),
            ("wrap-mode", I(WRAP_NONE)),
            ("left-margin", I(10)),
            ("pixels-inside-wrap", I(0)),
            ("pixels-above-lines", I(1)),
            ("pixels-below-lines", I(1)),
        ]);
        v
    };
    create("md_table", &table(None, "@fg"));
    create("md_table_header", &table(Some(WEIGHT_BOLD), "@fg_strong"));
    create("md_table_border", &table(None, "@rule"));

    // GitHub alerts: coloured bar and title, body like a quote
    create("md_alert_note", &[("foreground", S("@link")), ("weight", I(600))]);
    create("md_alert_tip", &[("foreground", S("@success")), ("weight", I(600))]);
    create("md_alert_important", &[("foreground", S("@syn_control")), ("weight", I(600))]);
    create("md_alert_warning", &[("foreground", S("@warning")), ("weight", I(600))]);
    create("md_alert_caution", &[("foreground", S("@error")), ("weight", I(600))]);
    create("md_image", &[("foreground", S("@syn_variable")), ("style", I(STYLE_ITALIC))]);
    create(
        "md_preview_banner",
        &[
            ("family", S("@font_code")),
            ("scale", D(FONT_SCALE_SMALL)),
            ("foreground", S("@syn_function")),
            ("background", S("@bg_code_inline")),
            ("pixels-above-lines", I(4)),
            ("pixels-below-lines", I(8)),
        ],
    );

    // List items: the marker sits at the start of the line and a tab stop
    // puts the text at a fixed position, so the first line and the wrapped
    // lines start at the same x whatever the marker width (VS Code: 2em per
    // level). md_li_*: left-margin = marker x, negative indent = hanging lines.
    const KINDS: [(&str, i32); 3] = [("ul", 16), ("ol", 24), ("task", 20)];
    for d in 0..8 {
        let text_x = 34 + d * 24;
        for (kind, w) in KINDS {
            let tname = format!("md_li_{kind}_d{d}");
            if tt.lookup(&tname).is_none() {
                let mut tabs = gtk4::pango::TabArray::new(1, true);
                tabs.set_tab(0, gtk4::pango::TabAlign::Left, w);
                buffer.create_tag(Some(&tname), &[("left-margin", &(text_x - w)), ("indent", &-w), ("tabs", &tabs)]);
            }
        }
        // Continuation paragraph of a list item: aligned with the item text
        for k in 0..2 {
            let tname = format!("md_li_p_{}_d{d}", if k == 0 { "ul" } else { "ol" });
            if tt.lookup(&tname).is_none() {
                buffer.create_tag(
                    Some(&tname),
                    &[
                        ("left-margin", &text_x),
                        ("indent", &0i32),
                        ("pixels-above-lines", &6i32),
                        ("pixels-below-lines", &4i32),
                    ],
                );
            }
        }
    }
}

/// Parse and show Markdown in buffer. With a view, tables are grid widgets
/// anchored in the text; without (None), text tables. The strings are read
/// up to a NUL.
pub fn render_markdown_to_buffer(
    buffer: &gtk4::TextBuffer,
    view: Option<&gtk4::TextView>,
    markdown_text: &[u8],
    doc_path: Option<&[u8]>,
    is_preview: bool,
    file_name: Option<&[u8]>,
    total_size: i64,
) {
    let md = markdown_parse(markdown_text, doc_path, is_preview, file_name, total_size, view.is_some());
    md_out_show(buffer, view, &md);
}
