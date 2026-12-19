//! The Deep Search tab (search/deep_search_tab.rs): the search run in a
//! worker thread and its progress, the results and their charts, the page
//! in the preview notebook (or moved like an editor tab), the workspaces.
//! The form (its fields, reading and filling them, the keys) is in
//! deep_search_tab_form.rs.
//!
//! Written on the C API of GTK, as the C was.

use crate::editor::editor::editor_open_at;
use crate::core::app_events::{app_emit, APP_EVENT_CHROME_CHANGED};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::remote_path::remote_path_display;
use crate::core::vfs::vfs_file_test;
use crate::editor::editor_defs::{EDITOR_MOVE_LEFT, EDITOR_MOVE_RIGHT};
use crate::editor::editor_notebooks::{editor_move_page_direction, editor_page_set_layout_key, editor_page_set_movable,
                                      editor_remove_page};
use crate::editor::editor_swap::{editor_swap_active, editor_swap_preview_side, editor_swap_toggle};
use crate::editor::editor_tab_menu::editor_page_show_context_menu_extra;
use crate::explorer::file_list_nav::reveal_path_in_tree;
use crate::gettext::{ctr_static, ntr, tr};
use crate::glib::{cstr, printf_s, printf_u, Gboolean, FALSE, TRUE};
use crate::search::deep_query::DeepQuery;
use crate::search::deep_search::{DeepSearch, DeepSearchProgress};
use crate::search::deep_search_charts::{deep_search_charts_new, DeepSearchCharts, DeepSearchRange};
use crate::search::deep_search_list::{deep_search_list_new, DeepSearchList, Handlers};
use crate::search::deep_search_preview::{deep_search_page_notebook, deep_search_show_preview_panel, DeepSearchPreview};
use crate::search::deep_search_store::SavedDeepSearch;
use crate::search::deep_search_tab_form::{apply_form, build_form, clear_errors, dup_nonempty, field_text, folder_path, take_cstring,
                                          on_page_key, option_on, read_form, set_entry, show_error, OPT_CASE,
                                          OPT_COUNT, OPT_FUZZY, OPT_REGEX, OPT_WORD};
use crate::theme::icons::{icon_button_new, icon_button_set_content, icon_label_new};
use crate::theme::theme::theme_add_css;
use crate::widgets::focus_route::{focus_route_return, focus_route_return_target};
use crate::widgets::panels::paned_use_thin_handle;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr};
use std::ptr::{addr_of_mut, null, null_mut};
use crate::core::app_events::APP_EVENT_SAVE_SEARCH_BOOKMARK;

pub(crate) type Widget = gtk::GtkWidget;

pub(crate) const PAGE_KEY: &CStr = c"lookin-deep-search-tab";
/// results and counters shown again while the search runs
const TICK_MS: c_uint = 200;

use crate::search::deep_search::{DEEP_SEARCH_FULL, DEEP_SEARCH_MAX_HITS, DEEP_SEARCH_NO_FOLDER,
                                 DEEP_SEARCH_RUNNING, DEEP_SEARCH_STOPPED};
/// G_FILE_TEST_IS_DIR
const FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;
/// GDK_BUTTON_MIDDLE, GDK_BUTTON_SECONDARY
const BUTTON_MIDDLE: c_uint = gtk4::gdk::ffi::GDK_BUTTON_MIDDLE as c_uint;
const BUTTON_SECONDARY: c_uint = gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as c_uint;
/// GTK_EVENT_SEQUENCE_CLAIMED
const SEQUENCE_CLAIMED: gtk::GtkEventSequenceState = 1;

extern "C" {
    fn g_strdup_printf(format: *const c_char, ...) -> *mut c_char;
    fn g_object_get(object: *mut c_void, first_property_name: *const c_char, ...);
}

/// One search: it lives as long as its worker
struct SearchJob {
    search: *mut DeepSearch, // owned
}

pub(crate) struct DeepSearchTab {
    pub(crate) app: *mut AppData,
    pub(crate) page: *mut Widget,  // the notebook page (app->deep_search_page)
    pub(crate) label: *mut Widget, // tab label (owned ref: kept while the page is detached)

    // The form
    pub(crate) folder: *mut Widget,
    pub(crate) use_current: *mut Widget, // shown when the folder is not the explorer's
    pub(crate) name: *mut Widget,
    pub(crate) extensions: *mut Widget,
    pub(crate) family: *mut Widget, // GtkDropDown: any, then the FileFamily values
    pub(crate) content: *mut Widget,
    pub(crate) options: [*mut Widget; OPT_COUNT],
    pub(crate) kind: *mut Widget, // GtkDropDown: DeepKind
    pub(crate) min_size: *mut Widget,
    pub(crate) max_size: *mut Widget,
    pub(crate) after: *mut Widget,
    pub(crate) before: *mut Widget,
    pub(crate) exclude: *mut Widget,
    pub(crate) depth: *mut Widget,
    pub(crate) hidden: *mut Widget,
    pub(crate) one_fs: *mut Widget,
    pub(crate) search: *mut Widget, // buttons
    pub(crate) stop: *mut Widget,
    pub(crate) beside: *mut Widget, // in the preview notebook: the preview to the right
    pub(crate) error: *mut Widget,  // why the criteria cannot run

    status: *mut Widget,  // counters, then the summary
    current: *mut Widget, // folder being read
    pub(crate) list: Option<DeepSearchList>, // set with the page
    charts: Option<DeepSearchCharts>, // under the list, set with the page
    split: *mut Widget,   // GtkPaned of the list and the charts
    split_set: bool,      // its first position given
    status_text: *mut c_char, // the status without the rows listed
    ranged: bool,         // the charts limit the rows listed

    pub(crate) running: *mut DeepSearch, // owned by its job, else NULL
    cancel: *mut gio::GCancellable,
    timer: c_uint,
    started: i64, // monotonic time the search started

    preview: Option<DeepSearchPreview>,
}

impl DeepSearchTab {
    /// The results list (made with the page)
    pub(crate) fn results(&self) -> &DeepSearchList {
        self.list.as_ref().expect("the results list")
    }

    /// Their charts (made with the page)
    fn charts(&self) -> &DeepSearchCharts {
        self.charts.as_ref().expect("the charts")
    }
}

/// The notebook holding page, or NULL
unsafe fn page_notebook(page: *mut Widget) -> *mut gtk::GtkNotebook {
    if page.is_null() {
        return null_mut();
    }
    let page: gtk4::glib::translate::Borrowed<gtk4::Widget> = gtk4::glib::translate::from_glib_borrow(page);
    // the notebook is kept alive by the widget tree holding the page
    deep_search_page_notebook(&page).map_or(null_mut(), |nb| gtk4::glib::translate::ToGlibPtr::to_glib_none(&nb).0)
}

unsafe fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    theme_add_css(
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
.deep-search .histogram { font-size: @size_small; }"
            .as_ptr(),
    );
}

unsafe fn tab_state(app: *mut AppData) -> *mut DeepSearchTab {
    if app.is_null() || (*app).deep_search_page.is_null() {
        null_mut()
    } else {
        page_state((*app).deep_search_page)
    }
}

pub(crate) unsafe fn page_state(page: *mut Widget) -> *mut DeepSearchTab {
    gobject::g_object_get_data(page.cast(), PAGE_KEY.as_ptr()) as *mut DeepSearchTab
}

/// The label's text set to text (taken) when it differs
pub(crate) unsafe fn set_label(label: *mut Widget, text: *mut c_char) {
    if gffi::g_strcmp0(gtk::gtk_label_get_text(label.cast()), text) != 0 {
        gtk::gtk_label_set_text(label.cast(), text);
    }
    gffi::g_free(text.cast());
}

pub(crate) fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void, flags: c_uint) {
    // SAFETY: handler is an extern "C" function of the signal's signature
    unsafe {
        let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
        gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, flags);
    }
}

/// "1.2 s", "2 min 05 s"
unsafe fn format_duration(us: i64) -> Vec<u8> {
    let s = us as c_double / 1_000_000.0;
    if s < 60.0 {
        return crate::glib::take(g_strdup_printf(tr("%.1f s").as_ptr(), s)).unwrap_or_default();
    }
    let total = s as c_uint;
    printf_u(&tr("%u min %02u s"), &[total / 60, total % 60])
}

/// fmt (from ngettext(), one %s) with n
fn with_count(fmt: &CStr, n: u64) -> Vec<u8> {
    printf_s(fmt, n.to_string().as_bytes())
}

/// "87 found · 56789 entries in 1234 folders · 120 MB read"
unsafe fn counters_text(p: &DeepSearchProgress, content: bool) -> Vec<u8> {
    // TRANSLATORS: %s is a number of entries found
    let found = crate::glib::cstring(&with_count(&ntr("%s found", "%s found", p.found), p.found));
    // TRANSLATORS: %s is a number of files and folders tested
    let entries = crate::glib::cstring(&with_count(&ntr("%s entry", "%s entries", p.entries), p.entries));
    // TRANSLATORS: %s is a number of folders read
    let dirs = crate::glib::cstring(&with_count(&ntr("%s folder", "%s folders", p.dirs), p.dirs));
    // TRANSLATORS: entries found · entries tested in folders read
    let mut s = crate::glib::take(g_strdup_printf(tr("%1$s · %2$s in %3$s").as_ptr(), found.as_ptr(), entries.as_ptr(),
                                                  dirs.as_ptr()))
    .unwrap_or_default();
    if content {
        let size = crate::glib::take(gffi::g_format_size(p.bytes)).unwrap_or_default();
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

/// The status: text (NULL: the one kept), then the rows listed when the
/// charts limit them
unsafe fn set_status(dt: &mut DeepSearchTab, text: Option<Vec<u8>>) {
    if let Some(t) = text {
        gffi::g_free(dt.status_text.cast());
        dt.status_text = crate::glib::strdup(&t);
    }
    let kept: &[u8] = cstr(dt.status_text).unwrap_or(b"");
    if !dt.ranged {
        gtk::gtk_label_set_text(dt.status.cast(), crate::glib::cstring(kept).as_ptr());
        return;
    }
    let shown = dt.results().shown();
    // TRANSLATORS: %s is a number of results, those of the bars chosen in the charts
    let listed = with_count(&ntr("%s listed", "%s listed", shown as u64), shown as u64);
    let mut full = kept.to_vec();
    full.extend_from_slice(" · ".as_bytes());
    full.extend_from_slice(&listed);
    gtk::gtk_label_set_text(dt.status.cast(), crate::glib::cstring(&full).as_ptr());
}

unsafe fn sync_buttons(dt: &DeepSearchTab) {
    gtk::gtk_widget_set_visible(dt.stop, (!dt.running.is_null()) as Gboolean);
    gtk::gtk_widget_set_visible(dt.search, dt.running.is_null() as Gboolean);
}

/// The results found since the last time, and the counters
unsafe fn show_progress(dt: &mut DeepSearchTab, search: *mut DeepSearch, done: bool) {
    let (hits, p) = match search.as_ref() {
        Some(s) => s.take(),
        None => (Vec::new(), DeepSearchProgress::default()),
    };
    if !hits.is_empty() {
        dt.charts().add(&hits);
        dt.results().add(hits);
    }
    dt.charts().refresh();
    let content = !field_text(dt.content).is_empty();
    let mut s = counters_text(&p, content);
    let time = format_duration(gffi::g_get_monotonic_time() - dt.started);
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
    set_label(dt.current, crate::glib::strdup(cur));
    gtk::gtk_widget_set_visible(dt.current, (!done) as Gboolean);
}

unsafe extern "C" fn on_tick(data: *mut c_void) -> Gboolean {
    let dt = &mut *(data as *mut DeepSearchTab);
    if dt.running.is_null() {
        dt.timer = 0;
        return FALSE;
    }
    let running = dt.running;
    show_progress(dt, running, false);
    TRUE
}

unsafe extern "C" fn job_free(data: *mut c_void) {
    let job = Box::from_raw(data as *mut SearchJob);
    if !job.search.is_null() {
        drop(Box::from_raw(job.search));
    }
}

unsafe extern "C" fn search_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                   cancel: *mut gio::GCancellable) {
    let job = &*(data as *mut SearchJob);
    if let Some(search) = job.search.as_ref() {
        let cancel: Option<gtk4::gio::Cancellable> = gtk4::glib::translate::from_glib_none(cancel);
        search.run(cancel.as_ref());
    }
    gio::g_task_return_boolean(task, TRUE);
}

unsafe extern "C" fn on_search_done(source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let dt = gobject::g_object_get_data(source, PAGE_KEY.as_ptr()) as *mut DeepSearchTab;
    let job = &*(gio::g_task_get_task_data(res.cast()) as *mut SearchJob);
    gio::g_task_propagate_boolean(res.cast(), null_mut());
    if dt.is_null() || job.search != (*dt).running {
        return; // replaced or closed
    }
    let dt = &mut *dt;
    dt.running = null_mut();
    if dt.timer != 0 {
        gffi::g_source_remove(dt.timer);
        dt.timer = 0;
    }
    show_progress(dt, job.search, true);
    sync_buttons(dt);
}

pub(crate) unsafe fn stop_search(dt: &DeepSearchTab) {
    if !dt.running.is_null() {
        gio::g_cancellable_cancel(dt.cancel);
    }
}

/// Search with the criteria of the form, from the start
pub(crate) unsafe fn start_search(dt: &mut DeepSearchTab) {
    clear_errors(dt);
    let root = folder_path(dt);
    if root.is_null() {
        show_error(dt, dt.folder, Some(tr("Type the folder to search").to_bytes().to_vec()));
        return;
    }
    if !vfs_file_test(crate::glib::cstr(root).unwrap_or_default(), FILE_TEST_IS_DIR) {
        // over SFTP for a remote machine's folder
        // TRANSLATORS: %s is a folder path
        let shown = crate::glib::take(remote_path_display(dt.app, root)).unwrap_or_default();
        show_error(dt, dt.folder, Some(printf_s(&tr("No such folder: %s"), &shown)));
        gffi::g_free(root.cast());
        return;
    }
    let mut q = DeepQuery::default();
    if !read_form(dt, &mut q) {
        gffi::g_free(root.cast());
        return;
    }
    if !dt.cancel.is_null() {
        gio::g_cancellable_cancel(dt.cancel);
        gobject::g_object_unref(dt.cancel.cast());
    }
    dt.cancel = gio::g_cancellable_new();
    let search = DeepSearch::new(cstr(root).unwrap_or_default(), &q).map_or(null_mut(), |s| Box::into_raw(Box::new(s)));
    let job = Box::into_raw(Box::new(SearchJob { search }));
    let searched = (*job).search.as_ref().map_or(std::ptr::null(), |s| s.root().as_ptr());
    dt.results().reset(cstr(searched), q.content.is_some());
    dt.charts().reset();
    dt.ranged = false;
    drop(q);
    gffi::g_free(root.cast());
    dt.running = (*job).search;
    dt.started = gffi::g_get_monotonic_time();
    let task = gio::g_task_new(dt.page.cast(), dt.cancel, Some(on_search_done), null_mut());
    gio::g_task_set_task_data(task, job.cast(), Some(job_free));
    gio::g_task_run_in_thread(task, Some(search_thread));
    gobject::g_object_unref(task.cast());
    set_status(dt, Some(tr("Searching…").to_bytes().to_vec()));
    gtk::gtk_widget_set_visible(dt.current, TRUE);
    if dt.timer == 0 {
        dt.timer = gffi::g_timeout_add(TICK_MS, Some(on_tick), (dt as *mut DeepSearchTab).cast());
    }
    sync_buttons(dt);
}

// Results

unsafe extern "C" fn on_reveal(data: *mut c_void, path: *const c_char) {
    let dt = &*(data as *mut DeepSearchTab);
    reveal_path_in_tree(dt.app, path);
    if !(*dt.app).tree_view.is_null() {
        gtk::gtk_widget_grab_focus((*dt.app).tree_view);
    }
}

unsafe extern "C" fn on_open(data: *mut c_void, path: *const c_char, line: c_int, column: c_int) {
    let dt = &*(data as *mut DeepSearchTab);
    if editor_open_at(dt.app, path, line, column).is_null() {
        on_reveal(data, path);
    }
}

/// The bars chosen in the charts: the rows listed
unsafe fn on_charts_changed(data: *mut c_void, range: Option<&DeepSearchRange>) {
    let dt = &mut *(data as *mut DeepSearchTab);
    dt.ranged = range.is_some();
    dt.results().set_range(range);
    set_status(dt, None);
}

/// The charts at their natural height (twice as much one over the other)
unsafe fn charts_natural_height(dt: &DeepSearchTab) {
    let width = gtk::gtk_widget_get_width(dt.split);
    let mut max: c_int = 0;
    if width <= 0 {
        return;
    }
    let natural = gtk4::prelude::WidgetExt::measure(&dt.charts().widget(), gtk4::Orientation::Vertical, width).1;
    g_object_get(dt.split.cast(), c"max-position".as_ptr(), &mut max as *mut c_int, null::<c_char>());
    gtk::gtk_paned_set_position(dt.split.cast(), (max - natural).max(0));
}

/// The charts went side by side or one over the other: their height again,
/// whatever the pane was dragged to
unsafe extern "C" fn on_charts_layout(data: *mut c_void, _side_by_side: Gboolean) {
    charts_natural_height(&*(data as *mut DeepSearchTab));
}

/// The first time the list and the charts have a height
unsafe extern "C" fn on_split_sized(split: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    let dt = &mut *(data as *mut DeepSearchTab);
    let mut max: c_int = 0;
    g_object_get(split.cast(), c"max-position".as_ptr(), &mut max as *mut c_int, null::<c_char>());
    if dt.split_set || max < 100 {
        return;
    }
    dt.split_set = true;
    charts_natural_height(dt);
}

// Buttons and keys

fn ready_text() -> Vec<u8> {
    tr("Fill in the criteria, then press Enter").to_bytes().to_vec()
}

/// Stop any running search and clear the previous results
unsafe fn clear_results(dt: &mut DeepSearchTab) {
    stop_search(dt);
    dt.running = null_mut();
    if dt.timer != 0 {
        gffi::g_source_remove(dt.timer);
        dt.timer = 0;
    }
    sync_buttons(dt);
    clear_errors(dt);
    dt.results().reset(None, false);
    dt.charts().reset();
    dt.ranged = false;
    set_status(dt, Some(ready_text()));
    set_label(dt.current, crate::glib::strdup(b""));
}

/// Every criterion back to its default (the folder stays), no result
unsafe fn reset_search(dt: &mut DeepSearchTab) {
    clear_results(dt);
    apply_form(dt, &SavedDeepSearch::default());
    gtk::gtk_widget_grab_focus(dt.name);
}

unsafe extern "C" fn on_reset_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    reset_search(&mut *(data as *mut DeepSearchTab));
}

unsafe extern "C" fn on_search_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    start_search(&mut *(data as *mut DeepSearchTab));
}

unsafe extern "C" fn on_stop_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    stop_search(&*(data as *mut DeepSearchTab));
}

unsafe extern "C" fn on_bookmark_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    app_emit((*(data as *mut DeepSearchTab)).app, APP_EVENT_SAVE_SEARCH_BOOKMARK);
}

// The page

unsafe extern "C" fn tab_free(data: *mut c_void) {
    let dt = Box::from_raw(data as *mut DeepSearchTab);
    if let Some(preview) = &dt.preview {
        preview.free();
    }
    if dt.timer != 0 {
        gffi::g_source_remove(dt.timer);
    }
    if !dt.cancel.is_null() {
        gio::g_cancellable_cancel(dt.cancel);
        gobject::g_object_unref(dt.cancel.cast());
    }
    if !dt.label.is_null() {
        gobject::g_object_unref(dt.label.cast());
    }
    gffi::g_free(dt.status_text.cast());
}

/// Take the page out of the notebook holding it: the preview notebook, or
/// a notebook of the editor panel (left empty, it goes)
unsafe fn remove_page(app: *mut AppData, page: *mut Widget) {
    let nb = page_notebook(page);
    if nb.is_null() {
        return;
    }
    if nb.cast::<Widget>() == (*app).notebook {
        gtk::gtk_notebook_remove_page(nb, gtk::gtk_notebook_page_num(nb, page));
    } else {
        editor_remove_page(app, page);
    }
}

unsafe fn close_page(app: *mut AppData) {
    if (*app).deep_search_page.is_null() || (*app).notebook.is_null() {
        return;
    }
    let closed = (*app).deep_search_page;
    let dt = tab_state(app);
    if !dt.is_null() {
        stop_search(&*dt);
        if let Some(preview) = &(*dt).preview {
            preview.cancel();
        }
    }
    let focus_back = focus_route_return_target(app, closed);
    gobject::g_object_ref(closed.cast());
    (*app).deep_search_page = null_mut();
    remove_page(app, closed);
    focus_route_return(app, focus_back, closed);
    gobject::g_object_unref(closed.cast()); // frees the state, once a search still running is done
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

/// The focus in the results (the name field without any), once the panels
/// are placed. data: a ref on the page
unsafe extern "C" fn focus_after_move(data: *mut c_void) -> Gboolean {
    let page = data as *mut Widget;
    let dt = page_state(page);
    if !dt.is_null() && gtk::gtk_widget_get_mapped(page) != FALSE {
        let dt = &*dt;
        if dt.results().count() > 0 {
            gtk4::prelude::WidgetExt::grab_focus(&dt.results().view());
        } else {
            gtk::gtk_widget_grab_focus(dt.name);
        }
    }
    gobject::g_object_unref(page.cast());
    FALSE
}

/// Out of the preview notebook into the editor panel, put left of the
/// preview: the results on the left, the result selected previewed on the
/// right
unsafe extern "C" fn on_beside_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let dt = &*(data as *mut DeepSearchTab);
    let app = dt.app;
    let nb = page_notebook(dt.page);
    if nb.is_null() || nb.cast::<Widget>() != (*app).notebook {
        return;
    }
    let away = if editor_swap_preview_side(app) == EDITOR_MOVE_LEFT { EDITOR_MOVE_RIGHT } else { EDITOR_MOVE_LEFT };
    if editor_move_page_direction(app, dt.page, away) == FALSE {
        return;
    }
    if editor_swap_active(app) == FALSE {
        editor_swap_toggle(app);
    }
    gffi::g_idle_add(Some(focus_after_move), gobject::g_object_ref(dt.page.cast()).cast());
}

/// The button only in the preview notebook (beside it, the preview already shows)
unsafe extern "C" fn on_page_map(page: *mut Widget, data: *mut c_void) {
    let dt = &*(data as *mut DeepSearchTab);
    let nb = page_notebook(page);
    gtk::gtk_widget_set_visible(dt.beside, (!nb.is_null() && nb.cast::<Widget>() == (*dt.app).notebook) as Gboolean);
}

unsafe extern "C" fn on_close_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    close_page((*(data as *mut DeepSearchTab)).app);
}

unsafe extern "C" fn on_label_middle_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: c_double,
                                           _y: c_double, data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), SEQUENCE_CLAIMED);
    close_page((*(data as *mut DeepSearchTab)).app);
}

unsafe extern "C" fn on_menu_close(_child: *mut Widget, data: *mut c_void) {
    close_page(data as *mut AppData);
}

unsafe extern "C" fn bookmark_from_menu_idle(data: *mut c_void) -> Gboolean {
    app_emit(data as *mut AppData, APP_EVENT_SAVE_SEARCH_BOOKMARK);
    FALSE
}

unsafe extern "C" fn on_menu_bookmark(_child: *mut Widget, data: *mut c_void) {
    gffi::g_idle_add(Some(bookmark_from_menu_idle), data);
}

/// The tab menu, as for an editor tab: save as bookmark, move, close
unsafe extern "C" fn on_label_right_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: c_double,
                                          _y: c_double, data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), SEQUENCE_CLAIMED);
    let dt = &*(data as *mut DeepSearchTab);
    editor_page_show_context_menu_extra(dt.app, dt.page, dt.label, Some(on_menu_close), dt.app.cast(),
                                        tr("Save as Bookmark…").as_ptr(), Some(on_menu_bookmark));
}

/// Put the page in the preview notebook: after the result pages and the
/// tool tabs, else at the end; it moves from there like an editor tab
unsafe fn insert_page(app: *mut AppData, dt: &DeepSearchTab) {
    let nb = (*app).notebook as *mut gtk::GtkNotebook;
    let a = &*app;
    let after_pages = [a.refs_page, a.search_page, a.help_page, a.sysmon_page, a.disk_usage_page];
    let mut after = -1;
    for p in after_pages {
        if !p.is_null() {
            after = after.max(gtk::gtk_notebook_page_num(nb, p));
        }
    }
    gtk::gtk_notebook_insert_page(nb, dt.page, dt.label, if after >= 0 { after + 1 } else { -1 });
    gtk::gtk_notebook_set_tab_reorderable(nb, dt.page, TRUE);
    gtk::gtk_notebook_set_tab_detachable(nb, dt.page, TRUE);
    (*app).deep_search_page = dt.page;
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

/// The page of the workspace left, an owned ref (or NULL): taken out of the
/// preview notebook with its tab; in the editor panel or a terminal pane, it
/// already left with them (editor_detach_tabs())
unsafe fn detach_page(app: *mut AppData) -> *mut Widget {
    let page = (*app).deep_search_page;
    if page.is_null() || (*app).notebook.is_null() {
        return null_mut();
    }
    let root = gtk::gtk_widget_get_root(page);
    let focus = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
    if !focus.is_null() && gtk::gtk_widget_is_ancestor(focus, page) != FALSE {
        gtk::gtk_root_set_focus(root, null_mut());
    }
    gobject::g_object_ref(page.cast());
    let nb = page_notebook(page);
    (*app).deep_search_page = null_mut();
    if !nb.is_null() && nb.cast::<Widget>() == (*app).notebook {
        gtk::gtk_notebook_remove_page(nb, gtk::gtk_notebook_page_num(nb, page));
    }
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    page
}

pub(crate) unsafe fn small_label(css: &CStr) -> *mut Widget {
    let l = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(l.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(l.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_MIDDLE);
    gtk::gtk_widget_add_css_class(l, css.as_ptr());
    l
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type GestureHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, c_double, c_double, *mut c_void);
type NotifyHandler = unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void);
type MapHandler = unsafe extern "C" fn(*mut Widget, *mut c_void);
type KeyHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint,
                                       gtk4::gdk::ffi::GdkModifierType, *mut c_void) -> Gboolean;

unsafe fn header_button(bar: *mut Widget, icon: &CStr, tooltip: &CStr, text: Option<*const c_char>,
                        handler: ClickedHandler, data: *mut c_void) -> *mut Widget {
    let b = icon_button_new(icon.as_ptr(), tooltip.as_ptr());
    if let Some(t) = text {
        icon_button_set_content(b, icon.as_ptr(), t);
    }
    connect(b.cast(), c"clicked", handler as *const (), data, 0);
    gtk::gtk_box_append(bar.cast(), b);
    b
}

unsafe fn ensure_page(app: *mut AppData) -> *mut DeepSearchTab {
    let dt = tab_state(app);
    if !dt.is_null() || (*app).notebook.is_null() {
        return dt;
    }
    ensure_css();
    let dt = Box::into_raw(Box::new(DeepSearchTab {
        app,
        page: null_mut(),
        label: null_mut(),
        folder: null_mut(),
        use_current: null_mut(),
        name: null_mut(),
        extensions: null_mut(),
        family: null_mut(),
        content: null_mut(),
        options: [null_mut(); OPT_COUNT],
        kind: null_mut(),
        min_size: null_mut(),
        max_size: null_mut(),
        after: null_mut(),
        before: null_mut(),
        exclude: null_mut(),
        depth: null_mut(),
        hidden: null_mut(),
        one_fs: null_mut(),
        search: null_mut(),
        stop: null_mut(),
        beside: null_mut(),
        error: null_mut(),
        status: null_mut(),
        current: null_mut(),
        list: None,
        charts: None,
        split: null_mut(),
        split_set: false,
        status_text: null_mut(),
        ranged: false,
        running: null_mut(),
        cancel: null_mut(),
        timer: 0,
        started: 0,
        preview: None,
    }));
    let data = dt.cast::<c_void>();
    let d = &mut *dt;

    let page = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class(page, c"deep-search".as_ptr());
    gtk::gtk_widget_set_hexpand(page, TRUE);
    gtk::gtk_widget_set_vexpand(page, TRUE);
    d.page = page;

    // Header: title, buttons
    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    gtk::gtk_widget_add_css_class(bar, c"ds-header".as_ptr());
    let title = icon_label_new(c"edit-find".as_ptr(), tr("Deep Search").as_ptr());
    // Cut in a narrow panel rather than widen it
    let title_text = gtk::gtk_widget_get_last_child(title);
    if !title_text.is_null() && gobject::g_type_check_instance_is_a(title_text.cast(), gtk::gtk_label_get_type()) != FALSE {
        gtk::gtk_label_set_ellipsize(title_text.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    }
    gtk::gtk_widget_set_hexpand(title, TRUE);
    gtk::gtk_widget_set_halign(title, gtk::GTK_ALIGN_START);
    gtk::gtk_box_append(bar.cast(), title);
    header_button(bar, c"edit-clear", &tr("Reset the Criteria and the Results"), Some(tr("Reset").as_ptr()),
                  on_reset_clicked, data);
    d.search = header_button(bar, c"edit-find", &tr("Search (Enter / F5)"), Some(ctr_static("action", "Search")),
                             on_search_clicked, data);
    d.stop = header_button(bar, c"process-stop", &tr("Stop the Search (Escape)"), Some(tr("Stop").as_ptr()),
                           on_stop_clicked, data);
    header_button(bar, c"bookmark-new", &tr("Save Search as Bookmark…"), None, on_bookmark_clicked, data);
    d.beside = header_button(bar, c"view-dual", &tr("Show the Preview on the Right"), None, on_beside_clicked, data);
    header_button(bar, c"window-close", &tr("Close Deep Search"), None, on_close_clicked, data);
    gtk::gtk_box_append(page.cast(), bar);

    build_form(d, page);

    d.status = small_label(c"ds-status");
    gtk::gtk_label_set_ellipsize(d.status.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_add_css_class(d.status, c"ds-num".as_ptr());
    set_status(d, Some(ready_text()));
    gtk::gtk_box_append(page.cast(), d.status);
    d.current = small_label(c"ds-current");
    gtk::gtk_box_append(page.cast(), d.current);

    // The tab outlives its list (dropped with it)
    let handlers = Handlers {
        reveal: Box::new(move |path| on_reveal(data, path.as_ptr())),
        open: Box::new(move |path, line, column| on_open(data, path.as_ptr(), line, column)),
        preview: Box::new(move |path, line, asked| {
            if let Some(preview) = &(*dt).preview {
                preview.result(path, line, asked);
            }
        }),
    };
    let list = deep_search_list_new(app, handlers);
    let page_w: gtk4::glib::translate::Borrowed<gtk4::Widget> = gtk4::glib::translate::from_glib_borrow(page);
    d.preview = Some(DeepSearchPreview::new(app, &page_w, &list));
    let list_w = list.widget();
    d.list = Some(list);
    let charts = deep_search_charts_new(move |range| on_charts_changed(data, range));
    // The results over their charts, which keep their height (dragged to
    // nothing when not wanted)
    charts.on_layout(move |side_by_side| on_charts_layout(data, side_by_side as Gboolean));
    let charts_w = charts.widget();
    d.charts = Some(charts);
    let split = gtk::gtk_paned_new(gtk::GTK_ORIENTATION_VERTICAL);
    d.split = split;
    paned_use_thin_handle(split);
    gtk::gtk_widget_set_vexpand(split, TRUE);
    gtk::gtk_paned_set_start_child(split.cast(), gtk4::glib::translate::ToGlibPtr::to_glib_none(&list_w).0);
    gtk::gtk_paned_set_resize_start_child(split.cast(), TRUE);
    gtk::gtk_paned_set_shrink_start_child(split.cast(), FALSE);
    gtk::gtk_paned_set_end_child(split.cast(), gtk4::glib::translate::ToGlibPtr::to_glib_none(&charts_w).0);
    gtk::gtk_paned_set_resize_end_child(split.cast(), FALSE);
    gtk::gtk_paned_set_shrink_end_child(split.cast(), TRUE);
    connect(split.cast(), c"notify::max-position", on_split_sized as NotifyHandler as *const (), data, 0);
    gtk::gtk_box_append(page.cast(), split);

    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", on_page_key as KeyHandler as *const (), data, 0);
    gtk::gtk_widget_add_controller(page, keys);
    gobject::g_object_set_data_full(page.cast(), PAGE_KEY.as_ptr(), data, Some(tab_free));
    connect(page.cast(), c"map", on_page_map as MapHandler as *const (), data, 0);
    editor_page_set_movable(page);
    editor_page_set_layout_key(page, c"deep-search".as_ptr());

    d.label = gobject::g_object_ref(icon_label_new(c"edit-find".as_ptr(), tr("Deep Search").as_ptr()).cast()).cast();
    let mclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(mclick.cast(), BUTTON_MIDDLE);
    connect(mclick.cast(), c"released", on_label_middle_click as GestureHandler as *const (), data, 0);
    gtk::gtk_widget_add_controller(d.label, mclick.cast());
    let rclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(rclick.cast(), BUTTON_SECONDARY);
    connect(rclick.cast(), c"pressed", on_label_right_click as GestureHandler as *const (), data, 0);
    gtk::gtk_widget_add_controller(d.label, rclick.cast());

    sync_buttons(d);
    insert_page(app, d);
    dt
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
    let dt = ensure_page(app);
    if dt.is_null() {
        return;
    }
    let dt = &*dt;
    let shown = remote_path_display(app, path); // machine:path, not the local folder it is seen at
    gtk::gtk_editable_set_text(dt.folder.cast(), shown);
    gffi::g_free(shown.cast());
    let nb = page_notebook(dt.page);
    if nb.is_null() {
        return;
    }
    // The preview panel holding the tab shows when hidden
    if nb.cast::<Widget>() == (*app).notebook {
        deep_search_show_preview_panel(app);
    }
    gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, dt.page));
    gtk::gtk_widget_grab_focus(dt.name);
}

/// Read and validate the criteria of the open Deep Search tab into out
///
/// # Safety
/// `app` NULL or the application.
pub unsafe fn deep_search_tab_read_saved(app: *mut AppData) -> Option<SavedDeepSearch> {
    let dt = tab_state(app);
    if dt.is_null() {
        return None;
    }
    let dt = &mut *dt;
    clear_errors(dt);
    let mut q = DeepQuery::default();
    let ok = read_form(dt, &mut q);
    drop(q);
    if !ok {
        return None;
    }
    let mut out = SavedDeepSearch::default();
    let o = &mut out;
    o.folder = take_cstring(folder_path(dt));
    o.use_current_folder = o.folder.is_none();
    o.name = take_cstring(dup_nonempty(field_text(dt.name), false));
    o.family = (gtk::gtk_drop_down_get_selected(dt.family.cast()) as c_int).wrapping_sub(1);
    if o.family < 0 {
        o.extensions = take_cstring(dup_nonempty(field_text(dt.extensions), true));
    }
    o.content = take_cstring(dup_nonempty(field_text(dt.content), false));
    o.content_opts.match_case = option_on(dt, OPT_CASE) as Gboolean;
    o.content_opts.whole_word = option_on(dt, OPT_WORD) as Gboolean;
    o.content_opts.regex = option_on(dt, OPT_REGEX) as Gboolean;
    o.content_opts.fuzzy = (o.content_opts.regex == FALSE && option_on(dt, OPT_FUZZY)) as Gboolean;
    o.kind = gtk::gtk_drop_down_get_selected(dt.kind.cast()) as c_int;
    o.min_size = take_cstring(dup_nonempty(field_text(dt.min_size), true));
    o.max_size = take_cstring(dup_nonempty(field_text(dt.max_size), true));
    o.after = take_cstring(dup_nonempty(field_text(dt.after), true));
    o.before = take_cstring(dup_nonempty(field_text(dt.before), true));
    o.exclude = take_cstring(dup_nonempty(field_text(dt.exclude), true));
    o.depth = take_cstring(dup_nonempty(field_text(dt.depth), true));
    o.hidden = gtk::gtk_check_button_get_active(dt.hidden.cast()) != FALSE;
    o.one_filesystem = gtk::gtk_check_button_get_active(dt.one_fs.cast()) != FALSE;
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
    let dt = ensure_page(app);
    if dt.is_null() {
        return;
    }
    let dt = &mut *dt;
    let s = saved;
    clear_results(dt);
    let folder = if let Some(f) = s.folder.as_deref().filter(|f| !s.use_current_folder && !f.is_empty()) {
        f.as_ptr()
    } else if !(*app).base_dir.is_null() {
        (*app).base_dir
    } else {
        c"".as_ptr()
    };
    set_entry(dt.folder, folder);
    apply_form(dt, s);
    let nb = page_notebook(dt.page);
    if !nb.is_null() {
        if nb.cast::<Widget>() == (*app).notebook {
            deep_search_show_preview_panel(app);
        }
        gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, dt.page));
    }
    start_search(dt);
}

/// The explorer's folder may have changed: show the button that puts it in
/// the folder field when they differ
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn deep_search_tab_sync_folder(app: *mut AppData) {
    let dt = tab_state(app);
    if !dt.is_null() {
        crate::search::deep_search_tab_form::sync_use_current(&*dt);
    }
}

/// Close the tab if it is the current page of the preview notebook
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn deep_search_tab_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() || (*app).deep_search_page.is_null() || (*app).notebook.is_null() {
        return FALSE;
    }
    let page = (*app).deep_search_page;
    let focus = if (*app).window.is_null() { null_mut() } else { gtk::gtk_window_get_focus((*app).window) };
    let focused = !focus.is_null() && (focus == page || gtk::gtk_widget_is_ancestor(focus, page) != FALSE);
    let nb = (*app).notebook as *mut gtk::GtkNotebook;
    if !focused && gtk::gtk_notebook_get_current_page(nb) != gtk::gtk_notebook_page_num(nb, page) {
        return FALSE;
    }
    if gtk::gtk_widget_get_mapped(page) == FALSE {
        return FALSE;
    }
    close_page(app);
    TRUE
}

/// Workspace switch: the tab of the workspace left is put aside
///
/// # Safety
/// `app` NULL or the application, `ws` NULL or a workspace.
pub unsafe extern "C" fn deep_search_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let page = detach_page(app);
    if page.is_null() {
        return;
    }
    if !(*ws).deep_search_page.is_null() {
        gobject::g_object_unref((*ws).deep_search_page.cast());
    }
    (*ws).deep_search_page = page;
}

/// Workspace switch: the tab of the workspace shown comes back
///
/// # Safety
/// `app` NULL or the application, `ws` NULL or a workspace.
pub unsafe extern "C" fn deep_search_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).deep_search_page.is_null() {
        return;
    }
    let page = (*ws).deep_search_page;
    (*ws).deep_search_page = null_mut();
    let dt = page_state(page);
    if !dt.is_null() && !(*app).notebook.is_null() && (*app).deep_search_page.is_null() {
        if !page_notebook(page).is_null() {
            // Back with the editor panel or the terminal panes
            (*app).deep_search_page = page;
            app_emit(app, APP_EVENT_CHROME_CHANGED);
        } else {
            insert_page(app, &*dt);
        }
    }
    gobject::g_object_unref(page.cast());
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
        let page = detach_page(app);
        if !page.is_null() {
            let dt = page_state(page);
            if !dt.is_null() {
                stop_search(&*dt);
            }
            remove_page(app, page); // still in the editor panel shown
            gobject::g_object_unref(page.cast());
        }
    }
    if !(*ws).deep_search_page.is_null() {
        let dt = page_state((*ws).deep_search_page);
        if !dt.is_null() {
            stop_search(&*dt);
        }
        gobject::g_object_unref((*ws).deep_search_page.cast());
        (*ws).deep_search_page = null_mut();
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
    let dt = ensure_page(app);
    if dt.is_null() {
        return null_mut();
    }
    if fresh && !(*app).base_dir.is_null() {
        gtk::gtk_editable_set_text((*dt).folder.cast(), (*app).base_dir);
    }
    (*dt).page
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn deep_search_tab_close(app: *mut AppData) {
    if !app.is_null() && !(*app).deep_search_page.is_null() {
        close_page(app);
    }
}
