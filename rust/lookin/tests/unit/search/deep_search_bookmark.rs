//! Unit tests of deep_search_bookmark (rust/lookin/src/search/deep_search_bookmark.rs),
//! with the real bookmarks and Deep Search tab, the configuration in a
//! temporary folder: Save Search as Bookmark (its dialog: name, folder,
//! check and hint) writes the criteria to searches/<id>.ini and adds a
//! bookmark lookinfiles-search://<id>; an empty name keeps the default one;
//! Cancel saves nothing; no bookmarks or no tab: no dialog. Opening the
//! bookmark runs the search; a missing one shows a message.
//! Needs a display: skipped without one.

use crate::support::app::{app_new, label_page, notebook, notice, spin, viewer_box};
use crate::support::display::no_display;
use crate::support::gui::{all_of, ancestor, emit, find, label_text, nth, sensitive, window};
use crate::support::utf8::AsUtf8;
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::ResponseType;
use lookin::core::app_types::App;
use lookin::core::app_types::DeepSearchRequest;
use lookin::explorer::bookmarks::{bookmarks_free, bookmarks_init};
use lookin::search::deep_search_bookmark::{deep_search_bookmark_open, deep_search_bookmark_save};
use lookin::search::deep_search_request::deep_search_request_run;
use lookin::search::deep_search_store::*;
use lookin::search::deep_search_tab::{deep_search_tab_close, deep_search_tab_read_saved};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "deep_search_bookmark",
    display: true,
    cases: &[
        ("save", save),
        ("current_folder", current_folder),
        ("cancel", cancel),
        ("no_dialog", no_dialog),
        ("open_missing", open_missing),
    ],
    init: Some(init),
    fini: Some(fini),
};

use lookin::widgets::dialog::{window_overlay_new, AppDialog};

thread_local! {
    static HOME: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

/// Before any GLib call caches the user directories
fn init() {
    setenv("LANGUAGE", "C");
    let home = tmp_dir("dsbm-home-XXXXXX");
    setenv("XDG_CONFIG_HOME", home.to_str().unwrap());
    HOME.set(home);
}

fn fini() {
    let _ = std::fs::remove_dir_all(HOME.with_borrow(PathBuf::clone));
}

struct World {
    app: App,
    win: gtk4::Window,
    dir: String,
}

fn world_new(with_tab: bool) -> World {
    let app = app_new();
    let bx = viewer_box(app);
    label_page(&notebook(app), "preview", "Preview");
    app.workspaces.count.set(1);
    let win = window(window_overlay_new(Some(bx.upcast_ref())));
    win.set_default_size(1000, 700);
    app.frame.window.set(Some(&win));
    let dir = tmp_dir("dsbm-XXXXXX").to_str().unwrap().to_owned();
    app.explorer.base_dir.set(Some(b"/"));
    bookmarks_init(app);
    if with_tab {
        app.requests.deep_search.replace(Some(DeepSearchRequest {
            folder: Some(dir.clone().into()),
            extensions: Some(String::from("c, h")),
            min_size: Some(String::from("1024")),
            ..Default::default()
        }));
        deep_search_request_run(app);
        app.requests.deep_search.replace(None);
        spin(100);
        assert!(app.pages.deep_search.is_set());
    }
    World { app, win, dir }
}

fn world_free(w: World) {
    deep_search_tab_close(w.app);
    spin(100);
    w.win.destroy();
    spin(50);
    bookmarks_free(w.app);
    w.app.explorer.base_dir.clear();
    let _ = std::fs::remove_dir(&w.dir);
}

/// How the next dialog is answered, and what it showed
#[derive(Default)]
struct Answer {
    name: Option<&'static str>,     // typed, None: kept
    toggle: bool,                   // the check toggled
    response: Option<ResponseType>, // None: Enter
    initial: Option<String>,        // the name proposed
    hint_before: Option<String>,
    hint_after: Option<String>,
    message: Option<String>, // a message dialog's text
    check_active: bool,
    check_sensitive: bool,
    seen: i32,
}

fn answer(name: Option<&'static str>, toggle: bool, response: Option<ResponseType>) -> Answer {
    Answer { name, toggle, response, ..Answer::default() }
}

fn hint_of(dialog: &AppDialog) -> Option<String> {
    let hint = find::<gtk4::CheckButton>(dialog)?.next_sibling()?;
    Some(label_text(hint))
}

/// The last label of the dialog (the message)
fn last_label(root: &AppDialog) -> Option<String> {
    let labels = all_of::<gtk4::Label>(root);
    labels.iter().rfind(|l| ancestor::<gtk4::Button>(l).is_none()).map(label_text)
}

/// The dialog open answered as a says: false when there is none
fn answer_dialog(win: &gtk4::Window, a: &mut Answer) -> bool {
    let Some(dialog) = find::<AppDialog>(win) else { return false };
    a.seen += 1;
    let Some(entry) = find::<gtk4::Entry>(&dialog) else {
        a.message = last_label(&dialog);
        dialog.response(a.response.unwrap_or(ResponseType::None));
        return true;
    };
    let check = nth::<gtk4::CheckButton>(&dialog, 0);
    a.initial = Some(entry.text().into());
    a.hint_before = hint_of(&dialog);
    a.check_active = check.is_active();
    a.check_sensitive = sensitive(&check);
    if let Some(name) = a.name {
        entry.set_text(name);
    }
    if a.toggle {
        check.set_active(!a.check_active);
    }
    a.hint_after = hint_of(&dialog);
    match a.response {
        Some(response) => dialog.response(response),
        // Enter in the name
        None => emit(&nth::<gtk4::Text>(&entry, 0), "activate"),
    }
    true
}

/// What run does, the next dialog answered as a says
fn answering(w: &World, a: Answer, run: impl FnOnce()) -> Answer {
    let a = Rc::new(RefCell::new(a));
    let (seen, win) = (a.clone(), w.win.clone());
    let source = glib::timeout_add_local(Duration::from_millis(10), move || {
        let mut now = std::mem::take(&mut *seen.borrow_mut());
        let done = answer_dialog(&win, &mut now);
        *seen.borrow_mut() = now;
        if done {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
    run();
    spin(50);
    if a.borrow().seen == 0 {
        source.remove();
    }
    a.take()
}

fn bookmarks_xml() -> String {
    let config = lookin::core::app_paths::app_config_path().to_str().unwrap().to_string();
    std::fs::read_to_string(PathBuf::from(config).join("bookmarks.xml")).unwrap_or_default()
}

/// The id of the last lookinfiles-search:// target in bookmarks.xml
fn last_id() -> Option<String> {
    let xml = bookmarks_xml();
    let p = xml.rfind("lookinfiles-search://")?;
    let start = p + "lookinfiles-search://".len();
    Some(xml[start..(start + 16).min(xml.len())].to_owned())
}

fn store_path(id: &str) -> String {
    String::from_utf8(deep_search_store_path(id.as_bytes()).unwrap()).unwrap()
}

fn store_load(path: &str) -> Option<SavedDeepSearch> {
    deep_search_store_load(path.as_bytes())
}

fn st<T: AsUtf8>(p: &Option<T>) -> Option<&str> {
    p.as_ref().and_then(AsUtf8::as_utf8)
}

fn save() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    let a = answer(Some("  My search  "), false, None); // Enter
    let a = answering(&w, a, || deep_search_bookmark_save(w.app));
    assert_eq!(a.seen, 1);
    assert!(!a.check_active);
    assert!(a.check_sensitive);
    // The hint names the folder searched
    let hint = a.hint_before.clone().unwrap();
    assert!(hint.contains("Searches "));
    assert!(!hint.contains("current folder"));
    assert!(hint.contains(&w.dir));
    assert_eq!(notice(w.app).as_deref(), Some("Saved search “My search” to bookmarks"));
    let xml = bookmarks_xml();
    assert!(xml.contains("My search"));
    assert!(!xml.contains("  My search"));
    let id = last_id().unwrap();
    let path = store_path(&id);
    let s = store_load(&path).expect("a saved search");
    assert_eq!(st(&s.folder), Some(w.dir.as_str()));
    assert!(!s.use_current_folder);
    assert_eq!(st(&s.extensions), Some("c, h"));
    assert_eq!(st(&s.min_size), Some("1024"));
    let _ = std::fs::remove_file(&path);
    world_free(w);
}

fn current_folder() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    // The check toggled: the explorer's folder, the name left empty: the default one
    let a = answer(Some("   "), true, Some(ResponseType::Ok));
    let a = answering(&w, a, || deep_search_bookmark_save(w.app));
    assert_eq!(a.seen, 1);
    assert!(a.hint_after.as_deref().unwrap().contains("current folder"));
    assert_ne!(a.hint_before, a.hint_after);
    let cur = deep_search_tab_read_saved(w.app).expect("criteria");
    let def = String::from_utf8(saved_deep_search_default_name(Some(&cur))).unwrap();
    assert_eq!(a.initial.as_deref(), Some(def.as_str()));
    assert_eq!(notice(w.app), Some(format!("Saved search “{def}” to bookmarks")));
    let id = last_id().unwrap();
    let path = store_path(&id);
    let s = store_load(&path).expect("a saved search");
    assert!(s.use_current_folder);
    assert!(s.folder.is_none());
    // Opened: the search runs in the tab, the target taken
    deep_search_tab_close(w.app);
    spin(50);
    w.app.requests.deep_search_open.set(deep_search_target_make(id.as_bytes()).as_deref());
    deep_search_bookmark_open(w.app);
    spin(100);
    {
        assert!(!w.app.requests.deep_search_open.is_set());
        assert!(w.app.pages.deep_search.is_set());
        let back = deep_search_tab_read_saved(w.app).expect("criteria");
        assert_eq!(st(&back.extensions), Some("c, h"));
        assert_eq!(st(&back.min_size), Some("1024"));
    }
    let _ = std::fs::remove_file(&path);
    world_free(w);
}

fn cancel() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    let before = bookmarks_xml();
    let a = answer(Some("Never"), false, Some(ResponseType::Cancel));
    let a = answering(&w, a, || deep_search_bookmark_save(w.app));
    assert_eq!(a.seen, 1);
    assert_eq!(before, bookmarks_xml());
    assert_eq!(notice(w.app), None);
    world_free(w);
}

fn no_dialog() {
    if no_display() {
        return;
    }
    let w = world_new(false);
    // No Deep Search tab
    let a = answer(None, false, Some(ResponseType::Ok));
    let a = answering(&w, a, || deep_search_bookmark_save(w.app));
    assert_eq!(a.seen, 0);
    world_free(w);
    // No bookmarks
    let w = world_new(true);
    bookmarks_free(w.app);
    let a = answering(&w, a, || deep_search_bookmark_save(w.app));
    assert_eq!(a.seen, 0);
    world_free(w);
}

fn open_missing() {
    if no_display() {
        return;
    }
    let w = world_new(false);
    let a = answer(None, false, Some(ResponseType::Ok));
    w.app.requests.deep_search_open.set(Some(b"lookinfiles-search://0123456789abcdef"));
    let a = answering(&w, a, || deep_search_bookmark_open(w.app));
    assert_eq!(a.seen, 1);
    assert_eq!(a.message.as_deref(), Some("Could not open this saved search."));
    assert!(!w.app.requests.deep_search_open.is_set());
    assert!(!w.app.pages.deep_search.is_set());
    world_free(w);
}
