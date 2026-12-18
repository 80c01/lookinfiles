//! csv: separator sniffing, RFC 4180 parsing, header.

use crate::support::utf8::utf8;
use crate::support::Suite;
use lookin::formats::csv::{csv_has_header, csv_parse, csv_separator_name, csv_sniff_separator, CsvData};

pub const SUITE: Suite = Suite {
    name: "csv",
    display: false,
    cases: &[
        ("sniff", sniff),
        ("parse_quotes", parse_quotes),
        ("parse_edges", parse_edges),
        ("max_rows", max_rows),
        ("header", header),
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
