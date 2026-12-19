//! orgmode (rust/lookin/src/org/orgmode.rs): the heading level, TODO cycling
//! and checkbox toggling written back to the Org file (statistics cookies
//! updated, lines that do not apply, missing files), the GtkSourceView spec
//! installed, rewritten when older and left alone when current, and with a
//! display the Org tags with their values, a document shown with its line
//! maps, and the viewer keys (Tab, Shift+Tab, t, Space; modifiers, a raw
//! preview and another file ignored).

use crate::support::display::no_display;
use crate::support::{cstr, setenv, tmp_dir, Suite};
use glib::ffi::{g_free, g_malloc0};
use glib::gobject_ffi::g_object_unref;
use glib::translate::{from_glib_none, IntoGlib};
use gtk4::prelude::*;
use lookin::gtk_glue::{rust_data, set_rust_data};
use lookin::org::org_render::OrgLineInfo;
use gtk4::ffi::gtk_text_buffer_new;
use gtk4::gdk::ffi::{
    GDK_ALT_MASK, GDK_CONTROL_MASK, GDK_KEY_ISO_Left_Tab, GDK_KEY_Return, GDK_KEY_Tab, GDK_KEY_a, GDK_KEY_space, GDK_KEY_t,
    GDK_SHIFT_MASK,
};
use lookin::core::app_events::app_events_subscribe;

use lookin::core::app_types::AppData;
use lookin::org::org_fold::{org_fold_free, org_fold_state};
use lookin::org::orgmode::{
    ensure_orgmode_tags, orgmode_cycle_todo_at_line, orgmode_handle_click, orgmode_handle_viewer_key, orgmode_heading_level,
    orgmode_install_gtksourceview_spec, orgmode_toggle_checkbox_at_line, render_orgmode_to_buffer, LINE_MAPS_KEY,
};
use lookin::preview::preview_state::{preview_state_set_file, preview_state_set_raw};
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint, CStr};
use std::path::PathBuf;
use std::ptr::null_mut;
use lookin::core::app_events::APP_EVENT_PREVIEW_STALE;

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
use gtk4::pango::ffi::PANGO_WEIGHT_BOLD;
use gtk4::pango::ffi::PANGO_UNDERLINE_SINGLE;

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
    orgmode_heading_level(line.unwrap_or_default().as_bytes())
}

fn heading_level() {
    assert_eq!(level(Some("** Title")), 2);
    assert_eq!(level(Some("* ")), 1);
    assert_eq!(level(Some("*bold*")), 0);
    assert_eq!(level(Some(" * x")), 0);
    assert_eq!(level(None), 0);
}

fn cycle_todo(path: Option<&str>, line: c_int) -> bool {
    orgmode_cycle_todo_at_line(path.map(str::as_bytes), line)
}

fn toggle_checkbox(path: Option<&str>, line: c_int) -> bool {
    orgmode_toggle_checkbox_at_line(path.map(str::as_bytes), line)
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
    let buf = gtk4::TextBuffer::new(None);
    ensure_orgmode_tags(&buf);
    let table = buf.tag_table();
    assert_eq!(table.size(), 42);
    let lookup = |name: &str| table.lookup(name).expect("a tag");
    let h1 = lookup("org_h1");
    assert_eq!(h1.property::<f64>("scale"), 1.35);
    assert_eq!(h1.property::<c_int>("weight"), PANGO_WEIGHT_BOLD);
    assert!(lookup("org_cancelled").property::<bool>("strikethrough"));
    assert_eq!(lookup("org_timestamp").property::<gtk4::pango::Underline>("underline").into_glib(), PANGO_UNDERLINE_SINGLE);
    let src = lookup("org_src_block");
    assert_eq!(src.property::<c_int>("left-margin"), 24);
    assert_eq!(src.property::<c_int>("right-margin"), 24);
    assert_eq!(lookup("org_tag").property::<f64>("scale"), 0.85);
    ensure_orgmode_tags(&buf);
    assert_eq!(table.size(), 42);
}

fn buffer_text(buf: &gtk4::TextBuffer) -> String {
    let (a, b) = buf.bounds();
    buf.text(&a, &b, true).to_string()
}

fn line_maps(buf: &gtk4::TextBuffer) -> Option<std::rc::Rc<Vec<OrgLineInfo>>> {
    rust_data(buf, LINE_MAPS_KEY)
}

fn render_to(buf: &gtk4::TextBuffer, text: &str, path: Option<&str>, name: Option<&str>, folded: Option<&std::collections::HashSet<c_int>>, global: c_int) {
    render_orgmode_to_buffer(buf, None, text.as_bytes(), path.map(str::as_bytes), false,
                             name.map(str::as_bytes), 0, folded, global);
}

fn render() {
    if no_display() {
        return;
    }
    let buf = gtk4::TextBuffer::new(None);
    render_to(&buf, "* TODO a\n- [ ] x", None, None, None, 0);
    assert_eq!(buffer_text(&buf), "▼  TODO  a\n  ☐ x\n");
    let maps = line_maps(&buf).expect("line maps");
    assert_eq!(maps.len(), 2);
    assert_eq!(maps[0].todo_state.as_deref(), Some("TODO"));
    assert!(maps[1].is_checkbox);
}

/// The buffer of the app
fn app_buffer(app: *mut AppData) -> gtk4::TextBuffer {
    // SAFETY: an AppData of ours, with a live buffer
    unsafe { from_glib_none((*app).buffer.cast::<gtk4::ffi::GtkTextBuffer>()) }
}

fn cursor_at(app: *mut AppData, line: c_int) {
    let buf = app_buffer(app);
    let it = buf.iter_at_line(line).expect("a line");
    buf.place_cursor(&it);
}

fn fold_state(app: *mut AppData) -> (Option<std::collections::HashSet<c_int>>, c_int) {
    // SAFETY: an AppData of ours
    unsafe { org_fold_state(app) }
}

fn show(app: *mut AppData, path: &PathBuf) {
    let text = read_file(path);
    let (folded, global) = fold_state(app);
    render_to(&app_buffer(app), &text, path.to_str(), Some("doc.org"), folded.as_ref(), global);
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
    let mut global;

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
    let folded;
    (folded, global) = fold_state(app);
    assert!(folded.expect("a fold state").contains(&0));
    assert_eq!(global, 0);
    assert!(key(app, GDK_KEY_Tab, GDK_SHIFT_MASK));
    global = fold_state(app).1;
    assert_eq!(global, 1);
    assert!(key(app, GDK_KEY_ISO_Left_Tab, 0));
    global = fold_state(app).1;
    assert_eq!(global, 2);
    app_buffer(app).set_text("plain");
    set_rust_data(&app_buffer(app), LINE_MAPS_KEY, std::rc::Rc::new(Vec::<OrgLineInfo>::new())); // no line known
    assert!(key(app, GDK_KEY_Tab, 0));
    global = fold_state(app).1;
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
