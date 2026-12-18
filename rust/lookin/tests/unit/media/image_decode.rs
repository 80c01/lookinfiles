//! Unit tests of image_decode (rust/lookin/src/media/image_decode.rs): a
//! picture decoded at its size or fitted to a box, zoomed (and again from
//! the kept image), turned upright from its EXIF orientation with its
//! details, a camera RAW's embedded preview, the message for a format with
//! no loader, a cancelled request not answered, two requests sharing one
//! decoding (the last one taking the animation), a rewritten file decoded
//! again, a prefetch, image_decode_whole().

use crate::support::gif_writer::{gif_begin, gif_finish, gif_frame};
use crate::support::{borrowed, cstr, iterate, setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::gdk_pixbuf::ffi as pixbuf;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::media::image_decode::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "image_decode",
    display: false,
    cases: &[("png", png), ("orientation", orientation), ("errors", errors), ("requests", requests)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static DIR: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

fn init() {
    setenv("LANGUAGE", "C");
    DIR.set(tmp_dir("image-decode-XXXXXX"));
}

fn fini() {
    let _ = std::fs::remove_dir_all(DIR.with_borrow(PathBuf::clone));
}

#[repr(C)]
struct Request {
    got: *mut ImageDecoded,
    answered: c_int,
    destroyed: c_int,
}

impl Request {
    fn new() -> Box<Request> {
        Box::new(Request { got: null_mut(), answered: 0, destroyed: 0 })
    }

    fn got(&self) -> &ImageDecoded {
        // SAFETY: the answer, kept until clear()
        unsafe { &*self.got }
    }

    fn clear(&mut self) {
        // SAFETY: NULL or the answer, ours
        unsafe { image_decoded_free(self.got) };
        self.got = null_mut();
        self.answered = 0;
        self.destroyed = 0;
    }
}

unsafe extern "C" fn on_ready(d: *mut ImageDecoded, data: *mut c_void) {
    // SAFETY: the Request of the call
    let rq = unsafe { &mut *(data as *mut Request) };
    rq.got = d;
    rq.answered += 1;
}

unsafe extern "C" fn on_destroy(data: *mut c_void) {
    // SAFETY: the Request of the call
    unsafe { (*(data as *mut Request)).destroyed += 1 };
}

/// rq: written by the callbacks while the loop runs, read through the pointer
fn wait_for(rq: *const Request) {
    let end = Instant::now() + Duration::from_secs(20);
    // SAFETY: a live Request; the volatile reads see the callbacks' writes (same thread)
    let destroyed = || unsafe { std::ptr::read_volatile(std::ptr::addr_of!((*rq).destroyed)) };
    while destroyed() == 0 && Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_micros(500));
        }
    }
    assert_eq!(destroyed(), 1);
}

fn size(raw: bool, zoom: f64, box_w: c_int, box_h: c_int) -> ImageDecodeSize {
    ImageDecodeSize { render_raw: raw as glib::gboolean, zoom, box_w, box_h }
}

fn start(path: &PathBuf, name: &str, size: &ImageDecodeSize, cancellable: *mut gio::GCancellable, rq: &mut Request) {
    let (p, n) = (cstr(path.to_str().unwrap()), cstr(name));
    // SAFETY: C strings, a size, NULL or a cancellable; rq outlives the request (waited for)
    unsafe {
        image_decode_async(p.as_ptr(), n.as_ptr(), size, cancellable, on_ready, (rq as *mut Request).cast(),
                           Some(on_destroy))
    };
}

fn decode(path: &PathBuf, size: ImageDecodeSize, rq: &mut Request) {
    let name = path.file_name().unwrap().to_str().unwrap().to_owned();
    start(path, &name, &size, null_mut(), rq);
    wait_for(&*rq);
    assert_eq!(rq.answered, 1);
    assert!(!rq.got.is_null());
}

fn write_file(name: &str, data: &[u8]) -> PathBuf {
    let path = DIR.with_borrow(|d| d.join(name));
    std::fs::write(&path, data).unwrap();
    path
}

/// w x h, left half red, right half blue
fn halves(w: c_int, h: c_int) -> *mut pixbuf::GdkPixbuf {
    // SAFETY: a new pixbuf, its pixels written within its rows
    unsafe {
        let pix = pixbuf::gdk_pixbuf_new(pixbuf::GDK_COLORSPACE_RGB, 0, 8, w, h);
        let rs = pixbuf::gdk_pixbuf_get_rowstride(pix) as usize;
        let px = pixbuf::gdk_pixbuf_get_pixels(pix);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let p = px.add(y * rs + x * 3);
                let left = (x as c_int) < w / 2;
                *p = if left { 255 } else { 0 };
                *p.add(1) = 0;
                *p.add(2) = if left { 0 } else { 255 };
            }
        }
        pix
    }
}

fn saved(pix: *mut pixbuf::GdkPixbuf, ty: &str) -> Vec<u8> {
    let t = cstr(ty);
    let mut buf: *mut u8 = null_mut();
    let mut len: usize = 0;
    // SAFETY: a live pixbuf; the buffer copied then freed
    unsafe {
        assert!(pixbuf::gdk_pixbuf_save_to_buffer(pix, &mut buf, &mut len, t.as_ptr(), null_mut(), null::<c_char>()) != 0);
        let v = std::slice::from_raw_parts(buf, len).to_vec();
        glib::g_free(buf.cast());
        v
    }
}

fn put16(a: &mut Vec<u8>, v: u32) {
    a.extend_from_slice(&[v as u8, (v >> 8) as u8]);
}

fn put32(a: &mut Vec<u8>, v: u32) {
    a.extend_from_slice(&[v as u8, (v >> 8) as u8, (v >> 16) as u8, (v >> 24) as u8]);
}

/// A little-endian TIFF: make "Canon", orientation, and the offset and
/// length of a JPEG appended after it (jpeg_len 0: none)
fn tiff(orientation: u32, jpeg_len: usize) -> Vec<u8> {
    let mut a = b"II*\0".to_vec();
    put32(&mut a, 8);
    let n = if jpeg_len > 0 { 4 } else { 2 };
    let data_at = 8 + 2 + n * 12 + 4;
    put16(&mut a, n);
    put16(&mut a, 0x010F); // make
    put16(&mut a, 2);
    put32(&mut a, 6);
    put32(&mut a, data_at);
    put16(&mut a, 0x0112); // orientation
    put16(&mut a, 3);
    put32(&mut a, 1);
    put16(&mut a, orientation);
    put16(&mut a, 0);
    if jpeg_len > 0 {
        put16(&mut a, 0x0201);
        put16(&mut a, 4);
        put32(&mut a, 1);
        put32(&mut a, data_at + 6);
        put16(&mut a, 0x0202);
        put16(&mut a, 4);
        put32(&mut a, 1);
        put32(&mut a, jpeg_len as u32);
    }
    put32(&mut a, 0);
    a.extend_from_slice(b"Canon\0");
    a
}

/// The pixel at x, y of a texture: 'r', 'b' or '?'
fn color_at(t: *mut gdk::GdkTexture, x: usize, y: usize) -> char {
    // SAFETY: a live texture, downloaded into a buffer of its size
    unsafe {
        let w = gdk::gdk_texture_get_width(t) as usize;
        let mut px = vec![0u8; w * gdk::gdk_texture_get_height(t) as usize * 4];
        gdk::gdk_texture_download(t, px.as_mut_ptr(), w * 4);
        let p = &px[(y * w + x) * 4..]; // BGRA
        if p[2] > 200 && p[0] < 60 {
            'r'
        } else if p[0] > 200 && p[2] < 60 {
            'b'
        } else {
            '?'
        }
    }
}

fn tex_w(t: *mut gdk::GdkTexture) -> c_int {
    // SAFETY: a live texture
    unsafe { gdk::gdk_texture_get_width(t) }
}

fn unref<T>(p: *mut T) {
    // SAFETY: a reference of the test's
    unsafe { gobject::g_object_unref(p.cast()) }
}

fn whole(path: &PathBuf) -> *mut gdk::GdkTexture {
    let p = cstr(path.to_str().unwrap());
    // SAFETY: a C string
    unsafe { image_decode_whole(p.as_ptr()) }
}

fn png() {
    let mut pix = halves(40, 20);
    let a = saved(pix, "png");
    let path = write_file("a.png", &a);
    let mut rq = Request::new();
    // Smaller than the box: as it is
    decode(&path, size(false, 1.0, 800, 600), &mut rq);
    assert!(rq.got().error_msg.is_null());
    // SAFETY: the answer's strings
    assert_eq!(unsafe { borrowed(rq.got().fmt_upper) }, Some("PNG"));
    assert_eq!(rq.got().orig_w, 40);
    assert_eq!(rq.got().target_w, 40);
    assert_eq!(rq.got().is_fitted, 0);
    assert!(rq.got().details.is_null());
    assert_eq!(tex_w(rq.got().texture), 40);
    assert_eq!(color_at(rq.got().texture, 2, 2), 'r');
    rq.clear();
    // 400 x 200 in a box of 240 x 170: at most 200 x 50 (the box less 40
    // and 120), so a quarter: 100 x 50
    let big_pix = halves(400, 200);
    let big_png = saved(big_pix, "png");
    let big = write_file("big.png", &big_png);
    decode(&big, size(false, 1.0, 240, 170), &mut rq);
    assert!(rq.got().is_fitted != 0);
    assert_eq!(rq.got().target_w, 100);
    assert_eq!(rq.got().target_h, 50);
    rq.clear();
    // A narrow box (100 and less) is taken as 700 wide: 40 x 20 is as it is
    decode(&path, size(false, 1.0, 60, 150), &mut rq);
    assert_eq!(rq.got().is_fitted, 0);
    rq.clear();
    unref(big_pix);
    // A small box (100 and less): fitted to 700 x 500, so 1:1 here
    decode(&path, size(false, 1.0, 100, 100), &mut rq);
    assert_eq!(rq.got().is_fitted, 0);
    rq.clear();
    // Zoomed twice: decoded whole and kept, then scaled from it
    decode(&path, size(true, 2.0, 60, 150), &mut rq);
    assert_eq!(rq.got().target_w, 80);
    assert_eq!(rq.got().target_h, 40);
    assert_eq!(color_at(rq.got().texture, 70, 5), 'b');
    rq.clear();
    decode(&path, size(true, 0.5, 60, 150), &mut rq);
    assert_eq!(rq.got().target_w, 20);
    rq.clear();
    // Rewritten: blue on the left now, the cache sees the change
    unref(pix);
    pix = halves(40, 20);
    // SAFETY: a live pixbuf
    let flipped = unsafe { pixbuf::gdk_pixbuf_flip(pix, 1) };
    let b = saved(flipped, "png");
    write_file("a.png", &b);
    decode(&path, size(false, 1.0, 800, 600), &mut rq);
    assert_eq!(color_at(rq.got().texture, 2, 2), 'b');
    rq.clear();
    unref(flipped);
    unref(pix);
}

fn orientation() {
    // A JPEG of 40 x 20, red on the left, orientation 6 (turn clockwise):
    // 20 x 40 upright, red on top
    let pix = halves(40, 20);
    let jpeg = saved(pix, "jpeg");
    let t = tiff(6, 0);
    let mut a = jpeg[..2].to_vec();
    a.extend_from_slice(&[0xFF, 0xE1, ((t.len() + 8) >> 8) as u8, (t.len() + 8) as u8]);
    a.extend_from_slice(b"Exif\0\0");
    a.extend_from_slice(&t);
    a.extend_from_slice(&jpeg[2..]);
    let path = write_file("o.jpg", &a);
    let mut rq = Request::new();
    decode(&path, size(false, 1.0, 800, 600), &mut rq);
    // SAFETY: the answer's strings
    unsafe {
        assert_eq!(borrowed(rq.got().fmt_upper), Some("JPEG"));
    }
    assert_eq!(rq.got().orig_w, 20);
    assert_eq!(rq.got().orig_h, 40);
    assert_eq!(tex_w(rq.got().texture), 20);
    assert_eq!(color_at(rq.got().texture, 10, 3), 'r');
    assert_eq!(color_at(rq.got().texture, 10, 36), 'b');
    assert!(!rq.got().details.is_null());
    // SAFETY: a NULL-terminated vector with a first string
    assert!(unsafe { borrowed(*rq.got().details) }.unwrap().contains("Canon"));
    rq.clear();
    // Fitted to the upright size: a box of 50 x 141 gives at most 700 x 21
    // (a narrow box is taken as 700 wide), so 20 x 40 times 21/40: 11 x 21
    decode(&path, size(false, 1.0, 50, 141), &mut rq);
    assert!(rq.got().is_fitted != 0);
    assert_eq!(rq.got().target_w, 11);
    assert_eq!(rq.got().target_h, 21);
    rq.clear();
    let mut w = whole(&path);
    assert_eq!(tex_w(w), 20);
    assert_eq!(color_at(w, 10, 3), 'r');
    unref(w);

    // A camera RAW: its embedded preview, turned upright
    let mut raw = tiff(6, jpeg.len());
    raw.extend_from_slice(&jpeg);
    let raw_path = write_file("r.cr2", &raw);
    decode(&raw_path, size(false, 1.0, 800, 600), &mut rq);
    // SAFETY: the answer's strings
    assert_eq!(unsafe { borrowed(rq.got().fmt_upper) }, Some("CR2 RAW (embedded preview)"));
    assert_eq!(rq.got().orig_w, 20);
    assert_eq!(color_at(rq.got().texture, 10, 3), 'r');
    rq.clear();
    w = whole(&raw_path);
    // SAFETY: a live texture
    assert_eq!(unsafe { gdk::gdk_texture_get_height(w) }, 40);
    unref(w);
    unref(pix);
}

fn errors() {
    let mut avif = [0u8; 32];
    avif[..12].copy_from_slice(&[0, 0, 0, 0x1c, b'f', b't', b'y', b'p', b'a', b'v', b'i', b'f']);
    let path = write_file("x.avif", &avif);
    let mut rq = Request::new();
    decode(&path, size(false, 1.0, 800, 600), &mut rq);
    // SAFETY: the answer's strings
    assert_eq!(unsafe { borrowed(rq.got().error_msg) },
               Some("[ x.avif: no image loader for AVIF is installed (package libavif-gdk-pixbuf) ]"));
    assert!(rq.got().texture.is_null());
    rq.clear();
    let path = write_file("t.png", b"plain text");
    decode(&path, size(false, 1.0, 800, 600), &mut rq);
    // SAFETY: as above
    assert_eq!(unsafe { borrowed(rq.got().error_msg) }, Some("[ Cannot decode image: t.png ]"));
    rq.clear();
    assert!(whole(&path).is_null());
}

fn requests() {
    // An animated GIF: two requests share the decoding, the last one takes
    // the animation; a cancelled one is not answered
    let mut gif = gif_begin(6, 4, 0);
    for k in 0..2u8 {
        let idx = [1 + k; 24];
        gif_frame(&mut gif, 0, 0, 6, 4, &idx, 0, -1, 2);
    }
    let path = write_file("a.gif", &gif_finish(gif));
    let sz = size(false, 1.0, 800, 600);
    let (mut first, mut second, mut cancelled) = (Request::new(), Request::new(), Request::new());
    // SAFETY: a new cancellable, released below
    let cancellable = unsafe {
        let c = gio::g_cancellable_new();
        gio::g_cancellable_cancel(c);
        c
    };
    start(&path, "a.gif", &sz, null_mut(), &mut first);
    start(&path, "a.gif", &sz, cancellable, &mut cancelled);
    start(&path, "a.gif", &sz, null_mut(), &mut second);
    wait_for(&*first);
    wait_for(&*second);
    wait_for(&*cancelled);
    assert_eq!(cancelled.answered, 0);
    assert!(first.got().animation.is_null());
    assert!(!second.got().animation.is_null());
    // SAFETY: the answer's strings
    assert_eq!(unsafe { borrowed(first.got().fmt_upper) }, Some("GIF"));
    first.clear();
    second.clear();
    cancelled.clear();
    unref(cancellable);

    // A prefetch, then the same image asked for
    let pix = halves(30, 10);
    let a = saved(pix, "png");
    let png = write_file("b.png", &a);
    let png_c = cstr(png.to_str().unwrap());
    let paths = [png_c.as_ptr(), null()];
    // SAFETY: a NULL-terminated array of C strings, a size
    unsafe { image_decode_prefetch(paths.as_ptr(), &sz) };
    decode(&png, size(false, 1.0, 800, 600), &mut first);
    assert_eq!(first.got().target_w, 30);
    first.clear();
    // SAFETY: NULL, a size
    unsafe { image_decode_prefetch(null(), &sz) };
    unref(pix);
}
