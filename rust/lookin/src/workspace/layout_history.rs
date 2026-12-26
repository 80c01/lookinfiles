//! Per-workspace layout history (see workspace/layout_history.rs): back
//! / forward beside the top-bar layout button (Alt+Shift+Left / Right).
//! Records panel visibility, orientation, swaps, split sizes,
//! editor/terminal splits, tab pane moves and tagbar changes once settled;
//! stepping back or forward restores the exact arrangement without closing
//! running terminals.

#![forbid(unsafe_code)]

use crate::core::app_events::AppEvent;
use crate::core::app_events::{app_emit, app_layout_held};
use crate::core::app_types::{App, VirtualLayout, Workspaces};
use crate::editor::editor_notebooks::editor_remove_empty_notebooks;
use crate::editor::editor_tagbar::{editor_tagbar_states_restore, editor_tagbar_states_take, EditorTagbarStates};
#[cfg(have_vte)]
use crate::terminal::term_layout::{term_snapshot_restore, term_snapshot_same_panes, term_snapshot_take, TermSnapshot};
use crate::widgets::panels::panels_resizing;
use crate::workspace::editor_layout::{editor_layout_restore, editor_layout_snapshot, EditorSnapshot};
use crate::workspace::layout_history_stack::{layout_history_same_panels, LayoutHistoryStack};
use crate::workspace::layout_store::SavedLayout;
use crate::workspace::layouts::{layouts_apply_panels, layouts_capture, layouts_preview_active};
use gtk4::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const LAYOUT_HISTORY_MAX: usize = 50;
const SETTLE_DELAY: Duration = Duration::from_millis(150);

struct LayoutEntry {
    panels: Box<SavedLayout>,
    editor: EditorSnapshot,
    tagbars: EditorTagbarStates,
    #[cfg(have_vte)]
    terms: Option<Box<TermSnapshot>>,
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

impl Workspaces {
    /// The state, made on first use
    fn layout_history_made(&self) -> Rc<LayoutHistoryState> {
        self.ext.get_or_init::<LayoutHistoryState>()
    }

    /// The state when there is one (not made)
    fn layout_history(&self) -> Option<Rc<LayoutHistoryState>> {
        self.ext.get::<LayoutHistoryState>()
    }

    /// The history of the current workspace, made on first use (None: no
    /// current workspace)
    fn current_history(&self) -> Option<Rc<LayoutHistory>> {
        if self.current.get() < 0 || self.current.get() >= self.count.get() {
            return None;
        }
        Some(self.layouts[self.current.get() as usize].ext.get_or_init::<LayoutHistory>())
    }

    /// The current workspace's history is empty (None: no current workspace)
    fn current_is_empty(&self) -> Option<bool> {
        self.current_history().map(|h| h.stack.borrow().is_empty())
    }
}

/// The history of a workspace is made (for the tests: made on first
/// record, gone once the workspace is removed)
pub fn layout_history_is_made(ws: &VirtualLayout) -> bool {
    ws.ext.has::<LayoutHistory>()
}

impl Workspaces {
    /// The recording state is made (for the tests: gone after
    /// Workspaces::layout_history_free())
    pub fn layout_history_has_state(&self) -> bool {
        self.layout_history().is_some()
    }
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

impl Workspaces {
    fn cancel_settle(&self) {
        if let Some(id) = self.layout_history().and_then(|st| st.settle_id.take()) {
            id.remove();
        }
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
    let st = app.workspaces.layout_history_made();
    let prev = st.busy.replace(true);
    app_emit(app, AppEvent::ChromeChanged);
    if let Some(st) = app.workspaces.layout_history() {
        st.busy.set(prev);
    }
}

fn capture_entry(app: App) -> Rc<LayoutEntry> {
    let st = app.workspaces.layout_history_made();
    let prev = st.busy.replace(true); // layouts_capture() emits AppEvent::LayoutChanged
    let e = Rc::new(LayoutEntry {
        panels: Box::new(layouts_capture(app, b"")),
        editor: editor_layout_snapshot(app),
        tagbars: editor_tagbar_states_take(app),
        #[cfg(have_vte)]
        terms: term_snapshot_take(app),
    });
    if let Some(st) = app.workspaces.layout_history() {
        st.busy.set(prev);
    }
    e
}

impl LayoutEntry {
    fn same_as(&self, b: &LayoutEntry) -> bool {
        if std::ptr::eq(self, b) {
            return true;
        }
        if !layout_history_same_panels(Some(&self.panels), Some(&b.panels)) {
            return false;
        }
        if !self.editor.same_panes(&b.editor) {
            return false;
        }
        if !self.tagbars.same_as(&b.tagbars) {
            return false;
        }
        #[cfg(have_vte)]
        if self.panels.term_vis && !term_snapshot_same_panes(self.terms.as_deref(), b.terms.as_deref()) {
            return false;
        }
        true
    }
}

fn record_now(app: App, notify: bool) -> bool {
    if app.workspaces.current_history().is_none() {
        return false;
    }
    let next = capture_entry(app);
    let Some(history) = app.workspaces.current_history() else { return false };
    // Compared with no borrow held
    let cur = history.stack.borrow().current().cloned();
    if cur.is_some_and(|cur| cur.same_as(&next)) {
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
    !st.enabled.get()
        || st.busy.get()
        || app.workspaces.switching.get()
        || panels_resizing(app)
        || layouts_preview_active()
}

/// The settle timeout (`app` the application's data)
fn on_settle_timeout(app: App) {
    let Some(st) = app.workspaces.layout_history() else { return };
    drop(st.settle_id.take()); // this source is done
    if quiet(app, &st) {
        return;
    }
    if app_layout_held(app) {
        settle_later(app, &st);
        return;
    }
    record_now(app, true);
}

/// Enable recording after startup finishes and seed the current workspace
pub fn layout_history_init(app: App) {
    let st = app.workspaces.layout_history_made();
    app.workspaces.cancel_settle();
    st.enabled.set(true);
    if app.workspaces.current_is_empty() == Some(true) {
        record_now(app, false);
    }
    notify_chrome(app);
}

impl Workspaces {
    /// Stop any pending timer and free every workspace's history (at exit)
    pub fn layout_history_free(&self) {
        self.cancel_settle();
        for i in 0..self.count.get().max(0) as usize {
            layout_history_workspace_removed(&self.layouts[i]);
        }
        drop(self.ext.take::<LayoutHistoryState>());
    }
}

/// AppEvent::LayoutChanged / AppEvent::LayoutRebuilt subscriber
pub fn layout_history_on_change(app: App) {
    let Some(st) = app.workspaces.layout_history() else {
        return;
    };
    if quiet(app, &st) {
        return;
    }
    settle_later(app, &st);
}

/// Flush any pending change before leaving the current workspace
pub fn layout_history_flush(app: App) {
    let Some(st) = app.workspaces.layout_history() else {
        app.workspaces.cancel_settle();
        return;
    };
    if quiet(app, &st) {
        app.workspaces.cancel_settle();
        return;
    }
    if let Some(id) = st.settle_id.take() {
        id.remove();
        record_now(app, false);
    }
}

/// Another workspace was shown: seed its history if empty and refresh buttons
pub fn layout_history_workspace_changed(app: App) {
    match app.workspaces.layout_history() {
        Some(st) if st.enabled.get() => {}
        _ => return,
    }
    app.workspaces.cancel_settle();
    if app.workspaces.current_is_empty() == Some(true) {
        record_now(app, false);
    }
    notify_chrome(app);
}

/// Reset the current workspace's history to a single initial entry (new workspace)
pub fn layout_history_reset_current(app: App) {
    match app.workspaces.layout_history() {
        Some(st) if st.enabled.get() => {}
        _ => return,
    }
    app.workspaces.cancel_settle();
    if let Some(history) = app.workspaces.current_history() {
        let old = std::mem::replace(&mut *history.stack.borrow_mut(), LayoutHistoryStack::new(LAYOUT_HISTORY_MAX));
        drop(old); // the entries freed with no borrow held
        record_now(app, false);
    }
    notify_chrome(app);
}

/// Free the history of a workspace being removed
pub fn layout_history_workspace_removed(ws: &VirtualLayout) {
    drop(ws.ext.take::<LayoutHistory>());
}

fn step(app: App, back: bool) {
    let Some(st) = app.workspaces.layout_history() else {
        return;
    };
    if !st.enabled.get() || st.busy.get() || app.workspaces.switching.get() || layouts_preview_active() {
        return;
    }
    layout_history_flush(app);
    let Some(history) = app.workspaces.current_history() else { return };
    let target = {
        let mut stack = history.stack.borrow_mut();
        match if back { stack.back() } else { stack.forward() } {
            Some(e) => e.clone(),
            None => return,
        }
    };
    // The entry is shared meanwhile (nothing records while busy)
    if let Some(st) = app.workspaces.layout_history() {
        st.busy.set(true);
    }
    editor_layout_restore(app, &target.editor, None);
    #[cfg(have_vte)]
    term_snapshot_restore(app, target.terms.as_deref(), None);
    editor_remove_empty_notebooks(app);
    layouts_apply_panels(app, Some(&target.panels));
    editor_tagbar_states_restore(app, &target.tagbars);
    app_emit(app, AppEvent::ChromeChanged);
    if let Some(st) = app.workspaces.layout_history() {
        st.busy.set(false);
    }
}

/// Step back in the current workspace's layout history
pub fn layout_history_back(app: App) {
    step(app, true);
}

/// Step forward in the current workspace's layout history
pub fn layout_history_forward(app: App) {
    step(app, false);
}

impl Workspaces {
    /// Whether the current workspace can step back (back == true) or forward
    pub fn layout_history_can_go(&self, back: bool) -> bool {
        if self.current.get() < 0 || self.current.get() >= self.count.get() {
            return false;
        }
        let Some(h) = self.layouts[self.current.get() as usize].ext.get::<LayoutHistory>() else {
            return false;
        };
        let stack = h.stack.borrow();
        if back {
            stack.can_back()
        } else {
            stack.can_forward()
        }
    }
}
