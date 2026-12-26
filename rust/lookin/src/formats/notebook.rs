//! Jupyter notebooks to Markdown (formats/notebook.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::formats::json_view::{JsonValue, ARRAY};
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::markup::html_grid;

const MAX_OUTPUT_LINES: u32 = 60;
const MAX_TABLE_ROWS: u32 = 60;
const MAX_IMAGE: usize = 4 * 1024 * 1024;

/// What a notebook says of itself
#[derive(Debug, Default, Clone, PartialEq)]
pub struct NotebookInfo {
    pub n_cells: u32,
    pub n_code: u32,
    pub language: Option<Vec<u8>>,
    pub kernel: Option<Vec<u8>>,
}

/// Text without ANSI CSI escape sequences (ESC [ ... <alpha>)
pub fn notebook_strip_ansi(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text[i] == 0x1b && text.get(i + 1) == Some(&b'[') {
            i += 2;
            while i < text.len() && !text[i].is_ascii_alphabetic() {
                i += 1;
            }
            if i >= text.len() {
                break;
            }
            i += 1;
            continue;
        }
        out.push(text[i]);
        i += 1;
    }
    out
}

/// Fence that does not appear in the text
fn fence_for(text: &[u8]) -> &'static [u8] {
    if text.windows(3).any(|w| w == b"```") {
        b"~~~~"
    } else {
        b"```"
    }
}

/// Fenced block of text (language may be empty), cut to max_lines
fn append_block(md: &mut Vec<u8>, text: &[u8], language: &[u8], max_lines: u32) {
    let clean = notebook_strip_ansi(text);
    let fence = fence_for(&clean);
    md.extend_from_slice(fence);
    md.extend_from_slice(language);
    md.push(b'\n');

    let mut lines = 0u32;
    let mut p = 0;
    while p < clean.len() && lines < max_lines {
        let n = clean[p..].iter().position(|&b| b == b'\n').unwrap_or(clean.len() - p);
        md.extend_from_slice(&clean[p..p + n]);
        md.push(b'\n');
        lines += 1;
        p += n + usize::from(p + n < clean.len());
    }
    if p < clean.len() {
        let more = clean[p..].iter().filter(|&&b| b == b'\n').count() as u32;
        let count = more.wrapping_add(1);
        let fmt = ntr("… (%u more line)\n", "… (%u more lines)\n", count as u64);
        md.extend_from_slice(&glib::printf_u(&fmt, &[count]));
    }
    md.extend_from_slice(fence);
    md.extend_from_slice(b"\n\n");
}

/// "data:<mime>;base64,<b64 without its white space>"
pub fn notebook_data_uri(mime: &[u8], b64: &[u8]) -> Vec<u8> {
    let mut uri = Vec::with_capacity(13 + mime.len() + b64.len());
    uri.extend_from_slice(b"data:");
    uri.extend_from_slice(mime);
    uri.extend_from_slice(b";base64,");
    for &b in b64 {
        if !glib::is_space(b) {
            uri.push(b);
        }
    }
    uri
}

/// source with each "attachment:<name>" link the lookup knows replaced by
/// what it gives for the unescaped name
pub fn notebook_inline_attachments(source: &[u8], mut lookup: impl FnMut(&[u8]) -> Option<Vec<u8>>) -> Vec<u8> {
    const PREFIX: &[u8] = b"attachment:";
    let mut out = Vec::with_capacity(source.len());
    let mut p = 0;
    while let Some(rel) = source[p..].windows(PREFIX.len()).position(|w| w == PREFIX) {
        let hit = p + rel;
        let name_start = hit + PREFIX.len();
        let len = source[name_start..]
            .iter()
            .position(|&b| matches!(b, b')' | b'"' | b'\'' | b' ' | b'\t' | b'\n' | b'>'))
            .unwrap_or(source.len() - name_start);
        let escaped = &source[name_start..name_start + len];
        let plain = glib::uri_unescape(escaped);
        let uri = lookup(plain.as_deref().unwrap_or(escaped));
        out.extend_from_slice(&source[p..hit]);
        if let Some(u) = uri {
            out.extend_from_slice(&u);
        } else {
            out.extend_from_slice(&source[hit..name_start + len]);
        }
        p = name_start + len;
    }
    out.extend_from_slice(&source[p..]);
    out
}

/// A value's string, as a C string kept it (cut at a NUL)
fn string(v: Option<&JsonValue>) -> Option<Vec<u8>> {
    v?.string().map(|s| glib::until_nul(&s).to_vec())
}

/// A value's text (string or array of strings), cut at a NUL
fn text_of(v: Option<&JsonValue>) -> Option<Vec<u8>> {
    v?.text().map(|s| glib::until_nul(&s).to_vec())
}

/// get() through a missing value
fn get<'a>(v: Option<&'a JsonValue>, key: &[u8]) -> Option<&'a JsonValue> {
    v?.get(key)
}

/// Base64 data of an image output, with the line breaks Jupyter adds removed
fn image_data(v: Option<&JsonValue>) -> Option<Vec<u8>> {
    let mut data = text_of(v)?;
    data.retain(|&b| b != b'\n' && b != b'\r' && b != b' ');
    Some(data)
}

impl JsonValue {
    /// The data: URI of attachment `name` of the cell's `attachments` object
    fn attachment(&self, name: &[u8]) -> Option<Vec<u8>> {
        let bundle = self.get(glib::until_nul(name))?;
        for i in 0..bundle.len() {
            let member = bundle.item(i)?;
            let Some(mime) = member.key_text().map(|k| glib::until_nul(&k).to_vec()) else { continue };
            if mime.starts_with(b"image/") {
                if let Some(b64) = text_of(Some(member)) {
                    if b64.len() <= MAX_IMAGE {
                        return Some(notebook_data_uri(&mime, &b64));
                    }
                }
            }
        }
        None
    }
}

fn append_html(md: &mut Vec<u8>, data: Option<&JsonValue>, label: Option<&[u8]>) -> bool {
    let Some(html) = text_of(get(data, b"text/html")) else {
        return false;
    };
    if !html_grid::html_grid_is_static(&html) {
        return false;
    }
    let text = html_grid::html_grid_markdown(&html, MAX_TABLE_ROWS);
    if text.is_empty() {
        return false;
    }
    if let Some(l) = label {
        md.push(b'*');
        md.extend_from_slice(l);
        md.extend_from_slice(b"*\n\n");
    }
    md.extend_from_slice(&text);
    md.extend_from_slice(b"\n\n");
    true
}

fn append_rich_output(md: &mut Vec<u8>, data: Option<&JsonValue>, label: Option<&[u8]>) {
    const IMAGES: [&[u8]; 3] = [b"image/png", b"image/jpeg", b"image/gif"];
    if append_html(md, data, label) {
        return;
    }
    let markdown = get(data, b"text/markdown");
    if markdown.is_some() {
        if let Some(text) = text_of(markdown) {
            md.extend_from_slice(&text);
        }
        md.extend_from_slice(b"\n\n");
        return;
    }
    for mime in IMAGES {
        let img = get(data, mime);
        if img.is_some() {
            if let Some(b64) = image_data(img) {
                if b64.len() <= MAX_IMAGE {
                    md.extend_from_slice(b"![output](data:");
                    md.extend_from_slice(mime);
                    md.extend_from_slice(b";base64,");
                    md.extend_from_slice(&b64);
                    md.extend_from_slice(b")\n\n");
                    return;
                }
            }
            md.push(b'*');
            md.extend_from_slice(tr("(image too large to show)").as_bytes());
            md.extend_from_slice(b"*\n\n");
            return;
        }
    }
    if let Some(svg) = text_of(get(data, b"image/svg+xml")) {
        if svg.len() <= MAX_IMAGE {
            md.extend_from_slice(b"![output](data:image/svg+xml;base64,");
            md.extend_from_slice(glib::until_nul(&glib::base64_encode(&svg)));
            md.extend_from_slice(b")\n\n");
            return;
        }
    }
    let latex = get(data, b"text/latex");
    if latex.is_some() {
        if let Some(text) = text_of(latex) {
            let tex = glib::strip(&text);
            if tex.starts_with(b"$")
                || tex.starts_with(b"\\[")
                || tex.starts_with(b"\\(")
                || tex.starts_with(b"\\begin{equation")
                || tex.starts_with(b"\\begin{align")
            {
                if let Some(l) = label {
                    md.push(b'*');
                    md.extend_from_slice(l);
                    md.extend_from_slice(b"*\n\n");
                }
                let inline_math = tex[0] == b'$' && tex.get(1) != Some(&b'$');
                if inline_math {
                    md.push(b'$');
                    md.extend_from_slice(tex);
                    md.extend_from_slice(b"$\n\n");
                } else {
                    md.extend_from_slice(tex);
                    md.extend_from_slice(b"\n\n");
                }
                return;
            }
        }
    }
    let plain = get(data, b"text/plain");
    if plain.is_some() {
        let text = text_of(plain);
        if let Some(l) = label {
            md.push(b'*');
            md.extend_from_slice(l);
            md.extend_from_slice(b"*\n\n");
        }
        append_block(md, text.as_deref().unwrap_or_default(), b"", MAX_OUTPUT_LINES);
        return;
    }
    if get(data, b"text/html").is_some() {
        md.push(b'*');
        md.extend_from_slice(tr("(HTML output)").as_bytes());
        md.extend_from_slice(b"*\n\n");
    }
}

fn append_outputs(md: &mut Vec<u8>, outputs: Option<&JsonValue>, count: Option<&[u8]>) {
    let Some(outputs) = outputs else { return };
    for i in 0..outputs.len() {
        let out = outputs.item(i);
        let Some(kind) = string(get(out, b"output_type")) else { continue };
        match kind.as_slice() {
            b"stream" => {
                let name = string(get(out, b"name"));
                let text = text_of(get(out, b"text"));
                if name.as_deref() == Some(b"stderr") {
                    md.extend_from_slice(b"*stderr*\n\n");
                }
                append_block(md, text.as_deref().unwrap_or_default(), b"", MAX_OUTPUT_LINES);
            }
            b"execute_result" | b"display_data" | b"pyout" => {
                let data = get(out, b"data");
                let label = (kind.as_slice() != b"display_data").then_some(count).flatten().map(|c| {
                    let mut l = Vec::with_capacity(c.len() + 7);
                    l.extend_from_slice(b"Out [");
                    l.extend_from_slice(c);
                    l.extend_from_slice(b"]:");
                    l
                });
                append_rich_output(md, data.or(out), label.as_deref());
            }
            b"error" | b"pyerr" => {
                let mut err = Vec::new();
                let tb = get(out, b"traceback");
                let n_tb = tb.map_or(0, JsonValue::len);
                for k in 0..n_tb {
                    let line = string(tb.and_then(|t| t.item(k)));
                    if let Some(l) = line {
                        err.extend_from_slice(&l);
                    }
                    err.push(b'\n');
                }
                if err.is_empty() {
                    let ename = string(get(out, b"ename"));
                    let evalue = string(get(out, b"evalue"));
                    err.extend_from_slice(ename.as_deref().unwrap_or(b"Error"));
                    err.extend_from_slice(b": ");
                    if let Some(ev) = evalue {
                        err.extend_from_slice(&ev);
                    }
                }
                append_block(md, &err, b"", MAX_OUTPUT_LINES);
            }
            _ => {}
        }
    }
}

/// The Markdown of a Jupyter notebook and what it says of itself, or why
/// it cannot be read (an invalid data error)
pub fn notebook_to_markdown(text: &[u8]) -> Result<(Vec<u8>, NotebookInfo), ParseError> {
    let root = JsonValue::parse(text)?;
    let root = Some(&*root);
    let mut cells = get(root, b"cells");
    if cells.is_none() {
        let sheets = get(root, b"worksheets");
        cells = get(sheets.and_then(|s| s.item(0)), b"cells");
    }
    let Some(cells) = cells.filter(|c| c.kind() == ARRAY) else {
        return Err(tr("not a Jupyter notebook (no cells)").into());
    };

    let meta = get(root, b"metadata");
    let language = string(get(get(meta, b"language_info"), b"name"))
        .or_else(|| string(get(get(meta, b"kernelspec"), b"language")));
    let kernel = string(get(get(meta, b"kernelspec"), b"display_name"));

    let mut md = Vec::new();
    let n_cells = cells.len() as u32;
    let mut n_code = 0u32;
    for i in 0..cells.len() {
        let cell = cells.item(i);
        let kind = string(get(cell, b"cell_type"));
        let src = get(cell, b"source").or_else(|| get(cell, b"input"));
        let source = text_of(src);
        match kind.as_deref() {
            Some(b"markdown") | Some(b"heading") => {
                let shown = match get(cell, b"attachments") {
                    Some(attachments) => {
                        source.as_deref().map(|s| notebook_inline_attachments(s, |name| attachments.attachment(name)))
                    }
                    None => None,
                };
                if let Some(t) = shown.as_deref().or(source.as_deref()) {
                    md.extend_from_slice(t);
                }
                md.extend_from_slice(b"\n\n");
            }
            Some(b"code") => {
                n_code += 1;
                let count_v = get(cell, b"execution_count").or_else(|| get(cell, b"prompt_number"));
                let mut count = string(count_v);
                if count.as_deref() == Some(b"null") {
                    count = None;
                }
                md.extend_from_slice(b"*In [");
                md.extend_from_slice(count.as_deref().unwrap_or(b" "));
                md.extend_from_slice(b"]:*\n\n");
                append_block(
                    &mut md,
                    source.as_deref().unwrap_or_default(),
                    language.as_deref().unwrap_or_default(),
                    u32::MAX,
                );
                append_outputs(&mut md, get(cell, b"outputs"), count.as_deref());
            }
            _ => {
                if let Some(src) = source.as_deref() {
                    append_block(&mut md, src, b"", u32::MAX);
                }
            }
        }
    }
    // The Markdown was a C string
    let md = glib::until_nul(&md).to_vec();
    Ok((md, NotebookInfo { n_cells, n_code, language, kernel }))
}
