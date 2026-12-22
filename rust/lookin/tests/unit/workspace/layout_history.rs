//! layout_history on the real editor, terminal (VTE terminals, their
//! "shell" a fake that waits), editor_layout, layouts and workspace modules
//! (workspace_show_panels() counted through its chrome event). The first
//! entry at init, a change recorded once settled (the same arrangement not
//! twice, a tab moved to another pane a step), back and forward putting the
//! panels and the editor tabs back, what holds recording (switching
//! workspace, a held layout, a preview), flush, another workspace seeded,
//! reset, a workspace's history removed, can_go out of range, everything
//! freed. Needs a display and VTE: skipped without.

use crate::support::Suite;

#[cfg(have_vte)]
pub const SUITE: Suite = Suite {
    name: "layout_history",
    display: true,
    init: Some(vte::init),
    fini: Some(vte::fini),
    cases: &[("record_step", vte::record_step), ("held", vte::held), ("workspaces", vte::workspaces)],
};

#[cfg(not(have_vte))]
pub const SUITE: Suite = Suite {
    name: "layout_history",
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
    use crate::support::widget_tree::is_type;
    use crate::support::{iterate, setenv, tmp_dir};
    use gtk4::ffi as g;
    use gtk4::ffi::{GtkNotebook, GtkWidget};
    use lookin::core::app_events::{app_emit, app_events_free, app_events_subscribe, app_layout_hold, app_layout_release,
                                   APP_EVENT_CHROME_CHANGED, APP_EVENT_COUNT, APP_EVENT_LAYOUT_CHANGED};
    use lookin::core::app_types::{AppData, EditorTab, VirtualLayout};
    use lookin::editor::editor::{editor_free_tabs, editor_open_untitled};
    use lookin::editor::editor_defs::EDITOR_MODE_NOTEPAD;
    use lookin::editor::editor_notebooks::{editor_move_tab_to, editor_notebook_new};
    use lookin::terminal::terminal::{terminal_free, terminal_init, terminal_workspace_init, terminal_workspace_shown};
    use crate::support::dialog::app_dialog_window_overlay_new;
    use lookin::workspace::editor_layout::editor_layout_apply;
    use lookin::workspace::layout_history::*;
    use lookin::workspace::layouts::{layouts_preview_begin, layouts_preview_end};
    use std::cell::Cell;
    use std::ffi::c_int;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::ptr::null_mut;
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    static DIR: OnceLock<PathBuf> = OnceLock::new();

    thread_local! {
        static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
        static WIN: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
        static SHOWS: Cell<i32> = const { Cell::new(0) };
        static CHROME: Cell<i32> = const { Cell::new(0) };
        /// 0, or the call seen: 1 show, 2 switch
        static PERIOD: Cell<i32> = const { Cell::new(0) };
    }

    pub fn init() {
        setenv("LANGUAGE", "C");
        let dir = tmp_dir("test-layout-history-XXXXXX");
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

    // The real workspace: workspace_show_panels() seen by the chrome event
    // it emits while switching_ws is set, once per call (until an event
    // comes with switching_ws unset). workspace_switch() clears
    // game_mode_just_unlocked before its event, showing the panels does
    // not: the test keeps it set.

    fn on_any_event(a: App) {
        assert!(a.as_raw() == app());
        // SAFETY: the live AppData of the case
        if !unsafe { (*app()).switching_ws.get() } {
            PERIOD.set(0);
        }
    }

    fn on_chrome(a: App) {
        // SAFETY: as on_any_event()
        unsafe {
            on_any_event(a);
            let app = app();
            if !(*app).switching_ws.get() {
                CHROME.set(CHROME.get() + 1);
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
            PERIOD.set(kind);
        }
    }

    fn spin(ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            if !iterate(false) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn vbox() -> *mut GtkWidget {
        // SAFETY: GTK initialized
        unsafe { g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0) }
    }

    fn setup() {
        let app = app_new();
        APP.set(app);
        // SAFETY: GTK initialized; the AppData given the widgets the modules use
        unsafe {
            (*app).base_dir.set(lookin::glib::take(gstr(DIR.get().unwrap().to_str().unwrap())).as_deref());
            (*app).num_workspaces.set(2);
            (*app).default_editor_mode.set(EDITOR_MODE_NOTEPAD);
            (*app).text_view.set_ptr(g::gtk_text_view_new());
            (*app).buffer.set_ptr(gtk4::glib::gobject_ffi::g_object_ref(g::gtk_text_view_get_buffer((*app).text_view.ptr().cast()).cast()).cast());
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
            terminal_init(app_static(app), (*app).term_scroll.ptr().cast());
            for w in 0..2 {
                let ws: *mut VirtualLayout = &mut (*app).workspaces[w];
                (*ws).files_vis.set(true);
                (*ws).preview_vis.set(true);
                (*ws).right_frac.set(0.7);
                (*ws).editor_frac.set(0.5);
                (*ws).editor_dedicated.set(true);
                terminal_workspace_init(app_static(app), &*ws);
            }
            terminal_workspace_shown(app_static(app), &mut (*app).workspaces[0]);
            (*app).editor_dedicated.set(true);
            (*app).editor_notebook.set_ptr(editor_notebook_new(app_static(app)));
            g::gtk_box_append((*app).editor_box.ptr().cast(), (*app).editor_notebook.ptr());
            app_events_subscribe(app_static(app), APP_EVENT_LAYOUT_CHANGED, Some(layout_history_on_change));
            for e in 0..APP_EVENT_COUNT as c_int {
                if e != APP_EVENT_CHROME_CHANGED {
                    app_events_subscribe(app_static(app), e, Some(on_any_event));
                }
            }
            app_events_subscribe(app_static(app), APP_EVENT_CHROME_CHANGED, Some(on_chrome));
            SHOWS.set(0);
            CHROME.set(0);
            PERIOD.set(0);
            (*app).game_mode_just_unlocked.set(true);
        }
    }

    fn teardown() {
        let app = app();
        // SAFETY: the AppData and window of setup()
        unsafe {
            // A listing the real workspace started ends with the window
            if !(*app).dir_cancellable.ptr().is_null() {
                gio::ffi::g_cancellable_cancel((*app).dir_cancellable.ptr().cast());
            }
            layout_history_free(app_static(app));
            assert!(!layout_history_has_state(app_static(app)));
            assert!(!layout_history_is_made(&(*app).workspaces[0]));
            assert!(!layout_history_is_made(&(*app).workspaces[1]));
            let tabs = (*app).editors.borrow().clone();
            editor_free_tabs(app_static(app), tabs, 1);
            (*app).editors.borrow_mut().clear();
            (*app).workspaces[0].editors.borrow_mut().clear();
            g::gtk_window_destroy(WIN.get().cast());
            (*app).term_scroll.clear();
            spin(30);
            terminal_free(app_static(app));
            app_events_free(app_static(app));
            gtk4::glib::gobject_ffi::g_object_unref((*app).buffer.ptr().cast());
            // app kept: idle callbacks may still point to it
        }
    }

    /// Entries in a workspace's history (struct LayoutHistory starts with
    /// its stack)
    fn length(w: usize) -> u32 {
        // SAFETY: the live AppData
        layout_history_length(unsafe { &(*app()).workspaces[w] }).0 as u32
    }

    fn position(w: usize) -> u32 {
        // SAFETY: as length()
        layout_history_length(unsafe { &(*app()).workspaces[w] }).1 as u32
    }

    /// Wait for the debounced recording (however loaded the machine):
    /// until workspace w's history has n entries, up to 5 s
    fn wait_length(w: usize, n: u32) {
        let end = Instant::now() + Duration::from_secs(5);
        while length(w) != n && Instant::now() < end {
            if !iterate(false) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    /// Let any late recording land (a split settles its panes after the
    /// call that made it), then record what is pending: the length read
    /// next is the length of the history as it stands
    fn settle_history() {
        let end = Instant::now() + Duration::from_secs(5);
        let mut n = length(0);
        let mut stable_since = Instant::now();
        while Instant::now() < end && stable_since.elapsed() < Duration::from_millis(500) {
            if !iterate(false) {
                std::thread::sleep(Duration::from_millis(1));
            }
            if length(0) != n {
                n = length(0);
                stable_since = Instant::now();
            }
        }
        { layout_history_flush(app_static(app())) };
    }

    /// The explorer shown or hidden by hand, then the change announced
    fn toggle_files() {
        let app = app();
        // SAFETY: the live AppData
        unsafe {
            let ws = &mut (*app).workspaces[(*app).current_ws.get() as usize];
            ws.files_vis.set(!ws.files_vis.get());
            app_emit(app_static(app), APP_EVENT_LAYOUT_CHANGED);
        }
    }

    fn can_go(back: bool) -> bool {
        layout_history_can_go(app_static(app()), back as i32) != 0
    }

    fn notebook_of(tab: *mut EditorTab) -> *mut GtkWidget {
        // SAFETY: a live tab
        unsafe { g::gtk_widget_get_ancestor((*tab).container.ptr(), g::gtk_notebook_get_type()) }
    }

    fn first_child_is(t: glib::ffi::GType) -> bool {
        // SAFETY: the live AppData's box
        is_type(unsafe { g::gtk_widget_get_first_child((*app()).editor_box.ptr()) }, t)
    }

    pub fn record_step() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        // SAFETY: the AppData, widgets and tabs of the case, live until teardown()
        unsafe {
            // Not enabled before init
            toggle_files();
            spin(250);
            assert_eq!(length(0), 0);
            assert!(!can_go(true));
            toggle_files();
            layout_history_init(app_static(app));
            assert_eq!(length(0), 1);
            assert_eq!(CHROME.get(), 1);
            assert!(!(can_go(true) || can_go(false)));
            // Recorded once settled, the same arrangement not twice
            toggle_files();
            assert_eq!(length(0), 1);
            wait_length(0, 2);
            assert_eq!(length(0), 2);
            assert_eq!(CHROME.get(), 2);
            app_emit(app_static(app), APP_EVENT_LAYOUT_CHANGED);
            spin(250);
            assert_eq!(length(0), 2);
            assert_eq!(CHROME.get(), 2);
            assert!(can_go(true));
            assert!(!can_go(false));
            // An editor split is a step
            let plain = length(0);
            let enb: *mut GtkNotebook = (*app).editor_notebook.ptr().cast();
            let a = editor_open_untitled(app_static(app), enb, EDITOR_MODE_NOTEPAD);
            let b = editor_open_untitled(app_static(app), enb, EDITOR_MODE_NOTEPAD);
            app_emit(app_static(app), APP_EVENT_LAYOUT_CHANGED); // the tabs in the panel: a step
            wait_length(0, plain + 1);
            let before = length(0);
            assert_eq!(before, plain + 1);
            editor_layout_apply(app_static(app), b"H:0.500([0],[0])");
            app_emit(app_static(app), APP_EVENT_LAYOUT_CHANGED);
            wait_length(0, before + 1);
            assert_eq!(length(0), before + 1);
            assert!(first_child_is(g::gtk_paned_get_type()));
            let holder_b = notebook_of(crate::support::editor::raw(&b));
            assert!(holder_b != notebook_of(crate::support::editor::raw(&a)));
            // Back: one notebook again, the panels shown
            layout_history_back(app_static(app));
            assert_eq!(position(0), before - 1);
            assert!(first_child_is(g::gtk_notebook_get_type()));
            assert!(notebook_of(crate::support::editor::raw(&a)) == notebook_of(crate::support::editor::raw(&b)));
            assert_eq!(SHOWS.get(), 1);
            assert!(can_go(false));
            // The step back itself is not recorded
            spin(250);
            assert_eq!(length(0), before + 1);
            // Forward: split again
            layout_history_forward(app_static(app));
            assert!(first_child_is(g::gtk_paned_get_type()));
            assert_eq!(SHOWS.get(), 2);
            assert!(!can_go(false));
            layout_history_forward(app_static(app)); // at the end: nothing
            assert_eq!(SHOWS.get(), 2);
            // A tab moved to the other pane, the panel's shape the same: a step
            let left = notebook_of(crate::support::editor::raw(&a));
            settle_history();
            let without_c = length(0);
            let c = editor_open_untitled(app_static(app), left.cast(), EDITOR_MODE_NOTEPAD);
            app_emit(app_static(app), APP_EVENT_LAYOUT_CHANGED);
            wait_length(0, without_c + 1);
            settle_history();
            let with_c = length(0);
            assert_eq!(with_c, without_c + 1);
            editor_move_tab_to(app_static(app), c.as_ref().expect("a new tab"), notebook_of(crate::support::editor::raw(&b)).cast(), -1, 0);
            app_emit(app_static(app), APP_EVENT_LAYOUT_CHANGED);
            wait_length(0, with_c + 1);
            assert_eq!(length(0), with_c + 1);
            layout_history_back(app_static(app));
            // With a again, not with b (the step makes new notebooks: left is gone)
            let holder_c = notebook_of(crate::support::editor::raw(c));
            assert!(holder_c == notebook_of(crate::support::editor::raw(&a)));
            assert!(holder_c != notebook_of(crate::support::editor::raw(&b)));
            layout_history_forward(app_static(app));
            assert!(!can_go(false));
            // Back to the first: the explorer as it was
            while can_go(true) {
                layout_history_back(app_static(app));
            }
            assert_eq!(position(0), 0);
            assert!((*app).workspaces[0].files_vis.get());
            layout_history_back(app_static(app));
            assert_eq!(position(0), 0);
            // A change after stepping back drops the forward entries
            toggle_files();
            wait_length(0, 2);
            assert_eq!(length(0), 2);
            assert!(!can_go(false));
        }
        teardown();
    }

    pub fn held() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        // SAFETY: the AppData of the case, live until teardown()
        unsafe {
            layout_history_init(app_static(app));
            // Switching workspace: ignored
            (*app).switching_ws.set(true);
            toggle_files();
            spin(250);
            assert_eq!(length(0), 1);
            toggle_files(); // back as recorded
            (*app).switching_ws.set(false);
            // A held layout: recorded once released
            app_layout_hold(app_static(app));
            toggle_files();
            spin(250);
            assert_eq!(length(0), 1);
            app_layout_release(app_static(app));
            wait_length(0, 2);
            assert_eq!(length(0), 2);
            // During a preview: nothing, not even a step
            let p = layouts_preview_begin(app_static(app));
            toggle_files();
            spin(250);
            assert_eq!(length(0), 2);
            layout_history_back(app_static(app));
            assert_eq!(position(0), 1);
            layouts_preview_end(p, None);
            // Flush: a pending change recorded now; without one, nothing
            toggle_files();
            layout_history_flush(app_static(app));
            assert_eq!(length(0), 3);
            layout_history_flush(app_static(app));
            assert_eq!(length(0), 3);
            spin(250);
            assert_eq!(length(0), 3);
            // Flush while switching: the pending change dropped
            toggle_files();
            (*app).switching_ws.set(true);
            layout_history_flush(app_static(app));
            (*app).switching_ws.set(false);
            spin(250);
            assert_eq!(length(0), 3);
        }
        teardown();
    }

    pub fn workspaces() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        // SAFETY: the AppData of the case, live until teardown(); NULL is
        // allowed where passed
        unsafe {
            // Before init: nothing
            layout_history_workspace_changed(app_static(app));
            layout_history_reset_current(app_static(app));
            assert!(!layout_history_is_made(&(*app).workspaces[0]));
            layout_history_init(app_static(app));
            toggle_files();
            wait_length(0, 2);
            assert_eq!(length(0), 2);
            // Another workspace: seeded once
            (*app).current_ws.set(1);
            terminal_workspace_shown(app_static(app), &mut (*app).workspaces[1]);
            let c = CHROME.get();
            layout_history_workspace_changed(app_static(app));
            assert_eq!(length(1), 1);
            assert_eq!(CHROME.get(), c + 1);
            toggle_files();
            wait_length(1, 2);
            layout_history_workspace_changed(app_static(app));
            assert_eq!(length(1), 2);
            // Reset: one entry
            layout_history_reset_current(app_static(app));
            assert_eq!(length(1), 1);
            assert_eq!(length(0), 2);
            // Removed: freed; NULL ignored
            layout_history_workspace_removed(&mut (*app).workspaces[1]);
            assert!(!layout_history_is_made(&(*app).workspaces[1]));
            layout_history_workspace_removed(&mut (*app).workspaces[1]);
            // can_go out of range or NULL
            (*app).current_ws.set(2);
            assert!(!can_go(true));
            (*app).current_ws.set(-1);
            assert!(!can_go(true));
            layout_history_back(app_static(app));
            (*app).current_ws.set(0);
            assert!(can_go(true));
        }
        teardown();
    }
}
