//! code_problems, on the real diagnostics (code_diag) and editor_open_at
//! (the cursor put in the open tab of the file; the real editor notebooks
//! and Git tab): the Problems tab, movable with its layout key, goes after
//! the Git and References tabs, lists the workspace's files (a header per
//! file, its count, then its rows), sums them up, filters by severity and
//! text, opens a row; a workspace hidden keeps its tab aside and gets it
//! back; stepping moves the cursor and says the problem; close and
//! close_shown (also from an editor notebook, which then goes).

use lookin::core::app_types::app_static;
use crate::support::app::{app_new, gstr};
use crate::support::display::{no_display, window};
use crate::support::text::{cursor_offset, iter, set_text};
use crate::support::widget_tree::find;
use crate::support::{borrowed, cstr, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::code::code_diag::{code_diag_forget, code_diag_shutdown, code_diag_store};
use lookin::code::code_problems::*;
use lookin::code::lsp_protocol::LspDiagnostic;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor_notebooks::{editor_move_page_to, editor_page_is_movable, editor_page_layout_key};
use lookin::git::git_tab::{git_tab_init, git_tab_page};
use std::cell::RefCell;
use std::ffi::{CStr, c_char, c_int};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite { name: "code_problems", display: true, cases: &[("page", page)], ..Suite::BASE };

// LspSeverity (code/lsp_protocol.rs)
use lookin::code::lsp_protocol::{LSP_SEVERITY_ERROR, LSP_SEVERITY_INFO, LSP_SEVERITY_WARNING};

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
}

fn log() -> String {
    LOG.with_borrow(String::clone)
}

fn log_clear() {
    LOG.with_borrow_mut(String::clear);
}

fn on_message(_tab: &lookin::core::app_types::Tab, message: &CStr) {
    // SAFETY: a live tab; a C string
    unsafe { on_message_c(crate::support::editor::raw(_tab), message.as_ptr()) }
}

unsafe fn on_message_c(_tab: *mut EditorTab, message: *const c_char) {
    let m = borrowed(message).unwrap_or("(null)");
    LOG.with_borrow_mut(|l| l.push_str(&format!("message {m};")));
}

fn diag(line: i32, col: i32, sev: c_int, message: &str, source: Option<&str>) -> LspDiagnostic {
    LspDiagnostic { line, end_line: line, column: col, end_column: col + 1, severity: sev, message: cstr(message),
                    source: source.map(cstr) }
}

fn store(app: *mut AppData, path: &str, items: Vec<LspDiagnostic>) {
    code_diag_store(app_static(app), path.as_bytes(), None, items);
}

fn forget(app: *mut AppData, path: &str) {
    code_diag_forget(app_static(app), path.as_bytes());
}

/// The text of the labels under w, '|' between them
fn labels(s: &mut String, w: *mut GtkWidget) {
    // SAFETY: a live widget tree
    unsafe {
        if crate::support::widget_tree::is_type(w, g::gtk_label_get_type()) && g::gtk_widget_get_visible(w) != 0 {
            s.push_str(borrowed(g::gtk_label_get_text(w.cast())).unwrap_or(""));
            s.push('|');
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            labels(s, c);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

fn settle() {
    let end = Instant::now() + Duration::from_millis(150);
    while Instant::now() < end {
        crate::support::iterate(false);
    }
}

fn page_text(app: *mut AppData) -> String {
    let mut s = String::new();
    // SAFETY: the app's Problems page
    labels(&mut s, unsafe { (*app).problems_page.ptr() });
    s
}

fn assert_page(app: *mut AppData, expected: &str) {
    settle();
    assert_eq!(page_text(app), expected);
}

/// The notebook holding child as a page, or NULL
fn page_notebook(child: *mut GtkWidget) -> *mut g::GtkNotebook {
    // SAFETY: a live widget
    unsafe {
        let parent = g::gtk_widget_get_parent(child);
        let nb = if parent.is_null() { null_mut() } else { g::gtk_widget_get_ancestor(parent, g::gtk_notebook_get_type()) };
        if !nb.is_null() && g::gtk_notebook_page_num(nb.cast(), child) >= 0 {
            nb.cast()
        } else {
            null_mut()
        }
    }
}

fn cursor_line_index(b: *mut g::GtkTextBuffer) -> (i32, i32) {
    let mut at = iter();
    // SAFETY: a live buffer
    unsafe {
        g::gtk_text_buffer_get_iter_at_mark(b, &mut at, g::gtk_text_buffer_get_insert(b));
        (g::gtk_text_iter_get_line(&at), g::gtk_text_iter_get_line_index(&at))
    }
}

fn page() {
    if no_display() {
        return;
    }
    log_clear();
    let app = app_new();
    // SAFETY: the test's AppData and tab (not freed, as in C), GTK started
    unsafe {
        (*app).base_dir.set(lookin::glib::take(gstr("/p")).as_deref());
        let tab = crate::support::editor::tab_new(std::ptr::null_mut(), Some("/q/open.c"));
        (*tab).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        set_text((*tab).buffer.ptr(), "int x;\nint y\nint z\n");
        (*tab).view.set_ptr(g::gtk_text_view_new_with_buffer((*tab).buffer.ptr()));
        crate::support::editor::list_set(&(*app).editors, &[tab]);
        crate::support::app::with_notebook(app);
        let nb: *mut g::GtkNotebook = (*app).notebook.ptr().cast();
        g::gtk_notebook_append_page(nb, g::gtk_label_new(c"preview".as_ptr()), null_mut());
        git_tab_init(app_static(app)); // the real Git tab, second
        let _git_page = git_tab_page(app_static(app));
        g::gtk_notebook_append_page(nb, g::gtk_label_new(c"other".as_ptr()), null_mut());
        (*app).viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).notebook.ptr());
        g::gtk_widget_set_visible((*app).viewer_box.ptr(), 0);
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_box_append(bx.cast(), (*tab).view.ptr());
        g::gtk_box_append(bx.cast(), (*app).viewer_box.ptr());
        let win = window(bx);
        (*app).window.set_ptr(win.cast());

        store(app, "/q/open.c", vec![
            diag(1, 5, LSP_SEVERITY_ERROR, "expected ';'\r\nhere", Some("clang")),
            diag(0, 4, LSP_SEVERITY_WARNING, "unused x", None),
        ]); // open in the workspace
        store(app, "/p/sub/b.py", vec![diag(2, 0, LSP_SEVERITY_INFO, "note", Some(""))]); // under the folder
        store(app, "/z/far.c", vec![diag(0, 0, LSP_SEVERITY_ERROR, "elsewhere", None)]); // neither

        code_problems_show(app_static(app), &crate::support::editor::tab_rc(tab));
        assert!(!(*app).problems_page.ptr().is_null());
        assert_ne!(g::gtk_widget_get_visible((*app).viewer_box.ptr()), 0);
        assert_eq!(g::gtk_notebook_page_num(nb, (*app).problems_page.ptr()), 2); // after Git
        assert_eq!(g::gtk_notebook_get_current_page(nb), 2);
        assert_eq!(log(), "");
        assert_eq!(borrowed(editor_page_layout_key((*app).problems_page.ptr())), Some("problems"));
        assert_ne!(editor_page_is_movable((*app).problems_page.ptr()), 0);
        assert_page(app, concat!(
            "1 error · 1 warning · 1 info|Errors|Warnings|Info|Filter…|",
            "sub/b.py  (1)|info  note   (3:1)|",
            "open.c  (2)|warning  unused x   (1:5)|error  expected ';' here   [clang] (2:6)|"
        ));
        let list = find((*app).problems_page.ptr(), g::gtk_list_view_get_type(), 0);
        let sel = g::gtk_list_view_get_model(list.cast());
        assert_eq!(g::gtk_single_selection_get_selected(sel.cast()), 1); // the first row

        // Rows open their place (the open tab of the file: the cursor
        // there); headers nothing
        log_clear();
        glib::gobject_ffi::g_signal_emit_by_name(list.cast(), c"activate".as_ptr(), 4u32);
        assert_eq!(cursor_line_index((*tab).buffer.ptr()), (1, 5));
        assert_eq!(crate::support::editor::raw((*app).last_focused()), tab);
        let mut at = iter();
        g::gtk_text_buffer_get_start_iter((*tab).buffer.ptr(), &mut at);
        g::gtk_text_buffer_place_cursor((*tab).buffer.ptr(), &at);
        glib::gobject_ffi::g_signal_emit_by_name(list.cast(), c"activate".as_ptr(), 0u32);
        assert_eq!(cursor_offset((*tab).buffer.ptr()), 0);
        assert_eq!(log(), "");

        // Filters: the warnings off, then a text
        let warn = g::gtk_widget_get_next_sibling(find((*app).problems_page.ptr(), g::gtk_toggle_button_get_type(), 0));
        g::gtk_toggle_button_set_active(warn.cast(), 0);
        assert_page(app, concat!(
            "1 error · 1 warning · 1 info|Errors|Warnings|Info|Filter…|",
            "sub/b.py  (1)|info  note   (3:1)|open.c  (1)|error  expected ';' here   [clang] (2:6)|"
        ));
        let entry = find((*app).problems_page.ptr(), g::gtk_search_entry_get_type(), 0);
        g::gtk_editable_set_text(entry.cast(), c"CLANG".as_ptr());
        glib::gobject_ffi::g_signal_emit_by_name(entry.cast(), c"search-changed".as_ptr());
        assert_page(app, concat!(
            "1 error · 1 warning · 1 info|Errors|Warnings|Info|Filter…|",
            "open.c  (1)|error  expected ';' here   [clang] (2:6)|"
        ));
        g::gtk_editable_set_text(entry.cast(), c"".as_ptr());
        glib::gobject_ffi::g_signal_emit_by_name(entry.cast(), c"search-changed".as_ptr());
        g::gtk_toggle_button_set_active(warn.cast(), 1);

        // Another folder: what is under it
        (*app).base_dir.set(lookin::glib::take(gstr("/z")).as_deref());
        code_problems_folder_changed(app_static(app));
        assert_page(app, concat!(
            "2 errors · 1 warning|Errors|Warnings|Info|Filter…|",
            "open.c  (2)|warning  unused x   (1:5)|error  expected ';' here   [clang] (2:6)|",
            "far.c  (1)|error  elsewhere   (1:1)|"
        )); // by full path

        // Stepping: forward from the start of the tab, wrapping; nothing in
        // a clean file
        log_clear();
        assert_ne!(code_problems_step(app_static(app), &crate::support::editor::tab_rc(tab), true, Some(on_message)), false);
        assert_ne!(code_problems_step(app_static(app), &crate::support::editor::tab_rc(tab), true, Some(on_message)), false);
        assert_ne!(code_problems_step(app_static(app), &crate::support::editor::tab_rc(tab), true, Some(on_message)), false);
        assert_eq!(log(), concat!(
            "message [warning] unused x (1:5);message [error] expected ';' here (2:6);",
            "message [warning] unused x (1:5);"
        ));
        assert_eq!(cursor_offset((*tab).buffer.ptr()), 4);
        assert_ne!(code_problems_step(app_static(app), &crate::support::editor::tab_rc(tab), false, None), false);
        assert_eq!(cursor_offset((*tab).buffer.ptr()), 12);
        forget(app, "/q/open.c");
        log_clear();
        assert_eq!(code_problems_step(app_static(app), &crate::support::editor::tab_rc(tab), true, Some(on_message)), false);
        assert_eq!(log(), "message No diagnostics in this file;");
        code_problems_refresh(app_static(app));
        assert_page(app, "1 error · 0 warnings|Errors|Warnings|Info|Filter…|far.c  (1)|error  elsewhere   (1:1)|");
        forget(app, "/z/far.c");
        code_problems_refresh(app_static(app));
        assert_page(app, "No problems detected in this workspace's files|Errors|Warnings|Info|Filter…|");

        // A workspace hidden keeps the tab aside, shown puts it back
        (*app).num_workspaces.set(2);
        (*app).current_ws.set(0);
        let ws = (&mut (*app).workspaces).as_mut_ptr();
        let page = (*app).problems_page.ptr();
        code_problems_workspace_hidden(app_static(app), &*ws);
        assert!((*app).problems_page.ptr().is_null());
        assert!((*ws).problems_page.ptr() == page);
        assert_eq!(g::gtk_notebook_page_num(nb, page), -1);
        code_problems_workspace_shown(app_static(app), &*ws);
        assert!((*app).problems_page.ptr() == page);
        assert!((*ws).problems_page.ptr().is_null());
        assert_eq!(g::gtk_notebook_page_num(nb, page), 2);

        // Close it when it is the current page; not when another one is
        g::gtk_notebook_set_current_page(nb, 0);
        settle();
        assert_eq!(code_problems_close_shown(app_static(app)), 0);
        g::gtk_notebook_set_current_page(nb, g::gtk_notebook_page_num(nb, page));
        settle();
        assert_ne!(code_problems_close_shown(app_static(app)), 0);
        assert!((*app).problems_page.ptr().is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 3);
        assert_eq!(code_problems_close_shown(app_static(app)), 0);

        // Opened without being shown; closed; removed with its workspace
        assert!(!code_problems_open(app_static(app)).is_null());
        g::gtk_notebook_set_current_page(nb, 0);
        code_problems_close(app_static(app));
        assert!((*app).problems_page.ptr().is_null());
        code_problems_open(app_static(app));
        code_problems_workspace_removed(app_static(app), &*ws);
        assert!((*app).problems_page.ptr().is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 3);

        // In an editor notebook (the real editor_remove_page): closed, the
        // notebook left empty goes and the editor panel hides
        (*app).editor_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0));
        g::gtk_box_append(bx.cast(), (*app).editor_box.ptr());
        let enb = g::gtk_notebook_new();
        g::gtk_box_append((*app).editor_box.ptr().cast(), enb);
        let page = code_problems_open(app_static(app));
        editor_move_page_to(app_static(app), page.cast(), enb.cast(), -1);
        assert_eq!(page_notebook(page.cast()), enb.cast());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 3);
        code_problems_close(app_static(app));
        assert!((*app).problems_page.ptr().is_null());
        assert!(g::gtk_widget_get_first_child((*app).editor_box.ptr()).is_null());
        assert_eq!(g::gtk_widget_get_visible((*app).editor_box.ptr()), 0);
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 3);

        g::gtk_window_destroy(win.cast());
        code_diag_shutdown(app_static(app));
    }
    let _ = null::<c_char>();
}
