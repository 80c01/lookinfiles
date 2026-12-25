//! The entry point (main_app.rs, main_window.rs): lookin_main() on command
//! lines that end before GTK (version, help, the option errors and their
//! exit status), then the application run whole in a subprocess of its
//! own, its folders the test's: a folder given (first launch: the Welcome
//! tab, the configuration folder made; the window, its panels and AppData
//! wired; APP_EVENT_QUIT ends it with 0), a file given (the dedicated
//! editor, the explorer and the preview hidden; the window closed ends it),
//! a note given (-n: the Notes view). Needs a display for the runs: skipped
//! without one.

use crate::support::gui::{all_of, to};
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_types::App;
use crate::support::display::no_display;
use crate::support::{cstr, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use lookin::app::main_app::lookin_main;
use lookin::core::app_events::{app_emit, APP_EVENT_QUIT};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, CStr};
use std::ptr::{null, null_mut};
use std::path::PathBuf;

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

fn find_app(w: &Widget) -> Option<App> {
    let mut texts = all_of::<gtk4::TextView>(w).into_iter();
    texts.find_map(|t| lookin::gtk_glue::rust_data::<_, App>(t.upcast_ref::<Widget>(), "app").map(|a| *a))
}

type CheckFunc = fn(App);

/// Once the main loop runs the window: check it, then leave
fn on_poll(check: CheckFunc) -> glib::ControlFlow {
    let polls = POLLS.get();
    POLLS.set(polls + 1);
    if polls > 300 {
        print("no window\n");
        std::process::exit(3);
    }
    let found = gtk4::Window::list_toplevels().iter().filter(|w| w.is_mapped()).find_map(find_app);
    let Some(app) = found.filter(|a| a.main_loop.get().is_some_and(|l| l.is_running())) else {
        return glib::ControlFlow::Continue;
    };
    // What arrives at idle (the listing, the preview) first
    for _ in 0..200 {
        crate::support::iterate(false);
    }
    check(app);
    glib::ControlFlow::Break
}

fn add_poll(check: CheckFunc) {
    glib::timeout_add_local(std::time::Duration::from_millis(20), move || on_poll(check));
}

fn notebook_pages(nb: Option<Widget>) -> i32 {
    nb.map_or(-1, |nb| to::<gtk4::Notebook>(nb).n_pages() as i32)
}

fn s(p: Option<impl Into<String>>) -> String {
    p.map_or("(null)".into(), Into::into)
}

fn config_dir() -> PathBuf {
    glib::user_config_dir().join("lookinfiles")
}

fn check_folder_run(app: App) {
    let a = app;
    print(&format!("title {}\n", s(a.window.get().unwrap().title())));
    let (w, h) = a.window.get().unwrap().default_size(); // the width grows to the panels' minimum
    print(&format!("size {w}x{h}\n"));
    let work = root().join("work");
    let work = work.to_str().unwrap();
    print(&format!("base {} start {}\n", (crate::support::text(&a.base_dir).as_deref() == Some(work)) as i32, (crate::support::text(&a.start_dir).as_deref() == Some(work)) as i32));
    print(&format!("panels {} {} {} {}\n", a.left_vbox.get().unwrap().get_visible() as i32, a.viewer_box.get().unwrap().get_visible() as i32, a.editor_box.get().unwrap().get_visible() as i32, a.term_scroll.get().unwrap().get_visible() as i32));
    print(&format!(
        "names {} {} {} {}\n",
        a.tree_view.get().unwrap().widget_name(),
        a.left_vbox.get().unwrap().widget_name(),
        a.editor_paned.get().unwrap().widget_name(),
        a.preview_stack.get().unwrap().widget_name()
    ));
    // Preview first, then the Welcome tab of a first launch
    print(&format!("welcome {}\n", (a.welcome_page.is_set() && notebook_pages(a.notebook.get()) >= 2) as i32));
    print(&format!(
        "wired {} {} {}\n",
        a.selection_changed_id.borrow().is_some() as i32,
        (a.help_window.is_set()) as i32,
        (a.workspace_hbox.is_set() && a.help_window.get().unwrap().parent() == a.workspace_hbox.get().map(|b| b.upcast())) as i32
    ));
    print(&format!("buffer {}\n", (a.buffer.get() == Some(to::<gtk4::TextView>(a.text_view.get().unwrap()).buffer())) as i32));
    print(&format!(
        "prgname {} app {} theme {}\n",
        s(glib::prgname()),
        s(glib::application_name()),
        glib::getenv("GTK_THEME").unwrap().to_str().unwrap()
    ));
    // Made before the main loop: the next launch is not a first one
    print(&format!("config while running {}\n", config_dir().is_dir() as i32));
    app_emit(app, APP_EVENT_QUIT);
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

fn check_file_run(app: App) {
    let a = app;
    print(&format!(
        "dedicated {} panels {} {} {}\n",
        a.editor_dedicated.get() as i32,
        a.left_vbox.get().unwrap().get_visible() as i32,
        a.viewer_box.get().unwrap().get_visible() as i32,
        a.editor_box.get().unwrap().get_visible() as i32
    ));
    print(&format!("editor tabs {}\n", notebook_pages(a.editor_notebook.get())));
    print(&format!("welcome {}\n", (a.welcome_page.is_set()) as i32));
    a.window.get().unwrap().close();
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

fn check_note_run(app: App) {
    print(&format!("view {} dedicated {}\n", app.sidebar_view.get(), app.editor_dedicated.get() as i32));
    app_emit(app, APP_EVENT_QUIT);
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
