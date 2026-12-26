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
    use crate::support::app::{app_new, new_notebook, notebook, notice, spin, text_view};
    use crate::support::display::no_display;
    use crate::support::gui::{controllers, first, key_to, label_text, to, tooltip, window};
    use crate::support::{owned, setenv, tmp_dir, unsetenv};
    use gtk4::gdk::ffi as gd;
    use gtk4::prelude::*;
    use gtk4::{
        EventControllerKey, Label, Notebook, Orientation, PackType, Paned, PropagationPhase, ScrolledWindow, TextView,
        Widget, Window,
    };
    use lookin::core::app_events::AppEvent;
    use lookin::core::app_events::{app_events_free, app_events_subscribe};
    use lookin::core::app_types::{App, VirtualLayout};
    use lookin::explorer::remote_store::{add_machine, remote_free, RemoteMachine};
    use lookin::terminal::terminal::*;
    use lookin::terminal::vte_title::vte_has_title;
    use lookin::theme::palette::{palette_reset, palette_set, PAL_BG_TERMINAL};
    use std::cell::{Cell, RefCell};
    use std::ffi::{c_char, c_int};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};
    use vte4::prelude::*;

    // VteFormat of vte/vte.h
    const VTE_FORMAT_TEXT: c_int = 1;
    // Group name of the terminal notebooks (terminal/terminal.rs)
    const TERM_TABS_GROUP: &str = "term-tabs";

    extern "C" {
        // (vte4 has it with VTE 0.76 only)
        fn vte_terminal_get_text_format(t: *mut vte4::ffi::VteTerminal, format: c_int) -> *mut c_char;
    }

    thread_local! {
        static APP: Cell<Option<App>> = const { Cell::new(None) };
        static WIN: RefCell<Option<Window>> = const { RefCell::new(None) };
        static DIR: RefCell<PathBuf> = RefCell::default();
        static LAYOUT_CHANGES: Cell<i32> = const { Cell::new(0) };
        static REBUILDS: Cell<i32> = const { Cell::new(0) };
    }

    fn app() -> App {
        APP.get().expect("the application")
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

    /// Until cond(), at most 10 s
    fn wait_for(mut cond: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(10);
        while !cond() && Instant::now() < end {
            // SAFETY: as in spin()
            if !crate::support::iterate(false) {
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

    fn setup() {
        // An empty notebook shown makes GTK warn about its tab bar under
        // Xvfb (GtkGizmo min height -3): warnings not fatal, criticals still
        glib::log_set_always_fatal(glib::LogLevels::LEVEL_ERROR | glib::LogLevels::LEVEL_CRITICAL);
        let d = tmp_dir("test-terminal-XXXXXX");
        DIR.set(d.clone());
        std::fs::create_dir(d.join("bin")).unwrap();
        std::fs::create_dir(d.join("sub")).unwrap();
        write_script(
            "bin/shell",
            "#!/bin/sh\n\
                                   printf '\\033]0;in %s\\007' \"$(basename \"$PWD\")\"\n\
                                   while IFS= read -r line; do\n  \
                                   echo \"$(basename \"$PWD\") $line\" >> \"$SHELL_LOG\"\n  \
                                   case \"$line\" in exit*) exit ${line#exit };; esac\n\
                                   done\n",
        );
        write_script("bin/ssh", "#!/bin/sh\necho \"$*\" >> \"$SSH_LOG\"\nexit ${SSH_EXIT:-255}\n");
        setenv("SHELL", d.join("bin").join("shell").to_str().unwrap());
        let path = format!("{}:{}", d.join("bin").display(), std::env::var("PATH").unwrap_or_default());
        setenv("PATH", &path);
        setenv("SHELL_LOG", shell_log().to_str().unwrap());
        setenv("SSH_LOG", ssh_log().to_str().unwrap());
        setenv("LOOKINFILES_SSH_LIBSSH", "0");

        let app = app_new();
        APP.set(Some(app));
        app.explorer.base_dir.set(Some(d.to_str().unwrap().as_bytes()));
        app_events_subscribe(app, AppEvent::LayoutChanged, Some(on_layout));
        app_events_subscribe(app, AppEvent::LayoutRebuilt, Some(on_rebuilt));
        LAYOUT_CHANGES.set(0);
        REBUILDS.set(0);
        let bx = gtk4::Box::new(Orientation::Horizontal, 0);
        let nb = new_notebook(app);
        nb.append_page(&text_view(app), Some(&Label::new(Some("Preview"))));
        app.preview.panel.set(Some(nb.upcast_ref()));
        bx.append(&nb);
        let panel = ScrolledWindow::new();
        app.frame.terminal.set(Some(panel.upcast_ref()));
        panel.set_hexpand(true);
        panel.set_visible(false);
        bx.append(&panel);
        terminal_init(app, Some(&panel));
        app.workspaces.count.set(2);
        terminal_workspace_init(app, ws(0));
        terminal_workspace_init(app, ws(1));
        terminal_workspace_shown(app, ws(0));
        let win = window(&bx);
        win.set_default_size(800, 400);
        app.frame.window.set(Some(&win));
        WIN.set(Some(win));
    }

    /// The workspace i of the app
    fn ws(i: usize) -> &'static VirtualLayout {
        &app().workspaces.layouts[i]
    }

    fn preview() -> TextView {
        to(app().preview.text_view.get().unwrap())
    }

    fn panel() -> Widget {
        app().frame.terminal.get().expect("the panel")
    }

    fn teardown() {
        let app = app();
        WIN.take().expect("the window").destroy();
        app.frame.terminal.clear(); // the panel's "close when empty" idle comes after
        spin(30);
        terminal_free(app);
        remote_free(app);
        app_events_free(app);
        app.explorer.base_dir.clear();
        APP.set(None);
        let cmd = format!("rm -rf '{}'", dir().display());
        assert_eq!(std::process::Command::new("sh").arg("-c").arg(cmd).status().unwrap().code(), Some(0));
    }

    #[track_caller]
    fn nb_of(vte: &Widget) -> Notebook {
        notebook_of(vte).expect("a notebook")
    }

    fn tab_text(vte: &Widget) -> String {
        label_text(nb_of(vte).tab_label(vte).expect("a tab"))
    }

    fn titled(vte: &Widget) -> bool {
        tab_text(vte).starts_with("in ")
    }

    fn state(vte: &Widget) -> std::rc::Rc<TermState> {
        term_state(vte)
    }

    fn spawned(vte: &Widget) -> bool {
        state(vte).spawned.get()
    }

    fn exited(vte: &Widget) -> bool {
        state(vte).exited.get()
    }

    fn shown_text(vte: &Widget) -> String {
        let term: vte4::Terminal = to(vte.clone());
        // SAFETY: a live terminal; the text handed over
        unsafe { owned(vte_terminal_get_text_format(term.as_ptr(), VTE_FORMAT_TEXT)).unwrap_or_default() }
    }

    fn shows_hint(vte: &Widget) -> bool {
        shown_text(vte).contains("Press Enter to close")
    }

    fn pane_count() -> usize {
        term_all_panes(app()).len()
    }

    fn no_terminal() -> bool {
        pane_count() == 0
    }

    fn log_text(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_default()
    }

    fn log_has_lines(n: usize) -> bool {
        log_text(&shell_log()).bytes().filter(|&c| c == b'\n').count() >= n
    }

    /// The capture key controller of a terminal (its close keys once failed)
    #[track_caller]
    fn key_controller(t: &Widget) -> EventControllerKey {
        let keys = controllers::<EventControllerKey>(t).into_iter();
        keys.filter(|k| k.propagation_phase() == PropagationPhase::Capture).last().expect("a key controller")
    }

    #[track_caller]
    fn last_pane() -> Widget {
        term_all_panes(app()).pop().expect("a terminal")
    }

    fn feed(vte: &Widget, text: &str) {
        to::<vte4::Terminal>(vte.clone()).feed_child(text.as_bytes());
    }

    fn base() -> String {
        dir().file_name().unwrap().to_str().unwrap().to_owned()
    }

    pub fn open() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        let sub = dir().join("sub");
        terminal_open(app, false, Some(sub.to_str().unwrap().as_bytes()));
        assert!(panel().get_visible());
        assert_eq!(REBUILDS.get(), 1);
        let a = last_pane();
        let nb = nb_of(&a);
        assert!(nb.tab_is_detachable(&a));
        assert!(nb.tab_is_reorderable(&a));
        assert_eq!(nb.group_name().as_deref(), Some(TERM_TABS_GROUP));
        assert!(nb.action_widget(PackType::End).is_some());
        assert!(wait_for(|| spawned(&a)));
        if vte_has_title() {
            assert!(wait_for(|| titled(&a)));
            assert_eq!(tab_text(&a), "in sub");
            assert_eq!(tooltip(nb.tab_label(&a).unwrap()).as_deref(), Some("in sub"));
        }
        // A tab beside it (the explorer's folder), then a pane below
        terminal_open(app, false, None);
        let b = last_pane();
        assert!(nb_of(&b) == nb);
        assert_eq!(nb.current_page(), Some(1));
        assert!(terminal_last_focused(app).as_ref() == Some(&b));
        assert_eq!(REBUILDS.get(), 1);
        LAYOUT_CHANGES.set(0);
        term_spawn_pane(app, true);
        let c = last_pane();
        let paned: Paned = to(nb_of(&c).parent().unwrap());
        assert_eq!(paned.orientation(), Orientation::Vertical);
        assert!(paned.start_child().as_ref() == Some(nb.upcast_ref()));
        assert_eq!(LAYOUT_CHANGES.get(), 1);
        let vis = visible_panes(app);
        assert_eq!(vis.len(), 2);
        assert!(vis[0] == b);
        assert!(wait_for(|| spawned(&b)));
        assert!(wait_for(|| spawned(&c)));
        // No terminal focused last: a new one goes to the last pane
        terminal_forget(app, &terminal_last_focused(app).unwrap());
        assert!(terminal_last_focused(app).is_none());
        terminal_open(app, false, None);
        assert_eq!(nb_of(&c).n_pages(), 2);
        assert_eq!(nb.n_pages(), 2);
        // A line typed: the shell gets it; "exit" closes its tab, its pane
        feed(&c, "hello\r");
        assert!(wait_for(|| log_has_lines(1)));
        assert_eq!(log_text(&shell_log()), format!("{} hello\n", base()));
        teardown();
    }

    pub fn close() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        terminal_open(app, false, None);
        let a = last_pane();
        term_spawn_pane(app, true);
        let b = last_pane();
        assert!(wait_for(|| spawned(&a)));
        assert!(wait_for(|| spawned(&b)));
        b.grab_focus();
        spin(20);
        // "exit" in the pane below: its pane goes, the focus to the other
        feed(&b, "exit 0\r");
        assert!(wait_for(|| log_has_lines(1)));
        let end = Instant::now() + Duration::from_secs(10);
        while pane_count() > 1 && Instant::now() < end {
            spin(10);
        }
        assert_eq!(pane_count(), 1);
        assert!(first(term_current_box(app).unwrap()) == nb_of(&a));
        spin(50);
        assert!(a.has_focus());
        // The last one: the panel closes, the preview gets the focus
        REBUILDS.set(0);
        feed(&a, "exit 1\r");
        assert!(wait_for(no_terminal));
        assert!(!panel().get_visible());
        assert_eq!(REBUILDS.get(), 1);
        assert!(preview().has_focus());
        // Nothing else shown: the preview comes back
        app.preview.panel.get().unwrap().set_visible(false);
        terminal_open(app, false, None);
        let a = last_pane();
        assert!(wait_for(|| spawned(&a)));
        feed(&a, "exit 0\r");
        assert!(wait_for(no_terminal));
        assert!(app.preview.panel.get().unwrap().get_visible());
        teardown();
    }

    pub fn command() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        // A program that ends: its tab goes
        let sub_path = dir().join("sub");
        terminal_open_command(
            app,
            &argv(&["sh", "-c", "pwd > \"$SHELL_LOG\""]),
            Some(sub_path.to_str().unwrap().as_bytes()),
        );
        assert!(wait_for(|| shell_log().exists()));
        assert!(wait_for(no_terminal));
        assert_eq!(log_text(&shell_log()), format!("{}\n", sub_path.display()));
        // A missing one: kept open with the error, closed by Enter
        terminal_open_command(app, &argv(&["no-such-program-here"]), None);
        let t = last_pane();
        assert!(wait_for(|| exited(&t)));
        assert!(wait_for(|| shows_hint(&t)));
        let shown = shown_text(&t);
        assert!(shown.contains("no-such-program-here"));
        assert!(shown.contains("[ Press Enter to close ]"));
        let said = notice(app).unwrap();
        assert!(said.starts_with("Cannot start terminal: "), "{said}");
        // Ctrl+Shift+V is no close key; Enter is
        t.grab_focus();
        spin(20);
        let keys = key_controller(&t);
        assert!(!key_to(&keys, gd::GDK_KEY_a, 0));
        assert_eq!(pane_count(), 1);
        assert!(!key_to(&keys, gd::GDK_KEY_q, gd::GDK_CONTROL_MASK)); // Ctrl+Q never swallowed
        assert!(key_to(&keys, gd::GDK_KEY_Return, 0));
        assert!(no_terminal());
        // Shift+Enter is no close key either; Ctrl+d is
        terminal_open_command(app, &argv(&["no-such-program-here"]), None);
        let t = last_pane();
        assert!(wait_for(|| exited(&t)));
        let keys = key_controller(&t);
        assert!(!key_to(&keys, gd::GDK_KEY_Return, gd::GDK_SHIFT_MASK));
        assert_eq!(pane_count(), 1);
        assert!(key_to(&keys, gd::GDK_KEY_d, gd::GDK_CONTROL_MASK));
        assert!(no_terminal());
        // Empty argv: nothing
        terminal_open_command(app, &[], None);
        assert!(no_terminal());
        teardown();
    }

    pub fn typed_remote() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        // Typed once the shell runs
        terminal_open_typed(app, Some(b"typed line\r"));
        let t = last_pane();
        assert!(wait_for(|| log_has_lines(1)));
        assert_eq!(log_text(&shell_log()), format!("{} typed line\n", base()));
        assert!(state(&t).typed.borrow().is_none());
        terminal_open_typed(app, None);
        assert_eq!(pane_count(), 2);
        // A remote shell: ssh with a cd to its folder (~ left out of the
        // quotes), the machine's name kept; SSH failing: kept open, a notice
        let mut m = RemoteMachine::new();
        m.set_id(Some(b"m1"));
        m.set_name(Some(b"Box"));
        m.set_host(Some(b"fakehost"));
        m.set_remote_path(Some(b"~/a b"));
        let rm = add_machine(app, m);
        terminal_open_remote(app, Some(b"m1"));
        let r = last_pane();
        assert_eq!(state(&r).remote.borrow().as_deref(), Some(&b"Box"[..]));
        assert!(wait_for(|| exited(&r)));
        let text = log_text(&ssh_log());
        assert!(text.ends_with(" fakehost cd ~/'a b' 2>/dev/null; exec $SHELL -l\n"), "{text}");
        assert!(text.contains("-t"));
        assert_eq!(notice(app).as_deref(), Some("Remote terminal on Box closed (SSH error)"));
        // Unknown machine: a local shell; NULL: nothing
        terminal_open_remote(app, Some(b"nope"));
        assert!(state(&last_pane()).remote.borrow().is_none());
        let n = pane_count();
        terminal_open_remote(app, None);
        assert_eq!(pane_count(), n);
        // The active machine for terminal_open(), its folder "~": no cd
        rm.borrow_mut().set_remote_path(Some(b"~"));
        let _ = std::fs::remove_file(ssh_log());
        app.explorer.remote_id.set(Some(b"m1"));
        terminal_open(app, false, None);
        app.explorer.remote_id.clear();
        assert!(wait_for(|| ssh_log().exists()));
        let last = last_pane();
        assert!(wait_for(|| exited(&last)));
        let text = log_text(&ssh_log());
        assert!(text.ends_with(" -t fakehost\n"), "{text}");
        // ssh ending otherwise (the remote shell's own status): the pane closes
        setenv("SSH_EXIT", "1");
        terminal_open_remote(app, Some(b"m1"));
        let gone = last_pane().downgrade();
        assert!(wait_for(|| gone.upgrade().is_none()));
        unsetenv("SSH_EXIT");
        teardown();
    }

    pub fn tabs_workspaces() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        terminal_open(app, false, None);
        let a = last_pane();
        // A shell added to the preview notebook, a panel one moved there
        let pnb = &notebook(app);
        let p = terminal_add_tab(app, pnb);
        assert_eq!(pnb.page_num(&p), Some(1));
        assert_eq!(pnb.current_page(), Some(1));
        assert!(pnb.tab_is_detachable(&p));
        terminal_open(app, false, None);
        let b = last_pane();
        assert!(wait_for(|| spawned(&b)));
        let label = nb_of(&b).tab_label(&b);
        terminal_move_tab(&b, pnb);
        assert_eq!(pnb.page_num(&b), Some(2));
        assert!(pnb.tab_label(&b) == label);
        assert_eq!(pane_count(), 1);
        // The workspace hidden: its preview terminals leave with it, in order
        terminal_workspace_hidden(&app.frame.notebook, ws(0));
        assert_eq!(pnb.n_pages(), 1);
        assert_eq!(terminal_workspace_preview_tab_count(ws(0)), 2);
        app.workspaces.current.set(1);
        terminal_workspace_shown(app, ws(1));
        assert!(terminal_last_focused(app).is_none());
        let box1 = workspace_box(ws(1)).unwrap();
        assert!(to::<gtk4::Stack>(box1.parent().unwrap()).visible_child().as_ref() == Some(box1.upcast_ref()));
        assert_eq!(term_all_panes(app).len(), 0);
        terminal_workspace_hidden(&app.frame.notebook, ws(1));
        app.workspaces.current.set(0);
        terminal_workspace_shown(app, ws(0));
        assert_eq!(terminal_workspace_preview_tab_count(ws(0)), 0);
        assert_eq!(pnb.n_pages(), 3);
        assert!(pnb.nth_page(Some(1)).as_ref() == Some(&p));
        assert!(pnb.nth_page(Some(2)).as_ref() == Some(&b));
        assert!(pnb.tab_label(&b) == label);
        assert!(pnb.tab_is_reorderable(&b));
        // The last focused terminal forgotten in every workspace
        a.grab_focus();
        spin(20);
        assert!(terminal_last_focused(app).as_ref() == Some(&a));
        terminal_forget(app, &a);
        assert!(terminal_last_focused(app).is_none());
        // Step through the tabs from a focused terminal
        term_spawn_pane(app, false);
        spin(50);
        let c = last_pane();
        c.grab_focus();
        spin(20);
        assert!(terminal_step_tab(app, 1));
        assert!(a.has_focus());
        preview().grab_focus();
        assert!(!terminal_step_tab(app, 1));
        // The theme again: the palette's new terminal background
        assert!(palette_set(PAL_BG_TERMINAL as c_int, b"#336699"));
        terminal_refresh_theme();
        let bg = to::<vte4::Terminal>(a.clone()).color_background_for_draw();
        assert!((bg.red() as f64 - 0x33 as f64 / 255.0).abs() <= 0.002);
        assert!((bg.blue() as f64 - 0x99 as f64 / 255.0).abs() <= 0.002);
        palette_reset();
        terminal_refresh_theme();
        // A terminal moved to the preview notebook and closed there:
        // forgotten once gone (its program ended before: no child-exited
        // to close it)
        terminal_open_command(app, &argv(&["no-such-program-here"]), None);
        let g0 = last_pane();
        assert!(wait_for(|| exited(&g0)));
        terminal_move_tab(&g0, pnb);
        pnb.set_current_page(pnb.page_num(&g0));
        g0.grab_focus();
        spin(20);
        assert!(terminal_last_focused(app).as_ref() == Some(&g0));
        // (the preview in front, nothing focused: no other terminal focused then)
        pnb.set_current_page(Some(0));
        WIN.with_borrow(|w| GtkWindowExt::set_focus(w.as_ref().unwrap(), None::<&Widget>));
        spin(20);
        assert!(terminal_last_focused(app).as_ref() == Some(&g0));
        let gone = g0.downgrade();
        pnb.remove_page(pnb.page_num(&g0));
        drop(g0);
        assert!(wait_for(|| gone.upgrade().is_none()));
        assert!(terminal_last_focused(app).is_none());
        // The shown workspace removed: its preview terminals and panes go
        terminal_workspace_removed(app, ws(0));
        assert!(!terminal_workspace_has_state(ws(0)));
        assert_eq!(pnb.n_pages(), 1);
        assert!(workspace_box(ws(0)).is_none());
        assert_eq!(terminal_workspace_preview_tab_count(ws(0)), 0);
        app.workspaces.current.set(1);
        terminal_workspace_shown(app, ws(1));
        teardown();
    }

    pub fn hidden_close() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        terminal_open(app, false, None);
        let a = last_pane();
        term_spawn_pane(app, true);
        let c = last_pane();
        assert!(wait_for(|| spawned(&a)));
        assert!(wait_for(|| spawned(&c)));
        c.grab_focus();
        spin(20);
        assert!(terminal_last_focused(app).as_ref() == Some(&c));
        terminal_workspace_hidden(&app.frame.notebook, ws(0));
        app.workspaces.current.set(1);
        terminal_workspace_shown(app, ws(1));
        terminal_open(app, false, None);
        let x = last_pane();
        assert!(wait_for(|| spawned(&x)));
        spin(50);
        // The hidden workspace's pane ends: nothing changes in the one shown
        LAYOUT_CHANGES.set(0);
        REBUILDS.set(0);
        let gone = c.downgrade();
        feed(&c, "exit 0\r");
        drop(c);
        assert!(wait_for(|| gone.upgrade().is_none()));
        spin(50);
        assert_eq!(LAYOUT_CHANGES.get(), 0);
        assert_eq!(REBUILDS.get(), 0);
        assert!(panel().get_visible());
        assert_eq!(pane_count(), 1);
        // Back to it: one pane left, the closed one forgotten
        terminal_workspace_hidden(&app.frame.notebook, ws(1));
        app.workspaces.current.set(0);
        terminal_workspace_shown(app, ws(0));
        assert_eq!(pane_count(), 1);
        assert!(last_pane() == a);
        assert!(terminal_last_focused(app).is_none_or(|t| t == a));
        teardown();
    }
}
