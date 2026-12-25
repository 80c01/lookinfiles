//! code_rename, with the real code_intel and a fake language server
//! (support::fake_lsp), the edits applied to real files: a file without
//! code navigation, no server, no symbol at the cursor; the dialog offers
//! the word (selected), or the server's placeholder or one-line range; the
//! new name is trimmed and sent, the edits applied and summed up in a
//! message, the notice and the events; an unchanged or empty name sends
//! nothing; a server without edits is said.

use crate::support::app::{app_new, keep, notice, notice_clear, spin};
use crate::support::display::no_display;
use crate::support::editor::{buffer_tab, cursor_at_line, list_set};
use crate::support::gui::{emit, find};
use crate::support::{fake_lsp, set_contents, setenv, text, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{Entry, Label, Window};
use lookin::code::code_intel::code_intel_shutdown;
use lookin::code::code_rename::code_rename_start;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::{App, Tab};
use lookin::widgets::dialog::{dismiss_top, window_overlay_new, AppDialog};
use std::cell::RefCell;
use std::ffi::CStr;
use std::path::PathBuf;

pub const SUITE: Suite = Suite {
    name: "code_rename",
    display: true,
    cases: &[("refusals", refusals), ("rename", rename), ("prepare", prepare), ("no_edits", no_edits)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    static PROJECT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static EDIT_DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(Some("clangd"), Some("c"));
    PROJECT.set(tmp_dir("rename-test-XXXXXX"));
}

fn fini() {
    fake_lsp::cleanup();
    let _ = std::fs::remove_dir(PROJECT.with_borrow(PathBuf::clone));
}

const CAPS_RENAME: &str = "{\"positionEncoding\":\"utf-8\",\"renameProvider\":true}";
const CAPS_PREPARE: &str = "{\"positionEncoding\":\"utf-8\",\"renameProvider\":{\"prepareProvider\":true}}";
const RENAME: &str = "textDocument/rename";
const PREPARE: &str = "textDocument/prepareRename";

fn log() -> String {
    LOG.with_borrow(String::clone)
}

fn log_clear() {
    LOG.with_borrow_mut(String::clear);
}

fn on_message(tab: &Tab, message: &CStr) {
    LOG.with_borrow_mut(|l| {
        l.push_str(&format!("message {}: {};", text(&tab.name).unwrap(), message.to_str().unwrap()))
    });
}

fn on_files(_app: App) {
    LOG.with_borrow_mut(|l| l.push_str("files changed;"));
}

struct World {
    app: App,
    tab: Tab,
    win: Window,
}

/// A tab on name in the project, its server ready with caps (None: none
/// started)
fn world_new(name: &str, content: &str, line: i32, offset: i32, caps: Option<&str>) -> World {
    let app = app_new();
    let path = PROJECT.with_borrow(|p| p.join(name));
    app_events_subscribe(app, AppEvent::FilesChanged, Some(on_files));
    let tab = buffer_tab(None, path.to_str().unwrap(), content);
    cursor_at_line(&tab, line, offset);
    list_set(&app.editors, std::slice::from_ref(&tab));
    let win = keep(Window::new());
    win.set_default_size(800, 600);
    win.set_child(Some(&window_overlay_new(Some(Label::new(Some("editor")).upcast_ref()))));
    app.window.set(Some(&win));
    win.present();
    log_clear();
    fake_lsp::reset();
    if let Some(caps) = caps {
        fake_lsp::caps(caps);
        fake_lsp::ready(app, &tab);
    }
    World { app, tab, win }
}

fn world_free(w: World) {
    code_intel_shutdown(w.app);
    dismiss_top(&w.win);
    spin(20);
    w.win.destroy();
    spin(20);
    w.app.editors.borrow_mut().clear();
    notice_clear(w.app);
    app_events_free(w.app);
}

fn dialog_of(w: &World) -> Option<AppDialog> {
    find(w.win.child().unwrap())
}

#[track_caller]
fn entry_of(w: &World) -> Entry {
    find(dialog_of(w).expect("the dialog")).expect("an entry")
}

fn entry_text(w: &World) -> String {
    entry_of(w).text().into()
}

/// The new name typed, then Enter
fn submit(w: &World, name: &str) {
    let entry = entry_of(w);
    entry.set_text(name);
    emit(&entry, "activate");
    spin(20);
}

/// An edit of files in a new folder (JSON WorkspaceEdit): file i ("count
/// count\n") gets counts[i] edits renaming one "count" to "n"; the last is
/// missing when missing
fn edit_of(counts: &[u32], missing: bool) -> String {
    let dir = tmp_dir("code-rename-XXXXXX");
    let files = counts.len();
    let mut e = String::from("{\"changes\":{");
    for (i, &count) in counts.iter().enumerate() {
        let path = dir.join(format!("f{i}.c"));
        if !(missing && i == files - 1) {
            set_contents(&path, "count count\n");
        }
        e.push_str(&format!("{}\"file://{}\":[", if i > 0 { "," } else { "" }, path.to_str().unwrap()));
        for k in 0..count {
            e.push_str(&format!(
                "{}{{\"range\":{{\"start\":{{\"line\":0,\"character\":{}}},\"end\":{{\"line\":0,\
                 \"character\":{}}}}},\"newText\":\"n\"}}",
                if k > 0 { "," } else { "" },
                k * 6,
                k * 6 + 5
            ));
        }
        e.push(']');
    }
    e.push_str("}}");
    EDIT_DIR.set(Some(dir));
    e
}

/// The nth rename request, which must hold part, answered with edit
fn answer_rename(nth: u32, part: &str, edit: String) {
    let (id, params) = fake_lsp::wait(RENAME, nth);
    if !params.contains(part) {
        panic!("{part} not in {params}");
    }
    fake_lsp::reply(id, Some(&edit));
}

/// The nth prepareRename request answered with result, read by the client
fn answer_prepare(nth: u32, result: &str) {
    let (id, params) = fake_lsp::wait(PREPARE, nth);
    assert!(params.contains("\"position\":{\"line\":1,\"character\":15}"));
    fake_lsp::reply(id, Some(result));
    fake_lsp::barrier();
}

/// File i of the last edit_of()
fn edited(i: u32) -> Option<String> {
    let path = EDIT_DIR.with_borrow(|d| d.as_ref().unwrap().join(format!("f{i}.c")));
    let text = std::fs::read_to_string(&path).ok();
    let _ = std::fs::remove_file(&path);
    text
}

fn edit_dir_free() {
    if let Some(d) = EDIT_DIR.take() {
        let _ = std::fs::remove_dir(d);
    }
}

/// Until the edits written on disk are reported
fn wait_message() {
    fake_lsp::spin_until(|| log().contains("message"));
}

const C_TEXT: &str = "int count(void);\nint total = count();\n";

fn start(w: &World, with_message: bool) {
    code_rename_start(w.app, &w.tab, if with_message { Some(on_message) } else { None });
}

fn refusals() {
    if no_display() {
        return;
    }
    let w = world_new("notes.txt", C_TEXT, 0, 5, None);
    start(&w, true);
    assert_eq!(log(), "message notes.txt: No code navigation for this file type;");
    world_free(w);

    let w = world_new("main.c", C_TEXT, 0, 5, Some("{}"));
    start(&w, true);
    assert_eq!(log(), "message main.c: Rename requires a running language server;");
    world_free(w);

    let w = world_new("main.c", "int x;\n\n", 1, 0, Some(CAPS_RENAME));
    start(&w, true);
    assert_eq!(log(), "message main.c: No symbol at the cursor;");
    assert!(dialog_of(&w).is_none());
    world_free(w);
}

fn rename() {
    if no_display() {
        return;
    }
    let w = world_new("main.c", C_TEXT, 1, 15, Some(CAPS_RENAME));
    start(&w, true);
    spin(20);
    // No prepare: the word under the cursor, selected
    assert_eq!(entry_text(&w), "count");
    assert_eq!(entry_of(&w).selection_bounds(), Some((0, 5)));
    submit(&w, "  tally ");
    assert!(dialog_of(&w).is_none());
    assert_eq!(log(), "");
    answer_rename(0, "\"position\":{\"line\":1,\"character\":15},\"newName\":\"tally\"", edit_of(&[2, 1], false));
    assert_eq!(fake_lsp::count(PREPARE), 0); // the server does not prepare
    wait_message();
    assert_eq!(edited(0).as_deref(), Some("n n\n"));
    assert_eq!(edited(1).as_deref(), Some("n count\n"));
    edit_dir_free();
    let summary = "Renamed “count” to “tally” (3 edits in 2 files)";
    assert_eq!(log(), format!("message main.c: {summary};files changed;"));
    assert_eq!(notice(w.app).as_deref(), Some(summary));

    // Some failed
    log_clear();
    start(&w, false);
    spin(20);
    submit(&w, "t");
    answer_rename(1, "\"newName\":\"t\"", edit_of(&[1, 1], true));
    fake_lsp::spin_until(|| notice(w.app).unwrap_or_default().contains("“t”"));
    assert_eq!(edited(0).as_deref(), Some("n count\n"));
    assert_eq!(edited(1), None);
    edit_dir_free();
    assert_eq!(notice(w.app).as_deref(), Some("Renamed “count” to “t” (1 edit in 1 file; 1 failed)"));
    world_free(w);
}

fn prepare() {
    if no_display() {
        return;
    }
    let w = world_new("main.c", C_TEXT, 1, 15, Some(CAPS_PREPARE));
    start(&w, true);
    assert!(dialog_of(&w).is_none());
    // Not renamable here
    answer_prepare(0, "null");
    assert!(dialog_of(&w).is_none());
    assert_eq!(log(), "message main.c: Cannot rename the symbol at the cursor;");
    // The server's placeholder
    start(&w, true);
    answer_prepare(
        1,
        "{\"range\":{\"start\":{\"line\":1,\"character\":12},\"end\":{\"line\":1,\"character\":17}},\"placeholder\":\"Counter\"}",
    );
    spin(20);
    assert_eq!(entry_text(&w), "Counter");
    dismiss_top(&w.win);
    spin(20);
    // An empty placeholder: the range on one line
    start(&w, true);
    answer_prepare(
        2,
        "{\"range\":{\"start\":{\"line\":1,\"character\":4},\"end\":{\"line\":1,\"character\":9}},\"placeholder\":\"\"}",
    );
    spin(20);
    assert_eq!(entry_text(&w), "total");
    dismiss_top(&w.win);
    spin(20);
    // A range over two lines: the word stays
    start(&w, true);
    answer_prepare(3, "{\"start\":{\"line\":0,\"character\":2},\"end\":{\"line\":1,\"character\":9}}");
    spin(20);
    assert_eq!(entry_text(&w), "count");
    // The same name, or nothing: closed, no request
    log_clear();
    submit(&w, " count ");
    assert!(dialog_of(&w).is_none());
    start(&w, true);
    answer_prepare(4, "{\"defaultBehavior\":true}");
    spin(20);
    submit(&w, "   ");
    assert!(dialog_of(&w).is_none());
    assert_eq!(log(), "");
    fake_lsp::barrier();
    assert_eq!(fake_lsp::count(RENAME), 0);
    world_free(w);
}

fn no_edits() {
    if no_display() {
        return;
    }
    let w = world_new("main.c", C_TEXT, 0, 5, Some(CAPS_RENAME));
    start(&w, true);
    spin(20);
    submit(&w, "number");
    log_clear();
    answer_rename(0, "\"newName\":\"number\"", edit_of(&[], false));
    edit_dir_free();
    fake_lsp::spin_until(|| !log().is_empty());
    assert_eq!(log(), "message main.c: No rename edits returned by language server;");
    assert_eq!(notice(w.app), None);
    world_free(w);
}
