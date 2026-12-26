//! canvas_keys: the zoom keys; on the page or a selected block: the tool
//! letters and Esc, Space held to move the view, the arrows (Shift:
//! further), Delete (a point of a line), Return, Esc, Tab, Ctrl+A / C / X /
//! D / V / G / ] / [ / Shift+K / Enter / Z / Y, keypad Enter, Ctrl+Alt left
//! alone, the shortcuts of blocks with the page focused, V, the letters
//! with another widget focused; while typing: Esc and Tab (not with Ctrl or
//! Alt), the format keys (the format bar showing them), undo left to the
//! text or the cell, Ctrl+V of blocks left to the text, of a picture alone
//! taken; Esc in a cell; new text boxes made bold, which keep their height.
//! Keys emitted on the page's key controller.

use crate::support::canvas_page_test::{page_test_close, page_test_items, page_test_open, page_test_run, PageTest};
use crate::support::display::no_display;
use crate::support::{gdk_key, gdk_mods};
use crate::support::{setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::gdk::ffi::GdkModifierType;
use gtk4::prelude::*;
use lookin::canvas::canvas_doc::BlockKind;
use lookin::canvas::canvas_doc::ShapeKind;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_keys::canvas_keys_zoom_step;
use lookin::canvas::canvas_page_private::*;

pub const SUITE: Suite = Suite {
    name: "canvas_keys",
    display: true,
    cases: &[
        ("zoom_step", zoom_step),
        ("page", page_keys),
        ("block", block_keys),
        ("typing", typing),
        ("more", more),
        ("restyled", restyled),
        ("rebuilt", rebuilt),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

use gdk::{
    GDK_KEY_BackSpace, GDK_KEY_Delete, GDK_KEY_Down, GDK_KEY_Escape, GDK_KEY_ISO_Left_Tab, GDK_KEY_KP_Delete,
    GDK_KEY_KP_Enter, GDK_KEY_Left, GDK_KEY_Return, GDK_KEY_Right, GDK_KEY_Tab, GDK_KEY_Up, GDK_KEY_a, GDK_KEY_b,
    GDK_KEY_braceleft, GDK_KEY_braceright, GDK_KEY_bracketleft, GDK_KEY_bracketright, GDK_KEY_c, GDK_KEY_d,
    GDK_KEY_equal, GDK_KEY_g, GDK_KEY_i, GDK_KEY_k, GDK_KEY_minus, GDK_KEY_o, GDK_KEY_q, GDK_KEY_r, GDK_KEY_space,
    GDK_KEY_v, GDK_KEY_x, GDK_KEY_y, GDK_KEY_z, GDK_ALT_MASK as ALT, GDK_CONTROL_MASK as CTRL, GDK_KEY_0, GDK_KEY_E,
    GDK_KEY_G, GDK_KEY_K, GDK_KEY_V, GDK_KEY_Y, GDK_KEY_Z, GDK_SHIFT_MASK as SHIFT,
};

fn controller(t: &PageTest) -> gtk4::EventControllerKey {
    let root = t.page.root().expect("a root");
    let list = root.observe_controllers();
    let mut found: Option<gtk4::EventControllerKey> = None;
    for i in 0..list.n_items() {
        if let Some(c) = list.item(i).and_downcast::<gtk4::EventControllerKey>() {
            assert!(found.is_none());
            found = Some(c);
        }
    }
    let found = found.expect("a key controller");
    assert_eq!(found.propagation_phase(), gtk4::PropagationPhase::Capture);
    found
}

fn key(t: &PageTest, keyval: u32, state: GdkModifierType) -> bool {
    let state = gtk4::gdk::ModifierType::from_bits_truncate(state);
    let ret = controller(t).emit_by_name::<bool>("key-pressed", &[&keyval, &0u32, &state]);
    page_test_run(30);
    ret
}

fn release(t: &PageTest, keyval: u32) {
    controller(t).emit_by_name::<()>("key-released", &[&keyval, &0u32, &gtk4::gdk::ModifierType::empty()]);
}

fn item(t: &PageTest, i: usize) -> CanvasItemRef {
    let items = page_test_items(t);
    assert!(i < items.len());
    items[i].clone()
}

fn n_items(t: &PageTest) -> usize {
    page_test_items(t).len()
}

fn same(a: &CanvasItemRef, b: &CanvasItemRef) -> bool {
    a == b
}

fn focus(t: &PageTest) -> Option<gtk4::Widget> {
    t.page.root().and_then(|r| r.root()).and_then(|r| r.focus())
}

fn frame(it: &CanvasItemRef) -> Option<gtk4::Widget> {
    it.borrow().frame_widget()
}

fn content(it: &CanvasItemRef) -> Option<gtk4::Widget> {
    it.borrow().content_widget()
}

fn cursor_name(w: &impl IsA<gtk4::Widget>) -> Option<String> {
    w.as_ref().cursor().and_then(|c| c.name()).map(|n| n.to_string())
}

fn grab(w: &impl IsA<gtk4::Widget>) {
    w.as_ref().grab_focus();
}

/// A rectangle, an ellipse, a text box, a line of three points
fn open_page() -> PageTest {
    {
        let mut doc = CanvasDoc::new();
        doc.add_shape(100, 100, 80, 60, ShapeKind::Rect);
        doc.add_shape(300, 100, 60, 60, ShapeKind::Ellipse);
        doc.add_text(100, 300, 200, "Hello");
        let line = doc.add_shape(400, 300, 100, 100, ShapeKind::Line);
        let pts =
            [CanvasPoint { x: 10.0, y: 10.0 }, CanvasPoint { x: 50.0, y: 80.0 }, CanvasPoint { x: 90.0, y: 20.0 }];
        line.points.extend_from_slice(&pts[..3]);
        page_test_open(doc)
    }
}

fn zoom_step() {
    const SUPER: GdkModifierType = gdk::GDK_SUPER_MASK;
    let z = canvas_keys_zoom_step;
    assert_eq!(z(gdk_key(GDK_KEY_equal as u32), gdk_mods(CTRL)), 1);
    assert_eq!(z(gdk_key(gdk::GDK_KEY_plus as u32), gdk_mods(CTRL | SHIFT)), 1);
    assert_eq!(z(gdk_key(gdk::GDK_KEY_KP_Add as u32), gdk_mods(CTRL)), 1);
    assert_eq!(z(gdk_key(GDK_KEY_minus as u32), gdk_mods(CTRL)), -1);
    assert_eq!(z(gdk_key(gdk::GDK_KEY_KP_Subtract as u32), gdk_mods(CTRL)), -1);
    assert_eq!(z(gdk_key(GDK_KEY_minus as u32), gdk_mods(CTRL | SHIFT)), i32::MIN);
    assert_eq!(z(gdk_key(GDK_KEY_0 as u32), gdk_mods(CTRL)), 0);
    assert_eq!(z(gdk_key(gdk::GDK_KEY_KP_0 as u32), gdk_mods(CTRL)), 0);
    assert_eq!(z(gdk_key(GDK_KEY_0 as u32), gdk_mods(CTRL | SHIFT)), i32::MIN);
    assert_eq!(z(gdk_key(GDK_KEY_equal as u32), gdk_mods(0)), i32::MIN);
    assert_eq!(z(gdk_key(GDK_KEY_equal as u32), gdk_mods(CTRL | ALT)), i32::MIN);
    assert_eq!(z(gdk_key(GDK_KEY_equal as u32), gdk_mods(ALT)), i32::MIN);
    assert_eq!(z(gdk_key(GDK_KEY_equal as u32), gdk_mods(CTRL | SUPER)), 1);
    assert_eq!(z(gdk_key(gdk::GDK_KEY_1 as u32), gdk_mods(CTRL)), i32::MIN);
}

macro_rules! k {
    ($t:expr, $key:expr, $state:expr) => {
        key($t, $key as u32, $state)
    };
}

fn page_keys() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    p.selection_clear();
    grab(p.surface());
    // Tool letters, Esc back to Select
    assert!(k!(&t, GDK_KEY_r, 0));
    assert_eq!(p.tool.get(), CanvasTool::Rect);
    assert!(k!(&t, GDK_KEY_E, SHIFT));
    assert_eq!(p.tool.get(), CanvasTool::Eraser);
    assert!(!k!(&t, GDK_KEY_r, ALT));
    assert_eq!(p.tool.get(), CanvasTool::Eraser);
    assert!(k!(&t, GDK_KEY_Escape, 0));
    assert_eq!(p.tool.get(), CanvasTool::Select);
    assert!(!k!(&t, GDK_KEY_Escape, 0));
    assert!(!k!(&t, GDK_KEY_q, 0));
    // Zoom
    assert!(k!(&t, GDK_KEY_equal, CTRL));
    assert!(p.ui().viewport.scale() > 1.0);
    assert!(k!(&t, GDK_KEY_0, CTRL));
    assert!((p.ui().viewport.scale() - 1.0).abs() <= 1e-9);
    assert!(k!(&t, GDK_KEY_minus, CTRL));
    assert!(p.ui().viewport.scale() < 1.0);
    k!(&t, GDK_KEY_0, CTRL);
    // Space held: the view moves with a drag (grab cursor), until
    // released
    let view = p.surface(); // the cursor shows on the page
    let before = cursor_name(view);
    assert!(k!(&t, GDK_KEY_space, 0));
    assert_eq!(cursor_name(view).as_deref(), Some("grab"));
    release(&t, GDK_KEY_a as u32);
    assert_eq!(cursor_name(view).as_deref(), Some("grab"));
    release(&t, GDK_KEY_space as u32);
    assert_eq!(cursor_name(view), before);
    assert!(!k!(&t, GDK_KEY_space, SHIFT));
    // Ctrl+A: every block
    assert!(k!(&t, GDK_KEY_a, CTRL));
    let sel = p.selected();
    assert_eq!(sel.len(), 4);
    assert!(!k!(&t, GDK_KEY_a, CTRL | SHIFT));
    // Ctrl+Enter: a new text box
    p.selection_clear();
    p.deselect();
    grab(p.surface());
    assert!(k!(&t, GDK_KEY_Return, CTRL));
    assert_eq!(n_items(&t), 5);
    assert_eq!(item(&t, 4).borrow().kind, BlockKind::Text);
    // Ctrl+Z: undone on the page; Ctrl+Shift+Z and Ctrl+Y: redone
    grab(p.surface());
    assert!(k!(&t, GDK_KEY_z, CTRL));
    assert_eq!(n_items(&t), 4);
    assert!(k!(&t, GDK_KEY_Z, CTRL | SHIFT));
    assert_eq!(n_items(&t), 5);
    grab(p.surface());
    k!(&t, GDK_KEY_z, CTRL);
    assert_eq!(n_items(&t), 4);
    assert!(k!(&t, GDK_KEY_y, CTRL));
    assert_eq!(n_items(&t), 5);
    assert!(!k!(&t, GDK_KEY_Y, CTRL | SHIFT));
    assert!(!k!(&t, GDK_KEY_z, CTRL | ALT));
    // No note: no key
    let dir = p.dir.borrow_mut().take();
    grab(p.surface());
    assert!(!k!(&t, GDK_KEY_r, 0));
    assert!(!k!(&t, GDK_KEY_equal, CTRL));
    *p.dir.borrow_mut() = dir;
    assert_eq!(p.tool.get(), CanvasTool::Select);
    page_test_close(t);
}

fn block_keys() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    let rect = item(&t, 0);
    rect.select();
    assert_eq!(focus(&t), frame(&rect));
    // The arrows: 8, Shift: 40
    assert!(k!(&t, GDK_KEY_Right, 0));
    assert_eq!(rect.borrow().x, 108);
    assert!(k!(&t, GDK_KEY_Down, SHIFT));
    assert_eq!(rect.borrow().y, 140);
    assert!(k!(&t, GDK_KEY_Left, SHIFT));
    assert_eq!(rect.borrow().x, 68);
    assert!(k!(&t, GDK_KEY_Up, 0));
    assert_eq!(rect.borrow().y, 132);
    assert!(!k!(&t, GDK_KEY_Up, ALT));
    assert_eq!(rect.borrow().y, 132);
    // A tool letter on a block too
    assert!(k!(&t, GDK_KEY_o, 0));
    assert_eq!(p.tool.get(), CanvasTool::Ellipse);
    k!(&t, GDK_KEY_Escape, 0);
    assert_eq!(p.tool.get(), CanvasTool::Select);
    // Tab: the next block, Shift+Tab back
    rect.select();
    assert!(k!(&t, GDK_KEY_Tab, 0));
    assert_eq!(focus(&t), frame(&item(&t, 1)));
    assert!(k!(&t, GDK_KEY_ISO_Left_Tab, SHIFT));
    assert_eq!(focus(&t), frame(&rect));
    // Esc: deselected
    assert!(k!(&t, GDK_KEY_Escape, 0));
    assert!(!p.is_selected(Some(&rect)));
    // Ctrl+D: a copy; Ctrl+C then Ctrl+V: pasted; Ctrl+X: cut
    rect.select();
    assert!(k!(&t, GDK_KEY_d, CTRL));
    assert_eq!(n_items(&t), 5);
    assert_eq!(item(&t, 4).borrow().x, 68 + 16);
    assert!(k!(&t, GDK_KEY_c, CTRL));
    assert!(k!(&t, GDK_KEY_v, CTRL));
    page_test_run(200);
    assert_eq!(n_items(&t), 6);
    assert!(k!(&t, GDK_KEY_x, CTRL));
    assert_eq!(n_items(&t), 5);
    // Ctrl+G: grouped; Ctrl+Shift+G: ungrouped
    rect.select();
    p.select_toggle(Some(&item(&t, 1)));
    rect.select();
    assert!(k!(&t, GDK_KEY_g, CTRL));
    assert!(rect.borrow().group > 0);
    assert_eq!(item(&t, 1).borrow().group, rect.borrow().group);
    assert!(k!(&t, GDK_KEY_G, CTRL | SHIFT));
    assert_eq!(rect.borrow().group, 0);
    // Ctrl+Shift+K: locked, again: unlocked
    rect.select();
    assert!(k!(&t, GDK_KEY_K, CTRL | SHIFT));
    assert!(rect.borrow().locked);
    assert!(k!(&t, GDK_KEY_k, CTRL | SHIFT));
    assert!(!rect.borrow().locked);
    assert!(!k!(&t, GDK_KEY_k, CTRL));
    // Ctrl+] one step up, Ctrl+Shift+] to the front, Ctrl+[ back
    p.selection_clear();
    rect.select();
    assert!(k!(&t, GDK_KEY_bracketright, CTRL));
    assert!(same(&item(&t, 1), &rect));
    assert!(k!(&t, GDK_KEY_braceright, CTRL | SHIFT));
    assert!(same(&item(&t, n_items(&t) - 1), &rect));
    assert!(k!(&t, GDK_KEY_bracketleft, CTRL));
    assert!(same(&item(&t, n_items(&t) - 2), &rect));
    assert!(k!(&t, GDK_KEY_braceleft, CTRL | SHIFT));
    assert!(same(&item(&t, 0), &rect));
    // Delete: removed
    rect.select();
    let n = n_items(&t);
    assert!(k!(&t, GDK_KEY_Delete, 0));
    assert_eq!(n_items(&t), n - 1);
    // Delete on a line with its middle point active: that point
    let mut line: Option<CanvasItemRef> = None;
    for i in 0..n_items(&t) {
        if item(&t, i).borrow().shape_type == ShapeKind::Line && item(&t, i).borrow().kind == BlockKind::Shape {
            line = Some(item(&t, i));
        }
    }
    let line = line.expect("a line");
    line.select();
    line.borrow_mut().active_point = 1;
    assert!(k!(&t, GDK_KEY_BackSpace, 0));
    assert_eq!(line.borrow().points.len(), 2);
    assert_eq!(n_items(&t), n - 1);
    // Its end active: the line goes
    line.borrow_mut().active_point = 0;
    assert!(k!(&t, GDK_KEY_KP_Delete, 0));
    assert_eq!(n_items(&t), n - 2);
    // Return: edits the block (the text box typed in)
    let mut text: Option<CanvasItemRef> = None;
    for i in 0..n_items(&t) {
        if item(&t, i).borrow().kind == BlockKind::Text {
            text = Some(item(&t, i));
        }
    }
    let text = text.expect("a text box");
    text.select();
    assert!(k!(&t, GDK_KEY_Return, 0));
    assert_eq!(focus(&t), content(&text));
    page_test_close(t);
}

/// A 12 x 9 texture
fn texture() -> gtk4::gdk::Texture {
    let pb = gtk4::gdk_pixbuf::Pixbuf::new(gtk4::gdk_pixbuf::Colorspace::Rgb, false, 8, 12, 9).expect("a pixbuf");
    pb.fill(0x123456ff);
    #[allow(deprecated)] // (as the C test: a texture of a pixbuf)
    gtk4::gdk::Texture::for_pixbuf(&pb)
}

/// The clipboard of the page
fn clipboard(p: &CanvasPage) -> gtk4::gdk::Clipboard {
    p.root().expect("a root").clipboard()
}

fn typing() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    let text = item(&t, 2);
    text.edit();
    assert_eq!(focus(&t), content(&text));
    // Letters, Space, Ctrl+A, Ctrl+Z are the text's
    assert!(!k!(&t, GDK_KEY_r, 0));
    assert_eq!(p.tool.get(), CanvasTool::Select);
    assert!(!k!(&t, GDK_KEY_space, 0));
    assert!(!k!(&t, GDK_KEY_a, CTRL));
    assert!(!k!(&t, GDK_KEY_z, CTRL));
    assert!(!k!(&t, GDK_KEY_Delete, 0));
    assert_eq!(n_items(&t), 4);
    // Ctrl+B with no selection: bold pending
    assert!(k!(&t, GDK_KEY_b, CTRL));
    assert!(!text.borrow().pending.is_empty());
    // Tab: the next block; back to the text, Esc selects it
    assert!(k!(&t, GDK_KEY_Tab, 0));
    assert_eq!(focus(&t), frame(&item(&t, 3)));
    text.edit();
    assert!(k!(&t, GDK_KEY_ISO_Left_Tab, SHIFT));
    assert_eq!(focus(&t), frame(&item(&t, 1)));
    text.edit();
    assert!(k!(&t, GDK_KEY_Escape, 0));
    assert_eq!(focus(&t), frame(&text));
    // Ctrl+V with a picture and text in the clipboard while typing: the
    // text's paste; on the block: a picture
    let clip = clipboard(p);
    let tex = texture();
    let both = [
        gtk4::gdk::ContentProvider::for_value(&tex.to_value()),
        gtk4::gdk::ContentProvider::for_value(&"text".to_value()),
    ];
    let u = gtk4::gdk::ContentProvider::new_union(&both);
    clip.set_content(Some(&u)).expect("set");
    text.edit();
    assert!(!k!(&t, GDK_KEY_v, CTRL));
    page_test_run(200);
    assert_eq!(n_items(&t), 4);
    text.select();
    assert!(k!(&t, GDK_KEY_V, CTRL));
    page_test_run(300);
    assert_eq!(n_items(&t), 5);
    let pic = item(&t, 4);
    assert_eq!(pic.borrow().kind, BlockKind::Image);
    // Below the text box it was on
    assert_eq!(pic.borrow().x, 100);
    assert!(pic.borrow().y > 300 + 24);
    // At the pointer when it is over the page
    p.pointer_in.set(true);
    p.pointer_x.set(33.5);
    p.pointer_y.set(44.5);
    grab(p.surface());
    assert!(k!(&t, GDK_KEY_v, CTRL));
    page_test_run(300);
    assert_eq!(n_items(&t), 6);
    assert_eq!(item(&t, 5).borrow().x, 33);
    assert_eq!(item(&t, 5).borrow().y, 44);
    // Nothing to paste: not taken
    clip.set_content(None::<&gtk4::gdk::ContentProvider>).expect("set");
    assert!(!k!(&t, GDK_KEY_v, CTRL));
    page_test_close(t);
}

/// Buttons shown as pressed under w (the format bar's styles)
fn n_pressed(w: &gtk4::Widget) -> u32 {
    let mut n = (w.is::<gtk4::Button>() && w.state_flags().contains(gtk4::StateFlags::CHECKED)) as u32;
    let mut c = w.first_child();
    while let Some(x) = c {
        n += n_pressed(&x);
        c = x.next_sibling();
    }
    n
}

fn first_text(w: &gtk4::Widget) -> Option<gtk4::Widget> {
    if w.is::<gtk4::Text>() {
        return Some(w.clone());
    }
    let mut c = w.first_child();
    while let Some(x) = c {
        if let Some(f) = first_text(&x) {
            return Some(f);
        }
        c = x.next_sibling();
    }
    None
}

fn more() {
    if no_display() {
        return;
    }
    let t = {
        let mut doc = CanvasDoc::new();
        doc.add_shape(100, 100, 80, 60, ShapeKind::Rect);
        doc.add_shape(300, 100, 60, 60, ShapeKind::Ellipse);
        doc.add_text(100, 300, 200, "Hello");
        let tb = doc.add_table(400, 300, 2, 2);
        tb.set_cell(0, 0, "cell");
        page_test_open(doc)
    };
    let p = &*t.page;
    let rect = item(&t, 0);
    let text = item(&t, 2);
    let table = item(&t, 3);
    // Keypad Enter on a block edits it too
    text.select();
    assert!(k!(&t, GDK_KEY_KP_Enter, 0));
    assert_eq!(focus(&t), content(&text));
    // Typing: Ctrl+Esc and Alt+Tab are not the block's
    k!(&t, GDK_KEY_Escape, CTRL);
    assert_eq!(focus(&t), content(&text));
    k!(&t, GDK_KEY_Tab, ALT);
    assert_eq!(focus(&t), content(&text));
    // Ctrl+I: italic pending, pressed on the format bar
    p.update_props();
    // (the root not held: it must go with the window)
    let pressed = n_pressed(&p.root().expect("a root"));
    assert!(k!(&t, GDK_KEY_i, CTRL));
    assert_eq!(n_pressed(&p.root().expect("a root")), pressed + 1);
    // Blocks in the clipboard, Ctrl+V while typing: the text's
    p.selection_clear();
    rect.select();
    assert!(k!(&t, GDK_KEY_c, CTRL));
    page_test_run(100);
    text.edit();
    assert!(!k!(&t, GDK_KEY_v, CTRL));
    page_test_run(200);
    assert_eq!(n_items(&t), 4);
    // A picture alone in the clipboard, Ctrl+V while typing: a picture
    clipboard(p).set_texture(&texture());
    text.edit();
    assert!(k!(&t, GDK_KEY_v, CTRL));
    page_test_run(300);
    assert_eq!(n_items(&t), 5);
    assert_eq!(item(&t, 4).borrow().kind, BlockKind::Image);
    // Space on a block: the view moved by the pointer
    rect.select();
    assert!(k!(&t, GDK_KEY_space, 0));
    assert_eq!(cursor_name(p.surface()).as_deref(), Some("grab"));
    release(&t, GDK_KEY_space as u32);
    // Ctrl+Alt+A, Ctrl+Alt+D, Ctrl+Alt+Enter: not the page's
    rect.select();
    assert!(!k!(&t, GDK_KEY_a, CTRL | ALT));
    assert!(!k!(&t, GDK_KEY_d, CTRL | ALT));
    assert!(!k!(&t, GDK_KEY_Return, CTRL | ALT));
    assert_eq!(n_items(&t), 5);
    // Ctrl+Alt+G on a block, Ctrl+Shift+K on the page: not taken
    p.selection_clear();
    rect.select();
    p.select_toggle(Some(&item(&t, 1)));
    rect.select();
    assert!(!k!(&t, GDK_KEY_g, CTRL | ALT));
    assert_eq!(rect.borrow().group, 0);
    grab(p.surface());
    assert!(!k!(&t, GDK_KEY_K, CTRL | SHIFT));
    assert!(!rect.borrow().locked);
    // The page focused with a block selected: Ctrl+C / X / D are not
    // taken
    p.selection_clear();
    p.select_toggle(Some(&rect));
    grab(p.surface());
    assert!(p.is_selected(Some(&rect)));
    assert!(!k!(&t, GDK_KEY_d, CTRL));
    assert!(!k!(&t, GDK_KEY_x, CTRL));
    assert_eq!(n_items(&t), 5);
    // Ctrl+keypad Enter: a text box, not at the pointer
    p.pointer_in.set(true);
    p.pointer_x.set(33.5);
    p.pointer_y.set(44.5);
    grab(p.surface());
    assert!(k!(&t, GDK_KEY_KP_Enter, CTRL));
    assert_eq!(n_items(&t), 6);
    assert_eq!(item(&t, 5).borrow().kind, BlockKind::Text);
    assert_ne!(item(&t, 5).borrow().x, 33);
    p.pointer_in.set(false);
    // V: back to Select; a letter with the zoom button focused: not
    // taken
    grab(p.surface());
    assert!(k!(&t, GDK_KEY_r, 0));
    assert!(k!(&t, GDK_KEY_v, 0));
    assert_eq!(p.tool.get(), CanvasTool::Select);
    grab(&p.ui().zoom_button);
    assert!(!k!(&t, GDK_KEY_r, 0));
    assert_eq!(p.tool.get(), CanvasTool::Select);
    // A table cell typed in: Ctrl+Z is the cell's, Shift+Esc too; Esc
    // selects the table
    let cell = first_text(&frame(&table).expect("a frame")).expect("a cell");
    grab(&cell);
    assert_eq!(focus(&t), Some(cell.clone()));
    assert!(!k!(&t, GDK_KEY_z, CTRL));
    assert_eq!(n_items(&t), 6);
    assert!(!k!(&t, GDK_KEY_Escape, SHIFT));
    assert_eq!(focus(&t), Some(cell));
    assert!(k!(&t, GDK_KEY_Escape, 0));
    assert_eq!(focus(&t), frame(&table));
    page_test_close(t);
}

/// New text boxes typed in, all their text then made bold: they keep the
/// height of their text
fn restyled() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    grab(p.surface());
    for n in 0..4 {
        assert!(k!(&t, GDK_KEY_Return, CTRL));
        page_test_run(60);
        let view = focus(&t).and_downcast::<gtk4::TextView>().expect("a text box typed in");
        for c in ["Hello", " ", "canvas"] {
            view.emit_by_name::<()>("insert-at-cursor", &[&c]);
            page_test_run(30);
        }
        view.emit_by_name::<()>("select-all", &[&true]);
        page_test_run(100);
        assert!(k!(&t, GDK_KEY_b, CTRL));
        page_test_run(250);
        assert!(view.height() > 10, "box {n}: height {}", view.height());
        k!(&t, GDK_KEY_Escape, 0);
        k!(&t, GDK_KEY_Delete, 0);
    }
    page_test_close(t);
}

/// The text boxes built again by an undo or a redo have the height of their
/// text, not the one of a text wrapped to no width
fn rebuilt() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    grab(p.surface());
    assert!(k!(&t, GDK_KEY_Return, CTRL));
    page_test_run(60);
    let view = focus(&t).and_downcast::<gtk4::TextView>().expect("a text box typed in");
    view.emit_by_name::<()>("insert-at-cursor", &[&"some words on one line"]);
    page_test_run(250);
    let last_height = || p.surface().last_child().expect("the box").height();
    let height = last_height();
    k!(&t, GDK_KEY_Escape, 0);
    k!(&t, GDK_KEY_Delete, 0);
    for n in 0..4 {
        p.undo(false);
        page_test_run(250);
        assert_eq!(last_height(), height, "undo {n}");
        p.undo(true);
        page_test_run(60);
    }
    page_test_close(t);
}
