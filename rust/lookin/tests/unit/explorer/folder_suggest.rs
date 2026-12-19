//! Unit tests of folder_suggest (rust/lookin/src/explorer/folder_suggest.rs):
//! after the subfolders of a path typed, the recent folders that go on from
//! it ('~' kept, the folder typed itself left out, duplicates dropped);
//! for other texts, the recent folders matching it as in Ctrl+P, best
//! first; for no text, all of them, most recent first. Needs a display:
//! skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_types::AppData;
use lookin::explorer::folder_suggest::{folder_suggest_attach, folder_suggest_is_open};
use lookin::explorer::nav_history::nav_history_folder_changed;
use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::null;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "folder_suggest",
    display: true,
    cases: &[("recent", recent_case)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static ROOT: RefCell<String> = const { RefCell::new(String::new()) };
}

fn root() -> String {
    ROOT.with_borrow(String::clone)
}

fn init() {
    let root = tmp_dir("test-folder-suggest-XXXXXX");
    for d in ["proj", "projects", "other", "gone"] {
        std::fs::create_dir(root.join(d)).unwrap();
    }
    setenv("HOME", root.to_str().unwrap());
    setenv("XDG_CONFIG_HOME", root.join(".config").to_str().unwrap());
    ROOT.with_borrow_mut(|r| *r = root.to_str().unwrap().to_string());
}

fn fini() {
    let _ = std::fs::remove_dir_all(PathBuf::from(root()));
}

/// The main loop run 150 ms: the folder read
fn run_loop() {
    let end = Instant::now() + Duration::from_millis(150);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn is_a(w: *mut g::GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: NULL or a GObject
    !w.is_null() && unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) } != 0
}

/// The suggestions shown, space separated, "<r>" for the tree's folder when
/// not after '~'
fn shown(entry: *mut g::GtkWidget) -> String {
    let root = root();
    let mut out = String::new();
    // SAFETY: entry is a live widget; its popover holds a scrolled list view
    // of GtkStringObject
    unsafe {
        let mut c = g::gtk_widget_get_first_child(entry);
        while !c.is_null() {
            if is_a(c, g::gtk_popover_get_type()) && g::gtk_widget_get_visible(c) != 0 {
                let list = g::gtk_scrolled_window_get_child(g::gtk_popover_get_child(c.cast()).cast());
                let model = g::gtk_list_view_get_model(list.cast()) as *mut gtk4::gio::ffi::GListModel;
                for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(model) {
                    let o = gtk4::gio::ffi::g_list_model_get_item(model, i) as *mut g::GtkStringObject;
                    let t = borrowed(g::gtk_string_object_get_string(o)).unwrap().to_string();
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    match t.strip_prefix(&root) {
                        Some(rest) => {
                            out.push_str("<r>");
                            out.push_str(rest);
                        }
                        None => out.push_str(&t),
                    }
                    gobject::g_object_unref(o.cast());
                }
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    out
}

fn type_text(entry: *mut g::GtkWidget, text: &str) {
    let t = cstr(text);
    // SAFETY: entry is a live GtkEntry, a C string
    unsafe {
        g::gtk_editable_set_text(entry.cast(), t.as_ptr());
        g::gtk_editable_set_position(entry.cast(), -1);
    }
    run_loop();
}

fn recent(app: *mut AppData, rel: &str) {
    let p = if rel.starts_with('/') { rel.to_string() } else { format!("{}/{}", root(), rel) };
    let p = cstr(&p);
    // SAFETY: the case's app, C strings
    unsafe { nav_history_folder_changed(app, c"/start".as_ptr(), p.as_ptr(), null()) };
}

fn is_open(entry: *mut g::GtkWidget) -> bool {
    // SAFETY: a live entry
    folder_suggest_is_open(&*unsafe { gtk4::glib::translate::from_glib_borrow::<_, gtk4::Widget>(entry) })
}

fn recent_case() {
    if no_display() {
        return;
    }
    // SAFETY: a zeroed AppData is what g_new0() gave
    let app: *mut AppData = Box::into_raw(Box::new(unsafe { std::mem::zeroed() }));
    // SAFETY: the case's app
    unsafe { (*app).num_workspaces = 1 };
    // Most recent last
    recent(app, "other");
    recent(app, "/srv/proj");
    recent(app, "projects");
    recent(app, "gone/deep");
    recent(app, "gone/deep/er");
    recent(app, "proj/a");
    // SAFETY: GTK is started; the widgets go into the test's window
    let (entry, win) = unsafe {
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        let entry = g::gtk_entry_new();
        g::gtk_box_append(bx.cast(), entry);
        g::gtk_box_append(bx.cast(), g::gtk_button_new_with_label(c"other".as_ptr()));
        folder_suggest_attach(&gtk4::glib::translate::from_glib_borrow::<_, gtk4::Widget>(entry), app);
        let win = window(bx);
        g::gtk_widget_grab_focus(entry);
        (entry, win)
    };
    run_loop();
    assert!(!is_open(entry));
    // No text: every recent folder, most recent first, '~' for HOME
    type_text(entry, "x");
    type_text(entry, "");
    assert!(is_open(entry));
    assert_eq!(shown(entry), "~/proj/a ~/gone/deep/er ~/gone/deep ~/projects /srv/proj ~/other");
    // A path: its subfolders, then the recent ones going on from it, the
    // one listed already once
    type_text(entry, "~/pro");
    assert_eq!(shown(entry), "~/proj ~/projects ~/proj/a");
    // The recent folders going on from a name begun
    type_text(entry, "~/gone/dee");
    assert_eq!(shown(entry), "~/gone/deep/er ~/gone/deep");
    // The folder typed is no suggestion, what is below it is
    type_text(entry, "~/gone/deep");
    assert_eq!(shown(entry), "~/gone/deep/er");
    // Without '~': the full paths
    let full = format!("{}/pro", root());
    type_text(entry, &full);
    assert_eq!(shown(entry), "<r>/proj <r>/projects <r>/proj/a");
    // Other text: as in Ctrl+P, the best match first, none for no match
    type_text(entry, "srv");
    assert_eq!(shown(entry), "/srv/proj");
    type_text(entry, "deep");
    assert_eq!(shown(entry), "~/gone/deep ~/gone/deep/er");
    // The same score: in the collation order, not the recent one
    recent(app, "tie/b");
    recent(app, "tie/c");
    type_text(entry, "tie");
    assert_eq!(shown(entry), "~/tie/b ~/tie/c");
    type_text(entry, "qqq");
    assert_eq!(shown(entry), "");
    assert!(!is_open(entry));
    // SAFETY: the test's window
    unsafe { g::gtk_window_destroy(win.cast()) };
    // SAFETY: from Box::into_raw above
    drop(unsafe { Box::from_raw(app) });
}
