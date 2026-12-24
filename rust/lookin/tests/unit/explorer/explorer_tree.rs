//! Unit tests of explorer_tree (rust/lookin/src/explorer/explorer_tree.rs):
//! visible rows and positions, selection and its signal (again on the same
//! row), expansion by the API and by the expander (row-toggled), collapsing
//! moving the selection to the collapsed row, the row widgets (inline
//! badge, git class, badge label), activation after the click, swapping
//! states, rows removed, scrolling and the page size, row_at. Needs a
//! display: skipped without one.

use crate::support::app::spin;
use crate::support::display::{no_display, window};
use crate::support::widget_tree::{children, has_class, is_type};
use crate::support::{borrowed, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::translate::from_glib_full;
use gtk4::glib;
use gtk4::prelude::*;
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::explorer_tree::ExplorerTreeObj;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint};
use std::ptr::null_mut;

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
    // SAFETY: the live tree and its rows throughout
    unsafe {
        assert!(is_type(tree.widget().as_ptr(), g::gtk_list_view_get_type()));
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
}

fn label_of(w: *mut GtkWidget, cls: &str) -> *mut GtkWidget {
    // SAFETY: a type function
    let label_type = unsafe { g::gtk_label_get_type() };
    if is_type(w, label_type) && has_class(w, cls) {
        return w;
    }
    for c in children(w) {
        let found = label_of(c, cls);
        if !found.is_null() {
            return found;
        }
    }
    null_mut()
}

/// The row widget (expander) of row: the one row_at() finds at its middle
fn row_widget(view: *mut GtkWidget, row: &RowObj) -> *mut GtkWidget {
    for c in children(view) {
        // SAFETY: live widgets; the expander's item is a new reference
        unsafe {
            let exp = g::gtk_widget_get_first_child(c);
            if !exp.is_null() && is_type(exp, g::gtk_tree_expander_get_type()) {
                let item: Option<glib::Object> = from_glib_full(g::gtk_tree_expander_get_item(exp.cast()).cast::<gobject::GObject>());
                if item.as_ref() == Some(row.upcast_ref()) {
                    return exp;
                }
            }
        }
    }
    null_mut()
}

fn label(w: *mut GtkWidget) -> Option<String> {
    // SAFETY: a live label
    unsafe { borrowed(g::gtk_label_get_label(w.cast())).map(str::to_string) }
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn widgets() {
    if no_display() {
        return;
    }
    let tree = new_tree();
    // SAFETY: the live tree, its rows and widgets throughout
    unsafe {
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
        let view: *mut GtkWidget = tree.widget().as_ptr().cast();
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), view);
        g::gtk_widget_set_size_request(scroll, 300, 200);
        let win = window(scroll);
        spin(100);

        let w = row_widget(view, &file);
        assert!(!w.is_null());
        let name = label_of(w, "row-name");
        let badge = label_of(w, "row-badge");
        assert_eq!(label(name).as_deref(), Some("m &lt;&amp;&gt;.c"));
        assert!(has_class(name, "git-modified"));
        assert!(visible(badge));
        assert_eq!(label(badge).as_deref(), Some("<span weight=\"bold\">M</span>"));
        assert_eq!(g::gtk_label_get_max_width_chars(badge.cast()), 8);
        // A change redraws: deleted
        file.set_badge("<b>D</b>");
        assert!(!has_class(name, "git-modified"));
        assert!(has_class(name, "git-deleted"));
        file.set_badge("");
        assert!(!has_class(name, "git-deleted"));
        assert!(!visible(badge));

        // A bookmark: the target after the name, in the same label
        let w = row_widget(view, &bm);
        let name = label_of(w, "row-name");
        let badge = label_of(w, "row-badge");
        assert_eq!(label(name).as_deref(), Some("Mark  <i>/t</i>"));
        assert!(!visible(badge));
        // No git class for an unknown letter
        let w = row_widget(view, &plain);
        assert!(!has_class(label_of(w, "row-name"), "git-added"));
        assert!(visible(label_of(w, "row-badge")));

        // row_at: the row in the middle of its widget
        let inp = gtk4::graphene::ffi::graphene_point_t { x: 10.0, y: 5.0 };
        let mut at = gtk4::graphene::ffi::graphene_point_t { x: 0.0, y: 0.0 };
        let bw = row_widget(view, &bm);
        assert!(g::gtk_widget_compute_point(bw, view, &inp, &mut at) != 0);
        assert!(tree.row_at(at.x as f64, at.y as f64) == Some(bm.clone()));
        assert!(tree.row_at(10.0, 190.0).is_none());

        // The expander (as a click, bound rows only): row-toggled too
        let sel = g::gtk_list_view_get_model(view.cast());
        let model: *mut g::GtkTreeListModel = g::gtk_single_selection_get_model(sel.cast()).cast();
        let lr = g::gtk_tree_list_model_get_row(model, 3);
        events_clear();
        g::gtk_tree_list_row_set_expanded(lr, 1);
        assert_eq!(events(), "[toggled dir 1]");
        g::gtk_tree_list_row_set_expanded(lr, 0);
        assert_eq!(events(), "[toggled dir 1][toggled dir 0]");
        gobject::g_object_unref(lr.cast());
        events_clear();

        // Activation: after the click, in an idle
        gobject::g_signal_emit_by_name(view.cast(), c"activate".as_ptr(), 1 as c_uint);
        assert_eq!(events(), "");
        spin(50);
        assert_eq!(events(), "[activated bm]");

        g::gtk_window_destroy(win.cast());
        spin(20);
        drop(tree);
    }
}

fn assert_close(a: f64, b: f64, eps: f64) {
    assert!((a - b).abs() < eps, "{a} != {b} (within {eps})");
}

fn swap_scroll() {
    if no_display() {
        return;
    }
    let tree = new_tree();
    // SAFETY: the live tree, its rows and widgets throughout
    unsafe {
        let root = tree.root();
        for i in 0..60 {
            let n = format!("n{i}");
            append(&root, "file", &n, &n, &n, false);
        }
        let view: *mut GtkWidget = tree.widget().as_ptr().cast();
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), view);
        g::gtk_widget_set_size_request(scroll, 200, 150);
        let win = window(scroll);
        spin(100);
        let vadj = g::gtk_scrollable_get_vadjustment(view.cast());
        let h = g::gtk_adjustment_get_upper(vadj) / 60.0;
        assert!(h > 0.0);
        let page = tree.page_rows();
        assert_eq!(page, (g::gtk_adjustment_get_page_size(vadj) / h) as c_int);
        let r30 = tree.visible_row(30).expect("row 30");
        tree.scroll_to(Some(&r30), 0.0);
        assert_close(g::gtk_adjustment_get_value(vadj), 30.0 * h, 0.01);
        tree.scroll_to(Some(&r30), 1.0);
        assert_close(g::gtk_adjustment_get_value(vadj), 31.0 * h - g::gtk_adjustment_get_page_size(vadj), 0.01);
        tree.scroll_to(tree.visible_row(0).as_ref(), 1.0);
        assert_eq!(g::gtk_adjustment_get_value(vadj), 0.0);
        tree.scroll_to(tree.visible_row(59).as_ref(), 0.0);
        assert_close(g::gtk_adjustment_get_value(vadj), g::gtk_adjustment_get_upper(vadj) - g::gtk_adjustment_get_page_size(vadj), 0.01);
        tree.select(&r30);
        tree.scroll_to(Some(&r30), 0.0);
        spin(50);
        let before = g::gtk_adjustment_get_value(vadj);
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
        let end = glib::ffi::g_get_monotonic_time() + 2 * 1_000_000;
        while g::gtk_adjustment_get_value(vadj) != before && glib::ffi::g_get_monotonic_time() < end {
            spin(10);
        }
        assert_eq!(g::gtk_adjustment_get_value(vadj), before);
        // The selection signal follows the swapped-in content
        tree.select(&tree.visible_row(2).expect("row 2"));
        assert_eq!(events(), "[sel n2]");
        drop(other);
        g::gtk_window_destroy(win.cast());
        spin(20);
        drop(tree);
    }
}
