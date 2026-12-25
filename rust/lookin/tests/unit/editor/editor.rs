//! editor in a window made by hand: the preview notebook (its first page
//! the preview) in the viewer box, the editor panel's box, a viewer buffer
//! for messages. Files of a folder of the test opened as tabs (their text,
//! line ending and final break, the language, the page made current,
//! opened once), a missing or too large file said in the viewer, media
//! previewed only, a binary file refused and another encoding converted
//! (notices), the open hook, the dedicated panel (open there, set / toggle,
//! the tabs moved and back), buffers and untitled tabs (their names),
//! find_tab by any spelling of the path, open_at (the cursor clamped,
//! inside a character: its start), split, views and close_other_views, the
//! current tab, the switch-page handler, closes (asking for a modified
//! file: Cancel keeps it, OK closes), close page / current, the workspace's
//! tabs detached, attached and freed, the workspace's question, saves
//! (written, the preview updated, LaTeX told, the disk changed), buffers
//! saved, the preview paused, tab_write. The code it calls is the real one
//! (preview_state, latex_build); no language server (support/fake_lsp.rs
//! turns them off).

use crate::support::app::{app_new, label_page, new_notebook, notebook, notice, spin, text_view};
use crate::support::display::no_display;
use crate::support::editor::{buffer, cursor, is_tab, list_tabs, same_tabs, tab_new, view};
use crate::support::gui::{all_of, buffer_text, focus_in, parent, to, visible, window};
use crate::support::{fake_lsp, set_contents, setenv, text, tmp_dir, Suite};
use gtk4::glib::{self, ControlFlow, SourceId};
use gtk4::prelude::*;
use gtk4::{Button, Entry, Label, Notebook, Orientation, Paned, TextBuffer, Widget, Window, WrapMode};
use lookin::core::app_events::{
    app_events_subscribe, APP_EVENT_CHROME_CHANGED, APP_EVENT_FILES_CHANGED, APP_EVENT_LATEX_SAVED,
    APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT, APP_EVENT_PREVIEW_STALE, APP_EVENT_STATUS_CHANGED,
};
use lookin::core::app_slots::Slot;
use lookin::core::app_types::{App, EditorMode, Tab};
use lookin::editor::editor::*;
use lookin::editor::editor_defs::{
    EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM, EDITOR_MOVE_DOWN, EDITOR_MOVE_LEFT,
    EDITOR_MOVE_RIGHT, EDITOR_MOVE_UP,
};
use lookin::editor::editor_save::editor_save_all;
use lookin::editor::editor_watch::{editor_watch_free, editor_watch_record};
use lookin::latex::latex_build::latex_build_exists;
use lookin::preview::preview_state::{self, *};
use lookin::widgets::dialog::{dismiss_top, is_open, window_overlay_new};
use lookin::widgets::diff_gutter;
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "editor",
    display: true,
    cases: &[
        ("open", open),
        ("hook_and_dedicated", hook_and_dedicated),
        ("buffers", buffers),
        ("open_at", open_at),
        ("views", views),
        ("current_and_switch", current_and_switch),
        ("close", close),
        ("workspace", workspace),
        ("save", save),
        ("modes_and_language", modes_and_language),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// AppEvent (core/app_events.rs)
// FileKind (core/file_types.rs)
use lookin::core::file_types::{FILE_KIND_IMAGE, FILE_KIND_TEXT};

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    /// the preview's file at the last [stale]
    static SEEN_PATH: RefCell<Option<String>> = const { RefCell::new(None) };
    /// the response to the next question (-1: none expected)
    static ANSWER: Cell<i32> = const { Cell::new(-1) };
    /// the status refreshes not logged
    static QUIET_STATUS: Cell<bool> = const { Cell::new(false) };
    static THE_APP: Cell<Option<App>> = const { Cell::new(None) };
    static THE_WIN: RefCell<Option<Window>> = const { RefCell::new(None) };
    static THE_DIR: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static HOOKED: RefCell<String> = const { RefCell::new(String::new()) };
    static HOOK_TAKES: Cell<bool> = const { Cell::new(false) };
}

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(None, None);
}

fn fini() {
    fake_lsp::cleanup();
}

fn push(s: &str) {
    EVENTS.with(|e| e.borrow_mut().push_str(s));
}

fn events_now() -> String {
    EVENTS.with(|e| e.borrow().clone())
}

fn events_clear() {
    EVENTS.with(|e| e.borrow_mut().clear());
}

fn on_event(what: &str) {
    push(&format!("[{what}]"));
}

fn on_chrome(_app: App) {
    on_event("chrome");
}

fn on_rebuilt(_app: App) {
    on_event("rebuilt");
}

fn on_layout(_app: App) {
    on_event("layout");
}

fn base_of(path: &str) -> String {
    Path::new(path).file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())
}

fn on_stale(app: App) {
    let string = |b: Option<Vec<u8>>| b.map(|b| String::from_utf8(b).expect("UTF-8"));
    let path = string(preview_state::path(app));
    if SEEN_PATH.with(|s| *s.borrow() != path) {
        let base = path.as_deref().map_or("-".to_string(), base_of);
        push(&format!(
            "[preview {} {} raw {} zoom {:.1}{}]",
            base,
            string(preview_state::name(app)).as_deref().unwrap_or("(null)"),
            preview_state_raw(app),
            preview_state_zoom(app),
            if preview_state_from_editor(app) != 0 { " from editor" } else { "" }
        ));
        SEEN_PATH.with(|s| *s.borrow_mut() = path);
    }
    on_event("stale");
}

fn on_files(_app: App) {
    on_event("files");
}

/// latex_build (Rust) on a save with compile-on-save: the file it keeps
fn on_latex_saved(app: App) {
    let base = base_of(text(&app.latex_saved_path).as_deref().unwrap_or(""));
    push(&format!("[latex saved {base}]"));
}

fn on_status(_app: App) {
    if !QUIET_STATUS.get() {
        on_event("status");
    }
}

fn the_window() -> Window {
    THE_WIN.with_borrow(Clone::clone).expect("the window")
}

/// The question asked (a dialog of the window): its message logged,
/// answered with ANSWER
fn on_answer() -> ControlFlow {
    let Some(win) = THE_WIN.with_borrow(Clone::clone).filter(is_open) else { return ControlFlow::Continue };
    let labels: Vec<String> = all_of::<Label>(&win).iter().map(|l| l.text().into()).collect();
    let ending = |end: &str| labels.iter().find(|l| l.ends_with(end));
    push(&format!("[asked {}]", ending("Close anyway?").or_else(|| ending("on Disk")).map_or("?", |l| l)));
    assert_ne!(ANSWER.get(), -1);
    if ANSWER.get() == 1 {
        let close = |b: &Button| b.label().as_deref() == Some("Close _Without Saving");
        all_of::<Button>(&win).into_iter().find(close).expect("the button").emit_clicked();
    } else {
        dismiss_top(&win);
    }
    ControlFlow::Continue
}

fn add_answer_timeout() -> SourceId {
    glib::timeout_add_local(Duration::from_millis(5), on_answer)
}

fn dir() -> PathBuf {
    THE_DIR.with(|d| d.borrow().clone())
}

fn path_in(name: &str) -> String {
    dir().join(name).to_string_lossy().into_owned()
}

fn file_in(name: &str, text: Option<&str>) -> String {
    let path = path_in(name);
    if let Some(t) = text {
        set_contents(&path, t);
    }
    path
}

fn write_bytes(path: &str, bytes: &[u8]) {
    glib::file_set_contents(path, bytes).expect("written");
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).expect("read")
}

fn shows(app: App, path: Option<&str>, kind: c_int) {
    let name = path.map(base_of);
    preview_state::set_file(app, path.map(str::as_bytes), name.as_deref().map(str::as_bytes));
    preview_state::set_detected(app, kind, None, None);
    preview_state_set_raw(app, 1);
    preview_state_set_zoom(app, 3.0);
    SEEN_PATH.with(|s| *s.borrow_mut() = path.map(str::to_string));
}

/// The widget of a slot of the app or of a tab
fn slot(s: &Slot<Widget>) -> Widget {
    s.get().expect("a widget")
}

/// The notebook of a tab
fn nb_of(t: &Tab) -> Notebook {
    to(slot(&t.nb))
}

fn viewer_box(app: App) -> gtk4::Box {
    to(slot(&app.viewer_box))
}

fn numbered(t: &Tab) -> bool {
    diff_gutter::line_numbers(&view(t))
}

/// The paned nb is in: its orientation, nb its first child
fn placed(nb: &Notebook) -> (Orientation, bool) {
    let paned = to::<Paned>(parent(nb));
    (paned.orientation(), paned.start_child().as_ref() == Some(nb.upcast_ref()))
}

fn untitled(app: App, nb: Option<&Notebook>, mode: EditorMode) -> Option<Tab> {
    open_untitled(app, nb, mode, None)
}

fn world_new() -> App {
    let app = app_new();
    THE_APP.set(Some(app));
    app.num_workspaces.set(1);
    app.current_ws.set(0);
    app.default_editor_mode.set(EDITOR_MODE_NOTEPAD);
    app.settings_update(|s| s.update_preview = 1);
    let text = text_view(app);
    let nb = new_notebook(app);
    label_page(&nb, "preview", "Preview");
    let viewer = gtk4::Box::new(Orientation::Vertical, 0);
    viewer.set_hexpand(true);
    viewer.append(&nb);
    viewer.append(&text);
    app.viewer_box.set(Some(viewer.upcast_ref()));
    let panel = gtk4::Box::new(Orientation::Vertical, 0);
    panel.set_hexpand(true);
    panel.set_visible(false);
    app.editor_box.set(Some(panel.upcast_ref()));
    let bx = gtk4::Box::new(Orientation::Horizontal, 0);
    bx.append(&viewer);
    bx.append(&panel);
    let win = window(window_overlay_new(Some(bx.upcast_ref())));
    win.set_default_size(1000, 600);
    app.window.set(Some(&win));
    THE_WIN.set(Some(win));
    nb.connect_switch_page(move |nb, _, n| on_editor_switch_page_changed(app, nb, n));
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
    app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, Some(on_rebuilt));
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, Some(on_stale));
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, Some(on_files));
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, Some(on_status));
    app_events_subscribe(app, APP_EVENT_LATEX_SAVED, Some(on_latex_saved));
    app.settings_update(|s| s.latex_on_save = 1);
    THE_DIR.with(|d| *d.borrow_mut() = tmp_dir("test_editor-XXXXXX"));
    preview_state_free(app);
    SEEN_PATH.with(|s| *s.borrow_mut() = None);
    ANSWER.set(-1);
    spin(20);
    events_clear();
    app
}

fn world_free() {
    let app = THE_APP.get().expect("the application");
    editor_watch_free(app);
    editor_set_open_hook(None);
    let tabs = app.editors.borrow().clone();
    editor_free_tabs(app, tabs, 1);
    app.editors.borrow_mut().clear();
    app.workspaces[0].editors.borrow_mut().clear();
    if let Some(win) = THE_WIN.take() {
        win.destroy();
    }
    spin(20);
    editor_watch_free(app);
    let _ = std::fs::remove_dir_all(dir());
    preview_state_free(app);
    THE_APP.set(None);
    events_clear();
}

/// Run the loop until an event is logged (5 s at most), then 20 ms more for
/// any that follow (deferred refreshes come late on a loaded machine)
fn spin_events() {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while events_now().is_empty() && std::time::Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    spin(20);
}

#[track_caller]
fn events_are(expected: &str) {
    assert_eq!(events_now(), expected);
    events_clear();
}

fn text_of(b: &TextBuffer) -> String {
    buffer_text(b, true)
}

#[track_caller]
fn assert_text(b: &TextBuffer, expected: &str) {
    assert_eq!(text_of(b), expected);
}

fn page_of(nb: &Notebook, t: &Tab) -> c_int {
    nb.page_num(&slot(&t.container)).map_or(-1, |n| n as c_int)
}

fn set_text(b: &TextBuffer, text: &str) {
    b.set_text(text);
}

fn open_file(app: App, name: &str, full: &str) {
    lookin::editor::editor::open_file(app, Some(name.as_bytes()), Some(full.as_bytes()));
}

fn find_tab(app: App, path: &str) -> Option<Tab> {
    editor_tab_of_path(app, path.as_bytes())
}

fn open_dedicated(app: App, name: &str, full: Option<&str>, keep: Option<&Entry>) -> Option<Tab> {
    let keep = keep.map(|k| k.clone().upcast());
    lookin::editor::editor::open_dedicated(app, Some(name.as_bytes()), full.map(str::as_bytes), keep)
}

fn open_at_path(app: App, path: &str, line: c_int, index: c_int) -> Option<Tab> {
    editor_goto(app, path.as_bytes(), line, index)
}

fn last_tab(app: App) -> Tab {
    list_tabs(&app.editors).last().unwrap().clone()
}

fn cur_page(nb: &Notebook) -> c_int {
    nb.current_page().map_or(-1, |n| n as c_int)
}

fn set_page(nb: &Notebook, i: c_int) {
    nb.set_current_page(Some(i as u32));
}

/// The focus is on entry
fn focused(entry: &Entry) -> bool {
    focus_in(&the_window(), entry)
}

fn modified(b: &TextBuffer) -> bool {
    b.is_modified()
}

// ---------------------------------------------------------------------------

fn open() {
    if no_display() {
        return;
    }
    let app = world_new();
    let a = file_in("a.txt", Some("one\ntwo\n"));
    let dos = file_in("dos.txt", Some("x\r\ny"));
    let org = file_in("plan.org", Some("* TODO\n"));
    // A text file: a tab of the preview notebook, current and focused
    open_file(app, "a.txt", &a);
    assert_eq!(app.editors.borrow().len(), 1);
    let t = list_tabs(&app.editors).remove(0);
    assert_eq!(text(&t.name).as_deref(), Some("a.txt"));
    assert_eq!(text(&t.path).as_deref(), Some(a.as_str()));
    assert!(nb_of(&t) == notebook(app));
    assert_text(&buffer(&t), "one\ntwo"); // the final break kept apart
    assert_eq!(t.final_break.get().map(|c| c.to_str().unwrap()), Some("\n"));
    assert_eq!(t.line_ending.get().map(|c| c.to_str().unwrap()), Some("Unix (LF)"));
    assert!(!modified(&buffer(&t)));
    assert!(!t.is_buffer.get());
    assert_eq!(t.mode.get(), EDITOR_MODE_NOTEPAD);
    assert_eq!(page_of(&notebook(app), &t), 1);
    assert_eq!(cur_page(&notebook(app)), 1);
    assert!(is_tab(app.last_focused(), &t));
    let (line, index) = cursor(&t);
    assert_eq!(line, 0);
    assert_eq!(index, 0);
    assert!(app.workspaces[0].editors.borrow().is_empty()); // the shown workspace's tabs are the application's
    assert_eq!(app.workspaces[0].notebook_page.get(), 1);
    assert!(events_now().contains("[chrome]"));
    events_clear();
    // Again: the same tab, made current
    set_page(&notebook(app), 0);
    app.set_last_focused(None);
    open_file(app, "a.txt", &a);
    assert_eq!(app.editors.borrow().len(), 1);
    assert_eq!(cur_page(&notebook(app)), 1);
    assert!(is_tab(app.last_focused(), &t));
    // CRLF, no final break; an Org file in Org mode
    open_file(app, "dos.txt", &dos);
    let d = find_tab(app, &dos).expect("a tab");
    assert_eq!(d.line_ending.get().map(|c| c.to_str().unwrap()), Some("Windows (CRLF)"));
    assert_eq!(d.final_break.get().map(|c| c.to_str().unwrap()), Some(""));
    assert_eq!(page_of(&notebook(app), &d), 2);
    app.default_editor_mode.set(EDITOR_MODE_VIM);
    open_file(app, "plan.org", &org);
    let o = find_tab(app, &org).expect("a tab");
    assert_eq!(o.mode.get(), EDITOR_MODE_ORGMODE);
    app.default_editor_mode.set(EDITOR_MODE_NOTEPAD);
    // find_tab: any spelling of the path; none
    let odd = format!("{}/./sub/../a.txt", dir().to_string_lossy());
    assert!(is_tab(find_tab(app, &odd), &t));
    assert!(find_tab(app, "/nonexistent/a.txt").is_none());
    // Missing: said in the viewer
    let gone = path_in("gone.txt");
    open_file(app, "gone.txt", &gone);
    assert_text(&app.buffer.get().unwrap(), "[ Cannot read: gone.txt ]");
    assert_eq!(app.editors.borrow().len(), 3);
    // Too large: said
    let big = file_in("big.txt", None);
    {
        use std::io::{Seek, SeekFrom, Write};
        let mut f = std::fs::File::create(&big).expect("created");
        assert_eq!(f.seek(SeekFrom::Start(2 * 1024 * 1024)).expect("seek"), 2 * 1024 * 1024);
        f.write_all(b"x").expect("written");
    }
    open_file(app, "big.txt", &big);
    assert_text(&app.buffer.get().unwrap(), "[ big.txt is too large to edit (2097153 bytes, limit 2097152) ]");
    assert_eq!(app.editors.borrow().len(), 3);
    // Media: the viewer shown on the preview, no tab
    let png = path_in("pic.png");
    write_bytes(&png, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
    slot(&app.viewer_box).set_visible(false);
    events_clear();
    open_file(app, "pic.png", &png);
    assert!(visible(slot(&app.viewer_box)));
    assert_eq!(cur_page(&notebook(app)), 0);
    assert_eq!(app.editors.borrow().len(), 3);
    assert!(events_now().contains("[chrome][rebuilt]"));
    // The preview's kind when it shows the file: an image kind previews a
    // text file, a text kind opens
    let txt = file_in("shown.txt", Some("text\n"));
    shows(app, Some(&txt), FILE_KIND_IMAGE);
    set_page(&notebook(app), 1);
    open_file(app, "shown.txt", &txt);
    assert!(find_tab(app, &txt).is_none());
    assert_eq!(cur_page(&notebook(app)), 0);
    preview_state::set_detected(app, FILE_KIND_TEXT, None, None);
    open_file(app, "shown.txt", &txt);
    assert!(find_tab(app, &txt).is_some());
    shows(app, None, FILE_KIND_TEXT);
    // A binary file: refused (a notice); another encoding: converted
    let bin = path_in("data.bin");
    write_bytes(&bin, b"\x00\x01\x02\xff\x00");
    open_file(app, "data.bin", &bin);
    assert!(find_tab(app, &bin).is_none());
    assert_eq!(notice(app).as_deref(), Some("data.bin is a binary file: previewed, not edited"));
    let latin = path_in("latin.txt");
    write_bytes(&latin, b"caf\xe9\n");
    open_file(app, "latin.txt", &latin);
    let l = find_tab(app, &latin).expect("a tab");
    let lt = text_of(&buffer(&l)); // valid UTF-8: a Rust String
    assert!(lt.starts_with("caf") && lt.len() > 3);
    let n = notice(app).unwrap_or_default();
    assert!(n.contains("latin.txt read as "));
    assert!(n.ends_with(": saving writes UTF-8"));
    // No notebook: nothing
    let nb = notebook(app);
    app.notebook.clear();
    app.set_last_focused(None);
    let c = file_in("c.txt", Some("c"));
    open_file(app, "c.txt", &c);
    assert!(find_tab(app, &c).is_none());
    app.notebook.set(Some(nb.upcast_ref()));
    // Just the limit: opened
    let mut full = String::new();
    while full.len() < 2 * 1024 * 1024 {
        full.push_str("xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\n");
    }
    assert_eq!(full.len(), 2 * 1024 * 1024);
    let limit = file_in("limit.txt", Some(&full));
    open_file(app, "limit.txt", &limit);
    assert!(find_tab(app, &limit).is_some());
    world_free();
}

fn on_hook(_app: App, name: Option<&[u8]>, full: &[u8], dedicated: bool) -> bool {
    let name = String::from_utf8_lossy(name.unwrap_or_default());
    let base = base_of(&String::from_utf8_lossy(full));
    HOOKED.with(|h| h.borrow_mut().push_str(&format!("[hook {name} {base} {}]", dedicated as i32)));
    HOOK_TAKES.get()
}

fn hooked_now() -> String {
    HOOKED.with(|h| h.borrow().clone())
}

fn hook_and_dedicated() {
    if no_display() {
        return;
    }
    let app = world_new();
    HOOKED.with(|h| h.borrow_mut().clear());
    let a = file_in("a.txt", Some("a\n"));
    let b = file_in("b.txt", Some("b\n"));
    // The hook takes the file: no tab; the focus kept where asked
    editor_set_open_hook(Some(on_hook));
    HOOK_TAKES.set(true);
    let keep = Entry::new();
    viewer_box(app).append(&keep);
    open_file(app, "a.txt", &a);
    assert!(app.editors.borrow().is_empty());
    assert!(open_dedicated(app, "b.txt", Some(&b), Some(&keep)).is_none());
    assert_eq!(hooked_now(), "[hook a.txt a.txt 0][hook b.txt b.txt 1]");
    assert!(focused(&keep));
    assert!(app.editors.borrow().is_empty());
    // Declined: opened; open: not asked again
    HOOK_TAKES.set(false);
    HOOKED.with(|h| h.borrow_mut().clear());
    open_file(app, "a.txt", &a);
    let ta = find_tab(app, &a).expect("a tab");
    open_file(app, "a.txt", &a);
    assert_eq!(hooked_now(), "[hook a.txt a.txt 0]");
    editor_set_open_hook(None);
    // Dedicated: opened in the panel, its notebook made and shown; the
    // focus in the tab, or kept
    events_clear();
    let tb = open_dedicated(app, "b.txt", Some(&b), None).expect("a tab");
    assert!(nb_of(&tb) != notebook(app));
    assert!(nb_of(&tb).is_ancestor(&slot(&app.editor_box)));
    assert!(visible(slot(&app.editor_box)));
    assert!(is_tab(app.last_focused(), &tb));
    assert!(open_dedicated(app, "b.txt", None, None).is_none());
    let gone = path_in("gone.txt");
    assert!(open_dedicated(app, "gone.txt", Some(&gone), None).is_none());
    // Again from the preview: moved to the panel, the focus kept
    keep.grab_focus();
    app.set_last_focused(Some(&ta));
    assert!(is_tab(open_dedicated(app, "a.txt", Some(&a), Some(&keep)), &ta));
    assert!(nb_of(&ta) == nb_of(&tb));
    assert!(focused(&keep));
    // Docked back: every tab in the preview; then to the panel again
    app.editor_dedicated.set(true);
    events_clear();
    editor_toggle_dedicated(app);
    assert!(nb_of(&ta) == notebook(app));
    assert!(nb_of(&tb) == notebook(app));
    assert!(events_now().starts_with("[layout]"));
    assert!(events_now().contains("[rebuilt]"));
    editor_set_dedicated(app, 1);
    assert!(nb_of(&ta) != notebook(app));
    assert!(nb_of(&tb) == nb_of(&ta));
    // the tab in front kept in front (each move makes the moved one current)
    set_page(&nb_of(&ta), page_of(&nb_of(&ta), &ta));
    view(&ta).grab_focus();
    app.set_last_focused(Some(&ta));
    editor_set_dedicated(app, 0);
    assert!(nb_of(&ta) == notebook(app));
    assert_eq!(cur_page(&notebook(app)), page_of(&notebook(app), &ta));
    assert!(is_tab(app.last_focused(), &ta));
    let nb = notebook(app);
    app.notebook.clear();
    editor_set_dedicated(app, 1); // no preview notebook: nothing
    app.notebook.set(Some(nb.upcast_ref()));
    assert!(nb_of(&ta) == notebook(app));
    world_free();
}

fn buffers() {
    if no_display() {
        return;
    }
    let app = world_new();
    // Untitled: the first free number, an extension; no notebook: none
    let u1 = untitled(app, Some(&notebook(app)), EDITOR_MODE_EMACS).expect("a tab");
    assert_eq!(text(&u1.name).as_deref(), Some("Untitled-1"));
    assert!(!u1.path.is_set());
    assert_eq!(u1.mode.get(), EDITOR_MODE_EMACS);
    assert_eq!(u1.line_ending.get().map(|c| c.to_str().unwrap()), Some("Unix (LF)"));
    assert_eq!(u1.final_break.get().map(|c| c.to_str().unwrap()), Some("\n"));
    assert!(!u1.is_buffer.get());
    let u2 = open_untitled(app, Some(&notebook(app)), EDITOR_MODE_NOTEPAD, Some(b".md")).expect("a tab");
    assert_eq!(text(&u2.name).as_deref(), Some("Untitled-1.md"));
    let u3 = untitled(app, Some(&notebook(app)), EDITOR_MODE_NOTEPAD).expect("a tab");
    assert_eq!(text(&u3.name).as_deref(), Some("Untitled-2"));
    assert!(untitled(app, None, EDITOR_MODE_NOTEPAD).is_none());
    assert_eq!(page_of(&notebook(app), &u3), 3);
    assert!(is_tab(app.last_focused(), &u3));
    // In a notebook of its own; the dedicated panel hidden: shown
    let own = Notebook::new();
    viewer_box(app).append(&own);
    app.editor_dedicated.set(true);
    events_clear();
    let u4 = untitled(app, Some(&own), EDITOR_MODE_NOTEPAD).expect("a tab");
    assert!(is_tab(app.last_focused(), &u4));
    assert!(visible(slot(&app.editor_box)));
    assert!(events_now().contains("[rebuilt]"));
    app.editor_dedicated.set(false);
    slot(&app.editor_box).set_visible(false);
    app.set_last_focused(Some(&u3));
    // A named buffer: once; its mode
    let s = open_buffer(app, b"*scratch*", EDITOR_MODE_EMACS).expect("a tab");
    assert!(s.is_buffer.get());
    assert!(!s.path.is_set());
    assert_eq!(s.mode.get(), EDITOR_MODE_EMACS);
    set_page(&notebook(app), 0);
    assert!(is_tab(open_buffer(app, b"*scratch*", EDITOR_MODE_VIM), &s));
    assert_eq!(cur_page(&notebook(app)), page_of(&notebook(app), &s));
    let nb = notebook(app);
    app.notebook.clear();
    app.set_last_focused(None);
    assert!(open_buffer(app, b"*other*", EDITOR_MODE_EMACS).is_none());
    app.notebook.set(Some(nb.upcast_ref()));
    // A note: saved as it changes
    let cfg_dir = lookin::core::app_paths::app_notes_path().to_string_lossy().into_owned();
    let cfg = format!("{cfg_dir}/test_editor-notes.txt");
    let _ = std::fs::create_dir_all(&cfg_dir);
    set_contents(&cfg, "note\n");
    open_file(app, "notes.txt", &cfg);
    let n = find_tab(app, &cfg).expect("a tab");
    assert!(n.is_buffer.get());
    set_text(&buffer(&n), "changed");
    assert!(!modified(&buffer(&n))); // written at once
    assert_eq!(read(&cfg), "changed\n");
    // save_all_buffers: the buffers with a file written
    n.is_buffer.set(false); // (not at once)
    set_text(&buffer(&n), "later");
    n.is_buffer.set(true);
    editor_save_all_buffers(app);
    assert!(!modified(&buffer(&n)));
    assert_eq!(read(&cfg), "later\n");
    // One that cannot be written (a folder in its place): still modified,
    // the reason told, asked before it closes
    std::fs::remove_file(&cfg).unwrap();
    std::fs::create_dir(&cfg).unwrap();
    set_text(&buffer(&n), "unwritten");
    assert!(modified(&buffer(&n)));
    assert!(notice(app).unwrap_or_default().starts_with("Cannot save notes.txt: "));
    editor_save_all_buffers(app);
    assert!(modified(&buffer(&n)));
    ANSWER.set(0);
    let answers = add_answer_timeout();
    assert!(!editor_confirm_discard(app, &n));
    answers.remove();
    // Written again once it can be
    std::fs::remove_dir(&cfg).unwrap();
    assert!(editor_confirm_discard(app, &n));
    assert!(!modified(&buffer(&n)));
    assert_eq!(read(&cfg), "unwritten\n");
    // Another file of the configuration folder is no note
    let other = glib::user_config_dir().join("test_editor.ini").to_string_lossy().into_owned();
    set_contents(&other, "a\n");
    open_file(app, "test_editor.ini", &other);
    let o = find_tab(app, &other).expect("a tab");
    assert!(!o.is_buffer.get());
    set_text(&buffer(&o), "b");
    assert!(modified(&buffer(&o)));
    assert_eq!(read(&other), "a\n");
    buffer(&o).set_modified(false);
    editor_close_tab(app, &o);
    let _ = std::fs::remove_file(&other);
    // A new tab while dedicated and the panel hidden: the panel shown, the
    // workspace dedicated too
    app.editor_dedicated.set(true);
    app.workspaces[0].editor_dedicated.set(false);
    slot(&app.editor_box).set_visible(false);
    assert!(open_buffer(app, b"*new*", EDITOR_MODE_EMACS).is_some());
    assert!(visible(slot(&app.editor_box)));
    assert!(app.workspaces[0].editor_dedicated.get());
    app.editor_dedicated.set(false);
    slot(&app.editor_box).set_visible(false);
    // the handler without a tab
    let _ = std::fs::remove_file(&cfg);
    world_free();
}

fn open_at() {
    if no_display() {
        return;
    }
    let app = world_new();
    let a = file_in("a.txt", Some("first\nsecond é line\nlast\n"));
    // Not open: opened, the cursor placed and focused
    let t = open_at_path(app, &a, 1, 3).expect("a tab");
    let (line, index) = cursor(&t);
    assert_eq!(line, 1);
    assert_eq!(index, 3);
    assert!(is_tab(app.last_focused(), &t));
    // Clamped: the last line, the line's end; negative: the start
    assert!(is_tab(open_at_path(app, &a, 9, 99), &t));
    assert_eq!(cursor(&t), (2, 4));
    open_at_path(app, &a, 1, 99);
    assert_eq!(cursor(&t), (1, 14));
    open_at_path(app, &a, -3, -2);
    assert_eq!(cursor(&t), (0, 0));
    // Inside "é" (bytes 7 and 8): its start
    open_at_path(app, &a, 1, 8);
    assert_eq!(cursor(&t), (1, 7));
    // Already open elsewhere: switched to
    set_page(&notebook(app), 0);
    app.set_last_focused(None);
    assert!(is_tab(open_at_path(app, &a, 0, 2), &t));
    assert_eq!(cur_page(&notebook(app)), 1);
    assert!(is_tab(app.last_focused(), &t));
    // Missing, a folder: nothing
    let gone = path_in("gone.txt");
    set_text(&app.buffer.get().unwrap(), "");
    assert!(open_at_path(app, &gone, 0, 0).is_none());
    assert!(open_at_path(app, &dir().to_string_lossy(), 0, 0).is_none());
    assert_text(&app.buffer.get().unwrap(), ""); // not tried: nothing said
                                                 // A media file: previewed only
    let png = path_in("pic.png");
    write_bytes(&png, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
    assert!(open_at_path(app, &png, 0, 0).is_none());
    // center_cursor: scrolls a long text to the cursor
    let mut lines = String::new();
    for i in 0..400 {
        lines.push_str(&format!("line {i}\n"));
    }
    let longf = file_in("long.txt", Some(&lines));
    let lt = open_at_path(app, &longf, 300, 0).expect("a tab");
    let v = view(&lt).vadjustment().unwrap();
    assert!(crate::support::wait_for(Duration::from_secs(2), || v.value() > 0.0));
    world_free();
}

fn views() {
    if no_display() {
        return;
    }
    let app = world_new();
    let a = file_in("a.txt", Some("abc\n"));
    open_file(app, "a.txt", &a);
    let t = find_tab(app, &a).expect("a tab");
    // Line numbers toggled
    let numbers = numbered(&t);
    editor_toggle_line_numbers(app, Some(&t));
    assert_eq!(numbered(&t), !numbers);
    app.set_last_focused(Some(&t));
    editor_toggle_line_numbers(app, None); // the current tab
    assert_eq!(numbered(&t), numbers);
    // Split: the preview tab moved to the panel first, a second view of
    // the file in a notebook right of it, alike
    view(&t).set_wrap_mode(WrapMode::Word);
    editor_split_tab(app, Some(&t), EDITOR_MOVE_RIGHT);
    assert_eq!(app.editors.borrow().len(), 2);
    let v = last_tab(app);
    assert!(nb_of(&t) != notebook(app));
    assert!(buffer(&v) == buffer(&t));
    assert_eq!(text(&v.path).as_deref(), Some(a.as_str()));
    assert_eq!(text(&v.name).as_deref(), Some("a.txt"));
    assert!(nb_of(&v) != nb_of(&t));
    assert_eq!(view(&v).wrap_mode(), WrapMode::Word);
    assert_eq!(numbered(&v), numbered(&t));
    assert_eq!(placed(&nb_of(&v)), (Orientation::Horizontal, false));
    assert!(is_tab(app.last_focused(), &v));
    // find_tab: the view in use
    assert!(is_tab(find_tab(app, &a), &v));
    // Down, left, up
    editor_split_tab(app, Some(&t), EDITOR_MOVE_DOWN);
    let w = last_tab(app);
    assert_eq!(placed(&nb_of(&w)), (Orientation::Vertical, false));
    editor_split_tab(app, Some(&t), EDITOR_MOVE_LEFT);
    let x = last_tab(app);
    assert_eq!(placed(&nb_of(&x)), (Orientation::Horizontal, true));
    editor_split_tab(app, Some(&t), EDITOR_MOVE_UP);
    let y = last_tab(app);
    assert_eq!(placed(&nb_of(&y)), (Orientation::Vertical, true));
    // The others closed: t focused
    assert_eq!(editor_close_other_views(app, &t), 4);
    assert_eq!(app.editors.borrow().len(), 1);
    assert!(is_tab(app.last_focused(), &t));
    assert_eq!(editor_close_other_views(app, &t), 0);
    // add_view into a notebook
    let z = add_view(app, &t, &nb_of(&t)).expect("a tab");
    assert!(nb_of(&z) == nb_of(&t));
    assert!(buffer(&z) == buffer(&t));
    assert_eq!(editor_close_other_views(app, &z), 1);
    // No tab given: the current one
    app.set_last_focused(Some(&z)); // (t closed above)
    editor_split_tab(app, None, EDITOR_MOVE_RIGHT);
    assert_eq!(app.editors.borrow().len(), 2);
    assert_eq!(editor_close_other_views(app, &z), 1);
    app.set_last_focused(None);
    let editors = std::mem::take(&mut *app.editors.borrow_mut());
    editor_split_tab(app, None, EDITOR_MOVE_RIGHT);
    *app.editors.borrow_mut() = editors;
    assert_eq!(app.editors.borrow().len(), 1);
    editor_toggle_line_numbers(app, None);
    world_free();
}

fn current_and_switch() {
    if no_display() {
        return;
    }
    let app = world_new();
    assert!(editor_current_tab(app).is_none());
    let a = file_in("a.txt", Some("a\n"));
    let b = file_in("b.txt", Some("b\n"));
    open_file(app, "a.txt", &a);
    open_file(app, "b.txt", &b);
    let ta = find_tab(app, &a).expect("a tab");
    let tb = find_tab(app, &b).expect("a tab");
    // The last focused; a stale one forgotten: the focused view, else the
    // current page, else the first
    app.set_last_focused(Some(&ta));
    assert!(is_tab(editor_current_tab(app), &ta));
    app.set_last_focused(None); // no tab
    view(&tb).grab_focus();
    assert!(is_tab(editor_current_tab(app), &tb));
    assert!(is_tab(app.last_focused(), &tb));
    app.set_last_focused(None);
    let other = Entry::new();
    viewer_box(app).append(&other);
    other.grab_focus();
    set_page(&notebook(app), 2);
    app.set_last_focused(None);
    assert!(is_tab(editor_current_tab(app), &tb)); // the preview's page
    set_page(&notebook(app), 0);
    app.set_last_focused(None);
    other.grab_focus();
    let stale = tab_new(None, None);
    app.set_last_focused(Some(&stale));
    assert!(is_tab(editor_current_tab(app), &ta)); // the first
    assert!(app.last_focused().is_none()); // the stale one forgotten
                                           // The panel's current page first when shown
    open_dedicated(app, "b.txt", Some(&b), None);
    other.grab_focus();
    set_page(&notebook(app), 1);
    app.set_last_focused(None);
    assert!(is_tab(editor_current_tab(app), &tb));
    // switch-page: the workspace's page, the tab last focused, the status
    // refreshed once
    editor_set_dedicated(app, 0);
    set_page(&notebook(app), 0);
    spin(20);
    app.set_last_focused(None);
    events_clear();
    set_page(&notebook(app), page_of(&notebook(app), &tb));
    assert!(is_tab(app.last_focused(), &tb));
    assert_eq!(app.workspaces[0].notebook_page.get(), page_of(&notebook(app), &tb));
    set_page(&notebook(app), page_of(&notebook(app), &ta));
    spin_events();
    assert_eq!(events_now(), "[status]");
    events_clear();
    // Not while a workspace switches
    app.switching_ws.set(true);
    set_page(&notebook(app), 0);
    assert_eq!(app.workspaces[0].notebook_page.get(), page_of(&notebook(app), &ta));
    app.switching_ws.set(false);
    set_page(&notebook(app), page_of(&notebook(app), &ta));
    // Back to the preview showing a modified tab's file: not written, the
    // preview made stale; a note: written; paused: not stale
    shows(app, Some(&a), FILE_KIND_TEXT);
    set_text(&buffer(&ta), "edited");
    events_clear();
    set_page(&notebook(app), 0);
    assert!(modified(&buffer(&ta)));
    assert_ne!(read(&a), "edited\n");
    assert!(events_now().contains("[stale]"));
    set_page(&notebook(app), page_of(&notebook(app), &ta));
    ta.is_buffer.set(true);
    set_page(&notebook(app), 0);
    assert!(!modified(&buffer(&ta)));
    assert_eq!(read(&a), "edited\n");
    ta.is_buffer.set(false);
    set_page(&notebook(app), page_of(&notebook(app), &ta));
    ta.preview_paused.set(true);
    app.file_dirty.set(true);
    events_clear();
    set_page(&notebook(app), 0);
    assert!(!app.file_dirty.get());
    assert!(!events_now().contains("[stale]"));
    ta.preview_paused.set(false);
    world_free();
}

fn close() {
    if no_display() {
        return;
    }
    let app = world_new();
    add_answer_timeout();
    let a = file_in("a.txt", Some("a\n"));
    let b = file_in("b.txt", Some("b\n"));
    let c = file_in("c.txt", Some("c\n"));
    open_file(app, "a.txt", &a);
    open_file(app, "b.txt", &b);
    open_file(app, "c.txt", &c);
    let ta = find_tab(app, &a).expect("a tab");
    let tb = find_tab(app, &b).expect("a tab");
    // Unmodified: closed without a question
    editor_close_tab(app, &tb);
    assert!(find_tab(app, &b).is_none());
    assert_eq!(notebook(app).n_pages(), 3);
    // Modified: asked; Cancel keeps it, OK closes
    set_text(&buffer(&ta), "changed");
    assert!(modified(&buffer(&ta)));
    ANSWER.set(0);
    QUIET_STATUS.set(true); // (the status refreshed as the question goes)
    events_clear();
    editor_close_tab(app, &ta);
    events_are("[asked a.txt has unsaved changes. Close anyway?]");
    assert!(is_tab(find_tab(app, &a), &ta));
    assert!(!editor_confirm_discard(app, &ta));
    events_are("[asked a.txt has unsaved changes. Close anyway?]");
    assert!(!confirm_discard_tabs(app, &app.editors.borrow().clone()));
    events_are("[asked a.txt has unsaved changes. Close anyway?]");
    ANSWER.set(1);
    assert!(confirm_discard_tabs(app, &app.editors.borrow().clone()));
    events_are("[asked a.txt has unsaved changes. Close anyway?]");
    // a second view keeps the changes: no question
    let v = add_view(app, &ta, &notebook(app)).expect("a tab");
    assert!(editor_confirm_discard(app, &ta));
    let both = [ta.clone(), v.clone()];
    ANSWER.set(0);
    events_clear();
    assert!(confirm_discard_tabs(app, &both)); // the twin keeps them
    events_are("");
    editor_close_tab(app, &v);
    assert!(!events_now().contains("[asked")); // not asked
    events_clear();
    ANSWER.set(1);
    editor_close_tab(app, &ta);
    assert!(find_tab(app, &a).is_none());
    events_clear();
    // A buffer with a file: written when it closes
    let tc = find_tab(app, &c).expect("a tab");
    tc.is_buffer.set(true);
    set_text(&buffer(&tc), "kept"); // (written at once too)
    editor_close_page(app, page_of(&notebook(app), &tc));
    assert!(find_tab(app, &c).is_none());
    assert_eq!(read(&c), "kept\n");
    // The current tab; the preview's file closed: the preview stale
    open_file(app, "b.txt", &b);
    shows(app, Some(&b), FILE_KIND_TEXT);
    app.file_dirty.set(true);
    events_clear();
    editor_close_current(app);
    assert!(app.editors.borrow().is_empty());
    assert!(!app.file_dirty.get());
    assert!(events_now().contains("[stale]"));
    assert_eq!(app.workspaces[0].notebook_page.get(), 0);
    editor_close_current(app);
    editor_close_page(app, 0); // the preview: no tab
    editor_close_page(app, -1);
    // The panel left empty: hidden
    open_dedicated(app, "b.txt", Some(&b), None);
    assert!(visible(slot(&app.editor_box)));
    app.file_dirty.set(true); // (the preview shows b.txt: made stale)
    events_clear();
    editor_close_tab(app, &find_tab(app, &b).expect("a tab"));
    assert!(!app.file_dirty.get());
    assert!(events_now().contains("[stale]"));
    assert!(!visible(slot(&app.editor_box)));
    assert!(slot(&app.editor_box).first_child().is_none());
    ANSWER.set(-1);
    QUIET_STATUS.set(false);
    world_free();
}

fn workspace() {
    if no_display() {
        return;
    }
    let app = world_new();
    let a = file_in("a.txt", Some("a\n"));
    let b = file_in("b.txt", Some("b\n"));
    open_file(app, "a.txt", &a);
    open_dedicated(app, "b.txt", Some(&b), None);
    let ta = find_tab(app, &a).expect("a tab");
    let tb = find_tab(app, &b).expect("a tab");
    let panel_nb = nb_of(&tb);
    // Detached: the preview keeps its own page, the panel's content taken
    let editors = list_tabs(&app.editors);
    let panel = detach_tabs(app).expect("the panel");
    assert!(app.editors.borrow().is_empty());
    assert!(!app.editor_notebook.is_set());
    assert_eq!(notebook(app).n_pages(), 1);
    assert!(slot(&app.editor_box).first_child().is_none());
    assert!(panel_nb.is_ancestor(&panel) || panel == panel_nb);
    // Attached back
    attach_tabs(app, editors.clone(), Some(panel.clone()));
    assert!(same_tabs(&list_tabs(&app.editors), &editors));
    assert_eq!(page_of(&notebook(app), &ta), 1);
    assert!(slot(&app.editor_box).first_child() == Some(panel));
    assert!(slot(&app.editor_notebook) == panel_nb);
    // Freed: the window's pages gone, the last focused forgotten
    app.set_last_focused(Some(&ta));
    let editors = app.editors.borrow().clone();
    editor_free_tabs(app, editors, 1);
    app.editors.borrow_mut().clear();
    app.workspaces[0].editors.borrow_mut().clear();
    assert!(app.last_focused().is_none());
    assert_eq!(notebook(app).n_pages(), 1);
    assert!(slot(&app.editor_box).first_child().is_none());
    world_free();
}

fn save() {
    if no_display() {
        return;
    }
    let app = world_new();
    add_answer_timeout();
    let a = file_in("a.md", Some("old\r\nline\r\n"));
    let tex = file_in("doc.tex", Some("x\n"));
    let c = file_in("code.c", Some("int x;\n"));
    assert_eq!(editor_save_current(app), 0); // no tab
    open_file(app, "a.md", &a);
    spin(30); // (the status refreshed after the switch)
    let t = find_tab(app, &a).expect("a tab");
    set_text(&buffer(&t), "new\nlines");
    shows(app, None, FILE_KIND_TEXT); // (the preview elsewhere)
    events_clear();
    // Written with the file's final break; the preview of
    // a renderable file updated
    assert_ne!(editor_save_current(app), 0);
    assert_eq!(read(&a), "new\nlines\r\n"); // the lines as they are, the final break kept
    assert!(!modified(&buffer(&t)));
    events_are("[files][preview a.md a.md raw 0 zoom 1.0 from editor][stale][status]");
    // Shown already: stale only
    assert!(editor_save_current_force(app));
    events_are("[files][stale][status]");
    // Focused again, its file shown already: nothing; another file shown:
    // this one shown
    slot(&app.text_view).grab_focus();
    spin(30);
    events_clear();
    view(&t).grab_focus();
    events_are("[status]"); // (the status follows the focus)
    slot(&app.text_view).grab_focus();
    shows(app, Some(&tex), FILE_KIND_TEXT);
    view(&t).grab_focus();
    events_are("[preview a.md a.md raw 0 zoom 1.0 from editor][stale][status][status]");
    // Paused: no preview
    editor_set_preview_paused(app, &t, true);
    assert!(editor_preview_paused(app, Some(a.as_bytes())));
    assert_ne!(editor_save_current(app), 0);
    events_are("[files]");
    events_clear();
    editor_set_preview_paused(app, &t, false); // what was saved meanwhile shown
    events_are("[stale][status]");
    // Changed on disk: asked (Cancel: not written)
    set_contents(&a, "other\n");
    std::thread::sleep(std::time::Duration::from_millis(20));
    set_contents(&a, "other text\n");
    set_text(&buffer(&t), "mine");
    ANSWER.set(0);
    events_clear();
    assert_eq!(editor_save_current(app), 0);
    // (the watch may ask again as it sees the change)
    assert!(events_now().starts_with("[asked File Changed on Disk]"));
    events_clear();
    assert_eq!(read(&a), "other text\n");
    assert!(editor_save_current_force(app)); // force: written
    assert_eq!(read(&a), "mine\r\n");
    // A LaTeX document: its PDF built, not previewed
    events_clear();
    assert!(!latex_build_exists(app));
    open_file(app, "doc.tex", &tex);
    assert!(latex_build_exists(app)); // its PDF looked for
    spin(30); // (the status refreshed after the switch)
    events_clear();
    assert_ne!(editor_save_current(app), 0);
    events_are("[files][latex saved doc.tex]");
    assert_ne!(editor_tab_updates_preview(&find_tab(app, &tex).expect("a tab")), 0);
    // Code: no preview update
    open_file(app, "code.c", &c);
    spin(30); // (the status refreshed after the switch)
    let tc = find_tab(app, &c).expect("a tab");
    assert_eq!(editor_tab_updates_preview(&tc), 0);
    assert_ne!(editor_tab_updates_preview(&t), 0);
    events_clear();
    assert_ne!(editor_save_current(app), 0);
    events_are("[files]"); // (not a .tex file: nothing compiled)
                           // Cannot write: a notice
    let gone = dir().join("no").join("where.c").to_string_lossy().into_owned();
    tc.path.set(Some(gone.as_bytes()));
    editor_watch_record(&tc);
    set_text(&buffer(&tc), "int y;");
    events_clear();
    assert!(editor_save_current_force(app));
    events_are("[status]"); // (the notice shown)
    assert!(modified(&buffer(&tc)));
    assert!(notice(app).unwrap_or_default().starts_with("Cannot save code.c: "));
    // Save All: one that cannot be written does not stop the others
    let all = file_in("all.txt", Some("x\n"));
    open_file(app, "all.txt", &all);
    let ta = find_tab(app, &all).expect("a tab");
    set_text(&buffer(&ta), "saved with all");
    editor_save_all(app);
    assert!(!modified(&buffer(&ta)));
    assert_eq!(read(&all), "saved with all\n");
    assert!(modified(&buffer(&tc)));
    assert!(notice(app).unwrap_or_default().starts_with("Cannot save code.c: "));
    editor_close_tab(app, &ta);
    events_clear();
    // No path: nothing
    let u = untitled(app, Some(&notebook(app)), EDITOR_MODE_NOTEPAD).expect("a tab");
    spin(30);
    app.set_last_focused(Some(&u));
    assert_eq!(editor_save_current(app), 0);
    assert_eq!(editor_tab_updates_preview(&u), 0);
    u.is_buffer.set(true);
    u.path.set(Some(a.as_bytes()));
    let uname = u.name.take();
    u.name.set(Some(b"buffer.md"));
    assert_eq!(editor_tab_updates_preview(&u), 0); // a buffer
    u.name.set(uname.as_deref());
    u.path.clear();
    u.is_buffer.set(false);
    // Paused for every tab; for one file's views
    editor_set_all_preview_paused(app, 1);
    assert!(tc.preview_paused.get() && t.preview_paused.get() && u.preview_paused.get());
    editor_set_all_preview_paused(app, 0);
    assert!(!(tc.preview_paused.get() || t.preview_paused.get()));
    let tv2 = add_view(app, &t, &notebook(app)).expect("a tab");
    editor_set_preview_paused(app, &tv2, true);
    assert!(t.preview_paused.get());
    assert!(!tc.preview_paused.get());
    assert!(!editor_preview_paused(app, Some(c.as_bytes())));
    assert!(!editor_preview_paused(app, None));
    editor_set_preview_paused(app, &u, false); // no path
    assert!(t.preview_paused.get());
    // tab_write to another path: written, the watch not moved
    let copy = path_in("copy.md");
    assert!(tab_write(&t, copy.as_bytes()).is_ok());
    assert_eq!(read(&copy), "mine\r\n");
    assert!(tab_write(&t, dir().to_string_lossy().as_bytes()).is_err()); // a folder
    ANSWER.set(-1);
    world_free();
}

fn modes_and_language() {
    if no_display() {
        return;
    }
    let app = world_new();
    let a = file_in("a.c", Some("int x;\n"));
    open_file(app, "a.c", &a);
    let t = find_tab(app, &a).expect("a tab");
    editor_set_tab_mode(app, &t, EDITOR_MODE_EMACS);
    assert_eq!(t.mode.get(), EDITOR_MODE_EMACS);
    editor_set_tab_mode(app, &t, EDITOR_MODE_VIM);
    assert_eq!(t.mode.get(), EDITOR_MODE_VIM);
    #[cfg(have_gsv)]
    {
        use crate::support::gui::prop;
        let b = buffer(&t);
        let language = || prop::<Option<glib::Object>>(&b, "language").map(|l| prop::<String>(&l, "id"));
        assert_eq!(language().as_deref(), Some("c"));
        apply_language(&b, Some(b"notes.unknownext"));
        assert_eq!(language(), None);
        assert!(!prop::<bool>(&b, "highlight-syntax"));
        apply_language(&b, Some(b"x.py"));
        assert!(prop::<bool>(&b, "highlight-syntax"));
        assert!(language().unwrap().starts_with("python"));
    }
    world_free();
}
