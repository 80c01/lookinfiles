//! code_nav, on a small project in a temporary folder searched by the real
//! built-in index, with the real code_intel and a fake language server
//! (support::fake_lsp) and the real editor_open_at() (the files opened as
//! tabs made by hand by the editor's open hook, the tab focused and its
//! cursor recorded): which tabs are code; go to the definition or
//! declaration found by the index (the kind and the place relative to the
//! project said, "1 of n" when several), the word itself left out, the
//! first use in the scope, nothing found, no identifier; the server's
//! answer first (the word itself left out, an empty answer handed to the
//! index, a place that cannot be opened); a typed name (trimmed,
//! required); a lookup without jumping answers the best match with its
//! documentation, a newer one replaces it; the history walks back and
//! forward, a file that cannot be opened any more is forgotten.

use lookin::core::app_types::{app_static, App};
use crate::support::app::{app_new, gstr};
use crate::support::display::no_display;
use crate::support::text::{iter, set_text};
use crate::support::widget_tree::unref;
use crate::support::{borrowed, cstr, fake_lsp, set_contents, tmp_dir, Suite};
use gtk4::ffi as g;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::code::code_nav::{
    code_nav_back, code_nav_backend_label, code_nav_find, CodeNavFoundFunc, code_nav_forward, code_nav_goto_definition,
    code_nav_goto_symbol, code_nav_is_code, code_nav_jump, code_nav_remember,
};
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor::{editor_find_tab, editor_set_open_hook};
use lookin::editor::editor_defs::{EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, CStr};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "code_nav",
    display: true,
    cases: &[("is_code", is_code), ("index", index), ("server", server), ("find", find), ("history", history)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static PROJECT: RefCell<String> = const { RefCell::new(String::new()) };
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    /// the open hook makes no tab: editor_open_at() gives NULL
    static OPEN_FAILS: Cell<bool> = const { Cell::new(false) };
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static TAB: Cell<*mut EditorTab> = const { Cell::new(null_mut()) };
}

const LIST_H: &str = "struct node { int v; };\nint list_count(struct node* n);\n";
const LIST_C: &str = concat!(
    "#include \"list.h\"\n\n/* Counts the nodes. */\nint list_count(struct node* n) {\n",
    "    return n != 0;\n}\n\nstatic int helper(int x) { return x; }\n"
);
const OTHER_C: &str = "int helper(int y) { return y + 1; }\n";
const MAIN_C: &str = concat!(
    "#include \"list.h\"\nint main(void) {\n    int local = list_count(0);\n",
    "    local += 1;\n    return missing(local);\n}\n"
);

fn init() {
    fake_lsp::init(Some("clangd"), None);
    // SAFETY: a hook of the right type
    unsafe { editor_set_open_hook(Some(on_open)) };
    PROJECT.set(tmp_dir("code-nav-XXXXXX").to_str().unwrap().to_string());
    write_file(".git/HEAD", "ref: refs/heads/main\n");
    write_file("src/list.h", LIST_H);
    write_file("src/list.c", LIST_C);
    write_file("src/other.c", OTHER_C);
    write_file("src/main.c", MAIN_C);
    write_file("notes.txt", "list_count\n");
}

fn fini() {
    let p = PathBuf::from(project());
    for f in [".git/HEAD", "src/list.h", "src/list.c", "src/other.c", "src/main.c", "notes.txt"] {
        let _ = std::fs::remove_file(p.join(f));
    }
    for d in ["src", ".git", ""] {
        let _ = std::fs::remove_dir(p.join(d));
    }
    fake_lsp::cleanup();
}

fn project() -> String {
    PROJECT.with_borrow(String::clone)
}

fn app() -> *mut AppData {
    APP.get()
}

fn tab() -> *mut EditorTab {
    TAB.get()
}

fn log_push(s: &str) {
    LOG.with_borrow_mut(|l| l.push_str(s));
}

fn log_clear() {
    LOG.with_borrow_mut(String::clear);
}

fn log_str() -> String {
    LOG.with_borrow(String::clone)
}

/// The project's root as "<p>"
fn log_rooted(text: &str) {
    log_push(&text.replace(&project(), "<p>"));
}

/// The nth definition / declaration request: logged as "server line:char
/// declaration;", its id returned
fn server_asked(declaration: bool, nth: u32) -> i64 {
    let (id, params) =
        fake_lsp::wait(if declaration { "textDocument/declaration" } else { "textDocument/definition" }, nth);
    let (line, character) = fake_lsp::position(&params);
    log_push(&format!("server {line}:{character} {};", declaration as i32));
    id
}

/// A location of the project in JSON
fn location(rel: &str, line: i32, column: i32) -> String {
    format!(
        "{{\"uri\":\"file://{}/{rel}\",\"range\":{{\"start\":{{\"line\":{line},\"character\":{column}}},\
         \"end\":{{\"line\":{line},\"character\":{column}}}}}}}",
        project()
    )
}

/// The reply to request id: the locations (JSON), read by the client
fn reply_locations(id: i64, a: String, b: Option<String>, c: Option<String>) {
    let mut json = format!("[{a}");
    for x in [b, c].into_iter().flatten() {
        json.push(',');
        json.push_str(&x);
    }
    json.push(']');
    fake_lsp::reply(id, Some(&json));
    fake_lsp::barrier();
}

/// A tab made by hand on path (its text read from the file, a view)
fn tab_on(path: &str, text: &str) -> *mut EditorTab {
    let app = app();
    // SAFETY: a zeroed EditorTab added to the app's tabs
    unsafe {
        let t = crate::support::editor::tab_new(app, None);
        (*t).name.set(lookin::glib::take(gstr(std::path::Path::new(path).file_name().unwrap().to_str().unwrap())).as_deref());
        (*t).path.set(lookin::glib::take(gstr(path)).as_deref());
        (*t).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        set_text((*t).buffer.ptr(), text);
        (*t).view.set_ptr(glib::gobject_ffi::g_object_ref_sink(g::gtk_text_view_new_with_buffer((*t).buffer.ptr()).cast()).cast());
        crate::support::editor::list_push(&(*app).editors, t);
        t
    }
}

/// The editor's open hook (the real editor_open_at() opening a file
/// without a tab): a tab made by hand on it, none when OPEN_FAILS
/// ("refused")
unsafe fn on_open(_a: App, _name: *const c_char, full: *const c_char, _dedicated: c_int) -> c_int {
    let full = borrowed(full).unwrap();
    if OPEN_FAILS.get() {
        log_push("refused ");
        log_rooted(full);
        log_push(";");
        return 1;
    }
    let text = std::fs::read_to_string(full).unwrap();
    tab_on(full, &text);
    1
}

/// The place editor_open_at() went to: the tab it focused, its cursor
fn log_opened() {
    let app = app();
    // SAFETY: the world's app and its focused tab
    unsafe {
        let t = crate::support::editor::raw((*app).last_focused());
        if t.is_null() {
            return;
        }
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_mark((*t).buffer.ptr(), &mut it, g::gtk_text_buffer_get_insert((*t).buffer.ptr()));
        log_push("open ");
        log_rooted(crate::support::text(&(*t).path).as_deref().unwrap());
        log_push(&format!(":{}:{};", g::gtk_text_iter_get_line(&it), g::gtk_text_iter_get_line_index(&it)));
        (*app).set_last_focused(None);
    }
}

/// The log, the places opened first
fn logged() -> String {
    log_opened();
    log_str()
}

fn on_message(t: &lookin::core::app_types::Tab, message: &CStr) {
    let t = crate::support::editor::raw(t);
    // SAFETY: a live tab; a C string
    unsafe { on_message_c(t, message.as_ptr()) }
}

unsafe fn on_message_c(t: *mut EditorTab, message: *const c_char) {
    assert!(crate::support::editor::list_ptrs(&(*app()).editors).contains(&t));
    log_opened();
    log_push("message ");
    log_rooted(borrowed(message).unwrap());
    log_push(";");
}

fn on_found(t: *mut EditorTab, m: Option<&lookin::code::code_index::CodeMatch>, doc: Option<&CStr>, root: Option<&CStr>,
            data: usize) {
    assert!(t == tab());
    log_push(&format!("found {} ", data as i32));
    if let Some(m) = m {
        log_rooted(m.path.to_str().unwrap());
        let s = &m.symbol;
        log_push(&format!(":{} {} decl {}", s.line, s.name.to_str().unwrap(), s.declaration as i32));
    } else {
        log_push("nothing");
    }
    log_push(&format!(" doc {} root ", doc.map_or("-", |d| d.to_str().unwrap())));
    log_rooted(root.map_or("(null)", |r| r.to_str().unwrap()));
    log_push(";");
}

fn write_file(rel: &str, text: &str) {
    let p = PathBuf::from(project()).join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    set_contents(&p, text);
}

fn spin_until_logged(what: &str) {
    let until = Instant::now() + Duration::from_secs(10);
    // SAFETY: the default main context
    unsafe {
        while !log_str().contains(what) && Instant::now() < until {
            if glib::ffi::g_main_context_iteration(null_mut(), 0) == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        // what is queued as well
        for _ in 0..20 {
            while glib::ffi::g_main_context_iteration(null_mut(), 0) != 0 {}
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// The tab on rel, its text, the cursor at line:index; no language
/// server unless server
fn world_new(rel: &str, text: &str, line: i32, index: i32, server: bool) {
    fake_lsp::reset();
    fake_lsp::serve(if server { Some("c") } else { None });
    fake_lsp::caps("{\"positionEncoding\":\"utf-8\",\"definitionProvider\":true,\"declarationProvider\":true}");
    APP.set(app_new());
    let path = PathBuf::from(project()).join(rel);
    TAB.set(tab_on(path.to_str().unwrap(), text));
    cursor_at(line, index);
    log_clear();
    OPEN_FAILS.set(false);
}

fn cursor_at(line: i32, index: i32) {
    // SAFETY: the world's tab
    unsafe {
        let b = (*tab()).buffer.ptr();
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_line_index(b, &mut it, line, index);
        g::gtk_text_buffer_place_cursor(b, &it);
    }
}

fn free_tab(t: *mut EditorTab) {
    // SAFETY: a tab made by tab_on(), freed once
    unsafe {
        unref((*t).view.ptr());
        unref((*t).buffer.ptr());
        (*t).path.clear();
        (*t).name.clear();
        crate::support::editor::tab_free(t);
    }
}

fn world_free() {
    let app = app();
    // SAFETY: the world's app and its tabs
    unsafe {
        code_intel_shutdown(app_static(app));
        while glib::ffi::g_main_context_iteration(null_mut(), 0) != 0 {}
        for t in crate::support::editor::list_ptrs(&(*app).editors) {
            free_tab(t);
        }
        (*app).editors.borrow_mut().clear();
    }
    // app leaks: the navigation state has no free function
    log_clear();
}

fn set_path(rel: Option<&str>) {
    // SAFETY: the world's tab, its path NULL or g_malloc'd
    unsafe {
        (*tab()).path.set(lookin::glib::take(rel.map_or(null_mut(), |r| gstr(PathBuf::from(project()).join(r).to_str().unwrap()))).as_deref());
    }
}

fn buffer_text(text: &str) {
    // SAFETY: the world's tab
    set_text(unsafe { (*tab()).buffer.ptr() }, text);
}

fn is_code_of(t: *mut EditorTab) -> bool {
    code_nav_is_code(&crate::support::editor::tab_rc(t))
}

fn goto_definition(declaration: bool) -> bool {
    code_nav_goto_definition(app_static(app()), &crate::support::editor::tab_rc(tab()), declaration, Some(on_message))
}

fn goto_symbol(name: &str) -> bool {
    code_nav_goto_symbol(app_static(app()), &crate::support::editor::tab_rc(tab()), name.as_bytes(), false, Some(on_message))
}

fn is_code() {
    if no_display() {
        return;
    }
    world_new("src/main.c", MAIN_C, 0, 0, false);
    assert!(is_code_of(tab()));
    // SAFETY: a C string
    let ctags = !unsafe { glib::ffi::g_find_program_in_path(c"ctags".as_ptr()) }.is_null();
    // SAFETY: the world's tab
    unsafe {
        assert_eq!(code_nav_backend_label(&crate::support::editor::tab_rc(tab())).as_deref(), Some(if ctags { &b"ctags"[..] } else { &b"built-in index"[..] }));
        (*tab()).mode.set(EDITOR_MODE_ORGMODE);
        assert!(!is_code_of(tab()));
        assert!(code_nav_backend_label(&crate::support::editor::tab_rc(tab())).is_none());
        (*tab()).mode.set(EDITOR_MODE_NOTEPAD);
    }
    set_path(Some("run")); // no extension: the #! line
    buffer_text("echo hi\n");
    assert!(!is_code_of(tab()));
    buffer_text("#!/bin/sh\necho hi\n");
    assert!(is_code_of(tab()));
    set_path(Some("notes.txt"));
    buffer_text("notes\n");
    assert!(!is_code_of(tab()));
    set_path(None);
    assert!(!is_code_of(tab()));
    // Not code: said
    assert!(!goto_definition(false));
    assert_eq!(logged(), "message No code navigation for this file type;");
    world_free();
}

fn index() {
    if no_display() {
        return;
    }
    world_new("src/main.c", MAIN_C, 2, 18, false); // "list_count"
    assert!(goto_definition(false));
    spin_until_logged("message");
    // the declaration counted as well
    assert_eq!(logged(), "open <p>/src/list.c:3:4;message Definition of list_count (function): src/list.c:4, 1 of 2;");
    // The declaration
    log_clear();
    assert!(goto_definition(true));
    spin_until_logged("message");
    assert_eq!(logged(), "open <p>/src/list.h:1:4;message Declaration of list_count (function): src/list.h:2, 1 of 2;");
    // Several: the first, counted
    log_clear();
    assert!(goto_symbol("  helper\t"));
    spin_until_logged("message");
    assert!(log_str().ends_with(", 1 of 2;"));
    // A local: its first use in the scope
    log_clear();
    cursor_at(3, 6); // "local"
    assert!(goto_definition(false));
    spin_until_logged("message");
    assert_eq!(logged(), "open <p>/src/main.c:2:8;message No definition of local found: first use in this scope;");
    // Nothing
    log_clear();
    cursor_at(4, 12); // "missing"
    assert!(goto_definition(false));
    spin_until_logged("message");
    assert_eq!(logged(), "message No definition found for missing;");
    // The definition is the word itself
    log_clear();
    cursor_at(1, 5); // "main"
    assert!(goto_definition(false));
    spin_until_logged("message");
    assert_eq!(logged(), "message main is defined here (no other definition found);");
    // No identifier; no name typed
    log_clear();
    cursor_at(3, 10); // "+="
    assert!(!goto_definition(false));
    assert!(!goto_symbol("  "));
    assert_eq!(logged(), "message No identifier under the cursor;message Argument required: the name to look up;");
    // It cannot be opened (its tab closed first)
    log_clear();
    let list_path = cstr(&format!("{}/src/list.c", project()));
    // SAFETY: the world's app; the tab found removed from its list, freed
    unsafe {
        let list_tab = crate::support::editor::raw(editor_find_tab(app_static(app()), list_path.as_ptr()));
        assert!(!list_tab.is_null());
        crate::support::editor::list_remove(&(*app()).editors, list_tab);
        free_tab(list_tab);
    }
    OPEN_FAILS.set(true);
    assert!(goto_symbol("list_count"));
    spin_until_logged("message");
    assert_eq!(
        logged(),
        concat!(
            "refused <p>/src/list.c;message Definition of list_count is in src/list.c:4, ",
            "which cannot be opened in an editor tab;"
        )
    );
    world_free();
}

fn server() {
    if no_display() {
        return;
    }
    world_new("src/main.c", MAIN_C, 2, 20, true); // in "list_count"
    assert!(goto_definition(true));
    let id = server_asked(true, 0);
    assert_eq!(logged(), "server 2:16 1;");
    // The word itself is left out; the others counted
    log_clear();
    reply_locations(
        id,
        location("src/../src/main.c", 2, 26),
        Some(location("src/list.h", 1, 4)),
        Some(location("src/list.c", 3, 4)),
    );
    assert_eq!(logged(), "open <p>/src/list.h:1:4;message Declaration of list_count: src/list.h:2, 1 of 2 (clangd);");
    // Only the word itself: the index looks
    log_clear();
    assert!(goto_definition(false));
    reply_locations(server_asked(false, 0), location("src/main.c", 2, 16), None, None);
    spin_until_logged("message");
    assert_eq!(
        logged(),
        "server 2:16 0;open <p>/src/list.c:3:4;message Definition of list_count (function): src/list.c:4, 1 of 2;"
    );
    // A stale answer is dropped
    log_clear();
    assert!(goto_definition(false));
    let stale = server_asked(false, 1);
    assert!(goto_definition(false));
    let id = server_asked(false, 2);
    reply_locations(stale, location("src/list.c", 3, 4), None, None);
    assert_eq!(logged(), "server 2:16 0;server 2:16 0;");
    // Outside the project; cannot be opened
    OPEN_FAILS.set(true);
    reply_locations(
        id,
        "{\"uri\":\"file:///nonexistent/stdio.h\",\"range\":{\"start\":{\"line\":9,\"character\":0},\"end\":{\"line\":9,\"character\":0}}}"
            .to_string(),
        Some(location("src/list.c", 3, 4)),
        None,
    );
    assert_eq!(
        logged(),
        concat!(
            "server 2:16 0;server 2:16 0;message Definition of ",
            "list_count is in /nonexistent/stdio.h:10, which cannot be opened in an editor tab;"
        )
    );
    world_free();
}

fn nav_find(name: &str, with_found: bool, data: usize) -> bool {
    let func: Option<CodeNavFoundFunc> = with_found.then(|| -> CodeNavFoundFunc {
        Box::new(move |_a, t, m, doc, root| on_found(crate::support::editor::raw(t), m, doc, root, data))
    });
    code_nav_find(app_static(app()), &crate::support::editor::tab_rc(tab()), name.as_bytes(), func)
}

fn find() {
    if no_display() {
        return;
    }
    world_new("src/main.c", MAIN_C, 0, 0, false);
    assert!(nav_find("list_count", true, 1));
    spin_until_logged("found");
    assert_eq!(logged(), "found 1 <p>/src/list.c:3 list_count decl 0 doc Counts the nodes. root <p>;");
    // A newer lookup replaces the first
    log_clear();
    assert!(nav_find("list_count", true, 2));
    assert!(nav_find("nothing_here", true, 3));
    spin_until_logged("found");
    assert_eq!(logged(), "found 3 nothing doc - root <p>;");
    // An edited buffer is searched as edited
    log_clear();
    buffer_text("int list_count(void) { return 0; }\n");
    assert!(nav_find("list_count", true, 4));
    spin_until_logged("found");
    assert_eq!(logged(), "found 4 <p>/src/main.c:0 list_count decl 0 doc - root <p>;");
    // Not code; no function
    set_path(Some("notes.txt"));
    assert!(!nav_find("list_count", true, 0));
    assert!(!nav_find("list_count", false, 0));
    world_free();
}

fn back() -> bool {
    code_nav_back(app_static(app()), &crate::support::editor::tab_rc(tab()), Some(on_message))
}

fn forward() -> bool {
    code_nav_forward(app_static(app()), &crate::support::editor::tab_rc(tab()), Some(on_message))
}

fn remember(path: &str, line: i32, index: i32) {
    code_nav_remember(app_static(app()), path.as_bytes(), line, index);
}

fn history() {
    if no_display() {
        return;
    }
    world_new("src/main.c", MAIN_C, 1, 4, false);
    assert!(!back());
    assert!(!forward());
    assert_eq!(logged(), "message No previous location;message No next location;");
    // Two jumps, from main.c:1:4 then gone.c:5:0
    log_clear();
    let list = format!("{}/src/list.c", project());
    // SAFETY: the world's app and tab, a C string
    unsafe {
        let list_tab = crate::support::editor::raw(code_nav_jump(app_static(app()), Some(&crate::support::editor::tab_rc(tab())), list.as_bytes(), 3, 4));
        assert!(!list_tab.is_null());
        assert_eq!(crate::support::text(&(*list_tab).path).as_deref(), Some(list.as_str()));
        remember("/nonexistent/gone.c", 5, 0);
        cursor_at(4, 2);
        assert!(crate::support::editor::raw(code_nav_jump(app_static(app()), Some(&crate::support::editor::tab_rc(tab())), b"", 3, 4)).is_null());
    }
    assert_eq!(logged(), "open <p>/src/list.c:3:4;");
    // Back: gone.c cannot be opened, forgotten; then main.c; then nothing
    log_clear();
    OPEN_FAILS.set(true);
    assert!(back());
    assert_eq!(logged(), "open <p>/src/main.c:1:4;message Back to main.c:2;");
    assert!(!back());
    assert_eq!(logged(), "open <p>/src/main.c:1:4;message Back to main.c:2;message No previous location;");
    cursor_at(4, 2);
    OPEN_FAILS.set(false);
    log_clear();
    remember("/nonexistent/gone.c", 5, 0);
    remember(&list, 7, 1);
    assert!(back());
    assert_eq!(logged(), "open <p>/src/list.c:7:1;message Back to list.c:8;");
    log_clear();
    assert!(forward());
    assert_eq!(logged(), "open <p>/src/main.c:4:2;message Forward to main.c:5;");
    world_free();
}
