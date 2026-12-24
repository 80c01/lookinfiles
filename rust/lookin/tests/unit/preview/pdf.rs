//! Unit tests of pdf (rust/lookin/src/preview/pdf.rs) on PDFs drawn with
//! cairo: the pages rendered under their badges (header with the title and
//! file name, the metadata line, a picture per page carrying its scale and
//! its minimap copy), the bookmarks in the tagbar (a group without a page
//! on the page of the next bookmark), PgUp / PgDn from badge to badge,
//! show_point / point_align / page_at on the pictures (both halves; FALSE for a page
//! not shown, a raw preview, another kind), the text mode (the text of each
//! page, a blank page, the 64 KB cut), many pages (a place each, the pictures
//! of those around the view only), the search bar on the pages and the copy of
//! a selection, files that do not open, a
//! PostScript file and a broken one, a broken DVI, a second preview
//! dropping the first, a refit asked when the viewport widened. Without
//! poppler: the message, FALSE everywhere. The workers' results are polled
//! (10 s at most). Needs a display: skipped without one.

// Without poppler, the helpers of its cases are left unused
#![cfg_attr(not(have_poppler), allow(unused_imports, dead_code))]

use lookin::core::app_types::App;
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, iterate, owned, setenv, tmp_dir, Suite};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use crate::support::preview_raw::{preview_state_set_detected, preview_state_set_file, preview_tagbar_list,
                                  preview_tagbar_wrap, render_pdf_preview};
use lookin::preview::pdf::{pdf_preview_jump, pdf_preview_page_at, pdf_preview_point_align, pdf_preview_refit,
                           pdf_preview_show_point};
use lookin::preview::preview_full::{preview_full_reset, preview_full_wrap};
use lookin::preview::preview_state::{preview_state_free, preview_state_set_raw};
use lookin::preview::preview_tagbar::preview_tagbar_set_shown;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};

#[cfg(have_poppler)]
pub const SUITE: Suite = Suite {
    name: "pdf",
    display: true,
    // First: the viewport is watched once per process (the first preview's)
    cases: &[
        ("refit", refit),
        ("pages", pages),
        ("navigation", navigation),
        ("text_mode", text_mode),
        ("many_pages", many_pages),
        ("find_and_copy", find_and_copy),
        ("errors", errors),
    ],
    init: Some(init),
    fini: Some(fini),
};

#[cfg(not(have_poppler))]
pub const SUITE: Suite = Suite {
    name: "pdf",
    display: true,
    cases: &[("disabled", disabled)],
    init: Some(init),
    fini: Some(fini),
};

use lookin::core::file_types::{FILE_KIND_PDF, FILE_KIND_TEXT};

// cairo's PDF and PostScript surfaces (cairo-pdf.rs, cairo-ps.h): not in
// the bindings' default features
const CAIRO_PDF_METADATA_TITLE: c_int = 0;
const CAIRO_PDF_METADATA_AUTHOR: c_int = 1;
const CAIRO_PDF_OUTLINE_ROOT: c_int = 0;

extern "C" {
    fn cairo_pdf_surface_create(filename: *const c_char, width: f64, height: f64) -> *mut cairo::cairo_surface_t;
    fn cairo_pdf_surface_set_metadata(surface: *mut cairo::cairo_surface_t, metadata: c_int, utf8: *const c_char);
    fn cairo_pdf_surface_add_outline(surface: *mut cairo::cairo_surface_t, parent_id: c_int, utf8: *const c_char,
                                     link_attribs: *const c_char, flags: c_int) -> c_int;
    fn cairo_ps_surface_create(filename: *const c_char, width: f64, height: f64) -> *mut cairo::cairo_surface_t;
}

thread_local! {
    /// The folder of the PostScript conversions' cache
    static CACHE: RefCell<String> = const { RefCell::new(String::new()) };
    /// APP_EVENT_PREVIEW_STALE seen
    static STALE: Cell<i32> = const { Cell::new(0) };
}

fn init() {
    setenv("LANGUAGE", "C");
    // PostScript conversions are cached in a folder of the test's own
    let cache = tmp_dir("test-pdf-cache-XXXXXX").to_str().unwrap().to_string();
    setenv("XDG_CACHE_HOME", &cache);
    CACHE.set(cache);
}

fn fini() {
    let status = std::process::Command::new("rm").args(["-rf", &CACHE.take()]).status().unwrap();
    assert!(status.success());
}

fn on_stale(_app: App) {
    STALE.set(STALE.get() + 1);
}

struct World {
    win: *mut g::GtkWidget,
    view: *mut g::GtkWidget,
    top: *mut g::GtkWidget,
    app: App,
    dir: String,
}

fn now() -> i64 {
    // SAFETY: a plain GLib call
    unsafe { glib::g_get_monotonic_time() }
}

fn spin(ms: i64) {
    let end = now() + ms * 1000;
    while now() < end {
        if !iterate(false) {
            // SAFETY: a plain GLib call
            unsafe { glib::g_usleep(1000) };
        }
    }
}

fn buffer_text(w: &World) -> String {
    let mut a: g::GtkTextIter = unsafe_zeroed();
    let mut b: g::GtkTextIter = unsafe_zeroed();
    // SAFETY: a live buffer; the text handed over
    unsafe {
        g::gtk_text_buffer_get_bounds((*w.app).buffer.ptr(), &mut a, &mut b);
        owned(g::gtk_text_buffer_get_text((*w.app).buffer.ptr(), &a, &b, 0)).unwrap()
    }
}

/// A zeroed plain structure (GtkTextIter, GdkRectangle), filled by GTK
fn unsafe_zeroed<T>() -> T {
    // SAFETY: used only for C structures of plain data
    unsafe { std::mem::zeroed() }
}

/// Until the buffer holds want (gs on a loaded machine can take well over
/// 10 s: 30 s at most)
fn wait_text(w: &World, want: &str) {
    let end = now() + 30_000_000;
    let mut text = buffer_text(w);
    while !text.contains(want) && now() < end {
        if !iterate(false) {
            // SAFETY: a plain GLib call
            unsafe { glib::g_usleep(1000) };
        }
        text = buffer_text(w);
    }
    if !text.contains(want) {
        eprintln!("buffer: {text}");
    }
    assert!(text.contains(want), "{want:?}");
}

fn in_dir(w: &World, name: &str) -> String {
    format!("{}/{}", w.dir, name)
}

/// n pages (A4), words of text each (none on page blank, -1: none), title /
/// author None: none, the outline of doc.pdf when outline
fn make_pdf(w: &World, name: &str, n: i32, words: i32, blank: i32, title: Option<&str>, author: Option<&str>,
            outline: bool) {
    let path = cstr(&in_dir(w, name));
    // SAFETY: a new surface and context, finished and freed here
    unsafe {
        let s = cairo_pdf_surface_create(path.as_ptr(), 595.0, 842.0);
        if let Some(t) = title {
            let c = cstr(t);
            cairo_pdf_surface_set_metadata(s, CAIRO_PDF_METADATA_TITLE, c.as_ptr());
        }
        if let Some(a) = author {
            let c = cstr(a);
            cairo_pdf_surface_set_metadata(s, CAIRO_PDF_METADATA_AUTHOR, c.as_ptr());
        }
        let cr = cairo::cairo_create(s);
        cairo::cairo_select_font_face(cr, c"sans".as_ptr(), cairo::FONT_SLANT_NORMAL, cairo::FONT_WEIGHT_NORMAL);
        cairo::cairo_set_font_size(cr, 10.0);
        for p in 0..n {
            if p != blank {
                let head = cstr(&format!("Text of page {}.", p + 1));
                cairo::cairo_move_to(cr, 40.0, 40.0);
                cairo::cairo_show_text(cr, head.as_ptr());
                let mut i = 0;
                while i < words {
                    cairo::cairo_move_to(cr, 40.0, (60 + (i / 10) % 70 * 11) as f64);
                    cairo::cairo_show_text(cr, c"lorem ipsum dolor sit amet élan naïve façade über tempor".as_ptr());
                    i += 10;
                }
            }
            cairo::cairo_show_page(cr);
        }
        if outline {
            let top = cairo_pdf_surface_add_outline(s, CAIRO_PDF_OUTLINE_ROOT, c"Introduction".as_ptr(),
                                                    c"page=1 pos=[0 0]".as_ptr(), 0);
            cairo_pdf_surface_add_outline(s, top, c"Background".as_ptr(), c"page=2 pos=[0 0]".as_ptr(), 0);
            cairo_pdf_surface_add_outline(s, CAIRO_PDF_OUTLINE_ROOT, c"Group".as_ptr(),
                                          c"uri='https://example.org/'".as_ptr(), 0);
            cairo_pdf_surface_add_outline(s, CAIRO_PDF_OUTLINE_ROOT, c"Results".as_ptr(),
                                          c"page=3 pos=[0 0]".as_ptr(), 0);
        }
        cairo::cairo_destroy(cr);
        cairo::cairo_surface_finish(s);
        cairo::cairo_surface_destroy(s);
    }
}

fn world_new() -> World {
    let dir = tmp_dir("test-pdf-XXXXXX").to_str().unwrap().to_string();
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
    let w = unsafe {
        let app: App = crate::support::app::app_new();
        (*app).settings_update(|s| s.preview_tagbar = 1);
        (*app).editor_tagbar_width.set(200);
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 900, 600);
        let view = g::gtk_text_view_new();
        (*app).text_view.set_ptr(view);
        (*app).buffer.set_ptr(g::gtk_text_view_get_buffer(view.cast()));
        let sw = g::gtk_scrolled_window_new();
        g::gtk_widget_set_hexpand(sw, 1);
        g::gtk_scrolled_window_set_child(sw.cast(), view);
        let paned = preview_tagbar_wrap(app, sw, view);
        let top = lookin::gtk_glue::to_c(preview_full_wrap(app, &lookin::gtk_glue::borrow_c(paned)));
        g::gtk_window_set_child(win.cast(), top);
        app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, Some(on_stale));
        g::gtk_window_present(win.cast());
        preview_tagbar_set_shown(app, 1);
        World { win, view, top, app, dir }
    };
    STALE.set(0);
    spin(100);
    w
}

fn set_raw(w: &World, raw: bool) {
    preview_state_set_raw(w.app, raw as _);
}

fn set_kind(w: &World, kind: c_int) {
    // SAFETY: the app
    unsafe { preview_state_set_detected(w.app, kind, null(), null()) };
}

/// Show the file in the preview (a PDF, rendered unless raw), render it
fn show(w: &World, name: &str, raw: bool) {
    let path = cstr(&in_dir(w, name));
    let n = cstr(name);
    // SAFETY: the app; strings
    unsafe {
        preview_full_reset(w.app, Some(std::path::Path::new(&in_dir(w, name))));
        preview_state_set_file(w.app, path.as_ptr(), n.as_ptr());
    }
    set_kind(w, FILE_KIND_PDF);
    set_raw(w, raw);
    // SAFETY: the app; strings
    unsafe { render_pdf_preview(w.app, n.as_ptr(), path.as_ptr()) };
}

fn ref_count(o: *mut c_void) -> u32 {
    // SAFETY: a live object
    unsafe { (*(o as *mut gobject::GObject)).ref_count }
}

fn world_free(w: World) {
    #[cfg(have_poppler)]
    {
        // Every task ended (the app outlives them): the shown one dropped by
        // the preview of a missing file (its error resets the outline), the
        // old cancellable held by this test and the tagbar (its outline's
        // owner) only
        // SAFETY: the app; our reference to its cancellable
        let old = unsafe {
            let c = (*w.app).preview_cancellable.ptr();
            if c.is_null() { null_mut() } else { gobject::g_object_ref(c.cast()) }
        };
        show(&w, "gone.pdf", false);
        wait_text(&w, "Cannot open PDF: gone.pdf");
        let end = now() + 10_000_000;
        let current = || (*w.app).preview_cancellable.ptr().cast::<c_void>();
        while ((!old.is_null() && ref_count(old.cast()) > 2) || ref_count(current()) > 1) && now() < end {
            if !iterate(false) {
                // SAFETY: a plain GLib call
                unsafe { glib::g_usleep(1000) };
            }
        }
        assert!(old.is_null() || ref_count(old.cast()) <= 2);
        spin(100);
        if !old.is_null() {
            // SAFETY: our reference
            unsafe { gobject::g_object_unref(old) };
        }
    }
    // SAFETY: the world's app and window; the app freed once
    unsafe {
        if (*w.app).preview_cancellable.is_set() {
            (*w.app).preview_cancellable.clear();
            (*w.app).preview_cancellable.clear();
        }
        g::gtk_window_destroy(w.win.cast());
    }
    spin(50);
    preview_state_free(w.app);
    app_events_free(w.app);
    let status = std::process::Command::new("rm").args(["-rf", &w.dir]).status().unwrap();
    assert!(status.success());
}

#[cfg(have_poppler)]
use poppler_cases::*;
use lookin::core::app_events::APP_EVENT_PREVIEW_STALE;

#[cfg(have_poppler)]
mod poppler_cases {
    use super::*;
    use gtk4::gdk::ffi as gdk;
    use gtk4::glib::translate::from_glib_none;
    use gtk4::prelude::*;
    use lookin::preview::pdf::pdf_preview_goto_page;
    use lookin::preview::pdf_page::PdfPage;
    use lookin::preview::pdf_select::{select_range, selection};
    use lookin::preview::preview_state::preview_state_set_zoom;
    use lookin::search::search::{do_viewer_search, hide_search, search_bar_new, search_free, search_init, show_search};

    /// The pictures of the buffer, in order, with the offset of each
    pub fn pictures(w: &World) -> (Vec<*mut gdk::GdkPaintable>, Vec<c_int>) {
        let mut list = Vec::new();
        let mut offsets = Vec::new();
        let mut it: g::GtkTextIter = unsafe_zeroed();
        // SAFETY: a live buffer; the paintables kept by it
        unsafe {
            g::gtk_text_buffer_get_start_iter((*w.app).buffer.ptr(), &mut it);
            loop {
                let p = g::gtk_text_iter_get_paintable(&it);
                if !p.is_null() && is_page(p) {
                    list.push(p);
                    offsets.push(g::gtk_text_iter_get_offset(&it));
                }
                if g::gtk_text_iter_forward_char(&mut it) == 0 {
                    break;
                }
            }
        }
        (list, offsets)
    }

    /// A page picture as the preview made it
    pub fn page_of(p: *mut gdk::GdkPaintable) -> PdfPage {
        // SAFETY: a live paintable (its type is checked)
        let p: gtk4::gdk::Paintable = unsafe { from_glib_none(p) };
        p.downcast().expect("a PDF page")
    }

    /// The pages of the preview
    pub fn sheets(w: &World) -> Vec<PdfPage> {
        pictures(w).0.into_iter().map(page_of).collect()
    }

    fn wait_for(what: &str, done: impl Fn() -> bool) {
        let end = now() + 10_000_000;
        while !done() && now() < end {
            if !iterate(false) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        assert!(done(), "{what}");
    }

    /// Until these pages have their picture
    pub fn wait_loaded(w: &World, pages: &[usize]) {
        let sheets = sheets(w);
        wait_for("pages rendered", || pages.iter().all(|&i| sheets[i].texture().is_some()));
    }

    fn is_page(p: *mut gdk::GdkPaintable) -> bool {
        // SAFETY: a live paintable
        unsafe { from_glib_none::<_, gtk4::gdk::Paintable>(p) }.is::<PdfPage>()
    }

    pub fn scale_of(p: *mut gdk::GdkPaintable) -> f64 {
        page_of(p).scale()
    }

    pub fn width(p: *mut gdk::GdkPaintable) -> c_int {
        // SAFETY: a live paintable
        unsafe { gdk::gdk_paintable_get_intrinsic_width(p) }
    }

    pub fn height(p: *mut gdk::GdkPaintable) -> c_int {
        // SAFETY: a live paintable
        unsafe { gdk::gdk_paintable_get_intrinsic_height(p) }
    }

    pub fn tagbar_rows(w: &World) -> u32 {
        // SAFETY: the app; a live list view
        unsafe {
            let list = preview_tagbar_list(w.app);
            if list.is_null() {
                return 0;
            }
            gtk4::gio::ffi::g_list_model_get_n_items(g::gtk_list_view_get_model(list.cast()).cast())
        }
    }

    /// The buffer rectangle of the picture at offset (its top on the line's baseline)
    pub fn picture_rect(w: &World, offset: c_int, p: *mut gdk::GdkPaintable) -> gdk::GdkRectangle {
        let mut it: g::GtkTextIter = unsafe_zeroed();
        let mut r: gdk::GdkRectangle = unsafe_zeroed();
        // SAFETY: a live buffer and view
        unsafe {
            g::gtk_text_buffer_get_iter_at_offset((*w.app).buffer.ptr(), &mut it, offset);
            g::gtk_text_view_get_iter_location(w.view.cast(), &it, &mut r);
        }
        let h = height(p);
        gdk::GdkRectangle { x: r.x, y: r.y + r.height - h, width: width(p), height: h }
    }

    pub fn vadj(w: &World) -> *mut g::GtkAdjustment {
        // SAFETY: a live view
        unsafe { g::gtk_scrollable_get_vadjustment(w.view.cast()) }
    }

    pub fn vvalue(w: &World) -> f64 {
        // SAFETY: a live adjustment
        unsafe { g::gtk_adjustment_get_value(vadj(w)) }
    }

    pub fn wait_rows(w: &World, n: u32) {
        let end = now() + 10_000_000;
        while tagbar_rows(w) < n && now() < end {
            iterate(true);
        }
    }

    pub fn jump(w: &World, d: c_int) -> bool {
        pdf_preview_jump(w.app, d)
    }

    pub fn show_point(w: &World, page: c_int, y: f64, align: f64) -> bool {
        pdf_preview_show_point(w.app, page, y, align)
    }

    pub fn point_align(w: &World, page: c_int, y: f64) -> f64 {
        pdf_preview_point_align(w.app, page, y)
    }

    pub fn page_at(w: &World, x: c_int, y: c_int, page: &mut c_int, px: &mut f64, py: &mut f64) -> bool {
        match { pdf_preview_page_at(w.app, x, y) } {
            Some((pg, x, y)) => {
                (*page, *px, *py) = (pg, x, y);
                true
            }
            None => false,
        }
    }

    fn close(a: f64, b: f64, eps: f64) -> bool {
        (a - b).abs() <= eps
    }

    pub fn pages() {
        if no_display() {
            return;
        }
        let w = world_new();
        make_pdf(&w, "doc.pdf", 5, 40, -1, Some("A Title"), Some("Ann Author"), true);
        show(&w, "doc.pdf", false);
        wait_text(&w, "─── Page 5 of 5 ───");
        let text = buffer_text(&w);
        assert!(text.contains("A Title (doc.pdf)\n"));
        assert!(text.contains("By Ann Author  •  PDF 1."));
        assert!(!text.contains("PDF PDF"));
        assert!(text.contains("  •  5 pages  •  "));
        assert!(text.contains("  [rendered pages, press m for text]\n\n"));
        assert!(text.contains("─── Page 1 of 5 ───\n\n"));
        assert!(!text.contains("Showing first"));
        let (pics, offsets) = pictures(&w);
        assert_eq!(pics.len(), 5);
        wait_loaded(&w, &[0, 1, 2, 3, 4]);
        // Fitted: the viewport less 60 (no minimap), within the scale bounds
        // SAFETY: a live view in its scrolled window
        let fit = unsafe {
            g::gtk_widget_get_width(g::gtk_widget_get_ancestor(w.view, g::gtk_scrolled_window_get_type()))
        } - 60;
        for &p in &pics {
            let scale = scale_of(p);
            assert!(close(scale, fit as f64 / 595.0, 1e-9));
            assert_eq!(width(p), (595.0 * scale) as c_int);
            assert_eq!(height(p), (842.0 * scale) as c_int);
            // SAFETY: a live texture; its minimap copy, an image surface
            unsafe {
                let texture = page_of(p).texture().expect("a rendered page");
                let small = gobject::g_object_get_data(texture.as_ptr().cast(), c"minimap-source".as_ptr())
                    as *mut cairo::cairo_surface_t;
                assert!(!small.is_null());
                assert_eq!(cairo::cairo_image_surface_get_width(small), 220);
                assert_eq!(cairo::cairo_image_surface_get_height(small),
                           (height(p) as f64 * 220.0 / width(p) as f64 + 0.5) as c_int);
            }
        }
        // SAFETY: a live buffer and view
        unsafe {
            assert!(!gobject::g_object_get_data((*w.app).buffer.ptr().cast(), c"minimap_paged".as_ptr()).is_null());
            assert_eq!(g::gtk_text_view_get_wrap_mode(w.view.cast()), g::GTK_WRAP_WORD_CHAR);
        }

        // The bookmarks: the group shows on page 3, as the next one
        wait_rows(&w, 4);
        assert_eq!(tagbar_rows(&w), 4);
        let list = preview_tagbar_list(w.app);
        const PAGE_OF_ROW: [usize; 4] = [0, 1, 2, 2];
        for (i, &page) in PAGE_OF_ROW.iter().enumerate() {
            let mut at: g::GtkTextIter = unsafe_zeroed();
            let mut badge: g::GtkTextIter = unsafe_zeroed();
            // SAFETY: a live list view and buffer
            unsafe {
                gobject::g_signal_emit_by_name(list.cast(), c"activate".as_ptr(), i as u32);
                let b = (*w.app).buffer.ptr();
                g::gtk_text_buffer_get_iter_at_mark(b, &mut at, g::gtk_text_buffer_get_insert(b));
                // the badge line of its page: the line before the picture's, less the blank one
                g::gtk_text_buffer_get_iter_at_offset(b, &mut badge, offsets[page]);
                assert_eq!(g::gtk_text_iter_get_line(&at), g::gtk_text_iter_get_line(&badge) - 2);
            }
        }
        world_free(w);
    }

    pub fn navigation() {
        if no_display() {
            return;
        }
        let w = world_new();
        make_pdf(&w, "doc.pdf", 4, 20, -1, None, None, false);
        show(&w, "doc.pdf", false);
        wait_text(&w, "─── Page 4 of 4 ───");
        assert!(buffer_text(&w).starts_with("\n doc.pdf\nPDF 1.")); // the icon, then the name
        spin(200); // laid out
        let (pics, offsets) = pictures(&w);
        assert_eq!(pics.len(), 4);
        let v = vadj(&w);

        // PgDn: the first badge below, then the next; PgUp: back
        let mut badge_y = [0.0f64; 4];
        let mut from: g::GtkTextIter = unsafe_zeroed();
        // SAFETY: a live buffer and view
        unsafe {
            g::gtk_text_buffer_get_start_iter((*w.app).buffer.ptr(), &mut from);
            for y in badge_y.iter_mut() {
                let mut a: g::GtkTextIter = unsafe_zeroed();
                let mut b: g::GtkTextIter = unsafe_zeroed();
                assert_ne!(g::gtk_text_iter_forward_search(&from, c"─── ".as_ptr(), g::GTK_TEXT_SEARCH_TEXT_ONLY,
                                                           &mut a, &mut b, null()), 0);
                let mut r: gdk::GdkRectangle = unsafe_zeroed();
                g::gtk_text_view_get_iter_location(w.view.cast(), &a, &mut r);
                *y = r.y as f64;
                from = b;
            }
        }
        assert!(jump(&w, 1));
        assert_eq!(vvalue(&w), badge_y[0]);
        assert!(jump(&w, 1));
        assert_eq!(vvalue(&w), badge_y[1]);
        assert!(jump(&w, -1));
        assert_eq!(vvalue(&w), badge_y[0]);
        assert!(jump(&w, -1));
        assert_eq!(vvalue(&w), 0.0);

        // A point shown at a height of the view, and found there
        let scale = scale_of(pics[2]);
        let pic = picture_rect(&w, offsets[2], pics[2]);
        assert!(show_point(&w, 2, 100.0, 0.25));
        let top = pic.y as f64 + 100.0 * scale;
        // SAFETY: a live adjustment
        let page_size = unsafe { g::gtk_adjustment_get_page_size(v) };
        assert!(close(vvalue(&w), top - 0.25 * page_size, 1e-6));
        let mut visible: gdk::GdkRectangle = unsafe_zeroed();
        // SAFETY: a live view
        unsafe { g::gtk_text_view_get_visible_rect(w.view.cast(), &mut visible) };
        assert!(close(point_align(&w, 2, 100.0), (top - visible.y as f64) / visible.height as f64, 1e-9));
        // align beyond 1: the bottom; the first page's top: the start
        assert!(show_point(&w, 2, 100.0, 7.0));
        assert!(close(vvalue(&w), top - page_size, 1e-6));
        assert!(show_point(&w, 0, 0.0, 0.5));
        assert_eq!(vvalue(&w), 0.0);
        // Off screen: -1
        assert_eq!(point_align(&w, 3, 800.0), -1.0);
        // Pages not there
        assert!(!show_point(&w, 4, 10.0, 0.0));
        assert!(!show_point(&w, -1, 10.0, 0.0));
        assert_eq!(point_align(&w, 9, 10.0), -1.0);

        // The page under a point of the buffer, in PDF points
        let mut page: c_int = -1;
        let (mut px, mut py) = (-1.0, -1.0);
        assert!(page_at(&w, pic.x + 30, pic.y + 50, &mut page, &mut px, &mut py));
        assert_eq!(page, 2);
        assert!(close(px, 30.0 / scale, 1e-9));
        assert!(close(py, 50.0 / scale, 1e-9));
        assert!(page_at(&w, pic.x + 1, pic.y + pic.height - 1, &mut page, &mut px, &mut py));
        assert_eq!(page, 2);
        // The right half of the picture too
        page = -1;
        assert!(page_at(&w, pic.x + pic.width - 2, pic.y + 50, &mut page, &mut px, &mut py));
        assert_eq!(page, 2);
        assert!(close(px, (pic.width - 2) as f64 / scale, 1e-9));
        assert!(close(py, 50.0 / scale, 1e-9));
        page = -1;
        assert!(!page_at(&w, pic.x - 1, pic.y + 50, &mut page, &mut px, &mut py));
        assert!(!page_at(&w, 5, 5, &mut page, &mut px, &mut py)); // the header
        assert_eq!(page, -1);
        let first = picture_rect(&w, offsets[0], pics[0]);
        assert!(page_at(&w, first.x + 1, first.y + 1, &mut page, &mut px, &mut py));
        assert_eq!(page, 0);

        // Raw, or not a PDF: nothing
        set_raw(&w, true);
        assert!(!jump(&w, 1));
        assert!(!show_point(&w, 1, 10.0, 0.0));
        assert_eq!(point_align(&w, 1, 10.0), -1.0);
        assert!(!page_at(&w, pic.x + 30, pic.y + 50, &mut page, &mut px, &mut py));
        set_raw(&w, false);
        set_kind(&w, FILE_KIND_TEXT);
        assert!(!jump(&w, 1));
        assert!(!show_point(&w, 1, 10.0, 0.0));
        assert!(!page_at(&w, pic.x + 30, pic.y + 50, &mut page, &mut px, &mut py));
        set_kind(&w, FILE_KIND_PDF);
        world_free(w);
    }

    pub fn text_mode() {
        if no_display() {
            return;
        }
        setenv("LANGUAGE", "C");
        let w = world_new();
        make_pdf(&w, "doc.pdf", 3, 20, 1, Some("Titled"), None, true);
        show(&w, "doc.pdf", true);
        wait_text(&w, "--- Page 3 of 3 ---");
        let text = buffer_text(&w);
        assert!(text.contains("Titled (doc.pdf)\n"));
        assert!(text.contains("  •  3 pages  •  "));
        assert!(text.contains("  [text mode, press m for rendered pages]\n\n--- Page 1 of 3 ---\n\nText of page 1."));
        assert!(text.contains("--- Page 2 of 3 ---\n\n(no text on this page)\n\n\n"));
        assert!(text.contains("naïve façade"));
        assert!(!text.contains("Text shown up to"));
        // SAFETY: a live buffer
        assert!(unsafe { gobject::g_object_get_data((*w.app).buffer.ptr().cast(), c"minimap_paged".as_ptr()) }.is_null());
        assert_eq!(pictures(&w).0.len(), 0);
        wait_rows(&w, 4);
        assert_eq!(tagbar_rows(&w), 4);

        // 64 KB of text at most, cut at a character boundary
        make_pdf(&w, "long.pdf", 30, 700, -1, None, None, false);
        show(&w, "long.pdf", true);
        wait_text(&w, "(first 64 KB) ]");
        // (buffer_text() checks it is UTF-8)
        let text = buffer_text(&w);
        const CUT: &str = "[ Text shown up to page ";
        let cut = text.find(CUT).expect("the cut notice");
        let digits: String = text[cut + CUT.len()..].chars().take_while(|c| c.is_ascii_digit()).collect();
        let shown: i32 = digits.parse().unwrap_or(0);
        assert!(shown > 1);
        assert!(shown < 30);
        assert!(text.contains(&format!("--- Page {shown} of 30 ---")));
        assert!(!text.contains(&format!("--- Page {} of 30 ---", shown + 1)));
        // the pages' text is 64 KB, the last page cut (with the page headers
        // and blank lines around, under 40 bytes a page)
        let first = text.find("--- Page 1 of 30 ---").expect("page 1");
        let span = cut - first;
        assert!(span >= 64 * 1024);
        assert!(span < 64 * 1024 + 40 * shown as usize);
        // The bar offers the rest
        // SAFETY: the bar's first widget, a label
        let dump = unsafe {
            let label = g::gtk_widget_get_first_child(g::gtk_widget_get_first_child(w.top));
            borrowed(g::gtk_label_get_text(label.cast())).unwrap().to_string()
        };
        assert!(dump.contains("of 30 pages"));
        world_free(w);
    }

    /// Every page has its place at once; only those around the ones shown
    /// are rendered, and the far ones dropped
    pub fn many_pages() {
        if no_display() {
            return;
        }
        setenv("LANGUAGE", "C");
        let w = world_new();
        make_pdf(&w, "many.pdf", 90, 5, -1, None, None, true);
        show(&w, "many.pdf", false);
        wait_text(&w, "─── Page 90 of 90 ───");
        // SAFETY: a live widget: the bar has nothing more to offer
        assert_eq!(unsafe { g::gtk_widget_get_visible(g::gtk_widget_get_first_child(w.top)) }, 0);
        let sheets = sheets(&w);
        assert_eq!(sheets.len(), 90);
        let loaded = || sheets.iter().filter(|p| p.texture().is_some()).count();
        let bytes = || sheets.iter().filter(|p| p.texture().is_some()).map(|p| p.bytes()).sum::<usize>();
        wait_loaded(&w, &[0, 1, 2, 3]);
        assert!(sheets[89].texture().is_none());
        wait_rows(&w, 4);
        assert_eq!(tagbar_rows(&w), 4);

        assert!(pdf_preview_goto_page(w.app, 70));
        spin(300);
        let top = view(&w).visible_rect().y();
        let (_, offsets) = pictures(&w);
        let pic = picture_rect(&w, offsets[69], pictures(&w).0[69]);
        assert!(pic.y > top && pic.y < top + 60, "page 70 at the top: {} in {}", pic.y, top);
        wait_loaded(&w, &[69]);
        wait_for("far pages dropped", || sheets[0].texture().is_none());
        assert!(bytes() <= 96 * 1024 * 1024 && loaded() < 60);
        // Past the end: the last page; back: the first ones again
        assert!(pdf_preview_goto_page(w.app, 5000));
        wait_loaded(&w, &[89]);
        assert!(pdf_preview_goto_page(w.app, 0));
        wait_loaded(&w, &[0]);

        // Shown again (zoomed): the same place, the whole page within reach
        assert!(pdf_preview_goto_page(w.app, 40));
        spin(200);
        preview_state_set_zoom(w.app, 1.6);
        show(&w, "many.pdf", false);
        spin(1000);
        let top = view(&w).visible_rect().y();
        let (pics, offsets) = pictures(&w);
        let pic = picture_rect(&w, offsets[39], pics[39]);
        assert!((pic.y - top).abs() < 80, "page 40 at the top: {} in {}", pic.y, top);
        assert!(pic.x >= 0, "the left of a wide page is out of reach: {}", pic.x);
        preview_state_set_zoom(w.app, 1.0);
        world_free(w);
    }

    /// The preview's search bar on the pages, then the copy of the match
    pub fn find_and_copy() {
        if no_display() {
            return;
        }
        let w = world_new();
        search_init(w.app);
        // SAFETY: a new bar, put in the window's box
        let bar: gtk4::Widget = unsafe { from_glib_none(search_bar_new(w.app, true)) };
        // SAFETY: the box of the window
        let top: gtk4::Box = unsafe { from_glib_none(w.top.cast::<g::GtkBox>()) };
        top.append(&bar);
        make_pdf(&w, "many.pdf", 60, 5, -1, None, None, false);
        show(&w, "many.pdf", false);
        wait_text(&w, "─── Page 60 of 60 ───");
        let sheets = sheets(&w);
        show_search(w.app, true, false);
        let entry = first_entry(&bar).expect("the bar's entry");
        // On a page not read yet, whatever the case
        entry.set_text("PAGE 57.");
        wait_for("the match of page 57", || sheets[56].marks().current.len() == 1);
        assert!(vvalue(&w) > 0.0);
        assert_eq!(sheets.iter().filter(|p| !p.marks().current.is_empty()).count(), 1);
        // Another text, from that match on: page 58 has the next one, then 59,
        // and back twice 57
        entry.set_text("text of page");
        wait_for("page 58", || sheets[57].marks().current.len() == 1);
        do_viewer_search(w.app, 1);
        wait_for("page 59", || sheets[58].marks().current.len() == 1);
        assert_eq!(sheets[57].marks().matches.len(), 1);
        do_viewer_search(w.app, -1);
        do_viewer_search(w.app, -1);
        wait_for("page 57 again", || sheets[56].marks().current.len() == 1);
        // Around the end
        entry.set_text("text of page 1.");
        wait_for("page 1", || sheets[0].marks().current.len() == 1);
        // Nothing found: no highlight, the message in the bar
        entry.set_text("absent");
        wait_for("the failure", || all_labels(&bar).contains("Cannot find \"absent\""));
        assert!(sheets.iter().all(|p| p.marks().matches.is_empty()));

        // The bar closed, the match is selected, and copied by Ctrl+C
        entry.set_text("text of page 2.");
        wait_for("page 2", || sheets[1].marks().current.len() == 1);
        hide_search(w.app);
        assert!(sheets[1].marks().current.is_empty());
        assert_eq!(sheets[1].marks().selected.len(), 1);
        assert_eq!(copied(&w), "Text of page 2.");
        // Over pages, those between not loaded: their text is read
        let (from, _) = selection(w.app).expect("a selection");
        select_range(w.app, from, (49, 16));
        let text = copied(&w);
        assert!(text.starts_with("Text of page 2."));
        assert!(text.contains("Text of page 30."));
        assert!(text.ends_with("Text of page 50."));
        assert!(!text.contains("page 51"));

        // Another preview: nothing left of the pages
        show(&w, "many.pdf", true);
        wait_text(&w, "--- Page 2 of 60 ---");
        assert_eq!(selection(w.app), None);
        assert!(!pdf_preview_goto_page(w.app, 3));
        search_free(w.app);
        world_free(w);
    }

    fn view(w: &World) -> gtk4::TextView {
        w.app.text_view.get().and_downcast().expect("the view")
    }

    fn first_entry(w: &gtk4::Widget) -> Option<gtk4::Entry> {
        if let Some(e) = w.downcast_ref::<gtk4::Entry>() {
            return Some(e.clone());
        }
        std::iter::successors(w.first_child(), |c| c.next_sibling()).find_map(|c| first_entry(&c))
    }

    fn all_labels(w: &gtk4::Widget) -> String {
        let own = w.downcast_ref::<gtk4::Label>().map(|l| l.text().to_string() + "\n").unwrap_or_default();
        std::iter::successors(w.first_child(), |c| c.next_sibling()).fold(own, |s, c| s + &all_labels(&c))
    }

    /// What Ctrl+C puts in the clipboard
    fn copied(w: &World) -> String {
        let view = view(w);
        view.clipboard().set_text("(nothing)");
        view.emit_copy_clipboard();
        let got = std::rc::Rc::new(RefCell::new(String::from("(nothing)")));
        let end = now() + 10_000_000;
        while *got.borrow() == "(nothing)" && now() < end {
            let to = got.clone();
            view.clipboard().read_text_async(gtk4::gio::Cancellable::NONE, move |t| {
                if let Ok(Some(t)) = t {
                    to.replace(t.to_string());
                }
            });
            spin(20);
        }
        let text = got.borrow().clone();
        text
    }

    pub fn errors() {
        if no_display() {
            return;
        }
        setenv("LANGUAGE", "C");
        let w = world_new();
        show(&w, "missing.pdf", false);
        wait_text(&w, "[ Cannot open PDF: missing.pdf (");
        std::fs::write(in_dir(&w, "empty.pdf"), "").unwrap();
        show(&w, "empty.pdf", false);
        wait_text(&w, "[ Cannot open PDF: empty.pdf (");
        let text = buffer_text(&w);
        assert!(text.starts_with("[ Cannot open PDF: empty.pdf ("));
        assert!(text.ends_with(") ]"));
        // A second preview drops the first
        make_pdf(&w, "a.pdf", 2, 5, -1, Some("First"), None, false);
        make_pdf(&w, "b.pdf", 1, 5, -1, Some("Second"), None, false);
        show(&w, "a.pdf", false);
        show(&w, "b.pdf", false);
        wait_text(&w, "Second (b.pdf)");
        spin(300);
        let text = buffer_text(&w);
        assert!(!text.contains("First"));
        assert!(text.contains("─── Page 1 of 1 ───"));
        // PostScript (through gs when there is one), broken PostScript and DVI
        std::fs::write(in_dir(&w, "bad.ps"), "%!PS-Adobe-3.0\n{ { garbage ) showpage\n").unwrap();
        show(&w, "bad.ps", false);
        wait_text(&w, "[ Cannot preview bad.ps: ");
        std::fs::write(in_dir(&w, "bad.dvi"), b"\xf7\x02\x01\x83\x92\xc0\x1c;\0\0\0\0garbage").unwrap();
        show(&w, "bad.dvi", false);
        wait_text(&w, "[ Cannot preview bad.dvi: ");
        // The source of a PostScript file in text mode
        show(&w, "bad.ps", true);
        wait_text(&w, "--- Page 1 of 1 ---\n\n%!PS-Adobe-3.0\n{ { garbage ) showpage\n");
        assert!(buffer_text(&w).contains("bad.ps\nPostScript  •  1 page  •  "));
        // SAFETY: a program name; the path handed over
        let gs = unsafe { owned(glib::g_find_program_in_path(c"gs".as_ptr())) };
        if gs.is_some() {
            let path = cstr(&in_dir(&w, "pic.ps"));
            // SAFETY: a new surface and context, freed here
            unsafe {
                let s = cairo_ps_surface_create(path.as_ptr(), 300.0, 400.0);
                let cr = cairo::cairo_create(s);
                for _ in 0..2 {
                    cairo::cairo_rectangle(cr, 20.0, 20.0, 100.0, 100.0);
                    cairo::cairo_fill(cr);
                    cairo::cairo_show_page(cr);
                }
                cairo::cairo_destroy(cr);
                cairo::cairo_surface_destroy(s);
            }
            show(&w, "pic.ps", false);
            wait_text(&w, "─── Page 2 of 2 ───");
            assert!(buffer_text(&w).contains("pic.ps\nPostScript  •  2 pages  •  "));
        }
        world_free(w);
    }

    fn refit_now(w: &World) {
        pdf_preview_refit(w.app);
    }

    pub fn refit() {
        if no_display() {
            return;
        }
        let w = world_new();
        make_pdf(&w, "doc.pdf", 1, 5, -1, None, None, false);
        show(&w, "doc.pdf", false);
        wait_text(&w, "─── Page 1 of 1 ───");
        spin(300);
        STALE.set(0);
        refit_now(&w); // the same width
        assert_eq!(STALE.get(), 0);
        // Wider: the watch's timer asks for a new preview
        // SAFETY: a live view in its scrolled window
        unsafe {
            g::gtk_widget_set_size_request(g::gtk_widget_get_ancestor(w.view, g::gtk_scrolled_window_get_type()),
                                           1300, -1);
        }
        let end = now() + 5_000_000;
        while STALE.get() == 0 && now() < end {
            iterate(true);
        }
        assert_eq!(STALE.get(), 1);
        refit_now(&w);
        assert_eq!(STALE.get(), 2);
        // Raw: no refit
        set_raw(&w, true);
        refit_now(&w);
        assert_eq!(STALE.get(), 2);
        set_raw(&w, false);
        // Rendered at that width: nothing more
        show(&w, "doc.pdf", false);
        refit_now(&w);
        assert_eq!(STALE.get(), 2);
        wait_text(&w, "─── Page 1 of 1 ───");
        world_free(w);
    }
}

#[cfg(not(have_poppler))]
fn disabled() {
    if no_display() {
        return;
    }
    setenv("LANGUAGE", "C");
    let w = world_new();
    // SAFETY: the app; our reference to its new cancellable
    let old = unsafe {
        (*w.app).preview_cancellable.set_ptr_full(gtk4::gio::ffi::g_cancellable_new());
        gobject::g_object_ref((*w.app).preview_cancellable.ptr().cast())
    };
    show(&w, "doc.pdf", false);
    // SAFETY: our reference; the app
    unsafe {
        assert_ne!(gtk4::gio::ffi::g_cancellable_is_cancelled(old.cast()), 0);
        assert!(!(*w.app).preview_cancellable.is_set());
        gobject::g_object_unref(old);
    }
    assert_eq!(buffer_text(&w),
               "[ PDF preview disabled for doc.pdf:\n  install libpoppler-glib-dev then rebuild (make). ]");
    assert!(!pdf_preview_jump(w.app, 1));
    assert!(!pdf_preview_show_point(w.app, 0, 0.0, 0.0));
    assert_eq!(pdf_preview_point_align(w.app, 0, 0.0), -1.0);
    assert_eq!(pdf_preview_page_at(w.app, 0, 0), None);
    pdf_preview_refit(w.app);
    assert_eq!(STALE.get(), 0);
    world_free(w);
}
