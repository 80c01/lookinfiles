//! code_goto, with the real code_intel and a fake language server
//! (support::fake_lsp), the real editor_open_at() (the files opened as tabs
//! made by hand by the editor's open hook, the tab focused and its cursor
//! recorded) and the real References tab (the implementations list): a
//! file without code navigation, no word under the cursor, no server; one
//! implementation is jumped to and named (path relative to the project,
//! the server named) in the destination tab; several are listed, the word
//! itself left out; a type definition among several goes to the first; a
//! failed answer is said; a stale answer is ignored.

use crate::support::app::{app_new, keep, new_notebook};
use crate::support::display::no_display;
use crate::support::editor::{buffer_tab, cursor, cursor_at_line, list_push, list_set, text_tab};
use crate::support::gui::{all_of, find};
use crate::support::{fake_lsp, iterate, set_contents, setenv, text, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{Label, ListView};
use lookin::code::code_goto::code_goto_implementation;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::core::app_types::{App, Tab};
use lookin::editor::editor::editor_set_open_hook;
use std::cell::{Cell, RefCell};
use std::ffi::CStr;
use std::path::PathBuf;

pub const SUITE: Suite = Suite {
    name: "code_goto",
    display: true,
    cases: &[
        ("refusals", refusals),
        ("one", one),
        ("several", several),
        ("failure_and_stale", failure_and_stale),
    ],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    static THE_APP: Cell<Option<App>> = const { Cell::new(None) };
    static PROJECT: RefCell<String> = const { RefCell::new(String::new()) };
}

fn project() -> String {
    PROJECT.with_borrow(String::clone)
}

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(Some("clangd"), Some("c"));
    let p = tmp_dir("goto-test-XXXXXX");
    std::fs::create_dir(p.join(".git")).unwrap();
    std::fs::create_dir(p.join("src")).unwrap();
    set_contents(p.join("src").join("shape.c"), "\n\n\n\n\n\n\n\n\nint shape_area(struct shape* s) { return 0; }\n");
    set_contents(p.join("a.c"), "\n\n\nstruct shape;\n");
    PROJECT.set(p.to_str().unwrap().to_string());
    editor_set_open_hook(Some(on_open));
}

fn fini() {
    fake_lsp::cleanup();
    let p = PathBuf::from(project());
    let _ = std::fs::remove_file(p.join("src").join("shape.c"));
    let _ = std::fs::remove_file(p.join("a.c"));
    let _ = std::fs::remove_dir(p.join("src"));
    let _ = std::fs::remove_dir(p.join(".git"));
    let _ = std::fs::remove_dir(&p);
}

fn log() -> String {
    LOG.with_borrow(String::clone)
}

fn log_clear() {
    LOG.with_borrow_mut(String::clear);
}

fn log_push(s: &str) {
    LOG.with_borrow_mut(|l| l.push_str(s));
}

/// path with the project shown as <p>
fn log_path(path: &str) {
    let p = project();
    match path.strip_prefix(p.as_str()) {
        Some(rest) => log_push(&format!("<p>{rest}")),
        None => log_push(path),
    }
}

/// The editor's open hook (the real editor_open_at() called by the real
/// code_nav_jump() for a file without a tab): a tab made by hand on it, its
/// text read from the file
fn on_open(app: App, _name: Option<&[u8]>, full: &[u8], _dedicated: bool) -> bool {
    let full = std::str::from_utf8(full).unwrap();
    list_push(&app.editors, &text_tab(app, full, &std::fs::read_to_string(full).expect("the file read")));
    true
}

/// The place jumped to: the tab editor_open_at() focused, its cursor
fn log_jump() {
    let Some(app) = THE_APP.get() else { return };
    let Some(t) = app.last_focused() else { return };
    let (line, index) = cursor(&t);
    log_push("jump ");
    log_path(&text(&t.path).unwrap());
    log_push(&format!(":{line}:{index};"));
    app.set_last_focused(None);
}

fn on_message(tab: &Tab, message: &CStr) {
    log_jump();
    log_push(&format!("message {}: {};", text(&tab.name).unwrap(), message.to_str().unwrap()));
}

struct World {
    app: App,
    tab: Tab,
}

fn world_new(name: &str, text: &str, line: i32, offset: i32) -> World {
    let app = app_new();
    THE_APP.set(Some(app));
    let path = PathBuf::from(project()).join(name);
    let tab = buffer_tab(None, path.to_str().unwrap(), text);
    cursor_at_line(&tab, line, offset);
    log_clear();
    list_set(&app.editors, std::slice::from_ref(&tab));
    fake_lsp::reset();
    fake_lsp::caps("{\"positionEncoding\":\"utf-8\",\"implementationProvider\":true,\"typeDefinitionProvider\":true}");
    World { app, tab }
}

fn world_free(w: World) {
    code_intel_shutdown(w.app);
    while iterate(false) {}
    w.app.editors.borrow_mut().clear();
    THE_APP.set(None);
}

/// The answer to the nth request of method: JSON (None: the server
/// failed); then wait for what the answer did (wait)
fn answer(method: &str, nth: u32, json: Option<&str>, wait: bool) {
    let text = json.map(|j| j.replace("@P", &project()));
    fake_lsp::reply(fake_lsp::wait_id(method, nth), text.as_deref());
    if wait {
        fake_lsp::spin_until(|| !log().is_empty());
    }
}

const IMPL: &str = "textDocument/implementation";
const TYPE: &str = "textDocument/typeDefinition";

/// A location of path at (line, col)
fn loc(path: &str, line: i32, col: i32) -> String {
    format!(
        "{{\"uri\":\"file://{path}\",\"range\":{{\"start\":{{\"line\":{line},\"character\":{col}}},\
         \"end\":{{\"line\":{line},\"character\":{col}}}}}}}"
    )
}

const C_TEXT: &str = "int area(struct shape* s) {\n    return shape_area(s);\n}\n\n";

fn goto(w: &World, type_def: bool) -> bool {
    code_goto_implementation(w.app, &w.tab, type_def, Some(on_message))
}

fn refusals() {
    if no_display() {
        return;
    }
    let w = world_new("notes.txt", "shape_area\n", 0, 2);
    assert!(!goto(&w, false));
    assert_eq!(log(), "message notes.txt: No code navigation for this file type;");
    world_free(w);

    let w = world_new("main.c", C_TEXT, 3, 0);
    assert!(goto(&w, false));
    assert_eq!(log(), "message main.c: No identifier under the cursor;");
    world_free(w);

    let w = world_new("main.c", C_TEXT, 1, 12);
    fake_lsp::caps("{\"implementationProvider\":true}");
    fake_lsp::ready(w.app, &w.tab);
    assert!(goto(&w, true));
    assert_eq!(log(), "message main.c: No language server gives type definitions for this file;");
    world_free(w);
}

fn one() {
    if no_display() {
        return;
    }
    let w = world_new("main.c", C_TEXT, 1, 12);
    assert!(goto(&w, false));
    assert_eq!(log(), "");
    // The start of the word, in the server's columns
    let (_, params) = fake_lsp::wait(IMPL, 0);
    assert!(params.contains("\"line\":1,\"character\":11"));
    answer(IMPL, 0, Some(&format!("[{}]", loc("@P/src/shape.c", 9, 4))), true);
    assert_eq!(log(), "jump <p>/src/shape.c:9:4;message shape.c: Implementation of shape_area: src/shape.c:10 (clangd);");
    // The jump fails (no such file)
    log_clear();
    goto(&w, true);
    log_clear();
    answer(TYPE, 0, Some(&loc("/nonexistent/shape.h", 2, 0)), true);
    assert_eq!(log(), "message main.c: /nonexistent/shape.h:3 cannot be opened in an editor tab;");
    world_free(w);
}

fn several() {
    if no_display() {
        return;
    }
    let w = world_new("main.c", C_TEXT, 1, 12);
    goto(&w, false);
    log_clear();
    // The word itself (line 1, bytes 11 to 21) is not a destination
    // Listed in the References tab (the real one, code_refs): a header and
    // a row per file
    keep(new_notebook(w.app));
    answer(
        IMPL,
        0,
        Some(&format!("[{},{},{}]", loc("@P/main.c", 1, 21), loc("@P/a.c", 3, 0), loc("@P/b.c", 5, 2))),
        true,
    );
    assert_eq!(log(), "message main.c: 2 implementations of shape_area (References tab);");
    let page = w.app.refs_page.get().expect("the References page");
    let labels: Vec<Label> = all_of(&page);
    let shown: Vec<_> = labels.iter().filter(|l| l.get_visible()).map(Label::text).collect();
    assert_eq!(shown, ["Implementations of shape_area: 2 in 2 files (clangd; Enter opens)"]);
    assert_eq!(find::<ListView>(&page).and_then(|l| l.model()).unwrap().n_items(), 4);
    w.app.notebook.clear();
    // Only the word: nothing found
    log_clear();
    goto(&w, false);
    log_clear();
    answer(IMPL, 1, Some(&format!("[{}]", loc("@P/main.c", 1, 11))), true);
    assert_eq!(log(), "message main.c: No implementation of shape_area found;");
    // A type definition among several: the first
    log_clear();
    goto(&w, true);
    log_clear();
    answer(TYPE, 0, Some(&format!("[{},{}]", loc("@P/a.c", 3, 0), loc("@P/b.c", 5, 2))), true);
    assert_eq!(log(), "jump <p>/a.c:3:0;message a.c: Type of shape_area: a.c:4 (clangd);");
    world_free(w);
}

fn failure_and_stale() {
    if no_display() {
        return;
    }
    let w = world_new("main.c", C_TEXT, 1, 12);
    goto(&w, false);
    log_clear();
    answer(IMPL, 0, None, true);
    assert_eq!(log(), "message main.c: The language server did not answer;");
    // Two requests: the first one's answer comes too late
    goto(&w, false);
    goto(&w, true);
    log_clear();
    answer(IMPL, 1, Some(&format!("[{}]", loc("@P/a.c", 3, 0))), false);
    answer(TYPE, 0, Some("[]"), true);
    assert_eq!(log(), "message main.c: No type definition found for shape_area;");
    world_free(w);
}
