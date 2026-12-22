//! layout_switcher on the real editor, terminal (VTE terminals, their
//! "shell" a fake that waits), editor_layout, layout_store, layouts and
//! workspace modules (workspace_switch() and workspace_show_panels()
//! counted through their chrome event). Without the top-bar button shown,
//! the Edit Layouts dialog; the rows (current, default, saved, Auto with
//! open files, the presets), the first selected; Alt+L or a second show
//! selecting the next (wrapping); a selected row previewed after the delay
//! and put back on Escape; a row activated applied; Ctrl+Q quitting; Edit
//! Layouts… opening the dialog once closed; NULL and a workspace out of
//! range ignored. Needs a display and VTE: skipped without.

use crate::support::Suite;

#[cfg(have_vte)]
pub const SUITE: Suite = Suite {
    name: "layout_switcher",
    display: true,
    init: Some(vte::init),
    fini: Some(vte::fini),
    cases: &[
        ("no_button", vte::no_button),
        ("rows_next", vte::rows_next),
        ("auto_row", vte::auto_row),
        ("preview_escape", vte::preview_escape),
        ("activate_quit_edit", vte::activate_quit_edit),
        ("pointer", vte::pointer),
    ],
};

#[cfg(not(have_vte))]
pub const SUITE: Suite = Suite {
    name: "layout_switcher",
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
    use crate::support::{borrowed, iterate, setenv, tmp_dir};
    use glib::ffi::{gboolean, gpointer, GType};
    use glib::gobject_ffi as go;
    use gtk4::ffi as g;
    use gtk4::ffi::{GtkListBox, GtkWidget};
    use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_CHROME_CHANGED, APP_EVENT_COUNT, APP_EVENT_QUIT};
    use lookin::core::app_types::{AppData, VirtualLayout};
    use lookin::editor::editor::{editor_free_tabs, editor_open_untitled};
    use lookin::editor::editor_defs::EDITOR_MODE_NOTEPAD;
    use lookin::editor::editor_notebooks::editor_notebook_new;
    use lookin::explorer::explorer_tree::{explorer_tree_get_widget, explorer_tree_new};
    use lookin::terminal::terminal::{terminal_free, terminal_init, terminal_workspace_init, terminal_workspace_shown};
    use lookin::widgets::dialog::app_dialog_is_open;
    use crate::support::dialog::{app_dialog_dismiss_top, app_dialog_window_overlay_new};
    use lookin::workspace::editor_layout::editor_layout_file_count;
    use lookin::workspace::layout_store::layout_store_default_path;
    use lookin::workspace::layout_switcher::layout_switcher_show;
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
        static SWITCHES: Cell<i32> = const { Cell::new(0) };
        static QUITS: Cell<i32> = const { Cell::new(0) };
        static DIALOGS: Cell<i32> = const { Cell::new(0) };
        static DISMISSER: Cell<u32> = const { Cell::new(0) };
        /// 0, or the call seen: 1 show, 2 switch
        static PERIOD: Cell<i32> = const { Cell::new(0) };
    }

    pub fn init() {
        setenv("LANGUAGE", "C");
        let dir = tmp_dir("test-layout-switcher-XXXXXX");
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

    fn on_quit(a: App) {
        assert!(a.as_raw() == app());
        QUITS.set(QUITS.get() + 1);
    }

    /// The Edit Layouts dialog runs its own loop: counted and dismissed
    unsafe extern "C" fn dismiss(_data: gpointer) -> gboolean {
        // SAFETY: the live test window
        unsafe {
            if app_dialog_is_open(WIN.get().cast()) != 0 {
                DIALOGS.set(DIALOGS.get() + 1);
                app_dialog_dismiss_top(WIN.get().cast());
            }
        }
        glib::ffi::GTRUE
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

    fn setup(button: bool) {
        let app = app_new();
        APP.set(app);
        // SAFETY: GTK initialized; the AppData given the widgets the modules use
        unsafe {
            (*app).base_dir.set(lookin::glib::take(gstr(DIR.get().unwrap().to_str().unwrap())).as_deref());
            (*app).num_workspaces.set(2);
            (*app).default_editor_mode.set(EDITOR_MODE_NOTEPAD);
            (*app).text_view.set_ptr(g::gtk_text_view_new());
            (*app).buffer.set_ptr(go::g_object_ref(g::gtk_text_view_get_buffer((*app).text_view.ptr().cast()).cast()).cast());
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
            let top = vbox();
            (*app).layouts_btn.set_ptr(g::gtk_button_new_with_label(c"Layouts".as_ptr()));
            g::gtk_widget_set_visible((*app).layouts_btn.ptr(), button as i32);
            g::gtk_box_append(top.cast(), (*app).layouts_btn.ptr());
            g::gtk_box_append(top.cast(), bx);
            let win = window(app_dialog_window_overlay_new(top));
            WIN.set(win);
            g::gtk_window_set_default_size(win.cast(), 900, 500);
            (*app).window.set_ptr(win.cast());
            // The explorer the real workspace lists into (outside the window)
            (*app).tree.set_ptr(explorer_tree_new().cast());
            (*app).tree_view.set_ptr(go::g_object_ref_sink(explorer_tree_get_widget((*app).tree.ptr().cast()).cast()).cast());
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
            app_events_subscribe(app_static(app), APP_EVENT_QUIT, Some(on_quit));
            for e in 0..APP_EVENT_COUNT as c_int {
                if e != APP_EVENT_CHROME_CHANGED {
                    app_events_subscribe(app_static(app), e, Some(on_any_event));
                }
            }
            app_events_subscribe(app_static(app), APP_EVENT_CHROME_CHANGED, Some(on_workspace_chrome));
            SHOWS.set(0);
            SWITCHES.set(0);
            QUITS.set(0);
            DIALOGS.set(0);
            PERIOD.set(0);
            (*app).game_mode_just_unlocked.set(true);
            DISMISSER.set(glib::ffi::g_timeout_add(20, Some(dismiss), null_mut()));
        }
        spin(50);
    }

    fn teardown() {
        let app = app();
        // SAFETY: the AppData and window of setup()
        unsafe {
            // The listing the real workspace started ends with the window
            if !(*app).dir_cancellable.ptr().is_null() {
                gio::ffi::g_cancellable_cancel((*app).dir_cancellable.ptr().cast());
            }
            spin(30);
            glib::ffi::g_source_remove(DISMISSER.get());
            let tabs = (*app).editors.borrow().clone();
            editor_free_tabs(app_static(app), tabs, 1);
            (*app).editors.borrow_mut().clear();
            (*app).workspaces[0].editors.borrow_mut().clear();
            g::gtk_window_destroy(WIN.get().cast());
            (*app).term_scroll.clear();
            spin(30);
            terminal_free(app_static(app));
            app_events_free(app_static(app));
            go::g_object_unref((*app).buffer.ptr().cast());
            // app kept: idle callbacks may still point to it
        }
    }

    fn popover() -> *mut GtkWidget {
        // SAFETY: the live button and its children
        unsafe {
            let mut c = g::gtk_widget_get_first_child((*app()).layouts_btn.ptr());
            while !c.is_null() {
                if is_type(c, g::gtk_popover_get_type()) {
                    return c;
                }
                c = g::gtk_widget_get_next_sibling(c);
            }
        }
        null_mut()
    }

    /// The switcher closed (polled: the workspace re-applied under load)
    fn wait_closed() {
        spin(30);
        for _ in 0..300 {
            if popover().is_null() {
                break;
            }
            spin(10);
        }
    }

    fn list() -> *mut GtkListBox {
        let p = popover();
        assert!(!p.is_null());
        // SAFETY: the live popover and its widgets
        unsafe {
            let mut l = g::gtk_widget_get_first_child(p);
            while !l.is_null() && !is_type(l, g::gtk_list_box_get_type()) {
                let c = g::gtk_widget_get_first_child(l);
                if c.is_null() {
                    // back up to the next branch
                    while l != p && g::gtk_widget_get_next_sibling(l).is_null() {
                        l = g::gtk_widget_get_parent(l);
                    }
                    l = if l == p { null_mut() } else { g::gtk_widget_get_next_sibling(l) };
                } else {
                    l = c;
                }
            }
            assert!(!l.is_null());
            l.cast()
        }
    }

    fn row(i: c_int) -> *mut GtkWidget {
        // SAFETY: the live list
        unsafe { g::gtk_list_box_get_row_at_index(list(), i).cast() }
    }

    fn rows() -> c_int {
        let mut n = 0;
        while !row(n).is_null() {
            n += 1;
        }
        n
    }

    fn selected() -> c_int {
        // SAFETY: the live list
        unsafe {
            let r = g::gtk_list_box_get_selected_row(list());
            if r.is_null() {
                -1
            } else {
                g::gtk_list_box_row_get_index(r)
            }
        }
    }

    fn row_title(i: c_int) -> Option<String> {
        // SAFETY: the live row and its widgets
        unsafe {
            let mut w = row(i);
            while !w.is_null() {
                if is_type(w, g::gtk_label_get_type()) {
                    return borrowed(g::gtk_label_get_text(w.cast())).map(str::to_string);
                }
                let c = g::gtk_widget_get_first_child(w);
                w = if c.is_null() { g::gtk_widget_get_next_sibling(w) } else { c };
            }
        }
        None
    }

    fn header(i: c_int) -> *mut GtkWidget {
        // SAFETY: a row of the live list
        unsafe { g::gtk_list_box_row_get_header(row(i).cast()) }
    }

    fn select(i: c_int) {
        // SAFETY: the live list
        unsafe { g::gtk_list_box_select_row(list(), row(i).cast()) };
    }

    /// The controllers of w of type t
    fn controllers(w: *mut GtkWidget, t: GType) -> Vec<*mut go::GObject> {
        let mut out = Vec::new();
        // SAFETY: a live widget; the controllers stay with it
        unsafe {
            let ctls = g::gtk_widget_observe_controllers(w);
            for i in 0..gio::ffi::g_list_model_get_n_items(ctls) {
                let c = gio::ffi::g_list_model_get_item(ctls, i) as *mut go::GObject;
                if go::g_type_check_instance_is_a(c.cast(), t) != 0 {
                    out.push(c);
                }
                go::g_object_unref(c.cast());
            }
            go::g_object_unref(ctls.cast());
        }
        out
    }

    fn key(keyval: u32, mods: u32) -> bool {
        let mut handled = false; // by any of them (the popover has its own)
        // SAFETY: the popover's key controllers; key-pressed takes (guint,
        // guint, GdkModifierType) and returns a gboolean
        unsafe {
            for c in controllers(popover(), g::gtk_event_controller_key_get_type()) {
                let mut one: gboolean = 0;
                go::g_signal_emit_by_name(c, c"key-pressed".as_ptr(), keyval, 0u32, mods, &mut one);
                handled |= one != 0;
            }
        }
        handled
    }

    fn close_switcher() {
        // SAFETY: the live popover
        unsafe { g::gtk_popover_popdown(popover().cast()) };
        wait_closed();
        assert!(popover().is_null());
    }

    fn ws() -> *mut VirtualLayout {
        // SAFETY: the live AppData
        unsafe { &mut (*app()).workspaces[(*app()).current_ws.get() as usize] }
    }

    fn files_vis() -> bool {
        // SAFETY: the live AppData
        unsafe { (*ws()).files_vis.get() }
    }

    fn write_layouts(contents: Option<&str>) {
        // SAFETY: the path handed over
        let path = PathBuf::from(layout_store_default_path().into_string().unwrap());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        match contents {
            Some(c) => std::fs::write(&path, c).unwrap(),
            None => {
                let _ = std::fs::remove_file(&path);
            }
        }
    }

    fn show() {
        // SAFETY: the live AppData
        unsafe { layout_switcher_show(app()) };
    }

    fn set_ws(i: c_int) {
        // SAFETY: the live AppData
        unsafe { (*app()).current_ws.set(i) };
    }

    fn has_focus(w: *mut GtkWidget) -> bool {
        // SAFETY: a live widget
        unsafe { g::gtk_widget_has_focus(w) != 0 }
    }

    const KEY_L_UPPER: u32 = 0x04c;
    const KEY_Q_UPPER: u32 = 0x051;
    const KEY_L: u32 = gtk4::gdk::ffi::GDK_KEY_l as u32;
    const KEY_Q: u32 = gtk4::gdk::ffi::GDK_KEY_q as u32;
    const KEY_X: u32 = gtk4::gdk::ffi::GDK_KEY_x as u32;
    const SHIFT: u32 = gtk4::gdk::ffi::GDK_SHIFT_MASK;
    const CONTROL: u32 = gtk4::gdk::ffi::GDK_CONTROL_MASK;
    const ALT: u32 = gtk4::gdk::ffi::GDK_ALT_MASK;

    pub fn no_button() {
        if no_display() {
            return;
        }
        setup(false);
        write_layouts(None);
        // SAFETY: NULL is allowed
        unsafe { layout_switcher_show(null_mut()) };
        set_ws(2);
        show();
        set_ws(-1);
        show();
        set_ws(0);
        spin(30);
        assert_eq!(DIALOGS.get(), 0);
        // Hidden button: the dialog instead of the popover
        show();
        wait_closed();
        assert!(popover().is_null());
        assert_eq!(DIALOGS.get(), 1);
        // No button at all
        // SAFETY: the live AppData
        unsafe {
            let keep = (*app()).layouts_btn.ptr();
            (*app()).layouts_btn.clear();
            show();
            spin(30);
            assert_eq!(DIALOGS.get(), 2);
            (*app()).layouts_btn.set_ptr(keep);
        }
        teardown();
    }

    pub fn rows_next() {
        if no_display() {
            return;
        }
        setup(true);
        write_layouts(Some("[Layout 1]\nName=Mine\nExplorer=false\n"));
        // A workspace out of range: nothing, even with the button shown
        set_ws(2);
        show();
        set_ws(0);
        wait_closed();
        assert!(popover().is_null());
        assert_eq!(DIALOGS.get(), 0);
        show();
        spin(30);
        assert!(!popover().is_null());
        // SAFETY: the live popover
        assert!(unsafe { g::gtk_widget_get_visible(popover()) } != 0);
        // Current, Default, Mine, then the presets Code, Terminal, Focus
        assert_eq!(rows(), 6);
        assert_eq!(row_title(0).as_deref(), Some("Current Layout"));
        assert_eq!(row_title(2).as_deref(), Some("Mine"));
        assert_eq!(row_title(5).as_deref(), Some("Focus (built-in)"));
        assert_eq!(selected(), 0);
        // The presets separated from the saved ones
        assert!(!header(3).is_null());
        assert!(header(2).is_null());
        // A second show and Alt+L: the next row, wrapping after the last
        show();
        assert_eq!(selected(), 1);
        assert!(key(KEY_L, ALT));
        assert_eq!(selected(), 2);
        assert!(key(KEY_L_UPPER, ALT));
        assert_eq!(selected(), 3);
        assert!(!key(KEY_L, ALT | SHIFT));
        assert!(!key(KEY_L, 0));
        assert!(!key(KEY_X, CONTROL));
        assert_eq!(selected(), 3);
        show();
        show();
        assert_eq!(selected(), 5);
        show();
        assert_eq!(selected(), 0);
        close_switcher();
        assert_eq!(QUITS.get(), 0);
        assert_eq!(DIALOGS.get(), 0);
        teardown();
    }

    pub fn auto_row() {
        if no_display() {
            return;
        }
        setup(true);
        write_layouts(None);
        show();
        spin(30);
        assert_eq!(rows(), 5); // no file open: no Auto
        assert_ne!(row_title(1).as_deref(), Some("Auto"));
        close_switcher();
        // (the preview notebook: closing put the editor panel back anew)
        // SAFETY: the live AppData and its preview notebook
        unsafe {
            editor_open_untitled(app_static(app()), (*app()).notebook.ptr().cast(), EDITOR_MODE_NOTEPAD);
            editor_open_untitled(app_static(app()), (*app()).notebook.ptr().cast(), EDITOR_MODE_NOTEPAD);
            spin(30);
            assert_eq!(editor_layout_file_count(app()), 2);
        }
        show();
        spin(30);
        assert_eq!(rows(), 6);
        assert_eq!(row_title(2).as_deref(), Some("Auto (built-in)"));
        assert!(!header(2).is_null());
        close_switcher();
        // A saved layout named Auto takes its place
        write_layouts(Some("[Layout 1]\nName=Auto\nExplorer=false\n"));
        show();
        spin(30);
        assert_eq!(rows(), 6);
        assert_eq!(row_title(2).as_deref(), Some("Auto"));
        assert!(header(2).is_null());
        assert!(!header(3).is_null());
        close_switcher();
        teardown();
    }

    pub fn preview_escape() {
        if no_display() {
            return;
        }
        setup(true);
        write_layouts(None);
        show();
        spin(30);
        // Focus selected: nothing before the delay, then shown in full
        select(4);
        spin(40);
        assert!(files_vis());
        let before = SHOWS.get();
        spin(200);
        assert!(!files_vis());
        assert!(SHOWS.get() > before);
        assert!(has_focus(row(4)));
        // Back to the current row: the start again
        select(0);
        spin(200);
        assert!(files_vis());
        // Moving on before the delay: only the last row previewed
        select(4);
        spin(40);
        select(2);
        spin(100);
        assert!(files_vis());
        spin(150);
        select(4);
        spin(200);
        assert!(!files_vis());
        // Away and back before the delay: the row shown is not shown again
        let before = SHOWS.get();
        select(2);
        spin(30);
        select(4);
        spin(200);
        assert_eq!(SHOWS.get(), before);
        assert!(!files_vis());
        // Escape (popdown): put back, nothing applied
        select(2);
        close_switcher();
        spin(200);
        assert!(files_vis());
        assert_eq!(SWITCHES.get(), 0);
        assert_eq!(DIALOGS.get(), 0);
        teardown();
    }

    fn activate(i: c_int) {
        // SAFETY: a row of the live list
        unsafe { go::g_signal_emit_by_name(row(i).cast(), c"activate".as_ptr()) };
    }

    pub fn activate_quit_edit() {
        if no_display() {
            return;
        }
        setup(true);
        write_layouts(None);
        // Activating a row applies it
        show();
        spin(30);
        activate(4);
        wait_closed();
        assert!(popover().is_null());
        assert!(!files_vis());
        assert_eq!(SWITCHES.get(), 1);
        // Activating the current one changes nothing
        show();
        spin(30);
        activate(0);
        wait_closed();
        assert!(popover().is_null());
        assert!(!files_vis());
        assert_eq!(SWITCHES.get(), 1);
        // Ctrl+Q (any shift): closes and quits
        show();
        spin(30);
        assert!(key(KEY_Q_UPPER, CONTROL | SHIFT));
        spin(30);
        assert_eq!(QUITS.get(), 1);
        assert!(popover().is_null());
        show();
        spin(30);
        assert!(key(KEY_Q, CONTROL));
        spin(30);
        assert_eq!(QUITS.get(), 2);
        assert_eq!(DIALOGS.get(), 0);
        // Edit Layouts…: the dialog once closed, the panels put back
        show();
        spin(30);
        select(2);
        spin(200);
        assert!(files_vis()); // Code shows the explorer
        let mut edit = null_mut();
        // SAFETY: the live popover and its widgets
        unsafe {
            let mut w = g::gtk_widget_get_first_child(g::gtk_popover_get_child(popover().cast()));
            while !w.is_null() {
                if is_type(w, g::gtk_button_get_type()) {
                    edit = w;
                }
                w = g::gtk_widget_get_next_sibling(w);
            }
            assert!(!edit.is_null());
            go::g_signal_emit_by_name(edit.cast(), c"clicked".as_ptr());
        }
        wait_closed();
        assert!(popover().is_null());
        spin(60);
        assert_eq!(DIALOGS.get(), 1);
        assert!(!files_vis());
        assert_eq!(SWITCHES.get(), 1);
        teardown();
    }

    pub fn pointer() {
        if no_display() {
            return;
        }
        setup(true);
        write_layouts(None);
        show();
        spin(60);
        let l = list();
        // SAFETY: the live list, its rows and controllers
        unsafe {
            let motion = controllers(l.cast(), g::gtk_event_controller_motion_get_type()).last().copied().unwrap_or(null_mut());
            assert!(!motion.is_null());
            let mut r: gtk4::graphene::ffi::graphene_rect_t = std::mem::zeroed();
            assert!(g::gtk_widget_compute_bounds(row(4), l.cast(), &mut r) != 0);
            let y = (r.origin.y + r.size.height / 2.0) as f64;
            // Entering over a row selects it, focuses it, previews it
            go::g_signal_emit_by_name(motion, c"enter".as_ptr(), 5.0f64, y);
            assert_eq!(selected(), 4);
            assert!(has_focus(row(4)));
            spin(200);
            assert!(!files_vis());
            // Moving within the selected row keeps the focus where it is
            g::gtk_widget_grab_focus(g::gtk_widget_get_last_child(g::gtk_popover_get_child(popover().cast())));
            go::g_signal_emit_by_name(motion, c"motion".as_ptr(), 5.0f64, y);
            assert!(!has_focus(row(4)));
            // Below the rows: nothing
            go::g_signal_emit_by_name(motion, c"motion".as_ptr(), 5.0f64, 5000.0f64);
            assert_eq!(selected(), 4);
        }
        close_switcher();
        spin(200);
        assert!(files_vis());
        teardown();
    }
}
