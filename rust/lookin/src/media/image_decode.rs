//! Image decoding for the preview: worker, cache and prefetch (see
//! media/image_decode.rs). Images are decoded in worker threads at the
//! size they are shown, turned upright from their EXIF orientation; the last
//! ones are cached, a zoomed image is decoded whole once and scaled for the
//! next steps, and at most MAX_RUNNING decodings run at a time.

use crate::core::file_types::{file_extension, is_raw_photo_file};
use crate::core::jpeg_size::jpeg_file_too_large;
use crate::core::profile;
use crate::gettext::tr;
use crate::glib::{path_from_bytes, printf, Arg};
use crate::media::animation::{animation_frames_load, AnimationFrames};
use crate::media::exif::{exif_find_preview, exif_parse, exif_read_file, ExifInfo};
use crate::media::image_utils::{file_may_be_animated, image_from_file, pixbuf_from_bytes, texture_new_for_pixbuf};
use crate::media::webp_decoder::webp_is_webp;
use crate::preview::preview_cache::{stamp_of, FileStamp, PreviewCache};
use gtk4::gdk;
use gtk4::gdk_pixbuf::{Colorspace, InterpType, Pixbuf, PixbufRotation};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::rc::{Rc, Weak};
use std::sync::Mutex;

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
const CACHE_ENTRIES: usize = 24;
const CACHE_BYTES: usize = 96 * 1024 * 1024;

/// How an image is shown, fitted to a box (or 1:1 with render_raw), zoom
/// relative to the fitted size
#[derive(Clone, Copy, Debug)]
pub struct ImageDecodeSize {
    pub render_raw: bool,
    pub zoom: f64,
    pub box_w: i32,
    pub box_h: i32,
}

/// A decoded image, or why it could not be
#[derive(Default)]
pub struct ImageDecoded {
    pub error_msg: Option<String>,
    pub fmt_upper: Option<String>,
    pub size_str: Option<String>,
    pub orig_w: i32,
    pub orig_h: i32,
    pub target_w: i32,
    pub target_h: i32,
    pub is_fitted: bool,
    /// The photo's details (ExifInfo::summary_lines()), empty for none
    pub details: Vec<String>,
    pub texture: Option<gdk::Texture>,
    pub animation: Option<Box<AnimationFrames>>,
}

impl ImageDecoded {
    /// A copy sharing the texture (an animation is not copied)
    fn copy(&self) -> ImageDecoded {
        ImageDecoded {
            error_msg: self.error_msg.clone(),
            fmt_upper: self.fmt_upper.clone(),
            size_str: self.size_str.clone(),
            orig_w: self.orig_w,
            orig_h: self.orig_h,
            target_w: self.target_w,
            target_h: self.target_h,
            is_fitted: self.is_fitted,
            details: self.details.clone(),
            texture: self.texture.clone(),
            animation: None,
        }
    }
}

fn text(b: Vec<u8>) -> String {
    String::from_utf8_lossy(&b).into_owned()
}

// --- Cache of the decoded images (shared by the workers) ---

static CACHE: Mutex<Option<PreviewCache<ImageDecoded>>> = Mutex::new(None);

fn cache_key(path: &[u8], size: &ImageDecodeSize) -> Vec<u8> {
    let mut key = path.to_vec();
    key.extend_from_slice(
        format!("\n{}\n{:.4}\n{}\n{}", size.render_raw as i32, size.zoom, size.box_w, size.box_h).as_bytes(),
    );
    key
}

fn shown_key(path: &[u8], size: &ImageDecodeSize, d: &ImageDecoded) -> Vec<u8> {
    let mut key = path.to_vec();
    key.extend_from_slice(format!("\n{}\n={}\n{}", size.render_raw as i32, d.target_w, d.target_h).as_bytes());
    key
}

fn cache_lookup(key: &[u8], stamp: &FileStamp) -> Option<ImageDecoded> {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    match cache.as_mut()?.lookup(key) {
        Some((d, cached)) if cached == *stamp => Some(d.copy()),
        _ => None,
    }
}

fn cache_insert(key: &[u8], stamp: &FileStamp, d: &ImageDecoded) {
    let mut bytes: usize = 4096;
    if let Some(t) = &d.texture {
        bytes += t.width() as usize * t.height() as usize * 4;
    }
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.get_or_insert_with(|| PreviewCache::new(CACHE_ENTRIES, CACHE_BYTES)).insert(key, *stamp, d.copy(), bytes);
}

// --- Decoding ---

/// What g_stat() gave: the file's modification time and size
#[derive(Clone, Copy)]
struct Stat {
    mtime: i64,
    size: i64,
}

fn stat_of(path: &[u8]) -> Option<Stat> {
    let m = std::fs::metadata(path_from_bytes(path)).ok()?;
    #[cfg(unix)]
    let mtime = std::os::unix::fs::MetadataExt::mtime(&m);
    #[cfg(not(unix))]
    let mtime =
        m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
    Some(Stat { mtime, size: m.len() as i64 })
}

/// The pixels of a pixbuf, to cross threads (a pixbuf cannot)
struct Pixels {
    bytes: glib::Bytes,
    has_alpha: bool,
    width: i32,
    height: i32,
    rowstride: i32,
}

impl Pixels {
    fn of(pix: &Pixbuf) -> Pixels {
        Pixels {
            bytes: pix.read_pixel_bytes(),
            has_alpha: pix.has_alpha(),
            width: pix.width(),
            height: pix.height(),
            rowstride: pix.rowstride(),
        }
    }

    /// A pixbuf on the same bytes (no copy)
    fn pixbuf(&self) -> Pixbuf {
        Pixbuf::from_bytes(&self.bytes, Colorspace::Rgb, self.has_alpha, 8, self.width, self.height, self.rowstride)
    }
}

/// The last image decoded whole, upright, for the zoom: a step scales it
/// instead of reading and decoding the file again. One image only, shared
/// by the workers (hence the lock), replaced when another file is zoomed.
struct Kept {
    path: Option<Vec<u8>>,
    mtime: i64,
    size: i64,
    pixels: Option<Pixels>,
}
static KEPT: Mutex<Kept> = Mutex::new(Kept { path: None, mtime: 0, size: 0, pixels: None });

/// The kept image of path scaled to w x h, None when it is another file,
/// changed since, or smaller than asked
fn kept_scaled(path: &[u8], st: &Stat, w: i32, h: i32) -> Option<Pixbuf> {
    let src = {
        let kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        let px = kept.pixels.as_ref()?;
        if kept.path.as_deref() != Some(path)
            || kept.mtime != st.mtime
            || kept.size != st.size
            || px.width < w
            || px.height < h
        {
            return None;
        }
        px.pixbuf()
    };
    if src.width() == w && src.height() == h {
        Some(src)
    } else {
        src.scale_simple(w, h, InterpType::Bilinear)
    }
}

fn keep_decoded(path: &[u8], st: &Stat, pix: &Pixbuf) {
    let pixels = Pixels::of(pix);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    kept.path = Some(path.to_vec());
    kept.mtime = st.mtime;
    kept.size = st.size;
    kept.pixels = Some(pixels);
}

/// Turn a decoded image upright from its EXIF orientation (2..8)
fn apply_orientation(pix: Pixbuf, orientation: i32) -> Pixbuf {
    let turned = match orientation {
        2 => pix.flip(true),
        3 => pix.rotate_simple(PixbufRotation::Upsidedown),
        4 => pix.flip(false),
        5 | 7 => pix.rotate_simple(PixbufRotation::Clockwise).and_then(|b| b.flip(orientation == 5)),
        6 => pix.rotate_simple(PixbufRotation::Clockwise),
        8 => pix.rotate_simple(PixbufRotation::Counterclockwise),
        _ => None,
    };
    turned.unwrap_or(pix)
}

/// First bytes of a file
fn read_head(path: &[u8], buf: &mut [u8]) -> usize {
    let Ok(mut f) = std::fs::File::open(path_from_bytes(path)) else { return 0 };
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
fn raw_preview(path: &[u8], exif: &mut Option<ExifInfo>) -> Option<Pixbuf> {
    let p = path_from_bytes(path);
    match std::fs::metadata(&p) {
        Ok(m) if m.len() <= MAX_RAW_FILE => {}
        _ => return None,
    }
    let data = std::fs::read(&p).ok()?;
    *exif = exif_parse(&data);
    let (off, n) = exif_find_preview(&data)?;
    pixbuf_from_bytes(&data[off..off + n], 0)
}

/// Why an image cannot be decoded: the loader to install for its format
fn missing_loader_message(name: &[u8], path: &[u8]) -> String {
    let mut head = [0u8; 32];
    let n = read_head(path, &mut head);
    let h = &head[..n];
    let found: Option<(&[u8], &[u8])> = if n >= 12 && &h[4..8] == b"ftyp" {
        if &h[8..12] == b"avif" || &h[8..12] == b"avis" {
            Some((b"AVIF", b"libavif-gdk-pixbuf"))
        } else {
            Some((b"HEIC", b"heif-gdk-pixbuf"))
        }
    } else if (n >= 2 && h[0] == 0xFF && h[1] == 0x0A) || (n >= 12 && &h[4..8] == b"JXL ") {
        Some((b"JPEG XL", b"libjxl-gdk-pixbuf"))
    } else if n >= 12 && &h[0..4] == b"RIFF" && &h[8..12] == b"WEBP" {
        Some((b"WebP", b"webp-pixbuf-loader"))
    } else {
        None
    };
    text(match found {
        Some((format, package)) => printf(
            &tr("[ %1$s: no image loader for %2$s is installed (package %3$s) ]"),
            &[Arg::S(name), Arg::S(format), Arg::S(package)],
        ),
        None => printf(&tr("[ Cannot decode image: %s ]"), &[Arg::S(name)]),
    })
}

/// Progressive JPEG: libjpeg (jpeg_decode.c) at the size shown
fn jpeg_decode(path: &[u8], w: i32, h: i32, cancellable: &gio::Cancellable) -> Option<Pixbuf> {
    use gtk4::glib::translate::{from_glib_full, ToGlibPtr};
    let path = crate::glib::cstring(path);
    // SAFETY: a C string and a live cancellable; a new pixbuf or NULL
    unsafe {
        from_glib_full(crate::capi::jpeg_decode::jpeg_decode_file(path.as_ptr(), w, h, cancellable.to_glib_none().0))
    }
}

impl ImageDecoded {
    /// Its size on the screen: fitted in the box, zoomed, capped
    fn fit(&mut self, size: &ImageDecodeSize) {
        let mut scale = 1.0f64;
        if !size.render_raw {
            let max_w = if size.box_w > 100 { size.box_w - 40 } else { 700 };
            let max_h = if size.box_h > 140 { size.box_h - 120 } else { 500 };
            if self.orig_w > max_w || self.orig_h > max_h {
                scale = (max_w as f64 / self.orig_w as f64).min(max_h as f64 / self.orig_h as f64);
                self.is_fitted = true;
            }
        }
        scale *= size.zoom;
        let pixels = self.orig_w as f64 * self.orig_h as f64 * scale * scale;
        if pixels > MAX_DECODED_PIXELS {
            scale *= (MAX_DECODED_PIXELS / pixels).sqrt();
        }
        self.target_w = 1.max((self.orig_w as f64 * scale + 0.5) as i32);
        self.target_h = 1.max((self.orig_h as f64 * scale + 0.5) as i32);
    }
}

/// Why an image file gives no picture
enum DecodeError {
    Cancelled,
    /// What the loader says
    Failed(String),
}

/// An image file about to be decoded
struct ImageFile<'a> {
    path: &'a [u8],
    is_jpeg: bool,
    w: i32,
    h: i32,
    /// Of its EXIF data (0: none)
    orientation: i32,
    stat: Option<Stat>,
}

impl ImageFile<'_> {
    /// The picture, upright, at the size load or larger
    fn decode(&self, load: (i32, i32), zoom: f64, cancellable: &gio::Cancellable) -> Result<Pixbuf, DecodeError> {
        // Zoomed: the whole image (capped) is decoded once and kept, the
        // next steps scale it; otherwise the size shown (the cache keeps it)
        let (mut dec_w, mut dec_h) = load;
        let mut keep = false;
        let file_px = self.w as f64 * self.h as f64;
        if zoom != 1.0 {
            let s = if file_px > MAX_KEPT_PIXELS { (MAX_KEPT_PIXELS / file_px).sqrt() } else { 1.0 };
            let whole_w = 1.max((self.w as f64 * s) as i32);
            let whole_h = 1.max((self.h as f64 * s) as i32);
            if whole_w >= load.0 && whole_h >= load.1 {
                dec_w = whole_w;
                dec_h = whole_h;
            }
            keep = dec_w as f64 * dec_h as f64 <= MAX_KEPT_PIXELS;
        }
        // Progressive JPEG: libjpeg at the size shown, else gdk-pixbuf
        let pix = if self.is_jpeg { jpeg_decode(self.path, dec_w, dec_h, cancellable) } else { None };
        if pix.is_none() && cancellable.is_cancelled() {
            return Err(DecodeError::Cancelled);
        }
        let pix = match pix {
            Some(pix) => pix,
            None => Pixbuf::from_file_at_scale(path_from_bytes(self.path), dec_w, dec_h, true)
                .map_err(|e| DecodeError::Failed(e.message().to_string()))?,
        };
        let pix = apply_orientation(pix, self.orientation);
        if let Some(st) = self.stat.as_ref().filter(|_| keep) {
            keep_decoded(self.path, st, &pix);
        }
        Ok(pix)
    }
}

/// Decode path for size; None when cancelled. With stamp (the file's
/// version), the image cached at the size shown is taken, or the image
/// decoded is cached.
fn decode(
    path: &[u8],
    name: &[u8],
    size: &ImageDecodeSize,
    stamp: Option<&FileStamp>,
    cancellable: &gio::Cancellable,
) -> Option<ImageDecoded> {
    let mut d = ImageDecoded::default();

    // Camera RAW: the JPEG preview the camera embedded (no RAW decoding)
    let mut exif: Option<ExifInfo> = None;
    let mut embedded: Option<Pixbuf> = None;
    let (mut file_w, mut file_h): (i32, i32) = (0, 0);
    let mut is_jpeg = false;
    let mut head = [0u8; 16];
    let head_len = read_head(path, &mut head);
    if is_raw_photo_file(name) || (head_len >= 15 && &head[..15] == b"FUJIFILMCCD-RAW") {
        embedded = raw_preview(path, &mut exif);
    }
    let is_raw = embedded.is_some();
    if let Some(e) = &embedded {
        file_w = e.width();
        file_h = e.height();
        let ext = file_extension(name).to_ascii_uppercase();
        d.fmt_upper = Some(text(printf(&tr("%s RAW (embedded preview)"), &[Arg::S(&ext)])));
    } else {
        let file = path_from_bytes(path);
        if jpeg_file_too_large(&file) {
            d.error_msg = Some(text(printf(&tr("[ %s: this picture is too large to be shown ]"), &[Arg::S(name)])));
            return Some(d);
        }
        let fmt = Pixbuf::file_info(&file).map(|(fmt, w, h)| {
            (file_w, file_h) = (w, h);
            fmt
        });
        if fmt.is_none() && webp_is_webp(&head[..head_len]) {
            // No gdk-pixbuf loader for WebP: libwebp
            embedded = image_from_file(path, 0);
            if let Some(e) = &embedded {
                file_w = e.width();
                file_h = e.height();
            }
        }
        if fmt.is_none() && (embedded.is_none() || file_w <= 0 || file_h <= 0) {
            d.error_msg = Some(missing_loader_message(name, path));
            return Some(d);
        }
        if fmt.is_some() && (file_w <= 0 || file_h <= 0) {
            d.error_msg = Some(missing_loader_message(name, path));
            return Some(d);
        }
        let fmt_name = fmt.map_or_else(|| "webp".to_string(), |f| f.name().map(|n| n.to_string()).unwrap_or_default());
        is_jpeg = fmt_name == "jpeg";
        d.fmt_upper = Some(fmt_name.to_ascii_uppercase());
        exif = exif_read_file(path);
    }

    if cancellable.is_cancelled() {
        return None;
    }

    let st = stat_of(path);
    let fsize = st.map_or(0, |s| s.size);
    d.size_str = Some(glib::format_size(fsize as u64).to_string());

    // Photo details; orientations 5 to 8 swap width and height
    let orientation = exif.as_ref().map_or(0, |e| e.orientation);
    if let Some(exif) = &exif {
        d.details = exif.summary_lines().into_iter().map(text).collect();
    }
    let swap = (5..=8).contains(&orientation);
    d.orig_w = if swap { file_h } else { file_w };
    d.orig_h = if swap { file_w } else { file_h };

    d.fit(size);

    let load_w = if swap { d.target_h } else { d.target_w };
    let load_h = if swap { d.target_w } else { d.target_h };

    let key = stamp.filter(|_| size.zoom == 1.0).map(|s| (shown_key(path, size, &d), s));
    if let Some(cached) = key.as_ref().and_then(|(key, stamp)| cache_lookup(key, stamp)) {
        return Some(cached);
    }

    // Animated GIF or WebP: frames decoded and scaled here, played by the
    // view (other animated formats show their first frame)
    if !is_raw && file_may_be_animated(&head[..head_len]) {
        d.animation = animation_frames_load(path, d.target_w, d.target_h, Some(cancellable));
        if cancellable.is_cancelled() {
            return None;
        }
        if d.animation.is_some() {
            return Some(d); // the frames are not cached
        }
    }

    let mut upright = false; // pix already has the EXIF orientation applied
    let zoom_kept = if embedded.is_none() && size.zoom != 1.0 {
        st.and_then(|s| kept_scaled(path, &s, d.target_w, d.target_h))
    } else {
        None
    };
    let pix = if let Some(e) = embedded {
        e.scale_simple(load_w, load_h, InterpType::Bilinear)
    } else if let Some(kept) = zoom_kept {
        upright = true; // a zoom step on the image decoded before
        Some(kept)
    } else {
        let file = ImageFile { path, is_jpeg, w: file_w, h: file_h, orientation, stat: st };
        let pix = match file.decode((load_w, load_h), size.zoom, cancellable) {
            Ok(pix) => pix,
            Err(DecodeError::Cancelled) => return None,
            Err(DecodeError::Failed(why)) => {
                let args = [Arg::S(name), Arg::S(why.as_bytes())];
                d.error_msg = Some(text(printf(&tr("[ Error loading image: %1$s (%2$s) ]"), &args)));
                return Some(d);
            }
        };
        upright = true;
        if pix.width() != d.target_w || pix.height() != d.target_h {
            pix.scale_simple(d.target_w, d.target_h, InterpType::Bilinear)
        } else {
            Some(pix)
        }
    };
    let Some(mut pix) = pix else {
        d.error_msg = Some(text(printf(&tr("[ Cannot decode image: %s ]"), &[Arg::S(name)])));
        return Some(d);
    };
    if !upright {
        pix = apply_orientation(pix, orientation);
    }

    if cancellable.is_cancelled() {
        return None;
    }

    d.texture = Some(texture_new_for_pixbuf(&pix));
    if let Some((key, stamp)) = key {
        cache_insert(&key, stamp, &d);
    }
    Some(d)
}

// --- Requests (main thread) ---

/// A request waiting for a decoding
struct Waiter {
    ready: RefCell<Option<Box<dyn FnOnce(ImageDecoded)>>>,
    cancellable: Option<gio::Cancellable>, // the requester's
    cancelled_id: Cell<Option<gio::CancelledHandlerId>>,
    dead: Cell<bool>, // cancelled: not called
}

impl Drop for Waiter {
    fn drop(&mut self) {
        if let (Some(c), Some(id)) = (&self.cancellable, self.cancelled_id.take()) {
            c.disconnect_cancelled(id);
        }
    }
}

/// One decoding in a worker, shared by the requests of the same image
struct Job {
    key: Vec<u8>,
    path: Vec<u8>,
    name: Vec<u8>,
    size: ImageDecodeSize,
    cancellable: gio::Cancellable, // the decoding's own
    waiters: RefCell<Vec<Rc<Waiter>>>,
    prefetch: Cell<bool>, // wanted by the current prefetch
}

/// At most MAX_RUNNING decodings at a time; the others wait in the queue,
/// newest first. Browsing fast passes over images: a waiting decoding
/// nobody wants any more is dropped before it starts, and a shown image
/// goes before the ones decoded ahead.
const MAX_RUNNING: u32 = 2;

#[derive(Default)]
struct Requests {
    jobs: HashMap<Vec<u8>, Rc<Job>>, // decodings waiting or running
    queue: VecDeque<Rc<Job>>,        // not started, newest first
    running: u32,
}

thread_local! {
    static REQUESTS: RefCell<Requests> = RefCell::new(Requests::default());
}

fn with<R>(f: impl FnOnce(&mut Requests) -> R) -> R {
    REQUESTS.with(|r| f(&mut r.borrow_mut()))
}

impl Job {
    /// Whether someone still waits for the job (a live waiter, or the prefetch)
    fn is_wanted(&self) -> bool {
        self.prefetch.get() || self.waiters.borrow().iter().any(|w| !w.dead.get())
    }

    /// Nobody wants the decoding any more: stop it
    fn check(&self) {
        if !self.is_wanted() {
            self.cancellable.cancel();
        }
    }
}

fn profile_done(start: i64, label: impl FnOnce() -> String) {
    profile::done(start, || label().into_bytes());
}

/// Worker: the decoded image (from the cache or decoded); None when
/// cancelled
fn decode_job(
    key: &[u8],
    path: &[u8],
    name: &[u8],
    size: &ImageDecodeSize,
    prefetch: bool,
    cancellable: &gio::Cancellable,
) -> Option<ImageDecoded> {
    let found = if size.zoom == 1.0 { stamp_of(path) } else { None };
    if let Some(d) = found.as_ref().and_then(|stamp| cache_lookup(key, stamp)) {
        return Some(d);
    }
    let start = profile::start();
    let d = decode(path, name, size, found.as_ref(), cancellable);
    profile_done(start, || {
        let (w, h) = d.as_ref().map_or((0, 0), |d| (d.target_w, d.target_h));
        let how = if cancellable.is_cancelled() {
            " (abandoned)"
        } else if prefetch {
            " (ahead)"
        } else {
            ""
        };
        format!("image decode {} {}x{}{}", String::from_utf8_lossy(name), w, h, how)
    });
    if let (Some(d), Some(stamp)) = (&d, &found) {
        if d.texture.is_some() {
            cache_insert(key, stamp, d);
        }
    }
    d
}

impl Job {
    fn on_decoded(self: Rc<Self>, mut d: Option<ImageDecoded>) {
        with(|r| {
            if r.jobs.get(&self.key).is_some_and(|j| Rc::ptr_eq(j, &self)) {
                r.jobs.remove(&self.key);
            }
        });
        let waiters = std::mem::take(&mut *self.waiters.borrow_mut());
        // The first request takes the result (and the animation), the others a copy
        let n = waiters.len();
        for (i, w) in waiters.iter().enumerate() {
            let Some(decoded) = d.as_ref() else { break };
            if !w.dead.get() && !w.cancellable.as_ref().is_some_and(|c| c.is_cancelled()) {
                let mine = if i + 1 < n { decoded.copy() } else { d.take().unwrap_or_default() };
                let ready = w.ready.borrow_mut().take();
                if let Some(ready) = ready {
                    ready(mine);
                }
            }
        }
        drop(waiters);
        drop(d);
        with(|r| r.running -= 1);
        pump();
    }

    fn start(self: Rc<Self>) {
        with(|r| r.running += 1);
        let (key, path, name, size) = (self.key.clone(), self.path.clone(), self.name.clone(), self.size);
        let (prefetch, cancellable) = (self.prefetch.get(), self.cancellable.clone());
        let work = gio::spawn_blocking(move || decode_job(&key, &path, &name, &size, prefetch, &cancellable));
        glib::MainContext::default().spawn_local(async move {
            let d = work.await.ok().flatten();
            self.on_decoded(d);
        });
    }

    /// A waiting job nobody wants: dropped without decoding
    fn drop_job(self: Rc<Self>) {
        with(|r| {
            if r.jobs.get(&self.key).is_some_and(|j| Rc::ptr_eq(j, &self)) {
                r.jobs.remove(&self.key);
            }
        });
        let waiters = std::mem::take(&mut *self.waiters.borrow_mut());
        drop(waiters);
    }
}

/// Start waiting jobs while there is room: requested images first, then
/// the ones ahead, newest first in each
fn pump() {
    let dropped: Vec<Rc<Job>> = with(|r| {
        let mut drop = Vec::new();
        r.queue.retain(|j| {
            let wanted = j.is_wanted();
            if !wanted {
                drop.push(j.clone());
            }
            wanted
        });
        drop
    });
    for job in dropped {
        job.drop_job();
    }
    loop {
        let job = with(|r| {
            if r.running >= MAX_RUNNING || r.queue.is_empty() {
                return None;
            }
            let pick = r.queue.iter().position(|j| !j.prefetch.get()).unwrap_or(0);
            r.queue.remove(pick)
        });
        match job {
            Some(job) => job.start(),
            None => break,
        }
    }
}

/// The waiting or running decoding of key, or a new one (queued)
fn job_get(path: &[u8], name: &[u8], size: &ImageDecodeSize) -> Rc<Job> {
    let key = cache_key(path, size);
    if let Some(job) = with(|r| r.jobs.get(&key).cloned()) {
        if !job.cancellable.is_cancelled() {
            return job;
        }
    }
    let job = Rc::new(Job {
        key: key.clone(),
        path: path.to_vec(),
        name: name.to_vec(),
        size: *size,
        cancellable: gio::Cancellable::new(),
        waiters: RefCell::new(Vec::new()),
        prefetch: Cell::new(false),
    });
    with(|r| {
        r.jobs.insert(key, job.clone());
        r.queue.push_front(job.clone());
    });
    job
}

/// Decode the image at path (name: its file name) for size; ready is called
/// on the main thread with the decoded image, never when cancellable was
/// cancelled. ready is dropped once the request is done or cancelled.
/// Main thread.
pub fn image_decode_async(
    path: &[u8],
    name: &[u8],
    size: &ImageDecodeSize,
    cancellable: Option<&gio::Cancellable>,
    ready: impl FnOnce(ImageDecoded) + 'static,
) {
    let job = job_get(path, name, size);
    let w = Rc::new(Waiter {
        ready: RefCell::new(Some(Box::new(ready))),
        cancellable: cancellable.cloned(),
        cancelled_id: Cell::new(None),
        dead: Cell::new(false),
    });
    job.waiters.borrow_mut().push(w.clone());
    if let Some(c) = cancellable {
        // Runs at once when already cancelled
        let (weak_w, weak_job): (Weak<Waiter>, Weak<Job>) = (Rc::downgrade(&w), Rc::downgrade(&job));
        let id = c.connect_cancelled_local(move |_| {
            if let Some(w) = weak_w.upgrade() {
                w.dead.set(true);
            }
            if let Some(job) = weak_job.upgrade() {
                job.check();
            }
        });
        w.cancelled_id.set(id);
    }
    pump();
}

/// Decode these images ahead into the cache, replacing the previous
/// prefetch: those no longer listed are cancelled. Main thread.
pub fn image_decode_prefetch(paths: &[&[u8]], size: &ImageDecodeSize) {
    let wanted: Vec<Rc<Job>> = paths.iter().map(|p| job_get(p, crate::glib::basename(p), size)).collect();
    let jobs: Vec<Rc<Job>> = with(|r| r.jobs.values().cloned().collect());
    for job in jobs {
        let keep = wanted.iter().any(|w| Rc::ptr_eq(w, &job));
        if job.prefetch.get() && !keep {
            job.prefetch.set(false);
            job.check();
        } else if keep {
            job.prefetch.set(true);
        }
    }
    pump();
}

/// The whole image, upright, at its own size (capped), or None. Blocking:
/// call it from a worker thread.
pub fn image_decode_whole(path: &[u8]) -> Option<gdk::Texture> {
    let mut exif: Option<ExifInfo> = None;
    let mut pix = None;
    if is_raw_photo_file(crate::glib::basename(path)) {
        pix = raw_preview(path, &mut exif);
    }
    if pix.is_none() {
        exif = exif_read_file(path);
        let file = path_from_bytes(path);
        if jpeg_file_too_large(&file) {
            return None;
        }
        if let Some((_, w, h)) = Pixbuf::file_info(&file).filter(|&(_, w, h)| w > 0 && h > 0) {
            let pixels = w as f64 * h as f64;
            pix = if pixels > MAX_DECODED_PIXELS {
                let scale = (MAX_DECODED_PIXELS / pixels).sqrt();
                Pixbuf::from_file_at_scale(
                    &file,
                    1.max((w as f64 * scale) as i32),
                    1.max((h as f64 * scale) as i32),
                    true,
                )
                .ok()
            } else {
                Pixbuf::from_file(&file).ok()
            };
        }
    }
    let pix = apply_orientation(pix?, exif.as_ref().map_or(0, |e| e.orientation));
    Some(texture_new_for_pixbuf(&pix))
}
