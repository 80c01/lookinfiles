//! XML parts of ZIP-based documents (formats/zip_xml.rs)

use crate::glib::{self, cstr, cstring, g_markup_parse_context_end_parse, g_markup_parse_context_free, g_markup_parse_context_new, g_markup_parse_context_parse, Gboolean, GHashTable, GMarkupParser};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;
use crate::formats::zip_reader::{zip_reader_has, zip_reader_read, ZipReader};
use std::collections::HashMap;

/// GError (the public part of its structure)
#[repr(C)]
struct GErrorHead {
    domain: u32,
    code: c_int,
    message: *mut c_char,
}

extern "C" {
    fn g_quark_from_static_string(s: *const c_char) -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_error_free(error: *mut c_void);
    fn g_propagate_error(dest: *mut *mut c_void, src: *mut c_void);
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
}

pub extern "C" fn zip_xml_stop_quark() -> u32 {
    // SAFETY: a static string
    unsafe { g_quark_from_static_string(c"zip-xml-stop".as_ptr()) }
}

/// # Safety
/// `error` is NULL or a GError location.
pub unsafe extern "C" fn zip_xml_stop(error: *mut *mut c_void) {
    g_set_error_literal(error, zip_xml_stop_quark(), 0, c"stop".as_ptr());
}

/// # Safety
/// `zip` is a ZipReader; `part` a C string; `parser` a GMarkupParser for
/// `data`; `error` NULL or a GError location.
pub unsafe extern "C" fn zip_xml_parse(zip: *mut c_void, part: *const c_char, max_size: usize, optional: Gboolean, parser: *const GMarkupParser, data: *mut c_void, error: *mut *mut c_void) -> Gboolean {
    if optional != 0 && zip_reader_has(zip.cast(), part) == 0 {
        return 0;
    }
    let bytes = zip_reader_read(zip.cast(), part, max_size, error);
    if bytes.is_null() {
        return 0;
    }
    let mut len = 0;
    let mut xml = g_bytes_get_data(bytes, &mut len) as *const c_char;
    if len >= 3 && std::slice::from_raw_parts(xml as *const u8, 3) == b"\xEF\xBB\xBF" {
        xml = xml.add(3);
        len -= 3;
    }
    let mut err: *mut c_void = null_mut();
    let ctx = g_markup_parse_context_new(parser, 0, data, null_mut());
    let ok = g_markup_parse_context_parse(ctx, xml, len as isize, &mut err) != 0 && g_markup_parse_context_end_parse(ctx, &mut err) != 0;
    g_markup_parse_context_free(ctx);
    g_bytes_unref(bytes);
    if !ok && !err.is_null() && (*(err as *const GErrorHead)).domain == zip_xml_stop_quark() {
        g_error_free(err);
        return 1;
    }
    if !err.is_null() {
        g_propagate_error(error, err);
    }
    ok as Gboolean
}

fn local(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&c| c == b':') {
        Some(i) => &name[i + 1..],
        None => name,
    }
}

/// # Safety
/// `name` is a C string.
pub unsafe extern "C" fn zip_xml_local(name: *const c_char) -> *const c_char {
    let n = cstr(name).unwrap_or_default();
    name.add(n.len() - local(n).len())
}

unsafe fn attr(names: *const *const c_char, values: *const *const c_char, want: &[u8]) -> *const c_char {
    let mut i = 0;
    while !(*names.add(i)).is_null() {
        if local(cstr(*names.add(i)).unwrap_or_default()) == want {
            return *values.add(i);
        }
        i += 1;
    }
    std::ptr::null()
}

/// # Safety
/// `names` and `values` are NULL-ended arrays of C strings of the same
/// length; `local` a C string.
pub unsafe extern "C" fn zip_xml_attr(names: *const *const c_char, values: *const *const c_char, local: *const c_char) -> *const c_char {
    attr(names, values, cstr(local).unwrap_or_default())
}

fn resolve(base_dir: &[u8], target: &[u8]) -> Vec<u8> {
    let joined = if target.first() == Some(&b'/') {
        target[1..].to_vec()
    } else if base_dir.is_empty() {
        target.to_vec()
    } else {
        [base_dir, b"/", target].concat()
    };
    let mut stack: Vec<&[u8]> = Vec::new();
    for p in joined.split(|&c| c == b'/') {
        match p {
            b"" | b"." => {}
            b".." => {
                stack.pop();
            }
            _ => stack.push(p),
        }
    }
    let out = stack.join(&b'/');
    // %20 and other escapes in targets
    uri_unescape(&out).unwrap_or(out)
}

/// g_uri_unescape_string() with no illegal character: None for a bad
/// escape or an escaped NUL
fn uri_unescape(s: &[u8]) -> Option<Vec<u8>> {
    let hex = |c: Option<&u8>| c.and_then(|&c| (c as char).to_digit(16));
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'%' {
            let (Some(hi), Some(lo)) = (hex(s.get(i + 1)), hex(s.get(i + 2))) else { return None };
            let c = (hi * 16 + lo) as u8;
            if c == 0 {
                return None;
            }
            out.push(c);
            i += 3;
        } else {
            out.push(s[i]);
            i += 1;
        }
    }
    Some(out)
}

/// # Safety
/// `base_dir` and `target` are C strings.
pub unsafe extern "C" fn zip_xml_resolve(base_dir: *const c_char, target: *const c_char) -> *mut c_char {
    glib::strdup(&resolve(cstr(base_dir).unwrap_or_default(), cstr(target).unwrap_or_default()))
}

fn dirname(part: &[u8]) -> &[u8] {
    match part.iter().rposition(|&c| c == b'/') {
        Some(i) => &part[..i],
        None => b"",
    }
}

/// # Safety
/// `part` is a C string.
pub unsafe extern "C" fn zip_xml_dirname(part: *const c_char) -> *mut c_char {
    glib::strdup(dirname(cstr(part).unwrap_or_default()))
}

struct RelsData<'a> {
    rels: *mut GHashTable,
    dir: &'a [u8],
}

unsafe extern "C" fn rels_start(_ctx: *mut c_void, name: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let r = &*(data as *const RelsData);
    if local(cstr(name).unwrap_or_default()) != b"Relationship" {
        return;
    }
    let id = attr(names, values, b"Id");
    let target = cstr(attr(names, values, b"Target"));
    let mode = cstr(attr(names, values, b"TargetMode"));
    if let (false, Some(target)) = (id.is_null(), target) {
        if mode != Some(b"External") {
            glib::g_hash_table_insert(r.rels, glib::g_strdup(id).cast(), glib::strdup(&resolve(r.dir, target)).cast());
        }
    }
}

static RELS_PARSER: GMarkupParser = GMarkupParser { start_element: Some(rels_start), ..GMarkupParser::NONE };

/// # Safety
/// `zip` is a ZipReader; `part` a C string.
pub unsafe extern "C" fn zip_xml_relationships(zip: *mut c_void, part: *const c_char) -> *mut GHashTable {
    let rels = glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), Some(glib::g_free));
    let part = cstr(part).unwrap_or_default();
    let dir = dirname(part);
    let file = &part[dir.len() + !dir.is_empty() as usize..];
    let rels_part = if dir.is_empty() { [b"_rels/", file, b".rels"].concat() } else { [dir, b"/_rels/", file, b".rels"].concat() };
    let mut data = RelsData { rels, dir };
    zip_xml_parse(zip, cstring(&rels_part).as_ptr(), 4 * 1024 * 1024, 1, &RELS_PARSER, (&mut data as *mut RelsData).cast(), null_mut());
    rels
}

// --- The safe interface ---

/// The local part of an element or attribute name ("w:p" -> "p")
pub fn xml_local(name: &[u8]) -> &[u8] {
    local(name)
}

/// The value of the attribute whose local name is want
pub fn xml_attr<'a>(attrs: &[(&'a [u8], &'a [u8])], want: &[u8]) -> Option<&'a [u8]> {
    attrs.iter().find(|(n, _)| local(n) == want).map(|&(_, v)| v)
}

/// A target relative to a directory of the archive, "." and ".." resolved
/// and %-escapes decoded
pub fn xml_resolve(base_dir: &[u8], target: &[u8]) -> Vec<u8> {
    resolve(base_dir, target)
}

/// The directory of a part ("" at the top)
pub fn xml_dirname(part: &[u8]) -> &[u8] {
    dirname(part)
}

/// Parses an XML part of an archive (a UTF-8 BOM skipped) through a
/// handler: Ok(false) when the part is optional and absent
pub fn zip_xml_read(zip: &ZipReader, part: &[u8], max_size: usize, optional: bool, handler: &mut dyn glib::MarkupHandler) -> Result<bool, ::glib::Error> {
    if optional && !zip.has(part) {
        return Ok(false);
    }
    let data = zip.read(part, max_size)?;
    let xml = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&data);
    glib::markup_parse(xml, 0, handler)?;
    Ok(true)
}

/// The relationships of a part (its _rels/<file>.rels): Id -> target part,
/// the external ones left out
pub fn zip_xml_rels(zip: &ZipReader, part: &[u8]) -> HashMap<Vec<u8>, Vec<u8>> {
    struct Rels<'a> {
        rels: HashMap<Vec<u8>, Vec<u8>>,
        dir: &'a [u8],
    }
    impl glib::MarkupHandler for Rels<'_> {
        fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> glib::MarkupFlow {
            if local(name) == b"Relationship" {
                if let (Some(id), Some(target)) = (xml_attr(attrs, b"Id"), xml_attr(attrs, b"Target")) {
                    if xml_attr(attrs, b"TargetMode") != Some(b"External") {
                        self.rels.insert(id.to_vec(), resolve(self.dir, target));
                    }
                }
            }
            glib::MarkupFlow::Go
        }
    }
    let dir = dirname(part);
    let file = &part[dir.len() + !dir.is_empty() as usize..];
    let rels_part = if dir.is_empty() { [b"_rels/", file, b".rels"].concat() } else { [dir, b"/_rels/", file, b".rels"].concat() };
    let mut r = Rels { rels: HashMap::new(), dir };
    let _ = zip_xml_read(zip, &rels_part, 4 * 1024 * 1024, true, &mut r);
    r.rels
}
