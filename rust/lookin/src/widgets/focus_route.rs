//! Keyboard focus routing (widgets/focus_route.rs): which panel or page
//! owns the focus, tab switching that lands the focus in the new page, the
//! panes focused last (to give the focus back when one closes), Escape in
//! the Preview page back to where the focus came from, and the navigation
//! keys of the global mode in list pages and their filter fields.
//!
//! Written on the C API of GTK, as the C was: the marks, the history and
//! the filter field are object data that C callers set and read too.

use crate::core::app_events::{app_emit, app_layout_held, APP_EVENT_CLOSE_TAB, APP_EVENT_FOCUS_NEXT_PANEL,
                              APP_EVENT_FOCUS_PREV_PANEL};
use crate::core::app_types::{AppData, EditorTab};
use crate::explorer::nav_keys::{self, nav_keys_lookup};
use crate::widgets::panels::app_nav_style;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const NAV_MARK: &CStr = c"lookin-nav-keys";
const FOCUS_MARK: &CStr = c"lookin-focus-target";
const EDITOR_TABS_GROUP: &CStr = c"editor-tabs";
/// Group name of the terminal notebooks (their tabs move between them only)
pub const TERM_TABS_GROUP: &CStr = c"term-tabs";
const HISTORY_KEY: &CStr = c"lookin-focus-history";
const HOLD_KEY: &CStr = c"lookin-focus-hold";
const BACK_KEY: &CStr = c"lookin-focus-back";
const LIST_SEARCH_KEY: &CStr = c"lookin-list-search";
const HISTORY_LEN: usize = 8;

/// FocusArea
pub const FOCUS_AREA_NONE: c_int = 0;
pub const FOCUS_AREA_EXPLORER: c_int = 1;
pub const FOCUS_AREA_PREVIEW: c_int = 2;
pub const FOCUS_AREA_PAGE: c_int = 3;
pub const FOCUS_AREA_EDITOR: c_int = 4;

use crate::explorer::nav_keys::NAV_STYLE_EMACS;

/// FocusInfo
#[repr(C)]
pub struct FocusInfo {
    pub area: c_int,
    pub focus: *mut Widget,
    pub notebook: *mut gtk::GtkNotebook,
    pub page: *mut Widget,
    pub tab: *mut EditorTab,
    pub nav_keys: Gboolean,
}

/// G_TYPE_CHECK_INSTANCE_TYPE
unsafe fn is_a(w: *mut Widget, t: glib::GType) -> bool {
    !w.is_null() && gobject::g_type_check_instance_is_a(w.cast(), t) != 0
}

unsafe fn is_notebook(w: *mut Widget) -> bool {
    is_a(w, gtk::gtk_notebook_get_type())
}

unsafe fn is_list(w: *mut Widget) -> bool {
    is_a(w, gtk::gtk_list_view_get_type()) || is_a(w, gtk::gtk_column_view_get_type())
}

unsafe fn data(o: *mut c_void, key: &CStr) -> *mut c_void {
    gobject::g_object_get_data(o.cast(), key.as_ptr())
}

#[cfg(have_vte)]
extern "C" {
    fn vte_terminal_get_type() -> glib::GType;
}

/// A terminal, also when dragged into an editor notebook
unsafe fn is_terminal(w: *mut Widget) -> bool {
    #[cfg(have_vte)]
    {
        is_a(w, vte_terminal_get_type())
    }
    #[cfg(not(have_vte))]
    {
        let _ = w;
        false
    }
}

unsafe fn is_terminal_notebook(w: *mut Widget) -> bool {
    if !is_notebook(w) {
        return false;
    }
    let group = gtk::gtk_notebook_get_group_name(w.cast());
    !group.is_null() && CStr::from_ptr(group) == TERM_TABS_GROUP
}

/// The widget takes the navigation keys of the global mode
///
/// # Safety
/// `widget` is NULL or a widget.
pub unsafe extern "C" fn focus_route_mark_nav(widget: *mut Widget) {
    if !widget.is_null() {
        gobject::g_object_set_data(widget.cast(), NAV_MARK.as_ptr(), 1usize as *mut c_void);
    }
}

/// The widget gets the focus when its page is focused
///
/// # Safety
/// `widget` is NULL or a widget.
pub unsafe extern "C" fn focus_route_mark_focus(widget: *mut Widget) {
    if !widget.is_null() {
        gobject::g_object_set_data(widget.cast(), FOCUS_MARK.as_ptr(), 1usize as *mut c_void);
    }
}

/// focus_route_mark_focus() of a gtk4-rs widget
pub fn focus_route_mark_focus_on(widget: &gtk4::Widget) {
    // SAFETY: a live widget
    unsafe { focus_route_mark_focus(gtk4::glib::translate::ToGlibPtr::<*mut gtk::GtkWidget>::to_glib_none(widget).0) }
}

/// focus_route_mark_nav() of a gtk4-rs widget
pub fn focus_route_mark_nav_on(widget: &gtk4::Widget) {
    // SAFETY: a live widget
    unsafe { focus_route_mark_nav(gtk4::glib::translate::ToGlibPtr::<*mut gtk::GtkWidget>::to_glib_none(widget).0) }
}

/// The editor tab shown in page, or NULL
///
/// # Safety
/// `app` is NULL or the application's state.
pub unsafe extern "C" fn focus_route_page_tab(app: *mut AppData, page: *mut Widget) -> *mut EditorTab {
    if app.is_null() || page.is_null() {
        return null_mut();
    }
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && (*t).container == page {
            return t;
        }
        l = (*l).next;
    }
    null_mut()
}

unsafe fn classify_page(app: *mut AppData, info: *mut FocusInfo, nb: *mut gtk::GtkNotebook, page: *mut Widget) {
    (*info).notebook = nb;
    (*info).page = page;
    if page.is_null() {
        return;
    }
    (*info).tab = focus_route_page_tab(app, page);
    (*info).area = if !(*info).tab.is_null() {
        FOCUS_AREA_EDITOR
    } else if !(*app).text_view.is_null() && gtk::gtk_widget_is_ancestor((*app).text_view, page) != 0 {
        FOCUS_AREA_PREVIEW
    } else {
        FOCUS_AREA_PAGE
    };
}

/// page is a page of a notebook (GTK puts pages in an internal box)
unsafe fn notebook_of_page(page: *mut Widget) -> *mut gtk::GtkNotebook {
    let parent = gtk::gtk_widget_get_parent(page);
    let nb = if parent.is_null() { null_mut() } else { gtk::gtk_widget_get_ancestor(parent, gtk::gtk_notebook_get_type()) };
    if !nb.is_null() && gtk::gtk_notebook_page_num(nb.cast(), page) >= 0 {
        nb.cast()
    } else {
        null_mut()
    }
}

unsafe fn current_page(nb: *mut gtk::GtkNotebook) -> *mut Widget {
    let cur = gtk::gtk_notebook_get_current_page(nb);
    if cur >= 0 {
        gtk::gtk_notebook_get_nth_page(nb, cur)
    } else {
        null_mut()
    }
}

unsafe fn window_focus(app: *mut AppData) -> *mut Widget {
    if (*app).window.is_null() {
        null_mut()
    } else {
        gtk::gtk_window_get_focus((*app).window)
    }
}

/// Where the focus is; a focused notebook (its tab bar) counts as its
/// current page
///
/// # Safety
/// `app` is NULL or the application's state; `info` writable.
pub unsafe extern "C" fn focus_route_get(app: *mut AppData, info: *mut FocusInfo) {
    std::ptr::write_bytes(info, 0, 1);
    if app.is_null() || (*app).window.is_null() {
        return;
    }
    let focus = gtk::gtk_window_get_focus((*app).window);
    (*info).focus = focus;
    let mut w = focus;
    while !w.is_null() {
        if !data(w.cast(), NAV_MARK).is_null() {
            (*info).nav_keys = TRUE;
        }
        if !(*app).tree_view.is_null() && w == (*app).tree_view {
            (*info).area = FOCUS_AREA_EXPLORER;
            return;
        }
        if is_terminal_notebook(w) {
            (*info).nav_keys = FALSE; // a terminal pane: not one of the areas above
            return;
        }
        if is_notebook(w) {
            // Tab bar (the notebook itself or a tab label): its current page
            classify_page(app, info, w.cast(), current_page(w.cast()));
            (*info).nav_keys = FALSE;
            return;
        }
        let nb = notebook_of_page(w);
        if !nb.is_null() && (is_terminal_notebook(nb.cast()) || is_terminal(w)) {
            (*info).nav_keys = FALSE;
            return;
        }
        if !nb.is_null() {
            classify_page(app, info, nb, w);
            return;
        }
        w = gtk::gtk_widget_get_parent(w);
    }
    (*info).nav_keys = FALSE; // a marked widget outside the panels above
}

/// First widget marked with focus_route_mark_nav() or _mark_focus() under w
unsafe fn find_marked(w: *mut Widget) -> *mut Widget {
    if !data(w.cast(), NAV_MARK).is_null() || !data(w.cast(), FOCUS_MARK).is_null() {
        return w;
    }
    if is_list(w) || is_a(w, gtk::gtk_text_view_get_type()) {
        return null_mut();
    }
    let mut c = gtk::gtk_widget_get_first_child(w);
    while !c.is_null() {
        // Not the hidden pages of a GtkStack (the views of the Git tab)
        if gtk::gtk_widget_get_visible(c) != 0 && gtk::gtk_widget_get_child_visible(c) != 0 {
            let found = find_marked(c);
            if !found.is_null() {
                return found;
            }
        }
        c = gtk::gtk_widget_get_next_sibling(c);
    }
    null_mut()
}

/// The selection model of a GtkColumnView or GtkListView (else NULL)
unsafe fn list_model(list: *mut Widget) -> *mut gtk::GtkSelectionModel {
    if is_a(list, gtk::gtk_column_view_get_type()) {
        gtk::gtk_column_view_get_model(list.cast())
    } else if is_a(list, gtk::gtk_list_view_get_type()) {
        gtk::gtk_list_view_get_model(list.cast())
    } else {
        null_mut()
    }
}

unsafe fn is_single(sel: *mut gtk::GtkSelectionModel) -> bool {
    !sel.is_null() && gobject::g_type_check_instance_is_a(sel.cast(), gtk::gtk_single_selection_get_type()) != 0
}

unsafe fn root_focus(w: *mut Widget) -> *mut Widget {
    let root = gtk::gtk_widget_get_root(w);
    if root.is_null() {
        null_mut()
    } else {
        gtk::gtk_root_get_focus(root)
    }
}

unsafe fn inside(focus: *mut Widget, w: *mut Widget) -> bool {
    !focus.is_null() && (focus == w || gtk::gtk_widget_is_ancestor(focus, w) != 0)
}

/// Focus a GtkColumnView or GtkListView, on its selected row. The page's
/// first focusable widget may be a filter field above the list.
unsafe fn focus_list(list: *mut Widget) -> bool {
    let sel = list_model(list);
    let pos = if is_single(sel) { gtk::gtk_single_selection_get_selected(sel.cast()) } else { gtk::GTK_INVALID_LIST_POSITION };
    // The list's focus row (scroll_to does not take the keyboard focus from
    // another widget: grab_focus() then does, on that row)
    if pos != gtk::GTK_INVALID_LIST_POSITION && pos < gtk4::gio::ffi::g_list_model_get_n_items(sel.cast()) {
        if is_a(list, gtk::gtk_column_view_get_type()) {
            gtk::gtk_column_view_scroll_to(list.cast(), pos, null_mut(), gtk::GTK_LIST_SCROLL_FOCUS, null_mut());
        } else {
            gtk::gtk_list_view_scroll_to(list.cast(), pos, gtk::GTK_LIST_SCROLL_FOCUS, null_mut());
        }
    }
    let mut focus = root_focus(list);
    if !inside(focus, list) {
        gtk::gtk_widget_grab_focus(list);
        focus = root_focus(list);
    }
    inside(focus, list)
}

/// Focus the main widget of a notebook page: the editor view, the preview
/// text, the list of a list page
///
/// # Safety
/// `app` is NULL or the application's state, `page` NULL or a widget.
pub unsafe extern "C" fn focus_route_focus_page(app: *mut AppData, page: *mut Widget) {
    if app.is_null() || page.is_null() {
        return;
    }
    let tab = focus_route_page_tab(app, page);
    let target = if !tab.is_null() {
        (*tab).view
    } else if !(*app).text_view.is_null() && gtk::gtk_widget_is_ancestor((*app).text_view, page) != 0 {
        (*app).text_view
    } else {
        find_marked(page)
    };
    if !target.is_null() && is_list(target) {
        if focus_list(target) {
            return;
        }
    } else if !target.is_null() && gtk::gtk_widget_grab_focus(target) != 0 {
        return;
    }
    gtk::gtk_widget_child_focus(page, gtk::GTK_DIR_TAB_FORWARD);
}

/// Next (step 1) / previous (-1) visible page of nb, wrapping around; with
/// focus, the focus goes into the new page. FALSE when there is no other page.
///
/// # Safety
/// `app` is NULL or the application's state, `nb` NULL or a notebook.
pub unsafe extern "C" fn focus_route_step_tab(app: *mut AppData, nb: *mut gtk::GtkNotebook, step: c_int,
                                              focus: Gboolean) -> Gboolean {
    if nb.is_null() {
        return FALSE;
    }
    let n = gtk::gtk_notebook_get_n_pages(nb);
    let cur = gtk::gtk_notebook_get_current_page(nb);
    if n <= 1 || cur < 0 {
        return FALSE;
    }
    let dir = if step < 0 { -1 } else { 1 };
    let mut p = cur;
    // Hidden pages (the Git tab outside a repository) are skipped
    for _ in 1..n {
        p = ((p + dir) % n + n) % n;
        let page = gtk::gtk_notebook_get_nth_page(nb, p);
        if !page.is_null() && gtk::gtk_widget_get_visible(page) != 0 {
            gtk::gtk_notebook_set_current_page(nb, p);
            if focus != 0 {
                focus_route_focus_page(app, page);
            }
            return TRUE;
        }
    }
    FALSE
}

unsafe fn is_tab_notebook(app: *mut AppData, w: *mut Widget) -> bool {
    if !is_notebook(w) {
        return false;
    }
    if w == (*app).notebook {
        return true;
    }
    let group = gtk::gtk_notebook_get_group_name(w.cast());
    !group.is_null() && CStr::from_ptr(group) == EDITOR_TABS_GROUP
}

/// After a click on a tab, GTK leaves the focus on the notebook: give it to
/// the page, where the keys of its mode work
unsafe extern "C" fn redirect_idle(data: *mut c_void) -> Gboolean {
    let app = data as *mut AppData;
    let focus = window_focus(app);
    if is_tab_notebook(app, focus) {
        focus_route_focus_page(app, current_page(focus.cast()));
    }
    FALSE
}

// --- Focus history: the panes focused last, newest first

#[repr(C)]
struct FocusHistory {
    refs: [gobject::GWeakRef; HISTORY_LEN],
}

unsafe extern "C" fn history_free(data: *mut c_void) {
    let h = data as *mut FocusHistory;
    for r in (*h).refs.iter_mut() {
        gobject::g_weak_ref_clear(r);
    }
    glib::g_free(h.cast());
}

unsafe fn history(app: *mut AppData) -> *mut FocusHistory {
    if (*app).window.is_null() {
        return null_mut();
    }
    let mut h = data((*app).window.cast(), HISTORY_KEY) as *mut FocusHistory;
    if h.is_null() {
        h = glib::g_malloc0(std::mem::size_of::<FocusHistory>()) as *mut FocusHistory;
        for r in (*h).refs.iter_mut() {
            gobject::g_weak_ref_init(r, null_mut());
        }
        gobject::g_object_set_data_full((*app).window.cast(), HISTORY_KEY.as_ptr(), h.cast(), Some(history_free));
    }
    h
}

/// The pane a focused widget stands for: the explorer list, a notebook page
/// (its tab bar too), else the widget itself (terminal pane...)
unsafe fn pane_of(app: *mut AppData, focus: *mut Widget) -> *mut Widget {
    let mut w = focus;
    while !w.is_null() {
        if !(*app).tree_view.is_null() && w == (*app).tree_view {
            return w;
        }
        if is_notebook(w) {
            return current_page(w.cast());
        }
        if !notebook_of_page(w).is_null() {
            return w;
        }
        w = gtk::gtk_widget_get_parent(w);
    }
    focus
}

unsafe fn history_push(app: *mut AppData, pane: *mut Widget) {
    let h = history(app);
    if h.is_null() || pane.is_null() {
        return;
    }
    let mut old = [null_mut::<gobject::GObject>(); HISTORY_LEN];
    for (i, o) in old.iter_mut().enumerate() {
        *o = gobject::g_weak_ref_get(&mut (*h).refs[i]);
    }
    let mut n = 0;
    gobject::g_weak_ref_set(&mut (*h).refs[n], pane.cast());
    n += 1;
    for &o in old.iter() {
        if !o.is_null() && o != pane.cast() && n < HISTORY_LEN {
            gobject::g_weak_ref_set(&mut (*h).refs[n], o);
            n += 1;
        }
    }
    while n < HISTORY_LEN {
        gobject::g_weak_ref_set(&mut (*h).refs[n], null_mut());
        n += 1;
    }
    for &o in old.iter() {
        if !o.is_null() {
            gobject::g_object_unref(o);
        }
    }
}

/// The pane is still in the window and shown (a page: its notebook is)
unsafe fn pane_usable(app: *mut AppData, pane: *mut Widget) -> bool {
    if pane.is_null() || gtk::gtk_widget_get_root(pane) != (*app).window.cast() {
        return false;
    }
    let nb = notebook_of_page(pane);
    if !nb.is_null() {
        return gtk::gtk_widget_get_visible(pane) != 0 && gtk::gtk_widget_get_mapped(nb.cast()) != 0;
    }
    gtk::gtk_widget_get_mapped(pane) != 0
}

unsafe fn focus_pane(app: *mut AppData, pane: *mut Widget) -> bool {
    if !pane_usable(app, pane) {
        return false;
    }
    let nb = notebook_of_page(pane);
    if !nb.is_null() {
        gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, pane));
        focus_route_focus_page(app, pane);
        return true;
    }
    gtk::gtk_widget_grab_focus(pane) != 0
}

/// Focus the most recent pane still shown that is not leaving (nor inside it)
unsafe fn focus_recent(app: *mut AppData, leaving: *mut Widget) -> bool {
    let h = history(app);
    if h.is_null() {
        return false;
    }
    let mut done = false;
    let mut i = 0;
    while i < HISTORY_LEN && !done {
        let pane = gobject::g_weak_ref_get(&mut (*h).refs[i]) as *mut Widget;
        i += 1;
        if pane.is_null() {
            continue;
        }
        if leaving.is_null() || (pane != leaving && gtk::gtk_widget_is_ancestor(pane, leaving) == 0) {
            done = focus_pane(app, pane);
        }
        gobject::g_object_unref(pane.cast());
    }
    done
}

/// Before closing page that holds the focus: the pane focused before it
/// (new reference), else NULL
///
/// # Safety
/// `app` is NULL or the application's state, `page` NULL or a widget.
pub unsafe extern "C" fn focus_route_return_target(app: *mut AppData, page: *mut Widget) -> *mut Widget {
    if app.is_null() || (*app).window.is_null() || page.is_null() {
        return null_mut();
    }
    let mut info = std::mem::zeroed::<FocusInfo>();
    focus_route_get(app, &mut info);
    let within = info.page == page || (!info.focus.is_null() && gtk::gtk_widget_is_ancestor(info.focus, page) != 0);
    if !within {
        return null_mut();
    }
    let h = history(app);
    if h.is_null() {
        return null_mut();
    }
    for i in 0..HISTORY_LEN {
        let pane = gobject::g_weak_ref_get(&mut (*h).refs[i]) as *mut Widget;
        if pane.is_null() {
            continue;
        }
        if pane != page && gtk::gtk_widget_is_ancestor(pane, page) == 0 {
            return pane;
        }
        gobject::g_object_unref(pane.cast());
    }
    gobject::g_object_ref(page.cast()) as *mut Widget // no earlier pane: any pane still shown
}

/// After closing the page closed: focus target (released here), or when it
/// is gone the most recent pane still shown
///
/// # Safety
/// `target` is NULL or a reference handed over; `closed` NULL or a widget.
pub unsafe extern "C" fn focus_route_return(app: *mut AppData, target: *mut Widget, closed: *mut Widget) {
    if target.is_null() {
        return;
    }
    if !app.is_null() && !(*app).window.is_null() && (target == closed || !focus_pane(app, target)) {
        focus_recent(app, closed);
    }
    gobject::g_object_unref(target.cast());
}

/// While held (calls nest), focus changes are not recorded
///
/// # Safety
/// `app` is NULL or the application's state.
pub unsafe extern "C" fn focus_route_hold_history(app: *mut AppData, hold: Gboolean) {
    if app.is_null() || (*app).window.is_null() {
        return;
    }
    let n = data((*app).window.cast(), HOLD_KEY) as isize as c_int;
    let n = if hold != 0 { n + 1 } else { (n - 1).max(0) };
    gobject::g_object_set_data((*app).window.cast(), HOLD_KEY.as_ptr(), n as isize as *mut c_void);
}

unsafe fn history_held(app: *mut AppData) -> bool {
    !(*app).window.is_null() && (data((*app).window.cast(), HOLD_KEY) as isize as c_int) > 0
}

/// The focused widget went away (its tab closed...): back to the last pane
unsafe extern "C" fn lost_focus_idle(data: *mut c_void) -> Gboolean {
    let app = data as *mut AppData;
    if !(*app).window.is_null()
        && gtk::gtk_window_get_focus((*app).window).is_null()
        && (*app).switching_ws == 0
        && app_layout_held(app) == 0
    {
        focus_recent(app, null_mut());
    }
    FALSE
}

// --- Escape in the Preview page: back to the widget that sent the focus there

unsafe extern "C" fn back_free(data: *mut c_void) {
    let r = data as *mut gobject::GWeakRef;
    gobject::g_weak_ref_clear(r);
    glib::g_free(r.cast());
}

unsafe fn preview_page(app: *mut AppData) -> *mut Widget {
    if (*app).notebook.is_null() {
        null_mut()
    } else {
        gtk::gtk_notebook_get_nth_page((*app).notebook.cast(), 0)
    }
}

unsafe fn set_back(app: *mut AppData, from: *mut Widget) {
    if (*app).window.is_null() {
        return;
    }
    if from.is_null() {
        gobject::g_object_set_data((*app).window.cast(), BACK_KEY.as_ptr(), null_mut());
        return;
    }
    let r = glib::g_malloc0(std::mem::size_of::<gobject::GWeakRef>()) as *mut gobject::GWeakRef;
    gobject::g_weak_ref_init(r, from.cast());
    gobject::g_object_set_data_full((*app).window.cast(), BACK_KEY.as_ptr(), r.cast(), Some(back_free));
}

/// Show the Preview page in front and focus it; Escape there gives the
/// focus back to from, until the focus leaves the Preview page
///
/// # Safety
/// `app` is NULL or the application's state, `from` NULL or a widget.
pub unsafe extern "C" fn focus_route_preview_from(app: *mut AppData, from: *mut Widget) {
    if app.is_null() {
        return;
    }
    let page = preview_page(app);
    if page.is_null() {
        return;
    }
    gtk::gtk_notebook_set_current_page((*app).notebook.cast(), 0);
    focus_route_focus_page(app, page);
    set_back(app, if !from.is_null() && gtk::gtk_widget_is_ancestor(from, page) == 0 { from } else { null_mut() });
}

/// Escape in the Preview page: the focus back to the widget given to
/// focus_route_preview_from(). FALSE when there is none (or it is gone).
///
/// # Safety
/// `app` is NULL or the application's state.
pub unsafe extern "C" fn focus_route_preview_back(app: *mut AppData) -> Gboolean {
    if app.is_null() || (*app).window.is_null() {
        return FALSE;
    }
    let r = data((*app).window.cast(), BACK_KEY) as *mut gobject::GWeakRef;
    let from = if r.is_null() { null_mut() } else { gobject::g_weak_ref_get(r) as *mut Widget };
    set_back(app, null_mut());
    if from.is_null() {
        return FALSE;
    }
    let pane = pane_of(app, from);
    let mut done = false;
    if pane_usable(app, pane) {
        let nb = notebook_of_page(pane);
        if !nb.is_null() {
            gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, pane));
        }
        done = gtk::gtk_widget_get_mapped(from) != 0 && gtk::gtk_widget_grab_focus(from) != 0;
        if !done {
            done = focus_pane(app, pane);
        }
    }
    gobject::g_object_unref(from.cast());
    done.into()
}

/// The focus moved: drop the prefix key, move the focus from a notebook's
/// tab bar into its current page, record the pane
///
/// # Safety
/// `app` is NULL or the application's state (alive while its idles run).
pub unsafe extern "C" fn focus_route_focus_changed(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    (*app).nav_prefix = nav_keys::PREFIX_NONE;
    (*app).nav_recenter_step = 0;
    let focus = window_focus(app);
    if focus.is_null() {
        glib::g_idle_add(Some(lost_focus_idle), app.cast());
    } else if is_tab_notebook(app, focus) {
        glib::g_idle_add(Some(redirect_idle), app.cast());
    } else if !history_held(app) {
        let pane = pane_of(app, focus);
        history_push(app, pane);
        if pane != preview_page(app) {
            set_back(app, null_mut()); // left the preview: Escape no longer goes back
        }
    }
}

/// A panel or tab key typed in widget
///
/// # Safety
/// `app` is NULL or the application's state, `widget` NULL or a widget.
pub unsafe extern "C" fn focus_route_panel_action(app: *mut AppData, widget: *mut Widget, action: c_int) {
    if app.is_null() {
        return;
    }
    match action {
        nav_keys::PANEL_NEXT => app_emit(app, APP_EVENT_FOCUS_NEXT_PANEL),
        nav_keys::PANEL_PREV => app_emit(app, APP_EVENT_FOCUS_PREV_PANEL),
        nav_keys::TAB_CLOSE => app_emit(app, APP_EVENT_CLOSE_TAB),
        nav_keys::TAB_NEXT | nav_keys::TAB_PREV => {
            let nb = if widget.is_null() { null_mut() } else { gtk::gtk_widget_get_ancestor(widget, gtk::gtk_notebook_get_type()) };
            if !nb.is_null() {
                focus_route_step_tab(app, nb.cast(), if action == nav_keys::TAB_NEXT { 1 } else { -1 }, TRUE);
            }
        }
        _ => {}
    }
}

// --- Panel and tab keys of the global mode in every page of a notebook

type KeyHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType, *mut c_void) -> Gboolean;
type DestroyClosure = unsafe extern "C" fn(*mut c_void, *mut gobject::GClosure);

/// A key controller on widget (in the capture phase or not)
unsafe fn add_keys(widget: *mut Widget, capture: bool, handler: KeyHandler, data: *mut c_void,
                   destroy: Option<DestroyClosure>) {
    let keys = gtk::gtk_event_controller_key_new();
    if capture {
        gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    }
    gobject::g_signal_connect_data(keys.cast(), c"key-pressed".as_ptr(),
                                   Some(std::mem::transmute::<KeyHandler, unsafe extern "C" fn()>(handler)), data,
                                   destroy, 0);
    gtk::gtk_widget_add_controller(widget, keys);
}

unsafe extern "C" fn on_notebook_key(ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                     state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let app = data as *mut AppData;
    // Editor tabs, the preview and terminals have their own keys
    let mut info = std::mem::zeroed::<FocusInfo>();
    focus_route_get(app, &mut info);
    if info.area != FOCUS_AREA_PAGE {
        return FALSE;
    }
    let mut next = nav_keys::PREFIX_NONE;
    let action = nav_keys_lookup(app_nav_style(app), (*app).nav_prefix, keyval, state, Some(&mut next));
    (*app).nav_prefix = next;
    match action {
        nav_keys::PENDING => TRUE,
        nav_keys::PANEL_NEXT | nav_keys::PANEL_PREV | nav_keys::TAB_CLOSE | nav_keys::TAB_NEXT | nav_keys::TAB_PREV => {
            focus_route_panel_action(app, gtk::gtk_event_controller_get_widget(ctrl.cast()), action);
            TRUE
        }
        _ => FALSE,
    }
}

/// The panel and tab keys of the global mode in every page of notebook
///
/// # Safety
/// `app` is NULL or the application's state (alive as long as notebook),
/// `notebook` NULL or a widget.
pub unsafe extern "C" fn focus_route_attach_notebook(app: *mut AppData, notebook: *mut Widget) {
    if app.is_null() || notebook.is_null() {
        return;
    }
    add_keys(notebook, false, on_notebook_key, app.cast(), None);
}

// --- Global mode keys in list pages

#[repr(C)]
struct ListNav {
    app: *mut AppData,
    selection: *mut gtk::GtkSingleSelection,
}

unsafe fn list_select(list: *mut Widget, ln: *mut ListNav, pos: c_uint) {
    gtk::gtk_single_selection_set_selected((*ln).selection, pos);
    let flags = gtk::GTK_LIST_SCROLL_FOCUS | gtk::GTK_LIST_SCROLL_SELECT;
    if is_a(list, gtk::gtk_list_view_get_type()) {
        gtk::gtk_list_view_scroll_to(list.cast(), pos, flags, null_mut());
    } else if is_a(list, gtk::gtk_column_view_get_type()) {
        gtk::gtk_column_view_scroll_to(list.cast(), pos, null_mut(), flags, null_mut());
    }
}

unsafe fn vadjustment(list: *mut Widget) -> *mut gtk::GtkAdjustment {
    if is_a(list, gtk::gtk_scrollable_get_type()) {
        gtk::gtk_scrollable_get_vadjustment(list.cast())
    } else {
        null_mut()
    }
}

/// Rows shown at once, from the scroll adjustment
unsafe fn list_page_rows(list: *mut Widget, n: c_uint) -> c_uint {
    let adj = vadjustment(list);
    let upper = if adj.is_null() { 0.0 } else { gtk::gtk_adjustment_get_upper(adj) };
    if upper <= 0.0 || n == 0 {
        return 10;
    }
    let rows = (gtk::gtk_adjustment_get_page_size(adj) * n as f64 / upper) as c_uint;
    if rows > 1 {
        rows - 1 // one row of the page stays in view
    } else {
        1
    }
}

/// Scroll so that the selected row sits at align of the viewport (0 top,
/// 0.5 middle, 1 bottom: Vim zt / zz / zb, Emacs C-l)
unsafe fn list_scroll(list: *mut Widget, pos: c_uint, n: c_uint, align: f64) {
    let adj = vadjustment(list);
    let upper = if adj.is_null() { 0.0 } else { gtk::gtk_adjustment_get_upper(adj) };
    if adj.is_null() || upper <= 0.0 || n == 0 || pos >= n {
        return;
    }
    let h = upper / n as f64;
    let page = gtk::gtk_adjustment_get_page_size(adj);
    let value = pos as f64 * h - align * (page - h);
    let max = upper - page;
    // CLAMP(value, 0.0, MAX(max, 0.0))
    let hi = max.max(0.0);
    gtk::gtk_adjustment_set_value(adj, if value > hi { hi } else if value < 0.0 { 0.0 } else { value });
}

fn is_modifier_key(keyval: c_uint) -> bool {
    (gdk::GDK_KEY_Shift_L as c_uint..=gdk::GDK_KEY_Hyper_R as c_uint).contains(&keyval)
        || keyval == gdk::GDK_KEY_ISO_Level3_Shift as c_uint
        || keyval == gdk::GDK_KEY_ISO_Level5_Shift as c_uint
}

unsafe extern "C" fn on_list_key(controller: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                 state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let ln = data as *mut ListNav;
    let app = (*ln).app;
    let list = gtk::gtk_event_controller_get_widget(controller.cast());
    let mut next = nav_keys::PREFIX_NONE;
    let action = nav_keys_lookup(app_nav_style(app), (*app).nav_prefix, keyval, state, Some(&mut next));
    (*app).nav_prefix = next;
    if action != nav_keys::RECENTER && action != nav_keys::PENDING && !is_modifier_key(keyval) {
        (*app).nav_recenter_step = 0;
    }

    let n = gtk4::gio::ffi::g_list_model_get_n_items((*ln).selection.cast());
    let cur = gtk::gtk_single_selection_get_selected((*ln).selection);
    let none = cur == gtk::GTK_INVALID_LIST_POSITION || cur >= n;
    match action {
        nav_keys::NONE | nav_keys::FORWARD | nav_keys::BACKWARD => FALSE, // Enter activates, Left / Right are the list's
        nav_keys::DOWN => {
            if n > 0 {
                list_select(list, ln, if none { 0 } else { (cur + 1).min(n - 1) });
            }
            TRUE
        }
        nav_keys::UP => {
            if n > 0 {
                list_select(list, ln, if none || cur == 0 { 0 } else { cur - 1 });
            }
            TRUE
        }
        nav_keys::FIRST => {
            if n > 0 {
                list_select(list, ln, 0);
            }
            TRUE
        }
        nav_keys::LAST => {
            if n > 0 {
                list_select(list, ln, n - 1);
            }
            TRUE
        }
        nav_keys::PAGE_DOWN => {
            if n > 0 {
                list_select(list, ln, if none { 0 } else { cur.wrapping_add(list_page_rows(list, n)).min(n - 1) });
            }
            TRUE
        }
        nav_keys::PAGE_UP => {
            let rows = list_page_rows(list, n);
            if n > 0 {
                list_select(list, ln, if none || cur < rows { 0 } else { cur - rows });
            }
            TRUE
        }
        nav_keys::CENTER | nav_keys::TOP | nav_keys::BOTTOM => {
            let align = match action {
                nav_keys::CENTER => 0.5,
                nav_keys::TOP => 0.0,
                _ => 1.0,
            };
            if !none {
                list_scroll(list, cur, n, align);
            }
            TRUE
        }
        nav_keys::RECENTER => {
            const ALIGN: [f64; 3] = [0.5, 0.0, 1.0];
            if !none {
                list_scroll(list, cur, n, ALIGN[((*app).nav_recenter_step % 3) as usize]);
            }
            (*app).nav_recenter_step = ((*app).nav_recenter_step + 1) % 3;
            TRUE
        }
        nav_keys::PANEL_NEXT | nav_keys::PANEL_PREV | nav_keys::TAB_CLOSE | nav_keys::TAB_NEXT | nav_keys::TAB_PREV => {
            focus_route_panel_action(app, list, action);
            TRUE
        }
        nav_keys::SEARCH | nav_keys::SEARCH_BACKWARD => {
            let entry = data_of(list, LIST_SEARCH_KEY);
            if !entry.is_null() && gtk::gtk_widget_get_visible(entry) != 0 {
                gtk::gtk_widget_grab_focus(entry);
                gtk::gtk_editable_select_region(entry.cast(), 0, -1);
            }
            TRUE
        }
        _ => TRUE, // prefixes, and keys a list has no use for
    }
}

unsafe fn data_of(w: *mut Widget, key: &CStr) -> *mut Widget {
    data(w.cast(), key) as *mut Widget
}

unsafe extern "C" fn free_closure_data(data: *mut c_void, _closure: *mut gobject::GClosure) {
    glib::g_free(data);
}

/// Navigation keys of the global mode in a list page
///
/// # Safety
/// `app` is NULL or the application's state (alive as long as list),
/// `list` NULL or a list widget, `selection` NULL or its model.
pub unsafe extern "C" fn focus_route_attach_list(app: *mut AppData, list: *mut Widget,
                                                 selection: *mut gtk::GtkSingleSelection) {
    if app.is_null() || list.is_null() || selection.is_null() {
        return;
    }
    let ln = glib::g_malloc0(std::mem::size_of::<ListNav>()) as *mut ListNav;
    (*ln).app = app;
    (*ln).selection = selection;
    focus_route_mark_nav(list);
    add_keys(list, true, on_list_key, ln.cast(), Some(free_closure_data));
}

/// The list a filter field goes back to
#[repr(C)]
struct ListFilter {
    app: *mut AppData,
    list: *mut Widget, // not owned: the list holds the field
}

/// Focus list, on its first row when none is selected
unsafe fn focus_list_from_filter(list: *mut Widget) {
    let sel = list_model(list);
    if is_single(sel)
        && gtk4::gio::ffi::g_list_model_get_n_items(sel.cast()) > 0
        && gtk::gtk_single_selection_get_selected(sel.cast()) == gtk::GTK_INVALID_LIST_POSITION
    {
        gtk::gtk_single_selection_set_selected(sel.cast(), 0);
    }
    gtk::gtk_widget_grab_focus(list);
}

unsafe fn text_empty(entry: *mut Widget) -> bool {
    let text: *const c_char = gtk::gtk_editable_get_text(entry.cast());
    text.is_null() || *text == 0
}

unsafe extern "C" fn on_list_filter_key(ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                        state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let lf = data as *mut ListFilter;
    let entry = gtk::gtk_event_controller_get_widget(ctrl.cast());
    let mods = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK);
    let cancel = (mods == 0 && keyval == gdk::GDK_KEY_Escape as c_uint)
        || (mods == gdk::GDK_CONTROL_MASK
            && gdk::gdk_keyval_to_lower(keyval) == gdk::GDK_KEY_g as c_uint
            && app_nav_style((*lf).app) == NAV_STYLE_EMACS);
    if cancel {
        if !text_empty(entry) {
            gtk::gtk_editable_set_text(entry.cast(), c"".as_ptr());
        } else {
            focus_list_from_filter((*lf).list);
        }
        return TRUE;
    }
    let enter = [gdk::GDK_KEY_Return, gdk::GDK_KEY_KP_Enter, gdk::GDK_KEY_ISO_Enter, gdk::GDK_KEY_Down, gdk::GDK_KEY_KP_Down];
    if mods == 0 && enter.iter().any(|&k| keyval == k as c_uint) {
        focus_list_from_filter((*lf).list);
        return TRUE;
    }
    FALSE
}

/// The list came on screen with the focus in its empty filter field: the
/// focus to the list, where the keys of the mode work
unsafe extern "C" fn list_mapped_idle(data: *mut c_void) -> Gboolean {
    let list = data as *mut Widget;
    let entry = data_of(list, LIST_SEARCH_KEY);
    let focus = root_focus(list);
    if !entry.is_null() && !focus.is_null() && gtk::gtk_widget_get_mapped(list) != 0 && inside(focus, entry)
        && text_empty(entry)
    {
        focus_list(list);
    }
    gobject::g_object_unref(list.cast());
    FALSE
}

unsafe extern "C" fn on_list_mapped(list: *mut Widget, _data: *mut c_void) {
    glib::g_idle_add(Some(list_mapped_idle), gobject::g_object_ref(list.cast()).cast());
}

/// g_object_unref() as a GDestroyNotify
unsafe extern "C" fn unref_notify(object: *mut c_void) {
    gobject::g_object_unref(object.cast());
}

/// The search key of the global mode in list focuses entry (its filter
/// field; NULL: none)
///
/// # Safety
/// `app` is NULL or the application's state (alive as long as entry),
/// `list` NULL or a list widget, `entry` NULL or an editable.
pub unsafe extern "C" fn focus_route_list_search(app: *mut AppData, list: *mut Widget, entry: *mut Widget) {
    if list.is_null() {
        return;
    }
    if entry.is_null() {
        gobject::g_object_set_data(list.cast(), LIST_SEARCH_KEY.as_ptr(), null_mut());
        return;
    }
    gobject::g_object_set_data_full(list.cast(), LIST_SEARCH_KEY.as_ptr(), gobject::g_object_ref(entry.cast()).cast(),
                                    Some(unref_notify));
    type MapHandler = unsafe extern "C" fn(*mut Widget, *mut c_void);
    gobject::g_signal_connect_data(list.cast(), c"map".as_ptr(),
                                   Some(std::mem::transmute::<MapHandler, unsafe extern "C" fn()>(on_list_mapped)),
                                   null_mut(), None, 0);
    let lf = glib::g_malloc0(std::mem::size_of::<ListFilter>()) as *mut ListFilter;
    (*lf).app = app;
    (*lf).list = list;
    add_keys(entry, true, on_list_filter_key, lf.cast(), Some(free_closure_data));
}
