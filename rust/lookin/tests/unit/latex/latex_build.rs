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

use lookin::core::app_types::App;
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_STATUS_CHANGED};
use lookin::core::app_types::{app_static, AppData, EditorTab};
use lookin::explorer::fs_watch::monitor_file;
use lookin::latex::latex_build::*;
use lookin::latex::latex_sync::{latex_sync_free, latex_sync_init};
use lookin::preview::preview_state::*;
use std::cell::{Cell, RefCell};
use std::ffi::c_char;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use lookin::core::app_events::{APP_EVENT_LATEX_SAVED, APP_EVENT_PREVIEW_STALE};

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
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    /// Two editor tabs (zeroed, g_malloc0), their paths set by setup()
    static TABS: Cell<[*mut EditorTab; 2]> = const { Cell::new([null_mut(); 2]) };
    /// The preview job seen last (a reference)
    static SEEN_LOAD: Cell<*mut gio::GCancellable> = const { Cell::new(null_mut()) };
}

fn push(s: &str) {
    CALLS.with(|c| c.borrow_mut().push_str(s));
}

fn base(p: *const c_char) -> String {
    // SAFETY: a C string
    let s = unsafe { borrowed(p) }.unwrap();
    Path::new(s).file_name().unwrap().to_str().unwrap().to_string()
}

/// A new preview job since the last status: the file loaded (the state
/// names it then), its job cancelled (its result dropped, there is no
/// viewer)
unsafe fn note_load(a: *mut AppData) {
    // SAFETY: the case's AppData; the job referenced while seen
    unsafe {
        let job = (*a).preview_cancellable.ptr();
        if job.is_null() || job == SEEN_LOAD.get() {
            return;
        }
        gobject::g_object_ref(job.cast());
        let old = SEEN_LOAD.replace(job);
        if !old.is_null() {
            gobject::g_object_unref(old.cast());
        }
        push(&format!("[load {} {}]", borrowed(preview_state_name(app_static(a))).unwrap(), base(preview_state_path(app_static(a)))));
        gio::g_cancellable_cancel(job);
    }
}

fn on_saved(a: App) {
    // SAFETY: the case's AppData
    push(&format!("[saved {}]", base(a.latex_saved_path.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr))));
}

fn on_stale(_a: App) {
    push("[stale]");
}

fn on_status(a: App) {
    // SAFETY: the case's AppData
    unsafe { note_load(a.as_raw()) };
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
    let end = Instant::now() + Duration::from_secs(5);
    while CALLS.with(|c| c.borrow().as_str() != want) && Instant::now() < end {
        crate::support::iterate(false);
    }
    check_calls(want);
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn tab(i: usize) -> *mut EditorTab {
    TABS.get()[i]
}

fn tab_path(i: usize) -> std::ffi::CString {
    // SAFETY: a tab of setup()
    unsafe { (*tab(i)).path.cstring() }.unwrap_or_default()
}

fn setup() -> *mut AppData {
    CALLS.with(|c| c.borrow_mut().clear());
    DIR.with(|d| *d.borrow_mut() = Some(tmp_dir("test-latex-build-XXXXXX")));
    write_file("main.tex", "\\documentclass{article}\n\\begin{document}\n\\input{intro}\n\\end{document}\n");
    write_file("intro.tex", "\\section{Intro}\n");
    write_file("notes.txt", "x");
    // SAFETY: a zeroed AppData (as g_new0) and two zeroed tabs (as static
    // ones)
    unsafe {
        let app = crate::support::app::app_new();
        APP.set(app);
        (*app).settings_update(|s| s.latex_on_save = 1);
        app_events_subscribe(app_static(app), APP_EVENT_LATEX_SAVED, Some(on_saved));
        app_events_subscribe(app_static(app), APP_EVENT_PREVIEW_STALE, Some(on_stale));
        app_events_subscribe(app_static(app), APP_EVENT_STATUS_CHANGED, Some(on_status));
        if TABS.get()[0].is_null() {
            TABS.set([crate::support::editor::tab_new(null_mut(), None), crate::support::editor::tab_new(null_mut(), None)]);
        }
        (*tab(0)).path.set(lookin::glib::take(gffi::g_strdup(cstr(in_dir("intro.tex").to_str().unwrap()).as_ptr())).as_deref());
        (*tab(1)).path.set(lookin::glib::take(gffi::g_strdup(cstr(in_dir("notes.txt").to_str().unwrap()).as_ptr())).as_deref());
        crate::support::editor::list_set(&(*app).editors, &[tab(0), tab(1)]);
        app
    }
}

fn teardown() {
    let app = APP.get();
    // SAFETY: the AppData of setup(), not used after
    unsafe {
        latex_build_free(app_static(app));
        assert!(!latex_build_exists(app_static(app)));
        assert!(!(*app).latex_saved_path.is_set());
        spin(50);
        monitor_file(app_static(app), null());
        preview_state_free(app_static(app));
        if !(*app).preview_cancellable.ptr().is_null() {
            (*app).preview_cancellable.clear();
            (*app).preview_cancellable.clear();
        }
        let seen = SEEN_LOAD.replace(null_mut());
        if !seen.is_null() {
            gobject::g_object_unref(seen.cast());
        }
        app_events_free(app_static(app));
        for i in 0..2 {
            (*tab(i)).path.clear();
            (*tab(i)).path.clear();
        }
    }
    if let Some(dir) = DIR.with(|d| d.borrow_mut().take()) {
        std::fs::remove_dir_all(dir).unwrap();
    }
    CALLS.with(|c| c.borrow_mut().clear());
}

fn saved() {
    if no_display() {
        return;
    }
    let app = setup();
    // SAFETY (the calls of the case): the AppData of setup(), C strings
    unsafe {
        latex_build_saved(app_static(app), tab_path(0).as_ptr());
        check_calls("[saved intro.tex]");
        latex_build_saved(app_static(app), tab_path(1).as_ptr()); // not LaTeX
        latex_build_saved(app_static(app), null());
        check_calls("");
        let upper = cstr(in_dir("A.TEX").to_str().unwrap());
        latex_build_saved(app_static(app), upper.as_ptr()); // the suffix is .tex, lower case
        (*app).settings_update(|s| s.latex_on_save = 0);
        latex_build_saved(app_static(app), tab_path(0).as_ptr());
        check_calls("");
        assert!(crate::support::text(&(*app).latex_saved_path).as_deref().unwrap().ends_with("intro.tex"));
    }
    teardown();
}

fn show_built() {
    if no_display() {
        return;
    }
    let app = setup();
    write_file("main.pdf", "%PDF");
    let pdf_path = in_dir("main.pdf");
    let pdf = cstr(pdf_path.to_str().unwrap());
    // SAFETY (the calls of the case): the AppData of setup(), C strings
    unsafe {
        preview_state_set_raw(app_static(app), 1);
        preview_state_set_zoom(app_static(app), 3.0);
        (*app).file_dirty.set(true);
        latex_build_show_built(app_static(app), pdf.as_ptr());
        check_calls("[load main.pdf main.pdf][status]");
        assert_eq!(borrowed(preview_state_path(app_static(app))), pdf_path.to_str());
        assert_eq!(borrowed(preview_state_name(app_static(app))), Some("main.pdf"));
        assert!(preview_state_raw(app_static(app)) == 0);
        assert!(preview_state_zoom(app_static(app)) == 1.0);
        assert!(preview_state_from_editor(app_static(app)) != 0);
        assert!(!(*app).file_dirty.get());
        // Shown already: reloaded where it is
        preview_state_set_zoom(app_static(app), 2.0);
        latex_build_show_built(app_static(app), pdf.as_ptr());
        check_calls("[stale]");
        assert!(preview_state_zoom(app_static(app)) == 2.0);
        latex_build_show_built(app_static(app), null());
        check_calls("");
        // latex_sync told: it follows the preview's changes from then on
        let win = g::gtk_window_new();
        (*app).window.set_ptr(win.cast());
        (*app).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        latex_sync_init(app_static(app));
        let changed = gobject::g_signal_lookup(c"changed".as_ptr(), g::gtk_text_buffer_get_type());
        assert!(gobject::g_signal_has_handler_pending((*app).buffer.ptr().cast(), changed, 0, 0) == 0);
        latex_build_show_built(app_static(app), pdf.as_ptr());
        check_calls("[stale]");
        assert!(gobject::g_signal_has_handler_pending((*app).buffer.ptr().cast(), changed, 0, 0) != 0);
        latex_sync_free(app_static(app));
        gobject::g_object_unref((*app).buffer.ptr().cast());
        (*app).buffer.clear();
        g::gtk_window_destroy(win.cast());
        (*app).window.clear();
    }
    teardown();
}

fn show_pdf() {
    if no_display() {
        return;
    }
    let app = setup();
    // SAFETY (the calls of the case): the AppData of setup(), its tabs, C
    // strings
    unsafe {
        // Not built yet: nothing
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(tab(0))));
        latex_build_show_pdf(app_static(app), tab_path(0).as_ptr());
        assert!(latex_build_exists(app_static(app)));
        spin(300);
        check_calls("");
        // Built: the chapter's main document's PDF is shown
        write_file("main.pdf", "%PDF");
        latex_build_show_pdf(app_static(app), tab_path(0).as_ptr());
        wait_calls("[load main.pdf main.pdf][status]");
        // Shown already: left as it is
        latex_build_show_pdf(app_static(app), tab_path(0).as_ptr());
        spin(300);
        check_calls("");
        // Another tab selected meanwhile
        preview_state_set_file(app_static(app), null(), null());
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(tab(1))));
        latex_build_show_pdf(app_static(app), tab_path(0).as_ptr());
        spin(300);
        check_calls("");
        // Not LaTeX, NULL: no search, the one under way goes on
        latex_build_free(app_static(app));
        latex_build_show_pdf(app_static(app), tab_path(1).as_ptr());
        latex_build_show_pdf(app_static(app), null());
        assert!(!latex_build_exists(app_static(app)));
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(tab(0))));
        latex_build_show_pdf(app_static(app), tab_path(0).as_ptr());
        latex_build_show_pdf(app_static(app), tab_path(1).as_ptr());
        wait_calls("[load main.pdf main.pdf][status]");
        // Another tab's search at once: the first one's answer is dropped
        preview_state_set_file(app_static(app), null(), null());
        let main_tex = cstr(in_dir("main.tex").to_str().unwrap());
        latex_build_show_pdf(app_static(app), tab_path(0).as_ptr());
        latex_build_show_pdf(app_static(app), main_tex.as_ptr());
        spin(300);
        check_calls("");
        // Freed meanwhile: nothing comes
        latex_build_show_pdf(app_static(app), tab_path(0).as_ptr());
        latex_build_free(app_static(app));
        spin(300);
        check_calls("");
        // The same tab twice: shown once
        latex_build_show_pdf(app_static(app), tab_path(0).as_ptr());
        latex_build_show_pdf(app_static(app), tab_path(0).as_ptr());
        wait_calls("[load main.pdf main.pdf][status]");
        spin(200);
        check_calls("");
    }
    teardown();
}
