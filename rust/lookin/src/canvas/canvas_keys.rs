//! The keys of the Canvas page (canvas/canvas_keys.rs): a key
//! controller on the page root, in the capture phase.

#![forbid(unsafe_code)]

use crate::canvas::canvas_clip::{
    canvas_clip_copy, canvas_clip_duplicate, canvas_clip_paste, canvas_clip_paste_picture,
};
use crate::canvas::canvas_doc::BlockKind;
use crate::canvas::canvas_drag::canvas_drag_remove_point;
use crate::canvas::canvas_item::{canvas_item_edit, canvas_item_select};
use crate::canvas::canvas_media::{canvas_media_clipboard_has_picture, canvas_media_clipboard_has_text};
use crate::canvas::canvas_page::*;
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_text::canvas_text_key;
use crate::canvas::canvas_toolbar::canvas_tool_for_key;
use crate::gtk_glue::adopt;
use gtk4 as gtk;
use gtk4::gdk::{Key, ModifierType};
use gtk4::prelude::*;

const NUDGE: i32 = 8; // arrows move a selected block by this
const NUDGE_BIG: i32 = 40; // Shift+arrows

const CTRL: ModifierType = ModifierType::CONTROL_MASK;
const ALT: ModifierType = ModifierType::ALT_MASK;
const SHIFT: ModifierType = ModifierType::SHIFT_MASK;

fn text_key(p: &CanvasPage, it: &CanvasItemRef, keyval: Key, state: ModifierType) -> bool {
    let ctrl = state.contains(CTRL);
    let alt = state.contains(ALT);
    if keyval == Key::Escape && !ctrl && !alt {
        canvas_item_select(it);
        return true;
    }
    if (keyval == Key::Tab || keyval == Key::ISO_Left_Tab) && !ctrl && !alt {
        canvas_page_focus_next(p, Some(it), if keyval == Key::Tab { 1 } else { -1 });
        return true;
    }
    let (Some(view), before) = ({
        let i = it.borrow();
        (i.content_widget().and_downcast::<gtk::TextView>(), i.pending)
    }) else {
        return false;
    };
    // (the pending styles kept apart: the key may change the text)
    let mut pending = before;
    let handled = canvas_text_key(&view, Some(&mut pending), keyval, state);
    if pending != before {
        it.borrow_mut().pending = pending;
        canvas_page_update_format(p);
    }
    handled
}

/// Keys on a selected block: Delete and the arrows act on every selected
/// block (Delete on a line with a point active between its ends: that
/// point)
fn block_key(p: &CanvasPage, it: &CanvasItemRef, keyval: Key, state: ModifierType) -> bool {
    if state.intersects(CTRL | ALT) {
        return false;
    }
    let step = if state.contains(SHIFT) { NUDGE_BIG } else { NUDGE };
    match keyval {
        Key::Delete | Key::KP_Delete | Key::BackSpace => {
            let active = it.borrow().active_point;
            if active > 0 && canvas_drag_remove_point(p, Some(it), active as u32) {
                return true;
            }
            canvas_page_remove_selected(p);
        }
        Key::Return | Key::KP_Enter => canvas_item_edit(it),
        Key::Escape => canvas_page_deselect(p),
        Key::Tab => canvas_page_focus_next(p, Some(it), 1),
        Key::ISO_Left_Tab => canvas_page_focus_next(p, Some(it), -1),
        Key::Left => canvas_page_move_selected(p, -step, 0),
        Key::Right => canvas_page_move_selected(p, step, 0),
        Key::Up => canvas_page_move_selected(p, 0, -step),
        Key::Down => canvas_page_move_selected(p, 0, step),
        _ => return false,
    }
    true
}

/// Ctrl+V with a picture in the clipboard: new picture. Text pasted in a
/// text box or a table cell stays text.
fn paste_picture(p: &CanvasPage) -> bool {
    let clip = p.surface().clipboard();
    if !canvas_media_clipboard_has_picture(Some(&clip)) {
        return false;
    }
    if let Some(it) = canvas_page_focused_item(p) {
        let frame = it.borrow().frame_widget();
        if canvas_page_focused_widget(p) != frame && canvas_media_clipboard_has_text(Some(&clip)) {
            return false;
        }
    }
    let (x, y) = canvas_page_new_position(p, true);
    canvas_clip_paste_picture(p, x, y)
}

/// Ctrl+= / Ctrl+- / Ctrl+0: 1 / -1 / 0 (zoom in / out / back to 100 %);
/// G_MININT for another key (the window's font sizes elsewhere:
/// canvas_view_claims_key())
pub fn canvas_keys_zoom_step(keyval: Key, state: ModifierType) -> i32 {
    if state & (CTRL | ALT) != CTRL {
        return i32::MIN;
    }
    let shift = state.contains(SHIFT);
    if keyval == Key::equal || keyval == Key::plus || keyval == Key::KP_Add {
        return 1;
    }
    if !shift && (keyval == Key::minus || keyval == Key::KP_Subtract) {
        return -1;
    }
    if !shift && (keyval == Key::_0 || keyval == Key::KP_0) {
        return 0;
    }
    i32::MIN
}

fn is_typing_widget(f: &gtk::Widget) -> bool {
    f.is::<gtk::Editable>() || f.is::<gtk::TextView>()
}

fn on_key_inner(p: &CanvasPage, keyval: Key, state: ModifierType) -> bool {
    if !p.has_dir() {
        return false;
    }
    let control = state.contains(CTRL);
    let other = state.intersects(SHIFT | ALT);
    let no_alt = !state.contains(ALT);
    let f = canvas_page_focused_widget(p);
    let it = canvas_page_focused_item(p);
    let frame = it.as_ref().and_then(|it| it.borrow().frame_widget());
    let surface: &gtk::Widget = p.surface().upcast_ref();
    let on_surface = f.as_ref() == Some(surface);
    // A block focused, not typing in it
    let on_frame = it.is_some() && f.is_some() && f == frame;
    // The page or a block focused, not typing in it
    let on_blocks = on_surface || on_frame;
    let is = |a: Key, b: Key| keyval == a || keyval == b;
    if control && !other && is(Key::v, Key::V) {
        if on_blocks && canvas_clip_paste(p) {
            return true;
        }
        return paste_picture(p);
    }
    // Ctrl+Shift+K: lock / unlock the selected blocks (Ctrl+Shift+L is the
    // window layout)
    if control && no_alt && state.contains(SHIFT) && on_blocks && it.is_some() && is(Key::k, Key::K) {
        canvas_page_toggle_lock(p);
        return true;
    }
    // Ctrl+G / Ctrl+Shift+G: group / ungroup the selected blocks
    if control && no_alt && on_blocks && it.is_some() && is(Key::g, Key::G) {
        if state.contains(SHIFT) {
            canvas_page_ungroup_selected(p);
        } else {
            canvas_page_group_selected(p);
        }
        return true;
    }
    // Ctrl+] / Ctrl+[: one step up / down; with Shift: to the front / back
    if control && no_alt && on_blocks && it.is_some() {
        let shift = state.contains(SHIFT);
        if is(Key::bracketright, Key::braceright) {
            canvas_page_reorder_selected(p, if shift { 2 } else { 1 });
            return true;
        }
        if is(Key::bracketleft, Key::braceleft) {
            canvas_page_reorder_selected(p, if shift { -2 } else { -1 });
            return true;
        }
    }
    // Ctrl+A: every block (while typing: the text)
    if control && !other && on_blocks && is(Key::a, Key::A) {
        canvas_page_select_all(p);
        return true;
    }
    // Ctrl+C / Ctrl+X / Ctrl+D: copy, cut, duplicate the selected blocks
    if control && !other && on_blocks && it.is_some() {
        if is(Key::c, Key::C) {
            return canvas_clip_copy(p, false);
        }
        if is(Key::x, Key::X) {
            return canvas_clip_copy(p, true);
        }
        if is(Key::d, Key::D) {
            canvas_clip_duplicate(p);
            return true;
        }
    }
    if control && !other && is(Key::Return, Key::KP_Enter) {
        let (x, y) = canvas_page_new_position(p, false);
        canvas_page_new_text_box(p, x, y, "");
        return true;
    }
    // Ctrl+Z / Ctrl+Shift+Z or Ctrl+Y: undo / redo on the page; while
    // typing, the text box or the table cell undoes its own text
    let typing = f.as_ref().is_some_and(is_typing_widget);
    if control && no_alt && !typing && (is(Key::z, Key::Z) || is(Key::y, Key::Y)) {
        let mut shift = state.contains(SHIFT);
        if is(Key::y, Key::Y) {
            if shift {
                return false;
            }
            shift = true;
        }
        canvas_page_undo(p, shift);
        return true;
    }
    let zoom = canvas_keys_zoom_step(keyval, state);
    if zoom != i32::MIN {
        p.ui().viewport.zoom_step(zoom);
        return true;
    }
    // Space held on the page or a block: drag to move the view
    if keyval == Key::space && !state.intersects(CTRL | ALT | SHIFT) && on_blocks {
        p.ui().viewport.set_pan_key(true);
        return true;
    }
    // Not typing (the page or a block focused): a letter picks a tool, Esc
    // goes back to Select
    if (it.is_none() || on_frame) && !state.intersects(CTRL | ALT) && (it.is_some() || on_surface) {
        if keyval == Key::Escape && p.tool.get() != CanvasTool::Select {
            canvas_page_set_tool(p, CanvasTool::Select);
            return true;
        }
        if let Some(tool) = canvas_tool_for_key(keyval) {
            canvas_page_set_tool(p, tool);
            return true;
        }
    }
    let Some(it) = it else {
        return false;
    };
    if on_frame {
        return block_key(p, &it, keyval, state);
    }
    let (kind, content) = {
        let i = it.borrow();
        (i.kind, i.content_widget())
    };
    if kind == BlockKind::Text && content.is_some_and(|c| c.has_focus()) {
        return text_key(p, &it, keyval, state);
    }
    // Typing inside a block (a table cell): keys are its own, Esc selects it
    if keyval == Key::Escape && !state.intersects(CTRL | ALT | SHIFT) {
        canvas_item_select(&it);
        return true;
    }
    false
}

/// The keys of the Canvas page: a key controller on the page root, in the
/// capture phase
pub fn canvas_keys_attach(p: &CanvasPage, root: &gtk::Widget) {
    adopt();
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = p.this.clone();
    keys.connect_key_pressed(move |_, keyval, _, state| {
        if weak.upgrade().is_some_and(|p| on_key_inner(&p, keyval, state)) {
            gtk::glib::Propagation::Stop
        } else {
            gtk::glib::Propagation::Proceed
        }
    });
    let weak = p.this.clone();
    keys.connect_key_released(move |_, keyval, _, _| {
        if keyval == gtk::gdk::Key::space {
            if let Some(p) = weak.upgrade() {
                p.ui().viewport.set_pan_key(false);
            }
        }
    });
    root.add_controller(keys);
}
