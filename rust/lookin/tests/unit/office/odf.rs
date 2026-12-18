//! odf: OpenDocument text to HTML.

use crate::support::Suite;
use lookin::office::odf::odf_file_to_html;

pub const SUITE: Suite = Suite {
    name: "odf",
    display: false,
    cases: &[("text", text), ("truncated", truncated), ("not_odf", not_odf)],
    ..Suite::BASE
};

/// The HTML of a file
fn to_html(path: &str, max_text: usize) -> Result<String, glib::Error> {
    odf_file_to_html(path.as_bytes(), max_text).map(|h| String::from_utf8(h).unwrap())
}

fn text() {
    let html = to_html("tests/fixtures/preview/report.odt", 100000).unwrap();
    assert!(html.contains("<title>Q3 report</title><meta name=\"author\" content=\"Ada Lovelace\">"));
    assert!(html.contains("<h1>Quarterly report</h1>")); // Title style
    assert!(html.contains("<h1>Summary</h1>"));
    assert!(html.contains("Sales grew <i>steadily</i> and the <b><u>new office</u></b> opened.</p>"));
    assert!(!html.contains("hidden footnote"));
    assert!(html.contains("<ol>\n<li>Hire two people </li>"));
    assert!(html.contains("<a href=\"https://example.org\">version 2</a>"));
    assert!(html.contains("<th>Quarter"));
    assert!(html.contains("<td>"));
    assert!(html.contains("<img src=\"data:image/png;base64,"));
    assert!(html.contains("Line one<br>line two"));
}

fn truncated() {
    let html = to_html("tests/fixtures/preview/report.odt", 20).unwrap();
    assert!(html.contains("Document truncated"));
    assert!(!html.contains("version 2"));
}

fn not_odf() {
    assert!(to_html("tests/fixtures/preview/sample.zip", 100).is_err());
}
