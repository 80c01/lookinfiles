//! Unit tests of image_preview (rust/lookin/src/media/image_preview.rs) on
//! the real preview_state, set by the test: a PNG rendered (its title, the
//! format, size and mode line, the picture centred, the tags), a zoomed one
//! ("[200 %, press 0 to fit]"), a missing file's message, a stale preview
//! dropped; the zoom keys (in, out, back to 1, the snap to 1, the bounds of
//! pictures and slides, the top of slides kept, keys of no use, nothing to
//! zoom); "Copy Image" shown only for a previewed picture. The rendering's
//! end is seen on the busy notice (preview_busy): shown before, hidden by
//! the picture shown. Needs a display: skipped without one.

use crate::support::app::{app_new, keep, notice, notice_serial, spin};
use crate::support::display::no_display;
use crate::support::gui::{all_of, buffer_text as text_of, click_of, last, pixbuf, press, tags_at, visible};
use crate::support::{poll, setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{gdk, gio, pango, TextView, Widget, Window};
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_PREVIEW_STALE};
use lookin::core::app_types::App;
use lookin::core::file_types::{FILE_KIND_IMAGE, FILE_KIND_PDF, FILE_KIND_TEXT};
use lookin::media::image_preview::*;
use lookin::preview::preview_busy::{preview_busy_attach, preview_busy_show_then, preview_busy_wrap};
use lookin::preview::preview_doc_view::preview_doc_kept_top;
use lookin::preview::preview_state::{self, *};
use lookin::search::search::{do_viewer_search, hide_search, search_bar_new, search_free, search_init, show_search};
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::path::PathBuf;

pub const SUITE: Suite = Suite {
    name: "image_preview",
    display: true,
    cases: &[("render", render), ("zoom_keys", zoom_keys), ("copy_menu", copy_menu)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

const FILE_KIND_DOCUMENT: c_int = 10;

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    /// The zoom at the last stale (or set by the test)
    static SEEN_ZOOM: Cell<f64> = const { Cell::new(1.0) };
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

fn clear_calls() {
    CALLS.with_borrow_mut(String::clear);
}

/// The zoom set by the test
fn set_zoom(app: App, zoom: f64) {
    preview_state_set_zoom(app, zoom);
    SEEN_ZOOM.set(zoom);
}

/// The preview made stale; its zoom (the real preview_state) when changed
fn on_stale(app: App) {
    let z = preview_state_zoom(app);
    if z != SEEN_ZOOM.get() {
        SEEN_ZOOM.set(z);
        CALLS.with_borrow_mut(|c| c.push_str(&format!(" zoom {z:.4}")));
    }
    CALLS.with_borrow_mut(|c| c.push_str(" stale"));
}

struct World {
    win: Window,
    view: TextView,
    app: App,
    /// preview_busy's notice
    notice: Widget,
    /// its rendering: never cancelled
    busy: gio::Cancellable,
    dir: PathBuf,
}

fn world_new() -> World {
    let win = Window::builder().default_width(800).default_height(600).build();
    let view = TextView::new();
    let scroller = gtk4::ScrolledWindow::builder().child(&view).build();
    let app = app_new();
    let wrap = preview_busy_wrap(scroller.upcast_ref());
    win.set_child(Some(&wrap));
    preview_busy_attach(app, &wrap);
    app.text_view.set(Some(view.upcast_ref()));
    app.buffer.set(Some(&keep(view.buffer())));
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, Some(on_stale));
    win.present();
    let dir = tmp_dir("test-image-preview-XXXXXX");
    let w = World { win, view, app, notice: last(&wrap), busy: gio::Cancellable::new(), dir };
    spin(100);
    clear_calls();
    SEEN_ZOOM.set(1.0);
    w
}

fn world_free(w: World) {
    if let Some(rendering) = w.app.preview_cancellable.get() {
        rendering.cancel();
        w.app.preview_cancellable.clear();
    }
    w.win.destroy();
    spin(50);
    app_events_free(w.app);
    preview_state_free(w.app);
    clear_calls();
    std::fs::remove_dir_all(&w.dir).unwrap();
}

fn write_png(w: &World, name: &str, width: c_int, height: c_int) -> String {
    let path = w.dir.join(name).to_str().unwrap().to_owned();
    pixbuf(width, height, false, 0x336699ff).savev(&path, "png", &[]).unwrap();
    path
}

fn notice_visible(w: &World) -> bool {
    visible(&w.notice)
}

/// The busy notice shown at once
fn busy_show(w: &World) {
    preview_busy_show_then(w.app, b"x", Some(&w.busy), Box::new(|| {}));
    assert!(notice_visible(w));
}

fn render_start(w: &World, name: &str, path: &str) {
    render_image_preview(w.app, name.as_bytes(), path.as_bytes());
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap()
}

fn render_wait(w: &World, path: &str) {
    busy_show(w);
    render_start(w, base_name(path), path);
    // The picture shown hides the notice
    assert!(poll(|| !notice_visible(w)));
}

fn buffer_text(w: &World) -> String {
    let b = w.view.buffer();
    b.slice(&b.start_iter(), &b.end_iter(), true).into()
}

fn first_paintable(w: &World) -> (i32, gdk::Texture) {
    let mut at = w.view.buffer().start_iter();
    loop {
        if let Some(t) = at.paintable().and_downcast() {
            return (at.offset(), t);
        }
        assert!(at.forward_char(), "no picture");
    }
}

fn set_file(app: App, path: &str) {
    preview_state::set_file(app, Some(path.as_bytes()), Some(path.as_bytes()));
}

fn detected(app: App, kind: c_int) {
    preview_state::set_detected(app, kind, None, None);
}

fn render() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let png = write_png(&w, "p.png", 40, 20);
    set_file(app, &png);
    detected(app, FILE_KIND_IMAGE);
    let buffer = w.view.buffer();
    // A viewer search left its match at "p" (offset 2)
    search_init(app);
    let bar = search_bar_new(app, true);
    buffer.set_text("abp");
    show_search(app, true, false);
    all_of::<gtk4::Entry>(&bar)[0].set_text("p");
    hide_search(app);
    render_wait(&w, &png);
    // The render forgot it: the next "p" is the first of the text, not the
    // one after offset 2. Offsets count the text without the picture (the
    // search reads gtk_text_buffer_get_text())
    do_viewer_search(app, 1);
    let (start, end) = buffer.selection_bounds().expect("a match");
    let plain = text_of(&buffer, false);
    let p_at = plain[..plain.find('p').unwrap()].chars().count() as c_int;
    assert_eq!((start.offset(), end.offset()), (p_at, p_at + 1));
    search_free(app);
    drop(bar);
    buffer.place_cursor(&start);
    let text = buffer_text(&w);
    assert!(text.contains("p.png\n"));
    assert!(text.contains("PNG  •  40 × 20 px  •  "));
    assert!(text.contains("  [1:1 scale]\n\n"));
    let (at, picture) = first_paintable(&w);
    assert_eq!(picture.width(), 40);
    assert!(tags_at(&buffer, at).iter().any(|t| t == "img_center"));
    let tag = |name| buffer.tag_table().lookup(name).unwrap();
    assert!((tag("img_sub").scale() - 0.85).abs() < 1e-6);
    assert_eq!(tag("img_header").weight(), pango::ffi::PANGO_WEIGHT_BOLD);
    assert_eq!(w.view.wrap_mode(), gtk4::WrapMode::None);

    // Zoomed twice: the share of the picture and how to fit it again
    set_zoom(app, 2.0);
    render_wait(&w, &png);
    assert!(buffer_text(&w).contains("  [200 %, press 0 to fit]"));
    set_zoom(app, 1.0);

    // Larger than the view: fitted
    let big = write_png(&w, "big.png", 3000, 2000);
    render_wait(&w, &big);
    assert!(buffer_text(&w).contains("  [fitted, press m for 1:1, + / - to zoom]"));
    // 1:1 asked (m), shown smaller than the file: how to fit it again
    preview_state_set_raw(app, true);
    render_wait(&w, &big);
    assert!(buffer_text(&w).contains("3000 × 2000 px"));
    preview_state_set_raw(app, false);

    // A missing file: its message alone
    let missing = w.dir.join("none.png").to_str().unwrap().to_owned();
    render_wait(&w, &missing);
    let text = buffer_text(&w);
    assert!(!text.contains("px"));
    assert!(!text.is_empty());

    // A preview replaced at once: only the last one is shown
    render_start(&w, "big.png", &big);
    render_wait(&w, &png);
    busy_show(&w);
    spin(300);
    assert!(notice_visible(&w));
    assert!(buffer_text(&w).contains("p.png\n"));

    // Another kind of preview took over (the picture's request not
    // cancelled): the picture is not shown
    busy_show(&w);
    render_start(&w, "big.png", &big);
    app.preview_cancellable.set(Some(gio::Cancellable::new()));
    w.view.buffer().set_text("other");
    spin(1500);
    assert!(notice_visible(&w));
    assert_eq!(buffer_text(&w), "other");
    world_free(w);
}

fn key(app: App, keyval: c_int) -> bool {
    image_preview_zoom_key(app, keyval as u32)
}

fn zoom(app: App) -> f64 {
    preview_state_zoom(app)
}

fn zoom_keys() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // Nothing previewed, or not a picture: the keys are not used
    detected(app, FILE_KIND_IMAGE);
    assert!(!key(app, gdk::ffi::GDK_KEY_plus));
    set_file(app, "/x.txt");
    detected(app, FILE_KIND_TEXT);
    assert!(!key(app, gdk::ffi::GDK_KEY_plus));
    assert_eq!(calls(), "");

    set_file(app, "/x.png");
    detected(app, FILE_KIND_IMAGE);
    assert!(!key(app, gdk::ffi::GDK_KEY_m));
    assert!(key(app, gdk::ffi::GDK_KEY_plus));
    assert_eq!(calls(), " zoom 1.2500 stale");
    assert!(key(app, gdk::ffi::GDK_KEY_KP_Subtract));
    assert_eq!(zoom(app), 1.0);
    clear_calls();
    set_zoom(app, 0.995);
    assert!(key(app, gdk::ffi::GDK_KEY_equal));
    assert_eq!(calls(), " zoom 1.2437 stale");
    clear_calls();
    // Back to 1 (snapped near it); already 1: nothing done
    set_zoom(app, 1.005);
    assert!(key(app, gdk::ffi::GDK_KEY_KP_0));
    assert_eq!(calls(), " zoom 1.0000 stale");
    clear_calls();
    assert!(key(app, gdk::ffi::GDK_KEY_0));
    assert_eq!(calls(), "");
    // Within 1 % of 1 after a step: 1
    set_zoom(app, 0.7992);
    assert!(key(app, gdk::ffi::GDK_KEY_plus));
    assert_eq!(calls(), " zoom 1.0000 stale");
    clear_calls();
    // The bounds of pictures
    set_zoom(app, 7.5);
    assert!(key(app, gdk::ffi::GDK_KEY_KP_Add));
    assert_eq!(zoom(app), PREVIEW_ZOOM_MAX);
    clear_calls();
    assert!(key(app, gdk::ffi::GDK_KEY_plus));
    assert_eq!(calls(), "");
    set_zoom(app, 0.11);
    assert!(key(app, gdk::ffi::GDK_KEY_minus));
    assert_eq!(zoom(app), PREVIEW_ZOOM_MIN);
    clear_calls();

    // A PDF zooms too; slides up to 3, their top kept
    detected(app, FILE_KIND_PDF);
    set_zoom(app, 1.0);
    assert!(key(app, gdk::ffi::GDK_KEY_plus));
    assert_eq!(calls(), " zoom 1.2500 stale");
    clear_calls();
    detected(app, FILE_KIND_DOCUMENT);
    preview_state_set_slides(app, true);
    set_zoom(app, 2.9);
    set_file(app, "/s.pptx");
    let buffer = w.view.buffer();
    assert!(preview_doc_kept_top(&buffer).is_none());
    assert!(key(app, gdk::ffi::GDK_KEY_plus));
    assert_eq!(calls(), " zoom 3.0000 stale");
    // The top of the slides kept for their next drawing (preview_doc_keep_top())
    assert_eq!(preview_doc_kept_top(&buffer).map(|(path, _)| path), Some(b"/s.pptx".to_vec()));
    world_free(w);
}

fn copy_image(w: &World) {
    let _ = w.view.activate_action("image.copy-image", None);
}

fn wait_notice(app: App, serial: u32) {
    poll(|| notice_serial(app) != serial);
}

fn copy_menu() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    image_preview_attach_menu(app, &w.view);
    image_preview_attach_zoom(app, w.view.upcast_ref());
    let right = click_of(&w.view, gdk::ffi::GDK_BUTTON_SECONDARY);
    assert_eq!(right.propagation_phase(), gtk4::PropagationPhase::Capture);
    let press = || press(&right, 1, 1.0, 1.0);
    // Disabled at first, and while a text file is shown: nothing copied
    // (the path is a picture's, so an enabled action would copy it)
    let png = write_png(&w, "c.png", 12, 7);
    set_file(app, &png);
    detected(app, FILE_KIND_IMAGE);
    copy_image(&w);
    spin(300);
    assert_eq!(notice(app), None);
    detected(app, FILE_KIND_TEXT);
    press();
    detected(app, FILE_KIND_IMAGE);
    copy_image(&w);
    spin(300);
    assert_eq!(notice(app), None);
    // A picture: copied to the clipboard
    set_file(app, &png);
    detected(app, FILE_KIND_IMAGE);
    press();
    let serial0 = notice_serial(app);
    copy_image(&w);
    wait_notice(app, serial0);
    assert_eq!(notice(app).as_deref(), Some("Copied image “c.png”"));
    // A file that is not a picture after all
    let bad = w.dir.join("bad.png");
    std::fs::write(&bad, "no").unwrap();
    set_file(app, bad.to_str().unwrap());
    let serial0 = notice_serial(app);
    copy_image(&w);
    wait_notice(app, serial0);
    assert_eq!(notice(app).as_deref(), Some("Cannot copy image “bad.png”"));
    world_free(w);
}
