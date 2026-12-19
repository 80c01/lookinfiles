//! Core of the Canvas page (canvas/canvas_page_private.rs): focus,
//! selection, undo history, saving, new blocks, the tool.
//!
//! The page is shared through an Rc held by its root (canvas_page_of());
//! its handlers hold it weakly. No RefCell of the page or of a block is
//! borrowed across a call that can emit a signal (focus, widgets removed).

use crate::canvas::canvas_bind::{canvas_bind_follow, canvas_bind_forget, canvas_bind_release};
use crate::canvas::canvas_crop::canvas_crop_dialog_show;
use crate::canvas::canvas_doc::{canvas_doc_new_media_path, CanvasBlock, CanvasDoc};
use crate::canvas::canvas_geometry::CanvasRect;
use crate::canvas::canvas_history::CanvasHistory;
use crate::canvas::canvas_item::{canvas_item_bounds, canvas_item_box, canvas_item_centered,
                                 canvas_item_edit, canvas_item_find, canvas_item_new, canvas_item_place,
                                 canvas_item_select, canvas_item_set_locked, canvas_items, canvas_items_doc};
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_rotate::{canvas_rotate_hide, canvas_rotate_update};
use crate::canvas::canvas_text::canvas_text_active_styles;
use crate::canvas::canvas_toolbar::{canvas_tool_draws, canvas_tool_shape};
use crate::core::app_events::{app_emit, APP_EVENT_PREVIEW_STALE};
use crate::core::app_types::AppData;
use crate::explorer::tree_nav::tree_nav_selected;
use crate::gtk_glue::{rust_data, set_rust_data};
use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_int, c_uint};
use std::path::Path;
use std::rc::Rc;

const SAVE_DELAY_MS: u64 = 800; // autosave after the last change
const PAGE_MARGIN: c_int = 400; // room around blocks
const MAX_NEW_IMAGE_WIDTH: c_int = 640;
const HISTORY_LIMIT: c_uint = 100; // undo steps kept
/// The key of the page on its root
const PAGE_DATA: &str = "canvas-page";

/// A warning of the default domain (as g_warning() in C)
fn warn(message: &str) {
    glib::g_log!(glib::LogLevel::Warning, "{}", message);
}

/// The items of the page surface, in drawing order
fn items(p: &CanvasPage) -> Vec<CanvasItemRef> {
    canvas_items(p.surface().upcast_ref())
}

/// A new page (no widgets yet: canvas_view.rs builds them)
pub fn canvas_page_new(app: *mut AppData) -> Rc<CanvasPage> {
    Rc::new_cyclic(|this| CanvasPage {
        app,
        this: this.clone(),
        ui: OnceCell::new(),
        dir: RefCell::new(None),
        snap_grid: Cell::new(true),
        save_source: RefCell::new(None),
        generation: Cell::new(0),
        dirty: Cell::new(false),
        loading: Cell::new(false),
        closed: Cell::new(false),
        tool: Cell::new(CANVAS_TOOL_SELECT),
        style: Cell::new(CanvasShapeStyle::default()),
        drag: RefCell::new(CanvasDrag::default()),
        selection: RefCell::new(Vec::new()),
        history: RefCell::new(CanvasHistory::new(HISTORY_LIMIT)),
        last_focus: glib::WeakRef::new(),
        focus_watched: Cell::new(false),
        pointer_in: Cell::new(false),
        pointer_x: Cell::new(0.0),
        pointer_y: Cell::new(0.0),
    })
}

impl Drop for CanvasPage {
    fn drop(&mut self) {
        if let Some(id) = self.save_source.get_mut().take() {
            id.remove();
        }
    }
}

/// w holds page p from now on (the page root)
pub fn canvas_page_set_on(w: &impl IsA<gtk::Widget>, p: Rc<CanvasPage>) {
    set_rust_data(w.upcast_ref::<gtk::Widget>(), PAGE_DATA, p);
}

/// The page of a page root, or None for another widget
pub fn canvas_page_of(w: &impl IsA<gtk::Widget>) -> Option<Rc<CanvasPage>> {
    rust_data::<_, CanvasPage>(w.upcast_ref::<gtk::Widget>(), PAGE_DATA)
}

// --- Focus -----------------------------------------------------------------

pub fn canvas_page_focused_widget(p: &CanvasPage) -> Option<gtk::Widget> {
    p.root()?.root()?.focus()
}

fn in_surface(p: &CanvasPage, w: &gtk::Widget) -> bool {
    w.is_ancestor(p.surface())
}

pub fn canvas_page_focused_item(p: &CanvasPage) -> Option<CanvasItemRef> {
    let f = canvas_page_focused_widget(p)?;
    if in_surface(p, &f) {
        canvas_item_find(&f)
    } else {
        None
    }
}

/// The focused block, or the one last focused while the focus is out of
/// the page (on the toolbar or one of its menus)
pub fn canvas_page_current_item(p: &CanvasPage) -> Option<CanvasItemRef> {
    if let Some(it) = canvas_page_focused_item(p) {
        return Some(it);
    }
    let last = p.last_focus.upgrade()?;
    if in_surface(p, &last) {
        canvas_item_find(&last)
    } else {
        None
    }
}

pub fn canvas_page_restore_focus(p: &CanvasPage) {
    if let Some(last) = p.last_focus.upgrade() {
        if in_surface(p, &last) {
            last.grab_focus();
        }
    }
}

/// The surface focused (no block)
fn focus_surface(p: &CanvasPage) {
    if let Some(root) = p.surface().root() {
        root.set_focus(Some(p.surface()));
    }
}

pub fn canvas_page_deselect(p: &CanvasPage) {
    canvas_page_selection_clear(p);
    p.last_focus.set(None);
    focus_surface(p);
}

/// Focus the next (step 1) or previous (-1) block after from (None: the
/// first or the last)
pub fn canvas_page_focus_next(p: &CanvasPage, from: Option<&CanvasItemRef>, step: c_int) {
    let surface: &gtk::Widget = p.surface().upcast_ref();
    let start = from.and_then(|it| it.borrow().frame_widget());
    let mut w = start.clone();
    loop {
        w = match &w {
            None if step > 0 => surface.first_child(),
            None => surface.last_child(),
            Some(c) if step > 0 => c.next_sibling(),
            Some(c) => c.prev_sibling(),
        };
        if let Some(it) = w.as_ref().and_then(canvas_item_find) {
            canvas_item_select(&it);
            return;
        }
        if w == start {
            return;
        }
    }
}

// --- Selection -------------------------------------------------------------

fn frame_of(it: &CanvasItemRef) -> Option<gtk::Widget> {
    it.borrow().frame_widget()
}

fn in_set(p: &CanvasPage, it: &CanvasItemRef) -> bool {
    frame_of(it).is_some_and(|f| p.selection.borrow().contains(&f))
}

fn set_add(p: &CanvasPage, it: Option<&CanvasItemRef>) {
    let Some(it) = it else {
        return;
    };
    if in_set(p, it) {
        return;
    }
    let Some(frame) = frame_of(it) else {
        return;
    };
    p.selection.borrow_mut().push(frame.clone());
    frame.add_css_class(CANVAS_SELECTED_CLASS);
}

fn set_remove(p: &CanvasPage, it: &CanvasItemRef) {
    let Some(frame) = frame_of(it) else {
        return;
    };
    frame.remove_css_class(CANVAS_SELECTED_CLASS);
    let mut sel = p.selection.borrow_mut();
    if let Some(i) = sel.iter().position(|w| *w == frame) {
        sel.remove(i);
    }
}

pub fn canvas_page_selection_clear(p: &CanvasPage) {
    let sel = std::mem::take(&mut *p.selection.borrow_mut());
    for w in sel {
        w.remove_css_class(CANVAS_SELECTED_CLASS);
    }
}

fn same(a: Option<&CanvasItemRef>, b: &CanvasItemRef) -> bool {
    a.is_some_and(|a| Rc::ptr_eq(a, b))
}

pub fn canvas_page_is_selected(p: &CanvasPage, it: Option<&CanvasItemRef>) -> bool {
    it.is_some_and(|it| in_set(p, it) || same(canvas_page_current_item(p).as_ref(), it))
}

/// The selected blocks, in drawing order
pub fn canvas_page_selected(p: &CanvasPage) -> Vec<CanvasItemRef> {
    let current = canvas_page_current_item(p);
    items(p).into_iter().filter(|it| same(current.as_ref(), it) || in_set(p, it)).collect()
}

pub fn canvas_page_selected_unlocked(p: &CanvasPage) -> Vec<CanvasItemRef> {
    canvas_page_selected(p).into_iter().filter(|it| it.borrow().locked == 0).collect()
}

pub fn canvas_page_toggle_lock(p: &CanvasPage) {
    let sel = canvas_page_selected(p);
    let lock = sel.iter().any(|it| it.borrow().locked == 0);
    if !sel.is_empty() {
        canvas_page_remember(p);
    }
    for it in &sel {
        canvas_item_set_locked(it, lock);
    }
    canvas_page_schedule_save(p);
    canvas_page_update_props(p);
}

fn group(it: &CanvasItemRef) -> c_int {
    it.borrow().group
}

/// it and the blocks of its group, in drawing order
fn group_of(p: &CanvasPage, it: &CanvasItemRef) -> Vec<CanvasItemRef> {
    let g = group(it);
    items(p).into_iter().filter(|o| Rc::ptr_eq(o, it) || (g > 0 && group(o) == g)).collect()
}

/// The blocks of every group with a block selected join the selection
fn select_whole_groups(p: &CanvasPage) {
    let frames = p.selection.borrow().clone();
    let groups: HashSet<c_int> =
        frames.iter().filter_map(canvas_item_find).map(|it| group(&it)).filter(|&g| g > 0).collect();
    for it in items(p) {
        let g = group(&it);
        if g > 0 && groups.contains(&g) {
            set_add(p, Some(&it));
        }
    }
}

/// A group left with a single block is no group any more
fn prune_groups(p: &CanvasPage) {
    let all = items(p);
    let mut counts: HashMap<c_int, c_int> = HashMap::new();
    for it in &all {
        let g = group(it);
        if g > 0 {
            *counts.entry(g).or_insert(0) += 1;
        }
    }
    for it in &all {
        let g = group(it);
        if g > 0 && counts.get(&g).copied().unwrap_or(0) < 2 {
            it.borrow_mut().group = 0;
        }
    }
}

/// A group number no block has
fn next_group(p: &CanvasPage) -> c_int {
    items(p).iter().fold(0, |m, it| m.max(group(it))) + 1
}

pub fn canvas_page_selected_movable(p: &CanvasPage) -> Vec<CanvasItemRef> {
    // A group with a locked block stays where it is, all of it
    let held: HashSet<c_int> = items(p)
        .iter()
        .filter_map(|it| {
            let i = it.borrow();
            (i.locked != 0 && i.group > 0).then_some(i.group)
        })
        .collect();
    canvas_page_selected_unlocked(p).into_iter().filter(|it| group(it) <= 0 || !held.contains(&group(it))).collect()
}

pub fn canvas_page_select_alone(p: &CanvasPage, it: Option<&CanvasItemRef>) {
    canvas_page_selection_clear(p);
    let Some(it) = it else {
        return;
    };
    if group(it) <= 0 {
        return;
    }
    set_add(p, Some(it));
    select_whole_groups(p);
}

/// Boxes the selected blocks align as: a group counts once
fn align_units(sel: &[CanvasItemRef]) -> c_uint {
    let mut n = 0;
    for (i, it) in sel.iter().enumerate() {
        let g = group(it);
        let seen = g > 0 && sel[..i].iter().any(|o| group(o) == g);
        if !seen {
            n += 1;
        }
    }
    n
}

pub fn canvas_page_can_group(p: &CanvasPage) -> bool {
    let sel = canvas_page_selected(p);
    sel.iter().skip(1).any(|b| group(&sel[0]) <= 0 || group(b) != group(&sel[0]))
}

pub fn canvas_page_can_ungroup(p: &CanvasPage) -> bool {
    canvas_page_selected(p).iter().any(|it| group(it) > 0)
}

pub fn canvas_page_group_selected(p: &CanvasPage) {
    if !canvas_page_can_group(p) {
        return;
    }
    let sel = canvas_page_selected(p);
    canvas_page_remember(p);
    let g = next_group(p);
    for it in &sel {
        it.borrow_mut().group = g;
        set_add(p, Some(it));
    }
    canvas_page_schedule_save(p);
    canvas_page_update_props(p);
}

pub fn canvas_page_ungroup_selected(p: &CanvasPage) {
    if !canvas_page_can_ungroup(p) {
        return;
    }
    let sel = canvas_page_selected(p);
    canvas_page_remember(p);
    // The blocks stay selected, each on its own now
    for it in &sel {
        it.borrow_mut().group = 0;
        if sel.len() > 1 {
            set_add(p, Some(it));
        }
    }
    canvas_page_schedule_save(p);
    canvas_page_update_props(p);
}

pub fn canvas_page_select_toggle(p: &CanvasPage, it: Option<&CanvasItemRef>) {
    let Some(it) = it else {
        return;
    };
    let current = canvas_page_current_item(p);
    let members = group_of(p, it);
    if !canvas_page_is_selected(p, Some(it)) {
        set_add(p, current.as_ref());
        for m in &members {
            set_add(p, Some(m));
        }
        canvas_item_select(it);
        canvas_page_update_props(p);
        return;
    }
    // A block of a group: the whole group goes
    for m in &members {
        set_remove(p, m);
    }
    let had_current = current.as_ref().is_some_and(|c| members.iter().any(|m| Rc::ptr_eq(m, c)));
    if !had_current {
        canvas_page_update_props(p);
        return;
    }
    // The focused block left the selection: focus another one
    p.last_focus.set(None);
    let top = p.selection.borrow().last().cloned();
    if let Some(top) = top.as_ref().and_then(canvas_item_find) {
        canvas_item_select(&top);
    } else {
        focus_surface(p);
    }
}

/// Its box: x, y and its size, at least its frame's
pub fn canvas_page_item_box(it: &CanvasItemRef) -> CanvasRect {
    canvas_item_box(&it.borrow())
}

pub fn canvas_page_select_box(p: &CanvasPage, x: c_int, y: c_int, w: c_int, h: c_int, extend: bool) {
    if extend {
        set_add(p, canvas_page_current_item(p).as_ref());
    } else {
        canvas_page_selection_clear(p);
    }
    let mut last = None;
    for it in items(p) {
        if it.borrow().locked != 0 {
            continue; // a band does not take locked blocks
        }
        let b = canvas_item_bounds(&it);
        if b.x >= x && b.y >= y && b.x + b.w <= x + w && b.y + b.h <= y + h {
            set_add(p, Some(&it));
            last = Some(it);
        }
    }
    select_whole_groups(p);
    // Focus the top block, so the keys act on the selection
    let top = p.selection.borrow().last().cloned();
    if let Some(last) = last {
        canvas_item_select(&last);
    } else if let Some(top) = top.as_ref().and_then(canvas_item_find) {
        canvas_item_select(&top);
    }
    canvas_page_update_props(p);
}

pub fn canvas_page_select_all(p: &CanvasPage) {
    canvas_page_selection_clear(p);
    let mut last = None;
    for it in items(p) {
        if it.borrow().locked != 0 {
            continue;
        }
        set_add(p, Some(&it));
        last = Some(it);
    }
    // Focus the top block, so the keys act on the selection
    if let Some(last) = last {
        canvas_item_select(&last);
    }
    canvas_page_update_props(p);
}

pub fn canvas_page_focus_changed(p: &CanvasPage, f: Option<&gtk::Widget>) {
    let Some(f) = f.filter(|f| in_surface(p, f)) else {
        return;
    };
    let Some(it) = canvas_item_find(f) else {
        return;
    };
    if in_set(p, &it) {
        return;
    }
    canvas_page_selection_clear(p);
    // A block of a group: the whole group is selected
    if group(&it) > 0 {
        set_add(p, Some(&it));
        select_whole_groups(p);
    }
}

// --- Changes and saving ----------------------------------------------------

pub fn canvas_page_update_extent(p: &CanvasPage) {
    // After any change: the bound arrows follow their blocks
    canvas_bind_follow(p.surface().upcast_ref());
    let (mut w, mut h) = (0, 0);
    for it in items(p) {
        let b = canvas_item_bounds(&it);
        w = w.max(b.x + b.w);
        h = h.max(b.y + b.h);
    }
    p.surface().set_size_request(w + PAGE_MARGIN, h + PAGE_MARGIN);
}

/// Page state, as page.xml
pub fn canvas_page_state(p: &CanvasPage) -> String {
    canvas_items_doc(p.surface().upcast_ref()).to_xml()
}

pub fn canvas_page_remember(p: &CanvasPage) {
    if p.loading.get() || !p.has_dir() {
        return;
    }
    let state = canvas_page_state(p);
    p.history.borrow_mut().push(state.as_bytes());
}

/// The selected row of the explorer is dir
fn row_is(app: *mut AppData, dir: &Path) -> bool {
    if app.is_null() {
        return false;
    }
    // SAFETY: the application (AppData stays raw until step 6) and its row
    unsafe {
        let row = tree_nav_selected(app);
        !row.is_null() && crate::glib::cstr((*row).path) == Some(&*crate::glib::path_bytes(dir))
    }
}

/// false when the page cannot be saved
pub fn canvas_page_save_now(p: &CanvasPage) -> bool {
    if let Some(id) = p.save_source.borrow_mut().take() {
        id.remove();
    }
    let Some(dir) = p.dir() else {
        return true;
    };
    if !p.dirty.get() || p.closed.get() {
        return true;
    }
    let doc = canvas_items_doc(p.surface().upcast_ref());
    if let Err(error) = doc.save(&dir) {
        warn(&format!("canvas: cannot save {}: {}", dir.display(), error.message()));
        return false;
    }
    p.dirty.set(false);
    canvas_page_update_extent(p);
    // The preview of this note shows the saved page (the file watcher only
    // sees the note's folder, not page.xml in it)
    if row_is(p.app, &dir) {
        // SAFETY: the application
        unsafe { app_emit(p.app, APP_EVENT_PREVIEW_STALE) };
    }
    true
}

pub fn canvas_page_schedule_save(p: &CanvasPage) {
    if p.loading.get() || !p.has_dir() {
        return;
    }
    p.dirty.set(true);
    if let Some(id) = p.save_source.borrow_mut().take() {
        id.remove();
    }
    let weak = p.this.clone();
    let id = glib::timeout_add_local_once(std::time::Duration::from_millis(SAVE_DELAY_MS), move || {
        if let Some(p) = weak.upgrade() {
            p.save_source.borrow_mut().take();
            canvas_page_save_now(&p);
        }
    });
    *p.save_source.borrow_mut() = Some(id);
}

/// Delete the pictures no block uses, once the history is dropped
pub fn canvas_page_prune_media(p: &CanvasPage) {
    let Some(dir) = p.dir() else {
        return;
    };
    if p.closed.get() {
        return;
    }
    canvas_items_doc(p.surface().upcast_ref()).prune_media(&dir);
}

/// Text typed or a table cell edited: their own widgets undo it
fn on_item_changed(p: &CanvasPage) {
    if !p.loading.get() {
        p.history.borrow_mut().clear_redo();
    }
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
}

/// The id after the highest one on the page
fn next_id(p: &CanvasPage) -> c_int {
    items(p).iter().fold(0, |m, it| m.max(it.borrow().id)) + 1
}

/// The cursor moved or the text changed in a text box (after its own
/// handlers, which clear the pending styles)
fn watch_text(p: &CanvasPage, buf: &gtk::TextBuffer) {
    for signal in ["changed", "apply-tag", "remove-tag", "mark-set"] {
        let weak = p.this.clone();
        buf.connect_local(signal, true, move |args| {
            if signal == "mark-set" {
                let buffer = args[0].get::<gtk::TextBuffer>().ok()?;
                let mark = args[2].get::<gtk::TextMark>().ok()?;
                if mark != buffer.get_insert() && mark != buffer.selection_bound() {
                    return None;
                }
            }
            if let Some(p) = weak.upgrade().filter(|p| !p.closed.get()) {
                canvas_page_update_format(&p);
            }
            None
        });
    }
}

/// A block of the note (loading), or a new one: given a new id
fn add_item(p: &CanvasPage, b: &CanvasBlock) -> Option<CanvasItemRef> {
    let id = if p.loading.get() { 0 } else { next_id(p) };
    let weak = p.this.clone();
    let on_change: Rc<dyn Fn()> = Rc::new(move || {
        if let Some(p) = weak.upgrade() {
            on_item_changed(&p);
        }
    });
    let it = canvas_item_new(p.this.clone(), p.surface(), p.dir().as_deref(), b, Some(on_change))?;
    if id > 0 {
        it.borrow_mut().id = id;
    }
    let buffer = {
        let i = it.borrow();
        if i.kind == CANVAS_BLOCK_TEXT { i.buffer.clone() } else { None }
    };
    if let Some(buffer) = buffer {
        watch_text(p, &buffer);
    }
    Some(it)
}

fn clear_surface(p: &CanvasPage) {
    canvas_rotate_hide(p);
    canvas_page_selection_clear(p);
    p.last_focus.set(None);
    {
        let mut d = p.drag.borrow_mut();
        d.band = None;
        d.band_pending = false;
    }
    let surface = p.surface();
    while let Some(c) = surface.first_child() {
        surface.remove(&c);
    }
}

fn add_blocks(p: &CanvasPage, doc: &CanvasDoc) {
    for b in &doc.blocks {
        add_item(p, b);
    }
}

pub fn canvas_page_load(p: &CanvasPage, dir: &Path, title: Option<&str>) {
    canvas_page_save_now(p);
    canvas_page_prune_media(p);
    p.history.borrow_mut().clear();
    p.generation.set(p.generation.get().wrapping_add(1));
    p.loading.set(true);
    clear_surface(p);
    *p.dir.borrow_mut() = Some(dir.to_path_buf());
    p.ui().title.set_text(title.unwrap_or(""));

    match CanvasDoc::load(dir) {
        Ok(doc) => add_blocks(p, &doc),
        Err(error) => warn(&format!("canvas: cannot read {}: {}", dir.display(), error.message())),
    }
    p.loading.set(false);
    p.dirty.set(false);
    canvas_page_update_extent(p);
    p.ui().viewport.reset();
    canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
}

/// Put the page back in a state from the history
fn restore(p: &CanvasPage, state: Option<Vec<u8>>) {
    let Some(state) = state else {
        return;
    };
    let doc = match CanvasDoc::parse(&state) {
        Ok(doc) => doc,
        Err(error) => {
            warn(&format!("canvas: cannot restore the page: {}", error.message()));
            return;
        }
    };
    p.loading.set(true);
    clear_surface(p);
    add_blocks(p, &doc);
    p.loading.set(false);
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
    canvas_page_deselect(p);
    canvas_page_update_props(p);
}

/// A drag, a drawing, an erasure or a band under way
fn dragging(p: &CanvasPage) -> bool {
    let d = p.drag.borrow();
    d.item.is_some() || d.draw_item.is_some() || d.erasing || d.band.is_some()
}

/// Ctrl+Z (redo false) / Ctrl+Shift+Z (true)
pub fn canvas_page_undo(p: &CanvasPage, redo: bool) {
    if dragging(p) {
        return;
    }
    let can = {
        let h = p.history.borrow();
        if redo { h.can_redo() } else { h.can_undo() }
    };
    if !can {
        return;
    }
    let now = canvas_page_state(p);
    let state = {
        let mut h = p.history.borrow_mut();
        if redo { h.redo(now.as_bytes()) } else { h.undo(now.as_bytes()) }
    };
    restore(p, state);
}

// --- Blocks ----------------------------------------------------------------

/// The block of its page removed from it
pub fn canvas_page_remove_item(it: &CanvasItemRef) {
    let Some(p) = it.borrow().page.upgrade() else {
        return;
    };
    canvas_page_remember(&p);
    set_remove(&p, it);
    let (id, frame) = {
        let i = it.borrow();
        (i.id, i.frame_widget())
    };
    canvas_bind_forget(p.surface().upcast_ref(), id);
    if let Some(frame) = frame {
        p.surface().remove(&frame);
    }
    prune_groups(&p);
    canvas_page_schedule_save(&p);
}

/// The selected blocks as a document, in drawing order
pub fn canvas_page_selected_doc(p: &CanvasPage) -> CanvasDoc {
    let ids: Vec<c_int> = canvas_page_selected(p).iter().map(|it| it.borrow().id).collect();
    let all = canvas_items_doc(p.surface().upcast_ref());
    // The blocks of the page document, taken in its order
    let blocks = all.blocks.into_iter().filter(|b| ids.contains(&b.id)).collect();
    CanvasDoc { blocks }
}

/// A picture of the note in from_dir copied into the note in dir: the
/// new src, or None if it cannot be copied
fn copy_picture(dir: &Path, from_dir: &Path, src: &str) -> Option<String> {
    use gtk4::gio::prelude::FileExt;
    let ext = src.rsplit_once('.').map_or("png", |(_, e)| e);
    let dest_src = canvas_doc_new_media_path(dir, ext);
    let from = from_dir.join(src);
    let to = dir.join(&dest_src);
    if let Some(media) = to.parent() {
        let _ = std::fs::create_dir_all(media);
    }
    let copied = gtk4::gio::File::for_path(&from).copy(&gtk4::gio::File::for_path(&to), gtk4::gio::FileCopyFlags::NONE,
                                                         gtk4::gio::Cancellable::NONE, None);
    match copied {
        Ok(()) => Some(dest_src),
        Err(error) => {
            warn(&format!("canvas: cannot copy the picture {}: {}", from.display(), error.message()));
            None
        }
    }
}

/// Add copies of the blocks of doc, moved by (dx, dy), and select them;
/// returns how many
pub fn canvas_page_add_copies(p: &CanvasPage, doc: &CanvasDoc, dx: c_int, dy: c_int, from_dir: Option<&Path>)
                              -> c_uint {
    let Some(dir) = p.dir() else {
        return 0;
    };
    if doc.blocks.is_empty() {
        return 0;
    }
    let other = from_dir.filter(|&f| f != dir);
    canvas_page_remember(p);
    canvas_page_selection_clear(p);
    let mut ids: HashMap<c_int, c_int> = HashMap::new(); // old id -> new id
    let mut added = Vec::new();
    for b in &doc.blocks {
        let mut b = b.clone();
        if let (CANVAS_BLOCK_IMAGE, Some(from_dir)) = (b.kind, other) {
            let Some(src) = copy_picture(&dir, from_dir, &b.src) else {
                continue;
            };
            b.src = src;
        }
        b.x = (b.x + dx).max(0);
        b.y = (b.y + dy).max(0);
        let Some(it) = add_item(p, &b) else {
            continue;
        };
        ids.insert(b.id, it.borrow().id);
        added.push(it);
    }
    // Lines keep only the bindings to blocks copied with them; the copies
    // of a group make a new group (numbered above every group on the page,
    // so above the old numbers too)
    let mut groups: HashMap<c_int, c_int> = HashMap::new(); // old group -> new group
    let mut next = 0;
    for it in &added {
        {
            let mut i = it.borrow_mut();
            i.start_id = ids.get(&i.start_id).copied().unwrap_or(0);
            i.end_id = ids.get(&i.end_id).copied().unwrap_or(0);
        }
        let g = group(it);
        if g > 0 {
            let mut to = groups.get(&g).copied().unwrap_or(0);
            if to == 0 {
                if next == 0 {
                    next = next_group(p);
                }
                to = next;
                next += 1;
                groups.insert(g, to);
            }
            it.borrow_mut().group = to;
        }
        set_add(p, Some(it));
    }
    prune_groups(p);
    if let Some(last) = added.last() {
        canvas_item_select(last);
    }
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
    added.len() as c_uint
}

/// Delete: every selected block not locked
pub fn canvas_page_remove_selected(p: &CanvasPage) {
    let sel = canvas_page_selected_unlocked(p);
    if sel.is_empty() {
        return;
    }
    canvas_page_remember(p);
    canvas_page_selection_clear(p);
    for it in &sel {
        let (id, frame) = {
            let i = it.borrow();
            (i.id, i.frame_widget())
        };
        canvas_bind_forget(p.surface().upcast_ref(), id);
        if let Some(frame) = frame {
            p.surface().remove(&frame);
        }
    }
    prune_groups(p);
    canvas_page_deselect(p);
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
}

/// The next (step 1) or previous (-1) block on the page after w
fn sibling_block(w: &gtk::Widget, step: c_int) -> Option<gtk::Widget> {
    let mut w = w.clone();
    loop {
        w = if step > 0 { w.next_sibling() } else { w.prev_sibling() }?;
        if canvas_item_find(&w).is_some() {
            return Some(w);
        }
    }
}

/// Drawing order of the selected blocks: 2 to the front, 1 one step up, -1
/// one step down, -2 to the back
pub fn canvas_page_reorder_selected(p: &CanvasPage, where_: c_int) {
    let sel = canvas_page_selected(p);
    if !sel.is_empty() {
        canvas_page_remember(p);
    }
    let surface: &gtk::Widget = p.surface().upcast_ref();
    let n = sel.len();
    for k in 0..n {
        // Going up: the top block first, so each one can pass the next
        let it = &sel[if where_ > 0 { n - 1 - k } else { k }];
        let Some(f) = frame_of(it) else {
            continue;
        };
        if where_ == 2 {
            // After the blocks above it moved to the front
            let before = if k == 0 { None } else { frame_of(&sel[n - k]) };
            f.insert_before(surface, before.as_ref());
        } else if where_ == -2 {
            let after = if k == 0 { None } else { frame_of(&sel[k - 1]) };
            f.insert_after(surface, after.as_ref());
        } else {
            let Some(s) = sibling_block(&f, where_) else {
                continue;
            };
            if canvas_page_is_selected(p, canvas_item_find(&s).as_ref()) {
                continue;
            }
            if where_ > 0 {
                f.insert_after(surface, Some(&s));
            } else {
                f.insert_before(surface, Some(&s));
            }
        }
    }
    canvas_page_schedule_save(p);
}

/// The arrows on a selected block
pub fn canvas_page_move_selected(p: &CanvasPage, mut dx: c_int, mut dy: c_int) {
    let sel = canvas_page_selected_movable(p);
    if !sel.is_empty() {
        canvas_page_remember(p);
    }
    // The blocks keep their places relative to each other at the page edge
    for it in &sel {
        let i = it.borrow();
        dx = dx.max(-i.x);
        dy = dy.max(-i.y);
    }
    for it in &sel {
        {
            let mut i = it.borrow_mut();
            i.x += dx;
            i.y += dy;
        }
        canvas_item_place(it);
    }
    canvas_bind_release(&sel);
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
}

/// Where a new block goes: the pointer (at_pointer), below the selection,
/// or the view corner
pub fn canvas_page_new_position(p: &CanvasPage, at_pointer: bool) -> (c_int, c_int) {
    if at_pointer && p.pointer_in.get() {
        return (p.pointer_x.get() as c_int, p.pointer_y.get() as c_int);
    }
    if let Some(sel) = canvas_page_focused_item(p) {
        let b = canvas_page_item_box(&sel);
        return (b.x, b.y + b.h + CANVAS_NEW_OFFSET);
    }
    let (x, y) = p.ui().viewport.origin();
    (x + CANVAS_NEW_OFFSET, y + CANVAS_NEW_OFFSET)
}

/// A new block (from a temporary document) added to the page
fn add_new(p: &CanvasPage, b: &CanvasBlock) -> Option<CanvasItemRef> {
    let it = add_item(p, b);
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
    it
}

pub fn canvas_page_new_text_box(p: &CanvasPage, x: c_int, y: c_int, text: &str) -> Option<CanvasItemRef> {
    canvas_page_remember(p);
    let it = add_new(p, CanvasDoc::new().add_text(x, y, 0, text))?;
    canvas_item_edit(&it);
    Some(it)
}

pub fn canvas_page_apply_style(it: &CanvasItemRef, style: &CanvasShapeStyle) {
    let mut i = it.borrow_mut();
    i.stroke_color = style.stroke_color.to_string();
    i.fill_style = style.fill;
    i.stroke_width = style.stroke_width;
    i.rough = style.rough as crate::glib::Gboolean;
    if let Some(content) = &i.content {
        content.queue_draw();
    }
}

pub fn canvas_page_new_shape(p: &CanvasPage, x: c_int, y: c_int, w: c_int, h: c_int, shape_type: c_int)
                             -> Option<CanvasItemRef> {
    canvas_page_remember(p);
    let it = add_item(p, CanvasDoc::new().add_shape(x, y, w, h, shape_type))?;
    canvas_page_apply_style(&it, &p.style.get());
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
    canvas_item_select(&it);
    Some(it)
}

pub fn canvas_page_new_table(p: &CanvasPage, x: c_int, y: c_int, rows: c_int, cols: c_int) -> Option<CanvasItemRef> {
    canvas_page_remember(p);
    let it = add_new(p, CanvasDoc::new().add_table(x, y, rows, cols))?;
    canvas_item_select(&it);
    Some(it)
}

/// src: a path in the note
pub fn canvas_page_new_picture(p: &CanvasPage, src: &str, x: c_int, y: c_int, mut width: c_int, mut height: c_int)
                               -> Option<CanvasItemRef> {
    if width <= 0 || height <= 0 {
        return None;
    }
    if width > MAX_NEW_IMAGE_WIDTH {
        height = (height as f64 * MAX_NEW_IMAGE_WIDTH as f64 / width as f64) as c_int;
        width = MAX_NEW_IMAGE_WIDTH;
    }
    canvas_page_remember(p);
    let it = add_new(p, CanvasDoc::new().add_image(x, y, width, height, src))?;
    canvas_item_select(&it);
    Some(it)
}

/// frame: the picture's, held while the dialog is open; ignored if the
/// picture left the page meanwhile
fn on_crop_applied(x: f64, y: f64, w: f64, h: f64, frame: &gtk::Widget) {
    let Some(it) = canvas_item_find(frame) else {
        return;
    };
    if frame.parent().is_none() {
        return;
    }
    let Some(p) = it.borrow().page.upgrade() else {
        return;
    };
    canvas_page_remember(&p);
    {
        let mut i = it.borrow_mut();
        i.crop_x = x;
        i.crop_y = y;
        i.crop_w = w;
        i.crop_h = h;
        if let Some(content) = &i.content {
            content.queue_draw();
        }
    }
    canvas_page_update_extent(&p);
    canvas_page_schedule_save(&p);
}

pub fn canvas_page_open_crop(p: &CanvasPage, it: Option<&CanvasItemRef>) {
    let Some(it) = it else {
        return;
    };
    let Some(dir) = p.dir() else {
        return;
    };
    let (kind, src, frame, crop) = {
        let i = it.borrow();
        (i.kind, i.src.clone(), i.frame_widget(), (i.crop_x, i.crop_y, i.crop_w, i.crop_h))
    };
    if kind != CANVAS_BLOCK_IMAGE {
        return;
    }
    let (Some(root), Some(frame)) = (p.root().and_then(|r| r.root()), frame) else {
        return;
    };
    let full = dir.join(&src);
    let on_done = Box::new(move |x, y, w, h| on_crop_applied(x, y, w, h, &frame));
    canvas_crop_dialog_show(root.downcast_ref::<gtk::Window>(), Some(&full), crop.0, crop.1, crop.2, crop.3, on_done);
}

// --- Tool and properties ---------------------------------------------------

fn closed_shape(shape_type: c_int) -> bool {
    shape_type != CANVAS_SHAPE_LINE && shape_type != CANVAS_SHAPE_ARROW && shape_type != CANVAS_SHAPE_FREEHAND
}

/// The format bar shows the styles at the cursor of the current text box
pub fn canvas_page_update_format(p: &CanvasPage) {
    let Some(it) = canvas_page_current_item(p) else {
        return;
    };
    let (buffer, pending, centered) = {
        let i = it.borrow();
        if i.kind != CANVAS_BLOCK_TEXT {
            return;
        }
        (i.buffer.clone(), i.pending, canvas_item_centered(&i))
    };
    let Some(buffer) = buffer else {
        return;
    };
    let bar = &p.ui().format_bar;
    bar.set_styles(canvas_text_active_styles(&buffer, pending));
    bar.set_centered(centered);
}

/// The panel shows the style of the next shapes while drawing, or of the
/// current shape; the format bar floats above the current text box, the
/// table bar above the current table
pub fn canvas_page_update_props(p: &CanvasPage) {
    let Some(ui) = p.ui.get() else {
        return;
    };
    let tool = p.tool.get();
    let it = if tool == CANVAS_TOOL_SELECT { canvas_page_current_item(p) } else { None };
    let (kind, frame, content) = match &it {
        Some(it) => {
            let i = it.borrow();
            (i.kind, i.frame_widget(), i.content_widget())
        }
        None => (-1, None, None),
    };
    let text = kind == CANVAS_BLOCK_TEXT;
    ui.format_bar.show_for(if text { frame.as_ref() } else { None });
    canvas_page_update_format(p);
    let table = kind == CANVAS_BLOCK_TABLE;
    ui.table_bar.show_for(if table { frame.as_ref() } else { None }, if table { content.as_ref() } else { None });
    canvas_rotate_update(p);
    if canvas_tool_draws(tool) != 0 {
        ui.props.show_shape(&p.style.get(), closed_shape(canvas_tool_shape(tool)));
    } else if let Some(it) = it.as_ref().filter(|_| kind == CANVAS_BLOCK_SHAPE) {
        let (style, shape_type) = {
            let i = it.borrow();
            (CanvasShapeStyle { stroke_color: crate::canvas::canvas_props::canvas_props_color_name(&i.stroke_color),
                                fill: i.fill_style,
                                stroke_width: i.stroke_width,
                                rough: i.rough != 0 },
             i.shape_type)
        };
        ui.props.show_shape(&style, closed_shape(shape_type));
    } else {
        ui.props.hide_shape();
    }
    // Actions on the selection: not while a block is edited (its text or
    // label has the focus), unless others are selected with it
    let mut sel = CanvasPropsSelection::default();
    if it.is_some() && (p.last_focus.upgrade() == frame || p.selection.borrow().len() > 1) {
        let all = canvas_page_selected(p);
        sel.selected = all.len() as c_uint;
        sel.locked = !all.is_empty() && all.iter().all(|o| o.borrow().locked != 0);
        sel.movable = align_units(&canvas_page_selected_movable(p));
        sel.picture = all.len() == 1 && kind == CANVAS_BLOCK_IMAGE;
        sel.groupable = canvas_page_can_group(p);
        sel.grouped = canvas_page_can_ungroup(p);
    }
    ui.props.show_selection(Some(&sel));
    // Room right of the page for the panel, with its margin on each side
    let panel = ui.props.widget();
    if panel.is_visible() {
        let (_, nat, _, _) = panel.measure(gtk::Orientation::Horizontal, -1);
        ui.viewport.reserve_right(nat + 2 * panel.margin_end());
    }
}

/// Tool, and the panel (shape style) or the format bar (text) showing what
/// it can change
pub fn canvas_page_set_tool(p: &CanvasPage, tool: CanvasTool) {
    p.tool.set(tool);
    p.ui().toolbar.set_tool(tool);
    let cursor = if canvas_tool_draws(tool) != 0 || tool == CANVAS_TOOL_ERASER || tool == CANVAS_TOOL_TABLE {
        Some("crosshair")
    } else if tool == CANVAS_TOOL_TEXT {
        Some("text")
    } else {
        None
    };
    p.surface().set_cursor_from_name(cursor);
    canvas_page_update_props(p);
}
