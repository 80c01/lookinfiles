//! Text tags of the HTML preview (src/markup/html_tags.h): created once per
//! buffer with role colours and fonts that follow the theme
//!
//! Written on the C API of GTK, as the C was.

use crate::theme::text_tags::text_tag_make;
use gtk4::ffi as gtk;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, CStr, CString};
use std::ptr::null;

pub use crate::theme::fonts::FONT_SCALE_H1;
pub const FONT_SCALE_H2: f64 = 1.5;
pub const FONT_SCALE_H3: f64 = 1.25;
pub use crate::theme::fonts::FONT_SCALE_H4;
pub const FONT_SCALE_H5: f64 = 0.875;
pub const FONT_SCALE_H6: f64 = 0.85;
pub const FONT_SCALE_SMALL: f64 = 0.85;
pub const FONT_SCALE_CODE: f64 = 0.92;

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

/// text_tag_create() (ensure FALSE) or text_tag_ensure() (TRUE) with the
/// properties of props
///
/// # Safety
/// `buffer` is a GtkTextBuffer; the names are properties of GtkTextTag.
pub unsafe fn tag_make(buffer: *mut gtk::GtkTextBuffer, name: &CStr, ensure: bool, props: &[(&CStr, TagVal)])
                       -> *mut gtk::GtkTextTag {
    let klass = gobject::g_type_class_ref(gtk::gtk_text_tag_get_type()) as *mut gobject::GObjectClass;
    let mut names: Vec<*const c_char> = Vec::with_capacity(props.len());
    let mut values: Vec<gobject::GValue> = Vec::with_capacity(props.len());
    let mut stop_name: *const c_char = null();
    for (pname, value) in props {
        let pspec = gobject::g_object_class_find_property(klass, pname.as_ptr());
        if pspec.is_null() {
            stop_name = pname.as_ptr();
            break;
        }
        let ty = (*pspec).value_type;
        let mut v: gobject::GValue = std::mem::zeroed();
        if ty == gobject::G_TYPE_STRING || ty == gtk4::gdk::ffi::gdk_rgba_get_type() {
            gobject::g_value_init(&mut v, gobject::G_TYPE_STRING);
            if let TagVal::S(s) = value {
                gobject::g_value_set_static_string(&mut v, s.as_ptr());
            }
        } else {
            gobject::g_value_init(&mut v, ty);
            let fundamental = gobject::g_type_fundamental(ty);
            let (i, d) = match value {
                TagVal::I(i) => (*i, *i as f64),
                TagVal::D(d) => (*d as i32, *d),
                TagVal::S(_) => (0, 0.0),
            };
            match fundamental {
                gobject::G_TYPE_DOUBLE => gobject::g_value_set_double(&mut v, d),
                gobject::G_TYPE_FLOAT => gobject::g_value_set_float(&mut v, d as f32),
                gobject::G_TYPE_BOOLEAN => gobject::g_value_set_boolean(&mut v, i),
                gobject::G_TYPE_ENUM => gobject::g_value_set_enum(&mut v, i),
                gobject::G_TYPE_UINT => gobject::g_value_set_uint(&mut v, i as u32),
                _ => gobject::g_value_set_int(&mut v, i),
            }
        }
        names.push(pname.as_ptr());
        values.push(v);
    }
    let tag = text_tag_make(buffer, name.as_ptr(), ensure as i32, names.len() as u32, names.as_ptr(), values.as_ptr(),
                            stop_name, null());
    for v in values.iter_mut() {
        gobject::g_value_unset(v);
    }
    gobject::g_type_class_unref(klass.cast());
    tag
}

use TagVal::{D, I, S};

/// Text tags of the HTML preview (html_title, html_h1..., html_code...),
/// created once per buffer
///
/// # Safety
/// `buffer` is a GtkTextBuffer.
pub unsafe extern "C" fn ensure_html_tags(buffer: *mut gtk::GtkTextBuffer) {
    let tt = gtk::gtk_text_buffer_get_tag_table(buffer);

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
        let plain = |name: String, props: &[(&CStr, i32)]| {
            let tname = CString::new(name).unwrap_or_default();
            if gtk::gtk_text_tag_table_lookup(tt, tname.as_ptr()).is_null() {
                let tag = gtk::gtk_text_buffer_create_tag(buffer, tname.as_ptr(), null::<c_char>());
                for (p, v) in props {
                    gobject::g_object_set(tag.cast(), p.as_ptr(), *v, null::<c_char>());
                }
            }
        };
        // Unordered list item: bullet at base_margin, text & wrapped lines at base_margin + 14
        plain(format!("html_li_ul_d{d}"), &[(c"left-margin", base_margin), (c"indent", -14)]);
        // Ordered list item: number at base_margin, text & wrapped lines at base_margin + 19
        plain(format!("html_li_ol_d{d}"), &[(c"left-margin", base_margin), (c"indent", -19)]);
        // Task list item: checkbox at base_margin, text & wrapped lines at base_margin + 17
        plain(format!("html_li_task_d{d}"), &[(c"left-margin", base_margin), (c"indent", -17)]);
        // Continuation paragraph in unordered list: aligns with text at base_margin + 14
        plain(format!("html_li_p_ul_d{d}"), &[(c"left-margin", base_margin + 14), (c"indent", 0),
                                              (c"pixels-above-lines", 6), (c"pixels-below-lines", 4)]);
        // Continuation paragraph in ordered / task list: aligns with text at base_margin + 19
        plain(format!("html_li_p_ol_d{d}"), &[(c"left-margin", base_margin + 19), (c"indent", 0),
                                              (c"pixels-above-lines", 6), (c"pixels-below-lines", 4)]);
    }
}
