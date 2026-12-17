//! Markdown export of canvas notes (src/canvas/canvas_doc.h): the text
//! boxes, shape labels, tables and pictures of a page in reading order.

use super::{at_char, blocks, canvas_doc_free, canvas_doc_load, canvas_table_get_cell, char_len, clamp, runs, CanvasBlock, CanvasDoc};
use super::{build, str_or, BLOCK_IMAGE, BLOCK_SHAPE, BLOCK_TABLE, BLOCK_TEXT, EXT, FILE_TEST_EXISTS};
use super::{g_file_set_contents, g_file_test, g_path_get_basename, g_path_get_dirname};
use super::{STYLE_BOLD, STYLE_CODE, STYLE_HEADING, STYLE_HIGHLIGHT, STYLE_ITALIC, STYLE_STRIKE, STYLE_SUBHEADING};
use crate::glib::{self, cstr, cstring};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

/// One line of a styled segment, wrapped in the Markdown markers of its styles
fn append_md_line(out: &mut Vec<u8>, line: &[u8], styles: c_uint, line_start: bool) {
    if line.is_empty() {
        return;
    }
    if line_start {
        if styles & STYLE_HEADING != 0 {
            out.extend_from_slice(b"# ");
        } else if styles & STYLE_SUBHEADING != 0 {
            out.extend_from_slice(b"## ");
        }
    }
    let code = styles & STYLE_CODE != 0;
    let mut marks = Vec::new();
    if !code {
        for (bit, mark) in [(STYLE_BOLD, &b"**"[..]), (STYLE_ITALIC, b"*"), (STYLE_STRIKE, b"~~"), (STYLE_HIGHLIGHT, b"==")] {
            if styles & bit != 0 {
                marks.extend_from_slice(mark);
            }
        }
    }
    let open: &[u8] = if code { b"`" } else { b"" };
    out.extend_from_slice(open);
    out.extend_from_slice(&marks);
    out.extend_from_slice(line);
    marks.reverse();
    out.extend_from_slice(&marks);
    out.extend_from_slice(open);
}

fn append_md_segment(out: &mut Vec<u8>, seg: &[u8], styles: c_uint) {
    let mut p = 0;
    while p < seg.len() {
        let nl = seg[p..].iter().position(|&c| c == b'\n').map(|i| p + i);
        let line_end = nl.unwrap_or(seg.len());
        let line_start = out.last().map_or(true, |&c| c == b'\n');
        append_md_line(out, &seg[p..line_end], styles, line_start);
        let Some(nl) = nl else {
            break;
        };
        out.push(b'\n');
        p = nl + 1;
    }
}

unsafe fn append_md_text(out: &mut Vec<u8>, b: &CanvasBlock) {
    let text = b.text;
    let len = char_len(text);
    let seg = |from: c_int, to: c_int| {
        let (s, e) = (at_char(text, from), at_char(text, to));
        std::slice::from_raw_parts(s.cast::<u8>(), e.offset_from(s).max(0) as usize)
    };
    let runs = runs(b);
    let mut pos = 0;
    for i in 0..=runs.len() {
        let r = runs.get(i);
        let start = r.map_or(len, |r| clamp(r.start, pos, len));
        let end = r.map_or(len, |r| clamp(r.end, start, len));
        append_md_segment(out, seg(pos, start), 0);
        if let Some(r) = r {
            append_md_segment(out, seg(start, end), r.styles);
        }
        pos = end;
    }
}

/// # Safety
/// `dir` is a C string; `out_dir` NULL or a C string; `ext` a C string.
#[no_mangle]
pub unsafe extern "C" fn canvas_doc_export_path(dir: *const c_char, out_dir: *const c_char, ext: *const c_char) -> *mut c_char {
    let mut base = glib::take(g_path_get_basename(dir)).unwrap_or_default();
    let parent = if out_dir.is_null() { g_path_get_dirname(dir) } else { glib::g_strdup(out_dir) };
    if base.ends_with(EXT) {
        base.truncate(base.len() - EXT.len());
    }
    let ext = str_or(ext, b"(null)");
    let mut n = 1;
    let path = loop {
        let name = if n == 1 { [&base[..], b".", ext].concat() } else { [&base[..], format!(" ({n}).").as_bytes(), ext].concat() };
        let name = cstring(&name);
        let path = build(parent, name.as_ptr());
        if g_file_test(path, FILE_TEST_EXISTS) == 0 {
            break path;
        }
        glib::g_free(path.cast());
        n += 1;
    };
    glib::g_free(parent.cast());
    path
}

/// # Safety
/// `dir` is a C string; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn canvas_doc_export_markdown(dir: *const c_char, error: *mut *mut c_void) -> *mut c_char {
    let doc = canvas_doc_load(dir, error);
    if doc.is_null() {
        return null_mut();
    }
    let base = glib::take(g_path_get_basename(dir)).unwrap_or_default();
    let prefix = cstring(&[&base[..], b"/"].concat());
    let mut path = canvas_doc_export_path(dir, null(), c"md".as_ptr());
    let md = canvas_doc_to_markdown(doc, prefix.as_ptr());
    if g_file_set_contents(path, md, -1, error) == 0 {
        glib::g_free(path.cast());
        path = null_mut();
    }
    glib::g_free(md.cast());
    canvas_doc_free(doc);
    path
}

/// # Safety
/// `doc` is a CanvasDoc; `media_prefix` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn canvas_doc_to_markdown(doc: *const CanvasDoc, media_prefix: *const c_char) -> *mut c_char {
    let mut sorted: Vec<&CanvasBlock> = blocks(doc).iter().map(|&b| &*b).collect();
    sorted.sort_by(|a, b| a.y.cmp(&b.y).then(a.x.cmp(&b.x)));
    let mut out = Vec::new();
    for b in sorted {
        let text = cstr(b.text);
        if b.kind == BLOCK_TEXT && text.unwrap_or_default().is_empty() {
            continue;
        }
        // A shape is written as its label, if it has one
        if b.kind == BLOCK_SHAPE && text.map_or(true, |t| t.is_empty()) {
            continue;
        }
        if !out.is_empty() {
            out.extend_from_slice(b"\n\n");
        }
        match b.kind {
            BLOCK_TEXT => append_md_text(&mut out, b),
            BLOCK_SHAPE => out.extend_from_slice(text.unwrap_or_default()),
            BLOCK_TABLE => {
                for r in 0..b.table_rows {
                    out.push(b'|');
                    for c in 0..b.table_cols {
                        out.push(b' ');
                        out.extend_from_slice(CStr::from_ptr(canvas_table_get_cell(b, r, c)).to_bytes());
                        out.extend_from_slice(b" |");
                    }
                    out.push(b'\n');
                    if r == 0 {
                        out.push(b'|');
                        for _ in 0..b.table_cols {
                            out.extend_from_slice(b" --- |");
                        }
                        out.push(b'\n');
                    }
                }
            }
            BLOCK_IMAGE => {
                let link = [cstr(media_prefix).unwrap_or_default(), cstr(b.src).unwrap_or_default()].concat();
                // A link with spaces goes between angle brackets
                if link.contains(&b' ') {
                    out.extend_from_slice(b"![](<");
                    out.extend_from_slice(&link);
                    out.extend_from_slice(b">)");
                } else {
                    out.extend_from_slice(b"![](");
                    out.extend_from_slice(&link);
                    out.push(b')');
                }
            }
            _ => {}
        }
    }
    if !out.is_empty() {
        out.push(b'\n');
    }
    glib::strdup(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_lines() {
        let mut md = Vec::new();
        append_md_segment(&mut md, b"a\nb", STYLE_BOLD | STYLE_HEADING);
        assert_eq!(md, b"# **a**\n# **b**");
    }
}
