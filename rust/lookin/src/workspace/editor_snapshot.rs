//! The exact arrangement of the editor tabs (EditorSnapshot of
//! workspace/editor_layout.rs), put back after a layout preview or
//! history step. Part of editor_layout.rs.

#![forbid(unsafe_code)]

use super::*;
use gtk4::glib::WeakRef;

/// The exact arrangement of the editor tabs
#[derive(Default)]
pub struct EditorSnapshot {
    /// weak references to editor tabs (containers) and terminals: the
    /// panel's first, then the preview notebook's
    pages: Vec<WeakRef<Widget>>,
    /// pages of the panel
    panel_count: usize,
    /// the panel's splits, tabs being indices in pages; None if empty
    panel: Option<TabTreeNode>,
    /// indices in pages of the preview notebook's tabs, in order
    preview: Vec<u32>,
    /// current page of the preview notebook
    preview_current: Option<WeakRef<Widget>>,
    /// container of the editor view focused last
    focused: Option<WeakRef<Widget>>,
}

impl EditorSnapshot {
    /// pages[index], or None if the widget was closed
    fn page(&self, index: u32) -> Option<Widget> {
        self.pages.get(index as usize).and_then(WeakRef::upgrade)
    }

    fn has_page(&self, page: &Widget) -> bool {
        self.pages.iter().any(|r| r.upgrade().as_ref() == Some(page))
    }
}

fn snapshot_widget(app: App, w: Option<Widget>, pages: &mut Vec<WeakRef<Widget>>) -> Option<TabTreeNode> {
    let w = w?;
    if let Some(nb) = w.downcast_ref::<Notebook>() {
        let mut node = tab_tree_notebook_new();
        let current = nb.current_page();
        for (p, page) in pages_of(nb).into_iter().enumerate() {
            if !app.is_placeable(&page) {
                continue;
            }
            let pos = tab_tree_notebook_add(&mut node, pages.len() as u32);
            if current == Some(p as u32) {
                node.current = pos as c_int;
            }
            pages.push(page.downgrade());
        }
        return (!node.tabs.is_empty()).then_some(node);
    }
    let paned = w.downcast_ref::<Paned>()?;
    let first = snapshot_widget(app, paned.start_child(), pages);
    let second = snapshot_widget(app, paned.end_child(), pages);
    tab_tree_split_new(paned.orientation() == Orientation::Vertical, paned_frac(paned), first, second)
}

/// Exact arrangement of the editor tabs (`app` NULL or the application's data)
pub fn editor_layout_snapshot(app: *mut AppData) -> EditorSnapshot {
    let mut snap = EditorSnapshot::default();
    let Some(app) = App::new(app) else { return snap };
    let (editor_box, preview, _) = app.fields();
    if let Some(b) = editor_box {
        snap.panel = snapshot_widget(app, b.first_child(), &mut snap.pages);
    }
    snap.panel_count = snap.pages.len();
    if let Some(nb) = preview {
        for page in pages_of(&nb) {
            snap.preview.push(snap.pages.len() as u32);
            snap.pages.push(page.downgrade());
        }
        snap.preview_current = current_of(&nb).map(|p| p.downgrade());
    }
    snap.focused = app.focused().and_then(|t| t.container()).map(|c| c.downgrade());
    snap
}

fn map_panel_leaves(node: Option<&TabTreeNode>, snap: &EditorSnapshot, map: &mut HashMap<Widget, c_int>,
                    next_pane: &mut c_int) {
    let Some(node) = node else { return };
    if node.is_notebook {
        let pane = *next_pane;
        *next_pane += 1;
        for &t in tabs_of(node) {
            if let Some(page) = snap.page(t) {
                map.insert(page, pane + 2);
            }
        }
        return;
    }
    map_panel_leaves(node.first.as_deref(), snap, map, next_pane);
    map_panel_leaves(node.second.as_deref(), snap, map, next_pane);
}

fn build_pane_map(snap: &EditorSnapshot) -> HashMap<Widget, c_int> {
    let mut map = HashMap::new();
    let mut next_pane = 0;
    map_panel_leaves(snap.panel.as_ref(), snap, &mut map, &mut next_pane);
    for &i in &snap.preview {
        if let Some(page) = snap.page(i) {
            map.insert(page, 1);
        }
    }
    map
}

/// True when every still-live page present in both snapshots is in the same pane
pub fn editor_snapshot_same_panes(a: &EditorSnapshot, b: &EditorSnapshot) -> bool {
    if std::ptr::eq(a, b) {
        return true;
    }
    let ma = build_pane_map(a);
    let mb = build_pane_map(b);
    ma.iter().all(|(key, va)| mb.get(key).is_none_or(|vb| vb == va))
}

/// Take a terminal out of its notebook into spare (closed without spare)
#[cfg(have_vte)]
fn set_aside(page: &Widget, spare: Option<&mut Vec<Widget>>) {
    if let (Some(vte), Some(spare)) = (detach_terminal(page), spare) {
        spare.push(vte);
    }
}

#[cfg(not(have_vte))]
fn set_aside(_page: &Widget, _spare: Option<&mut Vec<Widget>>) {}

/// Put page (an editor tab or a terminal, in a notebook or in spare, or
/// another movable page of a notebook) into nb
fn place_page(app: App, page: &Widget, nb: &Notebook, spare: Option<&mut Vec<Widget>>) {
    if let Some(tab) = app.tab_of_page(page) {
        if !tab.in_notebook(nb) {
            app.move_tab(&tab, nb);
        }
        return;
    }
    if app.is_other(page) {
        app.move_page(page, nb);
        return;
    }
    #[cfg(have_vte)]
    if is_terminal(page) {
        if let Some(from) = notebook_of_page(page) {
            if &from != nb {
                move_terminal(page, nb);
            }
        } else if let Some(spare) = spare {
            if let Some(i) = spare.iter().position(|w| w == page) {
                let vte = spare.remove(i);
                attach_terminal(&vte, nb);
            }
        }
    }
    #[cfg(not(have_vte))]
    let _ = spare;
}

/// Give nb's pages the order of indices (positions in pages) and its current page
fn order_pages(nb: &Notebook, snap: &EditorSnapshot, indices: &[u32], current: Option<&Widget>) {
    let mut pos = 0;
    for &i in indices {
        if let Some(page) = snap.page(i) {
            if nb.page_num(&page).is_some() {
                nb.reorder_child(&page, Some(pos));
                pos += 1;
            }
        }
    }
    if let Some(current) = current {
        show_page(nb, current);
    }
}

/// Put the tabs back as taken (`app` NULL or the application's data; spare:
/// terminals out of any notebook, or None)
pub fn editor_layout_restore(app: *mut AppData, snap: &EditorSnapshot, mut spare: Option<&mut Vec<Widget>>) {
    let Some(app) = App::new(app) else { return };
    let (editor_box, preview, _) = app.fields();
    if editor_box.is_none() {
        return;
    }
    // Every page of the panel into its first notebook, the editor tabs and
    // terminals of the preview notebook back there
    let root = if snap.panel.is_some() { panel_root(app) } else { None };
    if let Some(root) = &root {
        for i in 0..snap.panel_count {
            if let Some(page) = snap.page(i as u32) {
                place_page(app, &page, root, spare.as_deref_mut());
            }
        }
    }
    if let Some(preview) = &preview {
        for &idx in &snap.preview {
            if let Some(page) = snap.page(idx) {
                if app.tab_of_page(&page).is_some() || app.is_other(&page) || is_terminal(&page) {
                    place_page(app, &page, preview, spare.as_deref_mut());
                }
            }
        }
    }
    // What the panel holds besides: with spare (layout preview), extra
    // terminals go to spare; without spare (history), nothing closes, extra
    // pages move to the first notebook (or the preview notebook)
    let to = root.clone().or_else(|| preview.clone());
    for nb in app.notebooks() {
        if root.as_ref() == Some(&nb) {
            continue;
        }
        for page in pages_of(&nb).into_iter().rev() {
            if snap.has_page(&page) {
                continue;
            }
            if is_terminal(&page) {
                if spare.is_some() {
                    set_aside(&page, spare.as_deref_mut());
                } else if let Some(to) = &to {
                    place_page(app, &page, to, None);
                }
            } else if let Some(tab) = app.tab_of_page(&page) {
                if let Some(to) = &to {
                    app.move_tab(&tab, to);
                }
            } else if app.is_other(&page) {
                if let Some(to) = &to {
                    app.move_page(&page, to);
                }
            }
        }
    }
    if let (Some(root), true) = (&root, spare.is_some()) {
        for page in pages_of(root).into_iter().rev() {
            if is_terminal(&page) && !snap.has_page(&page) {
                set_aside(&page, spare.as_deref_mut());
            }
        }
    }

    // The splits as they were, each page in its notebook and place
    if let Some(root) = root.as_ref().filter(|r| r.n_pages() > 0) {
        app.remove_empty_notebooks();
        let mut leaves = Vec::new();
        let mut nodes = Vec::new();
        build(app, snap.panel.as_ref(), root, &mut leaves, &mut nodes);
        for (nb, node) in leaves.iter().zip(&nodes) {
            let tabs = tabs_of(node);
            for &t in tabs {
                if let Some(page) = snap.page(t) {
                    place_page(app, &page, nb, spare.as_deref_mut());
                }
            }
            let current = if node.current >= 0 { snap.page(tabs[node.current as usize]) } else { None };
            order_pages(nb, snap, tabs, current.as_ref());
        }
    }
    app.remove_empty_notebooks();
    if let Some(preview) = &preview {
        let current = snap.preview_current.as_ref().and_then(WeakRef::upgrade);
        order_pages(preview, snap, &snap.preview, current.as_ref());
    }
    let focused = snap.focused.as_ref().and_then(WeakRef::upgrade).and_then(|page| app.tab_of_page(&page));
    if let Some(focused) = focused {
        app.set_focused(focused);
    }
}
