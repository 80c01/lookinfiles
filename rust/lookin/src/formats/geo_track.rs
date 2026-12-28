//! Tracks and places (GPX, KML, GeoJSON): the lines and points of a file,
//! their length, climb and duration (formats/geo_track.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::formats::json_view::JsonValue;
use crate::formats::zip_xml::{xml_attr, xml_local};
use crate::gettext::tr;
use crate::glib::{self, MarkupFlow, MarkupHandler};

/// Radius of the Earth, in metres
const EARTH: f64 = 6_371_008.8;
/// A climb counts once it is above the noise of a GPS, in metres
const CLIMB_NOISE: f64 = 5.0;
/// Points kept at most
const MAX_POINTS: usize = 2_000_000;
const MAX_PLACES: usize = 10_000;
const MAX_DEPTH: u32 = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GeoPoint {
    pub lat: f64,
    pub lon: f64,
    pub elevation: Option<f64>,
    /// Unix time, in seconds
    pub time: Option<f64>,
}

impl GeoPoint {
    /// None outside the globe
    fn new(lat: f64, lon: f64) -> Option<GeoPoint> {
        let valid = (-90.0..=90.0).contains(&lat) && (-360.0..=360.0).contains(&lon);
        valid.then_some(GeoPoint { lat, lon, elevation: None, time: None })
    }

    /// The distance to another point, in metres
    pub fn distance(&self, to: &GeoPoint) -> f64 {
        let (a, b) = (self.lat.to_radians(), to.lat.to_radians());
        let (dlat, dlon) = (b - a, (to.lon - self.lon).to_radians());
        let h = (dlat / 2.0).sin().powi(2) + a.cos() * b.cos() * (dlon / 2.0).sin().powi(2);
        2.0 * EARTH * h.sqrt().min(1.0).asin()
    }
}

/// A named point
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GeoPlace {
    pub name: String,
    pub point: GeoPoint,
}

/// What a file of tracks holds
#[derive(Debug, Default, PartialEq)]
pub struct GeoData {
    /// The names of the tracks
    pub names: Vec<String>,
    pub lines: Vec<Vec<GeoPoint>>,
    pub places: Vec<GeoPlace>,
}

/// Length in metres, climb and descent (None without elevations), and
/// duration in seconds, of the lines
#[derive(Debug, Default, PartialEq)]
pub struct GeoStats {
    pub points: usize,
    pub length: f64,
    pub climb: Option<(f64, f64)>,
    /// The lowest and highest points
    pub elevations: Option<(f64, f64)>,
    pub start: Option<f64>,
    pub duration: Option<f64>,
}

impl GeoData {
    fn n_points(&self) -> usize {
        self.lines.iter().map(Vec::len).sum()
    }

    /// Each point of the lines, then the places
    pub fn points(&self) -> impl Iterator<Item = &GeoPoint> {
        self.lines.iter().flatten().chain(self.places.iter().map(|p| &p.point))
    }

    fn finish(mut self) -> Result<GeoData, ParseError> {
        // A line of one point is a place without a name
        for line in std::mem::take(&mut self.lines) {
            match line.as_slice() {
                [] => {}
                [one] => self.places.push(GeoPlace { point: *one, ..Default::default() }),
                _ => self.lines.push(line),
            }
        }
        if self.lines.is_empty() && self.places.is_empty() {
            return Err(tr("no track nor place found").into());
        }
        Ok(self)
    }

    pub fn stats(&self) -> GeoStats {
        let mut stats = GeoStats { points: self.n_points(), ..Default::default() };
        let (mut up, mut down, mut climbs) = (0.0, 0.0, false);
        for line in &self.lines {
            stats.length += line.windows(2).map(|w| w[0].distance(&w[1])).sum::<f64>();
            // From the last height kept: a change below the noise waits
            let mut kept: Option<f64> = None;
            for height in line.iter().filter_map(|p| p.elevation) {
                let (low, high) = stats.elevations.unwrap_or((height, height));
                stats.elevations = Some((low.min(height), high.max(height)));
                match kept {
                    Some(from) if (height - from).abs() < CLIMB_NOISE => {}
                    Some(from) => {
                        climbs = true;
                        if height > from {
                            up += height - from;
                        } else {
                            down += from - height;
                        }
                        kept = Some(height);
                    }
                    None => kept = Some(height),
                }
            }
        }
        stats.climb = (climbs || stats.elevations.is_some()).then_some((up, down));
        let times = || self.lines.iter().flatten().filter_map(|p| p.time);
        stats.start = times().reduce(f64::min);
        stats.duration = stats.start.zip(times().reduce(f64::max)).map(|(a, b)| b - a).filter(|&d| d > 0.0);
        stats
    }
}

fn parse_number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// "2025-06-01T08:30:00Z" as a Unix time
fn parse_time(text: &str) -> Option<f64> {
    let utc = gtk4::glib::TimeZone::utc();
    let date = gtk4::glib::DateTime::from_iso8601(text.trim(), Some(&utc)).ok()?;
    Some(date.to_unix() as f64 + f64::from(date.microsecond()) / 1e6)
}

/// "lon,lat,elevation" of KML
fn parse_tuple(text: &str, separator: impl Fn(char) -> bool) -> Option<GeoPoint> {
    let mut numbers = text.split(separator).map(parse_number);
    let (lon, lat) = (numbers.next()??, numbers.next()??);
    let elevation = numbers.next().flatten();
    Some(GeoPoint { elevation, ..GeoPoint::new(lat, lon)? })
}

/// The reader of GPX and KML: both at once, their elements differ
#[derive(Default)]
struct XmlReader {
    data: GeoData,
    /// The local names of the open elements
    open: Vec<Vec<u8>>,
    text: Vec<u8>,
    /// The point being read (GPX)
    point: Option<GeoPoint>,
    /// The name of the place or placemark being read
    name: String,
    /// The dates of a gx:Track (KML), given apart from its points
    times: Vec<Option<f64>>,
}

impl XmlReader {
    fn parent_is(&self, name: &[u8]) -> bool {
        self.open.last().is_some_and(|n| n == name)
    }

    fn add_place(&mut self, point: GeoPoint) {
        if self.data.places.len() < MAX_PLACES {
            self.data.places.push(GeoPlace { name: std::mem::take(&mut self.name), point });
        }
    }
}

impl MarkupHandler for XmlReader {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        let name = xml_local(name);
        self.text.clear();
        match name {
            b"trkseg" | b"rte" | b"Track" => {
                self.data.lines.push(Vec::new());
                self.times.clear();
            }
            b"trkpt" | b"rtept" | b"wpt" => {
                let number = |n: &[u8]| xml_attr(attrs, n).and_then(|v| parse_number(&glib::lossy(v)));
                self.point = number(b"lat").zip(number(b"lon")).and_then(|(lat, lon)| GeoPoint::new(lat, lon));
                self.name.clear();
            }
            b"Placemark" => self.name.clear(),
            _ => {}
        }
        self.open.push(name.to_vec());
        if self.data.lines.last().is_some_and(|l| l.len() > MAX_POINTS) {
            return MarkupFlow::Stop;
        }
        MarkupFlow::Go
    }

    fn end(&mut self, _name: &[u8]) -> MarkupFlow {
        let name = self.open.pop().unwrap_or_default();
        let text = glib::lossy(&std::mem::take(&mut self.text));
        let text = text.trim();
        match name.as_slice() {
            b"ele" => {
                if let Some(p) = self.point.as_mut() {
                    p.elevation = parse_number(text);
                }
            }
            b"time" => {
                if let Some(p) = self.point.as_mut() {
                    p.time = parse_time(text);
                }
            }
            b"trkpt" | b"rtept" => {
                if let (Some(p), Some(line)) = (self.point.take(), self.data.lines.last_mut()) {
                    line.push(p);
                }
            }
            b"wpt" => {
                if let Some(p) = self.point.take() {
                    self.add_place(p);
                }
            }
            b"name" if !text.is_empty() => {
                if self.parent_is(b"trk") || self.parent_is(b"rte") {
                    self.data.names.push(text.to_owned());
                } else if self.parent_is(b"wpt") || self.parent_is(b"Placemark") {
                    self.name = text.to_owned();
                }
            }
            b"coordinates" => {
                let points = text.split_whitespace().filter_map(|t| parse_tuple(t, |c| c == ','));
                let points: Vec<GeoPoint> = points.take(MAX_POINTS).collect();
                if self.parent_is(b"Point") {
                    if let Some(p) = points.first() {
                        self.add_place(*p);
                    }
                } else {
                    if !self.name.is_empty() {
                        self.data.names.push(std::mem::take(&mut self.name));
                    }
                    self.data.lines.push(points);
                }
            }
            b"when" => self.times.push(parse_time(text)),
            b"coord" => {
                if let (Some(p), Some(line)) = (parse_tuple(text, char::is_whitespace), self.data.lines.last_mut()) {
                    let time = self.times.get(line.len()).copied().flatten();
                    line.push(GeoPoint { time, ..p });
                }
            }
            b"Track" if !self.name.is_empty() => self.data.names.push(std::mem::take(&mut self.name)),
            _ => {}
        }
        MarkupFlow::Go
    }

    fn text(&mut self, text: &[u8], _element: &[u8]) -> MarkupFlow {
        self.text.extend_from_slice(text);
        MarkupFlow::Go
    }
}

/// The tracks of a GPX or KML file; what was read of a damaged one
pub fn geo_parse_xml(xml: &[u8]) -> Result<GeoData, ParseError> {
    let xml = xml.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(xml);
    let mut reader = XmlReader::default();
    let parsed = glib::markup_parse(xml, 0, &mut reader);
    let data = reader.data.finish();
    match (data, parsed) {
        (Err(_), Err(e)) => Err(ParseError::from(e.message().to_owned())),
        (data, _) => data,
    }
}

/// A position of GeoJSON: [lon, lat, elevation]
fn json_point(v: &JsonValue) -> Option<GeoPoint> {
    let (lon, lat) = (v.item(0)?.number(), v.item(1)?.number());
    Some(GeoPoint { elevation: v.item(2).map(JsonValue::number), ..GeoPoint::new(lat, lon)? })
}

fn json_items(v: &JsonValue) -> impl Iterator<Item = &JsonValue> {
    (0..v.len()).filter_map(|i| v.item(i))
}

fn json_text(v: Option<&JsonValue>) -> String {
    v.and_then(JsonValue::string).map(|t| glib::lossy(&t)).unwrap_or_default()
}

fn read_geometry(v: &JsonValue, name: &str, data: &mut GeoData, depth: u32) {
    if depth > MAX_DEPTH {
        return;
    }
    let kind = json_text(v.get(b"type"));
    match kind.as_str() {
        "FeatureCollection" => {
            v.get(b"features").into_iter().flat_map(json_items).for_each(|f| read_geometry(f, "", data, depth + 1));
            return;
        }
        "Feature" => {
            let name = v.get(b"properties").map(|p| json_text(p.get(b"name").or_else(|| p.get(b"title"))));
            if let Some(g) = v.get(b"geometry") {
                read_geometry(g, &name.unwrap_or_default(), data, depth + 1);
            }
            return;
        }
        "GeometryCollection" => {
            let all = v.get(b"geometries").into_iter().flat_map(json_items);
            all.for_each(|g| read_geometry(g, name, data, depth + 1));
            return;
        }
        _ => {}
    }
    let Some(at) = v.get(b"coordinates") else { return };
    let line = |v: &JsonValue| json_items(v).filter_map(json_point).collect::<Vec<_>>();
    let place = |point| GeoPlace { name: name.to_owned(), point };
    match kind.as_str() {
        "Point" => data.places.extend(json_point(at).map(place)),
        "MultiPoint" => data.places.extend(line(at).into_iter().map(place)),
        "LineString" => data.lines.push(line(at)),
        "MultiLineString" | "Polygon" => data.lines.extend(json_items(at).map(line)),
        "MultiPolygon" => data.lines.extend(json_items(at).flat_map(json_items).map(line)),
        _ => return,
    }
    if !name.is_empty() && !kind.ends_with("Point") {
        data.names.push(name.to_owned());
    }
}

/// The lines and places of a GeoJSON file
pub fn geo_parse_json(text: &[u8]) -> Result<GeoData, ParseError> {
    let mut data = GeoData::default();
    read_geometry(&*JsonValue::parse(text)?, "", &mut data, 0);
    data.finish()
}
