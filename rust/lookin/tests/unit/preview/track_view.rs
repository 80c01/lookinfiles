//! track_view: the drawing and figures of a track.

use crate::support::Suite;
use lookin::formats::geo_track::{GeoData, GeoPlace, GeoPoint};
use lookin::preview::preview_doc::{OwnedDoc, PreviewDoc};
use lookin::preview::track_view::track_view_append;

pub const SUITE: Suite = Suite {
    name: "track_view",
    display: false,
    cases: &[("track", track), ("place", place), ("extremes", extremes)],
    ..Suite::BASE
};

fn at(lat: f64, lon: f64, elevation: Option<f64>, time: Option<f64>) -> GeoPoint {
    GeoPoint { lat, lon, elevation, time }
}

fn show(data: &GeoData, zoom: f64) -> PreviewDoc {
    let mut doc = OwnedDoc::new();
    track_view_append(&mut doc.writer(), data, zoom);
    doc.into_inner()
}

fn track() {
    let line = vec![at(48.0, 2.0, Some(10.0), Some(0.0)), at(48.1, 2.0, Some(110.0), Some(3600.0))];
    let data = GeoData { names: vec!["Loop".into()], lines: vec![line], places: Vec::new() };
    let doc = show(&data, 0.0);
    for part in ["Loop", "11.1 km", "+100 m", "1:00:00", "11.1 km/h"] {
        assert!(doc.text.contains(part), "{part} in {}", doc.text);
    }
    let image = &doc.images[0];
    assert_eq!((image.width, image.height), (800, 640 + 140));
    assert!(image.data.iter().any(|&b| b != 0)); // something is drawn
    assert_eq!(show(&data, 2.0).images[0].width, 1600);
}

fn place() {
    let places = vec![GeoPlace { name: "Café".into(), point: at(48.5, 2.5, None, None) }];
    let doc = show(&GeoData { places, ..Default::default() }, 0.0);
    assert!(doc.text.contains("Café") && doc.text.contains("48.50000") && !doc.text.contains("km/h"));
    assert_eq!(doc.images[0].height, 240);
}

/// The poles, the whole globe, the same point twice
fn extremes() {
    for (a, b) in [((90.0, -180.0), (-90.0, 180.0)), ((90.0, 0.0), (90.0, 180.0)), ((1.0, 1.0), (1.0, 1.0))] {
        let line = vec![at(a.0, a.1, Some(0.0), None), at(b.0, b.1, Some(0.0), None)];
        let doc = show(&GeoData { lines: vec![line], ..Default::default() }, 0.0);
        assert_eq!(doc.images.len(), 1);
        assert!(!doc.text.contains("NaN") && !doc.text.contains("inf"), "{}", doc.text);
    }
}
