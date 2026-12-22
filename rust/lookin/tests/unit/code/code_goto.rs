//! code_goto, with the real code_intel and a fake language server
//! (support::fake_lsp), the real editor_open_at() (the files opened as tabs
//! made by hand by the editor's open hook, the tab focused and its cursor
//! recorded) and the real References tab (the implementations list): a
//! file without code navigation, no word under the cursor, no server; one
//! implementation is jumped to and named (path relative to the project,
//! the server named) in the destination tab; several are listed, the word
//! itself left out; a type definition among several goes to the first; a
//! failed answer is said; a stale answer is ignored.

use crate::support::app::{app_new, gstr};
use crate::support::display::no_display;
use crate::support::text::{iter_at_line, set_text};
use crate::support::widget_tree::{is_type, sink, unref};
use crate::support::{borrowed, fake_lsp, set_contents, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::code::code_goto::code_goto_implementation;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor::editor_set_open_hook;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, CStr};
use std::path::PathBuf;
use std::ptr::null_mut;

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
    static THE_APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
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
    // SAFETY: a hook of the editor's signature
    unsafe { editor_set_open_hook(Some(on_open)) };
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
unsafe extern "C" fn on_open(app: *mut AppData, name: *const c_char, full: *const c_char, _dedicated: glib::ffi::gboolean)
                             -> glib::ffi::gboolean {
    let t = crate::support::editor::tab_new(app, None);
    (*t).name.set(lookin::glib::take(glib::ffi::g_strdup(name)).as_deref());
    (*t).path.set(lookin::glib::take(glib::ffi::g_strdup(full)).as_deref());
    let text = std::fs::read_to_string(borrowed(full).unwrap()).expect("the file read");
    (*t).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
    set_text((*t).buffer.ptr(), &text);
    (*t).view.set_ptr(sink(g::gtk_text_view_new_with_buffer((*t).buffer.ptr())));
    (*app).editors = glib::ffi::g_list_append((*app).editors.cast(), t.cast()).cast();
    1
}

/// The place jumped to: the tab editor_open_at() focused, its cursor
fn log_jump() {
    let app = THE_APP.get();
    // SAFETY: the world's app, its focused tab
    unsafe {
        let t = if app.is_null() { null_mut() } else { (*app).last_focused_editor };
        if t.is_null() {
            return;
        }
        let mut it = crate::support::text::iter();
        g::gtk_text_buffer_get_iter_at_mark((*t).buffer.ptr(), &mut it, g::gtk_text_buffer_get_insert((*t).buffer.ptr()));
        log_push("jump ");
        log_path(crate::support::text(&(*t).path).as_deref().unwrap());
        log_push(&format!(":{}:{};", g::gtk_text_iter_get_line(&it), g::gtk_text_iter_get_line_index(&it)));
        (*app).last_focused_editor = null_mut();
    }
}

/// The list view under w
fn find_list(w: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a live widget tree
    unsafe {
        if is_type(w, g::gtk_list_view_get_type()) {
            return w;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = find_list(c);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

/// The text of the visible labels under w, '|' after each
fn labels(s: &mut String, w: *mut GtkWidget) {
    // SAFETY: a live widget tree
    unsafe {
        if is_type(w, g::gtk_label_get_type()) && g::gtk_widget_get_visible(w) != 0 {
            s.push_str(borrowed(g::gtk_label_get_text(w.cast())).unwrap_or(""));
            s.push('|');
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            labels(s, c);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

fn on_message(tab: *mut EditorTab, message: &CStr) {
    // SAFETY: a live tab; a C string
    unsafe { on_message_c(tab, message.as_ptr()) }
}

unsafe fn on_message_c(tab: *mut EditorTab, message: *const c_char) {
    log_jump();
    log_push(&format!("message {}: {};", crate::support::text(&(*tab).name).as_deref().unwrap(), borrowed(message).unwrap()));
}

struct World {
    app: *mut AppData,
    tab: *mut EditorTab,
}

fn world_new(name: &str, text: &str, line: i32, offset: i32) -> World {
    let app = app_new();
    THE_APP.set(app);
    let path = PathBuf::from(project()).join(name);
    // SAFETY: a zeroed EditorTab, GTK started
    unsafe {
        let tab = crate::support::editor::tab_new(std::ptr::null_mut(), Some(path.to_str().unwrap()));
        (*tab).name.set(lookin::glib::take(gstr(name)).as_deref());
        (*tab).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        set_text((*tab).buffer.ptr(), text);
        let it = iter_at_line((*tab).buffer.ptr(), line, offset);
        g::gtk_text_buffer_place_cursor((*tab).buffer.ptr(), &it);
        log_clear();
        (*app).editors = glib::ffi::g_list_append(null_mut(), tab.cast()).cast();
        fake_lsp::reset();
        fake_lsp::caps("{\"positionEncoding\":\"utf-8\",\"implementationProvider\":true,\"typeDefinitionProvider\":true}");
        World { app, tab }
    }
}

fn world_free(w: World) {
    // SAFETY: the world's objects and the tabs opened, freed once
    unsafe {
        code_intel_shutdown(w.app);
        while glib::ffi::g_main_context_iteration(null_mut(), 0) != 0 {}
        let mut l = (*w.app).editors as *mut glib::ffi::GList;
        while !l.is_null() {
            let t = (*l).data as *mut EditorTab;
            if !(*t).view.ptr().is_null() {
                unref((*t).view.ptr());
            }
            unref((*t).buffer.ptr());
            (*t).path.clear();
            (*t).name.clear();
            crate::support::editor::tab_free(t);
            l = (*l).next;
        }
        glib::ffi::g_list_free((*w.app).editors.cast());
        THE_APP.set(null_mut());
    }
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
    code_goto_implementation(w.app, w.tab, type_def, Some(on_message))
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
    fake_lsp::ready(w.app, w.tab);
    assert!(goto(&w, true));
    assert_eq!(log(), "message main.c: No language server gives type definitions for this file;");
    // SAFETY: no app
    assert!(!code_goto_implementation(null_mut(), w.tab, true, Some(on_message)));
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
    // SAFETY: the world's app
    unsafe { (*w.app).notebook.set_ptr(sink(g::gtk_notebook_new())) };
    answer(
        IMPL,
        0,
        Some(&format!("[{},{},{}]", loc("@P/main.c", 1, 21), loc("@P/a.c", 3, 0), loc("@P/b.c", 5, 2))),
        true,
    );
    assert_eq!(log(), "message main.c: 2 implementations of shape_area (References tab);");
    // SAFETY: the world's app and its References page
    unsafe {
        assert!(!(*w.app).refs_page.ptr().is_null());
        let mut shown = String::new();
        labels(&mut shown, (*w.app).refs_page.ptr());
        assert_eq!(shown, "Implementations of shape_area: 2 in 2 files (clangd; Enter opens)|");
        let list = find_list((*w.app).refs_page.ptr());
        assert_eq!(gtk4::gio::ffi::g_list_model_get_n_items(g::gtk_list_view_get_model(list.cast()).cast()), 4);
        unref((*w.app).notebook.ptr());
        (*w.app).notebook.clear();
    }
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
