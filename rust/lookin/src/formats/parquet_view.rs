//! Apache Parquet preview (src/formats/parquet_view.h)

use crate::capi::preview_doc::{self as pd, PreviewDoc, PreviewTable};
use crate::gettext::{ctr_static, ntr, tr};
use crate::glib::{self, cstr, cstring, GPtrArray, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};

/// Rows shown
const ROWS: u32 = 100;
/// Columns shown
const COLUMNS: u32 = 64;
/// Largest footer read
const FOOTER_MAX: u32 = 64 * 1024 * 1024;
/// Row groups listed
const ROW_GROUPS_SHOWN: u32 = 100;
const ENCODING_COUNT: c_int = 10;
const MAX_REP: usize = 8;
const IO_ERROR_INVALID_DATA: c_int = 35;
const SEEK_SET: c_int = 1;

#[repr(C)]
struct ParquetNode {
    name: *mut c_char,
    kind: c_int,
    type_length: c_int,
    repetition: c_int,
    num_children: c_int,
    converted: c_int,
    scale: c_int,
    precision: c_int,
    logical: c_int,
    unit: c_int,
    utc: Gboolean,
    int_bits: c_int,
    int_signed: Gboolean,
}

#[repr(C)]
struct ParquetLeaf {
    path: *mut c_char,
    label: *mut c_char,
    node: c_uint,
    max_def: c_int,
    max_rep: c_int,
    rep_def: [c_int; MAX_REP],
    rep_map: [Gboolean; MAX_REP],
}

#[repr(C)]
struct ParquetChunk {
    kind: c_int,
    codec: c_int,
    encodings: c_uint,
    num_values: i64,
    compressed_size: i64,
    uncompressed_size: i64,
    data_page_offset: i64,
    dictionary_page_offset: i64,
    external: Gboolean,
}

#[repr(C)]
struct ParquetRowGroup {
    num_rows: i64,
    total_byte_size: i64,
    compressed_size: i64,
    n_chunks: c_uint,
    chunks: *mut ParquetChunk,
}

/// ParquetMeta (parquet_meta.h)
#[repr(C)]
pub struct ParquetMeta {
    version: c_int,
    num_rows: i64,
    created_by: *mut c_char,
    n_nodes: c_uint,
    nodes: *mut ParquetNode,
    n_leaves: c_uint,
    leaves: *mut ParquetLeaf,
    n_row_groups: c_uint,
    row_groups: *mut ParquetRowGroup,
    n_keys: c_uint,
    keys: *mut *mut c_char,
    values: *mut *mut c_char,
}

type ParquetReadFunc = unsafe extern "C" fn(source: *mut c_void, offset: u64, buf: *mut u8, len: usize) -> Gboolean;

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_error_free(error: *mut c_void);
    fn g_format_size(size: u64) -> *mut c_char;
    fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> Gboolean;
    fn g_file_new_for_path(path: *const c_char) -> *mut c_void;
    fn g_file_read(file: *mut c_void, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut c_void;
    fn g_file_input_stream_query_info(stream: *mut c_void, attributes: *const c_char, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut c_void;
    fn g_file_info_get_size(info: *mut c_void) -> i64;
    fn g_seekable_seek(seekable: *mut c_void, offset: i64, kind: c_int, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_input_stream_read_all(stream: *mut c_void, buffer: *mut c_void, count: usize, read: *mut usize, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn preview_doc_count(n: u64) -> *mut c_char;
    fn preview_table_set_row_numbers(table: *mut PreviewTable, row_numbers: Gboolean);
    fn parquet_meta_parse(data: *const u8, len: usize, error: *mut *mut c_void) -> *mut ParquetMeta;
    fn parquet_meta_free(meta: *mut ParquetMeta);
    fn parquet_codec_name(codec: c_int) -> *const c_char;
    fn parquet_encoding_name(encoding: c_int) -> *const c_char;
    fn parquet_leaf_type(meta: *const ParquetMeta, leaf: *const ParquetLeaf) -> *mut c_char;
    fn parquet_column_read(meta: *const ParquetMeta, leaf: c_uint, read: ParquetReadFunc, source: *mut c_void, file_size: u64, max_rows: c_uint, cells: *mut GPtrArray, error: *mut *mut c_void) -> Gboolean;
}

struct Source {
    read: ParquetReadFunc,
    source: *mut c_void,
    size: u64,
    cancellable: *mut c_void,
}

// --- Sources ---

struct MemorySource<'a> {
    data: &'a [u8],
}

unsafe extern "C" fn read_memory(source: *mut c_void, offset: u64, buf: *mut u8, len: usize) -> Gboolean {
    let m = &*(source as *const MemorySource);
    if offset > m.data.len() as u64 || len > m.data.len() - offset as usize {
        return 0;
    }
    std::ptr::copy_nonoverlapping(m.data.as_ptr().add(offset as usize), buf, len);
    1
}

struct FileSource {
    stream: *mut c_void,
    cancellable: *mut c_void,
}

unsafe extern "C" fn read_file(source: *mut c_void, offset: u64, buf: *mut u8, len: usize) -> Gboolean {
    let f = &*(source as *const FileSource);
    let mut got = 0usize;
    if offset > i64::MAX as u64 || g_seekable_seek(f.stream, offset as i64, SEEK_SET, f.cancellable, null_mut()) == 0 {
        return 0;
    }
    (g_input_stream_read_all(f.stream, buf.cast(), len, &mut got, f.cancellable, null_mut()) != 0 && got == len) as Gboolean
}

// --- Parts of the preview ---

fn count_text(n: u64) -> CString {
    // SAFETY: a new string
    cstring(&unsafe { glib::take(preview_doc_count(n)) }.unwrap_or_default())
}

fn format_size(n: u64) -> CString {
    // SAFETY: a new string
    cstring(&unsafe { glib::take(g_format_size(n)) }.unwrap_or_default())
}

unsafe fn c_bytes<'a>(p: *const c_char) -> &'a [u8] {
    cstr(p).unwrap_or_default()
}

unsafe fn slice<'a, T>(p: *const T, n: c_uint) -> &'a [T] {
    if p.is_null() || n == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(p, n as usize)
    }
}

/// g_strdup_printf() of a format taking C strings
unsafe fn printf_strs(format: &CStr, args: &[&CStr]) -> CString {
    let p = match args {
        [a] => glib::g_strdup_printf(format.as_ptr(), a.as_ptr()),
        [a, b] => glib::g_strdup_printf(format.as_ptr(), a.as_ptr(), b.as_ptr()),
        [a, b, c] => glib::g_strdup_printf(format.as_ptr(), a.as_ptr(), b.as_ptr(), c.as_ptr()),
        [a, b, c, d] => glib::g_strdup_printf(format.as_ptr(), a.as_ptr(), b.as_ptr(), c.as_ptr(), d.as_ptr()),
        _ => unreachable!(),
    };
    cstring(&glib::take(p).unwrap_or_default())
}

/// The codecs used, by name ("SNAPPY", "GZIP, ZSTD")
unsafe fn codecs_text(meta: &ParquetMeta) -> Vec<u8> {
    let mut seen = 0u32;
    for g in slice(meta.row_groups, meta.n_row_groups) {
        for c in slice(g.chunks, g.n_chunks) {
            if (0..32).contains(&c.codec) {
                seen |= 1 << c.codec;
            }
        }
    }
    let mut s = Vec::new();
    for codec in (0..32).filter(|c| seen & (1u32 << c) != 0) {
        if !s.is_empty() {
            s.extend_from_slice(b", ");
        }
        s.extend_from_slice(c_bytes(parquet_codec_name(codec)));
    }
    s
}

unsafe fn append_summary(doc: *mut PreviewDoc, meta: &ParquetMeta) {
    let num_rows = meta.num_rows.max(0) as u64;
    let rows = printf_strs(&ntr("%s row", "%s rows", num_rows), &[&count_text(num_rows)]);
    let cols = printf_strs(&ntr("%s column", "%s columns", meta.n_leaves as u64), &[&count_text(meta.n_leaves as u64)]);
    let groups = printf_strs(&ntr("%s row group", "%s row groups", meta.n_row_groups as u64), &[&count_text(meta.n_row_groups as u64)]);
    let codecs = cstring(&codecs_text(meta));
    // TRANSLATORS: "1,000 rows × 9 columns · 2 row groups · SNAPPY"
    let line = if codecs.as_bytes().is_empty() {
        printf_strs(&tr("%1$s × %2$s · %3$s\n\n"), &[&rows, &cols, &groups])
    } else {
        printf_strs(&tr("%1$s × %2$s · %3$s · %4$s\n\n"), &[&rows, &cols, &groups, &codecs])
    };
    pd::preview_doc_append(doc, pd::STYLE_DIM, line.as_ptr());
}

/// The first rows, one column after the other; notes for the columns that
/// could not be read
unsafe fn append_rows(doc: *mut PreviewDoc, meta: *const ParquetMeta, src: &Source) {
    let m = &*meta;
    let leaves = slice(m.leaves, m.n_leaves);
    let n_cols = m.n_leaves.min(COLUMNS);
    let n_rows = m.num_rows.clamp(0, ROWS as i64) as u32;
    let mut columns = Vec::new();
    let mut problems = Vec::new();
    for c in 0..n_cols {
        let cells = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
        columns.push(cells);
        if g_cancellable_is_cancelled(src.cancellable) != 0 {
            continue;
        }
        let mut error: *mut c_void = null_mut();
        if parquet_column_read(meta, c, src.read, src.source, src.size, n_rows, cells, &mut error) == 0 {
            let message = CStr::from_ptr((*(error as *const glib::GErrorHead)).message);
            let label = CStr::from_ptr(leaves[c as usize].label);
            // TRANSLATORS: "Column city: SNAPPY compression is not supported."
            problems.push(printf_strs(&tr("Column %1$s: %2$s."), &[label, message]));
            g_error_free(error);
        }
    }
    let table = pd::preview_table_new(n_cols.max(1));
    let mut cells: Vec<*const c_char> = vec![null(); n_cols.max(1) as usize];
    for c in 0..n_cols as usize {
        cells[c] = leaves[c].label;
    }
    pd::preview_table_set_header(table, cells.as_ptr());
    preview_table_set_row_numbers(table, 1);
    for r in 0..n_rows as usize {
        for c in 0..n_cols as usize {
            let column = glib::ptr_array_items::<c_char>(columns[c]);
            let cell = column.get(r).copied().unwrap_or(null_mut());
            cells[c] = if cell.is_null() { c"null".as_ptr() } else { cell };
        }
        pd::preview_table_add_row(table, cells.as_ptr(), n_cols);
    }
    pd::preview_doc_add_table(doc, table);
    pd::preview_table_free(table);
    if (n_rows as i64) < m.num_rows {
        let note = printf_strs(&tr("First %1$s of %2$s rows."), &[&count_text(n_rows as u64), &count_text(m.num_rows as u64)]);
        pd::preview_doc_note(doc, note.as_ptr());
    }
    if n_cols < m.n_leaves {
        let note = printf_strs(&tr("First %1$s of %2$s columns."), &[&count_text(n_cols as u64), &count_text(m.n_leaves as u64)]);
        pd::preview_doc_note(doc, note.as_ptr());
    }
    for p in &problems {
        pd::preview_doc_note(doc, p.as_ptr());
    }
    for c in columns {
        glib::g_ptr_array_unref(c);
    }
}

fn repetition_name(repetition: c_int) -> *const c_char {
    match repetition {
        0 => ctr_static("parquet column", "required"),
        1 => ctr_static("parquet column", "optional"),
        2 => ctr_static("parquet column", "repeated"),
        _ => c"".as_ptr(),
    }
}

unsafe fn append_schema(doc: *mut PreviewDoc, meta: *const ParquetMeta) {
    let m = &*meta;
    pd::preview_doc_section(doc, tr("Schema").as_ptr());
    let table = pd::preview_table_new(6);
    let header = [tr("Column"), tr("Type"), tr("Repetition"), tr("Encodings"), tr("Compression"), tr("Size")];
    let header_ptrs: Vec<*const c_char> = header.iter().map(|h| h.as_ptr()).collect();
    pd::preview_table_set_header(table, header_ptrs.as_ptr());
    pd::preview_table_set_right_aligned(table, 5);
    pd::preview_table_set_max_cell_width(table, 60);
    let nodes = slice(m.nodes, m.n_nodes);
    for (l, leaf) in slice(m.leaves, m.n_leaves).iter().enumerate() {
        let mut encodings = 0u32;
        let mut codec = -1;
        let mut size = 0i64;
        for g in slice(m.row_groups, m.n_row_groups) {
            if g.chunks.is_null() {
                continue;
            }
            let chunk = &*g.chunks.add(l);
            encodings |= chunk.encodings;
            size = size.wrapping_add(chunk.compressed_size);
            if codec < 0 {
                codec = chunk.codec;
            }
        }
        let mut enc = Vec::new();
        for e in (0..ENCODING_COUNT).filter(|e| encodings & (1u32 << e) != 0) {
            if !enc.is_empty() {
                enc.extend_from_slice(b", ");
            }
            enc.extend_from_slice(c_bytes(parquet_encoding_name(e)));
        }
        let enc = cstring(&enc);
        let kind = parquet_leaf_type(meta, leaf);
        let size_text = format_size(size.max(0) as u64);
        // C read the node without checking its index: so does this
        let repetition = (*nodes.as_ptr().add(leaf.node as usize)).repetition;
        let row = [leaf.label as *const c_char, kind, repetition_name(repetition), enc.as_ptr(), if codec >= 0 { parquet_codec_name(codec) } else { c"".as_ptr() }, size_text.as_ptr()];
        pd::preview_table_add_row(table, row.as_ptr(), 6);
        glib::g_free(kind.cast());
    }
    pd::preview_doc_add_table(doc, table);
    pd::preview_table_free(table);
}

unsafe fn append_row_groups(doc: *mut PreviewDoc, m: &ParquetMeta) {
    if m.n_row_groups == 0 {
        return;
    }
    pd::preview_doc_section(doc, tr("Row groups").as_ptr());
    let table = pd::preview_table_new(4);
    let header = [CString::from(c"#"), tr("Rows"), tr("Size"), tr("Compressed")];
    let header_ptrs: Vec<*const c_char> = header.iter().map(|h| h.as_ptr()).collect();
    pd::preview_table_set_header(table, header_ptrs.as_ptr());
    for i in 1..4 {
        pd::preview_table_set_right_aligned(table, i);
    }
    let shown = m.n_row_groups.min(ROW_GROUPS_SHOWN);
    for (g, rg) in slice(m.row_groups, shown).iter().enumerate() {
        let index = cstring((g + 1).to_string().as_bytes());
        let rows = count_text(rg.num_rows.max(0) as u64);
        let size = format_size(rg.total_byte_size.max(0) as u64);
        let compressed = format_size(rg.compressed_size.max(0) as u64);
        let row = [index.as_ptr(), rows.as_ptr(), size.as_ptr(), compressed.as_ptr()];
        pd::preview_table_add_row(table, row.as_ptr(), 4);
    }
    pd::preview_doc_add_table(doc, table);
    pd::preview_table_free(table);
    if shown < m.n_row_groups {
        let total = count_text(m.n_row_groups as u64);
        let note = cstring(&glib::take(glib::g_strdup_printf(tr("First %1$u of %2$s row groups.").as_ptr(), shown, total.as_ptr())).unwrap_or_default());
        pd::preview_doc_note(doc, note.as_ptr());
    }
}

unsafe fn append_file_details(doc: *mut PreviewDoc, m: &ParquetMeta, footer_len: u32) {
    pd::preview_doc_section(doc, tr("File").as_ptr());
    let version = cstring(m.version.to_string().as_bytes());
    pd::preview_doc_field(doc, tr("Format version").as_ptr(), version.as_ptr());
    pd::preview_doc_field(doc, tr("Created by").as_ptr(), m.created_by);
    pd::preview_doc_field(doc, tr("Footer").as_ptr(), format_size(footer_len as u64).as_ptr());
    if m.n_keys == 0 {
        return;
    }
    pd::preview_doc_section(doc, tr("Metadata").as_ptr());
    let table = pd::preview_table_new(2);
    let header = [tr("Key"), tr("Value")];
    let header_ptrs: Vec<*const c_char> = header.iter().map(|h| h.as_ptr()).collect();
    pd::preview_table_set_header(table, header_ptrs.as_ptr());
    pd::preview_table_set_max_cell_width(table, 100);
    let keys = slice(m.keys, m.n_keys);
    let values = slice(m.values, m.n_keys);
    for (&key, &value) in keys.iter().zip(values) {
        let value = c_bytes(value);
        let text = if c_bytes(key) == b"ARROW:schema" {
            // A base64 FlatBuffer: its size says enough
            printf_strs(&tr("Arrow schema (%s)"), &[&format_size(value.len() as u64)])
        } else {
            let cut: Vec<u8> = value[..value.len().min(1024)].iter().map(|&b| if b < 0x20 { b' ' } else { b }).collect();
            cstring(&cut)
        };
        let row = [key as *const c_char, text.as_ptr()];
        pd::preview_table_add_row(table, row.as_ptr(), 2);
    }
    pd::preview_doc_add_table(doc, table);
    pd::preview_table_free(table);
}

unsafe fn set_error(error: *mut *mut c_void, message: &CStr) {
    g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, message.as_ptr());
}

unsafe fn append(doc: *mut PreviewDoc, src: &Source, error: *mut *mut c_void) -> bool {
    let mut head = [0u8; 4];
    let mut tail = [0u8; 8];
    if src.size < 12 || (src.read)(src.source, 0, head.as_mut_ptr(), 4) == 0 || (src.read)(src.source, src.size - 8, tail.as_mut_ptr(), 8) == 0 || (&head != b"PAR1" && &head != b"PARE") {
        set_error(error, &tr("not a Parquet file"));
        return false;
    }
    if &tail[4..] == b"PARE" {
        pd::preview_doc_field(doc, tr("Encryption").as_ptr(), tr("Encrypted footer: the schema and the data cannot be read.").as_ptr());
        return true;
    }
    let footer_len = u32::from_le_bytes([tail[0], tail[1], tail[2], tail[3]]);
    if &tail[4..] != b"PAR1" || footer_len == 0 || footer_len as u64 > src.size - 12 || footer_len > FOOTER_MAX {
        set_error(error, &tr("invalid Parquet footer"));
        return false;
    }
    let mut footer = vec![0u8; footer_len as usize];
    if (src.read)(src.source, src.size - 8 - footer_len as u64, footer.as_mut_ptr(), footer.len()) == 0 {
        set_error(error, &tr("invalid Parquet footer"));
        return false;
    }
    let meta = parquet_meta_parse(footer.as_ptr(), footer.len(), error);
    drop(footer);
    if meta.is_null() {
        return false;
    }
    append_summary(doc, &*meta);
    append_rows(doc, meta, src);
    append_schema(doc, meta);
    append_row_groups(doc, &*meta);
    append_file_details(doc, &*meta, footer_len);
    parquet_meta_free(meta);
    true
}

/// # Safety
/// `doc` is a PreviewDoc; `data` holds len bytes or is NULL; `error` is
/// NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn parquet_view_append_bytes(doc: *mut PreviewDoc, data: *const u8, len: usize, error: *mut *mut c_void) -> Gboolean {
    let bytes: &[u8] = if data.is_null() || len == 0 { &[] } else { std::slice::from_raw_parts(data, len) };
    let mut m = MemorySource { data: bytes };
    let src = Source { read: read_memory, source: (&mut m as *mut MemorySource).cast(), size: bytes.len() as u64, cancellable: null_mut() };
    append(doc, &src, error) as Gboolean
}

/// # Safety
/// `doc` is a PreviewDoc; `path` a C string; `cancellable` NULL or a
/// GCancellable; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn parquet_view_append_file(doc: *mut PreviewDoc, path: *const c_char, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean {
    let file = g_file_new_for_path(path);
    let stream = g_file_read(file, cancellable, error);
    let info = if stream.is_null() { null_mut() } else { g_file_input_stream_query_info(stream, c"standard::size".as_ptr(), cancellable, error) };
    glib::g_object_unref(file);
    let mut ok = false;
    if !info.is_null() {
        let mut f = FileSource { stream, cancellable };
        let src = Source { read: read_file, source: (&mut f as *mut FileSource).cast(), size: g_file_info_get_size(info).max(0) as u64, cancellable };
        ok = append(doc, &src, error);
        glib::g_object_unref(info);
    }
    if !stream.is_null() {
        glib::g_object_unref(stream);
    }
    ok as Gboolean
}
