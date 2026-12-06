//! Outlook messages (.msg, see src/mail/mail_msg.h): the MAPI property
//! streams of an OLE2 compound file read into a MailMessage; the compressed
//! RTF (LZFu) decoder; helpers shared with mail_tnef.

use super::mail_view::{MailMessage, MailPart};
use crate::gettext::tr;
use crate::glib::{self, cstr};
use crate::office::ole_reader::{self as ole_r, OleEntryInfo, OleReader};
use std::ffi::{c_char, c_int, c_long, c_void, CStr};
use std::ptr::{null, null_mut};

const PROP_MAX: usize = 4 * 1024 * 1024;

const PT_STRING8: u16 = 0x001E;
const PT_UNICODE: u16 = 0x001F;
const PT_BINARY: u16 = 0x0102;
const PT_SYSTIME: u32 = 0x0040;

const OLE_ENTRY_STORAGE: c_int = 1;
const G_IO_ERROR_INVALID_DATA: c_int = 35;

extern "C" {
    // MailMessage* as c_void, as the other modules declare them
    fn mail_message_parse(data: *const c_char, len: usize, max_part: usize) -> *mut c_void;
    fn mail_message_free(msg: *mut c_void);
    fn mail_to_utf8(data: *const c_char, len: usize, charset: *const c_char) -> *mut c_char;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_get_size(bytes: *mut c_void) -> usize;
    fn g_bytes_new(data: *const c_void, size: usize) -> *mut c_void;
    fn g_bytes_ref(bytes: *mut c_void) -> *mut c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_io_error_quark() -> u32;
    fn g_content_type_guess(filename: *const c_char, data: *const u8, data_size: usize, result_uncertain: *mut c_int) -> *mut c_char;
    fn g_content_type_get_mime_type(content_type: *const c_char) -> *mut c_char;
}

fn u32_at(p: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]])
}

// --- Compressed RTF ---

const RTF_PREBUF: &[u8] = b"{\\rtf1\\ansi\\mac\\deff0\\deftab720{\\fonttbl;}{\\f0\\fnil \\froman \\fswiss \\fmodern \\fscript \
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
                let r = (data[p] as usize) << 8 | data[p + 1] as usize;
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

fn bytes_of(v: &[u8]) -> *mut c_void {
    // SAFETY: v holds v.len() bytes, copied
    unsafe { g_bytes_new(v.as_ptr().cast(), v.len()) }
}

/// # Safety
/// `data` is NULL or holds len bytes
#[no_mangle]
pub unsafe extern "C" fn mail_msg_decompress_rtf(data: *const u8, len: usize) -> *mut c_void {
    if data.is_null() {
        return null_mut();
    }
    decompress(std::slice::from_raw_parts(data, len)).map_or(null_mut(), |v| bytes_of(&v))
}

// --- Properties ---

/// A property stream of a storage (prefix: "" or "__attach_version1.0_#00000000/")
unsafe fn prop(ole: *mut OleReader, prefix: &[u8], id: u16, kind: u16) -> *mut c_void {
    let path = glib::cstring(&[prefix, format!("__substg1.0_{id:04X}{kind:04X}").as_bytes()].concat());
    ole_r::ole_reader_read(ole, path.as_ptr(), PROP_MAX, null_mut())
}

unsafe fn bytes_data<'a>(b: *mut c_void) -> (*const u8, &'a [u8]) {
    let mut n = 0;
    let d = g_bytes_get_data(b, &mut n).cast::<u8>();
    (d, if d.is_null() || n == 0 { &[] } else { std::slice::from_raw_parts(d, n) })
}

/// UTF-16LE to UTF-8, trailing NUL units cut; None when invalid
pub(crate) fn utf16le(d: &[u8]) -> Option<Vec<u8>> {
    let mut units: Vec<u16> = d.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    while units.last() == Some(&0) {
        units.pop();
    }
    // SAFETY: units holds units.len() values; the result is a new string
    unsafe { glib::take(glib::g_utf16_to_utf8(units.as_ptr(), units.len() as c_long, null_mut(), null_mut(), null_mut())) }
        .map(|s| glib::until_nul(&s).to_vec())
}

/// A string property, Unicode first, then 8-bit (Windows-1252)
unsafe fn prop_string(ole: *mut OleReader, prefix: &[u8], id: u16) -> Option<Vec<u8>> {
    let mut s = None;
    let b = prop(ole, prefix, id, PT_UNICODE);
    if !b.is_null() {
        s = utf16le(bytes_data(b).1);
        g_bytes_unref(b);
    } else {
        let b = prop(ole, prefix, id, PT_STRING8);
        if !b.is_null() {
            let (d, slice) = bytes_data(b);
            let mut n = slice.len();
            while n > 0 && slice[n - 1] == 0 {
                n -= 1;
            }
            s = glib::take(mail_to_utf8(d.cast(), n, null())).map(|v| glib::until_nul(&v).to_vec());
            g_bytes_unref(b);
        }
    }
    s.map(|v| glib::strip(&v).to_vec()).filter(|v| !v.is_empty())
}

/// A PT_SYSTIME of the fixed property table, as Unix time; -1 when absent
unsafe fn prop_time(ole: *mut OleReader, prefix: &[u8], id: u32, header: usize) -> i64 {
    let path = glib::cstring(&[prefix, b"__properties_version1.0"].concat());
    let b = ole_r::ole_reader_read(ole, path.as_ptr(), PROP_MAX, null_mut());
    if b.is_null() {
        return -1;
    }
    let d = bytes_data(b).1;
    let mut t = -1;
    let mut p = header;
    while p + 16 <= d.len() {
        let tag = u32_at(d, p);
        if tag & 0xFFFF == PT_SYSTIME && tag >> 16 == id {
            let ft = u32_at(d, p + 8) as u64 | (u32_at(d, p + 12) as u64) << 32;
            if ft != 0 {
                t = (ft / 10_000_000) as i64 - 11_644_473_600;
            }
            break;
        }
        p += 16;
    }
    g_bytes_unref(b);
    t
}

/// # Safety
/// `kind` and `charset` are NULL or C strings; takes `data`
#[no_mangle]
pub unsafe extern "C" fn mail_msg_part_new(kind: *const c_char, charset: *const c_char, data: *mut c_void) -> *mut MailPart {
    let p = glib::g_malloc0(std::mem::size_of::<MailPart>()).cast::<MailPart>();
    (*p).content_type = cstr(kind).map_or(null_mut(), glib::strdup);
    (*p).charset = cstr(charset).map_or(null_mut(), glib::strdup);
    (*p).data = data;
    (*p).size = if data.is_null() { 0 } else { g_bytes_get_size(data) };
    p
}

/// MailPart free for parts built here: mail_message_free() frees the tree
unsafe extern "C" fn part_free_shallow(p: *mut c_void) {
    let part = p.cast::<MailPart>();
    let Some(r) = part.as_ref() else { return };
    for s in [r.content_type, r.charset, r.filename, r.content_id] {
        glib::g_free(s.cast());
    }
    if !r.data.is_null() {
        g_bytes_unref(r.data);
    }
    if !r.children.is_null() {
        glib::g_ptr_array_unref(r.children);
    }
    mail_message_free(r.message.cast());
    glib::g_free(part.cast());
}

/// headers: a NUL-terminated header block, as C passes it, or NULL
unsafe fn message_new(headers: *const c_char) -> *mut MailMessage {
    let h = if headers.is_null() { c"".as_ptr() } else { headers };
    let msg = mail_message_parse(h, CStr::from_ptr(h).to_bytes().len(), 0).cast::<MailMessage>();
    // The parsed header block has a text body: replaced by the caller's parts
    part_free_shallow((*msg).root.cast());
    let root = mail_msg_part_new(c"multipart/mixed".as_ptr(), null(), null_mut());
    (*root).children = glib::g_ptr_array_new_with_free_func(Some(part_free_shallow));
    (*msg).root = root;
    msg
}

/// # Safety
/// `headers` is NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn mail_msg_message_new(headers: *const c_char) -> *mut MailMessage {
    message_new(headers)
}

/// # Safety
/// `data` is NULL or holds len bytes
#[no_mangle]
pub unsafe extern "C" fn mail_msg_rtf_part(data: *const u8, len: usize) -> *mut MailPart {
    let raw = mail_msg_decompress_rtf(data, len);
    if raw.is_null() {
        return null_mut();
    }
    let mut rn = 0;
    let r = g_bytes_get_data(raw, &mut rn);
    let h = crate::office::rtf::rtf_to_html(r.cast(), rn, 256 * 1024, null_mut());
    g_bytes_unref(raw);
    if h.is_null() {
        return null_mut();
    }
    let n = CStr::from_ptr(h).to_bytes().len();
    mail_msg_part_new(c"text/html".as_ptr(), c"utf-8".as_ptr(), glib::g_bytes_new_take(h.cast(), n))
}

/// # Safety
/// `name` is a C string
#[no_mangle]
pub unsafe extern "C" fn mail_msg_guess_type(name: *const c_char) -> *mut c_char {
    let mut uncertain = 0;
    let ct = g_content_type_guess(name, null(), 0, &mut uncertain);
    let mime = if ct.is_null() { null_mut() } else { g_content_type_get_mime_type(ct) };
    glib::g_free(ct.cast());
    if mime.is_null() {
        glib::strdup(b"application/octet-stream")
    } else {
        mime
    }
}

unsafe fn add_part(msg: *mut MailMessage, part: *mut MailPart) {
    glib::g_ptr_array_add((*(*msg).root).children, part.cast());
}

unsafe fn replace(field: &mut *mut c_char, value: Option<Vec<u8>>) {
    if let Some(v) = value {
        glib::g_free((*field).cast());
        *field = glib::strdup(&v);
    }
}

/// # Safety
/// `ole` is an OleReader; `error` NULL or a GError location
#[no_mangle]
pub unsafe extern "C" fn mail_msg_read(ole: *mut c_void, max_part: usize, error: *mut *mut c_void) -> *mut MailMessage {
    let ole = ole.cast::<OleReader>();
    let subject = prop_string(ole, b"", 0x0037);
    let klass = prop_string(ole, b"", 0x001A);
    let mut body = prop(ole, b"", 0x1000, PT_UNICODE);
    if body.is_null() {
        body = prop(ole, b"", 0x1000, PT_STRING8);
    }
    if subject.is_none() && klass.is_none() && body.is_null() {
        g_set_error_literal(error, g_io_error_quark(), G_IO_ERROR_INVALID_DATA, tr("no message properties").as_ptr());
        return null_mut();
    }
    // The transport headers, when the message came by SMTP: a whole header block
    let headers = prop_string(ole, b"", 0x007D).map(|h| glib::cstring(&h));
    let msg = message_new(headers.as_ref().map_or(null(), |h| h.as_ptr()));
    let m = &mut *msg;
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
    let mut t = prop_time(ole, b"", 0x0039, 32);
    if t < 0 {
        t = prop_time(ole, b"", 0x0E06, 32);
    }
    if t >= 0 {
        m.date = t;
    }
    m.encrypted = klass.as_ref().is_some_and(|k| k.starts_with(b"IPM.Note.SMIME") && !k.windows(6).any(|w| w == b"Signed")) as c_int;

    // Body: plain text, else HTML, else the compressed RTF
    if !body.is_null() {
        if ole_r::ole_reader_has(ole, c"__substg1.0_1000001F".as_ptr()) != 0 {
            // UTF-16 to UTF-8
            let text = match utf16le(bytes_data(body).1) {
                Some(s) => bytes_of(&s),
                None => g_bytes_new(c"".as_ptr().cast(), 0),
            };
            add_part(msg, mail_msg_part_new(c"text/plain".as_ptr(), c"utf-8".as_ptr(), text));
        } else {
            add_part(msg, mail_msg_part_new(c"text/plain".as_ptr(), c"windows-1252".as_ptr(), g_bytes_ref(body)));
        }
        g_bytes_unref(body);
    } else {
        let mut html = prop(ole, b"", 0x1013, PT_BINARY);
        if html.is_null() {
            html = prop(ole, b"", 0x1013, PT_UNICODE);
        }
        let rtf = if html.is_null() { prop(ole, b"", 0x1009, PT_BINARY) } else { null_mut() };
        if !html.is_null() {
            add_part(msg, mail_msg_part_new(c"text/html".as_ptr(), null(), html));
        } else if !rtf.is_null() {
            let mut n = 0;
            let d = g_bytes_get_data(rtf, &mut n);
            let part = mail_msg_rtf_part(d.cast(), n);
            if !part.is_null() {
                add_part(msg, part);
            }
            g_bytes_unref(rtf);
        }
    }

    // Attachments
    for i in 0..ole_r::ole_reader_get_n_entries(ole) {
        let mut info: OleEntryInfo = std::mem::zeroed();
        if ole_r::ole_reader_get_info(ole, i, &mut info) == 0 || info.depth != 0 || info.type_ != OLE_ENTRY_STORAGE {
            continue;
        }
        let Some(entry_name) = cstr(info.name).filter(|n| n.starts_with(b"__attach_version1.0_#")) else { continue };
        let prefix = [entry_name, b"/"].concat();
        let name = prop_string(ole, &prefix, 0x3707).or_else(|| prop_string(ole, &prefix, 0x3704)).or_else(|| prop_string(ole, &prefix, 0x3001));
        let mime = prop_string(ole, &prefix, 0x370E);
        let data_path = glib::cstring(&[&prefix[..], b"__substg1.0_37010102"].concat());
        let idx = ole_r::ole_reader_find(ole, data_path.as_ptr());
        let mut di: OleEntryInfo = std::mem::zeroed();
        if idx >= 0 {
            ole_r::ole_reader_get_info(ole, idx as u32, &mut di);
        }
        let data = if idx >= 0 && di.size <= max_part as u64 { ole_r::ole_reader_read_entry(ole, idx as u32, max_part, null_mut()) } else { null_mut() };
        let mime_c = mime.as_deref().map(glib::cstring);
        let part = mail_msg_part_new(mime_c.as_ref().map_or(null(), |c| c.as_ptr()), null(), data);
        if (*part).content_type.is_null() {
            let n = glib::cstring(name.as_deref().unwrap_or(b"file"));
            (*part).content_type = mail_msg_guess_type(n.as_ptr());
        }
        (*part).filename = match &name {
            Some(n) => glib::strdup(n),
            None => glib::strdup(tr("(attachment)").as_bytes()),
        };
        (*part).attachment = 1;
        if data.is_null() {
            (*part).size = di.size as usize;
        }
        add_part(msg, part);
    }
    msg
}
