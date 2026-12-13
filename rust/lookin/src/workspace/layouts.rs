//! Saved workspace layouts (see src/workspace/layouts.h): save the current
//! workspace's panel arrangement under a name and apply a saved one, from
//! the Edit Layouts dialog inside the window (the Alt+L switcher is
//! layout_switcher.h); layout previews put the start back exactly. Data and
//! file format: layout_store.h.
//!
//! Written on the C API of GTK, as the C was.

use crate::code::code_problems::{code_problems_close, code_problems_open};
use crate::code::code_refs::{code_refs_close, code_refs_open};
use crate::core::app_events::{app_emit, APP_EVENT_LAYOUT_CHANGED};
use crate::core::app_types::AppData;
use crate::core::settings_store::{settings_store_load, settings_store_path, settings_store_save, Settings};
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
                                      editor_snapshot_free, EditorSnapshot};
#[cfg(have_vte)]
use crate::workspace::layout_store::{term_layout_count, term_layout_free, term_layout_parse};
use crate::workspace::layout_store::{layout_store_tool_tab_place, saved_layout_free, saved_layout_new, SavedLayout};
use crate::workspace::workspace::{workspace_show_panels, workspace_switch};
use gtk4::ffi as gtk;
use gtk4::ffi::GtkWidget;
use gtk4::glib::ffi as gl;
use std::cell::Cell;
use std::ffi::{c_char, c_void};
use std::ptr::null_mut;

#[path = "layouts_dialog.rs"]
mod dialog;
pub use dialog::*;

// ---------------------------------------------------------------------------
// Capture and apply
// ---------------------------------------------------------------------------

/// The current workspace's panels, editor splits and terminals. Caller frees.
///
/// # Safety
/// `app` the application's data, `name` a string.
#[no_mangle]
pub unsafe extern "C" fn layouts_capture(app: *mut AppData, name: *const c_char) -> *mut SavedLayout {
    app_emit(app, APP_EVENT_LAYOUT_CHANGED); // store the live state in the workspace
    let ws = &(&(*app).workspaces)[(*app).current_ws as usize];
    let l = saved_layout_new(name);
    let lr = &mut *l;
    lr.files_vis = ws.files_vis;
    lr.preview_vis = ws.preview_vis;
    lr.term_vis = ws.term_vis;
    lr.editor_dedicated = ws.editor_dedicated;
    lr.editor_left = ws.editor_first;
    lr.stacked = (ws.right_orient == gtk::GTK_ORIENTATION_VERTICAL) as Gboolean;
    lr.main_frac = ws.main_frac;
    lr.right_frac = ws.right_frac;
    lr.editor_frac = ws.editor_frac;
    #[cfg(have_vte)]
    {
        gl::g_free(lr.terminals.cast());
        lr.terminals = term_layout_capture(app);
    }
    gl::g_free(lr.editor_splits.cast());
    lr.editor_splits = editor_layout_capture(app);
    gl::g_free(lr.tool_tabs.cast());
    lr.tool_tabs = editor_layout_capture_tools(app);
    lr.tagbars = TRUE;
    lr.editor_tagbar = (*app).settings.tagbar; // the preference
    lr.editor_tagbar_as_is = TRUE;
    lr.preview_tagbar = preview_tagbar_wanted(app); // this workspace's
    lr.tagbar_width = (*app).editor_tagbar_width.max(0);
    l
}

/// Record the panels of a layout in the current workspace (shown by the caller)
unsafe fn set_panels(app: *mut AppData, l: &SavedLayout) {
    let editor_dedicated = (*app).editor_dedicated;
    let ws = &mut (&mut (*app).workspaces)[(*app).current_ws as usize];
    ws.files_vis = l.files_vis;
    ws.preview_vis = l.preview_vis;
    ws.term_vis = l.term_vis;
    ws.right_orient = if l.stacked != FALSE { gtk::GTK_ORIENTATION_VERTICAL } else { gtk::GTK_ORIENTATION_HORIZONTAL };
    ws.main_frac = l.main_frac;
    ws.right_frac = l.right_frac;
    ws.editor_frac = l.editor_frac;
    ws.editor_first = l.editor_left;
    ws.editor_dedicated = editor_dedicated;
    if ws.files_vis == FALSE && ws.preview_vis == FALSE && ws.term_vis == FALSE && ws.editor_dedicated == FALSE {
        ws.preview_vis = TRUE; // never leave the window empty
    }
}

/// Show the tagbars of a layout that saved them (not saved in settings.ini)
unsafe fn set_tagbars(app: *mut AppData, l: &SavedLayout) {
    if l.tagbars == FALSE {
        return;
    }
    editor_tagbar_set_width(app, l.tagbar_width);
    preview_tagbar_place(app);
    if l.editor_tagbar_as_is == FALSE {
        editor_tagbar_set_shown(app, l.editor_tagbar);
        ipynb_tab_set_tagbar_shown(app, l.editor_tagbar);
    }
    preview_tagbar_set_shown(app, l.preview_tagbar);
}

/// An applied layout's tagbars stay on or off, as with their toggle keys
unsafe fn save_tagbars(app: *mut AppData, l: &SavedLayout) {
    if l.tagbars == FALSE {
        return;
    }
    let path = settings_store_path();
    let mut s: Settings = std::mem::zeroed();
    settings_store_load(path, &mut s);
    s.tagbar = (*app).settings.tagbar;
    s.preview_tagbar = (*app).settings.preview_tagbar;
    let mut error: *mut gl::GError = null_mut();
    if settings_store_save(path, &s, (&mut error as *mut *mut gl::GError).cast()) == FALSE {
        let msg = gl::g_strdup_printf(c"[ Tagbar setting not saved: %s ]\n".as_ptr(), (*error).message);
        gl::g_printerr(c"%s".as_ptr(), msg);
        gl::g_free(msg.cast());
        gl::g_clear_error(&mut error);
    }
    gl::g_free(path.cast());
}

// ---------------------------------------------------------------------------
// Tool tabs a layout opens
// ---------------------------------------------------------------------------

unsafe extern "C" fn refs_open(app: *mut AppData) -> *mut GtkWidget {
    code_refs_open(app, FALSE)
}

unsafe extern "C" fn search_open(app: *mut AppData) -> *mut GtkWidget {
    code_refs_open(app, TRUE)
}

unsafe extern "C" fn refs_close(app: *mut AppData) {
    code_refs_close(app, FALSE);
}

unsafe extern "C" fn search_close(app: *mut AppData) {
    code_refs_close(app, TRUE);
}

struct ToolTab {
    key: &'static std::ffi::CStr, // editor_page_layout_key() of its page
    page: unsafe fn(*mut AppData) -> *mut GtkWidget, // the open page in AppData
    open: unsafe extern "C" fn(*mut AppData) -> *mut GtkWidget,
    close: unsafe extern "C" fn(*mut AppData),
}

unsafe fn problems_page(app: *mut AppData) -> *mut GtkWidget {
    (*app).problems_page
}
unsafe fn refs_page(app: *mut AppData) -> *mut GtkWidget {
    (*app).refs_page
}
unsafe fn search_page(app: *mut AppData) -> *mut GtkWidget {
    (*app).search_page
}
unsafe fn build_page(app: *mut AppData) -> *mut GtkWidget {
    (*app).build_page
}
unsafe fn deep_search_page(app: *mut AppData) -> *mut GtkWidget {
    (*app).deep_search_page
}
unsafe fn debug_page(app: *mut AppData) -> *mut GtkWidget {
    (*app).debug_page
}

static TOOL_TABS: [ToolTab; 6] = [
    ToolTab { key: c"problems", page: problems_page, open: code_problems_open, close: code_problems_close },
    ToolTab { key: c"references", page: refs_page, open: refs_open, close: refs_close },
    ToolTab { key: c"search", page: search_page, open: search_open, close: search_close },
    ToolTab { key: c"build", page: build_page, open: task_page_open, close: task_page_close },
    ToolTab { key: c"deep-search", page: deep_search_page, open: deep_search_tab_open, close: deep_search_tab_close },
    ToolTab { key: c"debug", page: debug_page, open: debug_tab_open, close: debug_tab_close },
];

/// Open the tool tabs l places that are closed (in the preview, without
/// focus; arrange() moves them); opened gets them (may be NULL)
unsafe fn open_tools(app: *mut AppData, l: &SavedLayout, opened: Option<&mut Vec<usize>>) {
    let mut opened = opened;
    for (i, t) in TOOL_TABS.iter().enumerate() {
        if layout_store_tool_tab_place(l.tool_tabs, t.key.as_ptr(), null_mut()) != FALSE && (t.page)(app).is_null()
           && !(t.open)(app).is_null()
        {
            if let Some(o) = opened.as_deref_mut() {
                o.push(i);
            }
        }
    }
}

/// Close the tool tabs a preview opened
unsafe fn close_tools(app: *mut AppData, opened: &mut Vec<usize>) {
    for &i in opened.iter() {
        let t = &TOOL_TABS[i];
        if !(t.page)(app).is_null() {
            (t.close)(app);
        }
    }
    opened.clear();
}

/// Arrange the editor tabs, terminals and panels of l (shown by the caller).
/// Nothing closes: running terminals l has no room for are stacked as tabs;
/// with spares, missing ones come from there first.
unsafe fn arrange(app: *mut AppData, l: &SavedLayout, term_spare: *mut gl::GPtrArray, editor_spare: *mut gl::GPtrArray,
                  opened: Option<&mut Vec<usize>>) {
    open_tools(app, l, opened);
    // The editor panel's shape, when the layout saved one
    let splits = l.editor_dedicated != FALSE && !l.editor_splits.is_null() && *l.editor_splits != 0;
    if l.editor_dedicated != (*app).editor_dedicated {
        editor_set_dedicated(app, l.editor_dedicated); // moves the open tabs
    }
    if splits {
        editor_layout_apply_spare(app, l.editor_splits, editor_spare, l.tool_tabs);
    }
    editor_layout_place_tools(app, l.tool_tabs);
    #[cfg(have_vte)]
    {
        let tree = if l.term_vis != FALSE { term_layout_parse(l.terminals) } else { null_mut() };
        if term_layout_count(tree) > 0 {
            term_layout_apply_spare(app, l.terminals, term_spare);
        }
        term_layout_free(tree);
    }
    #[cfg(not(have_vte))]
    let _ = term_spare;
    set_panels(app, l);
    set_tagbars(app, l);
}

/// Apply a layout to the current workspace. Nothing closes.
///
/// # Safety
/// `app` the application's data, `l` a layout.
#[no_mangle]
pub unsafe extern "C" fn layouts_apply(app: *mut AppData, l: *const SavedLayout) {
    arrange(app, &*l, null_mut(), null_mut(), None);
    workspace_switch(app, (*app).current_ws); // re-applies the current workspace
    save_tagbars(app, &*l);
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
}

/// Apply only the panel visibility, orientation, split fractions and tagbars
///
/// # Safety
/// `app` NULL or the application's data, `l` NULL or a layout.
#[no_mangle]
pub unsafe extern "C" fn layouts_apply_panels(app: *mut AppData, l: *const SavedLayout) {
    if app.is_null() || l.is_null() {
        return;
    }
    set_panels(app, &*l);
    set_tagbars(app, &*l);
    workspace_show_panels(app);
}

// ---------------------------------------------------------------------------
// Previews
// ---------------------------------------------------------------------------

thread_local! {
    static PREVIEW_DEPTH: Cell<i32> = const { Cell::new(0) };
}

/// TRUE while a layout preview (Alt+L) is open
#[no_mangle]
pub extern "C" fn layouts_preview_active() -> Gboolean {
    (PREVIEW_DEPTH.with(|d| d.get()) > 0) as Gboolean
}

/// LayoutsPreview
pub struct LayoutsPreview {
    app: *mut AppData,
    panels: *mut SavedLayout,             // the panels at the start
    editor: *mut EditorSnapshot,          // the editor tabs at the start
    tagbars: *mut EditorTagbarStates,     // their tagbars at the start
    #[cfg(have_vte)]
    terms: *mut TermSnapshot,             // the terminal panel at the start
    term_spare: *mut gl::GPtrArray,       // terminals out of the panels meanwhile (referenced)
    opened: Vec<usize>,                   // the TOOL_TABS the layout shown opened (closed at the next)
    editor_spare: *mut gl::GPtrArray,
}

unsafe extern "C" fn unref(data: *mut c_void) {
    gtk4::glib::gobject_ffi::g_object_unref(data.cast());
}

/// Take the current workspace's arrangement as the start
///
/// # Safety
/// `app` the application's data.
#[no_mangle]
pub unsafe extern "C" fn layouts_preview_begin(app: *mut AppData) -> *mut LayoutsPreview {
    PREVIEW_DEPTH.with(|d| d.set(d.get() + 1));
    let panels = layouts_capture(app, c"".as_ptr());
    let editor = editor_layout_snapshot(app);
    let tagbars = editor_tagbar_states_take(app);
    #[cfg(have_vte)]
    let terms = term_snapshot_take(app);
    let p = LayoutsPreview { app, panels, editor, tagbars,
                             #[cfg(have_vte)]
                             terms,
                             term_spare: gl::g_ptr_array_new_with_free_func(Some(unref)),
                             opened: Vec::new(),
                             editor_spare: gl::g_ptr_array_new_with_free_func(Some(unref)) };
    Box::into_raw(Box::new(p))
}

/// Everything back as at the start: terminals started meanwhile go to the spares
unsafe fn restore_start(p: &mut LayoutsPreview) {
    close_tools(p.app, &mut p.opened);
    editor_layout_restore(p.app, p.editor, p.editor_spare);
    #[cfg(have_vte)]
    term_snapshot_restore(p.app, p.terms, p.term_spare);
    set_panels(p.app, &*p.panels);
    set_tagbars(p.app, &*p.panels);
    editor_tagbar_states_restore(p.app, p.tagbars);
}

/// Show layout in full (NULL: the start)
///
/// # Safety
/// `p` a preview, `l` NULL or a layout.
#[no_mangle]
pub unsafe extern "C" fn layouts_preview_show(p: *mut LayoutsPreview, l: *const SavedLayout) {
    let p = &mut *p;
    restore_start(p);
    if !l.is_null() {
        arrange(p.app, &*l, p.term_spare, p.editor_spare, Some(&mut p.opened));
    }
    workspace_show_panels(p.app);
}

/// End the preview: apply layout, or with NULL put the start back. Frees
/// preview; TRUE if applied.
///
/// # Safety
/// `p` a preview (freed), `l` NULL or a layout.
#[no_mangle]
pub unsafe extern "C" fn layouts_preview_end(p: *mut LayoutsPreview, l: *const SavedLayout) -> Gboolean {
    let mut p = Box::from_raw(p);
    let app = p.app;
    let apply = !l.is_null();
    restore_start(&mut p);
    // The shells started for the previews end here
    gl::g_ptr_array_unref(p.term_spare);
    gl::g_ptr_array_unref(p.editor_spare);
    if apply {
        arrange(app, &*l, null_mut(), null_mut(), None);
        workspace_switch(app, (*app).current_ws); // re-applies the current workspace
        save_tagbars(app, &*l);
    } else {
        workspace_show_panels(app);
    }
    PREVIEW_DEPTH.with(|d| {
        if d.get() > 0 {
            d.set(d.get() - 1);
        }
    });
    if apply {
        app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    }
    editor_snapshot_free(p.editor);
    editor_tagbar_states_free(p.tagbars);
    #[cfg(have_vte)]
    term_snapshot_free(p.terms);
    saved_layout_free(p.panels.cast());
    apply as Gboolean
}
