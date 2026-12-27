//! doc_pages: documents drawn page by page.

use crate::support::preview_doc::Doc;
use crate::support::Suite;
use gtk4::gdk_pixbuf::{Colorspace, Pixbuf};
use lookin::office::doc_pages::{doc_pages_or_text, doc_pages_preview};
use lookin::office::doc_writer::{DocBuilder, DocModel, DocPageSetup, DocRun};
use lookin::preview::preview_doc::PreviewImage;

pub const SUITE: Suite = Suite {
    name: "doc_pages",
    display: false,
    cases: &[
        ("one_page", one_page),
        ("flow", flow),
        ("page_breaks", page_breaks),
        ("header_footer", header_footer),
        ("tables", tables),
        ("picture", picture),
        ("thin_picture", thin_picture),
        ("link", link),
        ("limits", limits),
        ("huge_text", huge_text),
        ("text_view", text_view),
    ],
    ..Suite::BASE
};

/// DOC_PAGES_MAX_DRAWN of office/doc_pages.rs
const DOC_PAGES_MAX_DRAWN: usize = 20;

fn run_init() -> DocRun {
    DocRun::plain()
}

fn page_init() -> DocPageSetup {
    DocPageSetup::default()
}

type Model = DocModel;

fn new_writer(font: Option<&str>, size: f64) -> DocBuilder {
    DocBuilder::new(font.map(str::as_bytes), size)
}

fn text_run(w: &mut DocBuilder, text: &str, run: &DocRun) {
    w.text(text.as_bytes(), run);
}

fn end_paragraph(w: &mut DocBuilder) {
    w.end_paragraph(None, None, None);
}

fn write_paragraph(w: &mut DocBuilder, text: &str) {
    let run = run_init();
    text_run(w, text, &run);
    end_paragraph(w);
}

fn page_break(w: &mut DocBuilder) {
    w.page_break();
}

fn finish_model(w: &mut DocBuilder) -> Model {
    w.finish_model()
}

/// A body of n paragraphs of a few lines each
fn long_body(n: u32) -> Model {
    let w = &mut new_writer(Some("DejaVu Serif"), 11.0);
    for _ in 0..n {
        write_paragraph(
            w,
            "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor \
             incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud \
             exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat.",
        );
    }
    finish_model(w)
}

fn one_line(text: &str) -> Model {
    let w = &mut new_writer(None, 11.0);
    write_paragraph(w, text);
    finish_model(w)
}

fn count(page: &DocPageSetup, header: Option<&Model>, body: &Model, footer: Option<&Model>) -> u32 {
    page.page_count(header, body, footer)
}

#[allow(clippy::too_many_arguments)]
fn preview(
    title: &str,
    subtitle: Option<&str>,
    page: &DocPageSetup,
    header: Option<&Model>,
    body: &Model,
    footer: Option<&Model>,
    note: Option<&str>,
    zoom: f64,
) -> Doc {
    Doc::from(doc_pages_preview(
        title.as_bytes(),
        subtitle.map(str::as_bytes),
        page,
        header,
        body,
        footer,
        note.map(str::as_bytes),
        zoom,
    ))
}

fn images(doc: &Doc) -> &[PreviewImage] {
    &doc.get().images[..]
}

fn pictures(doc: &Doc) -> usize {
    images(doc).len()
}

/// Row y of a page picture, as 32-bit pixels
fn row(img: &PreviewImage, y: i32) -> Vec<u32> {
    let start = y as usize * img.stride as usize;
    let line = &img.data[start..start + 4 * img.width as usize];
    line.chunks_exact(4).map(|p| u32::from_ne_bytes([p[0], p[1], p[2], p[3]])).collect()
}

/// Pixels of a page picture that are not white
fn inked(img: &PreviewImage, y0: i32, y1: i32) -> u32 {
    let mut n = 0;
    for y in y0.max(0)..y1.min(img.height) {
        for p in row(img, y) {
            n += ((p & 0xFFFFFF) != 0xFFFFFF) as u32;
        }
    }
    n
}

fn one_page() {
    let page = page_init();
    let body = one_line("Hello pages");
    assert_eq!(count(&page, None, &body, None), 1);
    let doc = preview("Report", Some("Word document"), &page, None, &body, None, None, 1.0);
    assert!(doc.get().paged);
    assert!(doc.text().contains("Report"));
    assert!(doc.text().contains("Word document · 1 page"));
    assert_eq!(pictures(&doc), 1);
    let img = &images(&doc)[0];
    // A4 at 1.6 pixels per point
    assert_eq!(img.width, 952);
    assert_eq!(img.height, 1347);
    assert!(img.stride >= img.width * 4);
    // The text in the top margin box, nothing in the margin above it
    let top = (page.top * 1.6) as i32;
    assert_eq!(inked(img, 0, top - 2), 0);
    assert!(inked(img, top, top + 40) > 0);
}

fn flow() {
    let page = page_init();
    let body = long_body(60);
    let a4 = count(&page, None, &body, None);
    assert!(a4 > 2);
    // A smaller page holds less
    let mut a5 = page;
    a5.width = 419.5;
    a5.height = 595.3;
    assert!(count(&a5, None, &body, None) > a4);
    // So do wider margins
    let mut wide = page;
    wide.left = 150.0;
    wide.right = 150.0;
    assert!(count(&wide, None, &body, None) > a4);
}

fn page_breaks() {
    let page = page_init();
    let w = &mut new_writer(None, 11.0);
    page_break(w); // at the start: no empty first page
    write_paragraph(w, "One");
    page_break(w);
    write_paragraph(w, "Two");
    page_break(w);
    write_paragraph(w, "Three");
    let body = finish_model(w);
    assert_eq!(count(&page, None, &body, None), 3);
    let doc = preview("T", None, &page, None, &body, None, None, 1.0);
    assert!(doc.text().contains("Page 3 of 3"));
    assert_eq!(pictures(&doc), 3);
}

fn header_footer() {
    let page = page_init();
    let body = long_body(120);
    let plain = count(&page, None, &body, None);
    // A tall header pushes the body down: more pages
    let w = &mut new_writer(None, 11.0);
    for _ in 0..12 {
        write_paragraph(w, "Header line");
    }
    let header = finish_model(w);
    let footer = one_line("Footer");
    assert!(count(&page, Some(&header), &body, Some(&footer)) > plain);
    // Header and footer are drawn on every page, in the margins
    let short_body = one_line("Body");
    let small_header = one_line("Header");
    let doc = preview("T", None, &page, Some(&small_header), &short_body, Some(&footer), None, 1.0);
    let img = &images(&doc)[0];
    let header_y = (page.header * 1.6) as i32;
    let footer_y = ((page.height - page.footer) * 1.6) as i32;
    assert!(inked(img, header_y, header_y + 24) > 0);
    assert!(inked(img, footer_y - 24, footer_y) > 0);
    // Empty stories are left out
    let empty = one_line("   ");
    assert_eq!(count(&page, Some(&empty), &body, Some(&empty)), plain);
}

fn tables() {
    let page = page_init();
    let w = &mut new_writer(None, 11.0);
    w.table_start();
    let run = run_init();
    for r in 0..120 {
        w.row_start(r == 0);
        for c in 0..3 {
            w.cell_start(1);
            text_run(w, &format!("Cell {r}.{c}"), &run);
            end_paragraph(w);
            w.cell_end();
        }
        w.row_end();
    }
    w.table_end();
    let body = finish_model(w);
    let n = count(&page, None, &body, None);
    assert!(n >= 2);
    assert!(n <= 8);
    let doc = preview("T", None, &page, None, &body, None, None, 1.0);
    // Borders: ink at the left edge of the body column
    let img = &images(&doc)[0];
    let top = (page.top * 1.6) as i32;
    let x = (page.left * 1.6) as usize;
    let mut dark = 0;
    for y in top..top + 200 {
        let r = row(img, y);
        dark += ((r[x] & 0xFF) < 0x80 || (r[x + 1] & 0xFF) < 0x80) as u32;
    }
    assert!(dark > 150);
}

/// A PNG of a w x h picture filled with rgba
fn png(w: i32, h: i32, rgba: u32) -> glib::Bytes {
    let pix = Pixbuf::new(Colorspace::Rgb, false, 8, w, h).expect("a pixbuf");
    pix.fill(rgba);
    glib::Bytes::from_owned(pix.save_to_bufferv("png", &[]).unwrap())
}

fn picture() {
    let page = page_init();
    let bytes = png(40, 20, 0xFF0000FF);
    let w = &mut new_writer(None, 11.0);
    w.image(Some(&bytes), 144.0, Some(b"red.png")); // 2 inches wide
    end_paragraph(w);
    w.image(None, 0.0, Some(b"chart.emf"));
    end_paragraph(w);
    let body = finish_model(w);
    let doc = preview("T", None, &page, None, &body, None, None, 1.0);
    let img = &images(&doc)[0];
    // Red pixels: 144 pt wide (230 px), 115 px high
    let top = (page.top * 1.6) as i32;
    let left = (page.left * 1.6) as usize;
    let r = row(img, top + 50);
    assert_eq!(r[left + 10] & 0xFFFFFF, 0xFF0000);
    assert_eq!(r[left + 225] & 0xFFFFFF, 0xFF0000);
    assert_eq!(r[left + 240] & 0xFFFFFF, 0xFFFFFF);
}

/// A picture 200 times taller than wide drawn 120 pt wide (192 x 38400
/// pixels): gdk-pixbuf decodes it, cairo's surfaces cannot be that tall, its
/// name is drawn instead (the C wrote to NULL)
fn thin_picture() {
    let page = page_init();
    let bytes = png(1, 200, 0x0000FFFF);
    let w = &mut new_writer(None, 11.0);
    w.image(Some(&bytes), 120.0, Some(b"line.png"));
    end_paragraph(w);
    let body = finish_model(w);
    assert_eq!(count(&page, None, &body, None), 1);
    let doc = preview("T", None, &page, None, &body, None, None, 1.0);
    assert_eq!(pictures(&doc), 1);
    // The name instead: some ink
    let img = &images(&doc)[0];
    assert!(inked(img, 0, img.height) > 0);
}

/// A link is underlined in Word's link colour
fn link() {
    let page = page_init();
    let w = &mut new_writer(None, 20.0);
    let mut run = run_init();
    run.link = true;
    text_run(w, "linked words here", &run);
    end_paragraph(w);
    let body = finish_model(w);
    let doc = preview("T", None, &page, None, &body, None, None, 1.0);
    let img = &images(&doc)[0];
    // The underline: a row of the link colour (0x0563C1) under the text
    let top = (page.top * 1.6) as i32;
    let left = (page.left * 1.6) as usize;
    let mut best = 0;
    for y in top..top + 60 {
        let r = row(img, y);
        let n = r[left..left + 200].iter().filter(|&&p| (p & 0xFFFFFF) == 0x0563C1).count();
        best = best.max(n);
    }
    assert!(best > 150);
}

fn limits() {
    let page = page_init();
    let w = &mut new_writer(None, 11.0);
    for _ in 0..30 {
        write_paragraph(w, "Page");
        page_break(w);
    }
    write_paragraph(w, "Last");
    let body = finish_model(w);
    let doc = preview("T", Some("S"), &page, None, &body, None, Some("Truncated."), 1.0);
    assert_eq!(pictures(&doc), DOC_PAGES_MAX_DRAWN);
    assert!(doc.text().contains("S · 31 pages"));
    assert!(doc.text().contains("The first 20 of 31 pages are drawn"));
    assert!(doc.text().contains("Truncated."));
    // Zoomed: fewer pages drawn (memory), larger
    let zoomed = preview("T", Some("S"), &page, None, &body, None, None, 3.0);
    assert!(pictures(&zoomed) < DOC_PAGES_MAX_DRAWN);
    assert!(pictures(&zoomed) >= 1);
    assert_eq!(images(&zoomed)[0].width, 2857); // 595.3 pt x 4.8
                                                // A page setup out of range is put back to a usable one
    let broken = DocPageSetup {
        width: 0.0,
        height: -5.0,
        top: 900.0,
        bottom: 900.0,
        left: 500.0,
        right: 500.0,
        header: 2000.0,
        footer: 2000.0,
    };
    assert_eq!(count(&broken, None, &body, None), 31);
}

fn pages_or_text(pages: bool, page: &DocPageSetup, header: &Model, body: &Model) -> Doc {
    Doc::from(doc_pages_or_text(pages, b"T", Some(b"S"), page, Some(header), body, None, None, 1.0))
}

fn text_view() {
    let page = page_init();
    let body = one_line("Body text");
    let header = one_line("Head text");
    let doc = pages_or_text(false, &page, &header, &body);
    assert!(!doc.get().paged);
    assert!(doc.text().contains("Head text"));
    assert!(doc.text().contains("Body text"));
    let pages = pages_or_text(true, &page, &header, &body);
    assert!(pages.get().paged);
    assert!(!pages.text().contains("Body text"));
}

/// The size a damaged file gives its text: drawn no larger than Word can,
/// else the heights of its lines go over the numbers of Pango
fn huge_text() {
    let pages = |size| {
        let w = &mut new_writer(Some("DejaVu Serif"), 11.0);
        text_run(w, &"word ".repeat(40), &DocRun { size, ..run_init() });
        end_paragraph(w);
        count(&page_init(), None, &finish_model(w), None)
    };
    assert_eq!(pages(32767.0), pages(1638.0));
}
