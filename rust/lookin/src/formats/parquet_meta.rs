//! Apache Parquet metadata in the Thrift compact protocol
//! (formats/parquet_meta.rs): the footer (FileMetaData) and the page
//! headers. Pure, no I/O.

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::glib;
use std::ffi::{c_int, c_uint, CStr};

/// The repeated levels described in a leaf
pub const MAX_REP: usize = 8;

const TC_STOP: u8 = 0;
const TC_TRUE: c_int = 1;
const TC_FALSE: c_int = 2;
const TC_BYTE: c_int = 3;
const TC_I16: c_int = 4;
const TC_I32: c_int = 5;
const TC_I64: c_int = 6;
const TC_DOUBLE: c_int = 7;
const TC_BINARY: c_int = 8;
const TC_LIST: c_int = 9;
const TC_SET: c_int = 10;
const TC_MAP: c_int = 11;
const TC_STRUCT: c_int = 12;

/// Nesting deeper than this is not a Parquet footer
const TC_MAX_DEPTH: c_int = 32;

const REQUIRED: c_int = 0;
const OPTIONAL: c_int = 1;
const REPEATED: c_int = 2;

const L_NONE: c_int = 0;
const L_STRING: c_int = 1;
const L_MAP: c_int = 2;
const L_LIST: c_int = 3;
const L_ENUM: c_int = 4;
const L_DECIMAL: c_int = 5;
const L_DATE: c_int = 6;
const L_TIME: c_int = 7;
const L_TIMESTAMP: c_int = 8;
const L_INTEGER: c_int = 10;
const L_JSON: c_int = 12;
const L_BSON: c_int = 13;
const L_UUID: c_int = 14;
const L_FLOAT16: c_int = 15;
const L_VARIANT: c_int = 16;
const L_GEOMETRY: c_int = 17;
const L_GEOGRAPHY: c_int = 18;

const INT96: c_int = 3;
const ENCODING_COUNT: c_int = 10;
const RLE: c_int = 3;

/// A schema element
#[derive(Clone, Debug, Default)]
pub struct ParquetNode {
    /// Valid UTF-8, up to a NUL
    pub name: Vec<u8>,
    /// Physical type, -1 for a group
    pub kind: c_int,
    pub type_length: c_int,
    pub repetition: c_int,
    pub num_children: c_int,
    pub converted: c_int,
    pub scale: c_int,
    pub precision: c_int,
    pub logical: c_int,
    pub unit: c_int,
    pub utc: bool,
    pub int_bits: c_int,
    pub int_signed: bool,
}

/// A column: a leaf of the schema
#[derive(Clone, Debug, Default)]
pub struct ParquetLeaf {
    /// Names from the root, '.'-separated
    pub path: Vec<u8>,
    /// The path without the wrapper levels of lists and maps
    pub label: Vec<u8>,
    /// Its node
    pub node: c_uint,
    pub max_def: c_int,
    pub max_rep: c_int,
    /// Definition level of each repeated level, and whether it is a map's
    pub rep_def: [c_int; MAX_REP],
    pub rep_map: [bool; MAX_REP],
}

/// A column chunk of a row group
#[derive(Clone, Copy, Debug, Default)]
pub struct ParquetChunk {
    pub kind: c_int,
    pub codec: c_int,
    /// Bit e set for each encoding e used
    pub encodings: c_uint,
    pub num_values: i64,
    pub compressed_size: i64,
    pub uncompressed_size: i64,
    pub data_page_offset: i64,
    pub dictionary_page_offset: i64,
    /// In another file (or without metadata)
    pub external: bool,
}

/// A row group: one chunk per leaf, or none when they do not match
#[derive(Clone, Debug, Default)]
pub struct ParquetRowGroup {
    pub num_rows: i64,
    pub total_byte_size: i64,
    pub compressed_size: i64,
    pub chunks: Vec<ParquetChunk>,
}

/// The footer of a Parquet file
#[derive(Clone, Debug, Default)]
pub struct ParquetMeta {
    pub version: c_int,
    pub num_rows: i64,
    pub created_by: Option<Vec<u8>>,
    pub nodes: Vec<ParquetNode>,
    pub leaves: Vec<ParquetLeaf>,
    pub row_groups: Vec<ParquetRowGroup>,
    /// Key-value metadata: a value may be missing
    pub keys: Vec<Vec<u8>>,
    pub values: Vec<Option<Vec<u8>>>,
}

/// A page header
#[derive(Clone, Copy, Debug)]
pub struct ParquetPageHeader {
    pub kind: c_int,
    pub uncompressed_size: i32,
    pub compressed_size: i32,
    pub num_values: i32,
    pub encoding: c_int,
    pub def_encoding: c_int,
    pub rep_encoding: c_int,
    pub num_nulls: i32,
    pub num_rows: i32,
    pub def_length: i32,
    pub rep_length: i32,
    pub is_compressed: bool,
}

impl Default for ParquetPageHeader {
    fn default() -> Self {
        ParquetPageHeader {
            kind: -1,
            uncompressed_size: 0,
            compressed_size: 0,
            num_values: 0,
            encoding: 0,
            def_encoding: RLE,
            rep_encoding: RLE,
            num_nulls: 0,
            num_rows: 0,
            def_length: 0,
            rep_length: 0,
            is_compressed: true,
        }
    }
}

// --- Thrift compact protocol ---

struct TReader<'a> {
    d: &'a [u8],
    p: usize,
    bad: bool,
    depth: c_int,
}

impl TReader<'_> {
    fn left(&self) -> u64 {
        (self.d.len() - self.p) as u64
    }

    fn byte(&mut self) -> u8 {
        let b = self.d[self.p];
        self.p += 1;
        b
    }

    fn varint(&mut self) -> u64 {
        let mut v = 0u64;
        let mut shift = 0;
        while shift < 64 {
            if self.p >= self.d.len() {
                self.bad = true;
                return 0;
            }
            let b = self.byte();
            v |= ((b & 0x7F) as u64) << shift;
            if b & 0x80 == 0 {
                return v;
            }
            shift += 7;
        }
        self.bad = true;
        0
    }

    fn zigzag(&mut self) -> i64 {
        let v = self.varint();
        ((v >> 1) as i64) ^ -((v & 1) as i64)
    }

    fn i32(&mut self) -> c_int {
        self.zigzag() as i32
    }

    /// A binary field: its bytes, None if they do not fit
    fn binary(&mut self) -> Option<&[u8]> {
        let n = self.varint();
        if self.bad || n > self.left() {
            self.bad = true;
            return None;
        }
        let s = self.p;
        self.p += n as usize;
        Some(&self.d[s..self.p])
    }

    /// A string field: valid UTF-8 up to a NUL, None if it does not fit
    fn string(&mut self) -> Option<Vec<u8>> {
        let s = glib::until_nul(self.binary()?);
        Some(if glib::utf8_valid(s) { s.to_vec() } else { glib::until_nul(&glib::make_valid(s)).to_vec() })
    }

    /// Next field of a struct: false at its end; id follows the deltas
    fn field(&mut self, id: &mut c_int, kind: &mut c_int) -> bool {
        if self.bad || self.p >= self.d.len() {
            self.bad = true;
            return false;
        }
        let b = self.byte();
        if b == TC_STOP {
            return false;
        }
        *kind = (b & 0x0F) as c_int;
        let delta = (b >> 4) as c_int;
        *id = if delta != 0 { id.wrapping_add(delta) } else { self.zigzag() as i16 as c_int };
        !self.bad
    }

    /// List header: element count and type
    fn list(&mut self, elem: &mut c_int) -> u64 {
        if self.p >= self.d.len() {
            self.bad = true;
            return 0;
        }
        let b = self.byte();
        *elem = (b & 0x0F) as c_int;
        let mut n = (b >> 4) as u64;
        if n == 15 {
            n = self.varint();
        }
        // Each element takes a byte at least
        if n > self.left() {
            self.bad = true;
            return 0;
        }
        n
    }

    fn skip_struct(&mut self) {
        self.depth += 1;
        if self.depth > TC_MAX_DEPTH {
            self.bad = true;
            return;
        }
        let (mut id, mut kind) = (0, 0);
        while self.field(&mut id, &mut kind) {
            self.skip(kind);
        }
        self.depth -= 1;
    }

    fn skip(&mut self, kind: c_int) {
        match kind {
            TC_TRUE | TC_FALSE => {} // the value is in the type
            TC_BYTE => {
                if self.p < self.d.len() {
                    self.p += 1;
                } else {
                    self.bad = true;
                }
            }
            TC_I16 | TC_I32 | TC_I64 => {
                self.varint();
            }
            TC_DOUBLE => {
                if self.left() >= 8 {
                    self.p += 8;
                } else {
                    self.bad = true;
                }
            }
            TC_BINARY => {
                self.binary();
            }
            TC_LIST | TC_SET => {
                let mut elem = 0;
                let n = self.list(&mut elem);
                let mut i = 0;
                while i < n && !self.bad {
                    // One byte each in lists
                    self.skip(if elem == TC_TRUE || elem == TC_FALSE { TC_BYTE } else { elem });
                    i += 1;
                }
            }
            TC_MAP => {
                let n = self.varint();
                if n == 0 {
                    return;
                }
                if self.p >= self.d.len() || n > self.left() {
                    self.bad = true;
                    return;
                }
                let kv = self.byte();
                let mut i = 0;
                while i < n && !self.bad {
                    self.skip((kv >> 4) as c_int);
                    self.skip((kv & 0x0F) as c_int);
                    i += 1;
                }
            }
            TC_STRUCT => self.skip_struct(),
            _ => self.bad = true,
        }
    }
}

// --- Schema ---

fn parse_time_unit(r: &mut TReader, n: &mut ParquetNode) {
    let (mut id, mut kind) = (0, 0);
    while r.field(&mut id, &mut kind) {
        if kind == TC_STRUCT && (1..=3).contains(&id) {
            n.unit = id - 1;
        }
        r.skip(kind);
    }
}

/// DecimalType, TimeType, TimestampType, IntType
fn parse_logical_params(r: &mut TReader, n: &mut ParquetNode) {
    let (mut id, mut kind) = (0, 0);
    let boolean = |k: c_int| k == TC_TRUE || k == TC_FALSE;
    while r.field(&mut id, &mut kind) {
        let time = n.logical == L_TIME || n.logical == L_TIMESTAMP;
        if n.logical == L_DECIMAL && kind == TC_I32 && id <= 2 {
            let v = r.i32();
            if id == 1 {
                n.scale = v;
            } else {
                n.precision = v;
            }
        } else if time && id == 1 && boolean(kind) {
            n.utc = kind == TC_TRUE;
        } else if time && id == 2 && kind == TC_STRUCT {
            parse_time_unit(r, n);
        } else if n.logical == L_INTEGER && id == 1 && kind == TC_BYTE && r.p < r.d.len() {
            n.int_bits = r.byte() as i8 as c_int;
        } else if n.logical == L_INTEGER && id == 2 && boolean(kind) {
            n.int_signed = kind == TC_TRUE;
        } else {
            r.skip(kind);
        }
    }
}

fn parse_logical(r: &mut TReader, n: &mut ParquetNode) {
    let (mut id, mut kind) = (0, 0);
    while r.field(&mut id, &mut kind) {
        if kind == TC_STRUCT && n.logical == L_NONE {
            n.logical = id;
            parse_logical_params(r, n);
        } else {
            r.skip(kind);
        }
    }
}

fn parse_node(r: &mut TReader, n: &mut ParquetNode) {
    n.kind = -1;
    n.repetition = REQUIRED;
    n.converted = -1;
    n.int_signed = true;
    let mut name = None;
    let (mut id, mut kind) = (0, 0);
    while r.field(&mut id, &mut kind) {
        if id == 4 && kind == TC_BINARY {
            name = r.string();
            continue;
        }
        if id == 10 && kind == TC_STRUCT {
            parse_logical(r, n);
            continue;
        }
        if kind != TC_I32 {
            r.skip(kind);
            continue;
        }
        let v = r.i32();
        match id {
            1 => n.kind = v,
            2 => n.type_length = v,
            3 => n.repetition = v,
            5 => n.num_children = v,
            6 => n.converted = v,
            7 => n.scale = v,
            8 => n.precision = v,
            _ => {}
        }
    }
    n.name = name.unwrap_or_default();
    // Old files: the converted type stands for the logical type
    if n.logical == L_NONE {
        match n.converted {
            0 => n.logical = L_STRING,
            1 => n.logical = L_MAP,
            3 => n.logical = L_LIST,
            4 => n.logical = L_ENUM,
            5 => n.logical = L_DECIMAL,
            6 => n.logical = L_DATE,
            7 | 8 => {
                n.logical = L_TIME;
                n.unit = if n.converted == 7 { 0 } else { 1 };
                n.utc = true;
            }
            9 | 10 => {
                n.logical = L_TIMESTAMP;
                n.unit = if n.converted == 9 { 0 } else { 1 };
                n.utc = true;
            }
            19 => n.logical = L_JSON,
            20 => n.logical = L_BSON,
            11..=18 => {
                let k = n.converted - 11;
                n.logical = L_INTEGER;
                n.int_signed = k >= 4;
                n.int_bits = 8 << (k % 4);
            }
            _ => {}
        }
    }
}

/// Levels from the root to a node
#[derive(Clone, Copy)]
struct Levels {
    def: c_int,
    rep: c_int,
    rep_def: [c_int; MAX_REP],
    rep_map: [bool; MAX_REP],
}

struct SchemaWalk<'a> {
    nodes: &'a [ParquetNode],
    leaves: Vec<ParquetLeaf>,
    /// Path of the current node: node indices, None in labels for a wrapper
    names: Vec<usize>,
    labels: Vec<Option<usize>>,
    next: usize,
}

fn is_list_group(n: &ParquetNode) -> bool {
    n.kind < 0 && (n.logical == L_LIST || n.logical == L_MAP)
}

fn join_names(nodes: &[ParquetNode], names: impl Iterator<Item = Option<usize>>) -> Vec<u8> {
    let mut s = Vec::new();
    for i in names.flatten() {
        if !s.is_empty() {
            s.push(b'.');
        }
        s.extend_from_slice(&nodes[i].name);
    }
    s
}

/// Visit node w.next and its children. hidden: the node is a wrapper level
/// of a list or map; parent: the logical type of its parent.
fn walk_node(w: &mut SchemaWalk, mut lv: Levels, hidden: bool, parent: c_int, depth: c_int) -> bool {
    if w.next >= w.nodes.len() || depth > TC_MAX_DEPTH {
        return false;
    }
    let index = w.next;
    w.next += 1;
    let nodes = w.nodes;
    let n = &nodes[index];
    if index > 0 {
        if n.repetition == OPTIONAL {
            lv.def += 1;
        }
        if n.repetition == REPEATED {
            lv.def += 1;
            if (lv.rep as usize) < MAX_REP {
                lv.rep_def[lv.rep as usize] = lv.def;
                lv.rep_map[lv.rep as usize] = parent == L_MAP;
            }
            lv.rep += 1;
        }
        w.names.push(index);
        w.labels.push(if hidden { None } else { Some(index) });
    }
    let mut ok = true;
    if n.kind < 0 || (index == 0 && n.num_children > 0) {
        // The repeated level of a LIST or MAP, and the single element under
        // a list's repeated level, are wrappers
        let child_hidden =
            is_list_group(n) || (hidden && n.repetition == REPEATED && parent == L_LIST && n.num_children == 1);
        let (num_children, logical) = (n.num_children, if n.kind < 0 { n.logical } else { L_NONE });
        let mut i = 0;
        while i < num_children && ok {
            ok = walk_node(w, lv, child_hidden, logical, depth + 1);
            i += 1;
        }
    } else if index > 0 {
        let path = join_names(w.nodes, w.names.iter().map(|&i| Some(i)));
        let mut label = join_names(w.nodes, w.labels.iter().copied());
        if label.is_empty() {
            label = path.clone();
        }
        w.leaves.push(ParquetLeaf {
            path,
            label,
            node: index as c_uint,
            max_def: lv.def,
            max_rep: lv.rep,
            rep_def: lv.rep_def,
            rep_map: lv.rep_map,
        });
    }
    if index > 0 {
        w.names.pop();
        w.labels.pop();
    }
    ok
}

fn build_leaves(m: &mut ParquetMeta) -> bool {
    let nodes = &m.nodes[..];
    let mut w = SchemaWalk { nodes, leaves: Vec::new(), names: Vec::new(), labels: Vec::new(), next: 0 };
    let lv = Levels { def: 0, rep: 0, rep_def: [0; MAX_REP], rep_map: [false; MAX_REP] };
    let ok = !nodes.is_empty() && walk_node(&mut w, lv, false, L_NONE, 0);
    m.leaves = w.leaves;
    ok && !m.leaves.is_empty()
}

// --- Row groups ---

fn parse_chunk_meta(r: &mut TReader, c: &mut ParquetChunk) {
    let (mut id, mut kind) = (0, 0);
    while r.field(&mut id, &mut kind) {
        if id == 2 && kind == TC_LIST {
            let mut elem = 0;
            let n = r.list(&mut elem);
            let mut i = 0;
            while i < n && !r.bad {
                i += 1;
                if elem != TC_I32 {
                    r.skip(elem);
                    continue;
                }
                let e = r.i32();
                if (0..ENCODING_COUNT).contains(&e) {
                    c.encodings |= 1 << e;
                }
            }
            continue;
        }
        if kind == TC_I32 && (id == 1 || id == 4) {
            let v = r.i32();
            if id == 1 {
                c.kind = v;
            } else {
                c.codec = v;
            }
            continue;
        }
        if kind != TC_I64 {
            r.skip(kind);
            continue;
        }
        let v = r.zigzag();
        match id {
            5 => c.num_values = v,
            6 => c.uncompressed_size = v,
            7 => c.compressed_size = v,
            9 => c.data_page_offset = v,
            11 => c.dictionary_page_offset = v,
            _ => {}
        }
    }
}

fn parse_chunk(r: &mut TReader, c: &mut ParquetChunk) {
    let mut has_meta = false;
    let (mut id, mut kind) = (0, 0);
    while r.field(&mut id, &mut kind) {
        if id == 1 && kind == TC_BINARY {
            if r.binary().is_some_and(|b| !b.is_empty()) {
                c.external = true;
            }
        } else if id == 3 && kind == TC_STRUCT {
            parse_chunk_meta(r, c);
            has_meta = true;
        } else {
            r.skip(kind);
        }
    }
    if !has_meta {
        c.external = true;
    }
}

fn parse_row_group(r: &mut TReader, g: &mut ParquetRowGroup) {
    let (mut id, mut kind) = (0, 0);
    while r.field(&mut id, &mut kind) {
        if id == 1 && kind == TC_LIST {
            let mut elem = 0;
            let n = r.list(&mut elem);
            if elem != TC_STRUCT {
                r.bad = true;
                return;
            }
            g.chunks = vec![ParquetChunk::default(); n as usize];
            let mut i = 0;
            while i < n && !r.bad {
                let c = &mut g.chunks[i as usize];
                parse_chunk(r, c);
                g.compressed_size = g.compressed_size.wrapping_add(c.compressed_size);
                i += 1;
            }
        } else if kind == TC_I64 && (id == 2 || id == 3) {
            let v = r.zigzag();
            if id == 2 {
                g.total_byte_size = v;
            } else {
                g.num_rows = v;
            }
        } else {
            r.skip(kind);
        }
    }
}

// --- FileMetaData ---

fn parse_key_values(r: &mut TReader, m: &mut ParquetMeta) {
    let mut elem = 0;
    let n = r.list(&mut elem);
    if elem != TC_STRUCT {
        r.bad = true;
        return;
    }
    let mut i = 0;
    while i < n && !r.bad {
        let (mut id, mut kind) = (0, 0);
        let (mut key, mut value) = (None, None);
        while r.field(&mut id, &mut kind) {
            if kind == TC_BINARY && id == 1 {
                key = r.string();
            } else if kind == TC_BINARY && id == 2 {
                value = r.string();
            } else {
                r.skip(kind);
            }
        }
        m.keys.push(key.unwrap_or_default());
        m.values.push(value);
        i += 1;
    }
}

/// The footer of a Parquet file (its FileMetaData), or the error message
pub fn parquet_meta_parse(d: &[u8]) -> Result<ParquetMeta, Vec<u8>> {
    let mut r = TReader { d, p: 0, bad: false, depth: 0 };
    let mut m = ParquetMeta::default();
    let (mut have_schema, mut have_keys) = (false, false);
    let (mut id, mut kind) = (0, 0);
    while r.field(&mut id, &mut kind) {
        if id == 1 && kind == TC_I32 {
            m.version = r.i32();
        } else if id == 2 && kind == TC_LIST && !have_schema {
            let mut elem = 0;
            let n = r.list(&mut elem);
            if elem != TC_STRUCT {
                r.bad = true;
                break;
            }
            let mut i = 0;
            while i < n && !r.bad {
                let mut node = ParquetNode::default();
                parse_node(&mut r, &mut node);
                m.nodes.push(node);
                i += 1;
            }
            have_schema = true;
        } else if id == 3 && kind == TC_I64 {
            m.num_rows = r.zigzag();
        } else if id == 4 && kind == TC_LIST && m.row_groups.is_empty() {
            // (a list of none is read again: the C kept a NULL array)
            let mut elem = 0;
            let n = r.list(&mut elem);
            if elem != TC_STRUCT {
                r.bad = true;
                break;
            }
            let mut i = 0;
            while i < n && !r.bad {
                let mut g = ParquetRowGroup::default();
                parse_row_group(&mut r, &mut g);
                m.row_groups.push(g);
                i += 1;
            }
        } else if id == 5 && kind == TC_LIST && !have_keys {
            parse_key_values(&mut r, &mut m);
            have_keys = true;
        } else if id == 6 && kind == TC_BINARY {
            m.created_by = r.string();
        } else {
            r.skip(kind);
        }
    }
    if r.bad || !have_schema || !build_leaves(&mut m) {
        return Err(tr("invalid Parquet footer").into_bytes());
    }
    // Chunks are matched to leaves by position: a row group that does not
    // have one per leaf is unusable
    let n_leaves = m.leaves.len();
    for g in &mut m.row_groups {
        if g.chunks.len() != n_leaves {
            g.chunks = Vec::new();
        }
    }
    Ok(m)
}

// --- Page headers ---

fn parse_data_header(r: &mut TReader, h: &mut ParquetPageHeader, v2: bool) {
    let (mut id, mut kind) = (0, 0);
    while r.field(&mut id, &mut kind) {
        if v2 && id == 7 && (kind == TC_TRUE || kind == TC_FALSE) {
            h.is_compressed = kind == TC_TRUE;
            continue;
        }
        if kind != TC_I32 {
            r.skip(kind);
            continue;
        }
        let v = r.i32();
        if !v2 {
            match id {
                1 => h.num_values = v,
                2 => h.encoding = v,
                3 => h.def_encoding = v,
                4 => h.rep_encoding = v,
                _ => {}
            }
        } else {
            match id {
                1 => h.num_values = v,
                2 => h.num_nulls = v,
                3 => h.num_rows = v,
                4 => h.encoding = v,
                5 => h.def_length = v,
                6 => h.rep_length = v,
                _ => {}
            }
        }
    }
}

/// Reads a page header into h: its length in bytes, 0 if it is not one
pub fn parquet_page_header_parse(d: &[u8], h: &mut ParquetPageHeader) -> usize {
    *h = ParquetPageHeader::default();
    let mut r = TReader { d, p: 0, bad: false, depth: 0 };
    let (mut id, mut kind) = (0, 0);
    while r.field(&mut id, &mut kind) {
        if kind == TC_I32 && (1..=3).contains(&id) {
            let v = r.i32();
            match id {
                1 => h.kind = v,
                2 => h.uncompressed_size = v,
                _ => h.compressed_size = v,
            }
        } else if kind == TC_STRUCT && (id == 5 || id == 8) {
            parse_data_header(&mut r, h, id == 8);
        } else if kind == TC_STRUCT && id == 7 {
            let (mut did, mut dkind) = (0, 0);
            while r.field(&mut did, &mut dkind) {
                if dkind == TC_I32 && did <= 2 {
                    let v = r.i32();
                    if did == 1 {
                        h.num_values = v;
                    } else {
                        h.encoding = v;
                    }
                } else {
                    r.skip(dkind);
                }
            }
        } else {
            r.skip(kind);
        }
    }
    if r.bad
        || h.kind < 0
        || h.compressed_size < 0
        || h.uncompressed_size < 0
        || h.num_values < 0
        || h.def_length < 0
        || h.rep_length < 0
    {
        return 0;
    }
    r.p
}

// --- Names ---

pub fn parquet_codec_name(codec: c_int) -> &'static CStr {
    const NAMES: [&CStr; 8] = [c"UNCOMPRESSED", c"SNAPPY", c"GZIP", c"LZO", c"BROTLI", c"LZ4", c"ZSTD", c"LZ4_RAW"];
    usize::try_from(codec).ok().and_then(|i| NAMES.get(i)).unwrap_or(&c"?")
}

pub fn parquet_encoding_name(e: c_int) -> &'static CStr {
    const NAMES: [&CStr; 10] = [
        c"PLAIN",
        c"GROUP_VAR_INT",
        c"PLAIN_DICTIONARY",
        c"RLE",
        c"BIT_PACKED",
        c"DELTA_BINARY_PACKED",
        c"DELTA_LENGTH_BYTE_ARRAY",
        c"DELTA_BYTE_ARRAY",
        c"RLE_DICTIONARY",
        c"BYTE_STREAM_SPLIT",
    ];
    usize::try_from(e).ok().and_then(|i| NAMES.get(i)).unwrap_or(&c"?")
}

fn node_type(n: &ParquetNode) -> String {
    const UNITS: [&str; 3] = ["ms", "us", "ns"];
    let unit = UNITS[if (0..=2).contains(&n.unit) { n.unit as usize } else { 0 }];
    let fixed = match n.logical {
        L_STRING => "string",
        L_ENUM => "enum",
        L_JSON => "json",
        L_BSON => "bson",
        L_UUID => "uuid",
        L_FLOAT16 => "float16",
        L_DATE => "date",
        L_VARIANT => "variant",
        L_GEOMETRY => "geometry",
        L_GEOGRAPHY => "geography",
        L_DECIMAL => return format!("decimal({}, {})", n.precision, n.scale),
        L_TIME => return format!("time[{unit}]"),
        L_TIMESTAMP => return if n.utc { format!("timestamp[{unit}, UTC]") } else { format!("timestamp[{unit}]") },
        L_INTEGER => {
            return format!(
                "{}int{}",
                if n.int_signed { "" } else { "u" },
                if n.int_bits > 0 { n.int_bits } else { 32 }
            )
        }
        _ => match n.kind {
            0 => "bool",
            1 => "int32",
            2 => "int64",
            3 => "int96",
            4 => "float",
            5 => "double",
            6 => "binary",
            7 => return format!("fixed[{}]", n.type_length),
            _ => "?",
        },
    };
    fixed.to_string()
}

/// The type of a leaf of meta: "list<string>", "decimal(10, 2)"...
pub fn parquet_leaf_type(meta: &ParquetMeta, leaf: &ParquetLeaf) -> Vec<u8> {
    let n = &meta.nodes[leaf.node as usize];
    let mut t = if n.kind == INT96 { "timestamp[ns] (int96)".to_string() } else { node_type(n) };
    if leaf.max_rep > MAX_REP as c_int {
        t = format!("list<…<{t}>>");
    }
    for k in (0..leaf.max_rep.min(MAX_REP as c_int)).rev() {
        t = if leaf.rep_map[k as usize] { format!("map<{t}>") } else { format!("list<{t}>") };
    }
    t.into_bytes()
}
