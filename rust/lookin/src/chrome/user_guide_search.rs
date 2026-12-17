//! Search the user guide (src/chrome/user_guide_search.h)

use crate::chrome::user_guide;
use crate::gettext::{ntr, tr};
use crate::glib::{self, cstr, strdup, GArray, Gboolean, GPtrArray};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

/// At most this many results are listed
const MAX_HITS: usize = 100;
/// Characters of an excerpt longer than this are cut around the first match
const EXCERPT_CHARS: i64 = 200;
const EXCERPT_BEFORE: i64 = 60;
const USER_GUIDE_HOME: &[u8] = b"user-guide/README.md";

/// UserGuideHit
#[repr(C)]
pub struct UserGuideHit {
    page: *mut c_char,
    anchor: *mut c_char,
    page_title: *mut c_char,
    heading: *mut c_char,
    excerpt: *mut c_char,
    score: c_int,
}

extern "C" {
    fn g_unichar_fully_decompose(c: u32, compat: Gboolean, result: *mut u32, result_len: usize) -> usize;
    fn g_unichar_tolower(c: u32) -> u32;
    fn g_unichar_isspace(c: u32) -> Gboolean;
    fn g_unichar_isalnum(c: u32) -> Gboolean;
}

// ---- UTF-8 as GLib walks it (g_utf8_get_char(), g_utf8_next_char()) ----

/// The byte at i, NUL past the end
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// g_utf8_next_char(): the length of the sequence a lead byte starts
fn skip(lead: u8) -> usize {
    match lead {
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        0xf8..=0xfb => 5,
        0xfc..=0xfd => 6,
        _ => 1,
    }
}

/// g_utf8_get_char() at i
fn get_char(s: &[u8], i: usize) -> u32 {
    let c = at(s, i);
    let (len, mask) = match c {
        0x00..=0x7f => (1, 0x7f),
        _ if c & 0xe0 == 0xc0 => (2, 0x1f),
        _ if c & 0xf0 == 0xe0 => (3, 0x0f),
        _ if c & 0xf8 == 0xf0 => (4, 0x07),
        _ if c & 0xfc == 0xf8 => (5, 0x03),
        _ if c & 0xfe == 0xfc => (6, 0x01),
        _ => return u32::MAX,
    };
    let mut r = (c & mask) as u32;
    for k in 1..len {
        let b = at(s, i + k);
        if b & 0xc0 != 0x80 {
            return u32::MAX;
        }
        r = (r << 6) | (b & 0x3f) as u32;
    }
    r
}

/// Byte offset of each character of s (up to a NUL), then s's length
fn char_starts(s: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut p = 0;
    while at(s, p) != 0 {
        out.push(p);
        p += skip(s[p]);
    }
    out.push(p.min(s.len()));
    out
}

/// Characters folded: no case or accents; typographic quotes and spaces as
/// the keyboard types them. One character for one, so offsets stay those
/// of the text.
fn fold_char(c: u32) -> u32 {
    match c {
        0x2018 | 0x2019 | 0x02BC => b'\'' as u32,
        0x201C | 0x201D => b'"' as u32,
        0x00A0 | 0x2009 | 0x202F => b' ' as u32,
        _ => {
            let mut d = [0u32; 18];
            // SAFETY: d holds 18 characters, G_UNICHAR_MAX_DECOMPOSITION_LENGTH
            unsafe {
                let n = g_unichar_fully_decompose(c, 0, d.as_mut_ptr(), d.len());
                g_unichar_tolower(if n > 0 { d[0] } else { c })
            }
        }
    }
}

fn fold_text(text: &[u8]) -> Vec<u32> {
    let starts = char_starts(text);
    starts[..starts.len() - 1].iter().map(|&p| fold_char(get_char(text, p))).collect()
}

fn is_space(c: u32) -> bool {
    // SAFETY: a character
    unsafe { g_unichar_isspace(c) != 0 }
}

fn is_alnum(c: u32) -> bool {
    // SAFETY: a character
    unsafe { g_unichar_isalnum(c) != 0 }
}

/// The words of query, folded
fn query_words(query: Option<&[u8]>) -> Vec<Vec<u32>> {
    let Some(q) = query else { return Vec::new() };
    let folded = fold_text(q);
    folded.split(|&c| is_space(c)).filter(|w| !w.is_empty()).map(<[u32]>::to_vec).collect()
}

/// First occurrence of w in hay at or after from
fn find_word(hay: &[u32], w: &[u32], from: usize) -> Option<usize> {
    if w.len() > hay.len() {
        return None;
    }
    (from..=hay.len() - w.len()).find(|&i| hay[i..i + w.len()] == *w)
}

fn count_word(hay: &[u32], w: &[u32]) -> i64 {
    let mut n = 0;
    let mut from = 0;
    while let Some(i) = find_word(hay, w, from) {
        n += 1;
        from = i + w.len();
    }
    n
}

fn match_ranges(text: &[u8], query: Option<&[u8]>) -> Vec<(c_int, c_int)> {
    let hay = fold_text(text);
    let mut ranges = Vec::new();
    for w in query_words(query) {
        let mut from = 0;
        while let Some(i) = find_word(&hay, &w, from) {
            ranges.push((i as c_int, (i + w.len()) as c_int));
            from = i + w.len();
        }
    }
    ranges.sort();
    // Merge overlaps ("set" in "settings" with "settings")
    let mut out: Vec<(c_int, c_int)> = Vec::new();
    for r in ranges {
        match out.last_mut() {
            Some(last) if r.0 <= last.1 => last.1 = last.1.max(r.1),
            _ => out.push(r),
        }
    }
    out
}

/// # Safety
/// `text` and `query` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn user_guide_match_ranges(text: *const c_char, query: *const c_char) -> *mut GArray {
    let ranges = match cstr(text) {
        Some(t) => match_ranges(t, cstr(query)),
        None => Vec::new(),
    };
    let flat: Vec<[c_int; 2]> = ranges.iter().map(|&(s, e)| [s, e]).collect();
    glib::array_from(&flat)
}

/// # Safety
/// `text` and `query` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn user_guide_matches_all(text: *const c_char, query: *const c_char) -> Gboolean {
    let hay = fold_text(cstr(text).unwrap_or_default());
    query_words(cstr(query)).iter().all(|w| find_word(&hay, w, 0).is_some()) as Gboolean
}

// ---- Markdown to plain text ----

/// The ']' closing a label starting at p (after its '[')
fn label_end(s: &[u8], mut p: usize) -> Option<usize> {
    let mut depth = 0;
    while at(s, p) != 0 {
        match s[p] {
            b'\\' if at(s, p + 1) != 0 => p += 1,
            b'[' => depth += 1,
            b']' if depth == 0 => return Some(p),
            b']' => depth -= 1,
            _ => {}
        }
        p += 1;
    }
    None
}

/// The ')' closing a link destination starting at p (after its '(')
fn dest_end(s: &[u8], mut p: usize) -> Option<usize> {
    let mut depth = 0;
    while at(s, p) != 0 {
        match s[p] {
            b'(' => depth += 1,
            b')' if depth == 0 => return Some(p),
            b')' => depth -= 1,
            _ => {}
        }
        p += 1;
    }
    None
}

/// Inline Markdown of s[start..end] as text, appended to out
fn append_plain_inline(out: &mut Vec<u8>, s: &[u8], start: usize, end: usize) {
    let mut p = start;
    while p < end && at(s, p) != 0 {
        let c = s[p];
        if c == b'\\' && p + 1 < end && at(s, p + 1).is_ascii_punctuation() {
            out.push(s[p + 1]);
            p += 2;
            continue;
        }
        if c == b'`' {
            let mut q = p;
            while q < end && s[q] == b'`' {
                q += 1;
            }
            let ticks = q - p;
            let mut close = Some(q);
            while let Some(cl) = close.filter(|&cl| cl < end) {
                close = s[cl..end].iter().position(|&b| b == b'`').map(|k| cl + k);
                let Some(cl) = close else { break };
                let mut e = cl;
                while e < end && s[e] == b'`' {
                    e += 1;
                }
                if e - cl == ticks {
                    break;
                }
                close = Some(e);
            }
            match close.filter(|&cl| cl < end) {
                None => {
                    out.extend_from_slice(&s[p..p + ticks]);
                    p = q;
                }
                Some(cl) => {
                    let (mut a, mut b) = (q, cl);
                    if b >= a + 2 && s[a] == b' ' && s[b - 1] == b' ' {
                        a += 1;
                        b -= 1;
                    }
                    out.extend_from_slice(&s[a..b]);
                    p = cl + ticks;
                }
            }
            continue;
        }
        if c == b'!' && p + 1 < end && s[p + 1] == b'[' {
            p += 1;
            continue;
        }
        if c == b'[' {
            if let Some(close) = label_end(s, p + 1).filter(|&cl| cl < end) {
                append_plain_inline(out, s, p + 1, close);
                p = close + 1;
                if p < end && s[p] == b'(' {
                    if let Some(d) = dest_end(s, p + 1).filter(|&d| d < end) {
                        p = d + 1;
                    }
                }
                continue;
            }
        }
        if c == b'*' {
            p += 1;
            continue;
        }
        if c == b'~' && p + 1 < end && s[p + 1] == b'~' {
            p += 2;
            continue;
        }
        if c == b'_' {
            // Emphasis, not a name such as PREVIEW_BYTES
            let before = p > start && {
                let mut q = p - 1;
                while q > 0 && s[q] & 0xc0 == 0x80 {
                    q -= 1;
                }
                is_alnum(get_char(s, q))
            };
            let after = p + 1 < end && at(s, p + 1) != 0 && is_alnum(get_char(s, p + 1));
            if !before || !after {
                p += 1;
                continue;
            }
        }
        if c == b'<' && p + 1 < end && (s[p + 1].is_ascii_alphabetic() || s[p + 1] == b'/') {
            if let Some(close) = s[p..end].iter().position(|&b| b == b'>').map(|k| p + k) {
                if s[p + 1..].starts_with(b"http") || s[p + 1..].starts_with(b"mailto:") {
                    out.extend_from_slice(&s[p + 1..close]); // autolink
                }
                p = close + 1;
                continue;
            }
        }
        let next = (p + skip(c)).min(s.len());
        out.extend_from_slice(&s[p..next]);
        p = next;
    }
}

/// A table separator row ("|---|:--:|")
fn is_table_rule(p: &[u8]) -> bool {
    p.iter().all(|&c| matches!(c, b'-' | b'|' | b':' | b' ' | b'\t')) && p.contains(&b'-')
}

fn plain(line: &[u8]) -> Vec<u8> {
    let line = &line[..line.iter().position(|&c| c == 0).unwrap_or(line.len())];
    let mut p = 0;
    let mut out = Vec::new();
    while matches!(at(line, p), b' ' | b'\t') {
        p += 1;
    }
    if at(line, p) == b'#' {
        while at(line, p) == b'#' {
            p += 1;
        }
        while at(line, p) == b' ' {
            p += 1;
        }
    }
    while at(line, p) == b'>' {
        p += 1;
        while at(line, p) == b' ' {
            p += 1;
        }
    }
    if matches!(at(line, p), b'-' | b'*' | b'+') && at(line, p + 1) == b' ' {
        p += 2;
    } else if at(line, p).is_ascii_digit() {
        let mut q = p;
        while at(line, q).is_ascii_digit() {
            q += 1;
        }
        if matches!(at(line, q), b'.' | b')') && at(line, q + 1) == b' ' {
            p = q + 2;
        }
    }
    if at(line, p) == b'|' {
        if !is_table_rule(&line[p..]) {
            // Cells between unescaped '|'
            let mut cell = p + 1;
            let mut q = cell;
            loop {
                if at(line, q) == b'\\' && at(line, q + 1) != 0 {
                    q += 2;
                    continue;
                }
                if at(line, q) != b'|' && at(line, q) != 0 {
                    q += 1;
                    continue;
                }
                let mut text = Vec::new();
                append_plain_inline(&mut text, line, cell, q);
                let text = glib::strip(&text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())]);
                if !text.is_empty() {
                    if !out.is_empty() {
                        out.extend_from_slice(" · ".as_bytes());
                    }
                    out.extend_from_slice(text);
                }
                if at(line, q) == 0 {
                    break;
                }
                cell = q + 1;
                q = cell;
            }
        }
    } else {
        append_plain_inline(&mut out, line, p, line.len());
    }
    // C kept the text up to a NUL
    out.truncate(out.iter().position(|&c| c == 0).unwrap_or(out.len()));
    while out.last() == Some(&b'\\') {
        out.pop(); // hard line break
    }
    glib::strip(&out).to_vec()
}

/// # Safety
/// `line` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn user_guide_plain(line: *const c_char) -> *mut c_char {
    strdup(&plain(cstr(line).unwrap_or_default()))
}

fn md_escape(text: &[u8]) -> Vec<u8> {
    // Not ']' and ')': "\[...\]" and "\(...\)" would be math
    let mut out = Vec::with_capacity(text.len());
    for &c in text {
        if b"\\`*_[<>|~$&!#".contains(&c) {
            out.push(b'\\');
        }
        out.push(c);
    }
    out
}

/// # Safety
/// `text` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn user_guide_md_escape(text: *const c_char) -> *mut c_char {
    strdup(&md_escape(cstr(text).unwrap_or_default()))
}

// ---- Sections ----

/// Heading level of line (1 to 6), 0 when it is not one
fn heading_level(line: &[u8]) -> usize {
    let n = line.iter().take_while(|&&c| c == b'#').count();
    if (1..=6).contains(&n) && n < line.len() && line[n] == b' ' {
        n
    } else {
        0
    }
}

/// line starts a block of its own: a list item, a table row or a quote
fn starts_block(line: &[u8]) -> bool {
    let p = line.iter().take_while(|&&c| c == b' ' || c == b'\t').count();
    let c = at(line, p);
    if matches!(c, b'-' | b'*' | b'+') && at(line, p + 1) == b' ' {
        return true;
    }
    if c == b'|' || c == b'>' {
        return true;
    }
    let q = p + line[p..].iter().take_while(|c| c.is_ascii_digit()).count();
    q > p && matches!(at(line, q), b'.' | b')') && at(line, q + 1) == b' '
}

/// line is text a paragraph may hold: not blank, not a table row
fn starts_text(line: &[u8]) -> bool {
    let p = line.iter().take_while(|&&c| c == b' ' || c == b'\t').count();
    at(line, p) != 0 && at(line, p) != b'|'
}

struct Section {
    /// Plain text, None: the page's top
    heading: Option<Vec<u8>>,
    /// The lines under it
    lines: Vec<Vec<u8>>,
}

/// Sections of markdown, and its first "# " heading (plain)
fn split_sections(markdown: &[u8]) -> (Vec<Section>, Option<Vec<u8>>) {
    let mut sections = vec![Section { heading: None, lines: Vec::new() }];
    let mut title = None;
    let mut in_code = false;
    let mut joinable = false; // the last line takes the next one
    for raw in markdown.split(|&c| c == b'\n') {
        let line = raw.strip_suffix(b"\r").unwrap_or(raw);
        if line.starts_with(b"```") {
            in_code = !in_code;
            joinable = false;
            continue;
        }
        let level = if in_code { 0 } else { heading_level(line) };
        if level == 1 && title.is_none() {
            title = Some(plain(line));
            joinable = false;
            continue;
        }
        if level > 0 {
            joinable = false;
            sections.push(Section { heading: Some(plain(line)), lines: Vec::new() });
            continue;
        }
        // A paragraph or a list item is one line: its lines joined
        let text = !in_code && !line.is_empty() && starts_text(line);
        let cur = sections.last_mut().expect("the top section");
        if text && joinable && !cur.lines.is_empty() && !starts_block(line) {
            let last = cur.lines.last_mut().expect("a line");
            last.push(b' ');
            last.extend_from_slice(&line[line.iter().take_while(|&&c| glib::is_space(c)).count()..]);
        } else {
            cur.lines.push(line.to_vec());
        }
        joinable = text;
    }
    (sections, title)
}

/// The Markdown excerpt of plain: cut around its first match, matches in
/// bold
fn make_excerpt(plain: &[u8], query: Option<&[u8]>) -> Vec<u8> {
    let starts = char_starts(plain);
    let len = (starts.len() - 1) as i64;
    let ranges = match_ranges(plain, query);
    let (mut from, mut to) = (0i64, len);
    if len > EXCERPT_CHARS {
        let first = ranges.first().map_or(0, |r| r.0 as i64);
        from = (first - EXCERPT_BEFORE).max(0);
        to = len.min(from + EXCERPT_CHARS);
        from = (to - EXCERPT_CHARS).max(0);
    }
    let byte = |offset: i64| starts[offset as usize];
    let mut out = if from > 0 { "…".as_bytes().to_vec() } else { Vec::new() };
    let mut pos = from;
    for i in 0..=ranges.len() {
        if pos >= to {
            break;
        }
        let (s, e) = ranges.get(i).map_or((to, to), |&(s, e)| (s as i64, e as i64));
        let s = s.clamp(pos, to);
        let e = e.clamp(s, to);
        out.extend(md_escape(&plain[byte(pos)..byte(s)]));
        if e > s {
            out.extend_from_slice(b"**");
            out.extend(md_escape(&plain[byte(s)..byte(e)]));
            out.extend_from_slice(b"**");
        }
        pos = e;
    }
    if to < len {
        out.extend_from_slice("…".as_bytes());
    }
    out
}

/// Number of words found in text
fn words_in(text: &[u8], words: &[Vec<u32>]) -> usize {
    let hay = fold_text(text);
    words.iter().filter(|w| find_word(&hay, w, 0).is_some()).count()
}

/// # Safety
/// `hit` is NULL or a UserGuideHit.
#[no_mangle]
pub unsafe extern "C" fn user_guide_hit_free(hit: *mut c_void) {
    let Some(h) = (hit as *mut UserGuideHit).as_mut() else { return };
    for p in [h.page, h.anchor, h.page_title, h.heading, h.excerpt] {
        glib::g_free(p.cast());
    }
    glib::g_free(hit);
}

struct Hit {
    page: Vec<u8>,
    anchor: Option<Vec<u8>>,
    page_title: Vec<u8>,
    heading: Option<Vec<u8>>,
    excerpt: Option<Vec<u8>>,
    score: c_int,
}

impl Hit {
    fn into_c(self) -> *mut UserGuideHit {
        let o = |s: &Option<Vec<u8>>| s.as_ref().map_or(null_mut(), |s| strdup(s));
        // SAFETY: a new structure with strings from g_malloc()
        unsafe {
            let h = glib::g_malloc0(std::mem::size_of::<UserGuideHit>()) as *mut UserGuideHit;
            *h = UserGuideHit { page: strdup(&self.page), anchor: o(&self.anchor), page_title: strdup(&self.page_title), heading: o(&self.heading), excerpt: o(&self.excerpt), score: self.score };
            h
        }
    }
}

/// Section s, as a hit for words, or None when a word is missing
fn search_section(page: &[u8], title: Option<&[u8]>, s: &Section, words: &[Vec<u32>], query: Option<&[u8]>) -> Option<Hit> {
    let head = fold_text(s.heading.as_deref().unwrap_or_default());
    let tit = fold_text(if s.heading.is_none() { title.unwrap_or_default() } else { b"" });
    let plains: Vec<Vec<u8>> = s.lines.iter().map(|l| plain(l)).collect();
    let folded: Vec<Vec<u32>> = plains.iter().map(|p| fold_text(p)).collect();
    let mut score: c_int = 0;
    for w in words {
        let in_head = find_word(&head, w, 0).is_some();
        let in_title = find_word(&tit, w, 0).is_some();
        let count: i64 = folded.iter().map(|f| count_word(f, w)).sum();
        if !(in_head || in_title || count > 0) {
            return None;
        }
        score += if in_title { 15 } else { 0 } + if in_head { 10 } else { 0 } + count.min(5) as c_int;
    }
    // The line with the most words (the first of those)
    let mut best_n = 0;
    let mut best = None;
    for p in &plains {
        let n = words_in(p, words);
        if n > best_n {
            best_n = n;
            best = Some(p);
        }
    }
    Some(Hit {
        page: page.to_vec(),
        anchor: s.heading.as_ref().map(|h| user_guide::anchor(h)),
        page_title: title.unwrap_or(page).to_vec(),
        heading: s.heading.clone(),
        excerpt: best.map(|b| make_excerpt(b, query)),
        score,
    })
}

fn search_text(page: &[u8], markdown: &[u8], query: Option<&[u8]>, hits: &mut Vec<Hit>) {
    let words = query_words(query);
    if words.is_empty() {
        return;
    }
    let (sections, title) = split_sections(markdown);
    for s in &sections {
        if let Some(hit) = search_section(page, title.as_deref(), s, &words, query) {
            hits.push(hit);
        }
    }
}

/// # Safety
/// `page`, `markdown` and `query` are NULL or C strings; `hits` NULL or a
/// GPtrArray of UserGuideHit.
#[no_mangle]
pub unsafe extern "C" fn user_guide_search_text(page: *const c_char, markdown: *const c_char, query: *const c_char, hits: *mut GPtrArray) {
    let (Some(page), Some(markdown)) = (cstr(page), cstr(markdown)) else { return };
    if hits.is_null() {
        return;
    }
    let mut found = Vec::new();
    search_text(page, markdown, cstr(query), &mut found);
    for h in found {
        glib::g_ptr_array_add(hits, h.into_c().cast());
    }
}

/// Every page searched: hits best first, at most MAX_HITS
fn search(query: Option<&[u8]>) -> Vec<Hit> {
    // SAFETY: a NULL-terminated vector of new strings
    let pages = unsafe {
        let v = user_guide::user_guide_pages();
        let items = glib::strv_items(v);
        glib::g_strfreev_notify(v.cast());
        items
    };
    // The guide's pages, its contents first, then the reference pages
    let mut found = Vec::new();
    for pass in 0..3 {
        for page in &pages {
            let home = page.as_slice() == USER_GUIDE_HOME;
            let guide = page.starts_with(b"user-guide/");
            if (pass == 0) != home || (pass == 1) != (guide && !home) {
                continue;
            }
            let p = glib::cstring(page);
            // SAFETY: a C string; a new string or NULL
            let text = unsafe { glib::take(user_guide::user_guide_read_localized(p.as_ptr())) };
            if let Some(text) = text {
                search_text(page, &text, query, &mut found);
            }
        }
    }
    // Best score first, then the order of the guide (a stable sort)
    found.sort_by(|a, b| b.score.cmp(&a.score));
    found.truncate(MAX_HITS);
    found
}

/// # Safety
/// `query` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn user_guide_search(query: *const c_char) -> *mut GPtrArray {
    let hits = glib::g_ptr_array_new_with_free_func(Some(user_guide_hit_free));
    for h in search(cstr(query)) {
        glib::g_ptr_array_add(hits, h.into_c().cast());
    }
    hits
}

/// # Safety
/// `query` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn user_guide_search_page(query: *const c_char) -> *mut c_char {
    let q = glib::strip(cstr(query).unwrap_or_default()).to_vec();
    let mut out = b"# ".to_vec();
    // TRANSLATORS: title of the Help tab's search results; %s is what was searched
    out.extend(glib::printf_s(&tr("Search: %s"), &md_escape(&q)));
    out.extend_from_slice(b"\n\n");
    let hits = search(Some(&q));
    if q.is_empty() {
        out.extend_from_slice(tr("Type words to search for in the search field above the page.").as_bytes());
        out.push(b'\n');
    } else if hits.is_empty() {
        out.extend_from_slice(tr("No section of the guide holds every word searched.").as_bytes());
        out.push(b'\n');
    } else {
        let n = hits.len() as u32;
        if hits.len() >= MAX_HITS {
            out.extend(glib::printf_u(&tr("The first %u sections that hold every word searched, best first:"), &[n]));
        } else {
            out.extend(glib::printf_u(&ntr("%u section holds every word searched:", "%u sections hold every word searched, best first:", n as u64), &[n]));
        }
        out.extend_from_slice(b"\n\n");
        for hit in &hits {
            let label = match &hit.heading {
                Some(h) => [&hit.page_title[..], " › ".as_bytes(), h].concat(),
                None => hit.page_title.clone(),
            };
            out.extend_from_slice(b"- [");
            out.extend(md_escape(&label));
            out.extend_from_slice(b"](");
            out.extend_from_slice(&hit.page);
            if let Some(a) = &hit.anchor {
                out.push(b'#');
                out.extend_from_slice(a);
            }
            out.push(b')');
            if let Some(e) = &hit.excerpt {
                out.extend_from_slice(b": ");
                out.extend_from_slice(e);
            }
            out.push(b'\n');
        }
    }
    strdup(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chars() {
        assert_eq!(get_char("é".as_bytes(), 0), 0xe9);
        assert_eq!(get_char(b"\xc3", 0), u32::MAX);
        assert_eq!(char_starts("aé".as_bytes()), vec![0, 1, 3]);
        assert_eq!(heading_level(b"## A"), 2);
        assert_eq!(heading_level(b"##"), 0);
        assert!(is_table_rule(b"|---|:-:|"));
        assert!(!is_table_rule(b"| a |"));
        assert_eq!(md_escape(b"a_b"), b"a\\_b");
    }
}
