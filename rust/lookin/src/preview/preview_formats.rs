//! The structured previews of the file formats (preview/preview_formats.rs):
//! one builder per FileKind turns the start of a file (or the file) into a
//! PreviewDoc; the hex dump of the files without one.

use crate::formats::archive_listing::{archive_list, archive_listing_format_label, archive_listing_format_name, ArchiveListing};
use crate::preview::preview_doc::{self as pd, PreviewDoc, PreviewFold};
use crate::formats::{card_view, csv, diff_view, hex_dump, json_view, log_view, toml_view, xml_view, yaml_view};
use crate::gettext::{ntr, tr};
use crate::glib::{self, Gboolean, GPtrArray, GString};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use gtk4::gio;
use gtk4::glib::translate::{from_glib_full, ToGlibPtr};
use gtk4::prelude::{FileExt, InputStreamExtManual};
use std::ptr::{null, null_mut};
use crate::core::file_types::{file_content_is_text, file_kind_detect, file_kind_is_text, file_kind_label};
use crate::preview::preview_doc::{preview_doc_count, preview_doc_new_source};

#[path = "preview_formats_docs.rs"]
mod docs;

/// FileKind (core/file_types.rs)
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
use gtk4::gio::ffi::G_IO_ERROR_NOT_SUPPORTED as IO_ERROR_NOT_SUPPORTED;
use gtk4::gio::ffi::G_IO_ERROR_INVALID_DATA as IO_ERROR_INVALID_DATA;
/// HEX_DUMP_OFFSET_WIDTH, HEX_DUMP_ASCII_COLUMN, HEX_DUMP_LINE_WIDTH (hex_dump.rs)
const HEX_OFFSET_WIDTH: c_int = 8;
const HEX_ASCII_COLUMN: c_int = 60;
const HEX_LINE_WIDTH: usize = 78;
/// FILE_SNIFF_BYTES (file_types.rs)
const SNIFF_BYTES: usize = 4096;
/// PREVIEW_FORMAT_MAX_TEXT
const MAX_TEXT: usize = 256 * 1024;

/// What a structured preview is built from
pub struct PreviewInput<'a> {
    /// The file to read (a local copy of a remote file)
    pub path: &'a CStr,
    pub name: &'a CStr,
    /// In bytes, -1 when unknown
    pub size: i64,
    /// FileKind
    pub kind: c_int,
    /// Its first bytes (up to FILE_SNIFF_BYTES)
    pub head: &'a [u8],
    /// Its text, valid UTF-8, when it was read as text
    pub text: Option<&'a CStr>,
    /// The text is cut (PREVIEW_BYTES)
    pub text_truncated: bool,
    /// The page shown (documents)
    pub page: c_uint,
    /// The blocks opened or folded by the user
    pub fold: Option<&'a PreviewFold>,
    /// The source, not the rendered document
    pub raw: bool,
    pub zoom: f64,
    /// Every page, not one
    pub whole: bool,
}

impl PreviewInput<'_> {
    /// The input of the builders
    fn to_raw(&self) -> RawInput {
        RawInput {
            path: self.path.as_ptr(),
            name: self.name.as_ptr(),
            size: self.size,
            kind: self.kind,
            head: self.head.as_ptr(),
            head_len: self.head.len(),
            text: self.text.map_or(null(), CStr::as_ptr),
            text_len: self.text.map_or(0, |t| t.to_bytes().len()),
            text_truncated: self.text_truncated as Gboolean,
            page: self.page,
            fold: self.fold.map_or(null(), |f| f as *const PreviewFold),
            raw: self.raw as Gboolean,
            zoom: self.zoom,
            whole: self.whole as Gboolean,
        }
    }
}

/// What a builder reads: the pointers of a PreviewInput (path NULL for a
/// text decompressed in memory)
pub(crate) struct RawInput {
    pub(crate) path: *const c_char,
    pub(crate) name: *const c_char,
    pub(crate) size: i64,
    pub(crate) kind: c_int,
    pub(crate) head: *const u8,
    pub(crate) head_len: usize,
    pub(crate) text: *const c_char,
    pub(crate) text_len: usize,
    pub(crate) text_truncated: Gboolean,
    pub(crate) page: c_uint,
    pub(crate) fold: *const PreviewFold,
    pub(crate) raw: Gboolean,
    pub(crate) zoom: f64,
    pub(crate) whole: Gboolean,
}

/// The fields of PreviewDoc up to pages (preview_doc.rs)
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
    fn g_file_get_contents(path: *const c_char, contents: *mut *mut c_char, len: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn g_ascii_toupper(c: c_char) -> c_char;
    fn g_date_time_new_from_unix_utc(t: i64) -> *mut glib::GDateTime;
    fn g_date_time_format(datetime: *mut glib::GDateTime, format: *const c_char) -> *mut c_char;
}

use crate::formats::archive_listing::ARCHIVE_ENTRY_DIR;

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

/// preview_doc_appendf() (inline in its C header): the text formatted, then
/// appended in style
macro_rules! appendf {
    ($doc:expr, $style:expr, $format:expr $(, $arg:expr)* $(,)?) => {{
        let text = crate::preview::preview_formats::GStr(crate::glib::g_strdup_printf($format $(, $arg)*));
        crate::preview::preview_doc::preview_doc_append($doc, $style, text.ptr());
    }};
}
pub(crate) use appendf;

pub(crate) fn format_size(n: u64) -> GStr {
    // SAFETY: returns a new string
    GStr(unsafe { g_format_size(n) })
}

/// preview_doc_count()
pub(crate) fn count(n: u64) -> GStr {
    GStr(preview_doc_count(n))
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
        Table(pd::preview_table_new(n_cols))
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

/// The size for people ("1.2 MB"), empty when unknown
fn size_text(size: i64) -> GStr {
    if size < 0 {
        GStr(glib::strdup(b""))
    } else {
        format_size(size as u64)
    }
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
pub(crate) unsafe fn is_opendocument(input: &RawInput) -> bool {
    bytes(input.head, input.head_len).windows(34).any(|w| w == b"application/vnd.oasis.opendocument")
}

/// "Only the first … were read." for a text cut at PREVIEW_BYTES, else none
pub(crate) unsafe fn truncated_note(input: &RawInput) -> Option<GStr> {
    if input.text_truncated == 0 {
        return None;
    }
    let shown = format_size(input.text_len as u64);
    let total = size_text(input.size);
    Some(cprintf!(tr("Only the first %1$s of %2$s were read."), shown.ptr(), total.ptr()))
}

pub(crate) unsafe fn note_truncated_text(doc: *mut PreviewDoc, input: &RawInput) {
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
pub(crate) unsafe fn titled_body(input: &RawInput, label: *const c_char, body: *mut PreviewDoc) -> *mut PreviewDoc {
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
        Doc(pd::preview_doc_new())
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

type BuildFn = unsafe fn(&RawInput, *mut c_void, *mut *mut c_void) -> *mut PreviewDoc;
/// A data builder: the document of text (cut: not read to its end) with its
/// fold state and note, or the error
type SafeDataBuild = fn(&mut pd::DocWriter, &[u8], bool, Option<&PreviewFold>, Option<&[u8]>) -> Result<(), Vec<u8>>;

type DataBuild = SafeDataBuild;

// --- CSV / TSV ---

const TABLE_MAX_ROWS: c_uint = 1000;
const TABLE_MAX_COLS: c_uint = 100;

unsafe fn build_csv(input: &RawInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    let text = bytes(input.text, input.text_len);
    let sep = csv::csv_sniff_separator(text, glib::cstr(input.name));
    let data = csv::csv_parse(text, sep, TABLE_MAX_ROWS + 1);
    build_csv_table(input, &data, sep, error)
}

unsafe fn build_csv_table(input: &RawInput, data: &csv::CsvData, sep: u8, error: *mut *mut c_void) -> *mut PreviewDoc {
    if data.n_rows == 0 {
        set_error(error, IO_ERROR_INVALID_DATA, tr("no rows").as_ptr());
        return null_mut();
    }
    let header = csv::csv_has_header(data);
    let n_cols = data.n_cols.min(TABLE_MAX_COLS);
    let body_rows = data.n_rows - header as c_uint;

    let doc = pd::preview_doc_new();
    let rows = count(body_rows as u64);
    let cols = count(data.n_cols as u64);
    let rows_text = cprintf!(ntr("%s row", "%s rows", body_rows as u64), rows.ptr());
    let cols_text = cprintf!(ntr("%s column", "%s columns", data.n_cols as u64), cols.ptr());
    let sep_name = g_dpgettext2(null(), c"csv separator".as_ptr(), csv::csv_separator_name(sep).as_ptr());
    // TRANSLATORS: "12 rows × 3 columns · comma-separated"
    let format = if input.text_truncated != 0 {
        tr("%1$s × %2$s · %3$s-separated (start of the file)\n")
    } else {
        tr("%1$s × %2$s · %3$s-separated\n")
    };
    appendf!(doc, pd::STYLE_DIM, format.as_ptr(), rows_text.ptr(), cols_text.ptr(), sep_name);
    note_truncated_text(doc, input);
    pd::append(doc, b"\n");

    let mut table = pd::DocTable::new(n_cols);
    table.set_row_numbers(true);
    let all = &data.rows;
    let first = header as usize;
    if header {
        // The table reads n_cols header cells: a shorter first row ends with
        // empty ones (C read past its end)
        let cells = &all[0][..all[0].len().min(n_cols as usize)];
        table.set_header(cells);
    }
    for cells in all.iter().skip(first).take(TABLE_MAX_ROWS as usize) {
        table.add_row(cells);
    }
    pd::DocWriter::from_raw(doc).add_table(&table);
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
        kind::JSON => Some(json_view::json_view_build as DataBuild),
        kind::XML => Some(xml_view::xml_view_build as DataBuild),
        kind::TOML => Some(toml_view::toml_view_build as DataBuild),
        kind::YAML => Some(yaml_view::yaml_view_build as DataBuild),
        _ => None,
    }
}

/// The tree of the formats that show one (data_tree.rs); their text view
/// above is then their raw view (m)
fn data_tree_builder_for(kind: c_int) -> Option<DataBuild> {
    match kind {
        kind::JSON => Some(json_view::json_view_build_tree as DataBuild),
        kind::XML => Some(xml_view::xml_view_build_tree as DataBuild),
        kind::YAML => Some(yaml_view::yaml_view_build_tree as DataBuild),
        kind::TOML => Some(toml_view::toml_view_build_tree as DataBuild),
        _ => None,
    }
}

unsafe fn build_data(input: &RawInput, error: *mut *mut c_void) -> *mut PreviewDoc {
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
    let text = bytes(input.text, input.text_len);
    let ok = match build(&mut pd::DocWriter::from_raw(doc.0), text, input.text_truncated != 0, input.fold.as_ref(), note.as_ref().map(GStr::bytes)) {
        Ok(()) => 1,
        Err(message) => {
            // Empty: no error was recorded
            if !message.is_empty() {
                set_error(error, IO_ERROR_INVALID_DATA, glib::cstring(&message).as_ptr());
            }
            0
        }
    };
    if ok != 0 {
        doc.take()
    } else {
        null_mut()
    }
}

// --- Diff / patch ---

unsafe fn build_diff(input: &RawInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    let doc = mono_doc(false);
    note_truncated_text(doc, input);
    if !diff_view::diff_view_append(&mut pd::DocWriter::from_raw(doc), bytes(input.text, input.text_len)) {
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
unsafe fn append_inner_content(doc: *mut PreviewDoc, content: &[u8], inner_name: *const c_char, outer_name: *const c_char, inner_size: i64) {
    let len = content.len();
    let data = content.as_ptr();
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
    let text = len > 0 && file_content_is_text(&content[..sniff]);
    let kind = file_kind_detect(name.as_bytes(), &content[..sniff]);
    if text && kind != kind::ARCHIVE && file_kind_is_text(kind) && preview_format_has_builder(kind) {
        let utf8 = GStr(glib::g_utf8_make_valid(data.cast(), len as isize));
        let utf8_len = utf8.bytes().len();
        let inner_input = RawInput {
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
        let inner = Doc(build_raw(&inner_input, null_mut(), null_mut()));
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
        let hex = Doc(preview_format_hex_dump(b"", kind::BINARY, -1, bytes(data, len.min(4096)), None).into_raw());
        // Skip the header line of the hex dump
        let dump = pd::text(hex.0);
        let body = dump.windows(2).position(|w| w == b"\n\n").map_or(dump, |i| &dump[i + 2..]);
        pd::append(doc, body);
    }
}

unsafe fn build_archive(input: &RawInput, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    use gtk4::glib::translate::from_glib_none;
    let cancellable: Option<gtk4::gio::Cancellable> = from_glib_none(cancellable.cast::<gtk4::gio::ffi::GCancellable>());
    let listing = archive_list(glib::cstr(input.path).unwrap_or_default(), ARCHIVE_MAX_ENTRIES, cancellable.as_ref());
    let format = match &listing {
        Ok(l) => Some(l.format.clone()),
        Err(_) => archive_listing_format_name(bytes(input.head, input.head_len)).map(std::ffi::CStr::to_owned),
    };
    let format = match (format, &listing) {
        (Some(f), Ok(_)) => f,
        (Some(f), Err(e)) if e.matches(gtk4::gio::IOErrorEnum::NotSupported) => f,
        (_, Err(e)) => {
            glib::set_gerror(error, e.clone());
            return null_mut();
        }
        (None, Ok(l)) => l.format.clone(),
    };
    let doc = mono_doc(false);
    let size = size_text(input.size);
    let format_text = glib::cstring(&archive_listing_format_label(&format));
    let subtitle = cprintf!(c"%s · %s", format_text.as_ptr(), size.ptr());
    *subtitle.0 = g_ascii_toupper(*subtitle.0);
    pd::preview_doc_title(doc, input.name, subtitle.ptr());
    let Ok(l) = listing else {
        pd::preview_doc_note(doc, tr("Listing the content of this format is not supported yet.").as_ptr());
        return doc;
    };
    archive_fields(doc, input, &l);
    doc
}

unsafe fn archive_fields(doc: *mut PreviewDoc, input: &RawInput, l: &ArchiveListing) {
    if l.single {
        let inner_name = l.inner_name.as_deref().map(glib::cstring);
        let inner_name = inner_name.as_ref().map_or(null(), |n| n.as_ptr());
        pd::preview_doc_field(doc, tr("Original name").as_ptr(), inner_name);
        if l.inner_size >= 0 {
            let inner = format_size(l.inner_size as u64);
            pd::preview_doc_field(doc, tr("Original size").as_ptr(), inner.ptr());
            let saved = if input.size >= 0 { format_percent_saved(input.size as u64, l.inner_size as u64) } else { None };
            pd::preview_doc_field(doc, tr("Compression").as_ptr(), saved.as_ref().map_or(null(), GStr::ptr));
        }
        append_inner_content(doc, &l.inner_head, inner_name, input.name, l.inner_size);
        return;
    }

    let files = count(l.n_files as u64);
    let files_text = cprintf!(ntr("%s file", "%s files", l.n_files as u64), files.ptr());
    let dirs_text = cprintf!(ntr("%u folder", "%u folders", l.n_dirs as u64), l.n_dirs);
    // TRANSLATORS: "12 files, 3 folders"
    let contents = cprintf!(if l.incomplete { tr("at least %1$s, %2$s") } else { tr("%1$s, %2$s") }, files_text.ptr(), dirs_text.ptr());
    pd::preview_doc_field(doc, tr("Contents").as_ptr(), contents.ptr());
    let unpacked = format_size(l.total_size);
    pd::preview_doc_field(doc, tr("Unpacked").as_ptr(), unpacked.ptr());
    let zip = l.format.to_bytes().starts_with(b"ZIP");
    if zip {
        let saved = format_percent_saved(l.total_packed, l.total_size);
        pd::preview_doc_field(doc, tr("Compression").as_ptr(), saved.as_ref().map_or(null(), GStr::ptr));
    }
    if let Some(manifest) = l.manifest.as_deref().map(glib::until_nul) {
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
    let entries = &l.entries;
    for e in entries {
        let path = glib::cstring(&e.path);
        let name = if let Some(link) = &e.link {
            let link = glib::cstring(link);
            cprintf!(c"%s → %s", path.as_ptr(), link.as_ptr())
        } else if e.encrypted {
            cprintf!(tr("%s (encrypted)"), path.as_ptr())
        } else {
            GStr(glib::g_strdup(path.as_ptr()))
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
    if l.n_entries as usize > entries.len() || l.incomplete {
        let shown = count(entries.len() as u64);
        let format = if l.incomplete { tr("\nShowing the first %s entries (the archive was not read to the end).") } else { tr("\nShowing the first %s entries.") };
        let note = cprintf!(format, shown.ptr());
        pd::preview_doc_note(doc, note.ptr());
    }
}

// --- Calendars, contacts, desktop entries ---

type CardAppend = fn(&mut pd::DocWriter, &[u8]) -> bool;

unsafe fn build_cards(input: &RawInput, append: CardAppend, error: *mut *mut c_void) -> *mut PreviewDoc {
    let doc = pd::preview_doc_new();
    pd::set_monospace(doc);
    note_truncated_text(doc, input);
    if !append(&mut pd::DocWriter::from_raw(doc), bytes(input.text, input.text_len)) {
        pd::preview_doc_free(doc);
        set_error(error, IO_ERROR_INVALID_DATA, tr("nothing to show").as_ptr());
        return null_mut();
    }
    doc
}

unsafe fn build_calendar(input: &RawInput, _c: *mut c_void, e: *mut *mut c_void) -> *mut PreviewDoc {
    build_cards(input, card_view::card_view_append_calendar, e)
}

unsafe fn build_contacts(input: &RawInput, _c: *mut c_void, e: *mut *mut c_void) -> *mut PreviewDoc {
    build_cards(input, card_view::card_view_append_contacts, e)
}

unsafe fn build_desktop(input: &RawInput, _c: *mut c_void, e: *mut *mut c_void) -> *mut PreviewDoc {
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

unsafe fn build_log(input: &RawInput, _cancellable: *mut c_void, _error: *mut *mut c_void) -> *mut PreviewDoc {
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
    let text = if text.is_null() || len == 0 { &[][..] } else { std::slice::from_raw_parts(text.cast(), len) };
    let stats = log_view::log_view_append(&mut pd::DocWriter::from_raw(body.0), text);
    let doc = mono_doc(false);
    fields(doc).scroll_to_end = 1;
    let lines = count(stats.lines as u64);
    let start = pd::preview_doc_offset(doc);
    let format = if tail.is_some() || input.text_truncated != 0 {
        ntr("last %s line", "last %s lines", stats.lines as u64)
    } else {
        ntr("%s line", "%s lines", stats.lines as u64)
    };
    appendf!(doc, pd::STYLE_PLAIN, format.as_ptr(), lines.ptr());
    pd::preview_doc_add_span(doc, start, pd::preview_doc_offset(doc), pd::STYLE_DIM);
    if stats.errors > 0 {
        pd::preview_doc_append(doc, pd::STYLE_DIM, c" · ".as_ptr());
        appendf!(doc, pd::STYLE_ERROR, ntr("%u error", "%u errors", stats.errors as u64).as_ptr(), stats.errors);
    }
    if stats.warnings > 0 {
        pd::preview_doc_append(doc, pd::STYLE_DIM, c" · ".as_ptr());
        appendf!(doc, pd::STYLE_WARNING, ntr("%u warning", "%u warnings", stats.warnings as u64).as_ptr(), stats.warnings);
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

/// TRUE if kind has a structured preview
pub fn preview_format_has_builder(kind: c_int) -> bool {
    builder_for(kind).is_some() || data_builder_for(kind).is_some()
}

/// TRUE if kind has a preview of its source (raw), not only rendered
pub fn preview_format_has_raw_builder(kind: c_int) -> bool {
    // Word and OpenDocument text: pages / text
    data_tree_builder_for(kind).is_some() || kind == kind::DOCUMENT || kind == kind::OLE
}

/// TRUE if the builder of input reads the whole file at input.path (not
/// only its text)
pub fn preview_format_reads_file(input: &PreviewInput) -> bool {
    let cut = input.text.is_none() || input.text_truncated;
    input.kind == kind::MAIL || (cut && matches!(input.kind, kind::LOG | kind::RTF | kind::NOTEBOOK))
}

/// preview_format_build() of a RawInput
unsafe fn build_raw(input: &RawInput, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    match builder_for(input.kind) {
        Some(build) => build(input, cancellable, error),
        None if data_builder_for(input.kind).is_some() => build_data(input, error),
        None => {
            set_error(error, IO_ERROR_NOT_SUPPORTED, tr("no preview for this format yet").as_ptr());
            null_mut()
        }
    }
}

/// The structured preview of input, else its error (None: the builder gave
/// none, the content is not of the format)
pub fn preview_format_build(input: &PreviewInput, cancellable: Option<&gio::Cancellable>) -> Result<pd::OwnedDoc, Option<gtk4::glib::Error>> {
    let raw = input.to_raw();
    let mut error: *mut gtk4::glib::ffi::GError = null_mut();
    // SAFETY: the pointers of input, alive for the call; NULL or a
    // cancellable; an error location; the document and the error taken
    unsafe {
        let doc = build_raw(&raw, ToGlibPtr::<*mut gio::ffi::GCancellable>::to_glib_none(&cancellable).0.cast(), (&mut error as *mut *mut gtk4::glib::ffi::GError).cast());
        let error: Option<gtk4::glib::Error> = (!error.is_null()).then(|| from_glib_full(error));
        if doc.is_null() {
            Err(error)
        } else {
            Ok(pd::OwnedDoc::from_raw(doc))
        }
    }
}

/// The structured preview of the file at path (named name), reading up to
/// text_limit bytes of text; kind set to the kind found once the file is
/// read
pub fn preview_format_build_file(path: &[u8], name: &[u8], text_limit: usize, raw: bool,
                                 cancellable: Option<&gio::Cancellable>, kind: Option<&mut c_int>)
                                 -> Result<pd::OwnedDoc, Option<gtk4::glib::Error>> {
    let stream = gio::File::for_path(glib::path_from_bytes(path)).read(cancellable).map_err(Some)?;
    let size = std::fs::metadata(glib::path_from_bytes(path)).map_or(-1, |m| m.len() as i64);
    let cap = text_limit.max(SNIFF_BYTES);
    let mut data = vec![0u8; cap + 1];
    let read = |buf: &mut [u8]| match stream.read_all(buf, cancellable) {
        Ok((n, None)) => Ok(n),
        Ok((_, Some(e))) | Err(e) => Err(Some(e)),
    };
    let mut len = read(&mut data[..SNIFF_BYTES])?;
    let (path, name) = (glib::cstring(path), glib::cstring(name));
    let (found, is_text) = (file_kind_detect(name.to_bytes(), &data[..len]), file_content_is_text(&data[..len]));
    if let Some(kind) = kind {
        *kind = found;
    }
    if is_text && len == SNIFF_BYTES && cap > len {
        len += read(&mut data[len..cap])?;
    }
    drop(stream);
    let text = if is_text {
        Some(glib::cstring(crate::core::text_encoding::to_utf8(&data[..len]).0.as_bytes()))
    } else {
        None
    };
    let input = PreviewInput {
        path: &path,
        name: &name,
        size,
        kind: found,
        head: &data[..len],
        text: text.as_deref(),
        text_truncated: is_text && size > len as i64,
        page: 0,
        fold: None,
        raw,
        zoom: 0.0,
        whole: false,
    };
    preview_format_build(&input, cancellable)
}

// --- Hex dump ---

/// The hex dump of data, the first bytes of a file named name of a kind and
/// size, with the reason it has no other preview
pub fn preview_format_hex_dump(name: &[u8], kind: c_int, size: i64, data: &[u8], reason: Option<&[u8]>) -> pd::OwnedDoc {
    let (name, reason) = (glib::cstring(name), reason.map(glib::cstring));
    let (name, reason, len) = (name.as_ptr(), reason.as_ref().map_or(null(), |r| r.as_ptr()), data.len());
    // SAFETY: a new document, filled then taken; C strings
    unsafe {
        let doc = mono_doc(false);
        let size_str = size_text(size);
        let label = file_kind_label(kind);
        let mut header = if kind == kind::BINARY || label.is_none() {
            tr("[ Binary file ]").into_bytes()
        } else {
            // TRANSLATORS: %s is a file kind, e.g. "Archive"
            cprintf!(tr("[ %s file ]"), g_dpgettext2(null(), c"file kind".as_ptr(), label.map_or(null(), CStr::as_ptr))).bytes().to_vec()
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
            return pd::OwnedDoc::from_raw(doc);
        }
        let dump = hex_dump::hex_dump_format(data, 0);
        // Every dump line has the same layout (see hex_dump.rs)
        let dump = &dump[..];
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
        pd::OwnedDoc::from_raw(doc)
    }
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
