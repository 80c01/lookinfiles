//! The structured previews of the file formats (preview/preview_formats.rs):
//! one builder per FileKind turns the start of a file (or the file) into a
//! PreviewDoc; the hex dump of the files without one.

#![forbid(unsafe_code)]

use crate::core::file_types::{file_content_is_text, file_kind_detect, file_kind_is_text, file_kind_label};
use crate::formats::archive_listing::{
    archive_list, archive_listing_format_label, archive_listing_format_name, ArchiveListing, ARCHIVE_ENTRY_DIR,
};
use crate::formats::table_order::matches_text;
use crate::formats::{card_view, csv, diff_view, hex_dump, json_view, log_view, toml_view, xml_view, yaml_view};
use crate::gettext::{ctr, ntr, tr};
use crate::glib;
use crate::office::spreadsheet::spreadsheet_column_name;
use crate::preview::preview_doc::{self as pd, DocTable, DocWriter, OwnedDoc, PreviewFold, TableView};
use gtk4::gio;
use gtk4::prelude::{CancellableExt, FileExt, InputStreamExtManual};
use std::ffi::{c_int, c_uint, CStr};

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
    /// The order and filter of its table
    pub table: Option<&'a TableView>,
    /// The source, not the rendered document
    pub raw: bool,
    pub zoom: f64,
    /// Every page, not one
    pub whole: bool,
}

impl PreviewInput<'_> {
    /// The input of the builders
    fn input(&self) -> Input<'_> {
        Input {
            path: Some(self.path.to_bytes()),
            name: self.name.to_bytes(),
            size: self.size,
            kind: self.kind,
            head: self.head,
            text: self.text.map(CStr::to_bytes),
            text_truncated: self.text_truncated,
            page: self.page,
            fold: self.fold,
            table: self.table,
            raw: self.raw,
            zoom: self.zoom,
            whole: self.whole,
        }
    }
}

/// What a builder reads: a PreviewInput (path None for a text decompressed
/// in memory)
pub(crate) struct Input<'a> {
    pub(crate) path: Option<&'a [u8]>,
    pub(crate) name: &'a [u8],
    pub(crate) size: i64,
    pub(crate) kind: c_int,
    pub(crate) head: &'a [u8],
    /// Its text when it was read as text
    pub(crate) text: Option<&'a [u8]>,
    pub(crate) text_truncated: bool,
    pub(crate) page: c_uint,
    pub(crate) fold: Option<&'a PreviewFold>,
    pub(crate) table: Option<&'a TableView>,
    pub(crate) raw: bool,
    pub(crate) zoom: f64,
    pub(crate) whole: bool,
}

impl Input<'_> {
    /// Its text, empty when it has none
    pub(crate) fn text_bytes(&self) -> &[u8] {
        self.text.unwrap_or_default()
    }

    /// The path of its file (empty for a text in memory)
    pub(crate) fn path_bytes(&self) -> &[u8] {
        self.path.unwrap_or_default()
    }
}

/// What a builder gives: the document, or its error (None: no error said)
pub(crate) type Built = Result<OwnedDoc, Option<gtk4::glib::Error>>;

/// An error of the GIO domain
pub(crate) fn io_error(code: gio::IOErrorEnum, message: &[u8]) -> Option<gtk4::glib::Error> {
    Some(gtk4::glib::Error::new(code, &String::from_utf8_lossy(glib::until_nul(message))))
}

/// An error of invalid data
pub(crate) fn invalid(message: &[u8]) -> Option<gtk4::glib::Error> {
    io_error(gio::IOErrorEnum::InvalidData, message)
}

/// A new document in a monospace font, wrapped or not
fn mono_doc(wrap: bool) -> OwnedDoc {
    let mut doc = OwnedDoc::new();
    doc.writer().set_layout(true, wrap);
    doc
}

/// A new document in a monospace font, not wrapped
pub(crate) fn new_mono() -> OwnedDoc {
    mono_doc(false)
}

pub(crate) fn format_size(n: u64) -> Vec<u8> {
    glib::format_size(n)
}

/// preview_doc_count()
pub(crate) fn count(n: u64) -> Vec<u8> {
    pd::count_text(n)
}

/// The whole file at path (g_file_get_contents())
pub(crate) fn get_contents(path: &[u8]) -> Result<Vec<u8>, Option<gtk4::glib::Error>> {
    gtk4::glib::file_get_contents(glib::path_from_bytes(path)).map(|d| d.to_vec()).map_err(Some)
}

/// The size for people ("1.2 MB"), empty when unknown
pub(crate) fn size_text(size: i64) -> Vec<u8> {
    if size < 0 {
        Vec::new()
    } else {
        format_size(size as u64)
    }
}

/// TRUE if the first bytes are an OpenDocument package (mimetype entry
/// first); the bytes hold NULs, so no string search
pub(crate) fn is_opendocument(input: &Input) -> bool {
    input.head.windows(34).any(|w| w == b"application/vnd.oasis.opendocument")
}

/// "Only the first … were read." for a text cut at PREVIEW_BYTES, else none
pub(crate) fn truncated_note(input: &Input) -> Option<Vec<u8>> {
    if !input.text_truncated {
        return None;
    }
    let shown = format_size(input.text_bytes().len() as u64);
    let total = size_text(input.size);
    Some(glib::printf_strs(&tr("Only the first %1$s of %2$s were read."), &[&shown, &total]))
}

pub(crate) fn note_truncated_text(doc: &mut DocWriter, input: &Input) {
    if let Some(note) = truncated_note(input) {
        doc.note(&note);
    }
}

/// Append the text and spans of src to doc (not its fonts nor pictures)
pub(crate) fn append_doc(doc: &mut DocWriter, src: &OwnedDoc) {
    let base = doc.offset();
    doc.append(src.text());
    for span in src.spans() {
        if span.style != STYLE_FONT {
            doc.add_span(base + span.start, base + span.end, span.style);
        }
    }
}

/// A binary format: its body under a "label · size" title
pub(crate) fn titled_body(input: &Input, label: &[u8], body: &OwnedDoc) -> OwnedDoc {
    let mut doc = mono_doc(false);
    let size = size_text(input.size);
    let subtitle = [glib::until_nul(label), " · ".as_bytes(), &size].concat();
    let mut w = doc.writer();
    w.title(input.name, Some(&subtitle));
    append_doc(&mut w, body);
    doc
}

type BuildFn = fn(&Input, Option<&gio::Cancellable>) -> Built;
/// A data builder: the document of text (cut: not read to its end) with its
/// fold state and note, or the error
type DataBuild = fn(&mut DocWriter, &[u8], bool, Option<&PreviewFold>, Option<&[u8]>) -> Result<(), Vec<u8>>;

// --- CSV / TSV ---

const TABLE_MAX_ROWS: c_uint = 1000;
const TABLE_MAX_COLS: c_uint = 100;

fn build_csv(input: &Input, cancellable: Option<&gio::Cancellable>) -> Built {
    let text = input.text_bytes();
    let sep = csv::csv_sniff_separator(text, Some(input.name));
    let data = csv::csv_parse(text, sep, TABLE_MAX_ROWS + 1);
    build_csv_table(input, &data, sep, cancellable)
}

fn build_csv_table(input: &Input, data: &csv::CsvData, sep: u8, cancellable: Option<&gio::Cancellable>) -> Built {
    if data.n_rows == 0 {
        return Err(invalid(tr("no rows").as_bytes()));
    }
    let header = csv::csv_has_header(data);
    let n_cols = data.n_cols.min(TABLE_MAX_COLS);
    let body_rows = data.n_rows - header as c_uint;
    let view = input.table.filter(|v| !v.is_plain());
    let selection = match view {
        Some(v) => {
            let cancelled = || cancellable.is_some_and(|c| c.is_cancelled());
            Some(csv::csv_select(input.text_bytes(), sep, header, v, TABLE_MAX_ROWS, &cancelled).ok_or(None)?)
        }
        None => None,
    };

    let mut out = OwnedDoc::new();
    let mut doc = out.writer();
    let rows = count(body_rows as u64);
    let cols = count(data.n_cols as u64);
    let rows_text = glib::printf_s(&ntr("%s row", "%s rows", body_rows as u64), &rows);
    let cols_text = glib::printf_s(&ntr("%s column", "%s columns", data.n_cols as u64), &cols);
    let sep_name = ctr("csv separator", csv::csv_separator_name(sep).to_str().unwrap_or_default());
    // TRANSLATORS: "12 rows × 3 columns · comma-separated"
    let format = if input.text_truncated {
        tr("%1$s × %2$s · %3$s-separated (start of the file)\n")
    } else {
        tr("%1$s × %2$s · %3$s-separated\n")
    };
    doc.append_styled(pd::STYLE_DIM, &glib::printf_strs(&format, &[&rows_text, &cols_text, sep_name.to_bytes()]));
    note_truncated_text(&mut doc, input);
    if let (Some(v), Some(s)) = (view, &selection) {
        if !v.filter.trim().is_empty() {
            doc.note(&matches_text(s.matched as u64));
        }
        if input.text_truncated {
            doc.note(tr("The rest of the file is neither sorted nor filtered.").as_bytes());
        }
    }
    doc.append(b"\n");

    let mut table = DocTable::new(n_cols);
    table.set_row_numbers(true);
    table.set_sortable(0, view.and_then(|v| v.sort(0)));
    let all = &data.rows;
    if header {
        // The table reads n_cols header cells: a shorter first row ends with
        // empty ones (C read past its end)
        let cells = &all[0][..all[0].len().min(n_cols as usize)];
        table.set_header(cells);
    } else {
        // Letters, as in a spreadsheet: something to click
        let letters: Vec<Vec<u8>> = (0..n_cols).map(spreadsheet_column_name).collect();
        table.set_header(&letters);
    }
    match &selection {
        Some(s) => s.rows.iter().for_each(|(number, cells)| table.add_numbered_row(*number, cells)),
        None => all.iter().skip(header as usize).take(TABLE_MAX_ROWS as usize).for_each(|cells| table.add_row(cells)),
    }
    doc.add_table(&table);
    if selection.as_ref().map_or(body_rows, |s| s.matched) > TABLE_MAX_ROWS {
        let shown = count(TABLE_MAX_ROWS as u64);
        doc.note(&glib::printf_s(&tr("\nShowing the first %s rows."), &shown));
    }
    if data.n_cols > TABLE_MAX_COLS {
        doc.note(tr("Showing the first 100 columns.").as_bytes());
    }
    drop(doc);
    Ok(out)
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

fn build_data(input: &Input) -> Built {
    // The view input asks for: the tree, else the text
    let build = match data_tree_builder_for(input.kind) {
        Some(tree) if !input.raw => tree,
        _ => match data_builder_for(input.kind) {
            Some(build) => build,
            None => return Err(None),
        },
    };
    let note = truncated_note(input);
    let mut doc = OwnedDoc::new();
    let result = build(&mut doc.writer(), input.text_bytes(), input.text_truncated, input.fold, note.as_deref());
    match result {
        Ok(()) => Ok(doc),
        // Empty: no error was recorded
        Err(message) if message.is_empty() => Err(None),
        Err(message) => Err(invalid(&message)),
    }
}

// --- Diff / patch ---

fn build_diff(input: &Input, _cancellable: Option<&gio::Cancellable>) -> Built {
    let mut doc = mono_doc(false);
    let mut w = doc.writer();
    note_truncated_text(&mut w, input);
    if !diff_view::diff_view_append(&mut w, input.text_bytes()) {
        return Err(invalid(tr("no file changes found").as_bytes()));
    }
    drop(w);
    Ok(doc)
}

// --- Archives ---

const ARCHIVE_MAX_ENTRIES: c_uint = 1000;

/// "2026-10-29 10:00" (utc: the time is already local, as in ZIP files)
fn format_time(t: i64, utc: bool) -> Vec<u8> {
    if t < 0 {
        return Vec::new();
    }
    let dt = if utc { gtk4::glib::DateTime::from_unix_utc(t) } else { gtk4::glib::DateTime::from_unix_local(t) };
    dt.and_then(|dt| dt.format("%Y-%m-%d %H:%M")).map_or(Vec::new(), |s| s.as_bytes().to_vec())
}

fn format_percent_saved(packed: u64, size: u64) -> Option<Vec<u8>> {
    if size == 0 || packed > size {
        return None;
    }
    Some(glib::printf_f(&tr("%.0f %% saved"), &[100.0 * (size - packed) as f64 / size as f64]))
}

/// Decompressed content of a single compressed file: its own structured
/// preview (CSV, JSON, log...), its text, or a hex dump
fn append_inner_content(
    doc: &mut DocWriter,
    content: &[u8],
    inner_name: Option<&[u8]>,
    outer_name: &[u8],
    inner_size: i64,
) {
    let len = content.len();
    doc.section(tr("Content").as_bytes());
    // "notes.csv.gz" names "notes.csv" when the header has no name
    let mut name = glib::until_nul(inner_name.unwrap_or(outer_name)).to_vec();
    if inner_name.is_none() {
        if let Some(dot) = name.iter().rposition(|&c| c == b'.').filter(|&i| i > 0) {
            name.truncate(dot);
        }
    }
    let sniff = len.min(SNIFF_BYTES);
    let text = len > 0 && file_content_is_text(&content[..sniff]);
    let kind = file_kind_detect(&name, &content[..sniff]);
    if text && kind != kind::ARCHIVE && file_kind_is_text(kind) && preview_format_has_builder(kind) {
        // (up to a NUL, as the C string it was)
        let utf8 = glib::make_valid(content);
        let utf8 = glib::until_nul(&utf8);
        let inner_input = Input {
            path: None,
            name: &name,
            size: inner_size,
            kind,
            head: &utf8[..utf8.len().min(SNIFF_BYTES)],
            text: Some(utf8),
            text_truncated: inner_size > len as i64,
            page: 0,
            fold: None,
            table: None,
            raw: false,
            zoom: 0.0,
            whole: false,
        };
        if let Ok(inner) = build_input(&inner_input, None) {
            if inner.format() == DOC_TEXT {
                append_doc(doc, &inner);
                return;
            }
        }
    }
    if len == 0 {
        doc.note(tr("(empty)").as_bytes());
    } else if text {
        doc.append(content);
        doc.append(b"\n");
    } else {
        let hex = preview_format_hex_dump(b"", kind::BINARY, -1, &content[..len.min(4096)], None);
        // Skip the header line of the hex dump
        let dump = hex.text();
        let body = dump.windows(2).position(|w| w == b"\n\n").map_or(dump, |i| &dump[i + 2..]);
        doc.append(body);
    }
}

fn build_archive(input: &Input, cancellable: Option<&gio::Cancellable>) -> Built {
    let listing = archive_list(input.path_bytes(), ARCHIVE_MAX_ENTRIES, cancellable);
    let format = match &listing {
        Ok(l) => Some(l.format.clone()),
        Err(_) => archive_listing_format_name(input.head).map(CStr::to_owned),
    };
    let format = match (format, &listing) {
        (Some(f), Ok(_)) => f,
        (Some(f), Err(e)) if e.matches(gio::IOErrorEnum::NotSupported) => f,
        (_, Err(e)) => return Err(Some(e.clone())),
        (None, Ok(l)) => l.format.clone(),
    };
    let mut out = mono_doc(false);
    let mut doc = out.writer();
    let size = size_text(input.size);
    let label = archive_listing_format_label(&format);
    let mut subtitle = [glib::until_nul(&label), " · ".as_bytes(), &size].concat();
    if let Some(first) = subtitle.first_mut() {
        *first = first.to_ascii_uppercase();
    }
    doc.title(input.name, Some(&subtitle));
    let Ok(l) = listing else {
        doc.note(tr("Listing the content of this format is not supported yet.").as_bytes());
        drop(doc);
        return Ok(out);
    };
    archive_fields(&mut doc, input, &l);
    drop(doc);
    Ok(out)
}

fn archive_fields(doc: &mut DocWriter, input: &Input, l: &ArchiveListing) {
    if l.single {
        let inner_name = l.inner_name.as_deref().map(glib::until_nul);
        doc.field(tr("Original name").as_bytes(), inner_name.unwrap_or_default());
        if l.inner_size >= 0 {
            let inner = format_size(l.inner_size as u64);
            doc.field(tr("Original size").as_bytes(), &inner);
            let saved =
                if input.size >= 0 { format_percent_saved(input.size as u64, l.inner_size as u64) } else { None };
            doc.field(tr("Compression").as_bytes(), saved.as_deref().unwrap_or_default());
        }
        append_inner_content(doc, &l.inner_head, inner_name, input.name, l.inner_size);
        return;
    }

    let files = count(l.n_files as u64);
    let files_text = glib::printf_s(&ntr("%s file", "%s files", l.n_files as u64), &files);
    let dirs_text = glib::printf_u(&ntr("%u folder", "%u folders", l.n_dirs as u64), &[l.n_dirs]);
    let contents = glib::printf_strs(
        // TRANSLATORS: "12 files, 3 folders"
        &if l.incomplete { tr("at least %1$s, %2$s") } else { tr("%1$s, %2$s") },
        &[&files_text, &dirs_text],
    );
    doc.field(tr("Contents").as_bytes(), &contents);
    let unpacked = format_size(l.total_size);
    doc.field(tr("Unpacked").as_bytes(), &unpacked);
    let zip = l.format.to_bytes().starts_with(b"ZIP");
    if zip {
        let saved = format_percent_saved(l.total_packed, l.total_size);
        doc.field(tr("Compression").as_bytes(), saved.as_deref().unwrap_or_default());
    }
    if let Some(manifest) = l.manifest.as_deref().map(glib::until_nul) {
        const KEYS: [&[u8]; 5] =
            [b"Main-Class", b"Implementation-", b"Bundle-Name", b"Bundle-Version", b"Automatic-Module-Name"];
        for line in manifest.split(|&c| c == b'\n') {
            let Some(colon) = line.windows(2).position(|w| w == b": ") else { continue };
            if KEYS.iter().any(|k| line.starts_with(k)) {
                doc.field(&line[..colon], &line[colon + 2..]);
            }
        }
    }
    doc.append(b"\n");
    archive_table(doc, l, zip);
}

fn archive_table(doc: &mut DocWriter, l: &ArchiveListing, zip: bool) {
    let n_cols = if zip { 4 } else { 3 };
    let mut table = DocTable::new(n_cols);
    let (name, size, packed, modified) = (tr("Name"), tr("Size"), tr("Packed"), tr("Modified"));
    if zip {
        table.set_header(&[name.as_bytes(), size.as_bytes(), packed.as_bytes(), modified.as_bytes()]);
    } else {
        table.set_header(&[name.as_bytes(), size.as_bytes(), modified.as_bytes()]);
    }
    table.set_right_aligned(1);
    if zip {
        table.set_right_aligned(2);
    }
    table.set_max_cell_width(80);
    let entries = &l.entries;
    for e in entries {
        let path = glib::until_nul(&e.path);
        let name = if let Some(link) = &e.link {
            [path, " → ".as_bytes(), glib::until_nul(link)].concat()
        } else if e.encrypted {
            glib::printf_s(&tr("%s (encrypted)"), path)
        } else {
            path.to_vec()
        };
        let dir = e.kind == ARCHIVE_ENTRY_DIR;
        let esize = if dir { Vec::new() } else { format_size(e.size) };
        let packed = if dir || e.packed < 0 { Vec::new() } else { format_size(e.packed as u64) };
        let mtime = format_time(e.mtime, zip);
        if zip {
            table.add_row(&[name, esize, packed, mtime]);
        } else {
            table.add_row(&[name, esize, mtime]);
        }
    }
    doc.add_table(&table);
    if l.n_entries as usize > entries.len() || l.incomplete {
        let shown = count(entries.len() as u64);
        let format = if l.incomplete {
            tr("\nShowing the first %s entries (the archive was not read to the end).")
        } else {
            tr("\nShowing the first %s entries.")
        };
        doc.note(&glib::printf_s(&format, &shown));
    }
}

// --- Calendars, contacts, desktop entries ---

type CardAppend = fn(&mut DocWriter, &[u8]) -> bool;

fn build_cards(input: &Input, append: CardAppend) -> Built {
    let mut doc = OwnedDoc::new();
    let mut w = doc.writer();
    w.set_monospace();
    note_truncated_text(&mut w, input);
    if !append(&mut w, input.text_bytes()) {
        return Err(invalid(tr("nothing to show").as_bytes()));
    }
    drop(w);
    Ok(doc)
}

fn build_calendar(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    build_cards(input, card_view::card_view_append_calendar)
}

fn build_contacts(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    build_cards(input, card_view::card_view_append_contacts)
}

fn build_desktop(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    build_cards(input, card_view::card_view_append_desktop)
}

// --- Logs ---

/// Bytes read from the end of a log larger than what the viewer read
const LOG_TAIL_BYTES: usize = 256 * 1024;

/// Last bytes of a file, starting at a line start, as valid UTF-8; none if
/// it cannot be read
fn read_tail(path: &[u8], size: i64, max: usize) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(glib::path_from_bytes(path)).ok()?;
    let from = if size > max as i64 { size - max as i64 } else { 0 };
    let mut data = Vec::with_capacity(max);
    if from >= 0 && file.seek(SeekFrom::Start(from as u64)).is_ok() {
        let _ = file.take(max as u64).read_to_end(&mut data);
    }
    let skip = if from > 0 { data.iter().position(|&c| c == b'\n').map_or(0, |i| i + 1) } else { 0 };
    // (up to a NUL, as the C string it was)
    Some(glib::until_nul(&glib::make_valid(&data[skip..])).to_vec())
}

fn build_log(input: &Input, _cancellable: Option<&gio::Cancellable>) -> Built {
    let tail = match input.path {
        Some(path) if input.text_truncated => read_tail(path, input.size, LOG_TAIL_BYTES),
        _ => None,
    };
    let text = tail.as_deref().unwrap_or(input.text_bytes());
    let mut body = OwnedDoc::new();
    let stats = log_view::log_view_append(&mut body.writer(), text);
    let mut out = mono_doc(false);
    let mut doc = out.writer();
    doc.set_scroll_to_end(true);
    let lines = count(stats.lines as u64);
    let start = doc.offset();
    let format = if tail.is_some() || input.text_truncated {
        ntr("last %s line", "last %s lines", stats.lines as u64)
    } else {
        ntr("%s line", "%s lines", stats.lines as u64)
    };
    doc.append_styled(pd::STYLE_PLAIN, &glib::printf_s(&format, &lines));
    let end = doc.offset();
    doc.add_span(start, end, pd::STYLE_DIM);
    if stats.errors > 0 {
        doc.append_styled(pd::STYLE_DIM, " · ".as_bytes());
        doc.append_styled(
            pd::STYLE_ERROR,
            &glib::printf_u(&ntr("%u error", "%u errors", stats.errors as u64), &[stats.errors]),
        );
    }
    if stats.warnings > 0 {
        doc.append_styled(pd::STYLE_DIM, " · ".as_bytes());
        doc.append_styled(
            pd::STYLE_WARNING,
            &glib::printf_u(&ntr("%u warning", "%u warnings", stats.warnings as u64), &[stats.warnings]),
        );
    }
    doc.append(b"\n");
    if let Some(tail) = &tail {
        let shown = format_size(tail.len() as u64);
        let total = size_text(input.size);
        doc.note(&glib::printf_strs(&tr("Showing the end of the file: the last %1$s of %2$s."), &[&shown, &total]));
    } else {
        note_truncated_text(&mut doc, input);
    }
    doc.append(b"\n");
    append_doc(&mut doc, &body);
    drop(doc);
    Ok(out)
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

/// preview_format_build() of an Input
fn build_input(input: &Input, cancellable: Option<&gio::Cancellable>) -> Built {
    match builder_for(input.kind) {
        Some(build) => build(input, cancellable),
        None if data_builder_for(input.kind).is_some() => build_data(input),
        None => Err(io_error(gio::IOErrorEnum::NotSupported, tr("no preview for this format yet").as_bytes())),
    }
}

/// The structured preview of input, else its error (None: the builder gave
/// none, the content is not of the format)
pub fn preview_format_build(
    input: &PreviewInput,
    cancellable: Option<&gio::Cancellable>,
) -> Result<OwnedDoc, Option<gtk4::glib::Error>> {
    build_input(&input.input(), cancellable)
}

/// The structured preview of the file at path (named name), reading up to
/// text_limit bytes of text; kind set to the kind found once the file is
/// read
pub fn preview_format_build_file(
    path: &[u8],
    name: &[u8],
    text_limit: usize,
    raw: bool,
    cancellable: Option<&gio::Cancellable>,
    kind: Option<&mut c_int>,
) -> Result<OwnedDoc, Option<gtk4::glib::Error>> {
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
        table: None,
        raw,
        zoom: 0.0,
        whole: false,
    };
    preview_format_build(&input, cancellable)
}

// --- Hex dump ---

/// The hex dump of data, the first bytes of a file named name of a kind and
/// size, with the reason it has no other preview
pub fn preview_format_hex_dump(name: &[u8], kind: c_int, size: i64, data: &[u8], reason: Option<&[u8]>) -> OwnedDoc {
    let len = data.len();
    let mut out = mono_doc(false);
    let mut doc = out.writer();
    let size_str = size_text(size);
    let label = file_kind_label(kind);
    let mut header = match label {
        Some(label) if kind != kind::BINARY => {
            // TRANSLATORS: %s is a file kind, e.g. "Archive"
            let label = ctr("file kind", label.to_str().unwrap_or_default());
            glib::printf_s(&tr("[ %s file ]"), label.to_bytes())
        }
        _ => tr("[ Binary file ]").into_bytes(),
    };
    header.push(b' ');
    header.extend_from_slice(glib::until_nul(name));
    header.extend_from_slice(b" (");
    header.extend_from_slice(&size_str);
    header.extend_from_slice(b")\n");
    if let Some(reason) = reason {
        let format =
            if kind == kind::BINARY { tr("Cannot show the file: %s.\n") } else { tr("Cannot show the content: %s.\n") };
        header.extend_from_slice(&glib::printf_s(&format, reason));
    }
    if size >= 0 && (len as i64) < size {
        let shown = format_size(len as u64);
        header.extend_from_slice(&glib::printf_s(&tr("Showing the first %s.\n"), &shown));
    }
    header.push(b'\n');
    doc.append_styled(pd::STYLE_DIM, &header);
    if len > 0 {
        let dump = hex_dump::hex_dump_format(data, 0);
        // Every dump line has the same layout (see hex_dump.rs)
        let dump = &dump[..];
        let mut lines: Vec<&[u8]> = dump.split(|&c| c == b'\n').collect();
        if dump.is_empty() || dump.ends_with(b"\n") {
            lines.pop();
        }
        for line in lines {
            let start = doc.offset();
            doc.append(line);
            if line.len() >= HEX_LINE_WIDTH {
                doc.add_span(start, start + HEX_OFFSET_WIDTH, pd::STYLE_DIM);
                doc.add_span(start + HEX_ASCII_COLUMN, start + HEX_LINE_WIDTH as c_int, STYLE_STRING);
            }
            doc.append(b"\n");
        }
    }
    drop(doc);
    out
}

/// The kinds of the PreviewDoc formats the builders return
pub(crate) const SOURCE_HTML: c_int = DOC_HTML;
pub(crate) const SOURCE_MARKDOWN: c_int = DOC_MARKDOWN;
