//! ppt_reader: PowerPoint 97-2003 streams built in memory (records,
//! drawings, text styles, persist directory) read as slides.

use crate::support::garray::{ptr_item, ptr_len};
use crate::support::ole_builder::{ob_put32, OleBuilder};
use crate::support::slide::{Slide, SlideDeck, SlideParagraph, SlideRun, SlideShape, SLIDE_ANCHOR_MIDDLE, SLIDE_GEOM_ELLIPSE, SLIDE_NO_COLOR};
use crate::support::{borrowed, Suite};
use glib::ffi::{g_bytes_get_data, g_bytes_unref, g_error_free, GError};
use crate::support::ole_builder::{ole_free as ole_reader_free, ole_new_from_bytes as ole_reader_new_from_bytes};
use lookin::office::ppt_reader::ppt_reader_read;
use lookin::office::slide_render::slide_deck_free;
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "ppt_reader",
    display: false,
    cases: &[("persist_master", persist_master), ("shapes", shapes), ("text_styles", text_styles), ("errors", errors)],
    ..Suite::BASE
};

use lookin::office::slide_render::SLIDE_ALIGN_RIGHT;

/// A stream of records being written (the C's GByteArray, with the marks
/// of the open drawing, a static there)
#[derive(Default)]
struct Rec {
    a: Vec<u8>,
    drawing_marks: [usize; 3],
}

impl Rec {
    fn len(&self) -> usize {
        self.a.len()
    }

    fn a16(&mut self, v: u32) {
        self.a.extend_from_slice(&(v as u16).to_le_bytes());
    }

    fn a32(&mut self, v: u32) {
        self.a.extend_from_slice(&v.to_le_bytes());
    }

    /// Opens a record; close() sets its length
    fn open_rec(&mut self, verinst: u32, kind: u32) -> usize {
        self.a16(verinst);
        self.a16(kind);
        self.a32(0);
        self.a.len()
    }

    fn close_rec(&mut self, body: usize) {
        let len = (self.a.len() - body) as u32;
        ob_put32(&mut self.a[body - 4..], len);
    }

    fn atom(&mut self, verinst: u32, kind: u32, data: &[u8]) {
        let b = self.open_rec(verinst, kind);
        self.a.extend_from_slice(data);
        self.close_rec(b);
    }

    fn atom32(&mut self, kind: u32, v: u32) {
        self.atom(0, kind, &v.to_le_bytes());
    }

    /// TextHeaderAtom and UTF-16 text
    fn text(&mut self, kind: u32, chars: &[u16]) {
        self.atom32(0x0F9F, kind);
        let b = self.open_rec(0, 0x0FA0);
        for &c in chars {
            self.a16(c as u32);
        }
        self.close_rec(b);
    }

    fn text_utf8(&mut self, kind: u32, utf8: &str) {
        let w: Vec<u16> = utf8.encode_utf16().collect();
        self.text(kind, &w);
    }

    /// ClientAnchor (top, left, right, bottom) in master units
    fn client_anchor(&mut self, l: i32, t: i32, r: i32, b: i32) {
        let at = self.open_rec(0, 0xF010);
        self.a32(t as u32);
        self.a32(l as u32);
        self.a32(r as u32);
        self.a32(b as u32);
        self.close_rec(at);
    }

    fn child_anchor(&mut self, l: i32, t: i32, r: i32, b: i32) {
        let at = self.open_rec(0, 0xF00F);
        self.a32(l as u32);
        self.a32(t as u32);
        self.a32(r as u32);
        self.a32(b as u32);
        self.close_rec(at);
    }

    fn fsp(&mut self, kind: u32, flags: u32) {
        let b = self.open_rec(2 | (kind << 4), 0xF00A);
        self.a32(1);
        self.a32(flags);
        self.close_rec(b);
    }

    /// OPT with n (id, value) pairs
    fn opt(&mut self, pairs: &[u32]) {
        let n = (pairs.len() / 2) as u32;
        let b = self.open_rec(3 | (n << 4), 0xF00B);
        for p in pairs.chunks(2) {
            self.a16(p[0]);
            self.a32(p[1]);
        }
        self.close_rec(b);
    }

    /// A drawing (PPDrawing > DG > SpgrContainer) to fill; finish with end_drawing()
    fn begin_drawing(&mut self) {
        self.drawing_marks[0] = self.open_rec(0xF, 0x040C);
        self.drawing_marks[1] = self.open_rec(0xF, 0xF002);
        self.drawing_marks[2] = self.open_rec(0xF, 0xF003);
    }

    fn end_drawing(&mut self) {
        for i in (0..3).rev() {
            self.close_rec(self.drawing_marks[i]);
        }
    }

    /// A shape with a text box
    fn text_shape(&mut self, kind: u32, utf8: &str, l: i32, t: i32, placeholder: bool) {
        let sp = self.open_rec(0xF, 0xF004);
        self.fsp(202, 0);
        self.client_anchor(l, t, l + 800, t + 400);
        if placeholder {
            let cd = self.open_rec(0xF, 0xF011);
            self.atom(0, 0x0BC3, &[0u8; 8]);
            self.close_rec(cd);
        }
        let tb = self.open_rec(0xF, 0xF00D);
        self.text_utf8(kind, utf8);
        self.close_rec(tb);
        self.close_rec(sp);
    }
}

/// A deck, freed with it
struct Deck(*mut SlideDeck);

impl Drop for Deck {
    fn drop(&mut self) {
        // SAFETY: a deck of ours, freed once (NULL allowed)
        unsafe { slide_deck_free(self.0.cast()) };
    }
}

impl Deck {
    fn get(&self) -> &SlideDeck {
        // SAFETY: a live deck of the header's layout
        unsafe { &*self.0 }
    }
    fn slide(&self, i: usize) -> &Slide {
        // SAFETY: the deck's slides
        unsafe { ptr_item(self.get().slides, i) }
    }
}

fn read_deck(stream: &[u8], current_user: Option<&[u8]>, pictures: Option<&[u8]>, encrypted: Option<&mut c_int>, error: &mut *mut GError) -> Deck {
    let mut ob = OleBuilder::new();
    ob.add("PowerPoint Document", stream);
    if let Some(cu) = current_user {
        ob.add("Current User", cu);
    }
    if let Some(p) = pictures {
        ob.add("Pictures", p);
    }
    let file = ob.finish();
    // SAFETY: a GBytes of ours (the reader keeps its own reference); NULL or
    // outputs of ours; the deck handed over; the reader and bytes freed
    unsafe {
        let ole = ole_reader_new_from_bytes(file.cast(), null_mut());
        assert!(!ole.is_null());
        let deck = ppt_reader_read(ole, encrypted.map_or(null_mut(), |e| e), (error as *mut *mut GError).cast());
        ole_reader_free(ole);
        g_bytes_unref(file);
        Deck(deck.cast())
    }
}

fn para_of(s: &SlideShape, i: usize) -> &SlideParagraph {
    // SAFETY: the shape's paragraphs
    unsafe { ptr_item(s.paragraphs, i) }
}

fn run_of(s: &SlideShape, para: usize, run: usize) -> &SlideRun {
    // SAFETY: the paragraph's runs
    unsafe { ptr_item(para_of(s, para).runs, run) }
}

fn shape_of(s: &Slide, i: usize) -> &SlideShape {
    // SAFETY: the slide's shapes
    unsafe { ptr_item(s.shapes, i) }
}

fn n_shapes(s: &Slide) -> usize {
    // SAFETY: the slide's shapes
    unsafe { ptr_len(s.shapes) }
}

fn st<'a>(p: *const c_char) -> Option<&'a str> {
    // SAFETY: NULL or a string of a live deck
    unsafe { borrowed(p) }
}

fn persist_master() {
    let mut s = Rec::default();
    // Document: size, font, title style, slide list (ids 7 then 3)
    let doc = s.open_rec(0xF, 0x03E8);
    let mut da = [0u8; 8];
    ob_put32(&mut da, 4000);
    ob_put32(&mut da[4..], 3000);
    s.atom(1, 0x03E9, &da);
    let env = s.open_rec(0xF, 0x03F2);
    let fc = s.open_rec(0xF, 0x07D5);
    let fe = s.open_rec(0, 0x0FB7);
    let georgia = b"Georgia";
    for k in 0..32 {
        s.a16(if k < 7 { georgia[k] as u32 } else { 0 });
    }
    s.a32(0);
    s.close_rec(fe);
    s.close_rec(fc);
    // Title: right aligned, 60 pt (the centred title follows it)
    let ms = s.open_rec(0, 0x0FA3);
    s.a16(1);
    s.a32(0x800);
    s.a16(2);
    s.a32(0x20000);
    s.a16(60);
    s.close_rec(ms);
    s.close_rec(env);
    let list = s.open_rec(0xF, 0x0FF0);
    let mut persist = [0u8; 20];
    persist[0] = 7;
    s.atom(0, 0x03F3, &persist);
    s.text_utf8(6, "First");
    persist[0] = 3;
    s.atom(0, 0x03F3, &persist);
    s.close_rec(list);
    s.close_rec(doc);
    // Main master: scheme, background (scheme colour 2), an object and a
    // placeholder prompt
    let mm = s.open_rec(0xF, 0x03F8);
    let cs = s.open_rec(0x10, 0x07F0);
    for i in 0..8u32 {
        s.a32((0x10 * i) | ((0x20 * i) << 8) | ((0x30 * i) << 16));
    }
    s.close_rec(cs);
    s.begin_drawing();
    let sp = s.open_rec(0xF, 0xF004);
    s.fsp(1, 0);
    s.client_anchor(0, 0, 80, 80);
    s.close_rec(sp);
    s.text_shape(0, "Click to add title", 0, 0, true);
    let sp = s.open_rec(0xF, 0xF004);
    s.fsp(1, 0x400);
    const BG: [u32; 2] = [0x0181, 0x08000002];
    s.opt(&BG);
    s.close_rec(sp);
    s.end_drawing();
    s.close_rec(mm);
    // Slide of id 3: master objects, its own text
    let x_at = s.len();
    let sx = s.open_rec(0xF, 0x03EE);
    let mut sa = [0u8; 24];
    sa[20] = 0x01;
    s.atom(2, 0x03EF, &sa);
    s.begin_drawing();
    s.text_shape(4, "Second\x0bline", 800, 800, false);
    s.end_drawing();
    s.close_rec(sx);
    // Slide of id 7: no master objects, no drawing
    let y_at = s.len();
    let sy = s.open_rec(0xF, 0x03EE);
    sa[20] = 0;
    s.atom(2, 0x03EF, &sa);
    s.close_rec(sy);
    // Persist directory, then the user edit "Current User" names
    let dir = s.len();
    let pd = s.open_rec(0, 0x1772);
    s.a32(3 | (1 << 20));
    s.a32(x_at as u32);
    s.a32(7 | (1 << 20));
    s.a32(y_at as u32);
    s.close_rec(pd);
    let edit = s.len();
    let ue = s.open_rec(0, 0x0FF5);
    s.a32(0);
    s.a32(0);
    s.a32(0);
    s.a32(dir as u32);
    s.close_rec(ue);
    let mut cu = [0u8; 20];
    ob_put32(&mut cu[16..], edit as u32);
    let stream = s.a;

    let mut err = null_mut();
    let mut enc: c_int = 1;
    let deck = read_deck(&stream, Some(&cu), None, Some(&mut enc), &mut err);
    assert!(err.is_null());
    assert!(enc == 0);
    assert_eq!(deck.get().width, 500.0);
    assert_eq!(deck.get().height, 375.0);
    assert_eq!(st(deck.get().font), Some("Georgia"));
    // SAFETY: the deck's slides
    assert_eq!(unsafe { ptr_len(deck.get().slides) }, 2);
    // In the slide list's order, not the stream's
    let first = deck.slide(0);
    assert_eq!(st(first.title), Some("First"));
    assert_eq!(first.background, 0x204060); // the master's, scheme colour 2
    assert_eq!(n_shapes(first), 1); // the default title box
    let title = shape_of(first, 0);
    assert_eq!(run_of(title, 0, 0).size, 60.0);
    assert_eq!(para_of(title, 0).align, SLIDE_ALIGN_RIGHT);
    assert_eq!(st(run_of(title, 0, 0).font), Some("Georgia"));
    let second = deck.slide(1);
    assert_eq!(n_shapes(second), 2); // the master's object, not its prompt
    // SAFETY: the shape's paragraphs
    assert_eq!(unsafe { ptr_len(shape_of(second, 0).paragraphs) }, 0);
    assert_eq!(st(second.title), Some("Second"));
    assert_eq!(st(run_of(shape_of(second, 1), 0, 0).text), Some("Second\nline"));
    drop(deck);

    // Without "Current User": the slides in stream order
    let deck = read_deck(&stream, None, None, None, &mut err);
    assert!(err.is_null());
    assert_eq!(st(deck.slide(0).title), Some("Second"));
}

fn shapes() {
    let mut s = Rec::default();
    // Document: the BStore of one picture at offset 0
    let doc = s.open_rec(0xF, 0x03E8);
    let g = s.open_rec(0xF, 0x040B);
    let dgg = s.open_rec(0xF, 0xF000);
    let bs = s.open_rec(0x1F, 0xF001);
    s.atom(2, 0xF007, &[0u8; 36]);
    s.close_rec(bs);
    s.close_rec(dgg);
    s.close_rec(g);
    s.close_rec(doc);
    let sl = s.open_rec(0xF, 0x03EE);
    s.begin_drawing();
    // A group mapping its child space 0..100 onto 100 pt from (100, 100)
    let grp = s.open_rec(0xF, 0xF003);
    let sp = s.open_rec(0xF, 0xF004);
    let fg = s.open_rec(1, 0xF009);
    s.a32(0);
    s.a32(0);
    s.a32(100);
    s.a32(100);
    s.close_rec(fg);
    s.fsp(0, 0x05);
    s.client_anchor(800, 800, 1600, 1600);
    s.close_rec(sp);
    let sp = s.open_rec(0xF, 0xF004);
    s.fsp(3, 0x40);
    const ROT: [u32; 2] = [0x0004, 90 << 16];
    s.opt(&ROT);
    s.child_anchor(10, 20, 60, 70);
    s.close_rec(sp);
    s.close_rec(grp);
    // A LibreOffice text box: its default style not drawn
    let sp = s.open_rec(0xF, 0xF004);
    s.fsp(202, 0);
    const LO: [u32; 10] = [0x0181, 0x00CF9F72, 0x01C0, 0x00A46534, 0x0081, 12700, 0x0087, 4, 0x0085, 2];
    s.opt(&LO);
    s.client_anchor(0, 0, 80, 80);
    s.close_rec(sp);
    // A picture
    let sp = s.open_rec(0xF, 0xF004);
    s.fsp(75, 0);
    const PIC: [u32; 2] = [0x0104, 1];
    s.opt(&PIC);
    s.client_anchor(0, 0, 80, 80);
    s.close_rec(sp);
    // Deleted, unanchored
    let sp = s.open_rec(0xF, 0xF004);
    s.fsp(1, 0x08);
    s.client_anchor(0, 0, 80, 80);
    s.close_rec(sp);
    let sp = s.open_rec(0xF, 0xF004);
    s.fsp(1, 0);
    s.close_rec(sp);
    s.end_drawing();
    s.close_rec(sl);
    // Notes: "*" (the slide number field) left out
    let nt = s.open_rec(0xF, 0x03F0);
    s.begin_drawing();
    s.text_shape(2, "*", 0, 0, false);
    s.text_shape(2, "Speak up", 0, 400, false);
    s.end_drawing();
    s.close_rec(nt);
    let stream = s.a;
    // A DIB of 8 bits (a 256-colour palette)
    let mut p = Rec::default();
    let blip = p.open_rec(0, 0xF01F);
    p.a.extend_from_slice(&[b'u'; 17]);
    let mut dib = [0u8; 48];
    dib[0] = 40;
    dib[14] = 8;
    p.a.extend_from_slice(&dib);
    p.close_rec(blip);
    let pictures = p.a;

    let mut err = null_mut();
    let deck = read_deck(&stream, None, Some(&pictures), None, &mut err);
    assert!(err.is_null());
    let slide = deck.slide(0);
    assert_eq!(n_shapes(slide), 3);
    let e = shape_of(slide, 0);
    assert_eq!(e.geometry, SLIDE_GEOM_ELLIPSE);
    assert_eq!(e.x, 110.0);
    assert_eq!(e.y, 120.0);
    assert_eq!(e.w, 50.0);
    assert_eq!(e.rotation, 90.0);
    assert!(e.flip_h != 0 && e.flip_v == 0);
    assert_eq!(e.fill, 0xFFFFFF); // an autoshape's defaults
    assert_eq!(e.line, 0);
    assert_eq!(e.line_width, 0.75);
    let lo = shape_of(slide, 1);
    assert_eq!(lo.fill, SLIDE_NO_COLOR);
    assert_eq!(lo.line, SLIDE_NO_COLOR);
    assert_eq!(lo.inset_left, 1.0);
    assert_eq!(lo.anchor, SLIDE_ANCHOR_MIDDLE);
    assert!(lo.no_wrap != 0);
    let pic = shape_of(slide, 2);
    assert!(!pic.picture.is_null());
    let mut n = 0usize;
    // SAFETY: the picture's GBytes, n bytes
    let bmp = unsafe { std::slice::from_raw_parts(g_bytes_get_data(pic.picture, &mut n) as *const u8, n) };
    assert_eq!(n, 14 + 48);
    assert!(bmp[0] == b'B' && bmp[1] == b'M');
    assert_eq!(bmp[2] as u32 | (bmp[3] as u32) << 8, 62);
    assert_eq!(bmp[10] as u32 | (bmp[11] as u32) << 8, 14 + 40 + 4 * 256);
    assert_eq!(st(slide.notes), Some("Speak up"));
}

fn text_styles() {
    let mut s = Rec::default();
    let sl = s.open_rec(0xF, 0x03EE);
    s.begin_drawing();
    let sp = s.open_rec(0xF, 0xF004);
    s.fsp(202, 0);
    s.client_anchor(0, 0, 800, 800);
    let tb = s.open_rec(0xF, 0xF00D);
    const CHARS: [u16; 12] = [b'O' as u16, b'n' as u16, b'e' as u16, b'\r' as u16, b'T' as u16, b'w' as u16, b'o' as u16, 0x0B, b'x' as u16, 0xFFFD, 0x01, b'\r' as u16];
    s.text(1, &CHARS);
    let stl = s.open_rec(0, 0x0FA1);
    // Paragraphs: "One" with a green "-" bullet, the rest at level 1
    s.a32(4);
    s.a16(0);
    s.a32(0x01 | 0x04 | 0x20 | 0x80);
    s.a16(0x05);
    s.a16(b'-' as u32);
    s.a32(0xFE00FF00);
    s.a32(1000);
    s.a16(1);
    s.a32(0);
    // Characters: "On" bold at 30 pt, then red
    s.a32(2);
    s.a32(0x01 | 0x20000);
    s.a16(1);
    s.a16(30);
    s.a32(100);
    s.a32(0x40000);
    s.a32(0xFE0000FF);
    s.close_rec(stl);
    s.close_rec(tb);
    s.close_rec(sp);
    s.end_drawing();
    s.close_rec(sl);
    let stream = s.a;

    let mut err = null_mut();
    let deck = read_deck(&stream, None, None, None, &mut err);
    assert!(err.is_null());
    let slide = deck.slide(0);
    assert_eq!(st(slide.title), Some("One"));
    let bx = shape_of(slide, 0);
    // SAFETY: the shape's paragraphs
    assert_eq!(unsafe { ptr_len(bx.paragraphs) }, 2); // not the empty one after the last CR
    let p0 = para_of(bx, 0);
    assert_eq!(st(p0.bullet), Some("-"));
    assert_eq!(p0.bullet_color, 0x00FF00);
    assert_eq!(p0.left, 27.0);
    assert_eq!(p0.indent, -27.0);
    // SAFETY: the paragraph's runs
    assert_eq!(unsafe { ptr_len(p0.runs) }, 2);
    assert_eq!(st(run_of(bx, 0, 0).text), Some("On"));
    assert!(run_of(bx, 0, 0).bold != 0);
    assert_eq!(run_of(bx, 0, 0).size, 30.0);
    assert_eq!(run_of(bx, 0, 1).color, 0xFF0000);
    assert_eq!(run_of(bx, 0, 1).size, 32.0);
    let p1 = para_of(bx, 1);
    assert_eq!(st(p1.bullet), Some("\u{2022}"));
    assert_eq!(p1.left, 54.0);
    assert_eq!(st(run_of(bx, 1, 0).text), Some("Two\nx"));
    assert_eq!(run_of(bx, 1, 0).size, 28.0);
}

/// g_assert_error(err, G_IO_ERROR, code), then the error cleared
fn take_error(err: &mut *mut GError, code: c_int) {
    assert!(!err.is_null());
    // SAFETY: the error of ours, freed once
    unsafe {
        assert_eq!((**err).domain, gio::ffi::g_io_error_quark());
        assert_eq!((**err).code, code);
        g_error_free(*err);
    }
    *err = null_mut();
}

fn errors() {
    let mut s = Rec::default();
    let doc = s.open_rec(0xF, 0x03E8);
    s.atom(0, 0x2F14, b"");
    s.close_rec(doc);
    let stream = s.a;
    let mut err = null_mut();
    let mut enc: c_int = 0;
    assert!(read_deck(&stream, None, None, Some(&mut enc), &mut err).0.is_null());
    assert!(enc != 0);
    take_error(&mut err, gio::ffi::G_IO_ERROR_PERMISSION_DENIED);

    assert!(read_deck(b"abc", None, None, Some(&mut enc), &mut err).0.is_null());
    assert!(enc == 0);
    take_error(&mut err, gio::ffi::G_IO_ERROR_INVALID_DATA);
}
