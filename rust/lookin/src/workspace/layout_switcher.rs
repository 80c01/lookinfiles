//! Alt+L layout switcher (see src/workspace/layout_switcher.h): a popover
//! under the top-bar layout button listing the current layout, the default,
//! the saved ones, Auto and the presets; arrows or the pointer preview the
//! selected one in full after a short delay, Enter or a click applies it,
//! Escape puts the panels back; Edit Layouts… opens the dialog.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_events::{app_emit, APP_EVENT_QUIT};
use crate::core::app_types::AppData;
use crate::gettext::{tr, tr_static};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::widgets::panels::{get_workspace_total_width, panels_explorer_natural_width};
use crate::workspace::editor_layout::editor_layout_file_count;
use crate::workspace::layout_store::{layout_store_auto, layout_store_default_path, layout_store_find,
                                     layout_store_load, layout_store_load_default, layout_store_presets,
                                     saved_layout_copy, saved_layout_free, AutoRules, SavedLayout};
use crate::workspace::layouts::{layouts_capture, layouts_default_title, layouts_list_separate_at,
                                layouts_preset_title, layouts_preview_begin, layouts_preview_end,
                                layouts_preview_show, layouts_row_new, layouts_show_dialog, LayoutsPreview};
use gtk4::ffi as gtk;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::Cell;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void};
use std::ptr::null_mut;

/// Wait this long on a row before previewing it, so that holding an arrow
/// key does not rebuild the panels at every step
const PREVIEW_DELAY_MS: c_uint = 120;

// SettingsPanel and SettingsPlace (settings_store.h)
const SETTINGS_PANEL_SHOW: c_int = 1;
const SETTINGS_PANEL_HIDE: c_int = 2;
const SETTINGS_PLACE_BELOW: c_int = 1;
const SETTINGS_PLACE_BESIDE: c_int = 2;

struct Switcher {
    app: *mut AppData,
    popover: *mut GtkWidget,
    list: *mut gtk::GtkListBox,
    motion: *mut gtk::GtkEventController,
    layouts: *mut gl::GPtrArray, // one per row: the current panels, the default, the saved ones, Auto, the presets
    preview: *mut LayoutsPreview, // the arrangement at the start, put back unless one is applied
    focus: *mut GtkWidget,       // the window's focus at the start (referenced)
    preview_id: c_uint,          // pending preview timeout, 0 = none
    previewed: c_int,            // row shown (0 = the arrangement at the start)
    chosen: c_int,               // row applied with Enter or a click, -1 = none
    edit: bool,                  // open the Edit Layouts dialog once closed
}

thread_local! {
    static OPEN_SWITCHER: Cell<*mut Switcher> = const { Cell::new(null_mut()) };
}

unsafe fn layout_at(s: &Switcher, i: c_uint) -> *mut SavedLayout {
    *(*s.layouts).pdata.add(i as usize) as *mut SavedLayout
}

unsafe fn selected_index(s: &Switcher) -> c_int {
    let row = gtk::gtk_list_box_get_selected_row(s.list);
    if !row.is_null() { gtk::gtk_list_box_row_get_index(row) } else { -1 }
}

unsafe fn show_row(s: &mut Switcher, index: c_int) {
    if index < 0 || index as c_uint >= (*s.layouts).len || index == s.previewed {
        return;
    }
    layouts_preview_show(s.preview, if index == 0 { null_mut() } else { layout_at(s, index as c_uint) });
    s.previewed = index;
    // Moved editor tabs and terminals take the focus: keep it in the list
    let row = gtk::gtk_list_box_get_selected_row(s.list);
    if !row.is_null() {
        gtk::gtk_widget_grab_focus(row.cast());
    }
}

unsafe extern "C" fn on_preview_timeout(data: *mut c_void) -> Gboolean {
    let s = &mut *(data as *mut Switcher);
    s.preview_id = 0;
    let index = selected_index(s);
    show_row(s, index);
    gl::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_row_selected(_list: *mut gtk::GtkListBox, _row: *mut gtk::GtkListBoxRow, data: *mut c_void) {
    let s = &mut *(data as *mut Switcher);
    if s.preview_id != 0 {
        gl::g_source_remove(s.preview_id);
    }
    s.preview_id = gl::g_timeout_add(PREVIEW_DELAY_MS, Some(on_preview_timeout), data);
}

/// Hovering over a row previews it after the same short delay as arrows
unsafe extern "C" fn on_motion(_controller: *mut gtk::GtkEventControllerMotion, _x: c_double, y: c_double,
                               data: *mut c_void) {
    let s = &*(data as *mut Switcher);
    let row = gtk::gtk_list_box_get_row_at_y(s.list, y as c_int);
    if !row.is_null() && row != gtk::gtk_list_box_get_selected_row(s.list) {
        gtk::gtk_list_box_select_row(s.list, row);
        gtk::gtk_widget_grab_focus(row.cast());
    }
}

/// The next layout, back to the first after the last
unsafe fn select_next(s: &Switcher) {
    let next = (selected_index(s) + 1) % (*s.layouts).len as c_int;
    let row = gtk::gtk_list_box_get_row_at_index(s.list, next);
    gtk::gtk_list_box_select_row(s.list, row);
    gtk::gtk_widget_grab_focus(row.cast());
}

/// Keys pressed in the popover do not reach the window: Alt+L selects the
/// next layout, Ctrl+Q quits (APP_EVENT_QUIT)
unsafe extern "C" fn on_key_pressed(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                    state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let s = &*(data as *mut Switcher);
    let mods = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK);
    if mods == gdk::GDK_ALT_MASK && (keyval == gdk::GDK_KEY_l as c_uint || keyval == gdk::GDK_KEY_L as c_uint) {
        select_next(s);
        return TRUE;
    }
    if (mods & gdk::GDK_CONTROL_MASK) != 0 && (keyval == gdk::GDK_KEY_q as c_uint || keyval == gdk::GDK_KEY_Q as c_uint)
    {
        gtk::gtk_popover_popdown(s.popover.cast());
        app_emit(s.app, APP_EVENT_QUIT);
        return TRUE;
    }
    FALSE
}

unsafe extern "C" fn on_row_activated(_list: *mut gtk::GtkListBox, row: *mut gtk::GtkListBoxRow, data: *mut c_void) {
    let s = &mut *(data as *mut Switcher);
    s.chosen = gtk::gtk_list_box_row_get_index(row);
    gtk::gtk_popover_popdown(s.popover.cast());
}

unsafe extern "C" fn on_edit_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let s = &mut *(data as *mut Switcher);
    s.edit = true;
    gtk::gtk_popover_popdown(s.popover.cast());
}

/// After the popover closed: apply the chosen layout, or put the panels back
unsafe extern "C" fn finish_idle(data: *mut c_void) -> Gboolean {
    let s = Box::from_raw(data as *mut Switcher);
    let app = s.app;
    gtk::gtk_widget_unparent(s.popover);
    let chosen = if s.chosen > 0 { layout_at(&s, s.chosen as c_uint) } else { null_mut() };
    if layouts_preview_end(s.preview, chosen) == FALSE && !s.focus.is_null()
       && gtk::gtk_widget_get_root(s.focus) == (*app).window.cast()
    {
        gtk::gtk_widget_grab_focus(s.focus);
    }
    if !s.focus.is_null() {
        gobject::g_object_unref(s.focus.cast());
    }
    let edit = s.edit;
    gl::g_ptr_array_unref(s.layouts);
    drop(s);
    if edit {
        layouts_show_dialog(app);
    }
    gl::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_closed(_popover: *mut gtk::GtkPopover, data: *mut c_void) {
    let s = &mut *(data as *mut Switcher);
    if s.preview_id != 0 {
        gl::g_source_remove(s.preview_id);
        s.preview_id = 0;
    }
    gobject::g_signal_handlers_disconnect_matched(s.list.cast(), gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA,
                                                  0, 0, null_mut(), on_row_selected as *mut c_void, data);
    if !s.motion.is_null() {
        gobject::g_signal_handlers_disconnect_matched(s.motion.cast(),
                                                      gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA, 0, 0,
                                                      null_mut(), on_motion as *mut c_void, data);
        s.motion = null_mut();
    }
    OPEN_SWITCHER.with(|o| o.set(null_mut()));
    gl::g_idle_add(Some(finish_idle), data);
}

/// Share of the window the explorer needs for its widest visible row and its
/// bars (0 when hidden or not laid out yet), rounded up
unsafe fn explorer_fit_frac(app: *mut AppData) -> f64 {
    let total = get_workspace_total_width(app);
    let natural = panels_explorer_natural_width(app);
    if natural > 0 && total > 0 { (natural as f64 * 1000.0 / total as f64).ceil() / 1000.0 } else { 0.0 }
}

/// A Preferences rule for a panel of the Auto layout, as layout_store_auto() takes it
fn panel_rule(panel: c_int) -> c_int {
    if panel == SETTINGS_PANEL_SHOW {
        1
    } else if panel == SETTINGS_PANEL_HIDE {
        0
    } else {
        -1
    }
}

unsafe fn connect(instance: *mut c_void, signal: &std::ffi::CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(instance.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe extern "C" fn free_layout(data: *mut c_void) {
    saved_layout_free(data);
}

/// Open the switcher (Alt+L), or select the next layout when open; without
/// the top-bar button shown, the Edit Layouts dialog
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn layout_switcher_show(app: *mut AppData) {
    if app.is_null() || (*app).current_ws < 0 || (*app).current_ws >= (*app).num_workspaces {
        return;
    }
    let open = OPEN_SWITCHER.with(|o| o.get());
    if !open.is_null() {
        select_next(&*open); // Alt+L again (from the top-bar button)
        return;
    }
    if (*app).layouts_btn.is_null() || gtk::gtk_widget_get_mapped((*app).layouts_btn) == FALSE {
        layouts_show_dialog(app);
        return;
    }

    let focus = gtk::gtk_window_get_focus((*app).window);
    let s = Box::into_raw(Box::new(Switcher {
        app,
        popover: null_mut(),
        list: null_mut(),
        motion: null_mut(),
        layouts: null_mut(),
        preview: null_mut(),
        focus: if !focus.is_null() { gobject::g_object_ref(focus.cast()).cast() } else { null_mut() },
        preview_id: 0,
        previewed: 0,
        chosen: -1,
        edit: false,
    }));
    let sr = &mut *s;
    sr.preview = layouts_preview_begin(app);
    sr.layouts = gl::g_ptr_array_new_with_free_func(Some(free_layout));
    gl::g_ptr_array_add(sr.layouts, layouts_capture(app, tr_static("Current Layout")).cast());
    let path = layout_store_default_path();
    let def = layout_store_load_default(path);
    let named = layout_store_load(path);
    gl::g_free(path.cast());
    gl::g_ptr_array_add(sr.layouts, def.cast());
    for i in 0..(*named).len {
        gl::g_ptr_array_add(sr.layouts, saved_layout_copy(*(*named).pdata.add(i as usize) as *const SavedLayout).cast());
    }
    let first_preset = (*sr.layouts).len;
    // Auto: the open files in a grid fitted to the window, unless a saved
    // layout took its name
    let files = editor_layout_file_count(app);
    let area = if !(*app).main_paned.is_null() { (*app).main_paned } else { (*app).window.cast() };
    let st = &(*app).settings;
    let place = st.auto_terminal_place;
    let rules = AutoRules {
        show_terminal: panel_rule(st.auto_terminal),
        show_preview: panel_rule(st.auto_preview),
        terminal_below: if place == SETTINGS_PLACE_BELOW {
            1
        } else if place == SETTINGS_PLACE_BESIDE {
            0
        } else {
            -1
        },
        explorer_frac: explorer_fit_frac(app),
        show_tagbar: panel_rule(st.auto_tagbar),
    };
    let auto_layout = layout_store_auto(layout_at(sr, 0), files, &rules, gtk::gtk_widget_get_width(area),
                                        gtk::gtk_widget_get_height(area));
    if files > 0 && layout_store_find(named, (*auto_layout).name).is_null() {
        gl::g_ptr_array_add(sr.layouts, auto_layout.cast());
    } else {
        saved_layout_free(auto_layout.cast());
    }
    let presets = layout_store_presets(named);
    for i in 0..(*presets).len {
        gl::g_ptr_array_add(sr.layouts,
                            saved_layout_copy(*(*presets).pdata.add(i as usize) as *const SavedLayout).cast());
    }
    gl::g_ptr_array_unref(presets.cast());
    gl::g_ptr_array_unref(named.cast());

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 4);
    let list = gtk::gtk_list_box_new();
    sr.list = list.cast();
    gtk::gtk_widget_set_name(list, c"layout-list".as_ptr());
    gtk::gtk_list_box_set_selection_mode(sr.list, gtk::GTK_SELECTION_SINGLE);
    for i in 0..(*sr.layouts).len {
        let l = layout_at(sr, i);
        let title: *mut c_char = if i == 0 {
            gl::g_strdup(tr_static("Current Layout"))
        } else if i == 1 {
            layouts_default_title(l)
        } else if i >= first_preset {
            layouts_preset_title(l)
        } else {
            gl::g_strdup((*l).name)
        };
        gtk::gtk_list_box_append(sr.list, layouts_row_new(title, l));
        gl::g_free(title.cast());
    }
    layouts_list_separate_at(sr.list, if first_preset < (*sr.layouts).len { first_preset as c_int } else { -1 });
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_max_content_height(scroll.cast(), 360);
    gtk::gtk_scrolled_window_set_propagate_natural_height(scroll.cast(), TRUE);
    gtk::gtk_scrolled_window_set_propagate_natural_width(scroll.cast(), TRUE);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), list);
    gtk::gtk_box_append(bx.cast(), scroll);
    gtk::gtk_box_append(bx.cast(), gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL));
    let edit = gtk::gtk_button_new_with_mnemonic(tr_static("_Edit Layouts…"));
    gtk::gtk_button_set_has_frame(edit.cast(), FALSE);
    gtk::gtk_widget_set_tooltip_text(edit, tr("Save, Delete or Reset Layouts").as_ptr());
    gtk::gtk_box_append(bx.cast(), edit);

    let popover = gtk::gtk_popover_new();
    sr.popover = popover;
    gtk::gtk_widget_set_parent(popover, (*app).layouts_btn);
    gtk::gtk_popover_set_has_arrow(popover.cast(), FALSE);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    gtk::gtk_widget_set_size_request(popover, 320, -1);
    gtk::gtk_popover_set_child(popover.cast(), bx);

    // The current panels are selected first: nothing to preview yet
    let first = gtk::gtk_list_box_get_row_at_index(sr.list, 0);
    gtk::gtk_list_box_select_row(sr.list, first);
    type RowHandler = unsafe extern "C" fn(*mut gtk::GtkListBox, *mut gtk::GtkListBoxRow, *mut c_void);
    type MotionHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerMotion, c_double, c_double, *mut c_void);
    type KeyHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType,
                                           *mut c_void) -> Gboolean;
    type ButtonHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
    type ClosedHandler = unsafe extern "C" fn(*mut gtk::GtkPopover, *mut c_void);
    let data: *mut c_void = s.cast();
    connect(list.cast(), c"row-selected",
            std::mem::transmute::<RowHandler, unsafe extern "C" fn()>(on_row_selected), data);
    connect(list.cast(), c"row-activated",
            std::mem::transmute::<RowHandler, unsafe extern "C" fn()>(on_row_activated), data);
    let motion = gtk::gtk_event_controller_motion_new();
    sr.motion = motion;
    connect(motion.cast(), c"motion", std::mem::transmute::<MotionHandler, unsafe extern "C" fn()>(on_motion), data);
    connect(motion.cast(), c"enter", std::mem::transmute::<MotionHandler, unsafe extern "C" fn()>(on_motion), data);
    gtk::gtk_widget_add_controller(list, motion);
    connect(edit.cast(), c"clicked", std::mem::transmute::<ButtonHandler, unsafe extern "C" fn()>(on_edit_clicked),
            data);
    connect(popover.cast(), c"closed", std::mem::transmute::<ClosedHandler, unsafe extern "C" fn()>(on_closed), data);
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", std::mem::transmute::<KeyHandler, unsafe extern "C" fn()>(on_key_pressed),
            data);
    gtk::gtk_widget_add_controller(popover, keys);
    OPEN_SWITCHER.with(|o| o.set(s));
    gtk::gtk_popover_popup(popover.cast());
    gtk::gtk_widget_grab_focus(first.cast());
}
