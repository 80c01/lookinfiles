//! Folder field completion helpers (src/core/folder_complete.h)

use crate::glib::{casefold, cstr, strdup, Gboolean};
use std::ffi::{c_char, c_int};

fn rfind(s: &[u8], c: u8) -> Option<usize> {
    s.iter().rposition(|&b| b == c)
}

fn find_sub(hay: &[u8], needle: &[u8]) -> bool {
    needle.is_empty() || hay.windows(needle.len()).any(|w| w == needle)
}

/// The folder to list and the start of the name typed, or None
pub fn split(text: &[u8], home: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let tilde = text.first() == Some(&b'~') && matches!(text.get(1), None | Some(b'/'));
    if text.first() != Some(&b'/') && !tilde {
        return None;
    }
    if tilde && text.len() == 1 {
        return Some((home.to_vec(), Vec::new())); // "~": the home folder's entries
    }
    let slash = rfind(text, b'/')?;
    let mut head = text[..slash].to_vec();
    if tilde {
        head = [home, &head[1..]].concat();
    }
    if head.is_empty() {
        head = b"/".to_vec();
    }
    Some((head, text[slash + 1..].to_vec()))
}

pub fn join(text: Option<&[u8]>, name: &[u8]) -> Vec<u8> {
    if text == Some(b"~") {
        return [b"~/", name].concat();
    }
    match text.and_then(|t| rfind(t, b'/').map(|s| &t[..=s])) {
        Some(head) => [head, name].concat(),
        None => name.to_vec(),
    }
}

pub fn name_score(name: &[u8], prefix: &[u8]) -> c_int {
    if name.first() == Some(&b'.') && prefix.first() != Some(&b'.') {
        return -1;
    }
    if name.starts_with(prefix) {
        return 2;
    }
    let (n, p) = (casefold(name), casefold(prefix));
    if n.starts_with(&p) {
        1
    } else if find_sub(&n, &p) {
        0
    } else {
        -1
    }
}

pub fn is_python(name: &[u8]) -> bool {
    let rest = if let Some(r) = name.strip_prefix(b"python") {
        r
    } else if let Some(r) = name.strip_prefix(b"pypy") {
        r
    } else {
        return false;
    };
    let mut rest = rest;
    while let Some(&c) = rest.first() {
        if !(c.is_ascii_digit() || c == b'.') {
            break;
        }
        if rest.eq_ignore_ascii_case(b".exe") {
            return true;
        }
        rest = &rest[1..];
    }
    rest.is_empty() || rest.eq_ignore_ascii_case(b".exe")
}

pub fn tilde(path: &[u8], home: Option<&[u8]>) -> Vec<u8> {
    if let Some(home) = home {
        let n = home.len();
        if n > 1 && path.starts_with(home) && matches!(path.get(n), None | Some(b'/')) {
            return [b"~", &path[n..]].concat();
        }
    }
    path.to_vec()
}

/// # Safety
/// `text` and `home` are NULL or C strings; `dir` and `prefix` are valid.
#[no_mangle]
pub unsafe extern "C" fn folder_complete_split(text: *const c_char, home: *const c_char, dir: *mut *mut c_char, prefix: *mut *mut c_char) -> Gboolean {
    let Some(text) = cstr(text) else { return 0 };
    match split(text, cstr(home).unwrap_or_default()) {
        Some((d, p)) => {
            *dir = strdup(&d);
            *prefix = strdup(&p);
            1
        }
        None => 0,
    }
}

/// # Safety
/// `text` is NULL or a C string; `name` a C string.
#[no_mangle]
pub unsafe extern "C" fn folder_complete_join(text: *const c_char, name: *const c_char) -> *mut c_char {
    strdup(&join(cstr(text), cstr(name).unwrap_or_default()))
}

/// # Safety
/// `name` and `prefix` are C strings.
#[no_mangle]
pub unsafe extern "C" fn folder_complete_name_score(name: *const c_char, prefix: *const c_char) -> c_int {
    name_score(cstr(name).unwrap_or_default(), cstr(prefix).unwrap_or_default())
}

/// # Safety
/// `name` is a C string.
#[no_mangle]
pub unsafe extern "C" fn folder_complete_is_python(name: *const c_char) -> Gboolean {
    is_python(cstr(name).unwrap_or_default()) as Gboolean
}

/// # Safety
/// `path` is a C string, `home` NULL or one.
#[no_mangle]
pub unsafe extern "C" fn folder_complete_tilde(path: *const c_char, home: *const c_char) -> *mut c_char {
    strdup(&tilde(cstr(path).unwrap_or_default(), cstr(home)))
}
