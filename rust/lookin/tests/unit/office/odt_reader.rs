//! odt_reader: OpenDocument text page by page.

use crate::support::garray::{ptr_item, ptr_len};
use crate::support::preview_doc::Doc;
use crate::support::{cstr, Suite};
use glib::ffi::{g_clear_error, GError, GPtrArray};
use lookin::formats::zip_reader::{zip_reader_free, zip_reader_open, ZipReader};
use lookin::office::doc_writer::doc_model_preview;
use lookin::office::odt_reader::{odt_document_free, odt_file_pages, odt_reader_pages, odt_reader_read, OdtDocument};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};

pub const SUITE: Suite = Suite {
    name: "odt_reader",
    display: false,
    cases: &[("read", read), ("pages", pages), ("truncated", truncated), ("not_odt", not_odt)],
    ..Suite::BASE
};

const FIXTURE: &str = "tests/fixtures/preview/report.odt";

// The document model of src/office/doc_writer.h (its Rust fields are
// crate-private): the parts the cases read
/// DocBlockKind of doc_writer.h
const DOC_BLOCK_PARAGRAPH: c_int = 0;
const DOC_BLOCK_TABLE: c_int = 1;

#[repr(C)]
struct DocRun {
    font: *const c_char,
    size: f64,
    bold: i32,
    italic: i32,
    underline: i32,
    strike: i32,
    caps: i32,
    link: i32,
    vert: c_int,
    color: u32,
    highlight: u32,
}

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

#[repr(C)]
struct DocSeg {
    text: *mut c_char,
    run: DocRun,
    image: *mut c_void,
    image_width: f64,
    image_name: *mut c_char,
}

#[repr(C)]
struct DocParagraph {
    segs: *mut GPtrArray, // DocSeg*
    layout: DocPara,
}

#[repr(C)]
struct DocBlock {
    kind: c_int,
    para: *mut DocParagraph,
    table: *mut c_void,
}

#[repr(C)]
struct DocModel {
    blocks: *mut GPtrArray, // DocBlock*
    default_font: *mut c_char,
    default_size: f64,
}

#[repr(C)]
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

/// OdtDocument of src/office/odt_reader.h
#[repr(C)]
struct OdtDoc {
    body: *mut DocModel,
    header: *mut DocModel,
    footer: *mut DocModel,
    page: DocPageSetup,
    title: *mut c_char,
    author: *mut c_char,
    truncated: i32,
}

struct Zip(*mut ZipReader);

impl Drop for Zip {
    fn drop(&mut self) {
        // SAFETY: a reader of zip_reader_open(), freed once
        unsafe { zip_reader_free(self.0) };
    }
}

fn zip_open(path: &str, error: Option<&mut *mut GError>) -> Zip {
    let p = cstr(path);
    let e = error.map_or(std::ptr::null_mut(), |e| e as *mut *mut GError as *mut *mut c_void);
    // SAFETY: a C string; e NULL or a GError* to fill
    Zip(unsafe { zip_reader_open(p.as_ptr(), e) })
}

struct Odt(*mut OdtDocument);

impl Drop for Odt {
    fn drop(&mut self) {
        // SAFETY: a document of odt_reader_read(), freed once
        unsafe { odt_document_free(self.0) };
    }
}

impl Odt {
    fn get(&self) -> &OdtDoc {
        assert!(!self.0.is_null());
        // SAFETY: a live OdtDocument, laid out as OdtDoc
        unsafe { &*(self.0 as *const OdtDoc) }
    }
    fn body(&self) -> &DocModel {
        // SAFETY: the document's body model
        unsafe { &*self.get().body }
    }
}

fn str_of<'a>(p: *const c_char) -> Option<&'a str> {
    // SAFETY: NULL or a C string of a live model
    unsafe { crate::support::borrowed(p) }
}

fn blocks(m: &DocModel) -> impl Iterator<Item = &DocBlock> {
    // SAFETY: a live array of DocBlock
    (0..unsafe { ptr_len(m.blocks) }).map(move |i| unsafe { ptr_item::<DocBlock>(m.blocks, i) })
}

fn segs(p: &DocParagraph) -> impl Iterator<Item = &DocSeg> {
    // SAFETY: a live array of DocSeg
    (0..unsafe { ptr_len(p.segs) }).map(move |i| unsafe { ptr_item::<DocSeg>(p.segs, i) })
}

/// The first segment of the body whose text contains what, or None
fn find_seg<'a>(m: &'a DocModel, what: &str) -> Option<(&'a DocSeg, &'a DocParagraph)> {
    for b in blocks(m) {
        if b.kind != DOC_BLOCK_PARAGRAPH {
            continue;
        }
        // SAFETY: a paragraph block has its paragraph
        let para = unsafe { &*b.para };
        for s in segs(para) {
            if str_of(s.text).is_some_and(|t| t.contains(what)) {
                return Some((s, para));
            }
        }
    }
    None
}

fn has_picture(m: &DocModel) -> bool {
    for b in blocks(m) {
        if b.para.is_null() {
            continue;
        }
        // SAFETY: the block's paragraph
        for s in segs(unsafe { &*b.para }) {
            if s.text.is_null() && !s.image.is_null() {
                return true;
            }
        }
    }
    false
}

fn tables(m: &DocModel) -> c_uint {
    blocks(m).filter(|b| b.kind == DOC_BLOCK_TABLE).count() as c_uint
}

fn read_odt(zip: &Zip, max_text: usize, error: Option<&mut *mut GError>) -> Odt {
    let e = error.map_or(std::ptr::null_mut(), |e| e as *mut *mut GError as *mut *mut c_void);
    // SAFETY: a live reader; e NULL or a GError* to fill
    Odt(unsafe { odt_reader_read(zip.0, max_text, e) })
}

fn reader_pages(zip: &Zip, size: Option<&CStr>, max_text: usize, error: Option<&mut *mut GError>) -> Doc {
    let e = error.map_or(std::ptr::null_mut(), |e| e as *mut *mut GError as *mut *mut c_void);
    // SAFETY: a live reader; C strings or NULL; e NULL or a GError* to fill
    Doc::from_raw(unsafe { odt_reader_pages(zip.0, c"report.odt".as_ptr(), size.map_or(std::ptr::null(), CStr::as_ptr), max_text, 1.0, e) })
}

fn read() {
    let mut err: *mut GError = std::ptr::null_mut();
    let zip = zip_open(FIXTURE, Some(&mut err));
    assert!(err.is_null());
    let odt = read_odt(&zip, 100000, Some(&mut err));
    assert!(err.is_null());
    let o = odt.get();
    assert_eq!(str_of(o.title), Some("Q3 report"));
    assert_eq!(str_of(o.author), Some("Ada Lovelace"));
    assert!(o.truncated == 0);
    assert!(o.page.width > 100.0);
    assert!(o.page.height > o.page.width);

    let (_, para) = find_seg(odt.body(), "Summary").expect("Summary");
    assert_eq!(para.layout.outline, 1);
    let (s, _) = find_seg(odt.body(), "steadily").expect("steadily");
    assert!(s.run.italic != 0);
    let (s, _) = find_seg(odt.body(), "new office").expect("new office");
    assert!(s.run.bold != 0);
    assert!(s.run.underline != 0);
    let (s, _) = find_seg(odt.body(), "version 2").expect("version 2");
    assert!(s.run.link != 0);
    assert!(find_seg(odt.body(), "hidden footnote").is_none());
    // Numbered list: its label first, a hanging indent
    let (_, para) = find_seg(odt.body(), "Hire two people").expect("Hire two people");
    let label = segs(para).next().unwrap();
    assert!(str_of(label.text).unwrap().starts_with('1'));
    assert!(para.layout.first < 0.0);
    // Line break inside a paragraph
    assert!(find_seg(odt.body(), "Line one\u{2028}line two").is_some());
    assert_eq!(tables(odt.body()), 1);
    assert!(has_picture(odt.body()));

    // The text view of the model has it all
    // SAFETY: the document's live body
    let text = Doc::from_raw(unsafe { doc_model_preview(o.body.cast()) });
    assert!(text.text().contains("Quarterly report"));
    assert!(text.text().contains("Quarter"));
}

fn pages() {
    let mut err: *mut GError = std::ptr::null_mut();
    let zip = zip_open(FIXTURE, Some(&mut err));
    assert!(err.is_null());
    let doc = reader_pages(&zip, Some(c"9 kB"), 100000, Some(&mut err));
    assert!(err.is_null());
    assert!(doc.get().paged != 0);
    assert!(doc.text().contains("Q3 report"));
    assert!(doc.text().contains("OpenDocument text · Ada Lovelace · 9 kB · 1 page"));
    // SAFETY: the document's live array
    assert_eq!(unsafe { (*doc.get().images).len }, 1);
}

fn truncated() {
    let zip = zip_open(FIXTURE, None);
    let odt = read_odt(&zip, 20, None);
    assert!(odt.get().truncated != 0);
    assert!(find_seg(odt.body(), "version 2").is_none());
    let doc = reader_pages(&zip, None, 20, None);
    assert!(doc.text().contains("Document truncated"));
}

fn file_pages(path: &str, err: &mut *mut GError) -> Doc {
    let p = cstr(path);
    // SAFETY: C strings; err a GError* to fill
    Doc::from_raw(unsafe {
        odt_file_pages(p.as_ptr(), c"x".as_ptr(), std::ptr::null(), 100, 1.0, err as *mut *mut GError as *mut *mut c_void)
    })
}

fn not_odt() {
    let mut err: *mut GError = std::ptr::null_mut();
    assert!(file_pages("tests/fixtures/preview/sample.zip", &mut err).is_null());
    assert!(!err.is_null());
    // SAFETY: the error set
    unsafe { g_clear_error(&mut err) };
    assert!(file_pages("/nonexistent.odt", &mut err).is_null());
    assert!(!err.is_null());
    // SAFETY: the error set
    unsafe { g_clear_error(&mut err) };
}
