//! code_outline, with the real code_intel and a fake language server
//! (support::fake_lsp): without a server the built-in scanner answers,
//! sorted, on the UI thread; a Markdown file gets its headings without
//! asking the server; a server's symbols are the outline, named by the
//! server; a server with no symbols leaves it to the scanner, as does one
//! too slow (its late answer dropped); a cancelled request or a closed tab
//! gets no answer; data is destroyed once, also for a file without an
//! outline.

use crate::support::app::{app_new, spin};
use crate::support::display::no_display;
use crate::support::editor::{buffer_tab, list_push, list_set};
use crate::support::{fake_lsp, setenv, text, tmp_dir, Suite};
use gtk4::gio::prelude::*;
use gtk4::gio::Cancellable;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::code::code_outline::{code_outline_collect, code_outline_supported, CodeOutlineFunc};
use lookin::code::code_outline_tree::CodeOutlineEntry;
use lookin::core::app_types::{App, Tab};
use std::cell::{Cell, RefCell};
use std::ffi::CStr;
use std::path::PathBuf;

pub const SUITE: Suite = Suite {
    name: "code_outline",
    display: true,
    cases: &[
        ("scanner", scanner),
        ("markdown", markdown),
        ("server", server),
        ("server_empty", server_empty),
        ("server_slow", server_slow),
        ("cancelled", cancelled),
        ("unsupported", unsupported),
    ],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static SERVER_ON: Cell<bool> = const { Cell::new(false) };
    static PROJECT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static ANSWERS: RefCell<String> = const { RefCell::new(String::new()) };
    static DESTROYED: Cell<i32> = const { Cell::new(0) };
}

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(Some("clangd"), None);
    PROJECT.set(tmp_dir("outline-test-XXXXXX"));
}

fn fini() {
    fake_lsp::cleanup();
    let _ = std::fs::remove_dir(PROJECT.with_borrow(PathBuf::clone));
}

const SYMBOLS: &str = "textDocument/documentSymbol";

/// The data given to every request
const DATA: &CStr = c"data";

fn answers() -> String {
    ANSWERS.with_borrow(String::clone)
}

fn on_outline(entries: &[CodeOutlineEntry], source: &CStr, data: &Data) {
    assert_eq!(data.0, DATA);
    let mut s = format!("{}:", source.to_str().unwrap());
    for e in entries {
        s.push_str(&format!(" {}@{}", e.name, e.line));
        if e.level > 0 {
            s.push_str(&format!("/h{}", e.level));
        }
        if let Some(c) = &e.container {
            s.push_str(&format!("<{c}"));
        }
    }
    s.push(';');
    ANSWERS.with_borrow_mut(|a| a.push_str(&s));
}

/// The data a request holds: counted when it goes, with the request
struct Data(&'static CStr);

impl Drop for Data {
    fn drop(&mut self) {
        assert_eq!(self.0, DATA);
        DESTROYED.set(DESTROYED.get() + 1);
    }
}

/// The function of a request, holding DATA
fn func() -> CodeOutlineFunc {
    let data = Data(DATA);
    Box::new(move |entries, source| on_outline(entries, source, &data))
}

struct World {
    app: App,
    tab: Tab,
}

/// A tab on name in the project; the fake server serves C when SERVER_ON
fn world_new(name: &str, text: &str) -> World {
    fake_lsp::reset();
    fake_lsp::serve(if SERVER_ON.get() { Some("c") } else { None });
    fake_lsp::caps("{\"positionEncoding\":\"utf-8\",\"documentSymbolProvider\":true}");
    let app = app_new();
    let path = PROJECT.with_borrow(|p| p.join(name));
    let tab = buffer_tab(None, path.to_str().unwrap(), text);
    list_set(&app.editors, std::slice::from_ref(&tab));
    ANSWERS.with_borrow_mut(String::clear);
    DESTROYED.set(0);
    World { app, tab }
}

fn world_free(w: World) {
    code_intel_shutdown(w.app);
    w.app.editors.borrow_mut().clear();
}

fn collect(w: &World, cancellable: Option<&Cancellable>) {
    code_outline_collect(w.app, &w.tab, cancellable, func());
}

fn supported(tab: &Tab) -> bool {
    code_outline_supported(tab)
}

const C_TEXT: &str = "int b(void) {\n}\n#define MAX 3\nint a(void) {\n}\n";

fn scanner() {
    if no_display() {
        return;
    }
    SERVER_ON.set(false);
    let w = world_new("x.c", C_TEXT);
    assert!(supported(&w.tab));
    collect(&w, None);
    assert_eq!(answers(), ""); // in a worker: later
    spin(100);
    assert_eq!(answers(), "built-in scanner: b@0 MAX@2 a@3;");
    assert_eq!(DESTROYED.get(), 1);
    world_free(w);
}

fn markdown() {
    if no_display() {
        return;
    }
    SERVER_ON.set(true);
    let w = world_new("README.md", "# One\n\n```\n# not\n```\n## Two\n");
    assert!(supported(&w.tab));
    collect(&w, None);
    spin(100);
    assert_eq!(answers(), "Markdown headings: One@0/h1 Two@5/h2;");
    assert_eq!(fake_lsp::count(SYMBOLS), 0);
    assert_eq!(DESTROYED.get(), 1);
    world_free(w);
}

/// The server's symbols (JSON)
fn symbols(w: &World) -> String {
    const S: [(&str, Option<&str>, i32); 3] = [("run", Some("Tool"), 4), ("Tool", None, 1), ("main", None, 9)];
    let path = text(&w.tab.path).unwrap();
    let path = path.as_str();
    let mut out = String::from("[");
    for (i, (name, container, line)) in S.iter().enumerate() {
        out.push_str(&format!(
            "{}{{\"name\":\"{}\",\"kind\":12,{}\"location\":{{\"uri\":\"file://{}\",\
             \"range\":{{\"start\":{{\"line\":{},\"character\":0}},\"end\":{{\"line\":{},\
             \"character\":0}}}}}}}}",
            if i > 0 { "," } else { "" },
            name,
            container.map_or(String::new(), |c| format!("\"containerName\":\"{c}\",")),
            path,
            line,
            line
        ));
    }
    out.push(']');
    out
}

/// The reply to the nth symbols request
fn reply(nth: u32, json: &str) {
    fake_lsp::reply(fake_lsp::wait_id(SYMBOLS, nth), Some(json));
}

fn server() {
    if no_display() {
        return;
    }
    SERVER_ON.set(true);
    let w = world_new("x.c", C_TEXT);
    fake_lsp::ready(w.app, &w.tab); // a server slow to start would miss the wait
    collect(&w, None);
    fake_lsp::wait(SYMBOLS, 0);
    assert_eq!(answers(), "");
    reply(0, &symbols(&w));
    fake_lsp::spin_until(|| !answers().is_empty());
    // Sorted by line; named by the server
    assert_eq!(answers(), "clangd: Tool@1 run@4<Tool main@9;");
    assert_eq!(DESTROYED.get(), 1);
    // The wait is over: nothing more
    spin(2700);
    assert_eq!(answers(), "clangd: Tool@1 run@4<Tool main@9;");
    assert_eq!(DESTROYED.get(), 1);
    world_free(w);
}

fn server_empty() {
    if no_display() {
        return;
    }
    SERVER_ON.set(true);
    let w = world_new("x.c", C_TEXT);
    fake_lsp::ready(w.app, &w.tab);
    collect(&w, None);
    reply(0, "[]");
    fake_lsp::spin_until(|| !answers().is_empty());
    assert_eq!(answers(), "built-in scanner: b@0 MAX@2 a@3;");
    assert_eq!(DESTROYED.get(), 1);
    world_free(w);
}

fn server_slow() {
    if no_display() {
        return;
    }
    SERVER_ON.set(true);
    let w = world_new("x.c", C_TEXT);
    collect(&w, None);
    spin(2200);
    assert_eq!(answers(), "");
    spin(500);
    assert_eq!(answers(), "built-in scanner: b@0 MAX@2 a@3;");
    assert_eq!(DESTROYED.get(), 0); // the server still holds it
    reply(0, &symbols(&w));
    fake_lsp::spin_until(|| DESTROYED.get() == 1);
    assert_eq!(answers(), "built-in scanner: b@0 MAX@2 a@3;");
    world_free(w);
}

fn cancelled() {
    if no_display() {
        return;
    }
    SERVER_ON.set(false);
    let w = world_new("x.c", C_TEXT);
    let c = Cancellable::new();
    collect(&w, Some(&c));
    c.cancel();
    spin(100);
    assert_eq!(answers(), "");
    assert_eq!(DESTROYED.get(), 1);
    // A tab closed while the scanner runs: no answer either
    collect(&w, None);
    w.app.editors.borrow_mut().clear();
    spin(100);
    assert_eq!(answers(), "");
    assert_eq!(DESTROYED.get(), 2);
    // Open in another workspace: it answers
    w.app.num_workspaces.set(2);
    w.app.current_ws.set(0);
    list_push(&w.app.workspaces[1].editors, &w.tab);
    collect(&w, None);
    spin(100);
    assert_eq!(answers(), "built-in scanner: b@0 MAX@2 a@3;");
    w.app.workspaces[1].editors.borrow_mut().clear();
    world_free(w);
}

fn unsupported() {
    if no_display() {
        return;
    }
    SERVER_ON.set(true);
    let w = world_new("notes.txt", "# not markdown\n");
    assert!(!supported(&w.tab));
    collect(&w, None);
    assert_eq!(DESTROYED.get(), 1);
    spin(50);
    assert_eq!(answers(), "");
    assert_eq!(fake_lsp::count("initialize"), 0);
    world_free(w);
}
