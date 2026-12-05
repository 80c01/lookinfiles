//! ctags backend of code navigation (src/code/code_tags.h)
//!
//! The tables whose iteration order shows (files, names, the files to
//! re-tag) are GHashTables changed by the same calls as the C did, so that
//! searches with a limit, lookups and the cache file keep their order.

use crate::glib::{self, cstr, hash_table_pairs, GHashTable, GHashTableIter, GPtrArray, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};

const CACHE_HEADER: &[u8] = b"LOOKIN-TAGS 1";
/// CODE_SYM_N_KINDS
const SYM_N_KINDS: c_uint = 12;
const SYM_FUNCTION: c_int = 0;
const SYM_METHOD: c_int = 1;
const SYM_MACRO: c_int = 2;
const SYM_TYPE: c_int = 3;
const SYM_CLASS: c_int = 4;
const SYM_VARIABLE: c_int = 5;
const SYM_CONSTANT: c_int = 6;
const SYM_FIELD: c_int = 7;
const SYM_MODULE: c_int = 8;
const SYM_TARGET: c_int = 9;
// GSubprocessFlags
const STDIN_PIPE: c_int = 1 << 0;
const STDOUT_PIPE: c_int = 1 << 2;
const STDERR_SILENCE: c_int = 1 << 5;

/// CodeSymbol (code_symbol.h)
#[repr(C)]
pub struct CodeSymbol {
    pub(crate) name: *mut c_char,
    pub(crate) kind: c_int,
    pub(crate) declaration: Gboolean,
    pub(crate) line: c_int,
    pub(crate) column: c_int,
    pub(crate) text: *mut c_char,
    pub(crate) signature: *mut c_char,
}

/// CodeTagsHit (code_tags.h)
#[repr(C)]
pub struct CodeTagsHit {
    pub(crate) path: *mut c_char,
    pub(crate) symbol: *mut CodeSymbol,
}

extern "C" {
    fn code_symbol_new(name: *const c_char, name_len: usize, kind: c_int, declaration: Gboolean, line: c_int, column: c_int, line_text: *const c_char, line_len: usize) -> *mut c_void;
    fn code_symbol_copy(sym: *const CodeSymbol) -> *mut CodeSymbol;
    fn code_symbol_free(sym: *mut c_void);
    fn code_symbol_kind_in(kind: c_int, kinds: c_uint) -> Gboolean;
    fn json_value_parse(text: *const c_char, len: usize, error: *mut *mut c_void) -> *mut c_void;
    fn json_value_free(value: *mut c_void);
    fn json_value_get(value: *const c_void, key: *const c_char) -> *const c_void;
    fn json_value_dup_string(value: *const c_void) -> *mut c_char;
    fn json_value_get_number(value: *const c_void) -> f64;
    fn g_hash_table_iter_remove(iter: *mut GHashTableIter);
    fn g_hash_table_iter_steal(iter: *mut GHashTableIter);
    fn g_hash_table_remove_all(table: *mut GHashTable);
    fn g_hash_table_contains(table: *mut GHashTable, key: *const c_void) -> Gboolean;
    fn g_ascii_strtoll(s: *const c_char, end: *mut *mut c_char, base: c_uint) -> i64;
    fn atoi(s: *const c_char) -> c_int;
    fn g_path_get_dirname(path: *const c_char) -> *mut c_char;
    fn g_mkdir_with_parents(path: *const c_char, mode: c_int) -> c_int;
    fn g_file_get_contents(path: *const c_char, contents: *mut *mut c_char, len: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn g_file_set_contents(path: *const c_char, contents: *const c_char, len: isize, error: *mut *mut c_void) -> Gboolean;
    fn g_find_program_in_path(program: *const c_char) -> *mut c_char;
    fn g_subprocess_launcher_new(flags: c_int) -> *mut c_void;
    fn g_subprocess_launcher_spawnv(launcher: *mut c_void, argv: *const *const c_char, error: *mut *mut c_void) -> *mut c_void;
    fn g_subprocess_communicate(proc: *mut c_void, stdin: *mut c_void, cancellable: *mut c_void, stdout: *mut *mut c_void, stderr: *mut *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_subprocess_get_if_exited(proc: *mut c_void) -> Gboolean;
    fn g_subprocess_get_exit_status(proc: *mut c_void) -> c_int;
    fn g_object_unref(object: *mut c_void);
    fn g_bytes_new(data: *const c_void, size: usize) -> *mut c_void;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_clear_error(error: *mut *mut c_void);
}

// --- Program ---

/// The output of program arg, None when it fails
fn run_capture(program: &[u8], arg: &str) -> Option<Vec<u8>> {
    let out = std::process::Command::new(glib::path_from_bytes(program)).arg(arg).stderr(std::process::Stdio::null()).output().ok()?;
    out.status.success().then_some(out.stdout)
}

/// Path of a Universal Ctags with JSON output in PATH, checked once
#[no_mangle]
pub extern "C" fn code_tags_program() -> *const c_char {
    static PROGRAM: OnceLock<Option<CString>> = OnceLock::new();
    let found = PROGRAM.get_or_init(|| {
        for name in [c"ctags", c"universal-ctags", c"ctags-universal"] {
            // SAFETY: a C string; GLib returns a new string or NULL
            let Some(path) = (unsafe { glib::take(g_find_program_in_path(name.as_ptr())) }) else {
                continue;
            };
            let has = |out: &[u8], what: &[u8]| out.windows(what.len()).any(|w| w == what);
            let universal = run_capture(&path, "--version").is_some_and(|v| has(glib::until_nul(&v), b"Universal Ctags"));
            if universal && run_capture(&path, "--list-features").is_some_and(|f| has(glib::until_nul(&f), b"json")) {
                return Some(glib::cstring(&path));
            }
        }
        None
    });
    found.as_ref().map_or(null(), |p| p.as_ptr())
}

// --- Parsing ---

/// Kind of a ctags kind name and whether it is a declaration; None for
/// kinds that are not symbols
fn map_kind(kind: Option<&[u8]>) -> Option<(c_int, bool)> {
    const SKIP: [&[u8]; 22] = [
        b"header", b"label", b"parameter", b"local", b"file", b"filename", b"import", b"include", b"using", b"chapter",
        b"section", b"subsection", b"subsubsection", b"heading1", b"heading2", b"heading3", b"anchor", b"unknown",
        b"argument", b"macroparam", b"condition", b"key",
    ];
    const MAP: [(&[u8], c_int, bool); 41] = [
        (b"function", SYM_FUNCTION, false),
        (b"func", SYM_FUNCTION, false),
        (b"subroutine", SYM_FUNCTION, false),
        (b"procedure", SYM_FUNCTION, false),
        (b"prototype", SYM_FUNCTION, true),
        (b"subroutineDeclaration", SYM_FUNCTION, true),
        (b"method", SYM_METHOD, false),
        (b"singletonMethod", SYM_METHOD, false),
        (b"accessor", SYM_METHOD, false),
        (b"methodSpec", SYM_METHOD, true),
        (b"macro", SYM_MACRO, false),
        (b"define", SYM_MACRO, false),
        (b"typedef", SYM_TYPE, false),
        (b"struct", SYM_TYPE, false),
        (b"union", SYM_TYPE, false),
        (b"enum", SYM_TYPE, false),
        (b"type", SYM_TYPE, false),
        (b"alias", SYM_TYPE, false),
        (b"typealias", SYM_TYPE, false),
        (b"trait", SYM_TYPE, false),
        (b"talias", SYM_TYPE, false),
        (b"class", SYM_CLASS, false),
        (b"interface", SYM_CLASS, false),
        (b"object", SYM_CLASS, false),
        (b"protocol", SYM_CLASS, false),
        (b"record", SYM_CLASS, false),
        (b"enumerator", SYM_CONSTANT, false),
        (b"enumConstant", SYM_CONSTANT, false),
        (b"constant", SYM_CONSTANT, false),
        (b"const", SYM_CONSTANT, false),
        (b"member", SYM_FIELD, false),
        (b"field", SYM_FIELD, false),
        (b"property", SYM_FIELD, false),
        (b"attribute", SYM_FIELD, false),
        (b"variable", SYM_VARIABLE, false),
        (b"var", SYM_VARIABLE, false),
        (b"externvar", SYM_VARIABLE, true),
        (b"namespace", SYM_MODULE, false),
        (b"module", SYM_MODULE, false),
        (b"package", SYM_MODULE, false),
        (b"target", SYM_TARGET, false),
    ];
    let kind = kind?;
    if SKIP.contains(&kind) {
        return None;
    }
    Some(MAP.iter().find(|m| m.0 == kind).map_or((SYM_VARIABLE, false), |m| (m.1, m.2)))
}

/// The source line from a ctags pattern "/^line$/"
fn pattern_text(pattern: Option<&[u8]>) -> Vec<u8> {
    let Some(mut s) = pattern else {
        return Vec::new();
    };
    if s.len() >= 2 && s[0] == b'/' && s[s.len() - 1] == b'/' {
        s = &s[1..s.len() - 1];
    }
    if s.first() == Some(&b'^') {
        s = &s[1..];
    }
    if s.last() == Some(&b'$') {
        s = &s[..s.len() - 1];
    }
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'\\' && i + 1 < s.len() && matches!(s[i + 1], b'/' | b'\\' | b'$' | b'^') {
            i += 1;
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

/// json_value_dup_string() of a member, None when it is missing
fn member_string(obj: *const c_void, key: &CStr) -> Option<Vec<u8>> {
    // SAFETY: a parsed JSON value and a C string
    unsafe {
        let v = json_value_get(obj, key.as_ptr());
        if v.is_null() {
            None
        } else {
            glib::take(json_value_dup_string(v))
        }
    }
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Byte index of name as a whole word in text, 0 when not found
fn name_column(text: &[u8], name: &[u8]) -> c_int {
    let n = name.len();
    let mut p = 0;
    while p + n <= text.len() {
        if &text[p..p + n] == name {
            let before = p == 0 || !(is_word(text[p - 1]) || text[p - 1] == b'$');
            let after = p + n == text.len() || !is_word(text[p + n]);
            if before && after {
                return p as c_int;
            }
        }
        p += 1;
    }
    0
}

/// The signature of a tag: "type name(args)", "name(args)" or "type name"
fn tag_signature(name: &[u8], signature: Option<Vec<u8>>, typeref: Option<Vec<u8>>) -> Option<Vec<u8>> {
    // typeref: "typename:int *", or "struct:Name" ("struct:__anon12" when unnamed)
    let type_name = typeref.map(|t| {
        let colon = t.iter().position(|&c| c == b':');
        if let Some(rest) = t.strip_prefix(b"typename:") {
            rest.to_vec()
        } else if let Some(c) = colon.filter(|&c| t[c + 1..].starts_with(b"__anon")) {
            t[..c].to_vec()
        } else if let Some(c) = colon {
            [&t[..c], b" ", &t[c + 1..]].concat()
        } else {
            t
        }
    });
    match (signature, type_name) {
        (Some(sig), Some(ty)) => Some([&ty[..], b" ", name, &sig].concat()),
        (Some(sig), None) => Some([name, &sig].concat()),
        (None, Some(ty)) => Some([&ty[..], b" ", name].concat()),
        (None, None) => None,
    }
}

fn parse_line(line: &[u8]) -> Option<(Vec<u8>, *mut CodeSymbol)> {
    if line.first() != Some(&b'{') {
        return None;
    }
    // SAFETY: line.len() bytes at the pointer
    let obj = unsafe { json_value_parse(line.as_ptr().cast(), line.len(), null_mut()) };
    if obj.is_null() {
        return None;
    }
    let result = (|| {
        let kind = member_string(obj, c"kind");
        let name = member_string(obj, c"name").filter(|n| !n.is_empty())?;
        let file = member_string(obj, c"path")?;
        // SAFETY: a parsed JSON value
        let line_v = unsafe { json_value_get(obj, c"line".as_ptr()) };
        if member_string(obj, c"_type").as_deref() != Some(b"tag") || line_v.is_null() {
            return None;
        }
        let (k, decl) = map_kind(kind.as_deref())?;
        if name.starts_with(b"__anon") {
            return None;
        }
        let text = pattern_text(member_string(obj, c"pattern").as_deref());
        // (gint) of the number, minus 1 as the C int wrapped
        // SAFETY: a JSON value
        let lineno = glib::c_int_of(unsafe { json_value_get_number(line_v) }).wrapping_sub(1);
        // SAFETY: the pointers hold their lengths
        let sym = unsafe { code_symbol_new(name.as_ptr().cast(), name.len(), k, decl as Gboolean, lineno.max(0), name_column(&text, &name), text.as_ptr().cast(), text.len()) }.cast::<CodeSymbol>();
        if let Some(sig) = tag_signature(&name, member_string(obj, c"signature"), member_string(obj, c"typeref")) {
            // SAFETY: a new symbol
            unsafe { (*sym).signature = glib::strdup(&sig) };
        }
        Some((file, sym))
    })();
    // SAFETY: parsed above
    unsafe { json_value_free(obj) };
    result
}

/// # Safety
/// `line` holds len bytes (or is NULL); `path` and `sym` can be written.
#[no_mangle]
pub unsafe extern "C" fn code_tags_parse_line(line: *const c_char, len: usize, path: *mut *mut c_char, sym: *mut *mut CodeSymbol) -> Gboolean {
    *path = null_mut();
    *sym = null_mut();
    if line.is_null() || len == 0 {
        return 0;
    }
    match parse_line(std::slice::from_raw_parts(line.cast(), len)) {
        Some((file, s)) => {
            *path = glib::strdup(&file);
            *sym = s;
            1
        }
        None => 0,
    }
}

// --- Index ---

struct TagFile {
    mtime: i64,
    size: i64,
    symbols: Vec<*mut CodeSymbol>,
}

impl TagFile {
    fn new_raw(mtime: i64, size: i64) -> *mut c_void {
        Box::into_raw(Box::new(TagFile { mtime, size, symbols: Vec::new() })).cast()
    }
}

impl Drop for TagFile {
    fn drop(&mut self) {
        for &s in &self.symbols {
            // SAFETY: the symbols are ours
            unsafe { code_symbol_free(s.cast()) };
        }
    }
}

unsafe extern "C" fn tag_file_free(p: *mut c_void) {
    drop(Box::from_raw(p.cast::<TagFile>()));
}

/// A symbol under its name: the path is a key of the files table, the
/// symbol is owned by its TagFile
struct TagRef {
    path: *const c_char,
    symbol: *mut CodeSymbol,
}

unsafe extern "C" fn refs_free(p: *mut c_void) {
    drop(Box::from_raw(p.cast::<Vec<TagRef>>()));
}

struct Inner {
    /// path -> TagFile
    files: *mut GHashTable,
    /// name (of a symbol) -> Vec<TagRef>, rebuilt when dirty
    names: *mut GHashTable,
    names_dirty: bool,
}

pub struct CodeTagsIndex {
    program: Option<CString>,
    cache_path: Option<CString>,
    inner: Mutex<Inner>,
}

fn str_table(key_free: Option<glib::GDestroyNotify>, value_free: Option<glib::GDestroyNotify>) -> *mut GHashTable {
    // SAFETY: GLib's string hash and equality
    unsafe { glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, key_free, value_free) }
}

/// Fields of the cache file are tab-separated: no tab or newline inside
fn cache_field(s: *const c_char) -> Vec<u8> {
    // SAFETY: NULL or a C string of the index
    unsafe { cstr(s) }.unwrap_or_default().iter().map(|&c| if matches!(c, b'\t' | b'\n' | b'\r') { b' ' } else { c }).collect()
}

fn load_cache(index: &CodeTagsIndex, inner: &mut Inner) {
    let Some(cache) = &index.cache_path else {
        return;
    };
    let mut data = null_mut();
    let mut len = 0;
    // SAFETY: a C string; GLib returns the contents (NUL-terminated)
    if unsafe { g_file_get_contents(cache.as_ptr(), &mut data, &mut len, null_mut()) } == 0 {
        return;
    }
    // SAFETY: from g_file_get_contents()
    let data = unsafe { glib::take(data) }.unwrap_or_default();
    // g_strsplit() of a C string: the text stops at a NUL, "" has no line
    let text = glib::until_nul(&data);
    if text.is_empty() {
        return;
    }
    let mut lines = text.split(|&c| c == b'\n');
    if lines.next() != Some(CACHE_HEADER) {
        return;
    }
    let mut current: *mut TagFile = null_mut();
    for line in lines {
        let f: Vec<CString> = if line.is_empty() { Vec::new() } else { line.splitn(8, |&c| c == b'\t').map(glib::cstring).collect() };
        if f.len() == 4 && f[0].as_bytes() == b"F" {
            // SAFETY: C strings
            let (mtime, size) = unsafe { (g_ascii_strtoll(f[1].as_ptr(), null_mut(), 10), g_ascii_strtoll(f[2].as_ptr(), null_mut(), 10)) };
            let file = TagFile::new_raw(mtime, size);
            current = file.cast();
            // SAFETY: the table owns the key and the TagFile
            unsafe { glib::g_hash_table_replace(inner.files, glib::strdup(f[3].as_bytes()).cast(), file) };
        } else if f.len() == 8 && f[0].as_bytes() == b"S" && !current.is_null() {
            let (name, text) = (f[5].as_bytes(), f[6].as_bytes());
            // SAFETY: C strings; current is in the table
            unsafe {
                let sym = code_symbol_new(name.as_ptr().cast(), name.len(), atoi(f[1].as_ptr()), (atoi(f[2].as_ptr()) != 0) as Gboolean, atoi(f[3].as_ptr()), atoi(f[4].as_ptr()), text.as_ptr().cast(), text.len()).cast::<CodeSymbol>();
                if !f[7].as_bytes().is_empty() {
                    (*sym).signature = glib::strdup(f[7].as_bytes());
                }
                (*current).symbols.push(sym);
            }
        }
    }
    inner.names_dirty = true;
}

fn save_cache(index: &CodeTagsIndex, inner: &Inner) {
    let Some(cache) = &index.cache_path else {
        return;
    };
    let mut out = CACHE_HEADER.to_vec();
    out.push(b'\n');
    // SAFETY: the table is not changed meanwhile; its values are TagFiles
    for (key, value) in unsafe { hash_table_pairs(inner.files) } {
        let f = unsafe { &*value.cast::<TagFile>() };
        out.extend_from_slice(format!("F\t{}\t{}\t", f.mtime, f.size).as_bytes());
        out.extend_from_slice(&cache_field(key.cast()));
        out.push(b'\n');
        for &s in &f.symbols {
            // SAFETY: a symbol of the file
            let s = unsafe { &*s };
            out.extend_from_slice(format!("S\t{}\t{}\t{}\t{}\t", s.kind, (s.declaration != 0) as u8, s.line, s.column).as_bytes());
            // %s: a field stops at a NUL
            for (k, field) in [s.name, s.text, s.signature].into_iter().enumerate() {
                if k > 0 {
                    out.push(b'\t');
                }
                out.extend_from_slice(&cache_field(field));
            }
            out.push(b'\n');
        }
    }
    // SAFETY: C strings; GLib writes the file
    unsafe {
        let dir = g_path_get_dirname(cache.as_ptr());
        g_mkdir_with_parents(dir, 0o700);
        glib::g_free(dir.cast());
        g_file_set_contents(cache.as_ptr(), out.as_ptr().cast(), out.len() as isize, null_mut());
    }
}

/// # Safety
/// `program` and `cache_path` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn code_tags_index_new(program: *const c_char, cache_path: *const c_char) -> *mut CodeTagsIndex {
    let index = Box::new(CodeTagsIndex {
        program: cstr(program).map(glib::cstring),
        cache_path: cstr(cache_path).map(glib::cstring),
        inner: Mutex::new(Inner { files: str_table(Some(glib::g_free), Some(tag_file_free)), names: str_table(None, Some(refs_free)), names_dirty: false }),
    });
    {
        let mut inner = index.inner.lock().unwrap_or_else(|e| e.into_inner());
        load_cache(&index, &mut inner);
    }
    Box::into_raw(index)
}

/// # Safety
/// `index` is NULL or from code_tags_index_new().
#[no_mangle]
pub unsafe extern "C" fn code_tags_index_free(index: *mut CodeTagsIndex) {
    if index.is_null() {
        return;
    }
    let index = Box::from_raw(index);
    let inner = index.inner.into_inner().unwrap_or_else(|e| e.into_inner());
    glib::g_hash_table_destroy(inner.names);
    glib::g_hash_table_destroy(inner.files);
}

/// Run ctags on paths; the tags by file (path -> TagFile), None on failure
unsafe fn run_ctags(program: &CStr, paths: &[*mut c_void], stats: *mut GHashTable, cancellable: *mut c_void) -> Option<*mut GHashTable> {
    let launcher = g_subprocess_launcher_new(STDIN_PIPE | STDOUT_PIPE | STDERR_SILENCE);
    let args: [&CStr; 11] = [
        program,
        c"--output-format=json",
        c"--fields=+nKSset",
        c"--pattern-length-limit=0",
        c"--kinds-C=+px",
        c"--kinds-C++=+px",
        c"--sort=no",
        c"-f",
        c"-",
        c"-L",
        c"-",
    ];
    let mut argv: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
    argv.push(null());
    let mut err = null_mut();
    let proc = g_subprocess_launcher_spawnv(launcher, argv.as_ptr(), &mut err);
    g_object_unref(launcher);
    if proc.is_null() {
        g_clear_error(&mut err);
        return None;
    }
    let mut list = Vec::new();
    for &p in paths {
        list.extend_from_slice(cstr(p.cast()).unwrap_or_default());
        list.push(b'\n');
    }
    let input = g_bytes_new(list.as_ptr().cast(), list.len());
    let mut output = null_mut();
    let ok = g_subprocess_communicate(proc, input, cancellable, &mut output, null_mut(), &mut err) != 0 && g_subprocess_get_if_exited(proc) != 0 && g_subprocess_get_exit_status(proc) == 0;
    g_clear_error(&mut err);
    g_bytes_unref(input);
    g_object_unref(proc);
    if !ok || output.is_null() {
        if !output.is_null() {
            g_bytes_unref(output);
        }
        return None;
    }
    let result = str_table(Some(glib::g_free), Some(tag_file_free));
    for &p in paths {
        let st = glib::g_hash_table_lookup(stats, p).cast::<i64>();
        let (mtime, size) = if st.is_null() { (0, 0) } else { (*st, *st.add(1)) };
        glib::g_hash_table_insert(result, glib::g_strdup(p.cast()).cast(), TagFile::new_raw(mtime, size));
    }
    let mut len = 0;
    let data = g_bytes_get_data(output, &mut len);
    let data = if len == 0 { &[][..] } else { std::slice::from_raw_parts(data.cast::<u8>(), len) };
    for line in data.split(|&c| c == b'\n').filter(|l| !l.is_empty()) {
        if let Some((path, sym)) = parse_line(line) {
            let path = glib::cstring(&path);
            let f = glib::g_hash_table_lookup(result, path.as_ptr().cast()).cast::<TagFile>();
            if f.is_null() {
                code_symbol_free(sym.cast());
            } else {
                (*f).symbols.push(sym);
            }
        }
    }
    g_bytes_unref(output);
    Some(result)
}

/// st_mtime of g_stat(): whole seconds since the epoch
#[cfg(unix)]
fn mtime_seconds(meta: &std::fs::Metadata) -> i64 {
    std::os::unix::fs::MetadataExt::mtime(meta)
}

/// st_mtime of g_stat(): whole seconds since the epoch
#[cfg(not(unix))]
fn mtime_seconds(meta: &std::fs::Metadata) -> i64 {
    match meta.modified().map(|t| t.duration_since(std::time::UNIX_EPOCH)) {
        Ok(Ok(d)) => d.as_secs() as i64,
        Ok(Err(e)) => -(e.duration().as_secs_f64().ceil() as i64),
        Err(_) => 0,
    }
}

/// # Safety
/// `index` is NULL or an index, `files` NULL or an array of C strings,
/// `cancellable` NULL or a GCancellable.
#[no_mangle]
pub unsafe extern "C" fn code_tags_index_update(index: *mut CodeTagsIndex, files: *mut GPtrArray, cancellable: *mut c_void) -> Gboolean {
    if index.is_null() || files.is_null() {
        return 0;
    }
    let index = &*index;
    let Some(program) = &index.program else {
        return 0;
    };
    // Stat outside the lock
    let wanted = str_table(None, Some(glib::g_free));
    for &p in glib::ptr_array_items::<c_void>(files) {
        let Ok(meta) = std::fs::metadata(glib::path_from_bytes(cstr(p.cast()).unwrap_or_default())) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let v = glib::g_malloc0(2 * std::mem::size_of::<i64>()).cast::<i64>();
        *v = mtime_seconds(&meta);
        *v.add(1) = meta.len() as i64;
        glib::g_hash_table_insert(wanted, p, v.cast());
    }
    let mut inner = index.inner.lock().unwrap_or_else(|e| e.into_inner());
    let mut changed = false;
    // Files gone from the project
    let mut it = GHashTableIter::new();
    glib::g_hash_table_iter_init(&mut it, inner.files);
    let (mut key, mut value) = (null_mut(), null_mut());
    while glib::g_hash_table_iter_next(&mut it, &mut key, &mut value) != 0 {
        if g_hash_table_contains(wanted, key) == 0 {
            g_hash_table_iter_remove(&mut it);
            changed = true;
        }
    }
    let mut stale = Vec::new();
    for (key, value) in hash_table_pairs(wanted) {
        let st = value.cast::<i64>();
        let f = glib::g_hash_table_lookup(inner.files, key).cast::<TagFile>();
        if f.is_null() || (*f).mtime != *st || (*f).size != *st.add(1) {
            stale.push(key);
        }
    }
    let mut ok = true;
    if !stale.is_empty() {
        match run_ctags(program, &stale, wanted, cancellable) {
            None => ok = false,
            Some(fresh) => {
                glib::g_hash_table_iter_init(&mut it, fresh);
                while glib::g_hash_table_iter_next(&mut it, &mut key, &mut value) != 0 {
                    g_hash_table_iter_steal(&mut it);
                    glib::g_hash_table_replace(inner.files, key, value);
                }
                glib::g_hash_table_destroy(fresh);
                changed = true;
            }
        }
    }
    if changed {
        inner.names_dirty = true;
        save_cache(index, &inner);
    }
    drop(inner);
    glib::g_hash_table_destroy(wanted);
    ok as Gboolean
}

fn rebuild_names(inner: &mut Inner) {
    if !inner.names_dirty {
        return;
    }
    // SAFETY: the tables are the index's; names' keys are names of the
    // symbols of files, its values Vec<TagRef>
    unsafe {
        g_hash_table_remove_all(inner.names);
        for (key, value) in hash_table_pairs(inner.files) {
            for &s in &(*value.cast::<TagFile>()).symbols {
                let mut refs = glib::g_hash_table_lookup(inner.names, (*s).name.cast()).cast::<Vec<TagRef>>();
                if refs.is_null() {
                    refs = Box::into_raw(Box::new(Vec::new()));
                    glib::g_hash_table_insert(inner.names, (*s).name.cast(), refs.cast());
                }
                (*refs).push(TagRef { path: key.cast(), symbol: s });
            }
        }
    }
    inner.names_dirty = false;
}

unsafe extern "C" fn hit_free(p: *mut c_void) {
    let h = p.cast::<CodeTagsHit>();
    glib::g_free((*h).path.cast());
    code_symbol_free((*h).symbol.cast());
    glib::g_free(p);
}

unsafe fn add_hit(out: *mut GPtrArray, r: &TagRef) {
    let h = glib::g_malloc0(std::mem::size_of::<CodeTagsHit>()).cast::<CodeTagsHit>();
    (*h).path = glib::g_strdup(r.path);
    (*h).symbol = code_symbol_copy(r.symbol);
    glib::g_ptr_array_add(out, h.cast());
}

/// # Safety
/// `index` is NULL or an index, `name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn code_tags_index_lookup(index: *mut CodeTagsIndex, name: *const c_char) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(hit_free));
    if index.is_null() || name.is_null() {
        return out;
    }
    let mut inner = (*index).inner.lock().unwrap_or_else(|e| e.into_inner());
    rebuild_names(&mut inner);
    let refs = glib::g_hash_table_lookup(inner.names, name.cast()).cast::<Vec<TagRef>>();
    if !refs.is_null() {
        for r in &*refs {
            add_hit(out, r);
        }
    }
    out
}

/// g_ascii_strncasecmp(key, low, strlen(low)) == 0
fn has_prefix_nocase(key: &[u8], low: &[u8]) -> bool {
    key.len() >= low.len() && key[..low.len()].eq_ignore_ascii_case(low)
}

/// # Safety
/// `index` is NULL or an index, `prefix` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn code_tags_index_search(index: *mut CodeTagsIndex, prefix: *const c_char, kinds: c_uint, limit: c_uint) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(hit_free));
    let Some(prefix) = cstr(prefix) else {
        return out;
    };
    if index.is_null() {
        return out;
    }
    let mut inner = (*index).inner.lock().unwrap_or_else(|e| e.into_inner());
    rebuild_names(&mut inner);
    let mut n = 0;
    'names: for (key, value) in hash_table_pairs(inner.names) {
        if n >= limit {
            break;
        }
        if !has_prefix_nocase(cstr(key.cast()).unwrap_or_default(), prefix) {
            continue;
        }
        for r in &*value.cast::<Vec<TagRef>>() {
            if n >= limit {
                break 'names;
            }
            if code_symbol_kind_in((*r.symbol).kind, kinds) != 0 {
                add_hit(out, r);
                n += 1;
            }
        }
    }
    out
}

/// # Safety
/// `index` is NULL or an index, `prefix` NULL or a C string, `skip_paths`
/// NULL or a GHashTable of C strings, `counts` NULL or CODE_SYM_N_KINDS
/// entries.
#[no_mangle]
pub unsafe extern "C" fn code_tags_index_count(index: *mut CodeTagsIndex, prefix: *const c_char, skip_paths: *mut GHashTable, counts: *mut c_uint) -> c_uint {
    let Some(prefix) = cstr(prefix) else {
        return 0;
    };
    if index.is_null() {
        return 0;
    }
    let mut total = 0;
    let mut inner = (*index).inner.lock().unwrap_or_else(|e| e.into_inner());
    rebuild_names(&mut inner);
    for (key, value) in hash_table_pairs(inner.names) {
        if !has_prefix_nocase(cstr(key.cast()).unwrap_or_default(), prefix) {
            continue;
        }
        for r in &*value.cast::<Vec<TagRef>>() {
            if !skip_paths.is_null() && g_hash_table_contains(skip_paths, r.path.cast()) != 0 {
                continue;
            }
            let kind = (*r.symbol).kind as c_uint;
            if !counts.is_null() && kind < SYM_N_KINDS {
                *counts.add(kind as usize) += 1;
            }
            total += 1;
        }
    }
    total
}

/// # Safety
/// `index` is NULL or an index; `files` and `symbols` NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn code_tags_index_stats(index: *mut CodeTagsIndex, files: *mut c_uint, symbols: *mut c_uint) {
    let (mut nf, mut ns) = (0, 0);
    if !index.is_null() {
        let inner = (*index).inner.lock().unwrap_or_else(|e| e.into_inner());
        nf = glib::g_hash_table_size(inner.files);
        for (_, value) in hash_table_pairs(inner.files) {
            ns += (*value.cast::<TagFile>()).symbols.len() as c_uint;
        }
    }
    if !files.is_null() {
        *files = nf;
    }
    if !symbols.is_null() {
        *symbols = ns;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        assert_eq!(pattern_text(Some(b"/^int f(void) \\/\\/ x$/")), b"int f(void) // x");
        assert_eq!(pattern_text(None), b"");
        assert_eq!(pattern_text(Some(b"/")), b"/");
    }

    #[test]
    fn columns() {
        assert_eq!(name_column(b"int foo, foobar; foo", b"foo"), 4);
        assert_eq!(name_column(b"$foo foo", b"foo"), 5);
        assert_eq!(name_column(b"x", b"y"), 0);
    }

    #[test]
    fn signatures() {
        assert_eq!(tag_signature(b"f", Some(b"(int a)".to_vec()), Some(b"typename:int *".to_vec())).unwrap(), b"int * f(int a)");
        assert_eq!(tag_signature(b"v", None, Some(b"struct:__anon3".to_vec())).unwrap(), b"struct v");
        assert_eq!(tag_signature(b"v", None, Some(b"struct:S".to_vec())).unwrap(), b"struct S v");
    }
}
