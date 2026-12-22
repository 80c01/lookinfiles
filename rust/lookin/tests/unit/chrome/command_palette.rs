//! command_palette: not shown without an application, a window, or over
//! another dialog; the commands listed (without a tab only those that need
//! none; with one, all, their keys in Notepad mode only for the tab's
//! commands), the query (the order, the characters matched highlighted),
//! the keys of the entry (move, clamp, Ctrl+N / P / J / K, Escape; Ctrl+Q
//! not swallowed), a command run (Enter, Run, a row: Quit, Stop Task's
//! notice, Themes opening the Appearance page), the last run first next
//! time, a command of a closed tab not run. The dialogs and the commands
//! are the real ones (the editor tab is a fake one). Needs a display:
//! skipped without one.

use lookin::core::app_types::Tab;
use lookin::core::app_types::App;
use lookin::core::app_types::app_static;
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::chrome::command_palette::command_palette_show;
use lookin::chrome::preferences::preferences_show;
use lookin::core::app_events::{app_events_subscribe, app_notice_get, APP_EVENT_QUIT};
use lookin::core::app_types::{AppData, EditorMode};
use lookin::core::settings_store::Settings;
use lookin::editor::editor_defs::{EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM};
use lookin::widgets::dialog::*;
use crate::support::dialog::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "command_palette",
    display: true,
    cases: &[("not_shown", not_shown), ("listed", listed_case), ("query", query_case), ("keys", keys), ("run", run)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// AppResponse (dialog.h)
use lookin::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_CLOSE};

thread_local! {
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static WIN: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    static TAB: RefCell<Option<Tab>> = const { RefCell::new(None) };
    static PREFS_SECTION: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The query the entry last reported
    static REPORTED: RefCell<Option<String>> = const { RefCell::new(None) };
    static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("palette-XXXXXX");
    setenv("HOME", root.to_str().unwrap());
    setenv("XDG_CONFIG_HOME", root.to_str().unwrap());
    setenv("XDG_DATA_HOME", root.to_str().unwrap());
    ROOT.with(|r| *r.borrow_mut() = Some(root));
}

fn fini() {
    if let Some(root) = ROOT.with(|r| r.borrow_mut().take()) {
        let _ = std::process::Command::new("rm").arg("-rf").arg(root).status();
    }
}

fn app() -> *mut AppData {
    APP.get()
}

fn win() -> *mut GtkWidget {
    WIN.get()
}

fn events() -> String {
    EVENTS.with(|e| e.borrow().clone())
}

fn prefs_section() -> Option<String> {
    PREFS_SECTION.with(|s| s.borrow().clone())
}

fn find_nth(w: *mut GtkWidget, t: glib::ffi::GType, n: &mut i32) -> *mut GtkWidget {
    // SAFETY: a live widget and its children
    unsafe {
        if gobject::g_type_check_instance_is_a(w.cast(), t) != 0 {
            let hit = *n == 0;
            *n -= 1;
            if hit {
                return w;
            }
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = find_nth(c, t, n);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn nth(w: *mut GtkWidget, t: glib::ffi::GType, mut n: i32) -> *mut GtkWidget {
    find_nth(w, t, &mut n)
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

fn on_quit(_a: App) {
    EVENTS.with(|e| e.borrow_mut().push_str("[quit]"));
}

/// The palette shown on the window, or NULL
fn palette() -> *mut GtkWidget {
    // SAFETY: the window and its widgets
    unsafe {
        let r = g::gtk_window_get_child(win().cast());
        let mut found = null_mut();
        let mut i = 0;
        loop {
            let d = nth(r, app_dialog_get_type(), i);
            if d.is_null() {
                break;
            }
            if g::gtk_widget_get_visible(d) != 0 && !nth(d, g::gtk_search_entry_get_type(), 0).is_null() {
                found = d;
            }
            i += 1;
        }
        found
    }
}

/// A Preferences dialog: its section noted, cancelled
unsafe extern "C" fn drive(_data: gffi::gpointer) -> gffi::gboolean {
    // SAFETY: the window and its widgets
    unsafe {
        let r = g::gtk_window_get_child(win().cast());
        let mut i = 0;
        loop {
            let d = nth(r, app_dialog_get_type(), i);
            if d.is_null() {
                break;
            }
            i += 1;
            let stack = nth(d, g::gtk_stack_get_type(), 0);
            if g::gtk_widget_get_visible(d) == 0 || stack.is_null() {
                continue;
            }
            let name = borrowed(g::gtk_stack_get_visible_child_name(stack.cast())).map(str::to_owned);
            PREFS_SECTION.with(|s| *s.borrow_mut() = name);
            app_dialog_response(d.cast(), APP_RESPONSE_CANCEL);
            break;
        }
    }
    gffi::G_SOURCE_CONTINUE
}

fn entry() -> *mut GtkWidget {
    // SAFETY: GTK types
    nth(palette(), unsafe { g::gtk_search_entry_get_type() }, 0)
}

fn list() -> *mut GtkWidget {
    // SAFETY: GTK types
    nth(palette(), unsafe { g::gtk_list_view_get_type() }, 0)
}

fn selection() -> *mut g::GtkSingleSelection {
    // SAFETY: the palette's list view
    unsafe { g::gtk_list_view_get_model(list().cast()).cast() }
}

fn n_listed() -> c_uint {
    // SAFETY: the list's model
    unsafe { gio::g_list_model_get_n_items(selection().cast()) }
}

fn selected() -> c_uint {
    // SAFETY: the list's model
    unsafe { g::gtk_single_selection_get_selected(selection()) }
}

fn listed(pos: c_uint) -> String {
    // SAFETY: an item of the list's model, kept by the model
    unsafe {
        let o = gio::g_list_model_get_item(selection().cast(), pos);
        let s = borrowed(g::gtk_string_object_get_string(o.cast())).unwrap().to_owned();
        gobject::g_object_unref(o.cast());
        s
    }
}

unsafe extern "C" fn on_changed(e: *mut g::GtkSearchEntry, _data: gffi::gpointer) {
    // SAFETY: the entry
    let t = unsafe { borrowed(g::gtk_editable_get_text(e.cast())) }.map(str::to_owned);
    REPORTED.with(|r| *r.borrow_mut() = t);
}

fn entry_text() -> Option<String> {
    // SAFETY: the palette's entry
    unsafe { borrowed(g::gtk_editable_get_text(entry().cast())) }.map(str::to_owned)
}

/// q typed, once the entry reports it (after its search delay; replacing
/// the text reports the empty text at once on the way)
fn query(q: &str) {
    assert_ne!(entry_text().as_deref(), Some(q));
    REPORTED.with(|r| *r.borrow_mut() = None);
    let c = cstr(q);
    // SAFETY: the entry; a handler of search-changed's signature,
    // disconnected here
    unsafe {
        let handler: unsafe extern "C" fn(*mut g::GtkSearchEntry, gffi::gpointer) = on_changed;
        let id = gobject::g_signal_connect_data(
            entry().cast(),
            c"search-changed".as_ptr(),
            Some(std::mem::transmute::<unsafe extern "C" fn(*mut g::GtkSearchEntry, gffi::gpointer), unsafe extern "C" fn()>(handler)),
            null_mut(),
            None,
            0,
        );
        g::gtk_editable_set_text(entry().cast(), c.as_ptr());
        let end = Instant::now() + Duration::from_secs(5);
        while REPORTED.with(|r| r.borrow().as_deref() != Some(q)) && Instant::now() < end {
            if gffi::g_main_context_iteration(null_mut(), 0) == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        gobject::g_signal_handler_disconnect(entry().cast(), id);
    }
    assert_eq!(REPORTED.with(|r| r.borrow().clone()).as_deref(), Some(q));
}

fn key(keyval: c_int, state: c_uint) -> bool {
    let mut handled: gffi::gboolean = 0;
    // SAFETY: the entry's controllers (kept by it); key-pressed (guint,
    // guint, GdkModifierType) returns a gboolean
    unsafe {
        let ctl = g::gtk_widget_observe_controllers(entry());
        // The count read again each time: Escape destroys the entry
        let mut i = 0;
        while i < gio::g_list_model_get_n_items(ctl) {
            let c = gio::g_list_model_get_item(ctl, i);
            i += 1;
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0
                && g::gtk_event_controller_get_propagation_phase(c.cast()) == g::GTK_PHASE_CAPTURE
            {
                gobject::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, state, &mut handled as *mut gffi::gboolean);
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(ctl.cast());
    }
    handled != 0
}

/// The markup and the keys of the row drawn for the command listed first
/// (the list view's rows are recycled: found by their text)
fn first_row() -> (String, String) {
    let want = listed(0);
    let mut markup = None;
    let mut keys = None;
    // SAFETY: the list's rows and their labels
    unsafe {
        let mut row = g::gtk_widget_get_first_child(list());
        while !row.is_null() {
            let bx = g::gtk_widget_get_first_child(row);
            if !bx.is_null() && g::gtk_widget_get_visible(row) != 0 {
                let label = g::gtk_widget_get_first_child(bx);
                if gobject::g_type_check_instance_is_a(label.cast(), g::gtk_label_get_type()) != 0
                    && borrowed(g::gtk_label_get_text(label.cast())) == Some(want.as_str())
                {
                    markup = borrowed(g::gtk_label_get_label(label.cast())).map(str::to_owned);
                    keys = borrowed(g::gtk_label_get_text(g::gtk_widget_get_last_child(bx).cast())).map(str::to_owned);
                }
            }
            row = g::gtk_widget_get_next_sibling(row);
        }
    }
    assert!(markup.is_some());
    (markup.unwrap(), keys.unwrap())
}

fn setup() {
    if !app().is_null() {
        return;
    }
    EVENTS.with(|e| e.borrow_mut().clear());
    // SAFETY: a zeroed AppData and EditorTab (as g_new0 and a static),
    // kept to the end; GTK initialized
    unsafe {
        let app = crate::support::app::app_new();
        (*app).num_workspaces.set(1);
        (*app).settings.set(Settings::default());
        let tab = crate::support::editor::tab_new(std::ptr::null_mut(), None);
        (*tab).view.set_ptr(g::gtk_text_view_new());
        (*tab).name.set(lookin::glib::take(gffi::g_strdup(c"tab.txt".as_ptr())).as_deref());
        TAB.set(Some(tab.clone()));
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_box_append(bx.cast(), (*tab).view.ptr());
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 820, 610);
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(bx));
        g::gtk_window_present(win.cast());
        (*app).window.set_ptr(win.cast());
        WIN.set(win);
        APP.set(app);
        app_events_subscribe(app_static(app), APP_EVENT_QUIT, Some(on_quit));
        gffi::g_timeout_add(10, Some(drive), null_mut());
    }
}

fn set_tab(present: bool, mode: EditorMode) {
    let tab = TAB.with_borrow(Clone::clone).expect("the suite's tab");
    // SAFETY: the suite's AppData and tab
    unsafe {
        (*app()).editors.borrow_mut().clear();
        (*app()).editors.borrow_mut().clear();
        if present {
            crate::support::editor::list_push(&(*app()).editors, &tab);
        }
        let held = present.then(|| tab.clone());
        (*app()).set_last_focused(held.as_ref());
        (*tab).mode.set(mode);
    }
}

fn close_palette() {
    if !palette().is_null() {
        // SAFETY: a live dialog
        unsafe { app_dialog_response(palette().cast(), APP_RESPONSE_CANCEL) };
    }
    spin(20);
    assert!(palette().is_null());
}

fn show() {
    command_palette_show(app_static(app()));
}

fn not_shown() {
    if no_display() {
        return;
    }
    setup();
    // SAFETY: NULL, a zeroed AppData, the suite's AppData; the dialog
    // destroyed here
    unsafe {
        let bare = crate::support::app::app_new();
        command_palette_show(app_static(bare));
        assert!(palette().is_null());
        let other = app_dialog_new_empty(c"Other".as_ptr(), (*app()).window.ptr());
        app_dialog_add_button(other.cast(), c"_Close".as_ptr(), APP_RESPONSE_CLOSE);
        app_dialog_present(other.cast());
        show();
        assert!(palette().is_null());
        app_dialog_destroy(other.cast());
    }
}

fn placeholder() -> Option<String> {
    // SAFETY: the palette's entry
    unsafe { borrowed(g::gtk_search_entry_get_placeholder_text(entry().cast())) }.map(str::to_owned)
}

fn listed_case() {
    if no_display() {
        return;
    }
    setup();
    // No tab: the commands that need none, in the table's order
    set_tab(false, EDITOR_MODE_NOTEPAD);
    show();
    assert!(!palette().is_null());
    assert_eq!(placeholder().as_deref(), Some("Type part of a command"));
    assert_eq!(n_listed(), 12);
    assert_eq!(listed(0), "Stop Debugging");
    assert_eq!(listed(11), "Quit");
    assert_eq!(selected(), 0);
    let (markup, keys) = first_row();
    assert_eq!(markup, "Stop Debugging");
    assert_eq!(keys, "Shift+F5");
    close_palette();
    // A tab in Notepad mode: all of them, with their keys
    set_tab(true, EDITOR_MODE_NOTEPAD);
    show();
    assert_eq!(n_listed(), 55);
    assert_eq!(listed(0), "Format Document");
    let (_markup, keys) = first_row();
    assert_eq!(keys, "Shift+Alt+F");
    close_palette();
    // In Vim mode the tab's commands have keys of their own
    set_tab(true, EDITOR_MODE_VIM);
    show();
    let (_markup, keys) = first_row();
    assert_eq!(keys, "");
    query("quit");
    let (_markup, keys) = first_row();
    assert_eq!(keys, "Ctrl+Q");
    close_palette();
}

fn query_case() {
    if no_display() {
        return;
    }
    setup();
    set_tab(true, EDITOR_MODE_NOTEPAD);
    show();
    query("fold all");
    assert!(n_listed() >= 2);
    assert_eq!(listed(0), "Fold All");
    assert_eq!(listed(1), "Unfold All");
    assert_eq!(selected(), 0);
    let (markup, _keys) = first_row();
    assert!(markup.contains("<b>F</b></span>"));
    assert!(markup.contains("<span foreground=\"#"));
    query("zzzz");
    assert_eq!(n_listed(), 0);
    // Nothing to move or run
    assert!(key(gdk::GDK_KEY_Down, 0));
    assert!(key(gdk::GDK_KEY_Return, 0));
    assert!(!palette().is_null());
    query("");
    assert_eq!(n_listed(), 55);
    close_palette();
}

fn keys() {
    if no_display() {
        return;
    }
    setup();
    set_tab(true, EDITOR_MODE_NOTEPAD);
    show();
    assert!(key(gdk::GDK_KEY_Down, 0));
    assert_eq!(selected(), 1);
    assert!(key(gdk::GDK_KEY_n, gdk::GDK_CONTROL_MASK));
    assert!(key(gdk::GDK_KEY_J, gdk::GDK_CONTROL_MASK));
    assert_eq!(selected(), 3);
    assert!(key(gdk::GDK_KEY_p, gdk::GDK_CONTROL_MASK));
    assert!(key(gdk::GDK_KEY_k, gdk::GDK_CONTROL_MASK));
    assert_eq!(selected(), 1);
    assert!(key(gdk::GDK_KEY_Page_Down, 0));
    assert_eq!(selected(), 11);
    assert!(key(gdk::GDK_KEY_Page_Up, 0));
    assert!(key(gdk::GDK_KEY_Up, 0));
    assert_eq!(selected(), 0);
    for _ in 0..7 {
        key(gdk::GDK_KEY_KP_Page_Down, 0);
    }
    assert_eq!(selected(), 54);
    // Letters go to the entry; Ctrl+Q is left to the window
    assert!(!key(gdk::GDK_KEY_a, 0));
    assert!(!key(gdk::GDK_KEY_q, gdk::GDK_CONTROL_MASK));
    assert!(key(gdk::GDK_KEY_Escape, 0));
    spin(20);
    assert!(palette().is_null());
}

fn respond_run() {
    // SAFETY: the palette shown
    unsafe { app_dialog_response(palette().cast(), 1) };
}

fn run() {
    if no_display() {
        return;
    }
    setup();
    set_tab(false, EDITOR_MODE_NOTEPAD);
    // Enter runs the selection
    show();
    query("quit");
    EVENTS.with(|e| e.borrow_mut().clear());
    assert!(key(gdk::GDK_KEY_Return, 0));
    assert_eq!(events(), "[quit]");
    assert!(palette().is_null());
    // Run: Stop Task, none running
    show();
    query("stop task");
    respond_run();
    assert!(palette().is_null());
    // SAFETY: the suite's AppData
    assert_eq!(unsafe { borrowed(app_notice_get(app_static(app()), null_mut(), null_mut())) }, Some("No task is running"));
    // The last run first, then the one before, then the table
    show();
    assert_eq!(listed(0), "Stop Task");
    assert_eq!(listed(1), "Quit");
    assert_eq!(listed(2), "Stop Debugging");
    close_palette();
    // A row activated: Themes, the Appearance page (another section shown last)
    // SAFETY: the suite's AppData, a C string
    unsafe { preferences_show(app_static(app()), c"clock".as_ptr()) };
    assert_eq!(prefs_section().as_deref(), Some("clock"));
    show();
    query("themes");
    // SAFETY: the palette's list view; activate takes a guint
    unsafe { gobject::g_signal_emit_by_name(list().cast(), c"activate".as_ptr(), 0 as c_uint) };
    assert_eq!(prefs_section().as_deref(), Some("appearance"));
    assert!(palette().is_null());
    // A command of a tab closed meanwhile: not run, not remembered
    set_tab(true, EDITOR_MODE_NOTEPAD);
    show();
    query("toggle word wrap");
    assert_eq!(listed(0), "Toggle Word Wrap");
    set_tab(false, EDITOR_MODE_NOTEPAD);
    respond_run();
    assert!(palette().is_null());
    set_tab(true, EDITOR_MODE_NOTEPAD);
    show();
    assert_eq!(listed(0), "Themes and Fonts…");
    close_palette();
    set_tab(false, EDITOR_MODE_NOTEPAD);
}
