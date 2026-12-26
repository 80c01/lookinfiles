//! Unit tests of web_engine (rust/lookin/src/preview/web_engine.rs). Built
//! with WebKit, the module is opened at the first view; the tests open
//! stand-ins of it (tests/web_engine_fake.c, the Makefile builds them under
//! tests/fake-webkit/ of the build folder): the table found, each call
//! reaching the module's table with its view; no module, a file that is not
//! one, a table of another ABI, a library without the table: a label in
//! place of the view, one message, the engine no longer available, the calls
//! doing nothing. The module is opened once per process: each case runs in
//! a subprocess. Built without WebKit: no engine. Needs a display: skipped
//! without one.

use crate::support::display::no_display;
use crate::support::{borrowed, Suite};
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
// The engine of the build: the Rust one, or WebView2's in C (Windows)
#[cfg(have_webview2)]
use lookin::capi::web_engine;
#[cfg(not(have_webview2))]
use lookin::preview::web_engine;
#[cfg(not(have_webview2))]
use web_engine::web_engine_available;
use web_engine::{web_engine_can_go_back, web_engine_is_loading, web_engine_load, web_engine_new, web_engine_uri};

/// web_engine_available() of WebView2's engine (in C: unsafe to call)
#[cfg(have_webview2)]
fn web_engine_available() -> lookin::glib::Gboolean {
    // SAFETY: no argument
    unsafe { web_engine::web_engine_available() }
}
use std::cell::RefCell;
use std::ffi::{c_char, c_void};
use std::ptr::null_mut;
#[cfg(have_webkit)]
use web_engine::{
    web_engine_can_go_forward, web_engine_go_back, web_engine_go_forward, web_engine_progress, web_engine_reload,
    web_engine_stop, web_engine_title,
};

#[cfg(have_webkit)]
const CASES: &[(&str, fn())] =
    &[("found", found), ("missing", missing), ("not_module", not_module), ("abi", abi), ("no_table", no_table)];
#[cfg(not(have_webkit))]
const CASES: &[(&str, fn())] = &[("none", none)];

pub const SUITE: Suite = Suite { name: "web_engine", display: true, cases: CASES, ..Suite::BASE };

thread_local! {
    static NOTICES: RefCell<String> = const { RefCell::new(String::new()) };
}

/// WebEngineCallbacks (web_engine.h): only the notice given
#[repr(C)]
struct Callbacks {
    changed: Option<unsafe extern "C" fn()>,
    create: Option<unsafe extern "C" fn()>,
    ready_to_show: Option<unsafe extern "C" fn()>,
    close: Option<unsafe extern "C" fn()>,
    external: Option<unsafe extern "C" fn()>,
    notice: Option<unsafe extern "C" fn(*mut c_void, *const c_char)>,
}

unsafe extern "C" fn on_notice(data: *mut c_void, message: *const c_char) {
    // SAFETY: C strings (data is one of the tests')
    let (d, m) = unsafe { (borrowed(data.cast()), borrowed(message)) };
    NOTICES.with_borrow_mut(|n| n.push_str(&format!("{} {};", d.unwrap_or(""), m.unwrap_or(""))));
}

static CBS: Callbacks = Callbacks {
    changed: None,
    create: None,
    ready_to_show: None,
    close: None,
    external: None,
    notice: Some(on_notice),
};

type W = *mut g::GtkWidget;

fn new_view(related: W, data: &'static std::ffi::CStr) -> W {
    // SAFETY: NULL or a view; the callbacks and data static; the floating
    // reference sunk
    unsafe {
        gobject::g_object_ref_sink(
            web_engine_new(related, (&raw const CBS).cast(), data.as_ptr() as *mut c_void).cast(),
        )
        .cast()
    }
}

fn unref(w: W) {
    // SAFETY: a reference of the test
    unsafe { gobject::g_object_unref(w.cast()) };
}

fn notices() -> String {
    NOTICES.with_borrow(String::clone)
}

fn is_a(w: W, t: glib::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

#[cfg(have_webkit)]
mod engine {
    use super::*;
    use crate::support::setenv;

    fn label(w: W) -> String {
        // SAFETY: a label
        unsafe { borrowed(g::gtk_label_get_text(w.cast())) }.unwrap_or("").to_string()
    }

    fn calls(view: W) -> String {
        // SAFETY: the stand-in view's string, if any
        unsafe {
            let s: *mut glib::GString = gobject::g_object_get_data(view.cast(), c"calls".as_ptr()).cast();
            if s.is_null() {
                "(none)".to_string()
            } else {
                borrowed((*s).str).unwrap_or("").to_string()
            }
        }
    }

    fn use_dir(name: &str) {
        setenv("LOOKINFILES_MODULEDIR", &format!("{}/tests/fake-webkit/{name}", env!("LOOKIN_C_LIB_DIR")));
    }

    fn uri(view: W) -> Option<String> {
        // SAFETY: a view; the address borrowed
        unsafe { borrowed(web_engine_uri(view)) }.map(str::to_string)
    }

    fn title(view: W) -> Option<String> {
        // SAFETY: a view; the title borrowed
        unsafe { borrowed(web_engine_title(view)) }.map(str::to_string)
    }

    fn load(view: W, uri: &std::ffi::CStr) {
        // SAFETY: a view, a C string
        unsafe { web_engine_load(view, uri.as_ptr()) };
    }

    pub fn found_body() {
        use_dir("ok");
        assert!(web_engine_available() != 0);
        let view = new_view(null_mut(), c"data");
        assert_eq!(label(view), "fake view 1");
        assert_eq!(notices(), "data fake view 1;");
        assert!(web_engine_available() != 0);
        // SAFETY: a live view
        unsafe {
            assert_eq!(uri(view), None);
            assert_eq!(title(view), None);
            assert!(web_engine_can_go_back(view) == 0);
            assert!(web_engine_can_go_forward(view) == 0);
            assert!(web_engine_is_loading(view) == 0);
            assert_eq!(web_engine_progress(view), 0.0);
            load(view, c"https://example.org/a");
            assert_eq!(uri(view).as_deref(), Some("https://example.org/a"));
            assert_eq!(title(view).as_deref(), Some("fake view 1"));
            assert!(web_engine_can_go_back(view) == 0);
            assert!(web_engine_can_go_forward(view) != 0);
            assert!(web_engine_is_loading(view) != 0);
            assert_eq!(web_engine_progress(view), 0.25);
            load(view, c"https://example.org/b");
            assert!(web_engine_can_go_back(view) != 0);
            assert!(web_engine_can_go_forward(view) == 0);
            assert!(web_engine_is_loading(view) == 0);
            assert_eq!(web_engine_progress(view), 0.5);
            web_engine_reload(view);
            web_engine_stop(view);
            web_engine_go_back(view);
            web_engine_go_forward(view);
        }
        const VIEW_CALLS: &str =
            "new related NULL;load https://example.org/a;load https://example.org/b;reload;stop;back;forward;";
        assert_eq!(calls(view), VIEW_CALLS);
        // A view related to the first: the module opened once
        let other = new_view(view, c"other");
        assert_eq!(label(other), "fake view 2");
        assert_eq!(calls(other), "new related fake view 1;");
        assert_eq!(calls(view), VIEW_CALLS);
        unref(other);
        unref(view);
    }

    /// A label in place of the view, the calls doing nothing, not tried again
    fn check_label() {
        let view = new_view(null_mut(), c"data");
        // SAFETY: a GType getter
        assert!(is_a(view, unsafe { g::gtk_label_get_type() }));
        assert_eq!(label(view), "Browser tabs could not load WebKitGTK 6.0 (see the terminal output)");
        // SAFETY: a label
        assert!(unsafe { g::gtk_label_get_wrap(view.cast()) } != 0);
        assert!(web_engine_available() == 0);
        // SAFETY: a live widget
        unsafe {
            load(view, c"https://example.org/");
            web_engine_reload(view);
            web_engine_stop(view);
            web_engine_go_back(view);
            web_engine_go_forward(view);
            assert!(web_engine_can_go_back(view) == 0);
            assert!(web_engine_can_go_forward(view) == 0);
            assert!(web_engine_is_loading(view) == 0);
            assert_eq!(web_engine_progress(view), 0.0);
        }
        assert_eq!(uri(view), None);
        assert_eq!(title(view), None);
        assert_eq!(notices(), "");
        let again = new_view(view, c"data");
        // SAFETY: a GType getter
        assert!(is_a(again, unsafe { g::gtk_label_get_type() }));
        assert!(web_engine_available() == 0);
        unref(again);
        unref(view);
    }

    pub fn missing_body() {
        use_dir("not-there");
        assert!(web_engine_available() == 0);
        // Looked for once: a module there now is not seen
        use_dir("ok");
        assert!(web_engine_available() == 0);
        check_label();
    }

    pub fn not_module_body() {
        let dir = crate::support::tmp_dir("web_engine-XXXXXX");
        let file = dir.join("lookinfiles-webkit.so");
        // (the C ignored failures here)
        let _ = std::fs::write(&file, "not a module\n");
        setenv("LOOKINFILES_MODULEDIR", dir.to_str().unwrap());
        // Found: available until it is opened
        assert!(web_engine_available() != 0);
        check_label();
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir(&dir);
    }

    pub fn abi_body() {
        use_dir("abi");
        assert!(web_engine_available() != 0);
        check_label();
    }

    pub fn no_table_body() {
        use_dir("none");
        assert!(web_engine_available() != 0);
        check_label();
    }
}

/// The case run in a subprocess (the module is opened once per process)
#[cfg(have_webkit)]
fn in_subprocess(body: fn(), stderr_pattern: &std::ffi::CStr) {
    if no_display() {
        return;
    }
    // SAFETY: plain GLib test calls; C strings
    unsafe {
        if glib::g_test_subprocess() != 0 {
            body();
            return;
        }
        glib::g_test_trap_subprocess(std::ptr::null(), 60 * 1_000_000, glib::G_TEST_SUBPROCESS_DEFAULT);
        // g_test_trap_assert_passed(), g_test_trap_assert_stderr() (gtestutils.h)
        glib::g_test_trap_assertions(
            c"lookin".as_ptr(),
            c"web_engine.rs".as_ptr(),
            line!() as i32,
            c"in_subprocess".as_ptr(),
            0,
            std::ptr::null(),
        );
        glib::g_test_trap_assertions(
            c"lookin".as_ptr(),
            c"web_engine.rs".as_ptr(),
            line!() as i32,
            c"in_subprocess".as_ptr(),
            4,
            stderr_pattern.as_ptr(),
        );
    }
}

#[cfg(have_webkit)]
fn found() {
    in_subprocess(engine::found_body, c"");
}

#[cfg(have_webkit)]
fn missing() {
    in_subprocess(engine::missing_body,
                  c"lookinfiles: browser tabs: cannot use lookinfiles-webkit.so: not found (make builds it next to the program)\n");
}

#[cfg(have_webkit)]
fn not_module() {
    in_subprocess(engine::not_module_body, c"lookinfiles: browser tabs: cannot use /*/lookinfiles-webkit.so: *\n");
}

#[cfg(have_webkit)]
fn abi() {
    in_subprocess(
        engine::abi_body,
        c"lookinfiles: browser tabs: cannot use /*/abi/lookinfiles-webkit.so: another version of the module\n",
    );
}

#[cfg(have_webkit)]
fn no_table() {
    in_subprocess(
        engine::no_table_body,
        c"lookinfiles: browser tabs: cannot use /*/none/lookinfiles-webkit.so: another version of the module\n",
    );
}

#[cfg(not(have_webkit))]
fn none() {
    if no_display() {
        return;
    }
    assert!(web_engine_available() == 0);
    let view = new_view(null_mut(), c"data");
    // SAFETY: a GType getter
    assert!(is_a(view, unsafe { g::gtk_drawing_area_get_type() }));
    // SAFETY: a live widget
    unsafe {
        web_engine_load(view, c"https://example.org/".as_ptr());
        assert!(web_engine_can_go_back(view) == 0);
        assert!(web_engine_is_loading(view) == 0);
        assert!(web_engine_uri(view).is_null());
    }
    assert_eq!(notices(), "");
    unref(view);
}
