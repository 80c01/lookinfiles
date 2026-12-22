//! Unit tests of browser (rust/lookin/src/preview/browser.rs). Built with
//! WebKit, the engine is the stand-in module of the web_engine tests
//! (tests/web_engine_fake.c, under tests/fake-webkit/ok of the build
//! folder): its views are labels that record their calls and call the tab's
//! callbacks as WebKit would. A tab opened on an address or empty (the panel
//! shown, the page current, the focus in the page or the bar), in another
//! notebook, not shown; the bar, the title and the buttons following the
//! page; an address typed; the buttons; the keys (Ctrl+L, F5, Escape,
//! Ctrl+Tab, Ctrl+Page Down, F6); a middle click and the mouse's back button;
//! the tab menu's Add Bookmark…; a new window, ready to show,
//! window.close(), addresses for the default application; Ctrl+W; the
//! workspaces. Without an engine (no module, in a subprocess; or built
//! without WebKit): the default application, a notice for an empty tab. The
//! default application (test_hooks::URI_LAUNCHER_LAUNCH) and the gesture's
//! button (test_hooks::GESTURE_SINGLE_GET_CURRENT_BUTTON) are replaced.
//! Needs a display: skipped without one.

// Without WebKitGTK, the helpers of its cases are left unused
#![cfg_attr(not(have_webkit), allow(unused_imports, dead_code))]

use crate::support::display::no_display;
use crate::support::{borrowed, iterate, Suite};
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_free, app_events_subscribe, app_notice_get, APP_EVENT_CHROME_CHANGED,
                               APP_EVENT_FOCUS_NEXT_PANEL, APP_EVENT_FOCUS_PREV_PANEL, APP_EVENT_LAYOUT_CHANGED,
                               APP_EVENT_LAYOUT_REBUILT, APP_EVENT_STATUS_CHANGED};
use lookin::core::app_types::AppData;
#[cfg(have_webkit)]
use lookin::preview::browser::{browser_page_uri, browser_workspace_hidden, browser_workspace_removed,
                               browser_workspace_shown};
use lookin::preview::browser::{browser_available, browser_close_shown, browser_new_tab_in, browser_open,
                               browser_open_in};
#[cfg(all(have_webkit, have_webview2))]
use lookin::capi::web_engine::web_engine_load;
#[cfg(all(have_webkit, not(have_webview2)))]
use lookin::preview::web_engine::web_engine_load;
use lookin::test_hooks::{GESTURE_SINGLE_GET_CURRENT_BUTTON, URI_LAUNCHER_LAUNCH};
use std::cell::{Cell, RefCell};
use std::ffi::{c_uint, c_void};
use std::ptr::null_mut;

#[cfg(have_webkit)]
const CASES: &[(&str, fn())] = &[("open", open), ("page", page), ("windows", windows), ("close", close),
                                 ("workspaces", workspaces), ("no_engine", no_engine)];
#[cfg(not(have_webkit))]
const CASES: &[(&str, fn())] = &[("no_engine", no_engine)];

pub const SUITE: Suite = Suite { name: "browser", display: true, cases: CASES, init: Some(init), fini: Some(fini),
                                 ..Suite::BASE };


thread_local! {
    /// events, notices, launches
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    static BUTTON: Cell<c_uint> = const { Cell::new(1) };
}

fn init() {
    URI_LAUNCHER_LAUNCH.set(Some(fake_launch));
    GESTURE_SINGLE_GET_CURRENT_BUTTON.set(Some(fake_button));
}

fn fini() {
    URI_LAUNCHER_LAUNCH.set(None);
    GESTURE_SINGLE_GET_CURRENT_BUTTON.set(None);
}

fn push(s: &str) {
    CALLS.with_borrow_mut(|c| c.push_str(s));
}

unsafe fn fake_launch(launcher: *mut c_void, _parent: *mut c_void, _cancellable: *mut c_void,
                      _callback: *mut c_void, _data: *mut c_void) {
    // SAFETY: a live launcher; its address borrowed
    let uri = unsafe { borrowed(g::gtk_uri_launcher_get_uri(launcher.cast())) }.unwrap_or("(null)").to_string();
    push(&format!("[launch {uri}]"));
}

unsafe fn fake_button(_gesture: *mut c_void) -> u32 {
    BUTTON.get()
}

unsafe extern "C" fn on_chrome(_a: *mut AppData) {
    push("[chrome]");
}
unsafe extern "C" fn on_layout(_a: *mut AppData) {
    push("[layout]");
}
unsafe extern "C" fn on_rebuilt(_a: *mut AppData) {
    push("[rebuilt]");
}
unsafe extern "C" fn on_next(_a: *mut AppData) {
    push("[next panel]");
}
unsafe extern "C" fn on_prev(_a: *mut AppData) {
    push("[previous panel]");
}
unsafe extern "C" fn on_status(a: *mut AppData) {
    // SAFETY: the app; its notice borrowed
    let n = unsafe { borrowed(app_notice_get(a, null_mut(), null_mut())) }.unwrap_or("NULL").to_string();
    push(&format!("[notice {n}]"));
}
unsafe extern "C" fn on_bookmark(a: *mut AppData) {
    // SAFETY: the app's strings
    let (t, n) = unsafe { (crate::support::text(&(*a).bookmark_add_target), crate::support::text(&(*a).bookmark_add_name)) };
    push(&format!("[bookmark {} {}]", t.as_deref().unwrap_or("(null)"), n.as_deref().unwrap_or("(null)")));
}

type W = *mut g::GtkWidget;

struct Fixture {
    app: *mut AppData,
    win: W,
    nb2: W,
    other: W,
}

fn setup() -> Fixture {
    CALLS.with_borrow_mut(String::clear);
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
    unsafe {
        let app: *mut AppData = crate::support::app::app_new();
        (*app).num_workspaces.set(2);
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 800, 400);
        (*app).window.set_ptr(win.cast());
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_window_set_child(win.cast(), bx);
        (*app).viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_widget_set_hexpand((*app).viewer_box.ptr(), 1);
        crate::support::app::with_notebook(app);
        g::gtk_widget_set_vexpand((*app).notebook.ptr(), 1);
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), g::gtk_label_new(c"preview".as_ptr()), null_mut());
        g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).notebook.ptr());
        g::gtk_box_append(bx.cast(), (*app).viewer_box.ptr());
        let nb2 = g::gtk_notebook_new();
        g::gtk_widget_set_hexpand(nb2, 1);
        g::gtk_notebook_append_page(nb2.cast(), g::gtk_label_new(c"editor".as_ptr()), null_mut());
        g::gtk_box_append(bx.cast(), nb2);
        let other = g::gtk_entry_new();
        g::gtk_box_append(bx.cast(), other);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
        app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, Some(on_rebuilt));
        app_events_subscribe(app, APP_EVENT_FOCUS_NEXT_PANEL, Some(on_next));
        app_events_subscribe(app, APP_EVENT_FOCUS_PREV_PANEL, Some(on_prev));
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, Some(on_status));
        app_events_subscribe(app, APP_EVENT_ADD_BOOKMARK, Some(on_bookmark));
        g::gtk_window_present(win.cast());
        while g::gtk_widget_get_mapped(other) == 0 {
            iterate(true);
        }
        Fixture { app, win, nb2, other }
    }
}

fn spin() {
    while iterate(false) {}
}

fn teardown(f: Fixture) {
    // SAFETY: the fixture's app and window, freed once
    unsafe {
        for i in 0..2 {
            let p = &mut (*f.app).workspaces[i].browser_pages;
            if !p.is_null() {
                glib::g_ptr_array_unref(*p);
                *p = null_mut();
            }
        }
        g::gtk_window_destroy(f.win.cast());
        spin();
        app_events_free(f.app);
        (*f.app).bookmark_add_target.clear();
        (*f.app).bookmark_add_name.clear();
    }
}

fn expect(want: &str) {
    assert_eq!(CALLS.with_borrow(String::clone), want);
    CALLS.with_borrow_mut(String::clear);
}

#[cfg(have_webkit)]
fn calls_len() -> usize {
    CALLS.with_borrow(String::len)
}

#[cfg(have_webkit)]
fn nth(nb: W, i: i32) -> W {
    // SAFETY: a live notebook
    unsafe { g::gtk_notebook_get_nth_page(nb.cast(), i) }
}

fn n_pages(nb: W) -> i32 {
    // SAFETY: a live notebook
    unsafe { g::gtk_notebook_get_n_pages(nb.cast()) }
}

#[cfg(have_webkit)]
fn current(nb: W) -> i32 {
    // SAFETY: a live notebook
    unsafe { g::gtk_notebook_get_current_page(nb.cast()) }
}

#[cfg(have_webkit)]
mod engine {
    use super::*;
    use std::ffi::{c_int, CStr};

    pub fn use_fake() {
        crate::support::setenv("LOOKINFILES_MODULEDIR", concat!(env!("LOOKIN_C_LIB_DIR"), "/tests/fake-webkit/ok"));
    }

    /// A browser page's parts: the bar's children (back, forward, reload,
    /// the address), the view, the tab's title
    pub fn bar_child(page: W, n: i32) -> W {
        // SAFETY: a browser page
        unsafe {
            let mut c = g::gtk_widget_get_first_child(g::gtk_widget_get_first_child(page));
            let mut i = 0;
            while i < n && !c.is_null() {
                c = g::gtk_widget_get_next_sibling(c);
                i += 1;
            }
            c
        }
    }

    pub fn view_of(page: W) -> W {
        // SAFETY: a browser page
        unsafe { g::gtk_widget_get_last_child(page) }
    }

    pub fn tab_of(nb: W, page: W) -> W {
        // SAFETY: a page of nb
        unsafe { g::gtk_notebook_get_tab_label(nb.cast(), page) }
    }

    pub fn label(w: W) -> String {
        // SAFETY: a label
        unsafe { borrowed(g::gtk_label_get_text(w.cast())) }.unwrap_or("").to_string()
    }

    pub fn title_of(nb: W, page: W) -> String {
        // SAFETY: the tab's box
        label(unsafe { g::gtk_widget_get_last_child(tab_of(nb, page)) })
    }

    pub fn tooltip(w: W) -> Option<String> {
        // SAFETY: a live widget; the tooltip borrowed
        unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)) }.map(str::to_string)
    }

    pub fn address(page: W) -> String {
        // SAFETY: the bar's entry
        unsafe { borrowed(g::gtk_editable_get_text(bar_child(page, 3).cast())) }.unwrap_or("").to_string()
    }

    fn calls_of(page: W) -> *mut glib::GString {
        // SAFETY: the stand-in view's string
        unsafe { gobject::g_object_get_data(view_of(page).cast(), c"calls".as_ptr()).cast() }
    }

    pub fn view_calls(page: W) -> String {
        // SAFETY: a live GString
        unsafe { borrowed((*calls_of(page)).str) }.unwrap_or("").to_string()
    }

    pub fn clear_calls(page: W) {
        // SAFETY: a live GString
        unsafe { glib::g_string_truncate(calls_of(page), 0) };
    }

    pub fn page_uri(page: W) -> Option<String> {
        // SAFETY: NULL or a widget; the address borrowed
        unsafe { borrowed(browser_page_uri(page)) }.map(str::to_string)
    }

    pub fn load(page: W, uri: &str) {
        let u = crate::support::cstr(uri);
        // SAFETY: the stand-in view; a C string
        unsafe { web_engine_load(view_of(page), u.as_ptr()) };
    }

    pub fn focus_in(f: &Fixture, w: W) -> bool {
        // SAFETY: the window; live widgets
        unsafe {
            let focus = g::gtk_window_get_focus(f.win.cast());
            !focus.is_null() && (focus == w || g::gtk_widget_is_ancestor(focus, w) != 0)
        }
    }

    pub fn grab(w: W) {
        // SAFETY: a live widget
        unsafe { g::gtk_widget_grab_focus(w) };
    }

    pub fn set_text(w: W, text: &CStr) {
        // SAFETY: an editable
        unsafe { g::gtk_editable_set_text(w.cast(), text.as_ptr()) };
    }

    pub fn emit(w: W, signal: &CStr) {
        // SAFETY: a live widget with that signal, no arguments
        unsafe { gobject::g_signal_emit_by_name(w.cast(), signal.as_ptr()) };
    }

    pub fn sensitive(w: W) -> bool {
        // SAFETY: a live widget
        unsafe { g::gtk_widget_get_sensitive(w) != 0 }
    }

    pub fn progress(page: W) -> f64 {
        // SAFETY: the bar's entry
        unsafe { g::gtk_entry_get_progress_fraction(bar_child(page, 3).cast()) }
    }

    fn is_a(w: *mut c_void, t: glib::GType) -> bool {
        // SAFETY: a live instance
        unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
    }

    /// The page's key handler (the capture phase, before the page)
    pub fn key(page: W, keyval: c_uint, state: c_uint) -> bool {
        let mut done = 0;
        // SAFETY: the page's controllers; the signal's arguments as GTK's
        unsafe {
            let list = g::gtk_widget_observe_controllers(page);
            for i in 0..gio::g_list_model_get_n_items(list) {
                let c = gio::g_list_model_get_item(list, i);
                if is_a(c.cast(), g::gtk_event_controller_key_get_type()) {
                    gobject::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval, 0 as c_uint, state,
                                                   &mut done as *mut glib::gboolean);
                }
                gobject::g_object_unref(c.cast());
            }
            gobject::g_object_unref(list.cast());
        }
        done != 0
    }

    /// Emit signal on the click gesture of w for button b
    pub fn gesture(w: W, b: c_uint, signal: &CStr) {
        // SAFETY: w's controllers; the signal's arguments as GTK's
        unsafe {
            let list = g::gtk_widget_observe_controllers(w);
            for i in 0..gio::g_list_model_get_n_items(list) {
                let c = gio::g_list_model_get_item(list, i);
                // Not GTK's own gestures (the label's selection: bubble phase)
                if is_a(c.cast(), g::gtk_gesture_click_get_type())
                    && g::gtk_gesture_single_get_button(c.cast()) == b
                    && (b != 0 || g::gtk_event_controller_get_propagation_phase(c.cast()) == g::GTK_PHASE_CAPTURE)
                {
                    gobject::g_signal_emit_by_name(c.cast(), signal.as_ptr(), 1 as c_int, 1.0f64, 1.0f64);
                }
                gobject::g_object_unref(c.cast());
            }
            gobject::g_object_unref(list.cast());
        }
    }

    pub fn find_button(root: W, text: &str) -> W {
        // SAFETY: a live widget tree
        unsafe {
            if is_a(root.cast(), g::gtk_label_get_type()) && label(root) == text {
                return g::gtk_widget_get_ancestor(root, g::gtk_button_get_type());
            }
            let mut c = g::gtk_widget_get_first_child(root);
            while !c.is_null() {
                let b = find_button(c, text);
                if !b.is_null() {
                    return b;
                }
                c = g::gtk_widget_get_next_sibling(c);
            }
        }
        null_mut()
    }

    pub fn find_popover(root: W) -> W {
        // SAFETY: a live widget tree
        unsafe {
            if is_a(root.cast(), g::gtk_popover_get_type()) && g::gtk_widget_get_visible(root) != 0 {
                return root;
            }
            let mut c = g::gtk_widget_get_first_child(root);
            while !c.is_null() {
                let p = find_popover(c);
                if !p.is_null() {
                    return p;
                }
                c = g::gtk_widget_get_next_sibling(c);
            }
        }
        null_mut()
    }

    /// Until the condition, 5 s at most
    pub fn wait_for(mut cond: impl FnMut() -> bool) {
        // SAFETY: a plain GLib call
        let end = unsafe { glib::g_get_monotonic_time() } + 5 * 1_000_000;
        // SAFETY: as above
        while !cond() && unsafe { glib::g_get_monotonic_time() } < end {
            iterate(false);
        }
        assert!(cond());
    }

    pub fn open_uri(app: *mut AppData, uri: Option<&str>) {
        let u = uri.map(crate::support::cstr);
        // SAFETY: the app; NULL or a C string
        unsafe { browser_open(app, u.as_ref().map_or(std::ptr::null(), |c| c.as_ptr())) };
    }

    pub fn open_in(app: *mut AppData, uri: Option<&str>, nb: W) -> W {
        let u = uri.map(crate::support::cstr);
        // SAFETY: NULL or the app; NULL or a C string; NULL or a notebook
        unsafe { browser_open_in(app, u.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()), nb.cast()) }
    }

    pub fn set_page(nb: W, n: i32) {
        // SAFETY: a live notebook
        unsafe { g::gtk_notebook_set_current_page(nb.cast(), n) };
    }
}

#[cfg(have_webkit)]
use engine::*;

// GDK key values (gdk/gdkkeysyms.h) and modifiers (gdk/gdkenums.h)
#[cfg(have_webkit)]
mod keys {
    pub const ESCAPE: u32 = 0xff1b;
    pub const L_LOWER: u32 = 0x06c;
    pub const L_UPPER: u32 = 0x04c;
    pub const A_LOWER: u32 = 0x061;
    pub const F5: u32 = 0xffc2;
    pub const F6: u32 = 0xffc3;
    pub const TAB: u32 = 0xff09;
    pub const ISO_LEFT_TAB: u32 = 0xfe20;
    pub const PAGE_UP: u32 = 0xff55;
    pub const PAGE_DOWN: u32 = 0xff56;
    pub const SHIFT: u32 = 1 << 0;
    pub const CONTROL: u32 = 1 << 2;
    /// GDK_BUTTON_MIDDLE, GDK_BUTTON_SECONDARY
    pub const BUTTON_MIDDLE: u32 = gtk4::gdk::ffi::GDK_BUTTON_MIDDLE as u32;
    pub const BUTTON_SECONDARY: u32 = gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as u32;
}
#[cfg(have_webkit)]
use keys::*;
use lookin::core::app_events::APP_EVENT_ADD_BOOKMARK;

#[cfg(have_webkit)]
fn open() {
    if no_display() {
        return;
    }
    use_fake();
    let f = setup();
    let app = f.app;
    // SAFETY: the fixture's app and widgets
    unsafe {
        assert!(browser_available() != 0);
        // An address: the panel shown, the page current with the focus
        g::gtk_widget_set_visible((*app).viewer_box.ptr(), 0);
        open_uri(app, Some("https://example.org/a"));
        expect("[notice fake view 1][chrome][layout][chrome][rebuilt]");
        assert!(g::gtk_widget_get_visible((*app).viewer_box.ptr()) != 0);
        assert_eq!(n_pages((*app).notebook.ptr()), 2);
        let a = nth((*app).notebook.ptr(), 1);
        assert_eq!(current((*app).notebook.ptr()), 1);
        spin();
        assert!(focus_in(&f, view_of(a)));
        assert_eq!(view_calls(a), "new related NULL;load https://example.org/a;");
        assert_eq!(page_uri(a).as_deref(), Some("https://example.org/a"));
        assert_eq!(address(a), "https://example.org/a");
        assert_eq!(title_of((*app).notebook.ptr(), a), "fake view 1");
        assert_eq!(tooltip(tab_of((*app).notebook.ptr(), a)).as_deref(), Some("fake view 1"));
        assert!(g::gtk_notebook_get_tab_reorderable((*app).notebook.ptr().cast(), a) != 0);
        assert!(g::gtk_notebook_get_tab_detachable((*app).notebook.ptr().cast(), a) != 0);
        // One load: loading (Stop), forward only
        assert!(!sensitive(bar_child(a, 0)));
        assert!(sensitive(bar_child(a, 1)));
        assert_eq!(tooltip(bar_child(a, 2)).as_deref(), Some("Stop (Escape)"));
        assert_eq!(progress(a), 0.25);
        // Empty: the focus in the bar, "New Tab", no address
        open_uri(app, None);
        expect("[notice fake view 2][chrome]");
        let b = nth((*app).notebook.ptr(), 2);
        spin();
        assert!(focus_in(&f, bar_child(b, 3)));
        assert_eq!(title_of((*app).notebook.ptr(), b), "New Tab");
        assert_eq!(page_uri(b), None);
        assert_eq!(tooltip(bar_child(b, 2)).as_deref(), Some("Reload (F5)"));
        // about:blank: no address either
        load(b, "about:blank");
        assert_eq!(page_uri(b), None);
        assert_eq!(address(b), "");
        // In another notebook, shown; NULL: the preview notebook
        browser_new_tab_in(app, f.nb2.cast());
        assert_eq!(n_pages(f.nb2), 2);
        assert_eq!(current(f.nb2), 1);
        browser_new_tab_in(app, null_mut());
        assert_eq!(n_pages((*app).notebook.ptr()), 4);
        assert_eq!(current((*app).notebook.ptr()), 3);
        expect("[notice fake view 3][chrome][notice fake view 4][chrome]");
        // Not shown; nothing without a notebook or an address
        let c = open_in(app, Some("https://example.org/c"), f.nb2);
        assert!(c == nth(f.nb2, 2));
        assert_eq!(current(f.nb2), 1);
        assert_eq!(address(c), "https://example.org/c");
        assert!(open_in(app, Some("https://example.org/c"), null_mut()).is_null());
        assert!(open_in(app, None, f.nb2).is_null());
        assert!(open_in(null_mut(), Some("x"), f.nb2).is_null());
        open_uri(null_mut(), Some("x"));
        browser_new_tab_in(null_mut(), null_mut());
        assert_eq!(page_uri(f.other), None);
        assert_eq!(page_uri(null_mut()), None);
        expect("[notice fake view 5][chrome]");
    }
    teardown(f);
}

#[cfg(have_webkit)]
fn page() {
    if no_display() {
        return;
    }
    use_fake();
    let f = setup();
    let app = f.app;
    // SAFETY: the fixture's app and widgets
    let nb = unsafe { (*app).notebook.ptr() };
    open_uri(app, Some("https://example.org/a"));
    let a = nth(nb, 1);
    spin();
    CALLS.with_borrow_mut(String::clear);
    clear_calls(a);
    // A second load: back only, done
    load(a, "https://example.org/b");
    assert_eq!(address(a), "https://example.org/b");
    assert!(sensitive(bar_child(a, 0)));
    assert!(!sensitive(bar_child(a, 1)));
    assert_eq!(tooltip(bar_child(a, 2)).as_deref(), Some("Reload (F5)"));
    assert_eq!(progress(a), 0.0);
    // The address being edited is left alone
    grab(bar_child(a, 3));
    set_text(bar_child(a, 3), c"typing");
    load(a, "https://example.org/x");
    assert_eq!(address(a), "typing");
    // Escape in the bar: the address back, the focus in the page
    assert!(key(a, ESCAPE, 0));
    assert_eq!(address(a), "https://example.org/x");
    assert!(focus_in(&f, view_of(a)));
    // Typed and Enter: the address made a URI, loaded, the page focused
    grab(bar_child(a, 3));
    set_text(bar_child(a, 3), c"example.org/typed");
    emit(bar_child(a, 3), c"activate");
    assert!(focus_in(&f, view_of(a)));
    set_text(bar_child(a, 3), c"");
    emit(bar_child(a, 3), c"activate"); // nothing
    assert_eq!(view_calls(a),
               "load https://example.org/b;load https://example.org/x;load https://example.org/typed;");
    clear_calls(a);
    // The buttons: loads 4, loading: Stop
    emit(bar_child(a, 0), c"clicked");
    emit(bar_child(a, 1), c"clicked");
    emit(bar_child(a, 2), c"clicked");
    load(a, "https://example.org/d"); // not loading
    emit(bar_child(a, 2), c"clicked");
    assert_eq!(view_calls(a), "back;forward;stop;load https://example.org/d;reload;");
    clear_calls(a);
    // Keys: Ctrl+L to the bar, F5, Escape stops when loading, else passes
    assert!(key(a, L_LOWER, CONTROL));
    assert!(focus_in(&f, bar_child(a, 3)));
    let (mut from, mut to) = (-1, -1); // the address selected
    // SAFETY: the bar's entry
    assert!(unsafe { g::gtk_editable_get_selection_bounds(bar_child(a, 3).cast(), &mut from, &mut to) } != 0);
    assert_eq!(from, 0);
    assert_eq!(to, address(a).chars().count() as i32);
    grab(view_of(a));
    assert!(key(a, L_UPPER, CONTROL));
    assert!(focus_in(&f, bar_child(a, 3)));
    grab(view_of(a));
    assert!(!key(a, L_LOWER, CONTROL | SHIFT));
    assert!(key(a, F5, 0));
    assert!(!key(a, F5, CONTROL));
    assert!(!key(a, ESCAPE, 0)); // loads 5: not loading
    load(a, "https://example.org/e");
    load(a, "https://example.org/f"); // loads 7: loading
    assert!(key(a, ESCAPE, 0));
    assert!(!key(a, A_LOWER, 0));
    assert_eq!(view_calls(a), "reload;load https://example.org/e;load https://example.org/f;stop;");
    clear_calls(a);
    // F6, Shift+F6: the panels
    assert!(key(a, F6, 0));
    assert!(key(a, F6, SHIFT));
    assert!(!key(a, F6, CONTROL));
    expect("[next panel][previous panel]");
    // Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+Page Down / Up: the tabs (three)
    // SAFETY: the notebook
    unsafe { g::gtk_notebook_append_page(nb.cast(), g::gtk_label_new(c"third".as_ptr()), null_mut()) };
    set_page(nb, 1);
    assert!(key(a, TAB, CONTROL));
    assert_eq!(current(nb), 2);
    set_page(nb, 1);
    assert!(key(a, ISO_LEFT_TAB, CONTROL | SHIFT));
    assert_eq!(current(nb), 0);
    set_page(nb, 1);
    assert!(key(a, TAB, CONTROL | SHIFT));
    assert_eq!(current(nb), 0);
    // SAFETY: the notebook
    unsafe { g::gtk_notebook_remove_page(nb.cast(), 2) };
    set_page(nb, 1);
    assert!(key(a, PAGE_UP, CONTROL));
    assert_eq!(current(nb), 0);
    assert!(key(a, PAGE_DOWN, CONTROL));
    assert_eq!(current(nb), 1);
    assert!(!key(a, PAGE_DOWN, 0));
    assert!(!key(a, TAB, 0));
    // The mouse's back / forward buttons; another button left
    BUTTON.set(8);
    gesture(view_of(a), 0, c"pressed");
    BUTTON.set(9);
    gesture(view_of(a), 0, c"pressed");
    BUTTON.set(1);
    gesture(view_of(a), 0, c"pressed");
    assert_eq!(view_calls(a), "back;forward;");
    clear_calls(a);
    // The title: the page's, else its address
    assert_eq!(title_of(nb, a), label(view_of(a)));
    load(a, "file:///tmp/untitled.html");
    assert_eq!(title_of(nb, a), "file:///tmp/untitled.html");
    assert_eq!(tooltip(tab_of(nb, a)).as_deref(), Some("file:///tmp/untitled.html"));
    teardown(f);
}

#[cfg(have_webkit)]
fn windows() {
    if no_display() {
        return;
    }
    use_fake();
    let f = setup();
    let app = f.app;
    // SAFETY: the fixture's app
    let nb = unsafe { (*app).notebook.ptr() };
    open_uri(app, Some("https://example.org/a"));
    open_uri(app, Some("https://example.org/z"));
    let a = nth(nb, 1);
    set_page(nb, 0);
    spin();
    CALLS.with_borrow_mut(String::clear);
    // A new window: a tab after this one, its view related; shown when ready
    load(a, "fake:create");
    assert_eq!(n_pages(nb), 4);
    let n = nth(nb, 2);
    let an = label(view_of(a));
    let nn = label(view_of(n));
    assert_eq!(view_calls(n), format!("new related {an};"));
    let want = format!("load fake:create;created {nn};");
    assert!(view_calls(a).ends_with(&want));
    assert_eq!(current(nb), 0);
    load(n, "fake:ready");
    assert_eq!(current(nb), 2);
    spin();
    assert!(focus_in(&f, view_of(n)));
    expect(&format!("[notice {nn}][chrome]"));
    // window.close(): closed once its call is over (the panels updated)
    load(n, "fake:close");
    assert_eq!(n_pages(nb), 4);
    wait_for(|| n_pages(nb) == 3);
    // An address for the default application; a file not shown
    load(a, "fake:external");
    load(a, "fake:file");
    expect("[chrome][rebuilt][launch fake:external][notice Not shown in the tab, opened with the default application: \
            fake:file][launch fake:file]");
    teardown(f);
}

#[cfg(have_webkit)]
fn close() {
    if no_display() {
        return;
    }
    use_fake();
    let f = setup();
    let app = f.app;
    // SAFETY: the fixture's app
    let nb = unsafe { (*app).notebook.ptr() };
    open_uri(app, Some("https://example.org/a"));
    open_uri(app, Some("https://example.org/b"));
    // SAFETY: the app, a notebook
    unsafe { browser_new_tab_in(app, f.nb2.cast()) };
    spin();
    CALLS.with_borrow_mut(String::clear);
    // SAFETY: the app and its widgets
    unsafe {
        // Ctrl+W: the tab with the focus (in the editor notebook)
        assert!(browser_close_shown(app) != 0);
        assert_eq!(n_pages(f.nb2), 1);
        // Else the current page of the preview notebook, when mapped
        grab(f.other);
        set_page(nb, 1);
        assert!(browser_close_shown(app) != 0);
        assert_eq!(n_pages(nb), 2);
        grab(f.other);
        g::gtk_widget_set_visible((*app).viewer_box.ptr(), 0);
        assert!(browser_close_shown(app) == 0);
        g::gtk_widget_set_visible((*app).viewer_box.ptr(), 1);
        set_page(nb, 0);
        assert!(browser_close_shown(app) == 0);
        assert!(browser_close_shown(null_mut()) == 0);
    }
    // A middle click on the tab
    let b = nth(nb, 1);
    gesture(tab_of(nb, b), BUTTON_MIDDLE, c"released");
    assert_eq!(n_pages(nb), 1);
    expect("[chrome][rebuilt][chrome][rebuilt][chrome][rebuilt]"); // the panels updated after each
    // The tab menu: Add Bookmark… (after the menu), Close. GTK 4.14 under
    // Xvfb (GitHub CI) lays a popover out on no monitor and fails a GDK
    // assertion (see rust/lookin/tests/unit/canvas/canvas_menu.rs)
    // SAFETY: a plain GTK call
    if unsafe { g::gtk_get_minor_version() } < 18 {
        teardown(f);
        return;
    }
    open_uri(app, Some("https://example.org/m"));
    let b = nth(nb, 1);
    CALLS.with_borrow_mut(String::clear);
    gesture(tab_of(nb, b), BUTTON_SECONDARY, c"pressed");
    let pop = find_popover(tab_of(nb, b));
    assert!(!pop.is_null());
    emit(find_button(pop, "Add Bookmark…"), c"clicked");
    wait_for(|| calls_len() > 0);
    expect(&format!("[bookmark https://example.org/m {}]", label(view_of(b))));
    gesture(tab_of(nb, b), BUTTON_SECONDARY, c"pressed");
    let pop = find_popover(tab_of(nb, b));
    emit(find_button(pop, "Close Tab"), c"clicked");
    wait_for(|| n_pages(nb) == 1);
    // No page: nothing to bookmark
    open_uri(app, None);
    let b = nth(nb, 1);
    CALLS.with_borrow_mut(String::clear);
    gesture(tab_of(nb, b), BUTTON_SECONDARY, c"pressed");
    let pop = find_popover(tab_of(nb, b));
    emit(find_button(pop, "Add Bookmark…"), c"clicked");
    wait_for(|| calls_len() > 0);
    expect("[notice This tab has no page to bookmark]");
    teardown(f);
}

#[cfg(have_webkit)]
fn workspaces() {
    if no_display() {
        return;
    }
    use_fake();
    let f = setup();
    let app = f.app;
    // SAFETY: the fixture's app, its workspaces and widgets
    unsafe {
        let nb = (*app).notebook.ptr();
        open_uri(app, Some("https://example.org/a"));
        open_uri(app, Some("https://example.org/b"));
        browser_new_tab_in(app, f.nb2.cast());
        let a = nth(nb, 1);
        let ws = &raw mut (*app).workspaces[0];
        let ws1 = &raw mut (*app).workspaces[1];
        // Hidden: the preview notebook's tabs put aside, the others stay
        browser_workspace_hidden(app, ws);
        assert_eq!(n_pages(nb), 1);
        assert_eq!(n_pages(f.nb2), 2);
        assert_eq!((*(*ws).browser_pages).len, 2);
        assert!(*(*(*ws).browser_pages).pdata == a.cast());
        // Closed while aside (window.close())
        load(a, "fake:close");
        wait_for(|| (*(*ws).browser_pages).len == 1);
        browser_workspace_hidden(app, ws1); // none: no array
        assert!((*ws1).browser_pages.is_null());
        // Shown: back, last
        CALLS.with_borrow_mut(String::clear);
        browser_workspace_shown(app, ws);
        assert!((*ws).browser_pages.is_null());
        assert_eq!(n_pages(nb), 2);
        assert_eq!(page_uri(nth(nb, 1)).as_deref(), Some("https://example.org/b"));
        expect("[chrome]");
        browser_workspace_shown(app, ws);
        browser_workspace_shown(null_mut(), ws);
        browser_workspace_hidden(app, null_mut());
        // Removed, the current one: its tabs go; another: its kept tabs go
        (*app).current_ws.set(0);
        browser_workspace_removed(app, ws);
        assert_eq!(n_pages(nb), 1);
        open_uri(app, Some("https://example.org/c"));
        browser_workspace_hidden(app, ws);
        browser_workspace_removed(app, ws1);
        assert!(!(*ws).browser_pages.is_null());
        (*app).current_ws.set(1);
        browser_workspace_removed(app, ws);
        assert!((*ws).browser_pages.is_null());
        browser_workspace_removed(null_mut(), ws);
    }
    teardown(f);
}

/// No engine: an address to the default application, an empty tab a notice
fn no_engine_body() {
    let f = setup();
    let app = f.app;
    // SAFETY: the fixture's app and notebooks
    unsafe {
        assert!(browser_available() == 0);
        browser_open(app, c"https://example.org/a".as_ptr());
        browser_open(app, std::ptr::null());
        browser_new_tab_in(app, f.nb2.cast());
        assert!(browser_open_in(app, c"https://example.org/a".as_ptr(), f.nb2.cast()).is_null());
        assert!(browser_close_shown(app) == 0);
    }
    const WHY: &str = "Browser tabs need WebKitGTK 6.0 (install libwebkitgtk-6.0-dev and rebuild)";
    expect(&format!("[launch https://example.org/a][notice {WHY}][notice {WHY}]"));
    // SAFETY: the app
    assert_eq!(n_pages(unsafe { (*app).notebook.ptr() }), 1);
    assert_eq!(n_pages(f.nb2), 1);
    teardown(f);
}

fn no_engine() {
    if no_display() {
        return;
    }
    #[cfg(have_webkit)]
    {
        // SAFETY: plain GLib test calls
        unsafe {
            if glib::g_test_subprocess() != 0 {
                no_engine_body();
                return;
            }
            // The module is opened once per process: a subprocess without it
            crate::support::setenv("LOOKINFILES_MODULEDIR",
                                   concat!(env!("LOOKIN_C_LIB_DIR"), "/tests/fake-webkit/not-there"));
            glib::g_test_trap_subprocess(std::ptr::null(), 0, glib::G_TEST_SUBPROCESS_INHERIT_STDERR);
            assert!(glib::g_test_trap_has_passed() != 0);
        }
    }
    #[cfg(not(have_webkit))]
    no_engine_body();
}
