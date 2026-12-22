//! latex_sync: the cursor of a focused .tex tab followed (after a pause,
//! "synctex view" run in the PDF's folder, its place shown then again while
//! the pages settle), not without SyncTeX data, for a raw preview, for an
//! unfocused tab or a .txt tab; the same line not asked again but shown;
//! after a compilation the line asked again (keeping the place's height in
//! the preview) and the preview's changes followed; Ctrl+Click on the
//! preview ("synctex edit", the source opened at the line and followed; no
//! Ctrl, Shift, outside a page: nothing); free at any time. A fake
//! "synctex" is first in PATH; the preview is the real PDF preview (pdf.rs)
//! of a PDF of ten pages drawn with cairo: a place shown is seen at its
//! height in the preview (pdf_preview_point_align()), a click is put on a
//! page's picture; gtk_event_controller_get_current_event_state() (the
//! Ctrl key) is hooked (test_hooks::EVENT_CONTROLLER_STATE); the source
//! opens in its tab with the real editor_open_at(). Without poppler only
//! the synctex runs are checked. Needs a display (GTK): skipped without
//! one.

// Without poppler, the helpers of its cases are left unused
#![cfg_attr(not(have_poppler), allow(unused_imports, dead_code))]

use crate::support::display::{self, no_display};
use crate::support::{cstr, owned, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_types::{app_static, AppData, EditorTab};
use lookin::latex::latex_sync::*;
use lookin::preview::pdf::{pdf_preview_point_align, render_pdf_preview};
use lookin::preview::preview_state::{preview_state_free, preview_state_set_detected, preview_state_set_file, preview_state_set_raw};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_double, c_int};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "latex_sync",
    display: true,
    cases: &[
        ("cursor_followed", cursor_followed),
        ("not_followed", not_followed),
        ("after_build", after_build),
        ("ctrl_click", ctrl_click),
    ],
    init: Some(init),
    ..Suite::BASE
};

use lookin::core::file_types::FILE_KIND_PDF;

extern "C" {
    // cairo-pdf.rs (cairo is linked; the crate's binding leaves it out)
    fn cairo_pdf_surface_create(filename: *const c_char, width: c_double, height: c_double) -> *mut gtk4::cairo::ffi::cairo_surface_t;
}

thread_local! {
    static DIR: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static LOG_PATH: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static MODS: Cell<gdk::GdkModifierType> = const { Cell::new(0) };
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    /// EditorTab tabs[2] (g_malloc0'd, freed in teardown)
    static TABS: Cell<*mut EditorTab> = const { Cell::new(null_mut()) };
    static WIN: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
}

fn init() {
    setenv("LANGUAGE", "C");
}

unsafe fn event_state(_c: *mut g::GtkEventController) -> gdk::GdkModifierType {
    MODS.get()
}

const FAKE: &str = "#!/bin/sh\n\
echo \"$*\" >> \"$SYNCTEX_LOG\"\n\
[ \"$PWD\" = \"$SYNC_DIR\" ] || echo \"wrong folder $PWD\" >> \"$SYNCTEX_LOG\"\n\
if [ \"$1\" = view ]; then\n\
  line=${3%%:*}\n\
  echo 'SyncTeX result begin'; echo 'Output:x'\n\
  echo \"Page:$((line + 1))\"; echo 'x:1'; echo \"y:$((line * 10)).5\"; echo 'SyncTeX result end'\n\
else\n\
  echo 'SyncTeX result begin'; echo 'Output:x'; echo 'Input:./ch.tex'; echo 'Line:7'\n\
  echo 'SyncTeX result end'\n\
fi\n";

fn app() -> *mut AppData {
    APP.get()
}

fn dir() -> String {
    DIR.with(|d| d.borrow().to_str().unwrap().to_owned())
}

fn in_dir(name: &str) -> String {
    DIR.with(|d| d.borrow().join(name).to_str().unwrap().to_owned())
}

fn tab(i: usize) -> *mut EditorTab {
    // SAFETY: an index of the array of two tabs
    unsafe { TABS.get().add(i) }
}

fn write_file(name: &str, text: &str) {
    assert!(std::fs::write(in_dir(name), text).is_ok());
}

/// The synctex runs logged since the last call ("" none), the log emptied
fn runs() -> String {
    let log = LOG_PATH.with(|l| l.borrow().clone());
    let Ok(text) = std::fs::read_to_string(&log) else {
        return String::new();
    };
    let _ = std::fs::remove_file(&log);
    text.replace(&dir(), "D")
}

/// The place's height in the preview's view (-1: not on screen)
fn height_of(page: c_int, y: f64) -> f64 {
    // SAFETY: the suite's AppData
    unsafe { pdf_preview_point_align(app(), page, y) }
}

fn vadj() -> *mut g::GtkAdjustment {
    // SAFETY: the preview's text view
    unsafe { g::gtk_scrollable_get_vadjustment((*app()).text_view.ptr().cast()) }
}

/// The preview scrolled to its top (a place shown later moves it)
fn scroll_top() {
    // SAFETY: the preview's adjustment
    unsafe { g::gtk_adjustment_set_value(vadj(), 0.0) };
}

/// The height in the visible text of a point put at height align of the
/// scroll range (the view's top margin is in the range, not in the text)
#[cfg(have_poppler)]
fn seen_at(align: f64) -> f64 {
    // SAFETY: the preview's view and adjustment
    unsafe {
        let mut visible: gdk::GdkRectangle = std::mem::zeroed();
        g::gtk_text_view_get_visible_rect((*app()).text_view.ptr().cast(), &mut visible);
        let page = g::gtk_adjustment_get_page_size(vadj());
        (g::gtk_adjustment_get_value(vadj()) + align * page - visible.y as f64) / visible.height as f64
    }
}

fn iterate() {
    // SAFETY: GTK initialized
    if unsafe { gffi::g_main_context_iteration(null_mut(), 0) } == 0 {
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Spin until the place (page, y) is shown at height align of the preview
/// (at most 5 s); without poppler, a moment
fn wait_shown(page: c_int, y: f64, align: f64) {
    #[cfg(have_poppler)]
    {
        let end = Instant::now() + Duration::from_secs(5);
        while (height_of(page, y) - seen_at(align)).abs() > 0.005 && Instant::now() < end {
            iterate();
        }
        assert!((height_of(page, y) - seen_at(align)).abs() <= 0.005, "{} vs {}", height_of(page, y), seen_at(align));
    }
    #[cfg(not(have_poppler))]
    {
        let _ = (page, y, align);
        let end = Instant::now() + Duration::from_millis(300);
        while Instant::now() < end {
            iterate();
        }
    }
}

/// Spin until a synctex run is logged (at most 5 s)
fn wait_run() {
    let log = LOG_PATH.with(|l| l.borrow().clone());
    let end = Instant::now() + Duration::from_secs(5);
    while !log.exists() && Instant::now() < end {
        iterate();
    }
}

/// The main loop spun for ms (nothing expected meanwhile)
fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        iterate();
    }
}

/// doc.pdf: ten A4 pages
fn make_pdf() {
    use gtk4::cairo::ffi as cairo;
    let path = cstr(&in_dir("doc.pdf"));
    // SAFETY: a PDF surface and its context, released here
    unsafe {
        let s = cairo_pdf_surface_create(path.as_ptr(), 595.0, 842.0);
        let cr = cairo::cairo_create(s);
        for p in 0..10 {
            cairo::cairo_rectangle(cr, 50.0, 50.0 + p as f64 * 60.0, 200.0, 40.0);
            cairo::cairo_fill(cr);
            cairo::cairo_show_page(cr);
        }
        cairo::cairo_destroy(cr);
        cairo::cairo_surface_finish(s);
        cairo::cairo_surface_destroy(s);
    }
}

/// The preview's buffer text
#[cfg(have_poppler)]
fn preview_text() -> String {
    // SAFETY: the preview's buffer; the text owned
    unsafe {
        let mut a: g::GtkTextIter = std::mem::zeroed();
        let mut b: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_bounds((*app()).buffer.ptr(), &mut a, &mut b);
        owned(g::gtk_text_buffer_get_text((*app()).buffer.ptr(), &a, &b, 0)).unwrap()
    }
}

fn setup() {
    let d = tmp_dir("test-latex-sync-XXXXXX");
    DIR.with(|x| *x.borrow_mut() = d.clone());
    let bin = d.join("bin");
    assert!(std::fs::create_dir(&bin).is_ok());
    let fake = bin.join("synctex");
    assert!(std::fs::write(&fake, FAKE).is_ok());
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755));
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    setenv("PATH", &path);
    let log = d.join("log");
    setenv("SYNCTEX_LOG", log.to_str().unwrap());
    LOG_PATH.with(|l| *l.borrow_mut() = log);
    setenv("SYNC_DIR", d.to_str().unwrap());
    write_file("doc.tex", "x");
    write_file("ch.tex", "x");
    make_pdf();
    write_file("doc.synctex.gz", "x");
    write_file("plain.pdf", "x");
    test_hooks_set();

    // SAFETY: a zeroed AppData (as g_new0) and two zeroed tabs, set up as
    // the C test does; the window shown
    unsafe {
        let app = crate::support::app::app_new();
        APP.set(app);
        TABS.set(Box::into_raw(Box::new([EditorTab::default(), EditorTab::default()])).cast::<EditorTab>());
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        const NAMES: [&str; 2] = ["doc.tex", "ch.tex"];
        for (i, name) in NAMES.iter().enumerate() {
            let t = tab(i);
            let p = cstr(&in_dir(name));
            (*t).path.set(lookin::glib::take(gffi::g_strdup(p.as_ptr())).as_deref());
            (*t).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
            g::gtk_text_buffer_set_text((*t).buffer.ptr(), c"a\nb\nc\nd\ne\nf\ng\nh\ni\nj".as_ptr(), -1);
            (*t).view.set_ptr(g::gtk_text_view_new_with_buffer((*t).buffer.ptr()));
            let sw = g::gtk_scrolled_window_new();
            g::gtk_widget_set_size_request(sw, 100, 300);
            g::gtk_scrolled_window_set_child(sw.cast(), (*t).view.ptr());
            // a page of a notebook of its own (editor_open_at() shows it)
            let nb = g::gtk_notebook_new();
            g::gtk_notebook_set_show_tabs(nb.cast(), 0);
            g::gtk_notebook_set_show_border(nb.cast(), 0);
            g::gtk_notebook_append_page(nb.cast(), sw, null_mut());
            (*t).nb.set_ptr(nb);
            (*t).container.set_ptr(sw);
            g::gtk_box_append(bx.cast(), nb);
            (*app).editors = gffi::g_list_append((*app).editors.cast(), t.cast()).cast();
        }
        (*app).text_view.set_ptr(g::gtk_text_view_new());
        (*app).buffer.set_ptr(g::gtk_text_view_get_buffer((*app).text_view.ptr().cast()));
        let preview = g::gtk_scrolled_window_new();
        g::gtk_widget_set_size_request(preview, 300, 300);
        g::gtk_scrolled_window_set_child(preview.cast(), (*app).text_view.ptr());
        g::gtk_box_append(bx.cast(), preview);
        let win = display::window(bx);
        WIN.set(win);
        // Laid out: the views have their height
        let end = Instant::now() + Duration::from_secs(5);
        let mut r: gdk::GdkRectangle = std::mem::zeroed();
        while r.height == 0 && Instant::now() < end {
            gffi::g_main_context_iteration(null_mut(), 0);
            g::gtk_text_view_get_visible_rect((*tab(1)).view.ptr().cast(), &mut r);
        }
        (*app).window.set_ptr(win.cast());
        // The PDF previewed, its ten pages shown
        let pdf = cstr(&in_dir("doc.pdf"));
        preview_state_set_file(app, pdf.as_ptr(), c"doc.pdf".as_ptr());
        preview_state_set_detected(app, FILE_KIND_PDF, null(), null());
        render_pdf_preview(app, c"doc.pdf".as_ptr(), pdf.as_ptr());
    }
    #[cfg(have_poppler)]
    {
        let end = Instant::now() + Duration::from_secs(10);
        let mut text = preview_text();
        while !text.contains("Page 10 of 10") && Instant::now() < end {
            iterate();
            text = preview_text();
        }
        assert!(text.contains("Page 10 of 10"));
        spin(100); // laid out
    }
    scroll_top();
}

fn test_hooks_set() {
    lookin::test_hooks::EVENT_CONTROLLER_STATE.set(Some(event_state));
}

fn teardown() {
    let app = app();
    // SAFETY: the suite's AppData, tabs and window, freed here
    unsafe {
        latex_sync_free(app);
        spin(50);
        if !(*app).preview_cancellable.ptr().is_null() {
            gio::g_cancellable_cancel((*app).preview_cancellable.ptr().cast());
        }
        spin(50);
        g::gtk_window_destroy(WIN.get().cast());
        for i in 0..2 {
            let t = tab(i);
            if !(*t).buffer.ptr().is_null() {
                gobject::g_object_unref((*t).buffer.ptr().cast());
                (*t).buffer.clear();
            }
            (*t).path.clear();
        }
        if !(*app).preview_cancellable.ptr().is_null() {
            (*app).preview_cancellable.clear();
            (*app).preview_cancellable.clear();
        }
        preview_state_set_file(app, null(), null());
        preview_state_free(app);
        gffi::g_list_free((*app).editors.cast());
        drop(Box::from_raw(TABS.get().cast::<[EditorTab; 2]>()));
    }
    let status = std::process::Command::new("/bin/sh").arg("-c").arg(format!("rm -rf '{}'", dir())).status();
    assert!(status.is_ok_and(|s| s.success()));
}

fn move_to(t: usize, line: c_int) {
    // SAFETY: the tab's buffer
    unsafe {
        let mut it: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_iter_at_line((*tab(t)).buffer.ptr(), &mut it, line);
        g::gtk_text_buffer_place_cursor((*tab(t)).buffer.ptr(), &it);
    }
}

fn focus(t: usize) {
    // SAFETY: the tab's view
    unsafe {
        let v = (*tab(t)).view.ptr();
        g::gtk_widget_grab_focus(v);
        let end = Instant::now() + Duration::from_secs(2);
        while g::gtk_widget_has_focus(v) == 0 && Instant::now() < end {
            gffi::g_main_context_iteration(null_mut(), 0);
        }
        assert!(g::gtk_widget_has_focus(v) != 0);
    }
}

/// The height of line in the tab's view as cursor_align() reckons it
fn line_align(t: usize, line: c_int) -> f64 {
    // SAFETY: the tab's buffer and view
    unsafe {
        let mut it: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_iter_at_line((*tab(t)).buffer.ptr(), &mut it, line);
        let mut visible: gdk::GdkRectangle = std::mem::zeroed();
        let mut at: gdk::GdkRectangle = std::mem::zeroed();
        g::gtk_text_view_get_visible_rect((*tab(t)).view.ptr().cast(), &mut visible);
        g::gtk_text_view_get_iter_location((*tab(t)).view.ptr().cast(), &it, &mut at);
        assert!(visible.height > 0);
        ((at.y - visible.y) as f64 / visible.height as f64).clamp(0.0, 1.0)
    }
}

/// The place of line (the fake: page line + 1 from 0, y 10 * (line + 1) +
/// 0.5) shown at the height of the line in the tab's view
fn wait_line_shown(t: usize, line: c_int) {
    wait_shown(line + 1, (line + 1) as f64 * 10.0 + 0.5, line_align(t, line));
}

/// The preview not scrolled for a while (it was at its top)
fn still_at_top(ms: u64) {
    spin(ms);
    // SAFETY: the preview's adjustment
    assert_eq!(unsafe { g::gtk_adjustment_get_value(vadj()) }, 0.0);
}

fn cursor_followed() {
    if no_display() {
        return;
    }
    setup();
    // SAFETY: the suite's AppData
    unsafe {
        latex_sync_init(app());
        latex_sync_init(app()); // once
        assert!(latex_sync_exists(app_static(app())));
    }
    focus(1); // the first view may have the focus already
    focus(0);
    move_to(0, 3);
    wait_run();
    wait_line_shown(0, 3);
    assert_eq!(runs(), "view -i 4:0:D/doc.tex -o D/doc.pdf\n");

    // The same line: shown again, not asked
    scroll_top();
    move_to(0, 4);
    move_to(0, 3);
    wait_line_shown(0, 3);
    spin(250);
    assert_eq!(runs(), "");

    // Not focused: the tab that has the cursor is not followed
    scroll_top();
    move_to(1, 2);
    still_at_top(300);
    assert_eq!(runs(), "");
    teardown();
}

fn set_file(name: &str, shown: &std::ffi::CStr) {
    let p = cstr(&in_dir(name));
    // SAFETY: the suite's AppData, C strings
    unsafe { preview_state_set_file(app(), p.as_ptr(), shown.as_ptr()) };
}

fn not_followed() {
    if no_display() {
        return;
    }
    setup();
    // SAFETY: the suite's AppData
    unsafe { latex_sync_init(app()) };
    focus(1);
    focus(0);
    // No SyncTeX data
    set_file("plain.pdf", c"plain.pdf");
    move_to(0, 5);
    still_at_top(300);
    // Raw
    set_file("doc.pdf", c"doc.pdf");
    // SAFETY: the suite's AppData
    unsafe { preview_state_set_raw(app(), 1) };
    move_to(0, 6);
    still_at_top(300);
    // SAFETY: the suite's AppData
    unsafe { preview_state_set_raw(app(), 0) };
    // Not a .tex file
    let p = cstr(&in_dir("notes.txt"));
    // SAFETY: the tab's path replaced
    unsafe {
        (*tab(0)).path.set(lookin::glib::take(gffi::g_strdup(p.as_ptr())).as_deref());
    }
    focus(1);
    focus(0);
    move_to(0, 2);
    still_at_top(300);
    assert_eq!(runs(), "");
    teardown();
}

fn after_build() {
    if no_display() {
        return;
    }
    setup();
    // SAFETY: the suite's AppData
    unsafe {
        latex_sync_init(app());
        latex_sync_after_build(app()); // nothing followed yet, no tab: no run
    }
    still_at_top(200);
    assert_eq!(runs(), "");
    // SAFETY: the suite's AppData
    unsafe { (*app()).last_focused_editor = tab(1) };
    move_to(1, 1);
    // SAFETY: the suite's AppData
    unsafe { latex_sync_after_build(app()) }; // follows the last tab, asks at once
    wait_run();
    wait_line_shown(1, 1);
    assert_eq!(runs(), "view -i 2:0:D/ch.tex -o D/doc.pdf\n");
    #[cfg(have_poppler)]
    {
        use lookin::preview::pdf::pdf_preview_show_point;
        // Again on the same line: forced, the place kept at its height (the
        // preview scrolled meanwhile: shown there again)
        // SAFETY: the suite's AppData
        assert!(unsafe { pdf_preview_show_point(app(), 2, 20.5, 0.6) });
        let keep = height_of(2, 20.5);
        assert!(keep > 0.5);
        // SAFETY: the suite's AppData
        unsafe { latex_sync_after_build(app()) };
        scroll_top();
        wait_run();
        wait_shown(2, 20.5, keep);
        assert_eq!(runs(), "view -i 2:0:D/ch.tex -o D/doc.pdf\n");
        // The preview's changes are followed: the place shown again
        spin(500); // the settling shows done
        scroll_top();
        // SAFETY: the preview's buffer
        unsafe {
            let mut end: g::GtkTextIter = std::mem::zeroed();
            g::gtk_text_buffer_get_end_iter((*app()).buffer.ptr(), &mut end);
            g::gtk_text_buffer_insert((*app()).buffer.ptr(), &mut end, c"page\n".as_ptr(), -1);
        }
        wait_shown(2, 20.5, keep);
    }
    teardown();
}

#[cfg(have_poppler)]
fn press(x: c_int, y: c_int) {
    let mut i = 0;
    loop {
        // SAFETY: the view's controllers (kept by it); pressed (gint,
        // gdouble, gdouble)
        unsafe {
            let list = g::gtk_widget_observe_controllers((*app()).text_view.ptr());
            let c = gio::g_list_model_get_item(list, i);
            gobject::g_object_unref(list.cast());
            assert!(!c.is_null());
            gobject::g_object_unref(c.cast());
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0 {
                gobject::g_signal_emit_by_name(c.cast(), c"pressed".as_ptr(), 1 as c_int, x as f64, y as f64);
                return;
            }
        }
        i += 1;
    }
}

fn ctrl_click() {
    if no_display() {
        return;
    }
    #[cfg(not(have_poppler))]
    crate::support::skip("no PDF pages without poppler");
    #[cfg(have_poppler)]
    ctrl_click_poppler();
}

#[cfg(have_poppler)]
fn insert_line(t: usize) -> (c_int, c_int) {
    // SAFETY: the tab's buffer
    unsafe {
        let mut at: g::GtkTextIter = std::mem::zeroed();
        let b = (*tab(t)).buffer.ptr();
        g::gtk_text_buffer_get_iter_at_mark(b, &mut at, g::gtk_text_buffer_get_insert(b));
        (g::gtk_text_iter_get_line(&at), g::gtk_text_iter_get_line_offset(&at))
    }
}

#[cfg(have_poppler)]
fn ctrl_click_poppler() {
    use lookin::latex::latex_synctex::edit_arg;
    use lookin::preview::pdf::pdf_preview_show_point;
    setup();
    let app = app();
    // SAFETY: the suite's AppData
    unsafe {
        latex_sync_attach_preview(app); // not initialised: nothing
        assert!(!latex_sync_exists(app_static(app)));
        latex_sync_init(app);
        latex_sync_attach_preview(app);
    }
    focus(1);
    focus(0); // doc.tex followed
    // A point of the second page's picture (its left half), in the view's
    // coordinates, and that point in PDF points
    // SAFETY: the suite's AppData, its buffer and view; the picture's
    // scale a gdouble kept on it
    let (x, y, py, want_edit) = unsafe {
        assert!(pdf_preview_show_point(app, 1, 0.0, 0.1));
        let mut it: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_start_iter((*app).buffer.ptr(), &mut it);
        let mut n = 0;
        let mut picture: *mut gdk::GdkPaintable = null_mut();
        loop {
            let p = g::gtk_text_iter_get_paintable(&it);
            if !p.is_null() && !gobject::g_object_get_data(p.cast(), c"pdf-page-scale".as_ptr()).is_null() {
                let hit = n == 1;
                n += 1;
                if hit {
                    picture = p;
                }
            }
            if !picture.is_null() || g::gtk_text_iter_forward_char(&mut it) == 0 {
                break;
            }
        }
        assert!(!picture.is_null());
        let scale = *(gobject::g_object_get_data(picture.cast(), c"pdf-page-scale".as_ptr()) as *const f64);
        let mut r: gdk::GdkRectangle = std::mem::zeroed();
        g::gtk_text_view_get_iter_location((*app).text_view.ptr().cast(), &it, &mut r);
        let bx = r.x + 20;
        let by = r.y + r.height - gdk::gdk_paintable_get_intrinsic_height(picture) + 30;
        let (mut x, mut y): (c_int, c_int) = (0, 0);
        g::gtk_text_view_buffer_to_window_coords((*app).text_view.ptr().cast(), g::GTK_TEXT_WINDOW_WIDGET, bx, by, &mut x, &mut y);
        let py = 30.0 / scale;
        let arg = String::from_utf8(edit_arg(1, 20.0 / scale, py, in_dir("doc.pdf").as_bytes())).unwrap();
        let want_edit = format!("edit -o {arg}\n").replace(&dir(), "D");
        (x, y, py, want_edit)
    };

    // No Ctrl, Ctrl+Shift, outside the pages: nothing
    MODS.set(0);
    press(x, y);
    MODS.set(gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK);
    press(x, y);
    MODS.set(gdk::GDK_CONTROL_MASK);
    press(5, 5); // the header
    spin(200);
    assert_eq!(runs(), "");
    press(x, y);
    // ch.tex opened at line 6 (the real editor_open_at())
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        // SAFETY: GTK initialized
        unsafe { gffi::g_main_context_iteration(null_mut(), 0) };
        if insert_line(1).0 == 6 || Instant::now() >= until {
            break;
        }
    }
    assert_eq!(insert_line(1), (6, 0));
    // SAFETY: the suite's AppData
    assert!(unsafe { (*app).last_focused_editor } == tab(1));
    assert_eq!(runs(), want_edit);
    // ch.tex is followed now (doc.tex had the focus): a compilation asks
    // for its cursor's line (7, where the click opened it), at the height
    // of the place clicked
    // SAFETY: the suite's AppData
    assert!(unsafe { pdf_preview_show_point(app, 1, py, 0.4) });
    let keep = height_of(1, py);
    assert!(keep > 0.3);
    // SAFETY: the suite's AppData
    unsafe { latex_sync_after_build(app) };
    wait_run();
    wait_shown(7, 70.5, keep);
    assert_eq!(runs(), "view -i 7:0:D/ch.tex -o D/doc.pdf\n");
    // Freed while a click's run is under way: ch.tex not opened again
    spin(500); // the settling shows done
    move_to(1, 0);
    MODS.set(gdk::GDK_CONTROL_MASK);
    press(x, y);
    // SAFETY: the suite's AppData
    unsafe {
        latex_sync_free(app);
        assert!(!latex_sync_exists(app_static(app)));
    }
    spin(300);
    assert_eq!(insert_line(1).0, 0);
    // SAFETY: the suite's AppData, NULL
    unsafe {
        latex_sync_free(app);
        latex_sync_free(null_mut());
    }
    teardown();
}

