//! The user guide built into the binary (chrome/user_guide.rs)

use crate::glib::{self, Gboolean};
use gtk4::gio;
use std::ffi::{c_int, CStr};

/// The first page of the guide (its table of contents)
pub const USER_GUIDE_HOME: &CStr = c"user-guide/README.md";

/// Resource path of the pages (guide.gresource.xml, made by the Makefile)
const GUIDE_PREFIX: &str = "/org/lookin/guide/";
/// Translated pages: <lang>/<page> (docs/l10n/, see the Makefile)
const GUIDE_L10N_PREFIX: &str = "/org/lookin/guide-l10n/";

/// UserGuideLink: what a link of the guide points to
pub const USER_GUIDE_LINK_NONE: c_int = 0;
pub const USER_GUIDE_LINK_PAGE: c_int = 1;
pub const USER_GUIDE_LINK_WEB: c_int = 2;
pub const USER_GUIDE_LINK_APP: c_int = 3;
const LINK_NONE: c_int = USER_GUIDE_LINK_NONE;
const LINK_PAGE: c_int = USER_GUIDE_LINK_PAGE;
const LINK_WEB: c_int = USER_GUIDE_LINK_WEB;
const LINK_APP: c_int = USER_GUIDE_LINK_APP;

extern "C" {
    fn g_unichar_isalnum(c: u32) -> Gboolean;
    fn g_unichar_tolower(c: u32) -> u32;
}

/// A resource path as a string: up to a NUL, None if not UTF-8 (no
/// resource has such a name)
fn res_path(s: &[u8]) -> Option<&str> {
    std::str::from_utf8(glib::until_nul(s)).ok()
}

fn valid_name(name: Option<&[u8]>) -> bool {
    name.is_some_and(|n| !n.is_empty() && n[0] != b'/' && !n.windows(2).any(|w| w == b".."))
}

/// Valid UTF-8 text of the resource at path
fn read_resource(path: &[u8]) -> Option<Vec<u8>> {
    let bytes = gio::resources_lookup_data(res_path(path)?, gio::ResourceLookupFlags::NONE).ok()?;
    Some(glib::make_valid(&bytes))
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

/// The text of page, in the user's language when translated
pub fn read_localized(page: Option<&[u8]>) -> Option<Vec<u8>> {
    for lang in gtk4::glib::language_names() {
        let lang = lang.as_str().as_bytes();
        if lang == b"C" || lang == b"POSIX" {
            break; // the untranslated guide
        }
        if let Some(text) = read_in(page, Some(lang)) {
            return Some(text);
        }
    }
    read(page)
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

/// The pages under dir (a resource path ending in '/')
fn collect_pages(dir: &[u8], pages: &mut Vec<Vec<u8>>) {
    let Some(path) = res_path(dir) else { return };
    let Ok(children) = gio::resources_enumerate_children(path, gio::ResourceLookupFlags::NONE) else { return };
    for child in children {
        let child = child.as_str().as_bytes();
        let path = [dir, child].concat();
        if child.ends_with(b"/") {
            collect_pages(&path, pages);
        } else {
            pages.push(path[GUIDE_PREFIX.len()..].to_vec());
        }
    }
}

/// Every page of the guide, sorted
pub fn pages() -> Vec<Vec<u8>> {
    let mut pages = Vec::new();
    collect_pages(GUIDE_PREFIX.as_bytes(), &mut pages);
    pages.sort();
    pages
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
    let path = [GUIDE_PREFIX.as_bytes(), page].concat();
    res_path(&path).is_some_and(|p| gio::resources_get_info(p, gio::ResourceLookupFlags::NONE).is_ok())
}

/// Whether uri starts with a scheme, as g_uri_parse_scheme() reads it
/// (RFC 3986: a letter, then letters, digits, "+", "-" or ".", then ":")
fn has_scheme(uri: &[u8]) -> bool {
    let uri = glib::until_nul(uri);
    if !uri.first().is_some_and(u8::is_ascii_alphabetic) {
        return false;
    }
    let end = uri.iter().position(|c| !(c.is_ascii_alphanumeric() || b"+-.".contains(c)));
    end.is_some_and(|e| uri[e] == b':')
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
    if has_scheme(href) {
        // file:, ftp:...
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

/// g_unichar_isalnum()
fn is_alnum(c: u32) -> bool {
    // SAFETY: GLib's Unicode tables, any value
    unsafe { g_unichar_isalnum(c) != 0 }
}

/// g_unichar_tolower()
fn to_lower(c: u32) -> u32 {
    // SAFETY: GLib's Unicode tables, any value
    unsafe { g_unichar_tolower(c) }
}

/// Anchor of a heading as GitHub makes it
pub fn anchor(heading: &[u8]) -> Vec<u8> {
    let mut out = String::new();
    for ch in String::from_utf8_lossy(heading).chars() {
        let c = ch as u32;
        if ch == ' ' {
            out.push('-');
        } else if ch == '-' || ch == '_' || is_alnum(c) {
            out.push(char::from_u32(to_lower(c)).unwrap_or(ch));
        }
    }
    out.into_bytes()
}
