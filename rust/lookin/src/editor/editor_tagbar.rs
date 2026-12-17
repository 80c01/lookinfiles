//! The tagbar of an editor tab (src/editor/editor_tagbar.h,
//! docs/code-nav.md): a resizable pane beside the view listing the symbols
//! of a code file (grouped by kind or in file order, nested in their
//! container) or the headings of a Markdown file (code_outline.h). It
//! follows the cursor, refreshes after a pause in the edits, and a click
//! or Enter goes to the symbol (remembered in the code navigation
//! history). Shown or hidden in each tab on its own; a new tab follows
//! Preferences → Editor (settings.ini: tagbar). One width for all.

use crate::editor::editor::editor_center_cursor;
use crate::code::code_nav::{code_nav_jump, CodeNavMessageFunc};
use crate::code::code_outline::{code_outline_collect, code_outline_supported};
use crate::code::code_outline_tree::CodeOutlineEntry;
use crate::core::app_events::{app_emit, APP_EVENT_LAYOUT_CHANGED};
use crate::core::app_types::{AppData, EditorTab, VirtualLayout};
use crate::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use crate::editor::editor_modes_private::connect;
use crate::gettext::tr_static;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::widgets::focus_route::focus_route_panel_action;
use crate::widgets::outline_pane::{
    outline_pane_detach, outline_pane_focus, outline_pane_follow_cursor, outline_pane_grouped, outline_pane_has_entries,
    outline_pane_has_focus, outline_pane_list, outline_pane_new, outline_pane_place, outline_pane_search_bar,
    outline_pane_set_entries, outline_pane_set_footer, outline_pane_set_search_host, outline_pane_set_shown,
    outline_pane_shown, outline_pane_widget, OutlinePaneCallbacks, Pane,
};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

const REFRESH_DELAY_MS: c_uint = 600; // pause in the edits before the outline is read again
const CURSOR_DELAY_MS: c_uint = 80; // cursor moves are followed after this pause
const TAGBAR_KEY: &CStr = c"editor-tagbar";
const FOCUS_KEY: &CStr = c"tagbar-focus";

const NAV_STYLE_NOTEPAD: c_int = 0;
const NAV_STYLE_VIM: c_int = 1;
const NAV_STYLE_EMACS: c_int = 2;

/// struct Tagbar (app_types.h: EditorTab tagbar)
pub struct Tagbar {
    app: *mut AppData,
    tab: *mut EditorTab, // NULL once released
    pane: *mut Pane,
    cancellable: *mut gio::GCancellable,
    refresh_source: c_uint,
    cursor_source: c_uint,
    stale: bool,  // the buffer changed while the tagbar was hidden
    wanted: bool, // shown in this tab (when the file has an outline)
    status: *mut gtk::GtkWidget, // Vim mode: the tagbar window's status line
    status_order: *mut gtk::GtkWidget, // "Name" (grouped by kind) or "Order" (file order)
    status_file: *mut gtk::GtkWidget,
    vim_statusline: *mut gtk::GtkWidget,  // Vim mode: the view's status line, else NULL
    vim_commandline: *mut gtk::GtkWidget, // Vim mode: the command line, else NULL
    focused: bool,                        // the focus is in the list or its search bar
}

type T = *mut Tagbar;

unsafe fn tagbar_of(tab: *mut EditorTab) -> T {
    if tab.is_null() {
        null_mut()
    } else {
        (*tab).tagbar.cast()
    }
}

unsafe fn clear_source(id: &mut c_uint) {
    if *id != 0 {
        glib::g_source_remove(*id);
        *id = 0;
    }
}

unsafe extern "C" fn tagbar_free(data: *mut c_void) {
    let mut tb = Box::from_raw(data as T);
    if !tb.cancellable.is_null() {
        gio::g_cancellable_cancel(tb.cancellable);
        gobject::g_object_unref(tb.cancellable.cast());
    }
    clear_source(&mut tb.refresh_source);
    clear_source(&mut tb.cursor_source);
}

unsafe fn tagbar_wanted(tb: T) -> bool {
    !(*tb).tab.is_null() && (*tb).wanted && code_outline_supported((*tb).tab) != 0
}

// --- Pane callbacks ---

unsafe extern "C" fn cursor_line(data: *mut c_void) -> c_int {
    let tb = data as T;
    let tab = (*tb).tab;
    if tab.is_null() {
        return -1;
    }
    let mark = if (*tab).view_passive != 0 && !(*tab).view_insert.is_null() {
        (*tab).view_insert
    } else {
        gtk::gtk_text_buffer_get_insert((*tab).buffer)
    };
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut it, mark);
    gtk::gtk_text_iter_get_line(&it)
}

unsafe extern "C" fn go_to(data: *mut c_void, entry: *const CodeOutlineEntry) {
    let tb = data as T;
    let tab = (*tb).tab;
    if tab.is_null() {
        return;
    }
    let dest = if !(*tab).path.is_null() && *(*tab).path != 0 {
        code_nav_jump((*tb).app, tab, (*tab).path, (*entry).line, (*entry).column)
    } else {
        let mut where_: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_line_index((*tab).buffer, &mut where_, (*entry).line, (*entry).column);
        gtk::gtk_text_buffer_place_cursor((*tab).buffer, &where_);
        editor_center_cursor(tab);
        tab
    };
    if !dest.is_null() && !(*dest).view.is_null() {
        gtk::gtk_widget_grab_focus((*dest).view);
    }
}

unsafe extern "C" fn escape(data: *mut c_void) {
    let tb = data as T;
    if !(*tb).tab.is_null() && !(*(*tb).tab).view.is_null() {
        gtk::gtk_widget_grab_focus((*(*tb).tab).view);
    }
}

unsafe extern "C" fn close_tagbar(data: *mut c_void) {
    let tb = data as T;
    if !(*tb).tab.is_null() {
        editor_tagbar_toggle((*tb).app, (*tb).tab, None);
    }
}

/// The navigation keys of the tab's mode
unsafe extern "C" fn nav_style(data: *mut c_void) -> c_int {
    let tb = data as T;
    let mode = if (*tb).tab.is_null() { EDITOR_MODE_NOTEPAD } else { (*(*tb).tab).mode };
    if mode == EDITOR_MODE_VIM {
        return NAV_STYLE_VIM;
    }
    if mode == EDITOR_MODE_EMACS || mode == EDITOR_MODE_ORGMODE {
        return NAV_STYLE_EMACS;
    }
    NAV_STYLE_NOTEPAD
}

unsafe extern "C" fn panel_action(data: *mut c_void, action: c_int) {
    let tb = data as T;
    focus_route_panel_action((*tb).app, outline_pane_list((*tb).pane), action);
}

/// The status line of Vim's Tagbar window (airline style): "Tagbar", the
/// sort ("Name" or "Order"), the file
unsafe fn update_status(tb: T) {
    if (*tb).tab.is_null() || gtk::gtk_widget_get_visible((*tb).status) == 0 {
        return;
    }
    gtk::gtk_label_set_text((*tb).status_order.cast(),
                            if outline_pane_grouped((*tb).pane) != 0 { c"Name".as_ptr() } else { c"Order".as_ptr() });
    let name = (*(*tb).tab).name;
    gtk::gtk_label_set_text((*tb).status_file.cast(), if name.is_null() { c"[No Name]".as_ptr() } else { name });
}

/// As airline does, the status line of the window without the focus is
/// grey: the tagbar's or the view's, by where the focus is
unsafe fn update_active(tb: T) {
    let inactive = c"vim-statusline-inactive".as_ptr();
    if (*tb).focused {
        gtk::gtk_widget_remove_css_class((*tb).status, inactive);
    } else {
        gtk::gtk_widget_add_css_class((*tb).status, inactive);
    }
    if (*tb).vim_statusline.is_null() {
        return;
    }
    if (*tb).focused {
        gtk::gtk_widget_add_css_class((*tb).vim_statusline, inactive);
    } else {
        gtk::gtk_widget_remove_css_class((*tb).vim_statusline, inactive);
    }
}

unsafe extern "C" fn on_focus_changed(_ctrl: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    let tb = data as T;
    let mut focused = false;
    for w in [outline_pane_list((*tb).pane), outline_pane_search_bar((*tb).pane)] {
        let c = gobject::g_object_get_data(w.cast(), FOCUS_KEY.as_ptr()) as *mut gtk::GtkEventControllerFocus;
        if !c.is_null() {
            focused = focused || gtk::gtk_event_controller_focus_contains_focus(c) != 0;
        }
    }
    if focused == (*tb).focused {
        return;
    }
    (*tb).focused = focused;
    update_active(tb);
}

unsafe fn watch_focus(tb: T, widget: *mut gtk::GtkWidget) {
    let c = gtk::gtk_event_controller_focus_new();
    connect(c.cast(), c"notify::contains-focus", on_focus_changed as *const (), tb.cast(), 0);
    gtk::gtk_widget_add_controller(widget, c);
    gobject::g_object_set_data(widget.cast(), FOCUS_KEY.as_ptr(), c.cast());
}

/// In the Vim command line, the search bar takes the place of the command
/// line while it is shown
unsafe extern "C" fn on_search_bar_visible(bar: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    let tb = data as T;
    if !(*tb).vim_commandline.is_null() {
        gtk::gtk_widget_set_visible((*tb).vim_commandline, (gtk::gtk_widget_get_visible(bar.cast()) == 0) as Gboolean);
    }
}

unsafe extern "C" fn sort_changed(data: *mut c_void) {
    update_status(data as T);
}

static CALLBACKS: OutlinePaneCallbacks = OutlinePaneCallbacks {
    go_to: Some(go_to),
    cursor_line: Some(cursor_line),
    escape: Some(escape),
    close: Some(close_tagbar),
    nav_style: Some(nav_style),
    panel_action: Some(panel_action),
    sort_changed: Some(sort_changed),
};

unsafe fn status_new(tb: T) -> *mut gtk::GtkWidget {
    let status = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_add_css_class(status, c"vim-statusline".as_ptr());
    let badge = gtk::gtk_label_new(c"Tagbar".as_ptr());
    gtk::gtk_widget_add_css_class(badge, c"vim-mode-badge".as_ptr());
    gtk::gtk_widget_add_css_class(badge, c"vim-mode-normal".as_ptr());
    gtk::gtk_box_append(status.cast(), badge);
    (*tb).status_order = gtk::gtk_label_new(null());
    gtk::gtk_box_append(status.cast(), (*tb).status_order);
    (*tb).status_file = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign((*tb).status_file.cast(), 0.0);
    gtk::gtk_label_set_ellipsize((*tb).status_file.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_MIDDLE);
    gtk::gtk_widget_set_hexpand((*tb).status_file, TRUE);
    gtk::gtk_box_append(status.cast(), (*tb).status_file);
    gtk::gtk_widget_add_css_class(status, c"vim-statusline-inactive".as_ptr());
    gtk::gtk_widget_set_visible(status, FALSE);
    status
}

// --- Cursor and outline ---

unsafe extern "C" fn on_cursor_timeout(data: *mut c_void) -> Gboolean {
    let tb = data as T;
    (*tb).cursor_source = 0;
    if outline_pane_has_focus((*tb).pane) == 0 {
        outline_pane_follow_cursor((*tb).pane);
    }
    glib::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_mark_set(buffer: *mut gtk::GtkTextBuffer, _where: *const gtk::GtkTextIter,
                                 mark: *mut gtk::GtkTextMark, data: *mut c_void) {
    let tb = data as T;
    if mark != gtk::gtk_text_buffer_get_insert(buffer) || outline_pane_shown((*tb).pane) == 0 {
        return;
    }
    if (*tb).cursor_source == 0 {
        (*tb).cursor_source = glib::g_timeout_add(CURSOR_DELAY_MS, Some(on_cursor_timeout), tb.cast());
    }
}

unsafe extern "C" fn on_outline(_app: *mut AppData, _tab: *mut EditorTab, entries: *mut glib::GPtrArray,
                                source: *const c_char, data: *mut c_void) {
    let tb = data as T;
    outline_pane_set_entries((*tb).pane, entries.cast(),
                             (glib::g_strcmp0(source, c"Markdown headings".as_ptr()) == 0) as Gboolean, source);
    update_status(tb); // headings are in file order; the file may have a new name
}

unsafe fn refresh_now(tb: T) {
    clear_source(&mut (*tb).refresh_source);
    if (*tb).tab.is_null() {
        return;
    }
    (*tb).stale = false;
    if !(*tb).cancellable.is_null() {
        gio::g_cancellable_cancel((*tb).cancellable);
        gobject::g_object_unref((*tb).cancellable.cast());
    }
    (*tb).cancellable = gio::g_cancellable_new();
    // tb stays alive while its cancellable is not cancelled: nothing to free
    code_outline_collect((*tb).app, (*tb).tab, (*tb).cancellable, Some(on_outline), tb.cast(), None);
}

unsafe extern "C" fn on_refresh_timeout(data: *mut c_void) -> Gboolean {
    let tb = data as T;
    (*tb).refresh_source = 0;
    refresh_now(tb);
    glib::G_SOURCE_REMOVE
}

unsafe fn update_visibility(tb: T) {
    let show = tagbar_wanted(tb);
    if show == (outline_pane_shown((*tb).pane) != 0) {
        return;
    }
    outline_pane_set_shown((*tb).pane, show as Gboolean);
    if show && (outline_pane_has_entries((*tb).pane) == 0 || (*tb).stale) {
        refresh_now(tb);
    }
}

unsafe extern "C" fn on_buffer_changed(_buffer: *mut gtk::GtkTextBuffer, data: *mut c_void) {
    let tb = data as T;
    if outline_pane_shown((*tb).pane) == 0 {
        // Saved under another name, the file may now have an outline
        (*tb).stale = true;
        update_visibility(tb);
        return;
    }
    clear_source(&mut (*tb).refresh_source);
    (*tb).refresh_source = glib::g_timeout_add(REFRESH_DELAY_MS, Some(on_refresh_timeout), tb.cast());
}

// --- Public ---

/// Put content (the view and its minimap) and the tagbar of tab side by
/// side; returns the GtkPaned to add to the tab's container
///
/// # Safety
/// `app` is the application, `tab` an editor tab with a buffer, `content` a widget.
#[no_mangle]
pub unsafe extern "C" fn editor_tagbar_wrap(app: *mut AppData, tab: *mut EditorTab, content: *mut gtk::GtkWidget)
                                            -> *mut gtk::GtkWidget {
    let tb = Box::into_raw(Box::new(Tagbar {
        app,
        tab,
        pane: null_mut(),
        cancellable: null_mut(),
        refresh_source: 0,
        cursor_source: 0,
        stale: false,
        wanted: (*app).settings.tagbar != 0, // new tabs follow Preferences → Editor
        status: null_mut(),
        status_order: null_mut(),
        status_file: null_mut(),
        vim_statusline: null_mut(),
        vim_commandline: null_mut(),
        focused: false,
    }));
    (*tab).tagbar = tb.cast();
    (*tb).pane =
        outline_pane_new(content, &mut (*app).editor_tagbar_width, tr_static("Reading the symbols…"), &CALLBACKS, tb.cast());
    (*tb).status = status_new(tb);
    outline_pane_set_footer((*tb).pane, (*tb).status);
    watch_focus(tb, outline_pane_list((*tb).pane));
    watch_focus(tb, outline_pane_search_bar((*tb).pane));
    connect(outline_pane_search_bar((*tb).pane).cast(), c"notify::visible", on_search_bar_visible as *const (), tb.cast(), 0);
    let paned = outline_pane_widget((*tb).pane);
    gobject::g_object_set_data_full(paned.cast(), TAGBAR_KEY.as_ptr(), tb.cast(), Some(tagbar_free));
    connect((*tab).buffer.cast(), c"mark-set", on_mark_set as *const (), tb.cast(), 0);
    connect((*tab).buffer.cast(), c"changed", on_buffer_changed as *const (), tb.cast(), gobject::G_CONNECT_AFTER);
    update_visibility(tb);
    paned
}

unsafe fn disconnect_by_data(instance: *mut c_void, data: *mut c_void) {
    gobject::g_signal_handlers_disconnect_matched(instance.cast(), gobject::G_SIGNAL_MATCH_DATA, 0, 0, null_mut(),
                                                  null_mut(), data);
}

/// Stop following tab->buffer (the tab is closing)
///
/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn editor_tagbar_release(tab: *mut EditorTab) {
    let tb = tagbar_of(tab);
    if tb.is_null() {
        return;
    }
    if !(*tab).buffer.is_null() {
        disconnect_by_data((*tab).buffer.cast(), tb.cast());
    }
    if !(*tb).cancellable.is_null() {
        gio::g_cancellable_cancel((*tb).cancellable);
    }
    clear_source(&mut (*tb).refresh_source);
    clear_source(&mut (*tb).cursor_source);
    editor_tagbar_set_vim(tab, null_mut(), null_mut());
    disconnect_by_data(outline_pane_search_bar((*tb).pane).cast(), tb.cast());
    disconnect_by_data(outline_pane_list((*tb).pane).cast(), tb.cast());
    outline_pane_detach((*tb).pane);
    (*tb).tab = null_mut();
    (*tab).tagbar = null_mut();
}

/// The editor tabs of the other workspaces than the current one
unsafe fn other_workspaces(app: *mut AppData) -> impl Iterator<Item = *mut glib::GList> {
    let base = std::ptr::addr_of_mut!((*app).workspaces).cast::<VirtualLayout>();
    let (n, cur) = ((*app).num_workspaces, (*app).current_ws);
    (0..n.max(0)).filter(move |&i| i != cur).map(move |i| (*base.add(i as usize)).editors)
}

unsafe fn update_tabs(tabs: *mut glib::GList, shown: bool) {
    let mut l = tabs;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        l = (*l).next;
        if t.is_null() || (*t).tagbar.is_null() {
            continue;
        }
        let tb = tagbar_of(t);
        (*tb).wanted = shown;
        update_visibility(tb);
    }
}

/// Show or hide the tagbar in every code and Markdown tab, and in the tabs
/// opened next (not saved, focus unchanged)
///
/// # Safety
/// `app` is NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn editor_tagbar_set_shown(app: *mut AppData, shown: Gboolean) {
    if app.is_null() {
        return;
    }
    (*app).settings.tagbar = shown;
    update_tabs((*app).editors, shown != 0);
    for tabs in other_workspaces(app) {
        update_tabs(tabs, shown != 0);
    }
}

unsafe fn place_tabs(tabs: *mut glib::GList) {
    let mut l = tabs;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && !(*t).tagbar.is_null() {
            outline_pane_place((*tagbar_of(t)).pane);
        }
        l = (*l).next;
    }
}

/// Set the tagbar width (pixels, 0 = default) shared by the tabs and the
/// preview, and move the handles of the editor tabs to it (not saved)
///
/// # Safety
/// `app` is NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn editor_tagbar_set_width(app: *mut AppData, width: c_int) {
    if app.is_null() || (*app).editor_tagbar_width == width {
        return;
    }
    (*app).editor_tagbar_width = width;
    place_tabs((*app).editors);
    for tabs in other_workspaces(app) {
        place_tabs(tabs);
    }
}

/// Show the tagbar of tab, the focus in it, or hide it, the focus back in
/// the view; the other tabs and the tabs opened next keep the preference
/// (not saved). A message (through message) when tab has no outline.
///
/// # Safety
/// `app` is NULL or the application, `tab` NULL or one of its tabs.
#[no_mangle]
pub unsafe extern "C" fn editor_tagbar_toggle(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) {
    let tb = tagbar_of(tab);
    if app.is_null() || tb.is_null() {
        return;
    }
    let shown = outline_pane_shown((*tb).pane) != 0;
    if !shown && code_outline_supported(tab) == 0 {
        if let Some(message) = message {
            message(tab, tr_static("No tagbar for this file type (code and Markdown files)"));
        }
        return;
    }
    (*tb).wanted = !shown; // this tab only: Preferences → Editor sets the others
    update_visibility(tb);
    if (*tb).wanted && outline_pane_shown((*tb).pane) != 0 {
        outline_pane_focus((*tb).pane);
    } else if !(*tab).view.is_null() {
        gtk::gtk_widget_grab_focus((*tab).view);
    }
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
}

/// Vim mode (both non-NULL) or not (NULL): the tagbar shows its own status
/// line, greys the view's statusline or its own by where the focus is, and
/// searches in the Vim command line area (the parent of commandline), in
/// place of commandline
///
/// # Safety
/// `tab` is NULL or an editor tab; the widgets NULL or widgets.
#[no_mangle]
pub unsafe extern "C" fn editor_tagbar_set_vim(tab: *mut EditorTab, statusline: *mut gtk::GtkWidget,
                                               commandline: *mut gtk::GtkWidget) {
    let tb = tagbar_of(tab);
    if tb.is_null() {
        return;
    }
    if !(*tb).vim_statusline.is_null() && (*tb).vim_statusline != statusline {
        gtk::gtk_widget_remove_css_class((*tb).vim_statusline, c"vim-statusline-inactive".as_ptr());
    }
    if !(*tb).vim_commandline.is_null() && (*tb).vim_commandline != commandline {
        gtk::gtk_widget_set_visible((*tb).vim_commandline, TRUE);
    }
    (*tb).vim_statusline = statusline;
    (*tb).vim_commandline = commandline;
    outline_pane_set_search_host((*tb).pane,
                                 if commandline.is_null() { null_mut() } else { gtk::gtk_widget_get_parent(commandline) });
    gtk::gtk_widget_set_visible((*tb).status, (!statusline.is_null()) as Gboolean);
    update_status(tb);
    update_active(tb);
}

/// Whether tab has a tagbar to show (a code or Markdown file)
///
/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn editor_tagbar_available(tab: *mut EditorTab) -> Gboolean {
    (!tab.is_null() && !(*tab).tagbar.is_null() && code_outline_supported(tab) != 0) as Gboolean
}

/// Whether the tagbar of tab is shown
///
/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn editor_tagbar_shown(tab: *mut EditorTab) -> Gboolean {
    (!tab.is_null() && !(*tab).tagbar.is_null() && outline_pane_shown((*tagbar_of(tab)).pane) != 0) as Gboolean
}

/// The list of the tagbar of tab, to focus (Alt+Left / Alt+Right), or NULL
///
/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn editor_tagbar_list(tab: *mut EditorTab) -> *mut gtk::GtkWidget {
    if editor_tagbar_shown(tab) != 0 {
        outline_pane_list((*tagbar_of(tab)).pane)
    } else {
        null_mut()
    }
}

// --- States ---

/// EditorTagbarStates: the tagbar of every editor tab, shown or hidden,
/// and the preference
pub struct EditorTagbarStates {
    panes: Vec<*mut gobject::GWeakRef>, // to the tabs' GtkPaned (they hold the Tagbar)
    wanted: Vec<bool>,                  // per pane
    last: Gboolean,                     // settings.tagbar
}

unsafe fn take_tabs(st: &mut EditorTagbarStates, tabs: *mut glib::GList) {
    let mut l = tabs;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        l = (*l).next;
        if t.is_null() || (*t).tagbar.is_null() {
            continue;
        }
        let tb = tagbar_of(t);
        let r = Box::into_raw(Box::new(std::mem::zeroed::<gobject::GWeakRef>()));
        gobject::g_weak_ref_init(r, outline_pane_widget((*tb).pane).cast());
        st.panes.push(r);
        st.wanted.push((*tb).wanted);
    }
}

/// # Safety
/// `app` is the application.
#[no_mangle]
pub unsafe extern "C" fn editor_tagbar_states_take(app: *mut AppData) -> *mut EditorTagbarStates {
    let mut st = Box::new(EditorTagbarStates { panes: Vec::new(), wanted: Vec::new(), last: (*app).settings.tagbar });
    take_tabs(&mut st, (*app).editors);
    for tabs in other_workspaces(app) {
        take_tabs(&mut st, tabs);
    }
    Box::into_raw(st)
}

/// Put them back (tabs closed meanwhile are skipped; not saved)
///
/// # Safety
/// `app` is NULL or the application, `st` NULL or from editor_tagbar_states_take().
#[no_mangle]
pub unsafe extern "C" fn editor_tagbar_states_restore(app: *mut AppData, st: *const EditorTagbarStates) {
    if app.is_null() || st.is_null() {
        return;
    }
    let st = &*st;
    (*app).settings.tagbar = st.last;
    for (i, &r) in st.panes.iter().enumerate() {
        let pane = gobject::g_weak_ref_get(r);
        if pane.is_null() {
            continue; // closed meanwhile
        }
        let tb = gobject::g_object_get_data(pane, TAGBAR_KEY.as_ptr()) as T;
        if !tb.is_null() && !(*tb).tab.is_null() {
            (*tb).wanted = st.wanted[i];
            update_visibility(tb);
        }
        gobject::g_object_unref(pane);
    }
}

/// TRUE when the tagbar preference and every still-live tab's tagbar state
/// match
///
/// # Safety
/// `a` and `b` are NULL or from editor_tagbar_states_take().
#[no_mangle]
pub unsafe extern "C" fn editor_tagbar_states_same(a: *const EditorTagbarStates, b: *const EditorTagbarStates) -> Gboolean {
    if a == b {
        return TRUE;
    }
    if a.is_null() || b.is_null() {
        return FALSE;
    }
    let (a, b) = (&*a, &*b);
    if a.last != b.last {
        return FALSE;
    }
    // The last state of each live pane of a (as the C hash table replaces)
    let mut map: Vec<(*mut gobject::GObject, bool)> = Vec::new();
    for (i, &r) in a.panes.iter().enumerate() {
        let pane = gobject::g_weak_ref_get(r);
        if !pane.is_null() {
            match map.iter_mut().find(|(p, _)| *p == pane) {
                Some(e) => e.1 = a.wanted[i],
                None => map.push((pane, a.wanted[i])),
            }
            gobject::g_object_unref(pane);
        }
    }
    for (i, &r) in b.panes.iter().enumerate() {
        let pane = gobject::g_weak_ref_get(r);
        if pane.is_null() {
            continue;
        }
        gobject::g_object_unref(pane);
        if let Some(&(_, prev)) = map.iter().find(|(p, _)| *p == pane) {
            if prev != b.wanted[i] {
                return FALSE;
            }
        }
    }
    TRUE
}

/// # Safety
/// `st` is NULL or from editor_tagbar_states_take().
#[no_mangle]
pub unsafe extern "C" fn editor_tagbar_states_free(st: *mut EditorTagbarStates) {
    if st.is_null() {
        return;
    }
    let st = Box::from_raw(st);
    for r in st.panes {
        gobject::g_weak_ref_clear(r);
        drop(Box::from_raw(r));
    }
}
