//! Image decoding for the preview: worker, cache and prefetch (see
//! src/media/image_decode.h). Images are decoded in worker threads at the
//! size they are shown, turned upright from their EXIF orientation; the last
//! ones are cached, a zoomed image is decoded whole once and scaled for the
//! next steps, and at most MAX_RUNNING decodings run at a time.

use crate::capi::jpeg_decode::jpeg_decode_file;
use crate::core::file_types::{file_extension, is_raw_photo_file};
use crate::core::profile::{profile_done_text, profile_enabled, profile_start};
use crate::gettext::tr;
use crate::media::animation::{animation_frames_free, animation_frames_load, AnimationFrames};
use crate::media::exif::{exif_find_preview, exif_info_free, exif_parse, exif_read_file, exif_summary_lines,
                         ExifInfo};
use crate::media::image_utils::{file_may_be_animated, pixbuf_from_bytes, pixbuf_from_file, texture_new_for_pixbuf};
use crate::media::webp_decoder::webp_is_webp;
use crate::preview::preview_cache::{file_stamp_equal, file_stamp_read, preview_cache_insert, preview_cache_lookup,
                                    preview_cache_new, FileStamp, PreviewCache};
use gtk4::gdk::ffi as gdkffi;
use gtk4::gdk_pixbuf::ffi as pixbuf;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::io::Read;
use std::ptr::null_mut;
use std::sync::Mutex;

type GdkPixbuf = pixbuf::GdkPixbuf;
const FALSE: gl::gboolean = 0;
const TRUE: gl::gboolean = 1;

/// Largest decoded image, in pixels (zooming in on a large photo)
const MAX_DECODED_PIXELS: f64 = (48u32 * 1024 * 1024) as f64;
/// Largest image kept decoded for the zoom steps, in pixels (64 MB)
const MAX_KEPT_PIXELS: f64 = (16u32 * 1024 * 1024) as f64;
/// Largest RAW file read for its embedded preview
const MAX_RAW_FILE: u64 = 256 * 1024 * 1024;
/// Images cached at the zoom of 1: the previewed one, those seen just
/// before and those decoded ahead. Each is found by the box it was fitted
/// to (a hit reads nothing) and by the size it is shown at (the same image
/// fitted to another box of the same fit: a hit reads the header only).
const CACHE_ENTRIES: u32 = 24;
const CACHE_BYTES: usize = 96 * 1024 * 1024;

/// ImageDecodeSize: how an image is shown, fitted to a box (or 1:1 with
/// render_raw), zoom relative to the fitted size
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ImageDecodeSize {
    pub render_raw: gl::gboolean,
    pub zoom: f64,
    pub box_w: c_int,
    pub box_h: c_int,
}

/// ImageDecoded (image_decode.h)
#[repr(C)]
pub struct ImageDecoded {
    pub error_msg: *mut c_char,
    pub fmt_upper: *mut c_char,
    pub size_str: *mut c_char,
    pub orig_w: c_int,
    pub orig_h: c_int,
    pub target_w: c_int,
    pub target_h: c_int,
    pub is_fitted: gl::gboolean,
    pub details: *mut *mut c_char,
    pub texture: *mut gdkffi::GdkTexture,
    pub animation: *mut AnimationFrames,
}

pub type ImageDecodeReady = unsafe extern "C" fn(*mut ImageDecoded, *mut c_void);

unsafe fn decoded_new() -> *mut ImageDecoded {
    gl::g_malloc0(std::mem::size_of::<ImageDecoded>()) as *mut ImageDecoded
}

/// # Safety
/// NULL or an ImageDecoded of this module.
#[no_mangle]
pub unsafe extern "C" fn image_decoded_free(decoded: *mut ImageDecoded) {
    if decoded.is_null() {
        return;
    }
    let d = &mut *decoded;
    gl::g_free(d.error_msg.cast());
    gl::g_free(d.fmt_upper.cast());
    gl::g_free(d.size_str.cast());
    gl::g_strfreev(d.details);
    if !d.texture.is_null() {
        gobject::g_object_unref(d.texture.cast());
    }
    animation_frames_free(d.animation);
    gl::g_free(decoded.cast());
}

unsafe extern "C" fn decoded_free_notify(data: *mut c_void) {
    image_decoded_free(data.cast());
}

/// A copy sharing the texture (an animation is not copied)
unsafe fn decoded_copy(d: *const ImageDecoded) -> *mut ImageDecoded {
    let d = &*d;
    let c = decoded_new();
    (*c).error_msg = gl::g_strdup(d.error_msg);
    (*c).fmt_upper = gl::g_strdup(d.fmt_upper);
    (*c).size_str = gl::g_strdup(d.size_str);
    (*c).orig_w = d.orig_w;
    (*c).orig_h = d.orig_h;
    (*c).target_w = d.target_w;
    (*c).target_h = d.target_h;
    (*c).is_fitted = d.is_fitted;
    (*c).details = gl::g_strdupv(d.details);
    (*c).texture = if d.texture.is_null() { null_mut() } else { gobject::g_object_ref(d.texture.cast()).cast() };
    c
}

// --- Cache of the decoded images (shared by the workers) ---

struct Cache(*mut PreviewCache);
// SAFETY: only used under CACHE's lock
unsafe impl Send for Cache {}
static CACHE: Mutex<Cache> = Mutex::new(Cache(null_mut()));

unsafe fn cache_key(path: *const c_char, size: &ImageDecodeSize) -> *mut c_char {
    gl::g_strdup_printf(c"%s\n%d\n%.4f\n%d\n%d".as_ptr(), path, (size.render_raw != FALSE) as c_int, size.zoom,
                        size.box_w, size.box_h)
}

unsafe fn shown_key(path: *const c_char, size: &ImageDecodeSize, d: *const ImageDecoded) -> *mut c_char {
    gl::g_strdup_printf(c"%s\n%d\n=%d\n%d".as_ptr(), path, (size.render_raw != FALSE) as c_int, (*d).target_w,
                        (*d).target_h)
}

unsafe fn cache_lookup(key: *const c_char, stamp: *const FileStamp) -> *mut ImageDecoded {
    let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.0.is_null() {
        return null_mut();
    }
    let mut cached = std::mem::zeroed::<FileStamp>();
    let d = preview_cache_lookup(cache.0, key, &mut cached) as *const ImageDecoded;
    if !d.is_null() && file_stamp_equal(&cached, stamp) != FALSE {
        decoded_copy(d)
    } else {
        null_mut()
    }
}

unsafe fn cache_insert(key: *const c_char, stamp: *const FileStamp, d: *const ImageDecoded) {
    let mut bytes: usize = 4096;
    if !(*d).texture.is_null() {
        bytes += gdkffi::gdk_texture_get_width((*d).texture) as usize
                 * gdkffi::gdk_texture_get_height((*d).texture) as usize
                 * 4;
    }
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.0.is_null() {
        cache.0 = preview_cache_new(CACHE_ENTRIES, CACHE_BYTES, Some(decoded_free_notify));
    }
    preview_cache_insert(cache.0, key, stamp, decoded_copy(d).cast(), bytes);
}

// --- Decoding ---

/// What g_stat() gave: the file's modification time and size
#[derive(Clone, Copy)]
struct Stat {
    mtime: i64,
    size: i64,
}

unsafe fn stat_of(path: *const c_char) -> Option<Stat> {
    let p = crate::glib::path_from_bytes(CStr::from_ptr(path).to_bytes());
    let m = std::fs::metadata(p).ok()?;
    #[cfg(unix)]
    let mtime = std::os::unix::fs::MetadataExt::mtime(&m);
    #[cfg(not(unix))]
    let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
    Some(Stat { mtime, size: m.len() as i64 })
}

/// The last image decoded whole, upright, for the zoom: a step scales it
/// instead of reading and decoding the file again. One image only, shared
/// by the workers (hence the lock), replaced when another file is zoomed.
struct Kept {
    path: Option<CString>,
    mtime: i64,
    size: i64,
    pix: *mut GdkPixbuf,
}
// SAFETY: only used under KEPT's lock; a pixbuf is thread-safe to ref
unsafe impl Send for Kept {}
static KEPT: Mutex<Kept> = Mutex::new(Kept { path: None, mtime: 0, size: 0, pix: null_mut() });

/// The kept image of path scaled to w x h (new reference), NULL when it is
/// another file, changed since, or smaller than asked
unsafe fn kept_scaled(path: *const c_char, st: &Stat, w: c_int, h: c_int) -> *mut GdkPixbuf {
    let src = {
        let kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        if !kept.pix.is_null()
           && kept.path.as_deref() == Some(CStr::from_ptr(path))
           && kept.mtime == st.mtime
           && kept.size == st.size
           && pixbuf::gdk_pixbuf_get_width(kept.pix) >= w
           && pixbuf::gdk_pixbuf_get_height(kept.pix) >= h
        {
            gobject::g_object_ref(kept.pix.cast()) as *mut GdkPixbuf
        } else {
            null_mut()
        }
    };
    if src.is_null() {
        return null_mut();
    }
    let pix = if pixbuf::gdk_pixbuf_get_width(src) == w && pixbuf::gdk_pixbuf_get_height(src) == h {
        gobject::g_object_ref(src.cast()).cast()
    } else {
        pixbuf::gdk_pixbuf_scale_simple(src, w, h, pixbuf::GDK_INTERP_BILINEAR)
    };
    gobject::g_object_unref(src.cast());
    pix
}

unsafe fn keep_decoded(path: *const c_char, st: &Stat, pix: *mut GdkPixbuf) {
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    kept.path = Some(CStr::from_ptr(path).to_owned());
    kept.mtime = st.mtime;
    kept.size = st.size;
    if kept.pix != pix {
        gobject::g_object_ref(pix.cast());
        if !kept.pix.is_null() {
            gobject::g_object_unref(kept.pix.cast());
        }
        kept.pix = pix;
    }
}

/// Turn a decoded image upright from its EXIF orientation (2..8)
unsafe fn apply_orientation(pix: *mut GdkPixbuf, orientation: c_int) -> *mut GdkPixbuf {
    let mut b: *mut GdkPixbuf = null_mut();
    let a = match orientation {
        2 => pixbuf::gdk_pixbuf_flip(pix, TRUE),
        3 => pixbuf::gdk_pixbuf_rotate_simple(pix, pixbuf::GDK_PIXBUF_ROTATE_UPSIDEDOWN),
        4 => pixbuf::gdk_pixbuf_flip(pix, FALSE),
        5 | 7 => {
            b = pixbuf::gdk_pixbuf_rotate_simple(pix, pixbuf::GDK_PIXBUF_ROTATE_CLOCKWISE);
            if b.is_null() {
                null_mut()
            } else {
                pixbuf::gdk_pixbuf_flip(b, (orientation == 5) as gl::gboolean)
            }
        }
        6 => pixbuf::gdk_pixbuf_rotate_simple(pix, pixbuf::GDK_PIXBUF_ROTATE_CLOCKWISE),
        8 => pixbuf::gdk_pixbuf_rotate_simple(pix, pixbuf::GDK_PIXBUF_ROTATE_COUNTERCLOCKWISE),
        _ => null_mut(),
    };
    if !b.is_null() {
        gobject::g_object_unref(b.cast());
    }
    if a.is_null() {
        return pix;
    }
    gobject::g_object_unref(pix.cast());
    a
}

/// First bytes of a file
unsafe fn read_head(path: *const c_char, buf: &mut [u8]) -> usize {
    let p = crate::glib::path_from_bytes(CStr::from_ptr(path).to_bytes());
    let Ok(mut f) = std::fs::File::open(&p) else { return 0 };
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => n += k,
        }
    }
    n
}

/// Embedded JPEG preview of a camera RAW file, and its EXIF details
unsafe fn raw_preview(path: *const c_char, exif: &mut *mut ExifInfo) -> *mut GdkPixbuf {
    let p = crate::glib::path_from_bytes(CStr::from_ptr(path).to_bytes());
    match std::fs::metadata(&p) {
        Ok(m) if m.len() <= MAX_RAW_FILE => {}
        _ => return null_mut(),
    }
    let Ok(data) = std::fs::read(&p) else { return null_mut() };
    *exif = exif_parse(data.as_ptr(), data.len());
    let (mut off, mut n) = (0usize, 0usize);
    if exif_find_preview(data.as_ptr(), data.len(), &mut off, &mut n) != FALSE {
        pixbuf_from_bytes(data.as_ptr().add(off), n, 0)
    } else {
        null_mut()
    }
}

/// Why an image cannot be decoded: the loader to install for its format
unsafe fn missing_loader_message(name: *const c_char, path: *const c_char) -> *mut c_char {
    let mut head = [0u8; 32];
    let n = read_head(path, &mut head);
    let h = &head[..n];
    let found: Option<(&CStr, &CStr)> = if n >= 12 && &h[4..8] == b"ftyp" {
        if &h[8..12] == b"avif" || &h[8..12] == b"avis" {
            Some((c"AVIF", c"libavif-gdk-pixbuf"))
        } else {
            Some((c"HEIC", c"heif-gdk-pixbuf"))
        }
    } else if (n >= 2 && h[0] == 0xFF && h[1] == 0x0A) || (n >= 12 && &h[4..8] == b"JXL ") {
        Some((c"JPEG XL", c"libjxl-gdk-pixbuf"))
    } else if n >= 12 && &h[0..4] == b"RIFF" && &h[8..12] == b"WEBP" {
        Some((c"WebP", c"webp-pixbuf-loader"))
    } else {
        None
    };
    match found {
        Some((format, package)) => {
            let fmt = tr("[ %1$s: no image loader for %2$s is installed (package %3$s) ]");
            gl::g_strdup_printf(fmt.as_ptr(), name, format.as_ptr(), package.as_ptr())
        }
        None => gl::g_strdup_printf(tr("[ Cannot decode image: %s ]").as_ptr(), name),
    }
}

unsafe fn unref(p: &mut *mut GdkPixbuf) {
    if !p.is_null() {
        gobject::g_object_unref((*p).cast());
        *p = null_mut();
    }
}

/// Decode path for size; NULL when cancelled. With stamp (the file's
/// version), the image cached at the size shown is taken, or the image
/// decoded is cached.
unsafe fn decode(path: *const c_char, name: *const c_char, size: &ImageDecodeSize, stamp: *const FileStamp,
                 cancellable: *mut gio::GCancellable) -> *mut ImageDecoded {
    let d = decoded_new();

    // Camera RAW: the JPEG preview the camera embedded (no RAW decoding)
    let mut exif: *mut ExifInfo = null_mut();
    let mut embedded: *mut GdkPixbuf = null_mut();
    let (mut file_w, mut file_h): (c_int, c_int) = (0, 0);
    let mut is_jpeg = false;
    let mut head = [0u8; 16];
    let head_len = read_head(path, &mut head);
    if is_raw_photo_file(name) != FALSE || (head_len >= 15 && &head[..15] == b"FUJIFILMCCD-RAW") {
        embedded = raw_preview(path, &mut exif);
    }
    let is_raw = !embedded.is_null();
    if is_raw {
        file_w = pixbuf::gdk_pixbuf_get_width(embedded);
        file_h = pixbuf::gdk_pixbuf_get_height(embedded);
        let ext = gl::g_ascii_strup(file_extension(name), -1);
        (*d).fmt_upper = gl::g_strdup_printf(tr("%s RAW (embedded preview)").as_ptr(), ext);
        gl::g_free(ext.cast());
    } else {
        exif_info_free(exif);
        let fmt = pixbuf::gdk_pixbuf_get_file_info(path, &mut file_w, &mut file_h);
        if fmt.is_null() && webp_is_webp(head.as_ptr(), head_len) != FALSE {
            // No gdk-pixbuf loader for WebP: libwebp
            embedded = pixbuf_from_file(path, 0);
            if !embedded.is_null() {
                file_w = pixbuf::gdk_pixbuf_get_width(embedded);
                file_h = pixbuf::gdk_pixbuf_get_height(embedded);
            }
        }
        if fmt.is_null() && (embedded.is_null() || file_w <= 0 || file_h <= 0) {
            unref(&mut embedded);
            (*d).error_msg = missing_loader_message(name, path);
            return d;
        }
        if !fmt.is_null() && (file_w <= 0 || file_h <= 0) {
            (*d).error_msg = missing_loader_message(name, path);
            return d;
        }
        let fmt_name =
            if fmt.is_null() { gl::g_strdup(c"webp".as_ptr()) } else { pixbuf::gdk_pixbuf_format_get_name(fmt) };
        is_jpeg = !fmt_name.is_null() && CStr::from_ptr(fmt_name) == c"jpeg";
        (*d).fmt_upper = gl::g_ascii_strup(fmt_name, -1);
        gl::g_free(fmt_name.cast());
        exif = exif_read_file(path);
    }

    if gio::g_cancellable_is_cancelled(cancellable) != FALSE {
        exif_info_free(exif);
        unref(&mut embedded);
        image_decoded_free(d);
        return null_mut();
    }

    let st = stat_of(path);
    let fsize = st.map_or(0, |s| s.size);
    (*d).size_str = gl::g_format_size(fsize as u64);

    // Photo details; orientations 5 to 8 swap width and height
    let orientation = if exif.is_null() { 0 } else { (*exif).orientation };
    if !exif.is_null() {
        (*d).details = exif_summary_lines(exif);
        if (*(*d).details).is_null() {
            gl::g_strfreev((*d).details);
            (*d).details = null_mut();
        }
        exif_info_free(exif);
    }
    let swap = (5..=8).contains(&orientation);
    (*d).orig_w = if swap { file_h } else { file_w };
    (*d).orig_h = if swap { file_w } else { file_h };

    let mut scale = 1.0f64;
    if size.render_raw == FALSE {
        let max_w = if size.box_w > 100 { size.box_w - 40 } else { 700 };
        let max_h = if size.box_h > 140 { size.box_h - 120 } else { 500 };
        if (*d).orig_w > max_w || (*d).orig_h > max_h {
            scale = (max_w as f64 / (*d).orig_w as f64).min(max_h as f64 / (*d).orig_h as f64);
            (*d).is_fitted = TRUE;
        }
    }
    scale *= size.zoom;
    let pixels = (*d).orig_w as f64 * (*d).orig_h as f64 * scale * scale;
    if pixels > MAX_DECODED_PIXELS {
        scale *= (MAX_DECODED_PIXELS / pixels).sqrt();
    }
    (*d).target_w = 1.max(((*d).orig_w as f64 * scale + 0.5) as c_int);
    (*d).target_h = 1.max(((*d).orig_h as f64 * scale + 0.5) as c_int);
    let load_w = if swap { (*d).target_h } else { (*d).target_w };
    let load_h = if swap { (*d).target_w } else { (*d).target_h };

    let key = if !stamp.is_null() && size.zoom == 1.0 { shown_key(path, size, d) } else { null_mut() };
    let cached = if key.is_null() { null_mut() } else { cache_lookup(key, stamp) };
    if !cached.is_null() {
        gl::g_free(key.cast());
        unref(&mut embedded);
        image_decoded_free(d);
        return cached;
    }

    // Animated GIF or WebP: frames decoded and scaled here, played by the
    // view (other animated formats show their first frame)
    if !is_raw && file_may_be_animated(head.as_ptr(), head_len) != FALSE {
        (*d).animation = animation_frames_load(path, (*d).target_w, (*d).target_h, cancellable);
        if gio::g_cancellable_is_cancelled(cancellable) != FALSE {
            unref(&mut embedded);
            gl::g_free(key.cast());
            image_decoded_free(d);
            return null_mut();
        }
        if !(*d).animation.is_null() {
            unref(&mut embedded);
            gl::g_free(key.cast()); // the frames are not cached
            return d;
        }
    }

    let mut pix: *mut GdkPixbuf;
    let mut upright = false; // pix already has the EXIF orientation applied
    let zoom_kept = if embedded.is_null() && size.zoom != 1.0 {
        st.map_or(null_mut(), |s| kept_scaled(path, &s, (*d).target_w, (*d).target_h))
    } else {
        null_mut()
    };
    if !embedded.is_null() {
        pix = pixbuf::gdk_pixbuf_scale_simple(embedded, load_w, load_h, pixbuf::GDK_INTERP_BILINEAR);
        gobject::g_object_unref(embedded.cast());
    } else if !zoom_kept.is_null() {
        pix = zoom_kept;
        upright = true; // a zoom step on the image decoded before
    } else {
        // Zoomed: the whole image (capped) is decoded once and kept, the
        // next steps scale it; otherwise the size shown (the cache keeps it)
        let (mut dec_w, mut dec_h) = (load_w, load_h);
        let mut keep = false;
        let file_px = file_w as f64 * file_h as f64;
        if size.zoom != 1.0 {
            let s = if file_px > MAX_KEPT_PIXELS { (MAX_KEPT_PIXELS / file_px).sqrt() } else { 1.0 };
            let whole_w = 1.max((file_w as f64 * s) as c_int);
            let whole_h = 1.max((file_h as f64 * s) as c_int);
            if whole_w >= load_w && whole_h >= load_h {
                dec_w = whole_w;
                dec_h = whole_h;
            }
            keep = st.is_some() && dec_w as f64 * dec_h as f64 <= MAX_KEPT_PIXELS;
        }
        let mut err: *mut gl::GError = null_mut();
        // Progressive JPEG: libjpeg at the size shown, else gdk-pixbuf
        pix = if is_jpeg { jpeg_decode_file(path, dec_w, dec_h, cancellable) } else { null_mut() };
        if pix.is_null() && gio::g_cancellable_is_cancelled(cancellable) != FALSE {
            gl::g_free(key.cast());
            image_decoded_free(d);
            return null_mut();
        }
        if pix.is_null() {
            pix = pixbuf::gdk_pixbuf_new_from_file_at_scale(path, dec_w, dec_h, TRUE, &mut err);
        }
        if !pix.is_null() {
            pix = apply_orientation(pix, orientation);
            upright = true;
            if keep {
                if let Some(s) = st {
                    keep_decoded(path, &s, pix);
                }
            }
            if pixbuf::gdk_pixbuf_get_width(pix) != (*d).target_w || pixbuf::gdk_pixbuf_get_height(pix) != (*d).target_h {
                let scaled =
                    pixbuf::gdk_pixbuf_scale_simple(pix, (*d).target_w, (*d).target_h, pixbuf::GDK_INTERP_BILINEAR);
                gobject::g_object_unref(pix.cast());
                pix = scaled;
            }
        }
        if pix.is_null() {
            let unknown = tr("unknown error");
            let why = if err.is_null() { unknown.as_ptr() } else { (*err).message as *const c_char };
            (*d).error_msg = gl::g_strdup_printf(tr("[ Error loading image: %1$s (%2$s) ]").as_ptr(), name, why);
            if !err.is_null() {
                gl::g_error_free(err);
            }
            gl::g_free(key.cast());
            return d;
        }
    }
    if pix.is_null() {
        (*d).error_msg = gl::g_strdup_printf(tr("[ Cannot decode image: %s ]").as_ptr(), name);
        gl::g_free(key.cast());
        return d;
    }
    if !upright {
        pix = apply_orientation(pix, orientation);
    }

    if gio::g_cancellable_is_cancelled(cancellable) != FALSE {
        gl::g_free(key.cast());
        gobject::g_object_unref(pix.cast());
        image_decoded_free(d);
        return null_mut();
    }

    (*d).texture = texture_new_for_pixbuf(pix);
    gobject::g_object_unref(pix.cast());
    if !key.is_null() {
        cache_insert(key, stamp, d);
        gl::g_free(key.cast());
    }
    d
}

// --- Requests (main thread) ---

/// A request waiting for a decoding
struct Waiter {
    ready: ImageDecodeReady,
    user_data: *mut c_void,
    destroy: gl::GDestroyNotify,
    cancellable: *mut gio::GCancellable, // the requester's, or NULL
    cancelled_id: std::ffi::c_ulong,
    dead: bool, // cancelled: not called
    job: *mut Job,
}

/// One decoding in a worker, shared by the requests of the same image
struct Job {
    key: CString,
    path: CString,
    name: CString,
    size: ImageDecodeSize,
    cancellable: *mut gio::GCancellable, // the decoding's own
    waiters: Vec<*mut Waiter>,
    prefetch: bool, // wanted by the current prefetch
}

/// At most MAX_RUNNING decodings at a time; the others wait in the queue,
/// newest first. Browsing fast passes over images: a waiting decoding
/// nobody wants any more is dropped before it starts, and a shown image
/// goes before the ones decoded ahead.
const MAX_RUNNING: u32 = 2;

#[derive(Default)]
struct Requests {
    jobs: HashMap<Vec<u8>, *mut Job>, // decodings waiting or running
    queue: VecDeque<*mut Job>,        // not started, newest first
    running: u32,
}

thread_local! {
    static REQUESTS: RefCell<Requests> = RefCell::new(Requests::default());
}

fn with<R>(f: impl FnOnce(&mut Requests) -> R) -> R {
    REQUESTS.with(|r| f(&mut r.borrow_mut()))
}

unsafe fn job_free(job: *mut Job) {
    let job = Box::from_raw(job);
    gobject::g_object_unref(job.cancellable.cast());
}

unsafe extern "C" fn job_free_notify(data: *mut c_void) {
    job_free(data.cast());
}

/// Nobody wants the decoding any more: stop it
unsafe fn job_check(job: *mut Job) {
    if (*job).prefetch {
        return;
    }
    if (*job).waiters.iter().any(|&w| !(*w).dead) {
        return;
    }
    gio::g_cancellable_cancel((*job).cancellable);
}

unsafe extern "C" fn on_waiter_cancelled(_cancellable: *mut gio::GCancellable, data: *mut c_void) {
    let w = data as *mut Waiter;
    (*w).dead = true;
    job_check((*w).job);
}

unsafe fn waiter_free(w: *mut Waiter) {
    let w = Box::from_raw(w);
    if !w.cancellable.is_null() {
        gio::g_cancellable_disconnect(w.cancellable, w.cancelled_id);
        gobject::g_object_unref(w.cancellable.cast());
    }
    if let Some(destroy) = w.destroy {
        destroy(w.user_data);
    }
}

unsafe fn profile_done(start: i64, label: impl FnOnce() -> String) {
    if start == 0 || profile_enabled() == FALSE {
        return;
    }
    let elapsed = gl::g_get_monotonic_time() - start;
    let text = CString::new(label()).unwrap_or_default();
    profile_done_text(elapsed, text.as_ptr());
}

unsafe extern "C" fn decode_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                   cancellable: *mut gio::GCancellable) {
    let job = &*(data as *const Job);
    let mut stamp = std::mem::zeroed::<FileStamp>();
    let cached = job.size.zoom == 1.0 && file_stamp_read(job.path.as_ptr(), &mut stamp) != FALSE;
    let mut d = if cached { cache_lookup(job.key.as_ptr(), &stamp) } else { null_mut() };
    if d.is_null() {
        let start = profile_start();
        d = decode(job.path.as_ptr(), job.name.as_ptr(), &job.size, if cached { &stamp } else { std::ptr::null() },
                   cancellable);
        profile_done(start, || {
            let (w, h) = if d.is_null() { (0, 0) } else { ((*d).target_w, (*d).target_h) };
            let how = if gio::g_cancellable_is_cancelled(cancellable) != FALSE {
                " (abandoned)"
            } else if job.prefetch {
                " (ahead)"
            } else {
                ""
            };
            format!("image decode {} {}x{}{}", job.name.to_string_lossy(), w, h, how)
        });
        if !d.is_null() && cached && !(*d).texture.is_null() {
            cache_insert(job.key.as_ptr(), &stamp, d);
        }
    }
    gio::g_task_return_pointer(task, d.cast(), Some(decoded_free_notify));
}

unsafe extern "C" fn on_decoded(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let job = gio::g_task_get_task_data(res.cast()) as *mut Job;
    with(|r| {
        if r.jobs.get((*job).key.as_bytes()) == Some(&job) {
            r.jobs.remove((*job).key.as_bytes());
        }
    });
    let mut d = gio::g_task_propagate_pointer(res.cast(), null_mut()) as *mut ImageDecoded;
    let waiters = std::mem::take(&mut (*job).waiters);
    // The first request takes the result (and the animation), the others a copy
    let n = waiters.len();
    for (i, &w) in waiters.iter().enumerate() {
        if !d.is_null() && !(*w).dead && gio::g_cancellable_is_cancelled((*w).cancellable) == FALSE {
            let mine = if i + 1 < n { decoded_copy(d) } else { std::mem::replace(&mut d, null_mut()) };
            ((*w).ready)(mine, (*w).user_data);
        }
    }
    for w in waiters {
        waiter_free(w);
    }
    image_decoded_free(d);
    with(|r| r.running -= 1);
    pump();
}

/// Whether someone still waits for the job (a live waiter, or the prefetch)
unsafe fn job_wanted(job: *const Job) -> bool {
    (*job).prefetch || (*job).waiters.iter().any(|&w| !(*w).dead)
}

unsafe fn job_start(job: *mut Job) {
    with(|r| r.running += 1);
    let task = gio::g_task_new(null_mut(), (*job).cancellable, Some(on_decoded), null_mut());
    gio::g_task_set_task_data(task, job.cast(), Some(job_free_notify));
    gio::g_task_set_return_on_cancel(task, FALSE);
    gio::g_task_run_in_thread(task, Some(decode_thread));
    gobject::g_object_unref(task.cast());
}

/// A waiting job nobody wants: dropped without decoding
unsafe fn job_drop(job: *mut Job) {
    with(|r| {
        if r.jobs.get((*job).key.as_bytes()) == Some(&job) {
            r.jobs.remove((*job).key.as_bytes());
        }
    });
    for w in std::mem::take(&mut (*job).waiters) {
        waiter_free(w);
    }
    job_free(job);
}

/// Start waiting jobs while there is room: requested images first, then
/// the ones ahead, newest first in each
unsafe fn pump() {
    let dropped: Vec<*mut Job> = with(|r| {
        let mut drop = Vec::new();
        r.queue.retain(|&j| {
            let wanted = job_wanted(j);
            if !wanted {
                drop.push(j);
            }
            wanted
        });
        drop
    });
    for job in dropped {
        job_drop(job);
    }
    loop {
        let job = with(|r| {
            if r.running >= MAX_RUNNING || r.queue.is_empty() {
                return None;
            }
            let pick = r.queue.iter().position(|&j| !(*j).prefetch).unwrap_or(0);
            r.queue.remove(pick)
        });
        match job {
            Some(job) => job_start(job),
            None => break,
        }
    }
}

/// The waiting or running decoding of key, or a new one (queued)
unsafe fn job_get(path: *const c_char, name: *const c_char, size: &ImageDecodeSize) -> *mut Job {
    let key = cache_key(path, size);
    let key_c = CStr::from_ptr(key).to_owned();
    gl::g_free(key.cast());
    let found = with(|r| r.jobs.get(key_c.as_bytes()).copied());
    if let Some(job) = found {
        if gio::g_cancellable_is_cancelled((*job).cancellable) == FALSE {
            return job;
        }
    }
    let job = Box::into_raw(Box::new(Job {
        key: key_c.clone(),
        path: CStr::from_ptr(path).to_owned(),
        name: CStr::from_ptr(name).to_owned(),
        size: *size,
        cancellable: gio::g_cancellable_new(),
        waiters: Vec::new(),
        prefetch: false,
    }));
    with(|r| {
        r.jobs.insert(key_c.into_bytes(), job);
        r.queue.push_front(job);
    });
    job
}

/// Decode the image at path (name: its file name) for size; ready is called
/// on the main thread with the decoded image (owned by the callee), never
/// when cancellable was cancelled. destroy frees user_data once the
/// request is done or cancelled.
///
/// # Safety
/// C strings; size valid; NULL or a cancellable; main thread.
#[no_mangle]
pub unsafe extern "C" fn image_decode_async(path: *const c_char, name: *const c_char, size: *const ImageDecodeSize,
                                            cancellable: *mut gio::GCancellable, ready: ImageDecodeReady,
                                            user_data: *mut c_void, destroy: gl::GDestroyNotify) {
    let job = job_get(path, name, &*size);
    let w = Box::into_raw(Box::new(Waiter { ready, user_data, destroy, cancellable: null_mut(), cancelled_id: 0,
                                            dead: false, job }));
    (*job).waiters.push(w);
    if !cancellable.is_null() {
        (*w).cancellable = gobject::g_object_ref(cancellable.cast()).cast();
        // Runs at once when already cancelled
        type Cancelled = unsafe extern "C" fn(*mut gio::GCancellable, *mut c_void);
        (*w).cancelled_id = gio::g_cancellable_connect(
            cancellable,
            Some(std::mem::transmute::<Cancelled, unsafe extern "C" fn()>(on_waiter_cancelled)),
            w.cast(),
            None,
        );
    }
    pump();
}

/// Decode these images (NULL-terminated, may be NULL) ahead into the
/// cache, replacing the previous prefetch: those no longer listed are
/// cancelled
///
/// # Safety
/// NULL or a NULL-terminated array of C strings; size valid; main thread.
#[no_mangle]
pub unsafe extern "C" fn image_decode_prefetch(paths: *const *const c_char, size: *const ImageDecodeSize) {
    let mut wanted: Vec<*mut Job> = Vec::new();
    let mut i = 0;
    while !paths.is_null() && !(*paths.add(i)).is_null() {
        let p = *paths.add(i);
        let name = gl::g_path_get_basename(p);
        wanted.push(job_get(p, name, &*size));
        gl::g_free(name.cast());
        i += 1;
    }
    let jobs: Vec<*mut Job> = with(|r| r.jobs.values().copied().collect());
    for job in jobs {
        let keep = wanted.contains(&job);
        if (*job).prefetch && !keep {
            (*job).prefetch = false;
            job_check(job);
        } else if keep {
            (*job).prefetch = true;
        }
    }
    pump();
}

/// The whole image, upright, at its own size (capped), or NULL. Blocking:
/// call it from a worker thread.
///
/// # Safety
/// A C string.
#[no_mangle]
pub unsafe extern "C" fn image_decode_whole(path: *const c_char) -> *mut gdkffi::GdkTexture {
    let name = gl::g_path_get_basename(path);
    let mut exif: *mut ExifInfo = null_mut();
    let mut pix: *mut GdkPixbuf = null_mut();
    if is_raw_photo_file(name) != FALSE {
        pix = raw_preview(path, &mut exif);
    }
    gl::g_free(name.cast());
    if pix.is_null() {
        exif_info_free(exif);
        exif = exif_read_file(path);
        let (mut w, mut h): (c_int, c_int) = (0, 0);
        if !pixbuf::gdk_pixbuf_get_file_info(path, &mut w, &mut h).is_null() && w > 0 && h > 0 {
            let pixels = w as f64 * h as f64;
            if pixels > MAX_DECODED_PIXELS {
                let scale = (MAX_DECODED_PIXELS / pixels).sqrt();
                pix = pixbuf::gdk_pixbuf_new_from_file_at_scale(path, 1.max((w as f64 * scale) as c_int),
                                                                1.max((h as f64 * scale) as c_int), TRUE,
                                                                null_mut());
            } else {
                pix = pixbuf::gdk_pixbuf_new_from_file(path, null_mut());
            }
        }
    }
    if pix.is_null() {
        exif_info_free(exif);
        return null_mut();
    }
    pix = apply_orientation(pix, if exif.is_null() { 0 } else { (*exif).orientation });
    exif_info_free(exif);
    let texture = texture_new_for_pixbuf(pix);
    gobject::g_object_unref(pix.cast());
    texture
}
