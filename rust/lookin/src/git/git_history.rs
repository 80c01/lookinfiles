//! The History view of the Git tab (src/git/git_history.h): the commits,
//! newest first, a page at a time (the next page read when the end of the
//! list is near), with the graph of the branches (without a filter), their
//! branch and tag pills, a filter over the whole history, a path filter
//! (the commits that changed a file), every branch or HEAD only (a), and
//! below the diff of the commit selected. Read on worker threads only while
//! the view is on screen. Right click or Ctrl+C (y, M-w): copy.
//!
//! Written on the C API of GTK, as the C was; the rows are a GObject of
//! glib-rs (GitHistoryRow).

use crate::core::app_events::app_notice;
use crate::core::app_types::AppData;
use crate::gettext::{ntr, tr, tr_static};
use crate::git::git_diff_text::{git_diff_text_cut, git_diff_text_show};
use crate::git::git_graph::{git_graph_add, git_graph_free, git_graph_new, GitGraph, GitGraphRow};
use crate::git::git_graph_cell::{git_graph_cell_column_width, git_graph_cell_new, git_graph_cell_set_row};
use crate::git::git_log::{git_log_words, git_read_log};
use crate::git::git_refs::{git_read_refs, git_ref_display_name, GitRefInfo};
use crate::git::git_utils::{git_commit_info_free, git_show_commit, GitCommitInfo};
use crate::theme::icons::icon_button_new;
use crate::theme::text_style::{apply_viewer_background, set_view_monospace, set_view_text_padding};
use crate::widgets::focus_route::{focus_route_attach_list, focus_route_list_search};
use crate::widgets::panels::{app_nav_style, paned_use_thin_handle};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::{from_glib_borrow, Borrowed, IntoGlib, IntoGlibPtr};
use gtk4::graphene::ffi as graphene;
use gtk4::pango::ffi as pango;
use std::cell::UnsafeCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const GIT_ROW_MAX_REFS: c_uint = 6;
/// Commits read at a time (the newest, or the newest that match the filter);
/// reaching the end of the list reads as many more
const GIT_LOG_PAGE: c_uint = 100;
/// Rows from the end of the list that read the next page when scrolled to
const GIT_MORE_MARGIN_ROWS: f64 = 10.0;
/// Data of a commit cell: its GtkListItem
const GIT_ITEM_KEY: &CStr = c"lookin-git-item";
/// Data of the view's widget: the GitHistory, freed with it
const GIT_HISTORY_KEY: &CStr = c"lookin-git-history";
const GIT_DIFF_MAX_LINES: c_uint = 5000;
const INVALID: c_uint = gtk::GTK_INVALID_LIST_POSITION;

const NAV_STYLE_VIM: c_int = 1;
const NAV_STYLE_EMACS: c_int = 2;

const GIT_REF_HEAD: c_int = 0;
const GIT_REF_BRANCH: c_int = 1;
const GIT_REF_TAG: c_int = 2;
const GIT_REF_REMOTE: c_int = 3;

pub struct GitHistory {
    app: *mut AppData,
    /// the view (owns this struct)
    widget: *mut Widget,
    /// commit list (GitHistoryRow items)
    store: *mut gio::GListStore,
    /// selection over store
    selection: *mut gtk::GtkSingleSelection,
    /// how many commits are listed, beside the filter
    count_label: *mut Widget,
    /// filter words (git_log_words()), NULL: every commit
    words: *mut *mut c_char,
    /// only the commits that changed it (from the root), or NULL
    path: *mut c_char,
    /// "History of path ×" beside the filter, shown with a path
    path_chip: *mut Widget,
    /// its text
    path_label: *mut Widget,
    /// branch/tag pills of the selected commit
    header_refs_box: *mut Widget,
    /// summary of the selected commit
    header_label: *mut Widget,
    /// diff of the selected commit
    detail_buf: *mut gtk::GtkTextBuffer,
    /// repository shown, or NULL
    current_root: *mut c_char,
    /// selected commit, or NULL
    selected_hash: *mut c_char,
    /// log and show tasks of current_root
    cancellable: *mut gio::GCancellable,
    /// diff of the selected commit being read
    show_cancellable: *mut gio::GCancellable,
    /// current_root's history is read when the view is shown
    log_stale: bool,
    /// a read of the whole list is running
    reading: bool,
    /// a read of the next page is running
    reading_more: bool,
    /// the history goes on after the last commit listed
    more: bool,
    /// commits the next whole read lists (pages loaded)
    wanted: c_uint,
    /// lanes after the commits listed, NULL: no graph (a filter)
    graph: *mut GitGraph,
    /// widest row of the graph
    graph_lanes: c_uint,
    /// the Graph column, shown without a filter
    graph_column: *mut gtk::GtkColumnViewColumn,
    /// toggle: the commits of every branch, not only HEAD's
    all_button: *mut Widget,
    /// its state
    all_branches: bool,
}

// --- One row of the commit list

pub struct CommitData {
    /// owned
    info: *mut GitCommitInfo,
    /// owned array of GitRefInfo*, or NULL
    refs: *mut gffi::GPtrArray,
    /// owned row of the graph, or NULL (a filter)
    graph: *mut GitGraphRow,
}

impl Default for CommitData {
    fn default() -> Self {
        CommitData { info: null_mut(), refs: null_mut(), graph: null_mut() }
    }
}

impl Drop for CommitData {
    fn drop(&mut self) {
        // SAFETY: owned
        unsafe {
            git_commit_info_free(self.info.cast());
            if !self.refs.is_null() {
                gffi::g_ptr_array_unref(self.refs);
            }
            gffi::g_free(self.graph.cast());
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct GitHistoryRow {
        pub(super) d: UnsafeCell<CommitData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GitHistoryRow {
        const NAME: &'static str = "LookinGitHistoryRow";
        type Type = super::GitHistoryRow;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for GitHistoryRow {}
}

glib::wrapper! {
    pub struct GitHistoryRow(ObjectSubclass<imp::GitHistoryRow>);
}

type Commit = *mut gobject::GObject;

/// The data of a commit row (alive as long as it); NULL: none
unsafe fn commit_data<'a>(r: Commit) -> Option<&'a mut CommitData> {
    if r.is_null() {
        return None;
    }
    let obj: Borrowed<GitHistoryRow> = from_glib_borrow(r as *mut <GitHistoryRow as glib::object::ObjectType>::GlibType);
    Some(&mut *obj.imp().d.get())
}

fn commit_type() -> gffi::GType {
    use glib::prelude::StaticType;
    GitHistoryRow::static_type().into_glib()
}

/// Takes ownership of info and refs (refs may be NULL)
unsafe fn commit_new(info: *mut GitCommitInfo, refs: *mut gffi::GPtrArray) -> Commit {
    let obj: GitHistoryRow = glib::Object::new();
    let r: Commit = IntoGlibPtr::<*mut <GitHistoryRow as glib::object::ObjectType>::GlibType>::into_glib_ptr(obj).cast();
    let d = commit_data(r).unwrap();
    d.info = info;
    d.refs = refs;
    r
}

/// Commit at position i of the list, NULL if out of range (borrowed)
unsafe fn commit_at(h: &GitHistory, i: c_uint) -> *mut GitCommitInfo {
    let c: Commit = gio::g_list_model_get_item(h.store.cast(), i).cast();
    let Some(d) = commit_data(c) else { return null_mut() };
    let info = d.info;
    gobject::g_object_unref(c.cast()); // the store keeps it alive
    info
}

unsafe fn clear_object<T>(p: &mut *mut T) {
    if !p.is_null() {
        gobject::g_object_unref((*p).cast());
        *p = null_mut();
    }
}

unsafe extern "C" fn unref(p: *mut c_void) {
    gobject::g_object_unref(p.cast());
}

/// g_signal_connect() of a handler of any signature
unsafe fn connect<F>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) {
    let handler: unsafe extern "C" fn() = std::mem::transmute_copy(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn or_empty(s: *const c_char) -> *const c_char {
    if s.is_null() {
        c"".as_ptr()
    } else {
        s
    }
}

// --- The tasks reach their GitHistory through their callback data: a task
// is cancelled before its view is freed, and a cancelled task's callback
// returns before touching it (g_task_propagate_boolean() fails).

struct LogTask {
    git_root: *mut c_char,
    /// filter, NULL: every commit
    words: *mut *mut c_char,
    /// path filter, or NULL
    path: *mut c_char,
    /// every branch and tag, not only HEAD
    all_branches: bool,
    /// commits before the first one read (a next page)
    skip: c_uint,
    /// commits read
    max: c_uint,
    /// a next page: added to the list, not replacing it
    append: bool,
    /// the history goes on after the commits read
    more: Gboolean,
    /// the repository could not be read
    failed: bool,
    /// array of GitCommitInfo*
    commits: *mut gffi::GPtrArray,
    /// sha -> GPtrArray* of GitRefInfo*
    refs_map: *mut gffi::GHashTable,
}

unsafe extern "C" fn log_task_free(data: *mut c_void) {
    let td = Box::from_raw(data as *mut LogTask);
    gffi::g_free(td.git_root.cast());
    gffi::g_strfreev(td.words);
    gffi::g_free(td.path.cast());
    if !td.commits.is_null() {
        gffi::g_ptr_array_unref(td.commits);
    }
    if !td.refs_map.is_null() {
        gffi::g_hash_table_unref(td.refs_map);
    }
}

unsafe extern "C" fn log_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                cancellable: *mut gio::GCancellable) {
    let td = &mut *(data as *mut LogTask);
    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        return;
    }
    let commits: *mut gffi::GPtrArray = git_read_log(td.git_root, td.skip, td.max, td.words, td.path,
                                                     td.all_branches as Gboolean, cancellable.cast(), &mut td.more)
        .cast();
    let mut refs_map: *mut gffi::GHashTable = null_mut();
    if gio::g_cancellable_is_cancelled(cancellable) == FALSE && !commits.is_null() && (*commits).len > 0 {
        refs_map = git_read_refs(td.git_root).cast();
    }
    if gio::g_cancellable_is_cancelled(cancellable) != FALSE {
        if !commits.is_null() {
            gffi::g_ptr_array_unref(commits);
        }
        if !refs_map.is_null() {
            gffi::g_hash_table_unref(refs_map);
        }
        gio::g_task_return_error_if_cancelled(task);
        return;
    }
    td.failed = commits.is_null();
    td.commits = if commits.is_null() {
        gffi::g_ptr_array_new_with_free_func(Some(git_commit_info_free))
    } else {
        commits
    };
    td.refs_map = refs_map;
    gio::g_task_return_boolean(task, TRUE);
}

struct ShowTask {
    git_root: *mut c_char,
    commit_hash: *mut c_char,
    diff_output: *mut c_char,
}

unsafe extern "C" fn show_task_free(data: *mut c_void) {
    let td = Box::from_raw(data as *mut ShowTask);
    gffi::g_free(td.git_root.cast());
    gffi::g_free(td.commit_hash.cast());
    gffi::g_free(td.diff_output.cast());
}

unsafe extern "C" fn show_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 cancellable: *mut gio::GCancellable) {
    let td = &mut *(data as *mut ShowTask);
    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        return;
    }
    let text = git_show_commit(td.git_root, td.commit_hash);
    if gio::g_cancellable_is_cancelled(cancellable) != FALSE {
        gffi::g_free(text.cast());
        gio::g_task_return_error_if_cancelled(task);
        return;
    }
    td.diff_output = if text.is_null() {
        gffi::g_strdup(tr_static("(No diff available or git error)"))
    } else {
        git_diff_text_cut(text, GIT_DIFF_MAX_LINES)
    };
    gio::g_task_return_boolean(task, TRUE);
}

unsafe extern "C" fn on_show_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, data: *mut c_void) {
    let task: *mut gio::GTask = res.cast();
    let td = &*(gio::g_task_get_task_data(task) as *const ShowTask);
    if gio::g_task_propagate_boolean(task, null_mut()) == FALSE {
        return; // cancelled: another commit, repository or exit
    }
    let h = &*(data as *const GitHistory);
    if !td.commit_hash.is_null() && gffi::g_strcmp0(td.commit_hash, h.selected_hash) == 0 {
        git_diff_text_show(h.detail_buf, td.diff_output);
    }
}

fn ref_css_class(kind: c_int) -> &'static CStr {
    match kind {
        GIT_REF_HEAD => c"git-ref-head",
        GIT_REF_BRANCH => c"git-ref-branch",
        GIT_REF_TAG => c"git-ref-tag",
        GIT_REF_REMOTE => c"git-ref-remote",
        _ => c"git-ref-branch",
    }
}

unsafe fn ref_tooltip(r: *const GitRefInfo) -> *mut c_char {
    if r.is_null() || (*r).name.is_null() {
        return null_mut();
    }
    let r = &*r;
    let format = match r.kind {
        GIT_REF_HEAD => {
            if r.detached != FALSE {
                return gffi::g_strdup(tr_static("Detached HEAD"));
            }
            tr("Current branch: %s")
        }
        GIT_REF_BRANCH => tr("Branch: %s"),
        GIT_REF_TAG => tr("Tag: %s"),
        GIT_REF_REMOTE => tr("Remote branch: %s"),
        _ => return gffi::g_strdup(r.name),
    };
    gffi::g_strdup_printf(format.as_ptr(), r.name)
}

/// Fill bx with compact branch/tag pills (max_badges == 0 shows all)
unsafe fn populate_refs_box(bx: *mut Widget, refs: *mut gffi::GPtrArray, max_badges: c_uint) {
    if bx.is_null() {
        return;
    }
    loop {
        let ch = gtk::gtk_widget_get_first_child(bx);
        if ch.is_null() {
            break;
        }
        gtk::gtk_box_remove(bx.cast(), ch);
    }
    if refs.is_null() || (*refs).len == 0 {
        gtk::gtk_widget_set_visible(bx, FALSE);
        return;
    }
    gtk::gtk_widget_set_visible(bx, TRUE);
    let len = (*refs).len;
    let limit = if max_badges > 0 && len > max_badges { max_badges } else { len };
    let at = |i: c_uint| *(*refs).pdata.add(i as usize) as *const GitRefInfo;
    for i in 0..limit {
        let r = at(i);
        let text = git_ref_display_name(r);
        let pill = gtk::gtk_label_new(text);
        gffi::g_free(text.cast());
        gtk::gtk_widget_add_css_class(pill, c"git-ref".as_ptr());
        gtk::gtk_widget_add_css_class(pill, ref_css_class((*r).kind).as_ptr());
        gtk::gtk_widget_set_valign(pill, gtk::GTK_ALIGN_CENTER);
        let tip = ref_tooltip(r);
        if !tip.is_null() {
            gtk::gtk_widget_set_tooltip_text(pill, tip);
            gffi::g_free(tip.cast());
        }
        gtk::gtk_box_append(bx.cast(), pill);
    }
    if len > limit {
        let more = gffi::g_strdup_printf(c"+%u".as_ptr(), len - limit);
        let pill = gtk::gtk_label_new(more);
        gffi::g_free(more.cast());
        gtk::gtk_widget_add_css_class(pill, c"git-ref".as_ptr());
        gtk::gtk_widget_add_css_class(pill, c"git-ref-more".as_ptr());
        gtk::gtk_widget_set_valign(pill, gtk::GTK_ALIGN_CENTER);
        let tip = gffi::g_string_new(null());
        for i in limit..len {
            let d = git_ref_display_name(at(i));
            if (*tip).len > 0 {
                gffi::g_string_append_c(tip, b'\n' as c_char);
            }
            gffi::g_string_append(tip, d);
            gffi::g_free(d.cast());
        }
        gtk::gtk_widget_set_tooltip_text(pill, (*tip).str);
        gffi::g_string_free(tip, TRUE);
        gtk::gtk_box_append(bx.cast(), pill);
    }
}

/// Cancel the diff being read for the selected commit, if any
unsafe fn cancel_show(h: &mut GitHistory) {
    if !h.show_cancellable.is_null() {
        gio::g_cancellable_cancel(h.show_cancellable);
        clear_object(&mut h.show_cancellable);
    }
}

/// Cancel every read of the view: the history and the diff
unsafe fn cancel_reads(h: &mut GitHistory) {
    cancel_show(h);
    if !h.cancellable.is_null() {
        gio::g_cancellable_cancel(h.cancellable);
        clear_object(&mut h.cancellable);
    }
}

/// The date of a commit in full, in the local time zone ("2026-11-21 08:19")
unsafe fn exact_date(ci: &GitCommitInfo) -> *mut c_char {
    let t = gffi::g_date_time_new_from_unix_local(ci.time);
    if t.is_null() {
        return gffi::g_strdup(c"".as_ptr());
    }
    let text = gffi::g_date_time_format(t, c"%Y-%m-%d %H:%M".as_ptr());
    gffi::g_date_time_unref(t);
    if text.is_null() {
        gffi::g_strdup(c"".as_ptr())
    } else {
        text
    }
}

unsafe extern "C" fn on_selection_changed(selection: *mut gtk::GtkSingleSelection, _pspec: *mut c_void,
                                          data: *mut c_void) {
    let h = &mut *(data as *mut GitHistory);
    if h.current_root.is_null() {
        return;
    }
    let Some(item) = commit_data(gtk::gtk_single_selection_get_selected_item(selection).cast()) else { return };
    if item.info.is_null() || (*item.info).hash.is_null() {
        return;
    }
    let ci = &*item.info;
    gffi::g_free(h.selected_hash.cast());
    h.selected_hash = gffi::g_strdup(ci.hash);
    // The keyboard reached the last commit listed: the next page
    if gtk::gtk_single_selection_get_selected(selection) + 1 >= gio::g_list_model_get_n_items(h.store.cast()) {
        read_more(h);
    }

    populate_refs_box(h.header_refs_box, item.refs, 0);
    let when = exact_date(ci);
    // TRANSLATORS: above the diff of a commit: short hash, subject, author,
    // relative date ("2 days ago") and full date ("2026-11-21 08:19"), in
    // this order
    let format = tr("[%s] %s  •  %s  (%s, %s)");
    let header_text = gffi::g_strdup_printf(format.as_ptr(), or_empty(ci.short_hash), or_empty(ci.subject),
                                            or_empty(ci.author), or_empty(ci.date), when);
    gffi::g_free(when.cast());
    gtk::gtk_label_set_text(h.header_label.cast(), header_text);
    gffi::g_free(header_text.cast());

    let td = Box::new(ShowTask { git_root: gffi::g_strdup(h.current_root), commit_hash: gffi::g_strdup(ci.hash),
                                 diff_output: null_mut() });
    // Moving fast in the list: the diff of the previous commit is not wanted
    cancel_show(h);
    h.show_cancellable = gio::g_cancellable_new();
    let task = gio::g_task_new(null_mut(), h.show_cancellable, Some(on_show_ready), data);
    gio::g_task_set_task_data(task, Box::into_raw(td).cast(), Some(show_task_free));
    gio::g_task_run_in_thread(task, Some(show_thread));
    gobject::g_object_unref(task.cast());
}

/// Beside the filter: how many commits are listed (n, more when the history
/// goes on after them)
unsafe fn show_count(h: &GitHistory, n: c_uint, more: bool) {
    let text = if !h.words.is_null() || !h.path.is_null() {
        if n == 0 {
            gffi::g_strdup(tr_static("No commit matches"))
        } else if more {
            let format = tr("The first %u matching commits");
            gffi::g_strdup_printf(format.as_ptr(), n)
        } else {
            let format = ntr("%u matching commit", "%u matching commits", n as u64);
            gffi::g_strdup_printf(format.as_ptr(), n)
        }
    } else if more {
        let format = tr("The last %u commits");
        gffi::g_strdup_printf(format.as_ptr(), n)
    } else {
        let format = ntr("%u commit", "%u commits", n as u64);
        gffi::g_strdup_printf(format.as_ptr(), n)
    };
    gtk::gtk_label_set_text(h.count_label.cast(), text);
    gffi::g_free(text.cast());
}

/// Add the commits read by td to the end of the list (the store takes them
/// and their ref arrays over)
unsafe fn store_commits(h: &mut GitHistory, td: &mut LogTask) {
    if td.commits.is_null() {
        return;
    }
    gffi::g_ptr_array_set_free_func(td.commits, None);
    let mut items: Vec<Commit> = Vec::new();
    for i in 0..(*td.commits).len as usize {
        let ci = *(*td.commits).pdata.add(i) as *mut GitCommitInfo;
        let mut refs: *mut gffi::GPtrArray = null_mut();
        if !td.refs_map.is_null() && !(*ci).hash.is_null() {
            let mut orig_key: *mut c_void = null_mut();
            let mut val: *mut c_void = null_mut();
            if gffi::g_hash_table_steal_extended(td.refs_map, (*ci).hash.cast(), &mut orig_key, &mut val) != FALSE {
                gffi::g_free(orig_key);
                refs = val.cast();
            }
        }
        let commit = commit_new(ci, refs);
        if !h.graph.is_null() {
            let d = commit_data(commit).unwrap();
            d.graph = git_graph_add(h.graph, (*ci).hash, (*ci).parents as *const *const c_char);
            h.graph_lanes = h.graph_lanes.max((*d.graph).width);
        }
        items.push(commit);
    }
    gffi::g_ptr_array_set_size(td.commits, 0);
    gtk::gtk_column_view_column_set_fixed_width(h.graph_column, git_graph_cell_column_width(h.graph_lanes));
    // One items-changed for the whole page
    let n = gio::g_list_model_get_n_items(h.store.cast());
    gio::g_list_store_splice(h.store, n, 0, items.as_mut_ptr().cast(), items.len() as c_uint);
    for item in items {
        gobject::g_object_unref(item.cast());
    }
}

/// A next page was read: added after the commits listed
unsafe fn append_page(h: &mut GitHistory, td: &mut LogTask) {
    h.reading_more = false;
    h.more = td.more != FALSE;
    store_commits(h, td);
    let n = gio::g_list_model_get_n_items(h.store.cast());
    h.wanted = n.max(GIT_LOG_PAGE);
    show_count(h, n, h.more);
}

unsafe fn block_selection(h: &GitHistory, block: bool) {
    let func = on_selection_changed as unsafe extern "C" fn(_, _, _) as *mut c_void;
    let mask = gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA;
    let hp = h as *const GitHistory as *mut c_void;
    if block {
        gobject::g_signal_handlers_block_matched(h.selection.cast(), mask, 0, 0, null_mut(), func, hp);
    } else {
        gobject::g_signal_handlers_unblock_matched(h.selection.cast(), mask, 0, 0, null_mut(), func, hp);
    }
}

unsafe extern "C" fn on_log_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, data: *mut c_void) {
    let task: *mut gio::GTask = res.cast();
    let td = &mut *(gio::g_task_get_task_data(task) as *mut LogTask);
    if gio::g_task_propagate_boolean(task, null_mut()) == FALSE {
        return; // cancelled: a newer read follows, or exit
    }
    let h = &mut *(data as *mut GitHistory);
    if td.append {
        append_page(h, td);
        return;
    }
    h.reading = false;
    h.more = td.more != FALSE;

    let sel = h.selection;
    block_selection(h, true);

    // Follow the newest commit unless an older one was selected on purpose
    let mut follow_head = true;
    let old_first = commit_at(h, 0);
    if !h.selected_hash.is_null() && !old_first.is_null() {
        follow_head = gffi::g_strcmp0((*old_first).hash, h.selected_hash) == 0;
    }

    gio::g_list_store_remove_all(h.store);
    // The graph of the whole history only: a filter leaves out commits
    if !h.graph.is_null() {
        git_graph_free(h.graph);
        h.graph = null_mut();
    }
    h.graph_lanes = 0;
    let graph = td.words.is_null() && td.path.is_null();
    if graph {
        h.graph = git_graph_new();
    }
    gtk::gtk_column_view_column_set_visible(h.graph_column, graph as Gboolean);
    store_commits(h, td);
    gtk::gtk_single_selection_set_selected(sel, INVALID);

    block_selection(h, false);

    // Select the newest commit, or keep an older commit the user selected
    let n = gio::g_list_model_get_n_items(h.store.cast());
    if td.failed {
        gtk::gtk_label_set_text(h.count_label.cast(), c"".as_ptr());
    } else {
        show_count(h, n, td.more != FALSE);
    }
    if n > 0 {
        let mut target = 0;
        if !follow_head && !h.selected_hash.is_null() {
            for i in 0..n {
                if gffi::g_strcmp0((*commit_at(h, i)).hash, h.selected_hash) == 0 {
                    target = i;
                    break;
                }
            }
        }
        gtk::gtk_single_selection_set_selected(sel, target); // shows its diff
    } else {
        populate_refs_box(h.header_refs_box, null_mut(), 0);
        let text = if td.failed {
            tr_static("The history of this repository cannot be read.")
        } else if !h.path.is_null() {
            tr_static("No commit changed this file.")
        } else if !h.words.is_null() {
            tr_static("No commit matches the filter.")
        } else {
            tr_static("No commits in this repository.")
        };
        gtk::gtk_label_set_text(h.header_label.cast(), text);
        gtk::gtk_text_buffer_set_text(h.detail_buf, c"".as_ptr(), -1);
    }
}

unsafe fn log_task(h: &GitHistory) -> Box<LogTask> {
    Box::new(LogTask { git_root: gffi::g_strdup(h.current_root), words: gffi::g_strdupv(h.words),
                       path: gffi::g_strdup(h.path), all_branches: h.all_branches, skip: 0, max: 0,
                       append: false, more: FALSE, failed: false, commits: null_mut(), refs_map: null_mut() })
}

unsafe fn run_log_task(h: &mut GitHistory, td: Box<LogTask>) {
    let task = gio::g_task_new(null_mut(), h.cancellable, Some(on_log_ready), (h as *mut GitHistory).cast());
    gio::g_task_set_task_data(task, Box::into_raw(td).cast(), Some(log_task_free));
    gio::g_task_run_in_thread(task, Some(log_thread));
    gobject::g_object_unref(task.cast());
}

/// Read the history of h.current_root on a worker thread: its first
/// h.wanted commits, replacing the list
unsafe fn start_log_read(h: &mut GitHistory) {
    cancel_reads(h);
    h.cancellable = gio::g_cancellable_new();
    let mut td = log_task(h);
    td.max = h.wanted.max(GIT_LOG_PAGE);
    h.reading = true;
    h.reading_more = false; // its read was cancelled with the cancellable
    // Filtered, the walk may go through the whole history
    gtk::gtk_label_set_text(h.count_label.cast(), tr_static("Reading the history…"));
    run_log_task(h, td);
}

/// Read the history now if the view is on screen, else when it is shown
/// (on_view_map): nothing to do at start-up or on each commit while nobody
/// looks at it
unsafe fn read_when_shown(h: &mut GitHistory) {
    cancel_reads(h);
    h.log_stale = gtk::gtk_widget_get_mapped(h.widget) == FALSE;
    if !h.log_stale {
        start_log_read(h);
    }
}

/// Show the history of the repository at root (NULL: none); reload: read
/// again even when root is the one shown
///
/// # Safety
/// `h` is NULL or a view; `root` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_history_set_root(h: *mut GitHistory, root: *const c_char, reload: Gboolean) {
    if h.is_null() {
        return;
    }
    let h = &mut *h;
    if root.is_null() {
        cancel_reads(h);
        gffi::g_free(h.current_root.cast());
        h.current_root = null_mut();
        return;
    }
    if gffi::g_strcmp0(h.current_root, root) == 0 {
        if reload == FALSE {
            return;
        }
    } else {
        gffi::g_free(h.current_root.cast());
        h.current_root = gffi::g_strdup(root);
        h.wanted = GIT_LOG_PAGE; // another repository: its first page
        gffi::g_free(h.path.cast()); // a path of the other one
        h.path = null_mut();
        gtk::gtk_widget_set_visible(h.path_chip, FALSE);
    }
    read_when_shown(h);
}

/// The end of the list is near: read the next page of the history, unless
/// it is all listed or a read is running
unsafe fn read_more(h: &mut GitHistory) {
    if !h.more || h.reading || h.reading_more || h.current_root.is_null() || h.cancellable.is_null() {
        return;
    }
    h.reading_more = true;
    let mut td = log_task(h);
    td.skip = gio::g_list_model_get_n_items(h.store.cast());
    td.max = GIT_LOG_PAGE;
    td.append = true;
    gtk::gtk_label_set_text(h.count_label.cast(), tr_static("Reading more commits…"));
    // Cancelled with the whole list (another repository, filter or reload)
    run_log_task(h, td);
}

/// The list scrolled near its end: the next page
unsafe extern "C" fn on_list_scrolled(adj: *mut gtk::GtkAdjustment, data: *mut c_void) {
    let h = &mut *(data as *mut GitHistory);
    if !h.more {
        return;
    }
    let n = gio::g_list_model_get_n_items(h.store.cast());
    let upper = gtk::gtk_adjustment_get_upper(adj);
    if n == 0 || upper <= 0.0 {
        return;
    }
    let margin = upper / n as f64 * GIT_MORE_MARGIN_ROWS;
    if gtk::gtk_adjustment_get_value(adj) + gtk::gtk_adjustment_get_page_size(adj) >= upper - margin {
        read_more(h);
    }
}

// What the menu of a commit copies
const GIT_COPY_HASH: c_int = 0;
const GIT_COPY_SHORT_HASH: c_int = 1;
const GIT_COPY_MESSAGE: c_int = 2;

/// Copy a field of commit to the clipboard, with a notice
unsafe fn copy_commit(app: *mut AppData, commit: Commit, kind: c_int) {
    let Some(d) = commit_data(commit) else { return };
    if d.info.is_null() {
        return;
    }
    let ci = &*d.info;
    let text = if kind == GIT_COPY_HASH {
        ci.hash
    } else if kind == GIT_COPY_SHORT_HASH {
        ci.short_hash
    } else {
        ci.message
    };
    if text.is_null() || *text == 0 {
        return;
    }
    gdk::gdk_clipboard_set_text(gtk::gtk_widget_get_clipboard((*app).window.cast()), text);
    let msg = if kind == GIT_COPY_MESSAGE {
        // TRANSLATORS: %s is a short commit hash
        let format = tr("Copied the message of %s");
        gffi::g_strdup_printf(format.as_ptr(), or_empty(ci.short_hash))
    } else {
        let format = tr("Copied “%s”");
        gffi::g_strdup_printf(format.as_ptr(), text)
    };
    app_notice(app, msg, FALSE);
    gffi::g_free(msg.cast());
}

/// The key that copies the hash in the current mode (shown in the menu)
unsafe fn copy_hash_key(app: *mut AppData) -> &'static CStr {
    match app_nav_style(app) {
        NAV_STYLE_VIM => c"y",
        NAV_STYLE_EMACS => c"M-w",
        _ => c"Ctrl+C",
    }
}

/// Ctrl+C (Notepad), y (Vim), M-w (Emacs) in the list: copy the hash of the
/// selected commit. After the navigation keys (focus_route_attach_list()),
/// which let these through.
unsafe extern "C" fn on_list_copy_key(_ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                      state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let h = &*(data as *const GitHistory);
    let mods = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK);
    let key = gdk::gdk_keyval_to_lower(keyval);
    let copy = match app_nav_style(h.app) {
        NAV_STYLE_VIM => mods == 0 && keyval == gdk::GDK_KEY_y as c_uint,
        NAV_STYLE_EMACS => mods == gdk::GDK_ALT_MASK && key == gdk::GDK_KEY_w as c_uint,
        _ => mods == gdk::GDK_CONTROL_MASK && key == gdk::GDK_KEY_c as c_uint,
    };
    if !copy {
        return FALSE;
    }
    copy_commit(h.app, gtk::gtk_single_selection_get_selected_item(h.selection).cast(), GIT_COPY_HASH);
    TRUE
}

unsafe extern "C" fn on_copy_item(button: *mut gtk::GtkButton, data: *mut c_void) {
    let popover: *mut gobject::GObject = data.cast();
    let app: *mut AppData = gobject::g_object_get_data(popover, c"app".as_ptr()).cast();
    let commit: Commit = gobject::g_object_get_data(popover, GIT_ITEM_KEY.as_ptr()).cast();
    let kind = gobject::g_object_get_data(button.cast(), c"copy-kind".as_ptr()) as isize as c_int;
    copy_commit(app, commit, kind);
    gtk::gtk_popover_popdown(data.cast());
}

unsafe fn menu_item(bx: *mut Widget, popover: *mut Widget, text: *const c_char, hint: Option<&CStr>, kind: c_int) {
    let btn = gtk::gtk_button_new();
    gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 24);
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(label, TRUE);
    gtk::gtk_box_append(row.cast(), label);
    if let Some(hint) = hint {
        let key = gtk::gtk_label_new(hint.as_ptr());
        gtk::gtk_widget_add_css_class(key, c"dim-label".as_ptr());
        gtk::gtk_box_append(row.cast(), key);
    }
    gtk::gtk_button_set_child(btn.cast(), row);
    gobject::g_object_set_data(btn.cast(), c"copy-kind".as_ptr(), kind as isize as *mut c_void);
    connect(btn.cast(), c"clicked", on_copy_item as unsafe extern "C" fn(_, _), popover.cast());
    gtk::gtk_box_append(bx.cast(), btn);
}

unsafe extern "C" fn unparent_idle(data: *mut c_void) -> Gboolean {
    gtk::gtk_widget_unparent(data.cast());
    gobject::g_object_unref(data.cast());
    gffi::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_popover_closed(popover: *mut gtk::GtkPopover, _data: *mut c_void) {
    gffi::g_idle_add(Some(unparent_idle), gobject::g_object_ref(popover.cast()).cast());
}

/// A right click on a commit: select it, then its menu
unsafe extern "C" fn on_cell_menu(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, x: f64, y: f64,
                                  data: *mut c_void) {
    let h = &*(data as *const GitHistory);
    let cell = gtk::gtk_event_controller_get_widget(gesture.cast());
    let item: *mut gtk::GtkListItem = gobject::g_object_get_data(cell.cast(), GIT_ITEM_KEY.as_ptr()).cast();
    let commit: Commit = if item.is_null() { null_mut() } else { gtk::gtk_list_item_get_item(item).cast() };
    let view = gtk::gtk_widget_get_ancestor(cell, gtk::gtk_column_view_get_type());
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    if commit.is_null() || view.is_null() {
        return;
    }
    gtk::gtk_single_selection_set_selected(h.selection, gtk::gtk_list_item_get_position(item));
    gtk::gtk_widget_grab_focus(view);

    let point = graphene::graphene_point_t { x: x as f32, y: y as f32 };
    let mut at = graphene::graphene_point_t { x: 0.0, y: 0.0 };
    if gtk::gtk_widget_compute_point(cell, view, &point, &mut at) == FALSE {
        at = graphene::graphene_point_t { x: 0.0, y: 0.0 };
    }
    let popover = gtk::gtk_popover_new();
    gtk::gtk_widget_set_parent(popover, view);
    gtk::gtk_popover_set_has_arrow(popover.cast(), FALSE);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    let rect = gdk::GdkRectangle { x: at.x as c_int, y: at.y as c_int, width: 1, height: 1 };
    gtk::gtk_popover_set_pointing_to(popover.cast(), &rect);
    gtk::gtk_widget_set_halign(popover, gtk::GTK_ALIGN_START);
    gobject::g_object_set_data(popover.cast(), c"app".as_ptr(), h.app.cast());
    gobject::g_object_set_data_full(popover.cast(), GIT_ITEM_KEY.as_ptr(), gobject::g_object_ref(commit.cast()).cast(),
                                    Some(unref));

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    menu_item(bx, popover, tr_static("Copy Hash"), Some(copy_hash_key(h.app)), GIT_COPY_HASH);
    menu_item(bx, popover, tr_static("Copy Short Hash"), None, GIT_COPY_SHORT_HASH);
    menu_item(bx, popover, tr_static("Copy Message"), None, GIT_COPY_MESSAGE);
    gtk::gtk_popover_set_child(popover.cast(), bx);
    connect(popover.cast(), c"closed", on_popover_closed as unsafe extern "C" fn(_, _), null_mut());
    gtk::gtk_popover_popup(popover.cast());
}

/// Right click on the cell of a commit (child of item): its menu
unsafe fn attach_cell_menu(h: *mut c_void, child: *mut Widget, item: *mut gtk::GtkListItem) {
    gobject::g_object_set_data(child.cast(), GIT_ITEM_KEY.as_ptr(), item.cast());
    let menu = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(menu.cast(), gdk::GDK_BUTTON_SECONDARY as c_uint);
    connect(menu.cast(), c"pressed", on_cell_menu as unsafe extern "C" fn(_, _, _, _, _), h);
    gtk::gtk_widget_add_controller(child, menu.cast());
}

// The text columns: which field of the commit they show
const FIELD_SHORT_HASH: usize = 1;
const FIELD_AUTHOR: usize = 2;
const FIELD_DATE: usize = 3;

/// Column cells: a label showing one GitCommitInfo string field
unsafe extern "C" fn on_cell_setup(factory: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                                   data: *mut c_void) {
    let label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_add_css_class(label, data as *const c_char);
    attach_cell_menu(gobject::g_object_get_data(factory.cast(), GIT_HISTORY_KEY.as_ptr()), label, item);
    gtk::gtk_list_item_set_child(item, label);
}

unsafe extern "C" fn on_cell_bind(factory: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                                  _data: *mut c_void) {
    let commit = commit_data(gtk::gtk_list_item_get_item(item).cast());
    let field = gobject::g_object_get_data(factory.cast(), c"field".as_ptr()) as usize;
    let info = match commit {
        Some(c) if !c.info.is_null() => Some(&*c.info),
        _ => None,
    };
    let text = match info {
        Some(ci) => match field {
            FIELD_SHORT_HASH => ci.short_hash,
            FIELD_AUTHOR => ci.author,
            _ => ci.date,
        },
        None => null_mut(),
    };
    let label = gtk::gtk_list_item_get_child(item);
    gtk::gtk_label_set_text(label.cast(), or_empty(text));
    // The Date column: the full date in its tooltip
    if field == FIELD_DATE {
        let when = match info {
            Some(ci) => exact_date(ci),
            None => null_mut(),
        };
        gtk::gtk_widget_set_tooltip_text(label, when);
        gffi::g_free(when.cast());
    }
}

/// Graph column: the lanes and the dot of the commit
unsafe extern "C" fn on_graph_cell_setup(_factory: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                                         data: *mut c_void) {
    let cell = git_graph_cell_new();
    attach_cell_menu(data, cell, item);
    gtk::gtk_list_item_set_child(item, cell);
}

unsafe extern "C" fn on_graph_cell_bind(_factory: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                                        _data: *mut c_void) {
    let row = match commit_data(gtk::gtk_list_item_get_item(item).cast()) {
        Some(c) => c.graph,
        None => null_mut(),
    };
    git_graph_cell_set_row(gtk::gtk_list_item_get_child(item), row);
}

unsafe fn add_graph_column(h: &mut GitHistory, view: *mut Widget) {
    let hp = (h as *mut GitHistory).cast();
    let factory = gtk::gtk_signal_list_item_factory_new();
    connect(factory.cast(), c"setup", on_graph_cell_setup as unsafe extern "C" fn(_, _, _), hp);
    connect(factory.cast(), c"bind", on_graph_cell_bind as unsafe extern "C" fn(_, _, _), null_mut());
    // TRANSLATORS: the column of the History view drawing the branches and merges
    h.graph_column = gtk::gtk_column_view_column_new(tr_static("Graph"), factory);
    gtk::gtk_column_view_column_set_fixed_width(h.graph_column, git_graph_cell_column_width(1));
    gtk::gtk_column_view_append_column(view.cast(), h.graph_column);
    gobject::g_object_unref(h.graph_column.cast()); // the view keeps it
}

unsafe fn add_column(h: &mut GitHistory, view: *mut Widget, title: *const c_char, field: usize,
                     css_class: &'static CStr, expand: bool) {
    let factory = gtk::gtk_signal_list_item_factory_new();
    gobject::g_object_set_data(factory.cast(), GIT_HISTORY_KEY.as_ptr(), (h as *mut GitHistory).cast());
    gobject::g_object_set_data(factory.cast(), c"field".as_ptr(), field as *mut c_void);
    connect(factory.cast(), c"setup", on_cell_setup as unsafe extern "C" fn(_, _, _), css_class.as_ptr() as *mut c_void);
    connect(factory.cast(), c"bind", on_cell_bind as unsafe extern "C" fn(_, _, _), null_mut());
    let column = gtk::gtk_column_view_column_new(title, factory);
    gtk::gtk_column_view_column_set_resizable(column, TRUE);
    gtk::gtk_column_view_column_set_expand(column, expand as Gboolean);
    gtk::gtk_column_view_append_column(view.cast(), column);
    gobject::g_object_unref(column.cast());
}

/// Message column: branch/tag pills followed by the commit subject
unsafe extern "C" fn on_msg_cell_setup(_factory: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                                       data: *mut c_void) {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    let refs = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 4);
    gtk::gtk_widget_set_valign(refs, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_visible(refs, FALSE);
    gtk::gtk_box_append(bx.cast(), refs);

    let subject = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(subject.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(subject.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(subject, TRUE);
    gtk::gtk_widget_add_css_class(subject, c"git-subject".as_ptr());
    gtk::gtk_box_append(bx.cast(), subject);

    attach_cell_menu(data, bx, item);
    gtk::gtk_list_item_set_child(item, bx);
}

unsafe extern "C" fn on_msg_cell_bind(_factory: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                                      _data: *mut c_void) {
    let commit = commit_data(gtk::gtk_list_item_get_item(item).cast());
    let bx = gtk::gtk_list_item_get_child(item);
    let refs = gtk::gtk_widget_get_first_child(bx);
    let subject = gtk::gtk_widget_get_last_child(bx);
    populate_refs_box(refs, commit.as_ref().map_or(null_mut(), |c| c.refs), GIT_ROW_MAX_REFS);
    let text = match commit {
        Some(c) if !c.info.is_null() => (*c.info).subject,
        _ => null_mut(),
    };
    gtk::gtk_label_set_text(subject.cast(), or_empty(text));
}

unsafe extern "C" fn on_msg_cell_unbind(_factory: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                                        _data: *mut c_void) {
    let bx = gtk::gtk_list_item_get_child(item);
    if !bx.is_null() {
        populate_refs_box(gtk::gtk_widget_get_first_child(bx), null_mut(), 0);
    }
}

unsafe fn add_message_column(view: *mut Widget) {
    let factory = gtk::gtk_signal_list_item_factory_new();
    let hp = gobject::g_object_get_data(view.cast(), GIT_HISTORY_KEY.as_ptr());
    connect(factory.cast(), c"setup", on_msg_cell_setup as unsafe extern "C" fn(_, _, _), hp);
    connect(factory.cast(), c"bind", on_msg_cell_bind as unsafe extern "C" fn(_, _, _), null_mut());
    connect(factory.cast(), c"unbind", on_msg_cell_unbind as unsafe extern "C" fn(_, _, _), null_mut());
    let column = gtk::gtk_column_view_column_new(tr_static("Message"), factory);
    gtk::gtk_column_view_column_set_resizable(column, TRUE);
    gtk::gtk_column_view_column_set_expand(column, TRUE);
    gtk::gtk_column_view_append_column(view.cast(), column);
    gobject::g_object_unref(column.cast());
}

/// Both NULL, or both the same words
unsafe fn same_words(a: *mut *mut c_char, b: *mut *mut c_char) -> bool {
    (a.is_null() && b.is_null())
        || (!a.is_null() && !b.is_null() && gffi::g_strv_equal(a as *const *const c_char, b as *const *const c_char) != FALSE)
}

/// The filter changed: read the history again with it (the whole history
/// when needed, on a worker thread)
unsafe extern "C" fn on_filter_changed(entry: *mut gtk::GtkSearchEntry, data: *mut c_void) {
    let h = &mut *(data as *mut GitHistory);
    let words = git_log_words(gtk::gtk_editable_get_text(entry.cast()));
    let same = same_words(words, h.words);
    gffi::g_strfreev(h.words);
    h.words = words;
    if same || h.current_root.is_null() {
        return;
    }
    h.wanted = GIT_LOG_PAGE;
    read_when_shown(h);
}

/// The All Branches button: the history of every branch, or of HEAD only
unsafe extern "C" fn on_all_toggled(button: *mut gtk::GtkToggleButton, data: *mut c_void) {
    let h = &mut *(data as *mut GitHistory);
    let all = gtk::gtk_toggle_button_get_active(button) != FALSE;
    if all == h.all_branches {
        return;
    }
    h.all_branches = all;
    if h.current_root.is_null() {
        return;
    }
    h.wanted = GIT_LOG_PAGE;
    read_when_shown(h);
}

/// a in the view (not in the filter field): every branch or HEAD only
unsafe extern "C" fn on_view_key(ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                 state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let h = &*(data as *const GitHistory);
    if (state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK)) != 0
        || keyval != gdk::GDK_KEY_a as c_uint
    {
        return FALSE;
    }
    let view = gtk::gtk_event_controller_get_widget(ctrl.cast());
    let focus = gtk::gtk_root_get_focus(gtk::gtk_widget_get_root(view));
    if !focus.is_null()
        && (gobject::g_type_check_instance_is_a(focus.cast(), gtk::gtk_editable_get_type()) != FALSE
            || gobject::g_type_check_instance_is_a(focus.cast(), gtk::gtk_text_view_get_type()) != FALSE)
    {
        return FALSE;
    }
    gtk::gtk_toggle_button_set_active(h.all_button.cast(), (!h.all_branches) as Gboolean);
    TRUE
}

/// The view comes on screen: read the history it waits for
unsafe extern "C" fn on_view_map(_widget: *mut Widget, data: *mut c_void) {
    let h = &mut *(data as *mut GitHistory);
    if h.log_stale && !h.current_root.is_null() {
        h.log_stale = false;
        start_log_read(h);
    }
}

/// Only the commits that changed path (from the root; NULL or "": every
/// commit), with a chip beside the filter
///
/// # Safety
/// `h` is NULL or a view; `path` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_history_set_path(h: *mut GitHistory, mut path: *const c_char) {
    if h.is_null() {
        return;
    }
    let h = &mut *h;
    if !path.is_null() && *path == 0 {
        path = null();
    }
    gtk::gtk_widget_set_visible(h.path_chip, (!path.is_null()) as Gboolean);
    if !path.is_null() {
        gtk::gtk_label_set_text(h.path_label.cast(), path);
        gtk::gtk_widget_set_tooltip_text(h.path_label, path);
    }
    if gffi::g_strcmp0(h.path, path) == 0 {
        return;
    }
    gffi::g_free(h.path.cast());
    h.path = gffi::g_strdup(path);
    if h.current_root.is_null() {
        return;
    }
    h.wanted = GIT_LOG_PAGE;
    read_when_shown(h);
}

/// The cross of the path chip: every commit again
unsafe extern "C" fn on_path_cleared(_button: *mut gtk::GtkButton, data: *mut c_void) {
    git_history_set_path(data.cast(), null());
}

/// Cancel the reads running (at exit)
///
/// # Safety
/// `h` is NULL or a view.
#[no_mangle]
pub unsafe extern "C" fn git_history_cancel(h: *mut GitHistory) {
    if !h.is_null() {
        cancel_reads(&mut *h);
    }
}

/// With the view's widget
unsafe extern "C" fn git_history_free(data: *mut c_void) {
    let mut h = Box::from_raw(data as *mut GitHistory);
    cancel_reads(&mut h);
    clear_object(&mut h.store);
    clear_object(&mut h.detail_buf);
    git_graph_free(h.graph);
    gffi::g_free(h.current_root.cast());
    gffi::g_free(h.selected_hash.cast());
    gffi::g_strfreev(h.words);
    gffi::g_free(h.path.cast());
}

/// A new view; freed with its widget
///
/// # Safety
/// `app` is the application's data.
#[no_mangle]
pub unsafe extern "C" fn git_history_new(app: *mut AppData) -> *mut GitHistory {
    let h = Box::into_raw(Box::new(GitHistory {
        app, widget: null_mut(), store: null_mut(), selection: null_mut(), count_label: null_mut(),
        words: null_mut(), path: null_mut(), path_chip: null_mut(), path_label: null_mut(),
        header_refs_box: null_mut(), header_label: null_mut(), detail_buf: null_mut(), current_root: null_mut(),
        selected_hash: null_mut(), cancellable: null_mut(), show_cancellable: null_mut(), log_stale: false,
        reading: false, reading_more: false, more: false, wanted: GIT_LOG_PAGE, graph: null_mut(), graph_lanes: 0,
        graph_column: null_mut(), all_button: null_mut(), all_branches: false,
    }));
    let hp: *mut c_void = h.cast();
    let h = &mut *h;

    // Commit list: newest first, one row per commit
    h.store = gio::g_list_store_new(commit_type());
    h.selection = gtk::gtk_single_selection_new(gobject::g_object_ref(h.store.cast()).cast());
    gtk::gtk_single_selection_set_autoselect(h.selection, FALSE);
    gtk::gtk_single_selection_set_selected(h.selection, INVALID);
    connect(h.selection.cast(), c"notify::selected-item", on_selection_changed as unsafe extern "C" fn(_, _, _), hp);

    let tree_view = gtk::gtk_column_view_new(h.selection.cast());
    focus_route_attach_list(app, tree_view, h.selection);
    let copy_keys = gtk::gtk_event_controller_key_new();
    connect(copy_keys.cast(), c"key-pressed", on_list_copy_key as unsafe extern "C" fn(_, _, _, _, _) -> _, hp);
    gtk::gtk_widget_add_controller(tree_view, copy_keys);
    gtk::gtk_widget_set_name(tree_view, c"git-tree".as_ptr());
    gtk::gtk_widget_add_css_class(tree_view, c"data-table".as_ptr());
    gtk::gtk_column_view_set_show_column_separators(tree_view.cast(), FALSE);
    gobject::g_object_set_data(tree_view.cast(), GIT_HISTORY_KEY.as_ptr(), hp);
    add_graph_column(h, tree_view);
    add_column(h, tree_view, tr_static("Commit"), FIELD_SHORT_HASH, c"git-hash", false);
    add_message_column(tree_view);
    add_column(h, tree_view, tr_static("Author"), FIELD_AUTHOR, c"git-author", false);
    add_column(h, tree_view, tr_static("Date"), FIELD_DATE, c"cell-muted", false);

    let tree_scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_widget_set_hexpand(tree_scroll, TRUE);
    gtk::gtk_widget_set_vexpand(tree_scroll, TRUE);
    gtk::gtk_scrolled_window_set_policy(tree_scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(tree_scroll.cast(), tree_view);
    gtk::gtk_widget_set_size_request(tree_scroll, -1, 120);
    connect(gtk::gtk_scrolled_window_get_vadjustment(tree_scroll.cast()).cast(), c"value-changed",
            on_list_scrolled as unsafe extern "C" fn(_, _), hp);

    // Above the list: how many commits, and the filter
    let list_head = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    h.count_label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(h.count_label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(h.count_label.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(h.count_label, TRUE);
    gtk::gtk_widget_set_margin_start(h.count_label, 12);
    gtk::gtk_widget_add_css_class(h.count_label, c"cell-muted".as_ptr());
    gtk::gtk_box_append(list_head.cast(), h.count_label);
    // The path filter: only the commits that changed a file or a folder
    h.path_chip = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 4);
    gtk::gtk_widget_add_css_class(h.path_chip, c"git-path-chip".as_ptr());
    gtk::gtk_widget_set_valign(h.path_chip, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_visible(h.path_chip, FALSE);
    // TRANSLATORS: before the path whose history the Git tab shows
    let chip_title = gtk::gtk_label_new(tr_static("History of"));
    gtk::gtk_widget_add_css_class(chip_title, c"cell-muted".as_ptr());
    gtk::gtk_box_append(h.path_chip.cast(), chip_title);
    h.path_label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_ellipsize(h.path_label.cast(), pango::PANGO_ELLIPSIZE_START);
    gtk::gtk_label_set_max_width_chars(h.path_label.cast(), 40);
    gtk::gtk_box_append(h.path_chip.cast(), h.path_label);
    let chip_clear = icon_button_new(c"edit-clear".as_ptr(), tr_static("Show Every Commit"));
    gtk::gtk_button_set_has_frame(chip_clear.cast(), FALSE);
    gtk::gtk_widget_set_focus_on_click(chip_clear, FALSE);
    connect(chip_clear.cast(), c"clicked", on_path_cleared as unsafe extern "C" fn(_, _), hp);
    gtk::gtk_box_append(h.path_chip.cast(), chip_clear);
    gtk::gtk_box_append(list_head.cast(), h.path_chip);

    // TRANSLATORS: button of the History view; a toggles it
    h.all_button = gtk::gtk_toggle_button_new_with_label(tr_static("All Branches"));
    gtk::gtk_widget_set_tooltip_text(h.all_button,
                                     tr_static("The commits of every branch and tag, not only those of the current branch (a)"));
    gtk::gtk_widget_set_focus_on_click(h.all_button, FALSE);
    gtk::gtk_widget_set_valign(h.all_button, gtk::GTK_ALIGN_CENTER);
    connect(h.all_button.cast(), c"toggled", on_all_toggled as unsafe extern "C" fn(_, _), hp);
    gtk::gtk_box_append(list_head.cast(), h.all_button);

    let filter = gtk::gtk_search_entry_new();
    gtk::gtk_search_entry_set_search_delay(filter.cast(), 250);
    gtk::gtk_search_entry_set_placeholder_text(filter.cast(), tr_static("Filter the commits"));
    gtk::gtk_widget_set_tooltip_text(filter,
                                     tr_static("Only the commits whose message, author or hash hold every word, in the whole history"));
    gtk::gtk_editable_set_width_chars(filter.cast(), 24);
    gtk::gtk_widget_set_margin_top(filter, 4);
    gtk::gtk_widget_set_margin_end(filter, 12);
    gtk::gtk_widget_set_margin_bottom(filter, 4);
    connect(filter.cast(), c"search-changed", on_filter_changed as unsafe extern "C" fn(_, _), hp);
    focus_route_list_search(app, tree_view, filter);
    gtk::gtk_box_append(list_head.cast(), filter);

    let list_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_box_append(list_box.cast(), list_head);
    gtk::gtk_box_append(list_box.cast(), tree_scroll);

    // Bottom: Commit header & diff viewer
    let detail_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_hexpand(detail_box, TRUE);
    gtk::gtk_widget_set_vexpand(detail_box, TRUE);

    let header_bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_set_name(header_bar, c"git-header-bar".as_ptr());
    let header_refs = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 4);
    gtk::gtk_widget_set_valign(header_refs, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_visible(header_refs, FALSE);
    gtk::gtk_box_append(header_bar.cast(), header_refs);
    h.header_refs_box = header_refs;
    let header_lbl = gtk::gtk_label_new(tr_static("Select a commit to view diff"));
    gtk::gtk_label_set_xalign(header_lbl.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(header_lbl.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(header_lbl, TRUE);
    gtk::gtk_box_append(header_bar.cast(), header_lbl);
    h.header_label = header_lbl;

    h.detail_buf = gtk::gtk_text_buffer_new(null_mut());
    let detail_view = gtk::gtk_text_view_new_with_buffer(h.detail_buf);
    gtk::gtk_text_view_set_editable(detail_view.cast(), FALSE);
    gtk::gtk_text_view_set_cursor_visible(detail_view.cast(), FALSE);
    set_view_text_padding(detail_view);
    set_view_monospace(detail_view, TRUE);
    apply_viewer_background(detail_view);

    let detail_scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_widget_set_hexpand(detail_scroll, TRUE);
    gtk::gtk_widget_set_vexpand(detail_scroll, TRUE);
    gtk::gtk_scrolled_window_set_policy(detail_scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(detail_scroll.cast(), detail_view);

    gtk::gtk_box_append(detail_box.cast(), header_bar);
    gtk::gtk_box_append(detail_box.cast(), detail_scroll);

    // Paned dividing commits table and commit diff
    let paned = gtk::gtk_paned_new(gtk::GTK_ORIENTATION_VERTICAL);
    paned_use_thin_handle(paned);
    gtk::gtk_widget_set_hexpand(paned, TRUE);
    gtk::gtk_widget_set_vexpand(paned, TRUE);
    gtk::gtk_paned_set_start_child(paned.cast(), list_box);
    gtk::gtk_paned_set_resize_start_child(paned.cast(), TRUE);
    gtk::gtk_paned_set_shrink_start_child(paned.cast(), FALSE);
    gtk::gtk_paned_set_end_child(paned.cast(), detail_box);
    gtk::gtk_paned_set_resize_end_child(paned.cast(), TRUE);
    gtk::gtk_paned_set_shrink_end_child(paned.cast(), FALSE);
    gtk::gtk_paned_set_position(paned.cast(), 220);

    h.widget = paned;
    gobject::g_object_set_data_full(paned.cast(), GIT_HISTORY_KEY.as_ptr(), hp, Some(git_history_free));
    connect(paned.cast(), c"map", on_view_map as unsafe extern "C" fn(_, _), hp);
    let keys = gtk::gtk_event_controller_key_new();
    connect(keys.cast(), c"key-pressed", on_view_key as unsafe extern "C" fn(_, _, _, _, _) -> _, hp);
    gtk::gtk_widget_add_controller(paned, keys);
    h
}

/// # Safety
/// `h` is NULL or a view.
#[no_mangle]
pub unsafe extern "C" fn git_history_widget(h: *mut GitHistory) -> *mut Widget {
    if h.is_null() {
        null_mut()
    } else {
        (*h).widget
    }
}
