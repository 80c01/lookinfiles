//! The preview of a file of tracks (preview/track_view.rs): the lines drawn
//! to scale, the profile of the heights, then the figures and the places.
//! Nothing is fetched: there is no map behind.

#![forbid(unsafe_code)]

use crate::formats::geo_track::{GeoData, GeoPoint, GeoStats};
use crate::gettext::tr;
use crate::glib;
use crate::preview::preview_doc::{count_text, DocTable, DocWriter};
use crate::theme::palette::{rgb, PAL_ACCENT_FG, PAL_ERROR, PAL_FG_SUBTLE, PAL_RULE, PAL_SUCCESS, PAL_WARNING};
use gtk4::cairo;
use gtk4::glib::Bytes;

const WIDTH: f64 = 800.0;
const MIN_HEIGHT: f64 = 240.0;
const MAX_HEIGHT: f64 = 640.0;
const PROFILE_HEIGHT: f64 = 140.0;
const MARGIN: f64 = 24.0;
/// Points drawn of a line at most: more fall on the same pixels
const MAX_DRAWN: usize = 20_000;
const MAX_PLACES: usize = 500;
/// Metres of a degree of latitude
const DEGREE: f64 = 111_195.0;

/// From the globe to the picture: flat, true to scale at its middle
struct Projection {
    west: f64,
    north: f64,
    /// Pixels for a degree of longitude, of latitude
    x: f64,
    y: f64,
    left: f64,
    top: f64,
    height: f64,
}

impl Projection {
    fn new(data: &GeoData) -> Projection {
        let bounds = |v: fn(&GeoPoint) -> f64| {
            data.points().map(v).fold((f64::MAX, f64::MIN), |(low, high), v| (low.min(v), high.max(v)))
        };
        let ((south, north), (west, east)) = (bounds(|p| p.lat), bounds(|p| p.lon));
        let shrink = ((south + north) / 2.0).to_radians().cos().max(0.01);
        // (a single place: a hundred metres around it)
        let (w, h) = (((east - west) * shrink).max(0.001), (north - south).max(0.001));
        let inner = WIDTH - 2.0 * MARGIN;
        let scale = (inner / w).min((MAX_HEIGHT - 2.0 * MARGIN) / h);
        let height = ((north - south) * scale + 2.0 * MARGIN).max(MIN_HEIGHT);
        Projection {
            west,
            north,
            x: scale * shrink,
            y: scale,
            left: (WIDTH - (east - west) * shrink * scale) / 2.0,
            top: (height - (north - south) * scale) / 2.0,
            height,
        }
    }

    fn at(&self, p: &GeoPoint) -> (f64, f64) {
        (self.left + (p.lon - self.west) * self.x, self.top + (self.north - p.lat) * self.y)
    }

    /// The length of the scale bar: a round number of metres, and its pixels
    fn bar(&self) -> (f64, f64) {
        let per_metre = self.y / DEGREE;
        let most = WIDTH / 4.0 / per_metre;
        let power = 10f64.powf(most.log10().floor());
        let metres = [5.0, 2.0, 1.0].iter().map(|n| n * power).find(|&m| m <= most).unwrap_or(power);
        (metres, metres * per_metre)
    }
}

fn set_color(cr: &cairo::Context, role: usize) {
    let (r, g, b) = rgb(role);
    cr.set_source_rgb(r, g, b);
}

fn dot(cr: &cairo::Context, (x, y): (f64, f64), radius: f64, role: usize) -> Result<(), cairo::Error> {
    set_color(cr, role);
    cr.new_path();
    cr.arc(x, y, radius, 0.0, std::f64::consts::TAU);
    cr.fill()
}

fn draw_map(cr: &cairo::Context, data: &GeoData, to: &Projection) -> Result<(), cairo::Error> {
    cr.set_line_join(cairo::LineJoin::Round);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_width(2.5);
    set_color(cr, PAL_ACCENT_FG);
    for line in &data.lines {
        let step = line.len().div_ceil(MAX_DRAWN).max(1);
        cr.new_path();
        for p in line.iter().step_by(step).chain(line.last()) {
            let (x, y) = to.at(p);
            cr.line_to(x, y);
        }
        cr.stroke()?;
    }
    for place in data.places.iter().take(MAX_PLACES) {
        dot(cr, to.at(&place.point), 4.0, PAL_WARNING)?;
    }
    if let Some((first, last)) =
        data.lines.first().and_then(|l| l.first()).zip(data.lines.last().and_then(|l| l.last()))
    {
        dot(cr, to.at(last), 5.0, PAL_ERROR)?;
        dot(cr, to.at(first), 5.0, PAL_SUCCESS)?;
    }
    let (_, pixels) = to.bar();
    set_color(cr, PAL_FG_SUBTLE);
    cr.set_line_width(2.0);
    let y = to.height - 8.0;
    cr.move_to(8.0, y - 5.0);
    cr.line_to(8.0, y);
    cr.line_to(8.0 + pixels, y);
    cr.line_to(8.0 + pixels, y - 5.0);
    cr.stroke()
}

/// The heights along the lines, from left to right by the distance
fn draw_profile(cr: &cairo::Context, data: &GeoData, stats: &GeoStats, top: f64) -> Result<(), cairo::Error> {
    let Some((low, high)) = stats.elevations else { return Ok(()) };
    let bottom = top + PROFILE_HEIGHT - 8.0;
    let scale = (PROFILE_HEIGHT - 16.0) / (high - low).max(10.0);
    let inner = WIDTH - 2.0 * MARGIN;
    let x_of = |walked: f64| MARGIN + walked / stats.length.max(1.0) * inner;
    let mut walked = 0.0;
    let (mut first, mut last) = (None, 0.0);
    cr.new_path();
    for line in &data.lines {
        let mut before: Option<&GeoPoint> = None;
        for p in line {
            walked += before.map_or(0.0, |b| b.distance(p));
            before = Some(p);
            if let Some(height) = p.elevation {
                last = x_of(walked);
                first.get_or_insert(last);
                cr.line_to(last, bottom - (height - low) * scale);
            }
        }
    }
    let Some(first) = first else { return Ok(()) };
    let curve = cr.copy_path()?;
    cr.line_to(last, bottom);
    cr.line_to(first, bottom);
    cr.close_path();
    let (r, g, b) = rgb(PAL_ACCENT_FG);
    cr.set_source_rgba(r, g, b, 0.2);
    cr.fill()?;
    cr.append_path(&curve);
    set_color(cr, PAL_ACCENT_FG);
    cr.set_line_width(1.5);
    cr.stroke()?;
    set_color(cr, PAL_RULE);
    cr.set_line_width(1.0);
    cr.move_to(MARGIN, bottom + 0.5);
    cr.line_to(WIDTH - MARGIN, bottom + 0.5);
    cr.stroke()
}

/// The picture, on a transparent background: the pixels, width, height, stride
fn draw(data: &GeoData, stats: &GeoStats, to: &Projection, zoom: f64) -> Option<(Bytes, i32, i32, i32)> {
    let has_profile = stats.elevations.is_some_and(|(low, high)| high > low);
    let height = to.height + if has_profile { PROFILE_HEIGHT } else { 0.0 };
    let (w, h) = ((WIDTH * zoom) as i32, (height * zoom) as i32);
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
    {
        let cr = cairo::Context::new(&surface).ok()?;
        cr.scale(zoom, zoom);
        draw_map(&cr, data, to).ok()?;
        if has_profile {
            draw_profile(&cr, data, stats, to.height).ok()?;
        }
    } // the context gone: the surface is ours alone
    let stride = surface.stride();
    Some((Bytes::from_owned(surface.take_data().ok()?), w, h, stride))
}

/// "850 m", "12.4 km"
fn length_text(metres: f64) -> String {
    if metres < 1000.0 {
        format!("{metres:.0} m")
    } else if metres < 100_000.0 {
        format!("{:.1} km", metres / 1000.0)
    } else {
        format!("{:.0} km", metres / 1000.0)
    }
}

fn duration_text(seconds: f64) -> String {
    let s = seconds as u64;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// The preview of tracks, below their title
pub fn track_view_append(doc: &mut DocWriter, data: &GeoData, zoom: f64) {
    let stats = data.stats();
    let zoom = if zoom > 0.0 { zoom.clamp(0.25, 3.0) } else { 1.0 };
    doc.set_paged(true); // + and - zoom its picture
    doc.set_image_zoom(zoom);
    let to = Projection::new(data);
    if let Some((pixels, w, h, stride)) = draw(data, &stats, &to, zoom) {
        doc.add_pixels(&pixels, w, h, stride, w);
        doc.append(b"\n");
        doc.note(&glib::printf_s(
            &tr("The bar is %s long. Start in green, end in red."),
            length_text(to.bar().0).as_bytes(),
        ));
        doc.append(b"\n");
    }
    if !data.names.is_empty() {
        let names = data.names.iter().take(20).cloned().collect::<Vec<_>>().join(" · ");
        doc.field(tr("Name").as_bytes(), names.as_bytes());
    }
    if !data.lines.is_empty() {
        doc.field(tr("Length").as_bytes(), length_text(stats.length).as_bytes());
        if let Some((up, down)) = stats.climb {
            doc.field(tr("Climb").as_bytes(), format!("+{up:.0} m / −{down:.0} m").as_bytes());
        }
        if let Some((low, high)) = stats.elevations {
            doc.field(tr("Heights").as_bytes(), format!("{low:.0} – {high:.0} m").as_bytes());
        }
        if let Some(date) = stats.start.and_then(|t| glib::format_local_time(t as i64, "%Y-%m-%d %H:%M")) {
            doc.field(tr("Start").as_bytes(), &date);
        }
        if let Some(duration) = stats.duration {
            doc.field(tr("Duration").as_bytes(), duration_text(duration).as_bytes());
            doc.field(tr("Average speed").as_bytes(), format!("{:.1} km/h", stats.length / duration * 3.6).as_bytes());
        }
        doc.field(tr("Lines").as_bytes(), &count_text(data.lines.len() as u64));
        doc.field(tr("Points").as_bytes(), &count_text(stats.points as u64));
    }
    if data.places.is_empty() {
        return;
    }
    let n = data.places.len();
    doc.section(&[tr("Places").as_bytes(), b" (", &count_text(n as u64), b")"].concat());
    let mut table = DocTable::new(3);
    table.set_max_cell_width(60);
    table.set_header(&[tr("Name"), tr("Latitude"), tr("Longitude")]);
    for p in data.places.iter().take(MAX_PLACES) {
        table.add_row(&[p.name.clone(), format!("{:.5}", p.point.lat), format!("{:.5}", p.point.lon)]);
    }
    doc.add_table(&table);
    if n > MAX_PLACES {
        doc.note(&glib::printf_s(&tr("\nShowing the first %s rows."), &count_text(MAX_PLACES as u64)));
    }
}
