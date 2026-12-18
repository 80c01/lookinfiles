//! git_repo_view: the identity, remotes (a push URL, a secret masked),
//! branches (head, no upstream) and configuration read on a worker thread
//! when the view is on screen; the filter (words, none matching); the Edit
//! button asking for .git/config (APP_EVENT_EDIT_PATH); an empty
//! repository; a folder that is no repository; NULL calls. Needs a display
//! and git.

use crate::support::display::{self, no_display};
use crate::support::git_view as gv;
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::AppData;
use lookin::git::git_repo_view::*;
use std::cell::RefCell;
use std::ffi::c_int;
use std::path::PathBuf;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "git_repo_view",
    display: true,
    cases: &[("view", view)],
    init: Some(init),
    fini: Some(fini),
};

// AppEventType (src/core/app_events.h)
const APP_EVENT_EDIT_PATH: c_int = 19;

thread_local! {
    static ASKED: RefCell<Option<String>> = const { RefCell::new(None) };
    static HOME: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn init() {
    // No global config of the machine: an empty HOME, before git starts
    let home = tmp_dir("git-repo-view-home-XXXXXX");
    setenv("HOME", home.to_str().unwrap());
    setenv("XDG_CONFIG_HOME", home.to_str().unwrap());
    HOME.set(Some(home));
}

fn fini() {
    if let Some(home) = HOME.take() {
        let _ = std::fs::remove_dir(home);
    }
}

unsafe extern "C" fn on_edit(app: *mut AppData) {
    // SAFETY: the suite's AppData
    let path = unsafe { borrowed((*app).edit_request_path) }.map(str::to_string);
    ASKED.set(path);
}

fn filter(w: *mut GtkWidget, text: &str) {
    let t = cstr(text);
    // SAFETY: the view's search entry
    unsafe {
        let entry = gv::nth(w, g::gtk_search_entry_get_type(), 0);
        g::gtk_editable_set_text(entry.cast(), t.as_ptr());
        glib::gobject_ffi::g_signal_emit_by_name(entry.cast(), c"search-changed".as_ptr());
    }
}

fn set_root(v: *mut GitRepoView, root: &std::path::Path, reload: bool) {
    let r = cstr(root.to_str().unwrap());
    // SAFETY: v NULL or the view; a C string
    unsafe { git_repo_view_set_root(v, r.as_ptr(), reload.into()) };
}

fn view() {
    if no_display() || gv::no_git() {
        return;
    }
    let root = gv::repo("repo");
    gv::commit(&root, "a.txt", "a\n", "First");
    gv::git(&root, &["remote", "add", "origin", "https://user:secret@example.com/r.git"]);
    gv::git(&root, &["config", "remote.origin.pushurl", "ssh://example.com/push.git"]);
    gv::git(&root, &["branch", "topic"]);
    let empty = gv::repo("empty");
    let none = gv::tmp().join("none");
    std::fs::create_dir_all(&none).unwrap();
    // SAFETY: an AppData of the case (zeroed, as `AppData app = {0}`), kept
    // until the end of the process
    let app = unsafe { glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) } as *mut AppData;
    // SAFETY: GTK initialized; the view lives with its widget
    unsafe {
        app_events_subscribe(app, APP_EVENT_EDIT_PATH, Some(on_edit));
        let v = git_repo_view_new(app);
        let w: *mut GtkWidget = git_repo_view_widget(v).cast();
        g::gtk_widget_set_size_request(w, 700, 600);
        let win = display::window(w);
        assert!(gv::has_label(w, "|Identity|"));
        assert!(gv::has_label(w, "|Configuration|"));
        set_root(v, &root, false);
        assert!(gv::wait_label(w, "|Name|Ann Lee|(Repository)|"));
        assert!(gv::has_label(w, "|Email|ann@example.com|(Repository)|"));
        assert!(gv::has_label(w, "|origin|"));
        assert!(!gv::has_label(w, "secret"));
        assert!(gv::has_label(w, "|ssh://example.com/push.git|push|"));
        assert!(gv::has_label(w, "|main|no upstream|"));
        assert!(gv::has_label(w, "|topic|no upstream|"));
        assert!(gv::has_label(w, "user.name"));
        filter(w, "USER EMAIL");
        assert!(gv::has_label(w, "user.email"));
        assert!(!gv::has_label(w, "|user.name|"));
        filter(w, "nothing-matches-this");
        assert!(gv::has_label(w, "No setting matches the filter."));
        filter(w, "  ");
        assert!(gv::has_label(w, "|user.name|"));

        // Edit .git/config: asked through the event bus
        let edit = gv::nth(w, g::gtk_button_get_type(), 0);
        glib::gobject_ffi::g_signal_emit_by_name(edit.cast(), c"clicked".as_ptr());
        let asked = ASKED.with_borrow(Clone::clone);
        assert!(asked.is_some());
        assert!(asked.unwrap().ends_with(".git/config"));
        assert!((*app).edit_request_path.is_null());
        let global = gv::nth(w, g::gtk_button_get_type(), 1);
        assert!(g::gtk_widget_get_sensitive(global) == 0); // no global config

        // A setting changed: read again on a reload only
        gv::git(&root, &["config", "user.name", "Bob"]);
        set_root(v, &root, false);
        gv::spin(200);
        assert!(gv::has_label(w, "|Ann Lee|"));
        set_root(v, &root, true);
        assert!(gv::wait_label(w, "|Name|Bob|"));

        set_root(v, &empty, false);
        assert!(gv::wait_label(w, "No branch yet: nothing is committed."));
        assert!(gv::has_label(w, "No remote: this repository is not pushed anywhere."));
        set_root(v, &none, false);
        assert!(gv::wait_label(w, "This repository cannot be read."));

        git_repo_view_cancel(v);
        set_root(null_mut(), &root, true);
        git_repo_view_cancel(null_mut());
        assert!(git_repo_view_widget(null_mut()).is_null());
        g::gtk_window_destroy(win.cast());
        gv::spin(50);
        app_events_free(app);
    }
    gv::done();
}
