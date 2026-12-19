//! Emacs block cursor (Emacs and Org-mode tabs; editor_modes_private.rs).
//!
//! GtkTextView only draws a block cursor in overwrite mode, which would
//! replace text while typing: the character under the cursor gets an
//! inverted-colour tag instead, and a box overlay stands in at line ends.
//! The box is placed from the view's layout, which keeps moving for a few
//! frames after a jump, a zoom or a resize: it is placed again on each of
//! those frames so it never stays behind.

use crate::editor::editor_view::editor_view_queue_revalidate;
use crate::core::app_types::EditorTab;
use crate::editor::editor_modes_private::{connect, mode_state, tag_strings, EditorModeState};
use crate::glib::Gboolean;
use crate::gtk_glue::borrow_c;
use gtk4::glib::translate::FromGlibPtrNone;
use gtk4::prelude::*;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_void, CStr};
use std::ptr::null_mut;

const BLOCK_CURSOR_TAG: &CStr = c"emacs_block_cursor";
const BLOCK_CURSOR_TAG_NAME: &str = "emacs_block_cursor";
const BLOCK_TAB_KEY: &CStr = c"emacs-block-cursor-tab";
const SETTLE_FRAMES: i32 = 12;

/// The tab drawn in view, or NULL once the tab is freed
unsafe fn tab_of_view(view: *mut gtk::GtkWidget) -> *mut EditorTab {
    let tab = gobject::g_object_get_data(view.cast(), BLOCK_TAB_KEY.as_ptr()) as *mut EditorTab;
    if !tab.is_null() && !(*tab).mode_state.is_null() {
        tab
    } else {
        null_mut()
    }
}

unsafe fn hide_eol_box(st: *mut EditorModeState) {
    if !(*st).emacs_block_eol.is_null() {
        borrow_c((*st).emacs_block_eol).set_visible(false);
    }
}

/// Place the line-end box at the cursor (hidden mid-line); TRUE if shown
unsafe fn place_eol_box(tab: *mut EditorTab) -> bool {
    let st = mode_state(tab);
    let Ok(view) = borrow_c((*tab).view).clone().downcast::<gtk4::TextView>() else { return false };
    let b = gtk4::TextBuffer::from_glib_none((*tab).buffer);
    let it = b.iter_at_mark(&b.get_insert());
    if (*st).emacs_block_on == 0 || (*tab).view_passive != 0 || (!it.is_end() && !it.ends_line()) {
        hide_eol_box(st);
        return false;
    }
    let r = view.iter_location(&it);
    let (cw, ch) = view.create_pango_layout(Some("M")).pixel_size();
    if (*st).emacs_block_eol.is_null() {
        let eol = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        eol.add_css_class("emacs-block-cursor-eol");
        eol.set_can_target(false);
        view.add_overlay(&eol, r.x(), r.y());
        (*st).emacs_block_eol = eol.upcast_ref::<gtk4::Widget>().as_ptr(); // held by the view
    } else {
        view.move_overlay(&*borrow_c((*st).emacs_block_eol), r.x(), r.y());
    }
    let eol = borrow_c((*st).emacs_block_eol);
    eol.set_size_request(cw.max(2), r.height().max(ch));
    eol.set_visible(true);
    true
}

unsafe extern "C" fn settle_tick(view: *mut gtk::GtkWidget, _clock: *mut gdk::GdkFrameClock, _data: *mut c_void) -> Gboolean {
    let tab = tab_of_view(view);
    if tab.is_null() {
        return glib::G_SOURCE_REMOVE;
    }
    let st = mode_state(tab);
    if !place_eol_box(tab) || {
        (*st).emacs_block_frames += 1;
        (*st).emacs_block_frames >= SETTLE_FRAMES
    } {
        (*st).emacs_block_tick = 0;
        return glib::G_SOURCE_REMOVE;
    }
    glib::G_SOURCE_CONTINUE
}

/// Follow the layout for the next frames
unsafe fn settle(tab: *mut EditorTab) {
    let st = mode_state(tab);
    (*st).emacs_block_frames = 0;
    if (*st).emacs_block_tick == 0 && !(*st).emacs_block_eol.is_null() && gtk::gtk_widget_get_visible((*st).emacs_block_eol) != 0
    {
        (*st).emacs_block_tick = gtk::gtk_widget_add_tick_callback((*tab).view, Some(settle_tick), null_mut(), None);
    }
}

unsafe fn block_cursor_update(tab: *mut EditorTab) {
    let st = mode_state(tab);
    if st.is_null() || (*tab).view.is_null() {
        return;
    }
    // The tag is the buffer's: drawn by the view of a split file that has the cursor
    if (*tab).view_passive != 0 {
        hide_eol_box(st);
        return;
    }
    let b = gtk4::TextBuffer::from_glib_none((*tab).buffer);
    let table = b.tag_table();
    let mut tag = table.lookup(BLOCK_CURSOR_TAG_NAME);
    let (s, e) = b.bounds();
    if let Some(tag) = &tag {
        b.remove_tag(tag, &s, &e);
    }
    // Moving the tag does not change the text: without this, a view that GTK
    // left drawing its old lines keeps the cursor where it was
    if (*st).emacs_block_on != 0 || tag.is_some() {
        editor_view_queue_revalidate((*tab).view);
    }
    if !place_eol_box(tab) {
        if (*st).emacs_block_on == 0 {
            return;
        }
        let tag = tag.get_or_insert_with(|| {
            let t = tag_strings((*tab).buffer, BLOCK_CURSOR_TAG, false,
                                &[(c"background", c"@editor_cursor"), (c"foreground", c"@bg_view")]);
            gtk4::TextTag::from_glib_none(t)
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

unsafe extern "C" fn on_block_cursor_moved(_obj: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    block_cursor_update(data.cast());
}

unsafe extern "C" fn on_block_buffer_changed(_buffer: *mut gtk::GtkTextBuffer, data: *mut c_void) {
    block_cursor_update(data.cast());
}

/// The view's height or its lines' heights changed (resize, zoom, wrap).
/// The view emits this while it allocates: moving the box now would leave
/// it without an allocation for the next snapshot, so the next frames
/// place it.
unsafe extern "C" fn on_block_vadj_changed(_adj: *mut gtk::GtkAdjustment, view: *mut c_void) {
    let tab = tab_of_view(view.cast());
    if !tab.is_null() {
        settle(tab);
    }
}

unsafe extern "C" fn on_block_vadj_set(view: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, _data: *mut c_void) {
    let adj = gtk::gtk_scrollable_get_vadjustment(view.cast());
    if !adj.is_null() {
        let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(on_block_vadj_changed as *const ());
        gobject::g_signal_connect_object(adj.cast(), c"changed".as_ptr(), Some(handler), view.cast(), 0);
    }
}

/// Draw an Emacs block cursor in the tab (TRUE) or GTK's thin caret (FALSE)
///
/// # Safety
/// `tab` is an editor tab.
pub unsafe fn emacs_block_cursor_set(tab: *mut EditorTab, on: Gboolean) {
    let st = mode_state(tab);
    if st.is_null() || (*tab).view.is_null() {
        return;
    }
    let view = (*tab).view;
    // Once per view: the views of a split file share the buffer
    if gobject::g_object_get_data(view.cast(), BLOCK_TAB_KEY.as_ptr()).is_null() {
        gobject::g_object_set_data(view.cast(), BLOCK_TAB_KEY.as_ptr(), tab.cast());
        connect((*tab).buffer.cast(), c"notify::cursor-position", on_block_cursor_moved as *const (), tab.cast(), 0);
        connect((*tab).buffer.cast(), c"changed", on_block_buffer_changed as *const (), tab.cast(), gobject::G_CONNECT_AFTER);
        connect(view.cast(), c"notify::vadjustment", on_block_vadj_set as *const (), null_mut(), 0);
        on_block_vadj_set(view.cast(), null_mut(), null_mut());
        (*st).emacs_block_view = view;
        gobject::g_object_add_weak_pointer(view.cast(), std::ptr::addr_of_mut!((*st).emacs_block_view).cast());
    }
    (*st).emacs_block_on = on;
    if on != 0 {
        borrow_c(view).add_css_class("emacs-block-cursor");
    } else {
        borrow_c(view).remove_css_class("emacs-block-cursor");
    }
    block_cursor_update(tab);
}

/// Detach the block cursor from the tab's view before the tab is freed
///
/// # Safety
/// `tab` is an editor tab.
pub unsafe fn emacs_block_cursor_free(tab: *mut EditorTab) {
    let st = mode_state(tab);
    if st.is_null() || (*st).emacs_block_view.is_null() {
        return; // the view is gone with its callbacks
    }
    let view = (*st).emacs_block_view;
    if (*st).emacs_block_tick != 0 {
        gtk::gtk_widget_remove_tick_callback(view, (*st).emacs_block_tick);
    }
    (*st).emacs_block_tick = 0;
    gobject::g_object_set_data(view.cast(), BLOCK_TAB_KEY.as_ptr(), null_mut());
    gobject::g_object_remove_weak_pointer(view.cast(), std::ptr::addr_of_mut!((*st).emacs_block_view).cast());
    (*st).emacs_block_view = null_mut();
}

