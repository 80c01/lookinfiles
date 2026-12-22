//! The terminal panel (terminal/terminal.rs): a stack with one box of
//! panes per workspace, each pane a notebook of terminal tabs (VTE, or the
//! built-in terminal of term_widget under VTE's names), split by GtkPaned.
//! Without VTE, terminal_open() toggles the panel's notice. Shares
//! terminal.rs with term_layout.
//!
//! The panel's widgets are gtk4-rs objects; AppData stays a raw pointer
//! (step 6), read through app_widget().

use crate::core::app_events::{app_emit, app_layout_begin, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::AppData;
use crate::core::app_types::app_static;
#[cfg(have_vte)]
use crate::core::app_types::App;
use crate::gtk_glue::borrow_c;
use gtk4::prelude::*;

pub use crate::widgets::focus_route::TERM_TABS_GROUP;

#[cfg(have_vte)]
#[path = "terminal_vte.rs"]
mod vte_panel;
#[cfg(have_vte)]
pub use vte_panel::*;

/// A widget field of the application, None for NULL or no application
/// (AppData stays raw until step 6)
fn app_widget(app: *mut AppData, f: impl FnOnce(&AppData) -> *mut gtk4::ffi::GtkWidget) -> Option<gtk4::Widget> {
    // SAFETY: NULL or the application's data, whose widget fields are NULL
    // or live widgets
    unsafe { app.as_ref().map(f).filter(|p| !p.is_null()).map(|p| borrow_c(p).clone()) }
}

/// The panel shown with a new terminal (its shell in cwd); returns it
#[cfg(have_vte)]
fn open_terminal(app: App, new_row: bool, cwd: Option<&[u8]>) -> Option<gtk4::Widget> {
    let was_term_vis = app_widget(app.as_raw(), |a| a.term_scroll.ptr()).is_some_and(|w| w.get_visible());
    if !was_term_vis {
        app_layout_begin(app);
    }
    if let Some(rp) = app_widget(app.as_raw(), |a| a.right_paned.ptr()) {
        rp.set_visible(true);
    }
    if !was_term_vis {
        if let Some(ts) = app_widget(app.as_raw(), |a| a.term_scroll.ptr()) {
            ts.set_visible(true);
        }
    }
    let vte = vte_panel::term_spawn_pane_in(app.as_raw(), new_row, cwd);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    if !was_term_vis {
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    vte
}

/// Show the terminal panel with a new terminal tab (its shell as
/// terminal_open()) and text typed at its prompt, not run. Nothing without
/// VTE.
/// (app: the application's data; AppData stays raw until step 6)
pub fn terminal_open_typed(app: *mut AppData, text: Option<&[u8]>) {
    if app.is_null() {
        return;
    }
    #[cfg(have_vte)]
    {
        let Some(vte) = open_terminal(app_static(app), false, None) else { return };
        if let Some(text) = text {
            vte_panel::type_text(&vte, text);
        }
    }
    #[cfg(not(have_vte))]
    {
        let _ = (app, text);
    }
}

/// Show the terminal panel with a new terminal tab running argv (a local
/// program, found in PATH) in cwd (None: the home folder) instead of a
/// shell. Nothing for an empty argv. Without VTE, as terminal_open().
/// (app: the application's data; AppData stays raw until step 6)
pub fn terminal_open_command(app: *mut AppData, argv: &[Vec<u8>], cwd: Option<&[u8]>) {
    if app.is_null() {
        return;
    }
    #[cfg(have_vte)]
    {
        if argv.is_empty() {
            return;
        }
        vte_panel::set_pending_argv(Some(argv.to_vec()));
        open_terminal(app_static(app), false, cwd);
        vte_panel::set_pending_argv(None); // used, unless no terminal was made
    }
    #[cfg(not(have_vte))]
    {
        let _ = argv;
        terminal_open(app, false, cwd);
    }
}

/// Show the terminal panel with a new terminal tab running a shell on the
/// machine machine_id, in its remote folder (nothing for None). Without
/// VTE, as terminal_open().
/// (app: the application's data; AppData stays raw until step 6)
pub fn terminal_open_remote(app: *mut AppData, machine_id: Option<&[u8]>) {
    if app.is_null() {
        return;
    }
    #[cfg(have_vte)]
    {
        let Some(id) = machine_id else { return };
        vte_panel::set_pending_remote(Some(id));
        open_terminal(app_static(app), false, None);
        vte_panel::set_pending_remote(None); // used, unless no terminal was made
    }
    #[cfg(not(have_vte))]
    {
        let _ = machine_id;
        terminal_open(app, false, None);
    }
}

/// Show the terminal panel with a new terminal tab (or, new_row, a pane
/// below the focused one), its shell in cwd (None: the explorer's
/// directory). Without VTE, toggles the panel's notice.
/// (app: the application's data; AppData stays raw until step 6)
pub fn terminal_open(app: *mut AppData, new_row: bool, cwd: Option<&[u8]>) {
    if app.is_null() {
        return;
    }
    #[cfg(have_vte)]
    {
        open_terminal(app_static(app), new_row, cwd);
    }
    #[cfg(not(have_vte))]
    {
        let _ = (new_row, cwd);
        // No VTE installed: the panel is a notice instead of a terminal
        let was_term_vis = app_widget(app, |a| a.term_scroll.ptr()).is_some_and(|w| w.get_visible());
        app_layout_begin(app_static(app));
        if let Some(ts) = app_widget(app, |a| a.term_scroll.ptr()) {
            ts.set_visible(!was_term_vis);
        }
        app_emit(app_static(app), APP_EVENT_CHROME_CHANGED);
        app_emit(app_static(app), APP_EVENT_LAYOUT_REBUILT);
        if let Some(tv) = app_widget(app, |a| a.tree_view.ptr().cast()) {
            tv.grab_focus();
        }
    }
}
