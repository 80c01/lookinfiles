//! Pictures made of layers (Photoshop .psd and .psb, Krita .kra, OpenRaster
//! .ora) and iWork documents (.pages, .numbers, .key): the flattened picture
//! that the program saved with them (office/layered.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::formats::byte_source::{ByteSource, Fields};
use crate::formats::picture_pixels::{picture_decode, PicturePixels};
use crate::formats::zip_reader::ZipReader;
use crate::formats::zip_xml::{xml_attr, xml_local};
use crate::gettext::tr;
use crate::glib::{self, MarkupFlow, MarkupHandler};
use crate::preview::preview_doc::{count_text, DocWriter};
use gtk4::gio;
use gtk4::glib::Bytes;

/// Sides and layers at most (those of a .psb)
const MAX_SIDE: u32 = 300_000;
const MAX_LAYERS: usize = 1000;
/// A flattened picture read from a file at most, packed
const MAX_PACKED: usize = 512 * 1024 * 1024;
/// Points of the picture shown at most
const MAX_POINTS: usize = 40_000_000;
const MAX_PART: usize = 64 * 1024 * 1024;
/// Width of the picture at a zoom of 1, and the largest zoom
const PICTURE_WIDTH: f64 = 800.0;
const ZOOM_MAX: f64 = 3.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    pub name: String,
    pub visible: bool,
    /// Groups around it
    pub depth: usize,
}

/// What a Photoshop file says of itself
#[derive(Debug, Default, PartialEq)]
pub struct PsdInfo {
    pub width: u32,
    pub height: u32,
    pub channels: u16,
    pub depth: u16,
    pub mode: u16,
    /// Of a .psb: longer lengths
    large: bool,
    /// The colours of an indexed picture
    palette: Vec<u8>,
    /// From the top one down
    pub layers: Vec<Layer>,
    /// Where the flattened picture starts
    data_at: u64,
}

impl PsdInfo {
    pub fn mode_name(&self) -> String {
        match self.mode {
            0 => tr("Bitmap"),
            1 | 8 => tr("Greyscale"),
            2 => tr("Indexed colours"),
            3 => tr("RGB"),
            4 => tr("CMYK"),
            9 => tr("Lab"),
            _ => tr("Multichannel"),
        }
    }
}

fn damaged() -> ParseError {
    tr("Not a Photoshop picture, or a damaged one").into()
}

/// The layers of the "layer info" section at at
fn psd_layers(src: &mut ByteSource, at: u64, large: bool) -> Option<Vec<Layer>> {
    let wide = if large { 8 } else { 4 };
    let head = src.read(at, wide + 2)?;
    let n = (Fields::be(&head).u16(wide)? as i16).unsigned_abs() as usize;
    let mut at = at + wide as u64 + 2;
    let mut layers = Vec::new();
    // From the bottom up; a group is closed by its divider, below it
    let mut depth = 0usize;
    for _ in 0..n.min(MAX_LAYERS) {
        let channels = Fields::be(&src.read(at, 18)?).u16(16)? as u64;
        if channels > 60 {
            return None;
        }
        at += 18 + channels * (2 + wide as u64);
        let head = src.read(at, 16)?;
        let extra = u64::from(Fields::be(&head).u32(12)?);
        let hidden = head[10] & 2 != 0;
        let end = at + 16 + extra;
        at += 16;
        // The mask, the blending ranges, the name, then blocks by key
        for _ in 0..2 {
            at += 4 + u64::from(Fields::be(&src.read(at, 4)?).u32(0)?);
        }
        let len = src.read(at, 1)?[0] as usize;
        let name = src.read(at + 1, len)?;
        let mut name = String::from_utf8_lossy(&name).into_owned();
        at += (1 + len as u64).next_multiple_of(4);
        let mut group = 0;
        while at + 12 <= end {
            let block = src.read(at, 12)?;
            let len = u64::from(Fields::be(&block).u32(8)?);
            let data_at = at + 12;
            match &block[4..8] {
                b"luni" => {
                    let data = src.read_up_to(data_at, (len as usize).min(2048));
                    let units = data.get(4..).unwrap_or(&[]).chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]]));
                    name = char::decode_utf16(units.take_while(|&u| u != 0)).map(|c| c.unwrap_or('\u{fffd}')).collect();
                }
                b"lsct" | b"lsdk" => group = Fields::be(&src.read(data_at, 4)?).u32(0)?,
                _ => {}
            }
            at = data_at + len;
        }
        at = end;
        match group {
            // The divider that ends a group: nothing to show
            3 => depth += 1,
            1 | 2 => {
                depth = depth.saturating_sub(1);
                layers.push(Layer { name, visible: !hidden, depth });
            }
            _ => layers.push(Layer { name, visible: !hidden, depth }),
        }
    }
    layers.reverse();
    Some(layers)
}

pub fn psd_info(src: &mut ByteSource) -> Result<PsdInfo, ParseError> {
    let read = |src: &mut ByteSource| -> Option<PsdInfo> {
        let head = src.read(0, 26).filter(|h| h.starts_with(b"8BPS"))?;
        let f = Fields::be(&head);
        let large = match f.u16(4)? {
            1 => false,
            2 => true,
            _ => return None,
        };
        let mut info = PsdInfo {
            channels: f.u16(12)?,
            height: f.u32(14)?,
            width: f.u32(18)?,
            depth: f.u16(22)?,
            mode: f.u16(24)?,
            large,
            ..Default::default()
        };
        let sides = 1..=MAX_SIDE;
        if !sides.contains(&info.width) || !sides.contains(&info.height) || info.channels == 0 || info.channels > 60 {
            return None;
        }
        let mut at = 26;
        let len = Fields::be(&src.read(at, 4)?).u32(0)?;
        if info.mode == 2 {
            info.palette = src.read(at + 4, 768)?;
        }
        at += 4 + u64::from(len); // colours
        at += 4 + u64::from(Fields::be(&src.read(at, 4)?).u32(0)?); // resources
        let (len, wide) = if large {
            (Fields::be(&src.read(at, 8)?).u64(0)?, 8)
        } else {
            (u64::from(Fields::be(&src.read(at, 4)?).u32(0)?), 4)
        };
        at += wide;
        if len > 0 {
            info.layers = psd_layers(src, at, large).unwrap_or_default();
        }
        info.data_at = at.checked_add(len).filter(|&a| a < src.len())?;
        Some(info)
    };
    read(src).ok_or_else(damaged)
}

/// A row packed by PackBits
fn unpack(packed: &[u8], out: &mut [u8]) {
    let (mut i, mut o) = (0, 0);
    while i < packed.len() && o < out.len() {
        let n = packed[i] as i8;
        i += 1;
        if n >= 0 {
            let n = (n as usize + 1).min(packed.len() - i).min(out.len() - o);
            out[o..o + n].copy_from_slice(&packed[i..i + n]);
            (i, o) = (i + n, o + n);
        } else if n != -128 {
            let n = (1 - n as isize) as usize;
            let end = (o + n).min(out.len());
            out[o..end].fill(packed.get(i).copied().unwrap_or(0));
            (i, o) = (i + 1, end);
        }
    }
}

/// The flattened picture, no wider than max_width (one row and one column
/// kept out of some); None when it cannot be read
pub fn psd_picture(
    src: &mut ByteSource,
    info: &PsdInfo,
    max_width: i32,
    cancellable: Option<&gio::Cancellable>,
) -> Option<PicturePixels> {
    let (w, h) = (info.width as usize, info.height as usize);
    let sample = match info.depth {
        8 => 1,
        16 => 2,
        32 => 4,
        1 if info.mode == 0 => 0,
        _ => return None,
    };
    let row = if sample == 0 { w.div_ceil(8) } else { w * sample };
    // The channels of the colours, then the transparency
    let colours = match info.mode {
        3 | 9 => 3,
        4 => 4,
        _ => 1,
    };
    let channels = info.channels as usize;
    if channels < colours {
        return None;
    }
    let shown = if channels > colours && matches!(info.mode, 1 | 3) { colours + 1 } else { colours };
    let packing = Fields::be(&src.read(info.data_at, 2)?).u16(0)?;
    let at = info.data_at + 2;
    let mut step = w.div_ceil(max_width.max(1) as usize).max(1);
    while w.div_ceil(step) * h.div_ceil(step) > MAX_POINTS {
        step += 1;
    }
    let (ow, oh) = (w.div_ceil(step), h.div_ceil(step));
    // Where each row starts, and its length
    let mut starts: Vec<(u64, usize)> = Vec::new();
    match packing {
        0 => starts.extend((0..shown * h).map(|r| (at + (r * row) as u64, row))),
        1 => {
            let wide = if info.large { 4 } else { 2 };
            let counts = src.read(at, channels * h * wide)?;
            let mut start = at + counts.len() as u64;
            for c in counts.chunks_exact(wide).take(shown * h) {
                let len = c.iter().fold(0usize, |n, &b| (n << 8) | b as usize);
                starts.push((start, len.min(2 * row + 16)));
                start += len as u64;
            }
            if start - at > MAX_PACKED as u64 {
                return None;
            }
        }
        _ => return None,
    }
    // The planes, one value of 8 bits by point shown
    let mut planes = vec![vec![0u8; ow * oh]; shown];
    let mut line = vec![0u8; row];
    for (c, plane) in planes.iter_mut().enumerate() {
        for y in 0..oh {
            if y % 64 == 0 && cancellable.is_some_and(gio::prelude::CancellableExt::is_cancelled) {
                return None;
            }
            let (start, len) = starts[c * h + y * step];
            let data = src.read_up_to(start, len);
            line.fill(0);
            if packing == 1 {
                unpack(&data, &mut line);
            } else {
                line[..data.len()].copy_from_slice(&data);
            }
            for x in 0..ow {
                let from = x * step;
                plane[y * ow + x] = match sample {
                    0 => {
                        if (line[from / 8] >> (7 - from % 8)) & 1 == 1 {
                            0
                        } else {
                            255
                        }
                    }
                    4 => {
                        let v = f32::from_be_bytes([
                            line[from * 4],
                            line[from * 4 + 1],
                            line[from * 4 + 2],
                            line[from * 4 + 3],
                        ]);
                        // (linear light: to that of the screen)
                        (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0) as u8
                    }
                    n => line[from * n],
                };
            }
        }
    }
    let mut out = Vec::with_capacity(ow * oh * 4);
    for i in 0..ow * oh {
        let p = |c: usize| planes[c][i];
        let (r, g, b) = match info.mode {
            3 => (p(0), p(1), p(2)),
            4 => {
                // (saved inverted: 255 is no ink)
                let mix = |c: usize| (u32::from(p(c)) * u32::from(p(3)) / 255) as u8;
                (mix(0), mix(1), mix(2))
            }
            9 => lab_to_rgb(p(0), p(1), p(2)),
            2 => {
                let n = p(0) as usize;
                let at = |k: usize| info.palette.get(k * 256 + n).copied().unwrap_or(0);
                (at(0), at(1), at(2))
            }
            _ => (p(0), p(0), p(0)),
        };
        let a = if shown > colours { p(colours) } else { 255 };
        let pre = |v: u8| (u32::from(v) * u32::from(a) / 255);
        out.extend(((u32::from(a) << 24) | (pre(r) << 16) | (pre(g) << 8) | pre(b)).to_ne_bytes());
    }
    Some(PicturePixels { data: Bytes::from_owned(out), width: ow as i32, height: oh as i32, stride: ow as i32 * 4 })
}

fn lab_to_rgb(l: u8, a: u8, b: u8) -> (u8, u8, u8) {
    let y = (f64::from(l) / 2.55 + 16.0) / 116.0;
    let (x, z) = (y + (f64::from(a) - 128.0) / 500.0, y - (f64::from(b) - 128.0) / 200.0);
    let light = |t: f64| if t > 6.0 / 29.0 { t.powi(3) } else { (t - 4.0 / 29.0) * 0.128_418_55 };
    let (x, y, z) = (0.9642 * light(x), light(y), 0.8249 * light(z)); // D50
    let screen = |v: f64| {
        let v = v.clamp(0.0, 1.0);
        ((if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }) * 255.0).round() as u8
    };
    (
        screen(3.1339 * x - 1.6169 * y - 0.4906 * z),
        screen(-0.9788 * x + 1.9161 * y + 0.0335 * z),
        screen(0.0719 * x - 0.2290 * y + 1.4052 * z),
    )
}

/// maindoc.xml of Krita, stack.xml of OpenRaster
#[derive(Default)]
struct Stack {
    size: Option<(String, String)>,
    layers: Vec<Layer>,
    depth: usize,
}

impl MarkupHandler for Stack {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        let text = |n: &[u8]| xml_attr(attrs, n).map(glib::lossy);
        let krita_group = text(b"nodetype").as_deref() == Some("grouplayer");
        match xml_local(name) {
            b"IMAGE" => self.size = text(b"width").zip(text(b"height")),
            b"image" => self.size = text(b"w").zip(text(b"h")),
            b"layer" | b"stack" if self.layers.len() < MAX_LAYERS => {
                let visible =
                    text(b"visible").as_deref() != Some("0") && text(b"visibility").as_deref() != Some("hidden");
                // (the outer stack of OpenRaster has no name)
                if let Some(name) = text(b"name") {
                    self.layers.push(Layer { name, visible, depth: self.depth });
                }
            }
            _ => {}
        }
        if xml_local(name) == b"stack" && self.layers.last().is_some() || krita_group {
            self.depth += 1;
        }
        MarkupFlow::Go
    }

    fn end(&mut self, name: &[u8]) -> MarkupFlow {
        // (Krita closes a group with the "layers" inside it)
        if matches!(xml_local(name), b"stack" | b"layers") {
            self.depth = self.depth.saturating_sub(1);
        }
        MarkupFlow::Go
    }
}

fn append_layers(doc: &mut DocWriter, layers: &[Layer]) {
    if layers.is_empty() {
        return;
    }
    doc.section(&[tr("Layers").as_bytes(), b" (", &count_text(layers.len() as u64), b")"].concat());
    for l in layers {
        let hidden = if l.visible { String::new() } else { format!(" ({})", tr("hidden")) };
        doc.item(format!("{}{}{hidden}", "    ".repeat(l.depth.min(12)), l.name).as_bytes());
    }
}

fn append_picture(doc: &mut DocWriter, picture: Option<PicturePixels>, width: i32) {
    match picture {
        Some(p) => {
            doc.add_pixels(&p.data, p.width, p.height, p.stride, width);
            doc.append(b"\n\n");
        }
        None => doc.note(tr("The program saved no flattened picture that can be shown.").as_bytes()),
    }
}

/// The flattened pictures of the archives, the best first
const PICTURES: [&[u8]; 9] = [
    b"mergedimage.png",
    b"preview.jpg",
    b"QuickLook/Preview.pdf",
    b"QuickLook/Thumbnail.jpg",
    b"preview-web.jpg",
    b"preview-micro.jpg",
    b"Thumbnails/thumbnail.png",
    b"preview.png",
    b"thumbnail.png",
];

/// The preview of the file at path, below its title
pub fn layered_append(
    doc: &mut DocWriter,
    path: &[u8],
    zoom: f64,
    cancellable: Option<&gio::Cancellable>,
) -> Result<(), ParseError> {
    let zoom = if zoom > 0.0 { zoom.min(ZOOM_MAX) } else { 1.0 };
    let width = (PICTURE_WIDTH * zoom).round() as i32;
    doc.set_paged(true); // + and - zoom its picture
    doc.set_image_zoom(zoom);
    let size = |w: &str, h: &str| format!("{w} × {h}");
    if let Ok(zip) = ZipReader::open(path) {
        let mut found = PICTURES.iter().filter(|p| zip.has(p) && !p.ends_with(b".pdf"));
        let picture = found.find_map(|p| picture_decode(&zip.read(p, MAX_PART).ok()?, width));
        let mut stack = Stack::default();
        for part in [&b"maindoc.xml"[..], b"stack.xml"] {
            // (a damaged list of layers hides nothing else)
            let _ = zip.read_xml(part, MAX_PART, true, &mut stack);
        }
        if picture.is_none() && stack.size.is_none() {
            return Err(tr("The program saved no flattened picture that can be shown.").into());
        }
        append_picture(doc, picture, width);
        if let Some((w, h)) = &stack.size {
            doc.field(tr("Dimensions").as_bytes(), size(w, h).as_bytes());
        }
        append_layers(doc, &stack.layers);
        return Ok(());
    }
    let mut src = ByteSource::open(path)?;
    let info = psd_info(&mut src)?;
    let picture = psd_picture(&mut src, &info, width, cancellable);
    append_picture(doc, picture, width);
    doc.field(tr("Dimensions").as_bytes(), size(&info.width.to_string(), &info.height.to_string()).as_bytes());
    let bits = glib::printf_u(&tr("%u bits per channel"), &[u32::from(info.depth)]);
    doc.field(tr("Colours").as_bytes(), &[info.mode_name().as_bytes(), " · ".as_bytes(), &bits].concat());
    append_layers(doc, &info.layers);
    Ok(())
}
