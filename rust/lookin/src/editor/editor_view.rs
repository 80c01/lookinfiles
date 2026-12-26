//! The text view of an editor tab (editor/editor_view.rs): its widgets,
//! the cursor kept clear of the edges, the views of a split file sharing
//! one buffer (one cursor: the others keep theirs in view_insert /
//! view_bound).

#![forbid(unsafe_code)]

use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_types::App;
use crate::core::app_types::EditorTab;
use crate::core::app_types::Tab;
use crate::core::file_types::is_org_file;
use crate::core::view_modes::EditorMode;
use crate::editor::editor_fold::editor_fold_attach;
use crate::editor::editor_modes::{editor_modes_handle_key, editor_modes_init_tab};
use crate::editor::editor_modes_private::tab_keep_handler;
use crate::editor::editor_tagbar::editor_tagbar_wrap;
use crate::editor::editor_watch::editor_watch_check_tab;
use crate::gettext::tr;
use crate::gtk_glue::{clear_rust_data, disconnect_handlers_of, get_data_ptr, rust_data, set_data_ptr, set_rust_data};
use crate::theme::text_style::view_monospace;
#[cfg(have_gsv)]
use crate::theme::text_style::vscode_scheme;
use crate::widgets::panels::update_active_panel_highlight;
use crate::widgets::{color_column, diff_gutter, filler_lines, minimap};
use gtk4::gdk::ffi as gdk;
use gtk4::gdk::{Key, ModifierType};
use gtk4::prelude::*;
use std::cell::Cell;
use std::cell::RefCell;
use std::ffi::{c_double, c_void, CStr};
use std::ptr::null_mut;
use std::rc::Rc;
use std::rc::Weak;

/// PREVIEW_TEXT_PADDING_X, _Y and TEXT_SCROLLBAR_CLEARANCE of app_types.rs
const PADDING_X: i32 = 10;
const PADDING_Y: i32 = 6;
const SCROLLBAR_CLEARANCE: i32 = 14;

/// The tab whose view has the buffer's cursor
const ACTIVE_VIEW_KEY: &str = "editor-active-view";
const DRAG_GESTURES_DATA: &str = "editor-drag-gestures";
const POINTER_DOWN_KEY: &CStr = c"editor-pointer-down";
const REVALIDATE_KEY: &CStr = c"editor-revalidate";
const SCROLL_WATCH_DATA: &str = "editor-scroll-watch";
const SCROLL_WATCH_FRAMES: u32 = 60;
const BUTTONS_MASK: ModifierType =
    ModifierType::BUTTON1_MASK.union(ModifierType::BUTTON2_MASK).union(ModifierType::BUTTON3_MASK);

/// The tab whose view has the cursor of buffer
pub fn active_of(buffer: &gtk4::TextBuffer) -> Option<Tab> {
    rust_data::<_, Weak<EditorTab>>(buffer, ACTIVE_VIEW_KEY)?.upgrade()
}

/// tab's view gets the buffer's cursor (None: no view has it)
pub fn set_active(buffer: &gtk4::TextBuffer, tab: Option<&Tab>) {
    set_rust_data(buffer, ACTIVE_VIEW_KEY, Rc::new(tab.map_or_else(Weak::new, Rc::downgrade)));
}

impl EditorTab {
    /// The tab whose view has the cursor of tab's buffer (tab itself when it
    /// is the only view)
    pub fn active_view(self: &Rc<Self>) -> Tab {
        self.buffer.get().and_then(|b| active_of(&b)).unwrap_or_else(|| self.clone())
    }
}

fn save_cursor(tab: &Tab) {
    let (Some(buf), Some(insert), Some(bound)) = (tab.buffer.get(), tab.view_insert.get(), tab.view_bound.get()) else {
        return;
    };
    buf.move_mark(&insert, &buf.iter_at_mark(&buf.get_insert()));
    buf.move_mark(&bound, &buf.iter_at_mark(&buf.selection_bound()));
}

fn restore_cursor(tab: &Tab) {
    let (Some(buf), Some(insert), Some(bound)) = (tab.buffer.get(), tab.view_insert.get(), tab.view_bound.get()) else {
        return;
    };
    buf.select_range(&buf.iter_at_mark(&insert), &buf.iter_at_mark(&bound));
}

impl EditorTab {
    /// Give the buffer's cursor to tab's view (the one focused or clicked):
    /// the view that had it keeps its own
    pub fn activate_view(self: &Rc<Self>) {
        let Some(buffer) = self.buffer.get().filter(|_| self.view_insert.is_set()) else { return };
        let active = active_of(&buffer);
        if active.as_ref().is_some_and(|a| Rc::ptr_eq(a, self)) {
            return;
        }
        if let Some(active) = &active {
            save_cursor(active);
            active.view_passive.set(true);
        }
        self.view_passive.set(false);
        set_active(&buffer, Some(self));
        if active.is_some() {
            restore_cursor(self);
        }
    }
}

/// Another view of the buffer moved the cursor: this view stays where it is
fn view_is_passive(buffer: &gtk4::TextBuffer, view: &gtk4::Widget) -> bool {
    active_of(buffer).is_some_and(|a| !a.view.is(view))
}

fn on_editor_focus_enter(tab: &Tab) {
    if let Some(app) = tab.app.get() {
        tab.activate_view();
        app.set_last_focused(Some(tab));
        update_active_panel_highlight(app);
        app_emit(app, AppEvent::StatusChanged);
        tab.update_mode_status();
        editor_watch_check_tab(app, tab, false);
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
fn end_stuck_drag(view: &gtk4::Widget, state: ModifierType) {
    if state.intersects(BUTTONS_MASK) {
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

fn on_editor_view_key_press(
    view: Option<&gtk4::Widget>,
    tab: &Tab,
    keyval: Key,
    keycode: u32,
    state: ModifierType,
) -> gtk4::glib::Propagation {
    if let Some(view) = view {
        end_stuck_drag(view, state);
    }
    if tab.app.get().is_some_and(|app| editor_modes_handle_key(app, tab, keyval, keycode, state)) {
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
    let value = if value > max {
        max
    } else if value < lower {
        lower
    } else {
        value
    };
    if value != adj.value() {
        adj.set_value(value);
    }
}

/// Tracks whether a mouse button (or touch) is down in the view. Scrolling
/// the text under a held button turns the click into a drag selection,
/// which then moves the cursor and scrolls again. A click places the
/// cursor in view anyway.
fn on_editor_pointer_event(view: &gtk4::Widget, event: &gtk4::gdk::Event, tab: &Tab) -> gtk4::glib::Propagation {
    use gtk4::gdk::EventType as E;
    match event.event_type() {
        E::ButtonPress | E::TouchBegin => {
            // Before the view places the cursor (and takes the focus)
            tab.activate_view();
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

/// Have view (a text view) validate and redraw what is onscreen once idle
pub fn editor_view_queue_revalidate(view: &impl IsA<gtk4::Widget>) {
    let view = view.upcast_ref::<gtk4::Widget>().clone();
    if !get_data_ptr(&view, REVALIDATE_KEY).is_null() {
        return;
    }
    set_data_ptr(&view, REVALIDATE_KEY, 1 as *mut c_void);
    // Low priority: after GTK's own validation and the highlighting
    gtk4::glib::idle_add_local_full(gtk4::glib::Priority::LOW, move || {
        revalidate_idle(&view);
        gtk4::glib::ControlFlow::Break
    });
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
    editor_view_queue_revalidate(view);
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
    pub frames: Cell<u32>,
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

impl EditorTab {
    /// A handler of tab on object, disconnected when the tab is released
    /// (EditorTab::release_view())
    pub fn view_keep_handler<O: IsA<gtk4::glib::Object>>(self: &Rc<Self>, object: &O, id: gtk4::glib::SignalHandlerId) {
        tab_keep_handler(self, object, id);
    }

    /// The scroll watch of tab's view (None: not watched)
    pub fn view_scroll_watch(self: &Rc<Self>) -> Option<Rc<ScrollWatch>> {
        rust_data::<_, ScrollWatch>(&self.view()?, SCROLL_WATCH_DATA)
    }

    /// Keep tab's view on its scroll position (and its cursor, with
    /// follow_cursor) for the first frames it is shown
    pub fn view_watch_scroll(self: &Rc<Self>, follow_cursor: bool) {
        let Some(view) = self.view() else { return };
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
}

/// A new text view on buffer (a GtkSourceBuffer with GtkSourceView)
fn new_view(buffer: &gtk4::TextBuffer) -> gtk4::TextView {
    #[cfg(have_gsv)]
    let view = match buffer.downcast_ref::<sourceview5::Buffer>() {
        Some(source) => sourceview5::View::with_buffer(source),
        None => {
            let view = sourceview5::View::new();
            view.set_buffer(Some(buffer)); // GtkSourceView complains
            view
        }
    }
    .upcast();
    #[cfg(not(have_gsv))]
    let view = gtk4::TextView::with_buffer(buffer);
    view
}

/// The controllers of tab's view (they hold the tab weakly: nothing to do
/// once it is gone)
fn add_controllers(tab: &Tab, view: &gtk4::TextView) {
    let focus_ctrl = gtk4::EventControllerFocus::new();
    let weak = Rc::downgrade(tab);
    focus_ctrl.connect_enter(move |_| {
        if let Some(tab) = weak.upgrade() {
            on_editor_focus_enter(&tab);
        }
    });
    view.add_controller(focus_ctrl);

    remember_drag_gestures(view.upcast_ref());
    let key_ctrl = gtk4::EventControllerKey::new();
    key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = Rc::downgrade(tab);
    key_ctrl.connect_key_pressed(move |c, keyval, keycode, state| match weak.upgrade() {
        Some(tab) => on_editor_view_key_press(c.widget().as_ref(), &tab, keyval, keycode, state),
        None => gtk4::glib::Propagation::Proceed,
    });
    view.add_controller(key_ctrl);

    let pointer_ctrl = gtk4::EventControllerLegacy::new();
    pointer_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = Rc::downgrade(tab);
    pointer_ctrl.connect_event(move |c, event| match (c.widget(), weak.upgrade()) {
        (Some(w), Some(tab)) => on_editor_pointer_event(&w, event, &tab),
        _ => gtk4::glib::Propagation::Proceed,
    });
    view.add_controller(pointer_ctrl);
}

/// Keep tab's view following the edits and the cursor of buffer:
/// disconnected when the tab is released (EditorTab::release_handlers()); the
/// view held weakly
fn follow_buffer(tab: &Tab, buffer: &gtk4::TextBuffer, view: &gtk4::Widget) {
    let weak = view.downgrade();
    let id = buffer.connect_mark_set(move |b, _, mark| {
        if let Some(v) = weak.upgrade() {
            on_editor_cursor_moved(b, mark, &v);
        }
    });
    tab_keep_handler(tab, buffer, id);
    let weak = view.downgrade();
    let id = buffer.connect_local("changed", true, move |args| {
        let b = args.first().and_then(|a| a.get::<gtk4::TextBuffer>().ok());
        if let (Some(b), Some(v)) = (b, weak.upgrade()) {
            on_editor_text_changed(&b, &v);
        }
        None
    });
    tab_keep_handler(tab, buffer, id);
}

/// A box taking the room left
fn expanding_box(orientation: gtk4::Orientation) -> gtk4::Box {
    let b = gtk4::Box::new(orientation, 0);
    b.set_hexpand(true);
    b.set_vexpand(true);
    b
}

/// Build tab's view on buffer (a GtkSourceBuffer with GtkSourceView), its
/// scrolled window, gutter, minimap, tagbar, status bar and container, and
/// set its mode. The container returned holds them all: the tab points at
/// them weakly.
pub fn editor_view_build(app: App, tab: &Tab, buffer: &gtk4::TextBuffer) -> gtk4::Widget {
    crate::gtk_glue::adopt();
    let view = new_view(buffer);
    view.set_editable(true);
    view.set_cursor_visible(true);
    view.set_left_margin(PADDING_X);
    view.set_right_margin(PADDING_X + SCROLLBAR_CLEARANCE);
    view.set_top_margin(PADDING_Y);
    view.set_bottom_margin(PADDING_Y + SCROLLBAR_CLEARANCE);
    // File contents in the code font, in every editor mode (as in the preview)
    view_monospace(&view, true);
    #[cfg(have_gsv)]
    vscode_scheme(buffer, &view);

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    scroll.set_child(Some(&view));
    scroll.set_hexpand(true);
    scroll.set_vexpand(true);

    tab.buffer.set(Some(buffer));
    tab.scroll.set(Some(&scroll));
    tab.view.set(Some(&view));
    let mark_at = |mark: &gtk4::TextMark| buffer.create_mark(None, &buffer.iter_at_mark(mark), false);
    tab.view_insert.set(Some(&mark_at(&buffer.get_insert())));
    tab.view_bound.set(Some(&mark_at(&buffer.selection_bound())));
    if active_of(buffer).is_none() {
        set_active(buffer, Some(tab));
    } else {
        tab.view_passive.set(true); // a split view: until it is focused
    }
    add_controllers(tab, &view);

    let settings = app.settings.get();
    diff_gutter::attach(&view, true);
    diff_gutter::set_file(&view, tab.path.get().as_deref());
    // Preferences of new tabs
    if settings.line_numbers {
        diff_gutter::set_line_numbers(&view, 0);
    }
    if settings.wrap {
        view.set_wrap_mode(gtk4::WrapMode::WordChar);
    }

    let map = minimap::new_for_view(&view, "editor");
    tab.minimap.set(Some(map.upcast_ref()));
    diff_gutter::add_companion(&view, Some(map.upcast_ref()));

    let container = expanding_box(gtk4::Orientation::Vertical);
    let hbox = expanding_box(gtk4::Orientation::Horizontal);
    hbox.append(&filler_lines::wrap(&color_column::wrap(&scroll, &view), &view));
    color_column::set(&view, settings.color_column);
    hbox.append(&map);
    // Vim mode puts the window's status line under it (editor_vim)
    let window = expanding_box(gtk4::Orientation::Vertical);
    tab.window.set(Some(window.upcast_ref()));
    window.append(&hbox);
    container.append(&editor_tagbar_wrap(app, tab, &window));

    // Status line for this editor
    let status_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    tab.status_bar.set(Some(status_bar.upcast_ref()));
    status_bar.add_css_class("editor-statusbar");
    let mode = tab.mode.get();
    let text = if is_org_file(tab.name.get().as_deref().unwrap_or_default()) || mode == EditorMode::Orgmode {
        tr("Org-mode (Emacs keys) | Tab/S-Tab: fold | M-RET: heading | M-arrows: structure | S-arrows: TODO | C-c C-c")
    } else if mode == EditorMode::Vim {
        "VIM -- NORMAL --".to_owned()
    } else if mode == EditorMode::Emacs {
        tr("Emacs mode")
    } else {
        tr("Notepad mode")
    };
    let label = gtk4::Label::new(Some(text.as_str()));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    set_data_ptr(&status_bar, c"label", label.as_ptr().cast());
    status_bar.append(&label);
    container.append(&status_bar);
    tab.container.set(Some(container.upcast_ref()));
    editor_modes_init_tab(app, tab);
    editor_fold_attach(app, tab);
    follow_buffer(tab, buffer, view.upcast_ref());
    tab.view_watch_scroll(false);
    container.upcast()
}

impl EditorTab {
    /// The tab is closing: no handler of it or its view may run afterwards
    /// (the buffer stays alive while another view shows it)
    pub fn release_view(self: &Rc<Self>) {
        let Some(buffer) = self.buffer.get() else { return };
        self.code_help_detach();
        self.code_complete_detach();
        self.tagbar_release();
        self.fold_release();
        self.release_handlers();
        if let Some(view) = self.view.get() {
            disconnect_handlers_of(&buffer, &view); // GTK's own
        }
        if active_of(&buffer).is_some_and(|a| Rc::ptr_eq(&a, self)) {
            // The view left takes its own cursor back
            let twin = self.app.get().and_then(|app| editor_view_twin(&app.editors.tabs, self));
            set_active(&buffer, twin.as_ref());
            if let Some(twin) = twin {
                twin.view_passive.set(false);
                restore_cursor(&twin);
            }
        }
        for mark in [&self.view_insert, &self.view_bound] {
            if let Some(m) = mark.get() {
                buffer.delete_mark(&m);
            }
            mark.clear();
        }
    }
}

/// Another view of tab's buffer (a split file), or None
pub fn editor_view_twin(editors: &RefCell<Vec<Tab>>, tab: &Tab) -> Option<Tab> {
    let buffer = tab.buffer.get()?;
    editors.borrow().iter().find(|t| !Rc::ptr_eq(t, tab) && t.buffer.get().as_ref() == Some(&buffer)).cloned()
}
