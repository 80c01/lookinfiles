//! table_order: the numbers of the cells, the order and filter of rows, the
//! row that names the columns.

use crate::support::Suite;
use lookin::formats::table_order::{cell_number, first_row_is_header, shown_rows, FirstRows, RowOrder};
use lookin::preview::preview_doc::{TableSort, TableView};

pub const SUITE: Suite = Suite {
    name: "table_order",
    display: false,
    cases: &[("number", number), ("order", order), ("header", header), ("first_rows", first_rows)],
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
    assert_eq!(n("3,25", b'\t'), Some(3.25));
    assert_eq!(n("1 250,50", b';'), Some(1250.5));
    assert_eq!(n("2026-09-14", b','), None);
    assert_eq!(n("", b','), None);
}

fn row(cells: &[&str]) -> Vec<Vec<u8>> {
    cells.iter().map(|c| c.as_bytes().to_vec()).collect()
}

fn order() {
    let view = TableView {
        sheet: None,
        sorts: [(2, TableSort { column: 1, descending: true })].into(),
        filter: "É".to_string(),
    };
    let o = RowOrder::new(&view, 2, b',');
    assert!(o.key(&row(&["e", "1"]), None).is_none());
    // The value of the file wins over the text shown
    let mut rows = Vec::new();
    for (i, (cells, value)) in [
        (["é", "0,15 €"], Some(0.15)),
        (["é", "9 €"], Some(9.0)),
        (["é", ""], None),
        (["é", "n/a"], None),
        (["É", "3"], None),
    ]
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

/// The same rows as a sort of all of them, equal ones as they came
fn first_rows() {
    let values: Vec<u32> = (0..500u32).map(|i| i * 7919 % 83).collect();
    for sort in [None, Some(false), Some(true)] {
        let sorts = sort.map(|descending| (0, TableSort { column: 0, descending })).into_iter().collect();
        let order = RowOrder::new(&TableView { sorts, ..TableView::default() }, 0, b',');
        let mut all: Vec<_> = values
            .iter()
            .enumerate()
            .map(|(i, v)| (order.key(&row(&[&v.to_string()]), None).expect("kept"), i))
            .collect();
        order.sort(&mut all);
        for limit in [1, 3, 40, 249, 250, 600] {
            let mut first = FirstRows::new(&order, limit);
            for (i, v) in values.iter().enumerate() {
                first.add(order.key(&row(&[&v.to_string()]), None).expect("kept"), || i);
            }
            assert_eq!(first.seen, 500);
            assert_eq!(first.finish(), all.iter().take(limit).map(|r| r.1).collect::<Vec<_>>(), "{sort:?} {limit}");
        }
    }
    assert_eq!([1, 10, 20, 5000].map(shown_rows), [1000, 1000, 500, 50]);
}
