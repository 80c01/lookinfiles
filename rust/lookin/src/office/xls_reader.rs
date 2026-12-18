//! Excel 97-2003 (BIFF8) and 5.0 / 95 (BIFF5) workbooks (see
//! office/xls_reader.rs): the Workbook stream's records read into the
//! Workbook model of spreadsheet.rs.

use crate::gettext::{tr, tr_static};
use crate::glib::{self, Gboolean};
use crate::office::ole_reader::OleReader;
use crate::office::spreadsheet::{spreadsheet_format_number, spreadsheet_sheet_add, spreadsheet_workbook_new, Sheet, Workbook};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

const BOOK_MAX_STREAM: usize = 64 * 1024 * 1024;
const MAX_STRINGS: u32 = 2_000_000;
const MAX_COLS: u32 = 100; // SPREADSHEET_MAX_COLS
use gtk4::gio::ffi::G_IO_ERROR_PERMISSION_DENIED as IO_ERROR_PERMISSION_DENIED;
use gtk4::gio::ffi::G_IO_ERROR_INVALID_DATA as IO_ERROR_INVALID_DATA;

const REC_FORMULA: u16 = 0x0006;
const REC_EOF: u16 = 0x000A;
const REC_DATEMODE: u16 = 0x0022;
const REC_FILEPASS: u16 = 0x002F;
const REC_CONTINUE: u16 = 0x003C;
const REC_CODEPAGE: u16 = 0x0042;
const REC_BOUNDSHEET: u16 = 0x0085;
const REC_MULRK: u16 = 0x00BD;
const REC_RSTRING: u16 = 0x00D6;
const REC_XF: u16 = 0x00E0;
const REC_SST: u16 = 0x00FC;
const REC_LABELSST: u16 = 0x00FD;
const REC_NUMBER: u16 = 0x0203;
const REC_LABEL: u16 = 0x0204;
const REC_BOOLERR: u16 = 0x0205;
const REC_STRING: u16 = 0x0207;
const REC_RK: u16 = 0x027E;
const REC_FORMAT: u16 = 0x041E;
const REC_FORMAT_OLD: u16 = 0x001E;
const REC_BOF: u16 = 0x0809;

extern "C" {
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_convert(s: *const c_char, len: isize, to: *const c_char, from: *const c_char, read: *mut usize, written: *mut usize, error: *mut *mut c_void) -> *mut c_char;
    fn g_utf8_validate(s: *const c_char, max_len: isize, end: *mut *const c_char) -> Gboolean;
    fn g_utf8_make_valid(s: *const c_char, len: isize) -> *mut c_char;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_io_error_quark() -> u32;
}

fn u16_at(p: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([p[i], p[i + 1]])
}

fn u32_at(p: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]])
}

fn f64_at(p: &[u8], i: usize) -> f64 {
    f64::from_bits(u32_at(p, i) as u64 | (u32_at(p, i + 4) as u64) << 32)
}

struct Book<'a> {
    data: &'a [u8],
    biff8: bool,
    codepage: c_int,
    date1904: bool,
    strings: Vec<Vec<u8>>,       // SST
    formats: HashMap<u16, Vec<u8>>, // ifmt -> format code
    xf_formats: Vec<u16>,        // ifmt of each XF
}

/// One record: type and payload; None at the end or when damaged
fn next_record<'a>(b: &Book<'a>, pos: &mut usize) -> Option<(u16, &'a [u8])> {
    if *pos + 4 > b.data.len() {
        return None;
    }
    let kind = u16_at(b.data, *pos);
    let len = u16_at(b.data, *pos + 2) as usize;
    if *pos + 4 + len > b.data.len() {
        return None;
    }
    let d = &b.data[*pos + 4..*pos + 4 + len];
    *pos += 4 + len;
    Some((kind, d))
}

/// A GLib string as C reads it (up to a NUL), freed
unsafe fn take_c(s: *mut c_char) -> Option<Vec<u8>> {
    glib::take(s).map(|v| glib::until_nul(&v).to_vec())
}

/// 8-bit text in the workbook's code page
fn decode_8bit(b: &Book, s: &[u8]) -> Vec<u8> {
    // SAFETY: s holds s.len() bytes; the GLib results are new strings
    unsafe {
        let mut out = None;
        if b.codepage != 65001 {
            let name = if b.codepage == 1252 || b.codepage <= 0 || b.codepage == 1200 {
                "WINDOWS-1252".to_string()
            } else if b.codepage == 10000 || b.codepage == 32768 {
                "MACINTOSH".to_string()
            } else {
                format!("CP{}", b.codepage)
            };
            let name = glib::cstring(name.as_bytes());
            let conv = |from: *const c_char| take_c(g_convert(s.as_ptr().cast(), s.len() as isize, c"UTF-8".as_ptr(), from, null_mut(), null_mut(), null_mut()));
            out = conv(name.as_ptr()).or_else(|| conv(c"WINDOWS-1252".as_ptr()));
        }
        let out = out.unwrap_or_else(|| glib::until_nul(s).to_vec());
        let c = glib::cstring(&out);
        if g_utf8_validate(c.as_ptr(), -1, std::ptr::null_mut()) != 0 {
            out
        } else {
            take_c(g_utf8_make_valid(c.as_ptr(), -1)).unwrap_or_default()
        }
    }
}

/// Characters of a BIFF8 string: 8-bit (Latin-1 "compressed") or UTF-16
fn append_chars(out: &mut String, p: &[u8], count: usize, high: bool) {
    for i in 0..count {
        let mut c = if high { u16_at(p, 2 * i) as u32 } else { p[i] as u32 };
        if (0xD800..0xE000).contains(&c) {
            c = 0xFFFD;
        }
        if c == 0 {
            continue;
        }
        out.push(char::from_u32(c).unwrap_or('\u{FFFD}'));
    }
}

/// A string at the start of s: BIFF8 XLUnicodeString (cch_bytes 2) or
/// ShortXLUnicodeString (1), BIFF5 counted 8-bit string. None when damaged.
fn read_string(b: &Book, s: &[u8], cch_bytes: usize) -> Option<Vec<u8>> {
    let end = s.len();
    if cch_bytes > end {
        return None;
    }
    let mut cch = if cch_bytes == 2 { u16_at(s, 0) as usize } else { s[0] as usize };
    let mut p = cch_bytes;
    if !b.biff8 {
        cch = cch.min(end - p);
        return Some(decode_8bit(b, &s[p..p + cch]));
    }
    if p + 1 > end {
        return None;
    }
    let flags = s[p];
    p += 1;
    let high = flags & 0x01 != 0;
    if flags & 0x08 != 0 {
        p += 2; // rich text run count
    }
    if flags & 0x04 != 0 {
        p += 4; // extended data size
    }
    let width = if high { 2 } else { 1 };
    if p > end || cch * width > end - p {
        cch = if p > end { 0 } else { (end - p) / width };
    }
    let mut out = String::new();
    if cch > 0 {
        append_chars(&mut out, &s[p..], cch, high);
    }
    Some(out.into_bytes())
}

// --- Shared strings: the SST record and its CONTINUE records ---

struct Reader<'a> {
    segments: Vec<&'a [u8]>,
    seg: usize,
    off: usize,
}

impl Reader<'_> {
    fn left(&self) -> usize {
        self.segments.get(self.seg).map_or(0, |s| s.len() - self.off)
    }

    /// Skip n bytes across segments; false when the data ends
    fn skip(&mut self, mut n: usize) -> bool {
        while n > 0 {
            if self.seg >= self.segments.len() {
                return false;
            }
            let left = self.left();
            if left == 0 {
                self.seg += 1;
                self.off = 0;
                continue;
            }
            let k = left.min(n);
            self.off += k;
            n -= k;
        }
        true
    }

    fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut out = [0u8; N];
        for o in out.iter_mut() {
            while self.seg < self.segments.len() && self.left() == 0 {
                self.seg += 1;
                self.off = 0;
            }
            let s = self.segments.get(self.seg)?;
            *o = s[self.off];
            self.off += 1;
        }
        Some(out)
    }

    /// One XLUnicodeRichExtendedString; the characters may continue in the
    /// next segment, which starts with a new flags byte
    fn string(&mut self) -> Option<Vec<u8>> {
        let head = self.bytes::<3>()?;
        let mut cch = u16::from_le_bytes([head[0], head[1]]) as usize;
        let flags = head[2];
        let mut runs = 0usize;
        let mut ext = 0usize;
        if flags & 0x08 != 0 {
            let t = self.bytes::<2>()?;
            runs = u16::from_le_bytes(t) as usize;
        }
        if flags & 0x04 != 0 {
            let t = self.bytes::<4>()?;
            ext = u32::from_le_bytes(t) as usize;
        }
        let mut high = flags & 0x01 != 0;
        let mut out = String::new();
        while cch > 0 {
            let left = self.left();
            if left == 0 {
                // Continued: a new flags byte tells the width of the rest
                self.seg += 1;
                self.off = 0;
                if self.seg >= self.segments.len() || self.left() == 0 {
                    break;
                }
                high = self.segments[self.seg][0] & 0x01 != 0;
                self.off += 1;
                continue;
            }
            let width = if high { 2 } else { 1 };
            let k = cch.min(left / width);
            if k == 0 {
                break;
            }
            append_chars(&mut out, &self.segments[self.seg][self.off..], k, high);
            self.off += k * width;
            cch -= k;
        }
        self.skip(runs * 4 + ext);
        Some(out.into_bytes())
    }
}

fn read_sst<'a>(b: &mut Book<'a>, data: &'a [u8], pos: &mut usize) {
    if data.len() < 8 {
        return;
    }
    let mut r = Reader { segments: vec![data], seg: 0, off: 8 };
    let unique = u32_at(data, 4);
    // The CONTINUE records that follow
    let mut p = *pos;
    loop {
        let before = p;
        match next_record(b, &mut p) {
            Some((REC_CONTINUE, c)) => r.segments.push(c),
            _ => {
                p = before;
                break;
            }
        }
    }
    *pos = p;
    let mut i = 0;
    while i < unique && i < MAX_STRINGS {
        let Some(s) = r.string() else { break };
        b.strings.push(s);
        i += 1;
    }
}

// --- Cells ---

struct Grid {
    rows: Vec<Option<Vec<Option<Vec<u8>>>>>,
    n_cols: u32,
    max_rows: u32,
    truncated: bool,
}

impl Grid {
    fn set(&mut self, row: u32, col: u32, text: Option<Vec<u8>>) {
        let Some(text) = text else { return };
        if row >= self.max_rows {
            self.truncated = true;
            return;
        }
        // C reads the text up to a NUL
        let text = glib::until_nul(&text).to_vec();
        if col >= MAX_COLS || text.is_empty() {
            return;
        }
        let (row, col) = (row as usize, col as usize);
        if self.rows.len() <= row {
            self.rows.resize_with(row + 1, || None);
        }
        let cells = self.rows[row].get_or_insert_with(Vec::new);
        if cells.len() <= col {
            cells.resize_with(col + 1, || None);
        }
        cells[col] = Some(text);
        self.n_cols = self.n_cols.max(col as u32 + 1);
    }
}

fn rk_value(rk: u32) -> f64 {
    let v = if rk & 0x02 != 0 { ((rk as i32) >> 2) as f64 } else { f64::from_bits(((rk & 0xFFFF_FFFC) as u64) << 32) };
    if rk & 0x01 != 0 {
        v / 100.0
    } else {
        v
    }
}

/// A date / time format (the 1904 system shifts these only)
fn is_date_format(ifmt: u16, code: Option<&[u8]>) -> bool {
    if (14..=22).contains(&ifmt) || (45..=47).contains(&ifmt) {
        return true;
    }
    let Some(code) = code else { return false };
    let mut quoted = false;
    let mut p = 0;
    while p < code.len() && code[p] != 0 {
        let ch = code[p];
        if ch == b'"' {
            quoted = !quoted;
        } else if ch == b'[' {
            match code[p..].iter().position(|&c| c == b']') {
                Some(e) => p += e,
                None => break,
            }
        } else if !quoted && b"yYdDhH".contains(&ch) {
            return true;
        }
        p += 1;
    }
    false
}

/// Formats whose sections are only quoted text ("TRUE";"TRUE";"FALSE", the
/// booleans of LibreOffice): the text of the section for v, else None
fn literal_section(code: Option<&[u8]>, v: f64) -> Option<Vec<u8>> {
    let code = glib::until_nul(code?);
    if code.first() != Some(&b'"') {
        return None;
    }
    let sections: Vec<&[u8]> = code.splitn(4, |&c| c == b';').collect();
    let n = sections.len();
    let literal = sections.iter().all(|s| s.len() >= 2 && s[0] == b'"' && s[s.len() - 1] == b'"' && s[1..].iter().position(|&c| c == b'"') == Some(s.len() - 2));
    if !literal {
        return None;
    }
    let pick = if v > 0.0 || n == 1 {
        0
    } else if v < 0.0 {
        if n >= 2 {
            1
        } else {
            0
        }
    } else if n >= 3 {
        2
    } else {
        0
    };
    let s = sections[pick];
    Some(s[1..s.len() - 1].to_vec())
}

fn number_text(b: &Book, ixfe: u16, mut v: f64) -> Vec<u8> {
    let ifmt = b.xf_formats.get(ixfe as usize).copied().unwrap_or(0);
    let code = b.formats.get(&ifmt).map(|c| &c[..]);
    if let Some(literal) = literal_section(code, v) {
        return literal;
    }
    if b.date1904 && is_date_format(ifmt, code) {
        v += 1462.0;
    }
    if !v.is_finite() {
        return b"#NUM!".to_vec();
    }
    let code_c = code.map(glib::cstring);
    // SAFETY: code_c is NULL or a C string; the result is a new string
    unsafe { take_c(spreadsheet_format_number(v, ifmt as c_uint, code_c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()))) }.unwrap_or_default()
}

fn error_text(code: u8) -> &'static [u8] {
    match code {
        0x00 => b"#NULL!",
        0x07 => b"#DIV/0!",
        0x0F => b"#VALUE!",
        0x17 => b"#REF!",
        0x1D => b"#NAME?",
        0x24 => b"#NUM!",
        0x2A => b"#N/A",
        _ => b"#ERR",
    }
}

fn bool_text(v: u8) -> Vec<u8> {
    (if v != 0 { &b"TRUE"[..] } else { &b"FALSE"[..] }).to_vec()
}

unsafe fn read_sheet(b: &Book, mut pos: usize, sheet: *mut Sheet, max_rows: u32) {
    let mut g = Grid { rows: Vec::new(), n_cols: 0, max_rows, truncated: false };
    let mut string_cell: Option<(u32, u32)> = None; // a FORMULA waiting for its STRING
    let mut first = true;
    while let Some((kind, d)) = next_record(b, &mut pos) {
        if first {
            first = false;
            if kind != REC_BOF {
                break;
            }
            continue;
        }
        if kind == REC_EOF || kind == REC_BOF {
            break;
        }
        let len = d.len();
        if len < 6 && kind != REC_STRING {
            continue;
        }
        let row = if len >= 2 { u16_at(d, 0) as u32 } else { 0 };
        let col = if len >= 4 { u16_at(d, 2) as u32 } else { 0 };
        let ixfe = if len >= 6 { u16_at(d, 4) } else { 0 };
        match kind {
            REC_LABELSST => {
                if len >= 10 {
                    let isst = u32_at(d, 6) as usize;
                    if let Some(s) = b.strings.get(isst) {
                        g.set(row, col, Some(s.clone()));
                    }
                }
            }
            REC_LABEL | REC_RSTRING => g.set(row, col, read_string(b, &d[6..], 2)),
            REC_NUMBER => {
                if len >= 14 {
                    g.set(row, col, Some(number_text(b, ixfe, f64_at(d, 6))));
                }
            }
            REC_RK => {
                if len >= 10 {
                    g.set(row, col, Some(number_text(b, ixfe, rk_value(u32_at(d, 6)))));
                }
            }
            REC_MULRK => {
                let mut k = 0;
                while 4 + 6 * (k + 1) + 2 <= len {
                    let e = 4 + 6 * k;
                    g.set(row, col.wrapping_add(k as u32), Some(number_text(b, u16_at(d, e), rk_value(u32_at(d, e + 2)))));
                    k += 1;
                }
            }
            REC_BOOLERR => {
                if len >= 8 {
                    g.set(row, col, Some(if d[7] != 0 { error_text(d[6]).to_vec() } else { bool_text(d[6]) }));
                }
            }
            REC_FORMULA => {
                if len >= 14 {
                    let v = &d[6..];
                    if u16_at(v, 6) == 0xFFFF {
                        match v[0] {
                            0 => string_cell = Some((row, col)),
                            1 => g.set(row, col, Some(bool_text(v[2]))),
                            2 => g.set(row, col, Some(error_text(v[2]).to_vec())),
                            _ => {}
                        }
                    } else {
                        g.set(row, col, Some(number_text(b, ixfe, f64_at(v, 0))));
                    }
                }
            }
            REC_STRING => {
                if let Some((r, c)) = string_cell.take() {
                    g.set(r, c, read_string(b, d, 2));
                }
            }
            _ => {}
        }
    }
    // Rows of n_cols cells, trailing empty rows dropped
    let last = g.rows.iter().rposition(|r| r.is_some()).map_or(0, |r| r + 1);
    let s = &mut *sheet;
    for cells in &g.rows[..last] {
        let out = glib::g_malloc0((g.n_cols as usize + 1) * std::mem::size_of::<*mut c_char>()).cast::<*mut c_char>();
        for c in 0..g.n_cols as usize {
            let t = cells.as_ref().and_then(|cells| cells.get(c)).and_then(|t| t.as_deref()).unwrap_or_default();
            *out.add(c) = glib::strdup(t);
        }
        glib::g_ptr_array_add(s.rows, out.cast());
    }
    s.n_cols = g.n_cols;
    s.truncated = g.truncated as Gboolean;
    s.loaded = 1;
}

unsafe fn set_error(error: *mut *mut c_void, code: c_int, message: &CStr) {
    g_set_error_literal(error, g_io_error_quark(), code, message.as_ptr());
}

/// # Safety
/// `ole` is an OleReader; `encrypted` NULL or a gboolean; `error` NULL or a
/// GError location
pub unsafe extern "C" fn xls_reader_read(ole: *mut OleReader, max_sheets: c_uint, max_rows: c_uint, encrypted: *mut Gboolean, error: *mut *mut c_void) -> *mut Workbook {
    if !encrypted.is_null() {
        *encrypted = 0;
    }
    let biff8 = ole_reader_has(ole, c"Workbook".as_ptr()) != 0;
    let stream = ole_reader_read(ole, if biff8 { c"Workbook".as_ptr() } else { c"Book".as_ptr() }, BOOK_MAX_STREAM, error);
    if stream.is_null() {
        return null_mut();
    }
    let mut n = 0;
    let p = g_bytes_get_data(stream, &mut n).cast::<u8>();
    let data = if p.is_null() || n == 0 { &[][..] } else { std::slice::from_raw_parts(p, n) };
    let mut b = Book { data, biff8: false, codepage: 1252, date1904: false, strings: Vec::new(), formats: HashMap::new(), xf_formats: Vec::new() };
    let mut sheets: Vec<(u32, u8, Vec<u8>)> = Vec::new(); // position, kind, name
    let mut pos = 0;
    let mut ok = match next_record(&b, &mut pos) {
        Some((REC_BOF, d)) if d.len() >= 4 => {
            b.biff8 = u16_at(d, 0) >= 0x0600;
            true
        }
        _ => false,
    };
    while ok {
        let Some((kind, d)) = next_record(&b, &mut pos) else { break };
        let len = d.len();
        match kind {
            REC_EOF => break,
            REC_FILEPASS => {
                if !encrypted.is_null() {
                    *encrypted = 1;
                }
                set_error(error, IO_ERROR_PERMISSION_DENIED, &tr("the workbook is encrypted"));
                ok = false;
            }
            REC_CODEPAGE => {
                if len >= 2 {
                    b.codepage = u16_at(d, 0) as c_int;
                }
            }
            REC_DATEMODE => {
                if len >= 2 {
                    b.date1904 = u16_at(d, 0) != 0;
                }
            }
            REC_BOUNDSHEET => {
                if len >= 7 {
                    let name = read_string(&b, &d[6..], 1).unwrap_or_else(|| tr("Sheet").into_bytes());
                    sheets.push((u32_at(d, 0), d[5], name));
                }
            }
            REC_SST => read_sst(&mut b, d, &mut pos),
            REC_FORMAT | REC_FORMAT_OLD => {
                if len >= 3 {
                    if let Some(code) = read_string(&b, &d[2..], if b.biff8 { 2 } else { 1 }) {
                        b.formats.insert(u16_at(d, 0), code);
                    }
                }
            }
            REC_XF => {
                if len >= 4 {
                    b.xf_formats.push(u16_at(d, 2));
                }
            }
            _ => {}
        }
    }
    if ok && sheets.is_empty() {
        set_error(error, IO_ERROR_INVALID_DATA, &tr("the workbook has no sheet"));
        ok = false;
    } else if !ok && !error.is_null() && (*error).is_null() {
        set_error(error, IO_ERROR_INVALID_DATA, &tr("not an Excel workbook"));
    }
    let mut book = null_mut();
    if ok {
        book = spreadsheet_workbook_new(if b.biff8 { tr_static("Excel 97-2003 workbook") } else { tr_static("Excel 5.0/95 workbook") });
        let mut loaded = 0;
        for (position, kind, name) in &sheets {
            let name = glib::cstring(name);
            let sheet = spreadsheet_sheet_add(book, name.as_ptr());
            if *kind == 0 && loaded < max_sheets {
                read_sheet(&b, *position as usize, sheet, max_rows);
                loaded += 1;
            }
        }
    }
    g_bytes_unref(stream);
    book
}

/// The stream at path as GBytes (a NUL after the data), NULL with error set
/// when it cannot be read
unsafe fn ole_reader_read(ole: *mut OleReader, path: *const c_char, max_size: usize, error: *mut *mut c_void) -> *mut c_void {
    match (*ole).read(std::ffi::CStr::from_ptr(path).to_bytes(), max_size) {
        Ok(d) => glib::bytes_new_nul(&d),
        Err(e) => {
            glib::set_gerror(error, e);
            null_mut()
        }
    }
}

unsafe fn ole_reader_has(ole: *const OleReader, path: *const c_char) -> Gboolean {
    (*ole).has(std::ffi::CStr::from_ptr(path).to_bytes()) as Gboolean
}
