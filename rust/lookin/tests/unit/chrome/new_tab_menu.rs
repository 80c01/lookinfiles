//! new_tab_menu, on the real editor and Applications tab: the + button goes
//! at the end of a notebook's tab bar (also of each editor notebook made
//! after new_tab_menu_init()), its menu lists Applications, Editor,
//! Terminal and Diagnostics (Terminal greyed out with why without VTE) and
//! opens them in that notebook; a menu of a notebook gone opens nothing.
//! Needs a display: skipped without one.

use lookin::core::app_types::app_static;
use crate::support::display::{self, no_display};
use crate::support::{borrowed, iterate, setenv, tmp_dir, Suite};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::chrome::new_tab_menu::{new_tab_menu_attach, new_tab_menu_init};
use lookin::core::app_types::{AppData};
use lookin::editor::editor_defs::EDITOR_MODE_EMACS;
use lookin::editor::editor_notebooks::{editor_notebook_new, editor_set_notebook_hook};
use crate::support::dialog::app_dialog_window_overlay_new;
use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "new_tab_menu",
    display: true,
    cases: &[("menu", menu), ("editor_notebooks", editor_notebooks)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn init() {
    let dir = tmp_dir("test-new-tab-menu-XXXXXX");
    setenv("XDG_DATA_HOME", dir.join("data").to_str().unwrap());
    setenv("XDG_CONFIG_HOME", dir.join("config").to_str().unwrap());
    setenv("LANGUAGE", "C");
    DIR.with(|d| *d.borrow_mut() = Some(dir));
}

fn fini() {
    if let Some(dir) = DIR.with(|d| d.borrow_mut().take()) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
}

fn settle() {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(100);
    while std::time::Instant::now() < end {
        iterate(false);
    }
}

fn world_new() -> World {
    // SAFETY: a zeroed AppData (as g_new0) with the widgets the menu uses;
    // GTK initialized
    unsafe {
        let app = crate::support::app::app_new();
        let a = &mut *app;
        a.num_workspaces.set(1);
        a.default_editor_mode.set(EDITOR_MODE_EMACS);
        a.settings_update(|s| s.update_preview = 1);
        a.text_view.set_ptr(g::gtk_text_view_new());
        a.buffer.set_ptr(gobject::g_object_ref(g::gtk_text_view_get_buffer(a.text_view.ptr().cast()).cast()).cast());
        a.notebook.set_ptr(g::gtk_notebook_new());
        g::gtk_notebook_append_page(a.notebook.ptr().cast(), g::gtk_label_new(c"preview".as_ptr()), g::gtk_label_new(c"Preview".as_ptr()));
        a.viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_box_append(a.viewer_box.ptr().cast(), a.notebook.ptr());
        g::gtk_box_append(a.viewer_box.ptr().cast(), a.text_view.ptr());
        a.editor_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_box_append(bx.cast(), a.viewer_box.ptr());
        g::gtk_box_append(bx.cast(), a.editor_box.ptr());
        let win = display::window(app_dialog_window_overlay_new(bx.cast()).cast());
        g::gtk_window_set_default_size(win.cast(), 900, 700);
        a.window.set_ptr(win.cast());
        settle();
        World { app, win }
    }
}

fn world_free(w: &World) {
    // SAFETY: the window of the world
    unsafe {
        editor_set_notebook_hook(None);
        g::gtk_window_destroy(w.win.cast());
    }
    settle();
    // app and its editor tabs leak: their views may still be bound
}

fn plus_of(nb: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a notebook
    unsafe { g::gtk_notebook_get_action_widget(nb.cast(), g::GTK_PACK_END) }
}

fn is_a(w: *mut GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: a live widget
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

/// The open menu's box of items
fn menu_of(plus: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: the children of a live widget
    unsafe {
        let mut c = g::gtk_widget_get_first_child(plus);
        while !c.is_null() {
            if is_a(c, g::gtk_popover_get_type()) {
                return g::gtk_popover_get_child(c.cast());
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn item_at(menu: *mut GtkWidget, k: i32) -> *mut GtkWidget {
    // SAFETY: the children of a live widget
    unsafe {
        let mut c = g::gtk_widget_get_first_child(menu);
        for _ in 0..k {
            c = g::gtk_widget_get_next_sibling(c);
        }
        c
    }
}

/// Click item k of menu (nothing else holds the popover: it must outlive
/// its gtk_popover_popdown())
fn click_item(menu: *mut GtkWidget, k: i32) {
    // SAFETY: a button of the menu
    unsafe { gobject::g_signal_emit_by_name(item_at(menu, k).cast(), c"clicked".as_ptr()) };
}

fn click(button: *mut GtkWidget) {
    // SAFETY: a button
    unsafe { gobject::g_signal_emit_by_name(button.cast(), c"clicked".as_ptr()) };
}

fn item_text(item: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a button holding a label
    unsafe { borrowed(g::gtk_label_get_text(g::gtk_button_get_child(item.cast()).cast())) }
}

fn name_of(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a live widget
    unsafe { borrowed(g::gtk_widget_get_name(w)) }
}

fn editors_len(app: *mut AppData) -> u32 {
    // SAFETY: the list of a live AppData
    unsafe { (*app).editors.borrow().len() as u32 }
}

fn menu() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the notebook of the world
    let nb = unsafe { (*app).notebook.ptr() };
    // SAFETY (the calls of the case): the world's AppData and widgets
    unsafe {
        new_tab_menu_attach(null_mut(), nb.cast());
        new_tab_menu_attach(app, null_mut());
        assert!(plus_of(nb).is_null());
        new_tab_menu_attach(app, nb.cast());
        let plus = plus_of(nb);
        assert!(!plus.is_null());
        assert_eq!(name_of(plus), Some("tab-new-btn"));
        assert!(g::gtk_widget_get_focusable(plus) == 0);
        assert_eq!(borrowed(g::gtk_widget_get_tooltip_text(plus)), Some("New Tab"));
        click(plus);
        settle();
        let menu = menu_of(plus);
        assert!(!menu.is_null());
        const ITEMS: [&str; 4] = ["Applications", "Editor", "Terminal", "Diagnostics"];
        for (k, want) in ITEMS.iter().enumerate() {
            let item = item_at(menu, k as i32);
            assert_eq!(item_text(item), Some(*want));
            assert_eq!(name_of(item), Some("tab-context-btn"));
        }
        assert!(item_at(menu, 4).is_null());
        #[cfg(have_vte)]
        assert!(g::gtk_widget_get_sensitive(item_at(menu, 2)) != 0);
        #[cfg(not(have_vte))]
        {
            assert!(g::gtk_widget_get_sensitive(item_at(menu, 2)) == 0);
            assert_eq!(borrowed(g::gtk_widget_get_tooltip_text(item_at(menu, 2))), Some("Needs VTE for GTK 4"));
        }
        // Editor: an editor tab in the mode of the Preferences; the menu goes
        click_item(menu, 1);
        settle();
        assert!(menu_of(plus).is_null());
        assert_eq!(editors_len(app), 1);
        let tab = crate::support::editor::list_ptrs(&(*app).editors)[0];
        assert_eq!((*tab).mode.get(), EDITOR_MODE_EMACS);
        assert!(g::gtk_notebook_page_num(nb.cast(), (*tab).container.ptr()) >= 0);
        // Applications: the Applications tab in that notebook
        click(plus);
        settle();
        click_item(menu_of(plus), 0);
        settle();
        let cur = g::gtk_notebook_get_nth_page(nb.cast(), g::gtk_notebook_get_current_page(nb.cast()));
        assert!(g::gtk_widget_has_css_class(cur, c"launcher".as_ptr()) != 0);
    }
    world_free(&w);
}

fn editor_notebooks() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY (the calls of the case): the world's AppData and widgets; the
    // menu and the notebook referenced while out of the window
    unsafe {
        let before = editor_notebook_new(app_static(app));
        g::gtk_box_append((*app).editor_box.ptr().cast(), before);
        assert!(plus_of(before).is_null());
        new_tab_menu_init();
        let enb = editor_notebook_new(app_static(app));
        g::gtk_box_append((*app).editor_box.ptr().cast(), enb);
        settle();
        let plus = plus_of(enb);
        assert!(!plus.is_null());
        // Applications there
        click(plus);
        settle();
        click_item(menu_of(plus), 0);
        settle();
        assert_eq!(g::gtk_notebook_get_n_pages(enb.cast()), 1);
        assert!(g::gtk_widget_has_css_class(g::gtk_notebook_get_nth_page(enb.cast(), 0), c"launcher".as_ptr()) != 0);
        // A notebook taken out of the window while its menu is open: nothing
        click(plus);
        settle();
        let menu = menu_of(plus);
        gobject::g_object_ref(menu.cast());
        gobject::g_object_ref(enb.cast());
        g::gtk_box_remove((*app).editor_box.ptr().cast(), enb);
        click_item(menu, 1);
        settle();
        assert_eq!(editors_len(app), 0);
        gobject::g_object_unref(menu.cast());
        gobject::g_object_unref(enb.cast());
    }
    world_free(&w);
}
