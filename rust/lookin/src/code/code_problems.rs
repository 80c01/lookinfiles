//! Problems panel (LSP diagnostics across open/analyzed files) and next /
//! previous diagnostic stepping in an editor tab
//! (code/code_problems.rs, docs/code-nav.md).
//!
//! The list items are BoxedAnyObjects of Prob; the page's state is an Rc
//! in the data of the page widget.

use crate::code::code_nav::CodeNavMessageFunc;
use crate::git::git_tab::git_tab_page;
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::editor::editor::editor_goto;
use crate::editor::editor_defs::{app_base_dir, app_mut, app_ref, app_tabs, app_window, tab_buffer, tab_path, tab_view,
                                 widget_of};
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::editor::editor_notebooks::{self, page_set_layout_key, page_set_movable};
use crate::code::code_diag::{code_diag_all, code_diag_step, CodeDiagEntry};
use crate::code::code_index::code_index_project_root;

use crate::core::app_types::{app_static, App, AppData, EditorTab, VirtualLayout};
use crate::gettext::{ntr, tr};
use crate::glib as g;
use crate::glib::Arg;
use crate::theme::icons::{file_type_image, file_type_image_update, icon_button, icon_label};
use crate::gettext::tr_static_cstr;
use crate::theme::palette::{palette_color, PAL_ERROR, PAL_FG_MUTED, PAL_FG_SUBTLE, PAL_LINK, PAL_WARNING};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route;
use gtk4::ffi as gtk;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::translate::ToGlibPtr;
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
        // (the application outlives its pages)
        if let Some(a) = app_mut(self.app).filter(|a| a.problems_page.ptr() == self.page) {
            a.problems_page.clear();
        }
    }
}

/// The state of a Problems page
fn state_of(page: &gtk4::Widget) -> Option<Rc<ProblemsPage>> {
    rust_data::<_, ProblemsPage>(page, PAGE_KEY)
}

/// The state of a Problems page (NULL: None)
fn page_state(page: *mut Widget) -> Option<Rc<ProblemsPage>> {
    state_of(&widget_of(page)?)
}

/// The application's Problems page
fn app_page(app: App) -> *mut Widget {
    app_ref(app).map_or(null_mut(), |a| a.problems_page.ptr())
}

/// The notebook holding page (the preview notebook, an editor notebook or a
/// terminal pane), or None when it is out of every notebook
fn page_notebook(page: &gtk4::Widget) -> Option<gtk4::Notebook> {
    let nb = page.parent()?.ancestor(gtk4::Notebook::static_type())?.downcast::<gtk4::Notebook>().ok()?;
    nb.page_num(page).is_some().then_some(nb)
}

/// Whether nb is app's preview notebook
fn is_preview(app: App, nb: &gtk4::Notebook) -> bool {
    app_ref(app).is_some_and(|a| nb.upcast_ref::<gtk4::Widget>().as_ptr() == a.notebook.ptr())
}

/// Take page out of the notebook holding it (an editor notebook left empty
/// goes)
fn remove_page(app: App, w: &gtk4::Widget) {
    let Some(nb) = page_notebook(w) else { return };
    if is_preview(app, &nb) {
        nb.remove_page(nb.page_num(w));
    } else {
        // SAFETY: the application's data
        unsafe { editor_notebooks::remove_page(app.as_raw(), w) };
    }
}

/// Close the page
fn close_page(w: &gtk4::Widget) {
    let Some(pp) = state_of(w) else { return };
    let app = pp.app;
    if app.is_null() {
        return;
    }
    let focus_back = focus_route::return_target(app, w);
    let keep = w.clone();
    if let Some(a) = app_mut(app).filter(|a| a.problems_page.ptr() == w.as_ptr()) {
        a.problems_page.clear();
    }
    remove_page(app_static(app), w);
    focus_route::return_focus(app, focus_back, w);
    drop(pp);
    drop(keep); // frees the state
}

/// SAFETY: child is the page given to editor_page_show_context_menu()
unsafe extern "C" fn on_menu_close(child: *mut Widget, _data: *mut c_void) {
    if let Some(w) = widget_of::<gtk4::Widget>(child) {
        close_page(&w);
    }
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
fn workspace_open_paths(app: App) -> HashSet<Vec<u8>> {
    app_tabs(app).into_iter().filter_map(|t| tab_path(t)).map(|p| g::canonicalize_filename(&p, None)).collect()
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
    let (all, base_dir, open) = (code_diag_all(pp.app), app_base_dir(pp.app), workspace_open_paths(app_static(pp.app)));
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
        SEVERITY_ERROR => (tr("error"), PAL_ERROR),
        SEVERITY_WARNING => (tr("warning"), PAL_WARNING),
        SEVERITY_INFO => (tr("info"), PAL_LINK),
        _ => (tr("hint"), PAL_FG_MUTED),
    };
    (name.to_string_lossy().into_owned(), role)
}

/// The rows: a file icon and its path, or a diagnostic
fn factory() -> gtk4::SignalListItemFactory {
    let factory = gtk4::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let icon = file_type_image();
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
            if let Some(image) = icon.downcast_ref::<gtk4::Image>() {
                file_type_image_update(image, &it.shown, false);
            }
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
    theme_add_css_str(c".code-problems { background-color: @bg_view; }
.code-problems listview { background-color: @bg_view; }
.code-problems-bar {
  background-color: @bg_bar;
  border-bottom: 1px solid @border;
  padding: 4px 8px;
}
.code-problems-bar label {
  font-size: @size_bar;
}
");
}

/// Put the page in app->notebook, after the Git, References and Search
/// tabs; it moves from there like an editor tab (drag, tab menu)
fn insert_page(app: App, pp: &ProblemsPage) {
    let Some(a) = app_mut(app.as_raw()) else { return };
    let Some(nb) = widget_of::<gtk4::Notebook>(a.notebook.ptr()) else { return };
    let Some(page) = widget_of::<gtk4::Widget>(pp.page) else { return };
    let num = |p: *mut Widget| widget_of::<gtk4::Widget>(p).and_then(|w| nb.page_num(&w));
    let git_page = git_tab_page(app.as_raw());
    let mut after = if git_page.is_null() { 0 } else { num(git_page).map_or(-1, |n| n as c_int) };
    for p in [a.refs_page.ptr(), a.search_page.ptr()] {
        if !p.is_null() {
            after = after.max(num(p).map_or(-1, |n| n as c_int));
        }
    }
    nb.insert_page(&page, Some(&pp.label), Some((after + 1) as u32));
    nb.set_tab_reorderable(&page, true);
    nb.set_tab_detachable(&page, true);
    // SAFETY: a live object
    unsafe { a.problems_page.set_ptr(pp.page) };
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
fn ensure_page(app: App) -> Option<Rc<ProblemsPage>> {
    if let Some(found) = page_state(app_page(app)) {
        return Some(found);
    }
    if app_ref(app)?.notebook.ptr().is_null() {
        return None;
    }
    ensure_css();

    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    page.add_css_class("code-problems");
    page.set_hexpand(true);
    page.set_vexpand(true);
    let page_ptr: *mut Widget = page.upcast_ref::<gtk4::Widget>().as_ptr();
    let page_weak = page.upcast_ref::<gtk4::Widget>().downgrade();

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
    let label: gtk4::Widget = icon_label(c"dialog-warning", Some(tr_static_cstr("Problems"))).upcast();

    let pp = Rc::new_cyclic(|weak: &Weak<ProblemsPage>| ProblemsPage {
        app: app.as_raw(),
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

    let close = icon_button(c"window-close", Some(tr_static_cstr("Close Problems")));
    close.connect_clicked(glib::clone!(#[strong] page_weak, move |_| {
        if let Some(p) = page_weak.upgrade() {
            close_page(&p);
        }
    }));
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
        editor_goto(p.app, path.to_bytes(), line, column);
    }));
    focus_route::attach_list(app.as_raw(), &list, &selection);

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&list));
    page.append(&scroll);

    set_rust_data(&page, PAGE_KEY, pp.clone());
    let mclick = gtk4::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    mclick.connect_released(move |_, _, _, _| {
        if let Some(p) = page_weak.upgrade() {
            close_page(&p);
        }
    });
    label.add_controller(mclick);
    let rclick = gtk4::GestureClick::new();
    rclick.set_button(gdk::BUTTON_SECONDARY);
    let label_ptr: *mut Widget = label.as_ptr();
    rclick.connect_pressed(move |g, _, _, _| {
        g.set_state(gtk4::EventSequenceState::Claimed);
        // SAFETY: the page and its label, alive while the label's gesture is
        unsafe { editor_page_show_context_menu(app.as_raw(), page_ptr, label_ptr, Some(on_menu_close), null_mut()) };
    });
    label.add_controller(rclick);
    page_set_movable(page.upcast_ref());
    page_set_layout_key(page.upcast_ref(), c"problems");

    insert_page(app, &pp);
    Some(pp)
}

/// Open and focus the Problems tab in the preview notebook
pub extern "C" fn code_problems_show(app: *mut AppData, _tab: *mut EditorTab) {
    if app.is_null() {
        return;
    }
    let Some(pp) = ensure_page(app_static(app)) else { return };
    populate(&pp);
    let Some(page) = widget_of::<gtk4::Widget>(pp.page) else { return };
    let Some(nb) = page_notebook(&page) else { return };
    // The preview panel shows when the tab is there and the panel hidden
    if is_preview(app_static(app), &nb) {
        if let Some(viewer) = app_ref(app).and_then(|a| widget_of::<gtk4::Widget>(a.viewer_box.ptr())) {
            if !viewer.get_visible() {
                viewer.set_visible(true);
            }
        }
    }
    nb.set_current_page(nb.page_num(&page));
    if pp.store.n_items() > 1 {
        pp.selection.set_selected(1);
    }
    pp.list.grab_focus();
}

/// Refresh the Problems tab if it is open
pub extern "C" fn code_problems_refresh(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    if let Some(pp) = page_state(app_page(app_static(app))) {
        populate(&pp);
    }
}

/// Rebuild the Problems tab if the workspace folder changed since it was
/// built
pub extern "C" fn code_problems_folder_changed(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    if let Some(pp) = page_state(app_page(app_static(app))) {
        if *pp.base_dir.borrow() != app_base_dir(app) {
            populate(&pp);
        }
    }
}

/// The page of the workspace left, an owned ref (or NULL): taken out of
/// the preview notebook with its tab; in the editor panel or a terminal
/// pane, it already left with them (editor_detach_tabs())
fn detach_page(app: App) -> *mut Widget {
    let Some(w) = widget_of::<gtk4::Widget>(app_page(app)) else { return null_mut() };
    if let Some(root) = w.root() {
        if root.focus().is_some_and(|f| f.is_ancestor(&w)) {
            root.set_focus(None::<&gtk4::Widget>);
        }
    }
    if let Some(a) = app_mut(app.as_raw()) {
        a.problems_page.clear();
    }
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
    let page = detach_page(app_static(app));
    if page.is_null() {
        return;
    }
    // the workspace takes the reference of detach_page(); the page held before is dropped
    (*ws).problems_page.set_ptr_full(page);
}

/// The Problems tab of ws put back (refreshed)
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
pub unsafe extern "C" fn code_problems_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).problems_page.ptr().is_null() {
        return;
    }
    let w: gtk4::Widget = (*ws).problems_page.take().expect("a page held"); // the workspace's reference
    let page = w.as_ptr();
    if let Some(pp) = page_state(page).filter(|_| !(*app).notebook.ptr().is_null() && (*app).problems_page.ptr().is_null()) {
        if page_notebook(&w).is_some() {
            (*app).problems_page.set_ptr(page); // back with the editor panel or the terminal panes
        } else {
            insert_page(app_static(app), &pp);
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
    if a.current_ws.get() >= 0 && a.current_ws.get() < a.num_workspaces.get() && std::ptr::eq(ws, &a.workspaces[a.current_ws.get() as usize]) {
        let page = detach_page(app_static(app));
        if !page.is_null() {
            let owned: gtk4::Widget = glib::translate::from_glib_full(page);
            remove_page(app_static(app), &owned); // still in the editor panel shown
        }
    }
    (*ws).problems_page.clear();
}

/// Close the Problems tab if it has the focus or is the current page of
/// app->notebook (Ctrl+W); TRUE when closed
pub extern "C" fn code_problems_close_shown(app: *mut AppData) -> Gboolean {
    let Some(a) = app_ref(app) else { return FALSE };
    let (Some(nb), Some(w)) = (widget_of::<gtk4::Notebook>(a.notebook.ptr()), widget_of::<gtk4::Widget>(a.problems_page.ptr()))
    else {
        return FALSE;
    };
    let focus = app_window(app).and_then(|win| GtkWindowExt::focus(&win));
    let focused = focus.is_some_and(|f| f == w || f.is_ancestor(&w));
    if !focused && (nb.current_page().is_none() || nb.current_page() != nb.page_num(&w)) {
        return FALSE;
    }
    if !w.is_mapped() {
        return FALSE;
    }
    close_page(&w);
    TRUE
}

/// Jump to the next (forward) or previous diagnostic in tab and report its
/// message via message(); true if a diagnostic was jumped to
pub fn code_problems_step(app: *mut AppData, tab: *mut EditorTab, forward: bool, message: CodeNavMessageFunc) -> bool {
    let (Some(buffer), Some(view)) = (tab_buffer(tab), tab_view(tab)) else { return false };
    if app.is_null() {
        return false;
    }
    let cur = buffer.iter_at_mark(&buffer.get_insert());
    let (line, idx) = (cur.line(), cur.line_index());

    let Some((target_line, target_idx, diag)) = code_diag_step(app, tab, line, idx, forward) else {
        if let Some(m) = message {
            m(tab, &tr("No diagnostics in this file"));
        }
        return false;
    };

    let lines = buffer.line_count();
    let mut dst = buffer.iter_at_line(target_line.clamp(0, lines - 1)).unwrap_or_else(|| buffer.end_iter());
    let mut eol = dst;
    if !eol.ends_line() {
        eol.forward_to_line_end();
    }
    dst.set_line_index(target_idx.clamp(0, eol.line_index()));
    buffer.place_cursor(&dst);
    view.scroll_to_mark(&buffer.get_insert(), 0.15, false, 0.0, 0.3);

    if let Some(m) = message {
        let (tag, _) = sev_tag(diag.severity);
        let flat = one_line_message(diag.message.to_bytes());
        let msg = g::cstring(format!("[{tag}] {flat} ({}:{})", target_line + 1, target_idx + 1).as_bytes());
        m(tab, &msg);
    }
    true
}

/// The Problems tab, opened where code_problems_show() puts it when
/// closed, not shown nor focused; NULL without a preview
pub extern "C" fn code_problems_open(app: *mut AppData) -> *mut Widget {
    if app.is_null() {
        return std::ptr::null_mut();
    }
    let Some(pp) = ensure_page(app_static(app)) else { return null_mut() };
    populate(&pp);
    pp.page
}

/// Close the Problems tab if it is open
pub extern "C" fn code_problems_close(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    if let Some(w) = widget_of::<gtk4::Widget>(app_page(app_static(app))) {
        close_page(&w);
    }
}
