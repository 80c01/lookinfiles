//! Bar floating next to a Canvas block (src/canvas/canvas_float.h): just
//! above it (below it when the tool bar is in the way), clear of the other
//! floating panels, following it each frame while it moves, the view
//! scrolls or zooms. Shared by the text format bar and the table bar; also
//! gives them the same look (.canvas-float-bar, and .canvas-fmt for their
//! buttons).
//!
//! Written on the C API of GTK, as the C was.


use crate::gtk_glue::adopt;
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::graphene::ffi as graphene;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = gl::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const BAR_GAP: c_int = 6; // between the bar and the block
const EDGE: c_int = 8; // the bar keeps this far from the overlay sides

#[repr(C)]
pub struct CanvasFloat {
    box_: *mut Widget,
    target: *mut Widget, // weak
    tick: c_uint,
}

extern "C" {
    fn g_dgettext(domain: *const c_char, msgid: *const c_char) -> *const c_char;
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    // SAFETY: a C string
    unsafe {
        theme_add_css(
            c".canvas-float-bar { background-color: @bg_raised; border: 1px solid @border; border-radius: 8px; padding: 3px 4px; box-shadow: 0 2px 8px @shadow; }.canvas-fmt { min-width: 26px; min-height: 26px; padding: 2px; border-radius: 6px; background: none; border: none; box-shadow: none; color: @fg; }.canvas-fmt:hover { background-color: @bg_hover; }.canvas-fmt:checked { background-color: @accent; color: @accent_text; }.canvas-fmt:disabled { opacity: 0.4; }.canvas-fmt-sep { margin: 4px 3px; }"
                .as_ptr(),
        );
    }
}

fn clamp(x: c_int, lo: c_int, hi: c_int) -> c_int {
    if x > hi {
        hi
    } else if x < lo {
        lo
    } else {
        x
    }
}

/// The first other visible overlay (tool bar, properties panel...) that the
/// bar would cover at (x, y), or FALSE
unsafe fn find_obstacle(f: *mut CanvasFloat, overlay: *mut Widget, x: c_int, y: c_int, bw: c_int, bh: c_int,
                        hit: *mut graphene::graphene_rect_t) -> bool {
    let mut bar: graphene::graphene_rect_t = std::mem::zeroed();
    graphene::graphene_rect_init(&mut bar, x as f32, y as f32, bw as f32, bh as f32);
    let mut w = gtk::gtk_widget_get_first_child(overlay);
    while !w.is_null() {
        let skip = w == (*f).box_ || w == gtk::gtk_overlay_get_child(overlay.cast()) || gtk::gtk_widget_get_visible(w) == FALSE;
        if !skip && gtk::gtk_widget_compute_bounds(w, overlay, hit) != FALSE
            && graphene::graphene_rect_intersection(&bar, hit, null_mut())
        {
            return true;
        }
        w = gtk::gtk_widget_get_next_sibling(w);
    }
    false
}

/// Clear of the other overlays at height y: moved right of them, or (when
/// down is set) below them. FALSE when there is no room.
unsafe fn clear_spot(f: *mut CanvasFloat, overlay: *mut Widget, x: &mut c_int, y: &mut c_int, bw: c_int, bh: c_int,
                     down: bool) -> bool {
    let ow = gtk::gtk_widget_get_width(overlay);
    let oh = gtk::gtk_widget_get_height(overlay);
    let mut hit: graphene::graphene_rect_t = std::mem::zeroed();
    for _ in 0..6 {
        if *y < EDGE || *y + bh > oh - EDGE {
            return false;
        }
        if !find_obstacle(f, overlay, *x, *y, bw, bh, &mut hit) {
            return true;
        }
        let right = (hit.origin.x + hit.size.width) as c_int + BAR_GAP;
        if right + bw <= ow - EDGE {
            *x = right;
        } else if down {
            *y = (hit.origin.y + hit.size.height) as c_int + BAR_GAP;
        } else {
            return false;
        }
    }
    false
}

/// Above the block, at its left; else below it; clear of the tool bar and
/// the properties panel; inside the overlay
unsafe fn place(f: *mut CanvasFloat) {
    let overlay = gtk::gtk_widget_get_parent((*f).box_);
    if overlay.is_null() || (*f).target.is_null() {
        return;
    }
    // Border boxes: gtk_widget_get_width() / _height() leave out the CSS
    // border and padding, and the bar would cover the block's grip
    let mut target: graphene::graphene_rect_t = std::mem::zeroed();
    let mut bar: graphene::graphene_rect_t = std::mem::zeroed();
    if gtk::gtk_widget_compute_bounds((*f).target, overlay, &mut target) == FALSE
        || gtk::gtk_widget_compute_bounds((*f).box_, (*f).box_, &mut bar) == FALSE
    {
        return;
    }
    let (top_x, top_y) = (target.origin.x, target.origin.y);
    let bottom_y = target.origin.y + target.size.height;
    let bw = bar.size.width.ceil() as c_int;
    let bh = bar.size.height.ceil() as c_int;
    let ow = gtk::gtk_widget_get_width(overlay);
    let oh = gtk::gtk_widget_get_height(overlay);
    let x0 = clamp(top_x as c_int, EDGE, (ow - bw - EDGE).max(EDGE));
    let mut x = x0;
    let mut y = top_y as c_int - bh - BAR_GAP;
    if !clear_spot(f, overlay, &mut x, &mut y, bw, bh, false) {
        x = x0;
        y = (bottom_y as c_int + BAR_GAP).max(EDGE);
        if !clear_spot(f, overlay, &mut x, &mut y, bw, bh, true) {
            x = x0; // no free spot: below the block, inside the overlay
            y = clamp(bottom_y as c_int + BAR_GAP, EDGE, (oh - bh - EDGE).max(EDGE));
        }
    }
    if gtk::gtk_widget_get_margin_start((*f).box_) != x {
        gtk::gtk_widget_set_margin_start((*f).box_, x);
    }
    if gtk::gtk_widget_get_margin_top((*f).box_) != y {
        gtk::gtk_widget_set_margin_top((*f).box_, y);
    }
}

/// Each frame while shown: the block may move, the view scroll or zoom
unsafe extern "C" fn on_tick(_widget: *mut Widget, _clock: *mut gtk4::gdk::ffi::GdkFrameClock, data: *mut c_void) -> Gboolean {
    let f = data as *mut CanvasFloat;
    if (*f).target.is_null() || gtk::gtk_widget_get_root((*f).target).is_null() {
        (*f).tick = 0; // removed by returning G_SOURCE_REMOVE
        canvas_float_show_for(f, null_mut());
        return gl::G_SOURCE_REMOVE;
    }
    place(f);
    gl::G_SOURCE_CONTINUE
}

unsafe fn clear_target(f: *mut CanvasFloat) {
    if !(*f).target.is_null() {
        gobject::g_object_remove_weak_pointer((*f).target.cast(), std::ptr::addr_of_mut!((*f).target).cast());
        (*f).target = null_mut();
    }
}

/// Show the bar next to target (a block frame on the page); NULL hides it
///
/// # Safety
/// `f` is NULL or a bar, `target` NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn canvas_float_show_for(f: *mut CanvasFloat, target: *mut Widget) {
    if f.is_null() {
        return;
    }
    if target.is_null() {
        clear_target(f);
        if (*f).tick != 0 {
            gtk::gtk_widget_remove_tick_callback((*f).box_, (*f).tick);
        }
        (*f).tick = 0;
        gtk::gtk_widget_set_visible((*f).box_, FALSE);
        return;
    }
    // g_set_weak_pointer()
    if (*f).target != target {
        clear_target(f);
        (*f).target = target;
        gobject::g_object_add_weak_pointer(target.cast(), std::ptr::addr_of_mut!((*f).target).cast());
    }
    gtk::gtk_widget_set_visible((*f).box_, TRUE);
    place(f);
    if (*f).tick == 0 {
        (*f).tick = gtk::gtk_widget_add_tick_callback((*f).box_, Some(on_tick), f.cast(), None);
    }
}

/// A button of the bar; it never takes the focus, the block keeps it.
/// tip: an N_() string, translated here
///
/// # Safety
/// `child` a widget, `tip` a C string, `cb` a "clicked" handler.
#[no_mangle]
pub unsafe extern "C" fn canvas_float_button(child: *mut Widget, tip: *const c_char,
                                             cb: Option<unsafe extern "C" fn()>, data: *mut c_void) -> *mut Widget {
    adopt();
    let b = gtk::gtk_button_new();
    gtk::gtk_button_set_child(b.cast(), child);
    gtk::gtk_widget_add_css_class(b, c"canvas-fmt".as_ptr());
    gtk::gtk_widget_set_focus_on_click(b, FALSE);
    gtk::gtk_widget_set_focusable(b, FALSE);
    gtk::gtk_widget_set_tooltip_text(b, g_dgettext(c"lookinfiles".as_ptr(), tip));
    gobject::g_signal_connect_data(b.cast(), c"clicked".as_ptr(), cb, data, None, 0);
    b
}

/// # Safety
/// `bar` is a GtkBox.
#[no_mangle]
pub unsafe extern "C" fn canvas_float_add_separator(bar: *mut Widget) {
    let sep = gtk::gtk_separator_new(gtk::GTK_ORIENTATION_VERTICAL);
    gtk::gtk_widget_add_css_class(sep, c"canvas-fmt-sep".as_ptr());
    gtk::gtk_box_append(bar.cast(), sep);
}

/// box: the bar, hidden until shown; add it as an overlay of the GtkOverlay
/// over the page
///
/// # Safety
/// `box_` is a widget.
#[no_mangle]
pub unsafe extern "C" fn canvas_float_new(box_: *mut Widget) -> *mut CanvasFloat {
    adopt();
    ensure_css();
    let f = gl::g_malloc0(std::mem::size_of::<CanvasFloat>()) as *mut CanvasFloat;
    (*f).box_ = box_;
    gtk::gtk_widget_add_css_class(box_, c"canvas-float-bar".as_ptr());
    gtk::gtk_widget_set_halign(box_, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_valign(box_, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_visible(box_, FALSE);
    f
}

/// # Safety
/// NULL or a bar of canvas_float_new(), not used after.
#[no_mangle]
pub unsafe extern "C" fn canvas_float_free(f: *mut CanvasFloat) {
    if f.is_null() {
        return;
    }
    clear_target(f);
    gl::g_free(f.cast());
}
