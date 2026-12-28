//! Apache Arrow and Feather files (.arrow, .feather, .arrows): the first
//! rows, the schema (formats/arrow_view.rs). The batches are read one after
//! the other, and of their columns only the parts that hold the rows shown.

#![forbid(unsafe_code)]

use super::byte_source::{ByteSource, Fields};
use super::cell_text::{
    format_be_decimal, format_date, format_double, format_float, format_hex, format_text, format_time,
    format_timestamp, half_to_float, MICROS, MILLIS, NANOS,
};
use super::data_table::{data_table_append, CellText, DataTable, COLUMNS, ROWS};
use super::parquet_codec::{unpack_block, BlockCodec};
use crate::core::parse_error::ParseError;
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::{count_text, DocWriter};
use gtk4::gio::{self, prelude::CancellableExt};
use std::cell::RefCell;
use std::collections::HashMap;

/// The description of a batch at most
const MAX_MESSAGE: usize = 16 * 1024 * 1024;
/// A buffer once unpacked at most
const MAX_BUFFER: u64 = 128 * 1024 * 1024;
/// Batches counted at most
const MAX_BATCHES: u64 = 100_000;
/// Bytes of a buffer read at once
const WINDOW: u64 = 8 * 1024;
const MAX_DEPTH: u32 = 32;
/// Columns, inner ones included, at most
const MAX_FIELDS: usize = 100_000;

fn damaged() -> ParseError {
    tr("Not an Arrow file, or a damaged one").into()
}

// --- FlatBuffers ---

/// A table of a FlatBuffer: its fields are found through its vtable
#[derive(Clone, Copy)]
struct Table<'a> {
    f: Fields<'a>,
    at: usize,
    vtable: usize,
}

impl<'a> Table<'a> {
    fn new(f: Fields<'a>, at: usize) -> Option<Table<'a>> {
        let back = f.u32(at)? as i32;
        let vtable = usize::try_from(i64::try_from(at).ok()? - i64::from(back)).ok()?;
        f.u16(vtable)?;
        Some(Table { f, at, vtable })
    }

    fn root(data: &'a [u8]) -> Option<Table<'a>> {
        let f = Fields::le(data);
        Table::new(f, f.u32(0)? as usize)
    }

    /// Where a field is, None when it has its default value
    fn field(&self, i: usize) -> Option<usize> {
        let slot = 4 + i * 2;
        if slot + 2 > self.f.u16(self.vtable)? as usize {
            return None;
        }
        let offset = self.f.u16(self.vtable + slot)? as usize;
        (offset != 0).then_some(self.at + offset)
    }

    fn u8(&self, i: usize) -> u8 {
        self.field(i).and_then(|at| self.f.u8(at)).unwrap_or(0)
    }

    fn i16(&self, i: usize, default: i16) -> i16 {
        self.field(i).and_then(|at| self.f.u16(at)).map_or(default, |v| v as i16)
    }

    fn i32(&self, i: usize, default: i32) -> i32 {
        self.field(i).and_then(|at| self.f.u32(at)).map_or(default, |v| v as i32)
    }

    fn i64(&self, i: usize) -> i64 {
        self.field(i).and_then(|at| self.f.u64(at)).map_or(0, |v| v as i64)
    }

    /// What a field points to
    fn target(&self, i: usize) -> Option<usize> {
        let at = self.field(i)?;
        at.checked_add(self.f.u32(at)? as usize)
    }

    fn table(&self, i: usize) -> Option<Table<'a>> {
        Table::new(self.f, self.target(i)?)
    }

    /// A vector: where its items start, how many of size bytes there are
    fn vector(&self, i: usize, size: usize) -> Option<(usize, usize)> {
        let at = self.target(i)?;
        let n = self.f.u32(at)? as usize;
        self.f.data.get(at + 4..(at + 4).checked_add(n.checked_mul(size)?)?)?;
        Some((at + 4, n))
    }

    fn string(&self, i: usize) -> Option<&'a [u8]> {
        let (at, n) = self.vector(i, 1)?;
        self.f.data.get(at..at + n)
    }

    fn tables(&self, i: usize) -> impl Iterator<Item = Option<Table<'a>>> {
        let (start, n) = self.vector(i, 4).unwrap_or((0, 0));
        let f = self.f;
        (0..n).map(move |k| {
            let at = start + k * 4;
            Table::new(f, at.checked_add(f.u32(at)? as usize)?)
        })
    }

    /// Pairs of 64-bit numbers
    fn pairs(&self, i: usize) -> Option<Vec<(u64, u64)>> {
        let Some((at, n)) = self.vector(i, 16) else { return Some(Vec::new()) };
        (0..n).map(|k| Some((self.f.u64(at + k * 16)?, self.f.u64(at + k * 16 + 8)?))).collect()
    }
}

// --- Schema ---

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Null,
    Int {
        bytes: usize,
        signed: bool,
    },
    Float(usize),
    Bool,
    Decimal {
        bytes: usize,
        scale: i32,
    },
    Date {
        millis: bool,
    },
    Time {
        unit: i16,
        bytes: usize,
    },
    Timestamp {
        unit: i16,
        utc: bool,
    },
    Duration(i16),
    Interval(i16),
    /// Text or not, offsets of 8 bytes or of 4
    Bytes {
        text: bool,
        wide: bool,
    },
    View {
        text: bool,
    },
    Fixed(usize),
    List {
        wide: bool,
    },
    ListView {
        wide: bool,
    },
    FixedList(usize),
    Struct,
    Map,
    Union {
        dense: bool,
        ids: Vec<i32>,
    },
    Runs,
}

#[derive(Clone, Debug)]
struct Field {
    name: String,
    kind: Kind,
    children: Vec<Field>,
    /// The dictionary of the values, the type of the indices
    dictionary: Option<(i64, Kind)>,
}

fn int_kind(t: Option<Table>) -> Option<Kind> {
    let bits = t.map_or(0, |t| t.i32(0, 0));
    let signed = t.is_some_and(|t| t.u8(1) != 0);
    matches!(bits, 8 | 16 | 32 | 64).then_some(Kind::Int { bytes: bits as usize / 8, signed })
}

fn field_kind(number: u8, t: Table) -> Option<Kind> {
    let size = |v: i32| usize::try_from(v).ok();
    Some(match number {
        1 => Kind::Null,
        2 => return int_kind(Some(t)),
        3 => Kind::Float(*[2, 4, 8].get(usize::try_from(t.i16(0, 0)).ok()?)?),
        4 => Kind::Bytes { text: false, wide: false },
        5 => Kind::Bytes { text: true, wide: false },
        6 => Kind::Bool,
        7 => Kind::Decimal {
            bytes: size(t.i32(2, 128)).filter(|b| matches!(b, 32 | 64 | 128 | 256))? / 8,
            scale: t.i32(1, 0),
        },
        8 => Kind::Date { millis: t.i16(0, 1) == 1 },
        9 => Kind::Time { unit: t.i16(0, 1), bytes: if t.i32(1, 32) == 64 { 8 } else { 4 } },
        10 => Kind::Timestamp { unit: t.i16(0, 0), utc: t.string(1).is_some_and(|z| !z.is_empty()) },
        11 => Kind::Interval(t.i16(0, 0)),
        12 => Kind::List { wide: false },
        13 => Kind::Struct,
        14 => {
            let ids =
                t.vector(1, 4).map(|(at, n)| (0..n).filter_map(|k| t.f.u32(at + k * 4)).map(|v| v as i32).collect());
            Kind::Union { dense: t.i16(0, 0) == 1, ids: ids.unwrap_or_default() }
        }
        15 => Kind::Fixed(size(t.i32(0, 0))?),
        16 => Kind::FixedList(size(t.i32(0, 0))?),
        17 => Kind::Map,
        18 => Kind::Duration(t.i16(0, 1)),
        19 => Kind::Bytes { text: false, wide: true },
        20 => Kind::Bytes { text: true, wide: true },
        21 => Kind::List { wide: true },
        22 => Kind::Runs,
        23 => Kind::View { text: false },
        24 => Kind::View { text: true },
        25 => Kind::ListView { wide: false },
        26 => Kind::ListView { wide: true },
        _ => return None,
    })
}

fn parse_field(t: Table, depth: u32, left: &mut usize) -> Option<Field> {
    *left = left.checked_sub(1)?;
    if depth > MAX_DEPTH {
        return None;
    }
    let children = t.tables(5).map(|c| parse_field(c?, depth + 1, left)).collect::<Option<Vec<_>>>()?;
    let kind = field_kind(t.u8(2), t.table(3)?)?;
    let one = matches!(kind, Kind::List { .. } | Kind::ListView { .. } | Kind::FixedList(_) | Kind::Map);
    if (one && children.len() != 1) || (kind == Kind::Runs && children.len() != 2) {
        return None;
    }
    let dictionary = match t.table(4) {
        // The indices are of 32 bits when nothing is said
        Some(d) => {
            Some((d.i64(0), d.table(1).map_or(Some(Kind::Int { bytes: 4, signed: true }), |t| int_kind(Some(t)))?))
        }
        None => None,
    };
    Some(Field { name: glib::lossy(t.string(0).unwrap_or_default()), kind, children, dictionary })
}

impl Field {
    fn type_name(&self, depth: u32) -> String {
        if depth > 4 {
            return "…".to_owned();
        }
        let of = |i: usize| self.children.get(i).map_or(String::new(), |c| c.type_name(depth + 1));
        let named = || {
            let all = self.children.iter().take(20);
            all.map(|c| format!("{}: {}", c.name, c.type_name(depth + 1))).collect::<Vec<_>>().join(", ")
        };
        let name = match &self.kind {
            Kind::Null => "null".to_owned(),
            Kind::Int { bytes, signed } => format!("{}int{}", if *signed { "" } else { "u" }, bytes * 8),
            Kind::Float(bytes) => format!("float{}", bytes * 8),
            Kind::Bool => "bool".to_owned(),
            Kind::Decimal { scale, .. } => format!("decimal ({scale})"),
            Kind::Date { .. } => "date".to_owned(),
            Kind::Time { .. } => "time".to_owned(),
            Kind::Timestamp { utc, .. } => if *utc { "timestamp (UTC)" } else { "timestamp" }.to_owned(),
            Kind::Duration(_) => "duration".to_owned(),
            Kind::Interval(_) => "interval".to_owned(),
            Kind::Bytes { text, .. } | Kind::View { text } => if *text { "string" } else { "binary" }.to_owned(),
            Kind::Fixed(n) => format!("binary ({n})"),
            Kind::List { .. } | Kind::ListView { .. } => format!("list<{}>", of(0)),
            Kind::FixedList(n) => format!("list<{}> ({n})", of(0)),
            Kind::Struct => format!("struct<{}>", named()),
            Kind::Map => match self.children[0].children.as_slice() {
                [key, value, ..] => format!("map<{}, {}>", key.type_name(depth + 1), value.type_name(depth + 1)),
                _ => "map".to_owned(),
            },
            Kind::Union { .. } => format!("union<{}>", named()),
            Kind::Runs => of(1),
        };
        if self.dictionary.is_some() {
            format!("dictionary<{name}>")
        } else {
            name
        }
    }

    /// The fields that have a dictionary, inner ones included
    fn dictionaries<'a>(&'a self, all: &mut HashMap<i64, &'a Field>) {
        if let Some((id, _)) = self.dictionary {
            all.insert(id, self);
        }
        self.children.iter().for_each(|c| c.dictionaries(all));
    }
}

// --- Buffers ---

/// A part of the file: read by windows, or whole when it is packed
struct Buffer {
    offset: u64,
    len: u64,
    codec: Option<BlockCodec>,
    /// Where the bytes held start in the buffer
    window: RefCell<(u64, Vec<u8>)>,
}

/// The file, read from several places
struct Source<'a, 's>(RefCell<&'a mut ByteSource<'s>>);

impl Buffer {
    fn get(&self, src: &Source, at: u64, len: usize) -> Option<Vec<u8>> {
        let mut w = self.window.borrow_mut();
        let within = |w: &(u64, Vec<u8>)| {
            let from = usize::try_from(at.checked_sub(w.0)?).ok()?;
            Some(w.1.get(from..from.checked_add(len)?)?.to_vec())
        };
        if let Some(found) = within(&w).filter(|_| !w.1.is_empty()) {
            return Some(found);
        }
        let mut src = src.0.borrow_mut();
        match self.codec {
            Some(codec) => {
                if !w.1.is_empty() || self.len < 8 {
                    return None; // held whole already
                }
                let size = Fields::le(&src.read(self.offset, 8)?).u64(0)? as i64;
                let packed = src.read(self.offset + 8, usize::try_from(self.len - 8).ok()?)?;
                w.1 = if size == -1 {
                    packed
                } else {
                    let size = u64::try_from(size).ok().filter(|s| *s <= MAX_BUFFER)?;
                    unpack_block(codec, &packed, size as usize).ok()?
                };
            }
            None => {
                let end = at.checked_add(len as u64).filter(|end| *end <= self.len)?;
                let end = end.max(at.saturating_add(WINDOW)).min(self.len);
                *w = (at, src.read(self.offset.checked_add(at)?, (end - at) as usize)?);
            }
        }
        within(&w)
    }

    fn bit(&self, src: &Source, i: u64) -> Option<bool> {
        Some((self.get(src, i / 8, 1)?[0] >> (i % 8)) & 1 == 1)
    }

    /// Number i of a size of 1, 2, 4 or 8 bytes
    fn int(&self, src: &Source, i: u64, bytes: usize, signed: bool) -> Option<i64> {
        let b = self.get(src, i.checked_mul(bytes as u64)?, bytes)?;
        let v = b.iter().rev().fold(0u64, |v, b| (v << 8) | u64::from(*b));
        let shift = 64 - bytes as u32 * 8;
        Some(if signed { ((v << shift) as i64) >> shift } else { v as i64 })
    }

    /// Offsets i and i + 1
    fn span(&self, src: &Source, i: u64, wide: bool) -> Option<(u64, u64)> {
        let bytes = if wide { 8 } else { 4 };
        let (from, to) = (self.int(src, i, bytes, true)?, self.int(src, i + 1, bytes, true)?);
        let (from, to) = (u64::try_from(from).ok()?, u64::try_from(to).ok()?);
        (from <= to).then_some((from, to))
    }
}

/// A column of a batch
struct Column<'f> {
    field: &'f Field,
    /// The values are indices of the dictionary
    indices: bool,
    len: u64,
    nulls: bool,
    validity: Option<Buffer>,
    buffers: Vec<Buffer>,
    children: Vec<Column<'f>>,
}

/// The parts of a batch, given out in the order of the columns
struct Parts {
    nodes: std::vec::IntoIter<(u64, u64)>,
    buffers: std::vec::IntoIter<(u64, u64)>,
    variadic: std::vec::IntoIter<u64>,
    body: u64,
    body_len: u64,
    codec: Option<BlockCodec>,
    /// Before the version 5, a union has a validity
    old: bool,
}

impl Parts {
    fn buffer(&mut self) -> Option<Buffer> {
        let (offset, len) = self.buffers.next()?;
        if offset.checked_add(len)? > self.body_len {
            return None;
        }
        Some(Buffer { offset: self.body + offset, len, codec: self.codec, window: RefCell::default() })
    }

    fn column<'f>(&mut self, field: &'f Field, indices: bool) -> Option<Column<'f>> {
        let (len, null_count) = self.nodes.next()?;
        let bare = !indices
            && (matches!(field.kind, Kind::Null | Kind::Runs)
                || (matches!(field.kind, Kind::Union { .. }) && !self.old));
        let validity = if bare { None } else { Some(self.buffer()?) };
        let n = match &field.kind {
            _ if indices => 1,
            Kind::Null | Kind::Runs | Kind::Struct | Kind::FixedList(_) => 0,
            Kind::Bytes { .. } | Kind::ListView { .. } | Kind::Union { dense: true, .. } => 2,
            Kind::View { .. } => 1 + self.variadic.next()?,
            _ => 1,
        };
        let buffers = (0..n).map(|_| self.buffer()).collect::<Option<Vec<_>>>()?;
        let children = if indices { &[][..] } else { &field.children[..] };
        let children = children.iter().map(|c| self.column(c, c.dictionary.is_some())).collect::<Option<Vec<_>>>()?;
        Some(Column { field, indices, len, nulls: null_count > 0, validity, buffers, children })
    }
}

// --- Values ---

struct Batches<'a, 's, 'f> {
    src: Source<'a, 's>,
    dictionaries: HashMap<i64, Vec<Column<'f>>>,
}

fn unit_text(v: i64, unit: i16, format: impl Fn(i64, i32) -> Vec<u8>) -> Vec<u8> {
    match unit {
        0 => v.checked_mul(1000).map_or_else(|| v.to_string().into_bytes(), |v| format(v, MILLIS)),
        1 => format(v, MILLIS),
        2 => format(v, MICROS),
        _ => format(v, NANOS),
    }
}

/// How many columns a value was found through, and whether it is shown inside
/// another one
#[derive(Clone, Copy, Default)]
struct Depth(u32, bool);

impl Depth {
    /// Of a value shown inside this one
    fn inside(self) -> Depth {
        Depth(self.0 + 1, true)
    }

    /// Of the value that stands for this one
    fn behind(self) -> Depth {
        Depth(self.0 + 1, self.1)
    }
}

impl Batches<'_, '_, '_> {
    /// Items from..to of a column between brackets
    fn items(&self, c: &Column, from: u64, to: u64, depth: Depth, out: &mut CellText) -> Option<()> {
        out.push(b"[");
        for i in from..to {
            if out.is_cut() {
                return Some(());
            }
            out.push(if i > from { b", " } else { b"" });
            self.value(c, i, depth, out)?;
        }
        out.push(b"]");
        Some(())
    }

    /// The text of value i; false when it is null
    fn value(&self, c: &Column, i: u64, depth: Depth, out: &mut CellText) -> Option<bool> {
        let null = |out: &mut CellText| {
            if depth.1 {
                out.push(b"null");
            }
            Some(false)
        };
        if depth.0 > MAX_DEPTH || i >= c.len {
            return None;
        }
        let src = &self.src;
        if let Some(v) = c.validity.as_ref().filter(|v| c.nulls && v.len > 0) {
            if !v.bit(src, i)? {
                return null(out);
            }
        }
        let int = |bytes: usize| c.buffers[0].int(src, i, bytes, true);
        let fixed = |bytes: usize| c.buffers[0].get(src, i.checked_mul(bytes as u64)?, bytes);
        let bytes = |b: &[u8], text: bool| if text { format_text(b) } else { format_hex(b) };
        // Only the start of a long text is needed
        let short = |len: u64| len.min(4096) as usize;
        if c.indices {
            let Some((id, Kind::Int { bytes, signed })) = &c.field.dictionary else { return None };
            let mut k = u64::try_from(c.buffers[0].int(src, i, *bytes, *signed)?).ok()?;
            for part in self.dictionaries.get(id)? {
                if k < part.len {
                    return self.value(part, k, depth.behind(), out);
                }
                k -= part.len;
            }
            return None;
        }
        match &c.field.kind {
            Kind::Null => return null(out),
            Kind::Int { bytes, signed } => {
                let v = c.buffers[0].int(src, i, *bytes, *signed)?;
                out.push(if *signed { v.to_string() } else { (v as u64).to_string() }.as_bytes());
            }
            Kind::Float(2) => {
                let f = half_to_float(int(2)? as u16);
                out.push(&if f.is_finite() {
                    glib::ascii_formatd("%.4g", f64::from(f)).into_bytes()
                } else {
                    format_float(f)
                });
            }
            Kind::Float(4) => out.push(&format_float(f32::from_bits(int(4)? as u32))),
            Kind::Float(_) => out.push(&format_double(f64::from_bits(int(8)? as u64))),
            Kind::Bool => out.push(if c.buffers[0].bit(src, i)? { b"true" } else { b"false" }),
            Kind::Decimal { bytes, scale } => {
                let mut b = fixed(*bytes)?;
                b.reverse();
                out.push(&format_be_decimal(&b, *scale));
            }
            Kind::Date { millis: false } => out.push(&format_date(int(4)?)),
            Kind::Date { millis: true } => out.push(&format_date(int(8)?.div_euclid(86_400_000))),
            Kind::Time { unit, bytes } => out.push(&unit_text(int(*bytes)?, *unit, format_time)),
            Kind::Timestamp { unit, .. } => out.push(&unit_text(int(8)?, *unit, format_timestamp)),
            Kind::Duration(unit) => {
                let unit = ["s", "ms", "µs", "ns"].get(*unit as usize)?;
                out.push(format!("{} {unit}", int(8)?).as_bytes());
            }
            Kind::Interval(0) => out.push(format!("P{}M", int(4)?).as_bytes()),
            Kind::Interval(1) => {
                let b = fixed(8)?;
                let f = Fields::le(&b);
                out.push(format!("P{}DT{}S", f.u32(0)? as i32, f64::from(f.u32(4)? as i32) / 1e3).as_bytes());
            }
            Kind::Interval(_) => {
                let b = fixed(16)?;
                let f = Fields::le(&b);
                let seconds = f.u64(8)? as i64 as f64 / 1e9;
                out.push(format!("P{}M{}DT{seconds}S", f.u32(0)? as i32, f.u32(4)? as i32).as_bytes());
            }
            Kind::Bytes { text, wide } => {
                let (from, to) = c.buffers[0].span(src, i, *wide)?;
                let b = if from == to { Vec::new() } else { c.buffers[1].get(src, from, short(to - from))? };
                out.push(&bytes(&b, *text));
            }
            Kind::View { text } => {
                let b = fixed(16)?;
                let f = Fields::le(&b);
                let len = f.u32(0)? as usize;
                // Up to 12 bytes are held here, more are in another buffer
                let b = if len <= 12 {
                    b[4..4 + len].to_vec()
                } else {
                    c.buffers.get(1 + f.u32(8)? as usize)?.get(src, u64::from(f.u32(12)?), short(len as u64))?
                };
                out.push(&bytes(&b, *text));
            }
            Kind::Fixed(n) => out.push(&format_hex(&fixed(*n)?)),
            Kind::List { wide } => {
                let (from, to) = c.buffers[0].span(src, i, *wide)?;
                self.items(&c.children[0], from, to, depth.inside(), out)?;
            }
            Kind::ListView { wide } => {
                let bytes = if *wide { 8 } else { 4 };
                let of = |b: &Buffer| u64::try_from(b.int(src, i, bytes, true)?).ok();
                let from = of(&c.buffers[0])?;
                self.items(&c.children[0], from, from.checked_add(of(&c.buffers[1])?)?, depth.inside(), out)?;
            }
            Kind::FixedList(n) => {
                let from = i.checked_mul(*n as u64)?;
                self.items(&c.children[0], from, from.checked_add(*n as u64)?, depth.inside(), out)?;
            }
            Kind::Map => {
                let (from, to) = c.buffers[0].span(src, i, false)?;
                let [key, value, ..] = &c.children[0].children[..] else { return None };
                out.push(b"{");
                for k in from..to {
                    if out.is_cut() {
                        return Some(true);
                    }
                    out.push(if k > from { b", " } else { b"" });
                    self.value(key, k, depth.inside(), out)?;
                    out.push(b": ");
                    self.value(value, k, depth.inside(), out)?;
                }
                out.push(b"}");
            }
            Kind::Struct => {
                out.push(b"{");
                for (k, child) in c.children.iter().enumerate() {
                    if out.is_cut() {
                        return Some(true);
                    }
                    out.push(if k > 0 { b", " } else { b"" });
                    out.push(child.field.name.as_bytes());
                    out.push(b": ");
                    self.value(child, i, depth.inside(), out)?;
                }
                out.push(b"}");
            }
            Kind::Union { dense, ids } => {
                let id = c.buffers[0].int(src, i, 1, true)?;
                let k = if ids.is_empty() {
                    usize::try_from(id).ok()?
                } else {
                    ids.iter().position(|v| i64::from(*v) == id)?
                };
                let at = if *dense { u64::try_from(c.buffers[1].int(src, i, 4, true)?).ok()? } else { i };
                return self.value(c.children.get(k)?, at, depth.behind(), out);
            }
            Kind::Runs => {
                let [ends, values] = &c.children[..] else { return None };
                let Kind::Int { bytes, .. } = ends.field.kind else { return None };
                // The first run that ends after i
                let (mut low, mut high) = (0, ends.len);
                while low < high {
                    let middle = low + (high - low) / 2;
                    if u64::try_from(ends.buffers.first()?.int(src, middle, bytes, true)?).ok()? > i {
                        high = middle;
                    } else {
                        low = middle + 1;
                    }
                }
                return self.value(values, low, depth.behind(), out);
            }
        }
        Some(true)
    }
}

// --- The file ---

/// A message: its description, where its body is
struct Message {
    data: Vec<u8>,
    body: u64,
    body_len: u64,
}

/// The message at an offset; None at the end of the file
fn message(src: &Source, at: u64) -> Result<Option<Message>, ParseError> {
    let mut src = src.0.borrow_mut();
    let head = src.read_up_to(at, 8);
    let f = Fields::le(&head);
    // Before the version 0.15 there was no mark before the length
    let (len, start) = match (f.u32(0), f.u32(4)) {
        (Some(u32::MAX), Some(len)) => (len, at + 8),
        (Some(len), _) => (len, at + 4),
        _ => return Ok(None),
    };
    if len == 0 {
        return Ok(None);
    }
    let data = if len as usize <= MAX_MESSAGE { src.read(start, len as usize) } else { None };
    let data = data.ok_or_else(damaged)?;
    let body_len = Table::root(&data).map(|t| t.i64(3)).and_then(|n| u64::try_from(n).ok()).ok_or_else(damaged)?;
    let body = start + u64::from(len);
    if body.checked_add(body_len).is_none_or(|end| end > src.len()) {
        return Err(damaged());
    }
    Ok(Some(Message { data, body, body_len }))
}

/// The columns of a batch, and its codec
fn batch<'f>(
    m: &Message,
    t: Table,
    fields: impl Iterator<Item = (&'f Field, bool)>,
    old: bool,
) -> Option<(Vec<Column<'f>>, Option<BlockCodec>)> {
    let codec = t.table(3).map(|c| if c.u8(0) == 1 { BlockCodec::Zstd } else { BlockCodec::Lz4Frame });
    let variadic = t.vector(4, 8).map(|(at, n)| (0..n).filter_map(|k| t.f.u64(at + k * 8)).collect::<Vec<_>>());
    let mut parts = Parts {
        nodes: t.pairs(1)?.into_iter(),
        buffers: t.pairs(2)?.into_iter(),
        variadic: variadic.unwrap_or_default().into_iter(),
        body: m.body,
        body_len: m.body_len,
        codec,
        old,
    };
    Some((fields.map(|(f, indices)| parts.column(f, indices)).collect::<Option<_>>()?, codec))
}

/// The first rows of an Arrow file or stream, its schema and its metadata
pub fn arrow_read(src: &mut ByteSource, cancellable: Option<&gio::Cancellable>) -> Result<DataTable, ParseError> {
    let head = src.read_up_to(0, 8);
    if head.starts_with(b"FEA1") {
        return Err(tr("Feather files of the first version cannot be read").into());
    }
    let mut at = if head.starts_with(b"ARROW1") { 8 } else { 0 };
    let source = Source(RefCell::new(src));
    let first = message(&source, at)?.ok_or_else(damaged)?;
    let root = Table::root(&first.data).filter(|t| t.u8(1) == 1).ok_or_else(damaged)?;
    let schema = root.table(2).ok_or_else(damaged)?;
    if schema.i16(0, 0) != 0 {
        return Err(tr("Arrow files of big-endian computers cannot be read").into());
    }
    let old = root.i16(0, 0) < 4;
    let mut left = MAX_FIELDS;
    let fields = schema.tables(1).map(|f| parse_field(f?, 0, &mut left)).collect::<Option<Vec<_>>>();
    let fields = fields.ok_or_else(damaged)?;
    let mut t =
        DataTable { columns: fields.iter().map(|f| (f.name.clone(), f.type_name(0))).collect(), ..Default::default() };
    for key in schema.tables(2).flatten() {
        t.keys.push((key.string(0).unwrap_or_default().to_vec(), key.string(1).unwrap_or_default().to_vec()));
    }
    let mut by_id = HashMap::new();
    fields.iter().for_each(|f| f.dictionaries(&mut by_id));
    let mut all = Batches { src: source, dictionaries: HashMap::new() };
    at = (first.body + first.body_len).next_multiple_of(8);
    let (mut total, mut batches, mut packed) = (0u64, 0u64, None);
    let problem = loop {
        if batches >= MAX_BATCHES || cancellable.is_some_and(|c| c.is_cancelled()) {
            break Some(None);
        }
        let m = match message(&all.src, at) {
            Ok(Some(m)) => m,
            Ok(None) => break None,
            Err(_) => break Some(Some(tr("The file is cut or damaged after these rows."))),
        };
        at = (m.body + m.body_len).next_multiple_of(8);
        let read = || -> Option<()> {
            let root = Table::root(&m.data)?;
            let t2 = root.table(2)?;
            match root.u8(1) {
                2 => {
                    let field = *by_id.get(&t2.i64(0))?;
                    let (mut columns, codec) = batch(&m, t2.table(1)?, std::iter::once((field, false)), old)?;
                    packed = packed.or(codec);
                    let parts = all.dictionaries.entry(t2.i64(0)).or_default();
                    if t2.u8(2) == 0 {
                        parts.clear(); // not more values: other ones
                    }
                    parts.append(&mut columns);
                }
                3 => {
                    let n = u64::try_from(t2.i64(0)).ok()?;
                    total = total.saturating_add(n);
                    batches += 1;
                    if t.rows.len() < ROWS && t.problem.is_none() {
                        let shown = fields.iter().take(COLUMNS).map(|f| (f, f.dictionary.is_some()));
                        let (columns, codec) = batch(&m, t2, shown, old)?;
                        packed = packed.or(codec);
                        for i in 0..n.min((ROWS - t.rows.len()) as u64) {
                            let cell = |c| {
                                let mut out = CellText::default();
                                all.value(c, i, Depth::default(), &mut out).map(|some| some.then(|| out.finish()))
                            };
                            t.rows.push(columns.iter().map(cell).collect::<Option<Vec<_>>>()?);
                        }
                    }
                }
                _ => {}
            }
            Some(())
        };
        let mut read = read;
        if read().is_none() {
            t.problem.get_or_insert_with(|| tr("The file is cut or damaged after these rows."));
        }
    };
    t.total = problem.is_none().then_some(total);
    if let Some(Some(text)) = problem {
        t.problem.get_or_insert(text);
    }
    t.notes.push(glib::printf_s(&ntr("%s batch", "%s batches", batches), &count_text(batches)));
    if let Some(codec) = packed {
        t.notes.push(codec.name().as_bytes().to_vec());
    }
    Ok(t)
}

pub fn arrow_view_append(
    doc: &mut DocWriter,
    path: &[u8],
    cancellable: Option<&gio::Cancellable>,
) -> Result<(), ParseError> {
    data_table_append(doc, &arrow_read(&mut ByteSource::open(path)?, cancellable)?);
    Ok(())
}
