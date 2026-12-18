//! git_graph_cell: the width of the Graph column (clamped lanes, padding), a
//! cell drawing nothing without a row and something with one, the row copied
//! (freed by the caller at once), NULL clearing it. Needs a display.

use crate::support::display::{self, no_display};
use crate::support::{setenv, CStrv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::git::git_graph::{git_graph_add, git_graph_free, git_graph_new, GitGraphRow};
use lookin::git::git_graph_cell::{git_graph_cell_column_width, git_graph_cell_new, git_graph_cell_set_row};

pub const SUITE: Suite = Suite {
    name: "git_graph_cell",
    display: true,
    cases: &[("column_width", column_width), ("draw", draw)],
    init: Some(init),
    ..Suite::BASE
};

// src/git/git_graph_cell.h
const GIT_GRAPH_CELL_MAX_LANES: u32 = 12;

fn init() {
    setenv("LANGUAGE", "C");
}

fn column_width() {
    assert_eq!(git_graph_cell_column_width(0), 26);
    assert_eq!(git_graph_cell_column_width(1), 26);
    assert_eq!(git_graph_cell_column_width(2), 40);
    assert_eq!(git_graph_cell_column_width(GIT_GRAPH_CELL_MAX_LANES), 14 * 12 + 12);
    assert_eq!(git_graph_cell_column_width(GIT_GRAPH_CELL_MAX_LANES + 1), 14 * 12 + 12);
    assert_eq!(git_graph_cell_column_width(u32::MAX), 14 * 12 + 12);
}

fn painted(cell: *mut GtkWidget) -> usize {
    // SAFETY: cell is mapped
    let mut s = unsafe { display::render(cell) };
    display::painted(&mut s)
}

fn set_row(cell: *mut GtkWidget, row: *const GitGraphRow) {
    // SAFETY: a cell; row NULL or a row (copied)
    unsafe { git_graph_cell_set_row(cell.cast(), row) };
}

fn draw() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; the widgets live until the window goes
    unsafe {
        let cell: *mut GtkWidget = git_graph_cell_new().cast();
        g::gtk_widget_set_size_request(cell, 60, 24);
        assert!(g::gtk_widget_get_hexpand(cell) != 0);
        assert!(g::gtk_widget_get_vexpand(cell) != 0);
        let win = display::window(cell);
        assert_eq!(painted(cell), 0);

        // A merge: two parents, the second opening a lane on the right
        let gr = git_graph_new();
        let parents = CStrv::new(&["bbbb", "cccc"]);
        let row = git_graph_add(gr, c"aaaa".as_ptr(), parents.as_ptr());
        assert!((*row).n_lines > 0);
        set_row(cell, row);
        glib::ffi::g_free(row.cast()); // copied
        let dot_and_lines = painted(cell);
        assert!(dot_and_lines > 0);

        // A dot alone draws less
        let dot = glib::ffi::g_malloc0(std::mem::size_of::<GitGraphRow>()) as *mut GitGraphRow;
        set_row(cell, dot);
        glib::ffi::g_free(dot.cast());
        let alone = painted(cell);
        assert!(alone > 0);
        assert!(alone < dot_and_lines);

        set_row(cell, std::ptr::null());
        assert_eq!(painted(cell), 0);
        git_graph_free(gr);
        g::gtk_window_destroy(win.cast());
    }
}
