//! The notes family (notes.rs, notes_actions.rs, notes_dialogs.rs): the
//! folder made by notes_init() (General), the explorer rows (notebooks with
//! their count, notes with their type badge, the trash and its empty
//! labels), notes named on the command line (found by title or file name,
//! created in a notebook made for them, invalid names refused), reordering
//! and the sort cycle saved to notes.xml, a note moved to the trash
//! (renamed with the time), restored, trashed again and the trash emptied
//! after its confirmation, a notebook made from the keyboard through its
//! dialog, a name taken told in a notice, the keys left to others (Ctrl,
//! Alt, another view), the context menu's items. Needs a display: skipped
//! without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, owned, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_types::AppData;
use lookin::explorer::explorer_row::*;
use lookin::explorer::explorer_tree::*;
use lookin::explorer::tree_nav::{reveal_row, tree_nav_selected};
use lookin::notes::notes::*;
use lookin::notes::notes_actions::*;
use lookin::notes::notes_store::{NotesManager, TrashNoteItem};
use lookin::widgets::dialog::*;
use crate::support::dialog::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "notes",
    display: true,
    cases: &[("rows", rows), ("order", order), ("trash", trash), ("keys", keys), ("menu", menu)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// SidebarView (app_types.rs)
use lookin::core::app_types::{SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_NOTES};
// AppResponse (dialog.h)
use lookin::widgets::dialog::{APP_RESPONSE_CLOSE, APP_RESPONSE_OK};

thread_local! {
    static CFG: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    /// The entry's text, None: Cancel
    static ANSWER_TEXT: RefCell<Option<String>> = const { RefCell::new(None) };
    static DIALOGS_SEEN: Cell<i32> = const { Cell::new(0) };
    /// The texts of the last dialog's labels
    static DIALOG_LABELS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let cfg = tmp_dir("test-notes-XXXXXX");
    setenv("XDG_CONFIG_HOME", cfg.to_str().unwrap());
    CFG.with(|c| *c.borrow_mut() = Some(cfg));
}

fn fini() {
    if let Some(cfg) = CFG.with(|c| c.borrow_mut().take()) {
        remove_tree(&cfg);
    }
}

fn root() -> PathBuf {
    CFG.with(|c| c.borrow().clone()).unwrap().join("lookinfiles").join("notes")
}

struct World {
    win: *mut GtkWidget,
    app: *mut AppData,
}

fn spin(ms: u64) {
    let end = std::time::Instant::now() + Duration::from_millis(ms);
    while std::time::Instant::now() < end {
        // SAFETY: GTK initialized
        if unsafe { gffi::g_main_context_iteration(null_mut(), 0) } == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn remove_tree(path: &std::path::Path) {
    let _ = std::process::Command::new("/bin/rm").arg("-rf").arg(path).stderr(std::process::Stdio::null()).status();
}

fn world_new() -> World {
    remove_tree(&root());
    // SAFETY: a zeroed AppData (as g_new0), set up as the C test does
    let w = unsafe {
        let app = gffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        (*app).sidebar_view = SIDEBAR_VIEW_NOTES;
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 400, 600);
        (*app).window = win.cast();
        (*app).tree = explorer_tree_new().cast();
        (*app).tree_view = explorer_tree_get_widget((*app).tree.cast());
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), (*app).tree_view);
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(scroll));
        g::gtk_window_present(win.cast());
        notes_init(app);
        notes_refresh(app);
        World { win, app }
    };
    spin(30);
    w
}

fn world_free(w: World) {
    // SAFETY: the world's AppData and window, freed here
    unsafe {
        notes_free(w.app);
        assert!((*w.app).notes_mgr.is_null());
        g::gtk_window_destroy(w.win.cast());
    }
    spin(20);
    // SAFETY: as above
    unsafe {
        gobject::g_object_unref((*w.app).tree.cast());
        gffi::g_free(w.app.cast());
    }
}

fn in_root(rel: &str) -> String {
    root().join(rel).to_str().unwrap().to_owned()
}

fn exists(rel: &str) -> bool {
    std::path::Path::new(&in_root(rel)).exists()
}

fn tree(w: &World) -> *mut std::ffi::c_void {
    // SAFETY: the world's AppData
    unsafe { (*w.app).tree }
}

fn top(w: &World) -> *mut ExplorerRow {
    // SAFETY: the world's tree
    unsafe { explorer_tree_get_root(tree(w).cast()) }
}

fn row_of(w: &World, rel: &str) -> *mut ExplorerRow {
    let p = cstr(&in_root(rel));
    // SAFETY: the tree's root row, a C string
    unsafe { explorer_row_find_by_path(top(w), p.as_ptr()) }
}

fn select_rel(w: &World, rel: &str) {
    let r = row_of(w, rel);
    assert!(!r.is_null());
    // SAFETY: the world's AppData, a row of its tree
    assert!(unsafe { reveal_row(w.app, r) } != 0);
}

fn manifest() -> String {
    let t = std::fs::read_to_string(in_root("notes.xml"));
    assert!(t.is_ok());
    t.unwrap()
}

fn s(p: *const std::ffi::c_char) -> Option<&'static str> {
    // SAFETY: NULL or a C string living while the case reads it
    unsafe { borrowed(p) }
}

/// The titles of a notebook's rows, joined
fn titles(w: &World, rel: &str) -> String {
    let nb = row_of(w, rel);
    assert!(!nb.is_null());
    let mut out = String::new();
    // SAFETY: a row and its children
    unsafe {
        for i in 0..explorer_row_n_children(nb) {
            if i > 0 {
                out.push(',');
            }
            out.push_str(s((*explorer_row_child(nb, i)).label).unwrap());
        }
    }
    out
}

fn n_children(r: *mut ExplorerRow) -> c_uint {
    // SAFETY: a live row
    unsafe { explorer_row_n_children(r) }
}

fn child(r: *mut ExplorerRow, i: c_uint) -> *mut ExplorerRow {
    // SAFETY: a live row
    unsafe { explorer_row_child(r, i) }
}

// --- Dialogs answered from a timeout ---

fn is_a(w: *mut GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: a live widget
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn children(w: *mut GtkWidget) -> Vec<*mut GtkWidget> {
    let mut out = Vec::new();
    // SAFETY: the children of a live widget
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            out.push(c);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    out
}

fn find_dialog(w: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a live widget
    if is_a(w, app_dialog_get_type()) && unsafe { g::gtk_widget_get_visible(w) } != 0 {
        return w;
    }
    for c in children(w) {
        let d = find_dialog(c);
        if !d.is_null() {
            return d;
        }
    }
    null_mut()
}

fn find_type(w: *mut GtkWidget, t: glib::ffi::GType) -> *mut GtkWidget {
    if is_a(w, t) {
        return w;
    }
    for c in children(w) {
        let f = find_type(c, t);
        if !f.is_null() {
            return f;
        }
    }
    null_mut()
}

fn labels_of(out: &mut String, w: *mut GtkWidget) {
    // SAFETY: GTK types; a live label
    if is_a(w, unsafe { g::gtk_label_get_type() }) {
        out.push_str(&format!("{}|", s(unsafe { g::gtk_label_get_text(w.cast()) }).unwrap()));
    }
    for c in children(w) {
        labels_of(out, c);
    }
}

unsafe extern "C" fn answer(data: gffi::gpointer) -> gffi::gboolean {
    let d = find_dialog(data.cast());
    if d.is_null() {
        return gffi::G_SOURCE_CONTINUE;
    }
    DIALOGS_SEEN.set(DIALOGS_SEEN.get() + 1);
    let mut out = String::new();
    labels_of(&mut out, d);
    DIALOG_LABELS.with(|l| *l.borrow_mut() = out);
    let text = ANSWER_TEXT.with(|a| a.borrow().clone());
    // SAFETY: the dialog shown and its entry
    unsafe {
        let e = find_type(d, g::gtk_entry_get_type());
        if let (Some(t), false) = (&text, e.is_null()) {
            let c = cstr(t);
            g::gtk_editable_set_text(e.cast(), c.as_ptr());
        }
        app_dialog_response(d.cast(), if text.is_some() { APP_RESPONSE_OK } else { APP_RESPONSE_CLOSE });
    }
    ANSWER_TEXT.with(|a| *a.borrow_mut() = None); // then Close / Cancel
    gffi::G_SOURCE_CONTINUE
}

fn set_answer(t: Option<&str>) {
    ANSWER_TEXT.with(|a| *a.borrow_mut() = t.map(str::to_owned));
}

fn start_answering(w: &World) -> c_uint {
    // SAFETY: a source removed by the case
    unsafe { gffi::g_timeout_add(20, Some(answer), w.win.cast()) }
}

fn stop_answering(id: c_uint) {
    // SAFETY: the source of start_answering()
    unsafe { gffi::g_source_remove(id) };
}

/// Until n dialogs were answered (a notice comes after its action
/// returned), at most 5 s: make check runs under load
fn wait_dialogs(n: i32) {
    let mut i = 0;
    while i < 500 && DIALOGS_SEEN.get() < n {
        spin(10);
        i += 1;
    }
    spin(50);
}

fn dialog_labels() -> String {
    DIALOG_LABELS.with(|l| l.borrow().clone())
}

// --- Cases ---

fn find_or_create(app: *mut AppData, spec: Option<&str>) -> Option<String> {
    let c = spec.map(cstr);
    // SAFETY: NULL or the world's AppData, NULL or a C string; the path owned
    unsafe { owned(notes_find_or_create(app, c.as_ref().map_or(null(), |c| c.as_ptr()))) }
}

fn rows() {
    if no_display() {
        return;
    }
    let w = world_new();
    assert!(exists("General"));
    // SAFETY: the path owned
    let r = unsafe { owned(notes_get_root_dir()) };
    assert_eq!(r.as_deref(), Some(root().to_str().unwrap()));
    let top = top(&w);
    assert_eq!(n_children(top), 2);
    let trash = child(top, 1);
    // SAFETY (the row reads of the case): rows of the world's tree
    unsafe {
        assert_eq!(s((*trash).type_), Some("trash"));
        assert_eq!(s((*trash).label), Some("Trash (empty)"));
        assert_eq!(s((*trash).glyph), Some("trash"));
    }
    assert_eq!(titles(&w, "General"), "Welcome Note"); // notes_store_load()'s

    // Named notes: created, then found by title or file name
    let want = in_root("Work/Plan.org");
    assert_eq!(find_or_create(w.app, Some("Work/Plan.org")).as_deref(), Some(want.as_str()));
    assert_eq!(find_or_create(w.app, Some("Plan")).as_deref(), Some(want.as_str()));
    assert_eq!(find_or_create(w.app, Some("Work/Plan.org")).as_deref(), Some(want.as_str()));
    let want = in_root("General/Idea.md");
    assert_eq!(find_or_create(w.app, Some("Idea")).as_deref(), Some(want.as_str()));
    let text = std::fs::read_to_string(in_root("General/Idea.md"));
    assert!(text.is_ok());
    assert!(text.unwrap().starts_with("# Idea\n\nMarkdown note"));
    let text = std::fs::read_to_string(in_root("Work/Plan.org"));
    assert!(text.is_ok());
    assert!(text.unwrap().starts_with("#+TITLE: Plan\n#+DATE: <"));
    assert!(find_or_create(w.app, Some(".hidden")).is_none());
    assert!(find_or_create(w.app, Some("Work/")).is_none());
    assert!(find_or_create(w.app, Some("/x")).is_none());
    assert!(find_or_create(w.app, Some("a/b/c")).is_none());
    assert!(find_or_create(w.app, None).is_none());
    assert!(find_or_create(null_mut(), Some("x")).is_none());

    // SAFETY (the calls of the case): the world's AppData and rows
    unsafe {
        notes_refresh(w.app);
        let work = row_of(&w, "Work");
        assert!(!work.is_null());
        assert_eq!(s((*work).badge), Some("<span foreground=\"#6e7681\">1</span>"));
        assert_eq!(s((*work).glyph), Some("notebook"));
        let plan = row_of(&w, "Work/Plan.org");
        assert_eq!(s((*plan).icon_name), Some("note.org"));
        assert_eq!(s((*plan).badge), Some("<span foreground=\"#c586c0\" size=\"small\">org</span>"));
        assert!(explorer_tree_is_expanded(tree(&w).cast(), work) != 0);
        assert!(notes_any_expanded(w.app) != 0);
        notes_toggle_collapse_expand(w.app);
        assert!(notes_any_expanded(w.app) == 0);
        assert!(explorer_tree_is_expanded(tree(&w).cast(), row_of(&w, "Work")) == 0);
        notes_toggle_collapse_expand(w.app);
        assert!(notes_any_expanded(w.app) != 0);

        // Rows only for the Notes view
        let other = explorer_row_new_root();
        (*w.app).sidebar_view = SIDEBAR_VIEW_FILES;
        notes_append_rows(other, w.app);
        assert_eq!(n_children(other), 0);
        assert!(notes_handle_key(w.app, gdk::GDK_KEY_a as c_uint, 0) == 0);
        (*w.app).sidebar_view = SIDEBAR_VIEW_NOTES;
        notes_append_rows(other, w.app);
        assert_eq!(n_children(other), 3);
        gobject::g_object_unref(other.cast());
    }
    world_free(w);
}

fn selected_name(w: &World) -> Option<&'static str> {
    // SAFETY: the world's AppData; the selected row
    unsafe { s((*tree_nav_selected(w.app)).name) }
}

fn reorder(w: &World, delta: c_int) {
    // SAFETY: the world's AppData
    unsafe { notes_move_reorder(w.app, delta) };
}

fn toggle_sort(w: &World) {
    // SAFETY: the world's AppData
    unsafe { notes_toggle_sort(w.app) };
}

fn order() {
    if no_display() {
        return;
    }
    let w = world_new();
    for n in ["B", "a", "C"] {
        find_or_create(w.app, Some(n));
    }
    // SAFETY: the world's AppData
    unsafe { notes_refresh(w.app) };
    assert_eq!(titles(&w, "General"), "Welcome Note,B,a,C");
    select_rel(&w, "General/B.md");
    reorder(&w, 1);
    assert_eq!(titles(&w, "General"), "Welcome Note,a,B,C");
    assert_eq!(selected_name(&w), Some("B")); // still selected
    reorder(&w, 5);
    reorder(&w, 1);
    assert_eq!(titles(&w, "General"), "Welcome Note,a,C,B");
    reorder(&w, 1); // the last: stays
    toggle_sort(&w); // A-Z (the C locale: bytes)
    assert_eq!(titles(&w, "General"), "B,C,Welcome Note,a");
    assert!(manifest().contains("sort=\"1\""));
    toggle_sort(&w); // Z-A
    assert_eq!(titles(&w, "General"), "a,Welcome Note,C,B");
    toggle_sort(&w); // manual: as it is
    assert_eq!(titles(&w, "General"), "a,Welcome Note,C,B");
    select_rel(&w, "General/B.md");
    reorder(&w, -1);
    assert_eq!(titles(&w, "General"), "a,Welcome Note,B,C");
    assert!(manifest().contains("sort=\"0\""));
    world_free(w);
}

fn mgr(w: &World) -> *mut NotesManager {
    // SAFETY: the world's AppData
    unsafe { (*w.app).notes_mgr.cast() }
}

fn trash_len(m: *mut NotesManager) -> c_uint {
    // SAFETY: the manager
    unsafe { (*m).trash.len() as c_uint }
}

fn trash() {
    if no_display() {
        return;
    }
    let w = world_new();
    let answering = start_answering(&w);
    find_or_create(w.app, Some("Gone"));
    // SAFETY (the calls of the case): the world's AppData, its manager
    // and rows
    unsafe {
        notes_refresh(w.app);
        select_rel(&w, "General/Gone.md");
        notes_delete_selected(w.app);
        assert!(!exists("General/Gone.md"));
        let mgr = mgr(&w);
        assert_eq!(trash_len(mgr), 1);
        let t: &TrashNoteItem = &(*mgr).trash[0];
        assert_eq!(t.title.to_str().ok(), Some("Gone"));
        assert_eq!(t.original_nb.to_str().ok(), Some("General"));
        // named with the time (read again for trashed_at: a second may pass)
        let filename = t.filename.to_str().unwrap();
        assert!(filename.ends_with("_Gone.md"));
        let named = gffi::g_ascii_strtoll(t.filename.as_ptr(), null_mut(), 10);
        assert!(named == t.trashed_at || named + 1 == t.trashed_at);
        let trash = child(top(&w), 1);
        assert_eq!(s((*trash).label), Some("Trash"));
        let tr = child(trash, 0);
        assert_eq!(s((*tr).type_), Some("trash_note"));
        assert_eq!(s((*tr).badge), Some("<span foreground=\"#6e7681\" size=\"small\">from General</span>"));

        // Restored where it was, then trashed again and the trash emptied
        assert!(reveal_row(w.app, tr) != 0);
        notes_restore_selected(w.app);
        assert!(exists("General/Gone.md"));
        assert!((*mgr).trash.is_empty());
        assert_eq!(selected_name(&w), Some("Gone"));
        notes_delete_selected(w.app);
        assert_eq!(trash_len(mgr), 1);
        DIALOGS_SEEN.set(0);
        set_answer(None); // Cancel: kept
        notes_empty_trash(w.app);
        assert_eq!(DIALOGS_SEEN.get(), 1);
        assert_eq!(trash_len(mgr), 1);
        set_answer(Some(""));
        notes_empty_trash(w.app);
        assert!((*mgr).trash.is_empty());
        let d = std::fs::read_dir(in_root(".trash"));
        assert!(d.is_ok());
        assert!(d.unwrap().next().is_none());
        // Empty: a notice
        DIALOGS_SEEN.set(0);
        notes_empty_trash(w.app);
        wait_dialogs(1);
        assert_eq!(DIALOGS_SEEN.get(), 1);
        assert!(dialog_labels().contains("|The Trash bin is already empty.|"));
    }
    stop_answering(answering);
    world_free(w);
}

fn handle_key(app: *mut AppData, keyval: c_int, state: c_uint) -> bool {
    // SAFETY: NULL or the world's AppData
    unsafe { notes_handle_key(app, keyval as c_uint, state) != 0 }
}

fn keys() {
    if no_display() {
        return;
    }
    let w = world_new();
    let answering = start_answering(&w);
    // SAFETY (the reads of the case): the world's AppData and manager
    unsafe {
        (*w.app).nav_prefix = 2;
        set_answer(Some("  Ideas  "));
        assert!(handle_key(w.app, gdk::GDK_KEY_A, gdk::GDK_SHIFT_MASK));
        assert_eq!((*w.app).nav_prefix, 0);
        assert!(exists("Ideas"));
        assert_eq!(selected_name(&w), Some("Ideas"));
        // The same name again: a notice
        set_answer(Some("Ideas"));
        DIALOGS_SEEN.set(0);
        notes_new_notebook(w.app);
        wait_dialogs(2);
        assert_eq!(DIALOGS_SEEN.get(), 2);
        assert!(dialog_labels().contains("|A notebook with that name already exists. Please choose a different name.|"));
        // "..": refused (no notice of a name taken)
        set_answer(Some(".."));
        DIALOGS_SEEN.set(0);
        notes_new_notebook(w.app);
        wait_dialogs(2); // a notice would come
        assert_eq!(DIALOGS_SEEN.get(), 1);
        assert_eq!((*mgr(&w)).notebooks.len(), 2);
        // Left to others
        (*w.app).nav_prefix = 2;
        assert!(!handle_key(w.app, gdk::GDK_KEY_a, gdk::GDK_CONTROL_MASK));
        assert!(!handle_key(w.app, gdk::GDK_KEY_d, gdk::GDK_CONTROL_MASK));
        assert!(!handle_key(w.app, gdk::GDK_KEY_K, gdk::GDK_CONTROL_MASK));
        assert!(!handle_key(w.app, gdk::GDK_KEY_a, gdk::GDK_ALT_MASK));
        assert!(!handle_key(w.app, gdk::GDK_KEY_x, 0));
        assert_eq!((*w.app).nav_prefix, 2);
        assert!(!handle_key(null_mut(), gdk::GDK_KEY_a, 0));
    }
    stop_answering(answering);
    world_free(w);
}

fn menu() {
    if no_display() {
        return;
    }
    let w = world_new();
    // SAFETY (the calls of the case): the world's AppData and widgets
    unsafe {
        notes_attach_context_menu(w.app);
        let list = g::gtk_widget_observe_controllers((*w.app).tree_view);
        let mut menu = null_mut();
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0
                && g::gtk_gesture_single_get_button(c.cast()) == gdk::GDK_BUTTON_SECONDARY as c_uint
            {
                menu = c;
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
        assert!(!menu.is_null());
        // Below the rows: none selected, the menu to make notes
        gobject::g_signal_emit_by_name(menu.cast(), c"pressed".as_ptr(), 1 as c_int, 10.0f64, 500.0f64);
        spin(30);
        assert!(tree_nav_selected(w.app).is_null());
        let pop = find_type((*w.app).tree_view, g::gtk_popover_get_type());
        assert!(!pop.is_null());
        assert!(g::gtk_widget_get_visible(pop) != 0);
        let first = find_type(pop, g::gtk_label_get_type());
        assert_eq!(s(g::gtk_label_get_text(first.cast())), Some("New Note"));
        g::gtk_popover_popdown(pop.cast());
        spin(50);
        assert!(find_type((*w.app).tree_view, g::gtk_popover_get_type()).is_null()); // unparented
    }
    world_free(w);
}
