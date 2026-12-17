//! The Statistics view of the Git tab (src/git/git_stats_view.h): how many
//! commits, by whom, over the last year (a square per day), by day of the
//! week and hour, by month (git_stats, git_stats_charts), then the files of
//! HEAD by language (git_code_view). The whole history is read on a worker
//! thread only while the view is on screen.
//!
//! Written on the C API of GTK, as the C was.

use crate::cmacros::{max, min};
use crate::core::app_types::AppData;
use crate::gettext::{ntr, tr, tr_static};
use crate::git::git_code_view::{git_code_view_cancel, git_code_view_new, git_code_view_set_root, git_code_view_widget,
                                GitCodeView};
use crate::git::git_stats::{git_stats_free, git_stats_read, GitAuthorStats, GitStats};
use crate::git::git_stats_charts::{git_stats_chart_new, git_stats_chart_set, GIT_CHART_CALENDAR, GIT_CHART_MONTHS,
                                   GIT_CHART_PUNCH};
use crate::glib::ptr_array_items;
use crate::theme::theme::theme_add_css;
use crate::widgets::focus_route::focus_route_mark_focus;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

/// Authors listed at most (the others are counted in a last line)
const AUTHORS_SHOWN: c_uint = 20;
/// Data of the view's widget: the GitStatsView, freed with it
const STATS_VIEW_KEY: &CStr = c"lookin-git-stats-view";

pub struct GitStatsView {
    _app: *mut AppData,
    /// the view (owns this struct)
    widget: *mut Widget,
    /// commits, authors, from when to when
    summary: *mut Widget,
    /// GitChartKind order
    charts: [*mut Widget; 3],
    /// GtkGrid of the authors
    authors: *mut Widget,
    /// the Languages section
    code: *mut GitCodeView,
    /// shown, or NULL
    stats: *mut GitStats,
    root: *mut c_char,
    cancellable: *mut gio::GCancellable,
    /// read when the view is shown
    stale: bool,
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
        theme_add_css(c".git-stats { padding: 6px 14px 14px 14px; }.git-stats .git-stats-title { color: @fg_strong; font-weight: 600; margin-top: 14px; }.git-stats .git-stats-summary { color: @fg_text; }.git-stats .git-chart { font-size: @size_small; }.git-stats .git-author { color: @fg_text; }.git-stats .git-author-dim { color: @fg_subtle; font-feature-settings: \"tnum\"; }".as_ptr());
    }
}

/// g_signal_connect() of a handler of any signature
unsafe fn connect<F>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) {
    let handler: unsafe extern "C" fn() = std::mem::transmute_copy(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn cancel_read(v: &mut GitStatsView) {
    if !v.cancellable.is_null() {
        gio::g_cancellable_cancel(v.cancellable);
        gobject::g_object_unref(v.cancellable.cast());
        v.cancellable = null_mut();
    }
}

unsafe fn month_of(time: i64) -> *mut c_char {
    let t = glib::g_date_time_new_from_unix_local(time);
    let text = if t.is_null() { null_mut() } else { glib::g_date_time_format(t, c"%Y-%m".as_ptr()) };
    if !t.is_null() {
        glib::g_date_time_unref(t);
    }
    if text.is_null() {
        glib::g_strdup(c"".as_ptr())
    } else {
        text
    }
}

unsafe fn cell(grid: *mut Widget, text: *const c_char, css_class: &CStr, col: c_int, row: c_int, right: bool)
               -> *mut Widget {
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(label.cast(), if right { 1.0 } else { 0.0 });
    gtk::gtk_widget_add_css_class(label, css_class.as_ptr());
    gtk::gtk_grid_attach(grid.cast(), label, col, row, 1, 1);
    label
}

/// One row per author, most commits first: name, commits and share, the
/// months of the first and the last commit
unsafe fn show_authors(v: &GitStatsView) {
    loop {
        let child = gtk::gtk_widget_get_first_child(v.authors);
        if child.is_null() {
            break;
        }
        gtk::gtk_grid_remove(v.authors.cast(), child);
    }
    let s = v.stats;
    if s.is_null() {
        return;
    }
    let s = &*s;
    let authors = ptr_array_items::<GitAuthorStats>(s.authors);
    let shown = min(authors.len() as c_uint, AUTHORS_SHOWN);
    for (i, &a) in authors.iter().take(shown as usize).enumerate() {
        let a = &*a;
        let row = i as c_int;
        let name = cell(v.authors, a.name, c"git-author", 0, row, false);
        gtk::gtk_label_set_ellipsize(name.cast(), pango::PANGO_ELLIPSIZE_END);
        gtk::gtk_label_set_max_width_chars(name.cast(), 32);
        let count = glib::g_strdup_printf(c"%u".as_ptr(), a.commits);
        cell(v.authors, count, c"git-author", 1, row, true);
        glib::g_free(count.cast());
        let share = glib::g_strdup_printf(c"%.0f %%".as_ptr(), 100.0 * a.commits as f64 / max(s.commits, 1) as f64);
        cell(v.authors, share, c"git-author-dim", 2, row, true);
        glib::g_free(share.cast());
        let first = month_of(a.first);
        let last = month_of(a.last);
        let span = if glib::g_strcmp0(first, last) == 0 {
            glib::g_strdup(first)
        } else {
            glib::g_strdup_printf(c"%s – %s".as_ptr(), first, last)
        };
        cell(v.authors, span, c"git-author-dim", 3, row, false);
        glib::g_free(span.cast());
        glib::g_free(last.cast());
        glib::g_free(first.cast());
    }
    if authors.len() as c_uint > shown {
        let rest = authors.len() as c_uint - shown;
        let format = ntr("and %u more author", "and %u more authors", rest as u64);
        let more = glib::g_strdup_printf(format.as_ptr(), rest);
        cell(v.authors, more, c"git-author-dim", 0, shown as c_int, false);
        glib::g_free(more.cast());
    }
}

/// Show stats (taken), the previous ones freed after the charts let go
unsafe fn show_stats(v: &mut GitStatsView, stats: *mut GitStats) {
    for &chart in &v.charts {
        git_stats_chart_set(chart, stats);
    }
    git_stats_free(v.stats);
    v.stats = stats;
    show_authors(v);
    if stats.is_null() {
        return;
    }
    let s = &*stats;
    if s.commits == 0 {
        gtk::gtk_label_set_text(v.summary.cast(), tr_static("No commits in this repository."));
        return;
    }
    let first = month_of(s.first);
    let last = month_of(s.last);
    let format = ntr("%u commit", "%u commits", s.commits as u64);
    let commits = glib::g_strdup_printf(format.as_ptr(), s.commits);
    let n_authors = ptr_array_items::<GitAuthorStats>(s.authors).len() as c_uint;
    let format = ntr("%u author", "%u authors", n_authors as u64);
    let authors = glib::g_strdup_printf(format.as_ptr(), n_authors);
    // TRANSLATORS: summary of the Statistics view: "120 commits", "3 authors", first and last months
    let format = tr("%s by %s, from %s to %s");
    let text = glib::g_strdup_printf(format.as_ptr(), commits, authors, first, last);
    gtk::gtk_label_set_text(v.summary.cast(), text);
    glib::g_free(text.cast());
    glib::g_free(authors.cast());
    glib::g_free(commits.cast());
    glib::g_free(last.cast());
    glib::g_free(first.cast());
}

struct ReadTask {
    root: *mut c_char,
    stats: *mut GitStats,
}

unsafe extern "C" fn read_task_free(data: *mut c_void) {
    let td = Box::from_raw(data as *mut ReadTask);
    glib::g_free(td.root.cast());
    git_stats_free(td.stats);
}

unsafe extern "C" fn read_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 cancellable: *mut gio::GCancellable) {
    let td = &mut *(data as *mut ReadTask);
    td.stats = git_stats_read(td.root, cancellable.cast());
    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        return;
    }
    gio::g_task_return_boolean(task, TRUE);
}

/// The task reaches its view through its callback data: it is cancelled
/// before the view is freed, and a cancelled task's callback returns first
unsafe extern "C" fn on_read_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, data: *mut c_void) {
    let task: *mut gio::GTask = res.cast();
    if gio::g_task_propagate_boolean(task, null_mut()) == FALSE {
        return; // cancelled: a newer read, or exit
    }
    let v = &mut *(data as *mut GitStatsView);
    let td = &mut *(gio::g_task_get_task_data(task) as *mut ReadTask);
    if td.stats.is_null() {
        show_stats(v, null_mut());
        gtk::gtk_label_set_text(v.summary.cast(), tr_static("The history of this repository cannot be read."));
        return;
    }
    let stats = std::mem::replace(&mut td.stats, null_mut());
    show_stats(v, stats);
}

unsafe fn start_read(v: &mut GitStatsView) {
    cancel_read(v);
    v.stale = false;
    v.cancellable = gio::g_cancellable_new();
    let td = Box::into_raw(Box::new(ReadTask { root: glib::g_strdup(v.root), stats: null_mut() }));
    if v.stats.is_null() {
        gtk::gtk_label_set_text(v.summary.cast(), tr_static("Reading the history…"));
    }
    let task = gio::g_task_new(null_mut(), v.cancellable, Some(on_read_ready), (v as *mut GitStatsView).cast());
    gio::g_task_set_task_data(task, td.cast(), Some(read_task_free));
    gio::g_task_run_in_thread(task, Some(read_thread));
    gobject::g_object_unref(task.cast());
}

/// Count the history and the files of the repository at root (NULL: none);
/// reload: again even when root is the one shown (commits were made)
///
/// # Safety
/// `v` is NULL or a view; `root` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_stats_view_set_root(v: *mut GitStatsView, root: *const c_char, reload: Gboolean) {
    if v.is_null() {
        return;
    }
    let v = &mut *v;
    git_code_view_set_root(v.code, root, reload);
    if glib::g_strcmp0(v.root, root) != 0 {
        cancel_read(v);
        glib::g_free(v.root.cast());
        v.root = glib::g_strdup(root);
        show_stats(v, null_mut());
        gtk::gtk_label_set_text(v.summary.cast(), c"".as_ptr());
    } else if reload == FALSE {
        return;
    }
    if v.root.is_null() {
        return;
    }
    v.stale = gtk::gtk_widget_get_mapped(v.widget) == FALSE;
    if !v.stale {
        start_read(v);
    }
}

unsafe extern "C" fn on_view_map(_widget: *mut Widget, data: *mut c_void) {
    let v = &mut *(data as *mut GitStatsView);
    if v.stale && !v.root.is_null() {
        start_read(v);
    }
}

/// Cancel the read running (at exit)
///
/// # Safety
/// `v` is NULL or a view.
#[no_mangle]
pub unsafe extern "C" fn git_stats_view_cancel(v: *mut GitStatsView) {
    if v.is_null() {
        return;
    }
    cancel_read(&mut *v);
    git_code_view_cancel((*v).code);
}

/// With the view's widget (the charts are gone first: they borrow stats)
unsafe extern "C" fn git_stats_view_free(data: *mut c_void) {
    let mut v = Box::from_raw(data as *mut GitStatsView);
    cancel_read(&mut v);
    git_stats_free(v.stats);
    glib::g_free(v.root.cast());
}

unsafe fn add_section(bx: *mut Widget, title: *const c_char, content: *mut Widget) {
    let label = gtk::gtk_label_new(title);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_add_css_class(label, c"git-stats-title".as_ptr());
    gtk::gtk_box_append(bx.cast(), label);
    gtk::gtk_box_append(bx.cast(), content);
}

/// A new view; freed with its widget
///
/// # Safety
/// `app` is the application's data.
#[no_mangle]
pub unsafe extern "C" fn git_stats_view_new(app: *mut AppData) -> *mut GitStatsView {
    ensure_css();
    let v = Box::into_raw(Box::new(GitStatsView { _app: app, widget: null_mut(), summary: null_mut(),
                                                  charts: [null_mut(); 3], authors: null_mut(), code: null_mut(),
                                                  stats: null_mut(), root: null_mut(), cancellable: null_mut(),
                                                  stale: false }));
    let vp: *mut c_void = v.cast();
    let v = &mut *v;

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 6);
    gtk::gtk_widget_add_css_class(bx, c"git-stats".as_ptr());
    v.summary = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(v.summary.cast(), 0.0);
    gtk::gtk_label_set_wrap(v.summary.cast(), TRUE);
    gtk::gtk_widget_add_css_class(v.summary, c"git-stats-summary".as_ptr());
    gtk::gtk_box_append(bx.cast(), v.summary);

    v.charts[GIT_CHART_CALENDAR as usize] = git_stats_chart_new(GIT_CHART_CALENDAR);
    v.charts[GIT_CHART_PUNCH as usize] = git_stats_chart_new(GIT_CHART_PUNCH);
    v.charts[GIT_CHART_MONTHS as usize] = git_stats_chart_new(GIT_CHART_MONTHS);
    add_section(bx, tr_static("The Last Twelve Months"), v.charts[GIT_CHART_CALENDAR as usize]);
    add_section(bx, tr_static("By Day of the Week and Hour (Author's Time)"), v.charts[GIT_CHART_PUNCH as usize]);
    add_section(bx, tr_static("By Month"), v.charts[GIT_CHART_MONTHS as usize]);

    v.authors = gtk::gtk_grid_new();
    gtk::gtk_grid_set_column_spacing(v.authors.cast(), 16);
    gtk::gtk_grid_set_row_spacing(v.authors.cast(), 2);
    add_section(bx, tr_static("Authors"), v.authors);

    v.code = git_code_view_new();
    add_section(bx, tr_static("Languages"), git_code_view_widget(v.code));

    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_widget_set_hexpand(scroll, TRUE);
    gtk::gtk_widget_set_vexpand(scroll, TRUE);
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), bx);
    focus_route_mark_focus(scroll);

    v.widget = scroll;
    gobject::g_object_set_data_full(scroll.cast(), STATS_VIEW_KEY.as_ptr(), vp, Some(git_stats_view_free));
    connect(scroll.cast(), c"map", on_view_map as unsafe extern "C" fn(_, _), vp);
    v
}

/// # Safety
/// `v` is NULL or a view.
#[no_mangle]
pub unsafe extern "C" fn git_stats_view_widget(v: *mut GitStatsView) -> *mut Widget {
    if v.is_null() {
        null_mut()
    } else {
        (*v).widget
    }
}
