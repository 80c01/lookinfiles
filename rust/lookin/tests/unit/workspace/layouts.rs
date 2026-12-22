//! layouts on the real editor, terminal (VTE terminals, their "shell" a
//! fake that waits), tagbar and tool tab modules and the real workspace
//! (workspace_switch() and workspace_show_panels() counted through their
//! chrome event). Its own configuration folder (layouts.ini, settings.ini).
//! The capture (the workspace's panels, the editor panel's shape, the tool
//! tabs, tagbars), the panels applied (never an empty window, NULL
//! ignored), a layout applied (dedicated panel and its splits, terminals, a
//! tool tab opened, the workspace re-applied, the tagbars saved, the
//! event), previews (put back as at the start, the tool tabs they opened
//! closed, applied at their end), the rows, titles and separators, and the
//! Edit Layouts dialog driven (save under a name, replace after the
//! confirmation, delete, the default saved and reset, apply). Needs a
//! display and VTE: skipped without.

use crate::support::Suite;

#[cfg(have_vte)]
pub const SUITE: Suite = Suite {
    name: "layouts",
    display: true,
    init: Some(vte::init),
    fini: Some(vte::fini),
    cases: &[
        ("capture_panels", vte::capture_panels),
        ("apply", vte::apply),
        ("preview", vte::preview),
        ("rows", vte::rows),
        ("dialog", vte::dialog),
    ],
};

#[cfg(not(have_vte))]
pub const SUITE: Suite = Suite {
    name: "layouts",
    display: false,
    init: Some(|| crate::support::setenv("LANGUAGE", "C")),
    ..Suite::BASE
};

#[cfg(have_vte)]
mod vte {
    use lookin::core::app_types::app_static;
    use lookin::core::app_types::App;
    use crate::support::app::{app_new, gstr};
    use crate::support::display::{no_display, window};
    use crate::support::widget_tree::{children, find, is_type};
    use crate::support::{borrowed, cstr, iterate, setenv, tmp_dir};
    use glib::ffi::{gboolean, gpointer};
    use gtk4::ffi as g;
    use gtk4::prelude::*;
    use gtk4::ffi::{GtkListBox, GtkWidget};
    use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_CHROME_CHANGED, APP_EVENT_COUNT,
                                   APP_EVENT_LAYOUT_CHANGED};
    use lookin::core::app_types::{AppData, EditorTab, VirtualLayout};
    use lookin::core::settings_store::settings_store_path;
    use lookin::editor::editor::{editor_free_tabs, editor_open_untitled};
    use lookin::editor::editor_defs::EDITOR_MODE_NOTEPAD;
    use lookin::explorer::explorer_tree::{explorer_tree_get_widget, explorer_tree_new};
    use lookin::terminal::terminal::{terminal_free, terminal_init, terminal_workspace_box, terminal_workspace_init,
                                     terminal_workspace_shown};
    use lookin::widgets::dialog::app_dialog_get_type;
    use crate::support::dialog::{app_dialog_dismiss_top, app_dialog_response, app_dialog_window_overlay_new};
    use lookin::workspace::layout_store::{layout_store_builtin_default, layout_store_default_path, SavedLayout};
    use lookin::workspace::layouts::*;
    use std::cell::{Cell, RefCell};
    use std::ffi::c_int;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::ptr::null_mut;
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};


    // AppResponse (widgets/dialog.h)
    use lookin::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_CLOSE, APP_RESPONSE_OK};

    static DIR: OnceLock<PathBuf> = OnceLock::new();

    thread_local! {
        static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
        static WIN: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
        static SWITCHES: Cell<i32> = const { Cell::new(0) };
        static SHOWS: Cell<i32> = const { Cell::new(0) };
        static CHANGED: Cell<i32> = const { Cell::new(0) };
        /// 0, or the call seen: 1 show, 2 switch
        static PERIOD: Cell<i32> = const { Cell::new(0) };
        static SCRIPT: RefCell<Vec<Answer>> = const { RefCell::new(Vec::new()) };
        static SCRIPT_AT: Cell<usize> = const { Cell::new(0) };
        static TITLES: RefCell<String> = const { RefCell::new(String::new()) };
    }

    pub fn init() {
        setenv("LANGUAGE", "C");
        let dir = tmp_dir("test-layouts-XXXXXX");
        setenv("XDG_CONFIG_HOME", dir.to_str().unwrap());
        let shell = dir.join("shell");
        std::fs::write(&shell, "#!/bin/sh\nexec sleep 600\n").unwrap();
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
        setenv("SHELL", shell.to_str().unwrap());
        DIR.set(dir).unwrap();
    }

    pub fn fini() {
        let status = std::process::Command::new("rm").arg("-rf").arg(DIR.get().unwrap()).status().unwrap();
        assert!(status.success());
    }

    fn app() -> *mut AppData {
        APP.get()
    }

    // The real workspace: workspace_switch() and workspace_show_panels()
    // seen by the chrome event each emits while switching_ws is set, one
    // per call (until an event comes with switching_ws unset; a terminal
    // spawned for the panel emits one before, the rows selected after). A
    // switch clears game_mode_just_unlocked before its event, showing the
    // panels does not: the test keeps it set.

    fn on_any_event(a: App) {
        assert!(a.as_raw() == app());
        // SAFETY: the live AppData of the case
        if !unsafe { (*app()).switching_ws.get() } {
            PERIOD.set(0);
        }
    }

    fn on_workspace_chrome(a: App) {
        // SAFETY: as on_any_event()
        unsafe {
            on_any_event(a);
            let app = app();
            if !(*app).switching_ws.get() {
                return;
            }
            let kind = if (*app).game_mode_just_unlocked.get() { 1 } else { 2 };
            (*app).game_mode_just_unlocked.set(true);
            if kind <= PERIOD.get() {
                return; // (a show seen first was the switch's)
            }
            if PERIOD.get() == 1 {
                SHOWS.set(SHOWS.get() - 1);
            }
            if kind == 1 {
                SHOWS.set(SHOWS.get() + 1);
            }
            if kind == 2 {
                SWITCHES.set(SWITCHES.get() + 1);
            }
            PERIOD.set(kind);
        }
    }

    fn on_changed(_a: App) {
        CHANGED.set(CHANGED.get() + 1);
    }

    fn spin(ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            if !iterate(false) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    /// The text of the file at path (g_malloc'd, freed), "" when unreadable
    fn vbox() -> *mut GtkWidget {
        // SAFETY: GTK initialized
        unsafe { g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0) }
    }

    fn setup() {
        let dir = DIR.get().unwrap();
        let status = std::process::Command::new("rm").arg("-rf").arg(dir.join("lookinfiles")).status().unwrap();
        assert!(status.success());
        let app = app_new();
        APP.set(app);
        // SAFETY: GTK initialized; the AppData given the widgets the modules use
        unsafe {
            (*app).base_dir.set(lookin::glib::take(gstr(dir.to_str().unwrap())).as_deref());
            (*app).num_workspaces.set(2);
            (*app).current_ws.set(1);
            (*app).default_editor_mode.set(EDITOR_MODE_NOTEPAD);
            (*app).text_view.set_ptr(g::gtk_text_view_new());
            (*app).buffer.set_ptr(glib::gobject_ffi::g_object_ref(g::gtk_text_view_get_buffer((*app).text_view.ptr().cast()).cast()).cast());
            crate::support::app::with_notebook(app);
            g::gtk_notebook_append_page((*app).notebook.ptr().cast(), g::gtk_label_new(c"preview".as_ptr()), g::gtk_label_new(c"Preview".as_ptr()));
            (*app).viewer_box.set_ptr(vbox());
            g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).notebook.ptr());
            g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).text_view.ptr());
            (*app).editor_box.set_ptr(vbox());
            g::gtk_widget_set_hexpand((*app).editor_box.ptr(), 1);
            (*app).term_scroll.set_ptr(g::gtk_scrolled_window_new());
            let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
            g::gtk_box_append(bx.cast(), (*app).viewer_box.ptr());
            g::gtk_box_append(bx.cast(), (*app).editor_box.ptr());
            g::gtk_box_append(bx.cast(), (*app).term_scroll.ptr());
            let win = window(app_dialog_window_overlay_new(bx));
            WIN.set(win);
            g::gtk_window_set_default_size(win.cast(), 900, 500);
            (*app).window.set_ptr(win.cast());
            // The explorer the real workspace lists into (outside the window)
            (*app).tree.set_ptr(explorer_tree_new().cast());
            (*app).tree_view.set_ptr(glib::gobject_ffi::g_object_ref_sink(explorer_tree_get_widget((*app).tree.ptr().cast()).cast()).cast());
            terminal_init(app_static(app), (*app).term_scroll.ptr().cast());
            for w in 0..2 {
                let ws: *mut VirtualLayout = &mut (*app).workspaces[w];
                (*ws).files_vis.set(true);
                (*ws).preview_vis.set(true);
                (*ws).right_frac.set(0.7);
                (*ws).editor_frac.set(0.5);
                terminal_workspace_init(app_static(app), &*ws);
            }
            terminal_workspace_shown(app_static(app), &mut (*app).workspaces[1]);
            app_events_subscribe(app_static(app), APP_EVENT_LAYOUT_CHANGED, Some(on_changed));
            for e in 0..APP_EVENT_COUNT as c_int {
                if e != APP_EVENT_CHROME_CHANGED {
                    app_events_subscribe(app_static(app), e, Some(on_any_event));
                }
            }
            app_events_subscribe(app_static(app), APP_EVENT_CHROME_CHANGED, Some(on_workspace_chrome));
            SWITCHES.set(0);
            SHOWS.set(0);
            CHANGED.set(0);
            PERIOD.set(0);
            (*app).game_mode_just_unlocked.set(true);
        }
    }

    fn teardown() {
        let app = app();
        // SAFETY: the AppData and window of setup()
        unsafe {
            // The listing the real workspace started ends with the window
            if !(*app).dir_cancellable.ptr().is_null() {
                gio::ffi::g_cancellable_cancel((*app).dir_cancellable.ptr().cast());
            }
            let tabs = (*app).editors.borrow().clone();
            editor_free_tabs(app_static(app), tabs, 1);
            (*app).editors.borrow_mut().clear();
            (*app).workspaces[0].editors.borrow_mut().clear();
            (*app).workspaces[1].editors.borrow_mut().clear();
            g::gtk_window_destroy(WIN.get().cast());
            (*app).term_scroll.clear();
            spin(30);
            terminal_free(app_static(app));
            app_events_free(app_static(app));
            glib::gobject_ffi::g_object_unref((*app).buffer.ptr().cast());
            // app kept: idle callbacks of the tool tabs may still point to it
        }
    }

    fn count_vte(w: *mut GtkWidget) -> u32 {
        if w.is_null() {
            return 0;
        }
        if is_type(w, crate::support::vte_terminal::terminal_type()) {
            return 1;
        }
        children(w).into_iter().map(count_vte).sum()
    }

    /// Terminals of the current workspace's terminal panel
    fn terminals() -> u32 {
        // SAFETY: the live AppData
        unsafe {
            let app = app();
            count_vte(terminal_workspace_box(&(*app).workspaces[(*app).current_ws.get() as usize]).cast())
        }
    }

    fn s(c: &std::ffi::CStr) -> Option<&str> {
        c.to_str().ok()
    }

    fn c(s: &str) -> std::ffi::CString {
        std::ffi::CString::new(s).unwrap()
    }

    pub fn capture_panels() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        // SAFETY: the AppData and layout of the case
        unsafe {
            let ws: *mut VirtualLayout = &mut (*app).workspaces[1];
            (*ws).files_vis.set(false);
            (*ws).term_vis.set(true);
            (*ws).right_orient.set(g::GTK_ORIENTATION_VERTICAL);
            (*ws).main_frac.set(0.25);
            (*ws).right_frac.set(0.4);
            (*ws).editor_first.set(true);
            (*app).settings_update(|s| s.tagbar = 1);
            (*app).editor_tagbar_width.set(-3);
            let mut l = layouts_capture(app_static(app), b"Mine");
            assert_eq!(CHANGED.get(), 1);
            let lf = &mut l;
            assert_eq!(s(&lf.name), Some("Mine"));
            assert!(lf.files_vis == 0);
            assert!(lf.preview_vis != 0 && lf.term_vis != 0 && lf.stacked != 0 && lf.editor_left != 0);
            assert!(lf.editor_dedicated == 0);
            assert_eq!(lf.main_frac, 0.25);
            assert_eq!(lf.right_frac, 0.4);
            assert_eq!(s(&lf.editor_splits), Some(""));
            assert!(lf.tagbars != 0 && lf.editor_tagbar != 0 && lf.editor_tagbar_as_is != 0);
            assert_eq!(lf.tagbar_width, 0);
            // Panels only: never an empty window
            lf.files_vis = 0;
            lf.preview_vis = 0;
            lf.term_vis = 0;
            lf.stacked = 0;
            lf.main_frac = 0.5;
            layouts_apply_panels(app_static(app), Some(&l));
            assert!((*ws).preview_vis.get());
            assert!(!((*ws).files_vis.get() || (*ws).term_vis.get()));
            assert_eq!((*ws).right_orient.get(), g::GTK_ORIENTATION_HORIZONTAL);
            assert_eq!((*ws).main_frac.get(), 0.5);
            assert_eq!(SHOWS.get(), 1);
            assert_eq!(SWITCHES.get(), 0);
            layouts_apply_panels(app_static(app), None);
            assert_eq!(SHOWS.get(), 1);
            // With the dedicated editor panel, the window is not empty
            (*app).editor_dedicated.set(true);
            layouts_apply_panels(app_static(app), Some(&l));
            assert!((*ws).editor_dedicated.get());
            assert!(!(*ws).preview_vis.get());
        }
        teardown();
    }

    fn notebook_of(w: *mut GtkWidget) -> *mut GtkWidget {
        // SAFETY: a live widget
        unsafe { g::gtk_widget_get_ancestor(w, g::gtk_notebook_get_type()) }
    }

    pub fn apply() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        // SAFETY: the AppData, tabs and layout of the case
        unsafe {
            let a: *mut EditorTab = crate::support::editor::raw(editor_open_untitled(app_static(app), (*app).notebook.ptr().cast(), EDITOR_MODE_NOTEPAD));
            let b: *mut EditorTab = crate::support::editor::raw(editor_open_untitled(app_static(app), (*app).notebook.ptr().cast(), EDITOR_MODE_NOTEPAD));
            let mut l = SavedLayout::new(b"X");
            let lf = &mut l;
            lf.files_vis = 1;
            lf.term_vis = 1;
            lf.editor_dedicated = 1;
            lf.editor_splits = c("H:0.300([0],[0])");
            lf.terminals = c("H:0.500(T,T)");
            lf.tool_tabs = c("problems=e1");
            lf.tagbars = 1;
            lf.preview_tagbar = 1;
            lf.editor_tagbar = 1; // shown: the preference becomes TRUE
            layouts_apply(app_static(app), &l);
            spin(30);
            assert_eq!(SWITCHES.get(), 1);
            assert!(CHANGED.get() >= 1); // (editor_set_dedicated() emits it too)
            assert!((*app).editor_dedicated.get());
            assert!((*app).workspaces[1].editor_dedicated.get() && (*app).workspaces[1].term_vis.get());
            assert!(!(*app).workspaces[0].term_vis.get());
            let top = g::gtk_widget_get_first_child((*app).editor_box.ptr());
            assert!(is_type(top, g::gtk_paned_get_type()));
            let right = g::gtk_paned_get_end_child(top.cast());
            assert!(!(*app).problems_page.ptr().is_null());
            assert!(notebook_of((*app).problems_page.ptr()) == right);
            assert!(notebook_of((*a).container.ptr()) != (*app).notebook.ptr());
            assert!(notebook_of((*b).container.ptr()) != (*app).notebook.ptr());
            assert_eq!(terminals(), 2);
            let settings = std::fs::read_to_string(settings_store_path()).unwrap_or_default();
            assert!(settings.contains("[Preview]\ntagbar=true"));
            assert!(settings.contains("tagbar=true\nminimap"));
            // A layout without tagbars leaves settings.ini alone
            let path = settings_store_path();
            let _ = std::fs::remove_file(&path);
            l.tagbars = 0;
            layouts_apply(app_static(app), &l);
            assert!(!std::path::Path::new(&path).exists());
            assert_eq!(SWITCHES.get(), 2);
        }
        teardown();
    }

    pub fn preview() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        // SAFETY: the AppData and layout of the case
        unsafe {
            assert!(!layouts_preview_active());
            let mut p = layouts_preview_begin(app_static(app));
            assert!(layouts_preview_active());
            let mut l = SavedLayout::new(b"P");
            l.term_vis = 1;
            l.files_vis = 0;
            l.terminals = c("T3");
            l.tool_tabs = c("build=p;problems=p");
            layouts_preview_show(&mut p, Some(&l));
            assert_eq!(SHOWS.get(), 1);
            assert_eq!(terminals(), 3);
            assert!(!(*app).build_page.ptr().is_null());
            assert!(!(*app).problems_page.ptr().is_null());
            assert!((*app).workspaces[1].term_vis.get());
            assert!(!(*app).workspaces[1].files_vis.get());
            // The start again: the tool tabs it opened close
            layouts_preview_show(&mut p, None);
            assert!((*app).build_page.ptr().is_null());
            assert!((*app).problems_page.ptr().is_null());
            assert!(!(*app).workspaces[1].term_vis.get());
            assert!((*app).workspaces[1].files_vis.get());
            assert!(!layouts_preview_end(p, None));
            assert!(!layouts_preview_active());
            assert_eq!(SWITCHES.get(), 0);
            assert_eq!(CHANGED.get(), 1); // the capture of the start
            // Ended with a layout: applied
            let mut p = layouts_preview_begin(app_static(app));
            layouts_preview_show(&mut p, Some(&l));
            assert!(layouts_preview_end(p, Some(&l)));
            assert!(!layouts_preview_active());
            assert_eq!(SWITCHES.get(), 1);
            assert_eq!(CHANGED.get(), 3);
            assert_eq!(terminals(), 3);
            assert!(!(*app).build_page.ptr().is_null());
        }
        teardown();
    }

    fn row_at(list: *mut GtkWidget, i: c_int) -> *mut g::GtkListBoxRow {
        // SAFETY: a live list box
        unsafe { g::gtk_list_box_get_row_at_index(list.cast(), i) }
    }

    fn header(list: *mut GtkWidget, i: c_int) -> *mut GtkWidget {
        // SAFETY: a row of a live list box
        unsafe { g::gtk_list_box_row_get_header(row_at(list, i)) }
    }

    fn label(w: *mut GtkWidget) -> Option<String> {
        // SAFETY: a label
        unsafe { borrowed(g::gtk_label_get_text(w.cast())).map(str::to_string) }
    }

    fn has_class(w: *mut GtkWidget, c: &std::ffi::CStr) -> bool {
        // SAFETY: a live widget, a C string
        unsafe { g::gtk_widget_has_css_class(w, c.as_ptr()) != 0 }
    }

    pub fn rows() {
        if no_display() {
            return;
        }
        // SAFETY: the layout and widgets of the case
        unsafe {
            let mut def = layout_store_builtin_default();
            assert_eq!(layouts_default_title(&def), "Default — new workspaces (built-in)");
            def.term_vis = 1;
            assert_eq!(layouts_default_title(&def), "Default — new workspaces");
            assert_eq!(layouts_preset_title(&def), "Default (built-in)");
            let list = g::gtk_list_box_new();
            for _ in 0..3 {
                let row_obj = layouts_row_new("Name", &def);
                let row = row_obj.upcast_ref::<gtk4::Widget>().as_ptr();
                assert!(has_class(row, c"layout-row"));
                let name = g::gtk_widget_get_first_child(row);
                let summary = g::gtk_widget_get_next_sibling(name);
                assert_eq!(label(name).as_deref(), Some("Name"));
                assert!(has_class(name, c"layout-name"));
                let s = String::from_utf8(def.summary()).ok();
                assert_eq!(label(summary), s);
                assert!(has_class(summary, c"dim-label"));
                assert!(has_class(summary, c"layout-summary"));
                g::gtk_list_box_append(list.cast(), row);
            }
            let w = window(list);
            let lb: *mut GtkListBox = list.cast();
            let lb_obj: gtk4::ListBox = gtk4::glib::translate::from_glib_none(lb);
            layouts_list_separate_at(&lb_obj, 2);
            spin(30);
            assert!(header(list, 0).is_null());
            assert!(header(list, 1).is_null());
            assert!(is_type(header(list, 2), g::gtk_separator_get_type()));
            // The first row never gets one, -1 removes them
            layouts_list_separate_at(&lb_obj, 0);
            spin(30);
            for i in 0..3 {
                assert!(header(list, i).is_null());
            }
            layouts_list_separate_at(&lb_obj, 1);
            spin(30);
            assert!(!header(list, 1).is_null());
            layouts_list_separate_at(&lb_obj, -1);
            g::gtk_list_box_invalidate_headers(lb);
            spin(30);
            g::gtk_window_destroy(w.cast());
        }
    }

    // ---- the dialog --------------------------------------------------------

    #[derive(Clone, Copy)]
    struct Answer {
        /// row to select in the list, -1: keep
        row: c_int,
        /// response given
        response: c_int,
        /// typed in the entry first (None: none)
        text: Option<&'static str>,
    }

    const fn ans(row: c_int, response: c_int, text: Option<&'static str>) -> Answer {
        Answer { row, response, text }
    }

    /// The last visible dialog of the window, depth first
    fn find_dialog() -> *mut GtkWidget {
        fn walk(w: *mut GtkWidget, found: &mut *mut GtkWidget) {
            if w.is_null() {
                return;
            }
            // SAFETY: a live widget
            if is_type(w, app_dialog_get_type()) && unsafe { g::gtk_widget_get_visible(w) } != 0 {
                *found = w;
            }
            for c in children(w) {
                walk(c, found);
            }
        }
        let mut found = null_mut();
        // SAFETY: the live test window
        walk(unsafe { g::gtk_window_get_child(WIN.get().cast()) }, &mut found);
        found
    }

    unsafe extern "C" fn drive(_data: gpointer) -> gboolean {
        let dialog = find_dialog();
        if dialog.is_null() {
            return glib::ffi::GTRUE;
        }
        // SAFETY: a live dialog and its widgets; the test window
        unsafe {
            let title = find(dialog, g::gtk_label_get_type(), 0);
            TITLES.with_borrow_mut(|t| t.push_str(&format!("{}|", label(title).unwrap_or_default())));
            let at = SCRIPT_AT.get();
            let a = SCRIPT.with_borrow(|s| s.get(at).copied());
            SCRIPT_AT.set(at + 1);
            let Some(a) = a else {
                app_dialog_dismiss_top(WIN.get().cast());
                return glib::ffi::GTRUE;
            };
            let list = find(dialog, g::gtk_list_box_get_type(), 0);
            if !list.is_null() && a.row >= 0 {
                g::gtk_list_box_select_row(list.cast(), row_at(list, a.row));
            }
            let entry = find(dialog, g::gtk_entry_get_type(), 0);
            if let (false, Some(t)) = (entry.is_null(), a.text) {
                let t = cstr(t);
                g::gtk_editable_set_text(entry.cast(), t.as_ptr());
            }
            app_dialog_response(dialog.cast(), a.response);
        }
        glib::ffi::GTRUE
    }

    fn run_dialog(answers: &[Answer]) {
        SCRIPT.set(answers.to_vec());
        SCRIPT_AT.set(0);
        TITLES.with_borrow_mut(String::clear);
        // SAFETY: the live AppData; the source removed before return
        unsafe {
            let id = glib::ffi::g_timeout_add(20, Some(drive), null_mut());
            layouts_show_dialog(app_static(app()));
            glib::ffi::g_source_remove(id);
        }
    }

    fn titles() -> String {
        TITLES.with_borrow(|t| t.clone())
    }

    const SAVE: c_int = 1;
    const DELETE: c_int = 2;

    pub fn dialog() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        // SAFETY: the AppData of the case
        unsafe {
            let path = layout_store_default_path().into_string().unwrap();
            let text = || std::fs::read_to_string(&path).unwrap_or_default();
            (*app).workspaces[1].term_vis.set(true); // not the built-in default
            // Save Current… on the default's row: "Default" suggested,
            // replaced after the confirmation (Cancel first, then Replace)
            run_dialog(&[
                ans(0, SAVE, None),
                ans(-1, APP_RESPONSE_OK, None),
                ans(-1, APP_RESPONSE_CANCEL, None),
                ans(-1, APP_RESPONSE_OK, Some("default")),
                ans(-1, APP_RESPONSE_OK, None),
                ans(-1, APP_RESPONSE_CLOSE, None),
            ]);
            assert_eq!(
                titles(),
                "Workspace Layouts|Save Layout|Replace Default Layout|Save Layout|Replace Default Layout|Workspace Layouts|"
            );
            assert!(text().contains("[Default]\n"));
            // A new name (blank names asked again), then the same name: replaced
            run_dialog(&[
                ans(1, SAVE, None),
                ans(-1, APP_RESPONSE_OK, Some("  ")),
                ans(-1, APP_RESPONSE_OK, Some(" Mine ")),
                ans(-1, SAVE, None),
                ans(-1, APP_RESPONSE_OK, Some("Mine")),
                ans(-1, APP_RESPONSE_OK, None),
                ans(-1, APP_RESPONSE_CLOSE, None),
            ]);
            assert_eq!(
                titles(),
                "Workspace Layouts|Save Layout|Save Layout|Workspace Layouts|Save Layout|Replace Layout|Workspace Layouts|"
            );
            assert!(text().contains("Name=Mine\n"));
            // A preset's name: confirmed as the built-in replaced
            run_dialog(&[
                ans(-1, SAVE, None),
                ans(-1, APP_RESPONSE_OK, Some("Code")),
                ans(-1, APP_RESPONSE_OK, None),
                ans(-1, APP_RESPONSE_CLOSE, None),
            ]);
            assert_eq!(titles(), "Workspace Layouts|Save Layout|Replace Layout|Workspace Layouts|");
            assert!(text().contains("Name=Code\n"));
            // Delete Mine (row 1) after its confirmation; Reset the default
            run_dialog(&[
                ans(1, DELETE, None),
                ans(-1, APP_RESPONSE_OK, None),
                ans(0, DELETE, None),
                ans(-1, APP_RESPONSE_OK, None),
                ans(-1, APP_RESPONSE_CLOSE, None),
            ]);
            assert_eq!(titles(), "Workspace Layouts|Delete Layout|Workspace Layouts|Reset Default Layout|Workspace Layouts|");
            let t = text();
            assert!(!t.contains("Name=Mine\n"));
            assert!(!t.contains("[Default]"));
            assert!(t.contains("Name=Code\n"));
            // Apply a preset (the last row: Focus, preview only)
            assert_eq!(SWITCHES.get(), 0);
            run_dialog(&[ans(3, APP_RESPONSE_OK, None)]);
            assert_eq!(SWITCHES.get(), 1);
            assert!(!(*app).workspaces[1].files_vis.get());
            assert!((*app).workspaces[1].preview_vis.get());
            // Dismissed, NULL, out of range: nothing
            run_dialog(&[]);
            (*app).current_ws.set(2);
            layouts_show_dialog(app_static(app));
            (*app).current_ws.set(1);
            assert_eq!(SWITCHES.get(), 1);
        }
        teardown();
    }
}
