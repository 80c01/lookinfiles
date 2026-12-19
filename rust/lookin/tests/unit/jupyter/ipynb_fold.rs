//! ipynb_fold: folding over a tab made by hand (support/ipynb_test_tab.rs,
//! the effects of the tab's functions logged): sections under headings
//! (folded and unfolded by the arrow, the note, cycle_all, reveal; the
//! current cell moved to the heading; step over hidden cells), the code of
//! a cell folded to its first line (the focus going to the note and back),
//! the outputs folded under their head; the flags kept in the notebook,
//! which is marked changed. Needs a display.

use crate::support::display::no_display;
use crate::support::ipynb_test_tab::{gtk_str, spin, tab, take_calls};
use crate::support::{setenv, Suite};
use glib::gobject_ffi as go;
use gtk4::ffi as g;
use lookin::jupyter::ipynb_doc::{ipynb_doc_cell_flag, ipynb_doc_cell_type, ipynb_doc_set_cell_flag, ipynb_doc_set_execution_count, ipynb_doc_set_source};
use lookin::jupyter::ipynb_fold::{
    ipynb_fold_add_heading, ipynb_fold_add_source, ipynb_fold_apply, ipynb_fold_cycle_all, ipynb_fold_outputs_wrap, ipynb_fold_refresh_outputs,
    ipynb_fold_refresh_source, ipynb_fold_reveal, ipynb_fold_source_note, ipynb_fold_step, ipynb_fold_toggle_section,
};
use lookin::jupyter::ipynb_tab_private::IpynbTab;
use std::cell::Cell;
use std::ffi::c_uint;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "ipynb_fold",
    display: true,
    init: Some(init),
    cases: &[("sections", sections), ("source", source), ("outputs", outputs)],
    ..Suite::BASE
};

// Of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::{IPYNB_CELL_MARKDOWN, IPYNB_FLAG_HEADING_COLLAPSED, IPYNB_FLAG_OUTPUTS_HIDDEN,
                                 IPYNB_FLAG_SOURCE_HIDDEN};

fn init() {
    setenv("LANGUAGE", "C");
}

fn assert_calls(expected: &str) {
    assert_eq!(take_calls(), expected);
}

const DOC: &str = concat!(
    "{\"cells\": [{\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"# A\"]},",
    " {\"cell_type\": \"code\", \"execution_count\": 3, \"metadata\": {}, \"outputs\": [], \"source\": [\"\\n\", \"  \\n\", \"first\\n\", \"second\\n\", \"third\"]},",
    " {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"## B\"]},",
    " {\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [], \"source\": [\"one\"]},",
    " {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"# C\"]},",
    " {\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [], \"source\": []}],",
    " \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}"
);

thread_local! {
    static OUTPUTS_OF: [Cell<*mut g::GtkWidget>; 6] = const { [const { Cell::new(null_mut()) }; 6] };
}

fn outputs_of(i: usize) -> *mut g::GtkWidget {
    OUTPUTS_OF.with(|o| o[i].get())
}

unsafe fn view_of(t: *mut IpynbTab, i: c_uint) -> *mut g::GtkWidget {
    unsafe {
        assert!(i < (*t).views.len());
        (*t).views.raw(i as usize)
    }
}

/// The tab's cells built as the tab does: headings, code (2 outputs each)
unsafe fn fold_tab() -> (*mut IpynbTab, *mut g::GtkWidget) {
    unsafe {
        let (t, win) = tab(Some(DOC));
        for i in 0..(*t).views.len() {
            let view = view_of(t, i);
            let cell = g::gtk_widget_get_parent(view);
            let head = g::gtk_widget_get_first_child(cell);
            if ipynb_doc_cell_type((*t).doc.get().cast(), i) == (IPYNB_CELL_MARKDOWN as i32) {
                ipynb_fold_add_heading(&*t, i, &glib::translate::from_glib_borrow::<_, gtk4::Box>(head.cast()), &glib::translate::from_glib_borrow::<_, gtk4::Box>(cell.cast()));
            } else {
                ipynb_fold_add_source(&*t, i, &glib::translate::from_glib_borrow::<_, gtk4::Widget>(view), &glib::translate::from_glib_borrow::<_, gtk4::Box>(head.cast()), &glib::translate::from_glib_borrow::<_, gtk4::Box>(cell.cast()));
                let out = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
                OUTPUTS_OF.with(|o| o[i as usize].set(out));
                g::gtk_box_append(out.cast(), g::gtk_label_new(c"out 1".as_ptr()));
                g::gtk_box_append(out.cast(), g::gtk_label_new(c"out 2".as_ptr()));
                let area = ipynb_fold_outputs_wrap(&*t, i, &glib::translate::from_glib_borrow::<_, gtk4::Widget>(out));
                g::gtk_box_append(cell.cast(), glib::object::ObjectType::as_ptr(&area).cast());
                ipynb_fold_refresh_outputs(&*t, i, 2);
            }
        }
        ipynb_fold_apply(&*t);
        (t, win)
    }
}

unsafe fn done(t: *mut IpynbTab, win: *mut g::GtkWidget) {
    unsafe {
        if (*t).save_source.get() != 0 {
            (*t).save_source.remove();
        }
        g::gtk_window_destroy(win.cast());
    }
}

unsafe fn cell_of(t: *mut IpynbTab, i: c_uint) -> *mut g::GtkWidget {
    unsafe { g::gtk_widget_get_parent(view_of(t, i)) }
}

fn is_button(w: *mut g::GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { go::g_type_check_instance_is_a(w.cast(), g::gtk_button_get_type()) != 0 }
}

/// The first button of w (or w) with css_class
fn find_class(w: *mut g::GtkWidget, css_class: &std::ffi::CStr) -> *mut g::GtkWidget {
    // SAFETY: live widgets
    unsafe {
        if is_button(w) && g::gtk_widget_has_css_class(w, css_class.as_ptr()) != 0 {
            return w;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = find_class(c, css_class);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn arrow_icon<'a>(arrow: *mut g::GtkWidget) -> Option<&'a str> {
    // SAFETY: a button holding an image, or an image
    unsafe {
        let image = if is_button(arrow) { g::gtk_button_get_child(arrow.cast()) } else { arrow };
        gtk_str(g::gtk_image_get_icon_name(image.cast()))
    }
}

fn tooltip<'a>(w: *mut g::GtkWidget) -> Option<&'a str> {
    // SAFETY: a live widget
    gtk_str(unsafe { g::gtk_widget_get_tooltip_text(w) })
}

fn label<'a>(w: *mut g::GtkWidget) -> Option<&'a str> {
    // SAFETY: a live label
    gtk_str(unsafe { g::gtk_label_get_text(w.cast()) })
}

fn button_label<'a>(w: *mut g::GtkWidget) -> Option<&'a str> {
    // SAFETY: a live button
    gtk_str(unsafe { g::gtk_button_get_label(w.cast()) })
}

fn visible(w: *mut g::GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn has_class(w: *mut g::GtkWidget, c: &std::ffi::CStr) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_has_css_class(w, c.as_ptr()) != 0 }
}

fn emit_clicked(w: *mut g::GtkWidget) {
    // SAFETY: a live button
    unsafe { go::g_signal_emit_by_name(w.cast(), c"clicked".as_ptr()) };
}

/// Which cells show, as 0 / 1
unsafe fn shown(t: *mut IpynbTab) -> String {
    unsafe { (0..(*t).views.len()).map(|i| if visible(cell_of(t, i)) { '1' } else { '0' }).collect() }
}

unsafe fn assert_shown(t: *mut IpynbTab, expected: &str) {
    unsafe { assert_eq!(shown(t), expected) };
}

unsafe fn flag(t: *mut IpynbTab, i: c_uint, f: i32) -> bool {
    unsafe { ipynb_doc_cell_flag((*t).doc.get().cast(), i, f) != 0 }
}

fn sections() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; the tab of the case, live until its window goes
    unsafe {
        let (t, win) = fold_tab();
        take_calls();
        assert_shown(t, "111111");
        let arrow = find_class(g::gtk_widget_get_first_child(cell_of(t, 0)), c"ipynb-fold");
        let note = find_class(cell_of(t, 0), c"ipynb-fold-note");
        assert!(visible(arrow));
        assert_eq!(arrow_icon(arrow), Some("pan-down-symbolic"));
        assert_eq!(tooltip(arrow), Some("Fold Section (Tab)"));
        assert!(!visible(note));
        // Folded by its arrow: the section up to the next heading of its level,
        // the current cell in it moved to the heading
        g::gtk_root_set_focus(win.cast(), null_mut());
        (*t).current.set(2);
        emit_clicked(arrow);
        assert_calls("status(Modified,0) focus(0,0)");
        assert_shown(t, "100011");
        assert!(flag(t, 0, IPYNB_FLAG_HEADING_COLLAPSED as i32));
        assert!((*t).dirty.get() != 0);
        assert_eq!(arrow_icon(arrow), Some("pan-end-symbolic"));
        assert_eq!(tooltip(arrow), Some("Unfold Section (Tab)"));
        assert!(visible(note));
        assert_eq!(button_label(note), Some("3 cells hidden"));
        // Steps go over the hidden cells
        assert_eq!(ipynb_fold_step(&*t, 0, 1), 4);
        assert_eq!(ipynb_fold_step(&*t, 4, -1), 0);
        assert_eq!(ipynb_fold_step(&*t, 5, 1), 5);
        // Unfolded by its note; a code cell has no section
        emit_clicked(note);
        assert_calls("status(Modified,0)");
        assert_shown(t, "111111");
        ipynb_fold_toggle_section(&*t, 1);
        assert_calls("");
        // A sub-section folded, then revealed by a cell in it
        ipynb_fold_toggle_section(&*t, 2);
        assert_shown(t, "111011");
        assert_eq!(button_label(find_class(cell_of(t, 2), c"ipynb-fold-note")), Some("1 cell hidden"));
        take_calls();
        assert!(ipynb_fold_reveal(&*t, 3));
        assert_shown(t, "111111");
        assert!(!ipynb_fold_reveal(&*t, 3));
        assert!(!ipynb_fold_reveal(&*t, 9));
        // Only the sections holding the cell unfolded
        ipynb_fold_toggle_section(&*t, 2);
        ipynb_fold_toggle_section(&*t, 4);
        assert_shown(t, "111010");
        assert!(ipynb_fold_reveal(&*t, 5));
        assert_shown(t, "111011");
        ipynb_fold_toggle_section(&*t, 2);
        assert_shown(t, "111111");
        // Every heading folded, then every one unfolded
        g::gtk_root_set_focus(win.cast(), null_mut());
        (*t).current.set(3);
        take_calls();
        ipynb_fold_cycle_all(&*t);
        assert_shown(t, "100010");
        assert_calls("status(Modified,0) focus(0,0)");
        ipynb_fold_cycle_all(&*t);
        assert_shown(t, "111111");
        assert!(!flag(t, 4, IPYNB_FLAG_HEADING_COLLAPSED as i32));
        take_calls();
        done(t, win);
    }
}

fn source() {
    if no_display() {
        return;
    }
    // SAFETY: as in sections()
    unsafe {
        let (t, win) = fold_tab();
        // Each code note tracked for the focus (ipynb_tab_track_focus(): its
        // focus makes its cell the current one)
        assert_calls("");
        let current = (*t).current.get();
        for i in (1..6).step_by(2) {
            let n = find_class(cell_of(t, i), c"ipynb-src-note");
            let ctl = g::gtk_widget_observe_controllers(n);
            for k in 0..gio::ffi::g_list_model_get_n_items(ctl) {
                let c = gio::ffi::g_list_model_get_item(ctl, k);
                if go::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_focus_get_type()) != 0 {
                    go::g_signal_emit_by_name(c.cast(), c"enter".as_ptr());
                }
                go::g_object_unref(c.cast());
            }
            go::g_object_unref(ctl.cast());
            assert_eq!((*t).current.get(), i);
        }
        (*t).current.set(current);
        take_calls();
        let view = view_of(t, 1);
        let arrow = find_class(g::gtk_widget_get_first_child(cell_of(t, 1)), c"ipynb-fold");
        let note = find_class(cell_of(t, 1), c"ipynb-src-note");
        assert_eq!(arrow_icon(arrow), Some("pan-down-symbolic"));
        assert_eq!(tooltip(arrow), Some("Hide Code"));
        assert!(!visible(note));
        assert!(ipynb_fold_source_note(&*t, 1).is_none());
        // Folded with the focus in the code: the focus goes to the note
        spin(50);
        g::gtk_widget_grab_focus(view);
        assert!(g::gtk_widget_has_focus(view) != 0);
        emit_clicked(arrow);
        assert_calls("focus(1,0) status(Modified,0) info"); // the note focused: the cell count shown again
        assert!(flag(t, 1, IPYNB_FLAG_SOURCE_HIDDEN as i32));
        assert!(!visible(view));
        assert!(ipynb_fold_source_note(&*t, 1).is_some_and(|n| glib::object::ObjectType::as_ptr(&n) == note));
        assert!(g::gtk_widget_has_focus(note) != 0);
        assert_eq!((*t).current.get(), 1); // the note tracked
        assert_eq!(arrow_icon(arrow), Some("pan-end-symbolic"));
        assert_eq!(tooltip(arrow), Some("Show Code"));
        let row = g::gtk_button_get_child(note.cast());
        let first = g::gtk_widget_get_first_child(row);
        let more = g::gtk_widget_get_next_sibling(first);
        assert_eq!(label(first), Some("first"));
        assert_eq!(label(more), Some("… 2 more lines"));
        // One line, none
        ipynb_doc_set_source((*t).doc.get().cast(), 1, c"\n  only\n\n".as_ptr());
        ipynb_fold_refresh_source(&*t, 1);
        assert_eq!(label(first), Some("  only"));
        assert_eq!(label(more), Some("…"));
        ipynb_doc_set_source((*t).doc.get().cast(), 1, c" \n".as_ptr());
        ipynb_fold_refresh_source(&*t, 1);
        assert_eq!(label(first), Some(""));
        assert_eq!(label(more), Some("(empty)"));
        // Unfolded from the note: typing goes on in the code
        emit_clicked(note);
        assert_calls("status(Modified,0) focus(1,0)");
        assert!(visible(view));
        assert!(!visible(note));
        assert!(g::gtk_widget_has_focus(view) != 0);
        // Folded by the notebook (as read): shown folded once refreshed
        ipynb_doc_set_cell_flag((*t).doc.get().cast(), 3, IPYNB_FLAG_SOURCE_HIDDEN as i32, 1);
        ipynb_fold_refresh_source(&*t, 3);
        assert!(ipynb_fold_source_note(&*t, 3).is_some());
        assert!(ipynb_fold_source_note(&*t, 0).is_none()); // a heading
        assert!(ipynb_fold_source_note(&*t, 9).is_none());
        done(t, win);
    }
}

fn outputs() {
    if no_display() {
        return;
    }
    // SAFETY: as in sections()
    unsafe {
        let (t, win) = fold_tab();
        take_calls();
        let area = g::gtk_widget_get_parent(outputs_of(1));
        let head = find_class(area, c"ipynb-out-head");
        assert!(has_class(area, c"ipynb-outputs"));
        assert!(has_class(outputs_of(1), c"ipynb-out-box"));
        assert!(visible(area));
        let row = g::gtk_button_get_child(head.cast());
        let arrow = g::gtk_widget_get_first_child(row);
        let prompt = g::gtk_widget_get_next_sibling(arrow);
        let note = g::gtk_widget_get_next_sibling(prompt);
        assert_eq!(label(prompt), Some("Out [3]:"));
        assert_eq!(tooltip(head), Some("Hide Outputs"));
        assert_eq!(arrow_icon(arrow), Some("pan-down-symbolic"));
        assert!(!visible(note));
        // Folded by its head
        emit_clicked(head);
        assert_calls("status(Modified,0)");
        assert!(flag(t, 1, IPYNB_FLAG_OUTPUTS_HIDDEN as i32));
        assert!(!visible(outputs_of(1)));
        assert!(visible(note));
        assert_eq!(label(note), Some("2 outputs hidden"));
        assert!(has_class(head, c"ipynb-folded"));
        assert_eq!(tooltip(head), Some("Show Outputs"));
        assert_eq!(arrow_icon(arrow), Some("pan-end-symbolic"));
        ipynb_fold_refresh_outputs(&*t, 1, 1);
        assert_eq!(label(note), Some("1 output hidden"));
        // Unfolded: the count kept by the last refresh
        emit_clicked(head);
        assert!(visible(outputs_of(1)));
        assert!(!has_class(head, c"ipynb-folded"));
        // No outputs: no area; no execution count: Out:
        ipynb_fold_refresh_outputs(&*t, 1, 0);
        assert!(!visible(area));
        let head3 = find_class(g::gtk_widget_get_parent(outputs_of(3)), c"ipynb-out-head");
        let prompt3 = g::gtk_widget_get_next_sibling(g::gtk_widget_get_first_child(g::gtk_button_get_child(head3.cast())));
        assert_eq!(label(prompt3), Some("Out:"));
        ipynb_doc_set_execution_count((*t).doc.get().cast(), 3, 0);
        ipynb_fold_refresh_outputs(&*t, 3, 2);
        assert_eq!(label(prompt3), Some("Out [0]:"));
        take_calls();
        done(t, win);
    }
}
