//! spreadsheet: .xlsx and .ods reading, number formats.

use crate::support::utf8::utf8;
use crate::support::Suite;
use lookin::office::spreadsheet::{spreadsheet_column_index, spreadsheet_column_name, spreadsheet_format_number, spreadsheet_read, Sheet, SheetRequest, Workbook};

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

fn cell(s: &Sheet, row: usize, col: usize) -> Option<&str> {
    // (missing at the end of a row: empty)
    utf8(s.rows[row].get(col).map_or(&[][..], |c| c))
}

fn read(path: &str, sheet: Option<u32>, max_rows: u32) -> Result<Workbook, glib::Error> {
    spreadsheet_read(path.as_bytes(), &SheetRequest { sheet, max_rows, ..SheetRequest::default() })
}

fn column_name(i: u32) -> Option<String> {
    String::from_utf8(spreadsheet_column_name(i)).ok()
}

fn column_index(r: &str) -> i32 {
    spreadsheet_column_index(r.as_bytes())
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
    let s = spreadsheet_format_number(v, id, code.map(str::as_bytes));
    assert_eq!(utf8(&s), Some(expected));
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

fn xlsx() {
    let book = read("tests/fixtures/preview/budget.xlsx", None, 100).unwrap();
    assert_eq!(utf8(&book.format), Some("Excel workbook"));
    assert_eq!(book.sheets.len(), 2);
    let sh = &book.sheets[0];
    assert_eq!(utf8(&sh.name), Some("Budget 2026"));
    assert!(sh.loaded);
    assert_eq!(sh.n_cols, 4);
    assert_eq!(sh.rows.len(), 5); // row 4 is empty, kept
    assert_eq!(cell(sh, 0, 0), Some("Item"));
    assert_eq!(cell(sh, 1, 0), Some("Office rent")); // rich text runs joined
    assert_eq!(cell(sh, 1, 1), Some("$12,500.00"));
    assert_eq!(cell(sh, 1, 2), Some("2026-11-01"));
    assert_eq!(cell(sh, 1, 3), Some("62.50%"));
    assert_eq!(cell(sh, 3, 0), Some(""));
    assert_eq!(cell(sh, 4, 1), Some("$20,000.50")); // formula result
    let notes = &book.sheets[1];
    assert_eq!(cell(notes, 0, 0), Some("Approved"));
    assert_eq!(cell(notes, 0, 1), Some("TRUE"));
    assert_eq!(cell(notes, 0, 2), Some(""));
    assert_eq!(cell(notes, 0, 3), Some("3.141592654"));
    // Row limit and sheet limit
    let first = read("tests/fixtures/preview/budget.xlsx", Some(0), 2).unwrap();
    let f = &first.sheets[0];
    assert_eq!(f.rows.len(), 2);
    assert!(f.truncated);
    assert!(!first.sheets[1].loaded);
}

fn ods() {
    let book = read("tests/fixtures/preview/stock.ods", None, 100).unwrap();
    assert_eq!(utf8(&book.format), Some("OpenDocument spreadsheet"));
    assert_eq!(book.sheets.len(), 2);
    let sh = &book.sheets[0];
    assert_eq!(utf8(&sh.name), Some("Inventory"));
    assert_eq!(sh.n_cols, 3);
    assert_eq!(sh.rows.len(), 4); // repeated row twice, trailing empties dropped
    assert_eq!(cell(sh, 1, 0), Some("Bolt M6"));
    assert_eq!(cell(sh, 1, 2), Some("0,15 €"));
    assert_eq!(cell(sh, 3, 0), Some("Nut"));
    let empty = &book.sheets[1];
    assert_eq!(empty.rows.len(), 0);
}

fn not_a_spreadsheet() {
    assert!(read("tests/fixtures/preview/sample.zip", None, 10).is_err());
}
