//! Previews of mail messages (see src/mail/mail_view.h): a header card,
//! then the body (plain text with quoted lines and the signature dimmed, or
//! HTML with cid: images as data: URIs), attachments and forwarded
//! messages.

use crate::gettext::tr;
use crate::glib::{self, cstr, GPtrArray, Gboolean};
use crate::preview::preview_doc::{
    preview_doc_append, preview_doc_append_len, preview_doc_field, preview_doc_item, preview_doc_new, preview_doc_new_source,
    preview_doc_note, preview_doc_section, preview_doc_title, PreviewDoc,
};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;

const MAX_FORWARD_DEPTH: c_int = 3;
const MAX_BODY_CHARS: usize = 256 * 1024;
const STYLE_DIM: c_int = 2;
const DOC_HTML: c_int = 1;

/// MailPart (src/mail/mail_message.h, still C; shared with mail_msg)
#[repr(C)]
pub struct MailPart {
    pub content_type: *mut c_char,
    pub charset: *mut c_char,
    pub filename: *mut c_char,
    pub content_id: *mut c_char,
    pub attachment: Gboolean,
    pub size: usize,
    pub data: *mut c_void,
    pub children: *mut GPtrArray,
    pub message: *mut MailMessage,
}

/// MailMessage (src/mail/mail_message.h)
#[repr(C)]
pub struct MailMessage {
    pub from: *mut c_char,
    pub to: *mut c_char,
    pub cc: *mut c_char,
    pub subject: *mut c_char,
    pub date_raw: *mut c_char,
    pub date: i64,
    pub message_id: *mut c_char,
    pub encrypted: Gboolean,
    pub root: *mut MailPart,
    pub headers: *mut GPtrArray,
}

extern "C" {
    fn mail_message_body(msg: *const MailMessage, html: Gboolean) -> *const MailPart;
    fn mail_part_text(part: *const MailPart) -> *mut c_char;
    fn mail_message_attachments(msg: *const MailMessage) -> *mut GPtrArray;
    fn mail_message_find_cid(msg: *const MailMessage, cid: *const c_char) -> *const MailPart;
    fn g_date_time_format(datetime: *mut glib::GDateTime, format: *const c_char) -> *mut c_char;
    fn g_format_size(size: u64) -> *mut c_char;
    fn g_markup_escape_text(text: *const c_char, len: isize) -> *mut c_char;
    fn g_base64_encode(data: *const u8, len: usize) -> *mut c_char;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
}

/// # Safety
/// none: any time
#[no_mangle]
pub unsafe extern "C" fn mail_view_format_date(t: i64) -> *mut c_char {
    if t < 0 {
        return null_mut();
    }
    let dt = glib::g_date_time_new_from_unix_local(t);
    if dt.is_null() {
        return null_mut();
    }
    let s = g_date_time_format(dt, c"%Y-%m-%d %H:%M".as_ptr());
    glib::g_date_time_unref(dt);
    s
}

/// The text of a C string or "(null)", as printf writes it
unsafe fn or_null<'a>(p: *const c_char) -> &'a [u8] {
    cstr(p).unwrap_or(b"(null)")
}

unsafe fn attachment_label(p: &MailPart) -> Vec<u8> {
    let size = glib::take(g_format_size(p.size as u64)).unwrap_or_default();
    let unnamed = tr("(unnamed)");
    let name = if !p.filename.is_null() {
        or_null(p.filename)
    } else if let Some(subject) = p.message.as_ref().and_then(|m| cstr(m.subject)) {
        subject
    } else {
        unnamed.as_bytes()
    };
    [name, " · ".as_bytes(), or_null(p.content_type), " · ".as_bytes(), &size].concat()
}

unsafe fn field(doc: *mut PreviewDoc, label: &CStr, value: *const c_char) {
    preview_doc_field(doc, label.as_ptr(), value);
}

unsafe fn header_fields(doc: *mut PreviewDoc, msg: &MailMessage) {
    if !msg.from.is_null() {
        field(doc, &tr("From"), msg.from);
    }
    if !msg.to.is_null() {
        field(doc, &tr("To"), msg.to);
    }
    if !msg.cc.is_null() {
        field(doc, &tr("Cc"), msg.cc);
    }
    let date = mail_view_format_date(msg.date);
    if !date.is_null() {
        field(doc, &tr("Date"), date);
    } else if !msg.date_raw.is_null() {
        field(doc, &tr("Date"), msg.date_raw);
    }
    glib::g_free(date.cast());
}

unsafe fn newline(doc: *mut PreviewDoc) {
    preview_doc_append_len(doc, c"\n".as_ptr(), 1);
}

/// Plain text body: quoted lines and the signature dimmed
unsafe fn plain_body(doc: *mut PreviewDoc, text: &[u8]) {
    if text.is_empty() {
        return; // g_strsplit() gives no line
    }
    let mut signature = false;
    let mut total = 0;
    for line in text.split(|&c| c == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line == b"-- " || line == b"--" {
            signature = true;
        }
        let quoted = line.iter().find(|&&c| c != b' ') == Some(&b'>');
        let c = glib::cstring(line);
        if signature || quoted {
            preview_doc_append(doc, STYLE_DIM, c.as_ptr());
        } else {
            preview_doc_append_len(doc, c.as_ptr(), -1);
        }
        newline(doc);
        total += line.len() + 1;
        if total > MAX_BODY_CHARS {
            preview_doc_note(doc, tr("The message continues; the preview stops here.").as_ptr());
            break;
        }
    }
}

unsafe fn parts_of<'a>(parts: *mut GPtrArray) -> &'a [*mut MailPart] {
    glib::ptr_array_items(parts)
}

unsafe fn attachments_section(doc: *mut PreviewDoc, parts: &[*mut MailPart]) {
    if parts.is_empty() {
        return;
    }
    let title = if parts.len() == 1 { tr("Attachment") } else { tr("Attachments") };
    preview_doc_section(doc, title.as_ptr());
    for &p in parts {
        let label = glib::cstring(&attachment_label(&*p));
        preview_doc_item(doc, label.as_ptr());
    }
}

unsafe fn forwarded(doc: *mut PreviewDoc, parts: &[*mut MailPart], depth: c_int) {
    for &p in parts {
        if depth >= MAX_FORWARD_DEPTH {
            break;
        }
        let Some(m) = (*p).message.as_ref() else { continue };
        preview_doc_section(doc, tr("Forwarded message").as_ptr());
        if !m.subject.is_null() {
            field(doc, &tr("Subject"), m.subject);
        }
        text_message(doc, m, depth + 1);
    }
}

/// Header fields (a nested message also has its subject), body,
/// attachments, forwarded messages
unsafe fn text_message(doc: *mut PreviewDoc, msg: &MailMessage, depth: c_int) {
    header_fields(doc, msg);
    newline(doc);
    if msg.encrypted != 0 {
        preview_doc_note(doc, tr("Encrypted message: the body needs the recipient's key.").as_ptr());
        return;
    }
    let plain = mail_message_body(msg, 0);
    let html = mail_message_body(msg, 1);
    let mut text = glib::take(mail_part_text(plain));
    if text.is_none() && !html.is_null() {
        // A nested HTML-only message: its text without the tags
        let h = glib::take(mail_part_text(html)).unwrap_or_default();
        let mut s = Vec::new();
        let mut tag = false;
        for &c in glib::until_nul(&h) {
            if c == b'<' {
                tag = true;
            } else if c == b'>' {
                tag = false;
            } else if !tag {
                s.push(c);
            }
        }
        text = Some(s);
    }
    if let Some(t) = text {
        plain_body(doc, glib::until_nul(&t));
    }
    let parts = mail_message_attachments(msg);
    attachments_section(doc, parts_of(parts));
    forwarded(doc, parts_of(parts), depth);
    glib::g_ptr_array_unref(parts);
}

// --- HTML bodies ---

fn escaped(s: &[u8]) -> Vec<u8> {
    let c = glib::cstring(s);
    // SAFETY: a C string; the result is a new string
    unsafe { glib::take(g_markup_escape_text(c.as_ptr(), -1)) }.unwrap_or_default()
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The body's inner HTML, cid: images replaced by data: URIs
unsafe fn html_inner(msg: &MailMessage, html: &[u8]) -> Vec<u8> {
    let mut start = 0;
    if let Some(body) = find(html, b"<body").or_else(|| find(html, b"<BODY")) {
        if let Some(gt) = html[body..].iter().position(|&c| c == b'>') {
            start = body + gt + 1;
        }
    }
    let mut copy = &html[start..];
    if let Some(close) = find(copy, b"</body>").or_else(|| find(copy, b"</BODY>")) {
        copy = &copy[..close];
    }
    let mut out = Vec::new();
    let mut p = 0;
    while let Some(hit) = find(&copy[p..], b"cid:").map(|i| p + i) {
        out.extend_from_slice(&copy[p..hit]);
        let mut e = hit + 4;
        while e < copy.len() && !matches!(copy[e], b'"' | b'\'' | b' ' | b'>' | b')') {
            e += 1;
        }
        let cid = glib::cstring(&copy[hit + 4..e]);
        let part = mail_message_find_cid(msg, cid.as_ptr()).as_ref();
        match part {
            Some(part) if !part.data.is_null() && cstr(part.content_type).unwrap_or_default().starts_with(b"image/") => {
                let mut n = 0;
                let d = g_bytes_get_data(part.data, &mut n).cast::<u8>();
                let b64 = glib::take(g_base64_encode(d, n)).unwrap_or_default();
                out.extend_from_slice(&[b"data:", or_null(part.content_type), b";base64,", &b64].concat());
            }
            _ => out.extend_from_slice(&copy[hit..e]),
        }
        p = e;
    }
    out.extend_from_slice(&copy[p..]);
    out
}

unsafe fn html_message(msg: &MailMessage, html: *const MailPart, subtitle: *const c_char) -> *mut PreviewDoc {
    let mut out = b"<html><head><title>".to_vec();
    let no_subject = tr("(no subject)");
    out.extend(escaped(cstr(msg.subject).unwrap_or(no_subject.as_bytes())));
    out.extend_from_slice(b"</title>");
    if let Some(from) = cstr(msg.from) {
        out.extend_from_slice(b"<meta name=\"author\" content=\"");
        out.extend(escaped(from));
        out.extend_from_slice(b"\">");
    }
    if let Some(sub) = cstr(subtitle) {
        out.extend_from_slice(b"<meta name=\"description\" content=\"");
        out.extend(escaped(sub));
        out.extend_from_slice(b"\">");
    }
    out.extend_from_slice(b"</head><body>\n<p>");
    let date = glib::take(mail_view_format_date(msg.date));
    let labels = [tr("From"), tr("To"), tr("Cc"), tr("Date")];
    let values = [cstr(msg.from), cstr(msg.to), cstr(msg.cc), date.as_deref().or(cstr(msg.date_raw))];
    for (label, value) in labels.iter().zip(values) {
        let Some(value) = value else { continue };
        out.extend_from_slice(&[b"<b>", label.as_bytes(), b":</b> "].concat());
        out.extend(escaped(value));
        out.extend_from_slice(b"<br>\n");
    }
    out.extend_from_slice(b"</p>\n<hr>\n");
    let text = glib::take(mail_part_text(html)).unwrap_or_default();
    let mut inner = html_inner(msg, glib::until_nul(&text));
    let inner_len = glib::until_nul(&inner).len();
    inner.truncate(inner_len.min(MAX_BODY_CHARS * 4));
    out.extend(inner);
    let parts = mail_message_attachments(msg);
    let items = parts_of(parts);
    if !items.is_empty() {
        out.extend_from_slice(&[b"\n<hr>\n<p><b>", tr("Attachments").as_bytes(), b"</b></p>\n<ul>\n"].concat());
        for &p in items {
            out.extend_from_slice(b"<li>");
            out.extend(escaped(&attachment_label(&*p)));
            out.extend_from_slice(b"</li>\n");
        }
        out.extend_from_slice(b"</ul>\n");
    }
    glib::g_ptr_array_unref(parts);
    out.extend_from_slice(b"</body></html>");
    preview_doc_new_source(DOC_HTML, glib::strdup(&out))
}

/// # Safety
/// `msg` is a MailMessage; `subtitle` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn mail_view_message(msg: *const c_void, subtitle: *const c_char) -> *mut PreviewDoc {
    let msg = &*msg.cast::<MailMessage>();
    let plain = mail_message_body(msg, 0);
    let html = mail_message_body(msg, 1);
    if plain.is_null() && !html.is_null() && msg.encrypted == 0 {
        return html_message(msg, html, subtitle);
    }
    let doc = preview_doc_new();
    (*doc).monospace = 1; // aligned header fields, plain text as mail clients show it
    let no_subject = tr("(no subject)");
    let title = match cstr(msg.subject) {
        Some(s) if !s.is_empty() => msg.subject.cast_const(),
        _ => no_subject.as_ptr(),
    };
    preview_doc_title(doc, title, subtitle);
    text_message(doc, msg, 0);
    doc
}
