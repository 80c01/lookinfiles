//! Top bar (src/chrome/topbar.h): folder history arrows, clickable path
//! breadcrumbs, the app_notice() message, the clock and the timers, the CPU
//! chart (System Monitor tab), the global mode pill, the layout history
//! arrows and the panel / Help pills (Help: user guide on click, cheat sheet
//! on right click). update_path_label() is the single source of truth for
//! the directory, sort and hidden state shown.
//!
//! Written on the C API of GTK, as the C was.

use crate::chrome::help::toggle_help_panel;
use crate::chrome::help_guide::{help_guide_close_shown, help_guide_is_open, help_guide_show};
use crate::workspace::layout_history::{layout_history_back, layout_history_can_go, layout_history_forward};
use crate::chrome::sidebar::sidebar_header_update;
use crate::chrome::status_bar::create_topbar_notice;
use crate::clock::clock_pill::{clock_pill_new, clock_pill_set_display, clock_pill_set_expiry, clock_pill_set_timer};
use crate::core::app_events::{
    app_emit, app_layout_begin, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT, APP_EVENT_STATUS_CHANGED,
};
use crate::core::app_types::AppData;
use crate::core::settings_store::Settings;
use crate::core::remote_path::{remote_path_display, remote_path_display_name, remote_path_display_parent};
use crate::core::vfs::vfs_is_remote;
use crate::core::wsl_distros::{wsl_distro_of_path, wsl_unc_root};
use crate::editor::editor::{editor_current_tab, editor_toggle_dedicated};
use crate::editor::editor_notebooks::editor_has_dockable_tabs;
use crate::editor::editor_swap::editor_swap_toggle;
use crate::explorer::file_list_nav::{go_back_directory, go_forward_directory, go_history_directory, reload_directory};
use crate::explorer::nav_history::{nav_history_can_go, nav_history_folders};
use crate::explorer::remote_store::{remote_get_active_machine, remote_machine_mount_nth, RemoteMachine};
use crate::explorer::tree_nav::explorer_set_view;
use crate::gettext::{tr, tr_static};
use crate::git::git_tab::git_tab_update;
use crate::search::search::search_mode_changed;
use crate::sysmon::sysmon_indicator::{sysmon_indicator_new, sysmon_indicator_sync};
#[cfg(have_vte)]
use crate::terminal::terminal::{term_spawn_pane, term_visible_panes, terminal_last_focused};
use crate::theme::icons::{glyph_label_new, icon_button_new, icon_button_set_content};
use crate::widgets::minimap::minimap_update_visibility;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const SIDEBAR_VIEW_FILES: c_int = 0;
const SIDEBAR_VIEW_BOOKMARKS: c_int = 1;
const SORT_COUNT: usize = 4;
const EDITOR_MODE_NOTEPAD: c_int = 0;
const EDITOR_MODE_VIM: c_int = 1;
const EDITOR_MODE_EMACS: c_int = 2;
const NAV_PREFIX_NONE: c_int = 0;
const HISTORY_MENU_MAX: c_uint = 15;
const GDK_BUTTON_SECONDARY: c_uint = 3;

/// Private to this file: the top bar's widgets (NULL until topbar_new())
#[repr(C)]
struct TopBar {
    path_label: *mut Widget,       // hidden text of the state (directory, sort, hidden, view)
    breadcrumb_box: *mut Widget,   // folders of base_dir
    history_back_btn: *mut Widget, // folder history arrows
    history_fwd_btn: *mut Widget,
    layout_back_btn: *mut Widget, // layout history arrows around the layouts button
    layout_fwd_btn: *mut Widget,
    mode_btn: *mut Widget,  // global mode pill
    files_btn: *mut Widget, // panel pills
    preview_btn: *mut Widget,
    term_btn: *mut Widget,
    help_btn: *mut Widget,
    sysmon_btn: *mut Widget, // CPU chart: the System Monitor tab
    clock: *mut Widget,      // clock and timers (clock_pill.h)
    split_btn: *mut Widget,  // action button of the preview notebook: dedicated editor panel
    swap_btn: *mut Widget,   // next to it: swap the preview and the editor panel
}

unsafe fn bar_get(app: *mut AppData) -> &'static mut TopBar {
    if (*app).topbar.is_null() {
        (*app).topbar = glib::g_malloc0(std::mem::size_of::<TopBar>());
    }
    &mut *(*app).topbar.cast::<TopBar>()
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) -> c_ulong {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0)
}

unsafe fn visible(w: *mut Widget) -> bool {
    gtk::gtk_widget_get_visible(w) != FALSE
}

/// Visible and not NULL
unsafe fn shown(w: *mut Widget) -> bool {
    !w.is_null() && visible(w)
}

unsafe fn editor_shown(app: *mut AppData) -> bool {
    (*app).editor_dedicated != FALSE && shown((*app).editor_box)
}

unsafe fn grab(w: *mut Widget) {
    gtk::gtk_widget_grab_focus(w);
}

unsafe fn set_class(w: *mut Widget, class: &CStr, on: bool) {
    if on {
        gtk::gtk_widget_add_css_class(w, class.as_ptr());
    } else {
        gtk::gtk_widget_remove_css_class(w, class.as_ptr());
    }
}

unsafe fn margins(w: *mut Widget, m: c_int) {
    gtk::gtk_widget_set_margin_start(w, m);
    gtk::gtk_widget_set_margin_end(w, m);
    gtk::gtk_widget_set_margin_top(w, m);
    gtk::gtk_widget_set_margin_bottom(w, m);
}

/// "/home/u" + "/home/u/x" -> 7: the length of home when path is under it
unsafe fn home_prefix(path: *const c_char, home: *const c_char) -> usize {
    if home.is_null() {
        return 0;
    }
    let n = libc::strlen(home);
    if n > 1 && glib::g_str_has_prefix(path, home) != FALSE {
        let c = *path.add(n) as u8;
        if c == 0 || c == b'/' || c == b'\\' {
            return n;
        }
    }
    0
}

/// "C:", "C:\" or "C:/": the root of a drive
#[cfg(windows)]
unsafe fn is_drive_root(p: *const c_char) -> bool {
    let b = CStr::from_ptr(p).to_bytes();
    b.len() >= 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b.len() == 2 || (b.len() == 3 && (b[2] == b'\\' || b[2] == b'/')))
}

unsafe extern "C" fn on_breadcrumb_clicked(btn: *mut gtk::GtkButton, data: glib::gpointer) {
    let app = data.cast::<AppData>();
    let target = gobject::g_object_get_data(btn.cast(), c"target-path".as_ptr()).cast::<c_char>();
    if target.is_null() {
        return;
    }
    #[cfg(windows)]
    if glib::g_strcmp0(target, (*app).base_dir) == 0 && is_drive_root(target) {
        show_drive_switcher(btn.cast(), app);
        return;
    }
    let bookmarks = (*app).sidebar_view == SIDEBAR_VIEW_BOOKMARKS;
    if bookmarks || glib::g_strcmp0(target, (*app).base_dir) != 0 {
        if bookmarks {
            explorer_set_view(app, SIDEBAR_VIEW_FILES);
        }
        reload_directory(app, target);
    }
}

/// # Safety
/// `data` is an AppData.
#[no_mangle]
pub unsafe extern "C" fn on_files_pill_clicked(_btn: *mut gtk::GtkButton, data: glib::gpointer) {
    let app = data.cast::<AppData>();
    if (*app).left_vbox.is_null() {
        return;
    }
    let cur = visible((*app).left_vbox);
    let preview_vis = shown((*app).viewer_box);
    let term_vis = shown((*app).term_scroll);
    let editor_vis = editor_shown(app);
    if cur && !preview_vis && !term_vis && !editor_vis {
        return; // keep at least one panel visible
    }
    app_layout_begin(app);
    gtk::gtk_widget_set_visible((*app).left_vbox, (!cur) as Gboolean);
    update_path_label(app);
    app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    if !cur {
        grab((*app).tree_view.cast());
    } else if preview_vis {
        grab((*app).text_view);
    } else if editor_vis {
        let tab = editor_current_tab(app);
        if !tab.is_null() && !(*tab).view.is_null() {
            grab((*tab).view);
        }
    }
}

/// # Safety
/// `data` is an AppData.
#[no_mangle]
pub unsafe extern "C" fn on_preview_pill_clicked(_btn: *mut gtk::GtkButton, data: glib::gpointer) {
    let app = data.cast::<AppData>();
    if (*app).viewer_box.is_null() {
        return;
    }
    let cur = visible((*app).viewer_box);
    let files_vis = shown((*app).left_vbox);
    let editor_vis = editor_shown(app);
    let term_vis = shown((*app).term_scroll);
    if cur && !files_vis && !term_vis && !editor_vis {
        return; // keep at least one panel visible
    }
    app_layout_begin(app);
    gtk::gtk_widget_set_visible((*app).viewer_box, (!cur) as Gboolean);
    update_path_label(app);
    app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    if !cur {
        minimap_update_visibility(app);
        grab((*app).text_view);
    } else if files_vis {
        grab((*app).tree_view.cast());
    }
}

unsafe extern "C" fn on_split_btn_clicked(_btn: *mut gtk::GtkButton, data: glib::gpointer) {
    editor_toggle_dedicated(data.cast());
}

unsafe extern "C" fn on_swap_btn_clicked(_btn: *mut gtk::GtkButton, data: glib::gpointer) {
    editor_swap_toggle(data.cast());
}

unsafe extern "C" fn on_term_pill_clicked(_btn: *mut gtk::GtkButton, data: glib::gpointer) {
    let app = data.cast::<AppData>();
    if (*app).term_scroll.is_null() {
        return;
    }
    let cur = visible((*app).term_scroll);
    let files_vis = shown((*app).left_vbox);
    let preview_vis = shown((*app).viewer_box);
    let editor_vis = editor_shown(app);
    if cur {
        if !files_vis && !preview_vis && !editor_vis {
            return; // keep at least one panel visible
        }
        app_layout_begin(app);
        gtk::gtk_widget_set_visible((*app).term_scroll, FALSE);
        update_path_label(app);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
        if files_vis {
            grab((*app).tree_view.cast());
        } else if preview_vis {
            grab((*app).text_view);
        }
    } else {
        app_layout_begin(app);
        if !(*app).right_paned.is_null() {
            gtk::gtk_widget_set_visible((*app).right_paned, TRUE);
        }
        gtk::gtk_widget_set_visible((*app).term_scroll, TRUE);
        #[cfg(have_vte)]
        {
            let panes = term_visible_panes(app);
            if (*panes).len == 0 {
                term_spawn_pane(app, FALSE);
            } else {
                let last = terminal_last_focused(app);
                let target = if last.is_null() { (*(*panes).pdata).cast::<Widget>() } else { last };
                grab(target);
            }
            glib::g_ptr_array_unref(panes.cast());
        }
        update_path_label(app);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
}

unsafe extern "C" fn on_help_pill_clicked(_btn: *mut gtk::GtkButton, data: glib::gpointer) {
    // Toggle: a click on the shown Help tab closes it
    let app = data.cast::<AppData>();
    if help_guide_close_shown(app) == FALSE {
        help_guide_show(app, null());
    }
}

unsafe extern "C" fn on_help_pill_right_clicked(gesture: *mut gtk::GtkGestureClick, _n: c_int, _x: f64, _y: f64,
                                                data: glib::gpointer) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    toggle_help_panel(data.cast());
}

unsafe extern "C" fn on_history_clicked(btn: *mut gtk::GtkButton, data: glib::gpointer) {
    let app = data.cast::<AppData>();
    if btn.cast::<Widget>() == bar_get(app).history_back_btn {
        go_back_directory(app);
    } else {
        go_forward_directory(app);
    }
}

unsafe extern "C" fn unparent_idle(data: glib::gpointer) -> Gboolean {
    gtk::gtk_widget_unparent(data.cast());
    gobject::g_object_unref(data.cast());
    glib::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_history_menu_closed(popover: *mut gtk::GtkPopover, _data: glib::gpointer) {
    glib::g_idle_add(Some(unparent_idle), gobject::g_object_ref(popover.cast()).cast());
}

/// A popover under parent, no arrow, unparented once closed
unsafe fn popover_new(parent: *mut Widget) -> *mut Widget {
    let popover = gtk::gtk_popover_new();
    gtk::gtk_widget_set_parent(popover, parent);
    gtk::gtk_popover_set_has_arrow(popover.cast(), FALSE);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    popover
}

unsafe fn popover_show(popover: *mut Widget, child: *mut Widget) {
    gtk::gtk_popover_set_child(popover.cast(), child);
    connect(popover.cast(), c"closed", on_history_menu_closed as *const (), null_mut());
    gtk::gtk_popover_popup(popover.cast());
}

#[cfg(windows)]
extern "system" {
    fn GetLogicalDrives() -> u32;
}

#[cfg(windows)]
unsafe extern "C" fn on_drive_btn_clicked(b: *mut gtk::GtkButton, data: glib::gpointer) {
    let popover = data.cast::<Widget>();
    let app = gobject::g_object_get_data(popover.cast(), c"app".as_ptr()).cast::<AppData>();
    let drive_path = gobject::g_object_get_data(b.cast(), c"drive-path".as_ptr()).cast::<c_char>();
    gtk::gtk_popover_popdown(popover.cast());
    if !app.is_null() && !drive_path.is_null() {
        reload_directory(app, drive_path);
    }
}

#[cfg(windows)]
unsafe fn show_drive_switcher(parent: *mut Widget, app: *mut AppData) {
    let drives = GetLogicalDrives();
    if drives == 0 {
        return;
    }
    let popover = popover_new(parent);
    gobject::g_object_set_data(popover.cast(), c"app".as_ptr(), app.cast());
    let b = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    margins(b, 6);
    for i in 0..26u8 {
        if drives & (1 << i) != 0 {
            let letter = b'A' + i;
            let path = [letter, b':', b'\\', 0];
            let label = [letter, b':', 0];
            let btn = gtk::gtk_button_new();
            gtk::gtk_button_set_child(btn.cast(), glyph_label_new(c"root".as_ptr(), label.as_ptr().cast()));
            gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
            gobject::g_object_set_data_full(btn.cast(), c"drive-path".as_ptr(),
                                            glib::g_strdup(path.as_ptr().cast()).cast(), Some(glib::g_free));
            connect(btn.cast(), c"clicked", on_drive_btn_clicked as *const (), popover.cast());
            gtk::gtk_box_append(b.cast(), btn);
        }
    }
    popover_show(popover, b);
}

unsafe extern "C" fn on_history_item_clicked(btn: *mut gtk::GtkButton, data: glib::gpointer) {
    let popover = data.cast::<Widget>();
    let app = gobject::g_object_get_data(popover.cast(), c"app".as_ptr()).cast::<AppData>();
    let back = gobject::g_object_get_data(popover.cast(), c"back".as_ptr()) as isize as Gboolean;
    let steps = gobject::g_object_get_data(btn.cast(), c"steps".as_ptr()) as usize as c_uint;
    gtk::gtk_popover_popdown(popover.cast());
    go_history_directory(app, back, steps);
}

/// The folder as shown in the menu: its name, then where it is (~ for home)
unsafe fn history_item_new(app: *mut AppData, path: *const c_char) -> *mut Widget {
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 24);
    let name = remote_path_display_name(app, path);
    let label = gtk::gtk_label_new(name);
    glib::g_free(name.cast());
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(label, TRUE);
    gtk::gtk_box_append(row.cast(), label);

    let parent = glib::g_path_get_dirname(path);
    let home_len = home_prefix(parent, glib::g_get_home_dir());
    let remote_where = remote_path_display_parent(app, path); // machine:folder
    let where_ = if !remote_where.is_null() {
        remote_where
    } else if home_len > 0 {
        glib::g_strconcat(c"~".as_ptr(), parent.add(home_len), null::<c_char>())
    } else {
        glib::g_strdup(parent)
    };
    let dir = gtk::gtk_label_new(where_);
    gtk::gtk_widget_add_css_class(dir, c"dim-label".as_ptr());
    gtk::gtk_label_set_ellipsize(dir.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_START);
    gtk::gtk_label_set_max_width_chars(dir.cast(), 48);
    gtk::gtk_box_append(row.cast(), dir);
    glib::g_free(where_.cast());
    glib::g_free(parent.cast());

    let btn = gtk::gtk_button_new();
    gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
    gtk::gtk_button_set_child(btn.cast(), row);
    let shown_path = remote_path_display(app, path);
    gtk::gtk_widget_set_tooltip_text(btn, shown_path);
    glib::g_free(shown_path.cast());
    btn
}

unsafe extern "C" fn on_history_right_clicked(gesture: *mut gtk::GtkGestureClick, _n: c_int, _x: f64, _y: f64,
                                              data: glib::gpointer) {
    let app = data.cast::<AppData>();
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    let button = gtk::gtk_event_controller_get_widget(gesture.cast());
    let back = button == bar_get(app).history_back_btn;
    let folders = nav_history_folders(app, back as Gboolean);
    if (*folders).len == 0 {
        glib::g_ptr_array_unref(folders.cast());
        return;
    }

    let popover = popover_new(button);
    gtk::gtk_widget_set_halign(popover, gtk::GTK_ALIGN_START);
    gobject::g_object_set_data(popover.cast(), c"app".as_ptr(), app.cast());
    gobject::g_object_set_data(popover.cast(), c"back".as_ptr(), back as isize as glib::gpointer);

    let b = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    let mut i: c_uint = 0;
    while i < (*folders).len && i < HISTORY_MENU_MAX {
        let path = *(*folders).pdata.add(i as usize) as *const c_char;
        let item = history_item_new(app, path);
        // A deleted folder is listed but cannot be picked (no wait per item)
        let ok = vfs_is_remote(path) != FALSE || glib::g_file_test(path, glib::G_FILE_TEST_IS_DIR) != FALSE;
        gtk::gtk_widget_set_sensitive(item, ok as Gboolean);
        gobject::g_object_set_data(item.cast(), c"steps".as_ptr(), (i + 1) as usize as glib::gpointer);
        connect(item.cast(), c"clicked", on_history_item_clicked as *const (), popover.cast());
        gtk::gtk_box_append(b.cast(), item);
        i += 1;
    }
    glib::g_ptr_array_unref(folders.cast());
    popover_show(popover, b);
}

unsafe fn history_button_new(app: *mut AppData, icon: &CStr, tooltip: *const c_char) -> *mut Widget {
    let btn = icon_button_new(icon.as_ptr(), tooltip);
    gtk::gtk_widget_add_css_class(btn, c"breadcrumb-item".as_ptr());
    connect(btn.cast(), c"clicked", on_history_clicked as *const (), app.cast());
    let right = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(right.cast(), GDK_BUTTON_SECONDARY);
    connect(right.cast(), c"pressed", on_history_right_clicked as *const (), app.cast());
    gtk::gtk_widget_add_controller(btn, right.cast());
    btn
}

unsafe fn history_buttons_new(app: *mut AppData) -> *mut Widget {
    let t = bar_get(app);
    let b = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_set_valign(b, gtk::GTK_ALIGN_CENTER);
    t.history_back_btn = history_button_new(app, c"go-previous",
                                            tr_static("Back (Shift+H) — Right-Click: Folders Before"));
    t.history_fwd_btn = history_button_new(app, c"go-next",
                                           tr_static("Forward (Shift+L) — Right-Click: Folders After"));
    gtk::gtk_box_append(b.cast(), t.history_back_btn);
    gtk::gtk_box_append(b.cast(), t.history_fwd_btn);
    b
}

unsafe extern "C" fn on_layout_back_clicked(_btn: *mut gtk::GtkButton, data: glib::gpointer) {
    layout_history_back(data.cast());
}

unsafe extern "C" fn on_layout_fwd_clicked(_btn: *mut gtk::GtkButton, data: glib::gpointer) {
    layout_history_forward(data.cast());
}

unsafe fn layout_history_button_new(icon: &CStr, tooltip: *const c_char, cb: *const (), app: *mut AppData)
                                    -> *mut Widget {
    let btn = icon_button_new(icon.as_ptr(), tooltip);
    gtk::gtk_widget_add_css_class(btn, c"status-pill".as_ptr());
    gtk::gtk_widget_add_css_class(btn, c"layout-history-btn".as_ptr());
    gtk::gtk_widget_set_sensitive(btn, FALSE);
    connect(btn.cast(), c"clicked", cb, app.cast());
    btn
}

unsafe fn layout_controls_new(app: *mut AppData, layouts_btn: *mut Widget) -> *mut Widget {
    let t = bar_get(app);
    let b = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_set_valign(b, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_add_css_class(b, c"layout-history-group".as_ptr());
    t.layout_back_btn = layout_history_button_new(c"go-previous", tr_static("Previous Layout (Alt+Shift+Left)"),
                                                  on_layout_back_clicked as *const (), app);
    t.layout_fwd_btn = layout_history_button_new(c"go-next", tr_static("Next Layout (Alt+Shift+Right)"),
                                                 on_layout_fwd_clicked as *const (), app);
    gtk::gtk_box_append(b.cast(), t.layout_back_btn);
    gtk::gtk_box_append(b.cast(), layouts_btn);
    gtk::gtk_box_append(b.cast(), t.layout_fwd_btn);
    b
}

fn mode_name(mode: c_int) -> &'static CStr {
    match mode {
        EDITOR_MODE_VIM => c"Vim",
        EDITOR_MODE_EMACS => c"Emacs",
        _ => c"Notepad",
    }
}

/// The global mode only: an editor tab's own mode is set from its tab menu
unsafe extern "C" fn on_mode_item_clicked(b: *mut gtk::GtkButton, data: glib::gpointer) {
    let popover = data.cast::<Widget>();
    let app = gobject::g_object_get_data(b.cast(), c"app".as_ptr()).cast::<AppData>();
    let mode = gobject::g_object_get_data(b.cast(), c"mode".as_ptr()) as isize as c_int;
    gtk::gtk_popover_popdown(popover.cast());
    if !app.is_null() && mode != (*app).default_editor_mode {
        (*app).default_editor_mode = mode;
        (*app).nav_prefix = NAV_PREFIX_NONE; // a prefix of the old mode (g, C-x)
        (*app).nav_recenter_step = 0;
        search_mode_changed(app);
        update_path_label(app);
    }
}

unsafe extern "C" fn on_mode_pill_clicked(btn: *mut gtk::GtkButton, data: glib::gpointer) {
    let app = data.cast::<AppData>();
    let popover = popover_new(btn.cast());
    let b = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    margins(b, 6);
    let title = gtk::gtk_label_new(tr_static("Global Mode"));
    gtk::gtk_widget_add_css_class(title, c"dim-label".as_ptr());
    gtk::gtk_widget_set_margin_bottom(title, 2);
    gtk::gtk_box_append(b.cast(), title);
    for mode in [EDITOR_MODE_NOTEPAD, EDITOR_MODE_EMACS, EDITOR_MODE_VIM] {
        let item = gtk::gtk_button_new_with_label(mode_name(mode).as_ptr());
        gtk::gtk_button_set_has_frame(item.cast(), FALSE);
        if mode == (*app).default_editor_mode {
            gtk::gtk_widget_add_css_class(item, c"menu-item-current".as_ptr());
        }
        gobject::g_object_set_data(item.cast(), c"app".as_ptr(), app.cast());
        gobject::g_object_set_data(item.cast(), c"mode".as_ptr(), mode as isize as glib::gpointer);
        connect(item.cast(), c"clicked", on_mode_item_clicked as *const (), popover.cast());
        gtk::gtk_box_append(b.cast(), item);
    }
    popover_show(popover, b);
}

unsafe fn mode_button_new(app: *mut AppData) -> *mut Widget {
    let btn = gtk::gtk_button_new();
    gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
    gtk::gtk_widget_set_focusable(btn, FALSE);
    gtk::gtk_widget_add_css_class(btn, c"status-pill".as_ptr());
    gtk::gtk_widget_set_tooltip_text(btn,
                                     tr_static("Global Mode: Keys of the Explorer and Preview, Mode of New Editor Tabs"));
    connect(btn.cast(), c"clicked", on_mode_pill_clicked as *const (), app.cast());
    icon_button_set_content(btn, c"input-keyboard".as_ptr(), mode_name((*app).default_editor_mode).as_ptr());
    gobject::g_object_set_data(btn.cast(), c"mode-state".as_ptr(),
                               ((*app).default_editor_mode + 1) as isize as glib::gpointer);
    bar_get(app).mode_btn = btn;
    btn
}

/// A breadcrumb: its label, its folder, the icon before the label (icons.h)
struct Seg {
    label: *mut c_char,
    full_path: *mut c_char,
    glyph: Option<&'static CStr>,
}

/// A panel pill of the top bar: icon and label, no frame, never focused
unsafe fn pill_new(icon: &CStr, label: *const c_char, tooltip: *const c_char) -> *mut Widget {
    let btn = gtk::gtk_button_new();
    icon_button_set_content(btn, icon.as_ptr(), label);
    gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
    gtk::gtk_widget_set_focusable(btn, FALSE);
    gtk::gtk_widget_add_css_class(btn, c"status-pill".as_ptr());
    gtk::gtk_widget_set_tooltip_text(btn, tooltip);
    btn
}

/// A short vertical rule between groups of pills
unsafe fn separator_new() -> *mut Widget {
    let sep = gtk::gtk_separator_new(gtk::GTK_ORIENTATION_VERTICAL);
    gtk::gtk_widget_add_css_class(sep, c"topbar-sep".as_ptr());
    gtk::gtk_widget_set_valign(sep, gtk::GTK_ALIGN_CENTER);
    sep
}

unsafe fn breadcrumb_sep(text: &CStr) -> *mut Widget {
    let sep = gtk::gtk_label_new(text.as_ptr());
    gtk::gtk_widget_add_css_class(sep, c"breadcrumb-sep".as_ptr());
    sep
}

/// The segments of base_dir: its root (a machine's mount, a UNC share, ~,
/// a drive, /) then each folder
unsafe fn segments(app: *mut AppData) -> Vec<Seg> {
    let base = (*app).base_dir;
    let mut segs = Vec::new();
    let home = glib::g_get_home_dir();
    let home_len = home_prefix(base, home);

    // The mount of the active machine the folder is in: its own folder
    // (index 0) or one of its disks
    let act_rm: *mut RemoteMachine = remote_get_active_machine(app);
    let mut act_mount: *const c_char = null();
    let mut act_root: *const c_char = null();
    let mut act_index: c_uint = 0;
    let mut i: c_uint = 0;
    while !act_rm.is_null() && remote_machine_mount_nth(act_rm, i, &mut act_mount, &mut act_root) != FALSE {
        let n = libc::strlen(act_mount);
        let c = *base.add(n.min(libc::strlen(base))) as u8;
        if libc::strncmp(base, act_mount, n) == 0 && (c == 0 || c == b'/' || c == b'\\') {
            act_index = i;
            break;
        }
        act_mount = null();
        i += 1;
    }
    let is_remote_mount = !act_mount.is_null();

    // A UNC folder: "\\host\share" first, "WSL: Ubuntu" for a
    // distribution's files
    let mut unc_host: *mut c_char = null_mut();
    let mut unc_share: *mut c_char = null_mut();
    let unc_len = if is_remote_mount { 0 } else { wsl_unc_root(base, &mut unc_host, &mut unc_share) };
    glib::g_free(unc_host.cast());
    glib::g_free(unc_share.cast());

    let accum: *mut c_char;
    let rest: *const c_char;
    let b0 = *base as u8;
    if unc_len > 0 {
        let distro = wsl_distro_of_path(base);
        let root_title = if distro.is_null() {
            glib::g_strndup(base, unc_len)
        } else {
            glib::g_strdup_printf(c"WSL: %s".as_ptr(), distro)
        };
        let root_path = glib::g_strndup(base, unc_len);
        let glyph = if distro.is_null() { c"folder-remote" } else { c"computer" };
        accum = glib::g_strdup(root_path);
        segs.push(Seg { label: root_title, full_path: root_path, glyph: Some(glyph) });
        rest = base.add(unc_len);
        glib::g_free(distro.cast());
    } else if is_remote_mount {
        let mount_len = libc::strlen(act_mount);
        let label = if (*act_rm).name.is_null() { (*act_rm).host } else { (*act_rm).name };
        let root_title = if act_index == 0 {
            glib::g_strdup(label)
        } else {
            glib::g_strdup_printf(c"%s:%s".as_ptr(), label, act_root)
        };
        segs.push(Seg { label: root_title, full_path: glib::g_strdup(act_mount), glyph: Some(c"remote-connected") });
        accum = glib::g_strdup(act_mount);
        rest = base.add(mount_len);
    } else if home_len > 0 {
        segs.push(Seg { label: glib::g_strdup(c"~".as_ptr()), full_path: glib::g_strdup(home), glyph: Some(c"home") });
        accum = glib::g_strdup(home);
        rest = base.add(home_len);
    } else if b0.is_ascii_alphabetic() && *base.add(1) as u8 == b':' {
        let letter = b0.to_ascii_uppercase() as c_int;
        let root_title = glib::g_strdup_printf(c"%c:".as_ptr(), letter);
        let drive_root = glib::g_strdup_printf(c"%c:\\".as_ptr(), letter);
        accum = glib::g_strdup(drive_root);
        segs.push(Seg { label: root_title, full_path: drive_root, glyph: Some(c"root") });
        let c2 = *base.add(2) as u8;
        rest = base.add(if c2 == b'\\' || c2 == b'/' { 3 } else { 2 });
    } else {
        segs.push(Seg { label: glib::g_strdup(c"/".as_ptr()), full_path: glib::g_strdup(c"/".as_ptr()),
                        glyph: Some(c"root") });
        accum = glib::g_strdup(c"/".as_ptr());
        rest = base;
    }

    let mut accum = accum;
    let rest_norm = glib::g_strdup(rest);
    let mut p = rest_norm;
    while *p != 0 {
        if *p as u8 == b'\\' {
            *p = b'/' as c_char;
        }
        p = p.add(1);
    }
    let parts = glib::g_strsplit(rest_norm, c"/".as_ptr(), -1);
    glib::g_free(rest_norm.cast());
    let mut k = 0;
    while !parts.is_null() && !(*parts.add(k)).is_null() {
        let part = *parts.add(k);
        k += 1;
        if *part == 0 {
            continue;
        }
        let next = glib::g_build_filename(accum, part, null::<c_char>());
        glib::g_free(accum.cast());
        accum = next;
        segs.push(Seg { label: glib::g_strdup(part), full_path: glib::g_strdup(accum), glyph: None });
    }
    glib::g_strfreev(parts);
    glib::g_free(accum.cast());
    segs
}

unsafe fn build_breadcrumbs(app: *mut AppData, crumbs: *mut Widget) {
    loop {
        let child = gtk::gtk_widget_get_first_child(crumbs);
        if child.is_null() {
            break;
        }
        gtk::gtk_box_remove(crumbs.cast(), child);
    }
    let segs = segments(app);
    let total = segs.len();
    let mut i = 0;
    while i < total {
        // Collapse middle segments if path is very deep (> 6 segments)
        if total > 6 && i == 1 {
            gtk::gtk_box_append(crumbs.cast(), breadcrumb_sep(c"›"));
            gtk::gtk_box_append(crumbs.cast(), breadcrumb_sep(c"…"));
            i = total - 4;
        }
        if i > 0 {
            gtk::gtk_box_append(crumbs.cast(), breadcrumb_sep(c"›"));
        }
        let s = &segs[i];
        let is_last = i == total - 1;
        let glyph = if is_last && i > 0 { Some(c"folder") } else { s.glyph };
        let btn = gtk::gtk_button_new();
        match glyph {
            Some(g) => gtk::gtk_button_set_child(btn.cast(), glyph_label_new(g.as_ptr(), s.label)),
            None => gtk::gtk_button_set_label(btn.cast(), s.label),
        }
        gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
        gtk::gtk_widget_set_focusable(btn, FALSE);
        gtk::gtk_widget_add_css_class(btn, if is_last { c"breadcrumb-current" } else { c"breadcrumb-item" }.as_ptr());
        let shown_path = remote_path_display(app, s.full_path);
        gtk::gtk_widget_set_tooltip_text(btn, shown_path);
        glib::g_free(shown_path.cast());
        gobject::g_object_set_data_full(btn.cast(), c"target-path".as_ptr(), glib::g_strdup(s.full_path).cast(),
                                        Some(glib::g_free));
        connect(btn.cast(), c"clicked", on_breadcrumb_clicked as *const (), app.cast());
        gtk::gtk_box_append(crumbs.cast(), btn);
        i += 1;
    }
    for s in segs {
        glib::g_free(s.label.cast());
        glib::g_free(s.full_path.cast());
    }
    gobject::g_object_set_data_full(crumbs.cast(), c"built-dir".as_ptr(), glib::g_strdup((*app).base_dir).cast(),
                                    Some(glib::g_free));
}

/// # Safety
/// `app` is an AppData; main thread.
#[no_mangle]
pub unsafe extern "C" fn update_path_label(app: *mut AppData) {
    const SORT_NAMES: [&CStr; SORT_COUNT] = [c"name", c"date", c"size", c"ext"];
    let t = bar_get(app);

    if !t.path_label.is_null() {
        let text = glib::g_strdup_printf(c"Directory: %s   [sort: %s] [hidden: %s] [view: %s]".as_ptr(),
                                         (*app).base_dir, SORT_NAMES[(*app).sort_mode as usize].as_ptr(),
                                         if (*app).show_hidden != FALSE { c"on" } else { c"off" }.as_ptr(),
                                         if (*app).sidebar_view == SIDEBAR_VIEW_BOOKMARKS {
                                             c"bookmarks"
                                         } else {
                                             c"files"
                                         }
                                         .as_ptr());
        gtk::gtk_label_set_text(t.path_label.cast(), text);
        glib::g_free(text.cast());
    }

    if !t.breadcrumb_box.is_null() && !(*app).base_dir.is_null() {
        let built_dir = gobject::g_object_get_data(t.breadcrumb_box.cast(), c"built-dir".as_ptr()).cast::<c_char>();
        if glib::g_strcmp0(built_dir, (*app).base_dir) != 0 {
            build_breadcrumbs(app, t.breadcrumb_box);
        }
    }

    if !t.history_back_btn.is_null() {
        gtk::gtk_widget_set_sensitive(t.history_back_btn, nav_history_can_go(app, TRUE));
        gtk::gtk_widget_set_sensitive(t.history_fwd_btn, nav_history_can_go(app, FALSE));
    }
    if !t.layout_back_btn.is_null() {
        gtk::gtk_widget_set_sensitive(t.layout_back_btn, layout_history_can_go(app, TRUE));
        gtk::gtk_widget_set_sensitive(t.layout_fwd_btn, layout_history_can_go(app, FALSE));
    }

    if !t.mode_btn.is_null() {
        // Rebuilt only when the mode changes (stored as mode + 1)
        let state = (*app).default_editor_mode + 1;
        if gobject::g_object_get_data(t.mode_btn.cast(), c"mode-state".as_ptr()) as isize as c_int != state {
            icon_button_set_content(t.mode_btn, c"input-keyboard".as_ptr(), mode_name((*app).default_editor_mode).as_ptr());
            gobject::g_object_set_data(t.mode_btn.cast(), c"mode-state".as_ptr(), state as isize as glib::gpointer);
        }
    }

    let files_vis = (*app).left_vbox.is_null() || visible((*app).left_vbox);
    let preview_vis = (*app).viewer_box.is_null() || visible((*app).viewer_box);
    let editor_vis = editor_shown(app);
    let term_vis = shown((*app).term_scroll);

    if !(*app).editor_paned.is_null() {
        gtk::gtk_widget_set_visible((*app).editor_paned, (preview_vis || editor_vis) as Gboolean);
    }
    if !(*app).right_paned.is_null() {
        gtk::gtk_widget_set_visible((*app).right_paned, (preview_vis || editor_vis || term_vis) as Gboolean);
    }

    if !t.files_btn.is_null() {
        set_class(t.files_btn, c"pill-active", files_vis);
    }
    if !t.preview_btn.is_null() {
        // Editor tabs sharing the panel make it more than a preview
        if (*app).editor_dedicated == FALSE && editor_has_dockable_tabs(app) != FALSE {
            icon_button_set_content(t.preview_btn, c"document-print-preview".as_ptr(), tr_static("Main"));
            gtk::gtk_widget_set_tooltip_text(t.preview_btn, tr_static("Show / Hide Main Panel (Preview and Editor Tabs)"));
        } else {
            icon_button_set_content(t.preview_btn, c"document-print-preview".as_ptr(), tr_static("Preview"));
            gtk::gtk_widget_set_tooltip_text(t.preview_btn, tr_static("Show / Hide Preview Panel"));
        }
        set_class(t.preview_btn, c"pill-active", preview_vis);
    }
    if !t.split_btn.is_null() {
        // Nothing to move or dock without a tab
        gtk::gtk_widget_set_visible(t.split_btn, editor_has_dockable_tabs(app));
        if (*app).editor_dedicated != FALSE {
            gtk::gtk_widget_add_css_class(t.split_btn, c"tab-action-active".as_ptr());
            icon_button_set_content(t.split_btn, c"view-paged".as_ptr(), null());
            gtk::gtk_widget_set_tooltip_text(t.split_btn, tr_static("Merge Tabs into Main Panel"));
        } else {
            gtk::gtk_widget_remove_css_class(t.split_btn, c"tab-action-active".as_ptr());
            icon_button_set_content(t.split_btn, c"view-dual".as_ptr(), null());
            gtk::gtk_widget_set_tooltip_text(t.split_btn, tr_static("Split Preview Tab from Main Panel"));
        }
    }
    if !t.swap_btn.is_null() {
        // Only while the preview and the editor panel are side by side
        let on = preview_vis && editor_vis && editor_has_dockable_tabs(app) != FALSE;
        gtk::gtk_widget_set_visible(t.swap_btn, on as Gboolean);
    }
    if !t.term_btn.is_null() {
        let act_rm = remote_get_active_machine(app);
        if !act_rm.is_null() {
            let name = if (*act_rm).name.is_null() { (*act_rm).host } else { (*act_rm).name };
            let term_label = glib::g_strdup_printf(tr("SSH: %s").as_ptr(), name);
            icon_button_set_content(t.term_btn, c"network-server".as_ptr(), term_label);
            glib::g_free(term_label.cast());
            let tip = glib::g_strdup_printf(
                tr("Connected to remote machine: %s (%s). Click to toggle SSH terminal (Ctrl+T)").as_ptr(), name,
                (*act_rm).host);
            gtk::gtk_widget_set_tooltip_text(t.term_btn, tip);
            glib::g_free(tip.cast());
        } else {
            icon_button_set_content(t.term_btn, c"utilities-terminal".as_ptr(), tr_static("Terminal"));
            gtk::gtk_widget_set_tooltip_text(t.term_btn, tr_static("Show / Hide Terminal Panel (Ctrl+T)"));
        }
        set_class(t.term_btn, c"pill-active", term_vis);
    }
    if !t.help_btn.is_null() {
        // Lit while the cheat sheet or the Help tab is open
        let help_vis = shown((*app).help_window) || help_guide_is_open(app) != FALSE;
        set_class(t.help_btn, c"pill-active", help_vis);
    }

    sysmon_indicator_sync(t.sysmon_btn, app);

    // Explorer panel header (VS Code style): view title + current folder section
    if sidebar_header_update(app) != FALSE {
        git_tab_update(app, (*app).base_dir);
    }

    app_emit(app, APP_EVENT_STATUS_CHANGED);
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
}

/// # Safety
/// `app` is an AppData, the widgets new ones; main thread.
#[no_mangle]
pub unsafe extern "C" fn topbar_new(app: *mut AppData, ws_minimap: *mut Widget, layouts_btn: *mut Widget,
                                    prefs_btn: *mut Widget) -> *mut Widget {
    let t = bar_get(app);

    t.path_label = gtk::gtk_label_new(null());
    gtk::gtk_widget_set_visible(t.path_label, FALSE);

    t.breadcrumb_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 2);
    gtk::gtk_widget_set_valign(t.breadcrumb_box, gtk::GTK_ALIGN_CENTER);

    t.files_btn = pill_new(c"folder", tr_static("Explorer"), tr_static("Show / Hide Explorer Panel"));
    connect(t.files_btn.cast(), c"clicked", on_files_pill_clicked as *const (), app.cast());
    t.preview_btn = pill_new(c"document-print-preview", tr_static("Preview"), tr_static("Show / Hide Preview Panel"));
    connect(t.preview_btn.cast(), c"clicked", on_preview_pill_clicked as *const (), app.cast());
    t.term_btn = pill_new(c"utilities-terminal", tr_static("Terminal"), tr_static("Show / Hide Terminal Panel"));
    connect(t.term_btn.cast(), c"clicked", on_term_pill_clicked as *const (), app.cast());
    t.help_btn = pill_new(c"dialog-question", tr_static("Help"),
                          tr_static("User Guide (F1) — Right-Click: Keyboard Shortcuts (?)"));
    connect(t.help_btn.cast(), c"clicked", on_help_pill_clicked as *const (), app.cast());
    let help_right = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(help_right.cast(), GDK_BUTTON_SECONDARY);
    connect(help_right.cast(), c"pressed", on_help_pill_right_clicked as *const (), app.cast());
    gtk::gtk_widget_add_controller(t.help_btn, help_right.cast());

    t.sysmon_btn = sysmon_indicator_new(app);
    t.clock = clock_pill_new(&(*app).settings);

    // Pushes the rest of the row to the right
    let spacer = gtk::gtk_label_new(c" ".as_ptr());
    gtk::gtk_widget_set_halign(spacer, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_hexpand(spacer, TRUE);

    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_set_name(row, c"statusbar".as_ptr());
    let history = history_buttons_new(app);
    let notice = create_topbar_notice(app);
    let mode = mode_button_new(app);
    let layouts = layout_controls_new(app, layouts_btn);
    let t = bar_get(app);
    for w in [t.path_label, history, t.breadcrumb_box, spacer, notice, t.clock, t.sysmon_btn, mode, ws_minimap,
              layouts, prefs_btn, separator_new(), t.files_btn, t.preview_btn, t.term_btn, separator_new(),
              t.help_btn] {
        gtk::gtk_box_append(row.cast(), w);
    }
    row
}

/// A flat button of the preview notebook's tab strip
unsafe fn tab_action_button_new(icon: &CStr, name: &CStr, tooltip: *const c_char) -> *mut Widget {
    let btn = icon_button_new(icon.as_ptr(), tooltip);
    gtk::gtk_widget_set_name(btn, name.as_ptr());
    gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
    gtk::gtk_widget_set_focusable(btn, FALSE);
    gtk::gtk_widget_add_css_class(btn, c"tab-action-btn".as_ptr());
    btn
}

/// # Safety
/// `app` is an AppData; main thread.
#[no_mangle]
pub unsafe extern "C" fn topbar_split_button_new(app: *mut AppData) -> *mut Widget {
    let t = bar_get(app);
    t.split_btn = tab_action_button_new(c"view-dual", c"tab-split-btn", tr_static("Split Preview Tab from Main Panel"));
    connect(t.split_btn.cast(), c"clicked", on_split_btn_clicked as *const (), app.cast());
    t.swap_btn = tab_action_button_new(c"swap-horizontal", c"tab-swap-btn", tr_static("Swap Preview and Editor Panels"));
    gtk::gtk_widget_set_visible(t.swap_btn, FALSE);
    connect(t.swap_btn.cast(), c"clicked", on_swap_btn_clicked as *const (), app.cast());
    let b = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_box_append(b.cast(), t.split_btn);
    gtk::gtk_box_append(b.cast(), t.swap_btn);
    b
}

/// # Safety
/// `app` is an AppData.
#[no_mangle]
pub unsafe extern "C" fn topbar_set_timer(app: *mut AppData, minutes: c_int) {
    clock_pill_set_timer(bar_get(app).clock, minutes);
}

/// # Safety
/// `app` is an AppData.
#[no_mangle]
pub unsafe extern "C" fn topbar_set_timer_expiry(app: *mut AppData, expiry: c_int) {
    clock_pill_set_expiry(bar_get(app).clock, expiry);
}

/// # Safety
/// `app` is an AppData, `settings` Settings.
#[no_mangle]
pub unsafe extern "C" fn topbar_set_clock(app: *mut AppData, settings: *const Settings) {
    clock_pill_set_display(bar_get(app).clock, settings);
}

/// # Safety
/// `app` is an AppData.
#[no_mangle]
pub unsafe extern "C" fn topbar_free(app: *mut AppData) {
    glib::g_free((*app).topbar);
    (*app).topbar = null_mut();
}
