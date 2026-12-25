//! code_help, with the real code_intel and a fake language server
//! (support::fake_lsp; the index looks in a project on disk; the problems
//! stored in code_diag): help on a word shows the server's hover (its
//! headings flattened, "#" without a space kept), or the index's
//! declaration, documentation, kind and place when the server has none;
//! nothing found, no identifier, a text file are said; a problem at the
//! place comes first or alone; a stale answer is ignored; signature help
//! shows the label with the active parameter and the overloads, as a
//! message in Emacs mode; outside a call it is said; Escape hides the card;
//! a trigger character asks after the delay.

use crate::support::app::app_new;
use crate::support::display::no_display;
use crate::support::editor::{buffer, cursor_at, list_set, overlay, popover, popover_shown, text_tab, view};
use crate::support::gui::{buffer_text, find, window};
use crate::support::{cstr, fake_lsp, set_contents, tmp_dir, wait_for, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{TextView, Window};
use lookin::code::code_diag::{code_diag_forget, code_diag_shutdown, code_diag_store};
use lookin::code::code_help::*;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::code::lsp_protocol::LspDiagnostic;
use lookin::core::app_types::{App, Tab};
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD};
use std::cell::RefCell;
use std::ffi::{c_int, CStr};
use std::path::PathBuf;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "code_help",
    display: true,
    cases: &[("help", help), ("signature", signature)],
    init: Some(init),
    fini: Some(fini),
};

// LspSeverity (code/lsp_protocol.rs)
use lookin::code::lsp_protocol::{LSP_SEVERITY_ERROR, LSP_SEVERITY_WARNING};

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    /// A project on disk for the index: src/a.c defines add()
    static PROJECT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

fn init() {
    fake_lsp::init(Some("clangd"), Some("c"));
    let p = tmp_dir("code-help-XXXXXX");
    std::fs::create_dir(p.join(".git")).unwrap();
    std::fs::create_dir(p.join("src")).unwrap();
    set_contents(
        p.join("src").join("a.c"),
        "#include <stdio.h>\n\nstatic int unused;\n/* Adds *two*. */\nint add(int a, int b) {\n    return a + b;\n}\n",
    );
    PROJECT.set(p);
}

fn fini() {
    let p = PROJECT.with_borrow(PathBuf::clone);
    let _ = std::fs::remove_file(p.join("src").join("a.c"));
    let _ = std::fs::remove_dir(p.join("src"));
    let _ = std::fs::remove_dir(p.join(".git"));
    let _ = std::fs::remove_dir(&p);
    fake_lsp::cleanup();
}

const HOVER: &str = "textDocument/hover";
const SIGNATURE: &str = "textDocument/signatureHelp";
const CAPS_ALL: &str =
    "{\"positionEncoding\":\"utf-8\",\"hoverProvider\":true,\"signatureHelpProvider\":{\"triggerCharacters\":[\"(\",\",\"]}}";

fn log() -> String {
    LOG.with_borrow(String::clone)
}

fn log_clear() {
    LOG.with_borrow_mut(String::clear);
}

/// The nth request of method, at line:character, answered with result
/// (None: an error), read by the client
fn answer(method: &str, nth: u32, line: i32, character: i32, result: Option<&str>) {
    let (id, params) = fake_lsp::wait(method, nth);
    let place = format!("\"position\":{{\"line\":{line},\"character\":{character}}}");
    if !params.contains(&place) {
        panic!("{place} not in {params}");
    }
    fake_lsp::reply(id, result);
    fake_lsp::barrier();
}

fn markdown(text: &str) -> String {
    format!("{{\"contents\":{{\"kind\":\"markdown\",\"value\":\"{text}\"}}}}")
}

fn on_message(_tab: &Tab, message: &CStr) {
    LOG.with_borrow_mut(|l| l.push_str(&format!("message {};", message.to_str().unwrap())));
}

struct World {
    app: App,
    tab: Tab,
    win: Window,
}

fn world_new(name: &str, content: &str) -> World {
    let app = app_new();
    let path = PROJECT.with_borrow(|p| p.join(name));
    let tab = text_tab(None, path.to_str().unwrap(), content);
    list_set(&app.editors, std::slice::from_ref(&tab));
    let win = window(overlay(&tab));
    let view = view(&tab);
    view.grab_focus();
    wait_for(Duration::from_secs(2), || {
        win.present();
        view.has_focus()
    });
    log_clear();
    fake_lsp::reset();
    fake_lsp::caps(CAPS_ALL);
    code_help_attach(app, &tab, Some(on_message));
    World { app, tab, win }
}

/// A problem over the whole first line (code_diag, the real one), or none
fn set_diag(w: &World, severity: c_int, message: Option<&str>) {
    let path = w.tab.path.get().unwrap();
    let Some(message) = message else {
        code_diag_forget(w.app, &path);
        return;
    };
    let d = LspDiagnostic { end_column: 40, severity, message: cstr(message), ..Default::default() };
    code_diag_store(w.app, &path, Some(&buffer(&w.tab)), vec![d]);
}

fn world_free(w: World) {
    code_intel_shutdown(w.app);
    code_diag_shutdown(w.app);
    code_help_detach(&w.tab);
    w.win.destroy();
    w.app.editors.borrow_mut().clear();
}

fn shown(w: &World) -> bool {
    popover_shown(&w.tab)
}

/// The card's text
fn card(w: &World) -> String {
    let view: TextView = find(popover(&w.tab).expect("a popover")).expect("a text view");
    buffer_text(&view.buffer(), true)
}

const CODE: &str = "int add(int a, int b);\nint main(void) {\n    return add(1, 2);\n}\n";

/// Waits for the index (the real code_nav_find(), in a worker) to answer:
/// the card shown or a message said
fn wait_index(w: &World) {
    wait_for(Duration::from_secs(10), || shown(w) || log().contains("message"));
}

fn show(w: &World) {
    code_help_show(w.app, &w.tab);
}

fn sig(w: &World) {
    code_help_signature(w.app, &w.tab);
}

fn on_key(w: &World, keyval: i32) {
    code_help_on_key(&w.tab, keyval as u32);
}

fn help() {
    if no_display() {
        return;
    }
    let w = world_new("main.c", CODE);
    cursor_at(&w.tab, 5); // "add"
    show(&w);
    assert_eq!(log(), "");
    assert!(!shown(&w));
    answer(HOVER, 0, 0, 4, Some(&markdown("# Adds\\ntwo *numbers*")));
    assert!(shown(&w));
    assert_eq!(card(&w), "Adds two numbers"); // the heading as a bold line of the paragraph
                                              // Escape hides; a modifier does not
    on_key(&w, gdk::GDK_KEY_Shift_L);
    assert!(shown(&w));
    on_key(&w, gdk::GDK_KEY_Escape);
    assert!(!shown(&w));
    // "#" without a space is no heading
    log_clear();
    show(&w);
    answer(HOVER, 1, 0, 4, Some(&markdown("#include it")));
    assert_eq!(card(&w), "#include it");
    on_key(&w, gdk::GDK_KEY_Escape);

    // No hover: the index, its declaration and documentation, then what
    // and where
    log_clear();
    show(&w);
    answer(HOVER, 2, 0, 4, Some("null"));
    wait_index(&w);
    assert!(shown(&w));
    assert_eq!(log(), "");
    // The code block keeps its padding lines
    assert_eq!(card(&w), " \nint add(int a, int b)\n \n\nAdds *two*.\n\nfunction · src/a.c:5");

    // Nothing found: said
    on_key(&w, gdk::GDK_KEY_Escape);
    buffer(&w.tab).set_text("int x = sub(1);\n");
    cursor_at(&w.tab, 9); // "sub"
    log_clear();
    show(&w);
    answer(HOVER, 3, 0, 8, None);
    wait_index(&w);
    assert_eq!(log(), "message No information found for sub;");
    buffer(&w.tab).set_text(CODE);
    cursor_at(&w.tab, 5);

    // A stale answer (asked again meanwhile) is ignored
    show(&w);
    show(&w);
    fake_lsp::wait(HOVER, 5);
    answer(HOVER, 4, 0, 4, Some(&markdown("stale")));
    assert!(!shown(&w));

    // A problem here comes first
    set_diag(&w, LSP_SEVERITY_ERROR, Some("bad"));
    show(&w);
    answer(HOVER, 6, 0, 4, Some(&markdown("Hover")));
    assert_eq!(card(&w), "error: bad\n\n\n \n\n\nHover"); // then the rule

    // No identifier: said, or the problem alone
    set_diag(&w, LSP_SEVERITY_ERROR, None);
    log_clear();
    cursor_at(&w.tab, 14); // the space after ","
    show(&w);
    assert_eq!(log(), "message No identifier under the cursor;");
    set_diag(&w, LSP_SEVERITY_WARNING, Some("here"));
    show(&w);
    assert!(shown(&w));
    assert_eq!(card(&w), "warning: here");
    world_free(w);

    // A text file
    let w = world_new("notes.txt", "word\n");
    show(&w);
    assert_eq!(log(), "message No code information for this file type;");
    world_free(w);
}

/// The server started again with capabilities caps, ready
fn restart(w: &World, caps: &str) {
    code_intel_shutdown(w.app);
    fake_lsp::reset();
    fake_lsp::caps(caps);
    fake_lsp::ready(w.app, &w.tab);
}

const SIG: &str = concat!(
    "{\"signatures\":[{\"label\":\"int add(int a, int b)\",\"parameters\":[{\"label\":[8,13]},",
    "{\"label\":[15,20]}]},{\"label\":\"int add(int a)\"}],\"activeSignature\":0,\"activeParameter\":1}"
);

fn signature() {
    if no_display() {
        return;
    }
    let w = world_new("main.c", CODE);
    cursor_at(&w.tab, 58); // after "add(1, "
    sig(&w);
    answer(SIGNATURE, 0, 2, 18, Some(SIG));
    assert!(shown(&w));
    assert_eq!(card(&w), "int add(int a, int b)  (1 of 2)");

    // Emacs: a message, the parameter in brackets
    w.tab.mode.set(EDITOR_MODE_EMACS);
    log_clear();
    sig(&w);
    answer(SIGNATURE, 1, 2, 18, Some(SIG));
    assert_eq!(log(), "message int add(int a, [int b]);");
    w.tab.mode.set(EDITOR_MODE_NOTEPAD);

    // No server: the index's signature, the argument in bold
    on_key(&w, gdk::GDK_KEY_Escape);
    restart(&w, "{\"hoverProvider\":true}");
    log_clear();
    sig(&w);
    wait_index(&w);
    assert_eq!(card(&w), "int add(int a, int b)\n\nAdds *two*.");
    assert_eq!(fake_lsp::count(SIGNATURE), 0);

    // Outside a call: said
    log_clear();
    cursor_at(&w.tab, 2);
    sig(&w);
    assert_eq!(log(), "message The cursor is not in a function call;");

    // A trigger character asks after the delay
    restart(&w, CAPS_ALL);
    cursor_at(&w.tab, 58); // after "add(1, "
    log_clear();
    buffer(&w.tab).insert_at_cursor(",");
    assert_eq!(fake_lsp::count(SIGNATURE), 0);
    answer(SIGNATURE, 0, 2, 19, Some("null"));
    world_free(w);
}
