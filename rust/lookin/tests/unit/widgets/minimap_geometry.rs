//! minimap_geometry: minimap scale, scroll and slider.

use crate::support::Suite;
use lookin::widgets::minimap_geometry::*;

pub const SUITE: Suite = Suite {
    name: "minimap_geometry",
    display: false,
    cases: &[
        ("short", short_document_is_not_blown_up),
        ("medium", medium_document_fits),
        ("long_scrolls", long_document_scrolls),
        ("slider_drag", slider_drag_round_trip),
        ("click_centers", click_centers_line),
        ("fixed_scale", fixed_scale_paged),
        ("nothing", nothing_to_show),
    ],
    ..Suite::BASE
};

// src/widgets/minimap_geometry.h
const MINIMAP_MAX_SCALE: f64 = 0.25;
const MINIMAP_MIN_SCALE: f64 = 0.125;

const EPS: f64 = 1e-6;

/// g_assert_cmpfloat_with_epsilon
fn close(a: f64, b: f64, eps: f64) {
    assert!((a - b).abs() < eps, "{a} != {b} (within {eps})");
}

fn compute(upper: f64, page: f64, value: f64, height: f64, g: &mut MinimapGeometry) -> bool {
    // SAFETY: g is a MinimapGeometry
    unsafe { minimap_geometry_compute(upper, page, value, height, g) != 0 }
}

fn compute_fixed(upper: f64, page: f64, value: f64, height: f64, scale: f64, g: &mut MinimapGeometry) -> bool {
    // SAFETY: g is a MinimapGeometry
    unsafe { minimap_geometry_compute_fixed(upper, page, value, height, scale, g) != 0 }
}

fn for_slider(g: &MinimapGeometry, upper: f64, page: f64, height: f64, top: f64) -> f64 {
    // SAFETY: g is a MinimapGeometry
    unsafe { minimap_geometry_value_for_slider(g, upper, page, height, top) }
}

fn centered(g: &MinimapGeometry, upper: f64, page: f64, y: f64) -> f64 {
    // SAFETY: g is a MinimapGeometry
    unsafe { minimap_geometry_value_centered(g, upper, page, y) }
}

fn short_document_is_not_blown_up() {
    let mut g = MinimapGeometry::default();
    assert!(compute(1000., 800., 0., 600., &mut g));
    close(g.scale, MINIMAP_MAX_SCALE, EPS);
    close(g.offset, 0., EPS);
    close(g.slider_height, 200., EPS);
}

fn medium_document_fits() {
    let mut g = MinimapGeometry::default();
    // 4000 px of content in a 600 px minimap: scale 0.15, no scrolling
    assert!(compute(4000., 800., 3200., 600., &mut g));
    close(g.scale, 0.15, EPS);
    close(g.offset, 0., EPS);
    close(g.slider_top + g.slider_height, 600., EPS);
}

fn long_document_scrolls() {
    let mut g = MinimapGeometry::default();
    // 100000 px at the minimum scale: 12500 px of minimap content
    assert!(compute(100000., 1000., 0., 600., &mut g));
    close(g.scale, MINIMAP_MIN_SCALE, EPS);
    close(g.offset, 0., EPS);
    close(g.slider_top, 0., EPS);
    // At the end: the last minimap pixel shows the end of the document
    assert!(compute(100000., 1000., 99000., 600., &mut g));
    close(g.offset, 12500. - 600., EPS);
    close(g.slider_top + g.slider_height, 600., EPS);
    // Half way: slider half way along its track
    assert!(compute(100000., 1000., 49500., 600., &mut g));
    close(g.slider_top, (600. - 125.) / 2.0, EPS);
}

fn slider_drag_round_trip() {
    let mut g = MinimapGeometry::default();
    for value in [0., 1234., 49500., 99000.] {
        compute(100000., 1000., value, 600., &mut g);
        let v = for_slider(&g, 100000., 1000., 600., g.slider_top);
        close(v, value, 1e-3);
    }
    compute(4000., 800., 1000., 600., &mut g);
    close(for_slider(&g, 4000., 800., 600., g.slider_top), 1000., 1e-3);
    // Dragged past the ends: clamped
    close(for_slider(&g, 4000., 800., 600., -50.), 0., EPS);
    close(for_slider(&g, 4000., 800., 600., 9999.), 3200., EPS);
}

fn click_centers_line() {
    let mut g = MinimapGeometry::default();
    compute(100000., 1000., 49500., 600., &mut g);
    // The line drawn at minimap y 300 is at document y (300 + offset) / scale
    let doc_y = (300. + g.offset) / g.scale;
    let v = centered(&g, 100000., 1000., 300.);
    close(v, doc_y - 500., EPS);
    // Near the top: clamped to 0
    compute(100000., 1000., 0., 600., &mut g);
    close(centered(&g, 100000., 1000., 10.), 0., EPS);
}

fn fixed_scale_paged() {
    let mut g = MinimapGeometry::default();
    // 10-page document (10000 px) with fixed scale 0.1
    assert!(compute_fixed(10000., 800., 0., 600., 0.1, &mut g));
    close(g.scale, 0.1, EPS);
    close(g.content, 1000., EPS);
    close(g.slider_height, 80., EPS);
    close(g.offset, 0., EPS);
    // Scrolled to the end
    assert!(compute_fixed(10000., 800., 9200., 600., 0.1, &mut g));
    close(g.offset, 400., EPS); // 1000 - 600
    close(g.slider_top + g.slider_height, 600., EPS);
}

fn nothing_to_show() {
    let mut g = MinimapGeometry::default();
    assert!(!compute(0., 800., 0., 600., &mut g));
    assert!(!compute(1000., 800., 0., 0., &mut g));
    close(centered(&g, 1000., 800., 10.), 0., EPS);
}
