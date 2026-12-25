//! Markdown export of canvas notes (canvas/canvas_doc.rs): the text
//! boxes, shape labels, tables and pictures of a page in reading order.

#![forbid(unsafe_code)]

use super::{at_char, char_len, clamp, CanvasBlock, CanvasDoc, CANVAS_EXT};
use super::{CANVAS_BLOCK_IMAGE, CANVAS_BLOCK_SHAPE, CANVAS_BLOCK_TABLE, CANVAS_BLOCK_TEXT};
use super::{
    CANVAS_STYLE_BOLD as STYLE_BOLD, CANVAS_STYLE_CODE as STYLE_CODE, CANVAS_STYLE_HEADING as STYLE_HEADING,
    CANVAS_STYLE_HIGHLIGHT as STYLE_HIGHLIGHT, CANVAS_STYLE_ITALIC as STYLE_ITALIC,
    CANVAS_STYLE_STRIKE as STYLE_STRIKE, CANVAS_STYLE_SUBHEADING as STYLE_SUBHEADING,
};
use gtk4::glib::Error;
use std::path::{Path, PathBuf};

/// One line of a styled segment, wrapped in the Markdown markers of its styles
fn append_md_line(out: &mut Vec<u8>, line: &[u8], styles: u32, line_start: bool) {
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
        for (bit, mark) in
            [(STYLE_BOLD, &b"**"[..]), (STYLE_ITALIC, b"*"), (STYLE_STRIKE, b"~~"), (STYLE_HIGHLIGHT, b"==")]
        {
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

fn append_md_segment(out: &mut Vec<u8>, seg: &[u8], styles: u32) {
    let mut p = 0;
    while p < seg.len() {
        let nl = seg[p..].iter().position(|&c| c == b'\n').map(|i| p + i);
        let line_end = nl.unwrap_or(seg.len());
        let line_start = out.last().is_none_or(|&c| c == b'\n');
        append_md_line(out, &seg[p..line_end], styles, line_start);
        let Some(nl) = nl else {
            break;
        };
        out.push(b'\n');
        p = nl + 1;
    }
}

fn append_md_text(out: &mut Vec<u8>, b: &CanvasBlock) {
    let text = b.text.as_str();
    let len = char_len(text);
    let seg = |from: i32, to: i32| {
        let (s, e) = (at_char(text, from), at_char(text, to));
        &text.as_bytes()[s..e.max(s)]
    };
    let runs = &b.runs;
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

/// g_path_get_dirname(): "." for a bare name
fn dirname(p: &Path) -> PathBuf {
    match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

/// A free file name for an export of the note at dir: "<title>.<ext>",
/// else "<title> (2).<ext>"..., in out_dir or else next to the note
pub fn canvas_doc_export_path(dir: &Path, out_dir: Option<&Path>, ext: &str) -> PathBuf {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let base = name.strip_suffix(CANVAS_EXT).unwrap_or(&name);
    let parent = out_dir.map_or_else(|| dirname(dir), Path::to_path_buf);
    let mut n = 1;
    loop {
        let name = if n == 1 { format!("{base}.{ext}") } else { format!("{base} ({n}).{ext}") };
        let path = parent.join(name);
        if !path.exists() {
            return path;
        }
        n += 1;
    }
}

/// Writes the Markdown of the note at dir next to it; its path
pub fn canvas_doc_export_markdown(dir: &Path) -> Result<PathBuf, Error> {
    let doc = CanvasDoc::load(dir)?;
    let base = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let path = canvas_doc_export_path(dir, None, "md");
    let md = doc.to_markdown(&format!("{base}/"));
    gtk4::glib::file_set_contents(&path, md.as_bytes())?;
    Ok(path)
}

impl CanvasDoc {
    /// The Markdown of the page in reading order; media links start with
    /// media_prefix
    pub fn to_markdown(&self, media_prefix: &str) -> String {
        let mut sorted: Vec<&CanvasBlock> = self.blocks.iter().collect();
        sorted.sort_by(|a, b| a.y.cmp(&b.y).then(a.x.cmp(&b.x)));
        let mut out = Vec::new();
        for b in sorted {
            let text = b.text.as_bytes();
            // A shape is written as its label, if it has one
            if (b.kind == CANVAS_BLOCK_TEXT || b.kind == CANVAS_BLOCK_SHAPE) && text.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.extend_from_slice(b"\n\n");
            }
            match b.kind {
                CANVAS_BLOCK_TEXT => append_md_text(&mut out, b),
                CANVAS_BLOCK_SHAPE => out.extend_from_slice(text),
                CANVAS_BLOCK_TABLE => {
                    for r in 0..b.table_rows {
                        out.push(b'|');
                        for c in 0..b.table_cols {
                            out.push(b' ');
                            out.extend_from_slice(b.cell(r, c).as_bytes());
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
                CANVAS_BLOCK_IMAGE => {
                    let link = format!("{media_prefix}{}", b.src);
                    // A link with spaces goes between angle brackets
                    if link.contains(' ') {
                        out.extend_from_slice(format!("![](<{link}>)").as_bytes());
                    } else {
                        out.extend_from_slice(format!("![]({link})").as_bytes());
                    }
                }
                _ => {}
            }
        }
        if !out.is_empty() {
            out.push(b'\n');
        }
        String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    }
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
