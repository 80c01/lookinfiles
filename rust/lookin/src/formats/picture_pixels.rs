//! Pictures decoded into the pixels a preview document shows
//! (formats/picture_pixels.rs): called in a worker thread, so that the view has
//! nothing left to decode.

#![forbid(unsafe_code)]

use crate::core::jpeg_size::jpeg_too_large;
use gtk4::cairo;
use gtk4::gdk_pixbuf::{Pixbuf, PixbufLoader};
use gtk4::glib::Bytes;
use gtk4::prelude::PixbufLoaderExt;

/// A picture as premultiplied ARGB32 (cairo's format)
pub struct PicturePixels {
    pub data: Bytes,
    pub width: i32,
    pub height: i32,
    pub stride: i32,
}

/// The surface of a picture; None over cairo's limits
pub fn pixbuf_surface(pix: &Pixbuf) -> Option<cairo::ImageSurface> {
    let (w, h) = (pix.width(), pix.height());
    let n = pix.n_channels() as usize;
    let stride = pix.rowstride() as usize;
    let alpha = pix.has_alpha();
    let src = pix.read_pixel_bytes();
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
    let dstride = surface.stride() as usize;
    {
        let mut dst = surface.data().ok()?;
        for y in 0..h as usize {
            for x in 0..w as usize {
                let at = y * stride + x * n;
                let Some(p) = src.get(at..at + n.min(4)) else { continue };
                let a = if alpha { p[3] as u32 } else { 255 };
                let (r, g, b) = (p[0] as u32 * a / 255, p[1] as u32 * a / 255, p[2] as u32 * a / 255);
                let px = (a << 24) | (r << 16) | (g << 8) | b;
                let d = y * dstride + x * 4;
                dst[d..d + 4].copy_from_slice(&px.to_ne_bytes());
            }
        }
    } // marked dirty here
    Some(surface)
}

/// An encoded picture (JPEG, PNG, WebP...) no wider than max_width; None if
/// it cannot be decoded
pub fn picture_decode(data: &[u8], max_width: i32) -> Option<PicturePixels> {
    if jpeg_too_large(data) {
        return None;
    }
    let loader = PixbufLoader::new();
    // A JPEG is scaled while it is decoded: much faster
    loader.connect_size_prepared(move |loader, w, h| {
        if max_width > 0 && w > max_width {
            let height = i64::from(h) * i64::from(max_width) / i64::from(w);
            loader.set_size(max_width, (height as i32).max(1));
        }
    });
    let written = loader.write(data).is_ok();
    if !(loader.close().is_ok() && written) {
        return None;
    }
    let surface = pixbuf_surface(&loader.pixbuf()?)?;
    let (width, height, stride) = (surface.width(), surface.height(), surface.stride());
    Some(PicturePixels { data: Bytes::from_owned(surface.take_data().ok()?), width, height, stride })
}
