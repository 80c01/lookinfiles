//! mail_message and mail_view (and the mail previews of preview_formats):
//! headers, MIME, charsets and the fixtures of tests/fixtures/mail.

use crate::support::garray::{ptr_item, ptr_len};
use crate::support::msg_builder::{msg_add_string, msg_build};
use crate::support::ole_builder::OleBuilder;
use crate::support::preview_doc::Doc;
use crate::support::tnef_builder::tnef_build;
use crate::support::utf8::utf8;
use crate::support::{borrowed, cstr, owned, Suite};
use glib::ffi::{g_bytes_get_data, g_bytes_get_size, g_bytes_new, g_bytes_unref, g_clear_error, g_ptr_array_unref, GBytes, GError};
use lookin::core::file_types::{file_kind_detect, file_kind_from_name, file_kind_of_path};
use lookin::mail::mail_box::{mail_box_free, mail_box_looks_like, mail_box_message, mail_box_scan, MailBox, MailBoxEntry};
use lookin::mail::mail_dir::{mail_dir_kind, mail_dir_preview};
use lookin::mail::mail_message::{
    mail_decode_header, mail_message_attachments, mail_message_body, mail_message_find_cid, mail_message_free, mail_message_header, mail_message_parse,
    mail_parse_date, mail_part_text, mail_to_utf8,
};
use lookin::mail::mail_msg::{mail_msg_decompress_rtf, mail_msg_read};
use lookin::mail::mail_store::mail_store_preview;
use lookin::mail::mail_tnef::{mail_tnef_looks_like, mail_tnef_read};
use lookin::mail::mail_view::{mail_view_message, MailMessage, MailPart};
use crate::support::ole_builder::{ole_free as ole_reader_free, ole_new_from_bytes as ole_reader_new_from_bytes};
use lookin::office::ole_reader::OleReader;
use lookin::preview::preview_doc::OwnedDoc;
use lookin::preview::preview_formats::{preview_format_build, preview_format_build_file, PreviewInput};
use std::ffi::{c_char, c_int, c_void};
use std::path::Path;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "mail",
    display: false,
    cases: &[
        ("encoded_words", encoded_words),
        ("dates", dates),
        ("mime", mime),
        ("dates_edges", dates_edges),
        ("mime_edges", mime_edges),
        ("mime_limits", mime_limits),
        ("charsets", charsets),
        ("fixtures", fixtures),
        ("detection", detection),
        ("mbox", mbox),
        ("mbox_large", mbox_large),
        ("mbox_pages", mbox_pages),
        ("mail_dirs", mail_dirs),
        ("msg", msg),
        ("msg_rtf", msg_rtf),
        ("msg_damaged", msg_damaged),
        ("tnef", tnef),
        ("stores", stores),
    ],
    ..Suite::BASE
};

// Constants of core/file_types.rs, preview/preview_doc.rs,
// mail/mail_box.rs, mail/mail_dir.rs, mail/mail_store.rs
use lookin::core::file_types::FILE_KIND_TEXT;
const FILE_KIND_DIFF: c_int = 24;
const FILE_KIND_OLE: c_int = 31;
const FILE_KIND_MAIL: c_int = 32;
const PREVIEW_DOC_TEXT: c_int = 0;
use lookin::preview::preview_doc::PREVIEW_DOC_HTML;
const MAIL_BOX_FULL_SCAN: usize = 16 * 1024 * 1024;
const MAIL_DIR_NONE: c_int = 0;
const MAIL_DIR_MAILDIR: c_int = 1;
const MAIL_DIR_MH: c_int = 2;
use lookin::mail::mail_store::MAIL_STORE_HEADER_BYTES;

/// A parsed message, freed with it
struct Msg(*mut MailMessage);

impl Drop for Msg {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: a message of ours, freed once
            unsafe { mail_message_free(self.0) };
        }
    }
}

impl Msg {
    fn get(&self) -> &MailMessage {
        assert!(!self.0.is_null());
        // SAFETY: a live message
        unsafe { &*self.0 }
    }
    fn root(&self) -> &MailPart {
        // SAFETY: the root part of a live message
        unsafe { &*self.get().root }
    }
}

fn parse_n(text: &[u8], max_part: usize) -> Msg {
    // SAFETY: the bytes and their length
    Msg(unsafe { mail_message_parse(text.as_ptr().cast(), text.len(), max_part) })
}

fn parse(text: &str) -> Msg {
    parse_n(text.as_bytes(), 1 << 20)
}

fn s<'a>(p: *const c_char) -> Option<&'a str> {
    // SAFETY: NULL or a string the message keeps
    unsafe { borrowed(p) }
}

fn decode(raw: &[u8]) -> Option<String> {
    let c = std::ffi::CString::new(raw).unwrap();
    // SAFETY: a C string; the result handed over
    unsafe { owned(mail_decode_header(c.as_ptr())) }
}

fn date(text: &str) -> i64 {
    let c = cstr(text);
    // SAFETY: a C string
    unsafe { mail_parse_date(c.as_ptr()) }
}

fn part_text(p: *const MailPart) -> Option<String> {
    // SAFETY: NULL or a part of a live message; the text handed over
    unsafe { owned(mail_part_text(p)) }
}

fn body(m: &Msg, html: bool) -> *const MailPart {
    // SAFETY: a live message
    unsafe { mail_message_body(m.0, html.into()) }
}

fn bytes_of<'a>(b: *mut c_void) -> &'a [u8] {
    let mut n = 0usize;
    // SAFETY: live bytes
    let d = unsafe { g_bytes_get_data(b.cast(), &mut n) };
    if n == 0 {
        return &[];
    }
    // SAFETY: n bytes at d
    unsafe { std::slice::from_raw_parts(d.cast(), n) }
}

/// mail_message_attachments(), unreffed with it
struct Atts(*mut lookin::glib::GPtrArray);

impl Drop for Atts {
    fn drop(&mut self) {
        // SAFETY: our reference
        unsafe { g_ptr_array_unref(self.0.cast()) };
    }
}

impl Atts {
    fn of(m: &Msg) -> Atts {
        // SAFETY: a live message
        Atts(unsafe { mail_message_attachments(m.0) })
    }
    fn len(&self) -> usize {
        // SAFETY: a live array
        unsafe { ptr_len(self.0.cast()) }
    }
    fn at(&self, i: usize) -> &MailPart {
        assert!(i < self.len());
        // SAFETY: a live array of parts
        unsafe { ptr_item::<MailPart>(self.0.cast(), i) }
    }
}

fn encoded_words() {
    assert_eq!(decode(b"=?UTF-8?B?QW5uIE3DvGxsZXI=?= <ann@example.org>").as_deref(), Some("Ann Müller <ann@example.org>"));
    // Adjacent encoded words: the space between them is dropped
    assert_eq!(decode(b"=?UTF-8?Q?R=C3=A9union_de?= =?UTF-8?Q?_lundi?= ok").as_deref(), Some("Réunion de lundi ok"));
    assert_eq!(decode(b"=?iso-8859-1*fr?q?Fran=E7ois?=").as_deref(), Some("François"));
    // Raw 8-bit (Windows-1252), folded lines, broken encoded words
    assert_eq!(decode(b"Caf\xe9\r\n\tcr\xe8me").as_deref(), Some("Café crème"));
    assert_eq!(decode(b"=?UTF-8?X?bad?= =?UTF-8?B?").as_deref(), Some("=?UTF-8?X?bad?= =?UTF-8?B?"));
    // SAFETY: NULL is allowed
    assert!(unsafe { mail_decode_header(null()) }.is_null());
}

fn dates() {
    assert_eq!(date("Thu, 29 Oct 2026 18:02:00 +0100"), 1793293320);
    assert_eq!(date("29 Oct 2026 17:02:00 GMT"), 1793293320);
    assert_eq!(date("Thu, 29 Oct 26 12:02 EST"), 1793293320);
    assert_eq!(date("yesterday"), -1);
    // SAFETY: NULL is allowed
    assert_eq!(unsafe { mail_parse_date(null()) }, -1);
}

/// Unix time of a UTC date
fn utc(y: i32, mo: i32, d: i32, h: i32, mi: i32) -> i64 {
    glib::DateTime::from_utc(y, mo, d, h, mi, 0.0).unwrap().to_unix()
}

fn dates_edges() {
    // Two-digit years: below 50 is 20xx, else 19xx
    assert_eq!(date("1 Jan 49 10:00"), utc(2049, 1, 1, 10, 0));
    assert_eq!(date("1 Jan 50 10:00"), utc(1950, 1, 1, 10, 0));
    // Numeric zones and US zone names
    assert_eq!(date("3 Mar 2026 10:00:00 -0530"), utc(2026, 3, 3, 15, 30));
    assert_eq!(date("3 Mar 2026 10:00 PDT"), utc(2026, 3, 3, 17, 0));
    // No such day, no time, no month: not a date
    assert_eq!(date("31 Feb 2026 10:00"), -1);
    assert_eq!(date("3 Mar 2026"), -1);
    assert_eq!(date("3 2026 10:00"), -1);
}

fn mime_edges() {
    // RFC 2231: charset, percent escapes, continuations encoded and not
    let m = parse("Content-Type: application/octet-stream;\n name*0*=utf-8''%E2%82%AC%20x; name*1=\".txt\"\n\ndata");
    assert_eq!(s(m.root().filename), Some("€ x.txt"));
    drop(m);
    let m = parse("Content-Type: text/plain; charset*=''UTF-8; name=\"=?UTF-8?Q?caf=C3=A9?=.txt\"\n\ndata");
    assert_eq!(s(m.root().charset), Some("utf-8"));
    assert_eq!(s(m.root().filename), Some("café.txt"));
    drop(m);
    // Quoted-printable: soft line breaks and escapes
    let m = parse("Content-Transfer-Encoding: quoted-printable\n\nab=\r\ncd=3D=\nef =E9");
    assert_eq!(bytes_of(m.root().data), b"abcd=ef \xe9");
    drop(m);
    // multipart/related: the inline image is found by its cid and is not an
    // attachment; the forwarded message is one
    let text = "Subject: =?UTF-8?B?w6l0w6k=?=\nContent-Type: multipart/mixed; boundary=out\n\n--out\n\
                Content-Type: multipart/related; boundary=in\n\n--in\nContent-Type: text/html\n\n<img src=\"cid:img1\">\n\
                --in\nContent-Type: image/png\nContent-ID: <img1>\nContent-Transfer-Encoding: base64\n\niVBORw==\n--in--\n\
                --out\nContent-Type: message/rfc822\n\nSubject: inner\n\ninner body\n--out--\n";
    let m = parse(text);
    assert_eq!(s(m.get().subject), Some("été"));
    assert_eq!(m.get().encrypted, 0);
    let find = |cid: Option<&str>| {
        let c = cid.map(cstr);
        // SAFETY: a live message; NULL or a C string
        unsafe { mail_message_find_cid(m.0, c.as_ref().map_or(null(), |c| c.as_ptr())) }
    };
    let img = find(Some("img1"));
    assert!(!img.is_null());
    // SAFETY: a part of the message
    let img = unsafe { &*img };
    assert_eq!(s(img.content_type), Some("image/png"));
    assert_eq!(s(img.content_id), Some("img1"));
    // SAFETY: the part's bytes
    assert_eq!(unsafe { g_bytes_get_size(img.data.cast()) }, 4);
    assert!(find(Some("img2")).is_null());
    assert!(find(None).is_null());
    assert!(body(&m, false).is_null());
    assert_eq!(part_text(body(&m, true)).as_deref(), Some("<img src=\"cid:img1\">"));
    let att = Atts::of(&m);
    assert_eq!(att.len(), 1);
    let fwd = att.at(0);
    assert!(!fwd.message.is_null());
    // SAFETY: the forwarded message of the part
    assert_eq!(s(unsafe { (*fwd.message).subject }), Some("inner"));
    drop(att);
    drop(m);
    // Encrypted messages are flagged
    let m = parse("Content-Type: multipart/encrypted; boundary=e\n\n--e\n\nx\n--e--\n");
    assert!(m.get().encrypted != 0);
    drop(m);
    let m = parse("Content-Type: application/pkcs7-mime; smime-type=enveloped-data\n\nx");
    assert!(m.get().encrypted != 0);
    drop(m);
    // An empty part reads as empty text
    let m = parse("Content-Type: multipart/mixed; boundary=b\n\n--b\n\n--b--\n");
    // SAFETY: the children of the root
    let first = unsafe { ptr_item::<MailPart>(m.root().children.cast(), 0) };
    assert_eq!(part_text(first).as_deref(), Some(""));
    drop(m);
    // emlx: the byte count cuts the message
    let m = parse("12 \nSubject: a\n\nbody");
    assert_eq!(s(m.get().subject), Some("a"));
    assert_eq!(m.root().size, 0);
}

fn children_len(p: &MailPart) -> usize {
    // SAFETY: a live array of the part
    unsafe { ptr_len(p.children.cast()) }
}

fn mime_limits() {
    // Parts past MAX_PARTS (500, the root included) are dropped; the
    // last one kept runs to the end
    let mut t = String::from("Content-Type: multipart/mixed; boundary=f\n\n");
    for i in 0..520 {
        t += &format!("--f\n\npart {i}\n");
    }
    t += "--f--\n";
    let m = parse(&t);
    assert_eq!(children_len(m.root()), 500);
    drop(m);
    // Nesting past MAX_DEPTH (10): the deepest multipart is a leaf
    let mut t = String::new();
    for i in 0..14 {
        t += &format!("Content-Type: multipart/mixed; boundary=d{i}\n\n--d{i}\n");
    }
    t += "\nleaf\n";
    let m = parse(&t);
    let mut p = m.root();
    let mut depth = 0;
    while !p.children.is_null() && children_len(p) > 0 {
        // SAFETY: a child of a live part
        p = unsafe { ptr_item::<MailPart>(p.children.cast(), 0) };
        depth += 1;
    }
    assert_eq!(depth, 10);
    assert!(p.children.is_null());
    assert_eq!(s(p.content_type), Some("multipart/mixed"));
}

fn mime() {
    let text = "From: a@b\r\nTo: c@d\r\nSubject: hi\r\nContent-Type: multipart/mixed;\r\n boundary=\"XYZ\"\r\n\r\n\
                preamble\r\n--XYZ\r\nContent-Type: text/plain; charset=\"utf-8\"\r\nContent-Transfer-Encoding: base64\r\n\r\n\
                SGVsbG8gw6l0w6kh\r\n--XYZ\r\nContent-Type: application/octet-stream;\r\n name*0=\"long-\";\r\n name*1=\"name.bin\"\r\n\
                Content-Disposition: attachment\r\n\r\nraw bytes\r\n--XYZ--\r\nepilogue";
    let m = parse(text);
    assert_eq!(s(m.get().subject), Some("hi"));
    assert_eq!(s(m.root().content_type), Some("multipart/mixed"));
    assert_eq!(children_len(m.root()), 2);
    assert_eq!(part_text(body(&m, false)).as_deref(), Some("Hello été!"));
    let att = Atts::of(&m);
    assert_eq!(att.len(), 1);
    let p = att.at(0);
    assert_eq!(s(p.filename), Some("long-name.bin"));
    assert_eq!(p.size, 9);
    drop(att);
    // SAFETY: a live message; a C string
    assert_eq!(s(unsafe { mail_message_header(m.0, c"to".as_ptr()) }), Some("c@d"));
    drop(m);
    // No headers at all: a text body
    let m = parse("just text\n");
    assert!(m.get().subject.is_null());
    assert_eq!(part_text(body(&m, false)).as_deref(), Some("just text\n"));
    drop(m);
    // emlx: byte count line first
    let m = parse("26\nSubject: apple\n\nbody text\nplist garbage");
    assert_eq!(s(m.get().subject), Some("apple"));
    assert_eq!(part_text(body(&m, false)).as_deref(), Some("body text\n"));
    drop(m);
    // Truncated multipart: the last part runs to the end
    let m = parse("Content-Type: multipart/mixed; boundary=b\n\n--b\nContent-Type: text/plain\n\ncut here");
    assert_eq!(part_text(body(&m, false)).as_deref(), Some("cut here"));
    drop(m);
    // Parts larger than the limit are listed, not decoded
    let big = parse_n(b"Content-Type: image/png\n\n0123456789", 4);
    assert!(big.root().data.is_null());
    assert_eq!(big.root().size, 10);
}

fn to_utf8(data: &[u8], charset: &str) -> Option<String> {
    let c = cstr(charset);
    // SAFETY: the bytes and their length; a C string; the text handed over
    unsafe { owned(mail_to_utf8(data.as_ptr().cast(), data.len(), c.as_ptr())) }
}

fn charsets() {
    assert_eq!(to_utf8(b"\x80 \x93x\x94", "iso-8859-1").as_deref(), Some("€ “x”"));
    assert_eq!(to_utf8(b"caf\xc3\xa9", "UTF8").as_deref(), Some("café"));
    // Declared UTF-8 but not: Windows-1252
    assert_eq!(to_utf8(b"caf\xe9", "utf-8").as_deref(), Some("café"));
    assert_eq!(to_utf8(b"x", "no-such-charset").as_deref(), Some("x"));
}

fn mail_path(name: &str) -> String {
    Path::new("tests").join("fixtures").join("mail").join(name).to_str().unwrap().to_string()
}

fn build_file(path: &str, name: &str) -> (Doc, c_int) {
    let (p, n) = (cstr(path), cstr(name));
    let mut err: *mut GError = null_mut();
    let mut kind = FILE_KIND_TEXT;
    // SAFETY: C strings; outputs of ours; the document handed over
    let doc = Doc::from_raw(unsafe { preview_format_build_file(p.as_ptr(), n.as_ptr(), 1 << 20, 0, null_mut(), &mut kind, (&mut err as *mut *mut GError).cast()) });
    assert!(err.is_null(), "error building {name}");
    (doc, kind)
}

fn fixture(name: &str) -> Doc {
    let (doc, kind) = build_file(&mail_path(name), name);
    assert_eq!(kind, FILE_KIND_MAIL);
    doc
}

fn fixtures() {
    let doc = fixture("alternative.eml");
    let t = doc.text();
    assert_eq!(doc.get().format, PREVIEW_DOC_TEXT);
    assert!(t.starts_with("Réunion de lundi — agenda\n"));
    assert!(t.contains("Ann Müller <ann@example.org>"));
    assert!(t.contains("Bonjour à tous,"));
    assert!(!t.contains("<html>"));
    drop(doc);

    let doc = fixture("latin1.eml");
    assert!(doc.text().starts_with("Café ?\n"));
    assert!(doc.text().contains("Le café est prêt, ça vous dit"));
    assert!(doc.text().contains("qui continue sur la suivante."));
    drop(doc);

    let doc = fixture("windows-1252.eml");
    assert!(doc.text().contains("Total: 12 € “paid”"));
    drop(doc);

    let doc = fixture("html-inline.eml");
    let t = doc.text();
    assert_eq!(doc.get().format, PREVIEW_DOC_HTML);
    assert!(t.contains("<title>Weekly news</title>"));
    assert!(t.contains("<img src=\"data:image/png;base64,iVBORw0KGgo"));
    assert!(t.contains("https://tracker.example.com/pixel.gif")); // listed, never fetched
    assert!(t.contains("<li>résumé.pdf · application/pdf · 320 bytes</li>"));
    assert!(!t.contains("cid:"));
    drop(doc);

    let doc = fixture("forwarded.eml");
    let t = doc.text();
    assert!(t.contains("Forwarded message"));
    assert!(t.contains("Invoice 42"));
    assert!(t.contains("Amount due: 30 €."));
    drop(doc);

    let doc = fixture("encrypted.eml");
    assert!(doc.text().contains("Encrypted message"));
    assert!(doc.text().contains("Secret plans"));
    assert!(!doc.text().contains("PGP MESSAGE"));
}

fn detect(name: &str, head: &[u8]) -> c_int {
    let n = cstr(name);
    // SAFETY: a C string; the bytes and their length
    unsafe { file_kind_detect(n.as_ptr(), head.as_ptr(), head.len()) }
}

fn from_name(name: &str) -> c_int {
    let n = cstr(name);
    // SAFETY: a C string
    unsafe { file_kind_from_name(n.as_ptr()) }
}

fn detection() {
    let msg = "Received: from x\nFrom: a@b\nSubject: s\n\nbody";
    assert_eq!(detect("noext", msg.as_bytes()), FILE_KIND_MAIL);
    assert_eq!(detect("1234.emlx", &b"12\nFrom: a\nTo: b\n\n"[..18]), FILE_KIND_MAIL);
    assert_eq!(from_name("x.eml"), FILE_KIND_MAIL);
    // Not mail: one header-like line, a YAML document, a git patch
    let yaml = "name: x\nversion: 2\n";
    assert_ne!(detect("conf", yaml.as_bytes()), FILE_KIND_MAIL);
    let patch = "From 1234567 Mon Sep 17 00:00:00 2001\nFrom: a\nSubject: [PATCH] x\n\n";
    assert_eq!(detect("0001.patch", patch.as_bytes()), FILE_KIND_DIFF);
}

// --- mbox ---

fn mailbox_page(name: &str, page: u32) -> Doc {
    let path = mail_path(name);
    let size = std::fs::metadata(&path).expect("stat").len() as i64;
    let (p, n) = (cstr(&path), cstr(name));
    // SAFETY: plain data, the fields set below
    let mut input: PreviewInput = unsafe { std::mem::zeroed() };
    input.path = p.as_ptr();
    input.name = n.as_ptr();
    input.size = size;
    input.kind = FILE_KIND_MAIL;
    input.page = page;
    let mut err: *mut GError = null_mut();
    // SAFETY: an input of ours; an error slot; the document handed over
    let doc = Doc::from_raw(unsafe { preview_format_build(&input, null_mut(), (&mut err as *mut *mut GError).cast()) });
    assert!(err.is_null());
    doc
}

/// A mailbox scan, freed with it
struct Box_(*mut MailBox);

impl Drop for Box_ {
    fn drop(&mut self) {
        // SAFETY: a scan of ours, freed once
        unsafe { mail_box_free(self.0) };
    }
}

impl Box_ {
    fn scan(data: &[u8]) -> Box_ {
        // SAFETY: the bytes and their length
        Box_(unsafe { mail_box_scan(data.as_ptr().cast(), data.len()) })
    }
    fn get(&self) -> &MailBox {
        assert!(!self.0.is_null());
        // SAFETY: a live scan
        unsafe { &*self.0 }
    }
    fn len(&self) -> usize {
        // SAFETY: the scan's entries
        unsafe { ptr_len(self.get().entries.cast()) }
    }
    fn entry(&self, i: usize) -> &MailBoxEntry {
        assert!(i < self.len());
        // SAFETY: an entry of the scan
        unsafe { ptr_item::<MailBoxEntry>(self.get().entries.cast(), i) }
    }
    fn message(&self, i: u32, data: &[u8]) -> Msg {
        // SAFETY: a live scan and the bytes it read
        Msg(unsafe { mail_box_message(self.0, i, data.as_ptr().cast(), data.len(), 1 << 20) }.cast())
    }
}

fn mbox() {
    let data = std::fs::read("tests/fixtures/mail/Inbox").expect("Inbox");
    // SAFETY: the bytes and their length
    assert!(unsafe { mail_box_looks_like(data.as_ptr().cast(), data.len()) } != 0);
    assert_eq!(detect("Inbox", &data), FILE_KIND_MAIL);
    let bx = Box_::scan(&data);
    assert!(bx.get().complete != 0);
    assert_eq!(bx.len(), 3);
    let e = bx.entry(1);
    assert_eq!(s(e.subject), Some("Re: Lunch? ✓"));
    assert!(e.attachments != 0);
    // >From unquoted in the message
    let m = bx.message(0, &data);
    assert!(part_text(body(&m, false)).unwrap().contains("\nFrom the office, at noon."));
    drop(m);
    drop(bx);

    // mboxcl: an unquoted From line inside a Content-Length body
    let data = std::fs::read("tests/fixtures/mail/mboxcl.mbox").expect("mboxcl.mbox");
    let bx = Box_::scan(&data);
    assert_eq!(bx.len(), 2);
    assert_eq!(bx.entry(0).date, date("2 Nov 2026 08:00:00 +0000")); // from the From line
    let m = bx.message(0, &data);
    assert!(part_text(body(&m, false)).unwrap().contains("From here on, an unquoted line"));
    drop(m);
    drop(bx);

    // Truncated in a message: what is there is listed
    let data = std::fs::read("tests/fixtures/mail/truncated.mbox").expect("truncated.mbox");
    let bx = Box_::scan(&data);
    assert_eq!(bx.len(), 2);
    drop(bx);
    // SAFETY: the bytes and their length
    assert!(unsafe { mail_box_scan(c"not a mailbox".as_ptr(), 13) }.is_null());
}

fn mbox_large() {
    // Larger than MAIL_BOX_FULL_SCAN: the first and the last messages
    let mut t = String::new();
    let mut i = 0u32;
    while t.len() < MAIL_BOX_FULL_SCAN + 1024 * 1024 {
        t += &format!("From a@b Mon Nov  2 08:00:00 2026\nSubject: message {i}\n\n");
        i += 1;
        for _ in 0..40 {
            t += "padding padding padding padding padding\n";
        }
        t.push('\n');
    }
    let bx = Box_::scan(t.as_bytes());
    assert_eq!(bx.get().complete, 0);
    assert!(bx.get().head_count > 100);
    assert_eq!(s(bx.entry(0).subject), Some("message 0"));
    let want = format!("message {}", i - 1);
    assert_eq!(s(bx.entry(bx.len() - 1).subject), Some(want.as_str()));
    for k in 1..bx.len() {
        let (a, b) = (bx.entry(k - 1), bx.entry(k));
        assert!(a.offset + a.length <= b.offset);
    }
}

fn mbox_pages() {
    let doc = mailbox_page("Inbox", 0);
    assert_eq!(doc.get().pages, 3);
    assert!(doc.text().contains("Mailbox · 3 messages"));
    assert!(doc.text().contains("Re: Lunch? ✓"));
    drop(doc);
    let doc = mailbox_page("Inbox", 2);
    assert_eq!(doc.get().pages, 3);
    assert!(doc.text().contains("Message 2 of 3"));
    assert!(doc.text().contains("Yes! Menu attached."));
    assert!(doc.text().contains("menu.txt · text/plain"));
    drop(doc);
    // Past the end: the list
    let doc = mailbox_page("Inbox", 9);
    assert!(doc.text().contains("Mailbox · 3 messages"));
}

// --- Maildir and MH ---

fn dir_kind(path: &str) -> c_int {
    let p = cstr(path);
    // SAFETY: a C string
    unsafe { mail_dir_kind(p.as_ptr()) }
}

fn dir_preview(path: &str, name: &str, max: u32) -> Doc {
    let (p, n) = (cstr(path), cstr(name));
    // SAFETY: C strings; NULL cancellable; the document handed over
    Doc::from_raw(unsafe { mail_dir_preview(p.as_ptr(), n.as_ptr(), max, null_mut()) })
}

fn mail_dirs() {
    assert_eq!(dir_kind("tests/fixtures/mail/Maildir"), MAIL_DIR_MAILDIR);
    assert_eq!(dir_kind("tests/fixtures/mail/mh"), MAIL_DIR_MH);
    assert_eq!(dir_kind("tests/fixtures"), MAIL_DIR_NONE);
    assert!(dir_preview("tests/fixtures", "fixtures", 10).is_null());
    let doc = dir_preview("tests/fixtures/mail/Maildir", "Maildir", 10);
    let t = doc.text();
    assert!(t.contains("Maildir folder · 3 messages, 1 unread"));
    assert!(t.contains("Sent"));
    // Oldest first, newest last
    let (a, b, c) = (t.find("Read and replied"), t.find("Flagged, seen"), t.find("New one"));
    assert!(a.is_some() && b.is_some() && c.is_some() && a < b && b < c);
    assert!(t.contains("Renée"));
    assert!(t.contains("read, flagged"));
    assert!(t.contains("replied"));
    assert!(t.contains("unread"));
    drop(doc);
    // Only the newest messages
    let doc = dir_preview("tests/fixtures/mail/Maildir", "Maildir", 1);
    assert!(doc.text().contains("New one"));
    assert!(!doc.text().contains("Read and replied"));
    assert!(doc.text().contains("The newest 1 of 3 messages are shown."));
    drop(doc);
    let doc = dir_preview("tests/fixtures/mail/mh", "mh", 10);
    let t = doc.text();
    assert!(t.contains("MH folder · 2 messages, 1 unread"));
    // strstr(t, "First") < strstr(t, "Second"), NULL first
    assert!(t.find("First") < t.find("Second"));
    drop(doc);
    // Messages in cur/ have no extension: detected by content
    let (p, n) = (cstr("tests/fixtures/mail/Maildir/new/1793200000.M3P1.host"), cstr("1793200000.M3P1.host"));
    // SAFETY: C strings
    assert_eq!(unsafe { file_kind_of_path(p.as_ptr(), n.as_ptr()) }, FILE_KIND_MAIL);
}

// --- Outlook .msg ---

/// An OLE reader of bytes (or NULL), freed with it
struct Ole(*mut OleReader);

impl Drop for Ole {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: a reader of ours, freed once
            unsafe { ole_reader_free(self.0) };
        }
    }
}

fn ole_of(b: *mut GBytes, err: Option<&mut *mut GError>) -> Ole {
    // SAFETY: live bytes (the reader takes its own reference); NULL or an error slot
    Ole(unsafe { ole_reader_new_from_bytes(b.cast(), err.map_or(null_mut(), |e| (e as *mut *mut GError).cast())) })
}

fn msg_read(ole: &Ole, err: Option<&mut *mut GError>) -> Msg {
    // SAFETY: a live reader; NULL or an error slot
    Msg(unsafe { mail_msg_read(ole.0.cast(), 1 << 20, err.map_or(null_mut(), |e| (e as *mut *mut GError).cast())) })
}

fn view(m: &Msg, subtitle: &std::ffi::CStr) -> Doc {
    // SAFETY: a live message; a C string; the document handed over
    Doc::from_raw(unsafe { mail_view_message(m.0.cast(), subtitle.as_ptr()) })
}

fn msg_doc(bytes: *mut GBytes) -> Doc {
    let mut err = null_mut();
    let ole = ole_of(bytes, Some(&mut err));
    assert!(err.is_null());
    let m = msg_read(&ole, Some(&mut err));
    assert!(err.is_null());
    assert!(!m.0.is_null());
    view(&m, c"Outlook message")
}

fn clear(err: &mut *mut GError) {
    // SAFETY: an error slot of ours
    unsafe { g_clear_error(err) };
}

fn unref(b: *mut GBytes) {
    // SAFETY: our reference
    unsafe { g_bytes_unref(b) };
}

fn msg() {
    let b = msg_build(true, None);
    let mut err = null_mut();
    let ole = ole_of(b, Some(&mut err));
    assert!(err.is_null());
    let m = msg_read(&ole, Some(&mut err));
    assert!(err.is_null());
    let mm = m.get();
    assert_eq!(s(mm.subject), Some("Quarterly figures – Q3"));
    assert_eq!(s(mm.from), Some("Ann Müller <ann@example.org>"));
    assert_eq!(s(mm.to), Some("Bob; Carol"));
    assert_eq!(s(mm.cc), Some("Team"));
    assert_eq!(mm.date, 1793293320);
    assert_eq!(mm.encrypted, 0);
    drop(m);
    drop(ole);

    let doc = msg_doc(b);
    let t = doc.text();
    assert!(t.contains("The figures are attached."));
    assert!(t.contains("figures.csv"));
    assert!(!t.contains('\r'));
    drop(doc);
    unref(b);

    // No plain body: the RTF one, as HTML
    let b = msg_build(false, Some("{\\rtf1\\ansi\\pard Hello from {\\b RTF}\\par}"));
    let doc = msg_doc(b);
    assert_eq!(doc.get().format, PREVIEW_DOC_HTML);
    assert!(doc.text().contains("Hello from"));
    drop(doc);
    unref(b);

    // Not a message: no properties
    let mut ob = OleBuilder::new();
    ob.add("Other", b"x");
    let b = ob.finish();
    let ole = ole_of(b, None);
    assert!(!ole.0.is_null());
    assert!(msg_read(&ole, Some(&mut err)).0.is_null());
    assert!(!err.is_null());
    clear(&mut err);
    drop(ole);
    unref(b);

    // Encrypted S/MIME class
    let mut ob = OleBuilder::new();
    msg_add_string(&mut ob, "", 0x001A, "IPM.Note.SMIME");
    msg_add_string(&mut ob, "", 0x0037, "Secret");
    let b = ob.finish();
    let ole = ole_of(b, None);
    let m = msg_read(&ole, None);
    assert!(m.get().encrypted != 0);
    drop(m);
    drop(ole);
    unref(b);
}

fn decompress(data: &[u8]) -> *mut c_void {
    // SAFETY: the bytes and their length
    unsafe { mail_msg_decompress_rtf(data.as_ptr(), data.len()) }
}

fn msg_rtf() {
    // The compressed example of MS-OXRTFCP
    const LZFU: [u8; 49] = [
        0x2d, 0x00, 0x00, 0x00, 0x2b, 0x00, 0x00, 0x00, 0x4c, 0x5a, 0x46, 0x75, 0xf1, 0xc5, 0xc7, 0xa7, 0x03, 0x00, 0x0a, 0x00, 0x72, 0x63, 0x70, 0x67, 0x31,
        0x32, 0x35, 0x42, 0x32, 0x0a, 0xf3, 0x20, 0x68, 0x65, 0x6c, 0x09, 0x00, 0x20, 0x62, 0x77, 0x05, 0xb0, 0x6c, 0x64, 0x7d, 0x0a, 0x80, 0x0f, 0xa0,
    ];
    let r = decompress(&LZFU);
    assert!(!r.is_null());
    assert_eq!(bytes_of(r), b"{\\rtf1\\ansi\\ansicpg1252\\pard hello world}\r\n");
    unref(r.cast());
    // Truncated: what was decoded, never past the input
    for cut in 0..LZFU.len() {
        let r = decompress(&LZFU[..cut]);
        if !r.is_null() {
            assert!(bytes_of(r).len() <= 43);
            unref(r.cast());
        }
    }
    // Unknown method
    let mut bad = [0u8; 16];
    bad[..12].copy_from_slice(&[12, 0, 0, 0, 4, 0, 0, 0, b'X', b'X', b'X', b'X']);
    assert!(decompress(&bad).is_null());
}

/// Read a .msg from bytes, whatever comes out (no crash)
fn read_any(data: &[u8]) {
    // SAFETY: the bytes are copied
    let part = unsafe { g_bytes_new(data.as_ptr().cast(), data.len()) };
    let ole = ole_of(part, None);
    if !ole.0.is_null() {
        drop(msg_read(&ole, None));
    }
    drop(ole);
    unref(part);
}

fn msg_damaged() {
    let b = msg_build(true, None);
    let d = bytes_of(b.cast()).to_vec();
    let n = d.len();
    // Truncations and flipped bytes: no crash
    for cut in (0..n).step_by(97) {
        read_any(&d[..cut]);
    }
    let mut copy = d.clone();
    for i in (512..n).step_by(61) {
        let old = copy[i];
        copy[i] ^= 0xA5;
        read_any(&copy);
        copy[i] = old;
    }
    unref(b);

    // The fixture, through the preview
    let (doc, kind) = build_file(&mail_path("sample.msg"), "sample.msg");
    assert_eq!(kind, FILE_KIND_OLE);
    assert!(doc.text().contains("Quarterly figures"));
    assert!(doc.text().contains("Outlook message"));
}

// --- TNEF winmail.dat ---

fn tnef_read(d: &[u8], max_part: usize, err: Option<&mut *mut GError>) -> Msg {
    // SAFETY: the bytes and their length; NULL or an error slot
    Msg(unsafe { mail_tnef_read(d.as_ptr(), d.len(), max_part, err.map_or(null_mut(), |e| (e as *mut *mut GError).cast())) })
}

fn tnef() {
    let d = tnef_build();
    let n = d.len();
    // SAFETY: the bytes and their length
    assert!(unsafe { mail_tnef_looks_like(d.as_ptr(), n) } != 0);
    let mut err = null_mut();
    let m = tnef_read(&d, 1 << 20, Some(&mut err));
    assert!(err.is_null());
    assert_eq!(s(m.get().subject), Some("Café menu"));
    assert_eq!(s(m.get().from), Some("Chef Léon <leon@example.org>"));
    assert_eq!(m.get().date, 1793179800); // 2026-10-28 09:30
    let att = Atts::of(&m);
    assert_eq!(att.len(), 2);
    let (p0, p1) = (att.at(0), att.at(1));
    assert_eq!(s(p0.filename), Some("menu de la semaine.txt"));
    assert_eq!(s(p0.content_type), Some("text/plain"));
    assert_eq!(p0.size, 19);
    assert_eq!(s(p1.filename), Some("photo.png"));
    assert_eq!(s(p1.content_type), Some("image/png"));
    assert_eq!(p1.size, 300);
    drop(att);
    let doc = view(&m, c"TNEF");
    assert_eq!(doc.get().format, PREVIEW_DOC_HTML);
    assert!(doc.text().contains("soupe à l'oignon"));
    assert!(doc.text().contains("menu de la semaine.txt"));
    drop(doc);
    drop(m);

    // Attachments over the part limit: listed with their size
    let m = tnef_read(&d, 100, None);
    let att = Atts::of(&m);
    let p1 = att.at(1);
    assert!(p1.data.is_null());
    assert_eq!(p1.size, 300);
    drop(att);
    drop(m);

    // Truncated anywhere, bytes flipped: what was read, no crash
    for cut in (6..n).step_by(7) {
        let m = tnef_read(&d[..cut], 1 << 20, None);
        assert!(!m.0.is_null());
    }
    let mut copy = d.clone();
    for i in (6..n).step_by(5) {
        let old = copy[i];
        copy[i] ^= 0xFF;
        let m = tnef_read(&copy, 1 << 20, None);
        assert!(!m.0.is_null());
        copy[i] = old;
    }
    assert!(tnef_read(b"From: x\n\n", 100, Some(&mut err)).0.is_null());
    assert!(!err.is_null());
    clear(&mut err);

    // Detection: by content and by name; the fixture
    assert_eq!(detect("attachment.bin", &d[..n.min(64)]), FILE_KIND_MAIL);
    assert_eq!(from_name("WINMAIL.DAT"), FILE_KIND_MAIL);
    let doc = fixture("winmail.dat");
    assert!(doc.text().contains("Outlook TNEF"));
    assert!(doc.text().contains("photo.png"));
}

// --- Outlook and Outlook Express stores ---

fn put32(p: &mut [u8], v: u32) {
    p[..4].copy_from_slice(&v.to_le_bytes());
}

fn store_preview(h: &[u8], name: &str, file_size: i64) -> Option<OwnedDoc> {
    mail_store_preview(h, name.as_bytes(), file_size)
}

fn text_of(doc: &OwnedDoc) -> &str {
    utf8(doc.text()).unwrap()
}

fn stores() {
    // Fixtures: a Unicode PST, an Outlook Express folder
    let doc = fixture("archive.pst");
    let t = doc.text();
    assert!(t.contains("Outlook data file (PST) · Unicode"));
    assert!(t.contains("compressible (permutation)"));
    assert!(t.contains("(8192 bytes)"));
    assert!(!t.contains("truncated"));
    drop(doc);
    let doc = fixture("Inbox.dbx");
    assert!(doc.text().contains("Outlook Express mail folder (DBX)"));
    assert!(doc.text().contains("42"));
    drop(doc);

    // ANSI OST, truncated, no encryption
    let mut h = [0u8; MAIL_STORE_HEADER_BYTES];
    h[..4].copy_from_slice(b"!BDN");
    h[8..10].copy_from_slice(b"SO");
    h[10] = 14;
    put32(&mut h[168..], 1000000);
    let doc = store_preview(&h, "old.ost", 5000).unwrap();
    let t = text_of(&doc);
    assert!(t.contains("Outlook offline store (OST) · ANSI"));
    assert!(t.contains("Encryption"));
    assert!(t.contains("none"));
    assert!(t.contains("truncated"));
    drop(doc);
    // Short headers: what can be read, no crash
    for n in (0..600).step_by(13) {
        let doc = store_preview(&h[..n], "x.pst", -1);
        if n < 4 {
            assert!(doc.is_none());
        }
    }
    // A DBX count that cannot be a message count is not shown
    let mut d = [0u8; 0x100];
    d[..4].copy_from_slice(b"\xCF\xAD\x12\xFE");
    put32(&mut d[4..], 0x6F74FDC5);
    put32(&mut d[0xC4..], 0x7FFFFFFF);
    let doc = store_preview(&d, "x.dbx", 4096).unwrap();
    assert!(!text_of(&doc).contains("2147483647"));
    drop(doc);
    assert!(store_preview(b"From x", "x", 6).is_none());

    // Detection by content, then by name
    assert_eq!(detect("backup", &h[..64]), FILE_KIND_MAIL);
    assert_eq!(detect("folder", &d[..64]), FILE_KIND_MAIL);
    assert_eq!(from_name("Outlook.PST"), FILE_KIND_MAIL);
    assert_eq!(from_name("Inbox.dbx"), FILE_KIND_MAIL);
}
