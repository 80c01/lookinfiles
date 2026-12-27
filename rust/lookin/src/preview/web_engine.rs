//! The web view of a browser tab (src/preview/web_engine.h). With WebKitGTK
//! the engine is a module opened at the first web view
//! (web_engine_module.h, web_engine_webkit.c, C): the program does not load
//! WebKit before, about 30 MB and 30 ms of start-up (docs/performance.md).
//! The WebView2 engine is web_engine_win.c (C): built with it, this file
//! exports nothing. Built with neither, there is no engine.
#![cfg(not(have_webview2))]

use crate::glib::Gboolean;
use gtk4::ffi::GtkWidget;
use std::ffi::{c_char, c_void};

/// WebEngineCallbacks (web_engine.h): only passed through to the module
pub type WebEngineCallbacks = c_void;

#[cfg(have_webkit)]
mod engine {
    use super::WebEngineCallbacks;
    use crate::core::app_paths::APP_DIR_NAME;
    use crate::core::module_path;
    use crate::core::profile::{done, start as profile_start};
    use crate::glib::Gboolean;
    use crate::preview::web_sandbox;
    use gtk4::ffi::GtkWidget;
    use gtk4::glib::ffi as glib;
    use std::cell::Cell;
    use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
    use std::path::Path;
    use std::ptr::null_mut;

    /// WEB_ENGINE_MODULE_ABI, _FILE, _SYMBOL (web_engine_module.h)
    const MODULE_ABI: c_uint = 1;
    const MODULE_FILE: &CStr = c"lookinfiles-webkit.so";
    /// A function of WebKitGTK, found through the module linked to it (not
    /// through the tests' stand-ins)
    const WEBKIT_SYMBOL: &CStr = c"webkit_web_view_new";
    const MODULE_SYMBOL: &CStr = c"web_engine_module_ops";
    /// The Makefile's MODULEDIR, given to cargo as LOOKIN_MODULEDIR (the C
    /// default otherwise)
    const MODULEDIR: &str = match option_env!("LOOKIN_MODULEDIR") {
        Some(dir) => dir,
        None => "/usr/local/lib/lookinfiles",
    };

    /// WebEngineOps (web_engine_module.h): the module's table
    #[repr(C)]
    pub struct WebEngineOps {
        abi: c_uint,
        pub new_view: unsafe extern "C" fn(*mut GtkWidget, *const WebEngineCallbacks, *mut c_void) -> *mut GtkWidget,
        pub load: unsafe extern "C" fn(*mut GtkWidget, *const c_char),
        pub reload: unsafe extern "C" fn(*mut GtkWidget),
        pub stop: unsafe extern "C" fn(*mut GtkWidget),
        pub go_back: unsafe extern "C" fn(*mut GtkWidget),
        pub go_forward: unsafe extern "C" fn(*mut GtkWidget),
        pub can_go_back: unsafe extern "C" fn(*mut GtkWidget) -> Gboolean,
        pub can_go_forward: unsafe extern "C" fn(*mut GtkWidget) -> Gboolean,
        pub is_loading: unsafe extern "C" fn(*mut GtkWidget) -> Gboolean,
        pub progress: unsafe extern "C" fn(*mut GtkWidget) -> f64,
        pub uri: unsafe extern "C" fn(*mut GtkWidget) -> *const c_char,
        pub title: unsafe extern "C" fn(*mut GtkWidget) -> *const c_char,
    }

    extern "C" {
        fn g_module_open(file: *const c_char, flags: c_int) -> *mut c_void;
        fn g_module_symbol(module: *mut c_void, name: *const c_char, symbol: *mut *mut c_void) -> Gboolean;
        fn g_module_close(module: *mut c_void) -> Gboolean;
        fn g_module_make_resident(module: *mut c_void);
        fn g_module_error() -> *const c_char;
    }
    /// G_MODULE_BIND_LAZY | G_MODULE_BIND_LOCAL
    const BIND_LAZY_LOCAL: c_int = 1 | 2;

    /// The engine's state: GTK's thread only
    struct State {
        ops: Cell<*const WebEngineOps>, // the module's table, once opened
        open_failed: Cell<bool>,
        no_sandbox: Cell<bool>,         // why it failed: WebKit's sandbox is refused
        module_file: Cell<*mut c_char>, // found by web_engine_available()
        module_searched: Cell<bool>,
    }
    thread_local! {
        static STATE: State = const { State {
            ops: Cell::new(std::ptr::null()),
            open_failed: Cell::new(false),
            no_sandbox: Cell::new(false),
            module_file: Cell::new(null_mut()),
            module_searched: Cell::new(false),
        } };
    }

    /// Where the module is, without opening it (menus ask often)
    unsafe fn find_module() -> *const c_char {
        STATE.with(|s| {
            if !s.module_searched.get() {
                s.module_searched.set(true);
                let exe_dir = module_path::exe_dir();
                let file = crate::glib::path_from_bytes(MODULE_FILE.to_bytes());
                let found = module_path::find(exe_dir.as_deref(), Some(Path::new(MODULEDIR)), &file);
                s.module_file.set(found.map_or(null_mut(), |p| crate::glib::strdup(&crate::glib::path_bytes(&p))));
            }
            s.module_file.get().cast_const()
        })
    }

    /// The table, None while the module is not open
    pub fn ops() -> Option<&'static WebEngineOps> {
        let p = STATE.with(|s| s.ops.get());
        // SAFETY: the module is resident: its table lives as long as the program
        unsafe { p.as_ref() }
    }

    /// The module's table, the module opened on the first call; None when
    /// it cannot be (WebKitGTK not installed, another version of the module)
    pub unsafe fn engine_ops() -> Option<&'static WebEngineOps> {
        if ops().is_some() || STATE.with(|s| s.open_failed.get()) {
            return ops();
        }
        let path = find_module();
        let start = profile_start();
        let module = if path.is_null() { null_mut() } else { g_module_open(path, BIND_LAZY_LOCAL) };
        let mut symbol: *mut c_void = null_mut();
        let mut refusal = None;
        if !module.is_null() && g_module_symbol(module, WEBKIT_SYMBOL.as_ptr(), &mut symbol) != 0 {
            refusal = web_sandbox::refusal(Path::new(web_sandbox::BWRAP));
        }
        if refusal.is_some()
            || module.is_null()
            || g_module_symbol(module, MODULE_SYMBOL.as_ptr(), &mut symbol) == 0
            || symbol.is_null()
            || (*symbol.cast::<WebEngineOps>()).abi != MODULE_ABI
        {
            STATE.with(|s| s.no_sandbox.set(refusal.is_some()));
            let refusal = refusal.map(|r| crate::glib::cstring(format!("no sandbox for WebKit: {r}").as_bytes()));
            let why = if let Some(refusal) = &refusal {
                refusal.as_ptr()
            } else if path.is_null() {
                c"not found (make builds it next to the program)".as_ptr()
            } else if module.is_null() {
                g_module_error()
            } else {
                c"another version of the module".as_ptr()
            };
            let app = CString::new(APP_DIR_NAME).unwrap_or_default();
            glib::g_printerr(
                c"%s: browser tabs: cannot use %s: %s\n".as_ptr(),
                app.as_ptr(),
                if path.is_null() { MODULE_FILE.as_ptr() } else { path },
                why,
            );
            if !module.is_null() && refusal.is_none() {
                g_module_close(module); // (WebKit cannot be unloaded: left there)
            }
            STATE.with(|s| s.open_failed.set(true));
            return None;
        }
        g_module_make_resident(module); // WebKit cannot be unloaded
        STATE.with(|s| s.ops.set(symbol.cast()));
        done(start, || {
            let mut l = b"open ".to_vec();
            l.extend_from_slice(CStr::from_ptr(path).to_bytes());
            l
        });
        ops()
    }

    /// The sandbox of WebKit was tried and refused
    pub fn no_sandbox() -> bool {
        STATE.with(|s| s.no_sandbox.get())
    }

    pub fn available() -> bool {
        // SAFETY: find_module reads paths only
        !STATE.with(|s| s.open_failed.get()) && (ops().is_some() || unsafe { !find_module().is_null() })
    }
}

#[cfg(have_webkit)]
use engine::ops;

/// No engine: the views are labels
#[cfg(not(have_webkit))]
fn ops() -> Option<&'static NoOps> {
    None
}
#[cfg(not(have_webkit))]
#[allow(dead_code)] // never made: there is no engine
struct NoOps {
    load: unsafe extern "C" fn(*mut GtkWidget, *const c_char),
    reload: unsafe extern "C" fn(*mut GtkWidget),
    stop: unsafe extern "C" fn(*mut GtkWidget),
    go_back: unsafe extern "C" fn(*mut GtkWidget),
    go_forward: unsafe extern "C" fn(*mut GtkWidget),
    can_go_back: unsafe extern "C" fn(*mut GtkWidget) -> Gboolean,
    can_go_forward: unsafe extern "C" fn(*mut GtkWidget) -> Gboolean,
    is_loading: unsafe extern "C" fn(*mut GtkWidget) -> Gboolean,
    progress: unsafe extern "C" fn(*mut GtkWidget) -> f64,
    uri: unsafe extern "C" fn(*mut GtkWidget) -> *const c_char,
    title: unsafe extern "C" fn(*mut GtkWidget) -> *const c_char,
}

/// What the label in place of a web view tells
fn web_engine_problem() -> String {
    use crate::gettext::tr;
    #[cfg(have_webkit)]
    return if engine::no_sandbox() {
        tr("Browser tabs cannot be used: this system refuses the sandbox of WebKitGTK (see the terminal output)")
    } else {
        tr("Browser tabs could not load WebKitGTK 6.0 (see the terminal output)")
    };
    #[cfg(not(have_webkit))]
    return tr("Browser tabs need WebKitGTK 6.0, which this build does not have (the AppImage never has it: use another package)");
}

#[no_mangle]
pub extern "C" fn web_engine_available() -> Gboolean {
    #[cfg(have_webkit)]
    return engine::available() as Gboolean;
    #[cfg(not(have_webkit))]
    return 0;
}

/// # Safety
/// related is NULL or a widget; callbacks and data as web_engine.h says
#[no_mangle]
pub unsafe extern "C" fn web_engine_new(
    related: *mut GtkWidget,
    callbacks: *const WebEngineCallbacks,
    data: *mut c_void,
) -> *mut GtkWidget {
    #[cfg(have_webkit)]
    if let Some(o) = engine::engine_ops() {
        return (o.new_view)(related, callbacks, data);
    }
    let _ = (related, callbacks, data);
    let text = crate::glib::cstring(web_engine_problem().as_bytes());
    let label = gtk4::ffi::gtk_label_new(text.as_ptr());
    gtk4::ffi::gtk_label_set_wrap(label.cast(), 1);
    label
}

// The other calls get views made by web_engine_new(): web views when the
// module is open, a label when it could not be (then nothing to do)

/// # Safety
/// view comes from web_engine_new(); uri is NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn web_engine_load(view: *mut GtkWidget, uri: *const c_char) {
    if let Some(o) = ops() {
        (o.load)(view, uri);
    }
}

/// # Safety
/// view comes from web_engine_new()
#[no_mangle]
pub unsafe extern "C" fn web_engine_reload(view: *mut GtkWidget) {
    if let Some(o) = ops() {
        (o.reload)(view);
    }
}

/// # Safety
/// view comes from web_engine_new()
#[no_mangle]
pub unsafe extern "C" fn web_engine_stop(view: *mut GtkWidget) {
    if let Some(o) = ops() {
        (o.stop)(view);
    }
}

/// # Safety
/// view comes from web_engine_new()
#[no_mangle]
pub unsafe extern "C" fn web_engine_go_back(view: *mut GtkWidget) {
    if let Some(o) = ops() {
        (o.go_back)(view);
    }
}

/// # Safety
/// view comes from web_engine_new()
#[no_mangle]
pub unsafe extern "C" fn web_engine_go_forward(view: *mut GtkWidget) {
    if let Some(o) = ops() {
        (o.go_forward)(view);
    }
}

/// # Safety
/// view comes from web_engine_new()
#[no_mangle]
pub unsafe extern "C" fn web_engine_can_go_back(view: *mut GtkWidget) -> Gboolean {
    ops().is_some_and(|o| (o.can_go_back)(view) != 0) as Gboolean
}

/// # Safety
/// view comes from web_engine_new()
#[no_mangle]
pub unsafe extern "C" fn web_engine_can_go_forward(view: *mut GtkWidget) -> Gboolean {
    ops().is_some_and(|o| (o.can_go_forward)(view) != 0) as Gboolean
}

/// # Safety
/// view comes from web_engine_new()
#[no_mangle]
pub unsafe extern "C" fn web_engine_is_loading(view: *mut GtkWidget) -> Gboolean {
    ops().is_some_and(|o| (o.is_loading)(view) != 0) as Gboolean
}

/// # Safety
/// view comes from web_engine_new()
#[no_mangle]
pub unsafe extern "C" fn web_engine_progress(view: *mut GtkWidget) -> f64 {
    ops().map_or(0.0, |o| (o.progress)(view))
}

/// # Safety
/// view comes from web_engine_new()
#[no_mangle]
pub unsafe extern "C" fn web_engine_uri(view: *mut GtkWidget) -> *const c_char {
    ops().map_or(std::ptr::null(), |o| (o.uri)(view))
}

/// # Safety
/// view comes from web_engine_new()
#[no_mangle]
pub unsafe extern "C" fn web_engine_title(view: *mut GtkWidget) -> *const c_char {
    ops().map_or(std::ptr::null(), |o| (o.title)(view))
}
