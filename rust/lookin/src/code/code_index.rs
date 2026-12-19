//! Built-in code index (code/code_index.rs)

use crate::code::code_scan::code_scan_text;
use crate::code::code_tags::{CodeSymbol, CodeTagsIndex};
use crate::glib::{self, cstr, hash_table_pairs, GHashTable, GPtrArray, Gboolean};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;
use crate::code::code_symbol::{
    code_is_word_char, code_lang_family, code_lang_from_name, code_symbol_kind_in,
    code_text_has_word,
};
use crate::git::git_utils::{find_git_root, list_files_by_kind};

pub const CODE_INDEX_MAX_FILES: c_uint = 20000;

const MAX_FILES: c_uint = 20000;
const MAX_BYTES: usize = 96 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_REFERENCES: c_uint = 5000;
/// CODE_SYM_N_KINDS
const SYM_N_KINDS: usize = 12;
const LANG_NONE: c_int = 0;
// GFileTest
const TEST_IS_SYMLINK: c_int = 1 << 1;
const TEST_IS_DIR: c_int = 1 << 2;

/// CodeIndexKeepFunc
type KeepFunc = unsafe extern "C" fn(rel: *const c_char, data: *mut c_void) -> Gboolean;

extern "C" {
    fn g_canonicalize_filename(path: *const c_char, relative_to: *const c_char) -> *mut c_char;
    fn g_file_test(path: *const c_char, test: c_int) -> Gboolean;
    fn g_path_get_dirname(path: *const c_char) -> *mut c_char;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_dir_open(path: *const c_char, flags: c_uint, error: *mut *mut c_void) -> *mut c_void;
    fn g_dir_read_name(dir: *mut c_void) -> *const c_char;
    fn g_dir_close(dir: *mut c_void);
    fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> Gboolean;
    fn g_file_get_contents(path: *const c_char, contents: *mut *mut c_char, len: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn g_hash_table_contains(table: *mut GHashTable, key: *const c_void) -> Gboolean;
    fn g_ptr_array_set_size(array: *mut GPtrArray, len: c_int);
    fn g_utf8_validate(text: *const c_char, len: isize, end: *mut *const c_char) -> Gboolean;
}

/// CodeMatch (code_index.rs)
#[repr(C)]
pub struct CodeMatch {
    pub(crate) path: *mut c_char,
    pub(crate) symbol: *mut CodeSymbol,
}

/// CodeQuery (code_index.rs)
#[repr(C)]
pub struct CodeQuery {
    pub(crate) name: *const c_char,
    pub(crate) lang: c_int,
    pub(crate) declaration: Gboolean,
    pub(crate) origin_path: *const c_char,
    pub(crate) texts: *mut GHashTable,
    pub(crate) tags: *mut CodeTagsIndex,
}

/// CodeReference (code_index.rs)
#[repr(C)]
pub struct CodeReference {
    pub path: *mut c_char,
    pub line: c_int,
    pub column: c_int,
    pub length: c_int,
    pub text: *mut c_char,
}

/// The paths of an array of C strings
///
/// # Safety
/// `files` is an array of C strings, alive while the result is.
unsafe fn path_list<'a>(files: *mut GPtrArray) -> Vec<&'a [u8]> {
    glib::ptr_array_items::<c_char>(files).iter().map(|&f| cstr(f).unwrap_or_default()).collect()
}

/// NULL or a GCancellable, borrowed
///
/// # Safety
/// `cancellable` is NULL or a GCancellable.
unsafe fn tags_cancel(cancellable: *mut c_void) -> Option<gtk4::gio::Cancellable> {
    gtk4::glib::translate::from_glib_none(cancellable.cast::<gtk4::gio::ffi::GCancellable>())
}

fn cancelled(cancellable: *mut c_void) -> bool {
    // SAFETY: NULL or a GCancellable
    unsafe { g_cancellable_is_cancelled(cancellable) != 0 }
}

/// g_path_get_dirname()
unsafe fn dirname(path: *const c_char) -> Vec<u8> {
    glib::take(g_path_get_dirname(path)).unwrap_or_default()
}

/// # Safety
/// `path` is NULL or a C string.
pub unsafe extern "C" fn code_index_project_root(path: *const c_char) -> *mut c_char {
    if cstr(path).map_or(true, |p| p.is_empty()) {
        return null_mut();
    }
    let canon = g_canonicalize_filename(path, std::ptr::null());
    let dir = if g_file_test(canon, TEST_IS_DIR) != 0 { glib::g_strdup(canon) } else { g_path_get_dirname(canon) };
    glib::g_free(canon.cast());
    if let Some(root) = find_git_root(cstr(dir).unwrap_or_default()) {
        glib::g_free(dir.cast());
        return glib::strdup(&root);
    }
    dir
}

/// Which files are listed
struct Listing {
    /// CODE_LANG_NONE: every file
    family: c_int,
    /// Also the files git ignores, hidden and build folders
    ignored: bool,
    keep: Option<KeepFunc>,
    keep_data: *mut c_void,
    max_files: c_uint,
}

unsafe fn kept(l: &Listing, rel: *const c_char) -> bool {
    if l.family != LANG_NONE {
        let lang = code_lang_from_name(crate::glib::cstr(rel).unwrap_or_default());
        if lang == LANG_NONE || code_lang_family(lang) != l.family {
            return false;
        }
    }
    l.keep.map_or(true, |keep| keep(rel, l.keep_data) != 0)
}

/// Where the files of list_files_by_kind() go
struct GitTarget<'a> {
    root: *const c_char,
    l: &'a Listing,
    out: *mut GPtrArray,
    cancellable: *mut c_void,
    truncated: *mut Gboolean,
}

/// Add root/rel when it is kept; false when the file limit is hit
unsafe fn on_git_file(t: &GitTarget, rel: *const c_char) -> bool {
    if cancelled(t.cancellable) {
        return false;
    }
    if kept(t.l, rel) {
        if (*t.out).len >= t.l.max_files {
            if !t.truncated.is_null() {
                *t.truncated = 1;
            }
            return false;
        }
        glib::g_ptr_array_add(t.out, g_build_filename(t.root, rel, std::ptr::null::<c_char>()).cast());
    }
    true
}

fn skipped_dir(name: &[u8], ignored: bool) -> bool {
    const SKIP: [&[u8]; 9] = [b"node_modules", b"build", b"target", b"dist", b"out", b"__pycache__", b"venv", b"vendor", b"_build"];
    if name == b".git" {
        return true;
    }
    if ignored {
        return false;
    }
    name.first() == Some(&b'.') || SKIP.contains(&name)
}

/// Directory walk under root; FALSE when the file limit is hit
unsafe fn walk(root: &[u8], dir: *const c_char, depth: c_int, l: &Listing, out: *mut GPtrArray, cancellable: *mut c_void, truncated: *mut Gboolean) -> bool {
    if depth > 12 || cancelled(cancellable) {
        return true;
    }
    let d = g_dir_open(dir, 0, null_mut());
    if d.is_null() {
        return true;
    }
    let mut go_on = true;
    while go_on {
        let name = g_dir_read_name(d);
        if name.is_null() {
            break;
        }
        let full = g_build_filename(dir, name, std::ptr::null::<c_char>());
        if g_file_test(full, TEST_IS_SYMLINK) != 0 {
            // Symbolic links are not followed (loops)
        } else if g_file_test(full, TEST_IS_DIR) != 0 {
            if !skipped_dir(cstr(name).unwrap_or_default(), l.ignored) {
                go_on = walk(root, full, depth + 1, l, out, cancellable, truncated);
            }
        } else {
            // full relative to root, without the separators after it (C
            // could step past the end of a path shorter than root)
            let mut rel = full.add(root.len().min(cstr(full).unwrap_or_default().len()));
            while *rel == b'/' as c_char || *rel == b'\\' as c_char {
                rel = rel.add(1);
            }
            if kept(l, rel) {
                if (*out).len >= l.max_files {
                    if !truncated.is_null() {
                        *truncated = 1;
                    }
                    go_on = false;
                } else {
                    glib::g_ptr_array_add(out, glib::g_strdup(full).cast());
                }
            }
        }
        glib::g_free(full.cast());
    }
    g_dir_close(d);
    go_on
}

/// Files of l.family (CODE_LANG_NONE: all) under root
unsafe fn list_files(root: *const c_char, l: &Listing, cancellable: *mut c_void, truncated: *mut Gboolean) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
    if !truncated.is_null() {
        *truncated = 0;
    }
    let Some(root_b) = cstr(root) else {
        return out;
    };
    let git_root = find_git_root(root_b);
    let in_git = git_root.as_deref() == Some(root_b);
    let mut listed = false;
    if in_git {
        let t = GitTarget { root, l, out, cancellable, truncated };
        listed = list_files_by_kind(root_b, l.ignored, &mut |rel, _kind| {
            let rel = glib::cstring(rel);
            on_git_file(&t, rel.as_ptr())
        });
    }
    if !listed {
        g_ptr_array_set_size(out, 0);
        walk(root_b, root, 0, l, out, cancellable, truncated);
    }
    out
}

/// # Safety
/// `root` is NULL or a C string, `cancellable` NULL or a GCancellable,
/// `truncated` NULL or writable.
pub unsafe extern "C" fn code_index_project_files(root: *const c_char, family: c_int, cancellable: *mut c_void, truncated: *mut Gboolean) -> *mut GPtrArray {
    if family == LANG_NONE {
        if !truncated.is_null() {
            *truncated = 0;
        }
        return glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
    }
    let l = Listing { family, ignored: false, keep: None, keep_data: null_mut(), max_files: MAX_FILES };
    list_files(root, &l, cancellable, truncated)
}

/// # Safety
/// As code_index_project_files().
pub unsafe extern "C" fn code_index_all_files(root: *const c_char, cancellable: *mut c_void, truncated: *mut Gboolean) -> *mut GPtrArray {
    code_index_some_files(root, 0, None, null_mut(), MAX_FILES, cancellable, truncated)
}

/// # Safety
/// As code_index_project_files(); keep is called with keep_data.
pub unsafe extern "C" fn code_index_some_files(root: *const c_char, ignored: Gboolean, keep: Option<KeepFunc>, keep_data: *mut c_void, max_files: c_uint, cancellable: *mut c_void, truncated: *mut Gboolean) -> *mut GPtrArray {
    let l = Listing { family: LANG_NONE, ignored: ignored != 0, keep, keep_data, max_files };
    list_files(root, &l, cancellable, truncated)
}

/// # Safety
/// `m` is NULL or a CodeMatch.
pub unsafe extern "C" fn code_match_free(m: *mut CodeMatch) {
    if m.is_null() {
        return;
    }
    glib::g_free((*m).path.cast());
    glib::box_free::<CodeSymbol>((*m).symbol.cast());
    glib::g_free(m.cast());
}

unsafe extern "C" fn match_free(p: *mut c_void) {
    code_match_free(p.cast());
}

unsafe fn new_match(path: *const c_char, sym: *mut CodeSymbol) -> *mut CodeMatch {
    let m = glib::g_malloc0(std::mem::size_of::<CodeMatch>()).cast::<CodeMatch>();
    (*m).path = glib::g_strdup(path);
    (*m).symbol = sym;
    m
}

struct Ranked {
    m: *mut CodeMatch,
    /// 0: the kind wanted, 1: the other one
    tier: c_int,
    /// 0: origin file, 1: its directory, 2: elsewhere
    locality: c_int,
}

unsafe fn compare_ranked(x: &Ranked, y: &Ranked) -> Ordering {
    x.tier
        .cmp(&y.tier)
        .then(x.locality.cmp(&y.locality))
        .then_with(|| cstr((*x.m).path).cmp(&cstr((*y.m).path)))
        .then_with(|| (*(*x.m).symbol).line.cmp(&(*(*y.m).symbol).line))
}

/// The text of a file: an open buffer (texts), else the file when it is
/// regular and not too large. Err(()) when it is larger than the budget.
enum Text {
    Buffer(*const c_char, usize),
    File(*mut c_char, usize),
    Skip,
}

unsafe fn read_text(texts: *mut GHashTable, path: *const c_char, budget: usize) -> Result<Text, ()> {
    let text = if texts.is_null() { null_mut() } else { glib::g_hash_table_lookup(texts, path.cast()) };
    if !text.is_null() {
        let len = cstr(text.cast()).unwrap_or_default().len();
        return Ok(Text::Buffer(text.cast(), len));
    }
    let Ok(meta) = std::fs::metadata(glib::path_from_bytes(cstr(path).unwrap_or_default())) else {
        return Ok(Text::Skip);
    };
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return Ok(Text::Skip);
    }
    if meta.len() as usize > budget {
        return Err(());
    }
    let (mut data, mut len) = (null_mut(), 0);
    if g_file_get_contents(path, &mut data, &mut len, null_mut()) == 0 {
        return Ok(Text::Skip);
    }
    Ok(Text::File(data, len))
}

impl Text {
    fn get(&self) -> Option<(*const c_char, usize)> {
        match *self {
            Text::Buffer(p, n) => Some((p, n)),
            Text::File(p, n) => Some((p, n)),
            Text::Skip => None,
        }
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        if let Text::File(p, _) = *self {
            // SAFETY: from g_file_get_contents()
            unsafe { glib::g_free(p.cast()) };
        }
    }
}

unsafe fn locality_of(q: &CodeQuery, path: *const c_char, origin_dir: Option<&[u8]>) -> c_int {
    if !q.origin_path.is_null() && cstr(path) == cstr(q.origin_path) {
        return 0;
    }
    if origin_dir == Some(&dirname(path)[..]) {
        1
    } else {
        2
    }
}

unsafe fn add_ranked(q: &CodeQuery, ranked: &mut Vec<Ranked>, path: *const c_char, sym: *mut CodeSymbol, locality: c_int) {
    let tier = if (*sym).declaration == (q.declaration != 0) { 0 } else { 1 };
    ranked.push(Ranked { m: new_match(path, sym), tier, locality });
}

/// The symbols of the symbols array, which no longer frees them
/// The symbols scanned in len bytes at t (NULL: none), each boxed
unsafe fn take_symbols(t: *const c_char, len: usize, lang: c_int, only: Option<&[u8]>) -> Vec<*mut CodeSymbol> {
    if t.is_null() {
        return Vec::new();
    }
    let text = std::slice::from_raw_parts(t.cast::<u8>(), len);
    code_scan_text(text, lang, only).into_iter().map(|s| glib::box_into_ptr(s).cast()).collect()
}

/// Scan one file (or its open buffer) for the name; FALSE when the byte
/// budget is spent
unsafe fn scan_file(q: &CodeQuery, path: *const c_char, ranked: &mut Vec<Ranked>, origin_dir: Option<&[u8]>, budget: &mut usize) -> bool {
    let Ok(text) = read_text(q.texts, path, *budget) else {
        return false;
    };
    let Some((t, len)) = text.get() else {
        return true;
    };
    *budget -= (*budget).min(len);
    let mut lang = code_lang_from_name(crate::glib::cstr(path).unwrap_or_default());
    if lang == LANG_NONE {
        lang = q.lang;
    }
    let locality = locality_of(q, path, origin_dir);
    for sym in take_symbols(t, len, lang, crate::glib::cstr(q.name)) {
        add_ranked(q, ranked, path, sym, locality);
    }
    true
}

/// # Safety
/// `query` is NULL or a CodeQuery, `files` NULL or an array of C strings,
/// `cancellable` NULL or a GCancellable, `truncated` NULL or writable.
pub unsafe extern "C" fn code_index_find(query: *const CodeQuery, mut files: *mut GPtrArray, cancellable: *mut c_void, truncated: *mut Gboolean) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(match_free));
    if !truncated.is_null() {
        *truncated = 0;
    }
    let Some(q) = query.as_ref() else {
        return out;
    };
    if cstr(q.name).map_or(true, |n| n.is_empty()) {
        return out;
    }
    let mut ranked = Vec::new();
    let origin_dir = (!q.origin_path.is_null()).then(|| dirname(q.origin_path));
    let origin_dir = origin_dir.as_deref();
    let mut budget = MAX_BYTES;
    if !q.tags.is_null() && !files.is_null() && (*q.tags).update(&path_list(files), tags_cancel(cancellable).as_ref()) {
        // ctags: indexed files from the index, open buffers and the rest scanned
        let listed: HashSet<&[u8]> = glib::ptr_array_items::<c_char>(files).iter().map(|&f| cstr(f).unwrap_or_default()).collect();
        for h in (*q.tags).lookup(cstr(q.name).unwrap_or_default()) {
            let path = h.path.as_ptr();
            if !q.texts.is_null() && g_hash_table_contains(q.texts, path.cast()) != 0 {
                continue;
            }
            add_ranked(q, &mut ranked, path, glib::box_into_ptr(h.symbol).cast(), locality_of(q, path, origin_dir));
        }
        let origin = cstr(q.origin_path);
        if !q.texts.is_null() {
            for (key, _) in hash_table_pairs(q.texts) {
                let k = cstr(key.cast());
                if (origin.is_some() && k == origin) || listed.contains(k.unwrap_or_default()) {
                    scan_file(q, key.cast(), &mut ranked, origin_dir, &mut budget);
                }
            }
        }
        if let Some(o) = origin {
            if !listed.contains(o) && (q.texts.is_null() || g_hash_table_contains(q.texts, q.origin_path.cast()) == 0) {
                scan_file(q, q.origin_path, &mut ranked, origin_dir, &mut budget);
            }
        }
        files = null_mut(); // nothing more to scan
    } else if !q.origin_path.is_null() {
        scan_file(q, q.origin_path, &mut ranked, origin_dir, &mut budget);
    }
    if !files.is_null() {
        for &path in glib::ptr_array_items::<c_char>(files) {
            if cancelled(cancellable) {
                break;
            }
            if !q.origin_path.is_null() && cstr(path) == cstr(q.origin_path) {
                continue;
            }
            if !scan_file(q, path, &mut ranked, origin_dir, &mut budget) {
                if !truncated.is_null() {
                    *truncated = 1;
                }
                break;
            }
        }
    }
    ranked.sort_by(|a, b| compare_ranked(a, b));
    for r in ranked {
        glib::g_ptr_array_add(out, r.m.cast());
    }
    out
}

// --- References ---

/// # Safety
/// `r` is NULL or a CodeReference.
pub unsafe extern "C" fn code_reference_free(r: *mut CodeReference) {
    if r.is_null() {
        return;
    }
    glib::g_free((*r).path.cast());
    glib::g_free((*r).text.cast());
    glib::g_free(r.cast());
}

unsafe extern "C" fn reference_free(p: *mut c_void) {
    code_reference_free(p.cast());
}

fn word_byte(lang: c_int, b: u8) -> bool {
    b >= 0x80 || code_is_word_char(lang, b as u32)
}

/// The line text of a reference: up to a NUL (g_strndup()), tabs and CR
/// as spaces, valid UTF-8
fn reference_text(line: &[u8]) -> *mut c_char {
    let raw: Vec<u8> = glib::until_nul(line).iter().map(|&c| if c == b'\t' || c == b'\r' { b' ' } else { c }).collect();
    let raw = glib::cstring(&raw);
    // SAFETY: a C string
    unsafe {
        if g_utf8_validate(raw.as_ptr(), -1, null_mut()) != 0 {
            glib::strdup(raw.as_bytes())
        } else {
            glib::g_utf8_make_valid(raw.as_ptr(), -1)
        }
    }
}

/// Occurrences of name in one text; FALSE when the limit is reached
unsafe fn references_in(path: *const c_char, text: &[u8], name: &[u8], lang: c_int, out: &mut Vec<*mut CodeReference>) -> bool {
    let n = name.len();
    let end = text.len();
    let mut line: c_int = 0;
    let mut line_start = 0;
    let mut p = 0;
    while p + n <= end {
        let mut hit = None;
        let mut q = p;
        while q + n <= end {
            if text[q] == b'\n' {
                line += 1;
                line_start = q + 1;
            } else if text[q] == name[0] && &text[q..q + n] == name && (q == 0 || !word_byte(lang, text[q - 1])) && (q + n == end || !word_byte(lang, text[q + n])) {
                hit = Some(q);
                break;
            }
            q += 1;
        }
        let Some(hit) = hit else {
            break;
        };
        if out.len() >= MAX_REFERENCES as usize {
            return false;
        }
        let ll = text[line_start..].iter().position(|&c| c == b'\n').unwrap_or(end - line_start);
        let r = glib::g_malloc0(std::mem::size_of::<CodeReference>()).cast::<CodeReference>();
        (*r).path = glib::g_strdup(path);
        (*r).line = line;
        (*r).column = (hit - line_start) as c_int;
        // Untrimmed text (columns must stay right)
        (*r).text = reference_text(&text[line_start..line_start + ll]);
        out.push(r);
        p = hit + n;
    }
    true
}

unsafe fn compare_refs(x: *const CodeReference, y: *const CodeReference, origin: Option<&[u8]>) -> Ordering {
    let (xp, yp) = (cstr((*x).path), cstr((*y).path));
    let xo = origin.is_some() && xp == origin;
    let yo = origin.is_some() && yp == origin;
    yo.cmp(&xo).then(xp.cmp(&yp)).then((*x).line.cmp(&(*y).line)).then((*x).column.cmp(&(*y).column))
}

/// # Safety
/// `name` and `origin_path` are NULL or C strings, `texts` NULL or a table
/// of C strings, `files` NULL or an array of C strings, `cancellable` NULL
/// or a GCancellable, `truncated` NULL or writable.
pub unsafe extern "C" fn code_index_references(name: *const c_char, lang: c_int, origin_path: *const c_char, texts: *mut GHashTable, files: *mut GPtrArray, cancellable: *mut c_void, truncated: *mut Gboolean) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(reference_free));
    if !truncated.is_null() {
        *truncated = 0;
    }
    let Some(name_b) = cstr(name).filter(|n| !n.is_empty()) else {
        return out;
    };
    let origin = cstr(origin_path);
    let mut all: Vec<*const c_char> = Vec::new();
    if !origin_path.is_null() {
        all.push(origin_path);
    }
    if !files.is_null() {
        for &f in glib::ptr_array_items::<c_char>(files) {
            if origin.is_none() || cstr(f) != origin {
                all.push(f);
            }
        }
    }
    let mut refs = Vec::new();
    let mut budget = MAX_BYTES;
    for path in all {
        if cancelled(cancellable) {
            break;
        }
        let Ok(text) = read_text(texts, path, budget) else {
            if !truncated.is_null() {
                *truncated = 1;
            }
            break;
        };
        let Some((t, len)) = text.get() else {
            continue;
        };
        budget -= budget.min(len);
        let file_lang = code_lang_from_name(crate::glib::cstr(path).unwrap_or_default());
        let l = if file_lang != LANG_NONE { file_lang } else { lang };
        let bytes = if len == 0 { &[][..] } else { std::slice::from_raw_parts(t.cast::<u8>(), len) };
        let go_on = !code_text_has_word(bytes, cstr(name).unwrap_or_default(), l) || references_in(path, bytes, name_b, l, &mut refs);
        if !go_on {
            if !truncated.is_null() {
                *truncated = 1;
            }
            break;
        }
    }
    refs.sort_by(|&a, &b| compare_refs(a, b, origin));
    for r in refs {
        glib::g_ptr_array_add(out, r.cast());
    }
    out
}

// --- Workspace symbol search ---

struct SearchRanked {
    m: *mut CodeMatch,
    /// 0 = exact, 1 = prefix, 2 = substring
    rank: c_int,
}

fn match_query_rank(name: Option<&[u8]>, q_low: &[u8]) -> c_int {
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        return -1;
    };
    if q_low.is_empty() {
        return 1;
    }
    let low = name.to_ascii_lowercase();
    if low == q_low {
        0
    } else if low.starts_with(q_low) {
        1
    } else if low.windows(q_low.len()).any(|w| w == q_low) {
        2
    } else {
        -1
    }
}

unsafe fn cmp_search_ranked(x: &SearchRanked, y: &SearchRanked) -> Ordering {
    let (xs, ys) = (&*(*x.m).symbol, &*(*y.m).symbol);
    x.rank
        .cmp(&y.rank)
        .then_with(|| if xs.declaration != ys.declaration { if xs.declaration { Ordering::Greater } else { Ordering::Less } } else { Ordering::Equal })
        .then_with(|| xs.name.cmp(&ys.name))
        .then_with(|| cstr((*x.m).path).cmp(&cstr((*y.m).path)))
        .then(xs.line.cmp(&ys.line))
}

unsafe fn add_search_hit(ranked: &mut Vec<SearchRanked>, path: *const c_char, sym: *mut CodeSymbol, q_low: &[u8], kinds: c_uint, counts: *mut c_uint) {
    let rank = match_query_rank(Some((*sym).name.as_bytes()), q_low);
    let kind = (*sym).kind;
    if rank >= 0 && !counts.is_null() && (kind as c_uint as usize) < SYM_N_KINDS {
        *counts.add(kind as usize) += 1;
    }
    if rank < 0 || !code_symbol_kind_in(kind, kinds) {
        glib::box_free::<CodeSymbol>(sym.cast());
        return;
    }
    ranked.push(SearchRanked { m: new_match(path, sym), rank });
}

/// # Safety
/// `query` NULL or a C string, `tags` NULL or an index, `texts` NULL or a
/// table of C strings, `files` NULL or an array of C strings, `cancellable`
/// NULL or a GCancellable, `truncated` NULL or writable, `kind_counts` NULL
/// or CODE_SYM_N_KINDS entries.
pub unsafe extern "C" fn code_index_search_symbols(query: *const c_char, kinds: c_uint, lang: c_int, tags: *mut CodeTagsIndex, texts: *mut GHashTable, files: *mut GPtrArray, limit: c_uint, cancellable: *mut c_void, truncated: *mut Gboolean, kind_counts: *mut c_uint) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(match_free));
    if !truncated.is_null() {
        *truncated = 0;
    }
    if !kind_counts.is_null() {
        std::ptr::write_bytes(kind_counts, 0, SYM_N_KINDS);
    }
    if limit == 0 {
        return out;
    }
    let q_ptr = if query.is_null() { c"".as_ptr() } else { query };
    let q_low = cstr(q_ptr).unwrap_or_default().to_ascii_lowercase();
    let mut ranked = Vec::new();
    let mut budget = MAX_BYTES;

    let mut used_tags = false;
    if !tags.is_null() && !files.is_null() && (*tags).update(&path_list(files), tags_cancel(cancellable).as_ref()) {
        // ctags search by prefix (an empty prefix retrieves all up to the
        // cap); the counts cover every match, the hits only the cap
        let mut tag_counts = [0 as c_uint; SYM_N_KINDS];
        let prefix = cstr(q_ptr).unwrap_or_default();
        // SAFETY: NULL or the table of C strings of the caller
        let skip = |path: &std::ffi::CStr| !texts.is_null() && unsafe { g_hash_table_contains(texts, path.as_ptr().cast()) } != 0;
        let matching = (*tags).count(prefix, &skip, &mut tag_counts);
        let hits = (*tags).search(prefix, kinds, limit.wrapping_mul(4));
        if matching > 0 || q_low.is_empty() {
            used_tags = true;
            if !kind_counts.is_null() {
                for (k, &n) in tag_counts.iter().enumerate() {
                    *kind_counts.add(k) += n;
                }
            }
            for h in hits {
                if !texts.is_null() && g_hash_table_contains(texts, h.path.as_ptr().cast()) != 0 {
                    continue;
                }
                add_search_hit(&mut ranked, h.path.as_ptr(), glib::box_into_ptr(h.symbol).cast(), &q_low, kinds, null_mut());
            }
        }
    }

    let scan = |path: *const c_char, text: *const c_char, len: usize, ranked: &mut Vec<SearchRanked>| {
        let mut fl = code_lang_from_name(crate::glib::cstr(path).unwrap_or_default());
        if fl == LANG_NONE {
            fl = lang;
        }
        for sym in take_symbols(text, len, fl, None) {
            add_search_hit(ranked, path, sym, &q_low, kinds, kind_counts);
        }
    };
    if used_tags {
        // Also scan open buffers for unsaved symbols
        if !texts.is_null() {
            for (key, value) in hash_table_pairs(texts) {
                if cancelled(cancellable) {
                    break;
                }
                let len = cstr(value.cast()).unwrap_or_default().len();
                scan(key.cast(), value.cast(), len, &mut ranked);
            }
        }
    } else if !files.is_null() {
        for &path in glib::ptr_array_items::<c_char>(files) {
            if cancelled(cancellable) {
                break;
            }
            let Ok(text) = read_text(texts, path, budget) else {
                if !truncated.is_null() {
                    *truncated = 1;
                }
                break;
            };
            let Some((t, len)) = text.get() else {
                continue;
            };
            budget -= budget.min(len);
            scan(path, t, len, &mut ranked);
        }
    }

    ranked.sort_by(|a, b| cmp_search_ranked(a, b));
    for (i, r) in ranked.into_iter().enumerate() {
        if i < limit as usize {
            glib::g_ptr_array_add(out, r.m.cast());
        } else {
            code_match_free(r.m);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks() {
        assert_eq!(match_query_rank(Some(b"FooBar"), b"foobar"), 0);
        assert_eq!(match_query_rank(Some(b"FooBar"), b"foo"), 1);
        assert_eq!(match_query_rank(Some(b"FooBar"), b"bar"), 2);
        assert_eq!(match_query_rank(Some(b"FooBar"), b"baz"), -1);
        assert_eq!(match_query_rank(Some(b""), b""), -1);
        assert_eq!(match_query_rank(Some(b"x"), b""), 1);
    }

    #[test]
    fn skipped() {
        assert!(skipped_dir(b".git", true));
        assert!(skipped_dir(b".hidden", false));
        assert!(!skipped_dir(b".hidden", true));
        assert!(skipped_dir(b"node_modules", false));
        assert!(!skipped_dir(b"src", false));
    }
}
