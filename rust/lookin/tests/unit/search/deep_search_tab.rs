//! Unit tests of deep_search_tab (rust/lookin/src/search/deep_search_tab.rs
//! and deep_search_tab_form.rs): the tab shown on a folder (put after the
//! tool pages, made current, the name field focused), a search run by Enter
//! in a field and its summary, the form's errors (no folder, a missing one,
//! a size, a date, the depth, a regular expression, the sizes in the wrong
//! order), the criteria read back and a saved search run, the options that
//! exclude each other and their Alt keys, the category emptying the
//! extensions and typing in them setting it back, Reset, the folder buttons
//! (parent, the explorer's folder shown only when it differs), closing it
//! (Ctrl+W when shown, the close button, a middle click on its tab) and the
//! workspaces (put aside, back, removed); a search stopped by Escape right
//! after its start. Needs a display: skipped without one.

use crate::support::app::{app_new, label_page, notebook, spin, viewer_box};
use crate::support::display::no_display;
use crate::support::gui::{
    self, all, all_of, click_of, emit, focus_in, has_class, key, nth, release, to, tooltip, visible, window,
};
use crate::support::utf8::AsUtf8;
use crate::support::{iterate, setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::App;
use lookin::core::file_types::FileFamily;
use lookin::search::deep_query::EntryFilter;
use lookin::search::deep_search_store::SavedDeepSearch;
use lookin::search::deep_search_tab::*;
use std::cell::Cell;
use std::path::Path;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "deep_search_tab",
    display: true,
    cases: &[
        ("show_and_search", show_and_search),
        ("errors", errors),
        ("saved", saved),
        ("options", options),
        ("stop", stop),
        ("close_and_workspaces", close_and_workspaces),
    ],
    ..Suite::BASE
};

struct World {
    app: App,
    win: gtk4::Window,
    dir: String,
}

fn write_file(dir: &str, rel: &str, text: &str) {
    let p = Path::new(dir).join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, text).unwrap();
}

fn world_new() -> World {
    setenv("LANGUAGE", "C");
    let app = app_new();
    let bx = viewer_box(app);
    let nb = &notebook(app);
    label_page(nb, "preview", "Preview");
    app.pages.help.set(Some(label_page(nb, "help", "Help").upcast_ref()));
    label_page(nb, "other", "Other");
    app.workspaces.count.set(2);
    let win = window(&bx);
    win.set_default_size(1000, 700);
    app.frame.window.set(Some(&win));
    let dir = tmp_dir("dstab-XXXXXX").to_str().unwrap().to_owned();
    write_file(&dir, "a.txt", "hello\n");
    write_file(&dir, "b.c", "int x;\n");
    write_file(&dir, "sub/c.txt", "hello world\n");
    write_file(&dir, ".hidden.txt", "hello\n");
    set_base_dir(app, &dir);
    World { app, win, dir }
}

fn world_free(w: World) {
    deep_search_tab_close(w.app);
    spin(100);
    w.win.destroy();
    spin(50);
    std::fs::remove_dir_all(&w.dir).unwrap();
    w.app.explorer.base_dir.clear();
}

// The fields in order: folder, name, extensions, content, sizes, dates,
// exclude, depth
const F_FOLDER: usize = 0;
const F_NAME: usize = 1;
const F_EXT: usize = 2;
const F_CONTENT: usize = 3;
const F_MIN: usize = 4;
const F_MAX: usize = 5;
const F_BEFORE: usize = 7;
const F_DEPTH: usize = 9;

/// Whether deep_search_tab_open() gives the page of w
fn opens_page(w: &World) -> bool {
    let opened = deep_search_tab_open(w.app);
    opened.is_some() && opened == shown_page(w)
}

/// The page shown, None without one
fn shown_page(w: &World) -> Option<Widget> {
    w.app.pages.deep_search.get()
}

fn page(w: &World) -> Widget {
    shown_page(w).expect("the page")
}

fn field(w: &World, f: usize) -> gtk4::Entry {
    nth(page(w), f)
}

fn set_field(w: &World, f: usize, text: &str) {
    field(w, f).set_text(text);
}

fn field_text(w: &World, f: usize) -> String {
    field(w, f).text().into()
}

/// The widget of the page whose tooltip is tip
#[track_caller]
fn by_tip(w: &World, tip: &str) -> Widget {
    all(page(w)).into_iter().find(|c| tooltip(c).as_deref() == Some(tip)).expect(tip)
}

fn click(w: &World, tip: &str) {
    gui::click(by_tip(w, tip));
}

/// The label of the page with the CSS class css
fn by_class(w: &World, css: &str) -> gtk4::Label {
    all_of::<gtk4::Label>(page(w)).into_iter().find(|l| has_class(l, css)).expect(css)
}

fn status(w: &World) -> String {
    by_class(w, "ds-status").text().into()
}

/// The error under the form, None when hidden
fn error_text(w: &World) -> Option<String> {
    let e = by_class(w, "ds-error");
    visible(&e).then(|| e.text().into())
}

fn stop_button(w: &World) -> Widget {
    by_tip(w, "Stop the Search (Escape)")
}

/// The search's end (up to 10 s)
fn wait_end(w: &World) {
    let end = Instant::now() + Duration::from_secs(10);
    while visible(stop_button(w)) && Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    assert!(!visible(stop_button(w)));
    spin(20);
}

fn activate_name(w: &World) {
    emit(&field(w, F_NAME), "activate");
}

/// Enter in the name field, then the search's end
fn search_and_wait(w: &World) {
    activate_name(w);
    wait_end(w);
}

fn page_key(w: &World, keyval: i32, state: u32) -> bool {
    key(page(w), keyval, state)
}

fn option(w: &World, tip: &str) -> gtk4::ToggleButton {
    to(by_tip(w, tip))
}

fn check(w: &World, n: usize) -> gtk4::CheckButton {
    nth(page(w), n)
}

fn drop_down_select(w: &World, n: usize, item: u32) {
    nth::<gtk4::DropDown>(page(w), n).set_selected(item);
}

fn has_focus(w: &World, f: usize) -> bool {
    focus_in(&w.win, field(w, f))
}

fn show(app: App, path: &str) {
    deep_search_tab_show(app, path.as_bytes());
}

fn set_base_dir(app: App, dir: &str) {
    app.explorer.base_dir.set(Some(dir.as_bytes()));
}

const EXPLORER_FOLDER: &str = "Use the Explorer's Folder";

fn show_and_search() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    app.preview.panel.get().unwrap().set_visible(false);
    assert!(shown_page(&w).is_none());
    show(app, &w.dir);
    spin(50);
    assert!(shown_page(&w).is_some());
    assert!(app.preview.panel.get().unwrap().get_visible());
    let nb = &notebook(app);
    assert_eq!(nb.page_num(&page(&w)), Some(2)); // after the help page
    assert_eq!(nb.current_page(), Some(2));
    assert_eq!(field_text(&w, F_FOLDER), w.dir);
    assert!(has_focus(&w, F_NAME));
    assert_eq!(status(&w), "Fill in the criteria, then press Enter");
    assert!(check(&w, 1).is_active());
    assert!(!page_key(&w, gdk::GDK_KEY_F5, gdk::GDK_CONTROL_MASK)); // with Ctrl: not ours
    assert_eq!(status(&w), "Fill in the criteria, then press Enter");
    // The folder is the explorer's: no button to put it back
    assert!(!visible(by_tip(&w, EXPLORER_FOLDER)));
    // Names with "txt" (not the hidden one)
    set_field(&w, F_NAME, "txt");
    search_and_wait(&w);
    assert!(status(&w).starts_with("2 found · 4 entries in 2 folders · "));
    let re = regex_match(" · [0-9]+\\.[0-9] s$", &status(&w)); // under a minute
    assert!(re);
    assert!(visible(by_tip(&w, "Search (Enter / F5)")));
    // Hidden ones too, with a content: "read" counted
    check(&w, 0).set_active(true);
    set_field(&w, F_CONTENT, "hello");
    search_and_wait(&w);
    assert!(status(&w).starts_with("3 found · 5 entries in 2 folders · 24 bytes read · "));
    // F5 searches again; files only, depth 1
    drop_down_select(&w, 1, 1);
    set_field(&w, F_DEPTH, "1");
    set_field(&w, F_CONTENT, "");
    assert!(page_key(&w, gdk::GDK_KEY_F5, 0));
    let end = Instant::now() + Duration::from_secs(10);
    while visible(stop_button(&w)) && Instant::now() < end {
        iterate(false);
    }
    assert!(status(&w).starts_with("2 found · "));
    assert!(!page_key(&w, gdk::GDK_KEY_Escape, 0)); // nothing running
                                                    // Showing it on another folder keeps the criteria
    let sub = format!("{}/sub", w.dir);
    show(app, &sub);
    assert_eq!(field_text(&w, F_FOLDER), sub);
    assert_eq!(field_text(&w, F_NAME), "txt");
    // Not the explorer's folder any more: the button shows, and puts it back
    assert!(visible(by_tip(&w, EXPLORER_FOLDER)));
    click(&w, EXPLORER_FOLDER);
    assert_eq!(field_text(&w, F_FOLDER), w.dir);
    assert!(!visible(by_tip(&w, EXPLORER_FOLDER)));
    set_field(&w, F_FOLDER, &sub);
    click(&w, "Parent Folder");
    assert_eq!(field_text(&w, F_FOLDER), w.dir);
    // The explorer moved: the button shows after the sync
    set_base_dir(app, &sub);
    deep_search_tab_sync_folder(app);
    assert!(visible(by_tip(&w, EXPLORER_FOLDER)));
    // No explorer folder: no button
    set_base_dir(app, "");
    deep_search_tab_sync_folder(app);
    assert!(!visible(by_tip(&w, EXPLORER_FOLDER)));
    set_base_dir(app, &sub);
    // Opened again: the folder typed kept
    assert!(opens_page(&w));
    assert_eq!(field_text(&w, F_FOLDER), w.dir);
    // Reset: the criteria back, the folder kept
    field(&w, F_DEPTH).grab_focus();
    click(&w, "Reset the Criteria and the Results");
    assert!(has_focus(&w, F_NAME));
    assert_eq!(field_text(&w, F_NAME), "");
    assert_eq!(field_text(&w, F_DEPTH), "");
    assert_eq!(field_text(&w, F_FOLDER), w.dir);
    assert_eq!(status(&w), "Fill in the criteria, then press Enter");
    assert!(!check(&w, 0).is_active());
    assert!(check(&w, 1).is_active());
    world_free(w);
}

fn regex_match(pattern: &str, text: &str) -> bool {
    glib::Regex::match_simple(pattern, text, glib::RegexCompileFlags::empty(), glib::RegexMatchFlags::empty())
}

fn assert_error(w: &World, f: Option<usize>, prefix: &str) {
    search_and_wait(w);
    let e = error_text(w);
    assert!(e.is_some());
    assert!(e.unwrap().starts_with(prefix));
    if let Some(f) = f {
        assert!(has_class(field(w, f), "error"));
        assert!(has_focus(w, f)); // the field to fix
    }
}

fn read_saved(app: App, s: &mut SavedDeepSearch) -> bool {
    match deep_search_tab_read_saved(app) {
        Some(read) => {
            *s = read;
            true
        }
        None => false,
    }
}

fn st<T: AsUtf8>(p: &Option<T>) -> Option<&str> {
    p.as_ref().and_then(AsUtf8::as_utf8)
}

fn errors() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    assert!(opens_page(&w));
    assert_eq!(field_text(&w, F_FOLDER), w.dir);
    set_field(&w, F_FOLDER, "  ");
    assert_error(&w, Some(F_FOLDER), "Type the folder to search");
    set_field(&w, F_FOLDER, "/no/such/folder");
    assert_error(&w, Some(F_FOLDER), "No such folder: /no/such/folder");
    set_field(&w, F_FOLDER, &w.dir);
    set_field(&w, F_MIN, "abc");
    assert_error(&w, Some(F_MIN), "Not a size: abc (sizes look like");
    assert!(!has_class(field(&w, F_FOLDER), "error")); // cleared
    set_field(&w, F_MIN, "10M");
    set_field(&w, F_MAX, "1k");
    assert_error(&w, None, "The minimum size is over the maximum");
    set_field(&w, F_MAX, "");
    set_field(&w, F_BEFORE, "soon");
    assert_error(&w, Some(F_BEFORE), "Not a date: soon (dates look like");
    set_field(&w, F_BEFORE, "");
    set_field(&w, F_MIN, "");
    set_field(&w, F_DEPTH, "0");
    assert_error(&w, Some(F_DEPTH), "The depth is a number of levels");
    set_field(&w, F_DEPTH, " 2x");
    assert_error(&w, Some(F_DEPTH), "The depth is a number of levels");
    set_field(&w, F_DEPTH, "10001");
    assert_error(&w, Some(F_DEPTH), "The depth is a number of levels");
    set_field(&w, F_DEPTH, "10000");
    search_and_wait(&w);
    assert_eq!(error_text(&w), None);
    assert!(!has_class(field(&w, F_DEPTH), "error")); // cleared
    set_field(&w, F_DEPTH, " 3 ");
    option(&w, "Regular Expression, PCRE Syntax (Alt+R)").set_active(true);
    set_field(&w, F_CONTENT, "(");
    assert_error(&w, Some(F_CONTENT), "Invalid regular expression: ");
    let mut s = SavedDeepSearch::default();
    assert!(!read_saved(app, &mut s)); // the error shown
    set_field(&w, F_CONTENT, "hel+o");
    search_and_wait(&w);
    assert_eq!(error_text(&w), None);
    assert!(status(&w).starts_with("2 found · "));
    world_free(w);
}

fn saved() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let mut s = SavedDeepSearch::default();
    assert!(!read_saved(app, &mut s)); // no tab
    s.use_current_folder = true;
    s.name = Some(String::from("c"));
    s.family = Some(FileFamily::Code);
    s.extensions = Some(String::from("txt")); // a category wins
    s.content_opts.regex = true;
    s.content_opts.fuzzy = true; // not with a regex
    s.kind = EntryFilter::Files;
    s.depth = Some(String::from("4"));
    s.exclude = Some(String::from("sub"));
    s.one_filesystem = false;
    deep_search_tab_run_saved(app, &s);
    let end = Instant::now() + Duration::from_secs(10);
    while visible(stop_button(&w)) && Instant::now() < end {
        iterate(false);
    }
    assert_eq!(field_text(&w, F_FOLDER), w.dir);
    assert!(status(&w).starts_with("1 found · ")); // b.c
    assert!(has_class(field(&w, F_EXT), "ds-off"));
    let mut back = SavedDeepSearch::default();
    assert!(read_saved(app, &mut back));
    assert_eq!(st(&back.folder), Some(w.dir.as_str()));
    assert!(!back.use_current_folder);
    assert_eq!(st(&back.name), Some("c"));
    assert_eq!(back.family, Some(FileFamily::Code));
    assert!(back.extensions.is_none());
    assert!(back.content_opts.regex);
    assert!(!back.content_opts.fuzzy);
    assert_eq!(back.kind, EntryFilter::Files);
    assert_eq!(st(&back.depth), Some("4"));
    assert_eq!(st(&back.exclude), Some("sub"));
    assert!(back.content.is_none());
    assert!(!back.one_filesystem);
    // Typing extensions sets "Any category" back; spaces stripped
    set_field(&w, F_EXT, " txt ");
    assert!(!has_class(field(&w, F_EXT), "ds-off"));
    set_field(&w, F_FOLDER, "");
    assert!(read_saved(app, &mut back));
    assert_eq!(back.family, None);
    assert_eq!(st(&back.extensions), Some("txt"));
    assert!(back.folder.is_none());
    assert!(back.use_current_folder);
    // The explorer's folder asked: the folder saved left aside
    let sub = format!("{}/sub", w.dir).into_bytes();
    s = SavedDeepSearch::default();
    s.use_current_folder = true;
    s.folder = Some(sub);
    deep_search_tab_run_saved(app, &s);
    wait_end(&w);
    assert_eq!(field_text(&w, F_FOLDER), w.dir);
    // The category again empties them
    drop_down_select(&w, 0, 2);
    assert_eq!(field_text(&w, F_EXT), "");
    world_free(w);
}

fn options() {
    if no_display() {
        return;
    }
    let w = world_new();
    show(w.app, &w.dir);
    let regex = option(&w, "Regular Expression, PCRE Syntax (Alt+R)");
    let fuzzy = option(&w, "Letters in Order, Not Next to Each Other: edvim Finds editor_vim (Alt+L)");
    let word = option(&w, "Whole Word (Alt+W)");
    let mc = option(&w, "Match Case (Alt+M)");
    assert!(page_key(&w, gdk::GDK_KEY_r, gdk::GDK_ALT_MASK));
    assert!(regex.is_active());
    assert!(page_key(&w, gdk::GDK_KEY_L, gdk::GDK_ALT_MASK)); // any case
    assert!(fuzzy.is_active());
    assert!(!regex.is_active());
    assert!(!word.get_sensitive());
    assert!(page_key(&w, gdk::GDK_KEY_w, gdk::GDK_ALT_MASK)); // taken, nothing done
    assert!(!word.is_active());
    assert!(page_key(&w, gdk::GDK_KEY_m, gdk::GDK_ALT_MASK));
    assert!(mc.is_active());
    assert!(!page_key(&w, gdk::GDK_KEY_x, gdk::GDK_ALT_MASK));
    assert!(!page_key(&w, gdk::GDK_KEY_m, gdk::GDK_ALT_MASK | gdk::GDK_CONTROL_MASK));
    regex.set_active(true);
    assert!(!fuzzy.is_active());
    assert!(word.get_sensitive());
    world_free(w);
}

/// Stopped right after the start (thousands of entries to go): the
/// buttons while it runs, then the status says so
fn stop() {
    if no_display() {
        return;
    }
    let w = world_new();
    for i in 0..4000 {
        write_file(&w.dir, &format!("many/d{:02}/f{i:04}", i / 100), "");
    }
    show(w.app, &w.dir);
    set_field(&w, F_NAME, "zzz");
    activate_name(&w);
    assert!(visible(stop_button(&w)));
    assert!(!visible(by_tip(&w, "Search (Enter / F5)")));
    assert_eq!(status(&w), "Searching…");
    assert!(visible(by_class(&w, "ds-current")));
    assert!(page_key(&w, gdk::GDK_KEY_Escape, 0)); // running: stopped
    wait_end(&w);
    assert!(status(&w).ends_with(" · stopped before the end"));
    assert!(!visible(by_class(&w, "ds-current")));
    world_free(w);
}

thread_local! {
    static CHROME: Cell<i32> = const { Cell::new(0) };
}

fn on_chrome(_app: App) {
    CHROME.set(CHROME.get() + 1);
}

fn close_and_workspaces() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    app_events_subscribe(app, AppEvent::ChromeChanged, Some(on_chrome));
    let nb = &notebook(app);
    show(app, &w.dir);
    spin(30);
    // Ctrl+W: closed when shown
    nb.set_current_page(Some(0));
    gtk4::prelude::GtkWindowExt::set_focus(&w.win, None::<&Widget>);
    assert!(!deep_search_tab_close_shown(app));
    assert!(shown_page(&w).is_some());
    nb.set_current_page(nb.page_num(&page(&w)));
    app.preview.panel.get().unwrap().set_visible(false); // current but not shown
    spin(30);
    assert!(!deep_search_tab_close_shown(app));
    app.preview.panel.get().unwrap().set_visible(true);
    spin(30);
    CHROME.set(0);
    assert!(deep_search_tab_close_shown(app));
    assert!(shown_page(&w).is_none());
    assert_eq!(nb.n_pages(), 3);
    assert_eq!(CHROME.get(), 1);
    assert!(!deep_search_tab_close_shown(app));
    // The close button
    show(app, &w.dir);
    spin(30);
    click(&w, "Close Deep Search");
    assert!(shown_page(&w).is_none());
    // A middle click on its tab
    show(app, &w.dir);
    spin(30);
    let label = nb.tab_label(&page(&w)).unwrap();
    release(&click_of(&label, gdk::GDK_BUTTON_MIDDLE), 1, 1.0, 1.0);
    assert!(shown_page(&w).is_none());
    // Workspaces: aside and back, the criteria kept
    show(app, &w.dir);
    set_field(&w, F_NAME, "kept");
    let pg = page(&w);
    let ws = move |k: usize| &app.workspaces.layouts[k];
    deep_search_tab_workspace_hidden(app, ws(0));
    assert!(shown_page(&w).is_none());
    assert!(app.workspaces.layouts[0].deep_search_page.get().as_ref() == Some(&pg));
    assert_eq!(nb.page_num(&pg), None);
    deep_search_tab_workspace_shown(app, ws(0));
    assert!(page(&w) == pg);
    assert!(!app.workspaces.layouts[0].deep_search_page.is_set());
    assert_eq!(nb.page_num(&pg), Some(2));
    assert_eq!(field_text(&w, F_NAME), "kept");
    // Removed: the one shown goes, the one aside too
    app.workspaces.current.set(1);
    deep_search_tab_workspace_removed(app, ws(0)); // not the one shown
    assert!(page(&w) == pg);
    deep_search_tab_workspace_removed(app, ws(1));
    assert!(shown_page(&w).is_none());
    assert_eq!(nb.n_pages(), 3);
    assert!(deep_search_tab_open(app).is_some());
    deep_search_tab_workspace_hidden(app, ws(0));
    deep_search_tab_workspace_removed(app, ws(0));
    assert!(!app.workspaces.layouts[0].deep_search_page.is_set());
    deep_search_tab_workspace_shown(app, ws(0)); // nothing aside
    assert!(shown_page(&w).is_none());
    app_events_free(app);
    world_free(w);
}
