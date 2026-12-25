//! Outlook messages (.msg, see mail/mail_msg.rs): the MAPI property
//! streams of an OLE2 compound file read into a MailMessage; the compressed
//! RTF (LZFu) decoder; helpers shared with mail_tnef.

#![forbid(unsafe_code)]

use super::mail_view::{MailMessage, MailPart};
use crate::core::parse_error::ParseError;
use crate::gettext::tr;
use crate::glib;
use crate::mail::mail_message::{mail_message_parse, mail_to_utf8};
use crate::office::ole_reader::OleReader;

const PROP_MAX: usize = 4 * 1024 * 1024;

const PT_STRING8: u16 = 0x001E;
const PT_UNICODE: u16 = 0x001F;
const PT_BINARY: u16 = 0x0102;
const PT_SYSTIME: u32 = 0x0040;

use crate::office::ole_reader::OLE_ENTRY_STORAGE;

fn u32_at(p: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]])
}

// --- Compressed RTF ---

const RTF_PREBUF: &[u8] =
    b"{\\rtf1\\ansi\\mac\\deff0\\deftab720{\\fonttbl;}{\\f0\\fnil \\froman \\fswiss \\fmodern \\fscript \
\\fdecor MS Sans SerifSymbolArialTimes New RomanCourier{\\colortbl\\red0\\green0\\blue0\r\n\\par \
\\pard\\plain\\f0\\fs20\\b\\i\\u\\tab\\tx";

fn decompress(data: &[u8]) -> Option<Vec<u8>> {
    let len = data.len();
    if len < 16 {
        return None;
    }
    let (comp_size, raw_size, kind) = (u32_at(data, 0), u32_at(data, 4) as usize, u32_at(data, 8));
    if kind == 0x414C454D {
        // "MELA": stored
        let n = raw_size.min(len - 16);
        return Some(data[16..16 + n].to_vec());
    }
    if kind != 0x75465A4C || raw_size > 64 * 1024 * 1024 {
        return None;
    }
    let end = len.min(comp_size as usize + 4);
    let mut dict = [0u8; 4096];
    dict[..RTF_PREBUF.len()].copy_from_slice(RTF_PREBUF);
    let mut write = RTF_PREBUF.len();
    let mut out = Vec::with_capacity(raw_size);
    let mut p = 16;
    while p < end && out.len() < raw_size {
        let control = data[p];
        p += 1;
        let mut bit = 0;
        while bit < 8 && p < end && out.len() < raw_size {
            if control & (1 << bit) != 0 {
                if p + 2 > end {
                    break;
                }
                let r = ((data[p] as usize) << 8) | data[p + 1] as usize;
                p += 2;
                let (offset, length) = (r >> 4, (r & 0xF) + 2);
                if offset == write {
                    // End marker
                    p = end;
                    break;
                }
                let mut i = 0;
                while i < length && out.len() < raw_size {
                    let c = dict[(offset + i) % 4096];
                    out.push(c);
                    dict[write] = c;
                    write = (write + 1) % 4096;
                    i += 1;
                }
            } else {
                let c = data[p];
                p += 1;
                out.push(c);
                dict[write] = c;
                write = (write + 1) % 4096;
            }
            bit += 1;
        }
    }
    Some(out)
}

/// The RTF of a compressed RTF stream (LZFu or stored); None when it is
/// not one
pub fn mail_msg_decompress_rtf(data: &[u8]) -> Option<Vec<u8>> {
    decompress(data)
}

// --- Properties ---

/// A property stream of a storage (prefix: "" or "__attach_version1.0_#00000000/")
fn prop(ole: &mut OleReader, prefix: &[u8], id: u16, kind: u16) -> Option<Vec<u8>> {
    let path = [prefix, format!("__substg1.0_{id:04X}{kind:04X}").as_bytes()].concat();
    ole.read(&path, PROP_MAX).ok()
}

/// UTF-16LE to UTF-8, trailing NUL units cut; None when invalid
pub(crate) fn utf16le(d: &[u8]) -> Option<Vec<u8>> {
    let mut units: Vec<u16> = d.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    while units.last() == Some(&0) {
        units.pop();
    }
    glib::utf16_to_utf8(&units)
}

/// A string property, Unicode first, then 8-bit (Windows-1252)
fn prop_string(ole: &mut OleReader, prefix: &[u8], id: u16) -> Option<Vec<u8>> {
    let s = match prop(ole, prefix, id, PT_UNICODE) {
        Some(b) => utf16le(&b),
        None => prop(ole, prefix, id, PT_STRING8).map(|b| {
            let mut n = b.len();
            while n > 0 && b[n - 1] == 0 {
                n -= 1;
            }
            mail_to_utf8(&b[..n], None)
        }),
    };
    s.map(|v| glib::strip(&v).to_vec()).filter(|v| !v.is_empty())
}

/// A PT_SYSTIME of the fixed property table, as Unix time; None when absent
fn prop_time(ole: &mut OleReader, prefix: &[u8], id: u32, header: usize) -> Option<i64> {
    let Ok(d) = ole.read(&[prefix, b"__properties_version1.0"].concat(), PROP_MAX) else { return None };
    let mut t = None;
    let mut p = header;
    while p + 16 <= d.len() {
        let tag = u32_at(&d, p);
        if tag & 0xFFFF == PT_SYSTIME && tag >> 16 == id {
            let ft = u32_at(&d, p + 8) as u64 | ((u32_at(&d, p + 12) as u64) << 32);
            if ft != 0 {
                t = Some((ft / 10_000_000) as i64 - 11_644_473_600);
            }
            break;
        }
        p += 16;
    }
    t
}

/// A part of a type and charset holding data (None: not read)
pub fn mail_msg_part_new(kind: Option<&[u8]>, charset: Option<&[u8]>, data: Option<Vec<u8>>) -> MailPart {
    MailPart {
        content_type: kind.map(|k| glib::until_nul(k).to_vec()).unwrap_or_default(),
        charset: charset.map(|c| glib::until_nul(c).to_vec()),
        size: data.as_ref().map_or(0, Vec::len),
        data,
        ..MailPart::default()
    }
}

/// A message of a header block (up to a NUL byte; None: no headers) whose
/// root is an empty multipart/mixed, for the caller's parts
pub fn mail_msg_message_new(headers: Option<&[u8]>) -> MailMessage {
    let mut msg = mail_message_parse(glib::until_nul(headers.unwrap_or_default()), 0);
    // The parsed header block has a text body: replaced by the caller's parts
    msg.root = mail_msg_part_new(Some(b"multipart/mixed"), None, None);
    msg.root.children = Some(Vec::new());
    msg
}

/// The text/html part of a compressed RTF stream, None when it cannot be read
pub fn mail_msg_rtf_part(data: &[u8]) -> Option<MailPart> {
    let raw = decompress(data)?;
    let html = crate::office::rtf::rtf_to_html(&raw, 256 * 1024).ok()?;
    // Read as the C string it was
    Some(mail_msg_part_new(Some(b"text/html"), Some(b"utf-8"), Some(glib::until_nul(&html).to_vec())))
}

/// The MIME type of a file name ("application/octet-stream" when unknown)
pub fn mail_msg_guess_type(name: &[u8]) -> Vec<u8> {
    let path = glib::path_from_bytes(glib::until_nul(name));
    let (ct, _) = gtk4::gio::content_type_guess(Some(path), None::<&[u8]>);
    match gtk4::gio::content_type_get_mime_type(&ct) {
        Some(mime) => mime.as_bytes().to_vec(),
        None => b"application/octet-stream".to_vec(),
    }
}

fn add_part(msg: &mut MailMessage, part: MailPart) {
    msg.root.children.get_or_insert_with(Vec::new).push(part);
}

fn replace(field: &mut Option<Vec<u8>>, value: Option<Vec<u8>>) {
    if let Some(v) = value {
        *field = Some(glib::until_nul(&v).to_vec());
    }
}

/// The message of an Outlook .msg compound file, or why it cannot be read
pub fn mail_msg_read(ole: &mut OleReader, max_part: usize) -> Result<MailMessage, ParseError> {
    let subject = prop_string(ole, b"", 0x0037);
    let klass = prop_string(ole, b"", 0x001A);
    let body = prop(ole, b"", 0x1000, PT_UNICODE).or_else(|| prop(ole, b"", 0x1000, PT_STRING8));
    if subject.is_none() && klass.is_none() && body.is_none() {
        return Err(tr("no message properties").into());
    }
    // The transport headers, when the message came by SMTP: a whole header block
    let headers = prop_string(ole, b"", 0x007D);
    let mut msg = mail_msg_message_new(headers.as_deref());
    let m = &mut msg;
    replace(&mut m.subject, subject);
    let sender = prop_string(ole, b"", 0x0C1A);
    let mut email = prop_string(ole, b"", 0x5D01);
    if email.is_none() {
        email = prop_string(ole, b"", 0x0C1F);
    }
    if email.as_ref().is_some_and(|e| !e.contains(&b'@')) {
        email = None; // Exchange DN
    }
    let from = match (&sender, &email) {
        (Some(s), Some(e)) => Some([&s[..], b" <", e, b">"].concat()),
        (Some(s), None) => Some(s.clone()),
        (None, Some(e)) => Some(e.clone()),
        (None, None) => None,
    };
    replace(&mut m.from, from);
    replace(&mut m.to, prop_string(ole, b"", 0x0E04));
    replace(&mut m.cc, prop_string(ole, b"", 0x0E03));
    if let Some(t) = prop_time(ole, b"", 0x0039, 32).or_else(|| prop_time(ole, b"", 0x0E06, 32)) {
        m.date = Some(t);
    }
    m.encrypted =
        klass.as_ref().is_some_and(|k| k.starts_with(b"IPM.Note.SMIME") && !k.windows(6).any(|w| w == b"Signed"));

    // Body: plain text, else HTML, else the compressed RTF
    if let Some(body) = body {
        if ole.has(b"__substg1.0_1000001F") {
            // UTF-16 to UTF-8
            let text = utf16le(&body).unwrap_or_default();
            add_part(m, mail_msg_part_new(Some(b"text/plain"), Some(b"utf-8"), Some(text)));
        } else {
            add_part(m, mail_msg_part_new(Some(b"text/plain"), Some(b"windows-1252"), Some(body)));
        }
    } else {
        let html = prop(ole, b"", 0x1013, PT_BINARY).or_else(|| prop(ole, b"", 0x1013, PT_UNICODE));
        let rtf = if html.is_none() { prop(ole, b"", 0x1009, PT_BINARY) } else { None };
        if let Some(html) = html {
            add_part(m, mail_msg_part_new(Some(b"text/html"), None, Some(html)));
        } else if let Some(part) = rtf.and_then(|r| mail_msg_rtf_part(&r)) {
            add_part(m, part);
        }
    }

    // Attachments
    for i in 0..ole.n_entries() {
        let Some(info) = ole.info(i).filter(|info| info.depth == 0 && info.type_ == OLE_ENTRY_STORAGE) else {
            continue;
        };
        let entry_name = info.name.to_bytes().to_vec();
        if !entry_name.starts_with(b"__attach_version1.0_#") {
            continue;
        }
        let prefix = [&entry_name[..], b"/"].concat();
        let name = prop_string(ole, &prefix, 0x3707)
            .or_else(|| prop_string(ole, &prefix, 0x3704))
            .or_else(|| prop_string(ole, &prefix, 0x3001));
        let mime = prop_string(ole, &prefix, 0x370E);
        let idx = ole.index_of(&[&prefix[..], b"__substg1.0_37010102"].concat());
        let size = idx.and_then(|i| ole.info(i)).map_or(0, |di| di.size);
        let data = match idx {
            Some(i) if size <= max_part as u64 => ole.read_entry(i, max_part).ok(),
            _ => None,
        };
        let read = data.is_some();
        let mut part = mail_msg_part_new(mime.as_deref(), None, data);
        if mime.is_none() {
            part.content_type = mail_msg_guess_type(name.as_deref().unwrap_or(b"file"));
        }
        part.filename = Some(match &name {
            Some(n) => glib::until_nul(n).to_vec(),
            None => tr("(attachment)").into_bytes(),
        });
        part.attachment = true;
        if !read {
            part.size = size as usize;
        }
        add_part(m, part);
    }
    Ok(msg)
}
