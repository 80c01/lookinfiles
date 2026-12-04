//! The built-in scanner of LaTeX and BibTeX (src/code/code_scan_tex.h)

use crate::glib::{self, cstr, cstring, Gboolean, GPtrArray};
use std::ffi::{c_char, c_int, c_void};

/// The longest argument read ({title}, {key}): an unclosed brace stops there
const GROUP_MAX: usize = 4096;
/// Heading level of a beamer frame (below \subparagraph)
const FRAME_LEVEL: c_int = 8;
// CodeSymbolKind
const SYM_MACRO: c_int = 2;
const SYM_TYPE: c_int = 3;
const SYM_LABEL: c_int = 10;
const SYM_REFERENCE: c_int = 11;

extern "C" {
    fn code_symbol_new(name: *const c_char, name_len: usize, kind: c_int, declaration: Gboolean, line: c_int, column: c_int, line_text: *const c_char, line_len: usize) -> *mut c_void;
    fn code_symbol_free(sym: *mut c_void);
    fn code_outline_entry_new(name: *const c_char, detail: *const c_char, container: *const c_char, kind: c_int, line: c_int, column: c_int) -> *mut c_void;
    fn code_outline_heading_new(text: *const c_char, level: c_int, line: c_int) -> *mut OutlineHead;
    fn code_outline_entries_new() -> *mut GPtrArray;
}

/// CodeOutlineEntry (code_outline_tree.h)
#[repr(C)]
struct OutlineHead {
    name: *mut c_char,
    detail: *mut c_char,
    container: *mut c_char,
    kind: c_int,
    level: c_int,
    declaration: Gboolean,
    line: c_int,
    column: c_int,
}

struct Scan<'a> {
    t: &'a [u8],
    p: usize,
    /// Of p, 0-based
    line: c_int,
    line_start: usize,
    /// Symbols named so only
    only: Option<&'a [u8]>,
    symbols: *mut GPtrArray,
    outline: *mut GPtrArray,
    /// In a frame that has no title yet
    frame_untitled: bool,
}

/// A place in the text: its line and the start of that line
#[derive(Clone, Copy)]
struct Place {
    at: usize,
    line: c_int,
    line_start: usize,
}

fn is_letter(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'@'
}

impl Scan<'_> {
    fn end(&self) -> usize {
        self.t.len()
    }

    fn at(&self, i: usize) -> u8 {
        self.t[i]
    }

    fn move_to(&mut self, to: usize) {
        let to = to.min(self.end());
        for q in self.p..to {
            if self.t[q] == b'\n' {
                self.line += 1;
                self.line_start = q + 1;
            }
        }
        self.p = to;
    }

    fn here(&self) -> Place {
        Place { at: self.p, line: self.line, line_start: self.line_start }
    }

    /// Spaces and tabs, and new lines too when lines is true
    fn skip_spaces(&mut self, lines: bool) {
        let mut q = self.p;
        while q < self.end() && matches!(self.t[q], b' ' | b'\t' | b'\r' | b'\n') && (lines || self.t[q] != b'\n') {
            q += 1;
        }
        self.move_to(q);
    }

    /// The end of a comment: the new line ending it (or the end of the text)
    fn comment_end(&self, q: usize) -> usize {
        self.t[q..].iter().position(|&c| c == b'\n').map_or(self.end(), |i| q + i)
    }

    /// The closing bracket matching the one at q (braces, then close), over
    /// escapes and comments; None when there is none within GROUP_MAX bytes
    fn matching(&self, q: usize, close: u8) -> Option<usize> {
        let mut depth = 0;
        let lim = if self.end() - q > GROUP_MAX { q + GROUP_MAX } else { self.end() };
        let mut q = q + 1;
        while q < lim {
            let c = self.t[q];
            if c == b'\\' {
                q += 1;
            } else if c == b'%' {
                q = self.comment_end(q);
            } else if c == b'{' {
                depth += 1;
            } else if c == b'}' && depth > 0 {
                depth -= 1;
            } else if c == close && depth == 0 {
                return Some(q);
            } else if c == b'}' {
                return None; // the group around closes first
            }
            q += 1;
        }
        None
    }

    /// An optional argument [..] or a beamer overlay <..> at p, skipped
    fn skip_optional(&mut self, open: u8, close: u8) -> bool {
        if self.p >= self.end() || self.at(self.p) != open {
            return false;
        }
        let Some(q) = self.matching(self.p, close) else { return false };
        self.move_to(q + 1);
        true
    }

    fn skip_star(&mut self) {
        if self.p < self.end() && self.at(self.p) == b'*' {
            self.move_to(self.p + 1);
        }
    }

    /// A group {..} at p (after spaces, over new lines when lines is true):
    /// where its content starts and where it stops; p after it
    fn read_group(&mut self, lines: bool) -> Option<(Place, usize)> {
        self.skip_spaces(lines);
        if self.p >= self.end() || self.at(self.p) != b'{' {
            return None;
        }
        let close = self.matching(self.p, b'}')?;
        self.move_to(self.p + 1);
        let place = self.here();
        self.move_to(close + 1);
        Some((place, close))
    }

    /// A command name, "\name" or "{\name}" at p: the name without the
    /// backslash
    fn read_csname(&mut self) -> Option<(Place, usize)> {
        self.skip_spaces(true);
        let braced = self.p < self.end() && self.at(self.p) == b'{';
        if braced {
            self.move_to(self.p + 1);
            self.skip_spaces(true);
        }
        if self.p + 1 >= self.end() || self.at(self.p) != b'\\' {
            return None;
        }
        let name = self.p + 1;
        let mut q = name;
        while q < self.end() && is_letter(self.t[q]) {
            q += 1;
        }
        if q == name {
            q += 1; // a one-character name: \,
        }
        self.move_to(name);
        let place = self.here();
        self.move_to(q);
        if braced {
            self.skip_spaces(true);
            if self.p < self.end() && self.at(self.p) == b'}' {
                self.move_to(self.p + 1);
            }
        }
        Some((place, q))
    }

    /// [start, stop) trimmed; None when nothing is left or it holds a macro
    /// parameter (#1: a heading or label inside a definition)
    fn trimmed(&self, mut start: usize, mut stop: usize) -> Option<(usize, usize)> {
        while start < stop && glib::is_space(self.t[start]) {
            start += 1;
        }
        while stop > start && glib::is_space(self.t[stop - 1]) {
            stop -= 1;
        }
        (stop > start && !self.t[start..stop].contains(&b'#')).then_some((start, stop))
    }

    unsafe fn add_symbol(&mut self, place: Place, stop: usize, kind: c_int) {
        let Some((start, stop)) = self.trimmed(place.at, stop) else { return };
        let name = &self.t[start..stop];
        if name.contains(&b'\n') {
            return; // a key is on one line
        }
        if self.only.is_some_and(|o| o != name) {
            return;
        }
        let le = self.comment_end(place.line_start);
        let column = (start - place.line_start) as c_int;
        if !self.symbols.is_null() {
            let line_text = &self.t[place.line_start..le];
            glib::g_ptr_array_add(self.symbols, code_symbol_new(name.as_ptr().cast(), name.len(), kind, 0, place.line, column, line_text.as_ptr().cast(), line_text.len()));
        }
        if !self.outline.is_null() {
            let valid = cstring(&glib::make_valid(name));
            glib::g_ptr_array_add(self.outline, code_outline_entry_new(valid.as_ptr(), std::ptr::null(), std::ptr::null(), kind, place.line, column));
        }
    }

    unsafe fn add_heading(&mut self, place: Place, stop: usize, level: c_int) {
        if self.outline.is_null() {
            return;
        }
        let Some((start, stop)) = self.trimmed(place.at, stop) else { return };
        let title = cstring(&self.t[start..stop]); // g_strndup(): up to a NUL
        let e = code_outline_heading_new(title.as_ptr(), level, place.line);
        if e.is_null() {
            return;
        }
        (*e).column = (start - place.line_start) as c_int;
        glib::g_ptr_array_add(self.outline, e.cast());
    }

    /// \begin{name} of a verbatim environment: skip to after its \end{name}
    fn skip_verbatim(&mut self, name: &[u8]) {
        let end = [&b"\\end{"[..], glib::until_nul(name), b"}"].concat();
        // g_strstr_len(): the text up to a NUL
        let hay = glib::until_nul(&self.t[self.p..]);
        let found = hay.windows(end.len()).position(|w| w == &end[..]);
        let to = found.map_or(self.end(), |i| self.p + i + end.len());
        self.move_to(to);
    }

    /// \verb|text|: skip the text (on its line)
    fn skip_verb(&mut self) {
        self.skip_star();
        if self.p >= self.end() || glib::is_space(self.at(self.p)) || is_letter(self.at(self.p)) {
            return;
        }
        let delim = self.at(self.p);
        let mut q = self.p + 1;
        while q < self.end() && self.t[q] != delim && self.t[q] != b'\n' {
            q += 1;
        }
        self.move_to(if q < self.end() && self.t[q] == delim { q + 1 } else { q });
    }

    unsafe fn frame_begun(&mut self) {
        // \begin{frame}<overlay>[options]{Title}{Subtitle}, the title on the line
        loop {
            self.skip_spaces(false);
            if !self.skip_optional(b'<', b'>') && !self.skip_optional(b'[', b']') {
                break;
            }
        }
        if let Some((place, stop)) = self.read_group(false) {
            self.add_heading(place, stop, FRAME_LEVEL);
            self.frame_untitled = false;
        } else {
            self.frame_untitled = true;
        }
    }

    /// The command name just read, p after it
    unsafe fn command(&mut self, name: &[u8]) {
        let level = section_level(name);
        if level > 0 {
            self.skip_star();
            self.skip_spaces(true);
            self.skip_optional(b'[', b']');
            if let Some((place, stop)) = self.read_group(true) {
                self.add_heading(place, stop, level);
            }
        } else if name == b"label" {
            if let Some((place, stop)) = self.read_group(true) {
                self.add_symbol(place, stop, SYM_LABEL);
            }
        } else if name == b"bibitem" {
            self.skip_spaces(true);
            self.skip_optional(b'[', b']');
            if let Some((place, stop)) = self.read_group(true) {
                self.add_symbol(place, stop, SYM_REFERENCE);
            }
        } else if MACRO_DEFS.contains(&name) {
            self.skip_star();
            if let Some((place, stop)) = self.read_csname() {
                self.add_symbol(place, stop, SYM_MACRO);
            }
        } else if ENV_DEFS.contains(&name) {
            self.skip_star();
            if let Some((place, stop)) = self.read_group(true) {
                self.add_symbol(place, stop, SYM_TYPE);
            }
        } else if name == b"begin" {
            let Some((place, stop)) = self.read_group(true) else { return };
            let t = self.t;
            let env = &t[place.at..stop];
            if VERBATIM.contains(&env) {
                self.skip_verbatim(env);
            } else if env == b"frame" {
                self.frame_begun();
            }
        } else if name == b"end" {
            if let Some((place, stop)) = self.read_group(true) {
                if &self.t[place.at..stop] == b"frame" {
                    self.frame_untitled = false;
                }
            }
        } else if name == b"frametitle" {
            self.skip_spaces(true);
            self.skip_optional(b'<', b'>');
            self.skip_optional(b'[', b']');
            if let Some((place, stop)) = self.read_group(true) {
                if self.frame_untitled {
                    self.add_heading(place, stop, FRAME_LEVEL);
                    self.frame_untitled = false;
                }
            }
        } else if name == b"verb" {
            self.skip_verb();
        }
    }

    /// "@article{key," at p (first on its line)
    unsafe fn bib_entry(&mut self) {
        let type_ = self.p + 1;
        let mut q = type_;
        while q < self.end() && self.t[q].is_ascii_alphabetic() {
            q += 1;
        }
        let kind = &self.t[type_..q];
        self.move_to(q);
        if kind.is_empty() || kind.eq_ignore_ascii_case(b"string") || kind.eq_ignore_ascii_case(b"comment") || kind.eq_ignore_ascii_case(b"preamble") {
            return;
        }
        self.skip_spaces(true);
        if self.p >= self.end() || (self.at(self.p) != b'{' && self.at(self.p) != b'(') {
            return;
        }
        self.move_to(self.p + 1);
        self.skip_spaces(true);
        let place = self.here();
        let mut q = self.p;
        while q < self.end() && !matches!(self.t[q], b',' | b'}' | b')') && !glib::is_space(self.t[q]) {
            q += 1;
        }
        if q > self.p {
            self.add_symbol(place, q, SYM_REFERENCE);
        }
        self.move_to(q);
    }

    unsafe fn scan(&mut self) {
        let mut line_head = true; // only white space since the start of the line
        while self.p < self.end() {
            let c = self.at(self.p);
            if c == b'%' {
                self.move_to(self.comment_end(self.p));
            } else if c == b'\n' {
                self.move_to(self.p + 1);
                line_head = true;
                continue;
            } else if c == b'@' && line_head {
                self.bib_entry();
            } else if c == b'\\' {
                let name = self.p + 1;
                let mut q = name;
                while q < self.end() && is_letter(self.t[q]) {
                    q += 1;
                }
                if q == name {
                    // \% \{ \\ ...
                    self.move_to(if q < self.end() && self.t[q] != b'\n' { q + 1 } else { q });
                } else {
                    self.move_to(q);
                    let t = self.t;
                    self.command(&t[name..q]);
                }
            } else {
                if !matches!(c, b' ' | b'\t' | b'\r') {
                    line_head = false;
                }
                self.move_to(self.p + 1);
                continue;
            }
            line_head = false;
        }
    }
}

fn section_level(name: &[u8]) -> c_int {
    match name {
        b"part" => 1,
        b"chapter" | b"addchap" => 2,
        b"section" | b"addsec" => 3,
        b"subsection" => 4,
        b"subsubsection" => 5,
        b"paragraph" => 6,
        b"subparagraph" => 7,
        _ => 0,
    }
}

const MACRO_DEFS: [&[u8]; 15] = [
    b"newcommand",
    b"renewcommand",
    b"providecommand",
    b"DeclareRobustCommand",
    b"NewDocumentCommand",
    b"RenewDocumentCommand",
    b"ProvideDocumentCommand",
    b"DeclareDocumentCommand",
    b"DeclareMathOperator",
    b"newrobustcmd",
    b"def",
    b"gdef",
    b"edef",
    b"xdef",
    b"let",
];
const ENV_DEFS: [&[u8]; 5] = [b"newenvironment", b"renewenvironment", b"NewDocumentEnvironment", b"RenewDocumentEnvironment", b"newtheorem"];
const VERBATIM: [&[u8]; 10] = [b"verbatim", b"verbatim*", b"Verbatim", b"Verbatim*", b"BVerbatim", b"lstlisting", b"minted", b"comment", b"filecontents", b"filecontents*"];

unsafe fn text<'a>(text: *const c_char, len: usize) -> &'a [u8] {
    if len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(text.cast(), len)
    }
}

/// # Safety
/// `t` is NULL or holds len bytes; `only_name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn code_scan_tex(t: *const c_char, len: usize, only_name: *const c_char) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(code_symbol_free));
    if t.is_null() {
        return out;
    }
    let mut s = Scan { t: text(t, len), p: 0, line: 0, line_start: 0, only: cstr(only_name), symbols: out, outline: std::ptr::null_mut(), frame_untitled: false };
    s.scan();
    out
}

/// # Safety
/// `t` is NULL or holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn code_outline_tex(t: *const c_char, len: usize) -> *mut GPtrArray {
    let out = code_outline_entries_new();
    if t.is_null() {
        return out;
    }
    let mut s = Scan { t: text(t, len), p: 0, line: 0, line_start: 0, only: None, symbols: std::ptr::null_mut(), outline: out, frame_untitled: false };
    s.scan();
    out
}
