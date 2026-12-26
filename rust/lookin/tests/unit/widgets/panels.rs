//! panels: the navigation style of each mode, the explorer's default width,
//! the workspace width and its fallbacks, the focused-panel and
//! focused-notebook highlights (the notebook of the editor focused last;
//! one out of the list ignored), a handle drag (pressed on the separator:
//! the size badge, the fraction recorded into the workspace, the layout
//! events; released: the badge hidden) and the fraction of another paned
//! kept on it. The drag is told through the click gesture's signals. Needs
//! a display: skipped without one.

use crate::support::display::no_display;
use crate::support::gui::{children, click_of, first, label_text, press, release, render, window};
use crate::support::Suite;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::App;
use lookin::core::nav_keys::NavStyle;
use lookin::core::view_modes::EditorMode;
use lookin::widgets::panels::*;
use std::cell::Cell;

pub const SUITE: Suite = Suite {
    name: "panels",
    display: true,
    cases: &[("nav_style", nav_style), ("width", width), ("highlight", highlight), ("drag", drag)],
    ..Suite::BASE
};

// NavStyle (nav_keys.rs)

thread_local! {
    static EMITS: Cell<u32> = const { Cell::new(0) };
}

fn emits() -> u32 {
    EMITS.with(|e| e.get())
}

fn on_layout(_app: App) {
    EMITS.with(|e| e.set(e.get() + 1));
}

fn css(w: &impl IsA<Widget>, class: &str) -> bool {
    w.has_css_class(class)
}

fn nav_style() {
    let app = crate::support::app::app_new();
    app.editors.default_mode.set(EditorMode::Vim);
    assert_eq!(app_nav_style(app), NavStyle::Vim);
    app.editors.default_mode.set(EditorMode::Emacs);
    assert_eq!(app_nav_style(app), NavStyle::Emacs);
    app.editors.default_mode.set(EditorMode::Orgmode);
    assert_eq!(app_nav_style(app), NavStyle::Emacs);
    app.editors.default_mode.set(EditorMode::Notepad);
    assert_eq!(app_nav_style(app), NavStyle::Notepad);
    assert_eq!(explorer_default_width(&app.explorer.panel), 0);
    assert!(!panels_resizing(app));
    panels_free(app);
}

fn width() {
    if no_display() {
        return;
    }
    let app = crate::support::app::app_new();
    assert_eq!(app.frame.workspace_width(), 0);
    // Not laid out: the main paned (0) and a help panel shown but not
    // measured yet (400)
    let main_paned = gtk4::Paned::new(gtk4::Orientation::Horizontal);
    let help = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    app.frame.main_paned.set(Some(&main_paned));
    app.frame.help_window.set(Some(help.upcast_ref()));
    assert_eq!(app.frame.workspace_width(), 400);
    help.set_visible(false);
    assert_eq!(app.frame.workspace_width(), 0);
    // Laid out: the workspace box first
    let workspace_hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    app.frame.hbox.set(Some(workspace_hbox.upcast_ref()));
    workspace_hbox.set_size_request(500, 100);
    let win = window(&workspace_hbox);
    render(&workspace_hbox);
    assert_eq!(app.frame.workspace_width(), workspace_hbox.width());
    assert!(app.frame.workspace_width() >= 500);
    // Too narrow: the window
    workspace_hbox.set_size_request(40, 100);
    win.set_default_size(40, 100);
    render(&workspace_hbox);
    app.frame.window.set(Some(win.upcast_ref()));
    if workspace_hbox.width() <= 60 && win.width() > 60 {
        assert_eq!(app.frame.workspace_width(), win.width());
    }
    win.destroy();
}

/// A field in a new notebook page
fn page(nb: &gtk4::Notebook) -> Widget {
    let e = gtk4::Entry::new();
    nb.append_page(&e, None::<&Widget>);
    e.upcast()
}

fn highlighted(app: App) -> bool {
    update_active_panel_highlight(app)
}

fn highlight() {
    if no_display() {
        return;
    }
    let app = crate::support::app::app_new();
    let left_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    app.explorer.panel.set(Some(left_vbox.upcast_ref()));
    let left_field = gtk4::Entry::new();
    left_vbox.append(&left_field);
    let editor_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    app.editors.panel.set(Some(editor_box.upcast_ref()));
    let editor_button = gtk4::Button::with_label("x");
    editor_box.append(&editor_button);
    let nb_a = gtk4::Notebook::new();
    let nb_b = gtk4::Notebook::new();
    let _field_a = &page(&nb_a);
    let field_b = &page(&nb_b);
    editor_box.append(&nb_a);
    editor_box.append(&nb_b);
    let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    top.append(&left_vbox);
    top.append(&editor_box);
    let outside = gtk4::Entry::new();
    top.append(&outside);
    let win = window(&top);
    app.frame.window.set(Some(win.upcast_ref()));

    field_b.grab_focus();
    assert!(highlighted(app));
    assert!(css(&editor_box, "panel-focused"));
    assert!(css(&nb_b, "notebook-focused"));
    assert!(!css(&nb_a, "notebook-focused"));
    // The same panel: FALSE
    assert!(!highlighted(app));
    // Another panel
    left_field.grab_focus();
    assert!(highlighted(app));
    assert!(css(&left_vbox, "panel-focused"));
    assert!(!css(&editor_box, "panel-focused"));
    assert!(!css(&nb_b, "notebook-focused"));

    // Focus in the panel outside the notebooks: the notebook of the editor
    // focused last, when it is in the list, else the first one
    let tab = crate::support::editor::tab_new(None, None);
    tab.container.set(Some(field_b.upcast_ref()));
    // (a tab no list owns is no last focused tab)
    app.set_last_focused(Some(&tab));
    assert!(app.editors.last_focused().is_none());
    editor_button.grab_focus();
    assert!(highlighted(app));
    assert!(css(&nb_a, "notebook-focused"));
    assert!(!css(&nb_b, "notebook-focused"));
    crate::support::editor::list_set(&app.editors.tabs, std::slice::from_ref(&tab));
    app.set_last_focused(Some(&tab));
    assert!(!highlighted(app));
    assert!(css(&nb_b, "notebook-focused"));
    assert!(!css(&nb_a, "notebook-focused"));
    // The last editor's notebook in another panel: the first one of this
    // panel
    let nb_left = gtk4::Notebook::new();
    let field_left = &page(&nb_left);
    left_vbox.append(&nb_left);
    tab.container.set(Some(field_left.upcast_ref()));
    assert!(!highlighted(app));
    assert!(css(&nb_a, "notebook-focused"));
    assert!(!css(&nb_left, "notebook-focused"));
    tab.container.set(Some(field_b.upcast_ref()));
    assert!(!highlighted(app));
    assert!(css(&nb_b, "notebook-focused"));

    // Outside every panel
    outside.grab_focus();
    assert!(highlighted(app));
    assert!(!css(&editor_box, "panel-focused"));
    assert!(!css(&nb_b, "notebook-focused"));
    assert!(!highlighted(app));
    app.editors.tabs.borrow_mut().clear();
    win.destroy();
    panels_free(app);
    assert!(!panels_has_state(app));
    drop(tab);
}

/// The badge: the overlay's child named dim-window
fn badge(overlay: &gtk4::Overlay) -> Widget {
    children(overlay).into_iter().find(|c| c.widget_name() == "dim-window").expect("the badge")
}

fn sized(w: i32) -> gtk4::Box {
    let b = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    b.set_size_request(w, 200);
    b.set_hexpand(true);
    b
}

fn drag() {
    if no_display() {
        return;
    }
    let app = crate::support::app::app_new();
    EMITS.with(|e| e.set(0));
    app_events_subscribe(app, AppEvent::LayoutChanged, Some(on_layout));
    app.workspaces.count.set(1);
    app.workspaces.current.set(0);
    let ws = &app.workspaces.layouts[0];
    ws.files_vis.set(true);
    ws.preview_vis.set(true);
    let left_vbox = sized(100);
    app.explorer.panel.set(Some(left_vbox.upcast_ref()));
    let main_paned = gtk4::Paned::new(gtk4::Orientation::Horizontal);
    app.frame.main_paned.set(Some(&main_paned));
    let other = gtk4::Paned::new(gtk4::Orientation::Horizontal);
    other.set_start_child(Some(&sized(50)));
    other.set_end_child(Some(&sized(50)));
    main_paned.set_start_child(Some(&left_vbox));
    main_paned.set_end_child(Some(&other));
    let workspace_hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    app.frame.hbox.set(Some(workspace_hbox.upcast_ref()));
    workspace_hbox.append(&main_paned);
    main_paned.set_hexpand(true);
    workspace_hbox.set_size_request(600, 200);
    let overlay = gtk4::Overlay::new();
    overlay.set_child(Some(&workspace_hbox));
    panels_size_popup_attach(app, &overlay);
    for p in [&main_paned, &other] {
        wire_paned_controllers(p, app);
    }
    assert!(main_paned.is_wide_handle());
    let win = window(&overlay);
    app.frame.window.set(Some(win.upcast_ref()));
    main_paned.set_position(200);
    render(&overlay);
    // Not dragging: a position set by the program is not recorded
    assert_eq!(ws.main_frac.get(), 0.0);
    assert_eq!(emits(), 0);

    // Pressed on the separator: dragging, the badge shown
    let click = &click_of(&main_paned, 0);
    let x = (main_paned.position() + 2) as f64;
    press(click, 1, x, 100.0);
    assert!(panels_resizing(app));
    let b = &badge(&overlay);
    assert!(b.get_visible());
    let text = label_text(first(b));
    assert!(text.contains("\u{d7}"));
    assert!(text.contains("  |  "));
    // Moved: the share recorded, a layout event
    main_paned.set_position(300);
    let total = app.frame.workspace_width();
    assert!((ws.main_frac.get() - 300.0 / total as f64).abs() <= 1e-9);
    assert_eq!(emits(), 1);
    // Kept 5 % from the edges
    main_paned.set_position(1);
    assert_eq!(ws.main_frac.get(), 0.05);
    // Released: no longer dragging, the badge hidden
    release(click, 1, x, 100.0);
    assert!(!panels_resizing(app));
    assert!(!b.get_visible());
    let after = emits();
    main_paned.set_position(250);
    assert_eq!(emits(), after);

    // Pressed far from the separator: no drag
    press(click, 1, 590.0, 100.0);
    assert!(!panels_resizing(app));

    // Another paned: its share kept on it
    render(&overlay);
    let click2 = &click_of(&other, 0);
    let x2 = (other.position() + 2) as f64;
    press(click2, 1, x2, 100.0);
    assert!(panels_resizing(app));
    let len = other.width();
    other.set_position(len / 4);
    let frac = lookin::gtk_glue::paned_frac_data(&other).expect("the share");
    assert!((frac - (len / 4) as f64 / len as f64).abs() <= 1e-9);
    release(click2, 1, x2, 100.0);

    win.destroy();
    panels_free(app);
    app_events_free(app);
}
