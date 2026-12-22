//! The Applications tab: the applications a new tab can hold
//! (chrome/launcher_tab.rs).

use crate::core::app_types::{AppData, VirtualLayout};
use crate::editor::editor::{editor_open_untitled, editor_open_untitled_as};
use crate::editor::editor_notebooks::{editor_move_page_to, editor_remove_page};
use crate::gettext::{tr, tr_found, N_};
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::jupyter::ipynb_tab::ipynb_tab_new_untitled;
use crate::notes::notes_actions::notes_new_canvas;
use crate::preview::browser::{browser_available, browser_new_tab_in};
use crate::theme::icons::{file_type_image, file_type_image_update, glyph_image, glyph_image_update, glyph_label};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route;
use gtk4 as gtk;
use gtk4::ffi::GtkWidget;
use gtk4::gdk;
use gtk4::glib::{self, translate::from_glib_borrow, translate::IntoGlibPtr};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, CStr};
use std::ptr::null_mut;
use std::rc::Rc;

type Gboolean = glib::ffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const LAUNCHER_KEY: &str = "lookin-launcher-tab";

// EditorMode
use crate::core::app_types::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};

/// _() of a string marked with N_()
fn gettext_of(s: &CStr) -> String {
    tr_found(s.to_bytes()).as_deref().unwrap_or(s).to_string_lossy().into_owned()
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
    id: &'static CStr,
    kind: LaunchKind,
    label: &'static CStr,             // N_()
    desc: &'static CStr,              // N_()
    glyph: Option<&'static CStr>,     // glyph_image_set(), or None
    file_icon: Option<&'static CStr>, // file name of a file-type icon, or None
    missing: Option<&'static CStr>,   // N_(): why it is not available
}

static APPS: [LauncherApp; 8] = [
    LauncherApp { id: c"web", kind: LaunchKind::Web, label: N_(c"Web Browser"), desc: N_(c"Web pages in a tab"),
                  glyph: Some(c"globe"), file_icon: None,
                  missing: Some(N_(c"Needs WebKitGTK 6.0 (WebView2 on Windows)")) },
    LauncherApp { id: c"jupyter", kind: LaunchKind::Jupyter, label: N_(c"Jupyter Notebook"),
                  desc: N_(c"A new notebook in memory, run cell by cell"), glyph: None,
                  file_icon: Some(c"notebook.ipynb"), missing: None },
    LauncherApp { id: c"canvas", kind: LaunchKind::Canvas, label: N_(c"Canvas"),
                  desc: N_(c"A new Canvas note: text boxes and pictures on a page"), glyph: Some(c"canvas"),
                  file_icon: None, missing: None },
    LauncherApp { id: c"org", kind: LaunchKind::Org, label: N_(c"Org-mode"), desc: N_(c"An empty Org-mode document"),
                  glyph: None, file_icon: Some(c"notes.org"), missing: None },
    LauncherApp { id: c"markdown", kind: LaunchKind::Markdown, label: N_(c"Markdown"),
                  desc: N_(c"An empty Markdown document"), glyph: None, file_icon: Some(c"README.md"), missing: None },
    LauncherApp { id: c"vim", kind: LaunchKind::Vim, label: N_(c"Vim"), desc: N_(c"An empty editor tab with the Vim keys"),
                  glyph: Some(c"document-edit"), file_icon: None, missing: None },
    LauncherApp { id: c"emacs", kind: LaunchKind::Emacs, label: N_(c"Emacs"),
                  desc: N_(c"An empty editor tab with the Emacs keys"), glyph: Some(c"document-edit"), file_icon: None,
                  missing: None },
    LauncherApp { id: c"notepad", kind: LaunchKind::Notepad, label: N_(c"Notepad"),
                  desc: N_(c"An empty editor tab with the usual keys"), glyph: Some(c"text-x-generic"),
                  file_icon: None, missing: None },
];

/// The state of a tab (held by its page)
struct LauncherTab {
    app: *mut AppData,
    page: glib::WeakRef<gtk::Widget>,
    label: gtk::Widget,  // the tab header, kept while its workspace is hidden
    hidden_at: Cell<c_int>, // its position in the preview notebook when hidden
    list: gtk::ListView,
    empty: gtk::Label,
    filter: gtk::CustomFilter,
    sel: gtk::SingleSelection,
    query: Rc<RefCell<Option<String>>>, // casefolded search text, None when empty
}

fn app_of_id(id: &str) -> Option<&'static LauncherApp> {
    APPS.iter().find(|a| a.id.to_bytes() == id.as_bytes())
}

fn app_available(a: &LauncherApp) -> bool {
    match a.kind {
        LaunchKind::Web => browser_available() != 0,
        _ => true,
    }
}

fn app_of_item(item: Option<glib::Object>) -> Option<&'static LauncherApp> {
    item.and_downcast::<gtk::StringObject>().and_then(|s| app_of_id(&s.string()))
}

fn tab_of(page: &gtk::Widget) -> Option<Rc<LauncherTab>> {
    rust_data::<_, LauncherTab>(page, LAUNCHER_KEY)
}

/// A widget of AppData, or None
fn widget_of(w: *mut GtkWidget) -> Option<gtk::Widget> {
    // SAFETY: NULL or a live widget of the application (maybe floating:
    // borrowed, then referenced)
    (!w.is_null()).then(|| (*unsafe { from_glib_borrow::<_, gtk::Widget>(w) }).clone())
}

/// The application's state, read (None for NULL)
fn app_ref<'a>(app: *mut AppData) -> Option<&'a AppData> {
    // SAFETY: NULL or the application, alive as long as its widgets
    unsafe { app.as_ref() }
}

fn preview_notebook(app: *mut AppData) -> Option<gtk::Notebook> {
    widget_of(app_ref(app)?.notebook.ptr()).and_downcast::<gtk::Notebook>()
}

fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    theme_add_css_str(c".launcher { background-color: @bg_view; }\
.launcher listview { background: none; }\
.launcher row { padding: 6px 10px; border-radius: 6px; }\
.launcher .launcher-title { color: @fg_strong; }\
.launcher .launcher-desc { color: @fg_subtle; font-size: @size_small; }\
.launcher .launcher-empty { color: @fg_subtle; }");
}

// --- Closing ---

fn notebook_of(page: &gtk::Widget) -> Option<gtk::Notebook> {
    page.ancestor(gtk::Notebook::static_type()).and_downcast::<gtk::Notebook>()
}

/// Take the page out of its notebook; give_back: the focus goes where it
/// was before the tab (Ctrl+W), else it is left to the tab opened instead
fn close_page(lt: &LauncherTab, give_back: bool) {
    let app = lt.app;
    let Some(page) = lt.page.upgrade() else { return };
    if notebook_of(&page).is_none() {
        return;
    }
    let root = page.root();
    let focus = root.as_ref().and_then(|r| r.focus());
    let back = if give_back { focus_route::return_target(app, &page) } else { None };
    if let (Some(root), Some(_)) = (&root, focus.filter(|f| f.is_ancestor(&page))) {
        root.set_focus(None::<&gtk::Widget>);
    }
    // SAFETY: the application, a page of one of its notebooks
    unsafe { editor_remove_page(app, page.as_ptr()) }; // an editor notebook left empty goes
    if give_back {
        focus_route::return_focus(app, back, &page);
    }
}

// --- Opening an application ---

fn open_app(lt: &LauncherTab, a: Option<&LauncherApp>) {
    let Some(a) = a.filter(|a| app_available(a)) else { return };
    let app = lt.app;
    let Some(page) = lt.page.upgrade() else { return };
    let Some(nb) = notebook_of(&page) else { return };
    let at = nb.page_num(&page);
    let nb_ptr: *mut gtk::ffi::GtkNotebook = nb.as_ptr();
    // SAFETY: the application and a live notebook of it (held here)
    unsafe {
        match a.kind {
            LaunchKind::Web => browser_new_tab_in(app, nb_ptr),
            LaunchKind::Jupyter => ipynb_tab_new_untitled(app, nb_ptr),
            LaunchKind::Canvas => {
                let canvas = notes_new_canvas(app);
                if !canvas.is_null() {
                    editor_move_page_to(app, canvas, nb_ptr, -1);
                }
            }
            LaunchKind::Org => {
                editor_open_untitled(app, nb_ptr, EDITOR_MODE_ORGMODE);
            }
            LaunchKind::Markdown => {
                editor_open_untitled_as(app, nb_ptr, (*app).default_editor_mode.get(), c".md".as_ptr());
            }
            LaunchKind::Vim => {
                editor_open_untitled(app, nb_ptr, EDITOR_MODE_VIM);
            }
            LaunchKind::Emacs => {
                editor_open_untitled(app, nb_ptr, EDITOR_MODE_EMACS);
            }
            LaunchKind::Notepad => {
                editor_open_untitled(app, nb_ptr, EDITOR_MODE_NOTEPAD);
            }
        }
    }
    // The new tab takes the place of this one
    let opened = nb.current_page().and_then(|cur| nb.nth_page(Some(cur))).filter(|o| *o != page); // else nothing opened
    if let (Some(opened), Some(at)) = (&opened, at) {
        nb.reorder_child(opened, Some(at));
    }
    close_page(lt, false);
    if let Some(opened) = opened {
        if opened.root().is_some_and(|r| r.focus().is_none()) {
            opened.child_focus(gtk::DirectionType::TabForward);
        }
    }
}

fn open_selected(lt: &LauncherTab) {
    open_app(lt, app_of_item(lt.sel.selected_item()));
}

// --- The list ---

fn contains_folded(text: &str, query: &str) -> bool {
    String::from_utf8_lossy(&crate::glib::casefold(text.as_bytes())).contains(query)
}

fn filter_matches(query: &RefCell<Option<String>>, item: &glib::Object) -> bool {
    let Some(a) = app_of_item(Some(item.clone())) else { return false };
    let query = query.borrow();
    let Some(q) = query.as_deref() else { return true };
    contains_folded(&gettext_of(a.label), q) || contains_folded(&gettext_of(a.desc), q)
        || contains_folded(&a.id.to_string_lossy(), q)
}

fn on_search_changed(lt: &LauncherTab, entry: &gtk::SearchEntry) {
    // g_strstrip(): ASCII spaces at both ends
    let text = entry.text();
    let stripped = text.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c'));
    let query = (!stripped.is_empty())
        .then(|| String::from_utf8_lossy(&crate::glib::casefold(stripped.as_bytes())).into_owned());
    lt.query.replace(query);
    lt.filter.changed(gtk::FilterChange::Different);
    let n = lt.sel.n_items();
    lt.empty.set_visible(n == 0);
    if n > 0 {
        lt.sel.set_selected(0);
        lt.list.scroll_to(0, gtk::ListScrollFlags::NONE, None);
    }
}

/// Up / Down / Page Up / Page Down from the search field move in the list,
/// Escape closes the tab
fn on_entry_key(lt: &LauncherTab, keyval: gdk::Key, state: gdk::ModifierType) -> bool {
    if state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK) {
        return false;
    }
    if keyval == gdk::Key::Escape {
        close_page(lt, true);
        return true;
    }
    let step: c_int = match keyval {
        gdk::Key::Down | gdk::Key::KP_Down => 1,
        gdk::Key::Up | gdk::Key::KP_Up => -1,
        gdk::Key::Page_Down | gdk::Key::KP_Page_Down => 5,
        gdk::Key::Page_Up | gdk::Key::KP_Page_Up => -5,
        _ => return false,
    };
    let n = lt.sel.n_items() as c_int;
    if n == 0 {
        return true;
    }
    let sel = lt.sel.selected();
    let pos = if sel == gtk::INVALID_LIST_POSITION { 0 } else { sel as c_int + step };
    let pos = pos.clamp(0, n - 1) as u32;
    lt.sel.set_selected(pos);
    lt.list.scroll_to(pos, gtk::ListScrollFlags::NONE, None);
    true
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
    let (Some(title), Some(desc)) = (texts.first_child().and_downcast::<gtk::Label>(),
                                     texts.last_child().and_downcast::<gtk::Label>()) else { return };
    if let Some(f) = a.file_icon {
        file_type_image_update(&file_icon, f, false);
    } else {
        glyph_image_update(&glyph, a.glyph.map(CStr::to_bytes));
    }
    file_icon.set_visible(a.file_icon.is_some());
    glyph.set_visible(a.file_icon.is_none());
    let available = app_available(a);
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
pub fn launcher_tab_open_in(app: *mut AppData, nb: &gtk::Notebook) {
    if app.is_null() {
        return;
    }
    ensure_css();

    let page = gtk::Box::new(gtk::Orientation::Vertical, 8);
    page.add_css_class("launcher");
    page.set_hexpand(true);
    page.set_vexpand(true);

    let entry = gtk::SearchEntry::new();
    entry.set_search_delay(0);
    entry.set_placeholder_text(Some(&tr("Search the applications").to_string_lossy()));
    entry.set_margin_top(12);
    entry.set_margin_start(12);
    entry.set_margin_end(12);
    page.append(&entry);

    let ids = gtk::StringList::new(&[]);
    for a in APPS.iter() {
        ids.append(&a.id.to_string_lossy());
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

    let empty = gtk::Label::new(Some(&tr("No application matches").to_string_lossy()));
    empty.add_css_class("launcher-empty");
    empty.set_visible(false);
    empty.set_margin_bottom(12);
    page.append(&empty);

    // Tab header: icon and name; closed with Ctrl+W or a middle click
    let label = glyph_label(Some(b"view-grid"), Some(tr("Applications").as_c_str())).upcast::<gtk::Widget>();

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
    entry.connect_search_changed(glib::clone!(#[strong] weak, move |entry| {
        if let Some(lt) = weak.upgrade() {
            on_search_changed(&lt, entry);
        }
    }));
    entry.connect_activate(glib::clone!(#[strong] weak, move |_| {
        if let Some(lt) = weak.upgrade() {
            open_selected(&lt);
        }
    }));
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(#[strong] weak, move |_, keyval, _, state| {
        if weak.upgrade().is_some_and(|lt| on_entry_key(&lt, keyval, state)) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    }));
    entry.add_controller(keys);
    list.connect_activate(glib::clone!(#[strong] weak, move |_, position| {
        let Some(lt) = weak.upgrade() else { return };
        // The string list keeps the item
        let a = app_of_item(lt.sel.item(position));
        open_app(&lt, a);
    }));
    let mclick = gtk::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    mclick.connect_released(move |gesture, _, _, _| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        if let Some(lt) = weak.upgrade() {
            close_page(&lt, true);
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

/// # Safety
/// `app` NULL or the application, `nb` NULL or a notebook.
pub unsafe extern "C" fn launcher_tab_open(app: *mut AppData, nb: *mut gtk::ffi::GtkNotebook) {
    if app.is_null() || nb.is_null() {
        return;
    }
    crate::gtk_glue::adopt();
    launcher_tab_open_in(app, &from_glib_borrow(nb));
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn launcher_tab_close_shown(app: *mut AppData) -> Gboolean {
    let Some(a) = app_ref(app) else { return FALSE };
    let window = widget_of(a.window.ptr().cast()).and_downcast::<gtk::Window>();
    let mut w = window.and_then(|w| gtk::prelude::GtkWindowExt::focus(&w));
    let mut lt = None;
    while let (Some(cur), None) = (w.clone(), &lt) {
        lt = tab_of(&cur);
        w = cur.parent();
    }
    if lt.is_none() {
        if let Some(nb) = preview_notebook(app) {
            if let Some(page) = nb.current_page().and_then(|cur| nb.nth_page(Some(cur))) {
                lt = tab_of(&page).filter(|_| page.is_mapped());
            }
        }
    }
    let Some(lt) = lt else { return FALSE };
    close_page(&lt, true);
    TRUE
}

/// The Applications tabs of the preview notebook, in their order
fn preview_pages(app: *mut AppData) -> Vec<gtk::Widget> {
    let Some(nb) = preview_notebook(app) else { return Vec::new() };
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
        lt.hidden_at.set(at.map_or(-1, |n| n as c_int));
        nb.remove_page(at);
    }
    page
}

unsafe extern "C" fn unref(p: glib::ffi::gpointer) {
    glib::gobject_ffi::g_object_unref(p.cast());
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
pub unsafe extern "C" fn launcher_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let pages = preview_pages(app);
    if !pages.is_empty() && (*ws).launcher_pages.is_null() {
        (*ws).launcher_pages = glib::ffi::g_ptr_array_new_with_free_func(Some(unref));
    }
    for page in pages {
        // The array holds the page (an owned reference)
        let page: *mut GtkWidget = detach_page(page).into_glib_ptr();
        glib::ffi::g_ptr_array_add((*ws).launcher_pages, page.cast());
    }
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
pub unsafe extern "C" fn launcher_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).launcher_pages.is_null() {
        return;
    }
    let pages = std::mem::replace(&mut (*ws).launcher_pages, null_mut());
    if let Some(nb) = preview_notebook(app) {
        for &p in crate::glib::ptr_array_items::<GtkWidget>(pages.cast()) {
            let Some(page) = widget_of(p) else { continue };
            let Some(lt) = tab_of(&page) else { continue };
            let at = lt.hidden_at.get().min(nb.n_pages() as c_int);
            nb.insert_page(&page, Some(&lt.label), u32::try_from(at).ok());
            nb.set_tab_reorderable(&page, true);
            nb.set_tab_detachable(&page, true);
        }
    }
    glib::ffi::g_ptr_array_unref(pages);
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
pub unsafe extern "C" fn launcher_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    if (*app).current_ws.get() >= 0
        && (*app).current_ws.get() < (*app).num_workspaces.get()
        && ws == std::ptr::addr_of_mut!((&mut (*app).workspaces)[(*app).current_ws.get() as usize])
    {
        for page in preview_pages(app) {
            drop(detach_page(page));
        }
    }
    if !(*ws).launcher_pages.is_null() {
        let p = std::mem::replace(&mut (*ws).launcher_pages, null_mut());
        glib::ffi::g_ptr_array_unref(p);
    }
}
