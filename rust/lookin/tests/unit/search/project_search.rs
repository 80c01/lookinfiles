//! Unit tests of project_search (rust/lookin/src/search/project_search.rs),
//! with the real Search tab (code_refs, in a notebook): Ctrl+Shift+F asks
//! for a text, its options (Alt+M / W / R / L, regex and letters in order
//! exclusive, whole word off with letters in order) and the files to include
//! / exclude; an invalid regular expression is shown and cannot be
//! searched; Search fills the Search tab with the matches of the project's
//! files; the next prompt has the last text, options and filters; the
//! selection of the editor tab on one line comes first; the notes form has
//! no filters; a workspace hidden takes its Search tab, shown gives it back,
//! removed drops it.
//! Needs a display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::app_events_free;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::search::project_search::*;
use lookin::widgets::dialog::{app_dialog_dismiss_top, app_dialog_get_type, app_dialog_response,
                              app_dialog_window_overlay_new};
use std::ffi::{c_int, c_uint};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "project_search",
    display: true,
    cases: &[("prompt", prompt), ("search", search), ("notes_and_workspaces", notes_and_workspaces)],
    init: Some(init),
    ..Suite::BASE
};

/// APP_RESPONSE_CANCEL of dialog.h
const APP_RESPONSE_CANCEL: c_int = -6;

fn init() {
    setenv("LANGUAGE", "C");
}

type W = *mut g::GtkWidget;

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

struct World {
    app: *mut AppData,
    win: W,
    dir: String,
}

fn put(dir: &str, rel: &str, text: &str) {
    let path = Path::new(dir).join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
}

fn world_new() -> World {
    let dir = tmp_dir("lookin-psearch-XXXXXX").to_str().unwrap().to_owned();
    put(&dir, "a.c", "int alpha = 1;\nbeta\n");
    put(&dir, "src/b.txt", "Alpha and alphabet\n");
    put(&dir, "docs/c.md", "nothing here\n");
    let d = cstr(&dir);
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
    let w = unsafe {
        let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        (*app).base_dir = glib::g_strdup(d.as_ptr());
        (*app).num_workspaces = 2;
        (*app).current_ws = 0;
        (*app).notebook = g::gtk_notebook_new();
        g::gtk_notebook_set_show_tabs((*app).notebook.cast(), 0); // its tabs' gizmo warns, unthemed
        (*app).viewer_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_box_append((*app).viewer_box.cast(), (*app).notebook);
        let win = window(app_dialog_window_overlay_new((*app).viewer_box));
        g::gtk_window_set_default_size(win.cast(), 900, 600);
        (*app).window = win.cast();
        World { app, win, dir }
    };
    spin(30);
    w
}

fn world_free(w: World) {
    // SAFETY: the world's window and app
    unsafe {
        app_dialog_dismiss_top(w.win.cast());
        for k in 0..(*w.app).num_workspaces as usize {
            project_search_workspace_removed(w.app, &mut (&mut (*w.app).workspaces)[k]);
        }
    }
    spin(30);
    // SAFETY: as above
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(50);
    // SAFETY: the app, no longer used
    unsafe {
        app_events_free(w.app);
        glib::g_free((*w.app).base_dir.cast());
        drop(Box::from_raw(w.app));
    }
    let _ = std::fs::remove_dir_all(&w.dir);
}

fn is_a(w: *mut std::ffi::c_void, t: glib::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn find_type(root: W, t: glib::GType) -> W {
    if root.is_null() {
        return null_mut();
    }
    if is_a(root.cast(), t) {
        return root;
    }
    // SAFETY: a live widget and its children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(root);
        while !c.is_null() {
            let found = find_type(c, t);
            if !found.is_null() {
                return found;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn collect(w: W, t: glib::GType, out: &mut Vec<W>) {
    if is_a(w.cast(), t) {
        out.push(w);
    }
    // SAFETY: a live widget and its children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            collect(c, t, out);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

fn dialog_of(w: &World) -> W {
    // SAFETY: the world's window
    find_type(unsafe { g::gtk_window_get_child(w.win.cast()) }, app_dialog_get_type())
}

/// The texts of the visible labels under root, between "|"
fn texts(root: W) -> String {
    let mut labels = Vec::new();
    // SAFETY: a GType getter
    collect(root, unsafe { g::gtk_label_get_type() }, &mut labels);
    let mut s = String::new();
    for l in labels {
        // SAFETY: a live label
        unsafe {
            if g::gtk_widget_is_visible(l) != 0 {
                s.push_str(borrowed(g::gtk_label_get_text(l.cast())).unwrap());
                s.push('|');
            }
        }
    }
    s
}

fn alt_key(d: W, keyval: c_int, mods: c_uint) -> bool {
    let mut handled: glib::gboolean = 0;
    // SAFETY: a live widget; the list and items released here
    unsafe {
        let list = g::gtk_widget_observe_controllers(d);
        let mut i = 0;
        while i < gio::g_list_model_get_n_items(list) && handled == 0 {
            let c = gio::g_list_model_get_item(list, i);
            if is_a(c, g::gtk_event_controller_key_get_type())
                && g::gtk_event_controller_get_propagation_phase(c.cast()) == g::GTK_PHASE_CAPTURE
            {
                gobject::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, mods,
                                               &mut handled);
            }
            gobject::g_object_unref(c.cast());
            i += 1;
        }
        gobject::g_object_unref(list.cast());
    }
    handled != 0
}

/// The option toggles: case, word, regex, letters in order
fn option(d: W, k: usize) -> W {
    let mut t = Vec::new();
    // SAFETY: a GType getter
    collect(d, unsafe { g::gtk_toggle_button_get_type() }, &mut t);
    assert_eq!(t.len(), 4);
    t[k]
}

fn active(b: W) -> bool {
    // SAFETY: a live toggle button
    unsafe { g::gtk_toggle_button_get_active(b.cast()) != 0 }
}

fn sensitive(b: W) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_sensitive(b) != 0 }
}

fn entry_n(d: W, k: usize) -> W {
    let mut e = Vec::new();
    // SAFETY: a GType getter
    collect(d, unsafe { g::gtk_entry_get_type() }, &mut e);
    e.get(k).copied().unwrap_or(null_mut())
}

fn text_of(e: W) -> String {
    // SAFETY: a live editable
    unsafe { borrowed(g::gtk_editable_get_text(e.cast())).unwrap().to_owned() }
}

fn set_text(e: W, text: &str) {
    let t = cstr(text);
    // SAFETY: a live editable
    unsafe { g::gtk_editable_set_text(e.cast(), t.as_ptr()) };
}

fn error_class(e: W) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_has_css_class(e, c"error".as_ptr()) != 0 }
}

fn respond(d: W, r: c_int) {
    // SAFETY: a live dialog
    unsafe { app_dialog_response(d.cast(), r) };
}

fn search_page(w: &World) -> W {
    // SAFETY: the app
    unsafe { (*w.app).search_page }
}

/// The header of the Search tab once the search ended (at most 10 s)
fn searched(w: &World) -> String {
    for _ in 0..1000 {
        spin(10);
        if search_page(w).is_null() {
            continue;
        }
        let t = texts(search_page(w));
        if !t.contains("Searching") {
            return t;
        }
    }
    unreachable!("the search did not end");
}

fn show(app: *mut AppData) {
    // SAFETY: NULL or the app
    unsafe { project_search_show(app) };
}

fn prompt() {
    if no_display() {
        return;
    }
    let w = world_new();
    show(null_mut());
    show(w.app);
    let d = dialog_of(&w);
    assert!(!d.is_null());
    let t = texts(d);
    assert!(t.contains("Search in Files|"));
    assert!(t.contains("Files to include|"));
    assert!(t.contains("In the files of "));
    // A second prompt: not while one is open
    show(w.app);
    let entry = entry_n(d, 0);
    assert_eq!(text_of(entry), "");
    // Alt+R then Alt+L: exclusive; letters in order make whole word insensitive
    assert!(alt_key(d, gdk::GDK_KEY_r, gdk::GDK_ALT_MASK));
    assert!(active(option(d, 2)));
    assert!(alt_key(d, gdk::GDK_KEY_L, gdk::GDK_ALT_MASK));
    assert!(!active(option(d, 2)));
    assert!(active(option(d, 3)));
    assert!(!sensitive(option(d, 1)));
    assert!(alt_key(d, gdk::GDK_KEY_w, gdk::GDK_ALT_MASK)); // taken, nothing done
    assert!(!active(option(d, 1)));
    assert!(!alt_key(d, gdk::GDK_KEY_m, gdk::GDK_ALT_MASK | gdk::GDK_CONTROL_MASK));
    assert!(!alt_key(d, gdk::GDK_KEY_x, gdk::GDK_ALT_MASK));
    assert!(!active(option(d, 0)));
    // An invalid regular expression: shown, Search insensitive and refused
    assert!(alt_key(d, gdk::GDK_KEY_r, gdk::GDK_ALT_MASK));
    assert!(sensitive(option(d, 1)));
    set_text(entry, "(");
    assert!(error_class(entry));
    respond(d, 1);
    assert!(dialog_of(&w) == d);
    assert!(search_page(&w).is_null());
    set_text(entry, "x");
    assert!(!error_class(entry));
    respond(d, APP_RESPONSE_CANCEL);
    spin(30);
    assert!(dialog_of(&w).is_null());
    assert!(search_page(&w).is_null()); // cancelled: no search
    world_free(w);
}

fn search() {
    if no_display() {
        return;
    }
    let w = world_new();
    show(w.app);
    let d = dialog_of(&w);
    set_text(entry_n(d, 0), "alpha");
    set_text(entry_n(d, 2), "docs/");
    respond(d, 1);
    spin(30);
    assert!(dialog_of(&w).is_null());
    let t = searched(&w);
    // Any case: both files, "docs/" excluded
    assert!(t.contains("a.c"));
    assert!(t.contains("b.txt"));
    assert!(t.contains("not in docs/"));
    // The next prompt: the same text, options and filters
    show(w.app);
    let d = dialog_of(&w);
    assert_eq!(text_of(entry_n(d, 0)), "alpha");
    assert_eq!(text_of(entry_n(d, 1)), "");
    assert_eq!(text_of(entry_n(d, 2)), "docs/");
    // Match case, only the .txt files
    assert!(alt_key(d, gdk::GDK_KEY_m, gdk::GDK_ALT_MASK));
    set_text(entry_n(d, 1), "*.txt");
    respond(d, 1);
    let t = searched(&w);
    assert!(!t.contains("a.c"));
    assert!(t.contains("b.txt"));
    assert!(t.contains("in *.txt"));
    show(w.app);
    let d = dialog_of(&w);
    assert!(active(option(d, 0)));
    // An empty text: no search
    set_text(entry_n(d, 0), "");
    respond(d, 1);
    spin(30);
    assert!(dialog_of(&w).is_null());
    // The editor's selection on one line comes first
    // SAFETY: a zeroed EditorTab is what {0} gave; it outlives its use by the app (unset below)
    let mut tab: Box<EditorTab> = Box::new(unsafe { std::mem::zeroed() });
    // SAFETY: a new buffer, released below; the app
    unsafe {
        tab.buffer = g::gtk_text_buffer_new(null_mut());
        g::gtk_text_buffer_set_text(tab.buffer, c"int beta;\nnext".as_ptr(), -1);
    }
    let select = |tab: &EditorTab, from: c_int, to: c_int| {
        // SAFETY: the tab's buffer
        unsafe {
            let mut a: g::GtkTextIter = std::mem::zeroed();
            let mut b: g::GtkTextIter = std::mem::zeroed();
            g::gtk_text_buffer_get_iter_at_offset(tab.buffer, &mut a, from);
            g::gtk_text_buffer_get_iter_at_offset(tab.buffer, &mut b, to);
            g::gtk_text_buffer_select_range(tab.buffer, &a, &b);
        }
    };
    select(&tab, 4, 8);
    // SAFETY: the app; the tab outlives its use
    unsafe {
        (*w.app).editors = glib::g_list_append(null_mut(), (&mut *tab as *mut EditorTab).cast());
        (*w.app).last_focused_editor = &mut *tab;
    }
    show(w.app);
    let d = dialog_of(&w);
    assert_eq!(text_of(entry_n(d, 0)), "beta");
    respond(d, APP_RESPONSE_CANCEL);
    spin(30);
    // On two lines: the last search
    select(&tab, 4, 12);
    show(w.app);
    let d = dialog_of(&w);
    assert_eq!(text_of(entry_n(d, 0)), "alpha");
    respond(d, APP_RESPONSE_CANCEL);
    spin(30);
    // SAFETY: the app; the tab's buffer
    unsafe {
        (*w.app).last_focused_editor = null_mut();
        glib::g_list_free((*w.app).editors);
        (*w.app).editors = null_mut();
        gobject::g_object_unref(tab.buffer.cast());
    }
    world_free(w);
}

fn notes_and_workspaces() {
    if no_display() {
        return;
    }
    let area = SearchArea { exclude: c"*.md".as_ptr(), xml_name: null(), describe: null(), open: null() };
    let w = world_new();
    let dir = cstr(&w.dir);
    // SAFETY: the app; NULL or a C string; NULL or the area
    unsafe {
        project_search_show_notes(w.app, null(), &area);
        project_search_show_notes(w.app, dir.as_ptr(), null());
    }
    assert!(dialog_of(&w).is_null());
    // SAFETY: as above
    unsafe { project_search_show_notes(w.app, dir.as_ptr(), &area) };
    let d = dialog_of(&w);
    assert!(!d.is_null());
    let t = texts(d);
    assert!(t.contains("Search in Notes|"));
    assert!(t.contains("In the notes ("));
    assert!(!t.contains("Files to include"));
    set_text(entry_n(d, 0), "here");
    respond(d, 1);
    let t = searched(&w);
    assert!(!t.contains("c.md")); // excluded by the area
    // The workspace left takes its Search tab; shown, it comes back
    let page = search_page(&w);
    assert!(!page.is_null());
    // SAFETY: the app and its workspaces
    unsafe {
        let app = w.app;
        let ws = move |k: usize| std::ptr::addr_of_mut!((*app).workspaces[k]);
        project_search_workspace_hidden(app, ws(0));
        assert_eq!(g::gtk_notebook_page_num((*app).notebook.cast(), page), -1);
        (*app).current_ws = 1;
        project_search_workspace_shown(app, ws(1)); // none
        (*app).current_ws = 0;
        project_search_workspace_shown(app, ws(0));
        assert!(g::gtk_notebook_page_num((*app).notebook.cast(), page) >= 0);
    }
    // The notes' search does not change the project's filters
    show(w.app);
    let d = dialog_of(&w);
    assert_eq!(text_of(entry_n(d, 0)), "here");
    assert_eq!(text_of(entry_n(d, 2)), "");
    respond(d, APP_RESPONSE_CANCEL);
    spin(30);
    // Removed: its tab goes, its state too
    // SAFETY: the app and its workspaces
    unsafe {
        project_search_workspace_removed(w.app, &mut (&mut (*w.app).workspaces)[0]);
        assert!((&(*w.app).workspaces)[0].search_state.is_null());
        assert_eq!(g::gtk_notebook_get_n_pages((*w.app).notebook.cast()), 0);
    }
    world_free(w);
}
