//! doc_reader: Word 97-2003 documents built in memory (FIB, one 8-bit
//! piece, FKPs, style sheet) and read as text.

use crate::support::ole_builder::{ob_put16, ob_put32, OleBuilder};
use crate::support::preview_doc::Doc;
use crate::support::{borrowed, Suite};
use glib::ffi::{g_bytes_unref, g_error_free, GBytes, GError};
use lookin::office::doc_reader::doc_reader_preview;
use crate::support::ole_builder::{ole_free as ole_reader_free, ole_new_from_bytes as ole_reader_new_from_bytes};
use lookin::office::ole_reader::OleReader;
use lookin::preview::preview_doc::{preview_paragraph_parse, PreviewParagraph, PreviewSpan};
use std::ffi::c_int;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "doc_reader",
    display: false,
    cases: &[
        ("char_flags", char_flags),
        ("styles_chain", styles_chain),
        ("lists_fields_tables", lists_fields_tables),
        ("truncated_and_stories", truncated_and_stories),
        ("errors", errors),
    ],
    ..Suite::BASE
};

// PreviewStyle and PreviewAlign of preview/preview_doc.rs
const PREVIEW_STYLE_DIM: c_int = 2;
const PREVIEW_STYLE_BOLD: c_int = 4;
const PREVIEW_STYLE_ITALIC: c_int = 5;
const PREVIEW_STYLE_LINK: c_int = 24;
const PREVIEW_STYLE_SUPERSCRIPT: c_int = 34;
const PREVIEW_STYLE_SUBSCRIPT: c_int = 35;
const PREVIEW_STYLE_SCALE: c_int = 38;
const PREVIEW_STYLE_COLOR: c_int = 39;
const PREVIEW_STYLE_HIGHLIGHT: c_int = 40;
const PREVIEW_STYLE_PARAGRAPH: c_int = 41;
const PREVIEW_STYLE_OUTLINE1: c_int = 42;
const PREVIEW_ALIGN_CENTER: c_int = 1;

const FC0: u32 = 2048;

/// Direct formatting over [from, to) characters of the text
struct Run {
    from: u32,
    to: u32,
    istd: u16, // paragraph runs
    grpprl: &'static [u8],
}

const fn run(from: u32, to: u32, istd: u16, grpprl: &'static [u8]) -> Run {
    Run { from, to, istd, grpprl }
}

#[derive(Default)]
struct DocSpec<'a> {
    text: &'a [u8],            // main text
    stories: Option<&'a [u8]>, // header document after it
    chpx: &'a [Run],
    papx: &'a [Run],
    stsh: Option<&'a [u8]>, // style sheet
    flags: u16,             // FIB flags (1Table is added)
    nfib: u16,
}

/// One FKP page with the runs; gaps get runs without properties
fn fkp_page(page: &mut [u8], runs: &[Run], papx: bool, end: u32) {
    page[..512].fill(0);
    let n = runs.len();
    page[511] = n as u8;
    let step = if papx { 13 } else { 1 };
    let rgb = 4 * (n + 1);
    let mut at = 256usize;
    for (i, r) in runs.iter().enumerate() {
        ob_put32(&mut page[4 * i..], FC0 + r.from);
        ob_put32(&mut page[4 * (i + 1)..], if i + 1 < n { FC0 + runs[i + 1].from } else { FC0 + r.to.max(end) });
        page[rgb + i * step] = (at / 2) as u8;
        let len = r.grpprl.len();
        if papx {
            // cb (words), istd, then the sprms
            page[at] = 0;
            page[at + 1] = ((len + 2 + 1) / 2) as u8;
            ob_put16(&mut page[at + 2..], r.istd as u32);
            page[at + 4..at + 4 + len].copy_from_slice(r.grpprl);
            at += 4 + len;
        } else {
            page[at] = len as u8;
            page[at + 1..at + 1 + len].copy_from_slice(r.grpprl);
            at += 1 + len;
        }
        at = (at + 1) & !1;
    }
}

fn doc_file(d: &DocSpec) -> *mut GBytes {
    let n_text = d.text.len() as u32;
    let n_hdd = d.stories.map_or(0, |s| s.len() as u32);
    let mut f = vec![0u8; 8 * 512];
    ob_put16(&mut f, 0xA5EC);
    ob_put16(&mut f[2..], if d.nfib != 0 { d.nfib as u32 } else { 0xC1 });
    ob_put16(&mut f[0x0A..], (d.flags | 0x0200) as u32);
    ob_put16(&mut f[32..], 14);
    ob_put16(&mut f[62..], 22);
    ob_put32(&mut f[64 + 12..], n_text);
    ob_put32(&mut f[64 + 20..], n_hdd);
    let rg = 64 + 22 * 4 + 2;
    ob_put16(&mut f[rg - 2..], 93);
    let fc0 = FC0 as usize;
    f[fc0..fc0 + n_text as usize].copy_from_slice(d.text);
    if let Some(s) = d.stories {
        let at = fc0 + n_text as usize;
        f[at..at + n_hdd as usize].copy_from_slice(s);
    }
    // Word 6 fields
    ob_put32(&mut f[0x18..], FC0);
    ob_put32(&mut f[0x1C..], FC0 + n_text);

    let mut t: Vec<u8> = vec![0; 4];
    let mut clx = [0u8; 5 + 8 + 8];
    clx[0] = 0x02;
    ob_put32(&mut clx[1..], 16);
    ob_put32(&mut clx[9..], n_text + n_hdd);
    ob_put32(&mut clx[13 + 2..], (FC0 * 2) | 0x40000000);
    ob_put32(&mut f[rg + 66 * 4..], t.len() as u32);
    ob_put32(&mut f[rg + 67 * 4..], clx.len() as u32);
    t.extend_from_slice(&clx);
    let mut bte = [0u8; 12];
    ob_put32(&mut bte, FC0);
    ob_put32(&mut bte[4..], FC0 + n_text + n_hdd);
    if !d.chpx.is_empty() {
        fkp_page(&mut f[6 * 512..], d.chpx, false, n_text + n_hdd);
        ob_put32(&mut bte[8..], 6);
        ob_put32(&mut f[rg + 24 * 4..], t.len() as u32);
        ob_put32(&mut f[rg + 25 * 4..], 12);
        t.extend_from_slice(&bte);
    }
    if !d.papx.is_empty() {
        fkp_page(&mut f[7 * 512..], d.papx, true, n_text + n_hdd);
        ob_put32(&mut bte[8..], 7);
        ob_put32(&mut f[rg + 26 * 4..], t.len() as u32);
        ob_put32(&mut f[rg + 27 * 4..], 12);
        t.extend_from_slice(&bte);
    }
    if let Some(st) = d.stsh {
        ob_put32(&mut f[rg + 2 * 4..], t.len() as u32);
        ob_put32(&mut f[rg + 3 * 4..], st.len() as u32);
        t.extend_from_slice(st);
    }
    if let Some(stories) = d.stories {
        // 6 separators, even / odd header (odd: the first line), even / odd footer, first header / footer
        let cut = stories.iter().position(|&b| b == b'\r').map_or(n_hdd, |nl| nl as u32 + 1);
        let hdd: [u32; 13] = [0, 0, 0, 0, 0, 0, 0, 0, cut, cut, n_hdd, n_hdd, n_hdd];
        ob_put32(&mut f[rg + 22 * 4..], t.len() as u32);
        ob_put32(&mut f[rg + 23 * 4..], (hdd.len() * 4) as u32);
        for v in hdd {
            let mut b = [0u8; 4];
            ob_put32(&mut b, v);
            t.extend_from_slice(&b);
        }
    }
    let mut ob = OleBuilder::new();
    ob.add("WordDocument", &f);
    ob.add("1Table", &t);
    ob.finish()
}

/// A style sheet of n styles
fn stsh_new() -> Vec<u8> {
    let mut stshi = [0u8; 2 + 18];
    stshi[..6].copy_from_slice(&[18, 0, 0, 0, 10, 0]);
    stshi.to_vec()
}

fn stsh_add(st: &mut Vec<u8>, sti: u32, stk: u32, base: u32, para: &[u8], chr: &[u8]) {
    let mut s: Vec<u8> = Vec::new();
    let mut head = [0u8; 10];
    ob_put16(&mut head, sti);
    ob_put16(&mut head[2..], stk | (base << 4));
    ob_put16(&mut head[4..], if stk == 1 { 2 } else { 1 });
    s.extend_from_slice(&head);
    s.extend_from_slice(&[1, 0, b'S', 0, 0, 0]);
    let mut cb = [0u8; 2];
    if stk == 1 {
        ob_put16(&mut cb, para.len() as u32 + 2);
        s.extend_from_slice(&cb);
        let istd = [0u8; 2];
        s.extend_from_slice(&istd);
        s.extend_from_slice(para);
        if s.len() % 2 != 0 {
            s.push(0);
        }
    }
    ob_put16(&mut cb, chr.len() as u32);
    s.extend_from_slice(&cb);
    s.extend_from_slice(chr);
    ob_put16(&mut cb, s.len() as u32);
    st.extend_from_slice(&cb);
    st.extend_from_slice(&s);
    let cstd = st[2] as u32 + 1;
    ob_put16(&mut st[2..], cstd); // cstd
}

fn new_ole(file: *mut GBytes) -> *mut OleReader {
    // SAFETY: a GBytes of ours (the reader keeps its own reference)
    unsafe { ole_reader_new_from_bytes(file.cast(), null_mut()) }
}

/// The document of a reader (None on an error)
fn preview_of(ole: *mut OleReader, title: &std::ffi::CStr, subtitle: &std::ffi::CStr, max_text: usize, encrypted: Option<&mut c_int>, error: Option<&mut *mut GError>) -> Option<Doc> {
    // SAFETY: a live reader; C strings; NULL or outputs of ours; the
    // document handed over
    let d = unsafe {
        doc_reader_preview(
            ole,
            title.as_ptr(),
            subtitle.as_ptr(),
            max_text,
            0,
            1.0,
            encrypted.map_or(null_mut(), |e| e),
            error.map_or(null_mut(), |e| (e as *mut *mut GError).cast()),
        )
    };
    (!d.is_null()).then(|| Doc::from_raw(d))
}

fn read_spec(d: &DocSpec, max_text: usize, encrypted: Option<&mut c_int>, error: Option<&mut *mut GError>) -> Option<Doc> {
    let file = doc_file(d);
    let ole = new_ole(file);
    assert!(!ole.is_null());
    let doc = preview_of(ole, c"t.doc", c"Word", max_text, encrypted, error);
    // SAFETY: the reader and bytes of ours
    unsafe {
        ole_reader_free(ole);
        g_bytes_unref(file);
    }
    doc
}

/// First span of a style covering the text "what" (None if none)
fn span_on<'a>(doc: &'a Doc, style: c_int, what: &str) -> Option<&'a PreviewSpan> {
    let at = doc.text().find(what).expect("text in the document");
    let start = doc.text()[..at].chars().count() as c_int;
    let end = start + what.chars().count() as c_int;
    doc.spans().iter().find(|sp| sp.style == style && sp.start <= start && sp.end >= end)
}

fn arg(sp: &PreviewSpan) -> Option<&str> {
    // SAFETY: the argument the document keeps
    unsafe { borrowed(sp.arg) }
}

fn layout_of(sp: &PreviewSpan) -> PreviewParagraph {
    let mut layout = PreviewParagraph { align: 0, left: 0, right: 0, indent: 0, above: 0, below: 0 };
    // SAFETY: the argument of a span; a layout of ours
    assert!(unsafe { preview_paragraph_parse(sp.arg, &mut layout) } != 0);
    layout
}

fn char_flags() {
    // Normal is bold and 12 pt; 0x81 flips it, 0x80 keeps it; hidden text goes
    let mut st = stsh_new();
    const NORMAL: &[u8] = &[0x35, 0x08, 1, 0x43, 0x4A, 24, 0];
    stsh_add(&mut st, 0, 1, 0x0FFF, &[], NORMAL);
    const FLIP: &[u8] = &[0x35, 0x08, 0x81];
    const KEEP: &[u8] = &[0x35, 0x08, 0x80, 0x48, 0x2A, 1];
    const HIDE: &[u8] = &[0x3C, 0x08, 1];
    const SUB: &[u8] = &[0x48, 0x2A, 2, 0x0C, 0x2A, 40, 0x42, 0x2A, 6];
    const RGB: &[u8] = &[0x70, 0x68, 1, 2, 3, 0xFF];
    let chpx = [run(0, 6, 0, FLIP), run(6, 12, 0, KEEP), run(12, 18, 0, HIDE), run(18, 24, 0, SUB), run(24, 30, 0, RGB)];
    let d = DocSpec { text: b"plain bold+ HIDE! lower auto\r", chpx: &chpx, stsh: Some(&st), ..Default::default() };
    let mut error = null_mut();
    let doc = read_spec(&d, 1000, None, Some(&mut error));
    assert!(error.is_null());
    let doc = doc.unwrap();
    let t = doc.text();
    assert!(t.contains("\n\nplain bold+ lower auto\n"));
    assert!(!t.contains("HIDE"));
    assert!(span_on(&doc, PREVIEW_STYLE_BOLD, "plain").is_none());
    assert!(span_on(&doc, PREVIEW_STYLE_BOLD, "bold+").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_SUPERSCRIPT, "bold+").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_SUBSCRIPT, "lower").is_some());
    assert_eq!(arg(span_on(&doc, PREVIEW_STYLE_COLOR, "lower").unwrap()), Some("#ff0000"));
    // An ico index past 16 and a colour with 0xFF in its last byte: automatic
    assert!(span_on(&doc, PREVIEW_STYLE_HIGHLIGHT, "lower").is_none());
    assert!(span_on(&doc, PREVIEW_STYLE_COLOR, "auto").is_none());
}

fn styles_chain() {
    // Heading 1 without formatting: Word's look (bold, 16 pt); a chain
    // of 20 styles: only the 16 nearest count
    let mut st = stsh_new();
    stsh_add(&mut st, 0, 1, 0x0FFF, &[], &[]); // Normal: 10 pt, no size of its own
    stsh_add(&mut st, 1, 1, 0, &[], &[]);
    const ITALIC: &[u8] = &[0x36, 0x08, 1];
    for i in 2..22u32 {
        // 2 -> 3 -> ... -> 21, and 21 is italic
        stsh_add(&mut st, 100, 1, if i + 1 < 22 { i + 1 } else { 0x0FFF }, &[], if i == 21 { ITALIC } else { &[] });
    }
    const CENTER: &[u8] = &[0x61, 0x24, 1];
    let papx = [run(0, 6, 1, CENTER), run(6, 10, 2, &[]), run(10, 15, 6, &[])];
    let d = DocSpec { text: b"Title\rFar\rNear\r", papx: &papx, stsh: Some(&st), ..Default::default() };
    let doc = read_spec(&d, 1000, None, None).unwrap();
    assert!(span_on(&doc, PREVIEW_STYLE_BOLD, "Title").is_some());
    assert_eq!(arg(span_on(&doc, PREVIEW_STYLE_SCALE, "Title").unwrap()), Some("1.600"));
    assert!(span_on(&doc, PREVIEW_STYLE_OUTLINE1, "Title").is_some());
    let layout = layout_of(span_on(&doc, PREVIEW_STYLE_PARAGRAPH, "Title").unwrap());
    assert_eq!(layout.align, PREVIEW_ALIGN_CENTER);
    assert!(span_on(&doc, PREVIEW_STYLE_ITALIC, "Far").is_none());
    assert!(span_on(&doc, PREVIEW_STYLE_ITALIC, "Near").is_some());
}

fn lists_fields_tables() {
    // A list item past level 8, a nested field, an unclosed one, a table of two cells and a row mark
    const LIST: &[u8] = &[0x0B, 0x46, 1, 0, 0x0A, 0x26, 11];
    const CELL: &[u8] = &[0x16, 0x24, 1];
    const ROW: &[u8] = &[0x16, 0x24, 1, 0x17, 0x24, 1];
    const TEXT: &[u8] = b"Item\r\
        \x13 HYPERLINK \"u\" \x14go \x13PAGE\x143\x15!\x15 after\r\
        A\x07B\x07\x07\
        Out\x0bline\x1ex\x1fy\x01\r";
    let a = TEXT.iter().position(|&b| b == b'\r').unwrap() as u32 + 1;
    let b = TEXT[a as usize..].iter().position(|&x| x == b'\r').unwrap() as u32 + a + 1;
    let c = b + 4; // "A\aB\a", then the row mark
    let e = c + 1;
    let papx = [run(0, a, 0, LIST), run(a, b, 0, &[]), run(b, c, 0, CELL), run(c, e, 0, ROW), run(e, e + 14, 0, &[])];
    let d = DocSpec { text: TEXT, papx: &papx, ..Default::default() };
    let doc = read_spec(&d, 1000, None, None).unwrap();
    let t = doc.text();
    assert!(t.contains("\u{2022}"));
    assert!(t.contains("Item"));
    assert!(t.contains("go 3! after"));
    assert!(span_on(&doc, PREVIEW_STYLE_LINK, "go 3!").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_LINK, " after").is_none());
    assert!(!t.contains("PAGE"));
    assert!(t.contains("Out\u{2028}line-xy\n")); // line break, non-breaking hyphen; the rest dropped
    let layout = layout_of(span_on(&doc, PREVIEW_STYLE_PARAGRAPH, "Item").unwrap());
    assert_eq!(layout.left, 9 * 18 * 4 / 3); // points to pixels
    assert_eq!(layout.indent, -18 * 4 / 3);
    assert!(t.contains('A'));
    assert!(t.contains('B'));
}

fn truncated_and_stories() {
    let mut s = String::new();
    for i in 0..50 {
        s.push_str(&format!("Paragraph {i}\r"));
    }
    let d = DocSpec { text: s.as_bytes(), stories: Some(b"Head\rFoot\r\r"), ..Default::default() };
    let doc = read_spec(&d, 60, None, None).unwrap();
    let t = doc.text();
    assert!(t.contains("Paragraph 3\n"));
    assert!(!t.contains("Paragraph 30"));
    assert!(t.contains("The document continues"));
    assert!(span_on(&doc, PREVIEW_STYLE_DIM, "Head").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_DIM, "Foot").is_some());
}

/// g_assert_error(error, G_IO_ERROR, code), then the error cleared
fn take_error(error: &mut *mut GError, code: c_int, message: Option<&str>) {
    assert!(!error.is_null());
    // SAFETY: the error of ours, freed once
    unsafe {
        assert_eq!((**error).domain, gio::ffi::g_io_error_quark());
        assert_eq!((**error).code, code);
        if let Some(m) = message {
            assert_eq!(borrowed((**error).message), Some(m));
        }
        g_error_free(*error);
    }
    *error = null_mut();
}

/// The message of an error, then the error cleared (g_assert_cmpstr on
/// error->message: the domain unchecked, as in the C)
fn take_message(error: &mut *mut GError, message: &str) {
    assert!(!error.is_null());
    // SAFETY: the error of ours, freed once
    unsafe {
        assert_eq!(borrowed((**error).message), Some(message));
        g_error_free(*error);
    }
    *error = null_mut();
}

fn file_of(streams: &[(&str, &[u8])]) -> *mut GBytes {
    let mut ob = OleBuilder::new();
    for (name, data) in streams {
        ob.add(name, data);
    }
    ob.finish()
}

fn errors() {
    let mut enc: c_int = 1;
    let mut error = null_mut();
    let d = DocSpec { text: b"secret\r", flags: 0x0100, ..Default::default() };
    assert!(read_spec(&d, 100, Some(&mut enc), Some(&mut error)).is_none());
    assert!(enc != 0);
    take_error(&mut error, gio::ffi::G_IO_ERROR_PERMISSION_DENIED, None);

    // Word 6: the text from fcMin to fcMac
    let w6 = DocSpec { text: b"Old\x96text\r", nfib: 0x65, ..Default::default() };
    let doc = read_spec(&w6, 100, Some(&mut enc), Some(&mut error));
    assert!(error.is_null());
    assert!(enc == 0);
    assert!(doc.unwrap().text().contains("Old\u{2013}text\n"));

    // Not Word, truncated, no stream
    struct Bad {
        byte0: u8,
        len: usize,
        code: c_int,
        message: &'static str,
    }
    let bad = [
        Bad { byte0: 0x00, len: 4096, code: gio::ffi::G_IO_ERROR_INVALID_DATA, message: "not a Word document" },
        Bad { byte0: 0xEC, len: 16, code: gio::ffi::G_IO_ERROR_INVALID_DATA, message: "the document header is truncated" },
        Bad { byte0: 0xEC, len: 40, code: gio::ffi::G_IO_ERROR_INVALID_DATA, message: "the text of the document cannot be found" },
    ];
    for b in &bad {
        let mut w = [0u8; 4096];
        w[0] = b.byte0;
        w[1] = 0xA5;
        ob_put16(&mut w[2..], 0xC1);
        let file = file_of(&[("WordDocument", &w[..b.len])]);
        let ole = new_ole(file);
        assert!(preview_of(ole, c"t", c"s", 100, None, Some(&mut error)).is_none());
        take_error(&mut error, b.code, Some(b.message));
        // SAFETY: the reader and bytes of ours
        unsafe {
            ole_reader_free(ole);
            g_bytes_unref(file);
        }
    }
    // A header without its fibRgFcLcb
    let mut w = [0u8; 4096];
    ob_put16(&mut w, 0xA5EC);
    ob_put16(&mut w[2..], 0xC1);
    ob_put16(&mut w[32..], 14);
    let file = file_of(&[("WordDocument", &w)]);
    let ole = new_ole(file);
    assert!(preview_of(ole, c"t", c"s", 100, None, Some(&mut error)).is_none());
    take_message(&mut error, "the document header is damaged");
    // No table stream
    ob_put16(&mut w[62..], 22);
    ob_put16(&mut w[64 + 88..], 93);
    // SAFETY: the reader and bytes of ours
    unsafe {
        ole_reader_free(ole);
        g_bytes_unref(file);
    }
    let file = file_of(&[("WordDocument", &w)]);
    let ole = new_ole(file);
    assert!(preview_of(ole, c"t", c"s", 100, None, Some(&mut error)).is_none());
    take_error(&mut error, gio::ffi::G_IO_ERROR_NOT_FOUND, None);
    // SAFETY: as above
    unsafe {
        ole_reader_free(ole);
        g_bytes_unref(file);
    }
    // A piece table that is not one
    let file = file_of(&[("WordDocument", &w), ("0Table", b"\x03\x00\x00\x00\x00")]);
    let ole = new_ole(file);
    assert!(preview_of(ole, c"t", c"s", 100, None, Some(&mut error)).is_none());
    take_message(&mut error, "damaged piece table");
    // SAFETY: as above
    unsafe {
        ole_reader_free(ole);
        g_bytes_unref(file);
    }
}
