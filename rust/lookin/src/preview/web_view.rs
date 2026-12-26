//! The web view of a browser tab (preview/web_view.rs): the engine of the
//! build (web_engine.h: WebKitGTK's module, or WebView2 on Windows) behind
//! safe calls, its callbacks handed to a WebViewEvents. The engine knows
//! the receiver by a number, never by its address: what it still tells of
//! a receiver that is gone is dropped.

#[cfg(have_webview2)]
use crate::capi::web_engine as engine;
use crate::glib::cstr;
#[cfg(not(have_webview2))]
use crate::preview::web_engine as engine;
use gtk4::ffi::GtkWidget;
use gtk4::glib;
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use std::cell::RefCell;
use std::ffi::{c_char, c_uint, c_void, CStr};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};

type Gboolean = glib::ffi::gboolean;

/// WebEngineChange (web_engine.h): what WebViewEvents::changed() is told of
pub const WEB_ENGINE_TITLE: c_uint = 1 << 0;
pub const WEB_ENGINE_URI: c_uint = 1 << 1;
pub const WEB_ENGINE_LOADING: c_uint = 1 << 2;
pub const WEB_ENGINE_PROGRESS: c_uint = 1 << 3;

/// What a web view tells its owner
pub trait WebViewEvents {
    /// The WEB_ENGINE_* bits of what are new
    fn changed(&self, what: c_uint);
    /// A link or script of opener opens a new window: the view of it, made
    /// with opener as its related view
    fn create(&self, opener: &WebView) -> Option<WebView>;
    /// The view of create() can be shown
    fn ready_to_show(&self);
    /// window.close() of the page
    fn close(&self);
    /// An address for another application; not_shown: one the view could
    /// not show
    fn external(&self, uri: &[u8], not_shown: bool);
    fn notice(&self, message: &[u8]);
}

/// WebEngineCallbacks (web_engine.h)
#[repr(C)]
struct Callbacks {
    changed: unsafe extern "C" fn(*mut c_void, c_uint),
    create: unsafe extern "C" fn(*mut c_void, *mut GtkWidget, *const c_char) -> *mut GtkWidget,
    ready_to_show: unsafe extern "C" fn(*mut c_void),
    close: unsafe extern "C" fn(*mut c_void),
    external: unsafe extern "C" fn(*mut c_void, *const c_char, Gboolean),
    notice: unsafe extern "C" fn(*mut c_void, *const c_char),
}

static CALLBACKS: Callbacks = Callbacks {
    changed: on_changed,
    create: on_create,
    ready_to_show: on_ready_to_show,
    close: on_close,
    external: on_external,
    notice: on_notice,
};

/// The receivers alive, by their number (from 1)
#[derive(Default)]
struct Receivers {
    last: usize,
    list: Vec<(usize, Weak<dyn WebViewEvents>)>,
}

thread_local! {
    static RECEIVERS: RefCell<Receivers> = RefCell::default();
}

/// A number for events
fn register(events: Weak<dyn WebViewEvents>) -> usize {
    RECEIVERS.with_borrow_mut(|r| {
        r.list.retain(|(_, e)| e.strong_count() > 0);
        r.last += 1;
        r.list.push((r.last, events));
        r.last
    })
}

/// The receiver of an engine's data pointer, None once it is gone
fn receiver(data: *mut c_void) -> Option<Rc<dyn WebViewEvents>> {
    RECEIVERS.with_borrow(|r| r.list.iter().find(|(id, _)| *id == data as usize).and_then(|(_, e)| e.upgrade()))
}

unsafe extern "C" fn on_changed(data: *mut c_void, what: c_uint) {
    if let Some(e) = receiver(data) {
        e.changed(what);
    }
}

unsafe extern "C" fn on_create(data: *mut c_void, view: *mut GtkWidget, _uri: *const c_char) -> *mut GtkWidget {
    if view.is_null() {
        return null_mut();
    }
    let opener = WebView(from_glib_none(view));
    // (the page made holds the view)
    receiver(data).and_then(|e| e.create(&opener)).map_or(null_mut(), |v| v.ptr())
}

unsafe extern "C" fn on_ready_to_show(data: *mut c_void) {
    if let Some(e) = receiver(data) {
        e.ready_to_show();
    }
}

unsafe extern "C" fn on_close(data: *mut c_void) {
    if let Some(e) = receiver(data) {
        e.close();
    }
}

unsafe extern "C" fn on_external(data: *mut c_void, uri: *const c_char, not_shown: Gboolean) {
    if let (Some(e), Some(uri)) = (receiver(data), cstr(uri)) {
        e.external(uri, not_shown != 0);
    }
}

unsafe extern "C" fn on_notice(data: *mut c_void, message: *const c_char) {
    if let (Some(e), Some(message)) = (receiver(data), cstr(message)) {
        e.notice(message);
    }
}

/// Built with a web engine that can be used
pub fn web_view_available() -> bool {
    // (the C engine of Windows builds is an unsafe extern)
    // SAFETY: no argument
    #[allow(unused_unsafe)]
    unsafe {
        engine::web_engine_available() != 0
    }
}

/// A view of the engine (only made here, so that its calls are given one)
#[derive(Clone)]
pub struct WebView(gtk4::Widget);

impl WebView {
    /// A new view telling events of its page; related: the view that opened
    /// it
    pub fn new(related: Option<&WebView>, events: Weak<dyn WebViewEvents>) -> WebView {
        let data = register(events) as *mut c_void;
        // SAFETY: related an engine's view or NULL; the table is static; the
        // data is a number, only given back to the callbacks; a new widget
        WebView(unsafe {
            from_glib_none(engine::web_engine_new(
                related.map_or(null_mut(), WebView::ptr),
                (&CALLBACKS as *const Callbacks).cast(),
                data,
            ))
        })
    }

    pub fn widget(&self) -> &gtk4::Widget {
        &self.0
    }

    fn ptr(&self) -> *mut GtkWidget {
        self.0.to_glib_none().0
    }

    pub fn load(&self, uri: &CStr) {
        // SAFETY: the engine's view, a C string
        unsafe { engine::web_engine_load(self.ptr(), uri.as_ptr()) }
    }

    pub fn reload(&self) {
        // SAFETY: the engine's view
        unsafe { engine::web_engine_reload(self.ptr()) }
    }

    pub fn stop(&self) {
        // SAFETY: the engine's view
        unsafe { engine::web_engine_stop(self.ptr()) }
    }

    pub fn go_back(&self) {
        // SAFETY: the engine's view
        unsafe { engine::web_engine_go_back(self.ptr()) }
    }

    pub fn go_forward(&self) {
        // SAFETY: the engine's view
        unsafe { engine::web_engine_go_forward(self.ptr()) }
    }

    pub fn can_go_back(&self) -> bool {
        // SAFETY: the engine's view
        unsafe { engine::web_engine_can_go_back(self.ptr()) != 0 }
    }

    pub fn can_go_forward(&self) -> bool {
        // SAFETY: the engine's view
        unsafe { engine::web_engine_can_go_forward(self.ptr()) != 0 }
    }

    pub fn is_loading(&self) -> bool {
        // SAFETY: the engine's view
        unsafe { engine::web_engine_is_loading(self.ptr()) != 0 }
    }

    /// From 0 to 1
    pub fn progress(&self) -> f64 {
        // SAFETY: the engine's view
        unsafe { engine::web_engine_progress(self.ptr()) }
    }

    /// The address of the page, if any
    pub fn uri(&self) -> Option<Vec<u8>> {
        // SAFETY: the engine's view; its string copied at once
        unsafe { cstr(engine::web_engine_uri(self.ptr())) }.map(<[u8]>::to_vec)
    }

    /// The title of the page, if any
    pub fn title(&self) -> Option<Vec<u8>> {
        // SAFETY: the engine's view; its string copied at once
        unsafe { cstr(engine::web_engine_title(self.ptr())) }.map(<[u8]>::to_vec)
    }
}
