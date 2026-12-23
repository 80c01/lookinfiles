//! csv: separator sniffing, RFC 4180 parsing, header.

use crate::support::utf8::utf8;
use crate::support::Suite;
use lookin::formats::csv::{csv_has_header, csv_number, csv_parse, csv_select, csv_separator_name, csv_sniff_separator, CsvData, CsvSelection};
use lookin::preview::preview_doc::{TableSort, TableView};

pub const SUITE: Suite = Suite {
    name: "csv",
    display: false,
    cases: &[
        ("sniff", sniff),
        ("parse_quotes", parse_quotes),
        ("parse_edges", parse_edges),
        ("max_rows", max_rows),
        ("header", header),
        ("number", number),
        ("select_sort", select_sort),
        ("select_filter", select_filter),
        ("select_limits", select_limits),
    ],
    ..Suite::BASE
};

/// Parsed data
struct Data(CsvData);

impl Data {
    fn get(&self) -> &CsvData {
        &self.0
    }
    fn rows_len(&self) -> u32 {
        self.0.rows.len() as u32
    }
    fn cell(&self, r: usize, c: usize) -> Option<&str> {
        assert!(r < self.rows_len() as usize);
        self.0.rows[r].get(c).and_then(|v| utf8(v))
    }
    fn has_header(&self) -> bool {
        csv_has_header(&self.0)
    }
}

fn parse_len(text: &[u8], sep: u8, max: u32) -> Data {
    Data(csv_parse(text, sep, max))
}

#[allow(non_snake_case)]
fn PARSE(text: &str, sep: u8, max: u32) -> Data {
    parse_len(text.as_bytes(), sep, max)
}

fn sniff_of(text: &str, name: &str) -> u8 {
    csv_sniff_separator(text.as_bytes(), Some(name.as_bytes()))
}

fn sniff() {
    let comma = "a,b,c\n1,2,3\n4,5,6\n";
    assert_eq!(sniff_of(comma, "x.csv"), b',');
    let semi = "name;price\n\"a,b\";1,5\nc;2,0\n";
    assert_eq!(sniff_of(semi, "x.csv"), b';');
    let tabs = "a\tb\n1\t2\n";
    assert_eq!(sniff_of(tabs, "x.csv"), b'\t');
    assert_eq!(sniff_of(comma, "x.tsv"), b'\t');
    assert_eq!(sniff_of("one\ntwo\n", "x.csv"), b',');
    let pipes = "a|b|c\n1|2|3";
    assert_eq!(sniff_of(pipes, "data.txt"), b'|');
}

fn parse_quotes() {
    let d = PARSE("a,\"b,c\",\"say \"\"hi\"\"\"\r\n1,\"two\nlines\",3\n", b',', 10);
    assert_eq!(d.get().n_rows, 2);
    assert_eq!(d.get().n_cols, 3);
    assert_eq!(d.cell(0, 1), Some("b,c"));
    assert_eq!(d.cell(0, 2), Some("say \"hi\""));
    assert_eq!(d.cell(1, 1), Some("two\nlines"));
    assert_eq!(d.cell(1, 3), None);
}

fn parse_edges() {
    // BOM, empty cells, blank lines skipped, last line without a newline
    let d = parse_len(b"\xEF\xBB\xBFx,,z\n\n1,2\n3", b',', 10);
    assert_eq!(d.get().n_rows, 3);
    assert_eq!(d.cell(0, 0), Some("x"));
    assert_eq!(d.cell(0, 1), Some(""));
    assert_eq!(d.cell(2, 0), Some("3"));
    // Unterminated quote: the rest is one cell
    let q = PARSE("a,\"open\nmore", b',', 10);
    assert_eq!(q.get().n_rows, 1);
    let empty = PARSE("", b',', 10);
    assert_eq!(empty.get().n_rows, 0);
}

fn max_rows() {
    let text: String = (0..100).map(|i| format!("{i},x\n")).collect();
    let d = PARSE(&text, b',', 5);
    assert_eq!(d.rows_len(), 5);
    assert_eq!(d.get().n_rows, 100);
}

fn header() {
    assert!(PARSE("name,qty\napple,3\n", b',', 10).has_header());
    assert!(!PARSE("1,2\n3,4\n", b',', 10).has_header());
    assert!(PARSE("first,last\nAda,Lovelace\n", b',', 10).has_header());
    assert!(!PARSE("x,x\ny,z\n", b',', 10).has_header());
    assert!(!PARSE("a,b\n", b',', 10).has_header());
    assert_eq!(utf8(csv_separator_name(b'\t')), Some("tab"));
}

fn number() {
    let n = |cell: &str, sep| csv_number(cell.as_bytes(), sep);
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

fn select(text: &str, header: bool, sort: Option<(u32, bool)>, filter: &str, max: u32) -> CsvSelection {
    let sort = sort.map(|(column, descending)| TableSort { column, descending });
    let view = TableView { sort, filter: filter.to_string() };
    csv_select(text.as_bytes(), b',', header, &view, max, &|| false).expect("not cancelled")
}

fn numbers(s: &CsvSelection) -> Vec<u32> {
    s.rows.iter().map(|r| r.0).collect()
}

const PEOPLE: &str = "name,qty\nbob,10\nZoe,9\nalice,\n\n\"Dupont, J\",n/a\neve,9\n";

fn select_sort() {
    // Numbers as numbers, equal ones in file order, then texts, then empty
    assert_eq!(numbers(&select(PEOPLE, true, Some((1, false)), "", 99)), [2, 5, 1, 4, 3]);
    // Descending: empty cells still last, equal rows still in file order
    assert_eq!(numbers(&select(PEOPLE, true, Some((1, true)), "", 99)), [4, 1, 2, 5, 3]);
    // Texts whatever their case
    assert_eq!(numbers(&select(PEOPLE, true, Some((0, false)), "", 99)), [3, 1, 4, 5, 2]);
    // No header: the first row is one of them
    assert_eq!(numbers(&select("3\n1\n2\n", false, Some((0, false)), "", 99)), [2, 3, 1]);
    // A column that a row does not have
    assert_eq!(numbers(&select("a\n1,5\n2\n3,4\n", true, Some((1, false)), "", 99)), [3, 1, 2]);
}

fn select_filter() {
    let s = select(PEOPLE, true, None, " DUPONT ", 99);
    assert_eq!((numbers(&s), s.matched), (vec![4], 1));
    assert_eq!(s.rows[0].1, [b"Dupont, J".to_vec(), b"n/a".to_vec()]);
    // Never the header
    assert_eq!(select(PEOPLE, true, None, "name", 99).matched, 0);
    // Not across two cells
    assert_eq!(select(PEOPLE, true, None, "bob10", 99).matched, 0);
    assert_eq!(numbers(&select("n\nÉté\nhiver\n", true, None, "été", 99)), [1]);
}

fn select_limits() {
    let text: String = (0..5000).map(|i| format!("{i},\"a\nb\"\r\n")).collect();
    let s = select(&text, false, Some((0, true)), "", 3);
    assert_eq!((numbers(&s), s.matched), (vec![5000, 4999, 4998], 5000));
    assert_eq!(s.rows[0].1, [b"4999".to_vec(), b"a\nb".to_vec()]);
    let view = TableView { sort: None, filter: "1".to_string() };
    assert!(csv_select(text.as_bytes(), b',', false, &view, 3, &|| true).is_none());
    // The byte order mark is no part of a cell
    assert_eq!(select("\u{feff}b\na\n", false, None, "b", 9).rows[0].1, [b"b".to_vec()]);
}
