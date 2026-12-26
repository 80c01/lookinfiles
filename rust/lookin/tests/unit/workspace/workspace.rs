//! workspace on an application without its window (an explorer tree,
//! panels not shown): the first workspace's defaults, the minimap's size
//! with the '+' (none once all 8 are in use), adding (the default layout of
//! layouts.ini, the start folder), switching (out of range ignored; each
//! workspace keeps its folder, hidden files and sort), restoring a
//! workspace's state (expanded folders outside its folder dropped, a sort
//! and a view out of range), removing (the current one moves; never the
//! last one), the preview's tagbar and minimap set in every workspace.
//! Needs a display: skipped without one.

use crate::support::app::{app_new, with_workspaces};
use crate::support::display::no_display;
use crate::support::{setenv, text, tmp_dir, Suite};
use gtk4::prelude::*;
use lookin::core::app_events::app_events_free;
use lookin::core::app_types::App;
use lookin::core::view_modes::SidebarView;
use lookin::core::view_modes::SortMode;
use lookin::workspace::layout_store::{layout_store_builtin_default, layout_store_default_path, layout_store_save};
use lookin::workspace::workspace::*;
use lookin::workspace::workspace_minimap::create_workspace_minimap;
use std::path::{Path, PathBuf};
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
    app.explorer.base_dir.set(Some(r().as_bytes()));
    app.explorer.start_dir.set(Some(r().as_bytes()));
    with_workspaces(app);
    app
}

fn free_app(app: App) {
    while app.workspaces.count.get() > 1 {
        workspace_remove(app, app.workspaces.count.get() - 1);
    }
    app.workspaces.view_free();
    assert!(!app.workspaces.view_has_state());
    app_events_free(app);
}

fn init_case() {
    if no_display() {
        return;
    }
    let app = new_app();
    assert_eq!(app.workspaces.count.get(), 1);
    assert_eq!(app.workspaces.current.get(), 0);
    let ws = &app.workspaces.layouts[0];
    assert!(ws.files_vis.get());
    assert!(ws.preview_vis.get());
    assert!(!ws.term_vis.get());
    assert_eq!(ws.right_frac.get(), 0.70);
    assert_eq!(ws.editor_frac.get(), 0.50);
    assert_eq!(ws.main_frac.get(), 0.0);
    assert_eq!(text(&ws.base_dir).as_deref(), Some(r()));
    assert!(ws.expanded_paths.borrow().is_empty());
    let m = create_workspace_minimap(app);
    // 2 + 32 + 5 + 22 (the '+') + 2
    assert_eq!(m.content_width(), 63);
    assert_eq!(m.content_height(), 24);
    assert!(m.tooltip_text().is_some());
    free_app(app);
}

fn add_switch_remove() {
    if no_display() {
        return;
    }
    let other = root().join("other");
    std::fs::create_dir_all(&other).unwrap();
    let app = new_app();
    let m = create_workspace_minimap(app);
    app.explorer.show_hidden.set(true);
    app.explorer.sort_mode.set(SortMode::Size);
    workspace_add(app);
    assert_eq!(app.workspaces.count.get(), 2);
    assert_eq!(app.workspaces.current.get(), 1);
    assert_eq!(m.content_width(), 100);
    // A new workspace starts from the default view
    assert!(!app.explorer.show_hidden.get());
    assert_eq!(app.explorer.sort_mode.get(), SortMode::Name);
    assert_eq!(text(&app.workspaces.layouts[1].base_dir).as_deref(), Some(r()));
    // The first one kept its state
    assert!(app.workspaces.layouts[0].show_hidden.get());
    assert_eq!(app.workspaces.layouts[0].sort_mode.get(), SortMode::Size);

    workspace_switch(app, 5);
    workspace_switch(app, -1);
    assert_eq!(app.workspaces.current.get(), 1);
    workspace_switch(app, 0);
    assert_eq!(app.workspaces.current.get(), 0);
    assert!(app.explorer.show_hidden.get());
    assert_eq!(app.explorer.sort_mode.get(), SortMode::Size);

    // Restore into workspace 1: shown with that state
    let inside = other.join("a");
    std::fs::create_dir_all(&inside).unwrap();
    let outside = root().join("outside"); // outside its folder: dropped
    std::fs::create_dir_all(&outside).unwrap();
    let expanded = [inside.to_str().unwrap().as_bytes(), outside.to_str().unwrap().as_bytes()];
    let o = other.to_str().unwrap().as_bytes();
    workspace_restore_state(app, 1, o, &expanded, None, true, SortMode::Name, SidebarView::Games);
    assert_eq!(app.workspaces.current.get(), 1);
    assert_eq!(text(&app.explorer.base_dir).as_deref(), other.to_str());
    assert_eq!(app.workspaces.layouts[1].sort_mode.get(), SortMode::Name);
    assert_eq!(app.workspaces.layouts[1].sidebar_view.get(), SidebarView::Files); // the games: the files
    assert_eq!(app.workspaces.layouts[1].expanded_paths.borrow().len(), 1);
    assert!(app.explorer.expanded_paths.borrow().contains(inside.to_str().unwrap().as_bytes()));
    workspace_restore_state(app, 1, o, &[], None, false, SortMode::Ext, SidebarView::Notes);
    assert_eq!(app.workspaces.layouts[1].sort_mode.get(), SortMode::Ext);
    assert_eq!(app.workspaces.layouts[1].sidebar_view.get(), SidebarView::Notes); // the notes
    workspace_restore_state(app, 8, o, &[], None, false, SortMode::Date, SidebarView::Files); // no such workspace: nothing
    assert_eq!(app.workspaces.layouts[1].sort_mode.get(), SortMode::Ext);

    // Up to 8: no '+' then
    while app.workspaces.count.get() < 8 {
        workspace_add(app);
    }
    workspace_add(app);
    assert_eq!(app.workspaces.count.get(), 8);
    assert_eq!(m.content_width(), 2 * 2 + 8 * 32 + 7 * 5);

    // Removing one before the current: the current one follows
    workspace_switch(app, 5);
    workspace_remove(app, 2);
    assert_eq!(app.workspaces.count.get(), 7);
    assert_eq!(app.workspaces.current.get(), 4);
    // The current last one: the one before
    workspace_switch(app, 6);
    workspace_remove(app, 6);
    assert_eq!(app.workspaces.current.get(), 5);
    assert!(!app.workspaces.layouts[6].base_dir.is_set());
    workspace_remove(app, 9);
    assert_eq!(app.workspaces.count.get(), 6);
    while app.workspaces.count.get() > 1 {
        workspace_remove(app, 0);
    }
    workspace_remove(app, 0); // never the last one
    assert_eq!(app.workspaces.count.get(), 1);
    assert_eq!(app.workspaces.current.get(), 0);
    free_app(app);
}

fn default_layout_and_preview() {
    if no_display() {
        return;
    }
    // A default layout without the explorer, terminal below
    let path = PathBuf::from(String::from_utf8(layout_store_default_path()).unwrap());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut l = layout_store_builtin_default();
    l.files_vis = false;
    l.stacked = true;
    l.right_frac = 0.4;
    assert!(layout_store_save(path.to_str().unwrap().as_bytes(), &[], Some(&l)).is_ok());
    let app = new_app();
    workspace_apply_default_layout(app);
    assert!(!app.workspaces.layouts[0].files_vis.get());
    assert_eq!(app.workspaces.layouts[0].right_orient.get(), gtk4::Orientation::Vertical);
    assert!((app.workspaces.layouts[0].right_frac.get() - 0.4).abs() <= 1e-9);
    workspace_add(app);
    assert!(!app.workspaces.layouts[1].files_vis.get());
    assert_eq!(app.workspaces.layouts[1].right_orient.get(), gtk4::Orientation::Vertical);

    workspace_set_preview_tagbar(app, true);
    workspace_set_preview_minimap(app, false);
    for i in 0..2 {
        assert!(app.workspaces.layouts[i].preview_tagbar.get());
        assert!(!app.workspaces.layouts[i].preview_minimap.get());
    }
    workspace_set_preview_tagbar(app, false);
    assert!(!app.workspaces.layouts[0].preview_tagbar.get());
    assert!(!app.workspaces.layouts[1].preview_tagbar.get());
    app.workspaces.minimap_redraw();
    std::fs::remove_file(&path).unwrap();
    free_app(app);
}

/// The splits have their positions before the window is first laid out, for
/// the width it asks for: the preview beside the terminal is never given no
/// width (GTK warned at each start of a session with both)
fn positions_before_shown() {
    if no_display() {
        return;
    }
    let app = new_app();
    let window = gtk4::Window::builder().default_width(1000).default_height(600).build();
    let main = gtk4::Paned::new(gtk4::Orientation::Horizontal);
    let right = gtk4::Paned::new(gtk4::Orientation::Horizontal);
    main.set_end_child(Some(&right));
    window.set_child(Some(&main));
    app.frame.window.set(Some(window.upcast_ref()));
    app.frame.main_paned.set(Some(&main));
    app.frame.right_paned.set(Some(&right));
    let ws = &app.workspaces.layouts[0];
    ws.term_vis.set(true);
    ws.right_orient.set(gtk4::Orientation::Horizontal);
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

    app.frame.right_paned.set(None);
    app.frame.main_paned.set(None);
    app.frame.window.set(None);
    window.destroy();
    free_app(app);
}
