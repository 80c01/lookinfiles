//! The structured previews of the file formats (src/preview/preview_formats.h):
//! one builder per FileKind turns the start of a file (or the file) into a
//! PreviewDoc; the hex dump of the files without one.

use crate::capi::preview_doc::{self as pd, PreviewDoc, PreviewFold};
use crate::formats::{card_view, csv, diff_view, hex_dump, json_view, log_view, toml_view, xml_view, yaml_view};
use crate::gettext::{ntr, tr};
use crate::glib::{self, Gboolean, GPtrArray, GString};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};

#[path = "preview_formats_docs.rs"]
mod docs;

/// FileKind (src/core/file_types.h)
pub(crate) mod kind {
    use std::ffi::c_int;
    pub const BINARY: c_int = 8;
    pub const EXECUTABLE: c_int = 9;
    pub const DOCUMENT: c_int = 10;
    pub const SPREADSHEET: c_int = 11;
    pub const PRESENTATION: c_int = 12;
    pub const EBOOK: c_int = 13;
    pub const ARCHIVE: c_int = 14;
    pub const FONT: c_int = 15;
    pub const DATABASE: c_int = 16;
    pub const CERTIFICATE: c_int = 17;
    pub const CSV: c_int = 18;
    pub const JSON: c_int = 19;
    pub const XML: c_int = 20;
    pub const TOML: c_int = 21;
    pub const YAML: c_int = 22;
    pub const NOTEBOOK: c_int = 23;
    pub const DIFF: c_int = 24;
    pub const LOG: c_int = 25;
    pub const CALENDAR: c_int = 26;
    pub const CONTACT: c_int = 27;
    pub const DESKTOP: c_int = 28;
    pub const MANPAGE: c_int = 29;
    pub const RTF: c_int = 30;
    pub const OLE: c_int = 31;
    pub const MAIL: c_int = 32;
    pub const TRANSLATION: c_int = 33;
    pub const CLASS: c_int = 34;
    pub const WASM: c_int = 35;
    pub const TORRENT: c_int = 36;
    pub const PYC: c_int = 37;
    pub const TFM: c_int = 38;
    pub const PCAP: c_int = 39;
    pub const PARQUET: c_int = 40;
}

/// PREVIEW_DOC_TEXT, PREVIEW_DOC_HTML, PREVIEW_DOC_MARKDOWN
const DOC_TEXT: c_int = 0;
const DOC_HTML: c_int = 1;
const DOC_MARKDOWN: c_int = 2;
/// PREVIEW_STYLE_STRING, PREVIEW_STYLE_FONT
const STYLE_STRING: c_int = 12;
const STYLE_FONT: c_int = 33;
/// G_IO_ERROR_NOT_SUPPORTED, G_IO_ERROR_INVALID_DATA
const IO_ERROR_NOT_SUPPORTED: c_int = 15;
const IO_ERROR_INVALID_DATA: c_int = 35;
/// HEX_DUMP_OFFSET_WIDTH, HEX_DUMP_ASCII_COLUMN, HEX_DUMP_LINE_WIDTH (hex_dump.h)
const HEX_OFFSET_WIDTH: c_int = 8;
const HEX_ASCII_COLUMN: c_int = 60;
const HEX_LINE_WIDTH: usize = 78;
/// FILE_SNIFF_BYTES (file_types.h)
const SNIFF_BYTES: usize = 4096;
/// PREVIEW_FORMAT_MAX_TEXT
const MAX_TEXT: usize = 256 * 1024;

/// PreviewInput (preview_formats.h)
#[repr(C)]
pub struct PreviewInput {
    pub path: *const c_char,
    pub name: *const c_char,
    pub size: i64,
    pub kind: c_int,
    pub head: *const u8,
    pub head_len: usize,
    pub text: *const c_char,
    pub text_len: usize,
    pub text_truncated: Gboolean,
    pub page: c_uint,
    pub fold: *const PreviewFold,
    pub raw: Gboolean,
    pub zoom: f64,
    pub whole: Gboolean,
}

/// The fields of PreviewDoc up to pages (preview_doc.h)
#[repr(C)]
struct DocFields {
    format: c_int,
    text: *mut GString,
    n_chars: c_int,
    spans: *mut c_void,
    images: *mut c_void,
    monospace: Gboolean,
    wrap: Gboolean,
    label_width: c_int,
    scroll_to_end: Gboolean,
    font_files: *mut GPtrArray,
    pages: c_uint,
}

/// The fields of a PreviewDoc
unsafe fn fields<'a>(doc: *mut PreviewDoc) -> &'a mut DocFields {
    &mut *(doc as *mut DocFields)
}

/// A new document in a monospace font, wrapped or not
unsafe fn mono_doc(wrap: bool) -> *mut PreviewDoc {
    let doc = pd::preview_doc_new();
    pd::set_layout(doc, true, wrap);
    doc
}

extern "C" {
    fn g_format_size(size: u64) -> *mut c_char;
    fn g_dpgettext2(domain: *const c_char, context: *const c_char, msgid: *const c_char) -> *const c_char;
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_error_matches(error: *const c_void, domain: u32, code: c_int) -> Gboolean;
    fn g_propagate_error(dest: *mut *mut c_void, src: *mut c_void);
    fn g_clear_error(error: *mut *mut c_void);
    fn g_file_get_contents(path: *const c_char, contents: *mut *mut c_char, len: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_strv_length(v: *mut *mut c_char) -> c_uint;
    fn g_ascii_toupper(c: c_char) -> c_char;
    fn g_date_time_new_from_unix_utc(t: i64) -> *mut glib::GDateTime;
    fn g_date_time_format(datetime: *mut glib::GDateTime, format: *const c_char) -> *mut c_char;
    fn g_file_new_for_path(path: *const c_char) -> *mut c_void;
    fn g_file_read(file: *mut c_void, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut c_void;
    fn g_input_stream_read_all(
        stream: *mut c_void,
        buffer: *mut c_void,
        count: usize,
        bytes_read: *mut usize,
        cancellable: *mut c_void,
        error: *mut *mut c_void,
    ) -> Gboolean;

    pub(crate) fn preview_doc_appendf(doc: *mut PreviewDoc, style: c_int, format: *const c_char, ...);
    fn preview_doc_count(n: u64) -> *mut c_char;
    fn preview_doc_new_source(format: c_int, source: *mut c_char) -> *mut PreviewDoc;
    fn preview_table_set_row_numbers(table: *mut pd::PreviewTable, row_numbers: Gboolean);

    fn file_kind_detect(name: *const c_char, head: *const u8, len: usize) -> c_int;
    fn file_kind_is_text(kind: c_int) -> Gboolean;
    fn file_content_is_text(head: *const u8, len: usize) -> Gboolean;
    fn file_kind_label(kind: c_int) -> *const c_char;

    fn archive_listing_format_name(head: *const u8, len: usize) -> *const c_char;
    fn archive_listing_format_label(format: *const c_char) -> *mut c_char;
    fn archive_list(path: *const c_char, max_entries: c_uint, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut ArchiveListing;
    fn archive_listing_free(listing: *mut ArchiveListing);
}

/// ArchiveEntry (archive_listing.h)
#[repr(C)]
struct ArchiveEntry {
    path: *mut c_char,
    kind: c_int,
    size: u64,
    packed: i64,
    mtime: i64,
    link: *mut c_char,
    encrypted: Gboolean,
}

/// ARCHIVE_ENTRY_DIR
const ARCHIVE_ENTRY_DIR: c_int = 1;

/// ArchiveListing (archive_listing.h)
#[repr(C)]
struct ArchiveListing {
    format: *const c_char,
    entries: *mut glib::GArray,
    n_entries: c_uint,
    n_files: c_uint,
    n_dirs: c_uint,
    total_size: u64,
    total_packed: u64,
    incomplete: Gboolean,
    single: Gboolean,
    inner_name: *mut c_char,
    inner_size: i64,
    inner_head: *mut c_void,
    manifest: *mut c_char,
}

/// A string from GLib, freed with g_free() when dropped (NULL allowed)
pub(crate) struct GStr(pub(crate) *mut c_char);

impl GStr {
    pub(crate) fn ptr(&self) -> *const c_char {
        self.0
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        // SAFETY: NULL or a C string owned by self
        unsafe { glib::cstr(self.0) }.unwrap_or_default()
    }
}

impl Drop for GStr {
    fn drop(&mut self) {
        // SAFETY: NULL or a string of GLib, freed once
        unsafe { glib::g_free(self.0.cast()) }
    }
}

/// g_strdup_printf() into a GStr: the arguments are C values (pointers of
/// C strings, unsigned ints, doubles)
macro_rules! cprintf {
    ($format:expr $(, $arg:expr)* $(,)?) => {
        crate::preview::preview_formats::GStr(crate::glib::g_strdup_printf(($format).as_ptr() $(, $arg)*))
    };
}
pub(crate) use cprintf;

pub(crate) fn format_size(n: u64) -> GStr {
    // SAFETY: returns a new string
    GStr(unsafe { g_format_size(n) })
}

/// preview_doc_count()
pub(crate) fn count(n: u64) -> GStr {
    // SAFETY: returns a new string
    GStr(unsafe { preview_doc_count(n) })
}

/// g_set_error() of the GIO domain
pub(crate) unsafe fn set_error(error: *mut *mut c_void, code: c_int, message: *const c_char) {
    g_set_error_literal(error, g_io_error_quark(), code, message);
}

/// A table built then added to the document
pub(crate) struct Table(pub(crate) *mut pd::PreviewTable);

impl Table {
    pub(crate) fn new(n_cols: c_uint) -> Table {
        // SAFETY: returns a new table
        Table(unsafe { pd::preview_table_new(n_cols) })
    }

    pub(crate) unsafe fn header(&self, cells: &[*const c_char]) {
        pd::preview_table_set_header(self.0, cells.as_ptr());
    }

    pub(crate) unsafe fn row(&self, cells: &[*const c_char]) {
        pd::preview_table_add_row(self.0, cells.as_ptr(), cells.len() as c_uint);
    }
}

impl Drop for Table {
    fn drop(&mut self) {
        // SAFETY: the table of preview_table_new(), freed once
        unsafe { pd::preview_table_free(self.0) }
    }
}

/// g_file_get_contents() into a GStr and its length
pub(crate) unsafe fn get_contents(path: *const c_char, error: *mut *mut c_void) -> Option<(GStr, usize)> {
    let (mut data, mut len) = (null_mut(), 0);
    if g_file_get_contents(path, &mut data, &mut len, error) == 0 {
        return None;
    }
    Some((GStr(data), len))
}

#[no_mangle]
pub extern "C" fn preview_format_size(size: i64) -> *mut c_char {
    if size < 0 {
        glib::strdup(b"")
    } else {
        // SAFETY: returns a new string
        unsafe { g_format_size(size as u64) }
    }
}

fn size_text(size: i64) -> GStr {
    GStr(preview_format_size(size))
}

/// The bytes of a pointer and a length (none for NULL)
unsafe fn bytes<'a, T>(p: *const T, len: usize) -> &'a [u8] {
    if p.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(p.cast(), len)
    }
}

/// TRUE if the first bytes are an OpenDocument package (mimetype entry
/// first); the bytes hold NULs, so no string search
pub(crate) unsafe fn is_opendocument(input: &PreviewInput) -> bool {
    bytes(input.head, input.head_len).windows(34).any(|w| w == b"application/vnd.oasis.opendocument")
}

/// "Only the first … were read." for a text cut at PREVIEW_BYTES, else none
pub(crate) unsafe fn truncated_note(input: &PreviewInput) -> Option<GStr> {
    if input.text_truncated == 0 {
        return None;
    }
    let shown = format_size(input.text_len as u64);
    let total = size_text(input.size);
    Some(cprintf!(tr("Only the first %1$s of %2$s were read."), shown.ptr(), total.ptr()))
}

pub(crate) unsafe fn note_truncated_text(doc: *mut PreviewDoc, input: &PreviewInput) {
    if let Some(note) = truncated_note(input) {
        pd::preview_doc_note(doc, note.ptr());
    }
}

/// Append the text and spans of src to doc
pub(crate) unsafe fn append_doc(doc: *mut PreviewDoc, src: *mut PreviewDoc) {
    let base = pd::preview_doc_offset(doc);
    let text = &*fields(src).text;
    pd::preview_doc_append_len(doc, text.str, text.len as isize);
    for span in pd::spans(src) {
        if span.style != STYLE_FONT {
            pd::preview_doc_add_span(doc, base + span.start, base + span.end, span.style);
        }
    }
}

/// A binary format: its body under a "label · size" title
pub(crate) unsafe fn titled_body(input: &PreviewInput, label: *const c_char, body: *mut PreviewDoc) -> *mut PreviewDoc {
    let doc = mono_doc(false);
    let size = size_text(input.size);
    let subtitle = cprintf!(c"%s · %s", label, size.ptr());
    pd::preview_doc_title(doc, input.name, subtitle.ptr());
    append_doc(doc, body);
    doc
}

/// A document freed when dropped unless taken
pub(crate) struct Doc(pub(crate) *mut PreviewDoc);

impl Doc {
    pub(crate) fn new() -> Doc {
        // SAFETY: returns a new document
        Doc(unsafe { pd::preview_doc_new() })
    }

    pub(crate) fn take(mut self) -> *mut PreviewDoc {
        std::mem::replace(&mut self.0, null_mut())
    }
}

impl Drop for Doc {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: a document owned by self
            unsafe { pd::preview_doc_free(self.0) }
        }
    }
}

type BuildFn = unsafe fn(&PreviewInput, *mut c_void, *mut *mut c_void) -> *mut PreviewDoc;
type DataBuild = unsafe extern "C" fn(*mut PreviewDoc, *const c_char, usize, Gboolean, *const PreviewFold, *const c_char, *mut *mut c_void) -> Gboolean;

// --- CSV / TSV ---

const TABLE_MAX_ROWS: c_uint = 1000;
const TABLE_MAX_COLS: c_uint = 100;

unsafe fn build_csv(input: &PreviewInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    let sep = csv::csv_sniff_separator(input.text, input.text_len, input.name);
    let data = csv::csv_parse(input.text, input.text_len, sep, TABLE_MAX_ROWS + 1);
    let doc = build_csv_table(input, &*data, sep, error);
    csv::csv_data_free(data);
    doc
}

unsafe fn build_csv_table(input: &PreviewInput, data: &csv::CsvData, sep: c_char, error: *mut *mut c_void) -> *mut PreviewDoc {
    if data.n_rows == 0 {
        set_error(error, IO_ERROR_INVALID_DATA, tr("no rows").as_ptr());
        return null_mut();
    }
    let header = csv::csv_has_header(data) != 0;
    let n_cols = data.n_cols.min(TABLE_MAX_COLS);
    let body_rows = data.n_rows - header as c_uint;

    let doc = pd::preview_doc_new();
    let rows = count(body_rows as u64);
    let cols = count(data.n_cols as u64);
    let rows_text = cprintf!(ntr("%s row", "%s rows", body_rows as u64), rows.ptr());
    let cols_text = cprintf!(ntr("%s column", "%s columns", data.n_cols as u64), cols.ptr());
    let sep_name = g_dpgettext2(null(), c"csv separator".as_ptr(), csv::csv_separator_name(sep));
    // TRANSLATORS: "12 rows × 3 columns · comma-separated"
    let format = if input.text_truncated != 0 {
        tr("%1$s × %2$s · %3$s-separated (start of the file)\n")
    } else {
        tr("%1$s × %2$s · %3$s-separated\n")
    };
    preview_doc_appendf(doc, pd::STYLE_DIM, format.as_ptr(), rows_text.ptr(), cols_text.ptr(), sep_name);
    note_truncated_text(doc, input);
    pd::append(doc, b"\n");

    let table = Table::new(n_cols);
    preview_table_set_row_numbers(table.0, 1);
    let all = glib::ptr_array_items::<*mut c_char>(data.rows);
    let first = header as usize;
    if header {
        // The table reads n_cols header cells: a shorter first row ends with
        // empty ones (C read past its end)
        let first_row = all[0];
        let n = g_strv_length(first_row) as usize;
        let cells: Vec<*const c_char> = (0..n_cols as usize).map(|c| if c < n { *first_row.add(c) as *const c_char } else { null() }).collect();
        table.header(&cells);
    }
    for &cells in all.iter().skip(first).take(TABLE_MAX_ROWS as usize) {
        pd::preview_table_add_row(table.0, cells as *const *const c_char, g_strv_length(cells));
    }
    pd::preview_doc_add_table(doc, table.0);
    if body_rows > TABLE_MAX_ROWS {
        let shown = count(TABLE_MAX_ROWS as u64);
        let note = cprintf!(tr("\nShowing the first %s rows."), shown.ptr());
        pd::preview_doc_note(doc, note.ptr());
    }
    if data.n_cols > TABLE_MAX_COLS {
        pd::preview_doc_note(doc, tr("Showing the first 100 columns.").as_ptr());
    }
    doc
}

// --- JSON, XML, TOML, YAML ---

/// The data formats: summary line, truncation note, then the text (folds and paths)
fn data_builder_for(kind: c_int) -> Option<DataBuild> {
    match kind {
        kind::JSON => Some(json_view::json_view_build),
        kind::XML => Some(xml_view::xml_view_build),
        kind::TOML => Some(toml_view::toml_view_build),
        kind::YAML => Some(yaml_view::yaml_view_build),
        _ => None,
    }
}

/// The tree of the formats that show one (data_tree.h); their text view
/// above is then their raw view (m)
fn data_tree_builder_for(kind: c_int) -> Option<DataBuild> {
    match kind {
        kind::JSON => Some(json_view::json_view_build_tree),
        kind::XML => Some(xml_view::xml_view_build_tree),
        kind::YAML => Some(yaml_view::yaml_view_build_tree),
        kind::TOML => Some(toml_view::toml_view_build_tree),
        _ => None,
    }
}

unsafe fn build_data(input: &PreviewInput, error: *mut *mut c_void) -> *mut PreviewDoc {
    // The view input asks for: the tree, else the text
    let build = match data_tree_builder_for(input.kind) {
        Some(tree) if input.raw == 0 => tree,
        _ => match data_builder_for(input.kind) {
            Some(build) => build,
            None => return null_mut(),
        },
    };
    let note = truncated_note(input);
    let doc = Doc::new();
    let ok = build(doc.0, input.text, input.text_len, input.text_truncated, input.fold, note.as_ref().map_or(null(), GStr::ptr), error);
    if ok != 0 {
        doc.take()
    } else {
        null_mut()
    }
}

// --- Diff / patch ---

unsafe fn build_diff(input: &PreviewInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    let doc = mono_doc(false);
    note_truncated_text(doc, input);
    if diff_view::diff_view_append(doc, input.text, input.text_len) == 0 {
        pd::preview_doc_free(doc);
        set_error(error, IO_ERROR_INVALID_DATA, tr("no file changes found").as_ptr());
        return null_mut();
    }
    doc
}

// --- Archives ---

const ARCHIVE_MAX_ENTRIES: c_uint = 1000;

/// "2026-10-29 10:00" (utc: the time is already local, as in ZIP files)
unsafe fn format_time(t: i64, utc: bool) -> GStr {
    if t < 0 {
        return GStr(glib::strdup(b""));
    }
    let dt = if utc { g_date_time_new_from_unix_utc(t) } else { glib::g_date_time_new_from_unix_local(t) };
    if dt.is_null() {
        return GStr(glib::strdup(b""));
    }
    let s = g_date_time_format(dt, c"%Y-%m-%d %H:%M".as_ptr());
    glib::g_date_time_unref(dt);
    GStr(s)
}

unsafe fn format_percent_saved(packed: u64, size: u64) -> Option<GStr> {
    if size == 0 || packed > size {
        return None;
    }
    Some(cprintf!(tr("%.0f %% saved"), 100.0 * (size - packed) as f64 / size as f64))
}

/// Decompressed content of a single compressed file: its own structured
/// preview (CSV, JSON, log...), its text, or a hex dump
unsafe fn append_inner_content(doc: *mut PreviewDoc, gbytes: *mut c_void, inner_name: *const c_char, outer_name: *const c_char, inner_size: i64) {
    let mut len = 0;
    let data = g_bytes_get_data(gbytes, &mut len).cast::<u8>();
    let content = bytes(data, len);
    pd::preview_doc_section(doc, tr("Content").as_ptr());
    // "notes.csv.gz" names "notes.csv" when the header has no name
    let mut name = glib::cstr(if inner_name.is_null() { outer_name } else { inner_name }).unwrap_or_default().to_vec();
    if inner_name.is_null() {
        if let Some(dot) = name.iter().rposition(|&c| c == b'.').filter(|&i| i > 0) {
            name.truncate(dot);
        }
    }
    let name = glib::cstring(&name);
    let sniff = len.min(SNIFF_BYTES);
    let text = len > 0 && file_content_is_text(data, sniff) != 0;
    let kind = file_kind_detect(name.as_ptr(), data, sniff);
    if text && kind != kind::ARCHIVE && file_kind_is_text(kind) != 0 && preview_format_has_builder(kind) != 0 {
        let utf8 = GStr(glib::g_utf8_make_valid(data.cast(), len as isize));
        let utf8_len = utf8.bytes().len();
        let inner_input = PreviewInput {
            path: null(),
            name: name.as_ptr(),
            size: inner_size,
            kind,
            head: utf8.ptr().cast(),
            head_len: utf8_len.min(SNIFF_BYTES),
            text: utf8.ptr(),
            text_len: utf8_len,
            text_truncated: (inner_size > len as i64) as Gboolean,
            page: 0,
            fold: null(),
            raw: 0,
            zoom: 0.0,
            whole: 0,
        };
        let inner = Doc(preview_format_build(&inner_input, null_mut(), null_mut()));
        drop(utf8);
        if !inner.0.is_null() && fields(inner.0).format == DOC_TEXT {
            append_doc(doc, inner.0);
            return;
        }
    }
    if len == 0 {
        pd::preview_doc_note(doc, tr("(empty)").as_ptr());
    } else if text {
        pd::append(doc, content);
        pd::append(doc, b"\n");
    } else {
        let hex = Doc(preview_format_hex_dump(c"".as_ptr(), kind::BINARY, -1, data, len.min(4096), null()));
        // Skip the header line of the hex dump
        let dump = pd::text(hex.0);
        let body = dump.windows(2).position(|w| w == b"\n\n").map_or(dump, |i| &dump[i + 2..]);
        pd::append(doc, body);
    }
}

unsafe fn build_archive(input: &PreviewInput, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    let mut err = null_mut();
    let l = archive_list(input.path, ARCHIVE_MAX_ENTRIES, cancellable, &mut err);
    let format = if l.is_null() { archive_listing_format_name(input.head, input.head_len) } else { (*l).format };
    if l.is_null() && (format.is_null() || g_error_matches(err, g_io_error_quark(), IO_ERROR_NOT_SUPPORTED) == 0) {
        g_propagate_error(error, err);
        return null_mut();
    }
    let doc = mono_doc(false);
    let size = size_text(input.size);
    let format_text = GStr(archive_listing_format_label(format));
    let subtitle = cprintf!(c"%s · %s", format_text.ptr(), size.ptr());
    *subtitle.0 = g_ascii_toupper(*subtitle.0);
    pd::preview_doc_title(doc, input.name, subtitle.ptr());
    if l.is_null() {
        g_clear_error(&mut err);
        pd::preview_doc_note(doc, tr("Listing the content of this format is not supported yet.").as_ptr());
        return doc;
    }
    archive_fields(doc, input, &*l);
    archive_listing_free(l);
    doc
}

unsafe fn archive_fields(doc: *mut PreviewDoc, input: &PreviewInput, l: &ArchiveListing) {
    if l.single != 0 {
        pd::preview_doc_field(doc, tr("Original name").as_ptr(), l.inner_name);
        if l.inner_size >= 0 {
            let inner = format_size(l.inner_size as u64);
            pd::preview_doc_field(doc, tr("Original size").as_ptr(), inner.ptr());
            let saved = if input.size >= 0 { format_percent_saved(input.size as u64, l.inner_size as u64) } else { None };
            pd::preview_doc_field(doc, tr("Compression").as_ptr(), saved.as_ref().map_or(null(), GStr::ptr));
        }
        append_inner_content(doc, l.inner_head, l.inner_name, input.name, l.inner_size);
        return;
    }

    let files = count(l.n_files as u64);
    let files_text = cprintf!(ntr("%s file", "%s files", l.n_files as u64), files.ptr());
    let dirs_text = cprintf!(ntr("%u folder", "%u folders", l.n_dirs as u64), l.n_dirs);
    // TRANSLATORS: "12 files, 3 folders"
    let contents = cprintf!(if l.incomplete != 0 { tr("at least %1$s, %2$s") } else { tr("%1$s, %2$s") }, files_text.ptr(), dirs_text.ptr());
    pd::preview_doc_field(doc, tr("Contents").as_ptr(), contents.ptr());
    let unpacked = format_size(l.total_size);
    pd::preview_doc_field(doc, tr("Unpacked").as_ptr(), unpacked.ptr());
    let zip = glib::cstr(l.format).unwrap_or_default().starts_with(b"ZIP");
    if zip {
        let saved = format_percent_saved(l.total_packed, l.total_size);
        pd::preview_doc_field(doc, tr("Compression").as_ptr(), saved.as_ref().map_or(null(), GStr::ptr));
    }
    if let Some(manifest) = glib::cstr(l.manifest) {
        const KEYS: [&[u8]; 5] = [b"Main-Class", b"Implementation-", b"Bundle-Name", b"Bundle-Version", b"Automatic-Module-Name"];
        for line in manifest.split(|&c| c == b'\n') {
            let Some(colon) = line.windows(2).position(|w| w == b": ") else { continue };
            if KEYS.iter().any(|k| line.starts_with(k)) {
                pd::preview_doc_field(doc, glib::cstring(&line[..colon]).as_ptr(), glib::cstring(&line[colon + 2..]).as_ptr());
            }
        }
    }
    pd::append(doc, b"\n");
    archive_table(doc, l, zip);
}

unsafe fn archive_table(doc: *mut PreviewDoc, l: &ArchiveListing, zip: bool) {
    let n_cols = if zip { 4 } else { 3 };
    let table = Table::new(n_cols);
    let (name, size, packed, modified) = (tr("Name"), tr("Size"), tr("Packed"), tr("Modified"));
    if zip {
        table.header(&[name.as_ptr(), size.as_ptr(), packed.as_ptr(), modified.as_ptr()]);
    } else {
        table.header(&[name.as_ptr(), size.as_ptr(), modified.as_ptr()]);
    }
    pd::preview_table_set_right_aligned(table.0, 1);
    if zip {
        pd::preview_table_set_right_aligned(table.0, 2);
    }
    pd::preview_table_set_max_cell_width(table.0, 80);
    let entries = glib::array_items::<ArchiveEntry>(l.entries);
    for e in entries {
        let name = if !e.link.is_null() {
            cprintf!(c"%s → %s", e.path, e.link)
        } else if e.encrypted != 0 {
            cprintf!(tr("%s (encrypted)"), e.path)
        } else {
            GStr(glib::g_strdup(e.path))
        };
        let dir = e.kind == ARCHIVE_ENTRY_DIR;
        let esize = if dir { GStr(glib::strdup(b"")) } else { format_size(e.size) };
        let packed = if dir || e.packed < 0 { GStr(glib::strdup(b"")) } else { format_size(e.packed as u64) };
        let mtime = format_time(e.mtime, zip);
        if zip {
            table.row(&[name.ptr(), esize.ptr(), packed.ptr(), mtime.ptr()]);
        } else {
            table.row(&[name.ptr(), esize.ptr(), mtime.ptr()]);
        }
    }
    pd::preview_doc_add_table(doc, table.0);
    if l.n_entries as usize > entries.len() || l.incomplete != 0 {
        let shown = count(entries.len() as u64);
        let format = if l.incomplete != 0 { tr("\nShowing the first %s entries (the archive was not read to the end).") } else { tr("\nShowing the first %s entries.") };
        let note = cprintf!(format, shown.ptr());
        pd::preview_doc_note(doc, note.ptr());
    }
}

// --- Calendars, contacts, desktop entries ---

type CardAppend = unsafe extern "C" fn(*mut PreviewDoc, *const c_char, usize) -> Gboolean;

unsafe fn build_cards(input: &PreviewInput, append: CardAppend, error: *mut *mut c_void) -> *mut PreviewDoc {
    let doc = pd::preview_doc_new();
    pd::set_monospace(doc);
    note_truncated_text(doc, input);
    if append(doc, input.text, input.text_len) == 0 {
        pd::preview_doc_free(doc);
        set_error(error, IO_ERROR_INVALID_DATA, tr("nothing to show").as_ptr());
        return null_mut();
    }
    doc
}

unsafe fn build_calendar(input: &PreviewInput, _c: *mut c_void, e: *mut *mut c_void) -> *mut PreviewDoc {
    build_cards(input, card_view::card_view_append_calendar, e)
}

unsafe fn build_contacts(input: &PreviewInput, _c: *mut c_void, e: *mut *mut c_void) -> *mut PreviewDoc {
    build_cards(input, card_view::card_view_append_contacts, e)
}

unsafe fn build_desktop(input: &PreviewInput, _c: *mut c_void, e: *mut *mut c_void) -> *mut PreviewDoc {
    build_cards(input, card_view::card_view_append_desktop, e)
}

// --- Logs ---

/// Bytes read from the end of a log larger than what the viewer read
const LOG_TAIL_BYTES: usize = 256 * 1024;

/// Last bytes of a file, starting at a line start, as valid UTF-8; none if
/// it cannot be read
fn read_tail(path: &[u8], size: i64, max: usize) -> Option<GStr> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(glib::path_from_bytes(path)).ok()?;
    let from = if size > max as i64 { size - max as i64 } else { 0 };
    let mut data = Vec::with_capacity(max);
    if from >= 0 && file.seek(SeekFrom::Start(from as u64)).is_ok() {
        let _ = file.take(max as u64).read_to_end(&mut data);
    }
    let skip = if from > 0 { data.iter().position(|&c| c == b'\n').map_or(0, |i| i + 1) } else { 0 };
    let rest = &data[skip..];
    // SAFETY: rest holds rest.len() bytes
    Some(GStr(unsafe { glib::g_utf8_make_valid(rest.as_ptr().cast(), rest.len() as isize) }))
}

unsafe fn build_log(input: &PreviewInput, _cancellable: *mut c_void, _error: *mut *mut c_void) -> *mut PreviewDoc {
    let tail = if input.text_truncated != 0 && !input.path.is_null() {
        read_tail(glib::cstr(input.path).unwrap_or_default(), input.size, LOG_TAIL_BYTES)
    } else {
        None
    };
    let (text, len) = match &tail {
        Some(t) => (t.ptr(), t.bytes().len()),
        None => (input.text, input.text_len),
    };
    let body = Doc::new();
    let mut stats = log_view::LogStats::default();
    log_view::log_view_append(body.0, text, len, &mut stats);
    let doc = mono_doc(false);
    fields(doc).scroll_to_end = 1;
    let lines = count(stats.lines as u64);
    let start = pd::preview_doc_offset(doc);
    let format = if tail.is_some() || input.text_truncated != 0 {
        ntr("last %s line", "last %s lines", stats.lines as u64)
    } else {
        ntr("%s line", "%s lines", stats.lines as u64)
    };
    preview_doc_appendf(doc, pd::STYLE_PLAIN, format.as_ptr(), lines.ptr());
    pd::preview_doc_add_span(doc, start, pd::preview_doc_offset(doc), pd::STYLE_DIM);
    if stats.errors > 0 {
        pd::preview_doc_append(doc, pd::STYLE_DIM, c" · ".as_ptr());
        preview_doc_appendf(doc, pd::STYLE_ERROR, ntr("%u error", "%u errors", stats.errors as u64).as_ptr(), stats.errors);
    }
    if stats.warnings > 0 {
        pd::preview_doc_append(doc, pd::STYLE_DIM, c" · ".as_ptr());
        preview_doc_appendf(doc, pd::STYLE_WARNING, ntr("%u warning", "%u warnings", stats.warnings as u64).as_ptr(), stats.warnings);
    }
    pd::append(doc, b"\n");
    if let Some(tail) = &tail {
        let shown = format_size(tail.bytes().len() as u64);
        let total = size_text(input.size);
        let note = cprintf!(tr("Showing the end of the file: the last %1$s of %2$s."), shown.ptr(), total.ptr());
        pd::preview_doc_note(doc, note.ptr());
    } else {
        note_truncated_text(doc, input);
    }
    pd::append(doc, b"\n");
    append_doc(doc, body.0);
    doc
}

// --- Registry ---

fn builder_for(kind: c_int) -> Option<BuildFn> {
    Some(match kind {
        kind::EXECUTABLE => docs::build_elf,
        kind::DOCUMENT => docs::build_document,
        kind::CSV => build_csv,
        kind::DIFF => build_diff,
        kind::ARCHIVE => build_archive,
        kind::CERTIFICATE => docs::build_certificate,
        kind::CALENDAR => build_calendar,
        kind::CONTACT => build_contacts,
        kind::DESKTOP => build_desktop,
        kind::LOG => build_log,
        kind::FONT => docs::build_font,
        kind::MANPAGE => docs::build_manpage,
        kind::NOTEBOOK => docs::build_notebook,
        kind::SPREADSHEET => docs::build_spreadsheet,
        kind::PRESENTATION => docs::build_presentation,
        kind::EBOOK => docs::build_ebook,
        kind::RTF => docs::build_rtf,
        kind::OLE => docs::build_ole,
        kind::MAIL => docs::build_mail,
        kind::DATABASE => docs::build_database,
        kind::TRANSLATION => docs::build_translation,
        kind::CLASS => docs::build_class,
        kind::WASM => docs::build_wasm,
        kind::TORRENT => docs::build_torrent,
        kind::PYC => docs::build_pyc,
        kind::TFM => docs::build_tfm,
        kind::PCAP => docs::build_pcap,
        kind::PARQUET => docs::build_parquet,
        _ => return None,
    })
}

#[no_mangle]
pub extern "C" fn preview_format_has_builder(kind: c_int) -> Gboolean {
    (builder_for(kind).is_some() || data_builder_for(kind).is_some()) as Gboolean
}

#[no_mangle]
pub extern "C" fn preview_format_has_raw_builder(kind: c_int) -> Gboolean {
    // Word and OpenDocument text: pages / text
    (data_tree_builder_for(kind).is_some() || kind == kind::DOCUMENT || kind == kind::OLE) as Gboolean
}

/// # Safety
/// `input` is a PreviewInput.
#[no_mangle]
pub unsafe extern "C" fn preview_format_reads_file(input: *const PreviewInput) -> Gboolean {
    let input = &*input;
    let cut = input.text.is_null() || input.text_truncated != 0;
    (input.kind == kind::MAIL || (cut && matches!(input.kind, kind::LOG | kind::RTF | kind::NOTEBOOK))) as Gboolean
}

/// # Safety
/// `input` is a PreviewInput; `cancellable` NULL or a GCancellable; `error`
/// NULL or a GError** to fill.
#[no_mangle]
pub unsafe extern "C" fn preview_format_build(input: *const PreviewInput, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    let input = &*input;
    match builder_for(input.kind) {
        Some(build) => build(input, cancellable, error),
        None if data_builder_for(input.kind).is_some() => build_data(input, error),
        None => {
            set_error(error, IO_ERROR_NOT_SUPPORTED, tr("no preview for this format yet").as_ptr());
            null_mut()
        }
    }
}

/// # Safety
/// `path` and `name` are C strings; `cancellable` NULL or a GCancellable;
/// `kind` NULL or a FileKind to fill; `error` NULL or a GError** to fill.
#[no_mangle]
pub unsafe extern "C" fn preview_format_build_file(
    path: *const c_char,
    name: *const c_char,
    text_limit: usize,
    raw: Gboolean,
    cancellable: *mut c_void,
    kind: *mut c_int,
    error: *mut *mut c_void,
) -> *mut PreviewDoc {
    let file = g_file_new_for_path(path);
    let stream = g_file_read(file, cancellable, error);
    glib::g_object_unref(file);
    if stream.is_null() {
        return null_mut();
    }
    let size = std::fs::metadata(glib::path_from_bytes(glib::cstr(path).unwrap_or_default())).map_or(-1, |m| m.len() as i64);
    let cap = text_limit.max(SNIFF_BYTES);
    let mut data = vec![0u8; cap + 1];
    let mut len = 0;
    let mut ok = g_input_stream_read_all(stream, data.as_mut_ptr().cast(), SNIFF_BYTES, &mut len, cancellable, error) != 0;
    let mut input = PreviewInput {
        path,
        name,
        size,
        kind: 0,
        head: null(),
        head_len: 0,
        text: null(),
        text_len: 0,
        text_truncated: 0,
        page: 0,
        fold: null(),
        raw,
        zoom: 0.0,
        whole: 0,
    };
    let mut is_text = false;
    if ok {
        input.kind = file_kind_detect(name, data.as_ptr(), len);
        input.head = data.as_ptr();
        input.head_len = len;
        if !kind.is_null() {
            *kind = input.kind;
        }
        is_text = file_content_is_text(data.as_ptr(), len) != 0;
        if is_text && len == SNIFF_BYTES && cap > len {
            let mut more = 0;
            ok = g_input_stream_read_all(stream, data.as_mut_ptr().add(len).cast(), cap - len, &mut more, cancellable, error) != 0;
            len += more;
        }
    }
    glib::g_object_unref(stream);
    if !ok {
        return null_mut();
    }
    let text = if is_text {
        let text = GStr(crate::core::text_encoding::text_encoding_to_utf8(data.as_ptr().cast(), len, null_mut()));
        input.text = text.ptr();
        input.text_len = text.bytes().len();
        input.text_truncated = (size > len as i64) as Gboolean;
        Some(text)
    } else {
        None
    };
    let doc = preview_format_build(&input, cancellable, error);
    drop(text);
    doc
}

// --- Hex dump ---

/// # Safety
/// `name` is a C string or NULL; `data` holds `len` bytes; `reason` NULL or
/// a C string.
#[no_mangle]
pub unsafe extern "C" fn preview_format_hex_dump(name: *const c_char, kind: c_int, size: i64, data: *const u8, len: usize, reason: *const c_char) -> *mut PreviewDoc {
    let doc = mono_doc(false);
    let size_str = size_text(size);
    let label = file_kind_label(kind);
    let mut header = if kind == kind::BINARY || label.is_null() {
        tr("[ Binary file ]").into_bytes()
    } else {
        // TRANSLATORS: %s is a file kind, e.g. "Archive"
        cprintf!(tr("[ %s file ]"), g_dpgettext2(null(), c"file kind".as_ptr(), label)).bytes().to_vec()
    };
    header.extend_from_slice(cprintf!(c" %s (%s)\n", name, size_str.ptr()).bytes());
    if !reason.is_null() {
        let format = if kind == kind::BINARY { tr("Cannot show the file: %s.\n") } else { tr("Cannot show the content: %s.\n") };
        header.extend_from_slice(cprintf!(format, reason).bytes());
    }
    if size >= 0 && (len as i64) < size {
        let shown = format_size(len as u64);
        header.extend_from_slice(cprintf!(tr("Showing the first %s.\n"), shown.ptr()).bytes());
    }
    header.push(b'\n');
    pd::preview_doc_append(doc, pd::STYLE_DIM, glib::cstring(&header).as_ptr());
    if len == 0 {
        return doc;
    }
    let dump = GStr(hex_dump::hex_dump_format(data, len, 0));
    // Every dump line has the same layout (see hex_dump.h)
    let dump = dump.bytes();
    let mut lines: Vec<&[u8]> = dump.split(|&c| c == b'\n').collect();
    if dump.is_empty() || dump.ends_with(b"\n") {
        lines.pop();
    }
    for line in lines {
        let start = pd::preview_doc_offset(doc);
        pd::append(doc, line);
        if line.len() >= HEX_LINE_WIDTH {
            pd::preview_doc_add_span(doc, start, start + HEX_OFFSET_WIDTH, pd::STYLE_DIM);
            pd::preview_doc_add_span(doc, start + HEX_ASCII_COLUMN, start + HEX_LINE_WIDTH as c_int, STYLE_STRING);
        }
        pd::append(doc, b"\n");
    }
    doc
}

/// The kinds of the PreviewDoc formats the builders return
pub(crate) const SOURCE_HTML: c_int = DOC_HTML;
pub(crate) const SOURCE_MARKDOWN: c_int = DOC_MARKDOWN;

/// preview_doc_new_source() of a string built in Rust
pub(crate) unsafe fn new_source(format: c_int, source: &[u8]) -> *mut PreviewDoc {
    preview_doc_new_source(format, glib::strdup(source))
}

/// preview_doc_new_source() of a string of GLib (taken)
pub(crate) unsafe fn new_source_take(format: c_int, source: *mut c_char) -> *mut PreviewDoc {
    if source.is_null() {
        null_mut()
    } else {
        preview_doc_new_source(format, source)
    }
}


/// The PreviewDoc fields the document builders set
pub(crate) unsafe fn set_label_width(doc: *mut PreviewDoc, width: c_int) {
    fields(doc).label_width = width;
}

pub(crate) unsafe fn set_pages(doc: *mut PreviewDoc, pages: c_uint) {
    fields(doc).pages = pages;
}

/// A new document in a monospace font, not wrapped
pub(crate) unsafe fn new_mono() -> *mut PreviewDoc {
    mono_doc(false)
}
