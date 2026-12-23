//! workspace on an application without its window (an explorer tree,
//! panels not shown): the first workspace's defaults, the minimap's size
//! with the '+' (none once all 8 are in use), adding (the default layout of
//! layouts.ini, the start folder), switching (out of range ignored; each
//! workspace keeps its folder, hidden files and sort), restoring a
//! workspace's state (expanded folders outside its folder dropped, a sort
//! and a view out of range), removing (the current one moves; never the
//! last one), the preview's tagbar and minimap set in every workspace.
//! Needs a display: skipped without one.

use lookin::core::app_types::App;
use crate::support::app::{app_new, gstr};
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, setenv, tmp_dir, CStrv, Suite};
use glib::gobject_ffi as go;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::core::app_events::app_events_free;
use lookin::workspace::layout_store::{layout_store_builtin_default, layout_store_default_path, layout_store_save};
use lookin::workspace::workspace::*;
use lookin::workspace::workspace_minimap::create_workspace_minimap;
use gtk4::prelude::*;
use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::OnceLock;

pub const SUITE: Suite = Suite {
    name: "workspace",
    display: true,
    init: Some(init),
    fini: Some(fini),
    cases: &[
        ("init", init_case),
        ("add_switch_remove", add_switch_remove),
        ("default_layout_and_preview", default_layout_and_preview),
        ("positions_before_shown", positions_before_shown),
    ],
};

static ROOT: OnceLock<PathBuf> = OnceLock::new();

fn root() -> &'static Path {
    ROOT.get().unwrap()
}

fn r() -> &'static str {
    root().to_str().unwrap()
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("test_workspace-XXXXXX");
    setenv("XDG_CONFIG_HOME", root.join("config").to_str().unwrap());
    setenv("XDG_DATA_HOME", root.join("data").to_str().unwrap());
    ROOT.set(root).unwrap();
}

fn fini() {
    let _ = std::process::Command::new("rm").arg("-rf").arg(root()).status();
}

fn new_app() -> App {
    let app = app_new();
    // SAFETY: GTK initialized; the AppData given what the module reads
    unsafe {
        (*app).base_dir.set(lookin::glib::take(gstr(r())).as_deref());
        (*app).start_dir.set(lookin::glib::take(gstr(r())).as_deref());
        crate::support::app::with_workspaces(app);
    }
    app
}

fn free_app(app: App, minimap: *mut GtkWidget) {
    // SAFETY: the AppData of new_app(), freed with what it holds
    unsafe {
        while (*app).num_workspaces.get() > 1 {
            workspace_remove(app, (*app).num_workspaces.get() - 1);
        }
        if !minimap.is_null() {
            go::g_object_unref(minimap.cast());
        }
        workspace_view_free(app);
        assert!(!workspace_view_has_state(app));
        let ws = &app.workspaces[0];
        ws.base_dir.clear();
        ws.base_dir.clear();
        ws.expanded_paths.borrow_mut().clear();
        ws.selected_path.clear();
        ws.selected_path.clear();
        (*app).expanded_paths.borrow_mut().clear();
        go::g_object_unref((*app).tree_view.ptr().cast());
        go::g_object_unref((*app).left_vbox.ptr().cast());
        go::g_object_unref((*app).viewer_box.ptr().cast());
        go::g_object_unref((*app).term_scroll.ptr().cast());
        go::g_object_unref((*app).tree.ptr().cast());
        (*app).base_dir.clear();
        (*app).start_dir.clear();
        (*app).current_remote_id.clear();
        app_events_free(app);
    }
}

fn minimap_of(app: App) -> *mut GtkWidget {
    // The reference kept until free_app()
    let m = create_workspace_minimap(app).upcast::<gtk4::Widget>();
    gtk4::glib::translate::IntoGlibPtr::<*mut GtkWidget>::into_glib_ptr(m)
}

fn width_of(m: *mut GtkWidget) -> c_int {
    // SAFETY: a drawing area
    unsafe { g::gtk_drawing_area_get_content_width(m.cast()) }
}

fn init_case() {
    if no_display() {
        return;
    }
    let app = new_app();
    // SAFETY: the live AppData and minimap
    unsafe {
        assert_eq!((*app).num_workspaces.get(), 1);
        assert_eq!((*app).current_ws.get(), 0);
        let ws = &(*app).workspaces[0];
        assert!(ws.files_vis.get());
        assert!(ws.preview_vis.get());
        assert!(!ws.term_vis.get());
        assert_eq!(ws.right_frac.get(), 0.70);
        assert_eq!(ws.editor_frac.get(), 0.50);
        assert_eq!(ws.main_frac.get(), 0.0);
        assert_eq!(crate::support::text(&ws.base_dir).as_deref(), Some(r()));
        assert!(ws.expanded_paths.borrow().is_empty());
        let m = minimap_of(app);
        // 2 + 32 + 5 + 22 (the '+') + 2
        assert_eq!(width_of(m), 63);
        assert_eq!(g::gtk_drawing_area_get_content_height(m.cast()), 24);
        assert!(borrowed(g::gtk_widget_get_tooltip_text(m)).is_some());
        free_app(app, m);
    }
}

fn add_switch_remove() {
    if no_display() {
        return;
    }
    let other = root().join("other");
    std::fs::create_dir_all(&other).unwrap();
    let app = new_app();
    let m = minimap_of(app);
    // SAFETY: the live AppData
    unsafe {
        (*app).show_hidden.set(true);
        (*app).sort_mode.set(2);
        workspace_add(app);
        assert_eq!((*app).num_workspaces.get(), 2);
        assert_eq!((*app).current_ws.get(), 1);
        assert_eq!(width_of(m), 100);
        // A new workspace starts from the default view
        assert!(!(*app).show_hidden.get());
        assert_eq!((*app).sort_mode.get(), 0);
        assert_eq!(crate::support::text(&(*app).workspaces[1].base_dir).as_deref(), Some(r()));
        // The first one kept its state
        assert!((*app).workspaces[0].show_hidden.get());
        assert_eq!((*app).workspaces[0].sort_mode.get(), 2);

        workspace_switch(app, 5);
        workspace_switch(app, -1);
        assert_eq!((*app).current_ws.get(), 1);
        workspace_switch(app, 0);
        assert_eq!((*app).current_ws.get(), 0);
        assert!((*app).show_hidden.get());
        assert_eq!((*app).sort_mode.get(), 2);

        // Restore into workspace 1: shown with that state
        let inside = other.join("a");
        std::fs::create_dir_all(&inside).unwrap();
        let outside = root().join("outside"); // outside its folder: dropped
        std::fs::create_dir_all(&outside).unwrap();
        let expanded = CStrv::new(&[inside.to_str().unwrap(), outside.to_str().unwrap()]);
        let o = cstr(other.to_str().unwrap());
        workspace_restore_state(app, 1, o.as_ptr(), expanded.as_ptr(), std::ptr::null(), 1, 9, 4);
        assert_eq!((*app).current_ws.get(), 1);
        assert_eq!(crate::support::text(&(*app).base_dir).as_deref(), other.to_str());
        assert_eq!((*app).workspaces[1].sort_mode.get(), 0); // out of range: by name
        assert_eq!((*app).workspaces[1].sidebar_view.get(), 0); // the games: the files
        assert_eq!((*app).workspaces[1].expanded_paths.borrow().len(), 1);
        assert!((*app).expanded_paths.borrow().contains(inside.to_str().unwrap().as_bytes()));
        workspace_restore_state(app, 1, o.as_ptr(), std::ptr::null(), std::ptr::null(), 0, 3, 2);
        assert_eq!((*app).workspaces[1].sort_mode.get(), 3);
        assert_eq!((*app).workspaces[1].sidebar_view.get(), 2); // the notes
        workspace_restore_state(app, 1, std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, 1, 0); // no folder: nothing
        assert_eq!((*app).workspaces[1].sort_mode.get(), 3);

        // Up to 8: no '+' then
        while (*app).num_workspaces.get() < 8 {
            workspace_add(app);
        }
        workspace_add(app);
        assert_eq!((*app).num_workspaces.get(), 8);
        assert_eq!(width_of(m), 2 * 2 + 8 * 32 + 7 * 5);

        // Removing one before the current: the current one follows
        workspace_switch(app, 5);
        workspace_remove(app, 2);
        assert_eq!((*app).num_workspaces.get(), 7);
        assert_eq!((*app).current_ws.get(), 4);
        // The current last one: the one before
        workspace_switch(app, 6);
        workspace_remove(app, 6);
        assert_eq!((*app).current_ws.get(), 5);
        assert!(!(*app).workspaces[6].base_dir.is_set());
        workspace_remove(app, 9);
        assert_eq!((*app).num_workspaces.get(), 6);
        while (*app).num_workspaces.get() > 1 {
            workspace_remove(app, 0);
        }
        workspace_remove(app, 0); // never the last one
        assert_eq!((*app).num_workspaces.get(), 1);
        assert_eq!((*app).current_ws.get(), 0);
    }
    free_app(app, m);
}

fn default_layout_and_preview() {
    if no_display() {
        return;
    }
    // A default layout without the explorer, terminal below
    let path = PathBuf::from(layout_store_default_path().into_string().unwrap());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut l = layout_store_builtin_default();
    l.files_vis = 0;
    l.stacked = 1;
    l.right_frac = 0.4;
    let p = cstr(path.to_str().unwrap());
    assert!(layout_store_save(&p, &[], Some(&l)).is_ok());
    let app = new_app();
    workspace_apply_default_layout(app);
    assert!(!(*app).workspaces[0].files_vis.get());
    assert_eq!((*app).workspaces[0].right_orient.get(), g::GTK_ORIENTATION_VERTICAL);
    assert!(((*app).workspaces[0].right_frac.get() - 0.4).abs() <= 1e-9);
    workspace_add(app);
    assert!(!(*app).workspaces[1].files_vis.get());
    assert_eq!((*app).workspaces[1].right_orient.get(), g::GTK_ORIENTATION_VERTICAL);

    workspace_set_preview_tagbar(app, 1);
    workspace_set_preview_minimap(app, 0);
    for i in 0..2 {
        assert!((*app).workspaces[i].preview_tagbar.get());
        assert!(!(*app).workspaces[i].preview_minimap.get());
    }
    workspace_set_preview_tagbar(app, 0);
    assert!(!(*app).workspaces[0].preview_tagbar.get());
    assert!(!(*app).workspaces[1].preview_tagbar.get());
    workspace_minimap_redraw(app);
    std::fs::remove_file(&path).unwrap();
    free_app(app, null_mut());
}

/// The splits have their positions before the window is first laid out, for
/// the width it asks for: the preview beside the terminal is never given no
/// width (GTK warned at each start of a session with both)
fn positions_before_shown() {
    use gtk4::prelude::*;
    if no_display() {
        return;
    }
    let app = new_app();
    let window = gtk4::Window::builder().default_width(1000).default_height(600).build();
    let main = gtk4::Paned::new(gtk4::Orientation::Horizontal);
    let right = gtk4::Paned::new(gtk4::Orientation::Horizontal);
    main.set_end_child(Some(&right));
    window.set_child(Some(&main));
    app.window.set(Some(window.upcast_ref()));
    app.main_paned.set(Some(main.upcast_ref()));
    app.right_paned.set(Some(right.upcast_ref()));
    let ws = &app.workspaces[0];
    ws.term_vis.set(true);
    ws.right_orient.set(g::GTK_ORIENTATION_HORIZONTAL);
    ws.main_frac.set(0.2);
    ws.right_frac.set(0.5);

    workspace_apply_positions(app);
    assert_eq!(main.position(), 200);
    assert!((390..=400).contains(&right.position()), "{}", right.position());
    assert_eq!(ws.main_frac.get(), 0.2);
    // No share chosen: the explorer's default width, the share not recorded
    // from a width that is only asked for
    ws.main_frac.set(0.0);
    workspace_apply_positions(app);
    assert!(main.position() > 100);
    assert_eq!(ws.main_frac.get(), 0.0);

    app.right_paned.set(None);
    app.main_paned.set(None);
    app.window.set(None);
    window.destroy();
    free_app(app, std::ptr::null_mut());
}
