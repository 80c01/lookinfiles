//! git_graph_cell: the width of the Graph column (clamped lanes, padding), a
//! cell drawing nothing without a row and something with one, the row copied
//! (freed by the caller at once), NULL clearing it. Needs a display.

use crate::support::display::no_display;
use crate::support::gui::{render, window};
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use gtk4::Widget;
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

fn painted(cell: &impl AsRef<Widget>) -> usize {
    let mut s = render(cell);
    crate::support::display::painted(&mut s)
}

fn draw() {
    if no_display() {
        return;
    }
    let cell = &git_graph_cell_new();
    cell.set_size_request(60, 24);
    assert!(cell.hexpands());
    assert!(cell.vexpands());
    let win = window(cell);
    assert_eq!(painted(cell), 0);

    // A merge: two parents, the second opening a lane on the right
    let mut gr = GitGraph::new();
    let row = gr.add(b"aaaa", &[b"bbbb", b"cccc"]);
    assert!(!row.lines.is_empty());
    git_graph_cell_set_row(cell.upcast_ref(), Some(&row));
    drop(row); // copied
    let dot_and_lines = painted(cell);
    assert!(dot_and_lines > 0);

    // A dot alone draws less
    git_graph_cell_set_row(cell.upcast_ref(), Some(&GitGraphRow::default()));
    let alone = painted(cell);
    assert!(alone > 0);
    assert!(alone < dot_and_lines);

    git_graph_cell_set_row(cell.upcast_ref(), None);
    assert_eq!(painted(cell), 0);
    win.destroy();
}
