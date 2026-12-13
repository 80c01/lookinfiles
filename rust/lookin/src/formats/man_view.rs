//! Manual page formatting (src/formats/man_view.h)

use crate::preview::preview_doc::{self as pd, PreviewDoc};
use crate::gettext::tr;
use crate::glib::{self, cstr, cstring, strdup, Gboolean};
use std::ffi::{c_char, c_int};

/// Special characters: \(xx and \[name]
const SPECIALS: &[(&[u8], &str)] = &[
    (b"em", "—"), (b"en", "–"), (b"hy", "-"), (b"bu", "•"), (b"co", "©"), (b"rg", "®"),
    (b"tm", "™"), (b"aq", "'"), (b"dq", "\""), (b"lq", "“"), (b"rq", "”"), (b"oq", "‘"),
    (b"cq", "’"), (b"ga", "`"), (b"ha", "^"), (b"ti", "~"), (b"rs", "\\"), (b"mi", "−"),
    (b"pl", "+"), (b"mu", "×"), (b"di", "÷"), (b"+-", "±"), (b"<=", "≤"), (b">=", "≥"),
    (b"!=", "≠"), (b"->", "→"), (b"<-", "←"), (b"de", "°"), (b"sc", "§"), (b"ps", "¶"),
    (b"Fo", "«"), (b"Fc", "»"), (b"lB", "["), (b"rB", "]"), (b"lC", "{"), (b"rC", "}"),
    (b"ba", "|"), (b"or", "|"), (b"at", "@"), (b"sh", "#"), (b"Eu", "€"), (b"eu", "€"),
    (b"a'", "á"), (b"e'", "é"), (b"e`", "è"), (b"a`", "à"), (b"o:", "ö"), (b"u:", "ü"),
    (b"a:", "ä"), (b"ss", "ß"), (b",c", "ç"), (b"~n", "ñ"), (b"sl", "/"), (b"fm", "′"),
];

fn special(name: &[u8]) -> Option<&'static str> {
    SPECIALS.iter().find(|(n, _)| *n == name).map(|(_, t)| *t)
}

#[derive(Clone, Copy, PartialEq)]
enum Font {
    R,
    B,
    I,
}

const INDENTS: [c_int; 4] = [pd::STYLE_PLAIN, pd::STYLE_INDENT, pd::STYLE_INDENT2, pd::STYLE_INDENT3];

/// The byte at i, NUL past the end (as C reads its string)
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// strchr(s + from, c)
fn find(s: &[u8], from: usize, c: u8) -> Option<usize> {
    s.get(from..)?.iter().position(|&b| b == c).map(|k| from + k)
}

struct Man {
    doc: *mut PreviewDoc,
    /// Current inline font, and the one before it (\fP)
    font: Font,
    prev_font: Font,
    /// Offset where the current B / I run started
    font_start: c_int,
    /// Offset of the current paragraph, -1 if none, and its indent level
    par_start: c_int,
    par_indent: c_int,
    /// Indent level of body text (sections: 1, .RS adds)
    base: c_int,
    /// Indent level of the next paragraph text
    body: c_int,
    nofill: bool,
    /// .TP: the next text line is the tag
    tag_next: bool,
    in_table: bool,
    /// Fill mode: a space before the next text
    need_space: bool,
    /// A request was seen
    any: bool,
    /// No blank line right below a heading
    after_heading: bool,
}

impl Man {
    fn new(doc: *mut PreviewDoc) -> Self {
        Man { doc, font: Font::R, prev_font: Font::R, font_start: 0, par_start: -1, par_indent: 0, base: 0, body: 0, nofill: false, tag_next: false, in_table: false, need_space: false, any: false, after_heading: false }
    }

    fn offset(&self) -> c_int {
        // SAFETY: our document
        unsafe { pd::preview_doc_offset(self.doc) }
    }

    fn append(&self, text: &[u8]) {
        // SAFETY: our document
        unsafe { pd::append(self.doc, text) }
    }

    fn append_style(&self, style: c_int, text: &[u8]) {
        let t = cstring(text);
        // SAFETY: our document and a C string
        unsafe { pd::preview_doc_append(self.doc, style, t.as_ptr()) }
    }

    fn set_font(&mut self, font: Font) {
        let now = self.offset();
        if self.font != Font::R && now > self.font_start {
            let style = if self.font == Font::B { pd::STYLE_BOLD } else { pd::STYLE_ITALIC };
            // SAFETY: our document
            unsafe { pd::preview_doc_add_span(self.doc, self.font_start, now, style) }
        }
        self.prev_font = self.font;
        self.font = font;
        self.font_start = now;
    }

    /// End the current paragraph (line break and indentation span)
    fn end_par(&mut self) {
        if self.par_start < 0 {
            return;
        }
        self.set_font(Font::R);
        self.append(b"\n");
        let level = self.par_indent.clamp(0, INDENTS.len() as c_int - 1);
        // SAFETY: our document
        unsafe { pd::preview_doc_add_span(self.doc, self.par_start, self.offset(), INDENTS[level as usize]) }
        self.par_start = -1;
        self.need_space = false;
    }

    fn blank_line(&mut self) {
        self.end_par();
        if self.after_heading {
            return;
        }
        // SAFETY: our document, not changed while t is read
        let t = unsafe { pd::text(self.doc) };
        if !t.is_empty() && !t.ends_with(b"\n\n") {
            self.append(b"\n");
        }
    }

    fn start_par(&mut self, indent: c_int) {
        self.after_heading = false;
        if self.par_start < 0 {
            self.par_start = self.offset();
            self.par_indent = indent;
            self.font_start = self.par_start;
            self.need_space = false;
        }
    }

    /// Append text with its escapes resolved and font changes applied
    fn emit(&mut self, s: &[u8]) {
        let mut out: Vec<u8> = Vec::new();
        let mut p = 0;
        while at(s, p) != 0 {
            if s[p] != b'\\' {
                out.push(s[p]);
                p += 1;
                continue;
            }
            p += 1;
            match at(s, p) {
                0 => break,
                b'f' => {
                    // \fB \fI \fR \fP \f(BI \f[B]
                    let mut f = at(s, p + 1);
                    let mut skip = 1;
                    if f == b'(' {
                        f = if at(s, p + 2) == b'B' || at(s, p + 3) == b'B' { b'B' } else { at(s, p + 2) };
                        skip = 3;
                    } else if f == b'[' {
                        let close = find(s, p, b']');
                        f = if close.is_some_and(|c| c > p + 2) { at(s, p + 2) } else { b'R' };
                        skip = close.map_or(1, |c| c - p);
                    }
                    self.append(&out);
                    out.clear();
                    let font = match f {
                        b'B' => Font::B,
                        b'I' => Font::I,
                        b'P' => self.prev_font,
                        _ => Font::R,
                    };
                    self.set_font(font);
                    // Past the end ("\f" or "\f(B" last): the C version
                    // read on past its string; here the loop stops
                    p += skip;
                }
                b'(' => {
                    if at(s, p + 1) != 0 && at(s, p + 2) != 0 {
                        out.extend_from_slice(special(&s[p + 1..p + 3]).unwrap_or("").as_bytes());
                    }
                    p += (at(s, p + 1) != 0) as usize + (at(s, p + 1) != 0 && at(s, p + 2) != 0) as usize;
                }
                b'[' => {
                    if let Some(close) = find(s, p, b']') {
                        if let Some(sp) = special(&s[p + 1..close]) {
                            out.extend_from_slice(sp.as_bytes());
                        } else if at(s, p + 1) == b'u' && close - p > 2 {
                            // \[u00E9]
                            let c = glib::ascii_strtoull(&s[p + 2..], 16).0 as u32;
                            if let Some(ch) = char::from_u32(c) {
                                out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
                            }
                        }
                        p = close;
                    }
                }
                b'*' => {
                    // Strings: \*(lq, \*(rq, \*R ...
                    let mut sp = None;
                    if at(s, p + 1) == b'(' && at(s, p + 2) != 0 && at(s, p + 3) != 0 {
                        sp = special(&s[p + 2..p + 4]);
                        p += 3;
                    } else if at(s, p + 1) == b'[' {
                        if let Some(close) = find(s, p, b']') {
                            sp = special(&s[p + 2..close]);
                            p = close;
                        }
                    } else if at(s, p + 1) != 0 {
                        sp = (at(s, p + 1) == b'R').then_some("®");
                        p += 1;
                    }
                    out.extend_from_slice(sp.unwrap_or("").as_bytes());
                }
                b's' => {
                    // \s+1 \s-1 \s0: size changes are dropped
                    if at(s, p + 1) == b'+' || at(s, p + 1) == b'-' {
                        p += 1;
                    }
                    while at(s, p + 1).is_ascii_digit() {
                        p += 1;
                    }
                }
                b'e' | b'\\' => out.push(b'\\'),
                b'-' => out.push(b'-'),
                b'~' | b' ' | b'0' => out.push(b' '),
                b'&' | b'|' | b'^' | b')' | b'c' | b':' | b'/' | b',' => {}
                // comment to the end of the line
                b'"' => p = s.len() - 1,
                b'.' => out.push(b'.'),
                b'\'' => out.extend_from_slice("´".as_bytes()),
                b'`' => out.push(b'`'),
                c => out.push(c),
            }
            p += 1;
        }
        self.append(&out);
    }

    /// A text line in fill mode joins the paragraph; in no-fill mode it is
    /// a line
    fn text_line(&mut self, line: &[u8]) {
        if self.tag_next {
            // Tag of a .TP: on its own line, then the body below it
            self.end_par();
            self.start_par(self.base);
            self.emit(line);
            self.end_par();
            self.tag_next = false;
            self.body = self.base + 1;
            return;
        }
        if self.nofill || self.in_table {
            self.start_par(self.body);
            if self.in_table {
                let row: Vec<u8> = line.iter().map(|&c| if c == b'\t' { b' ' } else { c }).collect();
                self.emit(&row);
            } else {
                self.emit(line);
            }
            self.set_font(self.font); // close the styled run at the line end
            self.append(b"\n");
            return;
        }
        if line.is_empty() {
            self.blank_line();
            return;
        }
        self.start_par(self.body);
        if self.need_space {
            self.append(b" ");
        }
        self.emit(line);
        self.need_space = true;
    }

    /// .BR, .IR... : arguments alternate between two fonts, without spaces
    fn alternate(&mut self, args: &[Vec<u8>], a: Font, b: Font) {
        self.start_par(self.body);
        if self.need_space {
            self.append(b" ");
        }
        for (i, arg) in args.iter().enumerate() {
            self.set_font(if i % 2 == 0 { a } else { b });
            self.emit(arg);
        }
        self.set_font(Font::R);
        self.need_space = true;
    }

    fn heading(&mut self, text: &[u8], sub: bool) {
        self.blank_line();
        let plain = plain(text);
        if sub {
            self.append(b"   ");
        }
        self.append_style(pd::STYLE_SECTION, &plain);
        self.append(b"\n");
        self.base = 1;
        self.body = 1;
        self.tag_next = false;
        self.after_heading = true;
    }

    /// A run of text in one font (.B, .I...), after a space when due
    fn styled(&mut self, font: Font, prefix: &[u8], text: &[u8]) {
        self.start_par(self.body);
        if self.need_space {
            self.append(b" ");
        }
        if !prefix.is_empty() {
            self.append(prefix);
        }
        self.set_font(font);
        self.emit(text);
        self.set_font(Font::R);
        self.need_space = true;
    }

    fn request(&mut self, name: &[u8], rest: &[u8]) {
        let args = split_args(rest);
        let all = args.join(&b' ');
        let arg = |i: usize| args.get(i).map(Vec::as_slice);
        self.any = true;
        match name {
            b"TH" | b"Dt" => {
                // Title line: NAME(section) ... NAME(section)
                let title = arg(0).map(plain).unwrap_or_default();
                let section = if arg(0).is_some() { arg(1).unwrap_or_default() } else { b"" };
                self.append_style(pd::STYLE_TITLE, &[&title[..], b"(", section, b")"].concat());
                if let Some(manual) = arg(4).filter(|m| !m.is_empty()) {
                    self.append_style(pd::STYLE_DIM, &[&b"   "[..], &plain(manual)].concat());
                }
                self.append(b"\n");
                if let Some(date) = arg(2).filter(|d| !d.is_empty()) {
                    let date = plain(date);
                    let source = arg(3).map(plain).unwrap_or_default();
                    let sep: &[u8] = if source.is_empty() { b"" } else { " · ".as_bytes() };
                    self.append_style(pd::STYLE_DIM, &[&source[..], sep, &date, b"\n"].concat());
                }
            }
            b"SH" | b"Sh" => self.heading(&all, false),
            b"SS" | b"Ss" => self.heading(&all, true),
            b"PP" | b"LP" | b"P" | b"Pp" | b"sp" => {
                self.blank_line();
                self.body = self.base;
                self.tag_next = false;
            }
            b"TP" | b"TQ" => {
                if name == b"TP" {
                    self.blank_line();
                } else {
                    self.end_par();
                }
                self.tag_next = true;
            }
            b"IP" | b"It" => {
                self.blank_line();
                if let Some(first) = arg(0).filter(|a| !a.is_empty()) {
                    self.start_par(self.base);
                    self.emit(if name == b"It" { &all } else { first });
                    self.end_par();
                }
                self.body = self.base + 1;
                self.tag_next = false;
            }
            b"RS" => {
                self.end_par();
                self.base = (self.base + 1).min(3);
                self.body = self.base;
            }
            b"RE" => {
                self.end_par();
                self.base = (self.base - 1).max(1);
                self.body = self.base;
            }
            b"br" => self.end_par(),
            b"nf" | b"EX" | b"Bd" => {
                self.end_par();
                self.nofill = true;
            }
            b"fi" | b"EE" | b"Ed" => {
                self.end_par();
                self.nofill = false;
            }
            b"TS" => {
                self.end_par();
                self.in_table = true;
            }
            b"TE" => {
                self.end_par();
                self.in_table = false;
            }
            b"B" | b"SB" | b"Fl" | b"Nm" | b"Cm" => self.styled(Font::B, if name == b"Fl" { b"-" } else { b"" }, &all),
            b"I" | b"Ar" | b"Pa" | b"Em" => self.styled(Font::I, b"", &all),
            b"BR" => self.alternate(&args, Font::B, Font::R),
            b"RB" => self.alternate(&args, Font::R, Font::B),
            b"IR" => self.alternate(&args, Font::I, Font::R),
            b"RI" => self.alternate(&args, Font::R, Font::I),
            b"BI" => self.alternate(&args, Font::B, Font::I),
            b"IB" => self.alternate(&args, Font::I, Font::B),
            b"Nd" => {
                self.text_line("—".as_bytes());
                self.text_line(&all);
            }
            b"Xr" if !args.is_empty() => {
                let r = [&b"\\fB"[..], &args[0], b"\\fR(", arg(1).unwrap_or_default(), b")"].concat();
                self.text_line(&r);
            }
            b"UR" | b"MT" => self.text_line(&all),
            b"so" => {
                let see = glib::printf_s(&tr("See %s."), &all);
                self.text_line(&see);
            }
            b"SY" => {
                self.blank_line();
                self.start_par(self.base);
                self.set_font(Font::B);
                self.emit(&all);
                self.set_font(Font::R);
                self.need_space = true;
            }
            b"OP" => {
                self.start_par(self.body);
                self.append(if self.need_space { b" [" } else { b"[" });
                self.set_font(Font::B);
                self.emit(arg(0).unwrap_or_default());
                self.set_font(Font::R);
                if let Some(second) = arg(1) {
                    self.append(b" ");
                    self.set_font(Font::I);
                    self.emit(second);
                    self.set_font(Font::R);
                }
                self.append(b"]");
                self.need_space = true;
            }
            b"YS" | b"Op" | b"Dl" | b"Li" | b"Va" | b"Ev" | b"Dv" | b"Er" | b"Ic" | b"Sx" | b"Ql" => {
                if !all.is_empty() {
                    self.text_line(&all);
                }
            }
            // Other requests (.ad, .na, .hy, .ds, .de, .if, .ie, .ne, .PD, .UE...) are ignored
            _ => {}
        }
    }
}

/// Arguments of a request: space separated, "quoted args" kept together
fn split_args(s: &[u8]) -> Vec<Vec<u8>> {
    let mut args = Vec::new();
    let mut p = 0;
    loop {
        while at(s, p) == b' ' || at(s, p) == b'\t' {
            p += 1;
        }
        if at(s, p) == 0 {
            break;
        }
        let mut arg = Vec::new();
        if s[p] == b'"' {
            p += 1;
            while at(s, p) != 0 {
                if s[p] == b'"' && at(s, p + 1) == b'"' {
                    arg.push(b'"');
                    p += 2;
                } else if s[p] == b'"' {
                    p += 1;
                    break;
                } else {
                    arg.push(s[p]);
                    p += 1;
                }
            }
        } else {
            while !matches!(at(s, p), 0 | b' ' | b'\t') {
                arg.push(s[p]);
                p += 1;
            }
        }
        args.push(arg);
    }
    args
}

/// man_view_plain(): the text of a line, up to a NUL as C copied it
fn plain(line: &[u8]) -> Vec<u8> {
    // SAFETY: a document of our own, freed here
    unsafe {
        let doc = pd::preview_doc_new();
        let mut m = Man::new(doc);
        m.emit(line);
        let t = pd::text(doc);
        let out = t[..t.iter().position(|&c| c == 0).unwrap_or(t.len())].to_vec();
        pd::preview_doc_free(doc);
        out
    }
}

/// tbl options and format lines ("allbox;", "l l l.")
fn is_tbl_format(line: &[u8]) -> bool {
    let first_semi_last = !line.is_empty() && line.iter().position(|&c| c == b';') == Some(line.len() - 1);
    if !(first_semi_last || line.ends_with(b".")) {
        return false;
    }
    let format = line.iter().all(|c| b"lrcnsaLRCNSA|^_=.; \tbBiIfwe()0123456789".contains(c));
    format || first_semi_last
}

/// # Safety
/// `doc` is a PreviewDoc; `text` holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn man_view_append(doc: *mut PreviewDoc, text: *const c_char, len: usize) -> Gboolean {
    let bytes: &[u8] = if text.is_null() || len == 0 { b"" } else { std::slice::from_raw_parts(text.cast(), len) };
    // g_strndup(): up to a NUL
    let bytes = &bytes[..bytes.iter().position(|&c| c == 0).unwrap_or(bytes.len())];
    let body = pd::preview_doc_new();
    let mut m = Man::new(body);
    for raw in bytes.split(|&c| c == b'\n') {
        let line = raw.strip_suffix(b"\r").unwrap_or(raw);
        let first = at(line, 0);
        if (first == b'.' || first == b'\'') && !m.in_table {
            let mut p = 1;
            while at(line, p) == b' ' || at(line, p) == b'\t' {
                p += 1;
            }
            if at(line, p) == b'\\' && at(line, p + 1) == b'"' {
                continue; // comment
            }
            let rest = &line[p.min(line.len())..];
            let name_len = rest.iter().take_while(|&&c| c != b' ' && c != b'\t').count();
            m.request(&rest[..name_len], &rest[name_len..]);
            continue;
        }
        if first == b'.' && m.in_table {
            if line.starts_with(b".TE") {
                m.request(b"TE", b"");
            }
            continue;
        }
        if m.in_table && is_tbl_format(line) {
            continue;
        }
        m.text_line(line);
    }
    m.end_par();
    if !m.any {
        pd::preview_doc_free(body);
        return 0;
    }
    // Append the body to doc
    let base = pd::preview_doc_offset(doc);
    pd::append(doc, pd::text(body));
    for s in pd::spans(body) {
        pd::preview_doc_add_span(doc, base + s.start, base + s.end, s.style);
    }
    pd::preview_doc_free(body);
    1
}

/// # Safety
/// `line` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn man_view_plain(line: *const c_char) -> *mut c_char {
    strdup(&plain(cstr(line).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args() {
        assert_eq!(split_args(b" a \"b \"\"c\"\" d\"  e"), vec![b"a".to_vec(), b"b \"c\" d".to_vec(), b"e".to_vec()]);
        assert!(is_tbl_format(b"allbox;"));
        assert!(is_tbl_format(b"l l l."));
        assert!(!is_tbl_format(b"Some text."));
        assert!(is_tbl_format(b"Some text;"));
    }
}
