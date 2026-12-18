//! sidebar: the explorer panel header over a real explorer tree (file list,
//! bookmarks, notes, machines) of a folder of the test. The header without
//! an application; the title and the action bar of each view; the folder
//! section; the hidden files toggle; the games switch shown after the
//! unlock; the view switches (a click on the shown view focuses its list);
//! the collapse toggle following the rows at idle and after a model swap;
//! an action's dialog; sidebar_free(). Needs a display: skipped without
//! one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, owned, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gio::ffi as gio;
use lookin::chrome::sidebar::*;
use lookin::core::app_events::*;
use lookin::core::app_types::AppData;
use lookin::explorer::bookmarks::{bookmarks_init, bookmarks_refresh};
use lookin::explorer::explorer_row::{explorer_row_child, explorer_row_n_children, ExplorerRow};
use lookin::explorer::explorer_tree::*;
use lookin::explorer::file_list::on_tree_row_toggled;
use lookin::explorer::file_list_nav::reload_directory;
use lookin::explorer::remote::remote_refresh;
use lookin::explorer::remote_store::remote_init;
use lookin::explorer::tree_nav::explorer_set_view;
use lookin::notes::notes::{notes_init, notes_refresh};
use lookin::widgets::dialog::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "sidebar",
    display: true,
    cases: &[("no_app", no_app), ("views", views), ("clicks", clicks), ("collapse", collapse), ("free", free)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// SidebarView (app_types.h)
const SIDEBAR_VIEW_FILES: c_int = 0;
const SIDEBAR_VIEW_BOOKMARKS: c_int = 1;
const SIDEBAR_VIEW_NOTES: c_int = 2;
const SIDEBAR_VIEW_REMOTE: c_int = 3;
const SIDEBAR_VIEW_GAMES: c_int = 4;
/// APP_RESPONSE_CANCEL (dialog.h)
const APP_RESPONSE_CANCEL: c_int = -6;

thread_local! {
    static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static WIN: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static HEADER: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static ENTRY: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    static DIALOG_TITLE: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn root() -> String {
    ROOT.with(|r| r.borrow().as_ref().unwrap().to_str().unwrap().to_owned())
}

fn write_file(rel: &str, text: &str) {
    let p = PathBuf::from(root()).join(rel);
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let _ = std::fs::write(p, text);
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("sidebar-XXXXXX");
    let home = root.join(".home");
    setenv("HOME", home.to_str().unwrap());
    let data = home.join(".data");
    setenv("XDG_DATA_HOME", data.to_str().unwrap());
    setenv("XDG_CONFIG_HOME", data.to_str().unwrap());
    setenv("PATH", "/usr/bin:/bin");
    ROOT.with(|r| *r.borrow_mut() = Some(root));
    write_file("a.txt", "text\n");
    write_file("sub/s.txt", "s\n");
    write_file("sub/deep/d.txt", "d\n");
}

fn fini() {
    if let Some(root) = ROOT.with(|r| r.borrow_mut().take()) {
        let _ = std::process::Command::new("rm").arg("-rf").arg(root).status();
    }
}

fn app() -> *mut AppData {
    APP.get()
}

fn header() -> *mut GtkWidget {
    HEADER.get()
}

fn events() -> String {
    EVENTS.with(|e| e.borrow().clone())
}

unsafe extern "C" fn on_chrome(_a: *mut AppData) {
    EVENTS.with(|e| e.borrow_mut().push_str("[chrome]"));
}

unsafe extern "C" fn on_files(_a: *mut AppData) {
    EVENTS.with(|e| e.borrow_mut().push_str("[files]"));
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

fn update(app: *mut AppData) -> bool {
    // SAFETY: NULL or the suite's AppData
    unsafe { sidebar_header_update(app) != 0 }
}

fn setup() {
    if !app().is_null() {
        return;
    }
    EVENTS.with(|e| e.borrow_mut().clear());
    let r = cstr(&root());
    // SAFETY: a zeroed AppData (as g_new0) kept to the end, set up as the
    // C test does; on_tree_row_toggled has row-toggled's signature
    unsafe {
        let app = gffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        APP.set(app);
        (*app).expanded_paths = gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free), None).cast();
        (*app).num_workspaces = 1;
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
        (*app).notebook = g::gtk_notebook_new();
        g::gtk_notebook_append_page((*app).notebook.cast(), g::gtk_label_new(c"p".as_ptr()), g::gtk_label_new(c"Preview".as_ptr()));
        (*app).viewer_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        let entry = g::gtk_entry_new();
        ENTRY.set(entry);
        g::gtk_box_append((*app).viewer_box.cast(), entry);
        g::gtk_box_append((*app).viewer_box.cast(), (*app).notebook);
        (*app).left_vbox = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_widget_set_size_request(scroll, 300, 300);
        g::gtk_scrolled_window_set_child(scroll.cast(), (*app).tree_view);
        g::gtk_box_append((*app).left_vbox.cast(), scroll);
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_box_append(bx.cast(), (*app).left_vbox);
        g::gtk_box_append(bx.cast(), (*app).viewer_box);
        let win = g::gtk_window_new();
        WIN.set(win);
        g::gtk_window_set_default_size(win.cast(), 700, 500);
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(bx));
        g::gtk_window_present(win.cast());
        (*app).window = win.cast();
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
        app_events_subscribe(app, APP_EVENT_FILES_CHANGED, Some(on_files));
        bookmarks_init(app);
        notes_init(app);
        remote_init(app);
        (*app).sidebar_view = SIDEBAR_VIEW_FILES;
        (*app).base_dir = gffi::g_strdup(r.as_ptr());
        reload_directory(app, r.as_ptr());
        let header = create_sidebar_header(app);
        HEADER.set(header);
        g::gtk_box_prepend((*app).left_vbox.cast(), header);
    }
    // The title comes with the first update
    assert_eq!(title_text(), "");
    assert!(update(app()));
    spin(100);
}

fn tooltip(w: *mut GtkWidget) -> Option<String> {
    // SAFETY: a live widget
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)) }.map(str::to_owned)
}

fn name_of(w: *mut GtkWidget) -> Option<String> {
    // SAFETY: a live widget
    unsafe { borrowed(g::gtk_widget_get_name(w)) }.map(str::to_owned)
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

/// The button of the header whose tooltip is tip
fn button(tip: &str) -> *mut GtkWidget {
    for w in children(header()) {
        for c in children(w) {
            // SAFETY: a live widget
            if unsafe { gobject::g_type_check_instance_is_a(c.cast(), g::gtk_button_get_type()) } != 0 && tooltip(c).as_deref() == Some(tip) {
                return c;
            }
        }
    }
    null_mut()
}

fn named(name: &str) -> *mut GtkWidget {
    for w in children(header()) {
        if name_of(w).as_deref() == Some(name) {
            return w;
        }
        for c in children(w) {
            if name_of(c).as_deref() == Some(name) {
                return c;
            }
        }
    }
    null_mut()
}

fn label_text(w: *mut GtkWidget) -> String {
    // SAFETY: a live label
    unsafe { borrowed(g::gtk_label_get_text(w.cast())) }.unwrap().to_owned()
}

fn title_text() -> String {
    label_text(named("sidebar-title"))
}

fn tree_focused() -> bool {
    // SAFETY: the suite's window and AppData
    unsafe {
        let f = g::gtk_window_get_focus(WIN.get().cast());
        !f.is_null() && (f == (*app()).tree_view || g::gtk_widget_is_ancestor(f, (*app()).tree_view) != 0)
    }
}

fn icon_of(btn: *mut GtkWidget) -> String {
    // SAFETY: a live button; the text owned
    unsafe {
        let im = g::gtk_button_get_child(btn.cast());
        if im.is_null()
            || gobject::g_type_check_instance_is_a(im.cast(), g::gtk_image_get_type()) == 0
            || g::gtk_image_get_storage_type(im.cast()) != g::GTK_IMAGE_GICON
        {
            return String::new();
        }
        owned(gio::g_icon_to_string(g::gtk_image_get_gicon(im.cast()))).unwrap_or_default()
    }
}

/// A dialog shown on the window: its title kept, cancelled
unsafe extern "C" fn cancel_dialog(_data: gffi::gpointer) -> gffi::gboolean {
    // SAFETY: the window's widgets
    unsafe {
        for w in children(g::gtk_window_get_child(WIN.get().cast())) {
            if gobject::g_type_check_instance_is_a(w.cast(), app_dialog_get_type()) != 0 && g::gtk_widget_get_visible(w) != 0 {
                let mut l = w;
                while !l.is_null() && gobject::g_type_check_instance_is_a(l.cast(), g::gtk_label_get_type()) == 0 {
                    l = g::gtk_widget_get_first_child(l);
                }
                let t = if l.is_null() { "-".to_owned() } else { label_text(l) };
                DIALOG_TITLE.with(|d| *d.borrow_mut() = Some(t));
                app_dialog_response(w.cast(), APP_RESPONSE_CANCEL);
            }
        }
    }
    gffi::G_SOURCE_CONTINUE
}

fn show_view(view: c_int) {
    // SAFETY: the suite's AppData
    unsafe {
        explorer_set_view(app(), view);
        if view == SIDEBAR_VIEW_BOOKMARKS {
            bookmarks_refresh(app());
        } else if view == SIDEBAR_VIEW_NOTES {
            notes_refresh(app());
        } else if view == SIDEBAR_VIEW_REMOTE {
            remote_refresh(app());
        }
    }
    assert!(update(app()));
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn active(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_has_css_class(w, c"sidebar-icon-active".as_ptr()) != 0 }
}

fn clicked(w: *mut GtkWidget) {
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(w.cast(), c"clicked".as_ptr()) };
}

fn no_app() {
    if no_display() {
        return;
    }
    // SAFETY: NULL; the header released here
    unsafe {
        let lone: *mut GtkWidget = gobject::g_object_ref_sink(create_sidebar_header(null_mut()).cast()).cast();
        // The files bar shown, the games switch hidden, Explorer active
        let shown = children(lone).into_iter().filter(|w| visible(*w)).count();
        assert_eq!(shown, 2);
        let row = g::gtk_widget_get_first_child(lone);
        let files = g::gtk_widget_get_next_sibling(g::gtk_widget_get_first_child(row));
        assert!(active(files));
        assert!(!visible(g::gtk_widget_get_last_child(row)));
        assert!(!update(null_mut()));
        gobject::g_object_unref(lone.cast());
    }
}

fn views() {
    if no_display() {
        return;
    }
    setup();
    assert_eq!(title_text(), "EXPLORER");
    let r = root();
    let base = &r[r.rfind('/').unwrap() + 1..];
    let b = cstr(base);
    // SAFETY: a C string; the text owned
    let upper = unsafe { owned(gffi::g_utf8_strup(b.as_ptr(), -1)) }.unwrap();
    let section = format!("▾ {upper}");
    let sec = named("sidebar-section");
    assert_eq!(label_text(sec), section);
    assert_eq!(tooltip(sec), Some(r.clone()));
    assert!(visible(named("sidebar-files-toolbar")));
    assert!(!visible(named("sidebar-bm-toolbar")));

    const VIEWS: [(c_int, &str, &str, &str); 5] = [
        (SIDEBAR_VIEW_BOOKMARKS, "BOOKMARKS", "sidebar-bm-toolbar", "Bookmarks (Ctrl+A)"),
        (SIDEBAR_VIEW_NOTES, "NOTES", "sidebar-buf-toolbar", "Notes (Ctrl+U)"),
        (SIDEBAR_VIEW_REMOTE, "MACHINES", "sidebar-remote-toolbar", "Machines (Ctrl+Shift+R)"),
        (SIDEBAR_VIEW_GAMES, "GAMES", "sidebar-games-toolbar", "Games (Game Mode)"),
        (SIDEBAR_VIEW_FILES, "EXPLORER", "sidebar-files-toolbar", "Explorer (Ctrl+A)"),
    ];
    const BARS: [&str; 5] =
        ["sidebar-files-toolbar", "sidebar-bm-toolbar", "sidebar-buf-toolbar", "sidebar-remote-toolbar", "sidebar-games-toolbar"];
    for (i, (view, title, bar, switch_tip)) in VIEWS.iter().enumerate() {
        show_view(*view);
        assert_eq!(title_text(), *title);
        for b in BARS {
            assert_eq!(visible(named(b)), b == *bar);
        }
        assert!(active(button(switch_tip)));
        assert!(!active(button(if i == 0 { "Notes (Ctrl+U)" } else { "Bookmarks (Ctrl+A)" })));
    }
    // Hidden files, the games switch
    let hidden = button("Toggle Hidden Files (i / I)");
    // SAFETY: the suite's AppData
    unsafe {
        (*app()).show_hidden = 1;
        (*app()).game_mode_unlocked = 1;
    }
    assert!(update(app()));
    assert!(active(hidden));
    assert!(visible(button("Games (Game Mode)")));
    // SAFETY: the suite's AppData
    unsafe {
        (*app()).show_hidden = 0;
        (*app()).game_mode_unlocked = 0;
    }
    assert!(update(app()));
    assert!(!active(hidden));
    assert!(!visible(button("Games (Game Mode)")));
}

fn grab_entry() {
    // SAFETY: the suite's entry
    unsafe { g::gtk_widget_grab_focus(ENTRY.get()) };
}

fn view() -> c_int {
    // SAFETY: the suite's AppData
    unsafe { (*app()).sidebar_view }
}

fn dialog_title() -> Option<String> {
    DIALOG_TITLE.with(|d| d.borrow().clone())
}

/// A click whose dialog a timeout cancels
fn click_cancelled(tip: &str) {
    DIALOG_TITLE.with(|d| *d.borrow_mut() = None);
    // SAFETY: a source removed here
    unsafe {
        let id = gffi::g_timeout_add(20, Some(cancel_dialog), null_mut());
        clicked(button(tip));
        gffi::g_source_remove(id);
    }
}

fn clicks() {
    if no_display() {
        return;
    }
    setup();
    show_view(SIDEBAR_VIEW_FILES);
    // A click on the view shown: its list focused
    grab_entry();
    EVENTS.with(|e| e.borrow_mut().clear());
    clicked(button("Explorer (Ctrl+A)"));
    assert!(tree_focused());
    assert_eq!(events(), "");
    // Another view: switched to
    clicked(button("Notes (Ctrl+U)"));
    assert_eq!(view(), SIDEBAR_VIEW_NOTES);
    grab_entry();
    clicked(button("Notes (Ctrl+U)"));
    assert_eq!(view(), SIDEBAR_VIEW_NOTES);
    assert!(tree_focused());
    clicked(button("Bookmarks (Ctrl+A)"));
    assert_eq!(view(), SIDEBAR_VIEW_BOOKMARKS);
    clicked(button("Machines (Ctrl+Shift+R)"));
    assert_eq!(view(), SIDEBAR_VIEW_REMOTE);
    // Back to the files: both events
    EVENTS.with(|e| e.borrow_mut().clear());
    clicked(button("Explorer (Ctrl+A)"));
    assert_eq!(view(), SIDEBAR_VIEW_FILES);
    assert_eq!(events(), "[chrome][files]");
    // The title pressed: the list focused
    grab_entry();
    let title = named("sidebar-title");
    // SAFETY: the title's controllers (kept by it); pressed (gint, gdouble,
    // gdouble)
    unsafe {
        let ctl = g::gtk_widget_observe_controllers(title);
        for i in 0..gio::g_list_model_get_n_items(ctl) {
            let c = gio::g_list_model_get_item(ctl, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0 {
                gobject::g_signal_emit_by_name(c.cast(), c"pressed".as_ptr(), 1 as c_int, 1.0f64, 1.0f64);
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(ctl.cast());
    }
    assert!(tree_focused());
    // Hidden files toggled by its button
    // SAFETY: the suite's AppData
    let hidden = unsafe { (*app()).show_hidden };
    clicked(button("Toggle Hidden Files (i / I)"));
    // SAFETY: the suite's AppData
    assert_eq!(unsafe { (*app()).show_hidden }, (hidden == 0) as c_int);
    clicked(button("Toggle Hidden Files (i / I)"));
    // SAFETY: the suite's AppData
    assert_eq!(unsafe { (*app()).show_hidden }, hidden);
    // New Folder: its dialog (run by the click, cancelled from a timeout)
    click_cancelled("New Folder (Shift+A)");
    assert_eq!(dialog_title().as_deref(), Some("New Folder"));
    click_cancelled("New File (a)");
    assert_eq!(dialog_title().as_deref(), Some("New File"));
}

fn tree() -> *mut std::ffi::c_void {
    // SAFETY: the suite's AppData
    unsafe { (*app()).tree }
}

fn row_named(name: &str) -> *mut ExplorerRow {
    // SAFETY: the tree's root row and its children
    unsafe {
        let r = explorer_tree_get_root(tree().cast());
        for i in 0..explorer_row_n_children(r) {
            let c = explorer_row_child(r, i as c_uint);
            if borrowed((*c).name) == Some(name) {
                return c;
            }
        }
    }
    null_mut()
}

/// The collapse toggle of the files bar until it shows icon (a few seconds)
fn collapse_shows(icon: &str, tip: &str) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        // SAFETY: the files bar
        let btn = unsafe { g::gtk_widget_get_last_child(named("sidebar-files-toolbar")) };
        if icon_of(btn).contains(icon) && tooltip(btn).as_deref() == Some(tip) {
            return true;
        }
        if Instant::now() > end {
            return false;
        }
        // SAFETY: GTK initialized
        unsafe { gffi::g_main_context_iteration(null_mut(), 0) };
    }
}

fn wait_sub() -> *mut ExplorerRow {
    let end = Instant::now() + Duration::from_secs(10);
    let mut sub = row_named("sub");
    while sub.is_null() && Instant::now() < end {
        // SAFETY: GTK initialized
        unsafe { gffi::g_main_context_iteration(null_mut(), 0) };
        sub = row_named("sub");
    }
    sub
}

fn reload() {
    let r = cstr(&root());
    // SAFETY: the suite's AppData, a C string
    unsafe { reload_directory(app(), r.as_ptr()) };
}

fn collapse() {
    if no_display() {
        return;
    }
    setup();
    show_view(SIDEBAR_VIEW_FILES);
    reload();
    assert!(collapse_shows("pan-down", "Expand All Folders"));
    let sub = wait_sub();
    assert!(!sub.is_null());
    // SAFETY (the calls of the case): the suite's tree and widgets
    unsafe {
        explorer_tree_set_expanded(tree().cast(), sub.cast(), 1);
        assert!(collapse_shows("pan-up", "Collapse All Folders"));
        // Its click collapses them all
        clicked(g::gtk_widget_get_last_child(named("sidebar-files-toolbar")));
        assert!(collapse_shows("pan-down", "Expand All Folders"));
        // A new model (workspace switch): followed
        let saved = explorer_tree_swap_state(tree().cast(), null_mut());
        reload();
        let sub = wait_sub();
        assert!(!sub.is_null());
        explorer_tree_set_expanded(tree().cast(), sub.cast(), 1);
        assert!(collapse_shows("pan-up", "Collapse All Folders"));
        explorer_tree_state_free(explorer_tree_swap_state(tree().cast(), saved));
        reload();
        assert!(collapse_shows("pan-down", "Expand All Folders"));
        // The other bars' tooltips
        assert_eq!(tooltip(g::gtk_widget_get_last_child(named("sidebar-bm-toolbar"))).as_deref(), Some("Expand All Bookmark Folders"));
        assert_eq!(
            tooltip(g::gtk_widget_get_last_child(named("sidebar-buf-toolbar"))).as_deref(),
            Some("Collapse All Notebooks") // the notes' first notebook is open
        );
    }
}

fn free() {
    if no_display() {
        return;
    }
    setup();
    // Made again: the new widgets are updated
    // SAFETY: the suite's AppData and header
    unsafe {
        g::gtk_box_remove((*app()).left_vbox.cast(), header());
        let header = create_sidebar_header(app());
        HEADER.set(header);
        g::gtk_box_prepend((*app()).left_vbox.cast(), header);
    }
    show_view(SIDEBAR_VIEW_NOTES);
    assert_eq!(title_text(), "NOTES");
    show_view(SIDEBAR_VIEW_FILES);
    // SAFETY: the suite's AppData
    unsafe {
        sidebar_free(app());
        assert!((*app()).sidebar_header.is_null());
    }
    assert!(!update(app()));
}
