//! What the files of the Canvas page share (canvas/canvas_page_private.rs,
//! canvas/canvas_item.rs and the types of the headers they include): the
//! page's structure, a block's, the style and callback structures, field
//! for field. The page is Rust data shared through an Rc (its root owns
//! it), each block an Rc<RefCell> owned by its frame.

#![forbid(unsafe_code)]

use crate::core::app_types::AppData;
use crate::glib::Gboolean;
use gtk4 as gtk;
use gtk4::glib;
use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::{c_int, c_uint};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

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
pub const MIN_TEXT_WIDTH: c_int = 80;
pub const MIN_IMAGE_SIZE: c_int = 24;
pub const MIN_SHAPE_SIZE: c_int = 16;

/// Class of the blocks selected with others (canvas_page.c)
pub const CANVAS_SELECTED_CLASS: &str = "canvas-selected";

// canvas_page_private.rs
pub const CANVAS_NEW_OFFSET: c_int = 24;

// canvas_toolbar.rs: CanvasTool
pub use crate::canvas::canvas_toolbar::{CanvasTool, CanvasToolbar, CanvasToolbarCallbacks, CANVAS_TOOL_ARROW,
                                        CANVAS_TOOL_COUNT, CANVAS_TOOL_DIAMOND, CANVAS_TOOL_ELLIPSE,
                                        CANVAS_TOOL_ERASER, CANVAS_TOOL_LINE, CANVAS_TOOL_PENCIL, CANVAS_TOOL_RECT,
                                        CANVAS_TOOL_SELECT, CANVAS_TOOL_TABLE, CANVAS_TOOL_TEXT};

// canvas_text.rs: CanvasPreset
pub type CanvasPreset = c_int;
pub use crate::canvas::canvas_text::{CANVAS_PRESET_BODY, CANVAS_PRESET_H1, CANVAS_PRESET_H2,
                                     CANVAS_PRESET_QUOTE, CANVAS_TEXT_STYLE_COUNT};

// canvas_table.rs: CanvasTableAction
pub type CanvasTableAction = c_int;
pub use crate::canvas::canvas_table::{CANVAS_TABLE_COL_DELETE, CANVAS_TABLE_COL_LEFT, CANVAS_TABLE_COL_RIGHT,
                                      CANVAS_TABLE_ROW_ABOVE, CANVAS_TABLE_ROW_BELOW,
                                      CANVAS_TABLE_ROW_DELETE};

// The page's parts
pub use crate::canvas::canvas_props::{CanvasProps, CanvasPropsCallbacks, CanvasPropsSelection, CanvasShapeStyle};
pub use crate::canvas::canvas_format_bar::CanvasFormatBar;
pub use crate::canvas::canvas_table_bar::CanvasTableBar;
pub use crate::canvas::canvas_history::CanvasHistory;
pub use crate::canvas::canvas_viewport::CanvasViewport;

pub use crate::canvas::canvas_format_bar::CanvasFormatBarCallbacks;

pub use crate::canvas::canvas_table_bar::CanvasTableBarAction;
/// What a block calls when its content changes (the page's handler)
pub type CanvasItemNotify = Option<Rc<dyn Fn()>>;

/// A block of the page, shared by its frame (which owns it: see
/// canvas_item_attach()) and the code at work on it
pub type CanvasItemRef = Rc<RefCell<CanvasItem>>;

/// A block on the page (canvas_item.rs): owned by its frame, dropped with it
pub struct CanvasItem {
    /// The page (none for the blocks of a preview)
    pub page: Weak<CanvasPage>,
    pub kind: c_int,
    pub id: c_int,
    pub start_id: c_int,
    pub end_id: c_int,
    pub locked: Gboolean,
    pub group: c_int,
    /// The frame, owner of the item (weak: a reference would be a cycle)
    pub frame: glib::WeakRef<gtk::Widget>,
    pub content: Option<gtk::Widget>,
    pub buffer: Option<gtk::TextBuffer>,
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
    pub label: Option<gtk::TextView>,
    pub x: c_int,
    pub y: c_int,
    pub w: c_int,
    pub h: c_int,
    pub angle: f64,
    pub aspect: f64,
    pub pending: c_uint,
    pub insert_styles: c_uint,
    /// The note's directory, where a picture is read
    pub dir: Option<PathBuf>,
    /// Called when the block's content changes
    pub on_change: CanvasItemNotify,
}

impl CanvasItem {
    /// An item of no widget yet
    pub fn new(page: Weak<CanvasPage>, kind: c_int) -> Self {
        CanvasItem { page, kind, id: 0, start_id: 0, end_id: 0, locked: FALSE, group: 0, frame: glib::WeakRef::new(),
                     content: None, buffer: None, src: String::new(), crop_x: 0.0, crop_y: 0.0,
                     crop_w: 0.0, crop_h: 0.0, shape_type: 0, stroke_color: String::new(), fill_style: 0,
                     stroke_width: 0, rough: FALSE, points: Vec::new(), active_point: -1, label: None, x: 0, y: 0,
                     w: 0, h: 0, angle: 0.0, aspect: 0.0, pending: 0, insert_styles: 0, dir: None, on_change: None }
    }

    /// Its frame (None before it has one, or once it is gone)
    pub fn frame_widget(&self) -> Option<gtk::Widget> {
        self.frame.upgrade()
    }

    /// Its content: text view, drawing area or table (None: not yet)
    pub fn content_widget(&self) -> Option<gtk::Widget> {
        self.content.clone()
    }

    /// Its frame is w
    pub fn is_frame(&self, w: &gtk::Widget) -> bool {
        self.frame.upgrade().as_ref() == Some(w)
    }
}

/// The widgets of a Canvas page, made once (canvas_view.rs)
pub struct CanvasPageUi {
    /// The page root (weak: it holds the page)
    pub root: glib::WeakRef<gtk::Widget>,
    pub title: gtk::Label,
    pub tab_label: gtk::Widget,
    pub tab_text: gtk::Label,
    pub toolbar: CanvasToolbar,
    pub props: CanvasProps,
    pub format_bar: CanvasFormatBar,
    pub table_bar: CanvasTableBar,
    pub rotate: CanvasRotateState,
    pub viewport: CanvasViewport,
    pub zoom_button: gtk::Button,
    pub surface: gtk::Fixed,
}

/// The rotate handle of a page (canvas_rotate.rs)
pub struct CanvasRotateState {
    /// On the surface while shown
    pub handle: gtk::Box,
    /// The frame of the shape
    pub target: glib::WeakRef<gtk::Widget>,
    pub tick: RefCell<Option<gtk::TickCallbackId>>,
    pub idle_hide: RefCell<Option<glib::SourceId>>,
}

/// The drag under way on the page (canvas_drag.rs)
#[derive(Default)]
pub struct CanvasDrag {
    /// The shape being drawn
    pub draw_item: Option<CanvasItemRef>,
    pub draw_x0: f64,
    pub draw_y0: f64,
    pub erasing: bool,
    /// The block moved, resized or turned, or the line whose point moves
    pub item: Option<CanvasItemRef>,
    pub resize: bool,
    pub sx: c_int,
    pub sy: c_int,
    pub rotate: bool,
    pub angle: f64,
    pub x: c_int,
    pub y: c_int,
    pub w: c_int,
    pub h: c_int,
    /// The page state at the press, for the undo history
    pub before: Option<String>,
    pub group: Vec<CanvasItemRef>,
    pub starts: Vec<crate::canvas::canvas_geometry::CanvasRect>,
    pub point: c_int,
    pub points: Option<Vec<crate::canvas::canvas_doc::CanvasPoint>>,
    pub point_added: bool,
    pub press_taken: bool,
    pub band_pending: bool,
    pub band_extend: bool,
    pub band: Option<gtk::Widget>,
    pub band_x0: f64,
    pub band_y0: f64,
    pub band_x1: f64,
    pub band_y1: f64,
}

/// The state of a Canvas page, shared by its root (which owns it) and its
/// handlers (which hold it weakly)
pub struct CanvasPage {
    pub app: *mut AppData,
    /// The page itself, for its handlers
    pub this: Weak<CanvasPage>,
    /// The widgets (none for a page made without them)
    pub ui: OnceCell<CanvasPageUi>,
    /// The note's folder (None before a note is loaded)
    pub dir: RefCell<Option<PathBuf>>,
    pub snap_grid: Cell<bool>,
    pub save_source: RefCell<Option<glib::SourceId>>,
    pub generation: Cell<c_uint>,
    pub dirty: Cell<bool>,
    pub loading: Cell<bool>,
    pub closed: Cell<bool>,
    pub tool: Cell<CanvasTool>,
    pub style: Cell<CanvasShapeStyle>,
    pub drag: RefCell<CanvasDrag>,
    /// The frames of the blocks selected with others
    pub selection: RefCell<Vec<gtk::Widget>>,
    pub history: RefCell<CanvasHistory>,
    pub last_focus: glib::WeakRef<gtk::Widget>,
    pub focus_watched: Cell<bool>,
    pub pointer_in: Cell<bool>,
    pub pointer_x: Cell<f64>,
    pub pointer_y: Cell<f64>,
}

impl CanvasPage {
    /// Its widgets (a page of canvas_view.rs has them)
    pub fn ui(&self) -> &CanvasPageUi {
        self.ui.get().expect("a Canvas page with its widgets")
    }

    pub fn surface(&self) -> &gtk::Fixed {
        &self.ui().surface
    }

    /// The page root, while it lives
    pub fn root(&self) -> Option<gtk::Widget> {
        self.ui().root.upgrade()
    }

    /// The note's folder
    pub fn dir(&self) -> Option<PathBuf> {
        self.dir.borrow().clone()
    }

    pub fn has_dir(&self) -> bool {
        self.dir.borrow().is_some()
    }
}
