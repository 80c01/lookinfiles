//! HDF5 files (.h5, .hdf5, NetCDF 4, MATLAB 7.3) as a tree: the groups, the
//! datasets with their type and their shape, the attributes, the first
//! values (formats/hdf5_view.rs)

#![forbid(unsafe_code)]

use super::byte_source::ByteSource;
use super::cell_text::{format_double, format_float, format_hex, format_text, half_to_float, CELL_MAX_CHARS};
use super::data_table::CellText;
use super::hdf5_file::{fields, Attribute, Class, Hdf5, Link, Object, Shape, Storage, Type};
use crate::core::parse_error::ParseError;
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::{count_text, DocTable, DocWriter, PreviewStyle};
use gtk4::gio::{self, prelude::CancellableExt};
use std::collections::HashSet;

/// Objects and attributes shown at most
const MAX_OBJECTS: usize = 2000;
const MAX_ATTRIBUTES: usize = 1000;
const MAX_DEPTH: usize = 32;
/// Values read of a dataset
const FIRST_VALUES: usize = 24;
/// Bytes of these values
const MAX_VALUES: usize = 64 * 1024;

fn type_name(t: &Type, depth: u32) -> String {
    if depth > 3 {
        return "…".to_owned();
    }
    let bits = t.size.saturating_mul(8);
    match &t.class {
        Class::Int { signed } => format!("{}int{bits}", if *signed { "" } else { "u" }),
        Class::Float => format!("float{bits}"),
        Class::Text => format!("string ({})", t.size),
        Class::Bits => format!("bits ({bits})"),
        Class::Opaque => format!("opaque ({})", t.size),
        Class::Reference => "reference".to_owned(),
        Class::Enum(base, names) => {
            let of = |v: &str| names.iter().any(|n| n.1 == v);
            // What the Python library writes for booleans
            if names.len() == 2 && of("TRUE") && of("FALSE") {
                "bool".to_owned()
            } else {
                format!("enum<{}>", type_name(base, depth + 1))
            }
        }
        Class::Varying { text: true, .. } => "string".to_owned(),
        Class::Varying { of, .. } => format!("list<{}>", type_name(of, depth + 1)),
        Class::Array(sizes, of) => format!("{} [{}]", type_name(of, depth + 1), sizes_text(sizes)),
        Class::Compound(members) => {
            let all = members.iter().take(12).map(|(n, _, t)| format!("{n}: {}", type_name(t, depth + 1)));
            format!("{{{}}}", all.collect::<Vec<_>>().join(", "))
        }
        Class::Other => "?".to_owned(),
    }
}

fn sizes_text(sizes: &[u64]) -> String {
    let all = sizes.iter().map(|n| if *n == u64::MAX { "∞".to_owned() } else { n.to_string() });
    all.collect::<Vec<_>>().join(" × ")
}

/// How many values a shape holds
fn count(shape: &Shape) -> u64 {
    shape.as_ref().map_or(0, |s| s.iter().fold(1, |n, d| n.saturating_mul(*d)))
}

/// The text of a value; None when it is damaged
fn value(file: &Hdf5, t: &Type, data: &[u8], depth: u32, out: &mut CellText) -> Option<()> {
    if depth > 8 || out.is_cut() {
        return Some(());
    }
    let data = data.get(..t.size)?;
    let f = fields(t, data);
    let int = |signed: bool| {
        Some(match (t.size, signed) {
            (1, false) => f.u8(0)?.to_string(),
            (1, true) => (f.u8(0)? as i8).to_string(),
            (2, false) => f.u16(0)?.to_string(),
            (2, true) => (f.u16(0)? as i16).to_string(),
            (4, false) => f.u32(0)?.to_string(),
            (4, true) => (f.u32(0)? as i32).to_string(),
            (8, false) => f.u64(0)?.to_string(),
            (8, true) => (f.u64(0)? as i64).to_string(),
            _ => glib::lossy(&format_hex(data)),
        })
    };
    let list = |of: &Type, items: &[u8], n: u64, out: &mut CellText| {
        out.push(b"[");
        for i in 0..n as usize {
            if out.is_cut() {
                return Some(());
            }
            out.push(if i > 0 { b", " } else { b"" });
            value(file, of, items.get(i.checked_mul(of.size)?..)?, depth + 1, out)?;
        }
        out.push(b"]");
        Some(())
    };
    match &t.class {
        Class::Int { signed } => out.push(int(*signed)?.as_bytes()),
        Class::Float => out.push(&match t.size {
            2 => format_float(half_to_float(f.u16(0)?)),
            4 => format_float(f32::from_bits(f.u32(0)?)),
            8 => format_double(f64::from_bits(f.u64(0)?)),
            _ => format_hex(data),
        }),
        Class::Text => {
            let text = data.split(|b| *b == 0).next().unwrap_or(&[]);
            out.push(&format_text(text.trim_ascii_end()));
        }
        Class::Enum(base, names) => match names.iter().find(|n| n.0 == data) {
            Some((_, name)) => out.push(name.as_bytes()),
            None => value(file, base, data, depth + 1, out)?,
        },
        Class::Varying { text, of } => {
            let (n, address, number) = file.varying_place(data)?;
            let items = if n == 0 { Vec::new() } else { file.varying(address, number)? };
            if *text {
                out.push(&format_text(items.split(|b| *b == 0).next().unwrap_or(&[])));
            } else {
                list(of, &items, n, out)?;
            }
        }
        Class::Array(sizes, of) => list(of, data, count(&Some(sizes.clone())), out)?,
        Class::Compound(members) => {
            out.push(b"{");
            for (i, (name, offset, t)) in members.iter().enumerate() {
                if out.is_cut() {
                    return Some(());
                }
                out.push(if i > 0 { b", " } else { b"" });
                out.push(name.as_bytes());
                out.push(b": ");
                value(file, t, data.get(*offset..)?, depth + 1, out)?;
            }
            out.push(b"}");
        }
        Class::Bits | Class::Opaque | Class::Reference | Class::Other => out.push(&format_hex(data)),
    }
    Some(())
}

/// The first values of data, of n in all
fn values(file: &Hdf5, t: &Type, data: &[u8], n: u64, single: bool) -> Vec<u8> {
    let mut out = CellText::default();
    let shown = n.min(FIRST_VALUES as u64) as usize;
    for i in 0..shown {
        out.push(if i > 0 { b", " } else { b"" });
        let item = i.checked_mul(t.size).and_then(|at| data.get(at..));
        if item.and_then(|d| value(file, t, d, 0, &mut out)).is_none() {
            out.push("…".as_bytes());
            break;
        }
    }
    if n > shown as u64 {
        out.push(", …".as_bytes());
    }
    let text = out.finish();
    if single {
        text
    } else {
        [b"[", &text[..], b"]"].concat()
    }
}

fn dataset_values(file: &Hdf5, o: &Object) -> Vec<u8> {
    let (Some(t), n) = (&o.kind, count(&o.shape)) else { return Vec::new() };
    let len = t.size.saturating_mul(n.min(FIRST_VALUES as u64) as usize).min(MAX_VALUES);
    let data = match &o.storage {
        Some(Storage::Compact(data)) => Some(data.clone()),
        Some(Storage::Contiguous(Some(at))) => file.read(*at, len),
        _ => None,
    };
    let single = o.shape.as_ref().is_some_and(Vec::is_empty);
    data.filter(|_| n > 0 && t.size > 0).map_or(Vec::new(), |d| values(file, t, &d, n, single))
}

fn shape_text(o: &Object) -> String {
    match &o.shape {
        None => tr("empty"),
        Some(s) if s.is_empty() => tr("a single value"),
        Some(s) => {
            let grows = !o.max_shape.is_empty() && o.max_shape != *s;
            let max = if grows { format!(" ({})", sizes_text(&o.max_shape)) } else { String::new() };
            sizes_text(s) + &max
        }
    }
}

fn storage_text(o: &Object) -> String {
    let mut parts = Vec::new();
    if let Some(Storage::Chunked(sizes)) = &o.storage {
        parts.push(glib::lossy(&glib::printf_s(&tr("blocks of %s"), sizes_text(sizes).as_bytes())));
    }
    parts.extend(o.filters.iter().map(|(id, name)| match id {
        1 => "deflate".to_owned(),
        2 => "shuffle".to_owned(),
        3 => "fletcher32".to_owned(),
        4 => "szip".to_owned(),
        5 => "nbit".to_owned(),
        6 => "scaleoffset".to_owned(),
        307 => "bzip2".to_owned(),
        32000 => "lzf".to_owned(),
        32001 => "blosc".to_owned(),
        32004 => "lz4".to_owned(),
        32008 => "bitshuffle".to_owned(),
        32015 => "zstd".to_owned(),
        _ if name.is_empty() => format!("#{id}"),
        _ => name.clone(),
    }));
    parts.join(" · ")
}

/// What the tree holds
#[derive(Default)]
struct Found {
    /// Name, type, shape, storage, first values
    rows: Vec<[Vec<u8>; 5]>,
    /// Object, name, value
    attributes: Vec<[Vec<u8>; 3]>,
    groups: u64,
    datasets: u64,
    cut: bool,
}

struct Walk<'a, 's> {
    file: &'a Hdf5<'s>,
    cancellable: Option<&'a gio::Cancellable>,
    seen: HashSet<u64>,
    found: Found,
}

impl Walk<'_, '_> {
    fn attributes(&mut self, path: &str, all: &[Attribute]) {
        for a in all {
            if self.found.attributes.len() >= MAX_ATTRIBUTES {
                self.found.cut = true;
                return;
            }
            let single = a.shape.as_ref().is_some_and(Vec::is_empty);
            let text = if a.kind.size == 0 {
                Vec::new()
            } else {
                values(self.file, &a.kind, &a.data, count(&a.shape), single)
            };
            self.found.attributes.push([path.as_bytes().to_vec(), a.name.clone().into_bytes(), text]);
        }
    }

    fn row(&mut self, depth: usize, name: &str, cells: [Vec<u8>; 4]) {
        let mut shown = "  ".repeat(depth).into_bytes();
        shown.extend(format_text(name.as_bytes()));
        let [a, b, c, d] = cells;
        self.found.rows.push([shown, a, b, c, d]);
    }

    fn group(&mut self, mut o: Object, path: &str, depth: usize) {
        // By name: large groups are kept in the order of a hash
        o.links.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, link) in o.links {
            if self.found.rows.len() >= MAX_OBJECTS || self.cancellable.is_some_and(|c| c.is_cancelled()) {
                self.found.cut = true;
                return;
            }
            let arrow = |to: String| [format!("→ {to}").into_bytes(), Vec::new(), Vec::new(), Vec::new()];
            let address = match link {
                Link::Hard(address) => address,
                Link::Soft(to) => {
                    self.row(depth, &name, arrow(to));
                    continue;
                }
                Link::External(file, to) => {
                    self.row(depth, &name, arrow(format!("{file}:{to}")));
                    continue;
                }
            };
            if !self.seen.insert(address) {
                // An object that has several names
                self.row(depth, &name, arrow(tr("shown above")));
                continue;
            }
            let Some(o) = self.file.object(address) else {
                self.row(depth, &name, [tr("damaged").into_bytes(), Vec::new(), Vec::new(), Vec::new()]);
                continue;
            };
            let path = format!("{path}/{name}");
            self.attributes(&path, &o.attributes);
            if let Some(t) = o.kind.as_ref().filter(|_| o.storage.is_some()) {
                self.found.datasets += 1;
                let values = dataset_values(self.file, &o);
                let kind = type_name(t, 0).into_bytes();
                self.row(depth, &name, [kind, shape_text(&o).into_bytes(), storage_text(&o).into_bytes(), values]);
            } else if let Some(t) = &o.kind {
                let kind = glib::printf_s(&tr("named type: %s"), type_name(t, 0).as_bytes());
                self.row(depth, &name, [kind, Vec::new(), Vec::new(), Vec::new()]);
            } else {
                self.found.groups += 1;
                self.row(depth, &format!("{name}/"), [const { Vec::new() }; 4]);
                if depth < MAX_DEPTH {
                    self.group(o, &path, depth + 1);
                }
            }
        }
    }
}

/// The tree of an HDF5 file
pub fn hdf5_append(
    doc: &mut DocWriter,
    src: ByteSource,
    cancellable: Option<&gio::Cancellable>,
) -> Result<(), ParseError> {
    let damaged = || ParseError::from(tr("Not an HDF5 file, or a damaged one"));
    let file = Hdf5::open(src).ok_or_else(damaged)?;
    let root = file.object(file.root).ok_or_else(damaged)?;
    let mut walk = Walk { file: &file, cancellable, seen: HashSet::from([file.root]), found: Found::default() };
    walk.attributes("/", &root.attributes);
    walk.group(root, "", 0);
    let found = walk.found;
    let datasets = ntr("%s dataset", "%s datasets", found.datasets);
    let groups = ntr("%s group", "%s groups", found.groups);
    let parts =
        [glib::printf_s(&datasets, &count_text(found.datasets)), glib::printf_s(&groups, &count_text(found.groups))];
    doc.append_styled(PreviewStyle::Dim, &parts.join(" · ".as_bytes()));
    doc.append(b"\n\n");
    let mut table = DocTable::new(5);
    table.set_header(&[tr("Name"), tr("Type"), tr("Shape"), tr("Storage"), tr("First values")]);
    table.set_max_cell_width(60);
    found.rows.iter().for_each(|r| table.add_row(r));
    if !found.rows.is_empty() {
        doc.add_table(&table);
    }
    if found.cut {
        doc.note(tr("Only the first objects and attributes are shown.").as_bytes());
    }
    if !found.attributes.is_empty() {
        doc.section(tr("Attributes").as_bytes());
        let mut table = DocTable::new(3);
        table.set_header(&[tr("Object"), tr("Attribute"), tr("Value")]);
        table.set_max_cell_width(CELL_MAX_CHARS as u32 / 2);
        found.attributes.iter().for_each(|a| table.add_row(a));
        doc.add_table(&table);
    }
    Ok(())
}
