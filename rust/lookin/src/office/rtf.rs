//! Rich Text Format (.rtf) converted to simple HTML (src/office/rtf.h)

use crate::gettext::tr;
use crate::glib::{self, cstring, strdup};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

// GIOErrorEnum
use gtk4::gio::ffi::G_IO_ERROR_INVALID_DATA as IO_ERROR_INVALID_DATA;

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_markup_escape_text(text: *const c_char, len: isize) -> *mut c_char;
    fn g_base64_encode(data: *const u8, len: usize) -> *mut c_char;
    fn g_unichar_to_utf8(c: u32, out: *mut c_char) -> c_int;
}

#[derive(Clone, Copy, PartialEq)]
enum Dest {
    Text,
    Skip,
    Title,
    Author,
    Pict,
}

#[derive(Clone, Copy)]
struct State {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    /// Characters to skip after \uN
    uc: c_int,
    dest: Dest,
    /// \intbl
    in_table: bool,
}

struct Rtf {
    out: Vec<u8>,
    stack: Vec<State>,
    st: State,
    /// Formatting of the tags currently open
    shown: State,
    par_open: bool,
    row_open: bool,
    cell_open: bool,
    /// Fallback characters after \uN
    skip_chars: c_int,
    /// iconv name of \ansicpg
    charset: Option<Vec<u8>>,
    title: Vec<u8>,
    author: Vec<u8>,
    /// Hex data of the current picture
    pict: Vec<u8>,
    pict_mime: Option<&'static str>,
    text_len: usize,
    max_text: usize,
    truncated: bool,
}

/// g_markup_escape_text() of text, up to its first NUL as g_string_append()
fn markup_escape(text: &[u8]) -> Vec<u8> {
    // SAFETY: text holds text.len() bytes; GLib returns a new string
    unsafe { glib::take(g_markup_escape_text(text.as_ptr().cast(), text.len() as isize)) }.unwrap_or_default()
}

impl Rtf {
    fn close_tags(&mut self) {
        for (on, tag) in [(self.shown.strike, "</s>"), (self.shown.underline, "</u>"), (self.shown.italic, "</i>"), (self.shown.bold, "</b>")] {
            if on {
                self.out.extend_from_slice(tag.as_bytes());
            }
        }
        self.shown.bold = false;
        self.shown.italic = false;
        self.shown.underline = false;
        self.shown.strike = false;
    }

    fn sync_tags(&mut self) {
        let (s, w) = (self.st, self.shown);
        if w.bold == s.bold && w.italic == s.italic && w.underline == s.underline && w.strike == s.strike {
            return;
        }
        self.close_tags();
        for (on, tag) in [(s.bold, "<b>"), (s.italic, "<i>"), (s.underline, "<u>"), (s.strike, "<s>")] {
            if on {
                self.out.extend_from_slice(tag.as_bytes());
            }
        }
        self.shown.bold = s.bold;
        self.shown.italic = s.italic;
        self.shown.underline = s.underline;
        self.shown.strike = s.strike;
    }

    fn open_par(&mut self) {
        if self.st.in_table && !self.row_open {
            self.out.extend_from_slice(b"<tr>");
            self.row_open = true;
        }
        if self.st.in_table && !self.cell_open {
            self.out.extend_from_slice(b"<td>");
            self.cell_open = true;
            return;
        }
        if !self.st.in_table && !self.par_open {
            self.out.extend_from_slice(b"<p>");
            self.par_open = true;
        }
    }

    /// Text of the current destination (UTF-8)
    fn emit(&mut self, text: &[u8]) {
        if text.is_empty() {
            return;
        }
        match self.st.dest {
            Dest::Skip | Dest::Pict => return,
            Dest::Title => return self.title.extend_from_slice(text),
            Dest::Author => return self.author.extend_from_slice(text),
            Dest::Text => {}
        }
        if self.truncated {
            return;
        }
        self.open_par();
        self.sync_tags();
        let escaped = markup_escape(text);
        self.out.extend_from_slice(&escaped);
        self.text_len += text.len();
        if self.text_len > self.max_text {
            self.truncated = true;
        }
    }

    fn emit_char(&mut self, c: u32) {
        let mut buf = [0 as c_char; 8];
        // SAFETY: buf holds the 6 bytes at most of a character
        let n = unsafe { g_unichar_to_utf8(c, buf.as_mut_ptr()) } as usize;
        let bytes: Vec<u8> = buf[..n].iter().map(|&b| b as u8).collect();
        self.emit(&bytes);
    }

    fn end_par(&mut self) {
        if self.st.dest != Dest::Text || self.truncated {
            return;
        }
        self.close_tags();
        if self.st.in_table {
            if self.cell_open {
                self.out.extend_from_slice(b"<br>");
            }
            return;
        }
        if self.par_open {
            self.out.extend_from_slice(b"</p>\n");
            self.par_open = false;
        } else {
            self.out.extend_from_slice(b"<p></p>\n");
        }
    }

    fn end_cell(&mut self) {
        self.close_tags();
        self.open_par();
        if self.cell_open {
            self.out.extend_from_slice(b"</td>");
            self.cell_open = false;
        }
    }

    fn end_row(&mut self) {
        if self.cell_open {
            self.end_cell();
        }
        if self.row_open {
            self.out.extend_from_slice(b"</tr>\n");
            self.row_open = false;
        }
    }

    /// A byte of the code page as UTF-8
    fn emit_codepage_byte(&mut self, byte: u8) {
        let convert = |from: &[u8]| {
            let from = cstring(from);
            // SAFETY: one byte converted into a new string
            unsafe { glib::take(glib::g_convert([byte as c_char].as_ptr(), 1, c"UTF-8".as_ptr(), from.as_ptr(), null_mut(), null_mut(), null_mut())) }
        };
        let utf8 = convert(self.charset.as_deref().unwrap_or(b"WINDOWS-1252")).or_else(|| convert(b"ISO-8859-1"));
        if let Some(utf8) = utf8 {
            self.emit(glib::until_nul(&utf8));
        }
    }

    /// Leave a paragraph open before a table row
    fn close_par(&mut self) {
        if self.par_open {
            self.close_tags();
            self.out.extend_from_slice(b"</p>\n");
            self.par_open = false;
        }
    }

    fn control_word(&mut self, word: &[u8], has_param: bool, param: i64) {
        let on = !has_param || param != 0;
        match word {
            b"par" | b"sect" => self.end_par(),
            b"line" => {
                if self.st.dest == Dest::Text && !self.truncated {
                    self.open_par();
                    self.out.extend_from_slice(b"<br>");
                }
            }
            b"tab" => self.emit(b"    "),
            b"b" => self.st.bold = on,
            b"i" => self.st.italic = on,
            b"ul" | b"uld" | b"uldb" | b"ulw" => self.st.underline = on,
            b"ulnone" => self.st.underline = false,
            b"strike" | b"striked" => self.st.strike = on,
            b"plain" => {
                self.st.bold = false;
                self.st.italic = false;
                self.st.underline = false;
                self.st.strike = false;
            }
            b"pard" => self.st.in_table = false,
            b"intbl" => {
                self.st.in_table = true;
                self.close_par();
            }
            b"trowd" => {
                self.close_par();
                // A table starts unless one is open
                if !self.row_open && self.st.dest == Dest::Text && (self.out.len() < 7 || !self.out.ends_with(b"</tr>\n")) {
                    self.out.extend_from_slice(b"<table>\n");
                }
            }
            b"cell" => self.end_cell(),
            b"row" => self.end_row(),
            b"u" => {
                let c = if param < 0 { param + 65536 } else { param };
                if c > 0 {
                    self.emit_char(c as u32);
                }
                self.skip_chars = self.st.uc;
            }
            b"uc" => self.st.uc = param as c_int,
            b"ansicpg" => self.charset = Some(format!("CP{param}").into_bytes()),
            b"emdash" => self.emit("—".as_bytes()),
            b"endash" => self.emit("–".as_bytes()),
            b"bullet" => self.emit("•".as_bytes()),
            b"lquote" => self.emit("‘".as_bytes()),
            b"rquote" => self.emit("’".as_bytes()),
            b"ldblquote" => self.emit("“".as_bytes()),
            b"rdblquote" => self.emit("”".as_bytes()),
            b"fonttbl" | b"colortbl" | b"stylesheet" | b"header" | b"footer" | b"headerl" | b"headerr" | b"footerl" | b"footerr" | b"footnote" | b"listtable" | b"listoverridetable" | b"revtbl" | b"rsidtbl" | b"generator" | b"xmlnstbl" | b"themedata" | b"colorschememapping" | b"datastore" | b"latentstyles" | b"pgdsctbl" | b"operator" | b"company" | b"subject" | b"keywords" | b"comment" | b"doccomm" | b"creatim" | b"revtim" | b"printim" | b"buptim" | b"fldinst" | b"object" | b"shpinst" | b"nonshppict" | b"info" => {
                self.st.dest = Dest::Skip
            }
            b"title" => self.st.dest = Dest::Title,
            b"author" => self.st.dest = Dest::Author,
            b"pict" => {
                self.st.dest = Dest::Pict;
                self.pict.clear();
                self.pict_mime = None;
            }
            b"pngblip" if self.st.dest == Dest::Pict => self.pict_mime = Some("image/png"),
            b"jpegblip" if self.st.dest == Dest::Pict => self.pict_mime = Some("image/jpeg"),
            _ => {}
        }
    }

    /// End of a picture group: its hex data as an image
    fn end_picture(&mut self) {
        let Some(mime) = self.pict_mime else { return };
        if self.pict.len() < 2 || self.truncated {
            return;
        }
        let hex = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
        let bytes: Vec<u8> = self.pict.chunks_exact(2).map(|p| hex(p[0]) << 4 | hex(p[1])).collect();
        // SAFETY: bytes holds bytes.len() bytes; GLib returns a new string
        let b64 = unsafe { glib::take(g_base64_encode(bytes.as_ptr(), bytes.len())) }.unwrap_or_default();
        self.open_par();
        self.out.extend_from_slice(format!("<img src=\"data:{mime};base64,").as_bytes());
        self.out.extend_from_slice(&b64);
        self.out.extend_from_slice(b"\">");
    }
}

/// strtol() of base 10 at s[j..] (bounded by s): the value and where it ends
/// (j when there is no digit)
fn strtol(s: &[u8], j: usize) -> (i64, usize) {
    let neg = s[j] == b'-';
    let start = j + neg as usize;
    let end = start + s[start..].iter().take_while(|c| c.is_ascii_digit()).count();
    if end == start {
        return (0, j);
    }
    let mut v: i64 = 0;
    for &c in &s[start..end] {
        let d = (c - b'0') as i64;
        v = if neg { v.saturating_mul(10).saturating_sub(d) } else { v.saturating_mul(10).saturating_add(d) };
    }
    (v, end)
}

/// Close the tables: every run of rows ends before the next paragraph
fn close_tables(out: &[u8]) -> Vec<u8> {
    let mut fixed = Vec::with_capacity(out.len() + 64);
    let mut in_table = false;
    let lines: Vec<&[u8]> = out.split(|&c| c == b'\n').collect();
    for (k, line) in lines.iter().enumerate() {
        if line.starts_with(b"<table>") {
            in_table = true;
        } else if in_table && !line.starts_with(b"<tr>") {
            fixed.extend_from_slice(b"</table>\n");
            in_table = false;
        }
        fixed.extend_from_slice(line);
        if k + 1 < lines.len() {
            fixed.push(b'\n');
        }
    }
    if in_table {
        fixed.extend_from_slice(b"</table>\n");
    }
    fixed
}

fn convert(rtf: &[u8], max_text: usize) -> Vec<u8> {
    let len = rtf.len();
    let plain = State { bold: false, italic: false, underline: false, strike: false, uc: 0, dest: Dest::Text, in_table: false };
    let mut r = Rtf {
        out: Vec::new(),
        stack: Vec::new(),
        st: State { uc: 1, ..plain },
        shown: plain,
        par_open: false,
        row_open: false,
        cell_open: false,
        skip_chars: 0,
        charset: None,
        title: Vec::new(),
        author: Vec::new(),
        pict: Vec::new(),
        pict_mime: None,
        text_len: 0,
        max_text,
        truncated: false,
    };
    let mut i = 0;
    while i < len {
        let c = rtf[i];
        if c == b'{' {
            r.stack.push(r.st);
            i += 1;
            // {\*\destination}: skipped unless known
            if i + 1 < len && rtf[i] == b'\\' && rtf[i + 1] == b'*' {
                if r.st.dest == Dest::Text {
                    r.st.dest = Dest::Skip;
                }
                i += 2;
            }
            continue;
        }
        if c == b'}' {
            if r.st.dest == Dest::Pict && r.stack.last().map_or(true, |s| s.dest != Dest::Pict) {
                r.end_picture();
            }
            if let Some(st) = r.stack.pop() {
                r.st = st;
            }
            i += 1;
            continue;
        }
        if c == b'\\' && i + 1 < len {
            let n = rtf[i + 1];
            if n.is_ascii_alphabetic() {
                let mut j = i + 1;
                while j < len && rtf[j].is_ascii_alphabetic() && j - i < 32 {
                    j += 1;
                }
                let word = &rtf[i + 1..j];
                let (mut has_param, mut param) = (false, 0);
                if j < len && (rtf[j] == b'-' || rtf[j].is_ascii_digit()) {
                    (param, j) = strtol(rtf, j);
                    has_param = true;
                }
                if j < len && rtf[j] == b' ' {
                    // Delimiter
                    j += 1;
                }
                r.control_word(word, has_param, param);
                i = j;
                continue;
            }
            if n == b'\'' && i + 3 < len {
                let hi = (rtf[i + 2] as char).to_digit(16);
                let lo = (rtf[i + 3] as char).to_digit(16);
                if r.skip_chars > 0 {
                    r.skip_chars -= 1;
                } else if let (Some(hi), Some(lo)) = (hi, lo) {
                    r.emit_codepage_byte((hi * 16 + lo) as u8);
                }
                i += 4;
                continue;
            }
            // Control symbols
            match n {
                b'~' => r.emit(b"\xC2\xA0"),
                b'_' => r.emit(b"-"),
                b'\\' | b'{' | b'}' => r.emit(&rtf[i + 1..i + 2]),
                b'\n' | b'\r' => r.end_par(),
                _ => {}
            }
            i += 2;
            continue;
        }
        if c == b'\r' || c == b'\n' {
            i += 1;
            continue;
        }
        if r.st.dest == Dest::Pict {
            if c.is_ascii_hexdigit() {
                r.pict.push(c);
            }
            i += 1;
            continue;
        }
        if r.skip_chars > 0 {
            r.skip_chars -= 1;
            i += 1;
            continue;
        }
        // A run of plain characters (bytes of the code page if not ASCII)
        let run = rtf[i..].iter().take_while(|&&b| !matches!(b, b'\\' | b'{' | b'}' | b'\r' | b'\n') && b < 0x80).count();
        if run > 0 {
            r.emit(&rtf[i..i + run]);
            i += run;
        } else {
            r.emit_codepage_byte(c);
            i += 1;
        }
    }
    r.close_tags();
    if r.par_open {
        r.out.extend_from_slice(b"</p>\n");
    }
    r.end_row();
    if r.out.windows(7).any(|w| w == b"<table>") {
        r.out = close_tables(&r.out);
    }
    let mut doc = b"<html><head>".to_vec();
    let title = glib::strip(glib::until_nul(&r.title));
    let author = glib::strip(glib::until_nul(&r.author));
    if !title.is_empty() {
        doc.extend_from_slice(b"<title>");
        doc.extend(markup_escape(title));
        doc.extend_from_slice(b"</title>");
    }
    if !author.is_empty() {
        doc.extend_from_slice(b"<meta name=\"author\" content=\"");
        doc.extend(markup_escape(author));
        doc.extend_from_slice(b"\">");
    }
    doc.extend_from_slice(b"</head><body>\n");
    doc.extend_from_slice(&r.out);
    if r.truncated {
        doc.extend_from_slice(b"<hr>\n<p><i>");
        doc.extend_from_slice(tr("Document truncated: only the beginning is shown.").to_bytes());
        doc.extend_from_slice(b"</i></p>\n");
    }
    doc.extend_from_slice(b"</body></html>\n");
    doc
}

/// # Safety
/// `rtf` is NULL or len bytes; `error` NULL or a GError location.
pub unsafe extern "C" fn rtf_to_html(rtf: *const c_char, len: usize, max_text: usize, error: *mut *mut c_void) -> *mut c_char {
    let data: &[u8] = if rtf.is_null() || len == 0 { &[] } else { std::slice::from_raw_parts(rtf.cast(), len) };
    if len < 5 || !data.starts_with(b"{\\rtf") {
        g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, tr("not an RTF document").as_ptr());
        return null_mut();
    }
    strdup(&convert(data, max_text))
}
