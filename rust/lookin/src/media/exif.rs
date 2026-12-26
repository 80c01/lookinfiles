//! EXIF photo details (media/exif.rs)
#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::glib::{self, c_i64_of, c_int_of, Arg};
use std::io::Read;

const READ_BYTES: usize = 256 * 1024;

/// The details of a photo
#[derive(Clone, Debug, Default)]
pub struct ExifInfo {
    pub make: Option<String>,
    pub model: Option<String>,
    pub lens: Option<String>,
    pub software: Option<String>,
    pub artist: Option<String>,
    pub copyright: Option<String>,
    pub date_taken: Option<String>,
    pub orientation: i32,
    pub exposure_time: f64,
    pub f_number: f64,
    pub focal_length: f64,
    pub focal_length_35mm: i32,
    pub iso: i32,
    pub flash: i32,
    pub has_gps: bool,
    pub latitude: f64,
    pub longitude: f64,
    pub has_altitude: bool,
    pub altitude: f64,
}

/// (guint)d and (gsize)d as x86-64 converts them (the values here are
/// within 32 bits, signed or not)
fn c_u32_of(d: f64) -> u32 {
    c_i64_of(d) as u32
}

fn c_usize_of(d: f64) -> usize {
    c_i64_of(d) as usize
}

struct Tiff<'a> {
    data: &'a [u8],
    big_endian: bool,
}

const TYPE_SIZE: [u64; 13] = [0, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8, 4, 8];

impl Tiff<'_> {
    fn len(&self) -> usize {
        self.data.len()
    }

    fn rd16(&self, off: usize) -> u16 {
        match off.checked_add(2).and_then(|e| self.data.get(off..e)) {
            Some(p) if self.big_endian => u16::from_be_bytes([p[0], p[1]]),
            Some(p) => u16::from_le_bytes([p[0], p[1]]),
            None => 0,
        }
    }

    fn rd32(&self, off: usize) -> u32 {
        match off.checked_add(4).and_then(|e| self.data.get(off..e)) {
            Some(p) if self.big_endian => u32::from_be_bytes([p[0], p[1], p[2], p[3]]),
            Some(p) => u32::from_le_bytes([p[0], p[1], p[2], p[3]]),
            None => 0,
        }
    }

    /// Offset, type and count of the value of an IFD entry (inline when it
    /// fits in 4 bytes)
    fn value_offset(&self, entry: usize) -> Option<(usize, u32, u32)> {
        let ty = self.rd16(entry + 2) as u32;
        let count = self.rd32(entry + 4);
        if ty == 0 || ty as usize >= TYPE_SIZE.len() {
            return None;
        }
        let size = TYPE_SIZE[ty as usize] * count as u64;
        if size > self.len() as u64 {
            return None;
        }
        let off = if size <= 4 { entry + 8 } else { self.rd32(entry + 8) as usize };
        (off as u64 + size <= self.len() as u64).then_some((off, ty, count))
    }

    fn ascii_value(&self, entry: usize) -> Option<String> {
        let (off, ty, count) = self.value_offset(entry)?;
        if (ty != 2 && ty != 7) || count == 0 {
            return None;
        }
        let raw = &self.data[off..off + count as usize];
        let n = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        let valid = glib::make_valid(&raw[..n]);
        let s = glib::strip(&valid);
        (!s.is_empty()).then(|| String::from_utf8_lossy(s).into_owned())
    }

    fn number_value(&self, entry: usize, index: u32) -> f64 {
        let Some((off, ty, count)) = self.value_offset(entry) else { return 0.0 };
        if index >= count {
            return 0.0;
        }
        let i = index as usize;
        match ty {
            1 | 7 => self.data[off + i] as f64,
            3 => self.rd16(off + i * 2) as f64,
            4 => self.rd32(off + i * 4) as f64,
            9 => self.rd32(off + i * 4) as i32 as f64,
            5 => {
                let den = self.rd32(off + i * 8 + 4);
                if den != 0 {
                    self.rd32(off + i * 8) as f64 / den as f64
                } else {
                    0.0
                }
            }
            10 => {
                let den = self.rd32(off + i * 8 + 4) as i32;
                if den != 0 {
                    self.rd32(off + i * 8) as i32 as f64 / den as f64
                } else {
                    0.0
                }
            }
            _ => 0.0,
        }
    }

    /// Degrees from a GPS (degrees, minutes, seconds) rational triple
    fn gps_degrees(&self, entry: usize) -> f64 {
        self.number_value(entry, 0) + self.number_value(entry, 1) / 60.0 + self.number_value(entry, 2) / 3600.0
    }
}

const TAG_MAKE: u16 = 0x010F;
const TAG_MODEL: u16 = 0x0110;
const TAG_ORIENTATION: u16 = 0x0112;
const TAG_SOFTWARE: u16 = 0x0131;
const TAG_DATETIME: u16 = 0x0132;
const TAG_ARTIST: u16 = 0x013B;
const TAG_COPYRIGHT: u16 = 0x8298;
const TAG_EXIF_IFD: u16 = 0x8769;
const TAG_GPS_IFD: u16 = 0x8825;
const TAG_EXPOSURE: u16 = 0x829A;
const TAG_FNUMBER: u16 = 0x829D;
const TAG_ISO: u16 = 0x8827;
const TAG_DATE_ORIGINAL: u16 = 0x9003;
const TAG_FLASH: u16 = 0x9209;
const TAG_FOCAL: u16 = 0x920A;
const TAG_FOCAL_35: u16 = 0xA405;
const TAG_LENS: u16 = 0xA434;

#[derive(PartialEq)]
enum Ifd {
    Main,
    Exif,
    Gps,
}

/// Replace a string field with a new value
fn set(field: &mut Option<String>, value: Option<String>) {
    *field = value;
}

impl ExifInfo {
    fn read_ifd(&mut self, t: &Tiff, off: usize, kind: Ifd, depth: u32) {
        if depth > 3 || off < 8 || off + 2 > t.len() {
            return;
        }
        let n = t.rd16(off) as usize;
        let (mut lat_ref, mut lon_ref) = (b'N', b'E');
        let (mut lat_entry, mut lon_entry, mut alt_entry) = (0, 0, 0);
        let mut alt_ref = 0u32;
        for i in 0..n.min(512) {
            let e = off + 2 + i * 12;
            if e + 12 > t.len() {
                break;
            }
            let tag = t.rd16(e);
            if kind == Ifd::Gps {
                match tag {
                    1 => lat_ref = t.ascii_value(e).map_or(b'N', |r| r.as_bytes()[0]),
                    2 => lat_entry = e,
                    3 => lon_ref = t.ascii_value(e).map_or(b'E', |r| r.as_bytes()[0]),
                    4 => lon_entry = e,
                    5 => alt_ref = c_u32_of(t.number_value(e, 0)),
                    6 => alt_entry = e,
                    _ => {}
                }
                continue;
            }
            match tag {
                TAG_MAKE => set(&mut self.make, t.ascii_value(e)),
                TAG_MODEL => set(&mut self.model, t.ascii_value(e)),
                TAG_SOFTWARE => set(&mut self.software, t.ascii_value(e)),
                TAG_ARTIST => set(&mut self.artist, t.ascii_value(e)),
                TAG_COPYRIGHT => set(&mut self.copyright, t.ascii_value(e)),
                TAG_ORIENTATION => self.orientation = c_int_of(t.number_value(e, 0)),
                TAG_DATETIME => {
                    if self.date_taken.is_none() {
                        set(&mut self.date_taken, t.ascii_value(e));
                    }
                }
                TAG_DATE_ORIGINAL => set(&mut self.date_taken, t.ascii_value(e)),
                TAG_EXPOSURE => self.exposure_time = t.number_value(e, 0),
                TAG_FNUMBER => self.f_number = t.number_value(e, 0),
                TAG_ISO => self.iso = c_int_of(t.number_value(e, 0)),
                TAG_FLASH => self.flash = c_int_of(t.number_value(e, 0)),
                TAG_FOCAL => self.focal_length = t.number_value(e, 0),
                TAG_FOCAL_35 => self.focal_length_35mm = c_int_of(t.number_value(e, 0)),
                TAG_LENS => set(&mut self.lens, t.ascii_value(e)),
                TAG_EXIF_IFD => self.read_ifd(t, t.rd32(e + 8) as usize, Ifd::Exif, depth + 1),
                TAG_GPS_IFD => self.read_ifd(t, t.rd32(e + 8) as usize, Ifd::Gps, depth + 1),
                _ => {}
            }
        }
        if kind == Ifd::Gps && lat_entry != 0 && lon_entry != 0 {
            self.has_gps = true;
            self.latitude = t.gps_degrees(lat_entry) * if lat_ref == b'S' { -1.0 } else { 1.0 };
            self.longitude = t.gps_degrees(lon_entry) * if lon_ref == b'W' { -1.0 } else { 1.0 };
            if alt_entry != 0 {
                self.has_altitude = true;
                self.altitude = t.number_value(alt_entry, 0) * if alt_ref == 1 { -1.0 } else { 1.0 };
            }
        }
    }
}

/// The details of TIFF data (its IFDs)
pub fn exif_parse_tiff(data: &[u8]) -> Option<ExifInfo> {
    if data.len() < 8 {
        return None;
    }
    let big_endian = match &data[..4] {
        b"II*\0" | b"IIRO" | b"IIU\0" => false, // TIFF, Olympus ORF, Panasonic RW2
        b"MM\0*" => true,
        _ => return None,
    };
    let t = Tiff { data, big_endian };
    let mut info = ExifInfo { flash: -1, ..ExifInfo::default() };
    info.read_ifd(&t, t.rd32(4) as usize, Ifd::Main, 0);
    Some(info)
}

fn parse_jpeg(data: &[u8]) -> Option<ExifInfo> {
    let len = data.len();
    let mut pos = 2;
    while pos + 4 <= len {
        if data[pos] != 0xFF {
            return None;
        }
        let marker = data[pos + 1];
        if marker == 0xFF {
            pos += 1;
            continue;
        }
        if marker == 0xDA || marker == 0xD9 {
            return None; // image data: no EXIF before it
        }
        let seg = ((data[pos + 2] as usize) << 8) | data[pos + 3] as usize;
        if seg < 2 {
            return None;
        }
        if marker == 0xE1 && seg >= 8 && pos + 2 + seg <= len && &data[pos + 4..pos + 10] == b"Exif\0\0" {
            return exif_parse_tiff(&data[pos + 10..pos + 10 + seg - 8]);
        }
        pos += 2 + seg;
    }
    None
}

fn parse_png(data: &[u8]) -> Option<ExifInfo> {
    let len = data.len() as u64;
    let mut pos = 8usize;
    while pos as u64 + 12 <= len {
        let n = u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]);
        let kind = &data[pos + 4..pos + 8];
        if kind == b"eXIf" && pos as u64 + 8 + n as u64 <= len {
            return exif_parse_tiff(&data[pos + 8..pos + 8 + n as usize]);
        }
        if kind == b"IDAT" || pos as u64 + 12 + n as u64 > len {
            return None;
        }
        pos += 12 + n as usize;
    }
    None
}

fn parse_webp(data: &[u8]) -> Option<ExifInfo> {
    let len = data.len() as u64;
    let mut pos = 12usize;
    while pos as u64 + 8 <= len {
        let n = u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]]);
        if &data[pos..pos + 4] == b"EXIF" && pos as u64 + 8 + n as u64 <= len {
            let mut exif = &data[pos + 8..pos + 8 + n as usize];
            if exif.len() > 6 && exif.starts_with(b"Exif\0\0") {
                exif = &exif[6..];
            }
            return exif_parse_tiff(exif);
        }
        // As C adds them: in 32 bits
        pos += 8u32.wrapping_add(n).wrapping_add(n & 1) as usize;
    }
    None
}

/// The details of a JPEG, PNG, WebP or TIFF file's data
pub fn exif_parse(data: &[u8]) -> Option<ExifInfo> {
    if data.len() >= 4 && data[0] == 0xFF && data[1] == 0xD8 {
        return parse_jpeg(data);
    }
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return parse_png(data);
    }
    if data.len() >= 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
        return parse_webp(data);
    }
    exif_parse_tiff(data)
}

/// The details of the photo at path (its first 256 KB)
pub fn exif_read_file(path: &[u8]) -> Option<ExifInfo> {
    let f = std::fs::File::open(glib::path_from_bytes(path)).ok()?;
    let mut data = Vec::with_capacity(READ_BYTES);
    // fread(): what was read before an error counts
    let mut f = f.take(READ_BYTES as u64);
    let mut buf = [0u8; 65536];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => data.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    exif_parse(&data)
}

impl Tiff<'_> {
    /// JPEG previews of an IFD and of the IFDs it points to (SubIFDs, next IFD)
    fn find_previews(&self, mut off: usize, depth: u32, best: &mut (usize, usize)) {
        let mut chain = 0;
        while off >= 8 && off + 2 <= self.len() && depth < 4 && chain < 8 {
            let n = self.rd16(off) as usize;
            let (mut jpeg_off, mut jpeg_len, mut strip_off, mut strip_len) = (0usize, 0usize, 0usize, 0usize);
            let mut compression = 0u32;
            for i in 0..n.min(512) {
                let e = off + 2 + i * 12;
                if e + 12 > self.len() {
                    break;
                }
                match self.rd16(e) {
                    0x0201 => jpeg_off = c_usize_of(self.number_value(e, 0)),
                    0x0202 => jpeg_len = c_usize_of(self.number_value(e, 0)),
                    0x0103 => compression = c_u32_of(self.number_value(e, 0)),
                    0x0111 => strip_off = c_usize_of(self.number_value(e, 0)),
                    0x0117 => strip_len = c_usize_of(self.number_value(e, 0)),
                    0x014A => {
                        if let Some((_, _, count)) = self.value_offset(e) {
                            for k in 0..count.min(8) {
                                self.find_previews(c_usize_of(self.number_value(e, k)), depth + 1, best);
                            }
                        }
                    }
                    _ => {}
                }
            }
            if (compression == 6 || compression == 7) && strip_len > 0 && jpeg_len == 0 {
                jpeg_off = strip_off;
                jpeg_len = strip_len;
            }
            // A sum that wraps is out of bounds: no preview
            let inside = jpeg_off.checked_add(jpeg_len).is_some_and(|e| e <= self.len())
                && jpeg_off.checked_add(2).is_some_and(|e| e <= self.len());
            if jpeg_len > best.1 && inside && self.data[jpeg_off] == 0xFF && self.data[jpeg_off + 1] == 0xD8 {
                *best = (jpeg_off, jpeg_len);
            }
            let next_pos = off + 2 + n * 12;
            off = if next_pos + 4 <= self.len() { self.rd32(next_pos) as usize } else { 0 };
            chain += 1;
        }
    }
}

/// The largest JPEG preview embedded in a camera RAW file: its offset and
/// length in data
pub fn exif_find_preview(data: &[u8]) -> Option<(usize, usize)> {
    // Fujifilm RAF: the JPEG offset and length are in the header
    if data.len() >= 92 && data.starts_with(b"FUJIFILMCCD-RAW") {
        let off = u32::from_be_bytes([data[84], data[85], data[86], data[87]]) as usize;
        let n = u32::from_be_bytes([data[88], data[89], data[90], data[91]]) as usize;
        if off + n <= data.len() && n > 2 && data[off] == 0xFF && data[off + 1] == 0xD8 {
            return Some((off, n));
        }
        return None;
    }
    if data.len() < 8 {
        return None;
    }
    let big_endian = match &data[..4] {
        b"MM\0*" => true,
        b"II*\0" | b"IIRO" | b"IIU\0" => false, // TIFF, Olympus ORF, Panasonic RW2
        _ => return None,
    };
    let t = Tiff { data, big_endian };
    let mut best = (0, 0);
    t.find_previews(t.rd32(4) as usize, 0, &mut best);
    (best.1 != 0).then_some(best)
}

/// printf() with one double
fn printf_f(format: &str, d: f64) -> Vec<u8> {
    glib::printf(format, &[Arg::F(d)])
}

/// sscanf(s, "%d:%d:%d %d:%d") == 5: the numbers of an EXIF date
fn scan_date(s: &[u8]) -> Option<[i32; 5]> {
    let mut pos = 0;
    let mut out = [0; 5];
    // %d: blanks, a sign, digits
    let int = |pos: &mut usize| -> Option<i32> {
        while s.get(*pos).is_some_and(|c| c.is_ascii_whitespace()) {
            *pos += 1;
        }
        let start = *pos;
        if matches!(s.get(*pos), Some(b'+' | b'-')) {
            *pos += 1;
        }
        let digits = *pos;
        while s.get(*pos).is_some_and(u8::is_ascii_digit) {
            *pos += 1;
        }
        if *pos == digits {
            return None;
        }
        let n: i64 = std::str::from_utf8(&s[start..*pos]).ok()?.parse().unwrap_or(0);
        Some(n as i32)
    };
    for (i, sep) in [Some(b':'), Some(b':'), Some(b' '), Some(b':'), None].into_iter().enumerate() {
        out[i] = int(&mut pos)?;
        match sep {
            Some(b' ') => {
                while s.get(pos).is_some_and(|c| c.is_ascii_whitespace()) {
                    pos += 1;
                }
            }
            Some(c) if s.get(pos) == Some(&c) => pos += 1,
            Some(_) => return None,
            None => {}
        }
    }
    Some(out)
}

/// A printf format of %d conversions only ("%1$04d-%2$02d", "%d", "%%"),
/// positional or not, with a zero flag and a width
fn printf_ints(format: &[u8], args: &[i32]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut next = 0;
    let mut i = 0;
    while i < format.len() {
        if format[i] != b'%' {
            out.push(format[i]);
            i += 1;
            continue;
        }
        i += 1;
        if format.get(i) == Some(&b'%') {
            out.push(b'%');
            i += 1;
            continue;
        }
        let num = |i: &mut usize| {
            let start = *i;
            while format.get(*i).is_some_and(u8::is_ascii_digit) {
                *i += 1;
            }
            std::str::from_utf8(&format[start..*i]).ok().and_then(|n| n.parse::<usize>().ok())
        };
        let save = i;
        let mut index = next;
        if let Some(n) = num(&mut i) {
            if format.get(i) == Some(&b'$') {
                index = n.saturating_sub(1);
                i += 1;
            } else {
                i = save;
            }
        }
        let zero = format.get(i) == Some(&b'0');
        if zero {
            i += 1;
        }
        let width = num(&mut i).unwrap_or(0);
        if format.get(i) == Some(&b'd') {
            i += 1;
        }
        let v = args.get(index).copied().unwrap_or(0);
        next = index + 1;
        let text = if zero {
            if v < 0 {
                format!("-{:0w$}", -(v as i64), w = width.saturating_sub(1))
            } else {
                format!("{v:0width$}")
            }
        } else {
            format!("{v:width$}")
        };
        out.extend_from_slice(text.as_bytes());
    }
    out
}

/// "1/250 s", "2 s", "0.5 s"
fn format_exposure(t: f64) -> Vec<u8> {
    if t >= 1.0 || t <= 0.0 {
        printf_f("%g s", t)
    } else {
        printf_f("1/%.0f s", 1.0 / t)
    }
}

/// " · " between the parts of a line
fn sep(s: &mut Vec<u8>) {
    if !s.is_empty() {
        s.extend_from_slice(" · ".as_bytes());
    }
}

impl ExifInfo {
    /// The lines shown under a photo: camera, exposure, date, place, others
    pub fn summary_lines(&self) -> Vec<Vec<u8>> {
        fn s(p: &Option<String>) -> Option<&[u8]> {
            p.as_deref().map(str::as_bytes)
        }
        let mut lines: Vec<Vec<u8>> = Vec::new();

        // Camera: the model usually repeats the make ("Canon" + "Canon EOS R5")
        let mut camera = Vec::new();
        if let Some(model) = s(&self.model) {
            if let Some(make) = s(&self.make) {
                if !(model.len() >= make.len() && model[..make.len()].eq_ignore_ascii_case(make)) {
                    camera.extend_from_slice(make);
                    camera.push(b' ');
                }
            }
            camera.extend_from_slice(model);
        } else if let Some(make) = s(&self.make) {
            camera.extend_from_slice(make);
        }
        if let Some(lens) = s(&self.lens) {
            sep(&mut camera);
            camera.extend_from_slice(lens);
        }
        if !camera.is_empty() {
            lines.push(camera);
        }

        let mut exposure = Vec::new();
        if self.exposure_time > 0.0 {
            exposure = format_exposure(self.exposure_time);
        }
        if self.f_number > 0.0 {
            sep(&mut exposure);
            exposure.extend(printf_f("f/%g", (self.f_number * 10.0).round() / 10.0));
        }
        if self.iso > 0 {
            sep(&mut exposure);
            exposure.extend_from_slice(format!("ISO {}", self.iso).as_bytes());
        }
        if self.focal_length > 0.0 {
            sep(&mut exposure);
            exposure.extend(printf_f("%g mm", (self.focal_length * 10.0).round() / 10.0));
            if self.focal_length_35mm > 0 && (self.focal_length_35mm as f64 - self.focal_length).abs() > 0.5 {
                exposure.extend_from_slice(format!(" ({} mm equiv.)", self.focal_length_35mm).as_bytes());
            }
        }
        if self.flash > 0 && (self.flash & 1) != 0 {
            sep(&mut exposure);
            exposure.extend_from_slice(tr("flash").as_bytes());
        }
        if !exposure.is_empty() {
            lines.push(exposure);
        }

        if let Some(date) = s(&self.date_taken) {
            if let Some(numbers) = scan_date(date) {
                let format = tr("Taken %1$04d-%2$02d-%3$02d %4$02d:%5$02d");
                lines.push(printf_ints(format.as_bytes(), &numbers));
            } else {
                lines.push(glib::printf_s(&tr("Taken %s"), s(&self.date_taken).unwrap_or_default()));
            }
        }
        if self.has_gps {
            let lat = (self.latitude.abs(), if self.latitude < 0.0 { b'S' } else { b'N' });
            let lon = (self.longitude.abs(), if self.longitude < 0.0 { b'W' } else { b'E' });
            // "%.5f° %c, %.5f° %"
            let mut place = printf_f("%.5f° ", lat.0);
            place.push(lat.1);
            place.extend_from_slice(b", ");
            place.extend(printf_f("%.5f° ", lon.0));
            place.push(lon.1);
            if self.has_altitude {
                sep(&mut place);
                place.extend(printf_f("%.0f m", self.altitude));
            }
            lines.push(place);
        }

        let mut other = Vec::new();
        if let Some(software) = s(&self.software) {
            other = glib::printf_s(&tr("Edited with %s"), software);
        }
        if let Some(artist) = s(&self.artist) {
            sep(&mut other);
            other.extend(glib::printf_s(&tr("By %s"), artist));
        }
        if let Some(copyright) = s(&self.copyright) {
            sep(&mut other);
            if !copyright.starts_with("©".as_bytes()) {
                other.extend_from_slice("© ".as_bytes());
            }
            other.extend_from_slice(copyright);
        }
        if !other.is_empty() {
            lines.push(other);
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(scan_date(b"2026:10:29 10:00:05"), Some([2026, 10, 29, 10, 0]));
        assert_eq!(scan_date(b" 2026:1:2  3:4"), Some([2026, 1, 2, 3, 4]));
        assert_eq!(scan_date(b"2026-10-29"), None);
        assert_eq!(
            printf_ints(b"Taken %1$04d-%2$02d-%3$02d %4$02d:%5$02d", &[2026, 1, 2, 3, 4]),
            b"Taken 2026-01-02 03:04"
        );
        assert_eq!(printf_ints(b"%3$d/%2$d/%1$d %4$02d:%5$02d", &[2026, 1, 2, 3, 4]), b"2/1/2026 03:04");
        assert_eq!(printf_ints(b"%d%% %5d", &[7, 42]), b"7%    42");
    }

    #[test]
    fn reads() {
        let t = Tiff { data: b"\x01\x02\x03\x04", big_endian: true };
        assert_eq!(t.rd16(0), 0x0102);
        assert_eq!(t.rd32(0), 0x01020304);
        assert_eq!(t.rd32(1), 0);
        let t = Tiff { data: b"\x01\x02", big_endian: false };
        assert_eq!(t.rd16(0), 0x0201);
        assert_eq!(t.rd16(usize::MAX), 0);
    }
}
