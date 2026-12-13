//! The C modules not ported yet that ported modules call, through their
//! header (once a module is ported, its callers use its Rust functions and
//! its block here goes)

/// src/workspace/workspace.h (C)
pub mod workspace {
    use crate::core::app_types::AppData;
    use crate::glib::Gboolean;
    use gtk4::ffi::GtkWidget;
    use std::ffi::{c_char, c_int};

    extern "C" {
        pub fn workspace_set_preview_tagbar(app: *mut AppData, shown: Gboolean);
        pub fn workspace_set_preview_minimap(app: *mut AppData, enabled: Gboolean);
        pub fn workspace_switch(app: *mut AppData, idx: c_int);
        pub fn workspace_show_panels(app: *mut AppData);
        pub fn workspace_add(app: *mut AppData);
        pub fn workspace_restore_state(app: *mut AppData, idx: c_int, dir: *const c_char, expanded: *const *const c_char,
                                       selected: *const c_char, show_hidden: Gboolean, sort_mode: c_int, view: c_int);
        pub fn workspaces_init(app: *mut AppData);
        pub fn workspace_save_current(app: *mut AppData);
        pub fn workspace_apply_positions(app: *mut AppData);
        pub fn workspace_apply_default_layout(app: *mut AppData);
        pub fn create_workspace_minimap(app: *mut AppData) -> *mut GtkWidget;
        pub fn workspace_view_free(app: *mut AppData);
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

/// src/chrome/ui.h (C)
pub mod ui {
    use crate::core::app_types::AppData;
    use crate::glib::Gboolean;
    use gtk4::ffi::GtkEventControllerKey;
    use std::ffi::{c_int, c_uint, c_void};

    extern "C" {
        pub fn close_shown_tab(app: *mut AppData);
        pub fn focus_next_panel(app: *mut AppData);
        pub fn focus_prev_panel(app: *mut AppData);
        pub fn ui_confirm_quit(app: *mut AppData) -> Gboolean;
        pub fn ui_quit(app: *mut AppData);
        pub fn on_window_key_press(controller: *mut GtkEventControllerKey, keyval: c_uint, keycode: c_uint,
                                   state: c_uint, data: *mut c_void) -> Gboolean;
        pub fn wire_focus_tracking(app: *mut AppData);
        pub fn layout_build(app: *mut AppData, orientation: c_int);
    }
}

