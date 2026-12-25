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

use crate::support::app::{app_new, text_view};
use crate::support::display::no_display;
use crate::support::editor::{list_push, tab_new};
#[cfg(have_poppler)]
use crate::support::gui::{buffer_text, controllers};
use crate::support::gui::{pdf_surface, to, window};
use crate::support::{setenv, tmp_dir, wait_for, Suite};
use gtk4::gdk::ModifierType;
use gtk4::prelude::*;
use gtk4::{Adjustment, Label, Notebook, Orientation, ScrolledWindow, TextBuffer, TextView, Window};
use lookin::core::app_types::{App, Tab};
use lookin::core::file_types::FILE_KIND_PDF;
use lookin::latex::latex_sync::*;
use lookin::preview::pdf::{pdf_preview_point_align, render_pdf_preview};
use lookin::preview::preview_state::{self, preview_state_free, preview_state_set_raw};
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::path::PathBuf;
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

thread_local! {
    static DIR: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static LOG_PATH: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static MODS: Cell<ModifierType> = const { Cell::new(ModifierType::empty()) };
    static APP: Cell<Option<App>> = const { Cell::new(None) };
    static TABS: RefCell<Vec<Tab>> = const { RefCell::new(Vec::new()) };
    static WIN: RefCell<Option<Window>> = const { RefCell::new(None) };
}

fn init() {
    setenv("LANGUAGE", "C");
}

fn event_state() -> ModifierType {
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

fn app() -> App {
    APP.get().expect("the application")
}

fn dir() -> String {
    DIR.with(|d| d.borrow().to_str().unwrap().to_owned())
}

fn in_dir(name: &str) -> String {
    DIR.with(|d| d.borrow().join(name).to_str().unwrap().to_owned())
}

fn tab(i: usize) -> Tab {
    TABS.with_borrow(|t| t[i].clone())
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
    pdf_preview_point_align(app(), page, y)
}

fn preview() -> TextView {
    to(app().text_view.get().unwrap())
}

fn preview_buffer() -> TextBuffer {
    app().buffer.get().unwrap()
}

fn tab_view(i: usize) -> TextView {
    to(tab(i).view.get().unwrap())
}

fn tab_buffer(i: usize) -> TextBuffer {
    tab(i).buffer.get().unwrap()
}

fn vadj() -> Adjustment {
    preview().vadjustment().unwrap()
}

/// The preview scrolled to its top (a place shown later moves it)
fn scroll_top() {
    vadj().set_value(0.0);
}

/// The height in the visible text of a point put at height align of the
/// scroll range (the view's top margin is in the range, not in the text)
#[cfg(have_poppler)]
fn seen_at(align: f64) -> f64 {
    let (visible, adj) = (preview().visible_rect(), vadj());
    (adj.value() + align * adj.page_size() - visible.y() as f64) / visible.height() as f64
}

fn iterate() {
    if !crate::support::iterate(false) {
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
    let surface = pdf_surface(in_dir("doc.pdf"), 595.0, 842.0);
    let cr = gtk4::cairo::Context::new(&surface).unwrap();
    for p in 0..10 {
        cr.rectangle(50.0, 50.0 + p as f64 * 60.0, 200.0, 40.0);
        cr.fill().unwrap();
        cr.show_page().unwrap();
    }
    drop(cr);
    surface.finish();
}

/// The preview's buffer text
#[cfg(have_poppler)]
fn preview_text() -> String {
    buffer_text(&preview_buffer(), false)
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

    let app = app_new();
    APP.set(Some(app));
    TABS.set(vec![tab_new(None, None), tab_new(None, None)]);
    let bx = gtk4::Box::new(Orientation::Horizontal, 0);
    for (i, name) in ["doc.tex", "ch.tex"].into_iter().enumerate() {
        let t = tab(i);
        t.path.set(Some(in_dir(name).as_bytes()));
        let buffer = TextBuffer::new(None);
        buffer.set_text("a\nb\nc\nd\ne\nf\ng\nh\ni\nj");
        t.buffer.set(Some(&buffer));
        let view = TextView::with_buffer(&buffer);
        t.view.set(Some(view.upcast_ref()));
        let sw = ScrolledWindow::new();
        sw.set_size_request(100, 300);
        sw.set_child(Some(&view));
        // a page of a notebook of its own (editor_open_at() shows it)
        let nb = Notebook::new();
        nb.set_show_tabs(false);
        nb.set_show_border(false);
        nb.append_page(&sw, None::<&Label>);
        t.nb.set(Some(nb.upcast_ref()));
        t.container.set(Some(sw.upcast_ref()));
        bx.append(&nb);
        list_push(&app.editors, &t);
    }
    let sw = ScrolledWindow::new();
    sw.set_size_request(300, 300);
    sw.set_child(Some(&text_view(app)));
    bx.append(&sw);
    let win = window(&bx);
    app.window.set(Some(&win));
    WIN.set(Some(win));
    // Laid out: the views have their height
    wait_for(Duration::from_secs(5), || tab_view(1).visible_rect().height() != 0);
    // The PDF previewed, its ten pages shown
    set_file("doc.pdf", "doc.pdf");
    preview_state::set_detected(app, FILE_KIND_PDF, None, None);
    render_pdf_preview(app, b"doc.pdf", in_dir("doc.pdf").as_bytes());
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
    latex_sync_free(app);
    spin(50);
    if let Some(job) = app.preview_cancellable.get() {
        job.cancel();
    }
    spin(50);
    WIN.take().expect("the window").destroy();
    app.preview_cancellable.clear();
    preview_state::set_file(app, None, None);
    preview_state_free(app);
    app.editors.borrow_mut().clear();
    TABS.take();
    let status = std::process::Command::new("/bin/sh").arg("-c").arg(format!("rm -rf '{}'", dir())).status();
    assert!(status.is_ok_and(|s| s.success()));
}

fn move_to(t: usize, line: c_int) {
    let b = tab_buffer(t);
    b.place_cursor(&b.iter_at_line(line).unwrap());
}

fn focus(t: usize) {
    let v = tab_view(t);
    v.grab_focus();
    assert!(wait_for(Duration::from_secs(2), || v.has_focus()));
}

/// The height of line in the tab's view as cursor_align() reckons it
fn line_align(t: usize, line: c_int) -> f64 {
    let v = tab_view(t);
    let (visible, at) = (v.visible_rect(), v.iter_location(&tab_buffer(t).iter_at_line(line).unwrap()));
    assert!(visible.height() > 0);
    ((at.y() - visible.y()) as f64 / visible.height() as f64).clamp(0.0, 1.0)
}

/// The place of line (the fake: page line + 1 from 0, y 10 * (line + 1) +
/// 0.5) shown at the height of the line in the tab's view
fn wait_line_shown(t: usize, line: c_int) {
    wait_shown(line + 1, (line + 1) as f64 * 10.0 + 0.5, line_align(t, line));
}

/// The preview not scrolled for a while (it was at its top)
fn still_at_top(ms: u64) {
    spin(ms);
    assert_eq!(vadj().value(), 0.0);
}

fn cursor_followed() {
    if no_display() {
        return;
    }
    setup();
    latex_sync_init(app());
    latex_sync_init(app()); // once
    assert!(latex_sync_exists(app()));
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

fn set_file(name: &str, shown: &str) {
    preview_state::set_file(app(), Some(in_dir(name).as_bytes()), Some(shown.as_bytes()));
}

fn not_followed() {
    if no_display() {
        return;
    }
    setup();
    latex_sync_init(app());
    focus(1);
    focus(0);
    // No SyncTeX data
    set_file("plain.pdf", "plain.pdf");
    move_to(0, 5);
    still_at_top(300);
    // Raw
    set_file("doc.pdf", "doc.pdf");
    preview_state_set_raw(app(), true);
    move_to(0, 6);
    still_at_top(300);
    preview_state_set_raw(app(), false);
    // Not a .tex file
    tab(0).path.set(Some(in_dir("notes.txt").as_bytes()));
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
    latex_sync_init(app());
    latex_sync_after_build(app()); // nothing followed yet, no tab: no run;
    still_at_top(200);
    assert_eq!(runs(), "");
    app().set_last_focused(Some(&tab(1)));
    move_to(1, 1);
    latex_sync_after_build(app()); // follows the last tab, asks at once
    wait_run();
    wait_line_shown(1, 1);
    assert_eq!(runs(), "view -i 2:0:D/ch.tex -o D/doc.pdf\n");
    #[cfg(have_poppler)]
    {
        use lookin::preview::pdf::pdf_preview_show_point;
        // Again on the same line: forced, the place kept at its height (the
        // preview scrolled meanwhile: shown there again)
        assert!(pdf_preview_show_point(app(), 2, 20.5, 0.6));
        let keep = height_of(2, 20.5);
        assert!(keep > 0.5);
        latex_sync_after_build(app());
        scroll_top();
        wait_run();
        wait_shown(2, 20.5, keep);
        assert_eq!(runs(), "view -i 2:0:D/ch.tex -o D/doc.pdf\n");
        // The preview's changes are followed: the place shown again
        spin(500); // the settling shows done
        scroll_top();
        preview_buffer().insert(&mut preview_buffer().end_iter(), "page\n");
        wait_shown(2, 20.5, keep);
    }
    teardown();
}

#[cfg(have_poppler)]
fn press(x: c_int, y: c_int) {
    let click = controllers::<gtk4::GestureClick>(preview()).swap_remove(0);
    crate::support::gui::press(&click, 1, x as f64, y as f64);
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
    let b = tab_buffer(t);
    let at = b.iter_at_mark(&b.get_insert());
    (at.line(), at.line_offset())
}

#[cfg(have_poppler)]
fn ctrl_click_poppler() {
    use lookin::latex::latex_synctex::edit_arg;
    use lookin::preview::pdf::pdf_preview_show_point;
    use lookin::preview::pdf_page::PdfPage;
    setup();
    let app = app();
    latex_sync_attach_preview(app); // not initialised: nothing
    assert!(!latex_sync_exists(app));
    latex_sync_init(app);
    latex_sync_attach_preview(app);
    focus(1);
    focus(0); // doc.tex followed
              // A point of the second page's picture (its left half), in the view's
              // coordinates, and that point in PDF points
    assert!(pdf_preview_show_point(app, 1, 0.0, 0.1));
    let mut it = preview_buffer().start_iter();
    let mut pages = Vec::new();
    while pages.len() < 2 {
        pages.extend(it.paintable().and_downcast::<PdfPage>().map(|p| (p, it)));
        assert!(it.forward_char());
    }
    let (page, it) = pages.remove(1);
    let scale = page.scale();
    let r = preview().iter_location(&it);
    let (bx, by) = (r.x() + 20, r.y() + r.height() - page.intrinsic_height() + 30);
    let (x, y) = preview().buffer_to_window_coords(gtk4::TextWindowType::Widget, bx, by);
    let py = 30.0 / scale;
    let arg = String::from_utf8(edit_arg(1, 20.0 / scale, py, in_dir("doc.pdf").as_bytes())).unwrap();
    let want_edit = format!("edit -o {arg}\n").replace(&dir(), "D");

    // No Ctrl, Ctrl+Shift, outside the pages: nothing
    MODS.set(ModifierType::empty());
    press(x, y);
    MODS.set(ModifierType::CONTROL_MASK | ModifierType::SHIFT_MASK);
    press(x, y);
    MODS.set(ModifierType::CONTROL_MASK);
    press(5, 5); // the header
    spin(200);
    assert_eq!(runs(), "");
    press(x, y);
    // ch.tex opened at line 6 (the real editor_open_at())
    wait_for(Duration::from_secs(5), || insert_line(1).0 == 6);
    assert_eq!(insert_line(1), (6, 0));
    assert!(crate::support::editor::is_tab(app.last_focused(), &tab(1)));
    assert_eq!(runs(), want_edit);
    // ch.tex is followed now (doc.tex had the focus): a compilation asks
    // for its cursor's line (7, where the click opened it), at the height
    // of the place clicked
    assert!(pdf_preview_show_point(app, 1, py, 0.4));
    let keep = height_of(1, py);
    assert!(keep > 0.3);
    latex_sync_after_build(app);
    wait_run();
    wait_shown(7, 70.5, keep);
    assert_eq!(runs(), "view -i 7:0:D/ch.tex -o D/doc.pdf\n");
    // Freed while a click's run is under way: ch.tex not opened again
    spin(500); // the settling shows done
    move_to(1, 0);
    MODS.set(ModifierType::CONTROL_MASK);
    press(x, y);
    latex_sync_free(app);
    assert!(!latex_sync_exists(app));
    spin(300);
    assert_eq!(insert_line(1).0, 0);
    latex_sync_free(app);
    teardown();
}
