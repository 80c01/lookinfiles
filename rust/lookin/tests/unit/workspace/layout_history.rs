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
    init: Some(crate::support::panels_app::init),
    fini: Some(crate::support::panels_app::fini),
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
    use crate::support::app::spin;
    use crate::support::display::no_display;
    use crate::support::gui::{ancestor, first, is, to};
    use crate::support::iterate;
    use crate::support::panels_app::{self, app, Panels, CHROME, SHOWS};
    use gtk4::{Notebook, Paned};
    use lookin::core::app_events::AppEvent;
    use lookin::core::app_events::{app_emit, app_events_subscribe, app_layout_hold, app_layout_release};
    use lookin::core::app_types::Tab;
    use lookin::core::view_modes::EditorMode;
    use lookin::editor::editor::open_untitled;
    use lookin::editor::editor_notebooks::move_tab;
    use lookin::terminal::terminal::terminal_workspace_shown;
    use lookin::workspace::editor_layout::editor_layout_apply;
    use lookin::workspace::layout_history::*;
    use lookin::workspace::layouts::{layouts_preview_begin, layouts_preview_end};
    use std::time::{Duration, Instant};

    fn setup() {
        let app = panels_app::setup(&Panels::BASE);
        app_events_subscribe(app, AppEvent::LayoutChanged, Some(layout_history_on_change));
    }

    fn teardown() {
        let app = app();
        app.workspaces.layout_history_free();
        assert!(!app.workspaces.layout_history_has_state());
        assert!(!layout_history_is_made(&app.workspaces.layouts[0]));
        assert!(!layout_history_is_made(&app.workspaces.layouts[1]));
        panels_app::teardown();
    }

    fn tab_in(nb: &Notebook) -> Tab {
        open_untitled(app(), Some(nb), EditorMode::Notepad, None).expect("a tab")
    }

    /// Entries in a workspace's history (struct LayoutHistory starts with
    /// its stack)
    fn length(w: usize) -> u32 {
        layout_history_length(&app().workspaces.layouts[w]).0 as u32
    }

    fn position(w: usize) -> u32 {
        layout_history_length(&app().workspaces.layouts[w]).1 as u32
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
        layout_history_flush(app());
    }

    /// The explorer shown or hidden by hand, then the change announced
    fn toggle_files() {
        let app = app();
        {
            let ws = &app.workspaces.layouts[app.workspaces.current.get() as usize];
            ws.files_vis.set(!ws.files_vis.get());
            app_emit(app, AppEvent::LayoutChanged);
        }
    }

    fn can_go(back: bool) -> bool {
        app().workspaces.layout_history_can_go(back)
    }

    fn notebook_of(tab: &Tab) -> Notebook {
        ancestor(tab.container.get().unwrap()).unwrap()
    }

    /// The panel split, or its only notebook
    fn is_split() -> bool {
        let top = first(app().editors.panel.get().unwrap());
        assert!(is::<Paned>(&top) || is::<Notebook>(&top));
        is::<Paned>(&top)
    }

    pub fn record_step() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        // Not enabled before init
        toggle_files();
        spin(250);
        assert_eq!(length(0), 0);
        assert!(!can_go(true));
        toggle_files();
        layout_history_init(app);
        assert_eq!(length(0), 1);
        assert_eq!(CHROME.get(), 1);
        assert!(!(can_go(true) || can_go(false)));
        // Recorded once settled, the same arrangement not twice
        toggle_files();
        assert_eq!(length(0), 1);
        wait_length(0, 2);
        assert_eq!(length(0), 2);
        assert_eq!(CHROME.get(), 2);
        app_emit(app, AppEvent::LayoutChanged);
        spin(250);
        assert_eq!(length(0), 2);
        assert_eq!(CHROME.get(), 2);
        assert!(can_go(true));
        assert!(!can_go(false));
        // An editor split is a step
        let plain = length(0);
        let enb: Notebook = to(app.editors.notebook.get().unwrap());
        let a = tab_in(&enb);
        let b = tab_in(&enb);
        app_emit(app, AppEvent::LayoutChanged); // the tabs in the panel: a step
        wait_length(0, plain + 1);
        let before = length(0);
        assert_eq!(before, plain + 1);
        editor_layout_apply(app, b"H:0.500([0],[0])");
        app_emit(app, AppEvent::LayoutChanged);
        wait_length(0, before + 1);
        assert_eq!(length(0), before + 1);
        assert!(is_split());
        let holder_b = notebook_of(&b);
        assert!(holder_b != notebook_of(&a));
        // Back: one notebook again, the panels shown
        layout_history_back(app);
        assert_eq!(position(0), before - 1);
        assert!(!is_split());
        assert!(notebook_of(&a) == notebook_of(&b));
        assert_eq!(SHOWS.get(), 1);
        assert!(can_go(false));
        // The step back itself is not recorded
        spin(250);
        assert_eq!(length(0), before + 1);
        // Forward: split again
        layout_history_forward(app);
        assert!(is_split());
        assert_eq!(SHOWS.get(), 2);
        assert!(!can_go(false));
        layout_history_forward(app); // at the end: nothing
        assert_eq!(SHOWS.get(), 2);
        // A tab moved to the other pane, the panel's shape the same: a step
        let left = &notebook_of(&a);
        settle_history();
        let without_c = length(0);
        let c = tab_in(left);
        app_emit(app, AppEvent::LayoutChanged);
        wait_length(0, without_c + 1);
        settle_history();
        let with_c = length(0);
        assert_eq!(with_c, without_c + 1);
        move_tab(app, &c, &notebook_of(&b), -1, false);
        app_emit(app, AppEvent::LayoutChanged);
        wait_length(0, with_c + 1);
        assert_eq!(length(0), with_c + 1);
        layout_history_back(app);
        // With a again, not with b (the step makes new notebooks: left is gone)
        let holder_c = notebook_of(&c);
        assert!(holder_c == notebook_of(&a));
        assert!(holder_c != notebook_of(&b));
        layout_history_forward(app);
        assert!(!can_go(false));
        // Back to the first: the explorer as it was
        while can_go(true) {
            layout_history_back(app);
        }
        assert_eq!(position(0), 0);
        assert!(app.workspaces.layouts[0].files_vis.get());
        layout_history_back(app);
        assert_eq!(position(0), 0);
        // A change after stepping back drops the forward entries
        toggle_files();
        wait_length(0, 2);
        assert_eq!(length(0), 2);
        assert!(!can_go(false));
        teardown();
    }

    pub fn held() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        {
            layout_history_init(app);
            // Switching workspace: ignored
            app.workspaces.switching.set(true);
            toggle_files();
            spin(250);
            assert_eq!(length(0), 1);
            toggle_files(); // back as recorded
            app.workspaces.switching.set(false);
            // A held layout: recorded once released
            app_layout_hold(app);
            toggle_files();
            spin(250);
            assert_eq!(length(0), 1);
            app_layout_release(app);
            wait_length(0, 2);
            assert_eq!(length(0), 2);
            // During a preview: nothing, not even a step
            let p = layouts_preview_begin(app);
            toggle_files();
            spin(250);
            assert_eq!(length(0), 2);
            layout_history_back(app);
            assert_eq!(position(0), 1);
            layouts_preview_end(p, None);
            // Flush: a pending change recorded now; without one, nothing
            toggle_files();
            layout_history_flush(app);
            assert_eq!(length(0), 3);
            layout_history_flush(app);
            assert_eq!(length(0), 3);
            spin(250);
            assert_eq!(length(0), 3);
            // Flush while switching: the pending change dropped
            toggle_files();
            app.workspaces.switching.set(true);
            layout_history_flush(app);
            app.workspaces.switching.set(false);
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
        {
            // Before init: nothing
            layout_history_workspace_changed(app);
            layout_history_reset_current(app);
            assert!(!layout_history_is_made(&app.workspaces.layouts[0]));
            layout_history_init(app);
            toggle_files();
            wait_length(0, 2);
            assert_eq!(length(0), 2);
            // Another workspace: seeded once
            app.workspaces.current.set(1);
            terminal_workspace_shown(app, &app.workspaces.layouts[1]);
            let c = CHROME.get();
            layout_history_workspace_changed(app);
            assert_eq!(length(1), 1);
            assert_eq!(CHROME.get(), c + 1);
            toggle_files();
            wait_length(1, 2);
            layout_history_workspace_changed(app);
            assert_eq!(length(1), 2);
            // Reset: one entry
            layout_history_reset_current(app);
            assert_eq!(length(1), 1);
            assert_eq!(length(0), 2);
            // Removed: freed; NULL ignored
            layout_history_workspace_removed(&app.workspaces.layouts[1]);
            assert!(!layout_history_is_made(&app.workspaces.layouts[1]));
            layout_history_workspace_removed(&app.workspaces.layouts[1]);
            // can_go out of range or NULL
            app.workspaces.current.set(2);
            assert!(!can_go(true));
            app.workspaces.current.set(-1);
            assert!(!can_go(true));
            layout_history_back(app);
            app.workspaces.current.set(0);
            assert!(can_go(true));
        }
        teardown();
    }
}
