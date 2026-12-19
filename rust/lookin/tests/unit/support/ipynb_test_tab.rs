//! A Jupyter notebook tab made by hand for the suites of the files of the
//! tab (jupyter/ipynb_*.rs; was tests/ipynb_test_tab.h): an IpynbTab
//! (ipynb_tab_private.rs) over a notebook parsed from text, each cell a box
//! (.ipynb-cell) holding a head box and its source view (t->views), found
//! from its root as a real tab is (ipynb_tab_of()), with a kernel button.
//! The functions of the tab run for real: the log gets their effects, as
//! the calls they come from: focus(index,extending) when a view gets the
//! focus (the cell made current), status(text,error) when the status
//! changes (set again the same: not logged), and when the log is taken info
//! for the cell count set, rebuild(focus) for the cells built again
//! (queued: done by hand, the cells made again as here; done: made again as
//! here).

use super::borrowed;
use glib::ffi as gl;
use glib::gobject_ffi as go;
use gtk4::ffi as g;
use lookin::core::app_types::AppData;
use lookin::jupyter::ipynb_doc::{ipynb_doc_cell_source, ipynb_doc_insert_cell, ipynb_doc_n_cells, ipynb_doc_new, ipynb_doc_parse};
use lookin::jupyter::ipynb_tab_private::{ipynb_page_new_floating, IpynbTab};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_void, CStr};
use std::ptr::null_mut;

// IPYNB_CELL_CODE of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::IPYNB_CELL_CODE;

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    /// the tab whose effects are logged
    static WATCHED: Cell<*mut IpynbTab> = const { Cell::new(null_mut()) };
    /// the status set last, its error not logged yet
    static STATUS: RefCell<Option<String>> = const { RefCell::new(None) };
    /// called once the cells are made here
    static ON_BUILD: Cell<Option<unsafe fn(*mut IpynbTab)>> = const { Cell::new(None) };
    /// the focus not logged (a popover gives it back)
    static NO_FOCUS: Cell<bool> = const { Cell::new(false) };
}

/// ipynb_test_no_focus = on
pub fn set_no_focus(on: bool) {
    NO_FOCUS.set(on);
}

/// ipynb_test_on_build = f
pub fn set_on_build(f: Option<unsafe fn(*mut IpynbTab)>) {
    ON_BUILD.set(f);
}

/// ipynb_test_watched
pub fn watched() -> *mut IpynbTab {
    WATCHED.get()
}

/// ipynb_test_watched = t
pub fn set_watched(t: *mut IpynbTab) {
    WATCHED.set(t);
}

fn text_of(p: *const c_char) -> String {
    // SAFETY: NULL or a string of GTK
    unsafe { borrowed(p) }.unwrap_or("").to_string()
}

/// The status set last, its error known by now (set after the text): logged
fn flush_status() {
    let Some(status) = STATUS.take() else { return };
    let t = WATCHED.get();
    // SAFETY: the watched tab is live while its status is logged
    let error = unsafe { g::gtk_widget_has_css_class((*t).status.get(), c"ipynb-error".as_ptr()) };
    CALLS.with_borrow_mut(|c| c.push_str(&format!("{status},{error}) ")));
}

/// ipynb_test_log(): one call logged
pub fn log(text: &str) {
    flush_status();
    CALLS.with_borrow_mut(|c| {
        c.push_str(text);
        c.push(' ');
    });
}

/// The effects of the tab's functions since the last time, logged
fn log_effects() {
    let t = WATCHED.get();
    if t.is_null() {
        return;
    }
    flush_status();
    // SAFETY: the watched tab is live; its widgets are GTK's
    unsafe {
        go::g_signal_handlers_block_matched((*t).status.get().cast(), go::G_SIGNAL_MATCH_DATA, 0, 0, null_mut(), null_mut(), t.cast());
        g::gtk_label_set_text((*t).status.get().cast(), c"".as_ptr());
        go::g_signal_handlers_unblock_matched((*t).status.get().cast(), go::G_SIGNAL_MATCH_DATA, 0, 0, null_mut(), null_mut(), t.cast());
        let views = (*t).views.get();
        let first = if (*views).len > 0 { *(*views).pdata } else { null_mut() };
        let rebuilt = first != go::g_object_get_data((*t).cells_box.get().cast(), c"ipynb-test-first-view".as_ptr());
        // (built again for real: the count set with it, not logged)
        if *g::gtk_label_get_text((*t).info.get().cast()) != 0 && !(rebuilt && (*t).rebuild_source.get() == 0) {
            log("info");
        }
        g::gtk_label_set_text((*t).info.get().cast(), c"".as_ptr());
        if (*t).rebuild_source.get() != 0 || rebuilt {
            if (*t).rebuild_source.get() != 0 {
                gl::g_source_remove((*t).rebuild_source.get());
            }
            (*t).rebuild_source.set(0);
            log(&format!("rebuild({})", (*t).focus_after.get()));
            (*t).current.set((*t).focus_after.get());
            build_cells(t);
        }
    }
}

/// The calls logged since the last time, the log emptied
pub fn take_calls() -> String {
    log_effects();
    CALLS.with_borrow_mut(|c| std::mem::take(c)).trim_end().to_string()
}

/// A status set: logged as it comes (its error once the next one comes, or
/// when the log is taken: set after the text)
unsafe extern "C" fn on_status(label: *mut go::GObject, _pspec: *mut go::GParamSpec, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    if t != WATCHED.get() {
        return;
    }
    flush_status(); // the one before
    // SAFETY: the label of the signal
    let text = text_of(unsafe { g::gtk_label_get_text(label.cast()) });
    STATUS.set(Some(format!("status({text}")));
}

unsafe extern "C" fn on_focus(focus: *mut g::GtkEventControllerFocus, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    if t != WATCHED.get() {
        return;
    }
    // SAFETY: the controller of the signal; the watched tab is live
    unsafe {
        let view = g::gtk_event_controller_get_widget(focus.cast());
        let views = (*t).views.get();
        for i in 0..(*views).len {
            if *(*views).pdata.add(i as usize) as *mut g::GtkWidget != view {
                continue;
            }
            if !NO_FOCUS.get() {
                log(&format!("focus({i},{})", (*t).extending.get()));
            }
            (*t).current.set(i);
        }
    }
}

/// ipynb_test_build_cells(): the cells made again from the notebook
///
/// # Safety
/// t is a tab of tab(), GTK initialized
pub unsafe fn build_cells(t: *mut IpynbTab) {
    unsafe {
        loop {
            let c = g::gtk_widget_get_first_child((*t).cells_box.get());
            if c.is_null() {
                break;
            }
            g::gtk_box_remove((*t).cells_box.get().cast(), c);
        }
        gl::g_ptr_array_set_size((*t).views.get().cast(), 0);
        for i in 0..ipynb_doc_n_cells((*t).doc.get().cast()) {
            let cell = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
            g::gtk_widget_add_css_class(cell, c"ipynb-cell".as_ptr());
            let head = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 4);
            g::gtk_box_append(cell.cast(), head);
            let view = g::gtk_text_view_new();
            let source = ipynb_doc_cell_source((*t).doc.get().cast(), i);
            g::gtk_text_buffer_set_text(g::gtk_text_view_get_buffer(view.cast()), if source.is_null() { c"".as_ptr() } else { source }, -1);
            gl::g_free(source.cast());
            let focus = g::gtk_event_controller_focus_new();
            let handler: unsafe extern "C" fn(*mut g::GtkEventControllerFocus, *mut c_void) = on_focus;
            go::g_signal_connect_data(focus.cast(), c"enter".as_ptr(), Some(std::mem::transmute::<_, unsafe extern "C" fn()>(handler)), t.cast(), None, 0);
            g::gtk_widget_add_controller(view, focus);
            g::gtk_box_append(cell.cast(), view);
            g::gtk_box_append((*t).cells_box.get().cast(), cell);
            gl::g_ptr_array_add((*t).views.get().cast(), view.cast());
        }
        let views = (*t).views.get();
        let first = if (*views).len > 0 { *(*views).pdata } else { null_mut() };
        go::g_object_set_data((*t).cells_box.get().cast(), c"ipynb-test-first-view".as_ptr(), first);
        if let Some(f) = ON_BUILD.get() {
            f(t);
        }
    }
}

/// A tab over the notebook json (None: one empty code cell), its root in a
/// window (the second value, destroyed by the caller)
///
/// # Safety
/// GTK initialized (no_display() false)
pub unsafe fn tab(json: Option<&str>) -> (*mut IpynbTab, *mut g::GtkWidget) {
    unsafe {
        let tab = std::rc::Rc::new(IpynbTab::new());
        let t = std::rc::Rc::as_ptr(&tab) as *mut IpynbTab;
        (*t).app.set(gl::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData);
        let win = g::gtk_window_new();
        (*(*t).app.get()).window = win.cast();
        (*(*t).app.get()).editor_tagbar_width = 180;
        (*t).doc.set(match json {
            Some(j) => ipynb_doc_parse(j.as_ptr().cast(), j.len(), null_mut()).cast(),
            None => {
                let d = ipynb_doc_new();
                ipynb_doc_insert_cell(d, 0, IPYNB_CELL_CODE as i32);
                d.cast()
            }
        });
        assert!(!(*t).doc.get().is_null());
        ipynb_page_new_floating(tab); // owns the tab, sets t->root
        (*t).tab_label.set(go::g_object_ref_sink(g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0).cast()).cast());
        (*t).label_text.set(g::gtk_label_new(c"Test.ipynb".as_ptr()));
        g::gtk_box_append((*t).tab_label.get().cast(), (*t).label_text.get());
        (*t).cells_box.set(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 6));
        (*t).scroll.set(g::gtk_scrolled_window_new());
        g::gtk_widget_set_vexpand((*t).scroll.get(), 1);
        g::gtk_scrolled_window_set_child((*t).scroll.get().cast(), (*t).cells_box.get());
        g::gtk_box_append((*t).root.get().cast(), (*t).scroll.get());
        (*t).kernel_button.set(go::g_object_ref_sink(g::gtk_menu_button_new().cast()).cast());
        (*t).info.set(g::gtk_label_new(c"".as_ptr()));
        (*t).status.set(g::gtk_label_new(c"".as_ptr()));
        let handler: unsafe extern "C" fn(*mut go::GObject, *mut go::GParamSpec, *mut c_void) = on_status;
        go::g_signal_connect_data((*t).status.get().cast(), c"notify::label".as_ptr(), Some(std::mem::transmute::<_, unsafe extern "C" fn()>(handler)), t.cast(), None, 0);
        g::gtk_box_append((*t).root.get().cast(), (*t).status.get());
        g::gtk_box_append((*t).root.get().cast(), (*t).info.get());
        (*t).undo_button.set(g::gtk_button_new_with_label(c"Undo".as_ptr()));
        g::gtk_widget_set_visible((*t).undo_button.get(), 0);
        g::gtk_box_append((*t).root.get().cast(), (*t).undo_button.get());
        (*t).views.set(gl::g_ptr_array_new().cast());
        (*t).running.set(gl::g_hash_table_new(None, None).cast());
        (*t).editing.set(gl::g_hash_table_new(None, None).cast());
        (*t).stale.set(gl::g_hash_table_new(None, None).cast());
        (*t).deleted.set(gl::g_ptr_array_new().cast());
        (*t).name.set(gl::g_strdup(c"Test.ipynb".as_ptr()));
        (*t).dir.set(gl::g_strdup(gl::g_get_tmp_dir()));
        WATCHED.set(t);
        build_cells(t);
        g::gtk_window_set_child(win.cast(), (*t).root.get());
        g::gtk_window_present(win.cast());
        // Shown, no cell with the focus, nothing logged
        spin(20);
        g::gtk_root_set_focus(win.cast(), null_mut());
        take_calls();
        (t, win)
    }
}

/// A notebook: a heading, a code cell with an output, a second heading, a
/// code cell without outputs
pub const IPYNB_TEST_DOC: &str = concat!(
    "{\"cells\": [{\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"# Title\\n\", \"text\"]},",
    " {\"cell_type\": \"code\", \"execution_count\": 3, \"metadata\": {}, \"outputs\": [{\"name\": \"stdout\",",
    " \"output_type\": \"stream\", \"text\": [\"hello\\n\"]}], \"source\": [\"print('hello')\"]},",
    " {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"## Part\"]},",
    " {\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [], \"source\": [\"x = 1\\n\", \"y = 2\"]}],",
    " \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}"
);

/// ipynb_test_spin(): the main loop run for ms
pub fn spin(ms: i64) {
    // SAFETY: plain GLib calls on the main thread
    unsafe {
        let end = gl::g_get_monotonic_time() + ms * 1000;
        while gl::g_get_monotonic_time() < end {
            if gl::g_main_context_iteration(null_mut(), 0) == 0 {
                gl::g_usleep(1000);
            }
        }
    }
}

/// A C string of a widget's tooltip or label, None for NULL
pub fn gtk_str<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() {
        return None;
    }
    // SAFETY: a NUL-terminated string kept by its widget
    Some(unsafe { CStr::from_ptr(p) }.to_str().expect("UTF-8"))
}
