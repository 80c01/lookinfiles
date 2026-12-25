//! task_page: the Build page opened empty (its note), begun (inserted
//! after the result pages, in front or not, its header running with the
//! counts), its output shown in batches and cut past its limit, its
//! messages (rows: icon of the kind, text, the file relative to the folder,
//! line and column), finished (done, failed with a status, stopped, the
//! counts and the time), the header's buttons (the actions set), F8
//! without a place to go, the page closed (button, middle click, Ctrl+W
//! only when shown), the workspaces' pages put aside, back and removed;
//! calls on NULL. Needs a display: skipped without one.

use crate::support::app::{new_notebook, new_window, notebook, spin};
use crate::support::display::no_display;
use crate::support::gui::{buffer_text, click, click_of, has_label, nth, release, render, sensitive, tooltip};
use crate::support::{setenv, Suite};
use glib::ffi as gffi;
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_types::App;
use lookin::core::app_types::VirtualLayout;
use lookin::tasks::task_page::*;
use lookin::tasks::task_parse::Message;
use lookin::theme::palette::{palette_color, PAL_FG_SUBTLE};
use std::cell::RefCell;
use std::ffi::{c_int, c_uint};

pub const SUITE: Suite = Suite {
    name: "task_page",
    display: true,
    cases: &[("run", run), ("workspaces", workspaces)],
    init: Some(init),
    ..Suite::BASE
};

// TaskMsgKind (task_parse.rs)
const TASK_MSG_ERROR: c_int = 0;
const TASK_MSG_WARNING: c_int = 1;
const TASK_MSG_NOTE: c_int = 2;

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
}

fn calls() -> String {
    CALLS.with(|c| c.borrow().clone())
}

fn act_again(_app: App) {
    CALLS.with(|c| c.borrow_mut().push_str("[again 1]"));
}

fn act_stop(_app: App) {
    CALLS.with(|c| c.borrow_mut().push_str("[stop 1]"));
}

fn button(page: &Widget, k: usize) -> gtk4::Button {
    nth(page, k)
}

fn text_view(page: &Widget) -> gtk4::TextView {
    nth(page, 0)
}

fn list_view(page: &Widget) -> gtk4::ListView {
    nth(page, 0)
}

fn header(page: &Widget) -> String {
    nth::<gtk4::Label>(page, 0).label().into()
}

fn output(page: &Widget) -> String {
    buffer_text(&text_view(page).buffer(), true)
}

fn rows(page: &Widget) -> c_uint {
    list_view(page).model().unwrap().n_items()
}

/// fmt with %s for the subtle colour (each one)
fn sub(fmt: &str) -> String {
    fmt.replace("%s", palette_color(PAL_FG_SUBTLE as c_int).as_str())
}

#[track_caller]
fn assert_header(page: &Widget, fmt: &str) {
    assert_eq!(header(page), sub(fmt));
}

fn has_markup(w: &Widget, fmt: &str) -> bool {
    has_label(w, &sub(fmt))
}

struct World {
    app: App,
    win: gtk4::Window,
}

fn world_new() -> World {
    CALLS.with(|c| c.borrow_mut().clear());
    let app = crate::support::app::app_new();
    let win = new_window(app);
    win.set_default_size(800, 600);
    let nb = new_notebook(app);
    for _ in 0..4 {
        nb.append_page(&gtk4::Label::new(Some("p")), Some(&gtk4::Label::new(Some("t"))));
    }
    app.refs_page.set(nb.nth_page(Some(2)).as_ref());
    app.num_workspaces.set(2);
    win.set_child(Some(&nb));
    win.present();
    spin(50);
    World { app, win }
}

fn world_free(w: &World) {
    w.win.destroy();
    spin(30);
}

/// The page begun
fn begin(app: App, label: Option<&str>, dir: &str, front: bool) -> Option<Widget> {
    task_page_begin(app, label.map(str::as_bytes), dir.as_bytes(), front)
}

/// The page opened
fn open(app: App) -> Option<Widget> {
    task_page_open(app)
}

fn append(page: &Widget, text: &str) {
    task_page_append_output(page, text.as_bytes());
}

type Msg = Message;

fn msg(kind: c_int, file: Option<&str>, line: c_int, column: c_int, text: &str, output_line: u32) -> Msg {
    Message {
        kind,
        file: file.map(|f| f.as_bytes().to_vec()),
        line,
        column,
        text: text.as_bytes().to_vec(),
        output_line,
    }
}

fn add(page: &Widget, m: &Msg) {
    task_page_add_message(page, m);
}

fn finish(page: &Widget, success: bool, status: c_int, stopped: bool, usec: i64, errors: c_uint, warnings: c_uint) {
    task_page_finish(page, success, status, stopped, usec, errors, warnings);
}

fn step(app: App, forward: bool) -> bool {
    task_page_step(app, forward as gffi::gboolean) != 0
}

fn insert_line(buf: &gtk4::TextBuffer) -> c_int {
    buf.iter_at_mark(&buf.get_insert()).line()
}

fn close_shown(app: App) -> bool {
    task_page_close_shown(app) != 0
}

fn middle_release(label: Option<Widget>) {
    release(&click_of(label.expect("a label"), gdk::GDK_BUTTON_MIDDLE), 1, 2.0, 2.0);
}

fn run() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let nb = &notebook(app);
    task_page_set_actions(Some(act_again), Some(act_stop));
    // Opened empty
    let page = &open(app).unwrap();
    assert!(app.build_page.get().as_ref() == Some(page));
    assert!(page.has_css_class("task-build"));
    assert_eq!(nb.page_num(page), Some(3)); // after the references
    assert_eq!(nb.current_page(), Some(0));
    assert!(nb.tab_is_reorderable(page));
    assert!(nb.tab_is_detachable(page));
    assert!(has_label(nb.tab_label(page).unwrap(), "Build"));
    assert_header(page, "<span foreground=\"%s\">No task run yet — press F7 to build the project</span>");
    assert!(open(app).as_ref() == Some(page));
    let again = &button(page, 0);
    let stop = &button(page, 1);
    let close = &button(page, 2);
    assert_eq!(tooltip(again).as_deref(), Some("Run Again (F7)"));
    assert_eq!(tooltip(stop).as_deref(), Some("Stop (Ctrl+F7)"));
    assert_eq!(tooltip(close).as_deref(), Some("Close Build"));
    assert!(!sensitive(stop));

    // Begun in front
    let home = glib::home_dir();
    let dir = format!("{}/proj", home.display());
    let run = &begin(app, Some("make <x>"), &dir, true).unwrap();
    assert!(run == page);
    assert_eq!(nb.current_page(), Some(3));
    assert!(sensitive(stop));
    assert_header(page, "<b>make &lt;x&gt;</b>  <span foreground=\"%s\">~/proj</span>  running…");
    click(again);
    click(stop);
    assert_eq!(calls(), "[again 1][stop 1]");

    // Output: shown in a batch
    append(run, "one\ntwo\n");
    assert_eq!(output(page), "");
    spin(250);
    assert_eq!(output(page), "one\ntwo\n");

    // Messages
    let file = format!("{dir}/src/a.c");
    let m = msg(TASK_MSG_ERROR, Some(&file), 3, 4, "bad <thing>", 1);
    add(run, &m);
    assert_header(page, "<b>make &lt;x&gt;</b>  <span foreground=\"%s\">~/proj</span>  running… 1 error");
    let m2 = msg(TASK_MSG_WARNING, Some("/elsewhere/b.c"), 5, 0, "meh", 0);
    add(run, &m2);
    add(run, &m2);
    let m3 = msg(TASK_MSG_NOTE, None, 0, 0, "note", 0);
    add(run, &m3);
    assert_header(page, "<b>make &lt;x&gt;</b>  <span foreground=\"%s\">~/proj</span>  running… 1 error, 2 warnings");
    assert_eq!(rows(page), 4);
    render(page);
    spin(50);
    assert!(has_markup(page, "bad &lt;thing&gt;  <span foreground=\"%s\">src/a.c:3:4</span>"));
    assert!(has_markup(page, "meh  <span foreground=\"%s\">/elsewhere/b.c:5</span>"));
    assert!(has_markup(page, "note  <span foreground=\"%s\"></span>"));
    // A row activated: the output line of its message (no editor: no file there)
    append(run, "a\nb\nc\n");
    finish(run, true, 0, false, 0, 0, 0);
    begin(app, Some("make <x>"), &dir, false);
    let buf = &text_view(page).buffer();
    append(run, "l0\nl1\nl2\n");
    let n1 = msg(TASK_MSG_NOTE, None, 0, 0, "n1", 1);
    let n9 = msg(TASK_MSG_NOTE, None, 0, 0, "n9", 9);
    let e2 = msg(TASK_MSG_ERROR, Some("/nowhere/e.c"), 2, 0, "e", 2);
    let w0 = msg(TASK_MSG_WARNING, Some("/nowhere/w.c"), 0, 0, "w", 0);
    let nf = msg(TASK_MSG_NOTE, Some("/nowhere/n.c"), 1, 0, "nf", 0);
    add(run, &n1);
    add(run, &e2);
    add(run, &nf);
    add(run, &w0);
    add(run, &n9);
    add(run, &e2);
    finish(run, true, 0, false, 0, 2, 1);
    let list = &list_view(page);
    let sel: gtk4::SingleSelection = list.model().and_downcast().unwrap();
    list.emit_by_name::<()>("activate", &[&0u32]);
    assert_eq!(insert_line(buf), 1);
    list.emit_by_name::<()>("activate", &[&4u32]); // past the output: stays
    assert_eq!(insert_line(buf), 1);
    list.emit_by_name::<()>("activate", &[&1u32]);
    assert_eq!(insert_line(buf), 2);
    assert_eq!(sel.selected(), gtk4::INVALID_LIST_POSITION);
    // F8 and Shift+F8: the messages with a file, notes left out, round
    assert!(step(app, true));
    assert_eq!(sel.selected(), 1);
    assert!(step(app, true));
    assert_eq!(sel.selected(), 3);
    assert_eq!(insert_line(buf), 0);
    assert!(step(app, true));
    assert_eq!(sel.selected(), 5);
    assert!(step(app, true));
    assert_eq!(sel.selected(), 1);
    assert!(step(app, false));
    assert_eq!(sel.selected(), 5);
    assert!(step(app, false));
    assert_eq!(sel.selected(), 3);
    begin(app, Some("make <x>"), &dir, false);
    assert!(!step(app, true));
    append(run, "one\ntwo\n");
    add(run, &m);
    add(run, &m2);
    add(run, &m2);
    add(run, &m3);

    // Finished: output flushed, the counts given, the time
    append(run, "three\n");
    finish(run, false, 2, false, 1500000, 1, 2);
    assert_eq!(output(page), "one\ntwo\nthree\n");
    assert!(!sensitive(stop));
    assert_header(
        page,
        "<b>make &lt;x&gt;</b>  <span foreground=\"%s\">~/proj</span>  \
         1 error, 2 warnings, failed (exit status 2) · 1.5s",
    );
    finish(run, true, 0, false, 0, 0, 0);
    assert!(header(page).ends_with("  done · 0.0s"));
    finish(run, false, -1, false, 0, 0, 0);
    assert!(header(page).ends_with("  failed · 0.0s"));
    finish(run, true, 0, true, 0, 0, 1);
    assert!(header(page).ends_with("  1 warning, stopped · 0.0s"));
    // A message after the end: the header stays
    add(run, &m);
    assert!(header(page).ends_with("  1 warning, stopped · 0.0s"));

    // Begun again, behind: emptied, not in front
    nb.set_current_page(Some(0));
    let run2 = &begin(app, None, "/x", false).unwrap();
    assert_eq!(nb.current_page(), Some(0));
    assert_eq!(rows(page), 0);
    assert_header(page, "<b></b>  <span foreground=\"%s\">/x</span>  running…");
    assert_eq!(output(page), "");
    // Past the limit: cut, said once
    let big = "x\n".repeat(20001);
    append(run2, &big);
    append(run2, "more\n");
    finish(run2, true, 0, false, 0, 0, 0);
    assert!(output(page).ends_with("x\n(the rest of the output is not shown)\n"));
    task_page_present(run2);
    assert_eq!(nb.current_page(), Some(3));
    // F8 over notes only: nothing
    begin(app, Some("t"), "/x", false);
    add(run2, &m3);
    assert!(!step(app, true));
    assert!(!step(app, false));

    // Ctrl+W: only when current
    nb.set_current_page(Some(0));
    spin(30);
    assert!(!close_shown(app));
    nb.set_current_page(Some(3));
    spin(30);
    assert!(close_shown(app));
    assert!(!app.build_page.is_set());
    assert_eq!(nb.n_pages(), 4);
    assert!(!close_shown(app));
    assert!(!step(app, true));
    // The run still writes to its page, out of the notebook
    append(run, "late\n");
    finish(run, true, 0, false, 0, 0, 0);

    // Ctrl+W: not when shown in another notebook (not the preview's)
    let page = &open(app).unwrap();
    let other = gtk4::Notebook::new();
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    w.win.set_child(Some(&bx));
    bx.append(nb);
    bx.append(&other);
    nb.remove_page(nb.page_num(page));
    other.append_page(page, Some(&gtk4::Label::new(Some("b"))));
    nb.set_current_page(Some(0));
    spin(30);
    assert!(page.is_mapped());
    assert!(!close_shown(app));
    assert!(app.build_page.get().as_ref() == Some(page));
    other.remove_page(Some(0));
    nb.append_page(page, Some(&gtk4::Label::new(Some("b"))));
    task_page_close(app);
    assert!(!app.build_page.is_set());

    // The close button; the middle click on the tab
    let page = &open(app).unwrap();
    click(button(page, 2));
    assert!(!app.build_page.is_set());
    let page = &open(app).unwrap();
    middle_release(nb.tab_label(page));
    assert!(!app.build_page.is_set());
    task_page_close(app);
    world_free(&w);
}

fn ws(app: App, i: usize) -> &'static VirtualLayout {
    &app.workspaces[i]
}

fn workspaces() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let nb = &notebook(app);
    let page = &open(app).unwrap();
    task_page_workspace_hidden(app, ws(app, 0));
    assert!(!app.build_page.is_set());
    assert!(ws(app, 0).build_page.get().as_ref() == Some(page));
    assert_eq!(nb.n_pages(), 4);
    task_page_workspace_shown(app, ws(app, 1)); // none there
    assert!(!app.build_page.is_set());
    task_page_workspace_shown(app, ws(app, 0));
    assert!(app.build_page.get().as_ref() == Some(page));
    assert!(!ws(app, 0).build_page.is_set());
    assert_eq!(nb.page_num(page), Some(3));
    // Removed: the one shown takes its page away
    app.current_ws.set(1);
    task_page_workspace_removed(app, ws(app, 0));
    assert!(app.build_page.get().as_ref() == Some(page));
    task_page_workspace_removed(app, ws(app, 1));
    assert!(!app.build_page.is_set());
    assert_eq!(nb.n_pages(), 4);
    open(app).unwrap();
    task_page_workspace_hidden(app, ws(app, 0));
    task_page_workspace_removed(app, ws(app, 0));
    assert!(!ws(app, 0).build_page.is_set());
    // No notebook
    app.notebook.clear();
    assert!(open(app).is_none());
    assert!(begin(app, Some("x"), "/x", true).is_none());
    world_free(&w);
}
