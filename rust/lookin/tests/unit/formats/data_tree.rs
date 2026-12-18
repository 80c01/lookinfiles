//! data_tree: data documents as a tree.

use crate::support::preview_doc::DocRead;
use lookin::formats::data_tree::{DataTree, DataTreeNode, ARRAY, MAX_LINES, OBJECT, VALUE};
use lookin::preview::preview_doc::{OwnedDoc, OwnedFold, FOLD_OPEN, STYLE_OUTLINE1};
use crate::support::Suite;

pub const SUITE: Suite = Suite {
    name: "data_tree",
    display: false,
    cases: &[("print", print), ("folded", folded), ("values", values), ("long", long)],
    ..Suite::BASE
};

// preview/preview_doc.rs
const STYLE_STRING: i32 = 12;
const STYLE_NUMBER: i32 = 13;
const STYLE_KEYWORD: i32 = 14;

fn add(tree: &mut DataTree, parent: DataTreeNode, kind: i32, key: Option<&str>, path: Option<&str>) -> DataTreeNode {
    tree.add(parent, kind, key.map(str::as_bytes), path.map(str::as_bytes))
}

fn set_value(tree: &mut DataTree, node: DataTreeNode, text: &str, style: i32) {
    tree.set_value(node, text.as_bytes(), style);
}

fn print_doc(tree: &DataTree, fold: Option<&OwnedFold>, level: i32) -> (OwnedDoc, bool) {
    let mut doc = OwnedDoc::new();
    let stopped = tree.print(&mut doc.writer(), fold.map(OwnedFold::get), level);
    (doc, stopped)
}

/// server: { host, port, tls: { on } }, tags: [ "a" ], empty: {}
fn tree_new() -> DataTree {
    let mut t = DataTree::new();
    let root = t.root();
    let server = add(&mut t, root, OBJECT, Some("server"), Some("$.server"));
    let n = add(&mut t, server, VALUE, Some("host"), Some("$.server.host"));
    set_value(&mut t, n, "\"x\"", STYLE_STRING);
    let n = add(&mut t, server, VALUE, Some("port"), Some("$.server.port"));
    set_value(&mut t, n, "80", STYLE_NUMBER);
    let tls = add(&mut t, server, OBJECT, Some("tls"), Some("$.server.tls"));
    let n = add(&mut t, tls, VALUE, Some("on"), Some("$.server.tls.on"));
    set_value(&mut t, n, "true", STYLE_KEYWORD);
    let tags = add(&mut t, root, ARRAY, Some("tags"), Some("$.tags"));
    let n = add(&mut t, tags, VALUE, Some("0"), Some("$.tags[0]"));
    set_value(&mut t, n, "\"a\"", STYLE_STRING);
    add(&mut t, root, OBJECT, Some("empty"), Some("$.empty"));
    t
}

fn print() {
    let tree = tree_new();
    assert_eq!(tree.level(None), FOLD_OPEN);
    let (doc, stopped) = print_doc(&tree, None, FOLD_OPEN);
    assert!(!stopped);
    assert_eq!(
        doc.text_str(),
        "▾ server  3 keys\n    host  \"x\"\n    port  80\n  ▾ tls   1 key\n      on  true\n▾ tags    1 item\n    0     \"a\"\n  empty   {}\n"
    );
    assert_eq!(doc.folds().len(), 3); // the empty object does not fold
    let server = doc.fold_find(b"$.server").expect("fold $.server");
    assert_eq!(server.start, 0);
    let tags = doc.text_str().find("\n▾ tags").unwrap();
    assert_eq!(server.end, doc.text_str()[..tags].chars().count() as i32);
    assert!(server.folded == 0);
    let at = doc.fold_at(60).expect("a fold at 60");
    assert!(std::ptr::eq(at, doc.fold_find(b"$.server.tls").expect("fold $.server.tls")));
    assert_eq!(doc.path_at(20), Some(&b"$.server.host"[..]));
    let headings = doc.spans().iter().filter(|s| s.style == STYLE_OUTLINE1).count();
    assert_eq!(headings, 3);
}

fn folded() {
    let tree = tree_new();
    let (doc, _) = print_doc(&tree, None, 1);
    assert_eq!(doc.text_str(), "▸ server  3 keys\n▸ tags    1 item\n  empty   {}\n");
    assert!(doc.fold_find(b"$.server").expect("fold $.server").folded != 0);
    assert!(doc.fold_find(b"$.server.tls").is_none());

    // Opened by hand against the level
    let mut fold = OwnedFold::new(1);
    fold.toggle(b"$.tags");
    let (open, _) = print_doc(&tree, Some(&fold), tree.level(Some(fold.get())));
    assert!(open.text_str().contains("▾ tags    1 item\n    0     \"a\"\n"));
}

fn values() {
    let mut tree = DataTree::new();
    let root = tree.root();
    let n = add(&mut tree, root, VALUE, None, Some("$"));
    set_value(&mut tree, n, "a\nb\tc", STYLE_STRING);
    let list = add(&mut tree, root, ARRAY, Some("list"), Some("$.list"));
    add(&mut tree, list, VALUE, Some("0"), Some("$.list[0]"));
    tree.set_cut(list);
    tree.set_cut(root);
    let (doc, _) = print_doc(&tree, None, FOLD_OPEN);
    assert_eq!(doc.text_str(), "a↵b c\n▾ list  1 item …\n    0   \n…\n");
}

fn long() {
    let mut tree = DataTree::new();
    let root = tree.root();
    for i in 0..MAX_LINES {
        let key = i.to_string();
        let item = add(&mut tree, root, ARRAY, Some(&key), Some(&key));
        add(&mut tree, item, VALUE, Some("0"), None);
    }
    assert_eq!(tree.level(None), 1);
    let (doc, stopped) = print_doc(&tree, None, FOLD_OPEN);
    assert!(stopped);
    assert!(doc.text_str().contains("stopped after"));
}
