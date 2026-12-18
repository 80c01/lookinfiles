//! git_graph: lanes of the commit graph.

use crate::support::Suite;
use lookin::git::git_graph::{GitGraph, GitGraphRow};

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

/// A row as text: "node/width: t0-0 b0-1 ..." (t: top half, b: bottom
/// half), lines in their order
fn row_text(row: &GitGraphRow) -> String {
    let mut s = format!("{}/{}:", row.node, row.width);
    for l in &row.lines {
        s.push_str(&format!(" {}{}-{}", if l.bottom { 'b' } else { 't' }, l.from, l.to));
    }
    s
}

fn add_row(g: &mut GitGraph, hash: &str, parents: Option<&[&str]>) -> GitGraphRow {
    let p: Vec<&[u8]> = parents.unwrap_or_default().iter().map(|p| p.as_bytes()).collect();
    g.add(hash.as_bytes(), &p)
}

/// The next row as text, parents separated by spaces (None: a root)
fn add(g: &mut GitGraph, hash: &str, parents: Option<&str>) -> String {
    let p: Option<Vec<&str>> = parents.map(|p| p.split(' ').collect());
    row_text(&add_row(g, hash, p.as_deref()))
}

fn expect(g: &mut GitGraph, hash: &str, parents: Option<&str>, want: &str) {
    assert_eq!(add(g, hash, parents), want);
}

fn linear() {
    let g = &mut GitGraph::new();
    expect(g, "c", Some("b"), "0/1: b0-0");
    expect(g, "b", Some("a"), "0/1: t0-0 b0-0");
    expect(g, "a", None, "0/1: t0-0");
}

fn merge() {
    // m merges f into b; both come from a
    let g = &mut GitGraph::new();
    expect(g, "m", Some("b f"), "0/2: b0-0 b0-1");
    expect(g, "b", Some("a"), "0/2: t0-0 t1-1 b0-0 b1-1");
    expect(g, "f", Some("a"), "1/2: t0-0 t1-1 b1-1 b0-0");
    expect(g, "a", None, "0/2: t0-0 t1-0");
    // Every lane met: the next tip starts at the left again
    expect(g, "z", None, "0/1:");
}

fn colors() {
    let g = &mut GitGraph::new();
    let m = add_row(g, "m", Some(&["b", "f"]));
    // The merged lane has a colour of its own
    assert_ne!(m.lines[1].color as u32, m.node_color);
    assert_eq!(m.lines[0].color as u32, m.node_color);
    let merged = m.lines[1].color;
    let b = add_row(g, "b", Some(&["a"]));
    assert_eq!(b.lines[1].color, merged); // the f lane goes on in its colour
}

fn tips() {
    // Two branches from a, both listed: the second tip opens a lane
    let g = &mut GitGraph::new();
    expect(g, "x", Some("a"), "0/1: b0-0");
    expect(g, "y", Some("a"), "1/2: t0-0 b1-1 b0-0");
    expect(g, "a", None, "0/2: t0-0 t1-0");
}

fn hole_reused() {
    // Lane 0 ends (root) while lane 1 goes on: the next tip takes column 0
    let g = &mut GitGraph::new();
    expect(g, "m", Some("r q"), "0/2: b0-0 b0-1");
    expect(g, "r", None, "0/2: t0-0 t1-1 b1-1");
    expect(g, "t", Some("q"), "0/2: t1-1 b0-0 b1-1");
    expect(g, "q", None, "0/2: t0-0 t1-0");
}

fn merge_into_waiting_lane() {
    // m's second parent is already waited for by another lane: no new lane
    let g = &mut GitGraph::new();
    expect(g, "x", Some("p"), "0/1: b0-0");
    expect(g, "m", Some("a p"), "1/2: t0-0 b1-1 b1-0 b0-0");
    expect(g, "p", Some("a"), "0/2: t0-0 t1-1 b0-0 b1-1");
    expect(g, "a", None, "0/2: t0-0 t1-0");
}
