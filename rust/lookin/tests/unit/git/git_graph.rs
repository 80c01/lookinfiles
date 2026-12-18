//! git_graph: lanes of the commit graph.

use crate::support::{cstr, CStrv, Suite};
use lookin::git::git_graph::{git_graph_add, git_graph_free, git_graph_new, GitGraph, GitGraphLine, GitGraphRow};
use std::ffi::c_char;

pub const SUITE: Suite = Suite {
    name: "git_graph",
    display: false,
    cases: &[
        ("linear", linear),
        ("merge", merge),
        ("colors", colors),
        ("tips", tips),
        ("hole_reused", hole_reused),
        ("merge_into_waiting_lane", merge_into_waiting_lane),
    ],
    ..Suite::BASE
};

/// The lines of a row (they follow it in the same block)
fn lines(row: *const GitGraphRow) -> &'static [GitGraphLine] {
    // SAFETY: a row of git_graph_add(): its n_lines lines follow it; the
    // caller drops the slice before freeing the row
    unsafe { std::slice::from_raw_parts(row.add(1) as *const GitGraphLine, (*row).n_lines as usize) }
}

/// A row as text: "node/width: t0-0 b0-1 ..." (t: top half, b: bottom
/// half), lines in their order; the row freed
fn row_text(row: *mut GitGraphRow) -> String {
    // SAFETY: a row handed over
    let mut s = unsafe { format!("{}/{}:", (*row).node, (*row).width) };
    for l in lines(row) {
        s.push_str(&format!(" {}{}-{}", if l.bottom != 0 { 'b' } else { 't' }, l.from, l.to));
    }
    // SAFETY: the row, g_malloc'd
    unsafe { glib::ffi::g_free(row.cast()) };
    s
}

fn add_row(g: *mut GitGraph, hash: &str, parents: Option<&[&str]>) -> *mut GitGraphRow {
    let h = cstr(hash);
    let p = parents.map(CStrv::new);
    // SAFETY: a graph, a C string, NULL or a NULL-terminated array
    unsafe { git_graph_add(g, h.as_ptr(), p.as_ref().map_or(std::ptr::null::<*const c_char>(), |p| p.as_ptr())) }
}

/// The next row as text, parents separated by spaces (None: a root)
fn add(g: *mut GitGraph, hash: &str, parents: Option<&str>) -> String {
    let p: Option<Vec<&str>> = parents.map(|p| p.split(' ').collect());
    row_text(add_row(g, hash, p.as_deref()))
}

fn expect(g: *mut GitGraph, hash: &str, parents: Option<&str>, want: &str) {
    assert_eq!(add(g, hash, parents), want);
}

fn free(g: *mut GitGraph) {
    // SAFETY: a graph of git_graph_new()
    unsafe { git_graph_free(g) };
}

fn linear() {
    let g = git_graph_new();
    expect(g, "c", Some("b"), "0/1: b0-0");
    expect(g, "b", Some("a"), "0/1: t0-0 b0-0");
    expect(g, "a", None, "0/1: t0-0");
    free(g);
}

fn merge() {
    // m merges f into b; both come from a
    let g = git_graph_new();
    expect(g, "m", Some("b f"), "0/2: b0-0 b0-1");
    expect(g, "b", Some("a"), "0/2: t0-0 t1-1 b0-0 b1-1");
    expect(g, "f", Some("a"), "1/2: t0-0 t1-1 b1-1 b0-0");
    expect(g, "a", None, "0/2: t0-0 t1-0");
    // Every lane met: the next tip starts at the left again
    expect(g, "z", None, "0/1:");
    free(g);
}

fn colors() {
    let g = git_graph_new();
    let m = add_row(g, "m", Some(&["b", "f"]));
    // The merged lane has a colour of its own
    // SAFETY: m is a live row until freed below
    let node_color = unsafe { (*m).node_color };
    assert_ne!(lines(m)[1].color as u32, node_color);
    assert_eq!(lines(m)[0].color as u32, node_color);
    let merged = lines(m)[1].color;
    // SAFETY: the row, g_malloc'd
    unsafe { glib::ffi::g_free(m.cast()) };
    let b = add_row(g, "b", Some(&["a"]));
    assert_eq!(lines(b)[1].color, merged); // the f lane goes on in its colour
    // SAFETY: the row, g_malloc'd
    unsafe { glib::ffi::g_free(b.cast()) };
    free(g);
}

fn tips() {
    // Two branches from a, both listed: the second tip opens a lane
    let g = git_graph_new();
    expect(g, "x", Some("a"), "0/1: b0-0");
    expect(g, "y", Some("a"), "1/2: t0-0 b1-1 b0-0");
    expect(g, "a", None, "0/2: t0-0 t1-0");
    free(g);
}

fn hole_reused() {
    // Lane 0 ends (root) while lane 1 goes on: the next tip takes column 0
    let g = git_graph_new();
    expect(g, "m", Some("r q"), "0/2: b0-0 b0-1");
    expect(g, "r", None, "0/2: t0-0 t1-1 b1-1");
    expect(g, "t", Some("q"), "0/2: t1-1 b0-0 b1-1");
    expect(g, "q", None, "0/2: t0-0 t1-0");
    free(g);
}

fn merge_into_waiting_lane() {
    // m's second parent is already waited for by another lane: no new lane
    let g = git_graph_new();
    expect(g, "x", Some("p"), "0/1: b0-0");
    expect(g, "m", Some("a p"), "1/2: t0-0 b1-1 b1-0 b0-0");
    expect(g, "p", Some("a"), "0/2: t0-0 t1-1 b0-0 b1-1");
    expect(g, "a", None, "0/2: t0-0 t1-0");
    free(g);
}
