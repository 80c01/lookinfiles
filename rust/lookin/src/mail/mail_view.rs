//! Previews of mail messages (see mail/mail_view.rs): a header card,
//! then the body (plain text with quoted lines and the signature dimmed, or
//! HTML with cid: images as data: URIs), attachments and forwarded
//! messages.

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::glib;
use crate::preview::preview_doc::DocFormat;
use crate::preview::preview_doc::PreviewStyle;
use crate::preview::preview_doc::{DocWriter, OwnedDoc};

/// MAIL_VIEW_MAX_PART: the largest part read from a message
pub const MAIL_VIEW_MAX_PART: usize = 8 * 1024 * 1024;
const MAX_FORWARD_DEPTH: i32 = 3;
const MAX_BODY_CHARS: usize = 256 * 1024;

/// A part of a message (mail/mail_message.rs; built by mail_msg and
/// mail_tnef too)
#[derive(Debug, Default)]
pub struct MailPart {
    /// "text/plain", lower case
    pub content_type: Vec<u8>,
    pub charset: Option<Vec<u8>>,
    pub filename: Option<Vec<u8>>,
    pub content_id: Option<Vec<u8>>,
    pub attachment: bool,
    /// Of the decoded data (estimated when it was not read)
    pub size: usize,
    /// Decoded; None when larger than the part limit
    pub data: Option<Vec<u8>>,
    /// The parts of a multipart one (Some, maybe empty)
    pub children: Option<Vec<MailPart>>,
    /// A message/rfc822 one parsed
    pub message: Option<Box<MailMessage>>,
}

/// A message: decoded headers and the MIME tree
#[derive(Debug, Default)]
pub struct MailMessage {
    pub from: Option<Vec<u8>>,
    pub to: Option<Vec<u8>>,
    pub cc: Option<Vec<u8>>,
    pub subject: Option<Vec<u8>>,
    pub date_raw: Option<Vec<u8>>,
    /// Unix time, None when unknown
    pub date: Option<i64>,
    pub message_id: Option<Vec<u8>>,
    pub encrypted: bool,
    pub root: MailPart,
    /// The header lines ("Name: value", folded lines joined)
    pub headers: Vec<Vec<u8>>,
}

/// A date as "2026-11-02 08:00" in local time; None when unknown
pub fn mail_view_format_date(t: Option<i64>) -> Option<Vec<u8>> {
    glib::format_local_time(t?, "%Y-%m-%d %H:%M")
}

impl MailPart {
    fn attachment_label(&self) -> Vec<u8> {
        let size = glib::format_size(self.size as u64);
        let unnamed = tr("(unnamed)");
        let name = if let Some(f) = &self.filename {
            glib::until_nul(f)
        } else if let Some(subject) = self.message.as_ref().and_then(|m| m.subject.as_deref()) {
            glib::until_nul(subject)
        } else {
            unnamed.as_bytes()
        };
        [name, " · ".as_bytes(), glib::until_nul(&self.content_type), " · ".as_bytes(), &size].concat()
    }
}

fn header_fields(doc: &mut DocWriter, msg: &MailMessage) {
    if let Some(from) = &msg.from {
        doc.field(tr("From").as_bytes(), from);
    }
    if let Some(to) = &msg.to {
        doc.field(tr("To").as_bytes(), to);
    }
    if let Some(cc) = &msg.cc {
        doc.field(tr("Cc").as_bytes(), cc);
    }
    if let Some(date) = mail_view_format_date(msg.date) {
        doc.field(tr("Date").as_bytes(), &date);
    } else if let Some(raw) = &msg.date_raw {
        doc.field(tr("Date").as_bytes(), raw);
    }
}

/// Plain text body: quoted lines and the signature dimmed
fn plain_body(doc: &mut DocWriter, text: &[u8]) {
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
        if signature || quoted {
            doc.append_styled(PreviewStyle::Dim, line);
        } else {
            doc.append(glib::until_nul(line));
        }
        doc.append(b"\n");
        total += line.len() + 1;
        if total > MAX_BODY_CHARS {
            doc.note(tr("The message continues; the preview stops here.").as_bytes());
            break;
        }
    }
}

fn attachments_section(doc: &mut DocWriter, parts: &[&MailPart]) {
    if parts.is_empty() {
        return;
    }
    let title = if parts.len() == 1 { tr("Attachment") } else { tr("Attachments") };
    doc.section(title.as_bytes());
    for p in parts {
        doc.item(&p.attachment_label());
    }
}

fn forwarded(doc: &mut DocWriter, parts: &[&MailPart], depth: i32) {
    for p in parts {
        if depth >= MAX_FORWARD_DEPTH {
            break;
        }
        let Some(m) = &p.message else { continue };
        doc.section(tr("Forwarded message").as_bytes());
        if let Some(subject) = &m.subject {
            doc.field(tr("Subject").as_bytes(), subject);
        }
        text_message(doc, m, depth + 1);
    }
}

/// Header fields (a nested message also has its subject), body,
/// attachments, forwarded messages
fn text_message(doc: &mut DocWriter, msg: &MailMessage, depth: i32) {
    header_fields(doc, msg);
    doc.append(b"\n");
    if msg.encrypted {
        doc.note(tr("Encrypted message: the body needs the recipient's key.").as_bytes());
        return;
    }
    let plain = msg.body(false);
    let html = msg.body(true);
    let mut text = plain.and_then(MailPart::text);
    if let (None, Some(html)) = (&text, html) {
        // A nested HTML-only message: its text without the tags
        let h = html.text().unwrap_or_default();
        let mut s = Vec::new();
        let mut tag = false;
        for &c in &h {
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
        plain_body(doc, &t);
    }
    let parts = msg.attachments();
    attachments_section(doc, &parts);
    forwarded(doc, &parts, depth);
}

// --- HTML bodies ---

fn escaped(s: &[u8]) -> Vec<u8> {
    glib::markup_escape(glib::until_nul(s))
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

impl MailMessage {
    /// The body's inner HTML, cid: images replaced by data: URIs
    fn html_inner(&self, html: &[u8]) -> Vec<u8> {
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
            let cid = glib::until_nul(&copy[hit + 4..e]);
            match self.find_cid(cid) {
                Some(part) if part.data.is_some() && glib::until_nul(&part.content_type).starts_with(b"image/") => {
                    let data = part.data.as_deref().unwrap_or_default();
                    let b64 = glib::base64_encode(data);
                    out.extend_from_slice(&[b"data:", glib::until_nul(&part.content_type), b";base64,", &b64].concat());
                }
                _ => out.extend_from_slice(&copy[hit..e]),
            }
            p = e;
        }
        out.extend_from_slice(&copy[p..]);
        out
    }

    fn html_message(&self, html: &MailPart, subtitle: Option<&[u8]>) -> OwnedDoc {
        let mut out = b"<html><head><title>".to_vec();
        let no_subject = tr("(no subject)");
        out.extend(escaped(self.subject.as_deref().unwrap_or(no_subject.as_bytes())));
        out.extend_from_slice(b"</title>");
        if let Some(from) = &self.from {
            out.extend_from_slice(b"<meta name=\"author\" content=\"");
            out.extend(escaped(from));
            out.extend_from_slice(b"\">");
        }
        if let Some(sub) = subtitle {
            out.extend_from_slice(b"<meta name=\"description\" content=\"");
            out.extend(escaped(sub));
            out.extend_from_slice(b"\">");
        }
        out.extend_from_slice(b"</head><body>\n<p>");
        let date = mail_view_format_date(self.date);
        let labels = [tr("From"), tr("To"), tr("Cc"), tr("Date")];
        let values = [
            self.from.as_deref(),
            self.to.as_deref(),
            self.cc.as_deref(),
            date.as_deref().or(self.date_raw.as_deref()),
        ];
        for (label, value) in labels.iter().zip(values) {
            let Some(value) = value else { continue };
            out.extend_from_slice(&[b"<b>", label.as_bytes(), b":</b> "].concat());
            out.extend(escaped(value));
            out.extend_from_slice(b"<br>\n");
        }
        out.extend_from_slice(b"</p>\n<hr>\n");
        let text = html.text().unwrap_or_default();
        let mut inner = self.html_inner(&text);
        let inner_len = glib::until_nul(&inner).len();
        inner.truncate(inner_len.min(MAX_BODY_CHARS * 4));
        out.extend(inner);
        let parts = self.attachments();
        if !parts.is_empty() {
            out.extend_from_slice(&[b"\n<hr>\n<p><b>", tr("Attachments").as_bytes(), b"</b></p>\n<ul>\n"].concat());
            for p in &parts {
                out.extend_from_slice(b"<li>");
                out.extend(escaped(&p.attachment_label()));
                out.extend_from_slice(b"</li>\n");
            }
            out.extend_from_slice(b"</ul>\n");
        }
        out.extend_from_slice(b"</body></html>");
        OwnedDoc::new_source(DocFormat::Html, &out)
    }

    /// The preview of a message, under its subject, subtitle below
    pub fn show(&self, subtitle: Option<&[u8]>) -> OwnedDoc {
        let plain = self.body(false);
        let html = self.body(true);
        if let (None, Some(html), false) = (plain, html, self.encrypted) {
            return self.html_message(html, subtitle);
        }
        let mut doc = OwnedDoc::new();
        let mut w = doc.writer();
        w.set_monospace(); // aligned header fields, plain text as mail clients show it
        let no_subject = tr("(no subject)");
        let title = match self.subject.as_deref() {
            Some(s) if !glib::until_nul(s).is_empty() => s,
            _ => no_subject.as_bytes(),
        };
        w.title(title, subtitle);
        text_message(&mut w, self, 0);
        drop(w);
        doc
    }
}
