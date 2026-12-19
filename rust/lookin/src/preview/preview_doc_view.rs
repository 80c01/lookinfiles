//! Display of PreviewDocs in the preview text view
//! (preview/preview_doc_view.rs): styled text with its tags and images,
//! or the HTML / Markdown renderers for those formats; the font
//! (monospace or not) and wrapping the document asks for.
//!
//! Written on the C API of GTK, as the C was.

use crate::markup::html::render_html_to_buffer;
use crate::markup::html_tags::{ensure_html_tags, tag_make, TagVal::{D, I, S}};
use gtk4::glib::translate::from_glib_none;
use crate::markup::markdown::{ensure_markdown_tags, render_markdown_to_buffer};
use crate::media::image_utils::{pixbuf_from_bytes, texture_new_for_pixbuf};
use crate::preview::preview_doc::{preview_color_contrast, preview_color_format, preview_color_parse,
                                  preview_color_readable, preview_paragraph_parse, PreviewDoc, PreviewImage,
                                  PreviewParagraph, PreviewSpan};
use crate::theme::palette::palette_color;
use crate::theme::text_style::{set_view_monospace, set_view_text_padding};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango_ffi;
use gtk4::cairo::ffi as cairo_ffi;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};

use crate::core::app_types::{PREVIEW_TEXT_PADDING_X, TEXT_SCROLLBAR_CLEARANCE};
use crate::theme::fonts::{FONT_SCALE_H1, FONT_SCALE_H2, FONT_SCALE_H3, FONT_SCALE_TITLE};
use crate::preview::preview_doc::{PREVIEW_DOC_HTML, PREVIEW_DOC_MARKDOWN};
/// PreviewStyle
const STYLE_FONT: c_int = 33;
const STYLE_FAMILY: c_int = 37;
const STYLE_SCALE: c_int = 38;
const STYLE_COLOR: c_int = 39;
const STYLE_HIGHLIGHT: c_int = 40;
const STYLE_PARAGRAPH: c_int = 41;
const STYLE_OUTLINE1: usize = 42;
const STYLE_OUTLINE6: usize = 47;
const STYLE_COUNT: usize = 48;
/// GDK_MEMORY_DEFAULT of gdkmemorytexture.h (little-endian)
#[cfg(target_endian = "little")]
const GDK_MEMORY_DEFAULT: gdk::GdkMemoryFormat = gdk::GDK_MEMORY_B8G8R8A8_PREMULTIPLIED;
#[cfg(target_endian = "big")]
const GDK_MEMORY_DEFAULT: gdk::GdkMemoryFormat = gdk::GDK_MEMORY_A8R8G8B8_PREMULTIPLIED;
/// PaletteRole
const PAL_BG_VIEW: c_int = 2;
const PAL_FG_TEXT: c_int = 18;

/// Tag name of a style (NULL: none, or a style with an argument)
static STYLE_TAGS: [Option<&CStr>; STYLE_COUNT] = [
    None,
    Some(c"pd_title"),
    Some(c"pd_dim"),
    Some(c"pd_section"),
    Some(c"pd_bold"),
    Some(c"pd_italic"),
    Some(c"pd_underline"),
    Some(c"pd_strike"),
    Some(c"pd_header"),
    Some(c"pd_row_alt"),
    Some(c"pd_grid"),
    Some(c"pd_key"),
    Some(c"pd_string"),
    Some(c"pd_number"),
    Some(c"pd_keyword"),
    Some(c"pd_comment"),
    Some(c"pd_added"),
    Some(c"pd_removed"),
    Some(c"pd_hunk"),
    Some(c"pd_file"),
    Some(c"pd_error"),
    Some(c"pd_warning"),
    Some(c"pd_info"),
    Some(c"pd_success"),
    Some(c"pd_link"),
    Some(c"pd_h1"),
    Some(c"pd_h2"),
    Some(c"pd_h3"),
    Some(c"pd_code"),
    Some(c"pd_mono"),
    Some(c"pd_indent"),
    Some(c"pd_indent2"),
    Some(c"pd_indent3"),
    None, // FONT
    Some(c"pd_sup"),
    Some(c"pd_sub"),
    Some(c"pd_table"),
    None, // FAMILY
    None, // SCALE
    None, // COLOR
    None, // HIGHLIGHT
    None, // PARAGRAPH
    Some(c"pd_outline_h1"),
    Some(c"pd_outline_h2"),
    Some(c"pd_outline_h3"),
    Some(c"pd_outline_h4"),
    Some(c"pd_outline_h5"),
    Some(c"pd_outline_h6"),
];

/// Palette colours on the preview background
unsafe fn ensure_tags(buffer: *mut gtk::GtkTextBuffer) {
    let table = gtk::gtk_text_buffer_get_tag_table(buffer);
    if !gtk::gtk_text_tag_table_lookup(table, c"pd_title".as_ptr()).is_null() {
        return;
    }
    let t = |name: &CStr, props: &[(&CStr, crate::markup::html_tags::TagVal)]| {
        tag_make(&from_glib_none(buffer), name, false, props);
    };
    t(c"pd_title", &[(c"weight", I(700)), (c"scale", D(FONT_SCALE_TITLE))]);
    t(c"pd_dim", &[(c"foreground", S(c"@fg_subtle"))]);
    t(c"pd_section", &[(c"weight", I(700))]);
    t(c"pd_bold", &[(c"weight", I(700))]);
    t(c"pd_italic", &[(c"style", I(pango_ffi::PANGO_STYLE_ITALIC))]);
    t(c"pd_underline", &[(c"underline", I(pango_ffi::PANGO_UNDERLINE_SINGLE))]);
    t(c"pd_strike", &[(c"strikethrough", I(1))]);
    t(c"pd_header", &[(c"weight", I(700)), (c"foreground", S(c"@fg_strong"))]);
    t(c"pd_row_alt", &[(c"paragraph-background", S(c"@bg_block"))]);
    t(c"pd_grid", &[(c"foreground", S(c"@rule"))]);
    t(c"pd_key", &[(c"foreground", S(c"@syn_variable"))]);
    t(c"pd_string", &[(c"foreground", S(c"@syn_string"))]);
    t(c"pd_number", &[(c"foreground", S(c"@syn_number"))]);
    t(c"pd_keyword", &[(c"foreground", S(c"@syn_keyword"))]);
    t(c"pd_comment", &[(c"foreground", S(c"@syn_comment"))]);
    t(c"pd_added", &[(c"foreground", S(c"@diff_added_fg")), (c"paragraph-background", S(c"@diff_added_bg"))]);
    t(c"pd_removed", &[(c"foreground", S(c"@diff_removed_fg")), (c"paragraph-background", S(c"@diff_removed_bg"))]);
    t(c"pd_hunk", &[(c"foreground", S(c"@diff_hunk_fg")), (c"paragraph-background", S(c"@diff_hunk_bg"))]);
    t(c"pd_file", &[(c"foreground", S(c"@syn_function")), (c"weight", I(700))]);
    t(c"pd_error", &[(c"foreground", S(c"@error"))]);
    t(c"pd_warning", &[(c"foreground", S(c"@warning"))]);
    t(c"pd_info", &[(c"foreground", S(c"@link"))]);
    t(c"pd_success", &[(c"foreground", S(c"@success"))]);
    t(c"pd_link", &[(c"foreground", S(c"@link")), (c"underline", I(pango_ffi::PANGO_UNDERLINE_SINGLE))]);
    t(c"pd_h1", &[(c"weight", I(700)), (c"scale", D(FONT_SCALE_H1)), (c"pixels-above-lines", I(8)),
                  (c"pixels-below-lines", I(4))]);
    t(c"pd_h2", &[(c"weight", I(700)), (c"scale", D(FONT_SCALE_H2)), (c"pixels-above-lines", I(6)),
                  (c"pixels-below-lines", I(3))]);
    t(c"pd_h3", &[(c"weight", I(700)), (c"scale", D(FONT_SCALE_H3)), (c"pixels-above-lines", I(4)),
                  (c"pixels-below-lines", I(2))]);
    // Outline levels: no look, read by the tagbar (preview_tagbar.rs)
    for name in STYLE_TAGS[STYLE_OUTLINE1..=STYLE_OUTLINE6].iter().flatten() {
        t(name, &[]);
    }
    t(c"pd_code", &[(c"family", S(c"@font_code")), (c"paragraph-background", S(c"@bg_block"))]);
    t(c"pd_mono", &[(c"family", S(c"@font_code"))]);
    // Indents in addition to the view's own left margin (text padding)
    t(c"pd_indent", &[(c"left-margin", I(PREVIEW_TEXT_PADDING_X + 56))]);
    t(c"pd_indent2", &[(c"left-margin", I(PREVIEW_TEXT_PADDING_X + 112))]);
    t(c"pd_indent3", &[(c"left-margin", I(PREVIEW_TEXT_PADDING_X + 168))]);
    t(c"pd_sup", &[(c"rise", I(4 * pango_ffi::PANGO_SCALE)), (c"scale", D(0.75))]);
    t(c"pd_sub", &[(c"rise", I(-2 * pango_ffi::PANGO_SCALE)), (c"scale", D(0.75))]);
    t(c"pd_table", &[(c"family", S(c"@font_code"))]);
    gobject::g_object_set(gtk::gtk_text_tag_table_lookup(table, c"pd_table".as_ptr()).cast(),
                          c"wrap-mode".as_ptr(), gtk::GTK_WRAP_NONE, null::<c_char>());
}

unsafe fn palette_value(role: c_int) -> u32 {
    let mut rgb = 0u32;
    preview_color_parse(palette_color(role).as_ptr(), &mut rgb);
    rgb
}

/// A tag made with properties set as they are (no palette roles: a
/// document's own font names and colours)
unsafe fn plain_tag(buffer: *mut gtk::GtkTextBuffer, name: *const c_char) -> *mut gtk::GtkTextTag {
    gtk::gtk_text_buffer_create_tag(buffer, name, null::<c_char>())
}

/// Tag of a span with an argument (fonts, document colours, paragraph
/// layout), NULL when the argument is malformed. Colours depend on the
/// theme: the view's background is part of their tag name.
unsafe fn arg_tag(buffer: *mut gtk::GtkTextBuffer, style: c_int, arg: *const c_char) -> *mut gtk::GtkTextTag {
    let prefix: &CStr = match style {
        STYLE_FONT => c"pd_font",
        STYLE_FAMILY => c"pd_family",
        STYLE_SCALE => c"pd_scale",
        STYLE_COLOR => c"pd_color",
        STYLE_HIGHLIGHT => c"pd_highlight",
        STYLE_PARAGRAPH => c"pd_para",
        _ => return null_mut(),
    };
    if arg.is_null() {
        return null_mut();
    }
    let bg = palette_color(PAL_BG_VIEW);
    let name = glib::g_strdup_printf(c"%s:%s:%s".as_ptr(), prefix.as_ptr(), arg, bg.as_ptr());
    let table = gtk::gtk_text_buffer_get_tag_table(buffer);
    let mut tag = gtk::gtk_text_tag_table_lookup(table, name);
    if !tag.is_null() {
        glib::g_free(name.cast());
        return tag;
    }
    let mut rgb = 0u32;
    match style {
        STYLE_FONT => {
            tag = plain_tag(buffer, name);
            gobject::g_object_set(tag.cast(), c"font".as_ptr(), arg, null::<c_char>());
        }
        STYLE_FAMILY => {
            tag = plain_tag(buffer, name);
            gobject::g_object_set(tag.cast(), c"family".as_ptr(), arg, null::<c_char>());
        }
        STYLE_SCALE => {
            let scale = glib::g_ascii_strtod(arg, null_mut());
            if scale > 0.2 && scale < 10.0 {
                tag = plain_tag(buffer, name);
                gobject::g_object_set(tag.cast(), c"scale".as_ptr(), scale, null::<c_char>());
            }
        }
        STYLE_COLOR => {
            if preview_color_parse(arg, &mut rgb) != 0 {
                let shown = preview_color_readable(rgb, palette_value(PAL_BG_VIEW), palette_value(PAL_FG_TEXT));
                let color = preview_color_format(shown);
                tag = plain_tag(buffer, name);
                gobject::g_object_set(tag.cast(), c"foreground".as_ptr(), color, null::<c_char>());
                glib::g_free(color.cast());
            }
        }
        STYLE_HIGHLIGHT => {
            if preview_color_parse(arg, &mut rgb) != 0 {
                // The theme's text or background colour, whichever stands out
                let fg = palette_value(PAL_FG_TEXT);
                let bgv = palette_value(PAL_BG_VIEW);
                let back = preview_color_format(rgb);
                let fore = preview_color_format(if preview_color_contrast(rgb, fg) >= preview_color_contrast(rgb, bgv) {
                    fg
                } else {
                    bgv
                });
                tag = plain_tag(buffer, name);
                gobject::g_object_set(tag.cast(), c"background".as_ptr(), back, c"foreground".as_ptr(), fore,
                                      null::<c_char>());
                glib::g_free(back.cast());
                glib::g_free(fore.cast());
            }
        }
        _ => {
            let mut para: PreviewParagraph = std::mem::zeroed();
            if preview_paragraph_parse(arg, &mut para) != 0 {
                const JUSTIFY: [c_int; 4] =
                    [gtk::GTK_JUSTIFY_LEFT, gtk::GTK_JUSTIFY_CENTER, gtk::GTK_JUSTIFY_RIGHT, gtk::GTK_JUSTIFY_FILL];
                tag = plain_tag(buffer, name);
                gobject::g_object_set(tag.cast(), c"justification".as_ptr(), JUSTIFY[para.align as usize & 3],
                                      c"left-margin".as_ptr(), PREVIEW_TEXT_PADDING_X + para.left.max(0),
                                      c"right-margin".as_ptr(),
                                      PREVIEW_TEXT_PADDING_X + TEXT_SCROLLBAR_CLEARANCE + para.right.max(0),
                                      c"indent".as_ptr(), para.indent, c"pixels-above-lines".as_ptr(),
                                      para.above.max(0), c"pixels-below-lines".as_ptr(), para.below.max(0),
                                      null::<c_char>());
            }
        }
    }
    glib::g_free(name.cast());
    tag
}

/// Make the fonts of font files usable by name (once per file)
unsafe fn load_font_files(view: *mut gtk::GtkWidget, files: *const glib::GPtrArray) {
    if files.is_null() {
        return;
    }
    thread_local! {
        static LOADED: std::cell::RefCell<std::collections::HashSet<Vec<u8>>> = Default::default();
    }
    let map = pango_ffi::pango_context_get_font_map(gtk::gtk_widget_get_pango_context(view));
    for i in 0..(*files).len as usize {
        let path = *(*files).pdata.add(i) as *const c_char;
        let key = CStr::from_ptr(path).to_bytes().to_vec();
        if LOADED.with(|l| l.borrow().contains(&key)) {
            continue;
        }
        if add_font_file(map, path, null_mut()) != 0 {
            LOADED.with(|l| l.borrow_mut().insert(key));
        }
    }
}

type AddFontFile = unsafe extern "C" fn(*mut pango_ffi::PangoFontMap, *const c_char,
                                        *mut *mut glib::GError) -> glib::gboolean;

/// pango_font_map_add_font_file, new in Pango 1.56: looked up at run time,
/// so the program still links against an older Pango (the C built it only
/// with PANGO_VERSION_CHECK(1, 56, 0)); without it no font file is loaded
unsafe fn add_font_file(map: *mut pango_ffi::PangoFontMap, path: *const c_char,
                        error: *mut *mut glib::GError) -> glib::gboolean {
    static FUNC: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let f = *FUNC.get_or_init(|| {
        crate::glib::library_symbol(c"libpango-1.0-0.dll", c"pango_font_map_add_font_file") as usize
    });
    if f == 0 {
        return 0;
    }
    let f: AddFontFile = std::mem::transmute(f);
    f(map, path, error)
}

/// Decode an image scaled down to max_width (NULL if it cannot be decoded)
unsafe fn decode_image(data: *mut c_void, max_width: c_int) -> *mut gdk::GdkTexture {
    let mut len = 0usize;
    let bytes = glib::g_bytes_get_data(data.cast(), &mut len) as *const u8;
    let data = if bytes.is_null() { &[][..] } else { std::slice::from_raw_parts(bytes, len) };
    let Some(pix) = pixbuf_from_bytes(data, max_width) else { return null_mut() };
    gtk4::glib::translate::IntoGlibPtr::into_glib_ptr(texture_new_for_pixbuf(&pix))
}

/// Texture of an image drawn as pixels (PreviewImage.width > 0), scaled
/// down to max_width when wider: no decoding, the pixels are GTK's own
/// format
unsafe fn pixels_texture(image: &PreviewImage, max_width: c_int) -> *mut gdk::GdkTexture {
    if max_width <= 0 || image.width <= max_width {
        return gdk::gdk_memory_texture_new(image.width, image.height, GDK_MEMORY_DEFAULT, image.data.cast(),
                                           image.stride as usize)
            .cast();
    }
    let w = max_width;
    let h = 1.max((image.height as f64 * w as f64 / image.width as f64 + 0.5) as c_int);
    let src = cairo_ffi::cairo_image_surface_create_for_data(
        glib::g_bytes_get_data(image.data.cast(), null_mut()) as *mut u8,
        cairo_ffi::FORMAT_A_RGB32,
        image.width,
        image.height,
        image.stride,
    );
    let dst = cairo_ffi::cairo_image_surface_create(cairo_ffi::FORMAT_A_RGB32, w, h);
    let cr = cairo_ffi::cairo_create(dst);
    cairo_ffi::cairo_scale(cr, w as f64 / image.width as f64, h as f64 / image.height as f64);
    cairo_ffi::cairo_set_source_surface(cr, src, 0.0, 0.0);
    cairo_ffi::cairo_pattern_set_filter(cairo_ffi::cairo_get_source(cr), cairo_ffi::FILTER_GOOD);
    cairo_ffi::cairo_paint(cr);
    cairo_ffi::cairo_destroy(cr);
    cairo_ffi::cairo_surface_flush(dst);
    let stride = cairo_ffi::cairo_image_surface_get_stride(dst);
    let bytes = glib::g_bytes_new(cairo_ffi::cairo_image_surface_get_data(dst) as *const c_void,
                                  stride as usize * h as usize);
    let texture = gdk::gdk_memory_texture_new(w, h, GDK_MEMORY_DEFAULT, bytes, stride as usize).cast();
    glib::g_bytes_unref(bytes);
    cairo_ffi::cairo_surface_destroy(dst);
    cairo_ffi::cairo_surface_destroy(src);
    texture
}

unsafe fn array<X>(a: *mut glib::GArray) -> &'static [X] {
    if a.is_null() || (*a).len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts((*a).data as *const X, (*a).len as usize)
    }
}

/// Insert the document; images are never wider than max_image_width (0: no
/// limit)
unsafe fn insert_doc(buffer: *mut gtk::GtkTextBuffer, doc: &PreviewDoc, max_image_width: c_int) {
    ensure_tags(buffer);
    let mut end = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_buffer_get_end_iter(buffer, &mut end);
    let base = gtk::gtk_text_iter_get_offset(&end);
    gtk::gtk_text_buffer_insert(buffer, &mut end, (*doc.text).str, (*doc.text).len as c_int);

    for span in array::<PreviewSpan>(doc.spans.cast()) {
        let mut a = std::mem::zeroed::<gtk::GtkTextIter>();
        let mut b = std::mem::zeroed::<gtk::GtkTextIter>();
        gtk::gtk_text_buffer_get_iter_at_offset(buffer, &mut a, base + span.start);
        gtk::gtk_text_buffer_get_iter_at_offset(buffer, &mut b, base + span.end);
        if !span.arg.is_null() {
            let tag = arg_tag(buffer, span.style, span.arg);
            if !tag.is_null() {
                gtk::gtk_text_buffer_apply_tag(buffer, tag, &a, &b);
            }
        } else if let Some(Some(name)) = STYLE_TAGS.get(span.style as u32 as usize) {
            // A style past the table: none (the C read past its end)
            gtk::gtk_text_buffer_apply_tag_by_name(buffer, name.as_ptr(), &a, &b);
        }
    }

    // Images replace their one-character placeholder: offsets do not move
    for image in array::<PreviewImage>(doc.images.cast()) {
        let mut width = image.max_width;
        if max_image_width > 0 && (width <= 0 || width > max_image_width) {
            width = max_image_width;
        }
        let texture = if image.width > 0 { pixels_texture(image, width) } else { decode_image(image.data, width) };
        if texture.is_null() {
            continue;
        }
        let mut a = std::mem::zeroed::<gtk::GtkTextIter>();
        gtk::gtk_text_buffer_get_iter_at_offset(buffer, &mut a, base + image.offset);
        let mut b = a;
        gtk::gtk_text_iter_forward_char(&mut b);
        gtk::gtk_text_buffer_delete(buffer, &mut a, &mut b);
        gtk::gtk_text_buffer_insert_paintable(buffer, &mut a, texture.cast());
        gobject::g_object_unref(texture.cast());
    }
}

/// Insert a styled-text document at the end of a buffer (no view settings)
///
/// # Safety
/// `buffer` a GtkTextBuffer; doc a PreviewDoc.
pub unsafe extern "C" fn preview_doc_insert(buffer: *mut gtk::GtkTextBuffer, doc: *const PreviewDoc) {
    insert_doc(buffer, &*doc, 0);
}

/// Remember the character at the top of the view, which shows the slides
/// of path: the next preview_doc_show() of them scrolls back to it
///
/// # Safety
/// `view` a GtkTextView; path NULL or a string.
pub unsafe extern "C" fn preview_doc_keep_top(view: *mut gtk::GtkTextView, path: *const c_char) {
    let mut rect = std::mem::zeroed::<gdk::GdkRectangle>();
    let mut top = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_view_get_visible_rect(view, &mut rect);
    gtk::gtk_text_view_get_iter_at_location(view, &mut top, rect.x, rect.y);
    let buffer = gtk::gtk_text_view_get_buffer(view) as *mut gobject::GObject;
    gobject::g_object_set_data_full(buffer, c"kept_top_path".as_ptr(), glib::g_strdup(path).cast(),
                                    Some(glib::g_free));
    gobject::g_object_set_data(buffer, c"kept_top".as_ptr(), gtk::gtk_text_iter_get_offset(&top) as isize as *mut c_void);
}

/// Offset kept by preview_doc_keep_top() for the slides of path, or -1
/// (forgotten)
unsafe fn take_kept_top(buffer: *mut gtk::GtkTextBuffer, doc: &PreviewDoc, path: *const c_char) -> c_int {
    let obj = buffer as *mut gobject::GObject;
    let kept = gobject::g_object_get_data(obj, c"kept_top_path".as_ptr()) as *const c_char;
    let top = if doc.paged != 0 && !kept.is_null() && glib::g_strcmp0(kept, path) == 0 {
        gobject::g_object_get_data(obj, c"kept_top".as_ptr()) as isize as c_int
    } else {
        -1
    };
    gobject::g_object_set_data(obj, c"kept_top_path".as_ptr(), null_mut());
    top
}

/// Show doc in view: path is the previewed file (relative links and
/// images), name and size its name and size
///
/// # Safety
/// `view` a GtkTextView; doc a PreviewDoc; path and name NULL or strings.
pub unsafe extern "C" fn preview_doc_show(view: *mut gtk::GtkTextView, doc: *const PreviewDoc, path: *const c_char,
                                          name: *const c_char, size: i64) {
    let buffer = gtk::gtk_text_view_get_buffer(view);
    let doc = &*doc;
    let kept_top = take_kept_top(buffer, doc, path);
    gobject::g_object_set_data(buffer.cast(), c"minimap_paged".as_ptr(),
                               if doc.paged != 0 { 1 as *mut c_void } else { null_mut() });
    let widget = view as *mut gtk::GtkWidget;
    set_view_text_padding(widget);
    if doc.format == PREVIEW_DOC_HTML {
        set_view_monospace(widget, 0);
        gtk::gtk_text_view_set_wrap_mode(view, gtk::GTK_WRAP_WORD_CHAR);
        ensure_html_tags(&from_glib_none(buffer));
        render_html_to_buffer(&from_glib_none(buffer), Option::as_ref(&*gtk4::glib::translate::from_glib_borrow::<_, Option<gtk4::TextView>>(view)),
                              crate::glib::cstr((*doc.text).str).unwrap_or_default(), crate::glib::cstr(path), false,
                              crate::glib::cstr(name), size);
        return;
    }
    if doc.format == PREVIEW_DOC_MARKDOWN {
        set_view_monospace(widget, 0);
        gtk::gtk_text_view_set_wrap_mode(view, gtk::GTK_WRAP_WORD_CHAR);
        ensure_markdown_tags(&gtk4::glib::translate::from_glib_none(buffer));
        render_markdown_to_buffer(&gtk4::glib::translate::from_glib_none(buffer), Option::as_ref(&*gtk4::glib::translate::from_glib_borrow::<_, Option<gtk4::TextView>>(view)),
                                  crate::glib::cstr((*doc.text).str).unwrap_or_default(), crate::glib::cstr(path), false, crate::glib::cstr(name), size);
        return;
    }
    set_view_monospace(widget, doc.monospace);
    gtk::gtk_text_view_set_wrap_mode(view, if doc.wrap != 0 { gtk::GTK_WRAP_WORD_CHAR } else { gtk::GTK_WRAP_NONE });
    load_font_files(widget, doc.font_files.cast());
    gtk::gtk_text_buffer_set_text(buffer, c"".as_ptr(), 0);
    // Images fit in the view as it is now (slides, document pictures), times
    // the zoom of the slides
    let avail = gtk::gtk_widget_get_width(widget) - 2 * PREVIEW_TEXT_PADDING_X - TEXT_SCROLLBAR_CLEARANCE;
    insert_doc(buffer, doc, if avail >= 160 { (avail as f64 * doc.image_zoom) as c_int } else { 0 });
    let mut it = std::mem::zeroed::<gtk::GtkTextIter>();
    if doc.scroll_to_end != 0 {
        gtk::gtk_text_buffer_get_end_iter(buffer, &mut it);
        gtk::gtk_text_buffer_place_cursor(buffer, &it);
        let mark = gtk::gtk_text_buffer_get_insert(buffer);
        gtk::gtk_text_view_scroll_to_mark(view, mark, 0.0, 1, 0.0, 1.0);
    } else if kept_top >= 0 {
        // The slides drawn at another zoom: the slide that was at the top
        gtk::gtk_text_buffer_get_iter_at_offset(buffer, &mut it, kept_top);
        gtk::gtk_text_buffer_place_cursor(buffer, &it);
        gtk::gtk_text_view_scroll_to_mark(view, gtk::gtk_text_buffer_get_insert(buffer), 0.0, 1, 0.0, 0.0);
    } else {
        // The cursor at the top, where the view is (the path in the preview
        // bar follows it)
        gtk::gtk_text_buffer_get_start_iter(buffer, &mut it);
        gtk::gtk_text_buffer_place_cursor(buffer, &it);
    }
}
