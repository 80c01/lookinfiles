//! term_layout on the real terminal panel (VTE terminals, their "shell" a
//! fake that waits): the pane tree captured as text (one pane, tab counts,
//! splits with their saved fraction or their position once laid out,
//! clamped, NULL box), applied (running terminals kept in order, new
//! shells for the missing panes, the extra ones stacked in the last pane,
//! invalid text left alone, no box), applied with spare terminals (used
//! after the running ones, the rest given back), snapshots taken and
//! restored (splits, tabs, current tab, a closed terminal skipped, a
//! terminal moved to another notebook brought back, the new ones stacked
//! or set aside), same_panes, detach / attach. Needs a display and VTE:
//! no case without VTE.

use crate::support::Suite;

pub const SUITE: Suite = Suite {
    name: "term_layout",
    display: true,
    cases: CASES,
    init: Some(init),
    ..Suite::BASE
};

#[cfg(have_vte)]
const CASES: &[(&str, fn())] = &[
    ("capture_apply", vte::capture_apply),
    ("apply_spare", vte::apply_spare),
    ("capture_made", vte::capture_made),
    ("snapshot", vte::snapshot),
    ("snapshot_more", vte::snapshot_more),
];

#[cfg(not(have_vte))]
const CASES: &[(&str, fn())] = &[];

fn init() {
    crate::support::setenv("LANGUAGE", "C");
}

#[cfg(have_vte)]
mod vte {
    use crate::support::app::{app_new, spin};
    use crate::support::display::no_display;
    use crate::support::gui::{first, to, window};
    use crate::support::{setenv, tmp_dir, wait_for};
    use gtk4::prelude::*;
    use gtk4::{Label, Notebook, Orientation, Paned, ScrolledWindow, Widget, Window};
    use lookin::core::app_types::App;
    use lookin::glib::ascii_formatd;
    use lookin::gtk_glue::{paned_frac_data, set_paned_frac_data};
    use lookin::terminal::term_layout::{term_layout_apply, term_layout_capture, term_layout_capture_box, term_pane_count,
                                        term_snapshot_restore, term_snapshot_same_panes, term_snapshot_take,
                                        terminal_attach_tab, terminal_detach_tab};
    use lookin::terminal::terminal::{notebook_of, term_all_panes, term_current_box, term_new_pane, term_spawn_pane,
                                     terminal_free, terminal_init, terminal_last_focused, terminal_move_tab,
                                     terminal_workspace_init, workspace_box};
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;
    use std::time::Duration;

    thread_local! {
        static APP: Cell<Option<App>> = const { Cell::new(None) };
        static WIN: RefCell<Option<Window>> = const { RefCell::new(None) };
        static OTHER_NB: RefCell<Option<Notebook>> = const { RefCell::new(None) };
        static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    }

    fn app() -> App {
        APP.get().expect("the application")
    }

    fn win() -> Window {
        WIN.with_borrow(Clone::clone).expect("the window")
    }

    fn other_nb() -> Notebook {
        OTHER_NB.with_borrow(Clone::clone).expect("the other notebook")
    }

    /// An empty notebook shown makes GTK warn about its tab bar under Xvfb
    /// (GtkGizmo min height -3): warnings not fatal, criticals still (the
    /// C main() set it after g_test_init(); set again at each case)
    fn not_fatal_warnings() {
        glib::log_set_always_fatal(glib::LogLevels::LEVEL_ERROR | glib::LogLevels::LEVEL_CRITICAL);
    }

    fn setup() {
        let dir = tmp_dir("test-term-layout-XXXXXX");
        let shell = dir.join("shell");
        std::fs::write(&shell, "#!/bin/sh\nexec sleep 600\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        setenv("SHELL", shell.to_str().unwrap());
        let app = app_new();
        app.base_dir.set(Some(dir.to_str().unwrap().as_bytes()));
        let bx = gtk4::Box::new(Orientation::Horizontal, 0);
        let panel = ScrolledWindow::new();
        app.term_scroll.set(Some(panel.upcast_ref()));
        panel.set_hexpand(true);
        bx.append(&panel);
        let other = Notebook::new();
        bx.append(&other);
        terminal_init(app, Some(&panel));
        app.num_workspaces.set(2);
        terminal_workspace_init(app, &app.workspaces[0]);
        terminal_workspace_init(app, &app.workspaces[1]);
        let win = window(&bx);
        app.window.set(Some(&win));
        APP.set(Some(app));
        WIN.set(Some(win));
        OTHER_NB.set(Some(other));
        DIR.set(Some(dir));
    }

    fn teardown() {
        let app = app();
        OTHER_NB.set(None);
        WIN.take().expect("the window").destroy();
        app.term_scroll.clear(); // the panel's "close when empty" idle comes after
        spin(20);
        terminal_free(app);
        app.base_dir.clear();
        APP.set(None);
        if let Some(dir) = DIR.take() {
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    fn capture() -> String {
        String::from_utf8(term_layout_capture(app())).unwrap()
    }

    #[track_caller]
    fn check_capture(want: &str) {
        assert_eq!(capture(), want);
    }

    fn capture_box(b: Option<&gtk4::Box>) -> String {
        String::from_utf8(term_layout_capture_box(b)).unwrap()
    }

    fn apply(text: &str) {
        term_layout_apply(app(), text.as_bytes(), None);
    }

    fn apply_spare_text(text: &str, spare: &mut Vec<Widget>) {
        term_layout_apply(app(), text.as_bytes(), Some(spare));
    }

    fn pane_count() -> u32 {
        term_pane_count(app())
    }

    fn spawn(new_row: bool) {
        term_spawn_pane(app(), new_row as i32);
    }

    fn panes_now() -> Vec<Widget> {
        term_all_panes(app())
    }

    /// The terminals of the panel in order, as their index in known (0 if absent)
    fn order(known: &[Widget]) -> String {
        let at = |w: &Widget| known.iter().position(|k| k == w).map_or(0, |a| a + 1).to_string();
        panes_now().iter().map(at).collect::<Vec<_>>().join(" ")
    }

    #[track_caller]
    fn check_order(known: &[Widget], want: &str) {
        assert_eq!(order(known), want);
    }

    #[track_caller]
    fn nb_of(w: &Widget) -> Notebook {
        notebook_of(w).expect("a notebook")
    }

    pub fn capture_apply() {
        if no_display() {
            return;
        }
        not_fatal_warnings();
        setup();
        check_capture("");
        assert_eq!(capture_box(None), "");
        assert_eq!(pane_count(), 0);
        spawn(false);
        spawn(false);
        check_capture("T2");
        let first = panes_now();
        // A split: the two running terminals in the first pane, a new shell in each other
        apply("H:0.300(T2,V:0.990(T,T))");
        assert_eq!(pane_count(), 4);
        check_order(&first, "1 2 0 0");
        // Each pane's first tab in front
        assert_eq!(nb_of(&first[0]).current_page(), Some(0));
        // Not laid out yet: the fractions saved, clamped
        check_capture("H:0.300(T2,V:0.950(T,T))");
        let ws_box = workspace_box(&app().workspaces[0]);
        assert_eq!(capture_box(ws_box.as_ref()), "H:0.300(T2,V:0.950(T,T))");
        // Laid out: from the positions
        win().set_default_size(800, 600);
        spin(300);
        assert!(capture().starts_with("H:"));
        // Fewer panes: the extra terminals stacked in the last one, nothing closes
        let four = panes_now();
        apply("T");
        check_order(&four, "1 2 3 4");
        check_capture("T4");
        // Invalid: left as it is
        apply("H:(T");
        check_capture("T4");
        // No box (no workspace shown): nothing
        app().current_ws.set(-1);
        apply("T2");
        app().current_ws.set(0);
        check_capture("T4");
        teardown();
    }

    pub fn apply_spare() {
        if no_display() {
            return;
        }
        not_fatal_warnings();
        setup();
        spawn(false);
        let running = panes_now();
        let mut spare = Vec::new();
        for _ in 0..3 {
            spare.push(term_new_pane(app(), None).upcast());
        }
        let known = [&running[..1], &spare[..]].concat();
        // Running first, then the spare ones; the spare left goes back
        apply_spare_text("V:0.500(T,T2)", &mut spare);
        check_order(&known, "1 2 3");
        assert_eq!(spare.len(), 1);
        assert!(spare[0] == known[3]);
        check_capture("V:0.500(T,T2)");
        // Fewer panes with spare: the running ones beyond the tree stacked
        apply_spare_text("T", &mut spare);
        check_order(&known, "1 2 3");
        assert_eq!(spare.len(), 1);
        teardown();
    }

    pub fn snapshot() {
        if no_display() {
            return;
        }
        not_fatal_warnings();
        setup();
        let app = app();
        assert!(term_snapshot_take(app).is_none());
        spawn(false);
        spawn(false);
        spawn(true);
        let mut known = panes_now();
        check_capture("V:0.500(T2,T)");
        let top = nb_of(&known[0]);
        top.set_current_page(Some(1));
        let snap = term_snapshot_take(app);
        let same = term_snapshot_take(app);
        assert!(snap.is_some());
        assert!(term_snapshot_same_panes(snap.as_deref(), same.as_deref()));
        assert!(term_snapshot_same_panes(snap.as_deref(), snap.as_deref()));
        assert!(!term_snapshot_same_panes(snap.as_deref(), None));
        assert!(term_snapshot_same_panes(None, None));

        // Rearranged: one pane, a terminal moved to another notebook, a new one
        apply("T");
        check_order(&known, "1 2 3");
        let flat = term_snapshot_take(app);
        assert!(!term_snapshot_same_panes(snap.as_deref(), flat.as_deref()));
        terminal_move_tab(&known[1], &other_nb());
        spawn(false);
        let added = panes_now().pop().unwrap();
        known.push(added.clone());
        // Put back: splits, tabs (the moved one brought back), the current tab, the new one stacked last
        term_snapshot_restore(app, snap.as_deref(), None);
        check_capture("V:0.500(T2,T2)");
        check_order(&known, "1 2 3 4");
        assert_eq!(other_nb().n_pages(), 0);
        assert_eq!(nb_of(&known[0]).current_page(), Some(1));
        assert_eq!(nb_of(&known[2]).current_page(), Some(0));

        // With spare: the terminals not in the snapshot set aside
        let mut spare = Vec::new();
        term_snapshot_restore(app, snap.as_deref(), Some(&mut spare));
        assert_eq!(spare.len(), 1);
        assert!(spare[0] == added);
        check_order(&known, "1 2 3");
        // A terminal closed meanwhile is skipped; a pane left empty goes
        let nb3 = nb_of(&known[2]);
        nb3.remove_page(nb3.page_num(&known[2]));
        spin(20);
        term_snapshot_restore(app, snap.as_deref(), None);
        check_capture("T2");
        // detach / attach
        let vte = terminal_detach_tab(&known[0]).expect("detached");
        assert!(vte == known[0]);
        check_capture("T");
        assert!(terminal_detach_tab(&vte).is_none());
        terminal_attach_tab(&vte, &other_nb());
        assert_eq!(other_nb().n_pages(), 1);
        assert!(other_nb().tab_is_detachable(&vte));
        // Not detachable: removed as a page
        other_nb().set_tab_detachable(&vte, false);
        assert!(terminal_detach_tab(&vte).is_some());
        assert_eq!(other_nb().n_pages(), 0);
        teardown();
    }

    /// A pane tree made by the test: a split of fraction frac (< 0: none
    /// saved) of a pane of n tabs (0: no start child) and one of three
    fn made_split(frac: f64, n: i32) -> Paned {
        let paned = Paned::new(Orientation::Horizontal);
        if frac >= 0.0 {
            set_paned_frac_data(&paned, frac);
        }
        let tabs = |n: i32| {
            let nb = Notebook::new();
            for _ in 0..n {
                nb.append_page(&Label::new(Some("x")), None::<&Widget>);
            }
            nb
        };
        if n > 0 {
            paned.set_start_child(Some(&tabs(n)));
        }
        paned.set_end_child(Some(&tabs(3)));
        paned
    }

    #[track_caller]
    fn check_made(frac: f64, n: i32, want: &str) {
        let bx = gtk4::Box::new(Orientation::Vertical, 0);
        bx.append(&made_split(frac, n));
        assert_eq!(capture_box(Some(&bx)), want);
    }

    pub fn capture_made() {
        if no_display() {
            return;
        }
        not_fatal_warnings();
        // Never laid out: the saved fraction, clamped; none saved: a half
        check_made(0.01, 1, "H:0.050(T,T3)");
        check_made(0.99, 2, "H:0.950(T2,T3)");
        check_made(0.3, 1, "H:0.300(T,T3)");
        check_made(-1.0, 1, "H:0.500(T,T3)");
        // A split missing a child: the other one
        check_made(0.3, 0, "T3");
        // Laid out: from its position
        let bx = gtk4::Box::new(Orientation::Vertical, 0);
        let paned = made_split(0.9, 1);
        paned.set_vexpand(true);
        bx.append(&paned);
        let w = window(&bx);
        w.set_default_size(400, 300);
        wait_for(Duration::from_secs(2), || paned.width() > 40);
        paned.set_position(paned.width() / 4);
        spin(1000);
        let value = paned.position() as f64 / paned.width() as f64;
        let num = ascii_formatd(c"%.3f", value);
        assert_eq!(capture_box(Some(&bx)), format!("H:{num}(T,T3)"));
        assert_ne!(num, "0.900");
        w.destroy();
    }

    pub fn snapshot_more() {
        if no_display() {
            return;
        }
        not_fatal_warnings();
        setup();
        let app = app();
        // Only an empty pane: no snapshot
        spawn(false);
        let a = panes_now().remove(0);
        wait_for(Duration::from_secs(2), || a.is_realized());
        spawn(false);
        let b = panes_now().remove(1);
        spin(100);
        assert!(terminal_last_focused(app).as_ref() == Some(&b));
        let mut spare = Vec::new();
        spare.push(terminal_detach_tab(&a).unwrap());
        spare.push(terminal_detach_tab(&b).unwrap());
        assert!(term_snapshot_take(app).is_none());
        let panel = app.term_scroll.get().unwrap();
        // The last focused terminal set aside (it was in spare): forgotten (the
        // panel hidden: a, put back, does not take the focus)
        assert!(terminal_last_focused(app).as_ref() == Some(&b));
        panel.set_visible(false);
        apply_spare_text("T", &mut spare);
        assert_eq!(spare.len(), 1);
        assert!(spare[0] == b);
        spin(50);
        assert!(terminal_last_focused(app).is_none());
        panel.set_visible(true);
        // A split's fraction kept by its snapshot (not laid out yet: the saved one)
        apply_spare_text("V:0.300(T2,T)", &mut spare);
        let snap = term_snapshot_take(app);
        let root = || to::<Paned>(first(term_current_box(app).unwrap()));
        let mut taken = paned_frac_data(&root()).expect("a fraction");
        if root().height() > 40 {
            taken = root().position() as f64 / root().height() as f64;
        }
        let known = panes_now();
        // A terminal added in a pane: the others in the same panes still
        spawn(false);
        let more = term_snapshot_take(app);
        assert!(term_snapshot_same_panes(more.as_deref(), snap.as_deref()));
        assert!(term_snapshot_same_panes(snap.as_deref(), more.as_deref()));
        // Every terminal out of the panel, in spare: put back from there
        for t in panes_now() {
            spare.push(terminal_detach_tab(&t).unwrap());
        }
        assert_eq!(pane_count(), 0);
        term_snapshot_restore(app, snap.as_deref(), Some(&mut spare));
        check_order(&known, "1 2 3");
        assert_eq!(spare.len(), 1); // the one added
        let frac = paned_frac_data(&root()).expect("a fraction");
        assert!((frac - taken).abs() < 1e-9);
        assert!((frac - 0.5).abs() > 0.01);
        teardown();
    }
}
