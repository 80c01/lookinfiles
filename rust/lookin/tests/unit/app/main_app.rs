//! The entry point (main_app.rs, main_window.rs): lookin_main() on command
//! lines that end before GTK (version, help, the option errors and their
//! exit status), then the application run whole in a subprocess of its
//! own, its folders the test's: a folder given (first launch: the Welcome
//! tab, the configuration folder made; the window, its panels and AppData
//! wired; APP_EVENT_QUIT ends it with 0), a file given (the dedicated
//! editor, the explorer and the preview hidden; the window closed ends it),
//! a note given (-n: the Notes view). Needs a display for the runs: skipped
//! without one.

use lookin::core::app_types::app_static;
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::app::main_app::lookin_main;
use lookin::core::app_events::{app_emit, APP_EVENT_QUIT};
use lookin::core::app_types::AppData;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "main_app",
    display: true,
    cases: &[("cli", cli), ("missing_value", missing_value), ("folder", folder), ("file", file), ("note", note)],
    ..Suite::BASE
};

// g_test_trap_assert_*() (gtestutils.h): g_test_trap_assertions() flags
const TRAP_PASSED: u64 = 0;
const TRAP_FAILED: u64 = 1;
const TRAP_STDOUT: u64 = 2;
const TRAP_STDOUT_UNMATCHED: u64 = 3;
const TRAP_STDERR: u64 = 4;

fn trap_assert(flags: u64, pattern: Option<&CStr>, line: u32) {
    // SAFETY: C strings, NULL for no pattern
    unsafe {
        gffi::g_test_trap_assertions(null(), c"main_app.rs".as_ptr(), line as c_int, c"main_app".as_ptr(), flags, pattern.map_or(null(), |p| p.as_ptr()))
    };
}

fn trap_subprocess(seconds: u64) {
    // SAFETY: NULL for the current case
    unsafe { gffi::g_test_trap_subprocess(null(), seconds * 1_000_000, gffi::G_TEST_SUBPROCESS_DEFAULT) };
}

fn subprocess() -> bool {
    // SAFETY: no precondition
    unsafe { gffi::g_test_subprocess() != 0 }
}

/// g_print("%s", s): through stdio, as lookin_main() prints
fn print(s: &str) {
    let c = cstr(s);
    // SAFETY: C strings
    unsafe { gffi::g_print(c"%s".as_ptr(), c.as_ptr()) };
}

thread_local! {
    static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static FOUND_APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static POLLS: Cell<i32> = const { Cell::new(0) };
}

fn root() -> PathBuf {
    ROOT.with(|r| r.borrow().clone()).unwrap()
}

fn run_main(args: &[&str]) -> c_int {
    let owned: Vec<_> = std::iter::once("lookinfiles").chain(args.iter().copied()).map(cstr).collect();
    let mut argv: Vec<*mut c_char> = owned.iter().map(|a| a.as_ptr() as *mut c_char).collect();
    argv.push(null_mut());
    // SAFETY: a NULL-ended vector of C strings kept alive during the call
    unsafe { lookin_main(owned.len() as c_int, argv.as_mut_ptr()) }
}

/// The command line alone: these end before gtk_init()
fn cli() {
    if subprocess() {
        print(&format!("version {}\n", run_main(&["--version"])));
        print(&format!("help {}\n", run_main(&["-h"])));
        print(&format!("unknown {}\n", run_main(&["--zzz"])));
        print(&format!("two {}\n", run_main(&["a", "b"])));
        print(&format!("note {}\n", run_main(&["-n"])));
        print(&format!("editor {}\n", run_main(&["--editor=ed"])));
        print(&format!("after-dashes {}\n", run_main(&["--", "-V", "x"])));
        return;
    }
    trap_subprocess(30);
    trap_assert(TRAP_PASSED, None, line!());
    trap_assert(
        TRAP_STDOUT,
        Some(
            c"LookinFiles *\nversion 0\n*Usage: lookinfiles [options] [<file>|<folder>]\n*  -s, --size WIDTHxHEIGHT          window size (e.g. 1920x1080)\nhelp 0\nunknown 2\ntwo 2\nnote 2\neditor 2\nafter-dashes 2\n",
        ),
        line!(),
    );
    trap_assert(
        TRAP_STDERR,
        Some(
            c"*lookinfiles: unknown option '--zzz'\nUsage: lookinfiles*lookinfiles: only one file or folder can be given\n*lookinfiles: option '-n' needs a note name\n*lookinfiles: unknown editor 'ed' (expected emacs, vim or notepad)\n*lookinfiles: only one file or folder can be given\n*",
        ),
        line!(),
    );
}

/// A missing value exits at once with 2
fn missing_value() {
    if subprocess() {
        run_main(&["-s"]);
        print("not reached\n");
        return;
    }
    trap_subprocess(30);
    trap_assert(TRAP_FAILED, None, line!());
    trap_assert(TRAP_STDOUT_UNMATCHED, Some(c"*not reached*"), line!());
    trap_assert(TRAP_STDERR, Some(c"lookinfiles: option '-s' requires an argument\nUsage: *"), line!());
}

/// The folders of a run: HOME and XDG_* under root, a work folder with files
fn own_folders() {
    let root = tmp_dir("test-main-XXXXXX");
    for x in ["XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "HOME"] {
        let sub = root.join(x);
        std::fs::create_dir_all(&sub).unwrap();
        setenv(x, sub.to_str().unwrap());
    }
    let work = root.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let _ = std::fs::write(work.join("a.txt"), "first line\nsecond line\n");
    if std::env::set_current_dir(&work).is_err() {
        print("no chdir\n");
    }
    setenv("LANGUAGE", "C");
    setenv("LOOKIN_SYSMON_FROZEN", "1");
    setenv("LOOKIN_CLOCK_FROZEN", "1");
    // The application's own warnings (no session bus...) are not this
    // test's failures: what it checks is printed
    // SAFETY: no precondition
    unsafe { gffi::g_log_set_always_fatal(gffi::G_LOG_FATAL_MASK as gffi::GLogLevelFlags) };
    ROOT.with(|r| *r.borrow_mut() = Some(root));
}

fn find_app(w: *mut GtkWidget) {
    if !FOUND_APP.get().is_null() {
        return;
    }
    // SAFETY: a live widget and its children
    unsafe {
        let widget: gtk4::Widget = gtk4::glib::translate::from_glib_none(w.cast::<g::GtkWidget>());
        if let Some(app) = lookin::gtk_glue::rust_data::<_, lookin::core::app_types::App>(&widget, "app").filter(|_| gobject::g_type_check_instance_is_a(w.cast(), g::gtk_text_view_get_type()) != 0) {
            FOUND_APP.set(app.as_raw());
            return;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            find_app(c);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

type CheckFunc = fn(*mut AppData);

/// Once the main loop runs the window: check it, then leave
unsafe extern "C" fn on_poll(data: *mut c_void) -> gffi::gboolean {
    let polls = POLLS.get();
    POLLS.set(polls + 1);
    if polls > 300 {
        print("no window\n");
        std::process::exit(3);
    }
    // SAFETY: the toplevels list (freed here) and its live windows; data is
    // a CheckFunc
    unsafe {
        let tops = g::gtk_window_list_toplevels();
        let mut l = tops;
        while !l.is_null() && FOUND_APP.get().is_null() {
            if g::gtk_widget_get_mapped((*l).data.cast()) != 0 {
                find_app((*l).data.cast());
            }
            l = (*l).next;
        }
        gffi::g_list_free(tops);
        let app = FOUND_APP.get();
        if app.is_null() || gffi::g_main_loop_is_running((*app).main_loop.get().cast()) == 0 {
            FOUND_APP.set(null_mut());
            return gffi::GTRUE;
        }
        // What arrives at idle (the listing, the preview) first
        for _ in 0..200 {
            crate::support::iterate(false);
        }
        let check = std::mem::transmute::<*mut c_void, CheckFunc>(data);
        check(app);
    }
    gffi::GFALSE
}

fn add_poll(check: CheckFunc) {
    // SAFETY: a CheckFunc as the data of on_poll()
    unsafe { gffi::g_timeout_add(20, Some(on_poll), check as *mut c_void) };
}

fn notebook_pages(nb: *mut GtkWidget) -> c_int {
    // SAFETY: NULL or a notebook
    if nb.is_null() { -1 } else { unsafe { g::gtk_notebook_get_n_pages(nb.cast()) } }
}

fn s(p: *const c_char) -> &'static str {
    // SAFETY: NULL or a C string of the running application
    unsafe { borrowed(p) }.unwrap_or("(null)")
}

fn visible(w: *mut GtkWidget) -> i32 {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) }
}

fn config_dir() -> PathBuf {
    // SAFETY: no precondition; the folder is GLib's
    Path::new(s(unsafe { gffi::g_get_user_config_dir() })).join("lookinfiles")
}

fn check_folder_run(app: *mut AppData) {
    // SAFETY: the running application's data and widgets
    unsafe {
        let a = &*app;
        print(&format!("title {}\n", s(g::gtk_window_get_title(a.window.ptr()))));
        let (mut w, mut h) = (0, 0);
        g::gtk_window_get_default_size(a.window.ptr(), &mut w, &mut h); // the width grows to the panels' minimum
        print(&format!("size {w}x{h}\n"));
        let work = root().join("work");
        let work = work.to_str().unwrap();
        print(&format!("base {} start {}\n", (crate::support::text(&a.base_dir).as_deref() == Some(work)) as i32, (crate::support::text(&a.start_dir).as_deref() == Some(work)) as i32));
        print(&format!("panels {} {} {} {}\n", visible(a.left_vbox.ptr()), visible(a.viewer_box.ptr()), visible(a.editor_box.ptr()), visible(a.term_scroll.ptr())));
        print(&format!(
            "names {} {} {} {}\n",
            s(g::gtk_widget_get_name(a.tree_view.ptr())),
            s(g::gtk_widget_get_name(a.left_vbox.ptr())),
            s(g::gtk_widget_get_name(a.editor_paned.ptr())),
            s(g::gtk_widget_get_name(a.preview_stack.ptr()))
        ));
        // Preview first, then the Welcome tab of a first launch
        print(&format!("welcome {}\n", (!a.welcome_page.ptr().is_null() && notebook_pages(a.notebook.ptr()) >= 2) as i32));
        print(&format!(
            "wired {} {} {}\n",
            (a.selection_changed_id.get() != 0) as i32,
            (!a.help_window.ptr().is_null()) as i32,
            (!a.workspace_hbox.ptr().is_null() && g::gtk_widget_get_parent(a.help_window.ptr()) == a.workspace_hbox.ptr()) as i32
        ));
        print(&format!("buffer {}\n", (a.buffer.ptr() == g::gtk_text_view_get_buffer(a.text_view.ptr().cast())) as i32));
        print(&format!(
            "prgname {} app {} theme {}\n",
            s(gffi::g_get_prgname()),
            s(gffi::g_get_application_name()),
            s(gffi::g_getenv(c"GTK_THEME".as_ptr()))
        ));
        // Made before the main loop: the next launch is not a first one
        print(&format!("config while running {}\n", config_dir().is_dir() as i32));
        app_emit(app_static(app), APP_EVENT_QUIT);
    }
}

fn folder() {
    if no_display() {
        return;
    }
    if subprocess() {
        own_folders();
        let config = config_dir();
        print(&format!("config before {}\n", config.is_dir() as i32));
        add_poll(check_folder_run);
        let work = root().join("work");
        let rc = run_main(&["-s", "900x620", work.to_str().unwrap()]);
        print(&format!("rc {rc} config after {}\n", config.is_dir() as i32));
        return;
    }
    trap_subprocess(120);
    trap_assert(TRAP_PASSED, None, line!());
    trap_assert(
        TRAP_STDOUT,
        Some(
            c"config before 0\ntitle LookinFiles *\nsize *x620\nbase 1 start 1\npanels 1 1 0 0\nnames file-tree left-sidebar editor-paned preview-stack\nwelcome 1\nwired 1 1 1\nbuffer 1\nprgname lookinfiles app LookinFiles theme Default:dark\nconfig while running 1\nrc 0 config after 1\n",
        ),
        line!(),
    );
}

fn check_file_run(app: *mut AppData) {
    // SAFETY: the running application's data and widgets
    unsafe {
        let a = &*app;
        print(&format!(
            "dedicated {} panels {} {} {}\n",
            a.editor_dedicated.get() as i32,
            visible(a.left_vbox.ptr()),
            visible(a.viewer_box.ptr()),
            visible(a.editor_box.ptr())
        ));
        print(&format!("editor tabs {}\n", notebook_pages(a.editor_notebook.ptr())));
        print(&format!("welcome {}\n", (!a.welcome_page.ptr().is_null()) as i32));
        g::gtk_window_close(a.window.ptr());
    }
}

fn file() {
    if no_display() {
        return;
    }
    if subprocess() {
        own_folders();
        std::fs::create_dir_all(config_dir()).unwrap(); // not a first launch
        add_poll(check_file_run);
        let rc = run_main(&["a.txt"]);
        print(&format!("rc {rc}\n"));
        return;
    }
    trap_subprocess(120);
    trap_assert(TRAP_PASSED, None, line!());
    trap_assert(TRAP_STDOUT, Some(c"dedicated 1 panels 0 0 1\neditor tabs 1\nwelcome 0\nrc 0\n"), line!());
}

fn check_note_run(app: *mut AppData) {
    // SAFETY: the running application's data
    unsafe {
        print(&format!("view {} dedicated {}\n", (*app).sidebar_view.get(), (*app).editor_dedicated.get() as i32));
        app_emit(app_static(app), APP_EVENT_QUIT);
    }
}

fn note() {
    if no_display() {
        return;
    }
    if subprocess() {
        own_folders();
        std::fs::create_dir_all(config_dir()).unwrap();
        add_poll(check_note_run);
        let rc = run_main(&["-n", "Inbox/First"]);
        print(&format!("rc {rc}\n"));
        return;
    }
    trap_subprocess(120);
    trap_assert(TRAP_PASSED, None, line!());
    trap_assert(TRAP_STDOUT, Some(c"view 2 dedicated 1\nrc 0\n"), line!());
}
