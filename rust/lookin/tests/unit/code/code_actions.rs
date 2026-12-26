//! code_actions, with the real code_intel and a fake language server
//! (support::fake_lsp), edits applied for real: the indentation guessed
//! from the buffer; formatting refused without a server, a range sent for a
//! selection (the whole file when the server formats whole files only), the
//! edits applied with the cursor kept on its line, "formatted already", a
//! failure; the actions listed in a popover (number, title, kind; disabled
//! dimmed, last), a number key applies one (its edit, then its command), a
//! disabled one says why, one without edit is resolved first; no actions.

use crate::support::app::{app_new, spin};
use crate::support::display::no_display;
use crate::support::editor::{
    buffer, cursor, cursor_at_line, list_set, overlay, popover, popover_shown, tab_text, text_tab,
};
use crate::support::gui::{children, has_class, key, label_text};
use crate::support::{fake_lsp, setenv, text, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{Popover, Window};
use lookin::code::code_actions::*;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::core::app_types::{App, Tab};
use std::cell::{Cell, RefCell};
use std::ffi::CStr;
use std::path::PathBuf;

pub const SUITE: Suite = Suite {
    name: "code_actions",
    display: true,
    cases: &[("indent", indent), ("format", format), ("actions", actions)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    static PROJECT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    /// code action requests so far
    static N_ACTIONS: Cell<u32> = const { Cell::new(0) };
}

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(Some("clangd"), Some("c"));
    PROJECT.set(tmp_dir("code-actions-test-XXXXXX"));
}

fn fini() {
    fake_lsp::cleanup();
    let _ = std::fs::remove_dir(PROJECT.with_borrow(PathBuf::clone));
}

const CAPS_ALL: &str = concat!(
    "{\"positionEncoding\":\"utf-8\",\"documentFormattingProvider\":true,\"documentRangeFormattingProvider\":true,",
    "\"codeActionProvider\":{\"resolveProvider\":true},\"executeCommandProvider\":{\"commands\":[]}}"
);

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

struct World {
    app: App,
    tab: Tab,
    win: Window,
}

fn world_new(content: &str) -> World {
    let app = app_new();
    let path = PROJECT.with_borrow(|p| p.join("main.c"));
    let tab = text_tab(None, path.to_str().unwrap(), content);
    list_set(&app.editors, std::slice::from_ref(&tab));
    let win = Window::new();
    win.set_default_size(600, 400);
    win.set_child(Some(&overlay(&tab)));
    win.present();
    spin(50);
    log_clear();
    fake_lsp::reset();
    fake_lsp::caps(CAPS_ALL);
    fake_lsp::ready(app, &tab);
    World { app, tab, win }
}

/// The server started again with capabilities caps, ready
fn restart(w: &World, caps: &str) {
    code_intel_shutdown(w.app);
    fake_lsp::reset();
    fake_lsp::caps(caps);
    fake_lsp::ready(w.app, &w.tab);
}

/// The nth request of method: its parameters checked to hold each of
/// parts, then answered with result (None: an error)
fn answer(method: &str, nth: u32, result: Option<&str>, parts: &[&str]) {
    let (id, params) = fake_lsp::wait(method, nth);
    for part in parts {
        if !params.contains(part) {
            panic!("{part} not in {params}");
        }
    }
    fake_lsp::reply(id, result);
}

const FORMAT: &str = "textDocument/formatting";
const RANGE_FORMAT: &str = "textDocument/rangeFormatting";
const ACTIONS: &str = "textDocument/codeAction";
const RESOLVE: &str = "codeAction/resolve";
const EXECUTE: &str = "workspace/executeCommand";

/// A position as JSON
fn pos(l: i32, c: i32) -> String {
    format!("{{\"line\":{l},\"character\":{c}}}")
}

fn world_free(w: World) {
    code_intel_shutdown(w.app);
    w.win.destroy();
    spin(30);
    w.app.editors.borrow_mut().clear();
}

fn fmt(w: &World, whole: bool) {
    code_actions_format(w.app, &w.tab, whole, Some(on_message));
}

fn indent() {
    if no_display() {
        return;
    }
    let buf = gtk4::TextBuffer::new(None);
    buf.set_text("a\n    b\n");
    let (spaces, size) = code_actions_indent_spaces(Some(&buf));
    assert!(spaces);
    assert_eq!(size, 4);
    buf.set_text("a\n\tb\n");
    let (spaces, size) = code_actions_indent_spaces(Some(&buf));
    assert!(!spaces);
    assert_eq!(size, 8);
    assert!(code_actions_indent_spaces(None).0);
}

fn format() {
    if no_display() {
        return;
    }
    let w = world_new("int  x;\nint y;\n");
    // No server formats
    restart(&w, "{\"codeActionProvider\":true}");
    fmt(&w, false);
    assert_eq!(log(), "message main.c: Formatting requires a running language server that formats this file;");
    // A selection, the server formats whole files only: the whole file
    restart(&w, "{\"documentFormattingProvider\":true}");
    let b = buffer(&w.tab);
    b.select_range(&b.iter_at_line(0).unwrap(), &b.iter_at_line(1).unwrap());
    log_clear();
    fmt(&w, false);
    answer(FORMAT, 0, Some("[]"), &["\"tabSize\":4,\"insertSpaces\":true"]);
    fake_lsp::spin_until(|| !log().is_empty());
    assert_eq!(log(), "message main.c: The file is formatted already;");
    // A range
    restart(&w, "{\"documentFormattingProvider\":true,\"documentRangeFormattingProvider\":true}");
    log_clear();
    fmt(&w, false);
    answer(
        RANGE_FORMAT,
        0,
        Some("null"),
        &[&format!("\"start\":{},\"end\":{}", pos(0, 0), pos(1, 0)), "\"tabSize\":4,\"insertSpaces\":true"],
    );
    fake_lsp::spin_until(|| !log().is_empty());
    assert_eq!(log(), "message main.c: The selection is formatted already;");
    // The whole file: edits applied, the cursor stays on its line
    cursor_at_line(&w.tab, 1, 5);
    log_clear();
    fmt(&w, true);
    answer(
        FORMAT,
        0,
        Some(&format!(
            "[{{\"range\":{{\"start\":{},\"end\":{}}},\"newText\":\" \"}},\
             {{\"range\":{{\"start\":{},\"end\":{}}},\"newText\":\"y;\"}}]",
            pos(0, 3),
            pos(0, 5),
            pos(1, 0),
            pos(1, 6)
        )),
        &["\"tabSize\":4,\"insertSpaces\":true"],
    );
    fake_lsp::spin_until(|| !log().is_empty());
    assert_eq!(log(), "message main.c: Formatted: 2 changes;");
    assert_eq!(tab_text(&w.tab), "int x;\ny;\n");
    assert_eq!(cursor(&w.tab), (1, 2)); // the end of the shorter line
                                        // A failure
    log_clear();
    fmt(&w, true);
    answer(FORMAT, 1, None, &[]);
    fake_lsp::spin_until(|| !log().is_empty());
    assert_eq!(log(), "message main.c: The language server could not format the file;");
    world_free(w);
}

/// The actions the server gives
const ACTIONS_JSON: &str = concat!(
    "[{\"title\":\"Fix\",\"kind\":\"quickfix\",\"edit\":{\"changes\":{}},\"command\":{\"title\":\"Fix\",",
    "\"command\":\"apply.fix\"}},",
    "{\"title\":\"Extract\",\"kind\":\"refactor.extract\",\"disabled\":{\"reason\":\"No selection\"}},",
    "{\"title\":\"Organize\",\"data\":7}]"
);

#[track_caller]
fn shown(w: &World) -> Popover {
    popover(&w.tab).filter(|p| p.get_visible()).expect("a popover")
}

/// The labels of the popover's rows: "1 Fix quickfix|2 ..."
fn rows_of(popover: &Popover) -> String {
    let row = |button: gtk4::Widget| {
        let labels: Vec<_> = children(children(&button).remove(0)).iter().map(label_text).collect();
        labels.join(" ") + if has_class(&button, "dim-label") { " (dim)" } else { "" }
    };
    children(popover.child().unwrap()).into_iter().map(row).collect::<Vec<_>>().join("|")
}

/// The popover of the actions the server answers (JSON)
fn show_actions(w: &World, actions: &str) {
    // The log may still hold an earlier case's messages: wait for a new one
    // (the C waited for any, and pressed on no popover when the answer was
    // slow under load)
    let before = log().len();
    code_actions_show(w.app, &w.tab, Some(on_message));
    let n = N_ACTIONS.get();
    N_ACTIONS.set(n + 1);
    answer(ACTIONS, n, Some(actions), &[&format!("\"start\":{},\"end\":{}", pos(0, 4), pos(0, 4))]);
    fake_lsp::spin_until(|| popover_shown(&w.tab) || log().len() != before);
    spin(50);
}

fn actions() {
    if no_display() {
        return;
    }
    let w = world_new("int x;\n");
    N_ACTIONS.set(0);
    cursor_at_line(&w.tab, 0, 4);
    show_actions(&w, ACTIONS_JSON);
    assert_eq!(log(), "");
    let p = shown(&w);
    assert_eq!(rows_of(&p), "1 Fix quickfix|2 Organize|3 Extract refactor.extract (dim)"); // disabled last
                                                                                           // 1: its edit, then its command
    log_clear();
    assert!(key(&p, gdk::GDK_KEY_1, 0));
    assert_eq!(log(), "message main.c: Applied: Fix;");
    let (_, params) = fake_lsp::wait(EXECUTE, 0);
    assert!(params.contains("\"command\":\"apply.fix\""));
    spin(50);
    assert!(!popover_shown(&w.tab));
    // 3: disabled
    show_actions(&w, ACTIONS_JSON);
    let p = shown(&w);
    log_clear();
    assert!(key(&p, gdk::GDK_KEY_KP_3, 0));
    assert_eq!(log(), "message main.c: Not available: No selection;");
    spin(50);
    // 2: resolved first; some files failed
    show_actions(&w, ACTIONS_JSON);
    let p = shown(&w);
    log_clear();
    assert!(!key(&p, gdk::GDK_KEY_a, 0));
    assert!(key(&p, gdk::GDK_KEY_2, 0));
    assert_eq!(log(), "");
    answer(
        RESOLVE,
        0,
        Some(&format!(
            "{{\"title\":\"Organize\",\"edit\":{{\"changes\":{{\"file:///nonexistent-code-actions-test/main.c\":\
             [{{\"range\":{{\"start\":{},\"end\":{}}},\"newText\":\"x\"}}]}}}}}}",
            pos(0, 0),
            pos(0, 0)
        )),
        &["\"title\":\"Organize\"", "\"data\":7"],
    );
    fake_lsp::spin_until(|| log().contains("could not")); // written in the background
    assert_eq!(log(), "message main.c: Applied: Organize;message main.c: 1 file could not be changed;");
    // Resolved to nothing
    spin(50);
    show_actions(&w, ACTIONS_JSON);
    let p = shown(&w);
    key(&p, gdk::GDK_KEY_2, 0);
    log_clear();
    answer(RESOLVE, 1, None, &[]);
    fake_lsp::spin_until(|| !log().is_empty());
    assert_eq!(log(), "message main.c: The language server gave no change for this action;");
    spin(50);
    // None
    log_clear();
    show_actions(&w, "[]");
    assert_eq!(log(), "message main.c: No code actions here;");
    assert!(!popover_shown(&w.tab));
    // No server
    restart(&w, "{\"documentFormattingProvider\":true,\"documentRangeFormattingProvider\":true}");
    log_clear();
    code_actions_show(w.app, &w.tab, Some(on_message));
    assert_eq!(log(), "message main.c: Code actions require a running language server;");
    world_free(w);
}
