//! code_actions, with the real code_intel and a fake language server
//! (support::fake_lsp), edits applied for real: the indentation guessed
//! from the buffer; formatting refused without a server, a range sent for a
//! selection (the whole file when the server formats whole files only), the
//! edits applied with the cursor kept on its line, "formatted already", a
//! failure; the actions listed in a popover (number, title, kind; disabled
//! dimmed, last), a number key applies one (its edit, then its command), a
//! disabled one says why, one without edit is resolved first; no actions.

use lookin::core::app_types::app_static;
use crate::support::app::{app_new, gstr};
use crate::support::display::no_display;
use crate::support::text::{iter, iter_at_line, set_text, text};
use crate::support::widget_tree::{has_class, is_type, unref};
use crate::support::{borrowed, fake_lsp, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use lookin::code::code_actions::*;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::core::app_types::{AppData, EditorTab};
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_char, c_uint};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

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

fn on_message(tab: &lookin::core::app_types::Tab, message: &CStr) {
    let tab = crate::support::editor::raw(tab);
    // SAFETY: a live tab; a C string
    unsafe { on_message_c(tab, message.as_ptr()) }
}

unsafe fn on_message_c(tab: *mut EditorTab, message: *const c_char) {
    let s = format!("message {}: {};", crate::support::text(&(*tab).name).as_deref().unwrap(), borrowed(message).unwrap());
    LOG.with_borrow_mut(|l| l.push_str(&s));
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
    win: *mut GtkWidget,
}

fn world_new(content: &str) -> World {
    let app = app_new();
    let path = PROJECT.with_borrow(|p| p.join("main.c"));
    // SAFETY: a zeroed EditorTab, GTK started
    unsafe {
        let tab = crate::support::editor::tab_new(std::ptr::null_mut(), None);
        (*tab).name.set(lookin::glib::take(gstr("main.c")).as_deref());
        (*tab).path.set(lookin::glib::take(gstr(path.to_str().unwrap())).as_deref());
        (*tab).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        set_text((*tab).buffer.ptr(), content);
        (*tab).view.set_ptr(g::gtk_text_view_new_with_buffer((*tab).buffer.ptr()));
        (*tab).container.set_ptr(g::gtk_overlay_new());
        g::gtk_overlay_set_child((*tab).container.ptr().cast(), (*tab).view.ptr());
        crate::support::editor::list_set(&(*app).editors, &[tab]);
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 600, 400);
        g::gtk_window_set_child(win.cast(), (*tab).container.ptr());
        g::gtk_window_present(win.cast());
        spin(50);
        log_clear();
        fake_lsp::reset();
        fake_lsp::caps(CAPS_ALL);
        fake_lsp::ready(app, tab);
        World { app, tab, win }
    }
}

/// The server restarted with capabilities caps
fn restart(w: &World, caps: &str) {
    code_intel_shutdown(app_static(w.app));
    fake_lsp::reset();
    fake_lsp::caps(caps);
    fake_lsp::ready(w.app, w.tab);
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
    // SAFETY: the world's objects, freed once
    unsafe {
        code_intel_shutdown(app_static(w.app));
        g::gtk_window_destroy(w.win.cast());
        spin(30);
        (*w.app).editors.borrow_mut().clear();
        (*w.tab).name.clear();
        (*w.tab).path.clear();
        unref((*w.tab).buffer.ptr());
        crate::support::editor::tab_free(w.tab);
    }
}

fn buffer(w: &World) -> *mut g::GtkTextBuffer {
    // SAFETY: the world's tab
    unsafe { (*w.tab).buffer.ptr() }
}

fn place(w: &World, line: i32, offset: i32) {
    let it = iter_at_line(buffer(w), line, offset);
    // SAFETY: the world's buffer, its iterator
    unsafe { g::gtk_text_buffer_place_cursor(buffer(w), &it) };
}

fn fmt(w: &World, whole: bool) {
    code_actions_format(app_static(w.app), &crate::support::editor::tab_rc(w.tab), whole, Some(on_message));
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
    let (a, b) = (iter_at_line(buffer(&w), 0, 0), iter_at_line(buffer(&w), 1, 0));
    // SAFETY: the world's buffer, its iterators
    unsafe { g::gtk_text_buffer_select_range(buffer(&w), &a, &b) };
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
    place(&w, 1, 5);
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
    assert_eq!(text(buffer(&w)), "int x;\ny;\n");
    let mut cur = iter();
    // SAFETY: the world's buffer
    unsafe {
        g::gtk_text_buffer_get_iter_at_mark(buffer(&w), &mut cur, g::gtk_text_buffer_get_insert(buffer(&w)));
        assert_eq!(g::gtk_text_iter_get_line(&cur), 1);
        assert_eq!(g::gtk_text_iter_get_line_offset(&cur), 2); // the end of the shorter line
    }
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

fn popover_of(w: &World) -> *mut GtkWidget {
    // SAFETY: the world's container
    unsafe {
        let mut c = g::gtk_widget_get_first_child((*w.tab).container.ptr());
        while !c.is_null() {
            if is_type(c, g::gtk_popover_get_type()) && g::gtk_widget_get_visible(c) != 0 {
                return c;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn press(popover: *mut GtkWidget, keyval: u32) -> bool {
    let mut handled: glib::ffi::gboolean = 0;
    // SAFETY: the popover's controllers; "key-pressed" takes (guint,
    // guint, GdkModifierType) and returns a gboolean
    unsafe {
        let list = g::gtk_widget_observe_controllers(popover);
        let mut i = 0;
        while i < gtk4::gio::ffi::g_list_model_get_n_items(list) && handled == 0 {
            let c = gtk4::gio::ffi::g_list_model_get_item(list, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                glib::gobject_ffi::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0u32, 0u32, &mut handled);
            }
            glib::gobject_ffi::g_object_unref(c.cast());
            i += 1;
        }
        glib::gobject_ffi::g_object_unref(list.cast());
    }
    handled != 0
}

/// The labels of the popover's rows: "1 Fix quickfix|2 ..."
fn rows_of(popover: *mut GtkWidget) -> String {
    let mut s = String::new();
    // SAFETY: the popover's buttons and their labels
    unsafe {
        let bx = g::gtk_popover_get_child(popover.cast());
        let mut btn = g::gtk_widget_get_first_child(bx);
        while !btn.is_null() {
            if !s.is_empty() {
                s.push('|');
            }
            let row = g::gtk_button_get_child(btn.cast());
            let mut l = g::gtk_widget_get_first_child(row);
            while !l.is_null() {
                if l != g::gtk_widget_get_first_child(row) {
                    s.push(' ');
                }
                s.push_str(borrowed(g::gtk_label_get_text(l.cast())).unwrap_or(""));
                l = g::gtk_widget_get_next_sibling(l);
            }
            if has_class(btn, "dim-label") {
                s.push_str(" (dim)");
            }
            btn = g::gtk_widget_get_next_sibling(btn);
        }
    }
    s
}

/// The popover of the actions the server answers (JSON)
fn show_actions(w: &World, actions: &str) {
    // The log may still hold an earlier case's messages: wait for a new one
    // (the C waited for any, and pressed on no popover when the answer was
    // slow under load)
    let before = log().len();
    code_actions_show(app_static(w.app), &crate::support::editor::tab_rc(w.tab), Some(on_message));
    let n = N_ACTIONS.get();
    N_ACTIONS.set(n + 1);
    answer(ACTIONS, n, Some(actions), &[&format!("\"start\":{},\"end\":{}", pos(0, 4), pos(0, 4))]);
    fake_lsp::spin_until(|| !popover_of(w).is_null() || log().len() != before);
    spin(50);
}

fn actions() {
    if no_display() {
        return;
    }
    let w = world_new("int x;\n");
    N_ACTIONS.set(0);
    place(&w, 0, 4);
    show_actions(&w, ACTIONS_JSON);
    assert_eq!(log(), "");
    let p = popover_of(&w);
    assert!(!p.is_null());
    assert_eq!(rows_of(p), "1 Fix quickfix|2 Organize|3 Extract refactor.extract (dim)"); // disabled last
    // 1: its edit, then its command
    log_clear();
    assert!(press(p, gdk::GDK_KEY_1 as u32));
    assert_eq!(log(), "message main.c: Applied: Fix;");
    let (_, params) = fake_lsp::wait(EXECUTE, 0);
    assert!(params.contains("\"command\":\"apply.fix\""));
    spin(50);
    assert!(popover_of(&w).is_null());
    // 3: disabled
    show_actions(&w, ACTIONS_JSON);
    let p = popover_of(&w);
    log_clear();
    assert!(press(p, gdk::GDK_KEY_KP_3 as u32));
    assert_eq!(log(), "message main.c: Not available: No selection;");
    spin(50);
    // 2: resolved first; some files failed
    show_actions(&w, ACTIONS_JSON);
    let p = popover_of(&w);
    log_clear();
    assert!(!press(p, gdk::GDK_KEY_a as u32));
    assert!(press(p, gdk::GDK_KEY_2 as u32));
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
    let p = popover_of(&w);
    press(p, gdk::GDK_KEY_2 as u32);
    log_clear();
    answer(RESOLVE, 1, None, &[]);
    fake_lsp::spin_until(|| !log().is_empty());
    assert_eq!(log(), "message main.c: The language server gave no change for this action;");
    spin(50);
    // None
    log_clear();
    show_actions(&w, "[]");
    assert_eq!(log(), "message main.c: No code actions here;");
    assert!(popover_of(&w).is_null());
    // No server
    restart(&w, "{\"documentFormattingProvider\":true,\"documentRangeFormattingProvider\":true}");
    log_clear();
    code_actions_show(app_static(w.app), &crate::support::editor::tab_rc(w.tab), Some(on_message));
    assert_eq!(log(), "message main.c: Code actions require a running language server;");
    world_free(w);
}
