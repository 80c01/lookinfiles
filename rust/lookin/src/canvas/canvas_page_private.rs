//! What the files of the Canvas page share (src/canvas/canvas_page_private.h,
//! src/canvas/canvas_item.h and the types of the headers they include): the
//! page's structure, a block's, the style and callback structures, field
//! for field. The Rust files of the page call each other directly; the
//! functions of the files still in C are in capi.rs.

use crate::canvas::canvas_doc::CanvasBlock;
use crate::core::app_types::AppData;
use crate::glib::{GArray, GPtrArray, Gboolean};
use gtk4::ffi::{GtkTextBuffer, GtkWidget};
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CStr};

pub const TRUE: Gboolean = 1;
pub const FALSE: Gboolean = 0;

// canvas_doc.h: CanvasBlockKind
pub const CANVAS_BLOCK_TEXT: c_int = 0;
pub const CANVAS_BLOCK_IMAGE: c_int = 1;
pub const CANVAS_BLOCK_SHAPE: c_int = 2;
pub const CANVAS_BLOCK_TABLE: c_int = 3;

// CanvasStyle
pub const CANVAS_STYLE_BOLD: c_uint = 1 << 0;
pub const CANVAS_STYLE_ITALIC: c_uint = 1 << 1;
pub const CANVAS_STYLE_UNDERLINE: c_uint = 1 << 2;
pub const CANVAS_STYLE_STRIKE: c_uint = 1 << 3;
pub const CANVAS_STYLE_CODE: c_uint = 1 << 4;
pub const CANVAS_STYLE_HEADING: c_uint = 1 << 5;
pub const CANVAS_STYLE_SUBHEADING: c_uint = 1 << 6;
pub const CANVAS_STYLE_HIGHLIGHT: c_uint = 1 << 7;
pub const CANVAS_STYLE_SERIF: c_uint = 1 << 8;
pub const CANVAS_STYLE_MONO: c_uint = 1 << 9;
pub const CANVAS_STYLE_SMALL: c_uint = 1 << 10;
pub const CANVAS_STYLE_LARGE: c_uint = 1 << 11;
pub const CANVAS_STYLE_MUTED: c_uint = 1 << 12;
pub const CANVAS_STYLE_ACCENT: c_uint = 1 << 13;
pub const CANVAS_STYLE_DANGER: c_uint = 1 << 14;
pub const CANVAS_STYLE_SUCCESS: c_uint = 1 << 15;
pub const CANVAS_STYLE_WARNING: c_uint = 1 << 16;

// CanvasShapeType
pub const CANVAS_SHAPE_RECT: c_int = 0;
pub const CANVAS_SHAPE_ROUND_RECT: c_int = 1;
pub const CANVAS_SHAPE_ELLIPSE: c_int = 2;
pub const CANVAS_SHAPE_DIAMOND: c_int = 3;
pub const CANVAS_SHAPE_LINE: c_int = 4;
pub const CANVAS_SHAPE_ARROW: c_int = 5;
pub const CANVAS_SHAPE_FREEHAND: c_int = 6;

// CanvasFillStyle
pub const CANVAS_FILL_NONE: c_int = 0;
pub const CANVAS_FILL_SOLID: c_int = 1;
pub const CANVAS_FILL_SKETCH: c_int = 2;

pub const CANVAS_PAGE_FILE: &CStr = c"page.xml";
pub const CANVAS_MEDIA_DIR: &CStr = c"media";
pub const CANVAS_EXT: &CStr = c".canvas";

// canvas_geometry.h
pub const CANVAS_DEFAULT_GRID: c_int = 16;
pub const CANVAS_LINE_PAD: c_int = 16;
pub const CANVAS_LINE_HANDLE: c_int = 8;
pub const CANVAS_LINE_MID_MIN: c_int = 4 * CANVAS_LINE_HANDLE;
// CanvasAlignOp
pub const CANVAS_ALIGN_LEFT: c_int = 0;
pub const CANVAS_ALIGN_CENTER_H: c_int = 1;
pub const CANVAS_ALIGN_RIGHT: c_int = 2;
pub const CANVAS_ALIGN_TOP: c_int = 3;
pub const CANVAS_ALIGN_MIDDLE_V: c_int = 4;
pub const CANVAS_ALIGN_BOTTOM: c_int = 5;
pub const CANVAS_DISTRIBUTE_H: c_int = 6;
pub const CANVAS_DISTRIBUTE_V: c_int = 7;
// CanvasOutline
pub const CANVAS_OUTLINE_RECT: c_int = 0;
pub const CANVAS_OUTLINE_ELLIPSE: c_int = 1;
pub const CANVAS_OUTLINE_DIAMOND: c_int = 2;

// canvas_item.h
pub const ITEM_KEY: &CStr = c"canvas-item";
pub const MIN_TEXT_WIDTH: c_int = 80;
pub const MIN_IMAGE_SIZE: c_int = 24;
pub const MIN_SHAPE_SIZE: c_int = 16;
pub const CANVAS_SELECTED_CLASS: &CStr = c"canvas-selected";

// canvas_page_private.h
pub const CANVAS_PAGE_KEY: &CStr = c"canvas-page";
pub const CANVAS_NEW_OFFSET: c_int = 24;

// canvas_toolbar.h: CanvasTool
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

// canvas_text.h: CanvasPreset
pub type CanvasPreset = c_int;
pub const CANVAS_PRESET_H1: CanvasPreset = 0;
pub const CANVAS_PRESET_H2: CanvasPreset = 1;
pub const CANVAS_PRESET_BODY: CanvasPreset = 2;
pub const CANVAS_PRESET_QUOTE: CanvasPreset = 3;
pub const CANVAS_TEXT_STYLE_COUNT: usize = 17;

// canvas_table.h: CanvasTableAction
pub type CanvasTableAction = c_int;
pub const CANVAS_TABLE_ROW_ABOVE: CanvasTableAction = 0;
pub const CANVAS_TABLE_ROW_BELOW: CanvasTableAction = 1;
pub const CANVAS_TABLE_ROW_DELETE: CanvasTableAction = 2;
pub const CANVAS_TABLE_COL_LEFT: CanvasTableAction = 3;
pub const CANVAS_TABLE_COL_RIGHT: CanvasTableAction = 4;
pub const CANVAS_TABLE_COL_DELETE: CanvasTableAction = 5;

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

/// CanvasShapeStyle (canvas_props.h)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CanvasShapeStyle {
    pub stroke_color: *const c_char, // palette role name (static)
    pub fill: c_int,
    pub stroke_width: c_int,
    pub rough: Gboolean,
}

/// CanvasPropsCallbacks (canvas_props.h)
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

/// CanvasPropsSelection (canvas_props.h)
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

/// CanvasToolbarCallbacks (canvas_toolbar.h)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CanvasToolbarCallbacks {
    pub on_tool: Option<unsafe extern "C" fn(CanvasTool, *mut c_void)>,
    pub on_toggle_grid: Option<unsafe extern "C" fn(Gboolean, *mut c_void)>,
    pub on_export: Option<unsafe extern "C" fn(Gboolean, *mut c_void)>,
}

/// CanvasFormatBarCallbacks (canvas_format_bar.h)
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
pub type CanvasTableChangeNotify = Option<unsafe extern "C" fn(*mut CanvasBlock, *mut c_void)>;
pub type CanvasItemNotify = Option<unsafe extern "C" fn(*mut CanvasPage)>;
pub type CanvasNewPictureFunc =
    Option<unsafe extern "C" fn(*mut CanvasPage, *const c_char, c_int, c_int, c_int, c_int)>;

/// CanvasItem (canvas_item.h): field for field
#[repr(C)]
pub struct CanvasItem {
    pub page: *mut CanvasPage,
    pub kind: c_int,
    pub id: c_int,
    pub start_id: c_int,
    pub end_id: c_int,
    pub locked: Gboolean,
    pub group: c_int,
    pub frame: *mut GtkWidget,
    pub content: *mut GtkWidget,
    pub buffer: *mut GtkTextBuffer,
    pub src: *mut c_char,
    pub crop_x: f64,
    pub crop_y: f64,
    pub crop_w: f64,
    pub crop_h: f64,
    // Shape
    pub shape_type: c_int,
    pub stroke_color: *mut c_char,
    pub fill_style: c_int,
    pub stroke_width: c_int,
    pub rough: Gboolean,
    pub points: *mut GArray,
    pub active_point: c_int,
    pub label: *mut GtkWidget,
    // Table
    pub table_block: *mut CanvasBlock,
    pub x: c_int,
    pub y: c_int,
    pub w: c_int,
    pub h: c_int,
    pub angle: f64,
    pub aspect: f64,
    pub pending: c_uint,
    pub insert_styles: c_uint,
}

/// CanvasPage (canvas_page_private.h): field for field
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
