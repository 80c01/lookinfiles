//! Apache ORC files (.orc): the first rows, the schema
//! (formats/orc_view.rs); orc_streams.rs reads the runs of values

#![forbid(unsafe_code)]

use super::byte_source::ByteSource;
use super::cell_text::{
    format_be_decimal, format_date, format_double, format_float, format_hex, format_text, format_timestamp, NANOS,
};
use super::data_table::{data_table_append, CellText, DataTable, COLUMNS, ROWS};
use super::orc_streams::{Packing, Proto, SharedSource, Stream};
use super::parquet_codec::BlockCodec;
use crate::core::parse_error::ParseError;
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::{count_text, DocWriter};
use gtk4::gio::{self, prelude::CancellableExt};
use std::cell::RefCell;
use std::collections::HashMap;

/// The description of the file, of a stripe at most
const MAX_FOOTER: u64 = 64 * 1024 * 1024;
const MAX_BLOCK: u64 = 64 * 1024 * 1024;
/// The distinct strings of a column at most
const MAX_DICTIONARY: usize = 64 * 1024 * 1024;
/// Items of the lists of a column read at most: the next ones show "…"
const MAX_ITEMS: usize = 20_000;
const MAX_TYPES: usize = 100_000;
const MAX_DEPTH: u32 = 32;
/// Columns read at most, inner ones included
const MAX_READS: u32 = 20_000;
/// 2015-01-01, from which the times are counted
const EPOCH: i64 = 1_420_070_400;

// Kinds of stream
const PRESENT: u64 = 0;
const DATA: u64 = 1;
const LENGTH: u64 = 2;
const DICTIONARY: u64 = 3;
const SECONDARY: u64 = 5;

fn damaged() -> ParseError {
    tr("Not an ORC file, or a damaged one").into()
}

struct Type {
    kind: u64,
    children: Vec<usize>,
    names: Vec<String>,
    scale: u64,
}

fn parse_types(footer: &[u8]) -> Option<Vec<Type>> {
    let mut all = Vec::new();
    for t in Proto::parts(footer, 4).take(MAX_TYPES) {
        let children: Vec<usize> = Proto::numbers(t, 2).into_iter().map(|n| n as usize).collect();
        // (a type is before those inside it: they cannot turn in circles)
        if children.iter().any(|c| *c <= all.len()) {
            return None;
        }
        all.push(Type {
            kind: Proto::number(t, 1),
            children,
            names: Proto::parts(t, 3).map(glib::lossy).collect(),
            scale: Proto::number(t, 6),
        });
    }
    (!all.is_empty() && all.iter().all(|t| t.children.iter().all(|c| *c < all.len()))).then_some(all)
}

fn type_name(types: &[Type], i: usize, depth: u32) -> String {
    if depth > 4 {
        return "…".to_owned();
    }
    let t = &types[i];
    let of = |k: usize| t.children.get(k).map_or(String::new(), |c| type_name(types, *c, depth + 1));
    let simple = [
        "boolean",
        "tinyint",
        "smallint",
        "int",
        "bigint",
        "float",
        "double",
        "string",
        "binary",
        "timestamp",
        "",
        "",
        "",
        "",
        "",
        "date",
        "varchar",
        "char",
        "timestamp (UTC)",
    ];
    match t.kind {
        10 => format!("array<{}>", of(0)),
        11 => format!("map<{}, {}>", of(0), of(1)),
        12 => {
            let fields = t.names.iter().zip(0..20).map(|(n, k)| format!("{n}: {}", of(k)));
            format!("struct<{}>", fields.collect::<Vec<_>>().join(", "))
        }
        13 => format!("union<{}>", (0..t.children.len().min(20)).map(of).collect::<Vec<_>>().join(", ")),
        14 => format!("decimal ({})", t.scale),
        k => simple.get(k as usize).copied().unwrap_or("?").to_owned(),
    }
}

type Cells = Vec<Option<Vec<u8>>>;

/// A group of rows: its streams, how each column is written
struct Stripe<'a, 's> {
    src: &'a SharedSource<'s>,
    packing: Packing,
    types: &'a [Type],
    /// (column, kind) -> offset, length
    streams: HashMap<(u64, u64), (u64, u64)>,
    /// The encoding of each column, the size of its dictionary
    encodings: Vec<(u64, u64)>,
    /// The time zone of the machine that wrote it
    zone: Option<gtk4::glib::TimeZone>,
    reads: u32,
}

/// The unpacked bytes of a part of the file
fn part(src: &SharedSource, packing: Packing, at: u64, len: u64) -> Option<Vec<u8>> {
    if len > MAX_FOOTER {
        return None;
    }
    Stream::new(src, packing, at, len)?.all(MAX_FOOTER as usize)
}

impl<'a, 's> Stripe<'a, 's> {
    fn new(src: &'a SharedSource<'s>, packing: Packing, types: &'a [Type], info: &[u8]) -> Option<Stripe<'a, 's>> {
        let [offset, index, data, footer] = [1, 2, 3, 4].map(|f| Proto::number(info, f));
        let footer = part(src, packing, offset.checked_add(index)?.checked_add(data)?, footer)?;
        let mut streams = HashMap::new();
        let mut at = offset;
        for s in Proto::parts(&footer, 1) {
            let len = Proto::number(s, 3);
            streams.insert((Proto::number(s, 2), Proto::number(s, 1)), (at, len));
            at = at.checked_add(len)?;
        }
        let zone = Proto::parts(&footer, 3).next().map(glib::lossy);
        Some(Stripe {
            src,
            packing,
            types,
            streams,
            encodings: Proto::parts(&footer, 2).map(|e| (Proto::number(e, 1), Proto::number(e, 2))).collect(),
            zone: zone.filter(|z| zone_usable(z)).map(|z| gtk4::glib::TimeZone::new(Some(&z))),
            reads: 0,
        })
    }

    fn stream(&self, column: usize, kind: u64) -> Option<Stream<'a, 's>> {
        let &(at, len) = self.streams.get(&(column as u64, kind))?;
        Stream::new(self.src, self.packing, at, len)
    }

    /// The text of the first n values of a column, None for null
    fn column(&mut self, c: usize, n: usize, depth: u32) -> Option<Cells> {
        self.reads += 1;
        if depth > MAX_DEPTH || self.reads > MAX_READS {
            return None;
        }
        let present = match self.stream(c, PRESENT) {
            Some(mut s) if n > 0 => Some(s.booleans(n)?),
            _ => None,
        };
        let some = present.as_ref().map_or(n, |p| p.iter().filter(|b| **b).count());
        let mut values = if some > 0 { self.values(c, some, depth)? } else { Vec::new() }.into_iter();
        Some(match present {
            Some(p) => p.into_iter().map(|b| if b { values.next() } else { None }).collect(),
            None => values.map(Some).collect(),
        })
    }

    /// The strings of a column
    fn strings(&self, c: usize, n: usize, dictionary: Option<u64>, second: bool) -> Option<Vec<Vec<u8>>> {
        let size = |v: i64| usize::try_from(v).ok();
        let Some(count) = dictionary else {
            let lengths = self.stream(c, LENGTH)?.integers(n, false, second)?;
            let mut data = self.stream(c, DATA);
            let mut one = |len: i64| if len == 0 { Some(Vec::new()) } else { data.as_mut()?.take(size(len)?) };
            return lengths.into_iter().map(&mut one).collect();
        };
        let count = usize::try_from(count).ok().filter(|c| *c <= MAX_DICTIONARY / 8)?;
        let indices = self.stream(c, DATA)?.integers(n, false, second)?;
        // Up to the last string needed
        let needed = indices.iter().max().copied().and_then(size)?.checked_add(1).filter(|m| *m <= count)?;
        let lengths = self.stream(c, LENGTH)?.integers(needed, false, second)?;
        let mut starts = vec![0usize];
        for len in lengths {
            starts.push(starts[starts.len() - 1].checked_add(size(len)?).filter(|e| *e <= MAX_DICTIONARY)?);
        }
        let total = starts[needed];
        let data = if total == 0 { Vec::new() } else { self.stream(c, DICTIONARY)?.take(total)? };
        indices.into_iter().map(|i| Some(data[starts[size(i)?]..starts[size(i)? + 1]].to_vec())).collect()
    }

    /// The items of n lists: how many each has, those of the children
    fn lists(&mut self, c: usize, n: usize, second: bool, depth: u32) -> Option<(Vec<usize>, Vec<Cells>)> {
        let lengths = self.stream(c, LENGTH)?.integers(n, false, second)?;
        let lengths = lengths.into_iter().map(|l| usize::try_from(l).ok()).collect::<Option<Vec<_>>>()?;
        let total = lengths.iter().fold(0usize, |t, l| t.saturating_add(*l)).min(MAX_ITEMS);
        let types = self.types;
        let children = types[c].children.iter().map(|&k| self.column(k, total, depth + 1)).collect::<Option<_>>()?;
        Some((lengths, children))
    }

    /// The text of n values that are not null
    fn values(&mut self, c: usize, n: usize, depth: u32) -> Option<Vec<Vec<u8>>> {
        let &(encoding, dictionary) = self.encodings.get(c)?;
        let (second, dictionary) = (encoding >= 2, (encoding % 2 == 1).then_some(dictionary));
        let types = self.types;
        let t = &types[c];
        let text = |v: &Option<Vec<u8>>| v.clone().unwrap_or_else(|| b"null".to_vec());
        Some(match t.kind {
            0 => {
                let all = self.stream(c, DATA)?.booleans(n)?;
                all.into_iter().map(|b| if b { b"true".to_vec() } else { b"false".to_vec() }).collect()
            }
            1 => {
                let all = self.stream(c, DATA)?.byte_runs(n)?;
                all.into_iter().map(|b| (b as i8).to_string().into_bytes()).collect()
            }
            2..=4 => {
                let all = self.stream(c, DATA)?.integers(n, true, second)?;
                all.into_iter().map(|v| v.to_string().into_bytes()).collect()
            }
            15 => self.stream(c, DATA)?.integers(n, true, second)?.into_iter().map(format_date).collect(),
            5 => {
                let mut s = self.stream(c, DATA)?;
                let mut one = |_| Some(format_float(f32::from_le_bytes(s.take(4)?.try_into().ok()?)));
                (0..n).map(&mut one).collect::<Option<_>>()?
            }
            6 => {
                let mut s = self.stream(c, DATA)?;
                let mut one = |_| Some(format_double(f64::from_le_bytes(s.take(8)?.try_into().ok()?)));
                (0..n).map(&mut one).collect::<Option<_>>()?
            }
            7 | 16 | 17 => self.strings(c, n, dictionary, second)?.iter().map(|s| format_text(s)).collect(),
            8 => self.strings(c, n, dictionary, second)?.iter().map(|s| format_hex(s)).collect(),
            9 | 18 => {
                let seconds = self.stream(c, DATA)?.integers(n, true, second)?;
                let nanos = self.stream(c, SECONDARY)?.integers(n, false, second)?;
                let zone = self.zone.as_ref().filter(|_| t.kind == 9);
                seconds.into_iter().zip(nanos).map(|(s, n)| timestamp(s, n, zone)).collect()
            }
            14 => {
                let mut data = self.stream(c, DATA)?;
                let scales = self.stream(c, SECONDARY)?.integers(n, true, second)?;
                let mut one = |scale: i64| {
                    let v = data.varint()?;
                    let v = (v >> 1) as i128 ^ -((v & 1) as i128);
                    Some(format_be_decimal(&v.to_be_bytes(), i32::try_from(scale).ok()?))
                };
                scales.into_iter().map(&mut one).collect::<Option<_>>()?
            }
            10 | 11 => {
                let (lengths, children) = self.lists(c, n, second, depth)?;
                let (open, close) = if t.kind == 10 { (b"[", b"]") } else { (b"{", b"}") };
                let first = children.first()?;
                let mut from = 0usize;
                let mut one = |len: usize| {
                    let mut out = CellText::default();
                    out.push(open);
                    for i in from..from.saturating_add(len) {
                        out.push(if i > from { b", " } else { b"" });
                        let Some(v) = first.get(i).filter(|_| !out.is_cut()) else {
                            out.push("…".as_bytes());
                            break;
                        };
                        out.push(&text(v));
                        if let Some(value) = children.get(1).filter(|_| t.kind == 11) {
                            out.push(b": ");
                            out.push(&value.get(i).map(text).unwrap_or_default());
                        }
                    }
                    out.push(close);
                    from = from.saturating_add(len);
                    out.finish()
                };
                lengths.into_iter().map(&mut one).collect()
            }
            12 => {
                let mut all: Vec<CellText> = (0..n).map(|_| CellText::default()).collect();
                all.iter_mut().for_each(|out| out.push(b"{"));
                for (k, &child) in t.children.iter().enumerate() {
                    if all.iter().all(CellText::is_cut) {
                        break;
                    }
                    let cells = self.column(child, n, depth + 1)?;
                    for (out, v) in all.iter_mut().zip(&cells) {
                        out.push(if k > 0 { b", " } else { b"" });
                        out.push(t.names.get(k).map_or(b"", |n| n.as_bytes()));
                        out.push(b": ");
                        out.push(&text(v));
                    }
                }
                all.iter_mut().for_each(|out| out.push(b"}"));
                all.into_iter().map(CellText::finish).collect()
            }
            13 => {
                let tags = self.stream(c, DATA)?.byte_runs(n)?;
                let mut children = Vec::new();
                for (k, &child) in t.children.iter().enumerate() {
                    let n = tags.iter().filter(|t| usize::from(**t) == k).count();
                    children.push(self.column(child, n, depth + 1)?.into_iter());
                }
                let mut one = |tag: u8| Some(text(&children.get_mut(usize::from(tag))?.next()?));
                tags.into_iter().map(&mut one).collect::<Option<_>>()?
            }
            _ => return None,
        })
    }
}

/// The name of a zone ("Europe/Paris"), not the path of a file: GLib would
/// open it
fn zone_usable(name: &str) -> bool {
    let known = |c: char| c.is_ascii_alphanumeric() || "/_+-:".contains(c);
    !name.starts_with('/') && name.chars().all(known)
}

/// A time: seconds since 2015 where it was written, nanoseconds whose
/// zeroes at the end are counted
fn timestamp(seconds: i64, nanos: i64, zone: Option<&gtk4::glib::TimeZone>) -> Vec<u8> {
    use gtk4::glib::TimeType;
    let zeroes = (nanos & 7) as u32;
    let nanos = (nanos >> 3).wrapping_mul(if zeroes > 0 { 10i64.pow(zeroes + 1) } else { 1 });
    let offset = |kind: TimeType, at: i64| {
        let found = zone.map(|z| z.offset(z.find_interval(kind, at)));
        i64::from(found.unwrap_or(0))
    };
    let mut at = seconds.saturating_add(EPOCH - offset(TimeType::Standard, EPOCH));
    if at < 0 && nanos > 999_999 {
        at -= 1; // the writers round these towards zero
    }
    let at = at.saturating_add(offset(TimeType::Universal, at));
    match at.checked_mul(1_000_000_000).and_then(|t| t.checked_add(nanos)) {
        Some(t) => format_timestamp(t, NANOS),
        None => format_timestamp(at.saturating_mul(1000), super::cell_text::MILLIS),
    }
}

/// The first rows of an ORC file, its schema and its metadata
pub fn orc_read(mut src: ByteSource, cancellable: Option<&gio::Cancellable>) -> Result<DataTable, ParseError> {
    let len = src.len();
    let tail = src.read_up_to(len.saturating_sub(256), 256);
    let ps_len = usize::from(*tail.last().ok_or_else(damaged)?);
    let ps_end = tail.len() - 1;
    let ps = ps_end.checked_sub(ps_len).map(|at| &tail[at..ps_end]).ok_or_else(damaged)?;
    if Proto::parts(ps, 8000).next() != Some(b"ORC") {
        return Err(damaged());
    }
    let (codec, name) = match Proto::number(ps, 2) {
        0 => (None, ""),
        1 => (Some(BlockCodec::Deflate), "ZLIB"),
        2 => (Some(BlockCodec::Snappy), "SNAPPY"),
        4 => (Some(BlockCodec::Lz4Block), "LZ4"),
        5 => (Some(BlockCodec::Zstd), "ZSTD"),
        k => {
            let name = if k == 3 { "LZO" } else { "?" };
            return Err(glib::printf_s(&tr("%s compression is not supported"), name.as_bytes()).into());
        }
    };
    let packing = Packing { codec, block: Proto::number(ps, 3).clamp(1, MAX_BLOCK) as usize };
    let source = RefCell::new(src);
    let footer_len = Proto::number(ps, 1);
    let footer_at = (len - 1 - ps_len as u64).checked_sub(footer_len).ok_or_else(damaged)?;
    let footer = part(&source, packing, footer_at, footer_len).ok_or_else(damaged)?;
    let types = parse_types(&footer).ok_or_else(damaged)?;
    // The fields of the record are the columns; another value is one column
    let columns: Vec<(String, usize)> = match &types[0] {
        t if t.kind == 12 => t.names.iter().cloned().zip(t.children.iter().copied()).collect(),
        _ => vec![(tr("Value"), 0)],
    };
    let mut t = DataTable {
        columns: columns.iter().map(|(n, c)| (n.clone(), type_name(&types, *c, 0))).collect(),
        total: Some(Proto::number(&footer, 6)),
        ..Default::default()
    };
    let stripes: Vec<&[u8]> = Proto::parts(&footer, 3).collect();
    for info in &stripes {
        if t.rows.len() >= ROWS || cancellable.is_some_and(|c| c.is_cancelled()) {
            break;
        }
        let n = Proto::number(info, 5).min((ROWS - t.rows.len()) as u64) as usize;
        let read = || -> Option<Vec<Cells>> {
            let mut stripe = Stripe::new(&source, packing, &types, info)?;
            columns.iter().take(COLUMNS).map(|(_, c)| stripe.column(*c, n, 0)).collect()
        };
        let Some(cells) = read() else {
            t.problem = Some(tr("The file is cut or damaged after these rows."));
            break;
        };
        let mut cells: Vec<_> = cells.into_iter().map(Vec::into_iter).collect();
        t.rows.extend((0..n).map(|_| cells.iter_mut().map(|c| c.next().flatten()).collect::<Vec<_>>()));
    }
    let n = stripes.len() as u64;
    t.notes.push(glib::printf_s(&ntr("%s stripe", "%s stripes", n), &count_text(n)));
    if !name.is_empty() {
        t.notes.push(name.as_bytes().to_vec());
    }
    for item in Proto::parts(&footer, 5) {
        let of = |field| Proto::parts(item, field).next().unwrap_or_default().to_vec();
        t.keys.push((of(1), of(2)));
    }
    Ok(t)
}

pub fn orc_view_append(
    doc: &mut DocWriter,
    path: &[u8],
    cancellable: Option<&gio::Cancellable>,
) -> Result<(), ParseError> {
    data_table_append(doc, &orc_read(ByteSource::open(path)?, cancellable)?);
    Ok(())
}
