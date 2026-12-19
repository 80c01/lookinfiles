//! The Canvas tabs of the editor area (canvas/canvas_view.rs): its
//! widgets, the tool bar and panel actions, and the public API. The core is
//! in canvas_page.rs, the keys in canvas_keys.rs, the pointer in
//! canvas_drag.rs.
//!
//! Written on the C API of GTK, as the C was.

use crate::canvas::canvas_bind::canvas_bind_release;
use crate::canvas::canvas_doc::canvas_doc_export_path;
use crate::canvas::canvas_drag::canvas_drag_attach;
use crate::canvas::canvas_export::canvas_export_picture;
use crate::canvas::canvas_format_bar::CanvasFormatBar;
use crate::canvas::canvas_geometry::{canvas_align_grouped, CanvasRect};
use crate::canvas::canvas_item::{canvas_item_centered, canvas_item_clear_text_selection, canvas_item_of,
                                 canvas_item_place, canvas_item_select, canvas_item_set_centered,
                                 canvas_item_set_dir};
use crate::canvas::canvas_keys::{canvas_keys_attach, canvas_keys_zoom_step};
use crate::canvas::canvas_menu::canvas_menu_attach;
use crate::canvas::canvas_page::*;
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_rotate::canvas_rotate_new;
use crate::canvas::canvas_table::{canvas_table_widget_apply, canvas_table_widget_can};
use crate::canvas::canvas_table_bar::CanvasTableBar;
use crate::canvas::canvas_text::{canvas_text_apply_preset, canvas_text_indent, canvas_text_insert_list,
                                 canvas_text_toggle_checkbox, canvas_text_toggle_style};
use crate::canvas::canvas_toolbar::canvas_tool_draws;
use crate::canvas::canvas_viewport::CanvasViewport;
use crate::editor::editor_notebooks::{editor_add_page_like_file, editor_remove_page};
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::core::app_events::app_notice;
use crate::core::app_types::{AppData, VirtualLayout};
use crate::gettext::{tr, tr_static};
use crate::glib::Gboolean;
use crate::gtk_glue::adopt;
use crate::theme::icons::icon_label_new;
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::object::ObjectType;
use gtk4::prelude::*;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;

extern "C" {
    fn g_strdup_printf(format: *const c_char, ...) -> *mut c_char;
}

const TAB_TEXT_KEY: &CStr = c"canvas-tab-text";
const TAB_MAX_CHARS: c_int = 24;

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

/// The free function of an array of widgets it holds a reference on
unsafe extern "C" fn unref_object(o: gl::gpointer) {
    gobject::g_object_unref(o.cast());
}

/// The style of the Canvas page, added once
pub extern "C" fn canvas_view_ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    let css = concat!(
        ".canvas-page { background-color: @bg_view; }",
        ".canvas-page .canvas-statusbar { padding: 0 4px 0 12px; color: @fg_muted;",
        " background-color: @bg_bar; border-top: 1px solid @border; font-size: @size_bar; }",
        ".canvas-page .canvas-statusbar button { padding: 0 8px; min-height: 0; }",
        ".canvas-surface { background-color: @bg_view; }",
        ".canvas-block { border: 1px solid transparent; border-radius: 4px; }",
        ".canvas-block:hover { border-color: @border; }",
        ".canvas-block:focus-within { border-color: @border_strong; }",
        ".canvas-block:focus { border-color: @focus_ring; box-shadow: 0 0 0 1px @focus_ring; }",
        ".canvas-block.canvas-selected { border-color: @focus_ring; }",
        ".canvas-band { border: 1px solid @focus_ring; background-color: alpha(@focus_ring, 0.08); }",
        ".canvas-grip { min-height: 8px; border-radius: 3px 3px 0 0; }",
        ".canvas-block:hover .canvas-grip, .canvas-block:focus-within .canvas-grip,",
        " .canvas-block:focus .canvas-grip { background-color: @bg_hover; }",
        ".canvas-corner { min-width: 10px; min-height: 10px; border-radius: 2px; }",
        ".canvas-block:hover .canvas-corner, .canvas-block:focus-within .canvas-corner,",
        " .canvas-block:focus .canvas-corner { background-color: @border_strong; }",
        ".canvas-block.canvas-locked .canvas-grip, .canvas-block.canvas-locked .canvas-corner",
        " { background-color: transparent; }",
        ".canvas-block.canvas-locked:focus { border-style: dashed; }",
        ".canvas-block.canvas-line:not(.canvas-locked), .canvas-block.canvas-line:not(.canvas-locked):focus",
        " { border-color: transparent; box-shadow: none; }",
        ".canvas-text, .canvas-text text { background-color: transparent; color: @fg_text;",
        " font-family: @font_ui; }",
        ".canvas-text { padding: 2px 6px 6px 6px; }",
        ".canvas-shape-label, .canvas-shape-label text { background-color: transparent;",
        " color: @fg_text; font-family: @font_ui; }",
        "\0"
    );
    // A line or an arrow shows its handles instead (canvas_line.rs)
    unsafe { theme_add_css(css.as_ptr().cast()) };
}

/// g_set_weak_pointer(&p->last_focus, f)
unsafe fn set_last_focus(p: *mut CanvasPage, f: *mut Widget) {
    if (*p).last_focus == f {
        return;
    }
    let slot = (&mut (*p).last_focus as *mut *mut Widget).cast();
    if !(*p).last_focus.is_null() {
        gobject::g_object_remove_weak_pointer((*p).last_focus.cast(), slot);
    }
    (*p).last_focus = f;
    if !f.is_null() {
        gobject::g_object_add_weak_pointer(f.cast(), slot);
    }
}

unsafe fn on_window_focus(window: *mut Widget, root: *mut Widget) {
    let p = page_of_root(root);
    if p.is_null() || (*p).closed != 0 {
        return;
    }
    let f = gtk::gtk_root_get_focus(window.cast());
    let before = canvas_page_current_item(p);
    canvas_page_focus_changed(p, f);
    if f.is_null() || gtk::gtk_widget_is_ancestor(f, (*p).root) == 0 {
        (*(*p).viewport).set_pan_key(false);
    }
    if f == (*p).surface {
        set_last_focus(p, null_mut());
    } else if !f.is_null() && gtk::gtk_widget_is_ancestor(f, (*p).surface) != 0 {
        set_last_focus(p, f);
    }
    // A click elsewhere on the page: the text selected in the block left goes too
    if !before.is_null() && before != canvas_page_current_item(p) {
        canvas_item_clear_text_selection(before);
    }
    canvas_page_update_props(p);
}

unsafe fn on_root_map(widget: *mut Widget, data: *mut c_void) {
    let p = data as *mut CanvasPage;
    let window = gtk::gtk_widget_get_root(widget);
    if (*p).focus_watched != 0 || window.is_null() {
        return;
    }
    (*p).focus_watched = TRUE;
    // Watched while the page lives (as g_signal_connect_object())
    let window: gtk4::Widget = gtk4::glib::translate::from_glib_none(window.cast::<Widget>());
    let root = crate::gtk_glue::borrow_c((*p).root);
    let root_weak = root.downgrade();
    let id = window.connect_notify_local(Some("focus-widget"), move |w, _| {
        if let Some(root) = root_weak.upgrade() {
            // SAFETY: a live window and page root
            unsafe { on_window_focus(w.as_ptr(), root.as_ptr()) };
        }
    });
    let window_weak = window.downgrade();
    let id = std::cell::Cell::new(Some(id));
    root.connect_destroy(move |_| {
        if let (Some(w), Some(id)) = (window_weak.upgrade(), id.take()) {
            w.disconnect(id);
        }
    });
}

// --- Tool bar, panel and format bar callbacks (a text change saves by itself)

unsafe fn current_text_item(p: *mut CanvasPage) -> *mut CanvasItem {
    let it = canvas_page_current_item(p);
    if !it.is_null() && (*it).kind == CANVAS_BLOCK_TEXT && (*it).buffer.is_some() {
        it
    } else {
        null_mut()
    }
}

unsafe extern "C" fn on_toolbar_tool(tool: CanvasTool, udata: *mut c_void) {
    canvas_page_set_tool(udata.cast(), tool);
}

unsafe extern "C" fn on_props_crop(udata: *mut c_void) {
    let p = udata as *mut CanvasPage;
    canvas_page_open_crop(p, canvas_page_current_item(p));
}

unsafe extern "C" fn on_format_style(style_flag: c_uint, udata: *mut c_void) {
    let it = current_text_item(udata.cast());
    if !it.is_null() {
        canvas_text_toggle_style(&(*it).buffer.clone().expect("a text box has a buffer"), Some(&mut (*it).pending), style_flag);
    }
    canvas_page_restore_focus(udata.cast());
    canvas_page_update_format(udata.cast());
}

unsafe extern "C" fn on_format_preset(preset: CanvasPreset, udata: *mut c_void) {
    let it = current_text_item(udata.cast());
    if !it.is_null() {
        canvas_text_apply_preset(&(*it).buffer.clone().expect("a text box has a buffer"), preset);
    }
    canvas_page_restore_focus(udata.cast());
}

unsafe fn on_format_list(prefix: &str, udata: *mut c_void) {
    let it = current_text_item(udata.cast());
    if !it.is_null() {
        canvas_text_insert_list(&(*it).buffer.clone().expect("a text box has a buffer"), prefix);
    }
    canvas_page_restore_focus(udata.cast());
}

unsafe extern "C" fn on_format_indent(step: c_int, udata: *mut c_void) {
    let it = current_text_item(udata.cast());
    if !it.is_null() {
        canvas_text_indent(&(*it).buffer.clone().expect("a text box has a buffer"), step);
    }
    canvas_page_restore_focus(udata.cast());
}

unsafe extern "C" fn on_format_checkbox(udata: *mut c_void) {
    let it = current_text_item(udata.cast());
    if !it.is_null() {
        canvas_text_toggle_checkbox(&(*it).buffer.clone().expect("a text box has a buffer"));
    }
    canvas_page_restore_focus(udata.cast());
}

/// Lines of the text box centred, or left-aligned again: undone with Ctrl+Z
unsafe extern "C" fn on_format_center(udata: *mut c_void) {
    let p = udata as *mut CanvasPage;
    let it = current_text_item(p);
    if !it.is_null() {
        canvas_page_remember(p);
        canvas_item_set_centered(it, (canvas_item_centered(it) == 0) as Gboolean);
        canvas_page_schedule_save(p);
    }
    canvas_page_restore_focus(p);
    canvas_page_update_format(p);
}

/// A row or column added or deleted from the table bar: undone with Ctrl+Z
unsafe extern "C" fn on_table_action(action: CanvasTableAction, udata: *mut c_void) {
    let p = udata as *mut CanvasPage;
    let it = canvas_page_current_item(p);
    if it.is_null() || (*it).kind != CANVAS_BLOCK_TABLE {
        return;
    }
    if !canvas_table_widget_can(&*crate::gtk_glue::borrow_c((*it).content), action) {
        return;
    }
    canvas_page_remember(p);
    // What the frame adds around the cells (border, resize corner)
    let extra = (gtk::gtk_widget_get_height((*it).frame) - gtk::gtk_widget_get_height((*it).content)).max(0);
    canvas_table_widget_apply(&*crate::gtk_glue::borrow_c((*it).content), action);
    if action == CANVAS_TABLE_ROW_ABOVE || action == CANVAS_TABLE_ROW_BELOW || action == CANVAS_TABLE_ROW_DELETE {
        // The frame height is a minimum: fit it to the rows left, so a
        // deleted row leaves no gap at the bottom
        let mut min_h = 0;
        gtk::gtk_widget_measure((*it).content, gtk::GTK_ORIENTATION_VERTICAL, -1, &mut min_h, null_mut(),
                                null_mut(), null_mut());
        (*it).h = (min_h + extra).max(40);
        canvas_item_place(it);
        canvas_page_update_extent(p);
    }
    canvas_page_update_props(p);
}

/// A style picked in the panel: for the next shapes, and the selected ones
unsafe fn on_props_shape_style(style: *const CanvasShapeStyle, p: *mut CanvasPage) {
    (*p).style = *style;
    if canvas_tool_draws((*p).tool) != 0 {
        return;
    }
    let a = canvas_page_selected(p);
    let mut changed = false;
    for it in a {
        if (*it).kind != CANVAS_BLOCK_SHAPE {
            continue;
        }
        if !changed {
            canvas_page_remember(p);
        }
        changed = true;
        canvas_page_apply_style(it, style);
    }
    if changed {
        canvas_page_schedule_save(p);
    }
    canvas_page_restore_focus(p);
}

unsafe extern "C" fn on_toolbar_toggle_grid(enabled: Gboolean, udata: *mut c_void) {
    (*(udata as *mut CanvasPage)).snap_grid = enabled;
}

/// Align or distribute the selected blocks
unsafe fn on_props_align(op: c_int, p: *mut CanvasPage) {
    let sel = canvas_page_selected_movable(p);
    if sel.len() >= 2 {
        let mut rects: Vec<CanvasRect> = sel
            .iter()
            .map(|&it| CanvasRect { x: (*it).x, y: (*it).y, w: (*it).w,
                                    h: (*it).h.max(gtk::gtk_widget_get_height((*it).frame)) })
            .collect();
        let groups: Vec<c_int> = sel.iter().map(|&it| (*it).group).collect();
        canvas_page_remember(p);
        // A group aligns as one box, its blocks kept in place in it
        canvas_align_grouped(&mut rects, &groups, op);
        for (&it, r) in sel.iter().zip(&rects) {
            (*it).x = r.x;
            (*it).y = r.y;
            canvas_item_place(it);
        }
        canvas_bind_release(&sel);
        canvas_page_update_extent(p);
        canvas_page_schedule_save(p);
    }
    canvas_page_restore_focus(p);
}

/// An export, once the page is drawn without the selection: the page root
/// kept alive meanwhile, nothing done if another note was opened
///
/// # Safety
/// `root` a page root.
unsafe fn export_now(root: &gtk4::Widget, generation: c_uint, svg: bool) {
    let p = page_of_root(root.as_ptr());
    if p.is_null() || (*p).closed != 0 || (*p).generation != generation {
        return;
    }
    let Some(dir) = (*p).dir.clone() else {
        return;
    };
    let ext = if svg { "svg" } else { "png" };
    let export = canvas_doc_export_path(&dir, Some(&gtk4::glib::home_dir()), ext);
    let name = crate::glib::cstring(&crate::glib::path_bytes(std::path::Path::new(export.file_name().unwrap_or_default())));
    let text = match canvas_export_picture(&crate::gtk_glue::borrow_c((*p).surface), &export, svg) {
        Ok(()) => g_strdup_printf(tr_static("Canvas exported to %s"), name.as_ptr()),
        Err(error) => {
            let message = crate::glib::cstring(error.message().as_bytes());
            g_strdup_printf(tr_static("Canvas export failed: %s"), message.as_ptr())
        }
    };
    app_notice((*p).app, text, FALSE);
    gl::g_free(text.cast());
}

/// Export to the home folder, once the page is drawn again unselected (the
/// idle comes after the redraw)
unsafe extern "C" fn on_toolbar_export(svg: Gboolean, udata: *mut c_void) {
    let p = udata as *mut CanvasPage;
    if (*p).dir.is_none() {
        return;
    }
    canvas_page_deselect(p);
    canvas_page_update_props(p);
    let root = crate::gtk_glue::borrow_c((*p).root).clone();
    let (generation, svg) = ((*p).generation, svg != 0);
    // SAFETY: the root is held by the idle
    gtk4::glib::idle_add_local_full(gtk4::glib::Priority::DEFAULT_IDLE, move || {
        unsafe { export_now(&root, generation, svg) };
        gtk4::glib::ControlFlow::Break
    });
}

unsafe extern "C" fn on_props_lock(udata: *mut c_void) {
    canvas_page_toggle_lock(udata.cast());
    canvas_page_restore_focus(udata.cast());
}

unsafe extern "C" fn on_props_group(group: Gboolean, udata: *mut c_void) {
    if group != 0 {
        canvas_page_group_selected(udata.cast());
    } else {
        canvas_page_ungroup_selected(udata.cast());
    }
    canvas_page_restore_focus(udata.cast());
}

unsafe extern "C" fn on_props_order(where_: c_int, udata: *mut c_void) {
    canvas_page_reorder_selected(udata.cast(), where_);
    canvas_page_restore_focus(udata.cast());
}

// --- Page setup and API ----------------------------------------------------

unsafe fn page_of_root(root: *mut Widget) -> *mut CanvasPage {
    if root.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(root.cast(), CANVAS_PAGE_KEY.as_ptr()).cast()
    }
}

/// The notebook holding page, or NULL
unsafe fn notebook_of(page: *mut Widget) -> *mut gtk::GtkNotebook {
    let parent = gtk::gtk_widget_get_parent(page);
    let nb = if parent.is_null() {
        null_mut()
    } else {
        gtk::gtk_widget_get_ancestor(parent, gtk::gtk_notebook_get_type())
    };
    if !nb.is_null() && gtk::gtk_notebook_page_num(nb.cast(), page) >= 0 {
        nb.cast()
    } else {
        null_mut()
    }
}

/// In the window: a tab of the workspace shown
unsafe fn page_shown(p: *mut CanvasPage) -> bool {
    let window = (*(*p).app).window;
    !window.is_null() && gtk::gtk_widget_get_root((*p).root) == window.cast()
}

unsafe fn pages(app: *mut AppData) -> Vec<*mut Widget> {
    let a = (*app).canvas_pages;
    if a.is_null() {
        return Vec::new();
    }
    (0..(*a).len).map(|i| ptr_index::<Widget>(a.cast(), i)).collect()
}

/// The open page of the note in dir (any workspace), or NULL
unsafe fn find_page(app: *mut AppData, dir: &std::path::Path) -> *mut CanvasPage {
    for root in pages(app) {
        let p = page_of_root(root);
        if !p.is_null() && (*p).closed == 0 && (*p).dir.as_deref() == Some(dir) {
            return p;
        }
    }
    null_mut()
}

/// The page holding the keyboard focus, or NULL
unsafe fn focused_page(app: *mut AppData) -> *mut CanvasPage {
    if (*app).window.is_null() {
        return null_mut();
    }
    let f = gtk::gtk_window_get_focus((*app).window);
    if f.is_null() {
        return null_mut();
    }
    for root in pages(app) {
        if f == root || gtk::gtk_widget_is_ancestor(f, root) != 0 {
            return page_of_root(root);
        }
    }
    null_mut()
}

unsafe fn set_title(p: *mut CanvasPage, title: *const c_char) {
    if title.is_null() {
        return;
    }
    gtk::gtk_label_set_text((*p).title.cast(), title);
    let text = gobject::g_object_get_data((*p).tab_label.cast(), TAB_TEXT_KEY.as_ptr()) as *mut gtk::GtkLabel;
    gtk::gtk_label_set_text(text, title);
    // As wide as the name (up to TAB_MAX_CHARS) even when tabs are crowded
    let n = gl::g_utf8_strlen(title, -1);
    gtk::gtk_label_set_width_chars(text, n.min(TAB_MAX_CHARS as std::ffi::c_long) as c_int);
    gtk::gtk_widget_set_tooltip_text((*p).tab_label, title);
}

/// Save the page and take it out of its notebook, or of the hidden
/// workspace keeping it
unsafe fn close_page(p: *mut CanvasPage) {
    let app = (*p).app;
    canvas_page_save_now(p);
    canvas_page_prune_media(p);
    (*p).closed = TRUE;
    let root: *mut Widget = gobject::g_object_ref((*p).root.cast()).cast();
    if !(*app).canvas_pages.is_null() {
        gl::g_ptr_array_remove((*app).canvas_pages.cast(), root.cast());
    }
    let nb = notebook_of(root);
    if !nb.is_null() && page_shown(p) {
        editor_remove_page(app, root);
    } else if !nb.is_null() {
        // In the editor panel of a hidden workspace: a notebook left empty
        // goes when the workspace shows again
        gtk::gtk_notebook_remove_page(nb, gtk::gtk_notebook_page_num(nb, root));
    } else {
        for i in 0..(*app).num_workspaces.max(0) as usize {
            let kept = (*app).workspaces[i].canvas_pages;
            if !kept.is_null() {
                gl::g_ptr_array_remove(kept.cast(), root.cast());
            }
        }
    }
    gobject::g_object_unref(root.cast());
}

unsafe fn on_zoom_changed(scale: f64, p: *mut CanvasPage) {
    let text = std::ffi::CString::new(format!("{}%", (scale * 100.0 + 0.5) as c_int)).unwrap_or_default();
    gtk::gtk_button_set_label((*p).zoom_button.cast(), text.as_ptr());
}

unsafe fn on_zoom_clicked(data: *mut c_void) {
    let p = data as *mut CanvasPage;
    (*(*p).viewport).zoom_step(0);
    gtk::gtk_widget_grab_focus((*p).surface);
}

unsafe fn on_label_middle_click(gesture: &gtk4::GestureClick, data: *mut c_void) {
    gesture.set_state(gtk4::EventSequenceState::Claimed);
    let p = data as *mut CanvasPage;
    if (*p).closed == 0 {
        close_page(p);
    }
}

unsafe extern "C" fn on_menu_close(child: *mut Widget, _data: *mut c_void) {
    let p = page_of_root(child);
    if !p.is_null() && (*p).closed == 0 {
        close_page(p);
    }
}

/// The tab menu, as for an editor tab: move, close
unsafe fn on_label_right_click(gesture: &gtk4::GestureClick, data: *mut c_void) {
    gesture.set_state(gtk4::EventSequenceState::Claimed);
    let p = data as *mut CanvasPage;
    if (*p).closed == 0 {
        editor_page_show_context_menu((*p).app, (*p).root, (*p).tab_label, Some(on_menu_close), null_mut());
    }
}

unsafe fn on_root_destroy(widget: *mut Widget, data: *mut c_void) {
    let p = data as *mut CanvasPage;
    (*p).closed = TRUE;
    if (*p).save_source != 0 {
        gl::g_source_remove((*p).save_source);
        (*p).save_source = 0;
    }
    if !(*(*p).app).canvas_pages.is_null() {
        gl::g_ptr_array_remove((*(*p).app).canvas_pages.cast(), widget.cast());
    }
}

unsafe extern "C" fn page_free(data: gl::gpointer) {
    canvas_page_free(data.cast());
}

/// A new page, in no notebook yet
unsafe fn page_new(app: *mut AppData) -> *mut CanvasPage {
    canvas_view_ensure_css();
    let p = canvas_page_new(app);
    let pd: *mut c_void = p.cast();

    // The root stays floating until a notebook takes it
    let root_ptr = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    let root_b: gtk4::glib::translate::Borrowed<gtk4::Box> = gtk4::glib::translate::from_glib_borrow(root_ptr.cast());
    let root: &gtk4::Box = &root_b;
    root.add_css_class("canvas-page");
    root.set_hexpand(true);
    root.set_vexpand(true);
    (*p).root = root_ptr;

    // Floating tool bar (top) and properties panel (right) over the page
    // SAFETY (each): the page outlives its bars
    let cbs = CanvasToolbarCallbacks {
        on_tool: Box::new(move |tool| unsafe { on_toolbar_tool(tool, pd) }),
        on_toggle_grid: Box::new(move |on| unsafe { on_toolbar_toggle_grid(on as Gboolean, pd) }),
        on_export: Box::new(move |svg| unsafe { on_toolbar_export(svg as Gboolean, pd) }),
    };
    (*p).toolbar = Box::into_raw(Box::new(CanvasToolbar::new(cbs)));
    // SAFETY (each): the page outlives its panel
    let pcbs = CanvasPropsCallbacks {
        on_shape_style: Box::new(move |style| unsafe { on_props_shape_style(style, p) }),
        on_align: Box::new(move |op| unsafe { on_props_align(op, p) }),
        on_order: Box::new(move |where_| unsafe { on_props_order(where_, pd) }),
        on_lock: Box::new(move || unsafe { on_props_lock(pd) }),
        on_group: Box::new(move |group| unsafe { on_props_group(group as Gboolean, pd) }),
        on_crop: Box::new(move || unsafe { on_props_crop(pd) }),
    };
    (*p).props = Box::into_raw(Box::new(CanvasProps::new(pcbs)));
    let fcbs = CanvasFormatBarCallbacks {
        on_style: Box::new(move |flag| unsafe { on_format_style(flag, pd) }),
        on_preset: Box::new(move |preset| unsafe { on_format_preset(preset, pd) }),
        on_list: Box::new(move |prefix| unsafe { on_format_list(prefix, pd) }),
        on_indent: Box::new(move |step| unsafe { on_format_indent(step, pd) }),
        on_checkbox: Box::new(move || unsafe { on_format_checkbox(pd) }),
        on_center: Box::new(move || unsafe { on_format_center(pd) }),
    };
    (*p).format_bar = Box::into_raw(Box::new(CanvasFormatBar::new(fcbs)));
    (*p).table_bar = Box::into_raw(Box::new(CanvasTableBar::new(Box::new(move |action| unsafe {
        on_table_action(action, pd)
    }))));

    let surface = gtk4::Fixed::new();
    surface.add_css_class("canvas-surface");
    surface.set_focusable(true);
    surface.set_hexpand(true);
    surface.set_vexpand(true);
    (*p).surface = surface.upcast_ref::<gtk4::Widget>().as_ptr();
    (*p).rotate = canvas_rotate_new(p).cast();
    // SAFETY: the page outlives its viewport
    let viewport = CanvasViewport::new(&surface, Some(Box::new(move |scale| unsafe { on_zoom_changed(scale, p) })));
    // The top of the page starts below the floating tool bar
    viewport.set_top_inset(56);
    let overlay = gtk4::Overlay::new();
    overlay.set_vexpand(true);
    overlay.set_child(Some(&viewport.widget()));
    (*p).viewport = Box::into_raw(Box::new(viewport));
    let bar_widget = (*(*p).toolbar).widget();
    bar_widget.set_margin_top(10);
    bar_widget.set_margin_start(12);
    bar_widget.set_margin_end(12);
    overlay.add_overlay(bar_widget);
    let props_widget = (*(*p).props).widget();
    props_widget.set_margin_top(64);
    props_widget.set_margin_end(12);
    overlay.add_overlay(&props_widget);
    overlay.add_overlay((*(*p).format_bar).widget());
    overlay.add_overlay((*(*p).table_bar).widget());
    root.append(&overlay);

    // Status bar (bottom): canvas name and zoom
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    bar.add_css_class("canvas-statusbar");
    let title = gtk4::Label::new(None);
    title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    title.set_xalign(0.0);
    title.set_hexpand(true);
    bar.append(&title);
    (*p).title = title.upcast_ref::<gtk4::Widget>().as_ptr();
    let zoom = gtk4::Button::with_label("100%");
    zoom.add_css_class("flat");
    zoom.set_tooltip_text(Some(&tr("Zoom: Ctrl+Wheel, Ctrl+= / Ctrl+-; Click: 100% (Ctrl+0)").to_string_lossy()));
    // SAFETY (each handler below): the page lives as long as its root
    zoom.connect_clicked(move |_| unsafe { on_zoom_clicked(pd) });
    bar.append(&zoom);
    (*p).zoom_button = zoom.upcast_ref::<gtk4::Widget>().as_ptr();
    root.append(&bar);

    canvas_drag_attach(p);
    canvas_menu_attach(p);
    canvas_keys_attach(p, root_ptr);

    gobject::g_object_set_data_full(root_ptr.cast(), CANVAS_PAGE_KEY.as_ptr(), pd, Some(page_free));
    root.connect_destroy(move |w| unsafe { on_root_destroy(w.upcast_ref::<gtk4::Widget>().as_ptr(), pd) });
    root.connect_map(move |w| unsafe { on_root_map(w.upcast_ref::<gtk4::Widget>().as_ptr(), pd) });
    if (*app).canvas_pages.is_null() {
        (*app).canvas_pages = gl::g_ptr_array_new().cast();
    }
    gl::g_ptr_array_add((*app).canvas_pages.cast(), root_ptr.cast());

    // Tab: the canvas name; a right click opens its menu, a middle click closes it
    (*p).tab_label = gobject::g_object_ref_sink(icon_label_new(c"document-edit".as_ptr(), c"Canvas".as_ptr()).cast())
        .cast();
    let text = gtk::gtk_widget_get_last_child((*p).tab_label);
    gtk::gtk_label_set_ellipsize(text.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_max_width_chars(text.cast(), TAB_MAX_CHARS);
    gobject::g_object_set_data((*p).tab_label.cast(), TAB_TEXT_KEY.as_ptr(), text.cast());
    let tab_label = crate::gtk_glue::borrow_c((*p).tab_label);
    let mclick = gtk4::GestureClick::new();
    mclick.set_button(gtk4::gdk::BUTTON_MIDDLE);
    mclick.connect_released(move |g, _, _, _| unsafe { on_label_middle_click(g, pd) });
    tab_label.add_controller(mclick);
    let rclick = gtk4::GestureClick::new();
    rclick.set_button(gtk4::gdk::BUTTON_SECONDARY);
    rclick.connect_pressed(move |g, _, _, _| unsafe { on_label_right_click(g, pd) });
    tab_label.add_controller(rclick);
    p
}

/// Open the note in dir in a tab (or show its tab); its page root, or NULL
///
/// # Safety
/// `app` NULL or the application; `dir`, `title` NULL or text.
pub unsafe extern "C" fn canvas_view_open(app: *mut AppData, dir: *const c_char, title: *const c_char)
                                          -> *mut Widget {
    adopt();
    if app.is_null() || dir.is_null() || (*app).notebook.is_null() {
        return null_mut();
    }
    let dir_path = c_path(dir);
    let mut p = find_page(app, &dir_path);
    if !p.is_null() && !page_shown(p) {
        // Open in another workspace: it moves to this one
        close_page(p);
        p = null_mut();
    }
    if p.is_null() {
        p = page_new(app);
        editor_add_page_like_file(app, (*p).root, (*p).tab_label);
        canvas_page_load(p, &dir_path, title);
    }
    set_title(p, title);
    let nb = notebook_of((*p).root);
    if !nb.is_null() {
        gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, (*p).root));
    }
    let first = gtk::gtk_widget_get_first_child((*p).surface);
    if !first.is_null() && !canvas_item_of(first).is_null() {
        canvas_item_select(canvas_item_of(first));
    } else {
        gtk::gtk_widget_grab_focus((*p).surface);
    }
    (*p).root
}

/// The note folder of a Canvas tab, or NULL for another page
///
/// # Safety
/// `page` NULL or a widget.
pub unsafe extern "C" fn canvas_view_page_dir(page: *mut Widget) -> *const c_char {
    let p = page_of_root(page);
    if p.is_null() || (*p).closed != 0 {
        return null();
    }
    // The C string kept until the folder changes
    let want = (*p).dir.as_deref().map(crate::glib::path_bytes);
    if want.as_deref() != (*p).dir_c.as_ref().map(|c| c.to_bytes()) {
        (*p).dir_c = want.map(|b| crate::glib::cstring(&b));
    }
    (*p).dir_c.as_ref().map_or(null(), |c| c.as_ptr())
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn canvas_view_save(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    for root in pages(app) {
        let p = page_of_root(root);
        if !p.is_null() && (*p).closed == 0 {
            canvas_page_save_now(p);
        }
    }
}

/// The note's directory is path, or under it
///
/// # Safety
/// `path` a C string.
unsafe fn dir_within(dir: Option<&std::path::Path>, path: *const c_char) -> bool {
    let Some(dir) = dir else {
        return false;
    };
    let d = crate::glib::path_bytes(dir);
    let pb = CStr::from_ptr(path).to_bytes();
    d.starts_with(pb) && (d.len() == pb.len() || d[pb.len()] == b'/')
}

/// # Safety
/// `app` NULL or the application; `path` NULL or text.
pub unsafe extern "C" fn canvas_view_close_path(app: *mut AppData, path: *const c_char) -> Gboolean {
    if app.is_null() || path.is_null() || (*app).canvas_pages.is_null() {
        return FALSE;
    }
    let mut closed = false;
    let mut i = (*(*app).canvas_pages).len;
    while i > 0 {
        i -= 1;
        if i >= (*(*app).canvas_pages).len {
            continue;
        }
        let p = page_of_root(ptr_index::<Widget>((*app).canvas_pages.cast(), i));
        if !p.is_null() && (*p).closed == 0 && dir_within((*p).dir.as_deref(), path) {
            close_page(p);
            closed = true;
        }
    }
    closed as Gboolean
}

/// # Safety
/// `app` NULL or the application; the paths and title NULL or text.
pub unsafe extern "C" fn canvas_view_path_moved(app: *mut AppData, old_path: *const c_char, new_path: *const c_char,
                                                title: *const c_char) {
    if app.is_null() || old_path.is_null() || new_path.is_null() || (*app).canvas_pages.is_null() {
        return;
    }
    let old_len = libc::strlen(old_path);
    let new_b = CStr::from_ptr(new_path).to_bytes();
    for root in pages(app) {
        let p = page_of_root(root);
        if p.is_null() || (*p).closed != 0 || !dir_within((*p).dir.as_deref(), old_path) {
            continue;
        }
        let old = crate::glib::path_bytes(&(*p).dir.clone().unwrap_or_default()).into_owned();
        let rest = &old[old_len..];
        let dir = crate::glib::path_from_bytes(&[new_b, rest].concat());
        (*p).dir = Some(dir.clone());
        let mut c = gtk::gtk_widget_get_first_child((*p).surface);
        while !c.is_null() {
            canvas_item_set_dir(canvas_item_of(c), Some(&dir));
            c = gtk::gtk_widget_get_next_sibling(c);
        }
        if rest.is_empty() {
            set_title(p, title);
        }
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn canvas_view_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return FALSE;
    }
    let mut p = focused_page(app);
    if p.is_null() && !(*app).notebook.is_null() {
        // Else the current page of the preview notebook
        let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
        let cur = gtk::gtk_notebook_get_current_page(nb);
        p = if cur >= 0 { page_of_root(gtk::gtk_notebook_get_nth_page(nb, cur)) } else { null_mut() };
        if !p.is_null() && gtk::gtk_widget_get_mapped((*p).root) == 0 {
            p = null_mut();
        }
    }
    if p.is_null() || (*p).closed != 0 {
        return FALSE;
    }
    close_page(p);
    TRUE
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn canvas_view_claims_key(app: *mut AppData, keyval: c_uint, state: gdk::GdkModifierType)
                                                -> Gboolean {
    let p = if app.is_null() { null_mut() } else { focused_page(app) };
    (!p.is_null() && (*p).dir.is_some() && canvas_keys_zoom_step(keyval, state) != c_int::MIN) as Gboolean
}

/// # Safety
/// `app`, `ws` NULL or valid.
pub unsafe extern "C" fn canvas_view_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let mut i = gtk::gtk_notebook_get_n_pages(nb) - 1;
    while i >= 0 {
        let page = gtk::gtk_notebook_get_nth_page(nb, i);
        if !page_of_root(page).is_null() {
            if (*ws).canvas_pages.is_null() {
                (*ws).canvas_pages = gl::g_ptr_array_new_with_free_func(Some(unref_object)).cast();
            }
            gl::g_ptr_array_insert((*ws).canvas_pages.cast(), 0, gobject::g_object_ref(page.cast()).cast());
            gtk::gtk_notebook_remove_page(nb, i);
        }
        i -= 1;
    }
}

/// # Safety
/// `app`, `ws` NULL or valid.
pub unsafe extern "C" fn canvas_view_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).canvas_pages.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let kept = (*ws).canvas_pages;
    for i in 0..(*kept).len {
        let root = ptr_index::<Widget>(kept.cast(), i);
        let p = page_of_root(root);
        if p.is_null() {
            continue;
        }
        gtk::gtk_notebook_append_page(nb, root, (*p).tab_label);
        gtk::gtk_notebook_set_tab_reorderable(nb, root, TRUE);
        gtk::gtk_notebook_set_tab_detachable(nb, root, TRUE);
    }
    gl::g_ptr_array_unref(kept.cast());
    (*ws).canvas_pages = null_mut();
}

/// # Safety
/// `app`, `ws` NULL or valid.
pub unsafe extern "C" fn canvas_view_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    // Its tabs close with it: every change saved first
    canvas_view_save(app);
    let cur = (*app).current_ws;
    if cur >= 0 && cur < (*app).num_workspaces && ws == &mut (*app).workspaces[cur as usize] as *mut VirtualLayout {
        canvas_view_workspace_hidden(app, ws);
    }
    if !(*ws).canvas_pages.is_null() {
        gl::g_ptr_array_unref((*ws).canvas_pages.cast());
        (*ws).canvas_pages = null_mut();
    }
}
