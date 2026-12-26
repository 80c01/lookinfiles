//! Unit tests of file_list (rust/lookin/src/explorer/file_list.rs and
//! file_list_nav.rs) on a folder of the test: the rows of a listing
//! (folders first, hidden entries left out, a placeholder in a folder not
//! read yet, an empty or unreadable folder), a folder read when expanded
//! and dropped when collapsed, the listing merged when read again (the rows
//! kept, the selection too), the hidden entries and the sort order, reload
//! and navigate (a file: its folder with it selected), the parent folder
//! and the history, reveal (inside: its folders expanded; outside: its
//! folder shown), Enter on each kind of row (a video: its tab in the real
//! editor panel), the collapse / expand toggle, the other views, and the
//! Git badges (read after the listing, updated in place). The file shown it
//! forgets is seen in the real preview_state; the files opened are seen by
//! the editor's open hook. Needs a display: skipped without one.

use crate::support::app::{
    app_new, new_window, notebook, notice, notice_clear, spin, text_view, viewer_box, with_tree,
};
use crate::support::display::no_display;
use crate::support::gui::{child as nth_child, markup_text, to, tooltip, visible};
use crate::support::{setenv, text, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{Label, Notebook, Orientation};
use lookin::core::app_events::app_events_subscribe;
use lookin::core::app_events::AppEvent;
use lookin::core::app_types::App;
use lookin::core::file_types::FileKind;
use lookin::core::view_modes::SidebarView;
use lookin::core::view_modes::SortMode;
use lookin::editor::editor::editor_set_open_hook;
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::explorer_tree::ExplorerTreeObj;
use lookin::explorer::file_list::{
    cancel_git_status_scan, files_any_expanded, on_tree_row_toggled, populate_tree, refresh_git_status_in_place,
    toggle_collapse_expand_files,
};
use lookin::explorer::file_list_nav::{
    activate_selected_entry, cancel_listing_scans, check_listing, cycle_sort_mode, go_back_directory,
    go_forward_directory, go_history_directory, go_to_parent_directory, navigate_to_path, on_row_activated,
    refresh_listing, refresh_listing_with_path, reload_directory, reveal_path_in_tree, toggle_bookmarks_view,
    toggle_hidden_files, toggle_remote_view,
};
use lookin::explorer::tree_nav::{tree_nav_select, tree_nav_selected_row, tree_nav_tree};
use lookin::preview::preview_state;
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "file_list",
    display: true,
    cases: &[
        ("listing", listing),
        ("hidden_and_sort", hidden_and_sort),
        ("merge", merge),
        ("navigation", navigation),
        ("reveal", reveal),
        ("activate", activate),
        ("views", views),
        ("git", git_case),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    /// the folder of the test
    static ROOT: RefCell<String> = const { RefCell::new(String::new()) };
    static APP: Cell<Option<App>> = const { Cell::new(None) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("file-list-XXXXXX").to_str().unwrap().to_string();
    // The trash and the configuration: the test's
    let data = format!("{root}/data");
    setenv("XDG_DATA_HOME", &data);
    setenv("XDG_CONFIG_HOME", &data);
    setenv("GIT_CONFIG_NOSYSTEM", "1");
    ROOT.set(root);
    make_tree();
}

fn fini() {
    if let Some(app) = APP.get() {
        cancel_listing_scans(app);
    }
    let locked = at("d/locked");
    // (the C ignored the result)
    let _ = std::fs::set_permissions(&locked, std::os::unix::fs::PermissionsExt::from_mode(0o700));
    let root = ROOT.with_borrow(String::clone);
    let _ = std::process::Command::new("rm").args(["-rf", &root]).status();
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

fn calls_push(s: &str) {
    CALLS.with_borrow_mut(|c| c.push_str(s));
}

fn calls_clear() {
    CALLS.with_borrow_mut(String::clear);
}

fn app() -> App {
    APP.get().expect("the application")
}

fn tree() -> ExplorerTreeObj {
    tree_nav_tree(app()).expect("a tree")
}

fn rel(path: &str) -> String {
    ROOT.with_borrow(|root| path.strip_prefix(root.as_str()).unwrap_or(path).to_string())
}

/// reload_directory() forgets the file shown (the real preview_state): a
/// marker file is put in the preview, and the next event (or the calls
/// cleared) logs its loss with the folder shown then
const MARK: &[u8] = b"/fltest-mark";

fn note_reload(app: App) {
    if preview_state::path(app).is_none() {
        calls_push(&format!("[reload {}]", base_dir()));
        preview_state::set_file(app, Some(MARK), Some(b"mark"));
    }
}

/// The editor's open hook (a file without a tab): the file opened
fn on_open(_app: App, name: Option<&[u8]>, path: &[u8], _dedicated: bool) -> bool {
    let name = name.map_or("(null)".into(), String::from_utf8_lossy);
    calls_push(&format!("[editor {name} {}]", rel(&String::from_utf8_lossy(path))));
    true
}

fn on_chrome(app: App) {
    note_reload(app);
    calls_push("[chrome]");
}

fn on_status(app: App) {
    calls_push(&format!("[status {}]", notice(app).as_deref().unwrap_or("-")));
}

fn on_layout(_app: App) {
    calls_push("[layout]");
}

fn on_rebuilt(_app: App) {
    calls_push("[rebuilt]");
}

fn on_selection(t: &ExplorerTreeObj) {
    let label = t.selected().map_or("-".to_string(), |row| row.label());
    calls_push(&format!("[selection {label}]"));
}

/// The scans done (a directory listing, a level, git)
fn settle() {
    spin(300);
    let mut i = 0;
    while i < 100 && app().explorer.scan_pending.get() {
        spin(50);
        i += 1;
    }
    spin(300);
}

fn at(r: &str) -> String {
    ROOT.with_borrow(|root| format!("{root}/{r}"))
}

fn write_file(r: &str, text: &str) {
    let p = at(r);
    // (the C ignored failures here)
    let _ = std::fs::create_dir_all(std::path::Path::new(&p).parent().unwrap());
    let _ = std::fs::write(&p, text);
}

fn git(dir: &str, args: &[&str]) {
    // (the C ignored the result)
    let _ = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .current_dir(at(dir))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

fn n_children(row: &RowObj) -> u32 {
    row.n_children()
}

fn child(row: &RowObj, i: u32) -> RowObj {
    row.child(i).expect("a child")
}

fn is_expanded(row: &RowObj) -> bool {
    tree().is_expanded(row)
}

fn set_expanded(row: &RowObj, expanded: bool) {
    tree().set_expanded(row, expanded);
}

fn root_row() -> RowObj {
    tree().root()
}

/// The rows below parent: " name" (a folder "name/", expanded "+{...}", a
/// badge "[M]")
fn rows_text(s: &mut String, parent: &RowObj) {
    for i in 0..n_children(parent) {
        let c = child(parent, i);
        let dir = c.is("dir");
        s.push_str(&format!(" {}{}", c.label(), if dir { "/" } else { "" }));
        if !c.badge().is_empty() {
            s.push_str(&format!("[{}]", markup_text(&c.badge())));
        }
        if is_expanded(&c) {
            s.push_str("+{");
            rows_text(s, &c);
            s.push_str(" }");
        }
    }
}

fn rows() -> String {
    let mut s = String::new();
    rows_text(&mut s, &root_row());
    s
}

/// Listings and git badges arrive asynchronously: under load (make check)
/// they may land after settle(), so poll up to 5 s before comparing
fn assert_rows(expected: &str) {
    let mut text = rows();
    let end = Instant::now() + Duration::from_secs(5);
    while text != expected && Instant::now() < end {
        spin(50);
        text = rows();
    }
    assert_eq!(text, expected);
}

/// The row of path (relative to the folder of the test)
fn find_in(parent: &RowObj, path: &str) -> Option<RowObj> {
    parent.find_by_path(path)
}

fn find(r: &str) -> RowObj {
    // The listing may still be on its way on a busy machine
    crate::support::wait_for(Duration::from_secs(5), || find_in(&root_row(), &at(r)).is_some());
    find_in(&root_row(), &at(r)).expect("a row of that path")
}

fn selected() -> String {
    tree_nav_selected_row(app()).map_or("-".to_string(), |row| rel(&row.path()))
}

fn expanded_text() -> String {
    let mut keys: Vec<String> =
        app().explorer.expanded_paths.borrow().iter().map(|k| rel(&String::from_utf8_lossy(k))).collect();
    keys.sort();
    keys.iter().map(|k| format!(" {k}")).collect()
}

fn assert_expanded(expected: &str) {
    assert_eq!(expanded_text(), expected);
}

fn make_tree() {
    write_file("d/a/x.txt", "x\n");
    write_file("d/a/sub/s.c", "int s;\n");
    let _ = std::fs::create_dir_all(at("d/b"));
    write_file("d/locked/l.txt", "l\n");
    let _ = std::fs::set_permissions(at("d/locked"), std::os::unix::fs::PermissionsExt::from_mode(0o0));
    write_file("d/f.txt", "text\n");
    write_file("d/.hid.txt", "h\n");
    write_file("d/z.zip", "PK\x03\x04");
    const MP4: [u8; 16] = [0, 0, 0, 0x18, b'f', b't', b'y', b'p', b'i', b's', b'o', b'm', 0, 0, 0, 0];
    let _ = std::fs::write(at("d/movie.mp4"), MP4);
    const PNG: [u8; 12] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', 0, 0, 0, 0];
    let _ = std::fs::write(at("d/pic.png"), PNG);
    // A repository: README changed, lib/l.c committed, new.txt untracked
    write_file("repo/README", "readme\n");
    write_file("repo/lib/l.c", "int l;\n");
    git("repo", &["init", "-q"]);
    git("repo", &["add", "README", "lib/l.c"]);
    git("repo", &["commit", "-q", "-m", "c"]);
    write_file("repo/README", "changed\n");
    write_file("repo/new.txt", "new\n");
}

/// The video tab shown in the editor panel (the real video_tab and
/// editor_notebooks): its name and path, read from its label (icon, name;
/// the path as tooltip)
fn video_tab_shown() -> String {
    let nb = app().editors.panel.get().unwrap().first_child().and_downcast::<Notebook>();
    let Some(nb) = nb else { return "none".to_string() };
    let label = nb.tab_label(&nb.nth_page(nb.current_page()).unwrap()).unwrap();
    format!(
        "[video {} {}] of {}",
        to::<Label>(nth_child(&label, 1)).label(),
        rel(&tooltip(&label).unwrap()),
        nb.n_pages()
    )
}

fn setup(dir: &str) {
    if APP.get().is_none() {
        calls_clear();
        editor_set_open_hook(Some(on_open));
        let app = app_new();
        APP.set(Some(app));
        app.workspaces.count.set(1);
        with_tree(app);
        tree().connect_row_toggled(move |_, row, open| on_tree_row_toggled(app, row, open));
        tree().connect_row_activated(move |_, row| on_row_activated(app, row));
        let viewer = viewer_box(app);
        let stack = gtk4::Stack::new();
        stack.add_named(&text_view(app), Some("text"));
        app.preview.stack.set(Some(&stack));
        notebook(app).append_page(&stack, None::<&Label>);
        notebook(app).append_page(&Label::new(Some("x")), None::<&Label>);
        let bx = gtk4::Box::new(Orientation::Horizontal, 0);
        bx.append(&gtk4::ScrolledWindow::builder().child(&tree().widget()).build());
        bx.append(&viewer);
        let editor_box = gtk4::Box::new(Orientation::Vertical, 0); // video tabs
        app.editors.panel.set(Some(editor_box.upcast_ref()));
        bx.append(&editor_box);
        let win = new_window(app);
        win.set_default_size(600, 900);
        win.set_child(Some(&bx));
        win.present();
        app_events_subscribe(app, AppEvent::ChromeChanged, Some(on_chrome));
        app_events_subscribe(app, AppEvent::StatusChanged, Some(on_status));
        app_events_subscribe(app, AppEvent::LayoutChanged, Some(on_layout));
        app_events_subscribe(app, AppEvent::LayoutRebuilt, Some(on_rebuilt));
    }
    let app = app();
    cancel_listing_scans(app);
    settle();
    app.explorer.expanded_paths.borrow_mut().clear();
    app.explorer.view.set(SidebarView::Files);
    app.explorer.show_hidden.set(false);
    app.explorer.sort_mode.set(SortMode::Name);
    app.explorer.base_dir.set(Some(at(dir).as_bytes())); // first: the git scan that follows reads it
    populate_tree(app, at(dir).as_bytes(), false, SortMode::Name);
    settle();
    notice_clear(app);
    note_reload(app);
    calls_clear();
}

/// note_reload() then the calls cleared
fn reset_calls() {
    note_reload(app());
    calls_clear();
}

fn with_path(path: &str, f: fn(App, &[u8])) {
    f(app(), at(path).as_bytes());
}

fn refresh_with(path: &str) {
    refresh_listing_with_path(app(), Some(at(path).as_bytes()));
}

fn base_dir() -> String {
    text(&app().explorer.base_dir).map_or("(null)".to_string(), |dir| rel(&dir))
}

fn call(f: fn(App)) {
    f(app());
}

fn any_expanded() -> bool {
    files_any_expanded(app())
}

fn listing() {
    if no_display() {
        return;
    }
    setup("d");
    // Folders first, a placeholder in each; no hidden entry
    assert_rows(" a/ b/ locked/ f.txt movie.mp4 pic.png z.zip");
    // A folder read when expanded, kept as expanded
    set_expanded(&find("d/a"), true);
    settle();
    assert_rows(" a/+{ sub/ x.txt } b/ locked/ f.txt movie.mp4 pic.png z.zip");
    assert_expanded(" /d/a");
    assert_eq!(calls(), "[layout]");
    // An empty folder, an unreadable one
    set_expanded(&find("d/b"), true);
    set_expanded(&find("d/locked"), true);
    settle();
    assert_rows(
        " a/+{ sub/ x.txt } b/+{   (empty) } locked/+{   (cannot read directory) } f.txt movie.mp4 pic.png z.zip",
    );
    // A subfolder expanded, then its parent collapsed: both forgotten, the
    // parent's rows dropped
    set_expanded(&find("d/a/sub"), true);
    settle();
    assert_expanded(" /d/a /d/a/sub /d/b /d/locked");
    set_expanded(&find("d/a"), false);
    settle();
    assert_expanded(" /d/b /d/locked");
    assert_eq!(n_children(&find("d/a")), 1);
    assert!(!find("d/a").loaded());
    // Collapsed before its level is read: left collapsed and not read
    set_expanded(&find("d/a"), true);
    set_expanded(&find("d/a"), false);
    settle();
    assert_eq!(n_children(&find("d/a")), 1);
    assert!(!find("d/a").loaded());
    // The collapse / expand toggle: something expanded, so all collapse;
    // every folder forgotten, one not shown too (no row collapsed then)
    set_expanded(&find("d/b"), false);
    set_expanded(&find("d/locked"), false);
    app().explorer.expanded_paths.borrow_mut().insert(at("d/gone").into_bytes());
    assert!(any_expanded());
    call(toggle_collapse_expand_files);
    settle();
    assert_expanded("");
    set_expanded(&find("d/b"), true);
    set_expanded(&find("d/locked"), true);
    settle();
    assert!(any_expanded());
    call(toggle_collapse_expand_files);
    settle();
    assert!(!any_expanded());
    assert_expanded("");
    // then every folder below the root expanded
    call(toggle_collapse_expand_files);
    settle();
    assert!(any_expanded());
    assert!(calls().contains("[layout]"));
    // An empty root folder: no "(empty)" row at the top
    with_path("d/b", reload_directory);
    settle();
    assert_rows("");
}

fn hidden_and_sort() {
    if no_display() {
        return;
    }
    setup("d");
    call(toggle_hidden_files);
    settle();
    assert!(app().explorer.show_hidden.get());
    assert_rows(" ./ a/ b/ locked/ .hid.txt f.txt movie.mp4 pic.png z.zip"); // the folder itself too
    assert!(!child(&root_row(), 0).is_container()); // not expandable
    assert!(calls().contains("[chrome]"));
    call(toggle_hidden_files);
    settle();
    assert_rows(" a/ b/ locked/ f.txt movie.mp4 pic.png z.zip");
    reset_calls();
    let before = app().explorer.sort_mode.get();
    call(cycle_sort_mode);
    settle();
    assert_ne!(app().explorer.sort_mode.get(), before);
    assert!(calls().contains("[status"));
}

fn select(row: &RowObj) {
    tree_nav_select(app(), row);
}

fn unlink(r: &str) {
    // (the C ignored the result)
    let _ = std::fs::remove_file(at(r));
}

fn merge() {
    if no_display() {
        return;
    }
    setup("d");
    set_expanded(&find("d/a"), true);
    settle();
    select(&find("d/f.txt"));
    let kept = find("d/a/x.txt");
    let folder = find("d/a");
    // A file made: the listing merged, the rows there kept
    write_file("d/a/y.txt", "y\n");
    write_file("d/g.txt", "g\n");
    refresh_listing(app());
    settle();
    assert_rows(" a/+{ sub/ x.txt y.txt } b/ locked/ f.txt g.txt movie.mp4 pic.png z.zip");
    assert!(find("d/a/x.txt") == kept);
    assert!(find("d/a") == folder);
    assert_eq!(selected(), "/d/f.txt");
    // Nothing changed: a check leaves everything
    reset_calls();
    call(check_listing);
    settle();
    assert!(find("d/a/x.txt") == kept);
    assert_eq!(selected(), "/d/f.txt");
    // Removed: their rows go
    unlink("d/a/y.txt");
    unlink("d/g.txt");
    // refresh_listing_with_path: that entry selected
    refresh_with("d/a/x.txt");
    settle();
    assert_rows(" a/+{ sub/ x.txt } b/ locked/ f.txt movie.mp4 pic.png z.zip");
    assert_eq!(selected(), "/d/a/x.txt");
    // Read again during a workspace switch, a file made, the entry selected
    // kept: the selection told again (the preview shows this workspace's)
    write_file("d/n.txt", "");
    let id = tree().connect_selection_changed(on_selection);
    reset_calls();
    app().workspaces.switching.set(true);
    refresh_with("d/a/x.txt");
    app().workspaces.switching.set(false);
    settle();
    unlink("d/n.txt");
    tree().disconnect(id);
    assert_eq!(selected(), "/d/a/x.txt");
    assert!(calls().contains("[selection x.txt]"));
    // Many changes at once: the level made again, the expansion kept
    set_expanded(&find("d/a/sub"), true);
    settle();
    let old = find("d/f.txt"); // held
    for i in 0..70 {
        write_file(&format!("d/m{i:02}"), "");
    }
    refresh_listing(app());
    settle();
    assert!(find_in(&root_row(), &at("d/m69")).is_some());
    assert!(is_expanded(&find("d/a")));
    assert!(find("d/f.txt") != old);
    assert!(is_expanded(&find("d/a/sub"))); // below too
    drop(old);
    for i in 0..70 {
        unlink(&format!("d/m{i:02}"));
    }
}

fn navigation() {
    if no_display() {
        return;
    }
    setup("d");
    with_path("d/a", reload_directory);
    settle();
    assert_eq!(base_dir(), "/d/a");
    assert!(calls().starts_with("[chrome][reload /d/a]"));
    assert_rows(" sub/ x.txt");
    assert_eq!(selected(), "/d/a/sub");
    // The folder shown, given as app.explorer.base_dir (which the reload frees):
    // read again
    write_file("d/a/y.txt", "y\n");
    reload_directory(app(), &app().explorer.base_dir.get().unwrap_or_default());
    settle();
    assert_eq!(base_dir(), "/d/a");
    assert_rows(" sub/ x.txt y.txt");
    unlink("d/a/y.txt");
    // Not a folder: nothing
    with_path("d/missing", reload_directory);
    assert_eq!(base_dir(), "/d/a");
    // The parent: the folder left selected
    call(go_to_parent_directory);
    settle();
    assert_eq!(base_dir(), "/d");
    assert_eq!(selected(), "/d/a");
    // A file: its folder, it selected
    with_path("d/a/sub/s.c", navigate_to_path);
    settle();
    assert_eq!(base_dir(), "/d/a/sub");
    assert_eq!(selected(), "/d/a/sub/s.c");
    // The history: back to /d, its row selected then; forward again
    call(go_back_directory);
    settle();
    assert_eq!(base_dir(), "/d");
    assert_eq!(selected(), "/d/a");
    call(go_forward_directory);
    settle();
    assert_eq!(base_dir(), "/d/a/sub");
    notice_clear(app());
    call(go_forward_directory);
    assert_eq!(notice(app()).as_deref(), Some("No later folder"));
    go_history_directory(app(), true, 2);
    settle();
    assert_eq!(base_dir(), "/d/a");
    // back into the parent of the folder shown: the folder selected
    go_history_directory(app(), true, 1);
    settle();
    assert_eq!(base_dir(), "/d");
    // A file not first in its folder: it selected
    with_path("d/f.txt", navigate_to_path);
    settle();
    assert_eq!(selected(), "/d/f.txt");
    // The parent: the folder left selected, not the entry selected before
    with_path("d/b", reload_directory);
    settle();
    call(go_to_parent_directory);
    settle();
    assert_eq!(selected(), "/d/b");
    // Back to a folder that is not the parent, left with nothing selected:
    // its first row, not an entry named as the folder left
    write_file("h/a1/b/f", "");
    write_file("h/b/f", "");
    with_path("h", reload_directory);
    settle();
    tree().unselect_all();
    with_path("h/a1/b", reload_directory);
    settle();
    call(go_back_directory);
    settle();
    assert_eq!(base_dir(), "/h");
    assert_eq!(selected(), "/h/a1");
}

fn reveal() {
    if no_display() {
        return;
    }
    setup("d");
    // Inside: its folders expanded, it selected
    with_path("d/a/sub/s.c", reveal_path_in_tree);
    settle();
    assert_eq!(base_dir(), "/d");
    assert_expanded(" /d/a /d/a/sub");
    assert_eq!(selected(), "/d/a/sub/s.c");
    // A folder whose name only starts as the root's: outside
    with_path("d/a", reload_directory);
    settle();
    write_file("d/ab/w.txt", "w\n");
    with_path("d/ab/w.txt", reveal_path_in_tree);
    settle();
    assert_eq!(base_dir(), "/d/ab");
    assert_eq!(selected(), "/d/ab/w.txt");
    let _ = std::process::Command::new("rm").args(["-rf", &at("d/ab")]).status();
}

fn activate() {
    if no_display() {
        return;
    }
    setup("d");
    // A folder: expanded, then collapsed
    select(&find("d/a"));
    call(activate_selected_entry);
    settle();
    assert!(is_expanded(&find("d/a")));
    call(activate_selected_entry);
    assert!(!is_expanded(&find("d/a")));
    // An archive: as a folder
    select(&find("d/z.zip"));
    call(activate_selected_entry);
    settle();
    assert!(is_expanded(&find("d/z.zip")));
    // A video: a tab of its own
    reset_calls();
    select(&find("d/movie.mp4"));
    call(activate_selected_entry);
    assert_eq!(calls(), "[layout][chrome][rebuilt]"); // the editor panel shown
    assert_eq!(video_tab_shown(), "[video movie.mp4 /d/movie.mp4] of 1");
    // as the preview knows it (the file's kind not read again)
    reset_calls();
    preview_state::set_file(app(), Some(at("d/f.txt").as_bytes()), Some(b"f.txt"));
    preview_state::set_detected(app(), FileKind::Video, None, None);
    select(&find("d/f.txt"));
    call(activate_selected_entry);
    assert_eq!(calls(), "[layout][chrome][rebuilt]");
    assert_eq!(video_tab_shown(), "[video f.txt /d/f.txt] of 2");
    preview_state::set_detected(app(), FileKind::Text, None, None);
    // An image: the viewer shown, the preview in front
    reset_calls();
    app().preview.panel.get().unwrap().set_visible(false);
    notebook(app()).set_current_page(Some(1));
    select(&find("d/pic.png"));
    call(activate_selected_entry);
    assert!(visible(app().preview.panel.get().unwrap()));
    assert_eq!(notebook(app()).current_page(), Some(0));
    assert_eq!(calls(), "[layout][chrome][rebuilt]");
    // A text: the editor (a double click as Enter)
    reset_calls();
    tree().emit_by_name::<()>("row-activated", &[&find("d/f.txt")]);
    assert_eq!(calls(), "[editor f.txt /d/f.txt]");
    assert_eq!(selected(), "/d/f.txt");
    // Nothing selected: nothing
    tree().unselect_all();
    reset_calls();
    call(activate_selected_entry);
    assert_eq!(calls(), "");
}

fn sidebar_view() -> SidebarView {
    app().explorer.view.get()
}

fn views() {
    if no_display() {
        return;
    }
    setup("d");
    call(toggle_bookmarks_view);
    assert_eq!(sidebar_view(), SidebarView::Bookmarks);
    call(toggle_bookmarks_view); // again: back to the files
    settle();
    assert_eq!(sidebar_view(), SidebarView::Files);
    call(toggle_remote_view);
    assert_eq!(sidebar_view(), SidebarView::Remote);
    // Back to the files from a view other than the bookmarks: the first row
    // selected, then the listing read again selects the entry selected
    // before
    let id = tree().connect_selection_changed(on_selection);
    reset_calls();
    call(toggle_remote_view);
    settle();
    tree().disconnect(id);
    assert!(calls().contains("[selection a]"));
    call(toggle_remote_view);
    call(toggle_bookmarks_view); // from another view: that view
    assert_eq!(sidebar_view(), SidebarView::Bookmarks);
    // The parent from another view: back to the files
    call(go_to_parent_directory);
    settle();
    assert_eq!(sidebar_view(), SidebarView::Files);
    assert_eq!(base_dir(), "/d");
}

fn git_case() {
    if no_display() {
        return;
    }
    setup("repo");
    settle();
    assert_rows(" lib/ README[M] new.txt[U]");
    set_expanded(&find("repo/lib"), true);
    settle();
    assert_rows(" lib/+{ l.c } README[M] new.txt[U]");
    // A file below changed: its badge and its folder's, in place
    write_file("repo/lib/l.c", "int l2;\n");
    let row = find("repo/lib/l.c");
    refresh_git_status_in_place(app());
    settle();
    assert_rows(" lib/[M]+{ l.c[M] } README[M] new.txt[U]");
    assert!(find("repo/lib/l.c") == row);
    // Staged meanwhile, asked again while it runs: the last state
    refresh_git_status_in_place(app());
    git("repo", &["add", "-A"]);
    refresh_git_status_in_place(app());
    settle();
    assert_rows(" lib/[M]+{ l.c[M] } README[M] new.txt[A]");
    call(cancel_git_status_scan);
}
