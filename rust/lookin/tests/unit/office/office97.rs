//! ole_props and office97 (and the Office 97-2003 readers): compound files
//! built in memory (support/ole_builder.rs) and the LibreOffice fixtures of
//! tests/fixtures/preview.

use crate::support::garray::{ptr_item, ptr_len};
use crate::support::ole_builder::{ob_put16, ob_put32, OleBuilder};
use crate::support::preview_doc::Doc;
use crate::support::slide::{Slide, SlideDeck, SlideParagraph, SlideRun, SlideShape, SLIDE_ALIGN_CENTER, SLIDE_ANCHOR_MIDDLE, SLIDE_GEOM_ELLIPSE, SLIDE_NO_COLOR};
use crate::support::{borrowed, cstr, owned, tmp_dir, Suite};
use glib::ffi::{g_bytes_get_data, g_bytes_unref, g_error_free, GBytes, GError};
use lookin::office::office97::office97_preview;
use lookin::office::ole_props::{ole_properties_card, ole_properties_free, ole_properties_new, ole_properties_parse, ole_properties_subtitle, OleProperties};
use crate::support::ole_builder::{ole_free as ole_reader_free, ole_open as ole_reader_open};
use lookin::office::ppt_reader::ppt_reader_read;
use lookin::office::slide_render::{slide_deck_free, slide_shape_text};
use lookin::preview::preview_doc::{preview_doc_new, preview_paragraph_parse, PreviewParagraph, PreviewSpan};
use lookin::preview::preview_formats::preview_format_build_file;
use std::ffi::{c_char, c_int, c_uint};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "office97",
    display: false,
    cases: &[
        ("properties", properties),
        ("unknown_compound_file", unknown_compound_file),
        ("encrypted", encrypted),
        ("not_compound", not_compound),
        ("fixture_properties", fixture_properties),
        ("word97_synthetic", word97_synthetic),
        ("word97_formatting", word97_formatting),
        ("word97_encrypted", word97_encrypted),
        ("word6", word6),
        ("word_fixture", word_fixture),
        ("word_fixture_pages", word_fixture_pages),
        ("word_truncated", word_truncated),
        ("excel_synthetic", excel_synthetic),
        ("excel_encrypted", excel_encrypted),
        ("excel5", excel5),
        ("excel_fixture", excel_fixture),
        ("excel_truncated", excel_truncated),
        ("ppt_synthetic", ppt_synthetic),
        ("ppt_drawing", ppt_drawing),
        ("ppt_fixture", ppt_fixture),
        ("ppt_truncated", ppt_truncated),
    ],
    ..Suite::BASE
};

// PreviewStyle, PreviewAlign and PreviewDocFormat of preview/preview_doc.rs
const PREVIEW_STYLE_DIM: c_int = 2;
const PREVIEW_STYLE_BOLD: c_int = 4;
const PREVIEW_STYLE_ITALIC: c_int = 5;
const PREVIEW_STYLE_UNDERLINE: c_int = 6;
const PREVIEW_STYLE_STRIKE: c_int = 7;
const PREVIEW_STYLE_LINK: c_int = 24;
const PREVIEW_STYLE_FAMILY: c_int = 37;
const PREVIEW_STYLE_SCALE: c_int = 38;
const PREVIEW_STYLE_COLOR: c_int = 39;
const PREVIEW_STYLE_HIGHLIGHT: c_int = 40;
const PREVIEW_STYLE_PARAGRAPH: c_int = 41;
const PREVIEW_STYLE_OUTLINE1: c_int = 42;
const PREVIEW_STYLE_OUTLINE2: c_int = 43;
const PREVIEW_ALIGN_CENTER: c_int = 1;
const PREVIEW_ALIGN_RIGHT: c_int = 2;
const PREVIEW_DOC_TEXT: c_int = 0;
const PREVIEW_DOC_IMAGE_CHAR: &str = "\u{FFFC}";
/// OFFICE97_MAX_DRAWN of office/office97.rs
const OFFICE97_MAX_DRAWN: c_uint = 20;
// FileKind of core/file_types.rs
use lookin::core::file_types::FILE_KIND_TEXT;
const FILE_KIND_OLE: c_int = 31;

// --- Property sets ---

fn put_u32(a: &mut Vec<u8>, v: u32) {
    a.extend_from_slice(&v.to_le_bytes());
}

struct Prop {
    id: u32,
    kind: u32,
    text: &'static [u8], // VT_LPSTR
    number: u32,         // VT_I4 / VT_I2
    filetime: u64,       // VT_FILETIME
}

const fn prop(id: u32, kind: u32, text: &'static [u8], number: u32, filetime: u64) -> Prop {
    Prop { id, kind, text, number, filetime }
}

/// A SummaryInformation (doc_summary false) property set stream
fn property_set(doc_summary: bool, props: &[Prop]) -> Vec<u8> {
    const SUMMARY: [u8; 16] = [0xE0, 0x85, 0x9F, 0xF2, 0xF9, 0x4F, 0x68, 0x10, 0xAB, 0x91, 0x08, 0x00, 0x2B, 0x27, 0xB3, 0xD9];
    const DOC: [u8; 16] = [0x02, 0xD5, 0xCD, 0xD5, 0x9C, 0x2E, 0x1B, 0x10, 0x93, 0x97, 0x08, 0x00, 0x2B, 0x2C, 0xF9, 0xAE];
    let mut values: Vec<u8> = Vec::new();
    let mut offsets: Vec<u32> = Vec::new();
    let n = props.len() as u32;
    let table = 8 + n * 8;
    for p in props {
        offsets.push(table + values.len() as u32);
        put_u32(&mut values, p.kind);
        if p.kind == 30 {
            let len = p.text.len() as u32 + 1;
            put_u32(&mut values, len);
            values.extend_from_slice(p.text);
            values.push(0);
            while values.len() % 4 != 0 {
                values.push(0);
            }
        } else if p.kind == 64 {
            put_u32(&mut values, p.filetime as u32);
            put_u32(&mut values, (p.filetime >> 32) as u32);
        } else {
            put_u32(&mut values, p.number);
        }
    }
    let mut out: Vec<u8> = vec![0xFE, 0xFF, 0, 0, 5, 1, 2, 0];
    out.resize(24, 0);
    put_u32(&mut out, 1);
    out.extend_from_slice(if doc_summary { &DOC } else { &SUMMARY });
    put_u32(&mut out, 48);
    put_u32(&mut out, table + values.len() as u32);
    put_u32(&mut out, n);
    for (p, off) in props.iter().zip(&offsets) {
        put_u32(&mut out, p.id);
        put_u32(&mut out, *off);
    }
    out.extend_from_slice(&values);
    out
}

/// 2026-10-30 12:00:00 UTC as a FILETIME
const FT_2026: u64 = (1793361600u64 + 11644473600u64) * 10000000u64;

fn summary_stream() -> Vec<u8> {
    let p = [
        prop(1, 2, b"", 1252, 0),
        prop(2, 30, b"Caf\xe9 budget", 0, 0), // Windows-1252 é
        prop(4, 30, b"Ann Smith", 0, 0),
        prop(8, 30, b"Bob", 0, 0),
        prop(13, 64, b"", 0, FT_2026),
        prop(14, 3, b"", 3, 0),
        prop(15, 3, b"", 512, 0),
        prop(18, 30, b"Microsoft Office Word", 0, 0),
    ];
    property_set(false, &p)
}

fn st<'a>(p: *const c_char) -> Option<&'a str> {
    // SAFETY: NULL or a string of a live record
    unsafe { borrowed(p) }
}

fn parse_props(data: &[u8], props: *mut OleProperties) -> bool {
    // SAFETY: len bytes; live properties
    unsafe { ole_properties_parse(data.as_ptr(), data.len(), props) != 0 }
}

fn properties() {
    let b = summary_stream();
    let props = ole_properties_new();
    assert!(parse_props(&b, props));
    // SAFETY: live properties, freed at the end
    unsafe {
        let p = &*props;
        assert_eq!(st(p.title), Some("Café budget"));
        assert_eq!(st(p.author), Some("Ann Smith"));
        assert_eq!(st(p.last_author), Some("Bob"));
        assert_eq!(st(p.app_name), Some("Microsoft Office Word"));
        assert_eq!(p.modified, 1793361600);
        assert_eq!(p.pages, 3);
        assert_eq!(p.words, 512);
        assert_eq!(p.created, -1);
        let subtitle = owned(ole_properties_subtitle(props, c"Word 97-2003 document".as_ptr()));
        assert_eq!(subtitle.as_deref(), Some("Word 97-2003 document · Ann Smith · 3 pages · 512 words · modified 2026-10-30"));
        let doc = Doc::from_raw(preview_doc_new());
        ole_properties_card(doc.ptr(), props);
        assert!(doc.text().contains("Café budget"));
        assert!(doc.text().contains("3 pages · 512 words"));
    }
    // Document summary: slides, company
    let d = [prop(7, 3, b"", 12, 0), prop(15, 30, b"Initech", 0, 0)];
    let db = property_set(true, &d);
    assert!(parse_props(&db, props));
    // SAFETY: as above
    unsafe {
        assert_eq!((*props).slides, 12);
        assert_eq!(st((*props).company), Some("Initech"));
        ole_properties_free(props);
    }
    // Garbage and truncated sets
    let empty = ole_properties_new();
    assert!(!parse_props(b"not a property set at all, really not\0", empty));
    for cut in (0..b.len()).step_by(7) {
        parse_props(&b[..cut], empty);
    }
    // SAFETY: the properties of ours
    unsafe { ole_properties_free(empty) };
}

// --- Previews ---

/// A file in a temporary folder, both removed with it
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_dir(self.0.parent().unwrap());
    }
}

impl TempFile {
    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

/// Write data to a temporary file, removed when dropped
fn temp_file(data: &[u8], name: &str) -> TempFile {
    let dir = tmp_dir("office97_XXXXXX");
    let path = dir.join(name);
    std::fs::write(&path, data).unwrap();
    TempFile(path)
}

fn bytes_of<'a>(b: *mut GBytes) -> &'a [u8] {
    let mut len = 0usize;
    // SAFETY: a live GBytes of len bytes
    unsafe {
        let p = g_bytes_get_data(b, &mut len) as *const u8;
        if len == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(p, len)
        }
    }
}

fn build(ob: OleBuilder) -> Vec<u8> {
    ob.finish_vec()
}

fn preview_file(path: &str, name: &str, size: i64, raw: bool, error: Option<&mut *mut GError>) -> Option<Doc> {
    let (p, n) = (cstr(path), cstr(name));
    // SAFETY: C strings; NULL or an error slot of ours; the document handed over
    let d = unsafe {
        office97_preview(p.as_ptr(), n.as_ptr(), size, 65536, 1.0, OFFICE97_MAX_DRAWN, raw.into(), error.map_or(null_mut(), |e| (e as *mut *mut GError).cast()))
    };
    (!d.is_null()).then(|| Doc::from_raw(d))
}

fn unknown_compound_file() {
    let mut ob = OleBuilder::new();
    let summary = summary_stream();
    ob.add("\x05SummaryInformation", &summary);
    ob.add("Contents", b"x");
    ob.add("Storage/Inner", b"yz");
    let file = build(ob);
    let path = temp_file(&file, "drawing.vsd");
    let mut err = null_mut();
    let doc = preview_file(path.path(), "drawing.vsd", file.len() as i64, false, Some(&mut err));
    assert!(err.is_null());
    let doc = doc.unwrap();
    let t = doc.text();
    assert!(t.contains("Compound file"));
    assert!(t.contains("Café budget"));
    assert!(t.contains("Streams"));
    assert!(t.contains("\\005SummaryInformation"));
    assert!(t.contains("  Inner"));
}

fn encrypted() {
    let mut ob = OleBuilder::new();
    ob.add("EncryptionInfo", b"....");
    ob.add("EncryptedPackage", b"....");
    let file = build(ob);
    let path = temp_file(&file, "secret.doc");
    let doc = preview_file(path.path(), "secret.doc", 1024, false, None).unwrap();
    assert!(doc.text().contains("Encrypted"));
}

fn not_compound() {
    let junk = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1 but truncated\0"; // the C literal with its NUL
    assert_eq!(junk.len(), 23);
    let path = temp_file(junk, "broken.doc");
    let mut err = null_mut();
    assert!(preview_file(path.path(), "broken.doc", 23, false, Some(&mut err)).is_none());
    assert!(!err.is_null());
    // SAFETY: the error of ours
    unsafe { g_error_free(err) };
}

fn build_file(path: &str, name: &str, raw: bool, kind: Option<&mut c_int>, err: &mut *mut GError) -> Option<Doc> {
    let (p, n) = (cstr(path), cstr(name));
    // SAFETY: C strings; NULL cancellable; NULL or outputs of ours; the
    // document handed over
    let d = unsafe { preview_format_build_file(p.as_ptr(), n.as_ptr(), 65536, raw.into(), null_mut(), kind.map_or(null_mut(), |k| k), (err as *mut *mut GError).cast()) };
    (!d.is_null()).then(|| Doc::from_raw(d))
}

fn fixture_path(name: &str) -> String {
    Path::new("tests").join("fixtures").join("preview").join(name).to_str().unwrap().to_string()
}

/// Preview of a fixture through the whole pipeline
fn fixture(name: &str) -> Option<Doc> {
    let path = fixture_path(name);
    let mut err = null_mut();
    let mut kind = FILE_KIND_TEXT;
    // Word documents: their text view (m), which the tests read
    let doc = build_file(&path, name, name.ends_with(".doc"), Some(&mut kind), &mut err);
    assert!(err.is_null());
    assert_eq!(kind, FILE_KIND_OLE);
    doc
}

fn fixture_properties() {
    let doc = fixture("budget.xls");
    assert!(doc.is_some());
}

// --- Word 97-2003 ---

/// A Word 97 WordDocument stream: FIB, then the text at 2048 as two pieces
/// (8-bit, then UTF-16); the piece table goes in table (the 1Table stream)
fn word97_stream(ansi: &[u8], utf8: &str, flags: u16, table: &mut Vec<u8>) -> Vec<u8> {
    let mut f = vec![0u8; 4096];
    ob_put16(&mut f, 0xA5EC);
    ob_put16(&mut f[2..], 0xC1);
    ob_put16(&mut f[0x0A..], (flags | 0x0200) as u32); // 1Table
    ob_put16(&mut f[32..], 14); // csw
    ob_put16(&mut f[62..], 22); // cslw
    let w16: Vec<u16> = utf8.encode_utf16().collect();
    let n16 = w16.len() as u32;
    let n1 = ansi.len() as u32;
    ob_put32(&mut f[64 + 12..], n1 + n16); // ccpText
    let fclcb = 64 + 22 * 4;
    ob_put16(&mut f[fclcb..], 93);
    let rg = fclcb + 2;
    f[2048..2048 + ansi.len()].copy_from_slice(ansi);
    for (i, c) in w16.iter().enumerate() {
        ob_put16(&mut f[3072 + i * 2..], *c as u32);
    }
    // Clx: one Pcdt with two pieces
    let mut clx = [0u8; 64];
    clx[0] = 0x02;
    ob_put32(&mut clx[1..], 4 * 3 + 8 * 2);
    {
        let plc = &mut clx[5..];
        ob_put32(plc, 0);
        ob_put32(&mut plc[4..], n1);
        ob_put32(&mut plc[8..], n1 + n16);
        ob_put32(&mut plc[12 + 2..], (2048 * 2) | 0x40000000);
        ob_put32(&mut plc[20 + 2..], 3072);
    }
    let clx_len = 5 + 4 * 3 + 8 * 2;
    ob_put32(&mut f[rg + 66 * 4..], table.len() as u32);
    ob_put32(&mut f[rg + 67 * 4..], clx_len as u32);
    table.extend_from_slice(&clx[..clx_len]);
    f
}

fn preview_of(file: &[u8], name: &str) -> Doc {
    let path = temp_file(file, name);
    let mut err = null_mut();
    // Word documents: their text (the raw view), which the tests read
    let doc = preview_file(path.path(), name, file.len() as i64, name.ends_with(".doc"), Some(&mut err));
    assert!(err.is_null());
    doc.unwrap()
}

/// First span of a style covering the text "what" (None if none)
fn span_on<'a>(doc: &'a Doc, style: c_int, what: &str) -> Option<&'a PreviewSpan> {
    let at = doc.text().find(what).expect("text in the document");
    let start = doc.text()[..at].chars().count() as c_int;
    let end = start + what.chars().count() as c_int;
    doc.spans().iter().find(|sp| sp.style == style && sp.start <= start && sp.end >= end)
}

fn arg(sp: Option<&PreviewSpan>) -> Option<&str> {
    // SAFETY: the argument the document keeps
    unsafe { borrowed(sp.expect("a span").arg) }
}

fn layout(sp: Option<&PreviewSpan>) -> PreviewParagraph {
    let mut l = PreviewParagraph { align: 0, left: 0, right: 0, indent: 0, above: 0, below: 0 };
    // SAFETY: the argument of a span; a layout of ours
    assert!(unsafe { preview_paragraph_parse(sp.expect("a span").arg, &mut l) } != 0);
    l
}

fn word97_synthetic() {
    let mut table = Vec::new();
    let word = word97_stream(
        b"Caf\xe9 \x93menu\x94\r",
        "Fields \x13 HYPERLINK \"https://x.org/a?b&c\" \x14link\x15 and \u{e9}t\u{e9} \u{1F600}\r<b>\r",
        0,
        &mut table,
    );
    let mut ob = OleBuilder::new();
    ob.add("WordDocument", &word);
    ob.add("1Table", &table);
    let file = build(ob);
    let doc = preview_of(&file, "menu.doc");
    assert_eq!(doc.get().format, PREVIEW_DOC_TEXT);
    let t = doc.text();
    assert!(t.starts_with("menu.doc\nWord 97-2003 document · "));
    assert!(t.contains("\n\nCafé “menu”\nFields link and été 😀\n<b>\n"));
    assert!(span_on(&doc, PREVIEW_STYLE_LINK, "link").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_LINK, " and").is_none());
    assert!(!t.contains("HYPERLINK"));
}

/// Word 97 file with formatting: a style sheet (Normal: 12 pt in the second
/// font; Heading 1: bold 16 pt, centred), a font table, character runs
/// (colour, highlight, capitals) and paragraph runs (direct alignment and
/// indent) in FKPs, and a header and footer story
fn word97_formatted() -> Vec<u8> {
    let text = b"Title\rRed marked loud\r"; // main text
    let stories = b"Header line\rFooter line\r\r"; // header document
    let (n_text, n_hdd) = (text.len() as u32, stories.len() as u32);
    let mut f = vec![0u8; 4096];
    ob_put16(&mut f, 0xA5EC);
    ob_put16(&mut f[2..], 0xC1);
    ob_put16(&mut f[0x0A..], 0x0200);
    ob_put16(&mut f[32..], 14);
    ob_put16(&mut f[62..], 22);
    ob_put32(&mut f[64 + 12..], n_text); // ccpText
    ob_put32(&mut f[64 + 20..], n_hdd); // ccpHdd
    let rg = 64 + 22 * 4 + 2;
    ob_put16(&mut f[rg - 2..], 93);
    f[2048..2048 + text.len()].copy_from_slice(text);
    f[2048 + text.len()..2048 + text.len() + stories.len()].copy_from_slice(stories);
    let fc0: u32 = 2048;

    // CHPX FKP at page 6: "Title\r" plain, "Red" red, " marked" yellow, " loud\r" capitals
    {
        let page = &mut f[6 * 512..7 * 512];
        let cuts = [fc0, fc0 + 6, fc0 + 9, fc0 + 16, fc0 + n_text, fc0 + n_text + n_hdd];
        page[511] = 5;
        for (i, c) in cuts.iter().enumerate() {
            ob_put32(&mut page[4 * i..], *c);
        }
        let red = [7u8, 0x70, 0x68, 0xFF, 0x00, 0x00, 0x00, 0x00]; // sprmCCv
        let yellow = [3u8, 0x0C, 0x2A, 7]; // sprmCHighlight
        let caps = [3u8, 0x3B, 0x08, 1]; // sprmCFCaps
        page[200..200 + red.len()].copy_from_slice(&red);
        page[220..220 + yellow.len()].copy_from_slice(&yellow);
        page[240..240 + caps.len()].copy_from_slice(&caps);
        let rgb = &mut page[4 * 6..];
        rgb[0] = 0;
        rgb[1] = 100;
        rgb[2] = 110;
        rgb[3] = 120;
        rgb[4] = 0;
    }

    // PAPX FKP at page 7: "Title\r" style 1, the rest style 0 right-aligned, indented
    {
        let page = &mut f[7 * 512..8 * 512];
        page[511] = 2;
        ob_put32(page, fc0);
        ob_put32(&mut page[4..], fc0 + 6);
        ob_put32(&mut page[8..], fc0 + n_text + n_hdd);
        page[12] = 150;
        page[12 + 13] = 170;
        let papx1 = [2u8, 0x01, 0x00]; // istd 1
        let papx2 = [5u8, 0x00, 0x00, 0x61, 0x24, 2, 0x5E, 0x84, 0xD0, 0x02]; // istd 0, jc right, left 720
        page[300..300 + papx1.len()].copy_from_slice(&papx1);
        page[340..340 + papx2.len()].copy_from_slice(&papx2);
    }

    let mut t: Vec<u8> = vec![0; 4];
    // Clx: one 8-bit piece over the main text and the stories
    let mut clx = [0u8; 5 + 8 + 8];
    clx[0] = 0x02;
    ob_put32(&mut clx[1..], 16);
    ob_put32(&mut clx[5..], 0);
    ob_put32(&mut clx[9..], n_text + n_hdd);
    ob_put32(&mut clx[13 + 2..], (fc0 * 2) | 0x40000000);
    ob_put32(&mut f[rg + 66 * 4..], t.len() as u32);
    ob_put32(&mut f[rg + 67 * 4..], clx.len() as u32);
    t.extend_from_slice(&clx);
    // Bin tables: one FKP each
    let mut bte = [0u8; 12];
    ob_put32(&mut bte, fc0);
    ob_put32(&mut bte[4..], fc0 + n_text + n_hdd);
    ob_put32(&mut bte[8..], 6);
    ob_put32(&mut f[rg + 24 * 4..], t.len() as u32);
    ob_put32(&mut f[rg + 25 * 4..], 12);
    t.extend_from_slice(&bte);
    ob_put32(&mut bte[8..], 7);
    ob_put32(&mut f[rg + 26 * 4..], t.len() as u32);
    ob_put32(&mut f[rg + 27 * 4..], 12);
    t.extend_from_slice(&bte);
    // Style sheet
    let mut stsh: Vec<u8> = Vec::new();
    let mut stshi = [0u8; 2 + 18];
    stshi[..6].copy_from_slice(&[18, 0, 2, 0, 10, 0]);
    ob_put16(&mut stshi[2 + 12..], 0); // ftcAsci: the first font
    stsh.extend_from_slice(&stshi);
    let normal: [u8; 30] = [
        0, 0, 0x01, 0xFF, 0x02, 0x00, 0, 0, 0, 0, // sti 0, para, no base, 2 UPX
        1, 0, b'N', 0, 0, 0, // name "N"
        2, 0, 0, 0, // UPX papx: istd 0
        8, 0, 0x43, 0x4A, 24, 0, 0x4F, 0x4A, 1, 0, // UPX chpx: 12 pt, font 1
    ];
    let heading: [u8; 33] = [
        1, 0, 0x01, 0x00, 0x02, 0x00, 0, 0, 0, 0, // sti 1, base Normal
        1, 0, b'H', 0, 0, 0, //
        5, 0, 1, 0, 0x61, 0x24, 1, 0, // papx: istd 1, centred
        7, 0, 0x35, 0x08, 1, 0x43, 0x4A, 32, 0, // chpx: bold, 16 pt
    ];
    let mut cb = [0u8; 2];
    ob_put16(&mut cb, normal.len() as u32);
    stsh.extend_from_slice(&cb);
    stsh.extend_from_slice(&normal);
    ob_put16(&mut cb, heading.len() as u32);
    stsh.extend_from_slice(&cb);
    stsh.extend_from_slice(&heading);
    ob_put32(&mut f[rg + 2 * 4..], t.len() as u32);
    ob_put32(&mut f[rg + 3 * 4..], stsh.len() as u32);
    t.extend_from_slice(&stsh);
    // Font table: two FFN records
    let mut ft: Vec<u8> = vec![2, 0, 0, 0];
    for name in ["Arial", "Liberation Serif"] {
        let mut ffn = [0u8; 80];
        for (k, ch) in name.bytes().enumerate() {
            ob_put16(&mut ffn[40 + 2 * k..], ch as u32);
        }
        let size = 40 + 2 * (name.len() + 1);
        ffn[0] = (size - 1) as u8;
        ft.extend_from_slice(&ffn[..size]);
    }
    ob_put32(&mut f[rg + 30 * 4..], t.len() as u32);
    ob_put32(&mut f[rg + 31 * 4..], ft.len() as u32);
    t.extend_from_slice(&ft);
    // Header stories: 6 separators, even / odd header, even / odd footer, first header / footer
    let hdd: [u32; 13] = [0, 0, 0, 0, 0, 0, 0, 0, 12, 12, 24, 24, 24];
    ob_put32(&mut f[rg + 22 * 4..], t.len() as u32);
    ob_put32(&mut f[rg + 23 * 4..], (hdd.len() * 4) as u32);
    for v in hdd {
        put_u32(&mut t, v);
    }

    let mut ob = OleBuilder::new();
    ob.add("WordDocument", &f);
    ob.add("1Table", &t);
    build(ob)
}

fn word97_formatting() {
    let file = word97_formatted();
    let doc = preview_of(&file, "styled.doc");
    let t = doc.text();
    assert!(t.contains(
        "\n\nHeader line\n────────────────────────\nTitle\nRed marked LOUD\n\
         ────────────────────────\nFooter line\n"
    ));
    // Style: bold, 16 pt over Normal's 12 pt, centred; Normal's font
    assert!(span_on(&doc, PREVIEW_STYLE_BOLD, "Title").is_some());
    assert_eq!(arg(span_on(&doc, PREVIEW_STYLE_SCALE, "Title")), Some("1.333"));
    assert_eq!(arg(span_on(&doc, PREVIEW_STYLE_FAMILY, "Title")), Some("Liberation Serif"));
    assert!(span_on(&doc, PREVIEW_STYLE_OUTLINE1, "Title").is_some()); // Heading 1 style: the tagbar lists it
    assert!(span_on(&doc, PREVIEW_STYLE_OUTLINE1, "Red").is_none());
    assert_eq!(layout(span_on(&doc, PREVIEW_STYLE_PARAGRAPH, "Title")).align, PREVIEW_ALIGN_CENTER);
    // Direct formatting
    assert!(span_on(&doc, PREVIEW_STYLE_BOLD, "Red").is_none());
    assert!(span_on(&doc, PREVIEW_STYLE_SCALE, "Red").is_none());
    assert_eq!(arg(span_on(&doc, PREVIEW_STYLE_COLOR, "Red")), Some("#ff0000"));
    assert_eq!(arg(span_on(&doc, PREVIEW_STYLE_HIGHLIGHT, " marked")), Some("#ffff00"));
    let l = layout(span_on(&doc, PREVIEW_STYLE_PARAGRAPH, "Red marked"));
    assert_eq!(l.align, PREVIEW_ALIGN_RIGHT);
    assert_eq!(l.left, 48);
    assert!(span_on(&doc, PREVIEW_STYLE_DIM, "Header line").is_some());
}

fn word97_encrypted() {
    let mut table = Vec::new();
    let word = word97_stream(b"secret\r", "", 0x0100, &mut table);
    let mut ob = OleBuilder::new();
    ob.add("WordDocument", &word);
    ob.add("1Table", &table);
    let file = build(ob);
    let doc = preview_of(&file, "secret.doc");
    assert_eq!(doc.get().format, PREVIEW_DOC_TEXT);
    assert!(doc.text().contains("Encrypted"));
    assert!(!doc.text().contains("secret\n"));
}

fn word6() {
    // Word 6 / 95: nFib 101, text from fcMin to fcMac (8-bit)
    let mut w = [0u8; 1024];
    ob_put16(&mut w, 0xA5DC);
    ob_put16(&mut w[2..], 101);
    let text = b"Old document\rSecond \x96 paragraph\r";
    ob_put32(&mut w[0x18..], 512);
    ob_put32(&mut w[0x1C..], 512 + text.len() as u32);
    w[512..512 + text.len()].copy_from_slice(text);
    let mut ob = OleBuilder::new();
    ob.add("WordDocument", &w);
    let file = build(ob);
    let doc = preview_of(&file, "old.doc");
    assert!(doc.text().contains("\n\nOld document\nSecond – paragraph\n"));
}

/// The default view of a Word document: its pages (Letter in this file)
fn word_fixture_pages() {
    let path = fixture_path("report.doc");
    let mut err = null_mut();
    let doc = build_file(&path, "report.doc", false, None, &mut err);
    assert!(err.is_null());
    let doc = doc.unwrap();
    assert!(doc.get().paged != 0);
    assert!(doc.text().starts_with("Quarterly Report\nWord 97-2003 document · Lookin UI test · "));
    assert!(doc.text().contains("Page 1 of "));
    // SAFETY: the document's images
    assert!(unsafe { (*doc.get().images).len } >= 1);
    drop(doc);
    // Other compound files have no text view: the viewer shows their bytes
    let xls = fixture_path("budget.xls");
    assert!(build_file(&xls, "budget.xls", true, None, &mut err).is_none());
    assert!(err.is_null());
}

fn word_fixture() {
    let doc = fixture("report.doc").unwrap();
    assert_eq!(doc.get().format, PREVIEW_DOC_TEXT);
    let t = doc.text();
    assert!(t.starts_with("Quarterly Report\nWord 97-2003 document · Lookin UI test · "));
    assert!(t.contains("Text can be bold, italic, underlined or struck, with E = mc2."));
    assert!(span_on(&doc, PREVIEW_STYLE_BOLD, "bold").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_ITALIC, "italic").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_UNDERLINE, "underlined").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_STRIKE, "struck").is_some());
    assert_eq!(arg(span_on(&doc, PREVIEW_STYLE_FAMILY, "Prepared for")), Some("Calibri"));
    // Headings: the style's font and size (14 pt over 11 pt)
    assert_eq!(arg(span_on(&doc, PREVIEW_STYLE_SCALE, "Next steps")), Some("1.273"));
    assert!(span_on(&doc, PREVIEW_STYLE_OUTLINE2, "Next steps").is_some()); // Heading 2: in the tagbar
    // Nested list item indented further
    let outer = layout(span_on(&doc, PREVIEW_STYLE_PARAGRAPH, "Faster previews"));
    let inner = layout(span_on(&doc, PREVIEW_STYLE_PARAGRAPH, "Headings, lists"));
    assert!(inner.left > outer.left);
    assert!(span_on(&doc, PREVIEW_STYLE_LINK, "Project page").is_some());
    assert!(t.contains("│ Q1      │ 1 204 │ 3.2 GB │"));
    assert!(t.contains("End of the report.\n"));
}

/// A stream of a fixture (ole_reader_read)
fn fixture_stream(name: &str, stream: &str) -> Vec<u8> {
    let path = cstr(&fixture_path(name));
    let s = cstr(stream);
    // SAFETY: C strings; the reader and bytes of ours, freed
    unsafe {
        let ole = ole_reader_open(path.as_ptr(), null_mut());
        let b: *mut GBytes = crate::support::ole_builder::ole_read(ole, s.as_ptr(), 1 << 20);
        ole_reader_free(ole);
        let v = bytes_of(b).to_vec();
        g_bytes_unref(b);
        v
    }
}

/// Every truncation of the WordDocument stream fails cleanly
fn word_truncated() {
    let word = fixture_stream("report.doc", "WordDocument");
    let table = fixture_stream("report.doc", "1Table");
    let wlen = word.len();
    for cut in (0..wlen).step_by(wlen / 23 + 1) {
        let mut ob = OleBuilder::new();
        ob.add("WordDocument", &word[..cut]);
        ob.add("1Table", &table[..table.len() / 2]);
        let file = build(ob);
        let _doc = preview_of(&file, "cut.doc");
    }
}

// --- Excel 97-2003 ---

fn rec(a: &mut Vec<u8>, kind: u16, data: &[u8]) {
    let mut h = [0u8; 4];
    ob_put16(&mut h, kind as u32);
    ob_put16(&mut h[2..], data.len() as u32);
    a.extend_from_slice(&h);
    a.extend_from_slice(data);
}

/// row, col, xf header of a cell record
fn cell_head(p: &mut [u8], row: u32, col: u32, xf: u32) -> usize {
    ob_put16(p, row);
    ob_put16(&mut p[2..], col);
    ob_put16(&mut p[4..], xf);
    6
}

fn put_f64(p: &mut [u8], v: f64) {
    p[..8].copy_from_slice(&v.to_bits().to_le_bytes());
}

/// A BIFF8 workbook: globals (formats, XFs, one sheet, SST split by a
/// CONTINUE, optional FILEPASS / 1904 dates), then the sheet
fn biff8_workbook(encrypted: bool, date1904: bool) -> Vec<u8> {
    let mut g: Vec<u8> = Vec::new();
    let mut bof = [0u8; 16];
    ob_put16(&mut bof, 0x0600);
    ob_put16(&mut bof[2..], 0x0005);
    rec(&mut g, 0x0809, &bof);
    if encrypted {
        rec(&mut g, 0x002F, b"\x01\x00\x01\x00");
    }
    if date1904 {
        rec(&mut g, 0x0022, b"\x01\x00");
    }
    // FORMAT 164 "0.0%"; XF 0: General, XF 1: builtin 14 (date), XF 2: 164
    let mut fmt = [0u8; 16];
    ob_put16(&mut fmt, 164);
    ob_put16(&mut fmt[2..], 4);
    fmt[4] = 0;
    fmt[5..9].copy_from_slice(b"0.0%");
    rec(&mut g, 0x041E, &fmt[..9]);
    for ifmt in [0u32, 14, 164] {
        let mut xf = [0u8; 20];
        ob_put16(&mut xf[2..], ifmt);
        rec(&mut g, 0x00E0, &xf);
    }
    // BOUNDSHEET: position patched below
    let mut bs = [0u8; 16];
    bs[6] = 6;
    bs[7] = 0;
    bs[8..14].copy_from_slice(b"Ventes");
    let bs_at = g.len() + 4;
    rec(&mut g, 0x0085, &bs[..14]);
    // SST: "Hello", then "Wörld" whose characters continue in a CONTINUE
    // record switching from 8-bit to UTF-16
    let mut sst = [0u8; 64];
    ob_put32(&mut sst, 3);
    ob_put32(&mut sst[4..], 3);
    let mut n = 8;
    ob_put16(&mut sst[n..], 5);
    sst[n + 2] = 0;
    sst[n + 3..n + 8].copy_from_slice(b"Hello");
    n += 8;
    ob_put16(&mut sst[n..], 5);
    sst[n + 2] = 0;
    sst[n + 3] = b'W';
    n += 4;
    rec(&mut g, 0x00FC, &sst[..n]);
    let mut cont = [0u8; 32];
    let mut m = 0;
    cont[m] = 1; // the rest is UTF-16
    m += 1;
    ob_put16(&mut cont[m..], 0x00F6); // ö
    m += 2;
    ob_put16(&mut cont[m..], b'r' as u32);
    m += 2;
    ob_put16(&mut cont[m..], b'l' as u32);
    m += 2;
    ob_put16(&mut cont[m..], b'd' as u32);
    m += 2;
    ob_put16(&mut cont[m..], 3);
    cont[m + 2] = 0;
    cont[m + 3..m + 6].copy_from_slice(b"end");
    m += 6;
    rec(&mut g, 0x003C, &cont[..m]);
    rec(&mut g, 0x000A, b"");
    // The sheet
    let at = g.len() as u32;
    ob_put32(&mut g[bs_at..], at);
    let mut sbof = [0u8; 16];
    ob_put16(&mut sbof, 0x0600);
    ob_put16(&mut sbof[2..], 0x0010);
    rec(&mut g, 0x0809, &sbof);
    let mut c = [0u8; 32];
    let mut k;
    k = cell_head(&mut c, 0, 0, 0);
    ob_put32(&mut c[k..], 0);
    rec(&mut g, 0x00FD, &c[..k + 4]); // A1 LABELSST Hello
    k = cell_head(&mut c, 0, 1, 0);
    ob_put32(&mut c[k..], 1);
    rec(&mut g, 0x00FD, &c[..k + 4]); // B1 Wörld
    k = cell_head(&mut c, 0, 2, 0);
    ob_put32(&mut c[k..], 2);
    rec(&mut g, 0x00FD, &c[..k + 4]); // C1 end
    k = cell_head(&mut c, 1, 0, 0);
    ob_put32(&mut c[k..], (42 << 2) | 2);
    rec(&mut g, 0x027E, &c[..k + 4]); // A2 RK int 42
    k = cell_head(&mut c, 1, 1, 0);
    ob_put32(&mut c[k..], (1234 << 2) | 3);
    rec(&mut g, 0x027E, &c[..k + 4]); // B2 RK 12.34
    k = cell_head(&mut c, 1, 2, 2);
    put_f64(&mut c[k..], 0.125);
    rec(&mut g, 0x0203, &c[..k + 8]); // C2 12.5%
    k = cell_head(&mut c, 2, 0, 1);
    put_f64(&mut c[k..], 46000.0);
    rec(&mut g, 0x0203, &c[..k + 8]); // A3 date
    // MULRK D2:E2
    let mut mul = [0u8; 32];
    ob_put16(&mut mul, 1);
    ob_put16(&mut mul[2..], 3);
    ob_put16(&mut mul[4..], 0);
    ob_put32(&mut mul[6..], (7 << 2) | 2);
    ob_put16(&mut mul[10..], 0);
    ob_put32(&mut mul[12..], (8 << 2) | 2);
    ob_put16(&mut mul[16..], 4);
    rec(&mut g, 0x00BD, &mul[..18]);
    k = cell_head(&mut c, 2, 1, 0);
    c[k] = 1;
    c[k + 1] = 0;
    rec(&mut g, 0x0205, &c[..k + 2]); // B3 TRUE
    k = cell_head(&mut c, 2, 2, 0);
    c[k] = 0x07;
    c[k + 1] = 1;
    rec(&mut g, 0x0205, &c[..k + 2]); // C3 #DIV/0!
    // D3: a formula with a string result, then its STRING record
    k = cell_head(&mut c, 2, 3, 0);
    c[k..k + 8].fill(0);
    c[k] = 0;
    ob_put16(&mut c[k + 6..], 0xFFFF);
    rec(&mut g, 0x0006, &c[..k + 8 + 6]);
    let mut s = [0u8; 16];
    ob_put16(&mut s, 4);
    s[2] = 0;
    s[3..7].copy_from_slice(b"calc");
    rec(&mut g, 0x0207, &s[..7]);
    // LABEL in A5 after an empty row 4: sheets have gaps (empty rows)
    k = cell_head(&mut c, 4, 0, 0);
    ob_put16(&mut c[k..], 3);
    c[k + 2] = 0;
    c[k + 3..k + 6].copy_from_slice(b"gap");
    rec(&mut g, 0x0204, &c[..k + 6]);
    // LABEL in row 500: beyond max_rows
    k = cell_head(&mut c, 500, 0, 0);
    ob_put16(&mut c[k..], 3);
    c[k + 2] = 0;
    c[k + 3..k + 6].copy_from_slice(b"far");
    rec(&mut g, 0x0204, &c[..k + 6]);
    rec(&mut g, 0x000A, b"");
    g
}

fn workbook_preview(stream: &[u8], stream_name: &str) -> Doc {
    let mut ob = OleBuilder::new();
    ob.add(stream_name, stream);
    let file = build(ob);
    preview_of(&file, "book.xls")
}

fn excel_synthetic() {
    let wb = biff8_workbook(false, false);
    let doc = workbook_preview(&wb, "Workbook");
    let t = doc.text();
    assert!(t.contains("Excel 97-2003 workbook · 1 sheet"));
    assert!(t.contains("Hello"));
    assert!(t.contains("Wörld"));
    assert!(t.contains("end"));
    assert!(t.contains("42"));
    assert!(t.contains("12.34"));
    assert!(t.contains("12.5%"));
    assert!(t.contains("2025-12-09")); // serial 46000
    assert!(t.contains("TRUE"));
    assert!(t.contains("#DIV/0!"));
    assert!(t.contains("calc"));
    assert!(t.contains("gap"));
    assert!(!t.contains("far"));
    assert!(t.contains("Showing the first 300 rows."));
    // The 1904 date system shifts dates only
    let wb = biff8_workbook(false, true);
    let doc = workbook_preview(&wb, "Workbook");
    assert!(doc.text().contains("2029-12-10"));
    assert!(doc.text().contains("12.34"));
}

fn excel_encrypted() {
    let wb = biff8_workbook(true, false);
    let doc = workbook_preview(&wb, "Workbook");
    assert!(doc.text().contains("Encrypted"));
    assert!(!doc.text().contains("Hello"));
}

fn excel5() {
    // BIFF5 "Book": 8-bit strings in the code page (Windows-1252)
    let mut g: Vec<u8> = Vec::new();
    let mut bof = [0u8; 8];
    ob_put16(&mut bof, 0x0500);
    ob_put16(&mut bof[2..], 0x0005);
    rec(&mut g, 0x0809, &bof);
    rec(&mut g, 0x0042, b"\xe4\x04"); // code page 1252
    let mut bs = [0u8; 16];
    bs[6] = 4;
    bs[7..12].copy_from_slice(b"Feuil"); // cch 4: "Feui"
    let bs_at = g.len() + 4;
    rec(&mut g, 0x0085, &bs[..11]);
    rec(&mut g, 0x000A, b"");
    let at = g.len() as u32;
    ob_put32(&mut g[bs_at..], at);
    rec(&mut g, 0x0809, &bof);
    let mut c = [0u8; 32];
    let k = cell_head(&mut c, 0, 0, 0);
    ob_put16(&mut c[k..], 6);
    c[k + 2..k + 8].copy_from_slice(b"Caf\xe9 \x80");
    rec(&mut g, 0x0204, &c[..k + 8]);
    rec(&mut g, 0x000A, b"");
    let doc = workbook_preview(&g, "Book");
    assert!(doc.text().contains("Excel 5.0/95 workbook"));
    assert!(doc.text().contains("Café €"));
}

fn excel_fixture() {
    let doc = fixture("budget.xls").unwrap();
    let t = doc.text();
    assert!(t.contains("Excel 97-2003 workbook · 2 sheets"));
    assert!(t.contains("Household budget"));
    assert!(t.contains("Expenses · Income"));
    assert!(t.contains("2026-09-01"));
    assert!(t.contains("Groceries – café"));
    assert!(t.contains("1,250.00"));
    assert!(t.contains("62.5%"));
    assert!(t.contains("1,697.30"));
    assert!(t.contains("-3.25"));
}

fn excel_truncated() {
    let wb = fixture_stream("budget.xls", "Workbook");
    let len = wb.len();
    for cut in (0..len).step_by(len / 31 + 1) {
        let _doc = workbook_preview(&wb[..cut], "Workbook");
    }
}

// --- PowerPoint 97-2003 ---

fn ppt_rec(a: &mut Vec<u8>, verinst: u16, kind: u16, data: &[u8]) {
    let mut h = [0u8; 8];
    ob_put16(&mut h, verinst as u32);
    ob_put16(&mut h[2..], kind as u32);
    ob_put32(&mut h[4..], data.len() as u32);
    a.extend_from_slice(&h);
    a.extend_from_slice(data);
}

fn ppt_text(a: &mut Vec<u8>, text_type: u32, text: &[u8], bytes: bool) {
    ppt_rec(a, 0, 0x0F9F, &text_type.to_le_bytes());
    if bytes {
        ppt_rec(a, 0, 0x0FA8, text); // 8-bit: already Windows-1252
        return;
    }
    let mut t: Vec<u8> = Vec::new();
    for c in std::str::from_utf8(text).unwrap().encode_utf16() {
        t.extend_from_slice(&c.to_le_bytes());
    }
    ppt_rec(a, 0, 0x0FA0, &t);
}

/// A PowerPoint-style stream: the text in the document's SlideListWithText
fn ppt_stream(encrypted: bool) -> Vec<u8> {
    let mut list: Vec<u8> = Vec::new();
    let persist = [0u8; 20];
    ppt_rec(&mut list, 0, 0x03F3, &persist);
    ppt_text(&mut list, 0, b"Budget 2027", false);
    ppt_text(&mut list, 1, b"Rent\rFood \x80 drinks", true);
    ppt_rec(&mut list, 0, 0x03F3, &persist);
    ppt_text(&mut list, 6, b"Questions?", false);
    let mut doc: Vec<u8> = Vec::new();
    ppt_rec(&mut doc, 0x000F, 0x0FF0, &list); // instance 0: slides
    if encrypted {
        ppt_rec(&mut doc, 0x000F, 0x2F14, b"");
    }
    let mut s: Vec<u8> = Vec::new();
    ppt_rec(&mut s, 0x000F, 0x03E8, &doc);
    s
}

fn presentation_preview(stream: &[u8]) -> Doc {
    let mut ob = OleBuilder::new();
    ob.add("PowerPoint Document", stream);
    let file = build(ob);
    preview_of(&file, "deck.ppt")
}

/// A deck, freed with it
struct Deck(*mut SlideDeck);

impl Drop for Deck {
    fn drop(&mut self) {
        // SAFETY: a deck of ours, freed once
        unsafe { slide_deck_free(self.0.cast()) };
    }
}

impl Deck {
    fn get(&self) -> &SlideDeck {
        // SAFETY: a live deck of the header's layout
        unsafe { &*self.0 }
    }
    fn slide(&self, i: usize) -> &Slide {
        // SAFETY: the deck's slides
        unsafe { ptr_item(self.get().slides, i) }
    }
}

/// The slides of a PowerPoint Document stream
fn ppt_deck(stream: &[u8]) -> Deck {
    let mut ob = OleBuilder::new();
    ob.add("PowerPoint Document", stream);
    let file = build(ob);
    let path = temp_file(&file, "deck.ppt");
    let p = cstr(path.path());
    let mut err: *mut GError = null_mut();
    // SAFETY: a C string; an error slot of ours; the reader freed; the deck
    // handed over
    unsafe {
        let ole = ole_reader_open(p.as_ptr(), (&mut err as *mut *mut GError).cast());
        assert!(err.is_null());
        let deck = ppt_reader_read(ole, null_mut(), (&mut err as *mut *mut GError).cast());
        assert!(err.is_null());
        ole_reader_free(ole);
        Deck(deck.cast())
    }
}

fn shape_of(s: &Slide, i: usize) -> &SlideShape {
    // SAFETY: the slide's shapes
    unsafe { ptr_item(s.shapes, i) }
}

fn para_of(s: &SlideShape, i: usize) -> &SlideParagraph {
    // SAFETY: the shape's paragraphs
    unsafe { ptr_item(s.paragraphs, i) }
}

fn run_of(s: &SlideShape, para: usize, run: usize) -> &SlideRun {
    // SAFETY: the paragraph's runs
    unsafe { ptr_item(para_of(s, para).runs, run) }
}

fn ppt_synthetic() {
    // Text only in the slide list: the default title and body boxes
    let stream = ppt_stream(false);
    let doc = presentation_preview(&stream);
    let t = doc.text();
    assert!(t.contains("PowerPoint 97-2003 presentation · 2 slides"));
    assert!(t.contains(&format!("Slide 1 · Budget 2027\n{PREVIEW_DOC_IMAGE_CHAR}")));
    assert!(t.contains("Slide 2 · Questions?\n"));
    // SAFETY: the document's images
    assert_eq!(unsafe { (*doc.get().images).len }, 2);
    drop(doc);
    let deck = ppt_deck(&stream);
    let s1 = deck.slide(0);
    // SAFETY: the slide's shapes
    assert_eq!(unsafe { ptr_len(s1.shapes) }, 2);
    let title = shape_of(s1, 0);
    assert_eq!(run_of(title, 0, 0).size, 44.0);
    let body = shape_of(s1, 1);
    // SAFETY: the shape's paragraphs
    assert_eq!(unsafe { ptr_len(body.paragraphs) }, 2);
    assert_eq!(st(para_of(body, 0).bullet), Some("\u{2022}"));
    assert_eq!(st(run_of(body, 1, 0).text), Some("Food € drinks"));
    let s2 = deck.slide(1);
    assert_eq!(para_of(shape_of(s2, 0), 0).align, SLIDE_ALIGN_CENTER);
    drop(deck);
    let stream = ppt_stream(true);
    let doc = presentation_preview(&stream);
    assert!(doc.text().contains("Encrypted"));
    assert!(!doc.text().contains("Budget"));
}

/// An OfficeArt shape: FSP, OPT (id, value pairs), anchor, then extra records
fn art_shape(a: &mut Vec<u8>, kind: u32, flags: u32, props: &[u32], anchor_type: u16, anchor: Option<&[u8]>, extra: Option<&[u8]>) {
    let mut sp: Vec<u8> = Vec::new();
    let mut fsp = [0u8; 8];
    ob_put32(&mut fsp, 1024);
    ob_put32(&mut fsp[4..], flags);
    ppt_rec(&mut sp, (0x0002 | (kind << 4)) as u16, 0xF00A, &fsp);
    let n_props = (props.len() / 2) as u32;
    let mut opt: Vec<u8> = Vec::new();
    for p in props.chunks(2) {
        let mut e = [0u8; 6];
        ob_put16(&mut e, p[0]);
        ob_put32(&mut e[2..], p[1]);
        opt.extend_from_slice(&e);
    }
    ppt_rec(&mut sp, (0x0003 | (n_props << 4)) as u16, 0xF00B, &opt);
    if let Some(anc) = anchor {
        ppt_rec(&mut sp, 0, anchor_type, anc);
    }
    if let Some(x) = extra {
        sp.extend_from_slice(x);
    }
    ppt_rec(a, 0x000F, 0xF004, &sp);
}

/// A presentation with drawings: a filled rectangle with styled text, a
/// group with a child shape, the background, a colour scheme
fn ppt_drawn() -> Vec<u8> {
    let mut tree: Vec<u8> = Vec::new();
    let fspgr = [0u8; 16];
    let mut patriarch: Vec<u8> = Vec::new();
    ppt_rec(&mut patriarch, 0x0001, 0xF009, &fspgr);
    art_shape(&mut tree, 0, 0x05, &[], 0, None, Some(&patriarch));
    // Rectangle: fill scheme colour 5 (accent), no line; text "Hello" bold 40 pt in RGB green
    let rect_props = [0x0181u32, 0x08000005, 0x01FF, 0x00080000, 0x0087, 1];
    let rect_anchor: [i16; 4] = [576, 576, 2880, 1728]; // top, left, right, bottom
    let mut ra = [0u8; 8];
    for (i, v) in rect_anchor.iter().enumerate() {
        ob_put16(&mut ra[2 * i..], *v as u16 as u32);
    }
    let mut bx: Vec<u8> = Vec::new();
    let mut tb: Vec<u8> = Vec::new();
    ppt_text(&mut tb, 0, b"Hello", false);
    let style: [u8; 28] = [
        6, 0, 0, 0, 0, 0, 0x00, 0x08, 0x00, 0x00, 1, 0, // para: 6 chars, centred
        6, 0, 0, 0, 0x01, 0x00, 0x06, 0x00, 0x01, 0x00, 40, 0, 0x00, 0x80, 0x00, 0xFE,
    ];
    ppt_rec(&mut tb, 0, 0x0FA1, &style);
    ppt_rec(&mut bx, 0x000F, 0xF00D, &tb);
    art_shape(&mut tree, 1, 0x0A00, &rect_props, 0xF010, Some(&ra), Some(&bx));
    // Group: box 1152..2304 x 2304..3456 over child space 0..100
    let mut group: Vec<u8> = Vec::new();
    let mut gfirst: Vec<u8> = Vec::new();
    let mut child_space = [0u8; 16];
    ob_put32(&mut child_space, 0);
    ob_put32(&mut child_space[4..], 0);
    ob_put32(&mut child_space[8..], 100);
    ob_put32(&mut child_space[12..], 100);
    ppt_rec(&mut gfirst, 0x0001, 0xF009, &child_space);
    let mut ga = [0u8; 8];
    let group_anchor: [i16; 4] = [2304, 1152, 2304, 3456];
    for (i, v) in group_anchor.iter().enumerate() {
        ob_put16(&mut ga[2 * i..], *v as u16 as u32);
    }
    ppt_rec(&mut gfirst, 0, 0xF010, &ga);
    art_shape(&mut group, 0, 0x0201, &[], 0, None, Some(&gfirst));
    let ell_props = [0x0181u32, 0x000000FF, 0x01C0, 0x00FF0000];
    let mut ca = [0u8; 16];
    ob_put32(&mut ca, 50);
    ob_put32(&mut ca[4..], 0);
    ob_put32(&mut ca[8..], 100);
    ob_put32(&mut ca[12..], 50);
    art_shape(&mut group, 3, 0x0A82, &ell_props, 0xF00F, Some(&ca), None);
    ppt_rec(&mut tree, 0x000F, 0xF003, &group);
    let mut dg: Vec<u8> = Vec::new();
    ppt_rec(&mut dg, 0x000F, 0xF003, &tree);
    // Background: dark blue
    let bg_props = [0x0181u32, 0x00402010];
    art_shape(&mut dg, 1, 0x0C00, &bg_props, 0, None, None);
    let mut drawing: Vec<u8> = Vec::new();
    ppt_rec(&mut drawing, 0x000F, 0xF002, &dg);
    let mut slide: Vec<u8> = Vec::new();
    ppt_rec(&mut slide, 0x0002, 0x03EF, &[0u8; 24]);
    let mut scheme = [0u8; 32];
    scheme[5 * 4 + 1] = 0xA0; // accent: 00A000
    ppt_rec(&mut slide, 0x0010, 0x07F0, &scheme);
    ppt_rec(&mut slide, 0x000F, 0x040C, &drawing);
    let mut doc: Vec<u8> = Vec::new();
    let mut size = [0u8; 8];
    ob_put32(&mut size, 5760); // 720 pt
    ob_put32(&mut size[4..], 3240);
    ppt_rec(&mut doc, 0x0001, 0x03E9, &size);
    let mut s: Vec<u8> = Vec::new();
    ppt_rec(&mut s, 0x000F, 0x03E8, &doc);
    ppt_rec(&mut s, 0x000F, 0x03EE, &slide);
    s
}

fn ppt_drawing() {
    let stream = ppt_drawn();
    let deck = ppt_deck(&stream);
    assert_eq!(deck.get().width, 720.0);
    assert_eq!(deck.get().height, 405.0);
    // SAFETY: the deck's slides
    assert_eq!(unsafe { ptr_len(deck.get().slides) }, 1);
    let slide = deck.slide(0);
    assert_eq!(slide.background, 0x102040);
    assert_eq!(st(slide.title), Some("Hello"));
    // SAFETY: the slide's shapes
    assert_eq!(unsafe { ptr_len(slide.shapes) }, 2);
    let rect = shape_of(slide, 0);
    assert_eq!(rect.x, 72.0);
    assert_eq!(rect.y, 72.0);
    assert_eq!(rect.w, 288.0);
    assert_eq!(rect.h, 144.0);
    assert_eq!(rect.fill, 0x00A000);
    assert_eq!(rect.line, SLIDE_NO_COLOR);
    assert_eq!(rect.anchor, SLIDE_ANCHOR_MIDDLE);
    assert_eq!(para_of(rect, 0).align, SLIDE_ALIGN_CENTER);
    let r = run_of(rect, 0, 0);
    assert_eq!(st(r.text), Some("Hello"));
    assert!(r.bold != 0);
    assert_eq!(r.size, 40.0);
    assert_eq!(r.color, 0x008000);
    // The group child, mapped from its child space; flipped
    let ell = shape_of(slide, 1);
    assert_eq!(ell.geometry, SLIDE_GEOM_ELLIPSE);
    assert_eq!(ell.x, 144.0 + 72.0);
    assert_eq!(ell.y, 288.0);
    assert_eq!(ell.w, 72.0);
    assert!(ell.flip_v != 0);
    assert_eq!(ell.fill, 0xFF0000);
    assert_eq!(ell.line, 0x0000FF);
}

fn ppt_fixture() {
    let doc = fixture("roadmap.ppt").unwrap();
    let t = doc.text();
    assert!(t.starts_with("Lookin roadmap\nPowerPoint 97-2003 presentation · "));
    assert!(t.contains("2 slides"));
    assert!(t.contains(&format!("Slide 1 · Lookin roadmap\n{PREVIEW_DOC_IMAGE_CHAR}\nWelcome everyone.\n")));
    assert!(t.contains("Slide 2 · Previews\n"));
    // SAFETY: the document's images
    assert_eq!(unsafe { (*doc.get().images).len }, 2);
    drop(doc);

    let path = cstr(&fixture_path("roadmap.ppt"));
    // SAFETY: a C string; the reader freed at the end; the deck handed over
    let ole = unsafe { ole_reader_open(path.as_ptr(), null_mut()) };
    // SAFETY: as above
    let deck = Deck(unsafe { ppt_reader_read(ole, null_mut(), null_mut()) }.cast());
    let s2 = deck.slide(1);
    let mut bullets = false;
    // SAFETY: the slide's shapes
    for i in 0..unsafe { ptr_len(s2.shapes) } {
        let s = shape_of(s2, i);
        // SAFETY: a live shape; the text handed over
        let text = unsafe { owned(slide_shape_text((s as *const SlideShape).cast())) }.unwrap();
        assert!(!text.contains("Click to edit"));
        if text.starts_with("Archives") {
            assert_eq!(text, "Archives\nSpreadsheets – old and new\nMail files");
            assert_eq!(st(para_of(s, 0).bullet), Some("\u{2022}"));
            assert_eq!(s.fill, SLIDE_NO_COLOR); // LibreOffice's style, not drawn
            bullets = true;
        }
    }
    assert!(bullets);
    drop(deck);
    // SAFETY: the reader of ours
    unsafe { ole_reader_free(ole) };
}

fn ppt_truncated() {
    let stream = fixture_stream("roadmap.ppt", "PowerPoint Document");
    let len = stream.len();
    for cut in (0..len).step_by(len / 29 + 1) {
        let _doc = presentation_preview(&stream[..cut]);
    }
}

