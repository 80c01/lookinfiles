//! SyncTeX places of a LaTeX source (src/latex/latex_synctex.h)

use crate::glib::{self, cstr, path_from_bytes, strdup, Gboolean};
use std::ffi::{c_char, c_int, CString};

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

pub fn parse_edit(output: &[u8], dir: Option<&[u8]>) -> Option<(Vec<u8>, c_int)> {
    let mut input: Option<Vec<u8>> = None;
    let mut line: Option<c_int> = None;
    let dir = dir.and_then(|d| CString::new(d).ok());
    for l in result_lines(output)? {
        if l.starts_with(b"Output:") && input.is_some() {
            break;
        }
        if let (Some(rest), None) = (l.strip_prefix(b"Input:"), &input) {
            if !rest.is_empty() {
                let rest = CString::new(rest).ok()?;
                // SAFETY: C strings; GLib returns a new string
                input = unsafe { glib::take(glib::g_canonicalize_filename(rest.as_ptr(), dir.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()))) };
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

/// # Safety
/// `pdf` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn latex_synctex_file(pdf: *const c_char) -> *mut c_char {
    cstr(pdf).and_then(synctex_file).map_or(std::ptr::null_mut(), |p| strdup(&p))
}

/// # Safety
/// `output` is NULL or a C string; `page` and `y` are valid.
#[no_mangle]
pub unsafe extern "C" fn latex_synctex_parse_view(output: *const c_char, page: *mut c_int, y: *mut f64) -> Gboolean {
    match cstr(output).and_then(parse_view) {
        Some((p, v)) => {
            *page = p;
            *y = v;
            1
        }
        None => 0,
    }
}

/// # Safety
/// `pdf` is a C string.
#[no_mangle]
pub unsafe extern "C" fn latex_synctex_edit_arg(page: c_int, x: f64, y: f64, pdf: *const c_char) -> *mut c_char {
    let xs = glib::ascii_formatd(c"%.2f", x);
    let ys = glib::ascii_formatd(c"%.2f", y);
    let mut out = format!("{}:{xs}:{ys}:", page.wrapping_add(1)).into_bytes();
    out.extend_from_slice(cstr(pdf).unwrap_or(b"(null)"));
    strdup(&out)
}

/// # Safety
/// `output` and `dir` are NULL or C strings; `input` and `line` are valid.
#[no_mangle]
pub unsafe extern "C" fn latex_synctex_parse_edit(output: *const c_char, dir: *const c_char, input: *mut *mut c_char, line: *mut c_int) -> Gboolean {
    match cstr(output).and_then(|o| parse_edit(o, cstr(dir))) {
        Some((i, l)) => {
            *input = strdup(&i);
            *line = l;
            1
        }
        None => 0,
    }
}

