//! Safe writing of a PreviewDoc (part of preview_doc.rs): the parsers of
//! file formats fill a document through a DocWriter, with byte slices and
//! no raw pointer. The C-shaped functions of preview_doc.rs stay for the
//! callers not moved yet.

use super::*;
use std::marker::PhantomData;
use std::ptr::null;

/// A document being written, borrowed for 'a
pub struct DocWriter<'a> {
    doc: *mut PreviewDoc,
    _doc: PhantomData<&'a mut PreviewDoc>,
}

impl DocWriter<'_> {
    /// # Safety
    /// `doc` is a PreviewDoc of preview_doc_new(), alive and used through
    /// nothing else while the writer lives.
    pub unsafe fn from_raw(doc: *mut PreviewDoc) -> Self {
        DocWriter { doc, _doc: PhantomData }
    }

    /// The document, for the C-shaped functions
    pub fn as_ptr(&mut self) -> *mut PreviewDoc {
        self.doc
    }

    /// doc->monospace and doc->wrap
    pub fn set_layout(&mut self, monospace: bool, wrap: bool) {
        // SAFETY: a document (from_raw())
        unsafe { set_layout(self.doc, monospace, wrap) }
    }

    /// doc->monospace only (wrap kept)
    pub fn set_monospace(&mut self) {
        // SAFETY: a document (from_raw())
        unsafe { set_monospace(self.doc) }
    }

    /// Its text so far
    pub fn text(&self) -> &[u8] {
        // SAFETY: a document, not changed while &self is borrowed
        unsafe { text(self.doc) }
    }

    /// Its length in characters: where the next text starts
    pub fn offset(&self) -> c_int {
        // SAFETY: a document
        unsafe { (*self.doc).n_chars }
    }

    /// Appends bytes (made valid UTF-8)
    pub fn append(&mut self, text: &[u8]) {
        // SAFETY: a document; text is text.len() bytes
        unsafe { append(self.doc, text) }
    }

    /// Appends bytes in a style (preview_doc_append(), up to a NUL byte)
    pub fn append_styled(&mut self, style: c_int, text: &[u8]) {
        let text = glib::cstring(text);
        // SAFETY: a document and a C string
        unsafe { preview_doc_append(self.doc, style, text.as_ptr()) }
    }

    /// A style on the characters start..end
    pub fn add_span(&mut self, start: c_int, end: c_int, style: c_int) {
        // SAFETY: a document
        unsafe { preview_doc_add_span(self.doc, start, end, style) }
    }

    /// A title line, its subtitle dimmed below when there is one
    pub fn title(&mut self, title: &[u8], subtitle: Option<&[u8]>) {
        let title = glib::cstring(title);
        let subtitle = subtitle.map(glib::cstring);
        // SAFETY: a document and C strings
        unsafe { preview_doc_title(self.doc, title.as_ptr(), subtitle.as_ref().map_or(null(), |s| s.as_ptr())) }
    }

    /// A section heading
    pub fn section(&mut self, title: &[u8]) {
        let title = glib::cstring(title);
        // SAFETY: a document and a C string
        unsafe { preview_doc_section(self.doc, title.as_ptr()) }
    }

    /// A "label  value" line (nothing for an empty value)
    pub fn field(&mut self, label: &[u8], value: &[u8]) {
        self.field_styled(label, value, STYLE_PLAIN);
    }

    /// A "label  value" line, the value in a style
    pub fn field_styled(&mut self, label: &[u8], value: &[u8], style: c_int) {
        let (label, value) = (glib::cstring(label), glib::cstring(value));
        // SAFETY: a document and C strings
        unsafe { preview_doc_field_styled(self.doc, label.as_ptr(), value.as_ptr(), style) }
    }

    /// An indented line
    pub fn item(&mut self, text: &[u8]) {
        let text = glib::cstring(text);
        // SAFETY: a document and a C string
        unsafe { preview_doc_item(self.doc, text.as_ptr()) }
    }

    /// An image (the bytes of a PNG, a JPEG...) shown at most max_width
    /// pixels wide
    pub fn add_image(&mut self, data: &gtk4::glib::Bytes, max_width: c_int) {
        use gtk4::glib::translate::ToGlibPtr;
        let data: *const gtk4::glib::ffi::GBytes = data.to_glib_none().0;
        // SAFETY: a document and a GBytes (the document takes a reference)
        unsafe { preview_doc_add_image(self.doc, data.cast_mut().cast(), max_width) }
    }

    /// A dimmed line
    pub fn note(&mut self, text: &[u8]) {
        let text = glib::cstring(text);
        // SAFETY: a document and a C string
        unsafe { preview_doc_note(self.doc, text.as_ptr()) }
    }

    /// Pixels (premultiplied ARGB32, stride bytes a row) shown at most
    /// max_width pixels wide; nothing when the bytes are too few
    pub fn add_pixels(&mut self, data: &gtk4::glib::Bytes, width: c_int, height: c_int, stride: c_int, max_width: c_int) {
        use gtk4::glib::translate::ToGlibPtr;
        let data: *const gtk4::glib::ffi::GBytes = data.to_glib_none().0;
        // SAFETY: a document and a GBytes (the document takes a reference)
        unsafe { preview_doc_add_pixels(self.doc, data.cast_mut().cast(), width, height, stride, max_width) }
    }

    /// doc->paged: a document of pages (slides), each its own picture
    pub fn set_paged(&mut self, paged: bool) {
        // SAFETY: a document
        unsafe { (*self.doc).paged = paged as Gboolean }
    }

    /// doc->image_zoom: the zoom the pictures were drawn at
    pub fn set_image_zoom(&mut self, zoom: f64) {
        // SAFETY: a document
        unsafe { (*self.doc).image_zoom = zoom }
    }

    /// doc->parts_drawn and doc->parts: drawn pages of all of them
    pub fn set_parts(&mut self, drawn: c_uint, parts: c_uint) {
        // SAFETY: a document
        unsafe {
            (*self.doc).parts_drawn = drawn;
            (*self.doc).parts = parts;
        }
    }
}

/// A document owned by Rust code: freed when dropped unless taken
pub struct OwnedDoc(*mut PreviewDoc);

impl OwnedDoc {
    pub fn new() -> Self {
        OwnedDoc(preview_doc_new())
    }

    /// A document of a format given by its source (PREVIEW_DOC_HTML...),
    /// up to a NUL byte
    pub fn new_source(format: c_int, source: &[u8]) -> Self {
        // SAFETY: a new string, taken by the document
        OwnedDoc(unsafe { preview_doc_new_source(format, glib::strdup(source)) })
    }

    /// Writes into it
    pub fn writer(&mut self) -> DocWriter<'_> {
        // SAFETY: a document of preview_doc_new(), borrowed with self
        unsafe { DocWriter::from_raw(self.0) }
    }

    /// Its text
    pub fn text(&self) -> &[u8] {
        // SAFETY: a document, not changed while &self is borrowed
        unsafe { text(self.0) }
    }

    /// Its spans
    pub fn spans(&self) -> &[PreviewSpan] {
        // SAFETY: a document, not changed while &self is borrowed
        unsafe { spans(self.0) }
    }

    /// The document, for the C-shaped functions (still owned)
    pub fn as_ptr(&self) -> *mut PreviewDoc {
        self.0
    }

    /// The document, now the caller's (preview_doc_free())
    pub fn into_raw(self) -> *mut PreviewDoc {
        let doc = self.0;
        std::mem::forget(self);
        doc
    }
}

impl Default for OwnedDoc {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for OwnedDoc {
    fn drop(&mut self) {
        // SAFETY: a document of preview_doc_new(), not taken
        unsafe { preview_doc_free(self.0) }
    }
}

impl DocWriter<'_> {
    /// Adds a table (copied)
    pub fn add_table(&mut self, table: &DocTable) {
        // SAFETY: a document and a table
        unsafe { preview_doc_add_table(self.doc, table.0) }
    }
}

/// A table being built, freed when dropped
pub struct DocTable(*mut PreviewTable);

/// C strings of cells, then the pointers to them (n of them: missing ones NULL)
fn cell_ptrs<S: AsRef<[u8]>>(cells: &[S], n: usize) -> (Vec<std::ffi::CString>, Vec<*const c_char>) {
    let owned: Vec<std::ffi::CString> = cells.iter().map(|c| glib::cstring(c.as_ref())).collect();
    let mut ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
    ptrs.resize(n.max(ptrs.len()), null());
    (owned, ptrs)
}

impl DocTable {
    pub fn new(n_cols: c_uint) -> Self {
        DocTable(preview_table_new(n_cols))
    }

    fn n_cols(&self) -> usize {
        // SAFETY: a table
        unsafe { preview_table_get_n_cols(self.0) as usize }
    }

    /// Its rows so far
    pub fn n_rows(&self) -> c_uint {
        // SAFETY: a table
        unsafe { preview_table_get_n_rows(self.0) }
    }

    /// The header cells (missing ones empty)
    pub fn set_header<S: AsRef<[u8]>>(&mut self, cells: &[S]) {
        let (_owned, ptrs) = cell_ptrs(cells, self.n_cols());
        // SAFETY: a table and n_cols C strings or NULL
        unsafe { preview_table_set_header(self.0, ptrs.as_ptr()) }
    }

    /// A row (missing cells empty)
    pub fn add_row<S: AsRef<[u8]>>(&mut self, cells: &[S]) {
        let (_owned, ptrs) = cell_ptrs(cells, 0);
        // SAFETY: a table and ptrs.len() C strings
        unsafe { preview_table_add_row(self.0, ptrs.as_ptr(), ptrs.len() as c_uint) }
    }

    pub fn set_row_numbers(&mut self, row_numbers: bool) {
        // SAFETY: a table
        unsafe { preview_table_set_row_numbers(self.0, row_numbers as Gboolean) }
    }

    pub fn set_right_aligned(&mut self, col: c_uint) {
        // SAFETY: a table
        unsafe { preview_table_set_right_aligned(self.0, col) }
    }

    pub fn set_max_cell_width(&mut self, width: c_uint) {
        // SAFETY: a table
        unsafe { preview_table_set_max_cell_width(self.0, width) }
    }
}

impl Drop for DocTable {
    fn drop(&mut self) {
        // SAFETY: a table of preview_table_new()
        unsafe { preview_table_free(self.0) }
    }
}

impl DocWriter<'_> {
    /// The path of the value at a character offset (up to a NUL)
    pub fn add_path(&mut self, start: c_int, path: &[u8]) {
        let path = glib::cstring(path);
        // SAFETY: a document and a C string
        unsafe { preview_doc_add_path(self.doc, start, path.as_ptr()) }
    }

    /// A fold point on the characters start..end, its id up to a NUL
    pub fn add_fold(&mut self, start: c_int, end: c_int, id: Option<&[u8]>, folded: bool) {
        let id = id.map(glib::cstring);
        // SAFETY: a document and a C string or NULL
        unsafe { preview_doc_add_fold(self.doc, start, end, id.as_ref().map_or(null(), |i| i.as_ptr()), folded as Gboolean) }
    }
}

/// Whether a block (id up to a NUL) of a depth is folded at a level, its
/// toggle in fold counted
pub fn fold_is_folded(fold: Option<&PreviewFold>, id: Option<&[u8]>, depth: c_int, level: c_int) -> bool {
    let id = id.map(glib::cstring);
    let fold = fold.map_or(null(), |f| f as *const PreviewFold);
    // SAFETY: NULL or a fold; NULL or a C string
    unsafe { preview_fold_is_folded(fold, id.as_ref().map_or(null(), |i| i.as_ptr()), depth, level) != 0 }
}

impl OwnedDoc {
    /// Its fold points
    pub fn folds(&self) -> &[PreviewFoldPoint] {
        // SAFETY: a document, its GArray of PreviewFoldPoint not changed
        // while &self is borrowed
        unsafe { items((*self.0).folds) }
    }

    /// The fold point of an id (up to a NUL)
    pub fn fold_find(&self, id: &[u8]) -> Option<&PreviewFoldPoint> {
        let id = glib::cstring(id);
        // SAFETY: a document and a C string; the point is the document's
        unsafe { preview_doc_fold_find(self.0, id.as_ptr()).as_ref() }
    }

    /// Whether it shows in a monospace font
    pub fn monospace(&self) -> bool {
        // SAFETY: a document
        unsafe { (*self.0).monospace != 0 }
    }

    /// The innermost fold point around a character offset
    pub fn fold_at(&self, offset: c_int) -> Option<&PreviewFoldPoint> {
        // SAFETY: a document; the point is the document's
        unsafe { preview_doc_fold_at(self.0, offset).as_ref() }
    }

    /// The path of the value at a character offset
    pub fn path_at(&self, offset: c_int) -> Option<&[u8]> {
        // SAFETY: a document; the path is the document's
        unsafe { glib::cstr(preview_doc_path_at(self.0, offset)) }
    }
}

/// A fold state owned by Rust code, freed when dropped
pub struct OwnedFold(*mut PreviewFold);

impl OwnedFold {
    pub fn new(level: c_int) -> Self {
        OwnedFold(preview_fold_new(level))
    }

    pub fn get(&self) -> &PreviewFold {
        // SAFETY: a fold of preview_fold_new()
        unsafe { &*self.0 }
    }

    /// Opens a folded block or folds an open one, by id (up to a NUL)
    pub fn toggle(&mut self, id: &[u8]) {
        let id = glib::cstring(id);
        // SAFETY: a fold of preview_fold_new() and a C string
        unsafe { preview_fold_toggle(self.0, id.as_ptr()) }
    }

    /// Folds to level, the blocks toggled by hand forgotten
    pub fn set_level(&mut self, level: c_int) {
        extern "C" {
            fn g_hash_table_remove_all(table: *mut glib::GHashTable);
        }
        // SAFETY: a fold of preview_fold_new(), its toggled set a hash table
        unsafe {
            (*self.0).level = level;
            g_hash_table_remove_all((*self.0).toggled);
        }
    }

    /// A copy for the C-shaped callers (preview_fold_free())
    pub fn copy_raw(&self) -> *mut PreviewFold {
        // SAFETY: a fold of preview_fold_new()
        unsafe { preview_fold_copy(self.0) }
    }
}

impl Drop for OwnedFold {
    fn drop(&mut self) {
        // SAFETY: a fold of preview_fold_new(), freed once
        unsafe { preview_fold_free(self.0) }
    }
}

/// A count with thousands separators ("12,345"), as preview_doc_count()
pub fn count_text(n: u64) -> Vec<u8> {
    count(n)
}

impl DocWriter<'_> {
    /// A style with an argument (a font, a scale...) on start..end
    pub fn add_arg_span(&mut self, start: c_int, end: c_int, style: c_int, arg: &[u8]) {
        let arg = glib::cstring(arg);
        // SAFETY: a document and a C string
        unsafe { preview_doc_add_arg_span(self.doc, start, end, style, arg.as_ptr()) }
    }

    /// A style with a colour argument (0xRRGGBB) on start..end
    pub fn add_color_span(&mut self, start: c_int, end: c_int, style: c_int, rgb: u32) {
        let color = preview_color_format(rgb);
        // SAFETY: a document and a C string of ours, freed here
        unsafe {
            preview_doc_add_arg_span(self.doc, start, end, style, color);
            glib::g_free(color.cast());
        }
    }

    /// A paragraph layout on start..end
    pub fn add_paragraph_span(&mut self, start: c_int, end: c_int, layout: &PreviewParagraph) {
        // SAFETY: a document and a layout
        unsafe { preview_doc_add_paragraph_span(self.doc, start, end, layout) }
    }

    /// Appends another document: its text, spans and pictures
    pub fn append_doc(&mut self, other: &OwnedDoc) {
        // SAFETY: two documents
        unsafe { preview_doc_append_doc(self.doc, other.0) }
    }
}

/// The character a list bullet shows (preview_symbol_text()): text in a
/// symbol font (None: none) mapped to its Unicode look, "•" for none
pub fn symbol_text(text: Option<&[u8]>, font: Option<&[u8]>) -> Vec<u8> {
    let text = text.map(glib::cstring);
    let font = font.map(glib::cstring);
    // SAFETY: C strings or NULL; the result is a new string
    unsafe { glib::take(preview_symbol_text(text.as_ref().map_or(null(), |t| t.as_ptr()), font.as_ref().map_or(null(), |f| f.as_ptr()))) }.unwrap_or_default()
}

impl OwnedDoc {
    /// A document a C-shaped function made, now owned
    ///
    /// # Safety
    /// `doc` is a document of preview_doc_new() nobody else frees
    pub unsafe fn from_raw(doc: *mut PreviewDoc) -> OwnedDoc {
        assert!(!doc.is_null());
        OwnedDoc(doc)
    }
}

impl OwnedDoc {
    /// Its format (PREVIEW_DOC_TEXT, PREVIEW_DOC_HTML...)
    pub fn format(&self) -> c_int {
        // SAFETY: a document
        unsafe { (*self.0).format }
    }
}

impl DocWriter<'_> {
    /// doc->scroll_to_end: shown from its end (logs)
    pub fn set_scroll_to_end(&mut self, end: bool) {
        // SAFETY: a document
        unsafe { (*self.doc).scroll_to_end = end as Gboolean }
    }

    /// doc->label_width: the width of the labels of its fields
    pub fn set_label_width(&mut self, width: c_int) {
        // SAFETY: a document
        unsafe { (*self.doc).label_width = width }
    }

    /// doc->pages: the pages it has (PgUp / PgDn), 0 for none
    pub fn set_pages(&mut self, pages: c_uint) {
        // SAFETY: a document
        unsafe { (*self.doc).pages = pages }
    }

    /// A font file the viewer loads to show its samples
    pub fn add_font_file(&mut self, path: &[u8]) {
        let path = glib::cstring(path);
        // SAFETY: a document and a C string
        unsafe { preview_doc_add_font_file(self.doc, path.as_ptr()) }
    }
}

/// A colour written "RRGGBB" or "#RRGGBB" (preview_color_parse())
pub fn color_parse(text: &[u8]) -> Option<u32> {
    let t = glib::until_nul(text);
    let t = t.strip_prefix(b"#").unwrap_or(t);
    let mut v: u32 = 0;
    for i in 0..6 {
        let d = t.get(i).and_then(|&c| (c as char).to_digit(16))?;
        v = (v << 4) | d;
    }
    (t.len() == 6).then_some(v)
}
