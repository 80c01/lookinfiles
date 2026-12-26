//! session on the real session_store, layout_store, editor, editor_session
//! and workspace modules (an explorer tree outside the window; the
//! workspaces' state checked: folder, expanded folders, selection, hidden
//! files, sort, view). Saving at quit (workspaces without a folder
//! skipped, the current one, the selection of the files view only, an
//! unknown machine dropped, expanded folders sorted, the panels; a failure
//! printed), a workspace saved on its own (out of range, no folder), opened
//! in a new workspace (missing, garbage, folder gone, all in use, the
//! panels never all hidden), the session restored (folders gone skipped,
//! the current one shown, the explorer focused), NULL calls. Needs a
//! display: skipped without.

use crate::support::app::{app_new, keep as hold, new_notebook, with_tree};
use crate::support::display::no_display;
use crate::support::gui::{focus, window};
use crate::support::{setenv, text, tmp_dir, Suite};
use gtk4::prelude::*;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::{App, VirtualLayout, MAX_VIRTUAL_LAYOUTS};
use lookin::core::view_modes::SidebarView;
use lookin::core::view_modes::SortMode;
use lookin::widgets::dialog::window_overlay_new;
use lookin::workspace::session::{
    session_open_workspace, session_restore, session_save_now, session_save_workspace, WorkspaceError,
};
use lookin::workspace::session_store::session_default_path;
use lookin::workspace::workspace::workspace_add;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const SUITE: Suite = Suite {
    name: "session",
    display: true,
    init: Some(init),
    fini: Some(fini),
    cases: &[
        ("save_now", save_now),
        ("save_workspace", save_workspace),
        ("open_workspace", open_workspace),
        ("restore", restore),
    ],
};

static DIR: OnceLock<PathBuf> = OnceLock::new();

thread_local! {
    static APP: Cell<Option<App>> = const { Cell::new(None) };
    static WIN: RefCell<Option<gtk4::Window>> = const { RefCell::new(None) };
    static CHANGED: Cell<i32> = const { Cell::new(0) };
    static PRINTED: RefCell<String> = const { RefCell::new(String::new()) };
}

fn dir() -> &'static Path {
    DIR.get().unwrap()
}

fn d() -> String {
    dir().to_str().unwrap().to_string()
}

fn init() {
    setenv("LANGUAGE", "C");
    let dir = tmp_dir("test-session-XXXXXX");
    setenv("XDG_CONFIG_HOME", dir.to_str().unwrap());
    DIR.set(dir).unwrap();
    for mk in ["a", "b", "b/x"] {
        std::fs::create_dir(path_in(mk)).unwrap();
    }
    write_file("b/two.c", "text\n");
}

fn fini() {
    let status = std::process::Command::new("rm").arg("-rf").arg(dir()).status().unwrap();
    assert!(status.success());
}

fn app() -> App {
    APP.get().expect("the application")
}

fn init_workspace(ws: &VirtualLayout) {
    ws.files_vis.set(true);
    ws.preview_vis.set(true);
    ws.right_frac.set(0.7);
    ws.editor_frac.set(0.5);
}

fn base_name(p: Option<String>) -> String {
    p.map_or("-".to_string(), |p| Path::new(&p).file_name().unwrap().to_str().unwrap().to_string())
}

/// Workspace i as restored: folder (base name), expanded folders,
/// selection (base name), hidden files, sort, view
fn ws_state(i: usize) -> String {
    let ws = &app().workspaces.layouts[i];
    format!(
        "{} {} {} {} {} {}",
        base_name(text(&ws.base_dir)),
        ws.expanded_paths.borrow().len(),
        base_name(text(&ws.selected_path)),
        i32::from(ws.show_hidden.get()),
        ws.sort_mode.get() as i32,
        ws.sidebar_view.get() as i32
    )
}

fn assert_ws(i: usize, want: &str) {
    assert_eq!(ws_state(i), want);
}

fn on_changed(_a: App) {
    CHANGED.set(CHANGED.get() + 1);
}

fn path_in(rel: &str) -> PathBuf {
    dir().join(rel)
}

fn bytes(rel: &str) -> Vec<u8> {
    path_in(rel).into_os_string().into_encoded_bytes()
}

fn win() -> gtk4::Window {
    WIN.with_borrow(Clone::clone).expect("the window")
}

fn default_path() -> PathBuf {
    PathBuf::from(String::from_utf8(session_default_path()).unwrap())
}

fn setup(n: i32) {
    let app = app_new();
    APP.set(Some(app));
    app.workspaces.count.set(n);
    app.explorer.base_dir.set(Some(d().as_bytes()));
    app.explorer.start_dir.set(Some(d().as_bytes()));
    with_tree(app);
    let left = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    left.append(&app.explorer.tree_view.get().unwrap());
    app.explorer.panel.set(Some(left.upcast_ref()));
    let view = gtk4::TextView::new();
    app.preview.text_view.set(Some(&view));
    app.preview.buffer.set(Some(&hold(view.buffer())));
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    bx.append(&left);
    bx.append(&new_notebook(app));
    bx.append(&view);
    let win = window(window_overlay_new(Some(bx.upcast_ref())));
    app.frame.window.set(Some(&win));
    WIN.set(Some(win));
    for ws in &app.workspaces.layouts[..n as usize] {
        init_workspace(ws);
    }
    app_events_subscribe(app, AppEvent::LayoutChanged, Some(on_changed));
    CHANGED.set(0);
    let _ = std::fs::remove_file(default_path());
}

fn teardown() {
    let app = app();
    // A listing the real workspace started ends with the window
    if let Some(listing) = app.explorer.cancellable.get() {
        listing.cancel();
    }
    WIN.take().expect("the window").destroy();
    app_events_free(app);
}

fn session_text() -> Option<String> {
    std::fs::read_to_string(default_path()).ok()
}

fn save_now() {
    if no_display() {
        return;
    }
    setup(3);
    let app = app();
    // Nothing to save: no file
    session_save_now(app);
    assert!(session_text().is_none());
    assert_eq!(CHANGED.get(), 1);
    let a = &app.workspaces.layouts[0];
    a.base_dir.set(Some(&bytes("a")));
    for rel in ["a/z", "a/b"] {
        a.expanded_paths.borrow_mut().insert(path_in(rel).to_str().unwrap().as_bytes().to_vec());
    }
    a.selected_path.set(Some(&bytes("a/one.txt")));
    a.show_hidden.set(true);
    a.sort_mode.set(SortMode::Size);
    a.remote_id.set(Some(b"nowhere")); // no such machine: dropped
    a.files_vis.set(false);
    a.right_orient.set(gtk4::Orientation::Vertical);
    a.main_frac.set(0.25);
    let b = &app.workspaces.layouts[2];
    b.base_dir.set(Some(&bytes("b")));
    b.selected_path.set(Some(&bytes("b/two.c")));
    b.sidebar_view.set(SidebarView::Bookmarks); // bookmarks: no selection kept
    app.workspaces.current.set(2);
    session_save_now(app);
    let text = session_text().expect("the session saved");
    assert!(text.contains("workspaces=2\n"));
    assert!(text.contains("current=2\n"));
    assert!(text.contains(&format!("expanded={}/a/b;{}/a/z;\n", d(), d())));
    assert!(text.contains("one.txt"));
    assert!(!text.contains("two.c"));
    assert!(!text.contains("nowhere"));
    assert!(text.contains("hidden=true\n"));
    assert!(text.contains("sort=2\n"));
    assert!(text.contains("view=1\n"));
    assert!(text.contains("Explorer=false\n"));
    // Stacked in the first workspace's group only
    let second = text.find("[Workspace 2]").expect("a second workspace");
    let below = text.find("TerminalBelow=true\n");
    assert!(below.is_some_and(|b| b < second));
    assert!(!text[second..].contains("TerminalBelow=true\n"));
    assert!(text.contains("ExplorerWidth=0.25"));
    // The current workspace without a folder: the first saved one
    app.workspaces.current.set(1);
    session_save_now(app);
    assert!(session_text().unwrap().contains("current=1\n"));
    // Not written: said
    let p = default_path();
    let _ = std::fs::remove_file(&p);
    std::fs::create_dir(&p).unwrap();
    PRINTED.with_borrow_mut(String::clear);
    glib::set_printerr_handler(|text| PRINTED.with_borrow_mut(|p| p.push_str(text)));
    session_save_now(app);
    glib::unset_printerr_handler();
    let printed = PRINTED.with_borrow(|p| p.clone());
    assert!(printed.starts_with("[ Could not save the session to "));
    assert!(printed.ends_with(" ]\n"));
    std::fs::remove_dir(&p).unwrap();
    // No workspace at all
    app.workspaces.count.set(0);
    CHANGED.set(0);
    session_save_now(app);
    assert_eq!(CHANGED.get(), 0);
    app.workspaces.count.set(3);
    teardown();
}

/// The error of a call kept in e (the first one stays, as in a GError
/// location); true when it is Ok
fn keep(e: &mut Option<WorkspaceError>, result: Result<(), WorkspaceError>) -> bool {
    match result {
        Ok(()) => true,
        Err(err) => {
            if e.is_none() {
                *e = Some(err);
            }
            false
        }
    }
}

/// The error's domain is G_IO_ERROR and its code code
fn message(e: &Option<WorkspaceError>) -> String {
    e.as_ref().unwrap().to_string()
}

fn save_workspace() {
    if no_display() {
        return;
    }
    setup(2);
    let app = app();
    let out: Vec<u8> = path_in("saved.ini").to_str().unwrap().into();
    let mut err: Option<WorkspaceError> = None;
    assert!(!keep(&mut err, session_save_workspace(app, -1, &out)));
    assert!(!keep(&mut err, session_save_workspace(app, 2, &out)));
    assert!(matches!(err.take(), Some(WorkspaceError::Unknown)));
    assert_eq!(CHANGED.get(), 0);
    assert!(!keep(&mut err, session_save_workspace(app, 1, &out)));
    assert!(matches!(err, Some(WorkspaceError::NoFolder)));
    assert_eq!(message(&err), "This workspace has no folder");
    err = None;
    assert!(session_save_workspace(app, 1, &out).is_err());
    app.workspaces.layouts[1].base_dir.set(Some(&bytes("b")));
    assert!(keep(&mut err, session_save_workspace(app, 1, &out)));
    assert!(err.is_none());
    assert_eq!(CHANGED.get(), 3);
    let text = std::fs::read_to_string(path_in("saved.ini")).unwrap();
    assert!(text.contains("workspaces=1\n"));
    assert!(text.contains("/b\n"));
    std::fs::remove_file(path_in("saved.ini")).unwrap();
    teardown();
}

/// fmt with each %s (or %1$s) replaced by the test's folder
fn fill(fmt: &str) -> String {
    fmt.replace("%1$s", &d()).replace("%s", &d())
}

fn write_file(rel: &str, fmt: &str) {
    std::fs::write(path_in(rel), fill(fmt)).unwrap();
}

/// session_open_workspace(), its error kept in err; a path None is
/// refused as the C refused NULL
fn open(app: App, path: Option<&Path>, err: &mut Option<WorkspaceError>) -> bool {
    let Some(p) = path.map(|p| p.to_str().unwrap()) else { return false };
    keep(err, session_open_workspace(app, p.as_bytes()))
}

fn open_workspace() {
    if no_display() {
        return;
    }
    setup(1);
    let app = app();
    app.workspaces.layouts[0].base_dir.set(Some(&bytes("a")));
    let missing = path_in("missing.ini");
    let mut err: Option<WorkspaceError> = None;
    assert!(!open(app, None, &mut err));
    assert!(err.is_none());
    assert!(!open(app, Some(&missing), &mut err));
    assert!(matches!(err, Some(WorkspaceError::Unreadable)));
    assert_eq!(message(&err), "The saved workspace is missing or unreadable");
    err = None;
    write_file("garbage.ini", "not a [key file");
    assert!(!open(app, Some(&path_in("garbage.ini")), &mut None));
    write_file("gone.ini", "[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=%s/gone\n");
    assert!(!open(app, Some(&path_in("gone.ini")), &mut err));
    assert!(matches!(err, Some(WorkspaceError::FolderNotFound(_))));
    assert_eq!(message(&err), format!("Folder not found: {}/gone", d()));
    err = None;
    let num = || app.workspaces.count.get();
    let current = || app.workspaces.current.get();
    assert_eq!(num(), 1);
    // Everything hidden in the file: the preview shown
    write_file(
        "ok.ini",
        "[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=%s/b\nselected=%s/b/two.c\nexpanded=%s/b/x;\n\
         hidden=true\nsort=3\nview=2\nExplorer=false\nPreview=false\nTerminal=false\n\
         EditorPanel=false\nPreviewShare=0.4\n",
    );
    let ok = path_in("ok.ini");
    assert!(open(app, Some(&ok), &mut err));
    assert!(err.is_none());
    assert_eq!(num(), 2);
    assert_eq!(current(), 1);
    assert_ws(1, "b 1 two.c 1 3 2");
    let ws = &app.workspaces.layouts[1];
    assert!(!ws.files_vis.get());
    assert!(ws.preview_vis.get());
    assert!((ws.right_frac.get() - 0.4).abs() <= 1e-9);
    assert_eq!(ws.right_orient.get(), gtk4::Orientation::Horizontal);
    // A missing selection is not given
    write_file("nosel.ini", "[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=%s/a\nselected=%s/a/none\n");
    assert!(open(app, Some(&path_in("nosel.ini")), &mut None));
    assert_eq!(num(), 3);
    assert_eq!(current(), 2);
    assert_ws(2, "a 0 - 0 0 0");
    // A machine unknown: added, not restored
    write_file("remote.ini", "[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=/remote/x\nremote=m1\n");
    assert!(!open(app, Some(&path_in("remote.ini")), &mut err));
    assert!(matches!(err.take(), Some(WorkspaceError::NotConnected)));
    assert_eq!(num(), 4); // added in the start folder
    assert_eq!(text(&app.workspaces.layouts[3].base_dir).as_deref(), Some(d().as_str()));
    // All in use
    while num() < MAX_VIRTUAL_LAYOUTS as i32 {
        workspace_add(app);
    }
    let cur = current();
    assert!(!open(app, Some(&ok), &mut err));
    assert!(matches!(err, Some(WorkspaceError::AllInUse)));
    assert_eq!(message(&err), format!("All {MAX_VIRTUAL_LAYOUTS} workspaces are in use"));
    assert_eq!(num(), MAX_VIRTUAL_LAYOUTS as i32);
    assert_eq!(current(), cur);
    teardown();
}

fn write_session(fmt: &str) {
    let p = default_path();
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, fill(fmt)).unwrap();
}

fn hide_explorer_focus_text() {
    app().explorer.panel.get().unwrap().set_visible(false);
    app().preview.text_view.get().unwrap().grab_focus();
}

fn restore() {
    if no_display() {
        return;
    }
    setup(1);
    let num = || app().workspaces.count.get();
    let current = || app().workspaces.current.get();
    assert!(!session_restore(app()));
    write_session("[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=%s/gone\n");
    assert!(!session_restore(app()));
    assert_eq!(num(), 1);
    // The gone one skipped, the third current
    write_session(
        "[Session]\nworkspaces=3\ncurrent=3\n\n[Workspace 1]\ndir=%s/a\n\n[Workspace 2]\ndir=%s/gone\n\n\
         [Workspace 3]\ndir=%s/b\n",
    );
    assert!(session_restore(app()));
    assert_eq!(num(), 2);
    assert_eq!(current(), 1);
    assert_ws(0, "a 0 - 0 0 0");
    assert_ws(1, "b 0 - 0 0 0");
    assert!(focus(&win()) == app().explorer.tree_view.get());
    teardown();
    // The first current: shown again; the explorer hidden keeps the focus
    setup(1);
    write_session(
        "[Session]\nworkspaces=2\ncurrent=1\n\n[Workspace 1]\ndir=%s/a\nExplorer=false\n\n[Workspace 2]\n\
         dir=%s/b\n",
    );
    hide_explorer_focus_text();
    assert!(session_restore(app()));
    assert_eq!(num(), 2);
    assert_eq!(current(), 0);
    assert_ws(0, "a 0 - 0 0 0");
    assert_ws(1, "b 0 - 0 0 0");
    assert!(focus(&win()) == app().preview.text_view.widget());
    teardown();
    // A machine unknown counts as shown
    setup(1);
    write_session(
        "[Session]\nworkspaces=2\ncurrent=2\n\n[Workspace 1]\ndir=/remote/x\nremote=m1\n\n[Workspace 2]\n\
         dir=%s/b\nExplorer=false\n",
    );
    hide_explorer_focus_text(); // the current one shown: the focus stays
    assert!(session_restore(app()));
    assert_eq!(num(), 2);
    assert_eq!(current(), 1);
    assert_ws(1, "b 0 - 0 0 0");
    assert!(focus(&win()) == app().preview.text_view.widget());
    teardown();
    // At most MAX_VIRTUAL_LAYOUTS
    setup(1);
    let mut t = String::from("[Session]\nworkspaces=10\n");
    for i in 1..=10 {
        t.push_str(&format!("\n[Workspace {i}]\ndir=%1$s/a\n"));
    }
    write_session(&t);
    assert!(session_restore(app()));
    assert_eq!(num(), MAX_VIRTUAL_LAYOUTS as i32);
    teardown();
}
