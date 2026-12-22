//! task_run, on projects written in a temporary folder: no build file
//! (said, the wait told no task), a broken tasks file (said), F7 running
//! the default task (its output and messages on the Build page, the
//! notice, the end told to the one waiting), unsaved files counted,
//! Shift+F7 choosing a task (kept in tasks.ini, run by the next F7), Run
//! Again from the Build page, Ctrl+F7 stopping a long task (twice:
//! killed), a wait replaced by another, the state freed while a task runs;
//! calls on NULL. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkTextIter, GtkWidget};
use gtk4::gio::ffi as gio;
use lookin::core::app_events::app_notice_get;
use lookin::core::app_types::{app_static, AppData};
use lookin::tasks::task_run::*;
use lookin::widgets::dialog::app_dialog_is_open;
use crate::support::dialog::app_dialog_window_overlay_new;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void};

use std::mem::MaybeUninit;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "task_run",
    display: true,
    cases: &[("no_task", no_task), ("run", run)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static TMP: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static TOLD: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let tmp = tmp_dir("test_task_run_XXXXXX");
    setenv("XDG_CONFIG_HOME", tmp.join("config").to_str().unwrap());
    TMP.with(|t| *t.borrow_mut() = Some(tmp));
}

fn fini() {
    if let Some(tmp) = TMP.with(|t| t.borrow_mut().take()) {
        let _ = std::fs::remove_dir_all(tmp);
    }
}

fn told() -> String {
    TOLD.with(|t| t.borrow().clone())
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

unsafe extern "C" fn on_done(app: *mut AppData, result: c_int, data: *mut c_void) {
    // SAFETY: the data given, a C string
    let data = unsafe { borrowed(data as *const c_char) }.unwrap();
    let r = if result == TASK_RUN_OK {
        "ok"
    } else if result == TASK_RUN_FAILED {
        "failed"
    } else {
        "no task"
    };
    TOLD.with(|t| t.borrow_mut().push_str(&format!("[{} {} {}]", data, !app.is_null() as i32, r)));
}

fn write_text(dir: &Path, rel: &str, text: &str) {
    let path = dir.join(rel);
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    assert!(std::fs::write(&path, text).is_ok());
}

fn notice_of(app: *mut AppData) -> Option<&'static str> {
    // SAFETY: the world's AppData
    unsafe { borrowed(app_notice_get(app, null_mut(), null_mut())) }
}

fn find(w: *mut GtkWidget, t: glib::ffi::GType, k: &mut i32) -> *mut GtkWidget {
    // SAFETY: a live widget and its children
    unsafe {
        if gobject::g_type_check_instance_is_a(w.cast(), t) != 0 {
            let hit = *k == 0;
            *k -= 1;
            if hit {
                return w;
            }
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = find(c, t, k);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn nth(w: *mut GtkWidget, t: glib::ffi::GType, mut k: i32) -> *mut GtkWidget {
    find(w, t, &mut k)
}

fn build_page(app: *mut AppData) -> *mut GtkWidget {
    // SAFETY: the world's AppData
    unsafe { (*app).build_page.ptr() }
}

fn header(app: *mut AppData) -> String {
    // SAFETY: the Build page's first label
    unsafe { borrowed(g::gtk_label_get_label(nth(build_page(app), g::gtk_label_get_type(), 0).cast())) }.unwrap().to_owned()
}

fn output(app: *mut AppData) -> String {
    // SAFETY: the Build page's text view; the text freed here
    unsafe {
        let buf = g::gtk_text_view_get_buffer(nth(build_page(app), g::gtk_text_view_get_type(), 0).cast());
        let mut a = MaybeUninit::<GtkTextIter>::uninit();
        let mut b = MaybeUninit::<GtkTextIter>::uninit();
        g::gtk_text_buffer_get_bounds(buf, a.as_mut_ptr(), b.as_mut_ptr());
        let t = g::gtk_text_buffer_get_text(buf, a.as_ptr(), b.as_ptr(), 1);
        let s = borrowed(t).unwrap().to_owned();
        gffi::g_free(t.cast());
        s
    }
}

fn rows(app: *mut AppData) -> c_uint {
    // SAFETY: the Build page's list view
    unsafe {
        let list = nth(build_page(app), g::gtk_list_view_get_type(), 0);
        gio::g_list_model_get_n_items(g::gtk_list_view_get_model(list.cast()).cast())
    }
}

/// Until told has n entries (20 s at most)
fn wait_told(n: usize) {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let have = told().matches('[').count();
        if have >= n || Instant::now() > end {
            break;
        }
        if !crate::support::iterate(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    spin(30);
}

/// Until the notice changes from before (10 s at most)
fn wait_notice(app: *mut AppData, before: c_uint) {
    let end = Instant::now() + Duration::from_secs(10);
    let mut serial = before;
    while serial == before && Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
        // SAFETY: the world's AppData, a location
        unsafe { app_notice_get(app, null_mut(), &mut serial) };
    }
}

fn serial_of(app: *mut AppData) -> c_uint {
    let mut serial = 0;
    // SAFETY: the world's AppData, a location
    unsafe { app_notice_get(app, null_mut(), &mut serial) };
    serial
}

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
}

fn base_dir(app: *mut AppData) -> PathBuf {
    // SAFETY: the world's AppData
    PathBuf::from(unsafe { crate::support::text(&(*app).base_dir).as_deref() }.unwrap())
}

fn dup(p: &Path) -> *mut c_char {
    let c = cstr(p.to_str().unwrap());
    // SAFETY: a C string
    unsafe { gffi::g_strdup(c.as_ptr()) }
}

fn world_new(base: &str) -> World {
    TOLD.with(|t| t.borrow_mut().clear());
    // SAFETY: a zeroed AppData (as g_new0), set up as the C test does
    let w = unsafe {
        let app = crate::support::app::app_new();
        let win = g::gtk_window_new();
        (*app).window.set_ptr(win.cast());
        g::gtk_window_set_default_size(win.cast(), 800, 600);
        crate::support::app::with_notebook(app);
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), g::gtk_button_new_with_label(c"p".as_ptr()), g::gtk_label_new(c"t".as_ptr()));
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new((*app).notebook.ptr()));
        g::gtk_window_present(win.cast());
        let dir = TMP.with(|t| t.borrow().clone()).unwrap().join(base);
        (*app).base_dir.set(lookin::glib::take(dup(&dir)).as_deref());
        let _ = std::fs::create_dir_all(&dir);
        World { app, win }
    };
    spin(50);
    w
}

fn world_free(w: &World) {
    // SAFETY: the world's AppData and window
    unsafe {
        task_run_free(w.app);
        g::gtk_window_destroy(w.win.cast());
    }
    spin(30);
    // SAFETY: as above
    unsafe { (*w.app).base_dir.clear() };
    TOLD.with(|t| t.borrow_mut().clear());
}

fn data(s: &'static std::ffi::CStr) -> *mut c_void {
    s.as_ptr() as *mut c_void
}

fn dialog_open(w: &World) -> bool {
    // SAFETY: the world's window
    unsafe { app_dialog_is_open(w.win.cast()) != 0 }
}

fn no_task() {
    if no_display() {
        return;
    }
    let w = world_new("empty");
    let app = w.app;
    let base = base_dir(app);
    // SAFETY (the calls of the case): the world's AppData, NULL
    unsafe {
        let before = serial_of(app);
        task_run_build_then(app, Some(on_done), data(c"a"));
        wait_told(1);
        assert_eq!(told(), "[a 1 no task]");
        let want = format!("No build file in {} or above (Makefile, Cargo.toml, package.json, go.mod…)", base.display());
        assert_ne!(serial_of(app), before);
        assert_eq!(notice_of(app), Some(want.as_str()));
        assert!((*app).build_page.ptr().is_null());
        assert!(task_run_stop(app) == 0);
        // A broken tasks file: said
        write_text(&base, ".lookinfiles/tasks.toml", "[[task]]\nname = broken\n");
        let before = serial_of(app);
        task_run_again(app);
        wait_notice(app, before);
        assert!(notice_of(app).unwrap().starts_with("Tasks file left out: "));
        // Shift+F7 without tasks: no list
        let before = serial_of(app);
        task_run_choose(app);
        wait_notice(app, before);
        assert!(!dialog_open(&w));
        // A document saved without a main one
        write_text(&base, "loose.tex", "just text\n");
        (*app).latex_saved_path.set(lookin::glib::take(dup(&base.join("loose.tex"))).as_deref());
        let before = serial_of(app);
        task_run_latex_saved(app);
        assert!(!(*app).latex_saved_path.is_set());
        wait_notice(app, before);
        assert_eq!(notice_of(app), Some("loose.tex: no main document found (add a “% !TEX root = main.tex” line)"));
        task_run_latex_saved(app); // nothing saved: nothing
        // Calls on NULL
        task_run_again(null_mut());
        task_run_choose(null_mut());
        task_run_build_then(null_mut(), Some(on_done), data(c"x"));
        task_run_latex_saved(null_mut());
        assert!(task_run_stop(null_mut()) == 0);
        task_run_free(null_mut());
    }
    world_free(&w);
}

const TASKS: &str = "[[task]]\nname = \"first <b>\"\ncommand = \"echo one; echo 'src/a.c:3:4: error: bad'; \
                     echo 'src/b.c:1:1: warning: meh'; exit 3\"\n\
                     [[task]]\nname = \"second\"\ncommand = \"echo two\"\n\
                     [[task]]\nname = \"long\"\ncommand = \"echo start; sleep 30; echo never\"\n";

fn choose(w: &World, filter: &str) {
    let before = serial_of(w.app);
    // SAFETY: the world's AppData
    unsafe { task_run_choose(w.app) };
    let end = Instant::now() + Duration::from_secs(10);
    while !dialog_open(w) && Instant::now() < end {
        crate::support::iterate(false);
    }
    assert!(dialog_open(w));
    let f = cstr(filter);
    // SAFETY: the dialog's search entry, a C string
    unsafe {
        let entry = nth(w.win, g::gtk_search_entry_get_type(), 0);
        g::gtk_editable_set_text(entry.cast(), f.as_ptr());
        gobject::g_signal_emit_by_name(entry.cast(), c"search-changed".as_ptr());
        gobject::g_signal_emit_by_name(entry.cast(), c"activate".as_ptr());
    }
    wait_notice(w.app, before);
}

fn run() {
    if no_display() {
        return;
    }
    let w = world_new("proj");
    let app = w.app;
    write_text(&base_dir(app), ".lookinfiles/tasks.toml", TASKS);
    let sub = base_dir(app).join("sub");
    let _ = std::fs::create_dir_all(&sub);
    // F7 from a folder below: the default task, its output and messages
    // SAFETY (the calls of the case): the world's AppData and widgets
    unsafe {
        (*app).base_dir.set(lookin::glib::take(dup(&sub)).as_deref());
        let proj = sub.parent().unwrap().to_path_buf();
        // An unsaved file of the project, one of a folder of a longer name, a buffer
        let paths = [Some("src/a.c"), None, Some("src/c.c")];
        let mut tabs = Vec::new();
        for (i, p) in paths.iter().enumerate() {
            let tab = crate::support::editor::tab_new(std::ptr::null_mut(), None);
            let path = match p {
                None => PathBuf::from(format!("{}-other/x.c", proj.display())),
                Some(p) => proj.join(p),
            };
            (*tab).path.set(lookin::glib::take(dup(&path)).as_deref());
            (*tab).name.set(lookin::glib::take(dup(Path::new(path.file_name().unwrap()))).as_deref());
            (*tab).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
            g::gtk_text_buffer_set_modified((*tab).buffer.ptr(), 1);
            (*tab).is_buffer.set(i == 2);
            (*app).editors = gffi::g_list_append((*app).editors.cast(), tab.cast()).cast();
            tabs.push(tab);
        }
        let before = serial_of(app);
        task_run_build_then(app, Some(on_done), data(c"a"));
        wait_notice(app, before);
        assert_eq!(notice_of(app), Some("Running first <b>… (1 unsaved file)"));
        assert!(!(*app).build_page.ptr().is_null());
        assert!(
            g::gtk_notebook_get_current_page((*app).notebook.ptr().cast())
                == g::gtk_notebook_page_num((*app).notebook.ptr().cast(), (*app).build_page.ptr())
        );
        wait_told(1);
        assert_eq!(told(), "[a 1 failed]");
        assert_eq!(notice_of(app), Some("first <b>: 1 error (Build tab)"));
        assert_eq!(output(app), "one\nsrc/a.c:3:4: error: bad\nsrc/b.c:1:1: warning: meh\n");
        assert_eq!(rows(app), 2);
        assert!(header(app).contains("1 error, 1 warning, failed (exit status 3) · "));
        assert!(header(app).contains("<b>first &lt;b&gt;</b>"));
        gffi::g_list_free((*app).editors.cast());
        (*app).editors = null_mut();

        // Shift+F7: the second one, kept
        TOLD.with(|t| t.borrow_mut().clear());
        choose(&w, "second");
        assert_eq!(notice_of(app), Some("Running second…"));
        spin(300);
        let config = PathBuf::from(borrowed(gffi::g_get_user_config_dir()).unwrap());
        let ini = config.join("lookinfiles").join("tasks.ini");
        let saved = std::fs::read_to_string(&ini);
        assert!(saved.is_ok());
        let saved = saved.unwrap();
        assert!(saved.contains(proj.to_str().unwrap()));
        assert!(saved.contains("second"));
        // F7 now runs it
        task_run_build_then(app, Some(on_done), data(c"b"));
        wait_told(1);
        assert_eq!(told(), "[b 1 ok]");
        assert_eq!(notice_of(app), Some("second done"));
        assert_eq!(output(app), "two\n");
        assert!(header(app).contains("done · "));

        // The long one: a wait replaced, stopped, stopped again
        TOLD.with(|t| t.borrow_mut().clear());
        choose(&w, "long");
        assert_eq!(notice_of(app), Some("Running long…"));
        spin(200);
        assert!(header(app).contains("running…"));
        assert!(task_run_stop(app) != 0);
        assert!(task_run_stop(app) != 0);
        let end = Instant::now() + Duration::from_secs(10);
        while !header(app).contains("stopped") && Instant::now() < end {
            crate::support::iterate(false);
        }
        assert!(header(app).contains("stopped · "));
        assert_eq!(notice_of(app), Some("long stopped"));
        spin(100);
        assert!(task_run_stop(app) == 0);
        assert_eq!(told(), "");

        // Run Again from the Build page: the task run last
        task_run_build_then(app, Some(on_done), data(c"c"));
        task_run_build_then(app, Some(on_done), data(c"d")); // c replaced
        wait_told(1);
        assert_eq!(told(), "[c 1 failed]");
        let before = serial_of(app);
        wait_notice(app, before);
        assert_eq!(notice_of(app), Some("Running long…")); // the one chosen; d waits for it
        spin(100);
        g::gtk_widget_grab_focus(nth((*app).build_page.ptr(), g::gtk_text_view_get_type(), 0));
        assert!(g::gtk_widget_is_ancestor(g::gtk_window_get_focus((*app).window.ptr()), (*app).build_page.ptr()) != 0);
        let before = serial_of(app);
        task_run_again(app);
        assert_ne!(serial_of(app), before); // at once: no search
        assert_eq!(notice_of(app), Some("Running long…"));
        assert_eq!(told(), "[c 1 failed][d 1 failed]"); // d's run replaced
        // The Build page's Run Again: replaces the run (stopped)
        gobject::g_signal_emit_by_name(nth((*app).build_page.ptr(), g::gtk_button_get_type(), 0).cast(), c"clicked".as_ptr());
        assert_eq!(notice_of(app), Some("Running long…"));
        spin(100);
        // Freed while it runs
        task_run_free(app);
        assert!(!task_run_exists(app_static(app)));
        task_run_free(app);
        for tab in tabs {
            (*tab).path.clear();
            (*tab).name.clear();
            gobject::g_object_unref((*tab).buffer.ptr().cast());
            crate::support::editor::tab_free(tab);
        }
    }
    world_free(&w);
}
