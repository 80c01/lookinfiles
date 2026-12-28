//! The structured previews of the file formats (preview/preview_formats.rs):
//! one builder per FileKind turns the start of a file (or the file) into a
//! PreviewDoc; the hex dump of the files without one.

#![forbid(unsafe_code)]

use crate::core::file_types::FileKind;
use crate::core::file_types::{file_content_is_text, file_kind_detect};
use crate::core::parse_error::ParseError;
use crate::formats::archive_listing::{
    archive_list, archive_listing_format_label, archive_listing_format_name, ArchiveListing, EntryKind,
};
use crate::formats::table_order::matches_text;
use crate::formats::{
    card_view, csv, diff_view, hex_dump, json_view, log_view, package_info, toml_view, xml_view, yaml_view,
};
use crate::gettext::{ctr, ntr, tr};
use crate::glib;
use crate::office::spreadsheet::spreadsheet_column_name;
use crate::preview::preview_doc::DocFormat;
use crate::preview::preview_doc::PreviewStyle;
use crate::preview::preview_doc::{self as pd, DocTable, DocWriter, OwnedDoc, PreviewFold, TableView};
use gtk4::gio;
use gtk4::prelude::{CancellableExt, FileExt, InputStreamExtManual};

#[path = "preview_formats_docs.rs"]
mod docs;

/// HEX_DUMP_OFFSET_WIDTH, HEX_DUMP_ASCII_COLUMN, HEX_DUMP_LINE_WIDTH (hex_dump.rs)
const HEX_OFFSET_WIDTH: i32 = 8;
const HEX_ASCII_COLUMN: i32 = 60;
const HEX_LINE_WIDTH: usize = 78;
/// FILE_SNIFF_BYTES (file_types.rs)
const SNIFF_BYTES: usize = 4096;
/// PREVIEW_FORMAT_MAX_TEXT
const MAX_TEXT: usize = 256 * 1024;

/// What a structured preview is built from
pub struct PreviewInput<'a> {
    /// The file to read (a local copy of a remote file)
    pub path: &'a [u8],
    pub name: &'a str,
    /// In bytes, -1 when unknown
    pub size: i64,
    /// FileKind
    pub kind: FileKind,
    /// Its first bytes (up to FILE_SNIFF_BYTES)
    pub head: &'a [u8],
    /// Its text, valid UTF-8, when it was read as text
    pub text: Option<&'a str>,
    /// The text is cut (PREVIEW_BYTES)
    pub text_truncated: bool,
    /// The page shown (documents)
    pub page: u32,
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
            path: Some(self.path),
            name: self.name.as_bytes(),
            size: self.size,
            kind: self.kind,
            head: self.head,
            text: self.text.map(str::as_bytes),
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
#[derive(Clone, Copy)]
pub(crate) struct Input<'a> {
    pub(crate) path: Option<&'a [u8]>,
    pub(crate) name: &'a [u8],
    pub(crate) size: i64,
    pub(crate) kind: FileKind,
    pub(crate) head: &'a [u8],
    /// Its text when it was read as text
    pub(crate) text: Option<&'a [u8]>,
    pub(crate) text_truncated: bool,
    pub(crate) page: u32,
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

/// Why there is no structured preview
#[derive(Debug)]
pub enum BuildError {
    /// The content is not of the format, or the work was cancelled: the
    /// plain view is shown, nothing to say
    NoPreview,
    /// What failed, to show
    Failed(gtk4::glib::Error),
}

impl BuildError {
    /// What failed, if there is something to say
    pub fn failure(self) -> Option<gtk4::glib::Error> {
        match self {
            Self::NoPreview => None,
            Self::Failed(e) => Some(e),
        }
    }
}

impl From<gtk4::glib::Error> for BuildError {
    fn from(e: gtk4::glib::Error) -> Self {
        Self::Failed(e)
    }
}

impl From<ParseError> for BuildError {
    fn from(e: ParseError) -> Self {
        if e.message().is_empty() {
            Self::NoPreview
        } else {
            Self::Failed(e.into())
        }
    }
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::NoPreview => f.write_str("no preview"),
            Self::Failed(e) => f.write_str(e.message()),
        }
    }
}

impl std::error::Error for BuildError {}

/// What a builder gives: the document, or why there is none
pub(crate) type Built = Result<OwnedDoc, BuildError>;

/// An error of the GIO domain
pub(crate) fn io_error(code: gio::IOErrorEnum, message: &[u8]) -> BuildError {
    BuildError::Failed(glib::io_error(code, message))
}

/// An error of invalid data
pub(crate) fn invalid(message: &[u8]) -> BuildError {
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
pub(crate) fn get_contents(path: &[u8]) -> Result<Vec<u8>, BuildError> {
    Ok(gtk4::glib::file_get_contents(glib::path_from_bytes(path))?.to_vec())
}

/// The size for people ("1.2 MB"), empty when unknown
pub(crate) fn size_text(size: i64) -> Vec<u8> {
    if size < 0 {
        Vec::new()
    } else {
        format_size(size as u64)
    }
}

impl Input<'_> {
    /// true if the first bytes are an OpenDocument package (mimetype entry
    /// first); the bytes hold NULs, so no string search
    pub(crate) fn is_opendocument(&self) -> bool {
        self.head.windows(34).any(|w| w == b"application/vnd.oasis.opendocument")
    }

    /// "Only the first … were read." for a text cut at PREVIEW_BYTES, else none
    pub(crate) fn truncated_note(&self) -> Option<Vec<u8>> {
        if !self.text_truncated {
            return None;
        }
        let shown = format_size(self.text_bytes().len() as u64);
        let total = size_text(self.size);
        Some(glib::printf_strs(&tr("Only the first %1$s of %2$s were read."), &[&shown, &total]))
    }
}

impl DocWriter<'_> {
    pub(crate) fn note_truncated_text(&mut self, input: &Input) {
        if let Some(note) = input.truncated_note() {
            self.note(&note);
        }
    }

    /// Append the text and spans of src (not its fonts nor pictures)
    pub(crate) fn append_text_of(&mut self, src: &OwnedDoc) {
        let base = self.offset();
        self.append(src.text());
        for span in src.spans() {
            if span.style != PreviewStyle::Font {
                self.add_span(base + span.start, base + span.end, span.style);
            }
        }
    }
}

impl Input<'_> {
    /// A binary format: its body under a "label · size" title
    pub(crate) fn titled_body(&self, label: &[u8], body: &OwnedDoc) -> OwnedDoc {
        let mut doc = mono_doc(false);
        let size = size_text(self.size);
        let subtitle = [glib::until_nul(label), " · ".as_bytes(), &size].concat();
        let mut w = doc.writer();
        w.title(self.name, Some(&subtitle));
        w.append_text_of(body);
        doc
    }
}

type BuildFn = fn(&Input, Option<&gio::Cancellable>) -> Built;
/// A data builder: the document of text (cut: not read to its end) with its
/// fold state and note, or the error
type DataBuild = fn(&mut DocWriter, &[u8], bool, Option<&PreviewFold>, Option<&[u8]>) -> Result<(), ParseError>;

// --- CSV / TSV ---

const TABLE_MAX_ROWS: u32 = 1000;
const TABLE_MAX_COLS: u32 = 100;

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
    let header = data.has_header();
    let n_cols = data.n_cols.min(TABLE_MAX_COLS);
    let body_rows = data.n_rows - header as u32;
    let view = input.table.filter(|v| !v.is_plain());
    let selection = match view {
        Some(v) => {
            let cancelled = || cancellable.is_some_and(|c| c.is_cancelled());
            Some(
                csv::csv_select(input.text_bytes(), sep, header, v, TABLE_MAX_ROWS, &cancelled)
                    .ok_or(BuildError::NoPreview)?,
            )
        }
        None => None,
    };

    let mut out = OwnedDoc::new();
    let mut doc = out.writer();
    let rows = count(body_rows as u64);
    let cols = count(data.n_cols as u64);
    let rows_text = glib::printf_s(&ntr("%s row", "%s rows", body_rows as u64), &rows);
    let cols_text = glib::printf_s(&ntr("%s column", "%s columns", data.n_cols as u64), &cols);
    let sep_name = ctr("csv separator", csv::csv_separator_name(sep));
    // TRANSLATORS: "12 rows × 3 columns · comma-separated"
    let format = if input.text_truncated {
        tr("%1$s × %2$s · %3$s-separated (start of the file)\n")
    } else {
        tr("%1$s × %2$s · %3$s-separated\n")
    };
    doc.append_styled(PreviewStyle::Dim, &glib::printf_strs(&format, &[&rows_text, &cols_text, sep_name.as_bytes()]));
    doc.note_truncated_text(input);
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

impl FileKind {
    /// The data formats: summary line, truncation note, then the text (folds and paths)
    fn data_builder(self) -> Option<DataBuild> {
        match self {
            FileKind::Json => Some(json_view::json_view_build as DataBuild),
            FileKind::Xml => Some(xml_view::xml_view_build as DataBuild),
            FileKind::Toml => Some(toml_view::toml_view_build as DataBuild),
            FileKind::Yaml => Some(yaml_view::yaml_view_build as DataBuild),
            _ => None,
        }
    }

    /// The tree of the formats that show one (data_tree.rs); their text view
    /// above is then their raw view (m)
    fn data_tree_builder(self) -> Option<DataBuild> {
        match self {
            FileKind::Json => Some(json_view::json_view_build_tree as DataBuild),
            FileKind::Xml => Some(xml_view::xml_view_build_tree as DataBuild),
            FileKind::Yaml => Some(yaml_view::yaml_view_build_tree as DataBuild),
            FileKind::Toml => Some(toml_view::toml_view_build_tree as DataBuild),
            _ => None,
        }
    }
}

pub(crate) fn build_data(input: &Input) -> Built {
    // The view input asks for: the tree, else the text
    let build = match input.kind.data_tree_builder() {
        Some(tree) if !input.raw => tree,
        _ => match input.kind.data_builder() {
            Some(build) => build,
            None => return Err(BuildError::NoPreview),
        },
    };
    let note = input.truncated_note();
    let mut doc = OwnedDoc::new();
    let result = build(&mut doc.writer(), input.text_bytes(), input.text_truncated, input.fold, note.as_deref());
    match result {
        Ok(()) => Ok(doc),
        Err(e) => Err(e.into()),
    }
}

// --- Diff / patch ---

fn build_diff(input: &Input, _cancellable: Option<&gio::Cancellable>) -> Built {
    let mut doc = mono_doc(false);
    let mut w = doc.writer();
    w.note_truncated_text(input);
    if !diff_view::diff_view_append(&mut w, input.text_bytes()) {
        return Err(invalid(tr("no file changes found").as_bytes()));
    }
    drop(w);
    Ok(doc)
}

// --- Archives ---

const ARCHIVE_MAX_ENTRIES: u32 = 1000;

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

impl DocWriter<'_> {
    /// Decompressed content of a single compressed file: its own structured
    /// preview (CSV, JSON, log...), its text, or a hex dump
    fn append_inner_content(
        &mut self,
        content: &[u8],
        inner_name: Option<&[u8]>,
        outer_name: &[u8],
        inner_size: Option<i64>,
    ) {
        let len = content.len();
        self.section(tr("Content").as_bytes());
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
        if text && kind != FileKind::Archive && kind.is_text() && kind.has_builder() {
            // (up to a NUL)
            let utf8 = glib::make_valid(content);
            let utf8 = glib::until_nul(&utf8);
            let inner_input = Input {
                path: None,
                name: &name,
                size: inner_size.unwrap_or(-1),
                kind,
                head: &utf8[..utf8.len().min(SNIFF_BYTES)],
                text: Some(utf8),
                text_truncated: inner_size > Some(len as i64),
                page: 0,
                fold: None,
                table: None,
                raw: false,
                zoom: 0.0,
                whole: false,
            };
            if let Ok(inner) = build_input(&inner_input, None) {
                if inner.format() == DocFormat::Text {
                    self.append_text_of(&inner);
                    return;
                }
            }
        }
        if len == 0 {
            self.note(tr("(empty)").as_bytes());
        } else if text {
            self.append(content);
            self.append(b"\n");
        } else {
            let hex = preview_format_hex_dump(b"", FileKind::Binary, -1, &content[..len.min(4096)], None);
            // Skip the header line of the hex dump
            let dump = hex.text();
            let body = dump.windows(2).position(|w| w == b"\n\n").map_or(dump, |i| &dump[i + 2..]);
            self.append(body);
        }
    }
}

pub(crate) fn build_archive(input: &Input, cancellable: Option<&gio::Cancellable>) -> Built {
    let listing = archive_list(input.path_bytes(), ARCHIVE_MAX_ENTRIES, cancellable);
    let format = match &listing {
        Ok(l) => Some(l.format.clone()),
        Err(_) => archive_listing_format_name(input.head).map(str::to_owned),
    };
    let format = match (format, &listing) {
        (Some(f), Ok(_)) => f,
        (Some(f), Err(e)) if e.matches(gio::IOErrorEnum::NotSupported) => f,
        (_, Err(e)) => return Err(e.clone().into()),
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
    // A package says what it is above its files
    let names = listing.as_ref().map(|l| l.entries.iter().map(|e| e.path.as_slice()).collect::<Vec<_>>());
    let names = names.unwrap_or_default();
    if let Some(info) = package_info::package_info(input.path_bytes(), input.head, &names, cancellable) {
        package_info::package_info_append(&mut doc, &info);
    }
    let Ok(l) = listing else {
        doc.note(tr("Listing the content of this format is not supported yet.").as_bytes());
        drop(doc);
        return Ok(out);
    };
    doc.archive_fields(input, &l);
    drop(doc);
    Ok(out)
}

impl DocWriter<'_> {
    fn archive_fields(&mut self, input: &Input, l: &ArchiveListing) {
        if l.single {
            let inner_name = l.inner_name.as_deref().map(glib::until_nul);
            self.field(tr("Original name").as_bytes(), inner_name.unwrap_or_default());
            if let Some(size) = l.inner_size {
                let inner = format_size(size as u64);
                self.field(tr("Original size").as_bytes(), &inner);
                let saved = if input.size >= 0 { format_percent_saved(input.size as u64, size as u64) } else { None };
                self.field(tr("Compression").as_bytes(), saved.as_deref().unwrap_or_default());
            }
            self.append_inner_content(&l.inner_head, inner_name, input.name, l.inner_size);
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
        self.field(tr("Contents").as_bytes(), &contents);
        let unpacked = format_size(l.total_size);
        self.field(tr("Unpacked").as_bytes(), &unpacked);
        let zip = l.format.as_bytes().starts_with(b"ZIP");
        if zip {
            let saved = format_percent_saved(l.total_packed, l.total_size);
            self.field(tr("Compression").as_bytes(), saved.as_deref().unwrap_or_default());
        }
        if let Some(manifest) = l.manifest.as_deref().map(glib::until_nul) {
            const KEYS: [&[u8]; 5] =
                [b"Main-Class", b"Implementation-", b"Bundle-Name", b"Bundle-Version", b"Automatic-Module-Name"];
            for line in manifest.split(|&c| c == b'\n') {
                let Some(colon) = line.windows(2).position(|w| w == b": ") else { continue };
                if KEYS.iter().any(|k| line.starts_with(k)) {
                    self.field(&line[..colon], &line[colon + 2..]);
                }
            }
        }
        self.append(b"\n");
        self.archive_table(l, zip);
    }

    fn archive_table(&mut self, l: &ArchiveListing, zip: bool) {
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
            let dir = e.kind == EntryKind::Dir;
            let esize = if dir { Vec::new() } else { format_size(e.size) };
            let packed = if dir || e.packed < 0 { Vec::new() } else { format_size(e.packed as u64) };
            let mtime = format_time(e.mtime, zip);
            if zip {
                table.add_row(&[name, esize, packed, mtime]);
            } else {
                table.add_row(&[name, esize, mtime]);
            }
        }
        self.add_table(&table);
        if l.n_entries as usize > entries.len() || l.incomplete {
            let shown = count(entries.len() as u64);
            let format = if l.incomplete {
                tr("\nShowing the first %s entries (the archive was not read to the end).")
            } else {
                tr("\nShowing the first %s entries.")
            };
            self.note(&glib::printf_s(&format, &shown));
        }
    }
}

// --- Calendars, contacts, desktop entries ---

type CardAppend = fn(&mut DocWriter, &[u8]) -> bool;

fn build_cards(input: &Input, append: CardAppend) -> Built {
    let mut doc = OwnedDoc::new();
    let mut w = doc.writer();
    w.set_monospace();
    w.note_truncated_text(input);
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
    // (up to a NUL)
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
    doc.append_styled(PreviewStyle::Plain, &glib::printf_s(&format, &lines));
    let end = doc.offset();
    doc.add_span(start, end, PreviewStyle::Dim);
    if stats.errors > 0 {
        doc.append_styled(PreviewStyle::Dim, " · ".as_bytes());
        doc.append_styled(
            PreviewStyle::Error,
            &glib::printf_u(&ntr("%u error", "%u errors", stats.errors as u64), &[stats.errors]),
        );
    }
    if stats.warnings > 0 {
        doc.append_styled(PreviewStyle::Dim, " · ".as_bytes());
        doc.append_styled(
            PreviewStyle::Warning,
            &glib::printf_u(&ntr("%u warning", "%u warnings", stats.warnings as u64), &[stats.warnings]),
        );
    }
    doc.append(b"\n");
    if let Some(tail) = &tail {
        let shown = format_size(tail.len() as u64);
        let total = size_text(input.size);
        doc.note(&glib::printf_strs(&tr("Showing the end of the file: the last %1$s of %2$s."), &[&shown, &total]));
    } else {
        doc.note_truncated_text(input);
    }
    doc.append(b"\n");
    doc.append_doc(&body);
    drop(doc);
    Ok(out)
}

// --- Registry ---

impl FileKind {
    fn doc_builder(self) -> Option<BuildFn> {
        Some(match self {
            FileKind::Executable => docs::build_elf,
            FileKind::Document => docs::build_document,
            FileKind::Csv => build_csv,
            FileKind::Diff => build_diff,
            FileKind::Archive => build_archive,
            FileKind::Certificate => docs::build_certificate,
            FileKind::Calendar => build_calendar,
            FileKind::Contact => build_contacts,
            FileKind::Desktop => build_desktop,
            FileKind::Log => build_log,
            FileKind::Font => docs::build_font,
            FileKind::Manpage => docs::build_manpage,
            FileKind::Notebook => docs::build_notebook,
            FileKind::Spreadsheet => docs::build_spreadsheet,
            FileKind::Presentation => docs::build_presentation,
            FileKind::Ebook => docs::build_ebook,
            FileKind::Rtf => docs::build_rtf,
            FileKind::Ole => docs::build_ole,
            FileKind::Mail => docs::build_mail,
            FileKind::Database => docs::build_database,
            FileKind::Translation => docs::build_translation,
            FileKind::Class => docs::build_class,
            FileKind::Wasm => docs::build_wasm,
            FileKind::Torrent => docs::build_torrent,
            FileKind::Pyc => docs::build_pyc,
            FileKind::Tfm => docs::build_tfm,
            FileKind::Pcap => docs::build_pcap,
            FileKind::Parquet => docs::build_parquet,
            FileKind::Pe => docs::build_pe,
            FileKind::MachO => docs::build_macho,
            FileKind::Subtitles => docs::build_subtitles,
            FileKind::Numpy => docs::build_numpy,
            FileKind::Model => docs::build_model,
            FileKind::Comic => docs::build_comic,
            FileKind::Plist => docs::build_plist,
            FileKind::Shortcut => docs::build_shortcut,
            FileKind::Bibliography => docs::build_bibliography,
            FileKind::Playlist => docs::build_playlist,
            FileKind::Track => docs::build_track,
            FileKind::Layered => docs::build_layered,
            FileKind::Iwork => docs::build_layered,
            FileKind::Har => docs::build_har,
            FileKind::Avro => docs::build_avro,
            FileKind::Arrow => docs::build_arrow,
            FileKind::Orc => docs::build_orc,
            FileKind::Hdf5 => docs::build_hdf5,
            FileKind::Metafile => docs::build_metafile,
            FileKind::Graphviz => docs::build_graphviz,
            _ => return None,
        })
    }

    /// true if kind has a structured preview
    pub fn has_builder(self) -> bool {
        self.doc_builder().is_some() || self.data_builder().is_some()
    }

    /// true if kind has a preview of its source (raw), not only rendered
    pub fn has_raw_builder(self) -> bool {
        // Word and OpenDocument text: pages / text
        self.data_tree_builder().is_some()
            || matches!(
                self,
                FileKind::Document
                    | FileKind::Ole
                    | FileKind::Rtf
                    | FileKind::Comic
                    | FileKind::Track
                    | FileKind::Layered
                    | FileKind::Metafile
                    | FileKind::Graphviz
                    | FileKind::Iwork
                    | FileKind::Har
            )
    }
}

impl PreviewInput<'_> {
    /// true if the builder of input reads the whole file at input.path (not
    /// only its text)
    pub fn reads_file(&self) -> bool {
        let cut = self.text.is_none() || self.text_truncated;
        self.kind == FileKind::Mail
            || (cut
                && matches!(
                    self.kind,
                    FileKind::Log | FileKind::Rtf | FileKind::Notebook | FileKind::Track | FileKind::Har
                ))
    }
}

/// PreviewInput::build() of an Input
fn build_input(input: &Input, cancellable: Option<&gio::Cancellable>) -> Built {
    match input.kind.doc_builder() {
        Some(build) => build(input, cancellable),
        None if input.kind.data_builder().is_some() => build_data(input),
        None => Err(io_error(gio::IOErrorEnum::NotSupported, tr("no preview for this format yet").as_bytes())),
    }
}

impl PreviewInput<'_> {
    /// The structured preview of input, else why there is none
    pub fn build(&self, cancellable: Option<&gio::Cancellable>) -> Built {
        build_input(&self.input(), cancellable)
    }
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
    kind: Option<&mut FileKind>,
) -> Built {
    let stream = gio::File::for_path(glib::path_from_bytes(path)).read(cancellable)?;
    let size = std::fs::metadata(glib::path_from_bytes(path)).map_or(-1, |m| m.len() as i64);
    let cap = text_limit.max(SNIFF_BYTES);
    let mut data = vec![0u8; cap + 1];
    let read = |buf: &mut [u8]| match stream.read_all(buf, cancellable) {
        Ok((n, None)) => Ok(n),
        Ok((_, Some(e))) | Err(e) => Err(BuildError::Failed(e)),
    };
    let mut len = read(&mut data[..SNIFF_BYTES])?;
    let (path, name) = (path.to_vec(), glib::lossy(name));
    let (found, is_text) = (file_kind_detect(name.as_bytes(), &data[..len]), file_content_is_text(&data[..len]));
    if let Some(kind) = kind {
        *kind = found;
    }
    if is_text && len == SNIFF_BYTES && cap > len {
        len += read(&mut data[len..cap])?;
    }
    drop(stream);
    let text =
        if is_text { Some(glib::lossy(crate::core::text_encoding::to_utf8(&data[..len]).0.as_bytes())) } else { None };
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
    input.build(cancellable)
}

// --- Hex dump ---

/// The hex dump of data, the first bytes of a file named name of a kind and
/// size, with the reason it has no other preview
pub fn preview_format_hex_dump(name: &[u8], kind: FileKind, size: i64, data: &[u8], reason: Option<&[u8]>) -> OwnedDoc {
    let len = data.len();
    let mut out = mono_doc(false);
    let mut doc = out.writer();
    let size_str = size_text(size);
    let label = kind.label();
    let mut header = match label {
        Some(label) if kind != FileKind::Binary => {
            // TRANSLATORS: %s is a file kind, e.g. "Archive"
            let label = ctr("file kind", label);
            glib::printf_s(&tr("[ %s file ]"), label.as_bytes())
        }
        _ => tr("[ Binary file ]").into_bytes(),
    };
    header.push(b' ');
    header.extend_from_slice(glib::until_nul(name));
    header.extend_from_slice(b" (");
    header.extend_from_slice(&size_str);
    header.extend_from_slice(b")\n");
    if let Some(reason) = reason {
        let format = if kind == FileKind::Binary {
            tr("Cannot show the file: %s.\n")
        } else {
            tr("Cannot show the content: %s.\n")
        };
        header.extend_from_slice(&glib::printf_s(&format, reason));
    }
    if size >= 0 && (len as i64) < size {
        let shown = format_size(len as u64);
        header.extend_from_slice(&glib::printf_s(&tr("Showing the first %s.\n"), &shown));
    }
    header.push(b'\n');
    doc.append_styled(PreviewStyle::Dim, &header);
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
                doc.add_span(start, start + HEX_OFFSET_WIDTH, PreviewStyle::Dim);
                doc.add_span(start + HEX_ASCII_COLUMN, start + HEX_LINE_WIDTH as i32, PreviewStyle::String);
            }
            doc.append(b"\n");
        }
    }
    drop(doc);
    out
}

/// The kinds of the PreviewDoc formats the builders return
pub(crate) const SOURCE_HTML: DocFormat = DocFormat::Html;
pub(crate) const SOURCE_MARKDOWN: DocFormat = DocFormat::Markdown;
