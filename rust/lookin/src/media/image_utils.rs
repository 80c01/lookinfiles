//! Image helpers shared by the previews and rich renderers (see
//! media/image_utils.rs). No AppData.
#![forbid(unsafe_code)]

use crate::core::jpeg_size::{jpeg_file_too_large, jpeg_too_large};
use crate::glib::{cstring, map_file, path_from_bytes};
use crate::gtk_glue::adopt;
use crate::media::webp_decoder::{webp_is_webp, WebpDecoder};
use gtk4::gdk;
use gtk4::gdk_pixbuf::{Colorspace, InterpType, Pixbuf, PixbufLoader};
use gtk4::glib;
use gtk4::glib::subclass::prelude::*;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::io::Read;
use std::sync::Mutex;

/// Images shown with fit_image_new() are decoded at most this wide (memory
/// bound), then drawn at the width of the view (FIT_IMAGE_MAX_WIDTH)
pub const FIT_IMAGE_MAX_WIDTH: i32 = 2560;

/// Texture with the pixels of a pixbuf (replaces gdk_texture_new_for_pixbuf(),
/// deprecated in GTK 4.20). Safe to call from a worker thread.
pub fn texture_new_for_pixbuf(pixbuf: &Pixbuf) -> gdk::Texture {
    // GdkPixbuf stores 8-bit RGB or RGBA (not premultiplied) rows
    let format = if pixbuf.has_alpha() { gdk::MemoryFormat::R8g8b8a8 } else { gdk::MemoryFormat::R8g8b8 };
    gdk::MemoryTexture::new(
        pixbuf.width(),
        pixbuf.height(),
        format,
        &pixbuf.read_pixel_bytes(),
        pixbuf.rowstride() as usize,
    )
    .upcast()
}

/// A pixbuf with a copy of RGBA pixels (w x h, rows of w * 4 bytes)
pub fn pixbuf_from_rgba(pixels: &[u8], w: i32, h: i32) -> Pixbuf {
    Pixbuf::from_bytes(&glib::Bytes::from(pixels), Colorspace::Rgb, true, 8, w, h, w * 4)
}

/// Decode an encoded image (PNG, JPEG...) scaled down to max_width pixels
/// (0: full size); None if it cannot be decoded
pub fn pixbuf_from_bytes(data: &[u8], max_width: i32) -> Option<Pixbuf> {
    if data.is_empty() || jpeg_too_large(data) {
        return None;
    }
    let loader = PixbufLoader::new();
    if loader.write(data).is_err() {
        let _ = loader.close();
        return None;
    }
    if loader.close().is_err() {
        return None;
    }
    let orig = loader.pixbuf()?;
    let (w, h) = (orig.width(), orig.height());
    if max_width > 0 && w > max_width {
        let new_h = 1.max((h as f64 * max_width as f64 / w as f64) as i32);
        orig.scale_simple(max_width, new_h, InterpType::Bilinear)
    } else {
        Some(orig)
    }
}

/// Image of a "data:image/...;base64," URI (pixbuf_from_bytes()); None if
/// the URI is not a base64 image (uri cut at a NUL)
pub fn image_from_data_uri(uri: &[u8], max_width: i32) -> Option<Pixbuf> {
    let uri = crate::glib::until_nul(uri);
    if !uri.starts_with(b"data:image/") {
        return None;
    }
    let comma = uri.iter().position(|&c| c == b',')?;
    uri[..comma].windows(7).position(|w| w == b";base64")?;
    let decoded = glib::base64_decode(&String::from_utf8_lossy(&uri[comma + 1..]));
    pixbuf_from_bytes(&decoded, max_width)
}

/// What image_local_file() asks (None: the plain test); set once at start
pub type ImageFileFunc = fn(&[u8]) -> Option<Vec<u8>>;

static IMAGE_FILE_FUNC: Mutex<Option<ImageFileFunc>> = Mutex::new(None);

pub fn image_file_set_func(func: Option<ImageFileFunc>) {
    *IMAGE_FILE_FUNC.lock().unwrap_or_else(|e| e.into_inner()) = func;
}

/// The local file to decode for the picture file a document names at path
/// (cut at a NUL), None when there is none: path itself when it is a
/// regular file, unless a function was set (a copy of a remote machine's
/// file)
pub fn image_local_file(path: &[u8]) -> Option<Vec<u8>> {
    let path = crate::glib::until_nul(path);
    let func = *IMAGE_FILE_FUNC.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = func {
        return f(path);
    }
    std::fs::metadata(path_from_bytes(path)).is_ok_and(|m| m.is_file()).then(|| path.to_vec())
}

/// First frame of a WebP file, decoded by libwebp
fn webp_still(path: &[u8], max_width: i32) -> Option<Pixbuf> {
    let data = map_file(&cstring(path)).ok()?;
    let mut webp = WebpDecoder::new(&data)?;
    webp.next_frame()?;
    let (w, h) = (webp.width(), webp.height());
    let canvas = pixbuf_from_rgba(webp.canvas(), w, h);
    if max_width > 0 && w > max_width {
        let scaled_h = 1.max((h as f64 * max_width as f64 / w as f64 + 0.5) as i32);
        canvas.scale_simple(max_width, scaled_h, InterpType::Bilinear)
    } else {
        Some(canvas)
    }
}

/// True when a file starting with head is of a format that may be animated
/// (GIF, WebP)
pub fn file_may_be_animated(head: &[u8]) -> bool {
    let gif = head.len() >= 6 && &head[..4] == b"GIF8";
    gif || webp_is_webp(head)
}

/// The pixbuf option naming the file it comes from (escaped: options are
/// UTF-8)
const ANIMATED_FILE_OPTION: &str = "x-lookin-animated-file";

/// The file a pixbuf of image_from_file() comes from when its format may be
/// animated (GIF, WebP), else None
pub fn pixbuf_animated_file(pix: &Pixbuf) -> Option<Vec<u8>> {
    let escaped = pix.option(ANIMATED_FILE_OPTION)?;
    glib::Uri::unescape_bytes(&escaped, None).ok().map(|b| b.to_vec())
}

/// Image file (path cut at a NUL) scaled down to max_width pixels (0: full
/// size), never scaled up; None if it cannot be read
pub fn image_from_file(path: &[u8], max_width: i32) -> Option<Pixbuf> {
    let path = crate::glib::until_nul(path);
    let file = path_from_bytes(path);
    let mut head = [0u8; 12];
    let mut len = 0usize;
    if let Ok(mut f) = std::fs::File::open(&file) {
        // (fread(): as many bytes as there are, up to 12)
        while len < head.len() {
            match f.read(&mut head[len..]) {
                Ok(0) | Err(_) => break,
                Ok(n) => len += n,
            }
        }
    }
    if jpeg_file_too_large(&file) {
        return None;
    }
    let pix = match Pixbuf::file_info(&file) {
        Some((_, w, _)) if w > 0 => {
            if max_width > 0 && w > max_width {
                Pixbuf::from_file_at_scale(&file, max_width, -1, true).ok()
            } else {
                Pixbuf::from_file(&file).ok()
            }
        }
        _ if webp_is_webp(&head[..len]) => webp_still(path, max_width),
        _ => None,
    }?;
    if file_may_be_animated(&head[..len]) {
        pix.set_option(ANIMATED_FILE_OPTION, &glib::Uri::escape_bytes(path, None));
    }
    Some(pix)
}

// Paintable showing a texture at its natural size, scaled down to the width
// of a text view (CSS "max-width: 100%")

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct LookinFitImage {
        pub texture: RefCell<Option<gdk::Texture>>,
        pub animation: RefCell<Option<gdk::Paintable>>, // drawn in place of the texture, or None
        pub animation_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub animated: Cell<bool>, // an animation is there or will come
        pub view: glib::WeakRef<gtk4::TextView>,
        pub width: Cell<i32>, // drawn width, updated outside of layout passes
        pub resize_id: RefCell<Option<glib::SourceId>>, // idle source updating width
        pub hadj: glib::WeakRef<gtk4::Adjustment>,
        pub hadj_handler: RefCell<Option<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LookinFitImage {
        const NAME: &'static str = "LookinFitImage";
        type Type = super::LookinFitImage;
        type ParentType = glib::Object;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for LookinFitImage {
        fn dispose(&self) {
            if let Some(id) = self.resize_id.take() {
                id.remove();
            }
            if let (Some(animation), Some(id)) = (self.animation.borrow().as_ref(), self.animation_handler.take()) {
                animation.disconnect(id);
            }
            self.animation.replace(None);
            if let (Some(hadj), Some(id)) = (self.hadj.upgrade(), self.hadj_handler.take()) {
                hadj.disconnect(id);
            }
            self.texture.replace(None);
        }
    }

    impl PaintableImpl for LookinFitImage {
        fn intrinsic_width(&self) -> i32 {
            self.width.get()
        }

        fn intrinsic_height(&self) -> i32 {
            let Some(texture) = self.texture.borrow().clone() else { return 1 };
            let (w, h) = (texture.width(), texture.height());
            1.max((h as f64 * self.width.get() as f64 / 1.max(w) as f64 + 0.5) as i32)
        }

        fn intrinsic_aspect_ratio(&self) -> f64 {
            let Some(texture) = self.texture.borrow().clone() else { return 0.0 };
            texture.width() as f64 / 1.max(texture.height()) as f64
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            if let Some(animation) = self.animation.borrow().as_ref() {
                animation.snapshot(snapshot, width, height);
                return;
            }
            let Some(texture) = self.texture.borrow().clone() else { return };
            let bounds = gtk4::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
            // Trilinear: smooth when a large screenshot is shrunk
            if let Some(snapshot) = snapshot.downcast_ref::<gtk4::Snapshot>() {
                snapshot.append_scaled_texture(&texture, gtk4::gsk::ScalingFilter::Trilinear, &bounds);
            }
        }

        fn flags(&self) -> gdk::PaintableFlags {
            if self.animated.get() {
                gdk::PaintableFlags::empty()
            } else {
                gdk::PaintableFlags::CONTENTS
            }
        }
    }

    impl LookinFitImage {
        /// Width that fits the view now
        pub fn fit_width(&self) -> i32 {
            let natural = self.texture.borrow().as_ref().map_or(0, |t| t.width());
            let Some(view) = self.view.upgrade() else { return natural };
            // Room for the text, less a pixel of slack so the line does not
            // wrap the image after itself
            let avail = view.width() - view.left_margin() - view.right_margin() - 2;
            if avail > 0 {
                natural.min(avail)
            } else {
                natural
            }
        }
    }
}

glib::wrapper! {
    pub struct LookinFitImage(ObjectSubclass<imp::LookinFitImage>) @implements gdk::Paintable;
}

/// An animation will come (called before the image is put in a text: GTK
/// then follows its changes)
pub fn fit_image_expect_animation(fit: &LookinFitImage) {
    fit.imp().animated.set(true);
}

/// Here is the animation: drawn in place of the texture
pub fn fit_image_set_animation(fit: &LookinFitImage, animation: &gdk::Paintable) {
    let imp = fit.imp();
    if imp.animation.borrow().is_some() {
        crate::glib::return_if_fail_warning("fit_image_set_animation", "fit->animation == NULL");
        return;
    }
    let weak = fit.downgrade();
    let id = animation.connect_invalidate_contents(move |_| {
        if let Some(fit) = weak.upgrade() {
            fit.invalidate_contents();
        }
    });
    imp.animation.replace(Some(animation.clone()));
    imp.animation_handler.replace(Some(id));
    imp.animated.set(true);
    fit.invalidate_contents();
}

fn fit_image_resize(fit: &LookinFitImage) {
    let imp = fit.imp();
    imp.resize_id.replace(None);
    let width = imp.fit_width();
    if width != imp.width.get() {
        imp.width.set(width);
        fit.invalidate_size();
    }
}

/// Paintable for a text view: the texture at its natural size, scaled down
/// to fit the width of view (None: natural size), following resizes like
/// CSS "max-width: 100%". Main thread.
pub fn fit_image_new(texture: &gdk::Texture, view: Option<&gtk4::TextView>) -> LookinFitImage {
    adopt();
    let fit: LookinFitImage = glib::Object::new();
    let imp = fit.imp();
    imp.texture.replace(Some(texture.clone()));
    if let Some(view) = view {
        imp.view.set(Some(view));
    }
    imp.width.set(imp.fit_width());
    if let Some(hadj) = view.and_then(|v| v.hadjustment()) {
        // The text view was resized (its horizontal page size is its width).
        // This runs inside its size allocation: resizing the image there
        // would invalidate the layout being validated (GTK aborts), so wait
        // for idle.
        let weak = fit.downgrade();
        let id = hadj.connect_notify_local(Some("page-size"), move |_, _| {
            let Some(fit) = weak.upgrade() else { return };
            if fit.imp().resize_id.borrow().is_some() {
                return;
            }
            let weak = fit.downgrade();
            let source = glib::idle_add_local_once(move || {
                if let Some(fit) = weak.upgrade() {
                    fit_image_resize(&fit);
                }
            });
            fit.imp().resize_id.replace(Some(source));
        });
        imp.hadj.set(Some(&hadj));
        imp.hadj_handler.replace(Some(id));
    }
    fit
}
