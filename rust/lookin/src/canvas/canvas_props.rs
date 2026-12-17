//! Properties panel of the Canvas page (src/canvas/canvas_props.h),
//! floating on the right of the page: the shape style while a drawing tool
//! is chosen or a shape is selected, and the actions on the selected
//! blocks (align, distribute, drawing order, group, lock, crop) while
//! blocks are selected and not edited; hidden otherwise.
//!
//! Written on the C API of GTK, as the C was.

use crate::canvas::canvas_doc::CanvasBlock;
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_rough_draw::canvas_rough_draw_shape;
use crate::gettext::{nc, tr, N_};
use crate::gtk_glue::adopt;
use crate::theme::icons::icon_image_new;
use crate::theme::palette::{palette_rgb, PAL_FG};
use crate::theme::theme::theme_add_css;
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = gl::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

extern "C" {
    fn g_dgettext(domain: *const c_char, msgid: *const c_char) -> *const c_char;
    fn g_dpgettext2(domain: *const c_char, context: *const c_char, msgid: *const c_char) -> *const c_char;
}

unsafe fn gettext(msgid: &CStr) -> *const c_char {
    g_dgettext(c"lookinfiles".as_ptr(), msgid.as_ptr())
}

const PREVIEW_W: c_int = 30;
const PREVIEW_H: c_int = 22;

/// Stroke colours: palette roles
const COLORS: [(&CStr, &CStr); 7] = [
    (c"fg", N_(c"Default")),
    (c"fg_subtle", N_(c"Grey")),
    (c"accent", N_(c"Accent")),
    (c"error", N_(c"Red")),
    (c"success", N_(c"Green")),
    (c"warning", N_(c"Yellow")),
    (c"icon_purple", N_(c"Purple")),
];

const FILLS: [(c_int, &CStr); 3] = [
    (CANVAS_FILL_NONE, N_(c"No Fill")),
    (CANVAS_FILL_SKETCH, N_(c"Hatched Fill")),
    (CANVAS_FILL_SOLID, N_(c"Solid Fill")),
];

const WIDTHS: [(c_int, &CStr); 3] = [
    (1, nc("stroke width", c"Thin")),
    (2, nc("stroke width", c"Bold")),
    (4, nc("stroke width", c"Extra Bold")),
];

/// Align and distribute buttons: icon (lookin-<icon>), tooltip
const ALIGNS: [(c_int, &CStr, &CStr); 6] = [
    (CANVAS_ALIGN_LEFT, c"canvas-align-left", N_(c"Align Left")),
    (CANVAS_ALIGN_CENTER_H, c"canvas-align-center-h", N_(c"Align Centers")),
    (CANVAS_ALIGN_RIGHT, c"canvas-align-right", N_(c"Align Right")),
    (CANVAS_ALIGN_TOP, c"canvas-align-top", N_(c"Align Top")),
    (CANVAS_ALIGN_MIDDLE_V, c"canvas-align-middle-v", N_(c"Align Middles")),
    (CANVAS_ALIGN_BOTTOM, c"canvas-align-bottom", N_(c"Align Bottom")),
];

const DISTRIBUTES: [(c_int, &CStr, &CStr); 2] = [
    (CANVAS_DISTRIBUTE_H, c"canvas-distribute-h", N_(c"Distribute Horizontally")),
    (CANVAS_DISTRIBUTE_V, c"canvas-distribute-v", N_(c"Distribute Vertically")),
];

/// Drawing order buttons: 2 front, 1 forward, -1 backward, -2 back
const ORDERS: [(c_int, &CStr, &CStr); 4] = [
    (2, c"canvas-bring-front", N_(c"Bring to Front (Ctrl+Shift+])")),
    (1, c"canvas-bring-forward", N_(c"Bring Forward (Ctrl+])")),
    (-1, c"canvas-send-backward", N_(c"Send Backward (Ctrl+[)")),
    (-2, c"canvas-send-back", N_(c"Send to Back (Ctrl+Shift+[)")),
];

#[repr(C)]
pub struct CanvasPropsImpl {
    box_: *mut Widget,
    shape_box: *mut Widget,
    selection_box: *mut Widget,
    align_box: *mut Widget,
    lock: *mut Widget,
    group: *mut Widget,
    ungroup: *mut Widget,
    crop: *mut Widget,
    distributes: [*mut Widget; DISTRIBUTES.len()],
    fill_row: *mut Widget,
    colors: [*mut Widget; COLORS.len()],
    fills: [*mut Widget; FILLS.len()],
    widths: [*mut Widget; WIDTHS.len()],
    styles: [*mut Widget; 2], // hand-drawn, clean
    style: CanvasShapeStyle,
    updating: Gboolean, // showing a style: no callback
    cbs: CanvasPropsCallbacks,
    user_data: *mut c_void,
}

type Props = CanvasPropsImpl;

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    let mut css = String::from(
        ".canvas-props { background-color: @bg_raised; border: 1px solid @border; border-radius: 10px; padding: 8px 10px 10px 10px; box-shadow: 0 2px 8px @shadow; }.canvas-props-title { color: @fg_subtle; font-size: @size_small; margin-top: 6px; }.canvas-prop { min-width: 28px; min-height: 26px; padding: 2px; border-radius: 6px; background: none; border: none; box-shadow: none; color: @fg; }.canvas-prop:hover { background-color: @bg_hover; }.canvas-prop:disabled { opacity: 0.4; }.canvas-prop:checked { background-color: @bg_selected; box-shadow: inset 0 0 0 1px @accent; }.canvas-swatch { min-width: 16px; min-height: 16px; border-radius: 50%; }",
    );
    for (name, _) in COLORS {
        let n = name.to_str().unwrap_or_default();
        css.push_str(&format!(".canvas-c-{n} {{ background-color: @{n}; }}"));
    }
    let css = CString::new(css).unwrap_or_default();
    // SAFETY: a C string
    unsafe { theme_add_css(css.as_ptr()) };
}

/// Default shape style
///
/// # Safety
/// `style` a writable style.
#[no_mangle]
pub unsafe extern "C" fn canvas_props_default_style(style: *mut CanvasShapeStyle) {
    (*style).stroke_color = c"fg".as_ptr();
    (*style).fill = CANVAS_FILL_NONE;
    (*style).stroke_width = 2;
    (*style).rough = TRUE;
}

/// The stroke colour name of the panel matching name (static), or "fg":
/// colours of older notes ("danger", "muted") map to the panel's
///
/// # Safety
/// `name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn canvas_props_color_name(name: *const c_char) -> *const c_char {
    if name.is_null() {
        return c"fg".as_ptr();
    }
    let n = CStr::from_ptr(name);
    if n == c"danger" {
        return c"error".as_ptr();
    }
    if n == c"muted" {
        return c"fg_subtle".as_ptr();
    }
    for (c, _) in COLORS {
        if n == c {
            return c.as_ptr();
        }
    }
    c"fg".as_ptr()
}

// --- Previews of the fill, width and style choices ------------------------

const PREVIEW_FILL: c_int = 0;
const PREVIEW_WIDTH: c_int = 1;
const PREVIEW_STYLE: c_int = 2;

unsafe fn get_int(object: *mut c_void, key: &CStr) -> c_int {
    gobject::g_object_get_data(object.cast(), key.as_ptr()) as isize as c_int
}

unsafe fn set_int(object: *mut Widget, key: &CStr, v: c_int) {
    gobject::g_object_set_data(object.cast(), key.as_ptr(), v as isize as *mut c_void);
}

unsafe extern "C" fn on_preview_draw(area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int,
                                     height: c_int, _data: *mut c_void) {
    let kind = get_int(area.cast(), c"kind");
    let value = get_int(area.cast(), c"value");
    if kind == PREVIEW_WIDTH {
        let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
        palette_rgb(PAL_FG as c_int, &mut r, &mut g, &mut b);
        cairo::cairo_set_source_rgb(cr, r, g, b);
        cairo::cairo_set_line_width(cr, value as f64);
        cairo::cairo_set_line_cap(cr, cairo::LINE_CAP_ROUND);
        cairo::cairo_move_to(cr, 6.0, height as f64 / 2.0);
        cairo::cairo_line_to(cr, (width - 6) as f64, height as f64 / 2.0);
        cairo::cairo_stroke(cr);
        return;
    }
    let mut b: CanvasBlock = std::mem::zeroed();
    b.kind = CANVAS_BLOCK_SHAPE;
    b.shape_type = CANVAS_SHAPE_RECT;
    b.stroke_color = c"fg".as_ptr() as *mut c_char;
    b.stroke_width = 1;
    b.fill_style = if kind == PREVIEW_FILL { value } else { CANVAS_FILL_NONE };
    b.rough = (kind == PREVIEW_STYLE && value != 0) as Gboolean;
    canvas_rough_draw_shape(cr, &b, width, height);
}

unsafe fn preview_new(kind: c_int, value: c_int) -> *mut Widget {
    let area = gtk::gtk_drawing_area_new();
    gtk::gtk_widget_set_size_request(area, PREVIEW_W, PREVIEW_H);
    set_int(area, c"kind", kind);
    set_int(area, c"value", value);
    gtk::gtk_drawing_area_set_draw_func(area.cast(), Some(on_preview_draw), null_mut(), None);
    area
}

// --- Shape section ---------------------------------------------------------

unsafe fn emit_style(props: *mut Props) {
    if (*props).updating == 0 {
        if let Some(f) = (*props).cbs.on_shape_style {
            f(&(*props).style, (*props).user_data);
        }
    }
}

unsafe extern "C" fn on_choice_toggled(btn: *mut gtk::GtkToggleButton, data: *mut c_void) {
    let props = data as *mut Props;
    if gtk::gtk_toggle_button_get_active(btn) == 0 || (*props).updating != 0 {
        return;
    }
    let what = CStr::from_ptr(gobject::g_object_get_data(btn.cast(), c"what".as_ptr()) as *const c_char);
    let index = get_int(btn.cast(), c"index") as usize;
    match what.to_bytes() {
        b"color" => (*props).style.stroke_color = COLORS[index].0.as_ptr(),
        b"fill" => (*props).style.fill = FILLS[index].0,
        b"width" => (*props).style.stroke_width = WIDTHS[index].0,
        _ => (*props).style.rough = (index == 0) as Gboolean,
    }
    emit_style(props);
}

unsafe fn choice_new(props: *mut Props, what: &'static CStr, index: c_int, child: *mut Widget, tip: *const c_char,
                     group: *mut Widget) -> *mut Widget {
    let b = gtk::gtk_toggle_button_new();
    gtk::gtk_button_set_child(b.cast(), child);
    gtk::gtk_widget_add_css_class(b, c"canvas-prop".as_ptr());
    gtk::gtk_widget_set_focus_on_click(b, FALSE);
    gtk::gtk_widget_set_focusable(b, FALSE);
    gtk::gtk_widget_set_tooltip_text(b, tip);
    if !group.is_null() {
        gtk::gtk_toggle_button_set_group(b.cast(), group.cast());
    }
    gobject::g_object_set_data(b.cast(), c"what".as_ptr(), what.as_ptr() as *mut c_void);
    set_int(b, c"index", index);
    type Toggled = unsafe extern "C" fn(*mut gtk::GtkToggleButton, *mut c_void);
    connect(b.cast(), c"toggled", on_choice_toggled as Toggled, props.cast());
    b
}

unsafe fn swatch_new(color: &CStr) -> *mut Widget {
    let dot = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_add_css_class(dot, c"canvas-swatch".as_ptr());
    let cls = CString::new(format!("canvas-c-{}", color.to_str().unwrap_or_default())).unwrap_or_default();
    gtk::gtk_widget_add_css_class(dot, cls.as_ptr());
    gtk::gtk_widget_set_halign(dot, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_valign(dot, gtk::GTK_ALIGN_CENTER);
    dot
}

unsafe fn section_title(text: &CStr) -> *mut Widget {
    let l = gtk::gtk_label_new(gettext(text));
    gtk::gtk_widget_add_css_class(l, c"canvas-props-title".as_ptr());
    gtk::gtk_label_set_xalign(l.cast(), 0.0);
    l
}

unsafe fn row_new() -> *mut Widget {
    gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 2)
}

unsafe fn append(box_: *mut Widget, child: *mut Widget) {
    gtk::gtk_box_append(box_.cast(), child);
}

unsafe fn shape_section(props: *mut Props) -> *mut Widget {
    let box_ = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);

    append(box_, section_title(N_(c"Stroke")));
    let mut row = row_new();
    for (i, (name, tip)) in COLORS.iter().enumerate() {
        let group = if i > 0 { (*props).colors[0] } else { null_mut() };
        (*props).colors[i] = choice_new(props, c"color", i as c_int, swatch_new(name), gettext(tip), group);
        append(row, (*props).colors[i]);
    }
    append(box_, row);

    (*props).fill_row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    append((*props).fill_row, section_title(N_(c"Fill")));
    row = row_new();
    for (i, (fill, tip)) in FILLS.iter().enumerate() {
        let group = if i > 0 { (*props).fills[0] } else { null_mut() };
        (*props).fills[i] = choice_new(props, c"fill", i as c_int, preview_new(PREVIEW_FILL, *fill), gettext(tip), group);
        append(row, (*props).fills[i]);
    }
    append((*props).fill_row, row);
    append(box_, (*props).fill_row);

    append(box_, section_title(N_(c"Stroke Width")));
    row = row_new();
    for (i, (width, tip)) in WIDTHS.iter().enumerate() {
        let group = if i > 0 { (*props).widths[0] } else { null_mut() };
        let text = g_dpgettext2(c"lookinfiles".as_ptr(), c"stroke width".as_ptr(), tip.as_ptr());
        (*props).widths[i] = choice_new(props, c"width", i as c_int, preview_new(PREVIEW_WIDTH, *width), text, group);
        append(row, (*props).widths[i]);
    }
    append(box_, row);

    append(box_, section_title(N_(c"Style")));
    row = row_new();
    (*props).styles[0] = choice_new(props, c"style", 0, preview_new(PREVIEW_STYLE, 1), tr("Hand-Drawn").as_ptr(),
                                    null_mut());
    (*props).styles[1] = choice_new(props, c"style", 1, preview_new(PREVIEW_STYLE, 0), tr("Clean").as_ptr(),
                                    (*props).styles[0]);
    append(row, (*props).styles[0]);
    append(row, (*props).styles[1]);
    append(box_, row);
    box_
}

/// The panel shows while one of its sections does
unsafe fn update_visible(props: *mut Props) {
    gtk::gtk_widget_set_visible((*props).box_,
                                (gtk::gtk_widget_get_visible((*props).shape_box) != 0
                                    || gtk::gtk_widget_get_visible((*props).selection_box) != 0)
                                    as Gboolean);
}

/// Show the shape section with style selected; with_fill: the fill row
/// (closed shapes)
///
/// # Safety
/// `props` NULL or a panel, `style` NULL or a style.
#[no_mangle]
pub unsafe extern "C" fn canvas_props_show_shape(props: *mut Props, style: *const CanvasShapeStyle,
                                                 with_fill: Gboolean) {
    if props.is_null() || style.is_null() {
        return;
    }
    (*props).updating = TRUE;
    (*props).style = *style;
    (*props).style.stroke_color = canvas_props_color_name((*style).stroke_color);
    let current = CStr::from_ptr((*props).style.stroke_color);
    for (i, (name, _)) in COLORS.iter().enumerate() {
        if *name == current {
            gtk::gtk_toggle_button_set_active((*props).colors[i].cast(), TRUE);
        }
    }
    for (i, (fill, _)) in FILLS.iter().enumerate() {
        if *fill == (*style).fill {
            gtk::gtk_toggle_button_set_active((*props).fills[i].cast(), TRUE);
        }
    }
    // The nearest width (notes may hold others)
    let sw = (*style).stroke_width;
    let mut best = 0;
    for i in 1..WIDTHS.len() {
        if (WIDTHS[i].0 - sw).abs() < (WIDTHS[best].0 - sw).abs() {
            best = i;
        }
    }
    gtk::gtk_toggle_button_set_active((*props).widths[best].cast(), TRUE);
    gtk::gtk_toggle_button_set_active((*props).styles[if (*style).rough != 0 { 0 } else { 1 }].cast(), TRUE);
    (*props).updating = FALSE;

    gtk::gtk_widget_set_visible((*props).fill_row, with_fill);
    gtk::gtk_widget_set_visible((*props).shape_box, TRUE);
    update_visible(props);
}

/// Hide the shape section
///
/// # Safety
/// `props` NULL or a panel.
#[no_mangle]
pub unsafe extern "C" fn canvas_props_hide_shape(props: *mut Props) {
    if props.is_null() {
        return;
    }
    gtk::gtk_widget_set_visible((*props).shape_box, FALSE);
    update_visible(props);
}

// --- Selection section: align, layers, lock, group, crop ------------------

unsafe extern "C" fn on_align_clicked(btn: *mut gtk::GtkButton, data: *mut c_void) {
    let props = data as *mut Props;
    let op = get_int(btn.cast(), c"value");
    if let Some(f) = (*props).cbs.on_align {
        f(op, (*props).user_data);
    }
}

unsafe extern "C" fn on_order_clicked(btn: *mut gtk::GtkButton, data: *mut c_void) {
    let props = data as *mut Props;
    let where_ = get_int(btn.cast(), c"value");
    if let Some(f) = (*props).cbs.on_order {
        f(where_, (*props).user_data);
    }
}

unsafe extern "C" fn on_lock_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    let props = data as *mut Props;
    if let Some(f) = (*props).cbs.on_lock {
        f((*props).user_data);
    }
}

unsafe extern "C" fn on_group_clicked(btn: *mut gtk::GtkButton, data: *mut c_void) {
    let props = data as *mut Props;
    let group = (get_int(btn.cast(), c"value") != 0) as Gboolean;
    if let Some(f) = (*props).cbs.on_group {
        f(group, (*props).user_data);
    }
}

unsafe extern "C" fn on_crop_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    let props = data as *mut Props;
    if let Some(f) = (*props).cbs.on_crop {
        f((*props).user_data);
    }
}

type Clicked = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);

/// Icon button (lookin-<icon>); value: what it applies, given to cb
unsafe fn action_button(props: *mut Props, icon: &CStr, tip: &CStr, value: c_int, cb: Clicked) -> *mut Widget {
    let b = gtk::gtk_button_new();
    gtk::gtk_button_set_child(b.cast(), icon_image_new(icon.as_ptr()));
    gtk::gtk_widget_add_css_class(b, c"canvas-prop".as_ptr());
    gtk::gtk_widget_set_focus_on_click(b, FALSE);
    gtk::gtk_widget_set_focusable(b, FALSE);
    gtk::gtk_widget_set_tooltip_text(b, gettext(tip));
    set_int(b, c"value", value);
    connect(b.cast(), c"clicked", cb, props.cast());
    b
}

unsafe fn align_section(props: *mut Props) -> *mut Widget {
    let box_ = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    append(box_, section_title(N_(c"Align")));
    // Horizontal ones, then vertical ones
    for chunk in ALIGNS.chunks(3) {
        let row = row_new();
        for (op, icon, tip) in chunk {
            append(row, action_button(props, icon, tip, *op, on_align_clicked));
        }
        append(box_, row);
    }
    append(box_, section_title(N_(c"Distribute")));
    let row = row_new();
    for (i, (op, icon, tip)) in DISTRIBUTES.iter().enumerate() {
        (*props).distributes[i] = action_button(props, icon, tip, *op, on_align_clicked);
        append(row, (*props).distributes[i]);
    }
    append(box_, row);
    gtk::gtk_widget_set_visible(box_, FALSE);
    box_
}

unsafe fn selection_section(props: *mut Props) -> *mut Widget {
    let box_ = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    (*props).align_box = align_section(props);
    append(box_, (*props).align_box);

    append(box_, section_title(N_(c"Layers")));
    let mut row = row_new();
    for (where_, icon, tip) in ORDERS {
        append(row, action_button(props, icon, tip, where_, on_order_clicked));
    }
    append(box_, row);

    append(box_, section_title(N_(c"Actions")));
    row = row_new();
    (*props).lock = action_button(props, c"canvas-lock", N_(c"Lock (Ctrl+Shift+K)"), 0, on_lock_clicked);
    append(row, (*props).lock);
    (*props).group = action_button(props, c"canvas-group", N_(c"Group (Ctrl+G)"), 1, on_group_clicked);
    append(row, (*props).group);
    (*props).ungroup = action_button(props, c"canvas-ungroup", N_(c"Ungroup (Ctrl+Shift+G)"), 0, on_group_clicked);
    append(row, (*props).ungroup);
    (*props).crop = action_button(props, c"canvas-crop", N_(c"Crop Picture"), 0, on_crop_clicked);
    append(row, (*props).crop);
    append(box_, row);
    gtk::gtk_widget_set_visible(box_, FALSE);
    box_
}

/// # Safety
/// `props` NULL or a panel, `sel` NULL or a selection.
#[no_mangle]
pub unsafe extern "C" fn canvas_props_show_selection(props: *mut Props, sel: *const CanvasPropsSelection) {
    if props.is_null() {
        return;
    }
    let shown = !sel.is_null() && (*sel).selected > 0;
    if shown {
        for d in (*props).distributes {
            gtk::gtk_widget_set_sensitive(d, ((*sel).movable >= 3) as Gboolean);
        }
        gtk::gtk_widget_set_visible((*props).align_box, ((*sel).movable >= 2) as Gboolean);
        let locked = (*sel).locked != 0;
        gtk::gtk_button_set_child((*props).lock.cast(),
                                  icon_image_new(if locked { c"canvas-unlock" } else { c"canvas-lock" }.as_ptr()));
        let tip = if locked { tr("Unlock (Ctrl+Shift+K)") } else { tr("Lock (Ctrl+Shift+K)") };
        gtk::gtk_widget_set_tooltip_text((*props).lock, tip.as_ptr());
        gtk::gtk_widget_set_visible((*props).group, (*sel).groupable);
        gtk::gtk_widget_set_visible((*props).ungroup, (*sel).grouped);
        gtk::gtk_widget_set_visible((*props).crop, (*sel).picture);
    }
    gtk::gtk_widget_set_visible((*props).selection_box, shown as Gboolean);
    update_visible(props);
}

/// # Safety
/// `cbs` NULL or callbacks.
#[no_mangle]
pub unsafe extern "C" fn canvas_props_new(cbs: *const CanvasPropsCallbacks, user_data: *mut c_void) -> *mut Props {
    adopt();
    ensure_css();
    let props = gl::g_malloc0(std::mem::size_of::<Props>()) as *mut Props;
    if !cbs.is_null() {
        (*props).cbs = *cbs;
    }
    (*props).user_data = user_data;
    canvas_props_default_style(&mut (*props).style);

    (*props).box_ = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class((*props).box_, c"canvas-props".as_ptr());
    gtk::gtk_widget_set_halign((*props).box_, gtk::GTK_ALIGN_END);
    gtk::gtk_widget_set_valign((*props).box_, gtk::GTK_ALIGN_START);
    (*props).shape_box = shape_section(props);
    append((*props).box_, (*props).shape_box);
    (*props).selection_box = selection_section(props);
    append((*props).box_, (*props).selection_box);
    gtk::gtk_widget_set_visible((*props).box_, FALSE);
    props
}

/// # Safety
/// `props` NULL or a panel.
#[no_mangle]
pub unsafe extern "C" fn canvas_props_get_widget(props: *mut Props) -> *mut Widget {
    if props.is_null() {
        null_mut()
    } else {
        (*props).box_
    }
}

/// # Safety
/// `props` NULL or a panel.
#[no_mangle]
pub unsafe extern "C" fn canvas_props_free(props: *mut Props) {
    gl::g_free(props.cast());
}
