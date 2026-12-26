//! jpeg_decode (C, src/media/jpeg_decode.c, through its binding in capi.rs):
//! progressive JPEGs decoded at the size shown.

use crate::support::{cstr, skip, tmp_dir, Suite};
use crate::support::gui::pixbuf;
use gtk4::gdk_pixbuf::Pixbuf;
use gtk4::glib::translate::{from_glib_full, ToGlibPtr};
use gtk4::prelude::*;
use lookin::capi::jpeg_decode::jpeg_decode_file;
use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const SUITE: Suite = Suite {
    name: "jpeg_decode",
    display: false,
    init: Some(init),
    fini: Some(fini),
    cases: &[
        ("exact_size", exact_size),
        ("not_jpeg", not_jpeg),
        ("baseline", baseline),
        ("truncated", truncated),
        ("cancelled", cancelled),
    ],
};

/// Four quadrants: red, green / blue, white
const QUADRANTS: [[u8; 3]; 4] = [[230, 20, 20], [20, 200, 20], [20, 20, 230], [245, 245, 245]];

static TMP_DIR: OnceLock<PathBuf> = OnceLock::new();

fn init() {
    TMP_DIR.set(tmp_dir("test_jpeg_decode-XXXXXX")).unwrap();
}

fn fini() {
    std::fs::remove_dir(TMP_DIR.get().unwrap()).unwrap();
}

fn tmp() -> &'static Path {
    TMP_DIR.get().unwrap()
}

/// libjpeg (jpeglib.h), its structs as opaque blocks of the library's own
/// size: the version and sizes are asked of the library first (probe())
#[cfg(have_libjpeg)]
mod jpeg {
    use std::cell::RefCell;
    use std::ffi::{c_int, c_void};

    pub type Ptr = *mut c_void;

    extern "C" {
        pub fn jpeg_std_error(err: Ptr) -> Ptr;
        pub fn jpeg_CreateDecompress(cinfo: Ptr, version: c_int, structsize: usize);
        pub fn jpeg_CreateCompress(cinfo: Ptr, version: c_int, structsize: usize);
        pub fn jpeg_stdio_src(cinfo: Ptr, file: *mut libc::FILE);
        pub fn jpeg_stdio_dest(cinfo: Ptr, file: *mut libc::FILE);
        pub fn jpeg_read_header(cinfo: Ptr, require_image: c_int) -> c_int;
        pub fn jpeg_read_coefficients(cinfo: Ptr) -> Ptr;
        pub fn jpeg_copy_critical_parameters(src: Ptr, dst: Ptr);
        pub fn jpeg_simple_progression(cinfo: Ptr);
        pub fn jpeg_write_coefficients(cinfo: Ptr, coefs: Ptr);
        pub fn jpeg_finish_compress(cinfo: Ptr);
        pub fn jpeg_destroy_compress(cinfo: Ptr);
        pub fn jpeg_finish_decompress(cinfo: Ptr) -> c_int;
        pub fn jpeg_destroy_decompress(cinfo: Ptr);
    }

    /// Room for any jpeg_error_mgr and jpeg_(de)compress_struct
    pub const ROOM: usize = 8192 / 8;

    /// struct jpeg_error_mgr: error_exit first, then four other functions,
    /// msg_code, msg_parm (an int[8] first)
    const ERROR_EXIT: usize = 0;
    const MSG_PARM: usize = 5 * size_of::<usize>() + size_of::<c_int>();

    thread_local! {
        static SEEN: RefCell<Vec<c_int>> = const { RefCell::new(Vec::new()) };
    }

    /// The probe's error_exit: the first parameter kept, then back to the
    /// library (jpeg_Create*() go on after their checks)
    unsafe extern "C" fn keep(cinfo: Ptr) {
        // SAFETY: cinfo starts with its err pointer; msg_parm.i[0] is set
        unsafe {
            let err = *(cinfo as *mut *mut u8);
            let i0 = *(err.add(MSG_PARM) as *const c_int);
            SEEN.with_borrow_mut(|s| s.push(i0));
        }
    }

    /// The library's JPEG_LIB_VERSION and the sizes of its decompress and
    /// compress structs, read from the errors it reports for a version 0
    /// and a size 0
    pub fn probe() -> (c_int, usize, usize) {
        let mut sizes = [0usize; 2];
        let mut version = 0;
        for (k, create) in [jpeg_CreateDecompress as unsafe extern "C" fn(Ptr, c_int, usize), jpeg_CreateCompress]
            .into_iter()
            .enumerate()
        {
            let mut err = vec![0u64; ROOM];
            let mut info = vec![0u64; ROOM];
            SEEN.with_borrow_mut(|s| s.clear());
            // SAFETY: blocks larger than the library's structs; the error
            // manager made by jpeg_std_error(), its error_exit replaced
            unsafe {
                let e = jpeg_std_error(err.as_mut_ptr().cast());
                *(e as *mut u8).add(ERROR_EXIT).cast::<unsafe extern "C" fn(Ptr)>() = keep;
                *(info.as_mut_ptr() as *mut Ptr) = e;
                create(info.as_mut_ptr().cast(), 0, 0);
                if k == 0 {
                    jpeg_destroy_decompress(info.as_mut_ptr().cast());
                } else {
                    jpeg_destroy_compress(info.as_mut_ptr().cast());
                }
            }
            let seen = SEEN.with_borrow(|s| s.clone());
            assert_eq!(seen.len(), 2, "libjpeg reports a bad version then a bad size");
            version = seen[0];
            sizes[k] = seen[1] as usize;
            assert!(sizes[k] <= ROOM * 8);
        }
        (version, sizes[0], sizes[1])
    }
}

/// The baseline JPEG at path rewritten as a progressive one (same DCT
/// coefficients, lossless)
fn make_progressive(path: &Path) {
    #[cfg(have_libjpeg)]
    {
        use jpeg::*;
        let (version, dsize, csize) = probe();
        let tmp = PathBuf::from(format!("{}.prog", path.display()));
        let (p, t) = (cstr(path.to_str().unwrap()), cstr(tmp.to_str().unwrap()));
        // SAFETY: the structs as blocks of the library's sizes, each with
        // its error manager (the standard one: an error ends the program,
        // as in C); the files open while used
        unsafe {
            let fin = libc::fopen(p.as_ptr(), c"rb".as_ptr());
            let fout = libc::fopen(t.as_ptr(), c"wb".as_ptr());
            assert!(!fin.is_null());
            assert!(!fout.is_null());
            let mut src = vec![0u64; ROOM];
            let mut dst = vec![0u64; ROOM];
            let mut src_err = vec![0u64; ROOM];
            let mut dst_err = vec![0u64; ROOM];
            let (s, d): (Ptr, Ptr) = (src.as_mut_ptr().cast(), dst.as_mut_ptr().cast());
            *(s as *mut Ptr) = jpeg_std_error(src_err.as_mut_ptr().cast());
            jpeg_CreateDecompress(s, version, dsize);
            jpeg_stdio_src(s, fin);
            jpeg_read_header(s, 1);
            let coefs = jpeg_read_coefficients(s);
            *(d as *mut Ptr) = jpeg_std_error(dst_err.as_mut_ptr().cast());
            jpeg_CreateCompress(d, version, csize);
            jpeg_copy_critical_parameters(s, d);
            jpeg_simple_progression(d);
            jpeg_stdio_dest(d, fout);
            jpeg_write_coefficients(d, coefs);
            jpeg_finish_compress(d);
            jpeg_destroy_compress(d);
            jpeg_finish_decompress(s);
            jpeg_destroy_decompress(s);
            libc::fclose(fin);
            libc::fclose(fout);
        }
        std::fs::rename(&tmp, path).unwrap();
    }
    #[cfg(not(have_libjpeg))]
    let _ = path;
}

/// A JPEG of the four quadrants, progressive unless baseline
fn write_jpeg_as(name: &str, w: i32, h: i32, baseline: bool) -> PathBuf {
    let path = tmp().join(name);
    let pix = pixbuf(w, h, false, 0);
    for (q, [r, g, b]) in QUADRANTS.into_iter().enumerate() {
        let (x, y) = (if q % 2 != 0 { w / 2 } else { 0 }, if q / 2 != 0 { h / 2 } else { 0 });
        let part = pixbuf(w - x, h - y, false, u32::from_be_bytes([r, g, b, 255]));
        part.copy_area(0, 0, w - x, h - y, &pix, x, y);
    }
    pix.savev(&path, "jpeg", &[("quality", "90")]).unwrap();
    if !baseline {
        make_progressive(&path);
    }
    path
}

fn write_jpeg(name: &str, w: i32, h: i32) -> PathBuf {
    write_jpeg_as(name, w, h, false)
}

/// The colour at the middle of quadrant q is close to the one written
fn assert_quadrant(pix: &Pixbuf, q: usize) {
    let (w, h) = (pix.width(), pix.height());
    let x = if q % 2 != 0 { w * 3 / 4 } else { w / 4 };
    let y = if q / 2 != 0 { h * 3 / 4 } else { h / 4 };
    let at = (y * pix.rowstride() + x * 3) as usize;
    let bytes = pix.read_pixel_bytes();
    for i in 0..3 {
        assert!((bytes[at + i] as i32 - QUADRANTS[q][i] as i32).abs() < 24);
    }
}

fn have_decoder() -> bool {
    if cfg!(have_libjpeg) {
        true
    } else {
        skip("built without libjpeg");
        false
    }
}

fn decode(path: &Path, w: c_int, h: c_int, cancellable: Option<&gio::Cancellable>) -> Option<Pixbuf> {
    let p = cstr(path.to_str().unwrap());
    // SAFETY: a C string, NULL or a live cancellable; the pixbuf (or NULL) handed over
    unsafe { from_glib_full(jpeg_decode_file(p.as_ptr(), w, h, cancellable.to_glib_none().0)) }
}

fn exact_size() {
    if !have_decoder() {
        return;
    }
    let path = write_jpeg("quad.jpg", 800, 600);
    // Scaled while decoding (1/8 .. 8/8), then to the exact size; 1:1 too
    let sizes = [(100, 75), (333, 250), (799, 599), (800, 600), (37, 600)];
    for (w, h) in sizes {
        let pix = decode(&path, w, h, None).expect("a picture");
        assert_eq!((pix.width(), pix.height()), (w, h));
        assert!(!pix.has_alpha());
        for q in 0..4 {
            assert_quadrant(&pix, q);
        }
    }
    std::fs::remove_file(&path).unwrap();
}

fn not_jpeg() {
    if !have_decoder() {
        return;
    }
    assert!(decode(&tmp().join("missing.jpg"), 10, 10, None).is_none());

    let text = tmp().join("text.jpg");
    std::fs::write(&text, "not a JPEG at all\n").unwrap();
    assert!(decode(&text, 10, 10, None).is_none());
    std::fs::remove_file(&text).unwrap();

    let path = write_jpeg("size.jpg", 64, 48);
    assert!(decode(&path, 0, 10, None).is_none());
    std::fs::remove_file(&path).unwrap();
}

/// Baseline JPEGs are left to gdk-pixbuf (as fast)
fn baseline() {
    if !have_decoder() {
        return;
    }
    let path = write_jpeg_as("baseline.jpg", 320, 240, true);
    assert!(decode(&path, 160, 120, None).is_none());
    std::fs::remove_file(&path).unwrap();
}

fn truncated() {
    if !have_decoder() {
        return;
    }
    let path = write_jpeg("cut.jpg", 640, 480);
    let data = std::fs::read(&path).unwrap();
    std::fs::write(&path, &data[..data.len() / 2]).unwrap();
    // Decoded as far as it goes: the top half is there
    let pix = decode(&path, 320, 240, None).expect("a picture");
    assert_eq!(pix.width(), 320);
    assert_quadrant(&pix, 0);
    assert_quadrant(&pix, 1);
    std::fs::remove_file(&path).unwrap();
}

fn cancelled() {
    if !have_decoder() {
        return;
    }
    let path = write_jpeg("cancel.jpg", 320, 240);
    let cancellable = gio::Cancellable::new();
    cancellable.cancel();
    assert!(decode(&path, 320, 240, Some(&cancellable)).is_none());
    std::fs::remove_file(&path).unwrap();
}
