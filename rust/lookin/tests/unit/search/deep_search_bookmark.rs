//! Unit tests of deep_search_bookmark (rust/lookin/src/search/deep_search_bookmark.rs),
//! with the real bookmarks and Deep Search tab, the configuration in a
//! temporary folder: Save Search as Bookmark (its dialog: name, folder,
//! check and hint) writes the criteria to searches/<id>.ini and adds a
//! bookmark lookinfiles-search://<id>; an empty name keeps the default one;
//! Cancel saves nothing; no bookmarks or no tab: no dialog. Opening the
//! bookmark runs the search; a missing one shows a message.
//! Needs a display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, owned, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::app_notice_get;
use lookin::core::app_paths::app_config_dir;
use lookin::core::app_types::AppData;
use lookin::explorer::bookmarks::{bookmarks_free, bookmarks_init};
use lookin::search::deep_search_bookmark::{deep_search_bookmark_open, deep_search_bookmark_save};
use lookin::search::deep_search_request::{deep_search_request_run, DeepSearchRequest};
use lookin::search::deep_search_store::*;
use lookin::search::deep_search_tab::{deep_search_tab_close, deep_search_tab_read_saved};
use lookin::widgets::dialog::{app_dialog_get_type, app_dialog_response, app_dialog_window_overlay_new};
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, c_void};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "deep_search_bookmark",
    display: true,
    cases: &[
        ("save", save),
        ("current_folder", current_folder),
        ("cancel", cancel),
        ("no_dialog", no_dialog),
        ("open_missing", open_missing),
    ],
    init: Some(init),
    fini: Some(fini),
};

/// APP_RESPONSE_OK, APP_RESPONSE_CANCEL of dialog.h
const APP_RESPONSE_OK: c_int = -5;
const APP_RESPONSE_CANCEL: c_int = -6;

thread_local! {
    static HOME: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

/// Before any GLib call caches the user directories
fn init() {
    setenv("LANGUAGE", "C");
    let home = tmp_dir("dsbm-home-XXXXXX");
    setenv("XDG_CONFIG_HOME", home.to_str().unwrap());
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

fn is_a(w: *mut c_void, t: glib::GType) -> bool {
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

struct World {
    app: *mut AppData,
    win: W,
    dir: String,
}

fn world_new(with_tab: bool) -> World {
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave (kept, as the C test did)
    let w = unsafe {
        let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        (*app).viewer_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        (*app).notebook = g::gtk_notebook_new();
        g::gtk_widget_set_vexpand((*app).notebook, 1);
        g::gtk_box_append((*app).viewer_box.cast(), (*app).notebook);
        g::gtk_notebook_append_page((*app).notebook.cast(), g::gtk_label_new(c"preview".as_ptr()),
                                    g::gtk_label_new(c"Preview".as_ptr()));
        (*app).num_workspaces = 1;
        let win = window(app_dialog_window_overlay_new((*app).viewer_box));
        g::gtk_window_set_default_size(win.cast(), 1000, 700);
        (*app).window = win.cast();
        let dir = tmp_dir("dsbm-XXXXXX").to_str().unwrap().to_owned();
        (*app).base_dir = glib::g_strdup(c"/".as_ptr());
        bookmarks_init(app);
        World { app, win, dir }
    };
    if with_tab {
        let d = cstr(&w.dir);
        let r = DeepSearchRequest {
            folder: d.as_ptr(),
            extensions: c"c, h".as_ptr(),
            min_size: c"1024".as_ptr(),
            max_size: null(),
            after: null(),
            before: null(),
            exclude: null(),
        };
        // SAFETY: the app; the request lives through the call
        unsafe {
            (*w.app).deep_search_request = (&r as *const DeepSearchRequest).cast();
            deep_search_request_run(w.app);
            (*w.app).deep_search_request = null();
        }
        spin(100);
        // SAFETY: the app
        assert!(!unsafe { (*w.app).deep_search_page }.is_null());
    }
    w
}

fn world_free(w: World) {
    // SAFETY: the app
    unsafe { deep_search_tab_close(w.app) };
    spin(100);
    // SAFETY: the world's window
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(50);
    // SAFETY: the app
    unsafe {
        bookmarks_free(w.app);
        glib::g_free((*w.app).base_dir.cast());
    }
    let _ = std::fs::remove_dir(&w.dir);
}

/// How the next dialog is answered, and what it showed
struct Answer {
    win: W,
    name: Option<&'static str>, // typed, None: kept
    toggle: bool,               // the check toggled
    response: c_int,
    initial: Option<String>, // the name proposed
    hint_before: Option<String>,
    hint_after: Option<String>,
    message: Option<String>, // a message dialog's text
    check_active: bool,
    check_sensitive: bool,
    seen: i32,
}

fn answer(win: W, name: Option<&'static str>, toggle: bool, response: c_int) -> Answer {
    Answer { win, name, toggle, response, initial: None, hint_before: None, hint_after: None, message: None,
             check_active: false, check_sensitive: false, seen: 0 }
}

fn hint_of(dialog: W) -> Option<String> {
    // SAFETY: the dialog's widgets
    unsafe {
        let check = find_type(dialog, g::gtk_check_button_get_type());
        let hint = if check.is_null() { null_mut() } else { g::gtk_widget_get_next_sibling(check) };
        if hint.is_null() {
            None
        } else {
            borrowed(g::gtk_label_get_text(hint.cast())).map(str::to_owned)
        }
    }
}

/// The last label of the dialog (the message)
fn last_label(root: W, text: &mut Option<String>) {
    // SAFETY: a live widget and its children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(root);
        while !c.is_null() {
            if is_a(c.cast(), g::gtk_label_get_type()) && g::gtk_widget_get_ancestor(c, g::gtk_button_get_type()).is_null() {
                *text = borrowed(g::gtk_label_get_text(c.cast())).map(str::to_owned);
            }
            last_label(c, text);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

unsafe extern "C" fn answer_dialog(data: *mut c_void) -> glib::gboolean {
    let a = &mut *(data as *mut Answer);
    let dialog = find_type(g::gtk_window_get_child(a.win.cast()), app_dialog_get_type());
    if dialog.is_null() {
        return glib::GTRUE; // G_SOURCE_CONTINUE
    }
    a.seen += 1;
    let entry = find_type(dialog, g::gtk_entry_get_type());
    let check = find_type(dialog, g::gtk_check_button_get_type());
    if !entry.is_null() {
        a.initial = borrowed(g::gtk_editable_get_text(entry.cast())).map(str::to_owned);
        a.hint_before = hint_of(dialog);
        a.check_active = g::gtk_check_button_get_active(check.cast()) != 0;
        a.check_sensitive = g::gtk_widget_get_sensitive(check) != 0;
        if let Some(name) = a.name {
            let n = cstr(name);
            g::gtk_editable_set_text(entry.cast(), n.as_ptr());
        }
        if a.toggle {
            g::gtk_check_button_set_active(check.cast(), (!a.check_active) as c_int);
        }
        a.hint_after = hint_of(dialog);
    } else {
        let mut text = None;
        last_label(dialog, &mut text);
        a.message = text;
    }
    if a.response == 0 && !entry.is_null() {
        // Enter in the name
        gobject::g_signal_emit_by_name(find_type(entry, g::gtk_text_get_type()).cast(), c"activate".as_ptr());
        return glib::GFALSE;
    }
    app_dialog_response(dialog.cast(), a.response);
    glib::GFALSE
}

/// The next dialog answered as a says (a outlives the source)
fn answer_next(a: &mut Answer) -> c_uint {
    // SAFETY: a lives until the source is removed or done
    unsafe { glib::g_timeout_add(10, Some(answer_dialog), (a as *mut Answer).cast()) }
}


fn bookmarks_xml() -> String {
    // SAFETY: a new string
    let config = unsafe { owned(app_config_dir()) }.unwrap();
    std::fs::read_to_string(PathBuf::from(config).join("bookmarks.xml")).unwrap_or_default()
}

/// The id of the last lookinfiles-search:// target in bookmarks.xml
fn last_id() -> Option<String> {
    let xml = bookmarks_xml();
    let p = xml.rfind("lookinfiles-search://")?;
    let start = p + "lookinfiles-search://".len();
    Some(xml[start..(start + 16).min(xml.len())].to_owned())
}

fn notice(app: *mut AppData) -> Option<String> {
    // SAFETY: the app
    unsafe { borrowed(app_notice_get(app, null_mut(), null_mut())).map(str::to_owned) }
}

fn store_path(id: &str) -> String {
    let i = cstr(id);
    // SAFETY: a C string; a new string
    unsafe { owned(deep_search_store_path(i.as_ptr())) }.unwrap()
}

fn store_load(path: &str) -> *mut SavedDeepSearch {
    let p = cstr(path);
    // SAFETY: a C string
    unsafe { deep_search_store_load(p.as_ptr()) }
}

fn save() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    let mut a = answer(w.win, Some("  My search  "), false, 0); // Enter
    answer_next(&mut a);
    // SAFETY: the app
    unsafe { deep_search_bookmark_save(w.app) };
    assert_eq!(a.seen, 1);
    assert!(!a.check_active);
    assert!(a.check_sensitive);
    // The hint names the folder searched
    let hint = a.hint_before.clone().unwrap();
    assert!(hint.contains("Searches "));
    assert!(!hint.contains("current folder"));
    assert!(hint.contains(&w.dir));
    assert_eq!(notice(w.app).as_deref(), Some("Saved search “My search” to bookmarks"));
    let xml = bookmarks_xml();
    assert!(xml.contains("My search"));
    assert!(!xml.contains("  My search"));
    let id = last_id().unwrap();
    let path = store_path(&id);
    let s = store_load(&path);
    assert!(!s.is_null());
    // SAFETY: a loaded search, freed here
    unsafe {
        assert_eq!(borrowed((*s).folder), Some(w.dir.as_str()));
        assert_eq!((*s).use_current_folder, 0);
        assert_eq!(borrowed((*s).extensions), Some("c, h"));
        assert_eq!(borrowed((*s).min_size), Some("1024"));
        saved_deep_search_free(s);
    }
    let _ = std::fs::remove_file(&path);
    world_free(w);
}

fn current_folder() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    // The check toggled: the explorer's folder, the name left empty: the default one
    let mut a = answer(w.win, Some("   "), true, APP_RESPONSE_OK);
    answer_next(&mut a);
    // SAFETY: the app
    unsafe { deep_search_bookmark_save(w.app) };
    assert_eq!(a.seen, 1);
    assert!(a.hint_after.as_deref().unwrap().contains("current folder"));
    assert_ne!(a.hint_before, a.hint_after);
    // SAFETY: a zeroed SavedDeepSearch filled and cleared here
    let def = unsafe {
        let mut cur: SavedDeepSearch = std::mem::zeroed();
        assert!(deep_search_tab_read_saved(w.app, &mut cur) != 0);
        let def = owned(saved_deep_search_default_name(&cur)).unwrap();
        saved_deep_search_clear(&mut cur);
        def
    };
    assert_eq!(a.initial.as_deref(), Some(def.as_str()));
    assert_eq!(notice(w.app), Some(format!("Saved search “{def}” to bookmarks")));
    let id = last_id().unwrap();
    let path = store_path(&id);
    let s = store_load(&path);
    assert!(!s.is_null());
    // SAFETY: a loaded search, freed here
    unsafe {
        assert!((*s).use_current_folder != 0);
        assert!((*s).folder.is_null());
        saved_deep_search_free(s);
    }
    // Opened: the search runs in the tab, the target taken
    // SAFETY: the app
    unsafe { deep_search_tab_close(w.app) };
    spin(50);
    let idc = cstr(&id);
    // SAFETY: the app; a C string
    unsafe {
        (*w.app).deep_search_open_target = deep_search_target_make(idc.as_ptr());
        deep_search_bookmark_open(w.app);
    }
    spin(100);
    // SAFETY: the app; a zeroed SavedDeepSearch filled and cleared here
    unsafe {
        assert!((*w.app).deep_search_open_target.is_null());
        assert!(!(*w.app).deep_search_page.is_null());
        let mut back: SavedDeepSearch = std::mem::zeroed();
        assert!(deep_search_tab_read_saved(w.app, &mut back) != 0);
        assert_eq!(borrowed(back.extensions), Some("c, h"));
        assert_eq!(borrowed(back.min_size), Some("1024"));
        saved_deep_search_clear(&mut back);
    }
    let _ = std::fs::remove_file(&path);
    world_free(w);
}

fn cancel() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    let before = bookmarks_xml();
    let mut a = answer(w.win, Some("Never"), false, APP_RESPONSE_CANCEL);
    answer_next(&mut a);
    // SAFETY: the app
    unsafe { deep_search_bookmark_save(w.app) };
    assert_eq!(a.seen, 1);
    assert_eq!(before, bookmarks_xml());
    assert_eq!(notice(w.app), None);
    world_free(w);
}

fn no_dialog() {
    if no_display() {
        return;
    }
    let w = world_new(false);
    // No Deep Search tab
    let mut a = answer(w.win, None, false, APP_RESPONSE_OK);
    let id = answer_next(&mut a);
    // SAFETY: the app
    unsafe { deep_search_bookmark_save(w.app) };
    spin(50);
    assert_eq!(a.seen, 0);
    // SAFETY: our source, still there
    unsafe { glib::g_source_remove(id) };
    world_free(w);
    // No bookmarks
    let w = world_new(true);
    // SAFETY: the app
    unsafe { bookmarks_free(w.app) };
    a.win = w.win;
    let id = answer_next(&mut a);
    // SAFETY: the app
    unsafe { deep_search_bookmark_save(w.app) };
    spin(50);
    assert_eq!(a.seen, 0);
    // SAFETY: our source, still there
    unsafe { glib::g_source_remove(id) };
    world_free(w);
}

fn open_missing() {
    if no_display() {
        return;
    }
    let w = world_new(false);
    // SAFETY: NULL is accepted
    unsafe { deep_search_bookmark_open(null_mut()) };
    let mut a = answer(w.win, None, false, APP_RESPONSE_OK);
    answer_next(&mut a);
    // SAFETY: the app
    unsafe {
        (*w.app).deep_search_open_target = glib::g_strdup(c"lookinfiles-search://0123456789abcdef".as_ptr());
        deep_search_bookmark_open(w.app);
    }
    assert_eq!(a.seen, 1);
    assert_eq!(a.message.as_deref(), Some("Could not open this saved search."));
    // SAFETY: the app
    unsafe {
        assert!((*w.app).deep_search_open_target.is_null());
        assert!((*w.app).deep_search_page.is_null());
    }
    world_free(w);
}
