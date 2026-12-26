//! A data document as a tree of keys and values (formats/data_tree.rs)

#![forbid(unsafe_code)]

use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::PreviewStyle;
use crate::preview::preview_doc::{
    fold_is_folded, text_width, DocWriter, PreviewFold, FOLD_AUTO, FOLD_MARK_CLOSED, FOLD_MARK_OPEN, FOLD_OPEN,
};

/// DATA_TREE_MAX_LINES
pub const MAX_LINES: u32 = 10000;
/// Widest key column: longer keys push their value further
const KEY_COLUMN_MAX: u32 = 40;
/// Longest value shown, in characters
const VALUE_MAX_CHARS: u32 = 500;

/// What a row of the tree of a data file is
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DataKind {
    Object,
    Array,
    Value,
}

/// A node of a DataTree, by its index in the tree
pub type DataTreeNode = usize;

struct Node {
    kind: DataKind,
    /// up to a NUL
    key: Option<Vec<u8>>,
    path: Option<Vec<u8>>,
    /// scalars; containers: the summary that replaces the count
    value: Option<Vec<u8>>,
    style: PreviewStyle,
    /// containers
    children: Option<Vec<DataTreeNode>>,
    cut: bool,
}

/// A data document as a tree: the nodes are added under the root
pub struct DataTree {
    nodes: Vec<Node>,
}

fn copy(s: Option<&[u8]>) -> Option<Vec<u8>> {
    s.map(|s| glib::until_nul(s).to_vec())
}

impl Node {
    fn new(kind: DataKind, key: Option<&[u8]>, path: Option<&[u8]>) -> Node {
        Node {
            kind,
            key: copy(key),
            path: copy(path),
            value: None,
            style: PreviewStyle::Plain,
            children: (kind != DataKind::Value).then(Vec::new),
            cut: false,
        }
    }

    fn n_children(&self) -> u32 {
        self.children.as_ref().map_or(0, |c| c.len() as u32)
    }

    fn kids(&self) -> &[DataTreeNode] {
        self.children.as_deref().unwrap_or_default()
    }
}

/// The value shown for a scalar: line breaks as ↵, tabs as spaces, '\r'
/// dropped, VALUE_MAX_CHARS characters at most
pub fn shown_value(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len().min(64));
    let mut chars = 0;
    let mut p = 0;
    while p < text.len() {
        if chars >= VALUE_MAX_CHARS {
            out.extend_from_slice("…".as_bytes());
            break;
        }
        chars += 1;
        // g_utf8_next_char(): the length its first byte announces
        let step = match text[p] {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            0xF8..=0xFB => 5,
            0xFC..=0xFD => 6,
            _ => 1,
        };
        match text[p] {
            b'\n' => out.extend_from_slice("↵".as_bytes()),
            b'\r' => {}
            b'\t' => out.push(b' '),
            _ => out.extend_from_slice(&text[p..(p + step).min(text.len())]),
        }
        p += step;
    }
    // The C string ends at a NUL the text may hold
    glib::until_nul(&out).to_vec()
}

impl DataTree {
    fn count_depths(&self, node: &Node, depth: usize, per_depth: &mut Vec<u64>) {
        for &child in node.kids() {
            if per_depth.len() <= depth {
                per_depth.resize(depth + 1, 0);
            }
            per_depth[depth] += 1;
            self.count_depths(&self.nodes[child], depth + 1, per_depth);
        }
    }
}

impl Default for DataTree {
    fn default() -> Self {
        Self::new()
    }
}

impl DataTree {
    pub fn new() -> Self {
        DataTree { nodes: vec![Node::new(DataKind::Object, None, None)] }
    }

    /// The root: an object without key
    pub fn root(&self) -> DataTreeNode {
        0
    }

    /// A new last child of parent (a container), its key and path up to a
    /// NUL. Under a value: a warning, and a node outside the tree
    pub fn add(
        &mut self,
        parent: DataTreeNode,
        kind: DataKind,
        key: Option<&[u8]>,
        path: Option<&[u8]>,
    ) -> DataTreeNode {
        let id = self.nodes.len();
        self.nodes.push(Node::new(kind, key, path));
        match self.nodes[parent].children.as_mut() {
            Some(children) => children.push(id),
            None => glib::return_if_fail_warning("data_tree_add", "parent != NULL && parent->children != NULL"),
        }
        id
    }

    /// The value of a scalar, as shown (see shown_value()), and its style
    pub fn set_value(&mut self, node: DataTreeNode, text: &[u8], style: PreviewStyle) {
        let n = &mut self.nodes[node];
        n.value = Some(shown_value(text));
        n.style = style;
    }

    /// The text shown for a container in place of its count (up to a NUL)
    pub fn set_summary(&mut self, node: DataTreeNode, summary: Option<&[u8]>) {
        self.nodes[node].value = copy(summary);
    }

    /// Marks a container whose children were not all read: "…" after it
    pub fn set_cut(&mut self, node: DataTreeNode) {
        self.nodes[node].cut = true;
    }

    pub fn n_children(&self, node: DataTreeNode) -> u32 {
        self.nodes[node].n_children()
    }

    /// The fold level: the one of fold if set, else open when the tree
    /// fits in MAX_LINES rows, else the deepest level that fits
    pub fn level(&self, fold: Option<&PreviewFold>) -> i32 {
        if let Some(f) = fold.filter(|f| f.level != FOLD_AUTO) {
            return f.level;
        }
        // per_depth[d]: rows at depth d + 1, shown when the level is above d
        let mut per_depth = Vec::new();
        self.count_depths(&self.nodes[0], 0, &mut per_depth);
        if per_depth.iter().sum::<u64>() < MAX_LINES as u64 {
            return FOLD_OPEN;
        }
        let mut level = 1;
        let mut rows = 0u64;
        for (d, n) in per_depth.iter().enumerate() {
            rows += n;
            if rows >= MAX_LINES as u64 {
                break;
            }
            level = d as i32 + 1;
        }
        level
    }

    /// Prints the tree into doc, folded at level (toggles in fold); true
    /// when stopped after MAX_LINES rows
    pub fn print(&self, doc: &mut DocWriter, fold: Option<&PreviewFold>, level: i32) -> bool {
        let root = &self.nodes[0];
        let mut pr = Printer { tree: self, doc, fold, level, key_column: 0, lines: 0, stopped: false };
        let (mut width, mut rows) = (0, 0);
        pr.measure(root, 0, &mut width, &mut rows);
        pr.key_column = width;
        for &child in root.kids() {
            if pr.stopped {
                break;
            }
            pr.print_row(&self.nodes[child], 1);
        }
        if root.cut && !pr.stopped {
            pr.doc.append_styled(PreviewStyle::Comment, "…\n".as_bytes());
        }
        if pr.stopped {
            pr.doc.note(&glib::printf_u(&tr("… (stopped after %u lines)"), &[MAX_LINES]));
        }
        pr.stopped
    }
}

struct Printer<'t, 'd, 'w> {
    tree: &'t DataTree,
    doc: &'d mut DocWriter<'w>,
    fold: Option<&'t PreviewFold>,
    level: i32,
    /// width of the indent, twisty and key column
    key_column: u32,
    lines: u32,
    stopped: bool,
}

impl Node {
    /// Indent and twisty: two columns per level, the twisty in the last two
    fn row_width(&self, depth: i32) -> u32 {
        (2 * depth as u32).wrapping_add(self.key.as_deref().map_or(0, text_width))
    }
}

impl Printer<'_, '_, '_> {
    fn is_folded(&self, node: &Node, depth: i32) -> bool {
        node.n_children() > 0 && fold_is_folded(self.fold, node.path.as_deref(), depth, self.level)
    }

    /// Widest indent and key of the rows shown (capped)
    fn measure(&self, node: &Node, depth: i32, width: &mut u32, rows: &mut u32) {
        for &child in node.kids() {
            if *rows >= MAX_LINES {
                break;
            }
            let child = &self.tree.nodes[child];
            *rows += 1;
            *width = (*width).max(child.row_width(depth + 1).min(KEY_COLUMN_MAX));
            if !self.is_folded(child, depth + 1) {
                self.measure(child, depth + 1, width, rows);
            }
        }
    }

    /// "3 keys", "2 items", "{}" / "[]" when empty, or the summary set
    fn append_count(&mut self, node: &Node) {
        let n = node.n_children();
        let count = match &node.value {
            Some(v) => v.clone(),
            None if n == 0 => {
                if node.kind == DataKind::Object {
                    b"{}".to_vec()
                } else {
                    b"[]".to_vec()
                }
            }
            None if node.kind == DataKind::Object => glib::printf_u(&ntr("%u key", "%u keys", n as u64), &[n]),
            None => glib::printf_u(&ntr("%u item", "%u items", n as u64), &[n]),
        };
        self.doc.append_styled(PreviewStyle::Comment, &count);
        if node.cut && !count.is_empty() {
            self.doc.append(b" ");
        }
        if node.cut {
            self.doc.append_styled(PreviewStyle::Comment, "…".as_bytes());
        }
    }

    fn print_row(&mut self, node: &Node, depth: i32) {
        let line_start = self.doc.offset();
        if let Some(path) = &node.path {
            self.doc.add_path(line_start, path);
        }
        let container = node.kind != DataKind::Value;
        let folded = self.is_folded(node, depth);
        if let Some(key) = &node.key {
            for _ in 1..depth {
                self.doc.append(b"  ");
            }
            if container && node.n_children() > 0 {
                self.doc.append_styled(
                    PreviewStyle::Dim,
                    if folded { FOLD_MARK_CLOSED } else { FOLD_MARK_OPEN }.as_bytes(),
                );
                self.doc.append(b" ");
            } else {
                self.doc.append(b"  ");
            }
            let key_start = self.doc.offset();
            self.doc.append_styled(PreviewStyle::Key, key);
            if depth == 1 {
                let end = self.doc.offset();
                self.doc.add_span(key_start, end, PreviewStyle::Outline1);
            }
            let width = node.row_width(depth);
            for _ in width..self.key_column.wrapping_add(2) {
                self.doc.append(b" ");
            }
            if width >= self.key_column.wrapping_add(2) {
                self.doc.append(b"  ");
            }
        }
        if container {
            self.append_count(node);
        } else if let Some(v) = &node.value {
            self.doc.append_styled(node.style, v);
        }
        let mut fold_end = self.doc.offset();
        self.doc.append(b"\n");
        self.lines += 1;
        if self.lines >= MAX_LINES {
            self.stopped = true;
        }
        if !container || node.n_children() == 0 {
            return;
        }
        if !folded {
            let tree = self.tree;
            for &child in node.kids() {
                if self.stopped {
                    break;
                }
                self.print_row(&tree.nodes[child], depth + 1);
            }
            fold_end = self.doc.offset() - 1; // the end of the last row, before its line break
        }
        self.doc.add_fold(line_start, fold_end, node.path.as_deref(), folded);
    }
}
