//! latex_build: a saved .tex file asks for a compilation
//! (APP_EVENT_LATEX_SAVED with latex_saved_path) only when compiling on
//! save is on, not for other files; a built PDF shown in the preview as a
//! selected file (raw off, zoom 1, from the editor, the status updated) or
//! reloaded when it is shown already (APP_EVENT_PREVIEW_STALE); a selected
//! tab's PDF found in a worker (the main document of a chapter) and shown,
//! not when it was not built, when another tab was selected meanwhile, when
//! shown already, when freed meanwhile, when another tab's search came at
//! once (not cut by a non-LaTeX one); latex_sync told after a build; free.
//! A load of the preview is seen at the status that follows it (a new
//! preview job, then cancelled: there is no viewer here). Needs a display
//! (GTK): skipped without one.

use crate::support::app::{app_new, spin};
use crate::support::display::no_display;
use crate::support::editor::{list_set, tab_new};
use crate::support::{setenv, tmp_dir, wait_for, Suite};
use glib::signal::signal_has_handler_pending;
use glib::subclass::signal::SignalId;
use gtk4::gio::Cancellable;
use gtk4::prelude::*;
use gtk4::{TextBuffer, Window};
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_LATEX_SAVED, APP_EVENT_PREVIEW_STALE,
                               APP_EVENT_STATUS_CHANGED};
use lookin::core::app_types::{App, Tab};
use lookin::explorer::fs_watch::watch_file;
use lookin::latex::latex_build::*;
use lookin::latex::latex_sync::{latex_sync_free, latex_sync_init};
use lookin::preview::preview_state::{self, *};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "latex_build",
    display: true,
    cases: &[("saved", saved), ("show_built", show_built), ("show_pdf", show_pdf)],
    init: Some(init),
    ..Suite::BASE
};

// AppEvent (app_events.rs)

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static APP: Cell<Option<App>> = const { Cell::new(None) };
    /// Two editor tabs, their paths set by setup()
    static TABS: RefCell<Vec<Tab>> = const { RefCell::new(Vec::new()) };
    /// The preview job seen last
    static SEEN_LOAD: RefCell<Option<Cancellable>> = const { RefCell::new(None) };
}

fn push(s: &str) {
    CALLS.with(|c| c.borrow_mut().push_str(s));
}

fn base(path: Option<Vec<u8>>) -> String {
    let path = String::from_utf8(path.expect("a path")).unwrap();
    Path::new(&path).file_name().unwrap().to_str().unwrap().to_string()
}

/// A new preview job since the last status: the file loaded (the state
/// names it then), its job cancelled (its result dropped, there is no
/// viewer)
fn note_load(a: App) {
    let job = a.preview_cancellable.get();
    if job.is_none() || SEEN_LOAD.with_borrow(|seen| *seen == job) {
        return;
    }
    push(&format!("[load {} {}]", base(name(a)), base(path(a))));
    SEEN_LOAD.set(job.clone());
    job.unwrap().cancel();
}

fn on_saved(a: App) {
    push(&format!("[saved {}]", base(a.latex_saved_path.get())));
}

fn on_stale(_a: App) {
    push("[stale]");
}

fn on_status(a: App) {
    note_load(a);
    push("[status]");
}

fn in_dir(name: &str) -> PathBuf {
    DIR.with(|d| d.borrow().clone()).unwrap().join(name)
}

fn write_file(name: &str, text: &str) {
    std::fs::write(in_dir(name), text).unwrap();
}

fn check_calls(want: &str) {
    let got = CALLS.with(|c| std::mem::take(&mut *c.borrow_mut()));
    assert_eq!(got, want);
}

/// Spin until calls holds want (at most 5 s)
fn wait_calls(want: &str) {
    wait_for(Duration::from_secs(5), || CALLS.with(|c| c.borrow().as_str() == want));
    check_calls(want);
}

fn tab(i: usize) -> Tab {
    TABS.with_borrow(|t| t[i].clone())
}

fn tab_path(i: usize) -> Vec<u8> {
    tab(i).path.get().unwrap_or_default()
}

fn setup() -> App {
    CALLS.with_borrow_mut(String::clear);
    DIR.with(|d| *d.borrow_mut() = Some(tmp_dir("test-latex-build-XXXXXX")));
    write_file("main.tex", "\\documentclass{article}\n\\begin{document}\n\\input{intro}\n\\end{document}\n");
    write_file("intro.tex", "\\section{Intro}\n");
    write_file("notes.txt", "x");
    let app = app_new();
    APP.set(Some(app));
    app.settings_update(|s| s.latex_on_save = 1);
    app_events_subscribe(app, APP_EVENT_LATEX_SAVED, Some(on_saved));
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, Some(on_stale));
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, Some(on_status));
    if TABS.with_borrow(Vec::is_empty) {
        TABS.set(vec![tab_new(None, None), tab_new(None, None)]);
    }
    for (i, name) in ["intro.tex", "notes.txt"].into_iter().enumerate() {
        tab(i).path.set(Some(in_dir(name).to_str().unwrap().as_bytes()));
    }
    list_set(&app.editors, &[tab(0), tab(1)]);
    app
}

fn teardown() {
    let app = APP.get().expect("the application");
    latex_build_free(app);
    assert!(!latex_build_exists(app));
    assert!(!app.latex_saved_path.is_set());
    spin(50);
    watch_file(app, None);
    preview_state_free(app);
    app.preview_cancellable.clear();
    SEEN_LOAD.take();
    app_events_free(app);
    for i in 0..2 {
        tab(i).path.clear();
    }
    if let Some(dir) = DIR.with(|d| d.borrow_mut().take()) {
        std::fs::remove_dir_all(dir).unwrap();
    }
    CALLS.with_borrow_mut(String::clear);
}

fn saved() {
    if no_display() {
        return;
    }
    let app = setup();
    latex_build_saved(app, Some(&tab_path(0)));
    check_calls("[saved intro.tex]");
    latex_build_saved(app, Some(&tab_path(1))); // not LaTeX
    latex_build_saved(app, None);
    check_calls("");
    let upper = in_dir("A.TEX");
    latex_build_saved(app, upper.to_str().map(str::as_bytes)); // the suffix is .tex, lower case
    app.settings_update(|s| s.latex_on_save = 0);
    latex_build_saved(app, Some(&tab_path(0)));
    check_calls("");
    assert!(crate::support::text(&app.latex_saved_path).as_deref().unwrap().ends_with("intro.tex"));
    teardown();
}

fn show_built() {
    if no_display() {
        return;
    }
    let app = setup();
    write_file("main.pdf", "%PDF");
    let pdf_path = in_dir("main.pdf");
    let pdf = pdf_path.to_str().unwrap().as_bytes();
    preview_state_set_raw(app, 1);
    preview_state_set_zoom(app, 3.0);
    app.file_dirty.set(true);
    latex_build_show_built(app, pdf);
    check_calls("[load main.pdf main.pdf][status]");
    assert_eq!(path(app).as_deref(), Some(pdf));
    assert_eq!(name(app).as_deref(), Some(&b"main.pdf"[..]));
    assert!(preview_state_raw(app) == 0);
    assert!(preview_state_zoom(app) == 1.0);
    assert!(preview_state_from_editor(app) != 0);
    assert!(!app.file_dirty.get());
    // Shown already: reloaded where it is
    preview_state_set_zoom(app, 2.0);
    latex_build_show_built(app, pdf);
    check_calls("[stale]");
    assert!(preview_state_zoom(app) == 2.0);
    // latex_sync told: it follows the preview's changes from then on
    let win = Window::new();
    app.window.set(Some(&win));
    let buffer = TextBuffer::new(None);
    app.buffer.set(Some(&buffer));
    latex_sync_init(app);
    let changed = SignalId::lookup("changed", TextBuffer::static_type()).unwrap();
    let followed = || signal_has_handler_pending(&buffer, changed, None, false);
    assert!(!followed());
    latex_build_show_built(app, pdf);
    check_calls("[stale]");
    assert!(followed());
    latex_sync_free(app);
    app.buffer.clear();
    win.destroy();
    app.window.clear();
    teardown();
}

fn show_pdf() {
    if no_display() {
        return;
    }
    let app = setup();
    // Not built yet: nothing
    app.set_last_focused(Some(&tab(0)));
    latex_build_show_pdf(app, &tab_path(0));
    assert!(latex_build_exists(app));
    spin(300);
    check_calls("");
    // Built: the chapter's main document's PDF is shown
    write_file("main.pdf", "%PDF");
    latex_build_show_pdf(app, &tab_path(0));
    wait_calls("[load main.pdf main.pdf][status]");
    // Shown already: left as it is
    latex_build_show_pdf(app, &tab_path(0));
    spin(300);
    check_calls("");
    // Another tab selected meanwhile
    preview_state::set_file(app, None, None);
    app.set_last_focused(Some(&tab(1)));
    latex_build_show_pdf(app, &tab_path(0));
    spin(300);
    check_calls("");
    // Not LaTeX: no search, the one under way goes on
    latex_build_free(app);
    latex_build_show_pdf(app, &tab_path(1));
    assert!(!latex_build_exists(app));
    app.set_last_focused(Some(&tab(0)));
    latex_build_show_pdf(app, &tab_path(0));
    latex_build_show_pdf(app, &tab_path(1));
    wait_calls("[load main.pdf main.pdf][status]");
    // Another tab's search at once: the first one's answer is dropped
    preview_state::set_file(app, None, None);
    let main_tex = in_dir("main.tex");
    latex_build_show_pdf(app, &tab_path(0));
    latex_build_show_pdf(app, main_tex.to_str().unwrap().as_bytes());
    spin(300);
    check_calls("");
    // Freed meanwhile: nothing comes
    latex_build_show_pdf(app, &tab_path(0));
    latex_build_free(app);
    spin(300);
    check_calls("");
    // The same tab twice: shown once
    latex_build_show_pdf(app, &tab_path(0));
    latex_build_show_pdf(app, &tab_path(0));
    wait_calls("[load main.pdf main.pdf][status]");
    spin(200);
    check_calls("");
    teardown();
}
