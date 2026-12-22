//! debug_session, against tests/fixtures/fake_dap.py standing for debugpy
//! (a python3 of a folder of its own, the only one in PATH): the keys
//! refused without a session or a tab, a file without a debugger, a
//! compiled program without lldb-dap nor GDB, F9 toggling a breakpoint; a
//! Python file debugged: started (the tab's console, the adapter's
//! stderr), stopped on its breakpoint (the call stack, the status), an
//! expression evaluated, F5 continuing to the program's output, its exit
//! code and the end, then debugged again and stopped with Shift+F5. Needs
//! a display: skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkTextIter, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_events::app_notice_get;
use lookin::core::app_types::{app_static, AppData, EditorTab};
use lookin::debug::debug_session::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "debug_session",
    display: true,
    cases: &[("keys", keys), ("session", session)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let dir = tmp_dir("test-debug-session-XXXXXX");
    DIR.with(|d| *d.borrow_mut() = Some(dir.clone()));
    // The configuration (debug.ini) of the test, debugpy the fake adapter
    setenv("XDG_CONFIG_HOME", dir.join("config").to_str().unwrap());
    let script = std::env::current_dir().unwrap().join("tests").join("fixtures").join("fake_dap.py");
    let python = format!("#!/bin/sh\nexec /usr/bin/python3 '{}'\n", script.display());
    let fake = put("bin/python3", &python);
    let _ = std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755));
    setenv("PATH", fake.parent().unwrap().to_str().unwrap());
}

fn fini() {
    // (removed here, not by rm from the PATH of the start: the test's PATH
    // holds the fake only)
    if let Some(dir) = DIR.with(|d| d.borrow_mut().take()) {
        if std::fs::remove_dir_all(&dir).is_err() {
            eprintln!("{} not removed", dir.display());
        }
    }
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn put(rel: &str, text: &str) -> PathBuf {
    let path = DIR.with(|d| d.borrow().clone()).unwrap().join(rel);
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    let _ = std::fs::write(&path, text);
    path
}

fn find(w: *mut GtkWidget, t: glib::ffi::GType, n: &mut i32) -> *mut GtkWidget {
    // SAFETY: a live widget and its children
    unsafe {
        if gobject::g_type_check_instance_is_a(w.cast(), t) != 0 {
            let hit = *n == 0;
            *n -= 1;
            if hit {
                return w;
            }
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = find(c, t, n);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn nth(w: *mut GtkWidget, t: glib::ffi::GType, mut n: i32) -> *mut GtkWidget {
    find(w, t, &mut n)
}

fn text_view_type() -> glib::ffi::GType {
    // SAFETY: GTK initialized
    unsafe { g::gtk_text_view_get_type() }
}

fn console_text(app: *mut AppData) -> String {
    // SAFETY: the case's AppData; its debug tab's console
    unsafe {
        if (*app).debug_page.ptr().is_null() {
            return String::new();
        }
        let buf = g::gtk_text_view_get_buffer(nth((*app).debug_page.ptr(), text_view_type(), 0).cast());
        let mut a = MaybeUninit::<GtkTextIter>::uninit();
        let mut b = MaybeUninit::<GtkTextIter>::uninit();
        g::gtk_text_buffer_get_bounds(buf, a.as_mut_ptr(), b.as_mut_ptr());
        let t = g::gtk_text_buffer_get_text(buf, a.as_ptr(), b.as_ptr(), 0);
        let s = borrowed(t).unwrap_or("").to_owned();
        gffi::g_free(t.cast());
        s
    }
}

/// Spin until the console holds text (5 s at most)
fn wait_console(app: *mut AppData, text: &str) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if console_text(app).contains(text) {
            return true;
        }
        spin(20);
    }
    eprintln!("console: {}", console_text(app));
    false
}

fn status_text(app: *mut AppData) -> &'static str {
    // SAFETY: the case's AppData; its debug tab's first label
    unsafe { borrowed(g::gtk_label_get_text(nth((*app).debug_page.ptr(), g::gtk_label_get_type(), 0).cast())).unwrap_or("") }
}

fn has_page(app: *mut AppData) -> bool {
    // SAFETY: the case's AppData
    unsafe { !(*app).debug_page.ptr().is_null() }
}

fn wait_status(app: *mut AppData, prefix: &str) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if has_page(app) && status_text(app).starts_with(prefix) {
            return true;
        }
        spin(20);
    }
    eprintln!("status: {}", if has_page(app) { status_text(app) } else { "(no tab)" });
    false
}

struct Fixture {
    app: *mut AppData,
    win: *mut GtkWidget,
    py: *mut EditorTab,
    c: *mut EditorTab,
    txt: *mut EditorTab,
}

fn tab_init(app: *mut AppData, rel: &str, text: &str) -> *mut EditorTab {
    let path = put(rel, text);
    let p = cstr(path.to_str().unwrap());
    let t = cstr(text);
    // SAFETY: a zeroed tab (as memset), set up as the C test does
    unsafe {
        let tab = crate::support::editor::tab_new(std::ptr::null_mut(), None);
        (*tab).path.set(lookin::glib::take(gffi::g_strdup(p.as_ptr())).as_deref());
        (*tab).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        g::gtk_text_buffer_set_text((*tab).buffer.ptr(), t.as_ptr(), -1);
        g::gtk_text_buffer_set_modified((*tab).buffer.ptr(), 0);
        (*tab).view.set_ptr(g::gtk_text_view_new_with_buffer((*tab).buffer.ptr()));
        (*tab).app = app.as_ref();
        crate::support::editor::list_push(&(*app).editors, tab);
        tab
    }
}

fn setup() -> Fixture {
    // SAFETY: a zeroed AppData (as g_new0), set up as the C test does
    unsafe {
        let app = crate::support::app::app_new();
        (*app).num_workspaces.set(1);
        crate::support::app::with_notebook(app);
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), g::gtk_label_new(c"preview".as_ptr()), null_mut());
        let win = display::window((*app).notebook.ptr());
        g::gtk_window_set_default_size(win.cast(), 900, 700);
        (*app).window.set_ptr(win.cast());
        put("proj/.git/HEAD", "ref: refs/heads/main\n");
        let py = tab_init(app, "proj/app.py", "a = 1\nb = 2\nc = 3\n");
        let c = tab_init(app, "proj/main.c", "int main(void) {\n    return 0;\n}\n");
        let txt = tab_init(app, "proj/readme.txt", "read me\n");
        debug_init(app_static(app));
        let session = debug_session_key(app_static(app));
        assert!(session != 0);
        debug_init(app_static(app)); // once
        assert!(debug_session_key(app_static(app)) == session);
        Fixture { app, win, py, c, txt }
    }
}

fn teardown(f: &Fixture) {
    // SAFETY: the fixture of setup(), not used after
    unsafe {
        debug_free(app_static(f.app));
        assert!(debug_session_key(app_static(f.app)) == 0);
        debug_free(app_static(f.app));
        spin(100);
        g::gtk_window_destroy(f.win.cast());
        spin(20);
        if !(*f.app).debug_parked_page.ptr().is_null() {
            (*f.app).debug_parked_page.clear();
            (*f.app).debug_parked_page.clear();
        }
        for t in [f.py, f.c, f.txt] {
            (*t).path.clear();
            gobject::g_object_ref_sink((*t).view.ptr().cast());
            gobject::g_object_unref((*t).view.ptr().cast());
            gobject::g_object_unref((*t).buffer.ptr().cast());
            crate::support::editor::tab_free(t);
        }
        (*f.app).editors.borrow_mut().clear();
        (*f.app).editors.borrow_mut().clear();
    }
}

fn key(app: *mut AppData, tab: *mut EditorTab, keyval: u32, state: u32) -> bool {
    // NULL: no current tab
    let tab = (!tab.is_null()).then(|| crate::support::editor::tab_rc(tab));
    debug_handle_key(app_static(app), tab.as_ref(), keyval, state)
}

fn active(app: *mut AppData) -> bool {
    debug_active(app_static(app))
}

fn notice(app: *mut AppData) -> Option<&'static str> {
    // SAFETY: the case's AppData
    unsafe { borrowed(app_notice_get(app_static(app), null_mut(), null_mut())) }
}

fn keys() {
    if no_display() {
        return;
    }
    let f = setup();
    let app = f.app;
    // Without a session: the stepping keys are not taken
    assert!(!key(app, f.py, gdk::GDK_KEY_F6 as u32, 0));
    assert!(!key(app, f.py, gdk::GDK_KEY_F10 as u32, 0));
    assert!(!key(app, f.py, gdk::GDK_KEY_F11 as u32, 0));
    assert!(!key(app, f.py, gdk::GDK_KEY_F11 as u32, gdk::GDK_SHIFT_MASK));
    assert!(!key(app, f.py, gdk::GDK_KEY_F4 as u32, 0));
    assert!(!key(app, f.py, gdk::GDK_KEY_F5 as u32, gdk::GDK_ALT_MASK));
    assert!(!key(app, null_mut(), gdk::GDK_KEY_F9 as u32, 0));
    assert!(!key(app, f.py, gdk::GDK_KEY_F9 as u32, gdk::GDK_CONTROL_MASK));
    assert!(!active(app));
    // F5 without a tab, on a file without a debugger, on C without one
    assert!(key(app, null_mut(), gdk::GDK_KEY_F5 as u32, 0));
    assert_eq!(notice(app), Some("Open a file of the program to debug, then F5"));
    assert!(key(app, f.txt, gdk::GDK_KEY_F5 as u32, 0));
    assert_eq!(notice(app), Some("No debugger for this kind of file"));
    debug_start_or_continue(app_static(app), Some(&crate::support::editor::tab_rc(f.c)));
    assert_eq!(notice(app), Some("Debugging needs lldb-dap, or GDB 14 or later (gdb -i dap)"));
    assert!(!active(app));
    // F9 toggles a breakpoint (the line of the cursor)
    // SAFETY: the tab's buffer
    unsafe {
        let mut it = MaybeUninit::<GtkTextIter>::uninit();
        g::gtk_text_buffer_get_iter_at_line((*f.py).buffer.ptr(), it.as_mut_ptr(), 1);
        g::gtk_text_buffer_place_cursor((*f.py).buffer.ptr(), it.as_ptr());
    }
    assert!(key(app, f.py, gdk::GDK_KEY_F9 as u32, 0));
    assert!(key(app, f.py, gdk::GDK_KEY_F9 as u32, 0));
    teardown(&f);
}

fn item_string(m: *mut gio::GListModel, i: u32) -> String {
    // SAFETY: a model of string objects with more than i items
    unsafe {
        let o = gio::g_list_model_get_item(m, i);
        let s = borrowed(g::gtk_string_object_get_string(o.cast())).unwrap().to_owned();
        gobject::g_object_unref(o.cast());
        s
    }
}

fn session() {
    if no_display() {
        return;
    }
    let f = setup();
    let app = f.app;
    debug_toggle_breakpoint(app_static(app), Some(&crate::support::editor::tab_rc(f.py)));
    assert!(key(app, f.py, gdk::GDK_KEY_F5 as u32, 0));
    assert!(active(app));
    assert!(has_page(app));
    assert!(wait_console(app, "Debugging app.py with debugpy\n"));
    assert!(wait_console(app, "fake-dap ready\n"));
    // Stopped on the breakpoint: the call stack, the status
    assert!(wait_status(app, "Paused  main  main.c:7"));
    assert_eq!(status_text(app), "Paused  main  main.c:7 (breakpoint)");
    // SAFETY (the calls of the case): the debug tab's widgets
    unsafe {
        let page = (*app).debug_page.ptr();
        let frames: *mut gio::GListModel = g::gtk_list_view_get_model(nth(page, g::gtk_list_view_get_type(), 0).cast()).cast();
        assert_eq!(gio::g_list_model_get_n_items(frames), 2);
        assert_eq!(item_string(frames, 0), "main  main.c:7");
        assert_eq!(item_string(frames, 1), "_start");
        // The scopes: Locals unfolded and read
        let vars: *mut gio::GListModel = g::gtk_list_view_get_model(nth(page, g::gtk_list_view_get_type(), 1).cast()).cast();
        let end = Instant::now() + Duration::from_secs(5);
        while gio::g_list_model_get_n_items(vars) < 3 && Instant::now() < end {
            spin(20);
        }
        assert_eq!(gio::g_list_model_get_n_items(vars), 3); // Locals, x, p
        // An expression: the fake reverses it
        let mut entry = nth(page, g::gtk_entry_get_type(), 0);
        let mut k = 1;
        while !entry.is_null() && g::gtk_widget_has_css_class(entry, c"debug-eval".as_ptr()) == 0 {
            entry = nth(page, g::gtk_entry_get_type(), k);
            k += 1;
        }
        assert!(!entry.is_null());
        g::gtk_editable_set_text(entry.cast(), c"abc".as_ptr());
        gobject::g_signal_emit_by_name(entry.cast(), c"activate".as_ptr());
    }
    assert!(wait_console(app, "> abc\ncba\n"));
    // F5 goes on: the program's output, its end
    assert!(key(app, f.py, gdk::GDK_KEY_F5 as u32, 0));
    assert!(wait_console(app, "The debug session ended\n"));
    let text = console_text(app);
    let at = text.find("hello\nThe program exited with code 3\nThe debug session ended\n");
    assert!(at.is_some());
    let offset = text[..at.unwrap()].chars().count() as c_int;
    // The program's output without a tag, the session's messages dimmed
    // SAFETY: the debug tab's console
    unsafe {
        let buf = g::gtk_text_view_get_buffer(nth((*app).debug_page.ptr(), text_view_type(), 0).cast());
        let mut it = MaybeUninit::<GtkTextIter>::uninit();
        g::gtk_text_buffer_get_iter_at_offset(buf, it.as_mut_ptr(), offset);
        let tags = g::gtk_text_iter_get_tags(it.as_ptr());
        assert!(tags.is_null());
        g::gtk_text_buffer_get_iter_at_offset(buf, it.as_mut_ptr(), offset + 6);
        let tags = g::gtk_text_iter_get_tags(it.as_ptr());
        assert_eq!(gffi::g_slist_length(tags), 1);
        let mut name: *mut c_char = null_mut();
        gobject::g_object_get((*tags).data.cast(), c"name".as_ptr(), &mut name as *mut *mut c_char, std::ptr::null::<c_char>());
        assert_eq!(borrowed(name), Some("debug-info"));
        gffi::g_free(name.cast());
        gffi::g_slist_free(tags);
    }
    assert!(!active(app));
    assert!(wait_status(app, "Not debugging"));
    // Again, stopped by Shift+F5
    assert!(key(app, f.py, gdk::GDK_KEY_F5 as u32, 0));
    assert!(wait_status(app, "Paused"));
    let text = console_text(app);
    assert!(text.starts_with("Debugging app.py with debugpy\n")); // cleared
    assert!(key(app, f.py, gdk::GDK_KEY_F5 as u32, gdk::GDK_SHIFT_MASK));
    assert!(wait_console(app, "The debug session ended\n"));
    assert!(!active(app));
    teardown(&f);
}
