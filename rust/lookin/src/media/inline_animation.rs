//! The pictures of a rendered document (Markdown, HTML, Org...): animated
//! GIF and WebP files play in place (see media/inline_animation.rs).
#![forbid(unsafe_code)]

use crate::media::animation::{animation_frames_load, lookin_animation_new};
use crate::media::image_utils::{fit_image_expect_animation, fit_image_new, fit_image_set_animation,
                                pixbuf_animated_file, texture_new_for_pixbuf};
use gtk4::gdk_pixbuf::Pixbuf;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;

/// Paintable for pix fitted to the width of view (fit_image_new()). A
/// pixbuf of image_from_file() from an animated file shows its first frame
/// while a worker thread decodes the others, then plays; the work stops
/// when the paintable is released. Main thread.
pub fn inline_image(pix: &Pixbuf, view: Option<&gtk4::TextView>) -> gtk4::gdk::Paintable {
    let fit = fit_image_new(&texture_new_for_pixbuf(pix), view);
    let Some(path) = pixbuf_animated_file(pix) else { return fit.upcast() };
    fit_image_expect_animation(&fit);
    let (width, height) = (pix.width(), pix.height());
    let cancellable = gio::Cancellable::new();
    let cancel = cancellable.clone();
    fit.add_weak_ref_notify_local(move || cancel.cancel());
    let load = gio::spawn_blocking(move || animation_frames_load(&path, width, height, Some(&cancellable)));
    let weak = fit.downgrade();
    // A result that is ready when cancelled is dropped here
    glib::MainContext::default().spawn_local(async move {
        if let (Ok(Some(frames)), Some(fit)) = (load.await, weak.upgrade()) {
            fit_image_set_animation(&fit, &lookin_animation_new(frames));
        }
    });
    fit.upcast()
}
