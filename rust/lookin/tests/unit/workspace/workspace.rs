//! workspace on an application without its window (an explorer tree,
//! panels not shown): the first workspace's defaults, the minimap's size
//! with the '+' (none once all 8 are in use), adding (the default layout of
//! layouts.ini, the start folder), switching (out of range ignored; each
//! workspace keeps its folder, hidden files and sort), restoring a
//! workspace's state (expanded folders outside its folder dropped, a sort
//! and a view out of range), removing (the current one moves; never the
//! last one), the preview's tagbar and minimap set in every workspace.
//! Needs a display: skipped without one.

use crate::support::app::{app_new, gstr};
use crate::support::display::no_display;
use crate::support::saved_layout::fields;
use crate::support::{borrowed, cstr, owned, setenv, tmp_dir, CStrv, Suite};
use glib::ffi::{g_free, g_hash_table_contains, g_hash_table_destroy, g_hash_table_size};
use glib::gobject_ffi as go;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::core::app_events::app_events_free;
use lookin::core::app_types::AppData;
use lookin::explorer::explorer_tree::{explorer_tree_get_widget, explorer_tree_new};
use lookin::workspace::layout_store::{layout_store_builtin_default, layout_store_default_path, layout_store_save, saved_layout_free};
use lookin::workspace::workspace::*;
use lookin::workspace::workspace_minimap::create_workspace_minimap;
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

fn sunk_box() -> *mut GtkWidget {
    // SAFETY: GTK initialized; the reference kept by the AppData
    unsafe { go::g_object_ref_sink(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0).cast()).cast() }
}

fn new_app() -> *mut AppData {
    let app = app_new();
    // SAFETY: GTK initialized; the AppData given what the module reads
    unsafe {
        (*app).base_dir = gstr(r());
        (*app).start_dir = gstr(r());
        let tree = explorer_tree_new();
        (*app).tree = tree;
        (*app).tree_view = explorer_tree_get_widget(tree).cast();
        go::g_object_ref_sink((*app).tree_view.cast());
        (*app).expanded_paths =
            glib::ffi::g_hash_table_new_full(Some(glib::ffi::g_str_hash), Some(glib::ffi::g_str_equal), Some(g_free), None).cast();
        // The panels workspace_save_current() reads
        (*app).left_vbox = sunk_box();
        (*app).viewer_box = sunk_box();
        (*app).term_scroll = sunk_box();
        g::gtk_widget_set_visible((*app).term_scroll, 0);
        workspaces_init(app);
    }
    app
}

fn free_app(app: *mut AppData, minimap: *mut GtkWidget) {
    // SAFETY: the AppData of new_app(), freed with what it holds
    unsafe {
        while (*app).num_workspaces > 1 {
            workspace_remove(app, (*app).num_workspaces - 1);
        }
        if !minimap.is_null() {
            go::g_object_unref(minimap.cast());
        }
        workspace_view_free(app);
        assert!((*app).workspace_view.is_null());
        let ws = &mut (*app).workspaces[0];
        g_free(ws.base_dir.cast());
        ws.base_dir = null_mut();
        if !ws.expanded_paths.is_null() {
            g_hash_table_destroy(ws.expanded_paths.cast());
            ws.expanded_paths = null_mut();
        }
        g_free(ws.selected_path.cast());
        ws.selected_path = null_mut();
        if !(*app).expanded_paths.is_null() {
            g_hash_table_destroy((*app).expanded_paths.cast());
            (*app).expanded_paths = null_mut();
        }
        go::g_object_unref((*app).tree_view.cast());
        go::g_object_unref((*app).left_vbox.cast());
        go::g_object_unref((*app).viewer_box.cast());
        go::g_object_unref((*app).term_scroll.cast());
        go::g_object_unref((*app).tree.cast());
        g_free((*app).base_dir.cast());
        g_free((*app).start_dir.cast());
        g_free((*app).current_remote_id.cast());
        app_events_free(app);
        g_free(app.cast());
    }
}

fn minimap_of(app: *mut AppData) -> *mut GtkWidget {
    // SAFETY: the live AppData; the reference kept until free_app()
    unsafe {
        let m: *mut GtkWidget = create_workspace_minimap(app).cast();
        go::g_object_ref_sink(m.cast());
        m
    }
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
        assert_eq!((*app).num_workspaces, 1);
        assert_eq!((*app).current_ws, 0);
        let ws = &(*app).workspaces[0];
        assert!(ws.files_vis != 0);
        assert!(ws.preview_vis != 0);
        assert!(ws.term_vis == 0);
        assert_eq!(ws.right_frac, 0.70);
        assert_eq!(ws.editor_frac, 0.50);
        assert_eq!(ws.main_frac, 0.0);
        assert_eq!(borrowed(ws.base_dir), Some(r()));
        assert!(!ws.expanded_paths.is_null());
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
        (*app).show_hidden = 1;
        (*app).sort_mode = 2;
        workspace_add(app);
        assert_eq!((*app).num_workspaces, 2);
        assert_eq!((*app).current_ws, 1);
        assert_eq!(width_of(m), 100);
        // A new workspace starts from the default view
        assert!((*app).show_hidden == 0);
        assert_eq!((*app).sort_mode, 0);
        assert_eq!(borrowed((*app).workspaces[1].base_dir), Some(r()));
        // The first one kept its state
        assert!((*app).workspaces[0].show_hidden != 0);
        assert_eq!((*app).workspaces[0].sort_mode, 2);

        workspace_switch(app, 5);
        workspace_switch(app, -1);
        assert_eq!((*app).current_ws, 1);
        workspace_switch(app, 0);
        assert_eq!((*app).current_ws, 0);
        assert!((*app).show_hidden != 0);
        assert_eq!((*app).sort_mode, 2);

        // Restore into workspace 1: shown with that state
        let inside = other.join("a");
        std::fs::create_dir_all(&inside).unwrap();
        let outside = root().join("outside"); // outside its folder: dropped
        std::fs::create_dir_all(&outside).unwrap();
        let expanded = CStrv::new(&[inside.to_str().unwrap(), outside.to_str().unwrap()]);
        let o = cstr(other.to_str().unwrap());
        workspace_restore_state(app, 1, o.as_ptr(), expanded.as_ptr(), std::ptr::null(), 1, 9, 4);
        assert_eq!((*app).current_ws, 1);
        assert_eq!(borrowed((*app).base_dir), other.to_str());
        assert_eq!((*app).workspaces[1].sort_mode, 0); // out of range: by name
        assert_eq!((*app).workspaces[1].sidebar_view, 0); // the games: the files
        assert_eq!(g_hash_table_size((*app).workspaces[1].expanded_paths.cast()), 1);
        let i = cstr(inside.to_str().unwrap());
        assert!(g_hash_table_contains((*app).expanded_paths.cast(), i.as_ptr().cast()) != 0);
        workspace_restore_state(app, 1, o.as_ptr(), std::ptr::null(), std::ptr::null(), 0, 3, 2);
        assert_eq!((*app).workspaces[1].sort_mode, 3);
        assert_eq!((*app).workspaces[1].sidebar_view, 2); // the notes
        workspace_restore_state(app, 1, std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, 1, 0); // no folder: nothing
        assert_eq!((*app).workspaces[1].sort_mode, 3);

        // Up to 8: no '+' then
        while (*app).num_workspaces < 8 {
            workspace_add(app);
        }
        workspace_add(app);
        assert_eq!((*app).num_workspaces, 8);
        assert_eq!(width_of(m), 2 * 2 + 8 * 32 + 7 * 5);

        // Removing one before the current: the current one follows
        workspace_switch(app, 5);
        workspace_remove(app, 2);
        assert_eq!((*app).num_workspaces, 7);
        assert_eq!((*app).current_ws, 4);
        // The current last one: the one before
        workspace_switch(app, 6);
        workspace_remove(app, 6);
        assert_eq!((*app).current_ws, 5);
        assert!((*app).workspaces[6].base_dir.is_null());
        workspace_remove(app, 9);
        assert_eq!((*app).num_workspaces, 6);
        while (*app).num_workspaces > 1 {
            workspace_remove(app, 0);
        }
        workspace_remove(app, 0); // never the last one
        assert_eq!((*app).num_workspaces, 1);
        assert_eq!((*app).current_ws, 0);
    }
    free_app(app, m);
}

fn default_layout_and_preview() {
    if no_display() {
        return;
    }
    // A default layout without the explorer, terminal below
    // SAFETY: the path handed over
    let path = PathBuf::from(unsafe { owned(layout_store_default_path()) }.unwrap());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    // SAFETY: the layout and array of the case, freed once saved
    unsafe {
        let l = layout_store_builtin_default();
        let lf = fields(l);
        lf.files_vis = 0;
        lf.stacked = 1;
        lf.right_frac = 0.4;
        let none = glib::ffi::g_ptr_array_new();
        let p = cstr(path.to_str().unwrap());
        assert!(layout_store_save(p.as_ptr(), none.cast(), l, null_mut()) != 0);
        glib::ffi::g_ptr_array_unref(none);
        saved_layout_free(l.cast());
    }
    let app = new_app();
    // SAFETY: the live AppData; NULL is allowed where passed
    unsafe {
        workspace_apply_default_layout(app);
        assert!((*app).workspaces[0].files_vis == 0);
        assert_eq!((*app).workspaces[0].right_orient, g::GTK_ORIENTATION_VERTICAL);
        assert!(((*app).workspaces[0].right_frac - 0.4).abs() <= 1e-9);
        workspace_add(app);
        assert!((*app).workspaces[1].files_vis == 0);
        assert_eq!((*app).workspaces[1].right_orient, g::GTK_ORIENTATION_VERTICAL);

        workspace_set_preview_tagbar(app, 1);
        workspace_set_preview_minimap(app, 0);
        for i in 0..2 {
            assert!((*app).workspaces[i].preview_tagbar != 0);
            assert!((*app).workspaces[i].preview_minimap == 0);
        }
        workspace_set_preview_tagbar(app, 0);
        assert!((*app).workspaces[0].preview_tagbar == 0);
        assert!((*app).workspaces[1].preview_tagbar == 0);
        workspace_minimap_redraw(app);
        workspace_minimap_redraw(null_mut());
    }
    std::fs::remove_file(&path).unwrap();
    free_app(app, null_mut());
}
