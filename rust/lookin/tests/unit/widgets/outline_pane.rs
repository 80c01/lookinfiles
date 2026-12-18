//! outline_pane (outline_pane.rs and outline_keys.rs): symbols grouped by
//! kind and in file order (s), the headings, the rows collapsed (c) and
//! kept collapsed across a refresh, the cursor followed (the entry gone to
//! when several share a line), the keys of a mode (Vim moves, Escape, q),
//! the search bar of each mode (the match, the wrap, the failure, Escape
//! back to where it started), the bar moved to a host, a detached pane.
//! Keys go to the key controllers as GTK would send them. Needs a display:
//! skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::code::code_outline_tree::*;
use lookin::glib::GPtrArray;
use lookin::widgets::outline_pane::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint, c_void};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "outline_pane",
    display: true,
    cases: &[
        ("grouped_and_sorted", grouped_and_sorted),
        ("collapse", collapse),
        ("follow_and_go", follow_and_go),
        ("keys", keys),
        ("search", search),
        ("search_host", search_host),
    ],
    ..Suite::BASE
};

// NavStyle (nav_keys.h)
const NAV_STYLE_NOTEPAD: c_int = 0;
const NAV_STYLE_VIM: c_int = 1;
const NAV_STYLE_EMACS: c_int = 2;
// CodeSymbolKind (code_symbol.h)
const CODE_SYM_FUNCTION: c_int = 0;
const CODE_SYM_METHOD: c_int = 1;
const CODE_SYM_TYPE: c_int = 3;
/// GTK_INVALID_LIST_POSITION (gtktypes.h)
const GTK_INVALID_LIST_POSITION: c_uint = u32::MAX;

struct World {
    win: *mut GtkWidget,
    #[allow(dead_code)]
    outer: *mut GtkWidget,
    host: *mut GtkWidget,
    pane: *mut Pane,
    width: Cell<c_int>,
    cursor: Cell<c_int>,
    style: Cell<c_int>,
    calls: RefCell<String>,
    entries: *mut GPtrArray,
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        // SAFETY: GTK initialized
        if unsafe { gffi::g_main_context_iteration(null_mut(), 0) } == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

unsafe extern "C" fn cb_go_to(data: *mut c_void, e: *const CodeOutlineEntry) {
    // SAFETY: the world given, the entry gone to
    unsafe {
        let name = borrowed((*e).name).unwrap();
        (*(data as *const World)).calls.borrow_mut().push_str(&format!("go_to {name};"));
    }
}

unsafe extern "C" fn cb_cursor_line(data: *mut c_void) -> c_int {
    // SAFETY: the world given
    unsafe { (*(data as *const World)).cursor.get() }
}

unsafe extern "C" fn cb_escape(data: *mut c_void) {
    // SAFETY: the world given
    unsafe { (*(data as *const World)).calls.borrow_mut().push_str("escape;") };
}

unsafe extern "C" fn cb_close(data: *mut c_void) {
    // SAFETY: the world given
    unsafe { (*(data as *const World)).calls.borrow_mut().push_str("close;") };
}

unsafe extern "C" fn cb_nav_style(data: *mut c_void) -> c_int {
    // SAFETY: the world given
    unsafe { (*(data as *const World)).style.get() }
}

unsafe extern "C" fn cb_panel_action(data: *mut c_void, action: c_int) {
    // SAFETY: the world given
    unsafe { (*(data as *const World)).calls.borrow_mut().push_str(&format!("panel {action};")) };
}

unsafe extern "C" fn cb_sort_changed(data: *mut c_void) {
    // SAFETY: the world given
    unsafe { (*(data as *const World)).calls.borrow_mut().push_str("sort;") };
}

static CALLBACKS: OutlinePaneCallbacks = OutlinePaneCallbacks {
    go_to: Some(cb_go_to),
    cursor_line: Some(cb_cursor_line),
    escape: Some(cb_escape),
    close: Some(cb_close),
    nav_style: Some(cb_nav_style),
    panel_action: Some(cb_panel_action),
    sort_changed: Some(cb_sort_changed),
};

fn entry_new(name: &str, detail: Option<&str>, container: Option<&str>, kind: c_int, line: c_int, column: c_int) -> *mut CodeOutlineEntry {
    let n = cstr(name);
    let d = detail.map(cstr);
    let c = container.map(cstr);
    // SAFETY: C strings or NULL
    unsafe {
        code_outline_entry_new(
            n.as_ptr(),
            d.as_ref().map_or(null(), |d| d.as_ptr()),
            c.as_ref().map_or(null(), |c| c.as_ptr()),
            kind,
            line,
            column,
        )
    }
}

fn add(a: *mut GPtrArray, e: *mut CodeOutlineEntry) {
    // SAFETY: an entries array
    unsafe { gffi::g_ptr_array_add(a.cast(), e.cast()) };
}

/// parse (function, 0), Parser (type, 2), read (method of Parser, 4),
/// main (function, 8), draw (function, 8, column 10)
fn symbols() -> *mut GPtrArray {
    let a = code_outline_entries_new();
    add(a, entry_new("parse", Some("int (void)"), None, CODE_SYM_FUNCTION, 0, 0));
    add(a, entry_new("Parser", None, None, CODE_SYM_TYPE, 2, 0));
    add(a, entry_new("read", None, Some("Parser"), CODE_SYM_METHOD, 4, 0));
    add(a, entry_new("main", None, None, CODE_SYM_FUNCTION, 8, 0));
    add(a, entry_new("draw", None, None, CODE_SYM_FUNCTION, 8, 10));
    // SAFETY: an entries array
    unsafe { code_outline_sort(a) };
    a
}

fn world() -> Box<World> {
    let mut w = Box::new(World {
        win: null_mut(),
        outer: null_mut(),
        host: null_mut(),
        pane: null_mut(),
        width: Cell::new(0),
        cursor: Cell::new(-1),
        style: Cell::new(NAV_STYLE_VIM),
        calls: RefCell::new(String::new()),
        entries: null_mut(),
    });
    // SAFETY: GTK initialized; the world outlives the pane's calls (the
    // pane goes with the window in world_free)
    unsafe {
        w.outer = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_widget_set_size_request(w.outer, 600, 400);
        // (the pane keeps a pointer to the world: its fields it changes are cells)
        let data: *const World = &*w;
        w.pane = outline_pane_new(g::gtk_text_view_new(), w.width.as_ptr(), c"Loading".as_ptr(), &CALLBACKS, data as *mut c_void);
        g::gtk_box_append(w.outer.cast(), outline_pane_widget(w.pane));
        w.host = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_box_append(w.outer.cast(), w.host);
        outline_pane_set_shown(w.pane, 1);
        w.entries = symbols();
        outline_pane_set_entries(w.pane, w.entries, 0, c"ctags".as_ptr());
        w.win = display::window(w.outer);
    }
    spin(50);
    w
}

fn world_free(w: Box<World>) {
    // SAFETY: the world's window
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(20);
    // SAFETY: the world's entries
    unsafe { gffi::g_ptr_array_unref(w.entries.cast()) };
}

fn selection(w: &World) -> *mut g::GtkSingleSelection {
    // SAFETY: the pane's list view
    unsafe { g::gtk_list_view_get_model(outline_pane_list(w.pane).cast()).cast() }
}

fn n_rows(w: &World) -> c_uint {
    // SAFETY: the list's model
    unsafe { gio::g_list_model_get_n_items(selection(w).cast()) }
}

fn selected(w: &World) -> c_uint {
    // SAFETY: the list's model
    unsafe { g::gtk_single_selection_get_selected(selection(w)) }
}

/// "depth:expandable" of row i
fn row_name(w: &World, i: c_uint) -> String {
    // SAFETY: a row of the list's model, released here
    unsafe {
        let row = gio::g_list_model_get_item(selection(w).cast(), i) as *mut g::GtkTreeListRow;
        let item = g::gtk_tree_list_row_get_item(row);
        let out = format!("{}:{}", g::gtk_tree_list_row_get_depth(row), g::gtk_tree_list_row_is_expandable(row));
        gobject::g_object_unref(item);
        gobject::g_object_unref(row.cast());
        out
    }
}

/// The text of the selected row's name label, through the widget bound to it
fn selected_name(w: &World) -> String {
    // SAFETY: the list's rows and their widgets
    unsafe {
        let sel = g::gtk_single_selection_get_selected_item(selection(w));
        if sel.is_null() {
            return "-".to_owned();
        }
        let list = outline_pane_list(w.pane);
        let mut c = g::gtk_widget_get_first_child(list);
        while !c.is_null() {
            let expander = g::gtk_widget_get_first_child(c);
            if gobject::g_type_check_instance_is_a(expander.cast(), g::gtk_tree_expander_get_type()) != 0
                && g::gtk_tree_expander_get_list_row(expander.cast()) as gffi::gpointer == sel as gffi::gpointer
            {
                let bx = g::gtk_tree_expander_get_child(expander.cast());
                return borrowed(g::gtk_label_get_text(g::gtk_widget_get_first_child(bx).cast())).unwrap().to_owned();
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    "?".to_owned()
}

/// Press a key on the capture-phase key controller of widget
fn press(widget: *mut GtkWidget, keyval: c_int, state: c_uint) -> bool {
    let mut handled: gffi::gboolean = 0;
    // SAFETY: the widget's controllers (kept by it); key-pressed (guint,
    // guint, GdkModifierType) returns a gboolean
    unsafe {
        let controllers = g::gtk_widget_observe_controllers(widget);
        for i in 0..gio::g_list_model_get_n_items(controllers) {
            let c = gio::g_list_model_get_item(controllers, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0
                && g::gtk_event_controller_get_propagation_phase(c.cast()) == g::GTK_PHASE_CAPTURE
            {
                gobject::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, state, &mut handled as *mut gffi::gboolean);
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(controllers.cast());
    }
    spin(20);
    handled != 0
}

fn list_key(w: &World, keyval: c_int, state: c_uint) -> bool {
    // SAFETY: the world's pane
    press(unsafe { outline_pane_list(w.pane) }, keyval, state)
}

fn bar(w: &World) -> *mut GtkWidget {
    // SAFETY: the world's pane
    unsafe { outline_pane_search_bar(w.pane) }
}

fn bar_entry(w: &World) -> *mut GtkWidget {
    // SAFETY: the bar's widgets
    unsafe {
        let row = g::gtk_widget_get_first_child(bar(w));
        g::gtk_widget_get_next_sibling(g::gtk_widget_get_first_child(row))
    }
}

fn bar_prompt(w: &World) -> String {
    // SAFETY: the bar's widgets
    unsafe {
        let row = g::gtk_widget_get_first_child(bar(w));
        borrowed(g::gtk_label_get_text(g::gtk_widget_get_first_child(row).cast())).unwrap().to_owned()
    }
}

fn bar_echo(w: &World) -> String {
    // SAFETY: the bar's widgets
    unsafe {
        let echo = g::gtk_widget_get_next_sibling(g::gtk_widget_get_first_child(bar(w)));
        if g::gtk_widget_get_visible(echo) != 0 { borrowed(g::gtk_label_get_text(echo.cast())).unwrap().to_owned() } else { String::new() }
    }
}

fn type_in_bar(w: &World, text: &str) {
    let t = cstr(text);
    // SAFETY: the bar's entry, a C string
    unsafe { g::gtk_editable_set_text(bar_entry(w).cast(), t.as_ptr()) };
    spin(20);
}

fn visible(wid: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(wid) != 0 }
}

fn focus(w: &World) {
    // SAFETY: the world's pane
    unsafe { outline_pane_focus(w.pane) };
}

fn follow(w: &World) {
    // SAFETY: the world's pane
    unsafe { outline_pane_follow_cursor(w.pane) };
}

fn set_entries(w: &World, entries: *mut GPtrArray, headings: bool, source: Option<&std::ffi::CStr>) {
    // SAFETY: the world's pane, an entries array, NULL or a C string
    unsafe { outline_pane_set_entries(w.pane, entries, headings as gffi::gboolean, source.map_or(null(), |s| s.as_ptr())) };
}

fn grouped(w: &World) -> bool {
    // SAFETY: the world's pane
    unsafe { outline_pane_grouped(w.pane) != 0 }
}

fn heading(text: &str, level: c_int, line: c_int) -> *mut CodeOutlineEntry {
    let t = cstr(text);
    // SAFETY: a C string
    unsafe { code_outline_heading_new(t.as_ptr(), level, line) }
}

fn grouped_and_sorted() {
    if no_display() {
        return;
    }
    let w = world();
    // SAFETY: the world's pane
    assert!(unsafe { outline_pane_has_entries(w.pane) } != 0);
    assert!(grouped(&w));
    // Types (Parser (read)), Functions (parse, main, draw)
    assert_eq!(n_rows(&w), 7);
    assert_eq!(row_name(&w, 0), "0:1");
    focus(&w);
    assert!(list_key(&w, gdk::GDK_KEY_s, 0));
    assert_eq!(*w.calls.borrow(), "sort;");
    assert!(!grouped(&w));
    // File order: parse, Parser (read), main, draw
    assert_eq!(n_rows(&w), 5);
    assert_eq!(row_name(&w, 0), "0:0");
    // Headings: no sort, never grouped, s does nothing
    let h = code_outline_entries_new();
    add(h, heading("Intro", 1, 0));
    add(h, heading("Detail", 2, 3));
    add(h, heading("Next", 1, 6));
    set_entries(&w, h, true, None);
    spin(20);
    assert!(!grouped(&w));
    assert_eq!(n_rows(&w), 3);
    w.calls.borrow_mut().clear();
    list_key(&w, gdk::GDK_KEY_s, 0);
    assert_eq!(*w.calls.borrow(), "");
    // SAFETY: an entries array
    unsafe { gffi::g_ptr_array_unref(h.cast()) };
    // No entries: the empty page
    let none = code_outline_entries_new();
    set_entries(&w, none, false, None);
    assert_eq!(n_rows(&w), 0);
    // SAFETY: an entries array
    unsafe { gffi::g_ptr_array_unref(none.cast()) };
    world_free(w);
}

fn collapse() {
    if no_display() {
        return;
    }
    let w = world();
    focus(&w);
    assert!(list_key(&w, gdk::GDK_KEY_c, 0));
    spin(20);
    // Every row collapsed: the two groups
    assert_eq!(n_rows(&w), 2);
    // Kept collapsed when the outline comes again
    set_entries(&w, w.entries, false, Some(c"ctags"));
    spin(20);
    assert_eq!(n_rows(&w), 2);
    // c again: everything open, every level
    list_key(&w, gdk::GDK_KEY_c, 0);
    spin(20);
    assert_eq!(n_rows(&w), 7);
    // Vim h on a child goes to its parent, h on it closes it
    w.cursor.set(4); // read, in Types > Parser
    follow(&w);
    assert_eq!(selected_name(&w), "read");
    list_key(&w, gdk::GDK_KEY_h, 0);
    assert_eq!(selected_name(&w), "Parser");
    list_key(&w, gdk::GDK_KEY_h, 0);
    assert_eq!(n_rows(&w), 6);
    assert_eq!(selected_name(&w), "Parser");
    // h on it closed: to its parent
    list_key(&w, gdk::GDK_KEY_h, 0);
    assert_eq!(selected_name(&w), "Types");
    list_key(&w, gdk::GDK_KEY_j, 0);
    // l opens it again
    list_key(&w, gdk::GDK_KEY_l, 0);
    assert_eq!(n_rows(&w), 7);
    world_free(w);
}

fn follow_and_go() {
    if no_display() {
        return;
    }
    let w = world();
    w.cursor.set(1);
    follow(&w);
    assert_eq!(selected_name(&w), "parse");
    w.cursor.set(9); // main and draw on line 8: the last one
    follow(&w);
    assert_eq!(selected_name(&w), "draw");
    // main gone to: followed on its line, not draw
    focus(&w);
    list_key(&w, gdk::GDK_KEY_k, 0);
    assert_eq!(selected_name(&w), "main");
    // SAFETY: the pane's list view; activate takes a guint
    unsafe { gobject::g_signal_emit_by_name(outline_pane_list(w.pane).cast(), c"activate".as_ptr(), selected(&w)) };
    assert_eq!(*w.calls.borrow(), "go_to main;");
    // SAFETY: the list's model
    unsafe { g::gtk_single_selection_set_selected(selection(&w), GTK_INVALID_LIST_POSITION) };
    follow(&w);
    assert_eq!(selected_name(&w), "main");
    // Before every entry: nothing selected
    w.cursor.set(-1);
    follow(&w);
    assert_eq!(selected_name(&w), "-");
    world_free(w);
}

fn keys() {
    if no_display() {
        return;
    }
    let w = world();
    focus(&w);
    list_key(&w, gdk::GDK_KEY_j, 0);
    assert_eq!(selected(&w), 0);
    list_key(&w, gdk::GDK_KEY_G, gdk::GDK_SHIFT_MASK);
    assert_eq!(selected(&w), 6);
    list_key(&w, gdk::GDK_KEY_k, 0);
    assert_eq!(selected(&w), 5);
    list_key(&w, gdk::GDK_KEY_g, 0);
    list_key(&w, gdk::GDK_KEY_g, 0);
    assert_eq!(selected(&w), 0);
    assert!(list_key(&w, gdk::GDK_KEY_Escape, 0));
    assert!(list_key(&w, gdk::GDK_KEY_q, 0));
    assert_eq!(*w.calls.borrow(), "escape;close;");
    // Detached: no more calls
    // SAFETY: the world's pane, NULL
    unsafe {
        outline_pane_detach(w.pane);
        outline_pane_detach(null_mut());
    }
    w.calls.borrow_mut().clear();
    assert!(!list_key(&w, gdk::GDK_KEY_Escape, 0));
    assert_eq!(*w.calls.borrow(), "");
    world_free(w);
}

fn search() {
    if no_display() {
        return;
    }
    let w = world();
    let bar = bar(&w);
    // Notepad: Ctrl+F, the match, F3 to the next one with the wrap
    w.style.set(NAV_STYLE_NOTEPAD);
    focus(&w);
    list_key(&w, gdk::GDK_KEY_f, gdk::GDK_CONTROL_MASK);
    assert!(visible(bar));
    assert_eq!(bar_prompt(&w), "Find:");
    // Rows: Types, Parser, read, Functions, parse, main, draw
    type_in_bar(&w, "PAR");
    assert_eq!(selected_name(&w), "Parser");
    press(bar_entry(&w), gdk::GDK_KEY_F3, 0);
    assert_eq!(selected_name(&w), "parse");
    assert_eq!(bar_echo(&w), "");
    press(bar_entry(&w), gdk::GDK_KEY_F3, 0);
    assert_eq!(selected_name(&w), "Parser");
    type_in_bar(&w, "zz");
    assert_eq!(bar_echo(&w), "Cannot find \"zz\"");
    // The text replaced: emptied first, back where the search started
    assert_eq!(selected_name(&w), "-");
    // Escape: closed where it is
    press(bar_entry(&w), gdk::GDK_KEY_Escape, 0);
    assert!(!visible(bar));
    assert_eq!(selected_name(&w), "-");
    // Vim: / then n, N (the other way); E486 for nothing
    w.style.set(NAV_STYLE_VIM);
    list_key(&w, gdk::GDK_KEY_slash, 0);
    assert_eq!(bar_prompt(&w), "/");
    type_in_bar(&w, "ma");
    assert_eq!(selected_name(&w), "main");
    press(bar_entry(&w), gdk::GDK_KEY_Return, 0);
    assert!(!visible(bar));
    assert_eq!(selected_name(&w), "main");
    list_key(&w, gdk::GDK_KEY_slash, 0);
    type_in_bar(&w, "r");
    assert_eq!(selected_name(&w), "draw");
    press(bar_entry(&w), gdk::GDK_KEY_Return, 0);
    list_key(&w, gdk::GDK_KEY_n, 0);
    assert_eq!(selected_name(&w), "Parser");
    list_key(&w, gdk::GDK_KEY_N, gdk::GDK_SHIFT_MASK);
    assert_eq!(selected_name(&w), "draw");
    list_key(&w, gdk::GDK_KEY_slash, 0);
    type_in_bar(&w, "qq");
    assert_eq!(bar_echo(&w), "E486: Pattern not found: qq");
    press(bar_entry(&w), gdk::GDK_KEY_Escape, 0);
    // Emacs: C-s, the failing and wrapped prompts, C-g back
    w.style.set(NAV_STYLE_EMACS);
    list_key(&w, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK);
    assert_eq!(bar_prompt(&w), "I-search: ");
    type_in_bar(&w, "xyz");
    assert_eq!(bar_prompt(&w), "Failing I-search: ");
    type_in_bar(&w, "parse");
    assert_eq!(selected_name(&w), "Parser");
    assert_eq!(bar_prompt(&w), "Wrapped I-search: ");
    press(bar_entry(&w), gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK);
    assert_eq!(selected_name(&w), "parse");
    assert_eq!(bar_prompt(&w), "I-search: ");
    press(bar_entry(&w), gdk::GDK_KEY_g, gdk::GDK_CONTROL_MASK);
    assert!(!visible(bar));
    assert_eq!(selected_name(&w), "draw");
    // One match: C-s comes back on it, wrapped
    list_key(&w, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK);
    type_in_bar(&w, "main");
    assert_eq!(selected_name(&w), "main");
    assert_eq!(bar_prompt(&w), "Wrapped I-search: ");
    press(bar_entry(&w), gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK);
    assert_eq!(selected_name(&w), "main");
    assert_eq!(bar_prompt(&w), "Wrapped I-search: ");
    press(bar_entry(&w), gdk::GDK_KEY_Return, 0);
    world_free(w);
}

fn search_host() {
    if no_display() {
        return;
    }
    let w = world();
    let bar = bar(&w);
    // SAFETY: the world's pane and widgets
    unsafe {
        let panel = g::gtk_widget_get_parent(bar);
        outline_pane_set_search_host(w.pane, w.host);
        assert!(g::gtk_widget_get_parent(bar) == w.host);
        // A search being typed is closed when the bar moves
        focus(&w);
        list_key(&w, gdk::GDK_KEY_slash, 0);
        assert!(visible(bar));
        outline_pane_set_search_host(w.pane, null_mut());
        assert!(!visible(bar));
        assert!(g::gtk_widget_get_parent(bar) == panel);
        // Left in the host: the pane gives it back when it goes
        outline_pane_set_search_host(w.pane, w.host);
    }
    world_free(w);
}
