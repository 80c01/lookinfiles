//! Unit tests of quick_open (rust/lookin/src/search/quick_open.rs), with the
//! real recent places (nav_history, the configuration in a temporary
//! folder): Ctrl+P lists the files of the project (a temporary folder) in a
//! worker, the note counts them; typing filters them by fuzzy matching, best
//! first, the letters matched in bold; nothing typed: the recent files of
//! the project first; Up / Down / Ctrl+N / Ctrl+P / Page Down move the
//! selection, Escape closes; a file gone: a notice. Alt+R lists the recent
//! folders (not the one shown) then the recent files.
//! Needs a display: skipped without one.

use lookin::core::app_types::app_static;
use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_free, app_notice_get};
use lookin::core::app_types::AppData;
use lookin::explorer::nav_history::{nav_history_file_opened, nav_history_folder_changed};
use lookin::search::quick_open::{quick_open_show, quick_open_show_recent};
use lookin::widgets::dialog::app_dialog_get_type;
use crate::support::dialog::{app_dialog_dismiss_top, app_dialog_window_overlay_new};
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, c_void};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "quick_open",
    display: true,
    cases: &[("list", list), ("gone", gone), ("recent", recent)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static HOME: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

/// Before any GLib call caches the user directories
fn init() {
    setenv("LANGUAGE", "C");
    let home = tmp_dir("qopen-home-XXXXXX");
    for v in ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME"] {
        setenv(v, home.to_str().unwrap());
    }
    HOME.set(home);
}

fn fini() {
    let _ = std::fs::remove_dir_all(HOME.with_borrow(PathBuf::clone));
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

fn find_type(root: W, t: glib::GType) -> W {
    if root.is_null() {
        return null_mut();
    }
    // SAFETY: a live widget and its children
    unsafe {
        if gobject::g_type_check_instance_is_a(root.cast(), t) != 0 {
            return root;
        }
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

struct World {
    app: *mut AppData,
    win: W,
    dir: String,
}

const FILES: [&str; 5] = ["main.c", "README.md", "src/util.c", "src/deep/main_loop.h", "docs/guide.md"];

fn world_new() -> World {
    let dir = tmp_dir("qopen-XXXXXX").to_str().unwrap().to_owned();
    for f in FILES {
        let path = PathBuf::from(&dir).join(f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "x").unwrap();
    }
    let d = cstr(&dir);
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave (kept, as the C test did)
    unsafe {
        let app: *mut AppData = crate::support::app::app_new();
        (*app).viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        crate::support::app::with_notebook(app);
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), g::gtk_label_new(c"preview".as_ptr()),
                                    g::gtk_label_new(c"Preview".as_ptr()));
        g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).notebook.ptr());
        let win = window(app_dialog_window_overlay_new((*app).viewer_box.ptr()));
        g::gtk_window_set_default_size(win.cast(), 1000, 700);
        (*app).window.set_ptr(win.cast());
        (*app).base_dir.set(lookin::glib::take(glib::g_strdup(d.as_ptr())).as_deref());
        World { app, win, dir }
    }
}

fn world_free(w: World) {
    // SAFETY: the world's window
    unsafe { app_dialog_dismiss_top(w.win.cast()) };
    spin(50);
    // SAFETY: as above
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(50);
    let _ = std::fs::remove_dir_all(&w.dir);
    // SAFETY: the app
    unsafe {
        app_events_free(app_static(w.app));
        (*w.app).base_dir.clear();
    }
}

fn dialog_of(w: &World) -> W {
    // SAFETY: the world's window
    find_type(unsafe { g::gtk_window_get_child(w.win.cast()) }, app_dialog_get_type())
}

fn selection_of(w: &World) -> *mut g::GtkSingleSelection {
    // SAFETY: a GType getter; the dialog's list view
    unsafe {
        let list = find_type(dialog_of(w), g::gtk_list_view_get_type());
        g::gtk_list_view_get_model(list.cast()).cast()
    }
}

/// Row i of the list (its relative path), or None
fn row(w: &World, i: c_uint) -> Option<String> {
    let m = selection_of(w);
    // SAFETY: the list's model; the item kept by the list
    unsafe {
        if i >= gio::g_list_model_get_n_items(m.cast()) {
            return None;
        }
        let o = gio::g_list_model_get_item(m.cast(), i);
        let s = borrowed(g::gtk_string_object_get_string(o.cast())).map(str::to_owned);
        gobject::g_object_unref(o.cast());
        s
    }
}

fn rows(w: &World) -> c_uint {
    // SAFETY: the list's model
    unsafe { gio::g_list_model_get_n_items(selection_of(w).cast()) }
}

fn selected(w: &World) -> c_uint {
    // SAFETY: the list's model
    unsafe { g::gtk_single_selection_get_selected(selection_of(w)) }
}

/// The note under the list: the last label of the dialog's content
fn note(w: &World) -> String {
    // SAFETY: a GType getter; the dialog's widgets
    unsafe {
        let list = find_type(dialog_of(w), g::gtk_scrolled_window_get_type());
        let label = g::gtk_widget_get_next_sibling(list);
        borrowed(g::gtk_label_get_text(label.cast())).unwrap().to_owned()
    }
}

/// Row i once the search shows want, or what it shows after 3 s (the search
/// runs after a delay, later under load)
fn wait_row(w: &World, i: c_uint, want: &str) -> Option<String> {
    let end = Instant::now() + Duration::from_secs(3);
    while row(w, i).as_deref() != Some(want) && Instant::now() < end {
        spin(10);
    }
    row(w, i)
}

/// *data: the text waited for, NULL once searched
unsafe extern "C" fn on_searched(entry: *mut g::GtkSearchEntry, data: *mut c_void) {
    let want = &mut *(data as *mut Option<String>);
    if want.as_deref() == borrowed(g::gtk_editable_get_text(entry.cast())) {
        *want = None;
    }
}

type SearchedFn = unsafe extern "C" fn(*mut g::GtkSearchEntry, *mut c_void);

/// Typed, until the list is filtered: the entry's search-changed comes after
/// its delay (later under load), the list's own handler first; 5 s at most.
/// (Replacing a text empties the entry first, which is searched at once.)
fn type_text(w: &World, text: &str) {
    let entry = find_type(dialog_of(w), unsafe_type(g::gtk_search_entry_get_type));
    let mut want = Some(text.to_owned());
    let t = cstr(text);
    // SAFETY: the dialog's entry; want outlives the handler, disconnected here
    unsafe {
        let id = gobject::g_signal_connect_data(
            entry.cast(),
            c"search-changed".as_ptr(),
            Some(std::mem::transmute::<SearchedFn, unsafe extern "C" fn()>(on_searched)),
            (&mut want as *mut Option<String>).cast(),
            None,
            0,
        );
        g::gtk_editable_set_text(entry.cast(), t.as_ptr());
        let end = Instant::now() + Duration::from_secs(5);
        while want.is_some() && Instant::now() < end {
            spin(10);
        }
        gobject::g_signal_handler_disconnect(entry.cast(), id);
    }
    assert!(want.is_none());
}

fn unsafe_type(f: unsafe extern "C" fn() -> glib::GType) -> glib::GType {
    // SAFETY: a GType getter
    unsafe { f() }
}

fn key(w: &World, keyval: c_int, mods: c_uint) -> bool {
    let entry = find_type(dialog_of(w), unsafe_type(g::gtk_search_entry_get_type));
    let mut handled: glib::gboolean = 0;
    // SAFETY: the dialog's entry; the list and items released here
    unsafe {
        let list = g::gtk_widget_observe_controllers(entry);
        // The count read again each time, as in the C: a key may close
        // the dialog, its controllers then gone from the list
        let mut i = 0;
        while i < gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i);
            i += 1;
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0
                && g::gtk_event_controller_get_propagation_phase(c.cast()) == g::GTK_PHASE_CAPTURE
            {
                gobject::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, mods,
                                               &mut handled);
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
    }
    handled != 0
}

fn wait_listed(w: &World) {
    let end = Instant::now() + Duration::from_secs(5);
    while note(w).contains("Listing") && Instant::now() < end {
        spin(10);
    }
}

/// A row's label whose markup passes check
fn any_label(list: W, mapped_only: bool, check: impl Fn(&str) -> bool) -> bool {
    let mut found = false;
    // SAFETY: the list view's children
    unsafe {
        let mut r = g::gtk_widget_get_first_child(list);
        while !r.is_null() {
            let label = find_type(r, g::gtk_label_get_type());
            if !label.is_null() && (!mapped_only || g::gtk_widget_get_mapped(label) != 0)
                && check(borrowed(g::gtk_label_get_label(label.cast())).unwrap())
            {
                found = true;
            }
            r = g::gtk_widget_get_next_sibling(r);
        }
    }
    found
}

fn show(app: *mut AppData) {
    quick_open_show(app);
}

fn list() {
    if no_display() {
        return;
    }
    let w = world_new();
    show(null_mut());
    show(w.app);
    let d = dialog_of(&w);
    assert!(!d.is_null());
    show(w.app); // a dialog open: nothing more
    assert!(dialog_of(&w) == d);
    wait_listed(&w);
    assert_eq!(rows(&w), FILES.len() as c_uint);
    assert_eq!(note(&w), "5 of 5 files · Enter shows it, Ctrl+Enter edits it");
    // Relative paths
    for i in 0..rows(&w) {
        assert!(!row(&w, i).unwrap().starts_with('/'));
    }
    // Typed: the fuzzy matches, best first
    type_text(&w, "main");
    assert_eq!(rows(&w), 2);
    assert_eq!(wait_row(&w, 0, "main.c").as_deref(), Some("main.c"));
    assert_eq!(wait_row(&w, 1, "src/deep/main_loop.h").as_deref(), Some("src/deep/main_loop.h"));
    assert_eq!(note(&w), "2 of 5 files · Enter shows it, Ctrl+Enter edits it");
    assert_eq!(selected(&w), 0);
    // The letters matched in bold, the folder after the name
    // SAFETY: a GType getter
    let list = find_type(dialog_of(&w), unsafe { g::gtk_list_view_get_type() });
    spin(50);
    assert!(any_label(list, false, |l| l.contains("<b>m</b>")));
    // Letters matched in the folder: bold there too
    type_text(&w, "deep");
    assert_eq!(wait_row(&w, 0, "src/deep/main_loop.h").as_deref(), Some("src/deep/main_loop.h"));
    spin(50);
    assert!(any_label(list, true, |l| l.contains("main_loop.h  <span") && l.contains("<b>d</b>")));
    type_text(&w, "zzzz");
    assert_eq!(rows(&w), 0);
    assert_eq!(note(&w), "0 of 5 files · Enter shows it, Ctrl+Enter edits it");
    // Keys
    type_text(&w, "");
    assert!(key(&w, gdk::GDK_KEY_Down, 0));
    assert_eq!(selected(&w), 1);
    assert!(key(&w, gdk::GDK_KEY_n, gdk::GDK_CONTROL_MASK));
    assert_eq!(selected(&w), 2);
    assert!(key(&w, gdk::GDK_KEY_k, gdk::GDK_CONTROL_MASK));
    assert_eq!(selected(&w), 1);
    assert!(key(&w, gdk::GDK_KEY_Page_Down, 0));
    assert_eq!(selected(&w), 4);
    assert!(key(&w, gdk::GDK_KEY_Up, 0));
    assert_eq!(selected(&w), 3);
    assert!(key(&w, gdk::GDK_KEY_Page_Up, 0));
    assert_eq!(selected(&w), 0);
    assert!(!key(&w, gdk::GDK_KEY_a, 0));
    assert!(key(&w, gdk::GDK_KEY_Escape, 0));
    spin(50);
    assert!(dialog_of(&w).is_null());
    world_free(w);
}

fn gone() {
    if no_display() {
        return;
    }
    let w = world_new();
    show(w.app);
    wait_listed(&w);
    type_text(&w, "guide");
    assert_eq!(wait_row(&w, 0, "docs/guide.md").as_deref(), Some("docs/guide.md"));
    let path = format!("{}/docs/guide.md", w.dir);
    std::fs::remove_file(&path).unwrap();
    assert!(key(&w, gdk::GDK_KEY_Return, 0));
    spin(50);
    assert!(dialog_of(&w).is_null());
    // SAFETY: the app
    let notice = unsafe { borrowed(app_notice_get(app_static(w.app), null_mut(), null_mut())) };
    assert_eq!(notice, Some(format!("“{path}” no longer exists").as_str()));
    world_free(w);
}

fn recent() {
    if no_display() {
        return;
    }
    let w = world_new();
    let guide = format!("{}/docs/guide.md", w.dir);
    let util = format!("{}/src/util.c", w.dir);
    let (gc, uc) = (cstr(&guide), cstr(&util));
    nav_history_file_opened(app_static(w.app), Some(gc.to_bytes()));
    nav_history_file_opened(app_static(w.app), Some(uc.to_bytes())); // the most recent
    // Nothing typed: the recent files of the project first, most recent first
    show(w.app);
    wait_listed(&w);
    assert_eq!(wait_row(&w, 0, "src/util.c").as_deref(), Some("src/util.c"));
    assert_eq!(wait_row(&w, 1, "docs/guide.md").as_deref(), Some("docs/guide.md"));
    // SAFETY: the world's window
    unsafe { app_dialog_dismiss_top(w.win.cast()) };
    spin(50);
    // Alt+R: the recent places, folders first but the one shown
    let other = format!("{}/src", w.dir);
    let (dc, oc) = (cstr(&w.dir), cstr(&other));
    nav_history_folder_changed(app_static(w.app), None, Some(dc.to_bytes()), None);
    nav_history_folder_changed(app_static(w.app), None, Some(oc.to_bytes()), None);
    quick_open_show_recent(null_mut());
    quick_open_show_recent(w.app);
    assert!(!dialog_of(&w).is_null());
    assert_eq!(wait_row(&w, 0, &other), Some(other.clone()));
    assert_eq!(wait_row(&w, 1, &util), Some(util.clone()));
    assert_eq!(wait_row(&w, 2, &guide), Some(guide.clone()));
    assert_eq!(note(&w), "3 of 3 recent places · Enter opens a folder or shows a file, Ctrl+Enter edits a file");
    type_text(&w, "guide");
    assert_eq!(rows(&w), 1);
    assert_eq!(wait_row(&w, 0, &guide), Some(guide.clone()));
    world_free(w);
}
