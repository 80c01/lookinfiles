//! The user guide built into the binary (src/chrome/user_guide.h)

use crate::glib::{self, cstr, strdup, Gboolean};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::null_mut;

/// The first page of the guide (its table of contents)
pub const USER_GUIDE_HOME: &CStr = c"user-guide/README.md";

/// Resource path of the pages (guide.gresource.xml, made by the Makefile)
const GUIDE_PREFIX: &str = "/org/lookin/guide/";
/// Translated pages: <lang>/<page> (docs/l10n/, see the Makefile)
const GUIDE_L10N_PREFIX: &str = "/org/lookin/guide-l10n/";

const LINK_NONE: c_int = 0;
const LINK_PAGE: c_int = 1;
const LINK_WEB: c_int = 2;
const LINK_APP: c_int = 3;

extern "C" {
    fn g_resources_lookup_data(path: *const c_char, flags: c_int, error: *mut *mut c_void) -> *mut c_void;
    fn g_resources_enumerate_children(path: *const c_char, flags: c_int, error: *mut *mut c_void) -> *mut *mut c_char;
    fn g_resources_get_info(path: *const c_char, flags: c_int, size: *mut usize, flags_out: *mut u32, error: *mut *mut c_void) -> Gboolean;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_get_language_names() -> *const *const c_char;
    fn g_uri_parse_scheme(uri: *const c_char) -> *mut c_char;
    fn g_unichar_isalnum(c: u32) -> Gboolean;
    fn g_unichar_tolower(c: u32) -> u32;
}

fn c(s: &[u8]) -> CString {
    CString::new(glib::until_nul(s)).unwrap_or_default()
}

fn valid_name(name: Option<&[u8]>) -> bool {
    name.is_some_and(|n| !n.is_empty() && n[0] != b'/' && !n.windows(2).any(|w| w == b".."))
}

/// Valid UTF-8 text of the resource at path
fn read_resource(path: &[u8]) -> Option<Vec<u8>> {
    let path = c(path);
    // SAFETY: path is a C string; the bytes are released after the copy
    unsafe {
        let bytes = g_resources_lookup_data(path.as_ptr(), 0, null_mut());
        if bytes.is_null() {
            return None;
        }
        let mut len = 0usize;
        let data = g_bytes_get_data(bytes, &mut len);
        let slice = if data.is_null() || len == 0 { &[][..] } else { std::slice::from_raw_parts(data as *const u8, len) };
        let text = glib::make_valid(slice);
        g_bytes_unref(bytes);
        Some(text)
    }
}

pub fn read(page: Option<&[u8]>) -> Option<Vec<u8>> {
    let page = page.filter(|p| valid_name(Some(p)))?;
    read_resource(&[GUIDE_PREFIX.as_bytes(), page].concat())
}

pub fn read_in(page: Option<&[u8]>, lang: Option<&[u8]>) -> Option<Vec<u8>> {
    if !valid_name(page) || !valid_name(lang) || lang?.contains(&b'/') {
        return None;
    }
    read_resource(&[GUIDE_L10N_PREFIX.as_bytes(), lang?, b"/", page?].concat())
}

fn dup(v: Option<Vec<u8>>) -> *mut c_char {
    v.map_or(null_mut(), |v| strdup(&v))
}

/// # Safety
/// `page` is NULL or a C string.
pub unsafe extern "C" fn user_guide_read(page: *const c_char) -> *mut c_char {
    dup(read(cstr(page)))
}

/// # Safety
/// `page` and `lang` are NULL or C strings.
pub unsafe extern "C" fn user_guide_read_in(page: *const c_char, lang: *const c_char) -> *mut c_char {
    dup(read_in(cstr(page), cstr(lang)))
}

/// # Safety
/// `page` is NULL or a C string.
pub unsafe extern "C" fn user_guide_read_localized(page: *const c_char) -> *mut c_char {
    let mut langs = g_get_language_names();
    while !(*langs).is_null() {
        let lang = cstr(*langs).unwrap_or_default();
        if lang == b"C" || lang == b"POSIX" {
            break; // the untranslated guide
        }
        if let Some(text) = read_in(cstr(page), Some(lang)) {
            return strdup(&text);
        }
        langs = langs.add(1);
    }
    user_guide_read(page)
}

/// The text of the first "# " heading outside code blocks
pub fn title(markdown: &[u8]) -> Option<Vec<u8>> {
    let mut in_code = false;
    for line in markdown.split(|&c| c == b'\n') {
        if line.starts_with(b"```") {
            in_code = !in_code;
        } else if !in_code && line.len() > 2 && line[0] == b'#' && line[1] == b' ' {
            return Some(glib::strip(&line[2..]).to_vec());
        }
    }
    None
}

/// # Safety
/// `markdown` is NULL or a C string.
pub unsafe extern "C" fn user_guide_title(markdown: *const c_char) -> *mut c_char {
    dup(cstr(markdown).and_then(title))
}

/// The pages under dir (a resource path ending in '/')
fn collect_pages(dir: &[u8], pages: &mut Vec<Vec<u8>>) {
    let cdir = c(dir);
    // SAFETY: cdir is a C string; children is a NULL-terminated vector freed here
    unsafe {
        let children = g_resources_enumerate_children(cdir.as_ptr(), 0, null_mut());
        if children.is_null() {
            return;
        }
        let mut p = children;
        while !(*p).is_null() {
            let child = cstr(*p).unwrap_or_default();
            let path = [dir, child].concat();
            if child.ends_with(b"/") {
                collect_pages(&path, pages);
            } else {
                pages.push(path[GUIDE_PREFIX.len()..].to_vec());
            }
            p = p.add(1);
        }
        glib::g_strfreev_notify(children.cast());
    }
}

pub extern "C" fn user_guide_pages() -> *mut *mut c_char {
    let mut pages = Vec::new();
    collect_pages(GUIDE_PREFIX.as_bytes(), &mut pages);
    pages.sort();
    let refs: Vec<&[u8]> = pages.iter().map(Vec::as_slice).collect();
    glib::strv(&refs)
}

/// The directory of a page (g_path_get_dirname for these relative names)
fn dirname(page: &[u8]) -> &[u8] {
    let trimmed = &page[..page.iter().rposition(|&c| c != b'/').map_or(0, |e| e + 1)];
    match trimmed.iter().rposition(|&c| c == b'/') {
        None => b".",
        Some(slash) => {
            let d = &trimmed[..slash];
            let d = &d[..d.iter().rposition(|&c| c != b'/').map_or(0, |e| e + 1)];
            if d.is_empty() {
                b"/"
            } else {
                d
            }
        }
    }
}

/// path joined to the directory of page from, "." and ".." resolved, and
/// whether it climbs above docs/ (the extra ".." are dropped)
fn join_page(from: Option<&[u8]>, path: &[u8]) -> (Vec<u8>, bool) {
    let dir = from.map_or(&b"."[..], dirname);
    let joined = if dir == b"." { path.to_vec() } else { [dir, b"/", path].concat() };
    let mut out: Vec<&[u8]> = Vec::new();
    let mut above = false;
    for part in joined.split(|&c| c == b'/') {
        match part {
            b"" | b"." => {}
            b".." => {
                if out.pop().is_none() {
                    above = true;
                }
            }
            _ => out.push(part),
        }
    }
    (out.join(&b'/'), above)
}

fn page_exists(page: &[u8]) -> bool {
    let path = c(&[GUIDE_PREFIX.as_bytes(), page].concat());
    // SAFETY: path is a C string
    unsafe { g_resources_get_info(path.as_ptr(), 0, null_mut(), null_mut(), null_mut()) != 0 }
}

/// What href, written in page from, points to: the kind, the page (or the
/// action, or the path named) and the anchor
pub fn resolve_link(from: Option<&[u8]>, href: &[u8]) -> (c_int, Option<Vec<u8>>, Option<Vec<u8>>) {
    if href.is_empty() {
        return (LINK_NONE, None, None);
    }
    if href.starts_with(b"http://") || href.starts_with(b"https://") || href.starts_with(b"mailto:") {
        return (LINK_WEB, None, None);
    }
    let split = |s: &[u8]| -> (Vec<u8>, Option<Vec<u8>>) {
        match s.iter().position(|&c| c == b'#') {
            Some(h) => (s[..h].to_vec(), Some(s[h + 1..].to_vec()).filter(|a| !a.is_empty())),
            None => (s.to_vec(), None),
        }
    };
    if let Some(action) = href.strip_prefix(b"lookinfiles:") {
        let (name, anchor) = split(action);
        if name != b"diagnostics" && name != b"welcome" {
            return (LINK_NONE, None, None);
        }
        return (LINK_APP, Some(name), anchor);
    }
    let chref = c(href);
    // SAFETY: chref is a C string; the scheme returned is freed
    let scheme = unsafe { g_uri_parse_scheme(chref.as_ptr()) };
    if !scheme.is_null() {
        // file:, ftp:...
        // SAFETY: from g_uri_parse_scheme()
        unsafe { glib::g_free(scheme.cast()) };
        return (LINK_NONE, None, None);
    }
    let (path, anchor) = split(href);
    let (page, above) = if path.is_empty() {
        (from.map(<[u8]>::to_vec), false)
    } else if path[0] == b'/' {
        (None, false)
    } else {
        let (p, above) = join_page(from, &path);
        (Some(p), above)
    };
    match page {
        Some(p) if !above && page_exists(&p) => (LINK_PAGE, Some(p), anchor),
        p => (LINK_NONE, p, None),
    }
}

/// # Safety
/// `from` and `href` are NULL or C strings; the out pointers NULL or valid.
pub unsafe extern "C" fn user_guide_resolve_link(from: *const c_char, href: *const c_char, out_page: *mut *mut c_char, out_anchor: *mut *mut c_char) -> c_int {
    let (kind, page, anchor) = match cstr(href) {
        Some(h) => resolve_link(cstr(from), h),
        None => (LINK_NONE, None, None),
    };
    if !out_page.is_null() {
        *out_page = dup(page);
    }
    if !out_anchor.is_null() {
        *out_anchor = dup(anchor);
    }
    kind
}

/// Anchor of a heading as GitHub makes it
pub fn anchor(heading: &[u8]) -> Vec<u8> {
    let mut out = String::new();
    for ch in String::from_utf8_lossy(heading).chars() {
        let c = ch as u32;
        if ch == ' ' {
            out.push('-');
        // SAFETY: GLib Unicode tables
        } else if ch == '-' || ch == '_' || unsafe { g_unichar_isalnum(c) != 0 } {
            out.push(char::from_u32(unsafe { g_unichar_tolower(c) }).unwrap_or(ch));
        }
    }
    out.into_bytes()
}

/// # Safety
/// `heading` is NULL or a C string.
pub unsafe extern "C" fn user_guide_anchor(heading: *const c_char) -> *mut c_char {
    strdup(&anchor(cstr(heading).unwrap_or_default()))
}
