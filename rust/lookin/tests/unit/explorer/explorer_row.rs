//! explorer_row: the explorer row tree (children, parent links, lookup,
//! "changed" notifications).

use crate::support::{borrowed, cstr, Suite};
use gtk4::glib::gobject_ffi as gobject;
use lookin::explorer::explorer_row::*;
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::ptr::{null, null_mut};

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

type Row = *mut ExplorerRow;

fn opt(s: Option<&str>) -> Option<CString> {
    s.map(cstr)
}

fn p(c: &Option<CString>) -> *const c_char {
    c.as_ref().map_or(null(), |c| c.as_ptr())
}

fn root_new() -> Row {
    // SAFETY: a new root row
    unsafe { explorer_row_new_root() }
}

fn append(parent: Row, t: &str, name: &str, label: Option<&str>, path: Option<&str>) -> Row {
    let (t, n, l, pa) = (cstr(t), cstr(name), opt(label), opt(path));
    // SAFETY: a live parent, C strings or NULL
    unsafe { explorer_row_append(parent, t.as_ptr(), n.as_ptr(), p(&l), p(&pa)) }
}

fn append_container(parent: Row, t: &str, name: &str, label: &str, path: &str) -> Row {
    let (t, n, l, pa) = (cstr(t), cstr(name), cstr(label), cstr(path));
    // SAFETY: a live parent, C strings
    unsafe { explorer_row_append_container(parent, t.as_ptr(), n.as_ptr(), l.as_ptr(), pa.as_ptr()) }
}

fn insert(parent: Row, position: c_uint, container: bool, t: &str, name: &str, label: &str, path: &str) -> Row {
    let (t, n, l, pa) = (cstr(t), cstr(name), cstr(label), cstr(path));
    // SAFETY: a live parent, C strings
    unsafe { explorer_row_insert(parent, position, container.into(), t.as_ptr(), n.as_ptr(), l.as_ptr(), pa.as_ptr()) }
}

fn new_child(parent: Row, container: bool, t: &str, name: &str, label: &str, path: &str) -> Row {
    let (t, n, l, pa) = (cstr(t), cstr(name), cstr(label), cstr(path));
    // SAFETY: a live parent, C strings; a new reference
    unsafe { explorer_row_new_child(parent, container.into(), t.as_ptr(), n.as_ptr(), l.as_ptr(), pa.as_ptr()) }
}

fn n_children(row: Row) -> c_uint {
    // SAFETY: a live row
    unsafe { explorer_row_n_children(row) }
}

fn child(row: Row, i: c_uint) -> Row {
    // SAFETY: a live row
    unsafe { explorer_row_child(row, i) }
}

fn parent_of(row: Row) -> Row {
    // SAFETY: a live row
    unsafe { explorer_row_get_parent(row) }
}

fn index(row: Row) -> c_int {
    // SAFETY: a live row
    unsafe { explorer_row_index(row) }
}

fn r(row: Row) -> &'static ExplorerRow {
    assert!(!row.is_null());
    // SAFETY: a live row, read while it lives
    unsafe { &*row }
}

fn s(ptr: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of a live row
    unsafe { borrowed(ptr) }
}

fn obj_ref(row: Row) -> Row {
    // SAFETY: a live row
    unsafe { gobject::g_object_ref(row.cast()) as Row }
}

fn unref(row: Row) {
    // SAFETY: a reference the case owns
    unsafe { gobject::g_object_unref(row.cast()) };
}

fn append_and_parents() {
    let root = root_new();
    let dir = append_container(root, "dir", "src", "📁 src", "/w/src");
    let file = append(dir, "file", "main.c", Some("📄 main.c"), Some("/w/src/main.c"));
    let top = append(root, "file", "README", None, None);

    assert_eq!(n_children(root), 2);
    assert!(child(root, 0) == dir);
    assert!(child(root, 2).is_null());
    assert_eq!(s(r(top).label), Some("")); // NULL stored as ""
    assert_eq!(s(r(top).badge), Some(""));
    assert!(r(top).loaded != 0);

    // Top-level rows have no visible parent
    assert!(parent_of(dir).is_null());
    assert!(parent_of(file) == dir);
    // SAFETY: live rows
    unsafe {
        assert_eq!(explorer_row_depth(dir), 1);
        assert_eq!(explorer_row_depth(file), 2);
    }
    assert_eq!(index(top), 1);
    // SAFETY: live rows
    unsafe {
        assert!(explorer_row_is_descendant(file, dir) != 0);
        assert!(explorer_row_is_descendant(dir, file) == 0);
    }

    // Only containers can be expanded (have a children list)
    assert!(!r(dir).children.is_null());
    assert!(r(file).children.is_null());
    unref(root);
}

fn remove() {
    let root = root_new();
    let dir = append_container(root, "dir", "a", "a", "/a");
    let c = append(dir, "file", "b", Some("b"), Some("/a/b"));
    obj_ref(c); // held by a view after removal

    // SAFETY: a live row
    unsafe { explorer_row_remove_children(dir) };
    assert_eq!(n_children(dir), 0);
    assert!(!r(dir).children.is_null()); // still expandable
    assert!(r(c).parent.is_null()); // detached, no dangling parent
    assert_eq!(index(c), -1);
    unref(c);

    let kept = obj_ref(append(dir, "file", "c", Some("c"), Some("/a/c")));
    obj_ref(dir);
    // SAFETY: a live row
    unsafe { explorer_row_remove(dir) };
    assert_eq!(n_children(root), 0);
    unref(dir); // finalized: its children must not point to it
    assert!(r(kept).parent.is_null());
    unref(kept);
    unref(root);
}

unsafe extern "C" fn match_name(row: Row, data: *mut c_void) -> i32 {
    // SAFETY: a live row and the case's C string
    unsafe { glib::ffi::g_strcmp0((*row).name, data as *const c_char) == 0 }.into()
}

fn find() {
    let root = root_new();
    let a = append_container(root, "dir", "a", "a", "/a");
    let deep = append(a, "file", "x", Some("x"), Some("/a/x"));
    append(root, "file", "b", Some("b"), Some("/b"));

    // SAFETY: a live root, C strings or NULL
    unsafe {
        assert!(explorer_row_find_by_path(root, c"/a/x".as_ptr()) == deep);
        assert!(explorer_row_find_by_path(root, c"/nope".as_ptr()).is_null());
        assert!(explorer_row_find_by_path(root, null()).is_null());
        assert!(explorer_row_find(root, match_name, c"x".as_ptr() as *mut c_void) == deep);
        assert!(explorer_row_find(a, match_name, c"a".as_ptr() as *mut c_void).is_null()); // `from` excluded
    }
    unref(root);
}

unsafe extern "C" fn on_changed(_row: Row, data: *mut c_void) {
    // SAFETY: data is the case's counter
    unsafe { *(data as *mut i32) += 1 };
}

fn set_str(f: unsafe extern "C" fn(Row, *const c_char), row: Row, v: Option<&str>) {
    let c = opt(v);
    // SAFETY: a live row, NULL or a C string
    unsafe { f(row, p(&c)) };
}

fn changed_signal() {
    let root = root_new();
    let row = append(root, "file", "f", Some("f"), Some("/f"));
    let mut count = 0i32;
    // SAFETY: the "changed" signal of a row, a handler of its signature;
    // count outlives the row
    unsafe {
        let handler: unsafe extern "C" fn(Row, *mut c_void) = on_changed;
        gobject::g_signal_connect_data(
            row.cast(),
            c"changed".as_ptr(),
            Some(std::mem::transmute::<unsafe extern "C" fn(Row, *mut c_void), unsafe extern "C" fn()>(handler)),
            (&mut count as *mut i32).cast(),
            None,
            0,
        );
    }
    let count = &mut count as *mut i32;
    // SAFETY: count is read on this thread after each emission
    let n = || unsafe { std::ptr::read_volatile(count) };

    set_str(explorer_row_set_label, row, Some("📄 f"));
    set_str(explorer_row_set_badge, row, Some("<b>M</b>"));
    assert_eq!(n(), 2);
    set_str(explorer_row_set_label, row, Some("📄 f")); // unchanged: no notification
    set_str(explorer_row_set_badge, row, None); // NULL = ""
    assert_eq!(n(), 3);
    assert_eq!(s(r(row).badge), Some(""));
    assert_eq!(s(r(row).icon_name), Some(""));
    set_str(explorer_row_set_icon_name, row, Some("f.c"));
    set_str(explorer_row_set_icon_name, row, Some("f.c")); // unchanged
    assert_eq!(n(), 4);
    set_str(explorer_row_set_icon_name, row, None);
    assert_eq!(s(r(row).icon_name), Some(""));
    assert_eq!(n(), 5);
    set_str(explorer_row_set_glyph, row, Some("folder"));
    assert_eq!(s(r(row).glyph), Some("folder"));
    assert_eq!(n(), 6);

    // SAFETY: a live row
    unsafe {
        explorer_row_set_loaded(row, 0);
        explorer_row_set_bm_id(row, 7);
    }
    assert!(r(row).loaded == 0);
    assert_eq!(r(row).bm_id, 7);
    assert_eq!(n(), 6);
    // SAFETY: a live row or NULL, a C string
    unsafe {
        assert!(explorer_row_is(row, c"file".as_ptr()) != 0);
        assert!(explorer_row_is(null_mut(), c"file".as_ptr()) == 0);
    }
    unref(root);
}

fn name_of(row: Row) -> Option<&'static str> {
    s(r(row).name)
}

fn insert_and_remove_at() {
    let root = root_new();
    append(root, "file", "a", Some("a"), Some("/a"));
    append(root, "file", "c", Some("c"), Some("/c"));
    let b = insert(root, 1, false, "file", "b", "b", "/b");
    let d = insert(root, 99, true, "dir", "d", "d", "/d");
    assert_eq!(n_children(root), 4);
    assert!(child(root, 1) == b);
    assert!(child(root, 3) == d);
    assert!(!r(d).children.is_null());
    assert!(r(b).children.is_null());
    assert!(r(b).parent == root);

    obj_ref(b);
    // SAFETY: a live root
    unsafe { explorer_row_remove_at(root, 1) };
    assert!(r(b).parent.is_null());
    assert_eq!(name_of(child(root, 1)), Some("c"));
    // SAFETY: a live root
    unsafe { explorer_row_remove_at(root, 10) }; // out of range: nothing
    assert_eq!(n_children(root), 3);
    unref(b);
    unref(root);
}

unsafe extern "C" fn on_items_changed(_model: *mut c_void, _position: c_uint, _removed: c_uint, _added: c_uint, data: *mut c_void) {
    // SAFETY: data is the case's counter
    unsafe { *(data as *mut u32) += 1 };
}

/// A level made aside then inserted at once: one model change
fn insert_rows() {
    let root = root_new();
    append(root, "file", "z", Some("z"), Some("/z"));
    let mut changes = 0u32;
    // SAFETY: the GListModel signal of the root's store, a handler of its
    // signature; changes outlives the root
    unsafe {
        let handler: unsafe extern "C" fn(*mut c_void, c_uint, c_uint, c_uint, *mut c_void) = on_items_changed;
        gobject::g_signal_connect_data(
            r(root).children.cast(),
            c"items-changed".as_ptr(),
            Some(std::mem::transmute::<unsafe extern "C" fn(*mut c_void, c_uint, c_uint, c_uint, *mut c_void), unsafe extern "C" fn()>(handler)),
            (&mut changes as *mut u32).cast(),
            None,
            0,
        );
    }
    // SAFETY: a new array of row references
    let rows = unsafe { glib::ffi::g_ptr_array_new_with_free_func(Some(unref_item)) };
    let d = new_child(root, true, "dir", "d", "d", "/d");
    append(d, "-", "", Some("..."), Some(""));
    // SAFETY: the array takes the new references
    unsafe {
        glib::ffi::g_ptr_array_add(rows, d.cast());
        glib::ffi::g_ptr_array_add(rows, new_child(root, false, "file", "f", "f", "/f").cast());
    }
    assert_eq!(n_children(root), 1);
    // SAFETY: a live root and an array of rows
    unsafe {
        explorer_row_insert_rows(root, 0, rows.cast());
        glib::ffi::g_ptr_array_unref(rows);
    }
    // SAFETY: changes written by the handler on this thread
    assert_eq!(unsafe { std::ptr::read_volatile(&changes) }, 1);
    assert_eq!(n_children(root), 3);
    assert!(child(root, 0) == d);
    assert_eq!(name_of(child(root, 1)), Some("f"));
    assert_eq!(name_of(child(root, 2)), Some("z"));
    assert_eq!(n_children(d), 1);
    assert!(parent_of(d).is_null());
    unref(root);
}

/// The position stays right when rows move before it (the hint is checked)
fn index_after_moves() {
    let root = root_new();
    let c = append(root, "file", "c", Some("c"), Some("/c"));
    assert_eq!(index(c), 0);
    insert(root, 0, false, "file", "a", "a", "/a");
    insert(root, 1, false, "file", "b", "b", "/b");
    assert_eq!(index(c), 2);
    // SAFETY: a live root
    unsafe { explorer_row_remove_at(root, 0) };
    assert_eq!(index(c), 1);
    obj_ref(c);
    // SAFETY: a live row
    unsafe { explorer_row_remove(c) };
    assert_eq!(index(c), -1);
    assert_eq!(n_children(root), 1);
    unref(c);
    unref(root);
}


/// g_object_unref() as a GDestroyNotify
unsafe extern "C" fn unref_item(p: *mut std::ffi::c_void) {
    // SAFETY: a row reference of the array
    unsafe { gobject::g_object_unref(p.cast()) };
}

/// The safe API: fields, tree walks, edits, lookup and "changed"
fn safe_api() {
    use gtk4::gio::prelude::ListModelExt;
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
    let n = std::rc::Rc::new(std::cell::Cell::new(0));
    let n2 = n.clone();
    f.connect_changed(move |_| n2.set(n2.get() + 1));
    f.set_label("F");
    f.set_label("F");
    f.set_badge("M");
    f.set_icon_name("text-x-generic");
    f.set_glyph("unknown");
    assert_eq!((f.label(), f.badge(), f.icon_name(), f.glyph()), ("F".into(), "M".into(), "text-x-generic".into(), "unknown".into()));
    assert_eq!(n.get(), 4);
    f.set_loaded(false);
    f.set_bm_id(7);
    assert!(!f.loaded() && f.bm_id() == 7);
    // Raw round trip
    // SAFETY: a live row
    assert!(unsafe { RowObj::from_raw(f.as_raw()) } == Some(f.clone()));
    // SAFETY: NULL
    assert!(unsafe { RowObj::from_raw(null_mut()) }.is_none());
    // Removal: the rows held stay usable, detached
    f.remove();
    assert!(d.n_children() == 0 && f.parent_or_root().is_none() && f.index().is_none());
    root.remove_at(0);
    assert!(a.parent_or_root().is_none());
    root.remove_children();
    assert_eq!(root.n_children(), 0);
    assert!(d.parent_or_root().is_none());
}

/// The fields equal to the name share it, the empty ones share one "": each
/// set apart, and back, without touching the others
fn shared_strings() {
    let root = root_new();
    let row = append(root, "file", "main.c", Some("main.c"), Some("/w/main.c"));
    let other = append(root, "file", "main.c", Some("main.c"), Some("/v/main.c"));
    set_str(explorer_row_set_icon_name, row, Some("main.c"));
    assert!(r(row).label == r(row).name && r(row).icon_name == r(row).name);
    assert!(r(row).badge == r(row).glyph && r(row).badge == r(other).badge);
    assert!(r(other).name != r(row).name);

    set_str(explorer_row_set_label, row, Some("other"));
    assert_eq!(s(r(row).label), Some("other"));
    assert_eq!(s(r(row).name), Some("main.c"));
    assert_eq!(s(r(row).icon_name), Some("main.c"));
    set_str(explorer_row_set_label, row, Some("main.c"));
    set_str(explorer_row_set_icon_name, row, None);
    assert_eq!(s(r(row).icon_name), Some(""));
    assert_eq!(s(r(row).name), Some("main.c"));
    set_str(explorer_row_set_badge, row, Some("M"));
    assert_eq!(s(r(row).badge), Some("M"));
    assert_eq!(s(r(row).glyph), Some(""));
    assert_eq!(s(r(other).badge), Some(""));
    set_str(explorer_row_set_badge, row, None);
    assert_eq!(s(r(row).badge), Some(""));
    unref(root);
}
