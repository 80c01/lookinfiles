//! The Canvas tabs of the editor area (canvas/canvas_view.rs): its
//! widgets, the tool bar and panel actions, and the public API. The core is
//! in canvas_page.rs, the keys in canvas_keys.rs, the pointer in
//! canvas_drag.rs.
//!
//! The page (canvas_page_private.rs) is held by its root; the handlers
//! hold it weakly.

#![forbid(unsafe_code)]

use crate::canvas::canvas_bind::canvas_bind_release;
use crate::canvas::canvas_doc::BlockKind;
use crate::canvas::canvas_doc::CanvasDoc;
use crate::canvas::canvas_export::canvas_export_picture;
use crate::canvas::canvas_format_bar::CanvasFormatBar;
use crate::canvas::canvas_geometry::canvas_align_grouped;
use crate::canvas::canvas_geometry::AlignTo;
use crate::canvas::canvas_item::canvas_items;
use crate::canvas::canvas_keys::canvas_keys_zoom_step;
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_table::TableEdit;
use crate::canvas::canvas_table::{canvas_table_widget_apply, canvas_table_widget_can};
use crate::canvas::canvas_table_bar::CanvasTableBar;
use crate::canvas::canvas_text::{
    canvas_text_apply_preset, canvas_text_indent, canvas_text_insert_list, canvas_text_toggle_checkbox,
    canvas_text_toggle_style,
};
use crate::canvas::canvas_viewport::CanvasViewport;
use crate::core::app_slots::Slot;
use crate::core::app_types::{App, VirtualLayout};
use crate::editor::editor_defs::app_window;
use crate::editor::editor_notebooks::{add_page_like_file, remove_page};
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::gettext::tr;
use crate::glib::printf_s;
use crate::gtk_glue::{
    adopt, widget_array, widget_array_add, widget_array_free, widget_array_insert_held, widget_array_remove,
};
use crate::theme::icons::icon_label;
use crate::theme::theme::theme_add_css_str;
use crate::widgets::dialog::AppDialog;
use gtk4 as gtk;
use gtk4::gdk::{Key, ModifierType};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::ResponseType;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

const TAB_MAX_CHARS: i32 = 24;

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
    );
    // A line or an arrow shows its handles instead (canvas_line.rs)
    theme_add_css_str(css);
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
    let before = p.current_item();
    p.focus_changed(f.as_ref());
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
        if !p.current_item().is_some_and(|now| now == before) {
            before.clear_text_selection();
        }
    }
    p.update_props();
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
    let it = p.current_item()?;
    let buffer = {
        let i = it.borrow();
        if i.kind != BlockKind::Text {
            return None;
        }
        i.buffer.clone()?
    };
    Some((it, buffer))
}

fn on_format_style(p: &CanvasPage, style_flag: CanvasStyles) {
    if let Some((it, buffer)) = current_text(p) {
        // (the pending styles kept apart: the buffer emits signals)
        let before = it.borrow().pending;
        let mut pending = before;
        canvas_text_toggle_style(&buffer, Some(&mut pending), style_flag);
        if pending != before {
            it.borrow_mut().pending = pending;
        }
    }
    p.restore_focus();
    p.update_format();
}

/// A format of the bar applied to the current text box
fn on_format(p: &CanvasPage, apply: impl FnOnce(&gtk::TextBuffer)) {
    if let Some((_, buffer)) = current_text(p) {
        apply(&buffer);
    }
    p.restore_focus();
}

/// Lines of the text box centred, or left-aligned again: undone with Ctrl+Z
fn on_format_center(p: &CanvasPage) {
    if let Some((it, _)) = current_text(p) {
        p.remember();
        let centered = it.borrow().is_centered();
        it.borrow().set_centered(!centered);
        p.schedule_save();
    }
    p.restore_focus();
    p.update_format();
}

/// A row or column added or deleted from the table bar: undone with Ctrl+Z
fn on_table_action(p: &CanvasPage, action: TableEdit) {
    let Some(it) = p.current_item() else {
        return;
    };
    let (kind, frame, content) = {
        let i = it.borrow();
        (i.kind, i.frame_widget(), i.content_widget())
    };
    let (BlockKind::Table, Some(frame), Some(content)) = (kind, frame, content) else {
        return;
    };
    if !canvas_table_widget_can(&content, action) {
        return;
    }
    p.remember();
    // What the frame adds around the cells (border, resize corner)
    let extra = (frame.height() - content.height()).max(0);
    canvas_table_widget_apply(&content, action);
    if action == TableEdit::RowAbove || action == TableEdit::RowBelow || action == TableEdit::RowDelete {
        // The frame height is a minimum: fit it to the rows left, so a
        // deleted row leaves no gap at the bottom
        let (min_h, _, _, _) = content.measure(gtk::Orientation::Vertical, -1);
        it.borrow_mut().h = (min_h + extra).max(40);
        it.place();
        p.update_extent();
    }
    p.update_props();
}

/// A style picked in the panel: for the next shapes, and the selected ones
fn on_props_shape_style(p: &CanvasPage, style: &CanvasShapeStyle) {
    p.style.set(*style);
    if p.tool.get().draws() {
        return;
    }
    let mut changed = false;
    for it in p.selected() {
        if it.borrow().kind != BlockKind::Shape {
            continue;
        }
        if !changed {
            p.remember();
        }
        changed = true;
        it.apply_style(style);
    }
    if changed {
        p.schedule_save();
    }
    p.restore_focus();
}

/// Align or distribute the selected blocks
fn on_props_align(p: &CanvasPage, op: AlignTo) {
    let sel = p.selected_movable();
    if sel.len() >= 2 {
        let mut rects: Vec<_> = sel.iter().map(|it| it.borrow().rect()).collect();
        for (r, it) in rects.iter_mut().zip(&sel) {
            r.w = it.borrow().w; // the width given, the height at least the frame's
        }
        let groups: Vec<i32> = sel.iter().map(|it| it.borrow().group).collect();
        p.remember();
        // A group aligns as one box, its blocks kept in place in it
        canvas_align_grouped(&mut rects, &groups, op);
        for (it, r) in sel.iter().zip(&rects) {
            {
                let mut i = it.borrow_mut();
                i.x = r.x;
                i.y = r.y;
            }
            it.place();
        }
        canvas_bind_release(&sel);
        p.update_extent();
        p.schedule_save();
    }
    p.restore_focus();
}

/// A notice of the application
fn notice(app: App, text: &str) {
    crate::core::app_events::notice(app, Some(text.as_bytes()), false);
}

/// An export, once the page is drawn without the selection: the page root
/// kept alive meanwhile, nothing done if another note was opened
fn export_now(root: &gtk::Widget, generation: u32, svg: bool) {
    let Some(p) = CanvasPage::of(root) else {
        return;
    };
    if p.closed.get() || p.generation.get() != generation {
        return;
    }
    let Some(dir) = p.dir() else {
        return;
    };
    let ext = if svg { "svg" } else { "png" };
    let export = CanvasDoc::export_path(&dir, Some(&glib::home_dir()), ext);
    let name = export.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let text = match canvas_export_picture(p.surface().upcast_ref(), &export, svg) {
        Ok(()) => tr("Canvas exported to %s").replacen("%s", &name, 1),
        Err(error) => tr("Canvas export failed: %s").replacen("%s", error.message(), 1),
    };
    notice(p.app, &text);
}

/// Export to the home folder, once the page is drawn again unselected (the
/// idle comes after the redraw)
fn on_toolbar_export(p: &CanvasPage, svg: bool) {
    if !p.has_dir() {
        return;
    }
    p.deselect();
    p.update_props();
    let (Some(root), generation) = (p.root(), p.generation.get()) else {
        return;
    };
    glib::idle_add_local_full(glib::Priority::DEFAULT_IDLE, move || {
        export_now(&root, generation, svg);
        glib::ControlFlow::Break
    });
}

// --- Page setup and API ----------------------------------------------------

/// The notebook holding page, or None
fn notebook_of(page: &gtk::Widget) -> Option<gtk::Notebook> {
    let nb = page.parent()?.ancestor(gtk::Notebook::static_type()).and_downcast::<gtk::Notebook>()?;
    nb.page_num(page).is_some().then_some(nb)
}

/// In the window: a tab of the workspace shown
fn page_shown(p: &CanvasPage) -> bool {
    app_window(p.app).is_some_and(|w| {
        p.surface().root().is_some_and(|r| r.upcast_ref::<gtk::Widget>() == w.upcast_ref::<gtk::Widget>())
    })
}

/// The page roots of the application
fn pages(app: App) -> Vec<gtk::Widget> {
    widget_array(&app.pages.canvas)
}

/// The open pages
fn open_pages(app: App) -> Vec<Rc<CanvasPage>> {
    pages(app).iter().filter_map(CanvasPage::of).filter(|p| !p.closed.get()).collect()
}

/// The open page of the note in dir (any workspace)
fn find_page(app: App, dir: &Path) -> Option<Rc<CanvasPage>> {
    open_pages(app).into_iter().find(|p| p.dir.borrow().as_deref() == Some(dir))
}

/// The page holding the keyboard focus
fn focused_page(app: App) -> Option<Rc<CanvasPage>> {
    let f = gtk::prelude::GtkWindowExt::focus(&app_window(app)?)?;
    pages(app).iter().find(|root| f == **root || f.is_ancestor(*root)).and_then(CanvasPage::of)
}

fn set_title(p: &CanvasPage, title: Option<&str>) {
    let Some(title) = title else {
        return;
    };
    let ui = p.ui();
    ui.title.set_text(title);
    ui.tab_text.set_text(title);
    // As wide as the name (up to TAB_MAX_CHARS) even when tabs are crowded
    ui.tab_text.set_width_chars((title.chars().count() as i32).min(TAB_MAX_CHARS));
    ui.tab_label.set_tooltip_text(Some(title));
}

/// Save the page and take it out of its notebook, or of the hidden
/// workspace keeping it
fn close_page(p: &CanvasPage) {
    let app = p.app;
    p.save_now();
    p.prune_media();
    p.closed.set(true);
    let Some(root) = p.root() else {
        return;
    };
    widget_array_remove(&app.pages.canvas, &root);
    let n_ws = app.workspaces.count.get().max(0) as usize;
    let nb = notebook_of(&root);
    if nb.is_some() && page_shown(p) {
        remove_page(app, &root);
    } else if let Some(nb) = nb {
        // In the editor panel of a hidden workspace: a notebook left empty
        // goes when the workspace shows again
        nb.remove_page(nb.page_num(&root));
    } else {
        for i in 0..n_ws {
            widget_array_remove(&app.workspaces.layouts[i].canvas_pages, &root);
        }
    }
}

/// Whether p may close: saved, or the user gives up its last changes
fn confirm_close(p: &CanvasPage) -> bool {
    let Err(error) = p.try_save() else { return true };
    let dlg = AppDialog::new(Some(&tr("Canvas Not Saved")), app_window(p.app).as_ref());
    let cancel = dlg.add_button(&tr("_Cancel"), ResponseType::Cancel);
    dlg.add_button(&tr("Close _Without Saving"), ResponseType::Ok);
    let question =
        printf_s(&tr("%s cannot be saved. Close it and lose its last changes?"), p.ui().title.text().as_bytes());
    for text in [&*String::from_utf8_lossy(&question), error.message()] {
        let label = gtk::Label::new(Some(text));
        label.set_wrap(true);
        label.set_max_width_chars(60);
        label.set_xalign(0.0);
        label.set_margin_top(14);
        label.set_margin_bottom(14);
        label.set_margin_start(16);
        label.set_margin_end(16);
        dlg.content_area().append(&label);
    }
    // Destructive choice: Enter keeps the changes
    dlg.set_default_response(ResponseType::Cancel);
    let response = dlg.run(Some(&cancel));
    dlg.destroy();
    response == ResponseType::Ok
}

/// Close a page the user asked to close; false when it stays open
fn close_asked(p: &CanvasPage) -> bool {
    if !confirm_close(p) {
        return false;
    }
    // (it may have closed while the dialog was open)
    if !p.closed.get() {
        close_page(p);
    }
    true
}

/// Save every open note, before they all close: false when one cannot be
/// saved and the user keeps it open
pub fn canvas_view_confirm_close(app: App) -> bool {
    open_pages(app).iter().all(|p| confirm_close(p))
}

/// The tab menu closes a page
fn on_menu_close(page: &gtk::Widget) {
    if let Some(p) = CanvasPage::of(page).filter(|p| !p.closed.get()) {
        close_asked(&p);
    }
}

/// The tab menu, as for an editor tab: move, close
fn on_label_right_click(p: &CanvasPage) {
    let (Some(root), false) = (p.root(), p.closed.get()) else {
        return;
    };
    let ui = p.ui();
    editor_page_show_context_menu(p.app, &root, ui.tab_label.upcast_ref(), Some(Rc::new(on_menu_close)));
}

fn on_root_destroy(root: &gtk::Widget, p: &CanvasPage) {
    p.closed.set(true);
    if let Some(id) = p.save_source.borrow_mut().take() {
        id.remove();
    }
    widget_array_remove(&p.app.pages.canvas, root);
}

/// The tab label: the icon and the canvas name; its text label
fn tab_label_new() -> (gtk::Widget, gtk::Label) {
    let label: gtk::Widget = icon_label("document-edit", Some("Canvas")).upcast();
    let text = label.last_child().and_downcast::<gtk::Label>().unwrap_or_default();
    text.set_ellipsize(gtk::pango::EllipsizeMode::End);
    text.set_max_width_chars(TAB_MAX_CHARS);
    (label, text)
}

/// A new page, in no notebook yet, and its root (the page holds it weakly)
/// A callback of a part of page w, given what it tells
fn told<A>(w: &Weak<CanvasPage>, f: impl Fn(&CanvasPage, A) + 'static) -> Box<dyn Fn(A)> {
    let w = w.clone();
    Box::new(move |arg| with(&w, |p| f(p, arg)))
}

/// A callback of a part of page w, told nothing
fn asked(w: &Weak<CanvasPage>, f: impl Fn(&CanvasPage) + 'static) -> Box<dyn Fn()> {
    let w = w.clone();
    Box::new(move || with(&w, |p| f(p)))
}

fn toolbar_new(w: &Weak<CanvasPage>) -> CanvasToolbar {
    CanvasToolbar::new(CanvasToolbarCallbacks {
        on_tool: told(w, |p, tool| p.set_tool(tool)),
        on_toggle_grid: told(w, |p, on| p.snap_grid.set(on)),
        on_export: told(w, on_toolbar_export),
    })
}

fn props_new(w: &Weak<CanvasPage>) -> CanvasProps {
    CanvasProps::new(CanvasPropsCallbacks {
        on_shape_style: Box::new({
            let w = w.clone();
            move |style| with(&w, |p| on_props_shape_style(p, style))
        }),
        on_align: told(w, on_props_align),
        on_order: told(w, |p, order| {
            p.reorder_selected(order);
            p.restore_focus();
        }),
        on_lock: asked(w, |p| {
            p.toggle_lock();
            p.restore_focus();
        }),
        on_group: told(w, |p, group| {
            if group {
                p.group_selected();
            } else {
                p.ungroup_selected();
            }
            p.restore_focus();
        }),
        on_crop: asked(w, |p| p.open_crop(p.current_item().as_ref())),
    })
}

fn format_bar_new(w: &Weak<CanvasPage>) -> CanvasFormatBar {
    CanvasFormatBar::new(CanvasFormatBarCallbacks {
        on_style: told(w, on_format_style),
        on_preset: told(w, |p, preset| on_format(p, |buf| canvas_text_apply_preset(buf, preset))),
        on_list: Box::new({
            let w = w.clone();
            move |prefix| with(&w, |p| on_format(p, |buf| canvas_text_insert_list(buf, prefix)))
        }),
        on_indent: told(w, |p, step| on_format(p, |buf| canvas_text_indent(buf, step))),
        on_checkbox: asked(w, |p| {
            on_format(p, |buf| {
                canvas_text_toggle_checkbox(buf);
            })
        }),
        on_center: asked(w, on_format_center),
    })
}

/// The status bar (bottom): the canvas name (returned) and zoom
fn status_bar_new(w: &Weak<CanvasPage>, zoom: &gtk::Button) -> (gtk::Box, gtk::Label) {
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bar.add_css_class("canvas-statusbar");
    let title = gtk::Label::new(None);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_xalign(0.0);
    title.set_hexpand(true);
    bar.append(&title);
    zoom.add_css_class("flat");
    zoom.set_tooltip_text(Some(&tr("Zoom: Ctrl+Wheel, Ctrl+= / Ctrl+-; Click: 100% (Ctrl+0)")));
    let a = w.clone();
    zoom.connect_clicked(move |_| {
        with(&a, |p| {
            p.ui().viewport.zoom_step(0);
            p.surface().grab_focus();
        })
    });
    bar.append(zoom);
    (bar, title)
}

/// The label of the page's tab, and its text; a right click opens its menu,
/// a middle click closes it
fn page_tab_new(w: &Weak<CanvasPage>) -> (gtk::Widget, gtk::Label) {
    let (tab_label, tab_text) = tab_label_new();
    let mclick = gtk::GestureClick::new();
    mclick.set_button(gtk::gdk::BUTTON_MIDDLE);
    let a = w.clone();
    mclick.connect_released(move |g, _, _, _| {
        g.set_state(gtk::EventSequenceState::Claimed);
        with(&a, |p| {
            if !p.closed.get() {
                close_asked(p);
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
    (tab_label, tab_text)
}

/// A new page and its root (floating until a notebook takes it)
fn page_new(app: App) -> (Rc<CanvasPage>, gtk::Widget) {
    canvas_view_ensure_css();
    let p = CanvasPage::new(app);
    let w = &p.this;

    // The root stays floating until a notebook takes it
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.add_css_class("canvas-page");
    root.set_hexpand(true);
    root.set_vexpand(true);

    // Floating tool bar (top) and properties panel (right) over the page
    let toolbar = toolbar_new(w);
    let props = props_new(w);
    let format_bar = format_bar_new(w);
    let table_bar = CanvasTableBar::new(told(w, on_table_action));

    let surface = gtk::Fixed::new();
    surface.add_css_class("canvas-surface");
    surface.set_focusable(true);
    surface.set_hexpand(true);
    surface.set_vexpand(true);
    let rotate = CanvasRotateState::default();

    let zoom = gtk::Button::with_label("100%");
    let viewport = CanvasViewport::new(
        &surface,
        Some(Box::new(glib::clone!(
            #[weak]
            zoom,
            move |scale| {
                zoom.set_label(&format!("{}%", (scale * 100.0 + 0.5) as i32));
            }
        ))),
    );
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

    let (bar, title) = status_bar_new(w, &zoom);
    root.append(&bar);

    let (tab_label, tab_text) = page_tab_new(w);
    let root_widget: gtk::Widget = root.clone().upcast();
    let ui = CanvasPageUi {
        root: root_widget.downgrade(),
        title,
        tab_label,
        tab_text,
        toolbar,
        props,
        format_bar,
        table_bar,
        rotate,
        viewport,
        zoom_button: zoom,
        surface,
    };
    if p.ui.set(ui).is_err() {
        unreachable!("the widgets of a new page");
    }

    p.attach_drag();
    p.attach_menu();
    p.attach_keys(&root_widget);

    CanvasPage::set_on(&root, p.clone());
    let a = w.clone();
    root.connect_destroy(move |r| with(&a, |p| on_root_destroy(r.upcast_ref(), p)));
    let a = w.clone();
    root.connect_map(move |r| with(&a, |p| on_root_map(r.upcast_ref(), p)));
    widget_array_add(&app.pages.canvas, &root_widget); // it holds no reference;
    (p, root_widget)
}

/// Open the note in dir in a tab (or show its tab); its page root (in no
/// notebook when the application has no editor panel: the caller puts it in one)
pub fn canvas_view_open_dir(app: App, dir: &Path, title: Option<&str>) -> Option<gtk::Widget> {
    adopt();
    app.frame.notebook.get()?;
    let mut p = find_page(app, dir);
    if let Some(found) = p.as_ref().filter(|p| !page_shown(p)) {
        // Open in another workspace: it moves to this one
        if !close_asked(found) {
            return None;
        }
        p = None;
    }
    let (p, root) = match p {
        Some(p) => {
            let root = p.root()?;
            (p, root)
        }
        None => {
            let (p, root) = page_new(app);
            add_page_like_file(app, &root, Some(&p.ui().tab_label));
            p.load(dir, title);
            (p, root)
        }
    };
    set_title(&p, title);
    if let Some(nb) = notebook_of(&root) {
        nb.set_current_page(nb.page_num(&root));
    }
    match p.surface().first_child().as_ref().and_then(CanvasItemRef::find) {
        Some(first) => first.select(),
        None => {
            p.surface().grab_focus();
        }
    }
    Some(root)
}

/// The note folder of a Canvas tab, or None for another page
pub fn canvas_view_page_dir_of(page: &gtk::Widget) -> Option<PathBuf> {
    CanvasPage::of(page).filter(|p| !p.closed.get()).and_then(|p| p.dir())
}

/// Save every open note
pub fn canvas_view_save(app: App) {
    for p in open_pages(app) {
        p.save_now();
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

/// Save and close the notes in path, a note or a folder of them; whether
/// one was open
pub fn canvas_view_close_path(app: App, path: &[u8]) -> bool {
    let mut closed = false;
    for p in open_pages(app).into_iter().rev() {
        if !p.closed.get() && dir_within(p.dir().as_deref(), path) {
            close_page(&p);
            closed = true;
        }
    }
    closed
}

/// The open notes in old_path (a note or a folder of them) follow it to
/// new_path; title: the note's new one (None: kept)
pub fn canvas_view_path_moved(app: App, old_path: &[u8], new_path: &[u8], title: Option<&str>) {
    for p in open_pages(app) {
        let Some(old) = p.dir().filter(|d| dir_within(Some(d), old_path)) else {
            continue;
        };
        let old = crate::glib::path_bytes(&old).into_owned();
        let rest = &old[old_path.len()..];
        let dir = crate::glib::path_from_bytes(&[new_path, rest].concat());
        *p.dir.borrow_mut() = Some(dir.clone());
        for it in canvas_items(p.surface().upcast_ref()) {
            it.set_dir(Some(&dir));
        }
        if rest.is_empty() {
            set_title(&p, title);
        }
    }
}

/// Close the Canvas tab with the focus, else the one shown in the preview
/// notebook (Ctrl+W)
pub fn canvas_view_close_shown(app: App) -> bool {
    let mut p = focused_page(app);
    if p.is_none() {
        // Else the current page of the preview notebook
        p = app
            .frame
            .notebook
            .get()
            .and_then(|nb| nb.nth_page(nb.current_page()))
            .and_then(|page| CanvasPage::of(&page))
            .filter(|p| p.root().is_some_and(|r| r.is_mapped()));
    }
    match p.filter(|p| !p.closed.get()) {
        Some(p) => {
            close_asked(&p);
            true
        }
        None => false,
    }
}

/// A zoom key of the Canvas tab with the focus
pub fn canvas_view_claims_key(app: App, keyval: Key, state: ModifierType) -> bool {
    let p = focused_page(app);
    p.is_some_and(|p| p.has_dir()) && canvas_keys_zoom_step(keyval, state) != i32::MIN
}

/// Canvas tabs of the preview notebook leave it with their workspace (ws NULL
/// or one of its workspaces)
pub fn canvas_view_workspace_hidden(notebook: &Slot<gtk4::Notebook>, ws: &VirtualLayout) {
    let w = ws;
    let Some(nb) = notebook.get() else {
        return;
    };
    for i in (0..nb.n_pages()).rev() {
        let Some(page) = nb.nth_page(Some(i)) else {
            continue;
        };
        if CanvasPage::of(&page).is_some() {
            widget_array_insert_held(&w.canvas_pages, 0, &page); // a reference of the list's
            nb.remove_page(Some(i));
        }
    }
}

/// ... and come back with it (as canvas_view_workspace_hidden())
pub fn canvas_view_workspace_shown(notebook: &Slot<gtk4::Notebook>, ws: &VirtualLayout) {
    let w = ws;
    if w.canvas_pages.is_empty() {
        return;
    }
    let Some(nb) = notebook.get() else {
        return;
    };
    for root in widget_array(&w.canvas_pages) {
        let Some(p) = CanvasPage::of(&root) else {
            continue;
        };
        nb.append_page(&root, Some(&p.ui().tab_label));
        nb.set_tab_reorderable(&root, true);
        nb.set_tab_detachable(&root, true);
    }
    widget_array_free(&w.canvas_pages);
}

/// ... and close with it, saved first (as canvas_view_workspace_hidden())
pub fn canvas_view_workspace_removed(app: App, ws: &VirtualLayout) {
    // Its tabs close with it: every change saved first
    canvas_view_save(app);
    let current = {
        let cur = app.workspaces.current.get();
        cur >= 0 && cur < app.workspaces.count.get() && std::ptr::eq(ws, &app.workspaces.layouts[cur as usize])
    };
    if current {
        canvas_view_workspace_hidden(&app.frame.notebook, ws);
    }
    {
        let w = ws;
        widget_array_free(&w.canvas_pages);
    }
}
