//! table_order: the numbers of the cells, the order and filter of rows, the
//! row that names the columns.

use crate::support::Suite;
use lookin::formats::table_order::{cell_number, first_row_is_header, RowOrder};
use lookin::preview::preview_doc::{TableSort, TableView};

pub const SUITE: Suite = Suite {
    name: "table_order",
    display: false,
    cases: &[("number", number), ("order", order), ("header", header)],
    ..Suite::BASE
};

fn number() {
    let n = |cell: &str, sep| cell_number(cell.as_bytes(), sep);
    assert_eq!(n("-1,234.5", b','), Some(-1234.5));
    assert_eq!(n("€12", b','), Some(12.0));
    assert_eq!(n("45 %", b','), Some(45.0));
    assert_eq!(n("3e2", b','), Some(300.0));
    assert_eq!(n("1,234,567", b';'), Some(1234567.0));
    // One comma: digit group or decimal mark
    assert_eq!(n("1,250", b','), Some(1250.0));
    assert_eq!(n("1,250", b';'), Some(1.25));
    assert_eq!(n("3,14", b'\t'), Some(3.14));
    assert_eq!(n("1 250,50", b';'), Some(1250.5));
    assert_eq!(n("2026-09-14", b','), None);
    assert_eq!(n("", b','), None);
}

fn row(cells: &[&str]) -> Vec<Vec<u8>> {
    cells.iter().map(|c| c.as_bytes().to_vec()).collect()
}

fn order() {
    let view = TableView { sheet: None, sorts: [(2, TableSort { column: 1, descending: true })].into(), filter: "É".to_string() };
    let o = RowOrder::new(&view, 2, b',');
    assert!(o.key(&row(&["e", "1"]), None).is_none());
    // The value of the file wins over the text shown
    let mut rows = Vec::new();
    for (i, (cells, value)) in [(["é", "0,15 €"], Some(0.15)), (["é", "9 €"], Some(9.0)), (["é", ""], None), (["é", "n/a"], None), (["É", "3"], None)]
        .iter()
        .enumerate()
    {
        rows.push((o.key(&row(cells), *value).expect("kept"), i));
    }
    o.sort(&mut rows);
    assert_eq!(rows.iter().map(|r| r.1).collect::<Vec<_>>(), [3, 1, 4, 0, 2]);
}

fn header() {
    assert!(first_row_is_header(&[row(&["name", "qty"]), row(&["a", "1"])]));
    assert!(!first_row_is_header(&[row(&["name", ""]), row(&["a", "1"])]));
    assert!(!first_row_is_header(&[row(&["name", "qty"])]));
    assert!(!first_row_is_header(&[]));
}
