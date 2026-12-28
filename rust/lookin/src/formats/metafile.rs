//! Windows metafiles (.emf, .wmf), the drawings of Office documents, turned
//! into SVG (formats/metafile.rs): the records of both formats.
//! metafile_canvas.rs draws what they ask. A file that only has the records
//! of EMF+ shows nothing.

#![forbid(unsafe_code)]

use super::byte_source::Fields;
use super::metafile_canvas::{ArcClose, Canvas, Font, Matrix, Point, Tool};
use crate::glib;

const MAX_RECORDS: usize = 1_000_000;
const MAX_TOOLS: usize = 65_536;
/// The start of a WMF file that says its size
const PLACEABLE: &[u8] = b"\xD7\xCD\xC6\x9A";

/// Whether the bytes are those of a metafile
pub fn is_metafile(data: &[u8]) -> bool {
    is_emf(data) || is_wmf(data)
}

fn is_emf(data: &[u8]) -> bool {
    data.starts_with(b"\x01\0\0\0") && data.get(40..44) == Some(b" EMF")
}

fn is_wmf(data: &[u8]) -> bool {
    data.starts_with(PLACEABLE)
        || (matches!(data.get(..4), Some(b"\x01\0\x09\0" | b"\x02\0\x09\0"))
            && matches!(data.get(4..6), Some(b"\0\x01" | b"\0\x03")))
}

/// A picture of a document as it can be decoded: SVG for a metafile, None
/// for one that shows nothing. name is that of its part.
pub fn decodable(name: &[u8], data: Vec<u8>) -> Option<Vec<u8>> {
    let named = [b".emf", b".wmf"].iter().any(|e| name.to_ascii_lowercase().ends_with(*e));
    if named || is_metafile(&data) {
        return metafile_to_svg(&data, 1.0);
    }
    Some(data)
}

/// The drawing as SVG, zoom times its size; None when it is damaged or
/// draws nothing
pub fn metafile_to_svg(data: &[u8], zoom: f64) -> Option<Vec<u8>> {
    if is_emf(data) {
        emf(data, zoom)
    } else if is_wmf(data) {
        wmf(data, zoom)
    } else {
        None
    }
}

fn font(height: f64, angle: f64, weight: u32, style: [u8; 3], family: String) -> Tool {
    Tool::Font(Font {
        family: if family.is_empty() { "sans-serif".to_owned() } else { family },
        height,
        weight,
        italic: style[0] != 0,
        underline: style[1] != 0,
        strike: style[2] != 0,
        angle,
    })
}

fn pen(style: u32, width: f64, color: u32) -> Tool {
    Tool::Pen((style & 15 != 5).then_some(color & 0xff_ffff), width, style)
}

fn brush(style: u32, color: u32) -> Tool {
    // A pattern has the colour of its lines, or grey for a bitmap
    match style {
        1 => Tool::Brush(None),
        0 | 2 => Tool::Brush(Some(color & 0xff_ffff)),
        _ => Tool::Brush(Some(0xc0_c0c0)),
    }
}

// --- EMF ---

struct Record<'a>(Fields<'a>);

impl Record<'_> {
    fn int(&self, at: usize) -> Option<f64> {
        self.0.u32(at).map(|v| f64::from(v as i32))
    }

    fn float(&self, at: usize) -> Option<f64> {
        self.0.u32(at).map(|v| f64::from(f32::from_bits(v)))
    }

    fn point(&self, at: usize) -> Option<Point> {
        Some((self.int(at)?, self.int(at + 4)?))
    }

    /// n points of 32 or 16 bits
    fn points(&self, at: usize, n: usize, short: bool) -> Option<Vec<Point>> {
        let size = if short { 4 } else { 8 };
        self.0.data.get(at..at.checked_add(n.checked_mul(size)?)?)?;
        let short_int = |at: usize| self.0.u16(at).map(|v| f64::from(v as i16));
        let one = |i: usize| {
            let at = at + i * size;
            if short {
                Some((short_int(at)?, short_int(at + 2)?))
            } else {
                self.point(at)
            }
        };
        (0..n).map(one).collect()
    }

    /// Several lists of points, their lengths first
    fn lists(&self, short: bool) -> Option<Vec<Vec<Point>>> {
        let n = self.0.u32(24)? as usize;
        self.0.data.get(32..32usize.checked_add(n.checked_mul(4)?)?)?;
        let mut at = 32 + n * 4;
        let mut all = Vec::new();
        for i in 0..n {
            let len = self.0.u32(32 + i * 4)? as usize;
            all.push(self.points(at, len, short)?);
            at += len * if short { 4 } else { 8 };
        }
        Some(all)
    }

    fn matrix(&self, at: usize) -> Option<Matrix> {
        let mut m = [0.0; 6];
        for (i, v) in m.iter_mut().enumerate() {
            *v = self.float(at + i * 4)?;
        }
        Some(Matrix(m))
    }

    fn part(&self, at: usize, len: usize) -> Option<&[u8]> {
        self.0.data.get(at..at.checked_add(len)?)
    }

    fn text(&self, wide: bool) -> Option<String> {
        let (n, at) = (self.0.u32(44)? as usize, self.0.u32(48)? as usize);
        Some(if wide { utf16(self.part(at, n.checked_mul(2)?)?) } else { latin(self.part(at, n)?) })
    }
}

fn utf16(data: &[u8]) -> String {
    let units = data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0);
    char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')).collect()
}

/// Text of the code page of western Windows
fn latin(data: &[u8]) -> String {
    let data = data.split(|b| *b == 0).next().unwrap_or(&[]);
    glib::convert(data, "UTF-8", "WINDOWS-1252").map_or_else(|| glib::lossy(data), |t| glib::lossy(&t))
}

fn emf(data: &[u8], zoom: f64) -> Option<Vec<u8>> {
    let head = Record(Fields::le(data));
    let ((left, top), (right, bottom)) = (head.point(8)?, head.point(16)?);
    let ((frame_left, frame_top), (frame_right, frame_bottom)) = (head.point(24)?, head.point(32)?);
    let (device, millimeters) = (head.point(72)?, head.point(80)?);
    let per_mm = |v: f64, mm: f64| if mm > 0.0 && v > 0.0 { v / mm } else { 96.0 / 25.4 };
    let dots = (per_mm(device.0, millimeters.0), per_mm(device.1, millimeters.1));
    let mut c = Canvas::default();
    let mut tools: Vec<Option<Tool>> = Vec::new();
    let mut at = 0usize;
    for _ in 0..MAX_RECORDS {
        let f = Fields::le(data.get(at..)?);
        let (Some(kind), Some(size)) = (f.u32(0), f.u32(4)) else { break };
        let size = size as usize;
        if kind == 14 || size < 8 {
            break;
        }
        let Some(body) = data.get(at..at.saturating_add(size)) else { break };
        at += size;
        // (a damaged record is passed over)
        let _ = emf_record(&mut c, &mut tools, kind, &Record(Fields::le(body)), dots);
    }
    let (width, height) = ((frame_right - frame_left) / 100.0, (frame_bottom - frame_top) / 100.0);
    let pixels = 96.0 / 25.4 * zoom;
    // The frame says what is shown, or else what was drawn
    if width > 0.0 && height > 0.0 {
        let origin = (frame_left / 100.0 * dots.0, frame_top / 100.0 * dots.1);
        return c.finish(origin, (width * dots.0, height * dots.1), (width * pixels, height * pixels));
    }
    let extent = (right - left + 1.0, bottom - top + 1.0);
    c.finish((left, top), extent, (extent.0 * zoom, extent.1 * zoom))
}

fn emf_record(c: &mut Canvas, tools: &mut Vec<Option<Tool>>, kind: u32, r: &Record, dots: Point) -> Option<()> {
    let count = || r.0.u32(24).map(|n| n as usize);
    let set = |tools: &mut Vec<Option<Tool>>, tool: Tool| {
        let i = r.0.u32(8)? as usize;
        if i < MAX_TOOLS {
            tools.resize(tools.len().max(i + 1), None);
            tools[i] = Some(tool);
        }
        Some(())
    };
    match kind {
        // Curves and lines, of 32 then of 16 bits
        2 | 85 => c.bezier(&r.points(28, count()?, kind > 80)?, false),
        3 | 86 => c.polygons(&[r.points(28, count()?, kind > 80)?]),
        4 | 87 => c.polyline(&r.points(28, count()?, kind > 80)?),
        5 | 88 => c.bezier(&r.points(28, count()?, kind > 80)?, true),
        6 | 89 => c.lines_to(&r.points(28, count()?, kind > 80)?),
        7 | 90 => r.lists(kind > 80)?.iter().for_each(|p| c.polyline(p)),
        8 | 91 => c.polygons(&r.lists(kind > 80)?),
        9 => c.state.window.1 = r.point(8)?,
        10 => c.state.window.0 = r.point(8)?,
        11 => c.state.viewport.1 = r.point(8)?,
        12 => c.state.viewport.0 = r.point(8)?,
        17 => {
            // Points, tenths of a millimetre... : y goes up but for points
            let unit = |mm: f64| Some((dots.0 * mm, -dots.1 * mm));
            c.state.fixed_scale = match r.0.u32(8)? {
                2 => unit(0.1),
                3 => unit(0.01),
                4 => unit(0.254),
                5 => unit(0.0254),
                6 => unit(25.4 / 1440.0),
                7 | 8 => None,
                _ => Some((1.0, 1.0)),
            };
        }
        19 => c.state.winding = r.0.u32(8)? == 2,
        22 => c.state.text_align = r.0.u32(8)?,
        24 => c.state.text_color = r.0.u32(8)? & 0xff_ffff,
        27 => c.move_to(r.point(8)?),
        33 => c.save(),
        34 => c.restore(r.0.u32(8)? as i32),
        35 => c.state.world = r.matrix(8)?,
        36 => {
            let m = r.matrix(8)?;
            c.state.world = match r.0.u32(32)? {
                1 => Matrix::IDENTITY,
                2 => m.then(&c.state.world),
                3 => c.state.world.then(&m),
                _ => m,
            };
        }
        37 => {
            let i = r.0.u32(8)?;
            if i & 0x8000_0000 != 0 {
                c.select_stock(i & 0x7fff_ffff);
            } else if let Some(Some(tool)) = tools.get(i as usize) {
                c.select(tool);
            }
        }
        38 => set(tools, pen(r.0.u32(12)?, r.int(16)?, r.0.u32(24)?))?,
        39 => set(tools, brush(r.0.u32(12)?, r.0.u32(16)?))?,
        // A pen that is a brush, its style and its colour
        95 => set(tools, pen(r.0.u32(28)?, r.int(32)?, r.0.u32(40)?))?,
        82 => {
            let style = [r.0.u8(32)?, r.0.u8(33)?, r.0.u8(34)?];
            let family = utf16(r.part(40, 64).or_else(|| r.part(40, r.0.data.len().checked_sub(40)?))?);
            set(tools, font(r.int(12)?, r.int(20)?, r.0.u32(28)?, style, family))?;
        }
        40 => {
            if let Some(tool) = tools.get_mut(r.0.u32(8)? as usize) {
                *tool = None;
            }
        }
        42 => c.ellipse(r.point(8)?, r.point(16)?),
        43 => c.rectangle(r.point(8)?, r.point(16)?),
        44 => c.round_rectangle(r.point(8)?, r.point(16)?, r.point(24)?),
        45..=47 => {
            let close = [ArcClose::Open, ArcClose::Chord, ArcClose::Slice][kind as usize - 45];
            c.arc(r.point(8)?, r.point(16)?, r.point(24)?, r.point(32)?, close);
        }
        54 => c.lines_to(&[r.point(8)?]),
        59 => c.begin_path(),
        60 => c.end_path(),
        61 => c.close_figure(),
        62 => c.paint_path(true, false),
        63 => c.paint_path(true, true),
        64 => c.paint_path(false, true),
        83 | 84 => c.text(r.point(36)?, &r.text(kind == 84)?),
        // Bitmaps: where, how large, the operation, the header, the points
        76 | 77 | 81 | 114 => {
            let (at, places, size) = match kind {
                81 => (r.point(24)?, 48, r.point(72)?),
                _ => (r.point(24)?, 84, r.point(32)?),
            };
            let operation = if kind == 81 { 0 } else { r.0.u32(40)? };
            let [head, head_len, bits, bits_len] = [0, 4, 8, 12].map(|i| r.0.u32(places + i).unwrap_or(0) as usize);
            if head_len == 0 {
                c.fill_box(at, size, operation);
            } else {
                c.bitmap(r.part(head, head_len)?, r.part(bits, bits_len)?, at, size);
            }
        }
        _ => {}
    }
    Some(())
}

// --- WMF ---

/// The words of a record: the arguments are in it from the last to the first
struct Words<'a>(Fields<'a>);

impl Words<'_> {
    fn int(&self, i: usize) -> Option<f64> {
        self.0.u16(i * 2).map(|v| f64::from(v as i16))
    }

    /// y then x
    fn point(&self, i: usize) -> Option<Point> {
        Some((self.int(i + 1)?, self.int(i)?))
    }

    fn points(&self, i: usize, n: usize) -> Option<Vec<Point>> {
        self.0.data.get(i * 2..(i * 2).checked_add(n.checked_mul(4)?)?)?;
        (0..n).map(|k| Some((self.int(i + k * 2)?, self.int(i + k * 2 + 1)?))).collect()
    }

    fn text(&self, i: usize, n: usize) -> Option<String> {
        Some(latin(self.0.data.get(i * 2..(i * 2).checked_add(n)?)?))
    }
}

fn wmf(data: &[u8], zoom: f64) -> Option<Vec<u8>> {
    let head = Words(Fields::le(data));
    let placeable = data.starts_with(PLACEABLE);
    let frame =
        if placeable { Some(((head.int(3)?, head.int(4)?), (head.int(5)?, head.int(6)?), head.int(7)?)) } else { None };
    let mut at = if placeable { 40 } else { 18 };
    let mut c = Canvas::default();
    // One unit is one unit: the window says which part is shown
    let mut window: (Option<Point>, Option<Point>) = (None, None);
    let mut tools: Vec<Option<Tool>> = Vec::new();
    for _ in 0..MAX_RECORDS {
        let f = Fields::le(data.get(at..)?);
        let (Some(size), Some(kind)) = (f.u32(0), f.u16(4)) else { break };
        let size = (size as usize).saturating_mul(2);
        if kind == 0 || size < 6 {
            break;
        }
        let Some(body) = data.get(at + 6..at.saturating_add(size)) else { break };
        at += size;
        let r = Words(Fields::le(body));
        match kind {
            0x020B => window.0 = window.0.or(r.point(0)),
            0x020C => window.1 = window.1.or(r.point(0)),
            _ => {
                let _ = wmf_record(&mut c, &mut tools, kind, &r);
            }
        }
    }
    let (origin, extent) = match (window, frame) {
        ((origin, Some(extent)), _) if extent.0 != 0.0 && extent.1 != 0.0 => (origin.unwrap_or_default(), extent),
        (_, Some((a, b, _))) => (a, (b.0 - a.0, b.1 - a.1)),
        _ => return None,
    };
    // A window whose sizes are negative goes the other way
    let start = (origin.0 + extent.0.min(0.0), origin.1 + extent.1.min(0.0));
    let extent = (extent.0.abs(), extent.1.abs());
    let size = match frame {
        Some((a, b, inch)) if inch > 0.0 => ((b.0 - a.0).abs() / inch * 96.0, (b.1 - a.1).abs() / inch * 96.0),
        _ => {
            // Of a size that nothing says: 400 pixels wide
            (400.0, 400.0 * extent.1 / extent.0)
        }
    };
    c.finish(start, extent, (size.0 * zoom, size.1 * zoom))
}

fn wmf_record(c: &mut Canvas, tools: &mut Vec<Option<Tool>>, kind: u16, r: &Words) -> Option<()> {
    // A tool takes the first number that is free
    let add = |tools: &mut Vec<Option<Tool>>, tool: Tool| match tools.iter().position(Option::is_none) {
        Some(i) => tools[i] = Some(tool),
        None if tools.len() < MAX_TOOLS => tools.push(Some(tool)),
        None => {}
    };
    let word = |i: usize| r.0.u16(i * 2).map(u32::from);
    match kind {
        0x001E => c.save(),
        0x0127 => c.restore(r.int(0)? as i32),
        0x0106 => c.state.winding = word(0)? == 2,
        0x012E => c.state.text_align = word(0)?,
        0x0209 => c.state.text_color = r.0.u32(0)? & 0xff_ffff,
        0x0214 => c.move_to(r.point(0)?),
        0x0213 => c.lines_to(&[r.point(0)?]),
        0x0324 => c.polygons(&[r.points(1, word(0)? as usize)?]),
        0x0325 => c.polyline(&r.points(1, word(0)? as usize)?),
        0x0538 => {
            let n = word(0)? as usize;
            let mut at = 1 + n;
            let mut all = Vec::new();
            for i in 0..n {
                let len = word(1 + i)? as usize;
                all.push(r.points(at, len)?);
                at += len * 2;
            }
            c.polygons(&all);
        }
        0x0418 => c.ellipse(r.point(2)?, r.point(0)?),
        0x041B => c.rectangle(r.point(2)?, r.point(0)?),
        0x061C => c.round_rectangle(r.point(4)?, r.point(2)?, r.point(0)?),
        0x0817 => c.arc(r.point(6)?, r.point(4)?, r.point(2)?, r.point(0)?, ArcClose::Open),
        0x081A => c.arc(r.point(6)?, r.point(4)?, r.point(2)?, r.point(0)?, ArcClose::Slice),
        0x0830 => c.arc(r.point(6)?, r.point(4)?, r.point(2)?, r.point(0)?, ArcClose::Chord),
        0x012D => {
            if let Some(Some(tool)) = tools.get(word(0)? as usize) {
                c.select(tool);
            }
        }
        0x01F0 => {
            if let Some(tool) = tools.get_mut(word(0)? as usize) {
                *tool = None;
            }
        }
        0x02FA => add(tools, pen(word(0)?, r.int(1)?, r.0.u32(6)?)),
        0x02FC => add(tools, brush(word(0)?, r.0.u32(2)?)),
        0x02FB => {
            let style = [r.0.u8(10)?, r.0.u8(11)?, r.0.u8(12)?];
            let family = latin(r.0.data.get(18..).unwrap_or(&[]));
            add(tools, font(r.int(0)?, r.int(2)?, word(4)?, style, family));
        }
        // Patterns, palettes, regions
        0x01F9 | 0x0142 => add(tools, brush(3, 0)),
        0x00F7 | 0x06FF => add(tools, Tool::Other),
        0x061D => c.fill_box(r.point(4)?, r.point(2)?, r.0.u32(0)?),
        0x0521 => {
            let n = word(0)? as usize;
            let at = 1 + n.div_ceil(2);
            c.text(r.point(at)?, &r.text(1, n)?);
        }
        0x0A32 => {
            // A box comes before the text when it is filled or it cuts
            let boxed = word(3)? & 6 != 0;
            c.text(r.point(0)?, &r.text(if boxed { 8 } else { 4 }, word(2)? as usize)?);
        }
        // Bitmaps: the operation, the source, then where and how large
        0x0940 | 0x0B41 | 0x0F43 => {
            let head = match kind {
                0x0F43 => 11,
                0x0B41 => 10,
                _ => 8,
            };
            let size = r.point(head - 4)?;
            let to = r.point(head - 2)?;
            let bitmap = r.0.data.get(head * 2..)?;
            if bitmap.is_empty() {
                c.fill_box(to, size, r.0.u32(0)?);
                return Some(());
            }
            let f = Fields::le(bitmap);
            let (head_len, depth) = (f.u32(0)? as usize, u32::from(f.u16(14)?));
            let used = f.u32(32)? as usize;
            let colors = match (depth, used) {
                (1 | 4 | 8, 0) => 1usize << depth,
                (_, n) => n.min(256),
            };
            let masks = if f.u32(16)? == 3 && head_len == 40 { 12 } else { 0 };
            let start = head_len.checked_add(colors * 4 + masks)?;
            c.bitmap(bitmap.get(..start)?, bitmap.get(start..)?, to, size);
        }
        _ => {}
    }
    Some(())
}
