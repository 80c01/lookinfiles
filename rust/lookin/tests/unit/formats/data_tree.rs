//! data_tree: data documents as a tree.

use crate::support::preview_doc::Doc;
use crate::support::{borrowed, cstr, Suite};
use lookin::formats::data_tree::{
    data_tree_add, data_tree_free, data_tree_level, data_tree_new, data_tree_print, data_tree_root, data_tree_set_cut, data_tree_set_value,
    DataTree, DataTreeNode,
};
use lookin::preview::preview_doc::{
    preview_doc_fold_at, preview_doc_fold_find, preview_doc_path_at, preview_fold_free, preview_fold_new, preview_fold_toggle, PreviewFold,
    PreviewFoldPoint, FOLD_OPEN, STYLE_OUTLINE1,
};

pub const SUITE: Suite = Suite {
    name: "data_tree",
    display: false,
    cases: &[("print", print), ("folded", folded), ("values", values), ("long", long)],
    ..Suite::BASE
};

// src/formats/data_tree.h, src/preview/preview_doc.h
const DATA_TREE_MAX_LINES: u32 = 10000;
const DATA_TREE_OBJECT: i32 = 0;
const DATA_TREE_ARRAY: i32 = 1;
const DATA_TREE_VALUE: i32 = 2;
const PREVIEW_STYLE_STRING: i32 = 12;
const PREVIEW_STYLE_NUMBER: i32 = 13;
const PREVIEW_STYLE_KEYWORD: i32 = 14;

/// A tree, freed with it
struct Tree(*mut DataTree);

impl Drop for Tree {
    fn drop(&mut self) {
        // SAFETY: a tree of data_tree_new(), freed once
        unsafe { data_tree_free(self.0) };
    }
}

impl Tree {
    fn new() -> Tree {
        Tree(data_tree_new())
    }
    fn root(&self) -> *mut DataTreeNode {
        // SAFETY: a live tree
        unsafe { data_tree_root(self.0) }
    }
    fn level(&self, fold: *const PreviewFold) -> i32 {
        // SAFETY: a live tree; fold NULL or live
        unsafe { data_tree_level(self.0, fold) }
    }
    fn print(&self, doc: &Doc, fold: *const PreviewFold, level: i32) -> bool {
        // SAFETY: a live tree and document; fold NULL or live
        unsafe { data_tree_print(self.0, doc.ptr(), fold, level) != 0 }
    }
}

fn add(parent: *mut DataTreeNode, kind: i32, key: Option<&str>, path: Option<&str>) -> *mut DataTreeNode {
    let (k, p) = (key.map(cstr), path.map(cstr));
    let ptr = |c: &Option<std::ffi::CString>| c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
    // SAFETY: a node of a live tree; NULL or C strings
    unsafe { data_tree_add(parent, kind, ptr(&k), ptr(&p)) }
}

fn set_value(node: *mut DataTreeNode, text: &str, style: i32) {
    let t = cstr(text);
    // SAFETY: a node of a live tree, a C string
    unsafe { data_tree_set_value(node, t.as_ptr(), -1, style) };
}

/// server: { host, port, tls: { on } }, tags: [ "a" ], empty: {}
fn tree_new() -> Tree {
    let tree = Tree::new();
    let root = tree.root();
    let server = add(root, DATA_TREE_OBJECT, Some("server"), Some("$.server"));
    set_value(add(server, DATA_TREE_VALUE, Some("host"), Some("$.server.host")), "\"x\"", PREVIEW_STYLE_STRING);
    set_value(add(server, DATA_TREE_VALUE, Some("port"), Some("$.server.port")), "80", PREVIEW_STYLE_NUMBER);
    let tls = add(server, DATA_TREE_OBJECT, Some("tls"), Some("$.server.tls"));
    set_value(add(tls, DATA_TREE_VALUE, Some("on"), Some("$.server.tls.on")), "true", PREVIEW_STYLE_KEYWORD);
    let tags = add(root, DATA_TREE_ARRAY, Some("tags"), Some("$.tags"));
    set_value(add(tags, DATA_TREE_VALUE, Some("0"), Some("$.tags[0]")), "\"a\"", PREVIEW_STYLE_STRING);
    add(root, DATA_TREE_OBJECT, Some("empty"), Some("$.empty"));
    tree
}

fn fold_find<'a>(doc: &'a Doc, id: &str) -> Option<&'a PreviewFoldPoint> {
    let i = cstr(id);
    // SAFETY: a live document, a C string; the point is the document's
    unsafe { preview_doc_fold_find(doc.ptr(), i.as_ptr()).as_ref() }
}

fn print() {
    let tree = tree_new();
    let doc = Doc::new();
    assert_eq!(tree.level(std::ptr::null()), FOLD_OPEN);
    assert!(!tree.print(&doc, std::ptr::null(), FOLD_OPEN));
    assert_eq!(
        doc.text(),
        "▾ server  3 keys\n    host  \"x\"\n    port  80\n  ▾ tls   1 key\n      on  true\n▾ tags    1 item\n    0     \"a\"\n  empty   {}\n"
    );
    // SAFETY: a live GArray
    assert_eq!(unsafe { (*doc.get().folds.cast::<glib::ffi::GArray>()).len }, 3); // the empty object does not fold
    let server = fold_find(&doc, "$.server").expect("fold $.server");
    assert_eq!(server.start, 0);
    let tags = doc.text().find("\n▾ tags").unwrap();
    assert_eq!(server.end, doc.text()[..tags].chars().count() as i32);
    assert!(server.folded == 0);
    // SAFETY: a live document; the point and path are the document's
    unsafe {
        let at = preview_doc_fold_at(doc.ptr(), 60);
        assert!(!at.is_null());
        assert_eq!(borrowed((*at).id), Some("$.server.tls"));
        assert_eq!(borrowed(preview_doc_path_at(doc.ptr(), 20)), Some("$.server.host"));
    }
    let headings = doc.spans().iter().filter(|s| s.style == STYLE_OUTLINE1).count();
    assert_eq!(headings, 3);
}

fn folded() {
    let tree = tree_new();
    let doc = Doc::new();
    tree.print(&doc, std::ptr::null(), 1);
    assert_eq!(doc.text(), "▸ server  3 keys\n▸ tags    1 item\n  empty   {}\n");
    assert!(fold_find(&doc, "$.server").expect("fold $.server").folded != 0);
    assert!(fold_find(&doc, "$.server.tls").is_none());

    // Opened by hand against the level
    let fold = preview_fold_new(1);
    // SAFETY: a live fold, a C string
    unsafe { preview_fold_toggle(fold, c"$.tags".as_ptr()) };
    let open = Doc::new();
    tree.print(&open, fold, tree.level(fold));
    assert!(open.text().contains("▾ tags    1 item\n    0     \"a\"\n"));
    // SAFETY: the fold of preview_fold_new(), freed once
    unsafe { preview_fold_free(fold) };
}

fn values() {
    let tree = Tree::new();
    let root = tree.root();
    set_value(add(root, DATA_TREE_VALUE, None, Some("$")), "a\nb\tc", PREVIEW_STYLE_STRING);
    let list = add(root, DATA_TREE_ARRAY, Some("list"), Some("$.list"));
    add(list, DATA_TREE_VALUE, Some("0"), Some("$.list[0]"));
    // SAFETY: nodes of a live tree
    unsafe {
        data_tree_set_cut(list);
        data_tree_set_cut(root);
    }
    let doc = Doc::new();
    tree.print(&doc, std::ptr::null(), FOLD_OPEN);
    assert_eq!(doc.text(), "a↵b c\n▾ list  1 item …\n    0   \n…\n");
}

fn long() {
    let tree = Tree::new();
    let root = tree.root();
    for i in 0..DATA_TREE_MAX_LINES {
        let key = i.to_string();
        let item = add(root, DATA_TREE_ARRAY, Some(&key), Some(&key));
        add(item, DATA_TREE_VALUE, Some("0"), None);
    }
    assert_eq!(tree.level(std::ptr::null()), 1);
    let doc = Doc::new();
    assert!(tree.print(&doc, std::ptr::null(), FOLD_OPEN));
    assert!(doc.text().contains("stopped after"));
}
