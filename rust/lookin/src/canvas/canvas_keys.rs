//! The keys of the Canvas page (canvas/canvas_keys.rs): a key
//! controller on the page root, in the capture phase.
//!
//! Written on the C API of GTK, as the C was.

use crate::canvas::canvas_clip::{canvas_clip_copy, canvas_clip_duplicate, canvas_clip_paste,
                                 canvas_clip_paste_picture};
use crate::canvas::canvas_drag::canvas_drag_remove_point;
use crate::canvas::canvas_item::{canvas_item_edit, canvas_item_select};
use crate::canvas::canvas_media::{canvas_media_clipboard_has_picture, canvas_media_clipboard_has_text};
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_text::canvas_text_key;
use crate::canvas::canvas_toolbar::canvas_tool_for_key;
use crate::canvas::canvas_viewport::{canvas_viewport_set_pan_key, canvas_viewport_zoom_step};
use crate::canvas::canvas_page::*;
use crate::glib::Gboolean;
use crate::gtk_glue::adopt;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use std::ffi::{c_int, c_uint, c_void};

type Widget = gtk::GtkWidget;
type Mods = gdk::GdkModifierType;

const NUDGE: c_int = 8; // arrows move a selected block by this
const NUDGE_BIG: c_int = 40; // Shift+arrows

const CTRL: Mods = gdk::GDK_CONTROL_MASK;
const ALT: Mods = gdk::GDK_ALT_MASK;
const SHIFT: Mods = gdk::GDK_SHIFT_MASK;

macro_rules! key {
    ($name:ident) => {
        gdk::$name as c_uint
    };
}

unsafe fn text_key(it: *mut CanvasItem, keyval: c_uint, state: Mods) -> bool {
    let ctrl = state & CTRL != 0;
    let alt = state & ALT != 0;
    if keyval == key!(GDK_KEY_Escape) && !ctrl && !alt {
        canvas_item_select(it);
        return true;
    }
    if (keyval == key!(GDK_KEY_Tab) || keyval == key!(GDK_KEY_ISO_Left_Tab)) && !ctrl && !alt {
        canvas_page_focus_next((*it).page, it, if keyval == key!(GDK_KEY_Tab) { 1 } else { -1 });
        return true;
    }
    let before = (*it).pending;
    let handled = canvas_text_key(&*gtk4::glib::translate::from_glib_borrow::<_, gtk4::TextView>((*it).content.cast::<gtk4::ffi::GtkTextView>()),
                                  Some(&mut (*it).pending), keyval, state);
    if (*it).pending != before {
        canvas_page_update_format((*it).page);
    }
    handled
}

/// Keys on a selected block: Delete and the arrows act on every selected
/// block (Delete on a line with a point active between its ends: that
/// point)
unsafe fn block_key(p: *mut CanvasPage, it: *mut CanvasItem, keyval: c_uint, state: Mods) -> bool {
    if state & (CTRL | ALT) != 0 {
        return false;
    }
    let step = if state & SHIFT != 0 { NUDGE_BIG } else { NUDGE };
    match keyval {
        k if k == key!(GDK_KEY_Delete) || k == key!(GDK_KEY_KP_Delete) || k == key!(GDK_KEY_BackSpace) => {
            if (*it).active_point > 0 && canvas_drag_remove_point(p, it, (*it).active_point as c_uint) != 0 {
                return true;
            }
            canvas_page_remove_selected(p);
        }
        k if k == key!(GDK_KEY_Return) || k == key!(GDK_KEY_KP_Enter) => canvas_item_edit(it),
        k if k == key!(GDK_KEY_Escape) => canvas_page_deselect(p),
        k if k == key!(GDK_KEY_Tab) => canvas_page_focus_next(p, it, 1),
        k if k == key!(GDK_KEY_ISO_Left_Tab) => canvas_page_focus_next(p, it, -1),
        k if k == key!(GDK_KEY_Left) => canvas_page_move_selected(p, -step, 0),
        k if k == key!(GDK_KEY_Right) => canvas_page_move_selected(p, step, 0),
        k if k == key!(GDK_KEY_Up) => canvas_page_move_selected(p, 0, -step),
        k if k == key!(GDK_KEY_Down) => canvas_page_move_selected(p, 0, step),
        _ => return false,
    }
    true
}

/// Ctrl+V with a picture in the clipboard: new picture. Text pasted in a
/// text box or a table cell stays text.
unsafe fn paste_picture(p: *mut CanvasPage) -> bool {
    let clip: gtk4::gdk::Clipboard = gtk4::glib::translate::from_glib_none(gtk::gtk_widget_get_clipboard((*p).root));
    if !canvas_media_clipboard_has_picture(Some(&clip)) {
        return false;
    }
    let it = canvas_page_focused_item(p);
    if !it.is_null() && canvas_page_focused_widget(p) != (*it).frame && canvas_media_clipboard_has_text(Some(&clip)) {
        return false;
    }
    let (mut x, mut y) = (0, 0);
    canvas_page_new_position(p, TRUE, &mut x, &mut y);
    canvas_clip_paste_picture(p, x, y) != 0
}

/// Ctrl+= / Ctrl+- / Ctrl+0: 1 / -1 / 0 (zoom in / out / back to 100 %);
/// G_MININT for another key (the window's font sizes elsewhere:
/// canvas_view_claims_key())
pub extern "C" fn canvas_keys_zoom_step(keyval: c_uint, state: Mods) -> c_int {
    if state & (CTRL | ALT) != CTRL {
        return c_int::MIN;
    }
    let shift = state & SHIFT != 0;
    if keyval == key!(GDK_KEY_equal) || keyval == key!(GDK_KEY_plus) || keyval == key!(GDK_KEY_KP_Add) {
        return 1;
    }
    if !shift && (keyval == key!(GDK_KEY_minus) || keyval == key!(GDK_KEY_KP_Subtract)) {
        return -1;
    }
    if !shift && (keyval == key!(GDK_KEY_0) || keyval == key!(GDK_KEY_KP_0)) {
        return 0;
    }
    c_int::MIN
}

unsafe extern "C" fn on_key_released(_ctrl: *mut c_void, keyval: c_uint, _keycode: c_uint, _state: Mods,
                                     data: *mut c_void) {
    if keyval == key!(GDK_KEY_space) {
        canvas_viewport_set_pan_key((*(data as *mut CanvasPage)).viewport, FALSE);
    }
}

unsafe fn is_typing_widget(f: *mut Widget) -> bool {
    is_a(f.cast(), gtk::gtk_editable_get_type()) || is_a(f.cast(), gtk::gtk_text_view_get_type())
}

unsafe fn on_key_inner(p: *mut CanvasPage, keyval: c_uint, state: Mods) -> bool {
    if (*p).dir.is_null() {
        return false;
    }
    let control = state & CTRL != 0;
    let other = state & (SHIFT | ALT) != 0;
    let no_alt = state & ALT == 0;
    let f = canvas_page_focused_widget(p);
    let it = canvas_page_focused_item(p);
    // The page or a block focused, not typing in it
    let on_blocks = f == (*p).surface || (!it.is_null() && f == (*it).frame);
    let is = |a: c_uint, b: c_uint| keyval == a || keyval == b;
    if control && !other && is(key!(GDK_KEY_v), key!(GDK_KEY_V)) {
        if on_blocks && canvas_clip_paste(p) != 0 {
            return true;
        }
        return paste_picture(p);
    }
    // Ctrl+Shift+K: lock / unlock the selected blocks (Ctrl+Shift+L is the
    // window layout)
    if control && no_alt && state & SHIFT != 0 && on_blocks && !it.is_null() && is(key!(GDK_KEY_k), key!(GDK_KEY_K)) {
        canvas_page_toggle_lock(p);
        return true;
    }
    // Ctrl+G / Ctrl+Shift+G: group / ungroup the selected blocks
    if control && no_alt && on_blocks && !it.is_null() && is(key!(GDK_KEY_g), key!(GDK_KEY_G)) {
        if state & SHIFT != 0 {
            canvas_page_ungroup_selected(p);
        } else {
            canvas_page_group_selected(p);
        }
        return true;
    }
    // Ctrl+] / Ctrl+[: one step up / down; with Shift: to the front / back
    if control && no_alt && on_blocks && !it.is_null() {
        let shift = state & SHIFT != 0;
        if is(key!(GDK_KEY_bracketright), key!(GDK_KEY_braceright)) {
            canvas_page_reorder_selected(p, if shift { 2 } else { 1 });
            return true;
        }
        if is(key!(GDK_KEY_bracketleft), key!(GDK_KEY_braceleft)) {
            canvas_page_reorder_selected(p, if shift { -2 } else { -1 });
            return true;
        }
    }
    // Ctrl+A: every block (while typing: the text)
    if control && !other && on_blocks && is(key!(GDK_KEY_a), key!(GDK_KEY_A)) {
        canvas_page_select_all(p);
        return true;
    }
    // Ctrl+C / Ctrl+X / Ctrl+D: copy, cut, duplicate the selected blocks
    if control && !other && on_blocks && !it.is_null() {
        if is(key!(GDK_KEY_c), key!(GDK_KEY_C)) {
            return canvas_clip_copy(p, FALSE) != 0;
        }
        if is(key!(GDK_KEY_x), key!(GDK_KEY_X)) {
            return canvas_clip_copy(p, TRUE) != 0;
        }
        if is(key!(GDK_KEY_d), key!(GDK_KEY_D)) {
            canvas_clip_duplicate(p);
            return true;
        }
    }
    if control && !other && is(key!(GDK_KEY_Return), key!(GDK_KEY_KP_Enter)) {
        let (mut x, mut y) = (0, 0);
        canvas_page_new_position(p, FALSE, &mut x, &mut y);
        canvas_page_new_text_box(p, x, y, c"".as_ptr());
        return true;
    }
    // Ctrl+Z / Ctrl+Shift+Z or Ctrl+Y: undo / redo on the page; while
    // typing, the text box or the table cell undoes its own text
    let typing = !f.is_null() && is_typing_widget(f);
    if control
        && no_alt
        && !typing
        && (is(key!(GDK_KEY_z), key!(GDK_KEY_Z)) || is(key!(GDK_KEY_y), key!(GDK_KEY_Y)))
    {
        let mut shift = state & SHIFT != 0;
        if is(key!(GDK_KEY_y), key!(GDK_KEY_Y)) {
            if shift {
                return false;
            }
            shift = true;
        }
        canvas_page_undo(p, shift as Gboolean);
        return true;
    }
    let zoom = canvas_keys_zoom_step(keyval, state);
    if zoom != c_int::MIN {
        canvas_viewport_zoom_step((*p).viewport, zoom);
        return true;
    }
    // Space held on the page or a block: drag to move the view
    if keyval == key!(GDK_KEY_space)
        && state & (CTRL | ALT | SHIFT) == 0
        && (f == (*p).surface || (!it.is_null() && f == (*it).frame))
    {
        canvas_viewport_set_pan_key((*p).viewport, TRUE);
        return true;
    }
    // Not typing (the page or a block focused): a letter picks a tool, Esc
    // goes back to Select
    if (it.is_null() || f == (*it).frame) && state & (CTRL | ALT) == 0 && (!it.is_null() || f == (*p).surface) {
        if keyval == key!(GDK_KEY_Escape) && (*p).tool != CANVAS_TOOL_SELECT {
            canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
            return true;
        }
        let tool = canvas_tool_for_key(keyval);
        if tool >= 0 {
            canvas_page_set_tool(p, tool);
            return true;
        }
    }
    if it.is_null() {
        return false;
    }
    if f == (*it).frame {
        return block_key(p, it, keyval, state);
    }
    if (*it).kind == CANVAS_BLOCK_TEXT && gtk::gtk_widget_has_focus((*it).content) != 0 {
        return text_key(it, keyval, state);
    }
    // Typing inside a block (a table cell): keys are its own, Esc selects it
    if keyval == key!(GDK_KEY_Escape) && state & (CTRL | ALT | SHIFT) == 0 {
        canvas_item_select(it);
        return true;
    }
    false
}

unsafe extern "C" fn on_key(_ctrl: *mut c_void, keyval: c_uint, _keycode: c_uint, state: Mods, data: *mut c_void)
                            -> Gboolean {
    on_key_inner(data.cast(), keyval, state) as Gboolean
}

/// The keys of the Canvas page: a key controller on the page root, in the
/// capture phase
///
/// # Safety
/// `p` the page, `root` a widget.
pub unsafe extern "C" fn canvas_keys_attach(p: *mut CanvasPage, root: *mut Widget) {
    adopt();
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    type Pressed = unsafe extern "C" fn(*mut c_void, c_uint, c_uint, Mods, *mut c_void) -> Gboolean;
    connect(keys.cast(), c"key-pressed", on_key as Pressed, p.cast());
    type Released = unsafe extern "C" fn(*mut c_void, c_uint, c_uint, Mods, *mut c_void);
    connect(keys.cast(), c"key-released", on_key_released as Released, p.cast());
    gtk::gtk_widget_add_controller(root, keys);
}
