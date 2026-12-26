//! Unit tests of preview_folding (rust/lookin/src/preview/preview_folding.rs):
//! the block at the cursor and the cursor line marked, Tab folding the
//! block at the cursor (the state kept per file, the preview made stale,
//! the cursor back on the block after the rebuild), Shift+Tab cycling the
//! level, a click on a block's twisty, keys and clicks ignored when the
//! preview shows another file or no fold points. Needs a display: skipped
//! without one.

use crate::support::app::{app_new, text_view};
use crate::support::display::no_display;
use crate::support::gui::{tags_at, to};
use crate::support::{gdk_key, gdk_mods};
use crate::support::{iterate, Suite};
use gtk4::gdk::{ffi as gd, Rectangle, RGBA};
use gtk4::prelude::*;
use gtk4::{Label, ScrolledWindow, TextBuffer, TextTag, TextView, TextWindowType, Window};
use lookin::core::app_events::app_events_subscribe;
use lookin::core::app_events::AppEvent;
use lookin::core::app_types::App;
use lookin::preview::preview_doc::{PreviewDoc, PreviewFold, PREVIEW_FOLD_AUTO};
use lookin::preview::preview_folding::*;
use lookin::preview::preview_state;
use lookin::theme::palette::{palette_color, ROLES};
use std::cell::Cell;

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

const PREVIEW_FOLD_OPEN: i32 = i32::MAX;
/// PREVIEW_FOLD_MARK_OPEN (preview/preview_doc.rs)
const MARK_OPEN: &str = "\u{25BE}";

/// PAL_<NAME> (src/theme/palette.h): the index of the role in ROLES
fn pal(name: &str) -> i32 {
    ROLES.iter().position(|r| r.0 == name).expect("a role") as i32
}

thread_local! {
    static STALE: Cell<i32> = const { Cell::new(0) };
}

fn on_stale(_app: App) {
    STALE.set(STALE.get() + 1);
}

struct Fixture {
    app: App,
    win: Window,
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

fn view(f: &Fixture) -> TextView {
    to(f.app.preview.text_view.get().expect("the view"))
}

fn buffer(f: &Fixture) -> TextBuffer {
    f.app.preview.buffer.get().expect("the buffer")
}

/// The app is kept (leaked), as the C test did
fn setup() -> Fixture {
    let app = app_new();
    let win = Window::new();
    win.set_default_size(500, 300);
    let sw = ScrolledWindow::new();
    sw.set_child(Some(&text_view(app)));
    win.set_child(Some(&sw));
    win.present();
    app_events_subscribe(app, AppEvent::PreviewStale, Some(on_stale));
    STALE.set(0);
    spin();
    Fixture { app, win }
}

fn teardown(f: Fixture) {
    preview_folding_free(f.app);
    assert!(!preview_folding_made(f.app));
    // The buffer's cursor no longer followed: no call into the freed state
    cursor_to(&f, 0);
    assert!(!preview_folding_made(f.app));
    f.win.destroy();
    spin();
}

/// header (line 0), block "o" lines 1-5 holding block "i" lines 3-4:
/// 0 "head\n" 5 "▾ o {\n" 11 "  a: 1,\n" 19 "  ▾ i {\n" 27 "    b\n" 33 "  }\n" 37 "}\n"
fn text() -> String {
    format!("head\n{MARK_OPEN} o {{\n  a: 1,\n  {MARK_OPEN} i {{\n    b\n  }}\n}}\n")
}

fn set_text(f: &Fixture, t: &str) {
    buffer(f).set_text(t);
}

fn add_fold(doc: &mut PreviewDoc, start: i32, end: i32, id: &str) {
    doc.add_fold(start, end, Some(id.as_bytes()), false);
}

fn shown(f: &Fixture, doc: Option<&PreviewDoc>, path: Option<&str>) {
    preview_folding_shown(f.app, doc, path.map(str::as_bytes));
}

fn new_doc() -> PreviewDoc {
    PreviewDoc::new()
}

fn show(f: &Fixture, path: Option<&str>) {
    set_text(f, &text());
    let mut doc = new_doc();
    add_fold(&mut doc, 5, 38, "o");
    add_fold(&mut doc, 19, 36, "i");
    shown(f, Some(&doc), path);
    drop(doc);
}

fn set_file(f: &Fixture, path: &str, name: &str) {
    preview_state::set_file(f.app, Some(path.as_bytes()), Some(name.as_bytes()));
}

fn cursor_to(f: &Fixture, offset: i32) {
    let b = buffer(f);
    b.place_cursor(&b.iter_at_offset(offset));
}

fn cursor(f: &Fixture) -> i32 {
    let b = buffer(f);
    b.iter_at_mark(&b.get_insert()).offset()
}

fn lookup(f: &Fixture, tag: &str) -> Option<TextTag> {
    buffer(f).tag_table().lookup(tag)
}

fn tagged(f: &Fixture, tag: &str, offset: i32) -> bool {
    lookup(f, tag).is_some_and(|t| buffer(f).iter_at_offset(offset).has_tag(&t))
}

/// The paragraph background of a tag, "#rrggbb"
fn tag_background(f: &Fixture, tag: &str) -> String {
    let rgba: RGBA = lookup(f, tag).unwrap().paragraph_background_rgba().expect("a colour");
    let c = |v: f32| (v as f64 * 255.0 + 0.5) as u32;
    format!("#{:02x}{:02x}{:02x}", c(rgba.red()), c(rgba.green()), c(rgba.blue()))
}

fn key(f: &Fixture, keyval: i32, state: gd::GdkModifierType) -> bool {
    preview_folding_key(f.app, gdk_key(keyval as u32), gdk_mods(state))
}

/// The fold state of path (a copy), None when never changed
struct Fold(PreviewFold);

impl Fold {
    fn level(&self) -> i32 {
        self.0.level
    }
    fn toggled(&self) -> u32 {
        self.0.toggled_count() as u32
    }
    fn has(&self, id: &str) -> bool {
        self.0.is_toggled(id.as_bytes())
    }
}

fn state_of(app: App, path: Option<&str>) -> Option<Fold> {
    preview_folding_state(app, path?.as_bytes()).map(Fold)
}

fn restoring(f: &Fixture, path: &str) -> bool {
    preview_folding_restoring(f.app, Some(path.as_bytes()))
}

fn char_count(f: &Fixture) -> i32 {
    buffer(f).char_count()
}

fn marks() {
    if no_display() {
        return;
    }
    let f = setup();
    // Nothing with fold points shown yet: no tags made
    set_text(&f, &text());
    shown(&f, None, Some("/a.json"));
    assert!(lookup(&f, "fold_scope").is_none());
    set_file(&f, "/a.json", "a.json");
    // Marked as shown, the cursor not moved since
    set_text(&f, &text());
    cursor_to(&f, 28);
    let mut doc = new_doc();
    add_fold(&mut doc, 5, 38, "o");
    add_fold(&mut doc, 19, 36, "i");
    shown(&f, Some(&doc), Some("/a.json"));
    drop(doc);
    assert!(tagged(&f, "fold_cursor_line", 27));
    assert!(tagged(&f, "fold_scope", 19));
    cursor_to(&f, 28); // in "b": block i
    show(&f, Some("/a.json"));
    // A tag of the preview made after the marks'
    let later = TextTag::builder().name("later").weight(700).build();
    buffer(&f).tag_table().add(&later);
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
    assert_eq!(tag_background(&f, "fold_scope"), palette_color(pal("bg_block")).as_str());
    assert_eq!(tag_background(&f, "fold_cursor_line"), palette_color(pal("bg_hover")).as_str());
    // The cursor line tag above all others
    let line = lookup(&f, "fold_cursor_line").unwrap();
    assert_eq!(line.priority(), buffer(&f).tag_table().size() - 1);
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
    shown(&f, None, Some("/a.json"));
    assert!(!tagged(&f, "fold_cursor_line", 0));
    cursor_to(&f, 12);
    assert!(!tagged(&f, "fold_cursor_line", 11));
    // A document without fold points, a NULL path: the same
    show(&f, Some("/a.json"));
    let empty = new_doc();
    shown(&f, Some(&empty), Some("/a.json"));
    drop(empty);
    assert!(!tagged(&f, "fold_cursor_line", 11));
    cursor_to(&f, 28);
    assert!(!tagged(&f, "fold_cursor_line", 27));
    assert!(!key(&f, gd::GDK_KEY_Tab, 0));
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
    assert!(key(&f, gd::GDK_KEY_Tab, 0));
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
    assert!(!key(&f, gd::GDK_KEY_KP_Tab, 0));
    set_file(&f, "/a.json", "a.json");
    show(&f, Some("/a.json"));
    cursor_to(&f, 30);
    assert!(key(&f, gd::GDK_KEY_Tab, 0));
    assert!(key(&f, gd::GDK_KEY_Tab, 0));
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
    assert!(key(&f, gd::GDK_KEY_KP_Tab, 0));
    let fold = state_of(f.app, Some("/a.json")).unwrap();
    assert_eq!(fold.toggled(), 0);
    drop(fold);
    // A block gone after the rebuild: the enclosing one gets the cursor
    cursor_to(&f, 28);
    assert!(key(&f, gd::GDK_KEY_Tab, 0));
    set_text(&f, &text());
    let mut doc = new_doc();
    add_fold(&mut doc, 5, 38, "o");
    shown(&f, Some(&doc), Some("/a.json"));
    drop(doc);
    assert_eq!(cursor(&f), 5);
    show(&f, Some("/a.json"));
    // Shift+Tab cycles the level, the hand toggles dropped
    STALE.set(0);
    cursor_to(&f, 12);
    assert!(key(&f, gd::GDK_KEY_Tab, gd::GDK_SHIFT_MASK));
    let fold = state_of(f.app, Some("/a.json")).unwrap();
    assert_eq!(fold.level(), 1);
    assert_eq!(fold.toggled(), 0);
    drop(fold);
    assert!(key(&f, gd::GDK_KEY_ISO_Left_Tab, 0));
    assert!(key(&f, gd::GDK_KEY_KP_Tab, gd::GDK_SHIFT_MASK));
    let fold = state_of(f.app, Some("/a.json")).unwrap();
    assert_eq!(fold.level(), PREVIEW_FOLD_OPEN);
    drop(fold);
    assert!(key(&f, gd::GDK_KEY_ISO_Left_Tab, 0));
    let fold = state_of(f.app, Some("/a.json")).unwrap();
    assert_eq!(fold.level(), 1);
    drop(fold);
    assert_eq!(STALE.get(), 4);
    // Header line: Tab taken, nothing done; Shift+Tab still cycles
    STALE.set(0);
    cursor_to(&f, 1);
    assert!(key(&f, gd::GDK_KEY_Tab, 0));
    assert_eq!(STALE.get(), 0);
    // Not ours: other keys, Ctrl or Alt
    assert!(!key(&f, gd::GDK_KEY_a, 0));
    cursor_to(&f, 12);
    assert!(!key(&f, gd::GDK_KEY_Tab, gd::GDK_CONTROL_MASK));
    assert!(!key(&f, gd::GDK_KEY_Tab, gd::GDK_ALT_MASK));
    assert_eq!(STALE.get(), 0);
    // Another file shown: nothing
    set_file(&f, "/b.json", "b.json");
    assert!(!key(&f, gd::GDK_KEY_Tab, 0));
    assert!(state_of(f.app, Some("/b.json")).is_none());
    assert!(state_of(f.app, None).is_none());
    teardown(f);
}

/// Widget coordinates of the middle of the character at offset
fn point_of(f: &Fixture, offset: i32) -> (f64, f64) {
    let view = view(f);
    let r = view.iter_location(&buffer(f).iter_at_offset(offset));
    let (x, y) = (r.x() + (r.width() / 2).max(1), r.y() + r.height() / 2);
    let (wx, wy) = view.buffer_to_window_coords(TextWindowType::Widget, x, y);
    (wx as f64, wy as f64)
}

fn click_at(f: &Fixture, offset: i32) -> bool {
    let (x, y) = point_of(f, offset);
    preview_folding_click(f.app, x, y)
}

fn click() {
    if no_display() {
        return;
    }
    let f = setup();
    set_file(&f, "/a.json", "a.json");
    // A gutter (the viewer's line numbers) and margins: widget and text
    // coordinates differ
    let gutter = Label::new(Some("gutter"));
    gutter.set_size_request(60, -1);
    let v = view(&f);
    v.set_gutter(TextWindowType::Left, Some(&gutter));
    v.set_left_margin(40);
    v.set_top_margin(30);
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
    let mut doc = new_doc();
    add_fold(&mut doc, 11, 38, "late");
    shown(&f, Some(&doc), Some("/a.json"));
    drop(doc);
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
    let mut doc = new_doc();
    add_fold(&mut doc, 0, 28, "a");
    add_fold(&mut doc, 4, 26, "b");
    add_fold(&mut doc, 9, 23, "c");
    shown(&f, Some(&doc), Some("/n.json"));
    drop(doc);
    cursor_to(&f, 18); // in x: block c
    assert!(key(&f, gd::GDK_KEY_Tab, 0));
    // Rebuilt without c: the cursor goes to b, the nearest one around it
    set_text(&f, t);
    let mut doc = new_doc();
    add_fold(&mut doc, 0, 28, "a");
    add_fold(&mut doc, 4, 26, "b");
    shown(&f, Some(&doc), Some("/n.json"));
    drop(doc);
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
    let old = buffer(&f);
    let new = TextBuffer::new(None);
    view(&f).set_buffer(Some(&new));
    f.app.preview.buffer.set(Some(&new));
    show(&f, Some("/a.json"));
    cursor_to(&f, 12);
    assert!(tagged(&f, "fold_cursor_line", 11));
    old.place_cursor(&old.iter_at_offset(28));
    assert!(tagged(&f, "fold_cursor_line", 11));
    assert!(!tags_at(&old, 28).contains(&"fold_cursor_line".to_string()));
    teardown(f);
}

/// What the view shows, the cursor's line (buffer coordinates)
fn cursor_lines(f: &Fixture) -> (Rectangle, Rectangle) {
    let b = buffer(f);
    (view(f).visible_rect(), view(f).iter_location(&b.iter_at_mark(&b.get_insert())))
}

fn cursor_visible(f: &Fixture) -> bool {
    let (visible, line) = cursor_lines(f);
    line.y() >= visible.y() && line.y() + line.height() <= visible.y() + visible.height()
}

fn wait_visible(f: &Fixture) {
    let cap = gtk4::glib::monotonic_time() + 5 * 1_000_000;
    while !cursor_visible(f) && gtk4::glib::monotonic_time() < cap {
        iterate(false);
        gtk4::glib::usleep(1000);
    }
}

/// The view at its top, once GTK has ended the scrolling asked before (on a
/// busy machine it still moves the view after the first set_value())
fn back_to_top(v: &gtk4::Adjustment) {
    let cap = gtk4::glib::monotonic_time() + 5 * 1_000_000;
    let mut still = 0;
    while still < 20 && gtk4::glib::monotonic_time() < cap {
        spin();
        still = if v.value() == 0.0 { still + 1 } else { 0 };
        v.set_value(0.0);
        gtk4::glib::usleep(5000);
    }
    assert_eq!(v.value(), 0.0);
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
    let start = t.len() as i32;
    t.push_str(&format!("{MARK_OPEN} deep {{\n  a\n}}\n"));
    let end = t.chars().count() as i32 - 1;
    t.push_str("tail\n");
    let mut doc = new_doc();
    add_fold(&mut doc, start, end, "deep");
    set_text(&f, &t);
    shown(&f, Some(&doc), Some("/long.json"));
    cursor_to(&f, start + 10);
    view(&f).scroll_to_mark(&buffer(&f).get_insert(), 0.0, true, 0.0, 0.5);
    wait_visible(&f);
    assert!(cursor_visible(&f));
    assert!(key(&f, gd::GDK_KEY_Tab, 0));
    // The rebuild starts at the top: the cursor and the view come back
    set_text(&f, &t);
    let v = view(&f).vadjustment().unwrap();
    back_to_top(&v);
    shown(&f, Some(&doc), Some("/long.json"));
    assert_eq!(cursor(&f), start);
    wait_visible(&f);
    assert!(cursor_visible(&f));
    // At the height it had (the middle), not at the top
    let (visible, line) = cursor_lines(&f);
    assert!(line.y() - visible.y() > visible.height() / 4, "{} > {}", line.y() - visible.y(), visible.height() / 4);
    drop(doc);
    teardown(f);
}
