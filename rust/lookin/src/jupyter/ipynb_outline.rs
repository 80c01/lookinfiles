//! The outline of a Jupyter notebook for the tagbar of its tab
//! (jupyter/ipynb_outline.rs)

#![forbid(unsafe_code)]

use crate::code::code_outline_tree::{code_outline_markdown, CodeOutlineEntry};
use crate::jupyter::ipynb_doc::CellKind;
use crate::jupyter::ipynb_doc::IpynbDoc;

impl IpynbDoc {
    /// The headings of the Markdown cell at index
    fn cell_headings(&self, index: u32) -> Vec<CodeOutlineEntry> {
        code_outline_markdown(crate::glib::until_nul(&self.source(index)))
    }
}

/// The headings of the Markdown cells: line is the cell, column the line in
/// the cell
pub fn ipynb_outline_headings(doc: Option<&IpynbDoc>) -> Vec<CodeOutlineEntry> {
    let mut out = Vec::new();
    let Some(doc) = doc else { return out };
    for i in 0..doc.n_cells() as u32 {
        if doc.cell_type(i) != CellKind::Markdown {
            continue;
        }
        for mut e in doc.cell_headings(i) {
            e.column = e.line;
            e.line = i as i32;
            out.push(e);
        }
    }
    out
}

/// Whether two outlines show the same headings
pub fn ipynb_outline_same(a: &[CodeOutlineEntry], b: &[CodeOutlineEntry]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.level == y.level && x.line == y.line && x.column == y.column && x.name == y.name)
}

/// The level of the first heading of the cell at index (0: none, or not
/// a Markdown cell)
pub fn ipynb_outline_cell_level(doc: Option<&IpynbDoc>, index: u32) -> u32 {
    let Some(doc) = doc.filter(|d| d.cell_type(index) == CellKind::Markdown) else { return 0 };
    let level = doc.cell_headings(index).iter().map(|e| e.level).filter(|&l| l > 0).min().unwrap_or(0);
    level as u32
}

fn section_end(levels: &[u32], index: usize) -> usize {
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
pub fn ipynb_outline_section_end(levels: &[u32], index: u32) -> u32 {
    section_end(levels, index as usize) as u32
}

/// Which cells the collapsed headings hide (levels, collapsed and hidden
/// of the same length)
pub fn ipynb_outline_hidden(levels: &[u32], collapsed: &[bool], hidden: &mut [bool]) {
    let mut i = 0;
    while i < levels.len() {
        hidden[i] = false;
        if levels[i] == 0 || !collapsed[i] {
            i += 1;
            continue;
        }
        let end = section_end(levels, i);
        for h in &mut hidden[i + 1..end] {
            *h = true;
        }
        i = end;
    }
}
