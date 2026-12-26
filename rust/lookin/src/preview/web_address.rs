//! Address bar text to URI (src/preview/web_address.h)

use crate::glib::{self, cstr, Gboolean};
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
    ::glib::filename_to_uri(glib::path_from_bytes(glib::until_nul(path)), None).ok().map(|u| u.as_bytes().to_vec())
}

fn search(t: &[u8]) -> Vec<u8> {
    let q = ::glib::Uri::escape_string(&String::from_utf8_lossy(glib::until_nul(t)), None, false);
    [SEARCH, q.as_bytes()].concat()
}

/// The URI for the text of the address bar, or None when it is empty
pub fn web_address_to_uri(text: &[u8]) -> Option<Vec<u8>> {
    let start = text.iter().position(|&c| !crate::glib::is_space(c))?;
    let end = text.iter().rposition(|&c| !crate::glib::is_space(c)).map_or(start, |e| e + 1);
    let t = &text[start..end];
    let uri = if has_scheme(t) {
        Some(t.to_vec())
    } else if t[0] == b'/' || t.starts_with(b"~/") || t == b"~" {
        let path = if t[0] == b'~' {
            let home = ::glib::home_dir();
            glib::path_bytes(&home.join(glib::path_from_bytes(t[1..].strip_prefix(b"/").unwrap_or(&t[1..]))))
                .into_owned()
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

/// Whether the URI is a web page (http or https)
pub fn web_address_is_web(uri: &[u8]) -> bool {
    uri.get(..7).is_some_and(|p| p.eq_ignore_ascii_case(b"http://"))
        || uri.get(..8).is_some_and(|p| p.eq_ignore_ascii_case(b"https://"))
}

/// Whether the web view shows the URI itself (a URI without a scheme too)
/// rather than handing it to another application
pub fn web_address_shown(uri: &[u8]) -> bool {
    // The scheme is ASCII: the text up to the first ':' is enough
    let head = &uri[..uri.iter().position(|&c| c == b':').map_or(uri.len(), |c| c + 1)];
    let Some(scheme) = std::str::from_utf8(head).ok().and_then(::glib::Uri::peek_scheme) else { return true };
    ["http", "https", "file", "about", "data", "blob"].contains(&scheme.as_str())
}

/// web_address_shown() for the C web engines (NULL is shown)
#[export_name = "web_address_shown"]
extern "C" fn web_address_shown_c(uri: *const c_char) -> Gboolean {
    // SAFETY: the engines give NULL or a C string
    unsafe { cstr(uri) }.is_none_or(web_address_shown) as Gboolean
}
