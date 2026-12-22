//! The tagbar of an editor tab (editor/editor_tagbar.rs,
//! docs/code-nav.md): a resizable pane beside the view listing the symbols
//! of a code file (grouped by kind or in file order, nested in their
//! container) or the headings of a Markdown file (code_outline.rs). It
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
use crate::gettext::tr;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::gtk_glue::{borrow_c, get_data_ptr, set_data_full};
use crate::widgets::focus_route;
use crate::widgets::outline_pane::{OutlinePane, OutlinePaneCallbacks};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::translate::FromGlibPtrNone;
use gtk4::glib::{SignalHandlerId, SourceId, WeakRef};
use gtk4::prelude::*;
use gtk4::{gio, Widget};
use std::ffi::{c_int, c_void, CStr};
use std::ptr::null_mut;
use std::time::Duration;

const REFRESH_DELAY: Duration = Duration::from_millis(600); // pause in the edits before the outline is read again
const CURSOR_DELAY: Duration = Duration::from_millis(80); // cursor moves are followed after this pause
const TAGBAR_KEY: &CStr = c"editor-tagbar";

use crate::explorer::nav_keys::{NAV_STYLE_EMACS, NAV_STYLE_NOTEPAD, NAV_STYLE_VIM};

/// struct Tagbar (app_types.rs: EditorTab tagbar)
pub struct Tagbar {
    app: *mut AppData,
    tab: *mut EditorTab, // NULL once released
    pane: Option<OutlinePane>, // set right after the tagbar is made
    cancellable: Option<gio::Cancellable>,
    refresh_source: Option<SourceId>,
    cursor_source: Option<SourceId>,
    stale: bool,  // the buffer changed while the tagbar was hidden
    wanted: bool, // shown in this tab (when the file has an outline)
    status: gtk4::Box, // Vim mode: the tagbar window's status line
    status_order: gtk4::Label, // "Name" (grouped by kind) or "Order" (file order)
    status_file: gtk4::Label,
    vim_statusline: Option<Widget>,  // Vim mode: the view's status line, else None
    vim_commandline: Option<Widget>, // Vim mode: the command line, else None
    focused: bool,                   // the focus is in the list or its search bar
    focus: Vec<gtk4::EventControllerFocus>, // of the list and its search bar
    handlers: Vec<(gtk4::glib::Object, SignalHandlerId)>, // disconnected on release
}

type T = *mut Tagbar;

impl Tagbar {
    fn pane(&self) -> &OutlinePane {
        self.pane.as_ref().expect("the pane is set in editor_tagbar_wrap()")
    }
}

/// The tagbar of a tab, in its Ext (editor_tagbar_wrap() to
/// editor_tagbar_release()); the paned owns the tagbar, not the tab
struct TagbarSlot(std::cell::Cell<T>);

impl Default for TagbarSlot {
    fn default() -> Self {
        TagbarSlot(std::cell::Cell::new(null_mut()))
    }
}

/// The tagbar of tab, NULL for none (tab NULL or an editor tab)
unsafe fn tagbar_of(tab: *mut EditorTab) -> T {
    match tab.as_ref() {
        Some(t) => t.ext.get::<TagbarSlot>().map_or(null_mut(), |s| s.0.get()),
        None => null_mut(),
    }
}

fn clear_source(id: &mut Option<SourceId>) {
    if let Some(id) = id.take() {
        id.remove();
    }
}

unsafe extern "C" fn tagbar_free(data: *mut c_void) {
    let mut tb = Box::from_raw(data as T);
    if let Some(c) = tb.cancellable.take() {
        c.cancel();
    }
    clear_source(&mut tb.refresh_source);
    clear_source(&mut tb.cursor_source);
}

unsafe fn tagbar_wanted(tb: T) -> bool {
    !(*tb).tab.is_null() && (*tb).wanted && code_outline_supported((*tb).tab)
}

// --- Pane callbacks ---

unsafe fn cursor_line(tb: T) -> c_int {
    let tab = (*tb).tab;
    if tab.is_null() {
        return -1;
    }
    let mark = if (*tab).view_passive.get() && !(*tab).view_insert.ptr().is_null() {
        (*tab).view_insert.ptr()
    } else {
        gtk::gtk_text_buffer_get_insert((*tab).buffer.ptr())
    };
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer.ptr(), &mut it, mark);
    gtk::gtk_text_iter_get_line(&it)
}

unsafe fn go_to(tb: T, entry: &CodeOutlineEntry) {
    let tab = (*tb).tab;
    if tab.is_null() {
        return;
    }
    let dest = if (*tab).path.with(|p| p.is_some_and(|p| !p.is_empty())) {
        code_nav_jump((*tb).app, tab, &crate::editor::editor_defs::tab_path(tab).unwrap_or_default(), entry.line, entry.column)
    } else {
        let mut where_: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_line_index((*tab).buffer.ptr(), &mut where_, entry.line, entry.column);
        gtk::gtk_text_buffer_place_cursor((*tab).buffer.ptr(), &where_);
        editor_center_cursor(tab);
        tab
    };
    if !dest.is_null() && !(*dest).view.ptr().is_null() {
        gtk::gtk_widget_grab_focus((*dest).view.ptr());
    }
}

unsafe fn escape(tb: T) {
    if !(*tb).tab.is_null() && !(*(*tb).tab).view.ptr().is_null() {
        gtk::gtk_widget_grab_focus((*(*tb).tab).view.ptr());
    }
}

unsafe fn close_tagbar(tb: T) {
    if !(*tb).tab.is_null() {
        editor_tagbar_toggle((*tb).app, (*tb).tab, None);
    }
}

/// The navigation keys of the tab's mode
unsafe fn nav_style(tb: T) -> c_int {
    let mode = if (*tb).tab.is_null() { EDITOR_MODE_NOTEPAD } else { (*(*tb).tab).mode.get() };
    if mode == EDITOR_MODE_VIM {
        return NAV_STYLE_VIM;
    }
    if mode == EDITOR_MODE_EMACS || mode == EDITOR_MODE_ORGMODE {
        return NAV_STYLE_EMACS;
    }
    NAV_STYLE_NOTEPAD
}

unsafe fn panel_action(tb: T, action: c_int) {
    let list = (*tb).pane().list().upcast::<Widget>();
    focus_route::panel_action((*tb).app, Some(&list), action);
}

/// The status line of Vim's Tagbar window (airline style): "Tagbar", the
/// sort ("Name" or "Order"), the file
unsafe fn update_status(tb: T) {
    if (*tb).tab.is_null() || !(*tb).status.get_visible() {
        return;
    }
    (*tb).status_order.set_text(if (*tb).pane().grouped() { "Name" } else { "Order" });
    let name = (*(*tb).tab).name.get();
    (*tb).status_file.set_text(&name.map_or("[No Name]".into(), |n| String::from_utf8_lossy(&n).into_owned()));
}

/// As airline does, the status line of the window without the focus is
/// grey: the tagbar's or the view's, by where the focus is
fn update_active(tb: &Tagbar) {
    let inactive = "vim-statusline-inactive";
    if tb.focused {
        tb.status.remove_css_class(inactive);
    } else {
        tb.status.add_css_class(inactive);
    }
    let Some(line) = &tb.vim_statusline else { return };
    if tb.focused {
        line.add_css_class(inactive);
    } else {
        line.remove_css_class(inactive);
    }
}

fn on_focus_changed(tb: &mut Tagbar) {
    let focused = tb.focus.iter().any(|c| c.contains_focus());
    if focused == tb.focused {
        return;
    }
    tb.focused = focused;
    update_active(tb);
}

unsafe fn watch_focus(tb: T, widget: &Widget) {
    let c = gtk4::EventControllerFocus::new();
    // SAFETY: the tagbar lives as long as its pane, hence the widget
    let id = c.connect_contains_focus_notify(move |_| on_focus_changed(&mut *tb));
    (*tb).handlers.push((c.clone().upcast(), id));
    widget.add_controller(c.clone());
    (*tb).focus.push(c);
}

/// In the Vim command line, the search bar takes the place of the command
/// line while it is shown
fn on_search_bar_visible(bar: &Widget, tb: &Tagbar) {
    if let Some(line) = &tb.vim_commandline {
        line.set_visible(!bar.get_visible());
    }
}

/// The pane's callbacks on tb
///
/// # Safety
/// `tb` lives as long as the pane calls back: release detaches the pane
/// before the tagbar can go (the pane's widget owns both).
unsafe fn callbacks(tb: T) -> OutlinePaneCallbacks {
    // SAFETY (each closure): tb is alive while the pane calls back (above)
    OutlinePaneCallbacks {
        go_to: Some(Box::new(move |e| unsafe { go_to(tb, e) })),
        cursor_line: Some(Box::new(move || unsafe { cursor_line(tb) })),
        escape: Some(Box::new(move || unsafe { escape(tb) })),
        close: Some(Box::new(move || unsafe { close_tagbar(tb) })),
        nav_style: Some(Box::new(move || unsafe { nav_style(tb) })),
        panel_action: Some(Box::new(move |action| unsafe { panel_action(tb, action) })),
        sort_changed: Some(Box::new(move || unsafe { update_status(tb) })),
    }
}

/// The status line and its sort and file labels
fn status_new() -> (gtk4::Box, gtk4::Label, gtk4::Label) {
    let status = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    status.add_css_class("vim-statusline");
    let badge = gtk4::Label::new(Some("Tagbar"));
    badge.add_css_class("vim-mode-badge");
    badge.add_css_class("vim-mode-normal");
    status.append(&badge);
    let order = gtk4::Label::new(None);
    status.append(&order);
    let file = gtk4::Label::new(None);
    file.set_xalign(0.0);
    file.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    file.set_hexpand(true);
    status.append(&file);
    status.add_css_class("vim-statusline-inactive");
    status.set_visible(false);
    (status, order, file)
}

// --- Cursor and outline ---

unsafe fn on_cursor_timeout(tb: T) {
    (*tb).cursor_source = None; // the source ends with this call
    if !(*tb).pane().has_focus() {
        (*tb).pane().follow_cursor();
    }
}

unsafe fn on_mark_set(buffer: &gtk4::TextBuffer, mark: &gtk4::TextMark, tb: T) {
    if *mark != buffer.get_insert() || !(*tb).pane().shown() {
        return;
    }
    if (*tb).cursor_source.is_none() {
        // SAFETY: the source goes with the tagbar (tagbar_free)
        (*tb).cursor_source = Some(gtk4::glib::timeout_add_local_once(CURSOR_DELAY, move || on_cursor_timeout(tb)));
    }
}

unsafe fn refresh_now(tb: T) {
    clear_source(&mut (*tb).refresh_source);
    if (*tb).tab.is_null() {
        return;
    }
    (*tb).stale = false;
    if let Some(c) = (*tb).cancellable.take() {
        c.cancel();
    }
    let cancellable = gio::Cancellable::new();
    (*tb).cancellable = Some(cancellable.clone());
    // tb stays alive while its cancellable is not cancelled: nothing to free
    let on_outline = move |entries: &std::rc::Rc<Vec<CodeOutlineEntry>>, source: &CStr| {
        // SAFETY: tb is alive while its cancellable is not cancelled
        unsafe {
            (*tb).pane().set_entries(entries.clone(), source == c"Markdown headings",
                                     Some(&source.to_string_lossy()));
            update_status(tb); // headings are in file order; the file may have a new name
        }
    };
    code_outline_collect((*tb).app, (*tb).tab, Some(&cancellable), Box::new(on_outline));
}

unsafe fn update_visibility(tb: T) {
    let show = tagbar_wanted(tb);
    if show == (*tb).pane().shown() {
        return;
    }
    (*tb).pane().set_shown(show);
    if show && (!(*tb).pane().has_entries() || (*tb).stale) {
        refresh_now(tb);
    }
}

unsafe fn on_buffer_changed(tb: T) {
    if !(*tb).pane().shown() {
        // Saved under another name, the file may now have an outline
        (*tb).stale = true;
        update_visibility(tb);
        return;
    }
    clear_source(&mut (*tb).refresh_source);
    // SAFETY: the source goes with the tagbar (tagbar_free)
    (*tb).refresh_source = Some(gtk4::glib::timeout_add_local_once(REFRESH_DELAY, move || {
        (*tb).refresh_source = None; // the source ends with this call
        refresh_now(tb);
    }));
}

// --- Public ---

/// Put content (the view and its minimap) and the tagbar of tab side by
/// side; returns the GtkPaned to add to the tab's container
///
/// # Safety
/// `app` is the application, `tab` an editor tab with a buffer, `content` a widget.
pub unsafe fn editor_tagbar_wrap(app: *mut AppData, tab: *mut EditorTab, content: *mut gtk::GtkWidget)
                                            -> *mut gtk::GtkWidget {
    let (status, status_order, status_file) = status_new();
    let tb = Box::into_raw(Box::new(Tagbar {
        app,
        tab,
        pane: None,
        cancellable: None,
        refresh_source: None,
        cursor_source: None,
        stale: false,
        wanted: (*app).settings.get().tagbar != 0, // new tabs follow Preferences → Editor
        status,
        status_order,
        status_file,
        vim_statusline: None,
        vim_commandline: None,
        focused: false,
        focus: Vec::new(),
        handlers: Vec::new(),
    }));
    (*tab).ext.get_or_init::<TagbarSlot>().0.set(tb);
    // SAFETY (the width closures): the application outlives its tabs
    let (pane, paned) = OutlinePane::new(&*borrow_c(content), move || unsafe { (*app).editor_tagbar_width.get() },
                                         move |w| unsafe { (*app).editor_tagbar_width.set(w) },
                                         &tr("Reading the symbols…").to_string_lossy(), callbacks(tb));
    (*tb).pane = Some(pane);
    (*tb).pane().set_footer(&(*tb).status);
    let list = (*tb).pane().list().upcast::<Widget>();
    let bar = (*tb).pane().search_bar().upcast::<Widget>();
    watch_focus(tb, &list);
    watch_focus(tb, &bar);
    // SAFETY (the closures): the tagbar lives until release disconnects them
    let id = bar.connect_visible_notify(move |bar| on_search_bar_visible(bar, &*tb));
    (*tb).handlers.push((bar.upcast(), id));
    set_data_full(&paned, TAGBAR_KEY, tb.cast(), Some(tagbar_free));
    let buffer = gtk4::TextBuffer::from_glib_none((*tab).buffer.ptr());
    let id = buffer.connect_mark_set(move |b, _, mark| on_mark_set(b, mark, tb));
    (*tb).handlers.push((buffer.clone().upcast(), id));
    let id = buffer.connect_local("changed", true, move |_| {
        on_buffer_changed(tb);
        None
    });
    (*tb).handlers.push((buffer.upcast(), id));
    update_visibility(tb);
    crate::gtk_glue::to_c(paned)
}

/// Stop following tab->buffer (the tab is closing)
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn editor_tagbar_release(tab: *mut EditorTab) {
    let tb = tagbar_of(tab);
    if tb.is_null() {
        return;
    }
    for (object, id) in std::mem::take(&mut (*tb).handlers) {
        object.disconnect(id);
    }
    if let Some(c) = &(*tb).cancellable {
        c.cancel();
    }
    clear_source(&mut (*tb).refresh_source);
    clear_source(&mut (*tb).cursor_source);
    editor_tagbar_set_vim(tab, null_mut(), null_mut());
    (*tb).pane().detach();
    (*tb).tab = null_mut();
    drop((*tab).ext.take::<TagbarSlot>());
}

/// The editor tabs of the other workspaces than the current one
unsafe fn other_workspaces(app: *mut AppData) -> impl Iterator<Item = *mut glib::GList> {
    let base = std::ptr::addr_of_mut!((*app).workspaces).cast::<VirtualLayout>();
    let (n, cur) = ((*app).num_workspaces.get(), (*app).current_ws.get());
    (0..n.max(0)).filter(move |&i| i != cur).map(move |i| (*base.add(i as usize)).editors)
}

unsafe fn update_tabs(tabs: *mut glib::GList, shown: bool) {
    let mut l = tabs;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        l = (*l).next;
        if t.is_null() || tagbar_of(t).is_null() {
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
pub unsafe fn editor_tagbar_set_shown(app: *mut AppData, shown: Gboolean) {
    if app.is_null() {
        return;
    }
    (*app).settings_update(|s| s.tagbar = shown);
    update_tabs((*app).editors, shown != 0);
    for tabs in other_workspaces(app) {
        update_tabs(tabs, shown != 0);
    }
}

unsafe fn place_tabs(tabs: *mut glib::GList) {
    let mut l = tabs;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && !tagbar_of(t).is_null() {
            (*tagbar_of(t)).pane().place();
        }
        l = (*l).next;
    }
}

/// Set the tagbar width (pixels, 0 = default) shared by the tabs and the
/// preview, and move the handles of the editor tabs to it (not saved)
///
/// # Safety
/// `app` is NULL or the application.
pub unsafe fn editor_tagbar_set_width(app: *mut AppData, width: c_int) {
    if app.is_null() || (*app).editor_tagbar_width.get() == width {
        return;
    }
    (*app).editor_tagbar_width.set(width);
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
pub unsafe fn editor_tagbar_toggle(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) {
    let tb = tagbar_of(tab);
    if app.is_null() || tb.is_null() {
        return;
    }
    let shown = (*tb).pane().shown();
    if !shown && !code_outline_supported(tab) {
        if let Some(message) = message {
            message(tab, &tr("No tagbar for this file type (code and Markdown files)"));
        }
        return;
    }
    (*tb).wanted = !shown; // this tab only: Preferences → Editor sets the others
    update_visibility(tb);
    if (*tb).wanted && (*tb).pane().shown() {
        (*tb).pane().focus();
    } else if !(*tab).view.ptr().is_null() {
        gtk::gtk_widget_grab_focus((*tab).view.ptr());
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
pub unsafe fn editor_tagbar_set_vim(tab: *mut EditorTab, statusline: *mut gtk::GtkWidget,
                                               commandline: *mut gtk::GtkWidget) {
    let tb = tagbar_of(tab);
    if tb.is_null() {
        return;
    }
    let statusline = (!statusline.is_null()).then(|| borrow_c(statusline).clone());
    let commandline = (!commandline.is_null()).then(|| borrow_c(commandline).clone());
    if let Some(old) = (*tb).vim_statusline.as_ref().filter(|w| Some(*w) != statusline.as_ref()) {
        old.remove_css_class("vim-statusline-inactive");
    }
    if let Some(old) = (*tb).vim_commandline.as_ref().filter(|w| Some(*w) != commandline.as_ref()) {
        old.set_visible(true);
    }
    let host = commandline.as_ref().and_then(|c| c.parent());
    (*tb).status.set_visible(statusline.is_some());
    (*tb).vim_statusline = statusline;
    (*tb).vim_commandline = commandline;
    (*tb).pane().set_search_host(host.and_downcast::<gtk4::Box>().as_ref());
    update_status(tb);
    update_active(&*tb);
}

/// The tagbar of tab, an opaque pointer (NULL: none), for the tests
pub fn editor_tagbar_ptr(tab: &EditorTab) -> *mut c_void {
    tab.ext.get::<TagbarSlot>().map_or(null_mut(), |s| s.0.get().cast())
}

/// tab forgets its tagbar without releasing it (the tab closed), for the
/// tests
pub fn editor_tagbar_forget(tab: &EditorTab) {
    drop(tab.ext.take::<TagbarSlot>());
}

/// Whether tab has a tagbar to show (a code or Markdown file)
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn editor_tagbar_available(tab: *mut EditorTab) -> Gboolean {
    (!tab.is_null() && !tagbar_of(tab).is_null() && code_outline_supported(tab)) as Gboolean
}

/// Whether the tagbar of tab is shown
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn editor_tagbar_shown(tab: *mut EditorTab) -> Gboolean {
    (!tab.is_null() && !tagbar_of(tab).is_null() && (*tagbar_of(tab)).pane().shown()) as Gboolean
}

/// The list of the tagbar of tab, to focus (Alt+Left / Alt+Right), or NULL
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn editor_tagbar_list(tab: *mut EditorTab) -> *mut gtk::GtkWidget {
    if editor_tagbar_shown(tab) != 0 {
        // held by the pane
        (*tagbar_of(tab)).pane().list().upcast_ref::<Widget>().as_ptr()
    } else {
        null_mut()
    }
}

// --- States ---

/// EditorTagbarStates: the tagbar of every editor tab, shown or hidden,
/// and the preference
pub struct EditorTagbarStates {
    panes: Vec<(WeakRef<Widget>, bool)>, // the tabs' GtkPaned (they hold the Tagbar), wanted
    last: Gboolean,                      // settings.tagbar
}

unsafe fn take_tabs(st: &mut EditorTagbarStates, tabs: *mut glib::GList) {
    let mut l = tabs;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        l = (*l).next;
        if t.is_null() || tagbar_of(t).is_null() {
            continue;
        }
        let tb = tagbar_of(t);
        if let Some(paned) = (*tb).pane().widget() {
            st.panes.push((paned.upcast::<Widget>().downgrade(), (*tb).wanted));
        }
    }
}

/// # Safety
/// `app` is the application.
pub unsafe fn editor_tagbar_states_take(app: *mut AppData) -> *mut EditorTagbarStates {
    let mut st = Box::new(EditorTagbarStates { panes: Vec::new(), last: (*app).settings.get().tagbar });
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
pub unsafe fn editor_tagbar_states_restore(app: *mut AppData, st: *const EditorTagbarStates) {
    if app.is_null() || st.is_null() {
        return;
    }
    let st = &*st;
    (*app).settings_update(|s| s.tagbar = st.last);
    for (pane, wanted) in &st.panes {
        let Some(pane) = pane.upgrade() else { continue }; // closed meanwhile
        let tb = get_data_ptr(&pane, TAGBAR_KEY) as T;
        if !tb.is_null() && !(*tb).tab.is_null() {
            (*tb).wanted = *wanted;
            update_visibility(tb);
        }
    }
}

/// TRUE when the tagbar preference and every still-live tab's tagbar state
/// match
///
/// # Safety
/// `a` and `b` are NULL or from editor_tagbar_states_take().
pub unsafe fn editor_tagbar_states_same(a: *const EditorTagbarStates, b: *const EditorTagbarStates) -> Gboolean {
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
    let mut map: Vec<(Widget, bool)> = Vec::new();
    for (pane, wanted) in &a.panes {
        if let Some(pane) = pane.upgrade() {
            match map.iter_mut().find(|(p, _)| *p == pane) {
                Some(e) => e.1 = *wanted,
                None => map.push((pane, *wanted)),
            }
        }
    }
    let differs = b.panes.iter().any(|(pane, wanted)| {
        pane.upgrade().is_some_and(|pane| map.iter().any(|(p, prev)| *p == pane && prev != wanted))
    });
    (!differs) as Gboolean
}

/// # Safety
/// `st` is NULL or from editor_tagbar_states_take().
pub unsafe fn editor_tagbar_states_free(st: *mut EditorTagbarStates) {
    if st.is_null() {
        return;
    }
    drop(Box::from_raw(st));
}
