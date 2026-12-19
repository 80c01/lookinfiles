//! path_suggest: the folders of the text typed ('~' too), the keys (Down,
//! Up, Tab, Enter, Escape, Ctrl+Space), the programs (Pythons first,
//! folders with '/'), the extra suggestions without duplicates, and an
//! entry removed with the focus while its folder is read (nothing shown, no
//! crash). Needs a display: skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkEventController, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::widgets::path_suggest::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "path_suggest",
    display: true,
    cases: &[("folders", folders), ("programs", programs), ("removed", removed), ("safe_api", safe_api)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// PathSuggestKind (path_suggest.rs)
use lookin::widgets::path_suggest::{PATH_SUGGEST_FOLDERS, PATH_SUGGEST_PROGRAMS};

thread_local! {
    static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn root() -> String {
    ROOT.with(|r| r.borrow().clone()).unwrap().to_str().unwrap().to_string()
}

fn make_tree() -> PathBuf {
    let root = tmp_dir("test-path-suggest-XXXXXX");
    for d in ["alpha", "alphabet", "beta", "bin", "bin/sub", "bin/sub/inner"] {
        let _ = std::fs::create_dir(root.join(d));
    }
    for (i, f) in ["bin/tool", "bin/python3", "bin/notes.txt"].iter().enumerate() {
        let p = root.join(f);
        let _ = std::fs::write(&p, "#!/bin/sh\n");
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(if i < 2 { 0o755 } else { 0o644 }));
    }
    root
}

fn init() {
    let root = make_tree();
    setenv("HOME", root.to_str().unwrap());
    ROOT.with(|r| *r.borrow_mut() = Some(root));
}

fn fini() {
    if let Some(root) = ROOT.with(|r| r.borrow_mut().take()) {
        let _ = std::fs::remove_dir_all(root);
    }
}

fn controller(w: *mut GtkWidget, t: gffi::GType) -> *mut GtkEventController {
    let mut found = null_mut();
    // SAFETY: the controllers of a live widget (kept by it)
    unsafe {
        let list = g::gtk_widget_observe_controllers(w);
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i) as *mut GtkEventController;
            if gobject::g_type_check_instance_is_a(c.cast(), t) != 0 {
                found = c;
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
    }
    found
}

fn key(entry: *mut GtkWidget, keyval: c_int, mods: c_uint) -> bool {
    let mut handled: gffi::gboolean = 0;
    // SAFETY: the entry's key controller; key-pressed (guint, guint,
    // GdkModifierType) returns a gboolean
    unsafe {
        gobject::g_signal_emit_by_name(
            controller(entry, g::gtk_event_controller_key_get_type()).cast(),
            c"key-pressed".as_ptr(),
            keyval as c_uint,
            0 as c_uint,
            mods,
            &mut handled,
        )
    };
    handled != 0
}

fn idle() {
    if !crate::support::iterate(false) {
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The main loop run 150 ms: the folder read
fn run_loop() {
    let end = Instant::now() + Duration::from_millis(150);
    while Instant::now() < end {
        idle();
    }
}

/// The suggestions shown, space separated, "~" for the tree's folder
fn shown(entry: *mut GtkWidget) -> String {
    let root = root();
    let mut out = String::new();
    // SAFETY: the entry's children; the popover's list and its model
    unsafe {
        let mut c = g::gtk_widget_get_first_child(entry);
        while !c.is_null() {
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_popover_get_type()) != 0 {
                let list = g::gtk_scrolled_window_get_child(g::gtk_popover_get_child(c.cast()).cast());
                let model: *mut gio::GListModel = g::gtk_list_view_get_model(list.cast()).cast();
                for i in 0..gio::g_list_model_get_n_items(model) {
                    let o = gio::g_list_model_get_item(model, i);
                    let t = borrowed(g::gtk_string_object_get_string(o.cast())).unwrap();
                    let sep = if out.is_empty() { "" } else { " " };
                    match t.strip_prefix(root.as_str()) {
                        Some(rest) => out.push_str(&format!("{sep}~{rest}")),
                        None => out.push_str(&format!("{sep}{t}")),
                    }
                    gobject::g_object_unref(o.cast());
                }
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    out
}

fn is_open(entry: *mut GtkWidget) -> bool {
    // SAFETY: NULL or an entry
    unsafe { path_suggest_is_open(entry) != 0 }
}

fn type_text(entry: *mut GtkWidget, text: &str) {
    let t = cstr(text);
    // SAFETY: an entry, a C string
    unsafe {
        g::gtk_editable_set_text(entry.cast(), t.as_ptr());
        g::gtk_editable_set_position(entry.cast(), -1);
    }
    run_loop();
    // folders are listed in the background: later under load
    let end = Instant::now() + Duration::from_secs(10);
    while !is_open(entry) && Instant::now() < end {
        idle();
    }
}

/// What is shown once it is expected, or after 10 s (background listing)
fn shown_when(entry: *mut GtkWidget, expected: &str) -> String {
    let end = Instant::now() + Duration::from_secs(10);
    let mut got = shown(entry);
    while got != expected && Instant::now() < end {
        idle();
        got = shown(entry);
    }
    got
}

fn assert_shown(entry: *mut GtkWidget, expected: &str) {
    assert_eq!(shown_when(entry, expected), expected);
}

fn text(entry: *mut GtkWidget) -> &'static str {
    // SAFETY: a live entry
    unsafe { borrowed(g::gtk_editable_get_text(entry.cast())) }.unwrap()
}

fn field(kind: c_int) -> (*mut GtkWidget, *mut GtkWidget) {
    // SAFETY: GTK initialized
    unsafe {
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        let entry = g::gtk_entry_new();
        g::gtk_box_append(bx.cast(), entry);
        g::gtk_box_append(bx.cast(), g::gtk_button_new_with_label(c"other".as_ptr()));
        path_suggest_attach(entry, kind);
        let win = display::window(bx);
        g::gtk_widget_grab_focus(entry);
        run_loop();
        (entry, win)
    }
}

fn destroy(win: *mut GtkWidget) {
    // SAFETY: a window of field()
    unsafe { g::gtk_window_destroy(win.cast()) };
}

fn folders() {
    if no_display() {
        return;
    }
    let (entry, win) = field(PATH_SUGGEST_FOLDERS);
    assert!(!is_open(entry));
    assert!(!is_open(null_mut()));
    type_text(entry, "~/al");
    assert!(is_open(entry));
    assert_shown(entry, "~/alpha ~/alphabet");
    // Down, Up past the first (back to the text), Tab: the first, then its entries (none)
    assert!(key(entry, gdk::GDK_KEY_Down, 0));
    assert!(key(entry, gdk::GDK_KEY_Up, 0));
    assert!(key(entry, gdk::GDK_KEY_Down, 0));
    assert!(key(entry, gdk::GDK_KEY_Down, 0));
    assert!(key(entry, gdk::GDK_KEY_Return, 0));
    assert_eq!(text(entry), "~/alphabet");
    assert!(!is_open(entry));
    type_text(entry, "~/");
    assert_shown(entry, "~/alpha ~/alphabet ~/beta ~/bin");
    assert!(key(entry, gdk::GDK_KEY_Tab, 0));
    assert_eq!(text(entry), "~/alpha/");
    run_loop();
    assert!(!is_open(entry));
    // Escape hides; Enter with none chosen is the field's own
    type_text(entry, "~/b");
    assert!(is_open(entry));
    assert!(key(entry, gdk::GDK_KEY_Escape, 0));
    assert!(!is_open(entry));
    assert!(!key(entry, gdk::GDK_KEY_Down, 0));
    // Ctrl+Space shows them for the text as it is
    assert!(key(entry, gdk::GDK_KEY_space, gdk::GDK_CONTROL_MASK));
    run_loop();
    assert!(is_open(entry));
    assert_shown(entry, "~/beta ~/bin ~/alphabet"); // names containing it after
    assert!(!key(entry, gdk::GDK_KEY_Return, 0));
    assert!(!is_open(entry));
    // The focus elsewhere: hidden, typing shows nothing
    type_text(entry, "~/a");
    assert!(is_open(entry));
    // SAFETY: the button after the entry
    unsafe { g::gtk_widget_grab_focus(g::gtk_widget_get_next_sibling(entry)) };
    assert!(!is_open(entry));
    type_text(entry, "~/b");
    assert!(!is_open(entry));
    destroy(win);
}

unsafe extern "C" fn extra(text: *const c_char, is_path: c_int, out: *mut gffi::GPtrArray, data: *mut c_void) {
    // SAFETY: a C string, the output array, data the case's String
    unsafe {
        let calls = &mut *(data as *mut String);
        calls.push_str(&format!("[{} {} {}]", borrowed(text).unwrap(), is_path, (*out).len));
        gffi::g_ptr_array_add(out, gffi::g_strdup(c"python3.12".as_ptr()).cast());
        gffi::g_ptr_array_add(out, gffi::g_strdup(c"python3.12".as_ptr()).cast());
    }
}

fn programs() {
    if no_display() {
        return;
    }
    let (entry, win) = field(PATH_SUGGEST_PROGRAMS);
    let text_bin = format!("{}/bin/", root());
    type_text(entry, &text_bin);
    // The Python first, folders with '/', no file that does not run
    assert_shown(entry, "~/bin/python3 ~/bin/sub/ ~/bin/tool");
    // Enter on a folder: no program, its entries listed
    assert!(key(entry, gdk::GDK_KEY_Down, 0));
    assert!(key(entry, gdk::GDK_KEY_Down, 0));
    assert!(key(entry, gdk::GDK_KEY_Return, 0));
    run_loop();
    assert!(text(entry).ends_with("/bin/sub/"));
    assert_shown(entry, "~/bin/sub/inner/");
    assert!(key(entry, gdk::GDK_KEY_Escape, 0));
    let mut calls = Box::new(String::new());
    let data = (&mut *calls as *mut String).cast();
    // SAFETY: NULL or the entry; the String outlives the entry's use of it
    unsafe {
        path_suggest_set_extra(entry, Some(extra), data);
        path_suggest_set_extra(null_mut(), Some(extra), data);
    }
    type_text(entry, "py");
    assert_eq!(*calls, "[ 0 0][py 0 0]"); // set_text() clears first
    assert_shown(entry, "python3.12");
    type_text(entry, &text_bin);
    assert_shown(entry, "~/bin/python3 ~/bin/sub/ ~/bin/tool python3.12");
    destroy(win);
    drop(calls);
}

fn removed() {
    if no_display() {
        return;
    }
    let (entry, win) = field(PATH_SUGGEST_FOLDERS);
    // SAFETY (the calls of the case): the entry (referenced while removed)
    // and its box
    unsafe {
        let button = g::gtk_widget_get_next_sibling(entry);
        type_text(entry, "~/");
        assert!(is_open(entry));
        g::gtk_editable_set_text(entry.cast(), c"~/bin/".as_ptr());
        // Removed with the focus and its suggestions shown while a folder is
        // read: it outlives its removal, its listing then shows nothing (no
        // popover out of a window: the old C crashed)
        gobject::g_object_ref(entry.cast());
        g::gtk_box_remove(g::gtk_widget_get_parent(entry).cast(), entry);
        run_loop();
        assert!(!is_open(entry));
        gobject::g_object_unref(entry.cast());
        g::gtk_widget_grab_focus(button);
        run_loop();
    }
    destroy(win);
}

/// The Rust API: attach(), set_extra() with a closure, is_open()
fn safe_api() {
    use gtk4::prelude::*;
    use lookin::widgets::path_suggest as ps;
    if no_display() {
        return;
    }
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let entry = gtk4::Entry::new();
    bx.append(&entry);
    ps::attach(&entry, PATH_SUGGEST_FOLDERS);
    let calls = std::rc::Rc::new(RefCell::new(Vec::new()));
    let seen = calls.clone();
    ps::set_extra(&entry, Some(std::rc::Rc::new(move |text: &[u8], is_path: bool| {
        seen.borrow_mut().push((String::from_utf8_lossy(text).into_owned(), is_path));
        vec![b"extra-one".to_vec(), b"extra-one".to_vec()]
    })));
    ps::set_extra(&gtk4::Entry::new(), None); // no suggestions there: ignored
    let win = gtk4::Window::new();
    win.set_child(Some(&bx));
    win.present();
    crate::support::wait_for(Duration::from_secs(2), || bx.is_mapped());
    entry.grab_focus();
    run_loop();
    assert!(!ps::is_open(&entry));
    let e = entry.upcast_ref::<gtk4::Widget>().as_ptr();
    type_text(e, "~/al");
    assert!(ps::is_open(&entry));
    assert_shown(e, "~/alpha ~/alphabet extra-one");
    assert!(calls.borrow().iter().any(|(t, p)| t == "~/al" && *p));
    assert!(!ps::is_open(&gtk4::Entry::new()));
    win.destroy();
}
