//! The environments of a LaTeX text (src/latex/latex_edit.h)

use crate::glib::{strdup, Gboolean};
use std::ffi::c_char;

const NAME_MAX_LEN: usize = 64;

/// LatexEnvToken: byte offsets
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LatexEnvToken {
    pub begin: Gboolean,
    pub start: usize,
    pub end: usize,
    pub name_start: usize,
    pub name_end: usize,
}

#[derive(Clone, Copy)]
struct Token {
    tok: LatexEnvToken,
    partner: Option<usize>,
}

pub fn valid_name(name: &[u8]) -> bool {
    !name.is_empty() && name.len() <= NAME_MAX_LEN && name.iter().all(|&c| c.is_ascii_alphanumeric() || b"*@-:_".contains(&c))
}

fn is_verbatim(name: &[u8]) -> bool {
    const NAMES: [&[u8]; 10] =
        [b"verbatim", b"verbatim*", b"Verbatim", b"Verbatim*", b"BVerbatim", b"lstlisting", b"minted", b"comment", b"filecontents", b"filecontents*"];
    NAMES.contains(&name)
}

/// A \begin{name} / \end{name} at p (its backslash)
fn read_token(text: &[u8], p: usize) -> Option<LatexEnvToken> {
    let mut q = p + 1;
    let begin = if text[q..].starts_with(b"begin") {
        q += 5;
        true
    } else if text[q..].starts_with(b"end") {
        q += 3;
        false
    } else {
        return None;
    };
    if text.get(q).is_some_and(u8::is_ascii_alphabetic) {
        return None; // \beginx, \endgraf
    }
    while matches!(text.get(q), Some(b' ' | b'\t')) {
        q += 1;
    }
    if text.get(q) != Some(&b'{') {
        return None;
    }
    let name = q + 1;
    let mut close = name;
    while close < text.len() && close - name <= NAME_MAX_LEN && !b"}{\\\n%".contains(&text[close]) {
        close += 1;
    }
    if text.get(close) != Some(&b'}') {
        return None;
    }
    Some(LatexEnvToken { begin: begin as Gboolean, start: p, end: close + 1, name_start: name, name_end: close })
}

fn name<'a>(text: &'a [u8], t: &LatexEnvToken) -> &'a [u8] {
    &text[t.name_start..t.name_end]
}

/// g_strstr_len(): the first needle in hay, which ends at a NUL byte
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    let hay = &hay[..hay.iter().position(|&c| c == 0).unwrap_or(hay.len())];
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Every token of text, paired
fn tokens_of(text: &[u8]) -> Vec<Token> {
    let len = text.len();
    let mut out: Vec<Token> = Vec::new();
    let mut open: Vec<usize> = Vec::new(); // the \begin still open
    let mut p = 0;
    while p < len {
        let c = text[p];
        if c == b'%' {
            p = text[p..].iter().position(|&c| c == b'\n').map_or(len, |n| p + n);
            continue;
        }
        if c != b'\\' {
            p += 1;
            continue;
        }
        let Some(tok) = read_token(text, p) else {
            p += 2; // \% \\ \{ ...
            continue;
        };
        let index = out.len();
        out.push(Token { tok, partner: None });
        p = tok.end;
        if tok.begin != 0 {
            open.push(index);
            let n = name(text, &tok);
            if is_verbatim(n) {
                // Only its own \end counts inside
                let end = [b"\\end{", n, b"}"].concat();
                p = find(&text[p..], &end).map_or(len, |f| p + f);
            }
            continue;
        }
        // An \end closes the innermost open \begin of its name; the ones
        // opened after it are left open
        if let Some(i) = open.iter().rposition(|&b| name(text, &out[b].tok) == name(text, &tok)) {
            let b = open[i];
            out[b].partner = Some(index);
            out[index].partner = Some(b);
            open.truncate(i);
        }
    }
    out
}

pub fn token_at(text: &[u8], offset: usize, name_only: bool) -> Option<LatexEnvToken> {
    if offset > text.len() {
        return None;
    }
    // The token is on the line of offset: read from the start of that line
    let ls = text[..offset].iter().rposition(|&c| c == b'\n').map_or(0, |n| n + 1);
    let le = text[offset..].iter().position(|&c| c == b'\n').map_or(text.len(), |n| offset + n);
    let mut p = ls;
    while p < le {
        if text[p] == b'%' && (p == ls || text[p - 1] != b'\\') {
            break;
        }
        if text[p] == b'\\' {
            if let Some(t) = read_token(text, p) {
                let (from, to) = if name_only { (t.name_start, t.name_end) } else { (t.start, t.end) };
                if offset >= from && offset <= to {
                    return Some(t);
                }
                p = t.end - 1;
            } else {
                p += 1;
            }
        }
        p += 1;
    }
    None
}

/// Index of the innermost environment around offset
fn enclosing(toks: &[Token], offset: usize) -> Option<usize> {
    let mut best = None;
    for (i, t) in toks.iter().enumerate() {
        if t.tok.start >= offset {
            break;
        }
        if t.tok.begin == 0 || offset < t.tok.end {
            continue;
        }
        if t.partner.is_some_and(|e| toks[e].tok.end < offset) {
            continue;
        }
        best = Some(i); // the last one that holds offset is the innermost
    }
    best
}

/// After an argument list "[..]{..}..." from p up to stop (white space too)
fn only_arguments(text: &[u8], mut p: usize, stop: usize) -> bool {
    let mut depth = 0;
    let mut open = 0u8;
    while p < stop {
        let c = text[p];
        if depth == 0 {
            if matches!(c, b' ' | b'\t' | b'\r') {
                p += 1;
                continue;
            }
            if c != b'[' && c != b'{' {
                return false;
            }
            open = c;
            depth = 1;
        } else if c == b'\\' {
            p += 1;
        } else if c == open {
            depth += 1;
        } else if c == if open == b'[' { b']' } else { b'}' } {
            depth -= 1;
        }
        p += 1;
    }
    depth == 0
}

pub fn env_to_close(text: &[u8], offset: usize) -> Option<Vec<u8>> {
    if offset > text.len() {
        return None;
    }
    let ls = text[..offset].iter().rposition(|&c| c == b'\n').map_or(0, |n| n + 1);
    let toks = tokens_of(text);
    let mut found = None;
    for (i, t) in toks.iter().enumerate() {
        if t.tok.start < ls {
            continue;
        }
        if t.tok.end > offset {
            break;
        }
        // The last \begin of the line before offset, open, then arguments only
        if t.tok.begin != 0 && t.partner.is_none() && only_arguments(text, t.tok.end, offset) && toks.get(i + 1).map_or(true, |n| n.tok.start >= offset) {
            let n = name(text, &t.tok);
            // g_strndup() stops at a NUL byte
            let n = &n[..n.iter().position(|&c| c == 0).unwrap_or(n.len())];
            found = valid_name(n).then(|| n.to_vec());
        }
    }
    found
}

unsafe fn text_of<'a>(text: *const c_char, len: usize) -> Option<&'a [u8]> {
    if text.is_null() {
        None
    } else if len == 0 {
        Some(&[])
    } else {
        Some(std::slice::from_raw_parts(text.cast(), len))
    }
}

/// # Safety
/// `name` is NULL, or a C string when len < 0, else holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn latex_edit_valid_name(name: *const c_char, len: isize) -> Gboolean {
    let bytes = if len < 0 { crate::glib::cstr(name) } else { text_of(name, len as usize) };
    bytes.is_some_and(valid_name) as Gboolean
}

/// # Safety
/// `text` is NULL or holds len bytes; `token` is valid.
#[no_mangle]
pub unsafe extern "C" fn latex_edit_token_at(text: *const c_char, len: usize, offset: usize, name_only: Gboolean, token: *mut LatexEnvToken) -> Gboolean {
    match text_of(text, len).and_then(|t| token_at(t, offset, name_only != 0)) {
        Some(t) => {
            *token = t;
            1
        }
        None => 0,
    }
}

/// # Safety
/// `text` is NULL or holds len bytes; `token` is NULL or valid; `partner` is valid.
#[no_mangle]
pub unsafe extern "C" fn latex_edit_partner(text: *const c_char, len: usize, token: *const LatexEnvToken, partner: *mut LatexEnvToken) -> Gboolean {
    let (Some(text), Some(token)) = (text_of(text, len), token.as_ref()) else { return 0 };
    let toks = tokens_of(text);
    match toks.iter().find(|t| t.tok.start == token.start).and_then(|t| t.partner) {
        Some(p) => {
            *partner = toks[p].tok;
            1
        }
        None => 0,
    }
}

/// # Safety
/// `text` is NULL or holds len bytes; `begin`, `end` and `closed` are valid.
#[no_mangle]
pub unsafe extern "C" fn latex_edit_enclosing(text: *const c_char, len: usize, offset: usize, begin: *mut LatexEnvToken, end: *mut LatexEnvToken, closed: *mut Gboolean) -> Gboolean {
    let Some(text) = text_of(text, len).filter(|_| offset <= len) else { return 0 };
    let toks = tokens_of(text);
    let Some(best) = enclosing(&toks, offset) else { return 0 };
    let b = &toks[best];
    *begin = b.tok;
    *closed = b.partner.is_some() as Gboolean;
    if let Some(p) = b.partner {
        *end = toks[p].tok;
    }
    1
}

/// # Safety
/// `text` is NULL or holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn latex_edit_env_to_close(text: *const c_char, len: usize, offset: usize) -> *mut c_char {
    text_of(text, len).and_then(|t| env_to_close(t, offset)).map_or(std::ptr::null_mut(), |n| strdup(&n))
}
