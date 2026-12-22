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
use crate::core::app_types::{app_static, App, AppData, EditorTab, Tab};
use crate::editor::editor_defs::{tab_path, EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use crate::gettext::tr;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::gtk_glue::borrow_c;
use crate::widgets::focus_route;
use crate::widgets::outline_pane::{OutlinePane, OutlinePaneCallbacks};
use gtk4::ffi as gtk;
use gtk4::glib::{SignalHandlerId, SourceId, WeakRef};
use gtk4::prelude::*;
use gtk4::{gio, Widget};
use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::{c_int, c_void};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};
use std::time::Duration;

const REFRESH_DELAY: Duration = Duration::from_millis(600); // pause in the edits before the outline is read again
const CURSOR_DELAY: Duration = Duration::from_millis(80); // cursor moves are followed after this pause
const TAGBAR_KEY: &str = "editor-tagbar";

use crate::explorer::nav_keys::{NAV_STYLE_EMACS, NAV_STYLE_NOTEPAD, NAV_STYLE_VIM};

/// The tagbar of a tab: an Rc held by its GtkPaned (data TAGBAR_KEY, which
/// owns it) and by the tab (its Ext, editor_tagbar_wrap() to
/// editor_tagbar_release()); the callbacks of its pane and its handlers
/// hold it weakly
struct Tagbar {
    app: App,
    tab: RefCell<Weak<EditorTab>>, // gone once released
    pane: OnceCell<OutlinePane>,   // set right after the tagbar is made
    cancellable: RefCell<Option<gio::Cancellable>>,
    refresh_source: RefCell<Option<SourceId>>,
    cursor_source: RefCell<Option<SourceId>>,
    stale: Cell<bool>,  // the buffer changed while the tagbar was hidden
    wanted: Cell<bool>, // shown in this tab (when the file has an outline)
    status: gtk4::Box,  // Vim mode: the tagbar window's status line
    status_order: gtk4::Label, // "Name" (grouped by kind) or "Order" (file order)
    status_file: gtk4::Label,
    vim_statusline: RefCell<Option<Widget>>,  // Vim mode: the view's status line, else None
    vim_commandline: RefCell<Option<Widget>>, // Vim mode: the command line, else None
    focused: Cell<bool>,                      // the focus is in the list or its search bar
    focus: RefCell<Vec<gtk4::EventControllerFocus>>, // of the list and its search bar
    handlers: RefCell<Vec<(gtk4::glib::Object, SignalHandlerId)>>, // disconnected on release
}

impl Tagbar {
    fn pane(&self) -> &OutlinePane {
        self.pane.get().expect("the pane is set in editor_tagbar_wrap()")
    }

    /// The tab (None once released or closed)
    fn tab(&self) -> Option<Tab> {
        self.tab.borrow().upgrade()
    }
}

impl Drop for Tagbar {
    fn drop(&mut self) {
        if let Some(c) = self.cancellable.take() {
            c.cancel();
        }
        clear_source(&self.refresh_source);
        clear_source(&self.cursor_source);
    }
}

/// The tagbar of a tab, in its Ext (editor_tagbar_wrap() to
/// editor_tagbar_release()); the paned owns it too
#[derive(Default)]
struct TagbarSlot(RefCell<Option<Rc<Tagbar>>>);

/// The tagbar of tab, None for none
fn tagbar_in(tab: &EditorTab) -> Option<Rc<Tagbar>> {
    tab.ext.get::<TagbarSlot>().and_then(|s| s.0.borrow().clone())
}

/// The tagbar of tab, None for none (tab NULL or an editor tab)
unsafe fn tagbar_of(tab: *mut EditorTab) -> Option<Rc<Tagbar>> {
    tab.as_ref().and_then(tagbar_in)
}

fn clear_source(id: &RefCell<Option<SourceId>>) {
    let id = id.take();
    if let Some(id) = id {
        id.remove();
    }
}

fn tagbar_wanted(tb: &Tagbar) -> bool {
    tb.tab().is_some_and(|t| tb.wanted.get() && code_outline_supported(EditorTab::as_raw(&t)))
}

// --- Pane callbacks ---

fn cursor_line(tb: &Tagbar) -> c_int {
    let Some(tab) = tb.tab() else { return -1 };
    let Some(buffer) = tab.buffer.get() else { return -1 };
    let mark = match tab.view_insert.get() {
        Some(mark) if tab.view_passive.get() => mark,
        _ => buffer.get_insert(),
    };
    buffer.iter_at_mark(&mark).line()
}

fn go_to(tb: &Tagbar, entry: &CodeOutlineEntry) {
    let Some(tab) = tb.tab() else { return };
    let raw = EditorTab::as_raw(&tab);
    let dest = if tab.path.with(|p| p.is_some_and(|p| !p.is_empty())) {
        code_nav_jump(tb.app.as_raw(), raw, &tab_path(raw).unwrap_or_default(), entry.line, entry.column)
    } else {
        if let Some(buffer) = tab.buffer.get() {
            // A column off the line goes to the line's end, a line off the buffer to its end
            let at = buffer.iter_at_line_index(entry.line, entry.column).unwrap_or_else(|| {
                let mut at = buffer.iter_at_line(entry.line).unwrap_or_else(|| buffer.end_iter());
                if !at.ends_line() {
                    at.forward_to_line_end();
                }
                at
            });
            buffer.place_cursor(&at);
        }
        editor_center_cursor(raw);
        raw
    };
    let dest = if dest == raw { Some(tab.clone()) } else { tb.app.tab_of(dest) };
    if let Some(view) = dest.and_then(|d| d.view.get()) {
        view.grab_focus();
    }
}

fn escape(tb: &Tagbar) {
    if let Some(view) = tb.tab().and_then(|t| t.view.get()) {
        view.grab_focus();
    }
}

fn close_tagbar(tb: &Tagbar) {
    if let Some(tab) = tb.tab() {
        toggle(tb.app, &tab, None);
    }
}

/// The navigation keys of the tab's mode
fn nav_style(tb: &Tagbar) -> c_int {
    let mode = tb.tab().map_or(EDITOR_MODE_NOTEPAD, |t| t.mode.get());
    if mode == EDITOR_MODE_VIM {
        return NAV_STYLE_VIM;
    }
    if mode == EDITOR_MODE_EMACS || mode == EDITOR_MODE_ORGMODE {
        return NAV_STYLE_EMACS;
    }
    NAV_STYLE_NOTEPAD
}

fn panel_action(tb: &Tagbar, action: c_int) {
    let list = tb.pane().list().upcast::<Widget>();
    focus_route::panel_action(tb.app.as_raw(), Some(&list), action);
}

/// The status line of Vim's Tagbar window (airline style): "Tagbar", the
/// sort ("Name" or "Order"), the file
fn update_status(tb: &Tagbar) {
    let Some(tab) = tb.tab() else { return };
    if !tb.status.get_visible() {
        return;
    }
    tb.status_order.set_text(if tb.pane().grouped() { "Name" } else { "Order" });
    let name = tab.name.get();
    tb.status_file.set_text(&name.map_or("[No Name]".into(), |n| String::from_utf8_lossy(&n).into_owned()));
}

/// As airline does, the status line of the window without the focus is
/// grey: the tagbar's or the view's, by where the focus is
fn update_active(tb: &Tagbar) {
    let inactive = "vim-statusline-inactive";
    if tb.focused.get() {
        tb.status.remove_css_class(inactive);
    } else {
        tb.status.add_css_class(inactive);
    }
    let line = tb.vim_statusline.borrow().clone();
    let Some(line) = line else { return };
    if tb.focused.get() {
        line.add_css_class(inactive);
    } else {
        line.remove_css_class(inactive);
    }
}

fn on_focus_changed(tb: &Tagbar) {
    let focused = tb.focus.borrow().iter().any(|c| c.contains_focus());
    if focused == tb.focused.get() {
        return;
    }
    tb.focused.set(focused);
    update_active(tb);
}

fn watch_focus(tb: &Rc<Tagbar>, widget: &Widget) {
    let c = gtk4::EventControllerFocus::new();
    let weak = Rc::downgrade(tb);
    let id = c.connect_contains_focus_notify(move |_| {
        if let Some(tb) = weak.upgrade() {
            on_focus_changed(&tb);
        }
    });
    tb.handlers.borrow_mut().push((c.clone().upcast(), id));
    widget.add_controller(c.clone());
    tb.focus.borrow_mut().push(c);
}

/// In the Vim command line, the search bar takes the place of the command
/// line while it is shown
fn on_search_bar_visible(bar: &Widget, tb: &Tagbar) {
    let line = tb.vim_commandline.borrow().clone();
    if let Some(line) = line {
        line.set_visible(!bar.get_visible());
    }
}

/// The pane's callbacks on tb (they hold it weakly: the pane's widget owns
/// the tagbar)
fn callbacks(tb: &Rc<Tagbar>) -> OutlinePaneCallbacks {
    let weak = Rc::downgrade(tb);
    let w = weak.clone();
    let go = Box::new(move |e: &CodeOutlineEntry| {
        if let Some(tb) = w.upgrade() {
            go_to(&tb, e);
        }
    });
    let w = weak.clone();
    let line = Box::new(move || w.upgrade().map_or(-1, |tb| cursor_line(&tb)));
    let w = weak.clone();
    let esc = Box::new(move || {
        if let Some(tb) = w.upgrade() {
            escape(&tb);
        }
    });
    let w = weak.clone();
    let close = Box::new(move || {
        if let Some(tb) = w.upgrade() {
            close_tagbar(&tb);
        }
    });
    let w = weak.clone();
    let style = Box::new(move || w.upgrade().map_or(NAV_STYLE_NOTEPAD, |tb| nav_style(&tb)));
    let w = weak.clone();
    let action = Box::new(move |action| {
        if let Some(tb) = w.upgrade() {
            panel_action(&tb, action);
        }
    });
    let sort = Box::new(move || {
        if let Some(tb) = weak.upgrade() {
            update_status(&tb);
        }
    });
    OutlinePaneCallbacks {
        go_to: Some(go),
        cursor_line: Some(line),
        escape: Some(esc),
        close: Some(close),
        nav_style: Some(style),
        panel_action: Some(action),
        sort_changed: Some(sort),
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

fn on_cursor_timeout(tb: &Tagbar) {
    tb.cursor_source.take(); // the source ends with this call
    if !tb.pane().has_focus() {
        tb.pane().follow_cursor();
    }
}

fn on_mark_set(buffer: &gtk4::TextBuffer, mark: &gtk4::TextMark, tb: &Rc<Tagbar>) {
    if *mark != buffer.get_insert() || !tb.pane().shown() {
        return;
    }
    if tb.cursor_source.borrow().is_none() {
        let weak = Rc::downgrade(tb);
        let id = gtk4::glib::timeout_add_local_once(CURSOR_DELAY, move || {
            if let Some(tb) = weak.upgrade() {
                on_cursor_timeout(&tb);
            }
        });
        *tb.cursor_source.borrow_mut() = Some(id);
    }
}

fn refresh_now(tb: &Rc<Tagbar>) {
    clear_source(&tb.refresh_source);
    let Some(tab) = tb.tab() else { return };
    tb.stale.set(false);
    let old = tb.cancellable.take();
    if let Some(c) = old {
        c.cancel();
    }
    let cancellable = gio::Cancellable::new();
    *tb.cancellable.borrow_mut() = Some(cancellable.clone());
    let weak = Rc::downgrade(tb);
    let on_outline = move |entries: &Rc<Vec<CodeOutlineEntry>>, source: &std::ffi::CStr| {
        let Some(tb) = weak.upgrade() else { return };
        tb.pane().set_entries(entries.clone(), source == c"Markdown headings", Some(&source.to_string_lossy()));
        update_status(&tb); // headings are in file order; the file may have a new name
    };
    code_outline_collect(tb.app.as_raw(), EditorTab::as_raw(&tab), Some(&cancellable), Box::new(on_outline));
}

fn update_visibility(tb: &Rc<Tagbar>) {
    let show = tagbar_wanted(tb);
    if show == tb.pane().shown() {
        return;
    }
    tb.pane().set_shown(show);
    if show && (!tb.pane().has_entries() || tb.stale.get()) {
        refresh_now(tb);
    }
}

fn on_buffer_changed(tb: &Rc<Tagbar>) {
    if !tb.pane().shown() {
        // Saved under another name, the file may now have an outline
        tb.stale.set(true);
        update_visibility(tb);
        return;
    }
    clear_source(&tb.refresh_source);
    let weak = Rc::downgrade(tb);
    let id = gtk4::glib::timeout_add_local_once(REFRESH_DELAY, move || {
        if let Some(tb) = weak.upgrade() {
            tb.refresh_source.take(); // the source ends with this call
            refresh_now(&tb);
        }
    });
    *tb.refresh_source.borrow_mut() = Some(id);
}

// --- Public ---

/// Put content (the view and its minimap) and the tagbar of tab side by
/// side; returns the GtkPaned to add to the tab's container
///
/// # Safety
/// `app` is the application, `tab` an editor tab with a buffer, `content` a widget.
pub unsafe fn editor_tagbar_wrap(app: *mut AppData, tab: *mut EditorTab, content: *mut gtk::GtkWidget)
                                            -> *mut gtk::GtkWidget {
    let app = app_static(app);
    let tab = EditorTab::from_raw(tab).expect("a tab to wrap");
    let (status, status_order, status_file) = status_new();
    let tb = Rc::new(Tagbar {
        app,
        tab: RefCell::new(Rc::downgrade(&tab)),
        pane: OnceCell::new(),
        cancellable: RefCell::new(None),
        refresh_source: RefCell::new(None),
        cursor_source: RefCell::new(None),
        stale: Cell::new(false),
        wanted: Cell::new(app.settings.get().tagbar != 0), // new tabs follow Preferences → Editor
        status,
        status_order,
        status_file,
        vim_statusline: RefCell::new(None),
        vim_commandline: RefCell::new(None),
        focused: Cell::new(false),
        focus: RefCell::new(Vec::new()),
        handlers: RefCell::new(Vec::new()),
    });
    *tab.ext.get_or_init::<TagbarSlot>().0.borrow_mut() = Some(tb.clone());
    let (pane, paned) = OutlinePane::new(&*borrow_c(content), move || app.editor_tagbar_width.get(),
                                         move |w| app.editor_tagbar_width.set(w),
                                         &tr("Reading the symbols…").to_string_lossy(), callbacks(&tb));
    tb.pane.set(pane).ok().expect("the pane is set once");
    tb.pane().set_footer(&tb.status);
    let list = tb.pane().list().upcast::<Widget>();
    let bar = tb.pane().search_bar().upcast::<Widget>();
    watch_focus(&tb, &list);
    watch_focus(&tb, &bar);
    let weak = Rc::downgrade(&tb);
    let id = bar.connect_visible_notify(move |bar| {
        if let Some(tb) = weak.upgrade() {
            on_search_bar_visible(bar, &tb);
        }
    });
    tb.handlers.borrow_mut().push((bar.upcast(), id));
    // SAFETY: TAGBAR_KEY holds an Rc<Tagbar>, read by tagbar_of_pane() only
    paned.set_data(TAGBAR_KEY, tb.clone());
    let buffer = tab.buffer.get().expect("a tab with a buffer");
    let weak = Rc::downgrade(&tb);
    let id = buffer.connect_mark_set(move |b, _, mark| {
        if let Some(tb) = weak.upgrade() {
            on_mark_set(b, mark, &tb);
        }
    });
    tb.handlers.borrow_mut().push((buffer.clone().upcast(), id));
    let weak = Rc::downgrade(&tb);
    let id = buffer.connect_local("changed", true, move |_| {
        if let Some(tb) = weak.upgrade() {
            on_buffer_changed(&tb);
        }
        None
    });
    tb.handlers.borrow_mut().push((buffer.upcast(), id));
    update_visibility(&tb);
    crate::gtk_glue::to_c(paned)
}

/// The tagbar of a pane made by editor_tagbar_wrap()
fn tagbar_of_pane(pane: &Widget) -> Option<Rc<Tagbar>> {
    // SAFETY: TAGBAR_KEY holds an Rc<Tagbar> (editor_tagbar_wrap())
    unsafe { pane.data::<Rc<Tagbar>>(TAGBAR_KEY).map(|t| t.as_ref().clone()) }
}

/// Stop following tab->buffer (the tab is closing)
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn editor_tagbar_release(tab: *mut EditorTab) {
    let Some(tb) = tagbar_of(tab) else { return };
    let handlers = tb.handlers.take();
    for (object, id) in handlers {
        object.disconnect(id);
    }
    let cancellable = tb.cancellable.borrow().clone();
    if let Some(c) = cancellable {
        c.cancel();
    }
    clear_source(&tb.refresh_source);
    clear_source(&tb.cursor_source);
    set_vim(&tb, None, None);
    tb.pane().detach();
    *tb.tab.borrow_mut() = Weak::new();
    drop((*tab).ext.take::<TagbarSlot>());
}

/// The editor tabs of the other workspaces than the current one
fn other_workspaces(app: App) -> Vec<Vec<Tab>> {
    let (n, cur) = (app.num_workspaces.get(), app.current_ws.get());
    (0..n.max(0)).filter(|&i| i != cur).map(|i| app.workspaces[i as usize].editors.borrow().clone()).collect()
}

fn update_tabs(tabs: &[Tab], shown: bool) {
    for t in tabs {
        if let Some(tb) = tagbar_in(t) {
            tb.wanted.set(shown);
            update_visibility(&tb);
        }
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
    let app = app_static(app);
    app.settings_update(|s| s.tagbar = shown);
    let tabs = app.editors.borrow().clone();
    update_tabs(&tabs, shown != 0);
    for tabs in other_workspaces(app) {
        update_tabs(&tabs, shown != 0);
    }
}

fn place_tabs(tabs: &[Tab]) {
    for t in tabs {
        if let Some(tb) = tagbar_in(t) {
            tb.pane().place();
        }
    }
}

/// Set the tagbar width (pixels, 0 = default) shared by the tabs and the
/// preview, and move the handles of the editor tabs to it (not saved)
///
/// # Safety
/// `app` is NULL or the application.
pub unsafe fn editor_tagbar_set_width(app: *mut AppData, width: c_int) {
    if app.is_null() || app_static(app).editor_tagbar_width.get() == width {
        return;
    }
    let app = app_static(app);
    app.editor_tagbar_width.set(width);
    let tabs = app.editors.borrow().clone();
    place_tabs(&tabs);
    for tabs in other_workspaces(app) {
        place_tabs(&tabs);
    }
}

/// editor_tagbar_toggle() on a tab
fn toggle(app: App, tab: &Tab, message: CodeNavMessageFunc) {
    let Some(tb) = tagbar_in(tab) else { return };
    let raw = EditorTab::as_raw(tab);
    let shown = tb.pane().shown();
    if !shown && !code_outline_supported(raw) {
        if let Some(message) = message {
            message(raw, &tr("No tagbar for this file type (code and Markdown files)"));
        }
        return;
    }
    tb.wanted.set(!shown); // this tab only: Preferences → Editor sets the others
    update_visibility(&tb);
    if tb.wanted.get() && tb.pane().shown() {
        tb.pane().focus();
    } else if let Some(view) = tab.view.get() {
        view.grab_focus();
    }
    app_emit(app.as_raw(), APP_EVENT_LAYOUT_CHANGED);
}

/// Show the tagbar of tab, the focus in it, or hide it, the focus back in
/// the view; the other tabs and the tabs opened next keep the preference
/// (not saved). A message (through message) when tab has no outline.
///
/// # Safety
/// `app` is NULL or the application, `tab` NULL or one of its tabs.
pub unsafe fn editor_tagbar_toggle(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) {
    if app.is_null() || tagbar_of(tab).is_none() {
        return;
    }
    let app = app_static(app);
    if let Some(tab) = EditorTab::from_raw(tab) {
        toggle(app, &tab, message);
    }
}

/// editor_tagbar_set_vim() on a tagbar
fn set_vim(tb: &Rc<Tagbar>, statusline: Option<Widget>, commandline: Option<Widget>) {
    let old = tb.vim_statusline.borrow().clone();
    if let Some(old) = old.filter(|w| Some(w) != statusline.as_ref()) {
        old.remove_css_class("vim-statusline-inactive");
    }
    let old = tb.vim_commandline.borrow().clone();
    if let Some(old) = old.filter(|w| Some(w) != commandline.as_ref()) {
        old.set_visible(true);
    }
    let host = commandline.as_ref().and_then(|c| c.parent());
    tb.status.set_visible(statusline.is_some());
    *tb.vim_statusline.borrow_mut() = statusline;
    *tb.vim_commandline.borrow_mut() = commandline;
    tb.pane().set_search_host(host.and_downcast::<gtk4::Box>().as_ref());
    update_status(tb);
    update_active(tb);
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
    let Some(tb) = tagbar_of(tab) else { return };
    let statusline = (!statusline.is_null()).then(|| borrow_c(statusline).clone());
    let commandline = (!commandline.is_null()).then(|| borrow_c(commandline).clone());
    set_vim(&tb, statusline, commandline);
}

/// The tagbar of tab, an opaque pointer (NULL: none), for the tests
pub fn editor_tagbar_ptr(tab: &EditorTab) -> *mut c_void {
    tagbar_in(tab).map_or(null_mut(), |tb| Rc::as_ptr(&tb).cast_mut().cast())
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
    (!tab.is_null() && tagbar_of(tab).is_some() && code_outline_supported(tab)) as Gboolean
}

/// Whether the tagbar of tab is shown
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn editor_tagbar_shown(tab: *mut EditorTab) -> Gboolean {
    tagbar_of(tab).is_some_and(|tb| tb.pane().shown()) as Gboolean
}

/// The list of the tagbar of tab, to focus (Alt+Left / Alt+Right), or NULL
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn editor_tagbar_list(tab: *mut EditorTab) -> *mut gtk::GtkWidget {
    match tagbar_of(tab).filter(|tb| tb.pane().shown()) {
        // held by the pane
        Some(tb) => tb.pane().list().upcast_ref::<Widget>().as_ptr(),
        None => null_mut(),
    }
}

// --- States ---

/// EditorTagbarStates: the tagbar of every editor tab, shown or hidden,
/// and the preference
pub struct EditorTagbarStates {
    panes: Vec<(WeakRef<Widget>, bool)>, // the tabs' GtkPaned (they hold the Tagbar), wanted
    last: Gboolean,                      // settings.tagbar
}

fn take_tabs(st: &mut EditorTagbarStates, tabs: &[Tab]) {
    for t in tabs {
        let Some(tb) = tagbar_in(t) else { continue };
        if let Some(paned) = tb.pane().widget() {
            st.panes.push((paned.upcast::<Widget>().downgrade(), tb.wanted.get()));
        }
    }
}

/// # Safety
/// `app` is the application.
pub unsafe fn editor_tagbar_states_take(app: *mut AppData) -> *mut EditorTagbarStates {
    let app = app_static(app);
    let mut st = Box::new(EditorTagbarStates { panes: Vec::new(), last: app.settings.get().tagbar });
    let tabs = app.editors.borrow().clone();
    take_tabs(&mut st, &tabs);
    for tabs in other_workspaces(app) {
        take_tabs(&mut st, &tabs);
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
    app_static(app).settings_update(|s| s.tagbar = st.last);
    for (pane, wanted) in &st.panes {
        let Some(pane) = pane.upgrade() else { continue }; // closed meanwhile
        if let Some(tb) = tagbar_of_pane(&pane).filter(|tb| tb.tab().is_some()) {
            tb.wanted.set(*wanted);
            update_visibility(&tb);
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
