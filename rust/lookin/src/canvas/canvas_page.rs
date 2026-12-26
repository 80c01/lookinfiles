//! Core of the Canvas page (canvas/canvas_page_private.rs): focus,
//! selection, undo history, saving, new blocks, the tool.
//!
//! The page is shared through an Rc held by its root (CanvasPage::of());
//! its handlers hold it weakly. No RefCell of the page or of a block is
//! borrowed across a call that can emit a signal (focus, widgets removed).

#![forbid(unsafe_code)]

use crate::canvas::canvas_bind::{canvas_bind_follow, canvas_bind_forget, canvas_bind_release};
use crate::canvas::canvas_crop::canvas_crop_dialog_show;
use crate::canvas::canvas_doc::BlockKind;
use crate::canvas::canvas_doc::ShapeKind;
use crate::canvas::canvas_doc::{CanvasBlock, CanvasDoc};
use crate::canvas::canvas_geometry::CanvasRect;
use crate::canvas::canvas_geometry::StackOrder;
use crate::canvas::canvas_history::CanvasHistory;
use crate::canvas::canvas_item::{canvas_item_new, canvas_items, canvas_items_doc};
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_text::canvas_text_active_styles;
use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_types::App;
use crate::explorer::tree_nav::tree_nav_selected_row;
use crate::gtk_glue::{rust_data, set_rust_data};
use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

const SAVE_DELAY_MS: u64 = 800; // autosave after the last change
const PAGE_MARGIN: i32 = 400; // room around blocks
const MAX_NEW_IMAGE_WIDTH: i32 = 640;
const HISTORY_LIMIT: u32 = 100; // undo steps kept
/// The key of the page on its root
const PAGE_DATA: &str = "canvas-page";

/// A warning of the default domain (g_warning())
fn warn(message: &str) {
    glib::g_log!(glib::LogLevel::Warning, "{}", message);
}

/// The items of the page surface, in drawing order
fn items(p: &CanvasPage) -> Vec<CanvasItemRef> {
    canvas_items(p.surface().upcast_ref())
}

impl CanvasPage {
    /// A new page (no widgets yet: canvas_view.rs builds them)
    pub fn new(app: App) -> Rc<CanvasPage> {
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
            tool: Cell::new(CanvasTool::Select),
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
}

impl Drop for CanvasPage {
    fn drop(&mut self) {
        if let Some(id) = self.save_source.get_mut().take() {
            id.remove();
        }
    }
}

impl CanvasPage {
    /// w holds page p from now on (the page root)
    pub fn set_on(w: &impl IsA<gtk::Widget>, p: Rc<CanvasPage>) {
        set_rust_data(w.upcast_ref::<gtk::Widget>(), PAGE_DATA, p);
    }

    /// The page of a page root, or None for another widget
    pub fn of(w: &impl IsA<gtk::Widget>) -> Option<Rc<CanvasPage>> {
        rust_data::<_, CanvasPage>(w.upcast_ref::<gtk::Widget>(), PAGE_DATA)
    }
}

// --- Focus -----------------------------------------------------------------

impl CanvasPage {
    pub fn focused_widget(&self) -> Option<gtk::Widget> {
        self.root()?.root()?.focus()
    }
}

fn in_surface(p: &CanvasPage, w: &gtk::Widget) -> bool {
    w.is_ancestor(p.surface())
}

impl CanvasPage {
    pub fn focused_item(&self) -> Option<CanvasItemRef> {
        let f = self.focused_widget()?;
        if in_surface(self, &f) {
            CanvasItemRef::find(&f)
        } else {
            None
        }
    }

    /// The focused block, or the one last focused while the focus is out of
    /// the page (on the toolbar or one of its menus)
    pub fn current_item(&self) -> Option<CanvasItemRef> {
        if let Some(it) = self.focused_item() {
            return Some(it);
        }
        let last = self.last_focus.upgrade()?;
        if in_surface(self, &last) {
            CanvasItemRef::find(&last)
        } else {
            None
        }
    }

    pub fn restore_focus(&self) {
        if let Some(last) = self.last_focus.upgrade() {
            if in_surface(self, &last) {
                last.grab_focus();
            }
        }
    }
}

/// The surface focused (no block)
fn focus_surface(p: &CanvasPage) {
    if let Some(root) = p.surface().root() {
        root.set_focus(Some(p.surface()));
    }
}

impl CanvasPage {
    pub fn deselect(&self) {
        self.selection_clear();
        self.last_focus.set(None);
        focus_surface(self);
    }

    /// Focus the next (step 1) or previous (-1) block after from (None: the
    /// first or the last)
    pub fn focus_next(&self, from: Option<&CanvasItemRef>, step: i32) {
        let surface: &gtk::Widget = self.surface().upcast_ref();
        let start = from.and_then(|it| it.borrow().frame_widget());
        let mut w = start.clone();
        loop {
            w = match &w {
                None if step > 0 => surface.first_child(),
                None => surface.last_child(),
                Some(c) if step > 0 => c.next_sibling(),
                Some(c) => c.prev_sibling(),
            };
            if let Some(it) = w.as_ref().and_then(CanvasItemRef::find) {
                it.select();
                return;
            }
            if w == start {
                return;
            }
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

impl CanvasPage {
    pub fn selection_clear(&self) {
        let sel = std::mem::take(&mut *self.selection.borrow_mut());
        for w in sel {
            w.remove_css_class(CANVAS_SELECTED_CLASS);
        }
    }
}

fn same(a: Option<&CanvasItemRef>, b: &CanvasItemRef) -> bool {
    a.is_some_and(|a| a == b)
}

impl CanvasPage {
    pub fn is_selected(&self, it: Option<&CanvasItemRef>) -> bool {
        it.is_some_and(|it| in_set(self, it) || same(self.current_item().as_ref(), it))
    }

    /// The selected blocks, in drawing order
    pub fn selected(&self) -> Vec<CanvasItemRef> {
        let current = self.current_item();
        items(self).into_iter().filter(|it| same(current.as_ref(), it) || in_set(self, it)).collect()
    }

    pub fn selected_unlocked(&self) -> Vec<CanvasItemRef> {
        self.selected().into_iter().filter(|it| !it.borrow().locked).collect()
    }

    pub fn toggle_lock(&self) {
        let sel = self.selected();
        let lock = sel.iter().any(|it| !it.borrow().locked);
        if !sel.is_empty() {
            self.remember();
        }
        for it in &sel {
            it.set_locked(lock);
        }
        self.schedule_save();
        self.update_props();
    }
}

fn group(it: &CanvasItemRef) -> i32 {
    it.borrow().group
}

/// it and the blocks of its group, in drawing order
fn group_of(p: &CanvasPage, it: &CanvasItemRef) -> Vec<CanvasItemRef> {
    let g = group(it);
    items(p).into_iter().filter(|o| o == it || (g > 0 && group(o) == g)).collect()
}

/// The blocks of every group with a block selected join the selection
fn select_whole_groups(p: &CanvasPage) {
    let frames = p.selection.borrow().clone();
    let groups: HashSet<i32> =
        frames.iter().filter_map(CanvasItemRef::find).map(|it| group(&it)).filter(|&g| g > 0).collect();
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
    let mut counts: HashMap<i32, i32> = HashMap::new();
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
fn next_group(p: &CanvasPage) -> i32 {
    items(p).iter().fold(0, |m, it| m.max(group(it))) + 1
}

impl CanvasPage {
    pub fn selected_movable(&self) -> Vec<CanvasItemRef> {
        // A group with a locked block stays where it is, all of it
        let held: HashSet<i32> = items(self)
            .iter()
            .filter_map(|it| {
                let i = it.borrow();
                (i.locked && i.group > 0).then_some(i.group)
            })
            .collect();
        self.selected_unlocked().into_iter().filter(|it| group(it) <= 0 || !held.contains(&group(it))).collect()
    }

    pub fn select_alone(&self, it: Option<&CanvasItemRef>) {
        self.selection_clear();
        let Some(it) = it else {
            return;
        };
        if group(it) <= 0 {
            return;
        }
        set_add(self, Some(it));
        select_whole_groups(self);
    }
}

/// Boxes the selected blocks align as: a group counts once
fn align_units(sel: &[CanvasItemRef]) -> u32 {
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

impl CanvasPage {
    pub fn can_group(&self) -> bool {
        let sel = self.selected();
        sel.iter().skip(1).any(|b| group(&sel[0]) <= 0 || group(b) != group(&sel[0]))
    }

    pub fn can_ungroup(&self) -> bool {
        self.selected().iter().any(|it| group(it) > 0)
    }

    pub fn group_selected(&self) {
        if !self.can_group() {
            return;
        }
        let sel = self.selected();
        self.remember();
        let g = next_group(self);
        for it in &sel {
            it.borrow_mut().group = g;
            set_add(self, Some(it));
        }
        self.schedule_save();
        self.update_props();
    }

    pub fn ungroup_selected(&self) {
        if !self.can_ungroup() {
            return;
        }
        let sel = self.selected();
        self.remember();
        // The blocks stay selected, each on its own now
        for it in &sel {
            it.borrow_mut().group = 0;
            if sel.len() > 1 {
                set_add(self, Some(it));
            }
        }
        self.schedule_save();
        self.update_props();
    }

    pub fn select_toggle(&self, it: Option<&CanvasItemRef>) {
        let Some(it) = it else {
            return;
        };
        let current = self.current_item();
        let members = group_of(self, it);
        if !self.is_selected(Some(it)) {
            set_add(self, current.as_ref());
            for m in &members {
                set_add(self, Some(m));
            }
            it.select();
            self.update_props();
            return;
        }
        // A block of a group: the whole group goes
        for m in &members {
            set_remove(self, m);
        }
        let had_current = current.as_ref().is_some_and(|c| members.iter().any(|m| m == c));
        if !had_current {
            self.update_props();
            return;
        }
        // The focused block left the selection: focus another one
        self.last_focus.set(None);
        let top = self.selection.borrow().last().cloned();
        if let Some(top) = top.as_ref().and_then(CanvasItemRef::find) {
            top.select();
        } else {
            focus_surface(self);
        }
    }
}

impl CanvasItemRef {
    /// Its box: x, y and its size, at least its frame's
    pub fn rect(&self) -> CanvasRect {
        self.borrow().rect()
    }
}

impl CanvasPage {
    pub fn select_box(&self, x: i32, y: i32, w: i32, h: i32, extend: bool) {
        if extend {
            set_add(self, self.current_item().as_ref());
        } else {
            self.selection_clear();
        }
        let mut last = None;
        for it in items(self) {
            if it.borrow().locked {
                continue; // a band does not take locked blocks
            }
            let b = it.bounds();
            if b.x >= x && b.y >= y && b.x + b.w <= x + w && b.y + b.h <= y + h {
                set_add(self, Some(&it));
                last = Some(it);
            }
        }
        select_whole_groups(self);
        // Focus the top block, so the keys act on the selection
        let top = self.selection.borrow().last().cloned();
        if let Some(last) = last {
            last.select();
        } else if let Some(top) = top.as_ref().and_then(CanvasItemRef::find) {
            top.select();
        }
        self.update_props();
    }

    pub fn select_all(&self) {
        self.selection_clear();
        let mut last = None;
        for it in items(self) {
            if it.borrow().locked {
                continue;
            }
            set_add(self, Some(&it));
            last = Some(it);
        }
        // Focus the top block, so the keys act on the selection
        if let Some(last) = last {
            last.select();
        }
        self.update_props();
    }

    pub fn focus_changed(&self, f: Option<&gtk::Widget>) {
        let Some(f) = f.filter(|f| in_surface(self, f)) else {
            return;
        };
        let Some(it) = CanvasItemRef::find(f) else {
            return;
        };
        if in_set(self, &it) {
            return;
        }
        self.selection_clear();
        // A block of a group: the whole group is selected
        if group(&it) > 0 {
            set_add(self, Some(&it));
            select_whole_groups(self);
        }
    }
}

// --- Changes and saving ----------------------------------------------------

impl CanvasPage {
    pub fn update_extent(&self) {
        // After any change: the bound arrows follow their blocks
        canvas_bind_follow(self.surface().upcast_ref());
        let (mut w, mut h) = (0, 0);
        for it in items(self) {
            let b = it.bounds();
            w = w.max(b.x + b.w);
            h = h.max(b.y + b.h);
        }
        self.surface().set_size_request(w + PAGE_MARGIN, h + PAGE_MARGIN);
    }

    /// Page state, as page.xml
    pub fn state(&self) -> String {
        canvas_items_doc(self.surface().upcast_ref()).to_xml()
    }

    pub fn remember(&self) {
        if self.loading.get() || !self.has_dir() {
            return;
        }
        let state = self.state();
        self.history.borrow_mut().push(state.as_bytes());
    }
}

/// The selected row of the explorer is dir
fn row_is(app: App, dir: &Path) -> bool {
    let dir = crate::glib::path_bytes(dir);
    tree_nav_selected_row(app).is_some_and(|row| !dir.is_empty() && row.path_bytes() == *dir)
}

impl CanvasPage {
    /// Save the page if it changed; a failure is logged, the page stays to
    /// be saved
    pub fn save_now(&self) {
        if let Err(error) = self.try_save() {
            let dir = self.dir().unwrap_or_default();
            warn(&format!("canvas: cannot save {}: {}", dir.display(), error.message()));
        }
    }

    /// save_now(), telling why the page cannot be saved
    pub fn try_save(&self) -> Result<(), glib::Error> {
        if let Some(id) = self.save_source.borrow_mut().take() {
            id.remove();
        }
        let Some(dir) = self.dir() else {
            return Ok(());
        };
        if !self.dirty.get() || self.closed.get() {
            return Ok(());
        }
        canvas_items_doc(self.surface().upcast_ref()).save(&dir)?;
        self.dirty.set(false);
        self.update_extent();
        // The preview of this note shows the saved page (the file watcher only
        // sees the note's folder, not page.xml in it)
        if row_is(self.app, &dir) {
            app_emit(self.app, AppEvent::PreviewStale);
        }
        Ok(())
    }

    pub fn schedule_save(&self) {
        if self.loading.get() || !self.has_dir() {
            return;
        }
        self.dirty.set(true);
        if let Some(id) = self.save_source.borrow_mut().take() {
            id.remove();
        }
        let weak = self.this.clone();
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(SAVE_DELAY_MS), move || {
            if let Some(p) = weak.upgrade() {
                p.save_source.borrow_mut().take();
                p.save_now();
            }
        });
        *self.save_source.borrow_mut() = Some(id);
    }

    /// Delete the pictures no block uses, once the history is dropped
    pub fn prune_media(&self) {
        let Some(dir) = self.dir() else {
            return;
        };
        // Not saved: the note on the disk may still show them
        if self.closed.get() || self.dirty.get() {
            return;
        }
        canvas_items_doc(self.surface().upcast_ref()).prune_media(&dir);
    }
}

/// Text typed or a table cell edited: their own widgets undo it
fn on_item_changed(p: &CanvasPage) {
    if !p.loading.get() {
        p.history.borrow_mut().clear_redo();
    }
    p.update_extent();
    p.schedule_save();
}

/// The id after the highest one on the page
fn next_id(p: &CanvasPage) -> i32 {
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
                p.update_format();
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
        if i.kind == BlockKind::Text {
            i.buffer.clone()
        } else {
            None
        }
    };
    if let Some(buffer) = buffer {
        watch_text(p, &buffer);
    }
    Some(it)
}

fn clear_surface(p: &CanvasPage) {
    p.hide_rotate_handle();
    p.selection_clear();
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

impl CanvasPage {
    pub fn load(&self, dir: &Path, title: Option<&str>) {
        self.save_now();
        self.prune_media();
        self.history.borrow_mut().clear();
        self.generation.set(self.generation.get().wrapping_add(1));
        self.loading.set(true);
        clear_surface(self);
        *self.dir.borrow_mut() = Some(dir.to_path_buf());
        self.ui().title.set_text(title.unwrap_or(""));

        match CanvasDoc::load(dir) {
            Ok(doc) => add_blocks(self, &doc),
            Err(error) => warn(&format!("canvas: cannot read {}: {}", dir.display(), error.message())),
        }
        self.loading.set(false);
        self.dirty.set(false);
        self.update_extent();
        self.ui().viewport.reset();
        self.set_tool(CanvasTool::Select);
    }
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
    p.update_extent();
    p.schedule_save();
    p.deselect();
    p.update_props();
}

/// A drag, a drawing, an erasure or a band under way
fn dragging(p: &CanvasPage) -> bool {
    let d = p.drag.borrow();
    d.item.is_some() || d.draw_item.is_some() || d.erasing || d.band.is_some()
}

impl CanvasPage {
    /// Ctrl+Z (redo false) / Ctrl+Shift+Z (true)
    pub fn undo(&self, redo: bool) {
        if dragging(self) {
            return;
        }
        let can = {
            let h = self.history.borrow();
            if redo {
                h.can_redo()
            } else {
                h.can_undo()
            }
        };
        if !can {
            return;
        }
        let now = self.state();
        let state = {
            let mut h = self.history.borrow_mut();
            if redo {
                h.redo(now.as_bytes())
            } else {
                h.undo(now.as_bytes())
            }
        };
        restore(self, state);
    }
}

// --- Blocks ----------------------------------------------------------------

impl CanvasItemRef {
    /// The block of its page removed from it
    pub fn remove(&self) {
        let Some(p) = self.borrow().page.upgrade() else {
            return;
        };
        p.remember();
        set_remove(&p, self);
        let (id, frame) = {
            let i = self.borrow();
            (i.id, i.frame_widget())
        };
        canvas_bind_forget(p.surface().upcast_ref(), id);
        if let Some(frame) = frame {
            p.surface().remove(&frame);
        }
        prune_groups(&p);
        p.schedule_save();
    }
}

impl CanvasPage {
    /// The selected blocks as a document, in drawing order
    pub fn selected_doc(&self) -> CanvasDoc {
        let ids: Vec<i32> = self.selected().iter().map(|it| it.borrow().id).collect();
        let all = canvas_items_doc(self.surface().upcast_ref());
        // The blocks of the page document, taken in its order
        let blocks = all.blocks.into_iter().filter(|b| ids.contains(&b.id)).collect();
        CanvasDoc { blocks }
    }
}

/// A picture of the note in from_dir copied into the note in dir: the
/// new src, or None if it cannot be copied
fn copy_picture(dir: &Path, from_dir: &Path, src: &str) -> Option<String> {
    use gtk4::gio::prelude::FileExt;
    let ext = src.rsplit_once('.').map_or("png", |(_, e)| e);
    let dest_src = CanvasDoc::new_media_path(dir, ext);
    let from = from_dir.join(src);
    let to = dir.join(&dest_src);
    if let Some(media) = to.parent() {
        let _ = std::fs::create_dir_all(media);
    }
    let copied = gtk4::gio::File::for_path(&from).copy(
        &gtk4::gio::File::for_path(&to),
        gtk4::gio::FileCopyFlags::NONE,
        gtk4::gio::Cancellable::NONE,
        None,
    );
    match copied {
        Ok(()) => Some(dest_src),
        Err(error) => {
            warn(&format!("canvas: cannot copy the picture {}: {}", from.display(), error.message()));
            None
        }
    }
}

impl CanvasPage {
    /// Add copies of the blocks of doc, moved by (dx, dy), and select them;
    /// returns how many
    pub fn add_copies(&self, doc: &CanvasDoc, dx: i32, dy: i32, from_dir: Option<&Path>) -> u32 {
        let Some(dir) = self.dir() else {
            return 0;
        };
        if doc.blocks.is_empty() {
            return 0;
        }
        let other = from_dir.filter(|&f| f != dir);
        self.remember();
        self.selection_clear();
        let mut ids: HashMap<i32, i32> = HashMap::new(); // old id -> new id
        let mut added = Vec::new();
        for b in &doc.blocks {
            let mut b = b.clone();
            if let (BlockKind::Image, Some(from_dir)) = (b.kind, other) {
                let Some(src) = copy_picture(&dir, from_dir, &b.src) else {
                    continue;
                };
                b.src = src;
            }
            b.x = (b.x + dx).max(0);
            b.y = (b.y + dy).max(0);
            let Some(it) = add_item(self, &b) else {
                continue;
            };
            ids.insert(b.id, it.borrow().id);
            added.push(it);
        }
        // Lines keep only the bindings to blocks copied with them; the copies
        // of a group make a new group (numbered above every group on the page,
        // so above the old numbers too)
        let mut groups: HashMap<i32, i32> = HashMap::new(); // old group -> new group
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
                        next = next_group(self);
                    }
                    to = next;
                    next += 1;
                    groups.insert(g, to);
                }
                it.borrow_mut().group = to;
            }
            set_add(self, Some(it));
        }
        prune_groups(self);
        if let Some(last) = added.last() {
            last.select();
        }
        self.update_extent();
        self.schedule_save();
        added.len() as u32
    }

    /// Delete: every selected block not locked
    pub fn remove_selected(&self) {
        let sel = self.selected_unlocked();
        if sel.is_empty() {
            return;
        }
        self.remember();
        self.selection_clear();
        for it in &sel {
            let (id, frame) = {
                let i = it.borrow();
                (i.id, i.frame_widget())
            };
            canvas_bind_forget(self.surface().upcast_ref(), id);
            if let Some(frame) = frame {
                self.surface().remove(&frame);
            }
        }
        prune_groups(self);
        self.deselect();
        self.update_extent();
        self.schedule_save();
    }
}

/// The next (step 1) or previous (-1) block on the page after w
fn sibling_block(w: &gtk::Widget, step: i32) -> Option<gtk::Widget> {
    let mut w = w.clone();
    loop {
        w = if step > 0 { w.next_sibling() } else { w.prev_sibling() }?;
        if CanvasItemRef::find(&w).is_some() {
            return Some(w);
        }
    }
}

impl CanvasPage {
    /// Drawing order of the selected blocks: 2 to the front, 1 one step up, -1
    /// one step down, -2 to the back
    pub fn reorder_selected(&self, order: StackOrder) {
        let up = matches!(order, StackOrder::Up | StackOrder::ToFront);
        let sel = self.selected();
        if !sel.is_empty() {
            self.remember();
        }
        let surface: &gtk::Widget = self.surface().upcast_ref();
        let n = sel.len();
        for k in 0..n {
            // Going up: the top block first, so each one can pass the next
            let it = &sel[if up { n - 1 - k } else { k }];
            let Some(f) = frame_of(it) else {
                continue;
            };
            if order == StackOrder::ToFront {
                // After the blocks above it moved to the front
                let before = if k == 0 { None } else { frame_of(&sel[n - k]) };
                f.insert_before(surface, before.as_ref());
            } else if order == StackOrder::ToBack {
                let after = if k == 0 { None } else { frame_of(&sel[k - 1]) };
                f.insert_after(surface, after.as_ref());
            } else {
                let Some(s) = sibling_block(&f, if up { 1 } else { -1 }) else {
                    continue;
                };
                if self.is_selected(CanvasItemRef::find(&s).as_ref()) {
                    continue;
                }
                if up {
                    f.insert_after(surface, Some(&s));
                } else {
                    f.insert_before(surface, Some(&s));
                }
            }
        }
        self.schedule_save();
    }

    /// The arrows on a selected block
    pub fn move_selected(&self, mut dx: i32, mut dy: i32) {
        let sel = self.selected_movable();
        if !sel.is_empty() {
            self.remember();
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
            it.place();
        }
        canvas_bind_release(&sel);
        self.update_extent();
        self.schedule_save();
    }

    /// Where a new block goes: the pointer (at_pointer), below the selection,
    /// or the view corner
    pub fn new_position(&self, at_pointer: bool) -> (i32, i32) {
        if at_pointer && self.pointer_in.get() {
            return (self.pointer_x.get() as i32, self.pointer_y.get() as i32);
        }
        if let Some(sel) = self.focused_item() {
            let b = sel.rect();
            return (b.x, b.y + b.h + CANVAS_NEW_OFFSET);
        }
        let (x, y) = self.ui().viewport.origin();
        (x + CANVAS_NEW_OFFSET, y + CANVAS_NEW_OFFSET)
    }
}

/// A new block (from a temporary document) added to the page
fn add_new(p: &CanvasPage, b: &CanvasBlock) -> Option<CanvasItemRef> {
    let it = add_item(p, b);
    p.update_extent();
    p.schedule_save();
    it
}

impl CanvasPage {
    pub fn new_text_box(&self, x: i32, y: i32, text: &str) -> Option<CanvasItemRef> {
        self.remember();
        let it = add_new(self, CanvasDoc::new().add_text(x, y, 0, text))?;
        it.edit();
        Some(it)
    }
}

impl CanvasItemRef {
    pub fn apply_style(&self, style: &CanvasShapeStyle) {
        let mut i = self.borrow_mut();
        i.stroke_color = style.stroke_color.to_string();
        i.fill_style = style.fill;
        i.stroke_width = style.stroke_width;
        i.rough = style.rough;
        if let Some(content) = &i.content {
            content.queue_draw();
        }
    }
}

impl CanvasPage {
    pub fn new_shape(&self, x: i32, y: i32, w: i32, h: i32, shape_type: ShapeKind) -> Option<CanvasItemRef> {
        self.remember();
        let it = add_item(self, CanvasDoc::new().add_shape(x, y, w, h, shape_type))?;
        it.apply_style(&self.style.get());
        self.update_extent();
        self.schedule_save();
        it.select();
        Some(it)
    }

    pub fn new_table(&self, x: i32, y: i32, rows: i32, cols: i32) -> Option<CanvasItemRef> {
        self.remember();
        let it = add_new(self, CanvasDoc::new().add_table(x, y, rows, cols))?;
        it.select();
        Some(it)
    }

    /// src: a path in the note
    pub fn new_picture(&self, src: &str, x: i32, y: i32, mut width: i32, mut height: i32) -> Option<CanvasItemRef> {
        if width <= 0 || height <= 0 {
            return None;
        }
        if width > MAX_NEW_IMAGE_WIDTH {
            height = (height as f64 * MAX_NEW_IMAGE_WIDTH as f64 / width as f64) as i32;
            width = MAX_NEW_IMAGE_WIDTH;
        }
        self.remember();
        let it = add_new(self, CanvasDoc::new().add_image(x, y, width, height, src))?;
        it.select();
        Some(it)
    }
}

/// frame: the picture's, held while the dialog is open; ignored if the
/// picture left the page meanwhile
fn on_crop_applied(x: f64, y: f64, w: f64, h: f64, frame: &gtk::Widget) {
    let Some(it) = CanvasItemRef::find(frame) else {
        return;
    };
    if frame.parent().is_none() {
        return;
    }
    let Some(p) = it.borrow().page.upgrade() else {
        return;
    };
    p.remember();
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
    p.update_extent();
    p.schedule_save();
}

impl CanvasPage {
    pub fn open_crop(&self, it: Option<&CanvasItemRef>) {
        let Some(it) = it else {
            return;
        };
        let Some(dir) = self.dir() else {
            return;
        };
        let (kind, src, frame, crop) = {
            let i = it.borrow();
            (i.kind, i.src.clone(), i.frame_widget(), (i.crop_x, i.crop_y, i.crop_w, i.crop_h))
        };
        if kind != BlockKind::Image {
            return;
        }
        let (Some(root), Some(frame)) = (self.root().and_then(|r| r.root()), frame) else {
            return;
        };
        let full = dir.join(&src);
        let on_done = Box::new(move |x, y, w, h| on_crop_applied(x, y, w, h, &frame));
        canvas_crop_dialog_show(
            root.downcast_ref::<gtk::Window>(),
            Some(&full),
            crop.0,
            crop.1,
            crop.2,
            crop.3,
            on_done,
        );
    }
}

// --- Tool and properties ---------------------------------------------------

fn closed_shape(shape_type: ShapeKind) -> bool {
    shape_type != ShapeKind::Line && shape_type != ShapeKind::Arrow && shape_type != ShapeKind::Freehand
}

impl CanvasPage {
    /// The format bar shows the styles at the cursor of the current text box
    pub fn update_format(&self) {
        let Some(it) = self.current_item() else {
            return;
        };
        let (buffer, pending, centered) = {
            let i = it.borrow();
            if i.kind != BlockKind::Text {
                return;
            }
            (i.buffer.clone(), i.pending, i.is_centered())
        };
        let Some(buffer) = buffer else {
            return;
        };
        let bar = &self.ui().format_bar;
        bar.set_styles(canvas_text_active_styles(&buffer, pending));
        bar.set_centered(centered);
    }

    /// The panel shows the style of the next shapes while drawing, or of the
    /// current shape; the format bar floats above the current text box, the
    /// table bar above the current table
    pub fn update_props(&self) {
        let Some(ui) = self.ui.get() else {
            return;
        };
        let tool = self.tool.get();
        let it = if tool == CanvasTool::Select { self.current_item() } else { None };
        let (kind, frame, content) = match &it {
            Some(it) => {
                let i = it.borrow();
                (Some(i.kind), i.frame_widget(), i.content_widget())
            }
            None => (None, None, None),
        };
        let text = kind == Some(BlockKind::Text);
        ui.format_bar.show_for(if text { frame.as_ref() } else { None });
        self.update_format();
        let table = kind == Some(BlockKind::Table);
        ui.table_bar.show_for(if table { frame.as_ref() } else { None }, if table { content.as_ref() } else { None });
        self.update_rotate_handle();
        if tool.draws() {
            ui.props.show_shape(&self.style.get(), closed_shape(tool.shape()));
        } else if let Some(it) = it.as_ref().filter(|_| kind == Some(BlockKind::Shape)) {
            let (style, shape_type) = {
                let i = it.borrow();
                (
                    CanvasShapeStyle {
                        stroke_color: crate::canvas::canvas_props::canvas_props_color_name(&i.stroke_color),
                        fill: i.fill_style,
                        stroke_width: i.stroke_width,
                        rough: i.rough,
                    },
                    i.shape_type,
                )
            };
            ui.props.show_shape(&style, closed_shape(shape_type));
        } else {
            ui.props.hide_shape();
        }
        // Actions on the selection: not while a block is edited (its text or
        // label has the focus), unless others are selected with it
        let mut sel = CanvasPropsSelection::default();
        if it.is_some() && (self.last_focus.upgrade() == frame || self.selection.borrow().len() > 1) {
            let all = self.selected();
            sel.selected = all.len() as u32;
            sel.locked = !all.is_empty() && all.iter().all(|o| o.borrow().locked);
            sel.movable = align_units(&self.selected_movable());
            sel.picture = all.len() == 1 && kind == Some(BlockKind::Image);
            sel.groupable = self.can_group();
            sel.grouped = self.can_ungroup();
        }
        ui.props.show_selection(Some(&sel));
        // Room right of the page for the panel, with its margin on each side
        let panel = ui.props.widget();
        if panel.get_visible() {
            let (_, nat, _, _) = panel.measure(gtk::Orientation::Horizontal, -1);
            ui.viewport.reserve_right(nat + 2 * panel.margin_end());
        }
    }

    /// Tool, and the panel (shape style) or the format bar (text) showing what
    /// it can change
    pub fn set_tool(&self, tool: CanvasTool) {
        self.tool.set(tool);
        self.ui().toolbar.set_tool(tool);
        let cursor = if tool.draws() || tool == CanvasTool::Eraser || tool == CanvasTool::Table {
            Some("crosshair")
        } else if tool == CanvasTool::Text {
            Some("text")
        } else {
            None
        };
        self.surface().set_cursor_from_name(cursor);
        self.update_props();
    }
}
