//! Geometry of the minimap (widgets/minimap_geometry.rs)

#![forbid(unsafe_code)]

use crate::cmacros::clamp;

/// MINIMAP_MAX_SCALE, MINIMAP_MIN_SCALE
const MAX_SCALE: f64 = 0.25;
const MIN_SCALE: f64 = 0.125;

/// Where the minimap draws the content and its slider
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

/// The geometry at a fixed scale; false (and zeros) when there is none
pub fn minimap_geometry_compute_fixed(
    upper: f64,
    page: f64,
    value: f64,
    height: f64,
    scale: f64,
    g: &mut MinimapGeometry,
) -> bool {
    *g = MinimapGeometry::default();
    if upper <= 0.0 || height <= 0.0 || scale <= 0.0 {
        return false;
    }
    g.scale = scale;
    g.content = upper * scale;
    g.slider_height = cmin(page * scale, height);
    let range = max_value(upper, page);
    let ratio = if range > 0.0 { clamp(value / range, 0.0, 1.0) } else { 0.0 };
    g.offset = if g.content > height { ratio * (g.content - height) } else { 0.0 };
    g.slider_top = clamp(value, 0.0, range) * scale - g.offset;
    true
}

/// The geometry at the scale that fits height; false (and zeros) when
/// there is none
pub fn minimap_geometry_compute(upper: f64, page: f64, value: f64, height: f64, g: &mut MinimapGeometry) -> bool {
    if upper <= 0.0 || height <= 0.0 {
        *g = MinimapGeometry::default();
        return false;
    }
    let scale = clamp(height / upper, MIN_SCALE, MAX_SCALE);
    minimap_geometry_compute_fixed(upper, page, value, height, scale, g)
}

impl MinimapGeometry {
    /// The scroll value that puts the slider's top at slider_top
    pub fn value_for_slider(&self, upper: f64, page: f64, height: f64, slider_top: f64) -> f64 {
        let track = cmin(self.content, height) - self.slider_height;
        if track <= 0.0 {
            return 0.0;
        }
        clamp(slider_top / track, 0.0, 1.0) * max_value(upper, page)
    }

    /// The scroll value that centres the view on the minimap's y
    pub fn value_centered(&self, upper: f64, page: f64, y: f64) -> f64 {
        if self.scale <= 0.0 {
            return 0.0;
        }
        clamp((y + self.offset) / self.scale - page / 2.0, 0.0, max_value(upper, page))
    }
}
