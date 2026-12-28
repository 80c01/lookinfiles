//! parquet_meta, parquet_pages and parquet_view (Apache Parquet preview).
//! The fixtures are written by tests/fixtures/parquet/make_fixtures.py.

use crate::support::preview_doc::DocRead;
use crate::support::utf8::utf8;
use crate::support::Suite;
use gtk4::gio::IOErrorEnum;
use gtk4::glib::Error;
use lookin::formats::parquet_codec::{parquet_codec_supported, parquet_decompress};
use lookin::formats::parquet_meta::{
    parquet_codec_name, parquet_encoding_name, parquet_meta_parse, parquet_page_header_parse, ParquetChunk,
    ParquetLeaf, ParquetMeta, ParquetNode, ParquetPageHeader, ParquetRowGroup,
};
use lookin::formats::parquet_view::{parquet_view_append_bytes, parquet_view_append_file};
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite = Suite {
    name: "parquet",
    display: false,
    cases: &[
        ("meta", meta),
        ("page_header", page_header),
        ("meta_schema", meta_schema),
        ("meta_limits", meta_limits),
        ("page_header_v2", page_header_v2),
        ("rows", rows),
        ("row_groups", row_groups),
        ("codecs_and_encodings", codecs_and_encodings),
        ("decompress", decompress),
        ("format_value", format_value),
        ("pages_edges", pages_edges),
        ("view", view),
        ("encrypted", encrypted),
        ("invalid", invalid),
    ],
    ..Suite::BASE
};

const TRIPS: &str = "tests/fixtures/preview/trips.parquet";

// Constants of formats/parquet_meta.rs
const PARQUET_MAGIC: &[u8] = b"PAR1";
const PARQUET_INT32: i32 = 1;
const PARQUET_INT64: i32 = 2;
const PARQUET_INT96: i32 = 3;
const PARQUET_FLOAT: i32 = 4;
const PARQUET_DOUBLE: i32 = 5;
const PARQUET_BYTE_ARRAY: i32 = 6;
const PARQUET_FIXED_LEN_BYTE_ARRAY: i32 = 7;
const PARQUET_LOGICAL_STRING: i32 = 1;
const PARQUET_LOGICAL_DECIMAL: i32 = 5;
const PARQUET_LOGICAL_DATE: i32 = 6;
const PARQUET_LOGICAL_TIME: i32 = 7;
const PARQUET_LOGICAL_TIMESTAMP: i32 = 8;
const PARQUET_LOGICAL_INTEGER: i32 = 10;
const PARQUET_LOGICAL_UUID: i32 = 14;
const PARQUET_LOGICAL_FLOAT16: i32 = 15;
const PARQUET_MILLIS: i32 = 0;
const PARQUET_MICROS: i32 = 1;
const PARQUET_REQUIRED: i32 = 0;
const PARQUET_OPTIONAL: i32 = 1;
const PARQUET_REPEATED: i32 = 2;
const PARQUET_CONVERTED_UTF8: i32 = 0;
const PARQUET_CONVERTED_MAP: i32 = 1;
const PARQUET_CONVERTED_TIMESTAMP_MILLIS: i32 = 9;
const PARQUET_CONVERTED_INT_8: i32 = 15;
const PARQUET_UNCOMPRESSED: i32 = 0;
const PARQUET_SNAPPY: i32 = 1;
const PARQUET_GZIP: i32 = 2;
const PARQUET_BROTLI: i32 = 4;
const PARQUET_LZ4: i32 = 5;
const PARQUET_ZSTD: i32 = 6;
const PARQUET_LZ4_RAW: i32 = 7;
const PARQUET_PLAIN: i32 = 0;
const PARQUET_RLE: i32 = 3;
const PARQUET_RLE_DICTIONARY: i32 = 8;
const PARQUET_BYTE_STREAM_SPLIT: i32 = 9;
const PARQUET_PAGE_DATA: i32 = 0;
const PARQUET_PAGE_DICTIONARY: i32 = 2;
const PARQUET_PAGE_DATA_V2: i32 = 3;

/// A node of a physical type, every other field zero
fn node_of(kind: i32) -> ParquetNode {
    ParquetNode { kind, ..Default::default() }
}

fn st(p: &Option<Vec<u8>>) -> Option<&str> {
    utf8(p)
}

/// A parsed footer
struct Meta(ParquetMeta);

impl Meta {
    fn get(&self) -> &ParquetMeta {
        &self.0
    }
    fn leaf(&self, i: usize) -> &ParquetLeaf {
        assert!(i < self.0.leaves.len());
        &self.0.leaves[i]
    }
    fn group(&self, i: usize) -> &ParquetRowGroup {
        assert!(i < self.0.row_groups.len());
        &self.0.row_groups[i]
    }
    fn leaf_type(&self, i: usize) -> Option<String> {
        String::from_utf8(self.0.leaf_type(self.leaf(i))).ok()
    }
}

fn chunk(g: &ParquetRowGroup, i: usize) -> &ParquetChunk {
    assert!(i < g.chunks.len());
    &g.chunks[i]
}

/// g_assert_error then g_clear_error
fn assert_error(e: &mut Option<Error>, code: IOErrorEnum) {
    let error = e.take().expect("an error");
    assert!(error.matches(code));
}

fn load(path: &str) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

fn meta_parse(data: &[u8]) -> Option<Meta> {
    parquet_meta_parse(data).ok().map(Meta)
}

/// The footer of a file in memory
fn parse_footer(data: &[u8]) -> Meta {
    let len = data.len();
    assert!(len > 12);
    assert_eq!(&data[len - 4..], PARQUET_MAGIC);
    let n = u32::from_le_bytes(data[len - 8..len - 4].try_into().unwrap()) as usize;
    meta_parse(&data[len - 8 - n..len - 8]).expect("a footer")
}

/// Bytes, the source of read_bytes
struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    /// Reads buf.len() bytes at offset
    fn read(&self, offset: u64, buf: &mut [u8]) -> bool {
        let blen = self.0.len() as u64;
        let len = buf.len();
        if offset > blen || len as u64 > blen - offset {
            return false;
        }
        buf.copy_from_slice(&self.0[offset as usize..offset as usize + len]);
        true
    }
}

/// The cells of a column: None for a null
#[derive(Default)]
struct Cells(Vec<Option<Vec<u8>>>);

impl Cells {
    fn new() -> Self {
        Cells(Vec::new())
    }
    fn len(&self) -> usize {
        self.0.len()
    }
    /// Item i: None for a null cell
    fn get(&self, i: usize) -> Option<&str> {
        assert!(i < self.len());
        utf8(&self.0[i])
    }
}

fn column_read(
    meta: &ParquetMeta,
    leaf: u32,
    b: &Bytes,
    file_size: usize,
    max_rows: u32,
    cells: &mut Cells,
    error: Option<&mut Option<Error>>,
) -> bool {
    let mut read = |offset: u64, buf: &mut [u8]| b.read(offset, buf);
    match meta.read_column(leaf, &mut read, file_size as u64, max_rows, &mut cells.0) {
        Ok(()) => true,
        Err(e) => {
            if let Some(slot) = error {
                *slot = Some(e);
            }
            false
        }
    }
}

/// Cells of the first rows of every column, "|"-separated per row
fn read_rows(path: &str, rows: u32, error: &mut Option<Error>) -> Option<String> {
    let data = load(path);
    let meta = parse_footer(&data);
    let b = Bytes(&data);
    let n = meta.get().leaves.len() as u32;
    let mut cols: Vec<Cells> = (0..n).map(|_| Cells::new()).collect();
    let mut ok = true;
    for c in 0..n {
        if ok {
            ok = column_read(&meta.0, c, &b, data.len(), rows, &mut cols[c as usize], Some(&mut *error));
        }
    }
    let mut s = String::new();
    let mut r = 0usize;
    while ok && r < rows as usize {
        for (c, col) in cols.iter().enumerate() {
            let cell = if r < col.len() { col.get(r) } else { None };
            s.push_str(if c > 0 { "|" } else { "" });
            s.push_str(cell.unwrap_or("null"));
        }
        s.push('\n');
        r += 1;
    }
    ok.then_some(s)
}

fn meta() {
    let data = load(TRIPS);
    let meta = parse_footer(&data);
    let m = meta.get();
    assert_eq!(m.num_rows, 250);
    assert_eq!(m.row_groups.len(), 2);
    assert_eq!(meta.group(0).num_rows, 150);
    assert_eq!(meta.group(1).num_rows, 100);
    assert!(st(&m.created_by).unwrap().starts_with("parquet-cpp-arrow"));
    assert_eq!(m.leaves.len(), 9);
    let labels = ["id", "city", "fare", "paid", "pickup", "day", "tip", "tags", "seats"];
    let types =
        ["int64", "string", "double", "bool", "timestamp[us, UTC]", "date", "decimal(10, 2)", "list<string>", "uint8"];
    for i in 0..9 {
        assert_eq!(utf8(&meta.leaf(i).label), Some(labels[i]));
        assert_eq!(meta.leaf_type(i).as_deref(), Some(types[i]));
    }
    // tags (optional LIST) > list (repeated) > element (optional)
    let tags = meta.leaf(7);
    assert_eq!(utf8(&tags.path), Some("tags.list.element"));
    assert_eq!(tags.max_rep, 1);
    assert_eq!(tags.max_def, 3);
    assert_eq!(tags.rep_def[0], 2);
    assert!(!tags.rep_map[0]);
    assert_eq!(chunk(meta.group(0), 0).codec, PARQUET_SNAPPY);
    assert!(chunk(meta.group(0), 1).encodings & (1u32 << PARQUET_RLE_DICTIONARY) != 0);
    assert_eq!(m.keys.len(), 2);

    assert_eq!(parquet_meta_parse(b"\x15\x04").err().unwrap().message(), "invalid Parquet footer");
    assert!(meta_parse(&[]).is_none());
}

fn header_parse(data: &[u8], h: &mut ParquetPageHeader) -> usize {
    parquet_page_header_parse(data, h)
}

fn page_header() {
    // type 0, sizes 10 / 8, DataPageHeader { num_values 3, PLAIN, RLE, RLE }
    const HEADER: [u8; 17] =
        [0x15, 0x00, 0x15, 0x14, 0x15, 0x10, 0x2C, 0x15, 0x06, 0x15, 0x00, 0x15, 0x06, 0x15, 0x06, 0x00, 0x00];
    let mut h = ParquetPageHeader::default();
    assert_eq!(header_parse(&HEADER, &mut h), HEADER.len());
    assert_eq!(h.kind, PARQUET_PAGE_DATA);
    assert_eq!(h.uncompressed_size, 10);
    assert_eq!(h.compressed_size, 8);
    assert_eq!(h.num_values, 3);
    assert_eq!(h.encoding, PARQUET_PLAIN);
    // Cut anywhere: not a header
    for n in 0..HEADER.len() {
        assert_eq!(header_parse(&HEADER[..n], &mut h), 0);
    }
}

// --- A small Thrift compact writer for hand-made footers ---

struct TW {
    b: Vec<u8>,
    last: [i32; 16],
    level: usize,
}

impl TW {
    fn new() -> Self {
        TW { b: Vec::new(), last: [0; 16], level: 0 }
    }

    fn byte(&mut self, c: u8) {
        self.b.push(c);
    }

    fn varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.byte((v | 0x80) as u8);
            v >>= 7;
        }
        self.byte(v as u8);
    }

    fn int(&mut self, v: i64) {
        self.varint(((v as u64) << 1) ^ ((v >> 63) as u64));
    }

    /// Field header: short form (id delta in the high nibble)
    fn field(&mut self, id: i32, kind: i32) {
        self.byte((((id - self.last[self.level]) << 4) | kind) as u8);
        self.last[self.level] = id;
    }

    fn begin(&mut self) {
        self.level += 1;
        self.last[self.level] = 0;
    }

    fn end(&mut self) {
        self.byte(0);
        self.level -= 1;
    }

    fn string(&mut self, id: i32, s: &str) {
        self.field(id, 8);
        self.varint(s.len() as u64);
        self.b.extend_from_slice(s.as_bytes());
    }

    fn i32(&mut self, id: i32, v: i32) {
        self.field(id, 5);
        self.int(v as i64);
    }

    fn list(&mut self, id: i32, n: u32, elem: i32) {
        self.field(id, 9);
        if n < 15 {
            self.byte(((n << 4) as i32 | elem) as u8);
        } else {
            self.byte((0xF0 | elem) as u8);
            self.varint(n as u64);
        }
    }

    /// A SchemaElement: type -1 for a group, converted -1 for none
    fn node(&mut self, name: &str, kind: i32, repetition: i32, children: i32, converted: i32) {
        self.begin();
        if kind >= 0 {
            self.i32(1, kind);
        }
        self.i32(3, repetition);
        self.string(4, name);
        if children > 0 {
            self.i32(5, children);
        }
        if converted >= 0 {
            self.i32(6, converted);
        }
        self.end();
    }

    fn chunk(&mut self, codec: i32) {
        self.begin();
        self.field(3, 12);
        self.begin();
        self.i32(1, PARQUET_BYTE_ARRAY);
        self.list(2, 3, 5);
        self.int(PARQUET_PLAIN as i64);
        self.int(PARQUET_RLE as i64);
        self.int(42); // out of range: ignored
        self.i32(4, codec);
        self.field(7, 6);
        self.int(100);
        self.end();
        self.end();
    }

    fn parse(&self) -> Option<Meta> {
        meta_parse(&self.b)
    }
}

fn meta_schema() {
    let mut w = TW::new();
    w.list(2, 6, 12);
    w.node("schema", -1, PARQUET_REQUIRED, 2, -1);
    // A legacy MAP (converted type only): key_value is a wrapper level
    w.node("attrs", -1, PARQUET_OPTIONAL, 1, PARQUET_CONVERTED_MAP);
    w.node("key_value", -1, PARQUET_REPEATED, 2, -1);
    w.node("key", PARQUET_BYTE_ARRAY, PARQUET_REQUIRED, 0, PARQUET_CONVERTED_UTF8);
    w.node("value", PARQUET_INT64, PARQUET_OPTIONAL, 0, PARQUET_CONVERTED_TIMESTAMP_MILLIS);
    w.node("n", PARQUET_INT32, PARQUET_REQUIRED, 0, PARQUET_CONVERTED_INT_8 + 1);
    // Unknown fields of other types are skipped: a double, a map, a set
    w.field(3, 7);
    for _ in 0..8 {
        w.byte(0);
    }
    w.field(4, 11);
    w.varint(1);
    w.byte(0x85); // binary keys, i32 values
    w.varint(1);
    w.byte(b'k');
    w.int(7);
    w.last[0] = 0; // the row groups again from id 0: a long-form id
    w.byte(9);
    w.int(4);
    w.last[0] = 4;
    w.byte((2 << 4) | 12);
    // A row group with one chunk per leaf, one without
    w.begin();
    w.list(1, 3, 12);
    for _ in 0..3 {
        w.chunk(PARQUET_ZSTD);
    }
    w.field(3, 6);
    w.int(5);
    w.end();
    w.begin();
    w.list(1, 1, 12);
    w.chunk(PARQUET_GZIP);
    w.end();
    // Key-value metadata: a key without a value
    w.list(5, 1, 12);
    w.begin();
    w.string(1, "origin");
    w.end();
    w.string(6, "hand-made");
    w.byte(0);

    let meta = w.parse();
    let meta = meta.unwrap();
    let m = meta.get();
    assert_eq!(st(&m.created_by), Some("hand-made"));
    assert_eq!(m.leaves.len(), 3);
    let paths = ["attrs.key_value.key", "attrs.key_value.value", "n"];
    let labels = ["attrs.key", "attrs.value", "n"];
    let types = ["map<string>", "map<timestamp[ms, UTC]>", "int16"];
    let defs = [2, 3, 0];
    for i in 0..3 {
        assert_eq!(utf8(&meta.leaf(i).path), Some(paths[i]));
        assert_eq!(utf8(&meta.leaf(i).label), Some(labels[i]));
        assert_eq!(meta.leaf(i).max_def, defs[i]);
        assert_eq!(meta.leaf_type(i).as_deref(), Some(types[i]));
    }
    assert_eq!(meta.leaf(1).max_rep, 1);
    assert_eq!(meta.leaf(1).rep_def[0], 2);
    assert!(meta.leaf(1).rep_map[0]);
    assert_eq!(m.row_groups.len(), 2);
    let g = meta.group(0);
    assert_eq!(g.num_rows, 5);
    assert_eq!(g.chunks.len(), 3);
    assert_eq!(g.compressed_size, 300);
    assert_eq!(chunk(g, 0).codec, PARQUET_ZSTD);
    assert_eq!(chunk(g, 0).encodings, (1u32 << PARQUET_PLAIN) | (1u32 << PARQUET_RLE));
    assert!(!chunk(g, 0).external);
    // The chunks of a row group are matched by position: too few, none
    assert_eq!(meta.group(1).chunks.len(), 0);
    assert_eq!(m.keys.len(), 1);
    assert_eq!(utf8(&m.keys[0]), Some("origin"));
    assert!(m.values[0].is_none());
}

fn meta_limits() {
    // Ten nested repeated groups: eight levels described, then "…"
    let mut w = TW::new();
    w.list(2, 12, 12);
    w.node("schema", -1, PARQUET_REQUIRED, 1, -1);
    for _ in 0..10 {
        w.node("g", -1, PARQUET_REPEATED, 1, -1);
    }
    w.node("v", PARQUET_INT32, PARQUET_REQUIRED, 0, -1);
    w.byte(0);
    {
        let meta = w.parse().expect("a footer");
        assert_eq!(meta.leaf(0).max_rep, 10);
        assert_eq!(meta.leaf(0).max_def, 10);
        assert_eq!(meta.leaf(0).rep_def[7], 8);
        assert_eq!(
            meta.leaf_type(0).as_deref(),
            Some("list<list<list<list<list<list<list<list<list<…<int32>>>>>>>>>>")
        );
        assert_eq!(utf8(&meta.leaf(0).label), Some("g.g.g.g.g.g.g.g.g.g.v"));
    }

    // An unknown struct nested deeper than 32 levels: not a footer
    w.b.pop();
    w.field(3, 12);
    for _ in 0..40 {
        w.byte(0x1C);
    }
    for _ in 0..41 {
        w.byte(0);
    }
    w.byte(0);
    assert!(w.parse().is_none());

    // A schema without a leaf, or whose children run out: not a footer
    w.b.clear();
    w.last[0] = 0;
    w.list(2, 1, 12);
    w.node("schema", -1, PARQUET_REQUIRED, 0, -1);
    w.byte(0);
    assert!(w.parse().is_none());
    w.b.clear();
    w.last[0] = 0;
    w.list(2, 2, 12);
    w.node("schema", -1, PARQUET_REQUIRED, 2, -1);
    w.node("a", PARQUET_INT32, PARQUET_REQUIRED, 0, -1);
    w.byte(0);
    assert!(w.parse().is_none());
}

fn name(p: &str) -> &str {
    p
}

fn page_header_v2() {
    // type 3, sizes 20 / 12, DataPageHeaderV2 { values 10, nulls 2, rows 4,
    // PLAIN, def bytes 3, rep bytes 0, not compressed }
    let mut w = TW::new();
    w.i32(1, PARQUET_PAGE_DATA_V2);
    w.i32(2, 20);
    w.i32(3, 12);
    w.field(8, 12);
    w.begin();
    w.i32(1, 10);
    w.i32(2, 2);
    w.i32(3, 4);
    w.i32(4, PARQUET_PLAIN);
    w.i32(5, 3);
    w.i32(6, 0);
    w.field(7, 2);
    w.end();
    w.byte(0);
    let len = w.b.len();
    w.byte(0xAA); // page data follows
    let mut h = ParquetPageHeader::default();
    assert_eq!(header_parse(&w.b, &mut h), len);
    assert_eq!(h.kind, PARQUET_PAGE_DATA_V2);
    assert_eq!(h.num_values, 10);
    assert_eq!(h.num_nulls, 2);
    assert_eq!(h.num_rows, 4);
    assert_eq!(h.def_length, 3);
    assert!(!h.is_compressed);
    assert_eq!(h.def_encoding, PARQUET_RLE);
    // A negative size: not a header
    w.b[5] = 0x01; // compressed size 12 -> -1
    assert_eq!(header_parse(&w.b, &mut h), 0);
    // Dictionary page: its header carries the value count and encoding
    const DICT: [u8; 13] = [0x15, 0x04, 0x15, 0x08, 0x15, 0x08, 0x4C, 0x15, 0x0A, 0x15, 0x00, 0x00, 0x00];
    assert_eq!(header_parse(&DICT, &mut h), DICT.len());
    assert_eq!(h.kind, PARQUET_PAGE_DICTIONARY);
    assert_eq!(h.num_values, 5);
    assert!(h.is_compressed);
    assert_eq!(name(parquet_codec_name(PARQUET_LZ4_RAW)), "LZ4_RAW");
    assert_eq!(name(parquet_codec_name(8)), "?");
    assert_eq!(name(parquet_encoding_name(PARQUET_BYTE_STREAM_SPLIT)), "BYTE_STREAM_SPLIT");
    assert_eq!(name(parquet_encoding_name(-1)), "?");
}

fn rows() {
    let mut error = None;
    let rows = read_rows(TRIPS, 5, &mut error);
    assert!(error.is_none());
    assert_eq!(
        rows.as_deref(),
        Some(
            "1|Lyon|7.5|false|2026-03-01 08:30:00|2026-03-01|0.00|[]|1\n\
             2|Paris|7.75|true|2026-03-01 08:47:00|2026-03-01|0.01|[night, card]|2\n\
             3|Nantes|8|true|2026-03-01 09:04:00|2026-03-01|0.02|[night, night, card]|3\n\
             4|Lille|null|false|2026-03-01 09:21:00|2026-03-01|0.03|[card]|4\n\
             5|Lyon|8.5|true|2026-03-01 09:38:00|2026-03-01|0.04|[night, card]|1\n"
        )
    );
}

/// Rows read across the two row groups (150 + 100)
fn row_groups() {
    let data = load(TRIPS);
    let meta = parse_footer(&data);
    let b = Bytes(&data);
    let mut ids = Cells::new();
    assert!(column_read(&meta.0, 0, &b, data.len(), 400, &mut ids, None));
    assert_eq!(ids.len(), 250);
    assert_eq!(ids.get(150), Some("151"));
    assert_eq!(ids.get(249), Some("250"));
}

/// Every codec and the v2 pages with DELTA_* / BYTE_STREAM_SPLIT give the
/// same rows as the uncompressed file
fn codecs_and_encodings() {
    let mut error = None;
    let plain = read_rows("tests/fixtures/parquet/codec-none.parquet", 20, &mut error);
    assert!(error.is_none());
    let plain = plain.unwrap();
    assert!(plain.contains("\n20|Lille|12.25|true|2026-03-01 13:53:00|2026-03-02|0.19|[night, card]|4\n"));
    for other in ["codec-gzip", "codec-lz4", "codec-zstd", "v2-delta"] {
        let path = format!("tests/fixtures/parquet/{other}.parquet");
        let rows = read_rows(&path, 20, &mut error);
        #[cfg(not(have_zstd))]
        if other == "codec-zstd" {
            assert_eq!(error.as_ref().map(|e| e.message()), Some("ZSTD compression is not supported"));
            assert_error(&mut error, IOErrorEnum::NotSupported);
            continue;
        }
        assert!(error.is_none());
        assert_eq!(rows.as_deref(), Some(plain.as_str()));
    }
}

fn decomp(codec: i32, input: &[u8], out: &mut [u8], out_len: usize, error: Option<&mut Option<Error>>) -> bool {
    assert!(out_len <= out.len());
    match parquet_decompress(codec, input, &mut out[..out_len]) {
        Ok(()) => true,
        Err(e) => {
            if let Some(slot) = error {
                *slot = Some(e);
            }
            false
        }
    }
}

fn decompress() {
    // Snappy: length 9, literal "abc", copy of 6 bytes at offset 3 (overlapping)
    const SNAPPY: [u8; 7] = [9, 0x08, b'a', b'b', b'c', 0x09, 0x03];
    let mut out = [0u8; 16];
    assert!(decomp(PARQUET_SNAPPY, &SNAPPY, &mut out, 9, None));
    assert_eq!(&out[..9], b"abcabcabc");
    let mut error = None;
    assert!(!decomp(PARQUET_SNAPPY, &SNAPPY, &mut out, 8, Some(&mut error)));
    assert_error(&mut error, IOErrorEnum::InvalidData);
    // LZ4 block: 3 literals, match of 4 at offset 3, then 2 literals
    const LZ4: [u8; 9] = [0x30, b'x', b'y', b'z', 0x03, 0x00, 0x20, b'!', b'?'];
    assert!(decomp(PARQUET_LZ4_RAW, &LZ4, &mut out, 9, None));
    assert_eq!(&out[..9], b"xyzxyzx!?");
    assert!(!decomp(PARQUET_LZ4_RAW, &LZ4[..5], &mut out, 9, None));
    assert!(!decomp(PARQUET_BROTLI, &LZ4, &mut out, 9, Some(&mut error)));
    assert_error(&mut error, IOErrorEnum::NotSupported);
    assert!(!parquet_codec_supported(PARQUET_BROTLI));
    assert!(parquet_codec_supported(PARQUET_SNAPPY));
}

fn value_text(node: &ParquetNode, bytes: &[u8]) -> Option<String> {
    String::from_utf8(node.format_value(bytes)).ok()
}

fn check_value(node: &ParquetNode, bytes: &[u8], expected: &str) {
    assert_eq!(value_text(node, bytes).as_deref(), Some(expected));
}

fn format_value() {
    let mut n = ParquetNode { logical: PARQUET_LOGICAL_DECIMAL, scale: 2, ..node_of(PARQUET_INT32) };
    check_value(&n, &(-5i32).to_ne_bytes(), "-0.05");
    check_value(&n, &12345i32.to_ne_bytes(), "123.45");
    n.logical = PARQUET_LOGICAL_DATE;
    check_value(&n, &20513i32.to_ne_bytes(), "2026-03-01");
    n.logical = PARQUET_LOGICAL_INTEGER;
    n.int_signed = false;
    check_value(&n, &(-1i32).to_ne_bytes(), "4294967295");

    let mut t = ParquetNode { logical: PARQUET_LOGICAL_TIMESTAMP, unit: PARQUET_MILLIS, ..node_of(PARQUET_INT64) };
    check_value(&t, &1772353800250i64.to_ne_bytes(), "2026-03-01 08:30:00.250");
    check_value(&t, &(-1i64).to_ne_bytes(), "1969-12-31 23:59:59.999");
    t.logical = PARQUET_LOGICAL_TIME;
    t.unit = PARQUET_MICROS;
    check_value(&t, &3723000004i64.to_ne_bytes(), "01:02:03.000004");

    let d = node_of(PARQUET_DOUBLE);
    check_value(&d, &0.1f64.to_ne_bytes(), "0.1");
    check_value(&d, &(1.0f64 / 3.0).to_ne_bytes(), "0.3333333333333333");
    let f = node_of(PARQUET_FLOAT);
    check_value(&f, &0.1f32.to_ne_bytes(), "0.1");

    let b = node_of(PARQUET_BYTE_ARRAY);
    check_value(&b, b"tab\there", "tab here");
    check_value(&b, b"\x00\x01\xFF", "0x0001ff");
    let u = ParquetNode { type_length: 16, logical: PARQUET_LOGICAL_UUID, ..node_of(PARQUET_FIXED_LEN_BYTE_ARRAY) };
    check_value(
        &u,
        b"\x12\x34\x56\x78\x9a\xbc\xde\xf0\x01\x23\x45\x67\x89\xab\xcd\xef",
        "12345678-9abc-def0-0123-456789abcdef",
    );
    let h = ParquetNode { type_length: 2, logical: PARQUET_LOGICAL_FLOAT16, ..node_of(PARQUET_FIXED_LEN_BYTE_ARRAY) };
    check_value(&h, b"\x00\x3C", "1");
    check_value(&h, b"\x00\xC1", "-2.5");
    let dec = ParquetNode {
        type_length: 5,
        logical: PARQUET_LOGICAL_DECIMAL,
        scale: 3,
        ..node_of(PARQUET_FIXED_LEN_BYTE_ARRAY)
    };
    check_value(&dec, b"\xFF\xFF\xFF\xFF\x85", "-0.123");
    check_value(&dec, b"\x00\x00\x01\x00\x00", "65.536");

    // INT96: nanoseconds of the day, then the Julian day of 2026-03-01
    let i96 = node_of(PARQUET_INT96);
    let mut ts = [0u8; 12];
    let nanos: i64 = 30600 * 1000000000;
    ts[..8].copy_from_slice(&nanos.to_le_bytes());
    let julian: u32 = 2440588 + 20513;
    ts[8..].copy_from_slice(&julian.to_le_bytes());
    check_value(&i96, &ts, "2026-03-01 08:30:00");
}

/// Limits of the decoders, and a string column starting with "" (the C read
/// it from a NULL pointer and crashed)
fn pages_edges() {
    let mut out = [0u8; 16];
    // Snappy length padded to 6 bytes: read; to 7: not a length
    const PADDED6: [u8; 10] = [0x83, 0x80, 0x80, 0x80, 0x80, 0x00, 0x08, b'a', b'b', b'c'];
    assert!(decomp(PARQUET_SNAPPY, &PADDED6, &mut out, 3, None));
    assert_eq!(&out[..3], b"abc");
    const PADDED7: [u8; 11] = [0x83, 0x80, 0x80, 0x80, 0x80, 0x80, 0x00, 0x08, b'a', b'b', b'c'];
    assert!(!decomp(PARQUET_SNAPPY, &PADDED7, &mut out, 3, None));
    // LZ4 in a Hadoop frame: big-endian sizes, then the block
    const FRAMED: [u8; 17] = [0, 0, 0, 9, 0, 0, 0, 9, 0x30, b'x', b'y', b'z', 0x03, 0x00, 0x20, b'!', b'?'];
    assert!(decomp(PARQUET_LZ4, &FRAMED, &mut out, 9, None));
    assert_eq!(&out[..9], b"xyzxyzx!?");

    // 201 four-byte characters: 200 kept and "…"
    let s = ParquetNode { logical: PARQUET_LOGICAL_STRING, ..node_of(PARQUET_BYTE_ARRAY) };
    let emoji = "\u{1F600}".repeat(201);
    let cut = value_text(&s, emoji.as_bytes()).unwrap();
    assert_eq!(cut.chars().count(), 201);
    assert!(cut.ends_with("\u{1F600}…"));
    // Decimals: leading sign bytes dropped down to 16; 17 significant: hex
    let dec =
        ParquetNode { type_length: 17, logical: PARQUET_LOGICAL_DECIMAL, ..node_of(PARQUET_FIXED_LEN_BYTE_ARRAY) };
    check_value(&dec, b"\x00\x00\x00\x00\x00\x00\x00\x01\x00", "256");
    check_value(&dec, b"\x01\x00\x00\x00\x00\x00\x00\x00\x00", "18446744073709551616");
    let far = ParquetNode { scale: i32::MAX, logical: PARQUET_LOGICAL_DECIMAL, ..node_of(PARQUET_INT32) };
    check_value(&far, &7i32.to_ne_bytes(), "7e-2147483647");
    let min = [&[0x80][..], &[0; 15]].concat();
    check_value(&dec, &min, "-170141183460469231731687303715884105728");
    check_value(&dec, &[&[0][..], &min].concat(), "0x0080000000000000000000000000000000");

    // A file: "PAR1", one v1 data page of two PLAIN strings "" and "x"
    const PAGE: [u8; 30] = [
        b'P', b'A', b'R', b'1', //
        0x15, 0x00, 0x15, 0x12, 0x15, 0x12, // DATA_PAGE, sizes 9
        0x2C, 0x15, 0x04, 0x15, 0x00, 0x15, 0x06, 0x15, 0x06, 0x00, 0x00, //
        0, 0, 0, 0, 1, 0, 0, 0, b'x',
    ];
    let node = ParquetNode { logical: PARQUET_LOGICAL_STRING, ..node_of(PARQUET_BYTE_ARRAY) };
    let leaf = ParquetLeaf::default();
    let chunk = ParquetChunk {
        kind: 0,
        codec: PARQUET_UNCOMPRESSED,
        encodings: 0,
        num_values: 0,
        compressed_size: PAGE.len() as i64 - 4,
        uncompressed_size: 0,
        data_page_offset: 4,
        dictionary_page_offset: 0,
        external: false,
    };
    let rg = ParquetRowGroup { num_rows: 2, total_byte_size: 0, compressed_size: 0, chunks: vec![chunk] };
    let meta = ParquetMeta { nodes: vec![node], leaves: vec![leaf], row_groups: vec![rg], ..Default::default() };
    let b = Bytes(&PAGE);
    let mut cells = Cells::new();
    let mut error = None;
    assert!(column_read(&meta, 0, &b, PAGE.len(), 10, &mut cells, Some(&mut error)));
    assert!(error.is_none());
    assert_eq!(cells.len(), 2);
    assert_eq!(cells.get(0), Some(""));
    assert_eq!(cells.get(1), Some("x"));
}

fn append_bytes(doc: &mut OwnedDoc, data: Option<&[u8]>, error: Option<&mut Option<Error>>) -> bool {
    match parquet_view_append_bytes(&mut doc.writer(), data.unwrap_or_default()) {
        Ok(()) => true,
        Err(e) => {
            if let Some(slot) = error {
                *slot = Some(e);
            }
            false
        }
    }
}

fn append_file(doc: &mut OwnedDoc, path: &str, error: Option<&mut Option<Error>>) -> bool {
    let file = gtk4::gio::File::for_path(path);
    match parquet_view_append_file(&mut doc.writer(), &file, None) {
        Ok(()) => true,
        Err(e) => {
            if let Some(slot) = error {
                *slot = Some(e);
            }
            false
        }
    }
}

fn view() {
    let data = load(TRIPS);
    let mut doc = OwnedDoc::new();
    let mut error = None;
    assert!(append_bytes(&mut doc, Some(&data), Some(&mut error)));
    assert!(error.is_none());
    let out = doc.text_str();
    assert!(out.starts_with("250 rows × 9 columns · 2 row groups · SNAPPY\n"));
    assert!(out.contains("│ id  │ city   │ fare  │ paid  │ pickup"));
    assert!(out.contains("First 100 of 250 rows."));
    assert!(out.contains("tags   │ list<string>       │ optional   │ PLAIN, RLE, RLE_DICTIONARY │ SNAPPY"));
    assert!(out.contains("Created by     parquet-cpp-arrow"));
    assert!(out.contains("source       │ LookinFiles fixtures"));
    assert!(out.contains("ARROW:schema │ Arrow schema ("));
    assert!(!out.contains("Column city")); // no column failed

    let mut file_doc = OwnedDoc::new();
    assert!(append_file(&mut file_doc, TRIPS, Some(&mut error)));
    assert_eq!(file_doc.text_str(), out);
}

/// A footer encrypted with PARE: only that is said
fn encrypted() {
    let data = b"PARE\x01\x02\x03\x04\x05\x06\x07\x08\x04\0\0\0PARE";
    let mut doc = OwnedDoc::new();
    assert!(append_bytes(&mut doc, Some(data), None));
    assert!(doc.text_str().contains("Encrypted footer"));
}

/// A small generator (xorshift) for the random damage
struct Rand(u64);

impl Rand {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }
}

fn invalid() {
    let mut error = None;
    let mut doc = OwnedDoc::new();
    assert!(!append_bytes(&mut doc, Some(b"hello world, not parquet"), Some(&mut error)));
    assert_error(&mut error, IOErrorEnum::InvalidData);
    assert!(!append_bytes(&mut doc, None, None));
    assert!(!append_file(&mut doc, "tests/fixtures/parquet/missing.parquet", Some(&mut error)));

    // Truncated anywhere: the footer is gone
    let data = load("tests/fixtures/parquet/codec-none.parquet");
    let len = data.len();
    for n in (0..len).step_by(7) {
        let mut cut = OwnedDoc::new();
        assert!(!append_bytes(&mut cut, Some(&data[..n]), None));
    }
    // A damaged page: the column says so, the others are shown
    let page = 4 + 2; // inside the first page header of the first column
    let mut copy = data.clone();
    copy[page] = 0xFF;
    copy[page + 1] = 0xFF;
    let mut damaged = OwnedDoc::new();
    assert!(append_bytes(&mut damaged, Some(&copy), None));
    assert!(damaged.text_str().contains("Column id: corrupt page."));
    assert!(damaged.text_str().contains("│ Lyon"));
    // Random damage never crashes
    let mut rand = Rand(7);
    for _ in 0..300 {
        copy.copy_from_slice(&data);
        for _ in 0..4 {
            let at = rand.next() as usize % len;
            copy[at] = rand.next() as u8;
        }
        let mut d = OwnedDoc::new();
        append_bytes(&mut d, Some(&copy), None);
    }
}
