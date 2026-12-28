//! geo_track: GPX, KML and GeoJSON files.

use crate::support::Suite;
use lookin::formats::geo_track::{geo_parse_json, geo_parse_xml, GeoData, GeoPoint};

pub const SUITE: Suite = Suite {
    name: "geo_track",
    display: false,
    cases: &[("gpx", gpx), ("kml", kml), ("geojson", geojson), ("stats", stats), ("damaged", damaged)],
    ..Suite::BASE
};

const GPX: &str = r#"<?xml version="1.0"?><gpx><metadata><name>File</name><time>2020-01-01T00:00:00Z</time></metadata>
<wpt lat="48.5" lon="2.5"><ele>12</ele><name>Fontaine</name></wpt>
<trk><name>Tour &amp; retour</name><trkseg>
<trkpt lat="48.0" lon="2.0"><ele>100</ele><time>2025-06-01T08:00:00Z</time></trkpt>
<trkpt lat="48.01" lon="2.0"><ele>103</ele></trkpt>
<trkpt lat="48.02" lon="2.0"><ele>120</ele></trkpt>
<trkpt lat="95" lon="2.0"/>
<trkpt lat="48.03" lon="2.0"><ele>90.5</ele><time>2025-06-01T09:30:00Z</time></trkpt>
</trkseg></trk></gpx>"#;

fn gpx() {
    let d = geo_parse_xml(GPX.as_bytes()).unwrap();
    assert_eq!(d.names, ["Tour & retour"]);
    assert_eq!((d.lines.len(), d.lines[0].len()), (1, 4)); // not the point outside the globe
    assert_eq!(d.lines[0][0].time, Some(1_748_764_800.0));
    assert_eq!((d.places[0].name.as_str(), d.places[0].point.elevation), ("Fontaine", Some(12.0)));
}

fn kml() {
    let text = r#"<kml xmlns:gx="x"><Document><name>Doc</name>
<Placemark><name>Cafe</name><Point><coordinates>2.5,48.5,3</coordinates></Point></Placemark>
<Placemark><name>Path</name><LineString><coordinates> 2,48,1 2.1,48.1,2
 2.2,48.2 </coordinates></LineString></Placemark>
<Placemark><name>Run</name><gx:Track><when>2025-06-01T08:00:00Z</when><when>2025-06-01T08:01:00Z</when>
<gx:coord>2 48 5</gx:coord><gx:coord>2 48.1 6</gx:coord></gx:Track></Placemark></Document></kml>"#;
    let d = geo_parse_xml(text.as_bytes()).unwrap();
    assert_eq!(d.names, ["Path", "Run"]);
    assert_eq!(d.lines.iter().map(Vec::len).collect::<Vec<_>>(), [3, 2]);
    assert_eq!((d.lines[0][0].lat, d.lines[0][0].lon, d.lines[0][2].elevation), (48.0, 2.0, None));
    assert_eq!(d.stats().duration, Some(60.0));
    assert_eq!((d.places[0].name.as_str(), d.places[0].point.lat), ("Cafe", 48.5));
}

fn geojson() {
    let text = r#"{"type":"FeatureCollection","features":[
{"type":"Feature","properties":{"name":"A"},"geometry":{"type":"LineString","coordinates":[[2,48],[2,49,10]]}},
{"type":"Feature","properties":null,"geometry":{"type":"Polygon","coordinates":[[[0,0],[1,0],[1,1],[0,0]]]}},
{"type":"Feature","geometry":null},
{"type":"Feature","properties":{"name":"P"},"geometry":{"type":"Point","coordinates":[3,4]}}]}"#;
    let d = geo_parse_json(text.as_bytes()).unwrap();
    assert_eq!(d.names, ["A"]);
    assert_eq!(d.lines.iter().map(Vec::len).collect::<Vec<_>>(), [2, 4]);
    assert_eq!((d.places[0].name.as_str(), d.places[0].point.lat, d.places[0].point.lon), ("P", 4.0, 3.0));
}

fn stats() {
    let s = geo_parse_xml(GPX.as_bytes()).unwrap().stats();
    assert_eq!(s.points, 4);
    assert!((s.length - 3335.8).abs() < 1.0, "{}", s.length); // 0.03 degree of a meridian
    assert_eq!(s.climb, Some((20.0, 29.5))); // the 3 m of the second point count with the next
    assert_eq!(s.elevations, Some((90.5, 120.0)));
    assert_eq!((s.start, s.duration), (Some(1_748_764_800.0), Some(5400.0)));
    let flat = GeoData { lines: vec![vec![GeoPoint::default(); 2]], ..Default::default() }.stats();
    assert_eq!((flat.length, flat.climb, flat.duration), (0.0, None, None));
}

fn damaged() {
    assert!(geo_parse_xml(b"").is_err());
    assert!(geo_parse_xml(b"<gpx></gpx>").is_err());
    assert!(geo_parse_json(b"{}").is_err());
    assert!(geo_parse_json(b"[1").is_err());
    assert!(geo_parse_json(br#"{"type":"Point","coordinates":["a"]}"#).is_err());
    // A track cut while it was written shows what it has
    let cut = GPX.find("<trkpt lat=\"48.03\"").unwrap();
    assert_eq!(geo_parse_xml(&GPX.as_bytes()[..cut]).unwrap().lines[0].len(), 3);
    for at in 0..GPX.len() {
        if GPX.is_char_boundary(at) {
            let _ = geo_parse_xml(&GPX.as_bytes()[..at]);
        }
    }
    let deep = format!("{}{}", r#"{"type":"GeometryCollection","geometries":["#.repeat(200), "]}".repeat(200));
    assert!(geo_parse_json(deep.as_bytes()).is_err());
}
