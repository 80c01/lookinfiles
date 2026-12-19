//! git_graph_cell: the width of the Graph column (clamped lanes, padding), a
//! cell drawing nothing without a row and something with one, the row copied
//! (freed by the caller at once), NULL clearing it. Needs a display.

use crate::support::display::{self, no_display};
use crate::support::{setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::git::git_graph::{GitGraph, GitGraphRow};
use lookin::git::git_graph_cell::{git_graph_cell_column_width, git_graph_cell_new, git_graph_cell_set_row};

pub const SUITE: Suite = Suite {
    name: "git_graph_cell",
    display: true,
    cases: &[("column_width", column_width), ("draw", draw)],
    init: Some(init),
    ..Suite::BASE
};

// git/git_graph_cell.rs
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

fn set_row(cell: *mut GtkWidget, row: Option<&GitGraphRow>) {
    // SAFETY: a live cell, borrowed for the call; the row is copied
    let cell: glib::translate::Borrowed<gtk4::Widget> = unsafe { glib::translate::from_glib_borrow(cell) };
    git_graph_cell_set_row(&cell, row);
}

fn draw() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; the widgets live until the window goes
    unsafe {
        let cell_obj = git_graph_cell_new();
        let cell: *mut GtkWidget = glib::prelude::ObjectType::as_ptr(gtk4::prelude::Cast::upcast_ref::<gtk4::Widget>(&cell_obj));
        g::gtk_widget_set_size_request(cell, 60, 24);
        assert!(g::gtk_widget_get_hexpand(cell) != 0);
        assert!(g::gtk_widget_get_vexpand(cell) != 0);
        let win = display::window(cell);
        assert_eq!(painted(cell), 0);

        // A merge: two parents, the second opening a lane on the right
        let mut gr = GitGraph::new();
        let row = gr.add(b"aaaa", &[b"bbbb", b"cccc"]);
        assert!(!row.lines.is_empty());
        set_row(cell, Some(&row));
        drop(row); // copied
        let dot_and_lines = painted(cell);
        assert!(dot_and_lines > 0);

        // A dot alone draws less
        set_row(cell, Some(&GitGraphRow::default()));
        let alone = painted(cell);
        assert!(alone > 0);
        assert!(alone < dot_and_lines);

        set_row(cell, None);
        assert_eq!(painted(cell), 0);
        g::gtk_window_destroy(win.cast());
    }
}
