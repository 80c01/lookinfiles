//! preferences: the editor mode of a settings value, the startup settings,
//! the SSH choice, and the dialog: its sections (the one asked, the last
//! one shown), the values shown from settings.ini and from the
//! application, Apply saving every field and applying what changed (the
//! global mode, the column line, the timer and the clock of a real top
//! bar), Cancel changing nothing, Use the current size, Edit lsp.ini
//! (created, opened through the editor's open hook). The Appearance page
//! and the dialogs are the real ones. Needs a display: skipped without one.

use crate::support::app::app_new;
use crate::support::display::no_display;
use crate::support::gui::{all, all_of, find, parent, sensitive, tooltip, visible};
use crate::support::{setenv, tmp_dir, unsetenv, Suite};
use gtk4::prelude::*;
use gtk4::{glib, Button, CheckButton, DropDown, Label, Orientation, SpinButton, Stack, TextView, Widget, Window};
use lookin::chrome::preferences::*;
use lookin::chrome::topbar::topbar_new;
use lookin::core::app_events::{app_events_subscribe, APP_EVENT_CHROME_CHANGED};
use lookin::core::app_types::App;
use lookin::core::countdown::TimerExpiry;
use lookin::core::settings_store::EditorKeys;
use lookin::core::settings_store::PanelRule;
use lookin::core::settings_store::PlaceRule;
use lookin::core::settings_store::SshChoice;
use lookin::core::settings_store::*;
use lookin::core::ssh_session::{ssh_session_transport, SSH_TRANSPORT_LIBSSH};
use lookin::editor::editor::editor_set_open_hook;
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM};
use lookin::search::search::search_init;
use lookin::widgets::dialog::{
    window_overlay_new, AppDialog, APP_RESPONSE_CANCEL, APP_RESPONSE_CLOSE, APP_RESPONSE_OK,
};
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::path::PathBuf;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "preferences",
    display: true,
    cases: &[("modes", modes), ("dialog", dialog), ("lsp", lsp)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

/// PREFERENCES_APPEARANCE (preferences.rs)
const PREFERENCES_APPEARANCE: &str = "appearance";

type Act = fn(&AppDialog);

thread_local! {
    static WORLD: RefCell<Option<(App, Window)>> = const { RefCell::new(None) };
    static CHROME: Cell<u32> = const { Cell::new(0) };
    static OPENED: RefCell<String> = const { RefCell::new(String::new()) };
    static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    /// What the next dialog run does: a function on the dialog, then a response
    static ACT: Cell<Option<Act>> = const { Cell::new(None) };
    /// The responses of the next dialogs, in turn
    static ANSWERS: RefCell<Vec<c_int>> = const { RefCell::new(Vec::new()) };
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
    ROOT.set(Some(root));
}

fn fini() {
    if let Some(root) = ROOT.take() {
        let _ = std::fs::remove_dir_all(root);
    }
}

fn world() -> (App, Window) {
    WORLD.with_borrow(Clone::clone).expect("the application")
}

fn shown_section() -> Option<String> {
    SHOWN_SECTION.with_borrow(Clone::clone)
}

/// The widget of d with this tooltip
fn by_tip<T: IsA<Widget>>(d: &AppDialog, tip: &str) -> T {
    all(d).into_iter().find(|w| tooltip(w).as_deref() == Some(tip)).and_downcast().expect(tip)
}

fn on_chrome(_a: App) {
    CHROME.set(CHROME.get() + 1);
}

fn open_hook(_a: App, name: Option<&[u8]>, full: &[u8], _dedicated: bool) -> bool {
    let name = String::from_utf8_lossy(name.unwrap());
    OPENED.with_borrow_mut(|o| o.push_str(&format!("[{name} {}]", String::from_utf8_lossy(full))));
    true
}

/// The dialog on top answered as asked, if any
fn drive() {
    let Some(d) = all_of::<AppDialog>(world().1).into_iter().rfind(|d| visible(d)) else { return };
    if ANSWERS.with_borrow(Vec::is_empty) {
        return;
    }
    let answer = ANSWERS.with_borrow_mut(|a| a.remove(0));
    SHOWN_SECTION.set(find::<Stack>(&d).and_then(|s| s.visible_child_name()).map(Into::into));
    if let Some(act) = ACT.take() {
        act(&d);
    }
    d.response(answer);
}

fn settings_text() -> String {
    std::fs::read_to_string(settings_store_path()).unwrap_or_default()
}

fn setup() {
    if WORLD.with_borrow(Option::is_some) {
        return;
    }
    let app = app_new();
    app.num_workspaces.set(1);
    search_init(app);
    app.settings.set(Settings::default());
    let text = TextView::new();
    app.text_view.set(Some(text.upcast_ref()));
    app.buffer.set(Some(&text.buffer()));
    let bx = gtk4::Box::new(Orientation::Vertical, 0);
    bx.append(&topbar_new(
        app,
        Label::new(Some("ws")).upcast_ref(),
        Button::new().upcast_ref(),
        Button::new().upcast_ref(),
    ));
    bx.append(&text);
    let win = Window::builder().default_width(820).default_height(610).build();
    win.set_child(Some(&window_overlay_new(Some(bx.upcast_ref()))));
    win.present();
    app.window.set(Some(&win));
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
    editor_set_open_hook(Some(open_hook));
    WORLD.set(Some((app, win)));
    glib::timeout_add_local(Duration::from_millis(10), || {
        drive();
        glib::ControlFlow::Continue
    });
}

fn modes() {
    assert_eq!(preferences_editor_mode(EditorKeys::Notepad), EDITOR_MODE_NOTEPAD);
    assert_eq!(preferences_editor_mode(EditorKeys::Vim), EDITOR_MODE_VIM);
    assert_eq!(preferences_editor_mode(EditorKeys::Emacs), EDITOR_MODE_EMACS);
    let mut s = Settings::default();
    s.width = 1234;
    s.minimap = false;
    let a = app_new();
    preferences_apply_startup(a, &s);
    assert_eq!(a.settings.get().width, 1234);
    preferences_apply_ssh(SshChoice::Openssh);
    assert_ne!(ssh_session_transport(), SSH_TRANSPORT_LIBSSH);
    preferences_apply_ssh(SshChoice::Auto);
}

// ---- the dialog ----------------------------------------------------------

fn show_section(d: &AppDialog, name: &str) {
    find::<Stack>(d).unwrap().set_visible_child_name(name);
}

fn go_window(d: &AppDialog) {
    show_section(d, "window");
    WIDTH_AT_CLICK.set(world().1.width());
}

fn set_fields(d: &AppDialog) {
    show_section(d, "clock");
    by_tip::<DropDown>(d, "Keys of new editor tabs, and of the explorer and preview (the global mode of the status bar; -e on the command line)").set_selected(1);
    by_tip::<CheckButton>(d, "Long lines continue on the next line instead of scrolling sideways").set_active(true);
    by_tip::<CheckButton>(d, "A line before this column in every editor tab, the tabs already open too, and in code previews (Vim: :set colorcolumn=81)").set_active(true);
    by_tip::<SpinButton>(d, "81: the line follows the 80th character").set_value(100.0);
    by_tip::<SpinButton>(d, "0: no timer. Applying a new duration restarts the timer").set_value(25.0);
    by_tip::<DropDown>(d, "Restart at once, stay at 0:00 or count on below 0:00 (-0:01, -0:02…)").set_selected(2);
    by_tip::<DropDown>(d, "How the top bar shows the time").set_selected(1);
    by_tip::<DropDown>(d, "Terminal panel with the Auto layout").set_selected(2);
    by_tip::<DropDown>(d, "Terminal below the preview and the editor panel, or on their right, with the Auto layout (as Ctrl+Shift+L does)").set_selected(1);
}

fn check_clock_sensitivity(d: &AppDialog) {
    let shown: CheckButton =
        by_tip(d, "When hidden, an icon opens the timers while none runs (if the timers are shown)");
    let format: DropDown = by_tip(d, "How the top bar shows the time");
    let timers: CheckButton = by_tip(d, "When off, the top bar shows no timer and a click on the clock does nothing");
    let timer: SpinButton = by_tip(d, "0: no timer. Applying a new duration restarts the timer");
    for on in [false, true] {
        shown.set_active(on);
        assert_eq!(sensitive(&format), on);
        timers.set_active(on);
        assert_eq!(sensitive(parent(&timer)), on);
    }
}

fn run2(section: Option<&str>, f: Option<Act>, response: c_int, then: c_int) {
    ACT.set(f);
    ANSWERS.set(if then != 0 { vec![response, then] } else { vec![response] });
    preferences_show(world().0, section);
}

fn run(section: Option<&str>, f: Option<Act>, response: c_int) {
    run2(section, f, response, 0);
}

fn load_settings() -> Settings {
    settings_store_load(&settings_store_path())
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
    CHROME.set(0);
    run(Some(PREFERENCES_APPEARANCE), Some(set_fields), APP_RESPONSE_OK);
    let app = world().0;
    assert_eq!(app.default_editor_mode.get(), EDITOR_MODE_VIM);
    assert_eq!(app.settings.get().color_column, 100);
    assert_eq!(app.settings.get().timer_minutes, 25);
    assert_eq!(app.settings.get().timer_expiry, TimerExpiry::CountOn);
    assert!(app.settings.get().clock_12h);
    assert!(app.settings.get().wrap);
    assert_eq!(app.settings.get().auto_terminal, PanelRule::Hide);
    assert_eq!(app.settings.get().auto_terminal_place, PlaceRule::Below);
    assert!(CHROME.get() > 0);
    let s = load_settings();
    assert_eq!(s.editor, EditorKeys::Vim);
    assert_eq!(s.color_column, 100);
    assert_eq!(s.timer_minutes, 25);
    assert!(s.clock_12h);
    // Shown again: the values saved
    run(None, None, APP_RESPONSE_CANCEL);
    assert_eq!(shown_section().as_deref(), Some("clock"));
    // Use the current size, then Apply
    run2(Some("window"), Some(go_window), 21, APP_RESPONSE_OK); // the loop runs the dialog again
    let s = load_settings();
    assert_eq!(s.width, WIDTH_AT_CLICK.get().max(SETTINGS_MIN_WIDTH));
}

fn lsp() {
    if no_display() {
        return;
    }
    setup();
    let dir = lookin::core::app_paths::app_config_path().to_str().unwrap().to_string();
    let lsp = PathBuf::from(dir).join("lsp.ini");
    assert!(!lsp.exists());
    OPENED.with_borrow_mut(String::clear);
    run(Some("code"), None, 20);
    assert!(lsp.exists());
    let want = format!("[lsp.ini {}]", lsp.display());
    assert_eq!(OPENED.with_borrow(Clone::clone), want);
    let text = std::fs::read_to_string(&lsp).unwrap_or_default();
    assert!(text.starts_with("# Language server commands"));
    // An open dialog: not shown again
    let (app, win) = world();
    let other = AppDialog::new(Some("Other"), Some(&win));
    other.add_button("_Close", APP_RESPONSE_CLOSE);
    other.present();
    SHOWN_SECTION.set(None);
    preferences_show(app, Some("code"));
    other.destroy();
}
