//! The editor tabs of a workspace as text (workspace/tab_tree.rs)

#![forbid(unsafe_code)]

use crate::cmacros;
use crate::glib;
use std::ffi::c_int;

const MAX_TABS: u32 = 256;
/// The terminal panel in a notebook's tabs (in place of a file index)
pub const TAB_TREE_TERMINAL: u32 = u32::MAX;
/// A tool tab (Search, Git...) in a notebook's tabs
pub const TAB_TREE_TOOL: u32 = u32::MAX - 1;
const TERMINAL: u32 = TAB_TREE_TERMINAL;
const TOOL: u32 = TAB_TREE_TOOL;

/// A notebook (its tabs) or a split in two
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabTreeNode {
    pub is_notebook: bool,
    pub tabs: Vec<u32>,
    pub current: c_int,
    pub focused: c_int,
    pub vertical: bool,
    pub frac: f64,
    pub first: Option<Box<TabTreeNode>>,
    pub second: Option<Box<TabTreeNode>>,
}

/// An empty notebook
pub fn tab_tree_notebook_new() -> TabTreeNode {
    TabTreeNode { is_notebook: true, current: -1, focused: -1, ..Default::default() }
}

/// Add a tab (a file index, TAB_TREE_TERMINAL or TAB_TREE_TOOL) to a
/// notebook: its position
pub fn tab_tree_notebook_add(notebook: &mut TabTreeNode, file: u32) -> u32 {
    notebook.tabs.push(file);
    notebook.tabs.len() as u32 - 1
}

/// A split of first and second (frac clamped); the one there is when the
/// other is None
pub fn tab_tree_split_new(
    vertical: bool,
    frac: f64,
    first: Option<TabTreeNode>,
    second: Option<TabTreeNode>,
) -> Option<TabTreeNode> {
    let (first, second) = match (first, second) {
        (Some(f), Some(s)) => (f, s),
        (f, s) => return f.or(s),
    };
    Some(TabTreeNode {
        vertical,
        frac: cmacros::clamp(frac, 0.05, 0.95),
        first: Some(Box::new(first)),
        second: Some(Box::new(second)),
        ..Default::default()
    })
}

/// The notebooks of a tree
pub fn tab_tree_notebook_count(node: Option<&TabTreeNode>) -> u32 {
    match node {
        None => 0,
        Some(n) if n.is_notebook => 1,
        Some(n) => tab_tree_notebook_count(n.first.as_deref()) + tab_tree_notebook_count(n.second.as_deref()),
    }
}

/// The terminal tabs of a tree
pub fn tab_tree_terminal_count(node: Option<&TabTreeNode>) -> u32 {
    match node {
        None => 0,
        Some(n) if !n.is_notebook => {
            tab_tree_terminal_count(n.first.as_deref()) + tab_tree_terminal_count(n.second.as_deref())
        }
        Some(n) => n.tabs.iter().filter(|&&t| t == TERMINAL).count() as u32,
    }
}

/// A parser over the text, freeing what it built when it fails
struct Parser<'a> {
    s: &'a [u8],
    p: usize,
}

impl Parser<'_> {
    fn peek(&self) -> u8 {
        self.s.get(self.p).copied().unwrap_or(0)
    }

    fn notebook(&mut self) -> Option<TabTreeNode> {
        self.p += 1; // '['
        let mut n = tab_tree_notebook_new();
        while self.peek() != b']' {
            let len = n.tabs.len() as u32;
            if len > 0 {
                if self.peek() != b',' {
                    return None;
                }
                self.p += 1;
            }
            let c = self.peek();
            if (!c.is_ascii_digit() && c != b't' && c != b'o') || len >= MAX_TABS {
                return None;
            }
            let tab = match c {
                b't' => {
                    self.p += 1;
                    TERMINAL
                }
                b'o' => {
                    self.p += 1;
                    TOOL
                }
                _ => {
                    let mut v: u64 = 0;
                    while self.peek().is_ascii_digit() {
                        v = v.saturating_mul(10).saturating_add((self.peek() - b'0') as u64);
                        self.p += 1;
                    }
                    if v > i32::MAX as u64 {
                        // never a terminal or tool entry
                        return None;
                    }
                    v as u32
                }
            };
            let pos = tab_tree_notebook_add(&mut n, tab) as c_int;
            loop {
                match self.peek() {
                    b'*' => n.current = pos,
                    b'!' => n.focused = pos,
                    _ => break,
                }
                self.p += 1;
            }
        }
        self.p += 1; // ']'
        if n.tabs.is_empty() {
            return None;
        }
        Some(n)
    }

    fn node(&mut self, depth: i32) -> Option<TabTreeNode> {
        if depth > 16 {
            return None;
        }
        let c = self.peek();
        if c == b'[' {
            return self.notebook();
        }
        if (c != b'H' && c != b'V') || self.s.get(self.p + 1) != Some(&b':') {
            return None;
        }
        let vertical = c == b'V';
        self.p += 2;
        let (frac, read) = glib::ascii_strtod(&self.s[self.p..]);
        if read == 0 || self.s.get(self.p + read) != Some(&b'(') {
            return None;
        }
        self.p += read + 1;
        let first = self.node(depth + 1)?;
        if self.peek() != b',' {
            return None;
        }
        self.p += 1;
        let second = self.node(depth + 1)?;
        if self.peek() != b')' {
            return None;
        }
        self.p += 1;
        tab_tree_split_new(vertical, frac, Some(first), Some(second))
    }
}

/// The tree of a text of tab_tree_to_string(); None when it is none
pub fn tab_tree_parse(text: &[u8]) -> Option<TabTreeNode> {
    let s = glib::until_nul(text);
    if s.is_empty() {
        return None;
    }
    let mut parser = Parser { s, p: 0 };
    let n = parser.node(0)?;
    if parser.p < s.len() {
        return None;
    }
    Some(n)
}

fn append_node(s: &mut Vec<u8>, n: &TabTreeNode) {
    if n.is_notebook {
        s.push(b'[');
        for (i, &tab) in n.tabs.iter().enumerate() {
            if i > 0 {
                s.push(b',');
            }
            match tab {
                TERMINAL => s.push(b't'),
                TOOL => s.push(b'o'),
                _ => s.extend_from_slice(tab.to_string().as_bytes()),
            }
            if i as c_int == n.current {
                s.push(b'*');
            }
            if i as c_int == n.focused {
                s.push(b'!');
            }
        }
        s.push(b']');
        return;
    }
    s.push(if n.vertical { b'V' } else { b'H' });
    s.push(b':');
    s.extend_from_slice(glib::ascii_formatd(c"%.3f", n.frac).as_bytes());
    s.push(b'(');
    if let Some(f) = &n.first {
        append_node(s, f);
    }
    s.push(b',');
    if let Some(f) = &n.second {
        append_node(s, f);
    }
    s.push(b')');
}

/// The text of a tree ("" for None)
pub fn tab_tree_to_string(node: Option<&TabTreeNode>) -> Vec<u8> {
    let mut s = Vec::new();
    if let Some(n) = node {
        append_node(&mut s, n);
    }
    s
}
