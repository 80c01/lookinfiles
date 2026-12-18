//! Spreadsheets for the preview (office/spreadsheet.rs): Excel (.xlsx)
//! and OpenDocument (.ods) workbooks read into the Workbook model that
//! xls_reader.rs also fills, and their sheets shown as tables.

#![forbid(unsafe_code)]

use crate::formats::zip_reader::{ZipError, ZipReader};
use crate::formats::zip_xml::{xml_attr, xml_local, zip_xml_read, zip_xml_rels};
use crate::gettext::tr;
use crate::glib::{self, io_error, MarkupFlow, MarkupHandler};
use crate::preview::preview_doc::{DocTable, DocWriter};
use std::collections::HashMap;
use std::ffi::{c_int, c_uint, CStr, CString};

const MAX_PART: usize = 48 * 1024 * 1024;
const MAX_COLS: u32 = 100; // SPREADSHEET_MAX_COLS

/// A sheet: its name and, when loaded, its rows of n_cols cells
#[derive(Debug, Default)]
pub struct Sheet {
    pub name: Vec<u8>,
    pub rows: Vec<Vec<Vec<u8>>>,
    pub n_cols: c_uint,
    /// More rows than max_rows
    pub truncated: bool,
    /// Its cells were read
    pub loaded: bool,
}

/// A workbook: its kind ("Excel workbook") and its sheets
#[derive(Debug)]
pub struct Workbook {
    pub format: CString,
    pub sheets: Vec<Sheet>,
}

impl Workbook {
    pub fn new(format: CString) -> Self {
        Workbook { format, sheets: Vec::new() }
    }

    /// A new sheet at the end (name None: "Sheet")
    pub fn add_sheet(&mut self, name: Option<&[u8]>) -> &mut Sheet {
        let name = name.map_or_else(|| tr("Sheet").into_bytes(), |n| glib::until_nul(n).to_vec());
        self.sheets.push(Sheet { name, ..Sheet::default() });
        self.sheets.last_mut().unwrap_or_else(|| unreachable!())
    }
}

fn column_name(index: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut n = index as u64 + 1;
    while n > 0 && out.len() < 7 {
        n -= 1;
        out.push(b'A' + (n % 26) as u8);
        n /= 26;
    }
    out.reverse();
    out
}

/// "A", "Z", "AA"... of a column index from 0
pub fn spreadsheet_column_name(index: c_uint) -> Vec<u8> {
    column_name(index)
}

fn column_index(r: &[u8]) -> c_int {
    if !r.first().is_some_and(|c| c.is_ascii_alphabetic()) {
        return -1;
    }
    let mut col = 0;
    for &c in r.iter().take_while(|c| c.is_ascii_alphabetic()) {
        col = col * 26 + (c.to_ascii_uppercase() - b'A' + 1) as c_int;
        if col > 16384 {
            return -1;
        }
    }
    col - 1
}

/// The column index of a cell reference ("C12" -> 2), -1 when there is none
pub fn spreadsheet_column_index(r: &[u8]) -> c_int {
    column_index(glib::until_nul(r))
}

// ---- Number formats ----

/// Section of a format code before the first ';', without quoted text,
/// escapes and [colour] / [$-locale] brackets
fn clean_code(code: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut p = 0;
    while p < code.len() && code[p] != b';' {
        match code[p] {
            b'"' => match code[p + 1..].iter().position(|&c| c == b'"') {
                Some(q) => p += 1 + q,
                None => break,
            },
            b'\\' if p + 1 < code.len() => p += 1,
            b'[' => match code[p..].iter().position(|&c| c == b']') {
                Some(q) => {
                    // [h], [mm] elapsed time keep their letters
                    if q > 1 && b"hHmMsS".contains(&code[p + 1]) {
                        out.extend_from_slice(&code[p + 1..p + q]);
                    }
                    p += q;
                }
                None => break,
            },
            c => out.push(c),
        }
        p += 1;
    }
    out
}

fn is_date_builtin(id: u32) -> bool {
    (14..=22).contains(&id) || (45..=47).contains(&id) || (27..=36).contains(&id) || (50..=58).contains(&id)
}

fn has_any(s: &[u8], set: &[u8]) -> bool {
    s.iter().any(|c| set.contains(c))
}

fn find(s: &[u8], needle: &[u8]) -> Option<usize> {
    s.windows(needle.len()).position(|w| w == needle)
}

fn code_is_date(clean: &[u8]) -> bool {
    clean.iter().any(|&c| b"dDyYhHsS".contains(&c) || ((c == b'm' || c == b'M') && !clean.contains(&b'0') && !clean.contains(&b'#')))
}

/// The cells keep the separators of their format code, whatever the locale:
/// numbers are written with a dot, as in the C locale
fn ascii_number(format: &CStr, value: f64) -> Vec<u8> {
    glib::ascii_format_number(format, value)
}

/// "2026-10-29", "2026-10-29 10:30", "10:30:00" from a serial date
fn format_date(value: f64, has_date: bool, has_time: bool, seconds: bool) -> Vec<u8> {
    let mut days = value.floor();
    let mut secs = glib::c_i64_of(((value - days) * 86400.0).round());
    if secs >= 86400 {
        days += 1.0;
        secs -= 86400;
    }
    let Some(dt) = ::glib::DateTime::from_utc(1899, 12, 30, 0, 0, 0.0).ok().and_then(|epoch| epoch.add_days(glib::c_int_of(days)).ok()) else {
        return ascii_number(c"%g", value);
    };
    let fmt = match (has_date, has_time, seconds) {
        (true, true, true) => "%Y-%m-%d %H:%M:%S",
        (true, true, false) => "%Y-%m-%d %H:%M",
        (_, true, true) => "%H:%M:%S",
        (_, true, false) => "%H:%M",
        _ => "%Y-%m-%d",
    };
    dt.add_seconds(secs as f64).and_then(|full| full.format(fmt)).map_or_else(|_| Vec::new(), |t| t.as_bytes().to_vec())
}

/// Number with a fixed number of decimals and optional thousands separators
fn format_fixed(value: f64, decimals: i32, thousands: bool) -> Vec<u8> {
    let format = glib::cstring(format!("%.{}f", decimals.clamp(0, 30)).as_bytes());
    let digits = ascii_number(&format, value.abs());
    let dot = digits.iter().position(|&c| c == b'.');
    let int_len = dot.unwrap_or(digits.len());
    let mut out = Vec::new();
    if value < 0.0 && !digits.iter().all(|&c| c == b'0' || c == b'.') {
        out.push(b'-');
    }
    for (i, &d) in digits[..int_len].iter().enumerate() {
        if thousands && i > 0 && (int_len - i) % 3 == 0 {
            out.push(b',');
        }
        out.push(d);
    }
    if let Some(dot) = dot {
        out.extend_from_slice(&digits[dot..]);
    }
    out
}

/// General format: up to 10 significant digits, no trailing zeros
fn format_general(value: f64) -> Vec<u8> {
    if value == value.floor() && value.abs() < 1e15 {
        ascii_number(c"%.0f", value)
    } else {
        ascii_number(c"%.10g", value)
    }
}

fn builtin(id: u32) -> Option<&'static [u8]> {
    Some(match id {
        1 => b"0",
        2 => b"0.00",
        3 => b"#,##0",
        4 => b"#,##0.00",
        9 => b"0%",
        10 => b"0.00%",
        11 => b"0.00E+00",
        37 | 38 => b"#,##0 ;(#,##0)",
        39 | 40 => b"#,##0.00;(#,##0.00)",
        48 => b"##0.0E+0",
        _ => return None,
    })
}

fn format_number(value: f64, id: u32, format_code: Option<&[u8]>) -> Vec<u8> {
    let format_code = format_code.or_else(|| builtin(id));
    if is_date_builtin(id) && format_code.is_none() {
        let time_only = (18..=21).contains(&id) || (45..=47).contains(&id);
        return format_date(value, !time_only || id == 22, time_only || id == 22, matches!(id, 19 | 21 | 46 | 47));
    }
    let Some(fc) = format_code.filter(|f| !f.eq_ignore_ascii_case(b"General") && f.first() != Some(&b'@')) else {
        return format_general(value);
    };
    let code = clean_code(fc);
    if code_is_date(&code) {
        let date = has_any(&code, b"dDyY") || (has_any(&code, b"mM") && !has_any(&code, b"hH"));
        return format_date(value, date, has_any(&code, b"hHsS"), has_any(&code, b"sS"));
    }
    if has_any(&code, b"Ee") && code.contains(&b'0') {
        return ascii_number(c"%.2E", value);
    }
    let percent = code.contains(&b'%');
    let thousands = find(&code, b"#,").is_some() || find(&code, b"0,0").is_some();
    let decimals = code.iter().position(|&c| c == b'.').map_or(0, |dot| code[dot + 1..].iter().take_while(|&&c| c == b'0' || c == b'#').count()) as i32;
    let mut out = if !code.contains(&b'0') && !code.contains(&b'#') {
        format_general(value)
    } else {
        let mut num = format_fixed(if percent { value * 100.0 } else { value }, decimals, thousands);
        if percent {
            num.push(b'%');
        }
        num
    };
    // Currency symbols written in the code ("$#,##0.00", "#,##0 €")
    let currency: Option<&[u8]> = [&b"$"[..], "€".as_bytes(), "£".as_bytes()].into_iter().find(|c| find(fc, c).is_some());
    if let Some(cur) = currency {
        let digit = fc.iter().position(|c| b"0#".contains(c));
        if digit.is_some_and(|d| find(fc, cur).is_some_and(|at| at < d)) {
            out = [cur, &out].concat();
        } else {
            out = [&out, &b" "[..], cur].concat();
        }
    }
    out
}

/// A cell value in a number format: a built-in id, or its format code
pub fn spreadsheet_format_number(value: f64, builtin_id: c_uint, format_code: Option<&[u8]>) -> Vec<u8> {
    format_number(value, builtin_id, format_code.map(glib::until_nul))
}

// ---- Rows ----

struct RowBuilder {
    max_rows: u32,
    row: Vec<Vec<u8>>,      // cells of the current row
    last_filled_row: c_int, // index in sheet.rows of the last row with content
}

impl RowBuilder {
    fn new(max_rows: u32) -> Self {
        RowBuilder { max_rows, row: Vec::new(), last_filled_row: -1 }
    }

    fn set(&mut self, col: u32, text: Vec<u8>) {
        if col >= MAX_COLS {
            return;
        }
        while self.row.len() as u32 <= col {
            self.row.push(Vec::new());
        }
        self.row[col as usize] = text;
    }

    /// End the current row; false once max_rows rows are stored
    fn end(&mut self, s: &mut Sheet, mut repeat: u32) -> bool {
        let last = self.row.iter().rposition(|c| !c.is_empty()).map(|i| i as u32 + 1);
        let filled = last.is_some();
        if !filled && repeat > 100 {
            repeat = 1; // long runs of empty rows (the end of an .ods sheet)
        }
        let cells: Vec<Vec<u8>> = self.row.iter().map(|c| glib::until_nul(c).to_vec()).collect();
        for _ in 0..repeat.max(1) {
            if s.rows.len() as u32 >= self.max_rows {
                s.truncated = true;
                self.row.clear();
                return false;
            }
            s.rows.push(cells.clone());
            if let Some(last) = last {
                self.last_filled_row = s.rows.len() as c_int - 1;
                s.n_cols = s.n_cols.max(last);
            }
        }
        self.row.clear();
        true
    }

    /// Drop trailing empty rows, pad rows to n_cols
    fn finish(&mut self, s: &mut Sheet) {
        s.rows.truncate((self.last_filled_row + 1) as usize);
        for row in &mut s.rows {
            row.resize(s.n_cols as usize, Vec::new());
        }
        s.loaded = true;
    }
}

/// The local part of a name
fn local(name: &[u8]) -> &[u8] {
    xml_local(name)
}

// ---- XLSX ----

#[derive(Default)]
struct SharedStrings {
    strings: Vec<Vec<u8>>,
    text: Vec<u8>,
    in_si: bool,
    in_t: bool,
    in_rph: bool, // phonetic runs are not shown
}

impl MarkupHandler for SharedStrings {
    fn start(&mut self, name: &[u8], _: &[(&[u8], &[u8])]) -> MarkupFlow {
        match local(name) {
            b"si" => {
                self.in_si = true;
                self.text.clear();
            }
            b"t" => self.in_t = true,
            b"rPh" => self.in_rph = true,
            _ => {}
        }
        MarkupFlow::Go
    }

    fn end(&mut self, name: &[u8]) -> MarkupFlow {
        match local(name) {
            b"si" => {
                self.strings.push(self.text.clone());
                self.in_si = false;
            }
            b"t" => self.in_t = false,
            b"rPh" => self.in_rph = false,
            _ => {}
        }
        MarkupFlow::Go
    }

    fn text(&mut self, text: &[u8], _: &[u8]) -> MarkupFlow {
        if self.in_si && self.in_t && !self.in_rph {
            self.text.extend_from_slice(text);
        }
        MarkupFlow::Go
    }
}

#[derive(Default)]
struct Styles {
    xf_formats: Vec<u32>,         // numFmtId per cell style index
    codes: HashMap<u32, Vec<u8>>, // numFmtId -> format code
    in_cell_xfs: bool,
}

impl MarkupHandler for Styles {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        match local(name) {
            b"numFmt" => {
                if let (Some(id), Some(code)) = (xml_attr(attrs, b"numFmtId"), xml_attr(attrs, b"formatCode")) {
                    self.codes.insert(glib::atoi(id) as u32, code.to_vec());
                }
            }
            b"cellXfs" => self.in_cell_xfs = true,
            b"xf" if self.in_cell_xfs => self.xf_formats.push(xml_attr(attrs, b"numFmtId").map_or(0, |id| glib::atoi(id) as u32)),
            _ => {}
        }
        MarkupFlow::Go
    }

    fn end(&mut self, name: &[u8]) -> MarkupFlow {
        if local(name) == b"cellXfs" {
            self.in_cell_xfs = false;
        }
        MarkupFlow::Go
    }
}

struct SheetParse<'a> {
    b: RowBuilder,
    sheet: &'a mut Sheet,
    strings: &'a [Vec<u8>],
    styles: &'a Styles,
    col: c_int,            // column of the current cell
    kind: Option<Vec<u8>>, // t attribute
    style: c_int,          // s attribute
    value: Vec<u8>,        // <v> or inline <t> text
    in_value: bool,
    next_col: c_int,
}

fn xlsx_cell_text(p: &SheetParse) -> Vec<u8> {
    let v = glib::until_nul(&p.value);
    let t = p.kind.as_deref();
    match t {
        Some(b"s") => {
            let i = glib::atoi(v) as u32;
            return p.strings.get(i as usize).map_or_else(Vec::new, |s| glib::until_nul(s).to_vec());
        }
        Some(b"b") => return if v == b"1" { b"TRUE".to_vec() } else { b"FALSE".to_vec() },
        Some(b"str" | b"inlineStr" | b"e") => return v.to_vec(),
        _ if v.is_empty() => return Vec::new(),
        _ => {}
    }
    let (num, read) = glib::ascii_strtod(v);
    if read == 0 {
        return v.to_vec();
    }
    let fmt_id = if p.style >= 0 { p.styles.xf_formats.get(p.style as usize).copied().unwrap_or(0) } else { 0 };
    format_number(num, fmt_id, p.styles.codes.get(&fmt_id).map(|c| glib::until_nul(c)))
}

impl MarkupHandler for SheetParse<'_> {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        match local(name) {
            b"row" => {
                // Rows skipped in the file are empty rows
                let rows = |p: &SheetParse| p.sheet.rows.len() as u32;
                let index = xml_attr(attrs, b"r").map_or(rows(self) + 1, |r| glib::atoi(r) as u32);
                while index > 1 && rows(self) < index - 1 && rows(self) < self.b.max_rows {
                    self.b.end(&mut *self.sheet, 1);
                }
                self.next_col = 0;
            }
            b"c" => {
                self.col = xml_attr(attrs, b"r").map_or(self.next_col, column_index);
                self.kind = xml_attr(attrs, b"t").map(|t| t.to_vec());
                self.style = xml_attr(attrs, b"s").map_or(-1, glib::atoi);
                self.value.clear();
            }
            b"v" | b"t" => self.in_value = true,
            _ => {}
        }
        MarkupFlow::Go
    }

    fn end(&mut self, name: &[u8]) -> MarkupFlow {
        match local(name) {
            b"v" | b"t" => self.in_value = false,
            b"c" => {
                if self.col >= 0 {
                    let text = xlsx_cell_text(self);
                    self.b.set(self.col as u32, text);
                    self.next_col = self.col + 1;
                }
            }
            b"row" => {
                if !self.b.end(&mut *self.sheet, 1) {
                    return MarkupFlow::Stop;
                }
            }
            _ => {}
        }
        MarkupFlow::Go
    }

    fn text(&mut self, text: &[u8], _: &[u8]) -> MarkupFlow {
        if self.in_value {
            self.value.extend_from_slice(text);
        }
        MarkupFlow::Go
    }
}

#[derive(Default)]
struct WorkbookParse {
    names: Vec<Option<Vec<u8>>>,
    rids: Vec<Option<Vec<u8>>>,
}

impl MarkupHandler for WorkbookParse {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        if local(name) == b"sheet" {
            self.names.push(xml_attr(attrs, b"name").map(|n| n.to_vec()));
            // r:id (the relationship namespace prefix varies)
            let rid = attrs.iter().filter(|(n, _)| n.ends_with(b":id")).last().map(|(_, v)| v.to_vec());
            self.rids.push(rid);
        }
        MarkupFlow::Go
    }
}

/// zip_xml_read(): whether the part was read (or stopped on purpose)
fn parse(zip: &ZipReader, part: &[u8], max: usize, optional: bool, handler: &mut dyn MarkupHandler) -> Result<bool, ZipError> {
    zip_xml_read(zip, part, max, optional, handler)
}

fn read_xlsx(zip: &ZipReader, max_sheets: u32, max_rows: u32) -> Result<Workbook, ZipError> {
    let mut w = WorkbookParse::default();
    parse(zip, b"xl/workbook.xml", MAX_PART, false, &mut w)?;
    let rels = zip_xml_rels(zip, b"xl/workbook.xml");
    let mut ss = SharedStrings::default();
    let _ = parse(zip, b"xl/sharedStrings.xml", MAX_PART, true, &mut ss);
    let mut styles = Styles::default();
    let _ = parse(zip, b"xl/styles.xml", MAX_PART, true, &mut styles);

    let mut book = Workbook::new(tr("Excel workbook"));
    for (i, name) in w.names.iter().enumerate() {
        let sheet = book.add_sheet(name.as_deref());
        if i as u32 >= max_sheets {
            continue;
        }
        let fallback = format!("xl/worksheets/sheet{}.xml", i + 1).into_bytes();
        let part = w.rids[i].as_ref().and_then(|r| rels.get(r)).unwrap_or(&fallback);
        let mut p = SheetParse { b: RowBuilder::new(max_rows), sheet, strings: &ss.strings, styles: &styles, col: 0, kind: None, style: -1, value: Vec::new(), in_value: false, next_col: 0 };
        if matches!(parse(zip, part, MAX_PART, true, &mut p), Ok(true)) {
            p.b.finish(p.sheet);
        }
    }
    Ok(book)
}

// ---- ODS ----

struct OdsParse {
    book: Workbook,
    max_sheets: u32,
    b: RowBuilder,
    in_table: bool,   // a sheet whose cells are read
    table_depth: u32, // nested tables (subtables) are skipped
    in_cell: bool,
    cell_repeat: c_int,
    col: u32,
    text: Vec<u8>,
    paragraphs: c_int,
    row_repeat: c_int,
}

impl OdsParse {
    /// The sheet being read (the last one added)
    fn sheet(&mut self) -> &mut Sheet {
        self.book.sheets.last_mut().unwrap_or_else(|| unreachable!("a row outside a table"))
    }
}

impl MarkupHandler for OdsParse {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        if name == b"table:table" {
            self.table_depth += 1;
            if self.table_depth > 1 {
                return MarkupFlow::Go;
            }
            self.book.add_sheet(xml_attr(attrs, b"name"));
            self.in_table = self.book.sheets.len() as u32 <= self.max_sheets;
            self.b.last_filled_row = -1;
            self.b.row.clear();
            return MarkupFlow::Go;
        }
        if !self.in_table || self.table_depth != 1 {
            return MarkupFlow::Go;
        }
        match name {
            b"table:table-row" => {
                self.row_repeat = xml_attr(attrs, b"number-rows-repeated").map_or(1, glib::atoi);
                self.col = 0;
            }
            b"table:table-cell" | b"table:covered-table-cell" => {
                self.cell_repeat = xml_attr(attrs, b"number-columns-repeated").map_or(1, glib::atoi);
                self.in_cell = true;
                self.paragraphs = 0;
                self.text.clear();
            }
            b"text:p" if self.in_cell => {
                if self.paragraphs > 0 {
                    self.text.push(b' ');
                }
                self.paragraphs += 1;
            }
            b"text:s" if self.in_cell => {
                let n = xml_attr(attrs, b"c").map_or(1, glib::atoi);
                for _ in 0..n {
                    self.text.push(b' ');
                }
            }
            b"text:tab" | b"text:line-break" if self.in_cell => self.text.push(b' '),
            _ => {}
        }
        MarkupFlow::Go
    }

    fn end(&mut self, name: &[u8]) -> MarkupFlow {
        if name == b"table:table" {
            if self.table_depth == 1 && self.in_table {
                let mut b = std::mem::replace(&mut self.b, RowBuilder::new(0));
                b.finish(self.sheet());
                self.b = b;
                self.in_table = false;
            }
            self.table_depth = self.table_depth.wrapping_sub(1);
            return MarkupFlow::Go;
        }
        if !self.in_table || self.table_depth != 1 {
            return MarkupFlow::Go;
        }
        match name {
            b"table:table-cell" | b"table:covered-table-cell" => {
                let empty = self.text.is_empty();
                let repeat = if empty { self.cell_repeat.min(MAX_COLS as c_int) } else { self.cell_repeat.min(1000) };
                for _ in 0..repeat {
                    if !empty {
                        let text = glib::until_nul(&self.text).to_vec();
                        self.b.set(self.col, text);
                    }
                    self.col = self.col.wrapping_add(1);
                }
                self.in_cell = false;
            }
            b"table:table-row" => {
                let mut b = std::mem::replace(&mut self.b, RowBuilder::new(0));
                let repeat = self.row_repeat.max(1) as u32;
                let more = b.end(self.sheet(), repeat);
                if !more {
                    b.finish(self.sheet());
                }
                self.b = b;
                if !more {
                    self.in_table = false;
                    if self.book.sheets.len() as u32 >= self.max_sheets {
                        return MarkupFlow::Stop;
                    }
                }
            }
            _ => {}
        }
        MarkupFlow::Go
    }

    fn text(&mut self, text: &[u8], _: &[u8]) -> MarkupFlow {
        if self.in_table && self.in_cell {
            self.text.extend_from_slice(text);
        }
        MarkupFlow::Go
    }
}

fn read_ods(zip: &ZipReader, max_sheets: u32, max_rows: u32) -> Result<Workbook, ZipError> {
    let book = Workbook::new(tr("OpenDocument spreadsheet"));
    let mut p = OdsParse { book, max_sheets, b: RowBuilder::new(max_rows), in_table: false, table_depth: 0, in_cell: false, cell_repeat: 1, col: 0, text: Vec::new(), paragraphs: 0, row_repeat: 1 };
    parse(zip, b"content.xml", MAX_PART * 4, false, &mut p)?;
    Ok(p.book)
}

/// The workbook of an .xlsx or .ods file: its sheets, the first max_sheets
/// read (max_rows rows each at most)
pub fn spreadsheet_read(path: &[u8], max_sheets: c_uint, max_rows: c_uint) -> Result<Workbook, ZipError> {
    let zip = ZipReader::open(path)?;
    if zip.has(b"xl/workbook.xml") {
        read_xlsx(&zip, max_sheets, max_rows)
    } else if zip.has(b"content.xml") {
        read_ods(&zip, max_sheets, max_rows)
    } else {
        Err(io_error(::gio::IOErrorEnum::InvalidData, tr("not a spreadsheet (no workbook)").as_bytes()))
    }
}

/// The loaded sheets as tables, with the notes on what is left out
pub fn spreadsheet_append_sheets(doc: &mut DocWriter, book: &Workbook, shown: c_uint, max_rows: c_uint) {
    let sheets = &book.sheets;
    for (i, sheet) in sheets.iter().enumerate() {
        if !sheet.loaded {
            continue;
        }
        if sheets.len() > 1 || i > 0 {
            doc.section(&sheet.name);
        } else {
            doc.append(b"\n");
        }
        if sheet.rows.is_empty() || sheet.n_cols == 0 {
            doc.note(tr("(empty)").as_bytes());
            continue;
        }
        let mut table = DocTable::new(sheet.n_cols);
        table.set_row_numbers(true);
        table.set_header(&(0..sheet.n_cols).map(column_name).collect::<Vec<_>>());
        for cells in &sheet.rows {
            table.add_row(cells);
        }
        doc.add_table(&table);
        if sheet.truncated {
            doc.note(&glib::printf_u(&tr("Showing the first %u rows."), &[max_rows]));
        }
    }
    if sheets.len() as u32 > shown {
        doc.note(&glib::printf_u(&tr("\nThe first %u sheets are shown."), &[shown]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns() {
        assert_eq!(column_name(0), b"A");
        assert_eq!(column_name(25), b"Z");
        assert_eq!(column_name(26), b"AA");
        assert_eq!(column_index(b"C12"), 2);
        assert_eq!(column_index(b"aa1"), 26);
        assert_eq!(column_index(b"1"), -1);
    }

    #[test]
    fn codes() {
        assert_eq!(clean_code(b"[Red]\"x\"0.00;-0"), b"0.00");
        assert_eq!(clean_code(b"[h]:mm"), b"h:mm");
        assert!(code_is_date(b"mm/yy"));
        assert!(!code_is_date(b"0.0m"));
    }
}
