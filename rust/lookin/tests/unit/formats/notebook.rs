//! notebook: Jupyter notebooks to Markdown.

use crate::support::{borrowed, owned, Suite};
use glib::ffi::{g_error_free, GError};
use lookin::formats::notebook::{notebook_info_clear, notebook_strip_ansi, notebook_to_markdown, NotebookInfo};
use std::ffi::c_void;

pub const SUITE: Suite = Suite {
    name: "notebook",
    display: false,
    cases: &[
        ("fixture", fixture),
        ("long_output_and_errors", long_output_and_errors),
        ("html_outputs", html_outputs),
        ("attachments", attachments),
    ],
    ..Suite::BASE
};

fn to_markdown(text: &[u8], info: Option<&mut NotebookInfo>, error: Option<&mut *mut GError>) -> Option<String> {
    let i = info.map_or(std::ptr::null_mut(), |i| i as *mut NotebookInfo);
    let e = error.map_or(std::ptr::null_mut(), |e| e as *mut *mut GError as *mut *mut c_void);
    // SAFETY: text holds len bytes; i NULL or an info, e NULL or a GError* to fill
    unsafe { owned(notebook_to_markdown(text.as_ptr().cast(), text.len(), i, e)) }
}

fn fixture() {
    let text = std::fs::read("tests/fixtures/preview/analysis.ipynb").unwrap();
    let mut info = NotebookInfo { n_cells: 0, n_code: 0, language: std::ptr::null_mut(), kernel: std::ptr::null_mut() };
    let mut error: *mut GError = std::ptr::null_mut();
    let md = to_markdown(&text, Some(&mut info), Some(&mut error));
    assert!(error.is_null());
    assert_eq!(info.n_cells, 5);
    assert_eq!(info.n_code, 4);
    // SAFETY: strings the info keeps
    unsafe {
        assert_eq!(borrowed(info.language), Some("python"));
        assert_eq!(borrowed(info.kernel), Some("Python 3"));
    }
    let md = md.unwrap();
    assert!(md.starts_with("# Sales analysis\n\nMonthly totals, **by region**:\n- north\n- south\n\n"));
    assert!(md.contains("*In [1]:*\n\n```python\nimport math\ntotal = sum([12, 30, 8])\nprint(\"total:\", total)\n```\n\n"));
    assert!(md.contains("```\ntotal: 50\n```\n\n"));
    assert!(md.contains("*Out [2]:*\n\n```\n7.0710678118654755\n```"));
    // The image data is one line (Jupyter's line breaks removed)
    let img = md.find("![output](data:image/png;base64,").expect("an image");
    let close = img + md[img..].find(')').unwrap();
    assert!(!md[img..close].contains('\n'));
    // ANSI colours removed from tracebacks
    assert!(md.contains("ZeroDivisionError: division by zero"));
    assert!(!md.contains('\x1b'));
    // SAFETY: the info filled above
    unsafe { notebook_info_clear(&mut info) };
}

fn long_output_and_errors() {
    let mut nb = String::from(
        "{\"cells\": [{\"cell_type\": \"code\", \"source\": \"x\", \"outputs\": \
         [{\"output_type\": \"stream\", \"name\": \"stderr\", \"text\": \"",
    );
    for i in 0..100 {
        nb.push_str(&format!("line {i}\\n"));
    }
    nb.push_str("\"}]}]}");
    let md = to_markdown(nb.as_bytes(), None, None).unwrap();
    assert!(md.contains("*stderr*"));
    assert!(md.contains("line 59\n… (41 more lines)\n"));
    assert!(!md.contains("line 60"));
    let mut error: *mut GError = std::ptr::null_mut();
    assert!(to_markdown(b"{\"a\": 1}", None, Some(&mut error)).is_none());
    assert!(!error.is_null());
    // SAFETY: the error set
    unsafe { g_error_free(error) };
    // A formula output is display math for the Markdown renderer; other LaTeX is not
    let sympy = "{\"cells\": [{\"cell_type\": \"code\", \"source\": \"x\", \"outputs\": [\
                 {\"output_type\": \"display_data\", \"data\": {\"text/latex\": \"$\\\\displaystyle x^{2}$\", \
                 \"text/plain\": \"x**2\"}}, \
                 {\"output_type\": \"display_data\", \"data\": {\"text/latex\": \"\\\\begin{tabular}\", \
                 \"text/plain\": \"table\"}}]}]}";
    let md = to_markdown(sympy.as_bytes(), None, None).unwrap();
    assert!(md.contains("$$\\displaystyle x^{2}$$\n"));
    assert!(md.contains("table"));
    assert!(!md.contains("tabular"));
    // SAFETY: a C string; the result handed over
    let s = unsafe { owned(notebook_strip_ansi(c"\x1b[1;31mred\x1b[0m text".as_ptr())) };
    assert_eq!(s.as_deref(), Some("red text"));
}

/// A DataFrame (HTML with its plain text) as a Markdown table; scripted
/// HTML (Plotly) as its plain text
fn html_outputs() {
    let nb = "{\"nbformat\": 4, \"cells\": [{\"cell_type\": \"code\", \"execution_count\": 1, \"source\": \"df\", \
              \"outputs\": [{\"output_type\": \"execute_result\", \"execution_count\": 1, \"data\": {\
              \"text/html\": [\"<table><thead><tr><th></th><th>a</th></tr></thead>\", \
              \"<tbody><tr><th>0</th><td>1</td></tr></tbody></table>\"], \"text/plain\": \"   a\\n0  1\"}}, \
              {\"output_type\": \"display_data\", \"data\": {\"text/html\": \"<div></div><script>p()</script>\", \
              \"text/plain\": \"Figure()\"}}]}]}";
    let md = to_markdown(nb.as_bytes(), None, None);
    assert!(md.is_some());
    let md = md.unwrap();
    assert!(md.contains("*Out [1]:*\n\n|  | a |\n| ---: | ---: |\n| **0** | 1 |\n\n"));
    assert!(!md.contains("0  1"));
    assert!(md.contains("```\nFigure()\n```"));
}

fn attachments() {
    let nb = "{\"cells\": [{\"cell_type\": \"markdown\", \"source\": \"![p](attachment:my%20shot.png) ![q](attachment:none.png)\", \
              \"attachments\": {\"my shot.png\": {\"image/png\": \"iVBO\\nRw==\"}}}]}";
    let md = to_markdown(nb.as_bytes(), None, None);
    assert_eq!(md.as_deref(), Some("![p](data:image/png;base64,iVBORw==) ![q](attachment:none.png)\n\n"));
}
