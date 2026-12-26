//! code_workspace_symbols, on a small project in a temporary folder, with
//! the real code_intel and a fake language server (support::fake_lsp) and
//! the real editor_open_at (the file opened in a tab, the cursor there):
//! without a server the index lists the project's symbols matching the
//! query, Enter jumps to the selected one and closes; with a server its
//! symbols are listed (detail and container, the server named in the
//! note), the kind drop-down counts and filters them; a server that fails
//! leaves the search to the index; Escape closes.

use crate::support::app::{app_new, keep, label_page, new_notebook, spin};
use crate::support::display::no_display;
use crate::support::editor::{buffer_tab, cursor, list_remove, list_set};
use crate::support::gui::{all_of, ancestor, capture_key, emit, find, strings};
use crate::support::{fake_lsp, set_contents, setenv, text, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{DropDown, Label, ListView, SearchEntry, SingleSelection, Widget, Window};
use lookin::code::code_intel::code_intel_shutdown;
use lookin::code::code_workspace_symbols::code_workspace_symbols_show;
use lookin::core::app_types::{App, Tab};
use lookin::editor::editor::{editor_free_tabs, editor_tab_of_path};
use lookin::widgets::dialog::{dismiss_top, window_overlay_new, AppDialog};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;

pub const SUITE: Suite = Suite {
    name: "code_workspace_symbols",
    display: true,
    cases: &[("index", index), ("server", server), ("server_failure", server_failure)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    /// 0 none, 1 symbols, 2 failure
    static SERVER_MODE: Cell<i32> = const { Cell::new(0) };
    static PROJECT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(Some("pyright"), None);
    make_project();
}

fn fini() {
    let p = PROJECT.with_borrow(PathBuf::clone);
    for f in ["main.c", "node.c"] {
        let _ = std::fs::remove_file(p.join(f));
    }
    let _ = std::fs::remove_dir(p.join(".git"));
    let _ = std::fs::remove_dir(&p);
    fake_lsp::cleanup();
}

/// The fake server's symbols (JSON)
fn server_symbols() -> String {
    const S: [(&str, Option<&str>, Option<&str>, i32); 4] = [
        ("run", Some("void ()"), Some("Tool"), 6), // method
        ("Tool", None, None, 5),                   // class
        ("helper", Some("int (int)"), None, 12),   // function
        ("LIMIT", None, None, 14),                 // constant
    ];
    let mut out = String::from("[");
    for (i, (name, detail, container, kind)) in S.iter().enumerate() {
        out.push_str(&format!("{}{{\"name\":\"{name}\",\"kind\":{kind},", if i > 0 { "," } else { "" }));
        if let Some(d) = detail {
            out.push_str(&format!("\"detail\":\"{d}\","));
        }
        if let Some(c) = container {
            out.push_str(&format!("\"containerName\":\"{c}\","));
        }
        let line = i * 10;
        out.push_str(&format!(
            "\"location\":{{\"uri\":\"file:///srv/tool.py\",\"range\":{{\"start\":{{\"line\":{line},\
             \"character\":4}},\"end\":{{\"line\":{line},\"character\":4}}}}}}}}"
        ));
    }
    out.push(']');
    out
}

/// The file opened by editor_open_at, in a tab of its own: "name
/// line:index", or ""
fn jumped(app: App, path: &str) -> String {
    let Some(tab) = editor_tab_of_path(app, path.as_bytes()) else {
        return String::new();
    };
    let (line, index) = cursor(&tab);
    format!("{} {line}:{index}", text(&tab.name).unwrap())
}

/// The label of d whose text starts with prefix, or None
fn label_with(d: &AppDialog, prefix: &str) -> Option<String> {
    let labels = all_of::<Label>(d);
    let mut texts = labels.iter().filter(|l| ancestor::<DropDown>(l).is_none()).map(Label::text);
    texts.find(|t| t.starts_with(prefix)).map(Into::into)
}

struct World {
    app: App,
    tab: Tab,
    win: Window,
}

fn make_project() {
    let p = tmp_dir("ws-test-XXXXXX");
    std::fs::create_dir(p.join(".git")).unwrap();
    set_contents(p.join("main.c"), "int main(void) {\n    return 0;\n}\n");
    set_contents(
        p.join("node.c"),
        "struct node { int v; };\nvoid node_free(struct node* n) {\n}\nint node_count(void) {\n    return 0;\n}\n",
    );
    PROJECT.set(p);
}

/// A tab on file; the fake server serves C as SERVER_MODE says
fn world_new(file: &str) -> World {
    let mode = SERVER_MODE.get();
    fake_lsp::reset();
    fake_lsp::serve(if mode != 0 { Some("c") } else { None });
    fake_lsp::caps("{\"positionEncoding\":\"utf-8\",\"workspaceSymbolProvider\":true}");
    if mode == 1 {
        fake_lsp::auto("workspace/symbol", Some(&server_symbols()));
    } else if mode == 2 {
        fake_lsp::auto("workspace/symbol", None);
    }
    let app = app_new();
    let project = PROJECT.with_borrow(PathBuf::clone);
    app.explorer.base_dir.set(project.to_str().map(str::as_bytes));
    let tab = buffer_tab(None, project.join(file).to_str().unwrap(), "");
    list_set(&app.editors.tabs, std::slice::from_ref(&tab));
    // The preview notebook: where editor_open_at opens a file
    let nb = new_notebook(app);
    label_page(&nb, "preview", "preview");
    let win = keep(Window::new());
    win.set_default_size(900, 700);
    win.set_child(Some(&window_overlay_new(Some(nb.upcast_ref()))));
    app.frame.window.set(Some(&win));
    win.present();
    World { app, tab, win }
}

fn world_free(w: World) {
    dismiss_top(&w.win);
    spin(20);
    code_intel_shutdown(w.app);
    // The tabs editor_open_at opened
    list_remove(&w.app.editors.tabs, &w.tab);
    let tabs = w.app.editors.tabs.borrow().clone();
    editor_free_tabs(w.app, tabs, true);
    list_set(&w.app.editors.tabs, std::slice::from_ref(&w.tab));
    w.win.destroy();
    spin(20);
    w.app.editors.tabs.borrow_mut().clear();
    w.app.explorer.base_dir.clear();
}

fn dialog_of(w: &World) -> Option<AppDialog> {
    find(w.win.child().unwrap())
}

/// Until the search answered
fn wait_search(w: &World) {
    fake_lsp::spin_until(|| dialog_of(w).and_then(|d| label_with(&d, "Searching")).is_none());
    spin(30);
}

/// What the dialog shows of type T, the rows of the drop-down's popover left out
#[track_caller]
fn part<T: IsA<Widget>>(d: &AppDialog) -> T {
    all_of::<T>(d).into_iter().find(|w| ancestor::<DropDown>(w).is_none()).expect("a part of the dialog")
}

fn selection_of(d: &AppDialog) -> SingleSelection {
    part::<ListView>(d).model().and_downcast().unwrap()
}

fn query(w: &World, text: &str) {
    part::<SearchEntry>(&dialog_of(w).expect("the dialog")).set_text(text);
    spin(450); // the entry's search delay (150 ms) and the debounce (120 ms)
    wait_search(w);
}

fn show(w: &World) {
    code_workspace_symbols_show(w.app, Some(&w.tab), None);
}

fn n_editors(w: &World) -> u32 {
    w.app.editors.tabs.borrow().len() as u32
}

fn index() {
    if no_display() {
        return;
    }
    SERVER_MODE.set(0);
    let w = world_new("main.c");
    show(&w);
    let d = &dialog_of(&w).expect("the dialog");
    wait_search(&w);
    query(&w, "NODE_");
    let sel = selection_of(d);
    assert_eq!(sel.n_items(), 2);
    assert!(label_with(d, "2 symbols").is_some());
    assert!(label_with(d, "2 symbols").unwrap().contains("built-in index"));
    assert_eq!(sel.selected(), 0);
    // Down: the second; Enter jumps there and closes
    let entry: SearchEntry = part(d);
    assert!(capture_key(&entry, gdk::GDK_KEY_Down, 0));
    assert_eq!(sel.selected(), 1);
    emit(&entry, "activate");
    spin(30);
    assert!(dialog_of(&w).is_none());
    let path = PROJECT.with_borrow(|p| p.join("node.c"));
    assert_eq!(jumped(w.app, path.to_str().unwrap()), "node.c 1:5"); // node_free
    world_free(w);
}

fn server() {
    if no_display() {
        return;
    }
    SERVER_MODE.set(1);
    let w = world_new("main.c");
    show(&w);
    let d = &dialog_of(&w).expect("the dialog");
    wait_search(&w);
    let sel = selection_of(d);
    assert_eq!(sel.n_items(), 4);
    assert!(label_with(d, "4 symbols (pyright)").is_some());
    assert!(label_with(d, "run  method · void () · in Tool").is_some());
    // The kind drop-down counts the server's symbols; Methods only
    let drop: DropDown = find(d).unwrap();
    let rows = strings(&drop.model().unwrap());
    assert_eq!(rows[0], "All kinds (4)");
    assert_eq!(rows[2], "Methods (1)");
    drop.set_selected(2);
    wait_search(&w);
    assert_eq!(sel.n_items(), 1);
    drop.set_selected(0);
    wait_search(&w);
    // Activating a row jumps to the server's place
    part::<ListView>(d).emit_by_name::<()>("activate", &[&2u32]);
    spin(30);
    // (a file missing here: nothing opened)
    assert_eq!(jumped(w.app, "/srv/tool.py"), "");
    assert_eq!(n_editors(&w), 1);
    world_free(w);
}

fn server_failure() {
    if no_display() {
        return;
    }
    SERVER_MODE.set(2);
    let w = world_new("node.c");
    show(&w);
    let d = &dialog_of(&w).expect("the dialog");
    wait_search(&w);
    query(&w, "main");
    assert_eq!(selection_of(d).n_items(), 1);
    // Escape closes without a jump
    assert!(capture_key(part::<SearchEntry>(d), gdk::GDK_KEY_Escape, 0));
    spin(30);
    assert!(dialog_of(&w).is_none());
    assert_eq!(n_editors(&w), 1);
    world_free(w);
}
