//! The keys of the Canvas page (canvas/canvas_keys.rs): a key
//! controller on the page root, in the capture phase.

#![forbid(unsafe_code)]

use crate::canvas::canvas_doc::BlockKind;
use crate::canvas::canvas_geometry::StackOrder;
use crate::canvas::canvas_media::{canvas_media_clipboard_has_picture, canvas_media_clipboard_has_text};
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_text::canvas_text_key;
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
        it.select();
        return true;
    }
    if (keyval == Key::Tab || keyval == Key::ISO_Left_Tab) && !ctrl && !alt {
        p.focus_next(Some(it), if keyval == Key::Tab { 1 } else { -1 });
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
        p.update_format();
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
            if active > 0 && p.remove_point(Some(it), active as u32) {
                return true;
            }
            p.remove_selected();
        }
        Key::Return | Key::KP_Enter => it.edit(),
        Key::Escape => p.deselect(),
        Key::Tab => p.focus_next(Some(it), 1),
        Key::ISO_Left_Tab => p.focus_next(Some(it), -1),
        Key::Left => p.move_selected(-step, 0),
        Key::Right => p.move_selected(step, 0),
        Key::Up => p.move_selected(0, -step),
        Key::Down => p.move_selected(0, step),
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
    if let Some(it) = p.focused_item() {
        let frame = it.borrow().frame_widget();
        if p.focused_widget() != frame && canvas_media_clipboard_has_text(Some(&clip)) {
            return false;
        }
    }
    let (x, y) = p.new_position(true);
    p.paste_picture(x, y)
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

/// Ctrl (and Shift) with a key on the selected blocks: None when it is not
/// one of theirs
fn selected_key(p: &CanvasPage, keyval: Key, shift: bool) -> Option<bool> {
    match (keyval.to_lower(), shift) {
        // Lock / unlock (Ctrl+Shift+L is the window layout)
        (Key::k, true) => p.toggle_lock(),
        (Key::g, false) => p.group_selected(),
        (Key::g, true) => p.ungroup_selected(),
        // One step up / down; with Shift: to the front / back
        (Key::bracketright | Key::braceright, _) => {
            p.reorder_selected(if shift { StackOrder::ToFront } else { StackOrder::Up })
        }
        (Key::bracketleft | Key::braceleft, _) => {
            p.reorder_selected(if shift { StackOrder::ToBack } else { StackOrder::Down })
        }
        (Key::c, false) => return Some(p.copy(false)),
        (Key::x, false) => return Some(p.copy(true)),
        (Key::d, false) => p.duplicate_selected(),
        _ => return None,
    }
    Some(true)
}

fn on_key_inner(p: &CanvasPage, keyval: Key, state: ModifierType) -> bool {
    if !p.has_dir() {
        return false;
    }
    let control = state.contains(CTRL);
    let other = state.intersects(SHIFT | ALT);
    let no_alt = !state.contains(ALT);
    let f = p.focused_widget();
    let it = p.focused_item();
    let frame = it.as_ref().and_then(|it| it.borrow().frame_widget());
    let surface: &gtk::Widget = p.surface().upcast_ref();
    let on_surface = f.as_ref() == Some(surface);
    // A block focused, not typing in it
    let on_frame = it.is_some() && f.is_some() && f == frame;
    // The page or a block focused, not typing in it
    let on_blocks = on_surface || on_frame;
    let is = |a: Key, b: Key| keyval == a || keyval == b;
    if control && !other && is(Key::v, Key::V) {
        if on_blocks && p.paste() {
            return true;
        }
        return paste_picture(p);
    }
    if control && no_alt && on_blocks && it.is_some() {
        if let Some(handled) = selected_key(p, keyval, state.contains(SHIFT)) {
            return handled;
        }
    }
    // Ctrl+A: every block (while typing: the text)
    if control && !other && on_blocks && is(Key::a, Key::A) {
        p.select_all();
        return true;
    }
    if control && !other && is(Key::Return, Key::KP_Enter) {
        let (x, y) = p.new_position(false);
        p.new_text_box(x, y, "");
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
        p.undo(shift);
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
            p.set_tool(CanvasTool::Select);
            return true;
        }
        if let Some(tool) = CanvasTool::for_key(keyval) {
            p.set_tool(tool);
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
        it.select();
        return true;
    }
    false
}

impl CanvasPage {
    /// The keys of the Canvas page: a key controller on the page root, in the
    /// capture phase
    pub fn attach_keys(&self, root: &gtk::Widget) {
        adopt();
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = self.this.clone();
        keys.connect_key_pressed(move |_, keyval, _, state| {
            if weak.upgrade().is_some_and(|p| on_key_inner(&p, keyval, state)) {
                gtk::glib::Propagation::Stop
            } else {
                gtk::glib::Propagation::Proceed
            }
        });
        let weak = self.this.clone();
        keys.connect_key_released(move |_, keyval, _, _| {
            if keyval == gtk::gdk::Key::space {
                if let Some(p) = weak.upgrade() {
                    p.ui().viewport.set_pan_key(false);
                }
            }
        });
        root.add_controller(keys);
    }
}
