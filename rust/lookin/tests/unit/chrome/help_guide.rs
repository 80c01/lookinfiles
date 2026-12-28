//! help_guide, on the real user guide and Markdown renderer: the Help tab
//! goes after the Git, References and Search pages, shows the contents,
//! then a page asked for (history: Back / Forward, Shift+H / Shift+L), a
//! page that does not exist, the tables of a page as tall as they are,
//! search results with the searched words highlighted (n / N, F3); its keys
//! scroll, Tab selects links, Enter follows them; close_shown, the Close
//! button, a middle click on the tab; workspaces hidden, shown and removed.
//! Needs a display: skipped without one.

use crate::support::app::{app_new, notebook, notice, spin, viewer_box};
use crate::support::display::no_display;
use crate::support::gui::{
    buffer_text, capture_key, child, click, controllers, emit, find, first, focus, focus_in, label_text, release,
    sensitive, to, window,
};
use crate::support::{setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::glib::{ControlFlow, LogLevels};
use gtk4::prelude::*;
use gtk4::{Entry, GestureClick, Label, Orientation, SearchEntry, TextBuffer, TextView, Widget, Window};
use lookin::chrome::help::create_help_panel;
use lookin::chrome::help_guide::*;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::{App, VirtualLayout};
use lookin::core::view_modes::EditorMode;
use lookin::markup::markdown_link::*;
use std::cell::Cell;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "help_guide",
    display: true,
    cases: &[("pages", pages), ("tables", tables), ("search", search), ("close", close)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

struct World {
    app: App,
    win: Window,
}

thread_local! {
    static CHROME_EVENTS: Cell<u32> = const { Cell::new(0) };
}

fn on_chrome(_app: App) {
    CHROME_EVENTS.set(CHROME_EVENTS.get() + 1);
}

fn settle() {
    spin(150);
}

fn world_new() -> World {
    let app = app_new();
    CHROME_EVENTS.set(0);
    app_events_subscribe(app, AppEvent::ChromeChanged, Some(on_chrome));
    app.workspaces.count.set(2);
    app.editors.default_mode.set(EditorMode::Vim);
    let viewer = viewer_box(app);
    viewer.set_hexpand(true);
    let nb = notebook(app);
    nb.set_vexpand(true);
    let refs = Label::new(Some("refs"));
    for page in [&Label::new(Some("preview")), &refs, &Label::new(Some("other"))] {
        nb.append_page(page, None::<&Widget>);
    }
    app.pages.refs.set(Some(refs.upcast_ref()));
    let bx = gtk4::Box::new(Orientation::Horizontal, 0);
    bx.append(&Entry::new());
    bx.append(&viewer);
    bx.append(&create_help_panel(app));
    let win = window(&bx);
    win.set_default_size(1000, 800);
    app.frame.window.set(Some(&win));
    settle();
    World { app, win }
}

fn world_free(w: &World) {
    for ws in &w.app.workspaces.layouts[..2] {
        ws.help_page.clear();
    }
    w.win.destroy();
    settle();
    app_events_free(w.app);
}

fn page_of(app: App) -> Widget {
    app.pages.help.get().expect("the Help page")
}

fn header_child(app: App, n: usize) -> Widget {
    child(first(page_of(app)), n)
}

fn title_of(app: App) -> String {
    label_text(header_child(app, 3))
}

fn view_of(app: App) -> TextView {
    find(page_of(app)).expect("the page's view")
}

fn buffer_of(app: App) -> TextBuffer {
    view_of(app).buffer()
}

fn text_of(app: App) -> String {
    buffer_text(&buffer_of(app), false)
}

fn tag_count(app: App, name: &str) -> i32 {
    let b = buffer_of(app);
    let Some(tag) = b.tag_table().lookup(name) else { return 0 };
    let mut it = b.start_iter();
    let mut n = i32::from(it.starts_tag(Some(&tag)));
    while it.forward_to_tag_toggle(Some(&tag)) {
        n += i32::from(it.starts_tag(Some(&tag)));
    }
    n
}

fn press(app: App, key: i32, mods: u32) -> bool {
    let handled = capture_key(view_of(app), key, mods);
    settle();
    handled
}

fn show(app: App, page: Option<&str>) {
    help_guide_show(app, page.map(str::as_bytes));
}

fn is_open(app: App) -> bool {
    help_guide_is_open(app)
}

/// Whether the selection of b is its first link
fn first_link_selected(b: &TextBuffer) -> bool {
    let (_, start, end) = markdown_link_get(b, 0).unwrap();
    b.selection_bounds() == Some((start, end))
}

fn pages() {
    if no_display() {
        return;
    }
    let w = &world_new();
    let app = w.app;
    let nb = notebook(app);
    assert!(!is_open(app));
    show(app, None);
    settle();
    assert!(is_open(app));
    // After the References page
    assert_eq!(nb.page_num(&page_of(app)), Some(2));
    assert_eq!(nb.current_page(), Some(2));
    assert!(focus(&w.win) == Some(view_of(app).upcast()));
    assert_eq!(title_of(app), "LookinFiles User Guide");
    assert!(!sensitive(header_child(app, 0)));
    assert!(!sensitive(header_child(app, 1)));
    // A page: Back now
    show(app, Some("user-guide/vim.md"));
    settle();
    let vim_title = title_of(app);
    assert_ne!(vim_title, "LookinFiles User Guide");
    assert!(sensitive(header_child(app, 0)));
    assert!(press(app, gdk::GDK_KEY_H, gdk::GDK_SHIFT_MASK));
    assert_eq!(title_of(app), "LookinFiles User Guide");
    assert!(sensitive(header_child(app, 1)));
    click(header_child(app, 1));
    settle();
    assert_eq!(title_of(app), vim_title);
    // A page that does not exist
    show(app, Some("user-guide/nothing.md"));
    settle();
    assert_eq!(title_of(app), "Page Not Found");
    assert!(text_of(app).contains("user-guide/nothing.md"));
    // Contents
    click(header_child(app, 2));
    settle();
    assert_eq!(title_of(app), "LookinFiles User Guide");
    // Tab selects the first link, Enter follows it
    let b = buffer_of(app);
    assert!(markdown_link_count(&b) > 3);
    assert!(press(app, gdk::GDK_KEY_Tab, 0));
    assert!(first_link_selected(&b));
    assert!(press(app, gdk::GDK_KEY_Return, 0));
    assert_ne!(title_of(app), "LookinFiles User Guide");
    // A new page forgets the link: Tab starts again from the first one
    let b = buffer_of(app);
    assert!(markdown_link_count(&b) > 1);
    assert!(press(app, gdk::GDK_KEY_Tab, 0));
    assert!(first_link_selected(&b));
    // G: scrolled down
    assert!(press(app, gdk::GDK_KEY_G, gdk::GDK_SHIFT_MASK));
    assert!(view_of(app).vadjustment().unwrap().value() > 0.0);
    // Back returns to the place left, a new page then clears Forward
    let view = view_of(app);
    let top = view.visible_rect().y();
    let left = view.iter_at_location(0, top).unwrap_or_else(|| view.line_at_y(top).0).offset();
    assert!(left > 0);
    let here = title_of(app);
    show(app, Some("user-guide/git.md"));
    settle();
    assert!(press(app, gdk::GDK_KEY_H, gdk::GDK_SHIFT_MASK));
    assert_eq!(title_of(app), here);
    let mark = b.mark("help-target").unwrap();
    assert_eq!(b.iter_at_mark(&mark).offset(), left);
    assert!(sensitive(header_child(app, 1)));
    show(app, Some("user-guide/vim.md"));
    settle();
    assert!(!sensitive(header_child(app, 1)));
    world_free(w);
}

/// The tables of a page: the height of the line of each, and the one its frame asks for
fn table_heights(app: App) -> Vec<(i32, i32)> {
    let view = view_of(app);
    let mut iter = view.buffer().start_iter();
    let mut heights = Vec::new();
    loop {
        if let Some(frame) = iter.child_anchor().and_then(|a| a.widgets().into_iter().next()) {
            heights.push((view.line_yrange(&iter).1, frame.height_request()));
        }
        if !iter.forward_char() {
            return heights;
        }
    }
}

/// A page shown during a frame of the view, as a key does, is laid out before
/// its tables have their size: their lines then get their height all the same
fn tables() {
    if no_display() {
        return;
    }
    // The page changed while a frame is drawn: GTK 4.14 may warn that a part
    // of a new scrollbar is drawn before it has a size (the next frame has it)
    let fatal = LogLevels::LEVEL_ERROR | LogLevels::LEVEL_CRITICAL;
    let before = gtk4::glib::log_set_always_fatal(fatal);
    let w = &world_new();
    let app = w.app;
    show(app, None);
    settle();
    show(app, Some("keyboard.md"));
    settle();
    view_of(app).add_tick_callback(|view, _| {
        capture_key(view.clone(), gdk::GDK_KEY_H, gdk::GDK_SHIFT_MASK);
        ControlFlow::Break
    });
    let end = Instant::now() + Duration::from_secs(10);
    let mut heights = Vec::new();
    while Instant::now() < end {
        spin(20);
        heights = table_heights(app);
        if title_of(app) == "LookinFiles User Guide" && heights.iter().all(|&(line, asked)| asked > 0 && line >= asked)
        {
            break;
        }
    }
    assert_eq!(title_of(app), "LookinFiles User Guide");
    assert!(!heights.is_empty());
    assert!(heights.iter().all(|&(line, asked)| asked > 0 && line >= asked), "{heights:?}");
    world_free(w);
    gtk4::glib::log_set_always_fatal(before);
}

/// Whether the place followed ends at the top of the view (or the page at its
/// end), once the heights of the lines are known
fn place_at_top(app: App) -> bool {
    let view = view_of(app);
    let end = Instant::now() + Duration::from_secs(15);
    let mut good = 0;
    let mut state = String::new();
    while Instant::now() < end && good < 20 {
        spin(10);
        let (Some(adj), Some(mark)) = (view.vadjustment(), view.buffer().mark("help-target")) else { return false };
        let line = f64::from(view.line_yrange(&view.buffer().iter_at_mark(&mark)).0 + view.top_margin());
        let at_end = adj.value() >= adj.upper() - adj.page_size() - 1.0;
        good = if (line - adj.value()).abs() < 40.0 || (at_end && line >= adj.value()) { good + 1 } else { 0 };
        state = format!("line {line}, value {}, upper {}, page {}", adj.value(), adj.upper(), adj.page_size());
    }
    if good < 20 {
        eprintln!("the place followed: {state}");
    }
    good >= 20
}

fn search() {
    if no_display() {
        return;
    }
    let w = &world_new();
    let app = w.app;
    show(app, None);
    settle();
    assert!(press(app, gdk::GDK_KEY_n, 0));
    assert_eq!(notice(app).as_deref(), Some("Search the guide first (the search key of your mode)"));
    // /: the search field
    assert!(press(app, gdk::GDK_KEY_slash, 0));
    let entry: SearchEntry = to(header_child(app, 4));
    assert!(focus_in(&w.win, &entry));
    entry.set_text("  minimap  ");
    emit(&entry, "activate");
    settle();
    assert_eq!(title_of(app), "Search: minimap");
    assert!(focus(&w.win) == Some(view_of(app).upcast()));
    let matches = tag_count(app, "help-search-match");
    assert!(matches > 1);
    assert!(press(app, gdk::GDK_KEY_n, 0));
    assert_eq!(tag_count(app, "help-search-current"), 1);
    // A result followed: the words still highlighted
    let b = buffer_of(app);
    assert!(markdown_link_count(&b) > 0);
    let (url, _, _) = markdown_link_get(&b, 0).unwrap();
    markdown_link_activate(&view_of(app), &url);
    settle();
    assert_ne!(title_of(app), "Search: minimap");
    assert!(tag_count(app, "help-search-match") > 0);
    assert!(place_at_top(app));
    // Back: the results again
    assert!(press(app, gdk::GDK_KEY_H, gdk::GDK_SHIFT_MASK));
    assert_eq!(title_of(app), "Search: minimap");
    // Words in no page
    entry.set_text("zzqqxx");
    emit(&entry, "activate");
    settle();
    // only the title of the results page holds them
    assert_eq!(tag_count(app, "help-search-match"), 1);
    assert!(press(app, gdk::GDK_KEY_n, 0));
    assert_eq!(tag_count(app, "help-search-current"), 1);
    // ?: the cheat sheet
    assert!(press(app, gdk::GDK_KEY_question, gdk::GDK_SHIFT_MASK));
    assert!(app.frame.help_window.get().unwrap().is_visible());
    world_free(w);
}

fn ws(app: App, i: usize) -> &'static VirtualLayout {
    &app.workspaces.layouts[i]
}

/// A middle click released on a tab label
fn middle_click(label: Widget) {
    for gesture in controllers::<GestureClick>(label) {
        release(&gesture, 1, 2.0, 2.0);
    }
}

fn close() {
    if no_display() {
        return;
    }
    let w = &world_new();
    let app = w.app;
    let nb = notebook(app);
    show(app, None);
    settle();
    nb.set_current_page(Some(0));
    settle();
    assert!(!help_guide_close_shown(app));
    show(app, None);
    settle();
    // Current but not shown (viewer hidden): not closed
    app.preview.panel.get().unwrap().set_visible(false);
    settle();
    assert!(!help_guide_close_shown(app));
    app.preview.panel.get().unwrap().set_visible(true);
    settle();
    assert!(help_guide_close_shown(app));
    assert!(!is_open(app));
    assert_eq!(nb.n_pages(), 3);
    // Close button, middle click
    show(app, None);
    settle();
    click(header_child(app, 6));
    settle();
    assert!(!is_open(app));
    show(app, None);
    settle();
    middle_click(nb.tab_label(&page_of(app)).unwrap());
    settle();
    assert!(!is_open(app));
    // Workspaces: put aside with its page, back, removed
    show(app, Some("user-guide/git.md"));
    settle();
    let title = title_of(app);
    let page = page_of(app);
    help_guide_workspace_hidden(app, ws(app, 0));
    assert!(!is_open(app));
    assert!(ws(app, 0).help_page.get().as_ref() == Some(&page));
    help_guide_workspace_shown(app, ws(app, 0));
    assert!(page_of(app) == page);
    assert_eq!(title_of(app), title);
    app.workspaces.current.set(0);
    help_guide_workspace_removed(app, ws(app, 1));
    assert!(is_open(app));
    help_guide_workspace_removed(app, ws(app, 0));
    assert!(!is_open(app));
    world_free(w);
}
