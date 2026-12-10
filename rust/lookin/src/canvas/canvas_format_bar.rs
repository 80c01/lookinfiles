//! Text format bar of the Canvas page (src/canvas/canvas_format_bar.h): one
//! row floating just above the text box being edited or selected (below it
//! when there is no room), over the page overlay. Paragraph style, bold /
//! italic / underline / strikethrough, more styles, text colour, centred
//! lines, lists, checkbox, indent.
//!
//! Written on the C API of GTK, as the C was.

use crate::canvas::canvas_float::{canvas_float_add_separator, canvas_float_button, canvas_float_free,
                                  canvas_float_new, canvas_float_show_for, CanvasFloat};
use crate::canvas::canvas_page_private::*;
use crate::gettext::N_;
use crate::gtk_glue::adopt;
use crate::theme::icons::icon_image_new;
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = gl::gboolean;
type Clicked = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);

extern "C" {
    fn g_dgettext(domain: *const c_char, msgid: *const c_char) -> *const c_char;
}

unsafe fn gettext(msgid: &CStr) -> *const c_char {
    g_dgettext(c"lookinfiles".as_ptr(), msgid.as_ptr())
}

/// Text colours: style flags, and the palette role showing them
const TEXT_COLORS: [(c_uint, &CStr, &CStr); 5] = [
    (CANVAS_STYLE_MUTED, c"fg_subtle", N_(c"Grey Text")),
    (CANVAS_STYLE_ACCENT, c"accent", N_(c"Accent Text")),
    (CANVAS_STYLE_DANGER, c"error", N_(c"Red Text")),
    (CANVAS_STYLE_SUCCESS, c"success", N_(c"Green Text")),
    (CANVAS_STYLE_WARNING, c"warning", N_(c"Yellow Text")),
];

#[repr(C)]
pub struct CanvasFormatBarImpl {
    box_: *mut Widget,
    floating: *mut CanvasFloat,
    cbs: CanvasFormatBarCallbacks,
    user_data: *mut c_void,
    style_buttons: *mut gl::GPtrArray, // the buttons toggling one style flag
    center_button: *mut Widget,
}

type Bar = CanvasFormatBarImpl;

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    let mut css = String::from(".canvas-fmt-swatch { min-width: 14px; min-height: 14px; border-radius: 50%; }");
    for (_, color, _) in TEXT_COLORS {
        let c = color.to_str().unwrap_or_default();
        css.push_str(&format!(".canvas-fmt-c-{c} {{ background-color: @{c}; }}"));
    }
    let css = CString::new(css).unwrap_or_default();
    // SAFETY: a C string
    unsafe { theme_add_css(css.as_ptr()) };
}

// --- Buttons ---------------------------------------------------------------

unsafe fn get_int(object: *mut c_void, key: &CStr) -> c_int {
    gobject::g_object_get_data(object.cast(), key.as_ptr()) as isize as c_int
}

unsafe fn set_int(object: *mut Widget, key: &CStr, v: c_int) {
    gobject::g_object_set_data(object.cast(), key.as_ptr(), v as isize as *mut c_void);
}

unsafe fn popdown(item: *mut Widget) {
    let pop = gtk::gtk_widget_get_ancestor(item, gtk::gtk_popover_get_type());
    if !pop.is_null() {
        gtk::gtk_popover_popdown(pop.cast());
    }
}

unsafe extern "C" fn on_style_clicked(btn: *mut gtk::GtkButton, data: *mut c_void) {
    let bar = data as *mut Bar;
    popdown(btn.cast());
    let flag = get_int(btn.cast(), c"style-flag") as c_uint;
    if let Some(f) = (*bar).cbs.on_style {
        f(flag, (*bar).user_data);
    }
}

unsafe extern "C" fn on_preset_clicked(btn: *mut gtk::GtkButton, data: *mut c_void) {
    let bar = data as *mut Bar;
    popdown(btn.cast());
    let preset = get_int(btn.cast(), c"preset");
    if let Some(f) = (*bar).cbs.on_preset {
        f(preset, (*bar).user_data);
    }
}

unsafe extern "C" fn on_list_clicked(btn: *mut gtk::GtkButton, data: *mut c_void) {
    let bar = data as *mut Bar;
    let prefix = gobject::g_object_get_data(btn.cast(), c"list-prefix".as_ptr()) as *const c_char;
    if let Some(f) = (*bar).cbs.on_list {
        f(prefix, (*bar).user_data);
    }
}

unsafe extern "C" fn on_checkbox_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    let bar = data as *mut Bar;
    if let Some(f) = (*bar).cbs.on_checkbox {
        f((*bar).user_data);
    }
}

unsafe extern "C" fn on_center_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    let bar = data as *mut Bar;
    if let Some(f) = (*bar).cbs.on_center {
        f((*bar).user_data);
    }
}

unsafe extern "C" fn on_indent_clicked(btn: *mut gtk::GtkButton, data: *mut c_void) {
    let bar = data as *mut Bar;
    let step = get_int(btn.cast(), c"indent-step");
    if let Some(f) = (*bar).cbs.on_indent {
        f(step, (*bar).user_data);
    }
}

unsafe fn swatch_new(color: &CStr) -> *mut Widget {
    let dot = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_add_css_class(dot, c"canvas-fmt-swatch".as_ptr());
    let cls = CString::new(format!("canvas-fmt-c-{}", color.to_str().unwrap_or_default())).unwrap_or_default();
    gtk::gtk_widget_add_css_class(dot, cls.as_ptr());
    gtk::gtk_widget_set_halign(dot, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_valign(dot, gtk::GTK_ALIGN_CENTER);
    dot
}

/// Buttons never take the focus: the text keeps it
unsafe fn action_button(child: *mut Widget, tip: &CStr, cb: Clicked, bar: *mut Bar) -> *mut Widget {
    canvas_float_button(child, tip.as_ptr(), Some(std::mem::transmute::<Clicked, unsafe extern "C" fn()>(cb)),
                        bar.cast())
}

unsafe fn style_button(icon: &CStr, tip: &CStr, flag: c_uint, bar: *mut Bar) -> *mut Widget {
    let b = action_button(icon_image_new(icon.as_ptr()), tip, on_style_clicked, bar);
    set_int(b, c"style-flag", flag as c_int);
    gl::g_ptr_array_add((*bar).style_buttons, b.cast());
    b
}

/// Menu button; its popover box is filled by the caller
unsafe fn menu_button(child: *mut Widget, tip: &CStr, pop_box: &mut *mut Widget, o: gtk::GtkOrientation)
                      -> *mut Widget {
    let mb = gtk::gtk_menu_button_new();
    gtk::gtk_menu_button_set_child(mb.cast(), child);
    gtk::gtk_menu_button_set_has_frame(mb.cast(), FALSE);
    gtk::gtk_widget_add_css_class(mb, c"canvas-fmt".as_ptr());
    gtk::gtk_widget_set_focus_on_click(mb, FALSE);
    gtk::gtk_widget_set_tooltip_text(mb, gettext(tip));
    let pop = gtk::gtk_popover_new();
    *pop_box = gtk::gtk_box_new(o, 2);
    gtk::gtk_popover_set_child(pop.cast(), *pop_box);
    gtk::gtk_menu_button_set_popover(mb.cast(), pop.cast());
    mb
}

unsafe fn pop_item(pop_box: *mut Widget, label: &CStr, cb: Clicked, bar: *mut Bar) -> *mut Widget {
    let item = gtk::gtk_button_new_with_label(gettext(label));
    gtk::gtk_button_set_has_frame(item.cast(), FALSE);
    gtk::gtk_widget_add_css_class(item, c"canvas-pop-item".as_ptr());
    gtk::gtk_label_set_xalign(gtk::gtk_button_get_child(item.cast()).cast(), 0.0);
    connect(item.cast(), c"clicked", cb, bar.cast());
    gtk::gtk_box_append(pop_box.cast(), item);
    item
}

unsafe fn build(bar: *mut Bar, row: *mut Widget) {
    let mut pop_box: *mut Widget = null_mut();
    let presets = menu_button(icon_image_new(c"format-text-rich".as_ptr()),
                              N_(c"Paragraph Style (Ctrl+Alt+1, 2, 0, Q)"), &mut pop_box, gtk::GTK_ORIENTATION_VERTICAL);
    let preset_items: [(&CStr, CanvasPreset); 4] = [
        (N_(c"Heading 1"), CANVAS_PRESET_H1),
        (N_(c"Heading 2"), CANVAS_PRESET_H2),
        (N_(c"Body Text"), CANVAS_PRESET_BODY),
        (N_(c"Quote"), CANVAS_PRESET_QUOTE),
    ];
    for (name, preset) in preset_items {
        let item = pop_item(pop_box, name, on_preset_clicked, bar);
        set_int(item, c"preset", preset);
    }
    gtk::gtk_box_append(row.cast(), presets);
    canvas_float_add_separator(row);
    gtk::gtk_box_append(row.cast(), style_button(c"format-text-bold", N_(c"Bold (Ctrl+B)"), CANVAS_STYLE_BOLD, bar));
    gtk::gtk_box_append(row.cast(),
                        style_button(c"format-text-italic", N_(c"Italic (Ctrl+I)"), CANVAS_STYLE_ITALIC, bar));
    gtk::gtk_box_append(row.cast(), style_button(c"format-text-underline", N_(c"Underline (Ctrl+U)"),
                                                 CANVAS_STYLE_UNDERLINE, bar));
    gtk::gtk_box_append(row.cast(), style_button(c"format-text-strikethrough", N_(c"Strikethrough (Ctrl+Shift+S)"),
                                                 CANVAS_STYLE_STRIKE, bar));

    let colors = menu_button(swatch_new(c"accent"), N_(c"Text Color"), &mut pop_box, gtk::GTK_ORIENTATION_HORIZONTAL);
    for (flag, color, tip) in TEXT_COLORS {
        let sw = action_button(swatch_new(color), tip, on_style_clicked, bar);
        set_int(sw, c"style-flag", flag as c_int);
        gtk::gtk_box_append(pop_box.cast(), sw);
    }
    gtk::gtk_box_append(row.cast(), colors);

    let more = menu_button(icon_image_new(c"view-more".as_ptr()), N_(c"More Styles"), &mut pop_box,
                           gtk::GTK_ORIENTATION_VERTICAL);
    let more_items: [(&CStr, c_uint); 6] = [
        (N_(c"Highlight (Ctrl+H)"), CANVAS_STYLE_HIGHLIGHT),
        (N_(c"Code (Ctrl+E)"), CANVAS_STYLE_CODE),
        (N_(c"Serif Font"), CANVAS_STYLE_SERIF),
        (N_(c"Monospace Font"), CANVAS_STYLE_MONO),
        (N_(c"Small Size"), CANVAS_STYLE_SMALL),
        (N_(c"Large Size"), CANVAS_STYLE_LARGE),
    ];
    for (name, flag) in more_items {
        let item = pop_item(pop_box, name, on_style_clicked, bar);
        set_int(item, c"style-flag", flag as c_int);
    }
    gtk::gtk_box_append(row.cast(), more);
    canvas_float_add_separator(row);

    (*bar).center_button = action_button(icon_image_new(c"format-justify-center".as_ptr()), N_(c"Center Text"),
                                         on_center_clicked, bar);
    gtk::gtk_box_append(row.cast(), (*bar).center_button);
    canvas_float_add_separator(row);

    let b = action_button(icon_image_new(c"view-list-bullet".as_ptr()), N_(c"Bullet List"), on_list_clicked, bar);
    gobject::g_object_set_data(b.cast(), c"list-prefix".as_ptr(), c"- ".as_ptr() as *mut c_void);
    gtk::gtk_box_append(row.cast(), b);
    let b = action_button(icon_image_new(c"view-list-ordered".as_ptr()), N_(c"Numbered List"), on_list_clicked, bar);
    gobject::g_object_set_data(b.cast(), c"list-prefix".as_ptr(), c"1. ".as_ptr() as *mut c_void);
    gtk::gtk_box_append(row.cast(), b);
    gtk::gtk_box_append(row.cast(), action_button(icon_image_new(c"object-select".as_ptr()),
                                                  N_(c"Task Checkbox (Ctrl+Space)"), on_checkbox_clicked, bar));
    let b = action_button(icon_image_new(c"format-indent-less".as_ptr()), N_(c"Decrease Indent"), on_indent_clicked,
                          bar);
    set_int(b, c"indent-step", -1);
    gtk::gtk_box_append(row.cast(), b);
    let b = action_button(icon_image_new(c"format-indent-more".as_ptr()), N_(c"Increase Indent"), on_indent_clicked,
                          bar);
    set_int(b, c"indent-step", 1);
    gtk::gtk_box_append(row.cast(), b);
}

/// Show the bar next to target (a block frame on the page); it follows the
/// block while it moves, the view scrolls or zooms. NULL hides it.
///
/// # Safety
/// NULL or a bar; target NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn canvas_format_bar_show_for(bar: *mut Bar, target: *mut Widget) {
    if !bar.is_null() {
        canvas_float_show_for((*bar).floating, target);
    }
}

/// A button shown pressed (on) or not
unsafe fn set_pressed(b: *mut Widget, on: bool) {
    if on {
        gtk::gtk_widget_set_state_flags(b, gtk::GTK_STATE_FLAG_CHECKED, FALSE);
    } else {
        gtk::gtk_widget_unset_state_flags(b, gtk::GTK_STATE_FLAG_CHECKED);
    }
    let tristate = if on { gtk::GTK_ACCESSIBLE_TRISTATE_TRUE } else { gtk::GTK_ACCESSIBLE_TRISTATE_FALSE };
    gtk::gtk_accessible_update_state(b.cast(), gtk::GTK_ACCESSIBLE_STATE_PRESSED, tristate, -1 as c_int);
}

/// Show the style buttons whose flag is in styles as pressed
///
/// # Safety
/// NULL or a bar.
#[no_mangle]
pub unsafe extern "C" fn canvas_format_bar_set_styles(bar: *mut Bar, styles: c_uint) {
    if bar.is_null() {
        return;
    }
    for i in 0..(*(*bar).style_buttons).len {
        let b = *(*(*bar).style_buttons).pdata.add(i as usize) as *mut Widget;
        let flag = get_int(b.cast(), c"style-flag") as c_uint;
        set_pressed(b, styles & flag != 0);
    }
}

/// Show the Center Text button as pressed when the text box is centred
///
/// # Safety
/// NULL or a bar.
#[no_mangle]
pub unsafe extern "C" fn canvas_format_bar_set_centered(bar: *mut Bar, centered: Gboolean) {
    if !bar.is_null() {
        set_pressed((*bar).center_button, centered != FALSE);
    }
}

/// # Safety
/// `cbs` NULL or callbacks, called with user_data.
#[no_mangle]
pub unsafe extern "C" fn canvas_format_bar_new(cbs: *const CanvasFormatBarCallbacks, user_data: *mut c_void)
                                               -> *mut Bar {
    adopt();
    ensure_css();
    let bar = gl::g_malloc0(std::mem::size_of::<Bar>()) as *mut Bar;
    if !cbs.is_null() {
        (*bar).cbs = *cbs;
    }
    (*bar).user_data = user_data;
    (*bar).style_buttons = gl::g_ptr_array_new();
    (*bar).box_ = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 1);
    (*bar).floating = canvas_float_new((*bar).box_);
    build(bar, (*bar).box_);
    bar
}

/// The bar, to add as an overlay of the GtkOverlay over the page
///
/// # Safety
/// NULL or a bar.
#[no_mangle]
pub unsafe extern "C" fn canvas_format_bar_get_widget(bar: *mut Bar) -> *mut Widget {
    if bar.is_null() {
        null_mut()
    } else {
        (*bar).box_
    }
}

/// # Safety
/// NULL or a bar of canvas_format_bar_new(), not used after.
#[no_mangle]
pub unsafe extern "C" fn canvas_format_bar_free(bar: *mut Bar) {
    if bar.is_null() {
        return;
    }
    canvas_float_free((*bar).floating);
    gl::g_ptr_array_unref((*bar).style_buttons);
    gl::g_free(bar.cast());
}
