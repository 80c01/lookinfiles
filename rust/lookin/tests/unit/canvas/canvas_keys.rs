//! canvas_keys: the zoom keys; on the page or a selected block: the tool
//! letters and Esc, Space held to move the view, the arrows (Shift:
//! further), Delete (a point of a line), Return, Esc, Tab, Ctrl+A / C / X /
//! D / V / G / ] / [ / Shift+K / Enter / Z / Y, keypad Enter, Ctrl+Alt left
//! alone, the shortcuts of blocks with the page focused, V, the letters
//! with another widget focused; while typing: Esc and Tab (not with Ctrl or
//! Alt), the format keys (the format bar showing them), undo left to the
//! text or the cell, Ctrl+V of blocks left to the text, of a picture alone
//! taken; Esc in a cell. Keys emitted on the page's key controller.

use crate::support::canvas_page_test::{page_test_close, page_test_items, page_test_open, page_test_run, PageTest};
use crate::support::display::no_display;
use crate::support::widget_tree::is_type;
use crate::support::{borrowed, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gdk::ffi::GdkModifierType;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_item::{canvas_item_edit, canvas_item_select};
use lookin::canvas::canvas_keys::canvas_keys_zoom_step;
use lookin::canvas::canvas_page::*;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_viewport::canvas_viewport_get_scale;
use std::ffi::c_uint;

pub const SUITE: Suite = Suite {
    name: "canvas_keys",
    display: true,
    cases: &[
        ("zoom_step", zoom_step),
        ("page", page_keys),
        ("block", block_keys),
        ("typing", typing),
        ("more", more),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

use gdk::{
    GDK_ALT_MASK as ALT, GDK_CONTROL_MASK as CTRL, GDK_SHIFT_MASK as SHIFT, GDK_KEY_0, GDK_KEY_BackSpace, GDK_KEY_Delete,
    GDK_KEY_Down, GDK_KEY_Escape, GDK_KEY_ISO_Left_Tab, GDK_KEY_KP_Delete, GDK_KEY_KP_Enter, GDK_KEY_Left, GDK_KEY_Return,
    GDK_KEY_Right, GDK_KEY_Tab, GDK_KEY_Up, GDK_KEY_a, GDK_KEY_b, GDK_KEY_braceleft, GDK_KEY_braceright,
    GDK_KEY_bracketleft, GDK_KEY_bracketright, GDK_KEY_c, GDK_KEY_d, GDK_KEY_equal, GDK_KEY_g, GDK_KEY_i, GDK_KEY_k,
    GDK_KEY_minus, GDK_KEY_o, GDK_KEY_q, GDK_KEY_r, GDK_KEY_space, GDK_KEY_v, GDK_KEY_x, GDK_KEY_y, GDK_KEY_z, GDK_KEY_E,
    GDK_KEY_G, GDK_KEY_K, GDK_KEY_V, GDK_KEY_Y, GDK_KEY_Z,
};

fn controller(t: &PageTest) -> *mut g::GtkEventController {
    let mut found: *mut g::GtkEventController = std::ptr::null_mut();
    // SAFETY: the page root's controllers
    unsafe {
        let list = g::gtk_widget_observe_controllers((*t.page).root);
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(list) {
            let c = gtk4::gio::ffi::g_list_model_get_item(list, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                assert!(found.is_null());
                found = c.cast();
            }
            glib::gobject_ffi::g_object_unref(c.cast());
        }
        glib::gobject_ffi::g_object_unref(list.cast());
        assert!(!found.is_null());
        assert_eq!(g::gtk_event_controller_get_propagation_phase(found), g::GTK_PHASE_CAPTURE);
    }
    found
}

fn key(t: &PageTest, keyval: c_uint, state: GdkModifierType) -> bool {
    let mut ret: glib::ffi::gboolean = 0;
    // SAFETY: "key-pressed" takes (guint, guint, GdkModifierType) and
    // returns a gboolean
    unsafe {
        glib::gobject_ffi::g_signal_emit_by_name(controller(t).cast(), c"key-pressed".as_ptr(), keyval, 0u32, state, &mut ret);
    }
    page_test_run(30);
    ret != 0
}

fn release(t: &PageTest, keyval: c_uint) {
    // SAFETY: "key-released" takes (guint, guint, GdkModifierType)
    unsafe {
        glib::gobject_ffi::g_signal_emit_by_name(controller(t).cast(), c"key-released".as_ptr(), keyval, 0u32, 0u32);
    }
}

fn item(t: &PageTest, i: usize) -> *mut CanvasItem {
    let items = page_test_items(t);
    assert!(i < items.len());
    items[i]
}

fn n_items(t: &PageTest) -> usize {
    page_test_items(t).len()
}

fn focus(t: &PageTest) -> *mut GtkWidget {
    // SAFETY: the test's window
    unsafe { g::gtk_root_get_focus(t.win.cast()) }
}

fn cursor_name(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a live widget; the name lives with its cursor
    unsafe {
        let c = g::gtk_widget_get_cursor(w);
        if c.is_null() {
            None
        } else {
            borrowed(gdk::gdk_cursor_get_name(c))
        }
    }
}

fn grab(w: *mut GtkWidget) {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_grab_focus(w) };
}

/// A rectangle, an ellipse, a text box, a line of three points
fn open_page() -> PageTest {
    // SAFETY: a new document and its blocks
    unsafe {
        let doc = canvas_doc_new();
        canvas_doc_add_shape(doc, 100, 100, 80, 60, CANVAS_SHAPE_RECT);
        canvas_doc_add_shape(doc, 300, 100, 60, 60, CANVAS_SHAPE_ELLIPSE);
        canvas_doc_add_text(doc, 100, 300, 200, c"Hello".as_ptr());
        let line = canvas_doc_add_shape(doc, 400, 300, 100, 100, CANVAS_SHAPE_LINE);
        let pts = [
            CanvasPoint { x: 10.0, y: 10.0 },
            CanvasPoint { x: 50.0, y: 80.0 },
            CanvasPoint { x: 90.0, y: 20.0 },
        ];
        glib::ffi::g_array_append_vals((*line).points.cast(), pts.as_ptr().cast(), 3);
        page_test_open(doc)
    }
}

fn zoom_step() {
    const SUPER: GdkModifierType = gdk::GDK_SUPER_MASK;
    let z = canvas_keys_zoom_step;
    assert_eq!(z(GDK_KEY_equal as c_uint, CTRL), 1);
    assert_eq!(z(gdk::GDK_KEY_plus as c_uint, CTRL | SHIFT), 1);
    assert_eq!(z(gdk::GDK_KEY_KP_Add as c_uint, CTRL), 1);
    assert_eq!(z(GDK_KEY_minus as c_uint, CTRL), -1);
    assert_eq!(z(gdk::GDK_KEY_KP_Subtract as c_uint, CTRL), -1);
    assert_eq!(z(GDK_KEY_minus as c_uint, CTRL | SHIFT), i32::MIN);
    assert_eq!(z(GDK_KEY_0 as c_uint, CTRL), 0);
    assert_eq!(z(gdk::GDK_KEY_KP_0 as c_uint, CTRL), 0);
    assert_eq!(z(GDK_KEY_0 as c_uint, CTRL | SHIFT), i32::MIN);
    assert_eq!(z(GDK_KEY_equal as c_uint, 0), i32::MIN);
    assert_eq!(z(GDK_KEY_equal as c_uint, CTRL | ALT), i32::MIN);
    assert_eq!(z(GDK_KEY_equal as c_uint, ALT), i32::MIN);
    assert_eq!(z(GDK_KEY_equal as c_uint, CTRL | SUPER), 1);
    assert_eq!(z(gdk::GDK_KEY_1 as c_uint, CTRL), i32::MIN);
}

macro_rules! k {
    ($t:expr, $key:expr, $state:expr) => {
        key($t, $key as c_uint, $state)
    };
}

fn page_keys() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    // SAFETY: the test's page and its items
    unsafe {
        canvas_page_selection_clear(p);
        grab((*p).surface);
        // Tool letters, Esc back to Select
        assert!(k!(&t, GDK_KEY_r, 0));
        assert_eq!((*p).tool, CANVAS_TOOL_RECT);
        assert!(k!(&t, GDK_KEY_E, SHIFT));
        assert_eq!((*p).tool, CANVAS_TOOL_ERASER);
        assert!(!k!(&t, GDK_KEY_r, ALT));
        assert_eq!((*p).tool, CANVAS_TOOL_ERASER);
        assert!(k!(&t, GDK_KEY_Escape, 0));
        assert_eq!((*p).tool, CANVAS_TOOL_SELECT);
        assert!(!k!(&t, GDK_KEY_Escape, 0));
        assert!(!k!(&t, GDK_KEY_q, 0));
        // Zoom
        assert!(k!(&t, GDK_KEY_equal, CTRL));
        assert!(canvas_viewport_get_scale((*p).viewport) > 1.0);
        assert!(k!(&t, GDK_KEY_0, CTRL));
        assert!((canvas_viewport_get_scale((*p).viewport) - 1.0).abs() <= 1e-9);
        assert!(k!(&t, GDK_KEY_minus, CTRL));
        assert!(canvas_viewport_get_scale((*p).viewport) < 1.0);
        k!(&t, GDK_KEY_0, CTRL);
        // Space held: the view moves with a drag (grab cursor), until
        // released
        let view = (*p).surface; // the cursor shows on the page
        let before = cursor_name(view);
        assert!(k!(&t, GDK_KEY_space, 0));
        assert_eq!(cursor_name(view), Some("grab"));
        release(&t, GDK_KEY_a as c_uint);
        assert_eq!(cursor_name(view), Some("grab"));
        release(&t, GDK_KEY_space as c_uint);
        assert_eq!(cursor_name(view), before);
        assert!(!k!(&t, GDK_KEY_space, SHIFT));
        // Ctrl+A: every block
        assert!(k!(&t, GDK_KEY_a, CTRL));
        let sel = canvas_page_selected(p);
        assert_eq!((*sel).len, 4);
        glib::ffi::g_ptr_array_unref(sel.cast());
        assert!(!k!(&t, GDK_KEY_a, CTRL | SHIFT));
        // Ctrl+Enter: a new text box
        canvas_page_selection_clear(p);
        canvas_page_deselect(p);
        grab((*p).surface);
        assert!(k!(&t, GDK_KEY_Return, CTRL));
        assert_eq!(n_items(&t), 5);
        assert_eq!((*item(&t, 4)).kind, CANVAS_BLOCK_TEXT);
        // Ctrl+Z: undone on the page; Ctrl+Shift+Z and Ctrl+Y: redone
        grab((*p).surface);
        assert!(k!(&t, GDK_KEY_z, CTRL));
        assert_eq!(n_items(&t), 4);
        assert!(k!(&t, GDK_KEY_Z, CTRL | SHIFT));
        assert_eq!(n_items(&t), 5);
        grab((*p).surface);
        k!(&t, GDK_KEY_z, CTRL);
        assert_eq!(n_items(&t), 4);
        assert!(k!(&t, GDK_KEY_y, CTRL));
        assert_eq!(n_items(&t), 5);
        assert!(!k!(&t, GDK_KEY_Y, CTRL | SHIFT));
        assert!(!k!(&t, GDK_KEY_z, CTRL | ALT));
        // No note: no key
        let dir = (*p).dir;
        (*p).dir = std::ptr::null_mut();
        grab((*p).surface);
        assert!(!k!(&t, GDK_KEY_r, 0));
        assert!(!k!(&t, GDK_KEY_equal, CTRL));
        (*p).dir = dir;
        assert_eq!((*p).tool, CANVAS_TOOL_SELECT);
    }
    page_test_close(t);
}

fn block_keys() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    let rect = item(&t, 0);
    // SAFETY: the test's page and its items
    unsafe {
        canvas_item_select(rect);
        assert_eq!(focus(&t), (*rect).frame);
        // The arrows: 8, Shift: 40
        assert!(k!(&t, GDK_KEY_Right, 0));
        assert_eq!((*rect).x, 108);
        assert!(k!(&t, GDK_KEY_Down, SHIFT));
        assert_eq!((*rect).y, 140);
        assert!(k!(&t, GDK_KEY_Left, SHIFT));
        assert_eq!((*rect).x, 68);
        assert!(k!(&t, GDK_KEY_Up, 0));
        assert_eq!((*rect).y, 132);
        assert!(!k!(&t, GDK_KEY_Up, ALT));
        assert_eq!((*rect).y, 132);
        // A tool letter on a block too
        assert!(k!(&t, GDK_KEY_o, 0));
        assert_eq!((*p).tool, CANVAS_TOOL_ELLIPSE);
        k!(&t, GDK_KEY_Escape, 0);
        assert_eq!((*p).tool, CANVAS_TOOL_SELECT);
        // Tab: the next block, Shift+Tab back
        canvas_item_select(rect);
        assert!(k!(&t, GDK_KEY_Tab, 0));
        assert_eq!(focus(&t), (*item(&t, 1)).frame);
        assert!(k!(&t, GDK_KEY_ISO_Left_Tab, SHIFT));
        assert_eq!(focus(&t), (*rect).frame);
        // Esc: deselected
        assert!(k!(&t, GDK_KEY_Escape, 0));
        assert_eq!(canvas_page_is_selected(p, rect), 0);
        // Ctrl+D: a copy; Ctrl+C then Ctrl+V: pasted; Ctrl+X: cut
        canvas_item_select(rect);
        assert!(k!(&t, GDK_KEY_d, CTRL));
        assert_eq!(n_items(&t), 5);
        assert_eq!((*item(&t, 4)).x, 68 + 16);
        assert!(k!(&t, GDK_KEY_c, CTRL));
        assert!(k!(&t, GDK_KEY_v, CTRL));
        page_test_run(200);
        assert_eq!(n_items(&t), 6);
        assert!(k!(&t, GDK_KEY_x, CTRL));
        assert_eq!(n_items(&t), 5);
        // Ctrl+G: grouped; Ctrl+Shift+G: ungrouped
        canvas_item_select(rect);
        canvas_page_select_toggle(p, item(&t, 1));
        canvas_item_select(rect);
        assert!(k!(&t, GDK_KEY_g, CTRL));
        assert!((*rect).group > 0);
        assert_eq!((*item(&t, 1)).group, (*rect).group);
        assert!(k!(&t, GDK_KEY_G, CTRL | SHIFT));
        assert_eq!((*rect).group, 0);
        // Ctrl+Shift+K: locked, again: unlocked
        canvas_item_select(rect);
        assert!(k!(&t, GDK_KEY_K, CTRL | SHIFT));
        assert_ne!((*rect).locked, 0);
        assert!(k!(&t, GDK_KEY_k, CTRL | SHIFT));
        assert_eq!((*rect).locked, 0);
        assert!(!k!(&t, GDK_KEY_k, CTRL));
        // Ctrl+] one step up, Ctrl+Shift+] to the front, Ctrl+[ back
        canvas_page_selection_clear(p);
        canvas_item_select(rect);
        assert!(k!(&t, GDK_KEY_bracketright, CTRL));
        assert_eq!(item(&t, 1), rect);
        assert!(k!(&t, GDK_KEY_braceright, CTRL | SHIFT));
        assert_eq!(item(&t, n_items(&t) - 1), rect);
        assert!(k!(&t, GDK_KEY_bracketleft, CTRL));
        assert_eq!(item(&t, n_items(&t) - 2), rect);
        assert!(k!(&t, GDK_KEY_braceleft, CTRL | SHIFT));
        assert_eq!(item(&t, 0), rect);
        // Delete: removed
        canvas_item_select(rect);
        let n = n_items(&t);
        assert!(k!(&t, GDK_KEY_Delete, 0));
        assert_eq!(n_items(&t), n - 1);
        // Delete on a line with its middle point active: that point
        let mut line: *mut CanvasItem = std::ptr::null_mut();
        for i in 0..n_items(&t) {
            if (*item(&t, i)).shape_type == CANVAS_SHAPE_LINE && (*item(&t, i)).kind == CANVAS_BLOCK_SHAPE {
                line = item(&t, i);
            }
        }
        assert!(!line.is_null());
        canvas_item_select(line);
        (*line).active_point = 1;
        assert!(k!(&t, GDK_KEY_BackSpace, 0));
        assert_eq!((*(*line).points).len, 2);
        assert_eq!(n_items(&t), n - 1);
        // Its end active: the line goes
        (*line).active_point = 0;
        assert!(k!(&t, GDK_KEY_KP_Delete, 0));
        assert_eq!(n_items(&t), n - 2);
        // Return: edits the block (the text box typed in)
        let mut text: *mut CanvasItem = std::ptr::null_mut();
        for i in 0..n_items(&t) {
            if (*item(&t, i)).kind == CANVAS_BLOCK_TEXT {
                text = item(&t, i);
            }
        }
        canvas_item_select(text);
        assert!(k!(&t, GDK_KEY_Return, 0));
        assert_eq!(focus(&t), (*text).content);
    }
    page_test_close(t);
}

/// A 12 x 9 texture (and its pixbuf, to unref)
fn texture() -> (*mut gdk::GdkTexture, *mut gtk4::gdk_pixbuf::ffi::GdkPixbuf) {
    use gtk4::gdk_pixbuf::ffi as px;
    // SAFETY: new objects handed to the caller
    unsafe {
        let pb = px::gdk_pixbuf_new(px::GDK_COLORSPACE_RGB, 0, 8, 12, 9);
        px::gdk_pixbuf_fill(pb, 0x123456ff);
        (gdk::gdk_texture_new_for_pixbuf(pb), pb)
    }
}

fn typing() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    let text = item(&t, 2);
    // SAFETY: the test's page and its items; new objects freed here
    unsafe {
        canvas_item_edit(text);
        assert_eq!(focus(&t), (*text).content);
        // Letters, Space, Ctrl+A, Ctrl+Z are the text's
        assert!(!k!(&t, GDK_KEY_r, 0));
        assert_eq!((*p).tool, CANVAS_TOOL_SELECT);
        assert!(!k!(&t, GDK_KEY_space, 0));
        assert!(!k!(&t, GDK_KEY_a, CTRL));
        assert!(!k!(&t, GDK_KEY_z, CTRL));
        assert!(!k!(&t, GDK_KEY_Delete, 0));
        assert_eq!(n_items(&t), 4);
        // Ctrl+B with no selection: bold pending
        assert!(k!(&t, GDK_KEY_b, CTRL));
        assert_ne!((*text).pending, 0);
        // Tab: the next block; back to the text, Esc selects it
        assert!(k!(&t, GDK_KEY_Tab, 0));
        assert_eq!(focus(&t), (*item(&t, 3)).frame);
        canvas_item_edit(text);
        assert!(k!(&t, GDK_KEY_ISO_Left_Tab, SHIFT));
        assert_eq!(focus(&t), (*item(&t, 1)).frame);
        canvas_item_edit(text);
        assert!(k!(&t, GDK_KEY_Escape, 0));
        assert_eq!(focus(&t), (*text).frame);
        // Ctrl+V with a picture and text in the clipboard while typing: the
        // text's paste; on the block: a picture
        let clip = g::gtk_widget_get_clipboard((*p).root);
        let (tex, pb) = texture();
        let mut both = [
            gdk::gdk_content_provider_new_typed(gdk::gdk_texture_get_type(), tex),
            gdk::gdk_content_provider_new_typed(glib::gobject_ffi::G_TYPE_STRING, c"text".as_ptr()),
        ];
        let u = gdk::gdk_content_provider_new_union(both.as_mut_ptr(), 2);
        gdk::gdk_clipboard_set_content(clip, u);
        glib::gobject_ffi::g_object_unref(u.cast());
        canvas_item_edit(text);
        assert!(!k!(&t, GDK_KEY_v, CTRL));
        page_test_run(200);
        assert_eq!(n_items(&t), 4);
        canvas_item_select(text);
        assert!(k!(&t, GDK_KEY_V, CTRL));
        page_test_run(300);
        assert_eq!(n_items(&t), 5);
        let pic = item(&t, 4);
        assert_eq!((*pic).kind, CANVAS_BLOCK_IMAGE);
        // Below the text box it was on
        assert_eq!((*pic).x, 100);
        assert!((*pic).y > 300 + 24);
        // At the pointer when it is over the page
        (*p).pointer_in = 1;
        (*p).pointer_x = 33.5;
        (*p).pointer_y = 44.5;
        grab((*p).surface);
        assert!(k!(&t, GDK_KEY_v, CTRL));
        page_test_run(300);
        assert_eq!(n_items(&t), 6);
        assert_eq!((*item(&t, 5)).x, 33);
        assert_eq!((*item(&t, 5)).y, 44);
        // Nothing to paste: not taken
        gdk::gdk_clipboard_set_content(clip, std::ptr::null_mut());
        assert!(!k!(&t, GDK_KEY_v, CTRL));
        glib::gobject_ffi::g_object_unref(tex.cast());
        glib::gobject_ffi::g_object_unref(pb.cast());
    }
    page_test_close(t);
}

/// Buttons shown as pressed under w (the format bar's styles)
fn n_pressed(w: *mut GtkWidget) -> u32 {
    // SAFETY: a live widget tree
    unsafe {
        let mut n = (is_type(w, g::gtk_button_get_type()) && (g::gtk_widget_get_state_flags(w) & g::GTK_STATE_FLAG_CHECKED) != 0) as u32;
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            n += n_pressed(c);
            c = g::gtk_widget_get_next_sibling(c);
        }
        n
    }
}

fn first_text(w: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a live widget tree
    unsafe {
        if is_type(w, g::gtk_text_get_type()) {
            return w;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = first_text(c);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    std::ptr::null_mut()
}

fn more() {
    if no_display() {
        return;
    }
    // SAFETY: a new document and its blocks
    let t = unsafe {
        let doc = canvas_doc_new();
        canvas_doc_add_shape(doc, 100, 100, 80, 60, CANVAS_SHAPE_RECT);
        canvas_doc_add_shape(doc, 300, 100, 60, 60, CANVAS_SHAPE_ELLIPSE);
        canvas_doc_add_text(doc, 100, 300, 200, c"Hello".as_ptr());
        let tb = canvas_doc_add_table(doc, 400, 300, 2, 2);
        canvas_table_set_cell(tb, 0, 0, c"cell".as_ptr());
        page_test_open(doc)
    };
    let p = t.page;
    let rect = item(&t, 0);
    let text = item(&t, 2);
    let table = item(&t, 3);
    // SAFETY: the test's page and its items; new objects freed here
    unsafe {
        // Keypad Enter on a block edits it too
        canvas_item_select(text);
        assert!(k!(&t, GDK_KEY_KP_Enter, 0));
        assert_eq!(focus(&t), (*text).content);
        // Typing: Ctrl+Esc and Alt+Tab are not the block's
        k!(&t, GDK_KEY_Escape, CTRL);
        assert_eq!(focus(&t), (*text).content);
        k!(&t, GDK_KEY_Tab, ALT);
        assert_eq!(focus(&t), (*text).content);
        // Ctrl+I: italic pending, pressed on the format bar
        canvas_page_update_props(p);
        let pressed = n_pressed((*p).root);
        assert!(k!(&t, GDK_KEY_i, CTRL));
        assert_eq!(n_pressed((*p).root), pressed + 1);
        // Blocks in the clipboard, Ctrl+V while typing: the text's
        canvas_page_selection_clear(p);
        canvas_item_select(rect);
        assert!(k!(&t, GDK_KEY_c, CTRL));
        page_test_run(100);
        canvas_item_edit(text);
        assert!(!k!(&t, GDK_KEY_v, CTRL));
        page_test_run(200);
        assert_eq!(n_items(&t), 4);
        // A picture alone in the clipboard, Ctrl+V while typing: a picture
        let clip = g::gtk_widget_get_clipboard((*p).root);
        let (tex, pb) = texture();
        gdk::gdk_clipboard_set_texture(clip, tex);
        glib::gobject_ffi::g_object_unref(tex.cast());
        glib::gobject_ffi::g_object_unref(pb.cast());
        canvas_item_edit(text);
        assert!(k!(&t, GDK_KEY_v, CTRL));
        page_test_run(300);
        assert_eq!(n_items(&t), 5);
        assert_eq!((*item(&t, 4)).kind, CANVAS_BLOCK_IMAGE);
        // Space on a block: the view moved by the pointer
        canvas_item_select(rect);
        assert!(k!(&t, GDK_KEY_space, 0));
        assert_eq!(cursor_name((*p).surface), Some("grab"));
        release(&t, GDK_KEY_space as c_uint);
        // Ctrl+Alt+A, Ctrl+Alt+D, Ctrl+Alt+Enter: not the page's
        canvas_item_select(rect);
        assert!(!k!(&t, GDK_KEY_a, CTRL | ALT));
        assert!(!k!(&t, GDK_KEY_d, CTRL | ALT));
        assert!(!k!(&t, GDK_KEY_Return, CTRL | ALT));
        assert_eq!(n_items(&t), 5);
        // Ctrl+Alt+G on a block, Ctrl+Shift+K on the page: not taken
        canvas_page_selection_clear(p);
        canvas_item_select(rect);
        canvas_page_select_toggle(p, item(&t, 1));
        canvas_item_select(rect);
        assert!(!k!(&t, GDK_KEY_g, CTRL | ALT));
        assert_eq!((*rect).group, 0);
        grab((*p).surface);
        assert!(!k!(&t, GDK_KEY_K, CTRL | SHIFT));
        assert_eq!((*rect).locked, 0);
        // The page focused with a block selected: Ctrl+C / X / D are not
        // taken
        canvas_page_selection_clear(p);
        canvas_page_select_toggle(p, rect);
        grab((*p).surface);
        assert_ne!(canvas_page_is_selected(p, rect), 0);
        assert!(!k!(&t, GDK_KEY_d, CTRL));
        assert!(!k!(&t, GDK_KEY_x, CTRL));
        assert_eq!(n_items(&t), 5);
        // Ctrl+keypad Enter: a text box, not at the pointer
        (*p).pointer_in = 1;
        (*p).pointer_x = 33.5;
        (*p).pointer_y = 44.5;
        grab((*p).surface);
        assert!(k!(&t, GDK_KEY_KP_Enter, CTRL));
        assert_eq!(n_items(&t), 6);
        assert_eq!((*item(&t, 5)).kind, CANVAS_BLOCK_TEXT);
        assert_ne!((*item(&t, 5)).x, 33);
        (*p).pointer_in = 0;
        // V: back to Select; a letter with the zoom button focused: not
        // taken
        grab((*p).surface);
        assert!(k!(&t, GDK_KEY_r, 0));
        assert!(k!(&t, GDK_KEY_v, 0));
        assert_eq!((*p).tool, CANVAS_TOOL_SELECT);
        grab((*p).zoom_button);
        assert!(!k!(&t, GDK_KEY_r, 0));
        assert_eq!((*p).tool, CANVAS_TOOL_SELECT);
        // A table cell typed in: Ctrl+Z is the cell's, Shift+Esc too; Esc
        // selects the table
        let cell = first_text((*table).frame);
        assert!(!cell.is_null());
        grab(cell);
        assert_eq!(focus(&t), cell);
        assert!(!k!(&t, GDK_KEY_z, CTRL));
        assert_eq!(n_items(&t), 6);
        assert!(!k!(&t, GDK_KEY_Escape, SHIFT));
        assert_eq!(focus(&t), cell);
        assert!(k!(&t, GDK_KEY_Escape, 0));
        assert_eq!(focus(&t), (*table).frame);
    }
    page_test_close(t);
}
