//! The lanes of a commit graph, like `git log --graph` (src/git/git_graph.h)

use crate::glib::{cstr, g_malloc, Gboolean};
use std::ffi::c_char;

/// GitGraphLine
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GitGraphLine {
    pub from: u16,
    pub to: u16,
    pub color: u16,
    pub bottom: Gboolean,
}

/// GitGraphRow (its lines follow it in the same block)
#[repr(C)]
pub struct GitGraphRow {
    pub node: u32,
    pub node_color: u32,
    pub width: u32,
    pub n_lines: u32,
    lines: [GitGraphLine; 0],
}

/// The lanes open after the rows added so far
#[derive(Default)]
pub struct GitGraph {
    lanes: Vec<Option<Vec<u8>>>, // per column: the hash its lane waits for, or None: free
    colors: Vec<u32>,            // per column: the colour of its lane
    next_color: u32,
}

/// The row of one commit, in Rust
pub struct Row {
    pub node: u32,
    pub node_color: u32,
    pub width: u32,
    pub lines: Vec<GitGraphLine>,
}

impl GitGraph {
    /// A new lane waiting for hash, in the first free column: its column
    fn open_lane(&mut self, hash: &[u8]) -> usize {
        let col = self.lanes.iter().position(|l| l.is_none()).unwrap_or_else(|| {
            self.lanes.push(None);
            self.colors.resize(self.lanes.len(), 0);
            self.lanes.len() - 1
        });
        self.lanes[col] = Some(hash.to_vec());
        self.colors[col] = self.next_color;
        self.next_color = self.next_color.wrapping_add(1);
        col
    }

    pub fn add(&mut self, hash: &[u8], parents: &[&[u8]]) -> Row {
        let mut lines = Vec::new();
        let line = |from: usize, to: usize, color: u32, bottom: bool| GitGraphLine {
            from: from as u16,
            to: to as u16,
            color: color as u16,
            bottom: bottom as Gboolean,
        };
        let before = self.lanes.len();
        // The dot goes in the first lane waiting for this commit, or in a new
        // one (a branch tip)
        let found = self.lanes.iter().position(|l| l.as_deref() == Some(hash));
        let node = found.unwrap_or_else(|| self.open_lane(hash));
        let node_color = self.colors[node];
        // Top half: the lanes waiting for this commit meet at its dot, the
        // others go on
        let mut through = vec![false; before];
        for i in 0..before {
            let Some(want) = &self.lanes[i] else { continue };
            if found.is_none() && i == node {
                continue; // a tip: nothing above its dot
            }
            if want.as_slice() == hash {
                lines.push(line(i, node, self.colors[i], false));
                self.lanes[i] = None;
            } else {
                lines.push(line(i, i, self.colors[i], false));
                through[i] = true;
            }
        }
        // The first parent goes on in the dot's lane
        if let Some(first) = parents.first() {
            self.lanes[node] = Some(first.to_vec());
            self.colors[node] = node_color;
            lines.push(line(node, node, node_color, true));
            // The other parents (a merge): the lane already waiting for one,
            // else a new lane
            for (p, parent) in parents.iter().enumerate().skip(1) {
                if parents[..p].contains(parent) {
                    continue;
                }
                let col = (0..self.lanes.len()).find(|&i| i != node && self.lanes[i].as_deref() == Some(*parent));
                let to = col.unwrap_or_else(|| self.open_lane(parent));
                lines.push(line(node, to, self.colors[to], true));
            }
        }
        // Bottom half of the lanes going on
        for (i, &t) in through.iter().enumerate() {
            if t {
                lines.push(line(i, i, self.colors[i], true));
            }
        }
        // Free columns at the right end are given back
        while matches!(self.lanes.last(), Some(None)) {
            self.lanes.pop();
        }
        self.colors.truncate(self.lanes.len());
        let width = lines.iter().fold(node as u32 + 1, |w, l| w.max(l.from.max(l.to) as u32 + 1));
        Row { node: node as u32, node_color, width, lines }
    }
}

#[no_mangle]
pub extern "C" fn git_graph_new() -> *mut GitGraph {
    Box::into_raw(Box::default())
}

/// # Safety
/// `g` is NULL or from git_graph_new().
#[no_mangle]
pub unsafe extern "C" fn git_graph_free(g: *mut GitGraph) {
    if !g.is_null() {
        drop(Box::from_raw(g));
    }
}

/// # Safety
/// `g` is from git_graph_new(); `hash` a C string; `parents` NULL or a
/// NULL-terminated array of C strings.
#[no_mangle]
pub unsafe extern "C" fn git_graph_add(g: *mut GitGraph, hash: *const c_char, parents: *const *const c_char) -> *mut GitGraphRow {
    let mut list: Vec<&[u8]> = Vec::new();
    if !parents.is_null() {
        let mut p = parents;
        while let Some(s) = cstr(*p) {
            list.push(s);
            p = p.add(1);
        }
    }
    let row = (*g).add(cstr(hash).unwrap_or_default(), &list);
    let size = std::mem::size_of::<GitGraphRow>() + row.lines.len() * std::mem::size_of::<GitGraphLine>();
    let out = g_malloc(size) as *mut GitGraphRow;
    (*out).node = row.node;
    (*out).node_color = row.node_color;
    (*out).width = row.width;
    (*out).n_lines = row.lines.len() as u32;
    let dst = std::ptr::addr_of_mut!((*out).lines) as *mut GitGraphLine;
    std::ptr::copy_nonoverlapping(row.lines.as_ptr(), dst, row.lines.len());
    out
}
