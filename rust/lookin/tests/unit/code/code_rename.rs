//! code_rename, with the real code_intel and a fake language server
//! (support::fake_lsp), the edits applied to real files: a file without
//! code navigation, no server, no symbol at the cursor; the dialog offers
//! the word (selected), or the server's placeholder or one-line range; the
//! new name is trimmed and sent, the edits applied and summed up in a
//! message, the notice and the events; an unchanged or empty name sends
//! nothing; a server without edits is said.

use lookin::core::app_types::app_static;
use lookin::core::app_types::App;
use crate::support::app::{app_new, gstr, notice, notice_clear};
use crate::support::display::no_display;
use crate::support::text::{iter_at_line, set_text};
use crate::support::widget_tree::{is_type, unref};
use crate::support::{borrowed, cstr, fake_lsp, set_contents, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::code::code_rename::code_rename_start;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_FILES_CHANGED};
use lookin::core::app_types::{AppData, EditorTab};
use lookin::widgets::dialog::app_dialog_get_type;
use crate::support::dialog::{app_dialog_dismiss_top, app_dialog_window_overlay_new};
use std::cell::RefCell;
use std::ffi::{c_char, CStr};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "code_rename",
    display: true,
    cases: &[("refusals", refusals), ("rename", rename), ("prepare", prepare), ("no_edits", no_edits)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    static PROJECT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static EDIT_DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(Some("clangd"), Some("c"));
    PROJECT.set(tmp_dir("rename-test-XXXXXX"));
}

fn fini() {
    fake_lsp::cleanup();
    let _ = std::fs::remove_dir(PROJECT.with_borrow(PathBuf::clone));
}

const CAPS_RENAME: &str = "{\"positionEncoding\":\"utf-8\",\"renameProvider\":true}";
const CAPS_PREPARE: &str = "{\"positionEncoding\":\"utf-8\",\"renameProvider\":{\"prepareProvider\":true}}";
const RENAME: &str = "textDocument/rename";
const PREPARE: &str = "textDocument/prepareRename";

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

fn on_files(_app: App) {
    LOG.with_borrow_mut(|l| l.push_str("files changed;"));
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

fn find_type(root: *mut GtkWidget, ty: glib::ffi::GType) -> *mut GtkWidget {
    if root.is_null() {
        return null_mut();
    }
    if is_type(root, ty) {
        return root;
    }
    // SAFETY: a live widget tree
    unsafe {
        let mut c = g::gtk_widget_get_first_child(root);
        while !c.is_null() {
            let f = find_type(c, ty);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

struct World {
    app: *mut AppData,
    tab: *mut EditorTab,
    win: *mut GtkWidget,
}

/// A tab on name in the project, its server ready with caps (None: none
/// started)
fn world_new(name: &str, content: &str, line: i32, offset: i32, caps: Option<&str>) -> World {
    let app = app_new();
    let path = PROJECT.with_borrow(|p| p.join(name));
    // SAFETY: a zeroed EditorTab, GTK started
    unsafe {
        app_events_subscribe(app_static(app), APP_EVENT_FILES_CHANGED, Some(on_files));
        let tab = crate::support::editor::tab_new(std::ptr::null_mut(), Some(path.to_str().unwrap()));
        (*tab).name.set(lookin::glib::take(gstr(name)).as_deref());
        (*tab).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        set_text((*tab).buffer.ptr(), content);
        let it = iter_at_line((*tab).buffer.ptr(), line, offset);
        g::gtk_text_buffer_place_cursor((*tab).buffer.ptr(), &it);
        crate::support::editor::list_set(&(*app).editors, &[tab]);
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 800, 600);
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(g::gtk_label_new(c"editor".as_ptr())));
        (*app).window.set_ptr(win.cast());
        g::gtk_window_present(win.cast());
        log_clear();
        fake_lsp::reset();
        if let Some(caps) = caps {
            fake_lsp::caps(caps);
            fake_lsp::ready(app, tab);
        }
        World { app, tab, win }
    }
}

fn world_free(w: World) {
    // SAFETY: the world's objects, freed once
    unsafe {
        code_intel_shutdown(app_static(w.app));
        app_dialog_dismiss_top(w.win.cast());
        spin(20);
        g::gtk_window_destroy(w.win.cast());
        spin(20);
        (*w.app).editors.borrow_mut().clear();
        unref((*w.tab).buffer.ptr());
        (*w.tab).path.clear();
        (*w.tab).name.clear();
        crate::support::editor::tab_free(w.tab);
        notice_clear(w.app);
        app_events_free(app_static(w.app));
    }
}

fn dialog_of(w: &World) -> *mut GtkWidget {
    // SAFETY: the world's window
    find_type(unsafe { g::gtk_window_get_child(w.win.cast()) }, app_dialog_get_type())
}

fn entry_of(w: &World) -> *mut GtkWidget {
    // SAFETY: a type getter
    find_type(dialog_of(w), unsafe { g::gtk_entry_get_type() })
}

fn entry_text(w: &World) -> String {
    // SAFETY: the dialog's entry
    unsafe { borrowed(g::gtk_editable_get_text(entry_of(w).cast())).unwrap().to_string() }
}

/// The new name typed, then Enter
fn submit(w: &World, name: &str) {
    let entry = entry_of(w);
    let n = cstr(name);
    // SAFETY: the dialog's entry
    unsafe {
        g::gtk_editable_set_text(entry.cast(), n.as_ptr());
        glib::gobject_ffi::g_signal_emit_by_name(entry.cast(), c"activate".as_ptr());
    }
    spin(20);
}

/// An edit of files in a new folder (JSON WorkspaceEdit): file i ("count
/// count\n") gets counts[i] edits renaming one "count" to "n"; the last is
/// missing when missing
fn edit_of(counts: &[u32], missing: bool) -> String {
    let dir = tmp_dir("code-rename-XXXXXX");
    let files = counts.len();
    let mut e = String::from("{\"changes\":{");
    for (i, &count) in counts.iter().enumerate() {
        let path = dir.join(format!("f{i}.c"));
        if !(missing && i == files - 1) {
            set_contents(&path, "count count\n");
        }
        e.push_str(&format!("{}\"file://{}\":[", if i > 0 { "," } else { "" }, path.to_str().unwrap()));
        for k in 0..count {
            e.push_str(&format!(
                "{}{{\"range\":{{\"start\":{{\"line\":0,\"character\":{}}},\"end\":{{\"line\":0,\
                 \"character\":{}}}}},\"newText\":\"n\"}}",
                if k > 0 { "," } else { "" },
                k * 6,
                k * 6 + 5
            ));
        }
        e.push(']');
    }
    e.push_str("}}");
    EDIT_DIR.set(Some(dir));
    e
}

/// The nth rename request, which must hold part, answered with edit
fn answer_rename(nth: u32, part: &str, edit: String) {
    let (id, params) = fake_lsp::wait(RENAME, nth);
    if !params.contains(part) {
        panic!("{part} not in {params}");
    }
    fake_lsp::reply(id, Some(&edit));
}

/// The nth prepareRename request answered with result, read by the client
fn answer_prepare(nth: u32, result: &str) {
    let (id, params) = fake_lsp::wait(PREPARE, nth);
    assert!(params.contains("\"position\":{\"line\":1,\"character\":15}"));
    fake_lsp::reply(id, Some(result));
    fake_lsp::barrier();
}

/// File i of the last edit_of()
fn edited(i: u32) -> Option<String> {
    let path = EDIT_DIR.with_borrow(|d| d.as_ref().unwrap().join(format!("f{i}.c")));
    let text = std::fs::read_to_string(&path).ok();
    let _ = std::fs::remove_file(&path);
    text
}

fn edit_dir_free() {
    if let Some(d) = EDIT_DIR.take() {
        let _ = std::fs::remove_dir(d);
    }
}

/// Until the edits written on disk are reported
fn wait_message() {
    fake_lsp::spin_until(|| log().contains("message"));
}

const C_TEXT: &str = "int count(void);\nint total = count();\n";

fn start(w: &World, with_message: bool) {
    code_rename_start(app_static(w.app), &crate::support::editor::tab_rc(w.tab), if with_message { Some(on_message) } else { None });
}

fn refusals() {
    if no_display() {
        return;
    }
    let w = world_new("notes.txt", C_TEXT, 0, 5, None);
    start(&w, true);
    assert_eq!(log(), "message notes.txt: No code navigation for this file type;");
    world_free(w);

    let w = world_new("main.c", C_TEXT, 0, 5, Some("{}"));
    start(&w, true);
    assert_eq!(log(), "message main.c: Rename requires a running language server;");
    world_free(w);

    let w = world_new("main.c", "int x;\n\n", 1, 0, Some(CAPS_RENAME));
    start(&w, true);
    assert_eq!(log(), "message main.c: No symbol at the cursor;");
    assert!(dialog_of(&w).is_null());
    world_free(w);
}

fn rename() {
    if no_display() {
        return;
    }
    let w = world_new("main.c", C_TEXT, 1, 15, Some(CAPS_RENAME));
    start(&w, true);
    spin(20);
    // No prepare: the word under the cursor, selected
    let d = dialog_of(&w);
    assert!(!d.is_null());
    assert_eq!(entry_text(&w), "count");
    let (mut a, mut b) = (0, 0);
    // SAFETY: the dialog's entry
    assert_ne!(unsafe { g::gtk_editable_get_selection_bounds(entry_of(&w).cast(), &mut a, &mut b) }, 0);
    assert_eq!(a, 0);
    assert_eq!(b, 5);
    submit(&w, "  tally ");
    assert!(dialog_of(&w).is_null());
    assert_eq!(log(), "");
    answer_rename(0, "\"position\":{\"line\":1,\"character\":15},\"newName\":\"tally\"", edit_of(&[2, 1], false));
    assert_eq!(fake_lsp::count(PREPARE), 0); // the server does not prepare
    wait_message();
    assert_eq!(edited(0).as_deref(), Some("n n\n"));
    assert_eq!(edited(1).as_deref(), Some("n count\n"));
    edit_dir_free();
    let summary = "Renamed “count” to “tally” (3 edits in 2 files)";
    assert_eq!(log(), format!("message main.c: {summary};files changed;"));
    assert_eq!(notice(w.app).as_deref(), Some(summary));

    // Some failed
    log_clear();
    start(&w, false);
    spin(20);
    submit(&w, "t");
    answer_rename(1, "\"newName\":\"t\"", edit_of(&[1, 1], true));
    fake_lsp::spin_until(|| notice(w.app).unwrap_or_default().contains("“t”"));
    assert_eq!(edited(0).as_deref(), Some("n count\n"));
    assert_eq!(edited(1), None);
    edit_dir_free();
    assert_eq!(notice(w.app).as_deref(), Some("Renamed “count” to “t” (1 edit in 1 file; 1 failed)"));
    world_free(w);
}

fn prepare() {
    if no_display() {
        return;
    }
    let w = world_new("main.c", C_TEXT, 1, 15, Some(CAPS_PREPARE));
    start(&w, true);
    assert!(dialog_of(&w).is_null());
    // Not renamable here
    answer_prepare(0, "null");
    assert!(dialog_of(&w).is_null());
    assert_eq!(log(), "message main.c: Cannot rename the symbol at the cursor;");
    // The server's placeholder
    start(&w, true);
    answer_prepare(
        1,
        "{\"range\":{\"start\":{\"line\":1,\"character\":12},\"end\":{\"line\":1,\"character\":17}},\"placeholder\":\"Counter\"}",
    );
    spin(20);
    assert_eq!(entry_text(&w), "Counter");
    // SAFETY: the world's window
    unsafe { app_dialog_dismiss_top(w.win.cast()) };
    spin(20);
    // An empty placeholder: the range on one line
    start(&w, true);
    answer_prepare(
        2,
        "{\"range\":{\"start\":{\"line\":1,\"character\":4},\"end\":{\"line\":1,\"character\":9}},\"placeholder\":\"\"}",
    );
    spin(20);
    assert_eq!(entry_text(&w), "total");
    // SAFETY: the world's window
    unsafe { app_dialog_dismiss_top(w.win.cast()) };
    spin(20);
    // A range over two lines: the word stays
    start(&w, true);
    answer_prepare(3, "{\"start\":{\"line\":0,\"character\":2},\"end\":{\"line\":1,\"character\":9}}");
    spin(20);
    assert_eq!(entry_text(&w), "count");
    // The same name, or nothing: closed, no request
    log_clear();
    submit(&w, " count ");
    assert!(dialog_of(&w).is_null());
    start(&w, true);
    answer_prepare(4, "{\"defaultBehavior\":true}");
    spin(20);
    submit(&w, "   ");
    assert!(dialog_of(&w).is_null());
    assert_eq!(log(), "");
    fake_lsp::barrier();
    assert_eq!(fake_lsp::count(RENAME), 0);
    world_free(w);
}

fn no_edits() {
    if no_display() {
        return;
    }
    let w = world_new("main.c", C_TEXT, 0, 5, Some(CAPS_RENAME));
    start(&w, true);
    spin(20);
    submit(&w, "number");
    log_clear();
    answer_rename(0, "\"newName\":\"number\"", edit_of(&[], false));
    edit_dir_free();
    fake_lsp::spin_until(|| !log().is_empty());
    assert_eq!(log(), "message main.c: No rename edits returned by language server;");
    assert_eq!(notice(w.app), None);
    world_free(w);
}
