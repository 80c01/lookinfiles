//! Browser tabs (preview/browser.rs): web pages in the preview notebook
//! or the editor area, moved like an editor tab; back / forward / reload
//! buttons, an address bar and the page (web_view.rs). A page opened in a
//! new window becomes a new tab, addresses the engine does not show go to
//! the default application once the user agreed. Each workspace keeps its own browser tabs.

#![forbid(unsafe_code)]

use crate::core::app_events::AppEvent;
use crate::core::app_events::{app_emit, app_layout_begin, notice};
use crate::core::app_slots::Slot;
use crate::core::app_types::{App, VirtualLayout};
use crate::editor::editor_notebooks::{page_set_movable, take_out_page};
use crate::editor::editor_tab_menu::editor_page_show_context_menu_extra;
use crate::gettext::tr;
use crate::glib::{cstring, printf_s};
use crate::preview::web_address::web_address_to_uri;
use crate::preview::web_view::{
    web_view_available, WebView, WebViewEvents, WEB_ENGINE_LOADING, WEB_ENGINE_PROGRESS, WEB_ENGINE_TITLE,
    WEB_ENGINE_URI,
};
use crate::theme::icons::{icon_button, icon_button_content, icon_label};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::dialog::{is_open, AppDialog};
use crate::widgets::focus_route;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::ResponseType;
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

struct BrowserTab {
    app: App,
    /// The notebook page (it owns the tab: the tab goes with it)
    page: glib::WeakRef<gtk4::Box>,
    /// Held: the page keeps the view, this keeps it usable by the signals
    /// of the bar until the tab goes with its page
    view: OnceCell<WebView>,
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
    /// The user said no to an address for another application: the page
    /// does not ask again until the user loads an address or reloads
    refused: Cell<bool>,
}

thread_local! {
    /// The tabs, while their page lives
    static TABS: RefCell<Vec<Rc<BrowserTab>>> = const { RefCell::new(Vec::new()) };
}

impl BrowserTab {
    fn page(&self) -> Option<gtk4::Box> {
        self.page.upgrade()
    }

    /// The engine's view (None while it is being made)
    fn view(&self) -> Option<&WebView> {
        self.view.get()
    }

    /// Give the page the focus
    fn focus_view(&self) {
        if let Some(view) = self.view() {
            view.widget().grab_focus();
        }
    }
}

/// The tab whose page is page
fn tab_of(page: &gtk4::Widget) -> Option<Rc<BrowserTab>> {
    TABS.with(|t| {
        t.borrow().iter().find(|bt| bt.page().is_some_and(|p| p.upcast_ref::<gtk4::Widget>() == page)).cloned()
    })
}

/// The default application for uri (the system browser for web pages)
fn launch_external(window: &Slot<gtk4::Window>, uri: &[u8]) {
    crate::test_hooks::launch_uri(std::str::from_utf8(uri).unwrap_or_default(), window.get().as_ref());
}

/// true when built with a web engine (browser tabs available)
pub fn browser_available() -> bool {
    web_view_available()
}

fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    theme_add_css_str(".browser-page { background-color: @bg_view; }.browser-page .browser-bar { padding: 3px 8px; background-color: @bg_bar; border-bottom: 1px solid @border; font-size: @size_bar; color: @fg; }.browser-page .browser-bar button { padding: 0 6px; border: none; min-height: 23px; }.browser-page .browser-bar entry { min-height: 22px; padding-top: 0; padding-bottom: 0; font-size: @size_normal; }");
}

/// The notebook holding page, if any
fn notebook_of(page: &gtk4::Widget) -> Option<gtk4::Notebook> {
    let nb = page.parent()?.ancestor(gtk4::Notebook::static_type())?.downcast::<gtk4::Notebook>().ok()?;
    nb.page_num(page).is_some().then_some(nb)
}

/// The application's preview notebook
fn preview_notebook(app: App) -> gtk4::Notebook {
    app.frame.notebook.get().expect("the preview notebook")
}

/// The tab holding the keyboard focus
fn focused_tab(app: App) -> Option<Rc<BrowserTab>> {
    {
        if !app.frame.window.is_set() {
            return None;
        }
        let window: gtk4::Window = app.frame.window.get().and_downcast().expect("the main window");
        let mut w = gtk4::prelude::GtkWindowExt::focus(&window);
        while let Some(widget) = w {
            if let Some(bt) = tab_of(&widget) {
                return Some(bt);
            }
            w = widget.parent();
        }
        None
    }
}

/// The browser pages of the preview notebook, in order
fn notebook_pages(app: App) -> Vec<gtk4::Widget> {
    {
        if !app.frame.notebook.is_set() {
            return Vec::new();
        }
        let nb = preview_notebook(app);
        (0..nb.n_pages()).filter_map(|i| nb.nth_page(Some(i))).filter(|p| tab_of(p).is_some()).collect()
    }
}

fn focus_within(w: &impl IsA<gtk4::Widget>) -> bool {
    w.state_flags().contains(gtk4::StateFlags::FOCUS_WITHIN)
}

impl BrowserTab {
    fn update_buttons(&self) {
        let Some(view) = self.view() else { return };
        let loading = view.is_loading();
        self.back_btn.set_sensitive(view.can_go_back());
        self.forward_btn.set_sensitive(view.can_go_forward());
        if loading != self.loading.get() {
            self.loading.set(loading);
            icon_button_content(&self.reload_btn, if loading { "process-stop" } else { "view-refresh" }, None);
            self.reload_btn
                .set_tooltip_text(Some(if loading { tr("Stop (Escape)") } else { tr("Reload (F5)") }.as_str()));
        }
        if !loading {
            self.entry.set_progress_fraction(0.0);
        }
    }

    /// The address the engine gives (None: no view or none)
    fn engine_uri(&self) -> Option<Vec<u8>> {
        self.view()?.uri()
    }

    /// The page's address, None for none or about:blank
    fn page_uri(&self) -> Option<Vec<u8>> {
        self.engine_uri().filter(|uri| !uri.is_empty() && uri != b"about:blank")
    }

    fn page_title(&self) -> Option<Vec<u8>> {
        self.view()?.title()
    }
}

fn lossy(s: &[u8]) -> String {
    String::from_utf8_lossy(s).into_owned()
}

impl BrowserTab {
    /// The address bar shows the page's URI, unless it is being edited
    fn show_address(&self) {
        self.entry.set_text(&lossy(&self.page_uri().unwrap_or_default()));
    }

    fn update_title(&self) {
        let text = self
            .page_title()
            .filter(|t| !t.is_empty())
            .or_else(|| self.page_uri())
            .map(|t| lossy(&t))
            .unwrap_or_else(|| tr("New Tab"));
        self.title.set_text(&text);
        self.label.set_tooltip_text(Some(&text));
    }

    fn on_progress(&self) {
        let Some(p) = self.view().map(WebView::progress) else { return };
        self.entry.set_progress_fraction(if self.loading.get() && p < 1.0 { p } else { 0.0 });
    }
}

/// The preview panel holds the tabs: show it when hidden
fn show_preview_panel(app: App) {
    {
        let Some(viewer) = app.preview.panel.get() else { return };
        if viewer.get_visible() {
            return;
        }
        app_layout_begin(app);
        viewer.set_visible(true);
        app_emit(app, AppEvent::ChromeChanged);
        app_emit(app, AppEvent::LayoutRebuilt);
    }
}

impl BrowserTab {
    fn show(&self, focus_page: bool) {
        let app = self.app;
        let Some(page) = self.page() else { return };
        let Some(nb) = notebook_of(page.upcast_ref()) else { return };
        if app.frame.notebook.get().as_ref() == Some(nb.upcast_ref()) {
            show_preview_panel(app);
        }
        nb.set_current_page(nb.page_num(&page));
        if focus_page {
            self.focus_view();
        } else {
            self.entry.grab_focus();
        }
    }
}

/// Put the page in nb (None: the preview notebook) at position (None:
/// last); it moves like an editor tab (drag, Ctrl+Alt+Arrow, its menu)
fn insert_page(app: App, bt: &BrowserTab, nb: Option<&gtk4::Notebook>, position: Option<u32>) {
    {
        let Some(page) = bt.page() else { return };
        let preview;
        let nb = match nb {
            Some(nb) => nb,
            None => {
                preview = preview_notebook(app);
                &preview
            }
        };
        nb.insert_page(&page, Some(&bt.label), position);
        nb.set_tab_reorderable(&page, true);
        nb.set_tab_detachable(&page, true);
        app_emit(app, AppEvent::ChromeChanged); // the split button shows with a tab
    }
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

impl BrowserTab {
    /// Take the tab out of its notebook (the page and the tab are freed), or
    /// of the hidden workspace keeping it
    fn close(&self) {
        let app = self.app;
        let Some(closed) = self.page() else { return };
        let closed: gtk4::Widget = closed.upcast();
        let nb = notebook_of(&closed);
        let shown = app.frame.window.get().is_some_and(|w| closed.root().as_ref() == Some(w.upcast_ref()));
        if nb.is_some() && shown {
            let focus_back = focus_route::return_target(app, &closed);
            take_out_page(app, &closed); // an editor notebook left empty goes
            focus_route::return_focus(app, focus_back, &closed);
        } else if let Some(nb) = nb {
            // In the editor panel of a hidden workspace: a notebook left empty
            // goes when the workspace shows again
            nb.remove_page(nb.page_num(&closed));
        } else {
            let n = app.workspaces.count.get().clamp(0, app.workspaces.layouts.len() as i32);
            for i in 0..n as usize {
                app.workspaces.layouts[i].browser_pages.remove(&closed);
            }
        }
    }
}

impl WebViewEvents for BrowserTab {
    fn changed(&self, what: u32) {
        if what & WEB_ENGINE_URI != 0 && !focus_within(&self.entry) {
            self.show_address();
        }
        if what & (WEB_ENGINE_URI | WEB_ENGINE_TITLE) != 0 {
            self.update_title();
        }
        if what & WEB_ENGINE_LOADING != 0 {
            self.update_buttons();
        }
        if what & WEB_ENGINE_PROGRESS != 0 {
            self.on_progress();
        }
    }

    /// A new tab after this one, shown once the engine is ready
    fn create(&self, opener: &WebView) -> Option<WebView> {
        let (nt, _page) = tab_new(self.app, Some(opener));
        let page = self.page();
        let nb = page.as_ref().and_then(|p| notebook_of(p.upcast_ref()));
        let at = nb.as_ref().zip(page).and_then(|(nb, p)| nb.page_num(&p)).map(|i| i + 1);
        insert_page(self.app, &nt, nb.as_ref(), at);
        nt.view().cloned()
    }

    fn ready_to_show(&self) {
        self.show(true);
    }

    fn close(&self) {
        // Closed once the view's signal is over
        let Some(page) = self.page() else { return };
        glib::idle_add_local_once(move || {
            if let Some(bt) = tab_of(page.upcast_ref()) {
                bt.close();
            }
        });
    }

    /// An address the tab does not show: its application, once the user
    /// agreed (a page gets here by itself, without a click). A local file is
    /// refused: a page beside a program would start it
    fn external(&self, uri: &[u8], _not_shown: bool) {
        let window = self.app.frame.window.get();
        let is_file = uri.get(..5).is_some_and(|s| s.eq_ignore_ascii_case(b"file:"));
        let text = std::str::from_utf8(uri).ok().filter(|_| !is_file && !self.refused.get());
        match (text, window) {
            (Some(text), Some(window)) if !is_open(&window) => self.ask_external(text, &window),
            _ => notice(self.app, Some(&printf_s(&tr("Address not opened: %s"), uri)), false),
        }
    }

    fn notice(&self, message: &[u8]) {
        notice(self.app, Some(message), false);
    }
}

impl BrowserTab {
    /// Ask whether uri goes to its application (not waited for: this is
    /// called by a signal of the engine)
    fn ask_external(&self, uri: &str, window: &gtk4::Window) {
        let dlg = AppDialog::new(Some(&tr("Open With Another Application?")), Some(window));
        dlg.add_button(&tr("_Cancel"), ResponseType::Cancel);
        dlg.add_button(&tr("_Open"), ResponseType::Ok);
        dlg.set_default_response(ResponseType::Cancel);
        let bx = dlg.content_area();
        bx.set_spacing(8);
        for text in [&tr("The page asks to open this address with another application:"), uri] {
            let label = gtk4::Label::new(Some(text));
            label.set_xalign(0.0);
            label.set_wrap(true);
            label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            label.set_max_width_chars(70);
            label.set_lines(6);
            label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            bx.append(&label);
        }
        let (app, page, uri) = (self.app, self.page.clone(), uri.to_string());
        dlg.connect_response(move |dlg, response| {
            dlg.destroy();
            if response == ResponseType::Ok {
                launch_external(&app.frame.window, uri.as_bytes());
            } else if let Some(bt) = page.upgrade().and_then(|p| tab_of(p.upcast_ref())) {
                bt.refused.set(true);
            }
        });
        dlg.present();
    }

    fn go_to_address(&self) {
        self.refused.set(false);
        let Some(uri) = web_address_to_uri(self.entry.text().as_bytes()) else { return };
        let Some(view) = self.view() else { return };
        if !web_view_available() {
            launch_external(&self.app.frame.window, &uri);
            return;
        }
        view.load(&cstring(&uri));
        self.focus_view();
    }

    fn reload_or_stop(&self) {
        self.refused.set(false);
        let Some(view) = self.view() else { return };
        if view.is_loading() {
            view.stop();
        } else {
            view.reload();
        }
    }

    /// Back or forward in the tab's pages
    fn go(&self, back: bool) {
        let Some(view) = self.view() else { return };
        if back {
            view.go_back();
        } else {
            view.go_forward();
        }
    }
}

fn on_menu_close(page: &gtk4::Widget) {
    if let Some(bt) = tab_of(page) {
        bt.close();
    }
}

/// Add Bookmark… of the tab menu: the page's address, named after its title
fn on_menu_bookmark(page: &gtk4::Widget) {
    let Some(bt) = tab_of(page) else { return };
    let Some(uri) = bt.engine_uri().filter(|u| !u.is_empty()) else {
        notice(bt.app, Some(tr("This tab has no page to bookmark").as_bytes()), false);
        return;
    };
    let title = bt.page_title();
    let app = bt.app;
    // After the context menu is gone: the bookmark dialog is modal
    glib::idle_add_local_once(move || {
        app.requests.bookmark_target.set(Some(&uri));
        app.requests.bookmark_name.set(title.as_deref());
        app_emit(app, AppEvent::AddBookmark);
    });
}

impl BrowserTab {
    /// Keys of the tab, before the page gets them: Ctrl+L, F5, Escape, and the
    /// tab / panel keys that have a modifier or are function keys (the page
    /// keeps every key it could type)
    fn on_key(&self, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        use gdk::ModifierType as M;
        let app = self.app;
        let mods = state & (M::CONTROL_MASK | M::SHIFT_MASK | M::ALT_MASK);
        let page_nb = || self.page().and_then(|p| notebook_of(p.upcast_ref()));
        if mods == M::CONTROL_MASK && (keyval == gdk::Key::l || keyval == gdk::Key::L) {
            self.entry.grab_focus();
            self.entry.select_region(0, -1);
            return glib::Propagation::Stop;
        }
        if mods.is_empty() && keyval == gdk::Key::F5 {
            self.refused.set(false);
            if let Some(view) = self.view() {
                view.reload();
            }
            return glib::Propagation::Stop;
        }
        if mods.is_empty() && keyval == gdk::Key::Escape {
            if focus_within(&self.entry) {
                self.show_address();
                self.focus_view();
                return glib::Propagation::Stop;
            }
            if let Some(view) = self.view().filter(|v| v.is_loading()) {
                view.stop();
                return glib::Propagation::Stop;
            }
            return glib::Propagation::Proceed;
        }
        if mods - M::SHIFT_MASK == M::CONTROL_MASK && (keyval == gdk::Key::Tab || keyval == gdk::Key::ISO_Left_Tab) {
            let step = if keyval == gdk::Key::ISO_Left_Tab || mods.contains(M::SHIFT_MASK) { -1 } else { 1 };
            if let Some(nb) = page_nb() {
                focus_route::step_tab(app, &nb, step, true);
            }
            return glib::Propagation::Stop;
        }
        if mods == M::CONTROL_MASK && (keyval == gdk::Key::Page_Down || keyval == gdk::Key::Page_Up) {
            if let Some(nb) = page_nb() {
                focus_route::step_tab(app, &nb, if keyval == gdk::Key::Page_Down { 1 } else { -1 }, true);
            }
            return glib::Propagation::Stop;
        }
        if (mods - M::SHIFT_MASK).is_empty() && keyval == gdk::Key::F6 {
            app_emit(
                app,
                if mods.contains(M::SHIFT_MASK) { AppEvent::FocusPrevPanel } else { AppEvent::FocusNextPanel },
            );
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    }
}

/// A button of the bar
fn bar_button(bar: &gtk4::Box, icon: &str, tooltip: &str) -> gtk4::Button {
    let btn = icon_button(icon, Some(tooltip));
    bar.append(&btn);
    btn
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
/// in one); related: the view that opened it
fn tab_new(app: App, related: Option<&WebView>) -> (Rc<BrowserTab>, gtk4::Box) {
    ensure_css();
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    page.add_css_class("browser-page");
    page.set_hexpand(true);
    page.set_vexpand(true);

    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bar.add_css_class("browser-bar");
    let back_btn = bar_button(&bar, "go-previous", &tr("Back"));
    let forward_btn = bar_button(&bar, "go-next", &tr("Forward"));
    let reload_btn = bar_button(&bar, "view-refresh", &tr("Reload (F5)"));
    let entry = gtk4::Entry::new();
    entry.set_placeholder_text(Some(&tr("Address, file path or search")));
    entry.set_input_purpose(gtk4::InputPurpose::Url);
    entry.set_tooltip_text(Some(&tr("Address or words to search (Ctrl+L)")));
    entry.set_hexpand(true);
    bar.append(&entry);
    page.append(&bar);

    let label: gtk4::Widget = icon_label("globe", Some(&tr("New Tab"))).upcast();
    let title: gtk4::Label = label.last_child().and_then(|t| t.downcast().ok()).expect("the label's text");
    let bt = Rc::new(BrowserTab {
        app,
        page: page.downgrade(),
        view: OnceCell::new(),
        back_btn,
        forward_btn,
        reload_btn,
        entry,
        label,
        title,
        loading: Cell::new(false),
        refused: Cell::new(false),
    });
    TABS.with(|t| t.borrow_mut().push(bt.clone()));
    let weak = Rc::downgrade(&bt);
    // The tab goes with its page (out of the list first: freeing it can
    // unreference widgets)
    page.add_weak_ref_notify_local(move || {
        let gone = TABS.with(|t| {
            let mut t = t.borrow_mut();
            t.iter().position(|b| std::ptr::eq(Rc::as_ptr(b), weak.as_ptr())).map(|i| t.remove(i))
        });
        drop(gone);
    });
    bt.back_btn.connect_clicked(on_tab(&bt, |bt| bt.go(true)));
    bt.forward_btn.connect_clicked(on_tab(&bt, |bt| bt.go(false)));
    bt.reload_btn.connect_clicked(on_tab(&bt, BrowserTab::reload_or_stop));
    bt.entry.connect_activate(on_tab(&bt, BrowserTab::go_to_address));

    let events: Weak<BrowserTab> = Rc::downgrade(&bt);
    let web_view = WebView::new(related, events);
    let view = web_view.widget().clone();
    let _ = bt.view.set(web_view);
    view.set_hexpand(true);
    view.set_vexpand(true);
    focus_route::mark_focus(&view);
    // The mouse's back / forward buttons
    let side = gtk4::GestureClick::new();
    side.set_button(0);
    side.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = Rc::downgrade(&bt);
    side.connect_pressed(move |gesture, _, _, _| {
        let Some(bt) = weak.upgrade() else { return };
        let button = crate::test_hooks::click_button(gesture);
        if button != 8 && button != 9 {
            gesture.set_state(gtk4::EventSequenceState::Denied);
            return;
        }
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        bt.go(button == 8);
    });
    view.add_controller(side);
    page.append(&view);

    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = Rc::downgrade(&bt);
    keys.connect_key_pressed(move |_, keyval, _, state| {
        weak.upgrade().map_or(glib::Propagation::Proceed, |bt| bt.on_key(keyval, state))
    });
    page.add_controller(keys);

    page_set_movable(page.upcast_ref());

    bt.title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    bt.title.set_width_chars(12); // minimum width when tabs are crowded
    bt.title.set_max_width_chars(24);
    let mclick = gtk4::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    let weak = Rc::downgrade(&bt);
    mclick.connect_released(move |gesture, _, _, _| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        if let Some(bt) = weak.upgrade() {
            bt.close();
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
        let Some(page) = bt.page() else { return };
        editor_page_show_context_menu_extra(
            bt.app,
            page.upcast_ref(),
            bt.label.upcast_ref(),
            Some(Rc::new(on_menu_close)),
            &tr("Add Bookmark…"),
            Rc::new(on_menu_bookmark),
        );
    });
    bt.label.add_controller(rclick);

    bt.update_buttons();
    (bt, page)
}

/// No engine: an address goes to the default browser; an empty tab opens
/// all the same, the reason in place of the page (on Windows: a notice).
/// True when there is nothing left to do
fn opened_without_engine(app: App, uri: Option<&[u8]>) -> bool {
    if web_view_available() {
        return false;
    }
    if let Some(uri) = uri {
        launch_external(&app.frame.window, uri);
        return true;
    }
    #[cfg(windows)]
    notice(
        app,
        Some(
            tr("Browser tabs need the Microsoft Edge WebView2 Runtime and WebView2Loader.dll next to the program")
                .as_bytes(),
        ),
        false,
    );
    cfg!(windows)
}

impl BrowserTab {
    /// Load uri in the tab, shown in its address bar
    fn load(&self, uri: &[u8]) {
        if let Some(view) = self.view() {
            view.load(&cstring(uri));
        }
        self.entry.set_text(&lossy(uri));
    }
}

/// Open uri in a new browser tab, shown with the focus in the page (None:
/// an empty tab, the focus in the address bar)
pub fn browser_open(app: App, uri: Option<&[u8]>) {
    if opened_without_engine(app, uri) || !app.frame.notebook.is_set() {
        return;
    }
    let (bt, _page) = tab_new(app, None);
    insert_page(app, &bt, None, None);
    if let Some(uri) = uri {
        bt.load(uri);
    }
    bt.show(uri.is_some());
}

/// An empty browser tab, last page of nb (None: the preview notebook)
pub fn browser_new_tab_in(app: App, nb: Option<&gtk4::Notebook>) {
    if opened_without_engine(app, None) || !app.frame.notebook.is_set() {
        return;
    }
    let (bt, _page) = tab_new(app, None);
    insert_page(app, &bt, nb, None);
    bt.show(false);
}

/// The address of the browser tab page, None when page is not a browser
/// tab or shows no page yet
pub fn browser_page_uri(page: &gtk4::Widget) -> Option<Vec<u8>> {
    (*tab_of(page)?).page_uri()
}

/// A new browser tab loading uri, last page of nb, not shown (None without
/// a web engine)
pub fn browser_open_in(app: App, uri: &[u8], nb: &gtk4::Notebook) -> Option<gtk4::Widget> {
    if !app.frame.notebook.is_set() || !web_view_available() {
        return None;
    }
    let (bt, page) = tab_new(app, None);
    insert_page(app, &bt, Some(nb), None);
    bt.load(uri);
    Some(page.upcast())
}

/// Close the browser tab with the focus, else the one shown as the current
/// page of the preview notebook (Ctrl+W); true if it was closed
pub fn browser_close_shown(app: App) -> bool {
    let mut bt = focused_tab(app);
    if bt.is_none() && app.frame.notebook.is_set() {
        // Else the current page of the preview notebook
        let nb = preview_notebook(app);
        let page = nb.current_page().and_then(|i| nb.nth_page(Some(i)));
        bt = page.filter(|p| p.is_mapped()).and_then(|p| tab_of(&p));
    }
    let Some(bt) = bt else { return false };
    bt.close();
    true
}

/// The browser tabs of the workspace left are put aside
pub fn browser_workspace_hidden(app: App, ws: &VirtualLayout) {
    let pages = notebook_pages(app);
    for page in pages {
        detach_page(&page);
        ws.browser_pages.push_held(&page);
    }
}

/// The browser tabs of the workspace shown come back
pub fn browser_workspace_shown(app: App, ws: &VirtualLayout) {
    for page in ws.browser_pages.take() {
        if let Some(bt) = tab_of(&page) {
            if app.frame.notebook.is_set() {
                insert_page(app, &bt, None, None);
            }
        }
    }
}

/// A workspace is removed: its browser tabs go
pub fn browser_workspace_removed(app: App, ws: &VirtualLayout) {
    let cur = app.workspaces.current.get();
    if cur >= 0
        && cur < app.workspaces.count.get()
        && (cur as usize) < app.workspaces.layouts.len()
        && std::ptr::eq(ws, &app.workspaces.layouts[cur as usize])
    {
        for page in notebook_pages(app) {
            detach_page(&page);
        }
    }
    ws.browser_pages.clear();
}
