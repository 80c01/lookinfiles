//! terminal on real VTE terminals, their shell a fake that sets the title
//! to "in <folder>", logs the lines it reads and exits on "exit N", ssh a
//! fake in PATH: terminal_open() (a tab titled by the shell, a pane below),
//! a command that exits closing its tab and the panel, a missing program
//! kept open failed until Enter, text typed once the shell runs, a remote
//! shell (its cd, its label, an SSH failure kept with a notice), tabs added
//! to / moved into another notebook, a workspace hidden and shown with its
//! terminal tabs of the preview notebook, removed, terminal_forget(),
//! step_tab, the theme refreshed, a pane of a hidden workspace closed.
//! Needs a display and VTE: skipped without (the built-in terminal lacks
//! the VTE calls read here, as the C test did).

use crate::support::Suite;

#[cfg(all(have_vte, not(have_builtin_term)))]
pub const SUITE: Suite = Suite {
    name: "terminal",
    display: true,
    init: Some(init),
    cases: &[
        ("open", t::open),
        ("close", t::close),
        ("command", t::command),
        ("typed_remote", t::typed_remote),
        ("tabs_workspaces", t::tabs_workspaces),
        ("hidden_close", t::hidden_close),
    ],
    ..Suite::BASE
};

#[cfg(not(all(have_vte, not(have_builtin_term))))]
pub const SUITE: Suite = Suite { name: "terminal", display: true, init: Some(init), ..Suite::BASE };

fn init() {
    crate::support::setenv("LANGUAGE", "C");
}

#[cfg(all(have_vte, not(have_builtin_term)))]
mod t {
    use lookin::core::app_types::app_static;
    use lookin::core::app_types::App;
    use crate::support::display::{no_display, window};
    use crate::support::{cstr, owned, setenv, tmp_dir, unsetenv};
    use glib::ffi as gl;
    use glib::gobject_ffi as go;
    use gtk4::gdk::ffi as gd;
    use gtk4::ffi as g;
    use lookin::core::app_events::{app_events_free, app_events_subscribe, app_notice_get, APP_EVENT_LAYOUT_CHANGED,
                                   APP_EVENT_LAYOUT_REBUILT};
    use lookin::core::app_types::AppData;
    use lookin::explorer::remote_store::{add_machine, remote_free, RemoteMachine};
    use lookin::terminal::terminal::*;
    use lookin::theme::palette::{palette_reset, palette_set, PAL_BG_TERMINAL};
    use std::cell::Cell;
    use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
    use std::path::{Path, PathBuf};
    use std::ptr::null_mut;
    use std::time::{Duration, Instant};

    // VteFormat of vte/vte.h
    const VTE_FORMAT_TEXT: c_int = 1;
    // Group name of the terminal notebooks (terminal/terminal.rs)
    const TERM_TABS_GROUP: &str = "term-tabs";

    extern "C" {
        fn vte_terminal_feed_child(t: *mut c_void, text: *const c_char, length: isize);
        fn vte_terminal_get_text_format(t: *mut c_void, format: c_int) -> *mut c_char;
        fn vte_get_major_version() -> c_uint;
        fn vte_get_minor_version() -> c_uint;
        fn vte_terminal_get_color_background_for_draw(t: *mut c_void, color: *mut gd::GdkRGBA);
    }

    thread_local! {
        static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
        static WIN: Cell<*mut g::GtkWidget> = const { Cell::new(null_mut()) };
        static PREVIEW: Cell<*mut g::GtkWidget> = const { Cell::new(null_mut()) };
        static DIR: std::cell::RefCell<PathBuf> = std::cell::RefCell::default();
        static LAYOUT_CHANGES: Cell<i32> = const { Cell::new(0) };
        static REBUILDS: Cell<i32> = const { Cell::new(0) };
    }

    fn app() -> *mut AppData {
        APP.get()
    }
    fn dir() -> PathBuf {
        DIR.with_borrow(|d| d.clone())
    }
    fn shell_log() -> PathBuf {
        dir().join("shell.log")
    }
    fn ssh_log() -> PathBuf {
        dir().join("ssh.log")
    }

    fn spin(ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            // SAFETY: the default context, main thread
            if unsafe { gl::g_main_context_iteration(null_mut(), 0) } == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    /// Until cond(), at most 10 s
    fn wait_for(mut cond: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(10);
        while !cond() && Instant::now() < end {
            // SAFETY: as in spin()
            if unsafe { gl::g_main_context_iteration(null_mut(), 0) } == 0 {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        cond()
    }

    fn on_layout(_a: App) {
        LAYOUT_CHANGES.set(LAYOUT_CHANGES.get() + 1);
    }

    fn on_rebuilt(_a: App) {
        REBUILDS.set(REBUILDS.get() + 1);
    }

    fn write_script(name: &str, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        let path = dir().join(name);
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// An argv for terminal_open_command()
    fn argv(args: &[&str]) -> Vec<Vec<u8>> {
        args.iter().map(|a| a.as_bytes().to_vec()).collect()
    }

    fn s<'a>(p: *const c_char) -> Option<&'a str> {
        if p.is_null() {
            return None;
        }
        // SAFETY: a NUL-terminated string kept by its owner
        Some(unsafe { CStr::from_ptr(p) }.to_str().unwrap())
    }

    unsafe fn setup() {
        unsafe {
            // An empty notebook shown makes GTK warn about its tab bar under
            // Xvfb (GtkGizmo min height -3): warnings not fatal, criticals still
            gl::g_log_set_always_fatal(gl::G_LOG_FATAL_MASK as u32 | gl::G_LOG_LEVEL_CRITICAL);
            let d = tmp_dir("test-terminal-XXXXXX");
            DIR.with_borrow_mut(|x| *x = d.clone());
            std::fs::create_dir(d.join("bin")).unwrap();
            std::fs::create_dir(d.join("sub")).unwrap();
            write_script("bin/shell", "#!/bin/sh\n\
                                       printf '\\033]0;in %s\\007' \"$(basename \"$PWD\")\"\n\
                                       while IFS= read -r line; do\n  \
                                       echo \"$(basename \"$PWD\") $line\" >> \"$SHELL_LOG\"\n  \
                                       case \"$line\" in exit*) exit ${line#exit };; esac\n\
                                       done\n");
            write_script("bin/ssh", "#!/bin/sh\necho \"$*\" >> \"$SSH_LOG\"\nexit ${SSH_EXIT:-255}\n");
            setenv("SHELL", d.join("bin").join("shell").to_str().unwrap());
            let path = format!("{}:{}", d.join("bin").display(), std::env::var("PATH").unwrap_or_default());
            setenv("PATH", &path);
            setenv("SHELL_LOG", shell_log().to_str().unwrap());
            setenv("SSH_LOG", ssh_log().to_str().unwrap());
            setenv("LOOKINFILES_SSH_LIBSSH", "0");

            let app = crate::support::app::app_new();
            APP.set(app);
            let dc = cstr(d.to_str().unwrap());
            (*app).base_dir.set(lookin::glib::take(gl::g_strdup(dc.as_ptr())).as_deref());
            app_events_subscribe(app_static(app), APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
            app_events_subscribe(app_static(app), APP_EVENT_LAYOUT_REBUILT, Some(on_rebuilt));
            LAYOUT_CHANGES.set(0);
            REBUILDS.set(0);
            let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
            crate::support::app::with_notebook(app);
            let preview = g::gtk_text_view_new();
            PREVIEW.set(preview);
            (*app).text_view.set_ptr(preview);
            g::gtk_notebook_append_page((*app).notebook.ptr().cast(), preview, g::gtk_label_new(c"Preview".as_ptr()));
            (*app).viewer_box.set_ptr((*app).notebook.ptr());
            g::gtk_box_append(bx.cast(), (*app).notebook.ptr());
            (*app).term_scroll.set_ptr(g::gtk_scrolled_window_new());
            g::gtk_widget_set_hexpand((*app).term_scroll.ptr(), 1);
            g::gtk_widget_set_visible((*app).term_scroll.ptr(), 0);
            g::gtk_box_append(bx.cast(), (*app).term_scroll.ptr());
            terminal_init(app_static(app), (*app).term_scroll.ptr());
            (*app).num_workspaces.set(2);
            terminal_workspace_init(app_static(app), ws(0));
            terminal_workspace_init(app_static(app), ws(1));
            terminal_workspace_shown(app_static(app), ws(0));
            let win = window(bx);
            WIN.set(win);
            g::gtk_window_set_default_size(win.cast(), 800, 400);
            (*app).window.set_ptr(win.cast());
        }
    }

    /// The workspace i of the app
    unsafe fn ws(i: usize) -> &'static lookin::core::app_types::VirtualLayout {
        &app_static(app()).workspaces[i]
    }

    unsafe fn teardown() {
        unsafe {
            let app = app();
            g::gtk_window_destroy(WIN.get().cast());
            (*app).term_scroll.clear(); // the panel's "close when empty" idle comes after
            spin(30);
            terminal_free(app_static(app));
            remote_free(app_static(app));
            app_events_free(app_static(app));
            (*app).base_dir.clear();
            APP.set(null_mut());
            let cmd = format!("rm -rf '{}'", dir().display());
            assert_eq!(std::process::Command::new("sh").arg("-c").arg(cmd).status().unwrap().code(), Some(0));
        }
    }

    unsafe fn tab_text<'a>(vte: *mut g::GtkWidget) -> Option<&'a str> {
        unsafe {
            let nb = g::gtk_widget_get_ancestor(g::gtk_widget_get_parent(vte), g::gtk_notebook_get_type());
            s(g::gtk_label_get_text(g::gtk_notebook_get_tab_label(nb.cast(), vte).cast()))
        }
    }

    unsafe fn titled(vte: *mut g::GtkWidget) -> bool {
        unsafe { tab_text(vte).unwrap_or("").starts_with("in ") }
    }

    unsafe fn data(vte: *mut g::GtkWidget, key: &CStr) -> *mut c_void {
        unsafe { go::g_object_get_data(vte.cast(), key.as_ptr()) }
    }

    unsafe fn spawned(vte: *mut g::GtkWidget) -> bool {
        unsafe { !data(vte, c"lookin-term-spawned").is_null() }
    }

    unsafe fn exited(vte: *mut g::GtkWidget) -> bool {
        unsafe { !data(vte, c"lookin-term-exited").is_null() }
    }

    unsafe fn shown_text(vte: *mut g::GtkWidget) -> String {
        unsafe { owned(vte_terminal_get_text_format(vte.cast(), VTE_FORMAT_TEXT)).unwrap_or_default() }
    }

    unsafe fn shows_hint(vte: *mut g::GtkWidget) -> bool {
        unsafe { shown_text(vte).contains("Press Enter to close") }
    }

    unsafe fn pane_count() -> c_uint {
        term_all_panes(app_static(app())).len() as c_uint
    }

    unsafe fn no_terminal() -> bool {
        unsafe { pane_count() == 0 }
    }

    fn log_text(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_default()
    }

    fn log_has_lines(n: usize) -> bool {
        log_text(&shell_log()).bytes().filter(|&c| c == b'\n').count() >= n
    }

    /// The shell's VTE 0.78 title support: else the tabs keep "Terminal"
    fn titles() -> bool {
        // SAFETY: plain getters
        unsafe { vte_get_major_version() > 0 || vte_get_minor_version() >= 78 }
    }

    /// The capture key controller of a terminal (its close keys once failed)
    unsafe fn key_controller(t: *mut g::GtkWidget) -> *mut g::GtkEventController {
        unsafe {
            let mut keys: *mut g::GtkEventController = null_mut();
            let ctrls = g::gtk_widget_observe_controllers(t);
            for i in 0..gio::ffi::g_list_model_get_n_items(ctrls) {
                let ctl = gio::ffi::g_list_model_get_item(ctrls, i) as *mut g::GtkEventController;
                if go::g_type_check_instance_is_a(ctl.cast(), g::gtk_event_controller_key_get_type()) != 0
                    && g::gtk_event_controller_get_propagation_phase(ctl) == g::GTK_PHASE_CAPTURE
                {
                    keys = ctl;
                }
                go::g_object_unref(ctl.cast());
            }
            go::g_object_unref(ctrls.cast());
            assert!(!keys.is_null());
            keys
        }
    }

    unsafe fn key(keys: *mut g::GtkEventController, keyval: u32, state: gd::GdkModifierType) -> bool {
        let mut handled: gl::gboolean = 0;
        unsafe {
            go::g_signal_emit_by_name(keys.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, state,
                                      &mut handled as *mut gl::gboolean);
        }
        handled != 0
    }

    unsafe fn last_pane() -> *mut g::GtkWidget {
        term_all_panes(app_static(app())).last().map_or(null_mut(), |p| gtk4::prelude::ObjectType::as_ptr(p))
    }

    unsafe fn feed(vte: *mut g::GtkWidget, text: &str) {
        let t = cstr(text);
        unsafe { vte_terminal_feed_child(vte.cast(), t.as_ptr(), -1) };
    }

    fn base() -> String {
        dir().file_name().unwrap().to_str().unwrap().to_owned()
    }

    /// A weak pointer to w, NULL once it is finalized
    /// A weak pointer to w: a Cell, as GLib clears it behind Rust's back
    unsafe fn weak(w: *mut g::GtkWidget) -> Box<std::cell::Cell<*mut g::GtkWidget>> {
        let b = Box::new(std::cell::Cell::new(w));
        // SAFETY: the box outlives the widget's use in the case
        unsafe { go::g_object_add_weak_pointer(w.cast(), b.as_ptr().cast()) };
        b
    }

    pub fn open() {
        if no_display() {
            return;
        }
        // SAFETY: GTK initialized; the widgets and the app of the case
        unsafe {
            setup();
            let app = app();
            let sub = cstr(dir().join("sub").to_str().unwrap());
            terminal_open(app_static(app), false, Some(sub.to_bytes()));
            assert!(g::gtk_widget_get_visible((*app).term_scroll.ptr()) != 0);
            assert_eq!(REBUILDS.get(), 1);
            let a = last_pane();
            assert!(!a.is_null());
            let nb = term_notebook_of(a);
            assert!(g::gtk_notebook_get_tab_detachable(nb.cast(), a) != 0);
            assert!(g::gtk_notebook_get_tab_reorderable(nb.cast(), a) != 0);
            assert_eq!(s(g::gtk_notebook_get_group_name(nb.cast())), Some(TERM_TABS_GROUP));
            assert!(!g::gtk_notebook_get_action_widget(nb.cast(), g::GTK_PACK_END).is_null());
            assert!(wait_for(|| spawned(a)));
            if titles() {
                assert!(wait_for(|| titled(a)));
                assert_eq!(tab_text(a), Some("in sub"));
                assert_eq!(s(g::gtk_widget_get_tooltip_text(g::gtk_notebook_get_tab_label(nb.cast(), a))), Some("in sub"));
            }
            // A tab beside it (the explorer's folder), then a pane below
            terminal_open(app_static(app), false, None);
            let b = last_pane();
            assert!(term_notebook_of(b) == nb);
            assert_eq!(g::gtk_notebook_get_current_page(nb.cast()), 1);
            assert!(terminal_last_focused(app_static(app)) == b);
            assert_eq!(REBUILDS.get(), 1);
            LAYOUT_CHANGES.set(0);
            term_spawn_pane(app_static(app), 1);
            let c = last_pane();
            let paned = g::gtk_widget_get_parent(term_notebook_of(c).cast());
            assert!(go::g_type_check_instance_is_a(paned.cast(), g::gtk_paned_get_type()) != 0);
            assert_eq!(g::gtk_orientable_get_orientation(paned.cast()), g::GTK_ORIENTATION_VERTICAL);
            assert!(g::gtk_paned_get_start_child(paned.cast()) == nb.cast());
            assert_eq!(LAYOUT_CHANGES.get(), 1);
            let vis = visible_panes(app_static(app));
            assert_eq!(vis.len(), 2);
            assert!(gtk4::prelude::ObjectType::as_ptr(&vis[0]) == b);
            assert!(wait_for(|| spawned(b)));
            assert!(wait_for(|| spawned(c)));
            // No terminal focused last: a new one goes to the last pane
            terminal_forget(app_static(app), terminal_last_focused(app_static(app)));
            assert!(terminal_last_focused(app_static(app)).is_null());
            terminal_open(app_static(app), false, None);
            assert_eq!(g::gtk_notebook_get_n_pages(term_notebook_of(c).cast()), 2);
            assert_eq!(g::gtk_notebook_get_n_pages(nb.cast()), 2);
            // A line typed: the shell gets it; "exit" closes its tab, its pane
            feed(c, "hello\r");
            assert!(wait_for(|| log_has_lines(1)));
            assert_eq!(log_text(&shell_log()), format!("{} hello\n", base()));
            teardown();
        }
    }

    pub fn close() {
        if no_display() {
            return;
        }
        // SAFETY: as in open()
        unsafe {
            setup();
            let app = app();
            terminal_open(app_static(app), false, None);
            let a = last_pane();
            term_spawn_pane(app_static(app), 1);
            let b = last_pane();
            assert!(wait_for(|| spawned(a)));
            assert!(wait_for(|| spawned(b)));
            g::gtk_widget_grab_focus(b);
            spin(20);
            // "exit" in the pane below: its pane goes, the focus to the other
            feed(b, "exit 0\r");
            assert!(wait_for(|| log_has_lines(1)));
            let end = Instant::now() + Duration::from_secs(10);
            while pane_count() > 1 && Instant::now() < end {
                spin(10);
            }
            assert_eq!(pane_count(), 1);
            let bx = term_current_box(app_static(app));
            assert!(g::gtk_widget_get_first_child(bx) == term_notebook_of(a).cast());
            spin(50);
            assert!(g::gtk_widget_has_focus(a) != 0);
            // The last one: the panel closes, the preview gets the focus
            REBUILDS.set(0);
            feed(a, "exit 1\r");
            assert!(wait_for(|| no_terminal()));
            assert_eq!(g::gtk_widget_get_visible((*app).term_scroll.ptr()), 0);
            assert_eq!(REBUILDS.get(), 1);
            assert!(g::gtk_widget_has_focus(PREVIEW.get()) != 0);
            // Nothing else shown: the preview comes back
            g::gtk_widget_set_visible((*app).viewer_box.ptr(), 0);
            terminal_open(app_static(app), false, None);
            let a = last_pane();
            assert!(wait_for(|| spawned(a)));
            feed(a, "exit 0\r");
            assert!(wait_for(|| no_terminal()));
            assert!(g::gtk_widget_get_visible((*app).viewer_box.ptr()) != 0);
            teardown();
        }
    }

    pub fn command() {
        if no_display() {
            return;
        }
        // SAFETY: as in open()
        unsafe {
            setup();
            let app = app();
            // A program that ends: its tab goes
            let sub_path = dir().join("sub");
            let sub = cstr(sub_path.to_str().unwrap());
            terminal_open_command(app_static(app), &argv(&["sh", "-c", "pwd > \"$SHELL_LOG\""]), Some(sub.to_bytes()));
            assert!(wait_for(|| shell_log().exists()));
            assert!(wait_for(|| no_terminal()));
            assert_eq!(log_text(&shell_log()), format!("{}\n", sub_path.display()));
            // A missing one: kept open with the error, closed by Enter
            terminal_open_command(app_static(app), &argv(&["no-such-program-here"]), None);
            let t = last_pane();
            assert!(wait_for(|| exited(t)));
            assert!(wait_for(|| shows_hint(t)));
            let shown = shown_text(t);
            assert!(shown.contains("no-such-program-here"));
            assert!(shown.contains("[ Press Enter to close ]"));
            let mut serial: c_uint = 0;
            let notice = s(app_notice_get(app_static(app), null_mut(), &mut serial)).unwrap();
            assert!(notice.starts_with("Cannot start terminal: "), "{notice}");
            // Ctrl+Shift+V is no close key; Enter is
            g::gtk_widget_grab_focus(t);
            spin(20);
            let keys = key_controller(t);
            assert!(!key(keys, gd::GDK_KEY_a as u32, 0));
            assert_eq!(pane_count(), 1);
            assert!(!key(keys, gd::GDK_KEY_q as u32, gd::GDK_CONTROL_MASK)); // Ctrl+Q never swallowed
            assert!(key(keys, gd::GDK_KEY_Return as u32, 0));
            assert!(no_terminal());
            // Shift+Enter is no close key either; Ctrl+d is
            terminal_open_command(app_static(app), &argv(&["no-such-program-here"]), None);
            let t = last_pane();
            assert!(wait_for(|| exited(t)));
            let keys = key_controller(t);
            assert!(!key(keys, gd::GDK_KEY_Return as u32, gd::GDK_SHIFT_MASK));
            assert_eq!(pane_count(), 1);
            assert!(key(keys, gd::GDK_KEY_d as u32, gd::GDK_CONTROL_MASK));
            assert!(no_terminal());
            // NULL or empty argv: nothing
            terminal_open_command(app_static(app), &[], None);
            assert!(no_terminal());
            teardown();
        }
    }

    pub fn typed_remote() {
        if no_display() {
            return;
        }
        // SAFETY: as in open()
        unsafe {
            setup();
            let app = app();
            // Typed once the shell runs
            terminal_open_typed(app_static(app), Some(b"typed line\r"));
            let t = last_pane();
            assert!(wait_for(|| log_has_lines(1)));
            assert_eq!(log_text(&shell_log()), format!("{} typed line\n", base()));
            assert!(data(t, c"lookin-term-typed").is_null());
            terminal_open_typed(app_static(app), None);
            assert_eq!(pane_count(), 2);
            // A remote shell: ssh with a cd to its folder (~ left out of the
            // quotes), the machine's name kept; SSH failing: kept open, a notice
            let mut m = RemoteMachine::new();
            m.set_id(Some(b"m1"));
            m.set_name(Some(b"Box"));
            m.set_host(Some(b"fakehost"));
            m.set_remote_path(Some(b"~/a b"));
            let rm = add_machine(app_static(app), m);
            terminal_open_remote(app_static(app), Some(b"m1"));
            let r = last_pane();
            assert_eq!(s(data(r, c"lookin-term-remote").cast()), Some("Box"));
            assert!(wait_for(|| exited(r)));
            let text = log_text(&ssh_log());
            assert!(text.ends_with(" fakehost cd ~/'a b' 2>/dev/null; exec $SHELL -l\n"), "{text}");
            assert!(text.contains("-t"));
            assert_eq!(s(app_notice_get(app_static(app), null_mut(), null_mut())), Some("Remote terminal on Box closed (SSH error)"));
            // Unknown machine: a local shell; NULL: nothing
            terminal_open_remote(app_static(app), Some(b"nope"));
            assert!(data(last_pane(), c"lookin-term-remote").is_null());
            let n = pane_count();
            terminal_open_remote(app_static(app), None);
            assert_eq!(pane_count(), n);
            // The active machine for terminal_open(), its folder "~": no cd
            rm.borrow_mut().set_remote_path(Some(b"~"));
            let _ = std::fs::remove_file(ssh_log());
            (*app).current_remote_id.set(lookin::glib::take(gl::g_strdup(c"m1".as_ptr())).as_deref());
            terminal_open(app_static(app), false, None);
            (*app).current_remote_id.clear();
            (*app).current_remote_id.clear();
            assert!(wait_for(|| ssh_log().exists()));
            let last = last_pane();
            assert!(wait_for(|| exited(last)));
            let text = log_text(&ssh_log());
            assert!(text.ends_with(" -t fakehost\n"), "{text}");
            // ssh ending otherwise (the remote shell's own status): the pane closes
            setenv("SSH_EXIT", "1");
            terminal_open_remote(app_static(app), Some(b"m1"));
            let gone = weak(last_pane());
            assert!(wait_for(|| gone.get().is_null()));
            unsetenv("SSH_EXIT");
            teardown();
        }
    }

    pub fn tabs_workspaces() {
        if no_display() {
            return;
        }
        // SAFETY: as in open()
        unsafe {
            setup();
            let app = app();
            terminal_open(app_static(app), false, None);
            let a = last_pane();
            // A shell added to the preview notebook, a panel one moved there
            let pnb = (*app).notebook.ptr().cast::<g::GtkNotebook>();
            let p = terminal_add_tab(app_static(app), pnb.cast());
            assert_eq!(g::gtk_notebook_page_num(pnb, p), 1);
            assert_eq!(g::gtk_notebook_get_current_page(pnb), 1);
            assert!(g::gtk_notebook_get_tab_detachable(pnb, p) != 0);
            terminal_open(app_static(app), false, None);
            let b = last_pane();
            assert!(wait_for(|| spawned(b)));
            let label = g::gtk_notebook_get_tab_label(term_notebook_of(b).cast(), b);
            terminal_move_tab(b, pnb.cast());
            assert_eq!(g::gtk_notebook_page_num(pnb, b), 2);
            assert!(g::gtk_notebook_get_tab_label(pnb, b) == label);
            terminal_move_tab(null_mut(), pnb.cast());
            terminal_move_tab(a, null_mut());
            assert_eq!(pane_count(), 1);
            // The workspace hidden: its preview terminals leave with it, in order
            terminal_workspace_hidden(app_static(app), ws(0));
            assert_eq!(g::gtk_notebook_get_n_pages(pnb), 1);
            assert_eq!(terminal_workspace_preview_tab_count(ws(0)), 2);
            (*app).current_ws.set(1);
            terminal_workspace_shown(app_static(app), ws(1));
            assert!(terminal_last_focused(app_static(app)).is_null());
            let box1 = terminal_workspace_box(ws(1));
            assert!(g::gtk_stack_get_visible_child(g::gtk_widget_get_parent(box1).cast()) == box1);
            assert_eq!(term_all_panes(app_static(app)).len(), 0);
            terminal_workspace_hidden(app_static(app), ws(1));
            (*app).current_ws.set(0);
            terminal_workspace_shown(app_static(app), ws(0));
            assert_eq!(terminal_workspace_preview_tab_count(ws(0)), 0);
            assert_eq!(g::gtk_notebook_get_n_pages(pnb), 3);
            assert!(g::gtk_notebook_get_nth_page(pnb, 1) == p);
            assert!(g::gtk_notebook_get_nth_page(pnb, 2) == b);
            assert!(g::gtk_notebook_get_tab_label(pnb, b) == label);
            assert!(g::gtk_notebook_get_tab_reorderable(pnb, b) != 0);
            // The last focused terminal forgotten in every workspace
            g::gtk_widget_grab_focus(a);
            spin(20);
            assert!(terminal_last_focused(app_static(app)) == a);
            terminal_forget(app_static(app), a);
            assert!(terminal_last_focused(app_static(app)).is_null());
            // Step through the tabs from a focused terminal
            term_spawn_pane(app_static(app), 0);
            spin(50);
            let c = last_pane();
            g::gtk_widget_grab_focus(c);
            spin(20);
            assert!(terminal_step_tab(app_static(app), 1) != 0);
            assert!(g::gtk_widget_has_focus(a) != 0);
            g::gtk_widget_grab_focus(PREVIEW.get());
            assert_eq!(terminal_step_tab(app_static(app), 1), 0);
            // The theme again: the palette's new terminal background
            assert!(palette_set(PAL_BG_TERMINAL as c_int, b"#336699"));
            terminal_refresh_theme();
            let mut bg: gd::GdkRGBA = std::mem::zeroed();
            vte_terminal_get_color_background_for_draw(a.cast(), &mut bg);
            assert!((bg.red as f64 - 0x33 as f64 / 255.0).abs() <= 0.002);
            assert!((bg.blue as f64 - 0x99 as f64 / 255.0).abs() <= 0.002);
            palette_reset();
            terminal_refresh_theme();
            // A terminal moved to the preview notebook and closed there:
            // forgotten once gone (its program ended before: no child-exited
            // to close it)
            terminal_open_command(app_static(app), &argv(&["no-such-program-here"]), None);
            let g0 = last_pane();
            assert!(wait_for(|| exited(g0)));
            terminal_move_tab(g0, pnb.cast());
            g::gtk_notebook_set_current_page(pnb, g::gtk_notebook_page_num(pnb, g0));
            g::gtk_widget_grab_focus(g0);
            spin(20);
            assert!(terminal_last_focused(app_static(app)) == g0);
            // (the preview in front, nothing focused: no other terminal focused then)
            g::gtk_notebook_set_current_page(pnb, 0);
            g::gtk_window_set_focus(WIN.get().cast(), null_mut());
            spin(20);
            assert!(terminal_last_focused(app_static(app)) == g0);
            let gone = weak(g0);
            g::gtk_notebook_remove_page(pnb, g::gtk_notebook_page_num(pnb, g0));
            assert!(wait_for(|| gone.get().is_null()));
            assert!(terminal_last_focused(app_static(app)).is_null());
            // The shown workspace removed: its preview terminals and panes go
            terminal_workspace_removed(app_static(app), ws(0));
            assert!(!terminal_workspace_has_state(&*ws(0)));
            assert_eq!(g::gtk_notebook_get_n_pages(pnb), 1);
            assert!(terminal_workspace_box(ws(0)).is_null());
            assert_eq!(terminal_workspace_preview_tab_count(ws(0)), 0);
            (*app).current_ws.set(1);
            terminal_workspace_shown(app_static(app), ws(1));
            teardown();
        }
    }

    pub fn hidden_close() {
        if no_display() {
            return;
        }
        // SAFETY: as in open()
        unsafe {
            setup();
            let app = app();
            terminal_open(app_static(app), false, None);
            let a = last_pane();
            term_spawn_pane(app_static(app), 1);
            let c = last_pane();
            assert!(wait_for(|| spawned(a)));
            assert!(wait_for(|| spawned(c)));
            g::gtk_widget_grab_focus(c);
            spin(20);
            assert!(terminal_last_focused(app_static(app)) == c);
            let was_c = c;
            terminal_workspace_hidden(app_static(app), ws(0));
            (*app).current_ws.set(1);
            terminal_workspace_shown(app_static(app), ws(1));
            terminal_open(app_static(app), false, None);
            let x = last_pane();
            assert!(wait_for(|| spawned(x)));
            spin(50);
            // The hidden workspace's pane ends: nothing changes in the one shown
            LAYOUT_CHANGES.set(0);
            REBUILDS.set(0);
            let gone = weak(c);
            feed(c, "exit 0\r");
            assert!(wait_for(|| gone.get().is_null()));
            spin(50);
            assert_eq!(LAYOUT_CHANGES.get(), 0);
            assert_eq!(REBUILDS.get(), 0);
            assert!(g::gtk_widget_get_visible((*app).term_scroll.ptr()) != 0);
            assert_eq!(pane_count(), 1);
            // Back to it: one pane left, the closed one forgotten
            terminal_workspace_hidden(app_static(app), ws(1));
            (*app).current_ws.set(0);
            terminal_workspace_shown(app_static(app), ws(0));
            assert_eq!(pane_count(), 1);
            assert!(last_pane() == a);
            assert!(terminal_last_focused(app_static(app)) != was_c);
            teardown();
        }
    }
}
