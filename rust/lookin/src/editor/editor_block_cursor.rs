//! Emacs block cursor (Emacs and Org-mode tabs; editor_modes_private.rs).
//!
//! GtkTextView only draws a block cursor in overwrite mode, which would
//! replace text while typing: the character under the cursor gets an
//! inverted-colour tag instead, and a box overlay stands in at line ends.
//! The box is placed from the view's layout, which keeps moving for a few
//! frames after a jump, a zoom or a resize: it is placed again on each of
//! those frames so it never stays behind.

use crate::core::app_types::EditorTab;
use crate::editor::editor_defs::{tab_buffer, tab_ref, tab_view};
use crate::editor::editor_modes_private::{mode_state_mut, EditorModeState};
use crate::editor::editor_view::editor_view_queue_revalidate;
use crate::glib::Gboolean;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::theme::text_tags::{text_tag_create, TagVal};
use gtk4 as gtk;
use gtk4::glib;
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const BLOCK_CURSOR_TAG_NAME: &str = "emacs_block_cursor";
const BLOCK_KEY: &str = "emacs-block-cursor-tab";
const SETTLE_FRAMES: i32 = 12;

/// What a view drawing the cursor of a tab holds (its data BLOCK_KEY)
struct Block {
    tab: Cell<*mut EditorTab>, // NULL once the tab is freed
    buffer: glib::WeakRef<gtk::TextBuffer>,
    ids: RefCell<Vec<glib::SignalHandlerId>>, // on the buffer
    tick: RefCell<Option<gtk::TickCallbackId>>,
    view_gone: RefCell<Option<glib::object::WeakRefNotify<gtk::TextView>>>,
}

/// The tab drawn in view, None once the tab is freed
fn tab_of_view(view: &gtk::TextView) -> Option<*mut EditorTab> {
    let tab = rust_data::<_, Block>(view, BLOCK_KEY)?.tab.get();
    tab_ref(tab).filter(|t| !t.mode_state.is_null()).map(|_| tab)
}

/// The line-end box of a state
fn eol_box(st: &EditorModeState) -> Option<gtk::Widget> {
    // SAFETY: NULL or the box, held by the view as its overlay
    (!st.emacs_block_eol.is_null()).then(|| unsafe { from_glib_none(st.emacs_block_eol) })
}

fn hide_eol_box(st: &EditorModeState) {
    if let Some(eol) = eol_box(st) {
        eol.set_visible(false);
    }
}

/// Place the line-end box at the cursor (hidden mid-line); TRUE if shown
fn place_eol_box(tab: *mut EditorTab) -> bool {
    let (Some(view), Some(b), Some(st)) = (tab_view(tab), tab_buffer(tab), mode_state_mut(tab)) else { return false };
    let passive = tab_ref(tab).is_some_and(|t| t.view_passive != 0);
    let it = b.iter_at_mark(&b.get_insert());
    if st.emacs_block_on == 0 || passive || (!it.is_end() && !it.ends_line()) {
        hide_eol_box(st);
        return false;
    }
    let r = view.iter_location(&it);
    let (cw, ch) = view.create_pango_layout(Some("M")).pixel_size();
    let eol = match eol_box(st) {
        Some(eol) => {
            view.move_overlay(&eol, r.x(), r.y());
            eol
        }
        None => {
            let eol = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            eol.add_css_class("emacs-block-cursor-eol");
            eol.set_can_target(false);
            view.add_overlay(&eol, r.x(), r.y());
            st.emacs_block_eol = eol.upcast_ref::<gtk::Widget>().to_glib_none().0; // held by the view
            eol.upcast()
        }
    };
    eol.set_size_request(cw.max(2), r.height().max(ch));
    eol.set_visible(true);
    true
}

/// One frame of settling: the box placed again, until SETTLE_FRAMES
fn settle_tick(view: &gtk::TextView) -> glib::ControlFlow {
    let more = tab_of_view(view).is_some_and(|tab| {
        place_eol_box(tab)
            && mode_state_mut(tab).is_some_and(|st| {
                st.emacs_block_frames += 1;
                st.emacs_block_frames < SETTLE_FRAMES
            })
    });
    if more {
        return glib::ControlFlow::Continue;
    }
    if let Some(tab) = tab_of_view(view) {
        if let Some(st) = mode_state_mut(tab) {
            st.emacs_block_tick = 0;
        }
    }
    if let Some(block) = rust_data::<_, Block>(view, BLOCK_KEY) {
        block.tick.borrow_mut().take(); // ends with Break: not removed again
    }
    glib::ControlFlow::Break
}

/// Follow the layout for the next frames
fn settle(tab: *mut EditorTab) {
    let Some(view) = tab_view(tab) else { return };
    let Some(block) = rust_data::<_, Block>(&view, BLOCK_KEY) else { return };
    let Some(st) = mode_state_mut(tab) else { return };
    st.emacs_block_frames = 0;
    if st.emacs_block_tick == 0 && eol_box(st).is_some_and(|e| e.is_visible()) {
        st.emacs_block_tick = 1; // the callback's id is the view's (Block)
        *block.tick.borrow_mut() = Some(view.add_tick_callback(|view, _| settle_tick(view)));
    }
}

fn block_cursor_update(tab: *mut EditorTab) {
    let (Some(view), Some(b)) = (tab_view(tab), tab_buffer(tab)) else { return };
    let Some(st) = mode_state_mut(tab) else { return };
    // The tag is the buffer's: drawn by the view of a split file that has the cursor
    if tab_ref(tab).is_some_and(|t| t.view_passive != 0) {
        hide_eol_box(st);
        return;
    }
    let on = st.emacs_block_on != 0;
    let table = b.tag_table();
    let mut tag = table.lookup(BLOCK_CURSOR_TAG_NAME);
    let (s, e) = b.bounds();
    if let Some(tag) = &tag {
        b.remove_tag(tag, &s, &e);
    }
    // Moving the tag does not change the text: without this, a view that GTK
    // left drawing its old lines keeps the cursor where it was
    if on || tag.is_some() {
        // SAFETY: a live text view
        unsafe { editor_view_queue_revalidate(view.upcast_ref::<gtk::Widget>().to_glib_none().0) };
    }
    if !place_eol_box(tab) {
        if !on {
            return;
        }
        let tag = tag.get_or_insert_with(|| {
            text_tag_create(&b, Some(c"emacs_block_cursor"), false,
                            &[(c"background", TagVal::S(c"@editor_cursor")), (c"foreground", TagVal::S(c"@bg_view"))])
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
                settle(tab);
            }
        });
    }
}

/// Draw an Emacs block cursor in the tab (TRUE) or GTK's thin caret (FALSE;
/// tab NULL or an editor tab)
pub fn emacs_block_cursor_set(tab: *mut EditorTab, on: Gboolean) {
    let (Some(view), Some(b)) = (tab_view(tab), tab_buffer(tab)) else { return };
    let Some(st) = mode_state_mut(tab) else { return };
    // Once per view: the views of a split file share the buffer
    if rust_data::<_, Block>(&view, BLOCK_KEY).is_none_or(|b| b.tab.get().is_null()) {
        let ids = vec![b.connect_notify_local(Some("cursor-position"), move |_, _| block_cursor_update(tab)),
                       b.connect_local("changed", true, move |_| {
                           block_cursor_update(tab);
                           None
                       })];
        // The state forgets the view when it goes (a weak pointer in the C)
        let view_gone = view.add_weak_ref_notify_local(move || {
            if let Some(st) = mode_state_mut(tab) {
                st.emacs_block_view = std::ptr::null_mut();
            }
        });
        set_rust_data(&view, BLOCK_KEY, Rc::new(Block { tab: Cell::new(tab), buffer: b.downgrade(), ids: RefCell::new(ids),
                                                         tick: RefCell::new(None),
                                                         view_gone: RefCell::new(Some(view_gone)) }));
        view.connect_notify_local(Some("vadjustment"), |view, _| watch_vadjustment(view));
        watch_vadjustment(&view);
        st.emacs_block_view = view.upcast_ref::<gtk::Widget>().to_glib_none().0;
    }
    st.emacs_block_on = on;
    if on != 0 {
        view.add_css_class("emacs-block-cursor");
    } else {
        view.remove_css_class("emacs-block-cursor");
    }
    block_cursor_update(tab);
}

/// Detach the block cursor from the tab's view before the tab is freed
/// (tab NULL or an editor tab)
pub fn emacs_block_cursor_free(tab: *mut EditorTab) {
    let Some(st) = mode_state_mut(tab) else { return };
    if st.emacs_block_view.is_null() {
        return;
    }
    // SAFETY: the view the cursor was set on, alive (else the weak notify
    // cleared it)
    let view: gtk::Widget = unsafe { from_glib_none(st.emacs_block_view) };
    st.emacs_block_tick = 0;
    st.emacs_block_view = std::ptr::null_mut();
    if let Some(block) = rust_data::<_, Block>(&view, BLOCK_KEY) {
        block.tab.set(std::ptr::null_mut());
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
pub fn emacs_block_cursor_handlers(tab: *mut EditorTab) -> usize {
    tab_view(tab)
        .and_then(|v| rust_data::<_, Block>(&v, BLOCK_KEY))
        .filter(|b| !b.tab.get().is_null())
        .map_or(0, |b| b.ids.borrow().len())
}
