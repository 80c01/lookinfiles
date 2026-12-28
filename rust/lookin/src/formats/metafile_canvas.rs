//! What a Windows metafile draws, as SVG (formats/metafile_canvas.rs): the
//! state of a GDI drawing (pens, brushes, fonts, coordinates) and its
//! shapes. metafile.rs reads the records of both formats.

#![forbid(unsafe_code)]

use crate::formats::byte_source::Fields;
use crate::glib;
use gtk4::gdk_pixbuf::{self, prelude::PixbufLoaderExt};

/// The SVG written at most
const MAX_SVG: usize = 24 * 1024 * 1024;
const MAX_SAVED: usize = 256;

pub type Point = (f64, f64);

/// x' = a x + c y + e, y' = b x + d y + f
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix(pub [f64; 6]);

impl Matrix {
    pub const IDENTITY: Matrix = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    fn apply(&self, (x, y): Point) -> Point {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    /// self first, then other
    pub fn then(&self, other: &Matrix) -> Matrix {
        let [a, b, c, d, e, f] = self.0;
        let [g, h, i, j, k, l] = other.0;
        Matrix([a * g + b * i, a * h + b * j, c * g + d * i, c * h + d * j, e * g + f * i + k, e * h + f * j + l])
    }
}

/// The most points decoded for the bitmaps of a drawing
const MAX_POINTS: i64 = 100_000_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    pub family: String,
    /// Of a character when negative, of a line when not
    pub height: f64,
    pub weight: u32,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// Tenths of a degree, counterclockwise
    pub angle: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tool {
    /// Its colour, None: nothing is drawn; its width, its style
    Pen(Option<u32>, f64, u32),
    Brush(Option<u32>),
    Font(Font),
    /// A palette, a region: it only takes a number
    Other,
}

#[derive(Clone, Debug)]
pub struct State {
    pub pen: (Option<u32>, f64, u32),
    pub brush: Option<u32>,
    pub font: Font,
    pub text_color: u32,
    pub text_align: u32,
    pub winding: bool,
    pub world: Matrix,
    pub window: (Point, Point),
    pub viewport: (Point, Point),
    /// The coordinates follow the window and the viewport, or are fixed
    pub fixed_scale: Option<Point>,
    pub at: Point,
}

impl Default for State {
    fn default() -> Self {
        let font = Font {
            family: "sans-serif".to_owned(),
            height: 12.0,
            weight: 400,
            italic: false,
            underline: false,
            strike: false,
            angle: 0.0,
        };
        State {
            pen: (Some(0), 0.0, 0),
            brush: Some(0xff_ffff),
            font,
            text_color: 0,
            text_align: 0,
            winding: false,
            world: Matrix::IDENTITY,
            window: ((0.0, 0.0), (1.0, 1.0)),
            viewport: ((0.0, 0.0), (1.0, 1.0)),
            fixed_scale: Some((1.0, 1.0)),
            at: (0.0, 0.0),
        }
    }
}

#[derive(Default)]
pub struct Canvas {
    pub state: State,
    saved: Vec<State>,
    svg: String,
    /// The path being made, between its two records
    path: Option<String>,
    path_done: String,
    /// Something was drawn
    drawn: bool,
    /// The points of its bitmaps so far
    points: i64,
}

/// A colour of Windows (blue, green, red) as SVG writes it
fn color(c: u32) -> String {
    format!("#{:02x}{:02x}{:02x}", c & 0xff, (c >> 8) & 0xff, (c >> 16) & 0xff)
}

fn escape(text: &str) -> String {
    let kept = text.chars().filter(|c| !c.is_control());
    let kept: String = kept.collect();
    kept.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn number(v: f64) -> String {
    let v = if v.is_finite() { v.clamp(-1e7, 1e7) } else { 0.0 };
    let text = format!("{v:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

impl Canvas {
    fn map(&self) -> Matrix {
        let s = &self.state;
        let ((wx, wy), (ww, wh)) = s.window;
        let ((vx, vy), (vw, vh)) = s.viewport;
        let ratio = |v: f64, w: f64| if w == 0.0 { 1.0 } else { v / w };
        let (sx, sy) = s.fixed_scale.unwrap_or((ratio(vw, ww), ratio(vh, wh)));
        s.world.then(&Matrix([sx, 0.0, 0.0, sy, vx - wx * sx, vy - wy * sy]))
    }

    /// How much larger a length is drawn
    fn scale(&self) -> f64 {
        let [a, b, c, d, ..] = self.map().0;
        (a * d - b * c).abs().sqrt()
    }

    fn xy(&self, p: Point) -> String {
        let (x, y) = self.map().apply(p);
        format!("{} {}", number(x), number(y))
    }

    pub fn save(&mut self) {
        if self.saved.len() < MAX_SAVED {
            self.saved.push(self.state.clone());
        }
    }

    /// Back to a state saved: -1 is the last one, 1 the first
    pub fn restore(&mut self, n: i32) {
        let to = if n < 0 { self.saved.len() as i64 + i64::from(n) } else { i64::from(n) - 1 };
        if let Some(state) = usize::try_from(to).ok().and_then(|i| self.saved.get(i).cloned()) {
            self.state = state;
            self.saved.truncate(to as usize);
        }
    }

    pub fn select(&mut self, tool: &Tool) {
        match tool {
            Tool::Pen(color, width, style) => self.state.pen = (*color, *width, *style),
            Tool::Brush(color) => self.state.brush = *color,
            Tool::Font(font) => self.state.font = font.clone(),
            Tool::Other => {}
        }
    }

    /// The tools that every drawing has
    pub fn select_stock(&mut self, n: u32) {
        match n {
            0 => self.state.brush = Some(0xff_ffff),
            1 => self.state.brush = Some(0xc0_c0c0),
            2 => self.state.brush = Some(0x80_8080),
            3 => self.state.brush = Some(0x40_4040),
            4 => self.state.brush = Some(0),
            5 => self.state.brush = None,
            6 => self.state.pen = (Some(0xff_ffff), 0.0, 0),
            7 => self.state.pen = (Some(0), 0.0, 0),
            8 => self.state.pen = (None, 0.0, 0),
            _ => {}
        }
    }

    // --- Paths ---

    pub fn begin_path(&mut self) {
        self.path = Some(String::new());
    }

    pub fn end_path(&mut self) {
        self.path_done = self.path.take().unwrap_or_default();
    }

    pub fn close_figure(&mut self) {
        if let Some(path) = &mut self.path {
            path.push('Z');
        }
    }

    pub fn paint_path(&mut self, fill: bool, stroke: bool) {
        let path = std::mem::take(&mut self.path_done);
        self.emit(&path, fill, stroke);
    }

    /// Draws d, or adds it to the path being made
    fn shape(&mut self, d: &str, fill: bool) {
        match &mut self.path {
            Some(path) if path.len() < MAX_SVG => path.push_str(d),
            Some(_) => {}
            None => self.emit(d, fill, true),
        }
    }

    fn write(&mut self, element: &str) {
        if self.svg.len() + element.len() <= MAX_SVG {
            self.svg.push_str(element);
            self.svg.push('\n');
            self.drawn = true;
        }
    }

    fn emit(&mut self, d: &str, fill: bool, stroke: bool) {
        let brush = self.state.brush.filter(|_| fill);
        let (pen, width, style) = self.state.pen;
        let pen = pen.filter(|_| stroke);
        if d.is_empty() || (brush.is_none() && pen.is_none()) {
            return;
        }
        let mut element = format!("<path d=\"{d}\" fill=\"{}\"", brush.map_or("none".to_owned(), color));
        if brush.is_some() && !self.state.winding {
            element.push_str(" fill-rule=\"evenodd\"");
        }
        if let Some(pen) = pen {
            let w = (width * self.scale()).max(1.0);
            element.push_str(&format!(" stroke=\"{}\" stroke-width=\"{}\"", color(pen), number(w)));
            let dashes: &[f64] = match style & 15 {
                1 => &[3.0, 1.0],
                2 => &[1.0, 1.0],
                3 => &[3.0, 1.0, 1.0, 1.0],
                4 => &[3.0, 1.0, 1.0, 1.0, 1.0, 1.0],
                _ => &[],
            };
            if !dashes.is_empty() {
                let unit = w.max(2.0);
                let all: Vec<String> = dashes.iter().map(|n| number(n * unit)).collect();
                element.push_str(&format!(" stroke-dasharray=\"{}\"", all.join(" ")));
            }
            let cap = match style & 0xf00 {
                0x100 => "square",
                0x200 => "butt",
                _ => "round",
            };
            element.push_str(&format!(" stroke-linecap=\"{cap}\" stroke-linejoin=\"round\""));
        }
        element.push_str("/>");
        self.write(&element);
    }

    // --- Shapes ---

    fn points(&self, first: char, points: &[Point]) -> String {
        let mut d = String::new();
        for (i, p) in points.iter().enumerate() {
            d.push(if i == 0 { first } else { 'L' });
            d.push_str(&self.xy(*p));
        }
        d
    }

    pub fn polyline(&mut self, points: &[Point]) {
        let d = self.points('M', points);
        self.shape(&d, false);
    }

    pub fn polygons(&mut self, all: &[Vec<Point>]) {
        let d: String = all.iter().filter(|p| !p.is_empty()).map(|p| self.points('M', p) + "Z").collect();
        self.shape(&d, true);
    }

    pub fn move_to(&mut self, p: Point) {
        self.state.at = p;
        if self.path.is_some() {
            let d = self.points('M', &[p]);
            self.shape(&d, false);
        }
    }

    /// Lines from where the pen is
    pub fn lines_to(&mut self, points: &[Point]) {
        let Some(last) = points.last() else { return };
        let start = if self.path.as_ref().is_some_and(|p| !p.is_empty()) {
            String::new()
        } else {
            self.points('M', &[self.state.at])
        };
        let d = start + &self.points('L', points);
        self.shape(&d, false);
        self.state.at = *last;
    }

    fn curves(&self, points: &[Point]) -> String {
        points.chunks_exact(3).map(|c| format!("C{} {} {}", self.xy(c[0]), self.xy(c[1]), self.xy(c[2]))).collect()
    }

    /// A curve from its first point, or from where the pen is
    pub fn bezier(&mut self, points: &[Point], from_pen: bool) {
        let (start, rest) = if from_pen {
            (self.state.at, points)
        } else {
            let Some((first, rest)) = points.split_first() else { return };
            (*first, rest)
        };
        let joined = from_pen && self.path.as_ref().is_some_and(|p| !p.is_empty());
        let start = if joined { String::new() } else { self.points('M', &[start]) };
        let d = start + &self.curves(rest);
        self.shape(&d, false);
        if let Some(last) = rest.last().filter(|_| from_pen) {
            self.state.at = *last;
        }
    }

    pub fn rectangle(&mut self, a: Point, b: Point) {
        self.polygons(&[vec![a, (b.0, a.1), b, (a.0, b.1)]]);
    }

    pub fn round_rectangle(&mut self, a: Point, b: Point, corner: Point) {
        let (left, right) = (a.0.min(b.0), a.0.max(b.0));
        let (top, bottom) = (a.1.min(b.1), a.1.max(b.1));
        let (rx, ry) =
            ((corner.0.abs() / 2.0).min((right - left) / 2.0), (corner.1.abs() / 2.0).min((bottom - top) / 2.0));
        let quarter = std::f64::consts::FRAC_PI_2;
        let corners =
            [(left + rx, top + ry), (right - rx, top + ry), (right - rx, bottom - ry), (left + rx, bottom - ry)];
        let mut d = String::new();
        for (i, center) in corners.into_iter().enumerate() {
            let start = quarter * (i as f64 + 2.0);
            let arc = arc_points(center, (rx, ry), start, start + quarter);
            d.push_str(&self.points(if i == 0 { 'M' } else { 'L' }, &arc[..1]));
            d.push_str(&self.curves(&arc[1..]));
        }
        d.push('Z');
        self.shape(&d, true);
    }

    pub fn ellipse(&mut self, a: Point, b: Point) {
        let arc = arc_points(middle(a, b), ((b.0 - a.0) / 2.0, (b.1 - a.1) / 2.0), 0.0, std::f64::consts::TAU);
        let d = self.points('M', &arc[..1]) + &self.curves(&arc[1..]) + "Z";
        self.shape(&d, true);
    }

    /// A part of the ellipse in a box, between the directions of two
    /// points: open, closed by a line, or a slice
    pub fn arc(&mut self, a: Point, b: Point, start: Point, end: Point, close: ArcClose) {
        let center = middle(a, b);
        let radius = (((b.0 - a.0) / 2.0).abs(), ((b.1 - a.1) / 2.0).abs());
        if radius.0 == 0.0 || radius.1 == 0.0 {
            return;
        }
        let angle = |p: Point| ((p.1 - center.1) / radius.1).atan2((p.0 - center.0) / radius.0);
        // Counterclockwise on the screen, where y goes down
        let (from, mut to) = (angle(start), angle(end));
        if to >= from {
            to -= std::f64::consts::TAU;
        }
        let arc = arc_points(center, radius, from, to);
        let mut d = self.points('M', &arc[..1]) + &self.curves(&arc[1..]);
        match close {
            ArcClose::Open => {}
            ArcClose::Chord => d.push('Z'),
            ArcClose::Slice => d = d + &self.points('L', &[center]) + "Z",
        }
        self.shape(&d, close != ArcClose::Open);
    }

    // --- Texts and pictures ---

    pub fn text(&mut self, at: Point, text: &str) {
        let text = text.trim_end_matches(['\0', ' ']);
        if text.is_empty() {
            return;
        }
        let s = &self.state;
        let at = if s.text_align & 1 != 0 { s.at } else { at };
        let (x, y) = self.map().apply(at);
        let font = &s.font;
        let height = font.height.abs() * self.scale();
        // The height of a line holds what is over and under the letters
        let size = if font.height > 0.0 { height / 1.17 } else { height };
        let size = if size < 0.5 { 12.0 } else { size.min(5000.0) };
        let down = match s.text_align & 24 {
            24 => 0.0,
            8 => -0.21 * size,
            _ => 0.92 * size,
        };
        let anchor = match s.text_align & 6 {
            6 => "middle",
            2 => "end",
            _ => "start",
        };
        let mut element = format!(
            "<text x=\"{}\" y=\"{}\" font-family=\"{}\" font-size=\"{}\" fill=\"{}\" text-anchor=\"{anchor}\" xml:space=\"preserve\"",
            number(x),
            number(y + down),
            escape(&font.family),
            number(size),
            color(s.text_color),
        );
        if font.weight >= 600 {
            element.push_str(" font-weight=\"bold\"");
        }
        if font.italic {
            element.push_str(" font-style=\"italic\"");
        }
        let lines = [(font.underline, "underline"), (font.strike, "line-through")];
        let lines: Vec<&str> = lines.into_iter().filter(|l| l.0).map(|l| l.1).collect();
        if !lines.is_empty() {
            element.push_str(&format!(" text-decoration=\"{}\"", lines.join(" ")));
        }
        if font.angle != 0.0 {
            element.push_str(&format!(
                " transform=\"rotate({} {} {})\"",
                number(-font.angle / 10.0),
                number(x),
                number(y)
            ));
        }
        element.push_str(&format!(">{}</text>", escape(text)));
        self.write(&element);
    }

    /// A bitmap of Windows (its header, its colours, its points) in a box
    pub fn bitmap(&mut self, header: &[u8], bits: &[u8], a: Point, size: Point) {
        // The same bitmap may be drawn any number of times
        let Some((w, h)) = bitmap_size(header) else { return };
        self.points += w * h.abs();
        if self.points > MAX_POINTS {
            return;
        }
        let Some(png) = bitmap_png(header, bits) else { return };
        let (x1, y1) = self.map().apply(a);
        let (x2, y2) = self.map().apply((a.0 + size.0, a.1 + size.1));
        let data = glib::lossy(&glib::base64_encode(&png));
        self.write(&format!(
            "<image x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" preserveAspectRatio=\"none\" xlink:href=\"data:image/png;base64,{data}\"/>",
            number(x1.min(x2)),
            number(y1.min(y2)),
            number((x2 - x1).abs()),
            number((y2 - y1).abs()),
        ));
    }

    /// A box filled by an operation that needs no bitmap
    pub fn fill_box(&mut self, a: Point, size: Point, operation: u32) {
        let brush = match operation {
            0x00F0_0021 => self.state.brush,
            0x00FF_0062 => Some(0xff_ffff),
            0x0000_0042 => Some(0),
            _ => return,
        };
        let kept = (self.state.brush, self.state.pen);
        (self.state.brush, self.state.pen) = (brush, (None, 0.0, 0));
        self.rectangle(a, (a.0 + size.0, a.1 + size.1));
        (self.state.brush, self.state.pen) = kept;
    }

    /// The picture: the part of the plane that it shows, its size in pixels.
    /// None when nothing was drawn.
    pub fn finish(self, origin: Point, extent: Point, size: Point) -> Option<Vec<u8>> {
        if !self.drawn || extent.0 <= 0.0 || extent.1 <= 0.0 {
            return None;
        }
        // Between 1 and 4000 pixels, its shape kept
        let largest = size.0.max(size.1).max(1.0);
        let scale = if largest > 4000.0 { 4000.0 / largest } else { 1.0 };
        let head = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{}\" height=\"{}\" viewBox=\"{} {} {} {}\">\n",
            number((size.0 * scale).max(1.0)),
            number((size.1 * scale).max(1.0)),
            number(origin.0),
            number(origin.1),
            number(extent.0),
            number(extent.1),
        );
        Some((head + &self.svg + "</svg>\n").into_bytes())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ArcClose {
    Open,
    Chord,
    Slice,
}

fn middle(a: Point, b: Point) -> Point {
    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
}

/// The part of an ellipse between two angles: its first point, then the
/// points of its curves
fn arc_points(center: Point, radius: Point, from: f64, to: f64) -> Vec<Point> {
    let n = ((to - from).abs() / std::f64::consts::FRAC_PI_2).ceil().clamp(1.0, 4.0);
    let step = (to - from) / n;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let at = |x: f64, y: f64| (center.0 + radius.0 * x, center.1 + radius.1 * y);
    let mut all = vec![at(from.cos(), from.sin())];
    for i in 0..n as u32 {
        let a = from + step * f64::from(i);
        let b = a + step;
        all.push(at(a.cos() - k * a.sin(), a.sin() + k * a.cos()));
        all.push(at(b.cos() + k * b.sin(), b.sin() - k * b.cos()));
        all.push(at(b.cos(), b.sin()));
    }
    all
}

/// The bitmap as PNG. The compressed ones are read by gdk-pixbuf, whose BMP
/// module some systems do not install (Fedora).
fn bitmap_png(header: &[u8], bits: &[u8]) -> Option<Vec<u8>> {
    let pixbuf = match bitmap_pixels(header, bits) {
        Some((w, h, rgb)) => {
            let bytes = ::glib::Bytes::from_owned(rgb);
            gdk_pixbuf::Pixbuf::from_bytes(&bytes, gdk_pixbuf::Colorspace::Rgb, false, 8, w, h, w * 3)
        }
        None => bitmap_load(header, bits)?,
    };
    pixbuf.save_to_bufferv("png", &[]).ok()
}

/// The width and the height of a bitmap, negative when it starts by its top
fn bitmap_size(header: &[u8]) -> Option<(i64, i64)> {
    let f = Fields::le(header);
    let (w, h) = if f.u32(0)? == 12 {
        (i64::from(f.u16(4)?), i64::from(f.u16(6)?))
    } else {
        (i64::from(f.u32(4)? as i32), i64::from(f.u32(8)? as i32))
    };
    (w > 0 && h != 0 && w * h.abs() <= 40_000_000).then_some((w, h))
}

/// The points (RGB, 3 bytes each) of a bitmap that is not compressed, with
/// its width and height; None for another one, or one that is cut
pub fn bitmap_pixels(header: &[u8], bits: &[u8]) -> Option<(i32, i32, Vec<u8>)> {
    let f = Fields::le(header);
    let (w, h) = bitmap_size(header)?;
    let (width, height) = (w as usize, h.unsigned_abs() as usize);
    let size = f.u32(0)? as usize;
    // The oldest header has colours of 3 bytes
    let old = size == 12;
    let depth = if old { f.u16(10)? } else { f.u16(14)? } as usize;
    let compression = if old { 0 } else { f.u32(16)? };
    let masks = match (compression, depth) {
        (0, 1 | 4 | 8 | 24) => [0; 3],
        (0, 16) => [0x7c00, 0x3e0, 0x1f],
        (0, 32) => [0xff_0000, 0xff00, 0xff],
        // Its own: after the header of 40 bytes, inside the later ones
        (3, 16 | 32) => [f.u32(40)?, f.u32(44)?, f.u32(48)?],
        _ => return None,
    };
    let stride = (width * depth).div_ceil(32) * 4;
    if bits.len() < stride.checked_mul(height)? {
        return None;
    }
    let color = |i: usize| {
        let at = size.saturating_add(i * if old { 3 } else { 4 });
        header.get(at..at.saturating_add(3)).map_or([0; 3], |c| [c[2], c[1], c[0]])
    };
    let palette: Vec<[u8; 3]> = if depth <= 8 { (0..1 << depth).map(color).collect() } else { Vec::new() };
    let channel = |v: u32, mask: u32| {
        if mask == 0 {
            return 0;
        }
        let (value, most) = ((v & mask) >> mask.trailing_zeros(), mask >> mask.trailing_zeros());
        (u64::from(value) * 255 / u64::from(most)) as u8
    };
    let mut rgb = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        let line = if h < 0 { y } else { height - 1 - y };
        let row = &bits[line * stride..][..stride];
        for x in 0..width {
            let point = match depth {
                24 => [row[x * 3 + 2], row[x * 3 + 1], row[x * 3]],
                16 | 32 => {
                    let n = depth / 8;
                    let v = row[x * n..][..n].iter().rev().fold(0, |v, b| (v << 8) | u32::from(*b));
                    masks.map(|m| channel(v, m))
                }
                _ => {
                    let shift = 8 - depth - x * depth % 8;
                    palette[usize::from(row[x * depth / 8] >> shift) & ((1 << depth) - 1)]
                }
            };
            rgb.extend_from_slice(&point);
        }
    }
    Some((w as i32, height as i32, rgb))
}

/// The bitmap read by gdk-pixbuf, a file header put before it
fn bitmap_load(header: &[u8], bits: &[u8]) -> Option<gdk_pixbuf::Pixbuf> {
    bitmap_size(header)?; // before the decoder makes room for it
    let start = 14u32.checked_add(u32::try_from(header.len()).ok()?)?;
    let total = start.checked_add(u32::try_from(bits.len()).ok()?)?;
    let file = [b"BM", &total.to_le_bytes()[..], &[0; 4], &start.to_le_bytes(), header, bits].concat();
    let loader = gdk_pixbuf::PixbufLoader::new();
    let ok = loader.write(&file).is_ok();
    let closed = loader.close().is_ok();
    loader.pixbuf().filter(|_| ok && closed)
}
