//! Per-workspace layout history (see workspace/layout_history.rs): back
//! / forward beside the top-bar layout button (Alt+Shift+Left / Right).
//! Records panel visibility, orientation, swaps, split sizes,
//! editor/terminal splits, tab pane moves and tagbar changes once settled;
//! stepping back or forward restores the exact arrangement without closing
//! running terminals.

use crate::core::app_events::{app_emit, app_layout_held, APP_EVENT_CHROME_CHANGED};
use crate::core::app_types::{app_static, App, AppData, VirtualLayout};
use crate::editor::editor_notebooks::editor_remove_empty_notebooks;
use crate::editor::editor_tagbar::{editor_tagbar_states_free, editor_tagbar_states_restore, editor_tagbar_states_same,
                                   editor_tagbar_states_take, EditorTagbarStates};
use crate::glib::{Gboolean, FALSE};
#[cfg(have_vte)]
use crate::terminal::term_layout::{term_snapshot_free, term_snapshot_restore, term_snapshot_same_panes,
                                   term_snapshot_take, TermSnapshot};
use crate::widgets::panels::panels_resizing;
use crate::workspace::editor_layout::{editor_layout_restore, editor_layout_snapshot,
                                      editor_snapshot_same_panes, EditorSnapshot};
use crate::workspace::layout_history_stack::{layout_history_same_panels, LayoutHistoryStack};
use crate::workspace::layout_store::SavedLayout;
use crate::workspace::layouts::{layouts_apply_panels, layouts_capture, layouts_preview_active};
use gtk4::glib;
use std::cell::{Cell, RefCell};
#[cfg(have_vte)]
use std::ptr::null_mut;
use std::rc::Rc;
use std::time::Duration;

const LAYOUT_HISTORY_MAX: usize = 50;
const SETTLE_DELAY: Duration = Duration::from_millis(150);

struct LayoutEntry {
    panels: Box<SavedLayout>,
    editor: EditorSnapshot,
    tagbars: *mut EditorTagbarStates,
    #[cfg(have_vte)]
    terms: *mut TermSnapshot,
}

/// The history of a workspace (in its Ext); an entry is shared while it
/// is restored or compared, with no borrow held
struct LayoutHistory {
    stack: RefCell<LayoutHistoryStack<Rc<LayoutEntry>>>,
}

impl Default for LayoutHistory {
    fn default() -> Self {
        LayoutHistory { stack: RefCell::new(LayoutHistoryStack::new(LAYOUT_HISTORY_MAX)) }
    }
}

/// The recording state (in the application's Ext)
#[derive(Default)]
struct LayoutHistoryState {
    enabled: Cell<bool>,
    busy: Cell<bool>,                        // capturing, restoring or updating chrome
    settle_id: Cell<Option<glib::SourceId>>, // pending settle timeout
}

impl Drop for LayoutEntry {
    fn drop(&mut self) {
        // SAFETY: the snapshots the entry owns, freed once
        unsafe {
            editor_tagbar_states_free(self.tagbars);
            #[cfg(have_vte)]
            term_snapshot_free(self.terms);
        }
    }
}

/// The state, made on first use
fn state_get(app: App) -> Rc<LayoutHistoryState> {
    app.ext.get_or_init::<LayoutHistoryState>()
}

/// The state when there is one (not made)
fn state_of(app: App) -> Option<Rc<LayoutHistoryState>> {
    app.ext.get::<LayoutHistoryState>()
}

/// The history of the current workspace, made on first use (None: no
/// current workspace)
fn current_history(app: App) -> Option<Rc<LayoutHistory>> {
    if app.current_ws.get() < 0 || app.current_ws.get() >= app.num_workspaces.get() {
        return None;
    }
    Some(app.workspaces[app.current_ws.get() as usize].ext.get_or_init::<LayoutHistory>())
}

/// The current workspace's history is empty (None: no current workspace)
fn current_is_empty(app: App) -> Option<bool> {
    current_history(app).map(|h| h.stack.borrow().is_empty())
}

/// The history of a workspace is made (for the tests: made on first
/// record, gone once the workspace is removed)
pub fn layout_history_is_made(ws: &VirtualLayout) -> bool {
    ws.ext.has::<LayoutHistory>()
}

/// The recording state is made (for the tests: gone after
/// layout_history_free())
pub fn layout_history_has_state(app: *mut AppData) -> bool {
    !app.is_null() && state_of(app_static(app)).is_some()
}

/// The entries of a workspace's history, and the index of the current one
pub fn layout_history_length(ws: &VirtualLayout) -> (usize, usize) {
    match ws.ext.get::<LayoutHistory>() {
        Some(h) => {
            let stack = h.stack.borrow();
            (stack.len(), stack.position())
        }
        None => (0, 0),
    }
}

fn cancel_settle(app: App) {
    if let Some(id) = state_of(app).and_then(|st| st.settle_id.take()) {
        id.remove();
    }
}

/// (Re)start the settle timeout: a change is recorded once it settled
fn settle_later(app: App, st: &LayoutHistoryState) {
    if let Some(id) = st.settle_id.take() {
        id.remove();
    }
    st.settle_id.set(Some(glib::timeout_add_local_once(SETTLE_DELAY, move || on_settle_timeout(app))));
}

fn notify_chrome(app: App) {
    let st = state_get(app);
    let prev = st.busy.replace(true);
    app_emit(app.as_raw(), APP_EVENT_CHROME_CHANGED);
    if let Some(st) = state_of(app) {
        st.busy.set(prev);
    }
}

fn capture_entry(app: App) -> Rc<LayoutEntry> {
    let st = state_get(app);
    let raw = app.as_raw();
    let prev = st.busy.replace(true); // layouts_capture() emits APP_EVENT_LAYOUT_CHANGED
    // SAFETY: the application; the snapshots are owned by the entry
    let e = unsafe {
        Rc::new(LayoutEntry { panels: Box::new(layouts_capture(raw, b"")), editor: editor_layout_snapshot(raw),
                              tagbars: editor_tagbar_states_take(raw),
                              #[cfg(have_vte)]
                              terms: term_snapshot_take(raw) })
    };
    if let Some(st) = state_of(app) {
        st.busy.set(prev);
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
    if !editor_snapshot_same_panes(&a.editor, &b.editor) {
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

fn record_now(app: App, notify: bool) -> bool {
    if current_history(app).is_none() {
        return false;
    }
    let next = capture_entry(app);
    let Some(history) = current_history(app) else { return false };
    // Compared with no borrow held
    let cur = history.stack.borrow().current().cloned();
    // SAFETY: the snapshots of both entries are live (owned by them)
    if cur.is_some_and(|cur| unsafe { entries_same(&cur, &next) }) {
        return false;
    }
    history.stack.borrow_mut().push(next);
    if notify {
        notify_chrome(app);
    }
    true
}

/// Not now: disabled, busy, switching, resizing or previewing
fn quiet(app: App, st: &LayoutHistoryState) -> bool {
    !st.enabled.get() || st.busy.get() || app.switching_ws.get() || panels_resizing(app.as_raw())
    || layouts_preview_active()
}

/// The settle timeout (`app` the application's data)
fn on_settle_timeout(app: App) {
    let Some(st) = state_of(app) else { return };
    drop(st.settle_id.take()); // this source is done
    if quiet(app, &st) {
        return;
    }
    if app_layout_held(app.as_raw()) != FALSE {
        settle_later(app, &st);
        return;
    }
    record_now(app, true);
}

/// Enable recording after startup finishes and seed the current workspace
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn layout_history_init(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let st = state_get(app);
    cancel_settle(app);
    st.enabled.set(true);
    if current_is_empty(app) == Some(true) {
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
    let app = app_static(app);
    cancel_settle(app);
    for i in 0..app.num_workspaces.get().max(0) as usize {
        layout_history_workspace_removed(std::ptr::from_ref(&app.workspaces[i]).cast_mut());
    }
    drop(app.ext.take::<LayoutHistoryState>());
}

/// APP_EVENT_LAYOUT_CHANGED / APP_EVENT_LAYOUT_REBUILT subscriber
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn layout_history_on_change(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let Some(st) = state_of(app) else {
        return;
    };
    if quiet(app, &st) {
        return;
    }
    settle_later(app, &st);
}

/// Flush any pending change before leaving the current workspace
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn layout_history_flush(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let Some(st) = state_of(app) else {
        cancel_settle(app);
        return;
    };
    if quiet(app, &st) {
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
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    match state_of(app) {
        Some(st) if st.enabled.get() => {}
        _ => return,
    }
    cancel_settle(app);
    if current_is_empty(app) == Some(true) {
        record_now(app, false);
    }
    notify_chrome(app);
}

/// Reset the current workspace's history to a single initial entry (new workspace)
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn layout_history_reset_current(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    match state_of(app) {
        Some(st) if st.enabled.get() => {}
        _ => return,
    }
    cancel_settle(app);
    if let Some(history) = current_history(app) {
        let old = std::mem::replace(&mut *history.stack.borrow_mut(), LayoutHistoryStack::new(LAYOUT_HISTORY_MAX));
        drop(old); // the entries freed with no borrow held
        record_now(app, false);
    }
    notify_chrome(app);
}

/// Free the history of a workspace being removed
///
/// # Safety
/// `ws` NULL or a workspace.
pub unsafe extern "C" fn layout_history_workspace_removed(ws: *mut VirtualLayout) {
    if let Some(ws) = ws.as_ref() {
        drop(ws.ext.take::<LayoutHistory>());
    }
}

fn step(app: App, back: bool) {
    let Some(st) = state_of(app) else {
        return;
    };
    if !st.enabled.get() || st.busy.get() || app.switching_ws.get() || layouts_preview_active() {
        return;
    }
    // SAFETY: the application
    unsafe { layout_history_flush(app.as_raw()) };
    let Some(history) = current_history(app) else { return };
    let target = {
        let mut stack = history.stack.borrow_mut();
        match if back { stack.back() } else { stack.forward() } {
            Some(e) => e.clone(),
            None => return,
        }
    };
    // The entry is shared meanwhile (nothing records while busy)
    if let Some(st) = state_of(app) {
        st.busy.set(true);
    }
    let raw = app.as_raw();
    editor_layout_restore(raw, &target.editor, None);
    // SAFETY: the snapshots the entry owns
    unsafe {
        #[cfg(have_vte)]
        term_snapshot_restore(raw, target.terms, null_mut());
        editor_remove_empty_notebooks(raw);
        layouts_apply_panels(raw, Some(&target.panels));
        editor_tagbar_states_restore(raw, target.tagbars);
    }
    app_emit(raw, APP_EVENT_CHROME_CHANGED);
    if let Some(st) = state_of(app) {
        st.busy.set(false);
    }
}

/// Step back in the current workspace's layout history
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn layout_history_back(app: *mut AppData) {
    if !app.is_null() {
        step(app_static(app), true);
    }
}

/// Step forward in the current workspace's layout history
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn layout_history_forward(app: *mut AppData) {
    if !app.is_null() {
        step(app_static(app), false);
    }
}

/// Whether the current workspace can step back (back == TRUE) or forward
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn layout_history_can_go(app: *mut AppData, back: Gboolean) -> Gboolean {
    if app.is_null() {
        return FALSE;
    }
    let app = app_static(app);
    if app.current_ws.get() < 0 || app.current_ws.get() >= app.num_workspaces.get() {
        return FALSE;
    }
    let Some(h) = app.workspaces[app.current_ws.get() as usize].ext.get::<LayoutHistory>() else { return FALSE };
    let stack = h.stack.borrow();
    (if back != FALSE { stack.can_back() } else { stack.can_forward() }) as Gboolean
}

