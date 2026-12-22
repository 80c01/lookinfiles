//! task_page: the Build page opened empty (its note), begun (inserted
//! after the result pages, in front or not, its header running with the
//! counts), its output shown in batches and cut past its limit, its
//! messages (rows: icon of the kind, text, the file relative to the folder,
//! line and column), finished (done, failed with a status, stopped, the
//! counts and the time), the header's buttons (the actions set), F8
//! without a place to go, the page closed (button, middle click, Ctrl+W
//! only when shown), the workspaces' pages put aside, back and removed;
//! calls on NULL. Needs a display: skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, owned, setenv, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkNotebook, GtkTextIter, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_types::{AppData, VirtualLayout};
use lookin::tasks::task_page::*;
use lookin::tasks::task_parse::Message;
use lookin::theme::palette::{palette_color, PAL_FG_SUBTLE};
use std::cell::RefCell;
use std::ffi::{c_int, c_uint};
use std::mem::MaybeUninit;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "task_page",
    display: true,
    cases: &[("run", run), ("workspaces", workspaces)],
    init: Some(init),
    ..Suite::BASE
};

// TaskMsgKind (task_parse.rs)
const TASK_MSG_ERROR: c_int = 0;
const TASK_MSG_WARNING: c_int = 1;
const TASK_MSG_NOTE: c_int = 2;
/// GTK_INVALID_LIST_POSITION (gtktypes.h)
const GTK_INVALID_LIST_POSITION: c_uint = u32::MAX;

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
}

fn calls() -> String {
    CALLS.with(|c| c.borrow().clone())
}

fn act_again(app: *mut AppData) {
    CALLS.with(|c| c.borrow_mut().push_str(&format!("[again {}]", !app.is_null() as i32)));
}

fn act_stop(app: *mut AppData) {
    CALLS.with(|c| c.borrow_mut().push_str(&format!("[stop {}]", !app.is_null() as i32)));
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        // SAFETY: GTK initialized
        if unsafe { gffi::g_main_context_iteration(null_mut(), 0) } == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn nth(w: *mut GtkWidget, t: glib::ffi::GType, k: &mut i32) -> *mut GtkWidget {
    // SAFETY: a live widget and its children
    unsafe {
        if gobject::g_type_check_instance_is_a(w.cast(), t) != 0 {
            let hit = *k == 0;
            *k -= 1;
            if hit {
                return w;
            }
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let found = nth(c, t, k);
            if !found.is_null() {
                return found;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn find(w: *mut GtkWidget, t: glib::ffi::GType, mut k: i32) -> *mut GtkWidget {
    nth(w, t, &mut k)
}

fn label_type() -> glib::ffi::GType {
    // SAFETY: GTK initialized
    unsafe { g::gtk_label_get_type() }
}

fn button(page: *mut GtkWidget, k: i32) -> *mut GtkWidget {
    // SAFETY: GTK initialized
    find(page, unsafe { g::gtk_button_get_type() }, k)
}

fn text_view(page: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: GTK initialized
    find(page, unsafe { g::gtk_text_view_get_type() }, 0)
}

fn list_view(page: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: GTK initialized
    find(page, unsafe { g::gtk_list_view_get_type() }, 0)
}

fn header(page: *mut GtkWidget) -> String {
    // SAFETY: the page's first label
    unsafe { borrowed(g::gtk_label_get_label(find(page, label_type(), 0).cast())) }.unwrap().to_owned()
}

fn output(page: *mut GtkWidget) -> String {
    // SAFETY: the page's text view; the text owned
    unsafe {
        let buf = g::gtk_text_view_get_buffer(text_view(page).cast());
        let mut a = MaybeUninit::<GtkTextIter>::uninit();
        let mut b = MaybeUninit::<GtkTextIter>::uninit();
        g::gtk_text_buffer_get_bounds(buf, a.as_mut_ptr(), b.as_mut_ptr());
        owned(g::gtk_text_buffer_get_text(buf, a.as_ptr(), b.as_ptr(), 1)).unwrap()
    }
}

fn rows(page: *mut GtkWidget) -> c_uint {
    // SAFETY: the page's list view
    unsafe { gio::g_list_model_get_n_items(g::gtk_list_view_get_model(list_view(page).cast()).cast()) }
}

/// fmt with %s for the subtle colour (each one)
fn sub(fmt: &str) -> String {
    fmt.replace("%s", palette_color(PAL_FG_SUBTLE as c_int).as_str())
}

#[track_caller]
fn assert_header(page: *mut GtkWidget, fmt: &str) {
    assert_eq!(header(page), sub(fmt));
}

fn has_markup(w: *mut GtkWidget, fmt: &str) -> bool {
    has_label(w, &sub(fmt))
}

fn has_label(w: *mut GtkWidget, text: &str) -> bool {
    // SAFETY: a live widget and its children
    unsafe {
        if gobject::g_type_check_instance_is_a(w.cast(), label_type()) != 0 && borrowed(g::gtk_label_get_label(w.cast())) == Some(text) {
            return true;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            if has_label(c, text) {
                return true;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    false
}

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
    #[allow(dead_code)]
    refs: *mut GtkWidget,
}

fn world_new() -> World {
    CALLS.with(|c| c.borrow_mut().clear());
    // SAFETY: a zeroed AppData (as g_new0), set up as the C test does
    let w = unsafe {
        let app = crate::support::app::app_new();
        let win = g::gtk_window_new();
        (*app).window.set_ptr(win.cast());
        g::gtk_window_set_default_size(win.cast(), 800, 600);
        crate::support::app::with_notebook(app);
        let nb: *mut GtkNotebook = (*app).notebook.ptr().cast();
        for _ in 0..4 {
            g::gtk_notebook_append_page(nb, g::gtk_label_new(c"p".as_ptr()), g::gtk_label_new(c"t".as_ptr()));
        }
        let refs = g::gtk_notebook_get_nth_page(nb, 2);
        (*app).refs_page.set_ptr(refs);
        (*app).num_workspaces.set(2);
        g::gtk_window_set_child(win.cast(), (*app).notebook.ptr());
        g::gtk_window_present(win.cast());
        World { app, win, refs }
    };
    spin(50);
    w
}

fn world_free(w: &World) {
    // SAFETY: the world's window
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(30);
}

fn tooltip(w: *mut GtkWidget) -> Option<String> {
    // SAFETY: a live widget
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)) }.map(str::to_owned)
}

fn sensitive(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_sensitive(w) != 0 }
}

fn clicked(w: *mut GtkWidget) {
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(w.cast(), c"clicked".as_ptr()) };
}

/// The page of a raw pointer (NULL: None), a plain reference
fn page_of(page: *mut GtkWidget) -> Option<gtk4::Widget> {
    // SAFETY: NULL or a live page (not floating: in its notebook)
    (!page.is_null()).then(|| unsafe { glib::translate::from_glib_none(page) })
}

/// The page begun, a new reference (NULL: none)
fn begin(app: *mut AppData, label: Option<&str>, dir: &str, front: bool) -> *mut GtkWidget {
    task_page_begin(app, label.map(str::as_bytes), dir.as_bytes(), front)
        .map_or(null_mut(), glib::translate::IntoGlibPtr::into_glib_ptr)
}

/// The page opened (NULL: none), held by its notebook
fn open(app: *mut AppData) -> *mut GtkWidget {
    task_page_open(app).map_or(null_mut(), |p| glib::object::ObjectType::as_ptr(&p))
}

fn present(page: *mut GtkWidget) {
    if let Some(page) = page_of(page) {
        task_page_present(&page);
    }
}

fn append(page: *mut GtkWidget, text: Option<&str>) {
    if let (Some(page), Some(text)) = (page_of(page), text) {
        task_page_append_output(&page, text.as_bytes());
    }
}

type Msg = Message;

fn msg(kind: c_int, file: Option<&str>, line: c_int, column: c_int, text: &str, output_line: u32) -> Msg {
    Message { kind, file: file.map(|f| f.as_bytes().to_vec()), line, column, text: text.as_bytes().to_vec(), output_line }
}

fn add(page: *mut GtkWidget, m: Option<&Msg>) {
    if let (Some(page), Some(m)) = (page_of(page), m) {
        task_page_add_message(&page, m);
    }
}

fn finish(page: *mut GtkWidget, success: bool, status: c_int, stopped: bool, usec: i64, errors: c_uint, warnings: c_uint) {
    if let Some(page) = page_of(page) {
        task_page_finish(&page, success, status, stopped, usec, errors, warnings);
    }
}

fn step(app: *mut AppData, forward: bool) -> bool {
    // SAFETY: the world's AppData
    unsafe { task_page_step(app, forward as gffi::gboolean) != 0 }
}

fn unref(w: *mut GtkWidget) {
    // SAFETY: a reference the call gave
    unsafe { gobject::g_object_unref(w.cast()) };
}

fn insert_line(buf: *mut g::GtkTextBuffer) -> c_int {
    // SAFETY: a live buffer
    unsafe {
        let mut at = MaybeUninit::<GtkTextIter>::uninit();
        g::gtk_text_buffer_get_iter_at_mark(buf, at.as_mut_ptr(), g::gtk_text_buffer_get_insert(buf));
        g::gtk_text_iter_get_line(at.as_ptr())
    }
}

fn close_shown(app: *mut AppData) -> bool {
    // SAFETY: NULL or the world's AppData
    unsafe { task_page_close_shown(app) != 0 }
}

fn middle_release(label: *mut GtkWidget) {
    // SAFETY: the label's controllers (kept by it); released (gint,
    // gdouble, gdouble)
    unsafe {
        let ctrls = g::gtk_widget_observe_controllers(label);
        for i in 0..gio::g_list_model_get_n_items(ctrls) {
            let c = gio::g_list_model_get_item(ctrls, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0
                && g::gtk_gesture_single_get_button(c.cast()) == gdk::GDK_BUTTON_MIDDLE as c_uint
            {
                gobject::g_signal_emit_by_name(c.cast(), c"released".as_ptr(), 1 as c_int, 2.0f64, 2.0f64);
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(ctrls.cast());
    }
}

fn run() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY (the calls of the case): the world's AppData and widgets
    unsafe {
        let nb: *mut GtkNotebook = (*app).notebook.ptr().cast();
        task_page_set_actions(Some(act_again), Some(act_stop));
        // Opened empty
        let mut page = open(app);
        assert!(!page.is_null());
        assert!(page == (*app).build_page.ptr());
        assert!(g::gtk_widget_has_css_class(page, c"task-build".as_ptr()) != 0);
        assert_eq!(g::gtk_notebook_page_num(nb, page), 3); // after the references
        assert_eq!(g::gtk_notebook_get_current_page(nb), 0);
        assert!(g::gtk_notebook_get_tab_reorderable(nb, page) != 0);
        assert!(g::gtk_notebook_get_tab_detachable(nb, page) != 0);
        assert!(has_label(g::gtk_notebook_get_tab_label(nb, page), "Build"));
        assert_header(page, "<span foreground=\"%s\">No task run yet — press F7 to build the project</span>");
        assert!(open(app) == page);
        let again = button(page, 0);
        let stop = button(page, 1);
        let close = button(page, 2);
        assert_eq!(tooltip(again).as_deref(), Some("Run Again (F7)"));
        assert_eq!(tooltip(stop).as_deref(), Some("Stop (Ctrl+F7)"));
        assert_eq!(tooltip(close).as_deref(), Some("Close Build"));
        assert!(!sensitive(stop));

        // Begun in front
        let home = borrowed(gffi::g_get_home_dir()).unwrap();
        let dir = format!("{home}/proj");
        let run = begin(app, Some("make <x>"), &dir, true);
        assert!(run == page);
        assert_eq!(g::gtk_notebook_get_current_page(nb), 3);
        assert!(sensitive(stop));
        assert_header(page, "<b>make &lt;x&gt;</b>  <span foreground=\"%s\">~/proj</span>  running…");
        clicked(again);
        clicked(stop);
        assert_eq!(calls(), "[again 1][stop 1]");

        // Output: shown in a batch
        append(run, Some("one\ntwo\n"));
        append(run, None);
        assert_eq!(output(page), "");
        spin(250);
        assert_eq!(output(page), "one\ntwo\n");

        // Messages
        let file = format!("{dir}/src/a.c");
        let m = msg(TASK_MSG_ERROR, Some(&file), 3, 4, "bad <thing>", 1);
        add(run, Some(&m));
        assert_header(page, "<b>make &lt;x&gt;</b>  <span foreground=\"%s\">~/proj</span>  running… 1 error");
        let m2 = msg(TASK_MSG_WARNING, Some("/elsewhere/b.c"), 5, 0, "meh", 0);
        add(run, Some(&m2));
        add(run, Some(&m2));
        let m3 = msg(TASK_MSG_NOTE, None, 0, 0, "note", 0);
        add(run, Some(&m3));
        add(run, None);
        add(null_mut(), Some(&m3));
        assert_header(page, "<b>make &lt;x&gt;</b>  <span foreground=\"%s\">~/proj</span>  running… 1 error, 2 warnings");
        assert_eq!(rows(page), 4);
        drop(display::render(page));
        spin(50);
        assert!(has_markup(page, "bad &lt;thing&gt;  <span foreground=\"%s\">src/a.c:3:4</span>"));
        assert!(has_markup(page, "meh  <span foreground=\"%s\">/elsewhere/b.c:5</span>"));
        assert!(has_markup(page, "note  <span foreground=\"%s\"></span>"));
        // A row activated: the output line of its message (no editor: no file there)
        append(run, Some("a\nb\nc\n"));
        finish(run, true, 0, false, 0, 0, 0);
        begin(app, Some("make <x>"), &dir, false);
        unref(run);
        let buf = g::gtk_text_view_get_buffer(text_view(page).cast());
        append(run, Some("l0\nl1\nl2\n"));
        let n1 = msg(TASK_MSG_NOTE, None, 0, 0, "n1", 1);
        let n9 = msg(TASK_MSG_NOTE, None, 0, 0, "n9", 9);
        let e2 = msg(TASK_MSG_ERROR, Some("/nowhere/e.c"), 2, 0, "e", 2);
        let w0 = msg(TASK_MSG_WARNING, Some("/nowhere/w.c"), 0, 0, "w", 0);
        let nf = msg(TASK_MSG_NOTE, Some("/nowhere/n.c"), 1, 0, "nf", 0);
        add(run, Some(&n1));
        add(run, Some(&e2));
        add(run, Some(&nf));
        add(run, Some(&w0));
        add(run, Some(&n9));
        add(run, Some(&e2));
        finish(run, true, 0, false, 0, 2, 1);
        let list = list_view(page);
        let sel: *mut g::GtkSingleSelection = g::gtk_list_view_get_model(list.cast()).cast();
        gobject::g_signal_emit_by_name(list.cast(), c"activate".as_ptr(), 0 as c_uint);
        assert_eq!(insert_line(buf), 1);
        gobject::g_signal_emit_by_name(list.cast(), c"activate".as_ptr(), 4 as c_uint); // past the output: stays
        assert_eq!(insert_line(buf), 1);
        gobject::g_signal_emit_by_name(list.cast(), c"activate".as_ptr(), 1 as c_uint);
        assert_eq!(insert_line(buf), 2);
        assert_eq!(g::gtk_single_selection_get_selected(sel), GTK_INVALID_LIST_POSITION);
        // F8 and Shift+F8: the messages with a file, notes left out, round
        assert!(step(app, true));
        assert_eq!(g::gtk_single_selection_get_selected(sel), 1);
        assert!(step(app, true));
        assert_eq!(g::gtk_single_selection_get_selected(sel), 3);
        assert_eq!(insert_line(buf), 0);
        assert!(step(app, true));
        assert_eq!(g::gtk_single_selection_get_selected(sel), 5);
        assert!(step(app, true));
        assert_eq!(g::gtk_single_selection_get_selected(sel), 1);
        assert!(step(app, false));
        assert_eq!(g::gtk_single_selection_get_selected(sel), 5);
        assert!(step(app, false));
        assert_eq!(g::gtk_single_selection_get_selected(sel), 3);
        begin(app, Some("make <x>"), &dir, false);
        unref(run);
        assert!(!step(app, true));
        append(run, Some("one\ntwo\n"));
        add(run, Some(&m));
        add(run, Some(&m2));
        add(run, Some(&m2));
        add(run, Some(&m3));

        // Finished: output flushed, the counts given, the time
        append(run, Some("three\n"));
        finish(run, false, 2, false, 1500000, 1, 2);
        assert_eq!(output(page), "one\ntwo\nthree\n");
        assert!(!sensitive(stop));
        assert_header(
            page,
            "<b>make &lt;x&gt;</b>  <span foreground=\"%s\">~/proj</span>  \
             1 error, 2 warnings, failed (exit status 2) · 1.5s",
        );
        finish(run, true, 0, false, 0, 0, 0);
        assert!(header(page).ends_with("  done · 0.0s"));
        finish(run, false, -1, false, 0, 0, 0);
        assert!(header(page).ends_with("  failed · 0.0s"));
        finish(run, true, 0, true, 0, 0, 1);
        assert!(header(page).ends_with("  1 warning, stopped · 0.0s"));
        // A message after the end: the header stays
        add(run, Some(&m));
        assert!(header(page).ends_with("  1 warning, stopped · 0.0s"));

        // Begun again, behind: emptied, not in front
        g::gtk_notebook_set_current_page(nb, 0);
        let run2 = begin(app, None, "/x", false);
        assert_eq!(g::gtk_notebook_get_current_page(nb), 0);
        assert_eq!(rows(page), 0);
        assert_header(page, "<b></b>  <span foreground=\"%s\">/x</span>  running…");
        assert_eq!(output(page), "");
        // Past the limit: cut, said once
        let big = "x\n".repeat(20001);
        append(run2, Some(&big));
        append(run2, Some("more\n"));
        finish(run2, true, 0, false, 0, 0, 0);
        assert!(output(page).ends_with("x\n(the rest of the output is not shown)\n"));
        present(run2);
        assert_eq!(g::gtk_notebook_get_current_page(nb), 3);
        present(null_mut());
        // F8 over notes only: nothing
        unref(begin(app, Some("t"), "/x", false));
        add(run2, Some(&m3));
        assert!(!step(app, true));
        assert!(!step(app, false));
        unref(run2);

        // Ctrl+W: only when current
        g::gtk_notebook_set_current_page(nb, 0);
        spin(30);
        assert!(!close_shown(app));
        g::gtk_notebook_set_current_page(nb, 3);
        spin(30);
        assert!(close_shown(app));
        assert!((*app).build_page.ptr().is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 4);
        assert!(!close_shown(app));
        assert!(!step(app, true));
        // The run still writes to its page, out of the notebook
        append(run, Some("late\n"));
        finish(run, true, 0, false, 0, 0, 0);
        unref(run);

        // Ctrl+W: not when shown in another notebook (not the preview's)
        page = open(app);
        let other = g::gtk_notebook_new();
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        gobject::g_object_ref((*app).notebook.ptr().cast());
        g::gtk_window_set_child(w.win.cast(), bx);
        g::gtk_box_append(bx.cast(), (*app).notebook.ptr());
        gobject::g_object_unref((*app).notebook.ptr().cast()); // balances the reference above
        g::gtk_box_append(bx.cast(), other);
        gobject::g_object_ref(page.cast());
        g::gtk_notebook_remove_page(nb, g::gtk_notebook_page_num(nb, page));
        g::gtk_notebook_append_page(other.cast(), page, g::gtk_label_new(c"b".as_ptr()));
        gobject::g_object_unref(page.cast());
        g::gtk_notebook_set_current_page(nb, 0);
        spin(30);
        assert!(g::gtk_widget_get_mapped(page) != 0);
        assert!(!close_shown(app));
        assert!((*app).build_page.ptr() == page);
        gobject::g_object_ref(page.cast());
        g::gtk_notebook_remove_page(other.cast(), 0);
        g::gtk_notebook_append_page(nb, page, g::gtk_label_new(c"b".as_ptr()));
        gobject::g_object_unref(page.cast());
        task_page_close(app);
        assert!((*app).build_page.ptr().is_null());

        // The close button; the middle click on the tab
        page = open(app);
        clicked(button(page, 2));
        assert!((*app).build_page.ptr().is_null());
        page = open(app);
        middle_release(g::gtk_notebook_get_tab_label(nb, page));
        assert!((*app).build_page.ptr().is_null());
        task_page_close(app);
        task_page_close(null_mut());
        assert!(open(null_mut()).is_null());
    }
    world_free(&w);
}

fn ws(app: *mut AppData, i: usize) -> *mut VirtualLayout {
    // SAFETY: the world's AppData
    unsafe { &mut (&mut (*app).workspaces)[i] }
}

fn workspaces() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY (the calls of the case): the world's AppData, NULL
    unsafe {
        let nb: *mut GtkNotebook = (*app).notebook.ptr().cast();
        let mut page = open(app);
        task_page_workspace_hidden(app, ws(app, 0));
        assert!((*app).build_page.ptr().is_null());
        assert!((*ws(app, 0)).build_page.ptr() == page);
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 4);
        task_page_workspace_shown(app, ws(app, 1)); // none there
        assert!((*app).build_page.ptr().is_null());
        task_page_workspace_shown(app, ws(app, 0));
        assert!((*app).build_page.ptr() == page);
        assert!((*ws(app, 0)).build_page.ptr().is_null());
        assert_eq!(g::gtk_notebook_page_num(nb, page), 3);
        // Removed: the one shown takes its page away
        (*app).current_ws.set(1);
        task_page_workspace_removed(app, ws(app, 0));
        assert!((*app).build_page.ptr() == page);
        task_page_workspace_removed(app, ws(app, 1));
        assert!((*app).build_page.ptr().is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 4);
        page = open(app);
        let _ = page;
        task_page_workspace_hidden(app, ws(app, 0));
        task_page_workspace_removed(app, ws(app, 0));
        assert!((*ws(app, 0)).build_page.ptr().is_null());
        // Calls on NULL; no notebook
        task_page_workspace_hidden(null_mut(), ws(app, 0));
        task_page_workspace_hidden(app, null_mut());
        task_page_workspace_shown(app, null_mut());
        task_page_workspace_removed(null_mut(), null_mut());
        assert!(!close_shown(null_mut()));
        let notebook = (*app).notebook.ptr();
        (*app).notebook.clear();
        assert!(open(app).is_null());
        assert!(begin(app, Some("x"), "/x", true).is_null());
        (*app).notebook.set_ptr(notebook);
    }
    world_free(&w);
}
