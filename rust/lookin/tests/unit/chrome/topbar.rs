//! topbar: the hidden state label and the breadcrumbs of
//! update_path_label() (home, root, a deep folder collapsed, rebuilt only
//! when the folder changes), a breadcrumb clicked (the files view back from
//! bookmarks), the panel pills (shown / hidden, at least one panel kept,
//! their pill-active class), the global mode pill and its menu, the folder
//! history arrows and their menu, the split and swap buttons, the timer and
//! clock setters, topbar_free(). The explorer and the clock are the real
//! ones. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::chrome::topbar::*;
use lookin::gtk_glue::rust_data;
use gtk4::prelude::*;
use lookin::core::app_events::*;
use lookin::core::app_types::AppData;
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM};
use lookin::explorer::explorer_tree::{explorer_tree_get_widget, explorer_tree_new};
use lookin::explorer::file_list::on_tree_row_toggled;
use lookin::explorer::file_list_nav::reload_directory;
use lookin::search::search::search_init;
use lookin::widgets::dialog::app_dialog_window_overlay_new;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "topbar",
    display: true,
    cases: &[
        ("label", label),
        ("breadcrumbs", breadcrumbs),
        ("pills", pills),
        ("mode", mode),
        ("history", history),
        ("free", free),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// SidebarView (app_types.rs)
use lookin::core::app_types::{SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_FILES};
use lookin::core::settings_store::SETTINGS_EXPIRY_STOP;

thread_local! {
    static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static HOME: RefCell<String> = const { RefCell::new(String::new()) };
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static WIN: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static BAR: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static SPLIT: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("topbar-XXXXXX");
    let home = root.join("home");
    setenv("HOME", home.to_str().unwrap());
    let data = root.join(".data");
    setenv("XDG_DATA_HOME", data.to_str().unwrap());
    setenv("XDG_CONFIG_HOME", data.to_str().unwrap());
    let _ = std::fs::create_dir_all(home.join("a").join("b"));
    let _ = std::fs::create_dir_all(root.join("o1/o2/o3/o4/o5/o6"));
    HOME.with(|h| *h.borrow_mut() = home.to_str().unwrap().to_owned());
    ROOT.with(|r| *r.borrow_mut() = Some(root));
}

fn fini() {
    if let Some(root) = ROOT.with(|r| r.borrow_mut().take()) {
        let _ = std::process::Command::new("rm").arg("-rf").arg(root).status();
    }
}

fn home() -> String {
    HOME.with(|h| h.borrow().clone())
}

fn root() -> PathBuf {
    ROOT.with(|r| r.borrow().clone()).unwrap()
}

fn app() -> *mut AppData {
    APP.get()
}

fn bar() -> *mut GtkWidget {
    BAR.get()
}

fn events() -> String {
    EVENTS.with(|e| e.borrow().clone())
}

fn clear_events() {
    EVENTS.with(|e| e.borrow_mut().clear());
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

fn tooltip(w: *mut GtkWidget) -> Option<String> {
    // SAFETY: a live widget
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)) }.map(str::to_owned)
}

fn by_tip(w: *mut GtkWidget, tip: &str) -> *mut GtkWidget {
    if tooltip(w).as_deref() == Some(tip) {
        return w;
    }
    // SAFETY: a live widget and its children
    unsafe {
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

/// The text of the labels of w, joined by spaces
fn texts(w: *mut GtkWidget) -> String {
    let mut s = String::new();
    let mut i = 0;
    loop {
        // SAFETY: GTK types; a live label
        let l = nth(w, unsafe { g::gtk_label_get_type() }, i);
        if l.is_null() {
            break;
        }
        if !s.is_empty() {
            s.push(' ');
        }
        // SAFETY: a live label
        s.push_str(unsafe { borrowed(g::gtk_label_get_text(l.cast())) }.unwrap());
        i += 1;
    }
    s
}

unsafe extern "C" fn on_status(_a: *mut AppData) {
    EVENTS.with(|e| e.borrow_mut().push_str("[status]"));
}

unsafe extern "C" fn on_layout(_a: *mut AppData) {
    EVENTS.with(|e| e.borrow_mut().push_str("[layout]"));
}

unsafe extern "C" fn on_rebuilt(_a: *mut AppData) {
    EVENTS.with(|e| e.borrow_mut().push_str("[rebuilt]"));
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

fn path_label() -> *mut GtkWidget {
    // SAFETY: the bar
    unsafe { g::gtk_widget_get_first_child(bar()) }
}

fn crumbs() -> *mut GtkWidget {
    // SAFETY: the bar's children
    unsafe { g::gtk_widget_get_next_sibling(g::gtk_widget_get_next_sibling(path_label())) }
}

/// The Rust data (a folder) under key of a widget
fn data_str(w: *mut GtkWidget, key: &str) -> Option<String> {
    // SAFETY: a live widget of the bar (borrowed)
    let w = unsafe { gtk4::glib::translate::from_glib_borrow::<_, gtk4::Widget>(w) };
    rust_data::<_, Vec<u8>>(&*w, key).map(|d| String::from_utf8_lossy(&d).into_owned())
}

/// dir listed, the top bar updated for it once its scan is done (main.c
/// subscribes update_path_label() to APP_EVENT_CHROME_CHANGED)
fn go(dir: &str) {
    let d = cstr(dir);
    // SAFETY: the suite's AppData, a C string
    unsafe { reload_directory(app(), d.as_ptr()) };
    let end = Instant::now() + Duration::from_secs(10);
    while data_str(crumbs(), TOPBAR_BUILT_DIR).as_deref() != Some(dir) && Instant::now() < end {
        // SAFETY: GTK initialized
        if unsafe { gffi::g_main_context_iteration(null_mut(), 0) } == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn setup() {
    if !app().is_null() {
        return;
    }
    clear_events();
    // SAFETY: a zeroed AppData (as g_new0) kept to the end, set up as the
    // C test does; on_tree_row_toggled has row-toggled's signature
    unsafe {
        let app = gffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        APP.set(app);
        (*app).expanded_paths = gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free), None).cast();
        (*app).num_workspaces = 1;
        search_init(app);
        (*app).tree = explorer_tree_new().cast();
        (*app).tree_view = explorer_tree_get_widget((*app).tree.cast());
        gobject::g_signal_connect_data(
            (*app).tree.cast(),
            c"row-toggled".as_ptr(),
            Some(std::mem::transmute::<*const (), unsafe extern "C" fn()>(on_tree_row_toggled as *const ())),
            app.cast(),
            None,
            0,
        );
        (*app).text_view = g::gtk_text_view_new();
        (*app).buffer = g::gtk_text_view_get_buffer((*app).text_view.cast());
        (*app).viewer_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_box_append((*app).viewer_box.cast(), (*app).text_view);
        (*app).left_vbox = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_widget_set_size_request(scroll, 200, 200);
        g::gtk_scrolled_window_set_child(scroll.cast(), (*app).tree_view);
        g::gtk_box_append((*app).left_vbox.cast(), scroll);
        (*app).term_scroll = g::gtk_label_new(c"terminal".as_ptr());
        g::gtk_widget_set_visible((*app).term_scroll, 0);
        let panels = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_box_append(panels.cast(), (*app).left_vbox);
        g::gtk_box_append(panels.cast(), (*app).viewer_box);
        g::gtk_box_append(panels.cast(), (*app).term_scroll);
        let bar_w = topbar_new(
            app,
            &gtk4::Label::new(Some("ws")).upcast(),
            &gtk4::Button::with_label("layouts").upcast(),
            &gtk4::Button::with_label("prefs").upcast(),
        ); // held until appended
        let bar = bar_w.as_ptr();
        BAR.set(bar);
        let split_w = topbar_split_button_new(app);
        let split = split_w.as_ptr();
        SPLIT.set(split);
        let outer = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_box_append(outer.cast(), bar);
        g::gtk_box_append(outer.cast(), split);
        g::gtk_box_append(outer.cast(), panels);
        let win = g::gtk_window_new();
        WIN.set(win);
        g::gtk_window_set_default_size(win.cast(), 1200, 400);
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(outer));
        g::gtk_window_present(win.cast());
        (*app).window = win.cast();
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, Some(on_status));
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
        app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, Some(on_rebuilt));
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(update_path_label));
        (*app).sidebar_view = SIDEBAR_VIEW_FILES;
    }
    go(&home());
    spin(50);
}

fn update() {
    update_path_label(app());
}

fn label_text(w: *mut GtkWidget) -> String {
    // SAFETY: a live label
    unsafe { borrowed(g::gtk_label_get_text(w.cast())) }.unwrap().to_owned()
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn has_class(w: *mut GtkWidget, c: &std::ffi::CStr) -> bool {
    // SAFETY: a live widget, a C string
    unsafe { g::gtk_widget_has_css_class(w, c.as_ptr()) != 0 }
}

fn clicked(w: *mut GtkWidget) {
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(w.cast(), c"clicked".as_ptr()) };
}

fn base_dir() -> Option<String> {
    // SAFETY: the suite's AppData
    unsafe { borrowed((*app()).base_dir) }.map(str::to_owned)
}

fn label() {
    if no_display() {
        return;
    }
    setup();
    go(&home());
    // SAFETY: the suite's AppData
    unsafe {
        (*app()).sort_mode = 2;
        (*app()).show_hidden = 1;
    }
    clear_events();
    update();
    let want = format!("Directory: {}   [sort: size] [hidden: on] [view: files]", home());
    assert_eq!(label_text(path_label()), want);
    assert!(!visible(path_label()));
    assert_eq!(events(), "[status][layout]");
    // SAFETY: the suite's AppData
    unsafe {
        (*app()).sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
        (*app()).sort_mode = 0;
        (*app()).show_hidden = 0;
    }
    update();
    assert!(label_text(path_label()).ends_with("[sort: name] [hidden: off] [view: bookmarks]"));
    // SAFETY: the suite's AppData
    unsafe { (*app()).sidebar_view = SIDEBAR_VIEW_FILES };
    update();
}

fn breadcrumbs() {
    if no_display() {
        return;
    }
    setup();
    let deep = format!("{}/a/b", home());
    go(&deep);
    assert_eq!(texts(crumbs()), "~ › a › b");
    // SAFETY: the crumbs box
    let last = unsafe { g::gtk_widget_get_last_child(crumbs()) };
    assert!(has_class(last, c"breadcrumb-current"));
    assert_eq!(tooltip(last).as_deref(), Some(deep.as_str()));
    assert_eq!(data_str(last, TOPBAR_TARGET_PATH).as_deref(), Some(deep.as_str()));
    // Same folder: not rebuilt
    update();
    // SAFETY: the crumbs box
    assert!(unsafe { g::gtk_widget_get_last_child(crumbs()) } == last);
    // The ~ crumb: home
    // SAFETY: the crumbs box
    let first = unsafe { g::gtk_widget_get_first_child(crumbs()) };
    assert!(has_class(first, c"breadcrumb-item"));
    clicked(first);
    assert_eq!(base_dir(), Some(home()));
    // From bookmarks: back to the files view, even on the same folder
    // SAFETY: the suite's AppData, the crumbs box
    unsafe {
        (*app()).sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
        clicked(g::gtk_widget_get_last_child(crumbs()));
        assert_eq!((*app()).sidebar_view, SIDEBAR_VIEW_FILES);
    }
    // Outside home: from /, a deep one collapsed
    let outside = root().join("o1/o2/o3/o4/o5/o6");
    go(outside.to_str().unwrap());
    let t = texts(crumbs());
    assert!(t.starts_with("/ › … › "));
    assert!(t.ends_with("o4 › o5 › o6"));
    go(&home());
}

fn has_focus(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_has_focus(w) != 0 }
}

fn pills() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    let files = by_tip(bar(), "Show / Hide Explorer Panel");
    let preview = by_tip(bar(), "Show / Hide Preview Panel");
    let term = by_tip(bar(), "Show / Hide Terminal Panel (Ctrl+T)");
    assert!(!files.is_null());
    assert!(!preview.is_null());
    assert!(!term.is_null());
    update();
    assert!(has_class(files, c"pill-active"));
    assert!(has_class(preview, c"pill-active"));
    assert!(!has_class(term, c"pill-active"));
    // SAFETY (the reads of the case): the suite's AppData and widgets
    unsafe {
        // Explorer hidden, the preview focused
        clear_events();
        clicked(files);
        assert!(!visible((*app).left_vbox));
        assert!(!has_class(files, c"pill-active"));
        assert!(has_focus((*app).text_view));
        assert!(events().contains("[rebuilt]"));
        // The preview is the last panel: kept
        clicked(preview);
        assert!(visible((*app).viewer_box));
        // Explorer back, focused; then the preview hidden
        clicked(files);
        assert!(visible((*app).left_vbox));
        assert!(has_focus((*app).tree_view) || g::gtk_widget_is_ancestor(g::gtk_root_get_focus(WIN.get().cast()), (*app).tree_view) != 0);
        clicked(preview);
        assert!(!visible((*app).viewer_box));
        assert!(!has_class(preview, c"pill-active"));
        // The explorer is the last panel: kept
        clicked(files);
        assert!(visible((*app).left_vbox));
        clicked(preview);
        assert!(visible((*app).viewer_box));
        // Split and swap: no tab, hidden
        update();
        let split = SPLIT.get();
        assert!(!visible(g::gtk_widget_get_first_child(split)));
        assert!(!visible(g::gtk_widget_get_last_child(split)));
        assert_eq!(tooltip(g::gtk_widget_get_first_child(split)).as_deref(), Some("Split Preview Tab from Main Panel"));
    }
}

fn popover_of(w: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a live widget and its children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_popover_get_type()) != 0 {
                return c;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn button(w: *mut GtkWidget, n: i32) -> *mut GtkWidget {
    // SAFETY: GTK types
    nth(w, unsafe { g::gtk_button_get_type() }, n)
}

fn mode() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    let mode = by_tip(bar(), "Global Mode: Keys of the Explorer and Preview, Mode of New Editor Tabs");
    assert!(!mode.is_null());
    assert_eq!(texts(mode), "Notepad");
    clicked(mode);
    let pop = popover_of(mode);
    assert!(!pop.is_null());
    assert_eq!(texts(pop), "Global Mode Notepad Emacs Vim");
    assert!(has_class(button(pop, 0), c"menu-item-current"));
    // SAFETY: the suite's AppData
    unsafe {
        (*app).nav_prefix = 3;
        clicked(button(pop, 2));
        assert_eq!((*app).default_editor_mode, EDITOR_MODE_VIM);
        assert_eq!((*app).nav_prefix, 0);
    }
    spin(100); // unparented at idle once closed
    assert!(popover_of(mode).is_null());
    assert_eq!(texts(mode), "Vim");
    // Changed elsewhere: the pill follows
    // SAFETY: the suite's AppData
    unsafe { (*app).default_editor_mode = EDITOR_MODE_EMACS };
    update();
    assert_eq!(texts(mode), "Emacs");
    // SAFETY: the suite's AppData
    unsafe { (*app).default_editor_mode = EDITOR_MODE_NOTEPAD };
    update();
}

fn press_right(w: *mut GtkWidget) {
    // SAFETY: the widget's controllers (kept by it); pressed (gint,
    // gdouble, gdouble)
    unsafe {
        let ctl = g::gtk_widget_observe_controllers(w);
        for i in 0..gio::g_list_model_get_n_items(ctl) {
            let c = gio::g_list_model_get_item(ctl, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0
                && g::gtk_gesture_single_get_button(c.cast()) == gdk::GDK_BUTTON_SECONDARY as c_uint
            {
                gobject::g_signal_emit_by_name(c.cast(), c"pressed".as_ptr(), 1 as c_int, 1.0f64, 1.0f64);
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(ctl.cast());
    }
}

fn sensitive(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_sensitive(w) != 0 }
}

fn history() {
    if no_display() {
        return;
    }
    setup();
    let back = by_tip(bar(), "Back (Shift+H) — Right-Click: Folders Before");
    let fwd = by_tip(bar(), "Forward (Shift+L) — Right-Click: Folders After");
    let a = format!("{}/a", home());
    let b = format!("{}/a/b", home());
    go(&home());
    go(&a);
    go(&b);
    assert!(sensitive(back));
    assert!(!sensitive(fwd));
    // Its menu: the folders before, a deleted one not pickable
    press_right(back);
    let pop = popover_of(back);
    assert!(!pop.is_null());
    let first = button(pop, 0);
    assert_eq!(tooltip(first).as_deref(), Some(a.as_str()));
    assert_eq!(texts(first), "a ~");
    clicked(button(pop, 1));
    assert_eq!(base_dir(), Some(home()));
    assert!(sensitive(fwd));
    spin(100);
    assert!(popover_of(back).is_null());
    // Forward by the arrow
    clicked(fwd);
    assert_eq!(base_dir().as_deref(), Some(a.as_str()));
    clicked(back);
    assert_eq!(base_dir(), Some(home()));
    // No folder after the last: no menu
    clicked(fwd);
    clicked(fwd);
    press_right(fwd);
    assert!(popover_of(fwd).is_null());
    go(&home());
}

fn free() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    topbar_set_timer(app, 5);
    topbar_set_timer_expiry(app, SETTINGS_EXPIRY_STOP);
    // SAFETY: the suite's AppData (read)
    unsafe {
        topbar_set_clock(app, &(*app).settings);
        assert!(!(*app).topbar.is_null());
        topbar_free(app);
        assert!((*app).topbar.is_null());
    }
    // A new bar state: nothing to update but the events
    clear_events();
    update();
    assert_eq!(events(), "[status][layout]");
}
