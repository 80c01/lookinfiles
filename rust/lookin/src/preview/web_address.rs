//! Address bar text to URI (src/preview/web_address.h)

use crate::glib::{self, cstr, cstring, Gboolean};
use std::ffi::c_char;

/// WEB_ADDRESS_SEARCH
const SEARCH: &[u8] = b"https://duckduckgo.com/?q=";
/// "name:" schemes without "//" kept as typed
const PLAIN_SCHEMES: [&[u8]; 4] = [b"about", b"data", b"file", b"mailto"];

/// A scheme followed by "://", or one of PLAIN_SCHEMES
fn has_scheme(text: &[u8]) -> bool {
    let Some(colon) = text.iter().position(|&c| c == b':') else { return false };
    if colon == 0 || !text[..colon].iter().all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.')) {
        return false;
    }
    text[colon..].starts_with(b"://") || PLAIN_SCHEMES.iter().any(|s| text[..colon].eq_ignore_ascii_case(s))
}

/// The host part of "host[:port][/path]"
fn host_of(text: &[u8]) -> &[u8] {
    let n = text.iter().position(|c| b":/?#".contains(c)).unwrap_or(text.len());
    &text[..n]
}

fn is_ipv4(host: &[u8]) -> bool {
    let (mut dots, mut digits) = (0, 0);
    for &c in host {
        if c == b'.' {
            if digits == 0 {
                return false;
            }
            dots += 1;
            digits = 0;
        } else if c.is_ascii_digit() {
            digits += 1;
            if digits > 3 {
                return false;
            }
        } else {
            return false;
        }
    }
    dots == 3 && digits > 0
}

/// A host name: letters, digits, '-' and '.', with a dot (or localhost)
fn looks_like_host(host: &[u8]) -> bool {
    if host.is_empty() {
        return false;
    }
    if host.eq_ignore_ascii_case(b"localhost") {
        return true;
    }
    if host[0] == b'.' || host[host.len() - 1] == b'.' {
        return false;
    }
    host.iter().all(|&c| c == b'.' || c.is_ascii_alphanumeric() || c == b'-') && host.contains(&b'.')
}

fn file_uri(path: &[u8]) -> Option<Vec<u8>> {
    let p = cstring(path);
    // SAFETY: a C string; GLib returns a new string or NULL
    unsafe { glib::take(glib::g_filename_to_uri(p.as_ptr(), std::ptr::null(), std::ptr::null_mut())) }
}

fn search(t: &[u8]) -> Vec<u8> {
    let s = cstring(t);
    // SAFETY: a C string; GLib returns a new string
    let q = unsafe { glib::take(glib::g_uri_escape_string(s.as_ptr(), std::ptr::null(), 0)) }.unwrap_or_default();
    [SEARCH, &q].concat()
}

/// The URI for text, or None when it is empty
pub fn to_uri(text: &[u8]) -> Option<Vec<u8>> {
    let start = text.iter().position(|&c| !crate::glib::is_space(c))?;
    let end = text.iter().rposition(|&c| !crate::glib::is_space(c)).map_or(start, |e| e + 1);
    let t = &text[start..end];
    let uri = if has_scheme(t) {
        Some(t.to_vec())
    } else if t[0] == b'/' || t.starts_with(b"~/") || t == b"~" {
        let path = if t[0] == b'~' {
            let home = glib::path_from_bytes(&glib::static_str(unsafe { glib::g_get_home_dir() }));
            glib::path_bytes(&home.join(glib::path_from_bytes(t[1..].strip_prefix(b"/").unwrap_or(&t[1..])))).into_owned()
        } else {
            t.to_vec()
        };
        file_uri(&path)
    } else if !t.iter().any(|&c| c == b' ' || c == b'\t') {
        let host = host_of(t);
        if host.eq_ignore_ascii_case(b"localhost") || is_ipv4(host) {
            Some([b"http://", t].concat())
        } else if looks_like_host(host) {
            Some([b"https://", t].concat())
        } else {
            None
        }
    } else {
        None
    };
    Some(uri.unwrap_or_else(|| search(t)))
}

/// # Safety
/// `text` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn web_address_to_uri(text: *const c_char) -> *mut c_char {
    cstr(text).and_then(to_uri).map_or(std::ptr::null_mut(), |u| glib::strdup(&u))
}

/// # Safety
/// `uri` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn web_address_is_web(uri: *const c_char) -> Gboolean {
    cstr(uri).is_some_and(|u| {
        u.get(..7).is_some_and(|p| p.eq_ignore_ascii_case(b"http://")) || u.get(..8).is_some_and(|p| p.eq_ignore_ascii_case(b"https://"))
    }) as Gboolean
}

/// # Safety
/// `uri` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn web_address_shown(uri: *const c_char) -> Gboolean {
    if uri.is_null() {
        return 1;
    }
    let Some(scheme) = cstr(glib::g_uri_peek_scheme(uri)) else { return 1 };
    [&b"http"[..], b"https", b"file", b"about", b"data", b"blob"].contains(&scheme) as Gboolean
}
