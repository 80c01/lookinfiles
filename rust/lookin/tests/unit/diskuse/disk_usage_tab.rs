//! disk_usage_tab, on a folder written here: the page inserted after the
//! result pages and shown (the preview panel shown when hidden), its
//! header, its paneds placed, the reading and its summary; a folder opened
//! from the breakdown and the way up (button and its sensitivity); F5,
//! Escape, v; an entry excluded (the summary, the include button and its
//! tooltip) and included again; a group of the statistics searched with the
//! excluded entries as patterns; the page closed (Ctrl+W only when current,
//! its close button, a middle click on its tab); the workspaces' pages put
//! aside, back and removed; no page without a notebook. Needs a display: skipped without
//! one.

use crate::support::app::{new_notebook, new_window, notebook, spin};
use crate::support::display::no_display;
use crate::support::gui::{
    ancestor, children, click, click_of, find, find_label, first, is, key, label_text, next, nth, parent, press,
    release, render, sensitive, tooltip, visible,
};
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::*;
use lookin::core::app_types::App;
use lookin::core::app_types::VirtualLayout;
use lookin::diskuse::disk_usage_list::disk_usage_list_selected_name;
use lookin::diskuse::disk_usage_tab::*;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "disk_usage_tab",
    display: true,
    cases: &[("tab", tab), ("workspaces", workspaces)],
    init: Some(init),
    ..Suite::BASE
};

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
}

fn calls() -> String {
    CALLS.with(|c| c.borrow().clone())
}

fn clear_calls() {
    CALLS.with(|c| c.borrow_mut().clear());
}

fn on_chrome(_app: App) {
    CALLS.with(|c| c.borrow_mut().push_str("[chrome]"));
}

fn on_rebuilt(app: App) {
    CALLS.with(|c| c.borrow_mut().push_str("[rebuilt]"));
    app_layout_release(app);
}

fn on_search(app: App) {
    let r = app.requests.deep_search.borrow().clone().expect("a request");
    let exclude = r.exclude.as_ref().map_or("-", |e| e.as_str());
    let s = format!("[search {} exclude {exclude}]", std::str::from_utf8(r.folder.as_ref().unwrap()).unwrap());
    CALLS.with(|c| c.borrow_mut().push_str(&s));
}

struct World {
    app: App,
    win: gtk4::Window,
    viewer: gtk4::Box,
    root: PathBuf,
}

fn write_file(dir: &Path, name: &str, size: usize) {
    assert!(std::fs::write(dir.join(name), vec![0u8; size]).is_ok());
}

/// root: a.c (3000), sub/x.png (20000), sub/y.c (10), "a,b"/z (5)
fn world_new(viewer_hidden: bool) -> World {
    clear_calls();
    let app = crate::support::app::app_new();
    app_events_subscribe(app, AppEvent::ChromeChanged, Some(on_chrome));
    app_events_subscribe(app, AppEvent::LayoutRebuilt, Some(on_rebuilt));
    app_events_subscribe(app, AppEvent::RunDeepSearch, Some(on_search));
    let win = new_window(app);
    win.set_default_size(1000, 700);
    let viewer = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    app.preview.panel.set(Some(viewer.upcast_ref()));
    let nb = new_notebook(app);
    nb.set_vexpand(true);
    viewer.append(&nb);
    // page 0, help (1), page 2
    for i in 0..3 {
        let p = gtk4::Label::new(Some("page"));
        nb.append_page(&p, Some(&gtk4::Label::new(Some("page"))));
        if i == 1 {
            app.pages.help.set(Some(p.upcast_ref()));
        }
    }
    viewer.set_visible(!viewer_hidden);
    win.set_child(Some(&viewer));
    win.present();
    app.workspaces.count.set(2);
    let root = tmp_dir("test_du_tab_XXXXXX");
    write_file(&root, "a.c", 3000);
    let sub = root.join("sub");
    let _ = std::fs::create_dir(&sub);
    write_file(&sub, "x.png", 20000);
    write_file(&sub, "y.c", 10);
    let ab = root.join("a,b");
    let _ = std::fs::create_dir(&ab);
    write_file(&ab, "z", 5);
    spin(50);
    World { app, win, viewer, root }
}

fn world_free(w: &World) {
    w.win.destroy();
    spin(50);
    let status = std::process::Command::new("/bin/sh").arg("-c").arg(format!("rm -rf '{}'", w.root.display())).status();
    assert!(status.is_ok_and(|s| s.success()));
}

/// The header's buttons: up, read again, include, stop, close
fn header_button(page: &Widget, k: usize) -> Widget {
    children(first(page)).into_iter().filter(|c| is::<gtk4::Button>(c)).nth(k).expect("a button")
}

fn title_of(page: &Widget) -> Widget {
    next(first(first(page)))
}

fn progress_of(page: &Widget) -> Widget {
    next(first(page))
}

fn status_of(page: &Widget) -> String {
    label_text(next(progress_of(page)))
}

fn current_of(page: &Widget) -> String {
    label_text(next(next(progress_of(page))))
}

/// The paneds of the page: the breakdown and the statistics (0), the list
/// and the views (1)
fn paned_of(page: &Widget, k: usize) -> gtk4::Paned {
    nth(page, k)
}

fn reading(page: &Widget) -> bool {
    visible(header_button(page, 3))
}

fn wait_read(page: &Widget) {
    let end = Instant::now() + Duration::from_secs(10);
    while reading(page) && Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    assert!(!reading(page));
    spin(20);
}

/// A paned's first placement and its max position then: the tab places
/// it once, at its first width; on a loaded machine a later layout can
/// change the width after that, and the placement stays
struct Placed {
    pos: Cell<i32>,
    max: Cell<i32>,
}

fn watch_placed(paned: &gtk4::Paned, placed: &Rc<Placed>) {
    let p = placed.clone();
    paned.connect_position_notify(move |paned| {
        // (not GTK's own placement before the tab's)
        if p.max.get() < 0 && paned.is_position_set() {
            p.pos.set(paned.position());
            p.max.set(paned.max_position());
        }
    });
}

fn wait_placed(p: &Placed) {
    let end = Instant::now() + Duration::from_secs(10);
    while p.max.get() < 0 && Instant::now() < end {
        spin(10);
    }
    assert!(p.max.get() >= 100);
}

fn column_view(page: &Widget) -> gtk4::ColumnView {
    find(page).expect("the breakdown")
}

fn selected_name(view: &gtk4::ColumnView) -> Option<String> {
    disk_usage_list_selected_name(&parent(view)).map(|s| String::from_utf8(s).unwrap())
}

/// Select the row named name of the breakdown
fn select_row(page: &Widget, name: &str) {
    let view = &column_view(page);
    let rows: gtk4::SingleSelection = view.model().and_downcast().unwrap();
    let found = (0..rows.n_items()).any(|i| {
        rows.set_selected(i);
        selected_name(view).as_deref() == Some(name)
    });
    assert!(found);
}

/// A right click on the row named name, then the item named item
fn menu_item(page: &Widget, name: &str, item: &str) {
    let view = &column_view(page);
    render(view);
    press(&click_of(parent(find_label(view, name).unwrap()), 0), 1, 5.0, 5.0);
    let pop = children(view).into_iter().rfind(|c| is::<gtk4::Popover>(c) && visible(c)).expect("the menu");
    click_label(&pop, item);
    spin(100);
}

/// Click the button whose label is text
fn click_label(w: &Widget, text: &str) {
    click(ancestor::<gtk4::Button>(find_label(w, text).unwrap()).unwrap());
}

fn show(app: App, path: &str) {
    disk_usage_tab_show(app, path.as_bytes());
}

fn close_shown(app: App) -> bool {
    disk_usage_tab_close_shown(app)
}

fn middle_release(tab: Option<Widget>) {
    release(&click_of(tab.expect("a tab"), gdk::GDK_BUTTON_MIDDLE), 1, 5.0, 5.0);
}

fn format_size(n: u64) -> String {
    glib::format_size(n).into()
}

fn tab() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    let app = w.app;
    let root = w.root.to_str().unwrap().to_owned();
    let body = Rc::new(Placed { pos: Cell::new(-1), max: Cell::new(-1) });
    let split = Rc::new(Placed { pos: Cell::new(-1), max: Cell::new(-1) });
    let nb = &notebook(app);
    show(app, &root);
    let page = &app.pages.disk_usage.get().unwrap();
    watch_placed(&paned_of(page, 0), &body);
    watch_placed(&paned_of(page, 1), &split);
    assert!(page.has_css_class("disk-usage"));
    assert_eq!(nb.page_num(page), Some(2)); // after the help
    assert_eq!(nb.current_page(), Some(2));
    assert!(visible(&w.viewer));
    assert_eq!(calls(), "[chrome][chrome][rebuilt]");
    clear_calls();
    assert_eq!(label_text(title_of(page)), root);
    assert_eq!(tooltip(title_of(page)), Some(root.clone()));
    let tab = nb.tab_label(page);
    assert!(find_label(tab.unwrap(), "Disk Usage").is_some());
    assert_eq!(tooltip(header_button(page, 0)).as_deref(), Some("Parent Folder (Backspace / Left)"));
    assert_eq!(tooltip(header_button(page, 1)).as_deref(), Some("Read Again (F5)"));
    assert_eq!(tooltip(header_button(page, 3)).as_deref(), Some("Stop Reading (Escape)"));
    assert_eq!(tooltip(header_button(page, 4)).as_deref(), Some("Close Disk Usage"));
    assert!(!visible(header_button(page, 2)));
    wait_read(page);
    // Placed once sized: the statistics 380 wide, the list and the views half each
    wait_placed(&body);
    assert_eq!(body.pos.get(), (body.max.get() - 380).max(body.max.get() / 2));
    wait_placed(&split);
    assert_eq!(split.pos.get(), split.max.get() / 2);
    assert!(!visible(progress_of(page)));
    assert!(visible(header_button(page, 1)));
    let prefix = format!("4 files · 2 folders · {} (", format_size(23015));
    assert!(status_of(page).starts_with(&prefix));
    assert!(status_of(page).contains(" on disk) · read in "));
    assert!(status_of(page).ends_with(" s"));
    assert_eq!(current_of(page), root);
    assert!(!sensitive(header_button(page, 0)));

    // Into sub (Right on it), and back up (the button)
    let view = &column_view(page);
    select_row(page, "sub");
    assert!(key(view, gdk::GDK_KEY_Right, 0));
    let sub = format!("{root}/sub");
    assert_eq!(current_of(page), sub);
    assert!(sensitive(header_button(page, 0)));
    assert!(find_label(view, "x.png").is_some());
    click(header_button(page, 0));
    assert_eq!(current_of(page), root);
    assert!(!sensitive(header_button(page, 0)));
    assert!(find_label(view, "sub").is_some());
    assert_eq!(selected_name(view).as_deref(), Some("sub")); // the folder come from
                                                             // The same from the smallest folder (not the first row)
    select_row(page, "a,b");
    assert!(key(view, gdk::GDK_KEY_Right, 0));
    click(header_button(page, 0));
    assert_eq!(selected_name(view).as_deref(), Some("a,b"));

    // Keys: v the next view, Escape only while it reads, F5 again
    let stack = find::<gtk4::Stack>(page).unwrap();
    assert_eq!(stack.visible_child_name().as_deref(), Some("map"));
    assert!(key(page, gdk::GDK_KEY_v, 0));
    assert_eq!(stack.visible_child_name().as_deref(), Some("wheel"));
    assert!(!key(page, gdk::GDK_KEY_v, gdk::GDK_CONTROL_MASK));
    assert!(!key(page, gdk::GDK_KEY_Escape, 0));
    assert!(key(page, gdk::GDK_KEY_F5, 0));
    assert_eq!(status_of(page), "Reading…");
    wait_read(page);
    assert!(status_of(page).starts_with("4 files · 2 folders"));

    // sub excluded: read again without it; the include button
    menu_item(page, "sub", "Exclude from the Calculation");
    wait_read(page);
    assert!(status_of(page).starts_with("2 files · 1 folder · "));
    assert!(status_of(page).contains(" · 1 excluded"));
    let include = &header_button(page, 2);
    assert!(visible(include));
    assert!(find_label(include, "1 excluded").is_some());
    let tip = format!("Include the Excluded Entries Again\n{sub}");
    assert_eq!(tooltip(include), Some(tip));
    // "a,b" too: a name a pattern cannot hold
    menu_item(page, "a,b", "Exclude from the Calculation");
    let end = Instant::now() + Duration::from_secs(10); // the read may start late
    while find_label(include, "2 excluded").is_none() && Instant::now() < end {
        spin(10);
    }
    wait_read(page);
    assert!(find_label(include, "2 excluded").is_some());
    // A group of the statistics: the excluded entries as patterns
    clear_calls();
    let stats = paned_of(page, 0).end_child().unwrap();
    click_label(&stats, "Less than a day");
    assert_eq!(calls(), format!("[search {root} exclude /sub]"));
    assert!(app.requests.deep_search.borrow().is_none());
    // Included again
    click(include);
    wait_read(page);
    assert!(!visible(include));
    assert!(status_of(page).starts_with("4 files · 2 folders"));
    assert!(!status_of(page).contains("excluded"));

    // Another folder: from the start
    show(app, &sub);
    wait_read(page);
    assert_eq!(label_text(title_of(page)), sub);
    assert!(status_of(page).starts_with("2 files · 0 folders"));
    assert_eq!(nb.n_pages(), 4); // the same page

    // Ctrl+W: only when current in the preview notebook (shown
    // elsewhere: another notebook of the window, as an editor panel's,
    // not closed)
    nb.set_current_page(Some(0));
    assert!(!close_shown(app));
    let label = nb.tab_label(page).unwrap();
    nb.remove_page(nb.page_num(page));
    let other = gtk4::Notebook::new();
    w.viewer.append(&other);
    other.append_page(page, Some(&label));
    spin(50);
    assert!(page.is_mapped());
    assert!(!close_shown(app));
    other.remove_page(Some(0));
    w.viewer.remove(&other);
    nb.append_page(page, Some(&label));
    nb.set_current_page(nb.page_num(page));
    spin(50);
    clear_calls();
    assert!(close_shown(app));
    assert!(!app.pages.disk_usage.is_set());
    assert_eq!(nb.n_pages(), 3);
    assert_eq!(calls(), "[chrome]");
    assert!(!close_shown(app));

    // The close button, the middle click on the tab
    show(app, &root);
    let page = &app.pages.disk_usage.get().unwrap();
    wait_read(page);
    click(header_button(page, 4));
    assert!(!app.pages.disk_usage.is_set());
    show(app, &root);
    let page = &app.pages.disk_usage.get().unwrap();
    wait_read(page);
    middle_release(nb.tab_label(page));
    assert!(!app.pages.disk_usage.is_set());
    world_free(&w);
}

fn ws(app: App, i: usize) -> &'static VirtualLayout {
    &app.workspaces.layouts[i]
}

fn workspaces() {
    if no_display() {
        return;
    }
    let w = world_new(false);
    let app = w.app;
    let root = w.root.to_str().unwrap().to_owned();
    let nb = &notebook(app);
    show(app, &root);
    assert_eq!(calls(), "[chrome]"); // the panel was shown
    let page = &app.pages.disk_usage.get().unwrap();
    wait_read(page);
    // Put aside with workspace 0, back
    disk_usage_tab_workspace_hidden(app, ws(app, 0));
    assert!(!app.pages.disk_usage.is_set());
    assert!(ws(app, 0).disk_usage_page.get().as_ref() == Some(page));
    assert_eq!(nb.n_pages(), 3);
    disk_usage_tab_workspace_shown(app, ws(app, 1)); // none there
    assert!(!app.pages.disk_usage.is_set());
    disk_usage_tab_workspace_shown(app, ws(app, 0));
    assert!(app.pages.disk_usage.get().as_ref() == Some(page));
    assert!(!ws(app, 0).disk_usage_page.is_set());
    assert_eq!(nb.page_num(page), Some(2));
    assert!(find_label(nb.tab_label(page).unwrap(), "Disk Usage").is_some());
    // Removed: the workspace shown takes its page away, another its own
    app.workspaces.current.set(1);
    disk_usage_tab_workspace_removed(app, ws(app, 0));
    assert!(app.pages.disk_usage.get().as_ref() == Some(page));
    disk_usage_tab_workspace_removed(app, ws(app, 1));
    assert!(!app.pages.disk_usage.is_set());
    assert_eq!(nb.n_pages(), 3);
    show(app, &root);
    disk_usage_tab_workspace_hidden(app, ws(app, 0));
    disk_usage_tab_workspace_removed(app, ws(app, 0));
    assert!(!ws(app, 0).disk_usage_page.is_set());
    assert!(!app.pages.disk_usage.is_set());
    spin(300); // the reading stopped ends
               // No notebook: no page
    app.frame.notebook.clear();
    show(app, &root);
    assert!(!app.pages.disk_usage.is_set());
    world_free(&w);
}
