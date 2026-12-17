//! Vim regular expressions translated to GRegex (PCRE) (src/vim/vim_regex.h)

use super::vim_text::{at_offset, buf_slice, byte, end_of, get_char, index_to_offset, next, offset_to_index, push_char, start_of, It};
use crate::glib::{cstr, cstring, strdup, Gboolean};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;

const MAGIC_VERY_NO: u8 = 0;
const MAGIC_NO: u8 = 1;
const MAGIC_ON: u8 = 2;
const MAGIC_VERY: u8 = 3;

/// Is c (escaped or not) an operator at this magic level?
fn is_special(c: u32, escaped: bool, level: u8) -> bool {
    if c < 128 && b"()|{}+?=@<>".contains(&(c as u8)) {
        return if level == MAGIC_VERY { !escaped } else { escaped };
    }
    if c < 128 && b".*[~".contains(&(c as u8)) {
        return if level >= MAGIC_ON { !escaped } else { escaped };
    }
    false
}

fn append_literal(out: &mut Vec<u8>, c: u32) {
    // strchr() also finds the terminating NUL: c == 0 is escaped too
    if c < 128 && (c == 0 || b"\\^$.|?*+()[]{}/".contains(&(c as u8))) {
        out.push(b'\\');
    }
    push_char(out, c);
}

/// Copy a [...] collection starting at q ('[' already consumed); returns
/// the position after ']' or None when unterminated
fn copy_collection(p: &[u8], mut q: usize, out: &mut Vec<u8>) -> Option<usize> {
    let mut cls = vec![b'['];
    if byte(p, q) == b'^' {
        cls.push(b'^');
        q += 1;
    }
    if byte(p, q) == b']' {
        cls.extend_from_slice(b"\\]");
        q += 1;
    }
    while byte(p, q) != 0 && byte(p, q) != b']' {
        if byte(p, q) == b'[' && byte(p, q + 1) == b':' {
            if let Some(end) = p[q..].windows(2).position(|w| w == b":]").map(|e| e + q) {
                cls.extend_from_slice(&p[q..end + 2]);
                q = end + 2;
                continue;
            }
        }
        if byte(p, q) == b'\\' && byte(p, q + 1) != 0 {
            let e = p[q + 1];
            match e {
                b'n' => cls.extend_from_slice(b"\\n"),
                b't' => cls.extend_from_slice(b"\\t"),
                b'e' => cls.extend_from_slice(b"\\x1b"),
                b'r' => cls.extend_from_slice(b"\\r"),
                b'\\' => cls.extend_from_slice(b"\\\\"),
                b']' => cls.extend_from_slice(b"\\]"),
                b'^' => cls.extend_from_slice(b"\\^"),
                b'-' => cls.extend_from_slice(b"\\-"),
                b'd' => cls.extend_from_slice(b"0-9"),
                _ => {
                    cls.extend_from_slice(b"\\\\");
                    cls.push(e);
                }
            }
            q += 2;
            continue;
        }
        if byte(p, q) == b'[' {
            cls.extend_from_slice(b"\\[");
            q += 1;
            continue;
        }
        cls.push(p[q]);
        q += 1;
    }
    if byte(p, q) != b']' {
        return None;
    }
    cls.push(b']');
    out.extend_from_slice(&cls);
    Some(q + 1)
}

/// \{n,m} body after '{': returns the position after '}'
fn copy_braces(p: &[u8], mut i: usize, out: &mut Vec<u8>) -> usize {
    let mut lazy = false;
    if byte(p, i) == b'-' {
        lazy = true;
        i += 1;
    }
    let start = i;
    while byte(p, i) != 0 && byte(p, i) != b'}' && !(byte(p, i) == b'\\' && byte(p, i + 1) == b'}') {
        i += 1;
    }
    let body = &p[start..i];
    if byte(p, i) == b'\\' {
        i += 1;
    }
    if byte(p, i) == b'}' {
        i += 1;
    }
    if body.is_empty() {
        out.push(b'*');
    } else if body[0] == b',' {
        out.extend_from_slice(b"{0");
        out.extend_from_slice(body);
        out.push(b'}');
    } else {
        out.push(b'{');
        out.extend_from_slice(body);
        out.push(b'}');
    }
    if lazy {
        out.push(b'?');
    }
    i
}

fn class_of(c: u8) -> Option<&'static [u8]> {
    Some(match c {
        b's' => b"\\s",
        b'S' => b"\\S",
        b'd' => b"\\d",
        b'D' => b"\\D",
        b'w' => b"[0-9A-Za-z_]",
        b'W' => b"[^0-9A-Za-z_]",
        b'a' => b"[A-Za-z]",
        b'A' => b"[^A-Za-z]",
        b'l' => b"[a-z]",
        b'L' => b"[^a-z]",
        b'u' => b"[A-Z]",
        b'U' => b"[^A-Z]",
        b'x' => b"[0-9A-Fa-f]",
        b'X' => b"[^0-9A-Fa-f]",
        b'o' => b"[0-7]",
        b'O' => b"[^0-7]",
        b'h' => b"[A-Za-z_]",
        b'H' => b"[^A-Za-z_]",
        b'k' | b'i' => b"\\w",
        b'K' | b'I' => b"[^\\W\\d]",
        b'f' => b"[^\\s]",
        b'p' => b"\\S",
        _ => return None,
    })
}

/// Translate a Vim pattern to PCRE syntax; caseless: set by \c / \C
pub fn translate(p: &[u8], caseless: &mut Option<bool>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut level = MAGIC_ON;
    let mut open_lookahead = 0;
    let mut i = 0;
    while byte(p, i) != 0 {
        let mut escaped = false;
        if p[i] == b'\\' && byte(p, i + 1) != 0 {
            escaped = true;
            i += 1;
            let e = p[i];
            // Atoms that are always written with a backslash
            match e {
                b'v' => {
                    level = MAGIC_VERY;
                    i += 1;
                    continue;
                }
                b'm' => {
                    level = MAGIC_ON;
                    i += 1;
                    continue;
                }
                b'M' => {
                    level = MAGIC_NO;
                    i += 1;
                    continue;
                }
                b'V' => {
                    level = MAGIC_VERY_NO;
                    i += 1;
                    continue;
                }
                b'c' | b'C' => {
                    *caseless = Some(e == b'c');
                    i += 1;
                    continue;
                }
                b'n' | b't' | b'e' | b'r' | b'\\' | b'/' => {
                    out.extend_from_slice(match e {
                        b'n' => b"\\n".as_slice(),
                        b't' => b"\\t",
                        b'e' => b"\\x1b",
                        b'r' => b"\\r",
                        b'\\' => b"\\\\",
                        _ => b"/",
                    });
                    i += 1;
                    continue;
                }
                b'z' => {
                    if byte(p, i + 1) == b's' {
                        out.extend_from_slice(b"\\K");
                        i += 2;
                        continue;
                    }
                    if byte(p, i + 1) == b'e' {
                        out.extend_from_slice(b"(?=");
                        open_lookahead += 1;
                        i += 2;
                        continue;
                    }
                }
                b'_' => {
                    if byte(p, i + 1) == b'.' {
                        out.extend_from_slice(b"[\\s\\S]");
                        i += 2;
                        continue;
                    }
                    if byte(p, i + 1) != 0 {
                        if let Some(cls) = class_of(p[i + 1]) {
                            out.extend_from_slice(b"(?:");
                            out.extend_from_slice(cls);
                            out.extend_from_slice(b"|\\n)");
                            i += 2;
                            continue;
                        }
                    }
                }
                b'%' => {
                    if byte(p, i + 1) == b'(' {
                        out.extend_from_slice(b"(?:");
                        i += 2;
                        continue;
                    }
                }
                _ => {
                    if e.is_ascii_digit() {
                        out.push(b'\\');
                        out.push(e);
                        i += 1;
                        continue;
                    }
                    if let Some(cls) = class_of(e) {
                        out.extend_from_slice(cls);
                        i += 1;
                        continue;
                    }
                }
            }
        }
        let c = get_char(p, i);
        let at = i;
        i = next(p, i);
        if !escaped && (c == b'^' as u32 || c == b'$' as u32) {
            let special = level != MAGIC_VERY_NO || (c == b'^' as u32 && at == 0) || (c == b'$' as u32 && byte(p, i) == 0);
            if special {
                out.push(c as u8);
            } else {
                append_literal(&mut out, c);
            }
            continue;
        }
        if !is_special(c, escaped, level) {
            append_literal(&mut out, c);
            continue;
        }
        match c as u8 {
            b'(' | b')' | b'|' | b'+' | b'.' | b'*' => out.push(c as u8),
            b'?' | b'=' => out.push(b'?'),
            b'{' => i = copy_braces(p, i, &mut out),
            b'<' => out.extend_from_slice(b"\\b(?=\\w)"),
            b'>' => out.extend_from_slice(b"\\b(?<=\\w)"),
            b'[' => match copy_collection(p, i, &mut out) {
                None => out.extend_from_slice(b"\\["),
                Some(after) => i = after,
            },
            _ => append_literal(&mut out, c),
        }
    }
    for _ in 0..open_lookahead {
        out.push(b')');
    }
    out
}

/// Translate a Vim pattern to PCRE syntax
///
/// # Safety
/// `pattern` is NULL or a C string; `caseless` NULL or a gboolean.
#[no_mangle]
pub unsafe extern "C" fn vim_regex_translate(pattern: *const c_char, caseless: *mut Gboolean) -> *mut c_char {
    let mut set = None;
    let out = translate(cstr(pattern).unwrap_or_default(), &mut set);
    if let (false, Some(v)) = (caseless.is_null(), set) {
        *caseless = v as Gboolean;
    }
    strdup(&out)
}

fn has_uppercase(p: &[u8]) -> bool {
    let mut i = 0;
    while byte(p, i) != 0 {
        if p[i] == b'\\' && byte(p, i + 1) != 0 {
            i += 1; // \S, \W... are not letters of the pattern
            i = next(p, i);
            continue;
        }
        // SAFETY: a plain Unicode test
        if unsafe { glib::g_unichar_isupper(get_char(p, i)) } != 0 {
            return true;
        }
        i = next(p, i);
    }
    false
}

/// g_regex_new() of a Vim pattern (NULL with *error set on a bad one)
///
/// # Safety
/// `error` is NULL or a GError* location.
pub unsafe fn compile(pattern: &[u8], ignorecase: bool, smartcase: bool, error: *mut *mut glib::GError) -> *mut glib::GRegex {
    let mut set = None;
    let pcre = cstring(&translate(pattern, &mut set));
    let caseless = set.unwrap_or(ignorecase && !(smartcase && has_uppercase(pattern)));
    let mut flags = glib::G_REGEX_MULTILINE;
    if caseless {
        flags |= glib::G_REGEX_CASELESS;
    }
    glib::g_regex_new(pcre.as_ptr(), flags, 0, error)
}

/// Compile a Vim pattern; case follows ignorecase / smartcase
///
/// # Safety
/// `pattern` is a C string; `error` NULL or a GError* location.
#[no_mangle]
pub unsafe extern "C" fn vim_regex_compile(
    pattern: *const c_char,
    ignorecase: Gboolean,
    smartcase: Gboolean,
    error: *mut *mut glib::GError,
) -> *mut glib::GRegex {
    compile(cstr(pattern).unwrap_or_default(), ignorecase != 0, smartcase != 0, error)
}

struct Expander {
    out: Vec<u8>,
    once: u8,  // 'u' / 'l' for the next character
    until: u8, // 'U' / 'L' until \e
}

impl Expander {
    fn append(&mut self, text: &[u8]) {
        let mut i = 0;
        while i < text.len() {
            let mut c = get_char(text, i);
            // SAFETY: plain Unicode conversions
            unsafe {
                if self.once == b'u' {
                    c = glib::g_unichar_toupper(c);
                    self.once = 0;
                } else if self.once == b'l' {
                    c = glib::g_unichar_tolower(c);
                    self.once = 0;
                } else if self.until == b'U' {
                    c = glib::g_unichar_toupper(c);
                } else if self.until == b'L' {
                    c = glib::g_unichar_tolower(c);
                }
            }
            push_char(&mut self.out, c);
            i = next(text, i).max(i + 1);
        }
    }

    unsafe fn group(&mut self, mi: *const glib::GMatchInfo, n: c_int) {
        let (mut s, mut e) = (-1, -1);
        if glib::g_match_info_fetch_pos(mi, n, &mut s, &mut e) == 0 || s < 0 {
            return;
        }
        let subject = cstr(glib::g_match_info_get_string(mi)).unwrap_or_default();
        self.append(&subject[s as usize..e as usize]);
    }
}

/// Expand a :s replacement for one match
///
/// # Safety
/// `mi` is a GMatchInfo of a match.
pub unsafe fn expand(rep: &[u8], mi: *const glib::GMatchInfo) -> Vec<u8> {
    let mut x = Expander { out: Vec::new(), once: 0, until: 0 };
    let mut i = 0;
    while byte(rep, i) != 0 {
        if rep[i] == b'&' {
            x.group(mi, 0);
            i += 1;
            continue;
        }
        if rep[i] == b'\\' && byte(rep, i + 1) != 0 {
            let e = rep[i + 1];
            i += 2;
            match e {
                b'0'..=b'9' => x.group(mi, (e - b'0') as c_int),
                b'r' | b'n' => x.append(b"\n"),
                b't' => x.append(b"\t"),
                b'u' | b'l' => x.once = e,
                b'U' | b'L' => x.until = e,
                b'e' | b'E' => {
                    x.until = 0;
                    x.once = 0;
                }
                _ => x.append(&[e]),
            }
            continue;
        }
        let n = next(rep, i);
        x.append(&rep[i..n]);
        i = n;
    }
    x.out
}

/// Expand a :s replacement for one match
///
/// # Safety
/// `replacement` is NULL or a C string; `match_` a GMatchInfo of a match.
#[no_mangle]
pub unsafe extern "C" fn vim_regex_expand(replacement: *const c_char, match_: *const glib::GMatchInfo) -> *mut c_char {
    strdup(&expand(cstr(replacement).unwrap_or_default(), match_))
}

/// The buffer text (get_slice keeps U+FFFC for embedded objects: char
/// offsets stay aligned), with its NUL
unsafe fn buffer_text(buf: *mut gtk::GtkTextBuffer) -> Vec<u8> {
    let (s, e) = (start_of(buf), end_of(buf));
    let mut t = buf_slice(buf, &s, &e);
    t.push(0);
    t
}

unsafe fn set_iters(buf: *mut gtk::GtkTextBuffer, text: &[u8], bs: c_int, be: c_int, ms: *mut gtk::GtkTextIter, me: *mut gtk::GtkTextIter) {
    let cs = index_to_offset(text, 0, bs as usize);
    let ce = cs + index_to_offset(text, bs as usize, be as usize);
    if !ms.is_null() {
        *ms = at_offset(buf, cs as i32).0;
    }
    if !me.is_null() {
        *me = at_offset(buf, ce as i32).0;
    }
}

/// First match starting at byte >= start_byte (text ends with its NUL)
unsafe fn match_from(re: *mut glib::GRegex, text: &[u8], start_byte: usize) -> Option<(c_int, c_int)> {
    let len = text.len() - 1;
    let mut mi: *mut glib::GMatchInfo = null_mut();
    let ok = start_byte <= len && glib::g_regex_match_full(re, text.as_ptr().cast(), len as isize, start_byte as c_int, 0, &mut mi, null_mut()) != 0;
    let (mut bs, mut be) = (-1, -1);
    if ok {
        glib::g_match_info_fetch_pos(mi, 0, &mut bs, &mut be);
    }
    glib::g_match_info_free(mi);
    ok.then_some((bs, be))
}

/// Every match of re in text: (start, end) bytes
unsafe fn all_matches(re: *mut glib::GRegex, text: &[u8], len: isize) -> Vec<(c_int, c_int)> {
    let mut mi: *mut glib::GMatchInfo = null_mut();
    let mut out = Vec::new();
    glib::g_regex_match_full(re, text.as_ptr().cast(), len, 0, 0, &mut mi, null_mut());
    while glib::g_match_info_matches(mi) != 0 {
        let (mut s, mut e) = (0, 0);
        glib::g_match_info_fetch_pos(mi, 0, &mut s, &mut e);
        out.push((s, e));
        glib::g_match_info_next(mi, null_mut());
    }
    glib::g_match_info_free(mi);
    out
}

/// Search buf for re from `from` (see the header); the match bounds
///
/// # Safety
/// `buf` is a GtkTextBuffer, `re` NULL or a GRegex, `from` an iterator of buf.
pub unsafe fn search(buf: *mut gtk::GtkTextBuffer, re: *mut glib::GRegex, from: &It, forward: bool, wrap: bool, wrapped: &mut bool) -> Option<(It, It)> {
    *wrapped = false;
    if re.is_null() {
        return None;
    }
    let text = buffer_text(buf);
    let len = text.len() - 1;
    let from_byte = offset_to_index(&text, from.off() as usize);
    let mut found = None;
    if forward {
        let start = if from_byte < len { next(&text, from_byte) } else { len + 1 };
        found = match_from(re, &text, start);
        if found.is_none() && wrap {
            found = match_from(re, &text, 0);
            if found.is_some() {
                *wrapped = true;
            }
        }
    } else {
        let all = all_matches(re, &text, len as isize);
        let before = all.iter().rev().find(|m| (m.0 as usize) < from_byte);
        if let Some(m) = before {
            found = Some(*m);
        } else if wrap && !all.is_empty() {
            found = all.last().copied();
            *wrapped = true;
        }
    }
    let (bs, be) = found?;
    let (mut ms, mut me) = (It::zero(), It::zero());
    set_iters(buf, &text, bs, be, ms.m(), me.m());
    Some((ms, me))
}

/// Search buf for re, from the position after (forward) or before
/// (backward) `from`
///
/// # Safety
/// `buf` is a GtkTextBuffer, `re` NULL or a GRegex, `from` an iterator of
/// buf; `wrapped`, `match_start` and `match_end` NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn vim_regex_search(
    buf: *mut gtk::GtkTextBuffer,
    re: *mut glib::GRegex,
    from: *const gtk::GtkTextIter,
    forward: Gboolean,
    wrap: Gboolean,
    wrapped: *mut Gboolean,
    match_start: *mut gtk::GtkTextIter,
    match_end: *mut gtk::GtkTextIter,
) -> Gboolean {
    if !wrapped.is_null() {
        *wrapped = 0;
    }
    if re.is_null() {
        return 0;
    }
    let mut w = false;
    let found = search(buf, re, &It::of(from), forward != 0, wrap != 0, &mut w);
    if !wrapped.is_null() && w {
        *wrapped = 1;
    }
    match found {
        Some((ms, me)) => {
            if !match_start.is_null() {
                *match_start = ms.0;
            }
            if !match_end.is_null() {
                *match_end = me.0;
            }
            1
        }
        None => 0,
    }
}

/// The match starting at or after `from` (forward)
///
/// # Safety
/// As vim_regex_search().
pub unsafe fn search_at(buf: *mut gtk::GtkTextBuffer, re: *mut glib::GRegex, from: &It) -> Option<(It, It)> {
    if re.is_null() {
        return None;
    }
    let text = buffer_text(buf);
    let from_byte = offset_to_index(&text, from.off() as usize);
    let (bs, be) = match_from(re, &text, from_byte)?;
    let (mut ms, mut me) = (It::zero(), It::zero());
    set_iters(buf, &text, bs, be, ms.m(), me.m());
    Some((ms, me))
}

/// Same, with the match allowed to start at `from` itself (forward only)
///
/// # Safety
/// As vim_regex_search().
#[no_mangle]
pub unsafe extern "C" fn vim_regex_search_at(
    buf: *mut gtk::GtkTextBuffer,
    re: *mut glib::GRegex,
    from: *const gtk::GtkTextIter,
    match_start: *mut gtk::GtkTextIter,
    match_end: *mut gtk::GtkTextIter,
) -> Gboolean {
    match search_at(buf, re, &It::of(from)) {
        Some((ms, me)) => {
            if !match_start.is_null() {
                *match_start = ms.0;
            }
            if !match_end.is_null() {
                *match_end = me.0;
            }
            1
        }
        None => 0,
    }
}

/// Number of matches and the 1-based index of the one starting at `at`
///
/// # Safety
/// `buf` a GtkTextBuffer, `re` NULL or a GRegex, `at` NULL or an iterator of buf.
pub unsafe fn count(buf: *mut gtk::GtkTextBuffer, re: *mut glib::GRegex, at: Option<&It>) -> (c_int, c_int) {
    if re.is_null() {
        return (0, 0);
    }
    let text = buffer_text(buf);
    let at_byte = at.map(|a| offset_to_index(&text, a.off() as usize));
    let mut index = 0;
    let all = all_matches(re, &text, -1);
    for (n, m) in all.iter().enumerate() {
        if Some(m.0 as usize) == at_byte {
            index = n as c_int + 1;
        }
    }
    (all.len() as c_int, index)
}

/// Number of matches in the buffer and the 1-based index of the match
/// starting at `at` (0 when none starts there)
///
/// # Safety
/// As count(); `index` NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn vim_regex_count(buf: *mut gtk::GtkTextBuffer, re: *mut glib::GRegex, at: *const gtk::GtkTextIter, index: *mut c_int) -> c_int {
    let at = if at.is_null() { None } else { Some(It::of(at)) };
    let (n, i) = count(buf, re, at.as_ref());
    if !index.is_null() {
        *index = i;
    }
    n
}

/// Apply tag to every match (removed everywhere first), max_matches at most
///
/// # Safety
/// `buf` a GtkTextBuffer, `re` NULL or a GRegex, `tag` a tag of buf.
#[no_mangle]
pub unsafe extern "C" fn vim_regex_tag_matches(buf: *mut gtk::GtkTextBuffer, re: *mut glib::GRegex, tag: *mut gtk::GtkTextTag, max_matches: c_int) {
    let (s, e) = (start_of(buf), end_of(buf));
    gtk::gtk_text_buffer_remove_tag(buf, tag, s.p(), e.p());
    if re.is_null() {
        return;
    }
    let text = buffer_text(buf);
    let mut mi: *mut glib::GMatchInfo = null_mut();
    let mut last_byte = 0usize;
    let mut last_char = 0usize;
    let mut n = 0;
    glib::g_regex_match_full(re, text.as_ptr().cast(), -1, 0, 0, &mut mi, null_mut());
    while glib::g_match_info_matches(mi) != 0 && (max_matches <= 0 || n < max_matches) {
        let (mut bs, mut be) = (0, 0);
        glib::g_match_info_fetch_pos(mi, 0, &mut bs, &mut be);
        if be > bs {
            let cs = last_char + index_to_offset(&text, last_byte, bs as usize);
            let ce = cs + index_to_offset(&text, bs as usize, be as usize);
            last_byte = be as usize;
            last_char = ce;
            let ms = at_offset(buf, cs as i32);
            let me = at_offset(buf, ce as i32);
            gtk::gtk_text_buffer_apply_tag(buf, tag, ms.p(), me.p());
            n += 1;
        }
        glib::g_match_info_next(mi, null_mut());
    }
    glib::g_match_info_free(mi);
}
