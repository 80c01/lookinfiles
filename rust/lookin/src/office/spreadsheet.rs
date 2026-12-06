//! Spreadsheets for the preview (src/office/spreadsheet.h): Excel (.xlsx)
//! and OpenDocument (.ods) workbooks read into the Workbook model that
//! xls_reader.c also fills, and their sheets shown as tables.

use crate::capi::preview_doc::{preview_doc_add_table, preview_doc_append_len, preview_doc_note, preview_doc_section, preview_table_add_row, preview_table_free, preview_table_new, preview_table_set_header, PreviewDoc, PreviewTable};
use crate::formats::zip_reader::{zip_reader_free, zip_reader_has, zip_reader_open, ZipReader};
use crate::formats::zip_xml::{zip_xml_parse, zip_xml_relationships, zip_xml_stop};
use crate::gettext::{tr, tr_static};
use crate::glib::{self, cstr, cstring, GHashTable, GMarkupParser, GPtrArray, Gboolean};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

const MAX_PART: usize = 48 * 1024 * 1024;
const MAX_COLS: u32 = 100; // SPREADSHEET_MAX_COLS
const IO_ERROR_INVALID_DATA: c_int = 35;

/// Sheet (spreadsheet.h)
#[repr(C)]
pub struct Sheet {
    pub(crate) name: *mut c_char,
    pub(crate) rows: *mut GPtrArray, // GStrv of n_cols cells
    pub(crate) n_cols: c_uint,
    pub(crate) truncated: Gboolean,
    pub(crate) loaded: Gboolean,
}

/// Workbook (spreadsheet.h)
#[repr(C)]
pub struct Workbook {
    pub(crate) format: *const c_char,
    pub(crate) sheets: *mut GPtrArray, // Sheet*
}

extern "C" {
    fn g_ptr_array_set_size(array: *mut GPtrArray, length: c_int);
    fn g_ptr_array_free(array: *mut GPtrArray, free_segment: Gboolean) -> *mut *mut c_void;

    fn g_strv_length(v: *mut *mut c_char) -> c_uint;
    fn g_date_time_new_utc(y: c_int, m: c_int, d: c_int, h: c_int, min: c_int, s: f64) -> *mut glib::GDateTime;
    fn g_date_time_add_days(dt: *mut glib::GDateTime, days: c_int) -> *mut glib::GDateTime;
    fn g_date_time_add_seconds(dt: *mut glib::GDateTime, seconds: f64) -> *mut glib::GDateTime;
    fn g_date_time_format(dt: *mut glib::GDateTime, format: *const c_char) -> *mut c_char;
    fn g_date_time_unref(dt: *mut glib::GDateTime);
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn preview_table_set_row_numbers(table: *mut PreviewTable, row_numbers: Gboolean);
}

unsafe extern "C" fn sheet_free(data: *mut c_void) {
    let s = data.cast::<Sheet>();
    glib::g_free((*s).name.cast());
    g_ptr_array_free((*s).rows, 1);
    glib::g_free(s.cast());
}

unsafe fn sheet_new(name: *const c_char) -> *mut Sheet {
    let s = glib::g_malloc0(std::mem::size_of::<Sheet>()).cast::<Sheet>();
    (*s).name = if name.is_null() { glib::strdup(tr("Sheet").as_bytes()) } else { glib::g_strdup(name) };
    (*s).rows = glib::g_ptr_array_new_with_free_func(Some(glib::g_strfreev_notify));
    s
}

unsafe fn workbook_new(format: *const c_char) -> *mut Workbook {
    let book = glib::g_malloc0(std::mem::size_of::<Workbook>()).cast::<Workbook>();
    (*book).format = format;
    (*book).sheets = glib::g_ptr_array_new_with_free_func(Some(sheet_free));
    book
}

/// # Safety
/// `format` is a static C string.
#[no_mangle]
pub unsafe extern "C" fn spreadsheet_workbook_new(format: *const c_char) -> *mut Workbook {
    workbook_new(format)
}

/// # Safety
/// `book` is a Workbook; `name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn spreadsheet_sheet_add(book: *mut Workbook, name: *const c_char) -> *mut Sheet {
    let s = sheet_new(name);
    glib::g_ptr_array_add((*book).sheets, s.cast());
    s
}

/// # Safety
/// `book` is NULL or a Workbook.
#[no_mangle]
pub unsafe extern "C" fn workbook_free(book: *mut Workbook) {
    if book.is_null() {
        return;
    }
    g_ptr_array_free((*book).sheets, 1);
    glib::g_free(book.cast());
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

#[no_mangle]
pub extern "C" fn spreadsheet_column_name(index: c_uint) -> *mut c_char {
    glib::strdup(&column_name(index))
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

/// # Safety
/// `r` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn spreadsheet_column_index(r: *const c_char) -> c_int {
    cstr(r).map_or(-1, column_index)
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
    let mut buf = [0 as c_char; 512]; // "%.2f" of 1e300 fits
    // SAFETY: buf has the size given
    unsafe {
        glib::g_ascii_formatd(buf.as_mut_ptr(), buf.len() as i32, format.as_ptr(), value);
        cstr(buf.as_ptr()).unwrap_or_default().to_vec()
    }
}

/// "2026-10-29", "2026-10-29 10:30", "10:30:00" from a serial date
fn format_date(value: f64, has_date: bool, has_time: bool, seconds: bool) -> Vec<u8> {
    let mut days = value.floor();
    let mut secs = glib::c_i64_of(((value - days) * 86400.0).round());
    if secs >= 86400 {
        days += 1.0;
        secs -= 86400;
    }
    // SAFETY: GDateTimes created and released here
    unsafe {
        let epoch = g_date_time_new_utc(1899, 12, 30, 0, 0, 0.0);
        let dt = g_date_time_add_days(epoch, glib::c_int_of(days));
        g_date_time_unref(epoch);
        if dt.is_null() {
            return ascii_number(c"%g", value);
        }
        let full = g_date_time_add_seconds(dt, secs as f64);
        g_date_time_unref(dt);
        let fmt = match (has_date, has_time, seconds) {
            (true, true, true) => c"%Y-%m-%d %H:%M:%S",
            (true, true, false) => c"%Y-%m-%d %H:%M",
            (_, true, true) => c"%H:%M:%S",
            (_, true, false) => c"%H:%M",
            _ => c"%Y-%m-%d",
        };
        let out = glib::take(g_date_time_format(full, fmt.as_ptr()));
        g_date_time_unref(full);
        out.unwrap_or_default()
    }
}

/// Number with a fixed number of decimals and optional thousands separators
fn format_fixed(value: f64, decimals: i32, thousands: bool) -> Vec<u8> {
    let format = cstring(format!("%.{}f", decimals.clamp(0, 30)).as_bytes());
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

/// # Safety
/// `format_code` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn spreadsheet_format_number(value: f64, builtin_id: c_uint, format_code: *const c_char) -> *mut c_char {
    glib::strdup(&format_number(value, builtin_id, cstr(format_code)))
}

// ---- Rows ----

struct RowBuilder {
    sheet: *mut Sheet,
    max_rows: u32,
    row: Vec<Vec<u8>>,     // cells of the current row
    last_filled_row: c_int, // index in sheet->rows of the last row with content
}

impl RowBuilder {
    fn new(sheet: *mut Sheet, max_rows: u32) -> Self {
        RowBuilder { sheet, max_rows, row: Vec::new(), last_filled_row: -1 }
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
    unsafe fn end(&mut self, mut repeat: u32) -> bool {
        let last = self.row.iter().rposition(|c| !c.is_empty()).map(|i| i as u32 + 1);
        let filled = last.is_some();
        if !filled && repeat > 100 {
            repeat = 1; // long runs of empty rows (the end of an .ods sheet)
        }
        let s = &mut *self.sheet;
        let cells: Vec<&[u8]> = self.row.iter().map(|c| c.as_slice()).collect();
        for _ in 0..repeat.max(1) {
            if (*s.rows).len >= self.max_rows {
                s.truncated = 1;
                self.row.clear();
                return false;
            }
            glib::g_ptr_array_add(s.rows, glib::strv(&cells).cast());
            if let Some(last) = last {
                self.last_filled_row = (*s.rows).len as c_int - 1;
                s.n_cols = s.n_cols.max(last);
            }
        }
        self.row.clear();
        true
    }

    /// Drop trailing empty rows, pad rows to n_cols
    unsafe fn finish(&mut self) {
        let s = &mut *self.sheet;
        g_ptr_array_set_size(s.rows, self.last_filled_row + 1);
        for r in 0..(*s.rows).len as usize {
            let slot = (*s.rows).pdata.add(r);
            let cells = (*slot).cast::<*mut c_char>();
            let n = g_strv_length(cells);
            if n != s.n_cols {
                let items = glib::strv_items(cells);
                let fixed: Vec<&[u8]> = (0..s.n_cols as usize).map(|c| items.get(c).map_or(&b""[..], |v| v.as_slice())).collect();
                *slot = glib::strv(&fixed).cast();
                glib::g_strfreev_notify(cells.cast());
            }
        }
        s.loaded = 1;
    }
}

// ---- Parsing helpers ----

unsafe fn local<'a>(name: *const c_char) -> &'a [u8] {
    let n = cstr(name).unwrap_or_default();
    n.rsplit(|&c| c == b':').next().unwrap_or(n)
}

unsafe fn xml_attr<'a>(names: *mut *const c_char, values: *mut *const c_char, want: &[u8]) -> Option<&'a [u8]> {
    let mut i = 0;
    while !(*names.add(i)).is_null() {
        if local(*names.add(i)) == want {
            return cstr(*values.add(i));
        }
        i += 1;
    }
    None
}

unsafe fn text_of<'a>(text: *const c_char, len: usize) -> &'a [u8] {
    std::slice::from_raw_parts(text.cast::<u8>(), len)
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

unsafe extern "C" fn ss_start(_: *mut c_void, name: *const c_char, _: *mut *const c_char, _: *mut *const c_char, data: *mut c_void, _: *mut *mut c_void) {
    let s = &mut *data.cast::<SharedStrings>();
    match local(name) {
        b"si" => {
            s.in_si = true;
            s.text.clear();
        }
        b"t" => s.in_t = true,
        b"rPh" => s.in_rph = true,
        _ => {}
    }
}

unsafe extern "C" fn ss_end(_: *mut c_void, name: *const c_char, data: *mut c_void, _: *mut *mut c_void) {
    let s = &mut *data.cast::<SharedStrings>();
    match local(name) {
        b"si" => {
            s.strings.push(s.text.clone());
            s.in_si = false;
        }
        b"t" => s.in_t = false,
        b"rPh" => s.in_rph = false,
        _ => {}
    }
}

unsafe extern "C" fn ss_text(_: *mut c_void, text: *const c_char, len: usize, data: *mut c_void, _: *mut *mut c_void) {
    let s = &mut *data.cast::<SharedStrings>();
    if s.in_si && s.in_t && !s.in_rph {
        s.text.extend_from_slice(text_of(text, len));
    }
}

#[derive(Default)]
struct Styles {
    xf_formats: Vec<u32>,         // numFmtId per cell style index
    codes: HashMap<u32, Vec<u8>>, // numFmtId -> format code
    in_cell_xfs: bool,
}

unsafe extern "C" fn styles_start(_: *mut c_void, name: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, _: *mut *mut c_void) {
    let st = &mut *data.cast::<Styles>();
    match local(name) {
        b"numFmt" => {
            if let (Some(id), Some(code)) = (xml_attr(names, values, b"numFmtId"), xml_attr(names, values, b"formatCode")) {
                st.codes.insert(glib::atoi(id) as u32, code.to_vec());
            }
        }
        b"cellXfs" => st.in_cell_xfs = true,
        b"xf" if st.in_cell_xfs => st.xf_formats.push(xml_attr(names, values, b"numFmtId").map_or(0, |id| glib::atoi(id) as u32)),
        _ => {}
    }
}

unsafe extern "C" fn styles_end(_: *mut c_void, name: *const c_char, data: *mut c_void, _: *mut *mut c_void) {
    if local(name) == b"cellXfs" {
        (*data.cast::<Styles>()).in_cell_xfs = false;
    }
}

struct SheetParse<'a> {
    b: RowBuilder,
    strings: &'a [Vec<u8>],
    styles: &'a Styles,
    col: c_int,             // column of the current cell
    kind: Option<Vec<u8>>,  // t attribute
    style: c_int,           // s attribute
    value: Vec<u8>,         // <v> or inline <t> text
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

unsafe extern "C" fn sheet_start(_: *mut c_void, name: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, _: *mut *mut c_void) {
    let p = &mut *data.cast::<SheetParse>();
    match local(name) {
        b"row" => {
            // Rows skipped in the file are empty rows
            let rows = |p: &SheetParse| (*(*p.b.sheet).rows).len;
            let index = xml_attr(names, values, b"r").map_or(rows(p) + 1, |r| glib::atoi(r) as u32);
            while index > 1 && rows(p) < index - 1 && rows(p) < p.b.max_rows {
                p.b.end(1);
            }
            p.next_col = 0;
        }
        b"c" => {
            p.col = xml_attr(names, values, b"r").map_or(p.next_col, column_index);
            p.kind = xml_attr(names, values, b"t").map(|t| t.to_vec());
            p.style = xml_attr(names, values, b"s").map_or(-1, glib::atoi);
            p.value.clear();
        }
        b"v" | b"t" => p.in_value = true,
        _ => {}
    }
}

unsafe extern "C" fn sheet_end(_: *mut c_void, name: *const c_char, data: *mut c_void, error: *mut *mut c_void) {
    let p = &mut *data.cast::<SheetParse>();
    match local(name) {
        b"v" | b"t" => p.in_value = false,
        b"c" => {
            if p.col >= 0 {
                let text = xlsx_cell_text(p);
                p.b.set(p.col as u32, text);
                p.next_col = p.col + 1;
            }
        }
        b"row" => {
            if !p.b.end(1) {
                zip_xml_stop(error);
            }
        }
        _ => {}
    }
}

unsafe extern "C" fn sheet_text(_: *mut c_void, text: *const c_char, len: usize, data: *mut c_void, _: *mut *mut c_void) {
    let p = &mut *data.cast::<SheetParse>();
    if p.in_value {
        p.value.extend_from_slice(text_of(text, len));
    }
}

#[derive(Default)]
struct WorkbookParse {
    names: Vec<Option<Vec<u8>>>,
    rids: Vec<Option<Vec<u8>>>,
}

unsafe extern "C" fn wb_start(_: *mut c_void, name: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, _: *mut *mut c_void) {
    let w = &mut *data.cast::<WorkbookParse>();
    if local(name) == b"sheet" {
        w.names.push(xml_attr(names, values, b"name").map(|n| n.to_vec()));
        // r:id (the relationship namespace prefix varies)
        let mut rid = None;
        let mut i = 0;
        while !(*names.add(i)).is_null() {
            if cstr(*names.add(i)).unwrap_or_default().ends_with(b":id") {
                rid = cstr(*values.add(i));
            }
            i += 1;
        }
        w.rids.push(rid.map(|r| r.to_vec()));
    }
}

static WB_PARSER: GMarkupParser = GMarkupParser { start_element: Some(wb_start), ..GMarkupParser::NONE };
static SS_PARSER: GMarkupParser = GMarkupParser { start_element: Some(ss_start), end_element: Some(ss_end), text: Some(ss_text), ..GMarkupParser::NONE };
static STYLES_PARSER: GMarkupParser = GMarkupParser { start_element: Some(styles_start), end_element: Some(styles_end), ..GMarkupParser::NONE };
static SHEET_PARSER: GMarkupParser = GMarkupParser { start_element: Some(sheet_start), end_element: Some(sheet_end), text: Some(sheet_text), ..GMarkupParser::NONE };

unsafe fn parse<T>(zip: *mut ZipReader, part: &CStr, max: usize, optional: bool, parser: &GMarkupParser, data: &mut T, error: *mut *mut c_void) -> bool {
    zip_xml_parse(zip.cast(), part.as_ptr(), max, optional as Gboolean, parser, (data as *mut T).cast(), error) != 0
}

fn name_ptr(name: &Option<Vec<u8>>) -> Option<std::ffi::CString> {
    name.as_ref().map(|n| cstring(n))
}

unsafe fn read_xlsx(zip: *mut ZipReader, max_sheets: u32, max_rows: u32, error: *mut *mut c_void) -> *mut Workbook {
    let mut w = WorkbookParse::default();
    if !parse(zip, c"xl/workbook.xml", MAX_PART, false, &WB_PARSER, &mut w, error) {
        return null_mut();
    }
    let rels: *mut GHashTable = zip_xml_relationships(zip.cast(), c"xl/workbook.xml".as_ptr());
    let mut ss = SharedStrings::default();
    parse(zip, c"xl/sharedStrings.xml", MAX_PART, true, &SS_PARSER, &mut ss, null_mut());
    let mut styles = Styles::default();
    parse(zip, c"xl/styles.xml", MAX_PART, true, &STYLES_PARSER, &mut styles, null_mut());

    let book = workbook_new(tr_static("Excel workbook"));
    for (i, name) in w.names.iter().enumerate() {
        let name = name_ptr(name);
        let sheet = spreadsheet_sheet_add(book, name.as_ref().map_or(null(), |n| n.as_ptr()));
        if i as u32 >= max_sheets {
            continue;
        }
        let rid = name_ptr(&w.rids[i]);
        let part = rid.as_ref().map_or(null_mut(), |r| glib::g_hash_table_lookup(rels, r.as_ptr().cast())).cast::<c_char>();
        let fallback = cstring(format!("xl/worksheets/sheet{}.xml", i + 1).as_bytes());
        let mut p = SheetParse { b: RowBuilder::new(sheet, max_rows), strings: &ss.strings, styles: &styles, col: 0, kind: None, style: -1, value: Vec::new(), in_value: false, next_col: 0 };
        let part = if part.is_null() { fallback.as_c_str() } else { CStr::from_ptr(part) };
        if parse(zip, part, MAX_PART, true, &SHEET_PARSER, &mut p, null_mut()) {
            p.b.finish();
        }
    }
    glib::g_hash_table_destroy(rels);
    book
}

// ---- ODS ----

struct OdsParse {
    book: *mut Workbook,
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

unsafe extern "C" fn ods_start(_: *mut c_void, name: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, _: *mut *mut c_void) {
    let p = &mut *data.cast::<OdsParse>();
    let name = cstr(name).unwrap_or_default();
    if name == b"table:table" {
        p.table_depth += 1;
        if p.table_depth > 1 {
            return;
        }
        let n = xml_attr(names, values, b"name").map(cstring);
        let sheet = spreadsheet_sheet_add(p.book, n.as_ref().map_or(null(), |n| n.as_ptr()));
        p.in_table = (*(*p.book).sheets).len <= p.max_sheets;
        p.b.sheet = sheet;
        p.b.last_filled_row = -1;
        p.b.row.clear();
        return;
    }
    if !p.in_table || p.table_depth != 1 {
        return;
    }
    match name {
        b"table:table-row" => {
            p.row_repeat = xml_attr(names, values, b"number-rows-repeated").map_or(1, glib::atoi);
            p.col = 0;
        }
        b"table:table-cell" | b"table:covered-table-cell" => {
            p.cell_repeat = xml_attr(names, values, b"number-columns-repeated").map_or(1, glib::atoi);
            p.in_cell = true;
            p.paragraphs = 0;
            p.text.clear();
        }
        b"text:p" if p.in_cell => {
            if p.paragraphs > 0 {
                p.text.push(b' ');
            }
            p.paragraphs += 1;
        }
        b"text:s" if p.in_cell => {
            let n = xml_attr(names, values, b"c").map_or(1, glib::atoi);
            for _ in 0..n {
                p.text.push(b' ');
            }
        }
        b"text:tab" | b"text:line-break" if p.in_cell => p.text.push(b' '),
        _ => {}
    }
}

unsafe extern "C" fn ods_end(_: *mut c_void, name: *const c_char, data: *mut c_void, error: *mut *mut c_void) {
    let p = &mut *data.cast::<OdsParse>();
    let name = cstr(name).unwrap_or_default();
    if name == b"table:table" {
        if p.table_depth == 1 && p.in_table {
            p.b.finish();
            p.in_table = false;
        }
        p.table_depth = p.table_depth.wrapping_sub(1);
        return;
    }
    if !p.in_table || p.table_depth != 1 {
        return;
    }
    match name {
        b"table:table-cell" | b"table:covered-table-cell" => {
            let empty = p.text.is_empty();
            let repeat = if empty { p.cell_repeat.min(MAX_COLS as c_int) } else { p.cell_repeat.min(1000) };
            for _ in 0..repeat {
                if !empty {
                    let text = glib::until_nul(&p.text).to_vec();
                    p.b.set(p.col, text);
                }
                p.col = p.col.wrapping_add(1);
            }
            p.in_cell = false;
        }
        b"table:table-row" => {
            if !p.b.end(p.row_repeat.max(1) as u32) {
                p.b.finish();
                p.in_table = false;
                if (*(*p.book).sheets).len >= p.max_sheets {
                    zip_xml_stop(error);
                }
            }
        }
        _ => {}
    }
}

unsafe extern "C" fn ods_text(_: *mut c_void, text: *const c_char, len: usize, data: *mut c_void, _: *mut *mut c_void) {
    let p = &mut *data.cast::<OdsParse>();
    if p.in_table && p.in_cell {
        p.text.extend_from_slice(text_of(text, len));
    }
}

static ODS_PARSER: GMarkupParser = GMarkupParser { start_element: Some(ods_start), end_element: Some(ods_end), text: Some(ods_text), ..GMarkupParser::NONE };

unsafe fn read_ods(zip: *mut ZipReader, max_sheets: u32, max_rows: u32, error: *mut *mut c_void) -> *mut Workbook {
    let book = workbook_new(tr_static("OpenDocument spreadsheet"));
    let mut p = OdsParse { book, max_sheets, b: RowBuilder::new(null_mut(), max_rows), in_table: false, table_depth: 0, in_cell: false, cell_repeat: 1, col: 0, text: Vec::new(), paragraphs: 0, row_repeat: 1 };
    if !parse(zip, c"content.xml", MAX_PART * 4, false, &ODS_PARSER, &mut p, error) {
        workbook_free(book);
        return null_mut();
    }
    book
}

/// # Safety
/// `path` is a C string; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn spreadsheet_read(path: *const c_char, max_sheets: c_uint, max_rows: c_uint, error: *mut *mut c_void) -> *mut Workbook {
    let zip = zip_reader_open(path, error.cast());
    if zip.is_null() {
        return null_mut();
    }
    let book = if zip_reader_has(zip, c"xl/workbook.xml".as_ptr()) != 0 {
        read_xlsx(zip, max_sheets, max_rows, error)
    } else if zip_reader_has(zip, c"content.xml".as_ptr()) != 0 {
        read_ods(zip, max_sheets, max_rows, error)
    } else {
        g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, tr("not a spreadsheet (no workbook)").as_ptr());
        null_mut()
    };
    zip_reader_free(zip);
    book
}

/// # Safety
/// `doc` is a PreviewDoc, `book` a Workbook.
#[no_mangle]
pub unsafe extern "C" fn spreadsheet_append_sheets(doc: *mut PreviewDoc, book: *const Workbook, shown: c_uint, max_rows: c_uint) {
    let sheets = glib::ptr_array_items::<Sheet>((*book).sheets);
    for (i, &sheet) in sheets.iter().enumerate() {
        let sheet = &*sheet;
        if sheet.loaded == 0 {
            continue;
        }
        if sheets.len() > 1 || i > 0 {
            preview_doc_section(doc, sheet.name);
        } else {
            preview_doc_append_len(doc, c"\n".as_ptr(), 1);
        }
        if (*sheet.rows).len == 0 || sheet.n_cols == 0 {
            preview_doc_note(doc, tr("(empty)").as_ptr());
            continue;
        }
        let table = preview_table_new(sheet.n_cols);
        preview_table_set_row_numbers(table, 1);
        let letters = glib::strv(&(0..sheet.n_cols).map(column_name).collect::<Vec<_>>().iter().map(|l| l.as_slice()).collect::<Vec<_>>());
        preview_table_set_header(table, letters.cast());
        glib::g_strfreev_notify(letters.cast());
        for &cells in glib::ptr_array_items::<*mut c_char>(sheet.rows) {
            preview_table_add_row(table, cells.cast(), sheet.n_cols);
        }
        preview_doc_add_table(doc, table);
        preview_table_free(table);
        if sheet.truncated != 0 {
            preview_doc_note(doc, cstring(&glib::printf_u(&tr("Showing the first %u rows."), &[max_rows])).as_ptr());
        }
    }
    if sheets.len() as u32 > shown {
        preview_doc_note(doc, cstring(&glib::printf_u(&tr("\nThe first %u sheets are shown."), &[shown])).as_ptr());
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
