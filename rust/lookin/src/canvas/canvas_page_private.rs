//! What the files of the Canvas page share (canvas/canvas_page_private.rs,
//! canvas/canvas_item.rs and the types of the headers they include): the
//! page's structure, a block's, the style and callback structures, field
//! for field. The page is Rust data shared through an Rc (its root owns
//! it), each block an Rc<RefCell> owned by its frame.

#![forbid(unsafe_code)]

use crate::canvas::canvas_doc::BlockKind;
use crate::canvas::canvas_doc::ShapeFill;
use crate::canvas::canvas_doc::ShapeKind;
use crate::core::app_types::App;
use gtk4 as gtk;
use gtk4::glib;
use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

// canvas_doc.rs: BlockKind

// CanvasStyle
pub use crate::canvas::canvas_doc::CanvasStyles;

// ShapeKind

// CanvasFillStyle

pub use crate::canvas::canvas_doc::{CANVAS_EXT, CANVAS_MEDIA_DIR, CANVAS_PAGE_FILE};

// canvas_geometry.rs
pub use crate::canvas::canvas_geometry::{
    CANVAS_DEFAULT_GRID, CANVAS_LINE_HANDLE, CANVAS_LINE_MID_MIN, CANVAS_LINE_PAD,
};
// CanvasAlignOp
// CanvasOutline

// canvas_item.rs
pub const MIN_TEXT_WIDTH: i32 = 80;
pub const MIN_IMAGE_SIZE: i32 = 24;
pub const MIN_SHAPE_SIZE: i32 = 16;

/// Class of the blocks selected with others (canvas_page.c)
pub const CANVAS_SELECTED_CLASS: &str = "canvas-selected";

// canvas_page_private.rs
pub const CANVAS_NEW_OFFSET: i32 = 24;

// canvas_toolbar.rs: CanvasTool
pub use crate::canvas::canvas_toolbar::{CanvasTool, CanvasToolbar, CanvasToolbarCallbacks};

// The page's parts
pub use crate::canvas::canvas_format_bar::CanvasFormatBar;
pub use crate::canvas::canvas_history::CanvasHistory;
pub use crate::canvas::canvas_props::{CanvasProps, CanvasPropsCallbacks, CanvasPropsSelection, CanvasShapeStyle};
pub use crate::canvas::canvas_table_bar::CanvasTableBar;
pub use crate::canvas::canvas_viewport::CanvasViewport;

pub use crate::canvas::canvas_format_bar::CanvasFormatBarCallbacks;

pub use crate::canvas::canvas_table_bar::CanvasTableBarAction;
/// What a block calls when its content changes (the page's handler)
pub type CanvasItemNotify = Option<Rc<dyn Fn()>>;

/// A block of the page, shared by its frame (which owns it: see
/// CanvasItemRef::attach()) and the code at work on it
#[derive(Clone)]
pub struct CanvasItemRef(Rc<RefCell<CanvasItem>>);

impl CanvasItemRef {
    pub fn new(item: CanvasItem) -> CanvasItemRef {
        CanvasItemRef(Rc::new(RefCell::new(item)))
    }

    pub fn from_rc(item: Rc<RefCell<CanvasItem>>) -> CanvasItemRef {
        CanvasItemRef(item)
    }

    /// The reference its frame keeps
    pub fn as_rc(&self) -> &Rc<RefCell<CanvasItem>> {
        &self.0
    }

    /// For a handler of the block: no cycle
    pub fn downgrade(&self) -> Weak<RefCell<CanvasItem>> {
        Rc::downgrade(&self.0)
    }
}

impl std::ops::Deref for CanvasItemRef {
    type Target = RefCell<CanvasItem>;

    fn deref(&self) -> &RefCell<CanvasItem> {
        &self.0
    }
}

/// The same block, not blocks alike
impl PartialEq for CanvasItemRef {
    fn eq(&self, other: &CanvasItemRef) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// A block on the page (canvas_item.rs): owned by its frame, dropped with it
pub struct CanvasItem {
    /// The page (none for the blocks of a preview)
    pub page: Weak<CanvasPage>,
    pub kind: BlockKind,
    pub id: i32,
    pub start_id: i32,
    pub end_id: i32,
    pub locked: bool,
    pub group: i32,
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
    pub shape_type: ShapeKind,
    pub stroke_color: String,
    pub fill_style: ShapeFill,
    pub stroke_width: i32,
    pub rough: bool,
    pub points: Vec<crate::canvas::canvas_doc::CanvasPoint>,
    pub active_point: i32,
    pub label: Option<gtk::TextView>,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub angle: f64,
    pub aspect: f64,
    pub pending: CanvasStyles,
    pub insert_styles: CanvasStyles,
    /// The note's directory, where a picture is read
    pub dir: Option<PathBuf>,
    /// Called when the block's content changes
    pub on_change: CanvasItemNotify,
}

impl CanvasItem {
    /// An item of no widget yet
    pub fn new(page: Weak<CanvasPage>, kind: BlockKind) -> Self {
        CanvasItem {
            page,
            kind,
            id: 0,
            start_id: 0,
            end_id: 0,
            locked: false,
            group: 0,
            frame: glib::WeakRef::new(),
            content: None,
            buffer: None,
            src: String::new(),
            crop_x: 0.0,
            crop_y: 0.0,
            crop_w: 0.0,
            crop_h: 0.0,
            shape_type: ShapeKind::Rect,
            stroke_color: String::new(),
            fill_style: ShapeFill::None,
            stroke_width: 0,
            rough: false,
            points: Vec::new(),
            active_point: -1,
            label: None,
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            angle: 0.0,
            aspect: 0.0,
            pending: CanvasStyles::empty(),
            insert_styles: CanvasStyles::empty(),
            dir: None,
            on_change: None,
        }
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
    pub sx: i32,
    pub sy: i32,
    pub rotate: bool,
    pub angle: f64,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// The page state at the press, for the undo history
    pub before: Option<String>,
    pub group: Vec<CanvasItemRef>,
    pub starts: Vec<crate::canvas::canvas_geometry::CanvasRect>,
    pub point: i32,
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
    pub app: App,
    /// The page itself, for its handlers
    pub this: Weak<CanvasPage>,
    /// The widgets (none for a page made without them)
    pub ui: OnceCell<CanvasPageUi>,
    /// The note's folder (None before a note is loaded)
    pub dir: RefCell<Option<PathBuf>>,
    pub snap_grid: Cell<bool>,
    pub save_source: RefCell<Option<glib::SourceId>>,
    pub generation: Cell<u32>,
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
