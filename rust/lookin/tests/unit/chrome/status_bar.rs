//! status_bar: the explorer bar, the top-bar notice and the preview bar
//! over a real explorer of a Git repository of the test (git_utils,
//! git_state, preview_state, preview_location are the real ones). The
//! branch with its changes and upstream counts, and its tooltip; the sort
//! label (clamped) and its click; the notice in the explorer bar or in the
//! top bar, with or without Undo; the preview bar of a selected file,
//! folder and bookmark (size, type, encoding, date), of an editor tab's
//! file, and only under the preview page; the location at the cursor; the
//! branches popover (rows, Ctrl+Q, a checkout); status_bar_free(). Needs a
//! display: skipped without one.

use crate::support::app::{app_new, label_page, notebook, spin, text_view, viewer_box, with_tree};
use crate::support::display::no_display;
use crate::support::editor::list_set;
use crate::support::gui::{
    all_of, child, children, click, controller, controllers, first, has_class, key_to, label_text as text, last, press,
    tooltip, visible,
};
use crate::support::{poll, set_mtime, setenv, skip, tmp_dir, wait_for, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{glib, Button, EventControllerKey, Label, Orientation, Popover, Widget, Window};
use lookin::chrome::status_bar::*;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{self, *};
use lookin::core::app_types::{App, EditorTab};
use lookin::core::file_types::FileKind;
use lookin::core::view_modes::SidebarView;
use lookin::core::view_modes::SortMode;
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::file_list::on_tree_row_toggled;
use lookin::explorer::file_list_nav::reload_directory;
use lookin::explorer::file_moves::file_moves_rename;
use lookin::explorer::tree_nav::{tree_nav_select, tree_nav_tree};
use lookin::git::git_state::{git_state_make, git_state_put};
use lookin::preview::preview_doc::PreviewDoc;
use lookin::preview::preview_location::preview_location_shown;
use lookin::preview::preview_state;
use lookin::widgets::dialog::window_overlay_new;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "status_bar",
    display: true,
    cases: &[
        ("branch", branch_case),
        ("sort", sort_case),
        ("notice", notice_case),
        ("preview_bar", preview_bar_case),
        ("branches", branches_case),
        ("free", free_case),
    ],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static ROOT: RefCell<String> = const { RefCell::new(String::new()) };
    static WORLD: RefCell<Option<World>> = const { RefCell::new(None) };
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    static HAVE_GIT: Cell<bool> = const { Cell::new(false) };
}

/// The application of the suite, made once
#[derive(Clone)]
struct World {
    app: App,
    _win: Window,
    explorer_bar: Widget,
    notice_box: Widget,
    preview_bar: Widget,
}

fn world() -> World {
    WORLD.with_borrow(Clone::clone).expect("the application")
}

fn app() -> App {
    world().app
}

fn root() -> String {
    ROOT.with_borrow(Clone::clone)
}

fn events() -> String {
    EVENTS.with_borrow(Clone::clone)
}

fn clear_events() {
    EVENTS.with_borrow_mut(String::clear);
}

fn push(s: &str) {
    EVENTS.with_borrow_mut(|e| e.push_str(s));
}

fn on_status(a: App) {
    push("[status]");
    update_status_bar(a);
}

fn on_quit(_a: App) {
    push("[quit]");
}

fn on_git(_a: App) {
    push("[git]");
}

fn on_location(a: App) {
    status_bar_show_location(a);
}

/// The folder listed again, its scan waited for
fn reload() {
    reload_directory(app(), root().as_bytes());
    poll(|| row_named("big.bin").is_some());
    spin(50);
}

fn write_file(rel: &str, data: &[u8]) {
    let p = Path::new(&root()).join(rel);
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let _ = std::fs::write(&p, data);
    set_mtime(&p, 1000000000);
}

fn git(args: &str) -> bool {
    let mut git = std::process::Command::new("git");
    git.args(["-C", &root(), "-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"]);
    git.args(args.split(' ')).output().is_ok_and(|o| o.status.success())
}

fn branch() -> Widget {
    child(world().explorer_bar, 0)
}

fn notice() -> Widget {
    child(world().explorer_bar, 1)
}

fn undo() -> Widget {
    child(world().explorer_bar, 2)
}

fn sort() -> Widget {
    child(world().explorer_bar, 3)
}

/// Preview bar: selection, location, spacer, size, mtime, type, encoding
fn pv(n: usize) -> Widget {
    child(world().preview_bar, n)
}

fn setup() {
    if WORLD.with_borrow(Option::is_some) {
        return;
    }
    clear_events();
    let app = app_new();
    app.workspaces.count.set(1);
    with_tree(app);
    tree_nav_tree(app).expect("a tree").connect_row_toggled(move |_, row, open| on_tree_row_toggled(app, row, open));
    let viewer = viewer_box(app);
    let nb = notebook(app);
    nb.append_page(&text_view(app), Some(&Label::new(Some("Preview"))));
    label_page(&nb, "2", "Two");
    let preview_bar = create_preview_bar(app);
    viewer.append(&preview_bar);
    let left = gtk4::Box::new(Orientation::Vertical, 0);
    app.explorer.panel.set(Some(left.upcast_ref()));
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_size_request(300, 300);
    scroll.set_child(app.explorer.tree_view.get().as_ref());
    left.append(&scroll);
    let explorer_bar = create_explorer_bar(app);
    left.append(&explorer_bar);
    let notice_box = create_topbar_notice(app);
    let outer = gtk4::Box::new(Orientation::Vertical, 0);
    outer.append(&notice_box);
    let bx = gtk4::Box::new(Orientation::Horizontal, 0);
    bx.append(&left);
    bx.append(&viewer);
    outer.append(&bx);
    let win = Window::builder().default_width(800).default_height(500).build();
    win.set_child(Some(&window_overlay_new(Some(outer.upcast_ref()))));
    win.present();
    app.frame.window.set(Some(&win));
    app_events_subscribe(app, AppEvent::StatusChanged, Some(on_status));
    app_events_subscribe(app, AppEvent::Quit, Some(on_quit));
    app_events_subscribe(app, AppEvent::GitStatusChanged, Some(on_git));
    app_events_subscribe(app, AppEvent::PreviewLocation, Some(on_location));
    app.explorer.view.set(SidebarView::Files);
    app.explorer.base_dir.set(Some(root().as_bytes()));
    WORLD.set(Some(World { app, _win: win, explorer_bar, notice_box, preview_bar }));
    reload();
}

fn row_named(name: &str) -> Option<RowObj> {
    let root = tree_nav_tree(app()).expect("a tree").root();
    root.children().into_iter().find(|c| c.name() == name)
}

fn set_git(changes: bool, upstream: bool, ahead: u32, behind: u32) {
    let mut statuses = std::collections::HashMap::new();
    if changes {
        let p = Path::new(&root()).join("a.txt");
        statuses.insert(p.to_str().unwrap().into(), b"M".to_vec());
    }
    let git = git_state_make(statuses, Some(root().as_bytes()), upstream, ahead, behind, None);
    git_state_put(&app().ext, Some(git.into()));
}

fn update() {
    update_status_bar(app());
}

fn branch_case() {
    if no_display() {
        return;
    }
    setup();
    if !HAVE_GIT.get() {
        skip("no git");
        return;
    }
    set_git(false, false, 0, 0);
    update();
    assert!(visible(branch()));
    assert_eq!(text(branch()), "⎇ main");
    assert_eq!(tooltip(branch()).as_deref(), Some("Git Branch: main\nClick to view branches"));
    set_git(true, true, 2, 1);
    update();
    assert_eq!(text(branch()), "⎇ main * ↑2 ↓1");
    assert_eq!(
        tooltip(branch()).as_deref(),
        Some("Git Branch: main (uncommitted modifications)\n2 commits ahead, 1 commit behind upstream\nClick to view branches")
    );
    set_git(false, true, 1, 0);
    update();
    assert_eq!(
        tooltip(branch()).as_deref(),
        Some("Git Branch: main\n1 commit ahead of upstream\nClick to view branches")
    );
    set_git(false, true, 0, 3);
    update();
    assert_eq!(text(branch()), "⎇ main ↓3");
    assert_eq!(
        tooltip(branch()).as_deref(),
        Some("Git Branch: main\n3 commits behind upstream\nClick to view branches")
    );
    set_git(false, true, 0, 0);
    update();
    assert_eq!(
        tooltip(branch()).as_deref(),
        Some("Git Branch: main\nUp to date with upstream\nClick to view branches")
    );
    // Another view: no branch, no sort
    app().explorer.view.set(SidebarView::Bookmarks);
    update();
    assert!(!visible(branch()));
    assert!(!visible(sort()));
    app().explorer.view.set(SidebarView::Files);
    update();
}

/// A click (pressed 1, 1.0, 1.0) on w's click gestures
fn click_on(label: Widget) {
    press(&controller(label), 1, 1.0, 1.0);
}

fn sort_case() {
    if no_display() {
        return;
    }
    setup();
    const SORTS: [(SortMode, &str, &str); 4] = [
        (SortMode::Name, "⇅ Name", "Sorted by Name — Click to Change (o)"),
        (SortMode::Date, "⇅ Date", "Sorted by Date (Newest First) — Click to Change (o)"),
        (SortMode::Size, "⇅ Size", "Sorted by Size (Largest First) — Click to Change (o)"),
        (SortMode::Ext, "⇅ Ext", "Sorted by Extension — Click to Change (o)"),
    ];
    for (mode, label, tip) in SORTS {
        app().explorer.sort_mode.set(mode);
        update();
        assert!(visible(sort()));
        assert_eq!(text(sort()), label);
        assert_eq!(tooltip(sort()).as_deref(), Some(tip));
    }
    // Its click: the next mode
    app().explorer.sort_mode.set(SortMode::Date);
    click_on(sort());
    assert_eq!(app().explorer.sort_mode.get(), SortMode::Size);
    app().explorer.sort_mode.set(SortMode::Name);
    reload();
}

fn show_notice(t: Option<&str>, undo: bool) {
    app_events::notice(app(), t.map(str::as_bytes), undo);
}

fn notice_case() {
    if no_display() {
        return;
    }
    setup();
    show_notice(Some("Moved to the trash"), true);
    assert!(visible(notice()));
    assert_eq!(text(notice()), "Moved to the trash");
    assert!(visible(undo()));
    assert!(!visible(&world().notice_box));
    show_notice(Some("Done"), false);
    assert!(!visible(undo()));
    // The explorer hidden: in the top bar
    app().explorer.panel.get().unwrap().set_visible(false);
    show_notice(Some("Renamed"), true);
    assert!(visible(&world().notice_box));
    assert_eq!(text(first(&world().notice_box)), "Renamed");
    assert!(visible(last(&world().notice_box)));
    assert!(!visible(notice()));
    app().explorer.panel.get().unwrap().set_visible(true);
    show_notice(None, false);
    assert!(!visible(notice()));
    assert!(!visible(&world().notice_box));
    // Undo clicked: the rename undone
    let from = Path::new(&root()).join("m1.txt");
    let to = Path::new(&root()).join("m2.txt");
    let _ = std::fs::write(&from, "m");
    assert!(file_moves_rename(app(), from.to_str().unwrap().as_bytes(), to.to_str().unwrap().as_bytes()).is_ok());
    show_notice(Some("Renamed"), true);
    click(undo());
    assert!(from.exists());
    let _ = std::fs::remove_file(&from);
    reload();
}

fn select_named(name: &str) {
    tree_nav_select(app(), &row_named(name).expect("a row of that name"));
}

fn preview_bar_case() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    // Nothing selected: only the bar
    tree_nav_tree(app).expect("a tree").unselect_all();
    update();
    assert!(!visible(pv(0)));
    assert!(!visible(pv(3)));
    // A file
    select_named("big.bin");
    update();
    assert!(visible(pv(0)));
    assert_eq!(text(pv(0)), "big.bin");
    let full = Path::new(&root()).join("big.bin").to_str().unwrap().to_owned();
    assert_eq!(tooltip(pv(0)), Some(full.clone()));
    assert_eq!(text(pv(3)), "3.0\u{a0}kB");
    assert!(visible(pv(4)));
    let date =
        glib::DateTime::from_unix_local(1000000000).and_then(|t| t.format("Modified %Y-%m-%d %H:%M:%S")).unwrap();
    assert_eq!(tooltip(pv(4)).as_deref(), Some(date.as_str()));
    assert_eq!(text(pv(5)), "BIN");
    assert!(!visible(pv(6)));
    // Previewed: its detected kind and encoding
    preview_state::set_file(app, Some(full.as_bytes()), Some(b"big.bin"));
    preview_state::set_detected(app, FileKind::Text, Some("UTF-8"), Some(b"text/plain"));
    update();
    assert!(visible(pv(6)));
    assert_eq!(text(pv(6)), "UTF-8");
    // A folder: a date, no size
    select_named("sub");
    update();
    assert_eq!(text(pv(5)), "Folder");
    assert!(!visible(pv(3)));
    assert!(visible(pv(4)));
    // An editor tab's file shown, not selected: the bar is the file's
    tree_nav_tree(app).expect("a tree").unselect_all();
    let tab = EditorTab::new_tab();
    tab.path.set(Some(full.as_bytes()));
    tab.name.set(Some(b"tab-name"));
    list_set(&app.editors.tabs, std::slice::from_ref(&tab));
    preview_state::set_file(app, Some(full.as_bytes()), None);
    update();
    assert_eq!(text(pv(0)), "tab-name");
    preview_state::set_file(app, Some(full.as_bytes()), Some(b"shown"));
    update();
    assert_eq!(text(pv(0)), "shown");
    app.editors.tabs.borrow_mut().clear();
    // The location at the cursor
    let mut doc = PreviewDoc::new();
    doc.add_path(0, b"$.a");
    app.preview.buffer.get().unwrap().set_text("{\"a\": 1}\n");
    preview_location_shown(app, Some(&doc), Some(full.as_bytes()));
    assert!(visible(pv(1)));
    assert_eq!(text(pv(1)), "$.a");
    preview_location_shown(app, None, Some(full.as_bytes()));
    assert!(!visible(pv(1)));
    preview_state::set_file(app, None, None);
    // Another page: the bar hidden
    notebook(app).set_current_page(Some(1));
    update();
    assert!(!visible(&world().preview_bar));
    notebook(app).set_current_page(Some(0));
    update();
    assert!(visible(&world().preview_bar));
}

fn popover() -> Option<Popover> {
    children(branch()).into_iter().filter_map(|c| c.downcast::<Popover>().ok()).find(|p| visible(p))
}

/// The button of w with tooltip tip
fn find_button(w: &Popover, tip: &str) -> Option<Button> {
    all_of::<Button>(w).into_iter().find(|b| tooltip(b).as_deref() == Some(tip))
}

fn head() -> Option<String> {
    std::fs::read_to_string(Path::new(&root()).join(".git").join("HEAD")).ok()
}

fn branches_case() {
    if no_display() {
        return;
    }
    setup();
    if !HAVE_GIT.get() {
        skip("no git");
        return;
    }
    set_git(false, false, 0, 0);
    update();
    click_on(branch());
    let p = popover().expect("the menu");
    // main (current), feature; a separator, then origin/dev
    let n = all_of::<Button>(&p).len();
    let feature = find_button(&p, "Switch to branch feature").expect("the branch");
    let current = find_button(&p, "Currently checked out branch").expect("the branch");
    assert!(find_button(&p, "Switch to remote tracking branch origin/dev").is_some());
    assert_eq!(n, 3);

    assert!(has_class(&current, "menu-item-current"));
    // Ctrl+Q: closed, quit asked
    clear_events();
    let keys = controllers::<EventControllerKey>(&p);
    assert!(!keys.iter().any(|k| key_to(k, gdk::GDK_KEY_a, gdk::GDK_CONTROL_MASK)));
    assert!(keys.iter().any(|k| key_to(k, gdk::GDK_KEY_q, gdk::GDK_CONTROL_MASK)));
    drop((keys, p, feature, current));
    assert_eq!(events(), "[quit]");
    spin(50);
    assert!(popover().is_none());
    // Again; feature clicked: checked out in a thread
    click_on(branch());
    assert!(popover().is_some());
    let feature = find_button(&popover().unwrap(), "Switch to branch feature").expect("the branch");

    clear_events();
    click(feature);
    // Until the checkout ends, either way (a loaded CI machine can take a
    // while: the suites run side by side)
    wait_for(Duration::from_secs(30), || events().contains("[git]") || text(notice()).starts_with("Could not"));
    // The notice first: on a failure it holds the error
    assert_eq!(text(notice()), "Switched to branch “feature”");
    assert_eq!(head().as_deref(), Some("ref: refs/heads/feature\n"));
    assert_eq!(text(branch()), "⎇ feature");
    spin(50);
    assert!(popover().is_none());
    // Pressed twice: shown, then closed
    click_on(branch());
    assert!(popover().is_some());
    click_on(branch());
    spin(50);
    assert!(popover().is_none());
}

fn free_case() {
    if no_display() {
        return;
    }
    setup();
    status_bar_free(app());
    assert!(!status_bar_has_state(app()));
    update_status_bar(app());
    status_bar_show_location(app());
}

fn init() {
    setenv("LANGUAGE", "C");
    setenv("TZ", "UTC");
    let root = tmp_dir("status_bar-XXXXXX");
    ROOT.set(root.to_str().unwrap().to_owned());
    let home = root.join(".home");
    setenv("HOME", home.to_str().unwrap());
    let data = home.join(".data");
    setenv("XDG_DATA_HOME", data.to_str().unwrap());
    setenv("XDG_CONFIG_HOME", data.to_str().unwrap());
    setenv("PATH", "/usr/bin:/bin");
    write_file("a.txt", b"text\n");
    write_file("big.bin", &[0u8; 3000]);
    write_file("sub/s.txt", b"s\n");
    write_file(".gitignore", b".home/\nm1.txt\nm2.txt\n");
    HAVE_GIT.set(
        git("init -q")
            && git("add -A")
            && git("commit -q -m one")
            && git("branch feature")
            && git("update-ref refs/remotes/origin/dev HEAD"),
    );
}

fn fini() {
    let _ = std::fs::remove_dir_all(root());
}
