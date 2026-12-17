//! The commit box below the list of the Changes view
//! (src/git/git_commit_box.h): the message, Amend, the Commit button and
//! what the last commit said. Ctrl+Enter commits what is staged (git_stage,
//! on a worker thread); Esc gives the focus back to the list. Freed with
//! its widget.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_types::AppData;
use crate::gettext::{ntr, tr, tr_static};
use crate::git::git_stage::{git_write_async, git_write_finish};
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const GIT_COMMIT_BOX_KEY: &CStr = c"lookin-git-commit-box";

// GitWriteOp
const GIT_WRITE_COMMIT: c_int = 3;
const GIT_WRITE_AMEND: c_int = 4;
const GIT_WRITE_HEAD_MESSAGE: c_int = 5;

/// After a commit: its short hash
pub type GitCommittedFunc = Option<unsafe extern "C" fn(short_id: *const c_char, data: *mut c_void)>;
/// Esc in the message: the focus back to the list
pub type GitCommitLeaveFunc = Option<unsafe extern "C" fn(data: *mut c_void)>;

pub struct GitCommitBox {
    _app: *mut AppData,
    /// the box (owns this struct)
    widget: *mut Widget,
    /// the message
    buffer: *mut gtk::GtkTextBuffer,
    view: *mut Widget,
    /// over the empty message
    placeholder: *mut Widget,
    /// GtkCheckButton
    amend: *mut Widget,
    /// Commit
    button: *mut Widget,
    /// the last commit, or what failed
    status: *mut Widget,
    root: *mut c_char,
    staged: c_uint,
    /// a commit is on its way
    running: bool,
    /// the commit or the read of the HEAD message
    cancel: *mut gio::GCancellable,
    committed: GitCommittedFunc,
    leave: GitCommitLeaveFunc,
    data: *mut c_void,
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
            c"#git-commit-box textview, #git-commit-box textview text { background-color: @bg_input; color: @fg; }#git-commit-box .git-commit-frame { border: 1px solid @border; border-radius: 4px; }#git-commit-box .git-commit-frame:focus-within { border-color: @focus_ring; }#git-commit-box label.git-commit-placeholder { color: @fg_faint; }#git-commit-box label.git-commit-error { color: @error; }#git-commit-box label.git-commit-done { color: @fg_subtle; }"
                .as_ptr(),
        );
    }
}

/// g_signal_connect() of a handler of any signature
unsafe fn connect<F>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) {
    debug_assert_eq!(std::mem::size_of::<F>(), std::mem::size_of::<unsafe extern "C" fn()>());
    let handler: unsafe extern "C" fn() = std::mem::transmute_copy(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn message_text(b: &GitCommitBox) -> *mut c_char {
    let mut start: gtk::GtkTextIter = std::mem::zeroed();
    let mut end: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_bounds(b.buffer, &mut start, &mut end);
    gtk::gtk_text_buffer_get_text(b.buffer, &start, &end, FALSE)
}

unsafe fn message_empty(b: &GitCommitBox) -> bool {
    let text = message_text(b);
    glib::g_strchomp(glib::g_strchug(text));
    let empty = *text == 0;
    glib::g_free(text.cast());
    empty
}

unsafe fn amending(b: &GitCommitBox) -> bool {
    gtk::gtk_check_button_get_active(b.amend.cast()) != FALSE
}

/// The button's label and sensitivity, the placeholder
unsafe fn update(b: &GitCommitBox) {
    let label: *mut c_char = if amending(b) {
        glib::g_strdup(tr_static("_Amend Last Commit"))
    } else if b.staged > 0 {
        let format = ntr("_Commit %u File", "_Commit %u Files", b.staged as u64);
        glib::g_strdup_printf(format.as_ptr(), b.staged)
    } else {
        glib::g_strdup(tr_static("_Commit"))
    };
    gtk::gtk_button_set_label(b.button.cast(), label);
    glib::g_free(label.cast());
    let can = !b.root.is_null() && !b.running && !message_empty(b) && (b.staged > 0 || amending(b));
    gtk::gtk_widget_set_sensitive(b.button, can as Gboolean);
    gtk::gtk_widget_set_sensitive(b.widget, (!b.root.is_null()) as Gboolean);
    gtk::gtk_widget_set_visible(b.placeholder, (gtk::gtk_text_buffer_get_char_count(b.buffer) == 0) as Gboolean);
}

unsafe fn show_status(b: &GitCommitBox, text: *const c_char, error: bool) {
    gtk::gtk_label_set_text(b.status.cast(), if text.is_null() { c"".as_ptr() } else { text });
    gtk::gtk_widget_remove_css_class(b.status,
                                     if error { c"git-commit-done" } else { c"git-commit-error" }.as_ptr());
    gtk::gtk_widget_add_css_class(b.status, if error { c"git-commit-error" } else { c"git-commit-done" }.as_ptr());
    gtk::gtk_widget_set_visible(b.status, (!text.is_null() && *text != 0) as Gboolean);
}

/// Show text under the message (a write that failed): error colour
///
/// # Safety
/// `b` is NULL or a box; `text` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_commit_box_show_error(b: *mut GitCommitBox, text: *const c_char) {
    if !b.is_null() {
        show_status(&*b, text, true);
    }
}

unsafe fn cancel_running(b: &mut GitCommitBox) {
    if !b.cancel.is_null() {
        gio::g_cancellable_cancel(b.cancel);
        gobject::g_object_unref(b.cancel.cast());
        b.cancel = null_mut();
    }
    b.running = false;
}

unsafe fn clear_cancel(b: &mut GitCommitBox) {
    if !b.cancel.is_null() {
        gobject::g_object_unref(b.cancel.cast());
        b.cancel = null_mut();
    }
}

unsafe fn cancelled(error: *mut glib::GError) -> bool {
    glib::g_error_matches(error, gio::g_io_error_quark(), gio::G_IO_ERROR_CANCELLED) != FALSE
}

unsafe extern "C" fn on_committed(_source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let mut error: *mut glib::GError = null_mut();
    let id = git_write_finish(res, (&mut error as *mut *mut glib::GError).cast());
    if cancelled(error) {
        // the box may be gone
        glib::g_error_free(error);
        return;
    }
    let b = &mut *(data as *mut GitCommitBox);
    clear_cancel(b);
    b.running = false;
    if id.is_null() {
        show_status(b, (*error).message, true);
        glib::g_error_free(error);
        update(b);
        return;
    }
    let format = tr("Committed %s");
    let text = glib::g_strdup_printf(format.as_ptr(), id);
    show_status(b, text, false);
    glib::g_free(text.cast());
    gtk::gtk_text_buffer_set_text(b.buffer, c"".as_ptr(), 0);
    gtk::gtk_check_button_set_active(b.amend.cast(), FALSE);
    update(b);
    if let Some(committed) = b.committed {
        committed(id, b.data);
    }
    glib::g_free(id.cast());
}

unsafe fn commit(b: &mut GitCommitBox) {
    if gtk::gtk_widget_get_sensitive(b.button) == FALSE {
        if !b.root.is_null() && !b.running && b.staged == 0 && !amending(b) {
            show_status(b, tr_static("Nothing is staged to commit: stage files with s"), true);
        }
        return;
    }
    let message = message_text(b);
    cancel_running(b);
    b.running = true;
    b.cancel = gio::g_cancellable_new();
    show_status(b, tr_static("Committing…"), false);
    git_write_async(b.root, if amending(b) { GIT_WRITE_AMEND } else { GIT_WRITE_COMMIT }, null(), message,
                    b.cancel.cast(), Some(on_committed), (b as *mut GitCommitBox).cast());
    glib::g_free(message.cast());
    update(b);
}

unsafe extern "C" fn on_commit_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    commit(&mut *(data as *mut GitCommitBox));
}

/// Amend checked on an empty message: the message of the commit amended
unsafe extern "C" fn on_head_message(_source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let mut error: *mut glib::GError = null_mut();
    let msg = git_write_finish(res, (&mut error as *mut *mut glib::GError).cast());
    if cancelled(error) {
        glib::g_error_free(error);
        return;
    }
    let b = &mut *(data as *mut GitCommitBox);
    clear_cancel(b);
    if !msg.is_null() && amending(b) && gtk::gtk_text_buffer_get_char_count(b.buffer) == 0 {
        let valid = glib::g_utf8_make_valid(msg, -1);
        gtk::gtk_text_buffer_set_text(b.buffer, valid, -1);
        glib::g_free(valid.cast());
    }
    if !error.is_null() {
        glib::g_error_free(error);
    }
    glib::g_free(msg.cast());
    update(b);
}

unsafe extern "C" fn on_amend_toggled(check: *mut gtk::GtkCheckButton, data: *mut c_void) {
    let b = &mut *(data as *mut GitCommitBox);
    if gtk::gtk_check_button_get_active(check) != FALSE && !b.root.is_null() && !b.running
       && gtk::gtk_text_buffer_get_char_count(b.buffer) == 0
    {
        cancel_running(b);
        b.cancel = gio::g_cancellable_new();
        git_write_async(b.root, GIT_WRITE_HEAD_MESSAGE, null(), null(), b.cancel.cast(), Some(on_head_message),
                        data);
    }
    update(b);
}

unsafe extern "C" fn on_buffer_changed(_buffer: *mut gtk::GtkTextBuffer, data: *mut c_void) {
    update(&*(data as *const GitCommitBox));
}

/// Ctrl+Enter commits, Esc leaves; every other key is the text view's
/// (Ctrl+Q goes on to the window)
unsafe extern "C" fn on_key(_ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                            state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let b = &mut *(data as *mut GitCommitBox);
    let mods = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK);
    if mods == gdk::GDK_CONTROL_MASK && (keyval == gdk::GDK_KEY_Return as c_uint || keyval == gdk::GDK_KEY_KP_Enter as c_uint) {
        commit(b);
        return TRUE;
    }
    if mods == 0 && keyval == gdk::GDK_KEY_Escape as c_uint {
        if let Some(leave) = b.leave {
            leave(b.data);
        }
        return TRUE;
    }
    FALSE
}

/// The work tree committed to (NULL: none, the box is insensitive); a new
/// one empties the message
///
/// # Safety
/// `b` is NULL or a box; `root` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_commit_box_set_root(b: *mut GitCommitBox, root: *const c_char) {
    if b.is_null() {
        return;
    }
    let b = &mut *b;
    if glib::g_strcmp0(b.root, root) != 0 {
        cancel_running(b);
        glib::g_free(b.root.cast());
        b.root = glib::g_strdup(root);
        gtk::gtk_text_buffer_set_text(b.buffer, c"".as_ptr(), 0);
        gtk::gtk_check_button_set_active(b.amend.cast(), FALSE);
        show_status(b, null(), false);
    }
    update(b);
}

/// How many files are staged: the button says it, and is insensitive at 0
/// (unless amending)
///
/// # Safety
/// `b` is NULL or a box.
#[no_mangle]
pub unsafe extern "C" fn git_commit_box_set_staged(b: *mut GitCommitBox, n: c_uint) {
    if b.is_null() {
        return;
    }
    (*b).staged = n;
    update(&*b);
}

/// Focus the message
///
/// # Safety
/// `b` is NULL or a box.
#[no_mangle]
pub unsafe extern "C" fn git_commit_box_focus(b: *mut GitCommitBox) {
    if !b.is_null() {
        gtk::gtk_widget_grab_focus((*b).view);
    }
}

/// # Safety
/// `b` is NULL or a box.
#[no_mangle]
pub unsafe extern "C" fn git_commit_box_widget(b: *mut GitCommitBox) -> *mut Widget {
    if b.is_null() {
        null_mut()
    } else {
        (*b).widget
    }
}

unsafe extern "C" fn git_commit_box_free(data: *mut c_void) {
    let mut b = Box::from_raw(data as *mut GitCommitBox);
    cancel_running(&mut b);
    glib::g_free(b.root.cast());
}

/// # Safety
/// `app` is the application's data; the callbacks take `data`.
#[no_mangle]
pub unsafe extern "C" fn git_commit_box_new(app: *mut AppData, committed: GitCommittedFunc, leave: GitCommitLeaveFunc,
                                            data: *mut c_void) -> *mut GitCommitBox {
    ensure_css();
    let b = Box::into_raw(Box::new(GitCommitBox { _app: app, widget: null_mut(), buffer: null_mut(),
                                                  view: null_mut(), placeholder: null_mut(), amend: null_mut(),
                                                  button: null_mut(), status: null_mut(), root: null_mut(),
                                                  staged: 0, running: false, cancel: null_mut(), committed, leave,
                                                  data }));
    let bp: *mut c_void = b.cast();
    let b = &mut *b;

    b.view = gtk::gtk_text_view_new();
    b.buffer = gtk::gtk_text_view_get_buffer(b.view.cast());
    let tv: *mut gtk::GtkTextView = b.view.cast();
    gtk::gtk_text_view_set_wrap_mode(tv, gtk::GTK_WRAP_WORD_CHAR);
    gtk::gtk_text_view_set_accepts_tab(tv, FALSE);
    gtk::gtk_text_view_set_left_margin(tv, 6);
    gtk::gtk_text_view_set_right_margin(tv, 6);
    gtk::gtk_text_view_set_top_margin(tv, 4);
    gtk::gtk_text_view_set_bottom_margin(tv, 4);
    gtk::gtk_widget_set_tooltip_text(b.view, tr_static("Commit Message (Ctrl+Enter: commit, Esc: back to the list)"));
    connect(b.buffer.cast(), c"changed", on_buffer_changed as unsafe extern "C" fn(_, _), bp);
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", on_key as unsafe extern "C" fn(_, _, _, _, _) -> _, bp);
    gtk::gtk_widget_add_controller(b.view, keys);

    let scroll = gtk::gtk_scrolled_window_new();
    let sw: *mut gtk::GtkScrolledWindow = scroll.cast();
    gtk::gtk_scrolled_window_set_policy(sw, gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_min_content_height(sw, 48);
    gtk::gtk_scrolled_window_set_max_content_height(sw, 140);
    gtk::gtk_scrolled_window_set_propagate_natural_height(sw, TRUE);
    gtk::gtk_scrolled_window_set_child(sw, b.view);

    b.placeholder = gtk::gtk_label_new(tr_static("Message (Ctrl+Enter to commit)"));
    gtk::gtk_widget_add_css_class(b.placeholder, c"git-commit-placeholder".as_ptr());
    gtk::gtk_widget_set_halign(b.placeholder, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_valign(b.placeholder, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_margin_start(b.placeholder, 8);
    gtk::gtk_widget_set_margin_top(b.placeholder, 4);
    gtk::gtk_widget_set_can_target(b.placeholder, FALSE);
    let overlay = gtk::gtk_overlay_new();
    gtk::gtk_overlay_set_child(overlay.cast(), scroll);
    gtk::gtk_overlay_add_overlay(overlay.cast(), b.placeholder);
    gtk::gtk_widget_add_css_class(overlay, c"git-commit-frame".as_ptr());

    b.amend = gtk::gtk_check_button_new_with_mnemonic(tr_static("A_mend"));
    gtk::gtk_widget_set_tooltip_text(b.amend, tr_static("Replace the last commit (its message is offered)"));
    connect(b.amend.cast(), c"toggled", on_amend_toggled as unsafe extern "C" fn(_, _), bp);
    b.button = gtk::gtk_button_new_with_mnemonic(tr_static("_Commit"));
    gtk::gtk_widget_set_tooltip_text(b.button, tr_static("Commit Staged Changes (Ctrl+Enter)"));
    connect(b.button.cast(), c"clicked", on_commit_clicked as unsafe extern "C" fn(_, _), bp);
    b.status = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(b.status.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(b.status.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_selectable(b.status.cast(), TRUE);
    gtk::gtk_widget_set_hexpand(b.status, TRUE);
    gtk::gtk_widget_set_visible(b.status, FALSE);

    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    gtk::gtk_box_append(row.cast(), b.status);
    let spacer = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_set_hexpand(spacer, TRUE);
    gtk::gtk_box_append(row.cast(), spacer);
    gtk::gtk_box_append(row.cast(), b.amend);
    gtk::gtk_box_append(row.cast(), b.button);

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 4);
    gtk::gtk_widget_set_name(bx, c"git-commit-box".as_ptr());
    gtk::gtk_widget_set_margin_start(bx, 8);
    gtk::gtk_widget_set_margin_end(bx, 8);
    gtk::gtk_widget_set_margin_top(bx, 6);
    gtk::gtk_widget_set_margin_bottom(bx, 4);
    gtk::gtk_box_append(bx.cast(), overlay);
    gtk::gtk_box_append(bx.cast(), row);
    b.widget = bx;
    gobject::g_object_set_data_full(bx.cast(), GIT_COMMIT_BOX_KEY.as_ptr(), bp, Some(git_commit_box_free));
    update(b);
    b
}
