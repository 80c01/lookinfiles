//! Tool bar of the Canvas page (src/canvas/canvas_toolbar.h): a floating
//! row of tool icons (select, shapes, pencil, text, table, eraser) and a
//! menu (snap to grid, export).
//!
//! Written on the C API of GTK, as the C was.

use crate::canvas::canvas_page_private::*;
use crate::gettext::N_;
use crate::gtk_glue::adopt;
use crate::theme::icons::{icon_button_set_content, icon_image_new};
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

pub use crate::canvas::canvas_page_private::{CANVAS_TOOL_ARROW, CANVAS_TOOL_COUNT, CANVAS_TOOL_DIAMOND,
                                             CANVAS_TOOL_ELLIPSE, CANVAS_TOOL_ERASER, CANVAS_TOOL_LINE,
                                             CANVAS_TOOL_PENCIL, CANVAS_TOOL_RECT, CANVAS_TOOL_SELECT,
                                             CANVAS_TOOL_TABLE, CANVAS_TOOL_TEXT};

type Widget = gtk::GtkWidget;
type Gboolean = gl::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

extern "C" {
    fn g_dgettext(domain: *const c_char, msgid: *const c_char) -> *const c_char;
}

unsafe fn gettext(msgid: &CStr) -> *const c_char {
    g_dgettext(c"lookinfiles".as_ptr(), msgid.as_ptr())
}

#[repr(C)]
pub struct CanvasToolbarImpl {
    box_: *mut Widget,
    tools: [*mut Widget; CANVAS_TOOL_COUNT as usize],
    updating: Gboolean, // set_tool: no on_tool call
    cbs: CanvasToolbarCallbacks,
    user_data: *mut c_void,
}

type Toolbar = CanvasToolbarImpl;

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
    // SAFETY: a C string
    unsafe {
        theme_add_css(c".canvas-island { background-color: @bg_raised; border: 1px solid @border; border-radius: 10px; padding: 4px; box-shadow: 0 2px 8px @shadow; }.canvas-tool { min-width: 30px; min-height: 30px; padding: 0; border-radius: 7px; background: none; border: none; box-shadow: none; color: @fg; }.canvas-tool:hover { background-color: @bg_hover; }.canvas-tool:checked { background-color: @accent; color: @accent_text; }.canvas-island-sep { min-width: 1px; background-color: @border; margin: 6px 4px; }.canvas-pop-item { padding: 4px 8px; font-size: @size_small; }".as_ptr());
    }
}

/// Tool of a key typed on the page (no modifier), or -1
pub extern "C" fn canvas_tool_for_key(keyval: c_uint) -> c_int {
    // SAFETY: plain value
    let lower = unsafe { gdk::gdk_keyval_to_lower(keyval) };
    for (i, t) in TOOLS.iter().enumerate() {
        if t.2 == lower {
            return i as c_int;
        }
    }
    -1
}

/// The tool draws a shape (shape tools and the pencil)
pub extern "C" fn canvas_tool_draws(tool: CanvasTool) -> Gboolean {
    // The enum is unsigned
    let t = tool as c_uint;
    (t >= CANVAS_TOOL_RECT as c_uint && t <= CANVAS_TOOL_PENCIL as c_uint) as Gboolean
}

/// Shape type drawn by a shape tool or the pencil
pub extern "C" fn canvas_tool_shape(tool: CanvasTool) -> c_int {
    match tool {
        CANVAS_TOOL_DIAMOND => CANVAS_SHAPE_DIAMOND,
        CANVAS_TOOL_ELLIPSE => CANVAS_SHAPE_ELLIPSE,
        CANVAS_TOOL_ARROW => CANVAS_SHAPE_ARROW,
        CANVAS_TOOL_LINE => CANVAS_SHAPE_LINE,
        CANVAS_TOOL_PENCIL => CANVAS_SHAPE_FREEHAND,
        _ => CANVAS_SHAPE_RECT,
    }
}

unsafe extern "C" fn on_tool_toggled(btn: *mut gtk::GtkToggleButton, data: *mut c_void) {
    let tb = data as *mut Toolbar;
    if gtk::gtk_toggle_button_get_active(btn) == 0 || (*tb).updating != 0 {
        return;
    }
    let tool = gobject::g_object_get_data(btn.cast(), c"tool".as_ptr()) as isize as CanvasTool;
    if let Some(f) = (*tb).cbs.on_tool {
        f(tool, (*tb).user_data);
    }
}

/// Show tool as the current one (no on_tool call)
///
/// # Safety
/// `tb` NULL or a tool bar.
pub unsafe extern "C" fn canvas_toolbar_set_tool(tb: *mut Toolbar, tool: CanvasTool) {
    if tb.is_null() || tool as c_uint >= CANVAS_TOOL_COUNT as c_uint {
        return;
    }
    (*tb).updating = TRUE;
    gtk::gtk_toggle_button_set_active((*tb).tools[tool as usize].cast(), TRUE);
    (*tb).updating = FALSE;
}

unsafe extern "C" fn on_grid_toggled(btn: *mut gtk::GtkCheckButton, data: *mut c_void) {
    let tb = data as *mut Toolbar;
    if let Some(f) = (*tb).cbs.on_toggle_grid {
        f(gtk::gtk_check_button_get_active(btn), (*tb).user_data);
    }
}

unsafe extern "C" fn on_export_clicked(btn: *mut gtk::GtkButton, data: *mut c_void) {
    let tb = data as *mut Toolbar;
    let pop = gobject::g_object_get_data(btn.cast(), c"pop".as_ptr()) as *mut gtk::GtkPopover;
    if !pop.is_null() {
        gtk::gtk_popover_popdown(pop);
    }
    let svg = !gobject::g_object_get_data(btn.cast(), c"svg".as_ptr()).is_null();
    if let Some(f) = (*tb).cbs.on_export {
        f(svg as Gboolean, (*tb).user_data);
    }
}

type Clicked = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);

unsafe fn menu_item(label: &CStr, pop: *mut Widget, cb: Clicked, tb: *mut Toolbar) -> *mut Widget {
    let item = gtk::gtk_button_new_with_label(gettext(label));
    gtk::gtk_button_set_has_frame(item.cast(), FALSE);
    gtk::gtk_widget_add_css_class(item, c"canvas-pop-item".as_ptr());
    gtk::gtk_label_set_xalign(gtk::gtk_button_get_child(item.cast()).cast(), 0.0);
    gobject::g_object_set_data(item.cast(), c"pop".as_ptr(), pop.cast());
    connect(item.cast(), c"clicked", cb, tb.cast());
    item
}

/// The menu at the end of the bar: snap to grid, export
unsafe fn more_menu(tb: *mut Toolbar) -> *mut Widget {
    let mb = gtk::gtk_menu_button_new();
    gtk::gtk_menu_button_set_child(mb.cast(), icon_image_new(c"view-more".as_ptr()));
    gtk::gtk_menu_button_set_has_frame(mb.cast(), FALSE);
    gtk::gtk_widget_add_css_class(mb, c"canvas-tool".as_ptr());
    gtk::gtk_widget_set_focus_on_click(mb, FALSE);
    gtk::gtk_widget_set_tooltip_text(mb, gettext(c"Grid and Export"));

    let pop = gtk::gtk_popover_new();
    let box_ = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);

    let grid = gtk::gtk_check_button_new_with_label(gettext(c"Snap to Grid"));
    gtk::gtk_widget_add_css_class(grid, c"canvas-pop-item".as_ptr());
    gtk::gtk_check_button_set_active(grid.cast(), TRUE);
    type Toggled = unsafe extern "C" fn(*mut gtk::GtkCheckButton, *mut c_void);
    connect(grid.cast(), c"toggled", on_grid_toggled as Toggled, tb.cast());
    gtk::gtk_box_append(box_.cast(), grid);
    gtk::gtk_box_append(box_.cast(), gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL));
    gtk::gtk_box_append(box_.cast(), menu_item(N_(c"Export as PNG"), pop, on_export_clicked, tb));
    let svg = menu_item(N_(c"Export as SVG"), pop, on_export_clicked, tb);
    gobject::g_object_set_data(svg.cast(), c"svg".as_ptr(), 1 as *mut c_void);
    gtk::gtk_box_append(box_.cast(), svg);

    gtk::gtk_popover_set_child(pop.cast(), box_);
    gtk::gtk_menu_button_set_popover(mb.cast(), pop.cast());
    mb
}

unsafe fn add_sep(box_: *mut Widget) {
    let sep = gtk::gtk_separator_new(gtk::GTK_ORIENTATION_VERTICAL);
    gtk::gtk_widget_add_css_class(sep, c"canvas-island-sep".as_ptr());
    gtk::gtk_box_append(box_.cast(), sep);
}

/// # Safety
/// `cbs` NULL or callbacks.
pub unsafe extern "C" fn canvas_toolbar_new(cbs: *const CanvasToolbarCallbacks, user_data: *mut c_void) -> *mut Toolbar {
    adopt();
    ensure_css();
    let tb = gl::g_malloc0(std::mem::size_of::<Toolbar>()) as *mut Toolbar;
    if !cbs.is_null() {
        (*tb).cbs = *cbs;
    }
    (*tb).user_data = user_data;

    let box_ = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 2);
    gtk::gtk_widget_add_css_class(box_, c"canvas-island".as_ptr());
    gtk::gtk_widget_set_halign(box_, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_valign(box_, gtk::GTK_ALIGN_START);
    (*tb).box_ = box_;

    type Toggled = unsafe extern "C" fn(*mut gtk::GtkToggleButton, *mut c_void);
    for (i, t) in TOOLS.iter().enumerate() {
        let i = i as c_int;
        // Groups: select | shapes and pencil | text, table | eraser
        if i == CANVAS_TOOL_RECT || i == CANVAS_TOOL_TEXT || i == CANVAS_TOOL_ERASER {
            add_sep(box_);
        }
        let b = gtk::gtk_toggle_button_new();
        icon_button_set_content(b, t.0.as_ptr(), std::ptr::null());
        gtk::gtk_widget_add_css_class(b, c"canvas-tool".as_ptr());
        gtk::gtk_widget_set_focus_on_click(b, FALSE);
        gtk::gtk_widget_set_tooltip_text(b, gettext(t.1));
        if i > 0 {
            gtk::gtk_toggle_button_set_group(b.cast(), (*tb).tools[0].cast());
        }
        gobject::g_object_set_data(b.cast(), c"tool".as_ptr(), i as isize as *mut c_void);
        connect(b.cast(), c"toggled", on_tool_toggled as Toggled, tb.cast());
        (*tb).tools[i as usize] = b;
        gtk::gtk_box_append(box_.cast(), b);
    }
    // No on_tool call: the page is not built yet
    canvas_toolbar_set_tool(tb, CANVAS_TOOL_SELECT);
    add_sep(box_);
    gtk::gtk_box_append(box_.cast(), more_menu(tb));
    tb
}

/// # Safety
/// `tb` NULL or a tool bar.
pub unsafe extern "C" fn canvas_toolbar_get_widget(tb: *mut Toolbar) -> *mut Widget {
    if tb.is_null() {
        null_mut()
    } else {
        (*tb).box_
    }
}

/// # Safety
/// `tb` NULL or a tool bar.
pub unsafe extern "C" fn canvas_toolbar_free(tb: *mut Toolbar) {
    gl::g_free(tb.cast());
}
