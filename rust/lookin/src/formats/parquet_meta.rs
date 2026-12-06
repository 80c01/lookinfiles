//! Apache Parquet metadata in the Thrift compact protocol
//! (src/formats/parquet_meta.h): the footer (FileMetaData) and the page
//! headers. Pure, no I/O.

use crate::gettext::tr;
use crate::glib::{self, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

pub(crate) const MAX_REP: usize = 8;
const IO_ERROR_INVALID_DATA: c_int = 35;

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

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
}

/// ParquetNode (parquet_meta.h)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ParquetNode {
    pub(crate) name: *mut c_char,
    pub(crate) kind: c_int,
    pub(crate) type_length: c_int,
    pub(crate) repetition: c_int,
    pub(crate) num_children: c_int,
    pub(crate) converted: c_int,
    pub(crate) scale: c_int,
    pub(crate) precision: c_int,
    pub(crate) logical: c_int,
    pub(crate) unit: c_int,
    pub(crate) utc: Gboolean,
    pub(crate) int_bits: c_int,
    pub(crate) int_signed: Gboolean,
}

/// ParquetLeaf
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ParquetLeaf {
    pub(crate) path: *mut c_char,
    pub(crate) label: *mut c_char,
    pub(crate) node: c_uint,
    pub(crate) max_def: c_int,
    pub(crate) max_rep: c_int,
    pub(crate) rep_def: [c_int; MAX_REP],
    pub(crate) rep_map: [Gboolean; MAX_REP],
}

/// ParquetChunk
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ParquetChunk {
    pub(crate) kind: c_int,
    pub(crate) codec: c_int,
    pub(crate) encodings: c_uint,
    pub(crate) num_values: i64,
    pub(crate) compressed_size: i64,
    pub(crate) uncompressed_size: i64,
    pub(crate) data_page_offset: i64,
    pub(crate) dictionary_page_offset: i64,
    pub(crate) external: Gboolean,
}

/// ParquetRowGroup
#[repr(C)]
pub struct ParquetRowGroup {
    pub(crate) num_rows: i64,
    pub(crate) total_byte_size: i64,
    pub(crate) compressed_size: i64,
    pub(crate) n_chunks: c_uint,
    pub(crate) chunks: *mut ParquetChunk,
}

/// ParquetMeta
#[repr(C)]
pub struct ParquetMeta {
    pub(crate) version: c_int,
    pub(crate) num_rows: i64,
    pub(crate) created_by: *mut c_char,
    pub(crate) n_nodes: c_uint,
    pub(crate) nodes: *mut ParquetNode,
    pub(crate) n_leaves: c_uint,
    pub(crate) leaves: *mut ParquetLeaf,
    pub(crate) n_row_groups: c_uint,
    pub(crate) row_groups: *mut ParquetRowGroup,
    pub(crate) n_keys: c_uint,
    pub(crate) keys: *mut *mut c_char,
    pub(crate) values: *mut *mut c_char,
}

/// ParquetPageHeader
#[repr(C)]
pub struct ParquetPageHeader {
    pub(crate) kind: c_int,
    pub(crate) uncompressed_size: i32,
    pub(crate) compressed_size: i32,
    pub(crate) num_values: i32,
    pub(crate) encoding: c_int,
    pub(crate) def_encoding: c_int,
    pub(crate) rep_encoding: c_int,
    pub(crate) num_nulls: i32,
    pub(crate) num_rows: i32,
    pub(crate) def_length: i32,
    pub(crate) rep_length: i32,
    pub(crate) is_compressed: Gboolean,
}

/// g_new0(T, n): NULL for none
unsafe fn new0<T>(n: usize) -> *mut T {
    if n == 0 {
        null_mut()
    } else {
        glib::g_malloc0(n * std::mem::size_of::<T>()).cast()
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

    fn string(&mut self) -> *mut c_char {
        match self.binary() {
            None => null_mut(),
            Some(s) => {
                let s = glib::until_nul(s);
                if glib::utf8_valid(s) {
                    glib::strdup(s)
                } else {
                    glib::strdup(&glib::make_valid(s))
                }
            }
        }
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
            n.utc = (kind == TC_TRUE) as Gboolean;
        } else if time && id == 2 && kind == TC_STRUCT {
            parse_time_unit(r, n);
        } else if n.logical == L_INTEGER && id == 1 && kind == TC_BYTE && r.p < r.d.len() {
            n.int_bits = r.byte() as i8 as c_int;
        } else if n.logical == L_INTEGER && id == 2 && boolean(kind) {
            n.int_signed = (kind == TC_TRUE) as Gboolean;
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
    n.int_signed = 1;
    let (mut id, mut kind) = (0, 0);
    while r.field(&mut id, &mut kind) {
        if id == 4 && kind == TC_BINARY {
            // SAFETY: the name is NULL or a string of ours
            unsafe { glib::g_free(n.name.cast()) };
            n.name = r.string();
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
    if n.name.is_null() {
        n.name = glib::strdup(b"");
    }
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
                n.utc = 1;
            }
            9 | 10 => {
                n.logical = L_TIMESTAMP;
                n.unit = if n.converted == 9 { 0 } else { 1 };
                n.utc = 1;
            }
            19 => n.logical = L_JSON,
            20 => n.logical = L_BSON,
            11..=18 => {
                let k = n.converted - 11;
                n.logical = L_INTEGER;
                n.int_signed = (k >= 4) as Gboolean;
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
    rep_map: [Gboolean; MAX_REP],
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
        // SAFETY: node names are strings of ours
        s.extend_from_slice(unsafe { CStr::from_ptr(nodes[i].name) }.to_bytes());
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
    let n = w.nodes[index];
    if index > 0 {
        if n.repetition == OPTIONAL {
            lv.def += 1;
        }
        if n.repetition == REPEATED {
            lv.def += 1;
            if (lv.rep as usize) < MAX_REP {
                lv.rep_def[lv.rep as usize] = lv.def;
                lv.rep_map[lv.rep as usize] = (parent == L_MAP) as Gboolean;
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
        let child_hidden = is_list_group(&n) || (hidden && n.repetition == REPEATED && parent == L_LIST && n.num_children == 1);
        let mut i = 0;
        while i < n.num_children && ok {
            ok = walk_node(w, lv, child_hidden, if n.kind < 0 { n.logical } else { L_NONE }, depth + 1);
            i += 1;
        }
    } else if index > 0 {
        let path = join_names(w.nodes, w.names.iter().map(|&i| Some(i)));
        let mut label = join_names(w.nodes, w.labels.iter().copied());
        if label.is_empty() {
            label = path.clone();
        }
        w.leaves.push(ParquetLeaf {
            path: glib::strdup(&path),
            label: glib::strdup(&label),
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

unsafe fn build_leaves(m: &mut ParquetMeta) -> bool {
    let nodes: &[ParquetNode] = if m.n_nodes == 0 { &[] } else { std::slice::from_raw_parts(m.nodes, m.n_nodes as usize) };
    let mut w = SchemaWalk { nodes, leaves: Vec::new(), names: Vec::new(), labels: Vec::new(), next: 0 };
    let lv = Levels { def: 0, rep: 0, rep_def: [0; MAX_REP], rep_map: [0; MAX_REP] };
    let ok = !nodes.is_empty() && walk_node(&mut w, lv, false, L_NONE, 0);
    m.n_leaves = w.leaves.len() as c_uint;
    m.leaves = new0(w.leaves.len());
    if !m.leaves.is_null() {
        std::ptr::copy_nonoverlapping(w.leaves.as_ptr(), m.leaves, w.leaves.len());
    }
    ok && m.n_leaves > 0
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
                c.external = 1;
            }
        } else if id == 3 && kind == TC_STRUCT {
            parse_chunk_meta(r, c);
            has_meta = true;
        } else {
            r.skip(kind);
        }
    }
    if !has_meta {
        c.external = 1;
    }
}

unsafe fn parse_row_group(r: &mut TReader, g: &mut ParquetRowGroup) {
    let (mut id, mut kind) = (0, 0);
    while r.field(&mut id, &mut kind) {
        if id == 1 && kind == TC_LIST {
            let mut elem = 0;
            let n = r.list(&mut elem);
            if elem != TC_STRUCT {
                r.bad = true;
                return;
            }
            glib::g_free(g.chunks.cast());
            g.chunks = new0(n as usize);
            g.n_chunks = n as c_uint;
            let mut i = 0;
            while i < n && !r.bad {
                let c = &mut *g.chunks.add(i as usize);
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

unsafe fn parse_key_values(r: &mut TReader, m: &mut ParquetMeta) {
    let mut elem = 0;
    let n = r.list(&mut elem);
    if elem != TC_STRUCT {
        r.bad = true;
        return;
    }
    m.keys = new0(n as usize + 1);
    m.values = new0(n as usize + 1);
    let mut i = 0;
    while i < n && !r.bad {
        let (mut id, mut kind) = (0, 0);
        let mut key: *mut c_char = null_mut();
        let mut value: *mut c_char = null_mut();
        while r.field(&mut id, &mut kind) {
            if kind == TC_BINARY && id == 1 {
                glib::g_free(key.cast());
                key = r.string();
            } else if kind == TC_BINARY && id == 2 {
                glib::g_free(value.cast());
                value = r.string();
            } else {
                r.skip(kind);
            }
        }
        *m.keys.add(m.n_keys as usize) = if key.is_null() { glib::strdup(b"") } else { key };
        *m.values.add(m.n_keys as usize) = value;
        m.n_keys += 1;
        i += 1;
    }
}

/// # Safety
/// `data` is NULL or holds len bytes; `error` NULL or a GError location
#[no_mangle]
pub unsafe extern "C" fn parquet_meta_parse(data: *const u8, len: usize, error: *mut *mut c_void) -> *mut ParquetMeta {
    let d: &[u8] = if data.is_null() || len == 0 { &[] } else { std::slice::from_raw_parts(data, len) };
    let mut r = TReader { d, p: 0, bad: false, depth: 0 };
    let mp = new0::<ParquetMeta>(1);
    let m = &mut *mp;
    let mut have_schema = false;
    let (mut id, mut kind) = (0, 0);
    while !data.is_null() && r.field(&mut id, &mut kind) {
        if id == 1 && kind == TC_I32 {
            m.version = r.i32();
        } else if id == 2 && kind == TC_LIST && !have_schema {
            let mut elem = 0;
            let n = r.list(&mut elem);
            if elem != TC_STRUCT {
                r.bad = true;
                break;
            }
            m.nodes = new0(n as usize);
            let mut i = 0;
            while i < n && !r.bad {
                parse_node(&mut r, &mut *m.nodes.add(i as usize));
                m.n_nodes += 1;
                i += 1;
            }
            have_schema = true;
        } else if id == 3 && kind == TC_I64 {
            m.num_rows = r.zigzag();
        } else if id == 4 && kind == TC_LIST && m.row_groups.is_null() {
            let mut elem = 0;
            let n = r.list(&mut elem);
            if elem != TC_STRUCT {
                r.bad = true;
                break;
            }
            m.row_groups = new0(n as usize);
            let mut i = 0;
            while i < n && !r.bad {
                parse_row_group(&mut r, &mut *m.row_groups.add(i as usize));
                m.n_row_groups += 1;
                i += 1;
            }
        } else if id == 5 && kind == TC_LIST && m.keys.is_null() {
            parse_key_values(&mut r, m);
        } else if id == 6 && kind == TC_BINARY {
            glib::g_free(m.created_by.cast());
            m.created_by = r.string();
        } else {
            r.skip(kind);
        }
    }
    if data.is_null() || r.bad || !have_schema || !build_leaves(m) {
        g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, tr("invalid Parquet footer").as_ptr());
        parquet_meta_free(mp);
        return null_mut();
    }
    // Chunks are matched to leaves by position: a row group that does not
    // have one per leaf is unusable
    for i in 0..m.n_row_groups as usize {
        let g = &mut *m.row_groups.add(i);
        if g.n_chunks != m.n_leaves {
            glib::g_free(g.chunks.cast());
            g.chunks = null_mut();
            g.n_chunks = 0;
        }
    }
    mp
}

/// # Safety
/// `m` is NULL or a ParquetMeta of parquet_meta_parse()
#[no_mangle]
pub unsafe extern "C" fn parquet_meta_free(m: *mut ParquetMeta) {
    let Some(m) = m.as_mut() else { return };
    for i in 0..m.n_nodes as usize {
        glib::g_free((*m.nodes.add(i)).name.cast());
    }
    glib::g_free(m.nodes.cast());
    for i in 0..m.n_leaves as usize {
        let l = &*m.leaves.add(i);
        glib::g_free(l.path.cast());
        glib::g_free(l.label.cast());
    }
    glib::g_free(m.leaves.cast());
    for i in 0..m.n_row_groups as usize {
        glib::g_free((*m.row_groups.add(i)).chunks.cast());
    }
    glib::g_free(m.row_groups.cast());
    for i in 0..m.n_keys as usize {
        glib::g_free((*m.keys.add(i)).cast());
        glib::g_free((*m.values.add(i)).cast());
    }
    glib::g_free(m.keys.cast());
    glib::g_free(m.values.cast());
    glib::g_free(m.created_by.cast());
    glib::g_free((m as *mut ParquetMeta).cast());
}

// --- Page headers ---

fn parse_data_header(r: &mut TReader, h: &mut ParquetPageHeader, v2: bool) {
    let (mut id, mut kind) = (0, 0);
    while r.field(&mut id, &mut kind) {
        if v2 && id == 7 && (kind == TC_TRUE || kind == TC_FALSE) {
            h.is_compressed = (kind == TC_TRUE) as Gboolean;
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

/// # Safety
/// `data` is NULL or holds len bytes; `h` a ParquetPageHeader
#[no_mangle]
pub unsafe extern "C" fn parquet_page_header_parse(data: *const u8, len: usize, h: *mut ParquetPageHeader) -> usize {
    let h = &mut *h;
    *h = ParquetPageHeader {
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
        is_compressed: 1,
    };
    let d: &[u8] = if data.is_null() || len == 0 { &[] } else { std::slice::from_raw_parts(data, len) };
    let mut r = TReader { d, p: 0, bad: false, depth: 0 };
    let (mut id, mut kind) = (0, 0);
    while !data.is_null() && r.field(&mut id, &mut kind) {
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
    if data.is_null() || r.bad || h.kind < 0 || h.compressed_size < 0 || h.uncompressed_size < 0 || h.num_values < 0 || h.def_length < 0 || h.rep_length < 0 {
        return 0;
    }
    r.p
}

// --- Names ---

#[no_mangle]
pub extern "C" fn parquet_codec_name(codec: c_int) -> *const c_char {
    const NAMES: [&CStr; 8] = [c"UNCOMPRESSED", c"SNAPPY", c"GZIP", c"LZO", c"BROTLI", c"LZ4", c"ZSTD", c"LZ4_RAW"];
    usize::try_from(codec).ok().and_then(|i| NAMES.get(i)).unwrap_or(&c"?").as_ptr()
}

#[no_mangle]
pub extern "C" fn parquet_encoding_name(e: c_int) -> *const c_char {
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
    usize::try_from(e).ok().and_then(|i| NAMES.get(i)).unwrap_or(&c"?").as_ptr()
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
        L_TIMESTAMP => return if n.utc != 0 { format!("timestamp[{unit}, UTC]") } else { format!("timestamp[{unit}]") },
        L_INTEGER => return format!("{}int{}", if n.int_signed != 0 { "" } else { "u" }, if n.int_bits > 0 { n.int_bits } else { 32 }),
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

/// # Safety
/// `meta` is a ParquetMeta and `leaf` one of its leaves
#[no_mangle]
pub unsafe extern "C" fn parquet_leaf_type(meta: *const ParquetMeta, leaf: *const ParquetLeaf) -> *mut c_char {
    let leaf = &*leaf;
    let n = &*(*meta).nodes.add(leaf.node as usize);
    let mut t = if n.kind == INT96 { "timestamp[ns] (int96)".to_string() } else { node_type(n) };
    if leaf.max_rep > MAX_REP as c_int {
        t = format!("list<…<{t}>>");
    }
    for k in (0..leaf.max_rep.min(MAX_REP as c_int)).rev() {
        t = if leaf.rep_map[k as usize] != 0 { format!("map<{t}>") } else { format!("list<{t}>") };
    }
    glib::strdup(t.as_bytes())
}
