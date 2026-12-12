//! Editor notebooks (src/editor/editor.h): the notebook tree of the
//! dedicated panel, moving, splitting and dropping editor tabs and movable
//! pages.

use crate::capi::editor::editor_current_tab;
use crate::core::app_events::{app_emit, app_layout_begin, app_layout_hold, APP_EVENT_CHROME_CHANGED,
                              APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::{AppData, EditorTab};
use crate::editor::editor_defs::{EditorMoveDirection, EDITOR_MOVE_LEFT, EDITOR_MOVE_RIGHT, EDITOR_MOVE_UP};
use crate::editor::editor_swap::editor_swap_preview_side;
use crate::git::git_tab::git_tab_page;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::widgets::focus_route::{focus_route_attach_notebook, focus_route_hold_history};
use crate::widgets::minimap::{minimap_update_visibility, minimap_view_update_visibility};
use crate::widgets::pane_geometry::{pane_find_neighbor, PaneRect};
use crate::widgets::panels::wire_paned_controllers;
use crate::widgets::tab_drop::{tab_drop_attach, tab_drop_set_accept, tab_drop_set_swap};
use gtk4::ffi as gtk;
use gtk4::ffi::{GtkNotebook, GtkWidget};
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

// PaneZone (pane_geometry.h)
const PANE_ZONE_CENTER: c_int = 0;
const PANE_ZONE_LEFT: c_int = 1;
const PANE_ZONE_RIGHT: c_int = 2;
const PANE_ZONE_TOP: c_int = 3;
const PANE_ZONE_BOTTOM: c_int = 4;

// PaneDirection (pane_geometry.h)
const PANE_DIR_RIGHT: c_int = 0;
const PANE_DIR_LEFT: c_int = 1;
const PANE_DIR_UP: c_int = 2;
const PANE_DIR_DOWN: c_int = 3;

const MOVABLE_PAGE_KEY: &CStr = c"editor-movable-page";
const PAGE_FILE_KEY: &CStr = c"editor-page-file";
const PAGE_LAYOUT_KEY: &CStr = c"editor-page-layout-key";
const APP_KEY: &CStr = c"app";

/// A hook run on each new editor notebook (editor.h)
pub type EditorNotebookHook = Option<unsafe extern "C" fn(app: *mut AppData, nb: *mut GtkNotebook)>;

static mut NOTEBOOK_HOOK: EditorNotebookHook = None;

extern "C" {
    // editor.c (C)
    fn on_editor_switch_page_changed(notebook: *mut GtkNotebook, page: *mut GtkWidget, page_num: c_uint,
                                     data: *mut c_void);
}

#[cfg(have_vte)]
extern "C" {
    fn vte_terminal_get_type() -> glib::GType;
}

unsafe fn is_a(w: *mut GtkWidget, t: glib::GType) -> bool {
    !w.is_null() && gobject::g_type_check_instance_is_a(w.cast(), t) != FALSE
}

unsafe fn is_notebook(w: *mut GtkWidget) -> bool {
    is_a(w, gtk::gtk_notebook_get_type())
}

unsafe fn is_paned(w: *mut GtkWidget) -> bool {
    is_a(w, gtk::gtk_paned_get_type())
}

unsafe fn is_box(w: *mut GtkWidget) -> bool {
    is_a(w, gtk::gtk_box_get_type())
}

unsafe fn nb_of(w: *mut GtkWidget) -> *mut GtkNotebook {
    w.cast()
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn collect_editor_notebooks_recursive(widget: *mut GtkWidget, array: *mut glib::GPtrArray) {
    if widget.is_null() {
        return;
    }
    if is_notebook(widget) {
        glib::g_ptr_array_add(array, widget.cast());
    } else if is_paned(widget) {
        collect_editor_notebooks_recursive(gtk::gtk_paned_get_start_child(widget.cast()), array);
        collect_editor_notebooks_recursive(gtk::gtk_paned_get_end_child(widget.cast()), array);
    } else if is_box(widget) {
        let mut child = gtk::gtk_widget_get_first_child(widget);
        while !child.is_null() {
            collect_editor_notebooks_recursive(child, array);
            child = gtk::gtk_widget_get_next_sibling(child);
        }
    }
}

/// # Safety
/// `app` is NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn editor_get_all_notebooks(app: *mut AppData) -> *mut glib::GPtrArray {
    let array = glib::g_ptr_array_new();
    if !app.is_null() && !(*app).editor_box.is_null() {
        collect_editor_notebooks_recursive((*app).editor_box, array);
    }
    array
}

unsafe fn nth(a: *mut glib::GPtrArray, i: c_uint) -> *mut GtkWidget {
    *(*a).pdata.add(i as usize) as *mut GtkWidget
}

/// The first notebook of the editor panel, or NULL
unsafe fn first_notebook(app: *mut AppData) -> *mut GtkWidget {
    let arr = editor_get_all_notebooks(app);
    let first = if (*arr).len > 0 { nth(arr, 0) } else { null_mut() };
    glib::g_ptr_array_unref(arr);
    first
}

/// Editor tabs can be reordered and dragged to another notebook
///
/// # Safety
/// `nb` a notebook holding `child`.
#[no_mangle]
pub unsafe extern "C" fn editor_page_set_draggable(nb: *mut GtkNotebook, child: *mut GtkWidget) {
    gtk::gtk_notebook_set_tab_reorderable(nb, child, TRUE);
    gtk::gtk_notebook_set_tab_detachable(nb, child, TRUE);
}

/// # Safety
/// `page` a widget.
#[no_mangle]
pub unsafe extern "C" fn editor_page_set_movable(page: *mut GtkWidget) {
    gobject::g_object_set_data(page.cast(), MOVABLE_PAGE_KEY.as_ptr(), 1usize as *mut c_void);
}

/// # Safety
/// `page` a widget, `path` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn editor_page_set_file(page: *mut GtkWidget, path: *const c_char) {
    gobject::g_object_set_data_full(page.cast(), PAGE_FILE_KEY.as_ptr(), glib::g_strdup(path).cast(), Some(glib::g_free));
}

/// # Safety
/// `page` a widget, `key` NULL or a static C string.
#[no_mangle]
pub unsafe extern "C" fn editor_page_set_layout_key(page: *mut GtkWidget, key: *const c_char) {
    gobject::g_object_set_data(page.cast(), PAGE_LAYOUT_KEY.as_ptr(), key as *mut c_void); // a static string
}

/// # Safety
/// `page` NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn editor_page_layout_key(page: *mut GtkWidget) -> *const c_char {
    if page.is_null() {
        return std::ptr::null();
    }
    gobject::g_object_get_data(page.cast(), PAGE_LAYOUT_KEY.as_ptr()) as *const c_char
}

/// # Safety
/// `page` NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn editor_page_file(page: *mut GtkWidget) -> *const c_char {
    if page.is_null() {
        return std::ptr::null();
    }
    gobject::g_object_get_data(page.cast(), PAGE_FILE_KEY.as_ptr()) as *const c_char
}

/// # Safety
/// `page` NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn editor_page_is_movable(page: *mut GtkWidget) -> Gboolean {
    if page.is_null() {
        return FALSE;
    }
    #[cfg(have_vte)]
    if is_a(page, vte_terminal_get_type()) {
        return TRUE;
    }
    (!gobject::g_object_get_data(page.cast(), MOVABLE_PAGE_KEY.as_ptr()).is_null()) as Gboolean
}

/// Editor notebooks take the tabs of their group, terminal and Canvas tabs
unsafe extern "C" fn editor_accepts_tab(target: *mut GtkNotebook, source: *mut GtkNotebook, child: *mut GtkWidget,
                                        _data: *mut c_void) -> Gboolean {
    if glib::g_strcmp0(gtk::gtk_notebook_get_group_name(target), gtk::gtk_notebook_get_group_name(source)) == 0 {
        return TRUE;
    }
    editor_page_is_movable(child)
}

/// Shift+drop: the dragged editor tab and the one shown in target exchange
/// notebooks, each taking the other's position
unsafe extern "C" fn editor_swap_tabs(target: *mut GtkNotebook, child: *mut GtkWidget, do_it: Gboolean,
                                      data: *mut c_void) -> Gboolean {
    let app: *mut AppData = data.cast();
    let a = editor_tab_of_page(app, child);
    let cur = gtk::gtk_notebook_get_current_page(target);
    let other = if cur >= 0 { gtk::gtk_notebook_get_nth_page(target, cur) } else { null_mut() };
    let b = if other.is_null() { null_mut() } else { editor_tab_of_page(app, other) };
    if a.is_null() || b.is_null() || a == b {
        return FALSE;
    }
    let source = editor_tab_notebook(app, a);
    if source.is_null() || source == target {
        return FALSE;
    }
    if do_it == FALSE {
        return TRUE;
    }

    let pos_a = gtk::gtk_notebook_page_num(source, (*a).container);
    let pos_b = gtk::gtk_notebook_page_num(target, (*b).container);
    editor_move_tab_to(app, a, target, pos_b, FALSE);
    editor_move_tab_to(app, b, source, pos_a, FALSE);
    (*app).last_focused_editor = a;
    if !(*a).view.is_null() {
        gtk::gtk_widget_grab_focus((*a).view);
    }
    TRUE
}

/// # Safety
/// `app` NULL or the application, `nb` NULL or a notebook.
#[no_mangle]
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
#[no_mangle]
pub unsafe extern "C" fn editor_set_notebook_hook(hook: EditorNotebookHook) {
    NOTEBOOK_HOOK = hook;
}

/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn editor_notebook_new(app: *mut AppData) -> *mut GtkWidget {
    let nb = gtk::gtk_notebook_new();
    gtk::gtk_widget_set_name(nb, c"editor-notebook".as_ptr());
    gtk::gtk_widget_set_hexpand(nb, TRUE);
    gtk::gtk_widget_set_vexpand(nb, TRUE);
    gtk::gtk_notebook_set_scrollable(nb.cast(), TRUE);
    gtk::gtk_notebook_set_group_name(nb.cast(), c"editor-tabs".as_ptr());
    focus_route_attach_notebook(app, nb);

    connect(nb.cast(), c"switch-page", on_editor_switch_page_changed as *const (), app.cast());
    connect(nb.cast(), c"page-reordered", on_notebook_page_reordered as *const (), app.cast());
    editor_notebook_enable_tab_drop(app, nb);
    if let Some(hook) = NOTEBOOK_HOOK {
        hook(app, nb.cast());
    }
    nb
}

unsafe fn editor_is_open(app: *mut AppData, tab: *mut EditorTab) -> bool {
    !glib::g_list_find((*app).editors, tab.cast()).is_null()
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn editor_target_notebook(app: *mut AppData) -> *mut GtkNotebook {
    if app.is_null() {
        return null_mut();
    }
    let last = (*app).last_focused_editor;
    if !last.is_null() && !(*last).nb.is_null() {
        if editor_is_open(app, last) {
            return nb_of((*last).nb);
        }
        (*app).last_focused_editor = null_mut();
    }
    if !(*app).editor_box.is_null() && gtk::gtk_widget_get_visible((*app).editor_box) != FALSE {
        if !(*app).editor_notebook.is_null() {
            return nb_of((*app).editor_notebook);
        }
        let first = first_notebook(app);
        if !first.is_null() {
            return nb_of(first);
        }
    }
    nb_of((*app).notebook)
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs.
#[no_mangle]
pub unsafe extern "C" fn editor_tab_notebook(app: *mut AppData, tab: *mut EditorTab) -> *mut GtkNotebook {
    if !tab.is_null() && !(*tab).nb.is_null() {
        return nb_of((*tab).nb);
    }
    editor_target_notebook(app)
}

/// Remove an empty editor notebook and the split that held it
///
/// # Safety
/// `app` NULL or the application, `nb_widget` NULL or a notebook.
#[no_mangle]
pub unsafe extern "C" fn editor_cleanup_notebook(app: *mut AppData, nb_widget: *mut GtkWidget) {
    if app.is_null() || nb_widget.is_null() || nb_widget == (*app).notebook {
        return;
    }
    let parent = gtk::gtk_widget_get_parent(nb_widget);
    if parent.is_null() {
        return;
    }

    // A GtkPaned losing the child it last focused warns when the window focus
    // is elsewhere (e.g. after a tab drag, which focuses the source notebook):
    // clear the focus while the splits are rebuilt, then restore it
    let root = gtk::gtk_widget_get_root(nb_widget);
    let focus = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
    if !focus.is_null() {
        gobject::g_object_ref(focus.cast());
        gtk::gtk_root_set_focus(root, null_mut());
    }
    editor_cleanup_notebook_tree(app, nb_widget, parent);
    if !focus.is_null() {
        if gtk::gtk_widget_get_root(focus) == root {
            gtk::gtk_root_set_focus(root, focus);
        }
        gobject::g_object_unref(focus.cast());
    }
}

unsafe fn editor_cleanup_notebook_tree(app: *mut AppData, nb_widget: *mut GtkWidget, parent: *mut GtkWidget) {
    if is_box(parent) {
        gtk::gtk_box_remove(parent.cast(), nb_widget);
        if (*app).editor_notebook == nb_widget {
            (*app).editor_notebook = null_mut();
        }
    } else if is_paned(parent) {
        let paned: *mut gtk::GtkPaned = parent.cast();
        let sibling = if gtk::gtk_paned_get_start_child(paned) == nb_widget {
            gtk::gtk_paned_get_end_child(paned)
        } else {
            gtk::gtk_paned_get_start_child(paned)
        };
        let grandparent = gtk::gtk_widget_get_parent(parent);

        gobject::g_object_ref(sibling.cast());
        gtk::gtk_paned_set_start_child(paned, null_mut());
        gtk::gtk_paned_set_end_child(paned, null_mut());

        if is_box(grandparent) {
            gtk::gtk_box_remove(grandparent.cast(), parent);
            gtk::gtk_box_append(grandparent.cast(), sibling);
        } else if is_paned(grandparent) {
            if gtk::gtk_paned_get_start_child(grandparent.cast()) == parent {
                gtk::gtk_paned_set_start_child(grandparent.cast(), sibling);
            } else {
                gtk::gtk_paned_set_end_child(grandparent.cast(), sibling);
            }
        }
        gobject::g_object_unref(sibling.cast());

        if (*app).editor_notebook == nb_widget {
            (*app).editor_notebook = first_notebook(app);
        }
    }
}

unsafe fn ws_valid(app: *mut AppData) -> bool {
    (*app).current_ws >= 0 && (*app).current_ws < (*app).num_workspaces
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn editor_update_panel_visibilities(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let mut dedicated_count = 0;
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && !(*t).nb.is_null() && (*t).nb != (*app).notebook {
            dedicated_count += 1;
        }
        l = (*l).next;
    }
    // Other tabs (terminals) keep the panel too
    let nbs = editor_get_all_notebooks(app);
    let mut i = 0;
    while i < (*nbs).len && dedicated_count == 0 {
        dedicated_count += gtk::gtk_notebook_get_n_pages(nb_of(nth(nbs, i)));
        i += 1;
    }
    glib::g_ptr_array_unref(nbs);
    let dedicated = (dedicated_count > 0) as Gboolean;
    (*app).editor_dedicated = dedicated;
    if ws_valid(app) {
        (&mut (*app).workspaces)[(*app).current_ws as usize].editor_dedicated = dedicated;
    }
    if !(*app).editor_box.is_null() {
        gtk::gtk_widget_set_visible((*app).editor_box, dedicated);
    }
    // The dedicated panel was the only one shown (explorer hidden while
    // editing): bring the explorer back rather than leave an empty window
    if dedicated == FALSE
       && (*app).switching_ws == FALSE
       && !(*app).left_vbox.is_null()
       && gtk::gtk_widget_get_visible((*app).left_vbox) == FALSE
       && ((*app).viewer_box.is_null() || gtk::gtk_widget_get_visible((*app).viewer_box) == FALSE)
       && ((*app).term_scroll.is_null() || gtk::gtk_widget_get_visible((*app).term_scroll) == FALSE)
    {
        app_layout_hold(app);
        gtk::gtk_widget_set_visible((*app).left_vbox, TRUE);
        if ws_valid(app) {
            (&mut (*app).workspaces)[(*app).current_ws as usize].files_vis = TRUE;
        }
        if !(*app).tree_view.is_null() {
            gtk::gtk_widget_grab_focus((*app).tree_view);
        }
    }
    if !(*app).editor_paned.is_null() {
        let preview_vis = !(*app).viewer_box.is_null() && gtk::gtk_widget_get_visible((*app).viewer_box) != FALSE;
        gtk::gtk_widget_set_visible((*app).editor_paned, (preview_vis || dedicated != FALSE) as Gboolean);
    }
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    app_emit(app, APP_EVENT_LAYOUT_REBUILT);
}

unsafe fn sync_editors_order_from_notebook(app: *mut AppData, nb: *mut GtkNotebook) {
    if app.is_null() || nb.is_null() || (*app).editors.is_null() {
        return;
    }
    let n_pages = gtk::gtk_notebook_get_n_pages(nb);
    for p in 0..n_pages {
        let child = gtk::gtk_notebook_get_nth_page(nb, p);
        if child.is_null() {
            continue;
        }
        let mut l = (*app).editors;
        while !l.is_null() {
            let tab = (*l).data as *mut EditorTab;
            if !tab.is_null() && (*tab).container == child {
                (*tab).nb = nb.cast();
                break;
            }
            l = (*l).next;
        }
    }
}

/// # Safety
/// `notebook` a notebook, `data` the application.
#[no_mangle]
pub unsafe extern "C" fn on_notebook_page_reordered(notebook: *mut GtkNotebook, _child: *mut GtkWidget,
                                                    _page_num: c_uint, data: *mut c_void) {
    sync_editors_order_from_notebook(data.cast(), notebook);
}

/// # Safety
/// `app` the application, `nb` a notebook.
#[no_mangle]
pub unsafe extern "C" fn editor_after_current_removed(app: *mut AppData, nb: *mut GtkNotebook, was_current: Gboolean) {
    let git_page = git_tab_page(app);
    if was_current != FALSE
       && nb.cast() == (*app).notebook
       && !git_page.is_null()
       && gtk::gtk_notebook_get_current_page(nb) == gtk::gtk_notebook_page_num(nb, git_page)
    {
        gtk::gtk_notebook_set_current_page(nb, 0);
    }
}

/// Take child out of nb (detached when it can be)
unsafe fn take_page(nb: *mut GtkNotebook, child: *mut GtkWidget, page: c_int) {
    if gtk::gtk_notebook_get_tab_detachable(nb, child) != FALSE {
        gtk::gtk_notebook_detach_tab(nb, child);
    } else {
        gtk::gtk_notebook_remove_page(nb, page);
    }
}

/// During a tab drag GTK still uses the notebook left, so
/// editor_cleanup_after_drop() removes it later (cleanup FALSE)
///
/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs, `new_nb`
/// NULL or a notebook.
#[no_mangle]
pub unsafe extern "C" fn editor_move_tab_to(app: *mut AppData, tab: *mut EditorTab, new_nb: *mut GtkNotebook,
                                            target_pos: c_int, cleanup: Gboolean) {
    if app.is_null() || tab.is_null() || new_nb.is_null() {
        return;
    }
    let mut old_nb = editor_tab_notebook(app, tab);
    if old_nb == new_nb {
        return;
    }

    let mut old_page = gtk::gtk_notebook_page_num(old_nb, (*tab).container);
    if old_page < 0 && old_nb != nb_of((*app).notebook) && !(*app).notebook.is_null() {
        old_nb = nb_of((*app).notebook);
        old_page = gtk::gtk_notebook_page_num(old_nb, (*tab).container);
    }
    if old_page < 0 {
        return;
    }

    gobject::g_object_ref((*tab).container.cast());
    gobject::g_object_ref((*tab).tab_label.cast());

    // The focus may pass through the old notebook's next page meanwhile
    focus_route_hold_history(app, TRUE);
    let was_current = (gtk::gtk_notebook_get_current_page(old_nb) == old_page) as Gboolean;
    take_page(old_nb, (*tab).container, old_page);
    editor_after_current_removed(app, old_nb, was_current);

    let new_page = if target_pos < 0 {
        gtk::gtk_notebook_append_page(new_nb, (*tab).container, (*tab).tab_label)
    } else {
        gtk::gtk_notebook_insert_page(new_nb, (*tab).container, (*tab).tab_label, target_pos)
    };
    editor_page_set_draggable(new_nb, (*tab).container);
    gtk::gtk_notebook_set_current_page(new_nb, new_page);

    gobject::g_object_unref((*tab).container.cast());
    gobject::g_object_unref((*tab).tab_label.cast());

    (*tab).nb = new_nb.cast();
    (*app).last_focused_editor = tab;

    if cleanup != FALSE && old_nb.cast() != (*app).notebook && gtk::gtk_notebook_get_n_pages(old_nb) == 0 {
        editor_cleanup_notebook(app, old_nb.cast());
    }

    editor_update_panel_visibilities(app);
    focus_route_hold_history(app, FALSE);
    if !(*tab).view.is_null() {
        gtk::gtk_widget_grab_focus((*tab).view);
    }
    minimap_view_update_visibility((*tab).minimap);
    minimap_update_visibility(app);
}

unsafe fn editor_move_tab_to_notebook(app: *mut AppData, tab: *mut EditorTab, new_nb: *mut GtkNotebook,
                                      target_pos: c_int) {
    editor_move_tab_to(app, tab, new_nb, target_pos, TRUE);
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs.
#[no_mangle]
pub unsafe extern "C" fn editor_move_tab_dedicated(app: *mut AppData, tab: *mut EditorTab) {
    if app.is_null() {
        return;
    }
    let tab = if tab.is_null() { editor_current_tab(app) } else { tab };
    if tab.is_null() {
        return;
    }
    let cur_nb = editor_tab_notebook(app, tab);
    if cur_nb.is_null() {
        return;
    }

    if cur_nb.cast() == (*app).notebook {
        let mut target_nb = if !(*app).editor_notebook.is_null() {
            nb_of((*app).editor_notebook)
        } else {
            nb_of(first_notebook(app))
        };
        if target_nb.is_null() {
            let nb = editor_notebook_new(app);
            gtk::gtk_box_append((*app).editor_box.cast(), nb);
            (*app).editor_notebook = nb;
            target_nb = nb_of(nb);
        }
        editor_move_tab_to_notebook(app, tab, target_nb, -1);
        gtk::gtk_notebook_set_current_page(nb_of((*app).notebook), 0);
    } else {
        editor_move_tab_to_notebook(app, tab, nb_of((*app).notebook), -1);
    }
}

/// Split editor notebook nb: a new empty notebook takes the `side` half of
/// its place (PANE_ZONE_LEFT/RIGHT/TOP/BOTTOM). Returns it, or NULL.
///
/// # Safety
/// `app` the application, `nb` a notebook.
#[no_mangle]
pub unsafe extern "C" fn editor_split_notebook(app: *mut AppData, nb: *mut GtkNotebook, side: c_int) -> *mut GtkWidget {
    let parent = gtk::gtk_widget_get_parent(nb.cast());
    if parent.is_null() {
        return null_mut();
    }

    let orient = if side == PANE_ZONE_RIGHT || side == PANE_ZONE_LEFT {
        gtk::GTK_ORIENTATION_HORIZONTAL
    } else {
        gtk::GTK_ORIENTATION_VERTICAL
    };
    let new_paned = gtk::gtk_paned_new(orient);
    gtk::gtk_widget_set_hexpand(new_paned, TRUE);
    gtk::gtk_widget_set_vexpand(new_paned, TRUE);
    wire_paned_controllers(new_paned, app);

    let new_nb = editor_notebook_new(app);
    let cur_w: *mut GtkWidget = nb.cast();
    gobject::g_object_ref(cur_w.cast());

    if is_box(parent) {
        gtk::gtk_box_remove(parent.cast(), cur_w);
        gtk::gtk_box_append(parent.cast(), new_paned);
    } else if is_paned(parent) {
        if gtk::gtk_paned_get_start_child(parent.cast()) == cur_w {
            gtk::gtk_paned_set_start_child(parent.cast(), new_paned);
        } else {
            gtk::gtk_paned_set_end_child(parent.cast(), new_paned);
        }
    }

    let p: *mut gtk::GtkPaned = new_paned.cast();
    let (start, end) = if side == PANE_ZONE_RIGHT || side == PANE_ZONE_BOTTOM { (cur_w, new_nb) } else { (new_nb, cur_w) };
    gtk::gtk_paned_set_start_child(p, start);
    gtk::gtk_paned_set_resize_start_child(p, TRUE);
    gtk::gtk_paned_set_shrink_start_child(p, TRUE);
    gtk::gtk_paned_set_end_child(p, end);
    gtk::gtk_paned_set_resize_end_child(p, TRUE);
    gtk::gtk_paned_set_shrink_end_child(p, TRUE);
    gobject::g_object_unref(cur_w.cast());

    new_nb
}

/// # Safety
/// `app` the application, `nb` a notebook.
#[no_mangle]
pub unsafe extern "C" fn editor_notebook_split(app: *mut AppData, nb: *mut GtkNotebook, vertical: Gboolean)
                                               -> *mut GtkWidget {
    editor_split_notebook(app, nb, if vertical != FALSE { PANE_ZONE_BOTTOM } else { PANE_ZONE_RIGHT })
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn editor_remove_empty_notebooks(app: *mut AppData) {
    let nbs = editor_get_all_notebooks(app);
    for i in 0..(*nbs).len {
        let nb = nth(nbs, i);
        if gtk::gtk_notebook_get_n_pages(nb_of(nb)) == 0 {
            editor_cleanup_notebook(app, nb);
        }
    }
    glib::g_ptr_array_unref(nbs);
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
#[no_mangle]
pub unsafe extern "C" fn editor_move_tab_direction(app: *mut AppData, tab: *mut EditorTab, dir: EditorMoveDirection) {
    if app.is_null() {
        return;
    }
    let tab = if tab.is_null() { editor_current_tab(app) } else { tab };
    if tab.is_null() {
        return;
    }
    let cur_nb = editor_tab_notebook(app, tab);
    if cur_nb.is_null() {
        return;
    }

    // The preview is left of the editor panel, or right of it when swapped
    let to_preview = editor_swap_preview_side(app);
    if cur_nb.cast() == (*app).notebook {
        if dir == to_preview {
            return;
        }
        editor_move_tab_dedicated(app, tab);
        return;
    }

    let best_target = editor_neighbor_notebook(app, cur_nb, dir);
    if !best_target.is_null() {
        editor_move_tab_to_notebook(app, tab, nb_of(best_target), -1);
        return;
    }

    if dir == to_preview {
        editor_move_tab_dedicated(app, tab);
        return;
    }

    if gtk::gtk_notebook_get_n_pages(cur_nb) <= 1 {
        return;
    }

    let new_nb = editor_split_notebook(app, cur_nb, side_of(dir));
    if new_nb.is_null() {
        return;
    }
    editor_move_tab_to_notebook(app, tab, nb_of(new_nb), -1);
}

unsafe fn bounds(w: *mut GtkWidget, target: *mut GtkWidget) -> Option<PaneRect> {
    let mut b: gtk4::graphene::ffi::graphene_rect_t = std::mem::zeroed();
    if gtk::gtk_widget_compute_bounds(w, target, &mut b) == FALSE {
        return None;
    }
    Some(PaneRect { x: b.origin.x as f64, y: b.origin.y as f64, width: b.size.width as f64,
                    height: b.size.height as f64 })
}

/// The editor notebook next to cur_nb in direction dir, or NULL
///
/// # Safety
/// `app` the application, `cur_nb` a notebook.
#[no_mangle]
pub unsafe extern "C" fn editor_neighbor_notebook(app: *mut AppData, cur_nb: *mut GtkNotebook, dir: EditorMoveDirection)
                                                  -> *mut GtkWidget {
    let all_nbs = editor_get_all_notebooks(app);
    let mut best_target = null_mut();

    if let Some(cur) = bounds(cur_nb.cast(), (*app).editor_box) {
        let mut rects: Vec<PaneRect> = Vec::new();
        let mut widgets: Vec<*mut GtkWidget> = Vec::new();
        for i in 0..(*all_nbs).len {
            let candidate = nth(all_nbs, i);
            if candidate == cur_nb.cast() {
                continue;
            }
            let Some(b) = bounds(candidate, (*app).editor_box) else { continue };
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
        let empty = PaneRect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 };
        let cands = if rects.is_empty() { &empty as *const PaneRect } else { rects.as_ptr() };
        let idx = pane_find_neighbor(&cur, cands, rects.len() as u32, pdir);
        if idx >= 0 {
            best_target = widgets[idx as usize];
        }
    }
    glib::g_ptr_array_unref(all_nbs);
    best_target
}

unsafe fn editor_tab_of_page(app: *mut AppData, child: *mut GtkWidget) -> *mut EditorTab {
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

/// The notebook holding child as a page, or NULL
///
/// # Safety
/// `child` a widget.
#[no_mangle]
pub unsafe extern "C" fn editor_notebook_of_page(child: *mut GtkWidget) -> *mut GtkNotebook {
    let parent = gtk::gtk_widget_get_parent(child);
    let nb = if parent.is_null() { null_mut() } else { gtk::gtk_widget_get_ancestor(parent, gtk::gtk_notebook_get_type()) };
    if !nb.is_null() && gtk::gtk_notebook_page_num(nb.cast(), child) >= 0 {
        return nb.cast();
    }
    null_mut()
}

unsafe extern "C" fn editor_cleanup_dropped_idle(data: *mut c_void) -> Gboolean {
    let nb: *mut GtkWidget = data.cast();
    let app = gobject::g_object_get_data(nb.cast(), APP_KEY.as_ptr()) as *mut AppData;
    if !app.is_null()
       && !(*app).editor_box.is_null()
       && gtk::gtk_widget_is_ancestor(nb, (*app).editor_box) != FALSE
       && gtk::gtk_notebook_get_n_pages(nb.cast()) == 0
    {
        editor_cleanup_notebook(app, nb);
        editor_update_panel_visibilities(app);
    }
    gobject::g_object_unref(nb.cast());
    glib::GFALSE
}

/// source, an editor notebook, lost its last tab to a drop: remove it once
/// the drop is over, not when the tab drag ends (GTK may report that late
/// or not at all)
unsafe fn editor_cleanup_after_drop(app: *mut AppData, source: *mut GtkNotebook) {
    if source.cast() == (*app).notebook
       || (*app).editor_box.is_null()
       || gtk::gtk_widget_is_ancestor(source.cast(), (*app).editor_box) == FALSE
       || gtk::gtk_notebook_get_n_pages(source) > 0
    {
        return;
    }
    gobject::g_object_set_data(source.cast(), APP_KEY.as_ptr(), app.cast());
    glib::g_idle_add(Some(editor_cleanup_dropped_idle), gobject::g_object_ref(source.cast()).cast());
}

/// Move child, a page that is not an editor tab (a terminal, a canvas),
/// into to at index (-1: append), with its tab label
unsafe fn editor_move_page(app: *mut AppData, from: *mut GtkNotebook, to: *mut GtkNotebook, child: *mut GtkWidget,
                           index: c_int) {
    let label = gtk::gtk_notebook_get_tab_label(from, child);
    gobject::g_object_ref(child.cast());
    gobject::g_object_ref(label.cast());
    focus_route_hold_history(app, TRUE);
    let mut page = gtk::gtk_notebook_page_num(from, child);
    let was_current = (gtk::gtk_notebook_get_current_page(from) == page) as Gboolean;
    take_page(from, child, page);
    editor_after_current_removed(app, from, was_current);
    page = if index < 0 {
        gtk::gtk_notebook_append_page(to, child, label)
    } else {
        gtk::gtk_notebook_insert_page(to, child, label, index)
    };
    editor_page_set_draggable(to, child);
    gtk::gtk_notebook_set_current_page(to, page);
    focus_route_hold_history(app, FALSE);
    gobject::g_object_unref(label.cast());
    gobject::g_object_unref(child.cast());
}

/// A tab other than an editor tab (a terminal, a canvas) dropped on target
unsafe fn editor_page_dropped(app: *mut AppData, target: *mut GtkNotebook, child: *mut GtkWidget, zone: c_int,
                              index: c_int) {
    let source = editor_notebook_of_page(child);
    if source.is_null() {
        return;
    }
    if zone == PANE_ZONE_CENTER {
        if source == target {
            gtk::gtk_notebook_reorder_child(target, child, index);
            gtk::gtk_notebook_set_current_page(target, gtk::gtk_notebook_page_num(target, child));
        } else {
            editor_move_page(app, source, target, child, index);
        }
    } else {
        if source == target && gtk::gtk_notebook_get_n_pages(target) <= 1 {
            return;
        }
        let new_nb = editor_split_notebook(app, target, zone);
        if new_nb.is_null() {
            return;
        }
        editor_move_page(app, source, nb_of(new_nb), child, -1);
    }
    editor_cleanup_after_drop(app, source);
    editor_update_panel_visibilities(app);
    gtk::gtk_widget_grab_focus(child);
    minimap_update_visibility(app);
}

/// # Safety
/// `app` NULL or the application, `child` NULL or a widget, `to` NULL or a
/// notebook.
#[no_mangle]
pub unsafe extern "C" fn editor_move_page_to(app: *mut AppData, child: *mut GtkWidget, to: *mut GtkNotebook,
                                             index: c_int) {
    let from = if !app.is_null() && !child.is_null() && !to.is_null() {
        editor_notebook_of_page(child)
    } else {
        null_mut()
    };
    if from.is_null() || from == to {
        return;
    }
    editor_move_page(app, from, to, child, index);
}

/// The notebook of the editor panel new pages go to: the one of the editor
/// tab used last, else the first one (made when there is none)
unsafe fn editor_panel_notebook(app: *mut AppData) -> *mut GtkNotebook {
    let last = if editor_is_open(app, (*app).last_focused_editor) { (*app).last_focused_editor } else { null_mut() };
    if !last.is_null() && !(*last).nb.is_null() && (*last).nb != (*app).notebook {
        return nb_of((*last).nb);
    }
    if !(*app).editor_notebook.is_null() {
        return nb_of((*app).editor_notebook);
    }
    let mut nb = first_notebook(app);
    if nb.is_null() {
        nb = editor_notebook_new(app);
        gtk::gtk_box_append((*app).editor_box.cast(), nb);
    }
    (*app).editor_notebook = nb;
    nb_of(nb)
}

/// Append child to nb as its current, movable page
unsafe fn add_movable_page(app: *mut AppData, nb: *mut GtkNotebook, child: *mut GtkWidget, label: *mut GtkWidget) {
    editor_page_set_movable(child);
    let page = gtk::gtk_notebook_append_page(nb, child, label);
    editor_page_set_draggable(nb, child);
    gtk::gtk_notebook_set_current_page(nb, page);
    editor_update_panel_visibilities(app);
    minimap_update_visibility(app);
}

/// # Safety
/// `app` NULL or the application, `nb` NULL or a notebook, `child` NULL or
/// a widget, `label` NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn editor_add_page_to(app: *mut AppData, nb: *mut GtkNotebook, child: *mut GtkWidget,
                                            label: *mut GtkWidget) {
    if app.is_null() || nb.is_null() || child.is_null() {
        return;
    }
    if nb.cast() != (*app).notebook {
        app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    }
    add_movable_page(app, nb, child, label);
}

/// # Safety
/// `app` NULL or the application, `child` NULL or a widget, `label` NULL
/// or a widget.
#[no_mangle]
pub unsafe extern "C" fn editor_add_page(app: *mut AppData, child: *mut GtkWidget, label: *mut GtkWidget) {
    if app.is_null() || child.is_null() || (*app).editor_box.is_null() {
        return;
    }
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    add_movable_page(app, editor_panel_notebook(app), child, label);
}

/// # Safety
/// `app` NULL or the application, `child` NULL or a widget, `label` NULL
/// or a widget.
#[no_mangle]
pub unsafe extern "C" fn editor_add_page_like_file(app: *mut AppData, child: *mut GtkWidget, label: *mut GtkWidget) {
    if app.is_null() || child.is_null() || (*app).editor_box.is_null() {
        return;
    }
    let nb = editor_target_notebook(app);
    if nb.is_null() || nb.cast() != (*app).notebook {
        editor_add_page(app, child, label);
        return;
    }
    add_movable_page(app, nb, child, label);
    if !(*app).viewer_box.is_null() && gtk::gtk_widget_get_visible((*app).viewer_box) == FALSE {
        app_layout_begin(app);
        gtk::gtk_widget_set_visible((*app).viewer_box, TRUE);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
}

/// Add to pages the movable pages of nb that are not editor tabs
unsafe fn collect_other_pages(app: *mut AppData, nb: *mut GtkNotebook, pages: *mut glib::GPtrArray) {
    let n = gtk::gtk_notebook_get_n_pages(nb);
    for i in 0..n {
        let child = gtk::gtk_notebook_get_nth_page(nb, i);
        if editor_page_is_movable(child) != FALSE && editor_tab_of_page(app, child).is_null() {
            glib::g_ptr_array_add(pages, child.cast());
        }
    }
}

/// The movable pages that are not editor tabs, in the preview notebook
/// (preview TRUE) or in the editor panel
unsafe fn other_pages(app: *mut AppData, preview: bool) -> *mut glib::GPtrArray {
    let pages = glib::g_ptr_array_new();
    if preview {
        if !(*app).notebook.is_null() {
            collect_other_pages(app, nb_of((*app).notebook), pages);
        }
        return pages;
    }
    let nbs = editor_get_all_notebooks(app);
    for i in 0..(*nbs).len {
        collect_other_pages(app, nb_of(nth(nbs, i)), pages);
    }
    glib::g_ptr_array_unref(nbs);
    pages
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn editor_move_other_pages(app: *mut AppData, dedicated: Gboolean) {
    if app.is_null() || (*app).notebook.is_null() || (*app).editor_box.is_null() {
        return;
    }
    let pages = other_pages(app, dedicated != FALSE);
    for i in 0..(*pages).len {
        let child = nth(pages, i);
        let from = editor_notebook_of_page(child);
        if from.is_null() {
            continue;
        }
        let to = if dedicated != FALSE { editor_panel_notebook(app) } else { nb_of((*app).notebook) };
        editor_move_page(app, from, to, child, -1);
        if dedicated == FALSE && gtk::gtk_notebook_get_n_pages(from) == 0 {
            editor_cleanup_notebook(app, from.cast());
        }
    }
    if dedicated != FALSE && (*pages).len > 0 {
        gtk::gtk_notebook_set_current_page(nb_of((*app).notebook), 0);
    }
    glib::g_ptr_array_unref(pages);
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn editor_has_dockable_tabs(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return FALSE;
    }
    if !(*app).editors.is_null() {
        return TRUE;
    }
    let mut pages = other_pages(app, true);
    let mut found = (*pages).len > 0;
    glib::g_ptr_array_unref(pages);
    if !found {
        pages = other_pages(app, false);
        found = (*pages).len > 0;
        glib::g_ptr_array_unref(pages);
    }
    found as Gboolean
}

/// # Safety
/// `app` NULL or the application, `child` NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn editor_move_page_direction(app: *mut AppData, child: *mut GtkWidget, dir: EditorMoveDirection)
                                                    -> Gboolean {
    let cur_nb = if !app.is_null() && !child.is_null() { editor_notebook_of_page(child) } else { null_mut() };
    if cur_nb.is_null() || editor_page_is_movable(child) == FALSE || !editor_tab_of_page(app, child).is_null() {
        return FALSE;
    }
    let in_preview = cur_nb.cast() == (*app).notebook;
    if !in_preview
       && ((*app).editor_box.is_null() || gtk::gtk_widget_is_ancestor(cur_nb.cast(), (*app).editor_box) == FALSE)
    {
        return FALSE; // a terminal of the terminal panel
    }
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    let to_preview = editor_swap_preview_side(app);
    if in_preview {
        // As for an editor tab: to the editor panel, except towards the preview's side
        if dir != to_preview {
            editor_move_page(app, cur_nb, editor_panel_notebook(app), child, -1);
            gtk::gtk_notebook_set_current_page(cur_nb, 0);
        }
    } else {
        let target = editor_neighbor_notebook(app, cur_nb, dir);
        if !target.is_null() {
            editor_move_page(app, cur_nb, nb_of(target), child, -1);
        } else if dir == to_preview && !(*app).notebook.is_null() {
            editor_move_page(app, cur_nb, nb_of((*app).notebook), child, -1);
        } else if dir != to_preview && gtk::gtk_notebook_get_n_pages(cur_nb) > 1 {
            let new_nb = editor_split_notebook(app, cur_nb, side_of(dir));
            if !new_nb.is_null() {
                editor_move_page(app, cur_nb, nb_of(new_nb), child, -1);
            }
        }
        if gtk::gtk_notebook_get_n_pages(cur_nb) == 0 {
            editor_cleanup_notebook(app, cur_nb.cast());
        }
    }
    editor_update_panel_visibilities(app);
    minimap_update_visibility(app);
    gtk::gtk_widget_grab_focus(child);
    TRUE
}

/// # Safety
/// `app` NULL or the application, `child` NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn editor_remove_page(app: *mut AppData, child: *mut GtkWidget) {
    let nb = if !app.is_null() && !child.is_null() { editor_notebook_of_page(child) } else { null_mut() };
    if nb.is_null() {
        return;
    }
    let page = gtk::gtk_notebook_page_num(nb, child);
    let was_current = (gtk::gtk_notebook_get_current_page(nb) == page) as Gboolean;
    take_page(nb, child, page);
    editor_after_current_removed(app, nb, was_current);
    if nb.cast() != (*app).notebook && gtk::gtk_notebook_get_n_pages(nb) == 0 {
        editor_cleanup_notebook(app, nb.cast());
    }
    editor_update_panel_visibilities(app);
    minimap_update_visibility(app);
}

/// A tab dragged with the mouse was dropped on target (see tab_drop.h)
unsafe extern "C" fn on_tab_dropped(target: *mut GtkNotebook, child: *mut GtkWidget, zone: c_int, index: c_int,
                                    data: *mut c_void) {
    let app: *mut AppData = data.cast();
    let tab = editor_tab_of_page(app, child);
    if tab.is_null() {
        // Terminal and Canvas tabs move like editor tabs; other pages stay
        if editor_page_is_movable(child) != FALSE {
            editor_page_dropped(app, target, child, zone, index);
        }
        return;
    }
    let source = editor_tab_notebook(app, tab);

    if zone == PANE_ZONE_CENTER {
        if source == target {
            gtk::gtk_notebook_reorder_child(target, child, index);
            gtk::gtk_notebook_set_current_page(target, gtk::gtk_notebook_page_num(target, child));
            return;
        }
        editor_move_tab_to(app, tab, target, index, FALSE);
        editor_cleanup_after_drop(app, source);
        return;
    }
    if source == target && gtk::gtk_notebook_get_n_pages(target) <= 1 {
        return;
    }
    let new_nb = editor_split_notebook(app, target, zone);
    if new_nb.is_null() {
        return;
    }
    editor_move_tab_to(app, tab, nb_of(new_nb), -1, FALSE);
    editor_cleanup_after_drop(app, source);
}

/// The drag of a tab out of source has ended: remove source if left empty
unsafe extern "C" fn on_tab_drag_done(source: *mut GtkNotebook, data: *mut c_void) {
    editor_cleanup_after_drop(data.cast(), source);
}
