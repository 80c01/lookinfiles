//! The Disk Usage tab (diskuse/disk_usage_tab.rs): the room a folder and
//! everything below it take, in a page of the preview notebook. The tree is
//! read in a worker thread (disk_scan) with a progress bar and the folders
//! done so far; then its breakdown (disk_usage_list) goes down into the
//! folders and back up, the statistics (disk_usage_stats) beside it, the
//! views (disk_usage_views) under it.
//!
//! Written on the C API of GTK, as the C was.

use super::disk_usage_charts::DeepSearchRequest;
use super::disk_usage_list::{disk_usage_list_clear, disk_usage_list_new, disk_usage_list_select,
                             disk_usage_list_selected_name, disk_usage_list_show_node, disk_usage_list_show_progress,
                             disk_usage_list_view, DiskUsageListHandlers};
use super::disk_usage_stats::{disk_usage_stats_new, disk_usage_stats_show};
use super::disk_usage_views::{disk_usage_views_new, disk_usage_views_next, disk_usage_views_select,
                              disk_usage_views_show, DiskUsageViewsHandlers};
use crate::explorer::file_list_nav::reveal_path_in_tree;
use crate::gtk_glue::{borrow_c, to_c};
use crate::core::remote_path::remote_path_display;
use crate::git::git_tab::git_tab_page;
use crate::core::app_events::{app_emit, app_layout_begin, app_notice};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::disk_scan::{disk_scan_cancelled, disk_scan_exclude, disk_scan_free, disk_scan_new, disk_scan_root,
                             disk_scan_root_path, disk_scan_run, disk_scan_snapshot, disk_scan_snapshot_clear,
                             disk_scan_stats, DiskNode, DiskScan, DiskScanSnapshot};
use crate::core::disk_scan::{disk_node_path, disk_scan_find, disk_scan_remove};
use crate::core::disk_stats::disk_format_files;
use crate::gettext::{ntr, tr};
use crate::git::git_filter::{git_filter_apply, GitFilter};
use crate::git::git_space::{git_space_compute, GitSpace};
use crate::theme::icons::{icon_button_new, icon_button_set_content, icon_label_new};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route::{focus_route_return, focus_route_return_target};
use crate::widgets::panels::paned_use_thin_handle;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};
use crate::core::app_events::{APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_REBUILT, APP_EVENT_RUN_DEEP_SEARCH};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;

const PAGE_KEY: &CStr = c"lookin-disk-usage-tab";
/// progress shown again while the tree is read
const TICK_MS: c_uint = 200;
/// the statistics at first
const STATS_WIDTH: c_int = 380;
/// and in a narrow panel
const STATS_MIN_WIDTH: c_int = 200;
/// the list and its views: what gives way last
const BREAKDOWN_MIN_WIDTH: c_int = 270;

// AppEvent

// GitFilterMode
use crate::git::git_filter::{GIT_FILTER_NONE, GIT_FILTER_REPO};

/// One reading of the tree: the scan lives as long as its worker
struct ScanJob {
    /// owned until the tab adopts it
    scan: *mut DiskScan,
    /// the room of its work tree, None outside one or filtered
    git: Option<GitSpace>,
    /// the files to read
    mode: c_int,
    /// its filter, NULL for every file
    filter: Option<Box<GitFilter>>,
    /// a filter asked outside a work tree: every file read
    dropped: bool,
}

struct DiskUsageTab {
    app: *mut AppData,
    /// the notebook page (app->disk_usage_page)
    page: *mut Widget,
    /// tab label (owned ref: kept while the page is detached)
    label: *mut Widget,
    /// header: the folder analysed
    title: *mut Widget,
    up: *mut Widget,
    refresh: *mut Widget,
    stop: *mut Widget,
    /// the excluded entries back in
    include: *mut Widget,
    /// GtkProgressBar, while the tree is read
    progress: *mut Widget,
    /// counters, then the summary
    status: *mut Widget,
    /// folder being read, then the folder shown
    current: *mut Widget,
    list: *mut Widget,
    stats: *mut Widget,
    views: *mut Widget,
    /// GtkPaned of the list and the views
    split: *mut Widget,
    split_set: bool,
    stats_set: bool,

    /// folder analysed
    root: *mut c_char,
    /// the tree read (owned), NULL while it is read
    scan: *mut DiskScan,
    /// the room of its work tree, None outside one
    git: Option<GitSpace>,
    /// the files asked (a git row of the statistics)
    filter: c_int,
    /// the files the tree read holds
    scan_mode: c_int,
    /// the scan being read (owned by its job), else NULL
    running: *mut DiskScan,
    /// the reading running keeps the tree read shown
    quiet: bool,
    /// full paths left out of the calculation
    excluded: Vec<*mut c_char>,
    cancel: *mut gio::GCancellable,
    /// folder of the breakdown, in scan's tree
    shown: *mut DiskNode,
    timer: c_uint,
    /// monotonic time the reading started
    started: i64,
    /// how long it took (microseconds)
    elapsed: i64,
}

/// An extern "C" callback of any signature as the GCallback g_signal_connect_data() takes
macro_rules! callback {
    ($f:expr, $t:ty) => {
        Some(std::mem::transmute::<$t, unsafe extern "C" fn()>($f))
    };
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: Option<unsafe extern "C" fn()>, data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), handler, data, None, 0);
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type NotifyHandler = unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void);
type KeyHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType,
                                       *mut c_void) -> Gboolean;
type ReleasedHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);

fn ensure_css() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        theme_add_css_str(c".disk-usage { background-color: @bg_view; }\
.disk-usage .du-header { padding: 4px 10px; color: @fg; }\
.disk-usage .du-title { color: @fg_strong; }\
.disk-usage .du-status { color: @fg_text; padding: 2px 12px 0 12px; }\
.disk-usage .du-current { color: @fg_subtle; font-size: @size_small; padding: 0 12px 6px 12px; }\
.disk-usage .du-muted { color: @fg_subtle; }\
.disk-usage .du-num { font-feature-settings: \"tnum\"; }\
.disk-usage progressbar { padding: 4px 12px; }\
.disk-usage progressbar trough { background-color: @bg_input; border: none; margin: 0; min-height: 6px; }\
.disk-usage progressbar progress { background-color: @accent; border: none; margin: 0;  min-width: 0; min-height: 6px; }\
.disk-usage progressbar text { color: @fg_subtle; font-size: @size_small; }\
.disk-usage levelbar trough { background-color: @bg_input; border: none; border-radius: 3px;  min-height: 6px; padding: 0; }\
.disk-usage levelbar block { min-height: 6px; border: none; border-radius: 3px; }\
.disk-usage levelbar block.filled { background-color: @accent; }\
.disk-usage levelbar block.empty { background-color: transparent; }\
.disk-usage .du-stats { padding: 0 12px 12px 12px; }\
.disk-usage .du-section { color: @fg_strong; font-weight: bold; padding-top: 10px; }\
.disk-usage .du-grid { color: @fg_text; }\
.disk-usage .du-file { padding: 0 2px; min-height: 0; }\
.disk-usage .du-map { font-size: @size_small; }\
.disk-usage .du-histogram { font-size: @size_small; margin-top: 4px; }\
.disk-usage .du-switcher { margin: 4px 8px 2px 8px; }\
.disk-usage .du-charts { padding: 0 12px 8px 12px; }");
    });
}

unsafe fn tab_state(app: *mut AppData) -> *mut DiskUsageTab {
    if app.is_null() || (*app).disk_usage_page.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data((*app).disk_usage_page.cast(), PAGE_KEY.as_ptr()) as *mut DiskUsageTab
    }
}

unsafe fn format_count(n: u64) -> *mut c_char {
    gffi::g_strdup_printf(c"%lu".as_ptr(), n as std::ffi::c_ulong)
}

/// "1.2 s", "2 min 05 s"
unsafe fn format_duration(us: i64) -> *mut c_char {
    let s = us as f64 / gffi::G_USEC_PER_SEC as f64;
    if s < 60.0 {
        return gffi::g_strdup_printf(tr("%.1f s").as_ptr(), s);
    }
    let total = s as c_uint;
    gffi::g_strdup_printf(tr("%u min %02u s").as_ptr(), total / 60, total % 60)
}

/// "12840 files · 1022 folders · 3.4 GB"
unsafe fn counters_text(files: u64, dirs: u64, size: u64) -> *mut c_char {
    let f = disk_format_files(files);
    let n = format_count(dirs);
    // TRANSLATORS: %s is a number of folders
    let d = gffi::g_strdup_printf(ntr("%s folder", "%s folders", dirs).as_ptr(), n);
    let s = gffi::g_format_size(size);
    let text = gffi::g_strdup_printf(c"%s · %s · %s".as_ptr(), f, d, s);
    gffi::g_free(f.cast());
    gffi::g_free(n.cast());
    gffi::g_free(d.cast());
    gffi::g_free(s.cast());
    text
}

/// Set the text of label (taken) when it changes
unsafe fn set_label(label: *mut Widget, text: *mut c_char) {
    if gffi::g_strcmp0(gtk::gtk_label_get_text(label.cast()), text) != 0 {
        gtk::gtk_label_set_text(label.cast(), text);
    }
    gffi::g_free(text.cast());
}

/// The header buttons for what can be done now
unsafe fn sync_buttons(dt: &mut DiskUsageTab) {
    gtk::gtk_widget_set_sensitive(dt.up, (!dt.shown.is_null() && !(*dt.shown).parent.is_null()) as Gboolean);
    gtk::gtk_widget_set_visible(dt.stop, (!dt.running.is_null()) as Gboolean);
    gtk::gtk_widget_set_visible(dt.refresh, dt.running.is_null() as Gboolean);
    let n = dt.excluded.len();
    gtk::gtk_widget_set_visible(dt.include, (n > 0) as Gboolean);
    if n > 0 {
        let count = format_count(n as u64);
        // TRANSLATORS: %s is a number of files and folders excluded from the calculation
        let text = gffi::g_strdup_printf(ntr("%s excluded", "%s excluded", n as u64).as_ptr(), count);
        icon_button_set_content(dt.include, c"edit-undo".as_ptr(), text);
        let mut tip = tr("Include the Excluded Entries Again").into_bytes();
        for &p in &dt.excluded {
            tip.push(b'\n');
            tip.extend_from_slice(CStr::from_ptr(p).to_bytes());
        }
        let tip = std::ffi::CString::new(tip).unwrap_or_default();
        gtk::gtk_widget_set_tooltip_text(dt.include, tip.as_ptr());
        gffi::g_free(text.cast());
        gffi::g_free(count.cast());
    }
}

/// While the tree is read: the bar, the counters, the folders done so far
unsafe fn show_progress(dt: &mut DiskUsageTab) {
    let mut snap: DiskScanSnapshot = std::mem::zeroed();
    disk_scan_snapshot(dt.running, &mut snap);
    let bar: *mut gtk::GtkProgressBar = dt.progress.cast();
    if snap.fs_used > 0 {
        // The root of a filesystem: its used space is where the reading ends
        gtk::gtk_progress_bar_set_fraction(bar, (snap.disk as f64 / snap.fs_used as f64).clamp(0.0, 1.0));
        let done = gffi::g_format_size(snap.disk);
        let used = gffi::g_format_size(snap.fs_used);
        // TRANSLATORS: bytes read so far, of the bytes used on the filesystem
        let text = gffi::g_strdup_printf(tr("%1$s of %2$s used on this filesystem").as_ptr(), done, used);
        gtk::gtk_progress_bar_set_text(bar, text);
        gffi::g_free(text.cast());
        gffi::g_free(done.cast());
        gffi::g_free(used.cast());
    } else if snap.top_total > 0 {
        gtk::gtk_progress_bar_set_fraction(bar, snap.top_done as f64 / snap.top_total as f64);
        // TRANSLATORS: folders of the analysed folder read in full, of all of them
        let text = gffi::g_strdup_printf(tr("%1$u of %2$u folders").as_ptr(), snap.top_done, snap.top_total);
        gtk::gtk_progress_bar_set_text(bar, text);
        gffi::g_free(text.cast());
    } else {
        gtk::gtk_progress_bar_pulse(bar);
        gtk::gtk_progress_bar_set_text(bar, null());
    }
    if dt.quiet {
        // the tree read stays shown
        disk_scan_snapshot_clear(&mut snap);
        return;
    }
    let counters = counters_text(snap.files, snap.dirs, snap.size);
    let time = format_duration(gffi::g_get_monotonic_time() - dt.started);
    set_label(dt.status, gffi::g_strdup_printf(c"%s · %s".as_ptr(), counters, time));
    gffi::g_free(counters.cast());
    gffi::g_free(time.cast());
    set_label(dt.current, remote_path_display(dt.app, if snap.current.is_null() { c"".as_ptr() } else { snap.current }));
    disk_usage_list_show_progress(&borrow_c(dt.list), CStr::from_ptr(dt.root), &snap);
    disk_scan_snapshot_clear(&mut snap);
}

unsafe extern "C" fn on_tick(data: *mut c_void) -> Gboolean {
    let dt = &mut *(data as *mut DiskUsageTab);
    if dt.running.is_null() {
        dt.timer = 0;
        return gffi::G_SOURCE_REMOVE;
    }
    show_progress(dt);
    gffi::G_SOURCE_CONTINUE
}

/// The summary of the tree read, under the header
unsafe fn show_summary(dt: &mut DiskUsageTab) {
    let st = &*disk_scan_stats(dt.scan);
    let counters = counters_text(st.n_files, st.n_dirs, st.size);
    let disk = gffi::g_format_size(st.disk);
    let time = format_duration(dt.elapsed);
    // TRANSLATORS: counts and size, the room taken on disk, the time of the reading
    let first = gffi::g_strdup_printf(tr("%1$s (%2$s on disk) · read in %3$s").as_ptr(), counters, disk, time);
    let mut text = CStr::from_ptr(first).to_bytes().to_vec();
    gffi::g_free(first.cast());
    gffi::g_free(counters.cast());
    gffi::g_free(disk.cast());
    gffi::g_free(time.cast());
    let mut counted = |count: u64, format: std::ffi::CString| {
        let n = format_count(count);
        let part = gffi::g_strdup_printf(format.as_ptr(), n);
        text.extend_from_slice(" · ".as_bytes());
        text.extend_from_slice(CStr::from_ptr(part).to_bytes());
        gffi::g_free(part.cast());
        gffi::g_free(n.cast());
    };
    if st.n_errors > 0 {
        // TRANSLATORS: %s is a number of entries that could not be read
        counted(st.n_errors, ntr("%s unreadable", "%s unreadable", st.n_errors));
    }
    if st.n_excluded > 0 {
        // TRANSLATORS: %s is a number of entries excluded from the calculation
        counted(st.n_excluded, ntr("%s excluded", "%s excluded", st.n_excluded));
    }
    if dt.scan_mode != GIT_FILTER_NONE {
        text.extend_from_slice(" · ".as_bytes());
        let what = if dt.scan_mode == GIT_FILTER_REPO { tr("repository files only") } else { tr("ignored files only") };
        text.extend_from_slice(what.to_bytes());
    }
    if disk_scan_cancelled(dt.scan) != 0 {
        text.extend_from_slice(" · ".as_bytes());
        text.extend_from_slice(tr("stopped before the end").to_bytes());
    }
    text.push(0);
    set_label(dt.status, gffi::g_strdup(text.as_ptr().cast()));
}

/// Show the folder node of the tree read, the row named select selected
unsafe fn show_folder(dt: &mut DiskUsageTab, node: *mut DiskNode, select: Option<&CStr>) {
    dt.shown = node;
    disk_usage_list_show_node(&borrow_c(dt.list), node, select);
    disk_usage_views_show(&borrow_c(dt.views), node, dt.scan_mode == GIT_FILTER_NONE);
    let selected = disk_usage_list_selected_name(&borrow_c(dt.list));
    disk_usage_views_select(&borrow_c(dt.views), selected.as_deref());
    let node_path = disk_node_path(node);
    set_label(dt.current, remote_path_display(dt.app, node_path)); // machine:path, not the local folder
    gffi::g_free(node_path.cast());
    sync_buttons(dt);
}

unsafe extern "C" fn job_free(data: *mut c_void) {
    let job = Box::from_raw(data as *mut ScanJob);
    disk_scan_free(job.scan);
    // the filter goes with the job, after the scan
}

unsafe extern "C" fn scan_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 cancel: *mut gio::GCancellable) {
    let job = &mut *(data as *mut ScanJob);
    if job.mode != GIT_FILTER_NONE {
        let cancellable: Option<gtk4::gio::Cancellable> =
            (!cancel.is_null()).then(|| gtk4::glib::translate::from_glib_none(cancel));
        job.filter = GitFilter::new(crate::glib::cstr(disk_scan_root_path(job.scan)).unwrap_or_default(), job.mode,
                                    cancellable.as_ref()).map(Box::new);
        job.dropped = job.filter.is_none() && gio::g_cancellable_is_cancelled(cancel) == 0;
        if let Some(filter) = &job.filter {
            git_filter_apply(filter, job.scan);
        }
    }
    disk_scan_run(job.scan, cancel.cast());
    if disk_scan_cancelled(job.scan) == 0 && job.filter.is_none() {
        let cancellable: Option<gtk4::gio::Cancellable> =
            (!cancel.is_null()).then(|| gtk4::glib::translate::from_glib_none(cancel));
        job.git = git_space_compute(job.scan, cancellable.as_ref());
    }
    gio::g_task_return_boolean(task, 1);
}

/// The room of the work tree read, its top as shown
unsafe fn adopt_git(dt: &mut DiskUsageTab, job: &mut ScanJob) {
    dt.git = job.git.take();
    if let Some(git) = &mut dt.git {
        // not the local folder
        git.top_shown = crate::glib::take(remote_path_display(dt.app, git.top.as_ptr())).map(|s| crate::glib::cstring(&s));
    }
}

unsafe extern "C" fn on_scan_done(source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let dt = gobject::g_object_get_data(source, PAGE_KEY.as_ptr()) as *mut DiskUsageTab;
    let job = &mut *(gio::g_task_get_task_data(res.cast()) as *mut ScanJob);
    gio::g_task_propagate_boolean(res.cast(), null_mut());
    if dt.is_null() || job.scan.is_null() || job.scan != (*dt).running {
        return; // replaced or closed
    }
    let dt = &mut *dt;
    dt.running = null_mut();
    if dt.timer != 0 {
        gffi::g_source_remove(dt.timer);
        dt.timer = 0;
    }
    gtk::gtk_widget_set_visible(dt.progress, 0);
    if job.dropped {
        dt.filter = GIT_FILTER_NONE; // not a work tree (any more)
    }
    if dt.quiet && !dt.scan.is_null() {
        dt.quiet = false;
        if disk_scan_cancelled(job.scan) != 0 {
            // stopped: the tree read stays
            dt.filter = dt.scan_mode;
            sync_buttons(dt);
            return;
        }
        // The new tree in place of the old one, on the same folder
        let old = dt.scan;
        let path = disk_node_path(dt.shown);
        let select = disk_usage_list_selected_name(&borrow_c(dt.list));
        dt.scan = std::mem::replace(&mut job.scan, null_mut());
        adopt_git(dt, job);
        dt.scan_mode = if job.filter.is_none() { GIT_FILTER_NONE } else { job.mode };
        dt.elapsed = gffi::g_get_monotonic_time() - dt.started;
        let node = disk_scan_find(dt.scan, path);
        show_summary(dt);
        disk_usage_stats_show(&borrow_c(dt.stats), dt.scan, dt.git.as_ref(), dt.scan_mode);
        show_folder(dt, if node.is_null() { disk_scan_root(dt.scan) } else { node }, select.as_deref());
        disk_scan_free(old); // nothing shown points into it any more
        gffi::g_free(path.cast());
        return;
    }
    dt.quiet = false;
    dt.scan = std::mem::replace(&mut job.scan, null_mut());
    adopt_git(dt, job);
    dt.scan_mode = if job.filter.is_none() { GIT_FILTER_NONE } else { job.mode };
    dt.elapsed = gffi::g_get_monotonic_time() - dt.started;
    show_summary(dt);
    disk_usage_stats_show(&borrow_c(dt.stats), dt.scan, dt.git.as_ref(), dt.scan_mode);
    let select = disk_usage_list_selected_name(&borrow_c(dt.list));
    show_folder(dt, disk_scan_root(dt.scan), select.as_deref());
}

/// Stop the reading, if one runs (what was read so far is kept)
unsafe fn stop_scan(dt: &DiskUsageTab) {
    if !dt.running.is_null() {
        gio::g_cancellable_cancel(dt.cancel);
    }
}

/// Read the tree of dt.root again, from the start, without the excluded
/// entries; quiet: the tree read stays shown until the new one is read (the
/// progress bar only)
unsafe fn start_scan(dt: &mut DiskUsageTab, quiet: bool) {
    if !dt.cancel.is_null() {
        gio::g_cancellable_cancel(dt.cancel);
        gobject::g_object_unref(dt.cancel.cast());
    }
    dt.cancel = gio::g_cancellable_new();
    dt.quiet = quiet && !dt.scan.is_null();
    if !dt.quiet {
        disk_usage_list_clear(&borrow_c(dt.list)); // its rows point into the tree freed below
        disk_usage_stats_show(&borrow_c(dt.stats), null(), None, GIT_FILTER_NONE);
        disk_usage_views_show(&borrow_c(dt.views), null_mut(), false);
        dt.shown = null_mut();
        disk_scan_free(std::mem::replace(&mut dt.scan, null_mut()));
        dt.git = None;
    }

    let job = Box::into_raw(Box::new(ScanJob { scan: disk_scan_new(dt.root, 1), git: None, mode: dt.filter,
                                               filter: None, dropped: false }));
    for &p in &dt.excluded {
        disk_scan_exclude((*job).scan, p);
    }
    dt.running = (*job).scan;
    dt.started = gffi::g_get_monotonic_time();
    let task = gio::g_task_new(dt.page.cast(), dt.cancel, Some(on_scan_done), null_mut());
    gio::g_task_set_task_data(task, job.cast(), Some(job_free));
    gio::g_task_run_in_thread(task, Some(scan_thread));
    gobject::g_object_unref(task.cast());

    gtk::gtk_progress_bar_set_fraction(dt.progress.cast(), 0.0);
    gtk::gtk_widget_set_visible(dt.progress, 1);
    if !dt.quiet {
        let shown = remote_path_display(dt.app, dt.root);
        set_label(dt.title, gffi::g_strdup(shown));
        gtk::gtk_widget_set_tooltip_text(dt.title, shown);
        set_label(dt.status, gffi::g_strdup(tr("Reading…").as_ptr()));
        set_label(dt.current, shown);
    }
    if dt.timer == 0 {
        dt.timer = gffi::g_timeout_add(TICK_MS, Some(on_tick), (dt as *mut DiskUsageTab).cast());
    }
    sync_buttons(dt);
}

// The breakdown's rows

unsafe extern "C" fn on_row_activate(data: *mut c_void, folder: *mut DiskNode, path: *const c_char) {
    let dt = &mut *(data as *mut DiskUsageTab);
    if !folder.is_null() {
        show_folder(dt, folder, None);
    } else if !path.is_null() && gffi::g_file_test(path, gffi::G_FILE_TEST_IS_DIR) != 0 {
        app_notice(dt.app, tr("The folders open once the whole tree is read").as_ptr(), 0);
    } else if !path.is_null() {
        reveal_path_in_tree(dt.app, path);
        if !(*dt.app).tree_view.is_null() {
            gtk::gtk_widget_grab_focus((*dt.app).tree_view);
        }
    }
}

/// Exclude path from the calculation: out of the tree read at once (its
/// sizes), then the tree read again without it (its statistics); while
/// the first reading runs, it starts again without it
unsafe extern "C" fn on_row_exclude(data: *mut c_void, path: *const c_char) {
    let dt = &mut *(data as *mut DiskUsageTab);
    if path.is_null() {
        return;
    }
    if dt.excluded.iter().any(|&p| gffi::g_strcmp0(p, path) == 0) {
        return;
    }
    dt.excluded.push(gffi::g_strdup(path));
    if dt.scan.is_null() {
        start_scan(dt, false);
        return;
    }
    if !dt.shown.is_null() && disk_scan_remove(dt.scan, path) != 0 {
        show_summary(dt);
        disk_usage_stats_show(&borrow_c(dt.stats), dt.scan, dt.git.as_ref(), dt.scan_mode);
        show_folder(dt, dt.shown, None);
    }
    start_scan(dt, true);
}

unsafe extern "C" fn on_row_selected(data: *mut c_void, name: *const c_char) {
    let dt = &*(data as *mut DiskUsageTab);
    disk_usage_views_select(&borrow_c(dt.views), if dt.shown.is_null() || name.is_null() { None } else { Some(CStr::from_ptr(name)) });
}

/// The treemap and the wheel: a click selects the row, a double click opens
unsafe extern "C" fn on_map_selected(data: *mut c_void, name: *const c_char) {
    disk_usage_list_select(&borrow_c((*(data as *mut DiskUsageTab)).list), (!name.is_null()).then(|| CStr::from_ptr(name)));
}

unsafe extern "C" fn on_map_open(data: *mut c_void, folder: *mut DiskNode) {
    show_folder(&mut *(data as *mut DiskUsageTab), folder, None);
}

unsafe fn go_up(dt: &mut DiskUsageTab) {
    if dt.shown.is_null() || (*dt.shown).parent.is_null() {
        return;
    }
    let shown = &*dt.shown;
    show_folder(dt, shown.parent, (!shown.name.is_null()).then(|| CStr::from_ptr(shown.name)));
}

unsafe extern "C" fn on_row_up(data: *mut c_void) {
    go_up(&mut *(data as *mut DiskUsageTab));
}

unsafe extern "C" fn on_row_reveal(data: *mut c_void, path: *const c_char) {
    let dt = &*(data as *mut DiskUsageTab);
    reveal_path_in_tree(dt.app, path);
    if !(*dt.app).tree_view.is_null() {
        gtk::gtk_widget_grab_focus((*dt.app).tree_view);
    }
}

fn is_dir_separator(c: u8) -> bool {
    c == b'/'
}

/// The entries excluded below folder as Deep Search patterns from it
/// ("/build, /a/b.c"), NULL when none. A name holding a comma or a
/// wildcard cannot be written as a pattern: it is searched.
unsafe fn excluded_patterns(dt: &DiskUsageTab, folder: *const c_char) -> *mut c_char {
    let folder = CStr::from_ptr(folder).to_bytes();
    let mut len = folder.len();
    while len > 1 && is_dir_separator(folder[len - 1]) {
        len -= 1;
    }
    let mut out: Vec<u8> = Vec::new();
    for &p in &dt.excluded {
        let path = CStr::from_ptr(p).to_bytes();
        if path.len() <= len || path[..len] != folder[..len] || !is_dir_separator(path[len]) {
            continue;
        }
        let mut rel = &path[len..];
        while let [first, rest @ ..] = rel {
            if !is_dir_separator(*first) {
                break;
            }
            rel = rest;
        }
        if rel.is_empty() || rel.iter().any(|c| b",*?".contains(c)) {
            continue;
        }
        if !out.is_empty() {
            out.extend_from_slice(b", ");
        }
        out.push(b'/');
        out.extend_from_slice(rel);
    }
    if out.is_empty() {
        return null_mut();
    }
    out.push(0);
    gffi::g_strdup(out.as_ptr().cast())
}

/// A group of the statistics or the histograms clicked: its files in the
/// Deep Search tab, without the entries excluded here
unsafe extern "C" fn on_group_search(data: *mut c_void, request: *mut DeepSearchRequest) {
    let dt = &*(data as *mut DiskUsageTab);
    if request.is_null() || (*request).folder.is_null() {
        return;
    }
    let exclude = excluded_patterns(dt, (*request).folder);
    (*request).exclude = exclude;
    (*dt.app).deep_search_request = request as *const c_void;
    app_emit(dt.app, APP_EVENT_RUN_DEEP_SEARCH);
    (*dt.app).deep_search_request = null();
    (*request).exclude = null_mut();
    gffi::g_free(exclude.cast());
}

// Header buttons and keys

unsafe extern "C" fn on_up_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    go_up(&mut *(data as *mut DiskUsageTab));
}

unsafe extern "C" fn on_refresh_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    start_scan(&mut *(data as *mut DiskUsageTab), false);
}

/// The excluded entries back in: the tree read again with them
unsafe extern "C" fn on_include_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let dt = &mut *(data as *mut DiskUsageTab);
    for p in dt.excluded.drain(..) {
        gffi::g_free(p.cast());
    }
    start_scan(dt, true);
}

/// A row of the git statistics clicked: read the files of mode only
/// (GIT_FILTER_NONE: every file)
unsafe extern "C" fn on_stats_filter(data: *mut c_void, mode: c_int) {
    let dt = &mut *(data as *mut DiskUsageTab);
    if mode == dt.filter {
        return;
    }
    dt.filter = mode;
    sync_buttons(dt);
    start_scan(dt, true);
}

unsafe extern "C" fn on_stop_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    stop_scan(&*(data as *mut DiskUsageTab));
}

unsafe extern "C" fn on_page_key(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                 state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let dt = &mut *(data as *mut DiskUsageTab);
    if state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK) != 0 {
        return 0;
    }
    if keyval == gdk::GDK_KEY_F5 as c_uint {
        if dt.running.is_null() {
            start_scan(dt, false);
        }
        return 1;
    }
    if keyval == gdk::GDK_KEY_Escape as c_uint && !dt.running.is_null() {
        stop_scan(dt);
        return 1;
    }
    if keyval == gdk::GDK_KEY_v as c_uint {
        disk_usage_views_next(&borrow_c(dt.views));
        return 1;
    }
    0
}

unsafe fn max_position(paned: *mut gobject::GObject) -> c_int {
    let mut max: c_int = 0;
    gobject::g_object_get(paned, c"max-position".as_ptr(), &mut max as *mut c_int, null_mut::<c_char>());
    max
}

/// The first time the list and the map have a height: half each
unsafe extern "C" fn on_split_sized(split: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec,
                                    data: *mut c_void) {
    let dt = &mut *(data as *mut DiskUsageTab);
    let max = max_position(split);
    if dt.split_set || max < 100 {
        return;
    }
    dt.split_set = true;
    gtk::gtk_paned_set_position(split.cast(), max / 2);
}

/// The first time the breakdown and the statistics have a width: the
/// statistics take STATS_WIDTH (they keep it as the panel grows, and give
/// some back down to STATS_MIN_WIDTH in a narrow one)
unsafe extern "C" fn on_body_sized(body: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec,
                                   data: *mut c_void) {
    let dt = &mut *(data as *mut DiskUsageTab);
    let max = max_position(body);
    if dt.stats_set || max < 100 {
        return;
    }
    dt.stats_set = true;
    gtk::gtk_paned_set_position(body.cast(), (max - STATS_WIDTH).max(max / 2));
}

// The page

unsafe extern "C" fn tab_free(data: *mut c_void) {
    let dt = Box::from_raw(data as *mut DiskUsageTab);
    if dt.timer != 0 {
        gffi::g_source_remove(dt.timer);
    }
    if !dt.cancel.is_null() {
        gio::g_cancellable_cancel(dt.cancel);
        gobject::g_object_unref(dt.cancel.cast());
    }
    disk_scan_free(dt.scan);
    for &p in &dt.excluded {
        gffi::g_free(p.cast());
    }
    gffi::g_free(dt.root.cast());
    if !dt.label.is_null() {
        gobject::g_object_unref(dt.label.cast());
    }
}

unsafe fn close_page(app: *mut AppData) {
    if (*app).disk_usage_page.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let closed = (*app).disk_usage_page;
    let dt = tab_state(app);
    if !dt.is_null() {
        stop_scan(&*dt);
    }
    let focus_back = focus_route_return_target(app, closed);
    gobject::g_object_ref(closed.cast());
    let num = gtk::gtk_notebook_page_num(nb, closed);
    (*app).disk_usage_page = null_mut();
    if num >= 0 {
        gtk::gtk_notebook_remove_page(nb, num);
    }
    focus_route_return(app, focus_back, closed);
    gobject::g_object_unref(closed.cast()); // frees the state, once a reading still running is done
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

unsafe extern "C" fn on_close_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    close_page((*(data as *mut DiskUsageTab)).app);
}

unsafe extern "C" fn on_label_middle_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: f64, _y: f64,
                                           data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    close_page((*(data as *mut DiskUsageTab)).app);
}

/// Put the page in the notebook: after the Git tab and the result pages
unsafe fn insert_page(app: *mut AppData, dt: &DiskUsageTab) {
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let git_page = git_tab_page(app);
    let mut after = if git_page.is_null() { 0 } else { gtk::gtk_notebook_page_num(nb, git_page) };
    for page in [(*app).refs_page, (*app).search_page, (*app).help_page, (*app).sysmon_page] {
        if !page.is_null() {
            after = after.max(gtk::gtk_notebook_page_num(nb, page));
        }
    }
    gtk::gtk_notebook_insert_page(nb, dt.page, dt.label, after + 1);
    (*app).disk_usage_page = dt.page;
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

/// Take the page out of the notebook with its tab: an owned ref, or NULL
unsafe fn detach_page(app: *mut AppData) -> *mut Widget {
    let page = (*app).disk_usage_page;
    if page.is_null() || (*app).notebook.is_null() {
        return null_mut();
    }
    let root = gtk::gtk_widget_get_root(page);
    let focus = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
    if !focus.is_null() && gtk::gtk_widget_is_ancestor(focus, page) != 0 {
        gtk::gtk_root_set_focus(root, null_mut());
    }
    gobject::g_object_ref(page.cast());
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let n = gtk::gtk_notebook_page_num(nb, page);
    (*app).disk_usage_page = null_mut();
    if n >= 0 {
        gtk::gtk_notebook_remove_page(nb, n);
    }
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    page
}

unsafe fn small_label(css: &CStr) -> *mut Widget {
    let l = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(l.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(l.cast(), pango::PANGO_ELLIPSIZE_MIDDLE);
    gtk::gtk_widget_add_css_class(l, css.as_ptr());
    l
}

unsafe fn header_button(bar: *mut Widget, icon: &CStr, tip: &CStr, handler: ClickedHandler, dt: *mut DiskUsageTab)
                        -> *mut Widget {
    let b = icon_button_new(icon.as_ptr(), tip.as_ptr());
    connect(b.cast(), c"clicked", callback!(handler, ClickedHandler), dt.cast());
    gtk::gtk_box_append(bar.cast(), b);
    b
}

/// A paned of start and end, end keeping its size when resize_end is FALSE
unsafe fn paned(orientation: gtk::GtkOrientation, start: *mut Widget, end: *mut Widget, resize_end: bool)
                -> *mut Widget {
    let p = gtk::gtk_paned_new(orientation);
    paned_use_thin_handle(p);
    gtk::gtk_paned_set_start_child(p.cast(), start);
    gtk::gtk_paned_set_resize_start_child(p.cast(), 1);
    gtk::gtk_paned_set_shrink_start_child(p.cast(), 0);
    gtk::gtk_paned_set_end_child(p.cast(), end);
    gtk::gtk_paned_set_resize_end_child(p.cast(), resize_end as Gboolean);
    gtk::gtk_paned_set_shrink_end_child(p.cast(), 0);
    p
}

unsafe fn ensure_page(app: *mut AppData) -> *mut DiskUsageTab {
    let dt = tab_state(app);
    if !dt.is_null() || (*app).notebook.is_null() {
        return dt;
    }
    ensure_css();
    let page = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    let dt = Box::into_raw(Box::new(DiskUsageTab {
        app, page, label: null_mut(), title: null_mut(), up: null_mut(), refresh: null_mut(), stop: null_mut(),
        include: null_mut(), progress: null_mut(), status: null_mut(), current: null_mut(), list: null_mut(),
        stats: null_mut(), views: null_mut(), split: null_mut(), split_set: false, stats_set: false,
        root: null_mut(), scan: null_mut(), git: None, filter: GIT_FILTER_NONE, scan_mode: GIT_FILTER_NONE,
        running: null_mut(), quiet: false, excluded: Vec::new(), cancel: null_mut(), shown: null_mut(), timer: 0,
        started: 0, elapsed: 0,
    }));
    let d = &mut *dt;
    gtk::gtk_widget_add_css_class(page, c"disk-usage".as_ptr());
    gtk::gtk_widget_set_hexpand(page, 1);
    gtk::gtk_widget_set_vexpand(page, 1);

    // Header: title, folder, buttons
    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    gtk::gtk_widget_add_css_class(bar, c"du-header".as_ptr());
    gtk::gtk_box_append(bar.cast(), icon_label_new(c"drive-harddisk".as_ptr(), tr("Disk Usage").as_ptr()));
    d.title = small_label(c"du-title");
    gtk::gtk_widget_set_hexpand(d.title, 1);
    gtk::gtk_box_append(bar.cast(), d.title);
    d.up = header_button(bar, c"pan-up", &tr("Parent Folder (Backspace / Left)"), on_up_clicked, dt);
    d.refresh = header_button(bar, c"view-refresh", &tr("Read Again (F5)"), on_refresh_clicked, dt);
    d.include = header_button(bar, c"edit-undo", &tr("Include the Excluded Entries Again"), on_include_clicked, dt);
    gtk::gtk_widget_set_visible(d.include, 0);
    d.stop = icon_button_new(c"process-stop".as_ptr(), tr("Stop Reading (Escape)").as_ptr());
    icon_button_set_content(d.stop, c"process-stop".as_ptr(), tr("Stop").as_ptr()); // not taken for the close button
    connect(d.stop.cast(), c"clicked", callback!(on_stop_clicked, ClickedHandler), dt.cast());
    gtk::gtk_box_append(bar.cast(), d.stop);
    header_button(bar, c"window-close", &tr("Close Disk Usage"), on_close_clicked, dt);
    gtk::gtk_box_append(page.cast(), bar);

    d.progress = gtk::gtk_progress_bar_new();
    gtk::gtk_progress_bar_set_show_text(d.progress.cast(), 1);
    gtk::gtk_progress_bar_set_pulse_step(d.progress.cast(), 0.05);
    gtk::gtk_box_append(page.cast(), d.progress);
    d.status = small_label(c"du-status");
    gtk::gtk_label_set_ellipsize(d.status.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_add_css_class(d.status, c"du-num".as_ptr());
    gtk::gtk_box_append(page.cast(), d.status);
    d.current = small_label(c"du-current");
    gtk::gtk_box_append(page.cast(), d.current);

    let handlers = DiskUsageListHandlers { activate: Some(on_row_activate), up: Some(on_row_up),
                                           reveal: Some(on_row_reveal), exclude: Some(on_row_exclude),
                                           selected: Some(on_row_selected), data: dt.cast() };
    d.list = to_c(disk_usage_list_new(app, Some(&handlers)));
    let view_handlers = DiskUsageViewsHandlers { selected: Some(on_map_selected), open: Some(on_map_open),
                                                 reveal: Some(on_row_reveal), up: Some(on_row_up),
                                                 search: Some(on_group_search), data: dt.cast() };
    d.views = to_c(disk_usage_views_new(Some(&view_handlers)));
    // The list over the views, both resizable
    d.split = paned(gtk::GTK_ORIENTATION_VERTICAL, d.list, d.views, true);
    connect(d.split.cast(), c"notify::max-position", callback!(on_split_sized, NotifyHandler), dt.cast());
    gtk::gtk_widget_set_size_request(d.split, BREAKDOWN_MIN_WIDTH, -1);
    d.stats = to_c(disk_usage_stats_new(Some(on_row_reveal), Some(on_stats_filter), Some(on_group_search), dt.cast()));
    gtk::gtk_widget_set_size_request(d.stats, STATS_MIN_WIDTH, -1);
    // The breakdown takes the room, the statistics keep their width
    let body = paned(gtk::GTK_ORIENTATION_HORIZONTAL, d.split, d.stats, false);
    gtk::gtk_widget_set_vexpand(body, 1);
    connect(body.cast(), c"notify::max-position", callback!(on_body_sized, NotifyHandler), dt.cast());
    gtk::gtk_box_append(page.cast(), body);

    let keys = gtk::gtk_event_controller_key_new();
    connect(keys.cast(), c"key-pressed", callback!(on_page_key, KeyHandler), dt.cast());
    gtk::gtk_widget_add_controller(page, keys);
    gobject::g_object_set_data_full(page.cast(), PAGE_KEY.as_ptr(), dt.cast(), Some(tab_free));

    d.label = gobject::g_object_ref(icon_label_new(c"drive-harddisk".as_ptr(), tr("Disk Usage").as_ptr()).cast())
        .cast();
    let mclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(mclick.cast(), gdk::GDK_BUTTON_MIDDLE as c_uint);
    connect(mclick.cast(), c"released", callback!(on_label_middle_click, ReleasedHandler), dt.cast());
    gtk::gtk_widget_add_controller(d.label, mclick.cast());

    insert_page(app, d);
    dt
}

/// Analyse path (a folder) in the tab, opened when needed and shown; the
/// focus goes into it
///
/// # Safety
/// `app` is NULL or the application's data; `path` NULL or a C string.
pub unsafe extern "C" fn disk_usage_tab_show(app: *mut AppData, path: *const c_char) {
    if app.is_null() || path.is_null() {
        return;
    }
    let dt = ensure_page(app);
    if dt.is_null() {
        return;
    }
    let dt = &mut *dt;
    if gffi::g_strcmp0(dt.root, path) != 0 {
        // another folder
        for p in dt.excluded.drain(..) {
            gffi::g_free(p.cast());
        }
        dt.filter = GIT_FILTER_NONE;
    }
    gffi::g_free(dt.root.cast());
    dt.root = gffi::g_strdup(path);
    start_scan(dt, false);
    // The preview panel holds the tab: show it when hidden
    if !(*app).viewer_box.is_null() && gtk::gtk_widget_get_visible((*app).viewer_box) == 0 {
        app_layout_begin(app);
        gtk::gtk_widget_set_visible((*app).viewer_box, 1);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, dt.page));
    if let Some(view) = disk_usage_list_view(&borrow_c(dt.list)) {
        gtk4::prelude::WidgetExt::grab_focus(&view);
    }
}

/// Close the tab if it is the current page of the preview notebook
/// (Ctrl+W). Returns TRUE if it was closed.
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn disk_usage_tab_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() || (*app).disk_usage_page.is_null() || (*app).notebook.is_null() {
        return 0;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    if gtk::gtk_notebook_get_current_page(nb) != gtk::gtk_notebook_page_num(nb, (*app).disk_usage_page) {
        return 0;
    }
    if gtk::gtk_widget_get_mapped((*app).disk_usage_page) == 0 {
        return 0;
    }
    close_page(app);
    1
}

/// Workspace switch: the tab of the workspace left is put aside
///
/// # Safety
/// `app` and `ws` are NULL or valid.
pub unsafe extern "C" fn disk_usage_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let page = detach_page(app);
    if page.is_null() {
        return;
    }
    if !(*ws).disk_usage_page.is_null() {
        gobject::g_object_unref((*ws).disk_usage_page.cast());
    }
    (*ws).disk_usage_page = page;
}

/// Workspace switch: the tab of the workspace shown comes back
///
/// # Safety
/// `app` and `ws` are NULL or valid.
pub unsafe extern "C" fn disk_usage_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).disk_usage_page.is_null() {
        return;
    }
    let page = std::mem::replace(&mut (*ws).disk_usage_page, null_mut());
    let dt = gobject::g_object_get_data(page.cast(), PAGE_KEY.as_ptr()) as *mut DiskUsageTab;
    if !dt.is_null() && !(*app).notebook.is_null() && (*app).disk_usage_page.is_null() {
        insert_page(app, &*dt);
    }
    gobject::g_object_unref(page.cast());
}

/// A workspace is removed: its tab goes
///
/// # Safety
/// `app` and `ws` are NULL or valid.
pub unsafe extern "C" fn disk_usage_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let a = &mut *app;
    if a.current_ws >= 0 && a.current_ws < a.num_workspaces
       && std::ptr::eq(ws, &a.workspaces[a.current_ws as usize]) {
        let page = detach_page(app);
        if !page.is_null() {
            let dt = gobject::g_object_get_data(page.cast(), PAGE_KEY.as_ptr()) as *mut DiskUsageTab;
            if !dt.is_null() {
                stop_scan(&*dt);
            }
            gobject::g_object_unref(page.cast());
        }
    }
    if !(*ws).disk_usage_page.is_null() {
        let dt = gobject::g_object_get_data((*ws).disk_usage_page.cast(), PAGE_KEY.as_ptr()) as *mut DiskUsageTab;
        if !dt.is_null() {
            stop_scan(&*dt);
        }
        gobject::g_object_unref((*ws).disk_usage_page.cast());
        (*ws).disk_usage_page = null_mut();
    }
}
