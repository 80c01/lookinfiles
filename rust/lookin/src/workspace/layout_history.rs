//! Per-workspace layout history (see src/workspace/layout_history.h): back
//! / forward beside the top-bar layout button (Alt+Shift+Left / Right).
//! Records panel visibility, orientation, swaps, split sizes,
//! editor/terminal splits, tab pane moves and tagbar changes once settled;
//! stepping back or forward restores the exact arrangement without closing
//! running terminals.

use crate::core::app_events::{app_emit, app_layout_held, APP_EVENT_CHROME_CHANGED};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::editor::editor_notebooks::editor_remove_empty_notebooks;
use crate::editor::editor_tagbar::{editor_tagbar_states_free, editor_tagbar_states_restore, editor_tagbar_states_same,
                                   editor_tagbar_states_take, EditorTagbarStates};
use crate::glib::{Gboolean, FALSE};
#[cfg(have_vte)]
use crate::terminal::term_layout::{term_snapshot_free, term_snapshot_restore, term_snapshot_same_panes,
                                   term_snapshot_take, TermSnapshot};
use crate::widgets::panels::panels_is_resizing;
use crate::workspace::editor_layout::{editor_layout_restore, editor_layout_snapshot, editor_snapshot_free,
                                      editor_snapshot_same_panes, EditorSnapshot};
use crate::workspace::layout_history_stack::{layout_history_same_panels, layout_history_stack_back,
                                             layout_history_stack_can_back, layout_history_stack_can_forward,
                                             layout_history_stack_clear, layout_history_stack_current,
                                             layout_history_stack_forward, layout_history_stack_free,
                                             layout_history_stack_length, layout_history_stack_new,
                                             layout_history_stack_push, LayoutHistoryStack};
use crate::workspace::layout_store::{saved_layout_free, SavedLayout};
use crate::workspace::layouts::{layouts_apply_panels, layouts_capture, layouts_preview_active};
use gtk4::glib::ffi as gl;
use std::ffi::{c_uint, c_void};
use std::ptr::null_mut;

const LAYOUT_HISTORY_MAX: c_uint = 50;
const SETTLE_DELAY_MS: c_uint = 150;

struct LayoutEntry {
    panels: *mut SavedLayout,
    editor: *mut EditorSnapshot,
    tagbars: *mut EditorTagbarStates,
    #[cfg(have_vte)]
    terms: *mut TermSnapshot,
}

/// struct LayoutHistory (ws->layout_history)
struct LayoutHistory {
    stack: *mut LayoutHistoryStack,
}

/// struct LayoutHistoryState (app->layout_history_state)
#[derive(Default)]
struct LayoutHistoryState {
    enabled: bool,
    busy: bool,     // capturing, restoring or updating chrome
    settle_id: c_uint, // pending settle timeout, 0 = none
}

unsafe extern "C" fn entry_free(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let e = Box::from_raw(data as *mut LayoutEntry);
    saved_layout_free(e.panels.cast());
    editor_snapshot_free(e.editor);
    editor_tagbar_states_free(e.tagbars);
    #[cfg(have_vte)]
    term_snapshot_free(e.terms);
}

unsafe fn state_get<'a>(app: *mut AppData) -> Option<&'a mut LayoutHistoryState> {
    if app.is_null() {
        return None;
    }
    if (*app).layout_history_state.is_null() {
        (*app).layout_history_state = Box::into_raw(Box::<LayoutHistoryState>::default()).cast();
    }
    Some(&mut *((*app).layout_history_state as *mut LayoutHistoryState))
}

/// The state when there is one (not made)
unsafe fn state_of<'a>(app: *mut AppData) -> Option<&'a mut LayoutHistoryState> {
    if app.is_null() || (*app).layout_history_state.is_null() {
        None
    } else {
        Some(&mut *((*app).layout_history_state as *mut LayoutHistoryState))
    }
}

unsafe fn current_stack(app: *mut AppData) -> *mut LayoutHistoryStack {
    if app.is_null() || (*app).current_ws < 0 || (*app).current_ws >= (*app).num_workspaces {
        return null_mut();
    }
    let ws = &mut (&mut (*app).workspaces)[(*app).current_ws as usize];
    if ws.layout_history.is_null() {
        let h = Box::new(LayoutHistory { stack: layout_history_stack_new(LAYOUT_HISTORY_MAX, Some(entry_free)) });
        ws.layout_history = Box::into_raw(h).cast();
    }
    (*(ws.layout_history as *mut LayoutHistory)).stack
}

unsafe fn cancel_settle(app: *mut AppData) {
    if let Some(st) = state_of(app) {
        if st.settle_id != 0 {
            gl::g_source_remove(st.settle_id);
            st.settle_id = 0;
        }
    }
}

unsafe fn notify_chrome(app: *mut AppData) {
    let Some(st) = state_get(app) else {
        return;
    };
    let prev = st.busy;
    st.busy = true;
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    if let Some(st) = state_of(app) {
        st.busy = prev;
    }
}

unsafe fn capture_entry(app: *mut AppData) -> *mut LayoutEntry {
    let st = state_get(app).unwrap();
    let prev = st.busy;
    st.busy = true; // layouts_capture() emits APP_EVENT_LAYOUT_CHANGED
    let e = Box::new(LayoutEntry { panels: layouts_capture(app, c"".as_ptr()), editor: editor_layout_snapshot(app),
                                   tagbars: editor_tagbar_states_take(app),
                                   #[cfg(have_vte)]
                                   terms: term_snapshot_take(app) });
    if let Some(st) = state_of(app) {
        st.busy = prev;
    }
    Box::into_raw(e)
}

unsafe fn entries_same(a: *const LayoutEntry, b: *const LayoutEntry) -> bool {
    if a == b {
        return true;
    }
    if a.is_null() || b.is_null() {
        return false;
    }
    let (a, b) = (&*a, &*b);
    if layout_history_same_panels(a.panels, b.panels) == FALSE {
        return false;
    }
    if editor_snapshot_same_panes(a.editor, b.editor) == FALSE {
        return false;
    }
    if editor_tagbar_states_same(a.tagbars, b.tagbars) == FALSE {
        return false;
    }
    #[cfg(have_vte)]
    if (*a.panels).term_vis != FALSE && term_snapshot_same_panes(a.terms, b.terms) == FALSE {
        return false;
    }
    true
}

unsafe fn record_now(app: *mut AppData, notify: bool) -> bool {
    let stack = current_stack(app);
    if stack.is_null() {
        return false;
    }
    let next = capture_entry(app);
    let cur = layout_history_stack_current(stack) as *const LayoutEntry;
    if !cur.is_null() && entries_same(cur, next) {
        entry_free(next.cast());
        return false;
    }
    layout_history_stack_push(stack, next.cast());
    if notify {
        notify_chrome(app);
    }
    true
}

/// Not now: disabled, busy, switching, resizing or previewing
unsafe fn quiet(app: *mut AppData, st: &LayoutHistoryState) -> bool {
    !st.enabled || st.busy || (*app).switching_ws != FALSE || panels_is_resizing(app) != FALSE
    || layouts_preview_active() != FALSE
}

unsafe extern "C" fn on_settle_timeout(data: *mut c_void) -> Gboolean {
    let app = data as *mut AppData;
    let Some(st) = state_of(app) else {
        return gl::G_SOURCE_REMOVE;
    };
    st.settle_id = 0;
    if quiet(app, st) {
        return gl::G_SOURCE_REMOVE;
    }
    if app_layout_held(app) != FALSE {
        st.settle_id = gl::g_timeout_add(SETTLE_DELAY_MS, Some(on_settle_timeout), app.cast());
        return gl::G_SOURCE_REMOVE;
    }
    record_now(app, true);
    gl::G_SOURCE_REMOVE
}

/// Enable recording after startup finishes and seed the current workspace
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn layout_history_init(app: *mut AppData) {
    let Some(st) = state_get(app) else {
        return;
    };
    cancel_settle(app);
    st.enabled = true;
    let stack = current_stack(app);
    if !stack.is_null() && layout_history_stack_length(stack) == 0 {
        record_now(app, false);
    }
    notify_chrome(app);
}

/// Stop any pending timer and free every workspace's history (at exit)
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn layout_history_free(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    cancel_settle(app);
    for i in 0..(*app).num_workspaces.max(0) as usize {
        layout_history_workspace_removed(&mut (&mut (*app).workspaces)[i]);
    }
    if !(*app).layout_history_state.is_null() {
        drop(Box::from_raw((*app).layout_history_state as *mut LayoutHistoryState));
        (*app).layout_history_state = null_mut();
    }
}

/// APP_EVENT_LAYOUT_CHANGED / APP_EVENT_LAYOUT_REBUILT subscriber
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn layout_history_on_change(app: *mut AppData) {
    let Some(st) = state_of(app) else {
        return;
    };
    if quiet(app, st) {
        return;
    }
    if st.settle_id != 0 {
        gl::g_source_remove(st.settle_id);
    }
    st.settle_id = gl::g_timeout_add(SETTLE_DELAY_MS, Some(on_settle_timeout), app.cast());
}

/// Flush any pending change before leaving the current workspace
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn layout_history_flush(app: *mut AppData) {
    let Some(st) = state_of(app) else {
        cancel_settle(app);
        return;
    };
    if quiet(app, st) {
        cancel_settle(app);
        return;
    }
    if st.settle_id != 0 {
        gl::g_source_remove(st.settle_id);
        st.settle_id = 0;
        record_now(app, false);
    }
}

/// Another workspace was shown: seed its history if empty and refresh buttons
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn layout_history_workspace_changed(app: *mut AppData) {
    match state_of(app) {
        Some(st) if st.enabled => {}
        _ => return,
    }
    cancel_settle(app);
    let stack = current_stack(app);
    if !stack.is_null() && layout_history_stack_length(stack) == 0 {
        record_now(app, false);
    }
    notify_chrome(app);
}

/// Reset the current workspace's history to a single initial entry (new workspace)
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn layout_history_reset_current(app: *mut AppData) {
    match state_of(app) {
        Some(st) if st.enabled => {}
        _ => return,
    }
    cancel_settle(app);
    let stack = current_stack(app);
    if !stack.is_null() {
        layout_history_stack_clear(stack);
        record_now(app, false);
    }
    notify_chrome(app);
}

/// Free the history of a workspace being removed
///
/// # Safety
/// `ws` NULL or a workspace.
#[no_mangle]
pub unsafe extern "C" fn layout_history_workspace_removed(ws: *mut VirtualLayout) {
    if !ws.is_null() && !(*ws).layout_history.is_null() {
        let h = Box::from_raw((*ws).layout_history as *mut LayoutHistory);
        layout_history_stack_free(h.stack);
        (*ws).layout_history = null_mut();
    }
}

unsafe fn step(app: *mut AppData, back: bool) {
    let Some(st) = state_of(app) else {
        return;
    };
    if !st.enabled || st.busy || (*app).switching_ws != FALSE || layouts_preview_active() != FALSE {
        return;
    }
    layout_history_flush(app);
    let stack = current_stack(app);
    if stack.is_null() {
        return;
    }
    let target = if back { layout_history_stack_back(stack) } else { layout_history_stack_forward(stack) }
                 as *const LayoutEntry;
    if target.is_null() {
        return;
    }
    let target = &*target;
    if let Some(st) = state_of(app) {
        st.busy = true;
    }
    editor_layout_restore(app, target.editor, null_mut());
    #[cfg(have_vte)]
    term_snapshot_restore(app, target.terms, null_mut());
    editor_remove_empty_notebooks(app);
    layouts_apply_panels(app, target.panels);
    editor_tagbar_states_restore(app, target.tagbars);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    if let Some(st) = state_of(app) {
        st.busy = false;
    }
}

/// Step back in the current workspace's layout history
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn layout_history_back(app: *mut AppData) {
    step(app, true);
}

/// Step forward in the current workspace's layout history
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn layout_history_forward(app: *mut AppData) {
    step(app, false);
}

/// Whether the current workspace can step back (back == TRUE) or forward
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn layout_history_can_go(app: *mut AppData, back: Gboolean) -> Gboolean {
    if app.is_null() || (*app).current_ws < 0 || (*app).current_ws >= (*app).num_workspaces {
        return FALSE;
    }
    let h = (&(*app).workspaces)[(*app).current_ws as usize].layout_history as *mut LayoutHistory;
    if h.is_null() || (*h).stack.is_null() {
        return FALSE;
    }
    if back != FALSE {
        layout_history_stack_can_back((*h).stack)
    } else {
        layout_history_stack_can_forward((*h).stack)
    }
}

