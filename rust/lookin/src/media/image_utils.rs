//! Image helpers shared by the previews and rich renderers (see
//! media/image_utils.rs). No AppData.

use crate::glib::return_if_fail_warning;
use crate::gtk_glue::adopt;
use crate::media::webp_decoder::{webp_decoder_free, webp_decoder_get_canvas, webp_decoder_get_height,
                                 webp_decoder_get_width, webp_decoder_new, webp_decoder_next_frame, webp_is_webp};
use gtk4::gdk;
use gtk4::gdk::ffi as gdkffi;
use gtk4::gdk_pixbuf::ffi as pixbuf;
use gtk4::glib;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::{FromGlibPtrFull, FromGlibPtrNone, IntoGlibPtr, ToGlibPtr};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, Ordering};

type GdkPixbuf = pixbuf::GdkPixbuf;
type Gboolean = gl::gboolean;
const FALSE: Gboolean = 0;

/// Images shown with fit_image_new() are decoded at most this wide (memory
/// bound), then drawn at the width of the view (FIT_IMAGE_MAX_WIDTH)
pub const FIT_IMAGE_MAX_WIDTH: c_int = 2560;

unsafe fn is_pixbuf(p: *mut GdkPixbuf) -> bool {
    !p.is_null() && gobject::g_type_check_instance_is_a(p.cast(), pixbuf::gdk_pixbuf_get_type()) != FALSE
}

/// Texture with the pixels of a pixbuf (replaces gdk_texture_new_for_pixbuf(),
/// deprecated in GTK 4.20). Safe to call from a worker thread.
///
/// # Safety
/// A pixbuf.
pub unsafe extern "C" fn texture_new_for_pixbuf(pixbuf: *mut GdkPixbuf) -> *mut gdkffi::GdkTexture {
    if !is_pixbuf(pixbuf) {
        return_if_fail_warning(c"texture_new_for_pixbuf", c"GDK_IS_PIXBUF(pixbuf)");
        return null_mut();
    }
    // GdkPixbuf stores 8-bit RGB or RGBA (not premultiplied) rows
    let format = if pixbuf::gdk_pixbuf_get_has_alpha(pixbuf) != FALSE {
        gdkffi::GDK_MEMORY_R8G8B8A8
    } else {
        gdkffi::GDK_MEMORY_R8G8B8
    };
    let bytes = pixbuf::gdk_pixbuf_read_pixel_bytes(pixbuf);
    let texture = gdkffi::gdk_memory_texture_new(pixbuf::gdk_pixbuf_get_width(pixbuf),
                                                 pixbuf::gdk_pixbuf_get_height(pixbuf), format, bytes,
                                                 pixbuf::gdk_pixbuf_get_rowstride(pixbuf) as usize);
    gl::g_bytes_unref(bytes);
    texture.cast()
}

/// Decode an encoded image (PNG, JPEG...) scaled down to max_width pixels
/// (0: full size); NULL if it cannot be decoded
///
/// # Safety
/// NULL or len bytes.
pub unsafe extern "C" fn pixbuf_from_bytes(data: *const u8, len: usize, max_width: c_int) -> *mut GdkPixbuf {
    if data.is_null() || len == 0 {
        return null_mut();
    }
    let loader = pixbuf::gdk_pixbuf_loader_new();
    let mut pix = null_mut();
    if pixbuf::gdk_pixbuf_loader_write(loader, data, len, null_mut()) != FALSE
        && pixbuf::gdk_pixbuf_loader_close(loader, null_mut()) != FALSE
    {
        let orig = pixbuf::gdk_pixbuf_loader_get_pixbuf(loader);
        if !orig.is_null() {
            let w = pixbuf::gdk_pixbuf_get_width(orig);
            let h = pixbuf::gdk_pixbuf_get_height(orig);
            if max_width > 0 && w > max_width {
                let new_h = 1.max((h as f64 * max_width as f64 / w as f64) as c_int);
                pix = pixbuf::gdk_pixbuf_scale_simple(orig, max_width, new_h, pixbuf::GDK_INTERP_BILINEAR);
            } else {
                pix = gobject::g_object_ref(orig.cast()).cast();
            }
        }
    } else {
        pixbuf::gdk_pixbuf_loader_close(loader, null_mut());
    }
    gobject::g_object_unref(loader.cast());
    pix
}

/// Image of a "data:image/...;base64," URI (pixbuf_from_bytes()); NULL if
/// the URI is not a base64 image
///
/// # Safety
/// NULL or a C string.
pub unsafe extern "C" fn pixbuf_from_data_uri(uri: *const c_char, max_width: c_int) -> *mut GdkPixbuf {
    if uri.is_null() || gl::g_str_has_prefix(uri, c"data:image/".as_ptr()) == FALSE {
        return null_mut();
    }
    let comma = libc::strchr(uri, b',' as c_int);
    if comma.is_null() || gl::g_strstr_len(uri, comma.offset_from(uri), c";base64".as_ptr()).is_null() {
        return null_mut();
    }
    let mut len = 0usize;
    let decoded = gl::g_base64_decode(comma.add(1), &mut len);
    let pix = pixbuf_from_bytes(decoded, len, max_width);
    gl::g_free(decoded.cast());
    pix
}

/// pixbuf_from_data_uri() of uri (cut at a NUL), for safe callers
pub fn image_from_data_uri(uri: &[u8], max_width: c_int) -> Option<gtk4::gdk_pixbuf::Pixbuf> {
    let c = crate::glib::cstring(uri);
    // SAFETY: a C string; the result is a new reference or NULL
    unsafe { Option::from_glib_full(pixbuf_from_data_uri(c.as_ptr(), max_width)) }
}

/// image_file_local() of path (cut at a NUL), for safe callers
pub fn image_local_file(path: &[u8]) -> Option<Vec<u8>> {
    let c = crate::glib::cstring(path);
    // SAFETY: a C string; the result is a new string or NULL
    unsafe { crate::glib::take(image_file_local(c.as_ptr())) }
}

/// pixbuf_from_file() of path (cut at a NUL), for safe callers
pub fn image_from_file(path: &[u8], max_width: c_int) -> Option<gtk4::gdk_pixbuf::Pixbuf> {
    let c = crate::glib::cstring(path);
    // SAFETY: a C string; the result is a new reference or NULL
    unsafe { Option::from_glib_full(pixbuf_from_file(c.as_ptr(), max_width)) }
}

/// What image_file_local() asks (NULL: the plain test); set once at start
pub type ImageFileFunc = Option<unsafe extern "C" fn(*const c_char) -> *mut c_char>;

static IMAGE_FILE_FUNC: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

/// # Safety
/// NULL or a function taking a C string and returning a new one or NULL.
pub unsafe extern "C" fn image_file_set_func(func: ImageFileFunc) {
    IMAGE_FILE_FUNC.store(func.map_or(null_mut(), |f| f as *mut c_void), Ordering::Relaxed);
}

/// The local file to decode for the picture file a document names at path,
/// NULL when there is none: path itself when it is a regular file, unless a
/// function was set (a copy of a remote machine's file). Caller frees.
///
/// # Safety
/// NULL or a C string.
pub unsafe extern "C" fn image_file_local(path: *const c_char) -> *mut c_char {
    if path.is_null() {
        return null_mut();
    }
    let func = IMAGE_FILE_FUNC.load(Ordering::Relaxed);
    if !func.is_null() {
        let f: unsafe extern "C" fn(*const c_char) -> *mut c_char = std::mem::transmute(func);
        return f(path);
    }
    if gl::g_file_test(path, gl::G_FILE_TEST_IS_REGULAR) != FALSE {
        gl::g_strdup(path)
    } else {
        null_mut()
    }
}

/// First frame of a WebP file, decoded by libwebp
unsafe fn webp_still(path: *const c_char, max_width: c_int) -> *mut GdkPixbuf {
    let mapped = gl::g_mapped_file_new(path, FALSE, null_mut());
    if mapped.is_null() {
        return null_mut();
    }
    let bytes = gl::g_mapped_file_get_bytes(mapped);
    gl::g_mapped_file_unref(mapped);
    let webp = webp_decoder_new(bytes.cast());
    gl::g_bytes_unref(bytes);
    let mut pix = null_mut();
    if !webp.is_null() && webp_decoder_next_frame(webp, null_mut()) != FALSE {
        let w = webp_decoder_get_width(webp);
        let h = webp_decoder_get_height(webp);
        let canvas = pixbuf::gdk_pixbuf_new_from_data(webp_decoder_get_canvas(webp), pixbuf::GDK_COLORSPACE_RGB,
                                                      1, 8, w, h, w * 4, None, null_mut());
        if max_width > 0 && w > max_width {
            let scaled_h = 1.max((h as f64 * max_width as f64 / w as f64 + 0.5) as c_int);
            pix = pixbuf::gdk_pixbuf_scale_simple(canvas, max_width, scaled_h, pixbuf::GDK_INTERP_BILINEAR);
        } else {
            pix = pixbuf::gdk_pixbuf_copy(canvas);
        }
        gobject::g_object_unref(canvas.cast());
    }
    webp_decoder_free(webp);
    pix
}

/// TRUE when a file starting with head is of a format that may be animated
/// (GIF, WebP)
///
/// # Safety
/// len bytes at head.
pub unsafe extern "C" fn file_may_be_animated(head: *const u8, len: usize) -> Gboolean {
    let gif = len >= 6 && std::slice::from_raw_parts(head, 4) == b"GIF8";
    (gif || webp_is_webp(head, len) != FALSE) as Gboolean
}

fn animated_file_quark() -> gl::GQuark {
    // SAFETY: a static string
    unsafe { gl::g_quark_from_static_string(c"lookin-animated-file".as_ptr()) }
}

/// The file a pixbuf of pixbuf_from_file() comes from when its format may
/// be animated (GIF, WebP), else NULL
///
/// # Safety
/// A pixbuf.
pub unsafe extern "C" fn pixbuf_animated_file(pix: *mut GdkPixbuf) -> *const c_char {
    gobject::g_object_get_qdata(pix.cast(), animated_file_quark()) as *const c_char
}

/// Image file scaled down to max_width pixels (0: full size), never scaled
/// up; NULL if it cannot be read
///
/// # Safety
/// NULL or a C string.
pub unsafe extern "C" fn pixbuf_from_file(path: *const c_char, max_width: c_int) -> *mut GdkPixbuf {
    let (mut w, mut h): (c_int, c_int) = (0, 0);
    if path.is_null() {
        return null_mut();
    }
    let mut head = [0u8; 12];
    let mut len = 0usize;
    let f = libc::fopen(path, c"rb".as_ptr());
    if !f.is_null() {
        len = libc::fread(head.as_mut_ptr().cast(), 1, head.len(), f);
        libc::fclose(f);
    }
    let pix = if pixbuf::gdk_pixbuf_get_file_info(path, &mut w, &mut h).is_null() || w <= 0 {
        if webp_is_webp(head.as_ptr(), len) != FALSE {
            webp_still(path, max_width)
        } else {
            null_mut()
        }
    } else if max_width > 0 && w > max_width {
        pixbuf::gdk_pixbuf_new_from_file_at_scale(path, max_width, -1, 1, null_mut())
    } else {
        pixbuf::gdk_pixbuf_new_from_file(path, null_mut())
    };
    if !pix.is_null() && file_may_be_animated(head.as_ptr(), len) != FALSE {
        gobject::g_object_set_qdata_full(pix.cast(), animated_file_quark(), gl::g_strdup(path).cast(),
                                         Some(gl::g_free));
    }
    pix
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
            // SAFETY: a GtkSnapshot, a live texture, a rect
            unsafe {
                gtk4::ffi::gtk_snapshot_append_scaled_texture(snapshot.as_ptr().cast(), texture.to_glib_none().0,
                                                              gtk4::gsk::ffi::GSK_SCALING_FILTER_TRILINEAR,
                                                              bounds.to_glib_none().0);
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

/// The GType of LookinFitImage (G_DECLARE_FINAL_TYPE)
pub extern "C" fn lookin_fit_image_get_type() -> glib::ffi::GType {
    use glib::translate::IntoGlib;
    LookinFitImage::static_type().into_glib()
}

unsafe fn fit_of(fit: *mut c_void) -> LookinFitImage {
    glib::Object::from_glib_none(fit.cast::<gobject::GObject>()).unsafe_cast()
}

/// An animation will come (called before the image is put in a text: GTK
/// then follows its changes)
///
/// # Safety
/// A LookinFitImage.
pub unsafe extern "C" fn fit_image_expect_animation(fit: *mut c_void) {
    fit_of(fit).imp().animated.set(true);
}

/// Here is the animation: drawn in place of the texture
///
/// # Safety
/// A LookinFitImage and a paintable.
pub unsafe extern "C" fn fit_image_set_animation(fit: *mut c_void, animation: *mut gdkffi::GdkPaintable) {
    let fit = fit_of(fit);
    let imp = fit.imp();
    if imp.animation.borrow().is_some() {
        return_if_fail_warning(c"fit_image_set_animation", c"fit->animation == NULL");
        return;
    }
    let animation: gdk::Paintable = glib::translate::from_glib_none(animation);
    let weak = fit.downgrade();
    let id = animation.connect_invalidate_contents(move |_| {
        if let Some(fit) = weak.upgrade() {
            fit.invalidate_contents();
        }
    });
    imp.animation.replace(Some(animation));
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
/// to fit the width of view (NULL view: natural size), following resizes
/// like CSS "max-width: 100%". Main thread.
///
/// # Safety
/// A texture; NULL or a text view.
pub unsafe extern "C" fn fit_image_new(texture: *mut gdkffi::GdkTexture, view: *mut gtk4::ffi::GtkTextView)
                                       -> *mut gdkffi::GdkPaintable {
    if texture.is_null() || gobject::g_type_check_instance_is_a(texture.cast(), gdkffi::gdk_texture_get_type()) == FALSE
    {
        return_if_fail_warning(c"fit_image_new", c"GDK_IS_TEXTURE(texture)");
        return null_mut();
    }
    adopt();
    let fit: LookinFitImage = glib::Object::new();
    let imp = fit.imp();
    imp.texture.replace(Some(glib::translate::from_glib_none(texture)));
    let view: Option<gtk4::TextView> = glib::translate::from_glib_none(view);
    if let Some(view) = view.as_ref() {
        imp.view.set(Some(view));
    }
    imp.width.set(imp.fit_width());
    if let Some(hadj) = view.as_ref().and_then(|v| v.hadjustment()) {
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
    fit.upcast::<gdk::Paintable>().into_glib_ptr()
}
