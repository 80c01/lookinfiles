//! The exact arrangement of the editor tabs (EditorSnapshot of
//! src/workspace/editor_layout.h), put back after a layout preview or
//! history step. Part of editor_layout.rs.

use super::*;

/// A new weak reference to obj
unsafe fn weak_ref_new(obj: *mut GtkWidget) -> *mut gobject::GWeakRef {
    let r = gl::g_malloc0(std::mem::size_of::<gobject::GWeakRef>()) as *mut gobject::GWeakRef;
    gobject::g_weak_ref_init(r, obj.cast());
    r
}

unsafe extern "C" fn weak_ref_free(data: *mut c_void) {
    let r = data as *mut gobject::GWeakRef;
    if !r.is_null() {
        gobject::g_weak_ref_clear(r);
        gl::g_free(r.cast());
    }
}

unsafe fn weak_get(r: *mut gobject::GWeakRef) -> *mut GtkWidget {
    gobject::g_weak_ref_get(r) as *mut GtkWidget
}

unsafe fn clear(w: &mut *mut GtkWidget) {
    if !w.is_null() {
        gobject::g_object_unref((*w).cast());
        *w = null_mut();
    }
}

/// EditorSnapshot
pub struct EditorSnapshot {
    /// weak references to editor tabs (containers) and terminals: the
    /// panel's first, then the preview notebook's
    pages: Vec<*mut gobject::GWeakRef>,
    /// pages of the panel
    panel_count: usize,
    /// the panel's splits, tabs being indices in pages; NULL if empty
    panel: *mut TabTreeNode,
    /// indices in pages of the preview notebook's tabs, in order
    preview: Vec<c_uint>,
    /// current page of the preview notebook
    preview_current: *mut gobject::GWeakRef,
    /// container of the editor view focused last
    focused: *mut gobject::GWeakRef,
}

/// Strong reference to pages[index], or NULL if the widget was closed
unsafe fn snap_page_get(snap: *const EditorSnapshot, index: c_uint) -> *mut GtkWidget {
    if snap.is_null() || index as usize >= (*snap).pages.len() {
        return null_mut();
    }
    weak_get((&(*snap).pages)[index as usize])
}

unsafe fn snap_has_page(snap: &EditorSnapshot, page: *mut GtkWidget) -> bool {
    for &r in &snap.pages {
        let mut p = weak_get(r);
        let matched = p == page;
        clear(&mut p);
        if matched {
            return true;
        }
    }
    false
}

/// The notebook holding page, or NULL
#[cfg(have_vte)]
unsafe fn notebook_of(page: *mut GtkWidget) -> *mut GtkNotebook {
    let parent = gtk::gtk_widget_get_parent(page);
    let nb = if !parent.is_null() {
        gtk::gtk_widget_get_ancestor(parent, gtk::gtk_notebook_get_type())
    } else {
        null_mut()
    };
    if !nb.is_null() && gtk::gtk_notebook_page_num(nb.cast(), page) >= 0 {
        nb.cast()
    } else {
        null_mut()
    }
}

unsafe fn is_placeable(app: *mut AppData, page: *mut GtkWidget) -> bool {
    is_terminal(page) || !tab_of_page(app, page).is_null() || is_other(app, page)
}

unsafe fn snapshot_widget(app: *mut AppData, w: *mut GtkWidget, pages: &mut Vec<*mut gobject::GWeakRef>)
                          -> *mut TabTreeNode {
    if w.is_null() {
        return null_mut();
    }
    if is_notebook(w) {
        let nb: *mut GtkNotebook = w.cast();
        let node = tab_tree_notebook_new();
        let current = gtk::gtk_notebook_get_current_page(nb);
        for p in 0..nb_pages(nb) {
            let page = nb_page(nb, p);
            if !is_placeable(app, page) {
                continue;
            }
            let pos = tab_tree_notebook_add(node, pages.len() as c_uint);
            if p == current {
                (*node).current = pos as c_int;
            }
            pages.push(weak_ref_new(page));
        }
        if (*(*node).tabs).len == 0 {
            tab_tree_free(node);
            return null_mut();
        }
        return node;
    }
    if !is_paned(w) {
        return null_mut();
    }
    let first = snapshot_widget(app, gtk::gtk_paned_get_start_child(w.cast()), pages);
    let second = snapshot_widget(app, gtk::gtk_paned_get_end_child(w.cast()), pages);
    let vertical = gtk::gtk_orientable_get_orientation(w.cast()) == gtk::GTK_ORIENTATION_VERTICAL;
    tab_tree_split_new(vertical as Gboolean, paned_frac(w), first, second)
}

/// Exact arrangement of the editor tabs
///
/// # Safety
/// `app` the application's data.
#[no_mangle]
pub unsafe extern "C" fn editor_layout_snapshot(app: *mut AppData) -> *mut EditorSnapshot {
    let mut snap = Box::new(EditorSnapshot { pages: Vec::new(), panel_count: 0, panel: null_mut(),
                                             preview: Vec::new(), preview_current: null_mut(),
                                             focused: null_mut() });
    if !(*app).editor_box.is_null() {
        snap.panel = snapshot_widget(app, gtk::gtk_widget_get_first_child((*app).editor_box), &mut snap.pages);
    }
    snap.panel_count = snap.pages.len();
    if !(*app).notebook.is_null() {
        let nb: *mut GtkNotebook = (*app).notebook.cast();
        for p in 0..nb_pages(nb) {
            let page = nb_page(nb, p);
            snap.preview.push(snap.pages.len() as c_uint);
            snap.pages.push(weak_ref_new(page));
        }
        let current = gtk::gtk_notebook_get_current_page(nb);
        if current >= 0 {
            snap.preview_current = weak_ref_new(nb_page(nb, current));
        }
    }
    let focused = if !gl::g_list_find((*app).editors, (*app).last_focused_editor.cast()).is_null() {
        (*app).last_focused_editor
    } else {
        null_mut()
    };
    if !focused.is_null() && !(*focused).container.is_null() {
        snap.focused = weak_ref_new((*focused).container);
    }
    Box::into_raw(snap)
}

/// # Safety
/// `snap` NULL or a snapshot (freed).
#[no_mangle]
pub unsafe extern "C" fn editor_snapshot_free(snap: *mut EditorSnapshot) {
    if snap.is_null() {
        return;
    }
    let snap = Box::from_raw(snap);
    for &r in &snap.pages {
        weak_ref_free(r.cast());
    }
    tab_tree_free(snap.panel);
    weak_ref_free(snap.preview_current.cast());
    weak_ref_free(snap.focused.cast());
}

unsafe fn map_panel_leaves(node: *const TabTreeNode, snap: *const EditorSnapshot,
                           map: &mut HashMap<*mut GtkWidget, c_int>, next_pane: &mut c_int) {
    if node.is_null() {
        return;
    }
    if (*node).is_notebook != FALSE {
        let pane = *next_pane;
        *next_pane += 1;
        for &t in tabs_of(node) {
            let page = snap_page_get(snap, t);
            if !page.is_null() {
                map.insert(page, pane + 2);
                gobject::g_object_unref(page.cast());
            }
        }
        return;
    }
    map_panel_leaves((*node).first, snap, map, next_pane);
    map_panel_leaves((*node).second, snap, map, next_pane);
}

unsafe fn build_pane_map(snap: *const EditorSnapshot) -> HashMap<*mut GtkWidget, c_int> {
    let mut map = HashMap::new();
    if snap.is_null() {
        return map;
    }
    let mut next_pane = 0;
    map_panel_leaves((*snap).panel, snap, &mut map, &mut next_pane);
    for &i in &(*snap).preview {
        let page = snap_page_get(snap, i);
        if !page.is_null() {
            map.insert(page, 1);
            gobject::g_object_unref(page.cast());
        }
    }
    map
}

/// TRUE when every still-live page present in both snapshots is in the same pane
///
/// # Safety
/// `a` and `b` NULL or snapshots.
#[no_mangle]
pub unsafe extern "C" fn editor_snapshot_same_panes(a: *const EditorSnapshot, b: *const EditorSnapshot) -> Gboolean {
    if a == b {
        return TRUE;
    }
    if a.is_null() || b.is_null() {
        return FALSE;
    }
    let ma = build_pane_map(a);
    let mb = build_pane_map(b);
    let same = ma.iter().all(|(key, va)| match mb.get(key) {
        Some(vb) => vb == va,
        None => true,
    });
    same as Gboolean
}

/// Take a terminal out of its notebook into spare (closed without spare)
#[cfg(have_vte)]
unsafe fn set_aside(page: *mut GtkWidget, spare: *mut gl::GPtrArray) {
    let vte = terminal_detach_tab(page);
    if !vte.is_null() && !spare.is_null() {
        gl::g_ptr_array_add(spare, vte.cast());
    } else if !vte.is_null() {
        gobject::g_object_unref(vte.cast());
    }
}

#[cfg(not(have_vte))]
unsafe fn set_aside(_page: *mut GtkWidget, _spare: *mut gl::GPtrArray) {}

/// Put page (an editor tab or a terminal, in a notebook or in spare, or
/// another movable page of a notebook) into nb
unsafe fn place_page(app: *mut AppData, page: *mut GtkWidget, nb: *mut GtkNotebook, spare: *mut gl::GPtrArray) {
    if page.is_null() {
        return;
    }
    let tab = tab_of_page(app, page);
    if !tab.is_null() {
        if (*tab).nb != nb.cast() {
            editor_move_tab_to(app, tab, nb, -1, FALSE);
        }
        return;
    }
    if is_other(app, page) {
        editor_move_page_to(app, page, nb, -1);
        return;
    }
    #[cfg(have_vte)]
    {
        if !is_terminal(page) {
            return;
        }
        let from = notebook_of(page);
        let mut i: c_uint = 0;
        if !from.is_null() {
            if from != nb {
                terminal_move_tab(page, nb);
            }
        } else if !spare.is_null() && gl::g_ptr_array_find(spare, page.cast(), &mut i) != FALSE {
            let vte = gl::g_ptr_array_steal_index(spare, i) as *mut GtkWidget;
            terminal_attach_tab(vte, nb);
            gobject::g_object_unref(vte.cast());
        }
    }
    #[cfg(not(have_vte))]
    let _ = spare;
}

/// Give nb's pages the order of indices (positions in pages) and its current page
unsafe fn order_pages(nb: *mut GtkNotebook, snap: *const EditorSnapshot, indices: &[c_uint], current: *mut GtkWidget) {
    let mut pos = 0;
    for &i in indices {
        let page = snap_page_get(snap, i);
        if !page.is_null() {
            if gtk::gtk_notebook_page_num(nb, page) >= 0 {
                gtk::gtk_notebook_reorder_child(nb, page, pos);
                pos += 1;
            }
            gobject::g_object_unref(page.cast());
        }
    }
    let num = if !current.is_null() { gtk::gtk_notebook_page_num(nb, current) } else { -1 };
    if num >= 0 {
        gtk::gtk_notebook_set_current_page(nb, num);
    }
}

/// Put the tabs back as taken
///
/// # Safety
/// `app` NULL or the application's data, `snap` NULL or a snapshot, `spare`
/// NULL or an array of referenced terminals.
#[no_mangle]
pub unsafe extern "C" fn editor_layout_restore(app: *mut AppData, snap: *const EditorSnapshot,
                                               spare: *mut gl::GPtrArray) {
    if app.is_null() || snap.is_null() || (*app).editor_box.is_null() {
        return;
    }
    let s = &*snap;
    // Every page of the panel into its first notebook, the editor tabs and
    // terminals of the preview notebook back there
    let root = if !s.panel.is_null() { panel_root(app) } else { null_mut() };
    let mut i = 0;
    while i < s.panel_count && !root.is_null() {
        let mut page = snap_page_get(snap, i as c_uint);
        place_page(app, page, root, spare);
        clear(&mut page);
        i += 1;
    }
    for &idx in &s.preview {
        if (*app).notebook.is_null() {
            break;
        }
        let mut page = snap_page_get(snap, idx);
        if !page.is_null() && (!tab_of_page(app, page).is_null() || is_other(app, page) || is_terminal(page)) {
            place_page(app, page, (*app).notebook.cast(), spare);
        }
        clear(&mut page);
    }
    // What the panel holds besides: with spare (layout preview), extra
    // terminals go to spare; without spare (history), nothing closes, extra
    // pages move to the first notebook (or the preview notebook)
    for nb in all_notebooks(app) {
        let mut p = nb_pages(nb) - 1;
        while p >= 0 {
            let page = nb_page(nb, p);
            p -= 1;
            if nb == root || snap_has_page(s, page) {
                continue;
            }
            let to: *mut GtkWidget = if !root.is_null() { root.cast() } else { (*app).notebook };
            if is_terminal(page) {
                if !spare.is_null() {
                    set_aside(page, spare);
                } else if !to.is_null() {
                    place_page(app, page, to.cast(), null_mut());
                }
            } else if !tab_of_page(app, page).is_null() {
                editor_move_tab_to(app, tab_of_page(app, page), to.cast(), -1, FALSE);
            } else if is_other(app, page) {
                editor_move_page_to(app, page, to.cast(), -1);
            }
        }
    }
    if !root.is_null() && !spare.is_null() {
        let mut p = nb_pages(root) - 1;
        while p >= 0 {
            let page = nb_page(root, p);
            if is_terminal(page) && !snap_has_page(s, page) {
                set_aside(page, spare);
            }
            p -= 1;
        }
    }

    // The splits as they were, each page in its notebook and place
    if !root.is_null() && nb_pages(root) > 0 {
        editor_remove_empty_notebooks(app);
        let mut leaves = Vec::new();
        let mut nodes = Vec::new();
        build(app, s.panel, root, &mut leaves, &mut nodes);
        for (k, &nb) in leaves.iter().enumerate() {
            let node = nodes[k];
            let tabs = tabs_of(node);
            for &t in tabs {
                let mut page = snap_page_get(snap, t);
                place_page(app, page, nb, spare);
                clear(&mut page);
            }
            let mut current =
                if (*node).current >= 0 { snap_page_get(snap, tabs[(*node).current as usize]) } else { null_mut() };
            order_pages(nb, snap, tabs, current);
            clear(&mut current);
        }
    }
    editor_remove_empty_notebooks(app);
    if !(*app).notebook.is_null() {
        let mut prev_cur = if !s.preview_current.is_null() { weak_get(s.preview_current) } else { null_mut() };
        order_pages((*app).notebook.cast(), snap, &s.preview, prev_cur);
        clear(&mut prev_cur);
    }
    let mut focused_w = if !s.focused.is_null() { weak_get(s.focused) } else { null_mut() };
    let focused = if !focused_w.is_null() { tab_of_page(app, focused_w) } else { null_mut() };
    clear(&mut focused_w);
    if !focused.is_null() {
        (*app).last_focused_editor = focused;
    }
}
