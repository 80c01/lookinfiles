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

use crate::support::app::{app_new, gstr};
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, iterate, owned, setenv, Suite};
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::app_events_free;
use lookin::core::app_types::AppData;
use lookin::explorer::bookmark_dialog::{bookmark_default_name, bookmark_display_location, bookmark_item_dialog,
                                        bookmark_message, bookmark_normalize_target, BookmarkDialogSpec};
use lookin::notes::notebook_icons::NOTEBOOK_ICONS;
use lookin::widgets::dialog::{app_dialog_dismiss_top, app_dialog_get_type, app_dialog_response,
                              app_dialog_window_overlay_new};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::ptr::{null, null_mut};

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

// AppResponse of widgets/dialog.h
use lookin::widgets::dialog::APP_RESPONSE_REJECT;
const APP_RESPONSE_DELETE_EVENT: c_int = -4;
use lookin::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};

fn init() {
    setenv("LANGUAGE", "C");
}

type W = *mut g::GtkWidget;

/// What the timeout does with the dialog: texts typed into the entries
/// (None: as they are), the "Current Directory" button clicked, the folder
/// and icon chosen (-1: as they are), then the response; a refused OK is
/// answered by the next one
#[derive(Clone, Copy)]
struct Answer {
    name: Option<&'static str>,
    location: Option<&'static str>,
    current_dir: bool,
    folder: c_int,
    icon: c_int,
    show_after: bool, // the dialog described again once typed
    response: c_int,
}

const ANSWER: Answer =
    Answer { name: None, location: None, current_dir: false, folder: -1, icon: -1, show_after: false, response: 0 };

thread_local! {
    static WIN: Cell<W> = const { Cell::new(null_mut()) };
    static ANSWERS: RefCell<Vec<Answer>> = const { RefCell::new(Vec::new()) };
    static NEXT: Cell<usize> = const { Cell::new(0) };
    static SEEN: RefCell<String> = const { RefCell::new(String::new()) };
}

fn is_a(w: W, t: glib::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn find_dialog(w: W) -> W {
    let mut found = if is_a(w, app_dialog_get_type()) { w } else { null_mut() };
    // SAFETY: a live widget tree
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let inner = find_dialog(c);
            if !inner.is_null() {
                found = inner;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    found
}

fn collect(w: W, t: glib::GType, out: &mut Vec<W>) {
    if is_a(w, t) {
        out.push(w);
    }
    // SAFETY: a live widget tree
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            collect(c, t, out);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

fn collected(w: W, t: unsafe extern "C" fn() -> glib::GType) -> Vec<W> {
    let mut out = Vec::new();
    // SAFETY: a GType getter
    collect(w, unsafe { t() }, &mut out);
    out
}

fn home() -> String {
    // SAFETY: a plain GLib call
    unsafe { borrowed(glib::g_get_home_dir()) }.unwrap().to_string()
}

/// The dialog's entries: "[text|error|editable]" each, the labels of its
/// buttons ('*' the default one)
fn describe(dialog: W) {
    let mut s = String::new();
    // SAFETY: the dialog's widgets
    unsafe {
        for e in collected(dialog, g::gtk_entry_get_type) {
            let t = borrowed(g::gtk_editable_get_text(e.cast())).unwrap();
            s += &format!(
                "[{}|{}|{}]",
                if t.starts_with(&home()) { "<home>" } else { t },
                g::gtk_widget_has_css_class(e, c"error".as_ptr()),
                g::gtk_editable_get_editable(e.cast())
            );
        }
        for b in collected(dialog, g::gtk_button_get_type) {
            let label = borrowed(g::gtk_button_get_label(b.cast()));
            if let Some(label) = label {
                if !is_a(b, g::gtk_toggle_button_get_type()) {
                    let star = if g::gtk_widget_has_css_class(b, c"default".as_ptr()) != 0 { "*" } else { "" };
                    s += &format!(" <{label}{star}>");
                }
            }
        }
    }
    SEEN.with_borrow_mut(|seen| seen.push_str(&s));
}

fn seen_push(s: &str) {
    SEEN.with_borrow_mut(|seen| seen.push_str(s));
}

fn seen() -> String {
    SEEN.with_borrow(String::clone)
}

unsafe extern "C" fn drive(_data: *mut c_void) -> glib::gboolean {
    let win = WIN.get();
    // SAFETY: the test window
    let dialog = find_dialog(unsafe { g::gtk_window_get_child(win.cast()) });
    let n = ANSWERS.with_borrow(Vec::len);
    if dialog.is_null() || NEXT.get() >= n {
        return glib::GTRUE;
    }
    let a = ANSWERS.with_borrow(|v| v[NEXT.get()]);
    NEXT.set(NEXT.get() + 1);
    seen_push("{");
    describe(dialog);
    seen_push("}");
    // SAFETY: the dialog's widgets
    unsafe {
        let entries = collected(dialog, g::gtk_entry_get_type);
        if let Some(name) = a.name {
            let t = cstr(name);
            g::gtk_editable_set_text(entries[0].cast(), t.as_ptr());
        }
        if let Some(location) = a.location {
            let t = cstr(location);
            g::gtk_editable_set_text(entries[1].cast(), t.as_ptr());
        }
        if a.current_dir {
            for b in collected(dialog, g::gtk_button_get_type) {
                if borrowed(g::gtk_button_get_label(b.cast())) == Some("Current Directory") {
                    gobject::g_signal_emit_by_name(b.cast(), c"clicked".as_ptr());
                }
            }
        }
        if a.folder >= 0 {
            let dd = collected(dialog, g::gtk_drop_down_get_type);
            g::gtk_drop_down_set_selected(dd[0].cast(), a.folder as c_uint);
        }
        if a.icon >= 0 {
            let grids = collected(dialog, g::gtk_grid_get_type);
            let toggles = collected(grids[0], g::gtk_toggle_button_get_type);
            g::gtk_toggle_button_set_active(toggles[a.icon as usize].cast(), 1);
        }
        if a.show_after {
            seen_push("=>{");
            describe(dialog);
            seen_push("}");
        }
        if a.response == APP_RESPONSE_DELETE_EVENT {
            app_dialog_dismiss_top(win.cast());
        } else {
            app_dialog_response(dialog.cast(), a.response);
        }
    }
    glib::GTRUE
}

fn setup(list: &[Answer], base_dir: Option<&str>) -> *mut AppData {
    ANSWERS.set(list.to_vec());
    NEXT.set(0);
    SEEN.with_borrow_mut(String::clear);
    let app = app_new();
    // SAFETY: GTK started; a zeroed AppData
    unsafe {
        let win = g::gtk_window_new();
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(g::gtk_label_new(c"x".as_ptr())));
        g::gtk_window_present(win.cast());
        WIN.set(win);
        (*app).window = win.cast();
        (*app).base_dir = base_dir.map_or(null_mut(), gstr);
    }
    app
}

fn teardown(app: *mut AppData) {
    assert_eq!(NEXT.get(), ANSWERS.with_borrow(Vec::len));
    // SAFETY: the test window and app
    unsafe {
        g::gtk_window_destroy(WIN.get().cast());
        WIN.set(null_mut());
        glib::g_free((*app).base_dir.cast());
        app_events_free(app);
        glib::g_free(app.cast());
    }
    while iterate(false) {}
}

fn under_home(rel: &str) -> String {
    format!("{}/{rel}", home())
}

fn display(target: Option<&str>) -> String {
    let t = target.map(cstr);
    // SAFETY: NULL or a C string; the result handed over
    unsafe { owned(bookmark_display_location(t.as_ref().map_or(null(), |c| c.as_ptr()))) }.unwrap()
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
    let (t, b) = (text.map(cstr), base.map(cstr));
    // SAFETY: NULL or C strings; the result handed over
    unsafe {
        owned(bookmark_normalize_target(t.as_ref().map_or(null(), |c| c.as_ptr()),
                                        b.as_ref().map_or(null(), |c| c.as_ptr())))
    }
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
    // SAFETY: a plain GLib call; the path handed over
    let cwd = unsafe { owned(glib::g_get_current_dir()) }.unwrap();
    assert_eq!(normalize(Some("~x"), Some("rel/dir")), Some(format!("{cwd}/~x")));
    assert_eq!(normalize(Some("/a//b/../c"), None).as_deref(), Some("/a/c"));
}

fn default_of(target: Option<&str>) -> String {
    let t = target.map(cstr);
    // SAFETY: NULL or a C string; the result handed over
    unsafe { owned(bookmark_default_name(t.as_ref().map_or(null(), |c| c.as_ptr()))) }.unwrap()
}

fn default_name() {
    assert_eq!(default_of(None), "");
    assert_eq!(default_of(Some("")), "");
    assert_eq!(default_of(Some("https://user@www.example.org:8080/p?q")), "www.example.org");
    assert_eq!(default_of(Some("mailto://")), "mailto://");
    assert_eq!(default_of(Some("/home/u/projects/")), "projects");
    assert_eq!(default_of(Some("/")), "/");
}

fn add_drive() -> c_uint {
    // SAFETY: a GLib timeout, removed by the case
    unsafe { glib::g_timeout_add(10, Some(drive), null_mut()) }
}

fn remove_source(id: c_uint) {
    // SAFETY: our timeout
    unsafe { glib::g_source_remove(id) };
}

fn msg(app: *mut AppData, ok: &str, cancel: Option<&str>) -> bool {
    let (o, c) = (cstr(ok), cancel.map(cstr));
    // SAFETY: the app; C strings
    unsafe {
        bookmark_message(app, c"Title".as_ptr(), c"Text".as_ptr(), o.as_ptr(),
                         c.as_ref().map_or(null(), |c| c.as_ptr())) != 0
    }
}

fn message() {
    if no_display() {
        return;
    }
    let app = setup(&[Answer { response: APP_RESPONSE_OK, ..ANSWER }], None);
    let id = add_drive();
    assert!(msg(app, "_Remove", Some("_Keep")));
    remove_source(id);
    assert_eq!(seen(), "{ <_Keep*> <_Remove>}");
    teardown(app);

    let app = setup(&[Answer { response: APP_RESPONSE_DELETE_EVENT, ..ANSWER }], None);
    let id = add_drive();
    assert!(!msg(app, "_OK", None));
    remove_source(id);
    assert_eq!(seen(), "{ <_OK*>}");
    teardown(app);

    let app = setup(&[Answer { response: APP_RESPONSE_CANCEL, ..ANSWER }], None);
    let id = add_drive();
    assert!(!msg(app, "_OK", Some("_Cancel")));
    remove_source(id);
    teardown(app);
}

/// The FOLDERS of the C test, NULL-terminated
struct Folders {
    _names: Vec<CString>,
    ptrs: Vec<*const c_char>,
}

fn folders() -> Folders {
    let names: Vec<CString> = ["(top)", "Work", "Play"].iter().map(|s| cstr(s)).collect();
    let mut ptrs: Vec<*const c_char> = names.iter().map(|c| c.as_ptr()).collect();
    ptrs.push(null());
    Folders { _names: names, ptrs }
}

fn notebook_icon(i: usize) -> *const c_char {
    // NOTEBOOK_ICONS is an array of C string pointers (repr(transparent))
    let p = NOTEBOOK_ICONS.as_ptr() as *const *const c_char;
    // SAFETY: i is inside the array
    unsafe { *p.add(i) }
}

struct Out {
    name: *mut c_char,
    target: *mut c_char,
    icon: *const c_char,
    folder: c_uint,
}

fn item_dialog(app: *mut AppData, spec: &BookmarkDialogSpec, out: &mut Out) -> c_int {
    // SAFETY: the app, a spec, writable outputs
    unsafe { bookmark_item_dialog(app, spec, &mut out.name, &mut out.target, &mut out.icon, &mut out.folder) }
}

fn take(p: &mut *mut c_char) -> Option<String> {
    // SAFETY: NULL or a string handed over
    let s = unsafe { owned(*p) };
    *p = null_mut();
    s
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
        Answer { location: Some("~/projects/lookin/"), folder: 2, show_after: true, response: APP_RESPONSE_OK, ..ANSWER },
    ];
    let app = setup(&answers1, Some("/tmp"));
    let mut spec = BookmarkDialogSpec {
        title: c"Add Bookmark".as_ptr(),
        ok_label: c"_Add".as_ptr(),
        is_folder: 0,
        allow_remove: 0,
        name: null(),
        target: null(),
        icon: null(),
        folders: fs.ptrs.as_ptr(),
        folder: 1,
    };
    let mut out = Out { name: null_mut(), target: null_mut(), icon: c"unset".as_ptr(), folder: 99 };
    let id = add_drive();
    let resp = item_dialog(app, &spec, &mut out);
    remove_source(id);
    assert_eq!(resp, APP_RESPONSE_OK);
    assert_eq!(
        seen(),
        "{[|0|1][|0|1] <Current Directory> <_Cancel> <_Add*>}{[|0|1][  |1|1] <Current Directory> <_Cancel> <_Add*>}\
         =>{[|0|1][~/projects/lookin/|0|1] <Current Directory> <_Cancel> <_Add*>}"
    );
    assert_eq!(take(&mut out.target), Some(under_home("projects/lookin")));
    assert_eq!(take(&mut out.name).as_deref(), Some("lookin"));
    assert!(out.icon.is_null());
    assert_eq!(out.folder, 2);
    teardown(app);

    // "Current Directory" fills base_dir as shown, a name typed is trimmed
    let answers2 = [Answer {
        name: Some("  Mine  "),
        current_dir: true,
        show_after: true,
        response: APP_RESPONSE_OK,
        ..ANSWER
    }];
    let base = under_home("w");
    let app = setup(&answers2, Some(&base));
    spec.target = c"https://example.org/x".as_ptr();
    spec.name = c"Example".as_ptr();
    spec.allow_remove = 1;
    let id = add_drive();
    let resp = item_dialog(app, &spec, &mut out);
    remove_source(id);
    assert_eq!(resp, APP_RESPONSE_OK);
    assert_eq!(
        seen(),
        "{[Example|0|1][https://example.org/x|0|1] <Current Directory> <_Remove Bookmark> <_Cancel> <_Add*>}\
         =>{[  Mine  |0|1][~/w|0|1] <Current Directory> <_Remove Bookmark> <_Cancel> <_Add*>}"
    );
    assert_eq!(take(&mut out.target), Some(base.clone()));
    assert_eq!(take(&mut out.name).as_deref(), Some("Mine"));
    assert_eq!(out.folder, 1);
    teardown(app);

    // Remove: the outputs untouched
    let app = setup(&[Answer { response: APP_RESPONSE_REJECT, ..ANSWER }], None);
    let unset = cstr("unset");
    out.name = unset.as_ptr() as *mut c_char;
    let id = add_drive();
    let resp = item_dialog(app, &spec, &mut out);
    remove_source(id);
    assert_eq!(resp, APP_RESPONSE_REJECT);
    // SAFETY: our string, untouched
    assert_eq!(unsafe { borrowed(out.name) }, Some("unset"));
    out.name = null_mut();
    teardown(app);

    // A saved workspace keeps its target, not editable, no button; a URL
    // name defaults to its host
    let answers4 = [Answer { name: Some(""), location: Some("/elsewhere"), response: APP_RESPONSE_OK, ..ANSWER }];
    let app = setup(&answers4, None);
    spec.target = c"lookinfiles-session://00ff".as_ptr();
    spec.allow_remove = 0;
    let id = add_drive();
    let resp = item_dialog(app, &spec, &mut out);
    remove_source(id);
    assert_eq!(resp, APP_RESPONSE_OK);
    assert_eq!(seen(), "{[Example|0|1][Saved workspace|0|0] <_Cancel> <_Add*>}");
    assert_eq!(take(&mut out.target).as_deref(), Some("lookinfiles-session://00ff"));
    assert_eq!(take(&mut out.name).as_deref(), Some("00ff")); // its host
    teardown(app);

    let answers5 = [Answer { name: Some(" "), location: Some("https://www.gnome.org/x"), response: APP_RESPONSE_OK, ..ANSWER }];
    let app = setup(&answers5, None);
    spec.target = null();
    let id = add_drive();
    item_dialog(app, &spec, &mut out);
    remove_source(id);
    assert_eq!(take(&mut out.name).as_deref(), Some("www.gnome.org"));
    assert_eq!(take(&mut out.target).as_deref(), Some("https://www.gnome.org/x"));
    teardown(app);
}

fn folder_dialog() {
    if no_display() {
        return;
    }
    let fs = folders();
    // A blank name refused, then given; the icon chosen
    let answers1 = [
        Answer { name: Some(" \t"), response: APP_RESPONSE_OK, ..ANSWER },
        Answer { name: Some("Reading"), folder: 0, icon: 3, response: APP_RESPONSE_OK, ..ANSWER },
    ];
    let app = setup(&answers1, None);
    let spec = BookmarkDialogSpec {
        title: c"New Folder".as_ptr(),
        ok_label: c"_Create".as_ptr(),
        is_folder: 1,
        allow_remove: 0,
        name: null(),
        target: null(),
        icon: notebook_icon(1),
        folders: fs.ptrs.as_ptr(),
        folder: 2,
    };
    let unset = cstr("unset");
    let mut out = Out { name: null_mut(), target: unset.as_ptr() as *mut c_char, icon: null(), folder: 99 };
    let id = add_drive();
    let resp = item_dialog(app, &spec, &mut out);
    remove_source(id);
    assert_eq!(resp, APP_RESPONSE_OK);
    assert_eq!(seen(), "{[|0|1] <_Cancel> <_Create*>}{[ \t|1|1] <_Cancel> <_Create*>}");
    assert_eq!(take(&mut out.name).as_deref(), Some("Reading"));
    assert!(out.target.is_null());
    assert!(out.icon == notebook_icon(3));
    assert_eq!(out.folder, 0);
    teardown(app);

    // The icon as it was
    let app = setup(&[Answer { name: Some("x"), response: APP_RESPONSE_OK, ..ANSWER }], None);
    let id = add_drive();
    item_dialog(app, &spec, &mut out);
    remove_source(id);
    assert!(out.icon == notebook_icon(1));
    assert_eq!(out.folder, 2);
    take(&mut out.name);
    teardown(app);
}
