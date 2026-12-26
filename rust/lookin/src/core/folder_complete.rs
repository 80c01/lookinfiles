//! Folder field completion helpers (core/folder_complete.rs)

#![forbid(unsafe_code)]

use crate::glib::casefold;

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

pub fn name_score(name: &[u8], prefix: &[u8]) -> Option<i32> {
    if name.first() == Some(&b'.') && prefix.first() != Some(&b'.') {
        return None;
    }
    if name.starts_with(prefix) {
        return Some(2);
    }
    let (n, p) = (casefold(name), casefold(prefix));
    if n.starts_with(&p) {
        Some(1)
    } else if find_sub(&n, &p) {
        Some(0)
    } else {
        None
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
