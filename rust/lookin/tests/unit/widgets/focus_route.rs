//! focus_route: the area of the focus (explorer, preview, page, editor
//! tab, terminal), the tab of a page, tab steps over hidden pages, the
//! widget a page focuses, the panes given the focus back when a page
//! closes, the history held, Escape back from the Preview page, panel
//! actions as events, and the keys of a list page and of its filter field
//! (their controllers called as GTK would). Needs a display: skipped
//! without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{self, capture_key, window};
use crate::support::Suite;
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::*;
use lookin::core::app_types::App;
use lookin::core::app_types::Tab;
use lookin::core::nav_keys::NavAction;
use lookin::core::nav_keys::NavPrefix;
use lookin::core::view_modes::EditorMode;
use lookin::widgets::focus_route::FocusArea;
use lookin::widgets::focus_route::{self, *};
use std::cell::Cell;

pub const SUITE: Suite = Suite {
    name: "focus_route",
    display: true,
    cases: &[
        ("get", get),
        ("step_tab", step_tab),
        ("focus_page", focus_page),
        ("return", return_case),
        ("preview_back", preview_back),
        ("panel_action", panel_action),
        ("list_keys", list_keys),
        ("vim_prefix", vim_prefix),
    ],
    ..Suite::BASE
};

// NavAction, NavPrefix (nav_keys.rs)

struct World {
    app: App,
    win: gtk4::Window,
    moved: glib::SignalHandlerId,
    explorer: gtk4::ListView,
    preview_nb: gtk4::Notebook,
    list_page: gtk4::Box,
    list: gtk4::ListView,
    filter: gtk4::Entry,
    sel: gtk4::SingleSelection,
    marked: gtk4::Entry,
    editor_nb: gtk4::Notebook,
    tabs: [Tab; 2],
    terms: gtk4::Notebook,
    term: gtk4::Entry,
}

thread_local! {
    static EMITTED: [Cell<i32>; 3] = const { [Cell::new(0), Cell::new(0), Cell::new(0)] };
}

fn emitted(i: usize) -> i32 {
    EMITTED.with(|e| e[i].get())
}

fn on_next(_app: App) {
    EMITTED.with(|e| e[0].set(e[0].get() + 1));
}

fn on_prev(_app: App) {
    EMITTED.with(|e| e[1].set(e[1].get() + 1));
}

fn on_close(_app: App) {
    EMITTED.with(|e| e[2].set(e[2].get() + 1));
}

fn new_list(n: usize) -> (gtk4::ListView, gtk4::SingleSelection) {
    let sel = gtk4::SingleSelection::new(Some(gtk4::StringList::new(&vec!["row"; n])));
    sel.set_autoselect(false);
    sel.set_can_unselect(true);
    sel.set_selected(gtk4::INVALID_LIST_POSITION);
    let f = gtk4::SignalListItemFactory::new();
    f.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk4::ListItem>().unwrap();
        item.set_child(Some(&gtk4::Label::new(Some("row"))));
    });
    (gtk4::ListView::new(Some(sel.clone()), Some(f)), sel)
}

fn world() -> World {
    EMITTED.with(|e| e.iter().for_each(|c| c.set(0)));
    let app = crate::support::app::app_new();
    app_events_subscribe(app, AppEvent::FocusNextPanel, Some(on_next));
    app_events_subscribe(app, AppEvent::FocusPrevPanel, Some(on_prev));
    app_events_subscribe(app, AppEvent::CloseTab, Some(on_close));
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);

    let (explorer, _) = new_list(5);
    app.explorer.tree_view.set(Some(explorer.upcast_ref()));
    row.append(&explorer);

    let preview_nb = gtk4::Notebook::new();
    app.frame.notebook.set(Some(&preview_nb));
    let preview = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let text_view = gtk4::TextView::new();
    app.preview.text_view.set(Some(&text_view));
    mark_nav(&text_view);
    preview.append(&text_view);
    preview_nb.append_page(&preview, None::<&Widget>);
    let list_page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let filter = gtk4::Entry::new();
    list_page.append(&filter);
    let (list, sel) = new_list(100);
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_child(Some(&list));
    scroll.set_size_request(200, 200);
    list_page.append(&scroll);
    attach_list(app, &list, &sel);
    list_search(app, &list, Some(filter.upcast_ref()));
    preview_nb.append_page(&list_page, None::<&Widget>);
    let hidden_page = gtk4::Button::new();
    preview_nb.append_page(&hidden_page, None::<&Widget>);
    hidden_page.set_visible(false);
    let marked_page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    marked_page.append(&gtk4::Button::with_label("first"));
    let marked = gtk4::Entry::new();
    mark_focus(&marked);
    marked_page.append(&marked);
    preview_nb.append_page(&marked_page, None::<&Widget>);
    attach_notebook(app, &preview_nb);
    row.append(&preview_nb);

    let editor_nb = gtk4::Notebook::new();
    editor_nb.set_group_name(Some("editor-tabs"));
    let tabs = [crate::support::editor::tab_new(None, None), crate::support::editor::tab_new(None, None)];
    for t in &tabs {
        let (container, view) = (gtk4::Box::new(gtk4::Orientation::Vertical, 0), gtk4::TextView::new());
        container.append(&view);
        editor_nb.append_page(&container, None::<&Widget>);
        t.container.set(Some(container.upcast_ref()));
        t.view.set(Some(&view));
        crate::support::editor::list_push(&app.editors.tabs, t);
    }
    row.append(&editor_nb);

    let terms = gtk4::Notebook::new();
    terms.set_group_name(Some("term-tabs"));
    let term = gtk4::Entry::new();
    mark_nav(&term);
    terms.append_page(&term, None::<&Widget>);
    row.append(&terms);

    let win = window(&row);
    app.frame.window.set(Some(win.upcast_ref()));
    let moved = win.connect_focus_widget_notify(move |_| focus_changed(app));
    spin(50);
    World { app, win, moved, explorer, preview_nb, list_page, list, filter, sel, marked, editor_nb, tabs, terms, term }
}

fn world_free(w: World) {
    w.win.disconnect(w.moved);
    // The program's window outlives its idles; this one does not
    w.app.frame.window.clear();
    w.win.destroy();
    spin(30);
    w.app.editors.tabs.borrow_mut().clear();
    // app (and the tabs) leaked: an idle of the module may still name it
}

fn tab(w: &World, i: usize) -> Tab {
    w.tabs[i].clone()
}

fn view(w: &World, i: usize) -> Widget {
    w.tabs[i].view.widget().unwrap()
}

fn container(w: &World, i: usize) -> Widget {
    w.tabs[i].container.get().unwrap()
}

fn text_view(w: &World) -> Widget {
    w.app.preview.text_view.widget().unwrap()
}

fn focus_in(w: &World, wid: &impl AsRef<Widget>) -> bool {
    gui::focus_in(&w.win, wid)
}

fn get() {
    if no_display() {
        return;
    }
    let w = world();
    w.explorer.grab_focus();
    assert_eq!(focus_route::get(w.app).area, FocusArea::Explorer);

    text_view(&w).grab_focus();
    let info = focus_route::get(w.app);
    assert_eq!(info.area, FocusArea::Preview);
    assert!(info.nav_keys);
    assert!(info.notebook.as_ref() == Some(&w.preview_nb));

    view(&w, 1).grab_focus();
    let info = focus_route::get(w.app);
    assert_eq!(info.area, FocusArea::Editor);
    assert!(crate::support::editor::is_tab(&info.tab, &tab(&w, 1)));
    assert!(info.page.as_ref() == Some(&container(&w, 1)));
    assert!(!info.nav_keys);
    assert!(crate::support::editor::is_tab(focus_route::page_tab(w.app, &container(&w, 0)), &tab(&w, 0)));
    assert!(focus_route::page_tab(w.app, w.list_page.upcast_ref()).is_none());

    // A terminal page: none of the areas, its mark dropped
    w.term.grab_focus();
    let info = focus_route::get(w.app);
    assert_eq!(info.area, FocusArea::None);
    assert!(!info.nav_keys);
    world_free(w);
}

fn step(w: &World, nb: &gtk4::Notebook, step: i32, focus: bool) -> bool {
    focus_route::step_tab(w.app, nb, step, focus)
}

fn current(nb: &gtk4::Notebook) -> u32 {
    nb.current_page().unwrap()
}

fn set_current(nb: &gtk4::Notebook, n: u32) {
    nb.set_current_page(Some(n));
}

fn step_tab() {
    if no_display() {
        return;
    }
    let w = world();
    let nb = &w.preview_nb;
    set_current(nb, 1);
    // Page 2 is hidden: 1 -> 3
    assert!(step(&w, nb, 1, true));
    assert_eq!(current(nb), 3);
    spin(20);
    // The page's marked widget took the focus
    assert!(w.marked.has_focus() || focus_in(&w, &w.marked));
    // Wraps around: 3 -> 0
    assert!(step(&w, nb, 1, false));
    assert_eq!(current(nb), 0);
    assert!(step(&w, nb, -1, false));
    assert_eq!(current(nb), 3);
    assert!(!step(&w, &w.terms, 1, true));
    world_free(w);
}

fn focus_page() {
    if no_display() {
        return;
    }
    let w = world();
    focus_route::focus_page(w.app, &container(&w, 0));
    assert!(view(&w, 0).has_focus());
    set_current(&w.preview_nb, 0);
    focus_route::focus_page(w.app, &w.preview_nb.nth_page(Some(0)).unwrap());
    assert!(text_view(&w).has_focus());
    // A list page: its list (not the filter field above it)
    set_current(&w.preview_nb, 1);
    spin(20);
    w.sel.set_selected(3);
    focus_route::focus_page(w.app, w.list_page.upcast_ref());
    assert!(focus_in(&w, &w.list));
    world_free(w);
}

fn return_target(w: &World, i: usize) -> Option<Widget> {
    focus_route::return_target(w.app, &container(w, i))
}

fn return_case() {
    if no_display() {
        return;
    }
    let w = world();
    // (The window may have put its first focus there already: no change)
    text_view(&w).grab_focus();
    spin(10);
    w.explorer.grab_focus();
    spin(10);
    view(&w, 0).grab_focus();
    spin(10);
    // The pane before the tab: the explorer
    let target = return_target(&w, 0);
    assert!(target.as_ref() == Some(w.explorer.upcast_ref()));
    assert!(return_target(&w, 1).is_none()); // not focused there
    let closed = container(&w, 0);
    w.editor_nb.remove_page(Some(0));
    crate::support::editor::list_remove(&w.app.editors.tabs, &tab(&w, 0));
    return_focus(w.app, target, &closed);
    assert!(focus_in(&w, &w.explorer)); // a row of the list, or the list

    // Held (calls nest): the preview focused is not recorded; the pane
    // before the tab is then still the explorer
    hold_history(&w.app.frame.window, true);
    hold_history(&w.app.frame.window, true);
    hold_history(&w.app.frame.window, false);
    text_view(&w).grab_focus();
    spin(10);
    hold_history(&w.app.frame.window, false);
    hold_history(&w.app.frame.window, false); // never below 0:
    hold_history(&w.app.frame.window, true); // held again
    w.term.grab_focus(); // not recorded
    spin(10);
    hold_history(&w.app.frame.window, false);
    view(&w, 1).grab_focus();
    spin(10);
    let t2 = return_target(&w, 1);
    assert!(t2.as_ref() == Some(w.explorer.upcast_ref()));
    w.explorer.grab_focus();
    spin(10);
    assert!(return_target(&w, 1).is_none()); // the focus left
    world_free(w);
}

fn back(w: &World) -> bool {
    focus_route::preview_back(w.app)
}

fn preview_from(w: &World, from: &impl IsA<Widget>) {
    focus_route::preview_from(w.app, Some(from.upcast_ref()));
}

fn preview_back() {
    if no_display() {
        return;
    }
    let w = world();
    assert!(!back(&w));
    view(&w, 1).grab_focus();
    spin(10);
    preview_from(&w, &view(&w, 1));
    spin(10);
    assert!(text_view(&w).has_focus());
    assert!(back(&w));
    assert!(view(&w, 1).has_focus());
    assert!(!back(&w)); // once
                        // The focus left the preview: no way back
    preview_from(&w, &w.explorer);
    spin(10);
    view(&w, 1).grab_focus();
    spin(10);
    assert!(!back(&w));
    world_free(w);
}

fn panel_action() {
    if no_display() {
        return;
    }
    let w = world();
    focus_route::panel_action(w.app, None, NavAction::PanelNext);
    focus_route::panel_action(w.app, None, NavAction::PanelPrev);
    focus_route::panel_action(w.app, None, NavAction::TabClose);
    focus_route::panel_action(w.app, None, NavAction::Down);
    assert_eq!(emitted(0), 1);
    assert_eq!(emitted(1), 1);
    assert_eq!(emitted(2), 1);
    set_current(&w.editor_nb, 0);
    focus_route::panel_action(w.app, Some(&view(&w, 0)), NavAction::TabNext);
    assert_eq!(current(&w.editor_nb), 1);
    world_free(w);
}

fn selected(w: &World) -> u32 {
    w.sel.selected()
}

fn list_keys() {
    if no_display() {
        return;
    }
    let w = world();
    set_current(&w.preview_nb, 1);
    spin(30);
    w.app.editors.default_mode.set(EditorMode::Notepad); // Notepad
    assert!(capture_key(&w.list, gdk::GDK_KEY_Down, 0));
    assert_eq!(selected(&w), 0); // none: the first
    capture_key(&w.list, gdk::GDK_KEY_Down, 0);
    capture_key(&w.list, gdk::GDK_KEY_Down, 0);
    assert_eq!(selected(&w), 2);
    capture_key(&w.list, gdk::GDK_KEY_Up, 0);
    assert_eq!(selected(&w), 1);
    capture_key(&w.list, gdk::GDK_KEY_End, gdk::GDK_CONTROL_MASK);
    assert_eq!(selected(&w), 99);
    capture_key(&w.list, gdk::GDK_KEY_Home, gdk::GDK_CONTROL_MASK);
    assert_eq!(selected(&w), 0);
    // Page Down: the rows shown less one
    let adj = w.list.vadjustment().unwrap();
    let rows = (adj.page_size() * 100.0 / adj.upper()) as u32;
    capture_key(&w.list, gdk::GDK_KEY_Page_Down, 0);
    assert_eq!(selected(&w), if rows > 1 { rows - 1 } else { 1 });
    // Enter is the list's
    assert!(!capture_key(&w.list, gdk::GDK_KEY_Return, 0));
    // F6: the next panel
    capture_key(&w.list, gdk::GDK_KEY_F6, 0);
    assert_eq!(emitted(0), 1);
    // Ctrl+F: the filter field, its text selected
    w.filter.set_text("ab");
    capture_key(&w.list, gdk::GDK_KEY_f, gdk::GDK_CONTROL_MASK);
    assert!(focus_in(&w, &w.filter));
    // Escape empties the field, then goes back to the list
    assert!(capture_key(&w.filter, gdk::GDK_KEY_Escape, 0));
    assert_eq!(w.filter.text(), "");
    assert!(focus_in(&w, &w.filter));
    capture_key(&w.filter, gdk::GDK_KEY_Escape, 0);
    assert!(focus_in(&w, &w.list));
    // Down from the field: the list, on its first row when none is selected
    w.sel.set_selected(gtk4::INVALID_LIST_POSITION);
    w.filter.grab_focus();
    assert!(capture_key(&w.filter, gdk::GDK_KEY_Down, 0));
    assert_eq!(selected(&w), 0);
    assert!(!capture_key(&w.filter, gdk::GDK_KEY_a, 0));
    world_free(w);
}

fn nav_prefix(w: &World) -> NavPrefix {
    w.app.nav.prefix.get()
}

fn vim_prefix() {
    if no_display() {
        return;
    }
    let w = world();
    set_current(&w.preview_nb, 1);
    spin(30);
    w.app.editors.default_mode.set(EditorMode::Vim); // Vim
    w.list.grab_focus();
    spin(10);
    capture_key(&w.list, gdk::GDK_KEY_G, gdk::GDK_SHIFT_MASK);
    assert_eq!(selected(&w), 99);
    assert!(capture_key(&w.list, gdk::GDK_KEY_g, 0));
    assert_eq!(nav_prefix(&w), NavPrefix::G);
    capture_key(&w.list, gdk::GDK_KEY_g, 0);
    assert_eq!(selected(&w), 0);
    assert_eq!(nav_prefix(&w), NavPrefix::None);
    // The focus moving drops a prefix
    capture_key(&w.list, gdk::GDK_KEY_g, 0);
    w.explorer.grab_focus();
    assert_eq!(nav_prefix(&w), NavPrefix::None);
    world_free(w);
}
