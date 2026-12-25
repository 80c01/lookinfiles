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

use crate::support::app::{app_new, spin, text_view};
use crate::support::display::no_display;
use crate::support::gui::{all_of, first, label_text, pdf_surface, visible};
use crate::support::{cstr, setenv, tmp_dir, wait_for as wait_until, Suite};
use gtk4::cairo::{Context, FontSlant, FontWeight, Surface};
use gtk4::gdk::Rectangle;
use gtk4::prelude::*;
use gtk4::{Adjustment, ScrolledWindow, TextView, Widget, Window};
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_PREVIEW_STALE};
use lookin::core::app_types::App;
use lookin::core::file_types::{FILE_KIND_PDF, FILE_KIND_TEXT};
use lookin::gtk_glue::get_data_ptr;
use lookin::preview::pdf::{
    pdf_preview_jump, pdf_preview_page_at, pdf_preview_point_align, pdf_preview_refit, pdf_preview_show_point,
    render_pdf_preview,
};
use lookin::preview::preview_full::{preview_full_reset, preview_full_wrap};
use lookin::preview::preview_state::{self, preview_state_free, preview_state_set_raw};
use lookin::preview::preview_tagbar::{preview_tagbar_list, preview_tagbar_set_shown, preview_tagbar_wrap};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int};
use std::time::Duration;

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
pub const SUITE: Suite =
    Suite { name: "pdf", display: true, cases: &[("disabled", disabled)], init: Some(init), fini: Some(fini) };

// What the crate leaves out of cairo-pdf.h and cairo-ps.h
const CAIRO_PDF_METADATA_TITLE: c_int = 0;
const CAIRO_PDF_METADATA_AUTHOR: c_int = 1;
const CAIRO_PDF_OUTLINE_ROOT: c_int = 0;

type RawSurface = *mut gtk4::cairo::ffi::cairo_surface_t;

extern "C" {
    fn cairo_pdf_surface_set_metadata(surface: RawSurface, metadata: c_int, utf8: *const c_char);
    fn cairo_pdf_surface_add_outline(
        surface: RawSurface,
        parent_id: c_int,
        utf8: *const c_char,
        link_attribs: *const c_char,
        flags: c_int,
    ) -> c_int;
    fn cairo_ps_surface_create(filename: *const c_char, width: f64, height: f64) -> RawSurface;
}

/// The title or the author of a PDF surface
fn set_metadata(s: &Surface, what: c_int, text: &str) {
    let text = cstr(text);
    // SAFETY: a live PDF surface, a C string
    unsafe { cairo_pdf_surface_set_metadata(s.to_raw_none(), what, text.as_ptr()) };
}

/// A bookmark of a PDF surface: its number
fn add_outline(s: &Surface, parent: c_int, name: &str, link: &str) -> c_int {
    let (name, link) = (cstr(name), cstr(link));
    // SAFETY: a live PDF surface, C strings
    unsafe { cairo_pdf_surface_add_outline(s.to_raw_none(), parent, name.as_ptr(), link.as_ptr(), 0) }
}

/// A PostScript file drawn in a cairo context
fn ps_surface(path: &str, w: f64, h: f64) -> Surface {
    let path = cstr(path);
    // SAFETY: a C string; the new surface is handed over
    unsafe { Surface::from_raw_full(cairo_ps_surface_create(path.as_ptr(), w, h)) }.expect("a surface")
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
    win: Window,
    view: TextView,
    top: Widget,
    app: App,
    dir: String,
}

fn buffer_text(w: &World) -> String {
    crate::support::gui::buffer_text(&w.view.buffer(), false)
}

/// Until the buffer holds want (gs on a loaded machine can take well over
/// 10 s: 30 s at most)
fn wait_text(w: &World, want: &str) {
    let found = wait_until(Duration::from_secs(30), || buffer_text(w).contains(want));
    assert!(found, "{want:?} not in {}", buffer_text(w));
}

fn in_dir(w: &World, name: &str) -> String {
    format!("{}/{}", w.dir, name)
}

/// n pages (A4), words of text each (none on page blank, -1: none), title /
/// author None: none, the outline of doc.pdf when outline
fn make_pdf(
    w: &World,
    name: &str,
    n: i32,
    words: i32,
    blank: i32,
    title: Option<&str>,
    author: Option<&str>,
    outline: bool,
) {
    let s = pdf_surface(in_dir(w, name), 595.0, 842.0);
    if let Some(t) = title {
        set_metadata(&s, CAIRO_PDF_METADATA_TITLE, t);
    }
    if let Some(a) = author {
        set_metadata(&s, CAIRO_PDF_METADATA_AUTHOR, a);
    }
    let cr = Context::new(&s).unwrap();
    cr.select_font_face("sans", FontSlant::Normal, FontWeight::Normal);
    cr.set_font_size(10.0);
    for p in 0..n {
        if p != blank {
            cr.move_to(40.0, 40.0);
            cr.show_text(&format!("Text of page {}.", p + 1)).unwrap();
            for i in (0..words).step_by(10) {
                cr.move_to(40.0, (60 + (i / 10) % 70 * 11) as f64);
                cr.show_text("lorem ipsum dolor sit amet élan naïve façade über tempor").unwrap();
            }
        }
        cr.show_page().unwrap();
    }
    if outline {
        let top = add_outline(&s, CAIRO_PDF_OUTLINE_ROOT, "Introduction", "page=1 pos=[0 0]");
        add_outline(&s, top, "Background", "page=2 pos=[0 0]");
        add_outline(&s, CAIRO_PDF_OUTLINE_ROOT, "Group", "uri='https://example.org/'");
        add_outline(&s, CAIRO_PDF_OUTLINE_ROOT, "Results", "page=3 pos=[0 0]");
    }
    drop(cr);
    s.finish();
}

fn world_new() -> World {
    let dir = tmp_dir("test-pdf-XXXXXX").to_str().unwrap().to_string();
    let app = app_new();
    app.settings_update(|s| s.preview_tagbar = true);
    app.editor_tagbar_width.set(200);
    let win = Window::new();
    win.set_default_size(900, 600);
    let view = text_view(app);
    let sw = ScrolledWindow::new();
    sw.set_hexpand(true);
    sw.set_child(Some(&view));
    let top = preview_full_wrap(app, preview_tagbar_wrap(app, sw.upcast_ref(), &view).upcast_ref());
    win.set_child(Some(&top));
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, Some(on_stale));
    win.present();
    preview_tagbar_set_shown(app, true);
    STALE.set(0);
    spin(100);
    World { win, view, top, app, dir }
}

fn set_raw(w: &World, raw: bool) {
    preview_state_set_raw(w.app, raw as _);
}

fn set_kind(w: &World, kind: c_int) {
    preview_state::set_detected(w.app, kind, None, None);
}

/// Show the file in the preview (a PDF, rendered unless raw), render it
fn show(w: &World, name: &str, raw: bool) {
    let path = in_dir(w, name);
    preview_full_reset(w.app, Some(std::path::Path::new(&path)));
    preview_state::set_file(w.app, Some(path.as_bytes()), Some(name.as_bytes()));
    set_kind(w, FILE_KIND_PDF);
    set_raw(w, raw);
    render_pdf_preview(w.app, name.as_bytes(), path.as_bytes());
}

fn world_free(w: World) {
    #[cfg(have_poppler)]
    {
        // Every task ended (the app outlives them): the shown one dropped by
        // the preview of a missing file (its error resets the outline), the
        // old cancellable held by this test and the tagbar (its outline's
        // owner) only
        let old = w.app.preview_cancellable.get();
        show(&w, "gone.pdf", false);
        wait_text(&w, "Cannot open PDF: gone.pdf");
        let old_done = || old.as_ref().is_none_or(|c| c.ref_count() <= 2);
        let current_done = || w.app.preview_cancellable.get().is_none_or(|c| c.ref_count() <= 2); // the app's, ours
        wait_until(Duration::from_secs(10), || old_done() && current_done());
        assert!(old_done());
        spin(100);
    }
    if let Some(job) = w.app.preview_cancellable.get() {
        job.cancel();
    }
    w.app.preview_cancellable.clear();
    w.win.destroy();
    spin(50);
    preview_state_free(w.app);
    app_events_free(w.app);
    let status = std::process::Command::new("rm").args(["-rf", &w.dir]).status().unwrap();
    assert!(status.success());
}

#[cfg(have_poppler)]
use poppler_cases::*;

#[cfg(have_poppler)]
mod poppler_cases {
    use super::*;
    use crate::support::gui::{ancestor, nth, to};
    use gtk4::TextSearchFlags;
    use lookin::preview::pdf::pdf_preview_goto_page;
    use lookin::preview::pdf_page::PdfPage;
    use lookin::preview::pdf_select::{select_range, selection};
    use lookin::preview::preview_state::preview_state_set_zoom;
    use lookin::search::search::{
        do_viewer_search, hide_search, search_bar_new, search_free, search_init, show_search,
    };
    use lookin::widgets::minimap_render::texture_source;

    /// The pictures of the buffer, in order, with the offset of each
    pub fn pictures(w: &World) -> (Vec<PdfPage>, Vec<c_int>) {
        let mut list = Vec::new();
        let mut offsets = Vec::new();
        let mut it = w.view.buffer().start_iter();
        loop {
            if let Some(p) = it.paintable().and_downcast::<PdfPage>() {
                list.push(p);
                offsets.push(it.offset());
            }
            if !it.forward_char() {
                break;
            }
        }
        (list, offsets)
    }

    /// The pages of the preview
    pub fn sheets(w: &World) -> Vec<PdfPage> {
        pictures(w).0
    }

    fn wait_for(what: &str, done: impl Fn() -> bool) {
        assert!(wait_until(Duration::from_secs(10), done), "{what}");
    }

    /// Until these pages have their picture
    pub fn wait_loaded(w: &World, pages: &[usize]) {
        let sheets = sheets(w);
        wait_for("pages rendered", || pages.iter().all(|&i| sheets[i].texture().is_some()));
    }

    pub fn tagbar_rows(w: &World) -> u32 {
        tagbar(w).and_then(|l| l.model()).map_or(0, |m| m.n_items())
    }

    fn tagbar(w: &World) -> Option<gtk4::ListView> {
        preview_tagbar_list(w.app).and_downcast()
    }

    /// The buffer rectangle of the picture at offset (its top on the line's baseline)
    pub fn picture_rect(w: &World, offset: c_int, p: &PdfPage) -> Rectangle {
        let r = w.view.iter_location(&w.view.buffer().iter_at_offset(offset));
        let (width, height) = (p.intrinsic_width(), p.intrinsic_height());
        Rectangle::new(r.x(), r.y() + r.height() - height, width, height)
    }

    pub fn vadj(w: &World) -> Adjustment {
        w.view.vadjustment().unwrap()
    }

    pub fn vvalue(w: &World) -> f64 {
        vadj(w).value()
    }

    pub fn wait_rows(w: &World, n: u32) {
        wait_until(Duration::from_secs(10), || tagbar_rows(w) >= n);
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
        match pdf_preview_page_at(w.app, x, y) {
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

    fn scrolled(w: &World) -> ScrolledWindow {
        ancestor(&w.view).unwrap()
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
        let fit = scrolled(&w).width() - 60;
        for p in &pics {
            let scale = p.scale();
            assert!(close(scale, fit as f64 / 595.0, 1e-9));
            let (width, height) = (p.intrinsic_width(), p.intrinsic_height());
            assert_eq!(width, (595.0 * scale) as c_int);
            assert_eq!(height, (842.0 * scale) as c_int);
            // Its minimap copy, an image surface
            let texture = p.texture().expect("a rendered page");
            let small = texture_source(&texture).expect("the minimap's copy");
            assert_eq!(small.width(), 220);
            assert_eq!(small.height(), (height as f64 * 220.0 / width as f64 + 0.5) as c_int);
        }
        assert!(!get_data_ptr(&w.view.buffer(), c"minimap_paged").is_null());
        assert_eq!(w.view.wrap_mode(), gtk4::WrapMode::WordChar);

        // The bookmarks: the group shows on page 3, as the next one
        wait_rows(&w, 4);
        assert_eq!(tagbar_rows(&w), 4);
        let list = tagbar(&w).unwrap();
        const PAGE_OF_ROW: [usize; 4] = [0, 1, 2, 2];
        for (i, &page) in PAGE_OF_ROW.iter().enumerate() {
            list.emit_by_name::<()>("activate", &[&(i as u32)]);
            let b = w.view.buffer();
            let at = b.iter_at_mark(&b.get_insert());
            // the badge line of its page: the line before the picture's, less the blank one
            assert_eq!(at.line(), b.iter_at_offset(offsets[page]).line() - 2);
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
        let mut from = w.view.buffer().start_iter();
        for y in badge_y.iter_mut() {
            let (a, b) = from.forward_search("─── ", TextSearchFlags::TEXT_ONLY, None).expect("a badge");
            *y = w.view.iter_location(&a).y() as f64;
            from = b;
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
        let scale = pics[2].scale();
        let pic = picture_rect(&w, offsets[2], &pics[2]);
        assert!(show_point(&w, 2, 100.0, 0.25));
        let top = pic.y() as f64 + 100.0 * scale;
        let page_size = v.page_size();
        assert!(close(vvalue(&w), top - 0.25 * page_size, 1e-6));
        let visible = w.view.visible_rect();
        assert!(close(point_align(&w, 2, 100.0), (top - visible.y() as f64) / visible.height() as f64, 1e-9));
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
        assert!(page_at(&w, pic.x() + 30, pic.y() + 50, &mut page, &mut px, &mut py));
        assert_eq!(page, 2);
        assert!(close(px, 30.0 / scale, 1e-9));
        assert!(close(py, 50.0 / scale, 1e-9));
        assert!(page_at(&w, pic.x() + 1, pic.y() + pic.height() - 1, &mut page, &mut px, &mut py));
        assert_eq!(page, 2);
        // The right half of the picture too
        page = -1;
        assert!(page_at(&w, pic.x() + pic.width() - 2, pic.y() + 50, &mut page, &mut px, &mut py));
        assert_eq!(page, 2);
        assert!(close(px, (pic.width() - 2) as f64 / scale, 1e-9));
        assert!(close(py, 50.0 / scale, 1e-9));
        page = -1;
        assert!(!page_at(&w, pic.x() - 1, pic.y() + 50, &mut page, &mut px, &mut py));
        assert!(!page_at(&w, 5, 5, &mut page, &mut px, &mut py)); // the header
        assert_eq!(page, -1);
        let first = picture_rect(&w, offsets[0], &pics[0]);
        assert!(page_at(&w, first.x() + 1, first.y() + 1, &mut page, &mut px, &mut py));
        assert_eq!(page, 0);

        // Raw, or not a PDF: nothing
        set_raw(&w, true);
        assert!(!jump(&w, 1));
        assert!(!show_point(&w, 1, 10.0, 0.0));
        assert_eq!(point_align(&w, 1, 10.0), -1.0);
        assert!(!page_at(&w, pic.x() + 30, pic.y() + 50, &mut page, &mut px, &mut py));
        set_raw(&w, false);
        set_kind(&w, FILE_KIND_TEXT);
        assert!(!jump(&w, 1));
        assert!(!show_point(&w, 1, 10.0, 0.0));
        assert!(!page_at(&w, pic.x() + 30, pic.y() + 50, &mut page, &mut px, &mut py));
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
        assert!(get_data_ptr(&w.view.buffer(), c"minimap_paged").is_null());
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
        let start = text.find("--- Page 1 of 30 ---").expect("page 1");
        let span = cut - start;
        assert!(span >= 64 * 1024);
        assert!(span < 64 * 1024 + 40 * shown as usize);
        // The bar offers the rest
        assert!(label_text(first(first(&w.top))).contains("of 30 pages"));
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
        assert!(!visible(first(&w.top)));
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
        let top = w.view.visible_rect().y();
        let (_, offsets) = pictures(&w);
        let pic = picture_rect(&w, offsets[69], &pictures(&w).0[69]);
        assert!(pic.y() > top && pic.y() < top + 60, "page 70 at the top: {} in {}", pic.y(), top);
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
        let top = w.view.visible_rect().y();
        let (pics, offsets) = pictures(&w);
        let pic = picture_rect(&w, offsets[39], &pics[39]);
        assert!((pic.y() - top).abs() < 80, "page 40 at the top: {} in {}", pic.y(), top);
        assert!(pic.x() >= 0, "the left of a wide page is out of reach: {}", pic.x());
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
        let bar: Widget = search_bar_new(w.app, true).upcast();
        let top: gtk4::Box = to(&w.top);
        top.append(&bar);
        make_pdf(&w, "many.pdf", 60, 5, -1, None, None, false);
        show(&w, "many.pdf", false);
        wait_text(&w, "─── Page 60 of 60 ───");
        let sheets = sheets(&w);
        show_search(w.app, true, false);
        let entry = nth::<gtk4::Entry>(&bar, 0);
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

    fn all_labels(w: &Widget) -> String {
        all_of::<gtk4::Label>(w).iter().map(label_text).collect::<Vec<_>>().join("\n")
    }

    /// What Ctrl+C puts in the clipboard
    fn copied(w: &World) -> String {
        w.view.clipboard().set_text("(nothing)");
        w.view.emit_copy_clipboard();
        let got = std::rc::Rc::new(RefCell::new(String::from("(nothing)")));
        wait_until(Duration::from_secs(10), || {
            let to = got.clone();
            w.view.clipboard().read_text_async(gtk4::gio::Cancellable::NONE, move |t| {
                if let Ok(Some(t)) = t {
                    to.replace(t.to_string());
                }
            });
            spin(20);
            *got.borrow() != "(nothing)"
        });
        got.take()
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
        if gtk4::glib::find_program_in_path("gs").is_some() {
            let s = ps_surface(&in_dir(&w, "pic.ps"), 300.0, 400.0);
            let cr = Context::new(&s).unwrap();
            for _ in 0..2 {
                cr.rectangle(20.0, 20.0, 100.0, 100.0);
                cr.fill().unwrap();
                cr.show_page().unwrap();
            }
            drop(cr);
            s.finish();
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
        scrolled(&w).set_size_request(1300, -1);
        wait_until(Duration::from_secs(5), || STALE.get() != 0);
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
    let old = gtk4::gio::Cancellable::new();
    w.app.preview_cancellable.set(Some(old.clone()));
    show(&w, "doc.pdf", false);
    assert!(old.is_cancelled());
    assert!(!w.app.preview_cancellable.is_set());
    assert_eq!(
        buffer_text(&w),
        "[ PDF preview disabled for doc.pdf:\n  install libpoppler-glib-dev then rebuild (make). ]"
    );
    assert!(!pdf_preview_jump(w.app, 1));
    assert!(!pdf_preview_show_point(w.app, 0, 0.0, 0.0));
    assert_eq!(pdf_preview_point_align(w.app, 0, 0.0), -1.0);
    assert_eq!(pdf_preview_page_at(w.app, 0, 0), None);
    pdf_preview_refit(w.app);
    assert_eq!(STALE.get(), 0);
    world_free(w);
}
