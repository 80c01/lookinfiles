//! code_tags: ctags JSON lines, and the per-project index with its cache
//! when Universal Ctags is installed (skipped otherwise).

use crate::support::code_types::*;
use crate::support::{cstr, set_contents, skip, tmp_dir, Suite};
use lookin::code::code_index::code_index_find;
use lookin::code::code_symbol::LANG_C;
use lookin::code::code_tags::{code_tags_parse_line, code_tags_program, CodeTagsHit, CodeTagsIndex};
use lookin::glib::ptr_array_items;
use std::ffi::{c_char, CStr, CString};
use std::path::Path;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "code_tags",
    display: false,
    cases: &[("parse_function", parse_function), ("parse_kinds", parse_kinds), ("index", index), ("index_fake_ctags", index_fake_ctags)],
    ..Suite::BASE
};

/// The file and the symbol of a line (None when none)
fn parse(line: &str) -> Option<(String, CodeSymbol)> {
    code_tags_parse_line(line.as_bytes()).map(|(p, sym)| (String::from_utf8(p).unwrap(), sym))
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string alive while the case reads it
    unsafe { crate::support::borrowed(p) }
}

fn parse_function() {
    let (path, sy) = parse(
        concat!(
            "{\"_type\": \"tag\", \"name\": \"append\", \"path\": \"/p/src/a.c\", ",
            "\"pattern\": \"/^static void append(JumpList* list, gint line) {$/\", \"line\": 38, ",
            "\"typeref\": \"typename:void\", \"kind\": \"function\", ",
            "\"signature\": \"(JumpList * list,gint line)\", \"end\": 48}"
        ),
    )
    .expect("a symbol");
    assert_eq!(path, "/p/src/a.c");
    assert_eq!(sy.name.to_str().ok(), Some("append"));
    assert_eq!(sy.kind, CODE_SYM_FUNCTION);
    assert!(!sy.declaration);
    assert_eq!(sy.line, 37);
    assert_eq!(sy.column, 12);
    assert_eq!(sy.text.to_str().ok(), Some("static void append(JumpList* list, gint line) {"));
    assert_eq!(sy.signature.as_deref().and_then(|c| c.to_str().ok()), Some("void append(JumpList * list,gint line)"));
}

fn parse_kinds() {
    let (_, sym) = parse(
        "{\"_type\": \"tag\", \"name\": \"run\", \"path\": \"a.h\", \"pattern\": \"/^void run(void);$/\", \"line\": 3, \"kind\": \"prototype\"}",
    )
    .expect("a symbol");
    assert_eq!(sym.kind, CODE_SYM_FUNCTION);
    assert!(sym.declaration);
    // Escaped slashes and a member with a type
    let (_, sy) = parse(
        concat!(
            "{\"_type\": \"tag\", \"name\": \"items\", \"path\": \"a.c\", ",
            "\"pattern\": \"/^    GArray* items;  \\\\/* list *\\\\/$/\", \"line\": 6, ",
            "\"typeref\": \"typename:GArray *\", \"kind\": \"member\", \"scope\": \"JumpList\"}"
        ),
    )
    .expect("a symbol");
    assert_eq!(sy.kind, CODE_SYM_FIELD);
    assert_eq!(sy.text.to_str().ok(), Some("GArray* items;  /* list */"));
    assert_eq!(sy.signature.as_deref().and_then(|c| c.to_str().ok()), Some("GArray * items"));
    assert_eq!(sy.column, 12);
    // Not symbols: pseudo tags, headers, anonymous structs, garbage
    assert!(parse("{\"_type\": \"ptag\", \"name\": \"JSON_OUTPUT_VERSION\"}").is_none());
    assert!(parse("{\"_type\": \"tag\", \"name\": \"stdio.h\", \"path\": \"a.c\", \"line\": 1, \"kind\": \"header\"}").is_none());
    assert!(parse("{\"_type\": \"tag\", \"name\": \"__anon1a2b\", \"path\": \"a.c\", \"line\": 1, \"kind\": \"struct\"}").is_none());
    assert!(parse("not json").is_none());
}

fn names(hits: &[CodeTagsHit]) -> Vec<&str> {
    hits.iter().map(|h| h.symbol.name.to_str().unwrap()).collect()
}

/// A stand-in for Universal Ctags: the tags of a.c (grand_total when the
/// file has it) and a.h, as JSON lines, for the paths read on stdin
fn fake_ctags(dir: &Path) -> CString {
    let tag = |name: &str, kind: &str, line: u32, pattern: &str| {
        format!("echo '{{\"_type\": \"tag\", \"name\": \"{name}\", \"path\": \"'\"$p\"'\", \"pattern\": \"/^{pattern}$/\", \"line\": {line}, \"kind\": \"{kind}\"}}'")
    };
    let script = format!(
        "#!/bin/sh\nwhile read p; do\n  case \"$p\" in\n    *a.c) {}; if grep -q grand_total \"$p\"; then {}; fi;;\n    *a.h) {}; {};;\n  esac\ndone\n",
        tag("total", "function", 2, "int total(int n)"),
        tag("grand_total", "variable", 6, "int grand_total;"),
        tag("total", "prototype", 1, "int total(int n);"),
        tag("verbose", "externvar", 2, "extern int verbose;"),
    );
    let path = dir.join("fake-ctags");
    std::fs::write(&path, script).unwrap();
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    std::fs::set_permissions(&path, perms).unwrap();
    cstr(path.to_str().unwrap())
}

fn index() {
    let Some(program) = code_tags_program() else {
        skip("Universal Ctags is not installed");
        return;
    };
    index_with(program);
}

/// The index with a stand-in for ctags (run whether or not it is installed)
fn index_fake_ctags() {
    let dir = tmp_dir("code_tags_fake_XXXXXX");
    let program = fake_ctags(&dir);
    index_with(&program);
    let _ = std::fs::remove_dir_all(&dir);
}

fn index_with(program: &CStr) {
    let root = tmp_dir("code_tags_XXXXXX");
    let a = root.join("a.c");
    let h = root.join("a.h");
    let cache = root.join("cache").join("index.tags");
    set_contents(&a, "#include \"a.h\"\nint total(int n)\n{\n    return n;\n}\n");
    set_contents(&h, "int total(int n);\nextern int verbose;\n");
    let (a_c, h_c, cache_c): (CString, CString, CString) =
        (cstr(a.to_str().unwrap()), cstr(h.to_str().unwrap()), cstr(cache.to_str().unwrap()));
    let paths: Vec<&[u8]> = vec![a_c.to_bytes(), h_c.to_bytes()];
    let idx = CodeTagsIndex::new(Some(program), Some(cache_c.to_bytes()));
    assert!(idx.update(&paths, None));
    assert_eq!(idx.lookup(b"total").len(), 2);
    let v = idx.lookup(b"verbose");
    assert_eq!(v.len(), 1);
    assert!(v[0].symbol.declaration);
    assert_eq!(idx.search(b"TOT", CODE_SYM_KINDS_ALL, 10).len(), 2);
    // Only the kinds asked for: total is a function, verbose a variable
    let v = idx.search(b"", kind_bit(CODE_SYM_VARIABLE), 10);
    assert_eq!(names(&v), ["verbose"]);
    // The counts: every match, those of the files skipped left out
    let mut counts = [0u32; 12];
    assert_eq!(idx.count(b"t", &|_| false, &mut counts), 2);
    assert_eq!(counts[CODE_SYM_FUNCTION as usize], 2);
    assert_eq!(idx.count(b"", &|p| p == h_c.as_c_str(), &mut [0u32; 12]), 1);
    assert!(cache.exists());

    // A changed file is tagged again (size changes)
    set_contents(&a, "#include \"a.h\"\nint total(int n)\n{\n    return n;\n}\nint grand_total;\n");
    assert!(idx.update(&paths, None));
    assert_eq!(idx.lookup(b"grand_total").len(), 1);
    drop(idx);

    // The cache brings the tags back in a new session
    let idx = Box::into_raw(Box::new(CodeTagsIndex::new(Some(program), Some(cache_c.to_bytes()))));
    // SAFETY: the index made above, freed at the end; the arrays and
    // strings live until the end of the case
    unsafe {
        let (nf, _) = (*idx).stats();
        assert_eq!(nf, 2);
        assert_eq!((*idx).lookup(b"grand_total").len(), 1);
        let files = glib::ffi::g_ptr_array_new();
        glib::ffi::g_ptr_array_add(files, a_c.as_ptr() as *mut _);
        glib::ffi::g_ptr_array_add(files, h_c.as_ptr() as *mut _);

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
        glib::ffi::g_ptr_array_unref(m.cast());
        let texts = glib::ffi::g_hash_table_new(Some(glib::ffi::g_str_hash), Some(glib::ffi::g_str_equal));
        glib::ffi::g_hash_table_insert(texts, a_c.as_ptr() as *mut _, c"\n\nint total(int n) { return 0; }\n".as_ptr() as *mut _);
        q.texts = texts;
        let qp = &q as *const CodeQuery;
        let m = code_index_find(qp.cast(), files.cast(), null_mut(), null_mut());
        let ms: Vec<&CodeMatch> = ptr_array_items::<CodeMatch>(m).iter().map(|&x| &*x).collect();
        assert_eq!(ms.len(), 2);
        assert_eq!((*ms[0].symbol).line, 2);
        glib::ffi::g_ptr_array_unref(m.cast());
        glib::ffi::g_hash_table_destroy(texts);

        // A removed file leaves the index
        glib::ffi::g_ptr_array_remove(files, h_c.as_ptr() as *mut _);
        assert!((*idx).update(&[a_c.to_bytes()], None));
        let (nf, _) = (*idx).stats();
        assert_eq!(nf, 1);
        drop(Box::from_raw(idx));
        glib::ffi::g_ptr_array_free(files, 1);
    }
    let _ = std::fs::remove_dir_all(&root);
}
