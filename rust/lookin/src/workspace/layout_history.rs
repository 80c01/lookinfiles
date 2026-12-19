//! Per-workspace layout history (see workspace/layout_history.rs): back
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
use crate::workspace::layout_history_stack::{layout_history_same_panels, LayoutHistoryStack};
use crate::workspace::layout_store::SavedLayout;
use crate::workspace::layouts::{layouts_apply_panels, layouts_capture, layouts_preview_active};
use gtk4::glib;
use std::ptr::null_mut;
use std::time::Duration;

const LAYOUT_HISTORY_MAX: usize = 50;
const SETTLE_DELAY: Duration = Duration::from_millis(150);

struct LayoutEntry {
    panels: Box<SavedLayout>,
    editor: *mut EditorSnapshot,
    tagbars: *mut EditorTagbarStates,
    #[cfg(have_vte)]
    terms: *mut TermSnapshot,
}

/// struct LayoutHistory (ws->layout_history)
struct LayoutHistory {
    stack: LayoutHistoryStack<Box<LayoutEntry>>,
}

/// struct LayoutHistoryState (app->layout_history_state)
#[derive(Default)]
struct LayoutHistoryState {
    enabled: bool,
    busy: bool,     // capturing, restoring or updating chrome
    settle_id: Option<glib::SourceId>, // pending settle timeout
}

impl Drop for LayoutEntry {
    fn drop(&mut self) {
        // SAFETY: the snapshots the entry owns, freed once
        unsafe {
            editor_snapshot_free(self.editor);
            editor_tagbar_states_free(self.tagbars);
            #[cfg(have_vte)]
            term_snapshot_free(self.terms);
        }
    }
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

unsafe fn current_stack<'a>(app: *mut AppData) -> Option<&'a mut LayoutHistoryStack<Box<LayoutEntry>>> {
    if app.is_null() || (*app).current_ws < 0 || (*app).current_ws >= (*app).num_workspaces {
        return None;
    }
    let ws = &mut (&mut (*app).workspaces)[(*app).current_ws as usize];
    if ws.layout_history.is_null() {
        let h = Box::new(LayoutHistory { stack: LayoutHistoryStack::new(LAYOUT_HISTORY_MAX) });
        ws.layout_history = Box::into_raw(h).cast();
    }
    Some(&mut (*(ws.layout_history as *mut LayoutHistory)).stack)
}

/// The entries of a workspace's history, and the index of the current one
pub fn layout_history_length(ws: &VirtualLayout) -> (usize, usize) {
    // SAFETY: NULL or the LayoutHistory of current_stack()
    match unsafe { (ws.layout_history as *const LayoutHistory).as_ref() } {
        Some(h) => (h.stack.len(), h.stack.position()),
        None => (0, 0),
    }
}

unsafe fn cancel_settle(app: *mut AppData) {
    if let Some(id) = state_of(app).and_then(|st| st.settle_id.take()) {
        id.remove();
    }
}

/// (Re)start the settle timeout: a change is recorded once it settled
fn settle_later(app: *mut AppData, st: &mut LayoutHistoryState) {
    if let Some(id) = st.settle_id.take() {
        id.remove();
    }
    st.settle_id = Some(glib::timeout_add_local_once(SETTLE_DELAY, move || on_settle_timeout(app)));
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

unsafe fn capture_entry(app: *mut AppData) -> Box<LayoutEntry> {
    let st = state_get(app).unwrap();
    let prev = st.busy;
    st.busy = true; // layouts_capture() emits APP_EVENT_LAYOUT_CHANGED
    let e = Box::new(LayoutEntry { panels: Box::new(layouts_capture(app, b"")), editor: editor_layout_snapshot(app),
                                   tagbars: editor_tagbar_states_take(app),
                                   #[cfg(have_vte)]
                                   terms: term_snapshot_take(app) });
    if let Some(st) = state_of(app) {
        st.busy = prev;
    }
    e
}

unsafe fn entries_same(a: &LayoutEntry, b: &LayoutEntry) -> bool {
    if std::ptr::eq(a, b) {
        return true;
    }
    if !layout_history_same_panels(Some(&a.panels), Some(&b.panels)) {
        return false;
    }
    if editor_snapshot_same_panes(a.editor, b.editor) == FALSE {
        return false;
    }
    if editor_tagbar_states_same(a.tagbars, b.tagbars) == FALSE {
        return false;
    }
    #[cfg(have_vte)]
    if a.panels.term_vis != FALSE && term_snapshot_same_panes(a.terms, b.terms) == FALSE {
        return false;
    }
    true
}

unsafe fn record_now(app: *mut AppData, notify: bool) -> bool {
    if current_stack(app).is_none() {
        return false;
    }
    let next = capture_entry(app);
    let Some(stack) = current_stack(app) else { return false };
    if stack.current().is_some_and(|cur| entries_same(cur, &next)) {
        return false;
    }
    stack.push(next);
    if notify {
        notify_chrome(app);
    }
    true
}

/// Not now: disabled, busy, switching, resizing or previewing
unsafe fn quiet(app: *mut AppData, st: &LayoutHistoryState) -> bool {
    !st.enabled || st.busy || (*app).switching_ws != FALSE || panels_is_resizing(app) != FALSE
    || layouts_preview_active()
}

/// The settle timeout (`app` the application's data)
fn on_settle_timeout(app: *mut AppData) {
    // SAFETY: the application (step 6)
    unsafe {
        let Some(st) = state_of(app) else { return };
        drop(st.settle_id.take()); // this source is done
        if quiet(app, st) {
            return;
        }
        if app_layout_held(app) != FALSE {
            settle_later(app, st);
            return;
        }
        record_now(app, true);
    }
}

/// Enable recording after startup finishes and seed the current workspace
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn layout_history_init(app: *mut AppData) {
    let Some(st) = state_get(app) else {
        return;
    };
    cancel_settle(app);
    st.enabled = true;
    if current_stack(app).is_some_and(|s| s.is_empty()) {
        record_now(app, false);
    }
    notify_chrome(app);
}

/// Stop any pending timer and free every workspace's history (at exit)
///
/// # Safety
/// `app` NULL or the application's data.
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
pub unsafe extern "C" fn layout_history_on_change(app: *mut AppData) {
    let Some(st) = state_of(app) else {
        return;
    };
    if quiet(app, st) {
        return;
    }
    settle_later(app, st);
}

/// Flush any pending change before leaving the current workspace
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn layout_history_flush(app: *mut AppData) {
    let Some(st) = state_of(app) else {
        cancel_settle(app);
        return;
    };
    if quiet(app, st) {
        cancel_settle(app);
        return;
    }
    if let Some(id) = st.settle_id.take() {
        id.remove();
        record_now(app, false);
    }
}

/// Another workspace was shown: seed its history if empty and refresh buttons
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn layout_history_workspace_changed(app: *mut AppData) {
    match state_of(app) {
        Some(st) if st.enabled => {}
        _ => return,
    }
    cancel_settle(app);
    if current_stack(app).is_some_and(|s| s.is_empty()) {
        record_now(app, false);
    }
    notify_chrome(app);
}

/// Reset the current workspace's history to a single initial entry (new workspace)
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn layout_history_reset_current(app: *mut AppData) {
    match state_of(app) {
        Some(st) if st.enabled => {}
        _ => return,
    }
    cancel_settle(app);
    if let Some(stack) = current_stack(app) {
        stack.clear();
        record_now(app, false);
    }
    notify_chrome(app);
}

/// Free the history of a workspace being removed
///
/// # Safety
/// `ws` NULL or a workspace.
pub unsafe extern "C" fn layout_history_workspace_removed(ws: *mut VirtualLayout) {
    if !ws.is_null() && !(*ws).layout_history.is_null() {
        drop(Box::from_raw((*ws).layout_history as *mut LayoutHistory));
        (*ws).layout_history = null_mut();
    }
}

unsafe fn step(app: *mut AppData, back: bool) {
    let Some(st) = state_of(app) else {
        return;
    };
    if !st.enabled || st.busy || (*app).switching_ws != FALSE || layouts_preview_active() {
        return;
    }
    layout_history_flush(app);
    let Some(stack) = current_stack(app) else { return };
    let target: *const LayoutEntry = match if back { stack.back() } else { stack.forward() } {
        Some(e) => &**e,
        None => return,
    };
    // The entry stays in the stack meanwhile: nothing records while busy
    let target = &*target;
    if let Some(st) = state_of(app) {
        st.busy = true;
    }
    editor_layout_restore(app, target.editor, null_mut());
    #[cfg(have_vte)]
    term_snapshot_restore(app, target.terms, null_mut());
    editor_remove_empty_notebooks(app);
    layouts_apply_panels(app, Some(&target.panels));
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
pub unsafe extern "C" fn layout_history_back(app: *mut AppData) {
    step(app, true);
}

/// Step forward in the current workspace's layout history
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn layout_history_forward(app: *mut AppData) {
    step(app, false);
}

/// Whether the current workspace can step back (back == TRUE) or forward
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn layout_history_can_go(app: *mut AppData, back: Gboolean) -> Gboolean {
    if app.is_null() || (*app).current_ws < 0 || (*app).current_ws >= (*app).num_workspaces {
        return FALSE;
    }
    let h = (&(*app).workspaces)[(*app).current_ws as usize].layout_history as *mut LayoutHistory;
    let Some(h) = h.as_ref() else { return FALSE };
    (if back != FALSE { h.stack.can_back() } else { h.stack.can_forward() }) as Gboolean
}

