//! The Deep Search tab (search/deep_search_tab.rs): the search run in a
//! worker thread and its progress, the results and their charts, the page
//! in the preview notebook (or moved like an editor tab), the workspaces.
//! The form (its fields, reading and filling them, the keys) is in
//! deep_search_tab_form.rs.

#![forbid(unsafe_code)]

use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_types::{App, VirtualLayout};
use crate::core::remote_path;
use crate::core::vfs::vfs_file_test;
use crate::editor::editor::editor_goto;
use crate::editor::editor_defs::EditorMoveDirection;
use crate::editor::editor_notebooks::{move_page_direction, page_set_layout_key, page_set_movable, take_out_page};
use crate::editor::editor_swap::{editor_swap_active, editor_swap_preview_side, editor_swap_toggle};
use crate::editor::editor_tab_menu::editor_page_show_context_menu_extra;
use crate::explorer::file_list_nav::reveal_path_in_tree;
use crate::gettext::{ctr_static, ntr, tr};
use crate::glib::{printf_f, printf_s, printf_strs, printf_u};
use crate::search::deep_query::DeepQuery;
use crate::search::deep_query::EntryFilter;
use crate::search::deep_search::SearchEnd;
use crate::search::deep_search::DEEP_SEARCH_MAX_HITS;
use crate::search::deep_search::{DeepSearch, DeepSearchProgress};
use crate::search::deep_search_charts::{DeepSearchCharts, DeepSearchRange};
use crate::search::deep_search_list::{DeepSearchList, Handlers};
use crate::search::deep_search_preview::{
    deep_search_page_notebook, deep_search_show_preview_panel, DeepSearchPreview,
};
use crate::search::deep_search_store::SavedDeepSearch;
use crate::search::deep_search_tab_form::{
    base_dir, build_form, dup_nonempty, field_text, folder_path, set_entry, sync_use_current, Form, OPT_CASE,
    OPT_FUZZY, OPT_REGEX, OPT_WORD,
};
use crate::theme::icons::{icon_button, icon_button_content};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route;
use crate::widgets::panels::use_thin_handle;
use gtk4::gio;
use gtk4::glib::{self, ControlFlow, SourceId};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

const PAGE_KEY: &str = "lookin-deep-search-tab";
/// results and counters shown again while the search runs
const TICK_MS: u64 = 200;
/// G_FILE_TEST_IS_DIR
const FILE_TEST_IS_DIR: i32 = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as i32;

/// The state of the Deep Search page, kept on the page (it goes with it)
pub(crate) struct DeepSearchTab {
    pub(crate) app: App,
    page: glib::WeakRef<gtk4::Widget>, // the notebook page (app.pages.deep_search)
    label: gtk4::Widget,               // tab label (kept while the page is detached)
    pub(crate) form: Form,
    search: gtk4::Button, // buttons
    stop: gtk4::Button,
    beside: gtk4::Button, // in the preview notebook: the preview to the right

    status: gtk4::Label,  // counters, then the summary
    current: gtk4::Label, // folder being read
    list: DeepSearchList,
    charts: DeepSearchCharts,      // under the list
    split: gtk4::Paned,            // of the list and the charts
    split_set: Cell<bool>,         // its first position given
    status_text: RefCell<Vec<u8>>, // the status without the rows listed
    ranged: Cell<bool>,            // the charts limit the rows listed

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

/// Whether nb is the preview notebook
fn is_preview(app: App, nb: &gtk4::Notebook) -> bool {
    app.frame.notebook.get().as_ref() == Some(nb)
}

fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    theme_add_css_str(
        ".deep-search { background-color: @bg_view; }\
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
    crate::gtk_glue::rust_data::<_, DeepSearchTab>(page, PAGE_KEY)
}

fn tab_state(app: App) -> Option<Rc<DeepSearchTab>> {
    app.pages.deep_search.get().and_then(|p| page_state(&p))
}

/// app.pages.deep_search set to page (None: no page)
fn set_app_page(app: App, page: Option<&gtk4::Widget>) {
    // the page is held by its notebook while it is the application's
    app.pages.deep_search.set(page.as_ref().map(|p| p.upcast_ref()));
}

/// The page set aside in ws (its reference, taken), or None
fn ws_take(ws: &VirtualLayout) -> Option<gtk4::Widget> {
    ws.deep_search_page.take()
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
fn with_count(fmt: &str, n: u64) -> Vec<u8> {
    printf_s(fmt, n.to_string().as_bytes())
}

impl DeepSearchProgress {
    /// "87 found · 56789 entries in 1234 folders · 120 MB read"
    fn counters_text(&self, content: bool) -> Vec<u8> {
        // TRANSLATORS: %s is a number of entries found
        let found = with_count(&ntr("%s found", "%s found", self.found), self.found);
        // TRANSLATORS: %s is a number of files and folders tested
        let entries = with_count(&ntr("%s entry", "%s entries", self.entries), self.entries);
        // TRANSLATORS: %s is a number of folders read
        let dirs = with_count(&ntr("%s folder", "%s folders", self.dirs), self.dirs);
        // TRANSLATORS: entries found · entries tested in folders read
        let mut s = printf_strs(&tr("%1$s · %2$s in %3$s"), &[&found, &entries, &dirs]);
        if content {
            let size = crate::glib::format_size(self.bytes);
            s.extend_from_slice(" · ".as_bytes());
            // TRANSLATORS: %s is a size, as "120 MB"
            s.extend_from_slice(&printf_s(&tr("%s read"), &size));
        }
        if self.unreadable > 0 {
            // TRANSLATORS: %s is a number of files or folders that could not be read
            let n = with_count(&ntr("%s unreadable", "%s unreadable", self.unreadable), self.unreadable);
            s.extend_from_slice(" · ".as_bytes());
            s.extend_from_slice(&n);
        }
        if content && self.binary > 0 {
            // TRANSLATORS: %s is a number of files
            let n = with_count(&ntr("%s binary file skipped", "%s binary files skipped", self.binary), self.binary);
            s.extend_from_slice(" · ".as_bytes());
            s.extend_from_slice(&n);
        }
        s
    }
}

impl DeepSearchTab {
    /// The status: text (None: the one kept), then the rows listed when the
    /// charts limit them
    fn set_status(&self, text: Option<Vec<u8>>) {
        if let Some(t) = text {
            *self.status_text.borrow_mut() = t;
        }
        let mut full = self.status_text.borrow().clone();
        if self.ranged.get() {
            let shown = self.results().shown();
            // TRANSLATORS: %s is a number of results, those of the bars chosen in the charts
            let listed = with_count(&ntr("%s listed", "%s listed", shown as u64), shown as u64);
            full.extend_from_slice(" · ".as_bytes());
            full.extend_from_slice(&listed);
        }
        self.status.set_text(&String::from_utf8_lossy(crate::glib::until_nul(&full)));
    }

    fn sync_buttons(&self) {
        let running = self.is_running();
        self.stop.set_visible(running);
        self.search.set_visible(!running);
    }

    /// The results found since the last time, and the counters
    fn show_progress(&self, search: Option<&DeepSearch>, done: bool) {
        let (hits, p) = match search {
            Some(s) => s.take(),
            None => (Vec::new(), DeepSearchProgress::default()),
        };
        if !hits.is_empty() {
            self.charts.add(&hits);
            self.results().add(hits);
        }
        self.charts.refresh();
        let content = !self.form.content.text().is_empty();
        let mut s = p.counters_text(content);
        let time = format_duration(glib::monotonic_time() - self.started.get());
        s.extend_from_slice(" · ".as_bytes());
        s.extend_from_slice(&time);
        match if done { p.state } else { SearchEnd::Running } {
            SearchEnd::Stopped => {
                s.extend_from_slice(" · ".as_bytes());
                s.extend_from_slice(tr("stopped before the end").as_bytes());
            }
            SearchEnd::Full => {
                s.extend_from_slice(" · ".as_bytes());
                // TRANSLATORS: %u is the most results kept
                s.extend_from_slice(&printf_u(&tr("stopped at %u results"), &[DEEP_SEARCH_MAX_HITS]));
            }
            SearchEnd::NoFolder => s = tr("The folder cannot be read").as_bytes().to_vec(),
            _ => {}
        }
        self.set_status(Some(s));
        let cur: &[u8] = if done { b"" } else { p.current.as_deref().unwrap_or(b"") };
        set_label(&self.current, cur);
        self.current.set_visible(!done);
    }
}

/// The search is over (its worker returned): the last results
fn on_search_done(page: &gtk4::Widget, search: &Arc<DeepSearch>) {
    let Some(dt) = page_state(page) else { return };
    if !dt.running().is_some_and(|r| Arc::ptr_eq(&r, search)) {
        return; // replaced or closed
    }
    *dt.running.borrow_mut() = None;
    dt.remove_timer();
    dt.show_progress(Some(search), true);
    dt.sync_buttons();
}

impl DeepSearchTab {
    pub(crate) fn stop_search(&self) {
        if self.is_running() {
            let cancel = self.cancel.borrow().clone();
            if let Some(cancel) = cancel {
                cancel.cancel();
            }
        }
    }

    /// Search with the criteria of the form, from the start
    pub(crate) fn start_search(&self) {
        let f = &self.form;
        f.clear_errors();
        let Some(root) = folder_path(self.app, f) else {
            f.show_error(Some(f.folder.upcast_ref()), Some(tr("Type the folder to search").as_bytes().to_vec()));
            return;
        };
        if !vfs_file_test(&root, FILE_TEST_IS_DIR) {
            // over SFTP for a remote machine's folder
            let shown = remote_path::display(self.app, &root);
            // TRANSLATORS: %s is a folder path
            f.show_error(Some(f.folder.upcast_ref()), Some(printf_s(&tr("No such folder: %s"), &shown)));
            return;
        }
        let mut q = DeepQuery::default();
        if !f.read_form(&mut q) {
            return;
        }
        let Some(page) = self.page() else { return };
        let old = self.cancel.replace(Some(gio::Cancellable::new()));
        if let Some(old) = old {
            old.cancel();
        }
        let search = DeepSearch::new(&root, &q).map(Arc::new);
        self.results().reset(search.as_ref().map(|s| s.root()), q.content.is_some());
        self.charts.reset();
        self.ranged.set(false);
        drop(q);
        *self.running.borrow_mut() = search.clone();
        self.started.set(glib::monotonic_time());
        let cancel = self.cancel.borrow().clone();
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
                        dt.show_progress(None, true);
                        dt.sync_buttons();
                    }
                }
            }
        });
        self.set_status(Some(tr("Searching…").as_bytes().to_vec()));
        self.current.set_visible(true);
        if self.timer.borrow().is_none() {
            let weak = self.weak();
            let id = glib::timeout_add_local(Duration::from_millis(TICK_MS), move || {
                let Some(dt) = weak.upgrade() else { return ControlFlow::Break };
                let Some(running) = dt.running() else {
                    *dt.timer.borrow_mut() = None;
                    return ControlFlow::Break;
                };
                dt.show_progress(Some(&running), false);
                ControlFlow::Continue
            });
            *self.timer.borrow_mut() = Some(id);
        }
        self.sync_buttons();
    }

    /// A weak handle on the tab of the page
    fn weak(&self) -> Weak<DeepSearchTab> {
        self.page().and_then(|p| page_state(&p)).map_or_else(Weak::new, |rc| Rc::downgrade(&rc))
    }
}

// Results

fn on_reveal(app: App, path: &[u8]) {
    reveal_path_in_tree(app, path);
    if let Some(tree) = app.explorer.tree_view.get() {
        tree.grab_focus();
    }
}

fn on_open(app: App, path: &[u8], line: i32, column: i32) {
    if editor_goto(app, path, line, column).is_none() {
        on_reveal(app, path);
    }
}

impl DeepSearchTab {
    /// The bars chosen in the charts: the rows listed
    fn on_charts_changed(&self, range: Option<&DeepSearchRange>) {
        self.ranged.set(range.is_some());
        self.results().set_range(range);
        self.set_status(None);
    }

    /// The charts at their natural height (twice as much one over the other)
    fn charts_height(&self) {
        let width = self.split.width();
        if width <= 0 {
            return;
        }
        let natural = self.charts.widget().measure(gtk4::Orientation::Vertical, width).1;
        let max = self.split.max_position();
        self.split.set_position((max - natural).max(0));
    }
}

// Buttons and keys

fn ready_text() -> Vec<u8> {
    tr("Fill in the criteria, then press Enter").as_bytes().to_vec()
}

impl DeepSearchTab {
    /// Stop any running search and clear the previous results
    fn clear_results(&self) {
        self.stop_search();
        *self.running.borrow_mut() = None;
        self.remove_timer();
        self.sync_buttons();
        self.form.clear_errors();
        self.results().reset(None, false);
        self.charts.reset();
        self.ranged.set(false);
        self.set_status(Some(ready_text()));
        set_label(&self.current, b"");
    }

    /// Every criterion back to its default (the folder stays), no result
    fn reset_search(&self) {
        self.clear_results();
        self.form.apply_form(&SavedDeepSearch::default());
        self.form.name.grab_focus();
    }
}

// The page

/// Take the page out of the notebook holding it: the preview notebook, or
/// a notebook of the editor panel (left empty, it goes)
fn remove_page(app: App, page: &gtk4::Widget) {
    let Some(nb) = deep_search_page_notebook(page) else { return };
    if is_preview(app, &nb) {
        nb.remove_page(nb.page_num(page));
    } else {
        take_out_page(app, page);
    }
}

/// Close the Deep Search page
pub fn deep_search_tab_close(app: App) {
    let Some(closed) = app.pages.deep_search.get() else { return };
    if app.frame.notebook.get().is_none() {
        return;
    }
    if let Some(dt) = page_state(&closed) {
        dt.stop_search();
        dt.preview.cancel();
    }
    let focus_back = focus_route::return_target(app, &closed);
    set_app_page(app, None);
    remove_page(app, &closed); // closed is kept alive here
    focus_route::return_focus(app, focus_back, &closed);
    drop(closed); // frees the state, once a search still running is done
    app_emit(app, AppEvent::ChromeChanged);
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

impl DeepSearchTab {
    /// Out of the preview notebook into the editor panel, put left of the
    /// preview: the results on the left, the result selected previewed on the
    /// right
    fn on_beside_clicked(&self) {
        let app = self.app;
        let Some(page) = self.page() else { return };
        if !deep_search_page_notebook(&page).is_some_and(|nb| is_preview(app, &nb)) {
            return;
        }
        let away = if editor_swap_preview_side(app) == EditorMoveDirection::Left {
            EditorMoveDirection::Right
        } else {
            EditorMoveDirection::Left
        };
        if !move_page_direction(app, &page, away) {
            return;
        }
        if !editor_swap_active(app) {
            editor_swap_toggle(app);
        }
        glib::idle_add_local_once(move || focus_after_move(&page));
    }
}

/// The tab menu's Save as Bookmark…
fn on_menu_bookmark(app: App) {
    glib::idle_add_local_once(move || app_emit(app, AppEvent::SaveSearchBookmark));
}

/// Put the page in the preview notebook: after the result pages and the
/// tool tabs, else at the end; it moves from there like an editor tab
fn insert_page(app: App, dt: &DeepSearchTab, page: &gtk4::Widget) {
    let Some(nb) = app.frame.notebook.get() else { return };
    let a = app;
    let after_pages =
        [a.pages.refs.get(), a.pages.search.get(), a.pages.help.get(), a.pages.sysmon.get(), a.pages.disk_usage.get()];
    let after = after_pages.iter().flatten().filter_map(|p| nb.page_num(p)).max();
    nb.insert_page(page, Some(&dt.label), after.map(|a| a + 1));
    nb.set_tab_reorderable(page, true);
    nb.set_tab_detachable(page, true);
    set_app_page(app, Some(page));
    app_emit(app, AppEvent::ChromeChanged);
}

/// The page of the workspace left (or None): taken out of the preview
/// notebook with its tab; in the editor panel or a terminal pane, it
/// already left with them (detach_tabs())
fn detach_page(app: App) -> Option<gtk4::Widget> {
    let page = app.pages.deep_search.get()?;
    app.frame.notebook.get()?;
    if let Some(root) = page.root() {
        if root.focus().is_some_and(|f| f.is_ancestor(&page)) {
            root.set_focus(None::<&gtk4::Widget>);
        }
    }
    let nb = deep_search_page_notebook(&page);
    set_app_page(app, None);
    if let Some(nb) = nb.filter(|nb| is_preview(app, nb)) {
        nb.remove_page(nb.page_num(&page));
    }
    app_emit(app, AppEvent::ChromeChanged);
    Some(page)
}

pub(crate) fn small_label(css: &str) -> gtk4::Label {
    let l = gtk4::Label::new(None);
    l.set_xalign(0.0);
    l.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    l.add_css_class(css);
    l
}

fn header_button(
    bar: &gtk4::Box,
    icon: &str,
    tooltip: &str,
    text: Option<&str>,
    tab: &Weak<DeepSearchTab>,
    handler: fn(&DeepSearchTab),
) -> gtk4::Button {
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

/// An icon + text widget
fn icon_label(icon: &str, text: &str) -> gtk4::Widget {
    crate::theme::icons::icon_label(icon, Some(text)).upcast()
}

/// The title and the buttons at the top: the row, then Search, Stop and the
/// preview beside
fn header_new(tab: &Weak<DeepSearchTab>) -> (gtk4::Box, [gtk4::Button; 3]) {
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    bar.add_css_class("ds-header");
    let title = icon_label("edit-find", &tr("Deep Search"));
    // Cut in a narrow panel rather than widen it
    if let Some(text) = title.last_child().and_downcast::<gtk4::Label>() {
        text.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    }
    title.set_hexpand(true);
    title.set_halign(gtk4::Align::Start);
    bar.append(&title);
    header_button(
        &bar,
        "edit-clear",
        &tr("Reset the Criteria and the Results"),
        Some(&tr("Reset")),
        tab,
        DeepSearchTab::reset_search,
    );
    let search = header_button(
        &bar,
        "edit-find",
        &tr("Search (Enter / F5)"),
        Some(ctr_static("action", "Search")),
        tab,
        DeepSearchTab::start_search,
    );
    let stop = header_button(
        &bar,
        "process-stop",
        &tr("Stop the Search (Escape)"),
        Some(&tr("Stop")),
        tab,
        DeepSearchTab::stop_search,
    );
    header_button(&bar, "bookmark-new", &tr("Save Search as Bookmark…"), None, tab, |dt| {
        app_emit(dt.app, AppEvent::SaveSearchBookmark)
    });
    let beside = header_button(
        &bar,
        "view-dual",
        &tr("Show the Preview on the Right"),
        None,
        tab,
        DeepSearchTab::on_beside_clicked,
    );
    header_button(&bar, "window-close", &tr("Close Deep Search"), None, tab, |dt| deep_search_tab_close(dt.app));
    (bar, [search, stop, beside])
}

/// The label of the tab: a middle click closes it, a right click opens its menu
fn label_new(app: App, tab: &Weak<DeepSearchTab>) -> gtk4::Widget {
    let label = icon_label("edit-find", &tr("Deep Search"));
    let mclick = gtk4::GestureClick::new();
    mclick.set_button(gtk4::gdk::BUTTON_MIDDLE);
    mclick.connect_released(move |gesture, _, _, _| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        deep_search_tab_close(app);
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
        editor_page_show_context_menu_extra(
            app,
            &page,
            dt.label.upcast_ref(),
            Some(Rc::new(move |_| deep_search_tab_close(app))),
            &tr("Save as Bookmark…"),
            Rc::new(move |_| on_menu_bookmark(app)),
        );
    });
    label.add_controller(rclick);
    label
}

fn ensure_page(app: App) -> Option<Rc<DeepSearchTab>> {
    if let Some(dt) = tab_state(app) {
        return Some(dt);
    }
    app.frame.notebook.get()?;
    ensure_css();
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    page.add_css_class("deep-search");
    page.set_hexpand(true);
    page.set_vexpand(true);
    let page_w: gtk4::Widget = page.clone().upcast();

    let dt = Rc::new_cyclic(|tab: &Weak<DeepSearchTab>| {
        let (bar, [search, stop, beside]) = header_new(tab);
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
        let list = DeepSearchList::new(app, handlers);
        let preview = DeepSearchPreview::new(app, &page_w, &list);
        let charts = DeepSearchCharts::new(move |range| {
            if let Some(dt) = t2.upgrade() {
                dt.on_charts_changed(range);
            }
        });
        // The results over their charts, which keep their height (dragged to
        // nothing when not wanted): again when they go side by side or one
        // over the other, whatever the pane was dragged to
        let t = tab.clone();
        charts.on_layout(move |_side_by_side| {
            if let Some(dt) = t.upgrade() {
                dt.charts_height();
            }
        });
        let split = gtk4::Paned::new(gtk4::Orientation::Vertical);
        use_thin_handle(&split);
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
            dt.charts_height();
        });
        page.append(&split);

        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let t = tab.clone();
        keys.connect_key_pressed(move |_, keyval, _, state| match t.upgrade() {
            Some(dt) => dt.on_page_key(keyval, state),
            None => glib::Propagation::Proceed,
        });
        page.add_controller(keys);

        let label = label_new(app, tab);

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
    dt.set_status(Some(ready_text()));
    crate::gtk_glue::set_rust_data(&page, PAGE_KEY, dt.clone());
    // The button only in the preview notebook (beside it, the preview already shows)
    let weak = Rc::downgrade(&dt);
    page.connect_map(move |page| {
        if let Some(dt) = weak.upgrade() {
            let preview = deep_search_page_notebook(page.upcast_ref()).is_some_and(|nb| is_preview(dt.app, &nb));
            dt.beside.set_visible(preview);
        }
    });
    page_set_movable(&page_w);
    page_set_layout_key(&page_w, "deep-search");
    dt.sync_buttons();
    insert_page(app, &dt, &page_w);
    Some(dt)
}

/// Show the notebook page of the tab, and the preview panel holding it
fn show_page(app: App, dt: &DeepSearchTab) -> bool {
    let Some(page) = dt.page() else { return false };
    let Some(nb) = deep_search_page_notebook(&page) else { return false };
    // The preview panel holding the tab shows when hidden
    if is_preview(app, &nb) {
        deep_search_show_preview_panel(app);
    }
    nb.set_current_page(nb.page_num(&page));
    true
}

/// Show the tab with path (a folder) as the folder to search, opened when
/// needed; the focus goes to the name field. Nothing is searched yet.
pub fn deep_search_tab_show(app: App, path: &[u8]) {
    let Some(dt) = ensure_page(app) else { return };
    // machine:path, not the local folder it is seen at
    let shown = remote_path::display(app, path);
    set_entry(&dt.form.folder, &shown);
    if show_page(app, &dt) {
        dt.form.name.grab_focus();
    }
}

/// Read and validate the criteria of the open Deep Search tab into out
pub fn deep_search_tab_read_saved(app: App) -> Option<SavedDeepSearch> {
    let dt = tab_state(app)?;
    let f = &dt.form;
    f.clear_errors();
    let mut q = DeepQuery::default();
    let ok = f.read_form(&mut q);
    drop(q);
    if !ok {
        return None;
    }
    let mut out = SavedDeepSearch::default();
    let o = &mut out;
    o.folder = folder_path(dt.app, f);
    o.use_current_folder = o.folder.is_none();
    o.name = dup_nonempty(&field_text(&f.name), false);
    o.family = f.family_chosen();
    if o.family.is_none() {
        o.extensions = dup_nonempty(&field_text(&f.extensions), true);
    }
    o.content = dup_nonempty(&field_text(&f.content), false);
    o.content_opts.match_case = f.option_on(OPT_CASE);
    o.content_opts.whole_word = f.option_on(OPT_WORD);
    o.content_opts.regex = f.option_on(OPT_REGEX);
    o.content_opts.fuzzy = !o.content_opts.regex && f.option_on(OPT_FUZZY);
    o.kind = EntryFilter::from_index(f.kind.selected());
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
pub fn deep_search_tab_run_saved(app: App, saved: &SavedDeepSearch) {
    let Some(dt) = ensure_page(app) else { return };
    let s = saved;
    dt.clear_results();
    let folder: Vec<u8> = if let Some(f) = s.folder.as_deref().filter(|f| !s.use_current_folder && !f.is_empty()) {
        f.to_vec()
    } else {
        base_dir(app).unwrap_or_default()
    };
    set_entry(&dt.form.folder, &folder);
    dt.form.apply_form(s);
    show_page(app, &dt);
    dt.start_search();
}

/// The explorer's folder may have changed: show the button that puts it in
/// the folder field when they differ
pub fn deep_search_tab_sync_folder(app: App) {
    if let Some(dt) = tab_state(app) {
        sync_use_current(dt.app, &dt.form);
    }
}

/// Close the tab if it is the current page of the preview notebook
pub fn deep_search_tab_close_shown(app: App) -> bool {
    let (Some(page), Some(nb)) = (app.pages.deep_search.get(), app.frame.notebook.get()) else { return false };
    let focus = app.frame.window.get().and_then(|w| GtkWindowExt::focus(&w));
    let focused = focus.is_some_and(|f| f == page || f.is_ancestor(&page));
    if !focused && nb.current_page() != nb.page_num(&page) {
        return false;
    }
    if !page.is_mapped() {
        return false;
    }
    drop(page);
    deep_search_tab_close(app);
    true
}

/// Workspace switch: the tab of the workspace left is put aside (`ws` NULL or
/// a workspace)
pub fn deep_search_tab_workspace_hidden(app: App, ws: &VirtualLayout) {
    let layout = ws;
    let Some(page) = detach_page(app) else { return };
    drop(ws_take(layout)); // the ref the workspace held
    layout.deep_search_page.set(Some(page)); // it keeps the reference
}

/// Workspace switch: the tab of the workspace shown comes back (as
/// deep_search_tab_workspace_hidden())
pub fn deep_search_tab_workspace_shown(app: App, ws: &VirtualLayout) {
    let layout = ws;
    let Some(page) = ws_take(layout) else { return }; // the ref the workspace held
    if let Some(dt) = page_state(&page) {
        if app.frame.notebook.get().is_some() && app.pages.deep_search.get().is_none() {
            if deep_search_page_notebook(&page).is_some() {
                // Back with the editor panel or the terminal panes
                set_app_page(app, Some(&page));
                app_emit(app, AppEvent::ChromeChanged);
            } else {
                insert_page(app, &dt, &page);
            }
        }
    }
}

/// A workspace is removed: its tab goes (as
/// deep_search_tab_workspace_hidden())
pub fn deep_search_tab_workspace_removed(app: App, ws: &VirtualLayout) {
    let layout = ws;
    let current = {
        app.workspaces.current.get() >= 0
            && app.workspaces.current.get() < app.workspaces.count.get()
            && std::ptr::eq(ws, &app.workspaces.layouts[app.workspaces.current.get() as usize])
    };
    if current {
        if let Some(page) = detach_page(app) {
            if let Some(dt) = page_state(&page) {
                dt.stop_search();
            }
            remove_page(app, &page); // still in the editor panel shown
        }
    }
    if let Some(page) = ws_take(layout) {
        // the ref the workspace held
        if let Some(dt) = page_state(&page) {
            dt.stop_search();
        }
    }
}

/// The tab, opened with the current folder when closed, not shown nor focused
/// (held by its notebook); None without a preview
pub fn deep_search_tab_open(app: App) -> Option<gtk4::Widget> {
    let fresh = app.pages.deep_search.get().is_none();
    let dt = ensure_page(app)?;
    if fresh {
        if let Some(base) = base_dir(app) {
            set_entry(&dt.form.folder, &base);
        }
    }
    dt.page()
}
