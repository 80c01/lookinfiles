//! Unit tests of image_preview (rust/lookin/src/media/image_preview.rs) on
//! the real preview_state, set by the test: a PNG rendered (its title, the
//! format, size and mode line, the picture centred, the tags), a zoomed one
//! ("[200 %, press 0 to fit]"), a missing file's message, a stale preview
//! dropped; the zoom keys (in, out, back to 1, the snap to 1, the bounds of
//! pictures and slides, the top of slides kept, keys of no use, nothing to
//! zoom); "Copy Image" shown only for a previewed picture. The rendering's
//! end is seen on the busy notice (preview_busy): shown before, hidden by
//! the picture shown. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, iterate, owned, setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::gdk_pixbuf::ffi as pixbuf;
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_free, app_events_subscribe, app_notice_get};
use lookin::core::app_types::AppData;
use lookin::media::image_preview::*;
use lookin::preview::preview_busy::{preview_busy_attach, preview_busy_show_then, preview_busy_wrap};
use lookin::preview::preview_state::*;
use lookin::search::search::{do_viewer_search, hide_search, search_bar_new, search_free, search_init, show_search};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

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

/// FileKind values (src/core/file_types.h)
const FILE_KIND_TEXT: c_int = 0;
const FILE_KIND_IMAGE: c_int = 4;
const FILE_KIND_PDF: c_int = 5;
const FILE_KIND_DOCUMENT: c_int = 10;
/// APP_EVENT_PREVIEW_STALE (src/core/app_events.h)
const APP_EVENT_PREVIEW_STALE: c_int = 6;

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
fn set_zoom(app: *mut AppData, zoom: f64) {
    // SAFETY: the app
    unsafe { preview_state_set_zoom(app, zoom) };
    SEEN_ZOOM.set(zoom);
}

/// The preview made stale; its zoom (the real preview_state) when changed
unsafe extern "C" fn on_stale(app: *mut AppData) {
    // SAFETY: the app
    let z = unsafe { preview_state_zoom(app) };
    if z != SEEN_ZOOM.get() {
        SEEN_ZOOM.set(z);
        CALLS.with_borrow_mut(|c| c.push_str(&format!(" zoom {z:.4}")));
    }
    CALLS.with_borrow_mut(|c| c.push_str(" stale"));
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

struct World {
    win: *mut g::GtkWidget,
    view: *mut g::GtkWidget,
    app: *mut AppData,
    notice: *mut g::GtkWidget,    // preview_busy's notice
    busy: *mut gio::GCancellable, // its rendering: never cancelled
    dir: PathBuf,
}

fn world_new() -> World {
    let dir = tmp_dir("test-image-preview-XXXXXX");
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
    let w = unsafe {
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 800, 600);
        let scroller = g::gtk_scrolled_window_new();
        let view = g::gtk_text_view_new();
        g::gtk_scrolled_window_set_child(scroller.cast(), view);
        let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        let wrap = preview_busy_wrap(scroller);
        g::gtk_window_set_child(win.cast(), wrap);
        preview_busy_attach(app, wrap);
        let notice = g::gtk_widget_get_last_child(wrap);
        let busy = gio::g_cancellable_new();
        (*app).text_view = view;
        (*app).buffer = g::gtk_text_view_get_buffer(view.cast());
        app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, Some(on_stale));
        g::gtk_window_present(win.cast());
        World { win, view, app, notice, busy, dir }
    };
    spin(100);
    clear_calls();
    SEEN_ZOOM.set(1.0);
    w
}

fn world_free(w: World) {
    // SAFETY: the world's objects
    unsafe {
        if !(*w.app).preview_cancellable.is_null() {
            gio::g_cancellable_cancel((*w.app).preview_cancellable);
            gobject::g_object_unref((*w.app).preview_cancellable.cast());
            (*w.app).preview_cancellable = null_mut();
        }
        g::gtk_window_destroy(w.win.cast());
    }
    spin(50);
    // SAFETY: as above
    unsafe {
        gobject::g_object_unref(w.busy.cast());
        app_events_free(w.app);
        preview_state_free(w.app);
        drop(Box::from_raw(w.app));
    }
    clear_calls();
    std::fs::remove_dir_all(&w.dir).unwrap();
}

fn write_png(w: &World, name: &str, width: c_int, height: c_int) -> String {
    let path = w.dir.join(name).to_str().unwrap().to_owned();
    let p = cstr(&path);
    // SAFETY: a new pixbuf saved then released
    unsafe {
        let pix = pixbuf::gdk_pixbuf_new(pixbuf::GDK_COLORSPACE_RGB, 0, 8, width, height);
        pixbuf::gdk_pixbuf_fill(pix, 0x336699ff);
        assert!(pixbuf::gdk_pixbuf_save(pix, p.as_ptr(), c"png".as_ptr(), null_mut(), null::<c_char>()) != 0);
        gobject::g_object_unref(pix.cast());
    }
    path
}

unsafe extern "C" fn no_then(_data: *mut c_void) -> glib::gboolean {
    glib::GFALSE
}

fn notice_visible(w: &World) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w.notice) != 0 }
}

/// The busy notice shown at once
fn busy_show(w: &World) {
    // SAFETY: the world's app and cancellable
    unsafe { preview_busy_show_then(w.app, c"x".as_ptr(), w.busy, Some(no_then), null_mut(), None) };
    assert!(notice_visible(w));
}

fn render_start(w: &World, name: &str, path: &str) {
    let (n, p) = (cstr(name), cstr(path));
    // SAFETY: the app; C strings
    unsafe { render_image_preview(w.app, n.as_ptr(), p.as_ptr()) };
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap()
}

fn render_wait(w: &World, path: &str) {
    busy_show(w);
    render_start(w, base_name(path), path);
    // The picture shown hides the notice
    let end = Instant::now() + Duration::from_secs(10);
    while notice_visible(w) && Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    assert!(!notice_visible(w));
}

fn buffer_text(w: &World) -> String {
    // SAFETY: the app's buffer
    unsafe {
        let buffer = (*w.app).buffer;
        let (mut a, mut b): (g::GtkTextIter, g::GtkTextIter) = (std::mem::zeroed(), std::mem::zeroed());
        g::gtk_text_buffer_get_bounds(buffer, &mut a, &mut b);
        owned(g::gtk_text_buffer_get_slice(buffer, &a, &b, 1)).unwrap()
    }
}

fn first_paintable(w: &World, at: &mut g::GtkTextIter) -> *mut gdk::GdkPaintable {
    // SAFETY: the app's buffer; iterators of it
    unsafe {
        g::gtk_text_buffer_get_start_iter((*w.app).buffer, at);
        while g::gtk_text_iter_is_end(at) == 0 {
            let p = g::gtk_text_iter_get_paintable(at);
            if !p.is_null() && gobject::g_type_check_instance_is_a(p.cast(), gdk::gdk_texture_get_type()) != 0 {
                return p;
            }
            g::gtk_text_iter_forward_char(at);
        }
    }
    null_mut()
}

fn set_file(app: *mut AppData, path: &str) {
    let p = cstr(path);
    // SAFETY: the app; C strings
    unsafe { preview_state_set_file(app, p.as_ptr(), p.as_ptr()) };
}

fn detected(app: *mut AppData, kind: c_int) {
    // SAFETY: the app
    unsafe { preview_state_set_detected(app, kind, null(), null()) };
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
    // SAFETY: the world's app, buffer and widgets throughout
    unsafe {
        // A viewer search left its match at "p" (offset 2)
        search_init(app);
        let bar = gobject::g_object_ref_sink(search_bar_new(app, 1).cast()) as *mut g::GtkWidget;
        g::gtk_text_buffer_set_text((*app).buffer, c"abp".as_ptr(), -1);
        show_search(app, 1, 0);
        let mut entry = g::gtk_widget_get_first_child(g::gtk_widget_get_first_child(bar));
        while !entry.is_null() && gobject::g_type_check_instance_is_a(entry.cast(), g::gtk_entry_get_type()) == 0 {
            entry = g::gtk_widget_get_next_sibling(entry);
        }
        g::gtk_editable_set_text(entry.cast(), c"p".as_ptr());
        hide_search(app);
        render_wait(&w, &png);
        // The render forgot it: the next "p" is the first of the text, not the
        // one after offset 2. Offsets count the text without the picture (the
        // search reads gtk_text_buffer_get_text())
        do_viewer_search(app, 1);
        let buffer = (*app).buffer;
        let (mut ms, mut me, mut first, mut last): (g::GtkTextIter, g::GtkTextIter, g::GtkTextIter, g::GtkTextIter) =
            (std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed());
        g::gtk_text_buffer_get_selection_bounds(buffer, &mut ms, &mut me);
        g::gtk_text_buffer_get_bounds(buffer, &mut first, &mut last);
        let plain = owned(g::gtk_text_buffer_get_text(buffer, &first, &last, 0)).unwrap();
        let p_at = plain[..plain.find('p').unwrap()].chars().count() as c_int;
        assert_eq!(g::gtk_text_iter_get_offset(&ms), p_at);
        assert_eq!(g::gtk_text_iter_get_offset(&me), p_at + 1);
        search_free(app);
        gobject::g_object_unref(bar.cast());
        g::gtk_text_buffer_select_range(buffer, &ms, &ms);
        let text = buffer_text(&w);
        assert!(text.contains("p.png\n"));
        assert!(text.contains("PNG  •  40 × 20 px  •  "));
        assert!(text.contains("  [1:1 scale]\n\n"));
        let mut at: g::GtkTextIter = std::mem::zeroed();
        let p = first_paintable(&w, &mut at);
        assert!(!p.is_null());
        assert_eq!(gdk::gdk_paintable_get_intrinsic_width(p), 40);
        let tags = g::gtk_text_buffer_get_tag_table(buffer);
        let center = g::gtk_text_tag_table_lookup(tags, c"img_center".as_ptr());
        assert!(g::gtk_text_iter_has_tag(&at, center) != 0);
        let sub = g::gtk_text_tag_table_lookup(tags, c"img_sub".as_ptr());
        let mut scale: f64 = 0.0;
        gobject::g_object_get(sub.cast(), c"scale".as_ptr(), &mut scale as *mut f64, null::<c_char>());
        assert!((scale - 0.85).abs() < 1e-6);
        let header = g::gtk_text_tag_table_lookup(tags, c"img_header".as_ptr());
        let mut weight: c_int = 0;
        gobject::g_object_get(header.cast(), c"weight".as_ptr(), &mut weight as *mut c_int, null::<c_char>());
        assert_eq!(weight, gtk4::pango::ffi::PANGO_WEIGHT_BOLD);
        assert_eq!(g::gtk_text_view_get_wrap_mode(w.view.cast()), g::GTK_WRAP_NONE);
    }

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
    // SAFETY: the app
    unsafe { preview_state_set_raw(app, 1) };
    render_wait(&w, &big);
    assert!(buffer_text(&w).contains("3000 × 2000 px"));
    // SAFETY: the app
    unsafe { preview_state_set_raw(app, 0) };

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
    // SAFETY: the app and its buffer
    unsafe {
        if !(*app).preview_cancellable.is_null() {
            gobject::g_object_unref((*app).preview_cancellable.cast());
        }
        (*app).preview_cancellable = gio::g_cancellable_new();
        g::gtk_text_buffer_set_text((*app).buffer, c"other".as_ptr(), -1);
    }
    spin(1500);
    assert!(notice_visible(&w));
    assert_eq!(buffer_text(&w), "other");
    world_free(w);
}

fn key(app: *mut AppData, keyval: c_uint) -> bool {
    // SAFETY: the app
    unsafe { image_preview_zoom_key(app, keyval) != 0 }
}

fn zoom(app: *mut AppData) -> f64 {
    // SAFETY: the app
    unsafe { preview_state_zoom(app) }
}

fn zoom_keys() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // Nothing previewed, or not a picture: the keys are not used
    detected(app, FILE_KIND_IMAGE);
    assert!(!key(app, gdk::GDK_KEY_plus as c_uint));
    set_file(app, "/x.txt");
    detected(app, FILE_KIND_TEXT);
    assert!(!key(app, gdk::GDK_KEY_plus as c_uint));
    assert_eq!(calls(), "");

    set_file(app, "/x.png");
    detected(app, FILE_KIND_IMAGE);
    assert!(!key(app, gdk::GDK_KEY_m as c_uint));
    assert!(key(app, gdk::GDK_KEY_plus as c_uint));
    assert_eq!(calls(), " zoom 1.2500 stale");
    assert!(key(app, gdk::GDK_KEY_KP_Subtract as c_uint));
    assert_eq!(zoom(app), 1.0);
    clear_calls();
    set_zoom(app, 0.995);
    assert!(key(app, gdk::GDK_KEY_equal as c_uint));
    assert_eq!(calls(), " zoom 1.2437 stale");
    clear_calls();
    // Back to 1 (snapped near it); already 1: nothing done
    set_zoom(app, 1.005);
    assert!(key(app, gdk::GDK_KEY_KP_0 as c_uint));
    assert_eq!(calls(), " zoom 1.0000 stale");
    clear_calls();
    assert!(key(app, gdk::GDK_KEY_0 as c_uint));
    assert_eq!(calls(), "");
    // Within 1 % of 1 after a step: 1
    set_zoom(app, 0.7992);
    assert!(key(app, gdk::GDK_KEY_plus as c_uint));
    assert_eq!(calls(), " zoom 1.0000 stale");
    clear_calls();
    // The bounds of pictures
    set_zoom(app, 7.5);
    assert!(key(app, gdk::GDK_KEY_KP_Add as c_uint));
    assert_eq!(zoom(app), PREVIEW_ZOOM_MAX);
    clear_calls();
    assert!(key(app, gdk::GDK_KEY_plus as c_uint));
    assert_eq!(calls(), "");
    set_zoom(app, 0.11);
    assert!(key(app, gdk::GDK_KEY_minus as c_uint));
    assert_eq!(zoom(app), PREVIEW_ZOOM_MIN);
    clear_calls();

    // A PDF zooms too; slides up to 3, their top kept
    detected(app, FILE_KIND_PDF);
    set_zoom(app, 1.0);
    assert!(key(app, gdk::GDK_KEY_plus as c_uint));
    assert_eq!(calls(), " zoom 1.2500 stale");
    clear_calls();
    detected(app, FILE_KIND_DOCUMENT);
    // SAFETY: the app
    unsafe { preview_state_set_slides(app, 1) };
    set_zoom(app, 2.9);
    set_file(app, "/s.pptx");
    // SAFETY: the view's buffer
    let buffer = unsafe { g::gtk_text_view_get_buffer(w.view.cast()) } as *mut gobject::GObject;
    // SAFETY: as above
    assert!(unsafe { gobject::g_object_get_data(buffer, c"kept_top_path".as_ptr()) }.is_null());
    assert!(key(app, gdk::GDK_KEY_plus as c_uint));
    assert_eq!(calls(), " zoom 3.0000 stale");
    // The top of the slides kept for their next drawing (preview_doc_keep_top())
    // SAFETY: a C string kept on the buffer
    assert_eq!(unsafe { borrowed(gobject::g_object_get_data(buffer, c"kept_top_path".as_ptr()) as *const c_char) },
               Some("/s.pptx"));
    world_free(w);
}

fn notice(app: *mut AppData) -> Option<&'static str> {
    // SAFETY: the app; its notice
    unsafe { borrowed(app_notice_get(app, null_mut(), null_mut())) }
}

fn serial(app: *mut AppData) -> c_uint {
    let mut s: c_uint = 0;
    // SAFETY: the app
    unsafe { app_notice_get(app, null_mut(), &mut s) };
    s
}

fn copy_image(w: &World) {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_activate_action(w.view, c"image.copy-image".as_ptr(), null::<c_char>()) };
}

fn wait_notice(app: *mut AppData, serial0: c_uint) {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if serial(app) != serial0 {
            break;
        }
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn copy_menu() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the world's app and view; the controllers' list released here
    let right = unsafe {
        image_preview_attach_menu(app, w.view);
        image_preview_attach_zoom(app, w.view);
        let mut right: *mut g::GtkGesture = null_mut();
        let controllers = g::gtk_widget_observe_controllers(w.view);
        for i in 0..gio::g_list_model_get_n_items(controllers) {
            let c = gio::g_list_model_get_item(controllers, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0
                && g::gtk_gesture_single_get_button(c.cast()) == gdk::GDK_BUTTON_SECONDARY as c_uint
            {
                right = c.cast();
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(controllers.cast());
        assert!(!right.is_null());
        assert_eq!(g::gtk_event_controller_get_propagation_phase(right.cast()), g::GTK_PHASE_CAPTURE);
        right
    };
    let press = || {
        // SAFETY: the gesture kept by the view
        unsafe { gobject::g_signal_emit_by_name(right.cast(), c"pressed".as_ptr(), 1 as c_int, 1.0f64, 1.0f64) };
    };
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
    let serial0 = serial(app);
    copy_image(&w);
    wait_notice(app, serial0);
    assert_eq!(notice(app), Some("Copied image “c.png”"));
    // A file that is not a picture after all
    let bad = w.dir.join("bad.png");
    std::fs::write(&bad, "no").unwrap();
    set_file(app, bad.to_str().unwrap());
    let serial0 = serial(app);
    copy_image(&w);
    wait_notice(app, serial0);
    assert_eq!(notice(app), Some("Cannot copy image “bad.png”"));
    world_free(w);
}
