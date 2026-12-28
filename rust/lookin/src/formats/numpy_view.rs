//! NumPy arrays (.npy) and their archives (.npz): type, shape and first
//! values (formats/numpy_view.rs). Only the header and the values shown are
//! read.

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::formats::byte_source::{ByteSource, Fields};
use crate::formats::zip_reader::ZipReader;
use crate::gettext::tr;
use crate::glib;
use crate::preview::preview_doc::{count_text, DocTable, DocWriter};

const MAX_ROWS: u64 = 100;
const MAX_COLS: u64 = 20;
const MAX_HEADER: usize = 1024 * 1024;
/// Arrays of an archive whose values are shown, and their size at most
const MAX_SHOWN_ARRAYS: usize = 8;
const MAX_ENTRY_BYTES: u64 = 16 * 1024 * 1024;

/// The header of an array
#[derive(Debug, PartialEq, Eq)]
pub struct NumpyHeader {
    /// As written: "<f8", or the list of the fields of a record
    pub descr: String,
    pub fortran_order: bool,
    pub shape: Vec<u64>,
    /// Where its values start
    pub data: u64,
}

/// The text after "'key':" in the header, a Python dictionary
fn dict_value<'a>(header: &'a str, key: &str) -> Option<&'a str> {
    let at = [format!("'{key}':"), format!("\"{key}\":")].iter().find_map(|k| Some(header.find(k)? + k.len()))?;
    Some(header[at..].trim_start())
}

/// The header of the array of source, or why there is none
pub fn numpy_header(source: &mut ByteSource) -> Result<NumpyHeader, ParseError> {
    read_header(source).ok_or_else(|| tr("Not a NumPy array, or a damaged one").into())
}

fn read_header(source: &mut ByteSource) -> Option<NumpyHeader> {
    let start = source.read(0, 10)?;
    if !start.starts_with(b"\x93NUMPY") {
        return None;
    }
    let (at, len) = if start[6] == 1 {
        (10, usize::from(Fields::le(&start).u16(8)?))
    } else {
        (12, Fields::le(&source.read(8, 4)?).u32(0)? as usize)
    };
    if len > MAX_HEADER {
        return None;
    }
    let text = glib::lossy(&source.read(at, len)?);
    let descr = dict_value(&text, "descr")?;
    let descr = match descr.chars().next()? {
        quote @ ('\'' | '"') => descr[1..].split(quote).next()?.to_owned(),
        '[' => {
            // A record: its fields, up to the bracket that closes the list
            let mut depth = 0;
            let end = descr.char_indices().find_map(|(i, c)| {
                depth += i32::from(matches!(c, '[' | '(')) - i32::from(matches!(c, ']' | ')'));
                (depth == 0).then_some(i)
            })?;
            descr[..=end].to_owned()
        }
        _ => return None,
    };
    let shape = dict_value(&text, "shape")?.strip_prefix('(')?;
    let shape = shape[..shape.find(')')?].split(',').map(|n| n.trim().trim_end_matches('L')).filter(|n| !n.is_empty());
    Some(NumpyHeader {
        descr,
        fortran_order: dict_value(&text, "fortran_order")?.starts_with("True"),
        shape: shape.map(|n| n.parse().ok()).collect::<Option<_>>()?,
        data: at + len as u64,
    })
}

/// The type of the values of an array
struct Item {
    kind: u8,
    size: usize,
    big_endian: bool,
    /// The unit of a date: "ns", "D"
    unit: String,
}

impl Item {
    /// None for the types not shown (records, Python objects)
    fn parse(descr: &str) -> Option<Item> {
        if !descr.is_ascii() {
            return None;
        }
        let (order, rest) = match descr.as_bytes().first()? {
            c @ (b'<' | b'>' | b'|' | b'=') => (*c, &descr[1..]),
            _ => (b'<', descr),
        };
        let (size, unit) = rest.get(1..)?.split_once('[').unwrap_or((&rest[1..], ""));
        let size: usize = size.parse().ok()?;
        let kind = *rest.as_bytes().first()?;
        let known = match kind {
            b'b' | b'?' => size == 1,
            b'i' | b'u' => matches!(size, 1 | 2 | 4 | 8),
            b'f' => matches!(size, 2 | 4 | 8),
            b'c' => matches!(size, 8 | 16),
            b'M' | b'm' => size == 8,
            b'S' | b'U' => (1..=4096).contains(&size),
            _ => false,
        };
        let size = if kind == b'U' { size * 4 } else { size };
        known.then(|| Item { kind, size, big_endian: order == b'>', unit: unit.trim_end_matches(']').to_owned() })
    }

    fn name(&self) -> String {
        let bits = self.size * 8;
        match self.kind {
            b'b' | b'?' => "bool".into(),
            b'i' => format!("int{bits}"),
            b'u' => format!("uint{bits}"),
            b'f' => format!("float{bits}"),
            b'c' => format!("complex{bits}"),
            b'M' => format!("datetime64[{}]", self.unit),
            b'm' => format!("timedelta64[{}]", self.unit),
            b'S' => format!("bytes{}", self.size),
            _ => format!("str{}", self.size / 4),
        }
    }

    fn float(&self, data: &[u8], size: usize) -> Option<String> {
        let f = Fields { data, big_endian: self.big_endian };
        Some(match size {
            2 => float_text(f64::from(half_to_f32(f.u16(0)?)), None),
            4 => {
                let v = f32::from_bits(f.u32(0)?);
                float_text(f64::from(v), Some(v))
            }
            _ => float_text(f64::from_bits(f.u64(0)?), None),
        })
    }

    /// A value as text
    fn text(&self, data: &[u8]) -> Option<String> {
        let f = Fields { data, big_endian: self.big_endian };
        let unsigned = || match self.size {
            1 => f.u8(0).map(u64::from),
            2 => f.u16(0).map(u64::from),
            4 => f.u32(0).map(u64::from),
            _ => f.u64(0),
        };
        Some(match self.kind {
            b'b' | b'?' => if f.u8(0)? != 0 { "True" } else { "False" }.into(),
            b'u' => unsigned()?.to_string(),
            b'i' | b'm' => {
                let shift = 64 - self.size * 8;
                (((unsigned()? << shift) as i64) >> shift).to_string()
            }
            b'f' => self.float(data, self.size)?,
            b'c' => {
                let half = self.size / 2;
                let (re, im) = (self.float(data, half)?, self.float(data.get(half..)?, half)?);
                format!("{re}{}{im}i", if im.starts_with('-') { "" } else { "+" })
            }
            b'M' => date_text(f.u64(0)? as i64, &self.unit),
            b'S' => glib::lossy(glib::until_nul(data)),
            _ => {
                let units = data.chunks_exact(4).map_while(|c| Fields { data: c, ..f }.u32(0)).take_while(|&c| c != 0);
                units.map(|c| char::from_u32(c).unwrap_or('\u{fffd}')).collect()
            }
        })
    }
}

/// A number as short as it reads back the same (single: as an f32)
fn float_text(v: f64, single: Option<f32>) -> String {
    let long = v != 0.0 && v.is_finite() && !(1e-5..1e16).contains(&v.abs());
    match (single, long) {
        (Some(v), true) => format!("{v:e}"),
        (Some(v), false) => v.to_string(),
        (None, true) => format!("{v:e}"),
        (None, false) => v.to_string(),
    }
}

/// An IEEE half-precision number
fn half_to_f32(h: u16) -> f32 {
    let (sign, exponent, mantissa) = (h >> 15, i32::from(h >> 10) & 0x1f, f32::from(h & 0x3ff));
    let v = match exponent {
        0 => mantissa * 2f32.powi(-24),
        31 if mantissa == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        _ => (1.0 + mantissa / 1024.0) * 2f32.powi(exponent - 15),
    };
    if sign == 1 {
        -v
    } else {
        v
    }
}

/// A date counted in unit since 1970; the number itself for other units
fn date_text(v: i64, unit: &str) -> String {
    if v == i64::MIN {
        return "NaT".into();
    }
    let (per_second, seconds) = match unit {
        "D" => (1, 86400),
        "h" => (1, 3600),
        "m" => (1, 60),
        "s" => (1, 1),
        "ms" => (1000, 1),
        "us" => (1_000_000, 1),
        "ns" => (1_000_000_000, 1),
        _ => return v.to_string(),
    };
    let format = if unit == "D" { "%Y-%m-%d" } else { "%Y-%m-%d %H:%M:%S" };
    let date = v.div_euclid(per_second).checked_mul(seconds);
    let date = date.and_then(|t| gtk4::glib::DateTime::from_unix_utc(t).ok()?.format(format).ok());
    date.map_or_else(|| v.to_string(), |d| d.to_string())
}

fn shape_text(shape: &[u64]) -> String {
    if shape.is_empty() {
        return tr("a single value");
    }
    shape.iter().map(u64::to_string).collect::<Vec<_>>().join(" × ")
}

impl NumpyHeader {
    fn type_text(&self) -> String {
        Item::parse(&self.descr).map_or_else(|| self.descr.clone(), |i| i.name())
    }

    /// The first rows and columns; of an array of more dimensions, those of
    /// its first table (index 0 in the others)
    fn append_values(&self, doc: &mut DocWriter, source: &mut ByteSource) {
        let Some(item) = Item::parse(&self.descr) else { return };
        if self.shape.contains(&0) {
            return;
        }
        let n = self.shape.len();
        let cols = if n >= 2 { self.shape[n - 1] } else { 1 };
        let rows = if n >= 2 { self.shape[n - 2] } else { self.shape.first().copied().unwrap_or(1) };
        // Values between two rows, two columns
        let (row_step, col_step) = if self.fortran_order && n >= 2 {
            let before: u64 = self.shape[..n - 2].iter().fold(1, |a, &b| a.saturating_mul(b));
            (before, before.saturating_mul(rows))
        } else {
            (cols, 1)
        };
        let (shown_rows, shown_cols) = (rows.min(MAX_ROWS), cols.min(MAX_COLS));
        let mut table = DocTable::new(shown_cols as u32 + 1);
        if n >= 2 {
            let names = (0..shown_cols).map(|c| c.to_string());
            table.set_header(&std::iter::once(String::new()).chain(names).collect::<Vec<_>>());
        }
        for r in 0..shown_rows {
            let mut cells = vec![r.to_string()];
            for c in 0..shown_cols {
                let index = r.saturating_mul(row_step).saturating_add(c.saturating_mul(col_step));
                let at = index.saturating_mul(item.size as u64).saturating_add(self.data);
                let Some(text) = source.read(at, item.size).and_then(|d| item.text(&d)) else { break };
                cells.push(text);
            }
            if cells.len() == 1 {
                break;
            }
            table.add_row(&cells);
        }
        doc.append(b"\n");
        if n > 2 {
            let zeros = vec!["0"; n - 2].join(", ");
            doc.note(&glib::printf_s(&tr("The part shown is [%s]."), zeros.as_bytes()));
        }
        doc.add_table(&table);
        if shown_rows < rows || shown_cols < cols {
            let (r, c) = (count_text(shown_rows), count_text(shown_cols));
            doc.note(&glib::printf_strs(&tr("Only the first %1$s rows and %2$s columns are shown."), &[&r, &c]));
        }
    }

    fn append_fields(&self, doc: &mut DocWriter) {
        doc.field(tr("Type").as_bytes(), self.type_text().as_bytes());
        doc.field(tr("Shape").as_bytes(), shape_text(&self.shape).as_bytes());
        if self.shape.len() > 1 {
            let order = if self.fortran_order { tr("by columns (Fortran)") } else { tr("by rows (C)") };
            doc.field(tr("Order").as_bytes(), order.as_bytes());
        }
    }
}

/// The preview of an array, or why there is none
pub fn numpy_view_append(doc: &mut DocWriter, source: &mut ByteSource) -> Result<(), ParseError> {
    let header = numpy_header(source)?;
    doc.set_layout(true, false);
    header.append_fields(doc);
    header.append_values(doc, source);
    Ok(())
}

/// The preview of an archive of arrays: their list, then the first ones
pub fn numpy_archive_append(doc: &mut DocWriter, zip: &ZipReader) -> Result<(), ParseError> {
    let entries: Vec<_> =
        (0..zip.n_entries()).filter_map(|i| zip.info(i)).filter(|e| e.name.ends_with(b".npy")).collect();
    if entries.is_empty() {
        return Err(tr("no array found").into());
    }
    doc.set_layout(true, false);
    doc.field(tr("Arrays").as_bytes(), &count_text(entries.len() as u64));
    for (i, entry) in entries.iter().enumerate() {
        doc.section(glib::lossy(&entry.name[..entry.name.len() - 4]).as_bytes());
        if i >= MAX_SHOWN_ARRAYS || entry.size > MAX_ENTRY_BYTES {
            doc.field(tr("Size").as_bytes(), &glib::format_size(entry.size));
            continue;
        }
        let shown = zip
            .read(entry.name, MAX_ENTRY_BYTES as usize)
            .map_err(|e| ParseError::from(e.to_string()))
            .and_then(|data| numpy_view_append(doc, &mut ByteSource::from_bytes(&data)));
        if let Err(e) = shown {
            doc.note(e.message().as_bytes());
        }
    }
    Ok(())
}
