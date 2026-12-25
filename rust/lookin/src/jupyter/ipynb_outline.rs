//! The outline of a Jupyter notebook for the tagbar of its tab
//! (jupyter/ipynb_outline.rs)

#![forbid(unsafe_code)]

use crate::code::code_outline_tree::{code_outline_markdown, CodeOutlineEntry};
use crate::glib::Gboolean;
use crate::jupyter::ipynb_doc::IpynbDoc;
use std::ffi::{c_int, c_uint};

const CELL_MARKDOWN: c_int = 1;

/// The headings of the Markdown cell at index
fn cell_headings(doc: &IpynbDoc, index: c_uint) -> Vec<CodeOutlineEntry> {
    code_outline_markdown(crate::glib::until_nul(&doc.source(index)))
}

/// The headings of the Markdown cells: line is the cell, column the line in
/// the cell
pub fn ipynb_outline_headings(doc: Option<&IpynbDoc>) -> Vec<CodeOutlineEntry> {
    let mut out = Vec::new();
    let Some(doc) = doc else { return out };
    for i in 0..doc.n_cells() as c_uint {
        if doc.cell_type(i) != CELL_MARKDOWN {
            continue;
        }
        for mut e in cell_headings(doc, i) {
            e.column = e.line;
            e.line = i as c_int;
            out.push(e);
        }
    }
    out
}

/// Whether two outlines show the same headings
pub fn ipynb_outline_same(a: &[CodeOutlineEntry], b: &[CodeOutlineEntry]) -> Gboolean {
    (a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.level == y.level && x.line == y.line && x.column == y.column && x.name == y.name))
        as Gboolean
}

/// The level of the first heading of the cell at index (0: none, or not
/// a Markdown cell)
pub fn ipynb_outline_cell_level(doc: Option<&IpynbDoc>, index: c_uint) -> c_uint {
    let Some(doc) = doc.filter(|d| d.cell_type(index) == CELL_MARKDOWN) else { return 0 };
    let level = cell_headings(doc, index).iter().map(|e| e.level).filter(|&l| l > 0).min().unwrap_or(0);
    level as c_uint
}

fn section_end(levels: &[c_uint], index: usize) -> usize {
    let n = levels.len();
    if index >= n {
        return n;
    }
    let level = levels[index];
    let mut end = index + 1;
    if level == 0 {
        return end;
    }
    while end < n && (levels[end] == 0 || levels[end] > level) {
        end += 1;
    }
    end
}

/// The end of the section of the heading cell at index (the next cell for
/// another cell), given the heading level of each cell (0: none)
pub fn ipynb_outline_section_end(levels: &[c_uint], index: c_uint) -> c_uint {
    section_end(levels, index as usize) as c_uint
}

/// Which cells the collapsed headings hide (levels, collapsed and hidden
/// of the same length)
pub fn ipynb_outline_hidden(levels: &[c_uint], collapsed: &[Gboolean], hidden: &mut [Gboolean]) {
    let mut i = 0;
    while i < levels.len() {
        hidden[i] = 0;
        if levels[i] == 0 || collapsed[i] == 0 {
            i += 1;
            continue;
        }
        let end = section_end(levels, i);
        for h in &mut hidden[i + 1..end] {
            *h = 1;
        }
        i = end;
    }
}
