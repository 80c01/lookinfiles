//! canvas_page: a page made and freed; the focus and the selection (focused
//! and current item, focus_next, select_alone / toggle / box / all, groups,
//! locked blocks, focus_changed); changes with undo and redo, autosave,
//! save_now, load, prune_media; blocks removed, copied (pictures of another
//! note copied over, bindings and groups kept among the copies), moved,
//! reordered, styled; new text boxes, shapes, tables, pictures (scaled
//! down), their place; the tool and the panel.

use crate::support::app::app_new;
use crate::support::canvas_page_test::{
    page_test_button, page_test_close, page_test_count_class, page_test_doc, page_test_items, page_test_open,
    page_test_png, page_test_run, PageTest,
};
use crate::support::display::no_display;
use crate::support::widget_tree::emit;
use crate::support::{assert_expected_messages, expect_message, setenv, Suite};
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_item::{canvas_item_edit, canvas_item_select, canvas_item_set_locked};
use lookin::canvas::canvas_page::*;
use lookin::canvas::canvas_page_private::*;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "canvas_page",
    display: true,
    cases: &[
        ("new_free", new_free),
        ("selection", selection),
        ("groups_locks", groups_locks),
        ("changes", changes),
        ("blocks", blocks),
        ("order_style", order_style),
        ("new_blocks", new_blocks),
        ("tool_props", tool_props),
        ("crop", crop),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn item(t: &PageTest, i: usize) -> CanvasItemRef {
    let items = page_test_items(t);
    assert!(i < items.len());
    items[i].clone()
}

fn n_items(t: &PageTest) -> usize {
    page_test_items(t).len()
}

/// The frame of block i
fn frame(t: &PageTest, i: usize) -> Option<gtk4::Widget> {
    item(t, i).borrow().frame_widget()
}

/// The frame of a block
fn frame_of(it: &CanvasItemRef) -> Option<gtk4::Widget> {
    it.borrow().frame_widget()
}

fn focus(t: &PageTest) -> Option<gtk4::Widget> {
    // SAFETY: the test's window, alive until page_test_close()
    let win: gtk4::Window = unsafe { from_glib_none(t.win.cast::<gtk4::ffi::GtkWindow>()) };
    gtk4::prelude::RootExt::focus(&win)
}

/// The page surface as a widget
fn surface(p: &CanvasPage) -> Option<gtk4::Widget> {
    Some(p.surface().clone().upcast())
}

/// it is block i of the page
fn is_item(t: &PageTest, it: Option<CanvasItemRef>, i: usize) -> bool {
    it.is_some_and(|it| Rc::ptr_eq(&it, &item(t, i)))
}

/// The tooltip of the first widget under w that has one starting with
/// start, or None
fn tooltip_from(w: &gtk4::Widget, start: &str) -> Option<String> {
    if let Some(tip) = w.tooltip_text() {
        if tip.starts_with(start) {
            return Some(tip.to_string());
        }
    }
    let mut c = w.first_child();
    while let Some(child) = c {
        if let Some(f) = tooltip_from(&child, start) {
            return Some(f);
        }
        c = child.next_sibling();
    }
    None
}

/// The indexes of the selected blocks, "0 2"
fn selected(t: &PageTest, items: Vec<CanvasItemRef>) -> String {
    let mut s = String::new();
    {
        for it in items {
            for k in 0..n_items(t) {
                if Rc::ptr_eq(&item(t, k), &it) {
                    if !s.is_empty() {
                        s.push(' ');
                    }
                    s.push_str(&k.to_string());
                }
            }
        }
    }
    s
}

fn assert_selected(t: &PageTest, want: &str) {
    let got = selected(t, canvas_page_selected(&t.page));
    assert_eq!(got, want);
}

/// 0: a rectangle, 1: an ellipse, 2: a text box, 3: a locked rectangle,
/// 4 and 5: grouped shapes, 6: a picture
fn open_page() -> PageTest {
    let t = {
        let mut doc = CanvasDoc::new();
        doc.add_shape(100, 100, 80, 60, CANVAS_SHAPE_RECT);
        doc.add_shape(300, 100, 60, 60, CANVAS_SHAPE_ELLIPSE);
        doc.add_text(100, 300, 200, "Hello");
        doc.add_shape(500, 300, 50, 50, CANVAS_SHAPE_RECT).locked = true;
        doc.add_shape(600, 100, 40, 40, CANVAS_SHAPE_DIAMOND).group = 3;
        doc.add_shape(700, 100, 40, 40, CANVAS_SHAPE_DIAMOND).group = 3;
        doc.add_image(50, 500, 60, 40, "media/0001.png");
        page_test_open(doc)
    };
    page_test_png(&t.dir.join("media").join("0001.png"), 6, 4, 0xff0000ff);
    t
}

fn block(doc: &CanvasDoc, i: usize) -> &CanvasBlock {
    assert!(i < doc.blocks.len());
    &doc.blocks[i]
}

fn new_free() {
    if no_display() {
        return;
    }
    let app = app_new();
    {
        let p = canvas_page_new(app);
        assert_eq!(p.app, app);
        assert!(p.snap_grid.get());
        assert!(!p.history.borrow().can_undo());
        assert!(p.selection.borrow().is_empty());
        assert!(p.dir.borrow().is_none());
        assert_eq!(p.tool.get(), CANVAS_TOOL_SELECT);
        // (freed when dropped)
    }
    // SAFETY: an AppData of zeros (C's `AppData app = {0}`), freed after
    // the page
    unsafe { glib::ffi::g_free(app.cast()) };
}

fn selection() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    // Opened: nothing focused; the first block focused by focus_next
    assert!(canvas_page_focused_item(p).is_none());
    canvas_page_focus_next(p, None, 1);
    page_test_run(20);
    assert!(is_item(&t, canvas_page_focused_item(p), 0));
    assert_eq!(canvas_page_focused_widget(p), frame(&t, 0));
    assert_selected(&t, "0");
    // Deselected: the page focused, nothing current
    canvas_page_deselect(p);
    assert_eq!(focus(&t), surface(p));
    assert!(canvas_page_focused_item(p).is_none());
    assert!(canvas_page_current_item(p).is_none());
    assert_selected(&t, "");
    // focus_next: from nothing, the first or the last; wraps
    canvas_page_focus_next(p, None, 1);
    assert_eq!(focus(&t), frame(&t, 0));
    canvas_page_focus_next(p, None, -1);
    assert_eq!(focus(&t), frame(&t, 6));
    canvas_page_focus_next(p, Some(&item(&t, 6)), 1);
    assert_eq!(focus(&t), frame(&t, 0));
    canvas_page_focus_next(p, Some(&item(&t, 0)), -1);
    assert_eq!(focus(&t), frame(&t, 6));
    canvas_page_focus_next(p, Some(&item(&t, 2)), 1);
    assert_eq!(focus(&t), frame(&t, 3));
    // The last focus restored after the focus left the page
    p.ui().zoom_button.grab_focus();
    page_test_run(20);
    assert!(canvas_page_focused_item(p).is_none());
    assert!(is_item(&t, canvas_page_current_item(p), 3));
    assert!(canvas_page_is_selected(p, Some(&item(&t, 3))));
    canvas_page_restore_focus(p);
    assert_eq!(focus(&t), frame(&t, 3));
    // Toggle: added with the current block; a group comes whole
    canvas_item_select(&item(&t, 0));
    canvas_page_select_toggle(p, Some(&item(&t, 1)));
    assert_selected(&t, "0 1");
    assert_eq!(focus(&t), frame(&t, 1));
    canvas_page_select_toggle(p, Some(&item(&t, 4)));
    assert_selected(&t, "0 1 4 5");
    assert!(canvas_page_is_selected(p, Some(&item(&t, 5))));
    assert!(!canvas_page_is_selected(p, Some(&item(&t, 2))));
    assert!(!canvas_page_is_selected(p, None));
    // Taken out: the group goes whole; the focused one out: the last
    // one focused
    canvas_page_select_toggle(p, Some(&item(&t, 5)));
    assert_selected(&t, "0 1");
    assert_eq!(focus(&t), frame(&t, 1));
    canvas_page_select_toggle(p, Some(&item(&t, 1)));
    assert_selected(&t, "0");
    assert_eq!(focus(&t), frame(&t, 0));
    canvas_page_select_toggle(p, Some(&item(&t, 0)));
    assert_selected(&t, "");
    assert_eq!(focus(&t), surface(p));
    canvas_page_select_toggle(p, None);
    // Alone: a block of a group brings its group
    canvas_page_select_alone(p, Some(&item(&t, 5)));
    canvas_item_select(&item(&t, 5));
    assert_selected(&t, "4 5");
    canvas_page_select_alone(p, Some(&item(&t, 1)));
    canvas_item_select(&item(&t, 1));
    assert_selected(&t, "1");
    canvas_page_select_alone(p, None);
    // All: not the locked one, the top block focused
    canvas_page_select_all(p);
    assert_selected(&t, "0 1 2 4 5 6");
    assert_eq!(focus(&t), frame(&t, 6));
    assert_eq!(selected(&t, canvas_page_selected_unlocked(p)), "0 1 2 4 5 6");
    // A box: the blocks wholly in it, not locked ones; extend keeps
    canvas_page_deselect(p);
    canvas_page_select_box(p, 90, 90, 300, 100, false);
    assert_selected(&t, "0 1");
    assert_eq!(focus(&t), frame(&t, 1));
    // (one only partly in it: left out)
    canvas_page_select_box(p, 90, 90, 250, 100, false);
    assert_selected(&t, "0");
    // (an empty box clears the set; the focused block stays current)
    canvas_page_select_box(p, 480, 280, 100, 100, false);
    assert_selected(&t, "0");
    assert_eq!(p.selection.borrow().len(), 0);
    canvas_item_select(&item(&t, 2));
    canvas_page_select_box(p, 590, 90, 60, 60, true);
    assert_selected(&t, "2 4 5");
    // focus_changed: a block outside the selection, alone (with its
    // group)
    canvas_page_focus_changed(p, frame(&t, 1).as_ref());
    assert_eq!(p.selection.borrow().len(), 0);
    canvas_page_focus_changed(p, frame(&t, 4).as_ref());
    assert_eq!(p.selection.borrow().len(), 2);
    canvas_page_focus_changed(p, None);
    canvas_page_focus_changed(p, Some(p.ui().zoom_button.upcast_ref()));
    assert_eq!(p.selection.borrow().len(), 2);
    canvas_page_selection_clear(p);
    assert_eq!(p.selection.borrow().len(), 0);
    assert!(!frame(&t, 4).unwrap().has_css_class("canvas-selected"));
    // The box of a block: its frame at least
    let b = canvas_page_item_box(&item(&t, 2));
    assert_eq!(b.x, 100);
    assert_eq!(b.y, 300);
    assert!(b.w >= 200);
    assert!(b.h >= frame(&t, 2).unwrap().height());
    page_test_close(t);
}

fn groups_locks() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    // One block: no group; two: a group, a new number
    canvas_page_select_alone(p, Some(&item(&t, 0)));
    canvas_item_select(&item(&t, 0));
    assert!(!canvas_page_can_group(p));
    assert!(!canvas_page_can_ungroup(p));
    canvas_page_select_toggle(p, Some(&item(&t, 1)));
    assert!(canvas_page_can_group(p));
    canvas_page_group_selected(p);
    assert_eq!(item(&t, 0).borrow().group, 4);
    assert_eq!(item(&t, 1).borrow().group, 4);
    assert!(!canvas_page_can_group(p));
    assert!(canvas_page_can_ungroup(p));
    assert!(p.history.borrow().can_undo());
    // Ungrouped: both stay selected
    canvas_page_ungroup_selected(p);
    assert_eq!(item(&t, 0).borrow().group, 0);
    assert_selected(&t, "0 1");
    canvas_page_ungroup_selected(p); // nothing to ungroup
    // Locked: toggled for all; one unlocked among them locks all
    canvas_page_select_toggle(p, Some(&item(&t, 3)));
    assert_selected(&t, "0 1 3");
    canvas_page_toggle_lock(p);
    assert_ne!(item(&t, 0).borrow().locked, 0);
    assert_ne!(item(&t, 1).borrow().locked, 0);
    assert_ne!(item(&t, 3).borrow().locked, 0);
    canvas_page_toggle_lock(p);
    assert_eq!(item(&t, 0).borrow().locked, 0);
    assert_eq!(item(&t, 3).borrow().locked, 0);
    canvas_page_toggle_lock(p);
    // Movable: not locked, not in a group holding a locked block
    canvas_item_set_locked(&item(&t, 0), false);
    canvas_item_set_locked(&item(&t, 1), false);
    item(&t, 4).borrow_mut().group = 3;
    canvas_item_set_locked(&item(&t, 4), true);
    canvas_page_select_all(p);
    canvas_page_select_toggle(p, Some(&item(&t, 3)));
    canvas_page_select_toggle(p, Some(&item(&t, 4)));
    assert_eq!(selected(&t, canvas_page_selected_movable(p)), "0 1 2 6");
    // A removed block leaves a group of one: no group any more
    canvas_item_set_locked(&item(&t, 4), false);
    canvas_page_remove_item(&item(&t, 4));
    assert_eq!(item(&t, 4).borrow().group, 0);
    page_test_close(t);
}

fn changes() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    assert!(!p.dirty.get());
    assert!(!p.history.borrow().can_undo());
    // A change: undoable, saved shortly after
    canvas_page_select_alone(p, Some(&item(&t, 0)));
    canvas_item_select(&item(&t, 0));
    canvas_page_move_selected(p, 10, -5);
    assert_eq!(item(&t, 0).borrow().x, 110);
    assert_eq!(item(&t, 0).borrow().y, 95);
    assert!(p.dirty.get());
    assert!(p.save_source.borrow().is_some());
    page_test_run(1000);
    assert!(!p.dirty.get());
    let saved = CanvasDoc::load(&t.dir).unwrap();
    assert_eq!(block(&saved, 0).x, 110);
    // Moved at the page edge: kept together
    canvas_page_select_toggle(p, Some(&item(&t, 1)));
    canvas_page_move_selected(p, -200, 0);
    assert_eq!(item(&t, 0).borrow().x, 0);
    assert_eq!(item(&t, 1).borrow().x, 190);
    // Undo, redo
    canvas_page_undo(p, false);
    assert_eq!(item(&t, 0).borrow().x, 110);
    assert_eq!(focus(&t), surface(p));
    canvas_page_undo(p, true);
    assert_eq!(item(&t, 0).borrow().x, 0);
    canvas_page_undo(p, true); // nothing to redo
    assert_eq!(item(&t, 0).borrow().x, 0);
    // Not while a drag is under way
    p.drag.borrow_mut().band = Some(gtk4::Label::new(None).upcast());
    canvas_page_undo(p, false);
    assert_eq!(item(&t, 0).borrow().x, 0);
    p.drag.borrow_mut().band = None;
    // save_now: written at once
    assert!(canvas_page_save_now(p));
    assert!(!p.dirty.get());
    assert!(p.save_source.borrow().is_none());
    // remember: a state pushed; state: the page as XML
    canvas_page_remember(p);
    let state = canvas_page_state(p);
    assert!(state.starts_with("<?xml"));
    assert!(state.contains("Hello"));
    // The extent: the blocks with a margin
    canvas_page_update_extent(p);
    let (w, h) = p.surface().size_request();
    assert_eq!(w, 740 + 400);
    assert!(h >= 540 + 400);
    // Loaded again: the history dropped, Select
    canvas_page_set_tool(p, CANVAS_TOOL_RECT);
    let gen = p.generation.get();
    canvas_page_load(p, &t.dir, Some("Again"));
    assert_eq!(p.generation.get(), gen + 1);
    assert!(!p.history.borrow().can_undo());
    assert_eq!(p.tool.get(), CANVAS_TOOL_SELECT);
    assert_eq!(p.ui().title.text(), "Again");
    assert_eq!(n_items(&t), 7);
    // A missing note: an empty page, a warning
    let missing = t.base.join("missing");
    expect_message(None, glib::ffi::G_LOG_LEVEL_WARNING, "canvas: cannot read*");
    canvas_page_load(p, &missing, None);
    assert_expected_messages();
    assert_eq!(n_items(&t), 0);
    assert_eq!(p.ui().title.text(), "");
    canvas_page_load(p, &t.dir, Some("Note"));
    // Media no block uses: pruned
    let stray = t.dir.join("media").join("0099.png");
    page_test_png(&stray, 2, 2, 0);
    canvas_page_prune_media(p);
    assert!(!stray.exists());
    assert!(t.dir.join("media").join("0001.png").exists());
    // No note: nothing remembered or scheduled
    let dir = p.dir.borrow_mut().take();
    canvas_page_remember(p);
    canvas_page_schedule_save(p);
    assert!(!p.history.borrow().can_undo());
    assert!(!p.dirty.get());
    *p.dir.borrow_mut() = dir;
    page_test_close(t);
}

fn blocks() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    // The selected blocks as a document, in page order
    canvas_page_select_alone(p, Some(&item(&t, 2)));
    canvas_item_select(&item(&t, 2));
    canvas_page_select_toggle(p, Some(&item(&t, 0)));
    let doc = canvas_page_selected_doc(p);
    assert_eq!(doc.blocks.len(), 2);
    assert_eq!(block(&doc, 0).kind, CANVAS_BLOCK_SHAPE);
    assert_eq!(block(&doc, 1).kind, CANVAS_BLOCK_TEXT);
    // Copies: new ids, offset, kept on the page, selected
    let top = item(&t, 6).borrow().id;
    assert_eq!(canvas_page_add_copies(p, &doc, -150, 10, Some(&t.dir)), 2);
    assert_eq!(n_items(&t), 9);
    assert_eq!(item(&t, 7).borrow().x, 0);
    assert_eq!(item(&t, 7).borrow().y, 110);
    assert_eq!(item(&t, 7).borrow().id, top + 1);
    assert_eq!(item(&t, 8).borrow().id, top + 2);
    assert_selected(&t, "7 8");
    assert_eq!(canvas_page_add_copies(p, &CanvasDoc::new(), 0, 0, None), 0);
    // From another note: its picture copied over; a line bound to a
    // block copied with it stays bound, else lets go; a group a new
    // number
    let other = t.base.join("other");
    page_test_png(&other.join("media").join("0001.png"), 4, 4, 0x00ff00ff);
    let mut doc = CanvasDoc::new();
    let img = doc.add_image(10, 10, 30, 30, "media/0001.png");
    img.id = 50;
    img.group = 3;
    let sh = doc.add_shape(60, 10, 30, 30, CANVAS_SHAPE_RECT);
    sh.id = 51;
    sh.group = 3;
    let line = doc.add_shape(10, 60, 100, 100, CANVAS_SHAPE_ARROW);
    line.id = 52;
    line.start_id = 50;
    line.end_id = 77;
    let pts = [CanvasPoint { x: 10.0, y: 10.0 }, CanvasPoint { x: 90.0, y: 90.0 }];
    line.points.extend_from_slice(&pts[..2]);
    doc.add_image(10, 10, 30, 30, "media/0404.png"); // missing: skipped
    expect_message(None, glib::ffi::G_LOG_LEVEL_WARNING, "canvas: cannot copy the picture*");
    assert_eq!(canvas_page_add_copies(p, &doc, 0, 0, Some(&other)), 3);
    assert_expected_messages();
    let ci = item(&t, 9);
    assert_ne!(ci.borrow().src, "media/0001.png");
    assert!(t.dir.join(&ci.borrow().src).is_file());
    assert_eq!(ci.borrow().group, 4);
    assert_eq!(item(&t, 10).borrow().group, 4);
    assert_eq!(item(&t, 11).borrow().start_id, ci.borrow().id);
    assert_eq!(item(&t, 11).borrow().end_id, 0);
    // Removed: not the locked ones
    canvas_page_select_all(p);
    canvas_page_select_toggle(p, Some(&item(&t, 3)));
    canvas_page_remove_selected(p);
    assert_eq!(n_items(&t), 1);
    assert_ne!(item(&t, 0).borrow().locked, 0);
    assert_eq!(focus(&t), surface(p));
    canvas_page_undo(p, false);
    assert_eq!(n_items(&t), 12);
    // Two groups copied: a new number each
    let mut doc = CanvasDoc::new();
    for i in 0..4 {
        doc.add_shape(10 + 50 * i, 10, 30, 30, CANVAS_SHAPE_RECT).group = 1 + i / 2;
    }
    assert_eq!(canvas_page_add_copies(p, &doc, 0, 0, None), 4);
    assert_eq!(item(&t, 12).borrow().group, 5);
    assert_eq!(item(&t, 13).borrow().group, 5);
    assert_eq!(item(&t, 14).borrow().group, 6);
    assert_eq!(item(&t, 15).borrow().group, 6);
    page_test_close(t);
}

fn order_style() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    let a = item(&t, 0);
    let b = item(&t, 1);
    let is = |i: usize, it: &CanvasItemRef| Rc::ptr_eq(&item(&t, i), it);
    // One step up, then to the front, back down, to the back
    canvas_page_select_alone(p, Some(&a));
    canvas_item_select(&a);
    canvas_page_reorder_selected(p, 1);
    assert!(is(1, &a));
    canvas_page_reorder_selected(p, 2);
    assert!(is(6, &a));
    canvas_page_reorder_selected(p, -1);
    assert!(is(5, &a));
    canvas_page_reorder_selected(p, -2);
    assert!(is(0, &a));
    // Two together keep their order; a step does not pass a selected one
    canvas_page_select_toggle(p, Some(&b));
    canvas_page_reorder_selected(p, 2);
    assert!(is(5, &a));
    assert!(is(6, &b));
    canvas_page_reorder_selected(p, 1);
    assert!(is(5, &a));
    canvas_page_reorder_selected(p, -2);
    assert!(is(0, &a));
    assert!(is(1, &b));
    // A style
    let st = CanvasShapeStyle { stroke_color: "red", fill: CANVAS_FILL_SOLID, stroke_width: 3, rough: true };
    canvas_page_apply_style(&a, &st);
    assert_eq!(a.borrow().stroke_color, "red");
    assert_eq!(a.borrow().fill_style, CANVAS_FILL_SOLID);
    assert_eq!(a.borrow().stroke_width, 3);
    assert_ne!(a.borrow().rough, 0);
    page_test_close(t);
}

fn new_blocks() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    // Where: at the pointer, below the focused block, or the view's
    // corner
    p.pointer_in.set(true);
    p.pointer_x.set(33.7);
    p.pointer_y.set(44.2);
    let (x, y) = canvas_page_new_position(p, true);
    assert_eq!(x, 33);
    assert_eq!(y, 44);
    canvas_item_select(&item(&t, 0));
    let (x, y) = canvas_page_new_position(p, false);
    assert_eq!(x, 100);
    assert_eq!(y, 100 + 60.max(frame(&t, 0).unwrap().height()) + CANVAS_NEW_OFFSET);
    // (a text box: below its frame, taller than its height)
    canvas_page_deselect(p);
    canvas_item_select(&item(&t, 2));
    page_test_run(20);
    let fh = frame(&t, 2).unwrap().height();
    assert!(fh > item(&t, 2).borrow().h);
    let (_, y) = canvas_page_new_position(p, false);
    assert_eq!(y, 300 + fh + CANVAS_NEW_OFFSET);
    canvas_page_deselect(p);
    p.pointer_in.set(false);
    let (x, y) = canvas_page_new_position(p, true);
    let (ox, oy) = p.ui().viewport.origin();
    assert_eq!(x, ox + CANVAS_NEW_OFFSET);
    assert_eq!(y, oy + CANVAS_NEW_OFFSET);
    // A text box: typed in
    let it = canvas_page_new_text_box(p, 20, 30, "typed").expect("a text box");
    assert_eq!(it.borrow().kind, CANVAS_BLOCK_TEXT);
    assert_eq!(focus(&t), it.borrow().content_widget());
    assert_eq!(it.borrow().id, 8);
    assert!(p.history.borrow().can_undo());
    // A shape in the page's style, selected
    let mut style = p.style.get();
    style.stroke_width = 4;
    p.style.set(style);
    let it = canvas_page_new_shape(p, 40, 50, 70, 80, CANVAS_SHAPE_ELLIPSE).expect("a shape");
    assert_eq!(it.borrow().shape_type, CANVAS_SHAPE_ELLIPSE);
    assert_eq!(it.borrow().stroke_width, 4);
    assert_eq!(it.borrow().w, 70);
    assert_eq!(focus(&t), frame_of(&it));
    // A table
    let it = canvas_page_new_table(p, 60, 70, 2, 4).expect("a table");
    assert_eq!(it.borrow().kind, CANVAS_BLOCK_TABLE);
    assert_eq!(focus(&t), frame_of(&it));
    let doc = page_test_doc(&t);
    let tb = block(&doc, doc.blocks.len() - 1);
    assert_eq!(tb.table_rows, 2);
    assert_eq!(tb.table_cols, 4);
    // A picture: scaled down to 640 wide; none of no size
    let src = "media/0001.png";
    let it = canvas_page_new_picture(p, src, 5, 6, 1280, 400).expect("a picture");
    assert_eq!(it.borrow().w, 640);
    assert_eq!(it.borrow().h, 200);
    assert_eq!(focus(&t), frame_of(&it));
    let it = canvas_page_new_picture(p, src, 5, 6, 1300, 333).expect("a picture");
    assert_eq!(it.borrow().w, 640);
    assert_eq!(it.borrow().h, 163); // 163.9: cut, not rounded
    let it = canvas_page_new_picture(p, src, 5, 6, 30, 20).expect("a picture");
    assert_eq!(it.borrow().w, 30);
    let n = n_items(&t);
    assert!(canvas_page_new_picture(p, src, 5, 6, 0, 20).is_none());
    assert!(canvas_page_new_picture(p, src, 5, 6, 20, -1).is_none());
    assert_eq!(n_items(&t), n);
    page_test_close(t);
}

fn cursor_name(w: &gtk4::Fixed) -> Option<String> {
    w.cursor().and_then(|c| c.name()).map(|n| n.to_string())
}

fn tool_props() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    // The tool's cursor
    canvas_page_set_tool(p, CANVAS_TOOL_RECT);
    assert_eq!(p.tool.get(), CANVAS_TOOL_RECT);
    assert_eq!(cursor_name(p.surface()).as_deref(), Some("crosshair"));
    canvas_page_set_tool(p, CANVAS_TOOL_TEXT);
    assert_eq!(cursor_name(p.surface()).as_deref(), Some("text"));
    canvas_page_set_tool(p, CANVAS_TOOL_ERASER);
    assert_eq!(cursor_name(p.surface()).as_deref(), Some("crosshair"));
    canvas_page_set_tool(p, CANVAS_TOOL_TABLE);
    assert_eq!(cursor_name(p.surface()).as_deref(), Some("crosshair"));
    canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
    assert!(p.surface().cursor().is_none());
    // The panel: shown for a shape, hidden for a text box; the format
    // bar over the text box
    let panel = p.ui().props.widget();
    let fbar = p.ui().format_bar.widget().clone();
    canvas_item_select(&item(&t, 0));
    canvas_page_update_props(p);
    page_test_run(50);
    assert!(panel.is_visible());
    // Unlock offered only when every selected block is locked
    canvas_page_select_toggle(p, Some(&item(&t, 3)));
    canvas_page_update_props(p);
    assert!(tooltip_from(&panel, "Lock (").is_some());
    assert!(tooltip_from(&panel, "Unlock (").is_none());
    canvas_page_select_toggle(p, Some(&item(&t, 0)));
    canvas_page_update_props(p);
    assert!(tooltip_from(&panel, "Unlock (").is_some());
    canvas_page_select_alone(p, Some(&item(&t, 0)));
    canvas_item_select(&item(&t, 0));
    canvas_page_update_props(p);
    canvas_item_edit(&item(&t, 2));
    canvas_page_update_props(p);
    page_test_run(50);
    assert!(fbar.is_visible());
    canvas_page_deselect(p);
    canvas_page_update_props(p);
    page_test_run(50);
    assert!(!fbar.is_visible());
    page_test_close(t);
}

fn crop() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    // Not a picture, or no note: no dialog
    canvas_page_open_crop(p, Some(&item(&t, 0)));
    canvas_page_open_crop(p, None);
    let dir = p.dir.borrow_mut().take();
    canvas_page_open_crop(p, Some(&item(&t, 6)));
    *p.dir.borrow_mut() = dir;
    page_test_run(50);
    assert_eq!(page_test_count_class(t.win, "dialog-scrim"), 0);
    // A picture: the Crop dialog; Apply sets its crop, with undo
    let pic = item(&t, 6);
    pic.borrow_mut().crop_x = 0.25;
    pic.borrow_mut().crop_w = 0.5;
    canvas_page_open_crop(p, Some(&pic));
    page_test_run(100);
    assert_eq!(page_test_count_class(t.win, "dialog-scrim"), 1);
    assert!(!p.history.borrow().can_undo());
    let apply = page_test_button(t.win, "_Apply");
    assert!(!apply.is_null());
    emit(apply, "clicked");
    page_test_run(100);
    assert_eq!(page_test_count_class(t.win, "dialog-scrim"), 0);
    assert!((pic.borrow().crop_x - 0.25).abs() <= 1e-9);
    assert!((pic.borrow().crop_w - 0.5).abs() <= 1e-9);
    assert!((pic.borrow().crop_h - 1.0).abs() <= 1e-9);
    assert!(p.history.borrow().can_undo());
    assert!(p.dirty.get());
    // The picture gone while the dialog is open: nothing
    canvas_page_save_now(p);
    canvas_page_open_crop(p, Some(&pic));
    page_test_run(100);
    canvas_page_select_alone(p, Some(&pic));
    canvas_item_select(&pic);
    canvas_page_remove_selected(p);
    assert_eq!(n_items(&t), 6);
    p.dirty.set(false);
    let apply = page_test_button(t.win, "_Apply");
    emit(apply, "clicked");
    page_test_run(100);
    assert!(!p.dirty.get());
    page_test_close(t);
}
