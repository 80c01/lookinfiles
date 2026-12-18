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
use crate::support::widget_tree::{emit, has_class};
use crate::support::{borrowed, cstr, owned, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_format_bar::canvas_format_bar_get_widget;
use lookin::canvas::canvas_history::canvas_history_can_undo;
use lookin::canvas::canvas_item::{canvas_item_edit, canvas_item_select, canvas_item_set_locked};
use lookin::canvas::canvas_page::*;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_props::canvas_props_get_widget;
use lookin::canvas::canvas_viewport::canvas_viewport_origin;
use lookin::glib::{ptr_array_items, GPtrArray};
use std::ffi::c_char;
use std::ptr::{null, null_mut};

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

/// The tooltip of the first widget under w that has one starting with
/// start, or None
fn tooltip_from(w: *mut GtkWidget, start: &str) -> Option<String> {
    // SAFETY: a live widget tree
    unsafe {
        if let Some(tip) = borrowed(g::gtk_widget_get_tooltip_text(w)) {
            if tip.starts_with(start) {
                return Some(tip.to_string());
            }
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            if let Some(f) = tooltip_from(c, start) {
                return Some(f);
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    None
}

/// The indexes of the selected blocks, "0 2" (the array unreffed)
fn selected(t: &PageTest, items: *mut GPtrArray) -> String {
    let mut s = String::new();
    // SAFETY: an array handed over, of items of the page
    unsafe {
        for &it in ptr_array_items::<CanvasItem>(items) {
            for k in 0..n_items(t) {
                if item(t, k) == it {
                    if !s.is_empty() {
                        s.push(' ');
                    }
                    s.push_str(&k.to_string());
                }
            }
        }
        glib::ffi::g_ptr_array_unref(items.cast());
    }
    s
}

fn assert_selected(t: &PageTest, want: &str) {
    // SAFETY: the test's page
    let got = selected(t, unsafe { canvas_page_selected(t.page) });
    assert_eq!(got, want);
}

/// 0: a rectangle, 1: an ellipse, 2: a text box, 3: a locked rectangle,
/// 4 and 5: grouped shapes, 6: a picture
fn open_page() -> PageTest {
    // SAFETY: a new document and its blocks
    let t = unsafe {
        let doc = canvas_doc_new();
        canvas_doc_add_shape(doc, 100, 100, 80, 60, CANVAS_SHAPE_RECT);
        canvas_doc_add_shape(doc, 300, 100, 60, 60, CANVAS_SHAPE_ELLIPSE);
        canvas_doc_add_text(doc, 100, 300, 200, c"Hello".as_ptr());
        let locked = canvas_doc_add_shape(doc, 500, 300, 50, 50, CANVAS_SHAPE_RECT);
        (*locked).locked = 1;
        (*canvas_doc_add_shape(doc, 600, 100, 40, 40, CANVAS_SHAPE_DIAMOND)).group = 3;
        (*canvas_doc_add_shape(doc, 700, 100, 40, 40, CANVAS_SHAPE_DIAMOND)).group = 3;
        canvas_doc_add_image(doc, 50, 500, 60, 40, c"media/0001.png".as_ptr());
        page_test_open(doc)
    };
    page_test_png(&t.dir.join("media").join("0001.png"), 6, 4, 0xff0000ff);
    t
}

fn block<'a>(doc: *mut CanvasDoc, i: usize) -> &'a CanvasBlock {
    // SAFETY: the document's blocks, alive until it is freed
    unsafe { &*ptr_array_items::<CanvasBlock>((*doc).blocks)[i] }
}

fn new_free() {
    if no_display() {
        return;
    }
    let app = app_new();
    // SAFETY: an AppData of zeros (C's `AppData app = {0}`), freed after
    // the page
    unsafe {
        let p = canvas_page_new(app);
        assert_eq!((*p).app, app);
        assert_ne!((*p).snap_grid, 0);
        assert!(!(*p).history.is_null());
        assert!(!(*p).selection.is_null());
        assert_eq!((*(*p).selection).len, 0);
        assert!((*p).dir.is_null());
        assert_eq!((*p).tool, CANVAS_TOOL_SELECT);
        canvas_page_free(p);
        glib::ffi::g_free(app.cast());
    }
}

fn selection() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    // SAFETY: the test's page and its items
    unsafe {
        // Opened: nothing focused; the first block focused by focus_next
        assert!(canvas_page_focused_item(p).is_null());
        canvas_page_focus_next(p, null_mut(), 1);
        page_test_run(20);
        assert_eq!(canvas_page_focused_item(p), item(&t, 0));
        assert_eq!(canvas_page_focused_widget(p), (*item(&t, 0)).frame);
        assert_selected(&t, "0");
        // Deselected: the page focused, nothing current
        canvas_page_deselect(p);
        assert_eq!(focus(&t), (*p).surface);
        assert!(canvas_page_focused_item(p).is_null());
        assert!(canvas_page_current_item(p).is_null());
        assert_selected(&t, "");
        // focus_next: from nothing, the first or the last; wraps
        canvas_page_focus_next(p, null_mut(), 1);
        assert_eq!(focus(&t), (*item(&t, 0)).frame);
        canvas_page_focus_next(p, null_mut(), -1);
        assert_eq!(focus(&t), (*item(&t, 6)).frame);
        canvas_page_focus_next(p, item(&t, 6), 1);
        assert_eq!(focus(&t), (*item(&t, 0)).frame);
        canvas_page_focus_next(p, item(&t, 0), -1);
        assert_eq!(focus(&t), (*item(&t, 6)).frame);
        canvas_page_focus_next(p, item(&t, 2), 1);
        assert_eq!(focus(&t), (*item(&t, 3)).frame);
        // The last focus restored after the focus left the page
        g::gtk_widget_grab_focus((*p).zoom_button);
        page_test_run(20);
        assert!(canvas_page_focused_item(p).is_null());
        assert_eq!(canvas_page_current_item(p), item(&t, 3));
        assert_ne!(canvas_page_is_selected(p, item(&t, 3)), 0);
        canvas_page_restore_focus(p);
        assert_eq!(focus(&t), (*item(&t, 3)).frame);
        // Toggle: added with the current block; a group comes whole
        canvas_item_select(item(&t, 0));
        canvas_page_select_toggle(p, item(&t, 1));
        assert_selected(&t, "0 1");
        assert_eq!(focus(&t), (*item(&t, 1)).frame);
        canvas_page_select_toggle(p, item(&t, 4));
        assert_selected(&t, "0 1 4 5");
        assert_ne!(canvas_page_is_selected(p, item(&t, 5)), 0);
        assert_eq!(canvas_page_is_selected(p, item(&t, 2)), 0);
        assert_eq!(canvas_page_is_selected(p, null_mut()), 0);
        // Taken out: the group goes whole; the focused one out: the last
        // one focused
        canvas_page_select_toggle(p, item(&t, 5));
        assert_selected(&t, "0 1");
        assert_eq!(focus(&t), (*item(&t, 1)).frame);
        canvas_page_select_toggle(p, item(&t, 1));
        assert_selected(&t, "0");
        assert_eq!(focus(&t), (*item(&t, 0)).frame);
        canvas_page_select_toggle(p, item(&t, 0));
        assert_selected(&t, "");
        assert_eq!(focus(&t), (*p).surface);
        canvas_page_select_toggle(p, null_mut());
        // Alone: a block of a group brings its group
        canvas_page_select_alone(p, item(&t, 5));
        canvas_item_select(item(&t, 5));
        assert_selected(&t, "4 5");
        canvas_page_select_alone(p, item(&t, 1));
        canvas_item_select(item(&t, 1));
        assert_selected(&t, "1");
        canvas_page_select_alone(p, null_mut());
        // All: not the locked one, the top block focused
        canvas_page_select_all(p);
        assert_selected(&t, "0 1 2 4 5 6");
        assert_eq!(focus(&t), (*item(&t, 6)).frame);
        assert_eq!(selected(&t, canvas_page_selected_unlocked(p)), "0 1 2 4 5 6");
        // A box: the blocks wholly in it, not locked ones; extend keeps
        canvas_page_deselect(p);
        canvas_page_select_box(p, 90, 90, 300, 100, 0);
        assert_selected(&t, "0 1");
        assert_eq!(focus(&t), (*item(&t, 1)).frame);
        // (one only partly in it: left out)
        canvas_page_select_box(p, 90, 90, 250, 100, 0);
        assert_selected(&t, "0");
        // (an empty box clears the set; the focused block stays current)
        canvas_page_select_box(p, 480, 280, 100, 100, 0);
        assert_selected(&t, "0");
        assert_eq!((*(*p).selection).len, 0);
        canvas_item_select(item(&t, 2));
        canvas_page_select_box(p, 590, 90, 60, 60, 1);
        assert_selected(&t, "2 4 5");
        // focus_changed: a block outside the selection, alone (with its
        // group)
        canvas_page_focus_changed(p, (*item(&t, 1)).frame);
        assert_eq!((*(*p).selection).len, 0);
        canvas_page_focus_changed(p, (*item(&t, 4)).frame);
        assert_eq!((*(*p).selection).len, 2);
        canvas_page_focus_changed(p, null_mut());
        canvas_page_focus_changed(p, (*p).zoom_button);
        assert_eq!((*(*p).selection).len, 2);
        canvas_page_selection_clear(p);
        assert_eq!((*(*p).selection).len, 0);
        assert!(!has_class((*item(&t, 4)).frame, "canvas-selected"));
        // The box of a block: its frame at least
        let (mut bx, mut by, mut bw, mut bh) = (0, 0, 0, 0);
        canvas_page_item_box(item(&t, 2), &mut bx, &mut by, &mut bw, &mut bh);
        assert_eq!(bx, 100);
        assert_eq!(by, 300);
        assert!(bw >= 200);
        assert!(bh >= g::gtk_widget_get_height((*item(&t, 2)).frame));
    }
    page_test_close(t);
}

fn groups_locks() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    // SAFETY: the test's page and its items
    unsafe {
        // One block: no group; two: a group, a new number
        canvas_page_select_alone(p, item(&t, 0));
        canvas_item_select(item(&t, 0));
        assert_eq!(canvas_page_can_group(p), 0);
        assert_eq!(canvas_page_can_ungroup(p), 0);
        canvas_page_select_toggle(p, item(&t, 1));
        assert_ne!(canvas_page_can_group(p), 0);
        canvas_page_group_selected(p);
        assert_eq!((*item(&t, 0)).group, 4);
        assert_eq!((*item(&t, 1)).group, 4);
        assert_eq!(canvas_page_can_group(p), 0);
        assert_ne!(canvas_page_can_ungroup(p), 0);
        assert_ne!(canvas_history_can_undo((*p).history), 0);
        // Ungrouped: both stay selected
        canvas_page_ungroup_selected(p);
        assert_eq!((*item(&t, 0)).group, 0);
        assert_selected(&t, "0 1");
        canvas_page_ungroup_selected(p); // nothing to ungroup
        // Locked: toggled for all; one unlocked among them locks all
        canvas_page_select_toggle(p, item(&t, 3));
        assert_selected(&t, "0 1 3");
        canvas_page_toggle_lock(p);
        assert_ne!((*item(&t, 0)).locked, 0);
        assert_ne!((*item(&t, 1)).locked, 0);
        assert_ne!((*item(&t, 3)).locked, 0);
        canvas_page_toggle_lock(p);
        assert_eq!((*item(&t, 0)).locked, 0);
        assert_eq!((*item(&t, 3)).locked, 0);
        canvas_page_toggle_lock(p);
        // Movable: not locked, not in a group holding a locked block
        canvas_item_set_locked(item(&t, 0), 0);
        canvas_item_set_locked(item(&t, 1), 0);
        (*item(&t, 4)).group = 3;
        canvas_item_set_locked(item(&t, 4), 1);
        canvas_page_select_all(p);
        canvas_page_select_toggle(p, item(&t, 3));
        canvas_page_select_toggle(p, item(&t, 4));
        assert_eq!(selected(&t, canvas_page_selected_movable(p)), "0 1 2 6");
        // A removed block leaves a group of one: no group any more
        canvas_item_set_locked(item(&t, 4), 0);
        canvas_page_remove_item(item(&t, 4));
        assert_eq!((*item(&t, 4)).group, 0);
    }
    page_test_close(t);
}

fn label_text(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a live label
    unsafe { borrowed(g::gtk_label_get_text(w.cast())) }
}

fn changes() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    let dir_c = cstr(t.dir.to_str().unwrap());
    // SAFETY: the test's page and its items
    unsafe {
        assert_eq!((*p).dirty, 0);
        assert_eq!(canvas_history_can_undo((*p).history), 0);
        // A change: undoable, saved shortly after
        canvas_page_select_alone(p, item(&t, 0));
        canvas_item_select(item(&t, 0));
        canvas_page_move_selected(p, 10, -5);
        assert_eq!((*item(&t, 0)).x, 110);
        assert_eq!((*item(&t, 0)).y, 95);
        assert_ne!((*p).dirty, 0);
        assert_ne!((*p).save_source, 0);
        page_test_run(1000);
        assert_eq!((*p).dirty, 0);
        let saved = canvas_doc_load(dir_c.as_ptr(), null_mut());
        assert_eq!(block(saved, 0).x, 110);
        canvas_doc_free(saved);
        // Moved at the page edge: kept together
        canvas_page_select_toggle(p, item(&t, 1));
        canvas_page_move_selected(p, -200, 0);
        assert_eq!((*item(&t, 0)).x, 0);
        assert_eq!((*item(&t, 1)).x, 190);
        // Undo, redo
        canvas_page_undo(p, 0);
        assert_eq!((*item(&t, 0)).x, 110);
        assert_eq!(focus(&t), (*p).surface);
        canvas_page_undo(p, 1);
        assert_eq!((*item(&t, 0)).x, 0);
        canvas_page_undo(p, 1); // nothing to redo
        assert_eq!((*item(&t, 0)).x, 0);
        // Not while a drag is under way
        (*p).band = g::gtk_label_new(null());
        canvas_page_undo(p, 0);
        assert_eq!((*item(&t, 0)).x, 0);
        glib::gobject_ffi::g_object_ref_sink((*p).band.cast());
        glib::gobject_ffi::g_object_unref((*p).band.cast());
        (*p).band = null_mut();
        // save_now: written at once
        assert_ne!(canvas_page_save_now(p), 0);
        assert_eq!((*p).dirty, 0);
        assert_eq!((*p).save_source, 0);
        // remember: a state pushed; state: the page as XML
        canvas_page_remember(p);
        let state = owned(canvas_page_state(p)).unwrap();
        assert!(state.starts_with("<?xml"));
        assert!(state.contains("Hello"));
        // The extent: the blocks with a margin
        canvas_page_update_extent(p);
        let (mut w, mut h) = (0, 0);
        g::gtk_widget_get_size_request((*p).surface, &mut w, &mut h);
        assert_eq!(w, 740 + 400);
        assert!(h >= 540 + 400);
        // Loaded again: the history dropped, Select
        canvas_page_set_tool(p, CANVAS_TOOL_RECT);
        let gen = (*p).generation;
        canvas_page_load(p, dir_c.as_ptr(), c"Again".as_ptr());
        assert_eq!((*p).generation, gen + 1);
        assert_eq!(canvas_history_can_undo((*p).history), 0);
        assert_eq!((*p).tool, CANVAS_TOOL_SELECT);
        assert_eq!(label_text((*p).title), Some("Again"));
        assert_eq!(n_items(&t), 7);
        // A missing note: an empty page, a warning
        let missing = cstr(t.base.join("missing").to_str().unwrap());
        glib::ffi::g_test_expect_message(null(), glib::ffi::G_LOG_LEVEL_WARNING, c"canvas: cannot read*".as_ptr());
        canvas_page_load(p, missing.as_ptr(), null());
        glib::ffi::g_test_assert_expected_messages_internal(null(), c"canvas_page.rs".as_ptr(), line!() as i32, null());
        assert_eq!(n_items(&t), 0);
        assert_eq!(label_text((*p).title), Some(""));
        canvas_page_load(p, dir_c.as_ptr(), c"Note".as_ptr());
        // Media no block uses: pruned
        let stray = t.dir.join("media").join("0099.png");
        page_test_png(&stray, 2, 2, 0);
        canvas_page_prune_media(p);
        assert!(!stray.exists());
        assert!(t.dir.join("media").join("0001.png").exists());
        // No note: nothing remembered or scheduled
        let dir = (*p).dir;
        (*p).dir = null_mut();
        canvas_page_remember(p);
        canvas_page_schedule_save(p);
        assert_eq!(canvas_history_can_undo((*p).history), 0);
        assert_eq!((*p).dirty, 0);
        (*p).dir = dir;
    }
    page_test_close(t);
}

fn blocks() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    let dir_c = cstr(t.dir.to_str().unwrap());
    // SAFETY: the test's page and its items; documents made and freed here
    unsafe {
        // The selected blocks as a document, in page order
        canvas_page_select_alone(p, item(&t, 2));
        canvas_item_select(item(&t, 2));
        canvas_page_select_toggle(p, item(&t, 0));
        let doc = canvas_page_selected_doc(p);
        assert_eq!((*(*doc).blocks).len, 2);
        assert_eq!(block(doc, 0).kind, CANVAS_BLOCK_SHAPE);
        assert_eq!(block(doc, 1).kind, CANVAS_BLOCK_TEXT);
        // Copies: new ids, offset, kept on the page, selected
        let top = (*item(&t, 6)).id;
        assert_eq!(canvas_page_add_copies(p, doc, -150, 10, dir_c.as_ptr()), 2);
        canvas_doc_free(doc);
        assert_eq!(n_items(&t), 9);
        assert_eq!((*item(&t, 7)).x, 0);
        assert_eq!((*item(&t, 7)).y, 110);
        assert_eq!((*item(&t, 7)).id, top + 1);
        assert_eq!((*item(&t, 8)).id, top + 2);
        assert_selected(&t, "7 8");
        assert_eq!(canvas_page_add_copies(p, null_mut(), 0, 0, null()), 0);
        // From another note: its picture copied over; a line bound to a
        // block copied with it stays bound, else lets go; a group a new
        // number
        let other = t.base.join("other");
        page_test_png(&other.join("media").join("0001.png"), 4, 4, 0x00ff00ff);
        let other_c = cstr(other.to_str().unwrap());
        let doc = canvas_doc_new();
        let img = canvas_doc_add_image(doc, 10, 10, 30, 30, c"media/0001.png".as_ptr());
        (*img).id = 50;
        (*img).group = 3;
        let sh = canvas_doc_add_shape(doc, 60, 10, 30, 30, CANVAS_SHAPE_RECT);
        (*sh).id = 51;
        (*sh).group = 3;
        let line = canvas_doc_add_shape(doc, 10, 60, 100, 100, CANVAS_SHAPE_ARROW);
        (*line).id = 52;
        (*line).start_id = 50;
        (*line).end_id = 77;
        let pts = [CanvasPoint { x: 10.0, y: 10.0 }, CanvasPoint { x: 90.0, y: 90.0 }];
        glib::ffi::g_array_append_vals((*line).points.cast(), pts.as_ptr().cast(), 2);
        canvas_doc_add_image(doc, 10, 10, 30, 30, c"media/0404.png".as_ptr()); // missing: skipped
        glib::ffi::g_test_expect_message(null(), glib::ffi::G_LOG_LEVEL_WARNING, c"canvas: cannot copy the picture*".as_ptr());
        assert_eq!(canvas_page_add_copies(p, doc, 0, 0, other_c.as_ptr()), 3);
        glib::ffi::g_test_assert_expected_messages_internal(null(), c"canvas_page.rs".as_ptr(), line!() as i32, null());
        canvas_doc_free(doc);
        let ci = item(&t, 9);
        assert_ne!(borrowed((*ci).src), Some("media/0001.png"));
        assert!(t.dir.join(borrowed((*ci).src).unwrap()).is_file());
        assert_eq!((*ci).group, 4);
        assert_eq!((*item(&t, 10)).group, 4);
        assert_eq!((*item(&t, 11)).start_id, (*ci).id);
        assert_eq!((*item(&t, 11)).end_id, 0);
        // Removed: not the locked ones
        canvas_page_select_all(p);
        canvas_page_select_toggle(p, item(&t, 3));
        canvas_page_remove_selected(p);
        assert_eq!(n_items(&t), 1);
        assert_ne!((*item(&t, 0)).locked, 0);
        assert_eq!(focus(&t), (*p).surface);
        canvas_page_undo(p, 0);
        assert_eq!(n_items(&t), 12);
        // Two groups copied: a new number each
        let doc = canvas_doc_new();
        for i in 0..4 {
            (*canvas_doc_add_shape(doc, 10 + 50 * i, 10, 30, 30, CANVAS_SHAPE_RECT)).group = 1 + i / 2;
        }
        assert_eq!(canvas_page_add_copies(p, doc, 0, 0, null()), 4);
        canvas_doc_free(doc);
        assert_eq!((*item(&t, 12)).group, 5);
        assert_eq!((*item(&t, 13)).group, 5);
        assert_eq!((*item(&t, 14)).group, 6);
        assert_eq!((*item(&t, 15)).group, 6);
    }
    page_test_close(t);
}

fn order_style() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    let a = item(&t, 0);
    let b = item(&t, 1);
    // SAFETY: the test's page and its items
    unsafe {
        // One step up, then to the front, back down, to the back
        canvas_page_select_alone(p, a);
        canvas_item_select(a);
        canvas_page_reorder_selected(p, 1);
        assert_eq!(item(&t, 1), a);
        canvas_page_reorder_selected(p, 2);
        assert_eq!(item(&t, 6), a);
        canvas_page_reorder_selected(p, -1);
        assert_eq!(item(&t, 5), a);
        canvas_page_reorder_selected(p, -2);
        assert_eq!(item(&t, 0), a);
        // Two together keep their order; a step does not pass a selected one
        canvas_page_select_toggle(p, b);
        canvas_page_reorder_selected(p, 2);
        assert_eq!(item(&t, 5), a);
        assert_eq!(item(&t, 6), b);
        canvas_page_reorder_selected(p, 1);
        assert_eq!(item(&t, 5), a);
        canvas_page_reorder_selected(p, -2);
        assert_eq!(item(&t, 0), a);
        assert_eq!(item(&t, 1), b);
        // A style
        let st = CanvasShapeStyle { stroke_color: c"red".as_ptr(), fill: CANVAS_FILL_SOLID, stroke_width: 3, rough: 1 };
        canvas_page_apply_style(a, &st);
        assert_eq!(borrowed((*a).stroke_color), Some("red"));
        assert_eq!((*a).fill_style, CANVAS_FILL_SOLID);
        assert_eq!((*a).stroke_width, 3);
        assert_ne!((*a).rough, 0);
    }
    page_test_close(t);
}

fn new_blocks() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    // SAFETY: the test's page and its items
    unsafe {
        // Where: at the pointer, below the focused block, or the view's
        // corner
        let (mut x, mut y) = (0, 0);
        (*p).pointer_in = 1;
        (*p).pointer_x = 33.7;
        (*p).pointer_y = 44.2;
        canvas_page_new_position(p, 1, &mut x, &mut y);
        assert_eq!(x, 33);
        assert_eq!(y, 44);
        canvas_item_select(item(&t, 0));
        canvas_page_new_position(p, 0, &mut x, &mut y);
        assert_eq!(x, 100);
        assert_eq!(y, 100 + 60.max(g::gtk_widget_get_height((*item(&t, 0)).frame)) + CANVAS_NEW_OFFSET);
        // (a text box: below its frame, taller than its height)
        canvas_page_deselect(p);
        canvas_item_select(item(&t, 2));
        page_test_run(20);
        let fh = g::gtk_widget_get_height((*item(&t, 2)).frame);
        assert!(fh > (*item(&t, 2)).h);
        canvas_page_new_position(p, 0, &mut x, &mut y);
        assert_eq!(y, 300 + fh + CANVAS_NEW_OFFSET);
        canvas_page_deselect(p);
        (*p).pointer_in = 0;
        canvas_page_new_position(p, 1, &mut x, &mut y);
        let (mut ox, mut oy) = (0, 0);
        canvas_viewport_origin((*p).viewport, &mut ox, &mut oy);
        assert_eq!(x, ox + CANVAS_NEW_OFFSET);
        assert_eq!(y, oy + CANVAS_NEW_OFFSET);
        // A text box: typed in
        let it = canvas_page_new_text_box(p, 20, 30, c"typed".as_ptr());
        assert_eq!((*it).kind, CANVAS_BLOCK_TEXT);
        assert_eq!(focus(&t), (*it).content);
        assert_eq!((*it).id, 8);
        assert_ne!(canvas_history_can_undo((*p).history), 0);
        // A shape in the page's style, selected
        (*p).style.stroke_width = 4;
        let it = canvas_page_new_shape(p, 40, 50, 70, 80, CANVAS_SHAPE_ELLIPSE);
        assert_eq!((*it).shape_type, CANVAS_SHAPE_ELLIPSE);
        assert_eq!((*it).stroke_width, 4);
        assert_eq!((*it).w, 70);
        assert_eq!(focus(&t), (*it).frame);
        // A table
        let it = canvas_page_new_table(p, 60, 70, 2, 4);
        assert_eq!((*it).kind, CANVAS_BLOCK_TABLE);
        assert_eq!(focus(&t), (*it).frame);
        let doc = page_test_doc(&t);
        let tb = block(doc, (*(*doc).blocks).len as usize - 1);
        assert_eq!(tb.table_rows, 2);
        assert_eq!(tb.table_cols, 4);
        canvas_doc_free(doc);
        // A picture: scaled down to 640 wide; none of no size
        let src: *const c_char = c"media/0001.png".as_ptr();
        let it = canvas_page_new_picture(p, src, 5, 6, 1280, 400);
        assert_eq!((*it).w, 640);
        assert_eq!((*it).h, 200);
        assert_eq!(focus(&t), (*it).frame);
        let it = canvas_page_new_picture(p, src, 5, 6, 1300, 333);
        assert_eq!((*it).w, 640);
        assert_eq!((*it).h, 163); // 163.9: cut, not rounded
        let it = canvas_page_new_picture(p, src, 5, 6, 30, 20);
        assert_eq!((*it).w, 30);
        let n = n_items(&t);
        assert!(canvas_page_new_picture(p, src, 5, 6, 0, 20).is_null());
        assert!(canvas_page_new_picture(p, src, 5, 6, 20, -1).is_null());
        assert_eq!(n_items(&t), n);
    }
    page_test_close(t);
}

fn cursor_name(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a widget with a cursor
    unsafe { borrowed(gtk4::gdk::ffi::gdk_cursor_get_name(g::gtk_widget_get_cursor(w))) }
}

fn tool_props() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    // SAFETY: the test's page and its items
    unsafe {
        // The tool's cursor
        canvas_page_set_tool(p, CANVAS_TOOL_RECT);
        assert_eq!((*p).tool, CANVAS_TOOL_RECT);
        assert_eq!(cursor_name((*p).surface), Some("crosshair"));
        canvas_page_set_tool(p, CANVAS_TOOL_TEXT);
        assert_eq!(cursor_name((*p).surface), Some("text"));
        canvas_page_set_tool(p, CANVAS_TOOL_ERASER);
        assert_eq!(cursor_name((*p).surface), Some("crosshair"));
        canvas_page_set_tool(p, CANVAS_TOOL_TABLE);
        assert_eq!(cursor_name((*p).surface), Some("crosshair"));
        canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
        assert!(g::gtk_widget_get_cursor((*p).surface).is_null());
        // The panel: shown for a shape, hidden for a text box; the format
        // bar over the text box
        let panel = canvas_props_get_widget((*p).props.cast());
        let fbar = canvas_format_bar_get_widget((*p).format_bar.cast());
        canvas_item_select(item(&t, 0));
        canvas_page_update_props(p);
        page_test_run(50);
        assert_ne!(g::gtk_widget_get_visible(panel), 0);
        // Unlock offered only when every selected block is locked
        canvas_page_select_toggle(p, item(&t, 3));
        canvas_page_update_props(p);
        assert!(tooltip_from(panel, "Lock (").is_some());
        assert!(tooltip_from(panel, "Unlock (").is_none());
        canvas_page_select_toggle(p, item(&t, 0));
        canvas_page_update_props(p);
        assert!(tooltip_from(panel, "Unlock (").is_some());
        canvas_page_select_alone(p, item(&t, 0));
        canvas_item_select(item(&t, 0));
        canvas_page_update_props(p);
        canvas_item_edit(item(&t, 2));
        canvas_page_update_props(p);
        page_test_run(50);
        assert_ne!(g::gtk_widget_get_visible(fbar), 0);
        canvas_page_deselect(p);
        canvas_page_update_props(p);
        page_test_run(50);
        assert_eq!(g::gtk_widget_get_visible(fbar), 0);
    }
    page_test_close(t);
}

fn crop() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    // SAFETY: the test's page and its items
    unsafe {
        // Not a picture, or no note: no dialog
        canvas_page_open_crop(p, item(&t, 0));
        canvas_page_open_crop(p, null_mut());
        let dir = (*p).dir;
        (*p).dir = null_mut();
        canvas_page_open_crop(p, item(&t, 6));
        (*p).dir = dir;
        page_test_run(50);
        assert_eq!(page_test_count_class(t.win, "dialog-scrim"), 0);
        // A picture: the Crop dialog; Apply sets its crop, with undo
        let pic = item(&t, 6);
        (*pic).crop_x = 0.25;
        (*pic).crop_w = 0.5;
        canvas_page_open_crop(p, pic);
        page_test_run(100);
        assert_eq!(page_test_count_class(t.win, "dialog-scrim"), 1);
        assert_eq!(canvas_history_can_undo((*p).history), 0);
        let apply = page_test_button(t.win, "_Apply");
        assert!(!apply.is_null());
        emit(apply, "clicked");
        page_test_run(100);
        assert_eq!(page_test_count_class(t.win, "dialog-scrim"), 0);
        assert!(((*pic).crop_x - 0.25).abs() <= 1e-9);
        assert!(((*pic).crop_w - 0.5).abs() <= 1e-9);
        assert!(((*pic).crop_h - 1.0).abs() <= 1e-9);
        assert_ne!(canvas_history_can_undo((*p).history), 0);
        assert_ne!((*p).dirty, 0);
        // The picture gone while the dialog is open: nothing
        canvas_page_save_now(p);
        canvas_page_open_crop(p, pic);
        page_test_run(100);
        canvas_page_select_alone(p, pic);
        canvas_item_select(pic);
        canvas_page_remove_selected(p);
        assert_eq!(n_items(&t), 6);
        (*p).dirty = 0;
        let apply = page_test_button(t.win, "_Apply");
        emit(apply, "clicked");
        page_test_run(100);
        assert_eq!((*p).dirty, 0);
    }
    page_test_close(t);
}
