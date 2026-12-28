//! Binary property lists (.plist of macOS and iOS) as a tree of keys and
//! values (formats/plist_view.rs); the XML ones are read by xml_view.

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::formats::byte_source::Fields;
use crate::formats::data_tree::{DataKind, DataTree, DataTreeNode};
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::{count_text, DocWriter, OwnedDoc, PreviewFold, PreviewStyle};

/// Limits against damaged files: an object may hold itself
const MAX_DEPTH: u32 = 64;
const MAX_ROWS: u32 = 50_000;
/// Bytes of the keys, the paths and the values shown at most: they may all
/// name the same object
const MAX_TEXT: usize = 16 * 1024 * 1024;
/// Seconds from 1970 to 2001, where the dates start
const EPOCH_2001: f64 = 978_307_200.0;

struct Plist<'a> {
    data: &'a [u8],
    offset_size: usize,
    ref_size: usize,
    n_objects: u64,
    top: u64,
    table: u64,
    rows: u32,
    /// Bytes that may still be shown
    left: usize,
}

/// An object: its type and its content
enum Object<'a> {
    Scalar(String, PreviewStyle),
    Array(&'a [u8]),
    /// The references of the keys, then of the values
    Dict(&'a [u8], &'a [u8]),
}

/// A big-endian number of any size, its last 8 bytes
fn number(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |v, &b| (v << 8) | u64::from(b))
}

impl<'a> Plist<'a> {
    fn new(data: &'a [u8]) -> Option<Plist<'a>> {
        if !data.starts_with(b"bplist") || data.len() < 40 {
            return None;
        }
        let trailer = Fields::be(&data[data.len() - 32..]);
        let (offset_size, ref_size) = (usize::from(trailer.u8(6)?), usize::from(trailer.u8(7)?));
        let sizes = 1..=8;
        (sizes.contains(&offset_size) && sizes.contains(&ref_size)).then_some(Plist {
            data,
            offset_size,
            ref_size,
            n_objects: trailer.u64(8)?,
            top: trailer.u64(16)?,
            table: trailer.u64(24)?,
            rows: 0,
            left: MAX_TEXT,
        })
    }

    fn slice(&self, at: usize, len: usize) -> Option<&'a [u8]> {
        self.data.get(at..at.checked_add(len)?)
    }

    fn object(&self, index: u64) -> Option<Object<'a>> {
        if index >= self.n_objects {
            return None;
        }
        let entry = index.checked_mul(self.offset_size as u64)?.checked_add(self.table)?;
        let at = number(self.slice(usize::try_from(entry).ok()?, self.offset_size)?);
        let at = usize::try_from(at).ok()?;
        let marker = *self.data.get(at)?;
        let (kind, low) = (marker >> 4, usize::from(marker & 0xf));
        // The count of the objects that have one: in the marker, else after it
        let counted = |unit: usize| {
            let (count, start) = if low == 0xf {
                let size = 1usize << (self.data.get(at + 1)? & 0xf).min(4);
                (usize::try_from(number(self.slice(at + 2, size)?)).ok()?, at + 2 + size)
            } else {
                (low, at + 1)
            };
            self.slice(start, count.checked_mul(unit)?)
        };
        let scalar = |text: String, style| Some(Object::Scalar(text, style));
        match kind {
            0 => match low {
                8 => scalar("false".into(), PreviewStyle::Keyword),
                9 => scalar("true".into(), PreviewStyle::Keyword),
                _ => scalar("null".into(), PreviewStyle::Keyword),
            },
            1 => {
                let bytes = self.slice(at + 1, 1 << low.min(4))?;
                // Only the numbers of 8 bytes and more have a sign
                let v = number(bytes);
                scalar(if bytes.len() >= 8 { (v as i64).to_string() } else { v.to_string() }, PreviewStyle::Number)
            }
            2 | 3 => {
                let bytes = self.slice(at + 1, 1 << low.min(4))?;
                let v = match bytes.len() {
                    4 => f64::from(f32::from_bits(number(bytes) as u32)),
                    8 => f64::from_bits(number(bytes)),
                    _ => return None,
                };
                if kind == 2 {
                    return scalar(v.to_string(), PreviewStyle::Number);
                }
                let date = gtk4::glib::DateTime::from_unix_utc((v + EPOCH_2001) as i64).ok()?;
                scalar(date.format("%Y-%m-%d %H:%M:%S UTC").ok()?.to_string(), PreviewStyle::Number)
            }
            4 => {
                let size = glib::lossy(&glib::format_size(counted(1)?.len() as u64));
                // TRANSLATORS: a value of a property list; %s is a size
                scalar(glib::lossy(&glib::printf_s(&tr("%s of data"), size.as_bytes())), PreviewStyle::Dim)
            }
            5 | 7 => scalar(glib::lossy(counted(1)?), PreviewStyle::String),
            6 => {
                let units: Vec<u16> = counted(2)?.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                scalar(String::from_utf16_lossy(&units), PreviewStyle::String)
            }
            8 => scalar(format!("UID {}", number(self.slice(at + 1, low + 1)?)), PreviewStyle::Number),
            10 | 12 => Some(Object::Array(counted(self.ref_size)?)),
            13 => {
                let refs = counted(self.ref_size * 2)?;
                let (keys, values) = refs.split_at(refs.len() / 2);
                Some(Object::Dict(keys, values))
            }
            _ => None,
        }
    }

    /// The text of the object a reference gives, for a key
    fn key(&self, reference: &[u8]) -> String {
        match self.object(number(reference)) {
            Some(Object::Scalar(text, _)) => text,
            _ => "?".into(),
        }
    }

    fn add_items(&mut self, tree: &mut DataTree, node: DataTreeNode, object: &Object, path: &str, depth: u32) {
        let (keys, values) = match object {
            Object::Scalar(..) => return,
            Object::Array(items) => (None, *items),
            Object::Dict(keys, values) => (Some(keys.chunks_exact(self.ref_size)), *values),
        };
        let mut keys = keys;
        for (i, reference) in values.chunks_exact(self.ref_size).enumerate() {
            if self.rows >= MAX_ROWS || self.left == 0 || depth >= MAX_DEPTH {
                tree.set_cut(node);
                return;
            }
            self.rows += 1;
            let (key, path) = match keys.as_mut().and_then(Iterator::next) {
                Some(k) => {
                    let key = self.key(k);
                    let path = if path.is_empty() { key.clone() } else { format!("{path}.{key}") };
                    (key, path)
                }
                None => (i.to_string(), format!("{path}[{i}]")),
            };
            let child = self.object(number(reference));
            let shown = if let Some(Object::Scalar(text, _)) = &child { text.len() } else { 0 };
            self.left = self.left.saturating_sub(key.len() + path.len() + shown);
            let kind = match child {
                Some(Object::Array(_)) => DataKind::Array,
                Some(Object::Dict(..)) => DataKind::Object,
                _ => DataKind::Value,
            };
            let row = tree.add(node, kind, Some(key.as_bytes()), Some(path.as_bytes()));
            match &child {
                Some(Object::Scalar(text, style)) => tree.set_value(row, text.as_bytes(), *style),
                Some(object) => self.add_items(tree, row, object, &path, depth + 1),
                None => tree.set_value(row, tr("damaged").as_bytes(), PreviewStyle::Error),
            }
        }
    }
}

/// The tree of a binary property list, or why there is none
pub fn plist_view_append(doc: &mut DocWriter, data: &[u8], fold: Option<&PreviewFold>) -> Result<(), ParseError> {
    let damaged = || ParseError::from(tr("Not a binary property list, or a damaged one"));
    let mut plist = Plist::new(data).ok_or_else(damaged)?;
    let top = plist.object(plist.top).ok_or_else(damaged)?;
    let mut tree = DataTree::new();
    let root = tree.root();
    if let Object::Scalar(text, style) = &top {
        let row = tree.add(root, DataKind::Value, None, None);
        tree.set_value(row, text.as_bytes(), *style);
    }
    plist.add_items(&mut tree, root, &top, "", 0);
    doc.set_layout(true, false);
    let n = u64::from(tree.n_children(root));
    let format = ntr("Binary property list · %s key", "Binary property list · %s keys", n);
    doc.append_styled(PreviewStyle::Dim, &glib::printf_s(&format, &count_text(n)));
    doc.append(b"\n\n");
    let mut body = OwnedDoc::new();
    let level = tree.level(fold);
    tree.print(&mut body.writer(), fold, level);
    doc.append_doc(&body); // with its fold points and paths
    Ok(())
}
