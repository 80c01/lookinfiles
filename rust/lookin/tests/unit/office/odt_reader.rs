//! odt_reader: OpenDocument text page by page.

use crate::support::preview_doc::Doc;
use crate::support::Suite;
use lookin::formats::zip_reader::ZipReader;
use lookin::office::doc_writer::{doc_model_preview, DocBlock, DocModel, DocParagraph, DocSeg};
use lookin::office::odt_reader::{odt_file_pages, odt_reader_pages, odt_reader_read, OdtDocument};
use std::ffi::c_uint;

pub const SUITE: Suite = Suite {
    name: "odt_reader",
    display: false,
    cases: &[("read", read), ("pages", pages), ("truncated", truncated), ("not_odt", not_odt)],
    ..Suite::BASE
};

const FIXTURE: &str = "tests/fixtures/preview/report.odt";

fn zip_open(path: &str) -> ZipReader {
    ZipReader::open(path.as_bytes()).unwrap()
}

struct Odt(OdtDocument);

impl Odt {
    fn get(&self) -> &OdtDocument {
        &self.0
    }
    fn body(&self) -> &DocModel {
        &self.get().body
    }
}

fn str_of(b: &Option<Vec<u8>>) -> Option<&str> {
    b.as_deref().map(|b| std::str::from_utf8(b).unwrap())
}

fn segs(p: &DocParagraph) -> impl Iterator<Item = &DocSeg> {
    p.segs.iter()
}

fn text_of(s: &DocSeg) -> Option<&str> {
    s.text.as_deref().and_then(|t| std::str::from_utf8(t).ok())
}

/// The first segment of the body whose text contains what, or None
fn find_seg<'a>(m: &'a DocModel, what: &str) -> Option<(&'a DocSeg, &'a DocParagraph)> {
    for b in &m.blocks {
        let DocBlock::Paragraph(para) = b else {
            continue;
        };
        for s in segs(para) {
            if text_of(s).is_some_and(|t| t.contains(what)) {
                return Some((s, para));
            }
        }
    }
    None
}

fn has_picture(m: &DocModel) -> bool {
    for b in &m.blocks {
        let DocBlock::Paragraph(para) = b else {
            continue;
        };
        for s in segs(para) {
            if s.text.is_none() && s.image.is_some() {
                return true;
            }
        }
    }
    false
}

fn tables(m: &DocModel) -> c_uint {
    m.blocks.iter().filter(|b| matches!(b, DocBlock::Table(_))).count() as c_uint
}

fn read_odt(zip: &ZipReader, max_text: usize) -> Odt {
    Odt(odt_reader_read(zip, max_text).unwrap())
}

fn reader_pages(zip: &ZipReader, size: Option<&str>, max_text: usize) -> Doc {
    Doc::from_raw(odt_reader_pages(zip, b"report.odt", size.map(str::as_bytes), max_text, 1.0).unwrap().into_raw())
}

fn read() {
    let zip = zip_open(FIXTURE);
    let odt = read_odt(&zip, 100000);
    let o = odt.get();
    assert_eq!(str_of(&o.title), Some("Q3 report"));
    assert_eq!(str_of(&o.author), Some("Ada Lovelace"));
    assert!(!o.truncated);
    assert!(o.page.width > 100.0);
    assert!(o.page.height > o.page.width);

    let (_, para) = find_seg(odt.body(), "Summary").expect("Summary");
    assert_eq!(para.layout.outline, 1);
    let (s, _) = find_seg(odt.body(), "steadily").expect("steadily");
    assert!(s.run.italic);
    let (s, _) = find_seg(odt.body(), "new office").expect("new office");
    assert!(s.run.bold);
    assert!(s.run.underline);
    let (s, _) = find_seg(odt.body(), "version 2").expect("version 2");
    assert!(s.run.link);
    assert!(find_seg(odt.body(), "hidden footnote").is_none());
    // Numbered list: its label first, a hanging indent
    let (_, para) = find_seg(odt.body(), "Hire two people").expect("Hire two people");
    let label = segs(para).next().unwrap();
    assert!(text_of(label).unwrap().starts_with('1'));
    assert!(para.layout.first < 0.0);
    // Line break inside a paragraph
    assert!(find_seg(odt.body(), "Line one\u{2028}line two").is_some());
    assert_eq!(tables(odt.body()), 1);
    assert!(has_picture(odt.body()));

    // The text view of the model has it all
    let text = Doc::from_raw(doc_model_preview(&o.body).into_raw());
    assert!(text.text().contains("Quarterly report"));
    assert!(text.text().contains("Quarter"));
}

fn pages() {
    let zip = zip_open(FIXTURE);
    let doc = reader_pages(&zip, Some("9 kB"), 100000);
    assert!(doc.get().paged != 0);
    assert!(doc.text().contains("Q3 report"));
    assert!(doc.text().contains("OpenDocument text · Ada Lovelace · 9 kB · 1 page"));
    // SAFETY: the document's live array
    assert_eq!(unsafe { (*doc.get().images).len }, 1);
}

fn truncated() {
    let zip = zip_open(FIXTURE);
    let odt = read_odt(&zip, 20);
    assert!(odt.get().truncated);
    assert!(find_seg(odt.body(), "version 2").is_none());
    let doc = reader_pages(&zip, None, 20);
    assert!(doc.text().contains("Document truncated"));
}

fn file_pages(path: &str) -> Result<Doc, glib::Error> {
    odt_file_pages(path.as_bytes(), b"x", None, 100, 1.0).map(|d| Doc::from_raw(d.into_raw()))
}

fn not_odt() {
    assert!(file_pages("tests/fixtures/preview/sample.zip").is_err());
    assert!(file_pages("/nonexistent.odt").is_err());
}
