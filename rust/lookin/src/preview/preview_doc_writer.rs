//! Writing of a PreviewDoc (part of preview_doc.rs): the parsers of file
//! formats fill a document through a DocWriter, with byte slices; texts and
//! names stop at a NUL byte, as the C strings they were.

#![forbid(unsafe_code)]

use super::*;
use crate::preview::preview_doc::DocFormat;
use crate::preview::preview_doc::PreviewStyle;

/// A document being written, borrowed for 'a
pub struct DocWriter<'a> {
    doc: &'a mut PreviewDoc,
}

impl DocWriter<'_> {
    /// doc->monospace and doc->wrap
    pub fn set_layout(&mut self, monospace: bool, wrap: bool) {
        self.doc.monospace = monospace;
        self.doc.wrap = wrap;
    }

    /// doc->monospace only (wrap kept)
    pub fn set_monospace(&mut self) {
        self.doc.monospace = true;
    }

    /// Its text so far
    pub fn text(&self) -> &[u8] {
        self.doc.text()
    }

    /// Its length in characters: where the next text starts
    pub fn offset(&self) -> c_int {
        self.doc.n_chars
    }

    /// Appends bytes (made valid UTF-8)
    pub fn append(&mut self, text: &[u8]) {
        self.doc.append(text)
    }

    /// Appends bytes in a style (up to a NUL byte)
    pub fn append_styled(&mut self, style: PreviewStyle, text: &[u8]) {
        self.doc.append_styled(style, glib::until_nul(text))
    }

    /// A style on the characters start..end
    pub fn add_span(&mut self, start: c_int, end: c_int, style: PreviewStyle) {
        self.doc.add_span(start, end, style)
    }

    /// A title line, its subtitle dimmed below when there is one
    pub fn title(&mut self, title: &[u8], subtitle: Option<&[u8]>) {
        self.doc.title(glib::until_nul(title), subtitle.map(glib::until_nul))
    }

    /// A section heading
    pub fn section(&mut self, title: &[u8]) {
        self.doc.section(glib::until_nul(title))
    }

    /// A "label  value" line (nothing for an empty value)
    pub fn field(&mut self, label: &[u8], value: &[u8]) {
        self.field_styled(label, value, PreviewStyle::Plain);
    }

    /// A "label  value" line, the value in a style
    pub fn field_styled(&mut self, label: &[u8], value: &[u8], style: PreviewStyle) {
        self.doc.field_styled(glib::until_nul(label), glib::until_nul(value), style)
    }

    /// An indented line
    pub fn item(&mut self, text: &[u8]) {
        self.doc.item(glib::until_nul(text))
    }

    /// An image (the bytes of a PNG, a JPEG...) shown at most max_width
    /// pixels wide
    pub fn add_image(&mut self, data: &gtk4::glib::Bytes, max_width: c_int) {
        self.doc.add_image(data, max_width)
    }

    /// A dimmed line
    pub fn note(&mut self, text: &[u8]) {
        self.doc.note(glib::until_nul(text))
    }

    /// Pixels (premultiplied ARGB32, stride bytes a row) shown at most
    /// max_width pixels wide; nothing when the bytes are too few
    pub fn add_pixels(
        &mut self,
        data: &gtk4::glib::Bytes,
        width: c_int,
        height: c_int,
        stride: c_int,
        max_width: c_int,
    ) {
        self.doc.add_pixels(data, width, height, stride, max_width)
    }

    /// doc->paged: a document of pages (slides), each its own picture
    pub fn set_paged(&mut self, paged: bool) {
        self.doc.paged = paged;
    }

    /// doc->image_zoom: the zoom the pictures were drawn at
    pub fn set_image_zoom(&mut self, zoom: f64) {
        self.doc.image_zoom = zoom;
    }

    /// doc->parts_drawn and doc->parts: drawn pages of all of them
    pub fn set_parts(&mut self, drawn: c_uint, parts: c_uint) {
        self.doc.parts_drawn = drawn;
        self.doc.parts = parts;
    }

    /// The names of the tables of its file, and the one the document shows
    /// (None: all of them, called all: "All Sheets")
    pub fn set_sheets(&mut self, names: Vec<Vec<u8>>, shown: Option<u32>, all: &[u8]) {
        self.doc.all_sheets = all.to_vec();
        self.doc.sheets = names;
        self.doc.sheet = shown;
    }

    /// Adds a table (copied)
    pub fn add_table(&mut self, table: &DocTable) {
        self.doc.add_table(&table.0)
    }

    /// The path of the value at a character offset (up to a NUL)
    pub fn add_path(&mut self, start: c_int, path: &[u8]) {
        self.doc.add_path(start, glib::until_nul(path))
    }

    /// A fold point on the characters start..end, its id up to a NUL
    pub fn add_fold(&mut self, start: c_int, end: c_int, id: Option<&[u8]>, folded: bool) {
        self.doc.add_fold(start, end, id.map(glib::until_nul), folded)
    }

    /// A style with an argument (a font, a scale...) on start..end
    pub fn add_arg_span(&mut self, start: c_int, end: c_int, style: PreviewStyle, arg: &[u8]) {
        self.doc.add_arg_span(start, end, style, glib::until_nul(arg))
    }

    /// A style with a colour argument (0xRRGGBB) on start..end
    pub fn add_color_span(&mut self, start: c_int, end: c_int, style: PreviewStyle, rgb: u32) {
        self.doc.add_arg_span(start, end, style, color_format(rgb).as_bytes())
    }

    /// A paragraph layout on start..end
    pub fn add_paragraph_span(&mut self, start: c_int, end: c_int, layout: &PreviewParagraph) {
        self.doc.add_paragraph_span(start, end, layout)
    }

    /// Appends another document: its text, spans and pictures
    pub fn append_doc(&mut self, other: &OwnedDoc) {
        self.doc.append_doc(other)
    }

    /// doc->scroll_to_end: shown from its end (logs)
    pub fn set_scroll_to_end(&mut self, end: bool) {
        self.doc.scroll_to_end = end;
    }

    /// doc->label_width: the width of the labels of its fields
    pub fn set_label_width(&mut self, width: c_int) {
        self.doc.label_width = width;
    }

    /// doc->pages: the pages it has (PgUp / PgDn), 0 for none
    pub fn set_pages(&mut self, pages: c_uint) {
        self.doc.pages = pages;
    }

    /// A font file the viewer loads to show its samples
    pub fn add_font_file(&mut self, path: &[u8]) {
        self.doc.add_font_file(glib::until_nul(path))
    }
}

/// A document owned by Rust code (a PreviewDoc: read through Deref)
#[derive(Clone, Debug, Default)]
pub struct OwnedDoc(PreviewDoc);

impl OwnedDoc {
    pub fn new() -> Self {
        OwnedDoc(PreviewDoc::new())
    }

    /// A document of a format given by its source (DocFormat::Html...),
    /// up to a NUL byte
    pub fn new_source(format: DocFormat, source: &[u8]) -> Self {
        OwnedDoc(PreviewDoc::new_source(format, source))
    }

    /// Writes into it
    pub fn writer(&mut self) -> DocWriter<'_> {
        DocWriter { doc: &mut self.0 }
    }

    /// The fold point of an id (up to a NUL)
    pub fn fold_find(&self, id: &[u8]) -> Option<&PreviewFoldPoint> {
        self.0.fold_find(glib::until_nul(id))
    }

    /// The document itself
    pub fn into_inner(self) -> PreviewDoc {
        self.0
    }
}

impl std::ops::Deref for OwnedDoc {
    type Target = PreviewDoc;

    fn deref(&self) -> &PreviewDoc {
        &self.0
    }
}

impl std::ops::DerefMut for OwnedDoc {
    fn deref_mut(&mut self) -> &mut PreviewDoc {
        &mut self.0
    }
}

/// A table being built
#[derive(Clone, Debug)]
pub struct DocTable(PreviewTable);

impl DocTable {
    pub fn new(n_cols: c_uint) -> Self {
        DocTable(PreviewTable::new(n_cols))
    }

    /// Its rows so far
    pub fn n_rows(&self) -> c_uint {
        self.0.n_rows()
    }

    /// The header cells (missing ones empty)
    pub fn set_header<S: AsRef<[u8]>>(&mut self, cells: &[S]) {
        self.0.set_header(cells)
    }

    /// A row (missing cells empty)
    pub fn add_row<S: AsRef<[u8]>>(&mut self, cells: &[S]) {
        self.0.add_row(cells)
    }

    /// A row and the number shown before it
    pub fn add_numbered_row<S: AsRef<[u8]>>(&mut self, number: c_uint, cells: &[S]) {
        self.0.add_numbered_row(number, cells)
    }

    /// Its columns sort, sorted by sort now (sheet: its index in the file)
    pub fn set_sortable(&mut self, sheet: u32, sort: Option<TableSort>) {
        self.0.set_sortable(sheet, sort)
    }

    /// Row r (among those added) names the columns
    pub fn set_names_row(&mut self, r: Option<usize>) {
        self.0.set_names_row(r)
    }

    pub fn set_row_numbers(&mut self, row_numbers: bool) {
        self.0.set_row_numbers(row_numbers)
    }

    pub fn set_right_aligned(&mut self, col: c_uint) {
        self.0.set_right_aligned(col)
    }

    pub fn set_max_cell_width(&mut self, width: c_uint) {
        self.0.set_max_cell_width(width)
    }
}

/// A fold state owned by Rust code (a PreviewFold: read through Deref)
#[derive(Clone, Debug, Default)]
pub struct OwnedFold(PreviewFold);

impl OwnedFold {
    pub fn new(level: c_int) -> Self {
        OwnedFold(PreviewFold::new(level))
    }

    pub fn get(&self) -> &PreviewFold {
        &self.0
    }

    /// Opens a folded block or folds an open one, by id (up to a NUL)
    pub fn toggle(&mut self, id: &[u8]) {
        self.0.toggle(glib::until_nul(id))
    }

    /// Folds to level, the blocks toggled by hand forgotten
    pub fn set_level(&mut self, level: c_int) {
        self.0.set_level(level)
    }
}

impl std::ops::Deref for OwnedFold {
    type Target = PreviewFold;

    fn deref(&self) -> &PreviewFold {
        &self.0
    }
}
