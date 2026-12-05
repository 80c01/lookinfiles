//! Document properties of OLE2 compound files (see src/office/ole_props.h):
//! the SummaryInformation and DocumentSummaryInformation property sets,
//! with their code page; the summary card of the old Office previews.

use crate::gettext::{ntr, tr};
use crate::glib::{self, cstr, Gboolean};
use crate::preview::preview_doc::{preview_doc_field, PreviewDoc};
use std::ffi::{c_char, c_int, c_long, c_void, CStr, CString};
use std::ptr::null_mut;

const PROPS_MAX_BYTES: usize = 1024 * 1024;

const FMTID_SUMMARY: [u8; 16] = [0xE0, 0x85, 0x9F, 0xF2, 0xF9, 0x4F, 0x68, 0x10, 0xAB, 0x91, 0x08, 0x00, 0x2B, 0x27, 0xB3, 0xD9];
const FMTID_DOC_SUMMARY: [u8; 16] = [0x02, 0xD5, 0xCD, 0xD5, 0x9C, 0x2E, 0x1B, 0x10, 0x93, 0x97, 0x08, 0x00, 0x2B, 0x2C, 0xF9, 0xAE];

// Variant types
const VT_I2: u32 = 2;
const VT_I4: u32 = 3;
const VT_LPSTR: u32 = 30;
const VT_LPWSTR: u32 = 31;
const VT_FILETIME: u32 = 64;

/// OleProperties
#[repr(C)]
pub struct OleProperties {
    pub title: *mut c_char,
    pub subject: *mut c_char,
    pub author: *mut c_char,
    pub keywords: *mut c_char,
    pub comments: *mut c_char,
    pub last_author: *mut c_char,
    pub revision: *mut c_char,
    pub app_name: *mut c_char,
    pub category: *mut c_char,
    pub manager: *mut c_char,
    pub company: *mut c_char,
    pub created: i64,
    pub modified: i64,
    pub pages: c_int,
    pub words: c_int,
    pub chars: c_int,
    pub slides: c_int,
    pub notes: c_int,
    pub password: Gboolean,
}

extern "C" {
    fn g_convert(s: *const c_char, len: isize, to: *const c_char, from: *const c_char, read: *mut usize, written: *mut usize, error: *mut *mut c_void) -> *mut c_char;
    fn g_utf16_to_utf8(s: *const u16, len: c_long, read: *mut c_long, written: *mut c_long, error: *mut *mut c_void) -> *mut c_char;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_date_time_format(datetime: *mut glib::GDateTime, format: *const c_char) -> *mut c_char;
}

fn u16_at(p: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([p[i], p[i + 1]])
}

fn u32_at(p: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]])
}

#[no_mangle]
pub extern "C" fn ole_properties_new() -> *mut OleProperties {
    // SAFETY: a zeroed OleProperties is valid (NULL strings)
    unsafe {
        let p = glib::g_malloc0(std::mem::size_of::<OleProperties>()).cast::<OleProperties>();
        (*p).created = -1;
        (*p).modified = -1;
        (*p).pages = -1;
        (*p).words = -1;
        (*p).chars = -1;
        (*p).slides = -1;
        (*p).notes = -1;
        p
    }
}

/// # Safety
/// `p` is NULL or an OleProperties of this module
#[no_mangle]
pub unsafe extern "C" fn ole_properties_free(p: *mut OleProperties) {
    let Some(r) = p.as_ref() else { return };
    for s in [r.title, r.subject, r.author, r.keywords, r.comments, r.last_author, r.revision, r.app_name, r.category, r.manager, r.company] {
        glib::g_free(s.cast());
    }
    glib::g_free(p.cast());
}

/// A new string, as C reads it (up to its first NUL)
unsafe fn take_c(p: *mut c_char) -> Option<Vec<u8>> {
    glib::take(p).map(|v| glib::until_nul(&v).to_vec())
}

fn convert(s: &[u8], from: &CStr) -> Option<Vec<u8>> {
    // SAFETY: s holds s.len() bytes; the result is a new string
    unsafe { take_c(g_convert(s.as_ptr().cast(), s.len() as isize, c"UTF-8".as_ptr(), from.as_ptr(), null_mut(), null_mut(), null_mut())) }
}

/// 8-bit text in a Windows code page as UTF-8
fn from_codepage(s: &[u8], codepage: c_int) -> Vec<u8> {
    let mut out = None;
    if codepage == 65001 {
        out = Some(glib::until_nul(s).to_vec());
    } else {
        let name = if codepage == 1252 || codepage <= 0 {
            c"WINDOWS-1252".to_owned()
        } else if codepage == 10000 {
            c"MACINTOSH".to_owned()
        } else {
            glib::cstring(format!("CP{codepage}").as_bytes())
        };
        out = out.or_else(|| convert(s, &name)).or_else(|| convert(s, c"WINDOWS-1252"));
    }
    let out = out.unwrap_or_else(|| glib::until_nul(s).to_vec());
    let out = if glib::utf8_valid(&out) { out } else { glib::make_valid(&out) };
    glib::strip(&out).to_vec()
}

/// g_utf16_to_utf8() of units (it stops at a 0 unit); None on bad surrogates
fn utf16_to_utf8(units: &[u16]) -> Option<Vec<u8>> {
    // SAFETY: units holds units.len() values; the result is a new string
    unsafe { take_c(g_utf16_to_utf8(units.as_ptr(), units.len() as c_long, null_mut(), null_mut(), null_mut())) }
}

/// The string value at sec[p..] (the section ends at end), None when empty
fn string_value(sec: &[u8], p: usize, end: usize, kind: u32, codepage: c_int) -> Option<Vec<u8>> {
    if p + 8 > end {
        return None;
    }
    let n = u32_at(sec, p + 4) as usize;
    let s = p + 8;
    let out = if kind == VT_LPSTR {
        if n > end - s {
            return None;
        }
        let mut len = n;
        while len > 0 && sec[s + len - 1] == 0 {
            len -= 1;
        }
        if codepage == 1200 {
            // Unicode code page: the "8-bit" string is UTF-16 (in the
            // machine's byte order, as C reads it)
            let units: Vec<u16> = sec[s..s + len / 2 * 2].chunks_exact(2).map(|c| u16::from_ne_bytes([c[0], c[1]])).collect();
            utf16_to_utf8(&units)
        } else {
            Some(from_codepage(&sec[s..s + len], codepage))
        }
    } else if kind == VT_LPWSTR {
        if n as u64 * 2 > (end - s) as u64 {
            return None;
        }
        let mut units: Vec<u16> = (0..n).map(|i| u16_at(sec, s + i * 2)).collect();
        while units.last() == Some(&0) {
            units.pop();
        }
        utf16_to_utf8(&units)
    } else {
        None
    };
    out.map(|o| glib::strip(&o).to_vec()).filter(|o| !o.is_empty())
}

unsafe fn set_string(field: &mut *mut c_char, value: Option<Vec<u8>>) {
    if let Some(v) = value {
        glib::g_free((*field).cast());
        *field = glib::strdup(&v);
    }
}

/// FILETIME (100 ns since 1601) as Unix time; -1 when zero or absurd
fn filetime(p: &[u8], i: usize) -> i64 {
    let ft = u32_at(p, i) as u64 | (u32_at(p, i + 4) as u64) << 32;
    if ft == 0 {
        return -1;
    }
    let t = (ft / 10_000_000) as i64 - 11_644_473_600;
    if t > 0 && t < 32_503_680_000 {
        t
    } else {
        -1
    }
}

/// The section at data[start..]; offsets are summed without wrapping (in C
/// a guint32 offset near 4 GiB wrapped round and read outside the stream)
unsafe fn parse_section(data: &[u8], start: usize, doc_summary: bool, props: &mut OleProperties) -> bool {
    let sec = &data[start..];
    if sec.len() < 8 {
        return false;
    }
    let size = u32_at(sec, 0) as usize;
    let count = u32_at(sec, 4) as usize;
    if size < 8 || size > sec.len() || count > (size - 8) / 8 {
        return false;
    }
    let end = size;
    // The code page first: it decodes the 8-bit strings
    let mut codepage: c_int = 1252;
    for i in 0..count {
        let e = 8 + i * 8;
        let off = u32_at(sec, e + 4) as usize;
        if u32_at(sec, e) == 1 && off + 8 <= size && u32_at(sec, off) & 0xFFFF == VT_I2 {
            codepage = u16_at(sec, off + 4) as c_int;
        }
    }
    for i in 0..count {
        let e = 8 + i * 8;
        let id = u32_at(sec, e);
        let off = u32_at(sec, e + 4) as usize;
        if off + 4 > size {
            continue;
        }
        let v = off;
        let kind = u32_at(sec, v) & 0xFFFF;
        let text = kind == VT_LPSTR || kind == VT_LPWSTR;
        let mut num: c_int = -1;
        if (kind == VT_I4 || kind == VT_I2) && v + 8 <= end {
            num = if kind == VT_I4 { u32_at(sec, v + 4) as c_int } else { u16_at(sec, v + 4) as i16 as c_int };
        }
        let string = || string_value(sec, v, end, kind, codepage);
        let time = || if kind == VT_FILETIME && v + 12 <= end { Some(filetime(sec, v + 4)) } else { None };
        if !doc_summary {
            match id {
                2 if text => set_string(&mut props.title, string()),
                3 if text => set_string(&mut props.subject, string()),
                4 if text => set_string(&mut props.author, string()),
                5 if text => set_string(&mut props.keywords, string()),
                6 if text => set_string(&mut props.comments, string()),
                8 if text => set_string(&mut props.last_author, string()),
                9 if text => set_string(&mut props.revision, string()),
                12 => props.created = time().unwrap_or(props.created),
                13 => props.modified = time().unwrap_or(props.modified),
                14 if num >= 0 => props.pages = num,
                15 if num >= 0 => props.words = num,
                16 if num >= 0 => props.chars = num,
                18 if text => set_string(&mut props.app_name, string()),
                19 if num >= 0 => props.password = (num & 1 != 0) as Gboolean,
                _ => {}
            }
        } else {
            match id {
                2 if text => set_string(&mut props.category, string()),
                7 if num >= 0 => props.slides = num,
                8 if num >= 0 => props.notes = num,
                14 if text => set_string(&mut props.manager, string()),
                15 if text => set_string(&mut props.company, string()),
                _ => {}
            }
        }
    }
    true
}

unsafe fn parse(data: &[u8], props: &mut OleProperties) -> bool {
    let len = data.len();
    if len < 48 || u16_at(data, 0) != 0xFFFE {
        return false;
    }
    let n_sets = u32_at(data, 24) as usize;
    if n_sets == 0 || n_sets > 4 {
        return false;
    }
    let mut ok = false;
    let mut i = 0;
    while i < n_sets && 28 + (i + 1) * 20 <= len {
        let set = 28 + i * 20;
        let off = u32_at(data, set + 16) as usize;
        i += 1;
        if off >= len {
            continue;
        }
        if data[set..set + 16] == FMTID_SUMMARY {
            ok |= parse_section(data, off, false, props);
        } else if data[set..set + 16] == FMTID_DOC_SUMMARY {
            ok |= parse_section(data, off, true, props);
        }
    }
    ok
}

/// # Safety
/// `data` is NULL or holds len bytes; `props` an OleProperties
#[no_mangle]
pub unsafe extern "C" fn ole_properties_parse(data: *const u8, len: usize, props: *mut OleProperties) -> Gboolean {
    if data.is_null() {
        return 0;
    }
    parse(std::slice::from_raw_parts(data, len), &mut *props) as Gboolean
}

/// # Safety
/// `ole` is an OleReader (office/ole_reader.rs)
#[no_mangle]
pub unsafe extern "C" fn ole_properties_read(ole: *mut c_void) -> *mut OleProperties {
    let props = ole_properties_new();
    let mut any = false;
    for stream in [c"\x05SummaryInformation", c"\x05DocumentSummaryInformation"] {
        let b = crate::office::ole_reader::ole_reader_read(ole.cast(), stream.as_ptr(), PROPS_MAX_BYTES, null_mut());
        if b.is_null() {
            continue;
        }
        let mut len = 0;
        let data = g_bytes_get_data(b, &mut len).cast::<u8>();
        any |= ole_properties_parse(data, len, props) != 0;
        g_bytes_unref(b);
    }
    if !any {
        ole_properties_free(props);
        return null_mut();
    }
    props
}

fn format_time(t: i64) -> Option<Vec<u8>> {
    // SAFETY: GLib calls on a date time owned here
    unsafe {
        let dt = glib::g_date_time_new_from_unix_local(t);
        if dt.is_null() {
            return None;
        }
        let s = glib::take(g_date_time_format(dt, c"%Y-%m-%d %H:%M".as_ptr()));
        glib::g_date_time_unref(dt);
        s
    }
}

/// "%d page" in the plural n asks for
fn count_text(one: &str, many: &str, n: c_int) -> Vec<u8> {
    let format = ntr(one, many, n as std::ffi::c_ulong as u64);
    // SAFETY: a format taking one int; the result is a new string
    unsafe { glib::take(glib::g_strdup_printf(format.as_ptr(), n)) }.unwrap_or_default()
}

fn pages(n: c_int) -> Vec<u8> {
    count_text("%d page", "%d pages", n)
}

fn words(n: c_int) -> Vec<u8> {
    count_text("%d word", "%d words", n)
}

fn slides(n: c_int) -> Vec<u8> {
    count_text("%d slide", "%d slides", n)
}

unsafe fn field(doc: *mut PreviewDoc, label: &CStr, value: &[u8]) {
    let v = glib::cstring(value);
    preview_doc_field(doc, label.as_ptr(), v.as_ptr());
}

/// # Safety
/// `doc` is NULL or a PreviewDoc (c_void: capi::preview_doc keeps it
/// opaque for its callers); `p` NULL or an OleProperties
#[no_mangle]
pub unsafe extern "C" fn ole_properties_card(doc: *mut c_void, p: *const OleProperties) {
    let doc = doc.cast::<PreviewDoc>();
    let Some(p) = p.as_ref() else { return };
    if doc.is_null() {
        return;
    }
    let text = |label: CString, s: *mut c_char| {
        if let Some(v) = cstr(s) {
            field(doc, &label, v);
        }
    };
    text(tr("Title"), p.title);
    text(tr("Subject"), p.subject);
    text(tr("Author"), p.author);
    text(tr("Company"), p.company);
    text(tr("Keywords"), p.keywords);
    text(tr("Comments"), p.comments);
    if let Some(t) = (p.created >= 0).then(|| format_time(p.created)).flatten() {
        field(doc, &tr("Created"), &t);
    }
    if let Some(t) = (p.modified >= 0).then(|| format_time(p.modified)).flatten() {
        field(doc, &tr("Modified"), &t);
    }
    text(tr("Last saved by"), p.last_author);
    let mut counts = Vec::new();
    if p.pages > 0 {
        counts.extend(pages(p.pages));
    }
    if p.words > 0 {
        if !counts.is_empty() {
            counts.extend_from_slice(" · ".as_bytes());
        }
        counts.extend(words(p.words));
    }
    if p.slides > 0 {
        if !counts.is_empty() {
            counts.extend_from_slice(" · ".as_bytes());
        }
        counts.extend(slides(p.slides));
    }
    if !counts.is_empty() {
        field(doc, &tr("Contents"), &counts);
    }
    text(tr("Application"), p.app_name);
    if p.password != 0 {
        field(doc, &tr("Security"), tr("Password protected").as_bytes());
    }
}

/// # Safety
/// `p` is NULL or an OleProperties; `kind` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn ole_properties_subtitle(p: *const OleProperties, kind: *const c_char) -> *mut c_char {
    let mut desc = cstr(kind).unwrap_or_default().to_vec();
    if let Some(p) = p.as_ref() {
        let sep = " · ".as_bytes();
        if let Some(a) = cstr(p.author) {
            desc.extend_from_slice(sep);
            desc.extend_from_slice(a);
        }
        if p.pages > 0 {
            desc.extend_from_slice(sep);
            desc.extend(pages(p.pages));
        }
        if p.words > 0 {
            desc.extend_from_slice(sep);
            desc.extend(words(p.words));
        }
        if p.slides > 0 {
            desc.extend_from_slice(sep);
            desc.extend(slides(p.slides));
        }
        if let Some(mut t) = (p.modified >= 0).then(|| format_time(p.modified)).flatten() {
            t.truncate(10); // the date is enough
            let t = glib::cstring(&t);
            desc.extend_from_slice(sep);
            desc.extend(glib::take(glib::g_strdup_printf(tr("modified %s").as_ptr(), t.as_ptr())).unwrap_or_default());
        }
    }
    glib::strdup(&desc)
}
