//! Bounded back / forward history stack for workspace layouts, and the
//! layout comparison (workspace/layout_history_stack.rs)

#![forbid(unsafe_code)]

use crate::workspace::layout_store::{term_layout_parse, SavedLayout, TermLayoutNode};
use crate::workspace::tab_tree::{tab_tree_parse, TabTreeNode};

const FRAC_EPS: f64 = 0.005;

/// A bounded history: the entries, and the current one
pub struct LayoutHistoryStack<T> {
    entries: Vec<T>,
    limit: usize,
    /// Index of the current entry when there are entries
    pos: usize,
}

impl<T> LayoutHistoryStack<T> {
    /// A stack of up to limit entries (at least 2)
    pub fn new(limit: usize) -> Self {
        LayoutHistoryStack { entries: Vec::new(), limit: limit.max(2), pos: 0 }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.pos = 0;
    }

    /// entry becomes the current one; the entries after the current one go,
    /// and the oldest past the limit
    pub fn push(&mut self, entry: T) {
        if !self.entries.is_empty() && self.pos + 1 < self.entries.len() {
            self.entries.truncate(self.pos + 1);
        }
        self.entries.push(entry);
        if self.entries.len() > self.limit {
            self.entries.remove(0);
        }
        self.pos = self.entries.len() - 1;
    }

    pub fn can_back(&self) -> bool {
        !self.entries.is_empty() && self.pos > 0
    }

    pub fn can_forward(&self) -> bool {
        !self.entries.is_empty() && self.pos + 1 < self.entries.len()
    }

    pub fn current(&self) -> Option<&T> {
        self.entries.get(self.pos)
    }

    /// One step back: the entry then current
    pub fn back(&mut self) -> Option<&T> {
        if !self.can_back() {
            return None;
        }
        self.pos -= 1;
        self.entries.get(self.pos)
    }

    /// One step forward: the entry then current
    pub fn forward(&mut self) -> Option<&T> {
        if !self.can_forward() {
            return None;
        }
        self.pos += 1;
        self.entries.get(self.pos)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The index of the current entry (0 when empty)
    pub fn position(&self) -> usize {
        if self.entries.is_empty() {
            0
        } else {
            self.pos
        }
    }
}

fn same_frac(a: f64, b: f64) -> bool {
    (a - b).abs() < FRAC_EPS
}

/// Same terminal pane splits and proportions (tab count inside a leaf ignored)
fn same_term_tree(a: Option<&TermLayoutNode>, b: Option<&TermLayoutNode>) -> bool {
    let (a, b) = match (a, b) {
        (None, None) => return true,
        (Some(a), Some(b)) => (a, b),
        _ => return false,
    };
    if std::ptr::eq(a, b) {
        return true;
    }
    if a.is_terminal != b.is_terminal {
        return false;
    }
    if a.is_terminal {
        return true;
    }
    a.vertical == b.vertical
        && same_frac(a.frac, b.frac)
        && same_term_tree(a.first.as_deref(), b.first.as_deref())
        && same_term_tree(a.second.as_deref(), b.second.as_deref())
}

/// Same editor pane splits and proportions (contents inside a leaf compared by snapshot)
fn same_tab_tree(a: Option<&TabTreeNode>, b: Option<&TabTreeNode>) -> bool {
    let (a, b) = match (a, b) {
        (None, None) => return true,
        (Some(a), Some(b)) => (a, b),
        _ => return false,
    };
    if a.is_notebook != b.is_notebook {
        return false;
    }
    if a.is_notebook {
        return true;
    }
    a.vertical == b.vertical
        && same_frac(a.frac, b.frac)
        && same_tab_tree(a.first.as_deref(), b.first.as_deref())
        && same_tab_tree(a.second.as_deref(), b.second.as_deref())
}

/// Both empty, or both parsed to the same tree (or equal when one does not
/// parse)
fn same_text<N>(ca: &[u8], cb: &[u8], parse: fn(&[u8]) -> Option<N>, same: fn(&N, &N) -> bool) -> bool {
    if ca.is_empty() || cb.is_empty() {
        return ca.is_empty() == cb.is_empty();
    }
    match (parse(ca), parse(cb)) {
        (Some(ta), Some(tb)) => same(&ta, &tb),
        _ => ca == cb,
    }
}

/// Whether two layouts show the same panels (dividers within FRAC_EPS;
/// what is hidden ignored)
pub fn layout_history_same_panels(a: Option<&SavedLayout>, b: Option<&SavedLayout>) -> bool {
    let (a, b) = match (a, b) {
        (None, None) => return true,
        (Some(a), Some(b)) => (a, b),
        _ => return false,
    };
    if std::ptr::eq(a, b) {
        return true;
    }
    if a.files_vis != b.files_vis
        || a.preview_vis != b.preview_vis
        || a.term_vis != b.term_vis
        || a.editor_dedicated != b.editor_dedicated
        || a.stacked != b.stacked
    {
        return false;
    }
    let center_vis = a.preview_vis != 0 || a.editor_dedicated != 0;
    if a.files_vis != 0 && (center_vis || a.term_vis != 0) && !same_frac(a.main_frac, b.main_frac) {
        return false;
    }
    if center_vis && a.term_vis != 0 && !same_frac(a.right_frac, b.right_frac) {
        return false;
    }
    if a.preview_vis != 0
        && a.editor_dedicated != 0
        && (a.editor_left != b.editor_left || !same_frac(a.editor_frac, b.editor_frac))
    {
        return false;
    }
    if a.term_vis != 0
        && !same_text(a.terminals.to_bytes(), b.terminals.to_bytes(), term_layout_parse, |x, y| {
            same_term_tree(Some(x), Some(y))
        })
    {
        return false;
    }
    if a.editor_dedicated != 0
        && !same_text(a.editor_splits.to_bytes(), b.editor_splits.to_bytes(), tab_tree_parse, |x, y| {
            same_tab_tree(Some(x), Some(y))
        })
    {
        return false;
    }
    if a.tagbars != b.tagbars {
        return false;
    }
    if a.tagbars != 0 {
        if a.preview_tagbar != b.preview_tagbar || a.tagbar_width != b.tagbar_width {
            return false;
        }
        if (a.editor_tagbar_as_is == 0 || b.editor_tagbar_as_is == 0) && a.editor_tagbar != b.editor_tagbar {
            return false;
        }
    }
    true
}
