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

use lookin::core::app_types::app_static;
use crate::support::app::{app_new, gstr};
use crate::support::display::{no_display, window};
use crate::support::text::{insert_at_cursor, place_cursor, set_text, text};
use crate::support::widget_tree::{is_type, sink, unref};
use crate::support::{borrowed, cstr, fake_lsp, set_contents, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use lookin::code::code_diag::{code_diag_forget, code_diag_shutdown, code_diag_store};
use lookin::code::code_help::*;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::code::lsp_protocol::LspDiagnostic;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, CStr};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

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

fn on_message(_tab: &lookin::core::app_types::Tab, message: &CStr) {
    // SAFETY: a live tab; a C string
    unsafe { on_message_c(crate::support::editor::raw(_tab), message.as_ptr()) }
}

unsafe fn on_message_c(_tab: *mut EditorTab, message: *const c_char) {
    let m = borrowed(message).unwrap();
    LOG.with_borrow_mut(|l| l.push_str(&format!("message {m};")));
}

struct World {
    app: *mut AppData,
    tab: *mut EditorTab,
    win: *mut GtkWidget,
}

fn world_new(name: &str, content: &str) -> World {
    let app = app_new();
    let path = PROJECT.with_borrow(|p| p.join(name));
    // SAFETY: a zeroed EditorTab, GTK started
    unsafe {
        let tab = crate::support::editor::tab_new(std::ptr::null_mut(), None);
        (*tab).name.set(lookin::glib::take(gstr(name)).as_deref());
        (*tab).path.set(lookin::glib::take(gstr(path.to_str().unwrap())).as_deref());
        (*tab).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        set_text((*tab).buffer.ptr(), content);
        (*tab).view.set_ptr(sink(g::gtk_text_view_new_with_buffer((*tab).buffer.ptr())));
        (*tab).container.set_ptr(g::gtk_overlay_new());
        g::gtk_overlay_set_child((*tab).container.ptr().cast(), (*tab).view.ptr());
        crate::support::editor::list_set(&(*app).editors, &[tab]);
        let win = window((*tab).container.ptr());
        g::gtk_widget_grab_focus((*tab).view.ptr());
        let until = Instant::now() + Duration::from_secs(2);
        while g::gtk_widget_has_focus((*tab).view.ptr()) == 0 && Instant::now() < until {
            g::gtk_window_present(win.cast());
            glib::ffi::g_main_context_iteration(null_mut(), 0);
        }
        log_clear();
        fake_lsp::reset();
        fake_lsp::caps(CAPS_ALL);
        code_help_attach(app_static(app), &crate::support::editor::tab_rc(tab), Some(on_message));
        World { app, tab, win }
    }
}

/// A problem over the whole first line (code_diag, the real one), or none
fn set_diag(w: &World, severity: c_int, message: Option<&str>) {
    // SAFETY: the world's app and tab; the array handed over
    unsafe {
        let Some(message) = message else {
            code_diag_forget(app_static(w.app), CStr::from_ptr((*w.tab).path.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr)).to_bytes());
            return;
        };
        let d = LspDiagnostic { end_column: 40, severity, message: cstr(message), ..Default::default() };
        let buffer: gtk4::TextBuffer = glib::translate::from_glib_none((*w.tab).buffer.ptr());
        code_diag_store(app_static(w.app), CStr::from_ptr((*w.tab).path.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr)).to_bytes(), Some(&buffer), vec![d]);
    }
}

fn world_free(w: World) {
    // SAFETY: the world's objects, freed once
    unsafe {
        code_intel_shutdown(app_static(w.app));
        code_diag_shutdown(app_static(w.app));
        code_help_detach(&crate::support::editor::tab_rc(w.tab));
        g::gtk_window_destroy(w.win.cast());
        (*w.app).editors.borrow_mut().clear();
        unref((*w.tab).view.ptr());
        unref((*w.tab).buffer.ptr());
        // tab and app leak: the view's data may still point at them
    }
}

fn buffer(w: &World) -> *mut g::GtkTextBuffer {
    // SAFETY: the world's tab
    unsafe { (*w.tab).buffer.ptr() }
}

fn cursor_at(w: &World, offset: i32) {
    place_cursor(buffer(w), offset);
}

fn popover_of(w: &World) -> *mut GtkWidget {
    // SAFETY: the world's container
    unsafe {
        let mut c = g::gtk_widget_get_first_child((*w.tab).container.ptr());
        while !c.is_null() {
            if is_type(c, g::gtk_popover_get_type()) {
                return c;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn shown(w: &World) -> bool {
    let p = popover_of(w);
    // SAFETY: a live popover
    !p.is_null() && unsafe { g::gtk_widget_get_visible(p) } != 0
}

/// The card's text
fn card(w: &World) -> String {
    // SAFETY: the popover's scrolled window and text view
    unsafe {
        let scroll = g::gtk_popover_get_child(popover_of(w).cast());
        let mut t = g::gtk_scrolled_window_get_child(scroll.cast());
        if is_type(t, g::gtk_viewport_get_type()) {
            t = g::gtk_viewport_get_child(t.cast());
        }
        text(g::gtk_text_view_get_buffer(t.cast()))
    }
}

const CODE: &str = "int add(int a, int b);\nint main(void) {\n    return add(1, 2);\n}\n";

/// Waits for the index (the real code_nav_find(), in a worker) to answer:
/// the card shown or a message said
fn wait_index(w: &World) {
    let until = Instant::now() + Duration::from_secs(10);
    while !shown(w) && !log().contains("message") && Instant::now() < until {
        crate::support::iterate(false);
    }
}

fn show(w: &World) {
    code_help_show(app_static(w.app), &crate::support::editor::tab_rc(w.tab));
}

fn sig(w: &World) {
    code_help_signature(app_static(w.app), &crate::support::editor::tab_rc(w.tab));
}

fn on_key(w: &World, keyval: u32) {
    code_help_on_key(&crate::support::editor::tab_rc(w.tab), keyval as c_uint);
}

fn help() {
    if no_display() {
        return;
    }
    let w = world_new("main.c", CODE);
    cursor_at(&w, 5); // "add"
    show(&w);
    assert_eq!(log(), "");
    assert!(!shown(&w));
    answer(HOVER, 0, 0, 4, Some(&markdown("# Adds\\ntwo *numbers*")));
    assert!(shown(&w));
    assert_eq!(card(&w), "Adds two numbers"); // the heading as a bold line of the paragraph
    // Escape hides; a modifier does not
    on_key(&w, gdk::GDK_KEY_Shift_L as u32);
    assert!(shown(&w));
    on_key(&w, gdk::GDK_KEY_Escape as u32);
    assert!(!shown(&w));
    // "#" without a space is no heading
    log_clear();
    show(&w);
    answer(HOVER, 1, 0, 4, Some(&markdown("#include it")));
    assert_eq!(card(&w), "#include it");
    on_key(&w, gdk::GDK_KEY_Escape as u32);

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
    on_key(&w, gdk::GDK_KEY_Escape as u32);
    set_text(buffer(&w), "int x = sub(1);\n");
    cursor_at(&w, 9); // "sub"
    log_clear();
    show(&w);
    answer(HOVER, 3, 0, 8, None);
    wait_index(&w);
    assert_eq!(log(), "message No information found for sub;");
    set_text(buffer(&w), CODE);
    cursor_at(&w, 5);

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
    cursor_at(&w, 14); // the space after ","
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
    code_intel_shutdown(app_static(w.app));
    fake_lsp::reset();
    fake_lsp::caps(caps);
    fake_lsp::ready(w.app, w.tab);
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
    cursor_at(&w, 58); // after "add(1, "
    sig(&w);
    answer(SIGNATURE, 0, 2, 18, Some(SIG));
    assert!(shown(&w));
    assert_eq!(card(&w), "int add(int a, int b)  (1 of 2)");

    // Emacs: a message, the parameter in brackets
    // SAFETY: the world's tab
    unsafe { (*w.tab).mode.set(EDITOR_MODE_EMACS) };
    log_clear();
    sig(&w);
    answer(SIGNATURE, 1, 2, 18, Some(SIG));
    assert_eq!(log(), "message int add(int a, [int b]);");
    // SAFETY: the world's tab
    unsafe { (*w.tab).mode.set(EDITOR_MODE_NOTEPAD) };

    // No server: the index's signature, the argument in bold
    on_key(&w, gdk::GDK_KEY_Escape as u32);
    restart(&w, "{\"hoverProvider\":true}");
    log_clear();
    sig(&w);
    wait_index(&w);
    assert_eq!(card(&w), "int add(int a, int b)\n\nAdds *two*.");
    assert_eq!(fake_lsp::count(SIGNATURE), 0);

    // Outside a call: said
    log_clear();
    cursor_at(&w, 2);
    sig(&w);
    assert_eq!(log(), "message The cursor is not in a function call;");

    // A trigger character asks after the delay
    restart(&w, CAPS_ALL);
    cursor_at(&w, 58); // after "add(1, "
    log_clear();
    insert_at_cursor(buffer(&w), ",");
    assert_eq!(fake_lsp::count(SIGNATURE), 0);
    answer(SIGNATURE, 0, 2, 19, Some("null"));
    world_free(w);
}
