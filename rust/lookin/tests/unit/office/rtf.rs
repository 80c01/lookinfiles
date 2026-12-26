//! rtf: RTF to HTML.

use crate::support::Suite;
use lookin::core::parse_error::ParseError;
use lookin::office::rtf::rtf_to_html;

pub const SUITE: Suite = Suite {
    name: "rtf",
    display: false,
    cases: &[("fixture", fixture), ("escapes_and_limits", escapes_and_limits)],
    ..Suite::BASE
};

/// The HTML of rtf, or the error
fn to_html(rtf: &[u8], max_text: usize) -> Result<String, ParseError> {
    rtf_to_html(rtf, max_text).map(|h| String::from_utf8(h).unwrap())
}

fn fixture() {
    let text = std::fs::read("tests/fixtures/preview/notes.rtf").unwrap();
    let html = to_html(&text, 100000).unwrap();
    assert!(html.contains("<title>Meeting notes</title><meta name=\"author\" content=\"Ada Lovelace\">"));
    assert!(html.contains("<p><b>Meeting notes</b></p>"));
    assert!(html.contains("Discussed the <i>new</i> preview, the <u>budget</u> and <s>old</s> items.</p>"));
    assert!(html.contains("Café crème — “quoted”<br>next line</p>"));
    assert!(html.contains(
        "<table>\n<tr><td>Item</td><td>Cost</td></tr>\n<tr><td>Laptop</td><td>1200</td></tr>\n</table>\n<p>After the table.</p>"
    ));
    assert!(html.contains("<img src=\"data:image/png;base64,iVBORw0KGgo"));
    assert!(!html.contains("Helvetica"));
    assert!(!html.contains("Hidden Corp"));
    assert!(!html.contains("footnote is hidden"));
    assert!(!html.contains("Riched20"));
}

fn escapes_and_limits() {
    let rtf = b"{\\rtf1 a\\{b\\}c\\\\d\\~e{\\b bold}f\\par}";
    let html = to_html(rtf, 1000).unwrap();
    assert!(html.contains("<p>a{b}c\\d\u{a0}e<b>bold</b>f</p>"));
    let cut = to_html(&b"{\\rtf1 0123456789 0123456789\\par more\\par}"[..41], 5).unwrap();
    assert!(cut.contains("Document truncated"));
    assert!(!cut.contains("more"));
    assert!(!to_html(b"hello", 100).unwrap_err().message().is_empty());
}
