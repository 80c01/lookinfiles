//! preview_doc (styled preview documents, tables).

use crate::support::Suite;
use lookin::preview::preview_doc::{
    self as pd, DocTable, OwnedDoc, PreviewDoc, PreviewFold, PreviewFoldPoint, PreviewImage, PreviewParagraph,
    PreviewSpan,
};
use std::ffi::c_int;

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

// PreviewStyle (preview/preview_doc.rs)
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
// PreviewDocFormat, PreviewAlign, PREVIEW_FOLD_* (preview/preview_doc.rs)
use lookin::preview::preview_doc::PREVIEW_DOC_HTML;
const PREVIEW_ALIGN_CENTER: c_int = 1;
use lookin::preview::preview_doc::PREVIEW_FOLD_AUTO;
const PREVIEW_FOLD_OPEN: c_int = c_int::MAX;
/// PREVIEW_DOC_IMAGE_CHAR (preview/preview_doc.rs)
const IMAGE_CHAR: &str = "\u{fffc}";

/// A document of a case
struct Doc(OwnedDoc);

impl Doc {
    fn new() -> Doc {
        Doc(OwnedDoc::new())
    }
    fn d(&mut self) -> &mut PreviewDoc {
        &mut self.0
    }
    fn text(&self) -> &str {
        &self.0.text
    }
    fn text_len(&self) -> usize {
        self.0.text.len()
    }
    fn spans(&self) -> &[PreviewSpan] {
        &self.0.spans
    }
    fn images(&self) -> &[PreviewImage] {
        &self.0.images
    }
    fn offset(&self) -> c_int {
        self.0.offset()
    }
    fn append(&mut self, style: c_int, text: &str) {
        self.0.writer().append_styled(style, text.as_bytes());
    }
    /// len bytes of text (len < 0: up to a NUL byte)
    fn append_len(&mut self, text: &[u8], len: isize) {
        let text = if len < 0 {
            &text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())]
        } else {
            &text[..len as usize]
        };
        self.0.writer().append(text);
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

fn s(arg: &Option<Vec<u8>>) -> Option<&str> {
    arg.as_deref().map(|a| std::str::from_utf8(a).expect("UTF-8"))
}

fn add_image(doc: &mut Doc, data: &glib::Bytes, max_width: c_int) {
    doc.0.writer().add_image(data, max_width);
}

fn append_offsets() {
    let mut doc = Doc::new();
    doc.append(PREVIEW_STYLE_PLAIN, "héllo ");
    assert_eq!(doc.offset(), 6);
    doc.append(PREVIEW_STYLE_BOLD, "wörld");
    assert_eq!(doc.offset(), 11);
    assert_eq!(doc.spans().len(), 1); // PLAIN is not stored
    assert_eq!(doc.styled(PREVIEW_STYLE_BOLD).as_deref(), Some("wörld"));
    // Invalid UTF-8 is repaired, offsets stay in characters
    doc.append_len(b"a\xFFb", 3);
    assert!(std::str::from_utf8(doc.0.text()).is_ok());
    assert_eq!(doc.offset() as usize, doc.text().chars().count());
    // preview_doc_appendf(doc, PREVIEW_STYLE_NUMBER, "%d", 42) (inline in
    // the C header: the text formatted, then appended)
    doc.append(PREVIEW_STYLE_NUMBER, &format!("{}", 42));
    assert_eq!(doc.styled(PREVIEW_STYLE_NUMBER).as_deref(), Some("42"));
    // Empty spans are ignored
    doc.0.writer().add_span(3, 3, PREVIEW_STYLE_DIM);
    assert_eq!(doc.styled(PREVIEW_STYLE_DIM), None);
}

fn card() {
    let mut doc = Doc::new();
    doc.d().label_width = 8;
    {
        let mut w = doc.0.writer();
        w.title(b"cert.pem", Some("Certificate · 1.2 kB".as_bytes()));
        w.field(b"Subject", b"CN=example");
        w.field(b"Empty", b"");
        w.field(b"Names", b"a.example\nb.example");
        w.section(b"Chain");
        w.item(b"root");
        w.note(b"1 more");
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
    let mut doc = Doc::new();
    doc.append(PREVIEW_STYLE_PLAIN, "ab");
    add_image(&mut doc, &glib::Bytes::from_static(b"PNG"), 100);
    assert_eq!(doc.images().len(), 1);
    let image = &doc.images()[0];
    assert_eq!(image.offset, 2);
    assert_eq!(image.max_width, 100);
    assert_eq!(doc.offset(), 3);
    assert_eq!(doc.text(), format!("ab{IMAGE_CHAR}"));
}

fn pixels() {
    let mut doc = Doc::new();
    let data = glib::Bytes::from(&[0u8; 2 * 3 * 4][..]);
    {
        let mut w = doc.0.writer();
        w.add_pixels(&data, 2, 3, 8, 50);
        w.add_pixels(&data, 2, 4, 8, 50); // more rows than the bytes: dropped
        w.add_pixels(&data, 3, 3, 8, 50); // stride below the width: dropped
    }
    assert_eq!(doc.images().len(), 1);
    let image = &doc.images()[0];
    assert_eq!(image.width, 2);
    assert_eq!(image.height, 3);
    assert_eq!(image.stride, 8);
    assert_eq!(image.max_width, 50);
    assert_eq!(doc.text(), IMAGE_CHAR);
    // Encoded images keep width 0
    add_image(&mut doc, &glib::Bytes::from_static(b"PNG"), 10);
    assert_eq!(doc.images()[1].width, 0);
}

fn font_span() {
    let mut doc = Doc::new();
    doc.append(PREVIEW_STYLE_PLAIN, "Sample");
    {
        let mut w = doc.0.writer();
        w.add_arg_span(0, 6, PREVIEW_STYLE_FONT, b"DejaVu Sans, Bold 24");
        w.add_font_file(b"/tmp/font.ttf");
    }
    let sp = &doc.spans()[0];
    assert_eq!(sp.style, PREVIEW_STYLE_FONT);
    assert_eq!(s(&sp.arg), Some("DejaVu Sans, Bold 24"));
    assert_eq!(doc.0.font_files.len(), 1);
}

fn width(text: &[u8]) -> u32 {
    pd::text_width(text)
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
    pd::cell_is_number(cell.as_bytes())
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

fn add_table(doc: &mut Doc, t: &DocTable) {
    doc.0.writer().add_table(t);
}

fn table() {
    let mut t = DocTable::new(3);
    t.set_header(&["name", "qty", "note"]);
    t.add_row(&["apple", "12", "red\nfruit"]);
    t.add_row(&["kiwi", "3"]);
    assert_eq!(t.n_rows(), 2);
    let mut doc = Doc::new();
    add_table(&mut doc, &t);
    assert!(doc.d().monospace);
    assert!(!doc.d().wrap);
    assert_eq!(
        doc.text(),
        concat!("name  │ qty │ note\n", "──────┼─────┼──────────\n", "apple │  12 │ red fruit\n", "kiwi  │   3 │ \n")
    );
    assert_eq!(doc.styled(PREVIEW_STYLE_HEADER).as_deref(), Some("name"));
    assert_eq!(doc.styled(PREVIEW_STYLE_NUMBER).as_deref(), Some("12"));
    assert_eq!(doc.styled(PREVIEW_STYLE_ROW_ALT).as_deref(), Some("kiwi  │   3 │ \n"));
}

fn table_row_numbers_and_cut() {
    let mut t = DocTable::new(1);
    t.set_row_numbers(true);
    t.set_max_cell_width(5);
    for i in 0..10 {
        t.add_row(&[if i == 0 { "abcdefgh" } else { "x" }]);
    }
    let mut doc = Doc::new();
    add_table(&mut doc, &t);
    let lines: Vec<&str> = doc.text().split('\n').collect();
    assert_eq!(lines[0], " 1 │ abcd…");
    assert_eq!(lines[9], "10 │ x");
}

fn source_doc() {
    let mut doc = Doc(OwnedDoc::new_source(PREVIEW_DOC_HTML, "<p>é</p>".as_bytes()));
    assert_eq!(doc.d().format, PREVIEW_DOC_HTML);
    assert_eq!(doc.text(), "<p>é</p>");
    assert_eq!(doc.d().n_chars, 8);
}

fn parse_paragraph(arg: Option<&[u8]>, back: &mut PreviewParagraph) -> bool {
    match arg.and_then(pd::paragraph_parse) {
        Some(p) => {
            *back = p;
            true
        }
        None => false,
    }
}

fn paragraph_span() {
    let mut doc = Doc::new();
    doc.append(PREVIEW_STYLE_PLAIN, "Centred\n");
    let p = PreviewParagraph { align: PREVIEW_ALIGN_CENTER, left: 24, right: 0, indent: -12, above: 6, below: 8 };
    doc.0.writer().add_paragraph_span(0, 8, &p);
    let span = &doc.spans()[0];
    assert_eq!(span.style, PREVIEW_STYLE_PARAGRAPH);
    let mut back = PreviewParagraph { align: 0, left: 0, right: 0, indent: 0, above: 0, below: 0 };
    assert!(parse_paragraph(span.arg.as_deref(), &mut back));
    assert_eq!(back.align, PREVIEW_ALIGN_CENTER);
    assert_eq!(back.left, 24);
    assert_eq!(back.indent, -12);
    assert_eq!(back.below, 8);
    assert!(!parse_paragraph(Some(b"1 2 3"), &mut back));
    assert!(!parse_paragraph(Some(b"9 0 0 0 0 0"), &mut back));
    assert!(!parse_paragraph(None, &mut back));
}

fn append_doc_to(doc: &mut Doc, other: &Doc) {
    doc.0.writer().append_doc(&other.0);
}

fn append_doc() {
    let mut a = Doc::new();
    a.append(PREVIEW_STYLE_BOLD, "héad ");
    let mut b = Doc::new();
    b.append(PREVIEW_STYLE_ITALIC, "bödy");
    b.0.writer().add_arg_span(0, 4, PREVIEW_STYLE_COLOR, b"#c00000");
    add_image(&mut b, &glib::Bytes::from_static(b"png"), 100);
    append_doc_to(&mut a, &b);
    assert_eq!(a.text(), format!("héad bödy{IMAGE_CHAR}"));
    assert_eq!(a.offset(), 10);
    assert_eq!(a.styled(PREVIEW_STYLE_ITALIC).as_deref(), Some("bödy"));
    let color = &a.spans()[2];
    assert_eq!(color.style, PREVIEW_STYLE_COLOR);
    assert_eq!(s(&color.arg), Some("#c00000"));
    assert_eq!(color.start, 5);
    assert_eq!(a.images()[0].offset, 9);
}

fn color_parse(text: &str, rgb: &mut u32) -> bool {
    match pd::color_parse(text.as_bytes()) {
        Some(v) => {
            *rgb = v;
            true
        }
        None => false,
    }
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
    assert_eq!(pd::color_format(0x0a0b0c), "#0a0b0c");
    assert!((pd::color_contrast(0x000000, 0xFFFFFF) - 21.0).abs() <= 0.01);
    assert!((pd::color_contrast(0x777777, 0x777777) - 1.0).abs() <= 0.01);

    let (dark_bg, dark_fg, light_bg, light_fg) = (0x121314u32, 0xD4D4D4u32, 0xFFFFFFu32, 0x1E1E1Eu32);
    // Readable colours are kept
    assert_eq!(pd::color_readable(0xFFC000, dark_bg, dark_fg), 0xFFC000);
    assert_eq!(pd::color_readable(0x1F3864, light_bg, light_fg), 0x1F3864);
    // Black text on a dark theme is the theme's text
    assert_eq!(pd::color_readable(0x000000, dark_bg, dark_fg), dark_fg);
    assert_eq!(pd::color_readable(0xFFFFFF, light_bg, light_fg), light_fg);
    // A dark blue heading is lightened, and stays blue
    let blue = pd::color_readable(0x1F3864, dark_bg, dark_fg);
    assert!(pd::color_contrast(blue, dark_bg) >= 4.5);
    assert!(blue & 0xFF > (blue >> 16) & 0xFF);
    // A yellow on white is darkened
    let yellow = pd::color_readable(0xFFFF00, light_bg, light_fg);
    assert!(pd::color_contrast(yellow, light_bg) >= 4.5);
}

fn symbol(text: Option<&str>, font: Option<&str>) -> Option<String> {
    String::from_utf8(pd::symbol_text(text.map(str::as_bytes), font.map(str::as_bytes))).ok()
}

fn symbol_text() {
    assert_eq!(symbol(Some("\u{F0A7}"), None).as_deref(), Some("▪")); // U+F0A7: Wingdings square
    assert_eq!(symbol(Some("\u{B7}"), Some("Symbol")).as_deref(), Some("•"));
    assert_eq!(symbol(Some("o"), Some("Courier New")).as_deref(), Some("◦"));
    assert_eq!(symbol(Some("–"), Some("Calibri")).as_deref(), Some("–"));
    assert_eq!(symbol(None, None).as_deref(), Some("•"));
}

fn is_folded(fold: Option<&PreviewFold>, id: &str, depth: c_int, level: c_int) -> bool {
    pd::fold_is_folded(fold, Some(id.as_bytes()), depth, level)
}

fn add_fold(doc: &mut Doc, start: c_int, end: c_int, id: &str) {
    doc.0.writer().add_fold(start, end, Some(id.as_bytes()), false);
}

fn fold_at(doc: &Doc, offset: c_int) -> Option<&PreviewFoldPoint> {
    doc.0.fold_at(offset)
}

fn fold_find<'a>(doc: &'a Doc, id: &str) -> Option<&'a PreviewFoldPoint> {
    doc.0.fold_find(id.as_bytes())
}

fn folds() {
    let mut fold = PreviewFold::new(2);
    assert!(!is_folded(Some(&fold), "$", 0, 2));
    assert!(!is_folded(Some(&fold), "$.a", 1, 2));
    assert!(is_folded(Some(&fold), "$.a.b", 2, 2));
    assert!(!is_folded(None, "$.a.b", 2, PREVIEW_FOLD_OPEN));
    fold.toggle(b"$.a.b");
    assert!(!is_folded(Some(&fold), "$.a.b", 2, 2));

    let sig = fold.signature();
    let mut copy = fold.clone();
    let copy_sig = copy.signature();
    assert_eq!(sig, copy_sig);
    copy.toggle(b"$.a.b");
    let other = copy.signature();
    assert_ne!(sig, other);
    let plain = PreviewFold::new(PREVIEW_FOLD_AUTO);
    assert_eq!(plain.signature(), "");

    // Innermost block at an offset; offsets move with append_doc()
    let mut body = Doc::new();
    body.append_len(b"{\n  a: {\n  }\n}\0", -1);
    add_fold(&mut body, 2, 11, "$.a");
    add_fold(&mut body, 0, 13, "$");
    assert_eq!(s(&fold_at(&body, 4).unwrap().id), Some("$.a"));
    assert_eq!(s(&fold_at(&body, 12).unwrap().id), Some("$"));
    assert!(fold_at(&body, 20).is_none());
    let mut doc = Doc::new();
    doc.append_len("héader\n\0".as_bytes(), -1);
    append_doc_to(&mut doc, &body);
    assert_eq!(fold_find(&doc, "$.a").unwrap().start, 9);
    assert!(fold_find(&doc, "$.b").is_none());
    assert!(doc.0.size() > doc.text_len());
}

fn add_path(doc: &mut Doc, start: c_int, path: &str) {
    doc.0.writer().add_path(start, path.as_bytes());
}

fn path_at(doc: &Doc, offset: c_int) -> Option<&str> {
    doc.0.path_at(offset).map(|p| std::str::from_utf8(p).expect("UTF-8"))
}

fn paths() {
    let mut body = Doc::new();
    assert_eq!(path_at(&body, 0), None);
    body.append_len(b"{\n  a: 1,\n  b: 2\n}\0", -1);
    add_path(&mut body, 0, "$");
    add_path(&mut body, 2, "$.a");
    add_path(&mut body, 10, "$.b");
    add_path(&mut body, 17, "$");
    assert_eq!(path_at(&body, 0), Some("$"));
    assert_eq!(path_at(&body, 2), Some("$.a"));
    assert_eq!(path_at(&body, 9), Some("$.a"));
    assert_eq!(path_at(&body, 12), Some("$.b"));
    assert_eq!(path_at(&body, 99), Some("$"));
    let mut doc = Doc::new();
    doc.append_len("héader\n\0".as_bytes(), -1);
    append_doc_to(&mut doc, &body);
    assert_eq!(path_at(&doc, 3), None);
    assert_eq!(path_at(&doc, 9), Some("$.a"));
}
