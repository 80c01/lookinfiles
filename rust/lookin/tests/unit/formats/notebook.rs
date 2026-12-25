//! notebook: Jupyter notebooks to Markdown.

use crate::support::Suite;
use lookin::formats::notebook::{notebook_strip_ansi, notebook_to_markdown, NotebookInfo};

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

fn to_markdown(text: &[u8]) -> Result<(String, NotebookInfo), String> {
    match notebook_to_markdown(text) {
        Ok((md, info)) => Ok((String::from_utf8(md).unwrap(), info)),
        Err(e) => Err(String::from_utf8(e).unwrap()),
    }
}

/// The Markdown, none on an error
fn md_of(text: &[u8]) -> Option<String> {
    to_markdown(text).ok().map(|(md, _)| md)
}

fn fixture() {
    let text = std::fs::read("tests/fixtures/preview/analysis.ipynb").unwrap();
    let (md, info) = to_markdown(&text).unwrap();
    assert_eq!(info.n_cells, 5);
    assert_eq!(info.n_code, 4);
    assert_eq!(info.language.as_deref(), Some(&b"python"[..]));
    assert_eq!(info.kernel.as_deref(), Some(&b"Python 3"[..]));
    assert!(md.starts_with("# Sales analysis\n\nMonthly totals, **by region**:\n- north\n- south\n\n"));
    assert!(
        md.contains("*In [1]:*\n\n```python\nimport math\ntotal = sum([12, 30, 8])\nprint(\"total:\", total)\n```\n\n")
    );
    assert!(md.contains("```\ntotal: 50\n```\n\n"));
    assert!(md.contains("*Out [2]:*\n\n```\n7.0710678118654755\n```"));
    // The image data is one line (Jupyter's line breaks removed)
    let img = md.find("![output](data:image/png;base64,").expect("an image");
    let close = img + md[img..].find(')').unwrap();
    assert!(!md[img..close].contains('\n'));
    // ANSI colours removed from tracebacks
    assert!(md.contains("ZeroDivisionError: division by zero"));
    assert!(!md.contains('\x1b'));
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
    let md = md_of(nb.as_bytes()).unwrap();
    assert!(md.contains("*stderr*"));
    assert!(md.contains("line 59\n… (41 more lines)\n"));
    assert!(!md.contains("line 60"));
    assert_eq!(to_markdown(b"{\"a\": 1}").err().as_deref(), Some("not a Jupyter notebook (no cells)"));
    assert!(to_markdown(b"{\"a\": ").is_err());
    // A formula output is display math for the Markdown renderer; other LaTeX is not
    let sympy = "{\"cells\": [{\"cell_type\": \"code\", \"source\": \"x\", \"outputs\": [\
                 {\"output_type\": \"display_data\", \"data\": {\"text/latex\": \"$\\\\displaystyle x^{2}$\", \
                 \"text/plain\": \"x**2\"}}, \
                 {\"output_type\": \"display_data\", \"data\": {\"text/latex\": \"\\\\begin{tabular}\", \
                 \"text/plain\": \"table\"}}]}]}";
    let md = md_of(sympy.as_bytes()).unwrap();
    assert!(md.contains("$$\\displaystyle x^{2}$$\n"));
    assert!(md.contains("table"));
    assert!(!md.contains("tabular"));
    assert_eq!(notebook_strip_ansi(b"\x1b[1;31mred\x1b[0m text"), b"red text");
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
    let md = md_of(nb.as_bytes());
    assert!(md.is_some());
    let md = md.unwrap();
    assert!(md.contains("*Out [1]:*\n\n|  | a |\n| ---: | ---: |\n| **0** | 1 |\n\n"));
    assert!(!md.contains("0  1"));
    assert!(md.contains("```\nFigure()\n```"));
}

fn attachments() {
    let nb = "{\"cells\": [{\"cell_type\": \"markdown\", \"source\": \"![p](attachment:my%20shot.png) ![q](attachment:none.png)\", \
              \"attachments\": {\"my shot.png\": {\"image/png\": \"iVBO\\nRw==\"}}}]}";
    let md = md_of(nb.as_bytes());
    assert_eq!(md.as_deref(), Some("![p](data:image/png;base64,iVBORw==) ![q](attachment:none.png)\n\n"));
}
