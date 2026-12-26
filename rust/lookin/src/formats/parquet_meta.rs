//! Apache Parquet metadata in the Thrift compact protocol
//! (formats/parquet_meta.rs): the footer (FileMetaData) and the page
//! headers. Pure, no I/O.

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::gettext::tr;
use crate::glib;

/// The repeated levels described in a leaf
pub const MAX_REP: usize = 8;

const TC_STOP: u8 = 0;
const TC_TRUE: i32 = 1;
const TC_FALSE: i32 = 2;
const TC_BYTE: i32 = 3;
const TC_I16: i32 = 4;
const TC_I32: i32 = 5;
const TC_I64: i32 = 6;
const TC_DOUBLE: i32 = 7;
const TC_BINARY: i32 = 8;
const TC_LIST: i32 = 9;
const TC_SET: i32 = 10;
const TC_MAP: i32 = 11;
const TC_STRUCT: i32 = 12;

/// Nesting deeper than this is not a Parquet footer
const TC_MAX_DEPTH: i32 = 32;

const REQUIRED: i32 = 0;
const OPTIONAL: i32 = 1;
const REPEATED: i32 = 2;

const L_NONE: i32 = 0;
const L_STRING: i32 = 1;
const L_MAP: i32 = 2;
const L_LIST: i32 = 3;
const L_ENUM: i32 = 4;
const L_DECIMAL: i32 = 5;
const L_DATE: i32 = 6;
const L_TIME: i32 = 7;
const L_TIMESTAMP: i32 = 8;
const L_INTEGER: i32 = 10;
const L_JSON: i32 = 12;
const L_BSON: i32 = 13;
const L_UUID: i32 = 14;
const L_FLOAT16: i32 = 15;
const L_VARIANT: i32 = 16;
const L_GEOMETRY: i32 = 17;
const L_GEOGRAPHY: i32 = 18;

const INT96: i32 = 3;
const ENCODING_COUNT: i32 = 10;
const RLE: i32 = 3;

/// A schema element
#[derive(Clone, Debug, Default)]
pub struct ParquetNode {
    /// Valid UTF-8, up to a NUL
    pub name: Vec<u8>,
    /// Physical type, -1 for a group
    pub kind: i32,
    pub type_length: i32,
    pub repetition: i32,
    pub num_children: i32,
    pub converted: i32,
    pub scale: i32,
    pub precision: i32,
    pub logical: i32,
    pub unit: i32,
    pub utc: bool,
    pub int_bits: i32,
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
    pub node: u32,
    pub max_def: i32,
    pub max_rep: i32,
    /// Definition level of each repeated level, and whether it is a map's
    pub rep_def: [i32; MAX_REP],
    pub rep_map: [bool; MAX_REP],
}

/// A column chunk of a row group
#[derive(Clone, Copy, Debug, Default)]
pub struct ParquetChunk {
    pub kind: i32,
    pub codec: i32,
    /// Bit e set for each encoding e used
    pub encodings: u32,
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
    pub version: i32,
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
    pub kind: i32,
    pub uncompressed_size: i32,
    pub compressed_size: i32,
    pub num_values: i32,
    pub encoding: i32,
    pub def_encoding: i32,
    pub rep_encoding: i32,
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
    depth: i32,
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

    fn i32(&mut self) -> i32 {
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
    fn field(&mut self, id: &mut i32, kind: &mut i32) -> bool {
        if self.bad || self.p >= self.d.len() {
            self.bad = true;
            return false;
        }
        let b = self.byte();
        if b == TC_STOP {
            return false;
        }
        *kind = (b & 0x0F) as i32;
        let delta = (b >> 4) as i32;
        *id = if delta != 0 { id.wrapping_add(delta) } else { self.zigzag() as i16 as i32 };
        !self.bad
    }

    /// List header: element count and type
    fn list(&mut self, elem: &mut i32) -> u64 {
        if self.p >= self.d.len() {
            self.bad = true;
            return 0;
        }
        let b = self.byte();
        *elem = (b & 0x0F) as i32;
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

    fn skip(&mut self, kind: i32) {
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
                    self.skip((kv >> 4) as i32);
                    self.skip((kv & 0x0F) as i32);
                    i += 1;
                }
            }
            TC_STRUCT => self.skip_struct(),
            _ => self.bad = true,
        }
    }
}

// --- Schema ---

impl TReader<'_> {
    fn parse_time_unit(&mut self, n: &mut ParquetNode) {
        let (mut id, mut kind) = (0, 0);
        while self.field(&mut id, &mut kind) {
            if kind == TC_STRUCT && (1..=3).contains(&id) {
                n.unit = id - 1;
            }
            self.skip(kind);
        }
    }

    /// DecimalType, TimeType, TimestampType, IntType
    fn read_logical_params(&mut self, n: &mut ParquetNode) {
        let (mut id, mut kind) = (0, 0);
        let boolean = |k: i32| k == TC_TRUE || k == TC_FALSE;
        while self.field(&mut id, &mut kind) {
            let time = n.logical == L_TIME || n.logical == L_TIMESTAMP;
            if n.logical == L_DECIMAL && kind == TC_I32 && id <= 2 {
                let v = self.i32();
                if id == 1 {
                    n.scale = v;
                } else {
                    n.precision = v;
                }
            } else if time && id == 1 && boolean(kind) {
                n.utc = kind == TC_TRUE;
            } else if time && id == 2 && kind == TC_STRUCT {
                self.parse_time_unit(n);
            } else if n.logical == L_INTEGER && id == 1 && kind == TC_BYTE && self.p < self.d.len() {
                n.int_bits = self.byte() as i8 as i32;
            } else if n.logical == L_INTEGER && id == 2 && boolean(kind) {
                n.int_signed = kind == TC_TRUE;
            } else {
                self.skip(kind);
            }
        }
    }

    fn parse_logical(&mut self, n: &mut ParquetNode) {
        let (mut id, mut kind) = (0, 0);
        while self.field(&mut id, &mut kind) {
            if kind == TC_STRUCT && n.logical == L_NONE {
                n.logical = id;
                self.read_logical_params(n);
            } else {
                self.skip(kind);
            }
        }
    }

    fn parse_node(&mut self, n: &mut ParquetNode) {
        n.kind = -1;
        n.repetition = REQUIRED;
        n.converted = -1;
        n.int_signed = true;
        let mut name = None;
        let (mut id, mut kind) = (0, 0);
        while self.field(&mut id, &mut kind) {
            if id == 4 && kind == TC_BINARY {
                name = self.string();
                continue;
            }
            if id == 10 && kind == TC_STRUCT {
                self.parse_logical(n);
                continue;
            }
            if kind != TC_I32 {
                self.skip(kind);
                continue;
            }
            let v = self.i32();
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
}

/// Levels from the root to a node
#[derive(Clone, Copy)]
struct Levels {
    def: i32,
    rep: i32,
    rep_def: [i32; MAX_REP],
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

impl ParquetNode {
    fn is_list_group(&self) -> bool {
        self.kind < 0 && (self.logical == L_LIST || self.logical == L_MAP)
    }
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

impl SchemaWalk<'_> {
    /// Visit node w.next and its children. hidden: the node is a wrapper level
    /// of a list or map; parent: the logical type of its parent.
    fn walk_node(&mut self, mut lv: Levels, hidden: bool, parent: i32, depth: i32) -> bool {
        if self.next >= self.nodes.len() || depth > TC_MAX_DEPTH {
            return false;
        }
        let index = self.next;
        self.next += 1;
        let nodes = self.nodes;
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
            self.names.push(index);
            self.labels.push(if hidden { None } else { Some(index) });
        }
        let mut ok = true;
        if n.kind < 0 || (index == 0 && n.num_children > 0) {
            // The repeated level of a LIST or MAP, and the single element under
            // a list's repeated level, are wrappers
            let child_hidden =
                n.is_list_group() || (hidden && n.repetition == REPEATED && parent == L_LIST && n.num_children == 1);
            let (num_children, logical) = (n.num_children, if n.kind < 0 { n.logical } else { L_NONE });
            let mut i = 0;
            while i < num_children && ok {
                ok = self.walk_node(lv, child_hidden, logical, depth + 1);
                i += 1;
            }
        } else if index > 0 {
            let path = join_names(self.nodes, self.names.iter().map(|&i| Some(i)));
            let mut label = join_names(self.nodes, self.labels.iter().copied());
            if label.is_empty() {
                label = path.clone();
            }
            self.leaves.push(ParquetLeaf {
                path,
                label,
                node: index as u32,
                max_def: lv.def,
                max_rep: lv.rep,
                rep_def: lv.rep_def,
                rep_map: lv.rep_map,
            });
        }
        if index > 0 {
            self.names.pop();
            self.labels.pop();
        }
        ok
    }
}

impl ParquetMeta {
    fn build_leaves(&mut self) -> bool {
        let nodes = &self.nodes[..];
        let mut w = SchemaWalk { nodes, leaves: Vec::new(), names: Vec::new(), labels: Vec::new(), next: 0 };
        let lv = Levels { def: 0, rep: 0, rep_def: [0; MAX_REP], rep_map: [false; MAX_REP] };
        let ok = !nodes.is_empty() && w.walk_node(lv, false, L_NONE, 0);
        self.leaves = w.leaves;
        ok && !self.leaves.is_empty()
    }
}

// --- Row groups ---

impl TReader<'_> {
    fn parse_chunk_meta(&mut self, c: &mut ParquetChunk) {
        let (mut id, mut kind) = (0, 0);
        while self.field(&mut id, &mut kind) {
            if id == 2 && kind == TC_LIST {
                let mut elem = 0;
                let n = self.list(&mut elem);
                let mut i = 0;
                while i < n && !self.bad {
                    i += 1;
                    if elem != TC_I32 {
                        self.skip(elem);
                        continue;
                    }
                    let e = self.i32();
                    if (0..ENCODING_COUNT).contains(&e) {
                        c.encodings |= 1 << e;
                    }
                }
                continue;
            }
            if kind == TC_I32 && (id == 1 || id == 4) {
                let v = self.i32();
                if id == 1 {
                    c.kind = v;
                } else {
                    c.codec = v;
                }
                continue;
            }
            if kind != TC_I64 {
                self.skip(kind);
                continue;
            }
            let v = self.zigzag();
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

    fn parse_chunk(&mut self, c: &mut ParquetChunk) {
        let mut has_meta = false;
        let (mut id, mut kind) = (0, 0);
        while self.field(&mut id, &mut kind) {
            if id == 1 && kind == TC_BINARY {
                if self.binary().is_some_and(|b| !b.is_empty()) {
                    c.external = true;
                }
            } else if id == 3 && kind == TC_STRUCT {
                self.parse_chunk_meta(c);
                has_meta = true;
            } else {
                self.skip(kind);
            }
        }
        if !has_meta {
            c.external = true;
        }
    }

    fn parse_row_group(&mut self, g: &mut ParquetRowGroup) {
        let (mut id, mut kind) = (0, 0);
        while self.field(&mut id, &mut kind) {
            if id == 1 && kind == TC_LIST {
                let mut elem = 0;
                let n = self.list(&mut elem);
                if elem != TC_STRUCT {
                    self.bad = true;
                    return;
                }
                g.chunks = vec![ParquetChunk::default(); n as usize];
                let mut i = 0;
                while i < n && !self.bad {
                    let c = &mut g.chunks[i as usize];
                    self.parse_chunk(c);
                    g.compressed_size = g.compressed_size.wrapping_add(c.compressed_size);
                    i += 1;
                }
            } else if kind == TC_I64 && (id == 2 || id == 3) {
                let v = self.zigzag();
                if id == 2 {
                    g.total_byte_size = v;
                } else {
                    g.num_rows = v;
                }
            } else {
                self.skip(kind);
            }
        }
    }
}

// --- FileMetaData ---

impl TReader<'_> {
    fn parse_key_values(&mut self, m: &mut ParquetMeta) {
        let mut elem = 0;
        let n = self.list(&mut elem);
        if elem != TC_STRUCT {
            self.bad = true;
            return;
        }
        let mut i = 0;
        while i < n && !self.bad {
            let (mut id, mut kind) = (0, 0);
            let (mut key, mut value) = (None, None);
            while self.field(&mut id, &mut kind) {
                if kind == TC_BINARY && id == 1 {
                    key = self.string();
                } else if kind == TC_BINARY && id == 2 {
                    value = self.string();
                } else {
                    self.skip(kind);
                }
            }
            m.keys.push(key.unwrap_or_default());
            m.values.push(value);
            i += 1;
        }
    }
}

/// The footer of a Parquet file (its FileMetaData), or the error message
pub fn parquet_meta_parse(d: &[u8]) -> Result<ParquetMeta, ParseError> {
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
                r.parse_node(&mut node);
                m.nodes.push(node);
                i += 1;
            }
            have_schema = true;
        } else if id == 3 && kind == TC_I64 {
            m.num_rows = r.zigzag();
        } else if id == 4 && kind == TC_LIST && m.row_groups.is_empty() {
            // (a list of none is read again)
            let mut elem = 0;
            let n = r.list(&mut elem);
            if elem != TC_STRUCT {
                r.bad = true;
                break;
            }
            let mut i = 0;
            while i < n && !r.bad {
                let mut g = ParquetRowGroup::default();
                r.parse_row_group(&mut g);
                m.row_groups.push(g);
                i += 1;
            }
        } else if id == 5 && kind == TC_LIST && !have_keys {
            r.parse_key_values(&mut m);
            have_keys = true;
        } else if id == 6 && kind == TC_BINARY {
            m.created_by = r.string();
        } else {
            r.skip(kind);
        }
    }
    if r.bad || !have_schema || !m.build_leaves() {
        return Err(tr("invalid Parquet footer").into());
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

impl TReader<'_> {
    fn parse_data_header(&mut self, h: &mut ParquetPageHeader, v2: bool) {
        let (mut id, mut kind) = (0, 0);
        while self.field(&mut id, &mut kind) {
            if v2 && id == 7 && (kind == TC_TRUE || kind == TC_FALSE) {
                h.is_compressed = kind == TC_TRUE;
                continue;
            }
            if kind != TC_I32 {
                self.skip(kind);
                continue;
            }
            let v = self.i32();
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
            r.parse_data_header(h, id == 8);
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

pub fn parquet_codec_name(codec: i32) -> &'static str {
    const NAMES: [&str; 8] = ["UNCOMPRESSED", "SNAPPY", "GZIP", "LZO", "BROTLI", "LZ4", "ZSTD", "LZ4_RAW"];
    usize::try_from(codec).ok().and_then(|i| NAMES.get(i)).unwrap_or(&"?")
}

pub fn parquet_encoding_name(e: i32) -> &'static str {
    const NAMES: [&str; 10] = [
        "PLAIN",
        "GROUP_VAR_INT",
        "PLAIN_DICTIONARY",
        "RLE",
        "BIT_PACKED",
        "DELTA_BINARY_PACKED",
        "DELTA_LENGTH_BYTE_ARRAY",
        "DELTA_BYTE_ARRAY",
        "RLE_DICTIONARY",
        "BYTE_STREAM_SPLIT",
    ];
    usize::try_from(e).ok().and_then(|i| NAMES.get(i)).unwrap_or(&"?")
}

impl ParquetNode {
    fn node_type(&self) -> String {
        const UNITS: [&str; 3] = ["ms", "us", "ns"];
        let unit = UNITS[if (0..=2).contains(&self.unit) { self.unit as usize } else { 0 }];
        let fixed = match self.logical {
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
            L_DECIMAL => return format!("decimal({}, {})", self.precision, self.scale),
            L_TIME => return format!("time[{unit}]"),
            L_TIMESTAMP => {
                return if self.utc { format!("timestamp[{unit}, UTC]") } else { format!("timestamp[{unit}]") }
            }
            L_INTEGER => {
                return format!(
                    "{}int{}",
                    if self.int_signed { "" } else { "u" },
                    if self.int_bits > 0 { self.int_bits } else { 32 }
                )
            }
            _ => match self.kind {
                0 => "bool",
                1 => "int32",
                2 => "int64",
                3 => "int96",
                4 => "float",
                5 => "double",
                6 => "binary",
                7 => return format!("fixed[{}]", self.type_length),
                _ => "?",
            },
        };
        fixed.to_string()
    }
}

impl ParquetMeta {
    /// The type of a leaf of meta: "list<string>", "decimal(10, 2)"...
    pub fn leaf_type(&self, leaf: &ParquetLeaf) -> Vec<u8> {
        let n = &self.nodes[leaf.node as usize];
        let mut t = if n.kind == INT96 { "timestamp[ns] (int96)".to_string() } else { n.node_type() };
        if leaf.max_rep > MAX_REP as i32 {
            t = format!("list<…<{t}>>");
        }
        for k in (0..leaf.max_rep.min(MAX_REP as i32)).rev() {
            t = if leaf.rep_map[k as usize] { format!("map<{t}>") } else { format!("list<{t}>") };
        }
        t.into_bytes()
    }
}
