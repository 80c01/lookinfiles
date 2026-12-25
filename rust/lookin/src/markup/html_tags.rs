//! Text tags of the HTML preview (markup/html_tags.rs): created once per
//! buffer with role colours and fonts that follow the theme
//!
#![forbid(unsafe_code)]

use crate::theme::text_tags::text_tag_create;
use gtk4::glib::prelude::*;
use gtk4::prelude::*;

pub use crate::theme::fonts::{
    FONT_SCALE_CODE, FONT_SCALE_H1, FONT_SCALE_H2, FONT_SCALE_H3, FONT_SCALE_H4, FONT_SCALE_H5, FONT_SCALE_H6,
    FONT_SCALE_SMALL,
};

pub use gtk4::ffi::GTK_WRAP_NONE as WRAP_NONE;
pub use gtk4::pango::ffi::PANGO_STYLE_ITALIC as STYLE_ITALIC;
pub use gtk4::pango::ffi::PANGO_UNDERLINE_SINGLE as UNDERLINE_SINGLE;
/// PangoWeight, PangoStyle, PangoUnderline and GtkWrapMode values
pub use gtk4::pango::ffi::PANGO_WEIGHT_BOLD as WEIGHT_BOLD;

pub use crate::theme::text_tags::TagVal;

/// text_tag_create() (ensure FALSE) or text_tag_ensure() (TRUE) with the
/// properties of props (names of GtkTextTag properties)
pub fn tag_make(buffer: &gtk4::TextBuffer, name: &str, ensure: bool, props: &[(&str, TagVal)]) -> gtk4::TextTag {
    text_tag_create(buffer, Some(name), ensure, props)
}

use TagVal::{D, I, S};

/// Text tags of the HTML preview (html_title, html_h1..., html_code...),
/// created once per buffer
pub fn ensure_html_tags(buffer: &gtk4::TextBuffer) {
    let tt = buffer.tag_table();

    // Colours and fonts as roles ("@accent"): they follow theme changes
    let create = |name: &str, props: &[(&str, TagVal)]| {
        tag_make(buffer, name, true, props);
    };
    let heading = |scale: f64, fg: &'static str, above: i32, below: i32| {
        [
            ("scale", D(scale)),
            ("weight", I(WEIGHT_BOLD)),
            ("foreground", S(fg)),
            ("pixels-above-lines", I(above)),
            ("pixels-below-lines", I(below)),
        ]
    };

    create("html_title", &heading(FONT_SCALE_H2, "@fg_strong", 8, 4));
    create("html_h1", &heading(FONT_SCALE_H1, "@fg_strong", 14, 6));
    create("html_h2", &heading(FONT_SCALE_H2, "@fg_strong", 12, 4));
    create("html_h3", &heading(FONT_SCALE_H3, "@fg_strong", 10, 3));
    create("html_h4", &heading(FONT_SCALE_H4, "@fg_strong", 8, 2));
    create("html_h5", &heading(FONT_SCALE_H5, "@fg_strong", 6, 2));
    create("html_h6", &heading(FONT_SCALE_H6, "@fg_muted", 6, 2));

    create("html_bold", &[("weight", I(WEIGHT_BOLD))]);
    create("html_italic", &[("style", I(STYLE_ITALIC))]);
    create("html_underline", &[("underline", I(UNDERLINE_SINGLE))]);
    create("html_strike", &[("strikethrough", I(1)), ("foreground", S("@fg_subtle"))]);
    create(
        "html_code",
        &[
            ("family", S("@font_code")),
            ("scale", D(FONT_SCALE_CODE)),
            ("background", S("@bg_code_inline")),
            ("foreground", S("@syn_escape")),
        ],
    );
    create(
        "html_kbd",
        &[
            ("family", S("@font_code")),
            ("scale", D(FONT_SCALE_CODE)),
            ("background", S("@bg_code_inline")),
            ("foreground", S("@syn_function")),
            ("weight", I(WEIGHT_BOLD)),
        ],
    );
    create(
        "html_pre",
        &[
            ("family", S("@font_code")),
            ("scale", D(FONT_SCALE_CODE)),
            ("background", S("@bg_block")),
            ("foreground", S("@fg_text")),
            ("left-margin", I(24)),
            ("right-margin", I(24)),
            ("wrap-mode", I(WRAP_NONE)),
            ("pixels-above-lines", I(3)),
            ("pixels-below-lines", I(3)),
        ],
    );
    create(
        "html_code_header",
        &[
            ("family", S("@font_code")),
            ("scale", D(FONT_SCALE_SMALL)),
            ("foreground", S("@fg_subtle")),
            ("background", S("@bg_view")),
            ("left-margin", I(24)),
            ("pixels-above-lines", I(8)),
            ("pixels-below-lines", I(2)),
        ],
    );
    create(
        "html_quote",
        &[
            ("style", I(STYLE_ITALIC)),
            ("foreground", S("@fg_muted")),
            ("left-margin", I(24)),
            ("pixels-above-lines", I(2)),
            ("pixels-below-lines", I(2)),
        ],
    );
    create("html_quote_bar", &[("foreground", S("@accent")), ("weight", I(WEIGHT_BOLD))]);
    create("html_link", &[("foreground", S("@link")), ("underline", I(UNDERLINE_SINGLE))]);
    create("html_mark", &[("background", S("@highlight")), ("foreground", S("@highlight_fg"))]);
    create("html_small", &[("scale", D(FONT_SCALE_SMALL))]);
    create("html_sub", &[("scale", D(0.8))]);
    create("html_sup", &[("scale", D(0.8))]);
    create("html_bullet", &[("foreground", S("@fg")), ("weight", I(WEIGHT_BOLD))]);
    create("html_num", &[("foreground", S("@fg")), ("weight", I(WEIGHT_BOLD))]);
    create("html_task_done", &[("foreground", S("@syn_comment")), ("weight", I(WEIGHT_BOLD))]);
    create("html_task_todo", &[("foreground", S("@syn_function")), ("weight", I(WEIGHT_BOLD))]);
    create("html_hr", &[("foreground", S("@rule")), ("pixels-above-lines", I(8)), ("pixels-below-lines", I(8))]);
    create(
        "html_table",
        &[
            ("family", S("@font_code")),
            ("foreground", S("@fg")),
            ("wrap-mode", I(WRAP_NONE)),
            ("left-margin", I(16)),
            ("pixels-above-lines", I(1)),
            ("pixels-below-lines", I(1)),
        ],
    );
    create(
        "html_table_header",
        &[
            ("family", S("@font_code")),
            ("weight", I(WEIGHT_BOLD)),
            ("foreground", S("@fg_strong")),
            ("background", S("@bg_code_inline")),
            ("wrap-mode", I(WRAP_NONE)),
            ("left-margin", I(16)),
            ("pixels-above-lines", I(1)),
            ("pixels-below-lines", I(1)),
        ],
    );
    create(
        "html_table_border",
        &[
            ("family", S("@font_code")),
            ("foreground", S("@rule")),
            ("wrap-mode", I(WRAP_NONE)),
            ("left-margin", I(16)),
            ("pixels-above-lines", I(1)),
            ("pixels-below-lines", I(1)),
        ],
    );
    create(
        "html_table_caption",
        &[
            ("family", S("@font_code")),
            ("weight", I(WEIGHT_BOLD)),
            ("foreground", S("@fg_subtle")),
            ("left-margin", I(16)),
            ("pixels-above-lines", I(4)),
            ("pixels-below-lines", I(2)),
        ],
    );
    create("html_tag", &[("scale", D(FONT_SCALE_SMALL)), ("foreground", S("@fg_subtle"))]);
    create(
        "html_preview_header",
        &[
            ("family", S("@font_code")),
            ("scale", D(FONT_SCALE_SMALL)),
            ("foreground", S("@fg_subtle")),
            ("background", S("@bg_view")),
            ("left-margin", I(16)),
            ("pixels-above-lines", I(6)),
            ("pixels-below-lines", I(4)),
        ],
    );
    create(
        "html_meta_sub",
        &[
            ("scale", D(FONT_SCALE_SMALL)),
            ("foreground", S("@fg_subtle")),
            ("style", I(STYLE_ITALIC)),
            ("left-margin", I(16)),
            ("pixels-above-lines", I(2)),
            ("pixels-below-lines", I(6)),
        ],
    );
    create(
        "html_dt",
        &[
            ("weight", I(WEIGHT_BOLD)),
            ("foreground", S("@fg_strong")),
            ("pixels-above-lines", I(6)),
            ("pixels-below-lines", I(2)),
        ],
    );
    create("html_dd", &[("left-margin", I(28)), ("foreground", S("@fg")), ("pixels-below-lines", I(3))]);
    create(
        "html_summary",
        &[
            ("weight", I(WEIGHT_BOLD)),
            ("foreground", S("@accent_fg")),
            ("pixels-above-lines", I(6)),
            ("pixels-below-lines", I(3)),
        ],
    );
    create(
        "html_figcaption",
        &[
            ("scale", D(FONT_SCALE_SMALL)),
            ("foreground", S("@fg_subtle")),
            ("style", I(STYLE_ITALIC)),
            ("left-margin", I(24)),
            ("pixels-above-lines", I(2)),
            ("pixels-below-lines", I(4)),
        ],
    );

    for d in 0..8 {
        let base_margin = 18 + d * 20;
        let plain = |name: String, props: &[(&str, i32)]| {
            if tt.lookup(&name).is_none() {
                let props: Vec<(&str, &dyn ToValue)> = props.iter().map(|(p, v)| (*p, v as &dyn ToValue)).collect();
                buffer.create_tag(Some(&name), &props);
            }
        };
        // Unordered list item: bullet at base_margin, text & wrapped lines at base_margin + 14
        plain(format!("html_li_ul_d{d}"), &[("left-margin", base_margin), ("indent", -14)]);
        // Ordered list item: number at base_margin, text & wrapped lines at base_margin + 19
        plain(format!("html_li_ol_d{d}"), &[("left-margin", base_margin), ("indent", -19)]);
        // Task list item: checkbox at base_margin, text & wrapped lines at base_margin + 17
        plain(format!("html_li_task_d{d}"), &[("left-margin", base_margin), ("indent", -17)]);
        // Continuation paragraph in unordered list: aligns with text at base_margin + 14
        plain(
            format!("html_li_p_ul_d{d}"),
            &[("left-margin", base_margin + 14), ("indent", 0), ("pixels-above-lines", 6), ("pixels-below-lines", 4)],
        );
        // Continuation paragraph in ordered / task list: aligns with text at base_margin + 19
        plain(
            format!("html_li_p_ol_d{d}"),
            &[("left-margin", base_margin + 19), ("indent", 0), ("pixels-above-lines", 6), ("pixels-below-lines", 4)],
        );
    }
}
