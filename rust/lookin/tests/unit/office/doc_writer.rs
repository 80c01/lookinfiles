//! doc_writer: Word-like documents as preview documents.

use crate::support::preview_doc::Doc;
use crate::support::{borrowed, cstr, Suite};
use glib::ffi::{g_bytes_new_static, g_bytes_unref};
use lookin::office::doc_writer::{
    doc_para_init, doc_run_init, doc_writer_cell_end, doc_writer_cell_start, doc_writer_end_paragraph, doc_writer_finish, doc_writer_image,
    doc_writer_length, doc_writer_new, doc_writer_page, doc_writer_page_break, doc_writer_row_end, doc_writer_row_start, doc_writer_table_end,
    doc_writer_table_start, doc_writer_text, DocWriter,
};
use lookin::preview::preview_doc::{
    preview_paragraph_parse, PreviewImage, PreviewParagraph, PreviewSpan, STYLE_BOLD, STYLE_DIM, STYLE_ITALIC, STYLE_OUTLINE1,
    STYLE_PARAGRAPH,
};
use std::ffi::{c_char, c_int, c_uint, CString};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "doc_writer",
    display: false,
    cases: &[
        ("runs_and_paragraphs", runs_and_paragraphs),
        ("table", table),
        ("wrapped_cells", wrapped_cells),
        ("page", page),
    ],
    ..Suite::BASE
};

// PreviewStyle and PreviewAlign of src/preview/preview_doc.h
const PREVIEW_STYLE_SUPERSCRIPT: c_int = 34;
const PREVIEW_STYLE_TABLE: c_int = 36;
const PREVIEW_STYLE_FAMILY: c_int = 37;
const PREVIEW_STYLE_SCALE: c_int = 38;
const PREVIEW_STYLE_COLOR: c_int = 39;
const PREVIEW_STYLE_HIGHLIGHT: c_int = 40;
const PREVIEW_STYLE_OUTLINE6: c_int = STYLE_OUTLINE1 + 5;
const PREVIEW_ALIGN_CENTER: c_int = 1;
const PREVIEW_ALIGN_RIGHT: c_int = 2;
/// PREVIEW_DOC_IMAGE_CHAR of src/preview/preview_doc.h
const PREVIEW_DOC_IMAGE_CHAR: &str = "\u{FFFC}";

/// DocRun of src/office/doc_writer.h (the Rust keeps its fields private)
#[repr(C)]
struct DocRun {
    font: *const c_char,
    size: f64,
    bold: c_int,
    italic: c_int,
    underline: c_int,
    strike: c_int,
    caps: c_int,
    link: c_int,
    vert: c_int,
    color: u32,
    highlight: u32,
}

/// DocPara of src/office/doc_writer.h
#[repr(C)]
struct DocPara {
    align: c_int,
    left: f64,
    right: f64,
    first: f64,
    before: f64,
    after: f64,
    outline: c_int,
}

fn run_init() -> DocRun {
    // SAFETY: a plain struct, set by doc_run_init()
    let mut r: DocRun = unsafe { std::mem::zeroed() };
    // SAFETY: a DocRun of the header's layout
    unsafe { doc_run_init((&mut r as *mut DocRun).cast()) };
    r
}

fn para_init() -> DocPara {
    // SAFETY: a plain struct, set by doc_para_init()
    let mut p: DocPara = unsafe { std::mem::zeroed() };
    // SAFETY: a DocPara of the header's layout
    unsafe { doc_para_init((&mut p as *mut DocPara).cast()) };
    p
}

fn text(w: *mut DocWriter, t: &str, run: &DocRun) {
    let t = cstr(t);
    // SAFETY: a live writer; a C string; a DocRun of the header's layout
    unsafe { doc_writer_text(w, t.as_ptr(), -1, (run as *const DocRun).cast()) };
}

fn end_paragraph(w: *mut DocWriter, para: Option<&DocPara>, label: Option<&str>) {
    let l = label.map(cstr);
    let p = para.map_or(null(), |p| (p as *const DocPara).cast());
    // SAFETY: a live writer; NULL or a DocPara of the header's layout; NULL
    // or a C string; NULL label run
    unsafe { doc_writer_end_paragraph(w, p, l.as_ref().map_or(null(), |l| l.as_ptr()), null()) };
}

fn new_writer(font: Option<&str>, size: f64) -> *mut DocWriter {
    let f = font.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { doc_writer_new(f.as_ref().map_or(null(), |f| f.as_ptr()), size) }
}

fn finish(w: *mut DocWriter) -> Doc {
    // SAFETY: a writer of ours, consumed
    Doc::from_raw(unsafe { doc_writer_finish(w) })
}

/// The first span of a style over the text "what"
fn span_on<'a>(doc: &'a Doc, style: c_int, what: &str) -> Option<&'a PreviewSpan> {
    let at = doc.text().find(what).expect("text in the document");
    let start = doc.text()[..at].chars().count() as c_int;
    let end = start + what.chars().count() as c_int;
    doc.spans().iter().find(|s| s.style == style && s.start <= start && s.end >= end)
}

fn arg(s: &PreviewSpan) -> Option<&str> {
    // SAFETY: the argument the document keeps
    unsafe { borrowed(s.arg) }
}

fn parse_paragraph(s: &PreviewSpan) -> (bool, PreviewParagraph) {
    let mut layout = PreviewParagraph { align: 0, left: 0, right: 0, indent: 0, above: 0, below: 0 };
    // SAFETY: the argument of a span; a layout of ours
    let ok = unsafe { preview_paragraph_parse(s.arg, &mut layout) } != 0;
    (ok, layout)
}

fn runs_and_paragraphs() {
    let w = new_writer(Some("Liberation Serif"), 12.0);
    let mut run = run_init();
    run.size = 24.0;
    run.bold = 1;
    run.color = 0x1F3864;
    text(w, "Big title", &run);
    let mut para = para_init();
    para.align = PREVIEW_ALIGN_CENTER;
    para.after = 12.0;
    para.outline = 8; // listed as level 6
    end_paragraph(w, Some(&para), None);

    run = run_init();
    text(w, "Plain \x01then ", &run);
    run.italic = 1;
    let dejavu: CString = cstr("DejaVu Sans");
    run.font = dejavu.as_ptr();
    text(w, "italic", &run);
    run.italic = 0;
    run.font = null();
    run.highlight = 0xFFFF00;
    text(w, " marked", &run);
    run = run_init();
    run.vert = 1;
    text(w, "2", &run);
    run = run_init();
    run.caps = 1;
    text(w, " loud", &run);
    end_paragraph(w, None, None);

    para = para_init();
    para.left = 36.0;
    para.first = -18.0;
    text(w, "First item", &run);
    end_paragraph(w, Some(&para), Some("1."));
    // SAFETY: a live writer
    assert_eq!(unsafe { doc_writer_length(w) }, "Big title".len() + "Plain then italic marked2 loud".len() + "FIRST ITEM".len());

    let doc = finish(w);
    assert_eq!(doc.text(), "Big title\nPlain then italic marked2 LOUD\n1.\u{2002}FIRST ITEM\n");

    let s = span_on(&doc, PREVIEW_STYLE_SCALE, "Big title").unwrap();
    assert_eq!(arg(s), Some("2.000"));
    assert!(span_on(&doc, STYLE_BOLD, "Big title").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_OUTLINE6, "Big title").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_OUTLINE6, "Plain then").is_none());
    assert!(span_on(&doc, STYLE_OUTLINE1, "FIRST ITEM").is_none());
    let s = span_on(&doc, PREVIEW_STYLE_COLOR, "Big title").unwrap();
    assert_eq!(arg(s), Some("#1f3864"));
    let s = span_on(&doc, STYLE_PARAGRAPH, "Big title\n").unwrap();
    let (ok, layout) = parse_paragraph(s);
    assert!(ok);
    assert_eq!(layout.align, PREVIEW_ALIGN_CENTER);
    assert_eq!(layout.below, 16);

    // The default font on every run, the run's own font where it has one
    let s = span_on(&doc, PREVIEW_STYLE_FAMILY, "Plain then ").unwrap();
    assert_eq!(arg(s), Some("Liberation Serif"));
    let s = span_on(&doc, PREVIEW_STYLE_FAMILY, "italic").unwrap();
    assert_eq!(arg(s), Some("DejaVu Sans"));
    assert!(span_on(&doc, STYLE_ITALIC, "italic").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_SCALE, "italic").is_none());
    let s = span_on(&doc, PREVIEW_STYLE_HIGHLIGHT, " marked").unwrap();
    assert_eq!(arg(s), Some("#ffff00"));
    assert!(span_on(&doc, PREVIEW_STYLE_SUPERSCRIPT, "2").is_some());

    // Hanging indent of the list item: the label stands out on the left
    let s = span_on(&doc, STYLE_PARAGRAPH, "FIRST ITEM").unwrap();
    let (ok, layout) = parse_paragraph(s);
    assert!(ok);
    assert_eq!(layout.left, 48);
    assert_eq!(layout.indent, -24);
}

fn table_start(w: *mut DocWriter) {
    // SAFETY: a live writer
    unsafe { doc_writer_table_start(w) };
}
fn table_end(w: *mut DocWriter) {
    // SAFETY: a live writer
    unsafe { doc_writer_table_end(w) };
}
fn row_start(w: *mut DocWriter, header: bool) {
    // SAFETY: a live writer
    unsafe { doc_writer_row_start(w, header.into()) };
}
fn row_end(w: *mut DocWriter) {
    // SAFETY: a live writer
    unsafe { doc_writer_row_end(w) };
}
fn cell_start(w: *mut DocWriter, span: c_uint) {
    // SAFETY: a live writer
    unsafe { doc_writer_cell_start(w, span) };
}
fn cell_end(w: *mut DocWriter) {
    // SAFETY: a live writer
    unsafe { doc_writer_cell_end(w) };
}

fn table() {
    let w = new_writer(None, 0.0);
    let run = run_init();
    let mut right = para_init();
    right.align = PREVIEW_ALIGN_RIGHT;
    table_start(w);
    row_start(w, true);
    cell_start(w, 1);
    text(w, "Quarter", &run);
    end_paragraph(w, None, None);
    cell_end(w);
    cell_start(w, 1);
    text(w, "Files", &run);
    cell_end(w); // text without a paragraph end
    row_end(w);
    row_start(w, false);
    cell_start(w, 1);
    text(w, "Q1", &run);
    end_paragraph(w, None, None);
    cell_end(w);
    cell_start(w, 1);
    text(w, "12", &run);
    end_paragraph(w, Some(&right), None);
    // A nested table is flattened into the cell
    table_start(w);
    row_start(w, false);
    cell_start(w, 1);
    text(w, "in", &run);
    end_paragraph(w, None, None);
    cell_end(w);
    row_end(w);
    table_end(w);
    cell_end(w);
    row_end(w);
    row_start(w, false);
    cell_start(w, 2);
    text(w, "Total over both columns", &run);
    end_paragraph(w, None, None);
    cell_end(w);
    row_end(w);
    table_end(w);
    text(w, "After", &run);
    let doc = finish(w);
    assert_eq!(
        doc.text(),
        "┌─────────┬───────────────┐\n\
         │ Quarter │ Files         │\n\
         ├─────────┼───────────────┤\n\
         │ Q1      │            12 │\n\
         │         │ in            │\n\
         ├─────────┼───────────────┤\n\
         │ Total over both columns │\n\
         └─────────┴───────────────┘\n\
         After\n"
    );
    assert!(span_on(&doc, STYLE_BOLD, "Quarter").is_some());
    assert!(span_on(&doc, STYLE_BOLD, "Q1").is_none());
    assert!(span_on(&doc, PREVIEW_STYLE_TABLE, "│ Q1").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_TABLE, "After").is_none());
}

fn wrapped_cells() {
    let w = new_writer(None, 0.0);
    let run = run_init();
    table_start(w);
    row_start(w, false);
    for _ in 0..3 {
        cell_start(w, 1);
        text(w, "a long sentence that cannot fit in one column of the grid at all", &run);
        end_paragraph(w, None, None);
        cell_end(w);
    }
    table_end(w);
    let doc = finish(w);
    let lines: Vec<&str> = doc.text().split('\n').collect();
    assert!(lines.len() > 4);
    let first = lines[0].chars().count();
    for line in lines.iter().take_while(|l| !l.is_empty()) {
        assert!(line.chars().count() <= 110);
        assert_eq!(line.chars().count(), first);
    }
    assert!(lines[1].starts_with("│ a long sentence that cannot fit "));
}

fn page() {
    let run = run_init();
    let h = new_writer(None, 0.0);
    text(h, "Header text", &run);
    let header = finish(h);
    let w = new_writer(None, 0.0);
    text(w, "Page one", &run);
    // SAFETY: a live writer; static bytes, unreffed after (the writer keeps
    // its own reference); C strings
    unsafe {
        doc_writer_page_break(w);
        text(w, "Page two", &run);
        let png = g_bytes_new_static(b"x".as_ptr().cast(), 1);
        doc_writer_image(w, png.cast(), 72.0, c"a.png".as_ptr());
        g_bytes_unref(png);
        doc_writer_image(w, null_mut(), 0.0, c"chart.emf".as_ptr());
    }
    let body = finish(w);
    // SAFETY: the GArray of PreviewImage the document keeps
    let images: &[PreviewImage] = unsafe { crate::support::garray::items(body.get().images.cast()) };
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].max_width, 96);
    assert!(body.text().contains("Page one\n────"));
    assert!(body.text().contains(&format!("Page two{PREVIEW_DOC_IMAGE_CHAR}[chart.emf]\n")));

    // SAFETY: C strings; live documents, read only
    let doc = Doc::from_raw(unsafe {
        doc_writer_page(c"Report".as_ptr(), c"Word document".as_ptr(), header.ptr(), body.ptr(), null(), c"Truncated.".as_ptr())
    });
    assert!(doc.text().starts_with("Report\nWord document\n\nHeader text\n────"));
    assert!(span_on(&doc, STYLE_DIM, "Header text").is_some());
    assert!(span_on(&doc, STYLE_DIM, "Page one").is_none());
    assert!(doc.text().contains("Truncated."));
    // SAFETY: as above
    let images: &[PreviewImage] = unsafe { crate::support::garray::items(doc.get().images.cast()) };
    assert_eq!(images.len(), 1);
}
