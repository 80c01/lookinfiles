//! slide_render: the model, slides drawn as pictures, deck previews.

use crate::support::preview_doc::Doc;
use crate::support::slide::{
    shape_text, text, Slide, SlideDeck, SlideParagraph, SlideShape, SlideTable, SLIDE_ANCHOR_BOTTOM, SLIDE_GEOM_ELLIPSE,
    SLIDE_NO_COLOR,
};
use crate::support::Suite;
use gtk4::gdk_pixbuf::{Colorspace, Pixbuf, PixbufLoader};
use gtk4::prelude::PixbufLoaderExt;
use lookin::office::slide_render::{slide_deck_preview, slide_render_pixels, slide_render_png};
use lookin::preview::preview_doc::PreviewImage;
use std::ffi::c_int;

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

use lookin::preview::preview_doc::PREVIEW_DOC_IMAGE_ZOOM_MAX;
/// PREVIEW_DOC_IMAGE_CHAR of preview/preview_doc.rs
const PREVIEW_DOC_IMAGE_CHAR: &str = "\u{FFFC}";

/// Paragraph of one run of text
fn paragraph(text: &[u8], size: Option<f64>, color: Option<u32>) -> SlideParagraph {
    let mut p = SlideParagraph::new();
    let r = p.add_run(text);
    if let Some(size) = size {
        r.size = size;
    }
    if let Some(color) = color {
        r.color = color;
    }
    p
}

fn render_png(deck: &SlideDeck, slide: &Slide, width: c_int) -> Vec<u8> {
    slide_render_png(deck, slide, width).expect("a PNG")
}

/// Colour of a pixel of a PNG
fn pixel(png: &[u8], x: c_int, y: c_int, width: Option<&mut c_int>) -> u32 {
    let loader = PixbufLoader::new();
    loader.write(png).expect("PNG data");
    loader.close().expect("a whole PNG");
    let pix = loader.pixbuf().expect("a picture");
    if let Some(w) = width {
        *w = pix.width();
    }
    let bytes = pix.read_pixel_bytes();
    let at = (y * pix.rowstride() + x * pix.n_channels()) as usize;
    ((bytes[at] as u32) << 16) | ((bytes[at + 1] as u32) << 8) | bytes[at + 2] as u32
}

fn shape_box(x: f64, y: f64, w: f64, h: f64, fill: u32) -> SlideShape {
    let mut s = SlideShape::new();
    s.x = x;
    s.y = y;
    s.w = w;
    s.h = h;
    s.fill = fill;
    s
}

fn draw() {
    let mut deck = SlideDeck::new(720.0, 405.0);
    let mut slide = Slide::new();
    slide.background = 0x102030;
    slide.shapes.push(shape_box(0.0, 0.0, 360.0, 405.0, 0xC00000));
    let mut round = shape_box(400.0, 50.0, 200.0, 100.0, 0x00A000);
    round.geometry = SLIDE_GEOM_ELLIPSE;
    slide.shapes.push(round);
    let mut text_box = shape_box(400.0, 250.0, 300.0, 100.0, SLIDE_NO_COLOR);
    let mut p = paragraph(b"Hello", Some(40.0), Some(0xFFFFFF));
    p.bullet = Some("\u{2022}".as_bytes().to_vec());
    p.indent = -20.0;
    p.left = 20.0;
    text_box.paragraphs.push(p);
    assert_eq!(shape_text(&text_box), "Hello");
    slide.shapes.push(text_box);
    deck.slides.push(slide);
    let slide = &deck.slides[0];

    let png = render_png(&deck, slide, 720);
    let mut width = 0;
    assert_eq!(pixel(&png, 100, 100, Some(&mut width)), 0xC00000);
    assert_eq!(width, 720);
    assert_eq!(pixel(&png, 500, 100, None), 0x00A000); // ellipse centre
    assert_eq!(pixel(&png, 402, 52, None), 0x102030); // outside the ellipse
    assert_eq!(pixel(&png, 700, 380, None), 0x102030);
    // Half the size: the same picture scaled
    let png = render_png(&deck, slide, 360);
    assert_eq!(pixel(&png, 250, 50, Some(&mut width)), 0x00A000);
    assert_eq!(width, 360);
}

/// A PNG w x 1, the first half red, the other green
fn stripes(w: c_int) -> glib::Bytes {
    let pix = Pixbuf::new(Colorspace::Rgb, false, 8, w, 1).expect("a pixbuf");
    for x in 0..w {
        let red = x < w / 2;
        pix.put_pixel(x as u32, 0, if red { 0xFF } else { 0 }, if red { 0 } else { 0xFF }, 0, 0xFF);
    }
    glib::Bytes::from_owned(pix.save_to_bufferv("png", &[]).expect("a PNG"))
}

fn near(a: u32, b: u32) -> bool {
    (0..24).step_by(8).all(|shift| {
        let d = ((a >> shift) & 0xFF) as i32 - ((b >> shift) & 0xFF) as i32;
        (-2..=2).contains(&d)
    })
}

fn effects() {
    let mut deck = SlideDeck::new(100.0, 100.0);
    let mut slide = Slide::new();
    // Half transparent fill
    let mut glass = shape_box(0.0, 0.0, 20.0, 20.0, 0xFF0000);
    glass.fill_opacity = 0.5;
    slide.shapes.push(glass);
    // Shadow below and right of the shape
    let mut raised = shape_box(30.0, 0.0, 20.0, 20.0, 0x000000);
    raised.shadow = 0x0000FF;
    raised.shadow_dx = 5.0;
    raised.shadow_dy = 5.0;
    raised.shadow_opacity = 1.0;
    slide.shapes.push(raised);
    // Repeated picture, and a picture clipped to an ellipse
    let mut tiles = shape_box(0.0, 40.0, 60.0, 10.0, SLIDE_NO_COLOR);
    tiles.picture = Some(stripes(4));
    tiles.picture_tile_w = 20.0;
    tiles.picture_tile_h = 10.0;
    slide.shapes.push(tiles);
    let mut oval = shape_box(70.0, 30.0, 30.0, 30.0, SLIDE_NO_COLOR);
    oval.picture = Some(stripes(2));
    oval.geometry = SLIDE_GEOM_ELLIPSE;
    slide.shapes.push(oval);
    // Text made smaller to stay in its box
    let mut words = shape_box(0.0, 55.0, 100.0, 28.0, SLIDE_NO_COLOR);
    words.shrink_to_fit = true;
    words.paragraphs.push(paragraph(b"Too many words here", Some(30.0), None));
    slide.shapes.push(words);
    deck.slides.push(slide);

    let png = render_png(&deck, &deck.slides[0], 100);
    assert!(near(pixel(&png, 10, 10, None), 0xFF8080));
    assert_eq!(pixel(&png, 40, 10, None), 0x000000);
    assert_eq!(pixel(&png, 52, 22, None), 0x0000FF);
    assert_eq!(pixel(&png, 3, 45, None), 0xFF0000);
    assert_eq!(pixel(&png, 13, 45, None), 0x00FF00);
    assert_eq!(pixel(&png, 23, 45, None), 0xFF0000);
    assert_eq!(pixel(&png, 71, 31, None), 0xFFFFFF); // outside the ellipse
    for y in 86..100 {
        for x in (0..100).step_by(3) {
            assert_eq!(pixel(&png, x, y, None), 0xFFFFFF, "pixel {x},{y}");
        }
    }
}

fn table() {
    let mut deck = SlideDeck::new(720.0, 405.0);
    let mut slide = Slide::new();
    let mut s = shape_box(100.0, 100.0, 400.0, 100.0, SLIDE_NO_COLOR);
    let mut t = SlideTable::new(2, 2);
    for i in 0..2 {
        t.col_widths[i] = 200.0;
        t.row_heights[i] = 50.0;
    }
    t.cell(0, 0).unwrap().fill = 0x0000C0;
    t.cell(0, 0).unwrap().col_span = 2;
    t.cell(0, 1).unwrap().merged = true;
    t.cell(1, 1).unwrap().paragraphs.push(paragraph(b"cell", None, None));
    s.table = Some(Box::new(t));
    assert_eq!(shape_text(&s), "cell");
    slide.shapes.push(s);
    deck.slides.push(slide);
    let png = render_png(&deck, &deck.slides[0], 720);
    assert_eq!(pixel(&png, 450, 120, None), 0x0000C0); // spanned header
    assert_eq!(pixel(&png, 150, 175, None), 0xFFFFFF);
}

fn deck_preview(deck: &SlideDeck, title: &str, subtitle: Option<&str>, max_drawn: u32, zoom: f64) -> Doc {
    Doc::from_raw(slide_deck_preview(deck, title.as_bytes(), subtitle.map(str::as_bytes), max_drawn, zoom).into_raw())
}

fn images(doc: &Doc) -> &[PreviewImage] {
    // SAFETY: the GArray of PreviewImage the document keeps
    unsafe { crate::support::garray::items(doc.get().images.cast()) }
}

fn preview() {
    let mut deck = SlideDeck::new(0.0, 0.0);
    assert_eq!(deck.width, 720.0);
    for i in 0..3 {
        let mut s = Slide::new();
        s.title = Some(format!("Part\n{}", i + 1).into_bytes());
        if i == 0 {
            s.notes = Some(b"Say hello".to_vec());
        }
        deck.slides.push(s);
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

    let empty = SlideDeck::new(720.0, 540.0);
    let none = deck_preview(&empty, "e", None, 20, 1.0);
    assert!(none.text().contains("(no slides)"));
}

/// Zoomed slides: drawn larger, the same text
fn preview_zoom() {
    let mut deck = SlideDeck::new(720.0, 405.0);
    deck.slides.push(Slide::new());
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
    let deck = SlideDeck::new(-1.0, 300.0);
    assert_eq!(deck.width, 720.0);
    assert_eq!(deck.height, 300.0);
    let slide = Slide::new();
    assert_eq!(slide.background, 0xFFFFFF);
    assert_eq!(slide.background_end, SLIDE_NO_COLOR);
    let mut s = SlideShape::new();
    assert_eq!(s.fill, SLIDE_NO_COLOR);
    assert_eq!(s.line, SLIDE_NO_COLOR);
    assert_eq!(s.shadow, SLIDE_NO_COLOR);
    assert_eq!(s.line_width, 0.75);
    assert_eq!(s.fill_opacity, 1.0);
    assert_eq!(s.inset_left, 7.2);
    assert_eq!(s.inset_top, 3.6);
    assert_eq!(s.font_scale, 1.0);
    let mut p = SlideParagraph::new();
    assert_eq!(p.size, 18.0);
    p.size = 24.0;
    let r = p.add_run(&b"  ab\xffcd"[..6]);
    assert_eq!(text(&r.text), "  ab\u{FFFD}c");
    assert_eq!(r.size, 24.0);
    assert_eq!(text(&p.add_run(b"").text), "");
    p.add_run(b" \t");
    s.paragraphs.push(p);
    s.paragraphs.push(SlideParagraph::new()); // empty: no line
    let mut t = SlideTable::new(2, 3);
    assert_eq!(t.border, 0);
    assert!(t.cell(2, 0).is_none());
    assert!(t.cell(0, 3).is_none());
    assert_eq!(t.cells.len(), 6);
    let last = t.cell(1, 2).unwrap();
    assert!(std::ptr::eq(&*last, &t.cells[5]));
    let last = t.cell(1, 2).unwrap();
    assert_eq!(last.col_span, 1);
    assert_eq!(last.fill, SLIDE_NO_COLOR);
    last.paragraphs.push(paragraph(b"\nlast cell ", None, None));
    s.table = Some(Box::new(t));
    assert_eq!(shape_text(&s), "ab\u{FFFD}c\nlast cell");
}

/// Width from 16 to 4096 pixels, height in proportion, text anchored
fn pixels() {
    let mut deck = SlideDeck::new(100.0, 50.0);
    let mut slide = Slide::new();
    let mut low = shape_box(0.0, 0.0, 100.0, 50.0, SLIDE_NO_COLOR);
    low.anchor = SLIDE_ANCHOR_BOTTOM;
    low.paragraphs.push(paragraph(b"Low", Some(10.0), None));
    slide.shapes.push(low);
    deck.slides.push(slide);
    let slide = &deck.slides[0];
    let px = slide_render_pixels(&deck, slide, 5).unwrap();
    assert_eq!((px.width, px.height), (16, 8));
    let px = slide_render_pixels(&deck, slide, 9000).unwrap();
    assert_eq!((px.width, px.height), (4096, 2048));
    let px = slide_render_pixels(&deck, slide, 200).unwrap();
    let (w, h, stride) = (px.width, px.height, px.stride);
    assert_eq!(h, 100);
    assert!(stride >= 4 * w);
    // Ink only in the lower half
    let (mut upper, mut lower) = (0u32, 0u32);
    let data: &[u8] = &px.data;
    for y in 0..h {
        for x in 0..w {
            let at = (y * stride + 4 * x) as usize;
            let p = u32::from_ne_bytes(data[at..at + 4].try_into().unwrap());
            if (p & 0xFFFFFF) != 0xFFFFFF {
                if y < h / 2 {
                    upper += 1;
                } else {
                    lower += 1;
                }
            }
        }
    }
    assert_eq!(upper, 0);
    assert!(lower > 20);
}
