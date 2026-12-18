//! Browser tabs (src/preview/browser.h): web pages in the preview notebook
//! or the editor area, moved like an editor tab; back / forward / reload
//! buttons, an address bar and the page (web_engine.h). A page opened in a
//! new window becomes a new tab, addresses the engine does not show go to
//! the default application. Each workspace keeps its own browser tabs.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_events::{
    app_emit, app_layout_begin, app_notice, APP_EVENT_CHROME_CHANGED, APP_EVENT_FOCUS_NEXT_PANEL,
    APP_EVENT_FOCUS_PREV_PANEL, APP_EVENT_LAYOUT_REBUILT,
};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::editor::editor_notebooks::{editor_page_set_movable, editor_remove_page};
use crate::editor::editor_tab_menu::editor_page_show_context_menu_extra;
use crate::gettext::tr_static;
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
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

type Gboolean = glib::gboolean;

const PAGE_KEY: &CStr = c"lookin-browser";
/// APP_EVENT_ADD_BOOKMARK (app_events.h)
const APP_EVENT_ADD_BOOKMARK: c_int = 16;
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
    /// The notebook page
    page: *mut GtkWidget,
    /// web_engine.h
    view: *mut GtkWidget,
    // Widgets used by the view's signals: referenced, since the view can
    // still notify while the page is being destroyed
    back_btn: *mut GtkWidget,
    forward_btn: *mut GtkWidget,
    reload_btn: *mut GtkWidget,
    /// Address bar
    entry: *mut GtkWidget,
    /// Tab label (also kept while the page is detached)
    label: *mut GtkWidget,
    /// The label's text
    title: *mut GtkWidget,
    /// reload_btn shows Stop
    loading: bool,
}

/// g_signal_connect() of a handler of any signature
unsafe fn connect<F: Copy>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) {
    assert!(std::mem::size_of::<F>() == std::mem::size_of::<unsafe extern "C" fn()>());
    let h = std::mem::transmute_copy::<F, unsafe extern "C" fn()>(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(h), data, None, 0);
}

/// The default application for uri (the system browser for web pages)
unsafe fn launch_external(app: *mut AppData, uri: *const c_char) {
    let launcher = gtk::gtk_uri_launcher_new(uri);
    crate::test_hooks::gtk_uri_launcher_launch(launcher.cast(), (*app).window.cast(), null_mut(), null_mut(), null_mut());
    gobject::g_object_unref(launcher.cast());
}

/// TRUE when built with a web engine (browser tabs available)
#[no_mangle]
pub extern "C" fn browser_available() -> Gboolean {
    // the C engine of Windows builds (capi) is an unsafe extern
    #[allow(unused_unsafe)]
    unsafe {
        web_engine_available()
    }
}

unsafe fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    theme_add_css(
        c".browser-page { background-color: @bg_view; }.browser-page .browser-bar { padding: 3px 8px; background-color: @bg_bar; border-bottom: 1px solid @border; font-size: @size_bar; color: @fg; }.browser-page .browser-bar button { padding: 0 6px; border: none; min-height: 23px; }.browser-page .browser-bar entry { min-height: 22px; padding-top: 0; padding-bottom: 0; font-size: @size_normal; }"
            .as_ptr(),
    );
}

unsafe fn tab_of(page: *mut GtkWidget) -> *mut BrowserTab {
    if page.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(page.cast(), PAGE_KEY.as_ptr()).cast()
    }
}

/// The notebook holding page, or NULL
unsafe fn notebook_of(page: *mut GtkWidget) -> *mut gtk::GtkNotebook {
    let parent = gtk::gtk_widget_get_parent(page);
    let nb = if parent.is_null() { null_mut() } else { gtk::gtk_widget_get_ancestor(parent, gtk::gtk_notebook_get_type()) };
    if !nb.is_null() && gtk::gtk_notebook_page_num(nb.cast(), page) >= 0 {
        nb.cast()
    } else {
        null_mut()
    }
}

/// The tab holding the keyboard focus, or NULL
unsafe fn focused_tab(app: *mut AppData) -> *mut BrowserTab {
    let mut w = if (*app).window.is_null() { null_mut() } else { gtk::gtk_window_get_focus((*app).window) };
    while !w.is_null() {
        let bt = tab_of(w);
        if !bt.is_null() {
            return bt;
        }
        w = gtk::gtk_widget_get_parent(w);
    }
    null_mut()
}

unsafe fn clear_object(slot: &mut *mut GtkWidget) {
    if !slot.is_null() {
        gobject::g_object_unref((*slot).cast());
        *slot = null_mut();
    }
}

unsafe extern "C" fn tab_free(data: *mut c_void) {
    let mut bt = Box::from_raw(data.cast::<BrowserTab>());
    clear_object(&mut bt.back_btn);
    clear_object(&mut bt.forward_btn);
    clear_object(&mut bt.reload_btn);
    clear_object(&mut bt.entry);
    clear_object(&mut bt.title);
    clear_object(&mut bt.label);
}

/// The browser pages of the preview notebook, in order
unsafe fn notebook_pages(app: *mut AppData) -> Vec<*mut GtkWidget> {
    let mut pages = Vec::new();
    if (*app).notebook.is_null() {
        return pages;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let n = gtk::gtk_notebook_get_n_pages(nb);
    for i in 0..n {
        let page = gtk::gtk_notebook_get_nth_page(nb, i);
        if !tab_of(page).is_null() {
            pages.push(page);
        }
    }
    pages
}

unsafe fn focus_within(w: *mut GtkWidget) -> bool {
    gtk::gtk_widget_get_state_flags(w) & gtk::GTK_STATE_FLAG_FOCUS_WITHIN != 0
}

unsafe fn update_buttons(bt: *mut BrowserTab) {
    gtk::gtk_widget_set_sensitive((*bt).back_btn, web_engine_can_go_back((*bt).view));
    gtk::gtk_widget_set_sensitive((*bt).forward_btn, web_engine_can_go_forward((*bt).view));
    let loading = web_engine_is_loading((*bt).view) != 0;
    if loading != (*bt).loading {
        (*bt).loading = loading;
        icon_button_set_content((*bt).reload_btn,
                                if loading { c"process-stop".as_ptr() } else { c"view-refresh".as_ptr() }, null_mut());
        gtk::gtk_widget_set_tooltip_text((*bt).reload_btn,
                                         if loading { tr_static("Stop (Escape)") } else { tr_static("Reload (F5)") });
    }
    if !loading {
        gtk::gtk_entry_set_progress_fraction((*bt).entry.cast(), 0.0);
    }
}

fn is_blank(uri: *const c_char) -> bool {
    // SAFETY: uri is a C string here
    unsafe { glib::g_strcmp0(uri, c"about:blank".as_ptr()) == 0 }
}

/// The address bar shows the page's URI, unless it is being edited
unsafe fn show_address(bt: *mut BrowserTab) {
    let mut uri = web_engine_uri((*bt).view);
    if uri.is_null() || is_blank(uri) {
        uri = c"".as_ptr();
    }
    gtk::gtk_editable_set_text((*bt).entry.cast(), uri);
}

unsafe fn update_title(bt: *mut BrowserTab) {
    let title = web_engine_title((*bt).view);
    let uri = web_engine_uri((*bt).view);
    let text = if !title.is_null() && *title != 0 {
        title
    } else if !uri.is_null() && *uri != 0 && !is_blank(uri) {
        uri
    } else {
        tr_static("New Tab")
    };
    gtk::gtk_label_set_text((*bt).title.cast(), text);
    gtk::gtk_widget_set_tooltip_text((*bt).label, text);
}

unsafe fn on_progress(bt: *mut BrowserTab) {
    let p = web_engine_progress((*bt).view);
    gtk::gtk_entry_set_progress_fraction((*bt).entry.cast(), if (*bt).loading && p < 1.0 { p } else { 0.0 });
}

unsafe extern "C" fn on_changed(data: *mut c_void, what: c_uint) {
    let bt: *mut BrowserTab = data.cast();
    if what & WEB_ENGINE_URI != 0 && !focus_within((*bt).entry) {
        show_address(bt);
    }
    if what & (WEB_ENGINE_URI | WEB_ENGINE_TITLE) != 0 {
        update_title(bt);
    }
    if what & WEB_ENGINE_LOADING != 0 {
        update_buttons(bt);
    }
    if what & WEB_ENGINE_PROGRESS != 0 {
        on_progress(bt);
    }
}

/// The preview panel holds the tabs: show it when hidden
unsafe fn show_preview_panel(app: *mut AppData) {
    if (*app).viewer_box.is_null() || gtk::gtk_widget_get_visible((*app).viewer_box) != 0 {
        return;
    }
    app_layout_begin(app);
    gtk::gtk_widget_set_visible((*app).viewer_box, 1);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    app_emit(app, APP_EVENT_LAYOUT_REBUILT);
}

unsafe fn show_tab(bt: *mut BrowserTab, focus_page: bool) {
    let app = (*bt).app;
    let nb = notebook_of((*bt).page);
    if nb.is_null() {
        return;
    }
    if nb.cast() == (*app).notebook {
        show_preview_panel(app);
    }
    gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, (*bt).page));
    if focus_page {
        gtk::gtk_widget_grab_focus((*bt).view);
    } else {
        gtk::gtk_widget_grab_focus((*bt).entry);
    }
}

/// Put the page in nb (NULL: the preview notebook) at position (-1: last);
/// it moves like an editor tab (drag, Ctrl+Alt+Arrow, its menu)
unsafe fn insert_page(app: *mut AppData, bt: *mut BrowserTab, nb: *mut gtk::GtkNotebook, position: c_int) {
    let nb = if nb.is_null() { (*app).notebook.cast::<gtk::GtkNotebook>() } else { nb };
    gtk::gtk_notebook_insert_page(nb, (*bt).page, (*bt).label, position);
    gtk::gtk_notebook_set_tab_reorderable(nb, (*bt).page, 1);
    gtk::gtk_notebook_set_tab_detachable(nb, (*bt).page, 1);
    app_emit(app, APP_EVENT_CHROME_CHANGED); // the split button shows with a tab
}

/// Take the page out of the notebook: an owned ref
unsafe fn detach_page(page: *mut GtkWidget) -> *mut GtkWidget {
    let root = gtk::gtk_widget_get_root(page);
    let focus = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
    if !focus.is_null() && gtk::gtk_widget_is_ancestor(focus, page) != 0 {
        gtk::gtk_root_set_focus(root, null_mut());
    }
    gobject::g_object_ref(page.cast());
    let nb = notebook_of(page);
    if !nb.is_null() {
        gtk::gtk_notebook_remove_page(nb, gtk::gtk_notebook_page_num(nb, page));
    }
    page
}

/// Take the tab out of its notebook (the page and the tab are freed), or
/// of the hidden workspace keeping it
unsafe fn close_tab(bt: *mut BrowserTab) {
    let app = (*bt).app;
    let closed: *mut GtkWidget = gobject::g_object_ref((*bt).page.cast()).cast();
    let nb = notebook_of(closed);
    if !nb.is_null() && !(*app).window.is_null() && gtk::gtk_widget_get_root(closed) == (*app).window.cast() {
        let focus_back = focus_route_return_target(app, closed);
        editor_remove_page(app, closed); // an editor notebook left empty goes
        focus_route_return(app, focus_back, closed);
    } else if !nb.is_null() {
        // In the editor panel of a hidden workspace: a notebook left empty
        // goes when the workspace shows again
        gtk::gtk_notebook_remove_page(nb, gtk::gtk_notebook_page_num(nb, closed));
    } else {
        let n = (*app).num_workspaces.clamp(0, (&(*app).workspaces).len() as c_int);
        for i in 0..n as usize {
            let kept = (&(*app).workspaces)[i].browser_pages;
            if !kept.is_null() {
                glib::g_ptr_array_remove(kept.cast(), closed.cast());
            }
        }
    }
    gobject::g_object_unref(closed.cast());
}

/// window.close() of the page: closed once its signal is over
unsafe extern "C" fn close_idle(data: *mut c_void) -> Gboolean {
    let page: *mut GtkWidget = data.cast();
    let bt = tab_of(page);
    if !bt.is_null() {
        close_tab(bt);
    }
    gobject::g_object_unref(page.cast());
    glib::GFALSE
}

unsafe extern "C" fn on_view_close(data: *mut c_void) {
    let bt: *mut BrowserTab = data.cast();
    glib::g_idle_add(Some(close_idle), gobject::g_object_ref((*bt).page.cast()).cast());
}

/// A link or script opens a new window: a new tab after this one, shown
/// once the engine is ready
unsafe extern "C" fn on_create(data: *mut c_void, view: *mut GtkWidget, _uri: *const c_char) -> *mut GtkWidget {
    let bt: *mut BrowserTab = data.cast();
    let app = (*bt).app;
    let nt = tab_new(app, view);
    let nb = notebook_of((*bt).page);
    let at = if nb.is_null() { -1 } else { gtk::gtk_notebook_page_num(nb, (*bt).page) };
    insert_page(app, nt, nb, if at >= 0 { at + 1 } else { -1 });
    (*nt).view
}

unsafe extern "C" fn on_ready_to_show(data: *mut c_void) {
    show_tab(data.cast(), true);
}

/// An address the tab does not show: its application
unsafe extern "C" fn on_external(data: *mut c_void, uri: *const c_char, not_shown: Gboolean) {
    let bt: *mut BrowserTab = data.cast();
    if not_shown != 0 {
        let msg = glib::g_strdup_printf(tr_static("Not shown in the tab, opened with the default application: %s"), uri);
        app_notice((*bt).app, msg, 0);
        glib::g_free(msg.cast());
    }
    launch_external((*bt).app, uri);
}

unsafe extern "C" fn on_notice(data: *mut c_void, message: *const c_char) {
    app_notice((*data.cast::<BrowserTab>()).app, message, 0);
}

struct BookmarkRequest {
    app: *mut AppData,
    uri: *mut c_char,
    title: *mut c_char,
}

/// After the context menu is gone: the bookmark dialog is modal
unsafe extern "C" fn bookmark_idle(data: *mut c_void) -> Gboolean {
    let req = Box::from_raw(data.cast::<BookmarkRequest>());
    let app = req.app;
    glib::g_free((*app).bookmark_add_target.cast());
    glib::g_free((*app).bookmark_add_name.cast());
    (*app).bookmark_add_target = req.uri;
    (*app).bookmark_add_name = req.title;
    app_emit(app, APP_EVENT_ADD_BOOKMARK);
    glib::GFALSE
}

unsafe fn go_to_address(bt: *mut BrowserTab) {
    let uri = web_address_to_uri(gtk::gtk_editable_get_text((*bt).entry.cast()));
    if uri.is_null() {
        return;
    }
    web_engine_load((*bt).view, uri);
    glib::g_free(uri.cast());
    gtk::gtk_widget_grab_focus((*bt).view);
}

unsafe extern "C" fn on_entry_activate(_entry: *mut gtk::GtkEntry, data: *mut c_void) {
    go_to_address(data.cast());
}

unsafe fn reload_or_stop(bt: *mut BrowserTab) {
    if web_engine_is_loading((*bt).view) != 0 {
        web_engine_stop((*bt).view);
    } else {
        web_engine_reload((*bt).view);
    }
}

unsafe extern "C" fn on_back_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    web_engine_go_back((*data.cast::<BrowserTab>()).view);
}

unsafe extern "C" fn on_forward_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    web_engine_go_forward((*data.cast::<BrowserTab>()).view);
}

unsafe extern "C" fn on_reload_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    reload_or_stop(data.cast());
}

unsafe extern "C" fn on_label_middle_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: c_double, _y: c_double,
                                           data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    close_tab(data.cast());
}

unsafe extern "C" fn on_menu_close(child: *mut GtkWidget, _data: *mut c_void) {
    let bt = tab_of(child);
    if !bt.is_null() {
        close_tab(bt);
    }
}

/// Add Bookmark… of the tab menu: the page's address, named after its title
unsafe extern "C" fn on_menu_bookmark(child: *mut GtkWidget, _data: *mut c_void) {
    let bt = tab_of(child);
    if bt.is_null() {
        return;
    }
    let uri = web_engine_uri((*bt).view);
    if uri.is_null() || *uri == 0 {
        app_notice((*bt).app, tr_static("This tab has no page to bookmark"), 0);
        return;
    }
    let req = Box::new(BookmarkRequest {
        app: (*bt).app,
        uri: glib::g_strdup(uri),
        title: glib::g_strdup(web_engine_title((*bt).view)),
    });
    glib::g_idle_add(Some(bookmark_idle), Box::into_raw(req).cast());
}

/// The tab menu, as for an editor tab: add a bookmark, move, close
unsafe extern "C" fn on_label_right_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: c_double, _y: c_double,
                                          data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    let bt: *mut BrowserTab = data.cast();
    editor_page_show_context_menu_extra((*bt).app, (*bt).page, (*bt).label, Some(on_menu_close), null_mut(),
                                        tr_static("Add Bookmark…"), Some(on_menu_bookmark));
}

/// The mouse's back / forward buttons
unsafe extern "C" fn on_side_button(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: c_double, _y: c_double,
                                    data: *mut c_void) {
    let bt: *mut BrowserTab = data.cast();
    let button = crate::test_hooks::gtk_gesture_single_get_current_button(gesture.cast());
    if button != 8 && button != 9 {
        gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_DENIED);
        return;
    }
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    if button == 8 {
        web_engine_go_back((*bt).view);
    } else {
        web_engine_go_forward((*bt).view);
    }
}

/// Keys of the tab, before the page gets them: Ctrl+L, F5, Escape, and the
/// tab / panel keys that have a modifier or are function keys (the page
/// keeps every key it could type)
unsafe extern "C" fn on_key(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                            state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let bt: *mut BrowserTab = data.cast();
    let app = (*bt).app;
    let mods = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK | gdk::GDK_ALT_MASK);
    if mods == gdk::GDK_CONTROL_MASK && (keyval == gdk::GDK_KEY_l as c_uint || keyval == gdk::GDK_KEY_L as c_uint) {
        gtk::gtk_widget_grab_focus((*bt).entry);
        gtk::gtk_editable_select_region((*bt).entry.cast(), 0, -1);
        return glib::GTRUE;
    }
    if mods == 0 && keyval == gdk::GDK_KEY_F5 as c_uint {
        web_engine_reload((*bt).view);
        return glib::GTRUE;
    }
    if mods == 0 && keyval == gdk::GDK_KEY_Escape as c_uint {
        if focus_within((*bt).entry) {
            show_address(bt);
            gtk::gtk_widget_grab_focus((*bt).view);
            return glib::GTRUE;
        }
        if web_engine_is_loading((*bt).view) != 0 {
            web_engine_stop((*bt).view);
            return glib::GTRUE;
        }
        return glib::GFALSE;
    }
    if mods & !gdk::GDK_SHIFT_MASK == gdk::GDK_CONTROL_MASK
        && (keyval == gdk::GDK_KEY_Tab as c_uint || keyval == gdk::GDK_KEY_ISO_Left_Tab as c_uint)
    {
        let step = if keyval == gdk::GDK_KEY_ISO_Left_Tab as c_uint || mods & gdk::GDK_SHIFT_MASK != 0 { -1 } else { 1 };
        let nb = notebook_of((*bt).page);
        if !nb.is_null() {
            focus_route_step_tab(app, nb, step, 1);
        }
        return glib::GTRUE;
    }
    if mods == gdk::GDK_CONTROL_MASK
        && (keyval == gdk::GDK_KEY_Page_Down as c_uint || keyval == gdk::GDK_KEY_Page_Up as c_uint)
    {
        let nb = notebook_of((*bt).page);
        if !nb.is_null() {
            focus_route_step_tab(app, nb, if keyval == gdk::GDK_KEY_Page_Down as c_uint { 1 } else { -1 }, 1);
        }
        return glib::GTRUE;
    }
    if mods & !gdk::GDK_SHIFT_MASK == 0 && keyval == gdk::GDK_KEY_F6 as c_uint {
        app_emit(app, if mods & gdk::GDK_SHIFT_MASK != 0 { APP_EVENT_FOCUS_PREV_PANEL } else { APP_EVENT_FOCUS_NEXT_PANEL });
        return glib::GTRUE;
    }
    glib::GFALSE
}

unsafe fn bar_button(bar: *mut GtkWidget, icon: &CStr, tooltip: *const c_char,
                     cb: unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void), bt: *mut BrowserTab) -> *mut GtkWidget {
    let btn = icon_button_new(icon.as_ptr(), tooltip);
    connect(btn.cast(), c"clicked", cb, bt.cast());
    gtk::gtk_box_append(bar.cast(), btn);
    btn
}

/// A new tab, not yet in the notebook; related: the page that opened it
unsafe fn tab_new(app: *mut AppData, related: *mut GtkWidget) -> *mut BrowserTab {
    ensure_css();
    let bt = Box::into_raw(Box::new(BrowserTab {
        app,
        page: null_mut(),
        view: null_mut(),
        back_btn: null_mut(),
        forward_btn: null_mut(),
        reload_btn: null_mut(),
        entry: null_mut(),
        label: null_mut(),
        title: null_mut(),
        loading: false,
    }));

    let page = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class(page, c"browser-page".as_ptr());
    gtk::gtk_widget_set_hexpand(page, 1);
    gtk::gtk_widget_set_vexpand(page, 1);

    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_add_css_class(bar, c"browser-bar".as_ptr());
    (*bt).back_btn = gobject::g_object_ref(bar_button(bar, c"go-previous", tr_static("Back"), on_back_clicked, bt).cast()).cast();
    (*bt).forward_btn = gobject::g_object_ref(bar_button(bar, c"go-next", tr_static("Forward"), on_forward_clicked, bt).cast()).cast();
    (*bt).reload_btn =
        gobject::g_object_ref(bar_button(bar, c"view-refresh", tr_static("Reload (F5)"), on_reload_clicked, bt).cast()).cast();
    (*bt).entry = gobject::g_object_ref(gtk::gtk_entry_new().cast()).cast();
    gtk::gtk_entry_set_placeholder_text((*bt).entry.cast(), tr_static("Address, file path or search"));
    gtk::gtk_entry_set_input_purpose((*bt).entry.cast(), gtk::GTK_INPUT_PURPOSE_URL);
    gtk::gtk_widget_set_tooltip_text((*bt).entry, tr_static("Address or words to search (Ctrl+L)"));
    gtk::gtk_widget_set_hexpand((*bt).entry, 1);
    connect((*bt).entry.cast(), c"activate", on_entry_activate as unsafe extern "C" fn(_, _), bt.cast());
    gtk::gtk_box_append(bar.cast(), (*bt).entry);
    gtk::gtk_box_append(page.cast(), bar);

    let view = web_engine_new(related, (&ENGINE_CALLBACKS as *const Callbacks).cast(), bt.cast());
    (*bt).view = view;
    gtk::gtk_widget_set_hexpand(view, 1);
    gtk::gtk_widget_set_vexpand(view, 1);
    focus_route_mark_focus(view);
    let side = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(side.cast(), 0);
    gtk::gtk_event_controller_set_propagation_phase(side.cast(), gtk::GTK_PHASE_CAPTURE);
    connect(side.cast(), c"pressed", on_side_button as unsafe extern "C" fn(_, _, _, _, _), bt.cast());
    gtk::gtk_widget_add_controller(view, side.cast());
    gtk::gtk_box_append(page.cast(), view);

    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", on_key as unsafe extern "C" fn(_, _, _, _, _) -> _, bt.cast());
    gtk::gtk_widget_add_controller(page, keys);

    (*bt).page = page;
    gobject::g_object_set_data_full(page.cast(), PAGE_KEY.as_ptr(), bt.cast(), Some(tab_free));
    editor_page_set_movable(page);

    (*bt).label = gobject::g_object_ref(icon_label_new(c"globe".as_ptr(), tr_static("New Tab")).cast()).cast();
    (*bt).title = gobject::g_object_ref(gtk::gtk_widget_get_last_child((*bt).label).cast()).cast();
    gtk::gtk_label_set_ellipsize((*bt).title.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_width_chars((*bt).title.cast(), 12); // minimum width when tabs are crowded
    gtk::gtk_label_set_max_width_chars((*bt).title.cast(), 24);
    let mclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(mclick.cast(), gdk::GDK_BUTTON_MIDDLE as c_uint);
    connect(mclick.cast(), c"released", on_label_middle_click as unsafe extern "C" fn(_, _, _, _, _), bt.cast());
    gtk::gtk_widget_add_controller((*bt).label, mclick.cast());
    let rclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(rclick.cast(), gdk::GDK_BUTTON_SECONDARY as c_uint);
    connect(rclick.cast(), c"pressed", on_label_right_click as unsafe extern "C" fn(_, _, _, _, _), bt.cast());
    gtk::gtk_widget_add_controller((*bt).label, rclick.cast());

    update_buttons(bt);
    bt
}

/// No engine: an address goes to the default browser, an empty tab says why
unsafe fn open_without_engine(app: *mut AppData, uri: *const c_char) {
    if !uri.is_null() {
        launch_external(app, uri);
        return;
    }
    #[cfg(windows)]
    app_notice(app, tr_static("Browser tabs need the Microsoft Edge WebView2 Runtime and WebView2Loader.dll next to the program"), 0);
    #[cfg(not(windows))]
    app_notice(app, tr_static("Browser tabs need WebKitGTK 6.0 (install libwebkitgtk-6.0-dev and rebuild)"), 0);
}

/// Open uri in a new browser tab, shown with the focus in the page (NULL:
/// an empty tab, the focus in the address bar)
///
/// # Safety
/// `app` NULL or the application's data; uri NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn browser_open(app: *mut AppData, uri: *const c_char) {
    if app.is_null() {
        return;
    }
    if web_engine_available() == 0 {
        open_without_engine(app, uri);
        return;
    }
    if (*app).notebook.is_null() {
        return;
    }
    let bt = tab_new(app, null_mut());
    insert_page(app, bt, null_mut(), -1);
    if !uri.is_null() {
        web_engine_load((*bt).view, uri);
        gtk::gtk_editable_set_text((*bt).entry.cast(), uri);
    }
    show_tab(bt, !uri.is_null());
}

/// An empty browser tab, last page of nb (NULL: the preview notebook)
///
/// # Safety
/// `app` NULL or the application's data; nb NULL or a notebook.
#[no_mangle]
pub unsafe extern "C" fn browser_new_tab_in(app: *mut AppData, nb: *mut gtk::GtkNotebook) {
    if app.is_null() {
        return;
    }
    if web_engine_available() == 0 {
        open_without_engine(app, std::ptr::null());
        return;
    }
    if (*app).notebook.is_null() {
        return;
    }
    let bt = tab_new(app, null_mut());
    insert_page(app, bt, nb, -1);
    show_tab(bt, false);
}

/// The address of the browser tab page, NULL when page is not a browser
/// tab or shows no page yet
///
/// # Safety
/// `page` NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn browser_page_uri(page: *mut GtkWidget) -> *const c_char {
    let bt = tab_of(page);
    let uri = if bt.is_null() { std::ptr::null() } else { web_engine_uri((*bt).view) };
    if !uri.is_null() && *uri != 0 && !is_blank(uri) {
        uri
    } else {
        std::ptr::null()
    }
}

/// A new browser tab loading uri, last page of nb, not shown
///
/// # Safety
/// `app` NULL or the application's data; uri NULL or a C string; nb NULL
/// or a notebook.
#[no_mangle]
pub unsafe extern "C" fn browser_open_in(app: *mut AppData, uri: *const c_char, nb: *mut gtk::GtkNotebook) -> *mut GtkWidget {
    if app.is_null() || (*app).notebook.is_null() || uri.is_null() || nb.is_null() || web_engine_available() == 0 {
        return null_mut();
    }
    let bt = tab_new(app, null_mut());
    insert_page(app, bt, nb, -1);
    web_engine_load((*bt).view, uri);
    gtk::gtk_editable_set_text((*bt).entry.cast(), uri);
    (*bt).page
}

/// Close the browser tab with the focus, else the one shown as the current
/// page of the preview notebook (Ctrl+W); TRUE if it was closed
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn browser_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return glib::GFALSE;
    }
    let mut bt = focused_tab(app);
    if bt.is_null() && !(*app).notebook.is_null() {
        // Else the current page of the preview notebook
        let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
        let cur = gtk::gtk_notebook_get_current_page(nb);
        let page = if cur >= 0 { gtk::gtk_notebook_get_nth_page(nb, cur) } else { null_mut() };
        bt = tab_of(page);
        if !bt.is_null() && gtk::gtk_widget_get_mapped(page) == 0 {
            bt = null_mut();
        }
    }
    if bt.is_null() {
        return glib::GFALSE;
    }
    close_tab(bt);
    glib::GTRUE
}

unsafe extern "C" fn unref_page(data: *mut c_void) {
    gobject::g_object_unref(data.cast());
}

/// The browser tabs of the workspace left are put aside
///
/// # Safety
/// `app` NULL or the application's data; ws NULL or one of its workspaces.
#[no_mangle]
pub unsafe extern "C" fn browser_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let pages = notebook_pages(app);
    if !pages.is_empty() && (*ws).browser_pages.is_null() {
        (*ws).browser_pages = glib::g_ptr_array_new_with_free_func(Some(unref_page)).cast();
    }
    for page in pages {
        glib::g_ptr_array_add((*ws).browser_pages.cast(), detach_page(page).cast());
    }
}

/// The browser tabs of the workspace shown come back
///
/// # Safety
/// As browser_workspace_hidden().
#[no_mangle]
pub unsafe extern "C" fn browser_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).browser_pages.is_null() {
        return;
    }
    let pages: *mut glib::GPtrArray = (*ws).browser_pages.cast();
    (*ws).browser_pages = null_mut();
    for i in 0..(*pages).len as usize {
        let bt = tab_of((*(*pages).pdata.add(i)).cast());
        if !bt.is_null() && !(*app).notebook.is_null() {
            insert_page(app, bt, null_mut(), -1);
        }
    }
    glib::g_ptr_array_unref(pages);
}

/// A workspace is removed: its browser tabs go
///
/// # Safety
/// As browser_workspace_hidden().
#[no_mangle]
pub unsafe extern "C" fn browser_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let cur = (*app).current_ws;
    if cur >= 0 && cur < (*app).num_workspaces && (cur as usize) < (&(*app).workspaces).len()
        && std::ptr::eq(ws, &(&(*app).workspaces)[cur as usize])
    {
        for page in notebook_pages(app) {
            gobject::g_object_unref(detach_page(page).cast());
        }
    }
    if !(*ws).browser_pages.is_null() {
        glib::g_ptr_array_unref((*ws).browser_pages.cast());
        (*ws).browser_pages = null_mut();
    }
}
