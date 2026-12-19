//! Keyboard focus routing (widgets/focus_route.rs): which panel or page
//! owns the focus, tab switching that lands the focus in the new page, the
//! panes focused last (to give the focus back when one closes), Escape in
//! the Preview page back to where the focus came from, and the navigation
//! keys of the global mode in list pages and their filter fields.
//!
//! Rust API: `mark_nav()`, `mark_focus()`, `get()`, `focus_page()`,
//! `step_tab()`, `return_target()` / `return_focus()`, `hold_history()`,
//! `preview_from()` / `preview_back()`, `focus_changed()`,
//! `panel_action()`, `attach_notebook()`, `attach_list()`,
//! `list_search()`. The focus_route_* functions are thin wrappers for the
//! callers holding raw pointers. The application state (`AppData`) is read
//! in the few `app_*` helpers below.

use crate::core::app_events::{app_emit, app_layout_held, APP_EVENT_CLOSE_TAB, APP_EVENT_FOCUS_NEXT_PANEL,
                              APP_EVENT_FOCUS_PREV_PANEL};
use crate::core::app_types::{AppData, EditorTab};
use crate::explorer::nav_keys::{self, nav_keys_lookup, NAV_STYLE_EMACS};
use crate::gtk_glue::{clear_rust_data, rust_data, set_rust_data};
use crate::widgets::panels::app_nav_style;
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib::{self, translate::IntoGlib, Propagation};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::rc::Rc;

type Gboolean = glib::ffi::gboolean;
const FALSE: Gboolean = 0;

const NAV_MARK: &str = "lookin-nav-keys";
const FOCUS_MARK: &str = "lookin-focus-target";
const EDITOR_TABS_GROUP: &str = "editor-tabs";
/// Group name of the terminal notebooks (their tabs move between them only)
pub const TERM_TABS_GROUP: &std::ffi::CStr = c"term-tabs";
const WINDOW_KEY: &str = "lookin-focus-route";
const LIST_SEARCH_KEY: &str = "lookin-list-search";
const HISTORY_LEN: usize = 8;

/// FocusArea
pub const FOCUS_AREA_NONE: c_int = 0;
pub const FOCUS_AREA_EXPLORER: c_int = 1;
pub const FOCUS_AREA_PREVIEW: c_int = 2;
pub const FOCUS_AREA_PAGE: c_int = 3;
pub const FOCUS_AREA_EDITOR: c_int = 4;

/// Where the focus is (get())
pub struct Focus {
    /// FOCUS_AREA_*
    pub area: c_int,
    pub focus: Option<gtk::Widget>,
    pub notebook: Option<gtk::Notebook>,
    pub page: Option<gtk::Widget>,
    /// The editor tab of page, or NULL (AppData's own: step 6)
    pub tab: *mut EditorTab,
    /// The focus is in a widget of mark_nav()
    pub nav_keys: bool,
}

impl Default for Focus {
    fn default() -> Self {
        Focus { area: FOCUS_AREA_NONE, focus: None, notebook: None, page: None, tab: std::ptr::null_mut(),
                nav_keys: false }
    }
}

/// FocusInfo: Focus for the callers holding raw pointers (borrowed)
#[repr(C)]
pub struct FocusInfo {
    pub area: c_int,
    pub focus: *mut gtk::ffi::GtkWidget,
    pub notebook: *mut gtk::ffi::GtkNotebook,
    pub page: *mut gtk::ffi::GtkWidget,
    pub tab: *mut EditorTab,
    pub nav_keys: Gboolean,
}

// --- The application state (AppData stays raw until step 6)

fn widget_field(app: *mut AppData, get: fn(&AppData) -> *mut gtk::ffi::GtkWidget) -> Option<gtk::Widget> {
    if app.is_null() {
        return None;
    }
    // SAFETY: app is the application's state (callers' contract); the
    // field is NULL or one of its widgets, alive while the window is
    // (borrowed then cloned: a floating widget stays floating)
    let ptr = get(unsafe { &*app });
    (!ptr.is_null()).then(|| unsafe { glib::translate::from_glib_borrow::<_, gtk::Widget>(ptr) }.clone())
}

fn app_window(app: *mut AppData) -> Option<gtk::Window> {
    if app.is_null() {
        return None;
    }
    // SAFETY: as in widget_field()
    let ptr = unsafe { (*app).window };
    (!ptr.is_null()).then(|| unsafe { glib::translate::from_glib_none(ptr) })
}

fn app_tree_view(app: *mut AppData) -> Option<gtk::Widget> {
    widget_field(app, |a| a.tree_view)
}

fn app_text_view(app: *mut AppData) -> Option<gtk::Widget> {
    widget_field(app, |a| a.text_view)
}

fn app_notebook(app: *mut AppData) -> Option<gtk::Notebook> {
    widget_field(app, |a| a.notebook).and_then(|w| w.downcast().ok())
}

/// The editor view of an editor tab
fn tab_view(tab: *mut EditorTab) -> Option<gtk::Widget> {
    if tab.is_null() {
        return None;
    }
    // SAFETY: a tab of AppData's list (page_tab()), alive; as in widget_field()
    let ptr = unsafe { (*tab).view };
    (!ptr.is_null()).then(|| unsafe { glib::translate::from_glib_borrow::<_, gtk::Widget>(ptr) }.clone())
}

fn set_nav_prefix(app: *mut AppData, prefix: c_int) {
    // SAFETY: app is the application's state, on the main thread
    unsafe { (*app).nav_prefix = prefix }
}

fn nav_prefix(app: *mut AppData) -> c_int {
    // SAFETY: as in set_nav_prefix()
    unsafe { (*app).nav_prefix }
}

fn recenter_step(app: *mut AppData) -> c_int {
    // SAFETY: as in set_nav_prefix()
    unsafe { (*app).nav_recenter_step }
}

fn set_recenter_step(app: *mut AppData, step: c_int) {
    // SAFETY: as in set_nav_prefix()
    unsafe { (*app).nav_recenter_step = step }
}

fn nav_style(app: *mut AppData) -> c_int {
    // SAFETY: NULL or the application's state
    unsafe { app_nav_style(app) }
}

fn emit(app: *mut AppData, event: c_int) {
    // SAFETY: the application's state, not NULL (callers check)
    unsafe { app_emit(app, event) }
}

/// A workspace switch or a held layout: the focus moves on its own
fn layout_busy(app: *mut AppData) -> bool {
    // SAFETY: the application's state, not NULL
    unsafe { (*app).switching_ws != 0 || app_layout_held(app) != 0 }
}

/// The editor tab shown in page, or NULL
pub fn page_tab(app: *mut AppData, page: &gtk::Widget) -> *mut EditorTab {
    if app.is_null() {
        return std::ptr::null_mut();
    }
    let page = page.as_ptr();
    // SAFETY: the application's state; its editor list holds EditorTabs
    unsafe {
        let mut l = (*app).editors;
        while !l.is_null() {
            let t = (*l).data as *mut EditorTab;
            if !t.is_null() && (*t).container == page {
                return t;
            }
            l = (*l).next;
        }
    }
    std::ptr::null_mut()
}

// --- Widgets

/// A terminal, also when dragged into an editor notebook
fn is_terminal(w: &gtk::Widget) -> bool {
    #[cfg(have_vte)]
    {
        w.is::<vte4::Terminal>()
    }
    #[cfg(not(have_vte))]
    {
        let _ = w;
        false
    }
}

fn in_group(nb: &gtk::Notebook, group: &str) -> bool {
    nb.group_name().is_some_and(|g| g == group)
}

fn is_terminal_notebook(w: &gtk::Widget) -> bool {
    w.downcast_ref::<gtk::Notebook>().is_some_and(|nb| in_group(nb, TERM_TABS_GROUP.to_str().unwrap_or_default()))
}

fn is_list(w: &gtk::Widget) -> bool {
    w.is::<gtk::ListView>() || w.is::<gtk::ColumnView>()
}

struct NavMark;
struct FocusMark;

fn has_nav_mark(w: &gtk::Widget) -> bool {
    rust_data::<_, NavMark>(w, NAV_MARK).is_some()
}

fn has_focus_mark(w: &gtk::Widget) -> bool {
    rust_data::<_, FocusMark>(w, FOCUS_MARK).is_some()
}

/// The widget takes the navigation keys of the global mode
pub fn mark_nav(widget: &impl IsA<gtk::Widget>) {
    set_rust_data(widget.upcast_ref::<gtk::Widget>(), NAV_MARK, Rc::new(NavMark));
}

/// The widget gets the focus when its page is focused
pub fn mark_focus(widget: &impl IsA<gtk::Widget>) {
    set_rust_data(widget.upcast_ref::<gtk::Widget>(), FOCUS_MARK, Rc::new(FocusMark));
}

/// page is a page of a notebook (GTK puts pages in an internal box)
fn notebook_of_page(page: &gtk::Widget) -> Option<gtk::Notebook> {
    let nb = page.parent()?.ancestor(gtk::Notebook::static_type())?.downcast::<gtk::Notebook>().ok()?;
    nb.page_num(page).is_some().then_some(nb)
}

fn current_page(nb: &gtk::Notebook) -> Option<gtk::Widget> {
    nb.current_page().and_then(|cur| nb.nth_page(Some(cur)))
}

fn window_focus(app: *mut AppData) -> Option<gtk::Widget> {
    app_window(app).and_then(|w| GtkWindowExt::focus(&w))
}

fn classify_page(app: *mut AppData, info: &mut Focus, nb: gtk::Notebook, page: Option<gtk::Widget>) {
    info.notebook = Some(nb);
    info.page = page.clone();
    let Some(page) = page else {
        return;
    };
    info.tab = page_tab(app, &page);
    info.area = if !info.tab.is_null() {
        FOCUS_AREA_EDITOR
    } else if app_text_view(app).is_some_and(|t| t.is_ancestor(&page)) {
        FOCUS_AREA_PREVIEW
    } else {
        FOCUS_AREA_PAGE
    };
}

/// Where the focus is; a focused notebook (its tab bar) counts as its
/// current page
pub fn get(app: *mut AppData) -> Focus {
    let mut info = Focus::default();
    let Some(window) = app_window(app) else {
        return info;
    };
    let focus = GtkWindowExt::focus(&window);
    info.focus = focus.clone();
    let tree_view = app_tree_view(app);
    let mut w = focus;
    while let Some(cur) = w {
        if has_nav_mark(&cur) {
            info.nav_keys = true;
        }
        if tree_view.as_ref() == Some(&cur) {
            info.area = FOCUS_AREA_EXPLORER;
            return info;
        }
        if is_terminal_notebook(&cur) {
            info.nav_keys = false; // a terminal pane: not one of the areas above
            return info;
        }
        if let Some(nb) = cur.downcast_ref::<gtk::Notebook>() {
            // Tab bar (the notebook itself or a tab label): its current page
            let page = current_page(nb);
            classify_page(app, &mut info, nb.clone(), page);
            info.nav_keys = false;
            return info;
        }
        let nb = notebook_of_page(&cur);
        if nb.as_ref().is_some_and(|nb| is_terminal_notebook(nb.upcast_ref()) || is_terminal(&cur)) {
            info.nav_keys = false;
            return info;
        }
        if let Some(nb) = nb {
            classify_page(app, &mut info, nb, Some(cur));
            return info;
        }
        w = cur.parent();
    }
    info.nav_keys = false; // a marked widget outside the panels above
    info
}

/// First widget marked with mark_nav() or mark_focus() under w
fn find_marked(w: &gtk::Widget) -> Option<gtk::Widget> {
    if has_nav_mark(w) || has_focus_mark(w) {
        return Some(w.clone());
    }
    if is_list(w) || w.is::<gtk::TextView>() {
        return None;
    }
    let mut c = w.first_child();
    while let Some(child) = c {
        // Not the hidden pages of a GtkStack (the views of the Git tab)
        if child.is_visible() && child.is_child_visible() {
            if let Some(found) = find_marked(&child) {
                return Some(found);
            }
        }
        c = child.next_sibling();
    }
    None
}

/// The single selection of a GtkColumnView or GtkListView (else None)
fn list_selection(list: &gtk::Widget) -> Option<gtk::SingleSelection> {
    let model = if let Some(cv) = list.downcast_ref::<gtk::ColumnView>() {
        cv.model()
    } else if let Some(lv) = list.downcast_ref::<gtk::ListView>() {
        lv.model()
    } else {
        None
    };
    model.and_then(|m| m.downcast().ok())
}

fn root_focus(w: &gtk::Widget) -> Option<gtk::Widget> {
    w.root().and_then(|r| RootExt::focus(&r))
}

fn inside(focus: Option<&gtk::Widget>, w: &gtk::Widget) -> bool {
    focus.is_some_and(|f| f == w || f.is_ancestor(w))
}

fn scroll_list(list: &gtk::Widget, pos: u32, flags: gtk::ListScrollFlags) {
    if let Some(cv) = list.downcast_ref::<gtk::ColumnView>() {
        cv.scroll_to(pos, None, flags, None);
    } else if let Some(lv) = list.downcast_ref::<gtk::ListView>() {
        lv.scroll_to(pos, flags, None);
    }
}

/// Focus a GtkColumnView or GtkListView, on its selected row. The page's
/// first focusable widget may be a filter field above the list.
fn focus_list(list: &gtk::Widget) -> bool {
    // The list's focus row (scroll_to does not take the keyboard focus from
    // another widget: grab_focus() then does, on that row)
    if let Some(sel) = list_selection(list) {
        let pos = sel.selected();
        if pos != gtk::INVALID_LIST_POSITION && pos < sel.n_items() {
            scroll_list(list, pos, gtk::ListScrollFlags::FOCUS);
        }
    }
    let mut focus = root_focus(list);
    if !inside(focus.as_ref(), list) {
        list.grab_focus();
        focus = root_focus(list);
    }
    inside(focus.as_ref(), list)
}

/// Focus the main widget of a notebook page: the editor view, the preview
/// text, the list of a list page
pub fn focus_page(app: *mut AppData, page: &gtk::Widget) {
    if app.is_null() {
        return;
    }
    let tab = page_tab(app, page);
    let target = if !tab.is_null() {
        tab_view(tab)
    } else if let Some(text) = app_text_view(app).filter(|t| t.is_ancestor(page)) {
        Some(text)
    } else {
        find_marked(page)
    };
    match target {
        Some(t) if is_list(&t) => {
            if focus_list(&t) {
                return;
            }
        }
        Some(t) => {
            if t.grab_focus() {
                return;
            }
        }
        None => {}
    }
    page.child_focus(gtk::DirectionType::TabForward);
}

/// Next (step 1) / previous (-1) visible page of nb, wrapping around; with
/// focus, the focus goes into the new page. False when there is no other page.
pub fn step_tab(app: *mut AppData, nb: &gtk::Notebook, step: c_int, focus: bool) -> bool {
    let n = nb.n_pages() as i64;
    let Some(cur) = nb.current_page() else {
        return false;
    };
    if n <= 1 {
        return false;
    }
    let dir = if step < 0 { -1 } else { 1 };
    let mut p = cur as i64;
    // Hidden pages (the Git tab outside a repository) are skipped
    for _ in 1..n {
        p = ((p + dir) % n + n) % n;
        if let Some(page) = nb.nth_page(Some(p as u32)).filter(|page| page.is_visible()) {
            nb.set_current_page(Some(p as u32));
            if focus {
                focus_page(app, &page);
            }
            return true;
        }
    }
    false
}

fn is_tab_notebook(app: *mut AppData, w: &gtk::Widget) -> Option<gtk::Notebook> {
    let nb = w.downcast_ref::<gtk::Notebook>()?;
    (app_notebook(app).as_ref() == Some(nb) || in_group(nb, EDITOR_TABS_GROUP)).then(|| nb.clone())
}

/// After a click on a tab, GTK leaves the focus on the notebook: give it to
/// the page, where the keys of its mode work
fn redirect_idle(app: *mut AppData) {
    if let Some(nb) = window_focus(app).and_then(|f| is_tab_notebook(app, &f)) {
        if let Some(page) = current_page(&nb) {
            focus_page(app, &page);
        }
    }
}

// --- State on the window: the panes focused last (newest first), the
// hold count, the widget Escape in the Preview page goes back to

#[derive(Default)]
struct WindowFocus {
    history: RefCell<Vec<glib::WeakRef<gtk::Widget>>>,
    hold: Cell<i32>,
    back: RefCell<Option<glib::WeakRef<gtk::Widget>>>,
}

fn window_state(app: *mut AppData) -> Option<Rc<WindowFocus>> {
    let window = app_window(app)?;
    if let Some(s) = rust_data::<_, WindowFocus>(&window, WINDOW_KEY) {
        return Some(s);
    }
    let s = Rc::new(WindowFocus::default());
    set_rust_data(&window, WINDOW_KEY, s.clone());
    Some(s)
}

/// The pane at i of the history (newest first), still alive
fn history_at(state: &WindowFocus, i: usize) -> Option<gtk::Widget> {
    state.history.borrow().get(i).and_then(|r| r.upgrade())
}

/// The pane a focused widget stands for: the explorer list, a notebook page
/// (its tab bar too), else the widget itself (terminal pane...)
fn pane_of(app: *mut AppData, focus: &gtk::Widget) -> Option<gtk::Widget> {
    let tree_view = app_tree_view(app);
    let mut w = Some(focus.clone());
    while let Some(cur) = w {
        if tree_view.as_ref() == Some(&cur) {
            return Some(cur);
        }
        if let Some(nb) = cur.downcast_ref::<gtk::Notebook>() {
            return current_page(nb);
        }
        if notebook_of_page(&cur).is_some() {
            return Some(cur);
        }
        w = cur.parent();
    }
    Some(focus.clone())
}

fn history_push(app: *mut AppData, pane: Option<gtk::Widget>) {
    let (Some(state), Some(pane)) = (window_state(app), pane) else {
        return;
    };
    let old: Vec<gtk::Widget> = state.history.borrow().iter().filter_map(|r| r.upgrade()).collect();
    let mut refs = vec![pane.downgrade()];
    for o in &old {
        if *o != pane && refs.len() < HISTORY_LEN {
            refs.push(o.downgrade());
        }
    }
    *state.history.borrow_mut() = refs;
}

/// The address of a widget, to compare with one that may be gone
fn addr(w: &gtk::Widget) -> usize {
    w.as_ptr() as usize
}

/// w is closed or inside it (closed: an address, the widget may be gone)
fn within_closed(w: &gtk::Widget, closed: usize) -> bool {
    if addr(w) == closed {
        return true;
    }
    let mut p = w.parent();
    while let Some(cur) = p {
        if addr(&cur) == closed {
            return true;
        }
        p = cur.parent();
    }
    false
}

/// The pane is still in the window and shown (a page: its notebook is)
fn pane_usable(app: *mut AppData, pane: &gtk::Widget) -> bool {
    let Some(window) = app_window(app) else {
        return false;
    };
    if !pane.root().is_some_and(|r| r.upcast_ref::<gtk::Widget>() == window.upcast_ref::<gtk::Widget>()) {
        return false;
    }
    match notebook_of_page(pane) {
        Some(nb) => pane.is_visible() && nb.is_mapped(),
        None => pane.is_mapped(),
    }
}

fn focus_pane(app: *mut AppData, pane: &gtk::Widget) -> bool {
    if !pane_usable(app, pane) {
        return false;
    }
    if let Some(nb) = notebook_of_page(pane) {
        nb.set_current_page(nb.page_num(pane));
        focus_page(app, pane);
        return true;
    }
    pane.grab_focus()
}

/// Focus the most recent pane still shown that is not leaving (nor inside
/// it); leaving: an address, 0 for none
fn focus_recent(app: *mut AppData, leaving: usize) -> bool {
    let Some(state) = window_state(app) else {
        return false;
    };
    // The history is read again at each step: focusing a pane records it
    for i in 0..HISTORY_LEN {
        let Some(pane) = history_at(&state, i) else {
            continue;
        };
        if (leaving == 0 || !within_closed(&pane, leaving)) && focus_pane(app, &pane) {
            return true;
        }
    }
    false
}

/// Before closing page that holds the focus: the pane focused before it,
/// else None
pub fn return_target(app: *mut AppData, page: &gtk::Widget) -> Option<gtk::Widget> {
    app_window(app)?;
    let info = get(app);
    let within = info.page.as_ref() == Some(page) || info.focus.as_ref().is_some_and(|f| f.is_ancestor(page));
    if !within {
        return None;
    }
    let state = window_state(app)?;
    for i in 0..HISTORY_LEN {
        if let Some(pane) = history_at(&state, i) {
            if pane != *page && !pane.is_ancestor(page) {
                return Some(pane);
            }
        }
    }
    Some(page.clone()) // no earlier pane: any pane still shown
}

fn return_to(app: *mut AppData, target: Option<gtk::Widget>, closed: usize) {
    let Some(target) = target else {
        return;
    };
    if app_window(app).is_some() && (addr(&target) == closed || !focus_pane(app, &target)) {
        focus_recent(app, closed);
    }
}

/// After closing closed: focus target (from return_target()), or when it is
/// gone the most recent pane still shown
pub fn return_focus(app: *mut AppData, target: Option<gtk::Widget>, closed: &impl IsA<gtk::Widget>) {
    return_to(app, target, addr(closed.upcast_ref()));
}

/// While held (calls nest), focus changes are not recorded
pub fn hold_history(app: *mut AppData, hold: bool) {
    if let Some(state) = window_state(app) {
        let n = state.hold.get();
        state.hold.set(if hold { n + 1 } else { (n - 1).max(0) });
    }
}

fn history_held(app: *mut AppData) -> bool {
    window_state(app).is_some_and(|s| s.hold.get() > 0)
}

/// The focused widget went away (its tab closed...): back to the last pane
fn lost_focus_idle(app: *mut AppData) {
    if app_window(app).is_some() && window_focus(app).is_none() && !layout_busy(app) {
        focus_recent(app, 0);
    }
}

// --- Escape in the Preview page: back to the widget that sent the focus there

fn preview_page(app: *mut AppData) -> Option<gtk::Widget> {
    app_notebook(app).and_then(|nb| nb.nth_page(Some(0)))
}

fn set_back(app: *mut AppData, from: Option<&gtk::Widget>) {
    if let Some(state) = window_state(app) {
        *state.back.borrow_mut() = from.map(|f| f.downgrade());
    }
}

/// Show the Preview page in front and focus it; Escape there gives the
/// focus back to from, until the focus leaves the Preview page
pub fn preview_from(app: *mut AppData, from: Option<&gtk::Widget>) {
    let (Some(nb), Some(page)) = (app_notebook(app), preview_page(app)) else {
        return;
    };
    nb.set_current_page(Some(0));
    focus_page(app, &page);
    set_back(app, from.filter(|f| !f.is_ancestor(&page)));
}

/// Escape in the Preview page: the focus back to the widget given to
/// preview_from(). False when there is none (or it is gone).
pub fn preview_back(app: *mut AppData) -> bool {
    let Some(state) = window_state(app) else {
        return false;
    };
    let from = state.back.borrow_mut().take().and_then(|r| r.upgrade());
    let Some(from) = from else {
        return false;
    };
    let Some(pane) = pane_of(app, &from) else {
        return false;
    };
    if !pane_usable(app, &pane) {
        return false;
    }
    if let Some(nb) = notebook_of_page(&pane) {
        nb.set_current_page(nb.page_num(&pane));
    }
    (from.is_mapped() && from.grab_focus()) || focus_pane(app, &pane)
}

/// The focus moved: drop the prefix key, move the focus from a notebook's
/// tab bar into its current page, record the pane
pub fn focus_changed(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    set_nav_prefix(app, nav_keys::PREFIX_NONE);
    set_recenter_step(app, 0);
    match window_focus(app) {
        None => {
            glib::idle_add_local_once(move || lost_focus_idle(app));
        }
        Some(focus) if is_tab_notebook(app, &focus).is_some() => {
            glib::idle_add_local_once(move || redirect_idle(app));
        }
        Some(focus) => {
            if !history_held(app) {
                let pane = pane_of(app, &focus);
                let left_preview = pane != preview_page(app);
                history_push(app, pane);
                if left_preview {
                    set_back(app, None); // left the preview: Escape no longer goes back
                }
            }
        }
    }
}

/// A panel or tab key typed in widget
pub fn panel_action(app: *mut AppData, widget: Option<&gtk::Widget>, action: c_int) {
    if app.is_null() {
        return;
    }
    match action {
        nav_keys::PANEL_NEXT => emit(app, APP_EVENT_FOCUS_NEXT_PANEL),
        nav_keys::PANEL_PREV => emit(app, APP_EVENT_FOCUS_PREV_PANEL),
        nav_keys::TAB_CLOSE => emit(app, APP_EVENT_CLOSE_TAB),
        nav_keys::TAB_NEXT | nav_keys::TAB_PREV => {
            let nb = widget.and_then(|w| w.ancestor(gtk::Notebook::static_type())).and_then(|w| w.downcast().ok());
            if let Some(nb) = nb {
                step_tab(app, &nb, if action == nav_keys::TAB_NEXT { 1 } else { -1 }, true);
            }
        }
        _ => {}
    }
}

fn stop(handled: bool) -> Propagation {
    if handled {
        Propagation::Stop
    } else {
        Propagation::Proceed
    }
}

// --- Panel and tab keys of the global mode in every page of a notebook

/// A key controller on widget (in the capture phase or not)
fn add_keys(widget: &gtk::Widget, capture: bool,
            handler: impl Fn(&gtk::EventControllerKey, gdk::Key, gdk::ModifierType) -> bool + 'static) {
    let keys = gtk::EventControllerKey::new();
    if capture {
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    }
    keys.connect_key_pressed(move |ctrl, keyval, _keycode, state| stop(handler(ctrl, keyval, state)));
    widget.add_controller(keys);
}

fn notebook_key(app: *mut AppData, ctrl: &gtk::EventControllerKey, keyval: gdk::Key, state: gdk::ModifierType) -> bool {
    // Editor tabs, the preview and terminals have their own keys
    if get(app).area != FOCUS_AREA_PAGE {
        return false;
    }
    let mut next = nav_keys::PREFIX_NONE;
    let action = nav_keys_lookup(nav_style(app), nav_prefix(app), keyval.into_glib(), state.bits(), Some(&mut next));
    set_nav_prefix(app, next);
    match action {
        nav_keys::PENDING => true,
        nav_keys::PANEL_NEXT | nav_keys::PANEL_PREV | nav_keys::TAB_CLOSE | nav_keys::TAB_NEXT | nav_keys::TAB_PREV => {
            panel_action(app, ctrl.widget().as_ref(), action);
            true
        }
        _ => false,
    }
}

/// The panel and tab keys of the global mode in every page of notebook
/// (app alive as long as notebook)
pub fn attach_notebook(app: *mut AppData, notebook: &impl IsA<gtk::Widget>) {
    if app.is_null() {
        return;
    }
    add_keys(notebook.upcast_ref(), false, move |ctrl, keyval, state| notebook_key(app, ctrl, keyval, state));
}

// --- Global mode keys in list pages

fn list_select(list: &gtk::Widget, selection: &gtk::SingleSelection, pos: u32) {
    selection.set_selected(pos);
    scroll_list(list, pos, gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT);
}

fn vadjustment(list: &gtk::Widget) -> Option<gtk::Adjustment> {
    list.dynamic_cast_ref::<gtk::Scrollable>().and_then(|s| s.vadjustment())
}

/// Rows shown at once, from the scroll adjustment
fn list_page_rows(list: &gtk::Widget, n: u32) -> u32 {
    let adj = vadjustment(list);
    let upper = adj.as_ref().map_or(0.0, |a| a.upper());
    let Some(adj) = adj.filter(|_| upper > 0.0 && n > 0) else {
        return 10;
    };
    let rows = (adj.page_size() * n as f64 / upper) as u32;
    if rows > 1 {
        rows - 1 // one row of the page stays in view
    } else {
        1
    }
}

/// Scroll so that the selected row sits at align of the viewport (0 top,
/// 0.5 middle, 1 bottom: Vim zt / zz / zb, Emacs C-l)
fn list_scroll(list: &gtk::Widget, pos: u32, n: u32, align: f64) {
    let Some(adj) = vadjustment(list) else {
        return;
    };
    let upper = adj.upper();
    if upper <= 0.0 || n == 0 || pos >= n {
        return;
    }
    let h = upper / n as f64;
    let page = adj.page_size();
    let value = pos as f64 * h - align * (page - h);
    let hi = (upper - page).max(0.0);
    adj.set_value(if value > hi { hi } else if value < 0.0 { 0.0 } else { value });
}

fn is_modifier_key(keyval: gdk::Key) -> bool {
    let k = keyval.into_glib();
    (gdk::Key::Shift_L.into_glib()..=gdk::Key::Hyper_R.into_glib()).contains(&k)
        || keyval == gdk::Key::ISO_Level3_Shift
        || keyval == gdk::Key::ISO_Level5_Shift
}

fn list_key(app: *mut AppData, selection: &gtk::SingleSelection, list: &gtk::Widget, keyval: gdk::Key,
            state: gdk::ModifierType) -> bool {
    let mut next = nav_keys::PREFIX_NONE;
    let action = nav_keys_lookup(nav_style(app), nav_prefix(app), keyval.into_glib(), state.bits(), Some(&mut next));
    set_nav_prefix(app, next);
    if action != nav_keys::RECENTER && action != nav_keys::PENDING && !is_modifier_key(keyval) {
        set_recenter_step(app, 0);
    }

    let n = selection.n_items();
    let cur = selection.selected();
    let none = cur == gtk::INVALID_LIST_POSITION || cur >= n;
    match action {
        nav_keys::NONE | nav_keys::FORWARD | nav_keys::BACKWARD => false, // Enter activates, Left / Right are the list's
        nav_keys::DOWN => {
            if n > 0 {
                list_select(list, selection, if none { 0 } else { (cur + 1).min(n - 1) });
            }
            true
        }
        nav_keys::UP => {
            if n > 0 {
                list_select(list, selection, if none || cur == 0 { 0 } else { cur - 1 });
            }
            true
        }
        nav_keys::FIRST => {
            if n > 0 {
                list_select(list, selection, 0);
            }
            true
        }
        nav_keys::LAST => {
            if n > 0 {
                list_select(list, selection, n - 1);
            }
            true
        }
        nav_keys::PAGE_DOWN => {
            if n > 0 {
                list_select(list, selection, if none { 0 } else { cur.wrapping_add(list_page_rows(list, n)).min(n - 1) });
            }
            true
        }
        nav_keys::PAGE_UP => {
            let rows = list_page_rows(list, n);
            if n > 0 {
                list_select(list, selection, if none || cur < rows { 0 } else { cur - rows });
            }
            true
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
            true
        }
        nav_keys::RECENTER => {
            const ALIGN: [f64; 3] = [0.5, 0.0, 1.0];
            let step = recenter_step(app);
            if !none {
                list_scroll(list, cur, n, ALIGN[(step % 3) as usize]);
            }
            set_recenter_step(app, (step + 1) % 3);
            true
        }
        nav_keys::PANEL_NEXT | nav_keys::PANEL_PREV | nav_keys::TAB_CLOSE | nav_keys::TAB_NEXT | nav_keys::TAB_PREV => {
            panel_action(app, Some(list), action);
            true
        }
        nav_keys::SEARCH | nav_keys::SEARCH_BACKWARD => {
            if let Some(entry) = search_entry(list).filter(|e| e.is_visible()) {
                entry.grab_focus();
                if let Some(ed) = entry.dynamic_cast_ref::<gtk::Editable>() {
                    ed.select_region(0, -1);
                }
            }
            true
        }
        _ => true, // prefixes, and keys a list has no use for
    }
}

/// Navigation keys of the global mode in a list page (app alive as long as
/// list; selection: its model)
pub fn attach_list(app: *mut AppData, list: &impl IsA<gtk::Widget>, selection: &gtk::SingleSelection) {
    if app.is_null() {
        return;
    }
    let list = list.upcast_ref::<gtk::Widget>();
    mark_nav(list);
    let selection = selection.clone();
    add_keys(list, true, move |ctrl, keyval, state| {
        ctrl.widget().is_some_and(|list| list_key(app, &selection, &list, keyval, state))
    });
}

/// The filter field of list (list_search())
fn search_entry(list: &gtk::Widget) -> Option<gtk::Widget> {
    rust_data::<_, gtk::Widget>(list, LIST_SEARCH_KEY).map(|e| (*e).clone())
}

/// Focus list, on its first row when none is selected
fn focus_list_from_filter(list: &gtk::Widget) {
    if let Some(sel) = list_selection(list) {
        if sel.n_items() > 0 && sel.selected() == gtk::INVALID_LIST_POSITION {
            sel.set_selected(0);
        }
    }
    list.grab_focus();
}

fn text_empty(entry: &gtk::Widget) -> bool {
    entry.dynamic_cast_ref::<gtk::Editable>().is_none_or(|e| e.text().is_empty())
}

fn list_filter_key(app: *mut AppData, list: &gtk::Widget, entry: &gtk::Widget, keyval: gdk::Key,
                   state: gdk::ModifierType) -> bool {
    let mods = state & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK);
    let cancel = (mods.is_empty() && keyval == gdk::Key::Escape)
        || (mods == gdk::ModifierType::CONTROL_MASK && keyval.to_lower() == gdk::Key::g
            && nav_style(app) == NAV_STYLE_EMACS);
    if cancel {
        if !text_empty(entry) {
            if let Some(ed) = entry.dynamic_cast_ref::<gtk::Editable>() {
                ed.set_text("");
            }
        } else {
            focus_list_from_filter(list);
        }
        return true;
    }
    let enter = [gdk::Key::Return, gdk::Key::KP_Enter, gdk::Key::ISO_Enter, gdk::Key::Down, gdk::Key::KP_Down];
    if mods.is_empty() && enter.contains(&keyval) {
        focus_list_from_filter(list);
        return true;
    }
    false
}

/// The list came on screen with the focus in its empty filter field: the
/// focus to the list, where the keys of the mode work
fn list_mapped_idle(list: &gtk::Widget) {
    let Some(entry) = search_entry(list) else {
        return;
    };
    let focus = root_focus(list);
    if focus.is_some() && list.is_mapped() && inside(focus.as_ref(), &entry) && text_empty(&entry) {
        focus_list(list);
    }
}

/// The search key of the global mode in list focuses entry (its filter
/// field, an editable; None: none). app alive as long as entry.
pub fn list_search(app: *mut AppData, list: &impl IsA<gtk::Widget>, entry: Option<&gtk::Widget>) {
    let list = list.upcast_ref::<gtk::Widget>();
    let Some(entry) = entry else {
        clear_rust_data::<_, gtk::Widget>(list, LIST_SEARCH_KEY);
        return;
    };
    set_rust_data(list, LIST_SEARCH_KEY, Rc::new(entry.clone()));
    list.connect_map(|list| {
        let list = list.clone();
        glib::idle_add_local_once(move || list_mapped_idle(&list));
    });
    let weak_list = list.downgrade();
    add_keys(entry, true, move |ctrl, keyval, state| {
        // The list holds the field: it outlives the field's controller
        match (weak_list.upgrade(), ctrl.widget()) {
            (Some(list), Some(entry)) => list_filter_key(app, &list, &entry, keyval, state),
            _ => false,
        }
    });
}

// --- Wrappers for the callers holding raw pointers

type RawWidget = gtk::ffi::GtkWidget;

/// The widget, borrowed: no reference taken (a floating one stays floating)
///
/// # Safety
/// `ptr` is NULL or a widget alive for the call.
unsafe fn widget(ptr: *mut RawWidget) -> Option<glib::translate::Borrowed<gtk::Widget>> {
    (!ptr.is_null()).then(|| glib::translate::from_glib_borrow(ptr))
}

/// mark_nav()
///
/// # Safety
/// `w` is NULL or a widget.
pub unsafe fn focus_route_mark_nav(w: *mut RawWidget) {
    if let Some(w) = widget(w) {
        mark_nav(&*w);
    }
}

/// mark_focus()
///
/// # Safety
/// `w` is NULL or a widget.
pub unsafe fn focus_route_mark_focus(w: *mut RawWidget) {
    if let Some(w) = widget(w) {
        mark_focus(&*w);
    }
}

/// page_tab()
///
/// # Safety
/// `app` is NULL or the application's state, `page` NULL or a widget.
pub unsafe fn focus_route_page_tab(app: *mut AppData, page: *mut RawWidget) -> *mut EditorTab {
    widget(page).map_or(std::ptr::null_mut(), |p| page_tab(app, &p))
}

/// get(), with borrowed pointers
///
/// # Safety
/// `app` is NULL or the application's state; `info` writable.
pub unsafe fn focus_route_get(app: *mut AppData, info: *mut FocusInfo) {
    use glib::translate::ToGlibPtr;
    let f = get(app);
    *info = FocusInfo {
        area: f.area,
        focus: f.focus.as_ref().map_or(std::ptr::null_mut(), |w| w.to_glib_none().0),
        notebook: f.notebook.as_ref().map_or(std::ptr::null_mut(), |w| w.to_glib_none().0),
        page: f.page.as_ref().map_or(std::ptr::null_mut(), |w| w.to_glib_none().0),
        tab: f.tab,
        nav_keys: f.nav_keys.into(),
    };
}

/// focus_page()
///
/// # Safety
/// `app` is NULL or the application's state, `page` NULL or a widget.
pub unsafe fn focus_route_focus_page(app: *mut AppData, page: *mut RawWidget) {
    if let Some(p) = widget(page) {
        focus_page(app, &p);
    }
}

/// step_tab()
///
/// # Safety
/// `app` is NULL or the application's state, `nb` NULL or a notebook.
pub unsafe fn focus_route_step_tab(app: *mut AppData, nb: *mut gtk::ffi::GtkNotebook, step: c_int,
                                   focus: Gboolean) -> Gboolean {
    match widget(nb.cast()).as_deref().and_then(|w| w.downcast_ref::<gtk::Notebook>()) {
        Some(nb) => step_tab(app, nb, step, focus != 0).into(),
        None => FALSE,
    }
}

/// return_target(), as a new reference (or NULL)
///
/// # Safety
/// `app` is NULL or the application's state, `page` NULL or a widget.
pub unsafe fn focus_route_return_target(app: *mut AppData, page: *mut RawWidget) -> *mut RawWidget {
    use glib::translate::IntoGlibPtr;
    match widget(page).and_then(|p| return_target(app, &p)) {
        Some(t) => t.into_glib_ptr(),
        None => std::ptr::null_mut(),
    }
}

/// return_focus(): target is released here; closed may be gone already
///
/// # Safety
/// `target` is NULL or a reference handed over.
pub unsafe fn focus_route_return(app: *mut AppData, target: *mut RawWidget, closed: *mut RawWidget) {
    if target.is_null() {
        return;
    }
    let target: gtk::Widget = glib::translate::from_glib_full(target);
    return_to(app, Some(target), closed as usize);
}

/// hold_history()
///
/// # Safety
/// `app` is NULL or the application's state.
pub unsafe fn focus_route_hold_history(app: *mut AppData, hold: Gboolean) {
    hold_history(app, hold != 0);
}

/// preview_from()
///
/// # Safety
/// `app` is NULL or the application's state, `from` NULL or a widget.
pub unsafe fn focus_route_preview_from(app: *mut AppData, from: *mut RawWidget) {
    preview_from(app, widget(from).as_deref());
}

/// preview_back()
///
/// # Safety
/// `app` is NULL or the application's state.
pub unsafe fn focus_route_preview_back(app: *mut AppData) -> Gboolean {
    preview_back(app).into()
}

/// focus_changed()
///
/// # Safety
/// `app` is NULL or the application's state (alive while its idles run).
pub unsafe fn focus_route_focus_changed(app: *mut AppData) {
    focus_changed(app);
}

/// panel_action()
///
/// # Safety
/// `app` is NULL or the application's state, `w` NULL or a widget.
pub unsafe fn focus_route_panel_action(app: *mut AppData, w: *mut RawWidget, action: c_int) {
    panel_action(app, widget(w).as_deref(), action);
}

/// attach_notebook()
///
/// # Safety
/// `app` is NULL or the application's state (alive as long as notebook),
/// `notebook` NULL or a widget.
pub unsafe fn focus_route_attach_notebook(app: *mut AppData, notebook: *mut RawWidget) {
    if let Some(nb) = widget(notebook) {
        attach_notebook(app, &*nb);
    }
}

/// attach_list()
///
/// # Safety
/// `app` is NULL or the application's state (alive as long as list),
/// `list` NULL or a list widget, `selection` NULL or its model.
pub unsafe fn focus_route_attach_list(app: *mut AppData, list: *mut RawWidget,
                                      selection: *mut gtk::ffi::GtkSingleSelection) {
    if let (Some(list), false) = (widget(list), selection.is_null()) {
        let sel: gtk::SingleSelection = glib::translate::from_glib_none(selection);
        attach_list(app, &*list, &sel);
    }
}

/// list_search()
///
/// # Safety
/// `app` is NULL or the application's state (alive as long as entry),
/// `list` NULL or a list widget, `entry` NULL or an editable.
pub unsafe fn focus_route_list_search(app: *mut AppData, list: *mut RawWidget, entry: *mut RawWidget) {
    if let Some(list) = widget(list) {
        list_search(app, &*list, widget(entry).as_deref());
    }
}
