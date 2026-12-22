//! The text view of an editor tab (editor/editor_view.rs): its widgets,
//! the cursor kept clear of the edges, the views of a split file sharing
//! one buffer (one cursor: the others keep theirs in view_insert /
//! view_bound).

use crate::core::app_types::App;
use crate::core::app_types::tab_ptrs;
use crate::editor::editor_modes::{editor_modes_handle_key, editor_modes_init_tab, editor_modes_update_status};
use crate::editor::editor_fold::{editor_fold_attach, editor_fold_release};
use crate::editor::editor_watch::editor_watch_check_tab;
use crate::code::code_complete::code_complete_detach;
use crate::code::code_help::code_help_detach;
use crate::core::app_events::{app_emit, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::EditorTab;
use crate::core::file_types::is_org_file;
use crate::editor::editor_defs::{tab_view, EDITOR_MODE_EMACS, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use crate::gtk_glue::{clear_rust_data, get_data_ptr, rust_data, set_data_ptr, set_rust_data};
use crate::editor::editor_modes_private::{obj_ref, tab_keep_handler, tab_release_handlers};
use crate::editor::editor_tagbar::{editor_tagbar_release, editor_tagbar_wrap};
use crate::gettext::tr_static;
use crate::glib::{FALSE, TRUE};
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
use gtk4::glib::translate::IntoGlib;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::gobject_ffi as gobject;
use crate::core::app_types::{app_static, Tab};
use crate::editor::editor_defs::tab_share;
use std::rc::Weak;
use std::ffi::{c_double, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use std::cell::Cell;
use std::rc::Rc;

/// PREVIEW_TEXT_PADDING_X, _Y and TEXT_SCROLLBAR_CLEARANCE of app_types.rs
const PADDING_X: c_int = 10;
const PADDING_Y: c_int = 6;
const SCROLLBAR_CLEARANCE: c_int = 14;

/// The tab whose view has the buffer's cursor
const ACTIVE_VIEW_KEY: &str = "editor-active-view";
const DRAG_GESTURES_DATA: &str = "editor-drag-gestures";
const POINTER_DOWN_KEY: &CStr = c"editor-pointer-down";
const REVALIDATE_KEY: &CStr = c"editor-revalidate";
const SCROLL_WATCH_DATA: &str = "editor-scroll-watch";
const SCROLL_WATCH_FRAMES: c_uint = 60;
const BUTTONS_MASK: c_uint = gdk::GDK_BUTTON1_MASK | gdk::GDK_BUTTON2_MASK | gdk::GDK_BUTTON3_MASK;

unsafe fn data(o: *mut c_void, key: &CStr) -> *mut c_void {
    gobject::g_object_get_data(o.cast(), key.as_ptr())
}

unsafe fn set_data(o: *mut c_void, key: &CStr, value: *mut c_void) {
    gobject::g_object_set_data(o.cast(), key.as_ptr(), value);
}

/// The tab whose view has the cursor of buffer
///
/// # Safety
/// `buffer` is a GtkTextBuffer.
pub unsafe fn active_of(buffer: *mut gtk::GtkTextBuffer) -> Option<Tab> {
    let buffer: gtk4::glib::translate::Borrowed<gtk4::TextBuffer> = gtk4::glib::translate::from_glib_borrow(buffer);
    rust_data::<_, Weak<EditorTab>>(&*buffer, ACTIVE_VIEW_KEY)?.upgrade()
}

/// tab's view gets the buffer's cursor (None: no view has it)
///
/// # Safety
/// `buffer` is a GtkTextBuffer.
pub unsafe fn set_active(buffer: *mut gtk::GtkTextBuffer, tab: Option<&Tab>) {
    let buffer: gtk4::glib::translate::Borrowed<gtk4::TextBuffer> = gtk4::glib::translate::from_glib_borrow(buffer);
    set_rust_data(&*buffer, ACTIVE_VIEW_KEY, Rc::new(tab.map_or_else(Weak::new, Rc::downgrade)));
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
    let Some(t) = tab_share(tab).filter(|t| !t.buffer.ptr().is_null()) else { return tab };
    active_of(t.buffer.ptr()).map_or(tab, |active| EditorTab::as_raw(&active))
}

fn save_cursor(tab: &Tab) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let buf = tab.buffer.ptr();
        let (mut ins, mut bound) = (iter(), iter());
        gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut ins, gtk::gtk_text_buffer_get_insert(buf));
        gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut bound, gtk::gtk_text_buffer_get_selection_bound(buf));
        gtk::gtk_text_buffer_move_mark(buf, tab.view_insert.ptr(), &ins);
        gtk::gtk_text_buffer_move_mark(buf, tab.view_bound.ptr(), &bound);
    }
}

fn restore_cursor(tab: &Tab) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let buf = tab.buffer.ptr();
        let (mut ins, mut bound) = (iter(), iter());
        gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut ins, tab.view_insert.ptr());
        gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut bound, tab.view_bound.ptr());
        gtk::gtk_text_buffer_select_range(buf, &ins, &bound);
    }
}

/// Give the buffer's cursor to tab's view (the one focused or clicked):
/// the view that had it keeps its own
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn editor_view_activate(tab: *mut EditorTab) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    if tab.buffer.ptr().is_null() || tab.view_insert.ptr().is_null() {
        return;
    }
    let active = active_of(tab.buffer.ptr());
    if active.as_ref().is_some_and(|a| Rc::ptr_eq(a, tab)) {
        return;
    }
    if let Some(active) = &active {
        save_cursor(active);
        active.view_passive.set(true);
    }
    tab.view_passive.set(false);
    set_active(tab.buffer.ptr(), Some(tab));
    if active.is_some() {
        restore_cursor(tab);
    }
}

/// Another view of the buffer moved the cursor: this view stays where it is
fn view_is_passive(buffer: &gtk4::TextBuffer, view: &gtk4::Widget) -> bool {
    rust_data::<_, Weak<EditorTab>>(buffer, ACTIVE_VIEW_KEY).and_then(|a| a.upgrade())
        .is_some_and(|a| a.view.ptr() != view.as_ptr())
}

fn on_editor_focus_enter(tab: &Tab) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if !tab.app.is_null() {
            let app = tab.app;
            let tab = EditorTab::as_raw(tab);
            editor_view_activate(tab);
            app_static(app).set_last_focused(tab);
            update_active_panel_highlight(app_static(app));
            app_emit(app_static(app), APP_EVENT_STATUS_CHANGED);
            editor_modes_update_status(tab);
            editor_watch_check_tab(app_static(app), tab, false);
        }
    }
}

/// The drag gestures of the text view (its selection drag among them),
/// found once: observing the controllers of a widget is slow
fn remember_drag_gestures(view: &gtk4::Widget) {
    let drags: Vec<gtk4::glib::WeakRef<gtk4::Gesture>> = view
        .observe_controllers()
        .iter::<gtk4::glib::Object>()
        .filter_map(Result::ok)
        .filter_map(|c| c.downcast::<gtk4::GestureDrag>().ok())
        .map(|g| g.upcast::<gtk4::Gesture>().downgrade()) // owned by the view
        .collect();
    set_rust_data(view, DRAG_GESTURES_DATA, std::rc::Rc::new(drags));
}

/// A button release that never reached the view (taken by a popup, a focus
/// change...) leaves its selection drag running: GtkTextView then ignores
/// the cursor keys until the mouse moves the cursor. A key pressed with no
/// button down ends such a drag.
fn end_stuck_drag(view: &gtk4::Widget, state: c_uint) {
    if state & BUTTONS_MASK != 0 {
        return;
    }
    set_data_ptr(view, POINTER_DOWN_KEY, null_mut());
    let Some(drags) = rust_data::<_, Vec<gtk4::glib::WeakRef<gtk4::Gesture>>>(view, DRAG_GESTURES_DATA) else { return };
    for g in drags.iter().filter_map(|g| g.upgrade()) {
        if g.is_active() {
            g.reset();
        }
    }
}

fn on_editor_view_key_press(view: Option<&gtk4::Widget>, tab: &Tab, keyval: c_uint, keycode: c_uint,
                            state: c_uint) -> gtk4::glib::Propagation {
    if let Some(view) = view {
        end_stuck_drag(view, state);
    }
    let app = tab.app;
    // SAFETY: the application and a tab
    if !app.is_null() && unsafe { editor_modes_handle_key(app_static(app), EditorTab::as_raw(tab), keyval, keycode, state) } != 0 {
        return gtk4::glib::Propagation::Stop;
    }
    gtk4::glib::Propagation::Proceed
}

/// GTK scrolls only until the cursor is visible: back at the start of a
/// long line the left padding stays scrolled away, and the cursor rides
/// under the overlay scrollbars at the right and bottom edges. After GTK
/// has scrolled, keep the padding (plus SCROLLBAR_CLEARANCE right and
/// bottom) around the cursor, and show the line start with its padding
/// when it fits.
fn clamp_adjustment(adj: &gtk4::Adjustment, value: c_double) {
    let lower = adj.lower();
    let max = lower.max(adj.upper() - adj.page_size());
    // CLAMP: the upper bound first, as the macro
    let value = if value > max { max } else if value < lower { lower } else { value };
    if value != adj.value() {
        adj.set_value(value);
    }
}

/// Tracks whether a mouse button (or touch) is down in the view. Scrolling
/// the text under a held button turns the click into a drag selection,
/// which then moves the cursor and scrolls again. A click places the
/// cursor in view anyway.
fn on_editor_pointer_event(view: &gtk4::Widget, event: &gtk4::gdk::Event, tab: &Tab)
                           -> gtk4::glib::Propagation {
    use gtk4::gdk::EventType as E;
    match event.event_type() {
        E::ButtonPress | E::TouchBegin => {
            // Before the view places the cursor (and takes the focus)
            // SAFETY: a tab
            unsafe { editor_view_activate(EditorTab::as_raw(tab)) };
            set_data_ptr(view, POINTER_DOWN_KEY, 1 as *mut c_void);
        }
        E::ButtonRelease | E::TouchEnd | E::TouchCancel => {
            set_data_ptr(view, POINTER_DOWN_KEY, null_mut());
        }
        _ => {}
    }
    gtk4::glib::Propagation::Proceed // observe only
}

fn keep_cursor_clear(view: &gtk4::TextView) {
    if !get_data_ptr(view, POINTER_DOWN_KEY).is_null() {
        return; // cursor placed with the mouse: leave the view
    }
    let (Some(hadj), Some(vadj)) = (view.hadjustment(), view.vadjustment()) else { return };
    if !view.is_mapped() {
        return;
    }
    let (strong, _) = view.cursor_locations(None); // buffer coordinates, like the adjustments
    let c = gdk::GdkRectangle { x: strong.x(), y: strong.y(), width: strong.width(), height: strong.height() };
    let pad_left = PADDING_X;
    let pad_right = PADDING_X + SCROLLBAR_CLEARANCE;
    let pad_top = PADDING_Y;
    let pad_bottom = PADDING_Y + SCROLLBAR_CLEARANCE;
    let cw = c.width.max(2);

    let hv = hadj.value();
    let hp = hadj.page_size();
    if (c.x + cw + pad_right) as c_double <= hp {
        clamp_adjustment(&hadj, hadj.lower()); // line start fits: show it
    } else if (c.x + cw + pad_right) as c_double > hv + hp {
        clamp_adjustment(&hadj, (c.x + cw + pad_right) as c_double - hp);
    } else if ((c.x - pad_left) as c_double) < hv {
        clamp_adjustment(&hadj, (c.x - pad_left) as c_double);
    }

    let vv = vadj.value();
    let vp = vadj.page_size();
    if (c.y + c.height + pad_bottom) as c_double > vv + vp {
        clamp_adjustment(&vadj, (c.y + c.height + pad_bottom) as c_double - vp);
    } else if ((c.y - pad_top) as c_double) < vv {
        clamp_adjustment(&vadj, (c.y - pad_top) as c_double);
    }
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
        if let Some(view) = view.downcast_ref::<gtk4::TextView>() {
            keep_cursor_clear(view);
        }
        gtk4::glib::ControlFlow::Break
    });
}

/// Typing moves the cursor without "mark-set"
fn on_editor_text_changed(buffer: &gtk4::TextBuffer, view: &gtk4::Widget) {
    // SAFETY: a live text view (the handler goes with the tab)
    unsafe { editor_view_queue_revalidate(view.as_ptr()) };
    if view_is_passive(buffer, view) {
        return;
    }
    queue_keep_cursor_clear(view);
}

fn on_editor_cursor_moved(buffer: &gtk4::TextBuffer, mark: &gtk4::TextMark, view: &gtk4::Widget) {
    if mark != &buffer.get_insert() || view_is_passive(buffer, view) {
        return;
    }
    // Low priority: after the redraw in which GTK scrolls to the cursor
    queue_keep_cursor_clear(view);
}

/// While a new view settles, its layout can change under its scroll
/// position: GtkTextView then keeps an internal offset that differs from
/// its vertical adjustment. During the first moments the view is shown,
/// check it and put it back on its cursor.
#[derive(Default)]
pub struct ScrollWatch {
    pub frames: Cell<c_uint>,
    pub follow_cursor: Cell<bool>, // also bring an off-screen cursor back
}

fn resync_nudge(adj: &gtk4::Adjustment) {
    let (lo, up, page) = (adj.lower(), adj.upper(), adj.page_size());
    let (step, pinc) = (adj.step_increment(), adj.page_increment());
    // Two real value changes: the view takes the adjustment's value again
    adj.configure(lo + 1.0, lo, up.max(page + 2.0), step, pinc, page);
    adj.configure(lo, lo, up, step, pinc, page);
}

fn scroll_watch_tick(view: &gtk4::TextView, w: &ScrollWatch) -> gtk4::glib::ControlFlow {
    use gtk4::glib::ControlFlow;
    if !view.is_mapped() || view.height() <= 1 {
        return ControlFlow::Continue; // a background tab: wait until it is shown
    }
    w.frames.set(w.frames.get() + 1);
    let Some(vadj) = view.vadjustment().filter(|_| w.frames.get() <= SCROLL_WATCH_FRAMES) else {
        clear_rust_data::<_, ScrollWatch>(view, SCROLL_WATCH_DATA);
        return ControlFlow::Break;
    };
    let buffer = view.buffer();
    let insert = buffer.get_insert();
    let visible = view.visible_rect();
    let offset = (visible.y() + view.top_margin()) as c_double;
    if (offset - vadj.value()).abs() > 2.0 {
        resync_nudge(&vadj);
        // The offset was wrong: whatever was shown, show the cursor
        view.scroll_to_mark(&insert, 0.0, true, 0.0, if w.follow_cursor.get() { 0.3 } else { 0.5 });
        return ControlFlow::Continue;
    }
    if w.follow_cursor.get() {
        let (y, h) = view.line_yrange(&buffer.iter_at_mark(&insert));
        if y < visible.y() || y + h > visible.y() + visible.height() {
            view.scroll_to_mark(&insert, 0.0, true, 0.0, 0.3);
        }
    }
    ControlFlow::Continue // the layout may still move for a few frames
}

/// A handler of tab on object, disconnected when the tab is released
/// (editor_view_release())
pub fn editor_view_keep_handler<O: IsA<gtk4::glib::Object>>(tab: *mut EditorTab, object: &O,
                                                            id: gtk4::glib::SignalHandlerId) {
    tab_keep_handler(tab, object, id);
}

/// The scroll watch of tab's view (None: not watched)
pub fn editor_view_scroll_watch(tab: *mut EditorTab) -> Option<Rc<ScrollWatch>> {
    rust_data::<_, ScrollWatch>(&tab_view(tab)?, SCROLL_WATCH_DATA)
}

/// Keep tab's view on its scroll position (and its cursor, with
/// follow_cursor) for the first frames it is shown
pub fn editor_view_watch_scroll(tab: *mut EditorTab, follow_cursor: bool) {
    let Some(view) = tab_view(tab) else { return };
    let w = rust_data::<_, ScrollWatch>(&view, SCROLL_WATCH_DATA).unwrap_or_else(|| {
        let w = Rc::new(ScrollWatch::default());
        // The tick holds w: the data only finds it again
        set_rust_data(&view, SCROLL_WATCH_DATA, w.clone());
        let held = w.clone();
        view.add_tick_callback(move |v, _| scroll_watch_tick(v, &held));
        w
    });
    w.frames.set(0);
    w.follow_cursor.set(w.follow_cursor.get() || follow_cursor);
}

/// Build tab's view on buffer, its scrolled window, gutter, minimap,
/// tagbar, status bar and container, and set its mode
///
/// # Safety
/// `app` is the application, `tab` a new editor tab, `buffer` its buffer
/// (a GtkSourceBuffer with GtkSourceView).
pub unsafe fn editor_view_build(app: App, tab: *mut EditorTab, buffer: *mut gtk::GtkTextBuffer) {
    crate::gtk_glue::adopt();
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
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

    tab.buffer.set_ptr(buffer);
    tab.scroll.set_ptr(scroll);
    tab.view.set_ptr(view);
    let (mut ins, mut bound) = (iter(), iter());
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut ins, gtk::gtk_text_buffer_get_insert(buffer));
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut bound, gtk::gtk_text_buffer_get_selection_bound(buffer));
    tab.view_insert.set_ptr(gtk::gtk_text_buffer_create_mark(buffer, std::ptr::null(), &ins, FALSE));
    tab.view_bound.set_ptr(gtk::gtk_text_buffer_create_mark(buffer, std::ptr::null(), &bound, FALSE));
    if active_of(buffer).is_none() {
        set_active(buffer, Some(tab));
    } else {
        tab.view_passive.set(true); // a split view: until it is focused
    }

    if let Some(v) = obj_ref::<gtk4::Widget>(view.cast()) {
        // (the controllers hold the tab weakly: nothing to do once it is gone)
        let focus_ctrl = gtk4::EventControllerFocus::new();
        let weak = Rc::downgrade(tab);
        focus_ctrl.connect_enter(move |_| {
            if let Some(tab) = weak.upgrade() {
                on_editor_focus_enter(&tab);
            }
        });
        v.add_controller(focus_ctrl);

        remember_drag_gestures(&v);
        let key_ctrl = gtk4::EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(tab);
        key_ctrl.connect_key_pressed(move |c, keyval, keycode, state| match weak.upgrade() {
            Some(tab) => on_editor_view_key_press(c.widget().as_ref(), &tab, keyval.into_glib(), keycode, state.bits()),
            None => gtk4::glib::Propagation::Proceed,
        });
        v.add_controller(key_ctrl);

        let pointer_ctrl = gtk4::EventControllerLegacy::new();
        pointer_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(tab);
        pointer_ctrl.connect_event(move |c, event| match (c.widget(), weak.upgrade()) {
            (Some(w), Some(tab)) => on_editor_pointer_event(&w, event, &tab),
            _ => gtk4::glib::Propagation::Proceed,
        });
        v.add_controller(pointer_ctrl);
    }

    diff_gutter_attach(view, TRUE);
    diff_gutter_set_file(view, tab.path.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr));
    // Preferences of new tabs
    if app.settings.get().line_numbers != 0 {
        diff_gutter_set_line_numbers(view, 0);
    }
    if app.settings.get().wrap != 0 {
        gtk::gtk_text_view_set_wrap_mode(tv, gtk::GTK_WRAP_WORD_CHAR);
    }

    tab.minimap.set_ptr(minimap_new_for_view(view, c"editor".as_ptr()));
    diff_gutter_add_companion(view, tab.minimap.ptr());

    let container = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_hexpand(container, TRUE);
    gtk::gtk_widget_set_vexpand(container, TRUE);

    let hbox = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_set_hexpand(hbox, TRUE);
    gtk::gtk_widget_set_vexpand(hbox, TRUE);
    gtk::gtk_box_append(hbox.cast(), filler_lines_wrap(color_column_wrap(scroll, view), view));
    color_column_set(view, app.settings.get().color_column);
    if !tab.minimap.ptr().is_null() {
        gtk::gtk_box_append(hbox.cast(), tab.minimap.ptr());
    }
    // Vim mode puts the window's status line under it (editor_vim)
    tab.window.set_ptr(gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0));
    gtk::gtk_widget_set_hexpand(tab.window.ptr(), TRUE);
    gtk::gtk_widget_set_vexpand(tab.window.ptr(), TRUE);
    gtk::gtk_box_append(tab.window.ptr().cast(), hbox);
    gtk::gtk_box_append(container.cast(), editor_tagbar_wrap(app, EditorTab::as_raw(tab), tab.window.ptr()));

    // Status line for this editor
    tab.status_bar.set_ptr(gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8));
    gtk::gtk_widget_add_css_class(tab.status_bar.ptr(), c"editor-statusbar".as_ptr());
    let stat_lbl = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_label_set_xalign(stat_lbl.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(stat_lbl, TRUE);
    let text = if is_org_file(tab.name.get().as_deref().unwrap_or_default()) || tab.mode.get() == EDITOR_MODE_ORGMODE {
        tr_static("Org-mode (Emacs keys) | Tab/S-Tab: fold | M-RET: heading | M-arrows: structure | S-arrows: TODO | C-c C-c")
    } else if tab.mode.get() == EDITOR_MODE_VIM {
        c"VIM -- NORMAL --".as_ptr()
    } else if tab.mode.get() == EDITOR_MODE_EMACS {
        tr_static("Emacs mode")
    } else {
        tr_static("Notepad mode")
    };
    gtk::gtk_label_set_text(stat_lbl.cast(), text);
    set_data(tab.status_bar.ptr().cast(), c"label", stat_lbl.cast());
    gtk::gtk_box_append(tab.status_bar.ptr().cast(), stat_lbl);
    gtk::gtk_box_append(container.cast(), tab.status_bar.ptr());
    tab.container.set_ptr(container);
    editor_modes_init_tab(app, EditorTab::as_raw(tab));
    editor_fold_attach(app, EditorTab::as_raw(tab));

    // Disconnected when the tab is released (tab_release_handlers()); the
    // view held weakly
    if let (Some(b), Some(v)) = (obj_ref::<gtk4::TextBuffer>(buffer.cast()), obj_ref::<gtk4::Widget>(view.cast())) {
        let weak = v.downgrade();
        let id = b.connect_mark_set(move |b, _, mark| {
            if let Some(v) = weak.upgrade() {
                on_editor_cursor_moved(b, mark, &v);
            }
        });
        tab_keep_handler(EditorTab::as_raw(tab), &b, id);
        let weak = v.downgrade();
        let id = b.connect_local("changed", true, move |args| {
            let b = args.first().and_then(|a| a.get::<gtk4::TextBuffer>().ok());
            if let (Some(b), Some(v)) = (b, weak.upgrade()) {
                on_editor_text_changed(&b, &v);
            }
            None
        });
        tab_keep_handler(EditorTab::as_raw(tab), &b, id);
    }
    editor_view_watch_scroll(EditorTab::as_raw(tab), false);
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
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    if tab.buffer.ptr().is_null() {
        return;
    }
    code_help_detach(EditorTab::as_raw(tab));
    code_complete_detach(EditorTab::as_raw(tab));
    editor_tagbar_release(EditorTab::as_raw(tab));
    editor_fold_release(EditorTab::as_raw(tab));
    disconnect_by_data(tab.buffer.ptr().cast(), EditorTab::as_raw(tab).cast());
    tab_release_handlers(EditorTab::as_raw(tab));
    if !tab.view.ptr().is_null() {
        disconnect_by_data(tab.buffer.ptr().cast(), tab.view.ptr().cast());
    }
    if active_of(tab.buffer.ptr()).is_some_and(|a| Rc::ptr_eq(&a, tab)) {
        // The view left takes its own cursor back
        let twin = tab_share(editor_view_twin(app_static(tab.app), EditorTab::as_raw(tab)));
        set_active(tab.buffer.ptr(), twin.as_ref());
        if let Some(twin) = twin {
            twin.view_passive.set(false);
            restore_cursor(&twin);
        }
    }
    if !tab.view_insert.ptr().is_null() {
        gtk::gtk_text_buffer_delete_mark(tab.buffer.ptr(), tab.view_insert.ptr());
        gtk::gtk_text_buffer_delete_mark(tab.buffer.ptr(), tab.view_bound.ptr());
        tab.view_insert.clear();
        tab.view_bound.clear();
    }
}

/// Another view of tab's buffer (a split file), or NULL
///
/// # Safety
/// `app` and `tab` are NULL or the application and one of its tabs.
pub unsafe fn editor_view_twin(app: App, tab: *mut EditorTab) -> *mut EditorTab {
    let Some(own) = tab_share(tab).filter(|t| !t.buffer.ptr().is_null()) else { return null_mut() };
    for t in tab_ptrs(&app.editors) {
        if !t.is_null() && t != tab && (*t).buffer.ptr() == own.buffer.ptr() {
            return t;
        }
    }
    null_mut()
}
