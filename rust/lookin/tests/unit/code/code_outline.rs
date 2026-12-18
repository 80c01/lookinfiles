//! code_outline, with the real code_intel and a fake language server
//! (support::fake_lsp): without a server the built-in scanner answers,
//! sorted, on the UI thread; a Markdown file gets its headings without
//! asking the server; a server's symbols are the outline, named by the
//! server; a server with no symbols leaves it to the scanner, as does one
//! too slow (its late answer dropped); a cancelled request or a closed tab
//! gets no answer; data is destroyed once, also for a file without an
//! outline.

use crate::support::app::{app_new, gstr};
use crate::support::display::no_display;
use crate::support::text::set_text;
use crate::support::{borrowed, fake_lsp, setenv, tmp_dir, Suite};
use glib::ffi::gpointer;
use gtk4::ffi as g;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::code::code_outline::{code_outline_collect, code_outline_supported};
use lookin::code::code_outline_tree::CodeOutlineEntry;
use lookin::core::app_types::{AppData, EditorTab};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_void, CStr};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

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

unsafe extern "C" fn on_outline(_app: *mut AppData, _tab: *mut EditorTab, entries: *mut glib::ffi::GPtrArray,
                                source: *const c_char, data: *mut c_void) {
    assert_eq!(CStr::from_ptr(data as *const c_char), DATA);
    let mut s = format!("{}:", borrowed(source).unwrap());
    let n = (*entries).len as usize;
    for i in 0..n {
        let e = &*(*(*entries).pdata.add(i) as *const CodeOutlineEntry);
        s.push_str(&format!(" {}@{}", borrowed(e.name).unwrap(), e.line));
        if e.level > 0 {
            s.push_str(&format!("/h{}", e.level));
        }
        if let Some(c) = borrowed(e.container) {
            s.push_str(&format!("<{c}"));
        }
    }
    s.push(';');
    ANSWERS.with_borrow_mut(|a| a.push_str(&s));
}

unsafe extern "C" fn on_destroy(data: gpointer) {
    assert_eq!(CStr::from_ptr(data as *const c_char), DATA);
    DESTROYED.set(DESTROYED.get() + 1);
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        // SAFETY: the default main context
        if unsafe { glib::ffi::g_main_context_iteration(null_mut(), 0) } == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

struct World {
    app: *mut AppData,
    tab: *mut EditorTab,
}

/// A tab on name in the project; the fake server serves C when SERVER_ON
fn world_new(name: &str, text: &str) -> World {
    fake_lsp::reset();
    fake_lsp::serve(if SERVER_ON.get() { Some("c") } else { None });
    fake_lsp::caps("{\"positionEncoding\":\"utf-8\",\"documentSymbolProvider\":true}");
    let app = app_new();
    let path = PROJECT.with_borrow(|p| p.join(name));
    // SAFETY: a zeroed EditorTab, GTK started
    unsafe {
        let tab = glib::ffi::g_malloc0(std::mem::size_of::<EditorTab>()) as *mut EditorTab;
        (*tab).path = gstr(path.to_str().unwrap());
        (*tab).name = gstr(name);
        (*tab).buffer = g::gtk_text_buffer_new(null_mut());
        set_text((*tab).buffer, text);
        (*app).editors = glib::ffi::g_list_append(null_mut(), tab.cast()).cast();
        ANSWERS.with_borrow_mut(String::clear);
        DESTROYED.set(0);
        World { app, tab }
    }
}

fn world_free(w: World) {
    // SAFETY: the world's objects, freed once
    unsafe {
        code_intel_shutdown(w.app);
        glib::ffi::g_list_free((*w.app).editors.cast());
        glib::gobject_ffi::g_object_unref((*w.tab).buffer.cast());
        glib::ffi::g_free((*w.tab).path.cast());
        glib::ffi::g_free((*w.tab).name.cast());
        glib::ffi::g_free(w.tab.cast());
        glib::ffi::g_free(w.app.cast());
    }
}

fn collect(w: &World, cancellable: *mut gtk4::gio::ffi::GCancellable) {
    // SAFETY: the world's app and tab; DATA is static
    unsafe {
        code_outline_collect(w.app, w.tab, cancellable.cast(), Some(on_outline), DATA.as_ptr() as *mut c_void, Some(on_destroy));
    }
}

fn supported(tab: *mut EditorTab) -> bool {
    // SAFETY: NULL or the world's tab
    unsafe { code_outline_supported(tab) != 0 }
}

const C_TEXT: &str = "int b(void) {\n}\n#define MAX 3\nint a(void) {\n}\n";

fn scanner() {
    if no_display() {
        return;
    }
    SERVER_ON.set(false);
    let w = world_new("x.c", C_TEXT);
    assert!(supported(w.tab));
    collect(&w, null_mut());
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
    assert!(supported(w.tab));
    collect(&w, null_mut());
    spin(100);
    assert_eq!(answers(), "Markdown headings: One@0/h1 Two@5/h2;");
    assert_eq!(fake_lsp::count(SYMBOLS), 0);
    assert_eq!(DESTROYED.get(), 1);
    world_free(w);
}

/// The server's symbols (JSON)
fn symbols(w: &World) -> String {
    const S: [(&str, Option<&str>, i32); 3] = [("run", Some("Tool"), 4), ("Tool", None, 1), ("main", None, 9)];
    // SAFETY: the world's tab
    let path = unsafe { borrowed((*w.tab).path).unwrap() };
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
    fake_lsp::ready(w.app, w.tab); // a server slow to start would miss the wait
    collect(&w, null_mut());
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
    fake_lsp::ready(w.app, w.tab);
    collect(&w, null_mut());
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
    collect(&w, null_mut());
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
    // SAFETY: the world's app; a cancellable made and freed here
    unsafe {
        let c = gtk4::gio::ffi::g_cancellable_new();
        collect(&w, c);
        gtk4::gio::ffi::g_cancellable_cancel(c);
        spin(100);
        assert_eq!(answers(), "");
        assert_eq!(DESTROYED.get(), 1);
        glib::gobject_ffi::g_object_unref(c.cast());
        // A tab closed while the scanner runs: no answer either
        collect(&w, null_mut());
        glib::ffi::g_list_free((*w.app).editors.cast());
        (*w.app).editors = null_mut();
        spin(100);
        assert_eq!(answers(), "");
        assert_eq!(DESTROYED.get(), 2);
        // Open in another workspace: it answers
        (*w.app).num_workspaces = 2;
        (*w.app).current_ws = 0;
        (&mut (*w.app).workspaces)[1].editors = glib::ffi::g_list_append(null_mut(), w.tab.cast()).cast();
        collect(&w, null_mut());
        spin(100);
        assert_eq!(answers(), "built-in scanner: b@0 MAX@2 a@3;");
        glib::ffi::g_list_free((&(*w.app).workspaces)[1].editors.cast());
    }
    world_free(w);
}

fn unsupported() {
    if no_display() {
        return;
    }
    SERVER_ON.set(true);
    let w = world_new("notes.txt", "# not markdown\n");
    assert!(!supported(w.tab));
    assert!(!supported(null_mut()));
    collect(&w, null_mut());
    assert_eq!(DESTROYED.get(), 1);
    // SAFETY: no app; DATA is static
    unsafe {
        code_outline_collect(null_mut(), w.tab, null_mut(), Some(on_outline), DATA.as_ptr() as *mut c_void, Some(on_destroy));
    }
    assert_eq!(DESTROYED.get(), 2);
    spin(50);
    assert_eq!(answers(), "");
    assert_eq!(fake_lsp::count("initialize"), 0);
    world_free(w);
}
