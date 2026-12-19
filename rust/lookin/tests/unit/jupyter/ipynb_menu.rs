//! ipynb_menu: the cell menu and Split Cell over a tab made by hand
//! (support/ipynb_test_tab.rs, the effects of the tab's functions logged):
//! a right click opens the menu on the tab's root, its entries for one cell
//! or for the selected cells, their keys, each entry closing the menu and
//! running its command on the cell clicked (the selection's commands for
//! real, Run sending the code cells to a kernel; nothing once the tab is
//! closed); Split Cell in the view's extra menu splitting the cell at the
//! cursor (the Markdown edit ended), or saying there is nothing to split.
//! Needs a display.

use crate::support::display::no_display;
use crate::support::ipynb_test_tab::{build_cells, gtk_str, set_no_focus, set_on_build, spin, tab, take_calls, IPYNB_TEST_DOC};
use crate::support::{owned, setenv, Suite};
use gio::ffi as gi;
use glib::ffi as gl;
use glib::gobject_ffi as go;
use gtk4::ffi as g;
use lookin::jupyter::ipynb_doc::{ipynb_doc_cell_key, ipynb_doc_cell_source, ipynb_doc_cell_type, ipynb_doc_n_cells, ipynb_doc_remove_cell};
use lookin::jupyter::ipynb_kernel::{IpynbKernel, IpynbKernelCallbacks};
use lookin::jupyter::ipynb_menu::{ipynb_menu_add_text, ipynb_menu_attach};
use lookin::jupyter::ipynb_run::ipynb_run_stop;
use lookin::jupyter::ipynb_tab_private::IpynbTab;
use std::ffi::{c_char, c_uint, c_void};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "ipynb_menu",
    display: true,
    init: Some(init),
    cases: &[("cell_menu", cell_menu), ("split", split)],
    ..Suite::BASE
};

// IPYNB_CELL_CODE of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::IPYNB_CELL_CODE;

fn init() {
    setenv("LANGUAGE", "C");
}

fn assert_calls(expected: &str) {
    assert_eq!(take_calls(), expected);
}

unsafe fn view_of(t: *mut IpynbTab, i: c_uint) -> *mut g::GtkWidget {
    unsafe {
        assert!(i < (*(*t).views.get()).len);
        *(*(*t).views.get()).pdata.add(i as usize) as *mut g::GtkWidget
    }
}

unsafe fn head_of(t: *mut IpynbTab, i: c_uint) -> *mut g::GtkWidget {
    unsafe { g::gtk_widget_get_first_child(g::gtk_widget_get_parent(view_of(t, i))) }
}

/// The cells made again (support/ipynb_test_tab.rs): their menu and extra menu
unsafe fn attach_menus(t: *mut IpynbTab) {
    unsafe {
        for i in 0..(*(*t).views.get()).len {
            ipynb_menu_attach(t, i, head_of(t, i));
            ipynb_menu_add_text(t, i, view_of(t, i));
        }
    }
}

fn is_a(w: *mut c_void, t: glib::ffi::GType) -> bool {
    // SAFETY: a live instance
    unsafe { go::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

unsafe fn popover_of(t: *mut IpynbTab) -> *mut g::GtkWidget {
    unsafe {
        let mut found = null_mut();
        let mut c = g::gtk_widget_get_first_child((*t).root.get());
        while !c.is_null() {
            if is_a(c.cast(), g::gtk_popover_get_type()) {
                found = c;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
        found
    }
}

unsafe fn right_click(t: *mut IpynbTab, index: c_uint) {
    unsafe {
        let ctl = g::gtk_widget_observe_controllers(head_of(t, index));
        let mut gesture: *mut g::GtkGesture = null_mut();
        for i in 0..gi::g_list_model_get_n_items(ctl) {
            let c = gi::g_list_model_get_item(ctl, i);
            if is_a(c.cast(), g::gtk_gesture_click_get_type()) {
                gesture = c.cast();
            }
            go::g_object_unref(c.cast());
        }
        go::g_object_unref(ctl.cast());
        assert!(!gesture.is_null());
        assert_eq!(g::gtk_gesture_single_get_button(gesture.cast()), gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as c_uint);
        go::g_signal_emit_by_name(gesture.cast(), c"pressed".as_ptr(), 1i32, 5.0f64, 5.0f64);
    }
}

fn label<'a>(w: *mut g::GtkWidget) -> Option<&'a str> {
    // SAFETY: a live label
    gtk_str(unsafe { g::gtk_label_get_text(w.cast()) })
}

/// The entries of the menu: "label|keys" each, separators as "-"
unsafe fn entries(popover: *mut g::GtkWidget) -> String {
    unsafe {
        let mut s = String::new();
        let bx = g::gtk_popover_get_child(popover.cast());
        let mut c = g::gtk_widget_get_first_child(bx);
        while !c.is_null() {
            if is_a(c.cast(), g::gtk_separator_get_type()) {
                s.push_str("-;");
            } else {
                let row = g::gtk_button_get_child(c.cast());
                let text = g::gtk_widget_get_first_child(row);
                let badge = g::gtk_widget_get_next_sibling(text);
                s.push_str(&format!("{}|{};", label(text).unwrap(), if badge.is_null() { "" } else { label(badge).unwrap() }));
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
        s
    }
}

unsafe fn entry(popover: *mut g::GtkWidget, name: &str) -> *mut g::GtkWidget {
    unsafe {
        let bx = g::gtk_popover_get_child(popover.cast());
        let mut c = g::gtk_widget_get_first_child(bx);
        while !c.is_null() {
            if is_a(c.cast(), g::gtk_button_get_type()) {
                let text = g::gtk_widget_get_first_child(g::gtk_button_get_child(c.cast()));
                if label(text) == Some(name) {
                    return c;
                }
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
        null_mut()
    }
}

unsafe fn choose(t: *mut IpynbTab, index: c_uint, name: &str) {
    unsafe {
        right_click(t, index);
        let popover = popover_of(t);
        assert!(!popover.is_null());
        let item = entry(popover, name);
        assert!(!item.is_null(), "no entry {name}");
        go::g_signal_emit_by_name(item.cast(), c"clicked".as_ptr());
        spin(20);
        assert!(popover_of(t).is_null()); // closed and gone
    }
}

unsafe fn source_of(t: *mut IpynbTab, i: c_uint) -> Option<String> {
    unsafe { owned(ipynb_doc_cell_source((*t).doc.get().cast(), i)) }
}

unsafe fn n_cells(t: *mut IpynbTab) -> c_uint {
    unsafe { ipynb_doc_n_cells((*t).doc.get().cast()) }
}

unsafe fn key(t: *mut IpynbTab, i: c_uint) -> *mut c_void {
    unsafe { ipynb_doc_cell_key((*t).doc.get().cast(), i) as usize as *mut c_void }
}

fn cell_menu() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; the tab of the case, live until its window goes
    unsafe {
        let (t, win) = tab(Some(IPYNB_TEST_DOC));
        set_on_build(Some(attach_menus));
        set_no_focus(true);
        attach_menus(t);
        spin(50);
        right_click(t, 1);
        let popover = popover_of(t);
        assert!(!popover.is_null());
        assert!(g::gtk_widget_get_visible(popover) != 0);
        assert_eq!(g::gtk_popover_get_position(popover.cast()), g::GTK_POS_RIGHT);
        assert_eq!(g::gtk_popover_get_has_arrow(popover.cast()), 0);
        assert_eq!(
            entries(popover),
            "Run Cell|Ctrl+Enter;Run This Cell and the Ones Below|;-;Copy Cell|Ctrl+Shift+C;\
             Cut Cell|Ctrl+Shift+X;Paste Cells Below|Ctrl+Shift+V;Merge with the Next Cell|Ctrl+Shift+M;-;\
             Insert Code Cell Above|Alt+Shift+Enter;Insert Code Cell Below|Alt+Enter;Move Cell Up|Alt+Up;\
             Move Cell Down|Alt+Down;-;Delete Cell|Alt+Delete;"
        );
        g::gtk_popover_popdown(popover.cast());
        spin(20);
        assert!(popover_of(t).is_null());
        // Cells 1 to 3 selected (ipynb_select.rs): the menu of cell 2 is theirs
        (*t).anchor.set(ipynb_doc_cell_key((*t).doc.get().cast(), 1));
        (*t).current.set(3);
        right_click(t, 2);
        assert_eq!(
            entries(popover_of(t)),
            "Run Cells|Ctrl+Enter;Run This Cell and the Ones Below|;-;Copy Cells|Ctrl+Shift+C;\
             Cut Cells|Ctrl+Shift+X;Paste Cells Below|Ctrl+Shift+V;Merge Cells|Ctrl+Shift+M;-;\
             Insert Code Cell Above|Alt+Shift+Enter;Insert Code Cell Below|Alt+Enter;Move Cells Up|Alt+Up;\
             Move Cells Down|Alt+Down;-;Delete Cells|Alt+Delete;"
        );
        g::gtk_popover_popdown(popover_of(t).cast());
        spin(20);
        assert_calls("");
        // Insert drops the selection
        let n = n_cells(t);
        choose(t, 2, "Insert Code Cell Above");
        assert_calls("status(Modified,0) rebuild(2)");
        assert_eq!((*t).anchor.get(), 0);
        assert_eq!(n_cells(t), n + 1);
        assert_eq!(ipynb_doc_cell_type((*t).doc.get().cast(), 2), (IPYNB_CELL_CODE as i32));
        choose(t, 2, "Insert Code Cell Below");
        assert_calls("status(Modified,0) rebuild(3)");
        assert_eq!(n_cells(t), n + 2);
        for _ in 2..4 {
            ipynb_doc_remove_cell((*t).doc.get().cast(), 2); // as it was
        }
        build_cells(t);
        // Run: the code cells sent to a kernel (one that starts and stays silent)
        let k = IpynbKernel::new(IpynbKernelCallbacks::default());
        let tmp = glib::tmp_dir();
        assert!(k.start(&[b"sh", b"-c", b"cat > /dev/null"], None, b"", tmp.to_str().unwrap().as_bytes()).is_ok());
        (*t).kernel.set(Box::into_raw(Box::new(k)).cast());
        choose(t, 3, "Run Cell");
        assert_eq!(gl::g_hash_table_size((*t).running.get().cast()), 1);
        assert!(gl::g_hash_table_contains((*t).running.get().cast(), key(t, 3)) != 0);
        choose(t, 0, "Run This Cell and the Ones Below");
        assert_eq!(gl::g_hash_table_size((*t).running.get().cast()), 2);
        assert!(gl::g_hash_table_contains((*t).running.get().cast(), key(t, 1)) != 0);
        ipynb_run_stop(t);
        take_calls(); // the cells marked changed
        // The commands of ipynb_select.rs on the cell clicked
        choose(t, 3, "Copy Cell");
        assert_calls("status(1 cell copied,0)");
        choose(t, 0, "Paste Cells Below");
        assert_calls("status(Modified,0) rebuild(1)");
        (*t).anchor.set(0);
        assert_eq!(source_of(t, 1).as_deref(), Some("x = 1\ny = 2"));
        choose(t, 1, "Cut Cell");
        assert_calls("status(1 cell copied,0) status(Modified,0) rebuild(1)");
        assert_eq!(n_cells(t), 4);
        choose(t, 2, "Merge with the Next Cell");
        assert_calls("status(2 cells merged,0) status(Modified,0) rebuild(2)");
        assert_eq!(n_cells(t), 3);
        choose(t, 1, "Move Cell Up");
        assert_calls("status(Modified,0) rebuild(0)");
        choose(t, 1, "Move Cell Down");
        assert_calls("status(Modified,0) rebuild(2)");
        assert_eq!(source_of(t, 0).as_deref(), Some("print('hello')"));
        choose(t, 0, "Delete Cell");
        assert_calls("status(Modified,0) rebuild(0)");
        assert_eq!(n_cells(t), 2);
        // The tab closed: no menu; closed while it shows: the entry does nothing
        (*t).closed.set(1);
        right_click(t, 1);
        assert!(popover_of(t).is_null());
        (*t).closed.set(0);
        right_click(t, 1);
        (*t).closed.set(1);
        go::g_signal_emit_by_name(entry(popover_of(t), "Delete Cell").cast(), c"clicked".as_ptr());
        spin(20);
        assert_calls("");
        assert!(popover_of(t).is_null());
        assert_eq!(n_cells(t), 2);
        gl::g_source_remove((*t).save_source.replace(0)); // marked changed
        g::gtk_window_destroy(win.cast());
    }
}

unsafe fn extra_menu(view: *mut g::GtkWidget) -> String {
    unsafe {
        let menu = g::gtk_text_view_get_extra_menu(view.cast());
        assert!(!menu.is_null());
        assert_eq!(gi::g_menu_model_get_n_items(menu), 1);
        let section = gi::g_menu_model_get_item_link(menu, 0, c"section".as_ptr());
        assert!(!section.is_null());
        let (mut lbl, mut action): (*mut c_char, *mut c_char) = (null_mut(), null_mut());
        gi::g_menu_model_get_item_attribute(section, 0, c"label".as_ptr(), c"s".as_ptr(), &mut lbl);
        gi::g_menu_model_get_item_attribute(section, 0, c"action".as_ptr(), c"s".as_ptr(), &mut action);
        let text = format!("{} {}", owned(lbl).unwrap_or_else(|| "(null)".into()), owned(action).unwrap_or_else(|| "(null)".into()));
        go::g_object_unref(section.cast());
        text
    }
}

unsafe fn place_cursor(view: *mut g::GtkWidget, offset: Option<i32>) {
    unsafe {
        let buffer = g::gtk_text_view_get_buffer(view.cast());
        let mut at: g::GtkTextIter = std::mem::zeroed();
        match offset {
            Some(o) => g::gtk_text_buffer_get_iter_at_offset(buffer, &mut at, o),
            None => g::gtk_text_buffer_get_start_iter(buffer, &mut at),
        }
        g::gtk_text_buffer_place_cursor(buffer, &at);
    }
}

unsafe fn split_at(view: *mut g::GtkWidget) {
    unsafe {
        g::gtk_widget_activate_action(view, c"cell.split".as_ptr(), null());
    }
}

fn split() {
    if no_display() {
        return;
    }
    // SAFETY: as in cell_menu()
    unsafe {
        let (t, win) = tab(Some(IPYNB_TEST_DOC));
        set_on_build(Some(attach_menus));
        set_no_focus(true);
        attach_menus(t);
        assert_eq!(extra_menu(view_of(t, 3)), "Split Cell cell.split");
        // "x = 1\ny = 2" split at the start of its second line
        let view = view_of(t, 3);
        place_cursor(view, Some(6));
        let n = n_cells(t);
        split_at(view);
        assert_eq!(n_cells(t), n + 1);
        assert_eq!(source_of(t, 3).as_deref(), Some("x = 1"));
        assert_eq!(source_of(t, 4).as_deref(), Some("y = 2"));
        assert_calls("status(Modified,0) rebuild(4)");
        assert!((*t).dirty.get() != 0);
        // A Markdown cell being edited: no longer once split
        gl::g_hash_table_add((*t).editing.get().cast(), key(t, 0));
        let view = view_of(t, 0);
        place_cursor(view, Some(8));
        split_at(view);
        assert_eq!(gl::g_hash_table_contains((*t).editing.get().cast(), key(t, 1)), 0);
        assert_eq!(gl::g_hash_table_size((*t).editing.get().cast()), 0);
        assert_calls("status(Modified,0) rebuild(1)");
        // At the very start: nothing to split
        let view = view_of(t, 2);
        place_cursor(view, None);
        let n = n_cells(t);
        split_at(view);
        assert_calls("status(Nothing to split here,0)");
        assert_eq!(n_cells(t), n);
        // Closed: nothing
        (*t).closed.set(1);
        split_at(view);
        assert_calls("");
        gl::g_source_remove((*t).save_source.replace(0)); // the save after the splits
        g::gtk_window_destroy(win.cast());
    }
}
