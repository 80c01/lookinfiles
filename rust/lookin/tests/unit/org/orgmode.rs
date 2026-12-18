//! orgmode (rust/lookin/src/org/orgmode.rs): the heading level, TODO cycling
//! and checkbox toggling written back to the Org file (statistics cookies
//! updated, lines that do not apply, missing files), the GtkSourceView spec
//! installed, rewritten when older and left alone when current, and with a
//! display the Org tags with their values, a document shown with its line
//! maps, and the viewer keys (Tab, Shift+Tab, t, Space; modifiers, a raw
//! preview and another file ignored).

use crate::support::display::no_display;
use crate::support::{cstr, setenv, tmp_dir, Suite};
use glib::ffi::{g_free, g_hash_table_contains, g_malloc0, GHashTable, GPtrArray};
use glib::gobject_ffi::{g_object_get, g_object_get_data, g_object_set_data, g_object_unref, GObject};
use gtk4::ffi::{
    gtk_text_buffer_get_bounds, gtk_text_buffer_get_iter_at_line, gtk_text_buffer_get_tag_table, gtk_text_buffer_get_text,
    gtk_text_buffer_new, gtk_text_buffer_place_cursor, gtk_text_buffer_set_text, gtk_text_tag_table_get_size,
    gtk_text_tag_table_lookup, GtkTextBuffer, GtkTextIter,
};
use gtk4::gdk::ffi::{
    GDK_ALT_MASK, GDK_CONTROL_MASK, GDK_KEY_ISO_Left_Tab, GDK_KEY_Return, GDK_KEY_Tab, GDK_KEY_a, GDK_KEY_space, GDK_KEY_t,
    GDK_SHIFT_MASK,
};
use lookin::core::app_events::app_events_subscribe;

/// AppEventType (src/core/app_events.h)
const APP_EVENT_PREVIEW_STALE: std::ffi::c_int = 6;
use lookin::core::app_types::AppData;
use lookin::org::org_fold::{org_fold_free, org_fold_state};
use lookin::org::orgmode::{
    ensure_orgmode_tags, orgmode_cycle_todo_at_line, orgmode_handle_click, orgmode_handle_viewer_key, orgmode_heading_level,
    orgmode_install_gtksourceview_spec, orgmode_toggle_checkbox_at_line, render_orgmode_to_buffer,
};
use lookin::preview::preview_state::{preview_state_set_file, preview_state_set_raw};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, CStr};
use std::path::PathBuf;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "orgmode",
    display: true,
    cases: &[
        ("heading_level", heading_level),
        ("file_edits", file_edits),
        ("spec", spec),
        ("tags", tags),
        ("render", render),
        ("keys", keys),
    ],
    init: Some(init),
    fini: Some(fini),
};

// PangoWeight / PangoUnderline values (pango.h)
const PANGO_WEIGHT_BOLD: c_int = 700;
const PANGO_UNDERLINE_SINGLE: c_int = 1;

thread_local! {
    static TMP_DIR: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static STALE: Cell<c_int> = const { Cell::new(0) };
}

fn init() {
    let tmp = tmp_dir("test_orgmode_XXXXXX");
    setenv("XDG_DATA_HOME", tmp.join("data").to_str().unwrap());
    TMP_DIR.with(|t| *t.borrow_mut() = tmp);
}

fn fini() {
    let _ = std::fs::remove_dir_all(TMP_DIR.with(|t| t.borrow().clone()));
}

unsafe extern "C" fn on_stale(_app: *mut AppData) {
    STALE.set(STALE.get() + 1);
}

fn write_org(text: &str) -> PathBuf {
    let path = TMP_DIR.with(|t| t.borrow().join("doc.org"));
    std::fs::write(&path, text).unwrap();
    path
}

fn read_file(path: &PathBuf) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn level(line: Option<&str>) -> c_int {
    let l = line.map(cstr);
    // SAFETY: a C string or NULL
    unsafe { orgmode_heading_level(l.as_ref().map_or(null(), |c| c.as_ptr())) }
}

fn heading_level() {
    assert_eq!(level(Some("** Title")), 2);
    assert_eq!(level(Some("* ")), 1);
    assert_eq!(level(Some("*bold*")), 0);
    assert_eq!(level(Some(" * x")), 0);
    assert_eq!(level(None), 0);
}

fn cycle_todo(path: Option<&str>, line: c_int) -> bool {
    let p = path.map(cstr);
    // SAFETY: a C string or NULL
    unsafe { orgmode_cycle_todo_at_line(p.as_ref().map_or(null(), |c| c.as_ptr()), line) != 0 }
}

fn toggle_checkbox(path: Option<&str>, line: c_int) -> bool {
    let p = path.map(cstr);
    // SAFETY: a C string or NULL
    unsafe { orgmode_toggle_checkbox_at_line(p.as_ref().map_or(null(), |c| c.as_ptr()), line) != 0 }
}

fn file_edits() {
    let path = write_org("* TODO a\n* b [0/2]\n- [ ] x\n- [ ] y\n");
    let p = path.to_str();
    assert!(cycle_todo(p, 0));
    let mut text = read_file(&path);
    assert!(text.starts_with("* DONE a\n"));
    // not a heading, out of range: nothing written
    assert!(!cycle_todo(p, 2));
    assert!(!cycle_todo(p, -1));
    assert!(!cycle_todo(p, 99));
    assert!(toggle_checkbox(p, 2));
    text = read_file(&path);
    assert!(text.contains("* b [1/2]\n- [X] x\n- [ ] y\n"));
    assert!(!toggle_checkbox(p, 1));
    assert!(!toggle_checkbox(None, 2));
    assert!(!cycle_todo(Some("/nonexistent/doc.org"), 0));
    std::fs::remove_file(&path).unwrap();
}

fn spec() {
    // SAFETY: a GLib string, kept by GLib
    let data = unsafe { CStr::from_ptr(glib::ffi::g_get_user_data_dir()) }.to_str().unwrap().to_string();
    let spec = PathBuf::from(data).join("gtksourceview-5").join("language-specs").join("org.lang");
    orgmode_install_gtksourceview_spec();
    let mut text = read_file(&spec);
    assert!(text.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<language id=\"org\""));
    assert!(text.ends_with("</language>\n"));
    let len = text.len();
    std::fs::write(&spec, "<old/>").unwrap();
    orgmode_install_gtksourceview_spec();
    text = read_file(&spec);
    assert_eq!(text.len(), len);
    // the current spec is not written again
    let c = cstr(spec.to_str().unwrap());
    let old = libc::utimbuf { actime: 1000000, modtime: 1000000 };
    // SAFETY: a C string; a utimbuf of ours
    assert_eq!(unsafe { libc::utime(c.as_ptr(), &old) }, 0);
    orgmode_install_gtksourceview_spec();
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: a C string; a stat buffer of ours
    assert_eq!(unsafe { libc::stat(c.as_ptr(), &mut st) }, 0);
    assert_eq!(st.st_mtime, 1000000);
    std::fs::remove_file(&spec).unwrap();
}

fn tags() {
    if no_display() {
        return;
    }
    // SAFETY: a buffer of ours, freed at the end; properties read into
    // values of their types (gdouble, gint/enum, gboolean)
    unsafe {
        let buf = gtk_text_buffer_new(null_mut());
        ensure_orgmode_tags(buf.cast());
        let table = gtk_text_buffer_get_tag_table(buf);
        assert_eq!(gtk_text_tag_table_get_size(table), 42);
        let mut scale: f64 = 0.0;
        let (mut weight, mut left, mut right, mut underline): (c_int, c_int, c_int, c_int) = (0, 0, 0, 0);
        let mut strike: c_int = 0;
        let lookup = |name: &CStr| -> *mut GObject { gtk_text_tag_table_lookup(table, name.as_ptr()).cast() };
        g_object_get(lookup(c"org_h1"), c"scale".as_ptr(), &mut scale as *mut f64, c"weight".as_ptr(), &mut weight as *mut c_int, null::<c_char>());
        assert_eq!(scale, 1.35);
        assert_eq!(weight, PANGO_WEIGHT_BOLD);
        g_object_get(lookup(c"org_cancelled"), c"strikethrough".as_ptr(), &mut strike as *mut c_int, null::<c_char>());
        assert!(strike != 0);
        g_object_get(lookup(c"org_timestamp"), c"underline".as_ptr(), &mut underline as *mut c_int, null::<c_char>());
        assert_eq!(underline, PANGO_UNDERLINE_SINGLE);
        g_object_get(
            lookup(c"org_src_block"),
            c"left-margin".as_ptr(),
            &mut left as *mut c_int,
            c"right-margin".as_ptr(),
            &mut right as *mut c_int,
            null::<c_char>(),
        );
        assert_eq!(left, 24);
        assert_eq!(right, 24);
        g_object_get(lookup(c"org_tag"), c"scale".as_ptr(), &mut scale as *mut f64, null::<c_char>());
        assert_eq!(scale, 0.85);
        ensure_orgmode_tags(buf.cast());
        assert_eq!(gtk_text_tag_table_get_size(table), 42);
        g_object_unref(buf.cast());
    }
}

fn buffer_text(buf: *mut GtkTextBuffer) -> String {
    // SAFETY: a live buffer; iterators of ours; the text handed over
    unsafe {
        let mut a: GtkTextIter = std::mem::zeroed();
        let mut b: GtkTextIter = std::mem::zeroed();
        gtk_text_buffer_get_bounds(buf, &mut a, &mut b);
        crate::support::owned(gtk_text_buffer_get_text(buf, &a, &b, 1)).unwrap()
    }
}

fn line_maps(buf: *mut GtkTextBuffer) -> *mut GPtrArray {
    // SAFETY: a live buffer; the data is NULL or the GPtrArray of the maps
    unsafe { g_object_get_data(buf.cast(), c"org_line_maps".as_ptr()).cast() }
}

fn render_to(buf: *mut GtkTextBuffer, text: Option<&str>, path: Option<&str>, name: Option<&str>, folded: *mut GHashTable, global: c_int) {
    let (t, p, n) = (text.map(cstr), path.map(cstr), name.map(cstr));
    let ptr = |c: &Option<std::ffi::CString>| c.as_ref().map_or(null(), |c| c.as_ptr());
    // SAFETY: NULL or a live buffer; C strings or NULL; NULL or a live table
    unsafe { render_orgmode_to_buffer(buf.cast(), null_mut(), ptr(&t), ptr(&p), 0, ptr(&n), 0, folded.cast(), global) };
}

fn render() {
    if no_display() {
        return;
    }
    // SAFETY: a buffer of ours, freed at the end
    let buf = unsafe { gtk_text_buffer_new(null_mut()) };
    render_to(buf, Some("* TODO a\n- [ ] x"), None, None, null_mut(), 0);
    assert_eq!(buffer_text(buf), "▼  TODO  a\n  ☐ x\n");
    let maps = line_maps(buf);
    assert!(!maps.is_null());
    // SAFETY: the live maps of the buffer
    assert_eq!(unsafe { (*maps).len }, 2);
    render_to(buf, None, None, None, null_mut(), 0);
    assert_eq!(buffer_text(buf), "▼  TODO  a\n  ☐ x\n");
    render_to(null_mut(), Some("* a"), None, None, null_mut(), 0);
    // SAFETY: the buffer of ours, freed once
    unsafe { g_object_unref(buf.cast()) };
}

fn cursor_at(app: *mut AppData, line: c_int) {
    // SAFETY: the live buffer of the app; an iterator of ours
    unsafe {
        let mut it: GtkTextIter = std::mem::zeroed();
        gtk_text_buffer_get_iter_at_line((*app).buffer.cast(), &mut it, line);
        gtk_text_buffer_place_cursor((*app).buffer.cast(), &it);
    }
}

fn fold_state(app: *mut AppData, global: &mut c_int) -> *mut GHashTable {
    // SAFETY: an AppData of ours; an int of ours
    unsafe { org_fold_state(app, global).cast() }
}

fn show(app: *mut AppData, path: &PathBuf) {
    let text = read_file(path);
    let mut global = 0;
    let folded = fold_state(app, &mut global);
    // SAFETY: the app's buffer
    let buf = unsafe { (*app).buffer.cast() };
    render_to(buf, Some(&text), path.to_str(), Some("doc.org"), folded, global);
}

fn key(app: *mut AppData, keyval: c_int, state: c_uint) -> bool {
    // SAFETY: NULL or an AppData of ours
    unsafe { orgmode_handle_viewer_key(app, keyval as c_uint, state) != 0 }
}

fn keys() {
    if no_display() {
        return;
    }
    let path = write_org("* TODO a\n- [ ] x\n* b");
    let pc = cstr(path.to_str().unwrap());
    // SAFETY: a zeroed AppData as g_new0() gives, with a buffer, freed at
    // the end; C strings
    let app = unsafe {
        let app = g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, Some(on_stale));
        (*app).buffer = gtk_text_buffer_new(null_mut()).cast();
        preview_state_set_file(app, pc.as_ptr(), c"doc.org".as_ptr());
        app
    };
    show(app, &path);
    STALE.set(0);
    let mut global = -1;

    // Space on the checkbox line toggles it in the file
    cursor_at(app, 1);
    assert!(!key(app, GDK_KEY_space, GDK_CONTROL_MASK));
    assert!(key(app, GDK_KEY_space, 0));
    assert_eq!(STALE.get(), 1);
    let mut text = read_file(&path);
    assert_eq!(text, "* TODO a\n- [X] x\n* b");
    // Space elsewhere, t off a heading: not handled
    cursor_at(app, 0);
    assert!(!key(app, GDK_KEY_Return, 0));
    cursor_at(app, 1);
    assert!(!key(app, GDK_KEY_t, 0));
    // t on the heading cycles its keyword
    cursor_at(app, 0);
    assert!(!key(app, GDK_KEY_t, GDK_ALT_MASK));
    assert!(key(app, GDK_KEY_t, 0));
    text = read_file(&path);
    assert!(text.starts_with("* DONE a\n"));
    // Tab on a heading folds it; off a heading cycles the global state
    show(app, &path);
    cursor_at(app, 0);
    assert!(key(app, GDK_KEY_Tab, 0));
    let folded = fold_state(app, &mut global);
    assert!(!folded.is_null());
    // SAFETY: the live table of the app; GINT_TO_POINTER(0)
    assert!(unsafe { g_hash_table_contains(folded, null()) } != 0);
    assert_eq!(global, 0);
    assert!(key(app, GDK_KEY_Tab, GDK_SHIFT_MASK));
    fold_state(app, &mut global);
    assert_eq!(global, 1);
    assert!(key(app, GDK_KEY_ISO_Left_Tab, 0));
    fold_state(app, &mut global);
    assert_eq!(global, 2);
    // SAFETY: the app's buffer; NULL data
    unsafe {
        gtk_text_buffer_set_text((*app).buffer.cast(), c"plain".as_ptr(), -1);
        g_object_set_data((*app).buffer.cast(), c"org_line_maps".as_ptr(), null_mut()); // no line known
    }
    assert!(key(app, GDK_KEY_Tab, 0));
    fold_state(app, &mut global);
    assert_eq!(global, 0);
    assert!(!key(app, GDK_KEY_a, 0));

    // A raw preview, another file, no app: not handled
    // SAFETY: the AppData of ours; C strings
    unsafe {
        preview_state_set_raw(app, 1);
        assert!(!key(app, GDK_KEY_Tab, 0));
        preview_state_set_raw(app, 0);
        preview_state_set_file(app, pc.as_ptr(), c"doc.md".as_ptr());
    }
    assert!(!key(app, GDK_KEY_Tab, 0));
    assert!(!key(null_mut(), GDK_KEY_Tab, 0));
    // SAFETY: NULL or the AppData of ours
    unsafe {
        assert!(orgmode_handle_click(null_mut(), 0.0, 0.0) == 0);
        assert!(orgmode_handle_click(app, 0.0, 0.0) == 0); // no text view
        org_fold_free(app);
        g_object_unref((*app).buffer.cast());
        g_free(app.cast());
    }
    std::fs::remove_file(&path).unwrap();
}
