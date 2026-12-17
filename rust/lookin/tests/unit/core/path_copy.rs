//! path_copy: whether a path has a git relative form, each form copied to
//! the clipboard with its notice, nothing copied for no app, no path, an
//! empty one or a file outside any repository. Needs a display: skipped
//! without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use lookin::core::app_events::app_notice_get;
use lookin::core::app_types::AppData;
use lookin::core::path_copy::{path_copy, path_copy_has_relative};

pub const SUITE: Suite = Suite { name: "path_copy", display: true, cases: &[("copy", copy)], init: Some(init), ..Suite::BASE };

// PathCopyKind (src/core/path_copy.h)
const PATH_COPY_NAME: i32 = 0;
const PATH_COPY_RELATIVE: i32 = 1;
const PATH_COPY_ABSOLUTE: i32 = 2;

fn init() {
    setenv("LANGUAGE", "C");
}

fn clipboard_text(win: *mut g::GtkWidget) -> Option<String> {
    // SAFETY: a live window; a GValue of our own
    unsafe {
        let p = gtk4::gdk::ffi::gdk_clipboard_get_content(g::gtk_widget_get_clipboard(win));
        if p.is_null() {
            return None;
        }
        let mut v: glib::gobject_ffi::GValue = std::mem::zeroed();
        glib::gobject_ffi::g_value_init(&mut v, glib::gobject_ffi::G_TYPE_STRING);
        let out = if gtk4::gdk::ffi::gdk_content_provider_get_value(p, &mut v, std::ptr::null_mut()) != 0 {
            crate::support::owned(glib::gobject_ffi::g_value_dup_string(&v))
        } else {
            None
        };
        glib::gobject_ffi::g_value_unset(&mut v);
        out
    }
}

fn check(app: *mut AppData, win: *mut g::GtkWidget, text: Option<&str>, serial: u32) {
    assert_eq!(clipboard_text(win).as_deref(), text);
    let mut undo = 1;
    let mut s = 0u32;
    // SAFETY: the case's AppData; the notice is kept by app_events
    let notice = unsafe { borrowed(app_notice_get(app, &mut undo, &mut s)) };
    let want = text.map(|t| format!("Copied “{t}”"));
    assert_eq!(notice, want.as_deref());
    assert!(undo == 0);
    assert_eq!(s, serial);
}

fn has_relative(path: Option<&str>) -> bool {
    let p = path.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { path_copy_has_relative(p.as_ref().map_or(std::ptr::null(), |p| p.as_ptr())) != 0 }
}

fn copy_path(app: *mut AppData, path: Option<&str>, kind: i32) {
    let p = path.map(cstr);
    // SAFETY: NULL or the case's AppData; NULL or a C string
    unsafe { path_copy(app, p.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()), kind) };
}

fn copy() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("path-copy-XXXXXX");
    let git = dir.join("repo").join(".git");
    let sub = dir.join("repo").join("src");
    let file = sub.join("main.c");
    let out = dir.join("out.txt");
    std::fs::create_dir_all(&git).unwrap();
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(&file, "x").unwrap();
    std::fs::write(&out, "x").unwrap();
    let (file, sub, out) = (file.to_str().unwrap(), sub.to_str().unwrap(), out.to_str().unwrap());

    assert!(has_relative(Some(file)));
    assert!(has_relative(Some(sub)));
    assert!(!has_relative(Some(out)));
    assert!(!has_relative(None));
    assert!(!has_relative(Some("rel/main.c")));

    // SAFETY: a zeroed AppData (g_new0) holding the window, kept to the end
    let (app, win) = unsafe {
        let app = glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        let win = g::gtk_window_new();
        (*app).window = win.cast();
        (app, win)
    };
    check(app, win, None, 0);
    copy_path(app, Some(file), PATH_COPY_NAME);
    check(app, win, Some("main.c"), 1);
    copy_path(app, Some(file), PATH_COPY_RELATIVE);
    check(app, win, Some("src/main.c"), 2);
    copy_path(app, Some(file), PATH_COPY_ABSOLUTE);
    check(app, win, Some(file), 3);
    // Nothing: outside a repository, no path, an empty one, no app
    copy_path(app, Some(out), PATH_COPY_RELATIVE);
    copy_path(app, None, PATH_COPY_NAME);
    copy_path(app, Some(""), PATH_COPY_NAME);
    copy_path(std::ptr::null_mut(), Some(file), PATH_COPY_NAME);
    check(app, win, Some(file), 3);
    // The root of the repository: "."
    let repo = dir.join("repo");
    copy_path(app, repo.to_str(), PATH_COPY_RELATIVE);
    check(app, win, Some("."), 4);
    copy_path(app, repo.to_str(), PATH_COPY_NAME);
    check(app, win, Some("repo"), 5);

    // SAFETY: the case's window
    unsafe { g::gtk_window_destroy(win.cast()) };
    std::fs::remove_dir_all(&dir).unwrap();
}
