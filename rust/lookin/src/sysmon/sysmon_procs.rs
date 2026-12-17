//! The process list of the System Monitor tab (src/sysmon/sysmon_procs.h):
//! a GtkColumnView (name, PID, user, CPU %, memory, threads, state) sorted
//! by a click on a column header, by CPU at first, filtered by the words of
//! a search field. Read only: the rows are kept from one update to the next
//! (by PID) and changed in place, the selection and the scroll position
//! stay.
//!
//! Written on the C API of GTK, as the C was; the row is a glib-rs
//! subclass (SysmonProc) with its "changed" signal.

use crate::core::app_types::AppData;
use crate::core::proc_query::{proc_query_free, proc_query_has_conditions, proc_query_match_values,
                              proc_query_match_words, proc_query_parse, ProcQuery, ProcQueryRow};
use crate::core::sysstat::{sysstat_page_size, SysProc};
use crate::core::sysstat_host::sysstat_host_has_proc_state;
use crate::gettext::tr_static;
use crate::widgets::focus_route::focus_route_attach_list;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::prelude::*;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::subclass::Signal;
use gtk4::glib::translate::{from_glib_borrow, Borrowed, IntoGlib, IntoGlibPtr};
use std::cell::UnsafeCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use std::sync::OnceLock;

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const PROCS_KEY: &CStr = c"lookin-sysmon-procs";
const COLUMN_KEY: &CStr = c"lookin-sysmon-column";
const HANDLER_KEY: &CStr = c"lookin-sysmon-handler";

const COL_NAME: c_int = 0;
const COL_PID: c_int = 1;
const COL_USER: c_int = 2;
const COL_CPU: c_int = 3;
const COL_MEM: c_int = 4;
const COL_THREADS: c_int = 5;
const COL_STATE: c_int = 6;

/// Readings a row stays shown once its values no longer match (cpu>10 for
/// a process around 10%): it does not blink in and out every second
const GRACE: c_uint = 3;

// --- One process, as shown ---------------------------------------------------

pub(crate) struct ProcData {
    pid: c_int,
    name: *mut c_char,
    user: *mut c_char,
    cpu: f64,
    rss: u64,
    threads: c_uint,
    state: c_char,
    seen: c_uint,   // generation of the last update that listed it
    grace: c_uint,  // readings it stays shown when its values no longer match the filter (0: hidden)
    pinnable: bool, // shown under the current filter: kept while selected
    pinned: bool,   // shown only because it is selected
}

impl Default for ProcData {
    fn default() -> Self {
        ProcData { pid: 0, name: null_mut(), user: null_mut(), cpu: 0.0, rss: 0, threads: 0, state: 0, seen: 0,
                   grace: 0, pinnable: false, pinned: false }
    }
}

impl Drop for ProcData {
    fn drop(&mut self) {
        // SAFETY: GLib strings or NULL
        unsafe {
            gffi::g_free(self.name.cast());
            gffi::g_free(self.user.cast());
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct SysmonProc {
        pub(crate) d: UnsafeCell<ProcData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SysmonProc {
        const NAME: &'static str = "SysmonProc";
        type Type = super::SysmonProc;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for SysmonProc {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            // A value of the row changed: its cells show it again
            SIGNALS.get_or_init(|| vec![Signal::builder("changed").run_last().build()])
        }
    }
}

glib::wrapper! {
    pub struct SysmonProc(ObjectSubclass<imp::SysmonProc>);
}

type Proc = *mut gobject::GObject;

/// The data of a row (alive as long as it)
unsafe fn data_of<'a>(p: *mut c_void) -> &'a mut ProcData {
    let obj: Borrowed<SysmonProc> = from_glib_borrow(p as *mut <SysmonProc as ObjectType>::GlibType);
    &mut *obj.imp().d.get()
}

fn proc_type() -> gffi::GType {
    SysmonProc::static_type().into_glib()
}

struct Procs {
    store: *mut gio::GListStore,
    by_pid: *mut gffi::GHashTable, // pid -> SysmonProc in the store (borrowed)
    selection: *mut gtk::GtkSingleSelection,
    filter: *mut gtk::GtkCustomFilter,
    query: *mut ProcQuery, // the filter, NULL: every row
    view: *mut Widget,
    page_size: u64,
    generation: c_uint,
}

fn state_name(state: c_char) -> *const c_char {
    match state as u8 {
        b'R' => tr_static("Running"),
        b'S' => tr_static("Sleeping"),
        b'D' => tr_static("Waiting"),
        b'Z' => tr_static("Zombie"),
        b'T' | b't' => tr_static("Stopped"),
        b'I' => tr_static("Idle"),
        _ => c"?".as_ptr(),
    }
}

/// Width of a column's cells in characters: a fixed natural width, so the
/// columns keep their place whatever the rows show
fn cell_chars(col: c_int) -> c_int {
    match col {
        COL_NAME => 20,
        COL_PID => 7,
        COL_USER => 10,
        COL_CPU => 6,
        COL_MEM => 9,
        COL_THREADS => 5,
        COL_STATE => 9,
        _ => 8,
    }
}

/// Text of a cell
unsafe fn cell_text(p: &ProcData, col: c_int) -> *mut c_char {
    match col {
        COL_NAME => gffi::g_strdup(p.name),
        COL_PID => gffi::g_strdup_printf(c"%d".as_ptr(), p.pid),
        COL_USER => gffi::g_strdup(p.user),
        COL_CPU => gffi::g_strdup_printf(c"%.1f".as_ptr(), p.cpu),
        COL_MEM => gffi::g_format_size(p.rss),
        COL_THREADS => gffi::g_strdup_printf(c"%u".as_ptr(), p.threads),
        COL_STATE => gffi::g_strdup(state_name(p.state)),
        _ => gffi::g_strdup(c"".as_ptr()),
    }
}

fn numeric(col: c_int) -> bool {
    matches!(col, COL_PID | COL_CPU | COL_MEM | COL_THREADS)
}

unsafe extern "C" fn on_setup(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, data: *mut c_void) {
    let col = data as isize as c_int;
    let label = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_label_set_xalign(label.cast(), if numeric(col) { 1.0 } else { 0.0 });
    gtk::gtk_label_set_ellipsize(label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_width_chars(label.cast(), cell_chars(col));
    gtk::gtk_label_set_max_width_chars(label.cast(), cell_chars(col));
    if numeric(col) {
        gtk::gtk_widget_add_css_class(label, c"sysmon-num".as_ptr());
    }
    gobject::g_object_set_data(label.cast(), COLUMN_KEY.as_ptr(), data);
    gtk::gtk_list_item_set_child(item, label);
}

/// The text of a cell, set only when it differs (no relayout otherwise)
unsafe fn show_cell(p: *mut c_void, label: *mut Widget) {
    let col = gobject::g_object_get_data(label.cast(), COLUMN_KEY.as_ptr()) as isize as c_int;
    let text = cell_text(data_of(p), col);
    if gffi::g_strcmp0(gtk::gtk_label_get_text(label.cast()), text) != 0 {
        gtk::gtk_label_set_text(label.cast(), text);
    }
    gffi::g_free(text.cast());
}

unsafe extern "C" fn on_proc_changed(p: *mut c_void, label: *mut c_void) {
    show_cell(p, label.cast());
}

unsafe extern "C" fn on_bind(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, _data: *mut c_void) {
    let p = gtk::gtk_list_item_get_item(item);
    let label = gtk::gtk_list_item_get_child(item);
    show_cell(p.cast(), label);
    type Changed = unsafe extern "C" fn(*mut c_void, *mut c_void);
    let id = gobject::g_signal_connect_data(p.cast(), c"changed".as_ptr(),
                                            Some(std::mem::transmute::<Changed, unsafe extern "C" fn()>(on_proc_changed)),
                                            label.cast(), None, 0);
    gobject::g_object_set_data(label.cast(), HANDLER_KEY.as_ptr(), id as usize as *mut c_void);
}

unsafe extern "C" fn on_unbind(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                               _data: *mut c_void) {
    let p = gtk::gtk_list_item_get_item(item);
    let label = gtk::gtk_list_item_get_child(item);
    let id = gobject::g_object_get_data(label.cast(), HANDLER_KEY.as_ptr()) as usize as std::ffi::c_ulong;
    if !p.is_null() && id != 0 {
        gobject::g_signal_handler_disconnect(p.cast(), id);
    }
    gobject::g_object_set_data(label.cast(), HANDLER_KEY.as_ptr(), null_mut());
}

fn cmp_num(a: f64, b: f64) -> c_int {
    if a < b {
        -1
    } else if a > b {
        1
    } else {
        0
    }
}

unsafe fn compare_column(p: &ProcData, q: &ProcData, col: c_int) -> c_int {
    match col {
        COL_NAME => gffi::g_utf8_collate(p.name, q.name),
        COL_PID => cmp_num(p.pid as f64, q.pid as f64),
        COL_USER => gffi::g_utf8_collate(p.user, q.user),
        COL_CPU => {
            let c = cmp_num(p.cpu, q.cpu);
            if c != 0 {
                c
            } else {
                cmp_num(p.rss as f64, q.rss as f64)
            }
        }
        COL_MEM => cmp_num(p.rss as f64, q.rss as f64),
        COL_THREADS => cmp_num(p.threads as f64, q.threads as f64),
        COL_STATE => cmp_num(p.state as f64, q.state as f64),
        _ => 0,
    }
}

/// Ties by PID: a stable order, rows do not swap places at each update
unsafe extern "C" fn compare(a: *const c_void, b: *const c_void, data: *mut c_void) -> c_int {
    let (p, q) = (data_of(a.cast_mut()), data_of(b.cast_mut()));
    let c = compare_column(p, q, data as isize as c_int);
    if c != 0 {
        c
    } else {
        cmp_num(p.pid as f64, q.pid as f64)
    }
}

type FactoryHandler = unsafe extern "C" fn(*mut gtk::GtkSignalListItemFactory, *mut gtk::GtkListItem, *mut c_void);

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: FactoryHandler, data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(),
                                   Some(std::mem::transmute::<FactoryHandler, unsafe extern "C" fn()>(handler)), data,
                                   None, 0);
}

unsafe fn add_column(view: *mut Widget, title: *const c_char, col: c_int, expand: bool)
                     -> *mut gtk::GtkColumnViewColumn {
    let factory = gtk::gtk_signal_list_item_factory_new();
    let data = col as isize as *mut c_void;
    connect(factory.cast(), c"setup", on_setup, data);
    connect(factory.cast(), c"bind", on_bind, data);
    connect(factory.cast(), c"unbind", on_unbind, data);
    let c = gtk::gtk_column_view_column_new(title, factory);
    gtk::gtk_column_view_column_set_expand(c, expand as Gboolean);
    gtk::gtk_column_view_column_set_resizable(c, TRUE);
    let sorter = gtk::gtk_custom_sorter_new(Some(compare), data, None);
    gtk::gtk_column_view_column_set_sorter(c, sorter.cast());
    gobject::g_object_unref(sorter.cast());
    gtk::gtk_column_view_append_column(view.cast(), c);
    gobject::g_object_unref(c.cast());
    c
}

fn query_row(p: &ProcData) -> ProcQueryRow {
    ProcQueryRow { name: p.name, user: p.user, pid: p.pid, cpu: p.cpu, rss: p.rss, threads: p.threads }
}

/// After a reading (or a new filter): the values of the row against the
/// filter. TRUE when that shows or hides it.
unsafe fn rate_values(ps: &Procs, p: &mut ProcData, reset: bool) -> bool {
    let was = p.grace > 0;
    let r = query_row(p);
    if proc_query_has_conditions(ps.query) == FALSE || proc_query_match_values(ps.query, &r) != FALSE {
        p.grace = GRACE;
    } else if reset {
        p.grace = 0;
    } else if p.grace > 0 {
        p.grace -= 1;
    }
    was != (p.grace > 0)
}

/// Every word in the name, the user or the PID, and the values matching
/// (or matched in the last readings); the selected row stays shown when its
/// values no longer match
unsafe extern "C" fn proc_matches(item: *mut gobject::GObject, data: *mut c_void) -> Gboolean {
    let ps = &*(data as *const Procs);
    let p = data_of(item.cast());
    p.pinned = false;
    if ps.query.is_null() {
        return TRUE;
    }
    let r = query_row(p);
    if proc_query_match_words(ps.query, &r) == FALSE {
        return FALSE;
    }
    if p.grace > 0 {
        p.pinnable = true;
        return TRUE;
    }
    let selected = if ps.selection.is_null() {
        null_mut()
    } else {
        gtk::gtk_single_selection_get_selected_item(ps.selection)
    };
    p.pinned = p.pinnable && selected == item.cast();
    p.pinned as Gboolean
}

unsafe extern "C" fn procs_free(data: *mut c_void) {
    let ps = Box::from_raw(data as *mut Procs);
    gobject::g_object_unref(ps.selection.cast()); // holds the sorted model, which holds the filter model and the store
    gobject::g_object_unref(ps.store.cast());
    proc_query_free(ps.query);
    gffi::g_hash_table_unref(ps.by_pid);
}

unsafe fn procs_of<'a>(procs: *mut Widget) -> Option<&'a mut Procs> {
    if procs.is_null() {
        return None;
    }
    (gobject::g_object_get_data(procs.cast(), PROCS_KEY.as_ptr()) as *mut Procs).as_mut()
}

/// The list in its scrolled window; the navigation keys of the global mode
/// move in it (focus_route_attach_list())
///
/// # Safety
/// `app` is the application's data, alive as long as the list.
#[no_mangle]
pub unsafe extern "C" fn sysmon_procs_new(app: *mut AppData) -> *mut Widget {
    let ps = Box::into_raw(Box::new(Procs {
        store: gio::g_list_store_new(proc_type()),
        by_pid: gffi::g_hash_table_new(Some(gffi::g_direct_hash), Some(gffi::g_direct_equal)),
        selection: null_mut(),
        filter: null_mut(),
        query: null_mut(),
        view: null_mut(),
        page_size: sysstat_page_size(),
        generation: 0,
    }));
    let p = &mut *ps;
    p.view = gtk::gtk_column_view_new(null_mut());
    let view = p.view;
    gtk::gtk_widget_set_name(view, c"sysmon-procs".as_ptr());
    gtk::gtk_widget_add_css_class(view, c"data-table".as_ptr());
    gtk::gtk_column_view_set_show_column_separators(view.cast(), FALSE);
    add_column(view, tr_static("Process"), COL_NAME, true);
    add_column(view, tr_static("PID"), COL_PID, false);
    add_column(view, tr_static("User"), COL_USER, false);
    let cpu = add_column(view, tr_static("CPU %"), COL_CPU, false);
    add_column(view, tr_static("Memory"), COL_MEM, false);
    add_column(view, tr_static("Threads"), COL_THREADS, false);
    if sysstat_host_has_proc_state() != FALSE {
        add_column(view, tr_static("State"), COL_STATE, false);
    }

    let sorter = gtk::gtk_column_view_get_sorter(view.cast());
    p.filter = gtk::gtk_custom_filter_new(Some(proc_matches), ps.cast(), None);
    let filtered = gtk::gtk_filter_list_model_new(gobject::g_object_ref(p.store.cast()).cast(), p.filter.cast());
    let sorted = gtk::gtk_sort_list_model_new(filtered.cast(), gobject::g_object_ref(sorter.cast()).cast());
    p.selection = gtk::gtk_single_selection_new(sorted.cast());
    gtk::gtk_single_selection_set_autoselect(p.selection, FALSE);
    gtk::gtk_single_selection_set_can_unselect(p.selection, TRUE);
    gtk::gtk_column_view_set_model(view.cast(), p.selection.cast());
    gtk::gtk_column_view_sort_by_column(view.cast(), cpu, gtk::GTK_SORT_DESCENDING);
    focus_route_attach_list(app, view, p.selection.cast());

    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_widget_set_hexpand(scroll, TRUE);
    gtk::gtk_widget_set_vexpand(scroll, TRUE);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), view);
    gobject::g_object_set_data_full(scroll.cast(), PROCS_KEY.as_ptr(), ps.cast(), Some(procs_free));
    scroll
}

/// The column view inside, to focus
///
/// # Safety
/// `procs` is NULL or a process list.
#[no_mangle]
pub unsafe extern "C" fn sysmon_procs_view(procs: *mut Widget) -> *mut Widget {
    procs_of(procs).map_or(null_mut(), |ps| ps.view)
}

/// Show only the processes whose name, user or PID hold every word of text
/// (any case); NULL or blank: every process
///
/// # Safety
/// `procs` is NULL or a process list, `text` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn sysmon_procs_set_filter(procs: *mut Widget, text: *const c_char) {
    let Some(ps) = procs_of(procs) else { return };
    proc_query_free(ps.query);
    ps.query = proc_query_parse(text);
    let model: *mut gio::GListModel = ps.store.cast();
    for i in 0..gio::g_list_model_get_n_items(model) {
        let item = gio::g_list_model_get_item(model, i);
        let p = data_of(item.cast());
        rate_values(ps, p, true);
        p.pinnable = false;
        gobject::g_object_unref(item.cast());
    }
    gtk::gtk_filter_changed(ps.filter.cast(), gtk::GTK_FILTER_CHANGE_DIFFERENT);
}

/// Rows shown (after the filter) and processes listed
///
/// # Safety
/// `procs` is NULL or a process list; `shown`, `total` NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn sysmon_procs_counts(procs: *mut Widget, shown: *mut c_uint, total: *mut c_uint) {
    let ps = procs_of(procs);
    if !shown.is_null() {
        *shown = ps.as_ref().map_or(0, |ps| gio::g_list_model_get_n_items(ps.selection.cast()));
    }
    if !total.is_null() {
        *total = ps.as_ref().map_or(0, |ps| gio::g_list_model_get_n_items(ps.store.cast()));
    }
}

/// A filter is set
///
/// # Safety
/// `procs` is NULL or a process list.
#[no_mangle]
pub unsafe extern "C" fn sysmon_procs_filtered(procs: *mut Widget) -> Gboolean {
    procs_of(procs).is_some_and(|ps| !ps.query.is_null()) as Gboolean
}

/// a C string, "" for NULL
unsafe fn or_empty(s: *const c_char) -> *const c_char {
    if s.is_null() {
        c"".as_ptr()
    } else {
        s
    }
}

/// Copy a reading into a row: TRUE when a value changed; *renamed set when
/// the name or the user changed (the filter looks at them)
unsafe fn fill_proc(p: &mut ProcData, sp: &SysProc, page_size: u64, renamed: &mut bool) -> bool {
    let name = or_empty(sp.name);
    let user = or_empty(sp.user);
    let rss = sp.rss_pages.wrapping_mul(page_size);
    let mut changed = false;
    if gffi::g_strcmp0(p.name, name) != 0 {
        gffi::g_free(p.name.cast());
        p.name = gffi::g_strdup(name);
        changed = true;
        *renamed = true;
    }
    if gffi::g_strcmp0(p.user, user) != 0 {
        gffi::g_free(p.user.cast());
        p.user = gffi::g_strdup(user);
        changed = true;
        *renamed = true;
    }
    if p.cpu != sp.cpu_percent || p.rss != rss || p.threads != sp.threads || p.state != sp.state {
        p.cpu = sp.cpu_percent;
        p.rss = rss;
        p.threads = sp.threads;
        p.state = sp.state;
        changed = true;
    }
    changed
}

/// Is the row at pos of the sorted list in order with its neighbours?
unsafe fn in_order(sorted: *mut gio::GListModel, sorter: *mut gtk::GtkSorter, pos: c_uint, item: *mut c_void) -> bool {
    let n = gio::g_list_model_get_n_items(sorted);
    let mut ok = true;
    if pos > 0 {
        let prev = gio::g_list_model_get_item(sorted, pos - 1);
        ok = gtk::gtk_sorter_compare(sorter, prev.cast(), item.cast()) != gtk::GTK_ORDERING_LARGER;
        gobject::g_object_unref(prev.cast());
    }
    if ok && pos + 1 < n {
        let next = gio::g_list_model_get_item(sorted, pos + 1);
        ok = gtk::gtk_sorter_compare(sorter, item.cast(), next.cast()) != gtk::GTK_ORDERING_LARGER;
        gobject::g_object_unref(next.cast());
    }
    ok
}

/// Replace item by itself in the store: the models above place it again (a
/// reference held meanwhile: the splice drops the store's before it adds)
unsafe fn replace_itself(store: *mut gio::GListStore, item: *mut c_void) {
    let mut pos: c_uint = 0;
    if gio::g_list_store_find(store, item.cast(), &mut pos) != FALSE {
        gobject::g_object_ref(item.cast());
        let mut one = item;
        gio::g_list_store_splice(store, pos, 1, (&mut one as *mut *mut c_void).cast(), 1);
        gobject::g_object_unref(item.cast());
    }
}

/// Move the changed rows whose place changed, and only them: each one is
/// replaced by itself in the store, which the sorted list inserts at its
/// new place (a resort of the whole list would rebuild every row widget,
/// the rows that did not move too). Unchanged rows stay in order between
/// them, so the list is sorted once every changed row is in order with its
/// neighbours; a few passes, then a resort if it still is not.
unsafe fn reorder(ps: &Procs, updated: &[Proc]) {
    if updated.is_empty() {
        return;
    }
    let sorter = gtk::gtk_column_view_get_sorter(ps.view.cast());
    let sorted = gtk::gtk_single_selection_get_model(ps.selection);
    let changed: std::collections::HashSet<usize> = updated.iter().map(|p| *p as usize).collect();
    let mut moving: Vec<*mut c_void> = Vec::new();
    for _pass in 0..4 {
        moving.clear();
        let n = gio::g_list_model_get_n_items(sorted);
        for pos in 0..n {
            let item = gio::g_list_model_get_item(sorted, pos);
            if changed.contains(&(item as usize)) && !in_order(sorted, sorter, pos, item.cast()) {
                moving.push(item.cast());
            }
            gobject::g_object_unref(item.cast());
        }
        for item in &moving {
            replace_itself(ps.store, *item);
        }
        if moving.is_empty() {
            break;
        }
    }
    if !moving.is_empty() {
        gtk::gtk_sorter_changed(sorter, gtk::GTK_SORTER_CHANGE_DIFFERENT);
    }
}

/// Memory page size of the machine shown (its rss_pages are in pages)
///
/// # Safety
/// `procs` is NULL or a process list.
#[no_mangle]
pub unsafe extern "C" fn sysmon_procs_set_page_size(procs: *mut Widget, page_size: u64) {
    if let Some(ps) = procs_of(procs) {
        if page_size > 0 {
            ps.page_size = page_size;
        }
    }
}

/// Show these processes (SysProc*, read only). The rows stay from one
/// update to the next (found by PID): only the cells whose text changes are
/// set, and the sorted list moves only the rows whose place changes (the
/// selection and the scroll position follow)
///
/// # Safety
/// `procs` is NULL or a process list, `list` NULL or an array of SysProc.
#[no_mangle]
pub unsafe extern "C" fn sysmon_procs_update(procs: *mut Widget, list: *mut gffi::GPtrArray) {
    let Some(ps) = procs_of(procs) else { return };
    if list.is_null() {
        return;
    }
    ps.generation = ps.generation.wrapping_add(1);
    let gen = ps.generation;

    let mut added: Vec<Proc> = Vec::new(); // a reference each
    let mut updated: Vec<Proc> = Vec::new();
    let mut refilter: Vec<Proc> = Vec::new(); // rows the filter now shows or hides
    let selected = gtk::gtk_single_selection_get_selected_item(ps.selection) as Proc;
    let mut renamed = false;
    for i in 0..(*list).len {
        let sp = &*(*(*list).pdata.add(i as usize) as *const SysProc);
        let key = sp.pid as isize as *const c_void;
        let mut p = gffi::g_hash_table_lookup(ps.by_pid, key) as Proc;
        if !p.is_null() && data_of(p.cast()).seen == gen {
            continue; // listed twice
        }
        if p.is_null() {
            let obj: SysmonProc = glib::Object::new();
            p = IntoGlibPtr::<*mut <SysmonProc as ObjectType>::GlibType>::into_glib_ptr(obj).cast();
            let d = data_of(p.cast());
            d.pid = sp.pid;
            let mut unused = false;
            fill_proc(d, sp, ps.page_size, &mut unused);
            rate_values(ps, d, true);
            gffi::g_hash_table_insert(ps.by_pid, d.pid as isize as *mut c_void, p.cast());
            added.push(p);
        } else {
            let d = data_of(p.cast());
            if fill_proc(d, sp, ps.page_size, &mut renamed) {
                updated.push(p);
            }
            // Shown or hidden by its values, or kept only while it was selected
            if rate_values(ps, d, false) || (d.pinned && p != selected) {
                refilter.push(p);
            }
        }
        data_of(p.cast()).seen = gen;
    }

    // The processes gone, then the new ones, a row at a time: rows removed
    // or added together would be scattered in the sorted list, which would
    // report one change spanning them all and rebuild every row between
    let model: *mut gio::GListModel = ps.store.cast();
    let mut i = gio::g_list_model_get_n_items(model);
    while i > 0 {
        let item = gio::g_list_model_get_item(model, i - 1);
        let d = data_of(item.cast());
        if d.seen != gen {
            gffi::g_hash_table_remove(ps.by_pid, d.pid as isize as *const c_void);
            gio::g_list_store_remove(ps.store, i - 1);
        }
        gobject::g_object_unref(item.cast());
        i -= 1;
    }
    if gio::g_list_model_get_n_items(model) == 0 {
        // first reading: in one go
        gio::g_list_store_splice(ps.store, 0, 0, added.as_mut_ptr().cast(), added.len() as c_uint);
    } else {
        for p in &added {
            gio::g_list_store_append(ps.store, (*p).cast());
        }
    }
    for p in added {
        gobject::g_object_unref(p);
    }

    // A row renamed may now match the filter, or no longer; the rows shown
    // or hidden by their values are replaced by themselves in the store,
    // which the filter looks at again (a row at a time, as above)
    if renamed && !ps.query.is_null() {
        gtk::gtk_filter_changed(ps.filter.cast(), gtk::GTK_FILTER_CHANGE_DIFFERENT);
    } else if !ps.query.is_null() {
        for p in &refilter {
            replace_itself(ps.store, (*p).cast());
        }
    }

    // New values: the cells shown, then the order
    for p in &updated {
        gobject::g_signal_emit_by_name(*p, c"changed".as_ptr());
    }
    reorder(ps, &updated);
}
