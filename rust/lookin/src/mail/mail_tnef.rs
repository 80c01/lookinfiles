//! TNEF winmail.dat (see src/mail/mail_tnef.h): the attributes and MAPI
//! property blocks of a Transport Neutral Encapsulation Format stream read
//! into a MailMessage, like an Outlook .msg.

use super::mail_msg::{mail_msg_guess_type, mail_msg_message_new, mail_msg_part_new, mail_msg_rtf_part, utf16le};
use super::mail_view::{MailMessage, MailPart};
use crate::gettext::tr;
use crate::glib::{self, GDateTime};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};

const MAIL_TNEF_SIGNATURE: u32 = 0x223E_9F78;

// Attribute levels and ids (low 16 bits of the attribute)
const LVL_MESSAGE: u8 = 1;
const LVL_ATTACHMENT: u8 = 2;

const ATT_FROM: u16 = 0x8000;
const ATT_SUBJECT: u16 = 0x8004;
const ATT_DATE_SENT: u16 = 0x8005;
const ATT_MESSAGE_CLASS: u16 = 0x8008;
const ATT_BODY: u16 = 0x800C;
const ATT_ATTACH_DATA: u16 = 0x800F;
const ATT_ATTACH_TITLE: u16 = 0x8010;
const ATT_ATTACH_RENDDATA: u16 = 0x9002;
const ATT_MAPI_PROPS: u16 = 0x9003;
const ATT_ATTACHMENT: u16 = 0x9005;
const ATT_OEM_CODEPAGE: u16 = 0x9007;

// MAPI property types
const PT_OBJECT: u16 = 0x000D;
const PT_STRING8: u16 = 0x001E;
const PT_UNICODE: u16 = 0x001F;
const PT_SYSTIME: u16 = 0x0040;
const PT_BINARY: u16 = 0x0102;
const MV_FLAG: u16 = 0x1000;

const MAX_PROPS: u32 = 10000;
const G_IO_ERROR_INVALID_DATA: c_int = 35;

extern "C" {
    fn mail_to_utf8(data: *const c_char, len: usize, charset: *const c_char) -> *mut c_char;
    fn g_bytes_new(data: *const c_void, size: usize) -> *mut c_void;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_io_error_quark() -> u32;
    fn g_date_time_new_utc(year: c_int, month: c_int, day: c_int, hour: c_int, minute: c_int, seconds: f64) -> *mut GDateTime;
}

fn u16_at(p: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([p[i], p[i + 1]])
}

fn u32_at(p: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]])
}

fn looks_like(data: &[u8]) -> bool {
    data.len() >= 6 && u32_at(data, 0) == MAIL_TNEF_SIGNATURE
}

/// # Safety
/// `data` is NULL or holds len bytes
#[no_mangle]
pub unsafe extern "C" fn mail_tnef_looks_like(data: *const u8, len: usize) -> glib::Gboolean {
    (!data.is_null() && looks_like(std::slice::from_raw_parts(data, len))) as glib::Gboolean
}

// --- MAPI property blocks ---

#[derive(Clone, Copy)]
struct Prop<'a> {
    id: u16,
    kind: u16, // without MV_FLAG
    value: &'a [u8],
}

fn fixed_size(kind: u16) -> usize {
    match kind {
        0x0002 | 0x0003 | 0x0004 | 0x000A | 0x000B | 0x0001 => 4,
        0x0005 | 0x0006 | 0x0007 | 0x0014 | PT_SYSTIME => 8,
        0x0048 => 16,
        _ => 0,
    }
}

fn is_variable(kind: u16) -> bool {
    matches!(kind, PT_STRING8 | PT_UNICODE | PT_BINARY | PT_OBJECT)
}

fn round4(n: usize) -> usize {
    (n + 3) & !3
}

/// The properties of a block; stops at the first damaged one
fn parse_props(d: &[u8]) -> Vec<Prop<'_>> {
    let n = d.len();
    let mut props = Vec::new();
    if n < 4 {
        return props;
    }
    let count = u32_at(d, 0);
    let mut p = 4;
    let mut i = 0;
    while i < count && i < MAX_PROPS {
        i += 1;
        if p + 4 > n {
            break;
        }
        let (kind, id) = (u16_at(d, p), u16_at(d, p + 2));
        p += 4;
        if id >= 0x8000 {
            // Named property: GUID, then a number or a name
            if p + 20 > n {
                break;
            }
            let name_kind = u32_at(d, p + 16);
            p += 20;
            if name_kind == 0 {
                p += 4;
            } else {
                if p + 4 > n {
                    break;
                }
                let name_len = u32_at(d, p) as usize;
                p += 4;
                if name_len > n - p.min(n) {
                    break;
                }
                p += round4(name_len);
            }
            if p > n {
                break;
            }
        }
        let multi = kind & MV_FLAG != 0;
        let base = kind & !MV_FLAG;
        let variable = is_variable(base);
        let fixed = fixed_size(base);
        if !variable && fixed == 0 {
            break; // unknown type: the rest cannot be found
        }
        let mut values = 1;
        if multi || variable {
            if p + 4 > n {
                break;
            }
            values = u32_at(d, p);
            p += 4;
        }
        let mut first: Option<&[u8]> = None;
        let mut ok = true;
        let mut v = 0;
        while v < values {
            if variable {
                if p + 4 > n {
                    ok = false;
                    break;
                }
                let vlen = u32_at(d, p) as usize;
                p += 4;
                if vlen > n - p {
                    ok = false;
                    break;
                }
                if v == 0 {
                    first = Some(&d[p..p + vlen]);
                }
                p = (p + round4(vlen)).min(n);
            } else {
                if fixed > n - p {
                    ok = false;
                    break;
                }
                if v == 0 {
                    first = Some(&d[p..p + fixed]);
                }
                p += fixed;
            }
            v += 1;
        }
        if !ok {
            break;
        }
        if let (Some(value), false) = (first, multi) {
            props.push(Prop { id, kind: base, value });
        }
    }
    props
}

fn find_prop<'a>(props: &[Prop<'a>], id: u16) -> Option<Prop<'a>> {
    props.iter().find(|p| p.id == id).copied()
}

/// An 8-bit string in the message code page, as C reads it (up to a NUL)
fn string8(d: &[u8], charset: &[u8]) -> Vec<u8> {
    let mut n = d.len();
    while n > 0 && d[n - 1] == 0 {
        n -= 1;
    }
    let cs = glib::cstring(charset);
    // SAFETY: d holds n bytes; mail_to_utf8 returns a new string
    unsafe { glib::take(mail_to_utf8(d.as_ptr().cast(), n, cs.as_ptr())) }.map(|s| glib::until_nul(&s).to_vec()).unwrap_or_default()
}

/// A string property (Unicode or 8-bit); None when absent or blank
fn prop_string(props: &[Prop], id: u16, charset: &[u8]) -> Option<Vec<u8>> {
    let p = find_prop(props, id)?;
    let s = match p.kind {
        PT_UNICODE => utf16le(p.value),
        PT_STRING8 => Some(string8(p.value, charset)),
        _ => None,
    };
    s.map(|v| glib::strip(&v).to_vec()).filter(|v| !v.is_empty())
}

fn filetime(d: &[u8]) -> i64 {
    let ft = u32_at(d, 0) as u64 | (u32_at(d, 4) as u64) << 32;
    if ft != 0 {
        (ft / 10_000_000) as i64 - 11_644_473_600
    } else {
        -1
    }
}

// --- Attributes ---

#[derive(Default)]
struct Attachment<'a> {
    title: Option<Vec<u8>>,     // attAttachTitle (8.3 name)
    long_name: Option<Vec<u8>>, // PR_ATTACH_LONG_FILENAME
    mime: Option<Vec<u8>>,      // PR_ATTACH_MIME_TAG
    data: Option<&'a [u8]>,
}

/// attDateSent: year, month, day, hour, minute, second, weekday
fn dtr_time(d: &[u8]) -> i64 {
    if d.len() < 12 {
        return -1;
    }
    let f = |i| u16_at(d, i) as c_int;
    // SAFETY: plain GLib calls; the date is freed here
    unsafe {
        let dt = g_date_time_new_utc(f(0), f(2), f(4), f(6), f(8), f(10) as f64);
        if dt.is_null() {
            return -1;
        }
        let t = glib::g_date_time_to_unix(dt);
        glib::g_date_time_unref(dt);
        t
    }
}

/// attFrom: a TRP (id, sizes) then the display name and the address
fn trp_sender(d: &[u8], charset: &[u8]) -> Option<Vec<u8>> {
    let n = d.len();
    if n < 8 {
        return None;
    }
    let (name_len, addr_len) = (u16_at(d, 4) as usize, u16_at(d, 6) as usize);
    if 8 + name_len > n {
        return None;
    }
    let name = string8(&d[8..8 + name_len], charset);
    let a = 8 + round4(name_len);
    let mut addr = if a + addr_len <= n && addr_len > 0 { Some(string8(&d[a..a + addr_len], charset)) } else { None };
    if let Some(s) = addr.as_mut().filter(|s| s.starts_with(b"SMTP:")) {
        s.drain(..5);
    }
    Some(match addr {
        Some(addr) if addr.contains(&b'@') && !name.is_empty() && name != addr => [&name[..], b" <", &addr, b">"].concat(),
        _ if !name.is_empty() => name,
        addr => return addr,
    })
}

fn set_field<T>(field: &mut Option<T>, value: Option<T>) {
    if value.is_some() {
        *field = value;
    }
}

/// A message field set when the value is there
unsafe fn set_c(field: &mut *mut c_char, value: Option<Vec<u8>>) {
    if let Some(v) = value {
        glib::g_free((*field).cast());
        *field = glib::strdup(&v);
    }
}

unsafe fn add_part(msg: *mut MailMessage, part: *mut MailPart) {
    glib::g_ptr_array_add((*(*msg).root).children, part.cast());
}

fn bytes_of(v: &[u8]) -> *mut c_void {
    // SAFETY: v holds v.len() bytes, copied
    unsafe { g_bytes_new(v.as_ptr().cast(), v.len()) }
}

/// # Safety
/// `data` is NULL or holds len bytes; `error` NULL or a GError location
#[no_mangle]
pub unsafe extern "C" fn mail_tnef_read(data: *const u8, len: usize, max_part: usize, error: *mut *mut c_void) -> *mut MailMessage {
    if mail_tnef_looks_like(data, len) == 0 {
        g_set_error_literal(error, g_io_error_quark(), G_IO_ERROR_INVALID_DATA, tr("not a TNEF stream").as_ptr());
        return null_mut();
    }
    let data = std::slice::from_raw_parts(data, len);
    let mut charset: Vec<u8> = b"windows-1252".to_vec();
    let (mut subject, mut from, mut klass, mut body) = (None, None, None, None);
    let mut date = -1;
    let mut message_props: Option<Vec<Prop>> = None;
    let mut attachments: Vec<Attachment> = Vec::new();
    let mut p = 6;
    while p + 9 <= len {
        let level = data[p];
        let attr = u32_at(data, p + 1);
        let size = u32_at(data, p + 5) as usize;
        p += 9;
        if size > len - p {
            break; // truncated
        }
        let d = &data[p..p + size];
        p += size;
        p += 2.min(len - p); // checksum
        let id = (attr & 0xFFFF) as u16;
        if level == LVL_MESSAGE {
            match id {
                ATT_OEM_CODEPAGE => {
                    if size >= 4 && u32_at(d, 0) != 0 {
                        let cp = u32_at(d, 0);
                        charset = if cp == 65001 { b"utf-8".to_vec() } else { format!("cp{cp}").into_bytes() };
                    }
                }
                ATT_SUBJECT => subject = Some(string8(d, &charset)),
                ATT_FROM => set_field(&mut from, trp_sender(d, &charset)),
                ATT_DATE_SENT => date = dtr_time(d),
                ATT_MESSAGE_CLASS => klass = Some(string8(d, &charset)),
                ATT_BODY => body = Some(string8(d, &charset)),
                ATT_MAPI_PROPS => message_props = Some(parse_props(d)),
                _ => {}
            }
        } else if level == LVL_ATTACHMENT {
            if id == ATT_ATTACH_RENDDATA || attachments.is_empty() {
                attachments.push(Attachment::default());
            }
            let a = attachments.last_mut().expect("an attachment was just added");
            if id == ATT_ATTACH_TITLE {
                a.title = Some(string8(d, &charset));
            } else if id == ATT_ATTACH_DATA {
                a.data = Some(d);
            } else if id == ATT_ATTACHMENT {
                let props = parse_props(d);
                set_field(&mut a.long_name, prop_string(&props, 0x3707, &charset));
                if a.long_name.is_none() {
                    set_field(&mut a.long_name, prop_string(&props, 0x3001, &charset));
                }
                set_field(&mut a.mime, prop_string(&props, 0x370E, &charset));
                if let Some(bin) = find_prop(&props, 0x3701).filter(|b| a.data.is_none() && b.kind == PT_BINARY) {
                    a.data = Some(bin.value);
                }
            }
        }
    }

    let msg = mail_msg_message_new(null());
    let m = &mut *msg;
    let props: &[Prop] = message_props.as_deref().unwrap_or_default();
    // The MAPI properties are more complete than the attributes
    set_c(&mut m.subject, prop_string(props, 0x0037, &charset).or(subject));
    let sender = prop_string(props, 0x0C1A, &charset);
    let mut email = prop_string(props, 0x5D01, &charset);
    if email.is_none() {
        email = prop_string(props, 0x0C1F, &charset);
    }
    if email.as_ref().is_some_and(|e| !e.contains(&b'@')) {
        email = None;
    }
    let mapi_from = match (sender, email) {
        (Some(s), Some(e)) => Some([&s[..], b" <", &e, b">"].concat()),
        (Some(s), None) => Some(s),
        (None, e) => e,
    };
    set_c(&mut m.from, mapi_from.or(from));
    set_c(&mut m.to, prop_string(props, 0x0E04, &charset));
    set_c(&mut m.cc, prop_string(props, 0x0E03, &charset));
    if let Some(t) = find_prop(props, 0x0039).filter(|t| t.kind == PT_SYSTIME) {
        date = filetime(t.value);
    }
    m.date = date;
    set_field(&mut klass, prop_string(props, 0x001A, &charset));
    m.encrypted = klass.as_ref().is_some_and(|k| k.starts_with(b"IPM.Note.SMIME") && !k.windows(6).any(|w| w == b"Signed")) as c_int;

    // Body: plain text, else HTML, else compressed RTF
    let text = prop_string(props, 0x1000, &charset).or(body);
    let html = find_prop(props, 0x1013);
    let rtf = find_prop(props, 0x1009);
    if let Some(text) = text {
        add_part(msg, mail_msg_part_new(c"text/plain".as_ptr(), c"utf-8".as_ptr(), bytes_of(&text)));
    } else if let Some(h) = html.filter(|h| h.kind == PT_BINARY) {
        add_part(msg, mail_msg_part_new(c"text/html".as_ptr(), null(), bytes_of(h.value)));
    } else if let Some(h) = html.filter(|h| h.kind == PT_UNICODE) {
        if let Some(h) = utf16le(h.value) {
            add_part(msg, mail_msg_part_new(c"text/html".as_ptr(), c"utf-8".as_ptr(), bytes_of(&h)));
        }
    } else if let Some(r) = rtf.filter(|r| r.kind == PT_BINARY) {
        let part = mail_msg_rtf_part(r.value.as_ptr(), r.value.len());
        if !part.is_null() {
            add_part(msg, part);
        }
    }

    for a in &attachments {
        let name = a.long_name.as_ref().or(a.title.as_ref());
        let size = a.data.map_or(0, |d| d.len());
        let bytes = match a.data {
            Some(d) if d.len() <= max_part => bytes_of(d),
            _ => null_mut(),
        };
        let mime = a.mime.as_deref().map(glib::cstring);
        let part = &mut *mail_msg_part_new(mime.as_ref().map_or(null(), |c| c.as_ptr()), null(), bytes);
        if part.content_type.is_null() {
            let n = glib::cstring(name.map_or(&b"file"[..], |n| &n[..]));
            part.content_type = mail_msg_guess_type(n.as_ptr());
        }
        part.filename = match name {
            Some(n) => glib::strdup(n),
            None => glib::strdup(tr("(attachment)").as_bytes()),
        };
        part.attachment = 1;
        part.size = size;
        add_part(msg, part);
    }
    msg
}
