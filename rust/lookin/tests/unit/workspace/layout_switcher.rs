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
    init: Some(crate::support::panels_app::init),
    fini: Some(crate::support::panels_app::fini),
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
    use crate::support::app::{self as fixture, spin};
    use crate::support::display::no_display;
    use crate::support::gui::{all_of, click, controllers, emit, find, key_to, last, nth};
    use crate::support::panels_app::{self, app, win, Panels, SHOWS, SWITCHES};
    use gtk4::prelude::*;
    use gtk4::{gdk, glib};
    use lookin::core::app_events::app_events_subscribe;
    use lookin::core::app_events::AppEvent;
    use lookin::core::app_types::App;
    use lookin::core::view_modes::EditorMode;
    use lookin::editor::editor::open_untitled;
    use lookin::widgets::dialog::{dismiss_top, is_open};
    use lookin::workspace::editor_layout::editor_layout_file_count;
    use lookin::workspace::layout_store::layout_store_default_path;
    use lookin::workspace::layout_switcher::layout_switcher_show;
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;
    use std::time::Duration;

    thread_local! {
        static QUITS: Cell<i32> = const { Cell::new(0) };
        static DIALOGS: Cell<i32> = const { Cell::new(0) };
        static DISMISSER: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
    }

    fn on_quit(_app: App) {
        QUITS.set(QUITS.get() + 1);
    }

    fn setup(button: bool) {
        let app = panels_app::setup(&Panels { tree: true, button: Some(button), ..Panels::BASE });
        app_events_subscribe(app, AppEvent::Quit, Some(on_quit));
        QUITS.set(0);
        DIALOGS.set(0);
        // The Edit Layouts dialog runs its own loop: counted and dismissed
        let win = win();
        DISMISSER.set(Some(glib::timeout_add_local(Duration::from_millis(20), move || {
            if is_open(&win) {
                DIALOGS.set(DIALOGS.get() + 1);
                dismiss_top(&win);
            }
            glib::ControlFlow::Continue
        })));
        spin(50);
    }

    fn teardown() {
        spin(30);
        DISMISSER.take().expect("a source").remove();
        panels_app::teardown();
    }

    fn popover() -> Option<gtk4::Popover> {
        find(app().workspaces.button.get().unwrap())
    }

    /// The switcher closed (polled: the workspace re-applied under load)
    fn wait_closed() {
        spin(30);
        for _ in 0..300 {
            if popover().is_none() {
                break;
            }
            spin(10);
        }
    }

    fn list() -> gtk4::ListBox {
        nth(popover().expect("the switcher"), 0)
    }

    fn row(i: i32) -> gtk4::ListBoxRow {
        list().row_at_index(i).expect("a row")
    }

    fn rows() -> usize {
        all_of::<gtk4::ListBoxRow>(list()).len()
    }

    fn selected() -> i32 {
        list().selected_row().map_or(-1, |r| r.index())
    }

    fn row_title(i: i32) -> String {
        nth::<gtk4::Label>(row(i), 0).text().into()
    }

    fn header(i: i32) -> Option<gtk4::Widget> {
        row(i).header()
    }

    fn select(i: i32) {
        list().select_row(Some(&row(i)));
    }

    fn key(keyval: i32, mods: u32) -> bool {
        // by any of them (the popover has its own)
        let keys = controllers::<gtk4::EventControllerKey>(popover().unwrap());
        keys.iter().filter(|k| key_to(k, keyval, mods)).count() > 0
    }

    fn close_switcher() {
        popover().unwrap().popdown();
        wait_closed();
        assert!(popover().is_none());
    }

    fn files_vis() -> bool {
        app().workspaces.layouts[app().workspaces.current.get() as usize].files_vis.get()
    }

    fn write_layouts(contents: Option<&str>) {
        let path = PathBuf::from(String::from_utf8(layout_store_default_path()).unwrap());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        match contents {
            Some(c) => std::fs::write(&path, c).unwrap(),
            None => {
                let _ = std::fs::remove_file(&path);
            }
        }
    }

    fn show() {
        layout_switcher_show(app());
    }

    fn set_ws(i: i32) {
        app().workspaces.current.set(i);
    }

    const KEY_L_UPPER: i32 = gdk::ffi::GDK_KEY_L;
    const KEY_Q_UPPER: i32 = gdk::ffi::GDK_KEY_Q;
    const KEY_L: i32 = gdk::ffi::GDK_KEY_l;
    const KEY_Q: i32 = gdk::ffi::GDK_KEY_q;
    const KEY_X: i32 = gdk::ffi::GDK_KEY_x;
    const SHIFT: u32 = gdk::ffi::GDK_SHIFT_MASK;
    const CONTROL: u32 = gdk::ffi::GDK_CONTROL_MASK;
    const ALT: u32 = gdk::ffi::GDK_ALT_MASK;

    pub fn no_button() {
        if no_display() {
            return;
        }
        setup(false);
        write_layouts(None);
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
        assert!(popover().is_none());
        assert_eq!(DIALOGS.get(), 1);
        // No button at all
        let button = app().workspaces.button.get();
        app().workspaces.button.clear();
        show();
        spin(30);
        assert_eq!(DIALOGS.get(), 2);
        app().workspaces.button.set(button.as_ref());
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
        assert!(popover().is_none());
        assert_eq!(DIALOGS.get(), 0);
        show();
        spin(30);
        assert!(popover().is_some());
        assert!(popover().unwrap().get_visible());
        // Current, Default, Mine, then the presets Code, Terminal, Focus
        assert_eq!(rows(), 6);
        assert_eq!(row_title(0), "Current Layout");
        assert_eq!(row_title(2), "Mine");
        assert_eq!(row_title(5), "Focus (built-in)");
        assert_eq!(selected(), 0);
        // The presets separated from the saved ones
        assert!(header(3).is_some());
        assert!(header(2).is_none());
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
        assert_ne!(row_title(1), "Auto");
        close_switcher();
        // (the preview notebook: closing put the editor panel back anew)
        open_untitled(app(), Some(&fixture::notebook(app())), EditorMode::Notepad, None);
        open_untitled(app(), Some(&fixture::notebook(app())), EditorMode::Notepad, None);
        spin(30);
        assert_eq!(editor_layout_file_count(app()), 2);
        show();
        spin(30);
        assert_eq!(rows(), 6);
        assert_eq!(row_title(2), "Auto (built-in)");
        assert!(header(2).is_some());
        close_switcher();
        // A saved layout named Auto takes its place
        write_layouts(Some("[Layout 1]\nName=Auto\nExplorer=false\n"));
        show();
        spin(30);
        assert_eq!(rows(), 6);
        assert_eq!(row_title(2), "Auto");
        assert!(header(2).is_none());
        assert!(header(3).is_some());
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
        assert!(row(4).has_focus());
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

    fn activate(i: i32) {
        emit(&row(i), "activate");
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
        assert!(popover().is_none());
        assert!(!files_vis());
        assert_eq!(SWITCHES.get(), 1);
        // Activating the current one changes nothing
        show();
        spin(30);
        activate(0);
        wait_closed();
        assert!(popover().is_none());
        assert!(!files_vis());
        assert_eq!(SWITCHES.get(), 1);
        // Ctrl+Q (any shift): closes and quits
        show();
        spin(30);
        assert!(key(KEY_Q_UPPER, CONTROL | SHIFT));
        spin(30);
        assert_eq!(QUITS.get(), 1);
        assert!(popover().is_none());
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
        let content = popover().unwrap().child().unwrap();
        click(all_of::<gtk4::Button>(content).last().expect("Edit Layouts…"));
        wait_closed();
        assert!(popover().is_none());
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
        let motion = controllers::<gtk4::EventControllerMotion>(list()).pop().expect("a motion controller");
        let r = row(4).compute_bounds(&list()).unwrap();
        let y = (r.y() + r.height() / 2.0) as f64;
        // Entering over a row selects it, focuses it, previews it
        motion.emit_by_name::<()>("enter", &[&5.0f64, &y]);
        assert_eq!(selected(), 4);
        assert!(row(4).has_focus());
        spin(200);
        assert!(!files_vis());
        // Moving within the selected row keeps the focus where it is
        last(popover().unwrap().child().unwrap()).grab_focus();
        motion.emit_by_name::<()>("motion", &[&5.0f64, &y]);
        assert!(!row(4).has_focus());
        // Below the rows: nothing
        motion.emit_by_name::<()>("motion", &[&5.0f64, &5000.0f64]);
        assert_eq!(selected(), 4);
        close_switcher();
        spin(200);
        assert!(files_vis());
        teardown();
    }
}
