//! Export the Canvas page as a picture (canvas/canvas_export.rs): the
//! blocks on the page surface, as drawn (theme colours, on the page
//! background), cropped to them with a margin. PNG at twice the page
//! scale, or SVG.

use crate::canvas::canvas_geometry::CanvasRect;
use crate::canvas::canvas_item::{canvas_item_bounds, canvas_item_of};
use crate::gettext::tr;
use crate::theme::palette::{palette_rgb, PAL_BG_VIEW};
use gtk4::cairo;
use gtk4::glib::translate::ToGlibPtr;
use gtk4::prelude::*;
use std::path::Path;

const EXPORT_MARGIN: i32 = 24;
const PNG_SCALE: f64 = 2.0;

/// The bounds of the block of the surface's child c, if it is one
fn block_bounds(c: &gtk4::Widget) -> Option<CanvasRect> {
    // SAFETY: a live widget of the page; its item (if any) lives as long
    // as it, read here only
    unsafe {
        let it = canvas_item_of(c.to_glib_none().0);
        if it.is_null() {
            return None;
        }
        let mut b = CanvasRect { x: 0, y: 0, w: 0, h: 0 };
        canvas_item_bounds(it, &mut b);
        Some(b)
    }
}

/// Box around the blocks on the surface; None when there is none
fn blocks_box(surface: &gtk4::Widget) -> Option<(i32, i32, i32, i32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    let mut c = surface.first_child();
    while let Some(w) = c {
        if let Some(b) = block_bounds(&w) {
            x0 = x0.min(b.x);
            y0 = y0.min(b.y);
            x1 = x1.max(b.x.wrapping_add(b.w));
            y1 = y1.max(b.y.wrapping_add(b.h));
        }
        c = w.next_sibling();
    }
    if x0 == i32::MAX {
        return None;
    }
    let x = x0.wrapping_sub(EXPORT_MARGIN).max(0);
    let y = y0.wrapping_sub(EXPORT_MARGIN).max(0);
    Some((x, y, x1.wrapping_add(EXPORT_MARGIN).wrapping_sub(x), y1.wrapping_add(EXPORT_MARGIN).wrapping_sub(y)))
}

fn failed(message: &str) -> gtk4::glib::Error {
    gtk4::glib::Error::new(gtk4::gio::IOErrorEnum::Failed, message)
}

/// Draws the page on target (scaled, moved to the blocks' box)
fn draw(target: &cairo::Surface, node: &gtk4::gsk::RenderNode, scale: f64, x: i32, y: i32)
        -> Result<(), cairo::Error> {
    let cr = cairo::Context::new(target)?;
    cr.scale(scale, scale);
    let (r, g, b) = palette_rgb(PAL_BG_VIEW as i32);
    cr.set_source_rgb(r, g, b);
    cr.paint()?;
    cr.translate(-x as f64, -y as f64);
    node.draw(&cr);
    Ok(())
}

/// Write the picture of surface (a page shown in the window) to path; an
/// error when the page is empty or cannot be drawn
pub fn canvas_export_picture(surface: &gtk4::Widget, path: &Path, svg: bool) -> Result<(), gtk4::glib::Error> {
    let Some((x, y, w, h)) = blocks_box(surface) else {
        return Err(failed(&tr("The canvas is empty.").to_string_lossy()));
    };
    // The page as drawn on screen, at its own scale (not the view's zoom)
    let paintable = gtk4::WidgetPaintable::new(Some(surface));
    let snapshot = gtk4::Snapshot::new();
    paintable.snapshot(&snapshot, surface.width() as f64, surface.height() as f64);
    let Some(node) = snapshot.to_node() else {
        return Err(failed(&tr("The canvas is not shown.").to_string_lossy()));
    };

    let result = if svg {
        cairo::SvgSurface::new(w as f64, h as f64, Some(path)).and_then(|target| {
            draw(&target, &node, 1.0, x, y)?;
            target.finish();
            target.status()
        })
    } else {
        cairo::ImageSurface::create(cairo::Format::ARgb32, (w as f64 * PNG_SCALE) as i32, (h as f64 * PNG_SCALE) as i32)
            .and_then(|target| {
                draw(&target, &node, PNG_SCALE, x, y)?;
                let mut file = std::fs::File::create(path).map_err(|_| cairo::Error::WriteError)?;
                target.write_to_png(&mut file).map_err(|_| cairo::Error::WriteError)?;
                target.finish();
                target.status()
            })
    };
    result.map_err(|e| failed(&e.to_string()))
}
