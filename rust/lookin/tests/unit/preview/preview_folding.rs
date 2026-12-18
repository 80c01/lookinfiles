//! Unit tests of preview_folding (rust/lookin/src/preview/preview_folding.rs):
//! the block at the cursor and the cursor line marked, Tab folding the
//! block at the cursor (the state kept per file, the preview made stale,
//! the cursor back on the block after the rebuild), Shift+Tab cycling the
//! level, a click on a block's twisty, keys and clicks ignored when the
//! preview shows another file or no fold points. Needs a display: skipped
//! without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, iterate, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::app_events_subscribe;
use lookin::core::app_types::AppData;
use lookin::preview::preview_doc::{preview_doc_add_fold, preview_doc_free, preview_doc_new, preview_fold_free,
                                   PreviewDoc, PreviewFold};
use lookin::preview::preview_folding::{preview_folding_click, preview_folding_free, preview_folding_key,
                                       preview_folding_restoring, preview_folding_shown, preview_folding_state};
use lookin::preview::preview_state::preview_state_set_file;
use lookin::theme::palette::{palette_color, ROLES};
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "preview_folding",
    display: true,
    cases: &[
        ("marks", marks),
        ("keys", keys),
        ("click", click),
        ("buffer_replaced", buffer_replaced),
        ("scroll_back", scroll_back),
        ("nested_gone", nested_gone),
    ],
    ..Suite::BASE
};

/// APP_EVENT_PREVIEW_STALE (src/core/app_events.h)
const APP_EVENT_PREVIEW_STALE: c_int = 6;
/// PREVIEW_FOLD_AUTO, PREVIEW_FOLD_OPEN (src/preview/preview_doc.h)
const PREVIEW_FOLD_AUTO: c_int = 0;
const PREVIEW_FOLD_OPEN: c_int = c_int::MAX;
/// PREVIEW_FOLD_MARK_OPEN (src/preview/preview_doc.h)
const MARK_OPEN: &str = "\u{25BE}";
const PANGO_WEIGHT_BOLD: c_int = 700;

/// PAL_<NAME> (src/theme/palette.h): the index of the role in ROLES
fn pal(name: &str) -> c_int {
    ROLES.iter().position(|r| r.0.to_str() == Ok(name)).expect("a role") as c_int
}

thread_local! {
    static STALE: Cell<i32> = const { Cell::new(0) };
}

unsafe extern "C" fn on_stale(_app: *mut AppData) {
    STALE.set(STALE.get() + 1);
}

struct Fixture {
    app: *mut AppData,
    win: *mut g::GtkWidget,
}

fn spin() {
    for _ in 0..50 {
        iterate(false);
    }
}

fn spin_n(n: usize) {
    for _ in 0..n {
        iterate(false);
    }
}

/// The app is kept (leaked), as the C test did
fn setup() -> Fixture {
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
    let f = unsafe {
        let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 500, 300);
        (*app).text_view = g::gtk_text_view_new();
        (*app).buffer = g::gtk_text_view_get_buffer((*app).text_view.cast());
        let sw = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(sw.cast(), (*app).text_view);
        g::gtk_window_set_child(win.cast(), sw);
        g::gtk_window_present(win.cast());
        app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, Some(on_stale));
        Fixture { app, win }
    };
    STALE.set(0);
    spin();
    f
}

fn handlers_of(buffer: *mut g::GtkTextBuffer, app: *mut AppData) -> c_uint {
    // SAFETY: a live buffer
    unsafe {
        gobject::g_signal_handler_find(buffer.cast(), gobject::G_SIGNAL_MATCH_DATA, 0, 0, null_mut(), null_mut(),
                                       app.cast()) as c_uint
    }
}

fn teardown(f: Fixture) {
    // SAFETY: the fixture's app and window
    unsafe {
        preview_folding_free(f.app);
        assert!((*f.app).preview_folding.is_null());
        // The buffer's cursor no longer followed
        assert_eq!(handlers_of((*f.app).buffer, f.app), 0);
        g::gtk_window_destroy(f.win.cast());
    }
    spin();
}

/// header (line 0), block "o" lines 1-5 holding block "i" lines 3-4:
/// 0 "head\n" 5 "▾ o {\n" 11 "  a: 1,\n" 19 "  ▾ i {\n" 27 "    b\n" 33 "  }\n" 37 "}\n"
fn text() -> String {
    format!("head\n{MARK_OPEN} o {{\n  a: 1,\n  {MARK_OPEN} i {{\n    b\n  }}\n}}\n")
}

fn set_text(f: &Fixture, t: &str) {
    let c = cstr(t);
    // SAFETY: a live buffer; valid UTF-8
    unsafe { g::gtk_text_buffer_set_text((*f.app).buffer, c.as_ptr(), -1) };
}

fn add_fold(doc: *mut PreviewDoc, start: c_int, end: c_int, id: &str) {
    let c = cstr(id);
    // SAFETY: a live doc
    unsafe { preview_doc_add_fold(doc, start, end, c.as_ptr(), 0) };
}

fn shown(f: &Fixture, doc: *const PreviewDoc, path: Option<&str>) {
    let p = path.map(cstr);
    // SAFETY: the app; doc NULL or live; path NULL or a string
    unsafe { preview_folding_shown(f.app, doc, p.as_ref().map_or(null(), |c| c.as_ptr())) };
}

fn new_doc() -> *mut PreviewDoc {
    preview_doc_new()
}

fn free_doc(doc: *mut PreviewDoc) {
    // SAFETY: a doc of preview_doc_new(), freed once
    unsafe { preview_doc_free(doc) };
}

fn show(f: &Fixture, path: Option<&str>) {
    set_text(f, &text());
    let doc = new_doc();
    add_fold(doc, 5, 38, "o");
    add_fold(doc, 19, 36, "i");
    shown(f, doc, path);
    free_doc(doc);
}

fn set_file(f: &Fixture, path: &str, name: &str) {
    let (p, n) = (cstr(path), cstr(name));
    // SAFETY: the app; two strings
    unsafe { preview_state_set_file(f.app, p.as_ptr(), n.as_ptr()) };
}

fn iter() -> g::GtkTextIter {
    // SAFETY: a plain structure, filled by GTK before use
    unsafe { std::mem::zeroed() }
}

fn cursor_to(f: &Fixture, offset: c_int) {
    let mut it = iter();
    // SAFETY: a live buffer
    unsafe {
        g::gtk_text_buffer_get_iter_at_offset((*f.app).buffer, &mut it, offset);
        g::gtk_text_buffer_place_cursor((*f.app).buffer, &it);
    }
}

fn cursor(f: &Fixture) -> c_int {
    let mut it = iter();
    // SAFETY: a live buffer
    unsafe {
        let b = (*f.app).buffer;
        g::gtk_text_buffer_get_iter_at_mark(b, &mut it, g::gtk_text_buffer_get_insert(b));
        g::gtk_text_iter_get_offset(&it)
    }
}

fn lookup(f: &Fixture, tag: &str) -> *mut g::GtkTextTag {
    let n = cstr(tag);
    // SAFETY: a live buffer
    unsafe { g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table((*f.app).buffer), n.as_ptr()) }
}

fn tagged(f: &Fixture, tag: &str, offset: c_int) -> bool {
    let mut it = iter();
    let t = lookup(f, tag);
    // SAFETY: a live buffer and tag
    unsafe {
        g::gtk_text_buffer_get_iter_at_offset((*f.app).buffer, &mut it, offset);
        !t.is_null() && g::gtk_text_iter_has_tag(&it, t) != 0
    }
}

/// The paragraph background of a tag, "#rrggbb"
fn tag_background(f: &Fixture, tag: &str) -> String {
    let t = lookup(f, tag);
    let mut rgba: *mut gdk::GdkRGBA = null_mut();
    // SAFETY: a live tag; a boxed property read into a pointer (a copy,
    // freed here), NULL-terminated
    unsafe {
        gobject::g_object_get(t.cast(), c"paragraph-background-rgba".as_ptr(), &mut rgba as *mut *mut gdk::GdkRGBA,
                              null::<c_char>());
        let c = |v: f32| (v as f64 * 255.0 + 0.5) as c_uint;
        let s = format!("#{:02x}{:02x}{:02x}", c((*rgba).red), c((*rgba).green), c((*rgba).blue));
        gdk::gdk_rgba_free(rgba);
        s
    }
}

fn key(f: &Fixture, keyval: c_int, state: gdk::GdkModifierType) -> bool {
    // SAFETY: the app
    unsafe { preview_folding_key(f.app, keyval as c_uint, state) != 0 }
}

/// The fold state of path (a copy), None when never changed
struct Fold(*mut PreviewFold);

impl Drop for Fold {
    fn drop(&mut self) {
        // SAFETY: a copy of preview_folding_state(), freed once
        unsafe { preview_fold_free(self.0) };
    }
}

impl Fold {
    fn level(&self) -> c_int {
        // SAFETY: a live fold
        unsafe { (*self.0).level }
    }
    fn toggled(&self) -> c_uint {
        // SAFETY: a live fold and its table
        unsafe { glib::g_hash_table_size((*self.0).toggled.cast()) }
    }
    fn has(&self, id: &str) -> bool {
        let c = cstr(id);
        // SAFETY: a live table of strings
        unsafe { glib::g_hash_table_contains((*self.0).toggled.cast(), c.as_ptr().cast()) != 0 }
    }
}

fn state_of(app: *mut AppData, path: Option<&str>) -> Option<Fold> {
    let p = path.map(cstr);
    // SAFETY: app NULL or live; path NULL or a string
    let fold = unsafe { preview_folding_state(app, p.as_ref().map_or(null(), |c| c.as_ptr())) };
    (!fold.is_null()).then_some(Fold(fold))
}

fn restoring(f: &Fixture, path: &str) -> bool {
    let p = cstr(path);
    // SAFETY: the app; a string
    unsafe { preview_folding_restoring(f.app, p.as_ptr()) != 0 }
}

fn char_count(f: &Fixture) -> c_int {
    // SAFETY: a live buffer
    unsafe { g::gtk_text_buffer_get_char_count((*f.app).buffer) }
}

fn marks() {
    if no_display() {
        return;
    }
    let f = setup();
    // Nothing with fold points shown yet: no tags made
    set_text(&f, &text());
    shown(&f, null(), Some("/a.json"));
    assert!(lookup(&f, "fold_scope").is_null());
    set_file(&f, "/a.json", "a.json");
    // Marked as shown, the cursor not moved since
    set_text(&f, &text());
    cursor_to(&f, 28);
    let doc = new_doc();
    add_fold(doc, 5, 38, "o");
    add_fold(doc, 19, 36, "i");
    shown(&f, doc, Some("/a.json"));
    free_doc(doc);
    assert!(tagged(&f, "fold_cursor_line", 27));
    assert!(tagged(&f, "fold_scope", 19));
    cursor_to(&f, 28); // in "b": block i
    show(&f, Some("/a.json"));
    // A tag of the preview made after the marks'
    // SAFETY: a live buffer; an int property, NULL-terminated
    unsafe {
        g::gtk_text_buffer_create_tag((*f.app).buffer, c"later".as_ptr(), c"weight".as_ptr(), PANGO_WEIGHT_BOLD,
                                      null::<c_char>());
    }
    cursor_to(&f, 28);
    assert!(tagged(&f, "fold_scope", 19));
    assert!(tagged(&f, "fold_scope", 35));
    assert!(!tagged(&f, "fold_scope", 11));
    assert!(tagged(&f, "fold_cursor_line", 27));
    assert!(!tagged(&f, "fold_cursor_line", 19));
    // The line without its break
    assert!(tagged(&f, "fold_cursor_line", 31));
    assert!(!tagged(&f, "fold_cursor_line", 32));
    // Their colours: the block background, the hover one
    // SAFETY: palette strings live for the program
    unsafe {
        assert_eq!(Some(tag_background(&f, "fold_scope").as_str()), borrowed(palette_color(pal("bg_block"))));
        assert_eq!(Some(tag_background(&f, "fold_cursor_line").as_str()), borrowed(palette_color(pal("bg_hover"))));
    }
    // The cursor line tag above all others
    let line = lookup(&f, "fold_cursor_line");
    // SAFETY: a live tag and buffer
    unsafe {
        assert_eq!(g::gtk_text_tag_get_priority(line),
                   g::gtk_text_tag_table_get_size(g::gtk_text_buffer_get_tag_table((*f.app).buffer)) - 1);
    }
    // On a line of block o: o marked, i not
    cursor_to(&f, 12);
    assert!(tagged(&f, "fold_scope", 11));
    assert!(!tagged(&f, "fold_scope", 0));
    assert!(tagged(&f, "fold_cursor_line", 11));
    assert!(!tagged(&f, "fold_cursor_line", 27));
    // The header: no block, the line still marked
    cursor_to(&f, 2);
    assert!(!tagged(&f, "fold_scope", 11));
    assert!(tagged(&f, "fold_cursor_line", 0));
    // Something without fold points: the marks gone
    shown(&f, null(), Some("/a.json"));
    assert!(!tagged(&f, "fold_cursor_line", 0));
    cursor_to(&f, 12);
    assert!(!tagged(&f, "fold_cursor_line", 11));
    // A document without fold points, a NULL path: the same
    show(&f, Some("/a.json"));
    let empty = new_doc();
    shown(&f, empty, Some("/a.json"));
    free_doc(empty);
    assert!(!tagged(&f, "fold_cursor_line", 11));
    cursor_to(&f, 28);
    assert!(!tagged(&f, "fold_cursor_line", 27));
    assert!(!key(&f, gdk::GDK_KEY_Tab, 0));
    show(&f, None);
    assert!(!tagged(&f, "fold_cursor_line", 27));
    cursor_to(&f, 12);
    assert!(!tagged(&f, "fold_cursor_line", 11));
    teardown(f);
}

fn keys() {
    if no_display() {
        return;
    }
    let f = setup();
    set_file(&f, "/a.json", "a.json");
    show(&f, Some("/a.json"));
    assert!(state_of(f.app, Some("/a.json")).is_none());
    // Tab in block i: i toggled, stale, its focus kept
    cursor_to(&f, 30);
    assert!(key(&f, gdk::GDK_KEY_Tab, 0));
    assert_eq!(STALE.get(), 1);
    let fold = state_of(f.app, Some("/a.json")).expect("a fold state");
    assert_eq!(fold.level(), PREVIEW_FOLD_AUTO);
    assert!(fold.has("i"));
    assert_eq!(fold.toggled(), 1);
    drop(fold);
    assert!(restoring(&f, "/a.json"));
    assert!(!restoring(&f, "/b.json"));
    // Another file shown first: its cursor left where it is
    cursor_to(&f, 2);
    show(&f, Some("/b.json"));
    // (where setting the text left it: at the end)
    assert_eq!(cursor(&f), char_count(&f));
    assert!(!key(&f, gdk::GDK_KEY_KP_Tab, 0));
    set_file(&f, "/a.json", "a.json");
    show(&f, Some("/a.json"));
    cursor_to(&f, 30);
    assert!(key(&f, gdk::GDK_KEY_Tab, 0));
    assert!(key(&f, gdk::GDK_KEY_Tab, 0));
    let fold = state_of(f.app, Some("/a.json")).unwrap();
    assert!(fold.has("i"));
    drop(fold);
    STALE.set(1);
    // The rebuild shown: the cursor on block i's first line
    cursor_to(&f, 0);
    show(&f, Some("/a.json"));
    assert_eq!(cursor(&f), 19);
    assert!(!restoring(&f, "/a.json"));
    // KP_Tab toggles it back
    assert!(key(&f, gdk::GDK_KEY_KP_Tab, 0));
    let fold = state_of(f.app, Some("/a.json")).unwrap();
    assert_eq!(fold.toggled(), 0);
    drop(fold);
    // A block gone after the rebuild: the enclosing one gets the cursor
    cursor_to(&f, 28);
    assert!(key(&f, gdk::GDK_KEY_Tab, 0));
    set_text(&f, &text());
    let doc = new_doc();
    add_fold(doc, 5, 38, "o");
    shown(&f, doc, Some("/a.json"));
    free_doc(doc);
    assert_eq!(cursor(&f), 5);
    show(&f, Some("/a.json"));
    // Shift+Tab cycles the level, the hand toggles dropped
    STALE.set(0);
    cursor_to(&f, 12);
    assert!(key(&f, gdk::GDK_KEY_Tab, gdk::GDK_SHIFT_MASK));
    let fold = state_of(f.app, Some("/a.json")).unwrap();
    assert_eq!(fold.level(), 1);
    assert_eq!(fold.toggled(), 0);
    drop(fold);
    assert!(key(&f, gdk::GDK_KEY_ISO_Left_Tab, 0));
    assert!(key(&f, gdk::GDK_KEY_KP_Tab, gdk::GDK_SHIFT_MASK));
    let fold = state_of(f.app, Some("/a.json")).unwrap();
    assert_eq!(fold.level(), PREVIEW_FOLD_OPEN);
    drop(fold);
    assert!(key(&f, gdk::GDK_KEY_ISO_Left_Tab, 0));
    let fold = state_of(f.app, Some("/a.json")).unwrap();
    assert_eq!(fold.level(), 1);
    drop(fold);
    assert_eq!(STALE.get(), 4);
    // Header line: Tab taken, nothing done; Shift+Tab still cycles
    STALE.set(0);
    cursor_to(&f, 1);
    assert!(key(&f, gdk::GDK_KEY_Tab, 0));
    assert_eq!(STALE.get(), 0);
    // Not ours: other keys, Ctrl or Alt
    assert!(!key(&f, gdk::GDK_KEY_a, 0));
    cursor_to(&f, 12);
    assert!(!key(&f, gdk::GDK_KEY_Tab, gdk::GDK_CONTROL_MASK));
    assert!(!key(&f, gdk::GDK_KEY_Tab, gdk::GDK_ALT_MASK));
    assert_eq!(STALE.get(), 0);
    // Another file shown: nothing
    set_file(&f, "/b.json", "b.json");
    assert!(!key(&f, gdk::GDK_KEY_Tab, 0));
    assert!(state_of(f.app, Some("/b.json")).is_none());
    assert!(state_of(f.app, None).is_none());
    assert!(state_of(null_mut(), Some("/a.json")).is_none());
    teardown(f);
}

/// Widget coordinates of the middle of the character at offset
fn point_of(f: &Fixture, offset: c_int) -> (f64, f64) {
    let mut it = iter();
    // SAFETY: a live buffer and view
    unsafe {
        g::gtk_text_buffer_get_iter_at_offset((*f.app).buffer, &mut it, offset);
        let mut r: gdk::GdkRectangle = std::mem::zeroed();
        let view = (*f.app).text_view.cast();
        g::gtk_text_view_get_iter_location(view, &it, &mut r);
        let (mut wx, mut wy) = (0, 0);
        g::gtk_text_view_buffer_to_window_coords(view, g::GTK_TEXT_WINDOW_WIDGET, r.x + (r.width / 2).max(1),
                                                 r.y + r.height / 2, &mut wx, &mut wy);
        (wx as f64, wy as f64)
    }
}

fn click_at(f: &Fixture, offset: c_int) -> bool {
    let (x, y) = point_of(f, offset);
    // SAFETY: the app
    unsafe { preview_folding_click(f.app, x, y) != 0 }
}

fn click() {
    if no_display() {
        return;
    }
    let f = setup();
    set_file(&f, "/a.json", "a.json");
    // A gutter (the viewer's line numbers) and margins: widget and text
    // coordinates differ
    // SAFETY: a live view
    unsafe {
        let gutter = g::gtk_label_new(c"gutter".as_ptr());
        g::gtk_widget_set_size_request(gutter, 60, -1);
        let view = (*f.app).text_view.cast();
        g::gtk_text_view_set_gutter(view, g::GTK_TEXT_WINDOW_LEFT, gutter);
        g::gtk_text_view_set_left_margin(view, 40);
        g::gtk_text_view_set_top_margin(view, 30);
    }
    show(&f, Some("/a.json"));
    spin_n(100);
    // The twisty of block i (offset 21)
    assert!(click_at(&f, 21));
    assert_eq!(STALE.get(), 1);
    let fold = state_of(f.app, Some("/a.json")).unwrap();
    assert!(fold.has("i"));
    drop(fold);
    // Text past the twisty, the header: not handled
    assert!(!click_at(&f, 25));
    assert!(!click_at(&f, 1));
    assert_eq!(STALE.get(), 1);
    // A twisty that is not on its block's first line
    set_text(&f, &text());
    let doc = new_doc();
    add_fold(doc, 11, 38, "late");
    shown(&f, doc, Some("/a.json"));
    free_doc(doc);
    spin_n(100);
    assert!(!click_at(&f, 21));
    // Another file: nothing
    show(&f, Some("/a.json"));
    set_file(&f, "/b.json", "b.json");
    assert!(!click_at(&f, 21));
    assert_eq!(STALE.get(), 1);
    teardown(f);
}

fn nested_gone() {
    if no_display() {
        return;
    }
    let f = setup();
    set_file(&f, "/n.json", "n.json");
    // a (lines 0-6) > b (1-5) > c (2-4)
    let t = "a {\n b {\n  c {\n   x\n  }\n }\n}\n";
    set_text(&f, t);
    let doc = new_doc();
    add_fold(doc, 0, 28, "a");
    add_fold(doc, 4, 26, "b");
    add_fold(doc, 9, 23, "c");
    shown(&f, doc, Some("/n.json"));
    free_doc(doc);
    cursor_to(&f, 18); // in x: block c
    assert!(key(&f, gdk::GDK_KEY_Tab, 0));
    // Rebuilt without c: the cursor goes to b, the nearest one around it
    set_text(&f, t);
    let doc = new_doc();
    add_fold(doc, 0, 28, "a");
    add_fold(doc, 4, 26, "b");
    shown(&f, doc, Some("/n.json"));
    free_doc(doc);
    assert_eq!(cursor(&f), 4);
    teardown(f);
}

fn buffer_replaced() {
    if no_display() {
        return;
    }
    let f = setup();
    set_file(&f, "/a.json", "a.json");
    show(&f, Some("/a.json"));
    // A new buffer: its cursor followed, the old one's no more
    // SAFETY: live view and buffers; the old one kept by its reference
    let old = unsafe {
        let old = gobject::g_object_ref((*f.app).buffer.cast()) as *mut g::GtkTextBuffer;
        let b = g::gtk_text_buffer_new(null_mut());
        g::gtk_text_view_set_buffer((*f.app).text_view.cast(), b);
        gobject::g_object_unref(b.cast());
        (*f.app).buffer = b;
        old
    };
    show(&f, Some("/a.json"));
    cursor_to(&f, 12);
    assert!(tagged(&f, "fold_cursor_line", 11));
    let mut it = iter();
    // SAFETY: the old buffer, still referenced
    unsafe {
        g::gtk_text_buffer_get_iter_at_offset(old, &mut it, 28);
        g::gtk_text_buffer_place_cursor(old, &it);
    }
    assert!(tagged(&f, "fold_cursor_line", 11));
    assert_eq!(handlers_of(old, f.app), 0);
    // SAFETY: our reference
    unsafe { gobject::g_object_unref(old.cast()) };
    teardown(f);
}

/// The cursor's line in the view: true when shown
fn cursor_lines(f: &Fixture) -> (gdk::GdkRectangle, gdk::GdkRectangle) {
    let mut it = iter();
    // SAFETY: a live buffer and view
    unsafe {
        let b = (*f.app).buffer;
        g::gtk_text_buffer_get_iter_at_mark(b, &mut it, g::gtk_text_buffer_get_insert(b));
        let mut visible: gdk::GdkRectangle = std::mem::zeroed();
        let mut line: gdk::GdkRectangle = std::mem::zeroed();
        let view = (*f.app).text_view.cast();
        g::gtk_text_view_get_visible_rect(view, &mut visible);
        g::gtk_text_view_get_iter_location(view, &it, &mut line);
        (visible, line)
    }
}

fn cursor_visible(f: &Fixture) -> bool {
    let (visible, line) = cursor_lines(f);
    line.y >= visible.y && line.y + line.height <= visible.y + visible.height
}

fn wait_visible(f: &Fixture) {
    // SAFETY: plain GLib calls
    let cap = unsafe { glib::g_get_monotonic_time() } + 5 * 1_000_000;
    // SAFETY: as above
    while !cursor_visible(f) && unsafe { glib::g_get_monotonic_time() } < cap {
        iterate(false);
        // SAFETY: as above
        unsafe { glib::g_usleep(1000) };
    }
}

fn scroll_back() {
    if no_display() {
        return;
    }
    let f = setup();
    set_file(&f, "/long.json", "long.json");
    // 200 lines before block "deep"
    let mut t = String::new();
    for i in 0..200 {
        t.push_str(&format!("line {i}\n"));
    }
    let start = t.len() as c_int;
    t.push_str(&format!("{MARK_OPEN} deep {{\n  a\n}}\n"));
    let end = t.chars().count() as c_int - 1;
    t.push_str("tail\n");
    let doc = new_doc();
    add_fold(doc, start, end, "deep");
    set_text(&f, &t);
    shown(&f, doc, Some("/long.json"));
    cursor_to(&f, start + 10);
    // SAFETY: a live view and buffer
    unsafe {
        g::gtk_text_view_scroll_to_mark((*f.app).text_view.cast(), g::gtk_text_buffer_get_insert((*f.app).buffer),
                                        0.0, 1, 0.0, 0.5);
    }
    wait_visible(&f);
    assert!(cursor_visible(&f));
    assert!(key(&f, gdk::GDK_KEY_Tab, 0));
    // The rebuild starts at the top: the cursor and the view come back
    set_text(&f, &t);
    // SAFETY: a live view
    let v = unsafe { g::gtk_scrollable_get_vadjustment((*f.app).text_view.cast()) };
    // SAFETY: a live adjustment
    unsafe { g::gtk_adjustment_set_value(v, 0.0) };
    spin();
    // SAFETY: a live adjustment
    assert_eq!(unsafe { g::gtk_adjustment_get_value(v) }, 0.0);
    shown(&f, doc, Some("/long.json"));
    assert_eq!(cursor(&f), start);
    wait_visible(&f);
    assert!(cursor_visible(&f));
    // At the height it had (the middle), not at the top
    let (visible, line) = cursor_lines(&f);
    assert!(line.y - visible.y > visible.height / 4, "{} > {}", line.y - visible.y, visible.height / 4);
    free_doc(doc);
    teardown(f);
}
