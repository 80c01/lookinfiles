//! code_tags: ctags JSON lines, and the per-project index with its cache
//! when Universal Ctags is installed (skipped otherwise).

use crate::support::code_types::*;
use crate::support::{borrowed, cstr, set_contents, skip, tmp_dir, Suite};
use lookin::code::code_index::code_index_find;
use lookin::code::code_symbol::LANG_C;
use lookin::code::code_tags::{CodeTagsIndex, code_tags_index_free, code_tags_index_lookup, code_tags_index_new, code_tags_program, code_tags_index_search, code_tags_index_stats, code_tags_index_update, code_tags_parse_line};
use lookin::glib::{ptr_array_items, GPtrArray};
use std::ffi::{c_char, CString};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "code_tags",
    display: false,
    cases: &[("parse_function", parse_function), ("parse_kinds", parse_kinds), ("index", index)],
    ..Suite::BASE
};

/// The symbol of a line (NULL when none) and the path it set
fn parse(line: &str, path: &mut *mut c_char) -> *mut CodeSymbol {
    let mut sym: *mut CodeSymbol = null_mut();
    // SAFETY: line holds line.len() bytes; path and sym are valid locations
    let ok = unsafe { code_tags_parse_line(line.as_ptr().cast(), line.len(), path, (&mut sym as *mut *mut CodeSymbol).cast()) };
    assert_eq!(ok != 0, !sym.is_null());
    sym
}

fn free_sym(s: *mut CodeSymbol) {
    // SAFETY: a symbol handed over
    unsafe { lookin::glib::box_free::<CodeSymbol>(s.cast()) };
}

fn free_path(path: &mut *mut c_char) {
    // SAFETY: NULL or a g_malloc'd path
    unsafe { glib::ffi::g_free((*path).cast()) };
    *path = null_mut();
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string alive while the case reads it
    unsafe { borrowed(p) }
}

fn parse_function() {
    let mut path = null_mut();
    let sym = parse(
        concat!(
            "{\"_type\": \"tag\", \"name\": \"append\", \"path\": \"/p/src/a.c\", ",
            "\"pattern\": \"/^static void append(JumpList* list, gint line) {$/\", \"line\": 38, ",
            "\"typeref\": \"typename:void\", \"kind\": \"function\", ",
            "\"signature\": \"(JumpList * list,gint line)\", \"end\": 48}"
        ),
        &mut path,
    );
    assert!(!sym.is_null());
    // SAFETY: a symbol handed over
    let sy = unsafe { &*sym };
    assert_eq!(s(path), Some("/p/src/a.c"));
    assert_eq!(sy.name.to_str().ok(), Some("append"));
    assert_eq!(sy.kind, CODE_SYM_FUNCTION);
    assert!(!sy.declaration);
    assert_eq!(sy.line, 37);
    assert_eq!(sy.column, 12);
    assert_eq!(sy.text.to_str().ok(), Some("static void append(JumpList* list, gint line) {"));
    assert_eq!(sy.signature.as_deref().and_then(|c| c.to_str().ok()), Some("void append(JumpList * list,gint line)"));
    free_sym(sym);
    free_path(&mut path);
}

fn parse_kinds() {
    let mut path = null_mut();
    let sym = parse(
        "{\"_type\": \"tag\", \"name\": \"run\", \"path\": \"a.h\", \"pattern\": \"/^void run(void);$/\", \"line\": 3, \"kind\": \"prototype\"}",
        &mut path,
    );
    // SAFETY: a symbol handed over
    unsafe {
        assert_eq!((*sym).kind, CODE_SYM_FUNCTION);
        assert!((*sym).declaration);
    }
    free_sym(sym);
    free_path(&mut path);
    // Escaped slashes and a member with a type
    let sym = parse(
        concat!(
            "{\"_type\": \"tag\", \"name\": \"items\", \"path\": \"a.c\", ",
            "\"pattern\": \"/^    GArray* items;  \\\\/* list *\\\\/$/\", \"line\": 6, ",
            "\"typeref\": \"typename:GArray *\", \"kind\": \"member\", \"scope\": \"JumpList\"}"
        ),
        &mut path,
    );
    // SAFETY: a symbol handed over
    let sy = unsafe { &*sym };
    assert_eq!(sy.kind, CODE_SYM_FIELD);
    assert_eq!(sy.text.to_str().ok(), Some("GArray* items;  /* list */"));
    assert_eq!(sy.signature.as_deref().and_then(|c| c.to_str().ok()), Some("GArray * items"));
    assert_eq!(sy.column, 12);
    free_sym(sym);
    free_path(&mut path);
    // Not symbols: pseudo tags, headers, anonymous structs, garbage
    assert!(parse("{\"_type\": \"ptag\", \"name\": \"JSON_OUTPUT_VERSION\"}", &mut path).is_null());
    assert!(parse("{\"_type\": \"tag\", \"name\": \"stdio.h\", \"path\": \"a.c\", \"line\": 1, \"kind\": \"header\"}", &mut path).is_null());
    assert!(parse("{\"_type\": \"tag\", \"name\": \"__anon1a2b\", \"path\": \"a.c\", \"line\": 1, \"kind\": \"struct\"}", &mut path).is_null());
    assert!(parse("not json", &mut path).is_null());
    assert!(path.is_null());
}

fn unref(a: *mut GPtrArray) {
    // SAFETY: an array the case owns
    unsafe { glib::ffi::g_ptr_array_unref(a.cast()) };
}

fn hits<'a>(a: *mut GPtrArray) -> Vec<&'a CodeTagsHit> {
    // SAFETY: an array of CodeTagsHit alive while the case reads it
    unsafe { ptr_array_items::<CodeTagsHit>(a).iter().map(|&h| &*h).collect() }
}

fn lookup(idx: *mut CodeTagsIndex, name: &str) -> *mut GPtrArray {
    let n = cstr(name);
    // SAFETY: a live index, a C string
    unsafe { code_tags_index_lookup(idx, n.as_ptr()) }
}

fn search(idx: *mut CodeTagsIndex, prefix: &str, kinds: u32, limit: u32) -> *mut GPtrArray {
    let p = cstr(prefix);
    // SAFETY: a live index, a C string
    unsafe { code_tags_index_search(idx, p.as_ptr(), kinds, limit) }
}

fn update(idx: *mut CodeTagsIndex, files: *mut glib::ffi::GPtrArray) -> bool {
    // SAFETY: a live index, an array of paths
    unsafe { code_tags_index_update(idx, files.cast(), null_mut()) != 0 }
}

fn stats(idx: *mut CodeTagsIndex) -> (u32, u32) {
    let (mut nf, mut ns) = (0, 0);
    // SAFETY: a live index
    unsafe { code_tags_index_stats(idx, &mut nf, &mut ns) };
    (nf, ns)
}

fn index() {
    let program = code_tags_program();
    if program.is_null() {
        skip("Universal Ctags is not installed");
        return;
    }
    let root = tmp_dir("code_tags_XXXXXX");
    let a = root.join("a.c");
    let h = root.join("a.h");
    let cache = root.join("cache").join("index.tags");
    set_contents(&a, "#include \"a.h\"\nint total(int n)\n{\n    return n;\n}\n");
    set_contents(&h, "int total(int n);\nextern int verbose;\n");
    let (a_c, h_c, cache_c): (CString, CString, CString) =
        (cstr(a.to_str().unwrap()), cstr(h.to_str().unwrap()), cstr(cache.to_str().unwrap()));
    // SAFETY: the arrays and strings live until the end of the case
    unsafe {
        let files = glib::ffi::g_ptr_array_new();
        glib::ffi::g_ptr_array_add(files, a_c.as_ptr() as *mut _);
        glib::ffi::g_ptr_array_add(files, h_c.as_ptr() as *mut _);

        let idx = code_tags_index_new(program, cache_c.as_ptr());
        assert!(update(idx, files));
        let r = lookup(idx, "total");
        assert_eq!(hits(r).len(), 2);
        unref(r);
        let r = lookup(idx, "verbose");
        let v = hits(r);
        assert_eq!(v.len(), 1);
        assert!((*v[0].symbol).declaration);
        unref(r);
        let r = search(idx, "TOT", CODE_SYM_KINDS_ALL, 10);
        assert_eq!(hits(r).len(), 2);
        unref(r);
        // Only the kinds asked for: total is a function, verbose a variable
        let r = search(idx, "", kind_bit(CODE_SYM_VARIABLE), 10);
        let v = hits(r);
        assert_eq!(v.len(), 1);
        assert_eq!((*v[0].symbol).name.to_str().ok(), Some("verbose"));
        unref(r);
        assert!(cache.exists());

        // A changed file is tagged again (size changes)
        set_contents(&a, "#include \"a.h\"\nint total(int n)\n{\n    return n;\n}\nint grand_total;\n");
        assert!(update(idx, files));
        let r = lookup(idx, "grand_total");
        assert_eq!(hits(r).len(), 1);
        unref(r);
        code_tags_index_free(idx);

        // The cache brings the tags back in a new session
        let idx = code_tags_index_new(program, cache_c.as_ptr());
        let (nf, _) = stats(idx);
        assert_eq!(nf, 2);
        let r = lookup(idx, "grand_total");
        assert_eq!(hits(r).len(), 1);
        unref(r);

        // code_index with the tags: same ranking as the scanners; an unsaved
        // buffer is scanned instead of its file
        let mut q = CodeQuery {
            name: c"total".as_ptr(),
            lang: LANG_C,
            declaration: 0,
            origin_path: a_c.as_ptr(),
            texts: null_mut(),
            tags: idx,
        };
        let qp = &q as *const CodeQuery;
        let m = code_index_find(qp.cast(), files.cast(), null_mut(), null_mut());
        let ms: Vec<&CodeMatch> = ptr_array_items::<CodeMatch>(m).iter().map(|&x| &*x).collect();
        assert_eq!(ms.len(), 2);
        assert_eq!(s(ms[0].path), a.to_str());
        assert!(!(*ms[0].symbol).declaration);
        unref(m);
        let texts = glib::ffi::g_hash_table_new(Some(glib::ffi::g_str_hash), Some(glib::ffi::g_str_equal));
        glib::ffi::g_hash_table_insert(texts, a_c.as_ptr() as *mut _, c"\n\nint total(int n) { return 0; }\n".as_ptr() as *mut _);
        q.texts = texts;
        let qp = &q as *const CodeQuery;
        let m = code_index_find(qp.cast(), files.cast(), null_mut(), null_mut());
        let ms: Vec<&CodeMatch> = ptr_array_items::<CodeMatch>(m).iter().map(|&x| &*x).collect();
        assert_eq!(ms.len(), 2);
        assert_eq!((*ms[0].symbol).line, 2);
        unref(m);
        glib::ffi::g_hash_table_destroy(texts);

        // A removed file leaves the index
        glib::ffi::g_ptr_array_remove(files, h_c.as_ptr() as *mut _);
        assert!(update(idx, files));
        let (nf, _) = stats(idx);
        assert_eq!(nf, 1);
        code_tags_index_free(idx);
        glib::ffi::g_ptr_array_free(files, 1);
    }
    let _ = std::fs::remove_dir_all(&root);
}
