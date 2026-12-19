//! The Stashes & Tags view of the Git tab (git/git_stash_view.rs): a
//! list in two foldable groups, the stashes (name, message, date) and the
//! tags (name, subject, short hash, date; a tooltip says annotated or
//! lightweight), and below the content of the entry selected (a stash's
//! patch, a tag's message and commit: git_diff_text). Read on a worker
//! thread each time the view comes on screen, and on a reload while shown.
//! Right click: copy the name, hash or message.
//!
//! Written on the C API of GTK, as the C was; the rows are a GObject of
//! glib-rs (GitStashRow).

use crate::core::app_events::app_notice;
use crate::core::app_types::AppData;
use crate::gettext::{tr, tr_static};
use crate::git::git_diff_text::{git_diff_text_cut, git_diff_text_show};
use crate::git::git_stash_tags::{git_read_stashes, git_read_tags, git_show_stash, git_show_tag, GitStashInfo,
                                 GitTagInfo};
use crate::git::git_utils::git_relative_date;
use crate::theme::text_style::{apply_viewer_background, set_view_monospace, set_view_text_padding};
use crate::theme::theme::theme_add_css;
use crate::widgets::focus_route::focus_route_attach_list;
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
use std::cell::{Cell, UnsafeCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

/// Data of the view's widget: the GitStashView, freed with it
const GIT_STASH_VIEW_KEY: &CStr = c"lookin-git-stash-view";
/// Data of a row's box and of a menu: the GtkListItem / the row
const GIT_STASH_ITEM_KEY: &CStr = c"lookin-git-stash-item";
use crate::git::git_diff_text::GIT_DIFF_MAX_LINES;
const INVALID: c_uint = gtk::GTK_INVALID_LIST_POSITION;

use crate::widgets::panels::{NAV_STYLE_EMACS, NAV_STYLE_VIM};

/// The groups of the list, in their order
const GROUP_STASHES: usize = 0;
const GROUP_TAGS: usize = 1;
const GROUP_COUNT: usize = 2;

pub struct GitStashView {
    app: *mut AppData,
    /// the view (owns this struct)
    widget: *mut Widget,
    /// rows of each group holding entries, their entries below
    groups: *mut gio::GListStore,
    /// the groups and, unfolded, their entries
    tree: *mut gtk::GtkTreeListModel,
    /// over tree (GtkTreeListRow items)
    selection: *mut gtk::GtkSingleSelection,
    /// each group's state, kept across reads
    unfolded: [bool; GROUP_COUNT],
    /// above the list when it has something to say: reading, none, unreadable
    summary_label: *mut Widget,
    /// the entry whose content is shown
    header_label: *mut Widget,
    /// its content
    detail_buf: *mut gtk::GtkTextBuffer,
    /// repository shown, or NULL
    root: *mut c_char,
    /// entry selected (kept across reads), or NULL
    selected_name: *mut c_char,
    selected_group: usize,
    /// the read of the lists
    cancellable: *mut gio::GCancellable,
    /// the content of the selected entry
    show_cancellable: *mut gio::GCancellable,
}

// --- The rows: a group (its entries in children), a stash or a tag

pub struct ItemData {
    group: usize,
    /// a group: its entries, owned
    children: *mut gio::GListStore,
    stash: Option<GitStashInfo>,
    tag: Option<GitTagInfo>,
}

impl Default for ItemData {
    fn default() -> Self {
        ItemData { group: 0, children: null_mut(), stash: None, tag: None }
    }
}

impl Drop for ItemData {
    fn drop(&mut self) {
        // SAFETY: owned
        unsafe {
            if !self.children.is_null() {
                gobject::g_object_unref(self.children.cast());
            }
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct GitStashRow {
        pub(super) d: UnsafeCell<ItemData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GitStashRow {
        const NAME: &'static str = "LookinGitStashRow";
        type Type = super::GitStashRow;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for GitStashRow {}
}

glib::wrapper! {
    pub struct GitStashRow(ObjectSubclass<imp::GitStashRow>);
}

/// A GitStashRow as a pointer
type Item = *mut gobject::GObject;

/// The data of an item (alive as long as it)
unsafe fn item_data<'a>(r: Item) -> &'a mut ItemData {
    let obj: Borrowed<GitStashRow> = from_glib_borrow(r as *mut <GitStashRow as glib::object::ObjectType>::GlibType);
    &mut *obj.imp().d.get()
}

fn item_type() -> gffi::GType {
    use glib::prelude::StaticType;
    GitStashRow::static_type().into_glib()
}

unsafe fn item_new(group: usize) -> Item {
    let obj: GitStashRow = glib::Object::new();
    let r: Item = IntoGlibPtr::<*mut <GitStashRow as glib::object::ObjectType>::GlibType>::into_glib_ptr(obj).cast();
    item_data(r).group = group;
    r
}

unsafe fn group_new(group: usize) -> Item {
    let r = item_new(group);
    item_data(r).children = gio::g_list_store_new(item_type());
    r
}

fn is_group(item: &ItemData) -> bool {
    !item.children.is_null()
}

/// The name of an entry ("stash@{0}", "v1.0")
fn item_name(item: &ItemData) -> *const c_char {
    if let Some(s) = &item.stash {
        s.name.as_ptr()
    } else if let Some(t) = &item.tag {
        t.name.as_ptr()
    } else {
        null()
    }
}

fn group_title(group: usize) -> *const c_char {
    // TRANSLATORS: the groups of the Stashes & Tags view of the Git tab
    if group == GROUP_STASHES {
        tr_static("Stashes")
    } else {
        tr_static("Tags")
    }
}

/// GtkTreeListModel: the entries of a group, none below an entry
unsafe extern "C" fn children_of(item: *mut gobject::GObject, _data: *mut c_void) -> *mut gio::GListModel {
    let it = item_data(item);
    if it.children.is_null() {
        null_mut()
    } else {
        gobject::g_object_ref(it.children.cast()).cast()
    }
}

/// The row at position (new reference), NULL out of range
unsafe fn row_at(v: &GitStashView, position: c_uint) -> *mut gtk::GtkTreeListRow {
    gio::g_list_model_get_item(v.selection.cast(), position).cast()
}

/// The item of row (new reference)
unsafe fn item_of(row: *mut gtk::GtkTreeListRow) -> Item {
    if row.is_null() {
        null_mut()
    } else {
        gtk::gtk_tree_list_row_get_item(row).cast()
    }
}

unsafe extern "C" fn unref(p: *mut c_void) {
    gobject::g_object_unref(p.cast());
}

unsafe fn clear_object<T>(p: &mut *mut T) {
    if !p.is_null() {
        gobject::g_object_unref((*p).cast());
        *p = null_mut();
    }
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
        theme_add_css(c"#git-stash-tags label.git-name { color: @fg_strong; font-family: @font_code; }#git-stash-tags label.git-dim { color: @fg_subtle; }#git-stash-tags label.git-hash { color: @fg_subtle; font-family: @font_code; }#git-stash-tags label.git-group { color: @fg_strong; font-weight: 600; }#git-stash-tags > row { padding: 1px 10px 1px 4px; }#git-stash-tags { background-color: @bg_view; color: @fg; }#git-stash-tags > row:hover { background-color: @bg_hover; }#git-stash-tags > row:selected { background-color: @bg_selected; color: @fg_bright; }#git-stash-tags > row:selected:backdrop { background-color: @bg_selected_inactive; }#git-stash-tags > row:selected label { color: @fg_bright; }".as_ptr());
    }
}

/// g_signal_connect() of a handler of any signature
unsafe fn connect<F>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) {
    let handler: unsafe extern "C" fn() = std::mem::transmute_copy(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

/// Age of time, as in the History ("3 days ago")
unsafe fn relative_date(time: i64) -> *mut c_char {
    if time > 0 {
        crate::glib::strdup(git_relative_date(gffi::g_get_real_time() / 1_000_000 - time).to_bytes())
    } else {
        gffi::g_strdup(c"".as_ptr())
    }
}

/// time in full, in the local time zone ("2026-11-21 08:19")
unsafe fn exact_date(time: i64) -> *mut c_char {
    let t = if time > 0 { gffi::g_date_time_new_from_unix_local(time) } else { null_mut() };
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

// --- Reading the lists

struct ReadTask {
    root: *mut c_char,
    /// None: not readable
    stashes: Option<Vec<GitStashInfo>>,
    /// None: not readable
    tags: Option<Vec<GitTagInfo>>,
}

unsafe extern "C" fn read_task_free(data: *mut c_void) {
    let td = Box::from_raw(data as *mut ReadTask);
    gffi::g_free(td.root.cast());
}

unsafe extern "C" fn read_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 _cancellable: *mut gio::GCancellable) {
    let td = &mut *(data as *mut ReadTask);
    let root = crate::glib::cstr(td.root).unwrap_or_default();
    td.stashes = git_read_stashes(root);
    td.tags = git_read_tags(root);
    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        return;
    }
    gio::g_task_return_boolean(task, TRUE);
}

struct ShowTask {
    root: *mut c_char,
    /// a stash: its commit and untracked files
    hash: *mut c_char,
    untracked_hash: *mut c_char,
    /// a tag: its name
    tag: *mut c_char,
    text: *mut c_char,
}

unsafe extern "C" fn show_task_free(data: *mut c_void) {
    let td = Box::from_raw(data as *mut ShowTask);
    gffi::g_free(td.root.cast());
    gffi::g_free(td.hash.cast());
    gffi::g_free(td.untracked_hash.cast());
    gffi::g_free(td.tag.cast());
    gffi::g_free(td.text.cast());
}

unsafe extern "C" fn show_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 _cancellable: *mut gio::GCancellable) {
    let td = &mut *(data as *mut ShowTask);
    let root = crate::glib::cstr(td.root).unwrap_or_default();
    let text = if !td.tag.is_null() {
        git_show_tag(root, crate::glib::cstr(td.tag).unwrap_or_default())
    } else {
        git_show_stash(root, crate::glib::cstr(td.hash).unwrap_or_default(), crate::glib::cstr(td.untracked_hash))
    };
    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        return;
    }
    td.text = text.map_or(null_mut(), |t| crate::glib::strdup(&git_diff_text_cut(&t, GIT_DIFF_MAX_LINES)));
    gio::g_task_return_boolean(task, TRUE);
}

unsafe fn cancel_show(v: &mut GitStashView) {
    if !v.show_cancellable.is_null() {
        gio::g_cancellable_cancel(v.show_cancellable);
        clear_object(&mut v.show_cancellable);
    }
}

unsafe fn cancel_reads(v: &mut GitStashView) {
    cancel_show(v);
    if !v.cancellable.is_null() {
        gio::g_cancellable_cancel(v.cancellable);
        clear_object(&mut v.cancellable);
    }
}

/// The tasks reach their GitStashView through their callback data: they are
/// cancelled before it is freed, and a cancelled task's callback returns
/// before touching it
unsafe extern "C" fn on_show_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, data: *mut c_void) {
    let task: *mut gio::GTask = res.cast();
    if gio::g_task_propagate_boolean(task, null_mut()) == FALSE {
        return; // cancelled: another entry, a new read or exit
    }
    let v = &mut *(data as *mut GitStashView);
    let td = &*(gio::g_task_get_task_data(task) as *const ShowTask);
    if td.text.is_null() {
        gtk::gtk_text_buffer_set_text(v.detail_buf, tr_static("This entry cannot be read."), -1);
    } else {
        git_diff_text_show(&gtk4::glib::translate::from_glib_borrow(v.detail_buf), crate::glib::cstr(td.text).unwrap_or_default());
    }
}

/// Above the content: the name, the message and the dates of item
unsafe fn show_header(v: &GitStashView, item: &ItemData) {
    let (message, time) = match (&item.stash, &item.tag) {
        (Some(s), _) => (s.message.as_ptr(), s.time),
        (None, Some(t)) => (t.subject.as_ptr(), t.time),
        (None, None) => return,
    };
    let ago = relative_date(time);
    let when = exact_date(time);
    // TRANSLATORS: above the content of a stash or a tag: its name, its
    // message, the relative date ("2 days ago") and the full date
    // ("2026-11-21 08:19")
    let format = tr("%s  •  %s  (%s, %s)");
    let text = gffi::g_strdup_printf(format.as_ptr(), item_name(item), message, ago, when);
    gtk::gtk_label_set_text(v.header_label.cast(), text);
    gffi::g_free(text.cast());
    gffi::g_free(when.cast());
    gffi::g_free(ago.cast());
}

unsafe extern "C" fn on_selection_changed(sel: *mut gtk::GtkSingleSelection, _pspec: *mut c_void, data: *mut c_void) {
    let v = &mut *(data as *mut GitStashView);
    let item = item_of(gtk::gtk_single_selection_get_selected_item(sel).cast());
    cancel_show(v);
    if item.is_null() || v.root.is_null() {
        if !item.is_null() {
            gobject::g_object_unref(item.cast());
        }
        return;
    }
    let d = item_data(item);
    if is_group(d) {
        // A group: its title, and what Enter does on it
        gtk::gtk_label_set_text(v.header_label.cast(), group_title(d.group));
        gtk::gtk_text_buffer_set_text(v.detail_buf, tr_static("Enter or a click folds or unfolds the group."), -1);
        gobject::g_object_unref(item.cast());
        return;
    }
    gffi::g_free(v.selected_name.cast());
    v.selected_name = gffi::g_strdup(item_name(d));
    v.selected_group = d.group;
    show_header(v, d);

    let mut td = Box::new(ShowTask { root: gffi::g_strdup(v.root), hash: null_mut(), untracked_hash: null_mut(),
                                     tag: null_mut(), text: null_mut() });
    if let Some(st) = &d.stash {
        td.hash = gffi::g_strdup(st.hash.as_ptr());
        td.untracked_hash = st.untracked_hash.as_ref().map_or(null_mut(), |u| gffi::g_strdup(u.as_ptr()));
    } else if let Some(t) = &d.tag {
        td.tag = gffi::g_strdup(t.name.as_ptr());
    }
    v.show_cancellable = gio::g_cancellable_new();
    let task = gio::g_task_new(null_mut(), v.show_cancellable, Some(on_show_ready), data);
    gio::g_task_set_task_data(task, Box::into_raw(td).cast(), Some(show_task_free));
    gio::g_task_run_in_thread(task, Some(show_thread));
    gobject::g_object_unref(task.cast());
    gobject::g_object_unref(item.cast());
}

/// Above the list, only when the list does not say it; text NULL hides the
/// line
unsafe fn show_summary(v: &GitStashView, text: *const c_char) {
    gtk::gtk_label_set_text(v.summary_label.cast(), if text.is_null() { c"".as_ptr() } else { text });
    gtk::gtk_widget_set_visible(v.summary_label, (!text.is_null()) as Gboolean);
}

/// The row to select after a read: the entry selected before if still shown,
/// else the first entry shown, else the first group
unsafe fn row_to_select(v: &GitStashView) -> c_uint {
    let n = gio::g_list_model_get_n_items(v.selection.cast());
    let mut first_entry = INVALID;
    for i in 0..n {
        let row = row_at(v, i);
        let item = item_of(row);
        let d = item_data(item);
        let entry = !is_group(d);
        let same = entry && d.group == v.selected_group && gffi::g_strcmp0(item_name(d), v.selected_name) == 0;
        gobject::g_object_unref(item.cast());
        gobject::g_object_unref(row.cast());
        if same {
            return i;
        }
        if entry && first_entry == INVALID {
            first_entry = i;
        }
    }
    if first_entry != INVALID {
        first_entry
    } else if n > 0 {
        0
    } else {
        INVALID
    }
}

/// Unfold or fold each group as it was
unsafe fn restore_folding(v: &GitStashView) {
    let n = gio::g_list_model_get_n_items(v.groups.cast());
    for i in 0..n {
        let row = gtk::gtk_tree_list_model_get_child_row(v.tree, i);
        let item = item_of(row);
        if !row.is_null() && !item.is_null() {
            gtk::gtk_tree_list_row_set_expanded(row, v.unfolded[item_data(item).group] as Gboolean);
        }
        if !item.is_null() {
            gobject::g_object_unref(item.cast());
        }
        if !row.is_null() {
            gobject::g_object_unref(row.cast());
        }
    }
}

/// An entry of a group: a stash or a tag
enum Entry {
    Stash(GitStashInfo),
    Tag(GitTagInfo),
}

/// A group holding entries, NULL when there are none
unsafe fn group_of(group: usize, entries: impl ExactSizeIterator<Item = Entry>) -> Item {
    if entries.len() == 0 {
        return null_mut();
    }
    let g = group_new(group);
    for e in entries {
        let entry = item_new(group);
        match e {
            Entry::Stash(s) => item_data(entry).stash = Some(s),
            Entry::Tag(t) => item_data(entry).tag = Some(t),
        }
        gio::g_list_store_append(item_data(g).children, entry.cast());
        gobject::g_object_unref(entry.cast());
    }
    g
}

unsafe fn block_selection(v: &GitStashView, block: bool) {
    let func = on_selection_changed as unsafe extern "C" fn(_, _, _) as *mut c_void;
    let mask = gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA;
    let vp = v as *const GitStashView as *mut c_void;
    if block {
        gobject::g_signal_handlers_block_matched(v.selection.cast(), mask, 0, 0, null_mut(), func, vp);
    } else {
        gobject::g_signal_handlers_unblock_matched(v.selection.cast(), mask, 0, 0, null_mut(), func, vp);
    }
}

unsafe extern "C" fn on_read_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, data: *mut c_void) {
    let task: *mut gio::GTask = res.cast();
    if gio::g_task_propagate_boolean(task, null_mut()) == FALSE {
        return; // cancelled: a newer read, or exit
    }
    let v = &mut *(data as *mut GitStashView);
    let td = &mut *(gio::g_task_get_task_data(task) as *mut ReadTask);

    let readable = td.stashes.is_some() && td.tags.is_some();
    let none = readable && td.stashes.as_ref().is_some_and(Vec::is_empty) && td.tags.as_ref().is_some_and(Vec::is_empty);
    let mut items: Vec<*mut gobject::GObject> = Vec::new();
    let stashes = group_of(GROUP_STASHES, td.stashes.take().unwrap_or_default().into_iter().map(Entry::Stash));
    let tags = group_of(GROUP_TAGS, td.tags.take().unwrap_or_default().into_iter().map(Entry::Tag));
    if !stashes.is_null() {
        items.push(stashes);
    }
    if !tags.is_null() {
        items.push(tags);
    }

    block_selection(v, true);
    gio::g_list_store_splice(v.groups, 0, gio::g_list_model_get_n_items(v.groups.cast()), items.as_mut_ptr().cast(),
                             items.len() as c_uint);
    restore_folding(v);
    gtk::gtk_single_selection_set_selected(v.selection, INVALID);
    block_selection(v, false);
    for item in items {
        gobject::g_object_unref(item.cast());
    }

    show_summary(v, if !readable {
        tr_static("The stashes and tags of this repository cannot be read.")
    } else if none {
        tr_static("No stash and no tag in this repository")
    } else {
        null()
    });
    let row = row_to_select(v);
    if row != INVALID {
        gtk::gtk_single_selection_set_selected(v.selection, row); // shows its content
    } else {
        gffi::g_free(v.selected_name.cast());
        v.selected_name = null_mut();
        gtk::gtk_label_set_text(v.header_label.cast(), c"".as_ptr());
        gtk::gtk_text_buffer_set_text(v.detail_buf, c"".as_ptr(), -1);
    }
}

unsafe fn start_read(v: &mut GitStashView) {
    cancel_reads(v);
    v.cancellable = gio::g_cancellable_new();
    let td = Box::new(ReadTask { root: gffi::g_strdup(v.root), stashes: None, tags: None });
    if gio::g_list_model_get_n_items(v.groups.cast()) == 0 {
        show_summary(v, tr_static("Reading the stashes and tags…"));
    }
    let task = gio::g_task_new(null_mut(), v.cancellable, Some(on_read_ready), (v as *mut GitStashView).cast());
    gio::g_task_set_task_data(task, Box::into_raw(td).cast(), Some(read_task_free));
    gio::g_task_run_in_thread(task, Some(read_thread));
    gobject::g_object_unref(task.cast());
}

/// Show the stashes and tags of the repository at root (NULL: none); read
/// again when shown
///
/// # Safety
/// `v` is NULL or a view; `root` NULL or a C string.
pub unsafe extern "C" fn git_stash_view_set_root(v: *mut GitStashView, root: *const c_char) {
    if v.is_null() {
        return;
    }
    let v = &mut *v;
    if gffi::g_strcmp0(v.root, root) != 0 {
        cancel_reads(v);
        gffi::g_free(v.root.cast());
        v.root = gffi::g_strdup(root);
        gffi::g_free(v.selected_name.cast());
        v.selected_name = null_mut();
        gio::g_list_store_remove_all(v.groups);
        gtk::gtk_label_set_text(v.header_label.cast(), c"".as_ptr());
        gtk::gtk_text_buffer_set_text(v.detail_buf, c"".as_ptr(), -1);
    }
    // Hidden: read when it comes on screen
    if !v.root.is_null() && gtk::gtk_widget_get_mapped(v.widget) != FALSE {
        start_read(v);
    }
}

/// The view comes on screen: a stash or a tag may have been made in a
/// terminal, read again
unsafe extern "C" fn on_view_map(_widget: *mut Widget, data: *mut c_void) {
    let v = &mut *(data as *mut GitStashView);
    if !v.root.is_null() {
        start_read(v);
    }
}

// --- Folding

/// Fold or unfold the group of row (unfold: 1, 0; -1: the other way)
unsafe fn fold(row: *mut gtk::GtkTreeListRow, unfold: c_int) {
    if row.is_null() || gtk::gtk_tree_list_row_is_expandable(row) == FALSE {
        return;
    }
    let expanded = if unfold < 0 { (gtk::gtk_tree_list_row_get_expanded(row) == FALSE) as Gboolean } else { unfold };
    gtk::gtk_tree_list_row_set_expanded(row, expanded);
}

/// Enter or a double click on a group: fold or unfold it
unsafe extern "C" fn on_activate(_view: *mut gtk::GtkListView, position: c_uint, data: *mut c_void) {
    let row = row_at(&*(data as *const GitStashView), position);
    fold(row, -1);
    if !row.is_null() {
        gobject::g_object_unref(row.cast());
    }
}

/// A group folded or unfolded (arrow, click, keys): kept for the next reads
unsafe extern "C" fn on_row_expanded(row: *mut gtk::GtkTreeListRow, _pspec: *mut c_void, data: *mut c_void) {
    let v = &mut *(data as *mut GitStashView);
    let item = item_of(row);
    if !item.is_null() {
        let d = item_data(item);
        if is_group(d) {
            v.unfolded[d.group] = gtk::gtk_tree_list_row_get_expanded(row) != FALSE;
        }
        gobject::g_object_unref(item.cast());
    }
}

/// A click on a group row folds or unfolds it (the press is the row's: a
/// double click does not fold it back)
unsafe extern "C" fn on_group_pressed(gesture: *mut gtk::GtkGestureClick, n_press: c_int, _x: f64, _y: f64,
                                      _data: *mut c_void) {
    let bx = gtk::gtk_event_controller_get_widget(gesture.cast());
    let li: *mut gtk::GtkListItem = gobject::g_object_get_data(bx.cast(), GIT_STASH_ITEM_KEY.as_ptr()).cast();
    let row: *mut gtk::GtkTreeListRow = if li.is_null() { null_mut() } else { gtk::gtk_list_item_get_item(li).cast() };
    if row.is_null() || gtk::gtk_tree_list_row_is_expandable(row) == FALSE {
        return; // an entry: the list selects it
    }
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    if n_press == 1 {
        fold(row, -1);
    }
}

// --- Copying

const COPY_NAME: c_int = 0;
const COPY_HASH: c_int = 1;
const COPY_MESSAGE: c_int = 2;

/// Copy a field of item to the clipboard, with a notice
unsafe fn copy_item(app: *mut AppData, item: Item, kind: c_int) {
    if item.is_null() {
        return;
    }
    let d = item_data(item);
    if is_group(d) {
        return;
    }
    let (hash, message) = match (&d.stash, &d.tag) {
        (Some(s), _) => (s.hash.as_ptr(), s.message.as_ptr()),
        (None, Some(t)) => (t.hash.as_ref().map_or(null(), |h| h.as_ptr()), t.message.as_ptr()),
        (None, None) => return,
    };
    let text = if kind == COPY_NAME {
        item_name(d)
    } else if kind == COPY_HASH {
        hash
    } else {
        message
    };
    if text.is_null() || *text == 0 {
        return;
    }
    gdk::gdk_clipboard_set_text(gtk::gtk_widget_get_clipboard((*app).window.cast()), text);
    let msg = if kind == COPY_MESSAGE {
        // TRANSLATORS: %s is the name of a stash or a tag
        let format = tr("Copied the message of %s");
        gffi::g_strdup_printf(format.as_ptr(), item_name(d))
    } else {
        let format = tr("Copied “%s”");
        gffi::g_strdup_printf(format.as_ptr(), text)
    };
    app_notice(app, msg, FALSE);
    gffi::g_free(msg.cast());
}

/// The key that copies the name in the current mode (shown in the menu)
unsafe fn copy_key(app: *mut AppData) -> &'static CStr {
    match app_nav_style(app) {
        NAV_STYLE_VIM => c"y",
        NAV_STYLE_EMACS => c"M-w",
        _ => c"Ctrl+C",
    }
}

/// The selected entry (new reference), NULL for none or a group
unsafe fn selected_entry(v: &GitStashView) -> Item {
    let item = item_of(gtk::gtk_single_selection_get_selected_item(v.selection).cast());
    if !item.is_null() && is_group(item_data(item)) {
        gobject::g_object_unref(item.cast());
        return null_mut();
    }
    item
}

/// In the list, after the navigation keys (focus_route_attach_list()), which
/// leave these to it: Left folds the group (on an entry: goes to its group),
/// Right unfolds it (h / l in Vim mode, C-b / C-f in Emacs mode); Ctrl+C
/// (y, M-w) copies the name of the entry
unsafe extern "C" fn on_list_key(_ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                 state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let v = &*(data as *const GitStashView);
    let mods = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK);
    let key = gdk::gdk_keyval_to_lower(keyval);
    let mut dir = 0; // -1: fold, 1: unfold
    let copy;
    if mods == 0 && (keyval == gdk::GDK_KEY_Left as c_uint || keyval == gdk::GDK_KEY_KP_Left as c_uint) {
        dir = -1;
    }
    if mods == 0 && (keyval == gdk::GDK_KEY_Right as c_uint || keyval == gdk::GDK_KEY_KP_Right as c_uint) {
        dir = 1;
    }
    match app_nav_style(v.app) {
        NAV_STYLE_VIM => {
            if mods == 0 && keyval == gdk::GDK_KEY_h as c_uint {
                dir = -1;
            }
            if mods == 0 && keyval == gdk::GDK_KEY_l as c_uint {
                dir = 1;
            }
            copy = mods == 0 && keyval == gdk::GDK_KEY_y as c_uint;
        }
        NAV_STYLE_EMACS => {
            if mods == gdk::GDK_CONTROL_MASK && key == gdk::GDK_KEY_b as c_uint {
                dir = -1;
            }
            if mods == gdk::GDK_CONTROL_MASK && key == gdk::GDK_KEY_f as c_uint {
                dir = 1;
            }
            copy = mods == gdk::GDK_ALT_MASK && key == gdk::GDK_KEY_w as c_uint;
        }
        _ => copy = mods == gdk::GDK_CONTROL_MASK && key == gdk::GDK_KEY_c as c_uint,
    }
    if copy {
        let item = selected_entry(v);
        copy_item(v.app, item, COPY_NAME);
        if !item.is_null() {
            gobject::g_object_unref(item.cast());
        }
        return TRUE;
    }
    if dir == 0 {
        return FALSE;
    }
    let row: *mut gtk::GtkTreeListRow = gtk::gtk_single_selection_get_selected_item(v.selection).cast();
    if row.is_null() {
        return TRUE;
    }
    if gtk::gtk_tree_list_row_is_expandable(row) != FALSE {
        fold(row, (dir > 0) as c_int);
    } else if dir < 0 {
        let parent = gtk::gtk_tree_list_row_get_parent(row); // the entry's group
        if !parent.is_null() {
            gtk::gtk_single_selection_set_selected(v.selection, gtk::gtk_tree_list_row_get_position(parent));
            gobject::g_object_unref(parent.cast());
        }
    }
    TRUE
}

unsafe extern "C" fn on_copy_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let popover: *mut gobject::GObject = data.cast();
    let app: *mut AppData = gobject::g_object_get_data(popover, c"app".as_ptr()).cast();
    let item: Item = gobject::g_object_get_data(popover, GIT_STASH_ITEM_KEY.as_ptr()).cast();
    let kind = gobject::g_object_get_data(button.cast(), c"copy-kind".as_ptr()) as isize as c_int;
    copy_item(app, item, kind);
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
    connect(btn.cast(), c"clicked", on_copy_clicked as unsafe extern "C" fn(_, _), popover.cast());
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

/// A right click on an entry: select it, then its menu
unsafe extern "C" fn on_row_menu(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, x: f64, y: f64,
                                 data: *mut c_void) {
    let v = &*(data as *const GitStashView);
    let bx = gtk::gtk_event_controller_get_widget(gesture.cast());
    let li: *mut gtk::GtkListItem = gobject::g_object_get_data(bx.cast(), GIT_STASH_ITEM_KEY.as_ptr()).cast();
    let row: *mut gtk::GtkTreeListRow = if li.is_null() { null_mut() } else { gtk::gtk_list_item_get_item(li).cast() };
    let list = gtk::gtk_widget_get_ancestor(bx, gtk::gtk_list_view_get_type());
    let item = item_of(row);
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    if item.is_null() || is_group(item_data(item)) || list.is_null() {
        if !item.is_null() {
            gobject::g_object_unref(item.cast());
        }
        return;
    }
    gtk::gtk_single_selection_set_selected(v.selection, gtk::gtk_list_item_get_position(li));
    gtk::gtk_widget_grab_focus(list);

    let point = graphene::graphene_point_t { x: x as f32, y: y as f32 };
    let mut at = graphene::graphene_point_t { x: 0.0, y: 0.0 };
    if gtk::gtk_widget_compute_point(bx, list, &point, &mut at) == FALSE {
        at = graphene::graphene_point_t { x: 0.0, y: 0.0 };
    }
    let popover = gtk::gtk_popover_new();
    gtk::gtk_widget_set_parent(popover, list);
    gtk::gtk_popover_set_has_arrow(popover.cast(), FALSE);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    let rect = gdk::GdkRectangle { x: at.x as c_int, y: at.y as c_int, width: 1, height: 1 };
    gtk::gtk_popover_set_pointing_to(popover.cast(), &rect);
    gtk::gtk_widget_set_halign(popover, gtk::GTK_ALIGN_START);
    gobject::g_object_set_data(popover.cast(), c"app".as_ptr(), v.app.cast());
    gobject::g_object_set_data_full(popover.cast(), GIT_STASH_ITEM_KEY.as_ptr(), item.cast(),
                                    Some(unref));

    let menu = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    menu_item(menu, popover, tr_static("Copy Name"), Some(copy_key(v.app)), COPY_NAME);
    menu_item(menu, popover, tr_static("Copy Hash"), None, COPY_HASH);
    menu_item(menu, popover, tr_static("Copy Message"), None, COPY_MESSAGE);
    gtk::gtk_popover_set_child(popover.cast(), menu);
    connect(popover.cast(), c"closed", on_popover_closed as unsafe extern "C" fn(_, _), null_mut());
    gtk::gtk_popover_popup(popover.cast());
}

// --- Rows: name, message, short hash (a tag), date

unsafe fn row_label(bx: *mut Widget, css_class: Option<&CStr>) -> *mut Widget {
    let label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    if let Some(css_class) = css_class {
        gtk::gtk_widget_add_css_class(label, css_class.as_ptr());
    }
    gtk::gtk_box_append(bx.cast(), label);
    label
}

unsafe extern "C" fn on_row_setup(_factory: *mut gtk::GtkSignalListItemFactory, li: *mut gtk::GtkListItem,
                                  data: *mut c_void) {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 10);
    gtk::gtk_widget_set_hexpand(bx, TRUE); // the whole row takes the click, even a group's
    gobject::g_object_set_data(bx.cast(), GIT_STASH_ITEM_KEY.as_ptr(), li.cast());
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), gdk::GDK_BUTTON_PRIMARY as c_uint);
    // Before the row's own click, which would only select the group
    gtk::gtk_event_controller_set_propagation_phase(click.cast(), gtk::GTK_PHASE_CAPTURE);
    connect(click.cast(), c"pressed", on_group_pressed as unsafe extern "C" fn(_, _, _, _, _), null_mut());
    gtk::gtk_widget_add_controller(bx, click.cast());
    let menu = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(menu.cast(), gdk::GDK_BUTTON_SECONDARY as c_uint);
    connect(menu.cast(), c"pressed", on_row_menu as unsafe extern "C" fn(_, _, _, _, _), data);
    gtk::gtk_widget_add_controller(bx, menu.cast());
    row_label(bx, Some(c"git-name"));
    let message = row_label(bx, None);
    gtk::gtk_label_set_ellipsize(message.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(message, TRUE);
    row_label(bx, Some(c"git-hash"));
    row_label(bx, Some(c"git-dim"));
    let expander = gtk::gtk_tree_expander_new();
    gtk::gtk_widget_set_hexpand(expander, TRUE);
    gtk::gtk_tree_expander_set_indent_for_icon(expander.cast(), TRUE);
    gtk::gtk_tree_expander_set_child(expander.cast(), bx);
    gtk::gtk_list_item_set_child(li, expander);
}

unsafe extern "C" fn on_row_bind(_factory: *mut gtk::GtkSignalListItemFactory, li: *mut gtk::GtkListItem,
                                 data: *mut c_void) {
    let row: *mut gtk::GtkTreeListRow = gtk::gtk_list_item_get_item(li).cast();
    let expander = gtk::gtk_list_item_get_child(li);
    gtk::gtk_tree_expander_set_list_row(expander.cast(), row);
    let item = item_of(row);
    let name = gtk::gtk_widget_get_first_child(gtk::gtk_tree_expander_get_child(expander.cast()));
    let message = gtk::gtk_widget_get_next_sibling(name);
    let hash = gtk::gtk_widget_get_next_sibling(message);
    let date = gtk::gtk_widget_get_next_sibling(hash);
    gobject::g_object_unref(item.cast()); // the row keeps it
    let d = item_data(item);

    let group = is_group(d);
    gtk::gtk_widget_set_visible(message, (!group) as Gboolean);
    gtk::gtk_widget_set_visible(date, (!group) as Gboolean);
    gtk::gtk_widget_set_visible(hash, d.tag.as_ref().is_some_and(|t| t.short_hash.is_some()) as Gboolean);
    if group {
        // A group: its title and how many entries, folded or unfolded
        gtk::gtk_widget_remove_css_class(name, c"git-name".as_ptr());
        gtk::gtk_widget_add_css_class(name, c"git-group".as_ptr());
        gtk::gtk_widget_set_tooltip_text(name, tr_static("Click or Enter: fold or unfold"));
        let text = gffi::g_strdup_printf(c"%s (%u)".as_ptr(), group_title(d.group),
                                         gio::g_list_model_get_n_items(d.children.cast()));
        gtk::gtk_label_set_text(name.cast(), text);
        gffi::g_free(text.cast());
        connect(row.cast(), c"notify::expanded", on_row_expanded as unsafe extern "C" fn(_, _, _), data);
        return;
    }
    gtk::gtk_widget_remove_css_class(name, c"git-group".as_ptr());
    gtk::gtk_widget_add_css_class(name, c"git-name".as_ptr());
    gtk::gtk_label_set_text(name.cast(), item_name(d));
    let time;
    if let Some(s) = &d.stash {
        gtk::gtk_widget_set_tooltip_text(name, null());
        gtk::gtk_label_set_text(message.cast(), s.message.as_ptr());
        gtk::gtk_widget_set_tooltip_text(message, s.message.as_ptr());
        time = s.time;
    } else if let Some(t) = &d.tag {
        gtk::gtk_widget_set_tooltip_text(name,
                                         if t.annotated { tr_static("Annotated tag") } else { tr_static("Lightweight tag") });
        gtk::gtk_label_set_text(message.cast(), t.subject.as_ptr());
        gtk::gtk_widget_set_tooltip_text(message, t.message.as_ptr());
        gtk::gtk_label_set_text(hash.cast(), t.short_hash.as_deref().unwrap_or(c"").as_ptr());
        time = t.time;
    } else {
        return;
    }
    let ago = relative_date(time);
    let when = exact_date(time);
    gtk::gtk_label_set_text(date.cast(), ago);
    gtk::gtk_widget_set_tooltip_text(date, when);
    gffi::g_free(when.cast());
    gffi::g_free(ago.cast());
}

unsafe extern "C" fn on_row_unbind(_factory: *mut gtk::GtkSignalListItemFactory, li: *mut gtk::GtkListItem,
                                   data: *mut c_void) {
    let row = gtk::gtk_list_item_get_item(li);
    if !row.is_null() {
        let func = on_row_expanded as unsafe extern "C" fn(_, _, _) as *mut c_void;
        gobject::g_signal_handlers_disconnect_matched(row.cast(), gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA,
                                                      0, 0, null_mut(), func, data);
    }
    gtk::gtk_tree_expander_set_list_row(gtk::gtk_list_item_get_child(li).cast(), null_mut());
}

/// Cancel the reads running (at exit)
///
/// # Safety
/// `v` is NULL or a view.
pub unsafe extern "C" fn git_stash_view_cancel(v: *mut GitStashView) {
    if !v.is_null() {
        cancel_reads(&mut *v);
    }
}

/// With the view's widget
unsafe extern "C" fn git_stash_view_free(data: *mut c_void) {
    let mut v = Box::from_raw(data as *mut GitStashView);
    cancel_reads(&mut v);
    clear_object(&mut v.groups);
    clear_object(&mut v.detail_buf);
    gffi::g_free(v.root.cast());
    gffi::g_free(v.selected_name.cast());
}

/// A new view; freed with its widget
///
/// # Safety
/// `app` is the application's data.
pub unsafe extern "C" fn git_stash_view_new(app: *mut AppData) -> *mut GitStashView {
    ensure_css();
    let v = Box::into_raw(Box::new(GitStashView { app, widget: null_mut(), groups: null_mut(), tree: null_mut(),
                                                  selection: null_mut(), unfolded: [true; GROUP_COUNT],
                                                  summary_label: null_mut(), header_label: null_mut(),
                                                  detail_buf: null_mut(), root: null_mut(),
                                                  selected_name: null_mut(), selected_group: GROUP_STASHES,
                                                  cancellable: null_mut(), show_cancellable: null_mut() }));
    let vp: *mut c_void = v.cast();
    let v = &mut *v;

    v.groups = gio::g_list_store_new(item_type());
    v.tree = gtk::gtk_tree_list_model_new(gobject::g_object_ref(v.groups.cast()).cast(), FALSE, FALSE,
                                          Some(children_of),
                                          null_mut(), None);
    v.selection = gtk::gtk_single_selection_new(v.tree.cast());
    gtk::gtk_single_selection_set_autoselect(v.selection, FALSE);
    gtk::gtk_single_selection_set_can_unselect(v.selection, TRUE);
    connect(v.selection.cast(), c"notify::selected-item", on_selection_changed as unsafe extern "C" fn(_, _, _), vp);

    let factory = gtk::gtk_signal_list_item_factory_new();
    connect(factory.cast(), c"setup", on_row_setup as unsafe extern "C" fn(_, _, _), vp);
    connect(factory.cast(), c"bind", on_row_bind as unsafe extern "C" fn(_, _, _), vp);
    connect(factory.cast(), c"unbind", on_row_unbind as unsafe extern "C" fn(_, _, _), vp);
    let list = gtk::gtk_list_view_new(v.selection.cast(), factory);
    let keys = gtk::gtk_event_controller_key_new();
    connect(keys.cast(), c"key-pressed", on_list_key as unsafe extern "C" fn(_, _, _, _, _) -> _, vp);
    gtk::gtk_widget_add_controller(list, keys);
    gtk::gtk_widget_set_name(list, c"git-stash-tags".as_ptr());
    gtk::gtk_widget_set_tooltip_text(list, tr_static("Enter: fold or unfold the group; right click: copy"));
    connect(list.cast(), c"activate", on_activate as unsafe extern "C" fn(_, _, _), vp);
    focus_route_attach_list(app, list, v.selection);

    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_widget_set_vexpand(scroll, TRUE);
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), list);
    gtk::gtk_widget_set_size_request(scroll, -1, 120);

    v.summary_label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(v.summary_label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(v.summary_label.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_add_css_class(v.summary_label, c"cell-muted".as_ptr());
    gtk::gtk_widget_set_margin_start(v.summary_label, 12);
    gtk::gtk_widget_set_margin_top(v.summary_label, 6);
    gtk::gtk_widget_set_margin_bottom(v.summary_label, 6);
    gtk::gtk_widget_set_visible(v.summary_label, FALSE);

    let list_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_box_append(list_box.cast(), v.summary_label);
    gtk::gtk_box_append(list_box.cast(), scroll);

    // Below: the entry and its content
    let header_bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_set_name(header_bar, c"git-header-bar".as_ptr());
    v.header_label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(v.header_label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(v.header_label.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(v.header_label, TRUE);
    gtk::gtk_box_append(header_bar.cast(), v.header_label);

    v.detail_buf = gtk::gtk_text_buffer_new(null_mut());
    let detail_view = gtk::gtk_text_view_new_with_buffer(v.detail_buf);
    gtk::gtk_text_view_set_editable(detail_view.cast(), FALSE);
    gtk::gtk_text_view_set_cursor_visible(detail_view.cast(), FALSE);
    set_view_text_padding(detail_view);
    set_view_monospace(detail_view, TRUE);
    apply_viewer_background(detail_view);
    let detail_scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_widget_set_vexpand(detail_scroll, TRUE);
    gtk::gtk_scrolled_window_set_policy(detail_scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(detail_scroll.cast(), detail_view);

    let detail_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_box_append(detail_box.cast(), header_bar);
    gtk::gtk_box_append(detail_box.cast(), detail_scroll);

    let paned = gtk::gtk_paned_new(gtk::GTK_ORIENTATION_VERTICAL);
    paned_use_thin_handle(paned);
    gtk::gtk_widget_set_hexpand(paned, TRUE);
    gtk::gtk_widget_set_vexpand(paned, TRUE);
    gtk::gtk_paned_set_start_child(paned.cast(), list_box);
    gtk::gtk_paned_set_shrink_start_child(paned.cast(), FALSE);
    gtk::gtk_paned_set_end_child(paned.cast(), detail_box);
    gtk::gtk_paned_set_shrink_end_child(paned.cast(), FALSE);
    gtk::gtk_paned_set_position(paned.cast(), 220);

    v.widget = paned;
    gobject::g_object_set_data_full(paned.cast(), GIT_STASH_VIEW_KEY.as_ptr(), vp, Some(git_stash_view_free));
    connect(paned.cast(), c"map", on_view_map as unsafe extern "C" fn(_, _), vp);
    v
}

/// # Safety
/// `v` is NULL or a view.
pub unsafe extern "C" fn git_stash_view_widget(v: *mut GitStashView) -> *mut Widget {
    if v.is_null() {
        null_mut()
    } else {
        (*v).widget
    }
}
