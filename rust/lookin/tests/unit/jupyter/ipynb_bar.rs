//! ipynb_bar: the bar of a notebook tab over a tab made by hand
//! (support/ipynb_test_tab.rs), the effects of the tab's functions logged:
//! its parts and their order (the run buttons and the kernel's of
//! ipynb_run.rs first), Undo hidden and kept in t->undo_button, each button
//! calling what it should (the tagbar shown and hidden), the menu's items
//! (Clear Outputs only when there are outputs, the notebook marked changed;
//! Edit as JSON saving first, then the file opened as text in an editor
//! tab, nothing opened without a file). Needs a display.

use crate::support::display::no_display;
use crate::support::ipynb_test_tab::{build_cells, gtk_str, set_no_focus, spin, tab, take_calls, IPYNB_TEST_DOC};
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use glib::ffi as gl;
use glib::gobject_ffi as go;
use gtk4::ffi as g;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor::{editor_find_tab, editor_free_tabs};
use glib::prelude::ObjectType;
use lookin::jupyter::ipynb_bar::ipynb_bar_new;
use lookin::jupyter::ipynb_doc_outputs::ipynb_doc_cell_outputs;
use lookin::jupyter::ipynb_doc::{ipynb_doc_cell_type, ipynb_doc_n_cells, ipynb_doc_remove_cell};
use lookin::jupyter::ipynb_tab_private::IpynbTab;
use lookin::jupyter::ipynb_tagbar::{ipynb_tagbar_release, ipynb_tagbar_shown, ipynb_tagbar_wrap};
use std::ffi::c_char;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "ipynb_bar",
    display: true,
    init: Some(init),
    cases: &[("parts", parts), ("buttons", buttons), ("menu", menu)],
    ..Suite::BASE
};

// IpynbCellType of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::{IPYNB_CELL_CODE, IPYNB_CELL_MARKDOWN};

fn init() {
    setenv("LANGUAGE", "C");
}

/// The editor tab of path (opened by editor_open_text_file()) and how many
/// tabs app has
unsafe fn text_tab(app: *mut AppData, path: *const c_char) -> (*mut EditorTab, u32) {
    unsafe { (editor_find_tab(app, path), gl::g_list_length((*app).editors.cast())) }
}

fn assert_calls(expected: &str) {
    assert_eq!(take_calls(), expected);
}

fn is_a(w: *mut g::GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: a live widget
    unsafe { go::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn tooltip<'a>(w: *mut g::GtkWidget) -> Option<&'a str> {
    // SAFETY: a live widget
    gtk_str(unsafe { g::gtk_widget_get_tooltip_text(w) })
}

/// The button of the bar with that tooltip
fn find_tip(w: *mut g::GtkWidget, tip: &str) -> *mut g::GtkWidget {
    if tooltip(w) == Some(tip) {
        return w;
    }
    // SAFETY: live widgets
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let found = find_tip(c, tip);
            if !found.is_null() {
                return found;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn click(bar: *mut g::GtkWidget, tip: &str) {
    let b = find_tip(bar, tip);
    assert!(!b.is_null(), "no button {tip}");
    // SAFETY: a live button
    unsafe { go::g_signal_emit_by_name(b.cast(), c"clicked".as_ptr()) };
}

unsafe fn make_bar(t: *mut IpynbTab) -> *mut g::GtkWidget {
    unsafe {
        let bar = ipynb_bar_new(&*t);
        g::gtk_box_append((*t).root.get().cast(), bar.as_ptr().cast());
        let bar = bar.as_ptr().cast(); // held by the root
        assert_calls("");
        bar
    }
}

fn parts() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; the tab of the case, live until its window goes
    unsafe {
        let (t, win) = tab(Some(IPYNB_TEST_DOC));
        set_no_focus(true); // the focus given back by the popovers
        let old_undo = (*t).undo_button.get();
        let bar = make_bar(t);
        assert!(g::gtk_widget_has_css_class(bar, c"ipynb-bar".as_ptr()) != 0);
        assert!((*t).undo_button.get() != old_undo);
        assert!(g::gtk_widget_is_ancestor((*t).undo_button.get(), bar) != 0);
        assert_eq!(g::gtk_widget_get_visible((*t).undo_button.get()), 0);
        // The actions clipped in a scrolled window, then the kernel button,
        // the headings button and the menu
        let clip = g::gtk_widget_get_first_child(bar);
        assert!(is_a(clip, g::gtk_scrolled_window_get_type()));
        assert!(g::gtk_widget_get_hexpand(clip) != 0);
        let (mut h, mut v) = (0, 0);
        g::gtk_scrolled_window_get_policy(clip.cast(), &mut h, &mut v);
        assert_eq!(h, g::GTK_POLICY_EXTERNAL);
        assert_eq!(v, g::GTK_POLICY_NEVER);
        let kernel = g::gtk_widget_get_next_sibling(clip);
        assert!(kernel == (*t).kernel_button.get());
        assert_eq!(tooltip(kernel), Some("Choose the Kernel"));
        let headings = g::gtk_widget_get_next_sibling(kernel);
        assert_eq!(tooltip(headings), Some("Show / Hide the Headings (Ctrl+K Ctrl+O)"));
        let more = g::gtk_widget_get_next_sibling(headings);
        assert!(is_a(more, g::gtk_menu_button_get_type()));
        assert_eq!(tooltip(more), Some("More Actions"));
        assert!(g::gtk_widget_get_next_sibling(more).is_null());
        // The run buttons first among the actions
        let mut actions = g::gtk_scrolled_window_get_child(clip.cast());
        if is_a(actions, g::gtk_viewport_get_type()) {
            actions = g::gtk_viewport_get_child(actions.cast());
        }
        let first = g::gtk_widget_get_first_child(actions);
        assert_eq!(tooltip(first), Some("Run Every Code Cell"));
        assert!(g::gtk_widget_get_next_sibling(first) == (*t).interrupt_button.get());
        assert!(g::gtk_widget_get_next_sibling((*t).interrupt_button.get()) == (*t).restart_button.get());
        assert!(g::gtk_widget_get_last_child(actions) == (*t).undo_button.get());
        g::gtk_window_destroy(win.cast());
    }
}

fn buttons() {
    if no_display() {
        return;
    }
    // SAFETY: as in parts()
    unsafe {
        let (t, win) = tab(Some(IPYNB_TEST_DOC));
        set_no_focus(true); // the focus given back by the popovers
        let bar = make_bar(t);
        (*t).current.set(2);
        click(bar, "Insert Code Cell Below (Alt+Enter)");
        assert_calls("status(Modified,0) rebuild(3)");
        assert_eq!(ipynb_doc_cell_type((*t).doc.get().cast(), 3), (IPYNB_CELL_CODE as i32));
        (*t).current.set(2);
        click(bar, "Insert Markdown Cell Below");
        assert_calls("status(Modified,0) rebuild(3)");
        assert_eq!(ipynb_doc_cell_type((*t).doc.get().cast(), 3), (IPYNB_CELL_MARKDOWN as i32));
        assert_eq!(ipynb_doc_n_cells((*t).doc.get().cast()), 6);
        ipynb_doc_remove_cell((*t).doc.get().cast(), 3); // as it was
        ipynb_doc_remove_cell((*t).doc.get().cast(), 3);
        build_cells(t);
        // Undo (ipynb_select.rs): the cell deleted put back, the button hidden
        click(bar, "Undo the Last Delete, Cut or Merge");
        assert_calls("");
        let cell = (*t).doc.borrow_mut().take_cell(1).expect("a cell");
        (*t).deleted.borrow_mut().push(cell);
        (*t).deleted_at.set(1);
        g::gtk_widget_set_visible((*t).undo_button.get(), 1);
        click(bar, "Undo the Last Delete, Cut or Merge");
        assert_calls("status(Modified,0) rebuild(1)");
        assert_eq!(ipynb_doc_n_cells((*t).doc.get().cast()), 4);
        assert_eq!((*t).deleted.borrow().len(), 0);
        assert_eq!(g::gtk_widget_get_visible((*t).undo_button.get()), 0);
        (*t).save_source.remove(); // marked changed
        // The headings: the tab's tagbar (ipynb_tagbar.rs) shown and hidden
        go::g_object_ref((*t).scroll.get().cast());
        g::gtk_box_remove((*t).root.get().cast(), (*t).scroll.get());
        let scroll: gtk4::Widget = gtk4::glib::translate::from_glib_none((*t).scroll.get());
        let paned = ipynb_tagbar_wrap(&*t, &scroll);
        g::gtk_box_prepend((*t).root.get().cast(), gtk4::glib::translate::ToGlibPtr::to_glib_none(&paned).0);
        go::g_object_unref((*t).scroll.get().cast());
        click(bar, "Show / Hide the Headings (Ctrl+K Ctrl+O)");
        assert!(ipynb_tagbar_shown(&*t) != 0);
        click(bar, "Show / Hide the Headings (Ctrl+K Ctrl+O)");
        assert_eq!(ipynb_tagbar_shown(&*t), 0);
        assert_calls("");
        ipynb_tagbar_release(&*t);
        g::gtk_window_destroy(win.cast());
    }
}

fn menu() {
    if no_display() {
        return;
    }
    // SAFETY: as in parts()
    unsafe {
        let (t, win) = tab(Some(IPYNB_TEST_DOC));
        set_no_focus(true); // the focus given back by the popovers
        let bar = make_bar(t);
        let more = g::gtk_widget_get_last_child(bar);
        let popover = g::gtk_menu_button_get_popover(more.cast()) as *mut g::GtkWidget;
        g::gtk_menu_button_popup(more.cast());
        spin(50);
        assert!(g::gtk_widget_get_visible(popover) != 0);
        // Outputs cleared once (marked changed, saved later): the menu closes first
        click(popover, "Clear the Outputs of Every Cell");
        assert_calls("status(Modified,0) rebuild(0)");
        assert_eq!(g::gtk_widget_get_visible(popover), 0);
        let outputs = ipynb_doc_cell_outputs((*t).doc.get().cast(), 1, 0);
        assert_eq!((*outputs).len, 0);
        gl::g_ptr_array_unref(outputs.cast());
        assert!((*t).dirty.get() != 0);
        assert_ne!((*t).save_source.get(), 0);
        click(popover, "Clear the Outputs of Every Cell");
        assert_calls("");
        // Edit as JSON: no file yet, Save As refused (the tab closing): nothing more
        (*t).closed.set(1);
        click(popover, "Open the File as Text in an Editor Tab");
        assert_calls("");
        (*t).closed.set(0);
        // With a file: saved first, then opened as text in an editor tab of the
        // preview notebook (the real editor_open_text_file()); again: the same
        // tab
        let preview_nb: *mut g::GtkWidget = go::g_object_ref_sink(g::gtk_notebook_new().cast()).cast();
        g::gtk_notebook_append_page(preview_nb.cast(), g::gtk_label_new(c"preview".as_ptr()), null_mut());
        (*(*t).app.get()).notebook = preview_nb;
        let dir = tmp_dir("test_ipynb_bar-XXXXXX");
        let path = dir.join("Saved.ipynb");
        let path_c = cstr(path.to_str().unwrap());
        (*t).path.set_c(path_c.as_ptr());
        click(popover, "Open the File as Text in an Editor Tab");
        assert_calls("status(Saved,0)");
        assert_eq!((*t).dirty.get(), 0);
        assert_eq!((*t).save_source.get(), 0);
        assert!(path.is_file());
        let (text, n_tabs) = text_tab((*t).app.get(), (*t).path.get());
        assert!(!text.is_null());
        assert_eq!(n_tabs, 1);
        assert_eq!(borrowed((*text).name), Some("Test.ipynb"));
        assert_eq!(g::gtk_notebook_page_num(preview_nb.cast(), (*text).container), 1);
        g::gtk_notebook_set_current_page(preview_nb.cast(), 0);
        click(popover, "Open the File as Text in an Editor Tab");
        assert_calls("");
        let (again, n_tabs) = text_tab((*t).app.get(), (*t).path.get());
        assert!(again == text);
        assert_eq!(n_tabs, 1);
        assert_eq!(g::gtk_notebook_get_current_page(preview_nb.cast()), 1);
        editor_free_tabs((*t).app.get(), (*(*t).app.get()).editors, 1);
        (*(*t).app.get()).editors = null_mut();
        (*(*t).app.get()).notebook = null_mut();
        go::g_object_unref(preview_nb.cast());
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
        // The items: flat, their text on the left
        let item = find_tip(popover, "Clear the Outputs of Every Cell");
        assert!(g::gtk_widget_has_css_class(item, c"flat".as_ptr()) != 0);
        assert_eq!(gtk_str(g::gtk_button_get_label(item.cast())), Some("Clear Outputs"));
        assert_eq!(g::gtk_label_get_xalign(g::gtk_button_get_child(item.cast()).cast()), 0.0f32);
        g::gtk_window_destroy(win.cast());
    }
}
