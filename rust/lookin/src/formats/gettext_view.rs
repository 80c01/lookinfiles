//! gettext catalogs for the preview (src/formats/gettext_view.h)

use crate::capi::preview_doc::{
    self as pd, preview_doc_add_table, preview_doc_field, preview_doc_note, preview_table_add_row, preview_table_free, preview_table_new,
    preview_table_set_header, preview_table_set_max_cell_width, PreviewDoc,
};
use crate::gettext::tr;
use crate::glib::{self, cstr, strdup, GArray, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::ptr::null_mut;

/// Messages shown in the table (GETTEXT_VIEW_MAX_ROWS)
const MAX_ROWS: u32 = 500;
const IO_ERROR_INVALID_DATA: c_int = 35;

/// GettextMessage
#[repr(C)]
pub struct GettextMessage {
    pub context: *mut c_char,
    pub id: *mut c_char,
    pub plural: *mut c_char,
    pub translation: *mut c_char,
    pub fuzzy: Gboolean,
}

/// GettextCatalog
#[repr(C)]
pub struct GettextCatalog {
    pub messages: *mut GArray,
    pub header: *mut c_char,
}

/// A message as read
#[derive(Debug, Default, PartialEq)]
pub struct Message {
    pub context: Option<Vec<u8>>,
    pub id: Vec<u8>,
    pub plural: Option<Vec<u8>>,
    pub translation: Vec<u8>,
    pub fuzzy: bool,
}

/// A catalog as read
#[derive(Debug, Default)]
pub struct Catalog {
    pub messages: Vec<Message>,
    pub header: Option<Vec<u8>>,
}

impl Catalog {
    /// Add a message; the entry with an empty msgid is the header
    fn add(&mut self, m: Message) {
        if m.context.is_none() && m.id.is_empty() {
            self.header = Some(m.translation);
        } else {
            self.messages.push(m);
        }
    }
}

extern "C" {
    fn g_array_set_clear_func(array: *mut GArray, clear: unsafe extern "C" fn(*mut c_void));
    fn g_array_free(array: *mut GArray, free_segment: Gboolean) -> *mut c_char;
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_strdup_printf(format: *const c_char, ...) -> *mut c_char;
}

/// The bytes of s from start up to a NUL (the C string there)
fn c_at(s: &[u8], start: usize) -> &[u8] {
    glib::until_nul(s.get(start..).unwrap_or_default())
}

/// A .mo file (both byte orders), None when it is not one
pub fn parse_mo(data: &[u8]) -> Option<Catalog> {
    let le = match data.get(..4) {
        Some(b"\xDE\x12\x04\x95") if data.len() >= 28 => true,
        Some(b"\x95\x04\x12\xDE") if data.len() >= 28 => false,
        _ => return None,
    };
    let len = data.len() as u64;
    let u32_at = |off: u64| {
        let b: [u8; 4] = data[off as usize..off as usize + 4].try_into().unwrap_or_default();
        if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    let (n, orig, trans) = (u32_at(8), u32_at(12) as u64, u32_at(16) as u64);
    let mut c = Catalog::default();
    for i in 0..n as u64 {
        let (oe, te) = (orig + i * 8, trans + i * 8);
        if oe + 8 > len || te + 8 > len {
            break;
        }
        let (olen, ooff) = (u32_at(oe) as u64, u32_at(oe + 4) as u64);
        let (tlen, toff) = (u32_at(te) as u64, u32_at(te + 4) as u64);
        if ooff + olen > len || toff + tlen > len {
            break;
        }
        // "context\x04id\0plural" and "translation\0plural translation"
        let o = &data[ooff as usize..(ooff + olen) as usize];
        let eot = o.iter().position(|&b| b == 0x04);
        let context = eot.map(|e| glib::make_valid(&o[..e]));
        let id_start = eot.map_or(0, |e| e + 1);
        let id_room = &o[id_start..];
        let id_len = glib::until_nul(id_room).len();
        let id = glib::make_valid(&id_room[..id_len]);
        // The C read the plural as a C string, past olen when it had to
        let plural = (id_len + 1 < id_room.len()).then(|| glib::make_valid(c_at(data, ooff as usize + id_start + id_len + 1)));
        let t = &data[toff as usize..(toff + tlen) as usize];
        let translation = glib::make_valid(glib::until_nul(t));
        c.add(Message { context, id, plural, translation, fuzzy: false });
    }
    Some(c)
}

/// Append the "..." strings of a .po value, unescaped
fn append_po_string(out: &mut Vec<u8>, p: &[u8]) {
    let Some(q) = p.iter().position(|&c| c == b'"') else { return };
    let mut i = q + 1;
    while i < p.len() && p[i] != b'"' {
        if p[i] == b'\\' && i + 1 < p.len() {
            i += 1;
            out.push(match p[i] {
                b'n' => b'\n',
                b't' => b'\t',
                c => c,
            });
        } else {
            out.push(p[i]);
        }
        i += 1;
    }
}

/// Which string the next "..." lines continue
#[derive(Clone, Copy, PartialEq)]
enum Current {
    None,
    Ctx,
    Id,
    Plural,
    Str,
}

#[derive(Default)]
struct Entry {
    ctx: Option<Vec<u8>>,
    id: Option<Vec<u8>>,
    plural: Option<Vec<u8>>,
    str: Option<Vec<u8>>,
}

/// A .po text, None when it has no messages
pub fn parse_po(text: &[u8]) -> Option<Catalog> {
    let text = glib::until_nul(text);
    let mut c = Catalog::default();
    let mut e = Entry::default();
    let mut current = Current::None;
    let (mut fuzzy, mut next_fuzzy, mut any) = (false, false, false);
    let flush = |c: &mut Catalog, e: &mut Entry, fuzzy: bool| {
        let e = std::mem::take(e);
        if let Some(id) = e.id {
            c.add(Message { context: e.ctx, id, plural: e.plural, translation: e.str.unwrap_or_default(), fuzzy });
        }
    };
    for raw in text.split(|&b| b == b'\n') {
        let line = glib::strip(raw);
        if line.starts_with(b"#,") {
            next_fuzzy = line.windows(5).any(|w| w == b"fuzzy");
            continue;
        }
        if line.is_empty() || line[0] == b'#' {
            continue; // comments, obsolete entries (#~)
        }
        if line.starts_with(b"msgctxt") {
            flush(&mut c, &mut e, fuzzy);
            fuzzy = next_fuzzy;
            next_fuzzy = false;
            let mut s = Vec::new();
            append_po_string(&mut s, &line[7..]);
            e.ctx = Some(s);
            current = Current::Ctx;
            any = true;
        } else if line.starts_with(b"msgid_plural") {
            let mut s = Vec::new();
            append_po_string(&mut s, &line[12..]);
            e.plural = Some(s);
            current = Current::Plural;
        } else if line.starts_with(b"msgid") {
            // A new entry, unless its msgctxt came first
            if e.id.is_some() || e.ctx.is_none() {
                flush(&mut c, &mut e, fuzzy);
                fuzzy = next_fuzzy;
                next_fuzzy = false;
            }
            let mut s = Vec::new();
            append_po_string(&mut s, &line[5..]);
            e.id = Some(s);
            current = Current::Id;
            any = true;
        } else if line.starts_with(b"msgstr") {
            // msgstr or msgstr[0]: the first translation is kept
            if e.str.is_none() {
                let mut s = Vec::new();
                append_po_string(&mut s, &line[6..]);
                e.str = Some(s);
                current = Current::Str;
            } else {
                current = Current::None;
            }
        } else if line[0] == b'"' {
            let target = match current {
                Current::Ctx => e.ctx.as_mut(),
                Current::Id => e.id.as_mut(),
                Current::Plural => e.plural.as_mut(),
                Current::Str => e.str.as_mut(),
                Current::None => None,
            };
            if let Some(t) = target {
                append_po_string(t, line);
            }
        }
        // A flush leaves no string to continue
        if e.ctx.is_none() && e.id.is_none() && e.plural.is_none() && e.str.is_none() {
            current = Current::None;
        }
    }
    flush(&mut c, &mut e, fuzzy);
    any.then_some(c)
}

/// The value of a header field, any case
pub fn header_field(header: Option<&[u8]>, field: &[u8]) -> Option<Vec<u8>> {
    header?.split(|&b| b == b'\n').find_map(|line| {
        let matches = line.len() > field.len() && line[..field.len()].eq_ignore_ascii_case(field) && line[field.len()] == b':';
        matches.then(|| glib::strip(&line[field.len() + 1..]).to_vec()).filter(|v| !v.is_empty())
    })
}

unsafe extern "C" fn message_clear(data: *mut c_void) {
    let m = &mut *(data as *mut GettextMessage);
    glib::g_free(m.context.cast());
    glib::g_free(m.id.cast());
    glib::g_free(m.plural.cast());
    glib::g_free(m.translation.cast());
}

fn dup(v: &Option<Vec<u8>>) -> *mut c_char {
    v.as_ref().map_or(null_mut(), |v| strdup(v))
}

fn to_c(c: Catalog) -> *mut GettextCatalog {
    // SAFETY: GLib allocations filled before they are returned
    unsafe {
        let messages = glib::g_array_new(0, 1, std::mem::size_of::<GettextMessage>() as u32);
        g_array_set_clear_func(messages, message_clear);
        for m in &c.messages {
            let cm = GettextMessage { context: dup(&m.context), id: strdup(&m.id), plural: dup(&m.plural), translation: strdup(&m.translation), fuzzy: m.fuzzy as Gboolean };
            glib::g_array_append_vals(messages, (&cm as *const GettextMessage).cast(), 1);
        }
        let out = glib::g_malloc0(std::mem::size_of::<GettextCatalog>()) as *mut GettextCatalog;
        *out = GettextCatalog { messages, header: dup(&c.header) };
        out
    }
}

unsafe fn set_error(error: *mut *mut c_void, message: &str) {
    g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, tr(message).as_ptr());
}

/// # Safety
/// `data` holds len bytes; `error` is NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn gettext_parse_mo(data: *const u8, len: usize, error: *mut *mut c_void) -> *mut GettextCatalog {
    let bytes = if data.is_null() || len == 0 { &[][..] } else { std::slice::from_raw_parts(data, len) };
    match parse_mo(bytes) {
        Some(c) => to_c(c),
        None => {
            g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, tr("not a gettext catalog").as_ptr());
            null_mut()
        }
    }
}

/// # Safety
/// `text` holds len bytes; `error` is NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn gettext_parse_po(text: *const c_char, len: usize, error: *mut *mut c_void) -> *mut GettextCatalog {
    let bytes = if text.is_null() || len == 0 { &[][..] } else { std::slice::from_raw_parts(text.cast(), len) };
    match parse_po(bytes) {
        Some(c) => to_c(c),
        None => {
            set_error(error, "no messages");
            null_mut()
        }
    }
}

/// # Safety
/// `catalog` is NULL or from gettext_parse_*().
#[no_mangle]
pub unsafe extern "C" fn gettext_catalog_free(catalog: *mut GettextCatalog) {
    if catalog.is_null() {
        return;
    }
    g_array_free((*catalog).messages, 1);
    glib::g_free((*catalog).header.cast());
    glib::g_free(catalog.cast());
}

/// # Safety
/// `catalog` is from gettext_parse_*(); `field` is a C string.
#[no_mangle]
pub unsafe extern "C" fn gettext_header_field(catalog: *const GettextCatalog, field: *const c_char) -> *mut c_char {
    dup(&header_field(cstr((*catalog).header), cstr(field).unwrap_or_default()))
}

/// g_strdup_printf() of a format of tr() with numbers, as a C string
unsafe fn printf_u(format: &CString, args: &[c_uint]) -> CString {
    let p = match args {
        [a] => g_strdup_printf(format.as_ptr(), *a),
        [a, b, c] => g_strdup_printf(format.as_ptr(), *a, *b, *c),
        _ => g_strdup_printf(format.as_ptr()),
    };
    let s = CString::new(cstr(p).unwrap_or_default()).unwrap_or_default();
    glib::g_free(p.cast());
    s
}

/// # Safety
/// `doc` is a PreviewDoc; `catalog` is from gettext_parse_*().
#[no_mangle]
pub unsafe extern "C" fn gettext_view_append(doc: *mut PreviewDoc, catalog: *const GettextCatalog) {
    let fields = [
        ("Project-Id-Version", tr("Project")),
        ("Language", tr("Language")),
        ("Last-Translator", tr("Translator")),
        ("Language-Team", tr("Team")),
        ("PO-Revision-Date", tr("Revised")),
        ("Plural-Forms", tr("Plural forms")),
    ];
    let header = cstr((*catalog).header);
    for (field, label) in &fields {
        let v = header_field(header, field.as_bytes()).map(|v| CString::new(v).unwrap_or_default());
        preview_doc_field(doc, label.as_ptr(), v.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()));
    }
    let messages = (*catalog).messages;
    let items: &[GettextMessage] = if (*messages).len == 0 { &[] } else { std::slice::from_raw_parts((*messages).data.cast(), (*messages).len as usize) };
    let fuzzy = items.iter().filter(|m| m.fuzzy != 0).count() as c_uint;
    let translated = items.iter().filter(|m| m.fuzzy == 0 && cstr(m.translation).is_some_and(|t| !t.is_empty())).count() as c_uint;
    let total = items.len() as c_uint;
    let counts = printf_u(&tr("%1$u translated, %2$u fuzzy, %3$u untranslated"), &[translated, fuzzy, total - translated - fuzzy]);
    let label = CString::new(total.to_string()).unwrap_or_default();
    preview_doc_field(doc, tr("Messages").as_ptr(), label.as_ptr());
    preview_doc_field(doc, c"".as_ptr(), counts.as_ptr());
    pd::append(doc, b"\n");
    if total == 0 {
        return;
    }
    let t = preview_table_new(2);
    let (original, translation) = (tr("Original"), tr("Translation"));
    preview_table_set_header(t, [original.as_ptr(), translation.as_ptr()].as_ptr());
    preview_table_set_max_cell_width(t, 60);
    let fuzzy_format = tr("%s (fuzzy)");
    for m in items.iter().take(MAX_ROWS as usize) {
        let id = cstr(m.id).unwrap_or_default();
        let original = match cstr(m.context) {
            Some(ctx) => [id, b" [", ctx, b"]"].concat(),
            None => id.to_vec(),
        };
        let original = CString::new(original).unwrap_or_default();
        let translation = if m.fuzzy != 0 {
            let p = g_strdup_printf(fuzzy_format.as_ptr(), m.translation);
            let s = CString::new(cstr(p).unwrap_or_default()).unwrap_or_default();
            glib::g_free(p.cast());
            s
        } else {
            CString::new(cstr(m.translation).unwrap_or_default()).unwrap_or_default()
        };
        preview_table_add_row(t, [original.as_ptr(), translation.as_ptr()].as_ptr(), 2);
    }
    preview_doc_add_table(doc, t);
    preview_table_free(t);
    if total > MAX_ROWS {
        let note = printf_u(&tr("Showing the first %u messages."), &[MAX_ROWS]);
        preview_doc_note(doc, note.as_ptr());
    }
}
