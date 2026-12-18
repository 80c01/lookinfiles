//! doc_writer: Word-like documents as preview documents.

use crate::support::preview_doc::Doc;
use crate::support::{borrowed, Suite};
use lookin::office::doc_writer::{doc_writer_page, DocBuilder, DocPara, DocRun};
use lookin::preview::preview_doc::{
    preview_paragraph_parse, PreviewImage, PreviewParagraph, PreviewSpan, STYLE_BOLD, STYLE_DIM, STYLE_ITALIC, STYLE_OUTLINE1,
    STYLE_PARAGRAPH,
};
use std::ffi::{c_int, c_uint};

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

// PreviewStyle and PreviewAlign of preview/preview_doc.rs
const PREVIEW_STYLE_SUPERSCRIPT: c_int = 34;
const PREVIEW_STYLE_TABLE: c_int = 36;
const PREVIEW_STYLE_FAMILY: c_int = 37;
const PREVIEW_STYLE_SCALE: c_int = 38;
const PREVIEW_STYLE_COLOR: c_int = 39;
const PREVIEW_STYLE_HIGHLIGHT: c_int = 40;
const PREVIEW_STYLE_OUTLINE6: c_int = STYLE_OUTLINE1 + 5;
const PREVIEW_ALIGN_CENTER: c_int = 1;
const PREVIEW_ALIGN_RIGHT: c_int = 2;
/// PREVIEW_DOC_IMAGE_CHAR of preview/preview_doc.rs
const PREVIEW_DOC_IMAGE_CHAR: &str = "\u{FFFC}";

fn run_init() -> DocRun {
    DocRun::plain()
}

fn para_init() -> DocPara {
    DocPara::plain()
}

fn text(w: &mut DocBuilder, t: &str, run: &DocRun) {
    w.text(t.as_bytes(), run);
}

fn end_paragraph(w: &mut DocBuilder, para: Option<&DocPara>, label: Option<&str>) {
    w.end_paragraph(para, label.map(str::as_bytes), None);
}

fn new_writer(font: Option<&str>, size: f64) -> DocBuilder {
    DocBuilder::new(font.map(str::as_bytes), size)
}

fn finish(w: &mut DocBuilder) -> Doc {
    Doc::from_raw(w.finish().into_raw())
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
    let w = &mut new_writer(Some("Liberation Serif"), 12.0);
    let mut run = run_init();
    run.size = 24.0;
    run.bold = true;
    run.color = 0x1F3864;
    text(w, "Big title", &run);
    let mut para = para_init();
    para.align = PREVIEW_ALIGN_CENTER;
    para.after = 12.0;
    para.outline = 8; // listed as level 6
    end_paragraph(w, Some(&para), None);

    run = run_init();
    text(w, "Plain \x01then ", &run);
    run.italic = true;
    run.font = Some(b"DejaVu Sans".to_vec());
    text(w, "italic", &run);
    run.italic = false;
    run.font = None;
    run.highlight = 0xFFFF00;
    text(w, " marked", &run);
    run = run_init();
    run.vert = 1;
    text(w, "2", &run);
    run = run_init();
    run.caps = true;
    text(w, " loud", &run);
    end_paragraph(w, None, None);

    para = para_init();
    para.left = 36.0;
    para.first = -18.0;
    text(w, "First item", &run);
    end_paragraph(w, Some(&para), Some("1."));
    assert_eq!(w.length(), "Big title".len() + "Plain then italic marked2 loud".len() + "FIRST ITEM".len());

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

fn table_start(w: &mut DocBuilder) {
    w.table_start();
}
fn table_end(w: &mut DocBuilder) {
    w.table_end();
}
fn row_start(w: &mut DocBuilder, header: bool) {
    w.row_start(header);
}
fn row_end(w: &mut DocBuilder) {
    w.row_end();
}
fn cell_start(w: &mut DocBuilder, span: c_uint) {
    w.cell_start(span);
}
fn cell_end(w: &mut DocBuilder) {
    w.cell_end();
}

fn table() {
    let w = &mut new_writer(None, 0.0);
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
    let w = &mut new_writer(None, 0.0);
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
    let h = &mut new_writer(None, 0.0);
    text(h, "Header text", &run);
    let header = h.finish();
    let w = &mut new_writer(None, 0.0);
    text(w, "Page one", &run);
    w.page_break();
    text(w, "Page two", &run);
    w.image(Some(&glib::Bytes::from_static(b"x")), 72.0, Some(b"a.png"));
    w.image(None, 0.0, Some(b"chart.emf"));
    let body = w.finish();
    let doc = Doc::from_raw(doc_writer_page(b"Report", Some(b"Word document"), Some(&header), Some(&body), None, Some(b"Truncated.")).into_raw());
    let body = Doc::from_raw(body.into_raw());
    // SAFETY: the GArray of PreviewImage the document keeps
    let images: &[PreviewImage] = unsafe { crate::support::garray::items(body.get().images.cast()) };
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].max_width, 96);
    assert!(body.text().contains("Page one\n────"));
    assert!(body.text().contains(&format!("Page two{PREVIEW_DOC_IMAGE_CHAR}[chart.emf]\n")));

    assert!(doc.text().starts_with("Report\nWord document\n\nHeader text\n────"));
    assert!(span_on(&doc, STYLE_DIM, "Header text").is_some());
    assert!(span_on(&doc, STYLE_DIM, "Page one").is_none());
    assert!(doc.text().contains("Truncated."));
    // SAFETY: as above
    let images: &[PreviewImage] = unsafe { crate::support::garray::items(doc.get().images.cast()) };
    assert_eq!(images.len(), 1);
}
