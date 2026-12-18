//! Search the files of a project for a text (search/text_search.rs)

use crate::gettext::tr;
use crate::glib::{self, cstr, cstring, strdup, Gboolean, GErrorHead, GPtrArray};
use std::ffi::{c_char, c_int, c_void};
use std::io::Read;
use std::ptr::null_mut;
use crate::code::code_index::code_reference_free;

/// Files listed
pub const TEXT_SEARCH_MAX_FILES: u32 = 100000;

/// Bytes read in all
pub const TEXT_SEARCH_MAX_BYTES: u32 = 512 * 1024 * 1024;

/// CODE_INDEX_MAX_FILE_BYTES
pub const TEXT_SEARCH_MAX_FILE_BYTES: u32 = 4 * 1024 * 1024;

/// CODE_INDEX_MAX_REFERENCES
pub const TEXT_SEARCH_MAX_RESULTS: u32 = 5000;

/// TextSearchStop
pub const TEXT_SEARCH_MAX_RESULTS_HIT: c_int = 1;
pub const TEXT_SEARCH_MAX_BYTES_HIT: c_int = 2;

/// Limits (text_search.rs, code_index.rs)
const MAX_BYTES: usize = 512 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_RESULTS: u32 = 5000;
const BINARY_SNIFF: usize = 8192;
/// An invalid byte in fuzzy mode: matches nothing
const NO_CHAR: u32 = u32::MAX;
/// One file: bytes read at a time, and a line longer than this is cut
const FILE_BLOCK: usize = 1024 * 1024;
const FILE_LONG_LINE: usize = 16 * 1024 * 1024;

// GRegexCompileFlags
const REGEX_CASELESS: c_int = gtk4::glib::ffi::G_REGEX_CASELESS as c_int;
const REGEX_MULTILINE: c_int = gtk4::glib::ffi::G_REGEX_MULTILINE as c_int;
const REGEX_RAW: c_int = gtk4::glib::ffi::G_REGEX_RAW as c_int;
const REGEX_OPTIMIZE: c_int = gtk4::glib::ffi::G_REGEX_OPTIMIZE as c_int;
const REGEX_NEWLINE_ANYCRLF: c_int = gtk4::glib::ffi::G_REGEX_NEWLINE_ANYCRLF as c_int;
// TextSearchStop
const STOP_MAX_RESULTS: c_int = 1;
const STOP_MAX_BYTES: c_int = 2;

/// TextSearchOptions
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TextSearchOptions {
    match_case: Gboolean,
    whole_word: Gboolean,
    regex: Gboolean,
    fuzzy: Gboolean,
}

/// TextSearchStats
#[repr(C)]
pub struct TextSearchStats {
    stop: c_int,
    searched: u32,
    skipped_large: u32,
    too_complex: u32,
}

/// TextFileMatch
#[repr(C)]
pub struct TextFileMatch {
    pub(crate) count: u32,
    pub(crate) capped: Gboolean,
    pub(crate) line: c_int,
    pub(crate) column: c_int,
    pub(crate) length: c_int,
    pub(crate) text: *mut c_char,
    pub(crate) binary: Gboolean,
    pub(crate) unreadable: Gboolean,
    pub(crate) too_complex: Gboolean,
    pub(crate) bytes_read: u64,
}

impl TextFileMatch {
    pub(crate) fn empty() -> Self {
        TextFileMatch { count: 0, capped: 0, line: 0, column: 0, length: 0, text: null_mut(), binary: 0, unreadable: 0, too_complex: 0, bytes_read: 0 }
    }
}

/// CodeReference (code_index.rs)
#[repr(C)]
struct CodeReference {
    path: *mut c_char,
    line: c_int,
    column: c_int,
    length: c_int,
    text: *mut c_char,
}

extern "C" {
    fn g_regex_new(pattern: *const c_char, compile: c_int, matching: c_int, error: *mut *mut c_void) -> *mut c_void;
    fn g_regex_unref(regex: *mut c_void);
    fn g_regex_escape_string(string: *const c_char, length: c_int) -> *mut c_char;
    fn g_regex_match_full(regex: *const c_void, string: *const c_char, len: isize, start: c_int, options: c_int, info: *mut *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_match_info_matches(info: *const c_void) -> Gboolean;
    fn g_match_info_fetch_pos(info: *const c_void, n: c_int, start: *mut c_int, end: *mut c_int) -> Gboolean;
    fn g_match_info_next(info: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_match_info_free(info: *mut c_void);
    fn g_unichar_tolower(c: u32) -> u32;
    fn g_unichar_isspace(c: u32) -> Gboolean;
    fn g_utf8_get_char_validated(p: *const c_char, max_len: isize) -> u32;
    fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> Gboolean;
}

/// A compiled GRegex (NULL-safe, unreferenced when dropped)
struct Re(*mut c_void);

impl Drop for Re {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: our reference
            unsafe { g_regex_unref(self.0) }
        }
    }
}

fn compile(query: &[u8], opts: &TextSearchOptions, raw: bool, error: *mut *mut c_void) -> Re {
    let q = cstring(query);
    // SAFETY: C strings; GLib returns new strings and a new regex or NULL
    unsafe {
        let body = if opts.regex != 0 { query.to_vec() } else { glib::take(g_regex_escape_string(q.as_ptr(), -1)).unwrap_or_default() };
        let pattern = if opts.whole_word != 0 { [b"\\b(?:".as_slice(), &body, b")\\b"].concat() } else { body };
        let mut flags = REGEX_MULTILINE | REGEX_NEWLINE_ANYCRLF | REGEX_OPTIMIZE;
        if opts.match_case == 0 {
            flags |= REGEX_CASELESS;
        }
        if raw {
            flags |= REGEX_RAW;
        }
        let p = cstring(&pattern);
        Re(g_regex_new(p.as_ptr(), flags, 0, error))
    }
}

/// How one search runs (GRegex match data is not shared between threads)
struct Matcher {
    opts: TextSearchOptions,
    query: Vec<u8>,
    /// Byte comparison (exact case, or an ASCII query)
    literal: bool,
    /// For valid UTF-8 texts
    utf8_re: Option<Re>,
    /// For the others (bytes), made when first needed
    raw_re: Option<Re>,
    /// Fuzzy: the letters to find, case folded
    fuzzy: Option<Vec<u32>>,
    /// Fuzzy: the current line, and the byte offset of each char then its
    /// length
    chars: Vec<u32>,
    offsets: Vec<u32>,
    /// The regular expression gave up on the current text
    failed: bool,
    /// One file: count the matches up to this, keep the first; 0: keep all
    max_count: u32,
    count: u32,
    /// Line of the text searched in the file
    line_base: c_int,
}

impl Matcher {
    /// None when there is nothing to search (an empty query or an invalid
    /// regular expression)
    fn new(query: &[u8], opts: TextSearchOptions) -> Option<Matcher> {
        let mut m = Matcher {
            opts,
            query: query.to_vec(),
            literal: false,
            utf8_re: None,
            raw_re: None,
            fuzzy: None,
            chars: Vec::new(),
            offsets: Vec::new(),
            failed: false,
            max_count: 0,
            count: 0,
            line_base: 0,
        };
        if opts.fuzzy != 0 {
            let valid = glib::make_valid(query);
            let letters: Vec<u32> = String::from_utf8_lossy(&valid)
                .chars()
                .map(|c| c as u32)
                // SAFETY: a Unicode character
                .filter(|&c| unsafe { g_unichar_isspace(c) } == 0)
                .map(|c| m.fold(c))
                .collect();
            let any = !letters.is_empty();
            m.fuzzy = Some(letters);
            return any.then_some(m);
        }
        if opts.regex == 0 && opts.whole_word == 0 && (opts.match_case != 0 || query.is_ascii()) {
            m.literal = true;
            return Some(m);
        }
        let re = compile(query, &opts, false, null_mut());
        if re.0.is_null() {
            return None;
        }
        m.utf8_re = Some(re);
        Some(m)
    }

    fn fold(&self, c: u32) -> u32 {
        if self.opts.match_case != 0 || c == NO_CHAR {
            c
        } else {
            // SAFETY: a character
            unsafe { g_unichar_tolower(c) }
        }
    }

    /// A match of len bytes at hit (on the cursor's line, cut at its end);
    /// false when the limit is reached
    fn add_ref(&mut self, out: *mut GPtrArray, path: &[u8], c: &Cursor, text: &[u8], hit: usize, mut len: usize) -> bool {
        // SAFETY: out is a GPtrArray of CodeReference
        let out_len = unsafe { (*out).len };
        if self.max_count > 0 {
            self.count += 1;
            if out_len > 0 {
                return self.count < self.max_count; // only the first is kept
            }
        } else if out_len >= MAX_RESULTS {
            return false;
        }
        let span = &text[hit..(hit + len).min(text.len())];
        if let Some(nl) = span.iter().position(|&b| b == b'\n') {
            len = nl;
        }
        // SAFETY: a new CodeReference with strings from g_malloc()
        unsafe {
            let r = glib::g_malloc0(std::mem::size_of::<CodeReference>()) as *mut CodeReference;
            *r = CodeReference {
                path: strdup(path),
                line: self.line_base.wrapping_add(c.line),
                column: (hit - c.line_start) as c_int,
                length: len as c_int,
                text: strdup(&shown_line(&text[c.line_start..])),
            };
            glib::g_ptr_array_add(out, r.cast());
        }
        self.max_count == 0 || self.count < self.max_count
    }

    fn search_literal(&mut self, path: &[u8], text: &[u8], out: *mut GPtrArray) -> bool {
        let n = self.query.len();
        let exact = self.opts.match_case != 0;
        let query = self.query.clone();
        let first_lo = query[0].to_ascii_lowercase();
        let mut c = Cursor::default();
        let mut q = 0;
        while q + n <= text.len() {
            let hit = if exact {
                text[q] == query[0] && text[q..q + n] == query[..]
            } else {
                // g_ascii_strncasecmp() stops at a NUL of the text: no match there
                text[q].to_ascii_lowercase() == first_lo && text[q..q + n].iter().zip(&query).all(|(&a, &b)| a != 0 && a.to_ascii_lowercase() == b.to_ascii_lowercase())
            };
            if hit {
                c.move_to(text, q);
                if !self.add_ref(out, path, &c, text, q, n) {
                    return false;
                }
                q += n - 1; // the next occurrence starts after this one (no overlaps)
            }
            q += 1;
        }
        true
    }

    fn search_regex(&mut self, path: &[u8], text: &[u8], out: *mut GPtrArray) -> bool {
        let re = if glib::utf8_valid(text) {
            self.utf8_re.as_ref().map_or(null_mut(), |r| r.0)
        } else {
            if self.raw_re.is_none() {
                self.raw_re = Some(compile(&self.query.clone(), &self.opts, true, null_mut()));
            }
            self.raw_re.as_ref().map_or(null_mut(), |r| r.0)
        };
        if re.is_null() {
            return true;
        }
        let mut go_on = true;
        let mut c = Cursor::default();
        let mut info: *mut c_void = null_mut();
        let mut err: *mut c_void = null_mut();
        // SAFETY: text holds len bytes, kept while info lives
        unsafe {
            // An empty slice's pointer is dangling: GLib reads the string
            let ptr = if text.is_empty() { c"".as_ptr() } else { text.as_ptr().cast() };
            g_regex_match_full(re, ptr, text.len() as isize, 0, 0, &mut info, &mut err);
            while err.is_null() && g_match_info_matches(info) != 0 {
                let (mut s, mut e) = (0, 0);
                if g_match_info_fetch_pos(info, 0, &mut s, &mut e) != 0 && e > s {
                    c.move_to(text, s as usize);
                    if !self.add_ref(out, path, &c, text, s as usize, (e - s) as usize) {
                        go_on = false;
                        break;
                    }
                }
                if g_match_info_next(info, &mut err) == 0 {
                    break;
                }
            }
            if !err.is_null() {
                self.failed = true; // the matches after this point are lost
                glib::g_error_free(err);
            }
            g_match_info_free(info);
        }
        go_on
    }

    /// Decode a line into chars / offsets (invalid bytes as NO_CHAR)
    fn decode_line(&mut self, line: &[u8]) {
        self.chars.clear();
        self.offsets.clear();
        let mut i = 0;
        while i < line.len() {
            // SAFETY: line[i..] holds line.len() - i bytes
            let mut c = unsafe { g_utf8_get_char_validated(line[i..].as_ptr().cast(), (line.len() - i) as isize) };
            let mut step = 1;
            if c == u32::MAX || c == u32::MAX - 1 {
                c = NO_CHAR;
            } else {
                step = utf8_skip(line[i]);
            }
            let c = self.fold(c);
            self.chars.push(c);
            self.offsets.push(i as u32);
            i += step;
        }
        self.offsets.push(line.len() as u32);
    }

    /// The shortest span of the line holding the letters in order (the
    /// leftmost of equal ones), in chars [from, to)
    fn shortest_span(&self) -> Option<(usize, usize)> {
        let a = &self.chars;
        let q = self.fuzzy.as_deref().unwrap_or_default();
        let off = &self.offsets;
        let (n, k) = (a.len(), q.len());
        let mut best: Option<(usize, usize)> = None;
        let mut i = 0;
        while i < n {
            // Forward: the first end of a span starting at i or later
            let (mut j, mut e) = (0, i);
            while e < n && j < k {
                if a[e] == q[j] {
                    j += 1;
                }
                e += 1;
            }
            if j < k {
                break;
            }
            // Backward: the latest start for that end
            let mut s = e;
            let mut r = k as isize - 1;
            while r >= 0 {
                if a[s - 1] == q[r as usize] {
                    r -= 1;
                }
                s -= 1;
            }
            if best.map_or(true, |(f, t)| off[e].wrapping_sub(off[s]) < off[t].wrapping_sub(off[f])) {
                best = Some((s, e));
            }
            i = s + 1;
        }
        best
    }

    fn search_fuzzy(&mut self, path: &[u8], text: &[u8], out: *mut GPtrArray) -> bool {
        let mut c = Cursor::default();
        let mut line = 0;
        while line < text.len() {
            let nl = text[line..].iter().position(|&b| b == b'\n').map(|p| line + p);
            let ll = nl.unwrap_or(text.len()) - line;
            self.decode_line(&text[line..line + ll]);
            if let Some((from, to)) = self.shortest_span() {
                let (f, t) = (self.offsets[from] as usize, self.offsets[to] as usize);
                c.move_to(text, line);
                if !self.add_ref(out, path, &c, text, line + f, t - f) {
                    return false;
                }
            }
            match nl {
                Some(nl) => line = nl + 1,
                None => break,
            }
        }
        true
    }

    /// Matches in one text; false when the limit is reached
    fn search_text(&mut self, path: &[u8], text: &[u8], out: *mut GPtrArray) -> bool {
        if self.fuzzy.is_some() {
            self.search_fuzzy(path, text, out)
        } else if self.literal {
            self.search_literal(path, text, out)
        } else {
            self.search_regex(path, text, out)
        }
    }
}

/// g_utf8_next_char(): the length of the sequence a lead byte starts
fn utf8_skip(lead: u8) -> usize {
    match lead {
        0x00..=0xbf => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        0xf8..=0xfb => 5,
        0xfc..=0xfd => 6,
        _ => 1,
    }
}

/// Position in a text: the line of `at`, kept while moving forward
#[derive(Default)]
struct Cursor {
    at: usize,
    line_start: usize,
    line: c_int,
}

impl Cursor {
    fn move_to(&mut self, text: &[u8], to: usize) {
        for (i, &b) in text[self.at..to].iter().enumerate() {
            if b == b'\n' {
                self.line += 1;
                self.line_start = self.at + i + 1;
            }
        }
        self.at = to;
    }
}

fn is_binary(text: &[u8]) -> bool {
    text[..text.len().min(BINARY_SNIFF)].contains(&0)
}

/// The line at the start of text as shown: tabs and CR as spaces (columns
/// stay right), valid UTF-8, up to its first NUL as C keeps it
fn shown_line(text: &[u8]) -> Vec<u8> {
    let end = text.iter().position(|&b| b == b'\n' || b == 0).unwrap_or(text.len());
    let raw: Vec<u8> = text[..end].iter().map(|&b| if b == b'\t' || b == b'\r' { b' ' } else { b }).collect();
    if glib::utf8_valid(&raw) {
        raw
    } else {
        glib::make_valid(&raw)
    }
}

/// # Safety
/// `query` is NULL or a C string; `opts` NULL or TextSearchOptions.
pub unsafe extern "C" fn text_search_check(query: *const c_char, opts: *const TextSearchOptions) -> *mut c_char {
    let (Some(q), Some(o)) = (cstr(query), opts.as_ref()) else { return null_mut() };
    if o.fuzzy != 0 || o.regex == 0 {
        return null_mut();
    }
    let mut err: *mut c_void = null_mut();
    let re = compile(q, o, false, &mut err);
    if !re.0.is_null() {
        return null_mut();
    }
    let why = strdup(cstr((*(err as *mut GErrorHead)).message).unwrap_or_default());
    glib::g_error_free(err);
    why
}

/// # Safety
/// `opts` is NULL or TextSearchOptions.
pub unsafe extern "C" fn text_search_describe(opts: *const TextSearchOptions) -> *mut c_char {
    let o = opts.as_ref();
    // TRANSLATORS: the search options, a list separated by ", "
    let mut s = if o.is_some_and(|o| o.match_case != 0) { tr("case sensitive") } else { tr("any case") }.into_bytes();
    if let Some(o) = o {
        if o.fuzzy != 0 {
            s.extend_from_slice(b", ");
            s.extend_from_slice(tr("letters in order").as_bytes());
        } else {
            if o.whole_word != 0 {
                s.extend_from_slice(b", ");
                s.extend_from_slice(tr("whole word").as_bytes());
            }
            if o.regex != 0 {
                s.extend_from_slice(b", ");
                s.extend_from_slice(tr("regex").as_bytes());
            }
        }
    }
    strdup(&s)
}

/// g_stat(): the size of a regular file, None for anything else
fn regular_size(path: &[u8]) -> Option<u64> {
    let meta = std::fs::metadata(glib::path_from_bytes(path)).ok()?;
    meta.is_file().then(|| meta.len())
}

unsafe extern "C" fn reference_free(p: *mut c_void) {
    code_reference_free(p.cast());
}

/// # Safety
/// `query` is NULL or a C string; `opts` NULL or TextSearchOptions; `files`
/// NULL or a GPtrArray of C strings; `stats` NULL or TextSearchStats.
pub unsafe extern "C" fn text_search_files(query: *const c_char, opts: *const TextSearchOptions, files: *mut GPtrArray, cancellable: *mut c_void, stats: *mut TextSearchStats) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(reference_free));
    let mut unused = TextSearchStats { stop: 0, searched: 0, skipped_large: 0, too_complex: 0 };
    let stats = stats.as_mut().unwrap_or(&mut unused);
    *stats = TextSearchStats { stop: 0, searched: 0, skipped_large: 0, too_complex: 0 };
    let (Some(q), Some(o)) = (cstr(query).filter(|q| !q.is_empty()), opts.as_ref()) else { return out };
    if files.is_null() {
        return out;
    }
    let Some(mut m) = Matcher::new(q, *o) else { return out };
    // Files in path order: the results come out sorted
    let mut sorted: Vec<&[u8]> = glib::ptr_array_items::<c_char>(files).iter().map(|&p| cstr(p).unwrap_or_default()).collect();
    sorted.sort();
    let mut budget = MAX_BYTES;
    for path in sorted {
        if g_cancellable_is_cancelled(cancellable) != 0 {
            break;
        }
        let Some(size) = regular_size(path) else { continue };
        if size > MAX_FILE_BYTES {
            stats.skipped_large += 1;
            continue;
        }
        if size as usize > budget {
            stats.stop = STOP_MAX_BYTES;
            break;
        }
        let Ok(text) = std::fs::read(glib::path_from_bytes(path)) else { continue };
        budget = budget.wrapping_sub(text.len());
        let mut go_on = true;
        if !is_binary(&text) {
            m.failed = false;
            go_on = m.search_text(path, &text, out);
            stats.searched += 1;
            if m.failed {
                stats.too_complex += 1;
            }
        }
        if !go_on {
            stats.stop = STOP_MAX_RESULTS;
            break;
        }
    }
    out
}

/// TextMatcher (opaque to C)
pub struct TextMatcher {
    m: Matcher,
}

/// # Safety
/// `query` is NULL or a C string; `opts` NULL or TextSearchOptions.
pub unsafe extern "C" fn text_matcher_new(query: *const c_char, opts: *const TextSearchOptions) -> *mut TextMatcher {
    let (Some(q), Some(o)) = (cstr(query).filter(|q| !q.is_empty()), opts.as_ref()) else { return null_mut() };
    match Matcher::new(q, *o) {
        Some(m) => Box::into_raw(Box::new(TextMatcher { m })),
        None => null_mut(),
    }
}

/// # Safety
/// `tm` is NULL or from text_matcher_new().
pub unsafe extern "C" fn text_matcher_free(tm: *mut TextMatcher) {
    if !tm.is_null() {
        drop(Box::from_raw(tm));
    }
}

/// # Safety
/// `fm` is NULL or a TextFileMatch.
pub unsafe extern "C" fn text_file_match_clear(fm: *mut TextFileMatch) {
    if let Some(fm) = fm.as_mut() {
        glib::g_free(fm.text.cast());
        *fm = TextFileMatch::empty();
    }
}

/// # Safety
/// `tm` is NULL or from text_matcher_new(); `path` a C string; `text` NULL
/// or len bytes; `out` a GPtrArray of CodeReference.
pub unsafe extern "C" fn text_matcher_search_text(tm: *mut TextMatcher, path: *const c_char, first_line: c_int, text: *const c_char, len: usize, out: *mut GPtrArray) -> Gboolean {
    let Some(tm) = tm.as_mut() else { return 1 };
    if text.is_null() {
        return 1;
    }
    let m = &mut tm.m;
    m.max_count = 0;
    m.line_base = first_line;
    m.failed = false;
    let text = if len == 0 { &[][..] } else { std::slice::from_raw_parts(text.cast::<u8>(), len) };
    m.search_text(cstr(path).unwrap_or_default(), text, out) as Gboolean
}

/// fread() of up to buf.len() bytes: what it read, and whether it failed
fn read_block(f: &mut std::fs::File, buf: &mut [u8]) -> (usize, bool) {
    let mut got = 0;
    while got < buf.len() {
        match f.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return (got, true),
        }
    }
    (got, false)
}

/// # Safety
/// `tm` is NULL or from text_matcher_new(); `path` NULL or a C string;
/// `out` a TextFileMatch.
pub unsafe extern "C" fn text_matcher_search_file(tm: *mut TextMatcher, path: *const c_char, max_count: u32, cancellable: *mut c_void, out: *mut TextFileMatch) -> Gboolean {
    let out = &mut *out;
    *out = TextFileMatch::empty();
    let (Some(tm), Some(path)) = (tm.as_mut(), cstr(path)) else { return 0 };
    let Ok(mut f) = std::fs::File::open(glib::path_from_bytes(path)) else {
        out.unreadable = 1;
        return 0;
    };
    let m = &mut tm.m;
    m.max_count = max_count.max(1);
    m.count = 0;
    m.line_base = 0;
    let refs = glib::g_ptr_array_new_with_free_func(Some(reference_free));
    let mut buf: Vec<u8> = Vec::with_capacity(FILE_BLOCK);
    let (mut first, mut eof, mut go_on) = (true, false, true);
    while go_on && !eof {
        if g_cancellable_is_cancelled(cancellable) != 0 {
            break;
        }
        let have = buf.len();
        buf.resize(have + FILE_BLOCK, 0);
        let (got, failed) = read_block(&mut f, &mut buf[have..]);
        buf.truncate(have + got);
        out.bytes_read += got as u64;
        if got < FILE_BLOCK {
            if failed {
                out.unreadable = 1;
            }
            eof = true;
        }
        if first {
            first = false;
            if is_binary(&buf) {
                out.binary = 1;
                break;
            }
        }
        // Whole lines only, but the last bytes at the end of the file and a
        // line too long to keep
        let mut upto = buf.len();
        if !eof {
            match buf.iter().rposition(|&b| b == b'\n') {
                Some(nl) => upto = nl + 1,
                None if buf.len() < FILE_LONG_LINE => continue, // read on to the end of the line
                None => {}
            }
        }
        m.failed = false;
        go_on = m.search_text(path, &buf[..upto], refs);
        m.line_base = m.line_base.wrapping_add(buf[..upto].iter().filter(|&&b| b == b'\n').count() as c_int);
        if m.failed {
            out.too_complex = 1;
        }
        buf.drain(..upto);
    }
    out.count = m.count;
    out.capped = (!go_on) as Gboolean;
    if let Some(&r) = glib::ptr_array_items::<CodeReference>(refs).first() {
        out.line = (*r).line;
        out.column = (*r).column;
        out.length = (*r).length;
        out.text = (*r).text;
        (*r).text = null_mut();
    }
    glib::g_ptr_array_unref(refs);
    m.max_count = 0;
    (out.count > 0) as Gboolean
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shown() {
        assert_eq!(shown_line(b"a\tb\rc\nd"), b"a b c");
        assert_eq!(shown_line(b"x\0y"), b"x");
    }

    #[test]
    fn cursor_lines() {
        let t = b"ab\ncd\nef";
        let mut c = Cursor::default();
        c.move_to(t, 7);
        assert_eq!((c.line, c.line_start), (2, 6));
    }
}
