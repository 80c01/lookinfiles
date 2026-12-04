//! Search in files and Go to File on a remote machine
//! (src/search/remote_search.h)

use crate::glib::{self, cstr, cstring, strdup, Gboolean, GPtrArray};
use crate::search::deep_query::TextSearchOptions;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

/// Bytes of output read at most
const MAX_OUTPUT: usize = 32 * 1024 * 1024;
// TextSearchStop
const MAX_RESULTS_HIT: c_int = 1;

type KeepFunc = unsafe extern "C" fn(*const c_char, *mut c_void) -> Gboolean;

/// TextSearchStats (text_search.h)
#[repr(C)]
pub struct TextSearchStats {
    pub stop: c_int,
    pub searched: c_uint,
    pub skipped_large: c_uint,
    pub too_complex: c_uint,
}

/// CodeReference (code_index.h)
#[repr(C)]
struct CodeReference {
    path: *mut c_char,
    line: c_int,
    column: c_int,
    length: c_int,
    text: *mut c_char,
}

extern "C" {
    fn ssh_session_quote(arg: *const c_char) -> *mut c_char;
    fn vfs_exec(path: *const c_char, command: *const c_char, input: *mut c_void, cancel: *mut c_void, status: *mut c_int, out: *mut *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn text_matcher_new(query: *const c_char, opts: *const TextSearchOptions) -> *mut c_void;
    fn text_matcher_free(tm: *mut c_void);
    fn text_matcher_search_text(tm: *mut c_void, path: *const c_char, first_line: c_int, text: *const c_char, len: usize, out: *mut GPtrArray) -> Gboolean;
    fn code_reference_free(r: *mut c_void);
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_unichar_isspace(c: u32) -> Gboolean;
}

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

#[no_mangle]
pub extern "C" fn remote_search_list_command(ignored: Gboolean) -> *mut c_char {
    strdup(list_command(ignored != 0).as_bytes())
}

/// The letters of a fuzzy query in order, as an extended regular
/// expression: "abc" -> "a.*b.*c" (spaces left out, as text_search.c)
unsafe fn fuzzy_pattern(query: &[u8]) -> Vec<u8> {
    let valid = glib::make_valid(query);
    let mut s = String::new();
    for c in String::from_utf8_lossy(&valid).chars() {
        if g_unichar_isspace(c as u32) != 0 {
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
unsafe fn grep_command(list: Option<&str>, query: *const c_char, opts: &TextSearchOptions, max_per_file: c_uint) -> *mut c_char {
    // A superset of the matches: whole words and fuzzy runs are checked
    // here afterwards (text_search.h)
    let q = cstr(query).unwrap_or_default();
    let pattern = if opts.fuzzy != 0 { fuzzy_pattern(glib::until_nul(q)) } else { q.to_vec() };
    let quoted = glib::take(ssh_session_quote(cstring(&pattern).as_ptr())).unwrap_or_default();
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
    strdup(&cmd)
}

/// # Safety
/// `query` is a C string; `opts` points to TextSearchOptions.
#[no_mangle]
pub unsafe extern "C" fn remote_search_grep_command(query: *const c_char, opts: *const TextSearchOptions, ignored: Gboolean) -> *mut c_char {
    grep_command(Some(&list_command(ignored != 0)), query, &*opts, 0)
}

/// # Safety
/// `query` is a C string; `opts` points to TextSearchOptions.
#[no_mangle]
pub unsafe extern "C" fn remote_search_grep_input_command(query: *const c_char, opts: *const TextSearchOptions, max_per_file: c_uint) -> *mut c_char {
    grep_command(None, query, &*opts, max_per_file)
}

/// rel without a leading "./" (rel: up to its NUL)
fn plain_rel(mut rel: &[u8]) -> &[u8] {
    while let [b'.', b'/', rest @ ..] = rel {
        rel = rest;
    }
    rel
}

unsafe fn build(root: *const c_char, rel: &[u8]) -> *mut c_char {
    g_build_filename(root, cstring(rel).as_ptr(), std::ptr::null::<c_char>())
}

unsafe fn bytes<'a>(data: *const c_char, len: usize) -> &'a [u8] {
    if len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(data.cast(), len)
    }
}

/// # Safety
/// `root` is a C string; `data` holds len bytes; `keep` NULL or a function
/// for `keep_data`; `truncated` NULL or a location.
#[no_mangle]
pub unsafe extern "C" fn remote_search_parse_list(root: *const c_char, data: *const c_char, len: usize, keep: Option<KeepFunc>, keep_data: *mut c_void, max: c_uint, truncated: *mut Gboolean) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
    if !truncated.is_null() {
        *truncated = 0;
    }
    let d = bytes(data, len);
    let mut p = 0;
    while p < d.len() {
        let Some(nul) = d[p..].iter().position(|&c| c == 0).map(|i| p + i) else { break }; // cut short
        let rel = plain_rel(&d[p..nul]);
        let rel_ptr = data.add(nul - rel.len());
        p = nul + 1;
        if rel.is_empty() || keep.is_some_and(|k| k(rel_ptr, keep_data) == 0) {
            continue;
        }
        if (*out).len >= max {
            if !truncated.is_null() {
                *truncated = 1;
            }
            break;
        }
        glib::g_ptr_array_add(out, build(root, rel).cast());
    }
    out
}

unsafe extern "C" fn reference_free(p: *mut c_void) {
    code_reference_free(p);
}

/// # Safety
/// `root` and `query` are C strings; `data` holds len bytes; `opts` points
/// to TextSearchOptions; `keep` NULL or a function for `keep_data`;
/// `stats` NULL or a location.
#[no_mangle]
pub unsafe extern "C" fn remote_search_parse_lines(root: *const c_char, data: *const c_char, len: usize, query: *const c_char, opts: *const TextSearchOptions, keep: Option<KeepFunc>, keep_data: *mut c_void, stats: *mut TextSearchStats) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(reference_free));
    let mut unused = TextSearchStats { stop: 0, searched: 0, skipped_large: 0, too_complex: 0 };
    let stats = if stats.is_null() { &mut unused } else { &mut *stats };
    *stats = TextSearchStats { stop: 0, searched: 0, skipped_large: 0, too_complex: 0 };
    let tm = text_matcher_new(query, opts);
    if tm.is_null() {
        return out;
    }
    // The file of the line before, and whether it is kept
    let mut last_rel: Option<&[u8]> = None;
    let mut last_full: *mut c_char = null_mut();
    let mut last_kept = false;
    let d = bytes(data, len);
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
            glib::g_free(last_full.cast());
            last_rel = Some(rel);
            last_full = build(root, rel);
            last_kept = keep.map_or(true, |k| k(data.add(nul - rel.len()), keep_data) != 0);
            if last_kept {
                stats.searched += 1;
            }
        }
        if !last_kept {
            continue;
        }
        if text_matcher_search_text(tm, last_full, line - 1, data.add(q), nl - q, out) == 0 {
            stats.stop = MAX_RESULTS_HIT;
            break;
        }
    }
    glib::g_free(last_full.cast());
    text_matcher_free(tm);
    let refs: &mut [*mut CodeReference] = match out.as_ref() {
        Some(a) if a.len > 0 => std::slice::from_raw_parts_mut(a.pdata.cast(), a.len as usize),
        _ => &mut [],
    };
    // g_ptr_array_sort() is stable, as sort_by()
    refs.sort_by(|&x, &y| {
        let (x, y) = (&*x, &*y);
        cstr(x.path).cmp(&cstr(y.path)).then(x.line.cmp(&y.line)).then(x.column.cmp(&y.column))
    });
    out
}

/// The output of command run in root, None with error set
unsafe fn exec(root: *const c_char, cmd: *mut c_char, cancel: *mut c_void, error: *mut *mut c_void) -> Option<*mut c_void> {
    let mut status = 0;
    let mut out: *mut c_void = null_mut();
    let ok = vfs_exec(root, cmd, null_mut(), cancel, &mut status, &mut out, error);
    glib::g_free(cmd.cast());
    (ok != 0).then_some(out)
}

/// # Safety
/// As remote_search_parse_lines(); `cancel` NULL or a GCancellable; `cut`
/// a location; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn remote_search_files(root: *const c_char, query: *const c_char, opts: *const TextSearchOptions, ignored: Gboolean, keep: Option<KeepFunc>, keep_data: *mut c_void, cancel: *mut c_void, stats: *mut TextSearchStats, cut: *mut Gboolean, error: *mut *mut c_void) -> *mut GPtrArray {
    *cut = 0;
    let Some(out) = exec(root, remote_search_grep_command(query, opts, ignored), cancel, error) else { return null_mut() };
    let mut len = 0;
    let data = g_bytes_get_data(out, &mut len) as *const c_char;
    *cut = (len >= MAX_OUTPUT) as Gboolean;
    let data = if data.is_null() { c"".as_ptr() } else { data };
    let refs = remote_search_parse_lines(root, data, len, query, opts, keep, keep_data, stats);
    g_bytes_unref(out);
    refs
}

/// # Safety
/// `root` is a C string; `cancel` NULL or a GCancellable; `truncated` NULL
/// or a location; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn remote_search_all_files(root: *const c_char, max: c_uint, cancel: *mut c_void, truncated: *mut Gboolean, error: *mut *mut c_void) -> *mut GPtrArray {
    let Some(out) = exec(root, remote_search_list_command(0), cancel, error) else { return null_mut() };
    let mut len = 0;
    let data = g_bytes_get_data(out, &mut len) as *const c_char;
    let data = if data.is_null() { c"".as_ptr() } else { data };
    let files = remote_search_parse_list(root, data, len, None, null_mut(), max, truncated);
    g_bytes_unref(out);
    files
}
