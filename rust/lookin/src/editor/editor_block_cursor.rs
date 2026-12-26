//! Emacs block cursor (Emacs and Org-mode tabs; editor_modes_private.rs).
//!
//! GtkTextView only draws a block cursor in overwrite mode, which would
//! replace text while typing: the character under the cursor gets an
//! inverted-colour tag instead, and a box overlay stands in at line ends.
//! The box is placed from the view's layout, which keeps moving for a few
//! frames after a jump, a zoom or a resize: it is placed again on each of
//! those frames so it never stays behind.

#![forbid(unsafe_code)]

use crate::core::app_types::EditorTab;
use crate::core::app_types::Tab;
use crate::editor::editor_view::editor_view_queue_revalidate;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::theme::text_tags::{text_tag_create, TagVal};
use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::rc::Weak;

const BLOCK_CURSOR_TAG_NAME: &str = "emacs_block_cursor";
const BLOCK_KEY: &str = "emacs-block-cursor-tab";
const SETTLE_FRAMES: i32 = 12;

/// What a view drawing the cursor of a tab holds (its data BLOCK_KEY)
struct Block {
    tab: RefCell<Weak<EditorTab>>, // empty once the tab is freed
    buffer: glib::WeakRef<gtk::TextBuffer>,
    ids: RefCell<Vec<glib::SignalHandlerId>>, // on the buffer
    tick: RefCell<Option<gtk::TickCallbackId>>,
    view_gone: RefCell<Option<glib::object::WeakRefNotify<gtk::TextView>>>,
}

/// The tab drawn in view, None once the tab is freed
fn tab_of_view(view: &gtk::TextView) -> Option<Tab> {
    let tab = rust_data::<_, Block>(view, BLOCK_KEY)?.tab.borrow().upgrade()?;
    tab.mode_state().is_some().then_some(tab)
}

/// The line-end box of a tab
fn eol_box(tab: &Tab) -> Option<gtk::Widget> {
    tab.with_mode_state(|st| st.emacs_block_eol.clone()).flatten()
}

fn hide_eol_box(tab: &Tab) {
    if let Some(eol) = eol_box(tab) {
        eol.set_visible(false);
    }
}

/// Place the line-end box at the cursor (hidden mid-line); true if shown
fn place_eol_box(tab: &Tab) -> bool {
    let (Some(view), Some(b)) = (tab.view(), tab.buffer()) else { return false };
    let Some(on) = tab.with_mode_state(|st| st.emacs_block_on) else { return false };
    let passive = tab.view_passive.get();
    let it = b.iter_at_mark(&b.get_insert());
    if !on || passive || (!it.is_end() && !it.ends_line()) {
        hide_eol_box(tab);
        return false;
    }
    let r = view.iter_location(&it);
    let (cw, ch) = view.create_pango_layout(Some("M")).pixel_size();
    let eol = match eol_box(tab) {
        Some(eol) => {
            view.move_overlay(&eol, r.x(), r.y());
            eol
        }
        None => {
            let eol = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            eol.add_css_class("emacs-block-cursor-eol");
            eol.set_can_target(false);
            view.add_overlay(&eol, r.x(), r.y());
            let eol: gtk::Widget = eol.upcast();
            tab.with_mode_state(|st| st.emacs_block_eol = Some(eol.clone()));
            eol
        }
    };
    eol.set_size_request(cw.max(2), r.height().max(ch));
    eol.set_visible(true);
    true
}

/// One frame of settling: the box placed again, until SETTLE_FRAMES
fn settle_tick(view: &gtk::TextView) -> glib::ControlFlow {
    let more = tab_of_view(view).is_some_and(|tab| {
        place_eol_box(&tab)
            && tab.with_mode_state(|st| {
                st.emacs_block_frames += 1;
                st.emacs_block_frames < SETTLE_FRAMES
            }) == Some(true)
    });
    if more {
        return glib::ControlFlow::Continue;
    }
    if let Some(tab) = tab_of_view(view) {
        tab.with_mode_state(|st| st.emacs_block_tick = 0);
    }
    if let Some(block) = rust_data::<_, Block>(view, BLOCK_KEY) {
        block.tick.borrow_mut().take(); // ends with Break: not removed again
    }
    glib::ControlFlow::Break
}

/// Follow the layout for the next frames
fn settle(tab: &Tab) {
    let Some(view) = tab.view() else { return };
    let Some(block) = rust_data::<_, Block>(&view, BLOCK_KEY) else { return };
    let ticking = tab.with_mode_state(|st| {
        st.emacs_block_frames = 0;
        st.emacs_block_tick != 0
    });
    if ticking == Some(false) && eol_box(tab).is_some_and(|e| e.get_visible()) {
        tab.with_mode_state(|st| st.emacs_block_tick = 1); // the callback's id is the view's (Block)
        *block.tick.borrow_mut() = Some(view.add_tick_callback(|view, _| settle_tick(view)));
    }
}

fn block_cursor_update(tab: &Tab) {
    let (Some(view), Some(b)) = (tab.view(), tab.buffer()) else { return };
    let Some(on) = tab.with_mode_state(|st| st.emacs_block_on) else { return };
    // The tag is the buffer's: drawn by the view of a split file that has the cursor
    if tab.view_passive.get() {
        hide_eol_box(tab);
        return;
    }
    let table = b.tag_table();
    let mut tag = table.lookup(BLOCK_CURSOR_TAG_NAME);
    let (s, e) = b.bounds();
    if let Some(tag) = &tag {
        b.remove_tag(tag, &s, &e);
    }
    // Moving the tag does not change the text: without this, a view that GTK
    // left drawing its old lines keeps the cursor where it was
    if on || tag.is_some() {
        editor_view_queue_revalidate(&view);
    }
    if !place_eol_box(tab) {
        if !on {
            return;
        }
        let tag = tag.get_or_insert_with(|| {
            text_tag_create(
                &b,
                Some("emacs_block_cursor"),
                false,
                &[("background", TagVal::S("@editor_cursor")), ("foreground", TagVal::S("@bg_view"))],
            )
        });
        tag.set_priority(table.size() - 1);
        let it = b.iter_at_mark(&b.get_insert());
        let mut next = it;
        next.forward_char();
        b.apply_tag(tag, &it, &next);
        return;
    }
    settle(tab);
}

/// The view's height or its lines' heights changed (resize, zoom, wrap).
/// The view emits this while it allocates: moving the box now would leave
/// it without an allocation for the next snapshot, so the next frames
/// place it.
fn watch_vadjustment(view: &gtk::TextView) {
    if let Some(adj) = view.vadjustment() {
        // Nothing once the view is gone (g_signal_connect_object())
        let weak = view.downgrade();
        adj.connect_changed(move |_| {
            if let Some(tab) = weak.upgrade().as_ref().and_then(tab_of_view) {
                settle(&tab);
            }
        });
    }
}

impl EditorTab {
    /// Draw an Emacs block cursor in the tab (true) or GTK's thin caret (false)
    pub fn emacs_block_cursor_set(self: &Rc<Self>, on: bool) {
        let (Some(view), Some(b)) = (self.view(), self.buffer()) else { return };
        if self.mode_state().is_none() {
            return;
        }
        // Once per view: the views of a split file share the buffer
        if rust_data::<_, Block>(&view, BLOCK_KEY).is_none_or(|b| b.tab.borrow().upgrade().is_none()) {
            let (moved, changed, gone) = (Rc::downgrade(self), Rc::downgrade(self), Rc::downgrade(self));
            let ids = vec![
                b.connect_notify_local(Some("cursor-position"), move |_, _| {
                    if let Some(tab) = moved.upgrade() {
                        block_cursor_update(&tab);
                    }
                }),
                b.connect_local("changed", true, move |_| {
                    if let Some(tab) = changed.upgrade() {
                        block_cursor_update(&tab);
                    }
                    None
                }),
            ];
            // The state forgets the view when it goes
            let view_gone = view.add_weak_ref_notify_local(move || {
                if let Some(tab) = gone.upgrade() {
                    tab.with_mode_state(|st| st.emacs_block_view = None);
                }
            });
            set_rust_data(
                &view,
                BLOCK_KEY,
                Rc::new(Block {
                    tab: RefCell::new(Rc::downgrade(self)),
                    buffer: b.downgrade(),
                    ids: RefCell::new(ids),
                    tick: RefCell::new(None),
                    view_gone: RefCell::new(Some(view_gone)),
                }),
            );
            view.connect_notify_local(Some("vadjustment"), |view, _| watch_vadjustment(view));
            watch_vadjustment(&view);
            let drawn = view.upcast_ref::<gtk::Widget>().downgrade();
            self.with_mode_state(|st| st.emacs_block_view = Some(drawn));
        }
        self.with_mode_state(|st| st.emacs_block_on = on);
        if on {
            view.add_css_class("emacs-block-cursor");
        } else {
            view.remove_css_class("emacs-block-cursor");
        }
        block_cursor_update(self);
    }

    /// Detach the block cursor from the tab's view before the tab is freed
    pub fn emacs_block_cursor_free(self: &Rc<Self>) {
        // The view the cursor was set on, while alive
        let view = self.with_mode_state(|st| st.emacs_block_view.take()).flatten();
        let Some(view) = view.and_then(|w| w.upgrade()) else { return };
        self.with_mode_state(|st| st.emacs_block_tick = 0);
        if let Some(block) = rust_data::<_, Block>(&view, BLOCK_KEY) {
            block.tab.take();
            if let Some(id) = block.tick.borrow_mut().take() {
                id.remove();
            }
            if let Some(notify) = block.view_gone.borrow_mut().take() {
                notify.disconnect();
            }
            let ids = std::mem::take(&mut *block.ids.borrow_mut());
            if let Some(buffer) = block.buffer.upgrade() {
                for id in ids {
                    buffer.disconnect(id);
                }
            }
        }
    }

    /// The number of handlers the cursor of the tab's view keeps on its buffer
    /// (0 once freed), for the unit tests
    pub fn emacs_block_cursor_handlers(self: &Rc<Self>) -> usize {
        self.view()
            .and_then(|v| rust_data::<_, Block>(&v, BLOCK_KEY))
            .filter(|b| b.tab.borrow().upgrade().is_some())
            .map_or(0, |b| b.ids.borrow().len())
    }
}
