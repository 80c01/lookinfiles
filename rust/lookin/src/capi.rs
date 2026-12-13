//! The C modules not ported yet that ported modules call, through their
//! header (once a module is ported, its callers use its Rust functions and
//! its block here goes)

/// src/workspace/layout_history.h (C)
pub mod layout_history {
    use crate::core::app_types::AppData;
    use crate::glib::Gboolean;

    extern "C" {
        pub fn layout_history_back(app: *mut AppData);
        pub fn layout_history_forward(app: *mut AppData);
        pub fn layout_history_can_go(app: *mut AppData, back: Gboolean) -> Gboolean;
    }
}

/// src/workspace/workspace.h (C)
pub mod workspace {
    use crate::core::app_types::AppData;
    use crate::glib::Gboolean;
    use std::ffi::c_int;

    extern "C" {
        pub fn workspace_set_preview_tagbar(app: *mut AppData, shown: Gboolean);
        pub fn workspace_set_preview_minimap(app: *mut AppData, enabled: Gboolean);
        pub fn workspace_switch(app: *mut AppData, idx: c_int);
        pub fn workspace_show_panels(app: *mut AppData);
    }
}

/// src/media/jpeg_decode.h (C)
pub mod jpeg_decode {
    use gtk4::gdk_pixbuf::ffi::GdkPixbuf;
    use gtk4::gio::ffi::GCancellable;
    use std::ffi::{c_char, c_int};

    extern "C" {
        pub fn jpeg_decode_file(path: *const c_char, width: c_int, height: c_int, cancellable: *mut GCancellable)
                                -> *mut GdkPixbuf;
    }
}

/// src/preview/web_engine_win.c (C): the web engine of Windows builds
#[cfg(have_webview2)]
pub mod web_engine {
    use crate::glib::Gboolean;
    use gtk4::ffi::GtkWidget;
    use std::ffi::{c_char, c_void};

    extern "C" {
        pub fn web_engine_available() -> Gboolean;
        pub fn web_engine_new(related: *mut GtkWidget, callbacks: *const c_void, data: *mut c_void) -> *mut GtkWidget;
        pub fn web_engine_load(view: *mut GtkWidget, uri: *const c_char);
        pub fn web_engine_reload(view: *mut GtkWidget);
        pub fn web_engine_stop(view: *mut GtkWidget);
        pub fn web_engine_go_back(view: *mut GtkWidget);
        pub fn web_engine_go_forward(view: *mut GtkWidget);
        pub fn web_engine_can_go_back(view: *mut GtkWidget) -> Gboolean;
        pub fn web_engine_can_go_forward(view: *mut GtkWidget) -> Gboolean;
        pub fn web_engine_is_loading(view: *mut GtkWidget) -> Gboolean;
        pub fn web_engine_progress(view: *mut GtkWidget) -> f64;
        pub fn web_engine_uri(view: *mut GtkWidget) -> *const c_char;
        pub fn web_engine_title(view: *mut GtkWidget) -> *const c_char;
    }
}

/// src/workspace/session.h (C)
pub mod session {
    use crate::core::app_types::AppData;
    use crate::glib::Gboolean;
    use gtk4::glib::ffi::GError;
    use std::ffi::{c_char, c_int};

    extern "C" {
        pub fn session_save_workspace(app: *mut AppData, idx: c_int, path: *const c_char, error: *mut *mut GError)
                                      -> Gboolean;
        pub fn session_open_workspace(app: *mut AppData, path: *const c_char, error: *mut *mut GError) -> Gboolean;
    }
}
