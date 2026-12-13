//! The Welcome tab: first steps for new users (src/chrome/welcome_tab.h).
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_events::{app_emit, app_layout_begin, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::gettext::{tr_static, N_};
use crate::git::git_tab::git_tab_page;
use crate::theme::icons::{icon_button_new, icon_button_set_content, icon_image_new, icon_label_new};
use crate::theme::theme::theme_add_css;
use crate::widgets::add_button::add_button_new;
use crate::widgets::focus_route::{focus_route_focus_page, focus_route_mark_focus, focus_route_return,
                                  focus_route_return_target};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const PAGE_KEY: &CStr = c"lookin-welcome-tab";
const DOMAIN: &CStr = c"lookinfiles";
/// APP_NAME (app_paths.h)
const APP_NAME: &CStr = c"LookinFiles";

// EditorMode
const EDITOR_MODE_VIM: c_int = 1;
const EDITOR_MODE_EMACS: c_int = 2;
const EDITOR_MODE_ORGMODE: c_int = 3;

extern "C" {
    fn g_dgettext(domain: *const c_char, msgid: *const c_char) -> *const c_char;
}

/// _() of a string marked with N_()
unsafe fn gettext_of(s: &CStr) -> *const c_char {
    g_dgettext(DOMAIN.as_ptr(), s.as_ptr())
}

// The keys the tab lists: Notepad, Vim, Emacs
const KEYS_NOTEPAD: usize = 0;
const KEYS_VIM: usize = 1;
const KEYS_EMACS: usize = 2;
const MODE_NAMES: [&CStr; 3] = [c"Notepad", c"Vim", c"Emacs"];
const MODE_HINTS: [&CStr; 3] = [
    N_(c"The usual keys: arrows, Ctrl+C / Ctrl+V, Ctrl+F to search, Ctrl+S to save."),
    N_(c"Vim's keys: hjkl, gg / G, / to search, :w to save; the explorer moves with j / k."),
    N_(c"Emacs's keys: C-n / C-p, C-s to search, C-x C-s to save; the explorer moves with C-n / C-p."),
];

/// An essential shortcut: its keys in Notepad, Vim and Emacs (docs/keyboard.md)
struct WelcomeKey {
    keys: [&'static CStr; 3],
    action: &'static CStr, // N_()
}

const KEYS: [WelcomeKey; 11] = [
    WelcomeKey { keys: [c"Down / Up", c"j / k", c"C-n / C-p"], action: N_(c"Move in the explorer") },
    WelcomeKey { keys: [c"Enter", c"Enter", c"Enter"], action: N_(c"Open a folder or a file") },
    WelcomeKey { keys: [c"Ctrl+P", c"Ctrl+P", c"C-x C-f"], action: N_(c"Go to a file of the project") },
    WelcomeKey { keys: [c"Ctrl+Shift+F", c"Ctrl+Shift+F", c"Ctrl+Shift+F"], action: N_(c"Search in files") },
    WelcomeKey { keys: [c"Alt+R", c"Alt+R", c"Alt+R"], action: N_(c"Recent folders and files") },
    WelcomeKey { keys: [c"Alt+1 … Alt+8", c"Alt+1 … Alt+8", c"Alt+1 … Alt+8"], action: N_(c"Switch workspace") },
    WelcomeKey { keys: [c"?", c"?", c"?"], action: N_(c"Every shortcut (cheat sheet)") },
    WelcomeKey { keys: [c"F1", c"F1", c"F1"], action: N_(c"User guide") },
    WelcomeKey { keys: [c"Ctrl+,", c"Ctrl+,", c"Ctrl+,"], action: N_(c"Preferences") },
    WelcomeKey { keys: [c"Alt+T", c"Alt+T", c"Alt+T"], action: N_(c"Themes and fonts") },
    WelcomeKey { keys: [c"Ctrl+Q", c"Ctrl+Q", c"Ctrl+Q"], action: N_(c"Quit") },
];

struct WelcomeTab {
    app: *mut AppData,
    page: *mut Widget,      // the notebook page (app->welcome_page)
    label: *mut Widget,     // tab label (owned ref: kept while the page is detached)
    mode_pill: *mut Widget, // picture of the top-bar mode pill
    keys_title: *mut Widget,
    mode_hint: *mut Widget, // what the keys of the global mode are
    keys: *mut Widget,      // GtkGrid of KEYS in the global mode
}

unsafe fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    theme_add_css(
        c".welcome { background-color: @bg_view; }\
.welcome .welcome-header { padding: 4px 10px; color: @fg; }\
.welcome .welcome-title { color: @fg_strong; font-size: @size_title; font-weight: bold; }\
.welcome .welcome-text { color: @fg_text; }\
.welcome .welcome-section { color: @fg_strong; font-weight: bold; margin-top: 14px; }\
.welcome .welcome-hint { color: @fg_subtle; font-size: @size_small; }\
.welcome .welcome-key { font-family: @font_code; font-size: @size_code; color: @fg_text;  background-color: @bg_block; border-radius: 4px; padding: 1px 6px; }"
            .as_ptr(),
    );
}

unsafe fn tab_state(app: *mut AppData) -> *mut WelcomeTab {
    if !app.is_null() && !(*app).welcome_page.is_null() {
        gobject::g_object_get_data((*app).welcome_page.cast(), PAGE_KEY.as_ptr()).cast()
    } else {
        null_mut()
    }
}

/// The keys listed for the global mode (Org-mode: Emacs)
fn keys_index(mode: c_int) -> usize {
    match mode {
        EDITOR_MODE_VIM => KEYS_VIM,
        EDITOR_MODE_EMACS | EDITOR_MODE_ORGMODE => KEYS_EMACS,
        _ => KEYS_NOTEPAD,
    }
}

unsafe fn text_label(text: *const c_char, css_class: &CStr) -> *mut Widget {
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_wrap(label.cast(), TRUE);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_add_css_class(label, css_class.as_ptr());
    label
}

/// A picture of a button of the window: the same widget and style, which
/// follows the theme, the icon set and the language, but takes no click
unsafe fn picture_of(button: *mut Widget) -> *mut Widget {
    gtk::gtk_widget_set_can_target(button, FALSE);
    gtk::gtk_widget_set_focusable(button, FALSE);
    gtk::gtk_widget_set_halign(button, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_valign(button, gtk::GTK_ALIGN_START);
    button
}

/// A pill of the top bar: icon and label, no frame (as topbar.c draws them)
unsafe fn pill_picture(icon: &CStr, label: *const c_char) -> *mut Widget {
    let btn = gtk::gtk_button_new();
    if !label.is_null() {
        icon_button_set_content(btn, icon.as_ptr(), label);
    } else {
        gtk::gtk_button_set_child(btn.cast(), icon_image_new(icon.as_ptr()));
    }
    gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
    gtk::gtk_widget_add_css_class(btn, c"status-pill".as_ptr());
    picture_of(btn)
}

// --- The values ---

unsafe fn fill_keys(st: *mut WelcomeTab, mode: usize) {
    loop {
        let child = gtk::gtk_widget_get_first_child((*st).keys);
        if child.is_null() {
            break;
        }
        gtk::gtk_grid_remove((*st).keys.cast(), child);
    }
    for (i, k) in KEYS.iter().enumerate() {
        let key = gtk::gtk_label_new(k.keys[mode].as_ptr());
        gtk::gtk_widget_add_css_class(key, c"welcome-key".as_ptr());
        gtk::gtk_widget_set_halign(key, gtk::GTK_ALIGN_START);
        gtk::gtk_grid_attach((*st).keys.cast(), key, 0, i as c_int, 1, 1);
        gtk::gtk_grid_attach((*st).keys.cast(), text_label(gettext_of(k.action), c"welcome-text"), 1, i as c_int, 1, 1);
    }
}

/// The page shows the global mode of now (also when changed since)
unsafe fn sync_values(st: *mut WelcomeTab) {
    let mode = keys_index((*(*st).app).default_editor_mode);
    icon_button_set_content((*st).mode_pill, c"input-keyboard".as_ptr(), MODE_NAMES[mode].as_ptr());
    let title = crate::glib::g_strdup_printf(tr_static("Essential shortcuts (%s)"), MODE_NAMES[mode].as_ptr());
    gtk::gtk_label_set_text((*st).keys_title.cast(), title);
    gffi::g_free(title.cast());
    gtk::gtk_label_set_text((*st).mode_hint.cast(), gettext_of(MODE_HINTS[mode]));
    fill_keys(st, mode);
}

unsafe extern "C" fn on_page_map(_page: *mut Widget, data: *mut c_void) {
    sync_values(data.cast());
}

// --- The page ---

unsafe extern "C" fn tab_free(data: *mut c_void) {
    let st = Box::from_raw(data as *mut WelcomeTab);
    if !st.label.is_null() {
        gobject::g_object_unref(st.label.cast());
    }
}

unsafe fn close_page(app: *mut AppData) {
    if (*app).welcome_page.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let closed = (*app).welcome_page;
    let focus_back = focus_route_return_target(app, closed);
    gobject::g_object_ref(closed.cast());
    let num = gtk::gtk_notebook_page_num(nb, closed);
    (*app).welcome_page = null_mut();
    if num >= 0 {
        gtk::gtk_notebook_remove_page(nb, num);
    }
    focus_route_return(app, focus_back, closed);
    gobject::g_object_unref(closed.cast());
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

unsafe extern "C" fn on_close_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    close_page((*(data as *mut WelcomeTab)).app);
}

unsafe extern "C" fn on_label_middle_click(gesture: *mut gtk::GtkGestureClick, _n: c_int, _x: c_double, _y: c_double,
                                           data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    close_page((*(data as *mut WelcomeTab)).app);
}

/// Put the page in the notebook, right after the Git tab
unsafe fn insert_page(app: *mut AppData, st: *mut WelcomeTab) {
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let git_page = git_tab_page(app);
    let after = if !git_page.is_null() { gtk::gtk_notebook_page_num(nb, git_page) } else { 0 };
    gtk::gtk_notebook_insert_page(nb, (*st).page, (*st).label, after + 1);
    (*app).welcome_page = (*st).page;
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

/// Take the page out of the notebook with its tab: an owned ref, or NULL
unsafe fn detach_page(app: *mut AppData) -> *mut Widget {
    let page = (*app).welcome_page;
    if page.is_null() || (*app).notebook.is_null() {
        return null_mut();
    }
    let root = gtk::gtk_widget_get_root(page);
    let focus = if !root.is_null() { gtk::gtk_root_get_focus(root) } else { null_mut() };
    if !focus.is_null() && gtk::gtk_widget_is_ancestor(focus, page) != 0 {
        gtk::gtk_root_set_focus(root, null_mut());
    }
    gobject::g_object_ref(page.cast());
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let n = gtk::gtk_notebook_page_num(nb, page);
    (*app).welcome_page = null_mut();
    if n >= 0 {
        gtk::gtk_notebook_remove_page(nb, n);
    }
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    page
}

unsafe fn section(body: *mut Widget, title: *const c_char) -> *mut Widget {
    let label = text_label(title, c"welcome-section");
    gtk::gtk_box_append(body.cast(), label);
    label
}

/// A grid of how-to rows: a picture of what to click, then what it does
unsafe fn howto_grid(body: *mut Widget) -> *mut Widget {
    let grid = gtk::gtk_grid_new();
    gtk::gtk_grid_set_row_spacing(grid.cast(), 10);
    gtk::gtk_grid_set_column_spacing(grid.cast(), 12);
    gtk::gtk_widget_set_margin_top(grid, 4);
    gtk::gtk_box_append(body.cast(), grid);
    grid
}

unsafe fn howto_row(grid: *mut Widget, row: c_int, picture: *mut Widget, text: *const c_char) {
    gtk::gtk_grid_attach(grid.cast(), picture, 0, row, 1, 1);
    let label = text_label(text, c"welcome-text");
    gtk::gtk_widget_set_valign(label, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_hexpand(label, TRUE);
    gtk::gtk_grid_attach(grid.cast(), label, 1, row, 1, 1);
}

unsafe fn build_body(st: *mut WelcomeTab, body: *mut Widget) {
    let title = crate::glib::g_strdup_printf(tr_static("Welcome to %s"), APP_NAME.as_ptr());
    gtk::gtk_box_append(body.cast(), text_label(title, c"welcome-title"));
    gffi::g_free(title.cast());
    gtk::gtk_box_append(
        body.cast(),
        text_label(
            tr_static("The explorer is on the left, the preview of the selected file on the right, with editor tabs and terminals beside it. The buttons pictured below are in the top bar, at the right, and at the end of the tab bars."),
            c"welcome-text",
        ),
    );

    section(body, tr_static("Make it yours"));
    let grid = howto_grid(body);
    (*st).mode_pill = pill_picture(c"input-keyboard", MODE_NAMES[KEYS_NOTEPAD].as_ptr());
    howto_row(
        grid,
        0,
        (*st).mode_pill,
        tr_static("Editor keys: click the mode in the top bar and choose Notepad, Vim or Emacs. Preferences → Editor → Mode keeps the choice for the next launches."),
    );
    howto_row(
        grid,
        1,
        pill_picture(c"applications-system", null()),
        tr_static("Preferences (Ctrl+,): the gear of the top bar. Themes and fonts are in Appearance (Alt+T opens it there), the window size and this tab at startup in Window."),
    );

    (*st).keys_title = section(body, c"".as_ptr());
    (*st).mode_hint = text_label(null(), c"welcome-hint");
    gtk::gtk_box_append(body.cast(), (*st).mode_hint);
    (*st).keys = gtk::gtk_grid_new();
    gtk::gtk_grid_set_row_spacing((*st).keys.cast(), 4);
    gtk::gtk_grid_set_column_spacing((*st).keys.cast(), 12);
    gtk::gtk_widget_set_margin_top((*st).keys, 4);
    gtk::gtk_box_append(body.cast(), (*st).keys);

    section(body, tr_static("Next steps"));
    let grid = howto_grid(body);
    howto_row(
        grid,
        0,
        pill_picture(c"dialog-question", tr_static("Help")),
        tr_static("The user guide (F1): Help, at the right of the top bar. A right click on it lists every shortcut (?)."),
    );
    howto_row(
        grid,
        1,
        picture_of(add_button_new(null())),
        tr_static("New tabs: the + at the end of a tab bar opens a terminal, an editor or Diagnostics (the optional libraries this computer has: terminal, syntax highlighting, PDF pages...)."),
    );

    gtk::gtk_box_append(
        body.cast(),
        text_label(
            tr_static("To show this tab at every startup: Preferences → Window → Show the Welcome tab at startup."),
            c"welcome-hint",
        ),
    );
    gtk::gtk_widget_set_margin_top(gtk::gtk_widget_get_last_child(body), 14);
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type MapHandler = unsafe extern "C" fn(*mut Widget, *mut c_void);
type GestureHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, c_double, c_double, *mut c_void);

unsafe fn ensure_page(app: *mut AppData) -> *mut WelcomeTab {
    let st = tab_state(app);
    if !st.is_null() || (*app).notebook.is_null() {
        return st;
    }
    ensure_css();
    let st = Box::into_raw(Box::new(WelcomeTab {
        app,
        page: null_mut(),
        label: null_mut(),
        mode_pill: null_mut(),
        keys_title: null_mut(),
        mode_hint: null_mut(),
        keys: null_mut(),
    }));

    let page = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class(page, c"welcome".as_ptr());
    gtk::gtk_widget_set_hexpand(page, TRUE);
    gtk::gtk_widget_set_vexpand(page, TRUE);
    (*st).page = page;

    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    gtk::gtk_widget_add_css_class(bar, c"welcome-header".as_ptr());
    let name = icon_label_new(c"go-home".as_ptr(), tr_static("Welcome"));
    gtk::gtk_widget_set_hexpand(name, TRUE);
    gtk::gtk_widget_set_halign(name, gtk::GTK_ALIGN_START);
    gtk::gtk_box_append(bar.cast(), name);
    let close = icon_button_new(c"window-close".as_ptr(), tr_static("Close Welcome"));
    connect(close.cast(), c"clicked", on_close_clicked as ClickedHandler as *const (), st.cast());
    gtk::gtk_box_append(bar.cast(), close);
    gtk::gtk_box_append(page.cast(), bar);

    let body = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 6);
    gtk::gtk_widget_set_halign(body, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_margin_top(body, 18);
    gtk::gtk_widget_set_margin_bottom(body, 18);
    gtk::gtk_widget_set_margin_start(body, 24);
    gtk::gtk_widget_set_margin_end(body, 24);
    build_body(st, body);
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), body);
    gtk::gtk_widget_set_vexpand(scroll, TRUE);
    // The focus of the page (not its Close button): gt / gT go on from there
    gtk::gtk_widget_set_focusable(scroll, TRUE);
    focus_route_mark_focus(scroll);
    gtk::gtk_box_append(page.cast(), scroll);
    connect(page.cast(), c"map", on_page_map as MapHandler as *const (), st.cast());

    gobject::g_object_set_data_full(page.cast(), PAGE_KEY.as_ptr(), st.cast(), Some(tab_free));

    (*st).label = gobject::g_object_ref(icon_label_new(c"go-home".as_ptr(), tr_static("Welcome")).cast()).cast();
    let mclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(mclick.cast(), gdk::GDK_BUTTON_MIDDLE as c_uint);
    connect(mclick.cast(), c"released", on_label_middle_click as GestureHandler as *const (), st.cast());
    gtk::gtk_widget_add_controller((*st).label, mclick.cast());

    sync_values(st);
    insert_page(app, st);
    st
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn welcome_tab_show(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let st = ensure_page(app);
    if st.is_null() {
        return;
    }
    // The preview panel holds the tab: show it when hidden
    if !(*app).viewer_box.is_null() && gtk::gtk_widget_get_visible((*app).viewer_box) == 0 {
        app_layout_begin(app);
        gtk::gtk_widget_set_visible((*app).viewer_box, TRUE);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, (*st).page));
    focus_route_focus_page(app, (*st).page);
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn welcome_tab_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() || (*app).welcome_page.is_null() || (*app).notebook.is_null() {
        return FALSE;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    if gtk::gtk_notebook_get_current_page(nb) != gtk::gtk_notebook_page_num(nb, (*app).welcome_page) {
        return FALSE;
    }
    if gtk::gtk_widget_get_mapped((*app).welcome_page) == 0 {
        return FALSE;
    }
    close_page(app);
    TRUE
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
#[no_mangle]
pub unsafe extern "C" fn welcome_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let page = detach_page(app);
    if page.is_null() {
        return;
    }
    if !(*ws).welcome_page.is_null() {
        gobject::g_object_unref((*ws).welcome_page.cast());
    }
    (*ws).welcome_page = page;
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
#[no_mangle]
pub unsafe extern "C" fn welcome_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).welcome_page.is_null() {
        return;
    }
    let page = (*ws).welcome_page;
    (*ws).welcome_page = null_mut();
    let st = gobject::g_object_get_data(page.cast(), PAGE_KEY.as_ptr()) as *mut WelcomeTab;
    if !st.is_null() && !(*app).notebook.is_null() && (*app).welcome_page.is_null() {
        insert_page(app, st);
    }
    gobject::g_object_unref(page.cast());
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
#[no_mangle]
pub unsafe extern "C" fn welcome_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    if (*app).current_ws >= 0
        && (*app).current_ws < (*app).num_workspaces
        && ws == std::ptr::addr_of_mut!((&mut (*app).workspaces)[(*app).current_ws as usize])
    {
        let page = detach_page(app);
        if !page.is_null() {
            gobject::g_object_unref(page.cast());
        }
    }
    if !(*ws).welcome_page.is_null() {
        let p = (*ws).welcome_page;
        (*ws).welcome_page = null_mut();
        gobject::g_object_unref(p.cast());
    }
}
