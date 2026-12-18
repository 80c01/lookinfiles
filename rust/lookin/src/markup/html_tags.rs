//! Text tags of the HTML preview (markup/html_tags.rs): created once per
//! buffer with role colours and fonts that follow the theme
//!
#![forbid(unsafe_code)]

use crate::theme::text_tags::text_tag_make_values;
use gtk4::glib::{self, prelude::*};
use gtk4::prelude::*;
use std::ffi::CStr;

pub use crate::theme::fonts::{FONT_SCALE_CODE, FONT_SCALE_H1, FONT_SCALE_H2, FONT_SCALE_H3, FONT_SCALE_H4, FONT_SCALE_H5, FONT_SCALE_H6, FONT_SCALE_SMALL};

/// PangoWeight, PangoStyle, PangoUnderline and GtkWrapMode values
pub use gtk4::pango::ffi::PANGO_WEIGHT_BOLD as WEIGHT_BOLD;
pub use gtk4::pango::ffi::PANGO_STYLE_ITALIC as STYLE_ITALIC;
pub use gtk4::pango::ffi::PANGO_UNDERLINE_SINGLE as UNDERLINE_SINGLE;
pub use gtk4::ffi::GTK_WRAP_NONE as WRAP_NONE;

/// A property value of a text tag, as text_tag_create() collects it: a
/// string (a role such as "@accent" too), a number of the property's type
#[derive(Clone, Copy)]
pub enum TagVal<'a> {
    S(&'a CStr),
    I(i32),
    D(f64),
}

/// The value of a property of type ty (a string one for GdkRGBA)
fn tag_value(ty: glib::Type, value: TagVal) -> glib::Value {
    if ty == glib::Type::STRING || ty == gtk4::gdk::RGBA::static_type() {
        return match value {
            TagVal::S(s) => s.to_str().unwrap_or_default().to_value(),
            _ => None::<&str>.to_value(),
        };
    }
    let (i, d) = match value {
        TagVal::I(i) => (i, i as f64),
        TagVal::D(d) => (d as i32, d),
        TagVal::S(_) => (0, 0.0),
    };
    if ty == glib::Type::F64 {
        d.to_value()
    } else if ty == glib::Type::F32 {
        (d as f32).to_value()
    } else if ty == glib::Type::BOOL {
        (i != 0).to_value()
    } else if ty.is_a(glib::Type::ENUM) {
        glib::EnumClass::with_type(ty).and_then(|c| c.to_value(i)).unwrap_or_else(|| glib::Value::from_type(ty))
    } else if ty == glib::Type::U32 {
        (i as u32).to_value()
    } else {
        i.to_value()
    }
}

/// text_tag_create() (ensure FALSE) or text_tag_ensure() (TRUE) with the
/// properties of props (names of GtkTextTag properties)
pub fn tag_make(buffer: &gtk4::TextBuffer, name: &CStr, ensure: bool, props: &[(&CStr, TagVal)]) -> gtk4::TextTag {
    let class = glib::Class::<glib::Object>::from_type(gtk4::TextTag::static_type());
    let mut names = Vec::with_capacity(props.len());
    let mut values = Vec::with_capacity(props.len());
    let mut stop_name = None;
    for &(pname, value) in props {
        let pspec = class.as_ref().and_then(|c| c.find_property(pname.to_str().unwrap_or_default()));
        let Some(pspec) = pspec else {
            stop_name = Some(pname);
            break;
        };
        names.push(pname);
        values.push(tag_value(pspec.value_type(), value));
    }
    text_tag_make_values(buffer, name, ensure, &names, &values, stop_name)
}

use TagVal::{D, I, S};

/// Text tags of the HTML preview (html_title, html_h1..., html_code...),
/// created once per buffer
pub fn ensure_html_tags(buffer: &gtk4::TextBuffer) {
    let tt = buffer.tag_table();

    // Colours and fonts as roles ("@accent"): they follow theme changes
    let create = |name: &CStr, props: &[(&CStr, TagVal)]| {
        tag_make(buffer, name, true, props);
    };
    let heading = |scale: f64, fg: &'static CStr, above: i32, below: i32| {
        [(c"scale", D(scale)), (c"weight", I(WEIGHT_BOLD)), (c"foreground", S(fg)), (c"pixels-above-lines", I(above)),
         (c"pixels-below-lines", I(below))]
    };

    create(c"html_title", &heading(FONT_SCALE_H2, c"@fg_strong", 8, 4));
    create(c"html_h1", &heading(FONT_SCALE_H1, c"@fg_strong", 14, 6));
    create(c"html_h2", &heading(FONT_SCALE_H2, c"@fg_strong", 12, 4));
    create(c"html_h3", &heading(FONT_SCALE_H3, c"@fg_strong", 10, 3));
    create(c"html_h4", &heading(FONT_SCALE_H4, c"@fg_strong", 8, 2));
    create(c"html_h5", &heading(FONT_SCALE_H5, c"@fg_strong", 6, 2));
    create(c"html_h6", &heading(FONT_SCALE_H6, c"@fg_muted", 6, 2));

    create(c"html_bold", &[(c"weight", I(WEIGHT_BOLD))]);
    create(c"html_italic", &[(c"style", I(STYLE_ITALIC))]);
    create(c"html_underline", &[(c"underline", I(UNDERLINE_SINGLE))]);
    create(c"html_strike", &[(c"strikethrough", I(1)), (c"foreground", S(c"@fg_subtle"))]);
    create(c"html_code", &[(c"family", S(c"@font_code")), (c"scale", D(FONT_SCALE_CODE)),
                           (c"background", S(c"@bg_code_inline")), (c"foreground", S(c"@syn_escape"))]);
    create(c"html_kbd", &[(c"family", S(c"@font_code")), (c"scale", D(FONT_SCALE_CODE)),
                          (c"background", S(c"@bg_code_inline")), (c"foreground", S(c"@syn_function")),
                          (c"weight", I(WEIGHT_BOLD))]);
    create(c"html_pre", &[(c"family", S(c"@font_code")), (c"scale", D(FONT_SCALE_CODE)),
                          (c"background", S(c"@bg_block")), (c"foreground", S(c"@fg_text")), (c"left-margin", I(24)),
                          (c"right-margin", I(24)), (c"wrap-mode", I(WRAP_NONE)), (c"pixels-above-lines", I(3)),
                          (c"pixels-below-lines", I(3))]);
    create(c"html_code_header", &[(c"family", S(c"@font_code")), (c"scale", D(FONT_SCALE_SMALL)),
                                  (c"foreground", S(c"@fg_subtle")), (c"background", S(c"@bg_view")),
                                  (c"left-margin", I(24)), (c"pixels-above-lines", I(8)),
                                  (c"pixels-below-lines", I(2))]);
    create(c"html_quote", &[(c"style", I(STYLE_ITALIC)), (c"foreground", S(c"@fg_muted")), (c"left-margin", I(24)),
                            (c"pixels-above-lines", I(2)), (c"pixels-below-lines", I(2))]);
    create(c"html_quote_bar", &[(c"foreground", S(c"@accent")), (c"weight", I(WEIGHT_BOLD))]);
    create(c"html_link", &[(c"foreground", S(c"@link")), (c"underline", I(UNDERLINE_SINGLE))]);
    create(c"html_mark", &[(c"background", S(c"@highlight")), (c"foreground", S(c"@highlight_fg"))]);
    create(c"html_small", &[(c"scale", D(FONT_SCALE_SMALL))]);
    create(c"html_sub", &[(c"scale", D(0.8))]);
    create(c"html_sup", &[(c"scale", D(0.8))]);
    create(c"html_bullet", &[(c"foreground", S(c"@fg")), (c"weight", I(WEIGHT_BOLD))]);
    create(c"html_num", &[(c"foreground", S(c"@fg")), (c"weight", I(WEIGHT_BOLD))]);
    create(c"html_task_done", &[(c"foreground", S(c"@syn_comment")), (c"weight", I(WEIGHT_BOLD))]);
    create(c"html_task_todo", &[(c"foreground", S(c"@syn_function")), (c"weight", I(WEIGHT_BOLD))]);
    create(c"html_hr", &[(c"foreground", S(c"@rule")), (c"pixels-above-lines", I(8)), (c"pixels-below-lines", I(8))]);
    create(c"html_table", &[(c"family", S(c"@font_code")), (c"foreground", S(c"@fg")), (c"wrap-mode", I(WRAP_NONE)),
                            (c"left-margin", I(16)), (c"pixels-above-lines", I(1)), (c"pixels-below-lines", I(1))]);
    create(c"html_table_header", &[(c"family", S(c"@font_code")), (c"weight", I(WEIGHT_BOLD)),
                                   (c"foreground", S(c"@fg_strong")), (c"background", S(c"@bg_code_inline")),
                                   (c"wrap-mode", I(WRAP_NONE)), (c"left-margin", I(16)),
                                   (c"pixels-above-lines", I(1)), (c"pixels-below-lines", I(1))]);
    create(c"html_table_border", &[(c"family", S(c"@font_code")), (c"foreground", S(c"@rule")),
                                   (c"wrap-mode", I(WRAP_NONE)), (c"left-margin", I(16)),
                                   (c"pixels-above-lines", I(1)), (c"pixels-below-lines", I(1))]);
    create(c"html_table_caption", &[(c"family", S(c"@font_code")), (c"weight", I(WEIGHT_BOLD)),
                                    (c"foreground", S(c"@fg_subtle")), (c"left-margin", I(16)),
                                    (c"pixels-above-lines", I(4)), (c"pixels-below-lines", I(2))]);
    create(c"html_tag", &[(c"scale", D(FONT_SCALE_SMALL)), (c"foreground", S(c"@fg_subtle"))]);
    create(c"html_preview_header", &[(c"family", S(c"@font_code")), (c"scale", D(FONT_SCALE_SMALL)),
                                     (c"foreground", S(c"@fg_subtle")), (c"background", S(c"@bg_view")),
                                     (c"left-margin", I(16)), (c"pixels-above-lines", I(6)),
                                     (c"pixels-below-lines", I(4))]);
    create(c"html_meta_sub", &[(c"scale", D(FONT_SCALE_SMALL)), (c"foreground", S(c"@fg_subtle")),
                               (c"style", I(STYLE_ITALIC)), (c"left-margin", I(16)), (c"pixels-above-lines", I(2)),
                               (c"pixels-below-lines", I(6))]);
    create(c"html_dt", &[(c"weight", I(WEIGHT_BOLD)), (c"foreground", S(c"@fg_strong")),
                         (c"pixels-above-lines", I(6)), (c"pixels-below-lines", I(2))]);
    create(c"html_dd", &[(c"left-margin", I(28)), (c"foreground", S(c"@fg")), (c"pixels-below-lines", I(3))]);
    create(c"html_summary", &[(c"weight", I(WEIGHT_BOLD)), (c"foreground", S(c"@accent_fg")),
                              (c"pixels-above-lines", I(6)), (c"pixels-below-lines", I(3))]);
    create(c"html_figcaption", &[(c"scale", D(FONT_SCALE_SMALL)), (c"foreground", S(c"@fg_subtle")),
                                 (c"style", I(STYLE_ITALIC)), (c"left-margin", I(24)), (c"pixels-above-lines", I(2)),
                                 (c"pixels-below-lines", I(4))]);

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
        plain(format!("html_li_p_ul_d{d}"), &[("left-margin", base_margin + 14), ("indent", 0),
                                              ("pixels-above-lines", 6), ("pixels-below-lines", 4)]);
        // Continuation paragraph in ordered / task list: aligns with text at base_margin + 19
        plain(format!("html_li_p_ol_d{d}"), &[("left-margin", base_margin + 19), ("indent", 0),
                                              ("pixels-above-lines", 6), ("pixels-below-lines", 4)]);
    }
}
