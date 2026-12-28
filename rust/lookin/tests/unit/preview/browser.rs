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
//! button (test_hooks::CLICK_BUTTON) are replaced.
//! Needs a display: skipped without one.

// Without WebKitGTK, the helpers of its cases are left unused
#![cfg_attr(not(have_webkit), allow(unused_imports, dead_code))]

use crate::support::app::{app_new, notebook, notice, viewer_box};
use crate::support::display::no_display;
#[cfg(have_webkit)]
use crate::support::gui::{click, emit, focus_in, key, label_text as label, sensitive, tooltip};
use crate::support::{iterate, Suite};
use gtk4::prelude::*;
#[cfg(have_webkit)]
use gtk4::Widget;
use gtk4::{Entry, Label, Notebook, Orientation, Window};
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::App;
use lookin::preview::browser::{
    browser_available, browser_close_shown, browser_new_tab_in, browser_open, browser_open_in,
};
#[cfg(have_webkit)]
use lookin::preview::browser::{
    browser_page_uri, browser_workspace_hidden, browser_workspace_removed, browser_workspace_shown,
};
use lookin::test_hooks::{CLICK_BUTTON, URI_LAUNCHER_LAUNCH};
use lookin::widgets::dialog::{dismiss_top, is_open, window_overlay_new, AppDialog};
use std::cell::{Cell, RefCell};

#[cfg(have_webkit)]
const CASES: &[(&str, fn())] = &[
    ("open", open),
    ("page", page),
    ("windows", windows),
    ("close", close),
    ("workspaces", workspaces),
    ("no_engine", no_engine),
];
#[cfg(not(have_webkit))]
const CASES: &[(&str, fn())] = &[("no_engine", no_engine)];

pub const SUITE: Suite =
    Suite { name: "browser", display: true, cases: CASES, init: Some(init), fini: Some(fini), ..Suite::BASE };

thread_local! {
    /// events, notices, launches
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    static BUTTON: Cell<u32> = const { Cell::new(1) };
}

fn init() {
    URI_LAUNCHER_LAUNCH.set(Some(fake_launch));
    CLICK_BUTTON.set(Some(fake_button));
}

fn fini() {
    URI_LAUNCHER_LAUNCH.set(None);
    CLICK_BUTTON.set(None);
}

fn push(s: &str) {
    CALLS.with_borrow_mut(|c| c.push_str(s));
}

fn fake_launch(uri: &str) {
    push(&format!("[launch {uri}]"));
}

fn fake_button(_gesture: &gtk4::GestureClick) -> u32 {
    BUTTON.get()
}

fn on_chrome(_a: App) {
    push("[chrome]");
}
fn on_layout(_a: App) {
    push("[layout]");
}
fn on_rebuilt(_a: App) {
    push("[rebuilt]");
}
fn on_next(_a: App) {
    push("[next panel]");
}
fn on_prev(_a: App) {
    push("[previous panel]");
}
fn on_status(a: App) {
    push(&format!("[notice {}]", notice(a).unwrap_or("NULL".to_string())));
}
fn on_bookmark(a: App) {
    let (t, n) = (crate::support::text(&a.requests.bookmark_target), crate::support::text(&a.requests.bookmark_name));
    push(&format!("[bookmark {} {}]", t.as_deref().unwrap_or("(null)"), n.as_deref().unwrap_or("(null)")));
}

struct Fixture {
    app: App,
    win: Window,
    nb: Notebook,
    nb2: Notebook,
    other: Entry,
}

fn setup() -> Fixture {
    CALLS.with_borrow_mut(String::clear);
    let app = app_new();
    app.workspaces.count.set(2);
    let win = Window::new();
    win.set_default_size(800, 400);
    app.frame.window.set(Some(&win));
    let bx = gtk4::Box::new(Orientation::Horizontal, 0);
    win.set_child(Some(&window_overlay_new(Some(bx.upcast_ref()))));
    let viewer = viewer_box(app);
    viewer.set_hexpand(true);
    let nb = notebook(app);
    nb.append_page(&Label::new(Some("preview")), None::<&Label>);
    bx.append(&viewer);
    let nb2 = Notebook::new();
    nb2.set_hexpand(true);
    nb2.append_page(&Label::new(Some("editor")), None::<&Label>);
    bx.append(&nb2);
    let other = Entry::new();
    bx.append(&other);
    app_events_subscribe(app, AppEvent::ChromeChanged, Some(on_chrome));
    app_events_subscribe(app, AppEvent::LayoutChanged, Some(on_layout));
    app_events_subscribe(app, AppEvent::LayoutRebuilt, Some(on_rebuilt));
    app_events_subscribe(app, AppEvent::FocusNextPanel, Some(on_next));
    app_events_subscribe(app, AppEvent::FocusPrevPanel, Some(on_prev));
    app_events_subscribe(app, AppEvent::StatusChanged, Some(on_status));
    app_events_subscribe(app, AppEvent::AddBookmark, Some(on_bookmark));
    win.present();
    while !other.is_mapped() {
        iterate(true);
    }
    Fixture { app, win, nb, nb2, other }
}

fn spin() {
    while iterate(false) {}
}

fn teardown(f: Fixture) {
    for ws in &f.app.workspaces.layouts[..2] {
        ws.browser_pages.clear();
    }
    f.win.destroy();
    spin();
    app_events_free(f.app);
    f.app.requests.bookmark_target.clear();
    f.app.requests.bookmark_name.clear();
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
fn nth(nb: &Notebook, i: u32) -> Widget {
    nb.nth_page(Some(i)).expect("a page")
}

fn n_pages(nb: &Notebook) -> u32 {
    nb.n_pages()
}

#[cfg(have_webkit)]
fn current(nb: &Notebook) -> Option<u32> {
    nb.current_page()
}

#[cfg(have_webkit)]
mod engine {
    use super::*;
    use crate::support::gui::{all_of, ancestor, child, controllers, find_label, first, last, to};
    use gtk4::glib::ffi as glib;
    use gtk4::{Button, GestureClick, Popover, PropagationPhase};
    #[cfg(have_webview2)]
    use lookin::capi::web_engine::web_engine_load;
    use lookin::gtk_glue::get_data_ptr;
    #[cfg(not(have_webview2))]
    use lookin::preview::web_engine::web_engine_load;

    pub fn use_fake() {
        crate::support::setenv("LOOKINFILES_MODULEDIR", concat!(env!("LOOKIN_C_LIB_DIR"), "/tests/fake-webkit/ok"));
    }

    /// A browser page's parts: the bar's children (back, forward, reload,
    /// the address), the view, the tab's title
    pub fn bar_child(page: &Widget, n: usize) -> Widget {
        child(first(page), n)
    }

    pub fn entry(page: &Widget) -> Entry {
        to(bar_child(page, 3))
    }

    pub fn view_of(page: &Widget) -> Widget {
        last(page)
    }

    pub fn tab_of(nb: &Notebook, page: &Widget) -> Widget {
        nb.tab_label(page).expect("a tab")
    }

    pub fn title_of(nb: &Notebook, page: &Widget) -> String {
        label(last(tab_of(nb, page)))
    }

    pub fn address(page: &Widget) -> String {
        entry(page).text().into()
    }

    /// The stand-in view's log (a GString of its C code)
    fn calls_of(page: &Widget) -> *mut glib::GString {
        get_data_ptr(&view_of(page), c"calls").cast()
    }

    pub fn view_calls(page: &Widget) -> String {
        // SAFETY: a live GString
        unsafe { std::ffi::CStr::from_ptr((*calls_of(page)).str) }.to_str().unwrap().to_string()
    }

    pub fn clear_calls(page: &Widget) {
        // SAFETY: a live GString
        unsafe { glib::g_string_truncate(calls_of(page), 0) };
    }

    pub fn page_uri(page: impl AsRef<Widget>) -> Option<String> {
        browser_page_uri(page.as_ref()).map(|u| String::from_utf8(u).unwrap())
    }

    pub fn load(page: &Widget, uri: &str) {
        let u = crate::support::cstr(uri);
        // SAFETY: the stand-in view; a C string
        unsafe { web_engine_load(view_of(page).as_ptr(), u.as_ptr()) };
    }

    pub fn progress(page: &Widget) -> f64 {
        entry(page).progress_fraction()
    }

    /// Emit signal on the click gesture of w for button b
    pub fn gesture(w: Widget, b: u32, signal: &str) {
        for c in controllers::<GestureClick>(w) {
            // Not GTK's own gestures (the label's selection: bubble phase)
            if c.button() == b && (b != 0 || c.propagation_phase() == PropagationPhase::Capture) {
                c.emit_by_name::<()>(signal, &[&1i32, &1.0f64, &1.0f64]);
            }
        }
    }

    pub fn find_button(root: &Popover, text: &str) -> Button {
        find_label(root, text).and_then(ancestor).expect("the button")
    }

    pub fn find_popover(root: Widget) -> Popover {
        all_of::<Popover>(root).into_iter().find(|p| p.get_visible()).expect("the menu")
    }

    /// Until the condition, 5 s at most
    pub fn wait_for(cond: impl FnMut() -> bool) {
        assert!(crate::support::wait_for(std::time::Duration::from_secs(5), cond));
    }

    pub fn open_uri(app: App, uri: Option<&str>) {
        browser_open(app, uri.map(str::as_bytes));
    }

    pub fn set_page(nb: &Notebook, n: u32) {
        nb.set_current_page(Some(n));
    }
}

#[cfg(have_webkit)]
use engine::*;

#[cfg(have_webkit)]
mod keys {
    use gtk4::gdk::ffi as gd;
    pub const ESCAPE: i32 = gd::GDK_KEY_Escape;
    pub const L_LOWER: i32 = gd::GDK_KEY_l;
    pub const L_UPPER: i32 = gd::GDK_KEY_L;
    pub const A_LOWER: i32 = gd::GDK_KEY_a;
    pub const F5: i32 = gd::GDK_KEY_F5;
    pub const F6: i32 = gd::GDK_KEY_F6;
    pub const TAB: i32 = gd::GDK_KEY_Tab;
    pub const ISO_LEFT_TAB: i32 = gd::GDK_KEY_ISO_Left_Tab;
    pub const PAGE_UP: i32 = gd::GDK_KEY_Page_Up;
    pub const PAGE_DOWN: i32 = gd::GDK_KEY_Page_Down;
    pub const SHIFT: u32 = gd::GDK_SHIFT_MASK;
    pub const CONTROL: u32 = gd::GDK_CONTROL_MASK;
    pub const BUTTON_MIDDLE: u32 = gd::GDK_BUTTON_MIDDLE as u32;
    pub const BUTTON_SECONDARY: u32 = gd::GDK_BUTTON_SECONDARY as u32;
}
#[cfg(have_webkit)]
use keys::*;

#[cfg(have_webkit)]
fn open() {
    if no_display() {
        return;
    }
    use_fake();
    let f = setup();
    let (app, nb) = (f.app, &f.nb);
    assert!(browser_available());
    // An address: the panel shown, the page current with the focus
    app.preview.panel.get().unwrap().set_visible(false);
    open_uri(app, Some("https://example.org/a"));
    expect("[notice fake view 1][chrome][layout][chrome][rebuilt]");
    assert!(app.preview.panel.get().unwrap().get_visible());
    assert_eq!(n_pages(nb), 2);
    let a = &nth(nb, 1);
    assert_eq!(current(nb), Some(1));
    spin();
    assert!(focus_in(&f.win, view_of(a)));
    assert_eq!(view_calls(a), "new related NULL;load https://example.org/a;");
    assert_eq!(page_uri(a).as_deref(), Some("https://example.org/a"));
    assert_eq!(address(a), "https://example.org/a");
    assert_eq!(title_of(nb, a), "fake view 1");
    assert_eq!(tooltip(tab_of(nb, a)).as_deref(), Some("fake view 1"));
    assert!(nb.tab_is_reorderable(a));
    assert!(nb.tab_is_detachable(a));
    // One load: loading (Stop), forward only
    assert!(!sensitive(bar_child(a, 0)));
    assert!(sensitive(bar_child(a, 1)));
    assert_eq!(tooltip(bar_child(a, 2)).as_deref(), Some("Stop (Escape)"));
    assert_eq!(progress(a), 0.25);
    // Empty: the focus in the bar, "New Tab", no address
    open_uri(app, None);
    expect("[notice fake view 2][chrome]");
    let b = &nth(nb, 2);
    spin();
    assert!(focus_in(&f.win, bar_child(b, 3)));
    assert_eq!(title_of(nb, b), "New Tab");
    assert_eq!(page_uri(b), None);
    assert_eq!(tooltip(bar_child(b, 2)).as_deref(), Some("Reload (F5)"));
    // about:blank: no address either
    load(b, "about:blank");
    assert_eq!(page_uri(b), None);
    assert_eq!(address(b), "");
    // In another notebook, shown; NULL: the preview notebook
    browser_new_tab_in(app, Some(&f.nb2));
    assert_eq!(n_pages(&f.nb2), 2);
    assert_eq!(current(&f.nb2), Some(1));
    browser_new_tab_in(app, None);
    assert_eq!(n_pages(nb), 4);
    assert_eq!(current(nb), Some(3));
    expect("[notice fake view 3][chrome][notice fake view 4][chrome]");
    // Not shown; no address of a widget not a page
    let c = &browser_open_in(app, b"https://example.org/c", &f.nb2).unwrap();
    assert!(*c == nth(&f.nb2, 2));
    assert_eq!(current(&f.nb2), Some(1));
    assert_eq!(address(c), "https://example.org/c");
    assert_eq!(page_uri(&f.other), None);
    expect("[notice fake view 5][chrome]");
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
    let nb = &f.nb;
    open_uri(app, Some("https://example.org/a"));
    let a = &nth(nb, 1);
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
    bar_child(a, 3).grab_focus();
    entry(a).set_text("typing");
    load(a, "https://example.org/x");
    assert_eq!(address(a), "typing");
    // Escape in the bar: the address back, the focus in the page
    assert!(key(a, ESCAPE, 0));
    assert_eq!(address(a), "https://example.org/x");
    assert!(focus_in(&f.win, view_of(a)));
    // Typed and Enter: the address made a URI, loaded, the page focused
    bar_child(a, 3).grab_focus();
    entry(a).set_text("example.org/typed");
    emit(&entry(a), "activate");
    assert!(focus_in(&f.win, view_of(a)));
    entry(a).set_text("");
    emit(&entry(a), "activate"); // nothing
    assert_eq!(view_calls(a), "load https://example.org/b;load https://example.org/x;load https://example.org/typed;");
    clear_calls(a);
    // The buttons: loads 4, loading: Stop
    click(bar_child(a, 0));
    click(bar_child(a, 1));
    click(bar_child(a, 2));
    load(a, "https://example.org/d"); // not loading
    click(bar_child(a, 2));
    assert_eq!(view_calls(a), "back;forward;stop;load https://example.org/d;reload;");
    clear_calls(a);
    // Keys: Ctrl+L to the bar, F5, Escape stops when loading, else passes
    assert!(key(a, L_LOWER, CONTROL));
    assert!(focus_in(&f.win, bar_child(a, 3)));
    // (the address selected)
    assert_eq!(entry(a).selection_bounds(), Some((0, address(a).chars().count() as i32)));
    view_of(a).grab_focus();
    assert!(key(a, L_UPPER, CONTROL));
    assert!(focus_in(&f.win, bar_child(a, 3)));
    view_of(a).grab_focus();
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
    nb.append_page(&Label::new(Some("third")), None::<&Label>);
    set_page(nb, 1);
    assert!(key(a, TAB, CONTROL));
    assert_eq!(current(nb), Some(2));
    set_page(nb, 1);
    assert!(key(a, ISO_LEFT_TAB, CONTROL | SHIFT));
    assert_eq!(current(nb), Some(0));
    set_page(nb, 1);
    assert!(key(a, TAB, CONTROL | SHIFT));
    assert_eq!(current(nb), Some(0));
    nb.remove_page(Some(2));
    set_page(nb, 1);
    assert!(key(a, PAGE_UP, CONTROL));
    assert_eq!(current(nb), Some(0));
    assert!(key(a, PAGE_DOWN, CONTROL));
    assert_eq!(current(nb), Some(1));
    assert!(!key(a, PAGE_DOWN, 0));
    assert!(!key(a, TAB, 0));
    // The mouse's back / forward buttons; another button left
    BUTTON.set(8);
    gesture(view_of(a), 0, "pressed");
    BUTTON.set(9);
    gesture(view_of(a), 0, "pressed");
    BUTTON.set(1);
    gesture(view_of(a), 0, "pressed");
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
    let nb = &f.nb;
    open_uri(app, Some("https://example.org/a"));
    open_uri(app, Some("https://example.org/z"));
    let a = &nth(nb, 1);
    set_page(nb, 0);
    spin();
    CALLS.with_borrow_mut(String::clear);
    // A new window: a tab after this one, its view related; shown when ready
    load(a, "fake:create");
    assert_eq!(n_pages(nb), 4);
    let n = &nth(nb, 2);
    let an = label(view_of(a));
    let nn = label(view_of(n));
    assert_eq!(view_calls(n), format!("new related {an};"));
    let want = format!("load fake:create;created {nn};");
    assert!(view_calls(a).ends_with(&want));
    assert_eq!(current(nb), Some(0));
    load(n, "fake:ready");
    assert_eq!(current(nb), Some(2));
    spin();
    assert!(focus_in(&f.win, view_of(n)));
    expect(&format!("[notice {nn}][chrome]"));
    // window.close(): closed once its call is over (the panels updated)
    load(n, "fake:close");
    assert_eq!(n_pages(nb), 4);
    wait_for(|| n_pages(nb) == 3);
    // An address for the default application, a file not shown: once agreed
    CALLS.with_borrow_mut(String::clear);
    for uri in ["fake:external", "fake:file"] {
        load(a, uri);
        assert!(is_open(&f.win));
        expect("");
        let overlay = f.win.child().unwrap();
        overlay.last_child().and_downcast::<AppDialog>().unwrap().response(gtk4::ResponseType::Ok);
        assert!(!is_open(&f.win));
        expect(&format!("[launch {uri}]"));
    }
    // A local file: never
    load(a, "file:///fake");
    assert!(!is_open(&f.win));
    expect("[notice Address not opened: file:///fake]");
    // One question at a time; after a no, none until the page is reloaded
    load(a, "fake:external");
    load(a, "fake:file");
    expect("[notice Address not opened: fake:file]");
    dismiss_top(&f.win);
    assert!(!is_open(&f.win));
    load(a, "fake:external");
    assert!(!is_open(&f.win));
    expect("[notice Address not opened: fake:external]");
    click(bar_child(a, 2));
    load(a, "fake:external");
    assert!(is_open(&f.win));
    dismiss_top(&f.win);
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
    let nb = &f.nb;
    open_uri(app, Some("https://example.org/a"));
    open_uri(app, Some("https://example.org/b"));
    browser_new_tab_in(app, Some(&f.nb2));
    spin();
    CALLS.with_borrow_mut(String::clear);
    // Ctrl+W: the tab with the focus (in the editor notebook)
    assert!(browser_close_shown(app));
    assert_eq!(n_pages(&f.nb2), 1);
    // Else the current page of the preview notebook, when mapped
    f.other.grab_focus();
    set_page(nb, 1);
    assert!(browser_close_shown(app));
    assert_eq!(n_pages(nb), 2);
    f.other.grab_focus();
    app.preview.panel.get().unwrap().set_visible(false);
    assert!(!browser_close_shown(app));
    app.preview.panel.get().unwrap().set_visible(true);
    set_page(nb, 0);
    assert!(!browser_close_shown(app));
    // A middle click on the tab
    let b = &nth(nb, 1);
    gesture(tab_of(nb, b), BUTTON_MIDDLE, "released");
    assert_eq!(n_pages(nb), 1);
    expect("[chrome][rebuilt][chrome][rebuilt][chrome][rebuilt]"); // the panels updated after each
                                                                   // The tab menu: Add Bookmark… (after the menu), Close. GTK 4.14 under
                                                                   // Xvfb (GitHub CI) lays a popover out on no monitor and fails a GDK
                                                                   // assertion (see rust/lookin/tests/unit/canvas/canvas_menu.rs)
    if gtk4::minor_version() < 18 {
        teardown(f);
        return;
    }
    open_uri(app, Some("https://example.org/m"));
    let b = &nth(nb, 1);
    CALLS.with_borrow_mut(String::clear);
    gesture(tab_of(nb, b), BUTTON_SECONDARY, "pressed");
    let pop = find_popover(tab_of(nb, b));
    click(find_button(&pop, "Add Bookmark…"));
    wait_for(|| calls_len() > 0);
    expect(&format!("[bookmark https://example.org/m {}]", label(view_of(b))));
    gesture(tab_of(nb, b), BUTTON_SECONDARY, "pressed");
    let pop = find_popover(tab_of(nb, b));
    click(find_button(&pop, "Close Tab"));
    wait_for(|| n_pages(nb) == 1);
    // No page: nothing to bookmark
    open_uri(app, None);
    let b = &nth(nb, 1);
    CALLS.with_borrow_mut(String::clear);
    gesture(tab_of(nb, b), BUTTON_SECONDARY, "pressed");
    let pop = find_popover(tab_of(nb, b));
    click(find_button(&pop, "Add Bookmark…"));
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
    let nb = &f.nb;
    open_uri(app, Some("https://example.org/a"));
    open_uri(app, Some("https://example.org/b"));
    browser_new_tab_in(app, Some(&f.nb2));
    let a = &nth(nb, 1);
    let ws = &app.workspaces.layouts[0];
    let ws1 = &app.workspaces.layouts[1];
    // Hidden: the preview notebook's tabs put aside, the others stay
    browser_workspace_hidden(app, ws);
    assert_eq!(n_pages(nb), 1);
    assert_eq!(n_pages(&f.nb2), 2);
    assert_eq!(ws.browser_pages.len(), 2);
    assert!(ws.browser_pages.snapshot()[0] == *a);
    // Closed while aside (window.close())
    load(a, "fake:close");
    wait_for(|| ws.browser_pages.len() == 1);
    browser_workspace_hidden(app, ws1); // none: no array
    assert!(ws1.browser_pages.is_empty());
    // Shown: back, last
    CALLS.with_borrow_mut(String::clear);
    browser_workspace_shown(app, ws);
    assert!(ws.browser_pages.is_empty());
    assert_eq!(n_pages(nb), 2);
    assert_eq!(page_uri(nth(nb, 1)).as_deref(), Some("https://example.org/b"));
    expect("[chrome]");
    browser_workspace_shown(app, ws);
    // Removed, the current one: its tabs go; another: its kept tabs go
    app.workspaces.current.set(0);
    browser_workspace_removed(app, ws);
    assert_eq!(n_pages(nb), 1);
    open_uri(app, Some("https://example.org/c"));
    browser_workspace_hidden(app, ws);
    browser_workspace_removed(app, ws1);
    assert!(!ws.browser_pages.is_empty());
    app.workspaces.current.set(1);
    browser_workspace_removed(app, ws);
    assert!(ws.browser_pages.is_empty());
    teardown(f);
}

/// No engine: an address to the default application, an empty tab says why
fn no_engine_body() {
    let f = setup();
    let app = f.app;
    assert!(!browser_available());
    assert!(!browser_close_shown(app));
    browser_open(app, Some(b"https://example.org/a"));
    browser_open(app, None);
    browser_new_tab_in(app, Some(&f.nb2));
    assert!(browser_open_in(app, b"https://example.org/a", &f.nb2).is_none());
    // The empty tabs opened all the same, the reason in place of the page
    let calls = CALLS.take();
    assert!(calls.starts_with("[launch https://example.org/a]"), "{calls}");
    assert_eq!(n_pages(&f.nb), 2);
    assert_eq!(n_pages(&f.nb2), 2);
    // An address typed there goes to the default browser
    let page = f.nb.nth_page(Some(1)).unwrap();
    let entries = crate::support::gui::all_of::<Entry>(&page);
    entries[0].set_text("https://example.org/b");
    crate::support::gui::emit(&entries[0], "activate");
    expect("[launch https://example.org/b]");
    // Closed: the tab with the focus, the last one opened
    assert!(browser_close_shown(app));
    assert_eq!((n_pages(&f.nb), n_pages(&f.nb2)), (2, 1));
    teardown(f);
}

fn no_engine() {
    if no_display() {
        return;
    }
    #[cfg(have_webkit)]
    {
        if crate::support::subprocess() {
            no_engine_body();
            return;
        }
        // The module is opened once per process: a subprocess without it
        crate::support::setenv(
            "LOOKINFILES_MODULEDIR",
            concat!(env!("LOOKIN_C_LIB_DIR"), "/tests/fake-webkit/not-there"),
        );
        crate::support::trap_subprocess(0);
        crate::support::trap_assert(crate::support::TRAP_PASSED, None);
    }
    #[cfg(not(have_webkit))]
    no_engine_body();
}
