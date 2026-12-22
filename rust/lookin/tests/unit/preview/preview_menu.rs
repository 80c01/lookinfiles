//! Unit tests of preview_menu (rust/lookin/src/preview/preview_menu.rs): the
//! right-click menu of the Preview tab title lists only what applies (Copy
//! Name, Copy Git Relative Path in a work tree, Copy Path, Copy Value Path,
//! Tagbar and Minimap toggles with their check marks), its rows act and
//! close it; nothing is shown when nothing applies; a page without a tab
//! label gets none. Needs a display: skipped without one.

use lookin::core::app_types::app_static;
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, iterate, setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_types::AppData;
use lookin::preview::preview_doc::PreviewDoc;
use lookin::preview::preview_location::preview_location_shown;
use lookin::preview::preview_menu::preview_menu_attach;
use lookin::preview::preview_state::preview_state_set_file;
use lookin::preview::preview_tagbar::{preview_tagbar_shown, preview_tagbar_wrap};
use lookin::widgets::minimap::{minimap_viewer_enabled, minimap_viewer_new};
use std::ffi::{c_char, c_int, c_uint};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "preview_menu",
    display: true,
    cases: &[("items", items), ("some_items", some_items), ("no_label", no_label)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

type W = *mut g::GtkWidget;

struct Fixture {
    app: *mut AppData,
    win: W,
    label: W,
}

fn spin() {
    for _ in 0..50 {
        iterate(false);
    }
}

fn is_a(w: *mut std::ffi::c_void, t: glib::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

/// The app is kept (leaked), as the C test did
fn setup(minimap: bool) -> Fixture {
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
    let f = unsafe {
        let app: *mut AppData = crate::support::app::app_new();
        let win = g::gtk_window_new();
        (*app).window.set_ptr(win.cast());
        g::gtk_window_set_default_size(win.cast(), 600, 400);
        crate::support::app::with_notebook(app);
        (*app).text_view.set_ptr(g::gtk_text_view_new());
        (*app).buffer.set_ptr(g::gtk_text_view_get_buffer((*app).text_view.ptr().cast()));
        let sw = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(sw.cast(), (*app).text_view.ptr());
        let page = preview_tagbar_wrap(app_static(app), sw, (*app).text_view.ptr());
        let label = g::gtk_label_new(c"Preview".as_ptr());
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), page, label);
        g::gtk_window_set_child(win.cast(), (*app).notebook.ptr());
        if minimap {
            minimap_viewer_new(app_static(app));
        }
        g::gtk_window_present(win.cast());
        Fixture { app, win, label }
    };
    spin();
    preview_menu_attach(app_static(f.app));
    f
}

fn teardown(f: Fixture) {
    // SAFETY: the fixture's window
    unsafe { g::gtk_window_destroy(f.win.cast()) };
    spin();
}

fn gesture_of(label: W) -> *mut g::GtkGesture {
    let mut found: *mut g::GtkGesture = null_mut();
    // SAFETY: a live widget; the list and items released here, the gesture kept by the widget
    unsafe {
        let list = g::gtk_widget_observe_controllers(label);
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i);
            if is_a(c.cast(), g::gtk_gesture_click_get_type()) {
                found = c.cast();
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
    }
    found
}

fn popover_of(f: &Fixture) -> W {
    // SAFETY: a live widget and its children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(f.label);
        while !c.is_null() {
            if is_a(c.cast(), g::gtk_popover_get_type()) {
                return c;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

/// Right click on the label: TRUE when a menu shows
fn right_click(f: &Fixture) -> bool {
    let gesture = gesture_of(f.label);
    assert!(!gesture.is_null());
    // SAFETY: the label's gesture and popover
    unsafe {
        assert_eq!(g::gtk_gesture_single_get_button(gesture.cast()), gdk::GDK_BUTTON_SECONDARY as c_uint);
        let before = popover_of(f);
        if !before.is_null() {
            g::gtk_popover_popdown(before.cast());
        }
        spin();
        gobject::g_signal_emit_by_name(gesture.cast(), c"pressed".as_ptr(), 1 as c_int, 5.0f64, 5.0f64);
        spin();
        let pop = popover_of(f);
        !pop.is_null() && g::gtk_widget_get_visible(pop) != 0
    }
}

fn collect(w: W, buttons: &mut Vec<W>, rows: &mut String) {
    // SAFETY: a live widget and its children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            if is_a(c.cast(), g::gtk_separator_get_type()) {
                rows.push_str("|---");
            } else if is_a(c.cast(), g::gtk_button_get_type()) {
                buttons.push(c);
                rows.push('|');
                let row = g::gtk_button_get_child(c.cast());
                let mut r = g::gtk_widget_get_first_child(row);
                while !r.is_null() {
                    if is_a(r.cast(), g::gtk_label_get_type()) {
                        let badge = g::gtk_widget_has_css_class(r, c"shortcut-badge".as_ptr()) != 0;
                        rows.push_str(if badge { " key " } else { "" });
                        rows.push_str(borrowed(g::gtk_label_get_text(r.cast())).unwrap());
                    } else {
                        rows.push_str(if g::gtk_widget_get_opacity(r) > 0.5 { "[x] " } else { "[ ] " });
                    }
                    r = g::gtk_widget_get_next_sibling(r);
                }
            } else {
                collect(c, buttons, rows);
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

/// The menu's rows ("|Copy Name|---|[x] Tagbar key o"...)
fn rows_of(f: &Fixture, buttons: &mut Vec<W>) -> String {
    let pop = popover_of(f);
    if pop.is_null() {
        return "(none)".to_owned();
    }
    let mut rows = String::new();
    collect(pop, buttons, &mut rows);
    rows
}

fn button_named(buttons: &[W], name: &str) -> W {
    for &b in buttons {
        // SAFETY: live buttons and their children
        unsafe {
            let row = g::gtk_button_get_child(b.cast());
            let mut r = g::gtk_widget_get_first_child(row);
            while !r.is_null() {
                if is_a(r.cast(), g::gtk_label_get_type()) && borrowed(g::gtk_label_get_text(r.cast())) == Some(name) {
                    return b;
                }
                r = g::gtk_widget_get_next_sibling(r);
            }
        }
    }
    unreachable!("no row {name}");
}

fn clipboard_text(f: &Fixture) -> String {
    // SAFETY: the window's clipboard; a GValue initialized and unset here
    unsafe {
        let p = gdk::gdk_clipboard_get_content(g::gtk_widget_get_clipboard(f.win));
        if p.is_null() {
            return "(none)".to_owned();
        }
        let mut v: gobject::GValue = std::mem::zeroed();
        gobject::g_value_init(&mut v, gobject::G_TYPE_STRING);
        let out = if gdk::gdk_content_provider_get_value(p, &mut v, null_mut()) != 0 {
            borrowed(gobject::g_value_get_string(&v)).unwrap_or("").to_owned()
        } else {
            "(?)".to_owned()
        };
        gobject::g_value_unset(&mut v);
        out
    }
}

fn click_row(f: &Fixture, name: &str) {
    let mut buttons = Vec::new();
    rows_of(f, &mut buttons);
    let pop = popover_of(f);
    // SAFETY: a live button and popover
    unsafe {
        gobject::g_signal_emit_by_name(button_named(&buttons, name).cast(), c"clicked".as_ptr());
        // The menu closed
        assert_eq!(g::gtk_widget_get_visible(pop), 0);
    }
    spin();
}

fn set_headings(f: &Fixture) {
    // SAFETY: the app's buffer
    unsafe {
        let b = (*f.app).buffer.ptr();
        g::gtk_text_buffer_create_tag(b, c"md_h1".as_ptr(), null::<c_char>());
        let mut end: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_end_iter(b, &mut end);
        g::gtk_text_buffer_insert_with_tags_by_name(b, &mut end, c"Heading\n".as_ptr(), -1, c"md_h1".as_ptr(),
                                                    null::<c_char>());
        g::gtk_text_buffer_get_end_iter(b, &mut end);
        g::gtk_text_buffer_insert(b, &mut end, c"{ \"a\": 1 }\n".as_ptr(), -1);
    }
}

fn set_file(app: *mut AppData, path: &str, name: &str) {
    let (p, n) = (cstr(path), cstr(name));
    // SAFETY: the app; C strings
    unsafe { preview_state_set_file(app_static(app), p.as_ptr(), n.as_ptr()) };
}

fn items() {
    if no_display() {
        return;
    }
    let f = setup(true);
    let cwd = std::env::current_dir().unwrap();
    let repo_file = cwd.join("src").join("main.c").to_str().unwrap().to_owned();
    set_file(f.app, &repo_file, "main.c");
    set_headings(&f);
    let repo_c = cstr(&repo_file);
    // SAFETY: a new doc, freed here; the app and its buffer
    unsafe {
        let mut doc = PreviewDoc::new();
        doc.add_path(0, b"$.a");
        preview_location_shown(app_static(f.app), Some(&doc), repo_c.as_ptr());
        let mut it: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_start_iter((*f.app).buffer.ptr(), &mut it);
        g::gtk_text_buffer_place_cursor((*f.app).buffer.ptr(), &it);
    }
    assert!(right_click(&f));
    let mut buttons = Vec::new();
    let rows = rows_of(&f, &mut buttons);
    // SAFETY: the app
    let minimap_on = unsafe { minimap_viewer_enabled(app_static(f.app)) } != 0;
    let want = format!("|Copy Name|Copy Git Relative Path|Copy Path|Copy Value Path key y|---|[ ] Tagbar key o|{} Minimap",
                       if minimap_on { "[x]" } else { "[ ]" });
    assert_eq!(rows, want);
    // SAFETY: a live popover
    assert!(unsafe { g::gtk_widget_get_visible(popover_of(&f)) } != 0);
    // Each row does its action, the menu closed
    click_row(&f, "Copy Path");
    assert_eq!(clipboard_text(&f), repo_file);
    assert!(right_click(&f));
    click_row(&f, "Copy Name");
    assert_eq!(clipboard_text(&f), "main.c");
    assert!(right_click(&f));
    click_row(&f, "Copy Git Relative Path");
    assert_eq!(clipboard_text(&f), "src/main.c");
    assert!(right_click(&f));
    click_row(&f, "Copy Value Path");
    assert_eq!(clipboard_text(&f), "$.a");
    assert!(right_click(&f));
    click_row(&f, "Tagbar");
    // SAFETY: the app
    assert!({ preview_tagbar_shown(app_static(f.app)) } != 0);
    assert!(right_click(&f));
    click_row(&f, "Minimap");
    // SAFETY: the app
    assert_eq!(unsafe { minimap_viewer_enabled(app_static(f.app)) } != 0, !minimap_on);
    // The toggles marked as they are now
    assert!(right_click(&f));
    let mut buttons = Vec::new();
    let rows = rows_of(&f, &mut buttons);
    assert!(rows.contains("|[x] Tagbar key o"));
    assert!(rows.contains(if minimap_on { "|[ ] Minimap" } else { "|[x] Minimap" }));
    teardown(f);
}

fn some_items() {
    if no_display() {
        return;
    }
    // Outside a work tree, no value path, no headings, no minimap
    let f = setup(false);
    set_file(f.app, "/tmp/plain.txt", "plain.txt");
    assert!(right_click(&f));
    let mut buttons = Vec::new();
    assert_eq!(rows_of(&f, &mut buttons), "|Copy Name|Copy Path");
    teardown(f);

    // No file: the toggles only, without a line before them
    let f = setup(true);
    assert!(right_click(&f));
    let mut buttons = Vec::new();
    let rows = rows_of(&f, &mut buttons);
    assert!(rows.starts_with("|[") && rows.ends_with(" Minimap"));
    teardown(f);

    // A file and the minimap, no headings: the line before the toggle
    let f = setup(true);
    set_file(f.app, "/tmp/plain.txt", "plain.txt");
    assert!(right_click(&f));
    let mut buttons = Vec::new();
    let rows = rows_of(&f, &mut buttons);
    assert!(rows.starts_with("|Copy Name|Copy Path|---|[") && rows.ends_with(" Minimap"));
    teardown(f);

    // Nothing applies: no menu
    let f = setup(false);
    assert!(!right_click(&f));
    assert!(popover_of(&f).is_null());
    teardown(f);
}

fn no_label() {
    if no_display() {
        return;
    }
    // SAFETY: a zeroed AppData is what g_new0() gave (kept, as the C test did); GTK is started
    unsafe {
        let app: *mut AppData = crate::support::app::app_new();
        crate::support::app::with_notebook(app);
        gobject::g_object_ref_sink((*app).notebook.ptr().cast());
        // A page added without a tab label (none until the notebook is
        // shown): nothing attached, nothing broken
        let page = g::gtk_label_new(c"page".as_ptr());
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), page, null_mut());
        assert!(g::gtk_notebook_get_tab_label((*app).notebook.ptr().cast(), page).is_null());
        preview_menu_attach(app_static(app));
        assert!(g::gtk_notebook_get_tab_label((*app).notebook.ptr().cast(), page).is_null());
        gobject::g_object_unref((*app).notebook.ptr().cast()); // balances the reference above
    }
}
