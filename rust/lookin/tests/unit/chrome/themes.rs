//! themes: a theme applied (remembered or not, a missing one), the zoom
//! keys, themes_refresh(), the current theme's file edited (applied again,
//! renamed, broken: the error dialog), and the Appearance page: its rows
//! and summaries, the live preview of a selection, Edit / Delete only for
//! the user's themes, the sizes and families of the fonts, Save As, From
//! Image, Delete, Edit (the file opened once the page is freed), Cancel
//! bringing the look back. theme_store, palette, fonts and the dialogs are
//! the real ones; the files opened go through the editor's open hook.
//! Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, owned, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkListBox, GtkWidget};
use gtk4::gdk_pixbuf::ffi as pixbuf;
use lookin::chrome::themes::*;
use lookin::core::app_events::*;
use lookin::core::app_types::AppData;
use lookin::editor::editor::editor_set_open_hook;
use lookin::theme::fonts::{fonts_family, fonts_size};
use lookin::theme::palette::{palette_color, PAL_BG_VIEW};
use lookin::theme::theme_store::{theme_store_choice_path, theme_store_list, theme_store_user_dir};
use lookin::widgets::dialog::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "themes",
    display: true,
    cases: &[
        ("apply", apply),
        ("zoom", zoom),
        ("file_edited", file_edited),
        ("page", page_case),
        ("page_fonts", page_fonts),
        ("page_actions", page_actions),
    ],
    init: Some(init),
    fini: Some(fini),
};

/// APP_EVENT_GIT_STATUS_CHANGED, APP_EVENT_PREVIEW_STALE (app_events.h)
const APP_EVENT_GIT_STATUS_CHANGED: c_int = 7;
const APP_EVENT_PREVIEW_STALE: c_int = 6;
/// THEME_DEFAULT_NAME (theme_store.h)
const THEME_DEFAULT_NAME: &str = "Dark Modern";
/// FONT_UI, FONT_CODE, FONTS_MAX_SIZE (fonts.h)
const FONT_UI: c_int = 0;
const FONT_CODE: c_int = 1;
const FONTS_MAX_SIZE: c_int = 72;
/// THEMES_RESPONSE_* (themes.h)
const THEMES_RESPONSE_SAVE_AS: c_int = 1;
const THEMES_RESPONSE_EDIT: c_int = 2;
const THEMES_RESPONSE_DELETE: c_int = 3;
const THEMES_RESPONSE_FROM_IMAGE: c_int = 4;
/// APP_RESPONSE_* (dialog.h)
const APP_RESPONSE_OK: c_int = -5;
const APP_RESPONSE_CANCEL: c_int = -6;
const APP_RESPONSE_CLOSE: c_int = -7;

thread_local! {
    static ROOT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static UDIR: RefCell<String> = const { RefCell::new(String::new()) };
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static WIN: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    static OPENED: RefCell<String> = const { RefCell::new(String::new()) };
    static DIALOGS: RefCell<String> = const { RefCell::new(String::new()) };
    /// The answers of the next dialogs: false cancel; the text of the
    /// (last) entry
    static ANSWER_OK: Cell<bool> = const { Cell::new(false) };
    static ANSWER_TEXT: RefCell<Option<String>> = const { RefCell::new(None) };
    static ANSWER_PATH: RefCell<Option<String>> = const { RefCell::new(None) };
    static NEXT_TIME: Cell<libc::time_t> = const { Cell::new(1000000000) };
    static DIALOG: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static PAGE: Cell<*mut ThemesPage> = const { Cell::new(null_mut()) };
    static PW: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static RESPONSES: RefCell<String> = const { RefCell::new(String::new()) };
}

fn app() -> *mut AppData {
    APP.get()
}

fn udir() -> String {
    UDIR.with(|u| u.borrow().clone())
}

fn take(s: &'static std::thread::LocalKey<RefCell<String>>) -> String {
    s.with(|s| s.borrow().clone())
}

fn clear(s: &'static std::thread::LocalKey<RefCell<String>>) {
    s.with(|s| s.borrow_mut().clear());
}

fn push(s: &'static std::thread::LocalKey<RefCell<String>>, t: &str) {
    s.with(|s| s.borrow_mut().push_str(t));
}

fn is_a(w: *mut GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: a live instance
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

/// The n-th descendant of w of type t (depth first, w included)
fn find_nth(w: *mut GtkWidget, t: glib::ffi::GType, n: &mut i32) -> *mut GtkWidget {
    if is_a(w, t) {
        let hit = *n == 0;
        *n -= 1;
        if hit {
            return w;
        }
    }
    for c in children(w) {
        let f = find_nth(c, t, n);
        if !f.is_null() {
            return f;
        }
    }
    null_mut()
}

fn widget_dump_nth(w: *mut GtkWidget, t: glib::ffi::GType, mut n: i32) -> *mut GtkWidget {
    find_nth(w, t, &mut n)
}

fn widget_dump_count(w: *mut GtkWidget, t: glib::ffi::GType) -> i32 {
    let own = if is_a(w, t) { 1 } else { 0 };
    own + children(w).into_iter().map(|c| widget_dump_count(c, t)).sum::<i32>()
}

unsafe extern "C" fn on_git(_a: *mut AppData) {
    push(&EVENTS, "[git]");
}

unsafe extern "C" fn on_files(_a: *mut AppData) {
    push(&EVENTS, "[files]");
}

unsafe extern "C" fn on_stale(_a: *mut AppData) {
    push(&EVENTS, "[stale]");
}

unsafe extern "C" fn open_hook(_a: *mut AppData, name: *const c_char, full: *const c_char, _dedicated: gffi::gboolean) -> gffi::gboolean {
    // SAFETY: C strings of the call
    let (n, f) = unsafe { (borrowed(name).unwrap(), borrowed(full).unwrap()) };
    push(&OPENED, &format!("[{n} {f}]"));
    gffi::GTRUE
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

fn label_text(w: *mut GtkWidget) -> String {
    // SAFETY: a live label
    unsafe { borrowed(g::gtk_label_get_text(w.cast())) }.unwrap().to_owned()
}

fn top_dialog() -> *mut GtkWidget {
    let mut top = null_mut();
    // SAFETY: the suite's window; GTK types
    let r = unsafe { g::gtk_window_get_child(WIN.get().cast()) };
    let t = app_dialog_get_type();
    for i in 0..widget_dump_count(r, t) {
        let d = widget_dump_nth(r, t, i);
        // SAFETY: a live widget
        if unsafe { g::gtk_widget_get_visible(d) } != 0 {
            top = d;
        }
    }
    top
}

fn set_text(e: *mut GtkWidget, t: &str) {
    let c = cstr(t);
    // SAFETY: a live editable, a C string
    unsafe { g::gtk_editable_set_text(e.cast(), c.as_ptr()) };
}

/// A dialog shown: its first label noted, answered
unsafe extern "C" fn drive(_data: *mut c_void) -> gffi::gboolean {
    let d = top_dialog();
    if d.is_null() {
        return gffi::GTRUE;
    }
    // SAFETY: GTK types; the dialog's widgets
    unsafe {
        let lt = g::gtk_label_get_type();
        push(&DIALOGS, &format!("[{}|", label_text(widget_dump_nth(d, lt, 0))));
        let msg = widget_dump_nth(d, lt, 1);
        push(&DIALOGS, &format!("{}]", if msg.is_null() { String::new() } else { label_text(msg) }));
        let et = g::gtk_entry_get_type();
        let entries = widget_dump_count(d, et);
        let ok = ANSWER_OK.get();
        if let (true, 2, Some(p)) = (ok, entries, ANSWER_PATH.with(|a| a.borrow().clone())) {
            set_text(widget_dump_nth(d, et, 0), &p);
        }
        if let (true, true, Some(t)) = (ok, entries > 0, ANSWER_TEXT.with(|a| a.borrow().clone())) {
            set_text(widget_dump_nth(d, et, entries - 1), &t);
        }
        let resp = if app_dialog_get_widget_for_response(d.cast(), APP_RESPONSE_OK).is_null() {
            APP_RESPONSE_CLOSE
        } else if ok {
            APP_RESPONSE_OK
        } else {
            APP_RESPONSE_CANCEL
        };
        app_dialog_response(d.cast(), resp);
    }
    gffi::GTRUE
}

fn write_theme(file: &str, text: &str) {
    let p = Path::new(&udir()).join(file);
    let _ = std::fs::create_dir_all(udir());
    let _ = std::fs::write(&p, text);
    let next = NEXT_TIME.get();
    NEXT_TIME.set(next + 100);
    let t = libc::utimbuf { actime: next, modtime: next };
    let c = cstr(p.to_str().unwrap());
    // SAFETY: a C string, a utimbuf
    unsafe { libc::utime(c.as_ptr(), &t) };
}

fn choice_text() -> String {
    // SAFETY: the path owned
    let p = unsafe { owned(theme_store_choice_path()) }.unwrap();
    std::fs::read_to_string(p).unwrap_or_default()
}

fn setup() {
    if !app().is_null() {
        return;
    }
    clear(&EVENTS);
    clear(&OPENED);
    clear(&DIALOGS);
    // SAFETY: the path owned
    let u = unsafe { owned(theme_store_user_dir()) }.unwrap();
    UDIR.with(|d| *d.borrow_mut() = u);
    // SAFETY: a zeroed AppData (as g_new0) kept to the end, set up as the
    // C test does; drive has GSourceFunc's signature
    unsafe {
        let app = gffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        APP.set(app);
        (*app).num_workspaces = 1;
        (*app).text_view = g::gtk_text_view_new();
        (*app).buffer = g::gtk_text_view_get_buffer((*app).text_view.cast());
        let win = g::gtk_window_new();
        WIN.set(win);
        g::gtk_window_set_default_size(win.cast(), 700, 500);
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new((*app).text_view));
        g::gtk_window_present(win.cast());
        (*app).window = win.cast();
        app_events_subscribe(app, APP_EVENT_GIT_STATUS_CHANGED, Some(on_git));
        app_events_subscribe(app, APP_EVENT_FILES_CHANGED, Some(on_files));
        app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, Some(on_stale));
        editor_set_open_hook(Some(open_hook));
        gffi::g_timeout_add(10, Some(drive), null_mut());
    }
    write_theme("mine.ini", "[Theme]\nname=Mine\ndark=false\n[Colors]\nbg_view=#fafafa\naccent=#aa3300\n");
}

fn prefer_dark() -> bool {
    let mut dark: gffi::gboolean = 0;
    // SAFETY: the default settings; a gboolean property
    unsafe {
        gobject::g_object_get(
            g::gtk_settings_get_default().cast(),
            c"gtk-application-prefer-dark-theme".as_ptr(),
            &mut dark as *mut gffi::gboolean,
            null::<c_char>(),
        )
    };
    dark != 0
}

fn current_name() -> String {
    // SAFETY: the name kept by the module
    unsafe { borrowed(themes_current_name()) }.unwrap().to_owned()
}

fn bg_view() -> String {
    // SAFETY: the palette's colour
    unsafe { borrowed(palette_color(PAL_BG_VIEW as c_int)) }.unwrap().to_owned()
}

/// themes_apply(): its result; with_error: the error asked (and freed)
fn apply_theme(app: *mut AppData, name: &str, remember: bool, error: Option<&mut bool>) -> bool {
    let n = cstr(name);
    let mut err: *mut gffi::GError = null_mut();
    let want = error.is_some();
    // SAFETY: NULL or the AppData, a C string, NULL or an error slot
    let ok = unsafe { themes_apply(app, n.as_ptr(), remember as c_int, if want { (&mut err as *mut *mut gffi::GError).cast() } else { null_mut() }) } != 0;
    if let Some(e) = error {
        *e = !err.is_null();
        // SAFETY: NULL or an error owned
        unsafe { gffi::g_clear_error(&mut err) };
    }
    ok
}

fn apply() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    assert_eq!(current_name(), THEME_DEFAULT_NAME);
    clear(&EVENTS);
    let mut error = false;
    assert!(apply_theme(app, "Mine", false, Some(&mut error)));
    assert!(!error);
    assert_eq!(current_name(), "Mine");
    assert_eq!(bg_view(), "#fafafa");
    assert!(!prefer_dark());
    assert_eq!(take(&EVENTS), "[git][files][stale]");
    assert!(!choice_text().contains("Mine")); // not remembered
    assert!(apply_theme(app, "High Contrast Dark", true, None));
    assert!(prefer_dark());
    assert_eq!(bg_view(), "#000000");
    assert!(choice_text().contains("current=High Contrast Dark"));
    // Missing: FALSE, nothing changed
    clear(&EVENTS);
    assert!(!apply_theme(app, "Nowhere", true, Some(&mut error)));
    assert!(error);
    assert_eq!(current_name(), "High Contrast Dark");
    assert_eq!(take(&EVENTS), "");
    // No application: applied, no event
    assert!(apply_theme(null_mut(), "Dark Modern", true, None));
    assert_eq!(take(&EVENTS), "");
    // SAFETY: NULL, the AppData
    unsafe {
        themes_refresh(null_mut(), 1);
        themes_refresh(app, 1);
    }
    assert_eq!(take(&EVENTS), "[git][files][stale]");
}

fn zoom_by(d: c_int) {
    // SAFETY: the AppData
    unsafe { themes_zoom(app(), d) };
}

fn zoom() {
    if no_display() {
        return;
    }
    setup();
    apply_theme(app(), "Dark Modern", true, None);
    let ui = fonts_size(FONT_UI);
    let code = fonts_size(FONT_CODE);
    zoom_by(1);
    assert_eq!(fonts_size(FONT_UI), ui + 1);
    assert_eq!(fonts_size(FONT_CODE), code + 1);
    assert!(choice_text().contains(&format!("ui_size={}", ui + 1)));
    zoom_by(-1);
    zoom_by(-1);
    assert_eq!(fonts_size(FONT_UI), ui - 1);
    zoom_by(0);
    assert_eq!(fonts_size(FONT_UI), ui);
    assert_eq!(fonts_size(FONT_CODE), code);
    for _ in 0..80 {
        zoom_by(1);
    }
    assert_eq!(fonts_size(FONT_UI), FONTS_MAX_SIZE);
    zoom_by(0);
}

fn files_changed() {
    // SAFETY: the AppData
    unsafe { themes_on_files_changed(app()) };
}

fn file_edited() {
    if no_display() {
        return;
    }
    setup();
    apply_theme(app(), "Mine", true, None);
    clear(&EVENTS);
    files_changed(); // same time: nothing
    assert_eq!(take(&EVENTS), "");
    write_theme("mine.ini", "[Theme]\nname=Mine\ndark=false\n[Colors]\nbg_view=#eeeeee\n");
    files_changed();
    assert_eq!(bg_view(), "#eeeeee");
    assert_eq!(take(&EVENTS), "[git][files][stale]");
    // Renamed: the new name, remembered
    write_theme("mine.ini", "[Theme]\nname=Mine Two\ndark=false\n[Colors]\nbg_view=#dddddd\n");
    files_changed();
    assert_eq!(current_name(), "Mine Two");
    assert!(choice_text().contains("current=Mine Two"));
    // Broken: the error once the save is over
    write_theme("mine.ini", "[Theme]\nname=Mine Two\n[Colors]\nbg_view=bad\n");
    clear(&DIALOGS);
    files_changed();
    assert_eq!(take(&DIALOGS), "");
    let end = Instant::now() + Duration::from_secs(5); // from an idle: late under load
    while take(&DIALOGS).is_empty() && Instant::now() < end {
        spin(10);
    }
    spin(50); // the dialog answered
    let p = Path::new(&udir()).join("mine.ini");
    let d = take(&DIALOGS);
    assert!(d.starts_with("[Theme Not Applied|"));
    assert!(d.contains(p.to_str().unwrap()));
    assert!(d.contains("bg_view"));
    assert_eq!(bg_view(), "#dddddd");
    write_theme("mine.ini", "[Theme]\nname=Mine\ndark=false\n[Colors]\nbg_view=#fafafa\naccent=#aa3300\n");
    apply_theme(app(), "Dark Modern", true, None);
}

// ---- the page -------------------------------------------------------------

unsafe extern "C" fn on_response(_d: *mut c_void, r: c_int, _data: *mut c_void) {
    push(&RESPONSES, &format!("[{r}]"));
}

fn page() -> *mut ThemesPage {
    PAGE.get()
}

fn pw() -> *mut GtkWidget {
    PW.get()
}

fn page_open() {
    clear(&RESPONSES);
    // SAFETY: the AppData's window; on_response has response's signature
    // (AppDialog*, gint, gpointer); the page's widget put in the dialog
    unsafe {
        let dialog = app_dialog_new_empty(c"Preferences".as_ptr(), (*app()).window);
        app_dialog_add_button(dialog.cast(), c"_Cancel".as_ptr(), APP_RESPONSE_CANCEL);
        DIALOG.set(dialog);
        let f: unsafe extern "C" fn(*mut c_void, c_int, *mut c_void) = on_response;
        gobject::g_signal_connect_data(
            dialog.cast(),
            c"response".as_ptr(),
            Some(std::mem::transmute::<*const (), unsafe extern "C" fn()>(f as *const ())),
            null_mut(),
            None,
            0,
        );
        let page = themes_page_new(app(), dialog.cast());
        PAGE.set(page);
        let w = themes_page_widget(page);
        PW.set(w);
        g::gtk_box_append(app_dialog_get_content_area(dialog.cast()).cast(), w);
    }
}

fn page_close(keep: bool) {
    // SAFETY: the page and its dialog
    unsafe {
        themes_page_finish(page(), keep as c_int);
        app_dialog_destroy(DIALOG.get().cast());
        themes_page_free(page());
    }
    PAGE.set(null_mut());
}

fn list() -> *mut GtkListBox {
    // SAFETY: GTK types
    widget_dump_nth(pw(), unsafe { g::gtk_list_box_get_type() }, 0).cast()
}

fn row_at(i: c_int) -> *mut GtkWidget {
    // SAFETY: the page's list
    unsafe { g::gtk_list_box_get_row_at_index(list(), i) }.cast()
}

/// The row of the theme name
fn row_of(name: &str) -> *mut GtkWidget {
    let mut i = 0;
    loop {
        let r = row_at(i);
        if r.is_null() {
            return null_mut();
        }
        // SAFETY: GTK types
        let l = widget_dump_nth(r, unsafe { g::gtk_label_get_type() }, 0);
        if label_text(l) == name {
            return r;
        }
        i += 1;
    }
}

fn summary(name: &str) -> String {
    // SAFETY: GTK types
    label_text(widget_dump_nth(row_of(name), unsafe { g::gtk_label_get_type() }, 1))
}

fn button(label: &str) -> *mut GtkWidget {
    // SAFETY: GTK types
    let t = unsafe { g::gtk_button_get_type() };
    for i in 0..widget_dump_count(pw(), t) {
        let b = widget_dump_nth(pw(), t, i);
        // SAFETY: a live button
        if unsafe { borrowed(g::gtk_button_get_label(b.cast())) } == Some(label) {
            return b;
        }
    }
    null_mut()
}

fn family_entry(role: c_int) -> *mut GtkWidget {
    let mut seen = 0;
    // SAFETY: GTK types; live widgets
    unsafe {
        let (et, st) = (g::gtk_entry_get_type(), g::gtk_spin_button_get_type());
        for i in 0..widget_dump_count(pw(), et) {
            let e = widget_dump_nth(pw(), et, i);
            if is_a(e, st) || is_a(g::gtk_widget_get_parent(e), st) {
                continue;
            }
            let hit = seen == role;
            seen += 1;
            if hit {
                return e;
            }
        }
    }
    null_mut()
}

fn sensitive(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_sensitive(w) != 0 }
}

fn selected_row() -> *mut GtkWidget {
    // SAFETY: the page's list
    unsafe { g::gtk_list_box_get_selected_row(list()) }.cast()
}

fn select(r: *mut GtkWidget) {
    // SAFETY: the page's list, its row
    unsafe { g::gtk_list_box_select_row(list(), r.cast()) };
}

fn handle(response: c_int, close: &mut bool) -> bool {
    let mut c: gffi::gboolean = *close as gffi::gboolean;
    // SAFETY: the page, the slot written
    let r = unsafe { themes_page_handle(page(), response, &mut c) } != 0;
    *close = c != 0;
    r
}

fn page_case() {
    if no_display() {
        return;
    }
    setup();
    apply_theme(app(), "Dark Modern", true, None);
    page_open();
    // Every theme, the one in use selected and focused
    let u = cstr(&udir());
    // SAFETY: a C string; the array freed here
    let all_len = unsafe {
        let all = theme_store_list(u.as_ptr(), null_mut());
        let len = (*all).len;
        gffi::g_ptr_array_free(all.cast(), 1);
        len
    };
    let mut n = 0;
    while !row_at(n).is_null() {
        n += 1;
    }
    assert_eq!(n, all_len as c_int);
    assert_eq!(summary("Dark Modern"), "Dark · built-in · in use");
    assert_eq!(summary("Mine"), "Light · your theme, mine.ini");
    assert!(selected_row() == row_of("Dark Modern"));
    // SAFETY: the page
    assert!(unsafe { themes_page_focus(page()) } == row_of("Dark Modern"));
    assert!(!sensitive(button("_Edit")));
    assert!(!sensitive(button("_Delete")));
    assert_ne!(bg_view(), "#fafafa");
    // Live preview of a selection; Edit and Delete for a user's theme
    clear(&EVENTS);
    select(row_of("Mine"));
    assert_eq!(current_name(), "Mine");
    assert_eq!(bg_view(), "#fafafa");
    assert_eq!(take(&EVENTS), "[git][files][stale]");
    assert!(sensitive(button("_Edit")));
    assert!(sensitive(button("_Delete")));
    // Nothing selected: the focus on the list
    // SAFETY: the page's list; the page
    unsafe {
        g::gtk_list_box_unselect_all(list());
        assert!(themes_page_focus(page()) == list().cast());
    }
    // A row activated, a page button clicked: responses of the dialog
    // SAFETY: the list and its row (row-activated takes a GtkListBoxRow*);
    // a live button
    unsafe {
        gobject::g_signal_emit_by_name(list().cast(), c"row-activated".as_ptr(), row_of("Mine"));
        gobject::g_signal_emit_by_name(button("_Save As…").cast(), c"clicked".as_ptr());
    }
    assert_eq!(take(&RESPONSES), "[-5][1]");
    let mut close = true;
    assert!(!handle(99, &mut close));
    assert!(!close);
    // Cancel: the look before
    page_close(false);
    assert_eq!(current_name(), "Dark Modern");
    assert!(choice_text().contains("current=Dark Modern"));
}

fn spin_button(n: i32) -> *mut GtkWidget {
    // SAFETY: GTK types
    widget_dump_nth(pw(), unsafe { g::gtk_spin_button_get_type() }, n)
}

fn has_error(e: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_has_css_class(e, c"error".as_ptr()) != 0 }
}

fn page_fonts() {
    if no_display() {
        return;
    }
    setup();
    apply_theme(app(), "Dark Modern", true, None);
    let ui = fonts_size(FONT_UI);
    page_open();
    let size_ui = spin_button(0);
    // SAFETY: a spin button, an entry
    unsafe {
        assert_eq!(g::gtk_spin_button_get_value_as_int(size_ui.cast()), ui);
        assert_eq!(borrowed(g::gtk_entry_get_placeholder_text(family_entry(FONT_UI).cast())), borrowed(fonts_family(FONT_UI)));
        g::gtk_spin_button_set_value(size_ui.cast(), (ui + 4) as f64);
    }
    assert_eq!(fonts_size(FONT_UI), ui + 4);
    // A family: applied once the typing pauses, or at a button
    set_text(family_entry(FONT_CODE), "Bad;Font{");
    spin(700);
    assert!(has_error(family_entry(FONT_CODE)));
    set_text(family_entry(FONT_CODE), "Monospace");
    let mut close = false;
    handle(99, &mut close);
    assert!(!has_error(family_entry(FONT_CODE)));
    // SAFETY: the family kept by the module
    assert_eq!(unsafe { borrowed(fonts_family(FONT_CODE)) }, Some("Monospace"));
    // Kept: saved
    page_close(true);
    let t = choice_text();
    assert!(t.contains(&format!("ui_size={}", ui + 4)));
    assert!(t.contains("code=Monospace"));
    // Back to the theme's size: no override
    page_open();
    // SAFETY: a spin button
    unsafe { g::gtk_spin_button_set_value(spin_button(0).cast(), ui as f64) };
    set_text(family_entry(FONT_CODE), "");
    page_close(true);
    let t = choice_text();
    assert!(!t.contains("ui_size"));
    assert!(!t.contains("code="));
}

fn answer(ok: bool, text: Option<&str>, path: Option<&str>) {
    ANSWER_OK.set(ok);
    ANSWER_TEXT.with(|a| *a.borrow_mut() = text.map(str::to_owned));
    ANSWER_PATH.with(|a| *a.borrow_mut() = path.map(str::to_owned));
}

fn page_actions() {
    if no_display() {
        return;
    }
    setup();
    apply_theme(app(), "Dark Modern", true, None);
    page_open();
    let mut close = true;
    // Save As: a built-in name refused, a new one saved and selected
    answer(true, Some("Light Modern"), None);
    clear(&DIALOGS);
    assert!(handle(THEMES_RESPONSE_SAVE_AS, &mut close));
    assert!(!close);
    assert_eq!(
        take(&DIALOGS),
        "[Save Theme As|Save the current colours and fonts as a theme named:]\
         [Theme Not Saved|A built-in theme has this name: choose another one.]"
    );
    answer(true, Some("  Saved One "), None);
    clear(&DIALOGS);
    handle(THEMES_RESPONSE_SAVE_AS, &mut close);
    assert!(!row_of("Saved One").is_null());
    assert!(selected_row() == row_of("Saved One"));
    assert_eq!(current_name(), "Saved One");
    // Cancelled: nothing
    answer(false, Some("  Saved One "), None);
    handle(THEMES_RESPONSE_SAVE_AS, &mut close);
    // From Image: a file that is not one, then an image
    answer(true, Some("Pic"), Some("/nonexistent/x.png"));
    clear(&DIALOGS);
    handle(THEMES_RESPONSE_FROM_IMAGE, &mut close);
    assert!(take(&DIALOGS).contains("[Theme Not Created|/nonexistent/x.png cannot be read as an image"));
    let png = ROOT.with(|r| r.borrow().join("pic.png"));
    answer(true, Some("Pic"), Some(png.to_str().unwrap()));
    handle(THEMES_RESPONSE_FROM_IMAGE, &mut close);
    assert!(!row_of("Pic").is_null());
    assert_eq!(current_name(), "Pic");
    // Delete: asked, then the file gone and Dark Modern selected
    select(row_of("Saved One"));
    ANSWER_OK.set(false);
    handle(THEMES_RESPONSE_DELETE, &mut close);
    assert!(!row_of("Saved One").is_null());
    ANSWER_OK.set(true);
    clear(&DIALOGS);
    handle(THEMES_RESPONSE_DELETE, &mut close);
    assert!(take(&DIALOGS).starts_with("[Delete Theme|Delete the theme “Saved One” and its file "));
    assert!(row_of("Saved One").is_null());
    assert!(selected_row() == row_of("Dark Modern"));
    assert_eq!(current_name(), "Dark Modern");
    // A built-in theme: no Delete, no Edit
    clear(&DIALOGS);
    handle(THEMES_RESPONSE_DELETE, &mut close);
    handle(THEMES_RESPONSE_EDIT, &mut close);
    assert!(!close);
    assert_eq!(take(&DIALOGS), "");
    // Edit: closes, the file opened once the page is freed
    select(row_of("Mine"));
    handle(THEMES_RESPONSE_EDIT, &mut close);
    assert!(close);
    clear(&OPENED);
    page_close(true);
    assert_eq!(take(&OPENED), format!("[mine.ini {}/mine.ini]", udir()));
    assert_eq!(current_name(), "Mine");
    apply_theme(app(), "Dark Modern", true, None);
}

fn make_image() {
    let path = ROOT.with(|r| r.borrow().join("pic.png"));
    let p = cstr(path.to_str().unwrap());
    // SAFETY: a new pixbuf of 40x30 RGB, its pixels written within its
    // rows; saved, then released
    unsafe {
        let pb = pixbuf::gdk_pixbuf_new(pixbuf::GDK_COLORSPACE_RGB, 0, 8, 40, 30);
        let px = pixbuf::gdk_pixbuf_get_pixels(pb);
        let stride = pixbuf::gdk_pixbuf_get_rowstride(pb) as usize;
        for y in 0..30usize {
            for x in 0..40usize {
                let q = px.add(y * stride + x * 3);
                *q = (x * 6) as u8;
                *q.add(1) = if y < 15 { 30 } else { 200 };
                *q.add(2) = (120 + y * 3) as u8;
            }
        }
        pixbuf::gdk_pixbuf_save(pb, p.as_ptr(), c"png".as_ptr(), null_mut(), null::<c_char>());
        gobject::g_object_unref(pb.cast());
    }
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("themes-XXXXXX");
    let home = root.join(".home");
    setenv("HOME", home.to_str().unwrap());
    setenv("XDG_DATA_HOME", home.join(".data").to_str().unwrap());
    setenv("XDG_CONFIG_HOME", home.join(".config").to_str().unwrap());
    ROOT.with(|r| *r.borrow_mut() = root);
    make_image();
}

fn fini() {
    let root = ROOT.with(|r| r.borrow().clone());
    let _ = std::process::Command::new("rm").arg("-rf").arg(root).status();
}
