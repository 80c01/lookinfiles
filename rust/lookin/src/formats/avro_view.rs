//! Apache Avro files (.avro): the first records, the schema
//! (formats/avro_view.rs)

#![forbid(unsafe_code)]

use super::byte_source::ByteSource;
use super::cell_text::{
    format_be_decimal, format_date, format_double, format_float, format_hex, format_text, format_time,
    format_timestamp, MICROS, MILLIS, NANOS,
};
use super::data_table::{data_table_append, CellText, DataTable, ROWS};
use super::json_view::{JsonValue, ARRAY};
use super::parquet_codec::{unpack_block, BlockCodec};
use crate::core::parse_error::ParseError;
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::{count_text, DocWriter};
use gtk4::gio::{self, prelude::CancellableExt};

/// The header read at first, then at most: the schema is in it
const HEADER: usize = 256 * 1024;
const MAX_HEADER: usize = 16 * 1024 * 1024;
const MAX_BLOCK: usize = 64 * 1024 * 1024;
/// Blocks counted at most
const MAX_BLOCKS: u64 = 200_000;
/// Nested types and values
const MAX_DEPTH: u32 = 32;
/// Values read at most (an array of nulls takes no byte)
const MAX_STEPS: u32 = 5_000_000;

fn damaged() -> ParseError {
    tr("Not an Avro file, or a damaged one").into()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Logical {
    Date,
    Time(i32),
    Timestamp(i32),
    Decimal(i32),
}

#[derive(Clone, Debug)]
enum Type {
    Null,
    Boolean,
    Int,
    Long,
    Float,
    Double,
    Bytes,
    Text,
    Array(Box<Type>),
    Map(Box<Type>),
    Union(Vec<Type>),
    /// Of Schema::named
    Named(usize),
    Logical(Logical, Box<Type>),
}

#[derive(Clone, Debug)]
enum Named {
    /// Being read: a type may name itself
    Open,
    Record(Vec<(String, Type)>),
    Enum(Vec<String>),
    Fixed(usize),
}

#[derive(Default)]
struct Schema {
    named: Vec<(String, Named)>,
}

fn text(v: Option<&JsonValue>) -> String {
    v.and_then(JsonValue::string).map(|t| glib::lossy(&t)).unwrap_or_default()
}

fn members(v: Option<&JsonValue>) -> impl Iterator<Item = &JsonValue> {
    (0..v.map_or(0, JsonValue::len)).filter_map(move |i| v?.item(i))
}

impl Schema {
    fn find(&self, name: &str, space: &str) -> Option<usize> {
        let full = format!("{space}.{name}");
        let is = |n: &str| self.named.iter().position(|t| t.0 == n);
        is(&full).or_else(|| is(name))
    }

    fn parse(&mut self, v: &JsonValue, space: &str, depth: u32) -> Option<Type> {
        if depth > MAX_DEPTH {
            return None;
        }
        if v.kind() == ARRAY {
            return Some(Type::Union(
                members(Some(v)).map(|t| self.parse(t, space, depth + 1)).collect::<Option<_>>()?,
            ));
        }
        let Some(kind) = v.get(b"type") else {
            return self.simple(&text(Some(v)), space);
        };
        let name = text(Some(kind));
        if !matches!(name.as_str(), "record" | "error" | "enum" | "fixed" | "array" | "map") {
            let base = if name.is_empty() || kind.kind() == ARRAY || kind.get(b"type").is_some() {
                self.parse(kind, space, depth + 1)?
            } else {
                self.simple(&name, space)?
            };
            return Some(logical(v, base));
        }
        match name.as_str() {
            "array" => return Some(Type::Array(Box::new(self.parse(v.get(b"items")?, space, depth + 1)?))),
            "map" => return Some(Type::Map(Box::new(self.parse(v.get(b"values")?, space, depth + 1)?))),
            _ => {}
        }
        let (own, space_of) = (text(v.get(b"name")), text(v.get(b"namespace")));
        let space = match own.rsplit_once('.') {
            Some((s, _)) => s.to_owned(),
            None if v.get(b"namespace").is_some() => space_of,
            None => space.to_owned(),
        };
        let full = if own.contains('.') || space.is_empty() { own } else { format!("{space}.{own}") };
        let at = self.named.len();
        self.named.push((full, Named::Open));
        self.named[at].1 = match name.as_str() {
            "enum" => Named::Enum(members(v.get(b"symbols")).map(|s| text(Some(s))).collect()),
            "fixed" => Named::Fixed(usize::try_from(v.whole_member(b"size")).ok()?),
            _ => {
                let field = |f: &JsonValue| {
                    let kind = self.parse(f.get(b"type")?, &space, depth + 1)?;
                    // The logical type may be beside, or inside
                    Some((text(f.get(b"name")), kind))
                };
                Named::Record(members(v.get(b"fields")).map(field).collect::<Option<_>>()?)
            }
        };
        Some(logical(v, Type::Named(at)))
    }

    fn simple(&self, name: &str, space: &str) -> Option<Type> {
        Some(match name {
            "null" => Type::Null,
            "boolean" => Type::Boolean,
            "int" => Type::Int,
            "long" => Type::Long,
            "float" => Type::Float,
            "double" => Type::Double,
            "bytes" => Type::Bytes,
            "string" => Type::Text,
            _ => Type::Named(self.find(name, space)?),
        })
    }

    /// "string | null", "array<long>"
    fn type_name(&self, t: &Type, depth: u32) -> String {
        if depth > 4 {
            return "…".to_owned();
        }
        let of = |t: &Type| self.type_name(t, depth + 1);
        match t {
            Type::Null => "null".to_owned(),
            Type::Boolean => "boolean".to_owned(),
            Type::Int => "int".to_owned(),
            Type::Long => "long".to_owned(),
            Type::Float => "float".to_owned(),
            Type::Double => "double".to_owned(),
            Type::Bytes => "bytes".to_owned(),
            Type::Text => "string".to_owned(),
            Type::Array(t) => format!("array<{}>", of(t)),
            Type::Map(t) => format!("map<{}>", of(t)),
            Type::Union(all) => {
                // "null" last: it only says that the value may be missing
                let (null, others): (Vec<&Type>, Vec<&Type>) = all.iter().partition(|t| matches!(t, Type::Null));
                others.into_iter().chain(null).take(20).map(of).collect::<Vec<_>>().join(" | ")
            }
            Type::Named(i) => match &self.named[*i] {
                (name, Named::Enum(_)) => format!("enum {name}"),
                (name, Named::Fixed(n)) => format!("fixed {name} ({n})"),
                (name, _) => format!("record {name}"),
            },
            Type::Logical(l, _) => match l {
                Logical::Date => "date".to_owned(),
                Logical::Time(_) => "time".to_owned(),
                Logical::Timestamp(_) => "timestamp".to_owned(),
                Logical::Decimal(scale) => format!("decimal ({scale})"),
            },
        }
    }
}

/// The base type, with the logical type that v says
fn logical(v: &JsonValue, base: Type) -> Type {
    let name = text(v.get(b"logicalType"));
    let unit = |name: &str| match name.rsplit('-').next() {
        Some("millis") => MILLIS,
        Some("micros") => MICROS,
        _ => NANOS,
    };
    let kind = match (&base, name.as_str()) {
        (Type::Int, "date") => Logical::Date,
        (Type::Int | Type::Long, "time-millis" | "time-micros") => Logical::Time(unit(&name)),
        (Type::Long, n) if n.starts_with("timestamp-") || n.starts_with("local-timestamp-") => {
            Logical::Timestamp(unit(n))
        }
        (Type::Bytes | Type::Named(_), "decimal") => Logical::Decimal(v.whole_member(b"scale").max(0)),
        _ => return base,
    };
    Type::Logical(kind, Box::new(base))
}

/// Values one after the other
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    steps: u32,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Reader { data, at: 0, steps: 0 }
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let part = self.data.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(part)
    }

    /// A number of 7 bits a byte, its sign in its lowest bit
    fn long(&mut self) -> Option<i64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = *self.data.get(self.at)?;
            self.at += 1;
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some((v >> 1) as i64 ^ -((v & 1) as i64));
            }
        }
        None
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = usize::try_from(self.long()?).ok()?;
        self.take(n)
    }

    /// The items of an array or of a map, by blocks
    fn blocks(&mut self, mut item: impl FnMut(&mut Self) -> Option<()>) -> Option<()> {
        loop {
            let mut n = self.long()?;
            if n == 0 {
                return Some(());
            }
            if n < 0 {
                n = n.checked_neg()?;
                self.long()?; // the size of the block
            }
            for _ in 0..n {
                item(self)?;
            }
        }
    }

    /// The text of a value, None inside for null
    fn value(&mut self, schema: &Schema, t: &Type, depth: u32, out: &mut CellText) -> Option<bool> {
        self.steps += 1;
        if depth > MAX_DEPTH || self.steps > MAX_STEPS {
            return None;
        }
        match t {
            Type::Null => {
                if depth > 0 {
                    out.push(b"null");
                }
                return Some(false);
            }
            Type::Boolean => out.push(if self.take(1)?[0] != 0 { b"true" } else { b"false" }),
            Type::Int | Type::Long => out.push(self.long()?.to_string().as_bytes()),
            Type::Float => out.push(&format_float(f32::from_le_bytes(self.take(4)?.try_into().ok()?))),
            Type::Double => out.push(&format_double(f64::from_le_bytes(self.take(8)?.try_into().ok()?))),
            Type::Bytes => {
                let b = self.bytes()?;
                out.push(&format_hex(b));
            }
            Type::Text => {
                let b = self.bytes()?;
                out.push(&format_text(b));
            }
            Type::Array(item) => {
                out.push(b"[");
                let mut first = true;
                self.blocks(|r| {
                    if !std::mem::take(&mut first) {
                        out.push(b", ");
                    }
                    r.value(schema, item, depth + 1, out).map(|_| ())
                })?;
                out.push(b"]");
            }
            Type::Map(item) => {
                out.push(b"{");
                let mut first = true;
                self.blocks(|r| {
                    if !std::mem::take(&mut first) {
                        out.push(b", ");
                    }
                    let key = r.bytes()?;
                    out.push(&format_text(key));
                    out.push(b": ");
                    r.value(schema, item, depth + 1, out).map(|_| ())
                })?;
                out.push(b"}");
            }
            Type::Union(all) => {
                let t = all.get(usize::try_from(self.long()?).ok()?)?;
                // (as deep as the union: a null alone is a null cell)
                if matches!(t, Type::Union(_)) {
                    return None;
                }
                return self.value(schema, t, depth, out);
            }
            Type::Named(i) => match &schema.named[*i].1 {
                Named::Open => return None,
                Named::Record(fields) => {
                    out.push(b"{");
                    for (k, (name, t)) in fields.iter().enumerate() {
                        out.push(if k > 0 { b", " } else { b"" });
                        out.push(name.as_bytes());
                        out.push(b": ");
                        self.value(schema, t, depth + 1, out)?;
                    }
                    out.push(b"}");
                }
                Named::Enum(symbols) => {
                    let symbol = symbols.get(usize::try_from(self.long()?).ok()?)?;
                    out.push(symbol.as_bytes());
                }
                Named::Fixed(n) => {
                    let b = self.take(*n)?;
                    out.push(&format_hex(b));
                }
            },
            Type::Logical(kind, base) => {
                let text = match kind {
                    Logical::Date => format_date(self.long()?),
                    Logical::Time(unit) => format_time(self.long()?, *unit),
                    Logical::Timestamp(unit) => format_timestamp(self.long()?, *unit),
                    Logical::Decimal(scale) => {
                        let b = match &**base {
                            Type::Named(i) => match schema.named[*i].1 {
                                Named::Fixed(n) => self.take(n)?,
                                _ => return None,
                            },
                            _ => self.bytes()?,
                        };
                        format_be_decimal(b, *scale)
                    }
                };
                out.push(&text);
            }
        }
        Some(true)
    }
}

/// The metadata of the file, where its blocks start, their mark
type Header = (Vec<(Vec<u8>, Vec<u8>)>, u64, [u8; 16]);

fn header(data: &[u8]) -> Option<Header> {
    let mut r = Reader::new(data);
    r.take(4)?;
    let mut keys = Vec::new();
    r.blocks(|r| {
        let key = r.bytes()?.to_vec();
        keys.push((key, r.bytes()?.to_vec()));
        Some(())
    })?;
    let mark = r.take(16)?.try_into().ok()?;
    Some((keys, r.at as u64, mark))
}

fn unpack(codec: &[u8], data: &[u8]) -> Result<Vec<u8>, ParseError> {
    match codec {
        b"" | b"null" => Ok(data.to_vec()),
        b"deflate" => unpack_block(BlockCodec::Deflate, data, MAX_BLOCK),
        // Its last 4 bytes are a checksum
        b"snappy" => unpack_block(BlockCodec::Snappy, &data[..data.len().saturating_sub(4)], MAX_BLOCK),
        b"zstandard" => unpack_block(BlockCodec::Zstd, data, MAX_BLOCK),
        _ => Err(glib::printf_s(&tr("%s compression is not supported"), codec).into()),
    }
}

/// The first records of an Avro file, its schema and its metadata
pub fn avro_read(src: &mut ByteSource, cancellable: Option<&gio::Cancellable>) -> Result<DataTable, ParseError> {
    let head = src.read_up_to(0, HEADER);
    if !head.starts_with(b"Obj\x01") {
        return Err(damaged());
    }
    let (keys, start, mark) = header(&head).or_else(|| header(&src.read_up_to(0, MAX_HEADER))).ok_or_else(damaged)?;
    let of = |name: &[u8]| keys.iter().find(|k| k.0 == name).map_or(&b""[..], |k| &k.1);
    let mut schema = Schema::default();
    let json = JsonValue::parse(of(b"avro.schema"))?;
    let root = schema.parse(&json, "", 0).ok_or_else(damaged)?;
    // The fields of a record are the columns; another value is one column
    let fields: Vec<(String, Type)> = match &root {
        Type::Named(i) => match &schema.named[*i].1 {
            Named::Record(fields) => fields.clone(),
            _ => vec![(tr("Value"), root.clone())],
        },
        _ => vec![(tr("Value"), root.clone())],
    };
    let codec = of(b"avro.codec");
    let mut t = DataTable {
        columns: fields.iter().map(|(name, kind)| (name.clone(), schema.type_name(kind, 0))).collect(),
        ..Default::default()
    };
    let (mut at, mut total, mut blocks) = (start, 0u64, 0u64);
    let mut whole = true;
    while at < src.len() {
        if blocks >= MAX_BLOCKS || cancellable.is_some_and(|c| c.is_cancelled()) {
            whole = false;
            break;
        }
        let head = src.read_up_to(at, 20);
        let mut r = Reader::new(&head);
        let sizes =
            r.long().zip(r.long()).and_then(|(n, size)| Some((u64::try_from(n).ok()?, u64::try_from(size).ok()?)));
        let Some((n, size)) = sizes.filter(|s| s.1 < src.len()) else {
            whole = false;
            t.problem = Some(tr("The file is cut or damaged after these rows."));
            break;
        };
        let data_at = at + r.at as u64;
        if t.rows.len() < ROWS && t.problem.is_none() {
            let data = if size as usize <= MAX_BLOCK { src.read(data_at, size as usize) } else { None };
            match data.ok_or_else(damaged).and_then(|d| unpack(codec, &d)) {
                Ok(data) => {
                    let mut r = Reader::new(&data);
                    for _ in 0..n.min((ROWS - t.rows.len()) as u64) {
                        let row = fields.iter().map(|(_, kind)| {
                            let mut cell = CellText::default();
                            r.value(&schema, kind, 0, &mut cell).map(|some| some.then(|| cell.finish()))
                        });
                        let Some(row) = row.collect::<Option<Vec<_>>>() else {
                            t.problem = Some(tr("The file is cut or damaged after these rows."));
                            break;
                        };
                        t.rows.push(row);
                    }
                }
                Err(e) => t.problem = Some(e.message().to_owned()),
            }
        }
        at = data_at + size;
        if src.read(at, 16).is_none_or(|m| m != mark) {
            whole = false;
            t.problem.get_or_insert_with(|| tr("The file is cut or damaged after these rows."));
            break;
        }
        at += 16;
        total = total.saturating_add(n);
        blocks += 1;
    }
    t.total = whole.then_some(total);
    t.notes.push(glib::printf_s(&ntr("%s block", "%s blocks", blocks), &count_text(blocks)));
    if !codec.is_empty() && codec != b"null" {
        t.notes.push(glib::make_valid(&codec.to_ascii_uppercase()));
    }
    t.keys = keys.into_iter().filter(|k| k.0 != b"avro.schema" && k.0 != b"avro.codec").collect();
    Ok(t)
}

pub fn avro_view_append(
    doc: &mut DocWriter,
    path: &[u8],
    cancellable: Option<&gio::Cancellable>,
) -> Result<(), ParseError> {
    data_table_append(doc, &avro_read(&mut ByteSource::open(path)?, cancellable)?);
    Ok(())
}
