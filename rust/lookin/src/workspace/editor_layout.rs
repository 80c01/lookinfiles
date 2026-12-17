//! The shape of the dedicated editor panel in saved layouts (see
//! src/workspace/editor_layout.h): its splits, their sizes, which panes
//! hold files and the terminal tabs of each pane, without the files
//! themselves; and the exact arrangement of the editor tabs, put back after
//! a layout preview or a history step.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_types::{AppData, EditorTab};
use crate::editor::editor::editor_close_tab;
use crate::editor::editor_notebooks::{editor_get_all_notebooks, editor_move_page_to, editor_move_tab_to,
                                      editor_notebook_new, editor_notebook_split, editor_page_is_movable,
                                      editor_page_layout_key, editor_remove_empty_notebooks};
use crate::glib::{array_items, Gboolean, FALSE, TRUE};
#[cfg(have_vte)]
use crate::terminal::term_layout::{terminal_attach_tab, terminal_detach_tab};
#[cfg(have_vte)]
use crate::terminal::terminal::{terminal_add_tab, terminal_move_tab};
use crate::workspace::layout_store::{layout_store_tool_tab_place, layout_store_tool_tabs_add};
use crate::workspace::tab_tree::{tab_tree_free, tab_tree_notebook_add, tab_tree_notebook_new, tab_tree_parse,
                                 tab_tree_split_new, tab_tree_terminal_count, tab_tree_to_string, TabTreeNode};
use gtk4::ffi as gtk;
use gtk4::ffi::{GtkNotebook, GtkWidget};
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

/// Share of a split's first child, kept on the GtkPaned and applied by
/// workspace.c (as for the session and the terminal panes)
const PANED_FRAC_KEY: &CStr = c"term-paned-frac";
/// LAYOUT_EDITOR_FILES
const LAYOUT_EDITOR_FILES: c_uint = 0;
/// LAYOUT_TOOL_PREVIEW
const LAYOUT_TOOL_PREVIEW: c_int = -1;
/// TAB_TREE_TERMINAL
const TAB_TREE_TERMINAL: c_uint = c_uint::MAX;
/// TAB_TREE_TOOL
const TAB_TREE_TOOL: c_uint = c_uint::MAX - 1;

#[cfg(have_vte)]
extern "C" {
    fn vte_terminal_get_type() -> gl::GType;
}

unsafe fn is_a(w: *mut GtkWidget, t: gl::GType) -> bool {
    !w.is_null() && gobject::g_type_check_instance_is_a(w.cast(), t) != FALSE
}

unsafe fn is_notebook(w: *mut GtkWidget) -> bool {
    is_a(w, gtk::gtk_notebook_get_type())
}

unsafe fn is_paned(w: *mut GtkWidget) -> bool {
    is_a(w, gtk::gtk_paned_get_type())
}

unsafe fn tab_of_page(app: *mut AppData, child: *mut GtkWidget) -> *mut EditorTab {
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && (*t).container == child {
            return t;
        }
        l = (*l).next;
    }
    null_mut()
}

#[cfg(have_vte)]
unsafe fn is_terminal(page: *mut GtkWidget) -> bool {
    is_a(page, vte_terminal_get_type())
}

#[cfg(not(have_vte))]
unsafe fn is_terminal(_page: *mut GtkWidget) -> bool {
    false
}

/// A page that moves like an editor tab but is neither one nor a terminal (a
/// canvas): laid out with the files
unsafe fn is_other(app: *mut AppData, page: *mut GtkWidget) -> bool {
    !is_terminal(page) && editor_page_is_movable(page) != FALSE && tab_of_page(app, page).is_null()
}

unsafe fn nb_pages(nb: *mut GtkNotebook) -> c_int {
    gtk::gtk_notebook_get_n_pages(nb)
}

unsafe fn nb_page(nb: *mut GtkNotebook, p: c_int) -> *mut GtkWidget {
    gtk::gtk_notebook_get_nth_page(nb, p)
}

/// The notebooks of editor_get_all_notebooks(), the array freed
unsafe fn all_notebooks(app: *mut AppData) -> Vec<*mut GtkNotebook> {
    let arr = editor_get_all_notebooks(app);
    let r = &*arr;
    let out = (0..r.len as usize).map(|i| *r.pdata.add(i) as *mut GtkNotebook).collect();
    gl::g_ptr_array_unref(arr);
    out
}

unsafe fn tabs_of<'a>(node: *const TabTreeNode) -> &'a [c_uint] {
    array_items::<c_uint>((*node).tabs)
}

// ---------------------------------------------------------------------------
// Capture
// ---------------------------------------------------------------------------

/// "[0,t,o...]": the files marker when it holds files, a "t" per terminal
/// tab, an "o" per tool tab (editor_page_layout_key()); NULL when it holds
/// none of them
unsafe fn capture_notebook(app: *mut AppData, nb: *mut GtkNotebook) -> *mut TabTreeNode {
    let node = tab_tree_notebook_new();
    let mut files = false;
    for p in 0..nb_pages(nb) {
        let page = nb_page(nb, p);
        if is_terminal(page) {
            tab_tree_notebook_add(node, TAB_TREE_TERMINAL);
        } else if !editor_page_layout_key(page).is_null() {
            tab_tree_notebook_add(node, TAB_TREE_TOOL);
        } else if !tab_of_page(app, page).is_null() || is_other(app, page) {
            files = true;
        }
    }
    if files {
        let marker: c_uint = LAYOUT_EDITOR_FILES;
        gl::g_array_prepend_vals((*node).tabs.cast(), (&marker as *const c_uint).cast(), 1);
    }
    if (*(*node).tabs).len == 0 {
        tab_tree_free(node);
        return null_mut();
    }
    node
}

unsafe fn paned_frac(paned: *mut GtkWidget) -> f64 {
    let o = gtk::gtk_orientable_get_orientation(paned.cast());
    let len = if o == gtk::GTK_ORIENTATION_VERTICAL {
        gtk::gtk_widget_get_height(paned)
    } else {
        gtk::gtk_widget_get_width(paned)
    };
    let saved = gobject::g_object_get_data(paned.cast(), PANED_FRAC_KEY.as_ptr()) as *const f64;
    if len > 40 {
        return gtk::gtk_paned_get_position(paned.cast()) as f64 / len as f64;
    }
    if !saved.is_null() {
        *saved
    } else {
        0.5
    }
}

unsafe fn capture_widget(app: *mut AppData, w: *mut GtkWidget) -> *mut TabTreeNode {
    if w.is_null() {
        return null_mut();
    }
    if is_notebook(w) {
        return capture_notebook(app, w.cast());
    }
    if !is_paned(w) {
        return null_mut();
    }
    let first = capture_widget(app, gtk::gtk_paned_get_start_child(w.cast()));
    let second = capture_widget(app, gtk::gtk_paned_get_end_child(w.cast()));
    let vertical = gtk::gtk_orientable_get_orientation(w.cast()) == gtk::GTK_ORIENTATION_VERTICAL;
    tab_tree_split_new(vertical as Gboolean, paned_frac(w), first, second)
}

/// Shape of the current workspace's editor panel; "" when it is not shown
/// or holds no tab. Caller frees.
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn editor_layout_capture(app: *mut AppData) -> *mut c_char {
    if app.is_null() || (*app).editor_dedicated == FALSE || (*app).editor_box.is_null() {
        return gl::g_strdup(c"".as_ptr());
    }
    let tree = capture_widget(app, gtk::gtk_widget_get_first_child((*app).editor_box));
    let text = tab_tree_to_string(tree);
    tab_tree_free(tree);
    text
}

/// The tool pages of nb (pane: its place) added to *text
unsafe fn capture_tools_of(nb: *mut GtkNotebook, pane: c_int, text: &mut *mut c_char) {
    for p in 0..nb_pages(nb) {
        let key = editor_page_layout_key(nb_page(nb, p));
        if !key.is_null() {
            let more = layout_store_tool_tabs_add(*text, key, pane);
            gl::g_free((*text).cast());
            *text = more;
        }
    }
}

/// The panes of w in the order of capture_widget(), counting those it keeps
unsafe fn capture_tools_widget(app: *mut AppData, w: *mut GtkWidget, pane: &mut c_int, text: &mut *mut c_char) {
    if w.is_null() {
        return;
    }
    if is_notebook(w) {
        let node = capture_notebook(app, w.cast());
        if !node.is_null() {
            capture_tools_of(w.cast(), *pane, text);
            *pane += 1;
            tab_tree_free(node);
        }
        return;
    }
    if is_paned(w) {
        capture_tools_widget(app, gtk::gtk_paned_get_start_child(w.cast()), pane, text);
        capture_tools_widget(app, gtk::gtk_paned_get_end_child(w.cast()), pane, text);
    }
}

/// Where the tool pages are, as layout_store.h tool_tabs text. Caller frees.
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn editor_layout_capture_tools(app: *mut AppData) -> *mut c_char {
    let mut text = gl::g_strdup(c"".as_ptr());
    if app.is_null() {
        return text;
    }
    if !(*app).notebook.is_null() {
        capture_tools_of((*app).notebook.cast(), LAYOUT_TOOL_PREVIEW, &mut text);
    }
    if (*app).editor_dedicated != FALSE && !(*app).editor_box.is_null() {
        let mut pane = 0;
        capture_tools_widget(app, gtk::gtk_widget_get_first_child((*app).editor_box), &mut pane, &mut text);
    }
    text
}

/// Move page to the end of the preview notebook, its tab in front staying there
unsafe fn move_to_preview(app: *mut AppData, page: *mut GtkWidget) {
    let nb: *mut GtkNotebook = (*app).notebook.cast();
    let cur = gtk::gtk_notebook_get_current_page(nb);
    let front = if cur >= 0 { nb_page(nb, cur) } else { null_mut() };
    editor_move_page_to(app, page, nb, -1);
    let num = if !front.is_null() { gtk::gtk_notebook_page_num(nb, front) } else { -1 };
    if num >= 0 {
        gtk::gtk_notebook_set_current_page(nb, num);
    }
}

/// Where tools places page: Some(place) for a listed tool page
unsafe fn tool_place(page: *mut GtkWidget, tools: *const c_char) -> Option<c_int> {
    let key = editor_page_layout_key(page);
    let mut place: c_int = 0;
    (!key.is_null() && layout_store_tool_tab_place(tools, key, &mut place) != FALSE).then_some(place)
}

/// The tool pages of the editor panel that tools puts in the preview go there
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn editor_layout_place_tools(app: *mut AppData, tools: *const c_char) {
    if app.is_null() || (*app).notebook.is_null() || tools.is_null() || *tools == 0 {
        return;
    }
    let mut moving = Vec::new();
    for nb in all_notebooks(app) {
        for p in 0..nb_pages(nb) {
            let page = nb_page(nb, p);
            if tool_place(page, tools) == Some(LAYOUT_TOOL_PREVIEW) {
                moving.push(page);
            }
        }
    }
    for &page in &moving {
        move_to_preview(app, page);
    }
    if !moving.is_empty() {
        editor_remove_empty_notebooks(app);
    }
}

/// Terminal tabs in the current workspace's editor panel
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn editor_layout_terminal_count(app: *mut AppData) -> c_uint {
    if app.is_null() {
        return 0;
    }
    let mut n = 0;
    for nb in all_notebooks(app) {
        for p in 0..nb_pages(nb) {
            n += is_terminal(nb_page(nb, p)) as c_uint;
        }
    }
    n
}

/// The movable pages of nb that are documents (canvases...), not tool tabs
unsafe fn count_others(app: *mut AppData, nb: *mut GtkNotebook) -> c_uint {
    let mut n = 0;
    for p in 0..nb_pages(nb) {
        let page = nb_page(nb, p);
        n += (is_other(app, page) && editor_page_layout_key(page).is_null()) as c_uint;
    }
    n
}

/// Open file tabs and canvases, in the editor panel or the preview notebook
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn editor_layout_file_count(app: *mut AppData) -> c_uint {
    if app.is_null() {
        return 0;
    }
    let mut n = 0;
    let mut l = (*app).editors;
    while !l.is_null() {
        n += !(*l).data.is_null() as c_uint;
        l = (*l).next;
    }
    for nb in all_notebooks(app) {
        n += count_others(app, nb);
    }
    if !(*app).notebook.is_null() {
        n += count_others(app, (*app).notebook.cast());
    }
    n
}

/// Terminal tabs the shape text asks for
///
/// # Safety
/// `text` NULL or a string.
#[no_mangle]
pub unsafe extern "C" fn editor_layout_wanted_terminals(text: *const c_char) -> c_uint {
    let tree = tab_tree_parse(text);
    let n = tab_tree_terminal_count(tree);
    tab_tree_free(tree);
    n
}

// ---------------------------------------------------------------------------
// Apply
// ---------------------------------------------------------------------------

/// The first notebook of the panel (a new one when the panel is empty)
unsafe fn panel_root(app: *mut AppData) -> *mut GtkNotebook {
    let mut nb = all_notebooks(app).first().copied().unwrap_or(null_mut());
    if nb.is_null() && gtk::gtk_widget_get_first_child((*app).editor_box).is_null() {
        let w = editor_notebook_new(app);
        gtk::gtk_box_append((*app).editor_box.cast(), w);
        (*app).editor_notebook = w;
        nb = w.cast();
    }
    nb
}

unsafe extern "C" fn free_frac(data: *mut c_void) {
    gl::g_free(data);
}

/// Split nb as node describes; leaves gets the notebooks, nodes their descriptions
unsafe fn build(app: *mut AppData, node: *const TabTreeNode, nb: *mut GtkNotebook, leaves: &mut Vec<*mut GtkNotebook>,
                nodes: &mut Vec<*const TabTreeNode>) {
    if (*node).is_notebook != FALSE {
        leaves.push(nb);
        nodes.push(node);
        return;
    }
    let second = editor_notebook_split(app, nb, (*node).vertical);
    if second.is_null() {
        build(app, (*node).first, nb, leaves, nodes);
        return;
    }
    let frac = gl::g_malloc(std::mem::size_of::<f64>()) as *mut f64;
    *frac = (*node).frac;
    gobject::g_object_set_data_full(gtk::gtk_widget_get_parent(second).cast(), PANED_FRAC_KEY.as_ptr(), frac.cast(),
                                    Some(free_frac));
    build(app, (*node).first, nb, leaves, nodes);
    build(app, (*node).second, second.cast(), leaves, nodes);
}

unsafe fn holds_files(node: *const TabTreeNode) -> bool {
    tabs_of(node).iter().any(|&tab| tab != TAB_TREE_TERMINAL && tab != TAB_TREE_TOOL)
}

/// Which files pane (index in the panes of files) each file tab goes to: its
/// source pane's rank, the last pane beyond; then each empty pane takes the
/// last tab, not a current page when possible, of the fullest pane
unsafe fn assign_files(files: &[*mut EditorTab], ranks: &[c_uint], n_panes: usize, currents: &[*mut GtkWidget])
                       -> Vec<usize> {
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
            if !currents.contains(&(*files[k]).container) {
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

/// Gather every tab of the panel in root, split it as tree describes and
/// place the tabs (see editor_layout_apply())
#[allow(clippy::too_many_arguments)]
unsafe fn rebuild(app: *mut AppData, tree: *const TabTreeNode, root: *mut GtkNotebook, files: &mut [*mut EditorTab],
                  ranks: &[c_uint], terms: &[*mut GtkWidget], others: &mut Vec<*mut GtkWidget>,
                  currents: &mut Vec<*mut GtkWidget>, mut focused: *mut EditorTab, spare: *mut gl::GPtrArray,
                  tools: *const c_char) {
    #[cfg(have_vte)]
    let wanted = tab_tree_terminal_count(tree);
    #[cfg(not(have_vte))]
    let _ = terms;

    // The tool pages tools puts in the preview go there
    for i in (0..others.len()).rev() {
        let page = others[i];
        if !(*app).notebook.is_null() && tool_place(page, tools) == Some(LAYOUT_TOOL_PREVIEW) {
            move_to_preview(app, page);
            others.remove(i);
        }
    }

    // Every tab into the first pane, the other panes removed, then split it
    for &tab in files.iter() {
        if (*tab).nb != root.cast() {
            editor_move_tab_to(app, tab, root, -1, FALSE);
        }
    }
    #[cfg(have_vte)]
    for &t in terms {
        terminal_move_tab(t, root);
    }
    for &page in others.iter() {
        editor_move_page_to(app, page, root, -1);
    }
    if nb_pages(root) > 0 {
        editor_remove_empty_notebooks(app);
    }
    let mut leaves = Vec::new();
    let mut nodes = Vec::new();
    build(app, tree, root, &mut leaves, &mut nodes);

    // The file tabs to the panes of files
    let mut file_panes: Vec<usize> = (0..leaves.len()).filter(|&i| holds_files(nodes[i])).collect();
    if file_panes.is_empty() {
        file_panes.push(0);
    }
    let target = assign_files(files, ranks, file_panes.len(), currents);
    for (k, &tab) in files.iter().enumerate() {
        let nb = leaves[file_panes[target[k]]];
        if (*tab).nb != nb.cast() {
            editor_move_tab_to(app, tab, nb, -1, FALSE);
        }
    }
    // The other pages to the first pane of files, the tool pages to the pane
    // tools gives them
    let first_files = leaves[file_panes[0]];
    for &page in others.iter() {
        let to = match tool_place(page, tools) {
            Some(place) if place >= 0 && (place as usize) < leaves.len() => leaves[place as usize],
            _ => first_files,
        };
        editor_move_page_to(app, page, to, -1);
    }

    // Two views of a file brought into one pane: the first stays (both in
    // a preview, which closes nothing)
    let mut k = 0;
    while k < files.len() && spare.is_null() {
        let mut tab = files[k];
        let mut q = 0;
        while q < k && !tab.is_null() {
            let other = files[q];
            if !other.is_null() && (*other).nb == (*tab).nb && (*other).buffer == (*tab).buffer {
                if let Some(pos) = currents.iter().position(|&c| c == (*tab).container) {
                    currents.remove(pos);
                }
                if focused == tab {
                    focused = other;
                }
                editor_close_tab(app, tab); // no question: the other view keeps the changes
                files[k] = null_mut();
                tab = null_mut();
            }
            q += 1;
        }
        k += 1;
    }

    // Running terminals fill the terminal tabs in order, new shells the rest
    #[cfg(have_vte)]
    let mut next = 0usize;
    #[cfg(have_vte)]
    let mut last_term_nb: *mut GtkNotebook = null_mut();
    #[cfg(have_vte)]
    {
        let mut i = 0;
        while wanted > 0 && i < leaves.len() {
            let node = nodes[i];
            let nb = leaves[i];
            for &t in tabs_of(node) {
                if t != TAB_TREE_TERMINAL {
                    continue;
                }
                last_term_nb = nb;
                if next < terms.len() {
                    terminal_move_tab(terms[next], nb);
                    next += 1;
                } else if !spare.is_null() && (*spare).len > 0 {
                    let vte = gl::g_ptr_array_steal_index(spare, 0) as *mut GtkWidget;
                    terminal_attach_tab(vte, nb);
                    gobject::g_object_unref(vte.cast());
                } else {
                    terminal_add_tab(app, nb);
                }
            }
            i += 1;
        }
    }

    // The pages current before stay current, the focused view last
    for &page in currents.iter() {
        let parent = gtk::gtk_widget_get_parent(page);
        let nb = if !parent.is_null() {
            gtk::gtk_widget_get_ancestor(parent, gtk::gtk_notebook_get_type())
        } else {
            null_mut()
        };
        let num = if !nb.is_null() { gtk::gtk_notebook_page_num(nb.cast(), page) } else { -1 };
        if num >= 0 {
            gtk::gtk_notebook_set_current_page(nb.cast(), num);
        }
    }
    if !focused.is_null() && !(*focused).nb.is_null() {
        let num = gtk::gtk_notebook_page_num((*focused).nb.cast(), (*focused).container);
        if num >= 0 {
            gtk::gtk_notebook_set_current_page((*focused).nb.cast(), num);
        }
        (*app).last_focused_editor = focused;
    }

    // Terminals beyond the layout's are stacked after the last terminal tab,
    // the arranged tab staying in front: nothing closes
    #[cfg(have_vte)]
    if !last_term_nb.is_null() && next < terms.len() {
        let current = gtk::gtk_notebook_get_current_page(last_term_nb);
        while next < terms.len() {
            terminal_move_tab(terms[next], last_term_nb);
            next += 1;
        }
        gtk::gtk_notebook_set_current_page(last_term_nb, current);
    }
    editor_remove_empty_notebooks(app);
}

/// Rebuild the editor panel (already dedicated) as text describes
///
/// # Safety
/// `app` NULL or the application's data, `text` NULL or a string.
#[no_mangle]
pub unsafe extern "C" fn editor_layout_apply(app: *mut AppData, text: *const c_char) {
    editor_layout_apply_spare(app, text, null_mut(), null());
}

/// The same for layout previews (no view closed); spare: terminals out of
/// any notebook; tools: tool_tabs text (may be NULL)
///
/// # Safety
/// `app` NULL or the application's data, `text` and `tools` NULL or
/// strings, `spare` NULL or an array of referenced terminals.
#[no_mangle]
pub unsafe extern "C" fn editor_layout_apply_spare(app: *mut AppData, text: *const c_char, spare: *mut gl::GPtrArray,
                                                   tools: *const c_char) {
    let tree = tab_tree_parse(text);
    if tree.is_null() || app.is_null() || (*app).editor_box.is_null() {
        tab_tree_free(tree);
        return;
    }
    let focused = if !gl::g_list_find((*app).editors, (*app).last_focused_editor.cast()).is_null() {
        (*app).last_focused_editor
    } else {
        null_mut()
    };

    // What the panel holds now: file tabs with the rank of their source
    // pane among those holding files, terminals, current pages
    let mut files: Vec<*mut EditorTab> = Vec::new();
    let mut ranks: Vec<c_uint> = Vec::new();
    let mut terms: Vec<*mut GtkWidget> = Vec::new(); // a ref each
    let mut others: Vec<*mut GtkWidget> = Vec::new();
    let mut currents: Vec<*mut GtkWidget> = Vec::new();
    let mut rank: c_uint = 0;
    for nb in all_notebooks(app) {
        let current = gtk::gtk_notebook_get_current_page(nb);
        if current >= 0 {
            currents.push(nb_page(nb, current));
        }
        let mut had_files = false;
        for p in 0..nb_pages(nb) {
            let page = nb_page(nb, p);
            let tab = if is_terminal(page) { null_mut() } else { tab_of_page(app, page) };
            if is_terminal(page) {
                terms.push(gobject::g_object_ref(page.cast()).cast());
            } else if !tab.is_null() {
                files.push(tab);
                ranks.push(rank);
                had_files = true;
            } else if is_other(app, page) {
                others.push(page);
            }
        }
        rank += had_files as c_uint;
    }
    // The tool pages of the preview that tools puts in a pane
    if !(*app).notebook.is_null() {
        let nb: *mut GtkNotebook = (*app).notebook.cast();
        for p in 0..nb_pages(nb) {
            let page = nb_page(nb, p);
            if matches!(tool_place(page, tools), Some(place) if place >= 0) {
                others.push(page);
            }
        }
    }
    let wanted = tab_tree_terminal_count(tree);
    let root = if !files.is_empty() || !terms.is_empty() || !others.is_empty() || wanted > 0 {
        panel_root(app)
    } else {
        null_mut()
    };
    if !root.is_null() {
        rebuild(app, tree, root, &mut files, &ranks, &terms, &mut others, &mut currents, focused, spare, tools);
    }
    for t in terms {
        gobject::g_object_unref(t.cast());
    }
    tab_tree_free(tree);
}

#[path = "editor_snapshot.rs"]
mod snapshot;
pub use snapshot::*;
