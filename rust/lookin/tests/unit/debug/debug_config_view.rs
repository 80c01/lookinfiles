//! debug_config_view: the folded section without a tab or a debugger, a
//! compiled project's fields and a Python one's, a change kept at once (a
//! module makes the script field insensitive, an open quote is an error)
//! and written to debug.ini after a moment, a save that fails told in the
//! window's notice, the checks, the store set to NULL writing the changes.
//! Needs a display: skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gio::ffi as gio;
use lookin::core::app_events::app_notice_get;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::debug::debug_config::*;
use lookin::debug::debug_config_view::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "debug_config_view",
    display: true,
    cases: &[("empty", empty), ("compiled", compiled), ("python", python)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn init() {
    setenv("LANGUAGE", "C");
    DIR.with(|d| *d.borrow_mut() = Some(tmp_dir("test-debug-config-view-XXXXXX")));
}

fn fini() {
    if let Some(dir) = DIR.with(|d| d.borrow_mut().take()) {
        if std::fs::remove_dir_all(&dir).is_err() {
            eprintln!("{} not removed", dir.display());
        }
    }
}

fn dir() -> PathBuf {
    DIR.with(|d| d.borrow().clone()).unwrap()
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// The file rel under dir with text (its folders made); its path
fn put(rel: &str, text: &str) -> PathBuf {
    let path = dir().join(rel);
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    let _ = std::fs::write(&path, text);
    path
}

fn grid(view: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: the view, an expander holding its box
    unsafe { g::gtk_widget_get_last_child(g::gtk_expander_get_child(view.cast())) }
}

fn entry(view: *mut GtkWidget, n: c_int) -> *mut GtkWidget {
    // SAFETY: the view's grid
    unsafe {
        let e = g::gtk_grid_get_child_at(grid(view).cast(), 1, n);
        assert!(gobject::g_type_check_instance_is_a(e.cast(), g::gtk_entry_get_type()) != 0);
        e
    }
}

fn label(view: *mut GtkWidget, n: c_int) -> *mut GtkWidget {
    // SAFETY: the view's grid
    unsafe { g::gtk_grid_get_child_at(grid(view).cast(), 0, n) }
}

fn check(view: *mut GtkWidget, n: i32) -> *mut GtkWidget {
    // SAFETY: the view's grid and the row of its checks
    unsafe {
        let mut c = g::gtk_widget_get_first_child(g::gtk_grid_get_child_at(grid(view).cast(), 1, 6));
        for _ in 0..n {
            c = g::gtk_widget_get_next_sibling(c);
        }
        c
    }
}

fn empty_label(view: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: the view, an expander holding its box
    unsafe { g::gtk_widget_get_first_child(g::gtk_expander_get_child(view.cast())) }
}

/// In a window large enough for the section unfolded (it grows)
fn show(view: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: GTK initialized; the view
    unsafe {
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), view);
        let win = display::window(scroll);
        g::gtk_window_set_default_size(win.cast(), 700, 800);
        win
    }
}

fn text(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a C string living while the case checks it
    unsafe { borrowed(p) }
}

fn title(view: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: the view's label
    text(unsafe { g::gtk_label_get_text(g::gtk_expander_get_label_widget(view.cast()).cast()) })
}

fn label_text(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a live label
    text(unsafe { g::gtk_label_get_text(w.cast()) })
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn placeholder(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a live entry
    text(unsafe { g::gtk_entry_get_placeholder_text(w.cast()) })
}

fn set_text(w: *mut GtkWidget, t: &str) {
    let c = cstr(t);
    // SAFETY: a live entry, a C string
    unsafe { g::gtk_editable_set_text(w.cast(), c.as_ptr()) };
}

fn has_error(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_has_css_class(w, c"error".as_ptr()) != 0 }
}

fn set_active(w: *mut GtkWidget, on: bool) {
    // SAFETY: a check button
    unsafe { g::gtk_check_button_set_active(w.cast(), on as c_int) };
}

fn wait_file(file: &Path, needle: &str) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if std::fs::read_to_string(file).is_ok_and(|t| t.contains(needle)) {
            return true;
        }
        spin(50);
    }
    false
}

/// A zeroed tab (as EditorTab tab = {0}) on path
fn new_tab(path: &Path) -> *mut EditorTab {
    // SAFETY: a zeroed tab, its path a copy
    unsafe {
        let tab = gffi::g_malloc0(std::mem::size_of::<EditorTab>()) as *mut EditorTab;
        (*tab).path = gffi::g_strdup(cstr(path.to_str().unwrap()).as_ptr());
        tab
    }
}

fn free_tab(tab: *mut EditorTab) {
    // SAFETY: a tab of new_tab(), not used after
    unsafe {
        gffi::g_free((*tab).path.cast());
        gffi::g_free(tab.cast());
    }
}

fn new_app() -> *mut AppData {
    // SAFETY: a zeroed AppData (as g_new0)
    unsafe { gffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData }
}

fn set_editors(app: *mut AppData, tab: *mut EditorTab) {
    // SAFETY: the case's AppData; its list of one tab, freed by the case
    unsafe {
        gffi::g_list_free((*app).editors.cast());
        (*app).editors = if tab.is_null() { null_mut() } else { gffi::g_list_append(null_mut(), tab.cast()).cast() };
    }
}

fn store_new(ini: &Path) -> *mut DebugConfigStore {
    let i = cstr(ini.to_str().unwrap());
    // SAFETY: a C string
    unsafe { debug_config_store_new(i.as_ptr()) }
}

fn empty() {
    if no_display() {
        return;
    }
    let app = new_app();
    // SAFETY (the calls of the case): the view of the case, freed here
    unsafe {
        let view = debug_config_view_new(app);
        gobject::g_object_ref_sink(view.cast());
        assert!(g::gtk_widget_has_css_class(view, c"debug-config".as_ptr()) != 0);
        assert!(g::gtk_expander_get_expanded(view.cast()) == 0);
        assert_eq!(title(view), Some("Configuration"));
        debug_config_view_refresh(view);
        assert_eq!(label_text(empty_label(view)), Some("Open a file of the program to debug: its project's configuration shows here."));
        assert!(visible(empty_label(view)));
        // A file without a debugger
        let tab = new_tab(&put("t/readme.txt", ""));
        set_editors(app, tab);
        debug_config_view_refresh(view);
        assert_eq!(label_text(empty_label(view)), Some("No debugger for this kind of file"));
        debug_config_view_refresh(null_mut());
        gobject::g_object_unref(view.cast());
        set_editors(app, null_mut());
        free_tab(tab);
        gffi::g_free(app.cast());
    }
}

fn compiled() {
    if no_display() {
        return;
    }
    let ini = dir().join("c.ini");
    let store = store_new(&ini);
    // SAFETY (the calls of the case): the store, the view and the AppData of
    // the case
    unsafe {
        debug_config_view_set_store(store);
        put("c/.git/HEAD", "ref: refs/heads/main\n");
        let tab = new_tab(&put("c/src/main.c", "int main(void) { return 0; }\n"));
        let app = new_app();
        set_editors(app, tab);
        let view = debug_config_view_new(app);
        let win = show(view);
        g::gtk_expander_set_expanded(view.cast(), 1);
        spin(50);
        let root = dir().join("c");
        let root_s = root.to_str().unwrap();
        assert_eq!(title(view), Some("Configuration  c"));
        assert_eq!(text(g::gtk_widget_get_tooltip_text(g::gtk_expander_get_label_widget(view.cast()))), Some(root_s));
        assert!(!visible(empty_label(view)));
        assert_eq!(label_text(label(view, 0)), Some("Program"));
        assert_eq!(placeholder(entry(view, 0)), Some("Asked at the first F5"));
        assert!(!visible(entry(view, 1))); // Module: Python only
        assert!(!visible(entry(view, 5)));
        assert!(visible(check(view, 1))); // Build First
        assert!(!visible(check(view, 2))); // Just My Code
        assert!(g::gtk_check_button_get_active(check(view, 1).cast()) != 0);
        // Changes kept at once
        set_text(entry(view, 2), "a 'b");
        assert!(has_error(entry(view, 2)));
        set_text(entry(view, 2), "a 'b c'");
        assert!(!has_error(entry(view, 2)));
        set_text(entry(view, 4), "A");
        assert!(has_error(entry(view, 4)));
        set_active(check(view, 0), true);
        set_active(check(view, 1), false);
        let r = cstr(root_s);
        let c = debug_config_store_get(store, r.as_ptr());
        assert_eq!(text((*c).args), Some("a 'b c'"));
        assert_eq!(text((*c).env), Some("A"));
        assert!((*c).stop_on_entry != 0);
        assert!((*c).build_first == 0);
        // Written shortly after
        assert!(wait_file(&ini, "args=a 'b c'"));
        assert!(wait_file(&ini, "build-first=false"));
        // Shown again from the configuration
        gffi::g_free((*c).program.cast());
        (*c).program = gffi::g_strdup(c"build/demo".as_ptr());
        debug_config_view_refresh(view);
        assert_eq!(text(g::gtk_editable_get_text(entry(view, 0).cast())), Some("build/demo"));
        // A change, then the store gone: written first
        set_text(entry(view, 3), "out");
        debug_config_view_set_store(null_mut());
        let content = std::fs::read_to_string(&ini);
        assert!(content.is_ok());
        assert!(content.unwrap().contains("cwd=out"));
        g::gtk_window_destroy(win.cast());
        spin(20);
        debug_config_store_free(store);
        set_editors(app, null_mut());
        free_tab(tab);
        gffi::g_free(app.cast());
    }
}

fn python() {
    if no_display() {
        return;
    }
    let ini = dir().join("py").join("file").join("debug.ini"); // under a file: not saved
    put("py/file", "");
    put("py/.git/HEAD", "ref: refs/heads/main\n");
    put("py/b.py", "");
    put("py/.hidden.py", "");
    put("py/a.py", "");
    let store = store_new(&ini);
    // SAFETY (the calls of the case): the store, the view and the AppData of
    // the case
    unsafe {
        debug_config_view_set_store(store);
        let tab = new_tab(&put("py/tool.py", "print(1)\n"));
        let app = new_app();
        set_editors(app, tab);
        let view = debug_config_view_new(app);
        g::gtk_expander_set_expanded(view.cast(), 1);
        let win = show(view);
        spin(50);
        assert_eq!(label_text(label(view, 0)), Some("Script"));
        assert_eq!(placeholder(entry(view, 0)), Some("The file of the tab (tool.py)"));
        assert!(placeholder(entry(view, 5)).unwrap().starts_with("Automatic ("));
        assert!(visible(entry(view, 1)));
        assert!(visible(entry(view, 5)));
        assert!(!visible(check(view, 1)));
        assert!(visible(check(view, 2)));
        assert!(g::gtk_widget_get_sensitive(entry(view, 0)) != 0);
        // A module runs in place of the script
        set_text(entry(view, 1), "pkg.main");
        assert!(g::gtk_widget_get_sensitive(entry(view, 0)) == 0);
        set_text(entry(view, 1), "");
        assert!(g::gtk_widget_get_sensitive(entry(view, 0)) != 0);
        // The scripts of the folder suggested, sorted, the hidden one left out
        let e = entry(view, 0);
        g::gtk_widget_grab_focus(e);
        set_text(e, "x");
        set_text(e, "");
        spin(100);
        let mut pop = null_mut();
        let mut ch = g::gtk_widget_get_first_child(e);
        while !ch.is_null() {
            if gobject::g_type_check_instance_is_a(ch.cast(), g::gtk_popover_get_type()) != 0 {
                pop = ch;
            }
            ch = g::gtk_widget_get_next_sibling(ch);
        }
        assert!(!pop.is_null());
        assert!(visible(pop));
        {
            let scroll = g::gtk_popover_get_child(pop.cast());
            let list = g::gtk_scrolled_window_get_child(scroll.cast());
            let m: *mut gio::GListModel = g::gtk_list_view_get_model(list.cast()).cast();
            let mut got = String::new();
            for i in 0..gio::g_list_model_get_n_items(m) {
                let o = gio::g_list_model_get_item(m, i);
                got.push_str(&format!("{};", text(g::gtk_string_object_get_string(o.cast())).unwrap()));
                gobject::g_object_unref(o.cast());
            }
            assert_eq!(got, "a.py;b.py;tool.py;");
            g::gtk_popover_popdown(pop.cast());
            spin(20);
        }
        // The save fails: told
        set_active(check(view, 2), false);
        let end = Instant::now() + Duration::from_secs(5);
        while app_notice_get(app, null_mut(), null_mut()).is_null() && Instant::now() < end {
            spin(50);
        }
        assert!(text(app_notice_get(app, null_mut(), null_mut())).unwrap().starts_with("The debug configuration was not saved: "));
        // No tab: the empty section
        set_editors(app, null_mut());
        debug_config_view_refresh(view);
        assert!(visible(empty_label(view)));
        assert_eq!(title(view), Some("Configuration"));
        g::gtk_window_destroy(win.cast());
        spin(20);
        debug_config_view_set_store(null_mut());
        debug_config_store_free(store);
        free_tab(tab);
        // app kept: its notice
    }
}
