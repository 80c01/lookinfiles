//! Editor notebooks (editor/editor.rs): the notebook tree of the
//! dedicated panel, moving, splitting and dropping editor tabs and movable
//! pages.

use crate::editor::editor::{editor_current_tab, on_editor_switch_page_changed};
use crate::core::app_events::{app_emit, app_layout_begin, app_layout_hold, APP_EVENT_CHROME_CHANGED,
                              APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::{AppData, EditorTab};
use crate::editor::editor_defs::{EditorMoveDirection, EDITOR_MOVE_LEFT, EDITOR_MOVE_RIGHT, EDITOR_MOVE_UP};
use crate::editor::editor_swap::editor_swap_preview_side;
use crate::git::git_tab::git_tab_page;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::gtk_glue::{get_data_ptr, set_data_full, set_data_ptr, to_c};
use crate::widgets::focus_route::{focus_route_attach_notebook, focus_route_hold_history};
use crate::widgets::minimap::{minimap_update_visibility, minimap_view_update_visibility};
use crate::widgets::pane_geometry::{pane_find_neighbor, PaneRect};
use crate::widgets::panels::wire_paned_controllers;
use crate::widgets::tab_drop::{tab_drop_attach, tab_drop_set_accept, tab_drop_set_swap};
use gtk4::ffi::{GtkNotebook, GtkWidget};
use gtk4::glib;
use gtk4::glib::translate::from_glib_full;
use gtk4::prelude::*;
use gtk4::{Notebook, Paned, Widget};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

// PaneZone (pane_geometry.rs)
use crate::widgets::pane_geometry::{PANE_ZONE_BOTTOM, PANE_ZONE_CENTER, PANE_ZONE_LEFT, PANE_ZONE_RIGHT,
                                    PANE_ZONE_TOP};

// PaneDirection (pane_geometry.rs)
use crate::widgets::pane_geometry::{PANE_DIR_DOWN, PANE_DIR_LEFT, PANE_DIR_RIGHT, PANE_DIR_UP};

const MOVABLE_PAGE_KEY: &CStr = c"editor-movable-page";
const PAGE_FILE_KEY: &CStr = c"editor-page-file";
const PAGE_LAYOUT_KEY: &CStr = c"editor-page-layout-key";

/// A hook run on each new editor notebook (editor.rs)
pub type EditorNotebookHook = Option<unsafe extern "C" fn(app: *mut AppData, nb: *mut GtkNotebook)>;

static NOTEBOOK_HOOK: std::sync::Mutex<EditorNotebookHook> = std::sync::Mutex::new(None);

// ---- Boundaries with the raw widgets of AppData, EditorTab and callers ----

/// The widget of a raw pointer, None for NULL. A plain reference: a
/// floating one (a new page a caller hands over) stays floating, where
/// from_glib_none() would sink it and drop it with the value
///
/// # Safety
/// `p` is NULL or a live widget.
pub(crate) unsafe fn wid(p: *mut GtkWidget) -> Option<Widget> {
    (!p.is_null()).then(|| from_glib_full(glib::gobject_ffi::g_object_ref(p.cast()) as *mut GtkWidget))
}

/// The notebook of a raw pointer, None for NULL or another widget
///
/// # Safety
/// `p` is NULL or a live widget.
pub(crate) unsafe fn nbk<T>(p: *mut T) -> Option<Notebook> {
    wid(p.cast()).and_then(|w| w.downcast().ok())
}

/// The raw pointer of a widget, for AppData, EditorTab and the callers
fn ptr<W: IsA<Widget>>(w: &W) -> *mut GtkWidget {
    w.upcast_ref::<Widget>().as_ptr()
}

fn nb_ptr(nb: &Notebook) -> *mut GtkNotebook {
    nb.as_ptr()
}

/// The editor tabs of the application
///
/// # Safety
/// `app` is the application.
unsafe fn editors(app: *mut AppData) -> Vec<*mut EditorTab> {
    let mut out = Vec::new();
    let mut l = (*app).editors;
    while !l.is_null() {
        out.push((*l).data as *mut EditorTab);
        l = (*l).next;
    }
    out
}

/// A page number of GTK (-1 for none) from an Option
fn num(n: Option<u32>) -> c_int {
    n.map_or(-1, |n| n as c_int)
}

/// A position for GTK (None appends) from an index (-1 appends)
fn pos(i: c_int) -> Option<u32> {
    (i >= 0).then_some(i as u32)
}

// ---- The notebook tree ----

fn collect_editor_notebooks_recursive(widget: &Widget, out: &mut Vec<Notebook>) {
    if let Some(nb) = widget.downcast_ref::<Notebook>() {
        out.push(nb.clone());
    } else if let Some(paned) = widget.downcast_ref::<Paned>() {
        if let Some(c) = paned.start_child() {
            collect_editor_notebooks_recursive(&c, out);
        }
        if let Some(c) = paned.end_child() {
            collect_editor_notebooks_recursive(&c, out);
        }
    } else if widget.is::<gtk4::Box>() {
        let mut child = widget.first_child();
        while let Some(c) = child {
            collect_editor_notebooks_recursive(&c, out);
            child = c.next_sibling();
        }
    }
}

/// Every notebook of the editor panel
///
/// # Safety
/// `app` is NULL or the application.
pub unsafe fn editor_notebooks(app: *mut AppData) -> Vec<Notebook> {
    let mut out = Vec::new();
    if let Some(b) = if app.is_null() { None } else { wid((*app).editor_box) } {
        collect_editor_notebooks_recursive(&b, &mut out);
    }
    out
}

/// # Safety
/// `app` is NULL or the application.
pub unsafe extern "C" fn editor_get_all_notebooks(app: *mut AppData) -> *mut glib::ffi::GPtrArray {
    let array = glib::ffi::g_ptr_array_new();
    for nb in editor_notebooks(app) {
        glib::ffi::g_ptr_array_add(array, nb_ptr(&nb).cast());
    }
    array
}

/// The first notebook of the editor panel
unsafe fn first_notebook(app: *mut AppData) -> Option<Notebook> {
    editor_notebooks(app).into_iter().next()
}

/// Editor tabs can be reordered and dragged to another notebook
pub fn page_set_draggable(nb: &Notebook, child: &Widget) {
    nb.set_tab_reorderable(child, true);
    nb.set_tab_detachable(child, true);
}

/// The page moves like an editor tab
pub fn page_set_movable(page: &Widget) {
    set_data_ptr(page, MOVABLE_PAGE_KEY, 1usize as *mut c_void);
}

/// # Safety
/// `page` a widget.
pub unsafe extern "C" fn editor_page_set_movable(page: *mut GtkWidget) {
    if let Some(page) = wid(page) {
        page_set_movable(&page);
    }
}

/// # Safety
/// `page` a widget, `path` NULL or a C string.
pub unsafe extern "C" fn editor_page_set_file(page: *mut GtkWidget, path: *const c_char) {
    if let Some(page) = wid(page) {
        set_data_full(&page, PAGE_FILE_KEY, glib::ffi::g_strdup(path).cast(), Some(glib::ffi::g_free));
    }
}

/// # Safety
/// `page` a widget, `key` NULL or a static C string.
pub unsafe extern "C" fn editor_page_set_layout_key(page: *mut GtkWidget, key: *const c_char) {
    if let Some(page) = wid(page) {
        set_data_ptr(&page, PAGE_LAYOUT_KEY, key as *mut c_void); // a static string
    }
}

/// # Safety
/// `page` NULL or a widget.
pub unsafe extern "C" fn editor_page_layout_key(page: *mut GtkWidget) -> *const c_char {
    wid(page).map_or(std::ptr::null(), |p| get_data_ptr(&p, PAGE_LAYOUT_KEY) as *const c_char)
}

/// # Safety
/// `page` NULL or a widget.
pub unsafe extern "C" fn editor_page_file(page: *mut GtkWidget) -> *const c_char {
    wid(page).map_or(std::ptr::null(), |p| get_data_ptr(&p, PAGE_FILE_KEY) as *const c_char)
}

/// The page moves like an editor tab: a terminal or a page marked movable
pub fn page_is_movable(page: &Widget) -> bool {
    // A terminal: VTE's or the built-in one, both "VteTerminal" (none before the type exists)
    #[cfg(have_vte)]
    if glib::Type::from_name("VteTerminal").is_some_and(|t| page.type_().is_a(t)) {
        return true;
    }
    !get_data_ptr(page, MOVABLE_PAGE_KEY).is_null()
}

/// # Safety
/// `page` NULL or a widget.
pub unsafe extern "C" fn editor_page_is_movable(page: *mut GtkWidget) -> Gboolean {
    wid(page).is_some_and(|p| page_is_movable(&p)) as Gboolean
}

/// Editor notebooks take the tabs of their group, terminal and Canvas tabs
unsafe extern "C" fn editor_accepts_tab(target: *mut GtkNotebook, source: *mut GtkNotebook, child: *mut GtkWidget,
                                        _data: *mut c_void) -> Gboolean {
    let (Some(target), Some(source)) = (nbk(target), nbk(source)) else { return FALSE };
    if target.group_name() == source.group_name() {
        return TRUE;
    }
    editor_page_is_movable(child)
}

/// Shift+drop: the dragged editor tab and the one shown in target exchange
/// notebooks, each taking the other's position
unsafe extern "C" fn editor_swap_tabs(target: *mut GtkNotebook, child: *mut GtkWidget, do_it: Gboolean,
                                      data: *mut c_void) -> Gboolean {
    let app: *mut AppData = data.cast();
    let (Some(target), Some(child)) = (nbk(target), wid(child)) else { return FALSE };
    let a = editor_tab_of_page(app, &child);
    let other = target.current_page().and_then(|cur| target.nth_page(Some(cur)));
    let b = other.map_or(null_mut(), |o| editor_tab_of_page(app, &o));
    if a.is_null() || b.is_null() || a == b {
        return FALSE;
    }
    let Some(source) = tab_notebook(app, a) else { return FALSE };
    if source == target {
        return FALSE;
    }
    if do_it == FALSE {
        return TRUE;
    }

    let pos_a = wid((*a).container).map_or(-1, |c| num(source.page_num(&c)));
    let pos_b = wid((*b).container).map_or(-1, |c| num(target.page_num(&c)));
    move_tab_to(app, a, &target, pos_b, false);
    move_tab_to(app, b, &source, pos_a, false);
    (*app).last_focused_editor = a;
    if let Some(v) = wid((*a).view) {
        v.grab_focus();
    }
    TRUE
}

/// # Safety
/// `app` NULL or the application, `nb` NULL or a notebook.
pub unsafe extern "C" fn editor_notebook_enable_tab_drop(app: *mut AppData, nb: *mut GtkWidget) {
    if app.is_null() || nb.is_null() {
        return;
    }
    // The preview notebook only takes tabs; editor notebooks also split
    tab_drop_attach(nb.cast(), (nb != (*app).notebook) as Gboolean, Some(on_tab_dropped), Some(on_tab_drag_done),
                    app.cast());
    tab_drop_set_accept(nb.cast(), Some(editor_accepts_tab));
    tab_drop_set_swap(nb.cast(), Some(editor_swap_tabs));
}

/// # Safety
/// `hook` NULL or a function.
pub unsafe extern "C" fn editor_set_notebook_hook(hook: EditorNotebookHook) {
    *NOTEBOOK_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = hook;
}

/// A new editor notebook (not placed yet)
///
/// # Safety
/// `app` the application.
pub unsafe fn notebook_new(app: *mut AppData) -> Notebook {
    let nb = Notebook::new();
    nb.set_widget_name("editor-notebook");
    nb.set_hexpand(true);
    nb.set_vexpand(true);
    nb.set_scrollable(true);
    nb.set_group_name(Some("editor-tabs"));
    focus_route_attach_notebook(app, ptr(&nb));

    // SAFETY (the closures): the application outlives its widgets
    nb.connect_switch_page(move |nb, page, num| unsafe {
        on_editor_switch_page_changed(nb_ptr(nb), ptr(page), num, app.cast());
    });
    nb.connect_page_reordered(move |nb, _, _| unsafe { sync_editors_order_from_notebook(app, nb) });
    editor_notebook_enable_tab_drop(app, ptr(&nb));
    let hook = *NOTEBOOK_HOOK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(hook) = hook {
        hook(app, nb_ptr(&nb));
    }
    nb
}

/// # Safety
/// `app` the application.
pub unsafe extern "C" fn editor_notebook_new(app: *mut AppData) -> *mut GtkWidget {
    to_c(notebook_new(app))
}

/// The notebook new editor tabs go to
///
/// # Safety
/// `app` NULL or the application.
pub unsafe fn target_notebook(app: *mut AppData) -> Option<Notebook> {
    if app.is_null() {
        return None;
    }
    let last = (*app).last_focused_editor;
    if !last.is_null() && !(*last).nb.is_null() {
        if editors(app).contains(&last) {
            return nbk((*last).nb);
        }
        (*app).last_focused_editor = null_mut();
    }
    if wid((*app).editor_box).is_some_and(|b| b.get_visible()) {
        if !(*app).editor_notebook.is_null() {
            return nbk((*app).editor_notebook);
        }
        if let Some(first) = first_notebook(app) {
            return Some(first);
        }
    }
    nbk((*app).notebook)
}

/// The notebook of tab, else the one new tabs go to
///
/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs.
pub unsafe fn tab_notebook(app: *mut AppData, tab: *mut EditorTab) -> Option<Notebook> {
    if !tab.is_null() && !(*tab).nb.is_null() {
        return nbk((*tab).nb);
    }
    target_notebook(app)
}

/// Remove an empty editor notebook and the split that held it
///
/// # Safety
/// `app` NULL or the application.
pub unsafe fn cleanup_notebook(app: *mut AppData, nb: &Widget) {
    if app.is_null() || ptr(nb) == (*app).notebook {
        return;
    }
    let Some(parent) = nb.parent() else { return };

    // A GtkPaned losing the child it last focused warns when the window focus
    // is elsewhere (e.g. after a tab drag, which focuses the source notebook):
    // clear the focus while the splits are rebuilt, then restore it
    let root = nb.root();
    let focus = root.as_ref().and_then(|r| r.focus());
    if let Some(r) = &root {
        if focus.is_some() {
            r.set_focus(None::<&Widget>);
        }
    }
    editor_cleanup_notebook_tree(app, nb, &parent);
    if let (Some(r), Some(f)) = (&root, &focus) {
        if f.root().as_ref() == Some(r) {
            r.set_focus(Some(f));
        }
    }
}

unsafe fn editor_cleanup_notebook_tree(app: *mut AppData, nb: &Widget, parent: &Widget) {
    if let Some(b) = parent.downcast_ref::<gtk4::Box>() {
        b.remove(nb);
        if (*app).editor_notebook == ptr(nb) {
            (*app).editor_notebook = null_mut();
        }
    } else if let Some(paned) = parent.downcast_ref::<Paned>() {
        let sibling = if paned.start_child().as_ref() == Some(nb) { paned.end_child() } else { paned.start_child() };
        let grandparent = parent.parent();

        paned.set_start_child(None::<&Widget>);
        paned.set_end_child(None::<&Widget>);

        if let Some(gb) = grandparent.as_ref().and_then(|g| g.downcast_ref::<gtk4::Box>()) {
            gb.remove(parent);
            if let Some(s) = &sibling {
                gb.append(s);
            }
        } else if let Some(gp) = grandparent.as_ref().and_then(|g| g.downcast_ref::<Paned>()) {
            if gp.start_child().as_ref() == Some(parent) {
                gp.set_start_child(sibling.as_ref());
            } else {
                gp.set_end_child(sibling.as_ref());
            }
        }

        if (*app).editor_notebook == ptr(nb) {
            (*app).editor_notebook = first_notebook(app).map_or(null_mut(), |n| ptr(&n));
        }
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_update_panel_visibilities(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let mut dedicated_count: u32 = 0;
    for t in editors(app) {
        if !t.is_null() && !(*t).nb.is_null() && (*t).nb != (*app).notebook {
            dedicated_count += 1;
        }
    }
    // Other tabs (terminals) keep the panel too
    if dedicated_count == 0 {
        for nb in editor_notebooks(app) {
            dedicated_count += nb.n_pages();
            if dedicated_count > 0 {
                break;
            }
        }
    }
    let dedicated = dedicated_count > 0;
    let ws_valid = |app: *mut AppData| (*app).current_ws >= 0 && (*app).current_ws < (*app).num_workspaces;
    (*app).editor_dedicated = dedicated as Gboolean;
    if ws_valid(app) {
        (&mut (*app).workspaces)[(*app).current_ws as usize].editor_dedicated = dedicated as Gboolean;
    }
    if let Some(b) = wid((*app).editor_box) {
        b.set_visible(dedicated);
    }
    let shown = |p: *mut GtkWidget| wid(p).is_some_and(|w| w.get_visible());
    // The dedicated panel was the only one shown (explorer hidden while
    // editing): bring the explorer back rather than leave an empty window
    if !dedicated
       && (*app).switching_ws == FALSE
       && !(*app).left_vbox.is_null()
       && !shown((*app).left_vbox)
       && !shown((*app).viewer_box)
       && !shown((*app).term_scroll)
    {
        app_layout_hold(app);
        if let Some(l) = wid((*app).left_vbox) {
            l.set_visible(true);
        }
        if ws_valid(app) {
            (&mut (*app).workspaces)[(*app).current_ws as usize].files_vis = TRUE;
        }
        if let Some(t) = wid((*app).tree_view) {
            t.grab_focus();
        }
    }
    if let Some(p) = wid((*app).editor_paned) {
        p.set_visible(shown((*app).viewer_box) || dedicated);
    }
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    app_emit(app, APP_EVENT_LAYOUT_REBUILT);
}

unsafe fn sync_editors_order_from_notebook(app: *mut AppData, nb: &Notebook) {
    if app.is_null() || (*app).editors.is_null() {
        return;
    }
    let tabs = editors(app);
    for p in 0..nb.n_pages() {
        let Some(child) = nb.nth_page(Some(p)) else { continue };
        if let Some(&tab) = tabs.iter().find(|&&t| !t.is_null() && (*t).container == ptr(&child)) {
            (*tab).nb = ptr(nb);
        }
    }
}

/// # Safety
/// `notebook` a notebook, `data` the application.
pub unsafe extern "C" fn on_notebook_page_reordered(notebook: *mut GtkNotebook, _child: *mut GtkWidget,
                                                    _page_num: c_uint, data: *mut c_void) {
    if let Some(nb) = nbk(notebook) {
        sync_editors_order_from_notebook(data.cast(), &nb);
    }
}

/// The current page of nb was removed: off the Git tab of the preview
///
/// # Safety
/// `app` the application.
pub unsafe fn after_current_removed(app: *mut AppData, nb: &Notebook, was_current: bool) {
    let Some(git_page) = wid(git_tab_page(app)) else { return };
    if was_current && ptr(nb) == (*app).notebook && nb.current_page().is_some() && nb.current_page() == nb.page_num(&git_page) {
        nb.set_current_page(Some(0));
    }
}

/// Take child out of nb (detached when it can be)
fn take_page(nb: &Notebook, child: &Widget, page: Option<u32>) {
    if nb.tab_is_detachable(child) {
        nb.detach_tab(child);
    } else {
        nb.remove_page(page);
    }
}


/// Move tab into new_nb at target_pos (-1: append). During a tab drag GTK
/// still uses the notebook left, so editor_cleanup_after_drop() removes it
/// later (cleanup false)
///
/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs.
pub unsafe fn move_tab_to(app: *mut AppData, tab: *mut EditorTab, new_nb: &Notebook, target_pos: c_int, cleanup: bool) {
    if app.is_null() || tab.is_null() {
        return;
    }
    let Some(mut old_nb) = tab_notebook(app, tab) else { return };
    if &old_nb == new_nb {
        return;
    }
    let (Some(container), label) = (wid((*tab).container), wid((*tab).tab_label)) else { return };

    let mut old_page = old_nb.page_num(&container);
    if old_page.is_none() && nb_ptr(&old_nb).cast() != (*app).notebook {
        if let Some(preview) = nbk((*app).notebook) {
            old_page = preview.page_num(&container);
            old_nb = preview;
        }
    }
    if old_page.is_none() {
        return;
    }

    // The focus may pass through the old notebook's next page meanwhile
    focus_route_hold_history(app, TRUE);
    let was_current = old_nb.current_page() == old_page;
    take_page(&old_nb, &container, old_page);
    after_current_removed(app, &old_nb, was_current);

    let new_page = new_nb.insert_page(&container, label.as_ref(), pos(target_pos));
    page_set_draggable(new_nb, &container);
    new_nb.set_current_page(Some(new_page));

    (*tab).nb = ptr(new_nb);
    (*app).last_focused_editor = tab;

    if cleanup && ptr(&old_nb) != (*app).notebook && old_nb.n_pages() == 0 {
        cleanup_notebook(app, old_nb.upcast_ref());
    }

    editor_update_panel_visibilities(app);
    focus_route_hold_history(app, FALSE);
    if let Some(v) = wid((*tab).view) {
        v.grab_focus();
    }
    minimap_view_update_visibility((*tab).minimap);
    minimap_update_visibility(app);
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs, `new_nb`
/// NULL or a notebook.
pub unsafe extern "C" fn editor_move_tab_to(app: *mut AppData, tab: *mut EditorTab, new_nb: *mut GtkNotebook,
                                            target_pos: c_int, cleanup: Gboolean) {
    if let Some(nb) = nbk(new_nb) {
        move_tab_to(app, tab, &nb, target_pos, cleanup != FALSE);
    }
}

/// The editor panel's notebook of a dedicated tab: the remembered one, the
/// first one, or a new one
unsafe fn dedicated_notebook(app: *mut AppData) -> Notebook {
    if let Some(nb) = nbk((*app).editor_notebook) {
        return nb;
    }
    if let Some(nb) = first_notebook(app) {
        return nb;
    }
    let nb = notebook_new(app);
    if let Some(b) = wid((*app).editor_box).and_then(|b| b.downcast::<gtk4::Box>().ok()) {
        b.append(&nb);
    }
    (*app).editor_notebook = ptr(&nb);
    nb
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs.
pub unsafe extern "C" fn editor_move_tab_dedicated(app: *mut AppData, tab: *mut EditorTab) {
    if app.is_null() {
        return;
    }
    let tab = if tab.is_null() { editor_current_tab(app) } else { tab };
    if tab.is_null() {
        return;
    }
    let Some(cur_nb) = tab_notebook(app, tab) else { return };

    if ptr(&cur_nb) == (*app).notebook {
        let target_nb = dedicated_notebook(app);
        move_tab_to(app, tab, &target_nb, -1, true);
        cur_nb.set_current_page(Some(0));
    } else if let Some(preview) = nbk((*app).notebook) {
        move_tab_to(app, tab, &preview, -1, true);
    }
}

/// Split editor notebook nb: a new empty notebook takes the `side` half of
/// its place (PANE_ZONE_LEFT/RIGHT/TOP/BOTTOM). Returns it, or None.
///
/// # Safety
/// `app` the application.
pub unsafe fn split_notebook(app: *mut AppData, nb: &Notebook, side: c_int) -> Option<Notebook> {
    let parent = nb.parent()?;

    let orient = if side == PANE_ZONE_RIGHT || side == PANE_ZONE_LEFT {
        gtk4::Orientation::Horizontal
    } else {
        gtk4::Orientation::Vertical
    };
    let new_paned = Paned::new(orient);
    new_paned.set_hexpand(true);
    new_paned.set_vexpand(true);
    wire_paned_controllers(ptr(&new_paned), app);

    let new_nb = notebook_new(app);
    let cur_w: &Widget = nb.upcast_ref();

    if let Some(b) = parent.downcast_ref::<gtk4::Box>() {
        b.remove(cur_w);
        b.append(&new_paned);
    } else if let Some(p) = parent.downcast_ref::<Paned>() {
        if p.start_child().as_ref() == Some(cur_w) {
            p.set_start_child(Some(&new_paned));
        } else {
            p.set_end_child(Some(&new_paned));
        }
    }

    let new_w: &Widget = new_nb.upcast_ref();
    let (start, end) = if side == PANE_ZONE_RIGHT || side == PANE_ZONE_BOTTOM { (cur_w, new_w) } else { (new_w, cur_w) };
    new_paned.set_start_child(Some(start));
    new_paned.set_resize_start_child(true);
    new_paned.set_shrink_start_child(true);
    new_paned.set_end_child(Some(end));
    new_paned.set_resize_end_child(true);
    new_paned.set_shrink_end_child(true);

    Some(new_nb)
}

/// # Safety
/// `app` the application, `nb` a notebook.
pub unsafe extern "C" fn editor_notebook_split(app: *mut AppData, nb: *mut GtkNotebook, vertical: Gboolean)
                                               -> *mut GtkWidget {
    let side = if vertical != FALSE { PANE_ZONE_BOTTOM } else { PANE_ZONE_RIGHT };
    nbk(nb).and_then(|nb| split_notebook(app, &nb, side)).map_or(null_mut(), |n| ptr(&n))
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_remove_empty_notebooks(app: *mut AppData) {
    for nb in editor_notebooks(app) {
        if nb.n_pages() == 0 {
            cleanup_notebook(app, nb.upcast_ref());
        }
    }
    editor_update_panel_visibilities(app);
}

/// The split side for a move: right, top or bottom (left goes down)
fn side_of(dir: EditorMoveDirection) -> c_int {
    if dir == EDITOR_MOVE_RIGHT {
        PANE_ZONE_RIGHT
    } else if dir == EDITOR_MOVE_UP {
        PANE_ZONE_TOP
    } else {
        PANE_ZONE_BOTTOM
    }
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs.
pub unsafe extern "C" fn editor_move_tab_direction(app: *mut AppData, tab: *mut EditorTab, dir: EditorMoveDirection) {
    if app.is_null() {
        return;
    }
    let tab = if tab.is_null() { editor_current_tab(app) } else { tab };
    if tab.is_null() {
        return;
    }
    let Some(cur_nb) = tab_notebook(app, tab) else { return };

    // The preview is left of the editor panel, or right of it when swapped
    let to_preview = editor_swap_preview_side(app);
    if ptr(&cur_nb) == (*app).notebook {
        if dir == to_preview {
            return;
        }
        editor_move_tab_dedicated(app, tab);
        return;
    }

    if let Some(best_target) = neighbor_notebook(app, &cur_nb, dir) {
        move_tab_to(app, tab, &best_target, -1, true);
        return;
    }

    if dir == to_preview {
        editor_move_tab_dedicated(app, tab);
        return;
    }

    if cur_nb.n_pages() <= 1 {
        return;
    }

    if let Some(new_nb) = split_notebook(app, &cur_nb, side_of(dir)) {
        move_tab_to(app, tab, &new_nb, -1, true);
    }
}

fn bounds(w: &Widget, target: &Widget) -> Option<PaneRect> {
    let b = w.compute_bounds(target)?;
    Some(PaneRect { x: b.x() as f64, y: b.y() as f64, width: b.width() as f64, height: b.height() as f64 })
}

/// The editor notebook next to cur_nb in direction dir
///
/// # Safety
/// `app` the application.
pub unsafe fn neighbor_notebook(app: *mut AppData, cur_nb: &Notebook, dir: EditorMoveDirection) -> Option<Notebook> {
    let editor_box = wid((*app).editor_box)?;
    let cur = bounds(cur_nb.upcast_ref(), &editor_box)?;
    let mut rects: Vec<PaneRect> = Vec::new();
    let mut widgets: Vec<Notebook> = Vec::new();
    for candidate in editor_notebooks(app) {
        if &candidate == cur_nb {
            continue;
        }
        let Some(b) = bounds(candidate.upcast_ref(), &editor_box) else { continue };
        rects.push(b);
        widgets.push(candidate);
    }
    let pdir = if dir == EDITOR_MOVE_RIGHT {
        PANE_DIR_RIGHT
    } else if dir == EDITOR_MOVE_LEFT {
        PANE_DIR_LEFT
    } else if dir == EDITOR_MOVE_UP {
        PANE_DIR_UP
    } else {
        PANE_DIR_DOWN
    };
    let idx = pane_find_neighbor(&cur, &rects, pdir);
    (idx >= 0).then(|| widgets[idx as usize].clone())
}

unsafe fn editor_tab_of_page(app: *mut AppData, child: &Widget) -> *mut EditorTab {
    editors(app).into_iter().find(|&t| !t.is_null() && (*t).container == ptr(child)).unwrap_or(null_mut())
}

/// The notebook holding child as a page
pub fn notebook_of_page(child: &Widget) -> Option<Notebook> {
    let nb = child.parent()?.ancestor(Notebook::static_type())?.downcast::<Notebook>().ok()?;
    nb.page_num(child).is_some().then_some(nb)
}

/// source, an editor notebook, lost its last tab to a drop: remove it once
/// the drop is over, not when the tab drag ends (GTK may report that late
/// or not at all)
unsafe fn editor_cleanup_after_drop(app: *mut AppData, source: &Notebook) {
    let Some(editor_box) = wid((*app).editor_box) else { return };
    if ptr(source) == (*app).notebook || !source.is_ancestor(&editor_box) || source.n_pages() > 0 {
        return;
    }
    let source = source.clone();
    glib::idle_add_local_once(move || {
        // SAFETY: the application outlives its main loop
        unsafe {
            if let Some(editor_box) = wid((*app).editor_box) {
                if source.is_ancestor(&editor_box) && source.n_pages() == 0 {
                    cleanup_notebook(app, source.upcast_ref());
                    editor_update_panel_visibilities(app);
                }
            }
        }
    });
}

/// Move child, a page that is not an editor tab (a terminal, a canvas),
/// into to at index (-1: append), with its tab label
unsafe fn editor_move_page(app: *mut AppData, from: &Notebook, to: &Notebook, child: &Widget, index: c_int) {
    let label = from.tab_label(child);
    focus_route_hold_history(app, TRUE);
    let page = from.page_num(child);
    let was_current = from.current_page() == page;
    take_page(from, child, page);
    after_current_removed(app, from, was_current);
    let page = to.insert_page(child, label.as_ref(), pos(index));
    page_set_draggable(to, child);
    to.set_current_page(Some(page));
    focus_route_hold_history(app, FALSE);
}

/// A tab other than an editor tab (a terminal, a canvas) dropped on target
unsafe fn editor_page_dropped(app: *mut AppData, target: &Notebook, child: &Widget, zone: c_int, index: c_int) {
    let Some(source) = notebook_of_page(child) else { return };
    if zone == PANE_ZONE_CENTER {
        if &source == target {
            target.reorder_child(child, pos(index));
            target.set_current_page(target.page_num(child));
        } else {
            editor_move_page(app, &source, target, child, index);
        }
    } else {
        if &source == target && target.n_pages() <= 1 {
            return;
        }
        let Some(new_nb) = split_notebook(app, target, zone) else { return };
        editor_move_page(app, &source, &new_nb, child, -1);
    }
    editor_cleanup_after_drop(app, &source);
    editor_update_panel_visibilities(app);
    child.grab_focus();
    minimap_update_visibility(app);
}

/// Move child, a page that is not an editor tab, into to at index (-1:
/// append)
///
/// # Safety
/// `app` NULL or the application.
pub unsafe fn move_page_to(app: *mut AppData, child: &Widget, to: &Notebook, index: c_int) {
    if app.is_null() {
        return;
    }
    let Some(from) = notebook_of_page(child) else { return };
    if &from == to {
        return;
    }
    editor_move_page(app, &from, to, child, index);
}

/// # Safety
/// `app` NULL or the application, `child` NULL or a widget, `to` NULL or a
/// notebook.
pub unsafe extern "C" fn editor_move_page_to(app: *mut AppData, child: *mut GtkWidget, to: *mut GtkNotebook,
                                             index: c_int) {
    if let (Some(child), Some(to)) = (wid(child), nbk(to)) {
        move_page_to(app, &child, &to, index);
    }
}

/// The notebook of the editor panel new pages go to: the one of the editor
/// tab used last, else the first one (made when there is none)
unsafe fn editor_panel_notebook(app: *mut AppData) -> Notebook {
    let last = (*app).last_focused_editor;
    if !last.is_null() && editors(app).contains(&last) && !(*last).nb.is_null() && (*last).nb != (*app).notebook {
        if let Some(nb) = nbk((*last).nb) {
            return nb;
        }
    }
    let nb = dedicated_notebook(app);
    (*app).editor_notebook = ptr(&nb);
    nb
}

/// Append child to nb as its current, movable page
unsafe fn add_movable_page(app: *mut AppData, nb: &Notebook, child: &Widget, label: Option<&Widget>) {
    page_set_movable(child);
    let page = nb.append_page(child, label);
    page_set_draggable(nb, child);
    nb.set_current_page(Some(page));
    editor_update_panel_visibilities(app);
    minimap_update_visibility(app);
}

/// Add child, a movable page, to nb
///
/// # Safety
/// `app` NULL or the application.
pub unsafe fn add_page_to(app: *mut AppData, nb: &Notebook, child: &Widget, label: Option<&Widget>) {
    if app.is_null() {
        return;
    }
    if ptr(nb) != (*app).notebook {
        app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    }
    add_movable_page(app, nb, child, label);
}

/// # Safety
/// `app` NULL or the application, `nb` NULL or a notebook, `child` NULL or
/// a widget, `label` NULL or a widget.
pub unsafe extern "C" fn editor_add_page_to(app: *mut AppData, nb: *mut GtkNotebook, child: *mut GtkWidget,
                                            label: *mut GtkWidget) {
    if let (Some(nb), Some(child)) = (nbk(nb), wid(child)) {
        add_page_to(app, &nb, &child, wid(label).as_ref());
    }
}

/// Add child, a movable page, to the editor panel
///
/// # Safety
/// `app` NULL or the application.
pub unsafe fn add_page(app: *mut AppData, child: &Widget, label: Option<&Widget>) {
    if app.is_null() || (*app).editor_box.is_null() {
        return;
    }
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    add_movable_page(app, &editor_panel_notebook(app), child, label);
}

/// # Safety
/// `app` NULL or the application, `child` NULL or a widget, `label` NULL
/// or a widget.
pub unsafe extern "C" fn editor_add_page(app: *mut AppData, child: *mut GtkWidget, label: *mut GtkWidget) {
    if let Some(child) = wid(child) {
        add_page(app, &child, wid(label).as_ref());
    }
}

/// Add child, a movable page, where a file would open
///
/// # Safety
/// `app` NULL or the application.
pub unsafe fn add_page_like_file(app: *mut AppData, child: &Widget, label: Option<&Widget>) {
    if app.is_null() || (*app).editor_box.is_null() {
        return;
    }
    let nb = target_notebook(app);
    let Some(nb) = nb.filter(|nb| ptr(nb) == (*app).notebook) else {
        add_page(app, child, label);
        return;
    };
    add_movable_page(app, &nb, child, label);
    if let Some(v) = wid((*app).viewer_box).filter(|v| !v.get_visible()) {
        app_layout_begin(app);
        v.set_visible(true);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
}

/// # Safety
/// `app` NULL or the application, `child` NULL or a widget, `label` NULL
/// or a widget.
pub unsafe extern "C" fn editor_add_page_like_file(app: *mut AppData, child: *mut GtkWidget, label: *mut GtkWidget) {
    if let Some(child) = wid(child) {
        add_page_like_file(app, &child, wid(label).as_ref());
    }
}

/// Add to pages the movable pages of nb that are not editor tabs
unsafe fn collect_other_pages(app: *mut AppData, nb: &Notebook, pages: &mut Vec<Widget>) {
    for i in 0..nb.n_pages() {
        let Some(child) = nb.nth_page(Some(i)) else { continue };
        if page_is_movable(&child) && editor_tab_of_page(app, &child).is_null() {
            pages.push(child);
        }
    }
}

/// The movable pages that are not editor tabs, in the preview notebook
/// (preview true) or in the editor panel
unsafe fn other_pages(app: *mut AppData, preview: bool) -> Vec<Widget> {
    let mut pages = Vec::new();
    if preview {
        if let Some(nb) = nbk((*app).notebook) {
            collect_other_pages(app, &nb, &mut pages);
        }
        return pages;
    }
    for nb in editor_notebooks(app) {
        collect_other_pages(app, &nb, &mut pages);
    }
    pages
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_move_other_pages(app: *mut AppData, dedicated: Gboolean) {
    if app.is_null() || (*app).editor_box.is_null() {
        return;
    }
    let Some(preview) = nbk((*app).notebook) else { return };
    let pages = other_pages(app, dedicated != FALSE);
    for child in &pages {
        let Some(from) = notebook_of_page(child) else { continue };
        let to = if dedicated != FALSE { editor_panel_notebook(app) } else { preview.clone() };
        editor_move_page(app, &from, &to, child, -1);
        if dedicated == FALSE && from.n_pages() == 0 {
            cleanup_notebook(app, from.upcast_ref());
        }
    }
    if dedicated != FALSE && !pages.is_empty() {
        preview.set_current_page(Some(0));
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_has_dockable_tabs(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return FALSE;
    }
    if !(*app).editors.is_null() {
        return TRUE;
    }
    (!other_pages(app, true).is_empty() || !other_pages(app, false).is_empty()) as Gboolean
}

/// Move child, a page that is not an editor tab, in direction dir; false
/// when it does not move that way
///
/// # Safety
/// `app` NULL or the application.
pub unsafe fn move_page_direction(app: *mut AppData, child: &Widget, dir: EditorMoveDirection) -> bool {
    if app.is_null() {
        return false;
    }
    let Some(cur_nb) = notebook_of_page(child) else { return false };
    if !page_is_movable(child) || !editor_tab_of_page(app, child).is_null() {
        return false;
    }
    let in_preview = ptr(&cur_nb) == (*app).notebook;
    if !in_preview && !wid((*app).editor_box).is_some_and(|b| cur_nb.is_ancestor(&b)) {
        return false; // a terminal of the terminal panel
    }
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    let to_preview = editor_swap_preview_side(app);
    if in_preview {
        // As for an editor tab: to the editor panel, except towards the preview's side
        if dir != to_preview {
            editor_move_page(app, &cur_nb, &editor_panel_notebook(app), child, -1);
            cur_nb.set_current_page(Some(0));
        }
    } else {
        if let Some(target) = neighbor_notebook(app, &cur_nb, dir) {
            editor_move_page(app, &cur_nb, &target, child, -1);
        } else if let Some(preview) = nbk((*app).notebook).filter(|_| dir == to_preview) {
            editor_move_page(app, &cur_nb, &preview, child, -1);
        } else if dir != to_preview && cur_nb.n_pages() > 1 {
            if let Some(new_nb) = split_notebook(app, &cur_nb, side_of(dir)) {
                editor_move_page(app, &cur_nb, &new_nb, child, -1);
            }
        }
        if cur_nb.n_pages() == 0 {
            cleanup_notebook(app, cur_nb.upcast_ref());
        }
    }
    editor_update_panel_visibilities(app);
    minimap_update_visibility(app);
    child.grab_focus();
    true
}

/// # Safety
/// `app` NULL or the application, `child` NULL or a widget.
pub unsafe extern "C" fn editor_move_page_direction(app: *mut AppData, child: *mut GtkWidget, dir: EditorMoveDirection)
                                                    -> Gboolean {
    wid(child).is_some_and(|c| move_page_direction(app, &c, dir)) as Gboolean
}

/// Take child, a page, out of its notebook
///
/// # Safety
/// `app` NULL or the application.
pub unsafe fn remove_page(app: *mut AppData, child: &Widget) {
    if app.is_null() {
        return;
    }
    let Some(nb) = notebook_of_page(child) else { return };
    let page = nb.page_num(child);
    let was_current = nb.current_page() == page;
    take_page(&nb, child, page);
    after_current_removed(app, &nb, was_current);
    if ptr(&nb) != (*app).notebook && nb.n_pages() == 0 {
        cleanup_notebook(app, nb.upcast_ref());
    }
    editor_update_panel_visibilities(app);
    minimap_update_visibility(app);
}

/// # Safety
/// `app` NULL or the application, `child` NULL or a widget.
pub unsafe extern "C" fn editor_remove_page(app: *mut AppData, child: *mut GtkWidget) {
    if let Some(child) = wid(child) {
        remove_page(app, &child);
    }
}

/// A tab dragged with the mouse was dropped on target (see tab_drop.rs)
unsafe extern "C" fn on_tab_dropped(target: *mut GtkNotebook, child: *mut GtkWidget, zone: c_int, index: c_int,
                                    data: *mut c_void) {
    let app: *mut AppData = data.cast();
    let (Some(target), Some(child)) = (nbk(target), wid(child)) else { return };
    let tab = editor_tab_of_page(app, &child);
    if tab.is_null() {
        // Terminal and Canvas tabs move like editor tabs; other pages stay
        if page_is_movable(&child) {
            editor_page_dropped(app, &target, &child, zone, index);
        }
        return;
    }
    let Some(source) = tab_notebook(app, tab) else { return };

    if zone == PANE_ZONE_CENTER {
        if source == target {
            target.reorder_child(&child, pos(index));
            target.set_current_page(target.page_num(&child));
            return;
        }
        move_tab_to(app, tab, &target, index, false);
        editor_cleanup_after_drop(app, &source);
        return;
    }
    if source == target && target.n_pages() <= 1 {
        return;
    }
    let Some(new_nb) = split_notebook(app, &target, zone) else { return };
    move_tab_to(app, tab, &new_nb, -1, false);
    editor_cleanup_after_drop(app, &source);
}

/// The drag of a tab out of source has ended: remove source if left empty
unsafe extern "C" fn on_tab_drag_done(source: *mut GtkNotebook, data: *mut c_void) {
    if let Some(source) = nbk(source) {
        editor_cleanup_after_drop(data.cast(), &source);
    }
}
