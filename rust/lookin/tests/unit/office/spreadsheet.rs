//! spreadsheet: .xlsx and .ods reading, number formats.

use crate::support::garray::{ptr_item, ptr_len};
use crate::support::{borrowed, cstr, owned, Suite};
use glib::ffi::{g_error_free, GError, GPtrArray};
use lookin::office::spreadsheet::{
    spreadsheet_column_index, spreadsheet_column_name, spreadsheet_format_number, spreadsheet_read, workbook_free, Workbook as RWorkbook,
};
use std::ffi::{c_char, c_uint, c_void};

pub const SUITE: Suite = Suite {
    name: "spreadsheet",
    display: false,
    cases: &[
        ("columns", columns),
        ("formats", formats),
        ("formats_comma_locale", formats_comma_locale),
        ("xlsx", xlsx),
        ("ods", ods),
        ("not_a_spreadsheet", not_a_spreadsheet),
    ],
    ..Suite::BASE
};

/// Sheet of src/office/spreadsheet.h (its Rust fields are crate-private)
#[repr(C)]
struct Sheet {
    name: *mut c_char,
    rows: *mut GPtrArray, // GStrv of n_cols cells
    n_cols: c_uint,
    truncated: i32,
    loaded: i32,
}

/// Workbook of src/office/spreadsheet.h
#[repr(C)]
struct WorkbookC {
    format: *const c_char,
    sheets: *mut GPtrArray, // Sheet*
}

/// A workbook read, freed with it
struct Book(*mut RWorkbook);

impl Drop for Book {
    fn drop(&mut self) {
        // SAFETY: a workbook of spreadsheet_read(), freed once
        unsafe { workbook_free(self.0) };
    }
}

impl Book {
    fn get(&self) -> &WorkbookC {
        assert!(!self.0.is_null());
        // SAFETY: a live Workbook, laid out as WorkbookC
        unsafe { &*(self.0 as *const WorkbookC) }
    }
    fn n_sheets(&self) -> usize {
        // SAFETY: a live array
        unsafe { ptr_len(self.get().sheets) }
    }
    fn sheet(&self, i: usize) -> &Sheet {
        // SAFETY: a live array of Sheet
        unsafe { ptr_item(self.get().sheets, i) }
    }
}

impl Sheet {
    fn n_rows(&self) -> usize {
        // SAFETY: a live array
        unsafe { ptr_len(self.rows) }
    }
}

fn cell(s: &Sheet, row: usize, col: usize) -> Option<&str> {
    assert!(row < s.n_rows());
    // SAFETY: a live array of GStrv of n_cols cells
    unsafe {
        let cells = *(*s.rows).pdata.add(row) as *const *const c_char;
        borrowed(*cells.add(col))
    }
}

fn read(path: &str, max_sheets: u32, max_rows: u32, error: Option<&mut *mut GError>) -> Book {
    let p = cstr(path);
    let e = error.map_or(std::ptr::null_mut(), |e| e as *mut *mut GError as *mut *mut c_void);
    // SAFETY: a C string; e NULL or a GError* to fill
    Book(unsafe { spreadsheet_read(p.as_ptr(), max_sheets, max_rows, e) })
}

fn column_name(i: u32) -> Option<String> {
    // SAFETY: a string handed over
    unsafe { owned(spreadsheet_column_name(i)) }
}

fn column_index(r: &str) -> i32 {
    let c = cstr(r);
    // SAFETY: a C string
    unsafe { spreadsheet_column_index(c.as_ptr()) }
}

fn columns() {
    assert_eq!(column_name(0).as_deref(), Some("A"));
    assert_eq!(column_name(25).as_deref(), Some("Z"));
    assert_eq!(column_name(26).as_deref(), Some("AA"));
    assert_eq!(column_name(77).as_deref(), Some("BZ"));
    assert_eq!(column_index("C12"), 2);
    assert_eq!(column_index("AA1"), 26);
    assert_eq!(column_index("1"), -1);
}

fn check_format(v: f64, id: u32, code: Option<&str>, expected: &str) {
    let c = code.map(cstr);
    // SAFETY: NULL or a C string; the result handed over
    let s = unsafe { owned(spreadsheet_format_number(v, id, c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()))) };
    assert_eq!(s.as_deref(), Some(expected));
}

fn formats() {
    check_format(42.0, 0, None, "42");
    check_format(0.1 + 0.2, 0, None, "0.3");
    check_format(1234.5, 4, None, "1,234.50");
    check_format(0.625, 10, None, "62.50%");
    check_format(0.5, 9, None, "50%");
    check_format(46324.0, 14, None, "2026-10-29");
    check_format(46324.4375, 22, None, "2026-10-29 10:30");
    check_format(0.4375, 20, None, "10:30");
    check_format(46324.0, 164, Some("yyyy\\-mm\\-dd"), "2026-10-29");
    check_format(46324.5, 165, Some("dd/mm/yyyy hh:mm"), "2026-10-29 12:00");
    check_format(12500.0, 165, Some("\"$\"#,##0.00"), "$12,500.00");
    check_format(-3.456, 166, Some("0.0"), "-3.5");
    check_format(1500.0, 167, Some("#,##0 \"€\";[Red]-#,##0 \"€\""), "1,500 €");
}

/// A locale with a decimal comma (French, German...) does not change the cells
fn formats_comma_locale() {
    // SAFETY: setlocale on the suite's only thread; the saved name copied first
    unsafe {
        let saved = std::ffi::CStr::from_ptr(libc::setlocale(libc::LC_NUMERIC, std::ptr::null())).to_owned();
        let mut set = false;
        for l in [c"fr_FR.UTF-8", c"fr_FR.utf8", c"de_DE.UTF-8", c"de_DE.utf8"] {
            if set {
                break;
            }
            set = !libc::setlocale(libc::LC_NUMERIC, l.as_ptr()).is_null();
        }
        if !set {
            crate::support::skip("no locale with a decimal comma");
            return;
        }
        check_format(1234.5, 4, None, "1,234.50");
        check_format(0.625, 10, None, "62.50%");
        check_format(0.1 + 0.2, 0, None, "0.3");
        check_format(-3.456, 166, Some("0.0"), "-3.5");
        check_format(12345.0, 11, None, "1.23E+04");
        libc::setlocale(libc::LC_NUMERIC, saved.as_ptr());
    }
}

fn s<'a>(p: *const c_char) -> Option<&'a str> {
    // SAFETY: a string of a live workbook
    unsafe { borrowed(p) }
}

fn xlsx() {
    let mut error: *mut GError = std::ptr::null_mut();
    let book = read("tests/fixtures/preview/budget.xlsx", 3, 100, Some(&mut error));
    assert!(error.is_null());
    assert_eq!(s(book.get().format), Some("Excel workbook"));
    assert_eq!(book.n_sheets(), 2);
    let sh = book.sheet(0);
    assert_eq!(s(sh.name), Some("Budget 2026"));
    assert!(sh.loaded != 0);
    assert_eq!(sh.n_cols, 4);
    assert_eq!(sh.n_rows(), 5); // row 4 is empty, kept
    assert_eq!(cell(sh, 0, 0), Some("Item"));
    assert_eq!(cell(sh, 1, 0), Some("Office rent")); // rich text runs joined
    assert_eq!(cell(sh, 1, 1), Some("$12,500.00"));
    assert_eq!(cell(sh, 1, 2), Some("2026-11-01"));
    assert_eq!(cell(sh, 1, 3), Some("62.50%"));
    assert_eq!(cell(sh, 3, 0), Some(""));
    assert_eq!(cell(sh, 4, 1), Some("$20,000.50")); // formula result
    let notes = book.sheet(1);
    assert_eq!(cell(notes, 0, 0), Some("Approved"));
    assert_eq!(cell(notes, 0, 1), Some("TRUE"));
    assert_eq!(cell(notes, 0, 2), Some(""));
    assert_eq!(cell(notes, 0, 3), Some("3.141592654"));
    // Row limit and sheet limit
    let first = read("tests/fixtures/preview/budget.xlsx", 1, 2, None);
    let f = first.sheet(0);
    assert_eq!(f.n_rows(), 2);
    assert!(f.truncated != 0);
    assert!(first.sheet(1).loaded == 0);
}

fn ods() {
    let mut error: *mut GError = std::ptr::null_mut();
    let book = read("tests/fixtures/preview/stock.ods", 3, 100, Some(&mut error));
    assert!(error.is_null());
    assert_eq!(s(book.get().format), Some("OpenDocument spreadsheet"));
    assert_eq!(book.n_sheets(), 2);
    let sh = book.sheet(0);
    assert_eq!(s(sh.name), Some("Inventory"));
    assert_eq!(sh.n_cols, 3);
    assert_eq!(sh.n_rows(), 4); // repeated row twice, trailing empties dropped
    assert_eq!(cell(sh, 1, 0), Some("Bolt M6"));
    assert_eq!(cell(sh, 1, 2), Some("0,15 €"));
    assert_eq!(cell(sh, 3, 0), Some("Nut"));
    let empty = book.sheet(1);
    assert_eq!(empty.n_rows(), 0);
}

fn not_a_spreadsheet() {
    let mut error: *mut GError = std::ptr::null_mut();
    let book = read("tests/fixtures/preview/sample.zip", 1, 10, Some(&mut error));
    assert!(book.0.is_null());
    assert!(!error.is_null());
    // SAFETY: the error set
    unsafe { g_error_free(error) };
}
