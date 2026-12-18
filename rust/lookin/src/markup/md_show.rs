//! Rich text parsed without widgets, shown in a text buffer
//! (markup/md_show.rs): one insertion of the text, the objects in place
//! of their U+FFFC characters (pictures fitted to view, glyphs, table
//! grids, formulas, code highlighted like the editor), then the tags by
//! range and the links (markdown_link).
//!
//! Written on the C API of GTK, as the C was.

use crate::markup::markdown_link::{markdown_link_add, markdown_link_clear};
use crate::markup::markdown_table::markdown_table_insert_grid;
use crate::markup::math_paintable::math_paintable_new;
use crate::markup::md_out::{MdObject, MdOut};
use crate::media::inline_animation::inline_image_new;
use crate::theme::fonts::fonts_size;
use crate::theme::icons::glyph_paintable;
use gtk4::ffi as gtk;
use gtk4::prelude::TextBufferExt;
#[cfg(have_gsv)]
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
#[cfg(have_gsv)]
use std::ffi::CStr;
use std::ffi::{c_char, c_int, CString};
use std::ptr::null;

// MdObjectKind
const OBJECT_IMAGE: c_int = 0;
const OBJECT_GLYPH: c_int = 1;
const OBJECT_TABLE: c_int = 2;
const OBJECT_CODE: c_int = 3;
const OBJECT_MATH: c_int = 4;

use crate::theme::fonts::FONT_UI;
use gtk4::pango::ffi::PANGO_SCALE;

unsafe fn iter_at(buffer: *mut gtk::GtkTextBuffer, offset: c_int) -> gtk::GtkTextIter {
    let mut it = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_buffer_get_iter_at_offset(buffer, &mut it, offset);
    it
}

#[cfg(have_gsv)]
mod gsv {
    use super::*;
    use std::ffi::c_void;

    extern "C" {
        fn gtk_source_language_manager_get_default() -> *mut c_void;
        fn gtk_source_language_manager_get_language(mgr: *mut c_void, id: *const c_char) -> *mut c_void;
        fn gtk_source_language_manager_guess_language(mgr: *mut c_void, name: *const c_char, ctype: *const c_char)
                                                      -> *mut c_void;
        fn gtk_source_style_scheme_manager_get_default() -> *mut c_void;
        fn gtk_source_style_scheme_manager_get_scheme(mgr: *mut c_void, id: *const c_char) -> *mut c_void;
        fn gtk_source_buffer_new_with_language(language: *mut c_void) -> *mut c_void;
        fn gtk_source_buffer_set_style_scheme(buffer: *mut c_void, scheme: *mut c_void);
        fn gtk_source_buffer_set_highlight_syntax(buffer: *mut c_void, highlight: c_int);
        fn gtk_source_buffer_ensure_highlight(buffer: *mut c_void, start: *const gtk::GtkTextIter,
                                              end: *const gtk::GtkTextIter);
    }

    /// GtkSourceView language of a code fence info string ("c", "py", "bash"...)
    unsafe fn code_language(info: *const c_char) -> *mut c_void {
        if info.is_null() || *info == 0 {
            return std::ptr::null_mut();
        }
        const ALIASES: [(&[u8], &[u8]); 20] = [
            (b"javascript", b"js"), (b"node", b"js"), (b"ts", b"typescript"), (b"py", b"python3"),
            (b"python", b"python3"), (b"bash", b"sh"), (b"shell", b"sh"), (b"zsh", b"sh"),
            (b"console", b"sh"), (b"yml", b"yaml"), (b"md", b"markdown"), (b"c++", b"cpp"),
            (b"cs", b"c-sharp"), (b"csharp", b"c-sharp"), (b"rs", b"rust"), (b"golang", b"go"),
            (b"rb", b"ruby"), (b"kt", b"kotlin"), (b"htm", b"html"), (b"patch", b"diff"),
        ];
        let info = CStr::from_ptr(info).to_bytes();
        let word = &info[..info.iter().position(|&c| c == b' ' || c == b'\t' || c == b'{').unwrap_or(info.len())];
        let mut id = word.to_ascii_lowercase();
        if let Some((_, to)) = ALIASES.iter().find(|(alias, _)| *alias == id.as_slice()) {
            id = to.to_vec();
        }
        let cid = crate::glib::cstring(&id);
        let lm = gtk_source_language_manager_get_default();
        let mut lang = gtk_source_language_manager_get_language(lm, cid.as_ptr());
        if lang.is_null() {
            let mut file = b"code.".to_vec();
            file.extend_from_slice(&id);
            let file = crate::glib::cstring(&file);
            lang = gtk_source_language_manager_guess_language(lm, file.as_ptr(), null());
        }
        lang
    }

    /// Colour a code block inserted at `start` (offset in buffer) like the
    /// editor: highlight a scratch GtkSourceBuffer with the Dark+ scheme and
    /// copy its colours as tags ("md_hl_RRGGBB[bi]")
    pub unsafe fn highlight_code(buffer: *mut gtk::GtkTextBuffer, start: c_int, code: *const c_char,
                                 info: *const c_char) {
        let lang = code_language(info);
        let scheme = gtk_source_style_scheme_manager_get_scheme(gtk_source_style_scheme_manager_get_default(),
                                                                c"vscode-dark".as_ptr());
        if lang.is_null() || scheme.is_null() {
            return;
        }
        let sb = gtk_source_buffer_new_with_language(lang);
        gtk_source_buffer_set_style_scheme(sb, scheme);
        gtk_source_buffer_set_highlight_syntax(sb, 1);
        let tb = sb as *mut gtk::GtkTextBuffer;
        gtk::gtk_text_buffer_set_text(tb, code, -1);
        let mut it = std::mem::zeroed::<gtk::GtkTextIter>();
        let mut end = std::mem::zeroed::<gtk::GtkTextIter>();
        gtk::gtk_text_buffer_get_bounds(tb, &mut it, &mut end);
        gtk_source_buffer_ensure_highlight(sb, &it, &end);

        let table = gtk::gtk_text_buffer_get_tag_table(buffer);
        while gtk::gtk_text_iter_equal(&it, &end) == 0 {
            let mut next = it;
            if gtk::gtk_text_iter_forward_to_tag_toggle(&mut next, std::ptr::null_mut()) == 0 {
                next = end;
            }
            let mut fg = gtk4::gdk::ffi::GdkRGBA { red: 0.0, green: 0.0, blue: 0.0, alpha: 0.0 };
            let (mut has_fg, mut bold, mut italic) = (false, false, false);
            let tags = gtk::gtk_text_iter_get_tags(&it); // ascending priority
            let mut l = tags;
            while !l.is_null() {
                let (mut fg_set, mut weight_set, mut style_set): (c_int, c_int, c_int) = (0, 0, 0);
                let mut rgba: *mut gtk4::gdk::ffi::GdkRGBA = std::ptr::null_mut();
                let mut weight: c_int = 0;
                let mut style: c_int = 0;
                gobject::g_object_get((*l).data.cast(), c"foreground-set".as_ptr(), &mut fg_set as *mut c_int,
                                      c"foreground-rgba".as_ptr(), &mut rgba as *mut *mut gtk4::gdk::ffi::GdkRGBA,
                                      c"weight-set".as_ptr(), &mut weight_set as *mut c_int, c"weight".as_ptr(),
                                      &mut weight as *mut c_int, c"style-set".as_ptr(), &mut style_set as *mut c_int,
                                      c"style".as_ptr(), &mut style as *mut c_int, null::<c_char>());
                if fg_set != 0 && !rgba.is_null() {
                    fg = *rgba;
                    has_fg = true;
                }
                if weight_set != 0 {
                    bold = weight >= 600; // PANGO_WEIGHT_SEMIBOLD
                }
                if style_set != 0 {
                    italic = style == 2; // PANGO_STYLE_ITALIC
                }
                if !rgba.is_null() {
                    gtk4::gdk::ffi::gdk_rgba_free(rgba);
                }
                l = (*l).next;
            }
            glib::g_slist_free(tags);
            if has_fg {
                let name = format!("md_hl_{:02x}{:02x}{:02x}{}{}", (fg.red * 255.0 + 0.5) as u32,
                                   (fg.green * 255.0 + 0.5) as u32, (fg.blue * 255.0 + 0.5) as u32,
                                   if bold { "b" } else { "" }, if italic { "i" } else { "" });
                let name = CString::new(name).unwrap_or_default();
                if gtk::gtk_text_tag_table_lookup(table, name.as_ptr()).is_null() {
                    gtk::gtk_text_buffer_create_tag(buffer, name.as_ptr(), c"foreground-rgba".as_ptr(),
                                                    &fg as *const gtk4::gdk::ffi::GdkRGBA, c"weight".as_ptr(),
                                                    if bold { 700 } else { 400 } as c_int, c"style".as_ptr(),
                                                    if italic { 2 } else { 0 } as c_int, null::<c_char>());
                }
                let a = iter_at(buffer, start + gtk::gtk_text_iter_get_offset(&it));
                let b = iter_at(buffer, start + gtk::gtk_text_iter_get_offset(&next));
                gtk::gtk_text_buffer_apply_tag_by_name(buffer, name.as_ptr(), &a, &b);
            }
            it = next;
        }
        gobject::g_object_unref(sb.cast());
    }
}

/// A formula at at (moved after it), lowered so that its baseline meets the text's
unsafe fn insert_math(buffer: *mut gtk::GtkTextBuffer, view: *mut gtk::GtkTextView, at: *mut gtk::GtkTextIter,
                      o: &MdObject) {
    let pc: Option<gtk4::pango::Context> = if view.is_null() {
        None
    } else {
        gtk4::glib::translate::from_glib_none(gtk::gtk_widget_get_pango_context(view.cast()))
    };
    let tex = o.text.as_deref().unwrap_or_default();
    let (math, descent) = math_paintable_new(pc.as_ref(), tex, o.name.is_some(), fonts_size(FONT_UI) as f64);
    let offset = gtk::gtk_text_iter_get_offset(at);
    gtk::gtk_text_buffer_insert_paintable(buffer, at, gtk4::glib::translate::ToGlibPtr::to_glib_none(&math).0);
    if descent <= 0 {
        return;
    }
    let name = CString::new(format!("md_math_rise_{descent}")).unwrap_or_default();
    let mut tag = gtk::gtk_text_tag_table_lookup(gtk::gtk_text_buffer_get_tag_table(buffer), name.as_ptr());
    if tag.is_null() {
        tag = gtk::gtk_text_buffer_create_tag(buffer, name.as_ptr(), c"rise".as_ptr(), -descent * PANGO_SCALE,
                                              null::<c_char>());
    }
    let start = iter_at(buffer, offset);
    gtk::gtk_text_buffer_apply_tag(buffer, tag, &start, at);
}

/// Show the object o (its U+FFFC already in the text, except code)
unsafe fn show_object(buffer: *mut gtk::GtkTextBuffer, view: *mut gtk::GtkTextView, o: &MdObject) {
    if o.kind == OBJECT_CODE {
        #[cfg(have_gsv)]
        {
            let code = o.text.as_deref().map(crate::glib::cstring);
            let info = o.name.as_deref().map(crate::glib::cstring);
            gsv::highlight_code(buffer, o.offset, code.as_ref().map_or(null(), |c| c.as_ptr()),
                                info.as_ref().map_or(null(), |c| c.as_ptr()));
        }
        return;
    }
    let mut at = iter_at(buffer, o.offset);
    let mut after = at;
    gtk::gtk_text_iter_forward_char(&mut after);
    gtk::gtk_text_buffer_delete(buffer, &mut at, &mut after);
    match o.kind {
        OBJECT_IMAGE => {
            let image: *mut gtk4::glib::gobject_ffi::GObject =
                o.image.as_ref().map_or(std::ptr::null_mut(), |i| gtk4::glib::translate::ToGlibPtr::to_glib_none(i).0);
            let fit = inline_image_new(image.cast(), view);
            gtk::gtk_text_buffer_insert_paintable(buffer, &mut at, fit.cast());
            gobject::g_object_unref(fit.cast());
        }
        OBJECT_GLYPH => {
            let name = o.name.as_deref().map(crate::glib::cstring);
            let glyph = glyph_paintable(name.as_ref().map_or(null(), |c| c.as_ptr()));
            gtk::gtk_text_buffer_insert_paintable(buffer, &mut at, glyph.cast());
            gobject::g_object_unref(glyph.cast());
        }
        OBJECT_TABLE => {
            if !view.is_null() {
                let mut it: gtk4::TextIter = gtk4::glib::translate::from_glib_none(&at as *const gtk::GtkTextIter);
                markdown_table_insert_grid(&gtk4::glib::translate::from_glib_none(buffer),
                                           &gtk4::glib::translate::from_glib_borrow(view), &mut it, &o.rows,
                                           &o.aligns, o.cols);
            }
        }
        OBJECT_MATH => insert_math(buffer, view, &mut at, o),
        _ => {}
    }
}

/// Show md in buffer; view may be NULL (no table objects then, pictures at
/// natural size). The tags must exist in the buffer's tag table.
///
/// # Safety
/// `buffer` is a GtkTextBuffer, `view` NULL or its view.
pub unsafe fn md_out_show(buffer: *mut gtk::GtkTextBuffer, view: *mut gtk::GtkTextView, md: &MdOut) {
    let rs_buffer: gtk4::TextBuffer = gtk4::glib::translate::from_glib_none(buffer);
    markdown_link_clear(&rs_buffer);
    gtk::gtk_text_buffer_set_text(buffer, md.text.as_ptr().cast(), md.text.len() as c_int);
    for o in &md.objects {
        show_object(buffer, view, o);
    }
    // Tags by name, looked up once per name
    let table = gtk::gtk_text_buffer_get_tag_table(buffer);
    let mut last_name: *const c_char = null();
    let mut last_tag: *mut gtk::GtkTextTag = std::ptr::null_mut();
    for span in &md.spans {
        if span.tag.as_ptr() != last_name {
            last_name = span.tag.as_ptr(); // interned
            last_tag = gtk::gtk_text_tag_table_lookup(table, span.tag.as_ptr());
        }
        if !last_tag.is_null() {
            let a = iter_at(buffer, span.start);
            let b = iter_at(buffer, span.end);
            gtk::gtk_text_buffer_apply_tag(buffer, last_tag, &a, &b);
        }
    }
    for link in &md.links {
        let (a, b) = (rs_buffer.iter_at_offset(link.start), rs_buffer.iter_at_offset(link.end));
        markdown_link_add(&rs_buffer, &a, &b, &link.url);
    }
}
