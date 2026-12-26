//! Display of PreviewDocs in the preview text view
//! (preview/preview_doc_view.rs): styled text with its tags and images,
//! or the HTML / Markdown renderers for those formats; the font
//! (monospace or not) and wrapping the document asks for.

use crate::core::app_types::{PREVIEW_TEXT_PADDING_X, TEXT_SCROLLBAR_CLEARANCE};
use crate::gtk_glue::{clear_rust_data, rust_data, set_data_ptr, set_rust_data, take_rust_data};
use crate::markup::html::render_html_to_buffer;
use crate::markup::html_tags::{
    ensure_html_tags, tag_make,
    TagVal::{D, I, S},
};
use crate::markup::markdown::{ensure_markdown_tags, render_markdown_to_buffer};
use crate::media::image_utils::{pixbuf_from_bytes, texture_new_for_pixbuf};
use crate::preview::preview_doc::{
    color_contrast, color_format, color_parse, color_readable, paragraph_parse, PreviewDoc, PreviewImage,
};
use crate::preview::preview_doc::{PREVIEW_DOC_HTML, PREVIEW_DOC_MARKDOWN};
use crate::theme::fonts::{FONT_SCALE_H1, FONT_SCALE_H2, FONT_SCALE_H3, FONT_SCALE_TITLE};
use crate::theme::palette::palette_color;
use crate::theme::text_style::{view_monospace, view_text_padding};
use gtk4::glib::translate::{ToGlibPtr, ToGlibPtrMut};
use gtk4::pango::ffi as pango_ffi;
use gtk4::prelude::*;
use gtk4::{cairo, gdk};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::rc::Rc;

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
const GDK_MEMORY_DEFAULT: gdk::MemoryFormat = gdk::MemoryFormat::B8g8r8a8Premultiplied;
#[cfg(target_endian = "big")]
const GDK_MEMORY_DEFAULT: gdk::MemoryFormat = gdk::MemoryFormat::A8r8g8b8Premultiplied;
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
fn ensure_tags(buffer: &gtk4::TextBuffer) {
    if buffer.tag_table().lookup("pd_title").is_some() {
        return;
    }
    let t = |name: &CStr, props: &[(&CStr, crate::markup::html_tags::TagVal)]| tag_make(buffer, name, false, props);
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
    t(
        c"pd_h1",
        &[
            (c"weight", I(700)),
            (c"scale", D(FONT_SCALE_H1)),
            (c"pixels-above-lines", I(8)),
            (c"pixels-below-lines", I(4)),
        ],
    );
    t(
        c"pd_h2",
        &[
            (c"weight", I(700)),
            (c"scale", D(FONT_SCALE_H2)),
            (c"pixels-above-lines", I(6)),
            (c"pixels-below-lines", I(3)),
        ],
    );
    t(
        c"pd_h3",
        &[
            (c"weight", I(700)),
            (c"scale", D(FONT_SCALE_H3)),
            (c"pixels-above-lines", I(4)),
            (c"pixels-below-lines", I(2)),
        ],
    );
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
    let table = t(c"pd_table", &[(c"family", S(c"@font_code"))]);
    table.set_wrap_mode(gtk4::WrapMode::None);
}

fn palette_value(role: c_int) -> u32 {
    color_parse(palette_color(role).to_bytes()).unwrap_or(0)
}

/// A tag made with properties set as they are (no palette roles: a
/// document's own font names and colours)
fn plain_tag(buffer: &gtk4::TextBuffer, name: &str) -> gtk4::TextTag {
    let tag = gtk4::TextTag::new(Some(name));
    buffer.tag_table().add(&tag);
    tag
}

/// Tag of a span with an argument (fonts, document colours, paragraph
/// layout), None when the argument is malformed. Colours depend on the
/// theme: the view's background is part of their tag name.
fn arg_tag(buffer: &gtk4::TextBuffer, style: c_int, arg: &[u8]) -> Option<gtk4::TextTag> {
    let prefix = match style {
        STYLE_FONT => "pd_font",
        STYLE_FAMILY => "pd_family",
        STYLE_SCALE => "pd_scale",
        STYLE_COLOR => "pd_color",
        STYLE_HIGHLIGHT => "pd_highlight",
        STYLE_PARAGRAPH => "pd_para",
        _ => return None,
    };
    let text = String::from_utf8_lossy(arg);
    let bg = palette_color(PAL_BG_VIEW);
    let name = format!("{prefix}:{text}:{}", bg.to_str().unwrap_or_default());
    if let Some(tag) = buffer.tag_table().lookup(&name) {
        return Some(tag);
    }
    match style {
        STYLE_FONT => {
            let tag = plain_tag(buffer, &name);
            tag.set_font(Some(&text));
            Some(tag)
        }
        STYLE_FAMILY => {
            let tag = plain_tag(buffer, &name);
            tag.set_family(Some(&text));
            Some(tag)
        }
        STYLE_SCALE => {
            let scale = crate::glib::ascii_strtod(arg).0;
            (scale > 0.2 && scale < 10.0).then(|| {
                let tag = plain_tag(buffer, &name);
                tag.set_scale(scale);
                tag
            })
        }
        STYLE_COLOR => color_parse(arg).map(|rgb| {
            let shown = color_readable(rgb, palette_value(PAL_BG_VIEW), palette_value(PAL_FG_TEXT));
            let tag = plain_tag(buffer, &name);
            tag.set_foreground(Some(&color_format(shown)));
            tag
        }),
        STYLE_HIGHLIGHT => color_parse(arg).map(|rgb| {
            // The theme's text or background colour, whichever stands out
            let fg = palette_value(PAL_FG_TEXT);
            let bgv = palette_value(PAL_BG_VIEW);
            let fore = if color_contrast(rgb, fg) >= color_contrast(rgb, bgv) { fg } else { bgv };
            let tag = plain_tag(buffer, &name);
            tag.set_background(Some(&color_format(rgb)));
            tag.set_foreground(Some(&color_format(fore)));
            tag
        }),
        _ => paragraph_parse(arg).map(|para| {
            const JUSTIFY: [gtk4::Justification; 4] = [
                gtk4::Justification::Left,
                gtk4::Justification::Center,
                gtk4::Justification::Right,
                gtk4::Justification::Fill,
            ];
            let tag = plain_tag(buffer, &name);
            tag.set_justification(JUSTIFY[para.align as usize & 3]);
            tag.set_left_margin(PREVIEW_TEXT_PADDING_X + para.left.max(0));
            tag.set_right_margin(PREVIEW_TEXT_PADDING_X + TEXT_SCROLLBAR_CLEARANCE + para.right.max(0));
            tag.set_indent(para.indent);
            tag.set_pixels_above_lines(para.above.max(0));
            tag.set_pixels_below_lines(para.below.max(0));
            tag
        }),
    }
}

/// Make the fonts of font files usable by name (once per file)
fn load_font_files(view: &gtk4::TextView, files: &[Vec<u8>]) {
    if files.is_empty() {
        return;
    }
    thread_local! {
        static LOADED: RefCell<std::collections::HashSet<Vec<u8>>> = Default::default();
    }
    let Some(map) = view.pango_context().font_map() else {
        return;
    };
    for path in files {
        if LOADED.with(|l| l.borrow().contains(path)) {
            continue;
        }
        if add_font_file(&map, path) {
            LOADED.with(|l| l.borrow_mut().insert(path.clone()));
        }
    }
}

type AddFontFile = unsafe extern "C" fn(
    *mut pango_ffi::PangoFontMap,
    *const c_char,
    *mut *mut gtk4::glib::ffi::GError,
) -> gtk4::glib::ffi::gboolean;

/// pango_font_map_add_font_file, new in Pango 1.56: looked up at run time,
/// so the program still links against an older Pango (the C built it only
/// with PANGO_VERSION_CHECK(1, 56, 0)); without it no font file is loaded
fn add_font_file(map: &gtk4::pango::FontMap, path: &[u8]) -> bool {
    static FUNC: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let f = *FUNC.get_or_init(|| {
        // SAFETY: a symbol looked up by name, NULL when missing
        unsafe { crate::glib::library_symbol(c"libpango-1.0-0.dll", c"pango_font_map_add_font_file") as usize }
    });
    if f == 0 {
        return false;
    }
    let path = crate::glib::cstring(path);
    // SAFETY: the symbol is pango_font_map_add_font_file, of this type; a
    // live font map and a C string; no error asked for
    unsafe {
        let f: AddFontFile = std::mem::transmute(f);
        f(map.to_glib_none().0, path.as_ptr(), std::ptr::null_mut()) != 0
    }
}

/// Decode an image scaled down to max_width (None if it cannot be decoded)
fn decode_image(data: &gtk4::glib::Bytes, max_width: c_int) -> Option<gdk::Texture> {
    pixbuf_from_bytes(data, max_width).map(|pix| texture_new_for_pixbuf(&pix))
}

/// Texture of an image drawn as pixels (PreviewImage.width > 0), scaled
/// down to max_width when wider: no decoding, the pixels are GTK's own
/// format
fn pixels_texture(image: &PreviewImage, max_width: c_int) -> Option<gdk::Texture> {
    if max_width <= 0 || image.width <= max_width {
        return Some(
            gdk::MemoryTexture::new(image.width, image.height, GDK_MEMORY_DEFAULT, &image.data, image.stride as usize)
                .upcast(),
        );
    }
    let w = max_width;
    let h = 1.max((image.height as f64 * w as f64 / image.width as f64 + 0.5) as c_int);
    let src = cairo::ImageSurface::create_for_data(
        image.data.to_vec(),
        cairo::Format::ARgb32,
        image.width,
        image.height,
        image.stride,
    )
    .ok()?;
    let mut dst = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
    {
        let cr = cairo::Context::new(&dst).ok()?;
        cr.scale(w as f64 / image.width as f64, h as f64 / image.height as f64);
        cr.set_source_surface(&src, 0.0, 0.0).ok()?;
        cr.source().set_filter(cairo::Filter::Good);
        cr.paint().ok()?;
    }
    dst.flush();
    let stride = dst.stride();
    let data = dst.data().ok()?;
    let bytes = gtk4::glib::Bytes::from(&data[..stride as usize * h as usize]);
    Some(gdk::MemoryTexture::new(w, h, GDK_MEMORY_DEFAULT, &bytes, stride as usize).upcast())
}

/// Insert the document; images are never wider than max_image_width (0: no
/// limit)
fn insert_doc(buffer: &gtk4::TextBuffer, doc: &PreviewDoc, max_image_width: c_int) {
    ensure_tags(buffer);
    let mut end = buffer.end_iter();
    let base = end.offset();
    buffer.insert(&mut end, &doc.text);

    for span in &doc.spans {
        let a = buffer.iter_at_offset(base + span.start);
        let b = buffer.iter_at_offset(base + span.end);
        if let Some(arg) = &span.arg {
            if let Some(tag) = arg_tag(buffer, span.style, arg) {
                buffer.apply_tag(&tag, &a, &b);
            }
        } else if let Some(Some(name)) = STYLE_TAGS.get(span.style as u32 as usize) {
            // A style past the table: none (the C read past its end)
            buffer.apply_tag_by_name(name.to_str().unwrap_or_default(), &a, &b);
        }
    }

    // Images replace their one-character placeholder: offsets do not move
    for image in &doc.images {
        let mut width = image.max_width;
        if max_image_width > 0 && (width <= 0 || width > max_image_width) {
            width = max_image_width;
        }
        let texture = if image.width > 0 { pixels_texture(image, width) } else { decode_image(&image.data, width) };
        let Some(texture) = texture else {
            continue;
        };
        let mut a = buffer.iter_at_offset(base + image.offset);
        let mut b = a;
        b.forward_char();
        buffer.delete(&mut a, &mut b);
        buffer.insert_paintable(&mut a, &texture);
    }
}

/// Insert a styled-text document at the end of a buffer (no view settings)
pub fn preview_doc_insert(buffer: &gtk4::TextBuffer, doc: &PreviewDoc) {
    insert_doc(buffer, doc, 0);
}

/// Remember the character at the top of the view, which shows the slides
/// of path: the next preview_doc_show() of them scrolls back to it
pub fn preview_doc_keep_top(view: &gtk4::TextView, path: Option<&[u8]>) {
    let rect = view.visible_rect();
    let mut top = view.buffer().start_iter();
    // SAFETY: a live view and an iterator to fill (the nearest character
    // even when the point is not over text, which gtk4-rs drops)
    unsafe {
        gtk4::ffi::gtk_text_view_get_iter_at_location(
            view.to_glib_none().0,
            top.to_glib_none_mut().0,
            rect.x(),
            rect.y(),
        );
    }
    let buffer = view.buffer();
    match path {
        Some(path) => preview_doc_set_kept_top(&buffer, path, top.offset()),
        None => clear_rust_data::<_, KeptTop>(&buffer, KEPT_TOP_KEY),
    }
}

/// The character preview_doc_keep_top() keeps on a buffer
struct KeptTop {
    /// The slides shown
    path: Vec<u8>,
    offset: c_int,
}

const KEPT_TOP_KEY: &str = "kept-top";

/// Keep offset on buffer for the next preview_doc_show() of the slides of path
pub fn preview_doc_set_kept_top(buffer: &gtk4::TextBuffer, path: &[u8], offset: c_int) {
    set_rust_data(buffer, KEPT_TOP_KEY, Rc::new(KeptTop { path: path.to_vec(), offset }));
}

/// What preview_doc_keep_top() keeps on buffer (None: nothing)
pub fn preview_doc_kept_top(buffer: &gtk4::TextBuffer) -> Option<(Vec<u8>, c_int)> {
    rust_data::<_, KeptTop>(buffer, KEPT_TOP_KEY).map(|k| (k.path.clone(), k.offset))
}

/// Offset kept by preview_doc_keep_top() for the slides of path, or -1
/// (forgotten)
fn take_kept_top(buffer: &gtk4::TextBuffer, doc: &PreviewDoc, path: Option<&[u8]>) -> c_int {
    take_rust_data::<_, KeptTop>(buffer, KEPT_TOP_KEY)
        .filter(|k| doc.paged && Some(k.path.as_slice()) == path)
        .map_or(-1, |k| k.offset)
}

/// Show doc in view: path is the previewed file (relative links and
/// images), name and size its name and size
pub fn preview_doc_show(view: &gtk4::TextView, doc: &PreviewDoc, path: Option<&[u8]>, name: Option<&[u8]>, size: i64) {
    let buffer = view.buffer();
    let kept_top = take_kept_top(&buffer, doc, path);
    set_data_ptr(&buffer, c"minimap_paged", if doc.paged { 1 as *mut c_void } else { std::ptr::null_mut() });
    view_text_padding(view);
    if doc.format == PREVIEW_DOC_HTML || doc.format == PREVIEW_DOC_MARKDOWN {
        view_monospace(view, false);
        view.set_wrap_mode(gtk4::WrapMode::WordChar);
        if doc.format == PREVIEW_DOC_HTML {
            ensure_html_tags(&buffer);
            render_html_to_buffer(&buffer, Some(view), doc.text.as_bytes(), path, false, name, size);
        } else {
            ensure_markdown_tags(&buffer);
            render_markdown_to_buffer(&buffer, Some(view), doc.text.as_bytes(), path, false, name, size);
        }
        return;
    }
    view_monospace(view, doc.monospace);
    view.set_wrap_mode(if doc.wrap { gtk4::WrapMode::WordChar } else { gtk4::WrapMode::None });
    load_font_files(view, &doc.font_files);
    buffer.set_text("");
    // Images fit in the view as it is now (slides, document pictures), times
    // the zoom of the slides
    let avail = view.width() - 2 * PREVIEW_TEXT_PADDING_X - TEXT_SCROLLBAR_CLEARANCE;
    insert_doc(&buffer, doc, if avail >= 160 { (avail as f64 * doc.image_zoom) as c_int } else { 0 });
    if doc.scroll_to_end {
        buffer.place_cursor(&buffer.end_iter());
        view.scroll_to_mark(&buffer.get_insert(), 0.0, true, 0.0, 1.0);
    } else if kept_top >= 0 {
        // The slides drawn at another zoom: the slide that was at the top
        buffer.place_cursor(&buffer.iter_at_offset(kept_top));
        view.scroll_to_mark(&buffer.get_insert(), 0.0, true, 0.0, 0.0);
    } else {
        // The cursor at the top, where the view is (the path in the preview
        // bar follows it)
        buffer.place_cursor(&buffer.start_iter());
    }
}
