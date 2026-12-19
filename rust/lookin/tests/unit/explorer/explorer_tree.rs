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
use crate::support::{borrowed, cstr, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::glib::gobject_ffi as gobject;
use lookin::explorer::explorer_row::*;
use lookin::explorer::explorer_tree::*;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, c_void};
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

type Row = *mut ExplorerRow;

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

fn name(row: Row) -> String {
    // SAFETY: a live row
    unsafe { borrowed((*row).name) }.unwrap_or("").to_string()
}

unsafe extern "C" fn on_selection(tree: Tree, _data: *mut c_void) {
    // SAFETY: the tree emitting the signal
    let row = unsafe { explorer_tree_get_selected(tree) };
    push(format!("[sel {}]", if row.is_null() { "-".to_string() } else { name(row) }));
}

unsafe extern "C" fn on_toggled(_tree: Tree, row: Row, expanded: c_int, _data: *mut c_void) {
    push(format!("[toggled {} {}]", name(row), expanded));
}

unsafe extern "C" fn on_activated(_tree: Tree, row: Row, _data: *mut c_void) {
    push(format!("[activated {}]", name(row)));
}

fn connect(instance: Tree, signal: &std::ffi::CStr, handler: unsafe extern "C" fn()) {
    // SAFETY: a live GObject; the handler has the signal's signature
    unsafe { gobject::g_signal_connect_data(instance.cast(), signal.as_ptr(), Some(handler), null_mut(), None, 0) };
}

fn new_tree() -> Tree {
    // SAFETY: GTK is started; handlers of the signals' signatures
    unsafe {
        let tree = explorer_tree_new();
        assert!(gobject::g_type_check_instance_is_a(tree.cast(), explorer_tree_get_type()) != 0);
        let sel: unsafe extern "C" fn(Tree, *mut c_void) = on_selection;
        let tog: unsafe extern "C" fn(Tree, Row, c_int, *mut c_void) = on_toggled;
        let act: unsafe extern "C" fn(Tree, Row, *mut c_void) = on_activated;
        connect(tree, c"selection-changed", std::mem::transmute::<_, unsafe extern "C" fn()>(sel));
        connect(tree, c"row-toggled", std::mem::transmute::<_, unsafe extern "C" fn()>(tog));
        connect(tree, c"row-activated", std::mem::transmute::<_, unsafe extern "C" fn()>(act));
        events_clear();
        tree
    }
}

fn append(parent: Row, ty: &str, n: &str, label: &str, path: &str, container: bool) -> Row {
    let (t, n, l, p) = (cstr(ty), cstr(n), cstr(label), cstr(path));
    // SAFETY: a live row, C strings
    unsafe {
        if container {
            explorer_row_append_container(parent, t.as_ptr(), n.as_ptr(), l.as_ptr(), p.as_ptr())
        } else {
            explorer_row_append(parent, t.as_ptr(), n.as_ptr(), l.as_ptr(), p.as_ptr())
        }
    }
}

/// a (b (c, d), e), f
fn fill(tree: Tree) -> [Row; 6] {
    // SAFETY: a live tree
    let root = unsafe { explorer_tree_get_root(tree) };
    let a = append(root, "dir", "a", "a", "/a", true);
    let b = append(a, "dir", "b", "b", "/a/b", true);
    let c = append(b, "file", "c", "c", "/a/b/c", false);
    let d = append(b, "file", "d", "d", "/a/b/d", false);
    let e = append(a, "file", "e", "e", "/a/e", false);
    let f = append(root, "file", "f", "f", "/f", false);
    [a, b, c, d, e, f]
}

fn rows() {
    if no_display() {
        return;
    }
    let tree = new_tree();
    let r = fill(tree);
    // SAFETY: the live tree and its rows throughout
    unsafe {
        assert!(is_type(explorer_tree_get_widget(tree).cast(), g::gtk_list_view_get_type()));
        assert!((*explorer_tree_get_root(tree)).is_root != 0);
        assert_eq!(explorer_tree_n_visible(tree), 2);
        assert!(explorer_tree_visible_row(tree, 1) == r[5]);
        assert!(explorer_tree_visible_row(tree, 2).is_null());
        assert_eq!(explorer_tree_position(tree, r[2]), -1);
        assert_eq!(explorer_tree_position(tree, null_mut()), -1);
        assert!(explorer_tree_select(tree, r[2]) == 0);
        assert_eq!(events(), "");

        // expand_to: every ancestor, toggled outermost first
        explorer_tree_expand_to(tree, r[3]);
        assert_eq!(events(), "[toggled a 1][toggled b 1]");
        assert_eq!(explorer_tree_n_visible(tree), 6);
        assert_eq!(explorer_tree_position(tree, r[3]), 3);
        assert_eq!(explorer_tree_position(tree, r[5]), 5);
        assert!(explorer_tree_is_expanded(tree, r[1]) != 0);
        assert!(explorer_tree_is_expanded(tree, r[2]) == 0);
        events_clear();

        // A leaf or an unchanged row: nothing
        explorer_tree_set_expanded(tree, r[2], 1);
        explorer_tree_set_expanded(tree, r[0], 1);
        assert_eq!(events(), "");

        assert!(explorer_tree_select(tree, r[3]) != 0);
        assert_eq!(events(), "[sel d]");
        assert!(explorer_tree_select(tree, r[3]) != 0);
        assert_eq!(events(), "[sel d][sel d]");
        events_clear();

        // Collapsing an ancestor of the selection selects it
        explorer_tree_toggle_expanded(tree, r[0]);
        assert_eq!(explorer_tree_n_visible(tree), 2);
        assert!(explorer_tree_get_selected(tree) == r[0]);
        assert!(events().contains("[sel a][toggled a 0]"));
        events_clear();

        explorer_tree_unselect_all(tree);
        assert!(explorer_tree_get_selected(tree).is_null());
        assert_eq!(events(), "[sel -]");
        events_clear();

        explorer_tree_set_expanded(tree, r[0], 1);
        events_clear();

        // collapse_all: the top-level rows
        explorer_tree_collapse_all(tree);
        assert_eq!(events(), "[toggled a 0]");
        assert!(explorer_tree_is_expanded(tree, r[1]) == 0); // hidden
        events_clear();

        // Contains: no longer after a removal
        assert!(explorer_tree_contains(tree, r[4]) != 0);
        gobject::g_object_ref(r[4].cast());
        explorer_row_remove(r[4]);
        assert!(explorer_tree_contains(tree, r[4]) == 0);
        assert!(explorer_tree_contains(tree, null_mut()) == 0);
        gobject::g_object_unref(r[4].cast());

        explorer_tree_clear(tree);
        assert_eq!(explorer_tree_n_visible(tree), 0);
        gobject::g_object_unref(tree.cast());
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
fn row_widget(view: *mut GtkWidget, row: Row) -> *mut GtkWidget {
    for c in children(view) {
        // SAFETY: live widgets; the expander's item is a new reference
        unsafe {
            let exp = g::gtk_widget_get_first_child(c);
            if !exp.is_null() && is_type(exp, g::gtk_tree_expander_get_type()) {
                let item = g::gtk_tree_expander_get_item(exp.cast());
                if !item.is_null() {
                    gobject::g_object_unref(item.cast());
                }
                if item == row.cast() {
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

fn set_badge(row: Row, badge: &str) {
    let b = cstr(badge);
    // SAFETY: a live row, a C string
    unsafe { explorer_row_set_badge(row, b.as_ptr()) };
}

fn widgets() {
    if no_display() {
        return;
    }
    let tree = new_tree();
    // SAFETY: the live tree, its rows and widgets throughout
    unsafe {
        let root = explorer_tree_get_root(tree);
        let file = append(root, "file", "m.c", "m <&>.c", "/m.c", false);
        explorer_row_set_icon_name(file, c"m.c".as_ptr());
        set_badge(file, "<span weight=\"bold\">M</span>");
        let bm = append(root, "bookmark", "bm", "Mark", "/t", false);
        explorer_row_set_glyph(bm, c"folder".as_ptr());
        set_badge(bm, "<i>/t</i>");
        let plain = append(root, "file", "p", "p", "/p", false);
        set_badge(plain, "<b>?</b>");
        let dir = append(root, "dir", "dir", "dir", "/dir", true);
        append(dir, "file", "in", "in", "/dir/in", false);
        let view: *mut GtkWidget = explorer_tree_get_widget(tree).cast();
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), view);
        g::gtk_widget_set_size_request(scroll, 300, 200);
        let win = window(scroll);
        spin(100);

        let w = row_widget(view, file);
        assert!(!w.is_null());
        let name = label_of(w, "row-name");
        let badge = label_of(w, "row-badge");
        assert_eq!(label(name).as_deref(), Some("m &lt;&amp;&gt;.c"));
        assert!(has_class(name, "git-modified"));
        assert!(visible(badge));
        assert_eq!(label(badge).as_deref(), Some("<span weight=\"bold\">M</span>"));
        assert_eq!(g::gtk_label_get_max_width_chars(badge.cast()), 8);
        // A change redraws: deleted
        set_badge(file, "<b>D</b>");
        assert!(!has_class(name, "git-modified"));
        assert!(has_class(name, "git-deleted"));
        set_badge(file, "");
        assert!(!has_class(name, "git-deleted"));
        assert!(!visible(badge));

        // A bookmark: the target after the name, in the same label
        let w = row_widget(view, bm);
        let name = label_of(w, "row-name");
        let badge = label_of(w, "row-badge");
        assert_eq!(label(name).as_deref(), Some("Mark  <i>/t</i>"));
        assert!(!visible(badge));
        // No git class for an unknown letter
        let w = row_widget(view, plain);
        assert!(!has_class(label_of(w, "row-name"), "git-added"));
        assert!(visible(label_of(w, "row-badge")));

        // row_at: the row in the middle of its widget
        let inp = gtk4::graphene::ffi::graphene_point_t { x: 10.0, y: 5.0 };
        let mut at = gtk4::graphene::ffi::graphene_point_t { x: 0.0, y: 0.0 };
        let bw = row_widget(view, bm);
        assert!(g::gtk_widget_compute_point(bw, view, &inp, &mut at) != 0);
        assert!(explorer_tree_row_at(tree, at.x as f64, at.y as f64) == bm);
        assert!(explorer_tree_row_at(tree, 10.0, 190.0).is_null());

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
        gobject::g_object_unref(tree.cast());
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
        let root = explorer_tree_get_root(tree);
        for i in 0..60 {
            let n = format!("n{i}");
            append(root, "file", &n, &n, &n, false);
        }
        let view: *mut GtkWidget = explorer_tree_get_widget(tree).cast();
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), view);
        g::gtk_widget_set_size_request(scroll, 200, 150);
        let win = window(scroll);
        spin(100);
        let vadj = g::gtk_scrollable_get_vadjustment(view.cast());
        let h = g::gtk_adjustment_get_upper(vadj) / 60.0;
        assert!(h > 0.0);
        let page = explorer_tree_page_rows(tree);
        assert_eq!(page, (g::gtk_adjustment_get_page_size(vadj) / h) as c_int);
        let r30 = explorer_tree_visible_row(tree, 30);
        explorer_tree_scroll_to(tree, r30, 0.0);
        assert_close(g::gtk_adjustment_get_value(vadj), 30.0 * h, 0.01);
        explorer_tree_scroll_to(tree, r30, 1.0);
        assert_close(g::gtk_adjustment_get_value(vadj), 31.0 * h - g::gtk_adjustment_get_page_size(vadj), 0.01);
        explorer_tree_scroll_to(tree, explorer_tree_visible_row(tree, 0), 1.0);
        assert_eq!(g::gtk_adjustment_get_value(vadj), 0.0);
        explorer_tree_scroll_to(tree, explorer_tree_visible_row(tree, 59), 0.0);
        assert_close(g::gtk_adjustment_get_value(vadj), g::gtk_adjustment_get_upper(vadj) - g::gtk_adjustment_get_page_size(vadj), 0.01);
        explorer_tree_select(tree, r30);
        explorer_tree_scroll_to(tree, r30, 0.0);
        spin(50);
        let before = g::gtk_adjustment_get_value(vadj);
        events_clear();

        // Swapped out: an empty tree, without "selection-changed"
        let st = explorer_tree_swap_state(tree, null_mut());
        assert!(!st.is_null());
        assert_eq!(explorer_tree_n_visible(tree), 0);
        assert!(explorer_tree_get_selected(tree).is_null());
        assert!(explorer_tree_get_root(tree) != root);
        append(explorer_tree_get_root(tree), "file", "other", "other", "other", false);
        spin(100);
        // Back: rows, selection and scroll position
        let other = explorer_tree_swap_state(tree, st);
        assert_eq!(events(), "");
        assert!(explorer_tree_get_root(tree) == root);
        assert!(explorer_tree_get_selected(tree) == r30);
        let end = glib::ffi::g_get_monotonic_time() + 2 * 1_000_000;
        while g::gtk_adjustment_get_value(vadj) != before && glib::ffi::g_get_monotonic_time() < end {
            spin(10);
        }
        assert_eq!(g::gtk_adjustment_get_value(vadj), before);
        // The selection signal follows the swapped-in content
        explorer_tree_select(tree, explorer_tree_visible_row(tree, 2));
        assert_eq!(events(), "[sel n2]");
        explorer_tree_state_free(other);
        explorer_tree_state_free(null_mut());
        g::gtk_window_destroy(win.cast());
        spin(20);
        gobject::g_object_unref(tree.cast());
    }
}
