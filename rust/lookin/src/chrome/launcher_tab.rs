//! The Applications tab: the applications a new tab can hold
//! (chrome/launcher_tab.rs).

#![forbid(unsafe_code)]

use crate::core::app_slots::Slot;
use crate::core::app_types::{App, Frame, VirtualLayout};
use crate::core::view_modes::EditorMode;
use crate::editor::editor::open_untitled;
use crate::editor::editor_notebooks::{move_page, take_out_page};
use crate::gettext::{tr, tr_found, N_};
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::jupyter::ipynb_tab::ipynb_tab_new_untitled;
use crate::notes::notes_actions::notes_new_canvas;
use crate::preview::browser::{browser_available, browser_new_tab_in};
use crate::theme::icons::{file_type_image, file_type_image_update, glyph_image, glyph_image_update, glyph_label};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route;
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib::{self};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const LAUNCHER_KEY: &str = "lookin-launcher-tab";

// EditorMode

/// _() of a string marked with N_()
fn gettext_of(s: &str) -> String {
    tr_found(s).as_deref().unwrap_or(s).to_string()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LaunchKind {
    Web,
    Jupyter,
    Canvas,
    Org,
    Markdown,
    Vim,
    Emacs,
    Notepad,
}

struct LauncherApp {
    id: &'static str,
    kind: LaunchKind,
    label: &'static str,             // N_()
    desc: &'static str,              // N_()
    glyph: Option<&'static str>,     // glyph_image_set(), or None
    file_icon: Option<&'static str>, // file name of a file-type icon, or None
    missing: Option<&'static str>,   // N_(): why it is not available
}

static APPS: [LauncherApp; 8] = [
    LauncherApp {
        id: "web",
        kind: LaunchKind::Web,
        label: N_("Web Browser"),
        desc: N_("Web pages in a tab"),
        glyph: Some("globe"),
        file_icon: None,
        missing: Some(N_("Needs WebKitGTK 6.0 (WebView2 on Windows)")),
    },
    LauncherApp {
        id: "jupyter",
        kind: LaunchKind::Jupyter,
        label: N_("Jupyter Notebook"),
        desc: N_("A new notebook in memory, run cell by cell"),
        glyph: None,
        file_icon: Some("notebook.ipynb"),
        missing: None,
    },
    LauncherApp {
        id: "canvas",
        kind: LaunchKind::Canvas,
        label: N_("Canvas"),
        desc: N_("A new Canvas note: text boxes and pictures on a page"),
        glyph: Some("canvas"),
        file_icon: None,
        missing: None,
    },
    LauncherApp {
        id: "org",
        kind: LaunchKind::Org,
        label: N_("Org-mode"),
        desc: N_("An empty Org-mode document"),
        glyph: None,
        file_icon: Some("notes.org"),
        missing: None,
    },
    LauncherApp {
        id: "markdown",
        kind: LaunchKind::Markdown,
        label: N_("Markdown"),
        desc: N_("An empty Markdown document"),
        glyph: None,
        file_icon: Some("README.md"),
        missing: None,
    },
    LauncherApp {
        id: "vim",
        kind: LaunchKind::Vim,
        label: N_("Vim"),
        desc: N_("An empty editor tab with the Vim keys"),
        glyph: Some("document-edit"),
        file_icon: None,
        missing: None,
    },
    LauncherApp {
        id: "emacs",
        kind: LaunchKind::Emacs,
        label: N_("Emacs"),
        desc: N_("An empty editor tab with the Emacs keys"),
        glyph: Some("document-edit"),
        file_icon: None,
        missing: None,
    },
    LauncherApp {
        id: "notepad",
        kind: LaunchKind::Notepad,
        label: N_("Notepad"),
        desc: N_("An empty editor tab with the usual keys"),
        glyph: Some("text-x-generic"),
        file_icon: None,
        missing: None,
    },
];

/// The state of a tab (held by its page)
struct LauncherTab {
    app: App,
    page: glib::WeakRef<gtk::Widget>,
    label: gtk::Widget,   // the tab header, kept while its workspace is hidden
    hidden_at: Cell<i32>, // its position in the preview notebook when hidden
    list: gtk::ListView,
    empty: gtk::Label,
    filter: gtk::CustomFilter,
    sel: gtk::SingleSelection,
    query: Rc<RefCell<Option<String>>>, // casefolded search text, None when empty
}

fn app_of_id(id: &str) -> Option<&'static LauncherApp> {
    APPS.iter().find(|a| a.id.as_bytes() == id.as_bytes())
}

impl LauncherApp {
    fn is_available(&self) -> bool {
        match self.kind {
            LaunchKind::Web => browser_available(),
            _ => true,
        }
    }
}

fn app_of_item(item: Option<glib::Object>) -> Option<&'static LauncherApp> {
    item.and_downcast::<gtk::StringObject>().and_then(|s| app_of_id(&s.string()))
}

fn tab_of(page: &gtk::Widget) -> Option<Rc<LauncherTab>> {
    rust_data::<_, LauncherTab>(page, LAUNCHER_KEY)
}

fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    theme_add_css_str(
        ".launcher { background-color: @bg_view; }\
.launcher listview { background: none; }\
.launcher row { padding: 6px 10px; border-radius: 6px; }\
.launcher .launcher-title { color: @fg_strong; }\
.launcher .launcher-desc { color: @fg_subtle; font-size: @size_small; }\
.launcher .launcher-empty { color: @fg_subtle; }",
    );
}

// --- Closing ---

fn notebook_of(page: &gtk::Widget) -> Option<gtk::Notebook> {
    page.ancestor(gtk::Notebook::static_type()).and_downcast::<gtk::Notebook>()
}

impl LauncherTab {
    /// Take the page out of its notebook; give_back: the focus goes where it
    /// was before the tab (Ctrl+W), else it is left to the tab opened instead
    fn close_page(&self, give_back: bool) {
        let app = self.app;
        let Some(page) = self.page.upgrade() else { return };
        if notebook_of(&page).is_none() {
            return;
        }
        let root = page.root();
        let focus = root.as_ref().and_then(|r| r.focus());
        let back = if give_back { focus_route::return_target(app, &page) } else { None };
        if let (Some(root), Some(_)) = (&root, focus.filter(|f| f.is_ancestor(&page))) {
            root.set_focus(None::<&gtk::Widget>);
        }
        take_out_page(app, &page); // an editor notebook left empty goes
        if give_back {
            focus_route::return_focus(app, back, &page);
        }
    }
}

// --- Opening an application ---

impl LauncherTab {
    fn open_app(&self, a: Option<&LauncherApp>) {
        let Some(a) = a.filter(|a| a.is_available()) else { return };
        let app = self.app;
        let Some(page) = self.page.upgrade() else { return };
        let Some(nb) = notebook_of(&page) else { return };
        let at = nb.page_num(&page);
        match a.kind {
            LaunchKind::Web => browser_new_tab_in(app, Some(&nb)),
            LaunchKind::Jupyter => ipynb_tab_new_untitled(app, &nb),
            LaunchKind::Canvas => {
                if let Some(canvas) = notes_new_canvas(app) {
                    move_page(app, &canvas, &nb, -1);
                }
            }
            LaunchKind::Org => {
                open_untitled(app, Some(&nb), EditorMode::Orgmode, None);
            }
            LaunchKind::Markdown => {
                open_untitled(app, Some(&nb), app.editors.default_mode.get(), Some(b".md"));
            }
            LaunchKind::Vim => {
                open_untitled(app, Some(&nb), EditorMode::Vim, None);
            }
            LaunchKind::Emacs => {
                open_untitled(app, Some(&nb), EditorMode::Emacs, None);
            }
            LaunchKind::Notepad => {
                open_untitled(app, Some(&nb), EditorMode::Notepad, None);
            }
        }
        // The new tab takes the place of this one
        let opened = nb.current_page().and_then(|cur| nb.nth_page(Some(cur))).filter(|o| *o != page); // else nothing opened
        if let (Some(opened), Some(at)) = (&opened, at) {
            nb.reorder_child(opened, Some(at));
        }
        self.close_page(false);
        if let Some(opened) = opened {
            if opened.root().is_some_and(|r| r.focus().is_none()) {
                opened.child_focus(gtk::DirectionType::TabForward);
            }
        }
    }

    fn open_selected(&self) {
        self.open_app(app_of_item(self.sel.selected_item()));
    }
}

// --- The list ---

fn contains_folded(text: &str, query: &str) -> bool {
    String::from_utf8_lossy(&crate::glib::casefold(text.as_bytes())).contains(query)
}

fn filter_matches(query: &RefCell<Option<String>>, item: &glib::Object) -> bool {
    let Some(a) = app_of_item(Some(item.clone())) else { return false };
    let query = query.borrow();
    let Some(q) = query.as_deref() else { return true };
    contains_folded(&gettext_of(a.label), q) || contains_folded(&gettext_of(a.desc), q) || contains_folded(a.id, q)
}

impl LauncherTab {
    fn on_search_changed(&self, entry: &gtk::SearchEntry) {
        // g_strstrip(): ASCII spaces at both ends
        let text = entry.text();
        let stripped = text.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c'));
        let query = (!stripped.is_empty())
            .then(|| String::from_utf8_lossy(&crate::glib::casefold(stripped.as_bytes())).into_owned());
        self.query.replace(query);
        self.filter.changed(gtk::FilterChange::Different);
        let n = self.sel.n_items();
        self.empty.set_visible(n == 0);
        if n > 0 {
            self.sel.set_selected(0);
            self.list.scroll_to(0, gtk::ListScrollFlags::NONE, None);
        }
    }

    /// Up / Down / Page Up / Page Down from the search field move in the list,
    /// Escape closes the tab
    fn on_entry_key(&self, keyval: gdk::Key, state: gdk::ModifierType) -> bool {
        if state
            .intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK)
        {
            return false;
        }
        if keyval == gdk::Key::Escape {
            self.close_page(true);
            return true;
        }
        let step: i32 = match keyval {
            gdk::Key::Down | gdk::Key::KP_Down => 1,
            gdk::Key::Up | gdk::Key::KP_Up => -1,
            gdk::Key::Page_Down | gdk::Key::KP_Page_Down => 5,
            gdk::Key::Page_Up | gdk::Key::KP_Page_Up => -5,
            _ => return false,
        };
        let n = self.sel.n_items() as i32;
        if n == 0 {
            return true;
        }
        let sel = self.sel.selected();
        let pos = if sel == gtk::INVALID_LIST_POSITION { 0 } else { sel as i32 + step };
        let pos = pos.clamp(0, n - 1) as u32;
        self.sel.set_selected(pos);
        self.list.scroll_to(pos, gtk::ListScrollFlags::NONE, None);
        true
    }
}

fn on_row_setup(item: &gtk::ListItem) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let glyph = glyph_image(Some(b"text-x-generic"));
    let file_icon = file_type_image();
    glyph.set_valign(gtk::Align::Center);
    file_icon.set_valign(gtk::Align::Center);
    let texts = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let title = gtk::Label::new(None);
    title.set_xalign(0.0);
    title.add_css_class("launcher-title");
    let desc = gtk::Label::new(None);
    desc.set_xalign(0.0);
    desc.set_ellipsize(gtk::pango::EllipsizeMode::End);
    desc.add_css_class("launcher-desc");
    texts.append(&title);
    texts.append(&desc);
    row.append(&glyph);
    row.append(&file_icon);
    row.append(&texts);
    item.set_child(Some(&row));
}

fn on_row_bind(item: &gtk::ListItem) {
    let Some(a) = app_of_item(item.item()) else { return };
    let Some(row) = item.child() else { return };
    // The row of on_row_setup(): glyph, file icon, title and description
    let Some(glyph) = row.first_child().and_downcast::<gtk::Image>() else { return };
    let Some(file_icon) = glyph.next_sibling().and_downcast::<gtk::Image>() else { return };
    let Some(texts) = file_icon.next_sibling() else { return };
    let (Some(title), Some(desc)) =
        (texts.first_child().and_downcast::<gtk::Label>(), texts.last_child().and_downcast::<gtk::Label>())
    else {
        return;
    };
    if let Some(f) = a.file_icon {
        file_type_image_update(&file_icon, f, false);
    } else {
        glyph_image_update(&glyph, a.glyph.map(str::as_bytes));
    }
    file_icon.set_visible(a.file_icon.is_some());
    glyph.set_visible(a.file_icon.is_none());
    let available = a.is_available();
    title.set_text(&gettext_of(a.label));
    let text = match a.missing {
        Some(m) if !available => gettext_of(m),
        _ => gettext_of(a.desc),
    };
    desc.set_text(&text);
    row.set_sensitive(available);
}

// --- The tab ---

/// Open an Applications tab at the end of nb
pub fn launcher_tab_open_in(app: App, nb: &gtk::Notebook) {
    ensure_css();

    let page = gtk::Box::new(gtk::Orientation::Vertical, 8);
    page.add_css_class("launcher");
    page.set_hexpand(true);
    page.set_vexpand(true);

    let entry = gtk::SearchEntry::new();
    entry.set_search_delay(0);
    entry.set_placeholder_text(Some(&tr("Search the applications")));
    entry.set_margin_top(12);
    entry.set_margin_start(12);
    entry.set_margin_end(12);
    page.append(&entry);

    let ids = gtk::StringList::new(&[]);
    for a in APPS.iter() {
        ids.append(a.id);
    }
    let query: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let q = query.clone();
    let filter = gtk::CustomFilter::new(move |item| filter_matches(&q, item));
    let filtered = gtk::FilterListModel::new(Some(ids), Some(filter.clone()));
    let sel = gtk::SingleSelection::new(Some(filtered));
    sel.set_autoselect(true);
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, obj| {
        if let Some(item) = obj.downcast_ref::<gtk::ListItem>() {
            on_row_setup(item);
        }
    });
    factory.connect_bind(|_, obj| {
        if let Some(item) = obj.downcast_ref::<gtk::ListItem>() {
            on_row_bind(item);
        }
    });
    let list = gtk::ListView::new(Some(sel.clone()), Some(factory));
    list.set_single_click_activate(true);
    list.set_focusable(false);

    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_child(Some(&list));
    scroll.set_vexpand(true);
    scroll.set_margin_start(6);
    scroll.set_margin_end(6);
    page.append(&scroll);

    let empty = gtk::Label::new(Some(&tr("No application matches")));
    empty.add_css_class("launcher-empty");
    empty.set_visible(false);
    empty.set_margin_bottom(12);
    page.append(&empty);

    // Tab header: icon and name; closed with Ctrl+W or a middle click
    let label = glyph_label(Some(b"view-grid"), Some(tr("Applications").as_str())).upcast::<gtk::Widget>();

    let lt = Rc::new(LauncherTab {
        app,
        page: page.upcast_ref::<gtk::Widget>().downgrade(),
        label: label.clone(),
        hidden_at: Cell::new(0),
        list: list.clone(),
        empty,
        filter,
        sel,
        query,
    });
    set_rust_data(&page, LAUNCHER_KEY, lt.clone());
    let weak = Rc::downgrade(&lt);
    entry.connect_search_changed(glib::clone!(
        #[strong]
        weak,
        move |entry| {
            if let Some(lt) = weak.upgrade() {
                lt.on_search_changed(entry);
            }
        }
    ));
    entry.connect_activate(glib::clone!(
        #[strong]
        weak,
        move |_| {
            if let Some(lt) = weak.upgrade() {
                lt.open_selected();
            }
        }
    ));
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(
        #[strong]
        weak,
        move |_, keyval, _, state| {
            if weak.upgrade().is_some_and(|lt| lt.on_entry_key(keyval, state)) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        }
    ));
    entry.add_controller(keys);
    list.connect_activate(glib::clone!(
        #[strong]
        weak,
        move |_, position| {
            let Some(lt) = weak.upgrade() else { return };
            // The string list keeps the item
            let a = app_of_item(lt.sel.item(position));
            lt.open_app(a);
        }
    ));
    let mclick = gtk::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    mclick.connect_released(move |gesture, _, _, _| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        if let Some(lt) = weak.upgrade() {
            lt.close_page(true);
        }
    });
    label.add_controller(mclick);

    let idx = nb.append_page(&page, Some(&label));
    nb.set_tab_reorderable(&page, true);
    nb.set_tab_detachable(&page, true);
    nb.set_current_page(Some(idx));
    focus_route::mark_focus(&entry);
    entry.grab_focus();
}

impl Frame {
    pub fn launcher_tab_close_shown(&self) -> bool {
        let mut w = self.window.get().and_then(|w| gtk::prelude::GtkWindowExt::focus(&w));
        let mut lt = None;
        while let (Some(cur), None) = (w.clone(), &lt) {
            lt = tab_of(&cur);
            w = cur.parent();
        }
        if lt.is_none() {
            if let Some(nb) = self.notebook.get() {
                if let Some(page) = nb.current_page().and_then(|cur| nb.nth_page(Some(cur))) {
                    lt = tab_of(&page).filter(|_| page.is_mapped());
                }
            }
        }
        let Some(lt) = lt else { return false };
        lt.close_page(true);
        true
    }
}

/// The Applications tabs of the preview notebook, in their order
fn preview_pages(notebook: &Slot<gtk4::Notebook>) -> Vec<gtk::Widget> {
    let Some(nb) = notebook.get() else { return Vec::new() };
    (0..nb.n_pages()).filter_map(|i| nb.nth_page(Some(i))).filter(|p| tab_of(p).is_some()).collect()
}

/// Take the page out of the preview notebook (held by the value)
fn detach_page(page: gtk::Widget) -> gtk::Widget {
    let Some(lt) = tab_of(&page) else { return page };
    if let Some(nb) = notebook_of(&page) {
        if let Some(root) = page.root() {
            if root.focus().is_some_and(|f| f.is_ancestor(&page)) {
                root.set_focus(None::<&gtk::Widget>);
            }
        }
        let at = nb.page_num(&page);
        lt.hidden_at.set(at.map_or(-1, |n| n as i32));
        nb.remove_page(at);
    }
    page
}

pub fn launcher_tab_workspace_hidden(notebook: &Slot<gtk4::Notebook>, ws: &VirtualLayout) {
    let pages = preview_pages(notebook);
    for page in pages {
        // The list holds the page (a reference of its own)
        ws.launcher_pages.push_held(&detach_page(page));
    }
}

pub fn launcher_tab_workspace_shown(notebook: &Slot<gtk4::Notebook>, ws: &VirtualLayout) {
    let pages = ws.launcher_pages.take();
    if let Some(nb) = notebook.get() {
        for page in pages {
            let Some(lt) = tab_of(&page) else { continue };
            let at = lt.hidden_at.get().min(nb.n_pages() as i32);
            nb.insert_page(&page, Some(&lt.label), u32::try_from(at).ok());
            nb.set_tab_reorderable(&page, true);
            nb.set_tab_detachable(&page, true);
        }
    }
}

pub fn launcher_tab_workspace_removed(app: App, ws: &VirtualLayout) {
    if app.workspaces.current.get() >= 0
        && app.workspaces.current.get() < app.workspaces.count.get()
        && std::ptr::eq(ws, &app.workspaces.layouts[app.workspaces.current.get() as usize])
    {
        for page in preview_pages(&app.frame.notebook) {
            drop(detach_page(page));
        }
    }
    ws.launcher_pages.clear();
}
