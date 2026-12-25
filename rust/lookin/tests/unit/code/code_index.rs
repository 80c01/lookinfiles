//! code_index: project files and the definition lookup of the built-in
//! code index, on temporary projects.

use crate::support::code_types::{kind_bit, CODE_SYM_KINDS_ALL, CODE_SYM_N_KINDS};
use crate::support::{set_contents, tmp_dir, Suite};
use gtk4::gio::prelude::*;
use lookin::code::code_index::{
    code_index_all_files, code_index_find, code_index_project_files, code_index_project_root, code_index_references,
    code_index_search_symbols, CodeMatch, CodeQuery, CodeTexts,
};
use lookin::code::code_symbol::CodeLang;
use lookin::code::code_symbol::SymbolKind;
use std::ffi::c_uint;
use std::path::Path;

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

/// Relative paths of a file list, sorted, joined by spaces
fn list_of(root: &str, files: &[Vec<u8>]) -> String {
    let mut rel: Vec<String> = files.iter().map(|p| rel_path(root, std::str::from_utf8(p).unwrap())).collect();
    rel.sort();
    rel.join(" ")
}

/// Matches as "relpath:line" (1-based, "!" for a declaration)
fn matches_of(root: &str, m: &[CodeMatch]) -> String {
    let mut s = String::new();
    for cm in m {
        let rel = rel_path(root, cm.path.to_str().unwrap());
        if !s.is_empty() {
            s.push(' ');
        }
        let sym = &cm.symbol;
        s.push_str(&format!("{rel}:{}{}", sym.line + 1, if sym.declaration { "!" } else { "" }));
    }
    s
}

fn project_files(root: &str, lang: CodeLang, truncated: Option<&mut bool>) -> Vec<Vec<u8>> {
    let (files, cut) = code_index_project_files(Some(root.as_bytes()), lang, None);
    if let Some(t) = truncated {
        *t = cut;
    }
    files
}

fn find(q: &CodeQuery, files: &[Vec<u8>]) -> Vec<CodeMatch> {
    code_index_find(q, Some(files), None).0
}

fn root_of(path: &str) -> Option<String> {
    code_index_project_root(path.as_bytes()).map(|r| String::from_utf8(r).unwrap())
}

fn project_root() {
    let root = make_project();
    let got = root_of(&format!("{root}/src/main.c"));
    // Not a repository: the directory of the file
    assert_eq!(got.as_deref(), Some(format!("{root}/src").as_str()));
    remove_tree(Path::new(&root));
}

fn walk_files() {
    let root = make_project();
    let mut truncated = true;
    let files = project_files(&root, CodeLang::C, Some(&mut truncated));
    // Hidden and build directories are skipped, Python is another family
    assert_eq!(list_of(&root, &files), "include/shop.h src/extra/other.c src/main.c src/shop.c");
    assert!(!truncated);
    let files = project_files(&root, CodeLang::Python, None);
    assert_eq!(list_of(&root, &files), "tools/gen.py");
    // Every language (quick open, text search), still without hidden and build directories
    let (files, _) = code_index_all_files(Some(root.as_bytes()), None);
    assert_eq!(list_of(&root, &files), "include/shop.h src/extra/other.c src/main.c src/shop.c tools/gen.py");
    remove_tree(Path::new(&root));
}

fn git_files() {
    let root = make_project();
    write_file(Path::new(&root), ".gitignore", "src/extra/\n");
    git2::Repository::init(&root).unwrap();
    let project = root_of(&format!("{root}/src/main.c")).unwrap();
    let canon = String::from_utf8(lookin::glib::canonicalize_filename(root.as_bytes(), None)).unwrap();
    assert_eq!(project, canon);
    let files = project_files(&project, CodeLang::C, None);
    // Untracked files are listed, ignored ones are not; build/ is listed
    // (not ignored by this repository)
    assert_eq!(list_of(&project, &files), ".cache/hidden.c build/generated.c include/shop.h src/main.c src/shop.c");
    remove_tree(Path::new(&root));
}

fn query<'a>(name: &'a str, origin: Option<&'a str>, texts: Option<&'a CodeTexts>) -> CodeQuery<'a> {
    CodeQuery {
        name: name.as_bytes(),
        lang: CodeLang::C,
        declaration: false,
        origin_path: origin.map(str::as_bytes),
        texts,
        tags: None,
    }
}

fn find_ranking() {
    let root = make_project();
    let files = project_files(&root, CodeLang::C, None);
    let origin = format!("{root}/src/main.c");
    let mut q = query("shop_total", Some(&origin), None);
    let m = find(&q, &files);
    // Definitions first: same directory, then elsewhere; then the prototype
    assert_eq!(matches_of(&root, &m), "src/shop.c:2 src/extra/other.c:1 include/shop.h:3!");
    // Declaration wanted: the prototype first
    q.declaration = true;
    let m = find(&q, &files);
    assert_eq!(matches_of(&root, &m), "include/shop.h:3! src/shop.c:2 src/extra/other.c:1");
    // Fields and types
    let q2 = query("count", Some(&origin), None);
    let m = find(&q2, &files);
    assert_eq!(matches_of(&root, &m), "include/shop.h:4");
    remove_tree(Path::new(&root));
}

fn find_open_buffers() {
    let root = make_project();
    let files = project_files(&root, CodeLang::C, None);
    let origin = format!("{root}/src/main.c");
    let shop = format!("{root}/src/shop.c");
    let fresh = format!("{root}/notes/draft.c");
    let t1 = "static int helper(void) { return 1; }\nint main(void) { return helper(); }\n";
    let t2 = "/* moved */\n\n\nint shop_total(int n) { return n; }\n";
    let t3 = "int draft_value = 3;\n";
    // Unsaved buffers are used instead of the files on disk
    let mut texts = CodeTexts::new();
    texts.insert(origin.clone().into_bytes(), t1.as_bytes().to_vec());
    texts.insert(shop.clone().into_bytes(), t2.as_bytes().to_vec());
    let mut q = query("helper", Some(&origin), Some(&texts));
    let m = find(&q, &files);
    assert_eq!(matches_of(&root, &m), "src/main.c:1");
    q.name = b"shop_total";
    let m = find(&q, &files);
    assert_eq!(matches_of(&root, &m), "src/shop.c:4 src/extra/other.c:1 include/shop.h:3!");
    // An origin outside the list (new file) is scanned too
    texts.insert(fresh.clone().into_bytes(), t3.as_bytes().to_vec());
    let q3 = query("draft_value", Some(&fresh), Some(&texts));
    let m = find(&q3, &files);
    assert_eq!(m.len(), 1);
    remove_tree(Path::new(&root));
}

fn find_cancelled() {
    let root = make_project();
    let files = project_files(&root, CodeLang::C, None);
    let q = query("shop_total", None, None);
    let c = gtk4::gio::Cancellable::new();
    c.cancel();
    let (m, _) = code_index_find(&q, Some(&files), Some(&c));
    assert_eq!(m.len(), 0);
    remove_tree(Path::new(&root));
}

fn references() {
    let root = make_project();
    let files = project_files(&root, CodeLang::C, None);
    let origin = format!("{root}/src/main.c");
    let (refs, truncated) =
        code_index_references(b"shop_total", CodeLang::C, Some(origin.as_bytes()), None, &files, None);
    assert!(!truncated);
    let mut s = String::new();
    for r in &refs {
        let rel = rel_path(&root, r.path.to_str().unwrap());
        s.push_str(&format!("{rel}:{}:{} ", r.line + 1, r.column));
    }
    // The origin first, then by path
    assert_eq!(s, "src/main.c:4:11 include/shop.h:3:4 src/extra/other.c:1:11 src/shop.c:2:4 ");
    assert_eq!(refs[0].text.to_str(), Ok("    return shop_total(3);"));
    // Whole words only; open buffers instead of files
    let mut texts = CodeTexts::new();
    texts.insert(origin.clone().into_bytes(), b"int shop_total_x;\nshop_total();\tshop_total;\n".to_vec());
    let (refs, _) = code_index_references(b"shop_total", CodeLang::C, Some(origin.as_bytes()), Some(&texts), &[], None);
    assert_eq!(refs.len(), 2);
    let first = &refs[1];
    assert_eq!(first.line, 1);
    assert_eq!(first.column, 14);
    assert_eq!(first.text.to_str(), Ok("shop_total(); shop_total;"));
    remove_tree(Path::new(&root));
}

fn search(
    q: &str,
    kinds: c_uint,
    files: &[Vec<u8>],
    limit: c_uint,
    counts: Option<&mut [c_uint; CODE_SYM_N_KINDS]>,
) -> Vec<CodeMatch> {
    code_index_search_symbols(q.as_bytes(), kinds, CodeLang::C, None, None, Some(files), limit, None, counts).0
}

fn symbol_name(m: &CodeMatch) -> String {
    m.symbol.name.to_str().unwrap().to_string()
}

fn symbol_kind(m: &CodeMatch) -> SymbolKind {
    m.symbol.kind
}

fn search_symbols() {
    let root = make_project();
    let files = project_files(&root, CodeLang::C, None);
    let hits = search("shop", CODE_SYM_KINDS_ALL, &files, 50, None);
    assert!(hits.len() >= 2);
    // Exact/prefix definitions appear before declarations
    let first = &hits[0];
    assert!(symbol_name(first).to_ascii_lowercase().starts_with("shop"));

    // Substring match ("total" -> "shop_total")
    let hits = search("TOTAL", CODE_SYM_KINDS_ALL, &files, 50, None);
    assert!(!hits.is_empty());
    let first = &hits[0];
    assert_eq!(symbol_name(first), "shop_total");
    assert!(!first.symbol.declaration);

    // Counts per kind: every match, whatever the kinds asked for and the limit
    let mut counts = [0; CODE_SYM_N_KINDS];
    let hits = search("shop", kind_bit(SymbolKind::Macro), &files, 1, Some(&mut counts));
    assert_eq!(hits.len(), 1);
    assert_eq!(symbol_name(&hits[0]), "SHOP_H");
    assert_eq!(counts[SymbolKind::Macro as usize], 1); // SHOP_H (any case)
    assert!(counts[SymbolKind::Function as usize] >= 2); // shop_total, not in the result
    assert!(counts[SymbolKind::Type as usize] >= 1); // Shop
                                                     // Kinds: only those asked for, the limit counted after the filter
    let hits = search("", kind_bit(SymbolKind::Macro), &files, 50, None);
    assert!(!hits.is_empty());
    for m in &hits {
        assert_eq!(symbol_kind(m), SymbolKind::Macro);
    }
    let hits = search("shop", kind_bit(SymbolKind::Function) | kind_bit(SymbolKind::Macro), &files, 50, None);
    for m in &hits {
        assert!(symbol_kind(m) == SymbolKind::Function || symbol_kind(m) == SymbolKind::Macro);
    }

    // Limit honoured
    let hits = search("", CODE_SYM_KINDS_ALL, &files, 2, None);
    assert_eq!(hits.len(), 2);

    remove_tree(Path::new(&root));
}
