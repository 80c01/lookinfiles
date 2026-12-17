//! odf: OpenDocument text to HTML.

use crate::support::{owned, Suite};
use glib::ffi::{g_error_free, GError};
use lookin::office::odf::odf_file_to_html;
use std::ffi::c_void;

pub const SUITE: Suite = Suite {
    name: "odf",
    display: false,
    cases: &[("text", text), ("truncated", truncated), ("not_odf", not_odf)],
    ..Suite::BASE
};

/// The HTML of a file (None on an error), the error if asked for
fn to_html(path: &std::ffi::CStr, max_text: usize, error: Option<&mut *mut GError>) -> Option<String> {
    let e = error.map_or(std::ptr::null_mut(), |e| e as *mut *mut GError as *mut *mut c_void);
    // SAFETY: a C string; e is NULL or a GError* to fill
    unsafe { owned(odf_file_to_html(path.as_ptr(), max_text, e)) }
}

fn text() {
    let mut error: *mut GError = std::ptr::null_mut();
    let html = to_html(c"tests/fixtures/preview/report.odt", 100000, Some(&mut error));
    assert!(error.is_null());
    let html = html.unwrap();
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
    let html = to_html(c"tests/fixtures/preview/report.odt", 20, None).unwrap();
    assert!(html.contains("Document truncated"));
    assert!(!html.contains("version 2"));
}

fn not_odf() {
    let mut error: *mut GError = std::ptr::null_mut();
    assert!(to_html(c"tests/fixtures/preview/sample.zip", 100, Some(&mut error)).is_none());
    assert!(!error.is_null());
    // SAFETY: the error set
    unsafe { g_error_free(error) };
}
