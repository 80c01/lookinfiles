//! HTML text helpers (src/markup/html_text.h)

use crate::glib::{self, c_isspace as is_space, cstr, strdup};
use std::ffi::{c_char, c_void};

/// Named entities (HTML names are case-sensitive: &Delta; is not &delta;)
const ENTITIES: &[(&str, &str)] = &[
    // XML / Basic
    ("amp", "&"),
    ("lt", "<"),
    ("gt", ">"),
    ("quot", "\""),
    ("apos", "'"),
    // Spaces
    ("nbsp", "\u{a0}"),
    ("ensp", "\u{2002}"),
    ("emsp", "\u{2003}"),
    ("thinsp", "\u{2009}"),
    // Punctuation & Typography
    ("mdash", "—"),
    ("ndash", "–"),
    ("hellip", "…"),
    ("bull", "•"),
    ("middot", "·"),
    ("copy", "©"),
    ("reg", "®"),
    ("trade", "™"),
    ("euro", "€"),
    ("pound", "£"),
    ("yen", "¥"),
    ("cent", "¢"),
    ("deg", "°"),
    ("plusmn", "±"),
    ("times", "×"),
    ("divide", "÷"),
    ("minus", "−"),
    ("lsquo", "‘"),
    ("rsquo", "’"),
    ("ldquo", "“"),
    ("rdquo", "”"),
    ("laquo", "«"),
    ("raquo", "»"),
    ("check", "✓"),
    ("cross", "✗"),
    ("star", "★"),
    ("heart", "♥"),
    ("sect", "§"),
    ("para", "¶"),
    ("dagger", "†"),
    ("Dagger", "‡"),
    ("permil", "‰"),
    ("lowast", "∗"),
    // Math & Logic
    ("ge", "≥"),
    ("le", "≤"),
    ("ne", "≠"),
    ("approx", "≈"),
    ("equiv", "≡"),
    ("infin", "∞"),
    ("empty", "∅"),
    ("sum", "∑"),
    ("prod", "∏"),
    ("radic", "√"),
    ("part", "∂"),
    ("int", "∫"),
    ("nabla", "∇"),
    ("isin", "∈"),
    ("notin", "∉"),
    // Arrows
    ("larr", "←"),
    ("rarr", "→"),
    ("uarr", "↑"),
    ("darr", "↓"),
    ("harr", "↔"),
    ("lArr", "⇐"),
    ("rArr", "⇒"),
    ("hArr", "⇔"),
    // Greek Letters
    ("alpha", "α"),
    ("beta", "β"),
    ("gamma", "γ"),
    ("delta", "δ"),
    ("epsilon", "ε"),
    ("theta", "θ"),
    ("lambda", "λ"),
    ("mu", "μ"),
    ("pi", "π"),
    ("sigma", "σ"),
    ("omega", "ω"),
    ("Delta", "Δ"),
    ("Omega", "Ω"),
    ("Sigma", "Σ"),
    ("Pi", "Π"),
];

/// Exact name first, then any case (&AMP; and the like in hand-written files)
fn decode_named(name: &[u8]) -> Option<&'static str> {
    ENTITIES
        .iter()
        .find(|(e, _)| e.as_bytes() == name)
        .or_else(|| ENTITIES.iter().find(|(e, _)| e.as_bytes().eq_ignore_ascii_case(name)))
        .map(|(_, t)| *t)
}

/// The entity at the start of s (its '&'): what to append and the bytes
/// it takes. An unknown or unclosed entity is copied as is.
pub fn entity(s: &[u8]) -> (Vec<u8>, usize) {
    let Some(semi) = s.iter().position(|&c| c == b';').filter(|&n| n <= 12) else { return (b"&".to_vec(), 1) };
    let name = &s[1..semi];
    if name.first() == Some(&b'#') {
        let (v, _) = if matches!(name.get(1), Some(b'x' | b'X')) { glib::ascii_strtoull(&s[3..], 16) } else { glib::ascii_strtoull(&s[2..], 10) };
        // (gunichar) cast, then g_unichar_validate()
        if let Some(c) = char::from_u32(v as u32).filter(|&c| c != '\0') {
            return (c.to_string().into_bytes(), semi + 1);
        }
    } else if let Some(d) = decode_named(name) {
        return (d.as_bytes().to_vec(), semi + 1);
    }
    (s[..=semi].to_vec(), semi + 1)
}

/// Value of attribute attr (any case) in a tag, quoted or not
pub fn attr(tag: &[u8], attr: &[u8]) -> Option<Vec<u8>> {
    let mut p = 0;
    while p < tag.len() && tag[p] != b'>' {
        let starts = p == 0 || is_space(tag[p - 1]);
        if starts && tag[p..].len() >= attr.len() && tag[p..p + attr.len()].eq_ignore_ascii_case(attr) {
            let mut eq = p + attr.len();
            while matches!(tag.get(eq), Some(b' ' | b'\t')) {
                eq += 1;
            }
            if tag.get(eq) == Some(&b'=') {
                eq += 1;
                while matches!(tag.get(eq), Some(b' ' | b'\t')) {
                    eq += 1;
                }
                match tag.get(eq) {
                    Some(&q) if q == b'"' || q == b'\'' => {
                        if let Some(end) = tag[eq + 1..].iter().position(|&c| c == q) {
                            return Some(tag[eq + 1..eq + 1 + end].to_vec());
                        }
                    }
                    _ => {
                        let n = tag[eq..].iter().take_while(|&&c| !is_space(c) && c != b'>' && c != b'/').count();
                        return Some(tag[eq..eq + n].to_vec());
                    }
                }
            }
        }
        p += 1;
    }
    None
}

/// The first needle in haystack, any ASCII case, starting at or before
/// limit - needle.len() (limit: an offset; None: the end)
pub fn find_case(haystack: &[u8], needle: &[u8], limit: Option<isize>) -> Option<usize> {
    let mut h = 0;
    while h < haystack.len() && limit.map_or(true, |l| (h + needle.len()) as isize <= l) {
        if haystack[h..].len() >= needle.len() && haystack[h..h + needle.len()].eq_ignore_ascii_case(needle) {
            return Some(h);
        }
        h += 1;
    }
    None
}

/// src without its tags, entities decoded, white space folded
pub fn strip(src: &[u8]) -> Vec<u8> {
    let mut res = Vec::with_capacity(src.len());
    let mut p = 0;
    let mut last_space = true;
    while p < src.len() {
        let c = src[p];
        if c == b'<' {
            p = src[p..].iter().position(|&c| c == b'>').map_or(p + 1, |n| p + n + 1);
            continue;
        }
        if c == b'&' {
            let (text, n) = entity(&src[p..]);
            res.extend_from_slice(&text);
            p += n;
            last_space = false;
            continue;
        }
        if is_space(c) {
            if !last_space {
                res.push(b' ');
                last_space = true;
            }
            p += 1;
            continue;
        }
        res.push(c);
        last_space = false;
        p += 1;
    }
    if res.last() == Some(&b' ') {
        res.pop();
    }
    res
}

/// Language of a code tag from class="language-x" or class="lang-x"
pub fn code_lang(tag: &[u8]) -> Option<Vec<u8>> {
    let cls = attr(tag, b"class")?;
    let mut p = 0;
    while p < cls.len() {
        // (the C code skipped only spaces and tabs here and looped forever
        // on another blank: every blank is skipped)
        while p < cls.len() && is_space(cls[p]) {
            p += 1;
        }
        let rest = &cls[p..];
        if rest.starts_with(b"language-") || rest.starts_with(b"lang-") {
            let lstart = p + rest.iter().position(|&c| c == b'-').unwrap_or(0) + 1;
            let n = cls[lstart..].iter().take_while(|&&c| !is_space(c) && c != b'"' && c != b'\'').count();
            if n > 0 {
                return Some(cls[lstart..lstart + n].to_vec());
            }
        }
        while p < cls.len() && !is_space(cls[p]) {
            p += 1;
        }
    }
    None
}

/// content of <meta name="name"> (or property="name"), any case
pub fn meta(html: &[u8], name: &[u8]) -> Option<Vec<u8>> {
    let mut p = 0;
    while let Some(at) = find_case(&html[p..], b"<meta", None).map(|n| p + n) {
        let gt = at + html[at..].iter().position(|&c| c == b'>')?;
        let tag = &html[at..=gt];
        let mname = attr(tag, b"name").or_else(|| attr(tag, b"property"));
        if mname.is_some_and(|m| m.eq_ignore_ascii_case(name)) {
            return attr(tag, b"content");
        }
        p = gt + 1;
    }
    None
}

extern "C" {
    fn g_string_append_len(string: *mut c_void, val: *const c_char, len: isize) -> *mut c_void;
}

fn dup(v: Option<Vec<u8>>) -> *mut c_char {
    v.map_or(std::ptr::null_mut(), |v| strdup(&v))
}

/// # Safety
/// `out` is a GString; `*ptr` points to '&' in a C string.
#[no_mangle]
pub unsafe extern "C" fn html_text_append_entity(out: *mut c_void, ptr: *mut *const c_char) {
    let s = cstr(*ptr).unwrap_or_default();
    let (text, n) = entity(s);
    g_string_append_len(out, text.as_ptr().cast(), text.len() as isize);
    *ptr = (*ptr).add(n);
}

/// # Safety
/// `tag_str` and `attr_name` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn html_text_attr(tag_str: *const c_char, attr_name: *const c_char) -> *mut c_char {
    match (cstr(tag_str), cstr(attr_name)) {
        (Some(t), Some(a)) => dup(attr(t, a)),
        _ => std::ptr::null_mut(),
    }
}

/// # Safety
/// `haystack` and `needle` are NULL or C strings; `limit` is NULL or a
/// pointer into haystack.
#[no_mangle]
pub unsafe extern "C" fn html_text_find_case(haystack: *const c_char, needle: *const c_char, limit: *const c_char) -> *const c_char {
    let (Some(h), Some(n)) = (cstr(haystack), cstr(needle)) else { return std::ptr::null() };
    let limit = (!limit.is_null()).then(|| limit as isize - haystack as isize);
    find_case(h, n, limit).map_or(std::ptr::null(), |i| haystack.add(i))
}

/// # Safety
/// `src` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn html_text_strip(src: *const c_char) -> *mut c_char {
    strdup(&cstr(src).map(strip).unwrap_or_default())
}

/// # Safety
/// `tag_str` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn html_text_code_lang(tag_str: *const c_char) -> *mut c_char {
    dup(cstr(tag_str).and_then(code_lang))
}

/// # Safety
/// `html` and `name` are C strings (NULL html: none).
#[no_mangle]
pub unsafe extern "C" fn html_text_meta(html: *const c_char, name: *const c_char) -> *mut c_char {
    match (cstr(html), cstr(name)) {
        (Some(h), Some(n)) => dup(meta(h, n)),
        _ => std::ptr::null_mut(),
    }
}
