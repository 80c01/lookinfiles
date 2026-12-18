//! preview_doc (styled preview documents, tables).

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::glib::array_items;
use lookin::preview::preview_doc::*;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "preview_doc",
    display: false,
    cases: &[
        ("append_offsets", append_offsets),
        ("card", card),
        ("image_placeholder", image_placeholder),
        ("pixels", pixels),
        ("font_span", font_span),
        ("text_width", text_width),
        ("numbers", numbers),
        ("table", table),
        ("table_row_numbers_and_cut", table_row_numbers_and_cut),
        ("source_doc", source_doc),
        ("paragraph_span", paragraph_span),
        ("append_doc", append_doc),
        ("folds", folds),
        ("paths", paths),
        ("colors", colors),
        ("symbol_text", symbol_text),
    ],
    ..Suite::BASE
};

// PreviewStyle (src/preview/preview_doc.h)
const PREVIEW_STYLE_PLAIN: c_int = 0;
const PREVIEW_STYLE_TITLE: c_int = 1;
const PREVIEW_STYLE_DIM: c_int = 2;
const PREVIEW_STYLE_SECTION: c_int = 3;
const PREVIEW_STYLE_BOLD: c_int = 4;
const PREVIEW_STYLE_ITALIC: c_int = 5;
const PREVIEW_STYLE_HEADER: c_int = 8;
const PREVIEW_STYLE_ROW_ALT: c_int = 9;
const PREVIEW_STYLE_NUMBER: c_int = 13;
const PREVIEW_STYLE_FONT: c_int = 33;
const PREVIEW_STYLE_COLOR: c_int = 39;
const PREVIEW_STYLE_PARAGRAPH: c_int = 41;
// PreviewDocFormat, PreviewAlign, PREVIEW_FOLD_* (src/preview/preview_doc.h)
use lookin::preview::preview_doc::PREVIEW_DOC_HTML;
const PREVIEW_ALIGN_CENTER: c_int = 1;
use lookin::preview::preview_doc::PREVIEW_FOLD_AUTO;
const PREVIEW_FOLD_OPEN: c_int = c_int::MAX;
/// PREVIEW_DOC_IMAGE_CHAR (src/preview/preview_doc.h)
const IMAGE_CHAR: &str = "\u{fffc}";

/// A PreviewDoc freed when dropped (g_autoptr(PreviewDoc))
struct Doc(*mut PreviewDoc);

impl Drop for Doc {
    fn drop(&mut self) {
        // SAFETY: a doc of preview_doc_new*()
        unsafe { preview_doc_free(self.0) };
    }
}

impl Doc {
    fn new() -> Doc {
        Doc(preview_doc_new())
    }
    fn d(&self) -> &mut PreviewDoc {
        // SAFETY: a live doc
        unsafe { &mut *self.0 }
    }
    fn text(&self) -> &str {
        // SAFETY: the GString of a live doc
        unsafe { CStr::from_ptr((*self.d().text).str) }.to_str().expect("UTF-8")
    }
    fn text_len(&self) -> usize {
        // SAFETY: the GString of a live doc
        unsafe { (*self.d().text).len }
    }
    fn spans(&self) -> &[PreviewSpan] {
        // SAFETY: the GArray of PreviewSpan of a live doc
        unsafe { array_items(self.d().spans) }
    }
    fn images(&self) -> &[PreviewImage] {
        // SAFETY: the GArray of PreviewImage of a live doc
        unsafe { array_items(self.d().images) }
    }
    fn offset(&self) -> c_int {
        // SAFETY: a live doc
        unsafe { preview_doc_offset(self.0) }
    }
    fn append(&self, style: c_int, text: &str) {
        let t = cstr(text);
        // SAFETY: a live doc, a C string
        unsafe { preview_doc_append(self.0, style, t.as_ptr()) };
    }
    fn append_len(&self, text: &[u8], len: isize) {
        // SAFETY: a live doc; text holds len bytes (-1: NUL-terminated)
        unsafe { preview_doc_append_len(self.0, text.as_ptr().cast(), len) };
    }
    /// Text of the characters [start, end) of the document
    fn span_text(&self, start: c_int, end: c_int) -> String {
        self.text().chars().skip(start as usize).take((end - start) as usize).collect()
    }
    /// Text of the first span with this style, None if none
    fn styled(&self, style: c_int) -> Option<String> {
        self.spans().iter().find(|s| s.style == style).map(|s| self.span_text(s.start, s.end))
    }
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a C string alive while compared
    unsafe { borrowed(p) }
}

fn static_bytes(data: &'static [u8]) -> *mut glib::ffi::GBytes {
    // SAFETY: static data
    unsafe { glib::ffi::g_bytes_new_static(data.as_ptr().cast(), data.len()) }
}

fn unref_bytes(b: *mut glib::ffi::GBytes) {
    // SAFETY: a GBytes made by the case
    unsafe { glib::ffi::g_bytes_unref(b) };
}

fn add_image(doc: &Doc, data: *mut glib::ffi::GBytes, max_width: c_int) {
    // SAFETY: a live doc and GBytes
    unsafe { preview_doc_add_image(doc.0, data.cast::<c_void>(), max_width) };
}

fn append_offsets() {
    let doc = Doc::new();
    doc.append(PREVIEW_STYLE_PLAIN, "héllo ");
    assert_eq!(doc.offset(), 6);
    doc.append(PREVIEW_STYLE_BOLD, "wörld");
    assert_eq!(doc.offset(), 11);
    assert_eq!(doc.spans().len(), 1); // PLAIN is not stored
    assert_eq!(doc.styled(PREVIEW_STYLE_BOLD).as_deref(), Some("wörld"));
    // Invalid UTF-8 is repaired, offsets stay in characters
    doc.append_len(b"a\xFFb", 3);
    // SAFETY: the GString of a live doc
    let raw = unsafe { CStr::from_ptr((*doc.d().text).str) };
    assert!(std::str::from_utf8(raw.to_bytes()).is_ok());
    assert_eq!(doc.offset() as usize, doc.text().chars().count());
    // preview_doc_appendf(doc, PREVIEW_STYLE_NUMBER, "%d", 42) (inline in
    // the C header: the text formatted, then appended)
    doc.append(PREVIEW_STYLE_NUMBER, &format!("{}", 42));
    assert_eq!(doc.styled(PREVIEW_STYLE_NUMBER).as_deref(), Some("42"));
    // Empty spans are ignored
    // SAFETY: a live doc
    unsafe { preview_doc_add_span(doc.0, 3, 3, PREVIEW_STYLE_DIM) };
    assert_eq!(doc.styled(PREVIEW_STYLE_DIM), None);
}

fn card() {
    let doc = Doc::new();
    doc.d().label_width = 8;
    // SAFETY: a live doc and C strings or NULL
    unsafe {
        preview_doc_title(doc.0, c"cert.pem".as_ptr(), c"Certificate · 1.2 kB".as_ptr());
        preview_doc_field(doc.0, c"Subject".as_ptr(), c"CN=example".as_ptr());
        preview_doc_field(doc.0, c"Empty".as_ptr(), null());
        preview_doc_field(doc.0, c"Names".as_ptr(), c"a.example\nb.example".as_ptr());
        preview_doc_section(doc.0, c"Chain".as_ptr());
        preview_doc_item(doc.0, c"root".as_ptr());
        preview_doc_note(doc.0, c"1 more".as_ptr());
    }
    assert_eq!(
        doc.text(),
        concat!(
            "cert.pem\n",
            "Certificate · 1.2 kB\n",
            "\n",
            "Subject  CN=example\n",
            "Names    a.example\n",
            "         b.example\n",
            "\n",
            "Chain\n",
            "  root\n",
            "1 more\n"
        )
    );
    assert_eq!(doc.styled(PREVIEW_STYLE_TITLE).as_deref(), Some("cert.pem"));
    assert_eq!(doc.styled(PREVIEW_STYLE_SECTION).as_deref(), Some("Chain"));
}

fn image_placeholder() {
    let doc = Doc::new();
    doc.append(PREVIEW_STYLE_PLAIN, "ab");
    let data = static_bytes(b"PNG");
    add_image(&doc, data, 100);
    unref_bytes(data);
    assert_eq!(doc.images().len(), 1);
    let image = &doc.images()[0];
    assert_eq!(image.offset, 2);
    assert_eq!(image.max_width, 100);
    assert_eq!(doc.offset(), 3);
    assert_eq!(doc.text(), format!("ab{IMAGE_CHAR}"));
}

fn pixels() {
    let doc = Doc::new();
    let px = [0u32; 2 * 3];
    // SAFETY: a copy of px
    let data = unsafe { glib::ffi::g_bytes_new(px.as_ptr().cast(), std::mem::size_of_val(&px)) };
    // SAFETY: a live doc and GBytes
    unsafe {
        preview_doc_add_pixels(doc.0, data.cast(), 2, 3, 8, 50);
        preview_doc_add_pixels(doc.0, data.cast(), 2, 4, 8, 50); // more rows than the bytes: dropped
        preview_doc_add_pixels(doc.0, data.cast(), 3, 3, 8, 50); // stride below the width: dropped
    }
    unref_bytes(data);
    assert_eq!(doc.images().len(), 1);
    let image = &doc.images()[0];
    assert_eq!(image.width, 2);
    assert_eq!(image.height, 3);
    assert_eq!(image.stride, 8);
    assert_eq!(image.max_width, 50);
    assert_eq!(doc.text(), IMAGE_CHAR);
    // Encoded images keep width 0
    let png = static_bytes(b"PNG");
    add_image(&doc, png, 10);
    unref_bytes(png);
    assert_eq!(doc.images()[1].width, 0);
}

fn font_span() {
    let doc = Doc::new();
    doc.append(PREVIEW_STYLE_PLAIN, "Sample");
    // SAFETY: a live doc and C strings
    unsafe {
        preview_doc_add_font_span(doc.0, 0, 6, c"DejaVu Sans, Bold 24".as_ptr());
        preview_doc_add_font_file(doc.0, c"/tmp/font.ttf".as_ptr());
    }
    let sp = &doc.spans()[0];
    assert_eq!(sp.style, PREVIEW_STYLE_FONT);
    assert_eq!(s(sp.arg), Some("DejaVu Sans, Bold 24"));
    // SAFETY: the GPtrArray of a live doc
    assert_eq!(unsafe { (*doc.d().font_files).len }, 1);
}

fn width(text: &[u8]) -> u32 {
    let mut t = text.to_vec();
    t.push(0);
    // SAFETY: a NUL-terminated string
    unsafe { preview_text_width(t.as_ptr().cast()) }
}

fn text_width() {
    assert_eq!(width(b"abc"), 3);
    assert_eq!(width("日本".as_bytes()), 4);
    assert_eq!(width(b"e\xCC\x81"), 1); // e + combining acute
    assert_eq!(width(b""), 0);
    // Invalid UTF-8: one column per byte, never past the end
    assert_eq!(width(b"m\xE2x"), 3);
    assert_eq!(width(b"ab\xF0"), 3);
    assert_eq!(width(b"\xE2\x82"), 2);
    assert_eq!(width(b"\xFF\xE2\x82\xAC"), 2); // bad byte + €
}

fn is_number(cell: &str) -> bool {
    let c = cstr(cell);
    // SAFETY: a C string
    unsafe { preview_cell_is_number(c.as_ptr()) != 0 }
}

fn numbers() {
    assert!(is_number("12"));
    assert!(is_number("-3.5"));
    assert!(is_number("1,234"));
    assert!(is_number("45%"));
    assert!(is_number("1e9"));
    assert!(is_number(".5"));
    assert!(is_number("$10"));
    assert!(is_number("€10"));
    assert!(is_number("£5")); // £ is two bytes, € three
    assert!(!is_number("£"));
    assert!(!is_number(""));
    assert!(!is_number("abc"));
    assert!(!is_number("2026-01-01"));
    assert!(!is_number("1e"));
    assert!(!is_number("-"));
}

/// A PreviewTable freed when dropped (g_autoptr(PreviewTable))
struct Table(*mut PreviewTable);

impl Drop for Table {
    fn drop(&mut self) {
        // SAFETY: a table of preview_table_new()
        unsafe { preview_table_free(self.0) };
    }
}

fn add_row(t: &Table, cells: &[&CStr]) {
    let ptrs: Vec<*const c_char> = cells.iter().map(|c| c.as_ptr()).collect();
    // SAFETY: a live table, n C strings
    unsafe { preview_table_add_row(t.0, ptrs.as_ptr(), ptrs.len() as u32) };
}

fn add_table(doc: &Doc, t: &Table) {
    // SAFETY: a live doc and table
    unsafe { preview_doc_add_table(doc.0, t.0) };
}

fn table() {
    let t = Table(preview_table_new(3));
    let header = [c"name".as_ptr(), c"qty".as_ptr(), c"note".as_ptr()];
    // SAFETY: a live table, 3 C strings
    unsafe { preview_table_set_header(t.0, header.as_ptr()) };
    add_row(&t, &[c"apple", c"12", c"red\nfruit"]);
    add_row(&t, &[c"kiwi", c"3"]);
    // SAFETY: a live table
    assert_eq!(unsafe { preview_table_get_n_rows(t.0) }, 2);
    let doc = Doc::new();
    add_table(&doc, &t);
    assert!(doc.d().monospace != 0);
    assert!(doc.d().wrap == 0);
    assert_eq!(
        doc.text(),
        concat!("name  │ qty │ note\n", "──────┼─────┼──────────\n", "apple │  12 │ red fruit\n", "kiwi  │   3 │ \n")
    );
    assert_eq!(doc.styled(PREVIEW_STYLE_HEADER).as_deref(), Some("name"));
    assert_eq!(doc.styled(PREVIEW_STYLE_NUMBER).as_deref(), Some("12"));
    assert_eq!(doc.styled(PREVIEW_STYLE_ROW_ALT).as_deref(), Some("kiwi  │   3 │ \n"));
}

fn table_row_numbers_and_cut() {
    let t = Table(preview_table_new(1));
    // SAFETY: a live table
    unsafe {
        preview_table_set_row_numbers(t.0, 1);
        preview_table_set_max_cell_width(t.0, 5);
    }
    for i in 0..10 {
        add_row(&t, &[if i == 0 { c"abcdefgh" } else { c"x" }]);
    }
    let doc = Doc::new();
    add_table(&doc, &t);
    let lines: Vec<&str> = doc.text().split('\n').collect();
    assert_eq!(lines[0], " 1 │ abcd…");
    assert_eq!(lines[9], "10 │ x");
}

fn source_doc() {
    // SAFETY: a g_malloc'd source given to the doc
    let doc = Doc(unsafe { preview_doc_new_source(PREVIEW_DOC_HTML, glib::ffi::g_strdup(c"<p>é</p>".as_ptr())) });
    assert_eq!(doc.d().format, PREVIEW_DOC_HTML);
    assert_eq!(doc.text(), "<p>é</p>");
    assert_eq!(doc.d().n_chars, 8);
}

fn parse_paragraph(arg: *const c_char, back: &mut PreviewParagraph) -> bool {
    // SAFETY: NULL or a C string, a paragraph to fill
    unsafe { preview_paragraph_parse(arg, back) != 0 }
}

fn paragraph_span() {
    let doc = Doc::new();
    doc.append(PREVIEW_STYLE_PLAIN, "Centred\n");
    let p = PreviewParagraph { align: PREVIEW_ALIGN_CENTER, left: 24, right: 0, indent: -12, above: 6, below: 8 };
    // SAFETY: a live doc and a paragraph
    unsafe { preview_doc_add_paragraph_span(doc.0, 0, 8, &p) };
    let span = &doc.spans()[0];
    assert_eq!(span.style, PREVIEW_STYLE_PARAGRAPH);
    let mut back = PreviewParagraph { align: 0, left: 0, right: 0, indent: 0, above: 0, below: 0 };
    assert!(parse_paragraph(span.arg, &mut back));
    assert_eq!(back.align, PREVIEW_ALIGN_CENTER);
    assert_eq!(back.left, 24);
    assert_eq!(back.indent, -12);
    assert_eq!(back.below, 8);
    assert!(!parse_paragraph(c"1 2 3".as_ptr(), &mut back));
    assert!(!parse_paragraph(c"9 0 0 0 0 0".as_ptr(), &mut back));
    assert!(!parse_paragraph(null(), &mut back));
}

fn append_doc_to(doc: &Doc, other: &Doc) {
    // SAFETY: two live docs
    unsafe { preview_doc_append_doc(doc.0, other.0) };
}

fn append_doc() {
    let a = Doc::new();
    a.append(PREVIEW_STYLE_BOLD, "héad ");
    let b = Doc::new();
    b.append(PREVIEW_STYLE_ITALIC, "bödy");
    // SAFETY: a live doc and a C string
    unsafe { preview_doc_add_arg_span(b.0, 0, 4, PREVIEW_STYLE_COLOR, c"#c00000".as_ptr()) };
    let png = static_bytes(b"png");
    add_image(&b, png, 100);
    unref_bytes(png);
    append_doc_to(&a, &b);
    assert_eq!(a.text(), format!("héad bödy{IMAGE_CHAR}"));
    assert_eq!(a.offset(), 10);
    assert_eq!(a.styled(PREVIEW_STYLE_ITALIC).as_deref(), Some("bödy"));
    let color = &a.spans()[2];
    assert_eq!(color.style, PREVIEW_STYLE_COLOR);
    assert_eq!(s(color.arg), Some("#c00000"));
    assert_eq!(color.start, 5);
    assert_eq!(a.images()[0].offset, 9);
}

fn color_parse(text: &str, rgb: &mut u32) -> bool {
    let t = cstr(text);
    // SAFETY: a C string and an out value
    unsafe { preview_color_parse(t.as_ptr(), rgb) != 0 }
}

fn colors() {
    let mut rgb = 0u32;
    assert!(color_parse("#1F3864", &mut rgb));
    assert_eq!(rgb, 0x1F3864);
    assert!(color_parse("c00000", &mut rgb));
    assert_eq!(rgb, 0xC00000);
    assert!(!color_parse("#12345", &mut rgb));
    assert!(!color_parse("#1234567", &mut rgb));
    assert!(!color_parse("auto", &mut rgb));
    // SAFETY: a g_malloc'd string
    let text = unsafe { owned(preview_color_format(0x0a0B0c)) };
    assert_eq!(text.as_deref(), Some("#0a0b0c"));
    assert!((preview_color_contrast(0x000000, 0xFFFFFF) - 21.0).abs() <= 0.01);
    assert!((preview_color_contrast(0x777777, 0x777777) - 1.0).abs() <= 0.01);

    let (dark_bg, dark_fg, light_bg, light_fg) = (0x121314u32, 0xD4D4D4u32, 0xFFFFFFu32, 0x1E1E1Eu32);
    // Readable colours are kept
    assert_eq!(preview_color_readable(0xFFC000, dark_bg, dark_fg), 0xFFC000);
    assert_eq!(preview_color_readable(0x1F3864, light_bg, light_fg), 0x1F3864);
    // Black text on a dark theme is the theme's text
    assert_eq!(preview_color_readable(0x000000, dark_bg, dark_fg), dark_fg);
    assert_eq!(preview_color_readable(0xFFFFFF, light_bg, light_fg), light_fg);
    // A dark blue heading is lightened, and stays blue
    let blue = preview_color_readable(0x1F3864, dark_bg, dark_fg);
    assert!(preview_color_contrast(blue, dark_bg) >= 4.5);
    assert!(blue & 0xFF > (blue >> 16) & 0xFF);
    // A yellow on white is darkened
    let yellow = preview_color_readable(0xFFFF00, light_bg, light_fg);
    assert!(preview_color_contrast(yellow, light_bg) >= 4.5);
}

fn symbol(text: Option<&str>, font: Option<&str>) -> Option<String> {
    let (t, f) = (text.map(cstr), font.map(cstr));
    // SAFETY: NULL or C strings; the result is g_malloc'd
    unsafe { owned(preview_symbol_text(t.as_ref().map_or(null(), |t| t.as_ptr()), f.as_ref().map_or(null(), |f| f.as_ptr()))) }
}

fn symbol_text() {
    assert_eq!(symbol(Some("\u{F0A7}"), None).as_deref(), Some("▪")); // U+F0A7: Wingdings square
    assert_eq!(symbol(Some("\u{B7}"), Some("Symbol")).as_deref(), Some("•"));
    assert_eq!(symbol(Some("o"), Some("Courier New")).as_deref(), Some("◦"));
    assert_eq!(symbol(Some("–"), Some("Calibri")).as_deref(), Some("–"));
    assert_eq!(symbol(None, None).as_deref(), Some("•"));
}

/// A PreviewFold freed when dropped (g_autoptr(PreviewFold))
struct Fold(*mut PreviewFold);

impl Drop for Fold {
    fn drop(&mut self) {
        // SAFETY: a fold of preview_fold_new() / _copy()
        unsafe { preview_fold_free(self.0) };
    }
}

fn is_folded(fold: *const PreviewFold, id: &str, depth: c_int, level: c_int) -> bool {
    let i = cstr(id);
    // SAFETY: NULL or a live fold, a C string
    unsafe { preview_fold_is_folded(fold, i.as_ptr(), depth, level) != 0 }
}

fn toggle(fold: &Fold, id: &str) {
    let i = cstr(id);
    // SAFETY: a live fold, a C string
    unsafe { preview_fold_toggle(fold.0, i.as_ptr()) };
}

fn signature(fold: &Fold) -> String {
    // SAFETY: a live fold; the result is g_malloc'd
    unsafe { owned(preview_fold_signature(fold.0)) }.unwrap()
}

fn add_fold(doc: &Doc, start: c_int, end: c_int, id: &str) {
    let i = cstr(id);
    // SAFETY: a live doc, a C string
    unsafe { preview_doc_add_fold(doc.0, start, end, i.as_ptr(), 0) };
}

fn fold_at(doc: &Doc, offset: c_int) -> Option<&'static PreviewFoldPoint> {
    // SAFETY: a live doc; the point lives with it
    unsafe { preview_doc_fold_at(doc.0, offset).as_ref() }
}

fn fold_find(doc: &Doc, id: &str) -> Option<&'static PreviewFoldPoint> {
    let i = cstr(id);
    // SAFETY: a live doc, a C string; the point lives with the doc
    unsafe { preview_doc_fold_find(doc.0, i.as_ptr()).as_ref() }
}

fn folds() {
    let fold = Fold(preview_fold_new(2));
    assert!(!is_folded(fold.0, "$", 0, 2));
    assert!(!is_folded(fold.0, "$.a", 1, 2));
    assert!(is_folded(fold.0, "$.a.b", 2, 2));
    assert!(!is_folded(null(), "$.a.b", 2, PREVIEW_FOLD_OPEN));
    toggle(&fold, "$.a.b");
    assert!(!is_folded(fold.0, "$.a.b", 2, 2));

    let sig = signature(&fold);
    // SAFETY: a live fold
    let copy = Fold(unsafe { preview_fold_copy(fold.0) });
    let copy_sig = signature(&copy);
    assert_eq!(sig, copy_sig);
    toggle(&copy, "$.a.b");
    let other = signature(&copy);
    assert_ne!(sig, other);
    let plain = Fold(preview_fold_new(PREVIEW_FOLD_AUTO));
    assert_eq!(signature(&plain), "");

    // Innermost block at an offset; offsets move with preview_doc_append_doc()
    let body = Doc::new();
    body.append_len(b"{\n  a: {\n  }\n}\0", -1);
    add_fold(&body, 2, 11, "$.a");
    add_fold(&body, 0, 13, "$");
    assert_eq!(s(fold_at(&body, 4).unwrap().id), Some("$.a"));
    assert_eq!(s(fold_at(&body, 12).unwrap().id), Some("$"));
    assert!(fold_at(&body, 20).is_none());
    let doc = Doc::new();
    doc.append_len("héader\n\0".as_bytes(), -1);
    append_doc_to(&doc, &body);
    assert_eq!(fold_find(&doc, "$.a").unwrap().start, 9);
    assert!(fold_find(&doc, "$.b").is_none());
    // SAFETY: a live doc
    assert!(unsafe { preview_doc_size(doc.0) } > doc.text_len());
}

fn add_path(doc: &Doc, start: c_int, path: &str) {
    let p = cstr(path);
    // SAFETY: a live doc, a C string
    unsafe { preview_doc_add_path(doc.0, start, p.as_ptr()) };
}

fn path_at(doc: &Doc, offset: c_int) -> Option<&'static str> {
    // SAFETY: a live doc; the path lives with it
    s(unsafe { preview_doc_path_at(doc.0, offset) })
}

fn paths() {
    let body = Doc::new();
    assert_eq!(path_at(&body, 0), None);
    body.append_len(b"{\n  a: 1,\n  b: 2\n}\0", -1);
    add_path(&body, 0, "$");
    add_path(&body, 2, "$.a");
    add_path(&body, 10, "$.b");
    add_path(&body, 17, "$");
    assert_eq!(path_at(&body, 0), Some("$"));
    assert_eq!(path_at(&body, 2), Some("$.a"));
    assert_eq!(path_at(&body, 9), Some("$.a"));
    assert_eq!(path_at(&body, 12), Some("$.b"));
    assert_eq!(path_at(&body, 99), Some("$"));
    let doc = Doc::new();
    doc.append_len("héader\n\0".as_bytes(), -1);
    append_doc_to(&doc, &body);
    assert_eq!(path_at(&doc, 3), None);
    assert_eq!(path_at(&doc, 9), Some("$.a"));
}
