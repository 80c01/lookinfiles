//! explorer_row: the explorer row tree (children, parent links, lookup,
//! "changed" notifications).

use crate::support::Suite;
use gtk4::gio::prelude::ListModelExt;
use lookin::explorer::explorer_row::RowObj;
use std::cell::Cell;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "explorer_row",
    display: false,
    cases: &[
        ("append_and_parents", append_and_parents),
        ("remove", remove),
        ("insert_and_remove_at", insert_and_remove_at),
        ("insert_rows", insert_rows),
        ("index_after_moves", index_after_moves),
        ("find", find),
        ("changed_signal", changed_signal),
        ("safe_api", safe_api),
        ("shared_strings", shared_strings),
    ],
    ..Suite::BASE
};

/// A file row, its label the name
fn file(parent: &RowObj, name: &str, path: &str) -> RowObj {
    parent.append("file", name, name, path).expect("a container")
}

fn dir(parent: &RowObj, name: &str, path: &str) -> RowObj {
    parent.append_container("dir", name, name, path).expect("a container")
}

fn append_and_parents() {
    let root = RowObj::new_root();
    let src = root.append_container("dir", "src", "📁 src", "/w/src").unwrap();
    let main = src.append("file", "main.c", "📄 main.c", "/w/src/main.c").unwrap();
    let top = root.append("file", "README", "", "").unwrap();

    assert_eq!(root.n_children(), 2);
    assert!(root.child(0).as_ref() == Some(&src));
    assert!(root.child(2).is_none());
    assert_eq!((top.label(), top.badge()), (String::new(), String::new()));
    assert!(top.loaded());

    // Top-level rows have no visible parent
    assert!(src.parent().is_none());
    assert!(main.parent().as_ref() == Some(&src));
    assert_eq!((src.depth(), main.depth()), (1, 2));
    assert_eq!(top.index(), Some(1));
    assert!(main.is_descendant(&src));
    assert!(!src.is_descendant(&main));

    // Only containers can be expanded (have a children list)
    assert!(src.is_container());
    assert!(!main.is_container());
}

fn remove() {
    let root = RowObj::new_root();
    let a = dir(&root, "a", "/a");
    let b = file(&a, "b", "/a/b"); // held by a view after removal

    a.remove_children();
    assert_eq!(a.n_children(), 0);
    assert!(a.is_container()); // still expandable
    assert!(b.parent_or_root().is_none()); // detached
    assert_eq!(b.index(), None);

    let kept = file(&a, "c", "/a/c");
    a.remove();
    assert_eq!(root.n_children(), 0);
    assert!(kept.parent().as_ref() == Some(&a));
    drop(a); // finalized: its children have no parent any more
    assert!(kept.parent_or_root().is_none());
    assert_eq!((kept.index(), kept.depth()), (None, 1));
}

fn find() {
    let root = RowObj::new_root();
    let a = dir(&root, "a", "/a");
    let deep = file(&a, "x", "/a/x");
    file(&root, "b", "/b");

    assert!(root.find_by_path("/a/x").as_ref() == Some(&deep));
    assert!(root.find_by_path("/nope").is_none());
    assert!(root.find(&mut |r| r.name() == "x").as_ref() == Some(&deep));
    assert!(a.find(&mut |r| r.name() == "a").is_none()); // `from` excluded
}

fn changed_signal() {
    let root = RowObj::new_root();
    let row = file(&root, "f", "/f");
    let count = Rc::new(Cell::new(0));
    let counted = count.clone();
    // The new value is set, and can be read and set again, when it runs
    row.connect_changed(move |r| {
        r.label();
        r.set_glyph(r.glyph());
        counted.set(counted.get() + 1);
    });

    row.set_label("📄 f");
    row.set_badge("<b>M</b>");
    assert_eq!(count.get(), 2);
    row.set_label("📄 f"); // unchanged: no notification
    row.set_badge("");
    assert_eq!(count.get(), 3);
    assert_eq!((row.badge(), row.icon_name()), (String::new(), String::new()));
    row.set_icon_name("f.c");
    row.set_icon_name("f.c"); // unchanged
    assert_eq!(count.get(), 4);
    row.set_icon_name("");
    assert_eq!(row.icon_name(), "");
    assert_eq!(count.get(), 5);
    row.set_glyph("folder");
    assert_eq!(row.glyph(), "folder");
    assert_eq!(count.get(), 6);

    row.set_loaded(false);
    row.set_bm_id(7);
    assert!(!row.loaded());
    assert_eq!(row.bm_id(), 7);
    assert_eq!(count.get(), 6);
    assert!(row.is("file") && !row.is("dir"));
}

fn insert_and_remove_at() {
    let root = RowObj::new_root();
    file(&root, "a", "/a");
    file(&root, "c", "/c");
    let b = root.insert(1, false, "file", "b", "b", "/b").unwrap();
    let d = root.insert(99, true, "dir", "d", "d", "/d").unwrap();
    assert_eq!(root.n_children(), 4);
    assert!(root.child(1).as_ref() == Some(&b));
    assert!(root.child(3).as_ref() == Some(&d));
    assert!(d.is_container() && !b.is_container());
    assert!(b.parent_or_root().as_ref() == Some(&root));

    root.remove_at(1);
    assert!(b.parent_or_root().is_none());
    assert_eq!(root.child(1).unwrap().name(), "c");
    root.remove_at(10); // out of range: nothing
    assert_eq!(root.n_children(), 3);
}

/// A level made aside then inserted at once: one model change
fn insert_rows() {
    let root = RowObj::new_root();
    file(&root, "z", "/z");
    let changes = Rc::new(Cell::new(0));
    let counted = changes.clone();
    root.children_model().unwrap().connect_items_changed(move |_, _, _, _| counted.set(counted.get() + 1));
    let d = root.new_child(true, "dir", "d", "d", "/d").unwrap();
    d.append("-", "", "...", "");
    let f = root.new_child(false, "file", "f", "f", "/f").unwrap();
    assert_eq!(root.n_children(), 1);
    root.insert_rows(0, &[d.clone(), f.clone()]);
    assert_eq!(changes.get(), 1);
    assert_eq!(root.children().iter().map(RowObj::name).collect::<Vec<_>>(), ["d", "f", "z"]);
    assert!(root.child(0).as_ref() == Some(&d));
    assert_eq!((d.index(), f.index()), (Some(0), Some(1)));
    assert_eq!(d.n_children(), 1);
    assert!(d.parent().is_none());
    root.insert_rows(0, &[]);
    assert_eq!(changes.get(), 1);
}

/// The position stays right when rows move before it (the hint is checked)
fn index_after_moves() {
    let root = RowObj::new_root();
    let c = file(&root, "c", "/c");
    assert_eq!(c.index(), Some(0));
    root.insert(0, false, "file", "a", "a", "/a");
    root.insert(1, false, "file", "b", "b", "/b");
    assert_eq!(c.index(), Some(2));
    root.remove_at(0);
    assert_eq!(c.index(), Some(1));
    c.remove();
    assert_eq!(c.index(), None);
    assert_eq!(root.n_children(), 1);
}

/// The safe API: fields, tree walks, edits, lookup and "changed"
fn safe_api() {
    let root = RowObj::new_root();
    assert!(root.is_root() && root.is_container() && root.parent_or_root().is_none());
    let d = root.append_container("dir", "d", "D", "/d").unwrap();
    let f = d.append("file", "f.txt", "f.txt", b"/d/f.txt".as_slice()).unwrap();
    assert!(f.append("file", "x", "x", "/x").is_none(), "a leaf takes no child");
    assert!(d.is("dir") && !d.is("file") && f.path_is("/d/f.txt"));
    assert_eq!((d.type_name(), d.name(), d.label(), d.path()), ("dir".into(), "d".into(), "D".into(), "/d".into()));
    assert_eq!(f.path_bytes(), b"/d/f.txt");
    assert_eq!(f.name_bytes(), b"f.txt");
    assert!(d.parent().is_none(), "the root is no parent");
    assert!(d.parent_or_root() == Some(root.clone()));
    assert!(f.parent() == Some(d.clone()));
    assert_eq!((f.depth(), d.depth()), (2, 1));
    assert!(f.is_descendant(&d) && f.is_descendant(&root) && !d.is_descendant(&f));
    let a = root.insert(0, false, "file", "a", "a", "/a").unwrap();
    assert_eq!((a.index(), d.index()), (Some(0), Some(1)));
    assert_eq!(root.children().iter().map(|r| r.name()).collect::<Vec<_>>(), ["a", "d"]);
    assert_eq!(root.children_model().unwrap().n_items(), 2);
    assert!(a.children_model().is_none());
    assert!(root.child(5).is_none());
    // Lookup
    assert!(root.find_by_path("/d/f.txt") == Some(f.clone()));
    assert!(root.find_by_path("/none").is_none());
    assert!(root.find(&mut |r| r.is("file") && r.name() == "a") == Some(a.clone()));
    // Fields and "changed" (only on a change)
    let n = Rc::new(Cell::new(0));
    let n2 = n.clone();
    f.connect_changed(move |_| n2.set(n2.get() + 1));
    f.set_label("F");
    f.set_label("F");
    f.set_badge("M");
    f.set_icon_name("text-x-generic");
    f.set_glyph("unknown");
    assert_eq!(
        (f.label(), f.badge(), f.icon_name(), f.glyph()),
        ("F".into(), "M".into(), "text-x-generic".into(), "unknown".into())
    );
    assert_eq!(n.get(), 4);
    f.set_loaded(false);
    f.set_bm_id(7);
    assert!(!f.loaded() && f.bm_id() == 7);
    // Removal: the rows held stay usable, detached
    f.remove();
    assert!(d.n_children() == 0 && f.parent_or_root().is_none() && f.index().is_none());
    root.remove_at(0);
    assert!(a.parent_or_root().is_none());
    root.remove_children();
    assert_eq!(root.n_children(), 0);
    assert!(d.parent_or_root().is_none());
}

/// The texts equal to the name share it: each set apart, and back, without
/// touching the others
fn shared_strings() {
    let root = RowObj::new_root();
    let row = file(&root, "main.c", "/w/main.c");
    let other = file(&root, "main.c", "/v/main.c");
    row.set_icon_name("main.c");
    row.set_label("other");
    assert_eq!((row.label(), row.name(), row.icon_name()), ("other".into(), "main.c".into(), "main.c".into()));
    row.set_label("main.c");
    row.set_icon_name("");
    assert_eq!((row.label(), row.name(), row.icon_name()), ("main.c".into(), "main.c".into(), "".into()));
    row.set_badge("M");
    assert_eq!((row.badge(), row.glyph(), other.badge()), ("M".into(), "".into(), "".into()));
    row.set_badge("");
    assert_eq!(row.badge(), "");
    // A name that is not UTF-8 keeps its bytes
    let odd = root.append("file", b"a\xff".as_slice(), "a?", b"/a\xff".as_slice()).unwrap();
    assert_eq!((odd.name_bytes(), odd.path_bytes()), (b"a\xff".to_vec(), b"/a\xff".to_vec()));
    assert_eq!(odd.name(), "a\u{fffd}");
}
