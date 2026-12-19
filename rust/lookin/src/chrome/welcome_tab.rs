//! The Welcome tab: first steps for new users (chrome/welcome_tab.rs).

use crate::core::app_events::{app_emit, app_layout_begin, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::gettext::{tr, tr_found, N_};
use crate::git::git_tab::git_tab_page;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::theme::icons::{icon_button, icon_button_content, icon_image, icon_label};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::add_button;
use crate::widgets::focus_route;
use gtk4 as gtk;
use gtk4::ffi::GtkWidget;
use gtk4::glib::{self, translate::from_glib_borrow, translate::IntoGlibPtr};
use gtk4::prelude::*;
use std::ffi::{c_int, CStr};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};

type Gboolean = glib::ffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const PAGE_KEY: &str = "lookin-welcome-tab";
use crate::core::app_paths::APP_NAME;

// EditorMode
use crate::core::app_types::{EDITOR_MODE_EMACS, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};

/// _() of a string marked with N_()
fn gettext_of(s: &CStr) -> String {
    tr_found(s.to_bytes()).as_deref().unwrap_or(s).to_string_lossy().into_owned()
}

// The keys the tab lists: Notepad, Vim, Emacs
const KEYS_NOTEPAD: usize = 0;
const KEYS_VIM: usize = 1;
const KEYS_EMACS: usize = 2;
const MODE_NAMES: [&str; 3] = ["Notepad", "Vim", "Emacs"];
const MODE_HINTS: [&CStr; 3] = [
    N_(c"The usual keys: arrows, Ctrl+C / Ctrl+V, Ctrl+F to search, Ctrl+S to save."),
    N_(c"Vim's keys: hjkl, gg / G, / to search, :w to save; the explorer moves with j / k."),
    N_(c"Emacs's keys: C-n / C-p, C-s to search, C-x C-s to save; the explorer moves with C-n / C-p."),
];

/// An essential shortcut: its keys in Notepad, Vim and Emacs (docs/keyboard.md)
struct WelcomeKey {
    keys: [&'static str; 3],
    action: &'static CStr, // N_()
}

const KEYS: [WelcomeKey; 11] = [
    WelcomeKey { keys: ["Down / Up", "j / k", "C-n / C-p"], action: N_(c"Move in the explorer") },
    WelcomeKey { keys: ["Enter", "Enter", "Enter"], action: N_(c"Open a folder or a file") },
    WelcomeKey { keys: ["Ctrl+P", "Ctrl+P", "C-x C-f"], action: N_(c"Go to a file of the project") },
    WelcomeKey { keys: ["Ctrl+Shift+F", "Ctrl+Shift+F", "Ctrl+Shift+F"], action: N_(c"Search in files") },
    WelcomeKey { keys: ["Alt+R", "Alt+R", "Alt+R"], action: N_(c"Recent folders and files") },
    WelcomeKey { keys: ["Alt+1 … Alt+8", "Alt+1 … Alt+8", "Alt+1 … Alt+8"], action: N_(c"Switch workspace") },
    WelcomeKey { keys: ["?", "?", "?"], action: N_(c"Every shortcut (cheat sheet)") },
    WelcomeKey { keys: ["F1", "F1", "F1"], action: N_(c"User guide") },
    WelcomeKey { keys: ["Ctrl+,", "Ctrl+,", "Ctrl+,"], action: N_(c"Preferences") },
    WelcomeKey { keys: ["Alt+T", "Alt+T", "Alt+T"], action: N_(c"Themes and fonts") },
    WelcomeKey { keys: ["Ctrl+Q", "Ctrl+Q", "Ctrl+Q"], action: N_(c"Quit") },
];

/// The state of the page (held by it)
struct WelcomeTab {
    app: *mut AppData,
    page: glib::WeakRef<gtk::Widget>, // the notebook page (app->welcome_page)
    label: gtk::Widget,                // tab label (kept while the page is detached)
    mode_pill: gtk::Button,            // picture of the top-bar mode pill
    keys_title: gtk::Label,
    mode_hint: gtk::Label, // what the keys of the global mode are
    keys: gtk::Grid,       // KEYS in the global mode
}

fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    theme_add_css_str(c".welcome { background-color: @bg_view; }\
.welcome .welcome-header { padding: 4px 10px; color: @fg; }\
.welcome .welcome-title { color: @fg_strong; font-size: @size_title; font-weight: bold; }\
.welcome .welcome-text { color: @fg_text; }\
.welcome .welcome-section { color: @fg_strong; font-weight: bold; margin-top: 14px; }\
.welcome .welcome-hint { color: @fg_subtle; font-size: @size_small; }\
.welcome .welcome-key { font-family: @font_code; font-size: @size_code; color: @fg_text;  background-color: @bg_block; border-radius: 4px; padding: 1px 6px; }");
}

// --- The application's raw widgets (AppData stays raw until step 6) ---

/// A widget of AppData, or None
fn widget_of(w: *mut GtkWidget) -> Option<gtk::Widget> {
    // SAFETY: NULL or a live widget of the application (maybe floating: borrowed,
    // then referenced)
    (!w.is_null()).then(|| (*unsafe { from_glib_borrow::<_, gtk::Widget>(w) }).clone())
}

fn notebook(app: *mut AppData) -> Option<gtk::Notebook> {
    // SAFETY: app is the application
    widget_of(unsafe { (*app).notebook }).and_downcast::<gtk::Notebook>()
}

fn welcome_page(app: *mut AppData) -> Option<gtk::Widget> {
    // SAFETY: app is the application
    widget_of(unsafe { (*app).welcome_page })
}

fn set_welcome_page(app: *mut AppData, page: Option<&gtk::Widget>) {
    // SAFETY: app is the application; the page is held by the notebook
    unsafe { (*app).welcome_page = page.map_or(null_mut(), |p| p.as_ptr()) };
}

fn emit(app: *mut AppData, event: c_int) {
    // SAFETY: app is the application
    unsafe { app_emit(app, event) };
}

fn tab_state(app: *mut AppData) -> Option<Rc<WelcomeTab>> {
    welcome_page(app).and_then(|p| rust_data::<_, WelcomeTab>(&p, PAGE_KEY))
}

/// The keys listed for the global mode (Org-mode: Emacs)
fn keys_index(mode: c_int) -> usize {
    match mode {
        EDITOR_MODE_VIM => KEYS_VIM,
        EDITOR_MODE_EMACS | EDITOR_MODE_ORGMODE => KEYS_EMACS,
        _ => KEYS_NOTEPAD,
    }
}

fn text_label(text: Option<&str>, css_class: &str) -> gtk::Label {
    let label = gtk::Label::new(text);
    label.set_wrap(true);
    label.set_xalign(0.0);
    label.add_css_class(css_class);
    label
}

/// A picture of a button of the window: the same widget and style, which
/// follows the theme, the icon set and the language, but takes no click
fn picture_of<W: IsA<gtk::Widget>>(button: W) -> W {
    button.set_can_target(false);
    button.set_focusable(false);
    button.set_halign(gtk::Align::Center);
    button.set_valign(gtk::Align::Start);
    button
}

/// A pill of the top bar: icon and label, no frame (as topbar.c draws them)
fn pill_picture(icon: &CStr, label: Option<&str>) -> gtk::Button {
    let btn = gtk::Button::new();
    match label {
        Some(l) => icon_button_content(&btn, icon, Some(&crate::glib::cstring(l.as_bytes()))),
        None => btn.set_child(Some(&icon_image(icon))),
    }
    btn.set_has_frame(false);
    btn.add_css_class("status-pill");
    picture_of(btn)
}

// --- The values ---

fn fill_keys(st: &WelcomeTab, mode: usize) {
    while let Some(child) = st.keys.first_child() {
        st.keys.remove(&child);
    }
    for (i, k) in KEYS.iter().enumerate() {
        let key = gtk::Label::new(Some(k.keys[mode]));
        key.add_css_class("welcome-key");
        key.set_halign(gtk::Align::Start);
        st.keys.attach(&key, 0, i as c_int, 1, 1);
        st.keys.attach(&text_label(Some(&gettext_of(k.action)), "welcome-text"), 1, i as c_int, 1, 1);
    }
}

/// The page shows the global mode of now (also when changed since)
fn sync_values(st: &WelcomeTab) {
    // SAFETY: the application outlives its pages
    let mode = keys_index(unsafe { (*st.app).default_editor_mode });
    icon_button_content(&st.mode_pill, c"input-keyboard", Some(&crate::glib::cstring(MODE_NAMES[mode].as_bytes())));
    let title = tr("Essential shortcuts (%s)").to_string_lossy().replacen("%s", MODE_NAMES[mode], 1);
    st.keys_title.set_text(&title);
    st.mode_hint.set_text(&gettext_of(MODE_HINTS[mode]));
    fill_keys(st, mode);
}

// --- The page ---

fn close_page(app: *mut AppData) {
    let (Some(closed), Some(nb)) = (welcome_page(app), notebook(app)) else { return };
    let focus_back = focus_route::return_target(app, &closed);
    let num = nb.page_num(&closed);
    set_welcome_page(app, None);
    if num.is_some() {
        nb.remove_page(num);
    }
    focus_route::return_focus(app, focus_back, &closed);
    emit(app, APP_EVENT_CHROME_CHANGED);
}

/// Put the page in the notebook, right after the Git tab
fn insert_page(app: *mut AppData, st: &WelcomeTab) {
    let (Some(nb), Some(page)) = (notebook(app), st.page.upgrade()) else { return };
    // SAFETY: app is the application
    let git_page = widget_of(unsafe { git_tab_page(app) });
    let after = match git_page {
        Some(g) => nb.page_num(&g).map_or(-1, |n| n as i32),
        None => 0,
    };
    nb.insert_page(&page, Some(&st.label), Some((after + 1) as u32));
    set_welcome_page(app, Some(&page));
    emit(app, APP_EVENT_CHROME_CHANGED);
}

/// Take the page out of the notebook with its tab (held by the value)
fn detach_page(app: *mut AppData) -> Option<gtk::Widget> {
    let page = welcome_page(app)?;
    let nb = notebook(app)?;
    if let Some(root) = page.root() {
        if root.focus().is_some_and(|f| f.is_ancestor(&page)) {
            root.set_focus(None::<&gtk::Widget>);
        }
    }
    let n = nb.page_num(&page);
    set_welcome_page(app, None);
    if n.is_some() {
        nb.remove_page(n);
    }
    emit(app, APP_EVENT_CHROME_CHANGED);
    Some(page)
}

fn section(body: &gtk::Box, title: Option<&str>) -> gtk::Label {
    let label = text_label(title, "welcome-section");
    body.append(&label);
    label
}

/// A grid of how-to rows: a picture of what to click, then what it does
fn howto_grid(body: &gtk::Box) -> gtk::Grid {
    let grid = gtk::Grid::new();
    grid.set_row_spacing(10);
    grid.set_column_spacing(12);
    grid.set_margin_top(4);
    body.append(&grid);
    grid
}

fn howto_row(grid: &gtk::Grid, row: c_int, picture: &impl IsA<gtk::Widget>, text: &str) {
    grid.attach(picture, 0, row, 1, 1);
    let label = text_label(Some(text), "welcome-text");
    label.set_valign(gtk::Align::Center);
    label.set_hexpand(true);
    grid.attach(&label, 1, row, 1, 1);
}

/// The body; returns the mode pill, the title and hint of the keys, their grid
fn build_body(body: &gtk::Box) -> (gtk::Button, gtk::Label, gtk::Label, gtk::Grid) {
    let title = tr("Welcome to %s").to_string_lossy().replacen("%s", &APP_NAME.to_string_lossy(), 1);
    body.append(&text_label(Some(&title), "welcome-title"));
    body.append(&text_label(
        Some(&tr("The explorer is on the left, the preview of the selected file on the right, with editor tabs and terminals beside it. The buttons pictured below are in the top bar, at the right, and at the end of the tab bars.").to_string_lossy()),
        "welcome-text",
    ));

    section(body, Some(&tr("Make it yours").to_string_lossy()));
    let grid = howto_grid(body);
    let mode_pill = pill_picture(c"input-keyboard", Some(MODE_NAMES[KEYS_NOTEPAD]));
    howto_row(
        &grid,
        0,
        &mode_pill,
        &tr("Editor keys: click the mode in the top bar and choose Notepad, Vim or Emacs. Preferences → Editor → Mode keeps the choice for the next launches.").to_string_lossy(),
    );
    howto_row(
        &grid,
        1,
        &pill_picture(c"applications-system", None),
        &tr("Preferences (Ctrl+,): the gear of the top bar. Themes and fonts are in Appearance (Alt+T opens it there), the window size and this tab at startup in Window.").to_string_lossy(),
    );

    let keys_title = section(body, Some(""));
    let mode_hint = text_label(None, "welcome-hint");
    body.append(&mode_hint);
    let keys = gtk::Grid::new();
    keys.set_row_spacing(4);
    keys.set_column_spacing(12);
    keys.set_margin_top(4);
    body.append(&keys);

    section(body, Some(&tr("Next steps").to_string_lossy()));
    let grid = howto_grid(body);
    howto_row(
        &grid,
        0,
        &pill_picture(c"dialog-question", Some(&tr("Help").to_string_lossy())),
        &tr("The user guide (F1): Help, at the right of the top bar. A right click on it lists every shortcut (?).").to_string_lossy(),
    );
    howto_row(
        &grid,
        1,
        &picture_of(add_button::new(None)),
        &tr("New tabs: the + at the end of a tab bar opens a terminal, an editor or Diagnostics (the optional libraries this computer has: terminal, syntax highlighting, PDF pages...).").to_string_lossy(),
    );

    let last = text_label(
        Some(&tr("To show this tab at every startup: Preferences → Window → Show the Welcome tab at startup.").to_string_lossy()),
        "welcome-hint",
    );
    last.set_margin_top(14);
    body.append(&last);
    (mode_pill, keys_title, mode_hint, keys)
}

fn ensure_page(app: *mut AppData) -> Option<Rc<WelcomeTab>> {
    let st = tab_state(app);
    if st.is_some() {
        return st;
    }
    notebook(app)?;
    ensure_css();

    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.add_css_class("welcome");
    page.set_hexpand(true);
    page.set_vexpand(true);

    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bar.add_css_class("welcome-header");
    let welcome = tr("Welcome");
    let name = icon_label(c"go-home", Some(&welcome));
    name.set_hexpand(true);
    name.set_halign(gtk::Align::Start);
    bar.append(&name);
    let close = icon_button(c"window-close", Some(&tr("Close Welcome")));
    close.connect_clicked(move |_| close_page(app));
    bar.append(&close);
    page.append(&bar);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
    body.set_halign(gtk::Align::Center);
    body.set_margin_top(18);
    body.set_margin_bottom(18);
    body.set_margin_start(24);
    body.set_margin_end(24);
    let (mode_pill, keys_title, mode_hint, keys) = build_body(&body);
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_child(Some(&body));
    scroll.set_vexpand(true);
    // The focus of the page (not its Close button): gt / gT go on from there
    scroll.set_focusable(true);
    focus_route::mark_focus(&scroll);
    page.append(&scroll);

    let label = icon_label(c"go-home", Some(&welcome)).upcast::<gtk::Widget>();
    let mclick = gtk::GestureClick::new();
    mclick.set_button(gtk::gdk::BUTTON_MIDDLE);
    mclick.connect_released(move |gesture, _, _, _| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        close_page(app);
    });
    label.add_controller(mclick);

    let st = Rc::new(WelcomeTab {
        app,
        page: page.upcast_ref::<gtk::Widget>().downgrade(),
        label,
        mode_pill,
        keys_title,
        mode_hint,
        keys,
    });
    let weak: Weak<WelcomeTab> = Rc::downgrade(&st);
    page.connect_map(move |_| {
        if let Some(st) = weak.upgrade() {
            sync_values(&st);
        }
    });
    set_rust_data(&page, PAGE_KEY, st.clone());

    sync_values(&st);
    insert_page(app, &st);
    Some(st)
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn welcome_tab_show(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    crate::gtk_glue::adopt();
    let Some(st) = ensure_page(app) else { return };
    // The preview panel holds the tab: show it when hidden
    if let Some(viewer) = widget_of((*app).viewer_box).filter(|v| !v.is_visible()) {
        app_layout_begin(app);
        viewer.set_visible(true);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    let (Some(nb), Some(page)) = (notebook(app), st.page.upgrade()) else { return };
    nb.set_current_page(nb.page_num(&page));
    focus_route::focus_page(app, &page);
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn welcome_tab_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return FALSE;
    }
    let (Some(page), Some(nb)) = (welcome_page(app), notebook(app)) else { return FALSE };
    if nb.current_page() != nb.page_num(&page) || !page.is_mapped() {
        return FALSE;
    }
    close_page(app);
    TRUE
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
pub unsafe extern "C" fn welcome_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let Some(page) = detach_page(app) else { return };
    // The workspace holds the page (an owned reference)
    if !(*ws).welcome_page.is_null() {
        glib::gobject_ffi::g_object_unref((*ws).welcome_page.cast());
    }
    (*ws).welcome_page = page.into_glib_ptr();
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
pub unsafe extern "C" fn welcome_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).welcome_page.is_null() {
        return;
    }
    // The workspace's reference, taken over
    let page: gtk::Widget = glib::translate::from_glib_full(std::mem::replace(&mut (*ws).welcome_page, null_mut()));
    if let Some(st) = rust_data::<_, WelcomeTab>(&page, PAGE_KEY) {
        if notebook(app).is_some() && (*app).welcome_page.is_null() {
            insert_page(app, &st);
        }
    }
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
pub unsafe extern "C" fn welcome_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    if (*app).current_ws >= 0
        && (*app).current_ws < (*app).num_workspaces
        && ws == std::ptr::addr_of_mut!((&mut (*app).workspaces)[(*app).current_ws as usize])
    {
        drop(detach_page(app));
    }
    if !(*ws).welcome_page.is_null() {
        let p = std::mem::replace(&mut (*ws).welcome_page, null_mut());
        glib::gobject_ffi::g_object_unref(p.cast());
    }
}
