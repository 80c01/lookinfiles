//! The shape of the dedicated editor panel in saved layouts (see
//! workspace/layout_store.rs): its splits, their sizes, which panes
//! hold files and the terminal tabs of each pane, without the files
//! themselves; and the exact arrangement of the editor tabs, put back after
//! a layout preview or a history step.

#![forbid(unsafe_code)]

use crate::core::app_types::{App, Tab as CoreTab};
use crate::editor::editor::editor_close_tab;
#[cfg(have_vte)]
use crate::editor::editor_notebooks::notebook_of_page;
use crate::editor::editor_notebooks::{
    editor_notebooks, editor_remove_empty_notebooks, move_page_to, move_tab_to, notebook_new, page_is_movable,
    page_layout_key, split_notebook,
};
use crate::gtk_glue::{paned_frac_data, set_paned_frac_data};
#[cfg(have_vte)]
use crate::terminal::term_layout::{terminal_attach_tab, terminal_detach_tab};
#[cfg(have_vte)]
use crate::terminal::terminal::{terminal_add_tab, terminal_move_tab};
use crate::widgets::pane_geometry::PaneZone;
use crate::workspace::layout_store::{layout_store_tool_tab_place, layout_store_tool_tabs_add};
use crate::workspace::layout_store::{LAYOUT_EDITOR_FILES, LAYOUT_TOOL_PREVIEW};
use crate::workspace::tab_tree::{
    tab_tree_parse, tab_tree_split_new, tab_tree_terminal_count, tab_tree_to_string, TabTreeNode,
};
use crate::workspace::tab_tree::{TAB_TREE_TERMINAL, TAB_TREE_TOOL};
use gtk4::prelude::*;
use gtk4::{Notebook, Orientation, Paned, Widget};
use std::collections::HashMap;

// ---------------------------------------------------------------------------
// The application and its tabs
// ---------------------------------------------------------------------------

/// The application's data, read and changed through these accessors only
#[derive(Clone, Copy)]
struct Ctx(App);

impl Ctx {
    /// The editor tabs, in the order of the application's list
    fn editors(self) -> Vec<Tab> {
        self.0.editors.tabs.borrow().iter().cloned().map(Tab).collect()
    }

    /// The widgets of AppData: (editors.panel, frame.notebook) and editors.dedicated
    fn fields(self) -> (Option<gtk4::Box>, Option<Notebook>, bool) {
        let (b, nb) = (self.0.editors.panel.get(), self.0.frame.notebook.get());
        (b.and_then(|w| w.downcast().ok()), nb.and_then(|w| w.downcast().ok()), self.0.editors.dedicated.get())
    }

    fn editor_box(self) -> Option<gtk4::Box> {
        self.fields().0
    }

    /// The preview notebook
    fn preview(self) -> Option<Notebook> {
        self.fields().1
    }

    /// The editor tab focused last, when still open
    fn focused(self) -> Option<Tab> {
        let last = Tab(self.0.editors.last_focused_tab.borrow().upgrade()?);
        self.editors().contains(&last).then_some(last)
    }

    fn set_focused(self, tab: Tab) {
        self.0.set_last_focused(Some(&tab.0));
    }

    fn set_editor_notebook(self, nb: &Notebook) {
        self.0.editors.notebook.set(Some(nb));
    }

    fn notebooks(self) -> Vec<Notebook> {
        editor_notebooks(self.0)
    }

    fn move_tab(self, tab: &Tab, nb: &Notebook) {
        move_tab_to(self.0, &tab.0, nb, -1, false)
    }

    fn move_page(self, page: &Widget, nb: &Notebook) {
        move_page_to(self.0, page, nb, -1)
    }

    fn remove_empty_notebooks(self) {
        editor_remove_empty_notebooks(self.0)
    }

    fn split(self, nb: &Notebook, vertical: bool) -> Option<Notebook> {
        split_notebook(self.0, nb, if vertical { PaneZone::Bottom } else { PaneZone::Right })
    }

    fn new_notebook(self) -> Notebook {
        notebook_new(self.0)
    }

    fn close_tab(self, tab: &Tab) {
        editor_close_tab(self.0, &tab.0)
    }

    #[cfg(have_vte)]
    fn add_terminal(self, nb: &Notebook) {
        terminal_add_tab(self.0, nb);
    }

    fn tab_of_page(self, page: &Widget) -> Option<Tab> {
        self.editors().into_iter().find(|t| t.is_page(page))
    }

    /// A page that moves like an editor tab but is neither one nor a
    /// terminal (a canvas): laid out with the files
    fn is_other(self, page: &Widget) -> bool {
        !is_terminal(page) && page_is_movable(page) && self.tab_of_page(page).is_none()
    }

    fn is_placeable(self, page: &Widget) -> bool {
        is_terminal(page) || self.tab_of_page(page).is_some() || self.is_other(page)
    }
}

/// An editor tab of the application
#[derive(Clone)]
struct Tab(CoreTab);

impl PartialEq for Tab {
    fn eq(&self, other: &Tab) -> bool {
        std::rc::Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Tab {
    /// (container, notebook, buffer)
    fn fields(&self) -> (Option<Widget>, Option<Notebook>, Option<gtk4::TextBuffer>) {
        (self.0.container.get(), self.0.nb.get(), self.0.buffer.get())
    }

    fn is_page(&self, page: &Widget) -> bool {
        self.fields().0.as_ref() == Some(page)
    }

    fn container(&self) -> Option<Widget> {
        self.fields().0
    }

    fn in_notebook(&self, nb: &Notebook) -> bool {
        self.fields().1.as_ref() == Some(nb)
    }

    fn notebook(&self) -> Option<Notebook> {
        self.fields().1.and_then(|w| w.downcast().ok())
    }
}

/// The key of a tool page (page_layout_key()), None for other pages
fn layout_key(page: &Widget) -> Option<&'static [u8]> {
    page_layout_key(page).map(str::as_bytes)
}

#[cfg(have_vte)]
fn is_terminal(page: &Widget) -> bool {
    gtk4::glib::Type::from_name("VteTerminal").is_some_and(|t| page.type_().is_a(t))
}

#[cfg(not(have_vte))]
fn is_terminal(_page: &Widget) -> bool {
    false
}

/// Move the terminal tab vte to the end of nb
#[cfg(have_vte)]
fn move_terminal(vte: &Widget, nb: &Notebook) {
    terminal_move_tab(vte, nb)
}

/// Add the detached terminal vte as the last tab of nb
#[cfg(have_vte)]
fn attach_terminal(vte: &Widget, nb: &Notebook) {
    terminal_attach_tab(vte, nb)
}

/// Take the terminal page out of its notebook (a reference held)
#[cfg(have_vte)]
fn detach_terminal(page: &Widget) -> Option<Widget> {
    terminal_detach_tab(page)
}

fn pages_of(nb: &Notebook) -> Vec<Widget> {
    (0..nb.n_pages()).filter_map(|p| nb.nth_page(Some(p))).collect()
}

fn current_of(nb: &Notebook) -> Option<Widget> {
    nb.current_page().and_then(|p| nb.nth_page(Some(p)))
}

/// Bring page to the front of nb, when it is one of its pages
fn show_page(nb: &Notebook, page: &Widget) {
    if let Some(num) = nb.page_num(page) {
        nb.set_current_page(Some(num));
    }
}

impl TabTreeNode {
    fn tabs_of(&self) -> &[u32] {
        &self.tabs
    }
}

// ---------------------------------------------------------------------------
// Capture
// ---------------------------------------------------------------------------

impl Ctx {
    /// "[0,t,o...]": the files marker when it holds files, a "t" per terminal
    /// tab, an "o" per tool tab (page_layout_key()); None when it holds
    /// none of them
    fn capture_notebook(self, nb: &Notebook) -> Option<TabTreeNode> {
        let mut node = TabTreeNode::new();
        let mut files = false;
        for page in pages_of(nb) {
            if is_terminal(&page) {
                node.add_tab(TAB_TREE_TERMINAL);
            } else if layout_key(&page).is_some() {
                node.add_tab(TAB_TREE_TOOL);
            } else if self.tab_of_page(&page).is_some() || self.is_other(&page) {
                files = true;
            }
        }
        if files {
            node.tabs.insert(0, LAYOUT_EDITOR_FILES);
        }
        (!node.tabs.is_empty()).then_some(node)
    }
}

fn paned_frac(paned: &Paned) -> f64 {
    let len = if paned.orientation() == Orientation::Vertical { paned.height() } else { paned.width() };
    if len > 40 {
        return paned.position() as f64 / len as f64;
    }
    paned_frac_data(paned).unwrap_or(0.5)
}

impl Ctx {
    fn capture_widget(self, w: Option<Widget>) -> Option<TabTreeNode> {
        let w = w?;
        if let Some(nb) = w.downcast_ref::<Notebook>() {
            return self.capture_notebook(nb);
        }
        let paned = w.downcast_ref::<Paned>()?;
        let first = self.capture_widget(paned.start_child());
        let second = self.capture_widget(paned.end_child());
        tab_tree_split_new(paned.orientation() == Orientation::Vertical, paned_frac(paned), first, second)
    }
}

/// Shape of the current workspace's editor panel; "" when it is not shown
/// or holds no tab.
pub fn editor_layout_capture(app: App) -> Vec<u8> {
    let app = Ctx(app);
    let (editor_box, _, dedicated) = app.fields();
    match editor_box {
        Some(b) if dedicated => tab_tree_to_string(app.capture_widget(b.first_child()).as_ref()),
        _ => Vec::new(),
    }
}

/// The tool pages of nb (pane: its place) added to text
fn capture_tools_of(nb: &Notebook, pane: i32, text: &mut Vec<u8>) {
    for page in pages_of(nb) {
        if let Some(key) = layout_key(&page) {
            *text = layout_store_tool_tabs_add(text, key, pane);
        }
    }
}

impl Ctx {
    /// The panes of w in the order of Ctx::capture_widget(), counting those it keeps
    fn capture_tools_widget(self, w: Option<Widget>, pane: &mut i32, text: &mut Vec<u8>) {
        let Some(w) = w else { return };
        if let Some(nb) = w.downcast_ref::<Notebook>() {
            if self.capture_notebook(nb).is_some() {
                capture_tools_of(nb, *pane, text);
                *pane += 1;
            }
        } else if let Some(paned) = w.downcast_ref::<Paned>() {
            self.capture_tools_widget(paned.start_child(), pane, text);
            self.capture_tools_widget(paned.end_child(), pane, text);
        }
    }
}

/// Where the tool pages are, as layout_store.rs tool_tabs text.
pub fn editor_layout_capture_tools(app: App) -> Vec<u8> {
    let mut text = Vec::new();
    let app = Ctx(app);
    let (editor_box, preview, dedicated) = app.fields();
    if let Some(nb) = preview {
        capture_tools_of(&nb, LAYOUT_TOOL_PREVIEW, &mut text);
    }
    if let Some(b) = editor_box.filter(|_| dedicated) {
        let mut pane = 0;
        app.capture_tools_widget(b.first_child(), &mut pane, &mut text);
    }
    text
}

impl Ctx {
    /// Move page to the end of the preview notebook, its tab in front staying there
    fn move_to_preview(self, nb: &Notebook, page: &Widget) {
        let front = current_of(nb);
        self.move_page(page, nb);
        if let Some(front) = front {
            show_page(nb, &front);
        }
    }
}

/// Where tools places page: Some(place) for a listed tool page
fn tool_place(page: &Widget, tools: &[u8]) -> Option<i32> {
    layout_store_tool_tab_place(tools, layout_key(page)?)
}

/// The tool pages of the editor panel that tools puts in the preview go
/// there
pub fn editor_layout_place_tools(app: App, tools: &[u8]) {
    let app = Ctx(app);
    let Some(preview) = app.preview() else { return };
    if tools.is_empty() {
        return;
    }
    let moving: Vec<Widget> = app
        .notebooks()
        .iter()
        .flat_map(pages_of)
        .filter(|page| tool_place(page, tools) == Some(LAYOUT_TOOL_PREVIEW))
        .collect();
    for page in &moving {
        app.move_to_preview(&preview, page);
    }
    if !moving.is_empty() {
        app.remove_empty_notebooks();
    }
}

/// Terminal tabs in the current workspace's editor panel
pub fn editor_layout_terminal_count(app: App) -> u32 {
    let app = Ctx(app);
    app.notebooks().iter().flat_map(pages_of).filter(is_terminal).count() as u32
}

impl Ctx {
    /// The movable pages of nb that are documents (canvases...), not tool tabs
    fn count_others(self, nb: &Notebook) -> u32 {
        pages_of(nb).iter().filter(|page| self.is_other(page) && layout_key(page).is_none()).count() as u32
    }
}

/// Open file tabs and canvases, in the editor panel or the preview notebook
pub fn editor_layout_file_count(app: App) -> u32 {
    let app = Ctx(app);
    let mut n = app.editors().len() as u32;
    for nb in app.notebooks() {
        n += app.count_others(&nb);
    }
    if let Some(nb) = app.preview() {
        n += app.count_others(&nb);
    }
    n
}

/// Terminal tabs the shape text asks for
pub fn editor_layout_wanted_terminals(text: &[u8]) -> u32 {
    tab_tree_terminal_count(tab_tree_parse(text).as_ref())
}

// ---------------------------------------------------------------------------
// Apply
// ---------------------------------------------------------------------------

impl Ctx {
    /// The first notebook of the panel (a new one when the panel is empty)
    fn panel_root(self) -> Option<Notebook> {
        if let Some(nb) = self.notebooks().into_iter().next() {
            return Some(nb);
        }
        let editor_box = self.editor_box()?;
        if editor_box.first_child().is_some() {
            return None;
        }
        let nb = self.new_notebook();
        editor_box.append(&nb);
        self.set_editor_notebook(&nb);
        Some(nb)
    }

    /// Split nb as node describes; leaves gets the notebooks, nodes their descriptions
    fn build<'a>(
        self,
        node: Option<&'a TabTreeNode>,
        nb: &Notebook,
        leaves: &mut Vec<Notebook>,
        nodes: &mut Vec<&'a TabTreeNode>,
    ) {
        let Some(node) = node else { return };
        if node.is_notebook {
            leaves.push(nb.clone());
            nodes.push(node);
            return;
        }
        let Some(second) = self.split(nb, node.vertical) else {
            self.build(node.first.as_deref(), nb, leaves, nodes);
            return;
        };
        if let Some(paned) = second.parent() {
            set_paned_frac_data(&paned, node.frac);
        }
        self.build(node.first.as_deref(), nb, leaves, nodes);
        self.build(node.second.as_deref(), &second, leaves, nodes);
    }
}

impl TabTreeNode {
    fn holds_files(&self) -> bool {
        self.tabs_of().iter().any(|&tab| tab != TAB_TREE_TERMINAL && tab != TAB_TREE_TOOL)
    }
}

/// Which files pane (index in the panes of files) each file tab goes to: its
/// source pane's rank, the last pane beyond; then each empty pane takes the
/// last tab, not a current page when possible, of the fullest pane
fn assign_files(files: &[Tab], ranks: &[u32], n_panes: usize, currents: &[Widget]) -> Vec<usize> {
    let mut target: Vec<usize> = ranks.iter().map(|&r| (r as usize).min(n_panes - 1)).collect();
    let mut count = vec![0u32; n_panes];
    for &t in &target {
        count[t] += 1;
    }
    for j in 0..n_panes {
        if count[j] > 0 {
            continue;
        }
        let mut m = 0;
        for i in 1..n_panes {
            m = if count[i] > count[m] { i } else { m };
        }
        if count[m] < 2 {
            break;
        }
        let mut pick: Option<usize> = None;
        for k in (0..files.len()).rev() {
            if target[k] != m {
                continue;
            }
            if pick.is_none() {
                pick = Some(k);
            }
            if !currents.iter().any(|c| files[k].is_page(c)) {
                pick = Some(k);
                break;
            }
        }
        if let Some(p) = pick {
            target[p] = j;
        }
        count[m] -= 1;
        count[j] += 1;
    }
    target
}

/// What the panel holds when a layout is applied (see editor_layout_apply_spare())
struct Held {
    /// file tabs, with the rank of their source pane among those holding files
    files: Vec<Tab>,
    ranks: Vec<u32>,
    terms: Vec<Widget>,
    others: Vec<Widget>,
    /// the current pages
    currents: Vec<Widget>,
    focused: Option<Tab>,
}

impl Ctx {
    /// Gather every tab of the panel in root, split it as tree describes and
    /// place the tabs (see editor_layout_apply_spare())
    fn rebuild(
        self,
        tree: &TabTreeNode,
        root: &Notebook,
        held: Held,
        mut spare: Option<&mut Vec<Widget>>,
        tools: &[u8],
    ) {
        let Held { files, ranks, terms, mut others, mut currents, mut focused } = held;
        #[cfg(have_vte)]
        let wanted = tab_tree_terminal_count(Some(tree));

        // The tool pages tools puts in the preview go there
        if let Some(preview) = self.preview() {
            others.retain(|page| {
                let to_preview = tool_place(page, tools) == Some(LAYOUT_TOOL_PREVIEW);
                if to_preview {
                    self.move_to_preview(&preview, page);
                }
                !to_preview
            });
        }

        // Every tab into the first pane, the other panes removed, then split it
        for tab in &files {
            if !tab.in_notebook(root) {
                self.move_tab(tab, root);
            }
        }
        #[cfg(have_vte)]
        for t in &terms {
            move_terminal(t, root);
        }
        for page in &others {
            self.move_page(page, root);
        }
        if root.n_pages() > 0 {
            self.remove_empty_notebooks();
        }
        let mut leaves = Vec::new();
        let mut nodes = Vec::new();
        self.build(Some(tree), root, &mut leaves, &mut nodes);

        // The file tabs to the panes of files
        let mut file_panes: Vec<usize> = (0..leaves.len()).filter(|&i| nodes[i].holds_files()).collect();
        if file_panes.is_empty() {
            file_panes.push(0);
        }
        let target = assign_files(&files, &ranks, file_panes.len(), &currents);
        for (k, tab) in files.iter().enumerate() {
            let nb = &leaves[file_panes[target[k]]];
            if !tab.in_notebook(nb) {
                self.move_tab(tab, nb);
            }
        }
        // The other pages to the first pane of files, the tool pages to the pane
        // tools gives them
        let first_files = &leaves[file_panes[0]];
        for page in &others {
            let to = match tool_place(page, tools) {
                Some(place) if place >= 0 && (place as usize) < leaves.len() => &leaves[place as usize],
                _ => first_files,
            };
            self.move_page(page, to);
        }

        // Two views of a file brought into one pane: the first stays (both in
        // a preview, which closes nothing)
        if spare.is_none() {
            let mut open: Vec<Option<Tab>> = files.iter().map(|t| Some(t.clone())).collect();
            for k in 0..open.len() {
                let Some(tab) = open[k].clone() else { continue };
                let (_, tab_nb, tab_buffer) = tab.fields();
                let same = |o: &Tab| {
                    let (_, nb, buffer) = o.fields();
                    nb == tab_nb && buffer == tab_buffer
                };
                let Some(other) = open[..k].iter().flatten().find(|o| same(o)).cloned() else { continue };
                currents.retain(|c| !tab.is_page(c));
                if focused.as_ref() == Some(&tab) {
                    focused = Some(other);
                }
                self.close_tab(&tab); // no question: the other view keeps the changes
                open[k] = None;
            }
        }

        // Running terminals fill the terminal tabs in order, new shells the rest
        #[cfg(have_vte)]
        let mut next = 0usize;
        #[cfg(have_vte)]
        let mut last_term_nb: Option<Notebook> = None;
        #[cfg(have_vte)]
        if wanted > 0 {
            for (node, nb) in nodes.iter().zip(&leaves) {
                for _ in node.tabs_of().iter().filter(|&&t| t == TAB_TREE_TERMINAL) {
                    last_term_nb = Some(nb.clone());
                    if next < terms.len() {
                        move_terminal(&terms[next], nb);
                        next += 1;
                    } else if let Some(vte) = spare.as_deref_mut().filter(|s| !s.is_empty()).map(|s| s.remove(0)) {
                        attach_terminal(&vte, nb);
                    } else {
                        self.add_terminal(nb);
                    }
                }
            }
        }
        #[cfg(not(have_vte))]
        let _ = (&terms, &mut spare);

        // The pages current before stay current, the focused view last
        for page in &currents {
            let nb = page
                .parent()
                .and_then(|p| p.ancestor(Notebook::static_type()))
                .and_then(|w| w.downcast::<Notebook>().ok());
            if let Some(nb) = nb {
                show_page(&nb, page);
            }
        }
        if let Some(focused) = focused {
            if let (Some(nb), Some(page)) = (focused.notebook(), focused.container()) {
                show_page(&nb, &page);
                self.set_focused(focused);
            }
        }

        // Terminals beyond the layout's are stacked after the last terminal tab,
        // the arranged tab staying in front: nothing closes
        #[cfg(have_vte)]
        if let Some(nb) = last_term_nb.filter(|_| next < terms.len()) {
            let current = nb.current_page();
            for t in &terms[next..] {
                move_terminal(t, &nb);
            }
            nb.set_current_page(current);
        }
        self.remove_empty_notebooks();
    }
}

/// Rebuild the editor panel (already dedicated) as text describes
pub fn editor_layout_apply(app: App, text: &[u8]) {
    editor_layout_apply_spare(app, text, None, b"");
}

/// The same for layout previews (no view closed); spare: terminals out of any
/// notebook; tools: tool_tabs text (may be empty).
pub fn editor_layout_apply_spare(app: App, text: &[u8], spare: Option<&mut Vec<Widget>>, tools: &[u8]) {
    let Some(tree) = tab_tree_parse(text) else { return };
    let app = Ctx(app);
    if app.editor_box().is_none() {
        return;
    }
    let mut held = Held {
        files: Vec::new(),
        ranks: Vec::new(),
        terms: Vec::new(),
        others: Vec::new(),
        currents: Vec::new(),
        focused: app.focused(),
    };

    // What the panel holds now: file tabs with the rank of their source
    // pane among those holding files, terminals, current pages
    let mut rank = 0;
    for nb in app.notebooks() {
        held.currents.extend(current_of(&nb));
        let mut had_files = false;
        for page in pages_of(&nb) {
            if is_terminal(&page) {
                held.terms.push(page);
            } else if let Some(tab) = app.tab_of_page(&page) {
                held.files.push(tab);
                held.ranks.push(rank);
                had_files = true;
            } else if app.is_other(&page) {
                held.others.push(page);
            }
        }
        rank += had_files as u32;
    }
    // The tool pages of the preview that tools puts in a pane
    if let Some(nb) = app.preview() {
        let placed =
            pages_of(&nb).into_iter().filter(|page| matches!(tool_place(page, tools), Some(place) if place >= 0));
        held.others.extend(placed);
    }
    let wanted = tab_tree_terminal_count(Some(&tree));
    if held.files.is_empty() && held.terms.is_empty() && held.others.is_empty() && wanted == 0 {
        return;
    }
    if let Some(root) = app.panel_root() {
        app.rebuild(&tree, &root, held, spare, tools);
    }
}

#[path = "editor_snapshot.rs"]
mod snapshot;
pub use snapshot::*;
