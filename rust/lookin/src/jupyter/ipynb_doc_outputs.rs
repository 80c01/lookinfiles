//! The outputs of a notebook's code cells as they are shown
//! (jupyter/ipynb_doc_outputs.rs, part of ipynb_doc.rs): text, errors,
//! images, formulas, HTML and Markdown, cut to a number of lines.
#![forbid(unsafe_code)]

use crate::formats::notebook::notebook_strip_ansi;
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::jupyter::ipynb_doc::OutputKind;
use crate::jupyter::ipynb_doc::{get, text_of, IpynbDoc, Node, NodeType};
use crate::markup::html_grid::html_grid_is_static;

/// An output of a code cell as it is shown (IpynbOutputKind kind): its text,
/// or its image (encoded, of type mime)
pub struct IpynbOutput {
    pub kind: OutputKind,
    pub result: bool, // an execute_result (else display data, a stream...)
    pub text: Option<Vec<u8>>,
    pub image: Option<gtk4::glib::Bytes>,
    pub mime: Option<Vec<u8>>,
}

/// Text cut to max_lines lines (0: all), with a note on what was left out
fn cut_lines(text: &[u8], max_lines: u32) -> Vec<u8> {
    let clean = notebook_strip_ansi(glib::until_nul(text));
    if max_lines == 0 {
        return clean;
    }
    let mut lines = 0;
    let mut p = 0;
    while p < clean.len() && lines < max_lines {
        p = clean[p..].iter().position(|&c| c == b'\n').map_or(clean.len(), |i| p + i + 1);
        lines += 1;
    }
    if p == clean.len() {
        return clean;
    }
    let rest = &clean[p..];
    let more = 1 + rest.iter().enumerate().filter(|&(i, &c)| c == b'\n' && i + 1 < rest.len()).count() as u32;
    let mut out = clean[..p].to_vec();
    out.extend(glib::printf_u(&ntr("… (%u more line)", "… (%u more lines)", more as u64), &[more]));
    out
}

/// Without the last line break (Jupyter's text ends with one)
fn chomp(mut text: Vec<u8>) -> Vec<u8> {
    if text.last() == Some(&b'\n') {
        text.pop();
    }
    text
}

impl IpynbOutput {
    fn new(kind: OutputKind, text: &[u8]) -> IpynbOutput {
        IpynbOutput { kind, result: false, text: Some(glib::until_nul(text).to_vec()), image: None, mime: None }
    }

    fn cut(kind: OutputKind, text: &[u8], max_lines: u32) -> IpynbOutput {
        IpynbOutput::new(kind, &chomp(cut_lines(text, max_lines)))
    }
}

/// An image of a rich output's data, or None
fn output_image(data: Option<&Node>) -> Option<IpynbOutput> {
    let image = |bytes: Vec<u8>, mime: &[u8]| IpynbOutput {
        kind: OutputKind::Image,
        result: false,
        text: None,
        image: Some(gtk4::glib::Bytes::from_owned(bytes)),
        mime: Some(mime.to_vec()),
    };
    for mime in [&b"image/png"[..], b"image/jpeg", b"image/gif"] {
        let Some(b64) = text_of(get(data, mime)) else {
            continue;
        };
        // Skips Jupyter's line breaks
        let bytes = gtk4::glib::base64_decode(&String::from_utf8_lossy(glib::until_nul(&b64)));
        if bytes.is_empty() {
            continue;
        }
        return Some(image(bytes, mime));
    }
    let svg = text_of(get(data, b"image/svg+xml"))?;
    Some(image(glib::until_nul(&svg).to_vec(), b"image/svg+xml"))
}

/// The formula of a text/latex output: math in $...$, $$...$$, \[...\],
/// \(...\) or an equation environment, else None
fn latex_formula(latex: &[u8]) -> Option<Vec<u8>> {
    const DELIMS: [(&[u8], &[u8], bool); 7] = [
        (b"$$", b"$$", false),
        (b"\\[", b"\\]", false),
        (b"\\(", b"\\)", false),
        (b"$", b"$", false),
        (b"\\begin{equation", b"}", true),
        (b"\\begin{align", b"}", true),
        (b"\\begin{gather", b"}", true),
    ];
    let latex = glib::until_nul(latex);
    let start = latex.iter().position(|&c| !glib::is_space(c)).unwrap_or(latex.len());
    let end = latex.iter().rposition(|&c| !glib::is_space(c)).map_or(start, |i| i + 1);
    let text = &latex[start..end.max(start)];
    for (open, close, keep) in DELIMS {
        if text.len() < open.len() + close.len() || !text.starts_with(open) || !text.ends_with(close) {
            continue;
        }
        return Some(if keep { text.to_vec() } else { text[open.len()..text.len() - close.len()].to_vec() });
    }
    None
}

impl Node {
    fn rich_output(&self, max_lines: u32) -> IpynbOutput {
        let data = self.get(b"data");
        let html = text_of(get(data, b"text/html"));
        let markdown = text_of(get(data, b"text/markdown"));
        let live = html.as_ref().is_some_and(|h| !html_grid_is_static(h));
        let mut o = match (html, markdown) {
            (Some(h), _) if !live => Some(IpynbOutput::new(OutputKind::Html, glib::until_nul(&h))),
            (_, Some(m)) => Some(IpynbOutput::new(OutputKind::Markdown, glib::until_nul(&m))),
            _ => None,
        };
        if o.is_none() {
            o = output_image(data);
        }
        if o.is_none() {
            if let Some(tex) = text_of(get(data, b"text/latex")).and_then(|l| latex_formula(&l)) {
                o = Some(IpynbOutput::new(OutputKind::Math, &tex));
            }
        }
        match o {
            Some(o) => o,
            None => match text_of(get(data, b"text/plain")) {
                Some(plain) => IpynbOutput::cut(OutputKind::Text, glib::until_nul(&plain), max_lines),
                None => {
                    let note = if live { tr("(interactive HTML output, not shown)") } else { tr("(output not shown)") };
                    IpynbOutput::cut(OutputKind::Text, note.as_bytes(), 0)
                }
            },
        }
    }
}

impl IpynbDoc {
    /// The outputs of the cell at index as they are shown, their text cut to
    /// max_lines lines (0: all)
    pub fn cell_outputs(&self, index: u32, max_lines: u32) -> Vec<IpynbOutput> {
        let mut list = Vec::new();
        let outputs = get(self.cell(index), b"outputs").filter(|o| o.kind == NodeType::Array);
        for out in outputs.map_or(&[][..], |o| &o.children[..]) {
            let t = out.get_string(b"output_type");
            let o = match t {
                Some(b"stream") => {
                    let err = out.get_string(b"name") == Some(b"stderr");
                    text_of(out.get(b"text")).map(|text| {
                        IpynbOutput::cut(
                            if err { OutputKind::Error } else { OutputKind::Text },
                            glib::until_nul(&text),
                            max_lines,
                        )
                    })
                }
                Some(b"error") => {
                    let mut text = Vec::new();
                    let tb = out.get(b"traceback").filter(|t| t.kind == NodeType::Array);
                    for line in tb.map_or(&[][..], |t| &t.children[..]).iter().filter(|l| l.kind == NodeType::String) {
                        let line = glib::until_nul(line.text.as_deref().unwrap_or_default());
                        if !text.is_empty() {
                            text.push(b'\n');
                        }
                        text.extend_from_slice(line);
                    }
                    if text.is_empty() {
                        text = [
                            out.get_string(b"ename").unwrap_or(b"Error"),
                            b": ",
                            out.get_string(b"evalue").unwrap_or_default(),
                        ]
                        .concat();
                    }
                    Some(IpynbOutput::cut(OutputKind::Error, &text, max_lines))
                }
                Some(b"execute_result" | b"display_data") => {
                    let mut o = out.rich_output(max_lines);
                    o.result = t == Some(b"execute_result");
                    Some(o)
                }
                _ => None,
            };
            list.extend(o);
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas() {
        assert_eq!(latex_formula(b" $$x^2$$\n"), Some(b"x^2".to_vec()));
        assert_eq!(latex_formula(b"\\begin{align}a\\end{align}"), Some(b"\\begin{align}a\\end{align}".to_vec()));
        assert_eq!(latex_formula(b"\\begin{tabular}"), None);
        assert_eq!(latex_formula(b"$"), None);
        // g_strstrip() keeps \v (not ASCII space for GLib), strips \f
        assert_eq!(latex_formula(b"\x0b$a$\x0b"), None);
        assert_eq!(latex_formula(b"\x0c$a$ "), Some(b"a".to_vec()));
    }
}
