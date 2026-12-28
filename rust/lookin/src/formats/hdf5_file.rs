//! The structure of an HDF5 file (formats/hdf5_file.rs): groups, datasets,
//! their types and their attributes, written by the old versions of the
//! library or by the new ones. Nothing here is shown: hdf5_view.rs does it.

#![forbid(unsafe_code)]

use super::byte_source::{ByteSource, Fields};
use std::cell::RefCell;
use std::collections::HashMap;

const SIGNATURE: &[u8] = b"\x89HDF\r\n\x1a\n";
/// A header, a node, a heap at most
const MAX_PART: usize = 16 * 1024 * 1024;
/// Messages of an object, links of a group at most
const MAX_MESSAGES: usize = 20_000;
const MAX_LINKS: usize = 20_000;
/// Nested types, levels of a tree
const MAX_DEPTH: u32 = 24;
/// Collections of texts kept
const MAX_COLLECTIONS: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub enum Class {
    Int {
        signed: bool,
    },
    Float,
    Text,
    Bits,
    Opaque,
    /// Name, offset, type
    Compound(Vec<(String, usize, Type)>),
    Reference,
    /// The names of the values
    Enum(Box<Type>, Vec<(Vec<u8>, String)>),
    /// Values of any length: text, or a list
    Varying {
        text: bool,
        of: Box<Type>,
    },
    Array(Vec<u64>, Box<Type>),
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Type {
    pub class: Class,
    pub size: usize,
    pub big_endian: bool,
}

/// None: no value at all; empty: a single one
pub type Shape = Option<Vec<u64>>;

#[derive(Clone, Debug)]
pub struct Attribute {
    pub name: String,
    pub kind: Type,
    pub shape: Shape,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// The address of an object
    Hard(u64),
    Soft(String),
    /// A file, a path in it
    External(String, String),
}

/// Where the values of a dataset are
#[derive(Clone, Debug, PartialEq)]
pub enum Storage {
    /// In the header of the dataset
    Compact(Vec<u8>),
    /// Its address; none when nothing was written
    Contiguous(Option<u64>),
    Chunked(Vec<u64>),
    Other,
}

#[derive(Clone, Debug, Default)]
pub struct Object {
    pub kind: Option<Type>,
    pub shape: Shape,
    pub max_shape: Vec<u64>,
    pub storage: Option<Storage>,
    /// The numbers of the filters: 1 is deflate
    pub filters: Vec<(u16, String)>,
    pub attributes: Vec<Attribute>,
    pub links: Vec<(String, Link)>,
}

/// A message of a header: its type, its flags, its bytes
type Message = (u16, u8, Vec<u8>);
/// A collection of values of any length, by their number
type Collection = HashMap<u32, Vec<u8>>;

pub struct Hdf5<'s> {
    src: RefCell<ByteSource<'s>>,
    base: u64,
    offset_size: usize,
    length_size: usize,
    pub root: u64,
    /// The version of the superblock
    pub version: u8,
    collections: RefCell<HashMap<u64, Collection>>,
}

/// Numbers read one after the other
#[derive(Clone, Copy)]
struct Cursor<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8], at: usize) -> Self {
        Cursor { data, at }
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let part = self.data.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(part)
    }

    /// A little-endian number of n bytes, up to 8 of them
    fn number(&mut self, n: usize) -> Option<u64> {
        (n <= 8).then_some(())?;
        Some(self.take(n)?.iter().rev().fold(0, |v, b| (v << 8) | u64::from(*b)))
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    /// A text up to its NUL, that takes a multiple of pad bytes
    fn name(&mut self, pad: usize) -> Option<String> {
        let rest = self.data.get(self.at..)?;
        let len = rest.iter().position(|b| *b == 0)?;
        self.at += (len + 1).next_multiple_of(pad);
        Some(String::from_utf8_lossy(&rest[..len]).into_owned())
    }
}

/// The number of bytes that hold n
fn bytes_for(n: u64) -> usize {
    (n.max(1).ilog2() / 8) as usize + 1
}

/// A type and the bytes that its description takes
fn parse_type(data: &[u8], depth: u32) -> Option<(Type, usize)> {
    if depth > MAX_DEPTH {
        return None;
    }
    let mut c = Cursor::new(data, 0);
    let head = c.u8()?;
    let (class, version) = (head & 15, head >> 4);
    let bits = c.number(3)?;
    let size = c.number(4)? as usize;
    let pad = if version < 3 { 8 } else { 1 };
    let inner = |c: &mut Cursor| {
        let (t, used) = parse_type(c.data.get(c.at..)?, depth + 1)?;
        c.at += used;
        Some(t)
    };
    let class = match class {
        0 | 4 => {
            c.take(4)?;
            if class == 0 {
                Class::Int { signed: bits & 8 != 0 }
            } else {
                Class::Bits
            }
        }
        1 => {
            c.take(12)?;
            Class::Float
        }
        2 => {
            c.take(2)?;
            Class::Other
        }
        3 => Class::Text,
        5 => {
            c.take((bits & 0xff) as usize)?;
            Class::Opaque
        }
        6 => {
            let mut members = Vec::new();
            for _ in 0..bits & 0xffff {
                let name = c.name(pad)?;
                let offset = c.number(if version < 3 { 4 } else { bytes_for(size as u64) })? as usize;
                let dims = if version == 1 {
                    let rank = c.u8()?;
                    c.take(11)?;
                    let dims = (0..4).map(|_| c.number(4)).collect::<Option<Vec<_>>>()?;
                    dims.into_iter().take(rank.into()).collect()
                } else {
                    Vec::new()
                };
                let mut t = inner(&mut c)?;
                if !dims.is_empty() {
                    let n = dims.iter().try_fold(1usize, |n, d| n.checked_mul(*d as usize))?;
                    t = Type {
                        size: t.size.checked_mul(n)?,
                        big_endian: false,
                        class: Class::Array(dims, Box::new(t)),
                    };
                }
                members.push((name, offset, t));
            }
            Class::Compound(members)
        }
        7 => Class::Reference,
        8 => {
            let base = inner(&mut c)?;
            let names = (0..bits & 0xffff).map(|_| c.name(pad)).collect::<Option<Vec<_>>>()?;
            let values = names.into_iter().map(|n| Some((c.take(base.size)?.to_vec(), n))).collect::<Option<_>>()?;
            Class::Enum(Box::new(base), values)
        }
        9 => Class::Varying { text: bits & 15 == 1, of: Box::new(inner(&mut c)?) },
        10 => {
            let rank = c.u8()?;
            c.take(if version < 3 { 3 } else { 0 })?;
            let dims = (0..rank).map(|_| c.number(4)).collect::<Option<Vec<_>>>()?;
            c.take(if version < 3 { usize::from(rank) * 4 } else { 0 })?;
            Class::Array(dims, Box::new(inner(&mut c)?))
        }
        _ => return None,
    };
    Some((Type { class, size, big_endian: bits & 1 == 1 }, c.at))
}

impl<'s> Hdf5<'s> {
    pub fn open(mut src: ByteSource<'s>) -> Option<Hdf5<'s>> {
        // At the start, or after a block of the user: 512 bytes, 1024...
        let len = src.len();
        let mut starts = std::iter::once(0).chain((9..40).map(|n| 1u64 << n));
        let base =
            starts.by_ref().take_while(|at| *at < len).find(|at| src.read(*at, 8).is_some_and(|s| s == SIGNATURE))?;
        let head = src.read_up_to(base, 128);
        let version = *head.get(8)?;
        // (the base address it holds is not read: the file may have been moved)
        let (sizes, mut at) = match version {
            0 => (13, 24),
            1 => (13, 28),
            2 | 3 => (9, 12),
            _ => return None,
        };
        let (offset_size, length_size) = (usize::from(*head.get(sizes)?), usize::from(*head.get(sizes + 1)?));
        if !matches!(offset_size, 2 | 4 | 8) || !matches!(length_size, 2 | 4 | 8) {
            return None;
        }
        // The entry of the root group, or its address
        at += offset_size * if version < 2 { 5 } else { 3 };
        let root = Cursor::new(&head, at).number(offset_size)?;
        Some(Hdf5 {
            src: RefCell::new(src),
            base,
            offset_size,
            length_size,
            root,
            version,
            collections: RefCell::default(),
        })
    }

    /// The bytes at an address of the file
    pub fn read(&self, address: u64, len: usize) -> Option<Vec<u8>> {
        (len <= MAX_PART).then_some(())?;
        self.src.borrow_mut().read(self.base.checked_add(address)?, len)
    }

    fn read_up_to(&self, address: u64, max: usize) -> Vec<u8> {
        self.base.checked_add(address).map_or(Vec::new(), |at| self.src.borrow_mut().read_up_to(at, max))
    }

    fn address(&self, c: &mut Cursor) -> Option<u64> {
        c.number(self.offset_size)
    }

    /// Whether an address leads somewhere
    fn is_set(&self, address: u64) -> bool {
        address != u64::MAX >> (64 - self.offset_size * 8)
    }

    fn length(&self, c: &mut Cursor) -> Option<u64> {
        c.number(self.length_size)
    }

    // --- Headers of objects ---

    fn messages(&self, address: u64) -> Option<Vec<Message>> {
        let head = self.read_up_to(address, 64);
        let mut all = Vec::new();
        // The blocks to read: where, how long
        let mut blocks: Vec<(u64, u64)> = Vec::new();
        let (new, ordered);
        if head.starts_with(b"OHDR") {
            let flags = *head.get(5)?;
            let mut c = Cursor::new(&head, 6);
            c.take(if flags & 0x20 != 0 { 16 } else { 0 })?;
            c.take(if flags & 0x10 != 0 { 4 } else { 0 })?;
            let size = c.number(1 << (flags & 3))?;
            blocks.push((address.checked_add(c.at as u64)?, size));
            (new, ordered) = (true, flags & 4 != 0);
        } else {
            if head.first() != Some(&1) {
                return None;
            }
            blocks.push((address.checked_add(16)?, Cursor::new(&head, 8).number(4)?));
            (new, ordered) = (false, false);
        }
        let mut done = 0;
        while let Some(&(at, len)) = blocks.get(done) {
            done += 1;
            let Some(data) = usize::try_from(len).ok().and_then(|len| self.read(at, len)) else { continue };
            let mut c = Cursor::new(&data, 0);
            while all.len() < MAX_MESSAGES {
                let head = if new {
                    let head = c.number(1).zip(c.number(2)).zip(c.u8());
                    if ordered {
                        c.at += 2;
                    }
                    head
                } else {
                    let head = c.number(2).zip(c.number(2)).zip(c.u8());
                    c.at += 3;
                    head
                };
                let Some(((kind, size), flags)) = head else { break };
                let Some(body) = c.take(size as usize) else { break };
                if kind == 0x10 {
                    let mut c = Cursor::new(body, 0);
                    let Some((at, len)) = self.address(&mut c).zip(self.length(&mut c)) else { break };
                    // The new ones are between a signature and a checksum
                    let (at, len) = if new { (at.saturating_add(4), len.saturating_sub(8)) } else { (at, len) };
                    if blocks.len() < 1000 {
                        blocks.push((at, len));
                    }
                } else if kind != 0 {
                    all.push((kind as u16, flags, body.to_vec()));
                }
            }
        }
        Some(all)
    }

    /// The bytes of a message that may be held by another object
    fn shared(&self, kind: u16, shared: bool, data: &[u8], depth: u32) -> Option<Vec<u8>> {
        if !shared {
            return Some(data.to_vec());
        }
        let mut c = Cursor::new(data, 0);
        let version = c.u8()?;
        c.take(if version == 1 { 7 } else { 1 })?;
        let address = self.address(&mut c)?;
        let (_, flags, data) = self.messages(address)?.into_iter().find(|m| m.0 == kind)?;
        if flags & 2 != 0 && depth > 4 {
            return None;
        }
        self.shared(kind, flags & 2 != 0, &data, depth + 1)
    }

    /// The sizes of a dataspace, their limits
    fn shape(&self, data: &[u8]) -> Option<(Shape, Vec<u64>)> {
        let mut c = Cursor::new(data, 0);
        let (version, rank, flags) = (c.u8()?, c.u8()?, c.u8()?);
        let kind = c.u8()?;
        if version == 1 {
            c.take(4)?;
        } else if kind == 2 {
            return Some((None, Vec::new()));
        }
        let mut sizes = || (0..rank).map(|_| self.length(&mut c)).collect::<Option<Vec<_>>>();
        let shape = sizes()?;
        let max = if flags & 1 != 0 { sizes()? } else { Vec::new() };
        Some((Some(shape), max))
    }

    fn attribute(&self, data: &[u8]) -> Option<Attribute> {
        let mut c = Cursor::new(data, 0);
        let (version, flags) = (c.u8()?, c.u8()?);
        let sizes = [c.number(2)? as usize, c.number(2)? as usize, c.number(2)? as usize];
        c.take(if version >= 3 { 1 } else { 0 })?;
        let mut part = |n: usize| c.take(if version == 1 { n.next_multiple_of(8) } else { n }).map(|p| &p[..n]);
        let (name, kind, space) = (part(sizes[0])?, part(sizes[1])?, part(sizes[2])?);
        let flags = if version == 1 { 0 } else { flags };
        let (kind, _) = parse_type(&self.shared(3, flags & 1 != 0, kind, 0)?, 0)?;
        let (shape, _) = self.shape(&self.shared(1, flags & 2 != 0, space, 0)?)?;
        let name = name.split(|b| *b == 0).next().unwrap_or(&[]);
        let name = String::from_utf8_lossy(name).into_owned();
        Some(Attribute { name, kind, shape, data: data.get(c.at..).unwrap_or(&[]).to_vec() })
    }

    fn storage(&self, data: &[u8]) -> Option<Storage> {
        let mut c = Cursor::new(data, 0);
        let version = c.u8()?;
        if version < 3 {
            let (rank, class) = (c.u8()?, c.u8()?);
            c.take(5)?;
            let address = if class == 0 { None } else { Some(self.address(&mut c)?) };
            let sizes = (0..rank).map(|_| c.number(4)).collect::<Option<Vec<_>>>()?;
            return Some(match class {
                0 => {
                    let n = c.number(4)? as usize;
                    Storage::Compact(c.take(n)?.to_vec())
                }
                1 => Storage::Contiguous(address.filter(|a| self.is_set(*a))),
                _ => Storage::Chunked(sizes[..sizes.len().saturating_sub(1)].to_vec()),
            });
        }
        Some(match c.u8()? {
            0 => {
                let n = c.number(2)? as usize;
                Storage::Compact(c.take(n)?.to_vec())
            }
            1 => Storage::Contiguous(Some(self.address(&mut c)?).filter(|a| self.is_set(*a))),
            2 => {
                let size = if version == 3 { 4 } else { c.take(1).map(|_| 0)? };
                let rank = c.u8()?;
                let size = if version == 3 {
                    self.address(&mut c)?;
                    size
                } else {
                    usize::from(c.u8()?)
                };
                // The last one is the size of a value
                let sizes = (0..rank).map(|_| c.number(size)).collect::<Option<Vec<_>>>()?;
                Storage::Chunked(sizes[..sizes.len().saturating_sub(1)].to_vec())
            }
            _ => Storage::Other,
        })
    }

    fn filters(&self, data: &[u8]) -> Option<Vec<(u16, String)>> {
        let mut c = Cursor::new(data, 0);
        let (version, n) = (c.u8()?, c.u8()?);
        c.take(if version == 1 { 6 } else { 0 })?;
        let mut all = Vec::new();
        for _ in 0..n {
            let id = c.number(2)? as u16;
            let name_len = if version == 1 || id >= 256 { c.number(2)? as usize } else { 0 };
            c.take(2)?;
            let n_values = c.number(2)? as usize;
            let name = c.take(name_len)?;
            let name = name.split(|b| *b == 0).next().unwrap_or(&[]);
            all.push((id, String::from_utf8_lossy(name).into_owned()));
            c.take(n_values * 4 + if version == 1 && n_values % 2 == 1 { 4 } else { 0 })?;
        }
        Some(all)
    }

    /// The object at an address
    pub fn object(&self, address: u64) -> Option<Object> {
        let mut o = Object::default();
        for (kind, flags, data) in self.messages(address)? {
            let shared = flags & 2 != 0;
            match kind {
                0x01 => {
                    if let Some((shape, max)) = self.shared(kind, shared, &data, 0).and_then(|d| self.shape(&d)) {
                        (o.shape, o.max_shape) = (shape, max);
                    }
                }
                0x03 => o.kind = self.shared(kind, shared, &data, 0).and_then(|d| Some(parse_type(&d, 0)?.0)),
                0x08 => o.storage = self.storage(&data),
                0x0B => o.filters = self.filters(&data).unwrap_or_default(),
                0x0C => o.attributes.extend(self.attribute(&data)),
                0x06 => o.links.extend(self.link(&data)),
                0x11 => {
                    let mut c = Cursor::new(&data, 0);
                    if let Some((tree, heap)) = self.address(&mut c).zip(self.address(&mut c)) {
                        self.old_links(tree, heap, &mut o.links);
                    }
                }
                // Many links, or attributes: they are in a heap
                0x02 | 0x15 => {
                    let mut c = Cursor::new(&data, 1);
                    let flags = c.u8().unwrap_or(0);
                    let skipped = if kind == 2 { 8 } else { 2 };
                    c.at += if flags & 1 != 0 { skipped } else { 0 };
                    let places = self.address(&mut c).zip(self.address(&mut c));
                    let Some((heap, tree)) = places.filter(|p| self.is_set(p.0) && self.is_set(p.1)) else { continue };
                    let parts = self.dense(heap, tree).unwrap_or_default();
                    if kind == 2 {
                        o.links.extend(parts.iter().filter_map(|p| self.link(p)));
                    } else {
                        o.attributes.extend(parts.iter().filter_map(|p| self.attribute(p)));
                    }
                }
                _ => {}
            }
        }
        Some(o)
    }

    // --- Links ---

    fn link(&self, data: &[u8]) -> Option<(String, Link)> {
        let mut c = Cursor::new(data, 1);
        let flags = c.u8()?;
        let kind = if flags & 8 != 0 { c.u8()? } else { 0 };
        c.take(if flags & 4 != 0 { 8 } else { 0 })?;
        c.take(if flags & 0x10 != 0 { 1 } else { 0 })?;
        let len = c.number(1 << (flags & 3))?;
        let name = String::from_utf8_lossy(c.take(usize::try_from(len).ok()?)?).into_owned();
        let link = match kind {
            0 => Link::Hard(self.address(&mut c)?),
            1 => {
                let n = c.number(2)? as usize;
                Link::Soft(String::from_utf8_lossy(c.take(n)?).into_owned())
            }
            _ => {
                c.take(3)?;
                Link::External(c.name(1)?, c.name(1)?)
            }
        };
        Some((name, link))
    }

    /// The links of a group of the old versions: a tree, the names in a heap
    fn old_links(&self, tree: u64, heap: u64, links: &mut Vec<(String, Link)>) -> Option<()> {
        let head = self.read(heap, 8 + self.length_size * 2 + self.offset_size)?;
        if !head.starts_with(b"HEAP") {
            return None;
        }
        let mut c = Cursor::new(&head, 8);
        let size = self.length(&mut c)?;
        self.length(&mut c)?;
        let names = self.read(self.address(&mut c)?, usize::try_from(size).ok()?)?;
        let name = |at: u64| Cursor::new(&names, usize::try_from(at).ok()?).name(1);
        let mut nodes = vec![(tree, 0)];
        let mut seen = 0;
        while let Some((at, depth)) = nodes.pop() {
            seen += 1;
            if seen > MAX_LINKS || links.len() > MAX_LINKS || depth > MAX_DEPTH {
                break;
            }
            let Some(head) = self.read(at, 8) else { continue };
            let n = usize::from(head[6]) | (usize::from(head[7]) << 8);
            if head.starts_with(b"TREE") {
                let start = 8 + self.offset_size * 2;
                let size = start + n * (self.length_size + self.offset_size);
                let Some(data) = self.read(at, size) else { continue };
                let mut c = Cursor::new(&data, start);
                let children = (0..n).filter_map(|_| {
                    self.length(&mut c)?;
                    self.address(&mut c)
                });
                // (the first one is read first)
                nodes.extend(children.collect::<Vec<_>>().into_iter().rev().map(|a| (a, depth + 1)));
            } else if head.starts_with(b"SNOD") {
                let Some(data) = self.read(at, 8 + n * (self.offset_size * 2 + 24)) else { continue };
                let mut c = Cursor::new(&data, 8);
                for _ in 0..n {
                    let (name_at, address) = (self.address(&mut c)?, self.address(&mut c)?);
                    let cache = c.number(4)?;
                    c.take(4)?;
                    let target = c.number(4)?;
                    c.take(12)?;
                    let link = if cache == 2 { Link::Soft(name(target)?) } else { Link::Hard(address) };
                    links.push((name(name_at)?, link));
                }
            }
        }
        Some(())
    }

    // --- Fractal heaps, trees of the version 2 ---

    /// The parts of a heap that a tree indexes
    fn dense(&self, heap: u64, tree: u64) -> Option<Vec<Vec<u8>>> {
        let heap = Heap::open(self, heap)?;
        let head = self.read(tree, 16 + self.offset_size + 2 + self.length_size)?;
        if !head.starts_with(b"BTHD") {
            return None;
        }
        let mut c = Cursor::new(&head, 5);
        let (kind, node) = (c.u8()?, c.number(4)? as usize);
        let (record, depth) = (c.number(2)? as usize, c.number(2)? as u32);
        c.take(2)?;
        let (root, n) = (self.address(&mut c)?, c.number(2)? as usize);
        // Where the heap has a record: after a hash or an order for links,
        // first for attributes
        let id_at = match kind {
            5 => 4,
            6 => 8,
            8 | 9 => 0,
            _ => return None,
        };
        if record == 0 || depth > 8 || node > MAX_PART {
            return None;
        }
        let mut ids = Vec::new();
        self.tree_records(root, n, depth, node, record, &mut ids);
        Some(ids.iter().filter_map(|r| heap.get(self, r.get(id_at..)?)).collect())
    }

    fn tree_records(
        &self,
        at: u64,
        n: usize,
        depth: u32,
        node: usize,
        record: usize,
        all: &mut Vec<Vec<u8>>,
    ) -> Option<()> {
        if all.len() > MAX_LINKS {
            return None;
        }
        let data = self.read(at, node)?;
        let is = if depth == 0 { b"BTLF" } else { b"BTIN" };
        if !data.starts_with(is) {
            return None;
        }
        let records = data.get(6..6usize.checked_add(n.checked_mul(record)?)?)?;
        if depth == 0 {
            all.extend(records.chunks_exact(record).map(<[u8]>::to_vec));
            return Some(());
        }
        // The most records of a node, of what is below it, level by level
        let leaf = (node.checked_sub(10)? / record) as u64;
        let (mut most, mut total, mut size) = (leaf, leaf, 0);
        for level in 1..=depth {
            size = self.offset_size + bytes_for(most) + if level > 1 { bytes_for(total) } else { 0 };
            if level < depth {
                most = (node.checked_sub(10 + size)? / (record + size)) as u64;
                total = (most + 1).saturating_mul(total).saturating_add(most);
            }
        }
        let count = size - self.offset_size - if depth > 1 { bytes_for(total) } else { 0 };
        let mut c = Cursor::new(&data, 6 + records.len());
        for i in 0..=n {
            let (child, below) = (self.address(&mut c)?, c.number(count)? as usize);
            c.take(size - self.offset_size - count)?;
            self.tree_records(child, below, depth - 1, node, record, all);
            if i < n {
                all.push(records[i * record..(i + 1) * record].to_vec());
            }
        }
        Some(())
    }

    /// A value of any length: its collection, its number in it
    pub fn varying(&self, address: u64, number: u32) -> Option<Vec<u8>> {
        let mut all = self.collections.borrow_mut();
        if !all.contains_key(&address) {
            if all.len() >= MAX_COLLECTIONS {
                all.clear();
            }
            all.insert(address, self.collection(address).unwrap_or_default());
        }
        all.get(&address)?.get(&number).cloned()
    }

    fn collection(&self, address: u64) -> Option<Collection> {
        let head = self.read(address, 8 + self.length_size)?;
        if !head.starts_with(b"GCOL") {
            return None;
        }
        let size = self.length(&mut Cursor::new(&head, 8))?;
        let data = self.read(address, usize::try_from(size).ok()?)?;
        let mut c = Cursor::new(&data, head.len());
        let mut all = HashMap::new();
        while let Some(number) = c.number(2).filter(|n| *n > 0) {
            c.take(6)?;
            let len = usize::try_from(self.length(&mut c)?).ok()?;
            let Some(value) = c.take(len) else { break };
            all.insert(number as u32, value.to_vec());
            c.at = c.at.next_multiple_of(8);
        }
        Some(all)
    }

    /// The address and the number that a value of any length holds: how many
    /// items, where
    pub fn varying_place(&self, data: &[u8]) -> Option<(u64, u64, u32)> {
        let mut c = Cursor::new(data, 0);
        Some((c.number(4)?, self.address(&mut c)?, c.number(4)? as u32))
    }

    pub fn len(&self) -> u64 {
        self.src.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A heap whose blocks double in size
struct Heap {
    root: u64,
    /// Rows of the root: 0 when it is a block itself
    rows: u32,
    width: u64,
    start: u64,
    max_direct: u64,
    offset_bytes: usize,
    length_bytes: usize,
}

impl Heap {
    fn open(file: &Hdf5, address: u64) -> Option<Heap> {
        let head = file.read(address, 26 + file.length_size * 12 + file.offset_size * 3)?;
        if !head.starts_with(b"FRHP") {
            return None;
        }
        let mut c = Cursor::new(&head, 7);
        if c.number(2)? != 0 {
            return None; // packed: not written by the library for these
        }
        c.take(1)?;
        let max_managed = c.number(4)?;
        c.take(file.length_size * 10 + file.offset_size * 2)?;
        let width = c.number(2)?;
        let (start, max_direct) = (file.length(&mut c)?, file.length(&mut c)?);
        let bits = c.number(2)?;
        c.take(2)?;
        let root = file.address(&mut c)?;
        let rows = c.number(2)? as u32;
        if !start.is_power_of_two() || !max_direct.is_power_of_two() || max_direct < start || width == 0 || bits > 64 {
            return None;
        }
        let offset_bytes = (bits as usize).div_ceil(8);
        let length_bytes = bytes_for(max_direct).min(bytes_for(max_managed));
        Some(Heap { root, rows, width, start, max_direct, offset_bytes, length_bytes })
    }

    /// The part of the heap that an identifier names
    fn get(&self, file: &Hdf5, id: &[u8]) -> Option<Vec<u8>> {
        let mut c = Cursor::new(id, 0);
        let head = c.u8()?;
        match (head >> 4) & 3 {
            0 => {
                let (at, len) = (c.number(self.offset_bytes)?, c.number(self.length_bytes)?);
                let place = self.place(file, self.root, self.rows, at, 0)?;
                file.read(place, usize::try_from(len).ok()?)
            }
            2 => c.take(usize::from(head & 15) + 1).map(<[u8]>::to_vec),
            _ => None,
        }
    }

    /// The address in the file of an offset of the heap
    fn place(&self, file: &Hdf5, block: u64, rows: u32, offset: u64, depth: u32) -> Option<u64> {
        if rows == 0 {
            return block.checked_add(offset);
        }
        if depth > MAX_DEPTH {
            return None;
        }
        // The row that holds it, where it starts, the size of its blocks
        let first = self.width.checked_mul(self.start)?;
        let row = if offset < first { 0 } else { (offset / first).ilog2() + 1 };
        let (row_at, size) = match row {
            0 => (0, self.start),
            r => (first.checked_shl(r - 1)?, self.start.checked_shl(r - 1)?),
        };
        if row >= rows || size == 0 {
            return None;
        }
        let column = (offset - row_at) / size;
        let index = u64::from(row) * self.width + column;
        let head = 5 + file.offset_size + self.offset_bytes;
        let slot = block.checked_add(head as u64 + index * file.offset_size as u64)?;
        let child = file.address(&mut Cursor::new(&file.read(slot, file.offset_size)?, 0))?;
        let within = offset - row_at - column * size;
        if size <= self.max_direct {
            return child.checked_add(within);
        }
        let rows = (size / first).max(1).ilog2() + 1;
        self.place(file, child, rows, within, depth + 1)
    }
}

/// The numbers of a record in the order of a type
pub fn fields<'a>(t: &Type, data: &'a [u8]) -> Fields<'a> {
    Fields { data, big_endian: t.big_endian }
}
