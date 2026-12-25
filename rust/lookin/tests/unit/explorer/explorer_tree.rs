//! Unit tests of explorer_tree (rust/lookin/src/explorer/explorer_tree.rs):
//! visible rows and positions, selection and its signal (again on the same
//! row), expansion by the API and by the expander (row-toggled), collapsing
//! moving the selection to the collapsed row, the row widgets (inline
//! badge, git class, badge label), activation after the click, swapping
//! states, rows removed, scrolling and the page size, row_at. Needs a
//! display: skipped without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{all_of, has_class, is, to, visible, window};
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use gtk4::{Label, ListView, ScrolledWindow, SingleSelection, TreeExpander, TreeListModel, Widget};
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::explorer_tree::ExplorerTreeObj;
use std::cell::RefCell;
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "explorer_tree",
    display: true,
    cases: &[("rows", rows), ("widgets", widgets), ("swap_scroll", swap_scroll)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn events() -> String {
    EVENTS.with_borrow(|e| e.clone())
}

fn events_clear() {
    EVENTS.with_borrow_mut(String::clear);
}

fn push(s: String) {
    EVENTS.with_borrow_mut(|e| e.push_str(&s));
}

fn new_tree() -> ExplorerTreeObj {
    let tree = ExplorerTreeObj::new();
    assert_eq!(tree.type_().name(), "ExplorerTree");
    tree.connect_selection_changed(|tree| {
        push(format!("[sel {}]", tree.selected().map_or("-".to_string(), |row| row.name())));
    });
    tree.connect_row_toggled(|_, row, expanded| push(format!("[toggled {} {}]", row.name(), expanded as i32)));
    tree.connect_row_activated(|_, row| push(format!("[activated {}]", row.name())));
    events_clear();
    tree
}

fn append(parent: &RowObj, ty: &'static str, n: &str, label: &str, path: &str, container: bool) -> RowObj {
    if container {
        parent.append_container(ty, n, label, path).expect("a container")
    } else {
        parent.append(ty, n, label, path).expect("a container")
    }
}

/// a (b (c, d), e), f
fn fill(tree: &ExplorerTreeObj) -> [RowObj; 6] {
    let root = tree.root();
    let a = append(&root, "dir", "a", "a", "/a", true);
    let b = append(&a, "dir", "b", "b", "/a/b", true);
    let c = append(&b, "file", "c", "c", "/a/b/c", false);
    let d = append(&b, "file", "d", "d", "/a/b/d", false);
    let e = append(&a, "file", "e", "e", "/a/e", false);
    let f = append(&root, "file", "f", "f", "/f", false);
    [a, b, c, d, e, f]
}

fn rows() {
    if no_display() {
        return;
    }
    let tree = new_tree();
    let r = fill(&tree);
    assert!(is::<ListView>(tree.widget()));
    assert!(tree.root().is_root());
    assert_eq!(tree.n_visible(), 2);
    assert!(tree.visible_row(1) == Some(r[5].clone()));
    assert!(tree.visible_row(2).is_none());
    assert_eq!(tree.position(&r[2]), None);
    assert!(!tree.select(&r[2]));
    assert_eq!(events(), "");

    // expand_to: every ancestor, toggled outermost first
    tree.expand_to(&r[3]);
    assert_eq!(events(), "[toggled a 1][toggled b 1]");
    assert_eq!(tree.n_visible(), 6);
    assert_eq!(tree.position(&r[3]), Some(3));
    assert_eq!(tree.position(&r[5]), Some(5));
    assert!(tree.is_expanded(&r[1]));
    assert!(!tree.is_expanded(&r[2]));
    events_clear();

    // A leaf or an unchanged row: nothing
    tree.set_expanded(&r[2], true);
    tree.set_expanded(&r[0], true);
    assert_eq!(events(), "");

    assert!(tree.select(&r[3]));
    assert_eq!(events(), "[sel d]");
    assert!(tree.select(&r[3]));
    assert_eq!(events(), "[sel d][sel d]");
    events_clear();

    // Collapsing an ancestor of the selection selects it
    tree.toggle_expanded(&r[0]);
    assert_eq!(tree.n_visible(), 2);
    assert!(tree.selected() == Some(r[0].clone()));
    assert!(events().contains("[sel a][toggled a 0]"));
    events_clear();

    tree.unselect_all();
    assert!(tree.selected().is_none());
    assert_eq!(events(), "[sel -]");
    events_clear();

    tree.set_expanded(&r[0], true);
    events_clear();

    // collapse_all: the top-level rows
    tree.collapse_all();
    assert_eq!(events(), "[toggled a 0]");
    assert!(!tree.is_expanded(&r[1])); // hidden
    events_clear();

    // Contains: no longer after a removal
    assert!(tree.contains(&r[4]));
    r[4].remove();
    assert!(!tree.contains(&r[4]));

    tree.clear();
    assert_eq!(tree.n_visible(), 0);
    drop(tree);
}

fn label_of(w: &TreeExpander, class: &str) -> Label {
    all_of::<Label>(w).into_iter().find(|l| has_class(l, class)).expect("a label")
}

/// The row widget (expander) of row: the one row_at() finds at its middle
fn row_widget(view: &Widget, row: &RowObj) -> TreeExpander {
    let shown = all_of::<TreeExpander>(view);
    shown.into_iter().find(|e| e.item().as_ref() == Some(row.upcast_ref())).expect("the widget of the row")
}

fn widgets() {
    if no_display() {
        return;
    }
    let tree = new_tree();
    let root = tree.root();
    let file = append(&root, "file", "m.c", "m <&>.c", "/m.c", false);
    file.set_icon_name("m.c");
    file.set_badge("<span weight=\"bold\">M</span>");
    let bm = append(&root, "bookmark", "bm", "Mark", "/t", false);
    bm.set_glyph("folder");
    bm.set_badge("<i>/t</i>");
    let plain = append(&root, "file", "p", "p", "/p", false);
    plain.set_badge("<b>?</b>");
    let dir = append(&root, "dir", "dir", "dir", "/dir", true);
    append(&dir, "file", "in", "in", "/dir/in", false);
    let view: Widget = tree.widget().upcast();
    let scroll = ScrolledWindow::builder().child(&view).width_request(300).height_request(200).build();
    let win = window(&scroll);
    spin(100);

    let w = row_widget(&view, &file);
    let name = label_of(&w, "row-name");
    let badge = label_of(&w, "row-badge");
    assert_eq!(name.label(), "m &lt;&amp;&gt;.c");
    assert!(has_class(&name, "git-modified"));
    assert!(visible(&badge));
    assert_eq!(badge.label(), "<span weight=\"bold\">M</span>");
    assert_eq!(badge.max_width_chars(), 8);
    // A change redraws: deleted
    file.set_badge("<b>D</b>");
    assert!(!has_class(&name, "git-modified"));
    assert!(has_class(&name, "git-deleted"));
    file.set_badge("");
    assert!(!has_class(&name, "git-deleted"));
    assert!(!visible(&badge));

    // A bookmark: the target after the name, in the same label
    let w = row_widget(&view, &bm);
    let name = label_of(&w, "row-name");
    let badge = label_of(&w, "row-badge");
    assert_eq!(name.label(), "Mark  <i>/t</i>");
    assert!(!visible(&badge));
    // No git class for an unknown letter
    let w = row_widget(&view, &plain);
    assert!(!has_class(&label_of(&w, "row-name"), "git-added"));
    assert!(visible(&label_of(&w, "row-badge")));

    // row_at: the row in the middle of its widget
    let at = row_widget(&view, &bm).compute_point(&view, &gtk4::graphene::Point::new(10.0, 5.0)).unwrap();
    assert!(tree.row_at(at.x().into(), at.y().into()) == Some(bm.clone()));
    assert!(tree.row_at(10.0, 190.0).is_none());

    // The expander (as a click, bound rows only): row-toggled too
    let selection: SingleSelection = to::<ListView>(&view).model().unwrap().downcast().unwrap();
    let rows: TreeListModel = selection.model().unwrap().downcast().unwrap();
    let row = rows.row(3).unwrap();
    events_clear();
    row.set_expanded(true);
    assert_eq!(events(), "[toggled dir 1]");
    row.set_expanded(false);
    assert_eq!(events(), "[toggled dir 1][toggled dir 0]");
    events_clear();

    // Activation: after the click, in an idle
    view.emit_by_name::<()>("activate", &[&1u32]);
    assert_eq!(events(), "");
    spin(50);
    assert_eq!(events(), "[activated bm]");

    win.destroy();
    spin(20);
    drop(tree);
}

fn assert_close(a: f64, b: f64, eps: f64) {
    assert!((a - b).abs() < eps, "{a} != {b} (within {eps})");
}

fn swap_scroll() {
    if no_display() {
        return;
    }
    let tree = new_tree();
    let root = tree.root();
    for i in 0..60 {
        let n = format!("n{i}");
        append(&root, "file", &n, &n, &n, false);
    }
    let view: Widget = tree.widget().upcast();
    let scroll = ScrolledWindow::builder().child(&view).width_request(200).height_request(150).build();
    let win = window(&scroll);
    spin(100);
    let vadj = scroll.vadjustment();
    let h = vadj.upper() / 60.0;
    assert!(h > 0.0);
    let page = tree.page_rows();
    assert_eq!(page, (vadj.page_size() / h) as c_int);
    let r30 = tree.visible_row(30).expect("row 30");
    tree.scroll_to(Some(&r30), 0.0);
    assert_close(vadj.value(), 30.0 * h, 0.01);
    tree.scroll_to(Some(&r30), 1.0);
    assert_close(vadj.value(), 31.0 * h - vadj.page_size(), 0.01);
    tree.scroll_to(tree.visible_row(0).as_ref(), 1.0);
    assert_eq!(vadj.value(), 0.0);
    tree.scroll_to(tree.visible_row(59).as_ref(), 0.0);
    assert_close(vadj.value(), vadj.upper() - vadj.page_size(), 0.01);
    tree.select(&r30);
    tree.scroll_to(Some(&r30), 0.0);
    spin(50);
    let before = vadj.value();
    events_clear();

    // Swapped out: an empty tree, without "selection-changed"
    let st = tree.swap_state(None);
    assert_eq!(tree.n_visible(), 0);
    assert!(tree.selected().is_none());
    assert!(tree.root() != root);
    append(&tree.root(), "file", "other", "other", "other", false);
    spin(100);
    // Back: rows, selection and scroll position
    let other = tree.swap_state(Some(st));
    assert_eq!(events(), "");
    assert!(tree.root() == root);
    assert!(tree.selected() == Some(r30.clone()));
    let end = gtk4::glib::monotonic_time() + 2 * 1_000_000;
    while vadj.value() != before && gtk4::glib::monotonic_time() < end {
        spin(10);
    }
    assert_eq!(vadj.value(), before);
    // The selection signal follows the swapped-in content
    tree.select(&tree.visible_row(2).expect("row 2"));
    assert_eq!(events(), "[sel n2]");
    drop(other);
    win.destroy();
    spin(20);
    drop(tree);
}
