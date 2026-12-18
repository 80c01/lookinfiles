//! preferences: the editor mode of a settings value, the startup settings,
//! the SSH choice, and the dialog: its sections (the one asked, the last
//! one shown), the values shown from settings.ini and from the
//! application, Apply saving every field and applying what changed (the
//! global mode, the column line, the timer and the clock of a real top
//! bar), Cancel changing nothing, Use the current size, Edit lsp.ini
//! (created, opened through the editor's open hook). The Appearance page
//! and the dialogs are the real ones. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, owned, setenv, tmp_dir, unsetenv, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::chrome::preferences::*;
use lookin::chrome::topbar::topbar_new;
use lookin::core::app_events::{app_events_subscribe, APP_EVENT_CHROME_CHANGED};
use lookin::core::app_paths::app_config_dir;
use lookin::core::app_types::AppData;
use lookin::core::settings_store::{settings_defaults, settings_store_load, settings_store_path, Settings};
use lookin::core::ssh_session::ssh_session_transport;
use lookin::editor::editor::editor_set_open_hook;
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM};
use lookin::search::search::search_init;
use lookin::widgets::dialog::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void};
use std::mem::MaybeUninit;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "preferences",
    display: true,
    cases: &[("modes", modes), ("dialog", dialog), ("lsp", lsp)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// SettingsEditor, SettingsPanel, SettingsPlace, SettingsSsh, SettingsExpiry
// and SETTINGS_MIN_WIDTH (settings_store.h)
const SETTINGS_EDITOR_NOTEPAD: c_int = 0;
const SETTINGS_EDITOR_VIM: c_int = 1;
const SETTINGS_EDITOR_EMACS: c_int = 2;
const SETTINGS_MIN_WIDTH: c_int = 400;
const SETTINGS_PANEL_HIDE: c_int = 2;
const SETTINGS_PLACE_BELOW: c_int = 1;
const SETTINGS_SSH_AUTO: c_int = 0;
const SETTINGS_SSH_OPENSSH: c_int = 2;
const SETTINGS_EXPIRY_COUNT_ON: c_int = 2;
/// PREFERENCES_APPEARANCE (preferences.h)
const PREFERENCES_APPEARANCE: &str = "appearance";
/// SSH_TRANSPORT_LIBSSH (ssh_session.h)
const SSH_TRANSPORT_LIBSSH: c_int = 2;
// AppResponse (dialog.h)
const APP_RESPONSE_OK: c_int = -5;
const APP_RESPONSE_CANCEL: c_int = -6;
const APP_RESPONSE_CLOSE: c_int = -7;

type Act = fn(*mut GtkWidget);

thread_local! {
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static WIN: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    static OPENED: RefCell<String> = const { RefCell::new(String::new()) };
    static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    /// What the next dialog run does: a function on the dialog, then a response
    static ACT: Cell<Option<Act>> = const { Cell::new(None) };
    /// The responses of the next dialogs, in turn
    static ANSWERS: RefCell<Vec<c_int>> = const { RefCell::new(Vec::new()) };
    static NEXT_ANSWER: Cell<usize> = const { Cell::new(0) };
    static SHOWN_SECTION: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The window's width when Use the current size is clicked
    static WIDTH_AT_CLICK: Cell<c_int> = const { Cell::new(0) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("preferences-XXXXXX");
    let home = root.join(".home");
    setenv("HOME", home.to_str().unwrap());
    setenv("XDG_DATA_HOME", home.join(".data").to_str().unwrap());
    setenv("XDG_CONFIG_HOME", home.join(".config").to_str().unwrap());
    unsetenv("LOOKINFILES_SSH_LIBSSH");
    ROOT.with(|r| *r.borrow_mut() = Some(root));
}

fn fini() {
    if let Some(root) = ROOT.with(|r| r.borrow_mut().take()) {
        let _ = std::fs::remove_dir_all(root);
    }
}

fn app() -> *mut AppData {
    APP.with(|a| a.get())
}

fn win() -> *mut GtkWidget {
    WIN.with(|w| w.get())
}

fn shown_section() -> Option<String> {
    SHOWN_SECTION.with(|s| s.borrow().clone())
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

/// The widget of w with this tooltip
fn by_tip(w: *mut GtkWidget, tip: &str) -> *mut GtkWidget {
    // SAFETY: a live widget and its children
    unsafe {
        if borrowed(g::gtk_widget_get_tooltip_text(w)) == Some(tip) {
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

unsafe extern "C" fn on_chrome(_a: *mut AppData) {
    EVENTS.with(|e| e.borrow_mut().push_str("[chrome]"));
}

unsafe extern "C" fn open_hook(_a: *mut AppData, name: *const c_char, full: *const c_char, _dedicated: gffi::gboolean) -> gffi::gboolean {
    // SAFETY: C strings
    let (name, full) = unsafe { (borrowed(name).unwrap(), borrowed(full).unwrap()) };
    OPENED.with(|o| o.borrow_mut().push_str(&format!("[{name} {full}]")));
    gffi::GTRUE
}

fn top_dialog() -> *mut GtkWidget {
    let mut top = null_mut();
    // SAFETY: the test's window
    let r = unsafe { g::gtk_window_get_child(win().cast()) };
    let mut i = 0;
    loop {
        let d = nth(r, app_dialog_get_type(), i);
        if d.is_null() {
            break;
        }
        // SAFETY: a live dialog
        if unsafe { g::gtk_widget_get_visible(d) } != 0 {
            top = d;
        }
        i += 1;
    }
    top
}

unsafe extern "C" fn drive(_data: *mut c_void) -> gffi::gboolean {
    let d = top_dialog();
    let next = NEXT_ANSWER.with(|n| n.get());
    if d.is_null() || next >= ANSWERS.with(|a| a.borrow().len()) {
        return gffi::GTRUE;
    }
    // SAFETY: the dialog's stack, NULL or live
    let stack = nth(d, unsafe { g::gtk_stack_get_type() }, 0);
    let name = if stack.is_null() {
        None
    } else {
        // SAFETY: a live stack
        unsafe { borrowed(g::gtk_stack_get_visible_child_name(stack.cast())) }.map(str::to_owned)
    };
    SHOWN_SECTION.with(|s| *s.borrow_mut() = name);
    if let Some(act) = ACT.with(|a| a.get()) {
        act(d);
    }
    let r = ANSWERS.with(|a| a.borrow()[next]);
    NEXT_ANSWER.with(|n| n.set(next + 1));
    ACT.with(|a| a.set(None));
    // SAFETY: the dialog shown
    unsafe { app_dialog_response(d.cast(), r) };
    gffi::GTRUE
}

fn settings_text() -> String {
    // SAFETY: the path owned
    let p = unsafe { owned(settings_store_path()) }.unwrap();
    std::fs::read_to_string(p).unwrap_or_default()
}

fn setup() {
    if !app().is_null() {
        return;
    }
    EVENTS.with(|e| e.borrow_mut().clear());
    OPENED.with(|o| o.borrow_mut().clear());
    // SAFETY: a zeroed AppData (as g_new0), set up as the C test does; it
    // lives to the end of the suite
    unsafe {
        let app = gffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        APP.with(|a| a.set(app));
        (*app).num_workspaces = 1;
        search_init(app);
        settings_defaults(&mut (*app).settings);
        (*app).text_view = g::gtk_text_view_new();
        (*app).buffer = g::gtk_text_view_get_buffer((*app).text_view.cast());
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_box_append(bx.cast(), topbar_new(app, g::gtk_label_new(c"ws".as_ptr()), g::gtk_button_new(), g::gtk_button_new()));
        g::gtk_box_append(bx.cast(), (*app).text_view);
        let win = g::gtk_window_new();
        WIN.with(|w| w.set(win));
        g::gtk_window_set_default_size(win.cast(), 820, 610);
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(bx));
        g::gtk_window_present(win.cast());
        (*app).window = win.cast();
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
        editor_set_open_hook(Some(open_hook));
        gffi::g_timeout_add(10, Some(drive), null_mut());
    }
}

fn defaults() -> Settings {
    let mut s = MaybeUninit::<Settings>::zeroed();
    // SAFETY: settings_defaults() sets every field
    unsafe {
        settings_defaults(s.as_mut_ptr());
        s.assume_init()
    }
}

fn modes() {
    assert_eq!(preferences_editor_mode(SETTINGS_EDITOR_NOTEPAD), EDITOR_MODE_NOTEPAD);
    assert_eq!(preferences_editor_mode(SETTINGS_EDITOR_VIM), EDITOR_MODE_VIM);
    assert_eq!(preferences_editor_mode(SETTINGS_EDITOR_EMACS), EDITOR_MODE_EMACS);
    assert_eq!(preferences_editor_mode(9), EDITOR_MODE_NOTEPAD);
    let mut s = defaults();
    s.width = 1234;
    s.minimap = 0;
    // SAFETY: a zeroed AppData (as AppData a = {0}), freed here; the settings
    unsafe {
        let a = gffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        preferences_apply_startup(a, &s);
        assert_eq!((*a).settings.width, 1234);
        gffi::g_free(a.cast());
    }
    preferences_apply_ssh(SETTINGS_SSH_OPENSSH);
    assert_ne!(ssh_session_transport(null()), SSH_TRANSPORT_LIBSSH);
    preferences_apply_ssh(SETTINGS_SSH_AUTO);
}

// ---- the dialog ----------------------------------------------------------

fn show_section(d: *mut GtkWidget, name: &str) {
    let n = cstr(name);
    // SAFETY: the dialog's stack, a C string
    unsafe { g::gtk_stack_set_visible_child_name(nth(d, g::gtk_stack_get_type(), 0).cast(), n.as_ptr()) };
}

fn go_window(d: *mut GtkWidget) {
    show_section(d, "window");
    // SAFETY: the test's window
    WIDTH_AT_CLICK.with(|w| w.set(unsafe { g::gtk_widget_get_width(win()) }));
}

fn set_fields(d: *mut GtkWidget) {
    show_section(d, "clock");
    // SAFETY: the dialog's fields, found by their tooltips
    unsafe {
        g::gtk_drop_down_set_selected(
            by_tip(
                d,
                "Keys of new editor tabs, and of the explorer and preview (the global mode of the status bar; -e on the command line)",
            )
            .cast(),
            1,
        );
        g::gtk_check_button_set_active(by_tip(d, "Long lines continue on the next line instead of scrolling sideways").cast(), 1);
        let ruler = by_tip(
            d,
            "A line before this column in every editor tab, the tabs already open too, and in code previews (Vim: :set colorcolumn=81)",
        );
        g::gtk_check_button_set_active(ruler.cast(), 1);
        g::gtk_spin_button_set_value(by_tip(d, "81: the line follows the 80th character").cast(), 100.0);
        g::gtk_spin_button_set_value(by_tip(d, "0: no timer. Applying a new duration restarts the timer").cast(), 25.0);
        g::gtk_drop_down_set_selected(by_tip(d, "Restart at once, stay at 0:00 or count on below 0:00 (-0:01, -0:02…)").cast(), 2);
        g::gtk_drop_down_set_selected(by_tip(d, "How the top bar shows the time").cast(), 1);
        g::gtk_drop_down_set_selected(by_tip(d, "Terminal panel with the Auto layout").cast(), 2);
        g::gtk_drop_down_set_selected(
            by_tip(
                d,
                "Terminal below the preview and the editor panel, or on their right, with the Auto layout (as Ctrl+Shift+L does)",
            )
            .cast(),
            1,
        );
    }
}

fn check_clock_sensitivity(d: *mut GtkWidget) {
    let shown = by_tip(d, "When hidden, an icon opens the timers while none runs (if the timers are shown)");
    let format = by_tip(d, "How the top bar shows the time");
    let timers = by_tip(d, "When off, the top bar shows no timer and a click on the clock does nothing");
    let timer = by_tip(d, "0: no timer. Applying a new duration restarts the timer");
    // SAFETY: the dialog's fields
    unsafe {
        g::gtk_check_button_set_active(shown.cast(), 0);
        assert!(g::gtk_widget_get_sensitive(format) == 0);
        g::gtk_check_button_set_active(shown.cast(), 1);
        assert!(g::gtk_widget_get_sensitive(format) != 0);
        g::gtk_check_button_set_active(timers.cast(), 0);
        assert!(g::gtk_widget_get_sensitive(g::gtk_widget_get_parent(timer)) == 0);
        g::gtk_check_button_set_active(timers.cast(), 1);
        assert!(g::gtk_widget_get_sensitive(g::gtk_widget_get_parent(timer)) != 0);
    }
}

fn run2(section: Option<&str>, f: Option<Act>, response: c_int, then: c_int) {
    ACT.with(|a| a.set(f));
    ANSWERS.with(|a| *a.borrow_mut() = if then != 0 { vec![response, then] } else { vec![response] });
    NEXT_ANSWER.with(|n| n.set(0));
    let s = section.map(cstr);
    // SAFETY: the test's AppData, NULL or a C string
    unsafe { preferences_show(app(), s.as_ref().map_or(null(), |s| s.as_ptr())) };
}

fn run(section: Option<&str>, f: Option<Act>, response: c_int) {
    run2(section, f, response, 0);
}

fn load_settings() -> Settings {
    let mut s = defaults();
    // SAFETY: the path owned; the settings
    unsafe {
        let path = settings_store_path();
        settings_store_load(path, &mut s);
        gffi::g_free(path.cast());
    }
    s
}

fn dialog() {
    if no_display() {
        return;
    }
    setup();
    // Cancel: nothing saved; the section asked
    run(Some("clock"), Some(check_clock_sensitivity), APP_RESPONSE_CANCEL);
    assert_eq!(shown_section().as_deref(), Some("clock"));
    assert_eq!(settings_text(), "");
    // NULL: the last one shown
    run(None, None, APP_RESPONSE_CANCEL);
    assert_eq!(shown_section().as_deref(), Some("clock"));
    // Unknown: the first one
    run(Some("nowhere"), None, APP_RESPONSE_CANCEL);
    assert_eq!(shown_section().as_deref(), Some(PREFERENCES_APPEARANCE));
    // Apply: saved and applied
    EVENTS.with(|e| e.borrow_mut().clear());
    run(Some(PREFERENCES_APPEARANCE), Some(set_fields), APP_RESPONSE_OK);
    // SAFETY: the test's AppData
    unsafe {
        let app = app();
        assert_eq!((*app).default_editor_mode, EDITOR_MODE_VIM);
        assert_eq!((*app).settings.color_column, 100);
        assert_eq!((*app).settings.timer_minutes, 25);
        assert_eq!((*app).settings.timer_expiry, SETTINGS_EXPIRY_COUNT_ON);
        assert!((*app).settings.clock_12h != 0);
        assert!((*app).settings.wrap != 0);
        assert_eq!((*app).settings.auto_terminal, SETTINGS_PANEL_HIDE);
        assert_eq!((*app).settings.auto_terminal_place, SETTINGS_PLACE_BELOW);
    }
    assert!(EVENTS.with(|e| e.borrow().contains("[chrome]")));
    let s = load_settings();
    assert_eq!(s.editor, SETTINGS_EDITOR_VIM);
    assert_eq!(s.color_column, 100);
    assert_eq!(s.timer_minutes, 25);
    assert!(s.clock_12h != 0);
    // Shown again: the values saved
    run(None, None, APP_RESPONSE_CANCEL);
    assert_eq!(shown_section().as_deref(), Some("clock"));
    // Use the current size, then Apply
    run2(Some("window"), Some(go_window), 21, APP_RESPONSE_OK); // the loop runs the dialog again
    let s = load_settings();
    assert_eq!(s.width, WIDTH_AT_CLICK.with(|w| w.get()).max(SETTINGS_MIN_WIDTH));
}

fn lsp() {
    if no_display() {
        return;
    }
    setup();
    // SAFETY: the path owned
    let dir = unsafe { owned(app_config_dir()) }.unwrap();
    let lsp = PathBuf::from(dir).join("lsp.ini");
    assert!(!lsp.exists());
    OPENED.with(|o| o.borrow_mut().clear());
    run(Some("code"), None, 20);
    assert!(lsp.exists());
    let want = format!("[lsp.ini {}]", lsp.display());
    assert_eq!(OPENED.with(|o| o.borrow().clone()), want);
    let text = std::fs::read_to_string(&lsp).unwrap_or_default();
    assert!(text.starts_with("# Language server commands"));
    // An open dialog: not shown again
    // SAFETY: the test's AppData and window; the dialog destroyed here
    unsafe {
        let other = app_dialog_new_empty(c"Other".as_ptr(), (*app()).window);
        app_dialog_add_button(other.cast(), c"_Close".as_ptr(), APP_RESPONSE_CLOSE);
        app_dialog_present(other.cast());
        SHOWN_SECTION.with(|s| *s.borrow_mut() = None);
        preferences_show(app(), c"code".as_ptr());
        app_dialog_destroy(other.cast());
        preferences_show(null_mut(), null());
    }
}
