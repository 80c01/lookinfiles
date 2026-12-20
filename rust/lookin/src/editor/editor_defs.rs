//! The constants of the editor headers (editor/editor.rs,
//! editor/editor_modes.rs, core/app_types.rs) the Rust editor
//! modules share.

use crate::core::app_types::{AppData, EditorTab};
use gtk4::glib::translate::{from_glib_borrow, from_glib_none};
use std::ffi::{c_int, CStr};

/// EDIT_MAX_BYTES: the editing size cap
pub const EDIT_MAX_BYTES: i64 = 2 * 1024 * 1024;

pub use crate::core::app_types::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE,
                                 EDITOR_MODE_VIM};

/// EditorMoveDirection
pub type EditorMoveDirection = c_int;
pub const EDITOR_MOVE_RIGHT: EditorMoveDirection = 0;
pub const EDITOR_MOVE_LEFT: EditorMoveDirection = 1;
pub const EDITOR_MOVE_UP: EditorMoveDirection = 2;
pub const EDITOR_MOVE_DOWN: EditorMoveDirection = 3;

pub const TAB_ACTION_MOVE_RIGHT: c_int = 0;
pub const TAB_ACTION_MOVE_LEFT: c_int = 1;
pub const TAB_ACTION_MOVE_UP: c_int = 2;
pub const TAB_ACTION_MOVE_DOWN: c_int = 3;
pub const TAB_ACTION_CLOSE: c_int = 4;
pub const TAB_ACTION_MODE_NOTEPAD: c_int = 5;
pub const TAB_ACTION_MODE_EMACS: c_int = 6;
pub const TAB_ACTION_MODE_VIM: c_int = 7;
pub const TAB_ACTION_LINE_NUMBERS: c_int = 8;
pub const TAB_ACTION_WRAP: c_int = 9;
pub const TAB_ACTION_TAGBAR: c_int = 10;
pub const TAB_ACTION_MINIMAP: c_int = 11;
pub const TAB_ACTION_SPLIT_RIGHT: c_int = 12;
pub const TAB_ACTION_SPLIT_DOWN: c_int = 13;
pub const TAB_ACTION_COPY_NAME: c_int = 14;
pub const TAB_ACTION_COPY_RELATIVE: c_int = 15;
pub const TAB_ACTION_COPY_PATH: c_int = 16;
pub const TAB_ACTION_PREVIEW_UPDATES: c_int = 17;
pub const TAB_ACTION_RELOAD: c_int = 18;
pub const TAB_ACTION_COMPARE_SAVED: c_int = 19;
pub const TAB_ACTION_COMPARE_HEAD: c_int = 20;
pub const TAB_ACTION_COMPARE_SELECT: c_int = 21;
pub const TAB_ACTION_COMPARE_WITH: c_int = 22;
pub const TAB_ACTION_PAGE_EXTRA: c_int = 23;

pub const CASE_LOWER: c_int = 0;
pub const CASE_UPPER: c_int = 1;
pub const CASE_TOGGLE: c_int = 2;
pub const CASE_CAPITALIZE: c_int = 3;

/// A tab's fields, read (None for NULL)
pub fn tab_ref<'a>(tab: *const EditorTab) -> Option<&'a EditorTab> {
    // SAFETY: NULL or a live editor tab, which outlives the calls of its
    // widgets' handlers (AppData and EditorTab stay raw until step 6)
    unsafe { tab.as_ref() }
}

/// The application's fields, to change (None for NULL)
pub fn app_mut<'a>(app: *mut AppData) -> Option<&'a mut AppData> {
    // SAFETY: NULL or the application's data, changed on the GTK thread
    // only (AppData stays raw until step 6)
    unsafe { app.as_mut() }
}

/// The application's fields, read (None for NULL)
pub fn app_ref<'a>(app: *const AppData) -> Option<&'a AppData> {
    // SAFETY: NULL or the application's data, alive while its widgets are
    unsafe { app.as_ref() }
}

/// The name of a tab (its file's base name, a buffer's name)
pub fn tab_name(tab: *const EditorTab) -> Option<Vec<u8>> {
    // SAFETY: NULL or a live editor tab, its name NULL or a C string
    unsafe { tab.as_ref().filter(|t| !t.name.is_null()).map(|t| CStr::from_ptr(t.name).to_bytes().to_vec()) }
}

/// The application of a tab (NULL for a NULL tab)
pub fn tab_app(tab: *const EditorTab) -> *mut AppData {
    // SAFETY: NULL or a live editor tab
    unsafe { tab.as_ref().map_or(std::ptr::null_mut(), |t| t.app) }
}

/// The path of a tab's file (None for a NULL tab or a buffer without one)
pub fn tab_path(tab: *const EditorTab) -> Option<Vec<u8>> {
    // SAFETY: NULL or a live editor tab, its path NULL or a C string
    unsafe { tab.as_ref().filter(|t| !t.path.is_null()).map(|t| CStr::from_ptr(t.path).to_bytes().to_vec()) }
}

/// The path of a tab's file, else its name (a buffer's)
pub fn tab_path_or_name(tab: *const EditorTab) -> Option<Vec<u8>> {
    // SAFETY: NULL or a live editor tab, its path and name NULL or C strings
    unsafe {
        let t = tab.as_ref()?;
        let s = if t.path.is_null() { t.name } else { t.path };
        (!s.is_null()).then(|| CStr::from_ptr(s).to_bytes().to_vec())
    }
}

/// The text buffer of a tab
pub fn tab_buffer(tab: *const EditorTab) -> Option<gtk4::TextBuffer> {
    // SAFETY: NULL or a live editor tab, its buffer NULL or a live buffer
    unsafe { tab.as_ref().filter(|t| !t.buffer.is_null()).map(|t| from_glib_none(t.buffer)) }
}

/// A widget of a tab, referenced without sinking it (a page not added yet
/// is floating: from_glib_none() would sink it, and the drop free it)
pub fn widget_of<T: gtk4::glib::object::ObjectType>(w: *mut gtk4::ffi::GtkWidget) -> Option<T>
where T: gtk4::glib::translate::FromGlibPtrBorrow<*mut T::GlibType> {
    // SAFETY: NULL or a live widget of type T (the tab's fields are)
    unsafe { (!w.is_null()).then(|| from_glib_borrow::<_, T>(w.cast::<T::GlibType>()).clone()) }
}

/// The text view of a tab
pub fn tab_view(tab: *const EditorTab) -> Option<gtk4::TextView> {
    widget_of(tab_ref(tab)?.view)
}

/// The editor tabs of a GList of tabs (a workspace's editors), in order
pub fn list_tabs(mut l: *mut gtk4::glib::ffi::GList) -> Vec<*mut EditorTab> {
    let mut v = Vec::new();
    // SAFETY: NULL or a GList of live tabs of the application
    unsafe {
        while !l.is_null() {
            v.push((*l).data.cast::<EditorTab>());
            l = (*l).next;
        }
    }
    v
}

/// The editor tabs of the application, in app->editors order (none for NULL)
pub fn app_tabs(app: *const AppData) -> Vec<*mut EditorTab> {
    app_ref(app).map_or_else(Vec::new, |a| list_tabs(a.editors))
}

/// The minimap of a tab (None without one)
pub fn tab_minimap(tab: *const EditorTab) -> Option<gtk4::Widget> {
    widget_of(tab_ref(tab)?.minimap)
}

/// The container of a tab (its page's widget; None without one)
pub fn tab_container(tab: *const EditorTab) -> Option<gtk4::Widget> {
    widget_of(tab_ref(tab)?.container)
}

/// Whether tab is one of the application's open tabs
pub fn tab_alive(app: *const AppData, tab: *const EditorTab) -> bool {
    !tab.is_null() && app_tabs(app).iter().any(|&t| std::ptr::eq(t, tab))
}

/// Whether tab is open in the current workspace or another one
pub fn tab_open_anywhere(app: *const AppData, tab: *const EditorTab) -> bool {
    let Some(a) = app_ref(app) else { return false };
    let listed = |l| list_tabs(l).iter().any(|&t| std::ptr::eq(t, tab));
    listed(a.editors)
        || (0..a.num_workspaces.get()).any(|i| i != a.current_ws.get() && listed(a.workspaces[i as usize].editors))
}

/// The window of the application app (None: none)
pub fn app_window(app: *const AppData) -> Option<gtk4::Window> {
    let a = app_ref(app)?;
    // SAFETY: the application's window is NULL or a live GtkWindow
    unsafe { crate::widgets::dialog::window_of(a.window).map(|w| (*w).clone()) }
}

/// The application's current folder (app->base_dir; None: none)
pub fn app_base_dir(app: *const AppData) -> Option<Vec<u8>> {
    let a = app_ref(app).filter(|a| !a.base_dir.is_null())?;
    // SAFETY: base_dir is a C string of the application
    Some(unsafe { CStr::from_ptr(a.base_dir) }.to_bytes().to_vec())
}

/// A tab's fields, to change (None for NULL)
pub fn tab_mut<'a>(tab: *mut EditorTab) -> Option<&'a mut EditorTab> {
    // SAFETY: NULL or a live editor tab, changed on the GTK thread only
    // (AppData and EditorTab stay raw until step 6)
    unsafe { tab.as_mut() }
}

/// The scrolled window of a tab's view (None without one)
pub fn tab_scroll(tab: *const EditorTab) -> Option<gtk4::ScrolledWindow> {
    widget_of(tab_ref(tab)?.scroll)
}

/// The final line break of a tab's file ("" for none or a NULL tab)
pub fn tab_final_break(tab: *const EditorTab) -> Vec<u8> {
    // SAFETY: NULL or a live editor tab, its final_break NULL or a static
    // C string
    unsafe {
        tab.as_ref()
           .filter(|t| !t.final_break.is_null())
           .map_or(Vec::new(), |t| CStr::from_ptr(t.final_break).to_bytes().to_vec())
    }
}
