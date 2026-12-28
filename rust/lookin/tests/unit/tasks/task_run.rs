//! task_run, on projects written in a temporary folder: no build file
//! (said, the wait told no task), a broken tasks file (said), F7 running
//! the default task (its output and messages on the Build page, the
//! notice, the end told to the one waiting), unsaved files counted,
//! Shift+F7 choosing a task (kept in tasks.ini, run by the next F7), Run
//! Again from the Build page, Ctrl+F7 stopping a long task (twice:
//! killed), a wait replaced by another, the state freed while a task runs;
//! calls on NULL. Needs a display: skipped without one.

use crate::support::app::{new_notebook, new_window, notebook, notice, notice_serial, spin};
use crate::support::display::no_display;
use crate::support::gui::{buffer_text, click, emit, nth};
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_types::App;
use lookin::tasks::task_run::TaskOutcome;
use lookin::tasks::task_run::*;
use lookin::widgets::dialog;
use std::cell::RefCell;
use std::os::unix::ffi::OsStrExt;

use std::path::{Path, PathBuf};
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

/// Notes under name how a build went
fn on_done(name: &'static str) -> impl FnOnce(TaskOutcome) {
    move |result| {
        let r = if result == TaskOutcome::Ok {
            "ok"
        } else if result == TaskOutcome::Failed {
            "failed"
        } else {
            "no task"
        };
        TOLD.with(|t| t.borrow_mut().push_str(&format!("[{name} 1 {r}]")));
    }
}

fn write_text(dir: &Path, rel: &str, text: &str) {
    let path = dir.join(rel);
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    assert!(std::fs::write(&path, text).is_ok());
}

fn build_page(app: App) -> Widget {
    app.pages.build.get().expect("the Build page")
}

fn header(app: App) -> String {
    nth::<gtk4::Label>(build_page(app), 0).label().into()
}

fn output(app: App) -> String {
    buffer_text(&nth::<gtk4::TextView>(build_page(app), 0).buffer(), true)
}

fn rows(app: App) -> u32 {
    nth::<gtk4::ListView>(build_page(app), 0).model().unwrap().n_items()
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
fn wait_notice(app: App, before: u32) {
    let end = Instant::now() + Duration::from_secs(10);
    while notice_serial(app) == before && Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

struct World {
    app: App,
    win: gtk4::Window,
}

fn base_dir(app: App) -> PathBuf {
    PathBuf::from(crate::support::text(&app.explorer.base_dir).unwrap())
}

fn world_new(base: &str) -> World {
    TOLD.with(|t| t.borrow_mut().clear());
    let app = crate::support::app::app_new();
    let win = new_window(app);
    win.set_default_size(800, 600);
    let nb = new_notebook(app);
    nb.append_page(&gtk4::Button::with_label("p"), Some(&gtk4::Label::new(Some("t"))));
    win.set_child(Some(&dialog::window_overlay_new(Some(nb.upcast_ref()))));
    win.present();
    let dir = TMP.with(|t| t.borrow().clone()).unwrap().join(base);
    app.explorer.base_dir.set(Some(dir.as_os_str().as_bytes()));
    let _ = std::fs::create_dir_all(&dir);
    spin(50);
    World { app, win }
}

fn world_free(w: &World) {
    task_run_free(w.app);
    w.win.destroy();
    spin(30);
    w.app.explorer.base_dir.clear();
    TOLD.with(|t| t.borrow_mut().clear());
}

fn dialog_open(w: &World) -> bool {
    dialog::is_open(&w.win)
}

fn no_task() {
    if no_display() {
        return;
    }
    let w = world_new("empty");
    let app = w.app;
    let base = base_dir(app);
    let before = notice_serial(app);
    task_run_build_then(app, on_done("a"));
    wait_told(1);
    assert_eq!(told(), "[a 1 no task]");
    let want = format!("No build file in {} or above (Makefile, Cargo.toml, package.json, go.mod…)", base.display());
    assert_ne!(notice_serial(app), before);
    assert_eq!(notice(app).as_deref(), Some(want.as_str()));
    assert!(!app.pages.build.is_set());
    assert!(!task_run_stop(app));
    // A broken tasks file: said
    write_text(&base, ".lookinfiles/tasks.toml", "[[task]]\nname = broken\n");
    let before = notice_serial(app);
    task_run_again(app);
    wait_notice(app, before);
    assert!(notice(app).unwrap().starts_with("Tasks file left out: "));
    // Shift+F7 without tasks: no list
    let before = notice_serial(app);
    task_run_choose(app);
    wait_notice(app, before);
    assert!(!dialog_open(&w));
    // A document saved without a main one
    write_text(&base, "loose.tex", "just text\n");
    app.requests.latex_saved.set(Some(base.join("loose.tex").as_os_str().as_bytes()));
    let before = notice_serial(app);
    task_run_latex_saved(app);
    assert!(!app.requests.latex_saved.is_set());
    wait_notice(app, before);
    assert_eq!(notice(app).as_deref(), Some("loose.tex: no main document found (add a “% !TEX root = main.tex” line)"));
    task_run_latex_saved(app); // nothing saved: nothing
                               // Calls on NULL
    world_free(&w);
}

const TASKS: &str = "[[task]]\nname = \"first <b>\"\ncommand = \"echo one; echo 'src/a.c:3:4: error: bad'; \
                     echo 'src/b.c:1:1: warning: meh'; exit 3\"\n\
                     [[task]]\nname = \"second\"\ncommand = \"echo two\"\n\
                     [[task]]\nname = \"long\"\ncommand = \"echo start; sleep 30; echo never\"\n";

fn choose(w: &World, filter: &str) {
    task_run_choose(w.app);
    pick(w, filter);
}

/// The task of the picker, open or about to open
fn pick(w: &World, filter: &str) {
    let before = notice_serial(w.app);
    let end = Instant::now() + Duration::from_secs(10);
    while !dialog_open(w) && Instant::now() < end {
        crate::support::iterate(false);
    }
    assert!(dialog_open(w));
    let entry = nth::<gtk4::SearchEntry>(&w.win, 0);
    entry.set_text(filter);
    emit(&entry, "search-changed");
    emit(&entry, "activate");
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
    app.explorer.base_dir.set(Some(sub.as_os_str().as_bytes()));
    let proj = sub.parent().unwrap().to_path_buf();
    // An unsaved file of the project, one of a folder of a longer name, a buffer
    let paths = [Some("src/a.c"), None, Some("src/c.c")];
    let mut tabs = Vec::new();
    for (i, p) in paths.iter().enumerate() {
        let tab = crate::support::editor::tab_new(None, None);
        let path = match p {
            None => PathBuf::from(format!("{}-other/x.c", proj.display())),
            Some(p) => proj.join(p),
        };
        tab.path.set(Some(path.as_os_str().as_bytes()));
        tab.name.set(Some(path.file_name().unwrap().as_bytes()));
        let buffer = crate::support::app::keep(gtk4::TextBuffer::new(None));
        buffer.set_modified(true);
        tab.buffer.set(Some(&buffer));
        tab.is_buffer.set(i == 2);
        crate::support::editor::list_push(&app.editors.tabs, &tab);
        tabs.push(tab);
    }
    // The command of the project was never chosen: shown first
    let before = notice_serial(app);
    task_run_build_then(app, on_done("0"));
    wait_notice(app, before);
    assert_eq!(notice(app).as_deref(), Some("Choose the task once: the project gives its command"));
    assert_eq!(told(), "[0 1 failed]");
    assert!(!app.pages.build.is_set());
    assert!(dialog_open(&w));
    TOLD.with(|t| t.borrow_mut().clear());
    pick(&w, "first");
    assert_eq!(notice(app).as_deref(), Some("Running first <b>… (1 unsaved file)"));
    assert!(app.pages.build.is_set());
    let nb = notebook(app);
    assert_eq!(nb.current_page(), nb.page_num(&build_page(app)));
    let end = Instant::now() + Duration::from_secs(10);
    while !header(app).contains("failed (") && Instant::now() < end {
        crate::support::iterate(false);
    }
    assert_eq!(notice(app).as_deref(), Some("first <b>: 1 error (Build tab)"));
    assert_eq!(output(app), "one\nsrc/a.c:3:4: error: bad\nsrc/b.c:1:1: warning: meh\n");
    assert_eq!(rows(app), 2);
    assert!(header(app).contains("1 error, 1 warning, failed (exit status 3) · "));
    assert!(header(app).contains("<b>first &lt;b&gt;</b>"));
    app.editors.tabs.borrow_mut().clear();
    app.editors.tabs.borrow_mut().clear();

    // Shift+F7: the second one, kept
    TOLD.with(|t| t.borrow_mut().clear());
    choose(&w, "second");
    assert_eq!(notice(app).as_deref(), Some("Running second…"));
    spin(300);
    let config = glib::user_config_dir();
    let ini = config.join("lookinfiles").join("tasks.ini");
    let saved = std::fs::read_to_string(&ini);
    assert!(saved.is_ok());
    let saved = saved.unwrap();
    assert!(saved.contains(proj.to_str().unwrap()));
    assert!(saved.contains("second"));
    // F7 now runs it
    task_run_build_then(app, on_done("b"));
    wait_told(1);
    assert_eq!(told(), "[b 1 ok]");
    assert_eq!(notice(app).as_deref(), Some("second done"));
    assert_eq!(output(app), "two\n");
    assert!(header(app).contains("done · "));

    // The long one: a wait replaced, stopped, stopped again
    TOLD.with(|t| t.borrow_mut().clear());
    choose(&w, "long");
    assert_eq!(notice(app).as_deref(), Some("Running long…"));
    spin(200);
    assert!(header(app).contains("running…"));
    assert!(task_run_stop(app));
    assert!(task_run_stop(app));
    let end = Instant::now() + Duration::from_secs(10);
    while !header(app).contains("stopped") && Instant::now() < end {
        crate::support::iterate(false);
    }
    assert!(header(app).contains("stopped · "));
    assert_eq!(notice(app).as_deref(), Some("long stopped"));
    spin(100);
    assert!(!task_run_stop(app));
    assert_eq!(told(), "");

    // Run Again from the Build page: the task run last
    task_run_build_then(app, on_done("c"));
    task_run_build_then(app, on_done("d")); // c replaced
    wait_told(1);
    assert_eq!(told(), "[c 1 failed]");
    let before = notice_serial(app);
    wait_notice(app, before);
    assert_eq!(notice(app).as_deref(), Some("Running long…")); // the one chosen; d waits for it
    spin(100);
    nth::<gtk4::TextView>(build_page(app), 0).grab_focus();
    assert!(gtk4::prelude::GtkWindowExt::focus(&w.win).unwrap().is_ancestor(&build_page(app)));
    let before = notice_serial(app);
    task_run_again(app);
    assert_ne!(notice_serial(app), before); // at once: no search
    assert_eq!(notice(app).as_deref(), Some("Running long…"));
    assert_eq!(told(), "[c 1 failed][d 1 failed]"); // d's run replaced
                                                    // The Build page's Run Again: replaces the run (stopped)
    click(nth::<gtk4::Button>(build_page(app), 0));
    assert_eq!(notice(app).as_deref(), Some("Running long…"));
    spin(100);
    // Freed while it runs
    task_run_free(app);
    assert!(!task_run_exists(app));
    task_run_free(app);
    for tab in tabs {
        tab.path.clear();
        tab.name.clear();
        drop(tab);
    }
    world_free(&w);
}
