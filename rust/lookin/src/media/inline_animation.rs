//! The pictures of a rendered document (Markdown, HTML, Org...): animated
//! GIF and WebP files play in place (see media/inline_animation.rs).

use crate::media::animation::{animation_frames_free, animation_frames_load, lookin_animation_new, AnimationFrames};
use crate::media::image_utils::{fit_image_expect_animation, fit_image_new, fit_image_set_animation,
                                pixbuf_animated_file, texture_new_for_pixbuf};
use gtk4::gdk::ffi as gdkffi;
use gtk4::gdk_pixbuf::ffi as pixbuf;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

struct Request {
    path: *mut c_char,
    width: c_int,
    height: c_int,
}

unsafe extern "C" fn request_free(data: *mut c_void) {
    let rq = Box::from_raw(data as *mut Request);
    gl::g_free(rq.path.cast());
}

unsafe extern "C" fn frames_free(data: *mut c_void) {
    animation_frames_free(data as *mut AnimationFrames);
}

unsafe extern "C" fn load_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 cancellable: *mut gio::GCancellable) {
    let rq = &*(data as *const Request);
    let frames = animation_frames_load(rq.path, rq.width, rq.height, cancellable);
    gio::g_task_return_pointer(task, frames.cast(), Some(frames_free));
}

unsafe extern "C" fn on_loaded(_source: *mut gobject::GObject, result: *mut gio::GAsyncResult, data: *mut c_void) {
    let weak = data as *mut gobject::GWeakRef;
    let fit = gobject::g_weak_ref_get(weak);
    let frames = gio::g_task_propagate_pointer(result.cast(), null_mut()) as *mut AnimationFrames;
    if !frames.is_null() && !fit.is_null() {
        let animation = lookin_animation_new(frames); // takes the frames
        fit_image_set_animation(fit.cast(), animation);
        gobject::g_object_unref(animation.cast());
    } else {
        animation_frames_free(frames);
    }
    if !fit.is_null() {
        gobject::g_object_unref(fit);
    }
    gobject::g_weak_ref_clear(weak);
    gl::g_free(weak.cast());
}

unsafe extern "C" fn cancel_and_unref(cancellable: *mut c_void) {
    gio::g_cancellable_cancel(cancellable.cast());
    gobject::g_object_unref(cancellable.cast());
}

/// inline_image_new() for safe callers
pub fn inline_image(pix: &gtk4::gdk_pixbuf::Pixbuf, view: Option<&gtk4::TextView>) -> gtk4::gdk::Paintable {
    use gtk4::glib::translate::{from_glib_full, ToGlibPtr};
    // SAFETY: a pixbuf, NULL or a view; the paintable is a new reference
    unsafe { from_glib_full(inline_image_new(pix.to_glib_none().0, view.to_glib_none().0)) }
}

/// Paintable for pix fitted to the width of view (fit_image_new()). A
/// pixbuf of pixbuf_from_file() from an animated file shows its first frame
/// while a worker thread decodes the others, then plays; the work stops
/// when the paintable is released. Main thread.
///
/// # Safety
/// A pixbuf; NULL or a text view.
pub unsafe extern "C" fn inline_image_new(pix: *mut pixbuf::GdkPixbuf, view: *mut gtk4::ffi::GtkTextView)
                                          -> *mut gdkffi::GdkPaintable {
    let texture = texture_new_for_pixbuf(pix);
    let paintable = fit_image_new(texture, view);
    gobject::g_object_unref(texture.cast());
    let path = pixbuf_animated_file(pix);
    if path.is_null() {
        return paintable;
    }
    let fit = paintable.cast::<c_void>();
    fit_image_expect_animation(fit);
    let rq = Box::new(Request { path: gl::g_strdup(path), width: pixbuf::gdk_pixbuf_get_width(pix),
                                height: pixbuf::gdk_pixbuf_get_height(pix) });
    let cancellable = gio::g_cancellable_new();
    gobject::g_object_set_data_full(fit.cast(), c"lookin-animation-load".as_ptr(), cancellable.cast(),
                                    Some(cancel_and_unref));
    let weak = gl::g_malloc0(std::mem::size_of::<gobject::GWeakRef>()) as *mut gobject::GWeakRef;
    gobject::g_weak_ref_init(weak, fit.cast());
    let task = gio::g_task_new(null_mut(), cancellable, Some(on_loaded), weak.cast());
    // A result that is ready when cancelled is freed by on_loaded()
    gio::g_task_set_check_cancellable(task, 0);
    gio::g_task_set_task_data(task, Box::into_raw(rq).cast(), Some(request_free));
    gio::g_task_run_in_thread(task, Some(load_thread));
    gobject::g_object_unref(task.cast());
    paintable
}
