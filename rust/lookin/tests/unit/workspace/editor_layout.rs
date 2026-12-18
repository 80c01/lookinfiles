//! editor_layout on the real editor modules (editor tabs, notebooks,
//! splits) and terminal panel (VTE terminals, their "shell" a fake that
//! waits): the panel's shape captured as text (files marker, terminal and
//! tool tabs, splits, "" when not dedicated), the tool pages' places, the
//! counts, the shape applied (tabs spread over the files panes by their
//! source pane, the split's share kept on the paned, a terminal from spare,
//! two views of a file in one pane: one closed), the tool pages placed in
//! the preview (its front tab kept), snapshots restored (splits, notebooks,
//! order, current pages, last focused tab) and compared (same_panes), file
//! tabs back in the pane of their rank, spare terminals taken in order.
//! Needs a display and VTE: skipped without.

use crate::support::Suite;
#[cfg(have_vte)]
use vte_cases::*;

pub const SUITE: Suite = Suite {
    name: "editor_layout",
    display: true,
    #[cfg(have_vte)]
    cases: &[
        ("capture", capture),
        ("apply", apply),
        ("two_views", two_views),
        ("place_tools", place_tools),
        ("snapshot", snapshot),
        ("ranks_spares_order", ranks_spares_order),
    ],
    #[cfg(not(have_vte))]
    cases: &[],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    crate::support::setenv("LANGUAGE", "C");
}

#[cfg(have_vte)]
mod vte_cases {
    use crate::support::display::{self, no_display};
    use crate::support::{cstr, owned, setenv, tmp_dir};
    use glib::ffi as gffi;
    use glib::gobject_ffi as gobject;
    use gtk4::ffi as g;
    use gtk4::ffi::{GtkNotebook, GtkWidget};
    use lookin::core::app_types::{AppData, EditorTab};
    use lookin::editor::editor::{editor_add_view, editor_free_tabs, editor_open_untitled};
    use lookin::editor::editor_defs::EDITOR_MODE_NOTEPAD;
    use lookin::editor::editor_notebooks::*;
    use glib::ffi::GPtrArray;
    use lookin::terminal::term_layout::terminal_detach_tab;
    use lookin::terminal::terminal::{terminal_add_tab, terminal_free, terminal_init, terminal_workspace_init};
    use lookin::widgets::dialog::app_dialog_window_overlay_new;
    use lookin::workspace::editor_layout::*;
    use std::cell::{Cell, RefCell};
    use std::ffi::{c_uint, CStr};
    use std::path::PathBuf;
    use std::ptr::{null, null_mut};
    use std::time::{Duration, Instant};

    thread_local! {
        static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
        static WIN: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
        static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    }

    fn app() -> *mut AppData {
        APP.get()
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

    fn setup() {
        let dir = tmp_dir("test-editor-layout-XXXXXX");
        let shell = dir.join("shell");
        assert!(std::fs::write(&shell, "#!/bin/sh\nexec sleep 600\n").is_ok());
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755));
        setenv("SHELL", shell.to_str().unwrap());
        let d = cstr(dir.to_str().unwrap());
        DIR.with(|x| *x.borrow_mut() = Some(dir));
        // SAFETY: a zeroed AppData (as g_new0), set up as the C test does
        unsafe {
            let app = gffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
            APP.set(app);
            (*app).base_dir = gffi::g_strdup(d.as_ptr());
            (*app).num_workspaces = 1;
            (*app).default_editor_mode = EDITOR_MODE_NOTEPAD;
            (*app).text_view = g::gtk_text_view_new();
            (*app).buffer = gobject::g_object_ref(g::gtk_text_view_get_buffer((*app).text_view.cast()).cast()).cast();
            (*app).notebook = g::gtk_notebook_new();
            g::gtk_notebook_append_page((*app).notebook.cast(), g::gtk_label_new(c"preview".as_ptr()), g::gtk_label_new(c"Preview".as_ptr()));
            (*app).viewer_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
            g::gtk_widget_set_hexpand((*app).viewer_box, 1);
            g::gtk_box_append((*app).viewer_box.cast(), (*app).notebook);
            g::gtk_box_append((*app).viewer_box.cast(), (*app).text_view);
            (*app).editor_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
            g::gtk_widget_set_hexpand((*app).editor_box, 1);
            (*app).term_scroll = g::gtk_scrolled_window_new();
            let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
            g::gtk_box_append(bx.cast(), (*app).viewer_box);
            g::gtk_box_append(bx.cast(), (*app).editor_box);
            g::gtk_box_append(bx.cast(), (*app).term_scroll);
            terminal_init(app, (*app).term_scroll);
            terminal_workspace_init(app, &mut (&mut (*app).workspaces)[0]);
            let win = display::window(app_dialog_window_overlay_new(bx));
            WIN.set(win);
            g::gtk_window_set_default_size(win.cast(), 900, 500);
            (*app).window = win.cast();
            (*app).editor_dedicated = 1;
            (*app).editor_notebook = editor_notebook_new(app);
            g::gtk_box_append((*app).editor_box.cast(), (*app).editor_notebook);
        }
    }

    fn teardown() {
        // SAFETY: the suite's AppData and window, freed here
        unsafe {
            let app = app();
            editor_free_tabs(app, (*app).editors.cast(), 1);
            (*app).editors = null_mut();
            (&mut (*app).workspaces)[0].editors = null_mut();
            g::gtk_window_destroy(WIN.get().cast());
            (*app).term_scroll = null_mut();
            spin(30);
            terminal_free(app);
            gobject::g_object_unref((*app).buffer.cast());
            gffi::g_free((*app).base_dir.cast());
            gffi::g_free(app.cast());
        }
        APP.set(null_mut());
        let dir = DIR.with(|x| x.borrow_mut().take()).unwrap();
        let status = std::process::Command::new("/bin/sh").arg("-c").arg(format!("rm -rf '{}'", dir.display())).status();
        assert!(status.is_ok_and(|s| s.success()));
    }

    fn root() -> *mut GtkNotebook {
        // SAFETY: the suite's AppData
        unsafe { (*app()).editor_notebook.cast() }
    }

    fn preview() -> *mut GtkNotebook {
        // SAFETY: the suite's AppData
        unsafe { (*app()).notebook.cast() }
    }

    fn tab_in(nb: *mut GtkNotebook) -> *mut EditorTab {
        // SAFETY: the suite's AppData, a notebook
        unsafe { editor_open_untitled(app(), nb, EDITOR_MODE_NOTEPAD) }
    }

    // The key is kept, not copied (a static string)
    fn tool_page(nb: *mut GtkNotebook, key: &'static CStr) -> *mut GtkWidget {
        // SAFETY: a notebook, a static C string
        unsafe {
            let p = g::gtk_label_new(key.as_ptr());
            editor_page_set_movable(p);
            editor_page_set_layout_key(p, key.as_ptr());
            g::gtk_notebook_append_page(nb, p, g::gtk_label_new(key.as_ptr()));
            p
        }
    }

    fn capture_of(app: *mut AppData) -> String {
        // SAFETY: NULL or the suite's AppData; the text owned
        unsafe { owned(editor_layout_capture(app)) }.unwrap()
    }

    fn capture_tools() -> String {
        // SAFETY: the suite's AppData; the text owned
        unsafe { owned(editor_layout_capture_tools(app())) }.unwrap()
    }

    #[track_caller]
    fn assert_shape(pattern: &str) {
        let got = capture_of(app());
        let (p, s) = (cstr(pattern), cstr(&got));
        // SAFETY: C strings
        if unsafe { gffi::g_regex_match_simple(p.as_ptr(), s.as_ptr(), 0, 0) } == 0 {
            panic!("capture {got}, not {pattern}");
        }
    }

    /// The notebook holding page
    fn holder(page: *mut GtkWidget) -> *mut GtkNotebook {
        // SAFETY: a live widget
        unsafe {
            let parent = g::gtk_widget_get_parent(page);
            if parent.is_null() { null_mut() } else { g::gtk_widget_get_ancestor(parent, g::gtk_notebook_get_type()).cast() }
        }
    }

    fn wanted(text: Option<&str>) -> c_uint {
        let t = text.map(cstr);
        // SAFETY: NULL or a C string
        unsafe { editor_layout_wanted_terminals(t.as_ref().map_or(null(), |t| t.as_ptr())) }
    }

    fn split(nb: *mut GtkNotebook, vertical: bool) -> *mut GtkWidget {
        // SAFETY: the suite's AppData, a notebook
        unsafe { editor_notebook_split(app(), nb, vertical as gffi::gboolean) }
    }

    fn add_terminal(nb: *mut GtkNotebook) -> *mut GtkWidget {
        // SAFETY: the suite's AppData, a notebook
        unsafe { terminal_add_tab(app(), nb.cast()) }
    }

    fn apply_text(text: &str) {
        let t = cstr(text);
        // SAFETY: the suite's AppData, a C string
        unsafe { editor_layout_apply(app(), t.as_ptr()) };
    }

    fn apply_spare(text: &str, spare: *mut GPtrArray, tools: Option<&str>) {
        let t = cstr(text);
        let o = tools.map(cstr);
        // SAFETY: the suite's AppData, C strings or NULL, NULL or an array
        unsafe { editor_layout_apply_spare(app(), t.as_ptr(), spare, o.as_ref().map_or(null(), |o| o.as_ptr())) };
    }

    unsafe extern "C" fn unref_object(p: gffi::gpointer) {
        // SAFETY: an object of the array
        unsafe { gobject::g_object_unref(p.cast()) };
    }

    fn new_spare() -> *mut GPtrArray {
        // SAFETY: an array owning its objects
        unsafe { gffi::g_ptr_array_new_with_free_func(Some(unref_object)) }
    }

    fn spare_len(a: *mut GPtrArray) -> c_uint {
        // SAFETY: a live array
        unsafe { (*a).len }
    }

    fn spare_at(a: *mut GPtrArray, i: usize) -> *mut GtkWidget {
        // SAFETY: an index of a live array
        unsafe { *(*a).pdata.add(i) as *mut GtkWidget }
    }

    fn unref(a: *mut GPtrArray) {
        // SAFETY: a live array
        unsafe { gffi::g_ptr_array_unref(a.cast()) };
    }

    fn top() -> *mut GtkWidget {
        // SAFETY: the suite's AppData
        unsafe { g::gtk_widget_get_first_child((*app()).editor_box) }
    }

    fn is_a(w: *mut GtkWidget, t: glib::ffi::GType) -> bool {
        // SAFETY: a live widget
        unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
    }

    fn file_count(app: *mut AppData) -> c_uint {
        // SAFETY: NULL or the suite's AppData
        unsafe { editor_layout_file_count(app) }
    }

    fn terminal_count(app: *mut AppData) -> c_uint {
        // SAFETY: NULL or the suite's AppData
        unsafe { editor_layout_terminal_count(app) }
    }

    pub fn capture() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        assert_eq!(capture_of(app), ""); // nothing in the panel
        tab_in(root());
        let right = split(root(), false);
        assert!(!right.is_null());
        let vte = add_terminal(root());
        assert!(!vte.is_null());
        tool_page(right.cast(), c"build");
        tab_in(right.cast());
        tool_page(preview(), c"problems");
        spin(50);
        assert_shape("^H:0\\.[0-9]{3}\\(\\[0,t\\],\\[0,o\\]\\)$");
        assert_eq!(capture_tools(), "problems=p;build=e1");
        assert_eq!(file_count(app), 2);
        assert_eq!(terminal_count(app), 1);
        assert_eq!(file_count(null_mut()), 0);
        assert_eq!(terminal_count(null_mut()), 0);
        // A canvas-like page counts as a file, a fixed page not at all
        // SAFETY: notebooks of the suite
        unsafe {
            let other = g::gtk_label_new(c"canvas".as_ptr());
            editor_page_set_movable(other);
            g::gtk_notebook_append_page(preview(), other, g::gtk_label_new(c"Canvas".as_ptr()));
            g::gtk_notebook_append_page(right.cast(), g::gtk_label_new(c"fixed".as_ptr()), g::gtk_label_new(c"Fixed".as_ptr()));
        }
        assert_eq!(file_count(app), 3);
        // SAFETY: the suite's AppData
        unsafe { (*app).editor_dedicated = 0 };
        assert_eq!(capture_of(app), "");
        assert_eq!(capture_tools(), "problems=p"); // the panel is not shown
        assert_eq!(capture_of(null_mut()), "");
        assert_eq!(wanted(Some("H:0.500([t,t],V:0.300([0,t],[o]))")), 3);
        assert_eq!(wanted(None), 0);
        assert_eq!(wanted(Some("garbage(")), 0);
        teardown();
    }

    pub fn apply() {
        if no_display() {
            return;
        }
        setup();
        let a = tab_in(root());
        let b = tab_in(root());
        let c = tab_in(root());
        let vte = add_terminal(root());
        spin(30);
        // SAFETY (the reads of the case): the suite's tabs and widgets
        unsafe {
            // Three files panes: each takes a tab (not the current one first)
            apply_text("H:0.300([0],V:0.600([0],[0,t]))");
            spin(30);
            let top = top();
            assert!(is_a(top, g::gtk_paned_get_type()));
            let frac = gobject::g_object_get_data(top.cast(), c"term-paned-frac".as_ptr()) as *const f64;
            assert!(!frac.is_null());
            assert!((*frac - 0.3).abs() < 1e-9);
            let (na, nb, nc) = ((*a).nb, (*b).nb, (*c).nb);
            assert!(na != nb && nb != nc && na != nc);
            assert!(holder(vte) == g::gtk_paned_get_end_child(g::gtk_paned_get_end_child(top.cast()).cast()).cast());
            assert_eq!(terminal_count(app()), 1);
            // Back to one pane: everything in it, the terminal stacked after the files
            apply_text("[0]");
            spin(30);
            assert!(is_a(self::top(), g::gtk_notebook_get_type()));
            assert!(holder(vte) == (*a).nb.cast());
            assert!((*a).nb == (*b).nb && (*b).nb == (*c).nb);
            assert_eq!(g::gtk_notebook_get_n_pages((*a).nb.cast()), 4);
            // A terminal tab wanted: one from spare first
            let held = terminal_detach_tab(vte);
            assert!(!held.is_null());
            let spare = new_spare();
            gffi::g_ptr_array_add(spare.cast(), held.cast());
            apply_spare("V:0.500([0],[t])", spare, None);
            spin(30);
            assert_eq!(spare_len(spare), 0);
            assert!(!holder(held).is_null());
            assert!(holder(held) != (*a).nb.cast());
            unref(spare);
            // Invalid text: nothing changes
            apply_text("garbage(");
            editor_layout_apply(null_mut(), c"[0]".as_ptr());
            assert!(is_a(self::top(), g::gtk_paned_get_type()));
        }
        teardown();
    }

    fn n_editors() -> c_uint {
        // SAFETY: the suite's AppData
        unsafe { gffi::g_list_length((*app()).editors.cast()) }
    }

    pub fn two_views() {
        if no_display() {
            return;
        }
        setup();
        let a = tab_in(root());
        let right = split(root(), false);
        // SAFETY: the suite's AppData, a tab, a notebook
        let v = unsafe { editor_add_view(app(), a, right.cast()) };
        assert!(!v.is_null());
        assert_eq!(n_editors(), 2);
        // SAFETY: the suite's AppData
        unsafe { (*app()).last_focused_editor = v };
        // With spare (a preview): both stay
        let spare = new_spare();
        apply_spare("[0]", spare, None);
        assert_eq!(n_editors(), 2);
        unref(spare);
        // Applied: the second view of the file closes, the focus goes to the first
        apply_text("[0]");
        spin(30);
        assert_eq!(n_editors(), 1);
        // SAFETY: the suite's AppData
        assert!(unsafe { (*app()).last_focused_editor } == a);
        teardown();
    }

    fn place_tools_text(tools: Option<&str>) {
        let t = tools.map(cstr);
        // SAFETY: the suite's AppData, NULL or a C string
        unsafe { editor_layout_place_tools(app(), t.as_ref().map_or(null(), |t| t.as_ptr())) };
    }

    pub fn place_tools() {
        if no_display() {
            return;
        }
        setup();
        // SAFETY (the calls of the case): the suite's notebooks
        unsafe {
            let front = g::gtk_label_new(c"front".as_ptr());
            g::gtk_notebook_append_page(preview(), front, g::gtk_label_new(c"Front".as_ptr()));
            g::gtk_notebook_set_current_page(preview(), 1);
            tab_in(root());
            let p = tool_page(root(), c"problems");
            let q = tool_page(root(), c"build");
            place_tools_text(Some("problems=p;build=e0"));
            assert!(holder(p) == preview());
            assert!(holder(q) == root());
            assert_eq!(g::gtk_notebook_get_current_page(preview()), 1);
            assert_eq!(g::gtk_notebook_page_num(preview(), p), 2);
            // Applied with tools: the preview's tool page goes to its pane
            apply_spare("H:0.500([0],[o])", null_mut(), Some("problems=e1"));
            spin(30);
            let top = top();
            assert!(is_a(top, g::gtk_paned_get_type()));
            assert!(holder(p) == g::gtk_paned_get_end_child(top.cast()).cast());
            place_tools_text(None);
            place_tools_text(Some(""));
            assert!(holder(p) == g::gtk_paned_get_end_child(top.cast()).cast());
        }
        teardown();
    }

    fn snap() -> *mut EditorSnapshot {
        // SAFETY: the suite's AppData
        unsafe { editor_layout_snapshot(app()) }
    }

    fn same(a: *const EditorSnapshot, b: *const EditorSnapshot) -> bool {
        // SAFETY: snapshots or NULL
        unsafe { editor_snapshot_same_panes(a, b) != 0 }
    }

    fn restore(s: *const EditorSnapshot, spare: *mut GPtrArray) {
        // SAFETY: the suite's AppData, NULL or a snapshot, NULL or an array
        unsafe { editor_layout_restore(app(), s, spare) };
    }

    pub fn snapshot() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        // SAFETY (the calls of the case): the suite's AppData, tabs and
        // notebooks; the snapshots freed here
        unsafe {
            let a = tab_in(root());
            let b = tab_in(root());
            let right = split(root(), true);
            let c = tab_in(right.cast());
            let vte = add_terminal(right.cast());
            let d = tab_in(preview());
            g::gtk_notebook_set_current_page(root(), 0);
            g::gtk_notebook_set_current_page(right.cast(), 0);
            (*app).last_focused_editor = b;
            spin(30);
            let s0 = snap();
            let same_s = snap();
            assert!(same(s0, same_s));
            assert!(same(s0, s0));
            assert!(!same(s0, null()));
            // Everything in one pane, reordered
            apply_text("[0,t]");
            spin(30);
            editor_move_tab_to(app, d, root(), 0, 0);
            (*app).last_focused_editor = c;
            let s1 = snap();
            assert!(!same(s0, s1));
            // Put back as taken
            restore(s0, null_mut());
            spin(30);
            let top = top();
            assert!(is_a(top, g::gtk_paned_get_type()));
            assert_eq!(g::gtk_orientable_get_orientation(top.cast()), g::GTK_ORIENTATION_VERTICAL);
            let first: *mut GtkNotebook = g::gtk_paned_get_start_child(top.cast()).cast();
            let second: *mut GtkNotebook = g::gtk_paned_get_end_child(top.cast()).cast();
            assert!(holder((*a).container) == first && holder((*b).container) == first);
            assert_eq!(g::gtk_notebook_page_num(first, (*a).container), 0);
            assert_eq!(g::gtk_notebook_page_num(first, (*b).container), 1);
            assert_eq!(g::gtk_notebook_get_current_page(first), 0);
            assert!(holder((*c).container) == second && holder(vte) == second);
            assert!(holder((*d).container) == preview());
            assert!((*app).last_focused_editor == b);
            let s2 = snap();
            assert!(same(s0, s2));
            // A terminal not in the snapshot goes to spare with one
            let extra = add_terminal(first);
            let spare = new_spare();
            restore(s0, spare);
            assert_eq!(spare_len(spare), 1);
            assert!(spare_at(spare, 0) == extra);
            assert!(g::gtk_widget_get_parent(extra).is_null());
            unref(spare);
            restore(null(), null_mut());
            editor_snapshot_free(s0);
            editor_snapshot_free(same_s);
            editor_snapshot_free(s1);
            editor_snapshot_free(s2);
            editor_snapshot_free(null_mut());
        }
        teardown();
    }

    /// Each file tab goes back to the pane of its rank; the spare terminals
    /// are taken first to last; a snapshot puts the order of a notebook's
    /// tabs back
    pub fn ranks_spares_order() {
        if no_display() {
            return;
        }
        setup();
        // SAFETY (the calls of the case): the suite's tabs and notebooks;
        // the snapshots and arrays freed here
        unsafe {
            let a = tab_in(root());
            let right = split(root(), false);
            let b = tab_in(right.cast());
            let c = tab_in(right.cast());
            apply_text("H:0.500([0],[0])");
            spin(30);
            let top = top();
            assert!(is_a(top, g::gtk_paned_get_type()));
            let first: *mut GtkNotebook = g::gtk_paned_get_start_child(top.cast()).cast();
            let second: *mut GtkNotebook = g::gtk_paned_get_end_child(top.cast()).cast();
            assert!(holder((*a).container) == first);
            assert!(holder((*b).container) == second && holder((*c).container) == second);
            // Two terminals out of a snapshot go to spare, then come back in that order
            let s0 = snap();
            let x = add_terminal(first);
            let y = add_terminal(first);
            let spare = new_spare();
            restore(s0, spare);
            assert_eq!(spare_len(spare), 2);
            let taken = spare_at(spare, 0);
            let left = spare_at(spare, 1);
            assert!((taken == x && left == y) || (taken == y && left == x));
            apply_spare("[0,t]", spare, None);
            spin(30);
            assert_eq!(spare_len(spare), 1);
            assert!(spare_at(spare, 0) == left);
            assert!(!g::gtk_widget_get_parent(taken).is_null());
            unref(spare);
            editor_snapshot_free(s0);
            // The order of the preview's tabs put back
            let d = tab_in(preview());
            let e = tab_in(preview());
            let pv = preview();
            let pd = g::gtk_notebook_page_num(pv, (*d).container);
            let pe = g::gtk_notebook_page_num(pv, (*e).container);
            assert!(pd < pe);
            let s1 = snap();
            g::gtk_notebook_reorder_child(pv, (*e).container, 0);
            let later = g::gtk_label_new(c"later".as_ptr()); // not in the snapshot: after its pages
            g::gtk_notebook_append_page(pv, later, g::gtk_label_new(c"Later".as_ptr()));
            restore(s1, null_mut());
            spin(30);
            assert_eq!(g::gtk_notebook_page_num(pv, later), g::gtk_notebook_get_n_pages(pv) - 1);
            assert_eq!(g::gtk_notebook_page_num(pv, (*d).container), pd);
            assert_eq!(g::gtk_notebook_page_num(pv, (*e).container), pe);
            editor_snapshot_free(s1);
        }
        teardown();
    }
}
