//! The cells of a Jupyter notebook tab (see ipynb_tab_private.rs): each cell
//! built from the notebook (its head: prompt, type, run time, actions; its
//! source view; a Markdown cell's rendered view; a code cell's outputs),
//! shown again after a run, built again after a change of their number,
//! order or type, the scroll position kept across that
//!
//! Written on the C API of GTK, as the C was.

use crate::gettext::tr_static;
use crate::glib::{g_strdup_printf, Gboolean};
use crate::jupyter::ipynb_complete::{ipynb_complete_attach, ipynb_complete_hide};
use crate::jupyter::ipynb_doc::*;
use crate::jupyter::ipynb_doc_outputs::ipynb_doc_cell_outputs;
use crate::jupyter::ipynb_fold::{ipynb_fold_add_heading, ipynb_fold_add_source, ipynb_fold_apply,
                                 ipynb_fold_cycle_all, ipynb_fold_outputs_wrap, ipynb_fold_refresh_outputs,
                                 ipynb_fold_reveal, ipynb_fold_source_note, ipynb_fold_toggle_section};
use crate::jupyter::ipynb_menu::{ipynb_menu_add_text, ipynb_menu_attach};
use crate::jupyter::ipynb_outline::ipynb_outline_cell_level;
use crate::jupyter::ipynb_output::{ipynb_output_new, IpynbOutput};
use crate::jupyter::ipynb_run::{ipynb_run_from, ipynb_run_range, ipynb_run_state};
use crate::jupyter::ipynb_select::{ipynb_select_add_head, ipynb_select_delete, ipynb_select_move,
                                   ipynb_select_set_type, ipynb_select_show};
use crate::jupyter::ipynb_tab::{ipynb_tab_update_info, tab_shown};
use crate::jupyter::ipynb_tab_private::*;
use crate::jupyter::ipynb_tagbar::ipynb_tagbar_cursor_moved;
use crate::theme::icons::icon_button_new;
use crate::theme::text_style::{apply_buffer_language, set_view_monospace};
use crate::theme::text_tags::{text_tag_create, TagVal};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr};
use std::mem::MaybeUninit;
use std::ptr::{null, null_mut};
use crate::markup::markdown::{ensure_markdown_tags, render_markdown_to_buffer};

type Widget = gtk::GtkWidget;
type Clicked = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);

pub(crate) const CELL_INDEX_KEY: &CStr = c"lookin-ipynb-cell";
const CELL_PROMPT_KEY: &CStr = c"lookin-ipynb-prompt"; // on a cell's view: its In [n] label
const CELL_TIME_KEY: &CStr = c"lookin-ipynb-time"; // on a code cell's view: its run time label
const CELL_OUTPUTS_KEY: &CStr = c"lookin-ipynb-outputs"; // on a cell's view: its outputs box
const CELL_RENDERED_KEY: &CStr = c"lookin-ipynb-rendered"; // on a Markdown cell's view: its rendered view
const CELL_TYPE_KEY: &CStr = c"lookin-ipynb-cell-type";
const MAX_OUTPUT_LINES: c_uint = 200;

#[cfg(have_gsv)]
extern "C" {
    fn gtk_source_buffer_new(table: *mut gtk::GtkTextTagTable) -> *mut gtk::GtkTextBuffer;
    fn gtk_source_view_new_with_buffer(buffer: *mut gtk::GtkTextBuffer) -> *mut Widget;
}

unsafe fn doc(t: &IpynbTab) -> *mut IpynbDoc {
    let t = std::ptr::from_ref(t).cast_mut();
    (*t).doc.get().cast()
}

unsafe extern "C" fn on_rebuild_idle(data: *mut c_void) -> Gboolean {
    let t = data as *mut IpynbTab;
    (*t).rebuild_source.set(0);
    if (*t).closed.get() == 0 {
        rebuild(&*t);
    }
    0
}

/// Build the cells again once the signal being handled is over (after a
/// change of their number, order or type), then focus the cell at focus
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_tab_queue_rebuild(t: &IpynbTab, focus: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    (*t).focus_after.set(focus);
    if (*t).rebuild_source.get() == 0 {
        (*t).rebuild_source.set(gl::g_idle_add(Some(on_rebuild_idle), t.cast()));
    }
}

/// Build every cell again (the kernel's language changed)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_tab_rebuild_cells(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    ipynb_tab_queue_rebuild(&*t, (*t).current.get());
}

/// The rendered view of the Markdown cell at index when it is shown, else NULL
unsafe fn shown_rendered(t: &IpynbTab, index: c_uint) -> *mut Widget {
    let t = std::ptr::from_ref(t).cast_mut();
    if index >= n_views(&*t) {
        return null_mut();
    }
    let rendered = get_data(view_index(&*t, index).cast(), CELL_RENDERED_KEY) as *mut Widget;
    if !rendered.is_null() && gtk::gtk_widget_get_visible(rendered) != 0 {
        rendered
    } else {
        null_mut()
    }
}

/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_tab_focus_cell(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    if n_views(&*t) == 0 {
        return;
    }
    let index = index.min(n_views(&*t) - 1);
    ipynb_fold_reveal(&*t, index);
    let rendered = shown_rendered(&*t, index);
    let note = ipynb_fold_source_note(&*t, index);
    gtk::gtk_widget_grab_focus(if !rendered.is_null() {
        rendered
    } else if let Some(note) = &note {
        gtk4::glib::object::ObjectType::as_ptr(note)
    } else {
        view_index(&*t, index)
    });
}

unsafe fn cell_index(object: *mut c_void) -> c_uint {
    get_data(object, CELL_INDEX_KEY) as usize as c_uint
}

unsafe fn set_cell_index(object: *mut c_void, index: c_uint) {
    set_data(object, CELL_INDEX_KEY, index as usize as *mut c_void);
}

// --- Rendered Markdown cells ---

/// Show the Markdown cell at index rendered, or as its source (focused)
unsafe fn show_markdown(t: &IpynbTab, index: c_uint, render: bool) {
    let t = std::ptr::from_ref(t).cast_mut();
    if index >= n_views(&*t) {
        return;
    }
    let view = view_index(&*t, index);
    let rendered = get_data(view.cast(), CELL_RENDERED_KEY) as *mut Widget;
    if rendered.is_null() {
        return;
    }
    let mut render = render;
    let key = (*t).doc.borrow().cell_key(index);
    let source = ipynb_doc_cell_markdown(doc(&*t), index);
    let valid = gl::g_utf8_make_valid(source, -1);
    gl::g_free(source.cast());
    // An empty cell has nothing to show: it stays as source
    let blank = CStr::from_ptr(valid).to_bytes().iter().all(|&c| crate::glib::is_space(c));
    if blank {
        render = false;
    }
    if render {
        (*t).editing.remove(key);
        let buffer = gtk::gtk_text_view_get_buffer(rendered.cast());
        render_markdown_to_buffer(&gtk4::glib::translate::from_glib_none(buffer), Option::as_ref(&*gtk4::glib::translate::from_glib_borrow::<_, Option<gtk4::TextView>>(rendered.cast::<gtk::GtkTextView>())),
                                  crate::glib::cstr(valid).unwrap_or_default(), crate::glib::cstr((*t).path.get()), false, None, 0);
        // A heading on the first line: no space above it, under the cell bar
        let mut start = MaybeUninit::<gtk::GtkTextIter>::zeroed();
        gtk::gtk_text_buffer_get_start_iter(buffer, start.as_mut_ptr());
        let start = start.assume_init();
        let mut end = start;
        gtk::gtk_text_iter_forward_to_line_end(&mut end);
        gtk::gtk_text_buffer_apply_tag_by_name(buffer, c"ipynb_first_line".as_ptr(), &start, &end);
        ipynb_fold_apply(&*t); // its headings may have changed
    } else {
        (*t).editing.add(key);
    }
    gl::g_free(valid.cast());
    let had_focus = gtk::gtk_widget_has_focus(view) != 0 || gtk::gtk_widget_has_focus(rendered) != 0;
    gtk::gtk_widget_set_visible(view, (!render) as Gboolean);
    gtk::gtk_widget_set_visible(rendered, render as Gboolean);
    gtk::gtk_widget_set_visible(gtk::gtk_widget_get_parent(rendered), render as Gboolean);
    if had_focus || !render {
        gtk::gtk_widget_grab_focus(if render { rendered } else { view });
    }
}

/// Show the Markdown cell at index rendered (it was run)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_tab_render_cell(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    show_markdown(&*t, index, true);
}

/// Double click on a rendered cell: edit its source
unsafe extern "C" fn on_rendered_pressed(gesture: *mut gtk::GtkGestureClick, n_press: c_int, _x: c_double,
                                         _y: c_double, data: *mut c_void) {
    if n_press != 2 {
        return;
    }
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    let rendered = gtk::gtk_event_controller_get_widget(gesture.cast());
    show_markdown(&*(data.cast()), cell_index(rendered.cast()), false);
}

fn key(k: c_int) -> c_uint {
    k as c_uint
}

/// The modifiers of the keys of the tab
pub(crate) fn key_mods(state: gdk::GdkModifierType) -> gdk::GdkModifierType {
    state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK | gdk::GDK_SUPER_MASK)
}

/// Enter on a rendered cell: edit its source; Tab: fold its section,
/// Shift+Tab: every section
unsafe extern "C" fn on_rendered_key(ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                     state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let t = data as *mut IpynbTab;
    let mods = key_mods(state);
    let rendered = gtk::gtk_event_controller_get_widget(ctrl.cast());
    let index = cell_index(rendered.cast());
    if keyval == key(gdk::GDK_KEY_ISO_Left_Tab) || (keyval == key(gdk::GDK_KEY_Tab) && mods == gdk::GDK_SHIFT_MASK) {
        ipynb_fold_cycle_all(&*t);
        return 1;
    }
    if keyval == key(gdk::GDK_KEY_Tab) && mods == 0 {
        if ipynb_outline_cell_level(doc(&*t).as_ref(), index) == 0 {
            return 0;
        }
        ipynb_fold_toggle_section(&*t, index);
        return 1;
    }
    if (keyval != key(gdk::GDK_KEY_Return) && keyval != key(gdk::GDK_KEY_KP_Enter)) || mods != 0 {
        return 0;
    }
    show_markdown(&*t, index, false);
    1
}

/// Insert a cell (the cells are built again, then it has the focus)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_tab_insert_cell(t: &IpynbTab, at: c_uint, kind: c_int) {
    let t = std::ptr::from_ref(t).cast_mut();
    let index = (*t).doc.borrow_mut().insert_cell(at, kind);
    ipynb_tab_mark_changed(&*t);
    ipynb_tab_queue_rebuild(&*t, index);
}

unsafe extern "C" fn on_source_changed(buffer: *mut gtk::GtkTextBuffer, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    if (*t).building.get() != 0 || (*t).closed.get() != 0 {
        return;
    }
    let mut start = MaybeUninit::<gtk::GtkTextIter>::zeroed();
    let mut end = MaybeUninit::<gtk::GtkTextIter>::zeroed();
    gtk::gtk_text_buffer_get_bounds(buffer, start.as_mut_ptr(), end.as_mut_ptr());
    let text = gtk::gtk_text_buffer_get_text(buffer, start.as_ptr(), end.as_ptr(), 0);
    ipynb_doc_set_source(doc(&*t), cell_index(buffer.cast()), text);
    gl::g_free(text.cast());
    ipynb_tab_mark_changed(&*t);
}

unsafe fn set_current(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    (*t).current.set(index);
    ipynb_select_show(&*t);
    for i in 0..n_views(&*t) {
        let cell = gtk::gtk_widget_get_parent(view_index(&*t, i));
        if i == index {
            gtk::gtk_widget_add_css_class(cell, c"ipynb-current".as_ptr());
        } else {
            gtk::gtk_widget_remove_css_class(cell, c"ipynb-current".as_ptr());
        }
    }
    ipynb_tagbar_cursor_moved(&*t);
}

unsafe extern "C" fn on_view_focus_enter(ctrl: *mut gtk::GtkEventControllerFocus, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    let index = cell_index(gtk::gtk_event_controller_get_widget(ctrl.cast()).cast());
    // Another cell focused, not to extend the selection: it is dropped
    if (*t).extending.get() == 0 && index != (*t).current.get() {
        (*t).anchor.set(0);
    }
    set_current(&*t, index);
}

unsafe fn track_focus(t: &IpynbTab, view: *mut Widget) {
    let t = std::ptr::from_ref(t).cast_mut();
    let focus = gtk::gtk_event_controller_focus_new();
    type Enter = unsafe extern "C" fn(*mut gtk::GtkEventControllerFocus, *mut c_void);
    connect(focus.cast(), c"enter", on_view_focus_enter as Enter, t.cast());
    gtk::gtk_widget_add_controller(view, focus);
}

/// widget (of the cell at index) focused: that cell is the current one
///
/// # Safety
/// `t` is a notebook tab, `widget` a widget.
pub unsafe fn ipynb_tab_track_focus(t: &IpynbTab, widget: *mut Widget, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    set_cell_index(widget.cast(), index);
    track_focus(&*t, widget);
}

/// The wheel over a rendered cell scrolls the cells: its own scrolled window
/// (horizontal only) would take the vertical wheel for itself (Shift+wheel
/// goes on, to a wide table)
unsafe extern "C" fn on_rendered_scroll(ctrl: *mut gtk::GtkEventControllerScroll, _dx: c_double, dy: c_double,
                                        data: *mut c_void) -> Gboolean {
    let t = data as *mut IpynbTab;
    let state = gtk::gtk_event_controller_get_current_event_state(ctrl.cast());
    if dy == 0.0 || (*t).scroll.get().is_null() || (state & gdk::GDK_SHIFT_MASK) != 0 {
        return 0;
    }
    let adj = gtk::gtk_scrolled_window_get_vadjustment((*t).scroll.get().cast());
    let page = gtk::gtk_adjustment_get_page_size(adj);
    // As GtkScrolledWindow does: a wheel step scrolls page^(2/3)
    let step = if gtk::gtk_event_controller_scroll_get_unit(ctrl) == gdk::GDK_SCROLL_UNIT_WHEEL {
        page.powf(2.0 / 3.0)
    } else {
        1.0
    };
    gtk::gtk_adjustment_set_value(adj, gtk::gtk_adjustment_get_value(adj) + dy * step);
    1
}

/// The rendered view of a Markdown cell (read only, focusable for the keys),
/// in a GtkScrolledWindow (its parent, hidden with it) that scrolls it
/// horizontally without a scrollbar: the tables of the Markdown renderer
/// follow the width of that window (markdown_table.c), so the view never
/// holds the cells wider than the tab
unsafe fn rendered_view_new(t: &IpynbTab, index: c_uint) -> *mut Widget {
    let t = std::ptr::from_ref(t).cast_mut();
    let rendered = gtk::gtk_text_view_new();
    gtk::gtk_widget_add_css_class(rendered, c"ipynb-rendered".as_ptr());
    gtk::gtk_text_view_set_editable(rendered.cast(), 0);
    gtk::gtk_text_view_set_cursor_visible(rendered.cast(), 0);
    gtk::gtk_text_view_set_wrap_mode(rendered.cast(), gtk::GTK_WRAP_WORD_CHAR);
    gtk::gtk_text_view_set_left_margin(rendered.cast(), 12);
    gtk::gtk_text_view_set_right_margin(rendered.cast(), 12);
    gtk::gtk_text_view_set_top_margin(rendered.cast(), 8);
    gtk::gtk_text_view_set_bottom_margin(rendered.cast(), 8);
    set_view_monospace(rendered, 0);
    let buffer = gtk::gtk_text_view_get_buffer(rendered.cast());
    ensure_markdown_tags(&gtk4::glib::translate::from_glib_none(buffer));
    // Created after the Markdown tags: it wins over their space above
    text_tag_create(&gtk4::glib::translate::from_glib_none(buffer), Some(c"ipynb_first_line"), true, &[(c"pixels-above-lines", TagVal::I(0))]);
    gtk::gtk_widget_set_tooltip_text(rendered, tr_static("Double-click or Enter to edit the Markdown"));
    set_cell_index(rendered.cast(), index);
    track_focus(&*t, rendered);
    // Capture: before the view's own double click (select a word)
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_event_controller_set_propagation_phase(click.cast(), gtk::GTK_PHASE_CAPTURE);
    type Pressed = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, c_double, c_double, *mut c_void);
    connect(click.cast(), c"pressed", on_rendered_pressed as Pressed, t.cast());
    gtk::gtk_widget_add_controller(rendered, click.cast());
    let keys = gtk::gtk_event_controller_key_new();
    type KeyPressed =
        unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType, *mut c_void) -> Gboolean;
    connect(keys.cast(), c"key-pressed", on_rendered_key as KeyPressed, t.cast());
    gtk::gtk_widget_add_controller(rendered, keys);
    gtk::gtk_widget_set_visible(rendered, 0);
    let frame = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(frame.cast(), gtk::GTK_POLICY_EXTERNAL, gtk::GTK_POLICY_NEVER);
    gtk::gtk_scrolled_window_set_propagate_natural_height(frame.cast(), 1);
    gtk::gtk_scrolled_window_set_child(frame.cast(), rendered);
    let wheel = gtk::gtk_event_controller_scroll_new(gtk::GTK_EVENT_CONTROLLER_SCROLL_VERTICAL);
    gtk::gtk_event_controller_set_propagation_phase(wheel, gtk::GTK_PHASE_CAPTURE);
    type Scroll = unsafe extern "C" fn(*mut gtk::GtkEventControllerScroll, c_double, c_double, *mut c_void) -> Gboolean;
    connect(wheel.cast(), c"scroll", on_rendered_scroll as Scroll, t.cast());
    gtk::gtk_widget_add_controller(frame, wheel);
    gtk::gtk_widget_set_visible(frame, 0);
    rendered
}

unsafe extern "C" fn on_type_chosen(item: *mut gtk::GtkButton, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    let popover = gtk::gtk_widget_get_ancestor(item.cast(), gtk::gtk_popover_get_type());
    if !popover.is_null() {
        gtk::gtk_popover_popdown(popover.cast());
    }
    let index = cell_index(item.cast());
    ipynb_select_set_type(&*t, index, get_data(item.cast(), CELL_TYPE_KEY) as isize as c_int);
}

/// The type of a cell: a menu button like the kernel one of the bar
unsafe fn type_menu_new(t: &IpynbTab, index: c_uint, current: c_int) -> *mut Widget {
    let t = std::ptr::from_ref(t).cast_mut();
    let types = [IPYNB_CELL_CODE, IPYNB_CELL_MARKDOWN, IPYNB_CELL_RAW];
    let names = [tr_static("Code"), tr_static("Markdown"), tr_static("Raw")];
    let button = gtk::gtk_menu_button_new();
    gtk::gtk_menu_button_set_has_frame(button.cast(), 0);
    gtk::gtk_menu_button_set_always_show_arrow(button.cast(), 1);
    gtk::gtk_widget_set_focusable(button, 0);
    gtk::gtk_widget_set_tooltip_text(button, tr_static("Cell Type"));
    let popover = gtk::gtk_popover_new();
    gtk::gtk_popover_set_has_arrow(popover.cast(), 0);
    let menu = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 1);
    for (i, &kind) in types.iter().enumerate() {
        if kind == current {
            gtk::gtk_menu_button_set_label(button.cast(), names[i]);
        }
        let item = gtk::gtk_button_new_with_label(names[i]);
        gtk::gtk_widget_add_css_class(item, c"flat".as_ptr());
        if kind == current {
            gtk::gtk_widget_add_css_class(item, c"menu-item-current".as_ptr());
        }
        let text = gtk::gtk_button_get_child(item.cast());
        if is_a(text.cast(), gtk::gtk_label_get_type()) {
            gtk::gtk_label_set_xalign(text.cast(), 0.0);
        }
        set_cell_index(item.cast(), index);
        set_data(item.cast(), CELL_TYPE_KEY, kind as isize as *mut c_void);
        connect(item.cast(), c"clicked", on_type_chosen as Clicked, t.cast());
        gtk::gtk_box_append(menu.cast(), item);
    }
    gtk::gtk_popover_set_child(popover.cast(), menu);
    gtk::gtk_menu_button_set_popover(button.cast(), popover.cast());
    button
}

unsafe extern "C" fn on_cell_run(button: *mut gtk::GtkButton, data: *mut c_void) {
    ipynb_run_range(&*(data.cast()), cell_index(button.cast()));
}

unsafe extern "C" fn on_cell_run_below(button: *mut gtk::GtkButton, data: *mut c_void) {
    ipynb_run_from(&*(data.cast()), cell_index(button.cast()));
}

unsafe extern "C" fn on_cell_up(button: *mut gtk::GtkButton, data: *mut c_void) {
    ipynb_select_move(&*(data.cast()), cell_index(button.cast()), -1);
}

unsafe extern "C" fn on_cell_down(button: *mut gtk::GtkButton, data: *mut c_void) {
    ipynb_select_move(&*(data.cast()), cell_index(button.cast()), 1);
}

unsafe extern "C" fn on_cell_add_above(button: *mut gtk::GtkButton, data: *mut c_void) {
    ipynb_tab_insert_cell(&*(data.cast()), cell_index(button.cast()), IPYNB_CELL_CODE);
}

unsafe extern "C" fn on_cell_add_below(button: *mut gtk::GtkButton, data: *mut c_void) {
    ipynb_tab_insert_cell(&*(data.cast()), cell_index(button.cast()).wrapping_add(1), IPYNB_CELL_CODE);
}

unsafe extern "C" fn on_cell_delete(button: *mut gtk::GtkButton, data: *mut c_void) {
    ipynb_select_delete(&*(data.cast()), cell_index(button.cast()));
}

unsafe fn cell_button(t: &IpynbTab, index: c_uint, icon: &CStr, tooltip: *const c_char, cb: Clicked) -> *mut Widget {
    let t = std::ptr::from_ref(t).cast_mut();
    let b = icon_button_new(icon.as_ptr(), tooltip);
    set_cell_index(b.cast(), index);
    connect(b.cast(), c"clicked", cb, t.cast());
    b
}

/// The file name the source is highlighted as: the kernel's extension, or
/// one for its language
unsafe fn code_name(t: &IpynbTab) -> *mut c_char {
    let t = std::ptr::from_ref(t).cast_mut();
    const KNOWN: [(&CStr, &CStr); 12] = [
        (c"python", c".py"),
        (c"r", c".r"),
        (c"julia", c".jl"),
        (c"javascript", c".js"),
        (c"typescript", c".ts"),
        (c"ruby", c".rb"),
        (c"bash", c".sh"),
        (c"c++", c".cpp"),
        (c"rust", c".rs"),
        (c"scala", c".scala"),
        (c"haskell", c".hs"),
        (c"octave", c".m"),
    ];
    let mut ext = ipynb_doc_file_extension(doc(&*t));
    let lang = ipynb_doc_language(doc(&*t));
    let mut i = 0;
    while ext.is_null() && !lang.is_null() && i < KNOWN.len() {
        if gl::g_ascii_strcasecmp(lang, KNOWN[i].0.as_ptr()) == 0 {
            ext = KNOWN[i].1.as_ptr();
        }
        i += 1;
    }
    if ext.is_null() {
        ext = c".py".as_ptr(); // most notebooks
    }
    gl::g_strconcat(c"cell".as_ptr(), if *ext == b'.' as c_char { c"".as_ptr() } else { c".".as_ptr() }, ext,
                    null::<c_char>())
}

/// Fill box (emptied first) with the outputs of the code cell at index,
/// under their Out [n] head (ipynb_fold.c); hidden without outputs, or
/// when folded
unsafe fn fill_outputs(t: &IpynbTab, index: c_uint, bx: *mut Widget) {
    let t = std::ptr::from_ref(t).cast_mut();
    loop {
        let child = gtk::gtk_widget_get_first_child(bx);
        if child.is_null() {
            break;
        }
        gtk::gtk_box_remove(bx.cast(), child);
    }
    let outputs = ipynb_doc_cell_outputs(doc(&*t), index, MAX_OUTPUT_LINES);
    let n = (*outputs).len;
    for i in 0..n as usize {
        let o = *(*outputs).pdata.add(i) as *const IpynbOutput;
        gtk::gtk_box_append(bx.cast(), gtk4::glib::object::ObjectType::as_ptr(&ipynb_output_new(o, (*t).root.get(), (*t).path.get())).cast());
    }
    ipynb_fold_refresh_outputs(&*t, index, n);
    gl::g_ptr_array_unref(outputs.cast());
}

/// The In [n] prompt of the code cell at index: [*] while it runs or waits
unsafe fn set_prompt(t: &IpynbTab, index: c_uint, label: *mut Widget) {
    let t = std::ptr::from_ref(t).cast_mut();
    let count = (*t).doc.borrow().execution_count(index);
    let prompt = if (*t).running.contains((*t).doc.borrow().cell_key(index)) {
        gl::g_strdup(c"In [*]:".as_ptr())
    } else if count >= 0 {
        g_strdup_printf(c"In [%d]:".as_ptr(), count)
    } else {
        gl::g_strdup(c"In [ ]:".as_ptr())
    };
    gtk::gtk_label_set_text(label.cast(), prompt);
    gl::g_free(prompt.cast());
}

/// The colour of each run state (IpynbRunState order)
const RUN_CLASSES: [&CStr; 5] = [c"", c"ipynb-run-waiting", c"ipynb-run-running", c"ipynb-run-ok", c"ipynb-run-error"];

unsafe fn set_run_class(label: *mut Widget, state: IpynbRunState) {
    for (i, class) in RUN_CLASSES.iter().enumerate().skip(1) {
        if i as IpynbRunState == state {
            gtk::gtk_widget_add_css_class(label, class.as_ptr());
        } else {
            gtk::gtk_widget_remove_css_class(label, class.as_ptr());
        }
    }
}

/// Show the run state of the code cell at index again (its prompt's colour,
/// the time in its head)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_tab_refresh_time(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    if index >= n_views(&*t) {
        return;
    }
    let view = view_index(&*t, index);
    let label = get_data(view.cast(), CELL_TIME_KEY) as *mut Widget;
    if label.is_null() {
        return;
    }
    let mut text: *mut c_char = null_mut();
    let state = ipynb_run_state(&*t, index, &mut text);
    gtk::gtk_label_set_text(label.cast(), if text.is_null() { c"".as_ptr() } else { text });
    gtk::gtk_widget_set_visible(label, (!text.is_null()) as Gboolean);
    gl::g_free(text.cast());
    set_run_class(label, state);
    let prompt = get_data(view.cast(), CELL_PROMPT_KEY) as *mut Widget;
    if !prompt.is_null() {
        set_run_class(prompt, state);
    }
}

/// Show the prompt and outputs of the cell at index again (after a run),
/// leaving its source and the other cells as they are
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_tab_refresh_cell(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    if index >= n_views(&*t) {
        return;
    }
    let view = view_index(&*t, index);
    let prompt = get_data(view.cast(), CELL_PROMPT_KEY) as *mut Widget;
    let outputs = get_data(view.cast(), CELL_OUTPUTS_KEY) as *mut Widget;
    if !prompt.is_null() {
        set_prompt(&*t, index, prompt);
    }
    if !outputs.is_null() {
        fill_outputs(&*t, index, outputs);
    }
    ipynb_tab_refresh_time(&*t, index);
}

unsafe extern "C" fn resize_view_idle(data: *mut c_void) -> Gboolean {
    gtk::gtk_widget_queue_resize(data.cast());
    0
}

unsafe extern "C" fn unref(data: *mut c_void) {
    gobject::g_object_unref(data.cast());
}

unsafe extern "C" fn on_view_map(view: *mut Widget, _data: *mut c_void) {
    gl::g_idle_add_full(gl::G_PRIORITY_DEFAULT_IDLE, Some(resize_view_idle), gobject::g_object_ref(view.cast()).cast(),
                        Some(unref));
}

unsafe extern "C" fn queue_resize(view: *mut Widget) {
    gtk::gtk_widget_queue_resize(view);
}

/// The cell at index, a reference the caller owns (not floating: the Rust
/// code of the cell's parts may take and drop references to it)
unsafe fn build_cell(t: &IpynbTab, index: c_uint) -> *mut Widget {
    let t = std::ptr::from_ref(t).cast_mut();
    let kind = (*t).doc.borrow().cell_type(index);
    let cell = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gobject::g_object_ref_sink(cell.cast());
    gtk::gtk_widget_add_css_class(cell, c"ipynb-cell".as_ptr());

    // Head: prompt, type, actions
    let head = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_add_css_class(head, c"ipynb-cell-head".as_ptr());
    let mut prompt = null_mut();
    if kind == IPYNB_CELL_CODE {
        prompt = gtk::gtk_label_new(null());
        set_prompt(&*t, index, prompt);
        gtk::gtk_box_append(head.cast(), prompt);
    }
    gtk::gtk_box_append(head.cast(), type_menu_new(&*t, index, kind));
    let spacer = gtk::gtk_label_new(null());
    gtk::gtk_widget_set_hexpand(spacer, 1);
    gtk::gtk_box_append(head.cast(), spacer);
    let mut time = null_mut();
    if kind == IPYNB_CELL_CODE {
        time = gtk::gtk_label_new(null());
        gtk::gtk_widget_add_css_class(time, c"ipynb-time".as_ptr());
        gtk::gtk_widget_set_tooltip_text(time, tr_static("Time the Last Run Took"));
        gtk::gtk_box_append(head.cast(), time);
    }
    // The actions, spaced as the explorer's toolbar buttons (sidebar-icon-btn)
    let actions = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 2);
    gtk::gtk_widget_add_css_class(actions, c"ipynb-cell-actions".as_ptr());
    if kind == IPYNB_CELL_CODE {
        gtk::gtk_box_append(actions.cast(), cell_button(&*t, index, c"go-next", tr_static("Run Cell (Ctrl+Enter)"), on_cell_run));
        gtk::gtk_box_append(
            actions.cast(),
            cell_button(&*t, index, c"cell-run-below", tr_static("Run This Cell and the Ones Below"), on_cell_run_below),
        );
    }
    gtk::gtk_box_append(actions.cast(), cell_button(&*t, index, c"pan-up", tr_static("Move Cell Up (Alt+Up)"), on_cell_up));
    gtk::gtk_box_append(actions.cast(), cell_button(&*t, index, c"pan-down", tr_static("Move Cell Down (Alt+Down)"), on_cell_down));
    gtk::gtk_box_append(
        actions.cast(),
        cell_button(&*t, index, c"cell-add-above", tr_static("Insert Code Cell Above (Alt+Shift+Enter)"), on_cell_add_above),
    );
    gtk::gtk_box_append(
        actions.cast(),
        cell_button(&*t, index, c"cell-add-below", tr_static("Insert Code Cell Below (Alt+Enter)"), on_cell_add_below),
    );
    gtk::gtk_box_append(actions.cast(), cell_button(&*t, index, c"user-trash", tr_static("Delete Cell (Alt+Delete)"), on_cell_delete));
    gtk::gtk_box_append(head.cast(), actions);
    ipynb_select_add_head(&*t, index, &gtk4::glib::translate::from_glib_borrow::<_, gtk4::Widget>(head));
    ipynb_menu_attach(&*t, index, &*gtk4::glib::translate::from_glib_borrow::<_, gtk4::Widget>(head));
    gtk::gtk_box_append(cell.cast(), head);

    // Source
    #[cfg(have_gsv)]
    let (buffer, view) = {
        let buffer = gtk_source_buffer_new(null_mut());
        let view = gtk_source_view_new_with_buffer(buffer);
        crate::theme::text_style::apply_vscode_scheme(buffer, view);
        (buffer, view)
    };
    #[cfg(not(have_gsv))]
    let (buffer, view) = {
        let buffer = gtk::gtk_text_buffer_new(null_mut());
        (buffer, gtk::gtk_text_view_new_with_buffer(buffer))
    };
    gobject::g_object_unref(buffer.cast()); // the view keeps it
    if kind != IPYNB_CELL_RAW {
        let name = if kind == IPYNB_CELL_CODE { code_name(&*t) } else { gl::g_strdup(c"cell.md".as_ptr()) };
        apply_buffer_language(buffer, name, 0);
        gl::g_free(name.cast());
    }
    let source = ipynb_doc_cell_markdown(doc(&*t), index);
    let valid = gl::g_utf8_make_valid(source, -1);
    (*t).building.set(1);
    gtk::gtk_text_buffer_set_text(buffer, valid, -1);
    (*t).building.set(0);
    gl::g_free(valid.cast());
    gl::g_free(source.cast());
    gtk::gtk_text_buffer_set_modified(buffer, 0);
    set_cell_index(buffer.cast(), index);
    type Changed = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut c_void);
    connect(buffer.cast(), c"changed", on_source_changed as Changed, t.cast());
    // A text view outside a scrolled window takes the height of its lines
    // once they are laid out: measured again when it shows and as it changes,
    // else an empty cell stays without height
    type Resize = unsafe extern "C" fn(*mut Widget);
    connect_swapped(buffer.cast(), c"changed", queue_resize as Resize, view.cast());
    type Map = unsafe extern "C" fn(*mut Widget, *mut c_void);
    connect(view.cast(), c"map", on_view_map as Map, null_mut());

    gtk::gtk_widget_add_css_class(view, c"ipynb-source".as_ptr());
    gtk::gtk_text_view_set_wrap_mode(view.cast(), gtk::GTK_WRAP_WORD_CHAR);
    gtk::gtk_text_view_set_left_margin(view.cast(), 10);
    gtk::gtk_text_view_set_right_margin(view.cast(), 10);
    gtk::gtk_text_view_set_top_margin(view.cast(), 6);
    gtk::gtk_text_view_set_bottom_margin(view.cast(), 6);
    set_view_monospace(view, 1);
    set_cell_index(view.cast(), index);
    track_focus(&*t, view);
    ipynb_menu_add_text(&*t, index, &gtk4::glib::translate::from_glib_borrow::<_, gtk4::TextView>(view.cast()));
    gtk::gtk_box_append(cell.cast(), view);
    (*t).views.push(&gtk4::glib::translate::from_glib_none(view));

    if kind == IPYNB_CELL_MARKDOWN {
        let rendered = rendered_view_new(&*t, index);
        gtk::gtk_box_append(cell.cast(), gtk::gtk_widget_get_parent(rendered));
        set_data(view.cast(), CELL_RENDERED_KEY, rendered.cast());
        ipynb_fold_add_heading(&*t, index, &gtk4::glib::translate::from_glib_borrow::<_, gtk4::Box>(head.cast()), &gtk4::glib::translate::from_glib_borrow::<_, gtk4::Box>(cell.cast()));
        if !(*t).editing.contains((*t).doc.borrow().cell_key(index)) {
            show_markdown(&*t, index, true);
        }
    }

    if kind == IPYNB_CELL_CODE {
        ipynb_complete_attach(&*t, &gtk4::glib::translate::from_glib_borrow::<_, gtk4::TextView>(view.cast()));
        ipynb_fold_add_source(&*t, index, &gtk4::glib::translate::from_glib_borrow::<_, gtk4::Widget>(view), &gtk4::glib::translate::from_glib_borrow::<_, gtk4::Box>(head.cast()), &gtk4::glib::translate::from_glib_borrow::<_, gtk4::Box>(cell.cast()));
        let outputs = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 4);
        let area = ipynb_fold_outputs_wrap(&*t, index, &gtk4::glib::translate::from_glib_borrow::<_, gtk4::Widget>(outputs));
        gtk::gtk_box_append(cell.cast(), gtk4::glib::object::ObjectType::as_ptr(&area).cast());
        fill_outputs(&*t, index, outputs);
        set_data(view.cast(), CELL_PROMPT_KEY, prompt.cast());
        set_data(view.cast(), CELL_OUTPUTS_KEY, outputs.cast());
        set_data(view.cast(), CELL_TIME_KEY, time.cast());
        ipynb_tab_refresh_time(&*t, index);
    }
    cell
}

// --- The scroll position across a rebuild ---

pub(crate) unsafe fn stop_keeping_scroll(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    if (*t).scroll_clock.get().is_null() {
        return;
    }
    // (gone already when the clock's window went: its handlers with it)
    if gobject::g_signal_handler_is_connected((*t).scroll_clock.get().cast(), (*t).scroll_handler.get()) != 0 {
        gobject::g_signal_handler_disconnect((*t).scroll_clock.get().cast(), (*t).scroll_handler.get());
    }
    (*t).scroll_handler.set(0);
    gobject::g_object_unref((*t).scroll_clock.get().cast());
    (*t).scroll_clock.set(null_mut());
}

/// The new cells laid out (before they are painted): the view back where it
/// was, then moved just enough to show the cell with the focus. Removing
/// the cells had taken it to the top, and the focus given to a cell not yet
/// laid out does not scroll to it. Done again at each layout until the
/// height of the cells stays the same (a text view takes the height of its
/// lines a frame after it shows, on_view_map()).
unsafe extern "C" fn on_rebuilt_layout(_clock: *mut gdk::GdkFrameClock, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    let adj = gtk::gtk_scrolled_window_get_vadjustment((*t).scroll.get().cast());
    let upper = gtk::gtk_adjustment_get_upper(adj);
    (*t).scroll_layouts.set((*t).scroll_layouts.get() + 1);
    if ((*t).scroll_layouts.get() > 3 && upper == (*t).scroll_upper.get()) || (*t).scroll_layouts.get() > 30 {
        stop_keeping_scroll(&*t);
        return;
    }
    (*t).scroll_upper.set(upper);
    let mut value = (*t).scroll_keep.get();
    let page = gtk::gtk_adjustment_get_page_size(adj);
    let cell = if (*t).current.get() < n_views(&*t) { gtk::gtk_widget_get_parent(view_index(&*t, (*t).current.get())) } else { null_mut() };
    let mut bounds = MaybeUninit::<gtk4::graphene::ffi::graphene_rect_t>::zeroed();
    if !cell.is_null()
        && gtk::gtk_widget_get_visible(cell) != 0
        && gtk::gtk_widget_compute_bounds(cell, (*t).cells_box.get(), bounds.as_mut_ptr()) != 0
    {
        let b = bounds.assume_init();
        let top = b.origin.y as f64;
        let bottom = b.origin.y as f64 + b.size.height as f64;
        if bottom > value + page {
            value = bottom - page;
        }
        if top < value {
            value = top; // a cell taller than the view: its top
        }
    }
    gtk::gtk_adjustment_set_value(adj, value);
}

unsafe fn keep_scroll(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    stop_keeping_scroll(&*t);
    let clock = gtk::gtk_widget_get_frame_clock((*t).scroll.get());
    if clock.is_null() {
        return; // not shown yet: nothing to keep
    }
    (*t).scroll_keep.set(gtk::gtk_adjustment_get_value(gtk::gtk_scrolled_window_get_vadjustment((*t).scroll.get().cast())));
    (*t).scroll_clock.set(gobject::g_object_ref(clock.cast()).cast());
    (*t).scroll_layouts.set(0);
    (*t).scroll_upper.set(-1.0);
    // After GtkWindow's own handler, which lays out the widgets
    type Layout = unsafe extern "C" fn(*mut gdk::GdkFrameClock, *mut c_void);
    (*t).scroll_handler.set(connect(clock.cast(), c"layout", on_rebuilt_layout as Layout, t.cast()));
}

pub(crate) unsafe fn rebuild(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    if (*t).rebuild_source.get() != 0 {
        gl::g_source_remove((*t).rebuild_source.get());
        (*t).rebuild_source.set(0);
    }
    ipynb_complete_hide(&*t);
    keep_scroll(&*t);
    // A focused cell view must lose the focus before it goes: on Windows its
    // IME context otherwise keeps a message filter on the freed context
    // (Gtk-CRITICAL gtk_im_context_ime_message_filter, then a crash)
    let root = gtk::gtk_widget_get_root((*t).cells_box.get());
    let focused = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
    if !focused.is_null() && gtk::gtk_widget_is_ancestor(focused, (*t).cells_box.get()) != 0 {
        gtk::gtk_root_set_focus(root, null_mut());
    }
    loop {
        let child = gtk::gtk_widget_get_first_child((*t).cells_box.get());
        if child.is_null() {
            break;
        }
        gtk::gtk_box_remove((*t).cells_box.get().cast(), child);
    }
    (*t).views.clear();
    let mut i = 0;
    while i < ((*t).doc.borrow().n_cells() as c_uint) {
        let cell = build_cell(&*t, i);
        gtk::gtk_box_append((*t).cells_box.get().cast(), cell);
        gobject::g_object_unref(cell.cast());
        i += 1;
    }
    ipynb_fold_apply(&*t);
    ipynb_tab_update_info(&*t);
    let n = n_views(&*t);
    let focus = (*t).focus_after.get().min(if n > 0 { n - 1 } else { 0 });
    set_current(&*t, focus);
    if tab_shown(&*t) && gtk::gtk_widget_get_mapped((*t).root.get()) != 0 {
        ipynb_tab_focus_cell(&*t, focus);
    }
}
