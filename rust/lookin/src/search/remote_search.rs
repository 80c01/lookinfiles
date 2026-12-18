//! Search in files and Go to File on a remote machine
//! (search/remote_search.rs)

use crate::core::ssh_session::ssh_session_quote;
use crate::core::vfs::vfs_exec;
use crate::glib::{self, cstring};
use crate::search::deep_query::TextSearchOptions;
use crate::search::text_search::{TextMatch, TextMatcher};
use std::ffi::{c_int, c_uint, c_void};
use std::ptr::null_mut;

/// Bytes of output read at most
const MAX_OUTPUT: usize = 32 * 1024 * 1024;
// TextSearchStop
const MAX_RESULTS_HIT: c_int = 1;

pub use crate::search::text_search::TextSearchStats;

/// Whether a file (its path in the folder searched) is searched
pub type KeepFn<'a> = &'a mut dyn FnMut(&[u8]) -> bool;

/// Folders left out of a listing outside git (as code_index.c)
const SKIPPED: [&str; 9] = ["node_modules", "build", "target", "dist", "out", "__pycache__", "venv", "vendor", "_build"];

fn list_command(ignored: bool) -> String {
    let mut s = String::from("if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then ");
    s += if ignored { "git ls-files -z -co" } else { "git ls-files -z -co --exclude-standard" };
    s += "; else find . -type d \\( -name .git";
    if !ignored {
        s += " -o -name '.?*'";
        for d in SKIPPED {
            s += " -o -name ";
            s += d;
        }
    }
    s += " \\) -prune -o -type f -print0; fi";
    s
}

/// The command listing the files of a folder, NUL-separated (git's when it
/// is in a repository, ignored files too when asked)
pub fn remote_search_list_command(ignored: bool) -> String {
    list_command(ignored)
}

/// The letters of a fuzzy query in order, as an extended regular
/// expression: "abc" -> "a.*b.*c" (spaces left out, as text_search.c)
fn fuzzy_pattern(query: &[u8]) -> Vec<u8> {
    let valid = glib::make_valid(query);
    let mut s = String::new();
    for c in String::from_utf8_lossy(&valid).chars() {
        if glib::unichar_isspace(c as u32) {
            continue;
        }
        if !s.is_empty() {
            s += ".*";
        }
        if c.is_ascii() && "\\.[]()*+?{}|^$".contains(c) {
            s.push('\\');
        }
        s.push(c);
    }
    s.into_bytes()
}

/// grep over the NUL-separated files of its input, after list (None: the
/// input of the command itself)
fn grep_command(list: Option<&str>, query: &[u8], opts: &TextSearchOptions, max_per_file: c_uint) -> Vec<u8> {
    // A superset of the matches: whole words and fuzzy runs are checked
    // here afterwards (text_search.rs)
    let q = glib::until_nul(query);
    let pattern = if opts.fuzzy != 0 { fuzzy_pattern(q) } else { q.to_vec() };
    let quoted = ssh_session_quote(&pattern);
    let source = list.map_or(String::new(), |l| format!("{{ {l}; }} 2>/dev/null | "));
    let max = if max_per_file > 0 { format!(" -m {max_per_file}") } else { String::new() };
    let kind = if opts.fuzzy != 0 {
        "-E"
    } else if opts.regex != 0 {
        "$R"
    } else {
        "-F"
    };
    let probe = if opts.regex != 0 && opts.fuzzy == 0 { "printf 'a\\n' | grep -qP a 2>/dev/null && R=-P; " } else { "" };
    let mut cmd = format!("export LC_ALL=C.UTF-8; R=-E; {probe}{source}xargs -0 grep -nHI --null{max} {kind}{} -e ", if opts.match_case != 0 { "" } else { " -i" }).into_bytes();
    cmd.extend_from_slice(&quoted);
    cmd.extend_from_slice(format!(" -- 2>/dev/null | head -c {MAX_OUTPUT}; exit 0").as_bytes());
    cmd
}

/// grep for query in the files of the folder (remote_search_list_command())
pub fn remote_search_grep_command(query: &[u8], opts: &TextSearchOptions, ignored: bool) -> Vec<u8> {
    grep_command(Some(&list_command(ignored)), query, opts, 0)
}

/// grep for query in the NUL-separated files of its input, up to
/// max_per_file lines each (0: all)
pub fn remote_search_grep_input_command(query: &[u8], opts: &TextSearchOptions, max_per_file: c_uint) -> Vec<u8> {
    grep_command(None, query, opts, max_per_file)
}

/// rel without a leading "./" (rel: up to its NUL)
fn plain_rel(mut rel: &[u8]) -> &[u8] {
    while let [b'.', b'/', rest @ ..] = rel {
        rel = rest;
    }
    rel
}

/// The files of a listing (NUL-separated paths in root), those keep keeps,
/// up to max; whether there were more
pub fn remote_search_parse_list(root: &[u8], d: &[u8], mut keep: Option<KeepFn>, max: c_uint) -> (Vec<Vec<u8>>, bool) {
    let mut out = Vec::new();
    let mut p = 0;
    while p < d.len() {
        let Some(nul) = d[p..].iter().position(|&c| c == 0).map(|i| p + i) else { break }; // cut short
        let rel = plain_rel(&d[p..nul]);
        p = nul + 1;
        if rel.is_empty() || keep.as_mut().is_some_and(|k| !k(rel)) {
            continue;
        }
        if out.len() >= max as usize {
            return (out, true);
        }
        out.push(glib::build_filename(root, rel));
    }
    (out, false)
}

/// The matches in the lines of grep (remote_search_grep_command()), checked
/// here, in the files keep keeps; sorted by path, line and column
pub fn remote_search_parse_lines(root: &[u8], d: &[u8], query: &[u8], opts: &TextSearchOptions,
                                 mut keep: Option<KeepFn>, stats: &mut TextSearchStats) -> Vec<TextMatch> {
    *stats = TextSearchStats::default();
    let mut found = Vec::new();
    let Some(mut tm) = TextMatcher::new(query, opts) else { return found };
    // The file of the line before, and whether it is kept
    let mut last_rel: Option<&[u8]> = None;
    let mut last_full = Vec::new();
    let mut last_kept = false;
    let mut p = 0;
    while p < d.len() {
        let Some(nl) = d[p..].iter().position(|&c| c == b'\n').map(|i| p + i) else { break }; // cut short
        let start = p;
        p = nl + 1;
        let Some(nul) = d[start..nl].iter().position(|&c| c == 0).map(|i| start + i) else { continue };
        let mut q = nul + 1;
        let mut line: c_int = 0;
        while q < nl && d[q].is_ascii_digit() {
            line = line.wrapping_mul(10).wrapping_add((d[q] - b'0') as c_int);
            q += 1;
        }
        if q >= nl || d[q] != b':' || line <= 0 {
            continue;
        }
        q += 1;
        let rel = plain_rel(&d[start..nul]);
        if last_rel != Some(rel) {
            last_rel = Some(rel);
            last_full = glib::build_filename(root, rel);
            last_kept = keep.as_mut().map_or(true, |k| k(rel));
            if last_kept {
                stats.searched += 1;
            }
        }
        if !last_kept {
            continue;
        }
        if !tm.search_text(&last_full, line - 1, &d[q..nl], &mut found) {
            stats.stop = MAX_RESULTS_HIT;
            break;
        }
    }
    // Stable, as g_ptr_array_sort()
    found.sort_by(|x, y| x.path.cmp(&y.path).then(x.line.cmp(&y.line)).then(x.column.cmp(&y.column)));
    found
}

/// The output of command run in root, or the error (None: no detail)
fn exec(root: &[u8], cmd: &[u8], cancel: Option<&gtk4::gio::Cancellable>) -> Result<gtk4::glib::Bytes, Option<gtk4::glib::Error>> {
    use gtk4::glib::translate::{from_glib_full, ToGlibPtr};
    let (root, cmd) = (cstring(root), cstring(cmd));
    let mut status = 0;
    let mut out: *mut c_void = null_mut();
    let mut error: *mut gtk4::glib::ffi::GError = null_mut();
    let cancel: *mut gtk4::gio::ffi::GCancellable = cancel.to_glib_none().0;
    // SAFETY: C strings, NULL or a GCancellable, out locations; the bytes
    // and the error are ours
    unsafe {
        let ok = vfs_exec(root.as_ptr(), cmd.as_ptr(), null_mut(), cancel.cast(), &mut status, &mut out,
                          (&mut error as *mut *mut gtk4::glib::ffi::GError).cast());
        if ok != 0 && !out.is_null() {
            Ok(from_glib_full(out.cast::<gtk4::glib::ffi::GBytes>()))
        } else if ok != 0 {
            Ok(gtk4::glib::Bytes::from_static(b""))
        } else {
            Err((!error.is_null()).then(|| from_glib_full(error)))
        }
    }
}

/// The matches of query in the files of root, a remote folder (grep there,
/// remote_search_parse_lines() here), and whether its output was cut; the
/// error when it could not run
#[allow(clippy::too_many_arguments)]
pub fn remote_search_files(root: &[u8], query: &[u8], opts: &TextSearchOptions, ignored: bool, keep: Option<KeepFn>,
                           cancel: Option<&gtk4::gio::Cancellable>, stats: &mut TextSearchStats)
                           -> Result<(Vec<TextMatch>, bool), Option<gtk4::glib::Error>> {
    let out = exec(root, &remote_search_grep_command(query, opts, ignored), cancel)?;
    let cut = out.len() >= MAX_OUTPUT;
    Ok((remote_search_parse_lines(root, &out, query, opts, keep, stats), cut))
}

/// The files of root, a remote folder, up to max, and whether there were
/// more; the error when it could not run
pub fn remote_search_all_files(root: &[u8], max: c_uint, cancel: Option<&gtk4::gio::Cancellable>)
                               -> Result<(Vec<Vec<u8>>, bool), Option<gtk4::glib::Error>> {
    let out = exec(root, remote_search_list_command(false).as_bytes(), cancel)?;
    Ok(remote_search_parse_list(root, &out, None, max))
}
