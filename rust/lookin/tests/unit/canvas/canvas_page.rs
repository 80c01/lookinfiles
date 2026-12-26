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
use crate::support::gui::{self, click};
use crate::support::{assert_expected_messages, expect_message, setenv, wait_for, Suite};
use gtk4::prelude::*;
use lookin::canvas::canvas_doc::BlockKind;
use lookin::canvas::canvas_doc::ShapeFill;
use lookin::canvas::canvas_doc::ShapeKind;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_geometry::StackOrder;
use lookin::canvas::canvas_page_private::*;
use std::time::Duration;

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
    gui::focus(&t.win)
}

/// The page surface as a widget
fn surface(p: &CanvasPage) -> Option<gtk4::Widget> {
    Some(p.surface().clone().upcast())
}

/// it is block i of the page
fn is_item(t: &PageTest, it: Option<CanvasItemRef>, i: usize) -> bool {
    it.is_some_and(|it| it == item(t, i))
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
    for it in items {
        for k in 0..n_items(t) {
            if item(t, k) == it {
                if !s.is_empty() {
                    s.push(' ');
                }
                s.push_str(&k.to_string());
            }
        }
    }
    s
}

fn assert_selected(t: &PageTest, want: &str) {
    let got = selected(t, t.page.selected());
    assert_eq!(got, want);
}

/// 0: a rectangle, 1: an ellipse, 2: a text box, 3: a locked rectangle,
/// 4 and 5: grouped shapes, 6: a picture
fn open_page() -> PageTest {
    let t = {
        let mut doc = CanvasDoc::new();
        doc.add_shape(100, 100, 80, 60, ShapeKind::Rect);
        doc.add_shape(300, 100, 60, 60, ShapeKind::Ellipse);
        doc.add_text(100, 300, 200, "Hello");
        doc.add_shape(500, 300, 50, 50, ShapeKind::Rect).locked = true;
        doc.add_shape(600, 100, 40, 40, ShapeKind::Diamond).group = 3;
        doc.add_shape(700, 100, 40, 40, ShapeKind::Diamond).group = 3;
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
    let p = CanvasPage::new(app);
    assert!(std::ptr::eq(p.app, app));
    assert!(p.snap_grid.get());
    assert!(!p.history.borrow().can_undo());
    assert!(p.selection.borrow().is_empty());
    assert!(p.dir.borrow().is_none());
    assert_eq!(p.tool.get(), CanvasTool::Select);
    // (freed when dropped)
}

fn selection() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    // Opened: nothing focused; the first block focused by focus_next
    assert!(p.focused_item().is_none());
    p.focus_next(None, 1);
    page_test_run(20);
    assert!(is_item(&t, p.focused_item(), 0));
    assert_eq!(p.focused_widget(), frame(&t, 0));
    assert_selected(&t, "0");
    // Deselected: the page focused, nothing current
    p.deselect();
    assert_eq!(focus(&t), surface(p));
    assert!(p.focused_item().is_none());
    assert!(p.current_item().is_none());
    assert_selected(&t, "");
    // focus_next: from nothing, the first or the last; wraps
    p.focus_next(None, 1);
    assert_eq!(focus(&t), frame(&t, 0));
    p.focus_next(None, -1);
    assert_eq!(focus(&t), frame(&t, 6));
    p.focus_next(Some(&item(&t, 6)), 1);
    assert_eq!(focus(&t), frame(&t, 0));
    p.focus_next(Some(&item(&t, 0)), -1);
    assert_eq!(focus(&t), frame(&t, 6));
    p.focus_next(Some(&item(&t, 2)), 1);
    assert_eq!(focus(&t), frame(&t, 3));
    // The last focus restored after the focus left the page
    p.ui().zoom_button.grab_focus();
    page_test_run(20);
    assert!(p.focused_item().is_none());
    assert!(is_item(&t, p.current_item(), 3));
    assert!(p.is_selected(Some(&item(&t, 3))));
    p.restore_focus();
    assert_eq!(focus(&t), frame(&t, 3));
    // Toggle: added with the current block; a group comes whole
    item(&t, 0).select();
    p.select_toggle(Some(&item(&t, 1)));
    assert_selected(&t, "0 1");
    assert_eq!(focus(&t), frame(&t, 1));
    p.select_toggle(Some(&item(&t, 4)));
    assert_selected(&t, "0 1 4 5");
    assert!(p.is_selected(Some(&item(&t, 5))));
    assert!(!p.is_selected(Some(&item(&t, 2))));
    assert!(!p.is_selected(None));
    // Taken out: the group goes whole; the focused one out: the last
    // one focused
    p.select_toggle(Some(&item(&t, 5)));
    assert_selected(&t, "0 1");
    assert_eq!(focus(&t), frame(&t, 1));
    p.select_toggle(Some(&item(&t, 1)));
    assert_selected(&t, "0");
    assert_eq!(focus(&t), frame(&t, 0));
    p.select_toggle(Some(&item(&t, 0)));
    assert_selected(&t, "");
    assert_eq!(focus(&t), surface(p));
    p.select_toggle(None);
    // Alone: a block of a group brings its group
    p.select_alone(Some(&item(&t, 5)));
    item(&t, 5).select();
    assert_selected(&t, "4 5");
    p.select_alone(Some(&item(&t, 1)));
    item(&t, 1).select();
    assert_selected(&t, "1");
    p.select_alone(None);
    // All: not the locked one, the top block focused
    p.select_all();
    assert_selected(&t, "0 1 2 4 5 6");
    assert_eq!(focus(&t), frame(&t, 6));
    assert_eq!(selected(&t, p.selected_unlocked()), "0 1 2 4 5 6");
    // A box: the blocks wholly in it, not locked ones; extend keeps
    p.deselect();
    p.select_box(90, 90, 300, 100, false);
    assert_selected(&t, "0 1");
    assert_eq!(focus(&t), frame(&t, 1));
    // (one only partly in it: left out)
    p.select_box(90, 90, 250, 100, false);
    assert_selected(&t, "0");
    // (an empty box clears the set; the focused block stays current)
    p.select_box(480, 280, 100, 100, false);
    assert_selected(&t, "0");
    assert_eq!(p.selection.borrow().len(), 0);
    item(&t, 2).select();
    p.select_box(590, 90, 60, 60, true);
    assert_selected(&t, "2 4 5");
    // focus_changed: a block outside the selection, alone (with its
    // group)
    p.focus_changed(frame(&t, 1).as_ref());
    assert_eq!(p.selection.borrow().len(), 0);
    p.focus_changed(frame(&t, 4).as_ref());
    assert_eq!(p.selection.borrow().len(), 2);
    p.focus_changed(None);
    p.focus_changed(Some(p.ui().zoom_button.upcast_ref()));
    assert_eq!(p.selection.borrow().len(), 2);
    p.selection_clear();
    assert_eq!(p.selection.borrow().len(), 0);
    assert!(!frame(&t, 4).unwrap().has_css_class("canvas-selected"));
    // The box of a block: its frame at least
    let b = item(&t, 2).rect();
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
    p.select_alone(Some(&item(&t, 0)));
    item(&t, 0).select();
    assert!(!p.can_group());
    assert!(!p.can_ungroup());
    p.select_toggle(Some(&item(&t, 1)));
    assert!(p.can_group());
    p.group_selected();
    assert_eq!(item(&t, 0).borrow().group, 4);
    assert_eq!(item(&t, 1).borrow().group, 4);
    assert!(!p.can_group());
    assert!(p.can_ungroup());
    assert!(p.history.borrow().can_undo());
    // Ungrouped: both stay selected
    p.ungroup_selected();
    assert_eq!(item(&t, 0).borrow().group, 0);
    assert_selected(&t, "0 1");
    p.ungroup_selected(); // nothing to ungroup
                          // Locked: toggled for all; one unlocked among them locks all
    p.select_toggle(Some(&item(&t, 3)));
    assert_selected(&t, "0 1 3");
    p.toggle_lock();
    assert!(item(&t, 0).borrow().locked);
    assert!(item(&t, 1).borrow().locked);
    assert!(item(&t, 3).borrow().locked);
    p.toggle_lock();
    assert!(!item(&t, 0).borrow().locked);
    assert!(!item(&t, 3).borrow().locked);
    p.toggle_lock();
    // Movable: not locked, not in a group holding a locked block
    item(&t, 0).set_locked(false);
    item(&t, 1).set_locked(false);
    item(&t, 4).borrow_mut().group = 3;
    item(&t, 4).set_locked(true);
    p.select_all();
    p.select_toggle(Some(&item(&t, 3)));
    p.select_toggle(Some(&item(&t, 4)));
    assert_eq!(selected(&t, p.selected_movable()), "0 1 2 6");
    // A removed block leaves a group of one: no group any more
    item(&t, 4).set_locked(false);
    item(&t, 4).remove();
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
    p.select_alone(Some(&item(&t, 0)));
    item(&t, 0).select();
    p.move_selected(10, -5);
    assert_eq!(item(&t, 0).borrow().x, 110);
    assert_eq!(item(&t, 0).borrow().y, 95);
    assert!(p.dirty.get());
    assert!(p.save_source.borrow().is_some());
    assert!(wait_for(Duration::from_secs(10), || !p.dirty.get()));
    let saved = CanvasDoc::load(&t.dir).unwrap();
    assert_eq!(block(&saved, 0).x, 110);
    // Moved at the page edge: kept together
    p.select_toggle(Some(&item(&t, 1)));
    p.move_selected(-200, 0);
    assert_eq!(item(&t, 0).borrow().x, 0);
    assert_eq!(item(&t, 1).borrow().x, 190);
    // Undo, redo
    p.undo(false);
    assert_eq!(item(&t, 0).borrow().x, 110);
    assert_eq!(focus(&t), surface(p));
    p.undo(true);
    assert_eq!(item(&t, 0).borrow().x, 0);
    p.undo(true); // nothing to redo
    assert_eq!(item(&t, 0).borrow().x, 0);
    // Not while a drag is under way
    p.drag.borrow_mut().band = Some(gtk4::Label::new(None).upcast());
    p.undo(false);
    assert_eq!(item(&t, 0).borrow().x, 0);
    p.drag.borrow_mut().band = None;
    // save_now: written at once
    assert!(p.try_save().is_ok());
    assert!(!p.dirty.get());
    assert!(p.save_source.borrow().is_none());
    // It cannot be saved: the pictures of the note on the disk stay
    let (page, kept) = (t.dir.join("page.xml"), t.dir.join("page.kept"));
    let unused = t.dir.join("media/0099.png");
    std::fs::create_dir_all(t.dir.join("media")).unwrap();
    std::fs::write(&unused, "x").unwrap();
    std::fs::rename(&page, &kept).unwrap();
    std::fs::create_dir(&page).unwrap();
    p.dirty.set(true);
    assert!(p.try_save().is_err());
    p.prune_media();
    assert!(p.dirty.get());
    assert!(unused.exists());
    std::fs::remove_dir(&page).unwrap();
    std::fs::rename(&kept, &page).unwrap();
    assert!(p.try_save().is_ok());
    p.prune_media();
    assert!(!unused.exists());
    // remember: a state pushed; state: the page as XML
    p.remember();
    let state = p.state();
    assert!(state.starts_with("<?xml"));
    assert!(state.contains("Hello"));
    // The extent: the blocks with a margin
    p.update_extent();
    let (w, h) = p.surface().size_request();
    assert_eq!(w, 740 + 400);
    assert!(h >= 540 + 400);
    // Loaded again: the history dropped, Select
    p.set_tool(CanvasTool::Rect);
    let gen = p.generation.get();
    p.load(&t.dir, Some("Again"));
    assert_eq!(p.generation.get(), gen + 1);
    assert!(!p.history.borrow().can_undo());
    assert_eq!(p.tool.get(), CanvasTool::Select);
    assert_eq!(p.ui().title.text(), "Again");
    assert_eq!(n_items(&t), 7);
    // A missing note: an empty page, a warning
    let missing = t.base.join("missing");
    expect_message(None, glib::ffi::G_LOG_LEVEL_WARNING, "canvas: cannot read*");
    p.load(&missing, None);
    assert_expected_messages();
    assert_eq!(n_items(&t), 0);
    assert_eq!(p.ui().title.text(), "");
    p.load(&t.dir, Some("Note"));
    // Media no block uses: pruned
    let stray = t.dir.join("media").join("0099.png");
    page_test_png(&stray, 2, 2, 0);
    p.prune_media();
    assert!(!stray.exists());
    assert!(t.dir.join("media").join("0001.png").exists());
    // No note: nothing remembered or scheduled
    let dir = p.dir.borrow_mut().take();
    p.remember();
    p.schedule_save();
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
    p.select_alone(Some(&item(&t, 2)));
    item(&t, 2).select();
    p.select_toggle(Some(&item(&t, 0)));
    let doc = p.selected_doc();
    assert_eq!(doc.blocks.len(), 2);
    assert_eq!(block(&doc, 0).kind, BlockKind::Shape);
    assert_eq!(block(&doc, 1).kind, BlockKind::Text);
    // Copies: new ids, offset, kept on the page, selected
    let top = item(&t, 6).borrow().id;
    assert_eq!(p.add_copies(&doc, -150, 10, Some(&t.dir)), 2);
    assert_eq!(n_items(&t), 9);
    assert_eq!(item(&t, 7).borrow().x, 0);
    assert_eq!(item(&t, 7).borrow().y, 110);
    assert_eq!(item(&t, 7).borrow().id, top + 1);
    assert_eq!(item(&t, 8).borrow().id, top + 2);
    assert_selected(&t, "7 8");
    assert_eq!(p.add_copies(&CanvasDoc::new(), 0, 0, None), 0);
    // From another note: its picture copied over; a line bound to a
    // block copied with it stays bound, else lets go; a group a new
    // number
    let other = t.base.join("other");
    page_test_png(&other.join("media").join("0001.png"), 4, 4, 0x00ff00ff);
    let mut doc = CanvasDoc::new();
    let img = doc.add_image(10, 10, 30, 30, "media/0001.png");
    img.id = 50;
    img.group = 3;
    let sh = doc.add_shape(60, 10, 30, 30, ShapeKind::Rect);
    sh.id = 51;
    sh.group = 3;
    let line = doc.add_shape(10, 60, 100, 100, ShapeKind::Arrow);
    line.id = 52;
    line.start_id = 50;
    line.end_id = 77;
    let pts = [CanvasPoint { x: 10.0, y: 10.0 }, CanvasPoint { x: 90.0, y: 90.0 }];
    line.points.extend_from_slice(&pts[..2]);
    doc.add_image(10, 10, 30, 30, "media/0404.png"); // missing: skipped
    expect_message(None, glib::ffi::G_LOG_LEVEL_WARNING, "canvas: cannot copy the picture*");
    assert_eq!(p.add_copies(&doc, 0, 0, Some(&other)), 3);
    assert_expected_messages();
    let ci = item(&t, 9);
    assert_ne!(ci.borrow().src, "media/0001.png");
    assert!(t.dir.join(&ci.borrow().src).is_file());
    assert_eq!(ci.borrow().group, 4);
    assert_eq!(item(&t, 10).borrow().group, 4);
    assert_eq!(item(&t, 11).borrow().start_id, ci.borrow().id);
    assert_eq!(item(&t, 11).borrow().end_id, 0);
    // Removed: not the locked ones
    p.select_all();
    p.select_toggle(Some(&item(&t, 3)));
    p.remove_selected();
    assert_eq!(n_items(&t), 1);
    assert!(item(&t, 0).borrow().locked);
    assert_eq!(focus(&t), surface(p));
    p.undo(false);
    assert_eq!(n_items(&t), 12);
    // Two groups copied: a new number each
    let mut doc = CanvasDoc::new();
    for i in 0..4 {
        doc.add_shape(10 + 50 * i, 10, 30, 30, ShapeKind::Rect).group = 1 + i / 2;
    }
    assert_eq!(p.add_copies(&doc, 0, 0, None), 4);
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
    let is = |i: usize, it: &CanvasItemRef| item(&t, i) == *it;
    // One step up, then to the front, back down, to the back
    p.select_alone(Some(&a));
    a.select();
    p.reorder_selected(StackOrder::Up);
    assert!(is(1, &a));
    p.reorder_selected(StackOrder::ToFront);
    assert!(is(6, &a));
    p.reorder_selected(StackOrder::Down);
    assert!(is(5, &a));
    p.reorder_selected(StackOrder::ToBack);
    assert!(is(0, &a));
    // Two together keep their order; a step does not pass a selected one
    p.select_toggle(Some(&b));
    p.reorder_selected(StackOrder::ToFront);
    assert!(is(5, &a));
    assert!(is(6, &b));
    p.reorder_selected(StackOrder::Up);
    assert!(is(5, &a));
    p.reorder_selected(StackOrder::ToBack);
    assert!(is(0, &a));
    assert!(is(1, &b));
    // A style
    let st = CanvasShapeStyle { stroke_color: "red", fill: ShapeFill::Solid, stroke_width: 3, rough: true };
    a.apply_style(&st);
    assert_eq!(a.borrow().stroke_color, "red");
    assert_eq!(a.borrow().fill_style, ShapeFill::Solid);
    assert_eq!(a.borrow().stroke_width, 3);
    assert!(a.borrow().rough);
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
    let (x, y) = p.new_position(true);
    assert_eq!(x, 33);
    assert_eq!(y, 44);
    item(&t, 0).select();
    let (x, y) = p.new_position(false);
    assert_eq!(x, 100);
    assert_eq!(y, 100 + 60.max(frame(&t, 0).unwrap().height()) + CANVAS_NEW_OFFSET);
    // (a text box: below its frame, taller than its height)
    p.deselect();
    item(&t, 2).select();
    page_test_run(20);
    let fh = frame(&t, 2).unwrap().height();
    assert!(fh > item(&t, 2).borrow().h);
    let (_, y) = p.new_position(false);
    assert_eq!(y, 300 + fh + CANVAS_NEW_OFFSET);
    p.deselect();
    p.pointer_in.set(false);
    let (x, y) = p.new_position(true);
    let (ox, oy) = p.ui().viewport.origin();
    assert_eq!(x, ox + CANVAS_NEW_OFFSET);
    assert_eq!(y, oy + CANVAS_NEW_OFFSET);
    // A text box: typed in
    let it = p.new_text_box(20, 30, "typed").expect("a text box");
    assert_eq!(it.borrow().kind, BlockKind::Text);
    assert_eq!(focus(&t), it.borrow().content_widget());
    assert_eq!(it.borrow().id, 8);
    assert!(p.history.borrow().can_undo());
    // A shape in the page's style, selected
    let mut style = p.style.get();
    style.stroke_width = 4;
    p.style.set(style);
    let it = p.new_shape(40, 50, 70, 80, ShapeKind::Ellipse).expect("a shape");
    assert_eq!(it.borrow().shape_type, ShapeKind::Ellipse);
    assert_eq!(it.borrow().stroke_width, 4);
    assert_eq!(it.borrow().w, 70);
    assert_eq!(focus(&t), frame_of(&it));
    // A table
    let it = p.new_table(60, 70, 2, 4).expect("a table");
    assert_eq!(it.borrow().kind, BlockKind::Table);
    assert_eq!(focus(&t), frame_of(&it));
    let doc = page_test_doc(&t);
    let tb = block(&doc, doc.blocks.len() - 1);
    assert_eq!(tb.table_rows, 2);
    assert_eq!(tb.table_cols, 4);
    // A picture: scaled down to 640 wide; none of no size
    let src = "media/0001.png";
    let it = p.new_picture(src, 5, 6, 1280, 400).expect("a picture");
    assert_eq!(it.borrow().w, 640);
    assert_eq!(it.borrow().h, 200);
    assert_eq!(focus(&t), frame_of(&it));
    let it = p.new_picture(src, 5, 6, 1300, 333).expect("a picture");
    assert_eq!(it.borrow().w, 640);
    assert_eq!(it.borrow().h, 163); // 163.9: cut, not rounded
    let it = p.new_picture(src, 5, 6, 30, 20).expect("a picture");
    assert_eq!(it.borrow().w, 30);
    let n = n_items(&t);
    assert!(p.new_picture(src, 5, 6, 0, 20).is_none());
    assert!(p.new_picture(src, 5, 6, 20, -1).is_none());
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
    p.set_tool(CanvasTool::Rect);
    assert_eq!(p.tool.get(), CanvasTool::Rect);
    assert_eq!(cursor_name(p.surface()).as_deref(), Some("crosshair"));
    p.set_tool(CanvasTool::Text);
    assert_eq!(cursor_name(p.surface()).as_deref(), Some("text"));
    p.set_tool(CanvasTool::Eraser);
    assert_eq!(cursor_name(p.surface()).as_deref(), Some("crosshair"));
    p.set_tool(CanvasTool::Table);
    assert_eq!(cursor_name(p.surface()).as_deref(), Some("crosshair"));
    p.set_tool(CanvasTool::Select);
    assert!(p.surface().cursor().is_none());
    // The panel: shown for a shape, hidden for a text box; the format
    // bar over the text box
    let panel = p.ui().props.widget();
    let fbar = p.ui().format_bar.widget().clone();
    item(&t, 0).select();
    p.update_props();
    page_test_run(50);
    assert!(panel.is_visible());
    // Unlock offered only when every selected block is locked
    p.select_toggle(Some(&item(&t, 3)));
    p.update_props();
    assert!(tooltip_from(&panel, "Lock (").is_some());
    assert!(tooltip_from(&panel, "Unlock (").is_none());
    p.select_toggle(Some(&item(&t, 0)));
    p.update_props();
    assert!(tooltip_from(&panel, "Unlock (").is_some());
    p.select_alone(Some(&item(&t, 0)));
    item(&t, 0).select();
    p.update_props();
    item(&t, 2).edit();
    p.update_props();
    page_test_run(50);
    assert!(fbar.is_visible());
    p.deselect();
    p.update_props();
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
    p.open_crop(Some(&item(&t, 0)));
    p.open_crop(None);
    let dir = p.dir.borrow_mut().take();
    p.open_crop(Some(&item(&t, 6)));
    *p.dir.borrow_mut() = dir;
    page_test_run(50);
    assert_eq!(page_test_count_class(&t.win, "dialog-scrim"), 0);
    // A picture: the Crop dialog; Apply sets its crop, with undo
    let pic = item(&t, 6);
    pic.borrow_mut().crop_x = 0.25;
    pic.borrow_mut().crop_w = 0.5;
    p.open_crop(Some(&pic));
    page_test_run(100);
    assert_eq!(page_test_count_class(&t.win, "dialog-scrim"), 1);
    assert!(!p.history.borrow().can_undo());
    let apply = page_test_button(&t.win, "_Apply").expect("Apply");
    click(&apply);
    page_test_run(100);
    assert_eq!(page_test_count_class(&t.win, "dialog-scrim"), 0);
    assert!((pic.borrow().crop_x - 0.25).abs() <= 1e-9);
    assert!((pic.borrow().crop_w - 0.5).abs() <= 1e-9);
    assert!((pic.borrow().crop_h - 1.0).abs() <= 1e-9);
    assert!(p.history.borrow().can_undo());
    assert!(p.dirty.get());
    // The picture gone while the dialog is open: nothing
    p.save_now();
    p.open_crop(Some(&pic));
    page_test_run(100);
    p.select_alone(Some(&pic));
    pic.select();
    p.remove_selected();
    assert_eq!(n_items(&t), 6);
    p.dirty.set(false);
    let apply = page_test_button(&t.win, "_Apply").expect("Apply");
    click(&apply);
    page_test_run(100);
    assert!(!p.dirty.get());
    page_test_close(t);
}
