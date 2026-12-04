//! The pieces of a deep search on a remote machine
//! (src/search/deep_search_remote.h)

use crate::glib::{self, cstr, strdup, Gboolean, GHashTable, GPtrArray};
use crate::search::deep_query::{DeepQuery, TextSearchOptions};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

extern "C" {
    fn text_matcher_new(query: *const c_char, opts: *const TextSearchOptions) -> *mut c_void;
    fn text_matcher_free(tm: *mut c_void);
    fn text_matcher_search_text(tm: *mut c_void, path: *const c_char, first_line: c_int, text: *const c_char, len: usize, out: *mut GPtrArray) -> Gboolean;
    fn code_reference_free(r: *mut c_void);
    fn g_ptr_array_set_size(array: *mut GPtrArray, length: c_int);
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

/// DeepRemoteEntry
#[repr(C)]
pub struct DeepRemoteEntry {
    pub type_: c_char,
    pub size: u64,
    pub mtime: i64,
    pub rel: *const c_char,
}

/// DeepRemoteMatch
#[repr(C)]
pub struct DeepRemoteMatch {
    pub count: c_uint,
    pub more: Gboolean,
    pub line: c_int,
    pub column: c_int,
    pub length: c_int,
    pub text: *mut c_char,
}

/// # Safety
/// `q` points to a DeepQuery.
#[no_mangle]
pub unsafe extern "C" fn deep_remote_find_command(q: *const DeepQuery) -> *mut c_char {
    let q = &*q;
    // First a record of the folder itself ('r'): it could be read
    let mut s = String::from("printf 'r 0 0 .\\0'; find \"$PWD\" -mindepth 1");
    if q.max_depth > 0 {
        s += &format!(" -maxdepth {}", q.max_depth);
    }
    if q.one_filesystem != 0 {
        s += " -xdev";
    }
    s += " \\( -path /proc -o -path /sys -o -path /dev";
    if q.hidden == 0 {
        s += " -o -name '.*'";
    }
    s += " \\) -prune -o -printf '%y %s %T@ %P\\0' 2>/dev/null; exit 0";
    strdup(s.as_bytes())
}

/// # Safety
/// `record` is NULL or a C string; `e` points to a DeepRemoteEntry.
#[no_mangle]
pub unsafe extern "C" fn deep_remote_parse_entry(record: *const c_char, e: *mut DeepRemoteEntry) -> Gboolean {
    *e = DeepRemoteEntry { type_: 0, size: 0, mtime: 0, rel: std::ptr::null() };
    let Some(r) = cstr(record) else { return 0 };
    if r.len() < 2 || r[1] != b' ' {
        return 0;
    }
    (*e).type_ = r[0] as c_char;
    let (size, used) = glib::ascii_strtoull(&r[2..], 10);
    (*e).size = size;
    let end = 2 + used;
    if r.get(end) != Some(&b' ') {
        return 0;
    }
    // "1700000000.123": the seconds
    let (mtime, used) = glib::ascii_strtoll(&r[end + 1..]);
    (*e).mtime = mtime;
    let end = end + 1 + used;
    let Some(sp) = r[end..].iter().position(|&c| c == b' ') else { return 0 };
    let rel = end + sp + 1;
    if rel >= r.len() {
        return 0;
    }
    (*e).rel = record.add(rel);
    1
}

/// # Safety
/// `data` is NULL or a DeepRemoteMatch.
#[no_mangle]
pub unsafe extern "C" fn deep_remote_match_free(data: *mut c_void) {
    let Some(m) = (data as *mut DeepRemoteMatch).as_ref() else { return };
    glib::g_free(m.text.cast());
    glib::g_free(data);
}

/// # Safety
/// `data` holds len bytes; `query` a C string; `opts` TextSearchOptions.
#[no_mangle]
pub unsafe extern "C" fn deep_remote_parse_matches(data: *const c_char, len: usize, query: *const c_char, opts: *const TextSearchOptions, max_count: c_uint) -> *mut GHashTable {
    let out = glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), Some(deep_remote_match_free));
    let tm = text_matcher_new(query, opts);
    if tm.is_null() {
        return out;
    }
    let d: &[u8] = if len == 0 { &[] } else { std::slice::from_raw_parts(data.cast(), len) };
    let refs = glib::g_ptr_array_new_with_free_func(Some(code_reference_free));
    // The matches by path, as the table holds them
    let mut found: HashMap<&[u8], *mut DeepRemoteMatch> = HashMap::new();
    let mut p = 0;
    while p < d.len() {
        let Some(nl) = d[p..].iter().position(|&c| c == b'\n').map(|i| p + i) else { break }; // cut short
        let start = p;
        p = nl + 1;
        let Some(nul) = d[start..nl].iter().position(|&c| c == 0).map(|i| start + i) else { continue };
        let path = &d[start..nul];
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
        let mut m = found.get(path).copied().unwrap_or(null_mut());
        if !m.is_null() && (*m).more != 0 {
            continue;
        }
        g_ptr_array_set_size(refs, 0);
        text_matcher_search_text(tm, data.add(start), line - 1, data.add(q), nl - q, refs);
        let r: &[*mut CodeReference] = glib::ptr_array_items(refs);
        let Some(&first) = r.first() else { continue };
        if m.is_null() {
            m = glib::g_malloc0(std::mem::size_of::<DeepRemoteMatch>()) as *mut DeepRemoteMatch;
            (*m).line = (*first).line;
            (*m).column = (*first).column;
            (*m).length = (*first).length;
            (*m).text = glib::g_strdup((*first).text);
            glib::g_hash_table_insert(out, glib::g_strdup(data.add(start)).cast(), m.cast());
            found.insert(path, m);
        }
        (*m).count = (*m).count.wrapping_add(r.len() as c_uint);
        if (*m).count >= max_count {
            (*m).count = max_count;
            (*m).more = 1;
        }
    }
    glib::g_ptr_array_unref(refs);
    text_matcher_free(tm);
    out
}
