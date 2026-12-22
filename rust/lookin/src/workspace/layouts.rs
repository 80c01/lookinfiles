//! Saved workspace layouts (see workspace/layouts.rs): save the current
//! workspace's panel arrangement under a name and apply a saved one, from
//! the Edit Layouts dialog inside the window (the Alt+L switcher is
//! layout_switcher.rs); layout previews put the start back exactly. Data and
//! file format: layout_store.rs.
//!
//! Written on the C API of GTK, as the C was.

use crate::code::code_problems::{code_problems_close, code_problems_open};
use crate::code::code_refs::{code_refs_close, code_refs_open};
use crate::core::app_events::{app_emit, APP_EVENT_LAYOUT_CHANGED};
use crate::core::app_types::{app_static, App, AppData};
use crate::core::settings_store::{settings_store_load, settings_store_path, settings_store_save};
use crate::debug::debug_tab::{debug_tab_close, debug_tab_open};
use crate::editor::editor::editor_set_dedicated;
use crate::editor::editor_tagbar::{editor_tagbar_set_shown, editor_tagbar_set_width, editor_tagbar_states_free,
                                   editor_tagbar_states_restore, editor_tagbar_states_take, EditorTagbarStates};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::jupyter::ipynb_tab::ipynb_tab_set_tagbar_shown;
use crate::preview::preview_tagbar::{preview_tagbar_place, preview_tagbar_set_shown, preview_tagbar_wanted};
use crate::search::deep_search_tab::{deep_search_tab_close, deep_search_tab_open};
use crate::tasks::task_page::{task_page_close, task_page_open};
#[cfg(have_vte)]
use crate::terminal::term_layout::{term_layout_apply_spare, term_layout_capture, term_snapshot_free,
                                   term_snapshot_restore, term_snapshot_take, TermSnapshot};
use crate::workspace::editor_layout::{editor_layout_apply_spare, editor_layout_capture, editor_layout_capture_tools,
                                      editor_layout_place_tools, editor_layout_restore, editor_layout_snapshot,
                                      EditorSnapshot};
#[cfg(have_vte)]
use crate::workspace::layout_store::{term_layout_count, term_layout_parse};
use crate::workspace::layout_store::{layout_store_tool_tab_place, SavedLayout};
use crate::workspace::workspace::{workspace_show_panels, workspace_switch};
use gtk4::ffi as gtk;
use gtk4::ffi::GtkWidget;
use gtk4::glib::ffi as gl;
use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::null_mut;

#[path = "layouts_dialog.rs"]
mod dialog;
pub use dialog::*;

// ---------------------------------------------------------------------------
// Capture and apply
// ---------------------------------------------------------------------------

/// A C string of GLib, taken (NULL: "")
#[cfg(have_vte)]
unsafe fn take_cstring(p: *mut std::ffi::c_char) -> std::ffi::CString {
    crate::glib::cstring(&crate::glib::take(p).unwrap_or_default())
}

/// The current workspace's panels, editor splits and terminals, named name
/// (`app` the application's data)
pub fn layouts_capture(app: *mut AppData, name: &[u8]) -> SavedLayout {
    let app = app_static(app);
    let raw = app.as_raw();
    app_emit(app_static(raw), APP_EVENT_LAYOUT_CHANGED); // store the live state in the workspace
    let ws = &app.workspaces[app.current_ws.get() as usize];
    let mut l = SavedLayout::new(name);
    let lr = &mut l;
    lr.files_vis = i32::from(ws.files_vis.get());
    lr.preview_vis = i32::from(ws.preview_vis.get());
    lr.term_vis = i32::from(ws.term_vis.get());
    lr.editor_dedicated = i32::from(ws.editor_dedicated.get());
    lr.editor_left = i32::from(ws.editor_first.get());
    lr.stacked = (ws.right_orient.get() == gtk::GTK_ORIENTATION_VERTICAL) as Gboolean;
    lr.main_frac = ws.main_frac.get();
    lr.right_frac = ws.right_frac.get();
    lr.editor_frac = ws.editor_frac.get();
    #[cfg(have_vte)]
    {
        // SAFETY: the application; the string returned is taken
        lr.terminals = unsafe { take_cstring(term_layout_capture(app_static(raw))) };
    }
    lr.editor_splits = crate::glib::cstring(&editor_layout_capture(raw));
    lr.tool_tabs = crate::glib::cstring(&editor_layout_capture_tools(raw));
    lr.tagbars = TRUE;
    lr.editor_tagbar = app.settings.get().tagbar; // the preference
    lr.editor_tagbar_as_is = TRUE;
    lr.preview_tagbar = preview_tagbar_wanted(app_static(raw)); // this workspace's
    lr.tagbar_width = app.editor_tagbar_width.get().max(0);
    l
}

/// Record the panels of a layout in the current workspace (shown by the caller)
fn set_panels(app: App, l: &SavedLayout) {
    let editor_dedicated = app.editor_dedicated.get();
    let ws = &app.workspaces[app.current_ws.get() as usize];
    ws.files_vis.set(l.files_vis != 0);
    ws.preview_vis.set(l.preview_vis != 0);
    ws.term_vis.set(l.term_vis != 0);
    ws.right_orient.set(if l.stacked != FALSE { gtk::GTK_ORIENTATION_VERTICAL } else { gtk::GTK_ORIENTATION_HORIZONTAL });
    ws.main_frac.set(l.main_frac);
    ws.right_frac.set(l.right_frac);
    ws.editor_frac.set(l.editor_frac);
    ws.editor_first.set(l.editor_left != 0);
    ws.editor_dedicated.set(editor_dedicated);
    if !ws.files_vis.get() && !ws.preview_vis.get() && !ws.term_vis.get() && !ws.editor_dedicated.get() {
        ws.preview_vis.set(true); // never leave the window empty
    }
}

/// Show the tagbars of a layout that saved them (not saved in settings.ini)
unsafe fn set_tagbars(app: App, l: &SavedLayout) {
    if l.tagbars == FALSE {
        return;
    }
    let app = app.as_raw();
    editor_tagbar_set_width(app_static(app), l.tagbar_width);
    preview_tagbar_place(app_static(app));
    if l.editor_tagbar_as_is == FALSE {
        editor_tagbar_set_shown(app_static(app), l.editor_tagbar);
        ipynb_tab_set_tagbar_shown(app_static(app), l.editor_tagbar);
    }
    preview_tagbar_set_shown(app_static(app), l.preview_tagbar);
}

/// An applied layout's tagbars stay on or off, as with their toggle keys
fn save_tagbars(app: App, l: &SavedLayout) {
    if l.tagbars == FALSE {
        return;
    }
    let path = settings_store_path();
    let mut s = settings_store_load(&path);
    s.tagbar = app.settings.get().tagbar;
    s.preview_tagbar = app.settings.get().preview_tagbar;
    if let Err(e) = settings_store_save(&path, &s) {
        gtk4::glib::g_printerr!("[ Tagbar setting not saved: {} ]\n", e.message());
    }
}

// ---------------------------------------------------------------------------
// Tool tabs a layout opens
// ---------------------------------------------------------------------------

/// The keys of the tool tabs a layout can place (editor_page_layout_key()
/// of their page), in the order of tool_page() / tool_open() / tool_close()
const TOOL_TABS: [&str; 6] = ["problems", "references", "search", "build", "deep-search", "debug"];

/// Whether tool tab i has an open page in AppData
fn tool_is_open(app: App, i: usize) -> bool {
    match i {
        0 => app.problems_page.is_set(),
        1 => app.refs_page.is_set(),
        2 => app.search_page.is_set(),
        3 => app.build_page.is_set(),
        4 => app.deep_search_page.is_set(),
        _ => app.debug_page.is_set(),
    }
}

/// Open tool tab i; its page (NULL: not opened)
unsafe fn tool_open(app: App, i: usize) -> *mut GtkWidget {
    let app = app.as_raw();
    match i {
        0 => code_problems_open(app_static(app)),
        1 => code_refs_open(app_static(app), FALSE),
        2 => code_refs_open(app_static(app), TRUE),
        3 => task_page_open(app_static(app)).map_or(std::ptr::null_mut(), |p| gtk4::glib::object::ObjectType::as_ptr(&p)), // held by its notebook
        4 => deep_search_tab_open(app_static(app)).map_or(std::ptr::null_mut(), |p| gtk4::glib::object::ObjectType::as_ptr(&p)), // held by its notebook
        _ => debug_tab_open(app_static(app)).map_or(std::ptr::null_mut(), |p| gtk4::glib::object::ObjectType::as_ptr(&p)), // held by its notebook
    }
}

/// Close tool tab i
unsafe fn tool_close(app: App, i: usize) {
    let app = app.as_raw();
    match i {
        0 => code_problems_close(app_static(app)),
        1 => code_refs_close(app_static(app), FALSE),
        2 => code_refs_close(app_static(app), TRUE),
        3 => task_page_close(app_static(app)),
        4 => deep_search_tab_close(app_static(app)),
        _ => debug_tab_close(app_static(app)),
    }
}

/// Open the tool tabs l places that are closed (in the preview, without
/// focus; arrange() moves them); opened gets them (may be NULL)
unsafe fn open_tools(app: App, l: &SavedLayout, opened: Option<&mut Vec<usize>>) {
    let mut opened = opened;
    for (i, key) in TOOL_TABS.iter().enumerate() {
        if layout_store_tool_tab_place(l.tool_tabs.to_bytes(), key.as_bytes()).is_some() && !tool_is_open(app, i)
           && !tool_open(app, i).is_null()
        {
            if let Some(o) = opened.as_deref_mut() {
                o.push(i);
            }
        }
    }
}

/// Close the tool tabs a preview opened
unsafe fn close_tools(app: App, opened: &mut Vec<usize>) {
    for &i in opened.iter() {
        if tool_is_open(app, i) {
            tool_close(app, i);
        }
    }
    opened.clear();
}

/// Arrange the editor tabs, terminals and panels of l (shown by the caller).
/// Nothing closes: running terminals l has no room for are stacked as tabs;
/// with spares, missing ones come from there first.
unsafe fn arrange(app: App, l: &SavedLayout, term_spare: *mut gl::GPtrArray, editor_spare: Option<&mut Vec<gtk4::Widget>>,
                  opened: Option<&mut Vec<usize>>) {
    open_tools(app, l, opened);
    // The editor panel's shape, when the layout saved one
    let splits = l.editor_dedicated != FALSE && !l.editor_splits.is_empty();
    if (l.editor_dedicated != FALSE) != app.editor_dedicated.get() {
        editor_set_dedicated(app, l.editor_dedicated); // moves the open tabs
    }
    if splits {
        editor_layout_apply_spare(app.as_raw(), l.editor_splits.to_bytes(), editor_spare, l.tool_tabs.to_bytes());
    }
    editor_layout_place_tools(app.as_raw(), l.tool_tabs.to_bytes());
    #[cfg(have_vte)]
    {
        let tree = if l.term_vis != FALSE { term_layout_parse(l.terminals.to_bytes()) } else { None };
        if term_layout_count(tree.as_deref()) > 0 {
            term_layout_apply_spare(app, l.terminals.as_ptr(), term_spare);
        }
    }
    #[cfg(not(have_vte))]
    let _ = term_spare;
    set_panels(app, l);
    set_tagbars(app, l);
}

/// Apply a layout to the current workspace. Nothing closes. (`app` the
/// application's data)
pub fn layouts_apply(app: *mut AppData, l: &SavedLayout) {
    let app = app_static(app);
    // SAFETY: the application, no spares
    unsafe {
        arrange(app, l, null_mut(), None, None);
        workspace_switch(app.as_raw(), app.current_ws.get()); // re-applies the current workspace
        save_tagbars(app, l);
        app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    }
}

/// Apply only the panel visibility, orientation, split fractions and tagbars
/// (`app` NULL or the application's data)
pub fn layouts_apply_panels(app: *mut AppData, l: Option<&SavedLayout>) {
    let Some(l) = l.filter(|_| !app.is_null()) else { return };
    let app = app_static(app);
    set_panels(app, l);
    // SAFETY: the application
    unsafe {
        set_tagbars(app, l);
        workspace_show_panels(app.as_raw());
    }
}

// ---------------------------------------------------------------------------
// Previews
// ---------------------------------------------------------------------------

thread_local! {
    static PREVIEW_DEPTH: Cell<i32> = const { Cell::new(0) };
}

/// True while a layout preview (Alt+L) is open
pub fn layouts_preview_active() -> bool {
    PREVIEW_DEPTH.with(|d| d.get()) > 0
}

/// A layout preview: the arrangement at the start, put back unless one is
/// applied (layouts_preview_end())
pub struct LayoutsPreview {
    app: App,
    panels: SavedLayout,                  // the panels at the start
    editor: EditorSnapshot,               // the editor tabs at the start
    tagbars: *mut EditorTagbarStates,     // their tagbars at the start
    #[cfg(have_vte)]
    terms: *mut TermSnapshot,             // the terminal panel at the start
    term_spare: *mut gl::GPtrArray,       // terminals out of the panels meanwhile (referenced)
    opened: Vec<usize>,                   // the TOOL_TABS the layout shown opened (closed at the next)
    editor_spare: Vec<gtk4::Widget>,      // editor panel terminals out of the panels meanwhile
}

unsafe extern "C" fn unref(data: *mut c_void) {
    gtk4::glib::gobject_ffi::g_object_unref(data.cast());
}

/// Take the current workspace's arrangement as the start (`app` the
/// application's data)
pub fn layouts_preview_begin(app: *mut AppData) -> Box<LayoutsPreview> {
    PREVIEW_DEPTH.with(|d| d.set(d.get() + 1));
    let panels = layouts_capture(app, b"");
    let app = app_static(app);
    // SAFETY: the application; the snapshots are owned by the preview
    unsafe {
        let editor = editor_layout_snapshot(app.as_raw());
        let tagbars = editor_tagbar_states_take(app);
        #[cfg(have_vte)]
        let terms = term_snapshot_take(app);
        Box::new(LayoutsPreview { app, panels, editor, tagbars,
                                  #[cfg(have_vte)]
                                  terms,
                                  term_spare: gl::g_ptr_array_new_with_free_func(Some(unref)),
                                  opened: Vec::new(),
                                  editor_spare: Vec::new() })
    }
}

/// Everything back as at the start: terminals started meanwhile go to the spares
unsafe fn restore_start(p: &mut LayoutsPreview) {
    close_tools(p.app, &mut p.opened);
    editor_layout_restore(p.app.as_raw(), &p.editor, Some(&mut p.editor_spare));
    #[cfg(have_vte)]
    term_snapshot_restore(p.app, p.terms, p.term_spare);
    set_panels(p.app, &p.panels);
    set_tagbars(p.app, &p.panels);
    editor_tagbar_states_restore(p.app, p.tagbars);
}

/// Show layout in full (None: the start)
pub fn layouts_preview_show(p: &mut LayoutsPreview, l: Option<&SavedLayout>) {
    // SAFETY: a preview of the application, its snapshots and spares
    unsafe {
        restore_start(p);
        if let Some(l) = l {
            arrange(p.app, l, p.term_spare, Some(&mut p.editor_spare), Some(&mut p.opened));
        }
        workspace_show_panels(p.app.as_raw());
    }
}

/// End the preview: apply layout, or with None put the start back; true if
/// applied
pub fn layouts_preview_end(mut p: Box<LayoutsPreview>, l: Option<&SavedLayout>) -> bool {
    let app = p.app;
    let apply = l.is_some();
    // SAFETY: a preview of the application; its snapshots and spares freed here
    unsafe {
        restore_start(&mut p);
        // The shells started for the previews end here
        gl::g_ptr_array_unref(p.term_spare);
        p.editor_spare.clear();
        if let Some(l) = l {
            arrange(app, l, null_mut(), None, None);
            workspace_switch(app.as_raw(), app.current_ws.get()); // re-applies the current workspace
            save_tagbars(app, l);
        } else {
            workspace_show_panels(app.as_raw());
        }
    }
    PREVIEW_DEPTH.with(|d| {
        if d.get() > 0 {
            d.set(d.get() - 1);
        }
    });
    // SAFETY: the application; the snapshots of the preview, freed once
    unsafe {
        if apply {
            app_emit(app, APP_EVENT_LAYOUT_CHANGED);
        }
        editor_tagbar_states_free(p.tagbars);
        #[cfg(have_vte)]
        term_snapshot_free(p.terms);
    }
    apply
}
