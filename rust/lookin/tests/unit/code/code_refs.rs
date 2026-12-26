//! code_refs (code_refs.rs and code_refs_find.rs) on a small project on
//! disk, with the real code_intel and a fake language server
//! (support::fake_lsp), the real editor (the files opened as tabs made by
//! hand by its open hook, the tab focused and its cursor recorded), editor
//! notebooks, Git tab and remote_path_display_name (no machine, base
//! names): the server's references are listed in a References tab after
//! the Git tab (the file of the lookup first, a header per file with its
//! count, then its lines), a row opens its place (remembered first), the
//! back key returns to the lookup; without a server the project's whole
//! words are found in a worker (an unsaved tab's text used); not code or no
//! word is said; the Search tab shows "searching", then the results
//! (relative paths, a note, an area that describes and opens its files),
//! and a page set aside gets its results; close_shown, open / close, and
//! the workspaces hidden / shown / removed.

use crate::support::app::{app_new, keep, label_page, notebook, spin, viewer_box};
use crate::support::display::no_display;
use crate::support::editor::{buffer, cursor, cursor_at, cursor_at_line, list_push, list_set, text_tab, view};
use crate::support::gui::{all_of, find as find_in, key, window};
use crate::support::{cstr, fake_lsp, set_contents, text, tmp_dir, wait_for, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{Label, ListView, Orientation, Widget, Window};
use lookin::code::code_index::CodeReference;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::code::code_nav::code_nav_back;
use lookin::code::code_refs::{
    code_refs_attach_search, code_refs_close, code_refs_close_shown, code_refs_detach_search, code_refs_open,
    code_refs_page, code_refs_search_page, code_refs_set_search, code_refs_show_search, code_refs_show_searching,
    code_refs_workspace_hidden, code_refs_workspace_removed, code_refs_workspace_shown,
};
use lookin::code::code_refs_find::code_refs_find;
use lookin::core::app_types::{App, AreaFile, SearchArea, Tab};
use lookin::editor::editor::editor_set_open_hook;
use lookin::editor::editor_notebooks::{page_is_movable, page_layout_key};
use lookin::git::git_tab::{git_tab_init, git_tab_page};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "code_refs",
    display: true,
    cases: &[("server", server), ("index", index), ("search", search), ("pages", pages)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    static ROOT: RefCell<String> = const { RefCell::new(String::new()) };
    static THE_APP: Cell<Option<App>> = const { Cell::new(None) };
}

fn init() {
    fake_lsp::init(Some("clangd"), None);
    editor_set_open_hook(Some(on_open));
}

fn fini() {
    fake_lsp::cleanup();
}

const REFERENCES: &str = "textDocument/references";

fn root() -> String {
    ROOT.with_borrow(String::clone)
}

fn log_clear() {
    LOG.with_borrow_mut(String::clear);
}

fn log_push(s: &str) {
    LOG.with_borrow_mut(|l| l.push_str(s));
}

/// text with root as <p>
fn log_rooted(text: Option<&str>) {
    log_push(&text.unwrap_or("(null)").replace(&root(), "<p>"));
}

/// A location of the project in JSON
fn loc(name: &str, line: i32, column: i32) -> String {
    format!(
        "{{\"uri\":\"file://{}/{name}\",\"range\":{{\"start\":{{\"line\":{line},\"character\":{column}}},\
         \"end\":{{\"line\":{line},\"character\":{column}}}}}}}",
        root()
    )
}

/// The editor's open hook (the real editor_open_at() opening a file
/// without a tab): a tab made by hand on it, its text read from the file
fn on_open(app: App, _name: Option<&[u8]>, full: &[u8], _dedicated: bool) -> bool {
    let full = std::str::from_utf8(full).unwrap();
    list_push(&app.editors.tabs, &text_tab(app, full, &std::fs::read_to_string(full).expect("the file read")));
    true
}

/// The place editor_open_at() went to: the tab it focused, its cursor
fn log_opened() {
    let Some(app) = THE_APP.get() else { return };
    let Some(t) = app.editors.last_focused() else { return };
    let (line, index) = cursor(&t);
    log_push("open ");
    log_rooted(text(&t.path).as_deref());
    log_push(&format!(" {line}:{index};"));
    app.set_last_focused(None);
}

/// The log, the places opened first
fn logged() -> String {
    log_opened();
    LOG.with_borrow(String::clone)
}

fn on_message(_tab: &Tab, message: &str) {
    log_opened();
    log_push("message ");
    log_rooted(Some(message));
    log_push(";");
}

/// The visible labels under page, '|' after each, root as <p>, its name as
/// <name>
#[track_caller]
fn assert_labels(page: &Widget, expected: &str) {
    spin(120);
    let labels = all_of::<Label>(page);
    let shown: String = labels.iter().filter(|l| l.get_visible()).map(|l| format!("{}|", l.text())).collect();
    let root = root();
    let name = root.rsplit('/').next().unwrap();
    assert_eq!(shown.replace(&root, "<p>").replace(name, "<name>"), expected);
}

struct World {
    app: App,
    tab: Tab,
    win: Window,
}

fn write_file(name: &str, text: &str) {
    set_contents(PathBuf::from(root()).join(name), text);
}

/// A project (a.c open in a tab, cursor in "count" on line 1; b.c and a
/// header on disk), a window with the preview notebook: preview, Git,
/// other; the fake language server serves C when server
fn world_new(server: bool) -> World {
    fake_lsp::reset();
    fake_lsp::serve(if server { Some("c") } else { None });
    fake_lsp::caps("{\"positionEncoding\":\"utf-8\",\"referencesProvider\":true}");
    let r = tmp_dir("lookin-refs-XXXXXX");
    std::fs::create_dir(r.join(".git")).unwrap();
    ROOT.set(r.to_str().unwrap().to_string());
    write_file("a.c", "int count;\n");
    write_file("b.c", "extern int count;\nint counter = 1;\nint g(void) { return count; }\n");
    write_file("c.h", "int count(void);\n");
    let app = app_new();
    let tab = text_tab(None, r.join("a.c").to_str().unwrap(), "int count;\nint f(void) { return count + 1; }\n");
    buffer(&tab).set_modified(true); // not saved: its text is searched
    cursor_at_line(&tab, 1, 23);
    list_set(&app.editors.tabs, std::slice::from_ref(&tab));
    THE_APP.set(Some(app));
    let viewer = keep(viewer_box(app));
    let nb = notebook(app);
    label_page(&nb, "preview", "preview");
    git_tab_init(app); // the real Git tab, second
    assert!(git_tab_page(app).is_some());
    label_page(&nb, "other", "other");
    viewer.set_size_request(600, 400);
    let bx = gtk4::Box::new(Orientation::Horizontal, 0);
    bx.append(&view(&tab));
    bx.append(&viewer);
    let win = window(&bx);
    app.frame.window.set(Some(&win));
    log_clear();
    World { app, tab, win }
}

fn world_free(w: World) {
    code_intel_shutdown(w.app);
    w.win.destroy();
    THE_APP.set(None);
    let _ = std::fs::remove_dir_all(root());
    ROOT.set(String::new());
    log_clear();
}

fn list_of(page: &Widget) -> ListView {
    find_in(page).expect("a list")
}

fn n_rows(page: &Widget) -> u32 {
    list_of(page).model().unwrap().n_items()
}

fn activate(list: &ListView, position: u32) {
    list.emit_by_name::<()>("activate", &[&position]);
}

fn find(w: &World) -> bool {
    code_refs_find(w.app, &w.tab, Some(on_message))
}

fn server() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    assert!(find(&w));
    assert_eq!(logged(), "message Searching the references of count...;");
    let (id, params) = fake_lsp::wait(REFERENCES, 0);
    assert!(params.contains("\"position\":{\"line\":1,\"character\":21}")); // the word's start
    assert!(params.contains("\"includeDeclaration\":true"));
    assert!(code_refs_page(w.app).is_none());
    // Answered: b.c's then the tab's own; the lookup's file comes first
    let locs = format!("[{},{},{},{}]", loc("b.c", 2, 21), loc("a.c", 1, 23), loc("b.c", 0, 11), loc("a.c", 0, 4));
    log_clear();
    fake_lsp::reply(id, Some(&locs));
    fake_lsp::spin_until(|| code_refs_page(w.app).is_some());
    let page = &keep(code_refs_page(w.app).expect("a page"));
    let nb = notebook(w.app);
    assert_eq!(nb.page_num(page), Some(2)); // after Git
    assert_eq!(nb.current_page(), Some(2));
    assert_eq!(page_layout_key(page), Some("references"));
    assert!(page_is_movable(page));
    assert_eq!(n_rows(page), 6);
    assert_labels(
        page,
        concat!(
            "References to count: 4 in 2 files (clangd; Enter opens)|",
            "a.c  a.c · 2|    1  int count;|    2  int f(void) { return count + 1; }|", // the tab's text
            "b.c  b.c · 2|    1  extern int count;|    3  int g(void) { return count; }|"
        ),
    );

    // A row opens its place, the lookup remembered first
    let list = &list_of(page);
    log_clear();
    activate(list, 4);
    log_opened();
    activate(list, 0); // a header: nothing
    log_opened();
    // a header: its file's first occurrence; the cursor of the lookup remembered
    assert_eq!(logged(), "open <p>/b.c 0:11;open <p>/a.c 0:4;");
    // The back key (Notepad: Ctrl+Alt+-) returns to the lookup
    log_clear();
    assert!(!key(list, gdk::GDK_KEY_a, gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK));
    assert!(key(list, gdk::GDK_KEY_minus, gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK));
    assert_eq!(logged(), "open <p>/a.c 1:23;");
    // The cursor of the lookup was remembered in the jump history: once
    // the cursor moved, Back returns there
    cursor_at(&w.tab, 0);
    log_clear();
    assert!(code_nav_back(w.app, &w.tab, Some(on_message)));
    assert_eq!(logged(), "open <p>/a.c 1:23;message Back to a.c:2;");
    cursor_at_line(&w.tab, 1, 23);

    // None found: said in the page
    find(&w);
    log_clear();
    fake_lsp::reply(fake_lsp::wait(REFERENCES, 1).0, Some("[]"));
    fake_lsp::spin_until(|| LOG.with_borrow(|l| !l.is_empty()));
    assert_eq!(logged(), "message 0 references to count (References tab);");
    assert_labels(page, "No references to count found (clangd)|");
    world_free(w);
}

fn index() {
    if no_display() {
        return;
    }
    let w = world_new(false);
    // No server: whole words of the project, the tab's unsaved text
    assert!(find(&w));
    wait_for(Duration::from_secs(5), || code_refs_page(w.app).is_some());
    let page = &code_refs_page(w.app).expect("a page");
    assert_labels(
        page,
        concat!(
            "References to count: 5 in 3 files (whole words in the project; Enter opens)|",
            "a.c  a.c · 2|    1  int count;|    2  int f(void) { return count + 1; }|",
            "b.c  b.c · 2|    1  extern int count;|    3  int g(void) { return count; }|", // not counter
            "c.h  c.h · 1|    1  int count(void);|"
        ),
    );
    assert_eq!(
        logged(),
        concat!("message Searching the references of count...;", "message 5 references to count (References tab);")
    );

    // Not on a word; not code
    log_clear();
    cursor_at_line(&w.tab, 1, 12); // on "{"
    assert!(!find(&w));
    w.tab.path.set(Some(format!("{}/notes.txt", root()).as_bytes()));
    assert!(!find(&w));
    assert_eq!(logged(), "message No identifier under the cursor;message No code navigation for this file type;");
    world_free(w);
}

fn area_describe(path: &[u8]) -> Option<AreaFile> {
    if !path.ends_with(b".h") {
        return None;
    }
    Some(AreaFile { title: b"Header".to_vec(), detail: b"in notes".to_vec(), icon: b"x.h".to_vec() })
}

fn area_open(path: &[u8], line: i32, column: i32) -> bool {
    log_push("area open ");
    log_rooted(std::str::from_utf8(path).ok());
    log_push(&format!(" {line}:{column};"));
    true
}

fn area() -> SearchArea {
    SearchArea { exclude: b"", xml_name: None, describe: Some(Rc::new(area_describe)), open: Some(Rc::new(area_open)) }
}

fn reference(name: &str, line: i32, column: i32, length: i32, text: &str) -> CodeReference {
    CodeReference {
        path: Vec::from(PathBuf::from(root()).join(name).to_str().unwrap()),
        line,
        column,
        length,
        text: String::from(text),
    }
}

fn some_refs() -> Vec<CodeReference> {
    vec![reference("b.c", 1, 4, 5, "int counter = 1;"), reference("c.h", 0, 4, 5, "int count(void);")]
}

fn search() {
    if no_display() {
        return;
    }
    let w = world_new(false);
    let r = cstr(&root());
    let a = area();
    code_refs_show_searching(w.app, b"count", Some(r.to_bytes()));
    let page = &keep(code_refs_search_page(w.app).expect("a page"));
    assert_labels(page, "Searching for count in <name>…|");
    let refs = some_refs();
    code_refs_show_search(w.app, b"count", &refs, Some(r.to_bytes()), b"any case", Some(b"stopped at 2"), Some(a));
    drop(refs);
    assert_labels(
        page,
        concat!(
            "count: 2 results in 2 files · stopped at 2 (any case; Enter opens)|",
            "b.c  b.c · 1|    2  int counter = 1;|Header  in notes · 1|    1  int count(void);|"
        ),
    );
    // The area opens its files its own way
    log_clear();
    activate(&list_of(page), 3);
    assert_eq!(logged(), "area open <p>/c.h 0:4;");

    // Set aside with its workspace's results, then back
    let aside = code_refs_detach_search(w.app).unwrap();
    assert!(aside == *page);
    assert!(code_refs_search_page(w.app).is_none());
    let refs = some_refs();
    code_refs_set_search(&aside, b"counter", &refs, Some(r.to_bytes()), b"whole words", None, None);
    drop(refs);
    code_refs_attach_search(w.app, &aside);
    assert!(code_refs_search_page(w.app).as_ref() == Some(page));
    assert_labels(
        page,
        concat!(
            "counter: 2 results in 2 files (whole words; Enter opens)|",
            "b.c  b.c · 1|    2  int counter = 1;|c.h  c.h · 1|    1  int count(void);|"
        ),
    ); // no area now
    world_free(w);
}

fn pages() {
    if no_display() {
        return;
    }
    let w = world_new(false);
    let nb = notebook(w.app);
    let refs = keep(code_refs_open(w.app, false).unwrap());
    let search = keep(code_refs_open(w.app, true).unwrap());
    assert_eq!(nb.n_pages(), 5);
    assert_eq!(nb.page_num(&refs), Some(2));
    assert_eq!(nb.page_num(&search), Some(3));
    // close_shown: only the current one
    nb.set_current_page(Some(0));
    spin(50);
    assert!(!code_refs_close_shown(w.app));
    nb.set_current_page(Some(3));
    spin(50);
    assert!(code_refs_close_shown(w.app));
    assert!(code_refs_search_page(w.app).is_none());
    assert_eq!(nb.n_pages(), 4);
    // Workspaces: set aside, back, dropped
    w.app.workspaces.count.set(2);
    w.app.workspaces.current.set(0);
    let ws0 = &w.app.workspaces.layouts[0];
    code_refs_workspace_hidden(w.app, ws0);
    assert!(code_refs_page(w.app).is_none());
    assert!(ws0.refs_page.get().as_ref() == Some(&refs));
    code_refs_workspace_shown(w.app, ws0);
    assert!(code_refs_page(w.app).as_ref() == Some(&refs));
    assert_eq!(nb.page_num(&refs), Some(2));
    // The tab label's menu closes it
    log_clear();
    code_refs_close(w.app, false);
    assert!(code_refs_page(w.app).is_none());
    assert_eq!(nb.n_pages(), 3);
    code_refs_open(w.app, false);
    code_refs_workspace_removed(w.app, ws0);
    assert!(code_refs_page(w.app).is_none());
    assert_eq!(nb.n_pages(), 3);
    world_free(w);
}
