//! doc_pages: documents drawn page by page.

use crate::support::preview_doc::Doc;
use crate::support::{cstr, Suite};
use glib::ffi::{g_bytes_get_data, g_bytes_new_take, g_bytes_unref, GBytes};
use gtk4::gdk_pixbuf::ffi as px;
use lookin::office::doc_pages::{doc_pages_count, doc_pages_or_text, doc_pages_preview};
use lookin::office::doc_writer::{
    doc_model_free, doc_page_setup_init, doc_run_init, doc_writer_cell_end, doc_writer_cell_start, doc_writer_end_paragraph,
    doc_writer_finish_model, doc_writer_image, doc_writer_new, doc_writer_page_break, doc_writer_row_end, doc_writer_row_start,
    doc_writer_table_end, doc_writer_table_start, doc_writer_text, DocModel, DocWriter,
};
use lookin::preview::preview_doc::PreviewImage;
use std::ffi::{c_char, c_int, c_uint};
use std::ptr::{null, null_mut};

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
        ("text_view", text_view),
    ],
    ..Suite::BASE
};

/// DOC_PAGES_MAX_DRAWN of src/office/doc_pages.h
const DOC_PAGES_MAX_DRAWN: usize = 20;

/// DocPageSetup of src/office/doc_writer.h (the Rust keeps its fields private)
#[repr(C)]
#[derive(Clone, Copy)]
struct DocPageSetup {
    width: f64,
    height: f64,
    top: f64,
    bottom: f64,
    left: f64,
    right: f64,
    header: f64,
    footer: f64,
}

/// DocRun of src/office/doc_writer.h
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

fn run_init() -> DocRun {
    // SAFETY: a plain struct, set by doc_run_init()
    let mut r: DocRun = unsafe { std::mem::zeroed() };
    // SAFETY: a DocRun of the header's layout
    unsafe { doc_run_init((&mut r as *mut DocRun).cast()) };
    r
}

fn page_init() -> DocPageSetup {
    // SAFETY: a plain struct, set by doc_page_setup_init()
    let mut p: DocPageSetup = unsafe { std::mem::zeroed() };
    // SAFETY: a DocPageSetup of the header's layout
    unsafe { doc_page_setup_init((&mut p as *mut DocPageSetup).cast()) };
    p
}

/// A model, freed with it (g_autoptr(DocModel))
struct Model(*mut DocModel);

impl Drop for Model {
    fn drop(&mut self) {
        // SAFETY: a model of ours, freed once
        unsafe { doc_model_free(self.0) };
    }
}

fn opt(m: Option<&Model>) -> *const DocModel {
    m.map_or(null(), |m| m.0)
}

fn new_writer(font: Option<&str>, size: f64) -> *mut DocWriter {
    let f = font.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { doc_writer_new(f.as_ref().map_or(null(), |f| f.as_ptr()), size) }
}

fn text_run(w: *mut DocWriter, text: &str, run: &DocRun) {
    let t = cstr(text);
    // SAFETY: a live writer; a C string; a DocRun of the header's layout
    unsafe { doc_writer_text(w, t.as_ptr(), -1, (run as *const DocRun).cast()) };
}

fn end_paragraph(w: *mut DocWriter) {
    // SAFETY: a live writer; NULL layout, label and label run
    unsafe { doc_writer_end_paragraph(w, null(), null(), null()) };
}

fn write_paragraph(w: *mut DocWriter, text: &str) {
    let run = run_init();
    text_run(w, text, &run);
    end_paragraph(w);
}

fn page_break(w: *mut DocWriter) {
    // SAFETY: a live writer
    unsafe { doc_writer_page_break(w) };
}

fn finish_model(w: *mut DocWriter) -> Model {
    // SAFETY: a writer of ours, consumed
    Model(unsafe { doc_writer_finish_model(w) })
}

/// A body of n paragraphs of a few lines each
fn long_body(n: u32) -> Model {
    let w = new_writer(Some("DejaVu Serif"), 11.0);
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
    let w = new_writer(None, 11.0);
    write_paragraph(w, text);
    finish_model(w)
}

fn count(page: &DocPageSetup, header: Option<&Model>, body: &Model, footer: Option<&Model>) -> c_uint {
    // SAFETY: a DocPageSetup of the header's layout; NULL or live models
    unsafe { doc_pages_count((page as *const DocPageSetup).cast(), opt(header), body.0, opt(footer)) }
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
    let t = cstr(title);
    let s = subtitle.map(cstr);
    let n = note.map(cstr);
    // SAFETY: C strings or NULL; a DocPageSetup of the header's layout; NULL
    // or live models; the document handed over
    Doc::from_raw(unsafe {
        doc_pages_preview(
            t.as_ptr(),
            s.as_ref().map_or(null(), |s| s.as_ptr()),
            (page as *const DocPageSetup).cast(),
            opt(header),
            body.0,
            opt(footer),
            n.as_ref().map_or(null(), |n| n.as_ptr()),
            zoom,
        )
    })
}

fn images(doc: &Doc) -> &[PreviewImage] {
    // SAFETY: the GArray of PreviewImage the document keeps
    unsafe { crate::support::garray::items(doc.get().images.cast()) }
}

fn pictures(doc: &Doc) -> usize {
    images(doc).len()
}

/// Row y of a page picture, as 32-bit pixels
fn row(img: &PreviewImage, y: c_int) -> &[u32] {
    // SAFETY: the picture's GBytes holds height rows of stride bytes, of
    // width 32-bit pixels each, aligned as cairo keeps them
    unsafe {
        let data = g_bytes_get_data(img.data as *mut GBytes, null_mut()) as *const u8;
        std::slice::from_raw_parts(data.add(y as usize * img.stride as usize) as *const u32, img.width as usize)
    }
}

/// Pixels of a page picture that are not white
fn inked(img: &PreviewImage, y0: c_int, y1: c_int) -> u32 {
    let mut n = 0;
    for y in y0.max(0)..y1.min(img.height) {
        for &p in row(img, y) {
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
    assert!(doc.get().paged != 0);
    assert!(doc.text().contains("Report"));
    assert!(doc.text().contains("Word document · 1 page"));
    assert_eq!(pictures(&doc), 1);
    let img = &images(&doc)[0];
    // A4 at 1.6 pixels per point
    assert_eq!(img.width, 952);
    assert_eq!(img.height, 1347);
    assert!(img.stride >= img.width * 4);
    // The text in the top margin box, nothing in the margin above it
    let top = (page.top * 1.6) as c_int;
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
    let w = new_writer(None, 11.0);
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
    let w = new_writer(None, 11.0);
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
    let header_y = (page.header * 1.6) as c_int;
    let footer_y = ((page.height - page.footer) * 1.6) as c_int;
    assert!(inked(img, header_y, header_y + 24) > 0);
    assert!(inked(img, footer_y - 24, footer_y) > 0);
    // Empty stories are left out
    let empty = one_line("   ");
    assert_eq!(count(&page, Some(&empty), &body, Some(&empty)), plain);
}

fn tables() {
    let page = page_init();
    let w = new_writer(None, 11.0);
    // SAFETY: a live writer, for every call of the loop
    unsafe { doc_writer_table_start(w) };
    let run = run_init();
    for r in 0..120 {
        // SAFETY: as above
        unsafe { doc_writer_row_start(w, (r == 0).into()) };
        for c in 0..3 {
            // SAFETY: as above
            unsafe { doc_writer_cell_start(w, 1) };
            text_run(w, &format!("Cell {r}.{c}"), &run);
            end_paragraph(w);
            // SAFETY: as above
            unsafe { doc_writer_cell_end(w) };
        }
        // SAFETY: as above
        unsafe { doc_writer_row_end(w) };
    }
    // SAFETY: as above
    unsafe { doc_writer_table_end(w) };
    let body = finish_model(w);
    let n = count(&page, None, &body, None);
    assert!(n >= 2);
    assert!(n <= 8);
    let doc = preview("T", None, &page, None, &body, None, None, 1.0);
    // Borders: ink at the left edge of the body column
    let img = &images(&doc)[0];
    let top = (page.top * 1.6) as c_int;
    let x = (page.left * 1.6) as usize;
    let mut dark = 0;
    for y in top..top + 200 {
        let r = row(img, y);
        dark += ((r[x] & 0xFF) < 0x80 || (r[x + 1] & 0xFF) < 0x80) as u32;
    }
    assert!(dark > 150);
}

/// A PNG of a w x h picture filled with rgba
fn png(w: c_int, h: c_int, rgba: u32) -> *mut GBytes {
    // SAFETY: a new pixbuf, saved then unreffed; the buffer handed to the
    // GBytes
    unsafe {
        let pix = px::gdk_pixbuf_new(px::GDK_COLORSPACE_RGB, 0, 8, w, h);
        px::gdk_pixbuf_fill(pix, rgba);
        let mut data: *mut u8 = null_mut();
        let mut len = 0usize;
        assert!(
            px::gdk_pixbuf_save_to_buffer(pix, (&mut data as *mut *mut u8).cast(), &mut len, c"png".as_ptr(), null_mut(), null::<c_char>())
                != 0
        );
        glib::gobject_ffi::g_object_unref(pix.cast());
        g_bytes_new_take(data.cast(), len)
    }
}

fn picture() {
    let page = page_init();
    let bytes = png(40, 20, 0xFF0000FF);
    let w = new_writer(None, 11.0);
    // SAFETY: a live writer; a GBytes of ours (the writer takes its own
    // reference); C strings
    unsafe {
        doc_writer_image(w, bytes.cast(), 144.0, c"red.png".as_ptr()); // 2 inches wide
        end_paragraph(w);
        doc_writer_image(w, null_mut(), 0.0, c"chart.emf".as_ptr());
        end_paragraph(w);
        g_bytes_unref(bytes);
    }
    let body = finish_model(w);
    let doc = preview("T", None, &page, None, &body, None, None, 1.0);
    let img = &images(&doc)[0];
    // Red pixels: 144 pt wide (230 px), 115 px high
    let top = (page.top * 1.6) as c_int;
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
    let w = new_writer(None, 11.0);
    // SAFETY: as in picture
    unsafe {
        doc_writer_image(w, bytes.cast(), 120.0, c"line.png".as_ptr());
        end_paragraph(w);
        g_bytes_unref(bytes);
    }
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
    let w = new_writer(None, 20.0);
    let mut run = run_init();
    run.link = 1;
    text_run(w, "linked words here", &run);
    end_paragraph(w);
    let body = finish_model(w);
    let doc = preview("T", None, &page, None, &body, None, None, 1.0);
    let img = &images(&doc)[0];
    // The underline: a row of the link colour (0x0563C1) under the text
    let top = (page.top * 1.6) as c_int;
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
    let w = new_writer(None, 11.0);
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
    let broken = DocPageSetup { width: 0.0, height: -5.0, top: 900.0, bottom: 900.0, left: 500.0, right: 500.0, header: 2000.0, footer: 2000.0 };
    assert_eq!(count(&broken, None, &body, None), 31);
}

fn pages_or_text(pages: bool, page: &DocPageSetup, header: &Model, body: &Model) -> Doc {
    // SAFETY: C strings; a DocPageSetup of the header's layout; live models
    Doc::from_raw(unsafe {
        doc_pages_or_text(pages.into(), c"T".as_ptr(), c"S".as_ptr(), (page as *const DocPageSetup).cast(), header.0, body.0, null(), null(), 1.0)
    })
}

fn text_view() {
    let page = page_init();
    let body = one_line("Body text");
    let header = one_line("Head text");
    let doc = pages_or_text(false, &page, &header, &body);
    assert!(doc.get().paged == 0);
    assert!(doc.text().contains("Head text"));
    assert!(doc.text().contains("Body text"));
    let pages = pages_or_text(true, &page, &header, &body);
    assert!(pages.get().paged != 0);
    assert!(!pages.text().contains("Body text"));
}
