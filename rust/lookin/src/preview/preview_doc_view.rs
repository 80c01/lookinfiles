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
use crate::preview::preview_doc::DocFormat;
use crate::preview::preview_doc::PreviewStyle;
use crate::preview::preview_doc::{
    color_contrast, color_format, color_parse, color_readable, paragraph_parse, PreviewDoc, PreviewImage,
};
use crate::theme::fonts::{FONT_SCALE_H1, FONT_SCALE_H2, FONT_SCALE_H3, FONT_SCALE_TITLE};
use crate::theme::palette::palette_color;
use crate::theme::text_style::{view_monospace, view_text_padding};
use gtk4::glib::translate::{ToGlibPtr, ToGlibPtrMut};
use gtk4::pango::ffi as pango_ffi;
use gtk4::prelude::*;
use gtk4::{cairo, gdk};
use std::cell::RefCell;
use std::ffi::{c_char, c_void};
use std::rc::Rc;

/// GDK_MEMORY_DEFAULT of gdkmemorytexture.h (little-endian)
#[cfg(target_endian = "little")]
const GDK_MEMORY_DEFAULT: gdk::MemoryFormat = gdk::MemoryFormat::B8g8r8a8Premultiplied;
#[cfg(target_endian = "big")]
const GDK_MEMORY_DEFAULT: gdk::MemoryFormat = gdk::MemoryFormat::A8r8g8b8Premultiplied;
/// PaletteRole
const PAL_BG_VIEW: i32 = 2;
const PAL_FG_TEXT: i32 = 18;

/// Tag name of a style (NULL: none, or a style with an argument)
static STYLE_TAGS: [Option<&str>; PreviewStyle::ALL.len()] = [
    None,
    Some("pd_title"),
    Some("pd_dim"),
    Some("pd_section"),
    Some("pd_bold"),
    Some("pd_italic"),
    Some("pd_underline"),
    Some("pd_strike"),
    Some("pd_header"),
    Some("pd_row_alt"),
    Some("pd_grid"),
    Some("pd_key"),
    Some("pd_string"),
    Some("pd_number"),
    Some("pd_keyword"),
    Some("pd_comment"),
    Some("pd_added"),
    Some("pd_removed"),
    Some("pd_hunk"),
    Some("pd_file"),
    Some("pd_error"),
    Some("pd_warning"),
    Some("pd_info"),
    Some("pd_success"),
    Some("pd_link"),
    Some("pd_h1"),
    Some("pd_h2"),
    Some("pd_h3"),
    Some("pd_code"),
    Some("pd_mono"),
    Some("pd_indent"),
    Some("pd_indent2"),
    Some("pd_indent3"),
    None, // FONT
    Some("pd_sup"),
    Some("pd_sub"),
    Some("pd_table"),
    None, // FAMILY
    None, // SCALE
    None, // COLOR
    None, // HIGHLIGHT
    None, // PARAGRAPH
    Some("pd_outline_h1"),
    Some("pd_outline_h2"),
    Some("pd_outline_h3"),
    Some("pd_outline_h4"),
    Some("pd_outline_h5"),
    Some("pd_outline_h6"),
];

/// Palette colours on the preview background
fn ensure_tags(buffer: &gtk4::TextBuffer) {
    if buffer.tag_table().lookup("pd_title").is_some() {
        return;
    }
    let t = |name: &str, props: &[(&str, crate::markup::html_tags::TagVal)]| tag_make(buffer, name, false, props);
    t("pd_title", &[("weight", I(700)), ("scale", D(FONT_SCALE_TITLE))]);
    t("pd_dim", &[("foreground", S("@fg_subtle"))]);
    t("pd_section", &[("weight", I(700))]);
    t("pd_bold", &[("weight", I(700))]);
    t("pd_italic", &[("style", I(pango_ffi::PANGO_STYLE_ITALIC))]);
    t("pd_underline", &[("underline", I(pango_ffi::PANGO_UNDERLINE_SINGLE))]);
    t("pd_strike", &[("strikethrough", I(1))]);
    t("pd_header", &[("weight", I(700)), ("foreground", S("@fg_strong"))]);
    t("pd_row_alt", &[("paragraph-background", S("@bg_block"))]);
    t("pd_grid", &[("foreground", S("@rule"))]);
    t("pd_key", &[("foreground", S("@syn_variable"))]);
    t("pd_string", &[("foreground", S("@syn_string"))]);
    t("pd_number", &[("foreground", S("@syn_number"))]);
    t("pd_keyword", &[("foreground", S("@syn_keyword"))]);
    t("pd_comment", &[("foreground", S("@syn_comment"))]);
    t("pd_added", &[("foreground", S("@diff_added_fg")), ("paragraph-background", S("@diff_added_bg"))]);
    t("pd_removed", &[("foreground", S("@diff_removed_fg")), ("paragraph-background", S("@diff_removed_bg"))]);
    t("pd_hunk", &[("foreground", S("@diff_hunk_fg")), ("paragraph-background", S("@diff_hunk_bg"))]);
    t("pd_file", &[("foreground", S("@syn_function")), ("weight", I(700))]);
    t("pd_error", &[("foreground", S("@error"))]);
    t("pd_warning", &[("foreground", S("@warning"))]);
    t("pd_info", &[("foreground", S("@link"))]);
    t("pd_success", &[("foreground", S("@success"))]);
    t("pd_link", &[("foreground", S("@link")), ("underline", I(pango_ffi::PANGO_UNDERLINE_SINGLE))]);
    t(
        "pd_h1",
        &[("weight", I(700)), ("scale", D(FONT_SCALE_H1)), ("pixels-above-lines", I(8)), ("pixels-below-lines", I(4))],
    );
    t(
        "pd_h2",
        &[("weight", I(700)), ("scale", D(FONT_SCALE_H2)), ("pixels-above-lines", I(6)), ("pixels-below-lines", I(3))],
    );
    t(
        "pd_h3",
        &[("weight", I(700)), ("scale", D(FONT_SCALE_H3)), ("pixels-above-lines", I(4)), ("pixels-below-lines", I(2))],
    );
    // Outline levels: no look, read by the tagbar (preview_tagbar.rs)
    for name in STYLE_TAGS[PreviewStyle::Outline1 as usize..=PreviewStyle::Outline6 as usize].iter().flatten() {
        t(name, &[]);
    }
    t("pd_code", &[("family", S("@font_code")), ("paragraph-background", S("@bg_block"))]);
    t("pd_mono", &[("family", S("@font_code"))]);
    // Indents in addition to the view's own left margin (text padding)
    t("pd_indent", &[("left-margin", I(PREVIEW_TEXT_PADDING_X + 56))]);
    t("pd_indent2", &[("left-margin", I(PREVIEW_TEXT_PADDING_X + 112))]);
    t("pd_indent3", &[("left-margin", I(PREVIEW_TEXT_PADDING_X + 168))]);
    t("pd_sup", &[("rise", I(4 * pango_ffi::PANGO_SCALE)), ("scale", D(0.75))]);
    t("pd_sub", &[("rise", I(-2 * pango_ffi::PANGO_SCALE)), ("scale", D(0.75))]);
    let table = t("pd_table", &[("family", S("@font_code"))]);
    table.set_wrap_mode(gtk4::WrapMode::None);
}

fn palette_value(role: i32) -> u32 {
    color_parse(palette_color(role).as_bytes()).unwrap_or(0)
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
fn arg_tag(buffer: &gtk4::TextBuffer, style: PreviewStyle, arg: &[u8]) -> Option<gtk4::TextTag> {
    let prefix = match style {
        PreviewStyle::Font => "pd_font",
        PreviewStyle::Family => "pd_family",
        PreviewStyle::Scale => "pd_scale",
        PreviewStyle::Color => "pd_color",
        PreviewStyle::Highlight => "pd_highlight",
        PreviewStyle::Paragraph => "pd_para",
        _ => return None,
    };
    let text = String::from_utf8_lossy(arg);
    let bg = palette_color(PAL_BG_VIEW);
    let name = format!("{prefix}:{text}:{}", bg.as_str());
    if let Some(tag) = buffer.tag_table().lookup(&name) {
        return Some(tag);
    }
    match style {
        PreviewStyle::Font => {
            let tag = plain_tag(buffer, &name);
            tag.set_font(Some(&text));
            Some(tag)
        }
        PreviewStyle::Family => {
            let tag = plain_tag(buffer, &name);
            tag.set_family(Some(&text));
            Some(tag)
        }
        PreviewStyle::Scale => {
            let scale = crate::glib::ascii_strtod(arg).0;
            (scale > 0.2 && scale < 10.0).then(|| {
                let tag = plain_tag(buffer, &name);
                tag.set_scale(scale);
                tag
            })
        }
        PreviewStyle::Color => color_parse(arg).map(|rgb| {
            let shown = color_readable(rgb, palette_value(PAL_BG_VIEW), palette_value(PAL_FG_TEXT));
            let tag = plain_tag(buffer, &name);
            tag.set_foreground(Some(&color_format(shown)));
            tag
        }),
        PreviewStyle::Highlight => color_parse(arg).map(|rgb| {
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
/// so the program still links against an older Pango; without it no font file is loaded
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
fn decode_image(data: &gtk4::glib::Bytes, max_width: i32) -> Option<gdk::Texture> {
    pixbuf_from_bytes(data, max_width).map(|pix| texture_new_for_pixbuf(&pix))
}

impl PreviewImage {
    /// Texture of an image drawn as pixels (PreviewImage.width > 0), scaled
    /// down to max_width when wider: no decoding, the pixels are GTK's own
    /// format
    fn pixels_texture(&self, max_width: i32) -> Option<gdk::Texture> {
        if max_width <= 0 || self.width <= max_width {
            return Some(
                gdk::MemoryTexture::new(self.width, self.height, GDK_MEMORY_DEFAULT, &self.data, self.stride as usize)
                    .upcast(),
            );
        }
        let w = max_width;
        let h = 1.max((self.height as f64 * w as f64 / self.width as f64 + 0.5) as i32);
        let src = cairo::ImageSurface::create_for_data(
            self.data.to_vec(),
            cairo::Format::ARgb32,
            self.width,
            self.height,
            self.stride,
        )
        .ok()?;
        let mut dst = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
        {
            let cr = cairo::Context::new(&dst).ok()?;
            cr.scale(w as f64 / self.width as f64, h as f64 / self.height as f64);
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
}

/// Insert the document; images are never wider than max_image_width (0: no
/// limit)
fn insert_doc(buffer: &gtk4::TextBuffer, doc: &PreviewDoc, max_image_width: i32) {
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
        } else if let Some(name) = STYLE_TAGS[span.style as usize] {
            buffer.apply_tag_by_name(name, &a, &b);
        }
    }

    // Images replace their one-character placeholder: offsets do not move
    for image in &doc.images {
        let mut width = image.max_width;
        if max_image_width > 0 && (width <= 0 || width > max_image_width) {
            width = max_image_width;
        }
        let texture = if image.width > 0 { image.pixels_texture(width) } else { decode_image(&image.data, width) };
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
    offset: i32,
}

const KEPT_TOP_KEY: &str = "kept-top";

/// Keep offset on buffer for the next preview_doc_show() of the slides of path
pub fn preview_doc_set_kept_top(buffer: &gtk4::TextBuffer, path: &[u8], offset: i32) {
    set_rust_data(buffer, KEPT_TOP_KEY, Rc::new(KeptTop { path: path.to_vec(), offset }));
}

/// What preview_doc_keep_top() keeps on buffer (None: nothing)
pub fn preview_doc_kept_top(buffer: &gtk4::TextBuffer) -> Option<(Vec<u8>, i32)> {
    rust_data::<_, KeptTop>(buffer, KEPT_TOP_KEY).map(|k| (k.path.clone(), k.offset))
}

/// Offset kept by preview_doc_keep_top() for the slides of path, if any
/// (forgotten)
fn take_kept_top(buffer: &gtk4::TextBuffer, doc: &PreviewDoc, path: Option<&[u8]>) -> Option<i32> {
    take_rust_data::<_, KeptTop>(buffer, KEPT_TOP_KEY)
        .filter(|k| doc.paged && Some(k.path.as_slice()) == path)
        .map(|k| k.offset)
}

/// Show doc in view: path is the previewed file (relative links and
/// images), name and size its name and size
pub fn preview_doc_show(view: &gtk4::TextView, doc: &PreviewDoc, path: Option<&[u8]>, name: Option<&[u8]>, size: i64) {
    let buffer = view.buffer();
    let kept_top = take_kept_top(&buffer, doc, path);
    set_data_ptr(&buffer, c"minimap_paged", if doc.paged { 1 as *mut c_void } else { std::ptr::null_mut() });
    view_text_padding(view);
    if doc.format == DocFormat::Html || doc.format == DocFormat::Markdown {
        view_monospace(view, false);
        view.set_wrap_mode(gtk4::WrapMode::WordChar);
        if doc.format == DocFormat::Html {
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
    insert_doc(&buffer, doc, if avail >= 160 { (avail as f64 * doc.image_zoom) as i32 } else { 0 });
    if doc.scroll_to_end {
        buffer.place_cursor(&buffer.end_iter());
        view.scroll_to_mark(&buffer.get_insert(), 0.0, true, 0.0, 1.0);
    } else if let Some(kept_top) = kept_top {
        // The slides drawn at another zoom: the slide that was at the top
        buffer.place_cursor(&buffer.iter_at_offset(kept_top));
        view.scroll_to_mark(&buffer.get_insert(), 0.0, true, 0.0, 0.0);
    } else {
        // The cursor at the top, where the view is (the path in the preview
        // bar follows it)
        buffer.place_cursor(&buffer.start_iter());
    }
}
