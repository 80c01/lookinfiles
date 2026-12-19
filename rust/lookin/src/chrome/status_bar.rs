//! Panel status bars (chrome/status_bar.rs): the explorer bar (Git
//! branch, app_notice() messages, shown in the top bar while the explorer
//! is hidden, sort order) and the preview bar (name, size, modification
//! date, type and encoding of the previewed entry). Editor tabs have their
//! own bar (editor_modes).
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_events::{app_emit, app_notice, app_notice_get, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{AppData, EditorTab};
use crate::core::file_types::{file_extension, file_kind_from_name, file_kind_label};
use crate::core::remote_path::remote_path_display;
use crate::core::vfs::{vfs_is_remote, vfs_peek, VfsEntry};
use crate::explorer::explorer_row::ExplorerRow;
use crate::explorer::explorer_tree::explorer_tree_get_selected;
use crate::explorer::file_list_nav::{cycle_sort_mode, reload_directory, undo_last_file_move};
use crate::gettext::{ntr, tr, tr_static};
use crate::git::git_remote::{git_remote_checkout, git_remote_list_branches};
use crate::git::git_state::{
    git_state_ahead, git_state_behind, git_state_branch, git_state_has_changes, git_state_has_upstream,
    git_state_root, GitState,
};
use crate::git::git_utils::{find_git_root, git_checkout_branch, git_list_branches, git_read_branch, GitBranchInfo};
use crate::preview::dir_summary::dir_summary_format_age;
use crate::preview::preview_location::preview_location_current;
use crate::preview::preview_state::{
    preview_state_content_type, preview_state_encoding, preview_state_kind, preview_state_name, preview_state_path,
};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};
use crate::core::app_events::{APP_EVENT_GIT_STATUS_CHANGED, APP_EVENT_QUIT};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

use crate::core::app_types::{SIDEBAR_VIEW_FILES, SORT_COUNT};

extern "C" {
    fn g_dpgettext2(domain: *const c_char, context: *const c_char, msgid: *const c_char) -> *const c_char;
    fn g_stat(path: *const c_char, buf: *mut libc::stat) -> c_int;
}

#[cfg(have_gsv)]
extern "C" {
    fn gtk_source_language_manager_get_default() -> *mut c_void;
    fn gtk_source_language_manager_guess_language(mgr: *mut c_void, name: *const c_char, ctype: *const c_char)
                                                  -> *mut c_void;
    fn gtk_source_language_get_name(language: *mut c_void) -> *const c_char;
}

/// Private to this file: the widgets of the explorer bar, the top-bar
/// notice and the preview bar (NULL until their create_*() call)
#[repr(C)]
struct StatusBars {
    branch: *mut Widget,        // explorer bar: Git branch of base_dir
    notice_label: *mut Widget,  // explorer bar: app_notice() message
    undo_btn: *mut Widget,      // explorer bar: Undo after the message
    sort: *mut Widget,          // explorer bar: sort order of the files view
    topbar_notice: *mut Widget, // top bar: the message while the explorer is hidden
    topbar_notice_label: *mut Widget,
    topbar_undo_btn: *mut Widget,
    preview_bar: *mut Widget, // shown under the preview page
    selection: *mut Widget,   // preview bar: previewed entry name
    size: *mut Widget,        // preview bar: file size
    mtime: *mut Widget,       // preview bar: modification age, full date in the tooltip
    type_: *mut Widget,       // preview bar: file type / language
    encoding: *mut Widget,    // preview bar: text encoding, hidden if not text
    location: *mut Widget,    // preview bar: path of the value at the cursor (JSON)
}

unsafe fn bars_get(app: *mut AppData) -> &'static mut StatusBars {
    if (*app).status_bars.is_null() {
        (*app).status_bars = glib::g_malloc0(std::mem::size_of::<StatusBars>());
    }
    &mut *((*app).status_bars as *mut StatusBars)
}

unsafe fn bars_of(app: *mut AppData) -> Option<&'static mut StatusBars> {
    ((*app).status_bars as *mut StatusBars).as_mut()
}

/// Forget the bars' widgets (at exit)
///
/// # Safety
/// `app` is the application's data.
pub unsafe extern "C" fn status_bar_free(app: *mut AppData) {
    glib::g_free((*app).status_bars);
    (*app).status_bars = null_mut();
}

/// How long an app_notice() message stays
const NOTICE_SECONDS: c_uint = 8;

thread_local! {
    static NOTICE_TIMEOUT_ID: Cell<c_uint> = const { Cell::new(0) };
    static NOTICE_SHOWN_SERIAL: Cell<c_uint> = const { Cell::new(0) };
    static GIT_BRANCHES_POPOVER: Cell<*mut Widget> = const { Cell::new(null_mut()) };
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type PressedHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);

unsafe extern "C" fn on_notice_timeout(data: *mut c_void) -> Gboolean {
    NOTICE_TIMEOUT_ID.with(|c| c.set(0));
    app_notice(data as *mut AppData, null(), FALSE);
    glib::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_undo_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    undo_last_file_move(data as *mut AppData);
}

unsafe fn set_notice(label: *mut Widget, undo: *mut Widget, text: *const c_char, with_undo: bool) {
    if label.is_null() {
        return;
    }
    gtk::gtk_label_set_text(label.cast(), if text.is_null() { c"".as_ptr() } else { text });
    gtk::gtk_widget_set_visible(label, (!text.is_null()) as Gboolean);
    gtk::gtk_widget_set_visible(undo, (!text.is_null() && with_undo) as Gboolean);
}

/// The app_notice() message and its Undo button, in the explorer bar or,
/// while the explorer is hidden, in the top bar; a new message restarts the
/// timeout
unsafe fn update_notice(app: *mut AppData) {
    let b = bars_get(app);
    let mut undo: Gboolean = FALSE;
    let mut serial: c_uint = 0;
    let notice = app_notice_get(app, &mut undo, &mut serial);
    let shown = !notice.is_null();
    let in_explorer = (*app).left_vbox.is_null() || gtk::gtk_widget_get_visible((*app).left_vbox) != FALSE;
    set_notice(b.notice_label, b.undo_btn, if in_explorer { notice } else { null() }, undo != FALSE);
    set_notice(b.topbar_notice_label, b.topbar_undo_btn, if in_explorer { null() } else { notice }, undo != FALSE);
    if !b.topbar_notice.is_null() {
        gtk::gtk_widget_set_visible(b.topbar_notice, (shown && !in_explorer) as Gboolean);
    }
    if NOTICE_SHOWN_SERIAL.with(|c| c.get()) != serial {
        NOTICE_SHOWN_SERIAL.with(|c| c.set(serial));
        let id = NOTICE_TIMEOUT_ID.with(|c| c.get());
        if id != 0 {
            glib::g_source_remove(id);
            NOTICE_TIMEOUT_ID.with(|c| c.set(0));
        }
        if shown {
            let id = glib::g_timeout_add_seconds(NOTICE_SECONDS, Some(on_notice_timeout), app.cast());
            NOTICE_TIMEOUT_ID.with(|c| c.set(id));
        }
    }
}

unsafe fn undo_button_new(app: *mut AppData) -> *mut Widget {
    let undo = gtk::gtk_button_new_with_mnemonic(tr_static("_Undo"));
    gtk::gtk_button_set_has_frame(undo.cast(), FALSE);
    gtk::gtk_widget_set_focusable(undo, FALSE);
    gtk::gtk_widget_set_tooltip_text(undo, tr_static("Undo the Last Trash or Rename (u)"));
    gtk::gtk_widget_set_visible(undo, FALSE);
    connect(undo.cast(), c"clicked", on_undo_clicked as ClickedHandler as *const (), app.cast());
    undo
}

/// A branch checkout, run in a worker thread (libgit2 rewrites the work tree)
struct BranchSwitchData {
    app: *mut AppData,
    dir: *mut c_char,
    branch_name: *mut c_char,
    ok: bool,
    err_msg: *mut c_char,
}

unsafe extern "C" fn branch_switch_data_free(data: *mut c_void) {
    let bd = Box::from_raw(data as *mut BranchSwitchData);
    glib::g_free(bd.dir.cast());
    glib::g_free(bd.branch_name.cast());
    glib::g_free(bd.err_msg.cast());
}

unsafe extern "C" fn switch_branch_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, task_data: *mut c_void,
                                          _cancellable: *mut gio::GCancellable) {
    let bd = &mut *(task_data as *mut BranchSwitchData);
    bd.ok = if vfs_is_remote(crate::glib::cstr(bd.dir).unwrap_or_default()) {
        match git_remote_checkout(crate::glib::cstr(bd.dir).unwrap_or_default(),
                                  crate::glib::cstr(bd.branch_name).unwrap_or_default()) {
            Ok(()) => true,
            Err(msg) => {
                bd.err_msg = crate::glib::strdup(&msg);
                false
            }
        }
    } else {
        match git_checkout_branch(crate::glib::cstr(bd.dir).unwrap_or_default(),
                                  crate::glib::cstr(bd.branch_name).unwrap_or_default()) {
            Ok(()) => true,
            Err(msg) => {
                bd.err_msg = crate::glib::strdup(&msg);
                false
            }
        }
    };
    gio::g_task_return_boolean(task, TRUE);
}

unsafe extern "C" fn on_branch_switched(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult,
                                        _user_data: *mut c_void) {
    let bd = &*(gio::g_task_get_task_data(res.cast()) as *mut BranchSwitchData);
    let app = bd.app;
    if bd.ok {
        let msg = glib::g_strdup_printf(tr("Switched to branch “%s”").as_ptr(), bd.branch_name);
        app_notice(app, msg, FALSE);
        glib::g_free(msg.cast());
        // The explorer may have moved elsewhere meanwhile: only reload the
        // listing that showed the repository
        if glib::g_strcmp0((*app).base_dir, bd.dir) == 0 {
            reload_directory(app, bd.dir);
        }
        app_emit(app, APP_EVENT_GIT_STATUS_CHANGED);
        app_emit(app, APP_EVENT_STATUS_CHANGED);
    } else {
        let err = if bd.err_msg.is_null() { c"unknown error".as_ptr() } else { bd.err_msg as *const c_char };
        let msg = glib::g_strdup_printf(tr("Could not switch to branch “%s”: %s").as_ptr(), bd.branch_name, err);
        app_notice(app, msg, FALSE);
        glib::g_free(msg.cast());
    }
}

unsafe fn start_branch_switch(app: *mut AppData, branch_name: *const c_char) {
    let bd = Box::into_raw(Box::new(BranchSwitchData { app, dir: glib::g_strdup((*app).base_dir),
                                                       branch_name: glib::g_strdup(branch_name), ok: false,
                                                       err_msg: null_mut() }));
    let task = gio::g_task_new(null_mut(), null_mut(), Some(on_branch_switched), null_mut());
    gio::g_task_set_task_data(task, bd.cast(), Some(branch_switch_data_free));
    gio::g_task_run_in_thread(task, Some(switch_branch_thread));
    gobject::g_object_unref(task.cast());
}

unsafe extern "C" fn on_branch_item_clicked(btn: *mut gtk::GtkButton, data: *mut c_void) {
    let popover = data as *mut Widget;
    let app = gobject::g_object_get_data(btn.cast(), c"app".as_ptr()) as *mut AppData;
    let branch_name = gobject::g_object_get_data(btn.cast(), c"branch-name".as_ptr()) as *const c_char;
    let is_head = gobject::g_object_get_data(btn.cast(), c"is-head".as_ptr()) as isize as c_int;

    gtk::gtk_popover_popdown(popover.cast());

    if is_head != 0 || app.is_null() || branch_name.is_null() {
        return;
    }

    if !(*app).base_dir.is_null() {
        start_branch_switch(app, branch_name);
    }
}

unsafe extern "C" fn unparent_idle(data: *mut c_void) -> Gboolean {
    gtk::gtk_widget_unparent(data.cast());
    gobject::g_object_unref(data.cast());
    glib::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_branches_popover_closed(popover: *mut gtk::GtkPopover, _data: *mut c_void) {
    GIT_BRANCHES_POPOVER.with(|c| c.set(null_mut()));
    glib::g_idle_add(Some(unparent_idle), gobject::g_object_ref(popover.cast()).cast());
}

unsafe extern "C" fn on_branches_popover_key_pressed(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint,
                                                     _keycode: c_uint, state: gtk4::gdk::ffi::GdkModifierType,
                                                     data: *mut c_void) -> Gboolean {
    use gtk4::gdk::ffi as gdk;
    let popover = data as *mut Widget;
    let mods = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK);
    if (mods & gdk::GDK_CONTROL_MASK) != 0 && (keyval == gdk::GDK_KEY_q as c_uint || keyval == gdk::GDK_KEY_Q as c_uint)
    {
        let app = gobject::g_object_get_data(popover.cast(), c"app".as_ptr()) as *mut AppData;
        gtk::gtk_popover_popdown(popover.cast());
        if !app.is_null() {
            app_emit(app, APP_EVENT_QUIT);
            return TRUE;
        }
    }
    FALSE
}

unsafe fn dim_label(text: *const c_char) -> *mut Widget {
    let label = gtk::gtk_label_new(text);
    gtk::gtk_widget_add_css_class(label, c"dim-label".as_ptr());
    label
}

/// The branches popover, over the branch of the status bar (takes branches)
unsafe fn popup_branches(app: *mut AppData, branches: Vec<GitBranchInfo>) {
    let b = bars_get(app);
    let popover = gtk::gtk_popover_new();
    GIT_BRANCHES_POPOVER.with(|c| c.set(popover));
    gtk::gtk_widget_set_parent(popover, b.branch);
    gtk::gtk_popover_set_has_arrow(popover.cast(), FALSE);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_TOP);
    gtk::gtk_widget_set_halign(popover, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_size_request(popover, 260, -1);
    gobject::g_object_set_data(popover.cast(), c"app".as_ptr(), app.cast());

    let key_ctrl = gtk::gtk_event_controller_key_new();
    type KeyHandler =
        unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gtk4::gdk::ffi::GdkModifierType,
                             *mut c_void) -> Gboolean;
    connect(key_ctrl.cast(), c"key-pressed", on_branches_popover_key_pressed as KeyHandler as *const (),
            popover.cast());
    gtk::gtk_widget_add_controller(popover, key_ctrl);

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    gtk::gtk_widget_set_margin_start(bx, 4);
    gtk::gtk_widget_set_margin_end(bx, 4);
    gtk::gtk_widget_set_margin_top(bx, 4);
    gtk::gtk_widget_set_margin_bottom(bx, 4);

    let title = dim_label(tr_static("Git Branches"));
    gtk::gtk_widget_set_margin_start(title, 6);
    gtk::gtk_widget_set_margin_top(title, 2);
    gtk::gtk_widget_set_margin_bottom(title, 4);
    gtk::gtk_label_set_xalign(title.cast(), 0.0);
    gtk::gtk_box_append(bx.cast(), title);

    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_max_content_height(scroll.cast(), 280);
    gtk::gtk_scrolled_window_set_propagate_natural_height(scroll.cast(), TRUE);
    gtk::gtk_scrolled_window_set_propagate_natural_width(scroll.cast(), TRUE);

    let list_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 1);
    let mut has_remote_sep = false;

    for info in &branches {
        if info.is_remote && !has_remote_sep {
            has_remote_sep = true;
            let sep = gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL);
            gtk::gtk_widget_set_margin_top(sep, 4);
            gtk::gtk_widget_set_margin_bottom(sep, 4);
            gtk::gtk_box_append(list_box.cast(), sep);

            let rem_title = dim_label(tr_static("Remote Branches"));
            gtk::gtk_widget_set_margin_start(rem_title, 6);
            gtk::gtk_widget_set_margin_bottom(rem_title, 2);
            gtk::gtk_label_set_xalign(rem_title.cast(), 0.0);
            gtk::gtk_box_append(list_box.cast(), rem_title);
        }

        let btn = gtk::gtk_button_new();
        gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
        gtk::gtk_widget_add_css_class(btn, c"flat".as_ptr());

        let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);

        let mark = gtk::gtk_label_new(c"●".as_ptr());
        gtk::gtk_widget_set_opacity(mark, if info.is_head { 1.0 } else { 0.0 });
        gtk::gtk_box_append(row.cast(), mark);

        let icon_label = gtk::gtk_label_new(c"⎇".as_ptr());
        if info.is_remote {
            gtk::gtk_widget_add_css_class(icon_label, c"dim-label".as_ptr());
        }
        gtk::gtk_box_append(row.cast(), icon_label);

        let name_label = gtk::gtk_label_new(info.name.as_ptr());
        gtk::gtk_label_set_xalign(name_label.cast(), 0.0);
        gtk::gtk_label_set_ellipsize(name_label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_MIDDLE);
        gtk::gtk_widget_set_hexpand(name_label, TRUE);
        if info.is_remote {
            gtk::gtk_widget_add_css_class(name_label, c"dim-label".as_ptr());
        }
        gtk::gtk_box_append(row.cast(), name_label);

        if info.is_head {
            gtk::gtk_widget_add_css_class(btn, c"menu-item-current".as_ptr());
            let cur = dim_label(tr_static("(current)"));
            gtk::gtk_box_append(row.cast(), cur);
            gtk::gtk_widget_set_tooltip_text(btn, tr_static("Currently checked out branch"));
        } else if info.is_remote {
            let tip = glib::g_strdup_printf(tr("Switch to remote tracking branch %s").as_ptr(), info.name.as_ptr());
            gtk::gtk_widget_set_tooltip_text(btn, tip);
            glib::g_free(tip.cast());
        } else {
            let tip = glib::g_strdup_printf(tr("Switch to branch %s").as_ptr(), info.name.as_ptr());
            gtk::gtk_widget_set_tooltip_text(btn, tip);
            glib::g_free(tip.cast());
        }

        gtk::gtk_button_set_child(btn.cast(), row);

        gobject::g_object_set_data(btn.cast(), c"app".as_ptr(), app.cast());
        gobject::g_object_set_data_full(btn.cast(), c"branch-name".as_ptr(), glib::g_strdup(info.name.as_ptr()).cast(),
                                        Some(glib::g_free));
        gobject::g_object_set_data(btn.cast(), c"is-head".as_ptr(), info.is_head as isize as *mut c_void);
        connect(btn.cast(), c"clicked", on_branch_item_clicked as ClickedHandler as *const (), popover.cast());

        gtk::gtk_box_append(list_box.cast(), btn);
    }

    drop(branches);

    gtk::gtk_scrolled_window_set_child(scroll.cast(), list_box);
    gtk::gtk_box_append(bx.cast(), scroll);

    gtk::gtk_popover_set_child(popover.cast(), bx);
    type ClosedHandler = unsafe extern "C" fn(*mut gtk::GtkPopover, *mut c_void);
    connect(popover.cast(), c"closed", on_branches_popover_closed as ClosedHandler as *const (), null_mut());
    gtk::gtk_popover_popup(popover.cast());
}

/// A remote machine's branches, listed there (git for-each-ref) off the
/// interface thread
struct BranchList {
    app: *mut AppData,
    dir: *mut c_char,
    branches: Option<Vec<GitBranchInfo>>,
}

unsafe extern "C" fn branch_list_free(data: *mut c_void) {
    let bl = Box::from_raw(data as *mut BranchList);
    glib::g_free(bl.dir.cast());
}

unsafe extern "C" fn list_branches_thread(_task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                          cancellable: *mut gio::GCancellable) {
    let bl = &mut *(data as *mut BranchList);
    let cancel: Option<gtk4::gio::Cancellable> = gtk4::glib::translate::from_glib_none(cancellable);
    bl.branches = git_remote_list_branches(crate::glib::cstr(bl.dir).unwrap_or_default(), cancel.as_ref());
}

unsafe extern "C" fn on_branches_listed(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult,
                                        _data: *mut c_void) {
    let bl = &mut *(gio::g_task_get_task_data(res.cast()) as *mut BranchList);
    let app = bl.app;
    // Still the folder shown, and no popover opened meanwhile
    if bl.branches.is_none() || !GIT_BRANCHES_POPOVER.with(|c| c.get()).is_null()
       || glib::g_strcmp0((*app).base_dir, bl.dir) != 0
    {
        return;
    }
    if let Some(branches) = bl.branches.take() {
        popup_branches(app, branches);
    }
}

unsafe fn show_git_branches_popover(app: *mut AppData) {
    if app.is_null() || (*app).base_dir.is_null() {
        return;
    }
    let Some(b) = bars_of(app) else { return };
    if b.branch.is_null() {
        return;
    }
    let shown = GIT_BRANCHES_POPOVER.with(|c| c.get());
    if !shown.is_null() {
        gtk::gtk_popover_popdown(shown.cast());
        return;
    }
    if vfs_is_remote(crate::glib::cstr((*app).base_dir).unwrap_or_default()) {
        let bl = Box::into_raw(Box::new(BranchList { app, dir: glib::g_strdup((*app).base_dir),
                                                     branches: None }));
        let task = gio::g_task_new(null_mut(), null_mut(), Some(on_branches_listed), null_mut());
        gio::g_task_set_task_data(task, bl.cast(), Some(branch_list_free));
        gio::g_task_run_in_thread(task, Some(list_branches_thread));
        gobject::g_object_unref(task.cast());
        return;
    }
    if let Some(branches) = git_list_branches(crate::glib::cstr((*app).base_dir).unwrap_or_default()) {
        popup_branches(app, branches);
    }
}

unsafe extern "C" fn on_status_branch_clicked(_gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: f64, _y: f64,
                                              data: *mut c_void) {
    let app = data as *mut AppData;
    if !app.is_null() {
        show_git_branches_popover(app);
    }
}

unsafe extern "C" fn on_status_sort_clicked(_gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: f64, _y: f64,
                                            data: *mut c_void) {
    cycle_sort_mode(data as *mut AppData);
}

unsafe fn status_item_new() -> *mut Widget {
    let label = gtk::gtk_label_new(c"".as_ptr());
    gtk::gtk_widget_add_css_class(label, c"status-item".as_ptr());
    gtk::gtk_label_set_ellipsize(label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_MIDDLE);
    gtk::gtk_label_set_single_line_mode(label.cast(), TRUE);
    gtk::gtk_widget_set_visible(label, FALSE);
    label
}

unsafe fn add_click(widget: *mut Widget, handler: PressedHandler, app: *mut AppData) {
    let click = gtk::gtk_gesture_click_new();
    connect(click.cast(), c"pressed", handler as *const (), app.cast());
    gtk::gtk_widget_add_controller(widget, click.cast());
}

/// Bar at the bottom of the explorer panel: Git branch of the current
/// directory (files view) and the app_notice() message with its Undo
///
/// # Safety
/// `app` is the application's data, alive as long as the bar.
pub unsafe extern "C" fn create_explorer_bar(app: *mut AppData) -> *mut Widget {
    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_add_css_class(bar, c"panel-statusbar".as_ptr());

    let status_branch = status_item_new();
    gtk::gtk_widget_add_css_class(status_branch, c"status-branch".as_ptr());
    gtk::gtk_widget_set_tooltip_text(status_branch,
                                     tr_static("Git Branch of the Current Directory — Click to View Branches"));
    gtk::gtk_widget_set_cursor_from_name(status_branch, c"pointer".as_ptr());
    add_click(status_branch, on_status_branch_clicked, app);
    gtk::gtk_box_append(bar.cast(), status_branch);

    let status_notice = status_item_new();
    gtk::gtk_widget_set_hexpand(status_notice, TRUE);
    gtk::gtk_widget_set_halign(status_notice, gtk::GTK_ALIGN_START);
    gtk::gtk_box_append(bar.cast(), status_notice);

    let status_undo = undo_button_new(app);
    gtk::gtk_widget_add_css_class(status_undo, c"status-item".as_ptr());
    gtk::gtk_box_append(bar.cast(), status_undo);

    // Sort order of the files view; the other views are ordered by hand
    let status_sort = status_item_new();
    gtk::gtk_widget_add_css_class(status_sort, c"status-dim".as_ptr());
    gtk::gtk_widget_set_cursor_from_name(status_sort, c"pointer".as_ptr());
    add_click(status_sort, on_status_sort_clicked, app);
    gtk::gtk_box_append(bar.cast(), status_sort);

    let b = bars_get(app);
    b.branch = status_branch;
    b.notice_label = status_notice;
    b.undo_btn = status_undo;
    b.sort = status_sort;
    bar
}

/// Where the app_notice() message goes in the top bar while the explorer
/// panel is hidden
///
/// # Safety
/// `app` is the application's data, alive as long as the box.
pub unsafe extern "C" fn create_topbar_notice(app: *mut AppData) -> *mut Widget {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 2);
    gtk::gtk_widget_set_valign(bx, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_visible(bx, FALSE);

    let label = gtk::gtk_label_new(c"".as_ptr());
    gtk::gtk_label_set_ellipsize(label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_single_line_mode(label.cast(), TRUE);
    gtk::gtk_widget_add_css_class(label, c"topbar-notice".as_ptr());
    gtk::gtk_box_append(bx.cast(), label);

    let undo = undo_button_new(app);
    gtk::gtk_widget_add_css_class(undo, c"status-pill".as_ptr());
    gtk::gtk_box_append(bx.cast(), undo);

    let b = bars_get(app);
    b.topbar_notice = bx;
    b.topbar_notice_label = label;
    b.topbar_undo_btn = undo;
    bx
}

/// Preview bar: name of the previewed entry on the left; size,
/// modification date, type and encoding on the right
///
/// # Safety
/// `app` is the application's data.
pub unsafe extern "C" fn create_preview_bar(app: *mut AppData) -> *mut Widget {
    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_add_css_class(bar, c"panel-statusbar".as_ptr());

    let status_selection = status_item_new();
    gtk::gtk_widget_add_css_class(status_selection, c"status-dim".as_ptr());
    gtk::gtk_box_append(bar.cast(), status_selection);

    let status_location = status_item_new();
    gtk::gtk_widget_set_tooltip_text(status_location, tr_static("Path of the value at the cursor (y copies it)"));
    gtk::gtk_box_append(bar.cast(), status_location);

    let spacer = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_set_hexpand(spacer, TRUE);
    gtk::gtk_box_append(bar.cast(), spacer);

    let status_size = status_item_new();
    gtk::gtk_box_append(bar.cast(), status_size);
    let status_mtime = status_item_new();
    gtk::gtk_box_append(bar.cast(), status_mtime);
    let status_type = status_item_new();
    gtk::gtk_box_append(bar.cast(), status_type);
    let status_encoding = status_item_new();
    gtk::gtk_box_append(bar.cast(), status_encoding);

    let b = bars_get(app);
    b.preview_bar = bar;
    b.selection = status_selection;
    b.size = status_size;
    b.mtime = status_mtime;
    b.type_ = status_type;
    b.encoding = status_encoding;
    b.location = status_location;
    bar
}

/// Preview bar: the path of the value at the preview cursor
/// (APP_EVENT_PREVIEW_LOCATION)
///
/// # Safety
/// `app` is the application's data.
pub unsafe extern "C" fn status_bar_show_location(app: *mut AppData) {
    let Some(b) = bars_of(app) else { return };
    if b.location.is_null() {
        return;
    }
    let path = preview_location_current(app);
    gtk::gtk_label_set_text(b.location.cast(), if path.is_null() { c"".as_ptr() } else { path });
    gtk::gtk_widget_set_visible(b.location, (!path.is_null()) as Gboolean);
}

fn eq(a: &[u8], b: &str) -> bool {
    a == b.as_bytes()
}

/// Human-readable type / language of an explorer entry, like VS Code's
/// language mode
unsafe fn status_type_label(name: *const c_char, type_: *const c_char, kind: c_int, content_type: *const c_char)
                            -> *mut c_char {
    let t: &[u8] = if type_.is_null() { b"\xff" } else { CStr::from_ptr(type_).to_bytes() };
    let fixed: Option<*const c_char> = if eq(t, "dir") {
        Some(tr_static("Folder"))
    } else if eq(t, "bookmark") {
        Some(tr_static("Bookmark"))
    } else if eq(t, "bm_folder") {
        Some(tr_static("Bookmark Folder"))
    } else if eq(t, "notebook") {
        Some(tr_static("Notebook"))
    } else if eq(t, "remote") {
        Some(tr_static("Remote Machine"))
    } else if eq(t, "local_machine") {
        Some(tr_static("Local Machine"))
    } else if eq(t, "machine_disks") || eq(t, "remote_disks") {
        Some(tr_static("Disks"))
    } else if eq(t, "containers") {
        Some(tr_static("Containers"))
    } else if eq(t, "container") {
        Some(tr_static("Container"))
    } else if eq(t, "machine_wsl") {
        Some(c"WSL".as_ptr())
    } else if eq(t, "wsl_distro") {
        Some(tr_static("WSL Distribution"))
    } else if eq(t, "disk") || eq(t, "remote_disk") {
        Some(tr_static("Disk"))
    } else if eq(t, "remote_folder") {
        Some(tr_static("Remote Folder"))
    } else if eq(t, "trash") {
        Some(tr_static("Trash"))
    } else if eq(t, "trash_note") {
        Some(tr_static("Trashed Note"))
    } else if eq(t, "note") || eq(t, "buffer") {
        Some(tr_static("Note"))
    } else {
        None
    };
    if let Some(label) = fixed {
        return glib::g_strdup(label);
    }
    if let Some(label) = file_kind_label(kind) {
        return glib::g_strdup(g_dpgettext2(null(), c"file kind".as_ptr(), label.as_ptr()));
    }
    // The content type of the previewed text also finds scripts without extension (#!)
    #[cfg(have_gsv)]
    {
        let lm = gtk_source_language_manager_get_default();
        let lang = gtk_source_language_manager_guess_language(lm, name, content_type);
        if !lang.is_null() {
            return glib::g_strdup(gtk_source_language_get_name(lang));
        }
    }
    #[cfg(not(have_gsv))]
    let _ = content_type;
    let ext = file_extension(crate::glib::cstr(name).unwrap_or_default());
    if !ext.is_empty() {
        return crate::glib::strdup(&ext.to_ascii_uppercase());
    }
    glib::g_strdup(tr_static("Plain Text"))
}

fn sort_label(mode: c_int) -> *const c_char {
    match mode {
        1 => tr_static("⇅ Date"),
        2 => tr_static("⇅ Size"),
        3 => tr_static("⇅ Ext"),
        _ => tr_static("⇅ Name"),
    }
}

fn sort_tip(mode: c_int) -> *const c_char {
    match mode {
        1 => tr_static("Sorted by Date (Newest First)"),
        2 => tr_static("Sorted by Size (Largest First)"),
        3 => tr_static("Sorted by Extension"),
        _ => tr_static("Sorted by Name"),
    }
}

/// g_string_append_printf() of a format with one argument
unsafe fn append_printf_u(s: &mut Vec<u8>, format: &CStr, n: c_uint) {
    let text = glib::g_strdup_printf(format.as_ptr(), n);
    s.extend_from_slice(CStr::from_ptr(text).to_bytes());
    glib::g_free(text.cast());
}

unsafe fn append_printf_s(s: &mut Vec<u8>, format: &CStr, a: *const c_char) {
    let text = glib::g_strdup_printf(format.as_ptr(), a);
    s.extend_from_slice(CStr::from_ptr(text).to_bytes());
    glib::g_free(text.cast());
}

unsafe fn set_text_bytes(label: *mut Widget, text: &[u8]) {
    let c = crate::glib::cstring(text);
    gtk::gtk_label_set_text(label.cast(), c.as_ptr());
}

unsafe fn set_tip_bytes(widget: *mut Widget, text: &[u8]) {
    let c = crate::glib::cstring(text);
    gtk::gtk_widget_set_tooltip_text(widget, c.as_ptr());
}

/// The branch of the explorer bar (files view only, like the Git tab)
unsafe fn update_branch(app: *mut AppData, b: &mut StatusBars, files_view: bool) {
    let remote = files_view && !(*app).base_dir.is_null() && vfs_is_remote(crate::glib::cstr((*app).base_dir).unwrap_or_default());
    let git = (*app).git_state as *const GitState;
    // A remote machine's branch comes with its scan (git ran there)
    let branch: *mut c_char = if !files_view {
        null_mut()
    } else if remote {
        glib::g_strdup(git_state_branch(git))
    } else {
        git_read_branch(crate::glib::cstr((*app).base_dir).unwrap_or_default()).map_or(null_mut(), |b| crate::glib::strdup(&b))
    };
    if !branch.is_null() {
        let root = if remote { null_mut() } else { find_git_root(crate::glib::cstr((*app).base_dir).unwrap_or_default()).map_or(std::ptr::null_mut(), |r| crate::glib::strdup(&r)) };
        let in_scanned_repo = remote || (!root.is_null() && glib::g_strcmp0(root, git_state_root(git)) == 0);
        glib::g_free(root.cast());

        let changes = in_scanned_repo && git_state_has_changes(git) != FALSE;
        let upstream = in_scanned_repo && git_state_has_upstream(git) != FALSE;
        let (ahead, behind) = (git_state_ahead(git), git_state_behind(git));
        let mut text = Vec::new();
        append_printf_s(&mut text, c"⎇ %s", branch);
        if changes {
            text.extend_from_slice(b" *");
        }
        if upstream {
            if ahead > 0 {
                append_printf_u(&mut text, c" ↑%u", ahead);
            }
            if behind > 0 {
                append_printf_u(&mut text, c" ↓%u", behind);
            }
        }
        set_text_bytes(b.branch, &text);

        let mut tip = Vec::new();
        append_printf_s(&mut tip, &tr("Git Branch: %s"), branch);
        if changes {
            tip.extend_from_slice(tr(" (uncommitted modifications)").as_bytes());
        }
        if upstream {
            if ahead > 0 && behind > 0 {
                let ahead_s =
                    glib::g_strdup_printf(ntr("%u commit ahead", "%u commits ahead", ahead as u64).as_ptr(), ahead);
                let behind_s = glib::g_strdup_printf(ntr("%u commit behind upstream", "%u commits behind upstream",
                                                         behind as u64).as_ptr(), behind);
                // TRANSLATORS: "2 commits ahead, 1 commit behind upstream"
                tip.push(b'\n');
                let both = glib::g_strdup_printf(tr("%s, %s").as_ptr(), ahead_s, behind_s);
                tip.extend_from_slice(CStr::from_ptr(both).to_bytes());
                glib::g_free(both.cast());
                glib::g_free(ahead_s.cast());
                glib::g_free(behind_s.cast());
            } else if ahead > 0 {
                tip.push(b'\n');
                append_printf_u(&mut tip, &ntr("%u commit ahead of upstream", "%u commits ahead of upstream",
                                               ahead as u64), ahead);
            } else if behind > 0 {
                tip.push(b'\n');
                append_printf_u(&mut tip, &ntr("%u commit behind upstream", "%u commits behind upstream",
                                               behind as u64), behind);
            } else {
                tip.push(b'\n');
                tip.extend_from_slice(tr("Up to date with upstream").as_bytes());
            }
        }
        tip.push(b'\n');
        tip.extend_from_slice(tr("Click to view branches").as_bytes());
        set_tip_bytes(b.branch, &tip);
    }
    gtk::gtk_widget_set_visible(b.branch, (!branch.is_null()) as Gboolean);
    glib::g_free(branch.cast());
}

unsafe fn streq(a: *const c_char, b: &str) -> bool {
    !a.is_null() && CStr::from_ptr(a).to_bytes() == b.as_bytes()
}

/// Refresh the explorer and preview bars (APP_EVENT_STATUS_CHANGED)
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn update_status_bar(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let Some(b) = bars_of(app) else { return };
    if b.selection.is_null() {
        return;
    }

    // The branch only makes sense for the files view (like the Git tab)
    let files_view = (*app).sidebar_view == SIDEBAR_VIEW_FILES;
    update_branch(app, b, files_view);

    if !b.sort.is_null() {
        let mode = (*app).sort_mode.clamp(0, SORT_COUNT - 1);
        gtk::gtk_label_set_text(b.sort.cast(), sort_label(mode));
        let tip = glib::g_strdup_printf(tr("%s — Click to Change (o)").as_ptr(), sort_tip(mode));
        gtk::gtk_widget_set_tooltip_text(b.sort, tip);
        glib::g_free(tip.cast());
        gtk::gtk_widget_set_visible(b.sort, files_view as Gboolean);
    }

    let mut name: *mut c_char = null_mut();
    let mut type_: *mut c_char = null_mut();
    let mut full: *mut c_char = null_mut();
    let row = if (*app).tree.is_null() { null_mut() } else { explorer_tree_get_selected((*app).tree) as *mut ExplorerRow };
    if !row.is_null() {
        name = glib::g_strdup((*row).name);
        type_ = glib::g_strdup((*row).type_);
        full = glib::g_strdup((*row).path);
    }
    // A file shown by the save of its editor tab, not selected in the
    // explorer: the bar is the file's
    let shown = preview_state_path(app);
    if !shown.is_null() && glib::g_strcmp0(shown, full) != 0 {
        let mut l = (*app).editors;
        while !l.is_null() {
            let t = (*l).data as *mut EditorTab;
            l = (*l).next;
            if t.is_null() || glib::g_strcmp0((*t).path, shown) != 0 {
                continue;
            }
            glib::g_free(name.cast());
            glib::g_free(type_.cast());
            glib::g_free(full.cast());
            let pname = preview_state_name(app);
            name = glib::g_strdup(if pname.is_null() { (*t).name } else { pname });
            type_ = glib::g_strdup(c"file".as_ptr());
            full = glib::g_strdup(shown);
            break;
        }
    }

    let has_sel = !name.is_null() && !type_.is_null() && glib::g_strcmp0(type_, c"-".as_ptr()) != 0;
    let mut has_size = false;
    let mut has_mtime = false;
    let mut has_encoding = false;
    if has_sel {
        gtk::gtk_label_set_text(b.selection.cast(), name);
        let tip = remote_path_display(app, full); // machine:path, not the mount
        gtk::gtk_widget_set_tooltip_text(b.selection, tip);
        glib::g_free(tip.cast());

        // The previewed file's kind comes from its content; others from their name
        let previewed = !full.is_null() && glib::g_strcmp0(full, preview_state_path(app)) == 0;
        let kind = if previewed { preview_state_kind(app) } else { file_kind_from_name(crate::glib::cstr(name).unwrap_or_default()) };
        let type_label =
            status_type_label(name, type_, kind, if previewed { preview_state_content_type(app) } else { null() });
        gtk::gtk_label_set_text(b.type_.cast(), type_label);
        glib::g_free(type_label.cast());
        // Encoding of a previewed text file, as detected
        has_encoding = previewed && !preview_state_encoding(app).is_null();
        if has_encoding {
            gtk::gtk_label_set_text(b.encoding.cast(), preview_state_encoding(app));
        }

        // Virtual entries have no date or size of their own; folders have a date only
        let is_dir = streq(type_, "dir");
        let on_disk = !streq(type_, "bookmark") && !streq(type_, "bm_folder") && !streq(type_, "notebook")
                      && !streq(type_, "trash") && !streq(type_, "remote_folder");
        let mut fsize: i64 = 0;
        let mut mtime: i64 = 0;
        let mut known = false;
        if on_disk && !full.is_null() && vfs_is_remote(crate::glib::cstr(full).unwrap_or_default()) {
            // as last listed: never a wait for the network
            let mut e = VfsEntry { name: null_mut(), is_dir: 0, is_link: 0, mtime: 0, size: 0 };
            known = vfs_peek(full, &mut e) != FALSE;
            fsize = e.size;
            mtime = e.mtime;
        } else if on_disk && !full.is_null() {
            let mut st: libc::stat = std::mem::zeroed();
            known = g_stat(full, &mut st) == 0;
            fsize = if known { st.st_size as i64 } else { 0 };
            mtime = if known { st.st_mtime as i64 } else { 0 };
        }
        if known {
            if !is_dir {
                let size_str = glib::g_format_size(fsize as u64);
                gtk::gtk_label_set_text(b.size.cast(), size_str);
                glib::g_free(size_str.cast());
                has_size = true;
            }
            let dt = glib::g_date_time_new_from_unix_local(mtime);
            if mtime > 0 && !dt.is_null() {
                let age = crate::glib::cstring(&dir_summary_format_age(mtime, glib::g_get_real_time() / 1_000_000));
                gtk::gtk_label_set_text(b.mtime.cast(), age.as_ptr());
                let date = glib::g_date_time_format(dt, c"%Y-%m-%d %H:%M:%S".as_ptr());
                let tip = glib::g_strdup_printf(tr("Modified %s").as_ptr(), date);
                gtk::gtk_widget_set_tooltip_text(b.mtime, tip);
                glib::g_free(tip.cast());
                glib::g_free(date.cast());
                has_mtime = true;
            }
            if !dt.is_null() {
                glib::g_date_time_unref(dt);
            }
        }
    }
    gtk::gtk_widget_set_visible(b.selection, has_sel as Gboolean);
    gtk::gtk_widget_set_visible(b.type_, has_sel as Gboolean);
    gtk::gtk_widget_set_visible(b.size, has_size as Gboolean);
    gtk::gtk_widget_set_visible(b.mtime, has_mtime as Gboolean);
    gtk::gtk_widget_set_visible(b.encoding, has_encoding as Gboolean);
    status_bar_show_location(app);
    // Only under the preview page: editor, Git and Help tabs have their own bars
    if !b.preview_bar.is_null() && !(*app).notebook.is_null() {
        gtk::gtk_widget_set_visible(b.preview_bar,
                                    (gtk::gtk_notebook_get_current_page((*app).notebook.cast()) == 0) as Gboolean);
    }

    update_notice(app);

    glib::g_free(name.cast());
    glib::g_free(type_.cast());
    glib::g_free(full.cast());
}
