//! Formatting and code actions of a language server
//! (code/code_actions.rs, docs/code-nav.md): the file or the selection
//! formatted (one undo step), the code actions at the cursor in a popover
//! (1-9 apply them; resolved when the server sends their edit later; the
//! edit then the command).
//!
//! Written on the C API of GTK, as the C was.

use crate::code::code_edits::{code_edits_apply, code_edits_apply_buffer};
use crate::code::code_intel::{code_intel_code_actions, code_intel_execute_command, code_intel_format,
                              code_intel_resolve_action, code_intel_supports, CODE_INTEL_CODE_ACTIONS, CODE_INTEL_FORMAT,
                              CODE_INTEL_FORMAT_RANGE};
use crate::code::code_nav::CodeNavMessageFunc;
use crate::code::lsp_actions::LspCodeAction;
use crate::code::lsp_protocol::LspTextEdit;
use crate::core::app_types::{AppData, EditorTab};
use crate::gettext::{ntr, tr_static};
use crate::theme::theme::theme_add_css;
use gtk4::glib::translate::from_glib_none;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const ACTIONS_MAX: c_uint = 9; // listed: 1-9 apply them

#[derive(Clone, Copy)]
struct Job {
    app: *mut AppData,
    tab: *mut EditorTab,
    message: CodeNavMessageFunc,
    range: bool,
}

unsafe fn tab_alive(app: *mut AppData, tab: *mut EditorTab) -> bool {
    !app.is_null() && !tab.is_null() && !gffi::g_list_find((*app).editors, tab.cast()).is_null()
}

unsafe fn say(j: &Job, text: *const c_char) {
    if let Some(message) = j.message {
        if tab_alive(j.app, j.tab) {
            message(j.tab, text);
        }
    }
}

fn job_new(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) -> *mut Job {
    Box::into_raw(Box::new(Job { app, tab, message, range: false }))
}

/// The indentation of tab's text: tabs when a line of its start is
/// indented with one, else spaces (4); size gets the width
///
/// # Safety
/// `buffer` is NULL or a GtkTextBuffer; `size` NULL or writable.
pub unsafe extern "C" fn code_actions_indent_spaces(buffer: *mut gtk::GtkTextBuffer, size: *mut c_int) -> Gboolean {
    let mut spaces = true;
    let lines = if buffer.is_null() { 0 } else { gtk::gtk_text_buffer_get_line_count(buffer).min(400) };
    for l in 0..lines {
        let mut it: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_line(buffer, &mut it, l);
        if gtk::gtk_text_iter_get_char(&it) == u32::from(b'\t') {
            spaces = false;
            break;
        }
    }
    if !size.is_null() {
        *size = if spaces { 4 } else { 8 };
    }
    spaces as Gboolean
}

// --- Formatting ---

unsafe fn on_formatted(_app: *mut AppData, tab: *mut EditorTab, answered: Gboolean, edits: Option<&[LspTextEdit]>,
                       utf8: Gboolean, data: *mut c_void) {
    let j = Box::from_raw(data as *mut Job);
    let edits = edits.unwrap_or_default();
    if answered == FALSE {
        say(&j, tr_static("The language server could not format the file"));
    } else if edits.is_empty() {
        say(&j, if j.range { tr_static("The selection is formatted already") } else { tr_static("The file is formatted already") });
    } else {
        // The cursor stays on its line and column as far as they still exist
        let buf = (*tab).buffer;
        let mut cur: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut cur, gtk::gtk_text_buffer_get_insert(buf));
        let line = gtk::gtk_text_iter_get_line(&cur);
        let offset = gtk::gtk_text_iter_get_line_offset(&cur);
        let n = code_edits_apply_buffer(&from_glib_none(buf), edits, utf8 != 0);
        let lines = gtk::gtk_text_buffer_get_line_count(buf);
        gtk::gtk_text_buffer_get_iter_at_line(buf, &mut cur, line.min(lines - 1));
        let mut chars = gtk::gtk_text_iter_get_chars_in_line(&cur);
        if gtk::gtk_text_iter_ends_line(&cur) == FALSE {
            chars -= 1; // not past the newline
        }
        gtk::gtk_text_iter_set_line_offset(&mut cur, offset.clamp(0, chars.max(0)));
        gtk::gtk_text_buffer_place_cursor(buf, &cur);
        if !(*tab).view.is_null() {
            gtk::gtk_text_view_scroll_mark_onscreen((*tab).view.cast(), gtk::gtk_text_buffer_get_insert(buf));
        }
        let format = ntr("Formatted: %u change", "Formatted: %u changes", n as u64);
        let text = gffi::g_strdup_printf(format.as_ptr(), n);
        say(&j, text);
        gffi::g_free(text.cast());
    }
}

/// Format the selection of tab when there is one (and the server formats
/// ranges), else the whole file (whole: always)
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and one of its tabs.
pub unsafe extern "C" fn code_actions_format(app: *mut AppData, tab: *mut EditorTab, whole: Gboolean,
                                             message: CodeNavMessageFunc) {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() {
        return;
    }
    let mut s: gtk::GtkTextIter = std::mem::zeroed();
    let mut e: gtk::GtkTextIter = std::mem::zeroed();
    let selection = whole == FALSE && gtk::gtk_text_buffer_get_selection_bounds((*tab).buffer, &mut s, &mut e) != FALSE;
    let range = selection && code_intel_supports(app, tab, CODE_INTEL_FORMAT_RANGE) != FALSE;
    if !range && code_intel_supports(app, tab, CODE_INTEL_FORMAT) == FALSE {
        if let Some(message) = message {
            message(tab,
                    if selection && code_intel_supports(app, tab, CODE_INTEL_FORMAT) != FALSE {
                        tr_static("The language server formats whole files only")
                    } else {
                        tr_static("Formatting requires a running language server that formats this file")
                    });
        }
        return;
    }
    let mut size: c_int = 4;
    let spaces = code_actions_indent_spaces((*tab).buffer, &mut size);
    let j = job_new(app, tab, message);
    (*j).range = range;
    let sent = if range {
        code_intel_format(app, tab, gtk::gtk_text_iter_get_line(&s), gtk::gtk_text_iter_get_line_index(&s),
                          gtk::gtk_text_iter_get_line(&e), gtk::gtk_text_iter_get_line_index(&e), size, spaces,
                          Some(on_formatted), j.cast())
    } else {
        code_intel_format(app, tab, -1, 0, 0, 0, size, spaces, Some(on_formatted), j.cast())
    };
    if sent == FALSE {
        drop(Box::from_raw(j));
        if let Some(message) = message {
            message(tab, tr_static("Formatting requires a running language server that formats this file"));
        }
    }
}

// --- Code actions ---

/// The popover of the actions of a tab
struct Menu {
    job: Job,
    utf8: Gboolean,
    actions: Vec<LspCodeAction>, // listed
    popover: *mut Widget,
}

unsafe extern "C" fn menu_free(data: *mut c_void) {
    drop(Box::from_raw(data as *mut Menu));
}

unsafe fn on_applied(failed: c_uint, j: &Job) {
    if failed > 0 {
        let format = ntr("%u file could not be changed", "%u files could not be changed", failed as u64);
        let text = gffi::g_strdup_printf(format.as_ptr(), failed);
        say(&j, text);
        gffi::g_free(text.cast());
    }
}

/// The edit, then the command of action
unsafe fn apply_action(from: &Job, action: &LspCodeAction, utf8: Gboolean) {
    if !tab_alive(from.app, from.tab) {
        return;
    }
    let text = gffi::g_strdup_printf(tr_static("Applied: %s"), action.title.as_ptr());
    say(from, text);
    gffi::g_free(text.cast());
    if let Some(edit) = &action.edit {
        let j = Job { app: from.app, tab: from.tab, message: from.message, range: false };
        // SAFETY: say() checks that the tab is still open
        let done = Box::new(move |_app, _edits, _files, failed| unsafe { on_applied(failed, &j) });
        code_edits_apply(from.app, edit, utf8 != 0, Some(done));
    }
    if let Some(command) = &action.command {
        let arguments = action.arguments.as_ref().map_or(null(), |a| a.as_ptr());
        if code_intel_execute_command(from.app, from.tab, command.as_ptr(), arguments) == FALSE {
            say(from, tr_static("The language server does not run the commands of its actions"));
        }
    }
}

unsafe fn on_resolved(_app: *mut AppData, _tab: *mut EditorTab, action: Option<&LspCodeAction>, utf8: Gboolean,
                      data: *mut c_void) {
    let j = Box::from_raw(data as *mut Job);
    match action {
        Some(action) if action.edit.is_some() || action.command.is_some() => apply_action(&j, action, utf8),
        _ => say(&j, tr_static("The language server gave no change for this action")),
    }
}

unsafe fn choose(m: *mut Menu, index: c_uint) {
    let m = &mut *m;
    let Some(a) = m.actions.get(index as usize) else { return };
    let j = m.job;
    if let Some(disabled) = &a.disabled {
        let text = if !disabled.is_empty() {
            gffi::g_strdup_printf(tr_static("Not available: %s"), disabled.as_ptr())
        } else {
            gffi::g_strdup(tr_static("This action is not available here"))
        };
        say(&j, text);
        gffi::g_free(text.cast());
    } else if a.edit.is_none() && a.command.is_none() {
        let r = job_new(j.app, j.tab, j.message);
        if code_intel_resolve_action(j.app, j.tab, Some(a), Some(on_resolved), r.cast()) == FALSE {
            drop(Box::from_raw(r));
            say(&j, tr_static("The language server gave no change for this action"));
        }
    } else {
        apply_action(&j, a, m.utf8);
    }
    gtk::gtk_popover_popdown(m.popover.cast());
}

unsafe extern "C" fn on_item_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    choose(data.cast(), gobject::g_object_get_data(button.cast(), c"index".as_ptr()) as usize as c_uint);
}

/// 1-9 apply the action of that number
unsafe extern "C" fn on_menu_key(_ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                 state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    if (state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK)) != 0 {
        return FALSE;
    }
    let (k1, k9) = (gdk::GDK_KEY_1 as c_uint, gdk::GDK_KEY_9 as c_uint);
    let (p1, p9) = (gdk::GDK_KEY_KP_1 as c_uint, gdk::GDK_KEY_KP_9 as c_uint);
    let n = if (k1..=k9).contains(&keyval) {
        keyval - k1
    } else if (p1..=p9).contains(&keyval) {
        keyval - p1
    } else {
        return FALSE;
    };
    choose(data.cast(), n);
    TRUE
}

unsafe extern "C" fn unparent_idle(data: *mut c_void) -> Gboolean {
    gtk::gtk_widget_unparent(data.cast());
    gobject::g_object_unref(data.cast());
    gffi::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_menu_closed(popover: *mut gtk::GtkPopover, data: *mut c_void) {
    let m = &*(data as *const Menu);
    if tab_alive(m.job.app, m.job.tab) && !(*m.job.tab).view.is_null() {
        gtk::gtk_widget_grab_focus((*m.job.tab).view);
    }
    gffi::g_idle_add(Some(unparent_idle), gobject::g_object_ref(popover.cast()).cast());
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
        theme_add_css(c"popover.code-actions label.code-action-key { color: @fg_subtle; font-family: @font_code; }popover.code-actions label.code-action-kind { color: @fg_subtle; }popover.code-actions button.code-action-preferred label.code-action-title { font-weight: bold; }".as_ptr());
    }
}

/// The rectangle of the cursor of tab in its container
unsafe fn cursor_rect(tab: *mut EditorTab, out: &mut gdk::GdkRectangle) -> bool {
    let view = (*tab).view as *mut gtk::GtkTextView;
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut it, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    let mut r: gdk::GdkRectangle = std::mem::zeroed();
    gtk::gtk_text_view_get_iter_location(view, &it, &mut r);
    let (mut wx, mut wy) = (0, 0);
    gtk::gtk_text_view_buffer_to_window_coords(view, gtk::GTK_TEXT_WINDOW_WIDGET, r.x, r.y, &mut wx, &mut wy);
    let in_view = gtk4::graphene::ffi::graphene_point_t { x: wx as f32, y: wy as f32 };
    let mut in_parent = gtk4::graphene::ffi::graphene_point_t { x: 0.0, y: 0.0 };
    if gtk::gtk_widget_compute_point((*tab).view, (*tab).container, &in_view, &mut in_parent) == FALSE {
        return false;
    }
    *out = gdk::GdkRectangle { x: in_parent.x as c_int, y: in_parent.y as c_int, width: r.width.max(1),
                               height: r.height.max(1) };
    true
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type ButtonHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type KeyHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType, *mut c_void)
                                       -> Gboolean;
type ClosedHandler = unsafe extern "C" fn(*mut gtk::GtkPopover, *mut c_void);

unsafe fn show_menu(mp: *mut Menu) {
    let m = &mut *mp;
    let tab = m.job.tab;
    ensure_css();
    let popover = gtk::gtk_popover_new();
    m.popover = popover;
    gtk::gtk_widget_add_css_class(popover, c"code-actions".as_ptr());
    gtk::gtk_popover_set_has_arrow(popover.cast(), FALSE);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    gtk::gtk_widget_set_halign(popover, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_parent(popover, (*tab).container); // not the text view: it takes its own children only
    gobject::g_object_set_data_full(popover.cast(), c"code-actions-menu".as_ptr(), mp.cast(), Some(menu_free));
    let mut at: gdk::GdkRectangle = std::mem::zeroed();
    if cursor_rect(tab, &mut at) {
        gtk::gtk_popover_set_pointing_to(popover.cast(), &at);
    }

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    let mut i: c_uint = 0;
    while (i as usize) < m.actions.len() && i < ACTIONS_MAX {
        let a = &m.actions[i as usize];
        let btn = gtk::gtk_button_new();
        gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
        if a.preferred {
            gtk::gtk_widget_add_css_class(btn, c"code-action-preferred".as_ptr());
        }
        let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
        let num = gffi::g_strdup_printf(c"%u".as_ptr(), i + 1);
        let key = gtk::gtk_label_new(num);
        gffi::g_free(num.cast());
        gtk::gtk_widget_add_css_class(key, c"code-action-key".as_ptr());
        gtk::gtk_box_append(row.cast(), key);
        let title = gtk::gtk_label_new(a.title.as_ptr());
        gtk::gtk_label_set_xalign(title.cast(), 0.0);
        gtk::gtk_label_set_ellipsize(title.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
        gtk::gtk_label_set_max_width_chars(title.cast(), 70);
        gtk::gtk_widget_set_hexpand(title, TRUE);
        gtk::gtk_widget_add_css_class(title, c"code-action-title".as_ptr());
        gtk::gtk_box_append(row.cast(), title);
        if let Some(kind) = a.kind.as_ref().filter(|k| !k.is_empty()) {
            let kind = gtk::gtk_label_new(kind.as_ptr());
            gtk::gtk_widget_add_css_class(kind, c"code-action-kind".as_ptr());
            gtk::gtk_box_append(row.cast(), kind);
        }
        gtk::gtk_button_set_child(btn.cast(), row);
        if let Some(disabled) = &a.disabled {
            gtk::gtk_widget_add_css_class(btn, c"dim-label".as_ptr());
            if !disabled.is_empty() {
                gtk::gtk_widget_set_tooltip_text(btn, disabled.as_ptr());
            }
        }
        gobject::g_object_set_data(btn.cast(), c"index".as_ptr(), i as usize as *mut c_void);
        connect(btn.cast(), c"clicked", on_item_clicked as ButtonHandler as *const (), mp.cast());
        gtk::gtk_box_append(bx.cast(), btn);
        i += 1;
    }
    gtk::gtk_popover_set_child(popover.cast(), bx);
    let keys = gtk::gtk_event_controller_key_new();
    connect(keys.cast(), c"key-pressed", on_menu_key as KeyHandler as *const (), mp.cast());
    gtk::gtk_widget_add_controller(popover, keys);
    connect(popover.cast(), c"closed", on_menu_closed as ClosedHandler as *const (), mp.cast());
    gtk::gtk_popover_popup(popover.cast());
    let first = gtk::gtk_widget_get_first_child(bx);
    if !first.is_null() {
        gtk::gtk_widget_grab_focus(first);
    }
}

unsafe fn on_actions(_app: *mut AppData, _tab: *mut EditorTab, actions: Option<&[LspCodeAction]>, utf8: Gboolean,
                     data: *mut c_void) {
    let m = data as *mut Menu;
    let Some(actions) = actions.filter(|a| !a.is_empty()) else {
        say(&(*m).job, tr_static("No code actions here"));
        menu_free(m.cast());
        return;
    };
    (*m).utf8 = utf8;
    (*m).actions = actions.to_vec();
    show_menu(m);
}

/// The code actions at the cursor (or the selection) of tab
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and one of its tabs.
pub unsafe extern "C" fn code_actions_show(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() || (*tab).view.is_null() || (*tab).container.is_null() {
        return;
    }
    if code_intel_supports(app, tab, CODE_INTEL_CODE_ACTIONS) == FALSE {
        if let Some(message) = message {
            message(tab, tr_static("Code actions require a running language server"));
        }
        return;
    }
    let buf = (*tab).buffer;
    let mut s: gtk::GtkTextIter = std::mem::zeroed();
    let mut e: gtk::GtkTextIter = std::mem::zeroed();
    if gtk::gtk_text_buffer_get_selection_bounds(buf, &mut s, &mut e) == FALSE {
        gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut s, gtk::gtk_text_buffer_get_insert(buf));
        e = s;
    }
    let m = Box::into_raw(Box::new(Menu { job: Job { app, tab, message, range: false },
                                          utf8: FALSE,
                                          actions: Vec::new(),
                                          popover: null_mut() }));
    if code_intel_code_actions(app, tab, gtk::gtk_text_iter_get_line(&s), gtk::gtk_text_iter_get_line_index(&s),
                               gtk::gtk_text_iter_get_line(&e), gtk::gtk_text_iter_get_line_index(&e), Some(on_actions),
                               m.cast())
       == FALSE
    {
        menu_free(m.cast());
        if let Some(message) = message {
            message(tab, tr_static("Code actions require a running language server"));
        }
    }
}
