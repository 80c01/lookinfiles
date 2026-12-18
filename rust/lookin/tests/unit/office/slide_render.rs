//! slide_render: the model, slides drawn as pictures, deck previews.

use crate::support::preview_doc::Doc;
use crate::support::slide::{
    Slide, SlideCell, SlideDeck, SlideParagraph, SlideRun, SlideShape, SlideTable, SLIDE_ANCHOR_BOTTOM, SLIDE_GEOM_ELLIPSE, SLIDE_NO_COLOR,
};
use crate::support::{borrowed, cstr, owned, Suite};
use glib::ffi::{g_bytes_get_data, g_bytes_get_size, g_bytes_new_take, g_bytes_unref, g_ptr_array_add, g_strdup, GBytes};
use gtk4::gdk_pixbuf::ffi as px;
use lookin::office::slide_render::{
    slide_deck_free, slide_deck_new, slide_deck_preview, slide_free, slide_new, slide_paragraph_add_run, slide_paragraph_new,
    slide_render_pixels, slide_render_png, slide_shape_free, slide_shape_new, slide_shape_text, slide_table_cell, slide_table_new,
};
use lookin::preview::preview_doc::PreviewImage;
use std::ffi::{c_char, c_int};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "slide_render",
    display: false,
    cases: &[
        ("model", model),
        ("pixels", pixels),
        ("draw", draw),
        ("effects", effects),
        ("table", table),
        ("preview", preview),
        ("preview_zoom", preview_zoom),
    ],
    ..Suite::BASE
};

/// PREVIEW_DOC_IMAGE_ZOOM_MAX of src/preview/preview_doc.h
const PREVIEW_DOC_IMAGE_ZOOM_MAX: f64 = 3.0;
/// PREVIEW_DOC_IMAGE_CHAR of src/preview/preview_doc.h
const PREVIEW_DOC_IMAGE_CHAR: &str = "\u{FFFC}";

/// A deck, freed with it (g_autoptr(SlideDeck))
struct Deck(*mut SlideDeck);

impl Drop for Deck {
    fn drop(&mut self) {
        // SAFETY: a deck of ours, freed once
        unsafe { slide_deck_free(self.0.cast()) };
    }
}

impl Deck {
    fn new(width: f64, height: f64) -> Deck {
        // SAFETY: plain values; the deck handed over
        Deck(unsafe { slide_deck_new(width, height) }.cast())
    }
    fn get(&self) -> &mut SlideDeck {
        // SAFETY: a live deck of the header's layout, used by one case
        unsafe { &mut *self.0 }
    }
    /// The slide added to the deck (which owns it)
    fn add(&self, slide: *mut Slide) {
        // SAFETY: the deck's slide array takes the slide
        unsafe { g_ptr_array_add(self.get().slides, slide.cast()) };
    }
}

fn new_slide() -> *mut Slide {
    // SAFETY: the slide handed over
    unsafe { slide_new() }.cast()
}

fn new_shape() -> *mut SlideShape {
    // SAFETY: the shape handed over
    unsafe { slide_shape_new() }.cast()
}

fn new_paragraph() -> *mut SlideParagraph {
    // SAFETY: the paragraph handed over
    unsafe { slide_paragraph_new() }.cast()
}

/// Run appended to a paragraph (None: NULL text)
fn add_run<'a>(p: *mut SlideParagraph, text: Option<&[u8]>, len: isize) -> &'a mut SlideRun {
    // A C string of the bytes (they may hold invalid UTF-8)
    let t = text.map(|t| std::ffi::CString::new(t).unwrap());
    // SAFETY: a live paragraph; NULL or a C string; the run the paragraph
    // keeps, of the header's layout
    unsafe { &mut *(slide_paragraph_add_run(p.cast(), t.as_ref().map_or(null(), |t| t.as_ptr()), len) as *mut SlideRun) }
}

fn add_shape(slide: *mut Slide, s: *mut SlideShape) {
    // SAFETY: the slide's shape array takes the shape
    unsafe { g_ptr_array_add((*slide).shapes, s.cast()) };
}

fn add_paragraph(paragraphs: *mut glib::ffi::GPtrArray, p: *mut SlideParagraph) {
    // SAFETY: the array takes the paragraph
    unsafe { g_ptr_array_add(paragraphs, p.cast()) };
}

fn shape_text(s: *const SlideShape) -> Option<String> {
    // SAFETY: a live shape; the text handed over
    unsafe { owned(slide_shape_text(s.cast())) }
}

fn render_png(deck: &Deck, slide: *const Slide, width: c_int) -> *mut GBytes {
    // SAFETY: a live deck and slide; the PNG handed over
    unsafe { slide_render_png(deck.0.cast(), slide.cast(), width) }.cast()
}

/// Colour of a pixel of a PNG
fn pixel(png: *mut GBytes, x: c_int, y: c_int, width: Option<&mut c_int>) -> u32 {
    // SAFETY: a PNG GBytes of ours; a loader of ours, unreffed at the end;
    // the pixel inside the picture
    unsafe {
        let loader = px::gdk_pixbuf_loader_new();
        assert!(px::gdk_pixbuf_loader_write(loader, g_bytes_get_data(png, null_mut()).cast(), g_bytes_get_size(png), null_mut()) != 0);
        assert!(px::gdk_pixbuf_loader_close(loader, null_mut()) != 0);
        let pix = px::gdk_pixbuf_loader_get_pixbuf(loader);
        if let Some(w) = width {
            *w = px::gdk_pixbuf_get_width(pix);
        }
        let p = px::gdk_pixbuf_read_pixels(pix)
            .add((y * px::gdk_pixbuf_get_rowstride(pix) + x * px::gdk_pixbuf_get_n_channels(pix)) as usize);
        let rgb = ((*p as u32) << 16) | ((*p.add(1) as u32) << 8) | *p.add(2) as u32;
        glib::gobject_ffi::g_object_unref(loader.cast());
        rgb
    }
}

fn shape_box<'a>(x: f64, y: f64, w: f64, h: f64, fill: u32) -> (&'a mut SlideShape, *mut SlideShape) {
    let p = new_shape();
    // SAFETY: a new shape of the header's layout
    let s = unsafe { &mut *p };
    s.x = x;
    s.y = y;
    s.w = w;
    s.h = h;
    s.fill = fill;
    (s, p)
}

fn draw() {
    let deck = Deck::new(720.0, 405.0);
    let slide = new_slide();
    // SAFETY: a new slide of the header's layout
    unsafe { (*slide).background = 0x102030 };
    add_shape(slide, shape_box(0.0, 0.0, 360.0, 405.0, 0xC00000).1);
    let (round, rp) = shape_box(400.0, 50.0, 200.0, 100.0, 0x00A000);
    round.geometry = SLIDE_GEOM_ELLIPSE;
    add_shape(slide, rp);
    let (text, tp) = shape_box(400.0, 250.0, 300.0, 100.0, SLIDE_NO_COLOR);
    let p = new_paragraph();
    let r = add_run(p, Some(b"Hello"), -1);
    r.size = 40.0;
    r.color = 0xFFFFFF;
    // SAFETY: a new paragraph of the header's layout; the bullet a copy
    unsafe {
        (*p).bullet = g_strdup(c"\u{2022}".as_ptr());
        (*p).indent = -20.0;
        (*p).left = 20.0;
    }
    add_paragraph(text.paragraphs, p);
    add_shape(slide, tp);
    deck.add(slide);
    assert_eq!(shape_text(tp).as_deref(), Some("Hello"));

    let png = render_png(&deck, slide, 720);
    assert!(!png.is_null());
    let mut width = 0;
    assert_eq!(pixel(png, 100, 100, Some(&mut width)), 0xC00000);
    assert_eq!(width, 720);
    assert_eq!(pixel(png, 500, 100, None), 0x00A000); // ellipse centre
    assert_eq!(pixel(png, 402, 52, None), 0x102030); // outside the ellipse
    assert_eq!(pixel(png, 700, 380, None), 0x102030);
    // SAFETY: the PNG of ours
    unsafe { g_bytes_unref(png) };
    // Half the size: the same picture scaled
    let png = render_png(&deck, slide, 360);
    assert_eq!(pixel(png, 250, 50, Some(&mut width)), 0x00A000);
    assert_eq!(width, 360);
    // SAFETY: the PNG of ours
    unsafe { g_bytes_unref(png) };
}

/// A PNG w x 1, the first half red, the other green
fn stripes(w: c_int) -> *mut GBytes {
    // SAFETY: a new pixbuf of w RGB pixels, saved then unreffed; the buffer
    // handed to the GBytes
    unsafe {
        let pix = px::gdk_pixbuf_new(px::GDK_COLORSPACE_RGB, 0, 8, w, 1);
        let p = px::gdk_pixbuf_get_pixels(pix);
        for x in 0..w as usize {
            *p.add(x * 3) = if (x as c_int) < w / 2 { 0xFF } else { 0 };
            *p.add(x * 3 + 1) = if (x as c_int) < w / 2 { 0 } else { 0xFF };
            *p.add(x * 3 + 2) = 0;
        }
        let mut buf: *mut u8 = null_mut();
        let mut len = 0usize;
        assert!(
            px::gdk_pixbuf_save_to_buffer(pix, (&mut buf as *mut *mut u8).cast(), &mut len, c"png".as_ptr(), null_mut(), null::<c_char>()) != 0
        );
        glib::gobject_ffi::g_object_unref(pix.cast());
        g_bytes_new_take(buf.cast(), len)
    }
}

fn near(a: u32, b: u32) -> bool {
    (0..24).step_by(8).all(|shift| {
        let d = ((a >> shift) & 0xFF) as i32 - ((b >> shift) & 0xFF) as i32;
        (-2..=2).contains(&d)
    })
}

fn effects() {
    let deck = Deck::new(100.0, 100.0);
    let slide = new_slide();
    // Half transparent fill
    let (glass, gp) = shape_box(0.0, 0.0, 20.0, 20.0, 0xFF0000);
    glass.fill_opacity = 0.5;
    add_shape(slide, gp);
    // Shadow below and right of the shape
    let (raised, rp) = shape_box(30.0, 0.0, 20.0, 20.0, 0x000000);
    raised.shadow = 0x0000FF;
    raised.shadow_dx = 5.0;
    raised.shadow_dy = 5.0;
    raised.shadow_opacity = 1.0;
    add_shape(slide, rp);
    // Repeated picture, and a picture clipped to an ellipse
    let (tiles, tp) = shape_box(0.0, 40.0, 60.0, 10.0, SLIDE_NO_COLOR);
    tiles.picture = stripes(4);
    tiles.picture_tile_w = 20.0;
    tiles.picture_tile_h = 10.0;
    add_shape(slide, tp);
    let (oval, op) = shape_box(70.0, 30.0, 30.0, 30.0, SLIDE_NO_COLOR);
    oval.picture = stripes(2);
    oval.geometry = SLIDE_GEOM_ELLIPSE;
    add_shape(slide, op);
    // Text made smaller to stay in its box
    let (text, xp) = shape_box(0.0, 55.0, 100.0, 28.0, SLIDE_NO_COLOR);
    text.shrink_to_fit = 1;
    let p = new_paragraph();
    let r = add_run(p, Some(b"Too many words here"), -1);
    r.size = 30.0;
    add_paragraph(text.paragraphs, p);
    add_shape(slide, xp);
    deck.add(slide);

    let png = render_png(&deck, slide, 100);
    assert!(near(pixel(png, 10, 10, None), 0xFF8080));
    assert_eq!(pixel(png, 40, 10, None), 0x000000);
    assert_eq!(pixel(png, 52, 22, None), 0x0000FF);
    assert_eq!(pixel(png, 3, 45, None), 0xFF0000);
    assert_eq!(pixel(png, 13, 45, None), 0x00FF00);
    assert_eq!(pixel(png, 23, 45, None), 0xFF0000);
    assert_eq!(pixel(png, 71, 31, None), 0xFFFFFF); // outside the ellipse
    for y in 86..100 {
        for x in (0..100).step_by(3) {
            assert_eq!(pixel(png, x, y, None), 0xFFFFFF, "pixel {x},{y}");
        }
    }
    // SAFETY: the PNG of ours
    unsafe { g_bytes_unref(png) };
}

fn cell<'a>(t: *mut SlideTable, row: u32, col: u32) -> Option<&'a mut SlideCell> {
    // SAFETY: a live table; NULL or a cell it keeps, of the header's layout
    unsafe { (slide_table_cell(t.cast(), row, col) as *mut SlideCell).as_mut() }
}

fn table() {
    let deck = Deck::new(720.0, 405.0);
    let slide = new_slide();
    let (s, sp) = shape_box(100.0, 100.0, 400.0, 100.0, SLIDE_NO_COLOR);
    // SAFETY: the table handed to the shape, of the header's layout, its
    // arrays of 2 entries
    unsafe {
        s.table = slide_table_new(2, 2).cast();
        for i in 0..2 {
            *(*s.table).col_widths.add(i) = 200.0;
            *(*s.table).row_heights.add(i) = 50.0;
        }
    }
    cell(s.table, 0, 0).unwrap().fill = 0x0000C0;
    cell(s.table, 0, 0).unwrap().col_span = 2;
    cell(s.table, 0, 1).unwrap().merged = 1;
    let p = new_paragraph();
    add_run(p, Some(b"cell"), -1);
    add_paragraph(cell(s.table, 1, 1).unwrap().paragraphs, p);
    add_shape(slide, sp);
    deck.add(slide);
    assert_eq!(shape_text(sp).as_deref(), Some("cell"));
    let png = render_png(&deck, slide, 720);
    assert_eq!(pixel(png, 450, 120, None), 0x0000C0); // spanned header
    assert_eq!(pixel(png, 150, 175, None), 0xFFFFFF);
    // SAFETY: the PNG of ours
    unsafe { g_bytes_unref(png) };
}

fn deck_preview(deck: &Deck, title: &str, subtitle: Option<&str>, max_drawn: u32, zoom: f64) -> Doc {
    let t = cstr(title);
    let s = subtitle.map(cstr);
    // SAFETY: a live deck; C strings or NULL; the document handed over
    Doc::from_raw(unsafe { slide_deck_preview(deck.0.cast(), t.as_ptr(), s.as_ref().map_or(null(), |s| s.as_ptr()), max_drawn, zoom) })
}

fn images(doc: &Doc) -> &[PreviewImage] {
    // SAFETY: the GArray of PreviewImage the document keeps
    unsafe { crate::support::garray::items(doc.get().images.cast()) }
}

fn preview() {
    let deck = Deck::new(0.0, 0.0);
    assert_eq!(deck.get().width, 720.0);
    for i in 0..3 {
        let s = new_slide();
        // SAFETY: a new slide of the header's layout; copies of C strings
        unsafe {
            (*s).title = g_strdup(cstr(&format!("Part\n{}", i + 1)).as_ptr());
            if i == 0 {
                (*s).notes = g_strdup(c"Say hello".as_ptr());
            }
        }
        deck.add(s);
    }
    let doc = deck_preview(&deck, "talk.pptx", Some("3 slides"), 2, 1.0);
    assert_eq!(images(&doc).len(), 2);
    assert!(doc.text().contains(&format!("Slide 1 · Part 1\n{PREVIEW_DOC_IMAGE_CHAR}\nSay hello\n")));
    assert!(doc.text().contains("The first 2 of 3 slides are drawn"));
    assert!(doc.text().ends_with("Slide 3 · Part 3\n"));
    assert_eq!(doc.get().parts_drawn, 2);
    assert_eq!(doc.get().parts, 3);
    // Load Whole File: every slide drawn
    let all = deck_preview(&deck, "talk.pptx", Some("3 slides"), u32::MAX, 1.0);
    assert_eq!(images(&all).len(), 3);
    assert_eq!(all.get().parts_drawn, all.get().parts);
    assert!(!all.text().contains("slides are drawn"));

    let empty = Deck::new(720.0, 540.0);
    let none = deck_preview(&empty, "e", None, 20, 1.0);
    assert!(none.text().contains("(no slides)"));
}

/// Zoomed slides: drawn larger, the same text
fn preview_zoom() {
    let deck = Deck::new(720.0, 405.0);
    deck.add(new_slide());
    let fitted = deck_preview(&deck, "t", None, 20, 0.0);
    let zoomed = deck_preview(&deck, "t", None, 20, 2.0);
    let capped = deck_preview(&deck, "t", None, 20, 8.0);
    assert_eq!(fitted.get().image_zoom, 1.0);
    assert_eq!(zoomed.get().image_zoom, 2.0);
    assert_eq!(capped.get().image_zoom, PREVIEW_DOC_IMAGE_ZOOM_MAX);
    let w1 = images(&fitted)[0].max_width;
    assert_eq!(images(&zoomed)[0].max_width, 2 * w1);
    assert_eq!(zoomed.text(), fitted.text());
}

/// The fields the constructors set, runs made valid, cells in range, text
fn model() {
    let deck = Deck::new(-1.0, 300.0);
    assert_eq!(deck.get().width, 720.0);
    assert_eq!(deck.get().height, 300.0);
    let slide = new_slide();
    // SAFETY: a new slide of the header's layout, freed after
    unsafe {
        assert_eq!((*slide).background, 0xFFFFFF);
        assert_eq!((*slide).background_end, SLIDE_NO_COLOR);
        slide_free(slide.cast());
    }
    let sp = new_shape();
    // SAFETY: a new shape of the header's layout, freed at the end
    let s = unsafe { &mut *sp };
    assert_eq!(s.fill, SLIDE_NO_COLOR);
    assert_eq!(s.line, SLIDE_NO_COLOR);
    assert_eq!(s.shadow, SLIDE_NO_COLOR);
    assert_eq!(s.line_width, 0.75);
    assert_eq!(s.fill_opacity, 1.0);
    assert_eq!(s.inset_left, 7.2);
    assert_eq!(s.inset_top, 3.6);
    assert_eq!(s.font_scale, 1.0);
    let p = new_paragraph();
    // SAFETY: a new paragraph of the header's layout
    let pr = unsafe { &mut *p };
    assert_eq!(pr.size, 18.0);
    pr.size = 24.0;
    let r = add_run(p, Some(b"  ab\xffcd"), 6);
    // SAFETY: the run's text, a C string
    assert_eq!(unsafe { borrowed(r.text) }, Some("  ab\u{FFFD}c"));
    assert_eq!(r.size, 24.0);
    // SAFETY: as above
    assert_eq!(unsafe { borrowed(add_run(p, None, -1).text) }, Some(""));
    add_run(p, Some(b" \t"), -1);
    add_paragraph(s.paragraphs, p);
    add_paragraph(s.paragraphs, new_paragraph()); // empty: no line
    // SAFETY: the table handed to the shape
    s.table = unsafe { slide_table_new(2, 3) }.cast();
    // SAFETY: a live table of the header's layout
    assert_eq!(unsafe { (*s.table).border }, 0);
    assert!(cell(s.table, 2, 0).is_none());
    assert!(cell(s.table, 0, 3).is_none());
    let last = cell(s.table, 1, 2).unwrap();
    // SAFETY: the table's 6 cells
    assert!(std::ptr::eq(last, unsafe { (*s.table).cells.add(5) }));
    assert_eq!(last.col_span, 1);
    assert_eq!(last.fill, SLIDE_NO_COLOR);
    let q = new_paragraph();
    add_run(q, Some(b"\nlast cell "), -1);
    add_paragraph(last.paragraphs, q);
    assert_eq!(shape_text(sp).as_deref(), Some("ab\u{FFFD}c\nlast cell"));
    // SAFETY: the shape of ours
    unsafe { slide_shape_free(sp.cast()) };
}

/// Width from 16 to 4096 pixels, height in proportion, text anchored
fn pixels() {
    let deck = Deck::new(100.0, 50.0);
    let slide = new_slide();
    let (text, tp) = shape_box(0.0, 0.0, 100.0, 50.0, SLIDE_NO_COLOR);
    text.anchor = SLIDE_ANCHOR_BOTTOM;
    let p = new_paragraph();
    let r = add_run(p, Some(b"Low"), -1);
    r.size = 10.0;
    add_paragraph(text.paragraphs, p);
    add_shape(slide, tp);
    deck.add(slide);
    let (mut w, mut h, mut stride) = (0, 0, 0);
    let render = |width: c_int, w: &mut c_int, h: &mut c_int, stride: &mut c_int| -> *mut GBytes {
        // SAFETY: a live deck and slide; outputs of ours; the pixels handed over
        unsafe { slide_render_pixels(deck.0.cast(), slide.cast(), width, w, h, stride) }.cast()
    };
    let px = render(5, &mut w, &mut h, &mut stride);
    assert_eq!(w, 16);
    assert_eq!(h, 8);
    // SAFETY: the pixels of ours
    unsafe { g_bytes_unref(px) };
    let px = render(9000, &mut w, &mut h, &mut stride);
    assert_eq!(w, 4096);
    assert_eq!(h, 2048);
    // SAFETY: as above
    unsafe { g_bytes_unref(px) };
    let px = render(200, &mut w, &mut h, &mut stride);
    assert_eq!(h, 100);
    assert!(stride >= 4 * w);
    // Ink only in the lower half
    let (mut upper, mut lower) = (0u32, 0u32);
    // SAFETY: h rows of stride bytes, w 32-bit pixels each, aligned as cairo
    // keeps them
    unsafe {
        let data = g_bytes_get_data(px, null_mut()) as *const u8;
        for y in 0..h {
            let row = std::slice::from_raw_parts(data.add((y * stride) as usize) as *const u32, w as usize);
            for &p in row {
                if (p & 0xFFFFFF) != 0xFFFFFF {
                    if y < h / 2 {
                        upper += 1;
                    } else {
                        lower += 1;
                    }
                }
            }
        }
    }
    assert_eq!(upper, 0);
    assert!(lower > 20);
    // SAFETY: as above
    unsafe { g_bytes_unref(px) };
}
