//! The Disk Usage tab (diskuse/disk_usage_tab.rs): the room a folder and
//! everything below it take, in a page of the preview notebook. The tree is
//! read in a worker thread (disk_scan) with a progress bar and the folders
//! done so far; then its breakdown (disk_usage_list) goes down into the
//! folders and back up, the statistics (disk_usage_stats) beside it, the
//! views (disk_usage_views) under it.

use super::disk_usage_charts::DiskUsageSearchFn;
use super::disk_usage_list::{disk_usage_list_clear, disk_usage_list_new, disk_usage_list_select,
                             disk_usage_list_selected_name, disk_usage_list_show_folder, disk_usage_list_show_progress,
                             disk_usage_list_view, DiskUsageListFns};
use super::disk_usage_stats::{disk_usage_stats_new, disk_usage_stats_show};
use super::disk_usage_views::{disk_usage_views_new, disk_usage_views_next, disk_usage_views_select,
                              disk_usage_views_show};
use super::disk_usage_wheel::DiskUsageWheelHandlers;
use crate::core::app_events::{app_emit, app_layout_begin, app_notice};
use crate::core::app_events::{APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_REBUILT, APP_EVENT_RUN_DEEP_SEARCH};
use crate::core::app_types::{App, DeepSearchRequest, VirtualLayout};
use crate::core::disk_scan::{DiskFolder, DiskProgress, DiskScan};
use crate::core::disk_stats::disk_format_files;
use crate::core::remote_path;
use crate::explorer::file_list_nav::reveal_path_in_tree;
use crate::gettext::{ntr, tr};
use crate::git::git_filter::{git_filter_apply, GitFilter};
use crate::git::git_space::{git_space_compute, GitSpace};
use crate::git::git_tab::git_tab_page;
use crate::gtk_glue::{borrow_c, rust_data, set_rust_data};
use crate::theme::icons::{icon_button, icon_button_content, icon_label};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route::{focus_route_return, focus_route_return_target};
use crate::widgets::panels::paned_use_thin_handle;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::translate::from_glib_none;
use gtk4::pango::EllipsizeMode;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, CStr, CString};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

type Gboolean = glib::ffi::gboolean;

const PAGE_KEY: &str = "lookin-disk-usage-tab";
/// progress shown again while the tree is read
const TICK_MS: u64 = 200;
/// the statistics at first
const STATS_WIDTH: c_int = 380;
/// and in a narrow panel
const STATS_MIN_WIDTH: c_int = 200;
/// the list and its views: what gives way last
const BREAKDOWN_MIN_WIDTH: c_int = 270;

// GitFilterMode
use crate::git::git_filter::{GIT_FILTER_NONE, GIT_FILTER_REPO};

/// One reading of the tree: made here, run by a worker thread, given back
struct ScanJob {
    scan: DiskScan,
    /// the room of its work tree, None outside one or filtered
    git: Option<GitSpace>,
    /// the files to read
    mode: c_int,
    /// read through the filter of mode, else every file
    filtered: bool,
    /// a filter asked outside a work tree: every file read
    dropped: bool,
}

struct Widgets {
    /// the notebook page (app->disk_usage_page)
    page: glib::WeakRef<gtk4::Box>,
    /// tab label (kept while the page is detached)
    label: gtk4::Widget,
    /// header: the folder analysed
    title: gtk4::Label,
    up: gtk4::Button,
    refresh: gtk4::Button,
    stop: gtk4::Button,
    /// the excluded entries back in
    include: gtk4::Button,
    /// while the tree is read
    progress: gtk4::ProgressBar,
    /// counters, then the summary
    status: gtk4::Label,
    /// folder being read, then the folder shown
    current: gtk4::Label,
    list: gtk4::Widget,
    stats: gtk4::Widget,
    views: gtk4::Widget,
}

struct DiskUsageTab {
    app: App,
    w: Widgets,
    split_set: Cell<bool>,
    stats_set: Cell<bool>,
    /// folder analysed
    root: RefCell<CString>,
    /// the tree read, None while it is read
    scan: RefCell<Option<Rc<RefCell<DiskScan>>>>,
    /// the room of its work tree, None outside one
    git: RefCell<Option<GitSpace>>,
    /// the files asked (a git row of the statistics)
    filter: Cell<c_int>,
    /// the files the tree read holds
    scan_mode: Cell<c_int>,
    /// the progress of the scan being read
    running: RefCell<Option<Arc<DiskProgress>>>,
    /// the reading running keeps the tree read shown
    quiet: Cell<bool>,
    /// full paths left out of the calculation
    excluded: RefCell<Vec<CString>>,
    cancel: RefCell<Option<gio::Cancellable>>,
    /// folder of the breakdown, in scan's tree
    shown: RefCell<Option<DiskFolder>>,
    timer: RefCell<Option<glib::SourceId>>,
    /// monotonic time the reading started
    started: Cell<i64>,
    /// how long it took (microseconds)
    elapsed: Cell<i64>,
}

type Tab = Rc<DiskUsageTab>;

impl Drop for DiskUsageTab {
    fn drop(&mut self) {
        if let Some(id) = self.timer.take() {
            id.remove();
        }
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
    }
}

impl DiskUsageTab {
    fn is_running(&self) -> bool {
        self.running.borrow().is_some()
    }

    /// The tree read
    fn tree(&self) -> Option<Rc<RefCell<DiskScan>>> {
        self.scan.borrow().clone()
    }

    /// The folder of the breakdown
    fn folder(&self) -> Option<DiskFolder> {
        self.shown.borrow().clone()
    }
}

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

/// A translated text
fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// format with its arguments: %1$s, %2$u... by number, then %s and %u in turn
fn fill(format: &CStr, args: &[&str]) -> String {
    let mut out = format.to_string_lossy().into_owned();
    for (i, a) in args.iter().enumerate() {
        for conv in ["s", "u"] {
            out = out.replace(&format!("%{}${}", i + 1, conv), a);
        }
    }
    for a in args {
        match (out.find("%s"), out.find("%u")) {
            (Some(i), Some(j)) => out.replace_range(i.min(j)..i.min(j) + 2, a),
            (Some(i), None) | (None, Some(i)) => out.replace_range(i..i + 2, a),
            (None, None) => break,
        }
    }
    out
}

/// "1.2 s", "2 min 05 s" (the number written in the locale, as printf())
fn format_duration(us: i64) -> String {
    let s = us as f64 / glib::ffi::G_USEC_PER_SEC as f64;
    // SAFETY: the formats take a double, then two unsigned ints; the new
    // string taken
    let text = unsafe {
        if s < 60.0 {
            glib::ffi::g_strdup_printf(tr("%.1f s").as_ptr(), s)
        } else {
            let total = s as std::ffi::c_uint;
            glib::ffi::g_strdup_printf(tr("%u min %02u s").as_ptr(), total / 60, total % 60)
        }
    };
    take_text(text)
}

/// A new C string as text
fn take_text(p: *mut c_char) -> String {
    // SAFETY: NULL or a new string, taken here
    String::from_utf8_lossy(&unsafe { crate::glib::take(p) }.unwrap_or_default()).into_owned()
}

/// "12840 files · 1022 folders · 3.4 GB"
fn counters_text(files: u64, dirs: u64, size: u64) -> String {
    // TRANSLATORS: %s is a number of folders
    let d = fill(&ntr("%s folder", "%s folders", dirs), &[&dirs.to_string()]);
    format!("{} · {} · {}", disk_format_files(files), d, glib::format_size(size))
}

/// Set the text of label when it changes
fn set_label(label: &gtk4::Label, text: &str) {
    if label.text() != text {
        label.set_text(text);
    }
}

/// path as shown: machine:path for a remote machine
fn display(app: App, path: &[u8]) -> String {
    String::from_utf8_lossy(&remote_path::display(app, path)).into_owned()
}

/// The header buttons for what can be done now
fn sync_buttons(dt: &DiskUsageTab) {
    dt.w.up.set_sensitive(dt.folder().is_some_and(|f| f.parent().is_some()));
    dt.w.stop.set_visible(dt.is_running());
    dt.w.refresh.set_visible(!dt.is_running());
    let excluded = dt.excluded.borrow();
    let n = excluded.len();
    dt.w.include.set_visible(n > 0);
    if n > 0 {
        // TRANSLATORS: %s is a number of files and folders excluded from the calculation
        let text = fill(&ntr("%s excluded", "%s excluded", n as u64), &[&n.to_string()]);
        icon_button_content(&dt.w.include, c"edit-undo", Some(&crate::glib::cstring(text.as_bytes())));
        let mut tip = tr("Include the Excluded Entries Again").into_bytes();
        for p in excluded.iter() {
            tip.push(b'\n');
            tip.extend_from_slice(p.to_bytes());
        }
        dt.w.include.set_tooltip_text(Some(&String::from_utf8_lossy(&tip)));
    }
}

/// While the tree is read: the bar, the counters, the folders done so far
fn show_progress(dt: &DiskUsageTab) {
    let Some(snap) = dt.running.borrow().as_ref().map(|p| p.snapshot()) else { return };
    let bar = &dt.w.progress;
    if snap.fs_used > 0 {
        // The root of a filesystem: its used space is where the reading ends
        bar.set_fraction((snap.disk as f64 / snap.fs_used as f64).clamp(0.0, 1.0));
        // TRANSLATORS: bytes read so far, of the bytes used on the filesystem
        let text = fill(&tr("%1$s of %2$s used on this filesystem"),
                        &[&glib::format_size(snap.disk), &glib::format_size(snap.fs_used)]);
        bar.set_text(Some(&text));
    } else if snap.top_total > 0 {
        bar.set_fraction(snap.top_done as f64 / snap.top_total as f64);
        // TRANSLATORS: folders of the analysed folder read in full, of all of them
        let text = fill(&tr("%1$u of %2$u folders"), &[&snap.top_done.to_string(), &snap.top_total.to_string()]);
        bar.set_text(Some(&text));
    } else {
        bar.pulse();
        bar.set_text(None);
    }
    if !dt.quiet.get() {
        let counters = counters_text(snap.files, snap.dirs, snap.size);
        let time = format_duration(glib::monotonic_time() - dt.started.get());
        set_label(&dt.w.status, &format!("{counters} · {time}"));
        set_label(&dt.w.current, &display(dt.app, snap.current.as_deref().unwrap_or_default()));
        let root = dt.root.borrow().clone();
        disk_usage_list_show_progress(&dt.w.list, &root, &snap);
    }
}

/// The summary of the tree read, under the header
fn show_summary(dt: &DiskUsageTab) {
    let Some(scan) = dt.tree() else { return };
    let scan = scan.borrow();
    let st = scan.stats();
    // TRANSLATORS: counts and size, the room taken on disk, the time of the reading
    let mut text = fill(&tr("%1$s (%2$s on disk) · read in %3$s"),
                        &[&counters_text(st.n_files, st.n_dirs, st.size), &glib::format_size(st.disk),
                          &format_duration(dt.elapsed.get())]);
    if st.n_errors > 0 {
        // TRANSLATORS: %s is a number of entries that could not be read
        let part = fill(&ntr("%s unreadable", "%s unreadable", st.n_errors), &[&st.n_errors.to_string()]);
        text.push_str(" · ");
        text.push_str(&part);
    }
    if st.n_excluded > 0 {
        // TRANSLATORS: %s is a number of entries excluded from the calculation
        let part = fill(&ntr("%s excluded", "%s excluded", st.n_excluded), &[&st.n_excluded.to_string()]);
        text.push_str(" · ");
        text.push_str(&part);
    }
    if dt.scan_mode.get() != GIT_FILTER_NONE {
        text.push_str(" · ");
        let what = if dt.scan_mode.get() == GIT_FILTER_REPO {
            tr_text("repository files only")
        } else {
            tr_text("ignored files only")
        };
        text.push_str(&what);
    }
    if scan.cancelled() {
        text.push_str(" · ");
        text.push_str(&tr_text("stopped before the end"));
    }
    set_label(&dt.w.status, &text);
}

/// Show the statistics of the tree read
fn show_stats(dt: &DiskUsageTab) {
    let git = dt.git.borrow();
    let scan = dt.tree();
    let scan = scan.as_ref().map(|s| s.borrow());
    disk_usage_stats_show(&dt.w.stats, scan.as_deref(), git.as_ref(), dt.scan_mode.get());
}

/// Show a folder of the tree read, the row named select selected
fn show_folder(dt: &DiskUsageTab, folder: &DiskFolder, select: Option<&CStr>) {
    dt.shown.replace(Some(folder.clone()));
    disk_usage_list_show_folder(&dt.w.list, folder, select);
    disk_usage_views_show(&dt.w.views, Some(folder), dt.scan_mode.get() == GIT_FILTER_NONE);
    let selected = disk_usage_list_selected_name(&dt.w.list);
    disk_usage_views_select(&dt.w.views, selected.as_deref());
    // machine:path, not the local folder
    set_label(&dt.w.current, &display(dt.app, &folder.path()));
    sync_buttons(dt);
}

/// The worker: the filter, the tree, the room of its work tree
fn scan_thread(job: &mut ScanJob, cancel: &gio::Cancellable) {
    if job.mode != GIT_FILTER_NONE {
        if let Some(filter) = GitFilter::new(job.scan.root_path(), job.mode, Some(cancel)) {
            git_filter_apply(filter, &mut job.scan);
            job.filtered = true;
        }
        job.dropped = !job.filtered && !cancel.is_cancelled();
    }
    job.scan.run(Some(cancel));
    if !job.scan.cancelled() && !job.filtered {
        job.git = git_space_compute(&job.scan, Some(cancel));
    }
}

/// The room of the work tree read, its top as shown
fn adopt_git(dt: &DiskUsageTab, mut git: Option<GitSpace>) {
    if let Some(git) = &mut git {
        // not the local folder
        git.top_shown = Some(crate::glib::cstring(display(dt.app, git.top.to_bytes()).as_bytes()));
    }
    dt.git.replace(git);
}

/// The tree adopted from the job, with its mode and the time it took
fn adopt_scan(dt: &DiskUsageTab, job: ScanJob) -> Rc<RefCell<DiskScan>> {
    let scan = Rc::new(RefCell::new(job.scan));
    dt.scan.replace(Some(scan.clone()));
    adopt_git(dt, job.git);
    dt.scan_mode.set(if job.filtered { job.mode } else { GIT_FILTER_NONE });
    dt.elapsed.set(glib::monotonic_time() - dt.started.get());
    scan
}

fn scan_done(dt: &DiskUsageTab, job: ScanJob) {
    if !dt.running.borrow().as_ref().is_some_and(|p| Arc::ptr_eq(p, &job.scan.progress())) {
        return; // replaced
    }
    dt.running.replace(None);
    if let Some(id) = dt.timer.take() {
        id.remove();
    }
    dt.w.progress.set_visible(false);
    if job.dropped {
        dt.filter.set(GIT_FILTER_NONE); // not a work tree (any more)
    }
    let quiet = dt.quiet.replace(false) && dt.scan.borrow().is_some();
    if quiet && job.scan.cancelled() {
        // stopped: the tree read stays
        dt.filter.set(dt.scan_mode.get());
        sync_buttons(dt);
        return;
    }
    // The new tree in place of the old one, on the same folder
    let path = dt.folder().filter(|_| quiet).map(|f| f.path());
    let select = disk_usage_list_selected_name(&dt.w.list);
    let scan = adopt_scan(dt, job);
    show_summary(dt);
    show_stats(dt);
    let id = path.and_then(|p| scan.borrow().find(&p));
    let folder = id.map_or_else(|| DiskFolder::root(&scan), |id| DiskFolder::new(&scan, id));
    show_folder(dt, &folder, select.as_deref());
}

/// Stop the reading, if one runs (what was read so far is kept)
fn stop_scan(dt: &DiskUsageTab) {
    if dt.is_running() {
        if let Some(cancel) = &*dt.cancel.borrow() {
            cancel.cancel();
        }
    }
}

/// Read the tree of dt.root again, from the start, without the excluded
/// entries; quiet: the tree read stays shown until the new one is read (the
/// progress bar only)
fn start_scan(dt: &Tab, quiet: bool) {
    let cancel = gio::Cancellable::new();
    if let Some(old) = dt.cancel.replace(Some(cancel.clone())) {
        old.cancel();
    }
    dt.quiet.set(quiet && dt.scan.borrow().is_some());
    if !dt.quiet.get() {
        disk_usage_list_clear(&dt.w.list);
        disk_usage_stats_show(&dt.w.stats, None, None, GIT_FILTER_NONE);
        disk_usage_views_show(&dt.w.views, None, false);
        dt.shown.replace(None);
        dt.scan.replace(None);
        dt.git.replace(None);
    }

    let root = dt.root.borrow().clone();
    let mut scan = DiskScan::new(root.to_bytes(), true);
    for p in dt.excluded.borrow().iter() {
        scan.exclude(p.to_bytes());
    }
    dt.running.replace(Some(scan.progress()));
    dt.started.set(glib::monotonic_time());
    let mut job = ScanJob { scan, git: None, mode: dt.filter.get(), filtered: false, dropped: false };
    let weak = Rc::downgrade(dt);
    glib::MainContext::default().spawn_local(async move {
        let worker = gio::spawn_blocking(move || {
            scan_thread(&mut job, &cancel);
            job
        });
        let Ok(job) = worker.await else { return };
        if let Some(dt) = weak.upgrade() {
            scan_done(&dt, job);
        }
    });

    dt.w.progress.set_fraction(0.0);
    dt.w.progress.set_visible(true);
    if !dt.quiet.get() {
        let shown = display(dt.app, root.to_bytes());
        set_label(&dt.w.title, &shown);
        dt.w.title.set_tooltip_text(Some(&shown));
        set_label(&dt.w.status, &tr_text("Reading…"));
        set_label(&dt.w.current, &shown);
    }
    if dt.timer.borrow().is_none() {
        let weak = Rc::downgrade(dt);
        let id = glib::timeout_add_local(Duration::from_millis(TICK_MS), move || {
            let Some(dt) = weak.upgrade() else { return glib::ControlFlow::Break };
            if !dt.is_running() {
                dt.timer.take();
                return glib::ControlFlow::Break;
            }
            show_progress(&dt);
            glib::ControlFlow::Continue
        });
        dt.timer.replace(Some(id));
    }
    sync_buttons(dt);
}

// The breakdown's rows

/// A file shown in the explorer, which takes the focus
fn reveal(dt: &DiskUsageTab, path: &CStr) {
    // SAFETY: the application's data, alive as long as the tab; a C string
    unsafe {
        reveal_path_in_tree(dt.app, path.as_ptr());
        if dt.app.tree_view.is_set() {
            borrow_c(dt.app.tree_view.ptr()).grab_focus();
        }
    }
}

fn on_row_activate(dt: &DiskUsageTab, folder: Option<&DiskFolder>, path: Option<&CStr>) {
    if let Some(folder) = folder {
        show_folder(dt, folder, None);
    } else if let Some(path) = path {
        if crate::glib::path_from_bytes(path.to_bytes()).is_dir() {
            // SAFETY: the application's data, a C string
            unsafe { app_notice(dt.app, tr("The folders open once the whole tree is read").as_ptr(), 0) };
        } else {
            reveal(dt, path);
        }
    }
}

/// Exclude path from the calculation: out of the tree read at once (its
/// sizes), then the tree read again without it (its statistics); while
/// the first reading runs, it starts again without it
fn on_row_exclude(dt: &Tab, path: Option<&CStr>) {
    let Some(path) = path else { return };
    {
        let mut excluded = dt.excluded.borrow_mut();
        if excluded.iter().any(|p| p.as_c_str() == path) {
            return;
        }
        excluded.push(path.to_owned());
    }
    let Some(scan) = dt.tree() else {
        start_scan(dt, false);
        return;
    };
    if let Some(folder) = dt.folder() {
        let removed = scan.borrow_mut().remove(path.to_bytes());
        if removed {
            show_summary(dt);
            show_stats(dt);
            show_folder(dt, &folder, None);
        }
    }
    start_scan(dt, true);
}

fn go_up(dt: &DiskUsageTab) {
    let Some(shown) = dt.folder() else { return };
    let Some(parent) = shown.parent() else { return };
    let name = crate::glib::cstring(&shown.read(|_, n| n.name.clone()));
    show_folder(dt, &parent, Some(&name));
}

fn is_dir_separator(c: u8) -> bool {
    c == b'/'
}

/// The entries excluded below folder as Deep Search patterns from it
/// ("/build, /a/b.c"), None when none. A name holding a comma or a
/// wildcard cannot be written as a pattern: it is searched.
fn excluded_patterns(dt: &DiskUsageTab, folder: &[u8]) -> Option<CString> {
    let mut len = folder.len();
    while len > 1 && is_dir_separator(folder[len - 1]) {
        len -= 1;
    }
    let mut out: Vec<u8> = Vec::new();
    for p in dt.excluded.borrow().iter() {
        let path = p.to_bytes();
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
    (!out.is_empty()).then(|| crate::glib::cstring(&out))
}

/// A group of the statistics or the histograms clicked: its files in the
/// Deep Search tab, without the entries excluded here
fn on_group_search(dt: &DiskUsageTab, mut request: DeepSearchRequest) {
    let Some(folder) = &request.folder else { return };
    request.exclude = excluded_patterns(dt, folder.to_bytes());
    dt.app.deep_search_request.replace(Some(request));
    app_emit(dt.app, APP_EVENT_RUN_DEEP_SEARCH);
    dt.app.deep_search_request.replace(None);
}

// Header buttons and keys

/// The excluded entries back in: the tree read again with them
fn on_include_clicked(dt: &Tab) {
    dt.excluded.borrow_mut().clear();
    start_scan(dt, true);
}

/// A row of the git statistics clicked: read the files of mode only
/// (GIT_FILTER_NONE: every file)
fn on_stats_filter(dt: &Tab, mode: c_int) {
    if mode == dt.filter.get() {
        return;
    }
    dt.filter.set(mode);
    sync_buttons(dt);
    start_scan(dt, true);
}

fn on_page_key(dt: &Tab, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    let mods = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK;
    if state.intersects(mods) {
        return glib::Propagation::Proceed;
    }
    if keyval == gdk::Key::F5 {
        if !dt.is_running() {
            start_scan(dt, false);
        }
        return glib::Propagation::Stop;
    }
    if keyval == gdk::Key::Escape && dt.is_running() {
        stop_scan(dt);
        return glib::Propagation::Stop;
    }
    if keyval == gdk::Key::v {
        disk_usage_views_next(&dt.w.views);
        return glib::Propagation::Stop;
    }
    glib::Propagation::Proceed
}

// The page

/// The state of the tab of a page
fn page_state(page: &gtk4::Widget) -> Option<Tab> {
    rust_data::<_, DiskUsageTab>(page, PAGE_KEY)
}

/// The state of the tab shown in the notebook, None without one
fn tab_state(app: App) -> Option<Tab> {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let page = app.disk_usage_page.ptr();
        if page.is_null() {
            return None;
        }
        page_state(&borrow_c(page))
    }
}

/// The preview notebook
fn notebook(app: App) -> Option<gtk4::Notebook> {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let nb = app.notebook.ptr();
        (!nb.is_null()).then(|| from_glib_none(nb.cast::<gtk4::ffi::GtkNotebook>()))
    }
}

fn close_page(app: App) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if !app.disk_usage_page.is_set() {
            return;
        }
        let Some(nb) = notebook(app) else { return };
        let Some(closed) = app.disk_usage_page.get() else { return };
        if let Some(dt) = page_state(&closed) {
            stop_scan(&dt);
        }
        let focus_back = focus_route_return_target(app, closed.as_ptr());
        let num = nb.page_num(&closed);
        app.disk_usage_page.clear();
        if num.is_some() {
            nb.remove_page(num);
        }
        focus_route_return(app, focus_back, closed.as_ptr());
        drop(closed); // frees the state
        app_emit(app, APP_EVENT_CHROME_CHANGED);
    }
}

/// Put the page in the notebook: after the Git tab and the result pages
fn insert_page(app: App, page: &gtk4::Widget, label: &gtk4::Widget) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let Some(nb) = notebook(app) else { return };
        let num = |p: *mut gtk4::ffi::GtkWidget| if p.is_null() { None } else { nb.page_num(&*borrow_c(p)) };
        let git_page = git_tab_page(app);
        let mut after = if git_page.is_null() { 0 } else { num(git_page).map_or(-1, |n| n as c_int) };
        for page in [app.refs_page.ptr(), app.search_page.ptr(), app.help_page.ptr(), app.sysmon_page.ptr()] {
            after = after.max(num(page).map_or(-1, |n| n as c_int));
        }
        nb.insert_page(page, Some(label), Some((after + 1) as u32));
        app.disk_usage_page.set(Some(page));
        app_emit(app, APP_EVENT_CHROME_CHANGED);
    }
}

/// Take the page out of the notebook with its tab
fn detach_page(app: App) -> Option<gtk4::Widget> {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let page = app.disk_usage_page.ptr();
        if page.is_null() {
            return None;
        }
        let nb = notebook(app)?;
        let page: gtk4::Widget = from_glib_none(page);
        if let Some(root) = page.root() {
            if root.focus().is_some_and(|f| f.is_ancestor(&page)) {
                root.set_focus(None::<&gtk4::Widget>);
            }
        }
        let n = nb.page_num(&page);
        app.disk_usage_page.clear();
        if n.is_some() {
            nb.remove_page(n);
        }
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        Some(page)
    }
}

fn small_label(css: &str) -> gtk4::Label {
    let l = gtk4::Label::new(None);
    l.set_xalign(0.0);
    l.set_ellipsize(EllipsizeMode::Middle);
    l.add_css_class(css);
    l
}

/// A paned of start and end, end keeping its size when resize_end is false
fn paned(orientation: gtk4::Orientation, start: &impl IsA<gtk4::Widget>, end: &impl IsA<gtk4::Widget>,
         resize_end: bool) -> gtk4::Paned {
    let p = gtk4::Paned::new(orientation);
    paned_use_thin_handle(&p);
    p.set_start_child(Some(start));
    p.set_resize_start_child(true);
    p.set_shrink_start_child(false);
    p.set_end_child(Some(end));
    p.set_resize_end_child(resize_end);
    p.set_shrink_end_child(false);
    p
}

/// A closure running body with the tab (dt), while it lives
macro_rules! weak_fn {
    ($me:expr, |$dt:ident $(, $a:ident : $t:ty)*| $body:expr) => {{
        let me = $me.clone();
        move |$($a: $t),*| {
            if let Some($dt) = me.upgrade() {
                let $dt = &$dt;
                $body;
            }
        }
    }};
}

fn ensure_page(app: App) -> Option<Tab> {
    {
        if let Some(dt) = tab_state(app) {
            return Some(dt);
        }
        notebook(app)?;
        ensure_css();
        let page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let tab = Rc::new_cyclic(|me: &Weak<DiskUsageTab>| {
            page.add_css_class("disk-usage");
            page.set_hexpand(true);
            page.set_vexpand(true);

            // Header: title, folder, buttons
            let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            bar.add_css_class("du-header");
            bar.append(&icon_label(c"drive-harddisk", Some(&tr("Disk Usage"))));
            let title = small_label("du-title");
            title.set_hexpand(true);
            bar.append(&title);
            let header_button = |icon: &CStr, tip: &CStr, f: fn(&Tab)| {
                let b = icon_button(icon, Some(tip));
                let me = me.clone();
                b.connect_clicked(move |_| {
                    if let Some(dt) = me.upgrade() {
                        f(&dt);
                    }
                });
                bar.append(&b);
                b
            };
            let up = header_button(c"pan-up", &tr("Parent Folder (Backspace / Left)"), |dt| go_up(dt));
            let refresh = header_button(c"view-refresh", &tr("Read Again (F5)"), |dt| start_scan(dt, false));
            let include = header_button(c"edit-undo", &tr("Include the Excluded Entries Again"), on_include_clicked);
            include.set_visible(false);
            let stop = icon_button(c"process-stop", Some(&tr("Stop Reading (Escape)")));
            icon_button_content(&stop, c"process-stop", Some(&tr("Stop"))); // not taken for the close button
            let w = me.clone();
            stop.connect_clicked(move |_| {
                if let Some(dt) = w.upgrade() {
                    stop_scan(&dt);
                }
            });
            bar.append(&stop);
            header_button(c"window-close", &tr("Close Disk Usage"), |dt| close_page(dt.app));
            page.append(&bar);

            let progress = gtk4::ProgressBar::new();
            progress.set_show_text(true);
            progress.set_pulse_step(0.05);
            page.append(&progress);
            let status = small_label("du-status");
            status.set_ellipsize(EllipsizeMode::End);
            status.add_css_class("du-num");
            page.append(&status);
            let current = small_label("du-current");
            page.append(&current);

            let list = disk_usage_list_new(app, DiskUsageListFns {
                activate: Some(Box::new(weak_fn!(me, |dt, folder: Option<&DiskFolder>, path: Option<&CStr>| {
                    on_row_activate(dt, folder, path)
                }))),
                up: Some(Box::new(weak_fn!(me, |dt| go_up(dt)))),
                reveal: Some(Box::new(weak_fn!(me, |dt, path: Option<&CStr>| {
                    if let Some(path) = path {
                        reveal(dt, path);
                    }
                }))),
                exclude: Some(Box::new(weak_fn!(me, |dt, path: Option<&CStr>| on_row_exclude(dt, path)))),
                selected: Some(Box::new(weak_fn!(me, |dt, name: Option<&CStr>| {
                    disk_usage_views_select(&dt.w.views, if dt.shown.borrow().is_none() { None } else { name })
                }))),
            });
            let search: DiskUsageSearchFn = Rc::new(weak_fn!(me, |dt, r: DeepSearchRequest| on_group_search(dt, r)));
            let reveal_fn: Rc<dyn Fn(&CStr)> = Rc::new(weak_fn!(me, |dt, path: &CStr| reveal(dt, path)));
            let views = disk_usage_views_new(DiskUsageWheelHandlers {
                selected: Some(Rc::new(weak_fn!(me, |dt, name: &CStr| disk_usage_list_select(&dt.w.list, Some(name))))),
                open: Some(Rc::new(weak_fn!(me, |dt, folder: &DiskFolder| show_folder(dt, folder, None)))),
                reveal: Some(reveal_fn.clone()),
                up: Some(Rc::new(weak_fn!(me, |dt| go_up(dt)))),
            }, Some(search.clone()));
            // The list over the views, both resizable
            let split = paned(gtk4::Orientation::Vertical, &list, &views, true);
            let w = me.clone();
            split.connect_max_position_notify(move |split| {
                let Some(dt) = w.upgrade() else { return };
                let max = split.max_position();
                if dt.split_set.get() || max < 100 {
                    return;
                }
                dt.split_set.set(true);
                split.set_position(max / 2);
            });
            split.set_size_request(BREAKDOWN_MIN_WIDTH, -1);
            let stats = disk_usage_stats_new(Some(reveal_fn),
                                                  Some(Rc::new(weak_fn!(me, |dt, mode: c_int| on_stats_filter(dt, mode)))),
                                                  Some(search));
            stats.set_size_request(STATS_MIN_WIDTH, -1);
            // The breakdown takes the room, the statistics keep their width
            let body = paned(gtk4::Orientation::Horizontal, &split, &stats, false);
            body.set_vexpand(true);
            let w = me.clone();
            body.connect_max_position_notify(move |body| {
                let Some(dt) = w.upgrade() else { return };
                let max = body.max_position();
                if dt.stats_set.get() || max < 100 {
                    return;
                }
                dt.stats_set.set(true);
                body.set_position((max - STATS_WIDTH).max(max / 2));
            });
            page.append(&body);

            let keys = gtk4::EventControllerKey::new();
            let w = me.clone();
            keys.connect_key_pressed(move |_, keyval, _, state| {
                w.upgrade().map_or(glib::Propagation::Proceed, |dt| on_page_key(&dt, keyval, state))
            });
            page.add_controller(keys);

            let label: gtk4::Widget = icon_label(c"drive-harddisk", Some(&tr("Disk Usage"))).upcast();
            let mclick = gtk4::GestureClick::new();
            mclick.set_button(gdk::BUTTON_MIDDLE);
            let w = me.clone();
            mclick.connect_released(move |gesture, _, _, _| {
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                if let Some(dt) = w.upgrade() {
                    close_page(dt.app);
                }
            });
            label.add_controller(mclick);

            DiskUsageTab {
                app,
                w: Widgets { page: page.downgrade(), label, title, up, refresh, stop, include, progress, status, current,
                             list, stats, views },
                split_set: Cell::new(false),
                stats_set: Cell::new(false),
                root: RefCell::new(CString::default()),
                scan: RefCell::new(None),
                git: RefCell::new(None),
                filter: Cell::new(GIT_FILTER_NONE),
                scan_mode: Cell::new(GIT_FILTER_NONE),
                running: RefCell::new(None),
                quiet: Cell::new(false),
                excluded: RefCell::new(Vec::new()),
                cancel: RefCell::new(None),
                shown: RefCell::new(None),
                timer: RefCell::new(None),
                started: Cell::new(0),
                elapsed: Cell::new(0),
            }
        });
        set_rust_data(&page, PAGE_KEY, tab.clone());
        insert_page(app, page.upcast_ref(), &tab.w.label);
        Some(tab)
    }
}

/// Analyse path (a folder) in the tab, opened when needed and shown; the
/// focus goes into it
///
/// # Safety
/// `path` NULL or a C string.
pub unsafe fn disk_usage_tab_show(app: App, path: *const c_char) {
    if path.is_null() {
        return;
    }
    let Some(dt) = ensure_page(app) else { return };
    let path = CStr::from_ptr(path);
    if dt.root.borrow().as_c_str() != path {
        // another folder
        dt.excluded.borrow_mut().clear();
        dt.filter.set(GIT_FILTER_NONE);
    }
    dt.root.replace(path.to_owned());
    start_scan(&dt, false);
    // The preview panel holds the tab: show it when hidden
    if app.viewer_box.is_set() && !borrow_c(app.viewer_box.ptr()).get_visible() {
        app_layout_begin(app);
        borrow_c(app.viewer_box.ptr()).set_visible(true);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    if let (Some(nb), Some(page)) = (notebook(app), dt.w.page.upgrade()) {
        nb.set_current_page(nb.page_num(&page));
    }
    if let Some(view) = disk_usage_list_view(&dt.w.list) {
        view.grab_focus();
    }
}

/// Close the tab if it is the current page of the preview notebook
/// (Ctrl+W). Returns TRUE if it was closed.
pub fn disk_usage_tab_close_shown(app: App) -> Gboolean {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if !app.disk_usage_page.is_set() {
            return 0;
        }
        let Some(nb) = notebook(app) else { return 0 };
        let page = borrow_c(app.disk_usage_page.ptr());
        if nb.current_page() != nb.page_num(&*page) || !page.is_mapped() {
            return 0;
        }
        close_page(app);
        1
    }
}

/// Workspace switch: the tab of the workspace left is put aside
pub fn disk_usage_tab_workspace_hidden(app: App, ws: &VirtualLayout) {
    let Some(page) = detach_page(app) else { return };
    // the page held before is dropped
    ws.disk_usage_page.set(Some(page));
}

/// Workspace switch: the tab of the workspace shown comes back
pub fn disk_usage_tab_workspace_shown(app: App, ws: &VirtualLayout) {
    if !ws.disk_usage_page.is_set() {
        return;
    }
    let page: gtk4::Widget = ws.disk_usage_page.take().expect("a page held");
    if let Some(dt) = page_state(&page) {
        if app.notebook.is_set() && !app.disk_usage_page.is_set() {
            insert_page(app, &page, &dt.w.label);
        }
    }
}

/// A workspace is removed: its tab goes
pub fn disk_usage_tab_workspace_removed(app: App, ws: &VirtualLayout) {
    if app.current_ws.get() >= 0 && app.current_ws.get() < app.num_workspaces.get()
       && std::ptr::eq(ws, &app.workspaces[app.current_ws.get() as usize]) {
        if let Some(page) = detach_page(app) {
            if let Some(dt) = page_state(&page) {
                stop_scan(&dt);
            }
        }
    }
    if ws.disk_usage_page.is_set() {
        let page: gtk4::Widget = ws.disk_usage_page.take().expect("a page held");
        if let Some(dt) = page_state(&page) {
            stop_scan(&dt);
        }
    }
}
