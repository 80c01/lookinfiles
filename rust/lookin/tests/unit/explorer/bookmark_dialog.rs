//! Unit tests of bookmark_dialog (rust/lookin/src/explorer/bookmark_dialog.rs):
//! the target helpers (a path under HOME shown with '~', saved workspaces
//! and searches, URIs kept, file:// URIs and '~' turned into paths, a path
//! relative to base_dir, the default name from a URL's host or a file
//! name) and the dialogs, answered from a timeout: the message dialog (its
//! default button, OK, Cancel, dismissed), the bookmark dialog (a blank
//! location refused with the error class, cleared on typing, the "Current
//! Directory" button, the name defaulting to the location's, the folder
//! chosen, Remove) and the folder dialog (a blank name refused, the icon
//! chosen, no location). Needs a display: skipped without one.

use crate::support::app::{app_new, while_ticking};
use crate::support::display::no_display;
use crate::support::gui::{all_of, click, has_class, nth};
use crate::support::{iterate, setenv, Suite};
use gtk4::prelude::*;
use gtk4::{glib, Button, DropDown, Entry, Grid, Label, ToggleButton, Window};
use lookin::core::app_events::app_events_free;
use lookin::core::app_types::App;
use lookin::explorer::bookmark_dialog::{
    bookmark_default_name, bookmark_display_location, bookmark_item_dialog, bookmark_message,
    bookmark_normalize_target, BookmarkDialogSpec,
};
use lookin::notes::notebook_icons::NOTEBOOK_ICONS;
use lookin::widgets::dialog::{
    dismiss_top, window_overlay_new, AppDialog, APP_RESPONSE_CANCEL, APP_RESPONSE_OK, APP_RESPONSE_REJECT,
};
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, CStr};

pub const SUITE: Suite = Suite {
    name: "bookmark_dialog",
    display: true,
    cases: &[
        ("display_location", display_location),
        ("normalize_target", normalize_target),
        ("default_name", default_name),
        ("message", message),
        ("link_dialog", link_dialog),
        ("folder_dialog", folder_dialog),
    ],
    init: Some(init),
    ..Suite::BASE
};

const APP_RESPONSE_DELETE_EVENT: c_int = -4;

fn init() {
    setenv("LANGUAGE", "C");
}

/// What the timeout does with the dialog: texts typed into the entries
/// (None: as they are), the "Current Directory" button clicked, the folder
/// and icon chosen (None: as they are), then the response; a refused OK is
/// answered by the next one
#[derive(Clone, Copy)]
struct Answer {
    name: Option<&'static str>,
    location: Option<&'static str>,
    current_dir: bool,
    folder: Option<u32>,
    icon: Option<usize>,
    show_after: bool, // the dialog described again once typed
    response: c_int,
}

const ANSWER: Answer =
    Answer { name: None, location: None, current_dir: false, folder: None, icon: None, show_after: false, response: 0 };

thread_local! {
    static ANSWERS: RefCell<Vec<Answer>> = const { RefCell::new(Vec::new()) };
    static SEEN: RefCell<String> = const { RefCell::new(String::new()) };
}

fn home() -> String {
    glib::home_dir().to_str().unwrap().to_string()
}

/// The dialog's entries: "[text|error|editable]" each, the labels of its
/// buttons ('*' the default one)
fn describe(dialog: &AppDialog) {
    for e in all_of::<Entry>(dialog) {
        let t = e.text();
        let t = if t.starts_with(&home()) { "<home>" } else { t.as_str() };
        seen_push(&format!("[{t}|{}|{}]", i32::from(has_class(&e, "error")), i32::from(e.is_editable())));
    }
    for b in all_of::<Button>(dialog).iter().filter(|b| !b.is::<ToggleButton>()) {
        if let Some(label) = b.label() {
            seen_push(&format!(" <{label}{}>", if has_class(b, "default") { "*" } else { "" }));
        }
    }
}

fn seen_push(s: &str) {
    SEEN.with_borrow_mut(|seen| seen.push_str(s));
}

fn seen() -> String {
    SEEN.with_borrow(String::clone)
}

/// The dialog on top answered, if any
fn drive(win: &Window) {
    let (Some(dialog), false) = (all_of::<AppDialog>(win).pop(), ANSWERS.with_borrow(Vec::is_empty)) else { return };
    let a = ANSWERS.with_borrow_mut(|v| v.remove(0));
    seen_push("{");
    describe(&dialog);
    seen_push("}");
    let entries = all_of::<Entry>(&dialog);
    if let Some(name) = a.name {
        entries[0].set_text(name);
    }
    if let Some(location) = a.location {
        entries[1].set_text(location);
    }
    if a.current_dir {
        click(
            all_of::<Button>(&dialog).into_iter().find(|b| b.label().as_deref() == Some("Current Directory")).unwrap(),
        );
    }
    if let Some(folder) = a.folder {
        nth::<DropDown>(&dialog, 0).set_selected(folder);
    }
    if let Some(icon) = a.icon {
        nth::<ToggleButton>(nth::<Grid>(&dialog, 0), icon).set_active(true);
    }
    if a.show_after {
        seen_push("=>{");
        describe(&dialog);
        seen_push("}");
    }
    if a.response == APP_RESPONSE_DELETE_EVENT {
        dismiss_top(win);
    } else {
        dialog.response(a.response);
    }
}

struct World {
    app: App,
    win: Window,
}

fn setup(list: &[Answer], base_dir: Option<&str>) -> World {
    ANSWERS.set(list.to_vec());
    SEEN.set(String::new());
    let app = app_new();
    let win = Window::new();
    win.set_child(Some(&window_overlay_new(Some(Label::new(Some("x")).upcast_ref()))));
    win.present();
    app.window.set(Some(&win));
    app.base_dir.set(base_dir.map(str::as_bytes));
    World { app, win }
}

fn teardown(w: World) {
    assert!(ANSWERS.with_borrow(Vec::is_empty));
    w.win.destroy();
    app_events_free(w.app);
    while iterate(false) {}
}

fn under_home(rel: &str) -> String {
    format!("{}/{rel}", home())
}

fn display(target: Option<&str>) -> String {
    String::from_utf8(bookmark_display_location(target.map(str::as_bytes))).unwrap()
}

fn display_location() {
    assert_eq!(display(None), "");
    assert_eq!(display(Some(&under_home("projects/a"))), "~/projects/a");
    assert_eq!(display(Some(&home())), "~");
    // A sibling of HOME with its name as a prefix is not under it
    let p = format!("{}2/x", home());
    assert_eq!(display(Some(&p)), p);
    let p = format!("{}\\x", home());
    assert_eq!(display(Some(&p)), "~\\x");
    assert_eq!(display(Some("lookinfiles-session://0123abcd")), "Saved workspace");
    assert_eq!(display(Some("lookinfiles-search://deadbeef")), "Saved search");
    // An invalid id: a URI as it is
    assert_eq!(display(Some("lookinfiles-search://XYZ")), "lookinfiles-search://XYZ");
    assert_eq!(display(Some("/etc/hosts")), "/etc/hosts");
}

fn normalize(text: Option<&str>, base: Option<&str>) -> Option<String> {
    bookmark_normalize_target(text.map(str::as_bytes), base.map(str::as_bytes)).map(|v| String::from_utf8(v).unwrap())
}

fn normalize_target() {
    assert_eq!(normalize(None, None), None);
    assert_eq!(normalize(Some(" \t\n "), Some("/tmp")), None);
    assert_eq!(normalize(Some("  https://example.org/a b "), None).as_deref(), Some("https://example.org/a b"));
    assert_eq!(normalize(Some("file:///tmp/a%20b/../c"), None).as_deref(), Some("/tmp/c"));
    assert_eq!(normalize(Some("FILE:///etc/hosts"), None).as_deref(), Some("/etc/hosts"));
    // A file URI GLib cannot turn into a path stays a URI
    assert_eq!(normalize(Some("file:///a%2Fb"), None).as_deref(), Some("file:///a%2Fb"));
    assert_eq!(normalize(Some("~/w/./x/"), Some("/tmp")), Some(under_home("w/x")));
    assert_eq!(normalize(Some("~"), None), Some(home()));
    assert_eq!(normalize(Some("sub/../d"), Some("/srv/base")).as_deref(), Some("/srv/base/d"));
    // "~x" is a name, a relative base_dir is ignored (the current folder)
    let cwd = std::env::current_dir().unwrap().into_os_string().into_string().unwrap();
    assert_eq!(normalize(Some("~x"), Some("rel/dir")), Some(format!("{cwd}/~x")));
    assert_eq!(normalize(Some("/a//b/../c"), None).as_deref(), Some("/a/c"));
}

fn default_of(target: Option<&str>) -> String {
    String::from_utf8(bookmark_default_name(target.map(str::as_bytes))).unwrap()
}

fn default_name() {
    assert_eq!(default_of(None), "");
    assert_eq!(default_of(Some("")), "");
    assert_eq!(default_of(Some("https://user@www.example.org:8080/p?q")), "www.example.org");
    assert_eq!(default_of(Some("mailto://")), "mailto://");
    assert_eq!(default_of(Some("/home/u/projects/")), "projects");
    assert_eq!(default_of(Some("/")), "/");
}

/// The dialogs of f answered as asked
fn answering<R>(w: &World, f: impl FnOnce() -> R) -> R {
    let win = w.win.clone();
    while_ticking(10, move || drive(&win), f)
}

fn msg(w: &World, ok: &str, cancel: Option<&str>) -> bool {
    answering(w, || bookmark_message(w.app, "Title", "Text", ok, cancel))
}

fn message() {
    if no_display() {
        return;
    }
    let w = setup(&[Answer { response: APP_RESPONSE_OK, ..ANSWER }], None);
    assert!(msg(&w, "_Remove", Some("_Keep")));
    assert_eq!(seen(), "{ <_Keep*> <_Remove>}");
    teardown(w);

    let w = setup(&[Answer { response: APP_RESPONSE_DELETE_EVENT, ..ANSWER }], None);
    assert!(!msg(&w, "_OK", None));
    assert_eq!(seen(), "{ <_OK*>}");
    teardown(w);

    let w = setup(&[Answer { response: APP_RESPONSE_CANCEL, ..ANSWER }], None);
    assert!(!msg(&w, "_OK", Some("_Cancel")));
    teardown(w);
}

/// The FOLDERS of the C test
fn folders() -> Vec<String> {
    ["(top)", "Work", "Play"].iter().map(|s| s.to_string()).collect()
}

fn notebook_icon(i: usize) -> Option<&'static CStr> {
    Some(NOTEBOOK_ICONS[i])
}

/// The outputs, set on OK only
struct Out {
    name: Option<String>,
    target: Option<String>,
    icon: Option<&'static CStr>,
    folder: c_uint,
}

fn item_dialog(w: &World, spec: &BookmarkDialogSpec, out: &mut Out) -> c_int {
    let (resp, o) = answering(w, || bookmark_item_dialog(w.app, spec));
    if let Some(o) = o {
        out.name = Some(String::from_utf8(o.name).unwrap());
        out.target = o.target.map(|t| String::from_utf8(t).unwrap());
        out.icon = o.icon;
        out.folder = o.folder;
    }
    resp
}

fn take(p: &mut Option<String>) -> Option<String> {
    p.take()
}

fn link_dialog() {
    if no_display() {
        return;
    }
    let fs = folders();
    // A blank location refused (error class), then typed: the name
    // defaults to the file name, the folder chosen
    let answers1 = [
        Answer { location: Some("  "), response: APP_RESPONSE_OK, ..ANSWER },
        Answer {
            location: Some("~/projects/lookin/"),
            folder: Some(2),
            show_after: true,
            response: APP_RESPONSE_OK,
            ..ANSWER
        },
    ];
    let w = setup(&answers1, Some("/tmp"));
    let mut spec = BookmarkDialogSpec {
        title: "Add Bookmark",
        ok_label: "_Add",
        is_folder: false,
        allow_remove: false,
        name: None,
        target: None,
        icon: None,
        folders: &fs,
        folder: 1,
    };
    let mut out = Out { name: None, target: None, icon: Some(c"unset"), folder: 99 };
    let resp = item_dialog(&w, &spec, &mut out);
    assert_eq!(resp, APP_RESPONSE_OK);
    assert_eq!(
        seen(),
        "{[|0|1][|0|1] <Current Directory> <_Cancel> <_Add*>}{[|0|1][  |1|1] <Current Directory> <_Cancel> <_Add*>}\
         =>{[|0|1][~/projects/lookin/|0|1] <Current Directory> <_Cancel> <_Add*>}"
    );
    assert_eq!(take(&mut out.target), Some(under_home("projects/lookin")));
    assert_eq!(take(&mut out.name).as_deref(), Some("lookin"));
    assert!(out.icon.is_none());
    assert_eq!(out.folder, 2);
    teardown(w);

    // "Current Directory" fills base_dir as shown, a name typed is trimmed
    let answers2 =
        [Answer { name: Some("  Mine  "), current_dir: true, show_after: true, response: APP_RESPONSE_OK, ..ANSWER }];
    let base = under_home("w");
    let w = setup(&answers2, Some(&base));
    spec.target = Some(b"https://example.org/x");
    spec.name = Some(b"Example");
    spec.allow_remove = true;
    let resp = item_dialog(&w, &spec, &mut out);
    assert_eq!(resp, APP_RESPONSE_OK);
    assert_eq!(
        seen(),
        "{[Example|0|1][https://example.org/x|0|1] <Current Directory> <_Remove Bookmark> <_Cancel> <_Add*>}\
         =>{[  Mine  |0|1][~/w|0|1] <Current Directory> <_Remove Bookmark> <_Cancel> <_Add*>}"
    );
    assert_eq!(take(&mut out.target), Some(base.clone()));
    assert_eq!(take(&mut out.name).as_deref(), Some("Mine"));
    assert_eq!(out.folder, 1);
    teardown(w);

    // Remove: the outputs untouched
    let w = setup(&[Answer { response: APP_RESPONSE_REJECT, ..ANSWER }], None);
    out.name = Some("unset".to_string());
    let resp = item_dialog(&w, &spec, &mut out);
    assert_eq!(resp, APP_RESPONSE_REJECT);
    assert_eq!(out.name.as_deref(), Some("unset"));
    out.name = None;
    teardown(w);

    // A saved workspace keeps its target, not editable, no button; a URL
    // name defaults to its host
    let answers4 = [Answer { name: Some(""), location: Some("/elsewhere"), response: APP_RESPONSE_OK, ..ANSWER }];
    let w = setup(&answers4, None);
    spec.target = Some(b"lookinfiles-session://00ff");
    spec.allow_remove = false;
    let resp = item_dialog(&w, &spec, &mut out);
    assert_eq!(resp, APP_RESPONSE_OK);
    assert_eq!(seen(), "{[Example|0|1][Saved workspace|0|0] <_Cancel> <_Add*>}");
    assert_eq!(take(&mut out.target).as_deref(), Some("lookinfiles-session://00ff"));
    assert_eq!(take(&mut out.name).as_deref(), Some("00ff")); // its host
    teardown(w);

    let answers5 =
        [Answer { name: Some(" "), location: Some("https://www.gnome.org/x"), response: APP_RESPONSE_OK, ..ANSWER }];
    let w = setup(&answers5, None);
    spec.target = None;
    item_dialog(&w, &spec, &mut out);
    assert_eq!(take(&mut out.name).as_deref(), Some("www.gnome.org"));
    assert_eq!(take(&mut out.target).as_deref(), Some("https://www.gnome.org/x"));
    teardown(w);
}

fn folder_dialog() {
    if no_display() {
        return;
    }
    let fs = folders();
    // A blank name refused, then given; the icon chosen
    let answers1 = [
        Answer { name: Some(" \t"), response: APP_RESPONSE_OK, ..ANSWER },
        Answer { name: Some("Reading"), folder: Some(0), icon: Some(3), response: APP_RESPONSE_OK, ..ANSWER },
    ];
    let w = setup(&answers1, None);
    let spec = BookmarkDialogSpec {
        title: "New Folder",
        ok_label: "_Create",
        is_folder: true,
        allow_remove: false,
        name: None,
        target: None,
        icon: notebook_icon(1),
        folders: &fs,
        folder: 2,
    };
    let mut out = Out { name: None, target: Some("unset".to_string()), icon: None, folder: 99 };
    let resp = item_dialog(&w, &spec, &mut out);
    assert_eq!(resp, APP_RESPONSE_OK);
    assert_eq!(seen(), "{[|0|1] <_Cancel> <_Create*>}{[ \t|1|1] <_Cancel> <_Create*>}");
    assert_eq!(take(&mut out.name).as_deref(), Some("Reading"));
    assert!(out.target.is_none());
    assert!(out.icon == notebook_icon(3));
    assert_eq!(out.folder, 0);
    teardown(w);

    // The icon as it was
    let w = setup(&[Answer { name: Some("x"), response: APP_RESPONSE_OK, ..ANSWER }], None);
    item_dialog(&w, &spec, &mut out);
    assert!(out.icon == notebook_icon(1));
    assert_eq!(out.folder, 2);
    take(&mut out.name);
    teardown(w);
}
