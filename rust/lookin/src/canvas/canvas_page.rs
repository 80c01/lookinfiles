//! Core of the Canvas page (src/canvas/canvas_page_private.h): focus,
//! selection, undo history, saving, new blocks, the tool.
//!
//! Written on the C API of GTK, as the C was.

use crate::canvas::canvas_bind::{canvas_bind_follow, canvas_bind_forget, canvas_bind_release};
use crate::canvas::canvas_crop::canvas_crop_dialog_show;
use crate::canvas::canvas_doc::{canvas_doc_add_image, canvas_doc_add_shape, canvas_doc_add_table,
                                canvas_doc_add_text, canvas_doc_free, canvas_doc_load, canvas_doc_new,
                                canvas_doc_new_media_path, canvas_doc_parse, canvas_doc_prune_media,
                                canvas_doc_save, canvas_doc_to_xml, CanvasBlock, CanvasDoc};
use crate::canvas::canvas_format_bar::{canvas_format_bar_free, canvas_format_bar_set_centered,
                                       canvas_format_bar_set_styles, canvas_format_bar_show_for};
use crate::canvas::canvas_geometry::CanvasRect;
use crate::canvas::canvas_history::{canvas_history_can_redo, canvas_history_can_undo, canvas_history_clear,
                                    canvas_history_clear_redo, canvas_history_free, canvas_history_new,
                                    canvas_history_push, canvas_history_redo, canvas_history_undo};
use crate::canvas::canvas_item::{canvas_item_add, canvas_item_bounds, canvas_item_centered, canvas_item_edit,
                                 canvas_item_of, canvas_item_place, canvas_item_select, canvas_item_set_locked,
                                 canvas_items_to_doc};
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_props::{canvas_props_free, canvas_props_get_widget, canvas_props_hide_shape,
                                  canvas_props_show_selection, canvas_props_show_shape};
use crate::canvas::canvas_rotate::{canvas_rotate_free, canvas_rotate_hide, canvas_rotate_update};
use crate::canvas::canvas_table_bar::{canvas_table_bar_free, canvas_table_bar_show_for};
use crate::canvas::canvas_text::canvas_text_active_styles;
use crate::canvas::canvas_toolbar::{canvas_tool_draws, canvas_tool_shape, canvas_toolbar_free,
                                    canvas_toolbar_set_tool};
use crate::canvas::canvas_viewport::{canvas_viewport_free, canvas_viewport_origin, canvas_viewport_reserve_right,
                                     canvas_viewport_reset};
use crate::explorer::tree_nav::tree_nav_selected;
use crate::core::app_events::app_emit;
use crate::core::app_types::AppData;
use crate::glib::{GPtrArray, Gboolean};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;

const SAVE_DELAY_MS: c_uint = 800; // autosave after the last change
const PAGE_MARGIN: c_int = 400; // room around blocks
const MAX_NEW_IMAGE_WIDTH: c_int = 640;
const HISTORY_LIMIT: c_uint = 100; // undo steps kept
const APP_EVENT_PREVIEW_STALE: c_int = 6; // app_events.h
const LOG_LEVEL_WARNING: c_int = 1 << 4;

/// The free function of an array of widgets it holds a reference on
unsafe extern "C" fn unref_object(o: gl::gpointer) {
    gobject::g_object_unref(o.cast());
}

extern "C" {
    fn g_log(domain: *const c_char, level: c_int, format: *const c_char, ...);
}

unsafe fn error_message(error: *mut gl::GError) -> *const c_char {
    if error.is_null() {
        c"".as_ptr()
    } else {
        (*error).message
    }
}

unsafe fn clear_error(error: &mut *mut gl::GError) {
    if !(*error).is_null() {
        gl::g_error_free(*error);
        *error = null_mut();
    }
}

/// g_clear_weak_pointer(&p->last_focus)
unsafe fn clear_last_focus(p: *mut CanvasPage) {
    if !(*p).last_focus.is_null() {
        gobject::g_object_remove_weak_pointer((*p).last_focus.cast(),
                                              (&mut (*p).last_focus as *mut *mut Widget).cast());
        (*p).last_focus = null_mut();
    }
}

/// The items of the page surface, in drawing order
unsafe fn items(p: *mut CanvasPage) -> Vec<*mut CanvasItem> {
    let mut out = Vec::new();
    let mut c = gtk::gtk_widget_get_first_child((*p).surface);
    while !c.is_null() {
        let it = canvas_item_of(c);
        if !it.is_null() {
            out.push(it);
        }
        c = gtk::gtk_widget_get_next_sibling(c);
    }
    out
}

unsafe fn ptrs(a: *mut GPtrArray) -> Vec<*mut CanvasItem> {
    (0..(*a).len).map(|i| ptr_index::<CanvasItem>(a, i)).collect()
}

unsafe fn ptr_array_of(v: &[*mut CanvasItem]) -> *mut GPtrArray {
    let a = gl::g_ptr_array_new();
    for &it in v {
        gl::g_ptr_array_add(a, it.cast());
    }
    a.cast()
}

/// A new page (no widgets yet: canvas_view.c builds them)
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_new(app: *mut AppData) -> *mut CanvasPage {
    let p = gl::g_malloc0(std::mem::size_of::<CanvasPage>()) as *mut CanvasPage;
    (*p).app = app;
    (*p).snap_grid = TRUE;
    (*p).history = canvas_history_new(HISTORY_LIMIT);
    (*p).selection = gl::g_ptr_array_new_with_free_func(Some(unref_object)).cast();
    p
}

/// # Safety
/// `p` from canvas_page_new().
#[no_mangle]
pub unsafe extern "C" fn canvas_page_free(p: *mut CanvasPage) {
    if (*p).save_source != 0 {
        gl::g_source_remove((*p).save_source);
    }
    clear_last_focus(p);
    if !(*p).toolbar.is_null() {
        canvas_toolbar_free((*p).toolbar.cast());
    }
    if !(*p).props.is_null() {
        canvas_props_free((*p).props.cast());
    }
    canvas_format_bar_free((*p).format_bar.cast());
    canvas_table_bar_free((*p).table_bar.cast());
    canvas_rotate_free((*p).rotate.cast());
    canvas_history_free((*p).history);
    if !(*p).viewport.is_null() {
        canvas_viewport_free((*p).viewport);
    }
    gl::g_free((*p).drag_before.cast());
    if !(*p).drag_group.is_null() {
        gl::g_ptr_array_unref((*p).drag_group.cast());
    }
    if !(*p).drag_starts.is_null() {
        gl::g_array_unref((*p).drag_starts.cast());
    }
    if !(*p).drag_points.is_null() {
        gl::g_array_unref((*p).drag_points.cast());
    }
    gl::g_ptr_array_unref((*p).selection.cast());
    if !(*p).tab_label.is_null() {
        gobject::g_object_unref((*p).tab_label.cast());
        (*p).tab_label = null_mut();
    }
    gl::g_free((*p).dir.cast());
    gl::g_free(p.cast());
}

// --- Focus -----------------------------------------------------------------

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_focused_widget(p: *mut CanvasPage) -> *mut Widget {
    let root = gtk::gtk_widget_get_root((*p).root);
    if root.is_null() {
        null_mut()
    } else {
        gtk::gtk_root_get_focus(root)
    }
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_focused_item(p: *mut CanvasPage) -> *mut CanvasItem {
    let f = canvas_page_focused_widget(p);
    if !f.is_null() && gtk::gtk_widget_is_ancestor(f, (*p).surface) != 0 {
        canvas_item_of(f)
    } else {
        null_mut()
    }
}

/// The focused block, or the one last focused while the focus is out of
/// the page (on the toolbar or one of its menus)
///
/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_current_item(p: *mut CanvasPage) -> *mut CanvasItem {
    let it = canvas_page_focused_item(p);
    if !it.is_null() {
        return it;
    }
    if !(*p).last_focus.is_null() && gtk::gtk_widget_is_ancestor((*p).last_focus, (*p).surface) != 0 {
        return canvas_item_of((*p).last_focus);
    }
    null_mut()
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_restore_focus(p: *mut CanvasPage) {
    if !(*p).last_focus.is_null() && gtk::gtk_widget_is_ancestor((*p).last_focus, (*p).surface) != 0 {
        gtk::gtk_widget_grab_focus((*p).last_focus);
    }
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_deselect(p: *mut CanvasPage) {
    canvas_page_selection_clear(p);
    clear_last_focus(p);
    let root = gtk::gtk_widget_get_root((*p).surface);
    if !root.is_null() {
        gtk::gtk_root_set_focus(root, (*p).surface);
    }
}

/// # Safety
/// `p` a page with its widgets, `from` NULL or one of its items.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_focus_next(p: *mut CanvasPage, from: *mut CanvasItem, step: c_int) {
    let start = if from.is_null() { null_mut() } else { (*from).frame };
    let mut w = start;
    loop {
        w = if w.is_null() {
            if step > 0 {
                gtk::gtk_widget_get_first_child((*p).surface)
            } else {
                gtk::gtk_widget_get_last_child((*p).surface)
            }
        } else if step > 0 {
            gtk::gtk_widget_get_next_sibling(w)
        } else {
            gtk::gtk_widget_get_prev_sibling(w)
        };
        if !w.is_null() && !canvas_item_of(w).is_null() {
            canvas_item_select(canvas_item_of(w));
            return;
        }
        if w == start || (w.is_null() && start.is_null()) {
            return;
        }
    }
}

// --- Selection -------------------------------------------------------------

unsafe fn in_set(p: *mut CanvasPage, it: *mut CanvasItem) -> bool {
    !it.is_null() && gl::g_ptr_array_find((*p).selection.cast(), (*it).frame.cast(), null_mut()) != 0
}

unsafe fn set_add(p: *mut CanvasPage, it: *mut CanvasItem) {
    if it.is_null() || in_set(p, it) {
        return;
    }
    gl::g_ptr_array_add((*p).selection.cast(), gobject::g_object_ref((*it).frame.cast()).cast());
    gtk::gtk_widget_add_css_class((*it).frame, CANVAS_SELECTED_CLASS.as_ptr());
}

unsafe fn set_remove(p: *mut CanvasPage, it: *mut CanvasItem) {
    if it.is_null() {
        return;
    }
    gtk::gtk_widget_remove_css_class((*it).frame, CANVAS_SELECTED_CLASS.as_ptr());
    gl::g_ptr_array_remove((*p).selection.cast(), (*it).frame.cast());
}

/// # Safety
/// `p` a page.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_selection_clear(p: *mut CanvasPage) {
    for i in 0..(*(*p).selection).len {
        gtk::gtk_widget_remove_css_class(ptr_index::<Widget>((*p).selection, i), CANVAS_SELECTED_CLASS.as_ptr());
    }
    gl::g_ptr_array_set_size((*p).selection.cast(), 0);
}

/// # Safety
/// `p` a page with its widgets, `it` NULL or an item.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_is_selected(p: *mut CanvasPage, it: *mut CanvasItem) -> Gboolean {
    (!it.is_null() && (in_set(p, it) || it == canvas_page_current_item(p))) as Gboolean
}

/// The selected blocks, in drawing order (free with g_ptr_array_unref)
///
/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_selected(p: *mut CanvasPage) -> *mut GPtrArray {
    let current = canvas_page_current_item(p);
    let sel: Vec<_> = items(p).into_iter().filter(|&it| it == current || in_set(p, it)).collect();
    ptr_array_of(&sel)
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_selected_unlocked(p: *mut CanvasPage) -> *mut GPtrArray {
    let a = canvas_page_selected(p);
    let mut i = (*a).len;
    while i > 0 {
        if (*ptr_index::<CanvasItem>(a, i - 1)).locked != 0 {
            gl::g_ptr_array_remove_index(a.cast(), i - 1);
        }
        i -= 1;
    }
    a
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_toggle_lock(p: *mut CanvasPage) {
    let a = canvas_page_selected(p);
    let sel = ptrs(a);
    let lock = sel.iter().any(|&it| (*it).locked == 0);
    if !sel.is_empty() {
        canvas_page_remember(p);
    }
    for &it in &sel {
        canvas_item_set_locked(it, lock as Gboolean);
    }
    gl::g_ptr_array_unref(a.cast());
    canvas_page_schedule_save(p);
    canvas_page_update_props(p);
}

/// it and the blocks of its group, in drawing order
unsafe fn group_of(p: *mut CanvasPage, it: *mut CanvasItem) -> Vec<*mut CanvasItem> {
    items(p).into_iter().filter(|&o| o == it || ((*it).group > 0 && (*o).group == (*it).group)).collect()
}

/// The blocks of every group with a block selected join the selection
unsafe fn select_whole_groups(p: *mut CanvasPage) {
    let mut groups = HashSet::new();
    for i in 0..(*(*p).selection).len {
        let it = canvas_item_of(ptr_index::<Widget>((*p).selection, i));
        if !it.is_null() && (*it).group > 0 {
            groups.insert((*it).group);
        }
    }
    for it in items(p) {
        if (*it).group > 0 && groups.contains(&(*it).group) {
            set_add(p, it);
        }
    }
}

/// A group left with a single block is no group any more
unsafe fn prune_groups(p: *mut CanvasPage) {
    let all = items(p);
    let mut counts: HashMap<c_int, c_int> = HashMap::new();
    for &it in &all {
        if (*it).group > 0 {
            *counts.entry((*it).group).or_insert(0) += 1;
        }
    }
    for &it in &all {
        if (*it).group > 0 && counts.get(&(*it).group).copied().unwrap_or(0) < 2 {
            (*it).group = 0;
        }
    }
}

/// A group number no block has
unsafe fn next_group(p: *mut CanvasPage) -> c_int {
    items(p).iter().fold(0, |m, &it| m.max((*it).group)) + 1
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_selected_movable(p: *mut CanvasPage) -> *mut GPtrArray {
    let a = canvas_page_selected_unlocked(p);
    // A group with a locked block stays where it is, all of it
    let held: HashSet<c_int> =
        items(p).iter().filter(|&&it| (*it).locked != 0 && (*it).group > 0).map(|&it| (*it).group).collect();
    let mut i = (*a).len;
    while i > 0 {
        let it = ptr_index::<CanvasItem>(a, i - 1);
        if (*it).group > 0 && held.contains(&(*it).group) {
            gl::g_ptr_array_remove_index(a.cast(), i - 1);
        }
        i -= 1;
    }
    a
}

/// # Safety
/// `p` a page with its widgets, `it` NULL or an item.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_select_alone(p: *mut CanvasPage, it: *mut CanvasItem) {
    canvas_page_selection_clear(p);
    if it.is_null() || (*it).group <= 0 {
        return;
    }
    set_add(p, it);
    select_whole_groups(p);
}

/// Boxes the selected blocks align as: a group counts once
unsafe fn align_units(sel: &[*mut CanvasItem]) -> c_uint {
    let mut n = 0;
    for (i, &it) in sel.iter().enumerate() {
        let seen = (*it).group > 0 && sel[..i].iter().any(|&o| (*o).group == (*it).group);
        if !seen {
            n += 1;
        }
    }
    n
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_can_group(p: *mut CanvasPage) -> Gboolean {
    let a = canvas_page_selected(p);
    let sel = ptrs(a);
    gl::g_ptr_array_unref(a.cast());
    sel.iter().skip(1).any(|&b| (*sel[0]).group <= 0 || (*b).group != (*sel[0]).group) as Gboolean
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_can_ungroup(p: *mut CanvasPage) -> Gboolean {
    let a = canvas_page_selected(p);
    let sel = ptrs(a);
    gl::g_ptr_array_unref(a.cast());
    sel.iter().any(|&it| (*it).group > 0) as Gboolean
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_group_selected(p: *mut CanvasPage) {
    if canvas_page_can_group(p) == 0 {
        return;
    }
    let a = canvas_page_selected(p);
    canvas_page_remember(p);
    let group = next_group(p);
    for it in ptrs(a) {
        (*it).group = group;
        set_add(p, it);
    }
    gl::g_ptr_array_unref(a.cast());
    canvas_page_schedule_save(p);
    canvas_page_update_props(p);
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_ungroup_selected(p: *mut CanvasPage) {
    if canvas_page_can_ungroup(p) == 0 {
        return;
    }
    let a = canvas_page_selected(p);
    canvas_page_remember(p);
    // The blocks stay selected, each on its own now
    let sel = ptrs(a);
    for &it in &sel {
        (*it).group = 0;
        if sel.len() > 1 {
            set_add(p, it);
        }
    }
    gl::g_ptr_array_unref(a.cast());
    canvas_page_schedule_save(p);
    canvas_page_update_props(p);
}

/// # Safety
/// `p` a page with its widgets, `it` NULL or an item.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_select_toggle(p: *mut CanvasPage, it: *mut CanvasItem) {
    if it.is_null() {
        return;
    }
    let current = canvas_page_current_item(p);
    let members = group_of(p, it);
    if canvas_page_is_selected(p, it) == 0 {
        set_add(p, current);
        for &m in &members {
            set_add(p, m);
        }
        canvas_item_select(it);
        canvas_page_update_props(p);
        return;
    }
    // A block of a group: the whole group goes
    for &m in &members {
        set_remove(p, m);
    }
    let had_current = !current.is_null() && members.contains(&current);
    if !had_current {
        canvas_page_update_props(p);
        return;
    }
    // The focused block left the selection: focus another one
    clear_last_focus(p);
    let n = (*(*p).selection).len;
    if n > 0 {
        canvas_item_select(canvas_item_of(ptr_index::<Widget>((*p).selection, n - 1)));
    } else {
        let root = gtk::gtk_widget_get_root((*p).surface);
        if !root.is_null() {
            gtk::gtk_root_set_focus(root, (*p).surface);
        }
    }
}

/// # Safety
/// `it` an item with its frame; the outputs are valid.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_item_box(it: *mut CanvasItem, x: *mut c_int, y: *mut c_int, w: *mut c_int,
                                              h: *mut c_int) {
    *x = (*it).x;
    *y = (*it).y;
    *w = (*it).w.max(gtk::gtk_widget_get_width((*it).frame));
    *h = (*it).h.max(gtk::gtk_widget_get_height((*it).frame));
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_select_box(p: *mut CanvasPage, x: c_int, y: c_int, w: c_int, h: c_int,
                                                extend: Gboolean) {
    if extend != 0 {
        set_add(p, canvas_page_current_item(p));
    } else {
        canvas_page_selection_clear(p);
    }
    let mut last = null_mut();
    for it in items(p) {
        if (*it).locked != 0 {
            continue; // a band does not take locked blocks
        }
        let mut b = CanvasRect { x: 0, y: 0, w: 0, h: 0 };
        canvas_item_bounds(it, &mut b);
        if b.x >= x && b.y >= y && b.x + b.w <= x + w && b.y + b.h <= y + h {
            set_add(p, it);
            last = it;
        }
    }
    select_whole_groups(p);
    // Focus the top block, so the keys act on the selection
    let n = (*(*p).selection).len;
    if !last.is_null() {
        canvas_item_select(last);
    } else if n > 0 {
        canvas_item_select(canvas_item_of(ptr_index::<Widget>((*p).selection, n - 1)));
    }
    canvas_page_update_props(p);
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_select_all(p: *mut CanvasPage) {
    canvas_page_selection_clear(p);
    let mut last = null_mut();
    for it in items(p) {
        if (*it).locked != 0 {
            continue;
        }
        set_add(p, it);
        last = it;
    }
    // Focus the top block, so the keys act on the selection
    if !last.is_null() {
        canvas_item_select(last);
    }
    canvas_page_update_props(p);
}

/// # Safety
/// `p` a page with its widgets, `f` NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_focus_changed(p: *mut CanvasPage, f: *mut Widget) {
    if f.is_null() || gtk::gtk_widget_is_ancestor(f, (*p).surface) == 0 {
        return;
    }
    let it = canvas_item_of(f);
    if it.is_null() || in_set(p, it) {
        return;
    }
    canvas_page_selection_clear(p);
    // A block of a group: the whole group is selected
    if (*it).group > 0 {
        set_add(p, it);
        select_whole_groups(p);
    }
}

// --- Changes and saving ----------------------------------------------------

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_update_extent(p: *mut CanvasPage) {
    // After any change: the bound arrows follow their blocks
    canvas_bind_follow((*p).surface);
    let (mut w, mut h) = (0, 0);
    for it in items(p) {
        let mut b = CanvasRect { x: 0, y: 0, w: 0, h: 0 };
        canvas_item_bounds(it, &mut b);
        w = w.max(b.x + b.w);
        h = h.max(b.y + b.h);
    }
    gtk::gtk_widget_set_size_request((*p).surface, w + PAGE_MARGIN, h + PAGE_MARGIN);
}

/// Page state, as page.xml (free it)
///
/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_state(p: *mut CanvasPage) -> *mut c_char {
    let doc = canvas_items_to_doc((*p).surface);
    let xml = canvas_doc_to_xml(doc);
    canvas_doc_free(doc);
    xml
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_remember(p: *mut CanvasPage) {
    if (*p).loading != 0 || (*p).dir.is_null() {
        return;
    }
    let state = canvas_page_state(p);
    canvas_history_push((*p).history, state);
    gl::g_free(state.cast());
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_save_now(p: *mut CanvasPage) -> Gboolean {
    if (*p).save_source != 0 {
        gl::g_source_remove((*p).save_source);
        (*p).save_source = 0;
    }
    if (*p).dirty == 0 || (*p).dir.is_null() || (*p).closed != 0 {
        return TRUE;
    }
    let doc = canvas_items_to_doc((*p).surface);
    let mut error: *mut gl::GError = null_mut();
    let saved = canvas_doc_save(doc, (*p).dir, (&mut error as *mut *mut gl::GError).cast());
    canvas_doc_free(doc);
    if saved == 0 {
        g_log(null(), LOG_LEVEL_WARNING, c"canvas: cannot save %s: %s".as_ptr(), (*p).dir, error_message(error));
        clear_error(&mut error);
        return FALSE;
    }
    (*p).dirty = FALSE;
    canvas_page_update_extent(p);
    // The preview of this note shows the saved page (the file watcher only
    // sees the note's folder, not page.xml in it)
    let row = if (*p).app.is_null() { null_mut() } else { tree_nav_selected((*p).app) };
    if !row.is_null() && gl::g_strcmp0((*row).path, (*p).dir) == 0 {
        app_emit((*p).app, APP_EVENT_PREVIEW_STALE);
    }
    TRUE
}

unsafe extern "C" fn on_save_timeout(data: gl::gpointer) -> gl::gboolean {
    let p = data as *mut CanvasPage;
    (*p).save_source = 0;
    canvas_page_save_now(p);
    gl::G_SOURCE_REMOVE
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_schedule_save(p: *mut CanvasPage) {
    if (*p).loading != 0 || (*p).dir.is_null() {
        return;
    }
    (*p).dirty = TRUE;
    if (*p).save_source != 0 {
        gl::g_source_remove((*p).save_source);
    }
    (*p).save_source = gl::g_timeout_add(SAVE_DELAY_MS, Some(on_save_timeout), p.cast());
}

/// Delete the pictures no block uses, once the history is dropped
///
/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_prune_media(p: *mut CanvasPage) {
    if (*p).dir.is_null() || (*p).closed != 0 {
        return;
    }
    let doc = canvas_items_to_doc((*p).surface);
    canvas_doc_prune_media(doc, (*p).dir);
    canvas_doc_free(doc);
}

/// Text typed or a table cell edited: their own widgets undo it
unsafe extern "C" fn on_item_changed_notify(p: *mut CanvasPage) {
    if (*p).loading == 0 {
        canvas_history_clear_redo((*p).history);
    }
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
}

/// The id after the highest one on the page
unsafe fn next_id(p: *mut CanvasPage) -> c_int {
    items(p).iter().fold(0, |m, &it| m.max((*it).id)) + 1
}

/// The cursor moved or the text changed in a text box (after its own
/// handlers, which clear the pending styles)
unsafe extern "C" fn on_text_moved(_buffer: *mut gtk::GtkTextBuffer, data: *mut c_void) {
    let p = gobject::g_object_get_data(data.cast(), CANVAS_PAGE_KEY.as_ptr()) as *mut CanvasPage;
    if !p.is_null() && (*p).closed == 0 {
        canvas_page_update_format(p);
    }
}

unsafe extern "C" fn on_text_mark_set(buffer: *mut gtk::GtkTextBuffer, _location: *const gtk::GtkTextIter,
                                      mark: *mut gtk::GtkTextMark, data: *mut c_void) {
    if mark == gtk::gtk_text_buffer_get_insert(buffer) || mark == gtk::gtk_text_buffer_get_selection_bound(buffer) {
        on_text_moved(buffer, data);
    }
}

unsafe extern "C" fn on_text_tag(buffer: *mut gtk::GtkTextBuffer, _tag: *mut gtk::GtkTextTag,
                                 _s: *const gtk::GtkTextIter, _e: *const gtk::GtkTextIter, data: *mut c_void) {
    on_text_moved(buffer, data);
}

unsafe fn connect_object<F: Copy>(object: *mut c_void, signal: &CStr, handler: F, gobj: *mut c_void) {
    assert!(std::mem::size_of::<F>() == std::mem::size_of::<unsafe extern "C" fn()>());
    let h = std::mem::transmute_copy::<F, unsafe extern "C" fn()>(&handler);
    gobject::g_signal_connect_object(object.cast(), signal.as_ptr(), Some(h), gobj.cast(), gobject::G_CONNECT_AFTER);
}

/// A block of the note (loading), or a new one: given a new id
unsafe fn add_item(p: *mut CanvasPage, b: *const CanvasBlock) -> *mut CanvasItem {
    let id = if (*p).loading != 0 { 0 } else { next_id(p) };
    let it = canvas_item_add(p, (*p).surface, (*p).dir, b, Some(on_item_changed_notify), (*p).loading);
    if !it.is_null() && id > 0 {
        (*it).id = id;
    }
    if !it.is_null() && (*it).kind == CANVAS_BLOCK_TEXT {
        let buf: *mut c_void = (*it).buffer.cast();
        let root: *mut c_void = (*p).root.cast();
        type Mark = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *const gtk::GtkTextIter, *mut gtk::GtkTextMark,
                                         *mut c_void);
        type Moved = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut c_void);
        type Tag = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut gtk::GtkTextTag, *const gtk::GtkTextIter,
                                        *const gtk::GtkTextIter, *mut c_void);
        connect_object(buf, c"mark-set", on_text_mark_set as Mark, root);
        connect_object(buf, c"changed", on_text_moved as Moved, root);
        connect_object(buf, c"apply-tag", on_text_tag as Tag, root);
        connect_object(buf, c"remove-tag", on_text_tag as Tag, root);
    }
    it
}

unsafe fn clear_surface(p: *mut CanvasPage) {
    canvas_rotate_hide((*p).rotate.cast());
    canvas_page_selection_clear(p);
    clear_last_focus(p);
    (*p).band = null_mut();
    (*p).band_pending = FALSE;
    loop {
        let c = gtk::gtk_widget_get_first_child((*p).surface);
        if c.is_null() {
            break;
        }
        gtk::gtk_fixed_remove((*p).surface.cast(), c);
    }
}

unsafe fn add_blocks(p: *mut CanvasPage, doc: *mut CanvasDoc) {
    if doc.is_null() {
        return;
    }
    for i in 0..(*(*doc).blocks).len {
        add_item(p, ptr_index::<CanvasBlock>((*doc).blocks, i));
    }
}

/// # Safety
/// `p` a page with its widgets; `dir` a note folder; `title` NULL or text.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_load(p: *mut CanvasPage, dir: *const c_char, title: *const c_char) {
    canvas_page_save_now(p);
    canvas_page_prune_media(p);
    canvas_history_clear((*p).history);
    (*p).generation = (*p).generation.wrapping_add(1);
    (*p).loading = TRUE;
    clear_surface(p);
    gl::g_free((*p).dir.cast());
    (*p).dir = gl::g_strdup(dir);
    gtk::gtk_label_set_text((*p).title.cast(), if title.is_null() { c"".as_ptr() } else { title });

    let mut error: *mut gl::GError = null_mut();
    let doc = canvas_doc_load(dir, (&mut error as *mut *mut gl::GError).cast());
    if doc.is_null() {
        g_log(null(), LOG_LEVEL_WARNING, c"canvas: cannot read %s: %s".as_ptr(), dir, error_message(error));
    }
    clear_error(&mut error);
    add_blocks(p, doc);
    if !doc.is_null() {
        canvas_doc_free(doc);
    }
    (*p).loading = FALSE;
    (*p).dirty = FALSE;
    canvas_page_update_extent(p);
    canvas_viewport_reset((*p).viewport);
    canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
}

/// Put the page back in a state from the history (state freed)
unsafe fn restore(p: *mut CanvasPage, state: *mut c_char) {
    if state.is_null() {
        return;
    }
    let mut error: *mut gl::GError = null_mut();
    let doc = canvas_doc_parse(state, -1, (&mut error as *mut *mut gl::GError).cast());
    gl::g_free(state.cast());
    if doc.is_null() {
        g_log(null(), LOG_LEVEL_WARNING, c"canvas: cannot restore the page: %s".as_ptr(), error_message(error));
        clear_error(&mut error);
        return;
    }
    clear_error(&mut error);
    (*p).loading = TRUE;
    clear_surface(p);
    add_blocks(p, doc);
    canvas_doc_free(doc);
    (*p).loading = FALSE;
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
    canvas_page_deselect(p);
    canvas_page_update_props(p);
}

/// Ctrl+Z (redo FALSE) / Ctrl+Shift+Z (TRUE)
///
/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_undo(p: *mut CanvasPage, redo: Gboolean) {
    if !(*p).drag_item.is_null() || !(*p).draw_item.is_null() || (*p).erasing != 0 || !(*p).band.is_null() {
        return;
    }
    let can = if redo != 0 { canvas_history_can_redo((*p).history) } else { canvas_history_can_undo((*p).history) };
    if can == 0 {
        return;
    }
    let now = canvas_page_state(p);
    restore(p, if redo != 0 { canvas_history_redo((*p).history, now) } else { canvas_history_undo((*p).history, now) });
    gl::g_free(now.cast());
}

// --- Blocks ----------------------------------------------------------------

/// # Safety
/// `it` an item on its page.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_remove_item(it: *mut CanvasItem) {
    let p = (*it).page;
    canvas_page_remember(p);
    set_remove(p, it);
    canvas_bind_forget((*p).surface, (*it).id);
    gtk::gtk_fixed_remove((*p).surface.cast(), (*it).frame);
    prune_groups(p);
    canvas_page_schedule_save(p);
}

/// The selected blocks as a document (free it), in drawing order
///
/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_selected_doc(p: *mut CanvasPage) -> *mut CanvasDoc {
    let a = canvas_page_selected(p);
    let sel = ptrs(a);
    let all = canvas_items_to_doc((*p).surface);
    let doc = canvas_doc_new();
    // The blocks of the page document, taken in its order
    let mut i = 0;
    while i < (*(*all).blocks).len {
        let b = ptr_index::<CanvasBlock>((*all).blocks, i);
        if sel.iter().any(|&it| (*it).id == (*b).id) {
            gl::g_ptr_array_add((*doc).blocks.cast(), gl::g_ptr_array_steal_index((*all).blocks.cast(), i));
        } else {
            i += 1;
        }
    }
    canvas_doc_free(all);
    gl::g_ptr_array_unref(a.cast());
    doc
}

/// A picture of the note in from_dir copied into this one: the new src
/// (free it), or NULL if it cannot be copied
unsafe fn copy_picture(p: *mut CanvasPage, from_dir: *const c_char, src: *const c_char) -> *mut c_char {
    let dot = libc::strrchr(src, b'.' as c_int);
    let ext = if dot.is_null() { c"png".as_ptr() } else { dot.add(1).cast_const() };
    let mut dest_src = canvas_doc_new_media_path((*p).dir, ext);
    let from = gl::g_build_filename(from_dir, src, null::<c_char>());
    let to = gl::g_build_filename((*p).dir, dest_src, null::<c_char>());
    let media = gl::g_path_get_dirname(to);
    gl::g_mkdir_with_parents(media, 0o755);
    let a = gio::g_file_new_for_path(from);
    let b = gio::g_file_new_for_path(to);
    let mut error: *mut gl::GError = null_mut();
    if gio::g_file_copy(a, b, gio::G_FILE_COPY_NONE, null_mut(), None, null_mut(), &mut error) == 0 {
        g_log(null(), LOG_LEVEL_WARNING, c"canvas: cannot copy the picture %s: %s".as_ptr(), from,
              error_message(error));
        gl::g_free(dest_src.cast());
        dest_src = null_mut();
    }
    clear_error(&mut error);
    gobject::g_object_unref(a.cast());
    gobject::g_object_unref(b.cast());
    gl::g_free(media.cast());
    gl::g_free(to.cast());
    gl::g_free(from.cast());
    dest_src
}

/// Add copies of the blocks of doc, moved by (dx, dy), and select them;
/// returns how many
///
/// # Safety
/// `p` a page with its widgets, `doc` NULL or a document, `from_dir` NULL
/// or a folder.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_add_copies(p: *mut CanvasPage, doc: *mut CanvasDoc, dx: c_int, dy: c_int,
                                                from_dir: *const c_char) -> c_uint {
    if (*p).dir.is_null() || doc.is_null() || (*(*doc).blocks).len == 0 {
        return 0;
    }
    let other_note = !from_dir.is_null() && gl::g_strcmp0(from_dir, (*p).dir) != 0;
    canvas_page_remember(p);
    canvas_page_selection_clear(p);
    let mut ids: HashMap<c_int, c_int> = HashMap::new(); // old id -> new id
    let mut added = Vec::new();
    for i in 0..(*(*doc).blocks).len {
        let b = ptr_index::<CanvasBlock>((*doc).blocks, i);
        if (*b).kind == CANVAS_BLOCK_IMAGE && other_note {
            let src = copy_picture(p, from_dir, (*b).src);
            if src.is_null() {
                continue;
            }
            gl::g_free((*b).src.cast());
            (*b).src = src;
        }
        (*b).x = ((*b).x + dx).max(0);
        (*b).y = ((*b).y + dy).max(0);
        let it = add_item(p, b);
        if it.is_null() {
            continue;
        }
        ids.insert((*b).id, (*it).id);
        added.push(it);
    }
    // Lines keep only the bindings to blocks copied with them; the copies
    // of a group make a new group (numbered above every group on the page,
    // so above the old numbers too)
    let mut groups: HashMap<c_int, c_int> = HashMap::new(); // old group -> new group
    let mut group = 0;
    for &it in &added {
        (*it).start_id = ids.get(&(*it).start_id).copied().unwrap_or(0);
        (*it).end_id = ids.get(&(*it).end_id).copied().unwrap_or(0);
        if (*it).group > 0 {
            let mut to = groups.get(&(*it).group).copied().unwrap_or(0);
            if to == 0 {
                if group == 0 {
                    group = next_group(p);
                }
                to = group;
                group += 1;
                groups.insert((*it).group, to);
            }
            (*it).group = to;
        }
        set_add(p, it);
    }
    prune_groups(p);
    if let Some(&last) = added.last() {
        canvas_item_select(last);
    }
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
    added.len() as c_uint
}

/// Delete: every selected block not locked
///
/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_remove_selected(p: *mut CanvasPage) {
    let a = canvas_page_selected_unlocked(p);
    let sel = ptrs(a);
    gl::g_ptr_array_unref(a.cast());
    if sel.is_empty() {
        return;
    }
    canvas_page_remember(p);
    canvas_page_selection_clear(p);
    for &it in &sel {
        canvas_bind_forget((*p).surface, (*it).id);
        gtk::gtk_fixed_remove((*p).surface.cast(), (*it).frame);
    }
    prune_groups(p);
    canvas_page_deselect(p);
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
}

/// The next (step 1) or previous (-1) block on the page after w
unsafe fn sibling_block(mut w: *mut Widget, step: c_int) -> *mut Widget {
    loop {
        w = if step > 0 { gtk::gtk_widget_get_next_sibling(w) } else { gtk::gtk_widget_get_prev_sibling(w) };
        if w.is_null() || !canvas_item_of(w).is_null() {
            return w;
        }
    }
}

/// Drawing order of the selected blocks: 2 to the front, 1 one step up, -1
/// one step down, -2 to the back
///
/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_reorder_selected(p: *mut CanvasPage, where_: c_int) {
    let a = canvas_page_selected(p);
    let sel = ptrs(a);
    gl::g_ptr_array_unref(a.cast());
    if !sel.is_empty() {
        canvas_page_remember(p);
    }
    let n = sel.len();
    for k in 0..n {
        // Going up: the top block first, so each one can pass the next
        let it = sel[if where_ > 0 { n - 1 - k } else { k }];
        let f = (*it).frame;
        if where_ == 2 {
            // After the blocks above it moved to the front
            let before = if k == 0 { null_mut() } else { (*sel[n - k]).frame };
            gtk::gtk_widget_insert_before(f, (*p).surface, before);
        } else if where_ == -2 {
            let after = if k == 0 { null_mut() } else { (*sel[k - 1]).frame };
            gtk::gtk_widget_insert_after(f, (*p).surface, after);
        } else {
            let s = sibling_block(f, where_);
            if s.is_null() || canvas_page_is_selected(p, canvas_item_of(s)) != 0 {
                continue;
            }
            if where_ > 0 {
                gtk::gtk_widget_insert_after(f, (*p).surface, s);
            } else {
                gtk::gtk_widget_insert_before(f, (*p).surface, s);
            }
        }
    }
    canvas_page_schedule_save(p);
}

/// The arrows on a selected block
///
/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_move_selected(p: *mut CanvasPage, mut dx: c_int, mut dy: c_int) {
    let a = canvas_page_selected_movable(p);
    let sel = ptrs(a);
    if !sel.is_empty() {
        canvas_page_remember(p);
    }
    // The blocks keep their places relative to each other at the page edge
    for &it in &sel {
        dx = dx.max(-(*it).x);
        dy = dy.max(-(*it).y);
    }
    for &it in &sel {
        (*it).x += dx;
        (*it).y += dy;
        canvas_item_place(it);
    }
    canvas_bind_release(a);
    gl::g_ptr_array_unref(a.cast());
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
}

/// Where a new block goes: the pointer (at_pointer), below the selection,
/// or the view corner
///
/// # Safety
/// `p` a page with its widgets; `x`, `y` valid.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_new_position(p: *mut CanvasPage, at_pointer: Gboolean, x: *mut c_int,
                                                  y: *mut c_int) {
    let sel = canvas_page_focused_item(p);
    if at_pointer != 0 && (*p).pointer_in != 0 {
        *x = (*p).pointer_x as c_int;
        *y = (*p).pointer_y as c_int;
    } else if !sel.is_null() {
        *x = (*sel).x;
        *y = (*sel).y + (*sel).h.max(gtk::gtk_widget_get_height((*sel).frame)) + CANVAS_NEW_OFFSET;
    } else {
        canvas_viewport_origin((*p).viewport, x, y);
        *x += CANVAS_NEW_OFFSET;
        *y += CANVAS_NEW_OFFSET;
    }
}

/// A new block (from a temporary document) added to the page
unsafe fn add_new(p: *mut CanvasPage, b: *const CanvasBlock) -> *mut CanvasItem {
    let it = add_item(p, b);
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
    it
}

/// # Safety
/// `p` a page with its widgets, `text` UTF-8.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_new_text_box(p: *mut CanvasPage, x: c_int, y: c_int, text: *const c_char)
                                                  -> *mut CanvasItem {
    canvas_page_remember(p);
    let tmp = canvas_doc_new();
    let it = add_new(p, canvas_doc_add_text(tmp, x, y, 0, text));
    canvas_doc_free(tmp);
    canvas_item_edit(it);
    it
}

/// # Safety
/// `it` an item, `style` valid.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_apply_style(it: *mut CanvasItem, style: *const CanvasShapeStyle) {
    gl::g_free((*it).stroke_color.cast());
    (*it).stroke_color = gl::g_strdup((*style).stroke_color);
    (*it).fill_style = (*style).fill;
    (*it).stroke_width = (*style).stroke_width;
    (*it).rough = (*style).rough;
    if !(*it).content.is_null() {
        gtk::gtk_widget_queue_draw((*it).content);
    }
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_new_shape(p: *mut CanvasPage, x: c_int, y: c_int, w: c_int, h: c_int,
                                               shape_type: c_int) -> *mut CanvasItem {
    canvas_page_remember(p);
    let tmp = canvas_doc_new();
    let it = add_item(p, canvas_doc_add_shape(tmp, x, y, w, h, shape_type));
    canvas_doc_free(tmp);
    canvas_page_apply_style(it, &(*p).style);
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
    canvas_item_select(it);
    it
}

/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_new_table(p: *mut CanvasPage, x: c_int, y: c_int, rows: c_int, cols: c_int)
                                               -> *mut CanvasItem {
    canvas_page_remember(p);
    let tmp = canvas_doc_new();
    let it = add_new(p, canvas_doc_add_table(tmp, x, y, rows, cols));
    canvas_doc_free(tmp);
    canvas_item_select(it);
    it
}

/// # Safety
/// `p` a page with its widgets, `src` a path in the note.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_new_picture(p: *mut CanvasPage, src: *const c_char, x: c_int, y: c_int,
                                                 mut width: c_int, mut height: c_int) -> *mut CanvasItem {
    if width <= 0 || height <= 0 {
        return null_mut();
    }
    if width > MAX_NEW_IMAGE_WIDTH {
        height = (height as f64 * MAX_NEW_IMAGE_WIDTH as f64 / width as f64) as c_int;
        width = MAX_NEW_IMAGE_WIDTH;
    }
    canvas_page_remember(p);
    let tmp = canvas_doc_new();
    let it = add_new(p, canvas_doc_add_image(tmp, x, y, width, height, src));
    canvas_doc_free(tmp);
    canvas_item_select(it);
    it
}

/// user_data: a reference on the picture's frame, so the item stays alive
/// while the dialog is open; ignored if the picture left the page meanwhile
unsafe extern "C" fn on_crop_applied(x: f64, y: f64, w: f64, h: f64, user_data: *mut c_void) {
    let frame = user_data as *mut Widget;
    let it = canvas_item_of(frame);
    if it.is_null() || gtk::gtk_widget_get_parent(frame).is_null() {
        return;
    }
    canvas_page_remember((*it).page);
    (*it).crop_x = x;
    (*it).crop_y = y;
    (*it).crop_w = w;
    (*it).crop_h = h;
    gtk::gtk_widget_queue_draw((*it).content);
    canvas_page_update_extent((*it).page);
    canvas_page_schedule_save((*it).page);
}

/// # Safety
/// `p` a page with its widgets, `it` NULL or an item.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_open_crop(p: *mut CanvasPage, it: *mut CanvasItem) {
    if it.is_null() || (*it).kind != CANVAS_BLOCK_IMAGE || (*it).src.is_null() || (*p).dir.is_null() {
        return;
    }
    let root = gtk::gtk_widget_get_root((*p).root);
    if root.is_null() {
        return;
    }
    let full = gl::g_build_filename((*p).dir, (*it).src, null::<c_char>());
    canvas_crop_dialog_show(root.cast(), full, (*it).crop_x, (*it).crop_y, (*it).crop_w, (*it).crop_h,
                            Some(on_crop_applied), gobject::g_object_ref((*it).frame.cast()).cast(),
                            Some(unref_object));
    gl::g_free(full.cast());
}

// --- Tool and properties ---------------------------------------------------

fn closed_shape(shape_type: c_int) -> bool {
    shape_type != CANVAS_SHAPE_LINE && shape_type != CANVAS_SHAPE_ARROW && shape_type != CANVAS_SHAPE_FREEHAND
}

/// The format bar shows the styles at the cursor of the current text box
///
/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_update_format(p: *mut CanvasPage) {
    let it = canvas_page_current_item(p);
    if it.is_null() || (*it).kind != CANVAS_BLOCK_TEXT || (*it).buffer.is_null() {
        return;
    }
    canvas_format_bar_set_styles((*p).format_bar.cast(), canvas_text_active_styles((*it).buffer, (*it).pending));
    canvas_format_bar_set_centered((*p).format_bar.cast(), canvas_item_centered(it));
}

/// The panel shows the style of the next shapes while drawing, or of the
/// current shape; the format bar floats above the current text box, the
/// table bar above the current table
///
/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_update_props(p: *mut CanvasPage) {
    if (*p).props.is_null() {
        return;
    }
    let it = if (*p).tool == CANVAS_TOOL_SELECT { canvas_page_current_item(p) } else { null_mut() };
    let text = !it.is_null() && (*it).kind == CANVAS_BLOCK_TEXT;
    canvas_format_bar_show_for((*p).format_bar.cast(), if text { (*it).frame } else { null_mut() });
    canvas_page_update_format(p);
    let table = !it.is_null() && (*it).kind == CANVAS_BLOCK_TABLE;
    canvas_table_bar_show_for((*p).table_bar.cast(), if table { (*it).frame } else { null_mut() },
                              if table { (*it).content } else { null_mut() });
    canvas_rotate_update((*p).rotate.cast());
    if canvas_tool_draws((*p).tool) != 0 {
        canvas_props_show_shape((*p).props.cast(), &(*p).style, closed_shape(canvas_tool_shape((*p).tool)) as Gboolean);
    } else if !it.is_null() && (*it).kind == CANVAS_BLOCK_SHAPE {
        let style = CanvasShapeStyle { stroke_color: (*it).stroke_color, fill: (*it).fill_style,
                                       stroke_width: (*it).stroke_width, rough: (*it).rough };
        canvas_props_show_shape((*p).props.cast(), &style, closed_shape((*it).shape_type) as Gboolean);
    } else {
        canvas_props_hide_shape((*p).props.cast());
    }
    // Actions on the selection: not while a block is edited (its text or
    // label has the focus), unless others are selected with it
    let mut sel = CanvasPropsSelection::default();
    if !it.is_null() && ((*p).last_focus == (*it).frame || (*(*p).selection).len > 1) {
        let a = canvas_page_selected(p);
        let all = ptrs(a);
        sel.selected = all.len() as c_uint;
        sel.locked = (!all.is_empty() && all.iter().all(|&o| (*o).locked != 0)) as Gboolean;
        let m = canvas_page_selected_movable(p);
        sel.movable = align_units(&ptrs(m));
        gl::g_ptr_array_unref(m.cast());
        sel.picture = (all.len() == 1 && (*it).kind == CANVAS_BLOCK_IMAGE) as Gboolean;
        sel.groupable = canvas_page_can_group(p);
        sel.grouped = canvas_page_can_ungroup(p);
        gl::g_ptr_array_unref(a.cast());
    }
    canvas_props_show_selection((*p).props.cast(), &sel);
    // Room right of the page for the panel, with its margin on each side
    let panel = canvas_props_get_widget((*p).props.cast());
    if gtk::gtk_widget_get_visible(panel) != 0 {
        let mut nat = 0;
        gtk::gtk_widget_measure(panel, gtk::GTK_ORIENTATION_HORIZONTAL, -1, null_mut(), &mut nat, null_mut(),
                                null_mut());
        canvas_viewport_reserve_right((*p).viewport, nat + 2 * gtk::gtk_widget_get_margin_end(panel));
    }
}

/// Tool, and the panel (shape style) or the format bar (text) showing what
/// it can change
///
/// # Safety
/// `p` a page with its widgets.
#[no_mangle]
pub unsafe extern "C" fn canvas_page_set_tool(p: *mut CanvasPage, tool: CanvasTool) {
    (*p).tool = tool;
    canvas_toolbar_set_tool((*p).toolbar.cast(), tool);
    let cursor: *const c_char =
        if canvas_tool_draws(tool) != 0 || tool == CANVAS_TOOL_ERASER || tool == CANVAS_TOOL_TABLE {
            c"crosshair".as_ptr()
        } else if tool == CANVAS_TOOL_TEXT {
            c"text".as_ptr()
        } else {
            null()
        };
    gtk::gtk_widget_set_cursor_from_name((*p).surface, cursor);
    canvas_page_update_props(p);
}
