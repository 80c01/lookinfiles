//! help: the cheat sheet lists the keys of the global mode under their
//! sections, filters them by every word of the filter field (section, key
//! or description), says when none matches; toggle_help_panel() shows it
//! with every key again, keeps the explorer width, gives the focus back to
//! the explorer or the viewer; its keys: ? and Escape close, the search key
//! of the mode goes to the filter field, Escape or Enter there back to the
//! panel. Needs a display: skipped without one.

use lookin::core::app_types::app_static;
use lookin::core::app_types::App;
use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, setenv, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::chrome::help::{create_help_panel, toggle_help_panel};
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use lookin::core::app_types::AppData;
use lookin::editor::editor_defs::{EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use std::cell::Cell;
use std::ffi::{c_int, c_uint};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "help",
    display: true,
    cases: &[("sheet", sheet_case), ("toggle", toggle), ("vim_keys", vim_keys)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
}

thread_local! {
    static LAYOUT_EVENTS: Cell<u32> = const { Cell::new(0) };
    static REBUILT_EVENTS: Cell<u32> = const { Cell::new(0) };
}

fn on_layout(_app: App) {
    LAYOUT_EVENTS.set(LAYOUT_EVENTS.get() + 1);
}

fn on_rebuilt(_app: App) {
    REBUILT_EVENTS.set(REBUILT_EVENTS.get() + 1);
}

fn settle() {
    let end = Instant::now() + Duration::from_millis(100);
    while Instant::now() < end {
        crate::support::iterate(false);
    }
}

fn world_new(mode: c_int) -> World {
    // SAFETY: a zeroed AppData (as g_new0) with the widgets help uses; GTK
    // initialized
    unsafe {
        let app = crate::support::app::app_new();
        LAYOUT_EVENTS.set(0);
        REBUILT_EVENTS.set(0);
        app_events_subscribe(app_static(app), APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
        app_events_subscribe(app_static(app), APP_EVENT_LAYOUT_REBUILT, Some(on_rebuilt));
        let a = &mut *app;
        a.num_workspaces.set(1);
        a.workspaces[0].main_frac.set(0.3);
        a.default_editor_mode.set(mode);
        let items = [c"a".as_ptr(), c"b".as_ptr(), null()];
        let rows = g::gtk_string_list_new(items.as_ptr());
        a.tree_view.set_ptr(g::gtk_list_view_new(g::gtk_single_selection_new(rows.cast()).cast(), g::gtk_signal_list_item_factory_new()));
        g::gtk_widget_set_focusable(a.tree_view.ptr(), 1);
        a.left_vbox.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_widget_set_size_request(a.left_vbox.ptr(), 100, -1);
        g::gtk_box_append(a.left_vbox.ptr().cast(), a.tree_view.ptr());
        a.text_view.set_ptr(g::gtk_text_view_new());
        a.viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_box_append(a.viewer_box.ptr().cast(), a.text_view.ptr());
        a.main_paned.set_ptr(g::gtk_paned_new(g::GTK_ORIENTATION_HORIZONTAL));
        g::gtk_paned_set_start_child(a.main_paned.ptr().cast(), a.left_vbox.ptr());
        g::gtk_paned_set_end_child(a.main_paned.ptr().cast(), a.viewer_box.ptr());
        g::gtk_widget_set_hexpand(a.main_paned.ptr(), 1);
        a.workspace_hbox.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0));
        // A field first: where GTK would put the focus left by the panel
        g::gtk_box_append(a.workspace_hbox.ptr().cast(), g::gtk_entry_new());
        g::gtk_box_append(a.workspace_hbox.ptr().cast(), a.main_paned.ptr());
        create_help_panel(null_mut(), app);
        g::gtk_box_append(a.workspace_hbox.ptr().cast(), a.help_window.ptr());
        let win = display::window(a.workspace_hbox.ptr());
        g::gtk_window_set_default_size(win.cast(), 1000, 700);
        a.window.set_ptr(win.cast());
        g::gtk_paned_set_position(a.main_paned.ptr().cast(), 400);
        settle();
        World { app, win }
    }
}

fn world_free(w: &World) {
    // SAFETY: the world's window and AppData
    unsafe {
        g::gtk_window_destroy(w.win.cast());
        settle();
        app_events_free(app_static(w.app));
    }
}

fn is_a(w: *mut GtkWidget, t: gffi::GType) -> bool {
    // SAFETY: a live widget
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn find_type(root: *mut GtkWidget, t: gffi::GType) -> *mut GtkWidget {
    if is_a(root, t) {
        return root;
    }
    // SAFETY: the children of a live widget
    unsafe {
        let mut c = g::gtk_widget_get_first_child(root);
        while !c.is_null() {
            let f = find_type(c, t);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn help(app: *mut AppData) -> *mut GtkWidget {
    // SAFETY: the world's AppData
    unsafe { (*app).help_window.ptr() }
}

/// The grid's labels, one per line (sections marked with #)
fn sheet(app: *mut AppData) -> String {
    // SAFETY: a GTK type
    let grid = find_type(help(app), unsafe { g::gtk_grid_get_type() });
    let mut s = String::new();
    // SAFETY: the grid's labels
    unsafe {
        let mut c = g::gtk_widget_get_first_child(grid);
        while !c.is_null() {
            let mark = if g::gtk_widget_has_css_class(c, c"help-section".as_ptr()) != 0 { "# " } else { "" };
            s.push_str(&format!("{mark}{}\n", borrowed(g::gtk_label_get_text(c.cast())).unwrap()));
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    s
}

fn count_lines(text: &str, prefix: &str) -> usize {
    text.lines().filter(|l| l.starts_with(prefix)).count()
}

fn filter(app: *mut AppData, text: &str) {
    // SAFETY: a GTK type
    let e = find_type(help(app), unsafe { g::gtk_search_entry_get_type() });
    let t = cstr(text);
    // SAFETY: the panel's search entry
    unsafe {
        g::gtk_editable_set_text(e.cast(), t.as_ptr());
        gobject::g_signal_emit_by_name(e.cast(), c"search-changed".as_ptr());
    }
}

fn press(app: *mut AppData, key: c_int, mods: c_uint) -> bool {
    let mut handled: gffi::gboolean = 0;
    // SAFETY: the panel's key controller; key-pressed (guint, guint,
    // GdkModifierType) returns a gboolean
    unsafe {
        let ctls = g::gtk_widget_observe_controllers(help(app));
        let mut c: gffi::gpointer = null_mut();
        let mut k = 0;
        while k < gio::g_list_model_get_n_items(ctls) && c.is_null() {
            let x = gio::g_list_model_get_item(ctls, k);
            if gobject::g_type_check_instance_is_a(x.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                c = x;
            }
            gobject::g_object_unref(x.cast());
            k += 1;
        }
        gobject::g_object_unref(ctls.cast());
        gobject::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), key as c_uint, 0 as c_uint, mods, &mut handled);
    }
    settle();
    handled != 0
}

fn focus(w: &World) -> *mut GtkWidget {
    // SAFETY: the world's window
    unsafe { g::gtk_window_get_focus(w.win.cast()) }
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn within(f: *mut GtkWidget, w: *mut GtkWidget) -> bool {
    // SAFETY: f NULL or a widget, w a widget
    f == w || (!f.is_null() && unsafe { g::gtk_widget_is_ancestor(f, w) } != 0)
}

fn sheet_case() {
    if no_display() {
        return;
    }
    let w = world_new(EDITOR_MODE_VIM);
    let app = w.app;
    // SAFETY (the calls of the case): the world's AppData and widgets
    unsafe {
        // The header's title, after its icon
        let title = g::gtk_widget_get_next_sibling(g::gtk_widget_get_first_child(g::gtk_widget_get_first_child(help(app))));
        assert_eq!(borrowed(g::gtk_label_get_label(title.cast())), Some("<b>Keyboard Shortcuts</b> (Vim mode)"));
        let all = sheet(app);
        assert!(all.starts_with("# Explorer panel\nDown / Up\nMove down / up\nj / k\nMove down / up\n"));
        assert!(!all.contains("\nC-n / C-p\n"));
        assert!(all.contains("\nEnter / Double-click\n"));
        assert!(all.ends_with("Ctrl+Q\nQuit\n"));
        let sections = count_lines(&all, "# ");
        assert!(sections >= 8);
        // Every word, in any field, case and accents ignored
        filter(app, "  EXPLORER  page ");
        let some = sheet(app);
        assert_eq!(some, "# Explorer panel\nPage Down / Page Up\nPage down / up\nCtrl+F / Ctrl+B\nPage down / up\n");
        filter(app, "zzzz qqq");
        let none = sheet(app);
        assert_eq!(none, "No shortcut holds every word of the filter\n");
        // Emacs: its keys, the title says so once shown again
        (*app).default_editor_mode.set(EDITOR_MODE_ORGMODE);
        toggle_help_panel(app);
        settle();
        assert!(visible(help(app)));
        assert_eq!(borrowed(g::gtk_label_get_label(title.cast())), Some("<b>Keyboard Shortcuts</b> (Emacs mode)"));
        let e = find_type(help(app), g::gtk_search_entry_get_type());
        assert_eq!(borrowed(g::gtk_editable_get_text(e.cast())), Some(""));
        let all = sheet(app);
        assert!(all.contains("\nC-n / C-p\n"));
        assert!(!all.contains("\nj / k\n"));
    }
    world_free(&w);
}

fn toggle() {
    if no_display() {
        return;
    }
    let w = world_new(EDITOR_MODE_NOTEPAD);
    let app = w.app;
    // SAFETY (the calls of the case): the world's AppData and widgets
    unsafe {
        toggle_help_panel(null_mut());
        assert!(!visible(help(app)));
        toggle_help_panel(app);
        settle();
        assert!(visible(help(app)));
        assert_eq!(LAYOUT_EVENTS.get(), 1);
        assert_eq!(REBUILT_EVENTS.get(), 1);
        assert!(((&(*app).workspaces)[0].main_frac.get() - 0.4).abs() <= 0.01);
        assert!(focus(&w) == help(app));
        // Ctrl+F: the filter field; Enter there: back to the panel
        assert!(press(app, gdk::GDK_KEY_f, gdk::GDK_CONTROL_MASK));
        let e = find_type(help(app), g::gtk_search_entry_get_type());
        assert!(within(focus(&w), e));
        assert!(!press(app, gdk::GDK_KEY_question, 0)); // typed into the field
        assert!(press(app, gdk::GDK_KEY_Return, 0));
        assert!(focus(&w) == help(app));
        // / is not the search key of Notepad
        assert!(!press(app, gdk::GDK_KEY_slash, 0));
        assert!(!press(app, gdk::GDK_KEY_a, 0));
        // ?: closed, the focus to the explorer
        assert!(press(app, gdk::GDK_KEY_question, 0));
        assert!(!visible(help(app)));
        assert!(within(focus(&w), (*app).tree_view.ptr()));
        // Explorer hidden: the focus to the viewer, on Escape
        g::gtk_widget_set_visible((*app).left_vbox.ptr(), 0);
        toggle_help_panel(app);
        settle();
        assert!(press(app, gdk::GDK_KEY_Escape, 0));
        assert!(!visible(help(app)));
        assert!(focus(&w) == (*app).text_view.ptr());
        // The close button
        toggle_help_panel(app);
        settle();
        gobject::g_signal_emit_by_name(find_type(help(app), g::gtk_button_get_type()).cast(), c"clicked".as_ptr());
        settle();
        assert!(!visible(help(app)));
    }
    world_free(&w);
}

fn vim_keys() {
    if no_display() {
        return;
    }
    let w = world_new(EDITOR_MODE_VIM);
    let app = w.app;
    // SAFETY: the world's AppData
    unsafe { toggle_help_panel(app) };
    settle();
    assert!(press(app, gdk::GDK_KEY_slash, 0));
    // SAFETY: a GTK type
    let e = find_type(help(app), unsafe { g::gtk_search_entry_get_type() });
    assert!(within(focus(&w), e));
    assert!(press(app, gdk::GDK_KEY_Escape, 0));
    assert!(visible(help(app)));
    // Keypad Enter in the field: back to the panel too
    assert!(press(app, gdk::GDK_KEY_slash, 0));
    assert!(press(app, gdk::GDK_KEY_KP_Enter, 0));
    assert!(focus(&w) == help(app));
    assert!(press(app, gdk::GDK_KEY_Escape, 0));
    assert!(!visible(help(app)));
    world_free(&w);
}
