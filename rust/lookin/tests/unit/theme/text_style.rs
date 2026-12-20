//! Unit tests of text_style (rust/lookin/src/theme/text_style.rs):
//! monospace, padding, the viewer background, code names, the languages of
//! the viewer and of editor buffers, the Dark+ scheme written from the
//! palette and refreshed on a dark or light base. Needs a display: skipped
//! without one. XDG_CACHE_HOME and XDG_DATA_HOME are a folder of the test,
//! with an Org-mode language of its own (the program writes the real one,
//! orgmode_install_gtksourceview_spec(), not part of this test).

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use lookin::theme::text_style::*;
use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::null;

#[cfg(have_gsv)]
const CASES: &[(&str, fn())] =
    &[("view", view), ("code_file", code_file), ("languages", languages), ("scheme", scheme), ("safe_api", safe_api)];
#[cfg(not(have_gsv))]
const CASES: &[(&str, fn())] = &[("view", view), ("code_file", code_file)];

pub const SUITE: Suite = Suite { name: "text_style", display: true, cases: CASES, init: Some(init), fini: Some(fini), ..Suite::BASE };

// PREVIEW_TEXT_PADDING_X / _Y and TEXT_SCROLLBAR_CLEARANCE (core/app_types.rs)
use lookin::core::app_types::{PREVIEW_TEXT_PADDING_X, PREVIEW_TEXT_PADDING_Y, TEXT_SCROLLBAR_CLEARANCE};
#[cfg(have_gsv)]
use std::ffi::c_int;

thread_local! {
    static CACHE: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

fn cache() -> PathBuf {
    CACHE.with_borrow(PathBuf::clone)
}

fn init() {
    let cache = tmp_dir("test-text-style-XXXXXX");
    setenv("XDG_CACHE_HOME", cache.to_str().unwrap());
    setenv("XDG_DATA_HOME", cache.to_str().unwrap());
    let specs = cache.join("gtksourceview-5").join("language-specs");
    std::fs::create_dir_all(&specs).unwrap();
    std::fs::write(
        specs.join("org.lang"),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <language id=\"org\" name=\"Org\" version=\"2.0\" _section=\"Markup\">\n\
         \x20 <metadata><property name=\"globs\">*.org</property></metadata>\n\
         \x20 <definitions>\n\
         \x20   <context id=\"org\"><include>\n\
         \x20     <context id=\"title\"><match>^#\\+TITLE:</match></context>\n\
         \x20   </include></context>\n\
         \x20 </definitions>\n\
         </language>\n",
    )
    .unwrap();
    CACHE.with_borrow_mut(|c| *c = cache);
}

fn fini() {
    let _ = std::fs::remove_dir_all(cache());
}

fn unref<T>(p: *mut T) {
    // SAFETY: a reference the case holds
    unsafe { gobject::g_object_unref(p.cast()) };
}

fn view() {
    if no_display() {
        return;
    }
    // SAFETY: GTK is started; the view is held by the case
    unsafe {
        let v = g::gtk_text_view_new();
        gobject::g_object_ref_sink(v.cast());
        let tv = v.cast::<g::GtkTextView>();
        set_view_monospace(v, 1);
        assert!(g::gtk_widget_has_css_class(v, c"code-font".as_ptr()) != 0);
        assert!(g::gtk_text_view_get_monospace(tv) != 0);
        set_view_monospace(v, 0);
        assert_eq!(g::gtk_widget_has_css_class(v, c"code-font".as_ptr()), 0);
        assert_eq!(g::gtk_text_view_get_monospace(tv), 0);
        set_view_monospace(std::ptr::null_mut(), 1);
        set_view_text_padding(v);
        assert_eq!(g::gtk_text_view_get_left_margin(tv), PREVIEW_TEXT_PADDING_X);
        assert_eq!(g::gtk_text_view_get_right_margin(tv), PREVIEW_TEXT_PADDING_X + TEXT_SCROLLBAR_CLEARANCE);
        assert_eq!(g::gtk_text_view_get_top_margin(tv), PREVIEW_TEXT_PADDING_Y);
        assert_eq!(g::gtk_text_view_get_bottom_margin(tv), PREVIEW_TEXT_PADDING_Y + TEXT_SCROLLBAR_CLEARANCE);
        let w: gtk4::glib::translate::Borrowed<gtk4::Widget> = gtk4::glib::translate::from_glib_borrow(v);
        viewer_background(&*w);
        assert_eq!(borrowed(g::gtk_widget_get_name(v)), Some("viewer"));
        unref(v);
    }
}

fn code(name: Option<&str>) -> bool {
    let n = name.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { is_code_file(n.as_ref().map_or(null(), |n| n.as_ptr())) != 0 }
}

fn code_file() {
    if no_display() {
        return;
    }
    assert!(code(Some("main.C")));
    assert!(code(Some("dir/x.Svelte")));
    assert!(code(Some("MAKEFILE")));
    assert!(code(Some("cmakelists.txt")));
    assert!(code(Some("run.log")));
    assert!(!code(None));
    assert!(!code(Some("photo.jpeg")));
}

#[cfg(have_gsv)]
mod gsv {
    use std::ffi::{c_char, c_int, c_void};
    extern "C" {
        pub fn gtk_source_buffer_new(table: *mut c_void) -> *mut gtk4::ffi::GtkTextBuffer;
        pub fn gtk_source_buffer_get_language(buffer: *mut c_void) -> *mut c_void;
        pub fn gtk_source_buffer_get_highlight_syntax(buffer: *mut c_void) -> c_int;
        pub fn gtk_source_buffer_get_style_scheme(buffer: *mut gtk4::ffi::GtkTextBuffer) -> *mut c_void;
        pub fn gtk_source_language_get_id(language: *mut c_void) -> *const c_char;
        pub fn gtk_source_style_scheme_get_id(scheme: *mut c_void) -> *const c_char;
        pub fn gtk_source_style_scheme_get_style(scheme: *mut c_void, style_id: *const c_char) -> *mut c_void;
    }
}

#[cfg(have_gsv)]
fn lang_of(b: *mut g::GtkTextBuffer) -> Option<&'static str> {
    // SAFETY: b is a GtkSourceBuffer; language ids are static
    unsafe {
        let l = gsv::gtk_source_buffer_get_language(b.cast());
        if l.is_null() {
            None
        } else {
            borrowed(gsv::gtk_source_language_get_id(l))
        }
    }
}

#[cfg(have_gsv)]
fn highlight(b: *mut g::GtkTextBuffer) -> bool {
    // SAFETY: b is a GtkSourceBuffer
    unsafe { gsv::gtk_source_buffer_get_highlight_syntax(b.cast()) != 0 }
}

#[cfg(have_gsv)]
fn buffer_lang(b: *mut g::GtkTextBuffer, name: Option<&str>, org: bool) {
    let n = name.map(cstr);
    // SAFETY: NULL or a buffer, NULL or a C string
    unsafe { apply_buffer_language(b, n.as_ref().map_or(null(), |n| n.as_ptr()), org as c_int) };
}

#[cfg(have_gsv)]
fn viewer_lang(app: *mut lookin::core::app_types::AppData, name: Option<&str>, ctype: Option<&str>) -> bool {
    let (n, t) = (name.map(cstr), ctype.map(cstr));
    // SAFETY: the case's app, NULL or C strings
    unsafe { apply_viewer_language(app, n.as_ref().map_or(null(), |n| n.as_ptr()), t.as_ref().map_or(null(), |t| t.as_ptr())) != 0 }
}

#[cfg(have_gsv)]
fn languages() {
    if no_display() {
        return;
    }
    // SAFETY: GTK is started
    let b = unsafe { gsv::gtk_source_buffer_new(std::ptr::null_mut()) };
    buffer_lang(b, Some("a.c"), false);
    assert_eq!(lang_of(b), Some("c"));
    assert!(highlight(b));
    // An .org file without org: plain text
    buffer_lang(b, Some("notes.org"), false);
    assert!(lang_of(b).is_none());
    assert!(!highlight(b));
    buffer_lang(b, Some("a.c"), true);
    assert_eq!(lang_of(b), Some("org"));
    buffer_lang(b, None, false);
    assert!(lang_of(b).is_none());
    // SAFETY: GTK is started
    let plain = unsafe { g::gtk_text_buffer_new(std::ptr::null_mut()) };
    buffer_lang(plain, Some("a.c"), false);
    buffer_lang(std::ptr::null_mut(), Some("a.c"), false);

    // SAFETY: a zeroed AppData is what g_malloc0() gave
    let app: *mut lookin::core::app_types::AppData = Box::into_raw(Box::new(unsafe { std::mem::zeroed() }));
    // SAFETY: the case's app
    unsafe { (*app).buffer = b };
    assert!(viewer_lang(app, Some("tool.sh"), None));
    assert_eq!(lang_of(b), Some("sh"));
    // The content type given wins (a script without extension)
    assert!(viewer_lang(app, Some("tool"), Some("text/x-python")));
    assert!(lang_of(b).is_some());
    assert_ne!(lang_of(b), Some("sh"));
    assert!(!viewer_lang(app, None, None));
    assert!(lang_of(b).is_none());
    assert!(!highlight(b));
    // A plain buffer: the language is still reported
    // SAFETY: the case's app
    unsafe { (*app).buffer = plain };
    assert!(viewer_lang(app, Some("a.c"), None));
    // SAFETY: from Box::into_raw above
    drop(unsafe { Box::from_raw(app) });
    unref(plain);
    unref(b);
}

#[cfg(have_gsv)]
fn scheme_file() -> String {
    std::fs::read_to_string(cache().join("lookinfiles").join("scheme").join("vscode-dark.xml")).unwrap_or_default()
}

#[cfg(have_gsv)]
fn text_background(b: *mut g::GtkTextBuffer) -> Option<String> {
    use gtk4::glib::translate::FromGlibPtrNone;
    use gtk4::prelude::*;
    // SAFETY: b is a GtkSourceBuffer; the scheme and style are kept by it
    unsafe {
        let s = gsv::gtk_source_buffer_get_style_scheme(b);
        assert!(!s.is_null());
        assert_eq!(borrowed(gsv::gtk_source_style_scheme_get_id(s)), Some("vscode-dark"));
        let style = gsv::gtk_source_style_scheme_get_style(s, c"text".as_ptr());
        let obj = gtk4::glib::Object::from_glib_none(style as *mut gobject::GObject);
        obj.property::<Option<String>>("background")
    }
}

#[cfg(have_gsv)]
fn scheme() {
    use lookin::theme::palette::{palette_color, palette_reset, palette_set, ROLES};
    if no_display() {
        return;
    }
    let pal = |name: &str| ROLES.iter().position(|r| r.0.to_str() == Ok(name)).expect("a role") as c_int;
    palette_reset();
    // SAFETY: GTK is started; the buffer and view are held by the case
    let (b, v) = unsafe {
        let v = g::gtk_text_view_new();
        gobject::g_object_ref_sink(v.cast());
        (gsv::gtk_source_buffer_new(std::ptr::null_mut()), v)
    };
    // SAFETY: a source buffer and a live view
    unsafe { apply_vscode_scheme(b, v) };
    // SAFETY: a live view
    assert_eq!(unsafe { borrowed(g::gtk_widget_get_name(v)) }, Some("viewer"));
    let bg_view = palette_color(pal("bg_view"));
    assert_eq!(text_background(b).as_deref(), Some(bg_view.as_str()));
    let xml = scheme_file();
    assert!(xml.contains("parent-scheme=\"Adwaita-dark\""));
    assert!(!xml.contains("@bg_view"));
    // A new palette on a light base: written again, set on the buffer
    // SAFETY: a valid role and colour string
    palette_set(pal("bg_view"), b"#fafafa");
    text_style_refresh_scheme(0);
    assert_eq!(text_background(b).as_deref(), Some("#fafafa"));
    assert!(scheme_file().contains("parent-scheme=\"Adwaita\""));
    // A dropped buffer is forgotten
    unref(b);
    text_style_refresh_scheme(1);
    assert!(scheme_file().contains("parent-scheme=\"Adwaita-dark\""));
    unref(v);
    palette_reset();
}


/// The Rust API on gtk4-rs objects
#[cfg(have_gsv)]
fn safe_api() {
    use gtk4::prelude::*;
    use sourceview5::prelude::*;
    if no_display() {
        return;
    }
    let v = gtk4::TextView::new();
    view_monospace(&v, true);
    assert!(v.has_css_class("code-font") && v.is_monospace());
    view_monospace(&v, false);
    assert!(!v.has_css_class("code-font") && !v.is_monospace());
    view_text_padding(&v);
    assert_eq!(v.left_margin(), PREVIEW_TEXT_PADDING_X);
    assert_eq!(v.bottom_margin(), PREVIEW_TEXT_PADDING_Y + TEXT_SCROLLBAR_CLEARANCE);
    // Not a text view: only the class
    let label = gtk4::Label::new(None);
    view_monospace(&label, true);
    view_text_padding(&label);
    assert!(label.has_css_class("code-font"));
    viewer_background(&v);
    assert_eq!(v.widget_name(), "viewer");
    assert!(lookin::theme::text_style::code_file(b"x.RS"));
    assert!(!lookin::theme::text_style::code_file(b"photo.jpeg"));

    let b = sourceview5::Buffer::new(None);
    let tb: &gtk4::TextBuffer = b.upcast_ref();
    buffer_language(tb, Some(b"a.c"), false);
    assert_eq!(b.language().map(|l| l.id()).as_deref(), Some("c"));
    buffer_language(tb, Some(b"notes.org"), false);
    assert!(b.language().is_none() && !b.is_highlight_syntax());
    buffer_language(tb, None, true);
    assert_eq!(b.language().map(|l| l.id()).as_deref(), Some("org"));
    assert!(viewer_language(Some(tb), Some(b"tool.sh"), None));
    assert_eq!(b.language().map(|l| l.id()).as_deref(), Some("sh"));
    assert!(!viewer_language(Some(tb), None, None));
    assert!(b.language().is_none());
    assert!(viewer_language(None, Some(b"a.c"), None));
    vscode_scheme(tb, &v);
    assert_eq!(b.style_scheme().map(|s| s.id()).as_deref(), Some("vscode-dark"));
    let code = highlighted_code_buffer(b"c", b"int x;\0ignored").expect("a highlighted buffer");
    let (start, end) = code.bounds();
    assert_eq!(code.text(&start, &end, false), "int x;");
}
