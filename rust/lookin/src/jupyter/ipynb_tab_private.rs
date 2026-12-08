//! What the files of the Jupyter notebook tab share (src/jupyter/ipynb_tab_private.h):
//! the tab's structure, the run states, and the functions of the files still
//! in C. The Rust files of the tab call each other directly.

use crate::core::app_types::AppData;
use crate::glib::{GPtrArray, Gboolean};
use gtk4::ffi::GtkWidget;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_uint, c_ulong, c_void, CStr};

/// IpynbRunState
pub type IpynbRunState = std::ffi::c_int;
pub const IPYNB_RUN_NONE: IpynbRunState = 0;
pub const IPYNB_RUN_WAITING: IpynbRunState = 1;
pub const IPYNB_RUN_RUNNING: IpynbRunState = 2;
pub const IPYNB_RUN_OK: IpynbRunState = 3;
pub const IPYNB_RUN_ERROR: IpynbRunState = 4;

/// IpynbCellType
pub const IPYNB_CELL_CODE: std::ffi::c_int = 0;
pub const IPYNB_CELL_MARKDOWN: std::ffi::c_int = 1;
pub const IPYNB_CELL_RAW: std::ffi::c_int = 2;

/// IpynbCellFlag
pub const IPYNB_FLAG_HEADING_COLLAPSED: std::ffi::c_int = 0;
pub const IPYNB_FLAG_OUTPUTS_HIDDEN: std::ffi::c_int = 1;
pub const IPYNB_FLAG_SOURCE_HIDDEN: std::ffi::c_int = 2;

/// Of the name in the tab label
pub const IPYNB_TAB_MAX_CHARS: c_uint = 24;

/// IpynbTab (ipynb_tab_private.h): field for field
#[repr(C)]
pub struct IpynbTab {
    pub app: *mut AppData,
    pub root: *mut GtkWidget,
    pub tab_label: *mut GtkWidget,
    pub label_text: *mut GtkWidget,
    pub cells_box: *mut GtkWidget,
    pub scroll: *mut GtkWidget,
    pub info: *mut GtkWidget,
    pub status: *mut GtkWidget,
    pub undo_button: *mut GtkWidget,
    pub views: *mut GPtrArray,
    pub running: *mut gl::GHashTable,
    pub editing: *mut gl::GHashTable,
    pub doc: *mut c_void, // IpynbDoc
    pub path: *mut c_char,
    pub name: *mut c_char,
    pub dir: *mut c_char,
    pub deleted: *mut GPtrArray,
    pub deleted_at: c_uint,
    pub deleted_merged: c_uint,
    pub current: c_uint,
    pub anchor: c_uint,
    pub extending: Gboolean,
    pub save_source: c_uint,
    pub rebuild_source: c_uint,
    pub focus_after: c_uint,
    pub scroll_keep: f64,
    pub scroll_clock: *mut c_void,
    pub scroll_handler: c_ulong,
    pub scroll_layouts: c_uint,
    pub scroll_upper: f64,
    pub dirty: Gboolean,
    pub building: Gboolean,
    pub closed: Gboolean,

    pub kernel: *mut c_void, // IpynbKernel
    pub kernel_host: *mut c_char,
    pub kernel_python: *mut c_char,
    pub kernel_env: *mut c_char,
    pub kernel_error: *mut c_char,
    pub kernel_details: *mut c_char,
    pub kernel_button: *mut GtkWidget,
    pub kernel_state: *mut GtkWidget,
    pub kernel_menu: *mut GtkWidget,
    pub list_cancel: *mut c_void,
    pub interrupt_button: *mut GtkWidget,
    pub restart_button: *mut GtkWidget,
    pub input_row: *mut GtkWidget,
    pub input_prompt: *mut GtkWidget,
    pub input_entry: *mut GtkWidget,
    pub input_password: *mut GtkWidget,
    pub clear_wait: c_uint,
    pub stale: *mut gl::GHashTable,
    pub refresh_source: c_uint,
    pub timings: *mut gl::GHashTable,
    pub timing_source: c_uint,

    pub complete: *mut c_void,

    pub tagbar: *mut c_void,
    pub chord_k: Gboolean,
}

/// The view of the cell at index (t->views), not checked
pub unsafe fn view_index(t: *const IpynbTab, index: c_uint) -> *mut GtkWidget {
    *(*(*t).views).pdata.add(index as usize) as *mut GtkWidget
}

pub unsafe fn n_views(t: *const IpynbTab) -> c_uint {
    (*(*t).views).len
}

/// g_signal_connect() of a handler of any signature
pub unsafe fn connect<F: Copy>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) -> c_ulong {
    assert!(std::mem::size_of::<F>() == std::mem::size_of::<unsafe extern "C" fn()>());
    let h = std::mem::transmute_copy::<F, unsafe extern "C" fn()>(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(h), data, None, 0)
}

/// g_signal_connect_swapped()
pub unsafe fn connect_swapped<F: Copy>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) -> c_ulong {
    assert!(std::mem::size_of::<F>() == std::mem::size_of::<unsafe extern "C" fn()>());
    let h = std::mem::transmute_copy::<F, unsafe extern "C" fn()>(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(h), data, None, gobject::G_CONNECT_SWAPPED)
}

/// G_TYPE_CHECK_INSTANCE_TYPE()
pub unsafe fn is_a(object: *mut c_void, gtype: gl::GType) -> bool {
    !object.is_null() && gobject::g_type_check_instance_is_a(object.cast(), gtype) != 0
}

pub unsafe fn get_data(object: *mut c_void, key: &CStr) -> *mut c_void {
    gobject::g_object_get_data(object.cast(), key.as_ptr())
}

pub unsafe fn set_data(object: *mut c_void, key: &CStr, data: *mut c_void) {
    gobject::g_object_set_data(object.cast(), key.as_ptr(), data);
}

// The files of the tab still in C
extern "C" {
    // ipynb_tab.c
    pub fn ipynb_tab_of(root: *mut GtkWidget) -> *mut IpynbTab;
    pub fn ipynb_tab_find(app: *mut AppData, path: *const c_char) -> *mut IpynbTab;
    pub fn ipynb_tab_set_status(t: *mut IpynbTab, text: *const c_char, error: Gboolean);
    pub fn ipynb_tab_update_info(t: *mut IpynbTab);
    pub fn ipynb_tab_focus_cell(t: *mut IpynbTab, index: c_uint);
    pub fn ipynb_tab_track_focus(t: *mut IpynbTab, widget: *mut GtkWidget, index: c_uint);
    pub fn ipynb_tab_insert_cell(t: *mut IpynbTab, at: c_uint, kind: std::ffi::c_int);
    pub fn ipynb_tab_refresh_cell(t: *mut IpynbTab, index: c_uint);
    pub fn ipynb_tab_refresh_time(t: *mut IpynbTab, index: c_uint);
    pub fn ipynb_tab_render_cell(t: *mut IpynbTab, index: c_uint);
    pub fn ipynb_tab_rebuild_cells(t: *mut IpynbTab);
    pub fn ipynb_tab_queue_rebuild(t: *mut IpynbTab, focus: c_uint);

    // ipynb_save.c
    pub fn ipynb_tab_mark_changed(t: *mut IpynbTab);
    pub fn ipynb_tab_save_now(t: *mut IpynbTab);
    pub fn ipynb_save_as(t: *mut IpynbTab) -> Gboolean;

    // ipynb_run.c
    pub fn ipynb_run_bar(t: *mut IpynbTab, bar: *mut GtkWidget) -> *mut GtkWidget;
    pub fn ipynb_run_range(t: *mut IpynbTab, index: c_uint);
    pub fn ipynb_run_from(t: *mut IpynbTab, index: c_uint);

    // ipynb_tagbar.c
    pub fn ipynb_tagbar_toggle(t: *mut IpynbTab);

    // ipynb_select.c
    pub fn ipynb_select_count_at(t: *mut IpynbTab, index: c_uint) -> c_uint;
    pub fn ipynb_select_clear(t: *mut IpynbTab);
    pub fn ipynb_select_move(t: *mut IpynbTab, index: c_uint, by: std::ffi::c_int);
    pub fn ipynb_select_delete(t: *mut IpynbTab, index: c_uint);
    pub fn ipynb_select_undo_delete(t: *mut IpynbTab);
    pub fn ipynb_select_copy(t: *mut IpynbTab, index: c_uint);
    pub fn ipynb_select_cut(t: *mut IpynbTab, index: c_uint);
    pub fn ipynb_select_paste(t: *mut IpynbTab, index: c_uint);
    pub fn ipynb_select_merge(t: *mut IpynbTab, index: c_uint);
}
