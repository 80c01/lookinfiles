//! The editor tabs of a workspace as text (workspace/tab_tree.rs)
//!
//! The nodes are C structures: C reads their fields (the tabs GArray
//! included), so they are allocated with g_malloc0() as the C code did.

use crate::cmacros;
use crate::glib::{self, cstr, strdup, GArray, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void};

const MAX_TABS: u32 = 256;
/// The terminal panel in a notebook's tabs (in place of a file index)
pub const TAB_TREE_TERMINAL: u32 = u32::MAX;
/// A tool tab (Search, Git...) in a notebook's tabs
pub const TAB_TREE_TOOL: u32 = u32::MAX - 1;
const TERMINAL: u32 = TAB_TREE_TERMINAL;
const TOOL: u32 = TAB_TREE_TOOL;

/// TabTreeNode
#[repr(C)]
pub struct TabTreeNode {
    pub is_notebook: Gboolean,
    pub tabs: *mut GArray,
    pub current: c_int,
    pub focused: c_int,
    pub vertical: Gboolean,
    pub frac: f64,
    pub first: *mut TabTreeNode,
    pub second: *mut TabTreeNode,
}

extern "C" {
    fn g_array_free(array: *mut GArray, free_segment: Gboolean) -> *mut c_char;
}

unsafe fn node_new() -> *mut TabTreeNode {
    glib::g_malloc0(std::mem::size_of::<TabTreeNode>()) as *mut TabTreeNode
}

unsafe fn tabs<'a>(n: *const TabTreeNode) -> &'a [u32] {
    glib::array_items::<u32>((*n).tabs)
}

pub extern "C" fn tab_tree_notebook_new() -> *mut TabTreeNode {
    // SAFETY: a new zeroed node
    unsafe {
        let n = node_new();
        (*n).is_notebook = 1;
        (*n).tabs = glib::array_from::<u32>(&[]);
        (*n).current = -1;
        (*n).focused = -1;
        n
    }
}

/// # Safety
/// `notebook` is a notebook node.
pub unsafe extern "C" fn tab_tree_notebook_add(notebook: *mut TabTreeNode, file: c_uint) -> c_uint {
    glib::g_array_append_vals((*notebook).tabs, (&file as *const u32).cast::<c_void>(), 1);
    (*(*notebook).tabs).len - 1
}

/// # Safety
/// `first` and `second` are NULL or nodes, owned by the result.
pub unsafe extern "C" fn tab_tree_split_new(vertical: Gboolean, frac: f64, first: *mut TabTreeNode, second: *mut TabTreeNode) -> *mut TabTreeNode {
    if first.is_null() || second.is_null() {
        return if first.is_null() { second } else { first };
    }
    let n = node_new();
    (*n).vertical = vertical;
    (*n).frac = cmacros::clamp(frac, 0.05, 0.95);
    (*n).first = first;
    (*n).second = second;
    n
}

/// # Safety
/// `node` is NULL or a node of this module.
pub unsafe extern "C" fn tab_tree_free(node: *mut TabTreeNode) {
    if node.is_null() {
        return;
    }
    if !(*node).tabs.is_null() {
        g_array_free((*node).tabs, 1);
    }
    tab_tree_free((*node).first);
    tab_tree_free((*node).second);
    glib::g_free(node.cast());
}

/// # Safety
/// `node` is NULL or a node.
pub unsafe extern "C" fn tab_tree_notebook_count(node: *const TabTreeNode) -> c_uint {
    match node.as_ref() {
        None => 0,
        Some(n) if n.is_notebook != 0 => 1,
        Some(n) => tab_tree_notebook_count(n.first) + tab_tree_notebook_count(n.second),
    }
}

/// # Safety
/// `node` is NULL or a node.
pub unsafe extern "C" fn tab_tree_terminal_count(node: *const TabTreeNode) -> c_uint {
    match node.as_ref() {
        None => 0,
        Some(n) if n.is_notebook == 0 => tab_tree_terminal_count(n.first) + tab_tree_terminal_count(n.second),
        Some(_) => tabs(node).iter().filter(|&&t| t == TERMINAL).count() as c_uint,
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

    unsafe fn notebook(&mut self) -> *mut TabTreeNode {
        self.p += 1; // '['
        let n = tab_tree_notebook_new();
        while self.peek() != b']' {
            let len = (*(*n).tabs).len;
            if len > 0 {
                if self.peek() != b',' {
                    tab_tree_free(n);
                    return std::ptr::null_mut();
                }
                self.p += 1;
            }
            let c = self.peek();
            if (!c.is_ascii_digit() && c != b't' && c != b'o') || len >= MAX_TABS {
                tab_tree_free(n);
                return std::ptr::null_mut();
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
                        tab_tree_free(n);
                        return std::ptr::null_mut();
                    }
                    v as u32
                }
            };
            let pos = tab_tree_notebook_add(n, tab) as c_int;
            loop {
                match self.peek() {
                    b'*' => (*n).current = pos,
                    b'!' => (*n).focused = pos,
                    _ => break,
                }
                self.p += 1;
            }
        }
        self.p += 1; // ']'
        if (*(*n).tabs).len == 0 {
            tab_tree_free(n);
            return std::ptr::null_mut();
        }
        n
    }

    unsafe fn node(&mut self, depth: i32) -> *mut TabTreeNode {
        if depth > 16 {
            return std::ptr::null_mut();
        }
        let c = self.peek();
        if c == b'[' {
            return self.notebook();
        }
        if (c != b'H' && c != b'V') || self.s.get(self.p + 1) != Some(&b':') {
            return std::ptr::null_mut();
        }
        let vertical = (c == b'V') as Gboolean;
        self.p += 2;
        let (frac, read) = glib::ascii_strtod(&self.s[self.p..]);
        if read == 0 || self.s.get(self.p + read) != Some(&b'(') {
            return std::ptr::null_mut();
        }
        self.p += read + 1;
        let first = self.node(depth + 1);
        if first.is_null() || self.peek() != b',' {
            tab_tree_free(first);
            return std::ptr::null_mut();
        }
        self.p += 1;
        let second = self.node(depth + 1);
        if second.is_null() || self.peek() != b')' {
            tab_tree_free(first);
            tab_tree_free(second);
            return std::ptr::null_mut();
        }
        self.p += 1;
        tab_tree_split_new(vertical, frac, first, second)
    }
}

/// # Safety
/// `text` is NULL or a C string.
pub unsafe extern "C" fn tab_tree_parse(text: *const c_char) -> *mut TabTreeNode {
    let Some(s) = cstr(text).filter(|s| !s.is_empty()) else { return std::ptr::null_mut() };
    let mut parser = Parser { s, p: 0 };
    let n = parser.node(0);
    if !n.is_null() && parser.p < s.len() {
        tab_tree_free(n);
        return std::ptr::null_mut();
    }
    n
}

unsafe fn append_node(s: &mut Vec<u8>, n: *const TabTreeNode) {
    if (*n).is_notebook != 0 {
        s.push(b'[');
        for (i, &tab) in tabs(n).iter().enumerate() {
            if i > 0 {
                s.push(b',');
            }
            match tab {
                TERMINAL => s.push(b't'),
                TOOL => s.push(b'o'),
                _ => s.extend_from_slice(tab.to_string().as_bytes()),
            }
            if i as c_int == (*n).current {
                s.push(b'*');
            }
            if i as c_int == (*n).focused {
                s.push(b'!');
            }
        }
        s.push(b']');
        return;
    }
    s.push(if (*n).vertical != 0 { b'V' } else { b'H' });
    s.push(b':');
    s.extend_from_slice(glib::ascii_formatd(c"%.3f", (*n).frac).as_bytes());
    s.push(b'(');
    append_node(s, (*n).first);
    s.push(b',');
    append_node(s, (*n).second);
    s.push(b')');
}

/// # Safety
/// `node` is NULL or a node.
pub unsafe extern "C" fn tab_tree_to_string(node: *const TabTreeNode) -> *mut c_char {
    let mut s = Vec::new();
    if !node.is_null() {
        append_node(&mut s, node);
    }
    strdup(&s)
}
