//! Problems panel (LSP diagnostics across open/analyzed files) and next /
//! previous diagnostic stepping in an editor tab
//! (code/code_problems.rs, docs/code-nav.md).
//!
//! The list items are BoxedAnyObjects of Prob; the page's state is an Rc
//! in the data of the page widget.

use crate::code::code_nav::CodeNavMessageFunc;
use crate::git::git_tab::git_tab_page;
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::editor::editor::editor_open_at;
use crate::editor::editor_notebooks::{editor_page_set_layout_key, editor_page_set_movable, editor_remove_page};
use crate::code::code_diag::{code_diag_all, code_diag_step, CodeDiagEntry};
use crate::code::code_index::code_index_project_root;

use crate::core::app_types::{AppData, EditorTab, VirtualLayout};
use crate::gettext::{ntr, tr, tr_static};
use crate::glib as g;
use crate::glib::Arg;
use crate::theme::icons::{file_type_image_new, file_type_image_set, icon_button_new, icon_label_new};
use crate::theme::palette::{palette_color, PAL_ERROR, PAL_FG_MUTED, PAL_FG_SUBTLE, PAL_LINK, PAL_WARNING};
use crate::theme::theme::theme_add_css;
use crate::widgets::focus_route::{focus_route_attach_list, focus_route_return, focus_route_return_target};
use gtk4::ffi as gtk;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use std::cell::{Cell, Ref, RefCell};
use std::collections::HashSet;
use std::ffi::{c_int, c_uint, c_void, CString};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};

type Widget = gtk::GtkWidget;
type Gboolean = glib::ffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const PAGE_KEY: &str = "code-problems-page";
/// LSP_SEVERITY_ERROR, LSP_SEVERITY_WARNING, LSP_SEVERITY_INFO
const SEVERITY_ERROR: c_int = 1;
const SEVERITY_WARNING: c_int = 2;
const SEVERITY_INFO: c_int = 3;

/// One row: a file (header) or one of its diagnostics
#[derive(Default)]
struct Prob {
    header: bool,
    path: CString,
    shown: CString,         // relative path for header
    message: String,        // single-line diagnostic text
    source: Option<String>, // e.g. "clang"
    severity: c_int,
    line: c_int,            // 0-based
    column: c_int,          // byte index
    count: c_uint,          // header item count
}

/// The row of an item of the store
fn prob_of(obj: &glib::Object) -> Ref<'_, Prob> {
    obj.downcast_ref::<glib::BoxedAnyObject>().expect("a problem").borrow::<Prob>()
}

struct ProblemsPage {
    app: *mut AppData,
    page: *mut Widget,
    label: gtk4::Widget, // tab label, owned ref
    summary: gtk4::Label,
    btn_err: gtk4::ToggleButton,
    btn_warn: gtk4::ToggleButton,
    btn_info: gtk4::ToggleButton,
    list: gtk4::ListView,
    store: gio::ListStore,
    selection: gtk4::SingleSelection,
    show_errors: Cell<bool>,
    show_warnings: Cell<bool>,
    show_info: Cell<bool>,
    needle: RefCell<Vec<u8>>,
    base_dir: RefCell<Option<Vec<u8>>>, // workspace folder the list was built for
}

impl Drop for ProblemsPage {
    fn drop(&mut self) {
        // SAFETY: the application outlives its pages
        unsafe {
            if !self.app.is_null() && (*self.app).problems_page == self.page {
                (*self.app).problems_page = null_mut();
            }
        }
    }
}

/// The widget of a page
///
/// # Safety
/// `page` is a widget.
unsafe fn widget(page: *mut Widget) -> gtk4::Widget {
    from_glib_none(page)
}

/// The state of a Problems page
///
/// # Safety
/// `page` is NULL or a widget.
unsafe fn page_state(page: *mut Widget) -> Option<Rc<ProblemsPage>> {
    if page.is_null() {
        return None;
    }
    widget(page).data::<Rc<ProblemsPage>>(PAGE_KEY).map(|p| p.as_ref().clone())
}

/// The notebook holding page (the preview notebook, an editor notebook or a
/// terminal pane), or None when it is out of every notebook
fn page_notebook(page: &gtk4::Widget) -> Option<gtk4::Notebook> {
    let nb = page.parent()?.ancestor(gtk4::Notebook::static_type())?.downcast::<gtk4::Notebook>().ok()?;
    nb.page_num(page).is_some().then_some(nb)
}

/// Whether nb is app's preview notebook
///
/// # Safety
/// `app` is the application's data.
unsafe fn is_preview(app: *mut AppData, nb: &gtk4::Notebook) -> bool {
    let p: *mut gtk::GtkNotebook = nb.to_glib_none().0;
    p.cast() == (*app).notebook
}

/// Take page out of the notebook holding it (an editor notebook left empty
/// goes)
///
/// # Safety
/// `app` is the application's data; `page` a widget.
unsafe fn remove_page(app: *mut AppData, page: *mut Widget) {
    let w = widget(page);
    let Some(nb) = page_notebook(&w) else { return };
    if is_preview(app, &nb) {
        nb.remove_page(nb.page_num(&w));
    } else {
        editor_remove_page(app, page);
    }
}

/// Close the page
///
/// # Safety
/// `page` is NULL or a widget.
unsafe fn close_page(page: *mut Widget) {
    let Some(pp) = page_state(page) else { return };
    let app = pp.app;
    if app.is_null() {
        return;
    }
    let focus_back = focus_route_return_target(app, page);
    let keep = widget(page);
    if (*app).problems_page == page {
        (*app).problems_page = null_mut();
    }
    remove_page(app, page);
    focus_route_return(app, focus_back, page);
    drop(pp);
    drop(keep); // frees the state
}

unsafe extern "C" fn on_menu_close(child: *mut Widget, _data: *mut c_void) {
    close_page(child);
}

/// Flatten newlines in diagnostic messages for single-line display
fn one_line_message(msg: &[u8]) -> String {
    let mut s: Vec<u8> = Vec::new();
    let mut prev_space = false;
    for &c in msg {
        if c == b'\n' || c == b'\r' || c == b'\t' {
            if !prev_space && !s.is_empty() {
                s.push(b' ');
            }
            prev_space = true;
        } else {
            s.push(c);
            prev_space = c == b' ';
        }
    }
    String::from_utf8_lossy(&s).into_owned()
}

impl ProblemsPage {
    fn severity_visible(&self, sev: c_int) -> bool {
        if sev == SEVERITY_ERROR {
            return self.show_errors.get();
        }
        if sev == SEVERITY_WARNING {
            return self.show_warnings.get();
        }
        self.show_info.get()
    }

    fn matches_filter(&self, e: &CodeDiagEntry) -> bool {
        if !self.severity_visible(e.diag.severity) {
            return false;
        }
        let needle = self.needle.borrow();
        if needle.is_empty() {
            return true;
        }
        let has = |text: &[u8]| g::utf8_strdown(text).windows(needle.len()).any(|w| w == &needle[..]);
        has(e.diag.message.to_bytes()) || has(e.path.to_bytes()) || e.diag.source.as_ref().is_some_and(|s| has(s.to_bytes()))
    }
}

/// path after dir and a '/' (dir without its trailing slashes but one
/// character)
fn after_dir<'a>(path: &'a [u8], dir: &[u8]) -> Option<&'a [u8]> {
    let mut n = dir.len();
    while n > 1 && dir[n - 1] == b'/' {
        n -= 1;
    }
    (n > 0 && path.len() > n && path[..n] == dir[..n] && path[n] == b'/').then(|| &path[n + 1..])
}

fn rel_path_for(base: Option<&[u8]>, path: &[u8]) -> CString {
    if let Some(rel) = base.and_then(|b| after_dir(path, b)) {
        return g::cstring(rel);
    }
    if let Some(root) = code_index_project_root(path) {
        if let Some(rel) = after_dir(path, &root) {
            return g::cstring(rel);
        }
    }
    g::cstring(path)
}

/// TRUE when path is dir or inside it
fn path_under(dir: &[u8], path: &[u8]) -> bool {
    let mut n = dir.len();
    while n > 0 && dir[n - 1] == b'/' {
        n -= 1;
    }
    if n == 0 {
        return true; // "/"
    }
    path.len() >= n && path[..n] == dir[..n] && matches!(path.get(n), Some(b'/') | None)
}

/// Files open in the editor tabs of the shown workspace (canonical paths,
/// as the diagnostics are keyed)
///
/// # Safety
/// `app` is the application's data.
unsafe fn workspace_open_paths(app: *mut AppData) -> HashSet<Vec<u8>> {
    let mut set = HashSet::new();
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if let Some(path) = if t.is_null() { None } else { g::cstr((*t).path) } {
            set.insert(g::canonicalize_filename(path, None));
        }
        l = (*l).next;
    }
    set
}

fn in_workspace(base: Option<&[u8]>, open: &HashSet<Vec<u8>>, path: &[u8]) -> bool {
    base.is_some_and(|b| path_under(b, path)) || open.contains(path)
}

/// `<span foreground="colour of role">text</span>`, text escaped
fn span(role: usize, text: &str, bold: bool) -> String {
    let (b, nb) = if bold { ("<b>", "</b>") } else { ("", "") };
    format!("<span foreground=\"{}\">{b}{}{nb}</span>", glib::markup_escape_text(&palette_color(role as c_int).to_string_lossy()),
            glib::markup_escape_text(text))
}

/// "%u error" and the like
fn count_text(singular: &str, plural: &str, n: u32) -> String {
    String::from_utf8_lossy(&g::printf(&ntr(singular, plural, n as u64), &[Arg::U(n)])).into_owned()
}

fn populate(pp: &ProblemsPage) {
    if pp.app.is_null() {
        return;
    }
    // SAFETY: the application outlives its pages
    let (all, base_dir, open) = unsafe {
        (code_diag_all(pp.app), g::cstr((*pp.app).base_dir).map(<[u8]>::to_vec), workspace_open_paths(pp.app))
    };
    let (mut total_err, mut total_warn, mut total_info, mut total) = (0u32, 0u32, 0u32, 0u32);
    let mut kept: Vec<&CodeDiagEntry> = Vec::new();

    let base = base_dir.as_deref().filter(|b| g::path_from_bytes(b).has_root())
        .map(|b| g::canonicalize_filename(b, None));
    pp.base_dir.replace(base_dir.clone());

    for e in &all {
        if !in_workspace(base.as_deref(), &open, e.path.to_bytes()) {
            continue;
        }
        total += 1;
        if e.diag.severity == SEVERITY_ERROR {
            total_err += 1;
        } else if e.diag.severity == SEVERITY_WARNING {
            total_warn += 1;
        } else {
            total_info += 1;
        }
        if pp.matches_filter(e) {
            kept.push(e);
        }
    }

    pp.store.remove_all();
    let mut rows: Vec<glib::BoxedAnyObject> = Vec::new();
    let mut cur_path: Option<&CString> = None;
    for (i, &e) in kept.iter().enumerate() {
        if cur_path != Some(&e.path) {
            let count = kept[i..].iter().take_while(|k| k.path == e.path).count() as c_uint;
            rows.push(glib::BoxedAnyObject::new(Prob { header: true, path: e.path.clone(),
                                                       shown: rel_path_for(base_dir.as_deref(), e.path.to_bytes()),
                                                       count, ..Default::default() }));
            cur_path = Some(&e.path);
        }
        rows.push(glib::BoxedAnyObject::new(Prob { path: e.path.clone(),
                                                   message: one_line_message(e.diag.message.to_bytes()),
                                                   source: e.diag.source.as_ref().map(|s| s.to_string_lossy().into_owned()),
                                                   severity: e.diag.severity, line: e.diag.line, column: e.diag.column,
                                                   ..Default::default() }));
    }
    for row in &rows {
        pp.store.append(row);
    }

    let m = if total == 0 {
        span(PAL_FG_SUBTLE, &tr("No problems detected in this workspace's files").to_string_lossy(), false)
    } else {
        let es = count_text("%u error", "%u errors", total_err);
        let ws = count_text("%u warning", "%u warnings", total_warn);
        let err_role = if total_err > 0 { PAL_ERROR } else { PAL_FG_SUBTLE };
        let warn_role = if total_warn > 0 { PAL_WARNING } else { PAL_FG_SUBTLE };
        let mut m = format!("{} · {}", span(err_role, &es, true), span(warn_role, &ws, true));
        if total_info > 0 {
            m = format!("{m} · {}", span(PAL_LINK, &count_text("%u info", "%u infos", total_info), false));
        }
        m
    };
    pp.summary.set_markup(&m);
}

/// The name and the palette role of a severity
fn sev_tag(sev: c_int) -> (String, usize) {
    let (name, role) = match sev {
        SEVERITY_ERROR => ("error", PAL_ERROR),
        SEVERITY_WARNING => ("warning", PAL_WARNING),
        SEVERITY_INFO => ("info", PAL_LINK),
        _ => ("hint", PAL_FG_MUTED),
    };
    (tr(name).to_string_lossy().into_owned(), role)
}

/// The rows: a file icon and its path, or a diagnostic
fn factory() -> gtk4::SignalListItemFactory {
    let factory = gtk4::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        // SAFETY: a new image
        let icon: gtk4::Widget = unsafe { from_glib_none(file_type_image_new()) };
        bx.append(&icon);
        let label = gtk4::Label::new(None);
        label.set_xalign(0.0);
        label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        label.set_hexpand(true);
        bx.append(&label);
        item.downcast_ref::<gtk4::ListItem>().expect("a list item").set_child(Some(&bx));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk4::ListItem>().expect("a list item");
        let (Some(obj), Some(bx)) = (item.item(), item.child()) else { return };
        let (Some(icon), Some(label)) = (bx.first_child(), bx.last_child().and_downcast::<gtk4::Label>()) else { return };
        let it = prob_of(&obj);
        let esc = |s: &str| glib::markup_escape_text(s);
        let m = if it.header {
            bx.set_margin_start(6);
            bx.set_margin_end(6);
            icon.set_visible(true);
            // SAFETY: the row's image; a C string
            unsafe { file_type_image_set(icon.to_glib_none().0, it.shown.as_ptr(), FALSE) };
            format!("<b>{}</b>  {}", esc(&it.shown.to_string_lossy()), span(PAL_FG_SUBTLE, &format!("({})", it.count), false))
        } else {
            bx.set_margin_start(22);
            bx.set_margin_end(6);
            icon.set_visible(false);
            let (tag, role) = sev_tag(it.severity);
            let src = it.source.as_deref().filter(|s| !s.is_empty()).map_or(String::new(), |s| format!(" [{s}]"));
            format!("{}  {}  {}", span(role, &tag, true), esc(&it.message),
                    span(PAL_FG_SUBTLE, &format!("{src} ({}:{})", it.line + 1, it.column + 1), false))
        };
        label.set_markup(&m);
    });
    factory
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    // SAFETY: a C string
    unsafe {
        theme_add_css(c".code-problems { background-color: @bg_view; }
.code-problems listview { background-color: @bg_view; }
.code-problems-bar {
  background-color: @bg_bar;
  border-bottom: 1px solid @border;
  padding: 4px 8px;
}
.code-problems-bar label {
  font-size: @size_bar;
}
".as_ptr());
    }
}

/// Put the page in app->notebook, after the Git, References and Search
/// tabs; it moves from there like an editor tab (drag, tab menu)
///
/// # Safety
/// `app` is the application's data, with a preview notebook.
unsafe fn insert_page(app: *mut AppData, pp: &ProblemsPage) {
    let nb: gtk4::Notebook = from_glib_none((*app).notebook.cast::<gtk::GtkNotebook>());
    let num = |p: *mut Widget| if p.is_null() { None } else { nb.page_num(&widget(p)) };
    let git_page = git_tab_page(app);
    let mut after = if git_page.is_null() { 0 } else { num(git_page).map_or(-1, |n| n as c_int) };
    for p in [(*app).refs_page, (*app).search_page] {
        if !p.is_null() {
            after = after.max(num(p).map_or(-1, |n| n as c_int));
        }
    }
    let page = widget(pp.page);
    nb.insert_page(&page, Some(&pp.label), Some((after + 1) as u32));
    nb.set_tab_reorderable(&page, true);
    nb.set_tab_detachable(&page, true);
    (*app).problems_page = pp.page;
}

fn filter_button(weak: &Weak<ProblemsPage>, bar: &gtk4::Box, label: &str) -> gtk4::ToggleButton {
    let b = gtk4::ToggleButton::with_label(label);
    b.set_active(true);
    b.add_css_class("flat");
    b.connect_toggled(glib::clone!(#[strong] weak, move |_| {
        if let Some(p) = weak.upgrade() {
            p.show_errors.set(p.btn_err.is_active());
            p.show_warnings.set(p.btn_warn.is_active());
            p.show_info.set(p.btn_info.is_active());
            populate(&p);
        }
    }));
    bar.append(&b);
    b
}

/// The Problems page, made on first use
///
/// # Safety
/// `app` is the application's data.
unsafe fn ensure_page(app: *mut AppData) -> Option<Rc<ProblemsPage>> {
    if let Some(found) = page_state((*app).problems_page) {
        return Some(found);
    }
    if (*app).notebook.is_null() {
        return None;
    }
    ensure_css();

    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    page.add_css_class("code-problems");
    page.set_hexpand(true);
    page.set_vexpand(true);
    let page_ptr: *mut Widget = page.upcast_ref::<gtk4::Widget>().to_glib_none().0;

    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bar.add_css_class("code-problems-bar");

    let summary = gtk4::Label::new(None);
    summary.set_xalign(0.0);
    summary.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    summary.set_hexpand(true);
    bar.append(&summary);

    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let selection = gtk4::SingleSelection::new(Some(store.clone()));
    let list = gtk4::ListView::new(Some(selection.clone()), Some(factory()));
    // No close button on the tab header (ui-conventions.md)
    let label: gtk4::Widget = from_glib_none(icon_label_new(c"dialog-warning".as_ptr(), tr_static("Problems")));

    let pp = Rc::new_cyclic(|weak: &Weak<ProblemsPage>| ProblemsPage {
        app,
        page: page_ptr,
        label: label.clone(),
        summary,
        btn_err: filter_button(weak, &bar, &tr("Errors").to_string_lossy()),
        btn_warn: filter_button(weak, &bar, &tr("Warnings").to_string_lossy()),
        btn_info: filter_button(weak, &bar, &tr("Info").to_string_lossy()),
        list: list.clone(),
        store,
        selection: selection.clone(),
        show_errors: Cell::new(true),
        show_warnings: Cell::new(true),
        show_info: Cell::new(true),
        needle: RefCell::new(Vec::new()),
        base_dir: RefCell::new(None),
    });
    let weak = Rc::downgrade(&pp);

    let filter_entry = gtk4::SearchEntry::new();
    filter_entry.set_placeholder_text(Some(&tr("Filter…").to_string_lossy()));
    filter_entry.set_width_chars(14);
    filter_entry.connect_search_changed(glib::clone!(#[strong] weak, move |entry| {
        if let Some(p) = weak.upgrade() {
            p.needle.replace(g::utf8_strdown(entry.text().as_bytes()));
            populate(&p);
        }
    }));
    bar.append(&filter_entry);

    let close: gtk4::Button = from_glib_none(icon_button_new(c"window-close".as_ptr(), tr_static("Close Problems")).cast::<gtk::GtkButton>());
    // SAFETY: the page outlives its button
    close.connect_clicked(move |_| unsafe { close_page(page_ptr) });
    bar.append(&close);
    page.append(&bar);

    list.connect_activate(glib::clone!(#[strong] weak, move |_, position| {
        let Some(p) = weak.upgrade() else { return };
        let Some(obj) = p.store.item(position) else { return };
        let (path, line, column) = {
            let it = prob_of(&obj);
            if it.header || it.path.is_empty() {
                return;
            }
            (it.path.clone(), it.line, it.column)
        };
        // SAFETY: the application outlives its pages; a C string
        unsafe { editor_open_at(p.app, path.as_ptr(), line, column) };
    }));
    focus_route_attach_list(app, list.upcast_ref::<gtk4::Widget>().to_glib_none().0, selection.to_glib_none().0);

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&list));
    page.append(&scroll);

    page.set_data(PAGE_KEY, pp.clone());
    let mclick = gtk4::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    // SAFETY: the page outlives its tab label's gestures
    mclick.connect_released(move |_, _, _, _| unsafe { close_page(page_ptr) });
    label.add_controller(mclick);
    let rclick = gtk4::GestureClick::new();
    rclick.set_button(gdk::BUTTON_SECONDARY);
    let label_ptr: *mut Widget = label.to_glib_none().0;
    rclick.connect_pressed(move |g, _, _, _| {
        g.set_state(gtk4::EventSequenceState::Claimed);
        // SAFETY: the page and its label, alive while the label's gesture is
        unsafe { editor_page_show_context_menu(app, page_ptr, label_ptr, Some(on_menu_close), null_mut()) };
    });
    label.add_controller(rclick);
    editor_page_set_movable(page_ptr);
    editor_page_set_layout_key(page_ptr, c"problems".as_ptr());

    insert_page(app, &pp);
    Some(pp)
}

/// Open and focus the Problems tab in the preview notebook
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_problems_show(app: *mut AppData, _tab: *mut EditorTab) {
    if app.is_null() {
        return;
    }
    let Some(pp) = ensure_page(app) else { return };
    populate(&pp);
    let page = widget(pp.page);
    let Some(nb) = page_notebook(&page) else { return };
    // The preview panel shows when the tab is there and the panel hidden
    if is_preview(app, &nb) && !(*app).viewer_box.is_null() {
        let viewer = widget((*app).viewer_box);
        if !viewer.is_visible() {
            viewer.set_visible(true);
        }
    }
    nb.set_current_page(nb.page_num(&page));
    if pp.store.n_items() > 1 {
        pp.selection.set_selected(1);
    }
    pp.list.grab_focus();
}

/// Refresh the Problems tab if it is open
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_problems_refresh(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    if let Some(pp) = page_state((*app).problems_page) {
        populate(&pp);
    }
}

/// Rebuild the Problems tab if the workspace folder changed since it was
/// built
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_problems_folder_changed(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    if let Some(pp) = page_state((*app).problems_page) {
        if pp.base_dir.borrow().as_deref() != g::cstr((*app).base_dir) {
            populate(&pp);
        }
    }
}

/// The page of the workspace left, an owned ref (or NULL): taken out of
/// the preview notebook with its tab; in the editor panel or a terminal
/// pane, it already left with them (editor_detach_tabs())
///
/// # Safety
/// `app` is the application's data.
unsafe fn detach_page(app: *mut AppData) -> *mut Widget {
    let page = (*app).problems_page;
    if page.is_null() {
        return null_mut();
    }
    let w = widget(page);
    if let Some(root) = w.root() {
        if root.focus().is_some_and(|f| f.is_ancestor(&w)) {
            root.set_focus(None::<&gtk4::Widget>);
        }
    }
    (*app).problems_page = null_mut();
    if let Some(nb) = page_notebook(&w).filter(|nb| is_preview(app, nb)) {
        nb.remove_page(nb.page_num(&w));
    }
    w.to_glib_full()
}

/// The Problems tab of the workspace left, set aside in ws
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
pub unsafe extern "C" fn code_problems_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let page = detach_page(app);
    if page.is_null() {
        return;
    }
    if !(*ws).problems_page.is_null() {
        glib::gobject_ffi::g_object_unref((*ws).problems_page.cast());
    }
    (*ws).problems_page = page;
}

/// The Problems tab of ws put back (refreshed)
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
pub unsafe extern "C" fn code_problems_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).problems_page.is_null() {
        return;
    }
    let page = (*ws).problems_page;
    (*ws).problems_page = null_mut();
    let w: gtk4::Widget = glib::translate::from_glib_full(page); // the workspace's reference
    if let Some(pp) = page_state(page).filter(|_| !(*app).notebook.is_null() && (*app).problems_page.is_null()) {
        if page_notebook(&w).is_some() {
            (*app).problems_page = page; // back with the editor panel or the terminal panes
        } else {
            insert_page(app, &pp);
        }
        populate(&pp);
    }
}

/// The Problems tab of ws dropped with it
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
pub unsafe extern "C" fn code_problems_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let a = &mut *app;
    if a.current_ws >= 0 && a.current_ws < a.num_workspaces && std::ptr::eq(ws, &a.workspaces[a.current_ws as usize]) {
        let page = detach_page(app);
        if !page.is_null() {
            let _owned: gtk4::Widget = glib::translate::from_glib_full(page);
            remove_page(app, page); // still in the editor panel shown
        }
    }
    if !(*ws).problems_page.is_null() {
        glib::gobject_ffi::g_object_unref((*ws).problems_page.cast());
        (*ws).problems_page = null_mut();
    }
}

/// Close the Problems tab if it has the focus or is the current page of
/// app->notebook (Ctrl+W); TRUE when closed
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_problems_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() || (*app).notebook.is_null() || (*app).problems_page.is_null() {
        return FALSE;
    }
    let page = (*app).problems_page;
    let w = widget(page);
    let focus = if (*app).window.is_null() { None } else { GtkWindowExt::focus(&from_glib_none::<_, gtk4::Window>((*app).window)) };
    let focused = focus.is_some_and(|f| f == w || f.is_ancestor(&w));
    let nb: gtk4::Notebook = from_glib_none((*app).notebook.cast::<gtk::GtkNotebook>());
    if !focused && (nb.current_page().is_none() || nb.current_page() != nb.page_num(&w)) {
        return FALSE;
    }
    if !w.is_mapped() {
        return FALSE;
    }
    close_page(page);
    TRUE
}

/// Jump to the next (forward) or previous diagnostic in tab and report its
/// message via message(); TRUE if a diagnostic was jumped to
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and an editor tab.
pub unsafe extern "C" fn code_problems_step(app: *mut AppData, tab: *mut EditorTab, forward: Gboolean,
                                            message: CodeNavMessageFunc) -> Gboolean {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() || (*tab).view.is_null() {
        return FALSE;
    }
    let buffer: gtk4::TextBuffer = from_glib_none((*tab).buffer);
    let cur = buffer.iter_at_mark(&buffer.get_insert());
    let (line, idx) = (cur.line(), cur.line_index());

    let Some((target_line, target_idx, diag)) = code_diag_step(app, tab, line, idx, forward != FALSE) else {
        if let Some(m) = message {
            m(tab, tr_static("No diagnostics in this file"));
        }
        return FALSE;
    };

    let lines = buffer.line_count();
    let mut dst = buffer.iter_at_line(target_line.clamp(0, lines - 1)).unwrap_or_else(|| buffer.end_iter());
    let mut eol = dst;
    if !eol.ends_line() {
        eol.forward_to_line_end();
    }
    dst.set_line_index(target_idx.clamp(0, eol.line_index()));
    buffer.place_cursor(&dst);
    let view: gtk4::TextView = from_glib_none((*tab).view.cast::<gtk::GtkTextView>());
    view.scroll_to_mark(&buffer.get_insert(), 0.15, false, 0.0, 0.3);

    if let Some(m) = message {
        let (tag, _) = sev_tag(diag.severity);
        let flat = one_line_message(diag.message.to_bytes());
        let msg = g::cstring(format!("[{tag}] {flat} ({}:{})", target_line + 1, target_idx + 1).as_bytes());
        m(tab, msg.as_ptr());
    }
    TRUE
}

/// The Problems tab, opened where code_problems_show() puts it when
/// closed, not shown nor focused; NULL without a preview
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_problems_open(app: *mut AppData) -> *mut Widget {
    if app.is_null() {
        return null_mut();
    }
    let Some(pp) = ensure_page(app) else { return null_mut() };
    populate(&pp);
    pp.page
}

/// Close the Problems tab if it is open
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_problems_close(app: *mut AppData) {
    if !app.is_null() {
        close_page((*app).problems_page);
    }
}
