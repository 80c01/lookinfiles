//! rtf: RTF to HTML.

use crate::support::{owned, Suite};
use glib::ffi::{g_error_free, GError};
use lookin::office::rtf::rtf_to_html;
use std::ffi::c_void;

pub const SUITE: Suite = Suite {
    name: "rtf",
    display: false,
    cases: &[("fixture", fixture), ("escapes_and_limits", escapes_and_limits)],
    ..Suite::BASE
};

/// The HTML of the first len bytes of rtf (None on an error), the error if
/// asked for
fn to_html(rtf: &[u8], len: usize, max_text: usize, error: Option<&mut *mut GError>) -> Option<String> {
    assert!(len <= rtf.len());
    let e = error.map_or(std::ptr::null_mut(), |e| e as *mut *mut GError as *mut *mut c_void);
    // SAFETY: rtf holds len bytes; e is NULL or a GError* to fill
    unsafe { owned(rtf_to_html(rtf.as_ptr().cast(), len, max_text, e)) }
}

fn fixture() {
    let text = std::fs::read("tests/fixtures/preview/notes.rtf").unwrap();
    let mut error: *mut GError = std::ptr::null_mut();
    let html = to_html(&text, text.len(), 100000, Some(&mut error));
    assert!(error.is_null());
    let html = html.unwrap();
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
    let html = to_html(rtf, rtf.len(), 1000, None).unwrap();
    assert!(html.contains("<p>a{b}c\\d\u{a0}e<b>bold</b>f</p>"));
    let cut = to_html(b"{\\rtf1 0123456789 0123456789\\par more\\par}", 41, 5, None).unwrap();
    assert!(cut.contains("Document truncated"));
    assert!(!cut.contains("more"));
    let mut error: *mut GError = std::ptr::null_mut();
    assert!(to_html(b"hello", 5, 100, Some(&mut error)).is_none());
    assert!(!error.is_null());
    // SAFETY: the error set
    unsafe { g_error_free(error) };
}
