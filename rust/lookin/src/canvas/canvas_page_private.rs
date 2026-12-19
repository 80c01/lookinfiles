//! What the files of the Canvas page share (canvas/canvas_page_private.rs,
//! canvas/canvas_item.rs and the types of the headers they include): the
//! page's structure, a block's, the style and callback structures, field
//! for field. The Rust files of the page call each other directly; the
//! functions of the files still in C are in capi.rs.

use crate::core::app_types::AppData;
use crate::glib::{GArray, GPtrArray, Gboolean};
use gtk4::ffi::GtkWidget;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CStr};

pub const TRUE: Gboolean = 1;
pub const FALSE: Gboolean = 0;

// canvas_doc.rs: CanvasBlockKind
pub use crate::canvas::canvas_doc::{CANVAS_BLOCK_IMAGE, CANVAS_BLOCK_SHAPE, CANVAS_BLOCK_TABLE,
                                    CANVAS_BLOCK_TEXT};

// CanvasStyle
pub use crate::canvas::canvas_doc::{CANVAS_STYLE_ACCENT, CANVAS_STYLE_BOLD, CANVAS_STYLE_CODE,
                                    CANVAS_STYLE_DANGER, CANVAS_STYLE_HEADING, CANVAS_STYLE_HIGHLIGHT,
                                    CANVAS_STYLE_ITALIC, CANVAS_STYLE_LARGE, CANVAS_STYLE_MONO,
                                    CANVAS_STYLE_MUTED, CANVAS_STYLE_SERIF, CANVAS_STYLE_SMALL,
                                    CANVAS_STYLE_STRIKE, CANVAS_STYLE_SUBHEADING, CANVAS_STYLE_SUCCESS,
                                    CANVAS_STYLE_UNDERLINE, CANVAS_STYLE_WARNING};

// CanvasShapeType
pub use crate::canvas::canvas_doc::{CANVAS_SHAPE_ARROW, CANVAS_SHAPE_DIAMOND, CANVAS_SHAPE_ELLIPSE,
                                    CANVAS_SHAPE_FREEHAND, CANVAS_SHAPE_LINE, CANVAS_SHAPE_RECT,
                                    CANVAS_SHAPE_ROUND_RECT};

// CanvasFillStyle
pub use crate::canvas::canvas_doc::{CANVAS_FILL_NONE, CANVAS_FILL_SKETCH, CANVAS_FILL_SOLID};

pub use crate::canvas::canvas_doc::{CANVAS_EXT, CANVAS_MEDIA_DIR, CANVAS_PAGE_FILE};

// canvas_geometry.rs
pub use crate::canvas::canvas_geometry::{CANVAS_DEFAULT_GRID, CANVAS_LINE_HANDLE, CANVAS_LINE_MID_MIN,
                                         CANVAS_LINE_PAD};
// CanvasAlignOp
pub use crate::canvas::canvas_geometry::{CANVAS_ALIGN_BOTTOM, CANVAS_ALIGN_CENTER_H, CANVAS_ALIGN_LEFT,
                                         CANVAS_ALIGN_MIDDLE_V, CANVAS_ALIGN_RIGHT, CANVAS_ALIGN_TOP,
                                         CANVAS_DISTRIBUTE_H, CANVAS_DISTRIBUTE_V};
// CanvasOutline
pub use crate::canvas::canvas_geometry::{CANVAS_OUTLINE_DIAMOND, CANVAS_OUTLINE_ELLIPSE, CANVAS_OUTLINE_RECT};

// canvas_item.rs
pub const ITEM_KEY: &CStr = c"canvas-item";
pub const MIN_TEXT_WIDTH: c_int = 80;
pub const MIN_IMAGE_SIZE: c_int = 24;
pub const MIN_SHAPE_SIZE: c_int = 16;

/// Class of the blocks selected with others (canvas_page.c)
pub const CANVAS_SELECTED_CLASS: &CStr = c"canvas-selected";

// canvas_page_private.rs
pub const CANVAS_PAGE_KEY: &CStr = c"canvas-page";
pub const CANVAS_NEW_OFFSET: c_int = 24;

// canvas_toolbar.rs: CanvasTool
pub type CanvasTool = c_int;
pub const CANVAS_TOOL_SELECT: CanvasTool = 0;
pub const CANVAS_TOOL_RECT: CanvasTool = 1;
pub const CANVAS_TOOL_DIAMOND: CanvasTool = 2;
pub const CANVAS_TOOL_ELLIPSE: CanvasTool = 3;
pub const CANVAS_TOOL_ARROW: CanvasTool = 4;
pub const CANVAS_TOOL_LINE: CanvasTool = 5;
pub const CANVAS_TOOL_PENCIL: CanvasTool = 6;
pub const CANVAS_TOOL_TEXT: CanvasTool = 7;
pub const CANVAS_TOOL_TABLE: CanvasTool = 8;
pub const CANVAS_TOOL_ERASER: CanvasTool = 9;
pub const CANVAS_TOOL_COUNT: CanvasTool = 10;

// canvas_text.rs: CanvasPreset
pub type CanvasPreset = c_int;
pub use crate::canvas::canvas_text::{CANVAS_PRESET_BODY, CANVAS_PRESET_H1, CANVAS_PRESET_H2,
                                     CANVAS_PRESET_QUOTE, CANVAS_TEXT_STYLE_COUNT};

// canvas_table.rs: CanvasTableAction
pub type CanvasTableAction = c_int;
pub use crate::canvas::canvas_table::{CANVAS_TABLE_COL_DELETE, CANVAS_TABLE_COL_LEFT, CANVAS_TABLE_COL_RIGHT,
                                      CANVAS_TABLE_ROW_ABOVE, CANVAS_TABLE_ROW_BELOW,
                                      CANVAS_TABLE_ROW_DELETE};

/// Opaque structures of the page's parts
#[repr(C)]
pub struct CanvasToolbar {
    _private: [u8; 0],
}
#[repr(C)]
pub struct CanvasProps {
    _private: [u8; 0],
}
#[repr(C)]
pub struct CanvasFormatBar {
    _private: [u8; 0],
}
#[repr(C)]
pub struct CanvasTableBar {
    _private: [u8; 0],
}
#[repr(C)]
pub struct CanvasRotate {
    _private: [u8; 0],
}
pub use crate::canvas::canvas_history::CanvasHistory;
pub use crate::canvas::canvas_viewport::CanvasViewport;

/// CanvasShapeStyle (canvas_props.rs)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CanvasShapeStyle {
    pub stroke_color: *const c_char, // palette role name (static)
    pub fill: c_int,
    pub stroke_width: c_int,
    pub rough: Gboolean,
}

/// CanvasPropsCallbacks (canvas_props.rs)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CanvasPropsCallbacks {
    pub on_shape_style: Option<unsafe extern "C" fn(*const CanvasShapeStyle, *mut c_void)>,
    pub on_align: Option<unsafe extern "C" fn(c_int, *mut c_void)>,
    pub on_order: Option<unsafe extern "C" fn(c_int, *mut c_void)>,
    pub on_lock: Option<unsafe extern "C" fn(*mut c_void)>,
    pub on_group: Option<unsafe extern "C" fn(Gboolean, *mut c_void)>,
    pub on_crop: Option<unsafe extern "C" fn(*mut c_void)>,
}

/// CanvasPropsSelection (canvas_props.rs)
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CanvasPropsSelection {
    pub selected: c_uint,
    pub movable: c_uint,
    pub locked: Gboolean,
    pub groupable: Gboolean,
    pub grouped: Gboolean,
    pub picture: Gboolean,
}

/// CanvasToolbarCallbacks (canvas_toolbar.rs)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CanvasToolbarCallbacks {
    pub on_tool: Option<unsafe extern "C" fn(CanvasTool, *mut c_void)>,
    pub on_toggle_grid: Option<unsafe extern "C" fn(Gboolean, *mut c_void)>,
    pub on_export: Option<unsafe extern "C" fn(Gboolean, *mut c_void)>,
}

/// CanvasFormatBarCallbacks (canvas_format_bar.rs)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CanvasFormatBarCallbacks {
    pub on_style: Option<unsafe extern "C" fn(c_uint, *mut c_void)>,
    pub on_preset: Option<unsafe extern "C" fn(CanvasPreset, *mut c_void)>,
    pub on_list: Option<unsafe extern "C" fn(*const c_char, *mut c_void)>,
    pub on_indent: Option<unsafe extern "C" fn(c_int, *mut c_void)>,
    pub on_checkbox: Option<unsafe extern "C" fn(*mut c_void)>,
    pub on_center: Option<unsafe extern "C" fn(*mut c_void)>,
}

pub type CanvasTableBarAction = Option<unsafe extern "C" fn(CanvasTableAction, *mut c_void)>;
pub type CanvasItemNotify = Option<unsafe extern "C" fn(*mut CanvasPage)>;
pub type CanvasNewPictureFunc =
    Option<unsafe extern "C" fn(*mut CanvasPage, *const c_char, c_int, c_int, c_int, c_int)>;

/// A block on the page (canvas_item.rs): owned by its frame, dropped with it
pub struct CanvasItem {
    pub page: *mut CanvasPage,
    pub kind: c_int,
    pub id: c_int,
    pub start_id: c_int,
    pub end_id: c_int,
    pub locked: Gboolean,
    pub group: c_int,
    /// The frame, owner of the item (not a reference: it would be a cycle)
    pub frame: *mut GtkWidget,
    pub content: *mut GtkWidget,
    pub buffer: Option<gtk4::TextBuffer>,
    pub src: String,
    pub crop_x: f64,
    pub crop_y: f64,
    pub crop_w: f64,
    pub crop_h: f64,
    // Shape
    pub shape_type: c_int,
    pub stroke_color: String,
    pub fill_style: c_int,
    pub stroke_width: c_int,
    pub rough: Gboolean,
    pub points: Vec<crate::canvas::canvas_doc::CanvasPoint>,
    pub active_point: c_int,
    pub label: Option<gtk4::TextView>,
    pub x: c_int,
    pub y: c_int,
    pub w: c_int,
    pub h: c_int,
    pub angle: f64,
    pub aspect: f64,
    pub pending: c_uint,
    pub insert_styles: c_uint,
    /// The note's directory, where a picture is read
    pub dir: Option<std::path::PathBuf>,
    /// Called when the block's content changes
    pub on_change: CanvasItemNotify,
}

impl CanvasItem {
    /// An item of no widget yet
    pub fn new(page: *mut CanvasPage, kind: c_int) -> Self {
        CanvasItem { page, kind, id: 0, start_id: 0, end_id: 0, locked: FALSE, group: 0, frame: std::ptr::null_mut(),
                     content: std::ptr::null_mut(), buffer: None, src: String::new(), crop_x: 0.0, crop_y: 0.0,
                     crop_w: 0.0, crop_h: 0.0, shape_type: 0, stroke_color: String::new(), fill_style: 0,
                     stroke_width: 0, rough: FALSE, points: Vec::new(), active_point: -1, label: None, x: 0, y: 0,
                     w: 0, h: 0, angle: 0.0, aspect: 0.0, pending: 0, insert_styles: 0, dir: None, on_change: None }
    }

    /// Its frame (None before it has one)
    pub fn frame_widget(&self) -> Option<gtk4::Widget> {
        // SAFETY: the frame owns the item: alive while the item is
        (!self.frame.is_null()).then(|| unsafe { gtk4::glib::translate::from_glib_none(self.frame) })
    }

    /// Its content: text view, drawing area or table (None: not yet)
    pub fn content_widget(&self) -> Option<gtk4::Widget> {
        // SAFETY: a child of the frame, which owns the item
        (!self.content.is_null()).then(|| unsafe { gtk4::glib::translate::from_glib_none(self.content) })
    }
}

/// CanvasPage (canvas_page_private.rs): field for field
#[repr(C)]
pub struct CanvasPage {
    pub app: *mut AppData,
    pub dir: *mut c_char,
    pub root: *mut GtkWidget,
    pub title: *mut GtkWidget,
    pub tab_label: *mut GtkWidget,
    pub toolbar: *mut CanvasToolbar,
    pub props: *mut CanvasProps,
    pub format_bar: *mut CanvasFormatBar,
    pub table_bar: *mut CanvasTableBar,
    pub rotate: *mut CanvasRotate,
    pub viewport: *mut CanvasViewport,
    pub zoom_button: *mut GtkWidget,
    pub surface: *mut GtkWidget,
    pub snap_grid: Gboolean,
    pub save_source: c_uint,
    pub generation: c_uint,
    pub dirty: Gboolean,
    pub loading: Gboolean,
    pub closed: Gboolean,
    pub tool: CanvasTool,
    pub style: CanvasShapeStyle,
    pub draw_item: *mut CanvasItem,
    pub draw_x0: f64,
    pub draw_y0: f64,
    pub erasing: Gboolean,
    pub drag_item: *mut CanvasItem,
    pub drag_resize: Gboolean,
    pub drag_sx: c_int,
    pub drag_sy: c_int,
    pub drag_rotate: Gboolean,
    pub drag_angle: f64,
    pub drag_x: c_int,
    pub drag_y: c_int,
    pub drag_w: c_int,
    pub drag_h: c_int,
    pub drag_before: *mut c_char,
    pub drag_group: *mut GPtrArray,
    pub drag_starts: *mut GArray,
    pub drag_point: c_int,
    pub drag_points: *mut GArray,
    pub drag_point_added: Gboolean,
    pub press_taken: Gboolean,
    pub selection: *mut GPtrArray,
    pub band_pending: Gboolean,
    pub band_extend: Gboolean,
    pub band: *mut GtkWidget,
    pub band_x0: f64,
    pub band_y0: f64,
    pub band_x1: f64,
    pub band_y1: f64,
    pub history: *mut CanvasHistory,
    pub last_focus: *mut GtkWidget,
    pub focus_watched: Gboolean,
    pub pointer_in: Gboolean,
    pub pointer_x: f64,
    pub pointer_y: f64,
}

/// The path of a C string (NULL: an empty path)
///
/// # Safety
/// `p` NULL or a C string.
pub unsafe fn c_path(p: *const c_char) -> std::path::PathBuf {
    crate::glib::path_from_bytes(crate::glib::cstr(p).unwrap_or_default())
}

/// The text of a C string (NULL: "")
///
/// # Safety
/// `p` NULL or a C string.
pub unsafe fn c_text(p: *const c_char) -> String {
    String::from_utf8_lossy(crate::glib::cstr(p).unwrap_or_default()).into_owned()
}

/// A g_malloc'd copy of a path (free it with g_free)
pub fn path_dup(p: &std::path::Path) -> *mut c_char {
    crate::glib::strdup(&crate::glib::path_bytes(p))
}

/// The i-th element of a GArray of T, not checked
///
/// # Safety
/// `a` is a GArray of T with more than i elements.
pub unsafe fn index<T>(a: *const GArray, i: c_uint) -> *mut T {
    ((*a).data as *mut T).add(i as usize)
}

/// The i-th pointer of a GPtrArray, not checked
///
/// # Safety
/// `a` has more than i elements.
pub unsafe fn ptr_index<T>(a: *const GPtrArray, i: c_uint) -> *mut T {
    *(*a).pdata.add(i as usize) as *mut T
}

/// g_signal_connect() of a handler of any signature
///
/// # Safety
/// `object` is a GObject with that signal, `handler` of its signature.
pub unsafe fn connect<F: Copy>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) -> c_ulong {
    assert!(std::mem::size_of::<F>() == std::mem::size_of::<unsafe extern "C" fn()>());
    let h = std::mem::transmute_copy::<F, unsafe extern "C" fn()>(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(h), data, None, 0)
}

/// g_signal_connect_swapped()
///
/// # Safety
/// As connect().
pub unsafe fn connect_swapped<F: Copy>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void)
                                       -> c_ulong {
    assert!(std::mem::size_of::<F>() == std::mem::size_of::<unsafe extern "C" fn()>());
    let h = std::mem::transmute_copy::<F, unsafe extern "C" fn()>(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(h), data, None, gobject::G_CONNECT_SWAPPED)
}

/// G_TYPE_CHECK_INSTANCE_TYPE()
///
/// # Safety
/// `p` is NULL or a GTypeInstance.
pub unsafe fn is_a(p: *const c_void, t: gtk4::glib::ffi::GType) -> bool {
    !p.is_null() && gobject::g_type_check_instance_is_a(p as *mut gobject::GTypeInstance, t) != 0
}
