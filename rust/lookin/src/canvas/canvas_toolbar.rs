//! Tool bar of the Canvas page (canvas/canvas_toolbar.rs): a floating
//! row of tool icons (select, shapes, pencil, text, table, eraser) and a
//! menu (snap to grid, export).

use crate::canvas::canvas_doc::{CANVAS_SHAPE_ARROW, CANVAS_SHAPE_DIAMOND, CANVAS_SHAPE_ELLIPSE, CANVAS_SHAPE_FREEHAND,
                                CANVAS_SHAPE_LINE, CANVAS_SHAPE_RECT};
use crate::gettext::{tr, N_};
use crate::gtk_glue::adopt;
use crate::theme::icons::{icon_button_set_content, icon_image};
use crate::theme::theme::theme_add_css_str;
use gtk4 as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use std::cell::Cell;
use std::ffi::{c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use std::rc::Rc;

type Widget = gtk::ffi::GtkWidget;
type Gboolean = gtk4::glib::ffi::gboolean;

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

/// What the tool bar calls, with the page's data
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CanvasToolbarCallbacks {
    pub on_tool: Option<unsafe extern "C" fn(CanvasTool, *mut c_void)>,
    pub on_toggle_grid: Option<unsafe extern "C" fn(Gboolean, *mut c_void)>,
    pub on_export: Option<unsafe extern "C" fn(Gboolean, *mut c_void)>,
}

pub struct CanvasToolbar {
    bx: gtk::Box,
    tools: Vec<gtk::ToggleButton>,
    updating: Rc<Cell<bool>>, // set_tool: no on_tool call
}

/// The type of the tool bar of older code
pub type CanvasToolbarImpl = CanvasToolbar;

/// Icon, tooltip and key of each tool
const TOOLS: [(&CStr, &CStr, c_uint); CANVAS_TOOL_COUNT as usize] = [
    (c"canvas-select", N_(c"Select and Move (V)"), gdk::GDK_KEY_v as c_uint),
    (c"canvas-rectangle", N_(c"Rectangle (R)"), gdk::GDK_KEY_r as c_uint),
    (c"canvas-diamond", N_(c"Diamond (D)"), gdk::GDK_KEY_d as c_uint),
    (c"canvas-ellipse", N_(c"Ellipse (O)"), gdk::GDK_KEY_o as c_uint),
    (c"canvas-arrow", N_(c"Arrow (A)"), gdk::GDK_KEY_a as c_uint),
    (c"canvas-line", N_(c"Line (L)"), gdk::GDK_KEY_l as c_uint),
    (c"document-edit", N_(c"Pencil (P)"), gdk::GDK_KEY_p as c_uint),
    (c"insert-text", N_(c"Text Box (T)"), gdk::GDK_KEY_t as c_uint),
    (c"canvas-table", N_(c"Table (B)"), gdk::GDK_KEY_b as c_uint),
    (c"edit-clear", N_(c"Eraser (E)"), gdk::GDK_KEY_e as c_uint),
];

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(c".canvas-island { background-color: @bg_raised; border: 1px solid @border; border-radius: 10px; padding: 4px; box-shadow: 0 2px 8px @shadow; }.canvas-tool { min-width: 30px; min-height: 30px; padding: 0; border-radius: 7px; background: none; border: none; box-shadow: none; color: @fg; }.canvas-tool:hover { background-color: @bg_hover; }.canvas-tool:checked { background-color: @accent; color: @accent_text; }.canvas-island-sep { min-width: 1px; background-color: @border; margin: 6px 4px; }.canvas-pop-item { padding: 4px 8px; font-size: @size_small; }");
}

fn gettext(msgid: &CStr) -> String {
    tr(&msgid.to_string_lossy()).to_string_lossy().into_owned()
}

/// Tool of a key typed on the page (no modifier), or -1
pub fn canvas_tool_for_key(keyval: c_uint) -> c_int {
    use gtk4::glib::translate::{FromGlib, IntoGlib};
    // SAFETY: any key value is a Key
    let lower = unsafe { gtk::gdk::Key::from_glib(keyval) }.to_lower().into_glib();
    for (i, t) in TOOLS.iter().enumerate() {
        if t.2 == lower {
            return i as c_int;
        }
    }
    -1
}

/// The tool draws a shape (shape tools and the pencil)
pub fn canvas_tool_draws(tool: CanvasTool) -> Gboolean {
    // The enum is unsigned
    let t = tool as c_uint;
    (t >= CANVAS_TOOL_RECT as c_uint && t <= CANVAS_TOOL_PENCIL as c_uint) as Gboolean
}

/// Shape type drawn by a shape tool or the pencil
pub fn canvas_tool_shape(tool: CanvasTool) -> c_int {
    match tool {
        CANVAS_TOOL_DIAMOND => CANVAS_SHAPE_DIAMOND,
        CANVAS_TOOL_ELLIPSE => CANVAS_SHAPE_ELLIPSE,
        CANVAS_TOOL_ARROW => CANVAS_SHAPE_ARROW,
        CANVAS_TOOL_LINE => CANVAS_SHAPE_LINE,
        CANVAS_TOOL_PENCIL => CANVAS_SHAPE_FREEHAND,
        _ => CANVAS_SHAPE_RECT,
    }
}

fn menu_item(label: &CStr, pop: &gtk::Popover, on_clicked: impl Fn() + 'static) -> gtk::Button {
    let item = gtk::Button::with_label(&gettext(label));
    item.set_has_frame(false);
    item.add_css_class("canvas-pop-item");
    if let Some(l) = item.child().and_downcast::<gtk::Label>() {
        l.set_xalign(0.0);
    }
    let pop = pop.downgrade();
    item.connect_clicked(move |_| {
        if let Some(pop) = pop.upgrade() {
            pop.popdown();
        }
        on_clicked();
    });
    item
}

/// The menu at the end of the bar: snap to grid, export
fn more_menu(cbs: CanvasToolbarCallbacks, user_data: *mut c_void) -> gtk::MenuButton {
    let mb = gtk::MenuButton::new();
    mb.set_child(Some(&icon_image(c"view-more")));
    mb.set_has_frame(false);
    mb.add_css_class("canvas-tool");
    mb.set_focus_on_click(false);
    mb.set_tooltip_text(Some(&gettext(c"Grid and Export")));
    let pop = gtk::Popover::new();
    let bx = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let grid = gtk::CheckButton::with_label(&gettext(c"Snap to Grid"));
    grid.add_css_class("canvas-pop-item");
    grid.set_active(true);
    grid.connect_toggled(move |b| {
        if let Some(f) = cbs.on_toggle_grid {
            // SAFETY: the page's callback with its own data
            unsafe { f(b.is_active() as Gboolean, user_data) };
        }
    });
    bx.append(&grid);
    bx.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    for (label, svg) in [(N_(c"Export as PNG"), false), (N_(c"Export as SVG"), true)] {
        bx.append(&menu_item(label, &pop, move || {
            if let Some(f) = cbs.on_export {
                // SAFETY: the page's callback with its own data
                unsafe { f(svg as Gboolean, user_data) };
            }
        }));
    }
    pop.set_child(Some(&bx));
    mb.set_popover(Some(&pop));
    mb
}

fn add_sep(bx: &gtk::Box) {
    let sep = gtk::Separator::new(gtk::Orientation::Vertical);
    sep.add_css_class("canvas-island-sep");
    bx.append(&sep);
}

impl CanvasToolbar {
    /// A tool bar calling cbs with user_data
    pub fn new(cbs: Option<&CanvasToolbarCallbacks>, user_data: *mut c_void) -> CanvasToolbar {
        adopt();
        ensure_css();
        let cbs = cbs.copied().unwrap_or(CanvasToolbarCallbacks { on_tool: None, on_toggle_grid: None, on_export: None });
        let bx = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        bx.add_css_class("canvas-island");
        bx.set_halign(gtk::Align::Center);
        bx.set_valign(gtk::Align::Start);
        let updating = Rc::new(Cell::new(false));
        let mut tools: Vec<gtk::ToggleButton> = Vec::new();
        for (i, t) in TOOLS.iter().enumerate() {
            let i = i as c_int;
            // Groups: select | shapes and pencil | text, table | eraser
            if i == CANVAS_TOOL_RECT || i == CANVAS_TOOL_TEXT || i == CANVAS_TOOL_ERASER {
                add_sep(&bx);
            }
            let b = gtk::ToggleButton::new();
            // SAFETY: a button, a C string
            unsafe { icon_button_set_content(gtk4::glib::object::ObjectType::as_ptr(&b).cast(), t.0.as_ptr(), std::ptr::null()) };
            b.add_css_class("canvas-tool");
            b.set_focus_on_click(false);
            b.set_tooltip_text(Some(&gettext(t.1)));
            if let Some(first) = tools.first() {
                b.set_group(Some(first));
            }
            let updating = updating.clone();
            b.connect_toggled(move |b| {
                if !b.is_active() || updating.get() {
                    return;
                }
                if let Some(f) = cbs.on_tool {
                    // SAFETY: the page's callback with its own data
                    unsafe { f(i, user_data) };
                }
            });
            bx.append(&b);
            tools.push(b);
        }
        let tb = CanvasToolbar { bx, tools, updating };
        // No on_tool call: the page is not built yet
        tb.set_tool(CANVAS_TOOL_SELECT);
        add_sep(&tb.bx);
        tb.bx.append(&more_menu(cbs, user_data));
        tb
    }

    pub fn widget(&self) -> &gtk::Widget {
        self.bx.upcast_ref()
    }

    /// Show tool as the current one (no on_tool call)
    pub fn set_tool(&self, tool: CanvasTool) {
        let Some(b) = usize::try_from(tool).ok().and_then(|t| self.tools.get(t)) else {
            return;
        };
        self.updating.set(true);
        b.set_active(true);
        self.updating.set(false);
    }
}

/// # Safety
/// `tb` NULL or a tool bar.
pub unsafe fn canvas_toolbar_set_tool(tb: *mut CanvasToolbar, tool: CanvasTool) {
    if let Some(tb) = tb.as_ref() {
        tb.set_tool(tool);
    }
}

/// A tool bar of the page (free it with canvas_toolbar_free())
///
/// # Safety
/// `cbs` NULL or callbacks.
pub unsafe fn canvas_toolbar_new(cbs: *const CanvasToolbarCallbacks, user_data: *mut c_void) -> *mut CanvasToolbar {
    Box::into_raw(Box::new(CanvasToolbar::new(cbs.as_ref(), user_data)))
}

/// # Safety
/// `tb` NULL or a tool bar.
pub unsafe fn canvas_toolbar_get_widget(tb: *mut CanvasToolbar) -> *mut Widget {
    tb.as_ref().map_or(null_mut(), |t| gtk4::glib::object::ObjectType::as_ptr(t.widget()))
}

/// # Safety
/// `tb` NULL or a tool bar of canvas_toolbar_new(), not used after.
pub unsafe fn canvas_toolbar_free(tb: *mut CanvasToolbar) {
    if !tb.is_null() {
        drop(Box::from_raw(tb));
    }
}
