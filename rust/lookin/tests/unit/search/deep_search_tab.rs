//! Unit tests of deep_search_tab (rust/lookin/src/search/deep_search_tab.rs
//! and deep_search_tab_form.rs): the tab shown on a folder (put after the
//! tool pages, made current, the name field focused), a search run by Enter
//! in a field and its summary, the form's errors (no folder, a missing one,
//! a size, a date, the depth, a regular expression, the sizes in the wrong
//! order), the criteria read back and a saved search run, the options that
//! exclude each other and their Alt keys, the category emptying the
//! extensions and typing in them setting it back, Reset, the folder buttons
//! (parent, the explorer's folder shown only when it differs), closing it
//! (Ctrl+W when shown, the close button, a middle click on its tab) and the
//! workspaces (put aside, back, removed); a search stopped by Escape right
//! after its start. Needs a display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_CHROME_CHANGED};
use lookin::core::app_types::AppData;
use lookin::search::deep_search_store::{saved_deep_search_clear, saved_deep_search_init, SavedDeepSearch};
use lookin::search::deep_search_tab::*;
use std::cell::Cell;
use std::ffi::{c_int, c_uint, c_void};
use std::path::Path;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "deep_search_tab",
    display: true,
    cases: &[
        ("show_and_search", show_and_search),
        ("errors", errors),
        ("saved", saved),
        ("options", options),
        ("stop", stop),
        ("close_and_workspaces", close_and_workspaces),
    ],
    ..Suite::BASE
};

/// FILE_FAMILY_CODE of file_types.h
const FILE_FAMILY_CODE: c_int = 5;
/// DEEP_KIND_FILES of deep_query.h
const DEEP_KIND_FILES: c_int = 1;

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

fn write_file(dir: &str, rel: &str, text: &str) {
    let p = Path::new(dir).join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, text).unwrap();
}

fn world_new() -> World {
    setenv("LANGUAGE", "C");
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
    unsafe {
        let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        (*app).viewer_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        (*app).notebook = g::gtk_notebook_new();
        g::gtk_widget_set_vexpand((*app).notebook, 1);
        g::gtk_box_append((*app).viewer_box.cast(), (*app).notebook);
        let nb = (*app).notebook.cast();
        g::gtk_notebook_append_page(nb, g::gtk_label_new(c"preview".as_ptr()), g::gtk_label_new(c"Preview".as_ptr()));
        (*app).help_page = g::gtk_label_new(c"help".as_ptr());
        g::gtk_notebook_append_page(nb, (*app).help_page, g::gtk_label_new(c"Help".as_ptr()));
        g::gtk_notebook_append_page(nb, g::gtk_label_new(c"other".as_ptr()), g::gtk_label_new(c"Other".as_ptr()));
        (*app).num_workspaces = 2;
        let win = window((*app).viewer_box);
        g::gtk_window_set_default_size(win.cast(), 1000, 700);
        (*app).window = win.cast();
        let dir = tmp_dir("dstab-XXXXXX").to_str().unwrap().to_owned();
        write_file(&dir, "a.txt", "hello\n");
        write_file(&dir, "b.c", "int x;\n");
        write_file(&dir, "sub/c.txt", "hello world\n");
        write_file(&dir, ".hidden.txt", "hello\n");
        let d = cstr(&dir);
        (*app).base_dir = glib::g_strdup(d.as_ptr());
        World { app, win, dir }
    }
}

fn world_free(w: World) {
    // SAFETY: the app
    unsafe { deep_search_tab_close(w.app) };
    spin(100);
    // SAFETY: the world's window
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(50);
    std::fs::remove_dir_all(&w.dir).unwrap();
    // SAFETY: the app, no longer used
    unsafe {
        glib::g_free((*w.app).base_dir.cast());
        drop(Box::from_raw(w.app));
    }
}

fn is_a(w: *mut c_void, t: glib::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

/// The n-th widget of type t in w, depth first
fn nth_of(w: W, t: glib::GType, n: &mut i32) -> W {
    if is_a(w.cast(), t) {
        if *n == 0 {
            return w;
        }
        *n -= 1;
    }
    // SAFETY: a live widget and its children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = nth_of(c, t, n);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn nth(w: W, t: unsafe extern "C" fn() -> glib::GType, mut n: i32) -> W {
    // SAFETY: a GType getter
    nth_of(w, unsafe { t() }, &mut n)
}

// The fields in order: folder, name, extensions, content, sizes, dates,
// exclude, depth
const F_FOLDER: i32 = 0;
const F_NAME: i32 = 1;
const F_EXT: i32 = 2;
const F_CONTENT: i32 = 3;
const F_MIN: i32 = 4;
const F_MAX: i32 = 5;
const F_BEFORE: i32 = 7;
const F_DEPTH: i32 = 9;

fn page(w: &World) -> W {
    // SAFETY: the app
    unsafe { (*w.app).deep_search_page }
}

fn field(w: &World, f: i32) -> W {
    nth(page(w), g::gtk_entry_get_type, f)
}

fn set_field(w: &World, f: i32, text: &str) {
    let t = cstr(text);
    // SAFETY: a live entry
    unsafe { g::gtk_editable_set_text(field(w, f).cast(), t.as_ptr()) };
}

fn field_text(w: &World, f: i32) -> String {
    // SAFETY: a live entry
    unsafe { borrowed(g::gtk_editable_get_text(field(w, f).cast())).unwrap().to_owned() }
}

/// The widget whose tooltip is tip
fn by_tip(w: W, tip: &str) -> W {
    // SAFETY: a live widget and its children
    unsafe {
        let t = g::gtk_widget_get_tooltip_text(w);
        if borrowed(t) == Some(tip) {
            return w;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = by_tip(c, tip);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn click(w: &World, tip: &str) {
    let b = by_tip(page(w), tip);
    assert!(!b.is_null());
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(b.cast(), c"clicked".as_ptr()) };
}

/// The label with the CSS class css
fn by_class(w: W, css: &std::ffi::CStr) -> W {
    // SAFETY: a live widget and its children
    unsafe {
        if is_a(w.cast(), g::gtk_label_get_type()) && g::gtk_widget_has_css_class(w, css.as_ptr()) != 0 {
            return w;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = by_class(c, css);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn status(w: &World) -> String {
    // SAFETY: a live label
    unsafe { borrowed(g::gtk_label_get_text(by_class(page(w), c"ds-status").cast())).unwrap().to_owned() }
}

/// The error under the form, None when hidden
fn error_text(w: &World) -> Option<String> {
    let e = by_class(page(w), c"ds-error");
    // SAFETY: a live label
    unsafe {
        if g::gtk_widget_get_visible(e) != 0 {
            borrowed(g::gtk_label_get_text(e.cast())).map(str::to_owned)
        } else {
            None
        }
    }
}

fn visible(w: W) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn has_class(w: W, css: &std::ffi::CStr) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_has_css_class(w, css.as_ptr()) != 0 }
}

fn stop_button(w: &World) -> W {
    by_tip(page(w), "Stop the Search (Escape)")
}

/// The search's end (up to 10 s)
fn wait_end(w: &World) {
    let end = Instant::now() + Duration::from_secs(10);
    while visible(stop_button(w)) && Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    assert!(!visible(stop_button(w)));
    spin(20);
}

fn activate_name(w: &World) {
    // SAFETY: a live entry
    unsafe { gobject::g_signal_emit_by_name(field(w, F_NAME).cast(), c"activate".as_ptr()) };
}

/// Enter in the name field, then the search's end
fn search_and_wait(w: &World) {
    activate_name(w);
    wait_end(w);
}

fn page_key(w: &World, keyval: c_int, state: c_uint) -> bool {
    let mut keys: *mut gobject::GObject = null_mut();
    // SAFETY: the page; the list and items released here (the controller kept by the page)
    unsafe {
        let ctl = g::gtk_widget_observe_controllers(page(w));
        for i in 0..gio::g_list_model_get_n_items(ctl) {
            let c = gio::g_list_model_get_item(ctl, i);
            if is_a(c, g::gtk_event_controller_key_get_type()) {
                keys = c.cast();
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(ctl.cast());
    }
    assert!(!keys.is_null());
    let mut handled: glib::gboolean = 0;
    // SAFETY: the key controller
    unsafe {
        gobject::g_signal_emit_by_name(keys, c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, state, &mut handled)
    };
    handled != 0
}

fn option(w: &World, tip: &str) -> W {
    by_tip(page(w), tip)
}

fn active(b: W) -> bool {
    // SAFETY: a live toggle button
    unsafe { g::gtk_toggle_button_get_active(b.cast()) != 0 }
}

fn set_active(b: W, on: bool) {
    // SAFETY: a live toggle button
    unsafe { g::gtk_toggle_button_set_active(b.cast(), on as c_int) };
}

fn check(w: &World, n: i32) -> W {
    nth(page(w), g::gtk_check_button_get_type, n)
}

fn check_active(b: W) -> bool {
    // SAFETY: a live check button
    unsafe { g::gtk_check_button_get_active(b.cast()) != 0 }
}

fn drop_down_select(w: &World, n: i32, item: c_uint) {
    // SAFETY: a live drop down
    unsafe { g::gtk_drop_down_set_selected(nth(page(w), g::gtk_drop_down_get_type, n).cast(), item) };
}

fn has_focus(w: &World, target: W) -> bool {
    // SAFETY: the world's window
    unsafe {
        let f = g::gtk_window_get_focus(w.win.cast());
        !f.is_null() && (f == target || g::gtk_widget_is_ancestor(f, target) != 0)
    }
}

fn show(app: *mut AppData, path: Option<&str>) {
    let p = path.map(cstr);
    // SAFETY: NULL or the app; NULL or a C string
    unsafe { deep_search_tab_show(app, p.as_ref().map_or(std::ptr::null(), |p| p.as_ptr())) };
}

fn set_base_dir(app: *mut AppData, dir: &str) {
    let d = cstr(dir);
    // SAFETY: the app
    unsafe {
        glib::g_free((*app).base_dir.cast());
        (*app).base_dir = glib::g_strdup(d.as_ptr());
    }
}

const EXPLORER_FOLDER: &str = "Use the Explorer's Folder";

fn show_and_search() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the app
    unsafe { g::gtk_widget_set_visible((*app).viewer_box, 0) };
    show(null_mut(), Some(&w.dir));
    show(app, None);
    assert!(page(&w).is_null());
    show(app, Some(&w.dir));
    spin(50);
    assert!(!page(&w).is_null());
    // SAFETY: the app and its notebook
    unsafe {
        assert!(g::gtk_widget_get_visible((*app).viewer_box) != 0);
        let nb = (*app).notebook.cast();
        assert_eq!(g::gtk_notebook_page_num(nb, page(&w)), 2); // after the help page
        assert_eq!(g::gtk_notebook_get_current_page(nb), 2);
    }
    assert_eq!(field_text(&w, F_FOLDER), w.dir);
    assert!(has_focus(&w, field(&w, F_NAME)));
    assert_eq!(status(&w), "Fill in the criteria, then press Enter");
    assert!(check_active(check(&w, 1)));
    assert!(!page_key(&w, gdk::GDK_KEY_F5, gdk::GDK_CONTROL_MASK)); // with Ctrl: not ours
    assert_eq!(status(&w), "Fill in the criteria, then press Enter");
    // The folder is the explorer's: no button to put it back
    assert!(!visible(by_tip(page(&w), EXPLORER_FOLDER)));
    // Names with "txt" (not the hidden one)
    set_field(&w, F_NAME, "txt");
    search_and_wait(&w);
    assert!(status(&w).starts_with("2 found · 4 entries in 2 folders · "));
    let re = glib_regex_match(" · [0-9]+\\.[0-9] s$", &status(&w)); // under a minute
    assert!(re);
    assert!(visible(by_tip(page(&w), "Search (Enter / F5)")));
    // Hidden ones too, with a content: "read" counted
    // SAFETY: a live check button
    unsafe { g::gtk_check_button_set_active(check(&w, 0).cast(), 1) };
    set_field(&w, F_CONTENT, "hello");
    search_and_wait(&w);
    assert!(status(&w).starts_with("3 found · 5 entries in 2 folders · 24 bytes read · "));
    // F5 searches again; files only, depth 1
    drop_down_select(&w, 1, 1);
    set_field(&w, F_DEPTH, "1");
    set_field(&w, F_CONTENT, "");
    assert!(page_key(&w, gdk::GDK_KEY_F5, 0));
    let end = Instant::now() + Duration::from_secs(10);
    while visible(stop_button(&w)) && Instant::now() < end {
        iterate(false);
    }
    assert!(status(&w).starts_with("2 found · "));
    assert!(!page_key(&w, gdk::GDK_KEY_Escape, 0)); // nothing running
    // Showing it on another folder keeps the criteria
    let sub = format!("{}/sub", w.dir);
    show(app, Some(&sub));
    assert_eq!(field_text(&w, F_FOLDER), sub);
    assert_eq!(field_text(&w, F_NAME), "txt");
    // Not the explorer's folder any more: the button shows, and puts it back
    assert!(visible(by_tip(page(&w), EXPLORER_FOLDER)));
    click(&w, EXPLORER_FOLDER);
    assert_eq!(field_text(&w, F_FOLDER), w.dir);
    assert!(!visible(by_tip(page(&w), EXPLORER_FOLDER)));
    set_field(&w, F_FOLDER, &sub);
    click(&w, "Parent Folder");
    assert_eq!(field_text(&w, F_FOLDER), w.dir);
    // The explorer moved: the button shows after the sync
    set_base_dir(app, &sub);
    // SAFETY: the app
    unsafe { deep_search_tab_sync_folder(app) };
    assert!(visible(by_tip(page(&w), EXPLORER_FOLDER)));
    // No explorer folder: no button
    set_base_dir(app, "");
    // SAFETY: the app
    unsafe { deep_search_tab_sync_folder(app) };
    assert!(!visible(by_tip(page(&w), EXPLORER_FOLDER)));
    set_base_dir(app, &sub);
    // Opened again: the folder typed kept
    // SAFETY: the app
    assert!(unsafe { deep_search_tab_open(app) } == page(&w));
    assert_eq!(field_text(&w, F_FOLDER), w.dir);
    // Reset: the criteria back, the folder kept
    // SAFETY: a live widget
    unsafe { g::gtk_widget_grab_focus(field(&w, F_DEPTH)) };
    click(&w, "Reset the Criteria and the Results");
    assert!(has_focus(&w, field(&w, F_NAME)));
    assert_eq!(field_text(&w, F_NAME), "");
    assert_eq!(field_text(&w, F_DEPTH), "");
    assert_eq!(field_text(&w, F_FOLDER), w.dir);
    assert_eq!(status(&w), "Fill in the criteria, then press Enter");
    assert!(!check_active(check(&w, 0)));
    assert!(check_active(check(&w, 1)));
    world_free(w);
}

fn glib_regex_match(pattern: &str, text: &str) -> bool {
    let (p, t) = (cstr(pattern), cstr(text));
    // SAFETY: C strings
    unsafe { glib::g_regex_match_simple(p.as_ptr(), t.as_ptr(), 0, 0) != 0 }
}

fn assert_error(w: &World, f: i32, prefix: &str) {
    search_and_wait(w);
    let e = error_text(w);
    assert!(e.is_some());
    assert!(e.unwrap().starts_with(prefix));
    if f >= 0 {
        assert!(has_class(field(w, f), c"error"));
        assert!(has_focus(w, field(w, f))); // the field to fix
    }
}

fn read_saved(app: *mut AppData, s: &mut SavedDeepSearch) -> bool {
    // SAFETY: the app; a SavedDeepSearch to fill
    unsafe { deep_search_tab_read_saved(app, s) != 0 }
}

fn errors() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the app
    assert!(!unsafe { deep_search_tab_open(app) }.is_null());
    assert_eq!(field_text(&w, F_FOLDER), w.dir);
    set_field(&w, F_FOLDER, "  ");
    assert_error(&w, F_FOLDER, "Type the folder to search");
    set_field(&w, F_FOLDER, "/no/such/folder");
    assert_error(&w, F_FOLDER, "No such folder: /no/such/folder");
    set_field(&w, F_FOLDER, &w.dir);
    set_field(&w, F_MIN, "abc");
    assert_error(&w, F_MIN, "Not a size: abc (sizes look like");
    assert!(!has_class(field(&w, F_FOLDER), c"error")); // cleared
    set_field(&w, F_MIN, "10M");
    set_field(&w, F_MAX, "1k");
    assert_error(&w, -1, "The minimum size is over the maximum");
    set_field(&w, F_MAX, "");
    set_field(&w, F_BEFORE, "soon");
    assert_error(&w, F_BEFORE, "Not a date: soon (dates look like");
    set_field(&w, F_BEFORE, "");
    set_field(&w, F_MIN, "");
    set_field(&w, F_DEPTH, "0");
    assert_error(&w, F_DEPTH, "The depth is a number of levels");
    set_field(&w, F_DEPTH, " 2x");
    assert_error(&w, F_DEPTH, "The depth is a number of levels");
    set_field(&w, F_DEPTH, "10001");
    assert_error(&w, F_DEPTH, "The depth is a number of levels");
    set_field(&w, F_DEPTH, "10000");
    search_and_wait(&w);
    assert_eq!(error_text(&w), None);
    assert!(!has_class(field(&w, F_DEPTH), c"error")); // cleared
    set_field(&w, F_DEPTH, " 3 ");
    set_active(option(&w, "Regular Expression, PCRE Syntax (Alt+R)"), true);
    set_field(&w, F_CONTENT, "(");
    assert_error(&w, F_CONTENT, "Invalid regular expression: ");
    // SAFETY: zeroed, not filled on failure
    let mut s: SavedDeepSearch = unsafe { std::mem::zeroed() };
    assert!(!read_saved(app, &mut s)); // the error shown
    set_field(&w, F_CONTENT, "hel+o");
    search_and_wait(&w);
    assert_eq!(error_text(&w), None);
    assert!(status(&w).starts_with("2 found · "));
    world_free(w);
}

fn saved() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: zeroed, then initialized by saved_deep_search_init
    let mut s: SavedDeepSearch = unsafe { std::mem::zeroed() };
    assert!(!read_saved(app, &mut s)); // no tab
    // SAFETY: a SavedDeepSearch filled with GLib strings and cleared here
    unsafe {
        saved_deep_search_init(&mut s);
        s.use_current_folder = 1;
        s.name = glib::g_strdup(c"c".as_ptr());
        s.family = FILE_FAMILY_CODE;
        s.extensions = glib::g_strdup(c"txt".as_ptr()); // a category wins
        s.content_opts.regex = 1;
        s.content_opts.fuzzy = 1; // not with a regex
        s.kind = DEEP_KIND_FILES;
        s.depth = glib::g_strdup(c"4".as_ptr());
        s.exclude = glib::g_strdup(c"sub".as_ptr());
        s.one_filesystem = 0;
        deep_search_tab_run_saved(app, &s);
        saved_deep_search_clear(&mut s);
    }
    let end = Instant::now() + Duration::from_secs(10);
    while visible(stop_button(&w)) && Instant::now() < end {
        iterate(false);
    }
    assert_eq!(field_text(&w, F_FOLDER), w.dir);
    assert!(status(&w).starts_with("1 found · ")); // b.c
    assert!(has_class(field(&w, F_EXT), c"ds-off"));
    // SAFETY: zeroed, filled by the read
    let mut back: SavedDeepSearch = unsafe { std::mem::zeroed() };
    assert!(read_saved(app, &mut back));
    // SAFETY: the strings of the search read, cleared here
    unsafe {
        assert_eq!(borrowed(back.folder), Some(w.dir.as_str()));
        assert_eq!(back.use_current_folder, 0);
        assert_eq!(borrowed(back.name), Some("c"));
        assert_eq!(back.family, FILE_FAMILY_CODE);
        assert!(back.extensions.is_null());
        assert!(back.content_opts.regex != 0);
        assert_eq!(back.content_opts.fuzzy, 0);
        assert_eq!(back.kind, DEEP_KIND_FILES);
        assert_eq!(borrowed(back.depth), Some("4"));
        assert_eq!(borrowed(back.exclude), Some("sub"));
        assert!(back.content.is_null());
        assert_eq!(back.one_filesystem, 0);
        saved_deep_search_clear(&mut back);
    }
    // Typing extensions sets "Any category" back; spaces stripped
    set_field(&w, F_EXT, " txt ");
    assert!(!has_class(field(&w, F_EXT), c"ds-off"));
    set_field(&w, F_FOLDER, "");
    assert!(read_saved(app, &mut back));
    // SAFETY: as above
    unsafe {
        assert_eq!(back.family, -1);
        assert_eq!(borrowed(back.extensions), Some("txt"));
        assert!(back.folder.is_null());
        assert!(back.use_current_folder != 0);
        saved_deep_search_clear(&mut back);
    }
    // The explorer's folder asked: the folder saved left aside
    let sub = cstr(&format!("{}/sub", w.dir));
    // SAFETY: as above
    unsafe {
        saved_deep_search_init(&mut s);
        s.use_current_folder = 1;
        s.folder = glib::g_strdup(sub.as_ptr());
        deep_search_tab_run_saved(app, &s);
        saved_deep_search_clear(&mut s);
    }
    wait_end(&w);
    assert_eq!(field_text(&w, F_FOLDER), w.dir);
    // The category again empties them
    drop_down_select(&w, 0, 2);
    assert_eq!(field_text(&w, F_EXT), "");
    world_free(w);
}

fn options() {
    if no_display() {
        return;
    }
    let w = world_new();
    show(w.app, Some(&w.dir));
    let regex = option(&w, "Regular Expression, PCRE Syntax (Alt+R)");
    let fuzzy = option(&w, "Letters in Order, Not Next to Each Other: edvim Finds editor_vim (Alt+L)");
    let word = option(&w, "Whole Word (Alt+W)");
    let mc = option(&w, "Match Case (Alt+M)");
    assert!(page_key(&w, gdk::GDK_KEY_r, gdk::GDK_ALT_MASK));
    assert!(active(regex));
    assert!(page_key(&w, gdk::GDK_KEY_L, gdk::GDK_ALT_MASK)); // any case
    assert!(active(fuzzy));
    assert!(!active(regex));
    // SAFETY: a live widget
    assert!(unsafe { g::gtk_widget_get_sensitive(word) } == 0);
    assert!(page_key(&w, gdk::GDK_KEY_w, gdk::GDK_ALT_MASK)); // taken, nothing done
    assert!(!active(word));
    assert!(page_key(&w, gdk::GDK_KEY_m, gdk::GDK_ALT_MASK));
    assert!(active(mc));
    assert!(!page_key(&w, gdk::GDK_KEY_x, gdk::GDK_ALT_MASK));
    assert!(!page_key(&w, gdk::GDK_KEY_m, gdk::GDK_ALT_MASK | gdk::GDK_CONTROL_MASK));
    set_active(regex, true);
    assert!(!active(fuzzy));
    // SAFETY: a live widget
    assert!(unsafe { g::gtk_widget_get_sensitive(word) } != 0);
    world_free(w);
}

/// Stopped right after the start (thousands of entries to go): the
/// buttons while it runs, then the status says so
fn stop() {
    if no_display() {
        return;
    }
    let w = world_new();
    for i in 0..4000 {
        write_file(&w.dir, &format!("many/d{:02}/f{i:04}", i / 100), "");
    }
    show(w.app, Some(&w.dir));
    set_field(&w, F_NAME, "zzz");
    activate_name(&w);
    assert!(visible(stop_button(&w)));
    assert!(!visible(by_tip(page(&w), "Search (Enter / F5)")));
    assert_eq!(status(&w), "Searching…");
    assert!(visible(by_class(page(&w), c"ds-current")));
    assert!(page_key(&w, gdk::GDK_KEY_Escape, 0)); // running: stopped
    wait_end(&w);
    assert!(status(&w).ends_with(" · stopped before the end"));
    assert!(!visible(by_class(page(&w), c"ds-current")));
    world_free(w);
}

thread_local! {
    static CHROME: Cell<i32> = const { Cell::new(0) };
}

unsafe extern "C" fn on_chrome(_app: *mut AppData) {
    CHROME.set(CHROME.get() + 1);
}

fn close_and_workspaces() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the app
    unsafe { app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome)) };
    // SAFETY: the app
    let nb: *mut g::GtkNotebook = unsafe { (*app).notebook.cast() };
    show(app, Some(&w.dir));
    spin(30);
    // SAFETY: the app, its notebook and window throughout
    unsafe {
        // Ctrl+W: closed when shown
        g::gtk_notebook_set_current_page(nb, 0);
        g::gtk_window_set_focus(w.win.cast(), null_mut());
        assert_eq!(deep_search_tab_close_shown(app), 0);
        assert!(!page(&w).is_null());
        g::gtk_notebook_set_current_page(nb, g::gtk_notebook_page_num(nb, page(&w)));
        g::gtk_widget_set_visible((*app).viewer_box, 0); // current but not shown
        spin(30);
        assert_eq!(deep_search_tab_close_shown(app), 0);
        g::gtk_widget_set_visible((*app).viewer_box, 1);
        spin(30);
        CHROME.set(0);
        assert!(deep_search_tab_close_shown(app) != 0);
        assert!(page(&w).is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 3);
        assert_eq!(CHROME.get(), 1);
        assert_eq!(deep_search_tab_close_shown(app), 0);
    }
    // The close button
    show(app, Some(&w.dir));
    spin(30);
    click(&w, "Close Deep Search");
    assert!(page(&w).is_null());
    // A middle click on its tab
    show(app, Some(&w.dir));
    spin(30);
    // SAFETY: the tab label; the list and items released here
    unsafe {
        let label = g::gtk_notebook_get_tab_label(nb, page(&w));
        let ctl = g::gtk_widget_observe_controllers(label);
        for i in 0..gio::g_list_model_get_n_items(ctl) {
            let c = gio::g_list_model_get_item(ctl, i);
            if is_a(c, g::gtk_gesture_click_get_type())
                && g::gtk_gesture_single_get_button(c.cast()) == gdk::GDK_BUTTON_MIDDLE as c_uint
            {
                gobject::g_signal_emit_by_name(c.cast(), c"released".as_ptr(), 1 as c_int, 1.0f64, 1.0f64);
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(ctl.cast());
    }
    assert!(page(&w).is_null());
    // Workspaces: aside and back, the criteria kept
    show(app, Some(&w.dir));
    set_field(&w, F_NAME, "kept");
    let pg = page(&w);
    // SAFETY: the app, its workspaces and notebook throughout
    unsafe {
        let ws = move |k: usize| std::ptr::addr_of_mut!((*app).workspaces[k]);
        deep_search_tab_workspace_hidden(app, ws(0));
        assert!(page(&w).is_null());
        assert!((&(*app).workspaces)[0].deep_search_page == pg);
        assert_eq!(g::gtk_notebook_page_num(nb, pg), -1);
        deep_search_tab_workspace_shown(app, ws(0));
        assert!(page(&w) == pg);
        assert!((&(*app).workspaces)[0].deep_search_page.is_null());
        assert_eq!(g::gtk_notebook_page_num(nb, pg), 2);
        assert_eq!(field_text(&w, F_NAME), "kept");
        // Removed: the one shown goes, the one aside too
        (*app).current_ws = 1;
        deep_search_tab_workspace_removed(app, ws(0)); // not the one shown
        assert!(page(&w) == pg);
        deep_search_tab_workspace_removed(app, ws(1));
        assert!(page(&w).is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 3);
        assert!(!deep_search_tab_open(app).is_null());
        deep_search_tab_workspace_hidden(app, ws(0));
        deep_search_tab_workspace_removed(app, ws(0));
        assert!((&(*app).workspaces)[0].deep_search_page.is_null());
        deep_search_tab_workspace_hidden(null_mut(), null_mut());
        deep_search_tab_workspace_shown(app, ws(0)); // nothing aside
        assert!(page(&w).is_null());
        assert!(deep_search_tab_open(null_mut()).is_null());
        app_events_free(app);
    }
    world_free(w);
}
