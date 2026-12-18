//! The terminal panel (src/terminal/terminal.h): a stack with one box of
//! panes per workspace, each pane a notebook of terminal tabs (VTE, or the
//! built-in terminal of term_widget under VTE's names), split by GtkPaned.
//! Without VTE, terminal_open() toggles the panel's notice. Shares
//! terminal_private.h with term_layout.
//!
//! Written on the C API of GTK and VTE, as the C was.

use crate::core::app_events::{app_emit, app_layout_begin, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::AppData;
use gtk4::ffi as gtk;
use std::ffi::{c_char, c_int};
use std::ptr::null;

pub use crate::widgets::focus_route::TERM_TABS_GROUP;

#[cfg(have_vte)]
#[path = "terminal_vte.rs"]
mod vte_panel;
#[cfg(have_vte)]
pub use vte_panel::*;

/// The panel shown with a new terminal (its shell in cwd); returns it
#[cfg(have_vte)]
unsafe fn open_terminal(app: *mut AppData, new_row: bool, cwd: *const c_char) -> *mut gtk::GtkWidget {
    let was_term_vis = gtk::gtk_widget_get_visible((*app).term_scroll) != 0;
    if !was_term_vis {
        app_layout_begin(app);
    }
    if !(*app).right_paned.is_null() {
        gtk::gtk_widget_set_visible((*app).right_paned, 1);
    }
    if !was_term_vis {
        gtk::gtk_widget_set_visible((*app).term_scroll, 1);
    }
    let vte = vte_panel::term_spawn_pane_in(app, new_row, cwd);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    if !was_term_vis {
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    vte
}

/// Show the terminal panel with a new terminal tab (its shell as
/// terminal_open()) and text typed at its prompt, not run. Nothing without
/// VTE.
pub unsafe extern "C" fn terminal_open_typed(app: *mut AppData, text: *const c_char) {
    #[cfg(have_vte)]
    {
        let vte = open_terminal(app, false, null());
        if vte.is_null() || text.is_null() {
            return;
        }
        vte_panel::type_text(vte, text);
    }
    #[cfg(not(have_vte))]
    {
        let _ = (app, text);
    }
}

/// Show the terminal panel with a new terminal tab running argv (a local
/// program, found in PATH) in cwd (NULL: the home folder) instead of a
/// shell. Without VTE, as terminal_open().
pub unsafe extern "C" fn terminal_open_command(app: *mut AppData, argv: *const *const c_char, cwd: *const c_char) {
    #[cfg(have_vte)]
    {
        if argv.is_null() || (*argv).is_null() {
            return;
        }
        vte_panel::set_pending_argv(argv);
        open_terminal(app, false, cwd);
        vte_panel::set_pending_argv(null()); // used, unless no terminal was made
    }
    #[cfg(not(have_vte))]
    {
        let _ = argv;
        terminal_open(app, 0, cwd);
    }
}

/// Show the terminal panel with a new terminal tab running a shell on the
/// machine machine_id, in its remote folder. Without VTE, as terminal_open().
pub unsafe extern "C" fn terminal_open_remote(app: *mut AppData, machine_id: *const c_char) {
    #[cfg(have_vte)]
    {
        if machine_id.is_null() {
            return;
        }
        vte_panel::set_pending_remote(machine_id);
        open_terminal(app, false, null());
        vte_panel::set_pending_remote(null()); // used, unless no terminal was made
    }
    #[cfg(not(have_vte))]
    {
        let _ = machine_id;
        terminal_open(app, 0, null());
    }
}

/// Show the terminal panel with a new terminal tab (or, new_row, a pane
/// below the focused one), its shell in cwd (NULL: the explorer's
/// directory). Without VTE, toggles the panel's notice.
pub unsafe extern "C" fn terminal_open(app: *mut AppData, new_row: c_int, cwd: *const c_char) {
    #[cfg(have_vte)]
    {
        open_terminal(app, new_row != 0, cwd);
    }
    #[cfg(not(have_vte))]
    {
        let _ = (new_row, cwd);
        // No VTE installed: the panel is a notice instead of a terminal
        let was_term_vis = gtk::gtk_widget_get_visible((*app).term_scroll) != 0;
        app_layout_begin(app);
        gtk::gtk_widget_set_visible((*app).term_scroll, (!was_term_vis) as c_int);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
        gtk::gtk_widget_grab_focus((*app).tree_view.cast());
    }
}
