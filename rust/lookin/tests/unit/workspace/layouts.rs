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
    init: Some(crate::support::panels_app::init),
    fini: Some(crate::support::panels_app::fini),
    cases: &[
        ("capture_panels", vte::capture_panels),
        ("apply", vte::apply),
        ("preview", vte::preview),
        ("rows", vte::rows),
        ("dialog", vte::dialog),
    ],
};

#[cfg(not(have_vte))]
pub const SUITE: Suite =
    Suite { name: "layouts", display: false, init: Some(|| crate::support::setenv("LANGUAGE", "C")), ..Suite::BASE };

#[cfg(have_vte)]
mod vte {
    use crate::support::app::{notebook, spin, while_ticking};
    use crate::support::display::no_display;
    use crate::support::gui::{all_of, ancestor, find, first, has_class, is, label_text, next, nth, to, window};
    use crate::support::panels_app::{self, app, dir, teardown, win, Panels, SHOWS, SWITCHES};
    use crate::support::vte_terminal::is_terminal;
    use gtk4::prelude::*;
    use gtk4::ResponseType;
    use gtk4::{Notebook, Widget};
    use lookin::core::app_events::app_events_subscribe;
    use lookin::core::app_events::AppEvent;
    use lookin::core::app_types::{App, Tab};
    use lookin::core::settings_store::settings_store_path;
    use lookin::core::view_modes::EditorMode;
    use lookin::editor::editor::open_untitled;
    use lookin::terminal::terminal::workspace_box;
    use lookin::widgets::dialog::{dismiss_top, AppDialog};
    use lookin::workspace::layout_store::{layout_store_builtin_default, layout_store_default_path, SavedLayout};
    use lookin::workspace::layouts::*;
    use std::cell::{Cell, RefCell};

    thread_local! {
        static CHANGED: Cell<i32> = const { Cell::new(0) };
        static TITLES: RefCell<String> = const { RefCell::new(String::new()) };
    }

    fn on_changed(_a: App) {
        CHANGED.set(CHANGED.get() + 1);
    }

    fn setup() {
        let _ = std::fs::remove_dir_all(dir().join("lookinfiles"));
        let app = panels_app::setup(&Panels { current: 1, dedicated: false, tree: true, ..Panels::BASE });
        app_events_subscribe(app, AppEvent::LayoutChanged, Some(on_changed));
        CHANGED.set(0);
    }

    /// Terminals of the current workspace's terminal panel
    fn terminals() -> usize {
        let app = app();
        let bx = workspace_box(&app.workspaces.layouts[app.workspaces.current.get() as usize]);
        bx.map_or(0, |b| all_of::<Widget>(b).iter().filter(|w| is_terminal(w)).count())
    }

    fn s(c: &str) -> Option<&str> {
        Some(c)
    }

    fn c(s: &str) -> String {
        s.to_owned()
    }

    pub fn capture_panels() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        {
            let ws = &app.workspaces.layouts[1];
            ws.files_vis.set(false);
            ws.term_vis.set(true);
            ws.right_orient.set(gtk4::Orientation::Vertical);
            ws.main_frac.set(0.25);
            ws.right_frac.set(0.4);
            ws.editor_first.set(true);
            app.settings_update(|s| s.tagbar = true);
            app.editors.tagbar_width.set(-3);
            let mut l = layouts_capture(app, b"Mine");
            assert_eq!(CHANGED.get(), 1);
            let lf = &mut l;
            assert_eq!(s(&lf.name), Some("Mine"));
            assert!(!lf.files_vis);
            assert!(lf.preview_vis && lf.term_vis && lf.stacked && lf.editor_left);
            assert!(!lf.editor_dedicated);
            assert_eq!(lf.main_frac, 0.25);
            assert_eq!(lf.right_frac, 0.4);
            assert_eq!(s(&lf.editor_splits), Some(""));
            assert!(lf.tagbars && lf.editor_tagbar && lf.editor_tagbar_as_is);
            assert_eq!(lf.tagbar_width, 0);
            // Panels only: never an empty window
            lf.files_vis = false;
            lf.preview_vis = false;
            lf.term_vis = false;
            lf.stacked = false;
            lf.main_frac = 0.5;
            layouts_apply_panels(app, Some(&l));
            assert!(ws.preview_vis.get());
            assert!(!(ws.files_vis.get() || ws.term_vis.get()));
            assert_eq!(ws.right_orient.get(), gtk4::Orientation::Horizontal);
            assert_eq!(ws.main_frac.get(), 0.5);
            assert_eq!(SHOWS.get(), 1);
            assert_eq!(SWITCHES.get(), 0);
            layouts_apply_panels(app, None);
            assert_eq!(SHOWS.get(), 1);
            // With the dedicated editor panel, the window is not empty
            app.editors.dedicated.set(true);
            layouts_apply_panels(app, Some(&l));
            assert!(ws.editor_dedicated.get());
            assert!(!ws.preview_vis.get());
        }
        teardown();
    }

    fn notebook_of(w: Option<Widget>) -> Notebook {
        ancestor(w.expect("a page")).expect("a notebook")
    }

    pub fn apply() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        let a: Tab = open_untitled(app, Some(&notebook(app)), EditorMode::Notepad, None).expect("a tab");
        let b: Tab = open_untitled(app, Some(&notebook(app)), EditorMode::Notepad, None).expect("a tab");
        let mut l = SavedLayout::new(b"X");
        let lf = &mut l;
        lf.files_vis = true;
        lf.term_vis = true;
        lf.editor_dedicated = true;
        lf.editor_splits = c("H:0.300([0],[0])");
        lf.terminals = c("H:0.500(T,T)");
        lf.tool_tabs = Vec::from("problems=e1");
        lf.tagbars = true;
        lf.preview_tagbar = true;
        lf.editor_tagbar = true; // shown: the preference becomes TRUE
        layouts_apply(app, &l);
        spin(30);
        assert_eq!(SWITCHES.get(), 1);
        assert!(CHANGED.get() >= 1); // (editor_set_dedicated() emits it too)
        assert!(app.editors.dedicated.get());
        assert!(app.workspaces.layouts[1].editor_dedicated.get() && app.workspaces.layouts[1].term_vis.get());
        assert!(!app.workspaces.layouts[0].term_vis.get());
        let top: gtk4::Paned = to(first(app.editors.panel.get().unwrap()));
        let right: Notebook = to(top.end_child().unwrap());
        assert!(app.pages.problems.is_set());
        assert!(notebook_of(app.pages.problems.get()) == right);
        assert!(notebook_of(a.container.get()) != notebook(app));
        assert!(notebook_of(b.container.get()) != notebook(app));
        assert_eq!(terminals(), 2);
        let settings = std::fs::read_to_string(settings_store_path()).unwrap_or_default();
        assert!(settings.contains("[Preview]\ntagbar=true"));
        assert!(settings.contains("tagbar=true\nminimap"));
        // A layout without tagbars leaves settings.ini alone
        let path = settings_store_path();
        let _ = std::fs::remove_file(&path);
        l.tagbars = false;
        layouts_apply(app, &l);
        assert!(!std::path::Path::new(&path).exists());
        assert_eq!(SWITCHES.get(), 2);
        teardown();
    }

    pub fn preview() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        {
            assert!(!layouts_preview_active());
            let mut p = layouts_preview_begin(app);
            assert!(layouts_preview_active());
            let mut l = SavedLayout::new(b"P");
            l.term_vis = true;
            l.files_vis = false;
            l.terminals = c("T3");
            l.tool_tabs = Vec::from("build=p;problems=p");
            p.show(Some(&l));
            assert_eq!(SHOWS.get(), 1);
            assert_eq!(terminals(), 3);
            assert!(app.pages.build.is_set());
            assert!(app.pages.problems.is_set());
            assert!(app.workspaces.layouts[1].term_vis.get());
            assert!(!app.workspaces.layouts[1].files_vis.get());
            // The start again: the tool tabs it opened close
            p.show(None);
            assert!(!app.pages.build.is_set());
            assert!(!app.pages.problems.is_set());
            assert!(!app.workspaces.layouts[1].term_vis.get());
            assert!(app.workspaces.layouts[1].files_vis.get());
            assert!(!layouts_preview_end(p, None));
            assert!(!layouts_preview_active());
            assert_eq!(SWITCHES.get(), 0);
            assert_eq!(CHANGED.get(), 1); // the capture of the start
                                          // Ended with a layout: applied
            let mut p = layouts_preview_begin(app);
            p.show(Some(&l));
            assert!(layouts_preview_end(p, Some(&l)));
            assert!(!layouts_preview_active());
            assert_eq!(SWITCHES.get(), 1);
            assert_eq!(CHANGED.get(), 3);
            assert_eq!(terminals(), 3);
            assert!(app.pages.build.is_set());
        }
        teardown();
    }

    fn header(list: &gtk4::ListBox, i: i32) -> Option<Widget> {
        list.row_at_index(i).unwrap().header()
    }

    pub fn rows() {
        if no_display() {
            return;
        }
        let mut def = layout_store_builtin_default();
        assert_eq!(def.default_title(), "Default — new workspaces (built-in)");
        def.term_vis = true;
        assert_eq!(def.default_title(), "Default — new workspaces");
        assert_eq!(def.preset_title(), "Default (built-in)");
        let list = &gtk4::ListBox::new();
        for _ in 0..3 {
            let row = layouts_row_new("Name", &def);
            assert!(has_class(&row, "layout-row"));
            let name = first(&row);
            let summary = next(&name);
            assert_eq!(label_text(&name), "Name");
            assert!(has_class(&name, "layout-name"));
            assert_eq!(label_text(&summary).as_bytes(), def.summary());
            assert!(has_class(&summary, "dim-label"));
            assert!(has_class(&summary, "layout-summary"));
            list.append(&row);
        }
        let w = window(list);
        layouts_list_separate_at(list, 2);
        spin(30);
        assert!(header(list, 0).is_none());
        assert!(header(list, 1).is_none());
        assert!(header(list, 2).is_some_and(is::<gtk4::Separator>));
        // The first row never gets one, -1 removes them
        layouts_list_separate_at(list, 0);
        spin(30);
        for i in 0..3 {
            assert!(header(list, i).is_none());
        }
        layouts_list_separate_at(list, 1);
        spin(30);
        assert!(header(list, 1).is_some());
        layouts_list_separate_at(list, -1);
        list.invalidate_headers();
        spin(30);
        assert!(header(list, 1).is_none());
        w.destroy();
    }

    // ---- the dialog --------------------------------------------------------

    #[derive(Clone, Copy)]
    struct Answer {
        /// row to select in the list, -1: keep
        row: i32,
        /// response given
        response: ResponseType,
        /// typed in the entry first (None: none)
        text: Option<&'static str>,
    }

    const fn ans(row: i32, response: ResponseType, text: Option<&'static str>) -> Answer {
        Answer { row, response, text }
    }

    /// The last visible dialog of the window, depth first
    fn find_dialog() -> Option<AppDialog> {
        all_of::<AppDialog>(win()).into_iter().rfind(|d| d.get_visible())
    }

    /// The dialog shown answered with the next answer, dismissed without one
    fn drive(answers: &mut std::vec::IntoIter<Answer>) {
        let Some(dialog) = find_dialog() else { return };
        let title = nth::<gtk4::Label>(&dialog, 0).text();
        TITLES.with_borrow_mut(|t| t.push_str(&format!("{title}|")));
        let Some(a) = answers.next() else { return dismiss_top(&win()) };
        if let (Some(list), true) = (find::<gtk4::ListBox>(&dialog), a.row >= 0) {
            list.select_row(list.row_at_index(a.row).as_ref());
        }
        if let (Some(entry), Some(text)) = (find::<gtk4::Entry>(&dialog), a.text) {
            entry.set_text(text);
        }
        dialog.response(a.response);
    }

    fn run_dialog(answers: &[Answer]) {
        #[allow(clippy::unnecessary_to_owned)] // the source keeps them
        let mut answers = answers.to_vec().into_iter();
        TITLES.with_borrow_mut(String::clear);
        while_ticking(20, move || drive(&mut answers), || layouts_show_dialog(app()));
    }

    fn titles() -> String {
        TITLES.with_borrow(|t| t.clone())
    }

    const SAVE: ResponseType = ResponseType::Other(1);
    const DELETE: ResponseType = ResponseType::Other(2);

    pub fn dialog() {
        if no_display() {
            return;
        }
        setup();
        let app = app();
        {
            let path = String::from_utf8(layout_store_default_path()).unwrap();
            let text = || std::fs::read_to_string(&path).unwrap_or_default();
            app.workspaces.layouts[1].term_vis.set(true); // not the built-in default
                                                          // Save Current… on the default's row: "Default" suggested,
                                                          // replaced after the confirmation (Cancel first, then Replace)
            run_dialog(&[
                ans(0, SAVE, None),
                ans(-1, ResponseType::Ok, None),
                ans(-1, ResponseType::Cancel, None),
                ans(-1, ResponseType::Ok, Some("default")),
                ans(-1, ResponseType::Ok, None),
                ans(-1, ResponseType::Close, None),
            ]);
            assert_eq!(
                titles(),
                "Workspace Layouts|Save Layout|Replace Default Layout|Save Layout|Replace Default Layout|Workspace Layouts|"
            );
            assert!(text().contains("[Default]\n"));
            // A new name (blank names asked again), then the same name: replaced
            run_dialog(&[
                ans(1, SAVE, None),
                ans(-1, ResponseType::Ok, Some("  ")),
                ans(-1, ResponseType::Ok, Some(" Mine ")),
                ans(-1, SAVE, None),
                ans(-1, ResponseType::Ok, Some("Mine")),
                ans(-1, ResponseType::Ok, None),
                ans(-1, ResponseType::Close, None),
            ]);
            assert_eq!(
                titles(),
                "Workspace Layouts|Save Layout|Save Layout|Workspace Layouts|Save Layout|Replace Layout|Workspace Layouts|"
            );
            assert!(text().contains("Name=Mine\n"));
            // A preset's name: confirmed as the built-in replaced
            run_dialog(&[
                ans(-1, SAVE, None),
                ans(-1, ResponseType::Ok, Some("Code")),
                ans(-1, ResponseType::Ok, None),
                ans(-1, ResponseType::Close, None),
            ]);
            assert_eq!(titles(), "Workspace Layouts|Save Layout|Replace Layout|Workspace Layouts|");
            assert!(text().contains("Name=Code\n"));
            // Delete Mine (row 1) after its confirmation; Reset the default
            run_dialog(&[
                ans(1, DELETE, None),
                ans(-1, ResponseType::Ok, None),
                ans(0, DELETE, None),
                ans(-1, ResponseType::Ok, None),
                ans(-1, ResponseType::Close, None),
            ]);
            assert_eq!(
                titles(),
                "Workspace Layouts|Delete Layout|Workspace Layouts|Reset Default Layout|Workspace Layouts|"
            );
            let t = text();
            assert!(!t.contains("Name=Mine\n"));
            assert!(!t.contains("[Default]"));
            assert!(t.contains("Name=Code\n"));
            // Apply a preset (the last row: Focus, preview only)
            assert_eq!(SWITCHES.get(), 0);
            run_dialog(&[ans(3, ResponseType::Ok, None)]);
            assert_eq!(SWITCHES.get(), 1);
            assert!(!app.workspaces.layouts[1].files_vis.get());
            assert!(app.workspaces.layouts[1].preview_vis.get());
            // Dismissed, NULL, out of range: nothing
            run_dialog(&[]);
            app.workspaces.current.set(2);
            layouts_show_dialog(app);
            app.workspaces.current.set(1);
            assert_eq!(SWITCHES.get(), 1);
        }
        teardown();
    }
}
