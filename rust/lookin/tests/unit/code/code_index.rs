//! code_index: project files and the definition lookup of the built-in
//! code index, on temporary projects.

use crate::support::code_types::{
    kind_bit, CodeMatch, CodeQuery, CODE_LANG_C, CODE_LANG_PYTHON, CODE_SYM_FUNCTION, CODE_SYM_KINDS_ALL,
    CODE_SYM_MACRO, CODE_SYM_N_KINDS, CODE_SYM_TYPE,
};
use crate::support::{borrowed, cstr, owned, set_contents, tmp_dir, Suite};
use lookin::code::code_index::{
    code_index_all_files, code_index_find, code_index_project_files, code_index_project_root, code_index_references,
    code_index_search_symbols, CodeReference,
};
use lookin::glib::{ptr_array_items, GPtrArray};
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::path::Path;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "code_index",
    cases: &[
        ("project_root", project_root),
        ("walk_files", walk_files),
        ("git_files", git_files),
        ("find_ranking", find_ranking),
        ("find_open_buffers", find_open_buffers),
        ("find_cancelled", find_cancelled),
        ("references", references),
        ("search_symbols", search_symbols),
    ],
    ..Suite::BASE
};

extern "C" {
    fn git_libgit2_init() -> c_int;
    fn git_repository_init(out: *mut *mut c_void, path: *const c_char, is_bare: c_uint) -> c_int;
    fn git_repository_free(repo: *mut c_void);
}

fn write_file(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    set_contents(&path, text);
}

fn remove_tree(path: &Path) {
    let _ = std::fs::remove_dir_all(path);
}

/// A small C project (plus a Python file of another family)
fn make_project() -> String {
    let root = tmp_dir("code_index_XXXXXX");
    write_file(
        &root,
        "include/shop.h",
        "#ifndef SHOP_H\n#define SHOP_H\nint shop_total(int n);\ntypedef struct { int count; } Shop;\n#endif\n",
    );
    write_file(&root, "src/shop.c", "#include \"shop.h\"\nint shop_total(int n)\n{\n    return n * 2;\n}\n");
    write_file(&root, "src/main.c", "#include \"shop.h\"\nint main(void)\n{\n    return shop_total(3);\n}\n");
    write_file(&root, "src/extra/other.c", "static int shop_total(int n) { return n; }\n");
    write_file(&root, "tools/gen.py", "def shop_total(n):\n    return n\n");
    write_file(&root, "build/generated.c", "int shop_total(int n) { return 0; }\n");
    write_file(&root, ".cache/hidden.c", "int shop_total(int n) { return 0; }\n");
    root.to_str().unwrap().to_string()
}

fn rel_path(root: &str, path: &str) -> String {
    assert!(path.starts_with(root));
    // compare with '/' everywhere
    path[root.len() + 1..].replace(std::path::MAIN_SEPARATOR, "/")
}

fn paths(files: *mut GPtrArray) -> Vec<String> {
    // SAFETY: an array of C strings
    unsafe { ptr_array_items::<c_char>(files).iter().map(|&p| borrowed(p).unwrap().to_string()).collect() }
}

/// Relative paths of a file list, sorted, joined by spaces
fn list_of(root: &str, files: *mut GPtrArray) -> String {
    let mut rel: Vec<String> = paths(files).iter().map(|p| rel_path(root, p)).collect();
    rel.sort();
    rel.join(" ")
}

fn matches(m: *mut GPtrArray) -> &'static [*mut CodeMatch] {
    // SAFETY: an array of CodeMatch, alive while the caller uses it
    unsafe { ptr_array_items::<CodeMatch>(m) }
}

/// Matches as "relpath:line" (1-based, "!" for a declaration)
fn matches_of(root: &str, m: *mut GPtrArray) -> String {
    let mut s = String::new();
    for &cm in matches(m) {
        // SAFETY: a CodeMatch and its symbol
        unsafe {
            let rel = rel_path(root, borrowed((*cm).path).unwrap());
            if !s.is_empty() {
                s.push(' ');
            }
            let sym = (*cm).symbol;
            s.push_str(&format!("{rel}:{}{}", (*sym).line + 1, if (*sym).declaration != 0 { "!" } else { "" }));
        }
    }
    s
}

fn unref(a: *mut GPtrArray) {
    // SAFETY: an array owned by the caller
    unsafe { glib::ffi::g_ptr_array_unref(a.cast()) };
}

fn project_files(root: &str, lang: c_int, truncated: Option<&mut c_int>) -> *mut GPtrArray {
    let r = cstr(root);
    // SAFETY: a C string; a gboolean or NULL
    unsafe { code_index_project_files(r.as_ptr(), lang, null_mut(), truncated.map_or(null_mut(), |t| t as *mut c_int)) }
}

fn find(q: &CodeQuery, files: *mut GPtrArray) -> *mut GPtrArray {
    // SAFETY: a CodeQuery (the layout of code_index.rs) and a file list
    unsafe { code_index_find((q as *const CodeQuery).cast(), files, null_mut(), null_mut()) }
}

fn project_root() {
    let root = make_project();
    let file = cstr(&format!("{root}/src/main.c"));
    // SAFETY: a C string
    let got = unsafe { owned(code_index_project_root(file.as_ptr())) };
    // Not a repository: the directory of the file
    assert_eq!(got.as_deref(), Some(format!("{root}/src").as_str()));
    remove_tree(Path::new(&root));
}

fn walk_files() {
    let root = make_project();
    let mut truncated = 1;
    let files = project_files(&root, CODE_LANG_C, Some(&mut truncated));
    // Hidden and build directories are skipped, Python is another family
    assert_eq!(list_of(&root, files), "include/shop.h src/extra/other.c src/main.c src/shop.c");
    assert_eq!(truncated, 0);
    unref(files);
    let files = project_files(&root, CODE_LANG_PYTHON, None);
    assert_eq!(list_of(&root, files), "tools/gen.py");
    unref(files);
    // Every language (quick open, text search), still without hidden and build directories
    let r = cstr(&root);
    // SAFETY: a C string
    let files = unsafe { code_index_all_files(r.as_ptr(), null_mut(), null_mut()) };
    assert_eq!(list_of(&root, files), "include/shop.h src/extra/other.c src/main.c src/shop.c tools/gen.py");
    unref(files);
    remove_tree(Path::new(&root));
}

fn git_files() {
    let root = make_project();
    write_file(Path::new(&root), ".gitignore", "src/extra/\n");
    let r = cstr(&root);
    // SAFETY: libgit2 initialized before use; a C string
    unsafe {
        git_libgit2_init();
        let mut repo = null_mut();
        assert_eq!(git_repository_init(&mut repo, r.as_ptr(), 0), 0);
        git_repository_free(repo);
    }
    let file = cstr(&format!("{root}/src/main.c"));
    // SAFETY: C strings
    let (project, canon) = unsafe {
        (
            owned(code_index_project_root(file.as_ptr())).unwrap(),
            owned(glib::ffi::g_canonicalize_filename(r.as_ptr(), std::ptr::null())).unwrap(),
        )
    };
    assert_eq!(project, canon);
    let files = project_files(&project, CODE_LANG_C, None);
    // Untracked files are listed, ignored ones are not; build/ is listed
    // (not ignored by this repository)
    assert_eq!(list_of(&project, files), ".cache/hidden.c build/generated.c include/shop.h src/main.c src/shop.c");
    unref(files);
    remove_tree(Path::new(&root));
}

fn query(name: &CString, origin: *const c_char, texts: *mut glib::ffi::GHashTable) -> CodeQuery {
    CodeQuery { name: name.as_ptr(), lang: CODE_LANG_C, declaration: 0, origin_path: origin, texts, tags: null_mut() }
}

fn find_ranking() {
    let root = make_project();
    let files = project_files(&root, CODE_LANG_C, None);
    let origin = cstr(&format!("{root}/src/main.c"));
    let name = cstr("shop_total");
    let mut q = query(&name, origin.as_ptr(), null_mut());
    let m = find(&q, files);
    // Definitions first: same directory, then elsewhere; then the prototype
    assert_eq!(matches_of(&root, m), "src/shop.c:2 src/extra/other.c:1 include/shop.h:3!");
    unref(m);
    // Declaration wanted: the prototype first
    q.declaration = 1;
    let m = find(&q, files);
    assert_eq!(matches_of(&root, m), "include/shop.h:3! src/shop.c:2 src/extra/other.c:1");
    unref(m);
    // Fields and types
    let count = cstr("count");
    let q2 = query(&count, origin.as_ptr(), null_mut());
    let m = find(&q2, files);
    assert_eq!(matches_of(&root, m), "include/shop.h:4");
    unref(m);
    unref(files);
    remove_tree(Path::new(&root));
}

fn find_open_buffers() {
    let root = make_project();
    let files = project_files(&root, CODE_LANG_C, None);
    let origin = cstr(&format!("{root}/src/main.c"));
    let shop = cstr(&format!("{root}/src/shop.c"));
    let fresh = cstr(&format!("{root}/notes/draft.c"));
    let t1 = cstr("static int helper(void) { return 1; }\nint main(void) { return helper(); }\n");
    let t2 = cstr("/* moved */\n\n\nint shop_total(int n) { return n; }\n");
    let t3 = cstr("int draft_value = 3;\n");
    // SAFETY: a hash table of borrowed C strings, alive over the lookups
    unsafe {
        // Unsaved buffers are used instead of the files on disk
        let texts = glib::ffi::g_hash_table_new(Some(glib::ffi::g_str_hash), Some(glib::ffi::g_str_equal));
        glib::ffi::g_hash_table_insert(texts, origin.as_ptr() as *mut _, t1.as_ptr() as *mut _);
        glib::ffi::g_hash_table_insert(texts, shop.as_ptr() as *mut _, t2.as_ptr() as *mut _);
        let helper = cstr("helper");
        let mut q = query(&helper, origin.as_ptr(), texts);
        let m = find(&q, files);
        assert_eq!(matches_of(&root, m), "src/main.c:1");
        unref(m);
        let shop_total = cstr("shop_total");
        q.name = shop_total.as_ptr();
        let m = find(&q, files);
        assert_eq!(matches_of(&root, m), "src/shop.c:4 src/extra/other.c:1 include/shop.h:3!");
        unref(m);
        // An origin outside the list (new file) is scanned too
        glib::ffi::g_hash_table_insert(texts, fresh.as_ptr() as *mut _, t3.as_ptr() as *mut _);
        let draft = cstr("draft_value");
        let q3 = query(&draft, fresh.as_ptr(), texts);
        let m = find(&q3, files);
        assert_eq!(matches(m).len(), 1);
        unref(m);
        glib::ffi::g_hash_table_destroy(texts);
    }
    unref(files);
    remove_tree(Path::new(&root));
}

fn find_cancelled() {
    let root = make_project();
    let files = project_files(&root, CODE_LANG_C, None);
    let name = cstr("shop_total");
    let q = query(&name, std::ptr::null(), null_mut());
    // SAFETY: a cancelled GCancellable; the query and files
    unsafe {
        let c = gtk4::gio::ffi::g_cancellable_new();
        gtk4::gio::ffi::g_cancellable_cancel(c);
        let m = code_index_find((&q as *const CodeQuery).cast(), files, c.cast(), null_mut());
        assert_eq!(matches(m).len(), 0);
        unref(m);
        glib::gobject_ffi::g_object_unref(c.cast());
    }
    unref(files);
    remove_tree(Path::new(&root));
}

fn refs_items(refs: *mut GPtrArray) -> &'static [*mut CodeReference] {
    // SAFETY: an array of CodeReference, alive while the caller uses it
    unsafe { ptr_array_items::<CodeReference>(refs) }
}

fn references() {
    let root = make_project();
    let files = project_files(&root, CODE_LANG_C, None);
    let origin = cstr(&format!("{root}/src/main.c"));
    let name = cstr("shop_total");
    let mut truncated = 1;
    // SAFETY: C strings, the file list, a gboolean
    let refs = unsafe { code_index_references(name.as_ptr(), CODE_LANG_C, origin.as_ptr(), null_mut(), files, null_mut(), &mut truncated) };
    assert_eq!(truncated, 0);
    let mut s = String::new();
    for &r in refs_items(refs) {
        // SAFETY: a CodeReference
        unsafe {
            let rel = rel_path(&root, borrowed((*r).path).unwrap());
            s.push_str(&format!("{rel}:{}:{} ", (*r).line + 1, (*r).column));
        }
    }
    // The origin first, then by path
    assert_eq!(s, "src/main.c:4:11 include/shop.h:3:4 src/extra/other.c:1:11 src/shop.c:2:4 ");
    let first = refs_items(refs)[0];
    // SAFETY: a CodeReference
    assert_eq!(unsafe { borrowed((*first).text) }, Some("    return shop_total(3);"));
    unref(refs);
    // Whole words only; open buffers instead of files
    let text = cstr("int shop_total_x;\nshop_total();\tshop_total;\n");
    // SAFETY: a hash table of borrowed C strings, alive over the lookup
    unsafe {
        let texts = glib::ffi::g_hash_table_new(Some(glib::ffi::g_str_hash), Some(glib::ffi::g_str_equal));
        glib::ffi::g_hash_table_insert(texts, origin.as_ptr() as *mut _, text.as_ptr() as *mut _);
        let refs = code_index_references(name.as_ptr(), CODE_LANG_C, origin.as_ptr(), texts.cast(), null_mut(), null_mut(), null_mut());
        assert_eq!(refs_items(refs).len(), 2);
        let first = refs_items(refs)[1];
        assert_eq!((*first).line, 1);
        assert_eq!((*first).column, 14);
        assert_eq!(borrowed((*first).text), Some("shop_total(); shop_total;"));
        unref(refs);
        glib::ffi::g_hash_table_destroy(texts);
    }
    unref(files);
    remove_tree(Path::new(&root));
}

fn search(q: &str, kinds: c_uint, files: *mut GPtrArray, limit: c_uint, counts: Option<&mut [c_uint; CODE_SYM_N_KINDS]>) -> *mut GPtrArray {
    let q = cstr(q);
    // SAFETY: a C string, the file list, NULL or CODE_SYM_N_KINDS counts
    unsafe {
        code_index_search_symbols(q.as_ptr(), kinds, CODE_LANG_C, null_mut(), null_mut(), files, limit, null_mut(), null_mut(),
                                  counts.map_or(null_mut(), |c| c.as_mut_ptr()))
    }
}

fn symbol_name(m: *mut CodeMatch) -> String {
    // SAFETY: a CodeMatch and its symbol
    unsafe { borrowed((*(*m).symbol).name).unwrap().to_string() }
}

fn symbol_kind(m: *mut CodeMatch) -> c_int {
    // SAFETY: a CodeMatch and its symbol
    unsafe { (*(*m).symbol).kind }
}

fn search_symbols() {
    let root = make_project();
    let files = project_files(&root, CODE_LANG_C, None);
    let hits = search("shop", CODE_SYM_KINDS_ALL, files, 50, None);
    assert!(matches(hits).len() >= 2);
    // Exact/prefix definitions appear before declarations
    let first = matches(hits)[0];
    assert!(symbol_name(first).to_ascii_lowercase().starts_with("shop"));
    unref(hits);

    // Substring match ("total" -> "shop_total")
    let hits = search("TOTAL", CODE_SYM_KINDS_ALL, files, 50, None);
    assert!(!matches(hits).is_empty());
    let first = matches(hits)[0];
    assert_eq!(symbol_name(first), "shop_total");
    // SAFETY: a CodeMatch and its symbol
    assert_eq!(unsafe { (*(*first).symbol).declaration }, 0);
    unref(hits);

    // Counts per kind: every match, whatever the kinds asked for and the limit
    let mut counts = [0; CODE_SYM_N_KINDS];
    let hits = search("shop", kind_bit(CODE_SYM_MACRO), files, 1, Some(&mut counts));
    assert_eq!(matches(hits).len(), 1);
    assert_eq!(symbol_name(matches(hits)[0]), "SHOP_H");
    assert_eq!(counts[CODE_SYM_MACRO as usize], 1); // SHOP_H (any case)
    assert!(counts[CODE_SYM_FUNCTION as usize] >= 2); // shop_total, not in the result
    assert!(counts[CODE_SYM_TYPE as usize] >= 1); // Shop
    unref(hits);
    // Kinds: only those asked for, the limit counted after the filter
    let hits = search("", kind_bit(CODE_SYM_MACRO), files, 50, None);
    assert!(!matches(hits).is_empty());
    for &m in matches(hits) {
        assert_eq!(symbol_kind(m), CODE_SYM_MACRO);
    }
    unref(hits);
    let hits = search("shop", kind_bit(CODE_SYM_FUNCTION) | kind_bit(CODE_SYM_MACRO), files, 50, None);
    for &m in matches(hits) {
        assert!(symbol_kind(m) == CODE_SYM_FUNCTION || symbol_kind(m) == CODE_SYM_MACRO);
    }
    unref(hits);

    // Limit honoured
    let hits = search("", CODE_SYM_KINDS_ALL, files, 2, None);
    assert_eq!(matches(hits).len(), 2);
    unref(hits);

    unref(files);
    remove_tree(Path::new(&root));
}
