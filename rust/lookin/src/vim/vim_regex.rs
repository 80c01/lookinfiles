//! Vim regular expressions translated to GRegex (PCRE) (vim/vim_regex.rs)

#![forbid(unsafe_code)]

use super::vim_text::{byte, get_char, index_to_offset, iter_at_offset, next, offset_to_index, push_char};
use super::vim_text::{gstring, It};
use crate::glib::until_nul;
use crate::glib::{unichar_isupper, unichar_tolower, unichar_toupper};
use gtk4::glib::{GStr, GString, MatchInfo, Regex, RegexCompileFlags, RegexMatchFlags};
use gtk4::prelude::*;
use std::ffi::c_int;

/// Which characters are special in a pattern
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Magic {
    VeryNo,
    No,
    On,
    Very,
}

/// Is c (escaped or not) an operator at this magic level?
fn is_special(c: u32, escaped: bool, level: Magic) -> bool {
    if c < 128 && b"()|{}+?=@<>".contains(&(c as u8)) {
        return if level == Magic::Very { !escaped } else { escaped };
    }
    if c < 128 && b".*[~".contains(&(c as u8)) {
        return if level >= Magic::On { !escaped } else { escaped };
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
    let mut level = Magic::On;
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
                    level = Magic::Very;
                    i += 1;
                    continue;
                }
                b'm' => {
                    level = Magic::On;
                    i += 1;
                    continue;
                }
                b'M' => {
                    level = Magic::No;
                    i += 1;
                    continue;
                }
                b'V' => {
                    level = Magic::VeryNo;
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
            let special =
                level != Magic::VeryNo || (c == b'^' as u32 && at == 0) || (c == b'$' as u32 && byte(p, i) == 0);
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
    out.resize(out.len() + open_lookahead, b')');
    out
}

fn has_uppercase(p: &[u8]) -> bool {
    let mut i = 0;
    while byte(p, i) != 0 {
        if p[i] == b'\\' && byte(p, i + 1) != 0 {
            i += 1; // \S, \W... are not letters of the pattern
            i = next(p, i);
            continue;
        }
        if unichar_isupper(get_char(p, i)) {
            return true;
        }
        i = next(p, i);
    }
    false
}

/// g_regex_new() of a Vim pattern; case follows ignorecase / smartcase
/// (None: a bad pattern)
pub fn compile(pattern: &[u8], ignorecase: bool, smartcase: bool) -> Option<Regex> {
    let mut set = None;
    let pcre = translate(pattern, &mut set);
    let caseless = set.unwrap_or(ignorecase && !(smartcase && has_uppercase(pattern)));
    let mut flags = RegexCompileFlags::MULTILINE;
    if caseless {
        flags |= RegexCompileFlags::CASELESS;
    }
    Regex::new(&String::from_utf8_lossy(until_nul(&pcre)), flags, RegexMatchFlags::DEFAULT).ok().flatten()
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
            if self.once == b'u' {
                c = unichar_toupper(c);
                self.once = 0;
            } else if self.once == b'l' {
                c = unichar_tolower(c);
                self.once = 0;
            } else if self.until == b'U' {
                c = unichar_toupper(c);
            } else if self.until == b'L' {
                c = unichar_tolower(c);
            }
            push_char(&mut self.out, c);
            i = next(text, i).max(i + 1);
        }
    }

    fn group(&mut self, mi: &MatchInfo, n: c_int) {
        let Some((s, e)) = mi.fetch_pos(n) else { return };
        if s < 0 {
            return;
        }
        let subject = mi.string().as_bytes();
        self.append(&subject[s as usize..e as usize]);
    }
}

/// Expand a :s replacement for one match
pub fn expand(rep: &[u8], mi: &MatchInfo) -> Vec<u8> {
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

/// The buffer text (get_slice keeps U+FFFC for embedded objects: char
/// offsets stay aligned)
fn buffer_text(buf: &gtk4::TextBuffer) -> GString {
    let (s, e) = buf.bounds();
    buf.slice(&s, &e, true)
}

/// The iterators of the match of bytes bs..be of text
fn match_iters(buf: &gtk4::TextBuffer, text: &[u8], bs: c_int, be: c_int) -> (It, It) {
    let cs = index_to_offset(text, 0, bs as usize);
    let ce = cs + index_to_offset(text, bs as usize, be as usize);
    (iter_at_offset(buf, cs as i32), iter_at_offset(buf, ce as i32))
}

/// First match starting at byte >= start_byte
fn match_from(re: &Regex, text: &GStr, start_byte: usize) -> Option<(c_int, c_int)> {
    if start_byte > text.len() {
        return None;
    }
    let mi = re.match_full(text, start_byte as c_int, RegexMatchFlags::DEFAULT).ok()?;
    if !mi.matches() {
        return None;
    }
    Some(mi.fetch_pos(0).unwrap_or((-1, -1)))
}

/// Every match of re in text: (start, end) bytes
fn all_matches(re: &Regex, text: &GStr) -> Vec<(c_int, c_int)> {
    let mut out = Vec::new();
    let Ok(mi) = re.match_full(text, 0, RegexMatchFlags::DEFAULT) else { return out };
    while mi.matches() {
        out.push(mi.fetch_pos(0).unwrap_or((0, 0)));
        let _ = mi.next();
    }
    out
}

/// Every match of re: its bounds in characters
pub fn match_offsets(buf: &gtk4::TextBuffer, re: &Regex) -> Vec<(c_int, c_int)> {
    let text = buffer_text(buf);
    let bytes = text.as_bytes();
    let (mut byte, mut chars) = (0, 0);
    let mut offset = |to: usize| {
        // From the last place: matches do not go back
        let from = if to < byte { 0 } else { byte };
        chars = if to < byte { 0 } else { chars } + index_to_offset(bytes, from, to) as c_int;
        byte = to;
        chars
    };
    all_matches(re, text.as_gstr()).into_iter().map(|(s, t)| (offset(s as usize), offset(t as usize))).collect()
}

/// Search buf for re, from the position after (forward) or before
/// (backward) `from`; wrapped tells whether the search went past an end.
/// The match bounds.
pub fn search(
    buf: &gtk4::TextBuffer,
    re: &Regex,
    from: &It,
    forward: bool,
    wrap: bool,
    wrapped: &mut bool,
) -> Option<(It, It)> {
    *wrapped = false;
    let text = buffer_text(buf);
    let bytes = text.as_bytes();
    let len = bytes.len();
    let from_byte = offset_to_index(bytes, from.off() as usize);
    let mut found = None;
    if forward {
        let start = if from_byte < len { next(bytes, from_byte) } else { len + 1 };
        found = match_from(re, text.as_gstr(), start);
        if found.is_none() && wrap {
            found = match_from(re, text.as_gstr(), 0);
            if found.is_some() {
                *wrapped = true;
            }
        }
    } else {
        let all = all_matches(re, text.as_gstr());
        let before = all.iter().rev().find(|m| (m.0 as usize) < from_byte);
        if let Some(m) = before {
            found = Some(*m);
        } else if wrap && !all.is_empty() {
            found = all.last().copied();
            *wrapped = true;
        }
    }
    let (bs, be) = found?;
    Some(match_iters(buf, bytes, bs, be))
}

/// The match starting at or after `from` (forward)
pub fn search_at(buf: &gtk4::TextBuffer, re: &Regex, from: &It) -> Option<(It, It)> {
    let text = buffer_text(buf);
    let from_byte = offset_to_index(text.as_bytes(), from.off() as usize);
    let (bs, be) = match_from(re, text.as_gstr(), from_byte)?;
    Some(match_iters(buf, text.as_bytes(), bs, be))
}

/// Number of matches in the buffer and the 1-based index of the match
/// starting at `at` (0 when none starts there)
pub fn count(buf: &gtk4::TextBuffer, re: &Regex, at: Option<&It>) -> (c_int, c_int) {
    let text = buffer_text(buf);
    let at_byte = at.map(|a| offset_to_index(text.as_bytes(), a.off() as usize));
    let mut index = 0;
    let all = all_matches(re, text.as_gstr());
    for (n, m) in all.iter().enumerate() {
        if Some(m.0 as usize) == at_byte {
            index = n as c_int + 1;
        }
    }
    (all.len() as c_int, index)
}

/// Apply tag to every match in some lines, first to last (None: in the whole
/// text), once removed from them; max_matches at most
pub fn tag_matches(
    buf: &gtk4::TextBuffer,
    re: Option<&Regex>,
    tag: &gtk4::TextTag,
    max_matches: c_int,
    lines: Option<(c_int, c_int)>,
) {
    let (mut s, mut e) = buf.bounds();
    if let Some((first, last)) = lines {
        s.set_line(first.max(0)); // past the end: the last line
        if last < buf.line_count() - 1 {
            e.set_line(last.max(0));
            if !e.ends_line() {
                e.forward_to_line_end();
            }
        }
    }
    buf.remove_tag(tag, &s, &e);
    let Some(re) = re else { return };
    let base = s.offset() as usize;
    let text = buf.slice(&s, &e, true);
    let bytes = text.as_bytes();
    let mut last_byte = 0usize;
    let mut last_char = 0usize;
    let mut n = 0;
    let Ok(mi) = re.match_full(text.as_gstr(), 0, RegexMatchFlags::DEFAULT) else { return };
    while mi.matches() && (max_matches <= 0 || n < max_matches) {
        let (bs, be) = mi.fetch_pos(0).unwrap_or((0, 0));
        if be > bs {
            let cs = last_char + index_to_offset(bytes, last_byte, bs as usize);
            let ce = cs + index_to_offset(bytes, bs as usize, be as usize);
            last_byte = be as usize;
            last_char = ce;
            buf.apply_tag(tag, &buf.iter_at_offset((base + cs) as i32), &buf.iter_at_offset((base + ce) as i32));
            n += 1;
        }
        let _ = mi.next();
    }
}

/// g_regex_match(): re matches somewhere in text
pub fn is_match(re: &Regex, text: &[u8]) -> bool {
    re.match_(gstring(text).as_gstr(), RegexMatchFlags::DEFAULT).is_ok_and(|mi| mi.matches())
}
