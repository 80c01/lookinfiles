//! The Deep Search tab (search/deep_search_tab.rs): the search run in a
//! worker thread and its progress, the results and their charts, the page
//! in the preview notebook (or moved like an editor tab), the workspaces.
//! The form (its fields, reading and filling them, the keys) is in
//! deep_search_tab_form.rs.

use crate::core::app_events::{app_emit, APP_EVENT_CHROME_CHANGED, APP_EVENT_SAVE_SEARCH_BOOKMARK};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::remote_path::remote_path_display;
use crate::core::vfs::vfs_file_test;
use crate::editor::editor::editor_open_at;
use crate::editor::editor_defs::{EDITOR_MOVE_LEFT, EDITOR_MOVE_RIGHT};
use crate::editor::editor_notebooks::{editor_move_page_direction, editor_page_set_layout_key, editor_remove_page,
                                      page_set_movable};
use crate::editor::editor_swap::{editor_swap_active, editor_swap_preview_side, editor_swap_toggle};
use crate::editor::editor_tab_menu::editor_page_show_context_menu_extra;
use crate::explorer::file_list_nav::reveal_path_in_tree;
use crate::gettext::{ctr_static_cstr, ntr, tr};
use crate::glib::{printf_f, printf_s, printf_strs, printf_u, FALSE};
use crate::search::deep_query::DeepQuery;
use crate::search::deep_search::{DeepSearch, DeepSearchProgress};
use crate::search::deep_search::{DEEP_SEARCH_FULL, DEEP_SEARCH_MAX_HITS, DEEP_SEARCH_NO_FOLDER, DEEP_SEARCH_RUNNING,
                                 DEEP_SEARCH_STOPPED};
use crate::search::deep_search_charts::{deep_search_charts_new, DeepSearchCharts, DeepSearchRange};
use crate::search::deep_search_list::{deep_search_list_new, DeepSearchList, Handlers};
use crate::search::deep_search_preview::{deep_search_page_notebook, deep_search_show_preview_panel, DeepSearchPreview};
use crate::search::deep_search_store::SavedDeepSearch;
use crate::search::deep_search_tab_form::{apply_form, build_form, clear_errors, dup_nonempty, field_text, folder_path,
                                          on_page_key, read_form, set_entry, show_error, sync_use_current, Form,
                                          OPT_CASE, OPT_FUZZY, OPT_REGEX, OPT_WORD};
use crate::theme::icons::{icon_button, icon_button_content, icon_label_new};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route::{focus_route_return, focus_route_return_target};
use crate::widgets::panels::paned_use_thin_handle;
use gtk4::gio;
use gtk4::glib::translate::{from_glib_borrow, from_glib_full, from_glib_none, IntoGlibPtr};
use gtk4::glib::{self, ControlFlow, SourceId};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{addr_of_mut, null_mut};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

type Widget = gtk4::ffi::GtkWidget;

const PAGE_KEY: &str = "lookin-deep-search-tab";
/// results and counters shown again while the search runs
const TICK_MS: u64 = 200;
/// G_FILE_TEST_IS_DIR
const FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;

/// The state of the Deep Search page, kept on the page (it goes with it)
pub(crate) struct DeepSearchTab {
    pub(crate) app: *mut AppData,
    page: glib::WeakRef<gtk4::Widget>, // the notebook page (app->deep_search_page)
    label: gtk4::Widget,               // tab label (kept while the page is detached)
    pub(crate) form: Form,
    search: gtk4::Button, // buttons
    stop: gtk4::Button,
    beside: gtk4::Button, // in the preview notebook: the preview to the right

    status: gtk4::Label,  // counters, then the summary
    current: gtk4::Label, // folder being read
    list: DeepSearchList,
    charts: DeepSearchCharts, // under the list
    split: gtk4::Paned,       // of the list and the charts
    split_set: Cell<bool>,    // its first position given
    status_text: RefCell<Vec<u8>>, // the status without the rows listed
    ranged: Cell<bool>,       // the charts limit the rows listed

    running: RefCell<Option<Arc<DeepSearch>>>, // shared with its worker
    cancel: RefCell<Option<gio::Cancellable>>,
    timer: RefCell<Option<SourceId>>,
    started: Cell<i64>, // monotonic time the search started

    preview: DeepSearchPreview,
}

impl DeepSearchTab {
    /// The results list
    pub(crate) fn results(&self) -> &DeepSearchList {
        &self.list
    }

    /// The page, while it lives
    pub(crate) fn page(&self) -> Option<gtk4::Widget> {
        self.page.upgrade()
    }

    /// Whether a search runs
    pub(crate) fn is_running(&self) -> bool {
        self.running.borrow().is_some()
    }

    fn running(&self) -> Option<Arc<DeepSearch>> {
        self.running.borrow().clone()
    }

    fn remove_timer(&self) {
        if let Some(id) = self.timer.take() {
            id.remove();
        }
    }
}

impl Drop for DeepSearchTab {
    fn drop(&mut self) {
        self.preview.free();
        self.remove_timer();
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
    }
}

/// A widget of the application's data (NULL: None)
///
/// # Safety
/// `w` is NULL or a live widget.
unsafe fn wrap(w: *mut Widget) -> Option<gtk4::Widget> {
    // borrowed, then referenced: a floating widget stays floating
    (!w.is_null()).then(|| from_glib_borrow::<_, gtk4::Widget>(w).clone())
}

/// The page of the application, or None
fn app_page(app: *mut AppData) -> Option<gtk4::Widget> {
    // SAFETY: the application's data, NULL or alive; its page NULL or live
    unsafe { app.as_ref().and_then(|a| wrap(a.deep_search_page)) }
}

/// The preview notebook of the application, or None
fn app_notebook(app: *mut AppData) -> Option<gtk4::Notebook> {
    // SAFETY: the application's data, NULL or alive; its notebook NULL or live
    unsafe { app.as_ref().and_then(|a| wrap(a.notebook)) }.and_then(|w| w.downcast().ok())
}

/// Whether nb is the preview notebook
fn is_preview(app: *mut AppData, nb: &gtk4::Notebook) -> bool {
    app_notebook(app).as_ref() == Some(nb)
}

fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    theme_add_css_str(
        c".deep-search { background-color: @bg_view; }\
.deep-search .ds-header { padding: 4px 10px; color: @fg; }\
.deep-search .ds-form { padding: 4px 12px 6px 12px; color: @fg_text; }\
.deep-search .ds-field { color: @fg_subtle; }\
.deep-search .ds-error { color: @error; padding: 0 12px 4px 12px; }\
.deep-search .ds-status { color: @fg_text; padding: 2px 12px 0 12px; }\
.deep-search .ds-current { color: @fg_subtle; font-size: @size_small; padding: 0 12px 6px 12px; }\
.deep-search .ds-off { opacity: 0.45; }\
.deep-search .ds-num { font-feature-settings: \"tnum\"; }\
.deep-search .ds-code { font-family: @font_code; }\
.deep-search .ds-charts { padding: 4px 12px 8px 12px; }\
.deep-search .ds-chart-title { color: @fg_strong; font-weight: bold; }\
.deep-search .ds-chart-hint { color: @fg_subtle; font-size: @size_small; }\
.deep-search .histogram { font-size: @size_small; }",
    );
}

/// The state of a page
fn page_state(page: &gtk4::Widget) -> Option<Rc<DeepSearchTab>> {
    // SAFETY: PAGE_KEY holds an Rc<DeepSearchTab> (ensure_page()), and only that
    unsafe { page.data::<Rc<DeepSearchTab>>(PAGE_KEY).map(|p| p.as_ref().clone()) }
}

fn tab_state(app: *mut AppData) -> Option<Rc<DeepSearchTab>> {
    app_page(app).and_then(|p| page_state(&p))
}

/// The label's text set to text when it differs
pub(crate) fn set_label(label: &gtk4::Label, text: &[u8]) {
    let text = String::from_utf8_lossy(crate::glib::until_nul(text));
    if label.text() != text.as_ref() {
        label.set_text(&text);
    }
}

/// "1.2 s", "2 min 05 s"
fn format_duration(us: i64) -> Vec<u8> {
    let s = us as f64 / 1_000_000.0;
    if s < 60.0 {
        return printf_f(&tr("%.1f s"), &[s]);
    }
    let total = s as u32;
    printf_u(&tr("%u min %02u s"), &[total / 60, total % 60])
}

/// fmt (from ngettext(), one %s) with n
fn with_count(fmt: &CStr, n: u64) -> Vec<u8> {
    printf_s(fmt, n.to_string().as_bytes())
}

/// "87 found · 56789 entries in 1234 folders · 120 MB read"
fn counters_text(p: &DeepSearchProgress, content: bool) -> Vec<u8> {
    // TRANSLATORS: %s is a number of entries found
    let found = with_count(&ntr("%s found", "%s found", p.found), p.found);
    // TRANSLATORS: %s is a number of files and folders tested
    let entries = with_count(&ntr("%s entry", "%s entries", p.entries), p.entries);
    // TRANSLATORS: %s is a number of folders read
    let dirs = with_count(&ntr("%s folder", "%s folders", p.dirs), p.dirs);
    // TRANSLATORS: entries found · entries tested in folders read
    let mut s = printf_strs(&tr("%1$s · %2$s in %3$s"), &[&found, &entries, &dirs]);
    if content {
        let size = crate::glib::format_size(p.bytes);
        s.extend_from_slice(" · ".as_bytes());
        // TRANSLATORS: %s is a size, as "120 MB"
        s.extend_from_slice(&printf_s(&tr("%s read"), &size));
    }
    if p.unreadable > 0 {
        // TRANSLATORS: %s is a number of files or folders that could not be read
        let n = with_count(&ntr("%s unreadable", "%s unreadable", p.unreadable), p.unreadable);
        s.extend_from_slice(" · ".as_bytes());
        s.extend_from_slice(&n);
    }
    if content && p.binary > 0 {
        // TRANSLATORS: %s is a number of files
        let n = with_count(&ntr("%s binary file skipped", "%s binary files skipped", p.binary), p.binary);
        s.extend_from_slice(" · ".as_bytes());
        s.extend_from_slice(&n);
    }
    s
}

/// The status: text (None: the one kept), then the rows listed when the
/// charts limit them
fn set_status(dt: &DeepSearchTab, text: Option<Vec<u8>>) {
    if let Some(t) = text {
        *dt.status_text.borrow_mut() = t;
    }
    let mut full = dt.status_text.borrow().clone();
    if dt.ranged.get() {
        let shown = dt.results().shown();
        // TRANSLATORS: %s is a number of results, those of the bars chosen in the charts
        let listed = with_count(&ntr("%s listed", "%s listed", shown as u64), shown as u64);
        full.extend_from_slice(" · ".as_bytes());
        full.extend_from_slice(&listed);
    }
    dt.status.set_text(&String::from_utf8_lossy(crate::glib::until_nul(&full)));
}

fn sync_buttons(dt: &DeepSearchTab) {
    let running = dt.is_running();
    dt.stop.set_visible(running);
    dt.search.set_visible(!running);
}

/// The results found since the last time, and the counters
fn show_progress(dt: &DeepSearchTab, search: Option<&DeepSearch>, done: bool) {
    let (hits, p) = match search {
        Some(s) => s.take(),
        None => (Vec::new(), DeepSearchProgress::default()),
    };
    if !hits.is_empty() {
        dt.charts.add(&hits);
        dt.results().add(hits);
    }
    dt.charts.refresh();
    let content = !dt.form.content.text().is_empty();
    let mut s = counters_text(&p, content);
    let time = format_duration(glib::monotonic_time() - dt.started.get());
    s.extend_from_slice(" · ".as_bytes());
    s.extend_from_slice(&time);
    match if done { p.state } else { DEEP_SEARCH_RUNNING } {
        DEEP_SEARCH_STOPPED => {
            s.extend_from_slice(" · ".as_bytes());
            s.extend_from_slice(tr("stopped before the end").to_bytes());
        }
        DEEP_SEARCH_FULL => {
            s.extend_from_slice(" · ".as_bytes());
            // TRANSLATORS: %u is the most results kept
            s.extend_from_slice(&printf_u(&tr("stopped at %u results"), &[DEEP_SEARCH_MAX_HITS]));
        }
        DEEP_SEARCH_NO_FOLDER => s = tr("The folder cannot be read").to_bytes().to_vec(),
        _ => {}
    }
    set_status(dt, Some(s));
    let cur: &[u8] = if done { b"" } else { p.current.as_deref().unwrap_or(b"") };
    set_label(&dt.current, cur);
    dt.current.set_visible(!done);
}

/// The search is over (its worker returned): the last results
fn on_search_done(page: &gtk4::Widget, search: &Arc<DeepSearch>) {
    let Some(dt) = page_state(page) else { return };
    if !dt.running().is_some_and(|r| Arc::ptr_eq(&r, search)) {
        return; // replaced or closed
    }
    *dt.running.borrow_mut() = None;
    dt.remove_timer();
    show_progress(&dt, Some(search), true);
    sync_buttons(&dt);
}

pub(crate) fn stop_search(dt: &DeepSearchTab) {
    if dt.is_running() {
        let cancel = dt.cancel.borrow().clone();
        if let Some(cancel) = cancel {
            cancel.cancel();
        }
    }
}

/// Search with the criteria of the form, from the start
pub(crate) fn start_search(dt: &DeepSearchTab) {
    let f = &dt.form;
    clear_errors(f);
    let Some(root) = folder_path(dt.app, f) else {
        show_error(f, Some(f.folder.upcast_ref()), Some(tr("Type the folder to search").to_bytes().to_vec()));
        return;
    };
    if !vfs_file_test(&root, FILE_TEST_IS_DIR) {
        // over SFTP for a remote machine's folder
        let c = crate::glib::cstring(&root);
        // SAFETY: the application's data, alive as long as its pages; a C string
        let shown = unsafe { crate::glib::take(remote_path_display(dt.app, c.as_ptr())) }.unwrap_or_default();
        // TRANSLATORS: %s is a folder path
        show_error(f, Some(f.folder.upcast_ref()), Some(printf_s(&tr("No such folder: %s"), &shown)));
        return;
    }
    let mut q = DeepQuery::default();
    if !read_form(f, &mut q) {
        return;
    }
    let Some(page) = dt.page() else { return };
    let old = dt.cancel.replace(Some(gio::Cancellable::new()));
    if let Some(old) = old {
        old.cancel();
    }
    let search = DeepSearch::new(&root, &q).map(Arc::new);
    dt.results().reset(search.as_ref().map(|s| s.root().to_bytes()), q.content.is_some());
    dt.charts.reset();
    dt.ranged.set(false);
    drop(q);
    *dt.running.borrow_mut() = search.clone();
    dt.started.set(glib::monotonic_time());
    let cancel = dt.cancel.borrow().clone();
    // The worker keeps the page (and its state) until it is done
    glib::MainContext::default().spawn_local(async move {
        let worker = search.clone();
        let _ = gio::spawn_blocking(move || {
            if let Some(search) = worker {
                search.run(cancel.as_ref());
            }
        })
        .await;
        match &search {
            Some(search) => on_search_done(&page, search),
            None => {
                // nothing searched: done, unless another search runs
                if let Some(dt) = page_state(&page).filter(|dt| !dt.is_running()) {
                    dt.remove_timer();
                    show_progress(&dt, None, true);
                    sync_buttons(&dt);
                }
            }
        }
    });
    set_status(dt, Some(tr("Searching…").to_bytes().to_vec()));
    dt.current.set_visible(true);
    if dt.timer.borrow().is_none() {
        let weak = dt_weak(dt);
        let id = glib::timeout_add_local(Duration::from_millis(TICK_MS), move || {
            let Some(dt) = weak.upgrade() else { return ControlFlow::Break };
            let Some(running) = dt.running() else {
                *dt.timer.borrow_mut() = None;
                return ControlFlow::Break;
            };
            show_progress(&dt, Some(&running), false);
            ControlFlow::Continue
        });
        *dt.timer.borrow_mut() = Some(id);
    }
    sync_buttons(dt);
}

/// A weak handle on the tab of the page
fn dt_weak(dt: &DeepSearchTab) -> Weak<DeepSearchTab> {
    dt.page().and_then(|p| page_state(&p)).map_or_else(Weak::new, |rc| Rc::downgrade(&rc))
}

// Results

fn on_reveal(app: *mut AppData, path: &CStr) {
    // SAFETY: the application's data, alive as long as its pages; a C string
    unsafe {
        reveal_path_in_tree(app, path.as_ptr());
        if let Some(tree) = wrap((*app).tree_view) {
            tree.grab_focus();
        }
    }
}

fn on_open(app: *mut AppData, path: &CStr, line: c_int, column: c_int) {
    // SAFETY: the application's data, alive as long as its pages; a C string
    if unsafe { editor_open_at(app, path.as_ptr(), line, column) }.is_null() {
        on_reveal(app, path);
    }
}

/// The bars chosen in the charts: the rows listed
fn on_charts_changed(dt: &DeepSearchTab, range: Option<&DeepSearchRange>) {
    dt.ranged.set(range.is_some());
    dt.results().set_range(range);
    set_status(dt, None);
}

/// The charts at their natural height (twice as much one over the other)
fn charts_natural_height(dt: &DeepSearchTab) {
    let width = dt.split.width();
    if width <= 0 {
        return;
    }
    let natural = dt.charts.widget().measure(gtk4::Orientation::Vertical, width).1;
    let max = dt.split.max_position();
    dt.split.set_position((max - natural).max(0));
}

// Buttons and keys

fn ready_text() -> Vec<u8> {
    tr("Fill in the criteria, then press Enter").to_bytes().to_vec()
}

/// Stop any running search and clear the previous results
fn clear_results(dt: &DeepSearchTab) {
    stop_search(dt);
    *dt.running.borrow_mut() = None;
    dt.remove_timer();
    sync_buttons(dt);
    clear_errors(&dt.form);
    dt.results().reset(None, false);
    dt.charts.reset();
    dt.ranged.set(false);
    set_status(dt, Some(ready_text()));
    set_label(&dt.current, b"");
}

/// Every criterion back to its default (the folder stays), no result
fn reset_search(dt: &DeepSearchTab) {
    clear_results(dt);
    apply_form(&dt.form, &SavedDeepSearch::default());
    dt.form.name.grab_focus();
}

// The page

/// Take the page out of the notebook holding it: the preview notebook, or
/// a notebook of the editor panel (left empty, it goes)
fn remove_page(app: *mut AppData, page: &gtk4::Widget) {
    let Some(nb) = deep_search_page_notebook(page) else { return };
    if is_preview(app, &nb) {
        nb.remove_page(nb.page_num(page));
    } else {
        // SAFETY: the application's data; a live page
        unsafe { editor_remove_page(app, page.as_ptr().cast()) };
    }
}

fn close_page(app: *mut AppData) {
    let Some(closed) = app_page(app) else { return };
    if app_notebook(app).is_none() {
        return;
    }
    if let Some(dt) = page_state(&closed) {
        stop_search(&dt);
        dt.preview.cancel();
    }
    let raw: *mut Widget = closed.as_ptr().cast();
    // SAFETY: the application's data, alive; closed is kept alive here
    unsafe {
        let focus_back = focus_route_return_target(app, raw);
        (*app).deep_search_page = null_mut();
        remove_page(app, &closed);
        focus_route_return(app, focus_back, raw);
    }
    drop(closed); // frees the state, once a search still running is done
    // SAFETY: the application's data
    unsafe { app_emit(app, APP_EVENT_CHROME_CHANGED) };
}

/// The focus in the results (the name field without any), once the panels
/// are placed
fn focus_after_move(page: &gtk4::Widget) {
    let Some(dt) = page_state(page) else { return };
    if page.is_mapped() {
        if dt.results().count() > 0 {
            dt.results().view().grab_focus();
        } else {
            dt.form.name.grab_focus();
        }
    }
}

/// Out of the preview notebook into the editor panel, put left of the
/// preview: the results on the left, the result selected previewed on the
/// right
fn on_beside_clicked(dt: &DeepSearchTab) {
    let app = dt.app;
    let Some(page) = dt.page() else { return };
    if !deep_search_page_notebook(&page).is_some_and(|nb| is_preview(app, &nb)) {
        return;
    }
    // SAFETY: the application's data, alive as long as its pages; a live page
    unsafe {
        let away = if editor_swap_preview_side(app) == EDITOR_MOVE_LEFT { EDITOR_MOVE_RIGHT } else { EDITOR_MOVE_LEFT };
        if editor_move_page_direction(app, page.as_ptr().cast(), away) == FALSE {
            return;
        }
        if editor_swap_active(app) == FALSE {
            editor_swap_toggle(app);
        }
    }
    glib::idle_add_local_once(move || focus_after_move(&page));
}

/// The tab menu's Close
unsafe extern "C" fn on_menu_close(_child: *mut Widget, data: *mut c_void) {
    close_page(data as *mut AppData);
}

/// The tab menu's Save as Bookmark…
unsafe extern "C" fn on_menu_bookmark(_child: *mut Widget, data: *mut c_void) {
    let app = data as *mut AppData;
    glib::idle_add_local_once(move || {
        // SAFETY: the application's data, alive as long as the program
        unsafe { app_emit(app, APP_EVENT_SAVE_SEARCH_BOOKMARK) }
    });
}

/// Put the page in the preview notebook: after the result pages and the
/// tool tabs, else at the end; it moves from there like an editor tab
fn insert_page(app: *mut AppData, dt: &DeepSearchTab, page: &gtk4::Widget) {
    let Some(nb) = app_notebook(app) else { return };
    // SAFETY: the application's data, alive; its pages NULL or live
    let after_pages = unsafe {
        let a = &*app;
        [a.refs_page, a.search_page, a.help_page, a.sysmon_page, a.disk_usage_page].map(|p| wrap(p))
    };
    let after = after_pages.iter().flatten().filter_map(|p| nb.page_num(p)).max();
    nb.insert_page(page, Some(&dt.label), after.map(|a| a + 1));
    nb.set_tab_reorderable(page, true);
    nb.set_tab_detachable(page, true);
    // SAFETY: the application's data; the page lives in the notebook
    unsafe {
        (*app).deep_search_page = page.as_ptr().cast();
        app_emit(app, APP_EVENT_CHROME_CHANGED);
    }
}

/// The page of the workspace left (or None): taken out of the preview
/// notebook with its tab; in the editor panel or a terminal pane, it
/// already left with them (editor_detach_tabs())
fn detach_page(app: *mut AppData) -> Option<gtk4::Widget> {
    let page = app_page(app)?;
    app_notebook(app)?;
    if let Some(root) = page.root() {
        if root.focus().is_some_and(|f| f.is_ancestor(&page)) {
            root.set_focus(None::<&gtk4::Widget>);
        }
    }
    let nb = deep_search_page_notebook(&page);
    // SAFETY: the application's data
    unsafe { (*app).deep_search_page = null_mut() };
    if let Some(nb) = nb.filter(|nb| is_preview(app, nb)) {
        nb.remove_page(nb.page_num(&page));
    }
    // SAFETY: the application's data
    unsafe { app_emit(app, APP_EVENT_CHROME_CHANGED) };
    Some(page)
}

pub(crate) fn small_label(css: &str) -> gtk4::Label {
    let l = gtk4::Label::new(None);
    l.set_xalign(0.0);
    l.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    l.add_css_class(css);
    l
}

fn header_button(bar: &gtk4::Box, icon: &CStr, tooltip: &CStr, text: Option<&CStr>, tab: &Weak<DeepSearchTab>,
                 handler: fn(&DeepSearchTab)) -> gtk4::Button {
    let b = icon_button(icon, Some(tooltip));
    if text.is_some() {
        icon_button_content(&b, icon, text);
    }
    let tab = tab.clone();
    b.connect_clicked(move |_| {
        if let Some(dt) = tab.upgrade() {
            handler(&dt);
        }
    });
    bar.append(&b);
    b
}

/// An icon_label_new() widget
fn icon_label(icon: &CStr, text: &CStr) -> gtk4::Widget {
    // SAFETY: C strings; the new widget, floating, taken here
    unsafe { from_glib_none(icon_label_new(icon.as_ptr(), text.as_ptr())) }
}

fn ensure_page(app: *mut AppData) -> Option<Rc<DeepSearchTab>> {
    if let Some(dt) = tab_state(app) {
        return Some(dt);
    }
    app_notebook(app)?;
    ensure_css();
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    page.add_css_class("deep-search");
    page.set_hexpand(true);
    page.set_vexpand(true);
    let page_w: gtk4::Widget = page.clone().upcast();

    let dt = Rc::new_cyclic(|tab: &Weak<DeepSearchTab>| {
        // Header: title, buttons
        let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        bar.add_css_class("ds-header");
        let title = icon_label(c"edit-find", &tr("Deep Search"));
        // Cut in a narrow panel rather than widen it
        if let Some(text) = title.last_child().and_downcast::<gtk4::Label>() {
            text.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        }
        title.set_hexpand(true);
        title.set_halign(gtk4::Align::Start);
        bar.append(&title);
        header_button(&bar, c"edit-clear", &tr("Reset the Criteria and the Results"), Some(&tr("Reset")), tab,
                      reset_search);
        let search = header_button(&bar, c"edit-find", &tr("Search (Enter / F5)"),
                                   Some(ctr_static_cstr("action", "Search")), tab, start_search);
        let stop = header_button(&bar, c"process-stop", &tr("Stop the Search (Escape)"), Some(&tr("Stop")), tab,
                                 stop_search);
        header_button(&bar, c"bookmark-new", &tr("Save Search as Bookmark…"), None, tab, |dt| {
            // SAFETY: the application's data, alive as long as its pages
            unsafe { app_emit(dt.app, APP_EVENT_SAVE_SEARCH_BOOKMARK) }
        });
        let beside = header_button(&bar, c"view-dual", &tr("Show the Preview on the Right"), None, tab,
                                   on_beside_clicked);
        header_button(&bar, c"window-close", &tr("Close Deep Search"), None, tab, |dt| close_page(dt.app));
        page.append(&bar);

        let form = build_form(app, &page, tab);

        let status = small_label("ds-status");
        status.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        status.add_css_class("ds-num");
        page.append(&status);
        let current = small_label("ds-current");
        page.append(&current);

        let (t1, t2) = (tab.clone(), tab.clone());
        let handlers = Handlers {
            reveal: Box::new(move |path| on_reveal(app, path)),
            open: Box::new(move |path, line, column| on_open(app, path, line, column)),
            preview: Box::new(move |path, line, asked| {
                if let Some(dt) = t1.upgrade() {
                    dt.preview.result(path, line, asked);
                }
            }),
        };
        // SAFETY: the application's data, alive as long as its pages
        let list = unsafe { deep_search_list_new(app, handlers) };
        // SAFETY: as above
        let preview = unsafe { DeepSearchPreview::new(app, &page_w, &list) };
        let charts = deep_search_charts_new(move |range| {
            if let Some(dt) = t2.upgrade() {
                on_charts_changed(&dt, range);
            }
        });
        // The results over their charts, which keep their height (dragged to
        // nothing when not wanted): again when they go side by side or one
        // over the other, whatever the pane was dragged to
        let t = tab.clone();
        charts.on_layout(move |_side_by_side| {
            if let Some(dt) = t.upgrade() {
                charts_natural_height(&dt);
            }
        });
        let split = gtk4::Paned::new(gtk4::Orientation::Vertical);
        // SAFETY: a live paned
        unsafe { paned_use_thin_handle(split.upcast_ref::<gtk4::Widget>().as_ptr().cast()) };
        split.set_vexpand(true);
        split.set_start_child(Some(&list.widget()));
        split.set_resize_start_child(true);
        split.set_shrink_start_child(false);
        split.set_end_child(Some(&charts.widget()));
        split.set_resize_end_child(false);
        split.set_shrink_end_child(true);
        // The first time the list and the charts have a height
        let t = tab.clone();
        split.connect_max_position_notify(move |split| {
            let Some(dt) = t.upgrade() else { return };
            if dt.split_set.get() || split.max_position() < 100 {
                return;
            }
            dt.split_set.set(true);
            charts_natural_height(&dt);
        });
        page.append(&split);

        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let t = tab.clone();
        keys.connect_key_pressed(move |_, keyval, _, state| match t.upgrade() {
            Some(dt) => on_page_key(&dt, keyval, state),
            None => glib::Propagation::Proceed,
        });
        page.add_controller(keys);

        let label = icon_label(c"edit-find", &tr("Deep Search"));
        let mclick = gtk4::GestureClick::new();
        mclick.set_button(gtk4::gdk::BUTTON_MIDDLE);
        mclick.connect_released(move |gesture, _, _, _| {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            close_page(app);
        });
        label.add_controller(mclick);
        // The tab menu, as for an editor tab: save as bookmark, move, close
        let rclick = gtk4::GestureClick::new();
        rclick.set_button(gtk4::gdk::BUTTON_SECONDARY);
        let t = tab.clone();
        rclick.connect_pressed(move |gesture, _, _, _| {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            let Some(dt) = t.upgrade() else { return };
            let Some(page) = dt.page() else { return };
            // SAFETY: the application's data; live widgets; C strings
            unsafe {
                editor_page_show_context_menu_extra(app, page.as_ptr().cast(), dt.label.as_ptr().cast(),
                                                    Some(on_menu_close), app.cast(),
                                                    tr("Save as Bookmark…").as_ptr(), Some(on_menu_bookmark));
            }
        });
        label.add_controller(rclick);

        DeepSearchTab {
            app,
            page: page_w.downgrade(),
            label,
            form,
            search,
            stop,
            beside,
            status,
            current,
            list,
            charts,
            split,
            split_set: Cell::new(false),
            status_text: RefCell::new(Vec::new()),
            ranged: Cell::new(false),
            running: RefCell::new(None),
            cancel: RefCell::new(None),
            timer: RefCell::new(None),
            started: Cell::new(0),
            preview,
        }
    });
    set_status(&dt, Some(ready_text()));
    // SAFETY: PAGE_KEY holds only an Rc<DeepSearchTab> (page_state())
    unsafe { page.set_data(PAGE_KEY, dt.clone()) };
    // The button only in the preview notebook (beside it, the preview already shows)
    let weak = Rc::downgrade(&dt);
    page.connect_map(move |page| {
        if let Some(dt) = weak.upgrade() {
            let preview = deep_search_page_notebook(page.upcast_ref()).is_some_and(|nb| is_preview(dt.app, &nb));
            dt.beside.set_visible(preview);
        }
    });
    page_set_movable(&page_w);
    // SAFETY: a live page; a C string
    unsafe { editor_page_set_layout_key(page_w.as_ptr().cast(), c"deep-search".as_ptr()) };
    sync_buttons(&dt);
    insert_page(app, &dt, &page_w);
    Some(dt)
}

/// Show the notebook page of the tab, and the preview panel holding it
fn show_page(app: *mut AppData, dt: &DeepSearchTab) -> bool {
    let Some(page) = dt.page() else { return false };
    let Some(nb) = deep_search_page_notebook(&page) else { return false };
    // The preview panel holding the tab shows when hidden
    if is_preview(app, &nb) {
        // SAFETY: the application's data
        unsafe { deep_search_show_preview_panel(app) };
    }
    nb.set_current_page(nb.page_num(&page));
    true
}

/// Show the tab with path (a folder) as the folder to search, opened when
/// needed; the focus goes to the name field. Nothing is searched yet.
///
/// # Safety
/// `app` NULL or the application, `path` NULL or a C string.
pub unsafe extern "C" fn deep_search_tab_show(app: *mut AppData, path: *const c_char) {
    if app.is_null() || path.is_null() {
        return;
    }
    let Some(dt) = ensure_page(app) else { return };
    // machine:path, not the local folder it is seen at
    let shown = crate::glib::take(remote_path_display(app, path)).unwrap_or_default();
    set_entry(&dt.form.folder, &shown);
    if show_page(app, &dt) {
        dt.form.name.grab_focus();
    }
}

/// Read and validate the criteria of the open Deep Search tab into out
pub fn deep_search_tab_read_saved(app: *mut AppData) -> Option<SavedDeepSearch> {
    let dt = tab_state(app)?;
    let f = &dt.form;
    clear_errors(f);
    let mut q = DeepQuery::default();
    let ok = read_form(f, &mut q);
    drop(q);
    if !ok {
        return None;
    }
    let mut out = SavedDeepSearch::default();
    let o = &mut out;
    o.folder = folder_path(dt.app, f).map(|p| crate::glib::cstring(&p));
    o.use_current_folder = o.folder.is_none();
    o.name = dup_nonempty(&field_text(&f.name), false);
    o.family = (f.family.selected() as c_int).wrapping_sub(1);
    if o.family < 0 {
        o.extensions = dup_nonempty(&field_text(&f.extensions), true);
    }
    o.content = dup_nonempty(&field_text(&f.content), false);
    o.content_opts.match_case = f.option_on(OPT_CASE).into();
    o.content_opts.whole_word = f.option_on(OPT_WORD).into();
    o.content_opts.regex = f.option_on(OPT_REGEX).into();
    o.content_opts.fuzzy = (o.content_opts.regex == FALSE && f.option_on(OPT_FUZZY)).into();
    o.kind = f.kind.selected() as c_int;
    o.min_size = dup_nonempty(&field_text(&f.min_size), true);
    o.max_size = dup_nonempty(&field_text(&f.max_size), true);
    o.after = dup_nonempty(&field_text(&f.after), true);
    o.before = dup_nonempty(&field_text(&f.before), true);
    o.exclude = dup_nonempty(&field_text(&f.exclude), true);
    o.depth = dup_nonempty(&field_text(&f.depth), true);
    o.hidden = f.hidden.is_active();
    o.one_filesystem = f.one_fs.is_active();
    Some(out)
}

/// Show the tab, fill the form from saved and start the search
///
/// # Safety
/// `app` NULL or the application.
pub unsafe fn deep_search_tab_run_saved(app: *mut AppData, saved: &SavedDeepSearch) {
    if app.is_null() {
        return;
    }
    let Some(dt) = ensure_page(app) else { return };
    let s = saved;
    clear_results(&dt);
    let folder: Vec<u8> = if let Some(f) = s.folder.as_deref().filter(|f| !s.use_current_folder && !f.is_empty()) {
        f.to_bytes().to_vec()
    } else {
        crate::glib::cstr((*app).base_dir).unwrap_or(b"").to_vec()
    };
    set_entry(&dt.form.folder, &folder);
    apply_form(&dt.form, s);
    show_page(app, &dt);
    start_search(&dt);
}

/// The explorer's folder may have changed: show the button that puts it in
/// the folder field when they differ
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn deep_search_tab_sync_folder(app: *mut AppData) {
    if let Some(dt) = tab_state(app) {
        sync_use_current(dt.app, &dt.form);
    }
}

/// Close the tab if it is the current page of the preview notebook
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn deep_search_tab_close_shown(app: *mut AppData) -> crate::glib::Gboolean {
    let (Some(page), Some(nb)) = (app_page(app), app_notebook(app)) else { return FALSE };
    let focus = wrap((*app).window.cast()).and_then(|w| w.downcast::<gtk4::Window>().ok()).and_then(|w| GtkWindowExt::focus(&w));
    let focused = focus.is_some_and(|f| f == page || f.is_ancestor(&page));
    if !focused && nb.current_page() != nb.page_num(&page) {
        return FALSE;
    }
    if !page.is_mapped() {
        return FALSE;
    }
    drop(page);
    close_page(app);
    crate::glib::TRUE
}

/// Workspace switch: the tab of the workspace left is put aside
///
/// # Safety
/// `app` NULL or the application, `ws` NULL or a workspace.
pub unsafe extern "C" fn deep_search_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let Some(page) = detach_page(app) else { return };
    if !(*ws).deep_search_page.is_null() {
        drop(from_glib_full::<_, gtk4::Widget>((*ws).deep_search_page)); // the ref the workspace held
    }
    (*ws).deep_search_page = page.into_glib_ptr(); // an owned ref
}

/// Workspace switch: the tab of the workspace shown comes back
///
/// # Safety
/// `app` NULL or the application, `ws` NULL or a workspace.
pub unsafe extern "C" fn deep_search_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).deep_search_page.is_null() {
        return;
    }
    let page: gtk4::Widget = from_glib_full((*ws).deep_search_page); // the ref the workspace held
    (*ws).deep_search_page = null_mut();
    if let Some(dt) = page_state(&page) {
        if app_notebook(app).is_some() && (*app).deep_search_page.is_null() {
            if deep_search_page_notebook(&page).is_some() {
                // Back with the editor panel or the terminal panes
                (*app).deep_search_page = page.as_ptr().cast();
                app_emit(app, APP_EVENT_CHROME_CHANGED);
            } else {
                insert_page(app, &dt, &page);
            }
        }
    }
}

/// A workspace is removed: its tab goes
///
/// # Safety
/// `app` NULL or the application, `ws` NULL or a workspace.
pub unsafe extern "C" fn deep_search_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let (cur, n) = ((*app).current_ws, (*app).num_workspaces);
    if cur >= 0 && cur < n && ws == addr_of_mut!((*app).workspaces).cast::<VirtualLayout>().add(cur as usize) {
        if let Some(page) = detach_page(app) {
            if let Some(dt) = page_state(&page) {
                stop_search(&dt);
            }
            remove_page(app, &page); // still in the editor panel shown
        }
    }
    if !(*ws).deep_search_page.is_null() {
        let page: gtk4::Widget = from_glib_full((*ws).deep_search_page); // the ref the workspace held
        (*ws).deep_search_page = null_mut();
        if let Some(dt) = page_state(&page) {
            stop_search(&dt);
        }
    }
}

/// The tab, opened with the current folder when closed, not shown nor
/// focused; NULL without a preview
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn deep_search_tab_open(app: *mut AppData) -> *mut Widget {
    if app.is_null() {
        return null_mut();
    }
    let fresh = (*app).deep_search_page.is_null();
    let Some(dt) = ensure_page(app) else { return null_mut() };
    if fresh {
        if let Some(base) = crate::glib::cstr((*app).base_dir) {
            set_entry(&dt.form.folder, base);
        }
    }
    dt.page().map_or(null_mut(), |p| p.as_ptr().cast()) // held by its notebook
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn deep_search_tab_close(app: *mut AppData) {
    close_page(app);
}
