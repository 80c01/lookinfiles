//! The text view of an editor tab (editor/editor_view.rs): its widgets,
//! the cursor kept clear of the edges, the views of a split file sharing
//! one buffer (one cursor: the others keep theirs in view_insert /
//! view_bound).

use crate::editor::editor_modes::{editor_modes_handle_key, editor_modes_init_tab, editor_modes_update_status};
use crate::editor::editor_fold::{editor_fold_attach, editor_fold_release};
use crate::editor::editor_watch::editor_watch_check_tab;
use crate::code::code_complete::code_complete_detach;
use crate::code::code_help::code_help_detach;
use crate::core::app_events::{app_emit, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{AppData, EditorTab};
use crate::core::file_types::is_org_file;
use crate::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use crate::editor::editor_modes_private::{connect, obj_ref, tab_keep_handler, tab_release_handlers};
use crate::editor::editor_tagbar::{editor_tagbar_release, editor_tagbar_wrap};
use crate::gettext::tr_static;
use crate::glib::{Gboolean, FALSE, TRUE};
#[cfg(have_gsv)]
use crate::theme::text_style::apply_vscode_scheme;
use crate::theme::text_style::set_view_monospace;
use crate::widgets::color_column::{color_column_set, color_column_wrap};
use crate::widgets::diff_gutter::{diff_gutter_add_companion, diff_gutter_attach, diff_gutter_set_file,
                                  diff_gutter_set_line_numbers};
use crate::widgets::filler_lines::filler_lines_wrap;
use crate::widgets::minimap::minimap_new_for_view;
use crate::widgets::panels::update_active_panel_highlight;
use gtk4::ffi as gtk;
use gtk4::prelude::*;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_double, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

/// PREVIEW_TEXT_PADDING_X, _Y and TEXT_SCROLLBAR_CLEARANCE of app_types.rs
const PADDING_X: c_int = 10;
const PADDING_Y: c_int = 6;
const SCROLLBAR_CLEARANCE: c_int = 14;

/// The tab whose view has the buffer's cursor
const ACTIVE_VIEW_KEY: &CStr = c"editor-active-view";
const DRAG_GESTURES_KEY: &CStr = c"editor-drag-gestures";
const POINTER_DOWN_KEY: &CStr = c"editor-pointer-down";
const REVALIDATE_KEY: &CStr = c"editor-revalidate";
const SCROLL_WATCH_KEY: &CStr = c"editor-scroll-watch";
const SCROLL_WATCH_FRAMES: c_uint = 60;
const BUTTONS_MASK: c_uint = gdk::GDK_BUTTON1_MASK | gdk::GDK_BUTTON2_MASK | gdk::GDK_BUTTON3_MASK;

unsafe fn data(o: *mut c_void, key: &CStr) -> *mut c_void {
    gobject::g_object_get_data(o.cast(), key.as_ptr())
}

unsafe fn set_data(o: *mut c_void, key: &CStr, value: *mut c_void) {
    gobject::g_object_set_data(o.cast(), key.as_ptr(), value);
}

unsafe fn active_of(buffer: *mut gtk::GtkTextBuffer) -> *mut EditorTab {
    data(buffer.cast(), ACTIVE_VIEW_KEY).cast()
}

unsafe fn iter() -> gtk::GtkTextIter {
    std::mem::zeroed()
}

/// The tab whose view has the cursor of tab's buffer (tab itself when it
/// is the only view)
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn editor_view_active(tab: *mut EditorTab) -> *mut EditorTab {
    if tab.is_null() || (*tab).buffer.is_null() {
        return tab;
    }
    let active = active_of((*tab).buffer);
    if active.is_null() {
        tab
    } else {
        active
    }
}

unsafe fn save_cursor(tab: *mut EditorTab) {
    let buf = (*tab).buffer;
    let (mut ins, mut bound) = (iter(), iter());
    gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut ins, gtk::gtk_text_buffer_get_insert(buf));
    gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut bound, gtk::gtk_text_buffer_get_selection_bound(buf));
    gtk::gtk_text_buffer_move_mark(buf, (*tab).view_insert, &ins);
    gtk::gtk_text_buffer_move_mark(buf, (*tab).view_bound, &bound);
}

unsafe fn restore_cursor(tab: *mut EditorTab) {
    let buf = (*tab).buffer;
    let (mut ins, mut bound) = (iter(), iter());
    gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut ins, (*tab).view_insert);
    gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut bound, (*tab).view_bound);
    gtk::gtk_text_buffer_select_range(buf, &ins, &bound);
}

/// Give the buffer's cursor to tab's view (the one focused or clicked):
/// the view that had it keeps its own
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn editor_view_activate(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).buffer.is_null() || (*tab).view_insert.is_null() {
        return;
    }
    let active = active_of((*tab).buffer);
    if active == tab {
        return;
    }
    if !active.is_null() {
        save_cursor(active);
        (*active).view_passive = TRUE;
    }
    (*tab).view_passive = FALSE;
    set_data((*tab).buffer.cast(), ACTIVE_VIEW_KEY, tab.cast());
    if !active.is_null() {
        restore_cursor(tab);
    }
}

/// Another view of the buffer moved the cursor: this view stays where it is
unsafe fn view_is_passive(buffer: *mut gtk::GtkTextBuffer, view: *mut gtk::GtkWidget) -> bool {
    let active = active_of(buffer);
    !active.is_null() && (*active).view != view
}

unsafe extern "C" fn on_editor_focus_enter(_ctrl: *mut gtk::GtkEventControllerFocus, data: *mut c_void) {
    let tab = data as *mut EditorTab;
    if !tab.is_null() && !(*tab).app.is_null() {
        let app = (*tab).app;
        editor_view_activate(tab);
        (*app).last_focused_editor = tab;
        update_active_panel_highlight(app);
        app_emit(app, APP_EVENT_STATUS_CHANGED);
        editor_modes_update_status(tab);
        editor_watch_check_tab(app, tab, FALSE);
    }
}

/// The drag gestures of the text view (its selection drag among them),
/// found once: observing the controllers of a widget is slow
unsafe fn remember_drag_gestures(view: *mut gtk::GtkWidget) {
    let drags = glib::g_ptr_array_new();
    let ctrls = gtk::gtk_widget_observe_controllers(view);
    for i in 0..gio_n_items(ctrls) {
        let c = gtk4::gio::ffi::g_list_model_get_item(ctrls, i) as *mut gobject::GObject;
        if gobject::g_type_check_instance_is_a(c.cast(), gtk::gtk_gesture_drag_get_type()) != 0 {
            glib::g_ptr_array_add(drags, c.cast()); // owned by the view
        }
        gobject::g_object_unref(c);
    }
    gobject::g_object_unref(ctrls.cast());
    gobject::g_object_set_data_full(view.cast(), DRAG_GESTURES_KEY.as_ptr(), drags.cast(), Some(ptr_array_unref));
}

unsafe fn gio_n_items(model: *mut gtk4::gio::ffi::GListModel) -> c_uint {
    gtk4::gio::ffi::g_list_model_get_n_items(model)
}

unsafe extern "C" fn ptr_array_unref(data: *mut c_void) {
    glib::g_ptr_array_unref(data.cast());
}

/// A button release that never reached the view (taken by a popup, a focus
/// change...) leaves its selection drag running: GtkTextView then ignores
/// the cursor keys until the mouse moves the cursor. A key pressed with no
/// button down ends such a drag.
unsafe fn end_stuck_drag(view: *mut gtk::GtkWidget, state: c_uint) {
    if state & BUTTONS_MASK != 0 {
        return;
    }
    set_data(view.cast(), POINTER_DOWN_KEY, null_mut());
    let drags = data(view.cast(), DRAG_GESTURES_KEY) as *mut glib::GPtrArray;
    if drags.is_null() {
        return;
    }
    for i in 0..(*drags).len as usize {
        let g = *(*drags).pdata.add(i) as *mut gtk::GtkGesture;
        if gtk::gtk_gesture_is_active(g) != 0 {
            gtk::gtk_event_controller_reset(g.cast());
        }
    }
}

unsafe extern "C" fn on_editor_view_key_press(controller: *mut gtk::GtkEventControllerKey, keyval: c_uint,
                                              keycode: c_uint, state: c_uint, data: *mut c_void) -> Gboolean {
    let tab = data as *mut EditorTab;
    end_stuck_drag(gtk::gtk_event_controller_get_widget(controller.cast()), state);
    if !tab.is_null() && !(*tab).app.is_null() && editor_modes_handle_key((*tab).app, tab, keyval, keycode, state) != 0 {
        return TRUE;
    }
    FALSE
}

/// GTK scrolls only until the cursor is visible: back at the start of a
/// long line the left padding stays scrolled away, and the cursor rides
/// under the overlay scrollbars at the right and bottom edges. After GTK
/// has scrolled, keep the padding (plus SCROLLBAR_CLEARANCE right and
/// bottom) around the cursor, and show the line start with its padding
/// when it fits.
unsafe fn clamp_adjustment(adj: *mut gtk::GtkAdjustment, value: c_double) {
    let lower = gtk::gtk_adjustment_get_lower(adj);
    let max = lower.max(gtk::gtk_adjustment_get_upper(adj) - gtk::gtk_adjustment_get_page_size(adj));
    // CLAMP: the upper bound first, as the macro
    let value = if value > max { max } else if value < lower { lower } else { value };
    if value != gtk::gtk_adjustment_get_value(adj) {
        gtk::gtk_adjustment_set_value(adj, value);
    }
}

/// Tracks whether a mouse button (or touch) is down in the view. Scrolling
/// the text under a held button turns the click into a drag selection,
/// which then moves the cursor and scrolls again. A click places the
/// cursor in view anyway.
unsafe extern "C" fn on_editor_pointer_event(ctrl: *mut gtk::GtkEventControllerLegacy, event: *mut gdk::GdkEvent,
                                             data: *mut c_void) -> Gboolean {
    let view = gtk::gtk_event_controller_get_widget(ctrl.cast());
    match gdk::gdk_event_get_event_type(event) {
        gdk::GDK_BUTTON_PRESS | gdk::GDK_TOUCH_BEGIN => {
            // Before the view places the cursor (and takes the focus)
            editor_view_activate(data as *mut EditorTab);
            set_data(view.cast(), POINTER_DOWN_KEY, 1 as *mut c_void);
        }
        gdk::GDK_BUTTON_RELEASE | gdk::GDK_TOUCH_END | gdk::GDK_TOUCH_CANCEL => {
            set_data(view.cast(), POINTER_DOWN_KEY, null_mut());
        }
        _ => {}
    }
    FALSE // observe only
}

unsafe fn keep_cursor_clear(view: *mut gtk::GtkTextView) -> Gboolean {
    let hadj = gtk::gtk_scrollable_get_hadjustment(view.cast());
    let vadj = gtk::gtk_scrollable_get_vadjustment(view.cast());
    if !self::data(view.cast(), POINTER_DOWN_KEY).is_null() {
        return glib::G_SOURCE_REMOVE; // cursor placed with the mouse: leave the view
    }
    if hadj.is_null() || vadj.is_null() || gtk::gtk_widget_get_mapped(view.cast()) == 0 {
        return glib::G_SOURCE_REMOVE;
    }
    let mut c: gdk::GdkRectangle = std::mem::zeroed(); // buffer coordinates, like the adjustments
    gtk::gtk_text_view_get_cursor_locations(view, null_mut(), &mut c, null_mut());
    let pad_left = PADDING_X;
    let pad_right = PADDING_X + SCROLLBAR_CLEARANCE;
    let pad_top = PADDING_Y;
    let pad_bottom = PADDING_Y + SCROLLBAR_CLEARANCE;
    let cw = c.width.max(2);

    let hv = gtk::gtk_adjustment_get_value(hadj);
    let hp = gtk::gtk_adjustment_get_page_size(hadj);
    if (c.x + cw + pad_right) as c_double <= hp {
        clamp_adjustment(hadj, gtk::gtk_adjustment_get_lower(hadj)); // line start fits: show it
    } else if (c.x + cw + pad_right) as c_double > hv + hp {
        clamp_adjustment(hadj, (c.x + cw + pad_right) as c_double - hp);
    } else if ((c.x - pad_left) as c_double) < hv {
        clamp_adjustment(hadj, (c.x - pad_left) as c_double);
    }

    let vv = gtk::gtk_adjustment_get_value(vadj);
    let vp = gtk::gtk_adjustment_get_page_size(vadj);
    if (c.y + c.height + pad_bottom) as c_double > vv + vp {
        clamp_adjustment(vadj, (c.y + c.height + pad_bottom) as c_double - vp);
    } else if ((c.y - pad_top) as c_double) < vv {
        clamp_adjustment(vadj, (c.y - pad_top) as c_double);
    }
    glib::G_SOURCE_REMOVE
}

/// After some edits GtkTextView 4.18 keeps drawing the old lines until
/// text is inserted or the view scrolls. A "value-changed" on its vertical
/// adjustment (the value itself unchanged) makes it validate and redraw
/// what is onscreen, as a scroll does.
fn revalidate_idle(view: &gtk4::Widget) {
    crate::gtk_glue::set_data_ptr(view, REVALIDATE_KEY, null_mut());
    let vadj = view.dynamic_cast_ref::<gtk4::Scrollable>().and_then(|s| s.vadjustment());
    if let Some(vadj) = vadj.filter(|_| view.is_mapped()) {
        vadj.emit_by_name::<()>("value-changed", &[]);
    }
}

/// Have view validate and redraw what is onscreen once idle
///
/// # Safety
/// `view` is a GtkTextView.
pub unsafe extern "C" fn editor_view_queue_revalidate(view: *mut gtk::GtkWidget) {
    if !data(view.cast(), REVALIDATE_KEY).is_null() {
        return;
    }
    set_data(view.cast(), REVALIDATE_KEY, 1 as *mut c_void);
    // Low priority: after GTK's own validation and the highlighting
    if let Some(view) = obj_ref::<gtk4::Widget>(view.cast()) {
        gtk4::glib::idle_add_local_full(gtk4::glib::Priority::LOW, move || {
            revalidate_idle(&view);
            gtk4::glib::ControlFlow::Break
        });
    }
}

/// keep_cursor_clear() of view once the main loop is idle (low priority)
fn queue_keep_cursor_clear(view: &gtk4::Widget) {
    let view = view.clone();
    gtk4::glib::idle_add_local_full(gtk4::glib::Priority::LOW, move || {
        // SAFETY: the view, held by the closure
        unsafe { keep_cursor_clear(view.as_ptr().cast()) };
        gtk4::glib::ControlFlow::Break
    });
}

/// Typing moves the cursor without "mark-set"
fn on_editor_text_changed(buffer: &gtk4::TextBuffer, view: &gtk4::Widget) {
    // SAFETY: a live buffer and view (the handler goes with the tab)
    unsafe {
        editor_view_queue_revalidate(view.as_ptr());
        if view_is_passive(buffer.as_ptr(), view.as_ptr()) {
            return;
        }
    }
    queue_keep_cursor_clear(view);
}

fn on_editor_cursor_moved(buffer: &gtk4::TextBuffer, mark: &gtk4::TextMark, view: &gtk4::Widget) {
    // SAFETY: a live buffer and view (the handler goes with the tab)
    if mark != &buffer.get_insert() || unsafe { view_is_passive(buffer.as_ptr(), view.as_ptr()) } {
        return;
    }
    // Low priority: after the redraw in which GTK scrolls to the cursor
    queue_keep_cursor_clear(view);
}

/// While a new view settles, its layout can change under its scroll
/// position: GtkTextView then keeps an internal offset that differs from
/// its vertical adjustment. During the first moments the view is shown,
/// check it and put it back on its cursor.
#[repr(C)]
struct ScrollWatch {
    frames: c_uint,
    follow_cursor: Gboolean, // also bring an off-screen cursor back
}

unsafe fn resync_nudge(adj: *mut gtk::GtkAdjustment) {
    let lo = gtk::gtk_adjustment_get_lower(adj);
    let up = gtk::gtk_adjustment_get_upper(adj);
    let page = gtk::gtk_adjustment_get_page_size(adj);
    let step = gtk::gtk_adjustment_get_step_increment(adj);
    let pinc = gtk::gtk_adjustment_get_page_increment(adj);
    // Two real value changes: the view takes the adjustment's value again
    gtk::gtk_adjustment_configure(adj, lo + 1.0, lo, up.max(page + 2.0), step, pinc, page);
    gtk::gtk_adjustment_configure(adj, lo, lo, up, step, pinc, page);
}

unsafe extern "C" fn scroll_watch_tick(widget: *mut gtk::GtkWidget, _clock: *mut gdk::GdkFrameClock, data: *mut c_void)
                                       -> Gboolean {
    let w = data as *mut ScrollWatch;
    if gtk::gtk_widget_get_mapped(widget) == 0 || gtk::gtk_widget_get_height(widget) <= 1 {
        return glib::G_SOURCE_CONTINUE; // a background tab: wait until it is shown
    }
    let view = widget as *mut gtk::GtkTextView;
    let vadj = gtk::gtk_scrollable_get_vadjustment(view.cast());
    (*w).frames += 1;
    if (*w).frames > SCROLL_WATCH_FRAMES || vadj.is_null() {
        set_data(widget.cast(), SCROLL_WATCH_KEY, null_mut());
        return glib::G_SOURCE_REMOVE;
    }
    let buffer = gtk::gtk_text_view_get_buffer(view);
    let insert = gtk::gtk_text_buffer_get_insert(buffer);
    let mut visible: gdk::GdkRectangle = std::mem::zeroed();
    gtk::gtk_text_view_get_visible_rect(view, &mut visible);
    let offset = (visible.y + gtk::gtk_text_view_get_top_margin(view)) as c_double;
    if (offset - gtk::gtk_adjustment_get_value(vadj)).abs() > 2.0 {
        resync_nudge(vadj);
        // The offset was wrong: whatever was shown, show the cursor
        gtk::gtk_text_view_scroll_to_mark(view, insert, 0.0, TRUE, 0.0, if (*w).follow_cursor != 0 { 0.3 } else { 0.5 });
        return glib::G_SOURCE_CONTINUE;
    }
    if (*w).follow_cursor != 0 {
        let mut ins = iter();
        gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut ins, insert);
        let (mut y, mut h) = (0, 0);
        gtk::gtk_text_view_get_line_yrange(view, &ins, &mut y, &mut h);
        if y < visible.y || y + h > visible.y + visible.height {
            gtk::gtk_text_view_scroll_to_mark(view, insert, 0.0, TRUE, 0.0, 0.3);
        }
    }
    glib::G_SOURCE_CONTINUE // the layout may still move for a few frames
}

/// Keep tab's view on its scroll position (and its cursor, with
/// follow_cursor) for the first frames it is shown
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn editor_view_watch_scroll(tab: *mut EditorTab, follow_cursor: Gboolean) {
    if tab.is_null() || (*tab).view.is_null() {
        return;
    }
    let mut w = data((*tab).view.cast(), SCROLL_WATCH_KEY) as *mut ScrollWatch;
    if w.is_null() {
        w = glib::g_malloc0(std::mem::size_of::<ScrollWatch>()) as *mut ScrollWatch;
        // The tick owns w: the key only finds it again
        set_data((*tab).view.cast(), SCROLL_WATCH_KEY, w.cast());
        gtk::gtk_widget_add_tick_callback((*tab).view, Some(scroll_watch_tick), w.cast(), Some(glib::g_free));
    }
    (*w).frames = 0;
    (*w).follow_cursor = ((*w).follow_cursor != 0 || follow_cursor != 0) as Gboolean;
}

/// Build tab's view on buffer, its scrolled window, gutter, minimap,
/// tagbar, status bar and container, and set its mode
///
/// # Safety
/// `app` is the application, `tab` a new editor tab, `buffer` its buffer
/// (a GtkSourceBuffer with GtkSourceView).
pub unsafe extern "C" fn editor_view_build(app: *mut AppData, tab: *mut EditorTab, buffer: *mut gtk::GtkTextBuffer) {
    crate::gtk_glue::adopt();
    let gbuffer: gtk4::glib::translate::Borrowed<gtk4::TextBuffer> = gtk4::glib::translate::from_glib_borrow(buffer);
    #[cfg(have_gsv)]
    let view = crate::gtk_glue::to_c(match gtk4::prelude::Cast::downcast_ref::<sourceview5::Buffer>(&*gbuffer) {
        Some(source) => sourceview5::View::with_buffer(source),
        None => {
            use gtk4::prelude::*;
            let view = sourceview5::View::new();
            view.set_buffer(Some(&*gbuffer)); // GtkSourceView complains, as the C did
            view
        }
    });
    #[cfg(not(have_gsv))]
    let view = crate::gtk_glue::to_c(gtk4::TextView::with_buffer(&*gbuffer));
    let tv = view as *mut gtk::GtkTextView;
    gtk::gtk_text_view_set_editable(tv, TRUE);
    gtk::gtk_text_view_set_cursor_visible(tv, TRUE);
    gtk::gtk_text_view_set_left_margin(tv, PADDING_X);
    gtk::gtk_text_view_set_right_margin(tv, PADDING_X + SCROLLBAR_CLEARANCE);
    gtk::gtk_text_view_set_top_margin(tv, PADDING_Y);
    gtk::gtk_text_view_set_bottom_margin(tv, PADDING_Y + SCROLLBAR_CLEARANCE);
    // File contents in the code font, in every editor mode (as in the preview)
    set_view_monospace(view, TRUE);
    #[cfg(have_gsv)]
    apply_vscode_scheme(buffer, view);

    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), view);
    gtk::gtk_widget_set_hexpand(scroll, TRUE);
    gtk::gtk_widget_set_vexpand(scroll, TRUE);

    (*tab).buffer = buffer;
    (*tab).scroll = scroll;
    (*tab).view = view;
    let (mut ins, mut bound) = (iter(), iter());
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut ins, gtk::gtk_text_buffer_get_insert(buffer));
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut bound, gtk::gtk_text_buffer_get_selection_bound(buffer));
    (*tab).view_insert = gtk::gtk_text_buffer_create_mark(buffer, std::ptr::null(), &ins, FALSE);
    (*tab).view_bound = gtk::gtk_text_buffer_create_mark(buffer, std::ptr::null(), &bound, FALSE);
    if active_of(buffer).is_null() {
        set_data(buffer.cast(), ACTIVE_VIEW_KEY, tab.cast());
    } else {
        (*tab).view_passive = TRUE; // a split view: until it is focused
    }

    let focus_ctrl = gtk::gtk_event_controller_focus_new();
    connect(focus_ctrl.cast(), c"enter", on_editor_focus_enter as *const (), tab.cast(), 0);
    gtk::gtk_widget_add_controller(view, focus_ctrl);

    remember_drag_gestures(view);
    let key_ctrl = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(key_ctrl, gtk::GTK_PHASE_CAPTURE);
    connect(key_ctrl.cast(), c"key-pressed", on_editor_view_key_press as *const (), tab.cast(), 0);
    gtk::gtk_widget_add_controller(view, key_ctrl);

    let pointer_ctrl = gtk::gtk_event_controller_legacy_new();
    gtk::gtk_event_controller_set_propagation_phase(pointer_ctrl, gtk::GTK_PHASE_CAPTURE);
    connect(pointer_ctrl.cast(), c"event", on_editor_pointer_event as *const (), tab.cast(), 0);
    gtk::gtk_widget_add_controller(view, pointer_ctrl);

    diff_gutter_attach(view, TRUE);
    diff_gutter_set_file(view, (*tab).path);
    // Preferences of new tabs
    if (*app).settings.line_numbers != 0 {
        diff_gutter_set_line_numbers(view, 0);
    }
    if (*app).settings.wrap != 0 {
        gtk::gtk_text_view_set_wrap_mode(tv, gtk::GTK_WRAP_WORD_CHAR);
    }

    (*tab).minimap = minimap_new_for_view(view, c"editor".as_ptr());
    diff_gutter_add_companion(view, (*tab).minimap);

    let container = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_hexpand(container, TRUE);
    gtk::gtk_widget_set_vexpand(container, TRUE);

    let hbox = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_set_hexpand(hbox, TRUE);
    gtk::gtk_widget_set_vexpand(hbox, TRUE);
    gtk::gtk_box_append(hbox.cast(), filler_lines_wrap(color_column_wrap(scroll, view), view));
    color_column_set(view, (*app).settings.color_column);
    if !(*tab).minimap.is_null() {
        gtk::gtk_box_append(hbox.cast(), (*tab).minimap);
    }
    // Vim mode puts the window's status line under it (editor_vim)
    (*tab).window = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_hexpand((*tab).window, TRUE);
    gtk::gtk_widget_set_vexpand((*tab).window, TRUE);
    gtk::gtk_box_append((*tab).window.cast(), hbox);
    gtk::gtk_box_append(container.cast(), editor_tagbar_wrap(app, tab, (*tab).window));

    // Status line for this editor
    (*tab).status_bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    gtk::gtk_widget_add_css_class((*tab).status_bar, c"editor-statusbar".as_ptr());
    let stat_lbl = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_label_set_xalign(stat_lbl.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(stat_lbl, TRUE);
    let text = if is_org_file(crate::glib::cstr((*tab).name).unwrap_or_default()) || (*tab).mode == EDITOR_MODE_ORGMODE {
        tr_static("Org-mode (Emacs keys) | Tab/S-Tab: fold | M-RET: heading | M-arrows: structure | S-arrows: TODO | C-c C-c")
    } else if (*tab).mode == EDITOR_MODE_VIM {
        c"VIM -- NORMAL --".as_ptr()
    } else if (*tab).mode == EDITOR_MODE_EMACS {
        tr_static("Emacs mode")
    } else {
        tr_static("Notepad mode")
    };
    gtk::gtk_label_set_text(stat_lbl.cast(), text);
    set_data((*tab).status_bar.cast(), c"label", stat_lbl.cast());
    gtk::gtk_box_append((*tab).status_bar.cast(), stat_lbl);
    gtk::gtk_box_append(container.cast(), (*tab).status_bar);
    (*tab).container = container;
    editor_modes_init_tab(app, tab);
    editor_fold_attach(app, tab);

    // Disconnected when the tab is released (tab_release_handlers()); the
    // view held weakly
    if let (Some(b), Some(v)) = (obj_ref::<gtk4::TextBuffer>(buffer.cast()), obj_ref::<gtk4::Widget>(view.cast())) {
        let weak = v.downgrade();
        let id = b.connect_mark_set(move |b, _, mark| {
            if let Some(v) = weak.upgrade() {
                on_editor_cursor_moved(b, mark, &v);
            }
        });
        tab_keep_handler(tab, &b, id);
        let weak = v.downgrade();
        let id = b.connect_local("changed", true, move |args| {
            let b = args.first().and_then(|a| a.get::<gtk4::TextBuffer>().ok());
            if let (Some(b), Some(v)) = (b, weak.upgrade()) {
                on_editor_text_changed(&b, &v);
            }
            None
        });
        tab_keep_handler(tab, &b, id);
    }
    editor_view_watch_scroll(tab, FALSE);
}

unsafe fn disconnect_by_data(instance: *mut c_void, data: *mut c_void) {
    gobject::g_signal_handlers_disconnect_matched(instance.cast(), gobject::G_SIGNAL_MATCH_DATA, 0, 0, null_mut(),
                                                  null_mut(), data);
}

/// The tab is closing: no handler of it or its view may run afterwards
/// (the buffer stays alive while another view shows it)
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn editor_view_release(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).buffer.is_null() {
        return;
    }
    code_help_detach(tab);
    code_complete_detach(tab);
    editor_tagbar_release(tab);
    editor_fold_release(tab);
    disconnect_by_data((*tab).buffer.cast(), tab.cast());
    tab_release_handlers(tab);
    if !(*tab).view.is_null() {
        disconnect_by_data((*tab).buffer.cast(), (*tab).view.cast());
    }
    if active_of((*tab).buffer) == tab {
        // The view left takes its own cursor back
        let twin = editor_view_twin((*tab).app, tab);
        set_data((*tab).buffer.cast(), ACTIVE_VIEW_KEY, twin.cast());
        if !twin.is_null() {
            (*twin).view_passive = FALSE;
            restore_cursor(twin);
        }
    }
    if !(*tab).view_insert.is_null() {
        gtk::gtk_text_buffer_delete_mark((*tab).buffer, (*tab).view_insert);
        gtk::gtk_text_buffer_delete_mark((*tab).buffer, (*tab).view_bound);
        (*tab).view_insert = null_mut();
        (*tab).view_bound = null_mut();
    }
}

/// Another view of tab's buffer (a split file), or NULL
///
/// # Safety
/// `app` and `tab` are NULL or the application and one of its tabs.
pub unsafe extern "C" fn editor_view_twin(app: *mut AppData, tab: *mut EditorTab) -> *mut EditorTab {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() {
        return null_mut();
    }
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && t != tab && (*t).buffer == (*tab).buffer {
            return t;
        }
        l = (*l).next;
    }
    null_mut()
}
