//! panels: the navigation style of each mode, the explorer's default width,
//! the workspace width and its fallbacks, the focused-panel and
//! focused-notebook highlights (the notebook of the editor focused last;
//! one out of the list ignored), a handle drag (pressed on the separator:
//! the size badge, the fraction recorded into the workspace, the layout
//! events; released: the badge hidden) and the fraction of another paned
//! kept on it. The drag is told through the click gesture's signals. Needs
//! a display: skipped without one.

use lookin::core::app_types::app_static;
use lookin::core::app_types::App;
use crate::support::display::{self, no_display};
use crate::support::{borrowed, Suite};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkGesture, GtkWidget};
use gtk4::gio::ffi as gio;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_LAYOUT_CHANGED};
use lookin::core::app_types::AppData;
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use lookin::widgets::panels::*;
use std::cell::Cell;
use std::ffi::{c_int, c_uint};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "panels",
    display: true,
    cases: &[("nav_style", nav_style), ("width", width), ("highlight", highlight), ("drag", drag)],
    ..Suite::BASE
};

// NavStyle (nav_keys.rs)
use lookin::explorer::nav_keys::{NAV_STYLE_EMACS, NAV_STYLE_NOTEPAD, NAV_STYLE_VIM};

thread_local! {
    static EMITS: Cell<c_uint> = const { Cell::new(0) };
}

fn emits() -> c_uint {
    EMITS.with(|e| e.get())
}

fn on_layout(_app: App) {
    EMITS.with(|e| e.set(e.get() + 1));
}

/// AppData app = {0}
fn zeroed_app() -> *mut AppData {
    crate::support::app::app_new()
}

fn css(w: *mut GtkWidget, class: &std::ffi::CStr) -> bool {
    // SAFETY: a live widget, a C string
    unsafe { g::gtk_widget_has_css_class(w, class.as_ptr()) != 0 }
}

fn nav_style() {
    let app = zeroed_app();
    // SAFETY (the calls of the case): the zeroed AppData of the case
    unsafe {
        (*app).default_editor_mode.set(EDITOR_MODE_VIM);
        assert_eq!(app_nav_style(app_static(app)), NAV_STYLE_VIM);
        (*app).default_editor_mode.set(EDITOR_MODE_EMACS);
        assert_eq!(app_nav_style(app_static(app)), NAV_STYLE_EMACS);
        (*app).default_editor_mode.set(EDITOR_MODE_ORGMODE);
        assert_eq!(app_nav_style(app_static(app)), NAV_STYLE_EMACS);
        (*app).default_editor_mode.set(9);
        assert_eq!(app_nav_style(app_static(app)), NAV_STYLE_NOTEPAD);
        assert_eq!(explorer_default_width(app_static(app)), 0);
        assert!(!panels_resizing(app_static(app)));
        panels_free(app_static(app));
    }
}

fn render(w: *mut GtkWidget) {
    // SAFETY: a mapped widget
    drop(unsafe { display::render(w) });
}

fn width() {
    if no_display() {
        return;
    }
    let app = zeroed_app();
    // SAFETY (the calls of the case): the AppData and widgets of the case
    unsafe {
        assert_eq!(workspace_width(app_static(app)), 0);
        // Not laid out: the main paned (0) and a help panel shown but not
        // measured yet (400)
        (*app).main_paned.set_ptr(gobject::g_object_ref_sink(g::gtk_paned_new(g::GTK_ORIENTATION_HORIZONTAL).cast()).cast());
        (*app).help_window.set_ptr(gobject::g_object_ref_sink(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0).cast()).cast());
        assert_eq!(workspace_width(app_static(app)), 400);
        g::gtk_widget_set_visible((*app).help_window.ptr(), 0);
        assert_eq!(workspace_width(app_static(app)), 0);
        // Laid out: the workspace box first
        (*app).workspace_hbox.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0));
        g::gtk_widget_set_size_request((*app).workspace_hbox.ptr(), 500, 100);
        let win = display::window((*app).workspace_hbox.ptr());
        render((*app).workspace_hbox.ptr());
        assert_eq!(workspace_width(app_static(app)), g::gtk_widget_get_width((*app).workspace_hbox.ptr()));
        assert!(workspace_width(app_static(app)) >= 500);
        // Too narrow: the window
        g::gtk_widget_set_size_request((*app).workspace_hbox.ptr(), 40, 100);
        g::gtk_window_set_default_size(win.cast(), 40, 100);
        render((*app).workspace_hbox.ptr());
        (*app).window.set_ptr(win.cast());
        if g::gtk_widget_get_width((*app).workspace_hbox.ptr()) <= 60 && g::gtk_widget_get_width(win) > 60 {
            assert_eq!(workspace_width(app_static(app)), g::gtk_widget_get_width(win));
        }
        g::gtk_window_destroy(win.cast());
        gobject::g_object_unref((*app).main_paned.ptr().cast());
        gobject::g_object_unref((*app).help_window.ptr().cast());
    }
}

/// A field in a new notebook page
fn page(nb: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a notebook
    unsafe {
        let e = g::gtk_entry_new();
        g::gtk_notebook_append_page(nb.cast(), e, null_mut());
        e
    }
}

fn highlight() {
    if no_display() {
        return;
    }
    let app = zeroed_app();
    // SAFETY (the calls of the case): the AppData and widgets of the case
    unsafe {
        (*app).left_vbox.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        let left_field = g::gtk_entry_new();
        g::gtk_box_append((*app).left_vbox.ptr().cast(), left_field);
        (*app).editor_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        let editor_button = g::gtk_button_new_with_label(c"x".as_ptr());
        g::gtk_box_append((*app).editor_box.ptr().cast(), editor_button);
        let nb_a = g::gtk_notebook_new();
        let nb_b = g::gtk_notebook_new();
        let _field_a = page(nb_a);
        let field_b = page(nb_b);
        g::gtk_box_append((*app).editor_box.ptr().cast(), nb_a);
        g::gtk_box_append((*app).editor_box.ptr().cast(), nb_b);
        let top = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_box_append(top.cast(), (*app).left_vbox.ptr());
        g::gtk_box_append(top.cast(), (*app).editor_box.ptr());
        let outside = g::gtk_entry_new();
        g::gtk_box_append(top.cast(), outside);
        let win = display::window(top);
        (*app).window.set_ptr(win.cast());

        g::gtk_widget_grab_focus(field_b);
        assert!(update_active_panel_highlight(app_static(app)) != 0);
        assert!(css((*app).editor_box.ptr(), c"panel-focused"));
        assert!(css(nb_b, c"notebook-focused"));
        assert!(!css(nb_a, c"notebook-focused"));
        // The same panel: FALSE
        assert!(update_active_panel_highlight(app_static(app)) == 0);
        // Another panel
        g::gtk_widget_grab_focus(left_field);
        assert!(update_active_panel_highlight(app_static(app)) != 0);
        assert!(css((*app).left_vbox.ptr(), c"panel-focused"));
        assert!(!css((*app).editor_box.ptr(), c"panel-focused"));
        assert!(!css(nb_b, c"notebook-focused"));

        // Focus in the panel outside the notebooks: the notebook of the editor
        // focused last, when it is in the list, else the first one
        let tab = crate::support::editor::tab_new(std::ptr::null_mut(), None);
        (*tab).container.set_ptr(field_b);
        // (a tab no list owns is no last focused tab)
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(tab)));
        assert!(crate::support::editor::raw((*app).last_focused()).is_null());
        g::gtk_widget_grab_focus(editor_button);
        assert!(update_active_panel_highlight(app_static(app)) != 0);
        assert!(css(nb_a, c"notebook-focused"));
        assert!(!css(nb_b, c"notebook-focused"));
        crate::support::editor::list_set(&(*app).editors, &[tab]);
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(tab)));
        assert!(update_active_panel_highlight(app_static(app)) == 0);
        assert!(css(nb_b, c"notebook-focused"));
        assert!(!css(nb_a, c"notebook-focused"));
        // The last editor's notebook in another panel: the first one of this
        // panel
        let nb_left = g::gtk_notebook_new();
        let field_left = page(nb_left);
        g::gtk_box_append((*app).left_vbox.ptr().cast(), nb_left);
        (*tab).container.set_ptr(field_left);
        assert!(update_active_panel_highlight(app_static(app)) == 0);
        assert!(css(nb_a, c"notebook-focused"));
        assert!(!css(nb_left, c"notebook-focused"));
        (*tab).container.set_ptr(field_b);
        assert!(update_active_panel_highlight(app_static(app)) == 0);
        assert!(css(nb_b, c"notebook-focused"));

        // Outside every panel
        g::gtk_widget_grab_focus(outside);
        assert!(update_active_panel_highlight(app_static(app)) != 0);
        assert!(!css((*app).editor_box.ptr(), c"panel-focused"));
        assert!(!css(nb_b, c"notebook-focused"));
        assert!(update_active_panel_highlight(app_static(app)) == 0);
        (*app).editors.borrow_mut().clear();
        g::gtk_window_destroy(win.cast());
        panels_free(app_static(app));
        assert!(!panels_has_state(app_static(app)));
        crate::support::editor::tab_free(tab);
    }
}

fn click_of(w: *mut GtkWidget) -> *mut GtkGesture {
    // SAFETY: a live widget; the list and its items unreferenced here (the
    // widget keeps the gesture)
    unsafe {
        let list = g::gtk_widget_observe_controllers(w);
        let mut found: *mut GtkGesture = null_mut();
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0 && found.is_null() {
                found = c.cast();
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
        found
    }
}

/// The badge: the overlay's child named dim-window
fn badge(overlay: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: the children of a live widget
    unsafe {
        let mut c = g::gtk_widget_get_first_child(overlay);
        while !c.is_null() {
            if borrowed(g::gtk_widget_get_name(c)) == Some("dim-window") {
                return c;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn sized(w: c_int) -> *mut GtkWidget {
    // SAFETY: GTK initialized
    unsafe {
        let b = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_widget_set_size_request(b, w, 200);
        g::gtk_widget_set_hexpand(b, 1);
        b
    }
}

fn emit_click(click: *mut GtkGesture, signal: &std::ffi::CStr, x: f64, y: f64) {
    // SAFETY: a click gesture; its pressed / released signals take
    // (gint, gdouble, gdouble)
    unsafe { gobject::g_signal_emit_by_name(click.cast(), signal.as_ptr(), 1 as c_int, x, y) };
}

fn drag() {
    if no_display() {
        return;
    }
    let app = zeroed_app();
    EMITS.with(|e| e.set(0));
    // SAFETY (the calls of the case): the AppData and widgets of the case
    unsafe {
        app_events_subscribe(app_static(app), APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
        (*app).num_workspaces.set(1);
        (*app).current_ws.set(0);
        let ws = &mut (&mut (*app).workspaces)[0] as *mut lookin::core::app_types::VirtualLayout;
        (*ws).files_vis.set(true);
        (*ws).preview_vis.set(true);
        (*app).left_vbox.set_ptr(sized(100));
        (*app).main_paned.set_ptr(g::gtk_paned_new(g::GTK_ORIENTATION_HORIZONTAL));
        let other = g::gtk_paned_new(g::GTK_ORIENTATION_HORIZONTAL);
        g::gtk_paned_set_start_child(other.cast(), sized(50));
        g::gtk_paned_set_end_child(other.cast(), sized(50));
        g::gtk_paned_set_start_child((*app).main_paned.ptr().cast(), (*app).left_vbox.ptr());
        g::gtk_paned_set_end_child((*app).main_paned.ptr().cast(), other);
        (*app).workspace_hbox.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0));
        g::gtk_box_append((*app).workspace_hbox.ptr().cast(), (*app).main_paned.ptr());
        g::gtk_widget_set_hexpand((*app).main_paned.ptr(), 1);
        g::gtk_widget_set_size_request((*app).workspace_hbox.ptr(), 600, 200);
        let overlay = g::gtk_overlay_new();
        g::gtk_overlay_set_child(overlay.cast(), (*app).workspace_hbox.ptr());
        panels_size_popup_attach(app_static(app), overlay.cast());
        for p in [(*app).main_paned.ptr(), other] {
            let p: gtk4::Paned = glib::translate::from_glib_none(p.cast::<g::GtkPaned>());
            wire_paned_controllers(&p, app_static(app));
        }
        assert!(g::gtk_paned_get_wide_handle((*app).main_paned.ptr().cast()) != 0);
        let win = display::window(overlay);
        (*app).window.set_ptr(win.cast());
        g::gtk_paned_set_position((*app).main_paned.ptr().cast(), 200);
        render(overlay);
        // Not dragging: a position set by the program is not recorded
        assert_eq!((*ws).main_frac.get(), 0.0);
        assert_eq!(emits(), 0);

        // Pressed on the separator: dragging, the badge shown
        let click = click_of((*app).main_paned.ptr());
        assert!(!click.is_null());
        let x = (g::gtk_paned_get_position((*app).main_paned.ptr().cast()) + 2) as f64;
        emit_click(click, c"pressed", x, 100.0);
        assert!(panels_resizing(app_static(app)));
        let b = badge(overlay);
        assert!(!b.is_null());
        assert!(g::gtk_widget_get_visible(b) != 0);
        let text = borrowed(g::gtk_label_get_text(g::gtk_widget_get_first_child(b).cast())).unwrap();
        assert!(text.contains("\u{d7}"));
        assert!(text.contains("  |  "));
        // Moved: the share recorded, a layout event
        g::gtk_paned_set_position((*app).main_paned.ptr().cast(), 300);
        let total = workspace_width(app_static(app));
        assert!(((*ws).main_frac.get() - 300.0 / total as f64).abs() <= 1e-9);
        assert_eq!(emits(), 1);
        // Kept 5 % from the edges
        g::gtk_paned_set_position((*app).main_paned.ptr().cast(), 1);
        assert_eq!((*ws).main_frac.get(), 0.05);
        // Released: no longer dragging, the badge hidden
        emit_click(click, c"released", x, 100.0);
        assert!(!panels_resizing(app_static(app)));
        assert!(g::gtk_widget_get_visible(b) == 0);
        let after = emits();
        g::gtk_paned_set_position((*app).main_paned.ptr().cast(), 250);
        assert_eq!(emits(), after);

        // Pressed far from the separator: no drag
        emit_click(click, c"pressed", 590.0, 100.0);
        assert!(!panels_resizing(app_static(app)));

        // Another paned: its share kept on it
        render(overlay);
        let click2 = click_of(other);
        let x2 = (g::gtk_paned_get_position(other.cast()) + 2) as f64;
        emit_click(click2, c"pressed", x2, 100.0);
        assert!(panels_resizing(app_static(app)));
        let len = g::gtk_widget_get_width(other);
        g::gtk_paned_set_position(other.cast(), len / 4);
        let frac = gobject::g_object_get_data(other.cast(), c"term-paned-frac".as_ptr()) as *const f64;
        assert!(!frac.is_null());
        assert!((*frac - (len / 4) as f64 / len as f64).abs() <= 1e-9);
        emit_click(click2, c"released", x2, 100.0);

        g::gtk_window_destroy(win.cast());
        panels_free(app_static(app));
        app_events_free(app_static(app));
    }
}
