//! SyncTeX places of a LaTeX source (latex/latex_synctex.rs)

#![forbid(unsafe_code)]

use crate::glib::{self, path_from_bytes};
use std::ffi::c_int;

/// The SyncTeX file of pdf when one exists
pub fn synctex_file(pdf: &[u8]) -> Option<Vec<u8>> {
    let stem = pdf.strip_suffix(b".pdf")?;
    [&b".synctex.gz"[..], b".synctex"].iter().map(|e| [stem, e].concat()).find(|p| path_from_bytes(p).is_file())
}

/// The lines of output from "SyncTeX result begin", each without its
/// trailing whitespace (g_strchomp), up to "SyncTeX result end"
fn result_lines(output: &[u8]) -> Option<impl Iterator<Item = &[u8]>> {
    let marker = b"SyncTeX result begin";
    let begin = output.windows(marker.len()).position(|w| w == marker)?;
    Some(
        output[begin..]
            .split(|&c| c == b'\n')
            .map(|l| &l[..l.iter().rposition(|&c| !crate::glib::is_space(c)).map_or(0, |e| e + 1)])
            .take_while(|l| !l.starts_with(b"SyncTeX result end")),
    )
}

/// The page (from 0) and the height of the output of "synctex view"
pub fn parse_view(output: &[u8]) -> Option<(c_int, f64)> {
    let mut page: Option<c_int> = None;
    let mut y: Option<f64> = None;
    for l in result_lines(output)? {
        // The first record only: the next one starts with another Output:
        if l.starts_with(b"Output:") && page.is_some() {
            break;
        }
        if let (Some(rest), None) = (l.strip_prefix(b"Page:"), page) {
            let (n, read) = glib::ascii_strtoll(rest);
            if read > 0 && n >= 1 {
                page = Some((n - 1) as c_int);
            }
        } else if let (Some(rest), Some(_), None) = (l.strip_prefix(b"y:"), page, y) {
            let (v, read) = glib::ascii_strtod(rest);
            if read > 0 {
                y = Some(v);
            }
        }
    }
    Some((page?, y?))
}

/// The input file (made absolute from dir) and line (from 0) of the
/// output of "synctex edit"
pub fn parse_edit(output: &[u8], dir: Option<&[u8]>) -> Option<(Vec<u8>, c_int)> {
    let dir = dir.filter(|d| !d.contains(&0)); // a C string or none
    let mut input: Option<Vec<u8>> = None;
    let mut line: Option<c_int> = None;
    for l in result_lines(output)? {
        if l.starts_with(b"Output:") && input.is_some() {
            break;
        }
        if let (Some(rest), None) = (l.strip_prefix(b"Input:"), &input) {
            if !rest.is_empty() {
                if rest.contains(&0) {
                    return None; // not a C string
                }
                input = Some(glib::canonicalize_filename(rest, dir));
            }
        } else if let (Some(rest), Some(_), None) = (l.strip_prefix(b"Line:"), &input, line) {
            let (n, read) = glib::ascii_strtoll(rest);
            if read > 0 && n >= 1 && n <= i32::MAX as i64 {
                line = Some((n - 1) as c_int);
            }
        }
    }
    Some((input?, line?))
}

/// The argument of "synctex edit -o": page (from 0), x and y in points,
/// the PDF
pub fn edit_arg(page: c_int, x: f64, y: f64, pdf: &[u8]) -> Vec<u8> {
    let xs = glib::ascii_formatd(c"%.2f", x);
    let ys = glib::ascii_formatd(c"%.2f", y);
    let mut out = format!("{}:{xs}:{ys}:", page.wrapping_add(1)).into_bytes();
    out.extend_from_slice(pdf);
    out
}
