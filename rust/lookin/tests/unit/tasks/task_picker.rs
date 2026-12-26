//! task_picker: the dialog (title, field, rows, note), the task chosen
//! selected first, the filter (label and command, case ignored), the keys
//! of the field (arrows, pages, their ends, Escape), Enter and a row
//! activated running the task (a copy, with the project), Cancel; not shown
//! without a window nor over another dialog. Needs a display: skipped
//! without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{click, emit, has_label, key, nth};
use crate::support::{setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::ResponseType;
use gtk4::Widget;
use lookin::core::app_types::App;
use lookin::tasks::task_def::TaskDef;
use lookin::tasks::task_picker::task_picker_show;
use lookin::theme::palette::{palette_color, PAL_FG_SUBTLE};
use lookin::widgets::dialog::{self, AppDialog};
use std::cell::RefCell;

pub const SUITE: Suite =
    Suite { name: "task_picker", display: true, cases: &[("show", show)], init: Some(init), ..Suite::BASE };

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn calls() -> String {
    CALLS.with(|c| c.borrow().clone())
}

fn on_run(_app: App, def: &TaskDef, project: &[u8]) {
    let (label, dir, project) =
        (std::str::from_utf8(&def.label).ok(), std::str::from_utf8(&def.dir).ok(), std::str::from_utf8(project).ok());
    let s = format!("[run 1 {} {} {}]", label.unwrap(), dir.unwrap(), project.unwrap());
    CALLS.with(|c| c.borrow_mut().push_str(&s));
}

fn task(label: &str, detail: Option<&str>, dir: &str) -> TaskDef {
    let mut def = TaskDef::new(label.as_bytes(), &["make", label], dir.as_bytes());
    def.detail = detail.map(Vec::from);
    def
}

struct World {
    app: App,
    win: gtk4::Window,
    tasks: Vec<TaskDef>,
}

fn world_new() -> World {
    CALLS.with(|c| c.borrow_mut().clear());
    let app = crate::support::app::app_new();
    let win = gtk4::Window::new();
    win.set_child(Some(&dialog::window_overlay_new(Some(gtk4::Label::new(Some("x")).upcast_ref()))));
    win.present();
    app.frame.window.set(Some(win.upcast_ref()));
    let mut tasks = vec![
        task("make", None, "/p/proj"),
        task("make test", None, "/p/proj/sub"),
        task("Fast <b>", Some("./run --fast"), "/p/proj"),
    ];
    for i in 0..20 {
        tasks.push(task(&format!("target{i:02}"), None, "/p/proj"));
    }
    spin(50);
    World { app, win, tasks }
}

fn world_free(w: &World) {
    w.win.destroy();
    spin(30);
}

fn selection_of(w: &impl AsRef<Widget>) -> gtk4::SingleSelection {
    nth::<gtk4::ListView>(w, 0).model().and_downcast().unwrap()
}

fn n_items(sel: &gtk4::SingleSelection) -> u32 {
    sel.n_items()
}

fn selected(sel: &gtk4::SingleSelection) -> u32 {
    sel.selected()
}

fn picker(w: &World, project: &str, chosen: Option<&TaskDef>) {
    task_picker_show(w.app, project.as_bytes(), &w.tasks, chosen, on_run);
}

fn is_open(w: &World) -> bool {
    dialog::is_open(&w.win)
}

fn filter(entry: &gtk4::SearchEntry, text: &str) {
    entry.set_text(text);
    emit(entry, "search-changed");
}

fn show() {
    if no_display() {
        return;
    }
    let w = world_new();
    let chosen = task("Fast <b>", Some("./run --fast"), "/p/proj");
    picker(&w, "/p/proj", Some(&chosen));
    spin(50);
    assert!(is_open(&w));
    let d = &nth::<AppDialog>(&w.win, 0);
    assert!(has_label(d, "Run a Task of proj"));
    assert!(has_label(d, "In /p/proj"));
    assert!(has_label(d, "_Run"));
    assert!(has_label(d, "_Cancel"));
    let entry = &nth::<gtk4::SearchEntry>(d, 0);
    assert_eq!(entry.placeholder_text().as_deref(), Some("Filter the tasks"));
    let sel = &selection_of(d);
    assert_eq!(n_items(sel), 23);
    assert_eq!(selected(sel), 2); // the one chosen
                                  // The rows: label in bold, the command, else the folder when not the project's
    spin(100);
    let rows = [("make", ""), ("make test", "/p/proj/sub"), ("Fast &lt;b&gt;", "./run --fast")];
    let subtle = palette_color(PAL_FG_SUBTLE as i32);
    for (label, detail) in rows {
        let want = format!("<b>{label}</b>  <span foreground=\"{subtle}\">{detail}</span>");
        assert!(has_label(d, &want));
    }
    // A second picker over it: not shown
    picker(&w, "/p/proj", None);
    // Keys
    assert!(key(entry, gdk::GDK_KEY_Down, 0));
    assert_eq!(selected(sel), 3);
    assert!(key(entry, gdk::GDK_KEY_KP_Up, 0));
    assert!(key(entry, gdk::GDK_KEY_Up, 0));
    assert_eq!(selected(sel), 1);
    assert!(key(entry, gdk::GDK_KEY_Page_Up, 0));
    assert_eq!(selected(sel), 0);
    assert!(key(entry, gdk::GDK_KEY_Page_Down, 0));
    assert!(key(entry, gdk::GDK_KEY_KP_Page_Down, 0));
    assert_eq!(selected(sel), 20);
    assert!(key(entry, gdk::GDK_KEY_KP_Page_Down, 0));
    assert_eq!(selected(sel), 22);
    assert!(key(entry, gdk::GDK_KEY_KP_Down, 0));
    assert_eq!(selected(sel), 22);
    assert!(!key(entry, gdk::GDK_KEY_a, 0));
    // The filter: label or command, case ignored
    filter(entry, "TEST");
    assert_eq!(n_items(sel), 1);
    filter(entry, "--FAST");
    assert_eq!(n_items(sel), 1);
    assert_eq!(selected(sel), 0);
    // A new filter selects its first row (not the one selected before)
    filter(entry, "a");
    assert_eq!(n_items(sel), 23);
    assert_eq!(selected(sel), 0);
    filter(entry, "zz");
    assert_eq!(n_items(sel), 0);
    assert!(key(entry, gdk::GDK_KEY_Down, 0)); // nothing to move
    emit(entry, "activate"); // nothing to run
    assert!(is_open(&w));
    filter(entry, "make");
    assert_eq!(n_items(sel), 2);
    key(entry, gdk::GDK_KEY_Down, 0);
    assert_eq!(calls(), "");
    emit(entry, "activate");
    assert_eq!(calls(), "[run 1 make test /p/proj/sub /p/proj]");
    spin(50);
    assert!(!is_open(&w));

    // A row activated; nothing chosen: the first selected
    CALLS.with(|c| c.borrow_mut().clear());
    picker(&w, "/p/proj", None);
    let d = &nth::<AppDialog>(&w.win, 0);
    assert_eq!(selection_of(d).selected(), 0);
    nth::<gtk4::ListView>(d, 0).emit_by_name::<()>("activate", &[&4u32]);
    assert_eq!(calls(), "[run 1 target01 /p/proj /p/proj]");
    spin(50);

    // The Run button; Escape; Cancel
    CALLS.with(|c| c.borrow_mut().clear());
    picker(&w, "/p/other/proj", None);
    let d = &nth::<AppDialog>(&w.win, 0);
    assert!(has_label(d, "In /p/other/proj"));
    click(d.widget_for_response(ResponseType::Other(1)).unwrap());
    assert_eq!(calls(), "[run 1 make /p/proj /p/other/proj]");
    spin(50);
    picker(&w, "/p/proj", None);
    let d = &nth::<AppDialog>(&w.win, 0);
    assert!(key(nth::<gtk4::SearchEntry>(d, 0), gdk::GDK_KEY_Escape, 0));
    spin(50);
    assert!(!is_open(&w));
    picker(&w, "/p/proj", None);
    let d = &nth::<AppDialog>(&w.win, 0);
    click(d.widget_for_response(ResponseType::Cancel).unwrap());
    spin(50);
    assert!(!is_open(&w));
    assert_eq!(calls(), "[run 1 make /p/proj /p/other/proj]");

    // No window: nothing
    w.app.frame.window.clear();
    picker(&w, "/p/proj", None);
    assert!(!is_open(&w));
    world_free(&w);
}
