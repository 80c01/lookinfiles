//! Jupyter notebooks to Markdown (src/formats/notebook.h)

use crate::formats::json_view as jv;
use crate::gettext::{ntr, tr};
use crate::glib::{self, cstr, cstring, strdup, take};
use crate::markup::html_grid;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

const MAX_OUTPUT_LINES: u32 = 60;
const MAX_TABLE_ROWS: u32 = 60;
const MAX_IMAGE: usize = 4 * 1024 * 1024;
const IO_ERROR_INVALID_DATA: c_int = 35;

/// NotebookInfo
#[repr(C)]
pub struct NotebookInfo {
    pub n_cells: c_uint,
    pub n_code: c_uint,
    pub language: *mut c_char,
    pub kernel: *mut c_char,
}

pub type NotebookAttachmentFunc = Option<unsafe extern "C" fn(name: *const c_char, data: *mut c_void) -> *mut c_char>;

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_uri_unescape_string(escaped_string: *const c_char, illegal_characters: *const c_char) -> *mut c_char;
    fn g_base64_encode(data: *const u8, len: usize) -> *mut c_char;
}

/// Text without ANSI CSI escape sequences (ESC [ ... <alpha>)
fn strip_ansi(text: &[u8]) -> Vec<u8> {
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

/// # Safety
/// `text` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn notebook_strip_ansi(text: *const c_char) -> *mut c_char {
    let Some(s) = cstr(text) else { return null_mut() };
    strdup(&strip_ansi(s))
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
    let clean = strip_ansi(text);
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

fn data_uri(mime: &[u8], b64: &[u8]) -> Vec<u8> {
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

/// # Safety
/// `mime` and `b64` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn notebook_data_uri(mime: *const c_char, b64: *const c_char) -> *mut c_char {
    let mime = cstr(mime).unwrap_or(b"(null)");
    let b64 = cstr(b64).unwrap_or_default();
    strdup(&data_uri(mime, b64))
}

fn inline_attachments_with(source: &[u8], mut lookup: impl FnMut(&[u8]) -> Option<Vec<u8>>) -> Vec<u8> {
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
        let esc_c = cstring(escaped);
        // SAFETY: esc_c is a valid C string; GLib returns a new string or NULL
        let plain = unsafe { take(g_uri_unescape_string(esc_c.as_ptr(), std::ptr::null())) };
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

/// # Safety
/// `source` is NULL or a C string; `func` is valid to call with `data`.
#[no_mangle]
pub unsafe extern "C" fn notebook_inline_attachments(
    source: *const c_char,
    func: NotebookAttachmentFunc,
    data: *mut c_void,
) -> *mut c_char {
    let Some(src) = cstr(source) else { return null_mut() };
    let Some(cb) = func else { return strdup(src) };
    let out = inline_attachments_with(src, |name| {
        let c = cstring(name);
        take(cb(c.as_ptr(), data))
    });
    strdup(&out)
}

/// Owned wrapper around a parsed JsonValue tree
struct JsonDoc(*mut jv::JsonValue);

impl Drop for JsonDoc {
    fn drop(&mut self) {
        // SAFETY: self.0 came from json_value_parse
        unsafe { jv::json_value_free(self.0) }
    }
}

/// Safety: callers pass valid JsonValue pointers from a live JsonDoc
unsafe fn jv_get(v: *const jv::JsonValue, key: &CStr) -> *const jv::JsonValue {
    jv::json_value_get(v, key.as_ptr())
}

unsafe fn jv_dup_string(v: *const jv::JsonValue) -> Option<Vec<u8>> {
    take(jv::json_value_dup_string(v))
}

unsafe fn jv_dup_text(v: *const jv::JsonValue) -> Option<Vec<u8>> {
    take(jv::json_value_dup_text(v))
}

unsafe fn jv_dup_key(v: *const jv::JsonValue) -> Option<Vec<u8>> {
    take(jv::json_value_dup_key(v))
}

/// Base64 data of an image output, with the line breaks Jupyter adds removed
unsafe fn image_data(v: *const jv::JsonValue) -> Option<Vec<u8>> {
    let mut data = jv_dup_text(v)?;
    data.retain(|&b| b != b'\n' && b != b'\r' && b != b' ');
    Some(data)
}

/// The data: URI of attachment `name` of the cell's `attachments` object
unsafe fn json_attachment(attachments: *const jv::JsonValue, name: &[u8]) -> Option<Vec<u8>> {
    let key = cstring(name);
    let bundle = jv::json_value_get(attachments, key.as_ptr());
    let n = jv::json_value_get_length(bundle);
    for i in 0..n {
        let member = jv::json_value_get_item(bundle, i);
        let Some(mime) = jv_dup_key(member) else { continue };
        if mime.starts_with(b"image/") {
            if let Some(b64) = jv_dup_text(member) {
                if b64.len() <= MAX_IMAGE {
                    return Some(data_uri(&mime, &b64));
                }
            }
        }
    }
    None
}

unsafe fn append_html(md: &mut Vec<u8>, data: *const jv::JsonValue, label: Option<&[u8]>) -> bool {
    let Some(html) = jv_dup_text(jv_get(data, c"text/html")) else {
        return false;
    };
    let html_c = cstring(&html);
    if html_grid::html_grid_is_static(html_c.as_ptr()) == 0 {
        return false;
    }
    let Some(text) = take(html_grid::html_grid_markdown(html_c.as_ptr(), MAX_TABLE_ROWS)) else {
        return false;
    };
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

unsafe fn append_rich_output(md: &mut Vec<u8>, data: *const jv::JsonValue, label: Option<&[u8]>) {
    const IMAGES: [&CStr; 3] = [c"image/png", c"image/jpeg", c"image/gif"];
    if append_html(md, data, label) {
        return;
    }
    let markdown = jv_get(data, c"text/markdown");
    if !markdown.is_null() {
        if let Some(text) = jv_dup_text(markdown) {
            md.extend_from_slice(&text);
        }
        md.extend_from_slice(b"\n\n");
        return;
    }
    for mime in IMAGES {
        let img = jv_get(data, mime);
        if !img.is_null() {
            if let Some(b64) = image_data(img) {
                if b64.len() <= MAX_IMAGE {
                    md.extend_from_slice(b"![output](data:");
                    md.extend_from_slice(mime.to_bytes());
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
    let svg = jv_get(data, c"image/svg+xml");
    if !svg.is_null() {
        if let Some(text) = jv_dup_text(svg) {
            if text.len() <= MAX_IMAGE {
                if let Some(b64) = take(g_base64_encode(text.as_ptr(), text.len())) {
                    md.extend_from_slice(b"![output](data:image/svg+xml;base64,");
                    md.extend_from_slice(&b64);
                    md.extend_from_slice(b")\n\n");
                    return;
                }
            }
        }
    }
    let latex = jv_get(data, c"text/latex");
    if !latex.is_null() {
        if let Some(text) = jv_dup_text(latex) {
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
    let plain = jv_get(data, c"text/plain");
    if !plain.is_null() {
        let text = jv_dup_text(plain);
        if let Some(l) = label {
            md.push(b'*');
            md.extend_from_slice(l);
            md.extend_from_slice(b"*\n\n");
        }
        append_block(md, text.as_deref().unwrap_or_default(), b"", MAX_OUTPUT_LINES);
        return;
    }
    if !jv_get(data, c"text/html").is_null() {
        md.push(b'*');
        md.extend_from_slice(tr("(HTML output)").as_bytes());
        md.extend_from_slice(b"*\n\n");
    }
}

unsafe fn append_outputs(md: &mut Vec<u8>, outputs: *const jv::JsonValue, count: Option<&[u8]>) {
    let n = jv::json_value_get_length(outputs);
    for i in 0..n {
        let out = jv::json_value_get_item(outputs, i);
        let Some(kind) = jv_dup_string(jv_get(out, c"output_type")) else { continue };
        match kind.as_slice() {
            b"stream" => {
                let name = jv_dup_string(jv_get(out, c"name"));
                let text = jv_dup_text(jv_get(out, c"text"));
                if name.as_deref() == Some(b"stderr") {
                    md.extend_from_slice(b"*stderr*\n\n");
                }
                append_block(md, text.as_deref().unwrap_or_default(), b"", MAX_OUTPUT_LINES);
            }
            b"execute_result" | b"display_data" | b"pyout" => {
                let data = jv_get(out, c"data");
                let label = (kind.as_slice() != b"display_data").then_some(count).flatten().map(|c| {
                    let mut l = Vec::with_capacity(c.len() + 7);
                    l.extend_from_slice(b"Out [");
                    l.extend_from_slice(c);
                    l.extend_from_slice(b"]:");
                    l
                });
                append_rich_output(md, if !data.is_null() { data } else { out }, label.as_deref());
            }
            b"error" | b"pyerr" => {
                let mut err = Vec::new();
                let tb = jv_get(out, c"traceback");
                let n_tb = jv::json_value_get_length(tb);
                for k in 0..n_tb {
                    let line = jv_dup_string(jv::json_value_get_item(tb, k));
                    if let Some(l) = line {
                        err.extend_from_slice(&l);
                    }
                    err.push(b'\n');
                }
                if err.is_empty() {
                    let ename = jv_dup_string(jv_get(out, c"ename"));
                    let evalue = jv_dup_string(jv_get(out, c"evalue"));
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

/// # Safety
/// `text` holds `len` bytes (or is NULL with `len == 0`); `info` is NULL or a
/// `NotebookInfo`; `error` is NULL or a `GError*` location.
#[no_mangle]
pub unsafe extern "C" fn notebook_to_markdown(
    text: *const c_char,
    len: usize,
    info: *mut NotebookInfo,
    error: *mut *mut c_void,
) -> *mut c_char {
    let (text, len) = if text.is_null() { (c"".as_ptr(), 0) } else { (text, len) };
    let root_ptr = jv::json_value_parse(text, len, error);
    if root_ptr.is_null() {
        return null_mut();
    }
    let root = JsonDoc(root_ptr);
    let mut cells = jv_get(root.0, c"cells");
    if cells.is_null() {
        let sheets = jv_get(root.0, c"worksheets");
        cells = jv_get(jv::json_value_get_item(sheets, 0), c"cells");
    }
    if cells.is_null() || jv::json_value_get_type(cells) != jv::ARRAY {
        g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, tr("not a Jupyter notebook (no cells)").as_ptr());
        return null_mut();
    }

    let meta = jv_get(root.0, c"metadata");
    let language = jv_dup_string(jv_get(jv_get(meta, c"language_info"), c"name"))
        .or_else(|| jv_dup_string(jv_get(jv_get(meta, c"kernelspec"), c"language")));
    let kernel = jv_dup_string(jv_get(jv_get(meta, c"kernelspec"), c"display_name"));

    let mut md = Vec::new();
    let n_cells = jv::json_value_get_length(cells);
    let mut n_code = 0u32;
    for i in 0..n_cells {
        let cell = jv::json_value_get_item(cells, i);
        let kind = jv_dup_string(jv_get(cell, c"cell_type"));
        let mut src = jv_get(cell, c"source");
        if src.is_null() {
            src = jv_get(cell, c"input");
        }
        let source = jv_dup_text(src);
        match kind.as_deref() {
            Some(b"markdown") | Some(b"heading") => {
                let attachments = jv_get(cell, c"attachments");
                let shown = if !attachments.is_null() {
                    source.as_deref().map(|s| inline_attachments_with(s, |name| json_attachment(attachments, name)))
                } else {
                    None
                };
                if let Some(t) = shown.as_deref().or(source.as_deref()) {
                    md.extend_from_slice(t);
                }
                md.extend_from_slice(b"\n\n");
            }
            Some(b"code") => {
                n_code += 1;
                let mut count_v = jv_get(cell, c"execution_count");
                if count_v.is_null() {
                    count_v = jv_get(cell, c"prompt_number");
                }
                let mut count = jv_dup_string(count_v);
                if count.as_deref() == Some(b"null") {
                    count = None;
                }
                md.extend_from_slice(b"*In [");
                md.extend_from_slice(count.as_deref().unwrap_or(b" "));
                md.extend_from_slice(b"]:*\n\n");
                append_block(&mut md, source.as_deref().unwrap_or_default(), language.as_deref().unwrap_or_default(), u32::MAX);
                append_outputs(&mut md, jv_get(cell, c"outputs"), count.as_deref());
            }
            _ => {
                if let Some(src) = source.as_deref() {
                    append_block(&mut md, src, b"", u32::MAX);
                }
            }
        }
    }

    if let Some(info) = info.as_mut() {
        info.n_cells = n_cells;
        info.n_code = n_code;
        info.language = language.as_deref().map(strdup).unwrap_or(null_mut());
        info.kernel = kernel.as_deref().map(strdup).unwrap_or(null_mut());
    }
    strdup(&md)
}

/// # Safety
/// `info` is NULL or a `NotebookInfo`.
#[no_mangle]
pub unsafe extern "C" fn notebook_info_clear(info: *mut NotebookInfo) {
    if let Some(info) = info.as_mut() {
        glib::g_free(info.language.cast());
        info.language = null_mut();
        glib::g_free(info.kernel.cast());
        info.kernel = null_mut();
    }
}
