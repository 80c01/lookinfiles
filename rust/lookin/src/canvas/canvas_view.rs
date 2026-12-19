//! The Canvas tabs of the editor area (canvas/canvas_view.rs): its
//! widgets, the tool bar and panel actions, and the public API. The core is
//! in canvas_page.rs, the keys in canvas_keys.rs, the pointer in
//! canvas_drag.rs.
//!
//! The page (canvas_page_private.rs) is held by its root; the handlers
//! hold it weakly. The application (AppData) is still a raw pointer.

use crate::canvas::canvas_bind::canvas_bind_release;
use crate::canvas::canvas_doc::canvas_doc_export_path;
use crate::canvas::canvas_drag::canvas_drag_attach;
use crate::canvas::canvas_export::canvas_export_picture;
use crate::canvas::canvas_format_bar::CanvasFormatBar;
use crate::canvas::canvas_geometry::canvas_align_grouped;
use crate::canvas::canvas_item::{canvas_item_box, canvas_item_centered, canvas_item_clear_text_selection,
                                 canvas_item_find, canvas_item_place, canvas_item_select, canvas_item_set_centered,
                                 canvas_item_set_dir, canvas_items};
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
use crate::core::app_events::app_notice;
use crate::core::app_types::{AppData, VirtualLayout};
use crate::editor::editor_notebooks::{add_page_like_file, remove_page};
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::gettext::tr;
use crate::glib::Gboolean;
use crate::gtk_glue::adopt;
use crate::theme::icons::icon_label_new;
use crate::theme::theme::theme_add_css_str;
use gtk4 as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::translate::{from_glib_borrow, from_glib_none, Borrowed, ToGlibPtr};
use gtk4::prelude::*;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};

type Widget = gtk::ffi::GtkWidget;

const TAB_MAX_CHARS: c_int = 24;

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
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
    if let Ok(css) = std::ffi::CStr::from_bytes_with_nul(css.as_bytes()) {
        theme_add_css_str(css);
    }
}

/// The page while it lives, for a handler
fn with(weak: &Weak<CanvasPage>, f: impl FnOnce(&CanvasPage)) {
    if let Some(p) = weak.upgrade() {
        f(&p);
    }
}

fn on_window_focus(window: &gtk::Window, p: &CanvasPage) {
    if p.closed.get() {
        return;
    }
    let f = gtk::prelude::GtkWindowExt::focus(window);
    let before = canvas_page_current_item(p);
    canvas_page_focus_changed(p, f.as_ref());
    let root = p.root();
    if !f.as_ref().is_some_and(|f| root.as_ref().is_some_and(|r| f.is_ancestor(r))) {
        p.ui().viewport.set_pan_key(false);
    }
    let surface: &gtk::Widget = p.surface().upcast_ref();
    if f.as_ref() == Some(surface) {
        p.last_focus.set(None);
    } else if let Some(f) = f.as_ref().filter(|f| f.is_ancestor(surface)) {
        p.last_focus.set(Some(f));
    }
    // A click elsewhere on the page: the text selected in the block left goes too
    if let Some(before) = before {
        if !canvas_page_current_item(p).is_some_and(|now| Rc::ptr_eq(&now, &before)) {
            canvas_item_clear_text_selection(&before);
        }
    }
    canvas_page_update_props(p);
}

fn on_root_map(root: &gtk::Widget, p: &CanvasPage) {
    let Some(window) = root.root().and_downcast::<gtk::Window>() else {
        return;
    };
    if p.focus_watched.get() {
        return;
    }
    p.focus_watched.set(true);
    // Watched while the page lives (as g_signal_connect_object())
    let weak = p.this.clone();
    let id = window.connect_notify_local(Some("focus-widget"), move |w, _| with(&weak, |p| on_window_focus(w, p)));
    let window_weak = window.downgrade();
    let id = Cell::new(Some(id));
    root.connect_destroy(move |_| {
        if let (Some(w), Some(id)) = (window_weak.upgrade(), id.take()) {
            w.disconnect(id);
        }
    });
}

// --- Tool bar, panel and format bar callbacks (a text change saves by itself)

/// The buffer of the current text box (with the box)
fn current_text(p: &CanvasPage) -> Option<(CanvasItemRef, gtk::TextBuffer)> {
    let it = canvas_page_current_item(p)?;
    let buffer = {
        let i = it.borrow();
        if i.kind != CANVAS_BLOCK_TEXT {
            return None;
        }
        i.buffer.clone()?
    };
    Some((it, buffer))
}

fn on_format_style(p: &CanvasPage, style_flag: c_uint) {
    if let Some((it, buffer)) = current_text(p) {
        // (the pending styles kept apart: the buffer emits signals)
        let before = it.borrow().pending;
        let mut pending = before;
        canvas_text_toggle_style(&buffer, Some(&mut pending), style_flag);
        if pending != before {
            it.borrow_mut().pending = pending;
        }
    }
    canvas_page_restore_focus(p);
    canvas_page_update_format(p);
}

/// A format of the bar applied to the current text box
fn on_format(p: &CanvasPage, apply: impl FnOnce(&gtk::TextBuffer)) {
    if let Some((_, buffer)) = current_text(p) {
        apply(&buffer);
    }
    canvas_page_restore_focus(p);
}

/// Lines of the text box centred, or left-aligned again: undone with Ctrl+Z
fn on_format_center(p: &CanvasPage) {
    if let Some((it, _)) = current_text(p) {
        canvas_page_remember(p);
        let centered = canvas_item_centered(&it.borrow());
        canvas_item_set_centered(&it.borrow(), !centered);
        canvas_page_schedule_save(p);
    }
    canvas_page_restore_focus(p);
    canvas_page_update_format(p);
}

/// A row or column added or deleted from the table bar: undone with Ctrl+Z
fn on_table_action(p: &CanvasPage, action: CanvasTableAction) {
    let Some(it) = canvas_page_current_item(p) else {
        return;
    };
    let (kind, frame, content) = {
        let i = it.borrow();
        (i.kind, i.frame_widget(), i.content_widget())
    };
    let (CANVAS_BLOCK_TABLE, Some(frame), Some(content)) = (kind, frame, content) else {
        return;
    };
    if !canvas_table_widget_can(&content, action) {
        return;
    }
    canvas_page_remember(p);
    // What the frame adds around the cells (border, resize corner)
    let extra = (frame.height() - content.height()).max(0);
    canvas_table_widget_apply(&content, action);
    if action == CANVAS_TABLE_ROW_ABOVE || action == CANVAS_TABLE_ROW_BELOW || action == CANVAS_TABLE_ROW_DELETE {
        // The frame height is a minimum: fit it to the rows left, so a
        // deleted row leaves no gap at the bottom
        let (min_h, _, _, _) = content.measure(gtk::Orientation::Vertical, -1);
        it.borrow_mut().h = (min_h + extra).max(40);
        canvas_item_place(&it);
        canvas_page_update_extent(p);
    }
    canvas_page_update_props(p);
}

/// A style picked in the panel: for the next shapes, and the selected ones
fn on_props_shape_style(p: &CanvasPage, style: &CanvasShapeStyle) {
    p.style.set(*style);
    if canvas_tool_draws(p.tool.get()) != 0 {
        return;
    }
    let mut changed = false;
    for it in canvas_page_selected(p) {
        if it.borrow().kind != CANVAS_BLOCK_SHAPE {
            continue;
        }
        if !changed {
            canvas_page_remember(p);
        }
        changed = true;
        canvas_page_apply_style(&it, style);
    }
    if changed {
        canvas_page_schedule_save(p);
    }
    canvas_page_restore_focus(p);
}

/// Align or distribute the selected blocks
fn on_props_align(p: &CanvasPage, op: c_int) {
    let sel = canvas_page_selected_movable(p);
    if sel.len() >= 2 {
        let mut rects: Vec<_> = sel.iter().map(|it| canvas_item_box(&it.borrow())).collect();
        for (r, it) in rects.iter_mut().zip(&sel) {
            r.w = it.borrow().w; // the width given, the height at least the frame's
        }
        let groups: Vec<c_int> = sel.iter().map(|it| it.borrow().group).collect();
        canvas_page_remember(p);
        // A group aligns as one box, its blocks kept in place in it
        canvas_align_grouped(&mut rects, &groups, op);
        for (it, r) in sel.iter().zip(&rects) {
            {
                let mut i = it.borrow_mut();
                i.x = r.x;
                i.y = r.y;
            }
            canvas_item_place(it);
        }
        canvas_bind_release(&sel);
        canvas_page_update_extent(p);
        canvas_page_schedule_save(p);
    }
    canvas_page_restore_focus(p);
}

/// A notice of the application
fn notice(app: *mut AppData, text: &str) {
    let text = crate::glib::cstring(text.as_bytes());
    // SAFETY: the application (AppData stays raw until step 6), a C string
    unsafe { app_notice(app, text.as_ptr(), 0) };
}

/// An export, once the page is drawn without the selection: the page root
/// kept alive meanwhile, nothing done if another note was opened
fn export_now(root: &gtk::Widget, generation: c_uint, svg: bool) {
    let Some(p) = canvas_page_of(root) else {
        return;
    };
    if p.closed.get() || p.generation.get() != generation {
        return;
    }
    let Some(dir) = p.dir() else {
        return;
    };
    let ext = if svg { "svg" } else { "png" };
    let export = canvas_doc_export_path(&dir, Some(&glib::home_dir()), ext);
    let name = export.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let text = match canvas_export_picture(p.surface().upcast_ref(), &export, svg) {
        Ok(()) => tr("Canvas exported to %s").to_string_lossy().replacen("%s", &name, 1),
        Err(error) => tr("Canvas export failed: %s").to_string_lossy().replacen("%s", error.message(), 1),
    };
    notice(p.app, &text);
}

/// Export to the home folder, once the page is drawn again unselected (the
/// idle comes after the redraw)
fn on_toolbar_export(p: &CanvasPage, svg: bool) {
    if !p.has_dir() {
        return;
    }
    canvas_page_deselect(p);
    canvas_page_update_props(p);
    let (Some(root), generation) = (p.root(), p.generation.get()) else {
        return;
    };
    glib::idle_add_local_full(glib::Priority::DEFAULT_IDLE, move || {
        export_now(&root, generation, svg);
        glib::ControlFlow::Break
    });
}

// --- Page setup and API ----------------------------------------------------

/// A widget of C, borrowed (NULL: None)
///
/// # Safety
/// `w` NULL or a live widget.
unsafe fn borrowed(w: *mut Widget) -> Option<Borrowed<gtk::Widget>> {
    (!w.is_null()).then(|| from_glib_borrow(w))
}

/// The notebook holding page, or None
fn notebook_of(page: &gtk::Widget) -> Option<gtk::Notebook> {
    let nb = page.parent()?.ancestor(gtk::Notebook::static_type()).and_downcast::<gtk::Notebook>()?;
    nb.page_num(page).is_some().then_some(nb)
}

/// The main window of the application
fn app_window(app: *mut AppData) -> Option<gtk::Window> {
    // SAFETY: the application (AppData stays raw until step 6); its window
    unsafe { borrowed((*app).window.cast()).and_then(|w| w.downcast_ref::<gtk::Window>().cloned()) }
}

/// The preview notebook of the application
fn app_notebook(app: *mut AppData) -> Option<gtk::Notebook> {
    // SAFETY: as above
    unsafe { borrowed((*app).notebook).and_then(|w| w.downcast_ref::<gtk::Notebook>().cloned()) }
}

/// In the window: a tab of the workspace shown
fn page_shown(p: &CanvasPage) -> bool {
    app_window(p.app).is_some_and(|w| p.surface().root().is_some_and(|r| r.upcast_ref::<gtk::Widget>() == w.upcast_ref::<gtk::Widget>()))
}

/// The widgets of an array of the application (canvas_pages)
///
/// # Safety
/// `a` NULL or a GPtrArray of widgets.
unsafe fn ptr_widgets(a: *mut glib::ffi::GPtrArray) -> Vec<gtk::Widget> {
    if a.is_null() {
        return Vec::new();
    }
    (0..(*a).len as usize).map(|i| from_glib_none(*(*a).pdata.add(i) as *mut Widget)).collect()
}

/// The page roots of the application
fn pages(app: *mut AppData) -> Vec<gtk::Widget> {
    // SAFETY: the application's array of page roots
    unsafe { ptr_widgets((*app).canvas_pages) }
}

/// Take root out of an array of the application
///
/// # Safety
/// `a` NULL or a GPtrArray of widgets.
unsafe fn array_remove(a: *mut glib::ffi::GPtrArray, root: &gtk::Widget) {
    if !a.is_null() {
        let ptr: *mut Widget = root.to_glib_none().0;
        glib::ffi::g_ptr_array_remove(a.cast(), ptr.cast());
    }
}

/// The open pages
fn open_pages(app: *mut AppData) -> Vec<Rc<CanvasPage>> {
    pages(app).iter().filter_map(canvas_page_of).filter(|p| !p.closed.get()).collect()
}

/// The open page of the note in dir (any workspace)
fn find_page(app: *mut AppData, dir: &Path) -> Option<Rc<CanvasPage>> {
    open_pages(app).into_iter().find(|p| p.dir.borrow().as_deref() == Some(dir))
}

/// The page holding the keyboard focus
fn focused_page(app: *mut AppData) -> Option<Rc<CanvasPage>> {
    let f = gtk::prelude::GtkWindowExt::focus(&app_window(app)?)?;
    pages(app).iter().find(|root| f == **root || f.is_ancestor(*root)).and_then(canvas_page_of)
}

fn set_title(p: &CanvasPage, title: Option<&str>) {
    let Some(title) = title else {
        return;
    };
    let ui = p.ui();
    ui.title.set_text(title);
    ui.tab_text.set_text(title);
    // As wide as the name (up to TAB_MAX_CHARS) even when tabs are crowded
    ui.tab_text.set_width_chars((title.chars().count() as c_int).min(TAB_MAX_CHARS));
    ui.tab_label.set_tooltip_text(Some(title));
}

/// Save the page and take it out of its notebook, or of the hidden
/// workspace keeping it
fn close_page(p: &CanvasPage) {
    let app = p.app;
    canvas_page_save_now(p);
    canvas_page_prune_media(p);
    p.closed.set(true);
    let Some(root) = p.root() else {
        return;
    };
    // SAFETY: the application's arrays of page roots
    unsafe { array_remove((*app).canvas_pages, &root) };
    let nb = notebook_of(&root);
    if nb.is_some() && page_shown(p) {
        // SAFETY: the application
        unsafe { remove_page(app, &root) };
    } else if let Some(nb) = nb {
        // In the editor panel of a hidden workspace: a notebook left empty
        // goes when the workspace shows again
        nb.remove_page(nb.page_num(&root));
    } else {
        // SAFETY: the application's workspaces
        unsafe {
            for i in 0..(*app).num_workspaces.max(0) as usize {
                array_remove((*app).workspaces[i].canvas_pages, &root);
            }
        }
    }
}

/// The tab menu closes a page
unsafe extern "C" fn on_menu_close(child: *mut Widget, _data: *mut c_void) {
    if let Some(p) = borrowed(child).and_then(|c| canvas_page_of(&*c)).filter(|p| !p.closed.get()) {
        close_page(&p);
    }
}

/// The tab menu, as for an editor tab: move, close
fn on_label_right_click(p: &CanvasPage) {
    let (Some(root), false) = (p.root(), p.closed.get()) else {
        return;
    };
    let ui = p.ui();
    let (r, t): (*mut Widget, *mut Widget) = (root.to_glib_none().0, ui.tab_label.to_glib_none().0);
    // SAFETY: the application, the page root and its tab label (alive)
    unsafe { editor_page_show_context_menu(p.app, r, t, Some(on_menu_close), null_mut()) };
}

fn on_root_destroy(root: &gtk::Widget, p: &CanvasPage) {
    p.closed.set(true);
    if let Some(id) = p.save_source.borrow_mut().take() {
        id.remove();
    }
    // SAFETY: the application's array of page roots
    unsafe { array_remove((*p.app).canvas_pages, root) };
}

/// The tab label: the icon and the canvas name; its text label
fn tab_label_new() -> (gtk::Widget, gtk::Label) {
    // SAFETY: a new floating widget, sunk and held
    let label: gtk::Widget = unsafe { from_glib_none(icon_label_new(c"document-edit".as_ptr(), c"Canvas".as_ptr())) };
    let text = label.last_child().and_downcast::<gtk::Label>().unwrap_or_default();
    text.set_ellipsize(gtk::pango::EllipsizeMode::End);
    text.set_max_width_chars(TAB_MAX_CHARS);
    (label, text)
}

/// A new page, in no notebook yet, and its root (the page holds it weakly)
fn page_new(app: *mut AppData) -> (Rc<CanvasPage>, gtk::Widget) {
    canvas_view_ensure_css();
    let p = canvas_page_new(app);
    let w = &p.this;

    // The root stays floating until a notebook takes it
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.add_css_class("canvas-page");
    root.set_hexpand(true);
    root.set_vexpand(true);

    // Floating tool bar (top) and properties panel (right) over the page
    let (a, b, c) = (w.clone(), w.clone(), w.clone());
    let toolbar = CanvasToolbar::new(CanvasToolbarCallbacks {
        on_tool: Box::new(move |tool| with(&a, |p| canvas_page_set_tool(p, tool))),
        on_toggle_grid: Box::new(move |on| with(&b, |p| p.snap_grid.set(on))),
        on_export: Box::new(move |svg| with(&c, |p| on_toolbar_export(p, svg))),
    });
    let ws: Vec<Weak<CanvasPage>> = (0..6).map(|_| w.clone()).collect();
    let [a, b, c, d, e, f] = <[Weak<CanvasPage>; 6]>::try_from(ws).unwrap_or_else(|_| unreachable!());
    let props = CanvasProps::new(CanvasPropsCallbacks {
        on_shape_style: Box::new(move |style| with(&a, |p| on_props_shape_style(p, style))),
        on_align: Box::new(move |op| with(&b, |p| on_props_align(p, op))),
        on_order: Box::new(move |where_| with(&c, |p| {
            canvas_page_reorder_selected(p, where_);
            canvas_page_restore_focus(p);
        })),
        on_lock: Box::new(move || with(&d, |p| {
            canvas_page_toggle_lock(p);
            canvas_page_restore_focus(p);
        })),
        on_group: Box::new(move |group| with(&e, |p| {
            if group {
                canvas_page_group_selected(p);
            } else {
                canvas_page_ungroup_selected(p);
            }
            canvas_page_restore_focus(p);
        })),
        on_crop: Box::new(move || with(&f, |p| canvas_page_open_crop(p, canvas_page_current_item(p).as_ref()))),
    });
    let ws: Vec<Weak<CanvasPage>> = (0..6).map(|_| w.clone()).collect();
    let [a, b, c, d, e, f] = <[Weak<CanvasPage>; 6]>::try_from(ws).unwrap_or_else(|_| unreachable!());
    let format_bar = CanvasFormatBar::new(CanvasFormatBarCallbacks {
        on_style: Box::new(move |flag| with(&a, |p| on_format_style(p, flag))),
        on_preset: Box::new(move |preset| with(&b, |p| on_format(p, |buf| canvas_text_apply_preset(buf, preset)))),
        on_list: Box::new(move |prefix| with(&c, |p| on_format(p, |buf| canvas_text_insert_list(buf, prefix)))),
        on_indent: Box::new(move |step| with(&d, |p| on_format(p, |buf| canvas_text_indent(buf, step)))),
        on_checkbox: Box::new(move || with(&e, |p| on_format(p, |buf| {
            canvas_text_toggle_checkbox(buf);
        }))),
        on_center: Box::new(move || with(&f, on_format_center)),
    });
    let a = w.clone();
    let table_bar = CanvasTableBar::new(Box::new(move |action| with(&a, |p| on_table_action(p, action))));

    let surface = gtk::Fixed::new();
    surface.add_css_class("canvas-surface");
    surface.set_focusable(true);
    surface.set_hexpand(true);
    surface.set_vexpand(true);
    let rotate = canvas_rotate_new();

    // Status bar (bottom): canvas name and zoom
    let zoom = gtk::Button::with_label("100%");
    let viewport = CanvasViewport::new(&surface, Some(Box::new(glib::clone!(#[weak] zoom, move |scale| {
        zoom.set_label(&format!("{}%", (scale * 100.0 + 0.5) as c_int));
    }))));
    // The top of the page starts below the floating tool bar
    viewport.set_top_inset(56);
    let overlay = gtk::Overlay::new();
    overlay.set_vexpand(true);
    overlay.set_child(Some(&viewport.widget()));
    let bar_widget = toolbar.widget();
    bar_widget.set_margin_top(10);
    bar_widget.set_margin_start(12);
    bar_widget.set_margin_end(12);
    overlay.add_overlay(bar_widget);
    let props_widget = props.widget();
    props_widget.set_margin_top(64);
    props_widget.set_margin_end(12);
    overlay.add_overlay(&props_widget);
    overlay.add_overlay(format_bar.widget());
    overlay.add_overlay(table_bar.widget());
    root.append(&overlay);

    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bar.add_css_class("canvas-statusbar");
    let title = gtk::Label::new(None);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_xalign(0.0);
    title.set_hexpand(true);
    bar.append(&title);
    zoom.add_css_class("flat");
    zoom.set_tooltip_text(Some(&tr("Zoom: Ctrl+Wheel, Ctrl+= / Ctrl+-; Click: 100% (Ctrl+0)").to_string_lossy()));
    let a = w.clone();
    zoom.connect_clicked(move |_| with(&a, |p| {
        p.ui().viewport.zoom_step(0);
        p.surface().grab_focus();
    }));
    bar.append(&zoom);
    root.append(&bar);

    // Tab: the canvas name; a right click opens its menu, a middle click closes it
    let (tab_label, tab_text) = tab_label_new();
    let mclick = gtk::GestureClick::new();
    mclick.set_button(gtk::gdk::BUTTON_MIDDLE);
    let a = w.clone();
    mclick.connect_released(move |g, _, _, _| {
        g.set_state(gtk::EventSequenceState::Claimed);
        with(&a, |p| {
            if !p.closed.get() {
                close_page(p);
            }
        });
    });
    tab_label.add_controller(mclick);
    let rclick = gtk::GestureClick::new();
    rclick.set_button(gtk::gdk::BUTTON_SECONDARY);
    let a = w.clone();
    rclick.connect_pressed(move |g, _, _, _| {
        g.set_state(gtk::EventSequenceState::Claimed);
        with(&a, on_label_right_click);
    });
    tab_label.add_controller(rclick);

    let root_widget: gtk::Widget = root.clone().upcast();
    let ui = CanvasPageUi { root: root_widget.downgrade(), title, tab_label, tab_text, toolbar, props, format_bar,
                            table_bar, rotate, viewport, zoom_button: zoom, surface };
    if p.ui.set(ui).is_err() {
        unreachable!("the widgets of a new page");
    }

    canvas_drag_attach(&p);
    canvas_menu_attach(&p);
    canvas_keys_attach(&p, &root_widget);

    canvas_page_set_on(&root, p.clone());
    let a = w.clone();
    root.connect_destroy(move |r| with(&a, |p| on_root_destroy(r.upcast_ref(), p)));
    let a = w.clone();
    root.connect_map(move |r| with(&a, |p| on_root_map(r.upcast_ref(), p)));
    // SAFETY: the application's array of page roots (it holds no reference)
    unsafe {
        if (*app).canvas_pages.is_null() {
            (*app).canvas_pages = glib::ffi::g_ptr_array_new().cast();
        }
        let ptr: *mut Widget = root_widget.to_glib_none().0;
        glib::ffi::g_ptr_array_add((*app).canvas_pages.cast(), ptr.cast());
    }
    (p, root_widget)
}

/// Open the note in dir in a tab (or show its tab); its page root (in no
/// notebook when the application has no editor panel: the caller puts it in one)
pub fn canvas_view_open_dir(app: *mut AppData, dir: &Path, title: Option<&str>) -> Option<gtk::Widget> {
    adopt();
    if app.is_null() || app_notebook(app).is_none() {
        return None;
    }
    let mut p = find_page(app, dir);
    if let Some(found) = p.as_ref().filter(|p| !page_shown(p)) {
        // Open in another workspace: it moves to this one
        close_page(found);
        p = None;
    }
    let (p, root) = match p {
        Some(p) => {
            let root = p.root()?;
            (p, root)
        }
        None => {
            let (p, root) = page_new(app);
            // SAFETY: the application
            unsafe { add_page_like_file(app, &root, Some(&p.ui().tab_label)) };
            canvas_page_load(&p, dir, title);
            (p, root)
        }
    };
    set_title(&p, title);
    if let Some(nb) = notebook_of(&root) {
        nb.set_current_page(nb.page_num(&root));
    }
    match p.surface().first_child().as_ref().and_then(canvas_item_find) {
        Some(first) => canvas_item_select(&first),
        None => {
            p.surface().grab_focus();
        }
    }
    Some(root)
}

/// Open the note in dir in a tab (or show its tab); its page root, or NULL
///
/// # Safety
/// `app` NULL or the application; `dir`, `title` NULL or text.
pub unsafe extern "C" fn canvas_view_open(app: *mut AppData, dir: *const c_char, title: *const c_char)
                                          -> *mut Widget {
    let Some(dir) = crate::glib::cstr(dir) else {
        return null_mut();
    };
    let title = crate::glib::cstr(title).map(String::from_utf8_lossy);
    match canvas_view_open_dir(app, &crate::glib::path_from_bytes(dir), title.as_deref()) {
        // In no notebook: handed over floating, as gtk_*_new() returns it
        Some(root) if root.parent().is_none() => crate::gtk_glue::to_c(root),
        // Held by its notebook
        Some(root) => root.to_glib_none().0,
        None => null_mut(),
    }
}

/// The note folder of a Canvas tab, or None for another page
pub fn canvas_view_page_dir_of(page: &gtk::Widget) -> Option<PathBuf> {
    canvas_page_of(page).filter(|p| !p.closed.get()).and_then(|p| p.dir())
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn canvas_view_save(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    for p in open_pages(app) {
        canvas_page_save_now(&p);
    }
}

/// The note's directory is path, or under it
fn dir_within(dir: Option<&Path>, path: &[u8]) -> bool {
    let Some(dir) = dir else {
        return false;
    };
    let d = crate::glib::path_bytes(dir);
    d.starts_with(path) && (d.len() == path.len() || d[path.len()] == b'/')
}

/// # Safety
/// `app` NULL or the application; `path` NULL or text.
pub unsafe extern "C" fn canvas_view_close_path(app: *mut AppData, path: *const c_char) -> Gboolean {
    let Some(path) = crate::glib::cstr(path) else {
        return 0;
    };
    if app.is_null() {
        return 0;
    }
    let mut closed = false;
    for p in open_pages(app).into_iter().rev() {
        if !p.closed.get() && dir_within(p.dir().as_deref(), path) {
            close_page(&p);
            closed = true;
        }
    }
    closed as Gboolean
}

/// # Safety
/// `app` NULL or the application; the paths and title NULL or text.
pub unsafe extern "C" fn canvas_view_path_moved(app: *mut AppData, old_path: *const c_char, new_path: *const c_char,
                                                title: *const c_char) {
    let (Some(old_b), Some(new_b)) = (crate::glib::cstr(old_path), crate::glib::cstr(new_path)) else {
        return;
    };
    if app.is_null() {
        return;
    }
    let title = crate::glib::cstr(title).map(String::from_utf8_lossy);
    for p in open_pages(app) {
        let Some(old) = p.dir().filter(|d| dir_within(Some(d), old_b)) else {
            continue;
        };
        let old = crate::glib::path_bytes(&old).into_owned();
        let rest = &old[old_b.len()..];
        let dir = crate::glib::path_from_bytes(&[new_b, rest].concat());
        *p.dir.borrow_mut() = Some(dir.clone());
        for it in canvas_items(p.surface().upcast_ref()) {
            canvas_item_set_dir(&it, Some(&dir));
        }
        if rest.is_empty() {
            set_title(&p, title.as_deref());
        }
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn canvas_view_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return 0;
    }
    let mut p = focused_page(app);
    if p.is_none() {
        // Else the current page of the preview notebook
        p = app_notebook(app)
            .and_then(|nb| nb.nth_page(nb.current_page()))
            .and_then(|page| canvas_page_of(&page))
            .filter(|p| p.root().is_some_and(|r| r.is_mapped()));
    }
    match p.filter(|p| !p.closed.get()) {
        Some(p) => {
            close_page(&p);
            1
        }
        None => 0,
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn canvas_view_claims_key(app: *mut AppData, keyval: c_uint, state: gdk::GdkModifierType)
                                                -> Gboolean {
    let p = if app.is_null() { None } else { focused_page(app) };
    (p.is_some_and(|p| p.has_dir()) && canvas_keys_zoom_step(keyval, state) != c_int::MIN) as Gboolean
}

/// The free function of an array of widgets it holds a reference on
unsafe extern "C" fn unref_object(o: glib::ffi::gpointer) {
    gobject::g_object_unref(o.cast());
}

/// # Safety
/// `app`, `ws` NULL or valid.
pub unsafe extern "C" fn canvas_view_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let Some(nb) = app_notebook(app) else {
        return;
    };
    for i in (0..nb.n_pages()).rev() {
        let Some(page) = nb.nth_page(Some(i)) else {
            continue;
        };
        if canvas_page_of(&page).is_some() {
            if (*ws).canvas_pages.is_null() {
                (*ws).canvas_pages = glib::ffi::g_ptr_array_new_with_free_func(Some(unref_object)).cast();
            }
            let ptr: *mut Widget = page.to_glib_full();
            glib::ffi::g_ptr_array_insert((*ws).canvas_pages.cast(), 0, ptr.cast());
            nb.remove_page(Some(i));
        }
    }
}

/// # Safety
/// `app`, `ws` NULL or valid.
pub unsafe extern "C" fn canvas_view_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).canvas_pages.is_null() {
        return;
    }
    let Some(nb) = app_notebook(app) else {
        return;
    };
    let kept = (*ws).canvas_pages;
    for root in ptr_widgets(kept) {
        let Some(p) = canvas_page_of(&root) else {
            continue;
        };
        nb.append_page(&root, Some(&p.ui().tab_label));
        nb.set_tab_reorderable(&root, true);
        nb.set_tab_detachable(&root, true);
    }
    glib::ffi::g_ptr_array_unref(kept.cast());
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
        glib::ffi::g_ptr_array_unref((*ws).canvas_pages.cast());
        (*ws).canvas_pages = null_mut();
    }
}
