//! code_workspace_symbols, on a small project in a temporary folder, with
//! the real code_intel and a fake language server (support::fake_lsp) and
//! the real editor_open_at (the file opened in a tab, the cursor there):
//! without a server the index lists the project's symbols matching the
//! query, Enter jumps to the selected one and closes; with a server its
//! symbols are listed (detail and container, the server named in the
//! note), the kind drop-down counts and filters them; a server that fails
//! leaves the search to the index; Escape closes.

use lookin::core::app_types::app_static;
use crate::support::app::{app_new, gstr};
use crate::support::display::no_display;
use crate::support::text::iter;
use crate::support::widget_tree::{is_type, unref};
use crate::support::{borrowed, cstr, fake_lsp, set_contents, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::code::code_workspace_symbols::code_workspace_symbols_show;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor::{editor_find_tab, editor_free_tabs};
use lookin::widgets::dialog::app_dialog_get_type;
use crate::support::dialog::{app_dialog_dismiss_top, app_dialog_window_overlay_new};
use std::cell::{Cell, RefCell};
use std::ffi::c_uint;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "code_workspace_symbols",
    display: true,
    cases: &[("index", index), ("server", server), ("server_failure", server_failure)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    /// 0 none, 1 symbols, 2 failure
    static SERVER_MODE: Cell<i32> = const { Cell::new(0) };
    static PROJECT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(Some("pyright"), None);
    make_project();
}

fn fini() {
    let p = PROJECT.with_borrow(PathBuf::clone);
    for f in ["main.c", "node.c"] {
        let _ = std::fs::remove_file(p.join(f));
    }
    let _ = std::fs::remove_dir(p.join(".git"));
    let _ = std::fs::remove_dir(&p);
    fake_lsp::cleanup();
}

/// The fake server's symbols (JSON)
fn server_symbols() -> String {
    const S: [(&str, Option<&str>, Option<&str>, i32); 4] = [
        ("run", Some("void ()"), Some("Tool"), 6),  // method
        ("Tool", None, None, 5),                    // class
        ("helper", Some("int (int)"), None, 12),    // function
        ("LIMIT", None, None, 14),                  // constant
    ];
    let mut out = String::from("[");
    for (i, (name, detail, container, kind)) in S.iter().enumerate() {
        out.push_str(&format!("{}{{\"name\":\"{name}\",\"kind\":{kind},", if i > 0 { "," } else { "" }));
        if let Some(d) = detail {
            out.push_str(&format!("\"detail\":\"{d}\","));
        }
        if let Some(c) = container {
            out.push_str(&format!("\"containerName\":\"{c}\","));
        }
        let line = i * 10;
        out.push_str(&format!(
            "\"location\":{{\"uri\":\"file:///srv/tool.py\",\"range\":{{\"start\":{{\"line\":{line},\
             \"character\":4}},\"end\":{{\"line\":{line},\"character\":4}}}}}}}}"
        ));
    }
    out.push(']');
    out
}

/// The file opened by editor_open_at, in a tab of its own: "name
/// line:index", or ""
fn jumped(app: *mut AppData, path: &str) -> String {
    let p = cstr(path);
    // SAFETY: an app; its tab, if any
    unsafe {
        let tab = crate::support::editor::raw(editor_find_tab(app_static(app), p.as_ptr()));
        if tab.is_null() {
            return String::new();
        }
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_mark((*tab).buffer.ptr(), &mut it, g::gtk_text_buffer_get_insert((*tab).buffer.ptr()));
        format!("{} {}:{}", crate::support::text(&(*tab).name).as_deref().unwrap(), g::gtk_text_iter_get_line(&it), g::gtk_text_iter_get_line_index(&it))
    }
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        // SAFETY: the default main context
        if unsafe { glib::ffi::g_main_context_iteration(null_mut(), 0) } == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn find_type(root: *mut GtkWidget, ty: glib::ffi::GType) -> *mut GtkWidget {
    if root.is_null() {
        return null_mut();
    }
    if is_type(root, ty) {
        return root;
    }
    // SAFETY: a type getter; a live widget tree
    unsafe {
        if is_type(root, g::gtk_drop_down_get_type()) {
            return null_mut(); // not the rows of its popover
        }
        let mut c = g::gtk_widget_get_first_child(root);
        while !c.is_null() {
            let f = find_type(c, ty);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

/// The label of d whose text starts with prefix, or None
fn label_with(root: *mut GtkWidget, prefix: &str) -> Option<String> {
    if root.is_null() {
        return None;
    }
    // SAFETY: a live widget tree
    unsafe {
        if is_type(root, g::gtk_label_get_type()) {
            let t = borrowed(g::gtk_label_get_text(root.cast())).unwrap_or("");
            if t.starts_with(prefix) {
                return Some(t.to_string());
            }
        }
        if is_type(root, g::gtk_drop_down_get_type()) {
            return None;
        }
        let mut c = g::gtk_widget_get_first_child(root);
        while !c.is_null() {
            if let Some(f) = label_with(c, prefix) {
                return Some(f);
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    None
}

struct World {
    app: *mut AppData,
    tab: *mut EditorTab,
    win: *mut GtkWidget,
}

fn make_project() {
    let p = tmp_dir("ws-test-XXXXXX");
    std::fs::create_dir(p.join(".git")).unwrap();
    set_contents(p.join("main.c"), "int main(void) {\n    return 0;\n}\n");
    set_contents(
        p.join("node.c"),
        "struct node { int v; };\nvoid node_free(struct node* n) {\n}\nint node_count(void) {\n    return 0;\n}\n",
    );
    PROJECT.set(p);
}

/// A tab on file; the fake server serves C as SERVER_MODE says
fn world_new(file: &str) -> World {
    let mode = SERVER_MODE.get();
    fake_lsp::reset();
    fake_lsp::serve(if mode != 0 { Some("c") } else { None });
    fake_lsp::caps("{\"positionEncoding\":\"utf-8\",\"workspaceSymbolProvider\":true}");
    if mode == 1 {
        fake_lsp::auto("workspace/symbol", Some(&server_symbols()));
    } else if mode == 2 {
        fake_lsp::auto("workspace/symbol", None);
    }
    let app = app_new();
    let project = PROJECT.with_borrow(PathBuf::clone);
    // SAFETY: a zeroed EditorTab, GTK started
    unsafe {
        (*app).base_dir.set(lookin::glib::take(gstr(project.to_str().unwrap())).as_deref());
        let tab = crate::support::editor::tab_new(std::ptr::null_mut(), Some(project.join(file).to_str().unwrap()));
        (*tab).name.set(lookin::glib::take(gstr(file)).as_deref());
        (*tab).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        crate::support::editor::list_set(&(*app).editors, &[tab]);
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 900, 700);
        // The preview notebook: where editor_open_at opens a file
        crate::support::app::with_notebook(app);
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), g::gtk_label_new(c"preview".as_ptr()), null_mut());
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new((*app).notebook.ptr()));
        (*app).window.set_ptr(win.cast());
        g::gtk_window_present(win.cast());
        World { app, tab, win }
    }
}

fn world_free(w: World) {
    // SAFETY: the world's objects and the tabs opened, freed once
    unsafe {
        app_dialog_dismiss_top(w.win.cast());
        spin(20);
        code_intel_shutdown(app_static(w.app));
        // The tabs editor_open_at opened
        crate::support::editor::list_remove(&(*w.app).editors, w.tab);
        let tabs = (*w.app).editors.borrow().clone();
        editor_free_tabs(app_static(w.app), tabs, 1);
        crate::support::editor::list_set(&(*w.app).editors, &[w.tab]);
        g::gtk_window_destroy(w.win.cast());
        spin(20);
        (*w.app).editors.borrow_mut().clear();
        unref((*w.tab).buffer.ptr());
        (*w.tab).path.clear();
        (*w.tab).name.clear();
        crate::support::editor::tab_free(w.tab);
        (*w.app).base_dir.clear();
    }
}

fn dialog_of(w: &World) -> *mut GtkWidget {
    // SAFETY: the world's window
    find_type(unsafe { g::gtk_window_get_child(w.win.cast()) }, app_dialog_get_type())
}

/// Until the search answered
fn wait_search(w: &World) {
    fake_lsp::spin_until(|| label_with(dialog_of(w), "Searching").is_none());
    spin(30);
}

fn selection_of(d: *mut GtkWidget) -> *mut g::GtkSingleSelection {
    // SAFETY: the dialog's list view
    unsafe { g::gtk_list_view_get_model(find_type(d, g::gtk_list_view_get_type()).cast()).cast() }
}

fn n_items(sel: *mut g::GtkSingleSelection) -> u32 {
    // SAFETY: a live model
    unsafe { gtk4::gio::ffi::g_list_model_get_n_items(sel.cast()) }
}

fn query(w: &World, text: &str) {
    let t = cstr(text);
    // SAFETY: the dialog's search entry
    unsafe { g::gtk_editable_set_text(find_type(dialog_of(w), g::gtk_search_entry_get_type()).cast(), t.as_ptr()) };
    spin(450); // the entry's search delay (150 ms) and the debounce (120 ms)
    wait_search(w);
}

fn key(entry: *mut GtkWidget, keyval: u32, mods: gdk::GdkModifierType) -> bool {
    let mut handled: glib::ffi::gboolean = 0;
    // SAFETY: the entry's controllers; "key-pressed" takes (guint, guint,
    // GdkModifierType) and returns a gboolean
    unsafe {
        let list = g::gtk_widget_observe_controllers(entry);
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(list) {
            let c = gtk4::gio::ffi::g_list_model_get_item(list, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0
                && g::gtk_event_controller_get_propagation_phase(c.cast()) == g::GTK_PHASE_CAPTURE
            {
                glib::gobject_ffi::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0u32, mods, &mut handled);
                glib::gobject_ffi::g_object_unref(c.cast());
                break;
            }
            glib::gobject_ffi::g_object_unref(c.cast());
        }
        glib::gobject_ffi::g_object_unref(list.cast());
    }
    handled != 0
}

fn show(w: &World) {
    code_workspace_symbols_show(app_static(w.app), Some(&crate::support::editor::tab_rc(w.tab)), None);
}

fn n_editors(w: &World) -> u32 {
    // SAFETY: the world's app
    unsafe { (*w.app).editors.borrow().len() as u32 }
}

fn index() {
    if no_display() {
        return;
    }
    SERVER_MODE.set(0);
    let w = world_new("main.c");
    show(&w);
    let d = dialog_of(&w);
    assert!(!d.is_null());
    wait_search(&w);
    query(&w, "NODE_");
    let sel = selection_of(d);
    assert_eq!(n_items(sel), 2);
    assert!(label_with(d, "2 symbols").is_some());
    assert!(label_with(d, "2 symbols").unwrap().contains("built-in index"));
    // SAFETY: the dialog's widgets
    unsafe {
        assert_eq!(g::gtk_single_selection_get_selected(sel), 0);
        // Down: the second; Enter jumps there and closes
        let entry = find_type(d, g::gtk_search_entry_get_type());
        assert!(key(entry, gdk::GDK_KEY_Down as u32, 0));
        assert_eq!(g::gtk_single_selection_get_selected(sel), 1);
        glib::gobject_ffi::g_signal_emit_by_name(entry.cast(), c"activate".as_ptr());
    }
    spin(30);
    assert!(dialog_of(&w).is_null());
    let path = PROJECT.with_borrow(|p| p.join("node.c"));
    assert_eq!(jumped(w.app, path.to_str().unwrap()), "node.c 1:5"); // node_free
    world_free(w);
}

fn server() {
    if no_display() {
        return;
    }
    SERVER_MODE.set(1);
    let w = world_new("main.c");
    show(&w);
    let d = dialog_of(&w);
    assert!(!d.is_null());
    wait_search(&w);
    let sel = selection_of(d);
    assert_eq!(n_items(sel), 4);
    assert!(label_with(d, "4 symbols (pyright)").is_some());
    assert!(label_with(d, "run  method · void () · in Tool").is_some());
    // SAFETY: the dialog's widgets
    unsafe {
        // The kind drop-down counts the server's symbols; Methods only
        let drop: *mut g::GtkDropDown = find_type(d, g::gtk_drop_down_get_type()).cast();
        let rows = g::gtk_drop_down_get_model(drop);
        assert_eq!(borrowed(g::gtk_string_list_get_string(rows.cast(), 0)), Some("All kinds (4)"));
        assert_eq!(borrowed(g::gtk_string_list_get_string(rows.cast(), 2)), Some("Methods (1)"));
        g::gtk_drop_down_set_selected(drop, 2);
        wait_search(&w);
        assert_eq!(n_items(sel), 1);
        g::gtk_drop_down_set_selected(drop, 0);
        wait_search(&w);
        // Activating a row jumps to the server's place
        glib::gobject_ffi::g_signal_emit_by_name(find_type(d, g::gtk_list_view_get_type()).cast(), c"activate".as_ptr(), 2u32);
    }
    spin(30);
    // (a file missing here: nothing opened)
    assert_eq!(jumped(w.app, "/srv/tool.py"), "");
    assert_eq!(n_editors(&w), 1);
    world_free(w);
}

fn server_failure() {
    if no_display() {
        return;
    }
    SERVER_MODE.set(2);
    let w = world_new("node.c");
    show(&w);
    let d = dialog_of(&w);
    wait_search(&w);
    query(&w, "main");
    assert_eq!(n_items(selection_of(d)), 1);
    // Escape closes without a jump
    // SAFETY: a type getter
    assert!(key(find_type(d, unsafe { g::gtk_search_entry_get_type() }), gdk::GDK_KEY_Escape as u32, 0));
    spin(30);
    assert!(dialog_of(&w).is_null());
    assert_eq!(n_editors(&w), 1);
    world_free(w);
}
