//! Geometry of the minimap (src/widgets/minimap_geometry.h)

use crate::cmacros::clamp;
use crate::glib::{Gboolean, FALSE, TRUE};

/// MINIMAP_MAX_SCALE, MINIMAP_MIN_SCALE
const MAX_SCALE: f64 = 0.25;
const MIN_SCALE: f64 = 0.125;

/// MinimapGeometry
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MinimapGeometry {
    pub scale: f64,
    pub content: f64,
    pub offset: f64,
    pub slider_top: f64,
    pub slider_height: f64,
}

fn max_value(upper: f64, page: f64) -> f64 {
    // MAX(0.0, upper - page)
    let d = upper - page;
    if 0.0 > d {
        0.0
    } else {
        d
    }
}

fn cmin(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// # Safety
/// `g` points to a MinimapGeometry.
#[no_mangle]
pub unsafe extern "C" fn minimap_geometry_compute_fixed(upper: f64, page: f64, value: f64, height: f64, scale: f64, g: *mut MinimapGeometry) -> Gboolean {
    *g = MinimapGeometry::default();
    if upper <= 0.0 || height <= 0.0 || scale <= 0.0 {
        return FALSE;
    }
    let g = &mut *g;
    g.scale = scale;
    g.content = upper * scale;
    g.slider_height = cmin(page * scale, height);
    let range = max_value(upper, page);
    let ratio = if range > 0.0 { clamp(value / range, 0.0, 1.0) } else { 0.0 };
    g.offset = if g.content > height { ratio * (g.content - height) } else { 0.0 };
    g.slider_top = clamp(value, 0.0, range) * scale - g.offset;
    TRUE
}

/// # Safety
/// `g` points to a MinimapGeometry.
#[no_mangle]
pub unsafe extern "C" fn minimap_geometry_compute(upper: f64, page: f64, value: f64, height: f64, g: *mut MinimapGeometry) -> Gboolean {
    if upper <= 0.0 || height <= 0.0 {
        *g = MinimapGeometry::default();
        return FALSE;
    }
    let scale = clamp(height / upper, MIN_SCALE, MAX_SCALE);
    minimap_geometry_compute_fixed(upper, page, value, height, scale, g)
}

/// # Safety
/// `g` points to a MinimapGeometry.
#[no_mangle]
pub unsafe extern "C" fn minimap_geometry_value_for_slider(g: *const MinimapGeometry, upper: f64, page: f64, height: f64, slider_top: f64) -> f64 {
    let g = &*g;
    let track = cmin(g.content, height) - g.slider_height;
    if track <= 0.0 {
        return 0.0;
    }
    clamp(slider_top / track, 0.0, 1.0) * max_value(upper, page)
}

/// # Safety
/// `g` points to a MinimapGeometry.
#[no_mangle]
pub unsafe extern "C" fn minimap_geometry_value_centered(g: *const MinimapGeometry, upper: f64, page: f64, y: f64) -> f64 {
    let g = &*g;
    if g.scale <= 0.0 {
        return 0.0;
    }
    clamp((y + g.offset) / g.scale - page / 2.0, 0.0, max_value(upper, page))
}
