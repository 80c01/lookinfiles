//! Browser tabs (preview/browser.rs): web pages in the preview notebook
//! or the editor area, moved like an editor tab; back / forward / reload
//! buttons, an address bar and the page (web_engine.h). A page opened in a
//! new window becomes a new tab, addresses the engine does not show go to
//! the default application. Each workspace keeps its own browser tabs.

use crate::core::app_events::{
    app_emit, app_layout_begin, app_notice, APP_EVENT_CHROME_CHANGED, APP_EVENT_FOCUS_NEXT_PANEL,
    APP_EVENT_FOCUS_PREV_PANEL, APP_EVENT_LAYOUT_REBUILT,
};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::editor::editor_notebooks::{editor_page_set_movable, editor_remove_page};
use crate::editor::editor_tab_menu::editor_page_show_context_menu_extra;
use crate::gettext::{tr, tr_static};
use crate::preview::web_address::web_address_to_uri;
#[cfg(have_webview2)]
use crate::capi::web_engine::{
    web_engine_available, web_engine_can_go_back, web_engine_can_go_forward, web_engine_go_back,
    web_engine_go_forward, web_engine_is_loading, web_engine_load, web_engine_new, web_engine_progress,
    web_engine_reload, web_engine_stop, web_engine_title, web_engine_uri,
};
#[cfg(not(have_webview2))]
use crate::preview::web_engine::{
    web_engine_available, web_engine_can_go_back, web_engine_can_go_forward, web_engine_go_back,
    web_engine_go_forward, web_engine_is_loading, web_engine_load, web_engine_new, web_engine_progress,
    web_engine_reload, web_engine_stop, web_engine_title, web_engine_uri,
};
use crate::theme::icons::{icon_button_new, icon_button_set_content, icon_label_new};
use crate::theme::theme::theme_add_css;
use crate::widgets::focus_route::{focus_route_mark_focus, focus_route_return, focus_route_return_target, focus_route_step_tab};
use gtk4::ffi as gtk;
use gtk4::ffi::GtkWidget;
use gtk4::gdk;
use gtk4::glib;
use gtk4::glib::translate::{from_glib_borrow, from_glib_none, Borrowed, ToGlibPtr};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};
use crate::core::app_events::APP_EVENT_ADD_BOOKMARK;

type Gboolean = glib::ffi::gboolean;

/// WebEngineChange (web_engine.h)
const WEB_ENGINE_TITLE: c_uint = 1 << 0;
const WEB_ENGINE_URI: c_uint = 1 << 1;
const WEB_ENGINE_LOADING: c_uint = 1 << 2;
const WEB_ENGINE_PROGRESS: c_uint = 1 << 3;

/// WebEngineCallbacks (web_engine.h)
#[repr(C)]
struct Callbacks {
    changed: unsafe extern "C" fn(*mut c_void, c_uint),
    create: unsafe extern "C" fn(*mut c_void, *mut GtkWidget, *const c_char) -> *mut GtkWidget,
    ready_to_show: unsafe extern "C" fn(*mut c_void),
    close: unsafe extern "C" fn(*mut c_void),
    external: unsafe extern "C" fn(*mut c_void, *const c_char, Gboolean),
    notice: unsafe extern "C" fn(*mut c_void, *const c_char),
}

static ENGINE_CALLBACKS: Callbacks = Callbacks {
    changed: on_changed,
    create: on_create,
    ready_to_show: on_ready_to_show,
    close: on_view_close,
    external: on_external,
    notice: on_notice,
};

struct BrowserTab {
    app: *mut AppData,
    /// The notebook page (it owns the tab: the tab goes with it)
    page: glib::WeakRef<gtk4::Box>,
    /// web_engine.h
    view: glib::WeakRef<gtk4::Widget>,
    // Widgets used by the view's signals: referenced, since the view can
    // still notify while the page is being destroyed
    back_btn: gtk4::Button,
    forward_btn: gtk4::Button,
    reload_btn: gtk4::Button,
    /// Address bar
    entry: gtk4::Entry,
    /// Tab label (also kept while the page is detached)
    label: gtk4::Widget,
    /// The label's text
    title: gtk4::Label,
    /// reload_btn shows Stop
    loading: Cell<bool>,
}

thread_local! {
    /// The tabs, while their page lives
    static TABS: RefCell<Vec<Rc<BrowserTab>>> = const { RefCell::new(Vec::new()) };
}

impl BrowserTab {
    fn page(&self) -> Option<gtk4::Box> {
        self.page.upgrade()
    }

    /// The engine's view, NULL once it is gone
    fn view_ptr(&self) -> *mut GtkWidget {
        self.view.upgrade().map_or(null_mut(), |v| v.to_glib_none().0)
    }

    fn page_ptr(&self) -> *mut GtkWidget {
        self.page().map_or(null_mut(), |p| p.upcast_ref::<gtk4::Widget>().to_glib_none().0)
    }

    /// The engine's data pointer of the tab
    fn data(self: &Rc<Self>) -> *mut c_void {
        Rc::as_ptr(self) as *mut c_void
    }
}

/// The tab whose page is page
fn tab_of(page: &gtk4::Widget) -> Option<Rc<BrowserTab>> {
    TABS.with(|t| t.borrow().iter().find(|bt| bt.page().is_some_and(|p| p.upcast_ref::<gtk4::Widget>() == page)).cloned())
}

/// The tab of an engine's data pointer, None once it is gone
fn tab_from_data(data: *mut c_void) -> Option<Rc<BrowserTab>> {
    TABS.with(|t| t.borrow().iter().find(|bt| Rc::as_ptr(bt) as *mut c_void == data).cloned())
}

/// The tab of a raw page (NULL: none)
///
/// # Safety
/// `page` NULL or a widget.
unsafe fn tab_of_raw(page: *mut GtkWidget) -> Option<Rc<BrowserTab>> {
    if page.is_null() {
        return None;
    }
    let page: Borrowed<gtk4::Widget> = from_glib_borrow(page);
    tab_of(&page)
}

/// The default application for uri (the system browser for web pages)
///
/// # Safety
/// `app` the application's data.
unsafe fn launch_external(app: *mut AppData, uri: &CStr) {
    let launcher = gtk4::UriLauncher::new(uri.to_str().unwrap_or_default());
    let raw: *mut gtk::GtkUriLauncher = launcher.to_glib_none().0;
    crate::test_hooks::gtk_uri_launcher_launch(raw.cast(), (*app).window.cast(), null_mut(), null_mut(), null_mut());
}

/// TRUE when built with a web engine (browser tabs available)
pub extern "C" fn browser_available() -> Gboolean {
    // the C engine of Windows builds (capi) is an unsafe extern
    #[allow(unused_unsafe)]
    unsafe {
        web_engine_available()
    }
}

fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    // SAFETY: a C string
    unsafe {
        theme_add_css(
            c".browser-page { background-color: @bg_view; }.browser-page .browser-bar { padding: 3px 8px; background-color: @bg_bar; border-bottom: 1px solid @border; font-size: @size_bar; color: @fg; }.browser-page .browser-bar button { padding: 0 6px; border: none; min-height: 23px; }.browser-page .browser-bar entry { min-height: 22px; padding-top: 0; padding-bottom: 0; font-size: @size_normal; }"
                .as_ptr(),
        )
    };
}

/// The notebook holding page, if any
fn notebook_of(page: &gtk4::Widget) -> Option<gtk4::Notebook> {
    let nb = page.parent()?.ancestor(gtk4::Notebook::static_type())?.downcast::<gtk4::Notebook>().ok()?;
    nb.page_num(page).is_some().then_some(nb)
}

fn notebook_ptr(nb: &gtk4::Notebook) -> *mut gtk::GtkNotebook {
    nb.to_glib_none().0
}

/// The application's preview notebook
///
/// # Safety
/// `app` the application's data, its notebook set.
unsafe fn preview_notebook(app: *mut AppData) -> Borrowed<gtk4::Notebook> {
    from_glib_borrow((*app).notebook.cast::<gtk::GtkNotebook>())
}

/// The tab holding the keyboard focus
///
/// # Safety
/// `app` the application's data.
unsafe fn focused_tab(app: *mut AppData) -> Option<Rc<BrowserTab>> {
    if (*app).window.is_null() {
        return None;
    }
    let window: Borrowed<gtk4::Window> = from_glib_borrow((*app).window);
    let mut w = gtk4::prelude::GtkWindowExt::focus(&*window);
    while let Some(widget) = w {
        if let Some(bt) = tab_of(&widget) {
            return Some(bt);
        }
        w = widget.parent();
    }
    None
}

/// The browser pages of the preview notebook, in order
///
/// # Safety
/// `app` the application's data.
unsafe fn notebook_pages(app: *mut AppData) -> Vec<gtk4::Widget> {
    if (*app).notebook.is_null() {
        return Vec::new();
    }
    let nb = preview_notebook(app);
    (0..nb.n_pages()).filter_map(|i| nb.nth_page(Some(i))).filter(|p| tab_of(p).is_some()).collect()
}

fn focus_within(w: &impl IsA<gtk4::Widget>) -> bool {
    w.state_flags().contains(gtk4::StateFlags::FOCUS_WITHIN)
}

fn update_buttons(bt: &BrowserTab) {
    let view = bt.view_ptr();
    if view.is_null() {
        return;
    }
    // SAFETY: the engine's live view
    let (back, forward, loading) =
        unsafe { (web_engine_can_go_back(view) != 0, web_engine_can_go_forward(view) != 0, web_engine_is_loading(view) != 0) };
    bt.back_btn.set_sensitive(back);
    bt.forward_btn.set_sensitive(forward);
    if loading != bt.loading.get() {
        bt.loading.set(loading);
        let raw: *mut gtk::GtkButton = bt.reload_btn.to_glib_none().0;
        // SAFETY: a button, a C string
        unsafe { icon_button_set_content(raw.cast(), if loading { c"process-stop" } else { c"view-refresh" }.as_ptr(), null_mut()) };
        bt.reload_btn.set_tooltip_text(Some(&if loading { tr("Stop (Escape)") } else { tr("Reload (F5)") }.to_string_lossy()));
    }
    if !loading {
        bt.entry.set_progress_fraction(0.0);
    }
}

/// The page's address, None for none or about:blank
fn page_uri(bt: &BrowserTab) -> Option<Vec<u8>> {
    let view = bt.view_ptr();
    if view.is_null() {
        return None;
    }
    // SAFETY: the engine's live view; its address copied at once
    let uri = unsafe { crate::glib::cstr(web_engine_uri(view)) }?;
    (!uri.is_empty() && uri != b"about:blank").then(|| uri.to_vec())
}

fn page_title(bt: &BrowserTab) -> Option<Vec<u8>> {
    let view = bt.view_ptr();
    if view.is_null() {
        return None;
    }
    // SAFETY: the engine's live view; its title copied at once
    unsafe { crate::glib::cstr(web_engine_title(view)) }.map(<[u8]>::to_vec)
}

fn lossy(s: &[u8]) -> String {
    String::from_utf8_lossy(s).into_owned()
}

/// The address bar shows the page's URI, unless it is being edited
fn show_address(bt: &BrowserTab) {
    bt.entry.set_text(&lossy(&page_uri(bt).unwrap_or_default()));
}

fn update_title(bt: &BrowserTab) {
    let text = page_title(bt).filter(|t| !t.is_empty()).or_else(|| page_uri(bt)).map(|t| lossy(&t))
        .unwrap_or_else(|| tr("New Tab").to_string_lossy().into_owned());
    bt.title.set_text(&text);
    bt.label.set_tooltip_text(Some(&text));
}

fn on_progress(bt: &BrowserTab) {
    let view = bt.view_ptr();
    if view.is_null() {
        return;
    }
    // SAFETY: the engine's live view
    let p = unsafe { web_engine_progress(view) };
    bt.entry.set_progress_fraction(if bt.loading.get() && p < 1.0 { p } else { 0.0 });
}

unsafe extern "C" fn on_changed(data: *mut c_void, what: c_uint) {
    let Some(bt) = tab_from_data(data) else { return };
    if what & WEB_ENGINE_URI != 0 && !focus_within(&bt.entry) {
        show_address(&bt);
    }
    if what & (WEB_ENGINE_URI | WEB_ENGINE_TITLE) != 0 {
        update_title(&bt);
    }
    if what & WEB_ENGINE_LOADING != 0 {
        update_buttons(&bt);
    }
    if what & WEB_ENGINE_PROGRESS != 0 {
        on_progress(&bt);
    }
}

/// The preview panel holds the tabs: show it when hidden
///
/// # Safety
/// `app` the application's data.
unsafe fn show_preview_panel(app: *mut AppData) {
    if (*app).viewer_box.is_null() {
        return;
    }
    let viewer: Borrowed<gtk4::Widget> = from_glib_borrow((*app).viewer_box);
    if viewer.is_visible() {
        return;
    }
    app_layout_begin(app);
    viewer.set_visible(true);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    app_emit(app, APP_EVENT_LAYOUT_REBUILT);
}

fn show_tab(bt: &BrowserTab, focus_page: bool) {
    let app = bt.app;
    let Some(page) = bt.page() else { return };
    let Some(nb) = notebook_of(page.upcast_ref()) else { return };
    // SAFETY: the application's data
    if unsafe { notebook_ptr(&nb).cast() == (*app).notebook } {
        // SAFETY: as above
        unsafe { show_preview_panel(app) };
    }
    nb.set_current_page(nb.page_num(&page));
    if focus_page {
        if let Some(view) = bt.view.upgrade() {
            view.grab_focus();
        }
    } else {
        bt.entry.grab_focus();
    }
}

/// Put the page in nb (None: the preview notebook) at position (None:
/// last); it moves like an editor tab (drag, Ctrl+Alt+Arrow, its menu)
///
/// # Safety
/// `app` the application's data.
unsafe fn insert_page(app: *mut AppData, bt: &BrowserTab, nb: Option<&gtk4::Notebook>, position: Option<u32>) {
    let Some(page) = bt.page() else { return };
    let preview;
    let nb = match nb {
        Some(nb) => nb,
        None => {
            preview = preview_notebook(app);
            &*preview
        }
    };
    nb.insert_page(&page, Some(&bt.label), position);
    nb.set_tab_reorderable(&page, true);
    nb.set_tab_detachable(&page, true);
    app_emit(app, APP_EVENT_CHROME_CHANGED); // the split button shows with a tab
}

/// Take the page out of its notebook (the caller keeps it)
fn detach_page(page: &gtk4::Widget) {
    if let Some(root) = page.root() {
        if root.focus().is_some_and(|f| f.is_ancestor(page)) {
            root.set_focus(None::<&gtk4::Widget>);
        }
    }
    if let Some(nb) = notebook_of(page) {
        nb.remove_page(nb.page_num(page));
    }
}

/// Take the tab out of its notebook (the page and the tab are freed), or
/// of the hidden workspace keeping it
fn close_tab(bt: &BrowserTab) {
    let app = bt.app;
    let Some(closed) = bt.page() else { return };
    let closed: gtk4::Widget = closed.upcast();
    let raw: *mut GtkWidget = closed.to_glib_none().0;
    let nb = notebook_of(&closed);
    // SAFETY: the application's data; the page referenced while it is closed
    unsafe {
        let window = (*app).window;
        if nb.is_some() && !window.is_null() && closed.root().is_some_and(|r| {
            let r: *mut gtk::GtkRoot = r.to_glib_none().0;
            r.cast::<c_void>() == window.cast()
        }) {
            let focus_back = focus_route_return_target(app, raw);
            editor_remove_page(app, raw); // an editor notebook left empty goes
            focus_route_return(app, focus_back, raw);
        } else if let Some(nb) = nb {
            // In the editor panel of a hidden workspace: a notebook left empty
            // goes when the workspace shows again
            nb.remove_page(nb.page_num(&closed));
        } else {
            let n = (*app).num_workspaces.clamp(0, (&(*app).workspaces).len() as c_int);
            for i in 0..n as usize {
                let kept = (&(*app).workspaces)[i].browser_pages;
                if !kept.is_null() {
                    glib::ffi::g_ptr_array_remove(kept.cast(), raw.cast());
                }
            }
        }
    }
}

unsafe extern "C" fn on_view_close(data: *mut c_void) {
    // window.close() of the page: closed once its signal is over
    let Some(page) = tab_from_data(data).and_then(|bt| bt.page()) else { return };
    glib::idle_add_local_once(move || {
        if let Some(bt) = tab_of(page.upcast_ref()) {
            close_tab(&bt);
        }
    });
}

/// A link or script opens a new window: a new tab after this one, shown
/// once the engine is ready
unsafe extern "C" fn on_create(data: *mut c_void, view: *mut GtkWidget, _uri: *const c_char) -> *mut GtkWidget {
    let Some(bt) = tab_from_data(data) else { return null_mut() };
    let app = bt.app;
    let (nt, _page) = tab_new(app, view);
    let nb = bt.page().and_then(|p| notebook_of(p.upcast_ref()));
    let at = match (&nb, bt.page()) {
        (Some(nb), Some(p)) => nb.page_num(&p).map(|i| i + 1),
        _ => None,
    };
    insert_page(app, &nt, nb.as_ref(), at);
    nt.view_ptr()
}

unsafe extern "C" fn on_ready_to_show(data: *mut c_void) {
    if let Some(bt) = tab_from_data(data) {
        show_tab(&bt, true);
    }
}

/// An address the tab does not show: its application
unsafe extern "C" fn on_external(data: *mut c_void, uri: *const c_char, not_shown: Gboolean) {
    let Some(bt) = tab_from_data(data) else { return };
    let Some(uri) = crate::glib::cstr(uri) else { return };
    if not_shown != 0 {
        let msg = crate::glib::cstring(&crate::glib::printf_s(&tr("Not shown in the tab, opened with the default application: %s"), uri));
        app_notice(bt.app, msg.as_ptr(), 0);
    }
    launch_external(bt.app, &crate::glib::cstring(uri));
}

unsafe extern "C" fn on_notice(data: *mut c_void, message: *const c_char) {
    if let Some(bt) = tab_from_data(data) {
        app_notice(bt.app, message, 0);
    }
}

fn go_to_address(bt: &BrowserTab) {
    let Some(uri) = web_address_to_uri(bt.entry.text().as_bytes()) else { return };
    let view = bt.view_ptr();
    if view.is_null() {
        return;
    }
    let uri = crate::glib::cstring(&uri);
    // SAFETY: the engine's live view, a C string
    unsafe { web_engine_load(view, uri.as_ptr()) };
    if let Some(view) = bt.view.upgrade() {
        view.grab_focus();
    }
}

fn reload_or_stop(bt: &BrowserTab) {
    let view = bt.view_ptr();
    if view.is_null() {
        return;
    }
    // SAFETY: the engine's live view
    unsafe {
        if web_engine_is_loading(view) != 0 {
            web_engine_stop(view);
        } else {
            web_engine_reload(view);
        }
    }
}

/// web_engine_go_back() or web_engine_go_forward() of the tab
fn go(bt: &BrowserTab, back: bool) {
    let view = bt.view_ptr();
    if view.is_null() {
        return;
    }
    // SAFETY: the engine's live view
    unsafe {
        if back {
            web_engine_go_back(view);
        } else {
            web_engine_go_forward(view);
        }
    }
}

unsafe extern "C" fn on_menu_close(child: *mut GtkWidget, _data: *mut c_void) {
    if let Some(bt) = tab_of_raw(child) {
        close_tab(&bt);
    }
}

/// Add Bookmark… of the tab menu: the page's address, named after its title
unsafe extern "C" fn on_menu_bookmark(child: *mut GtkWidget, _data: *mut c_void) {
    let Some(bt) = tab_of_raw(child) else { return };
    let view = bt.view_ptr();
    let uri = if view.is_null() { None } else { crate::glib::cstr(web_engine_uri(view)).filter(|u| !u.is_empty()) };
    let Some(uri) = uri.map(<[u8]>::to_vec) else {
        app_notice(bt.app, tr("This tab has no page to bookmark").as_ptr(), 0);
        return;
    };
    let title = page_title(&bt);
    let app = bt.app;
    // After the context menu is gone: the bookmark dialog is modal
    glib::idle_add_local_once(move || {
        // SAFETY: the application's data (it outlives its tabs); its strings
        // are g_malloc'd
        unsafe {
            glib::ffi::g_free((*app).bookmark_add_target.cast());
            glib::ffi::g_free((*app).bookmark_add_name.cast());
            (*app).bookmark_add_target = crate::glib::strdup(&uri);
            (*app).bookmark_add_name = title.map_or(null_mut(), |t| crate::glib::strdup(&t));
            app_emit(app, APP_EVENT_ADD_BOOKMARK);
        }
    });
}

/// Keys of the tab, before the page gets them: Ctrl+L, F5, Escape, and the
/// tab / panel keys that have a modifier or are function keys (the page
/// keeps every key it could type)
fn on_key(bt: &BrowserTab, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    use gdk::ModifierType as M;
    let app = bt.app;
    let mods = state & (M::CONTROL_MASK | M::SHIFT_MASK | M::ALT_MASK);
    let page_nb = || bt.page().and_then(|p| notebook_of(p.upcast_ref()));
    if mods == M::CONTROL_MASK && (keyval == gdk::Key::l || keyval == gdk::Key::L) {
        bt.entry.grab_focus();
        bt.entry.select_region(0, -1);
        return glib::Propagation::Stop;
    }
    if mods.is_empty() && keyval == gdk::Key::F5 {
        let view = bt.view_ptr();
        if !view.is_null() {
            // SAFETY: the engine's live view
            unsafe { web_engine_reload(view) };
        }
        return glib::Propagation::Stop;
    }
    if mods.is_empty() && keyval == gdk::Key::Escape {
        if focus_within(&bt.entry) {
            show_address(bt);
            if let Some(view) = bt.view.upgrade() {
                view.grab_focus();
            }
            return glib::Propagation::Stop;
        }
        let view = bt.view_ptr();
        // SAFETY: the engine's live view
        if !view.is_null() && unsafe { web_engine_is_loading(view) } != 0 {
            // SAFETY: as above
            unsafe { web_engine_stop(view) };
            return glib::Propagation::Stop;
        }
        return glib::Propagation::Proceed;
    }
    if mods - M::SHIFT_MASK == M::CONTROL_MASK && (keyval == gdk::Key::Tab || keyval == gdk::Key::ISO_Left_Tab) {
        let step = if keyval == gdk::Key::ISO_Left_Tab || mods.contains(M::SHIFT_MASK) { -1 } else { 1 };
        if let Some(nb) = page_nb() {
            // SAFETY: the application's data, a notebook
            unsafe { focus_route_step_tab(app, notebook_ptr(&nb), step, 1) };
        }
        return glib::Propagation::Stop;
    }
    if mods == M::CONTROL_MASK && (keyval == gdk::Key::Page_Down || keyval == gdk::Key::Page_Up) {
        if let Some(nb) = page_nb() {
            // SAFETY: the application's data, a notebook
            unsafe { focus_route_step_tab(app, notebook_ptr(&nb), if keyval == gdk::Key::Page_Down { 1 } else { -1 }, 1) };
        }
        return glib::Propagation::Stop;
    }
    if (mods - M::SHIFT_MASK).is_empty() && keyval == gdk::Key::F6 {
        // SAFETY: the application's data
        unsafe { app_emit(app, if mods.contains(M::SHIFT_MASK) { APP_EVENT_FOCUS_PREV_PANEL } else { APP_EVENT_FOCUS_NEXT_PANEL }) };
        return glib::Propagation::Stop;
    }
    glib::Propagation::Proceed
}

/// A button of the bar
fn bar_button(bar: &gtk4::Box, icon: &CStr, tooltip: &CStr) -> gtk4::Button {
    // SAFETY: C strings; a new floating button, sunk by the reference taken
    let btn: gtk4::Widget = unsafe { from_glib_none(icon_button_new(icon.as_ptr(), tooltip.as_ptr())) };
    bar.append(&btn);
    btn.downcast().expect("a button")
}

/// A signal handler calling f on the tab, held weakly (the tab lives with
/// its page)
fn on_tab<W>(bt: &Rc<BrowserTab>, f: fn(&BrowserTab)) -> impl Fn(&W) + 'static {
    let weak: Weak<BrowserTab> = Rc::downgrade(bt);
    move |_| {
        if let Some(bt) = weak.upgrade() {
            f(&bt)
        }
    }
}

/// A new tab, not yet in the notebook, and its page (to hold until it is
/// in one); related: the page that opened it
///
/// # Safety
/// `app` the application's data; `related` NULL or an engine view.
unsafe fn tab_new(app: *mut AppData, related: *mut GtkWidget) -> (Rc<BrowserTab>, gtk4::Box) {
    ensure_css();
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    page.add_css_class("browser-page");
    page.set_hexpand(true);
    page.set_vexpand(true);

    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bar.add_css_class("browser-bar");
    let back_btn = bar_button(&bar, c"go-previous", &tr("Back"));
    let forward_btn = bar_button(&bar, c"go-next", &tr("Forward"));
    let reload_btn = bar_button(&bar, c"view-refresh", &tr("Reload (F5)"));
    let entry = gtk4::Entry::new();
    entry.set_placeholder_text(Some(&tr("Address, file path or search").to_string_lossy()));
    entry.set_input_purpose(gtk4::InputPurpose::Url);
    entry.set_tooltip_text(Some(&tr("Address or words to search (Ctrl+L)").to_string_lossy()));
    entry.set_hexpand(true);
    bar.append(&entry);
    page.append(&bar);

    let label: gtk4::Widget = from_glib_none(icon_label_new(c"globe".as_ptr(), tr("New Tab").as_ptr()));
    let title: gtk4::Label = label.last_child().and_then(|t| t.downcast().ok()).expect("the label's text");
    let bt = Rc::new(BrowserTab {
        app,
        page: page.downgrade(),
        view: glib::WeakRef::new(),
        back_btn,
        forward_btn,
        reload_btn,
        entry,
        label,
        title,
        loading: Cell::new(false),
    });
    TABS.with(|t| t.borrow_mut().push(bt.clone()));
    let data = bt.data();
    // The tab goes with its page (out of the list first: freeing it can
    // unreference widgets)
    page.add_weak_ref_notify_local(move || {
        let gone = TABS.with(|t| {
            let mut t = t.borrow_mut();
            t.iter().position(|b| b.data() == data).map(|i| t.remove(i))
        });
        drop(gone);
    });
    bt.back_btn.connect_clicked(on_tab(&bt, |bt| go(bt, true)));
    bt.forward_btn.connect_clicked(on_tab(&bt, |bt| go(bt, false)));
    bt.reload_btn.connect_clicked(on_tab(&bt, reload_or_stop));
    bt.entry.connect_activate(on_tab(&bt, go_to_address));

    let view_raw = web_engine_new(related, (&ENGINE_CALLBACKS as *const Callbacks).cast(), data);
    let view: gtk4::Widget = from_glib_none(view_raw);
    bt.view.set(Some(&view));
    view.set_hexpand(true);
    view.set_vexpand(true);
    focus_route_mark_focus(view_raw);
    // The mouse's back / forward buttons
    let side = gtk4::GestureClick::new();
    side.set_button(0);
    side.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = Rc::downgrade(&bt);
    side.connect_pressed(move |gesture, _, _, _| {
        let Some(bt) = weak.upgrade() else { return };
        let raw: *mut gtk::GtkGestureClick = gesture.to_glib_none().0;
        // SAFETY: a live gesture
        let button = unsafe { crate::test_hooks::gtk_gesture_single_get_current_button(raw.cast()) };
        if button != 8 && button != 9 {
            gesture.set_state(gtk4::EventSequenceState::Denied);
            return;
        }
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        go(&bt, button == 8);
    });
    view.add_controller(side);
    page.append(&view);

    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = Rc::downgrade(&bt);
    keys.connect_key_pressed(move |_, keyval, _, state| {
        weak.upgrade().map_or(glib::Propagation::Proceed, |bt| on_key(&bt, keyval, state))
    });
    page.add_controller(keys);

    editor_page_set_movable(page.upcast_ref::<gtk4::Widget>().to_glib_none().0);

    bt.title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    bt.title.set_width_chars(12); // minimum width when tabs are crowded
    bt.title.set_max_width_chars(24);
    let mclick = gtk4::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    let weak = Rc::downgrade(&bt);
    mclick.connect_released(move |gesture, _, _, _| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        if let Some(bt) = weak.upgrade() {
            close_tab(&bt);
        }
    });
    bt.label.add_controller(mclick);
    // The tab menu, as for an editor tab: add a bookmark, move, close
    let rclick = gtk4::GestureClick::new();
    rclick.set_button(gdk::BUTTON_SECONDARY);
    let weak = Rc::downgrade(&bt);
    rclick.connect_pressed(move |gesture, _, _, _| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        let Some(bt) = weak.upgrade() else { return };
        let label: *mut GtkWidget = bt.label.to_glib_none().0;
        // SAFETY: the application's data, the page and its label; C strings
        unsafe {
            editor_page_show_context_menu_extra(bt.app, bt.page_ptr(), label, Some(on_menu_close), null_mut(),
                                                tr_static("Add Bookmark…"), Some(on_menu_bookmark))
        };
    });
    bt.label.add_controller(rclick);

    update_buttons(&bt);
    (bt, page)
}

/// No engine: an address goes to the default browser, an empty tab says why
///
/// # Safety
/// `app` the application's data.
unsafe fn open_without_engine(app: *mut AppData, uri: Option<&CStr>) {
    if let Some(uri) = uri {
        launch_external(app, uri);
        return;
    }
    #[cfg(windows)]
    app_notice(app, tr_static("Browser tabs need the Microsoft Edge WebView2 Runtime and WebView2Loader.dll next to the program"), 0);
    #[cfg(not(windows))]
    app_notice(app, tr_static("Browser tabs need WebKitGTK 6.0 (install libwebkitgtk-6.0-dev and rebuild)"), 0);
}

/// The notebook nb (NULL: none)
///
/// # Safety
/// `nb` NULL or a notebook.
unsafe fn notebook_arg(nb: *mut gtk::GtkNotebook) -> Option<gtk4::Notebook> {
    (!nb.is_null()).then(|| from_glib_none(nb))
}

/// Load uri in the tab, shown in its address bar
fn load(bt: &BrowserTab, uri: &CStr) {
    let view = bt.view_ptr();
    if !view.is_null() {
        // SAFETY: the engine's live view, a C string
        unsafe { web_engine_load(view, uri.as_ptr()) };
    }
    bt.entry.set_text(&uri.to_string_lossy());
}

/// Open uri in a new browser tab, shown with the focus in the page (NULL:
/// an empty tab, the focus in the address bar)
///
/// # Safety
/// `app` NULL or the application's data; uri NULL or a C string.
pub unsafe extern "C" fn browser_open(app: *mut AppData, uri: *const c_char) {
    if app.is_null() {
        return;
    }
    let uri = (!uri.is_null()).then(|| CStr::from_ptr(uri));
    if web_engine_available() == 0 {
        open_without_engine(app, uri);
        return;
    }
    if (*app).notebook.is_null() {
        return;
    }
    let (bt, _page) = tab_new(app, null_mut());
    insert_page(app, &bt, None, None);
    if let Some(uri) = uri {
        load(&bt, uri);
    }
    show_tab(&bt, uri.is_some());
}

/// An empty browser tab, last page of nb (NULL: the preview notebook)
///
/// # Safety
/// `app` NULL or the application's data; nb NULL or a notebook.
pub unsafe extern "C" fn browser_new_tab_in(app: *mut AppData, nb: *mut gtk::GtkNotebook) {
    if app.is_null() {
        return;
    }
    if web_engine_available() == 0 {
        open_without_engine(app, None);
        return;
    }
    if (*app).notebook.is_null() {
        return;
    }
    let (bt, _page) = tab_new(app, null_mut());
    insert_page(app, &bt, notebook_arg(nb).as_ref(), None);
    show_tab(&bt, false);
}

/// The address of the browser tab page, NULL when page is not a browser
/// tab or shows no page yet
///
/// # Safety
/// `page` NULL or a widget.
pub unsafe extern "C" fn browser_page_uri(page: *mut GtkWidget) -> *const c_char {
    let Some(bt) = tab_of_raw(page) else { return std::ptr::null() };
    if page_uri(&bt).is_none() {
        return std::ptr::null();
    }
    // the engine's string, alive as long as the page shows it
    web_engine_uri(bt.view_ptr())
}

/// A new browser tab loading uri, last page of nb, not shown
///
/// # Safety
/// `app` NULL or the application's data; uri NULL or a C string; nb NULL
/// or a notebook.
pub unsafe extern "C" fn browser_open_in(app: *mut AppData, uri: *const c_char, nb: *mut gtk::GtkNotebook) -> *mut GtkWidget {
    if app.is_null() || (*app).notebook.is_null() || uri.is_null() || nb.is_null() || web_engine_available() == 0 {
        return null_mut();
    }
    let (bt, _page) = tab_new(app, null_mut());
    insert_page(app, &bt, notebook_arg(nb).as_ref(), None);
    load(&bt, CStr::from_ptr(uri));
    bt.page_ptr()
}

/// Close the browser tab with the focus, else the one shown as the current
/// page of the preview notebook (Ctrl+W); TRUE if it was closed
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn browser_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return glib::ffi::GFALSE;
    }
    let mut bt = focused_tab(app);
    if bt.is_none() && !(*app).notebook.is_null() {
        // Else the current page of the preview notebook
        let nb = preview_notebook(app);
        let page = nb.current_page().and_then(|i| nb.nth_page(Some(i)));
        bt = page.filter(|p| p.is_mapped()).and_then(|p| tab_of(&p));
    }
    let Some(bt) = bt else { return glib::ffi::GFALSE };
    close_tab(&bt);
    glib::ffi::GTRUE
}

unsafe extern "C" fn unref_page(data: *mut c_void) {
    glib::gobject_ffi::g_object_unref(data.cast());
}

/// The browser tabs of the workspace left are put aside
///
/// # Safety
/// `app` NULL or the application's data; ws NULL or one of its workspaces.
pub unsafe extern "C" fn browser_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let pages = notebook_pages(app);
    if !pages.is_empty() && (*ws).browser_pages.is_null() {
        (*ws).browser_pages = glib::ffi::g_ptr_array_new_with_free_func(Some(unref_page)).cast();
    }
    for page in pages {
        detach_page(&page);
        let owned: *mut GtkWidget = page.to_glib_full();
        glib::ffi::g_ptr_array_add((*ws).browser_pages.cast(), owned.cast());
    }
}

/// The browser tabs of the workspace shown come back
///
/// # Safety
/// As browser_workspace_hidden().
pub unsafe extern "C" fn browser_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).browser_pages.is_null() {
        return;
    }
    let pages: *mut glib::ffi::GPtrArray = (*ws).browser_pages.cast();
    (*ws).browser_pages = null_mut();
    for &page in crate::glib::ptr_array_items::<GtkWidget>(pages.cast()) {
        if let Some(bt) = tab_of_raw(page) {
            if !(*app).notebook.is_null() {
                insert_page(app, &bt, None, None);
            }
        }
    }
    glib::ffi::g_ptr_array_unref(pages);
}

/// A workspace is removed: its browser tabs go
///
/// # Safety
/// As browser_workspace_hidden().
pub unsafe extern "C" fn browser_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let cur = (*app).current_ws;
    if cur >= 0 && cur < (*app).num_workspaces && (cur as usize) < (&(*app).workspaces).len()
        && std::ptr::eq(ws, &(&(*app).workspaces)[cur as usize])
    {
        for page in notebook_pages(app) {
            detach_page(&page);
        }
    }
    if !(*ws).browser_pages.is_null() {
        glib::ffi::g_ptr_array_unref((*ws).browser_pages.cast());
        (*ws).browser_pages = null_mut();
    }
}
