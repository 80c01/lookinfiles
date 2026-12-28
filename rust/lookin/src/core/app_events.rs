//! The application event bus: lower-level modules
//! tell the window chrome that something changed without depending on it.
//! Handlers run synchronously, in subscription order, before app_emit()
//! returns.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::glib::{self};
use std::cell::RefCell;
use std::ffi::c_void;

/// The number of events
pub const EVENT_COUNT: usize = AppEvent::ALL.len();

// The events (AppEvent), numbered from 0
/// What a module tells the rest of the window
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AppEvent {
    ChromeChanged,
    /// Selection, file info or editor mode shown in the status bar changed
    StatusChanged,
    /// Language server diagnostics changed for a file: refresh Problems panel
    DiagnosticsChanged,
    /// Panel visibility or split fractions changed: snapshot the current workspace
    LayoutChanged,
    /// Panes were shown, hidden or rebuilt: re-apply the saved split positions
    LayoutRebuilt,
    /// Files were created, renamed or saved on disk: refresh the explorer listing
    FilesChanged,
    /// The file shown in the preview changed (saved, Org state toggled): re-render it
    PreviewStale,
    /// The repository state changed (.git updated): refresh the Git badges in the tree
    GitStatusChanged,
    /// A panel asked for the keyboard focus to go to the next / previous panel
    /// (Emacs C-x o, Vim Ctrl+W w / W, Notepad F6 / Shift+F6)
    FocusNextPanel,
    FocusPrevPanel,
    /// A panel asked to close the focused editor tab, else the current one if
    /// it is on screen (Vim Ctrl+W c from the explorer, viewer or a list page)
    CloseTab,
    /// The bookmarks view or the workspace map asked to save workspace
    /// app.requests.session_save as a bookmark / the bookmarks view to open the
    /// saved workspace in app.requests.session_open (taken by the handler)
    SaveWorkspaceBookmark,
    OpenWorkspaceBookmark,
    /// Deep Search asked to save its criteria as a bookmark / the bookmarks
    /// view asked to run the saved search in app.requests.deep_search_open
    /// (taken by the handler)
    SaveSearchBookmark,
    OpenSearchBookmark,
    /// The Disk Usage tab asked to list the files of a group in the Deep
    /// Search tab: app.requests.deep_search (borrowed while it runs)
    RunDeepSearch,
    /// A browser tab asked to bookmark app.requests.bookmark_target, named
    /// app.requests.bookmark_name (both taken by the handler)
    AddBookmark,
    /// The path of the value at the preview cursor changed (JSON): show it
    PreviewLocation,
    /// A Deep Search result asked to be previewed: app.requests.preview_path
    /// (taken by the handler) at app.requests.preview_line, the Preview tab
    /// in front of its notebook
    PreviewPath,
    /// A file asked to be opened in an editor tab by a module that does not
    /// depend on the editor (the Repository view of the Git tab):
    /// app.requests.edit_path (taken by the handler)
    EditPath,
    /// Ctrl+Q pressed where the window does not see it (a popover): quit,
    /// after confirming unsaved changes
    Quit,
    /// A .tex file was saved while compiling on save is on:
    /// app.requests.latex_saved (taken by the handler)
    LatexSaved,
    /// A lookinfiles:welcome link of the user guide was followed: open the
    /// Welcome tab (which itself opens the guide)
    ShowWelcome,
    /// The language server of a project waits for the user's answer (project_trust)
    ServerTrustNeeded,
}

impl AppEvent {
    pub const ALL: [AppEvent; 24] = [
        AppEvent::ChromeChanged,
        AppEvent::StatusChanged,
        AppEvent::DiagnosticsChanged,
        AppEvent::LayoutChanged,
        AppEvent::LayoutRebuilt,
        AppEvent::FilesChanged,
        AppEvent::PreviewStale,
        AppEvent::GitStatusChanged,
        AppEvent::FocusNextPanel,
        AppEvent::FocusPrevPanel,
        AppEvent::CloseTab,
        AppEvent::SaveWorkspaceBookmark,
        AppEvent::OpenWorkspaceBookmark,
        AppEvent::SaveSearchBookmark,
        AppEvent::OpenSearchBookmark,
        AppEvent::RunDeepSearch,
        AppEvent::AddBookmark,
        AppEvent::PreviewLocation,
        AppEvent::PreviewPath,
        AppEvent::EditPath,
        AppEvent::Quit,
        AppEvent::LatexSaved,
        AppEvent::ShowWelcome,
        AppEvent::ServerTrustNeeded,
    ];
}

const MAX_HANDLERS: usize = 4;

/// AppEventHandler
pub type AppEventHandler = fn(app: App);

/// The subscriptions and the app_notice() message (in app.ext)
#[derive(Default)]
struct AppEvents {
    handlers: [[Option<AppEventHandler>; MAX_HANDLERS]; EVENT_COUNT],
    count: [usize; EVENT_COUNT],
    notice: Option<String>, // app_notice() message
    notice_undo: bool,      // the message offers Undo
    notice_serial: u32,     // bumped by each app_notice() (restarts its timeout)
    layout_held: bool,      // app_layout_begin() until app_layout_release()
}

/// f on the events of app (created when create is set); None when it has
/// none yet. f runs no handler: the borrow ends before any runs
fn with_events<R>(app: App, create: bool, f: impl FnOnce(&mut AppEvents) -> R) -> Option<R> {
    let ev =
        if create { Some(app.ext.get_or_init::<RefCell<AppEvents>>()) } else { app.ext.get::<RefCell<AppEvents>>() }?;
    let r = f(&mut ev.borrow_mut());
    Some(r)
}

/// The events of app exist (made by a subscription, a notice or a layout
/// hold, until app_events_free())
pub fn app_events_exist(app: App) -> bool {
    app.ext.has::<RefCell<AppEvents>>()
}

/// Free the subscriptions and the message (main.c, at exit)
pub fn app_events_free(app: App) {
    drop(app.ext.take::<RefCell<AppEvents>>());
}

/// Register handler for event (main.c only)
pub fn app_events_subscribe(app: App, event: AppEvent, handler: Option<AppEventHandler>) {
    let Some(handler) = handler else {
        glib::return_if_fail_warning("app_events_subscribe", "handler != NULL");
        return;
    };
    let e = event as usize;
    let full = with_events(app, true, |ev| {
        if ev.count[e] >= MAX_HANDLERS {
            return true;
        }
        ev.handlers[e][ev.count[e]] = Some(handler);
        ev.count[e] += 1;
        false
    });
    if full == Some(true) {
        glib::return_if_fail_warning("app_events_subscribe", "ev->count[event] < MAX_HANDLERS");
    }
}

/// Run the handlers of event; nothing when nothing is subscribed
pub fn app_emit(app: App, event: AppEvent) {
    let e = event as usize;
    // The handlers may subscribe or post notices: look the next handler up
    // again at each step
    let mut i = 0;
    // The handler is copied out: the borrow ends before it runs
    while let Some(h) = with_events(app, false, |ev| (i < ev.count[e]).then(|| ev.handlers[e][i])).flatten() {
        if let Some(h) = h {
            h(app)
        }
        i += 1;
    }
}

/// Show a short message in the status bar for a few seconds (None clears
/// it); with undo, an Undo button follows it
pub fn notice(app: App, text: Option<&[u8]>, undo: bool) {
    with_events(app, true, |ev| {
        ev.notice = text.map(crate::glib::lossy);
        ev.notice_undo = text.is_some() && undo;
        ev.notice_serial = ev.notice_serial.wrapping_add(1);
    });
    app_emit(app, AppEvent::StatusChanged);
}

/// app_emit() for Rust callers
pub fn emit(app: App, event: AppEvent) {
    app_emit(app, event)
}

/// Ask for path to be previewed at line (-1: none): AppEvent::PreviewPath
/// with app.requests.preview_path, cleared after when nothing took it
pub fn emit_preview_path(app: App, path: &[u8], line: i32) {
    app.requests.preview_path.set(Some(path));
    app.requests.preview_line.set(line);
    app_emit(app, AppEvent::PreviewPath);
    app.requests.preview_path.clear();
}

/// Ask for path to be opened in an editor tab: AppEvent::EditPath with
/// app.requests.edit_path, cleared after when nothing took it
pub fn emit_edit_path(app: App, path: &[u8]) {
    app.requests.edit_path.set(Some(path));
    app_emit(app, AppEvent::EditPath);
    app.requests.edit_path.clear();
}

/// app_layout_begin() for Rust callers
pub fn layout_begin(app: App) {
    app_layout_begin(app)
}

/// The current app_notice() message (None if none), whether it offers
/// Undo and its serial
pub fn notice_get(app: App) -> (Option<Vec<u8>>, bool, u32) {
    with_events(app, false, |ev| (ev.notice.as_ref().map(|n| n.as_bytes().to_vec()), ev.notice_undo, ev.notice_serial))
        .unwrap_or((None, false, 0))
}

/// Showing or hiding a panel: snapshot the layout (AppEvent::LayoutChanged)
/// and hold it
pub fn app_layout_begin(app: App) {
    app_emit(app, AppEvent::LayoutChanged);
    app_layout_hold(app);
}

/// The same hold without the snapshot
pub fn app_layout_hold(app: App) {
    with_events(app, true, |ev| ev.layout_held = true);
}

/// The saved positions are applied: pane moves count again
pub fn app_layout_release(app: App) {
    with_events(app, false, |ev| ev.layout_held = false);
}

/// true while held: pane moves come from the layout, not from the user
pub fn app_layout_held(app: App) -> bool {
    with_events(app, false, |ev| ev.layout_held).unwrap_or(false)
}

// The C declares the handler argument as a plain function pointer
const _: () = assert!(std::mem::size_of::<Option<AppEventHandler>>() == std::mem::size_of::<*mut c_void>());
