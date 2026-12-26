//! Unit tests of preview_tagbar (rust/lookin/src/preview/preview_tagbar.rs):
//! the headings of the buffer's heading tags listed (one per line of a
//! range, in order) after the refresh delay, with the entries handed over
//! while their owner is not cancelled, the keys (o, Ctrl+K Ctrl+O, a
//! modifier alone keeping the chord) saving the preference, toggle and
//! set_shown / set_wanted, a row activated moving the cursor and the focus,
//! no tagbar: every call a no-op. Waits poll, up to a few seconds. Needs a
//! display: skipped without one.

use crate::support::app::{app_new, spin};
use crate::support::display::no_display;
use crate::support::gui::{find, focus_in};
use crate::support::{gdk_key, gdk_mods};
use crate::support::{poll, setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gd;
use gtk4::gio::Cancellable;
use gtk4::prelude::*;
use gtk4::{ListView, Paned, ScrolledWindow, TextBuffer, TextTag, TextView, Window};
use lookin::code::code_outline_tree::CodeOutlineEntry;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::App;
use lookin::core::nav_keys::NavPrefix;
use lookin::core::settings_store::{settings_store_load, settings_store_path};
use lookin::preview::preview_tagbar::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;

pub const SUITE: Suite = Suite {
    name: "preview_tagbar",
    display: true,
    cases: &[("headings", headings), ("keys", keys), ("none", none)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static LAYOUTS: Cell<i32> = const { Cell::new(0) };
    static DIR: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

/// Before any GLib call caches the user directories
fn init() {
    setenv("LANGUAGE", "C");
    let dir = tmp_dir("preview-tagbar-XXXXXX");
    setenv("XDG_CONFIG_HOME", dir.to_str().unwrap());
    DIR.set(dir);
}

fn fini() {
    let _ = std::fs::remove_dir_all(DIR.with_borrow(PathBuf::clone));
}

fn on_layout(_app: App) {
    LAYOUTS.set(LAYOUTS.get() + 1);
}

struct Fixture {
    app: App,
    win: Window,
    view: TextView,
    paned: Paned,
    buffer: TextBuffer,
}

fn setup(pref: bool) -> Fixture {
    LAYOUTS.set(0);
    let app = app_new();
    app_events_subscribe(app, AppEvent::LayoutChanged, Some(on_layout));
    app.settings_update(|s| s.preview_tagbar = pref);
    app.preview.cancellable.set(Some(Cancellable::new()));
    let win = Window::new();
    win.set_default_size(800, 400);
    let view = TextView::new();
    let sw = ScrolledWindow::new();
    sw.set_child(Some(&view));
    let paned = preview_tagbar_wrap(app, sw.upcast_ref(), &view);
    win.set_child(Some(&paned));
    let buffer = view.buffer();
    for name in ["md_h1", "md_h2", "bold"] {
        buffer.tag_table().add(&TextTag::new(Some(name)));
    }
    win.present();
    Fixture { app, win, view, paned, buffer }
}

fn teardown(f: Fixture) {
    let app = f.app;
    f.win.destroy();
    drop(f); // (what it holds would keep the widgets)
    spin(20);
    assert!(!app.preview.tagbar_made());
    app.preview.cancellable.clear();
    app_events_free(app);
}

fn insert(f: &Fixture, text: &str, tag: Option<&str>) {
    let tag = tag.map(|t| f.buffer.tag_table().lookup(t).expect("a tag"));
    f.buffer.insert_with_tags(&mut f.buffer.end_iter(), text, &tag.iter().collect::<Vec<_>>());
}

fn fill(f: &Fixture) {
    f.buffer.set_text("");
    insert(f, "Title\n", Some("md_h1"));
    for _ in 0..40 {
        insert(f, "body line\n", None);
    }
    insert(f, "Part\nTwo lines\n", Some("md_h2"));
    insert(f, "bold, not a heading\n", Some("bold"));
    for _ in 0..40 {
        insert(f, "more body\n", None);
    }
}

fn n_items(list: &ListView) -> u32 {
    list.model().unwrap().n_items()
}

fn list(app: App) -> Option<ListView> {
    app.preview.tagbar_list().and_downcast()
}

fn rows(app: App) -> u32 {
    list(app).map_or(0, |l| n_items(&l))
}

fn shown(app: App) -> bool {
    app.preview.tagbar_shown()
}

fn wanted(app: App) -> bool {
    preview_tagbar_wanted(app)
}

fn available(app: App) -> bool {
    app.preview.tagbar_available()
}

fn key(app: App, keyval: i32, mask: u32) -> bool {
    preview_tagbar_key(app, gdk_key(keyval as u32), gdk_mods(mask))
}

fn cursor_line(f: &Fixture) -> i32 {
    f.buffer.iter_at_mark(&f.buffer.get_insert()).line()
}

fn activate(list: &ListView, i: u32) {
    list.emit_by_name::<()>("activate", &[&i]);
}

/// The preference saved in settings.ini, None without the file
fn saved_pref() -> Option<bool> {
    let path = settings_store_path();
    if path.exists() {
        Some(settings_store_load(&path).preview_tagbar)
    } else {
        None
    }
}

fn settings_path() -> String {
    settings_store_path().to_str().unwrap().to_string()
}

fn pref(app: App) -> bool {
    app.settings.get().preview_tagbar
}

fn headings() {
    if no_display() {
        return;
    }
    let f = setup(true);
    let app = f.app;
    assert!(!available(app));
    assert!(!shown(app));
    assert!(wanted(app));
    fill(&f);
    // Not at once: after the refresh delay
    assert!(!shown(app));
    assert!(available(app));
    assert!(poll(|| shown(app)));
    // "Title", then the two lines of "Part"
    assert_eq!(rows(app), 3);

    // Entries handed over, listed while their owner is not cancelled
    let e = vec![CodeOutlineEntry::heading(b"Bookmark", 3, 20).unwrap()];
    app.preview.tagbar_set_outline(app.preview.cancellable.get().as_ref(), Some(std::rc::Rc::new(e)));
    assert!(poll(|| rows(app) == 4));
    // In the order of the lines: Title, Bookmark, Part, Two lines
    for (i, line) in [0, 20, 41, 42].into_iter().enumerate() {
        activate(&list(app).unwrap(), i as u32);
        assert_eq!(cursor_line(&f), line);
    }
    app.preview.cancellable.get().unwrap().cancel();
    fill(&f);
    // Listed again without it, "Title" still open
    assert!(poll(|| rows(app) == 3));

    // A row activated: the cursor on its line, the focus in the text
    let rows_list = list(app).unwrap();
    rows_list.grab_focus();
    activate(&rows_list, 1);
    assert_eq!(cursor_line(&f), 41);
    assert!(focus_in(&f.win, &f.view));

    // Toggle: hidden, the focus in the text; not saved
    let path = settings_path();
    let _ = std::fs::remove_file(&path);
    app.preview.tagbar_toggle();
    assert!(!shown(app));
    assert!(!wanted(app));
    assert!(pref(app));
    assert_eq!(LAYOUTS.get(), 1);
    assert!(!std::path::Path::new(&path).exists());
    // Off: the buffer is not followed (the hidden list keeps its rows),
    // read again when turned on
    let hidden_list: ListView = find(&f.paned).expect("the list");
    let before = n_items(&hidden_list);
    assert!(before > 0);
    f.buffer.set_text("");
    spin(200);
    assert_eq!(n_items(&hidden_list), before);
    app.preview.tagbar_toggle();
    assert!(!shown(app)); // no headings
    assert!(wanted(app));
    assert!(!available(app));
    assert!(app.preview.tagbar_list().is_none());
    teardown(f);
}

fn keys() {
    if no_display() {
        return;
    }
    let f = setup(false);
    let app = f.app;
    fill(&f);
    spin(200);
    assert!(!shown(app));
    let path = settings_path();
    let _ = std::fs::remove_file(&path);
    // o: shown, the focus in the list, saved
    assert!(key(app, gd::GDK_KEY_o, 0));
    assert!(shown(app));
    assert!(focus_in(&f.win, app.preview.tagbar_list().unwrap()));
    assert!(pref(app));
    assert_eq!(saved_pref(), Some(true));
    assert_eq!(LAYOUTS.get(), 1);
    // Not with a modifier, not in a nav prefix
    assert!(!key(app, gd::GDK_KEY_o, gd::GDK_ALT_MASK));
    app.nav.prefix.set(NavPrefix::G);
    assert!(!key(app, gd::GDK_KEY_o, 0));
    app.nav.prefix.set(NavPrefix::None);
    assert!(!key(app, gd::GDK_KEY_x, 0));
    // Ctrl+K, Shift alone, Ctrl+O: hidden, saved
    assert!(key(app, gd::GDK_KEY_k, gd::GDK_CONTROL_MASK));
    assert!(!key(app, gd::GDK_KEY_Shift_L, gd::GDK_CONTROL_MASK));
    assert!(!key(app, gd::GDK_KEY_Control_R, gd::GDK_CONTROL_MASK));
    assert!(!key(app, gd::GDK_KEY_Hyper_R, gd::GDK_CONTROL_MASK));
    assert!(preview_tagbar_key(
        app,
        gdk_key(gd::GDK_KEY_O as u32),
        gdk_mods(gd::GDK_CONTROL_MASK | gd::GDK_SHIFT_MASK)
    ));
    // Ctrl+Shift+O is not Ctrl+O: the chord ends without a toggle
    assert!(shown(app));
    assert!(key(app, gd::GDK_KEY_K, gd::GDK_CONTROL_MASK));
    assert!(key(app, gd::GDK_KEY_o, gd::GDK_CONTROL_MASK));
    assert!(poll(|| !shown(app)));
    assert!(!pref(app));
    assert!(focus_in(&f.win, &f.view));
    assert_eq!(saved_pref(), Some(false));
    // Ctrl+K then another key: taken, nothing
    assert!(key(app, gd::GDK_KEY_k, gd::GDK_CONTROL_MASK));
    assert!(key(app, gd::GDK_KEY_x, 0));
    assert!(!shown(app));

    // set_shown: the preference too, not saved; set_wanted: not it
    preview_tagbar_set_shown(app, true);
    assert!(shown(app));
    assert!(pref(app));
    assert_eq!(saved_pref(), Some(false));
    app.preview.tagbar_set_wanted(false);
    assert!(!shown(app));
    assert!(pref(app));
    app.preview.tagbar_place();
    let _ = std::fs::remove_file(&path);
    teardown(f);
}

fn none() {
    if no_display() {
        return;
    }
    let app = app_new();
    assert!(!key(app, gd::GDK_KEY_o, 0));
    app.preview.tagbar_set_outline(None, None);
    app.preview.tagbar_toggle();
    assert!(!available(app));
    assert!(!shown(app));
    assert!(!wanted(app));
    app.settings_update(|s| s.preview_tagbar = true);
    assert!(wanted(app));
    app.preview.tagbar_set_wanted(false);
    preview_tagbar_set_shown(app, false);
    assert!(!app.settings.get().preview_tagbar);
    app.preview.tagbar_place();
    assert!(app.preview.tagbar_list().is_none());
}
