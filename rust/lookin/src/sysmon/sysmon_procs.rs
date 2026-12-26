//! The process list of the System Monitor tab (sysmon/sysmon_procs.rs):
//! a GtkColumnView (name, PID, user, CPU %, memory, threads, state) sorted
//! by a click on a column header, by CPU at first, filtered by the words of
//! a search field. Read only: the rows are kept from one update to the next
//! (by PID) and changed in place, the selection and the scroll position
//! stay. The row is a glib-rs subclass (SysmonProc) with its "changed"
//! signal.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::core::proc_query::{self, ProcQuery, ProcQueryRow};
use crate::core::sysstat::{sysstat_page_size, SysProc};
use crate::core::sysstat_host::sysstat_host_has_proc_state;
use crate::gettext::tr;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::widgets::focus_route::attach_list;
use gtk4 as gtk;
use gtk4::glib;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::subclass::Signal;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::c_char;
use std::rc::{Rc, Weak};
use std::sync::OnceLock;

const PROCS_KEY: &str = "lookin-sysmon-procs";
const HANDLER_KEY: &str = "lookin-sysmon-handler";

/// A column of the list
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Column {
    Name,
    Pid,
    User,
    Cpu,
    Mem,
    Threads,
    State,
}

/// Readings a row stays shown once its values no longer match (cpu>10 for
/// a process around 10%): it does not blink in and out every second
const GRACE: u32 = 3;

// --- One process, as shown ---------------------------------------------------

#[derive(Default)]
pub(crate) struct ProcData {
    pid: i32,
    name: Vec<u8>,
    user: Vec<u8>,
    cpu: f64,
    rss: u64,
    threads: u32,
    state: c_char,
    seen: u32,      // generation of the last update that listed it
    grace: u32,     // readings it stays shown when its values no longer match the filter (0: hidden)
    pinnable: bool, // shown under the current filter: kept while selected
    pinned: bool,   // shown only because it is selected
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct SysmonProc {
        pub(crate) d: RefCell<ProcData>,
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

impl SysmonProc {
    fn d(&self) -> &RefCell<ProcData> {
        &self.imp().d
    }
}

/// The row of an item of the models
fn proc_of(item: &glib::Object) -> Option<&SysmonProc> {
    item.downcast_ref::<SysmonProc>()
}

struct Procs {
    store: gio::ListStore,
    by_pid: RefCell<HashMap<i32, SysmonProc>>, // the rows in the store
    selection: gtk::SingleSelection,
    filter: gtk::CustomFilter,
    query: RefCell<Option<ProcQuery>>, // the filter, None: every row
    view: gtk::ColumnView,
    page_size: Cell<u64>,
    generation: Cell<u32>,
}

use gtk4::gio;

fn state_name(state: c_char) -> String {
    let name = match state as u8 {
        b'R' => tr("Running"),
        b'S' => tr("Sleeping"),
        b'D' => tr("Waiting"),
        b'Z' => tr("Zombie"),
        b'T' | b't' => tr("Stopped"),
        b'I' => tr("Idle"),
        _ => return "?".into(),
    };
    name.to_string()
}

impl Column {
    /// Width of a column's cells in characters: a fixed natural width, so the
    /// columns keep their place whatever the rows show
    fn cell_chars(self) -> i32 {
        match self {
            Column::Name => 20,
            Column::Pid => 7,
            Column::User => 10,
            Column::Cpu => 6,
            Column::Mem => 9,
            Column::Threads => 5,
            Column::State => 9,
        }
    }
}

impl ProcData {
    /// Text of a cell
    fn cell_text(&self, col: Column) -> String {
        match col {
            Column::Name => String::from_utf8_lossy(&self.name).into_owned(),
            Column::Pid => self.pid.to_string(),
            Column::User => String::from_utf8_lossy(&self.user).into_owned(),
            Column::Cpu => String::from_utf8_lossy(&crate::glib::printf_f("%.1f", &[self.cpu])).into_owned(),
            Column::Mem => String::from_utf8_lossy(&crate::glib::format_size(self.rss)).into_owned(),
            Column::Threads => self.threads.to_string(),
            Column::State => state_name(self.state),
        }
    }
}

impl Column {
    fn is_numeric(self) -> bool {
        matches!(self, Column::Pid | Column::Cpu | Column::Mem | Column::Threads)
    }
}

/// The text of a cell, set only when it differs (no relayout otherwise)
fn show_cell(p: &SysmonProc, label: &gtk::Label, col: Column) {
    let text = p.d().borrow().cell_text(col);
    if label.text() != text {
        label.set_text(&text);
    }
}

/// The "changed" handler of the row a cell shows
type Handler = RefCell<Option<(SysmonProc, glib::SignalHandlerId)>>;

impl Column {
    fn factory(self) -> gtk::SignalListItemFactory {
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
            let label = gtk::Label::new(None);
            label.set_xalign(if self.is_numeric() { 1.0 } else { 0.0 });
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            label.set_width_chars(self.cell_chars());
            label.set_max_width_chars(self.cell_chars());
            if self.is_numeric() {
                label.add_css_class("sysmon-num");
            }
            set_rust_data(&label, HANDLER_KEY, Rc::new(Handler::default()));
            item.set_child(Some(&label));
        });
        factory.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
            let Some(label) = item.child().and_downcast::<gtk::Label>() else { return };
            let Some(p) = item.item().and_downcast::<SysmonProc>() else { return };
            show_cell(&p, &label, self);
            let weak = label.downgrade();
            let id = p.connect_local("changed", false, move |args| {
                let p = args[0].get::<SysmonProc>().ok()?;
                if let Some(label) = weak.upgrade() {
                    show_cell(&p, &label, self);
                }
                None
            });
            if let Some(h) = rust_data::<_, Handler>(&label, HANDLER_KEY) {
                h.replace(Some((p, id)));
            }
        });
        factory.connect_unbind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
            let Some(label) = item.child() else { return };
            if let Some((p, id)) = rust_data::<_, Handler>(&label, HANDLER_KEY).and_then(|h| h.take()) {
                p.disconnect(id);
            }
        });
        factory
    }
}

fn cmp_num(a: f64, b: f64) -> i32 {
    if a < b {
        -1
    } else if a > b {
        1
    } else {
        0
    }
}

impl ProcData {
    fn compare_by(&self, q: &ProcData, col: Column) -> i32 {
        match col {
            Column::Name => crate::glib::utf8_collate(&self.name, &q.name),
            Column::Pid => cmp_num(self.pid as f64, q.pid as f64),
            Column::User => crate::glib::utf8_collate(&self.user, &q.user),
            Column::Cpu => {
                let c = cmp_num(self.cpu, q.cpu);
                if c != 0 {
                    c
                } else {
                    cmp_num(self.rss as f64, q.rss as f64)
                }
            }
            Column::Mem => cmp_num(self.rss as f64, q.rss as f64),
            Column::Threads => cmp_num(self.threads as f64, q.threads as f64),
            Column::State => cmp_num(self.state as f64, q.state as f64),
        }
    }
}

/// Ties by PID: a stable order, rows do not swap places at each update
fn compare(a: &glib::Object, b: &glib::Object, col: Column) -> gtk::Ordering {
    let (Some(a), Some(b)) = (proc_of(a), proc_of(b)) else { return gtk::Ordering::Equal };
    let (p, q) = (a.d().borrow(), b.d().borrow());
    let c = p.compare_by(&q, col);
    let c = if c != 0 { c } else { cmp_num(p.pid as f64, q.pid as f64) };
    gtk::Ordering::from(c.cmp(&0))
}

fn add_column(view: &gtk::ColumnView, title: &str, col: Column, expand: bool) -> gtk::ColumnViewColumn {
    let c = gtk::ColumnViewColumn::new(Some(title), Some(col.factory()));
    c.set_expand(expand);
    c.set_resizable(true);
    c.set_sorter(Some(&gtk::CustomSorter::new(move |a, b| compare(a, b, col))));
    view.append_column(&c);
    c
}

impl ProcData {
    fn query_row(&self) -> ProcQueryRow<'_> {
        ProcQueryRow {
            name: &self.name,
            user: &self.user,
            pid: self.pid,
            cpu: self.cpu,
            rss: self.rss,
            threads: self.threads,
        }
    }
}

/// After a reading (or a new filter): the values of the row against the
/// filter. True when that shows or hides it.
fn rate_values(query: Option<&ProcQuery>, p: &mut ProcData, reset: bool) -> bool {
    let was = p.grace > 0;
    let r = p.query_row();
    if query.is_none_or(|q| !q.has_conditions() || q.match_values(&r)) {
        p.grace = GRACE;
    } else if reset {
        p.grace = 0;
    } else if p.grace > 0 {
        p.grace -= 1;
    }
    was != (p.grace > 0)
}

impl Procs {
    /// Every word in the name, the user or the PID, and the values matching
    /// (or matched in the last readings); the selected row stays shown when its
    /// values no longer match
    fn matches(&self, item: &glib::Object) -> bool {
        let Some(proc_) = proc_of(item) else { return true };
        let mut p = proc_.d().borrow_mut();
        p.pinned = false;
        let query = self.query.borrow();
        let Some(query) = query.as_ref() else { return true };
        if !query.match_words(&p.query_row()) {
            return false;
        }
        if p.grace > 0 {
            p.pinnable = true;
            return true;
        }
        let selected = self.selection.selected_item();
        p.pinned = p.pinnable && selected.as_ref() == Some(item);
        p.pinned
    }
}

fn procs_of(procs: &gtk::Widget) -> Option<Rc<Procs>> {
    rust_data::<_, Procs>(procs, PROCS_KEY)
}

/// The list in its scrolled window; the navigation keys of the global mode
/// move in it (focus_route attach_list()). `app` is the application's
/// data, alive as long as the list.
pub fn sysmon_procs_new(app: App) -> gtk::Widget {
    let view = gtk::ColumnView::new(None::<gtk::SelectionModel>);
    view.set_widget_name("sysmon-procs");
    view.add_css_class("data-table");
    view.set_show_column_separators(false);
    add_column(&view, &tr("Process"), Column::Name, true);
    add_column(&view, &tr("PID"), Column::Pid, false);
    add_column(&view, &tr("User"), Column::User, false);
    let cpu = add_column(&view, &tr("CPU %"), Column::Cpu, false);
    add_column(&view, &tr("Memory"), Column::Mem, false);
    add_column(&view, &tr("Threads"), Column::Threads, false);
    if sysstat_host_has_proc_state() {
        add_column(&view, &tr("State"), Column::State, false);
    }

    let store = gio::ListStore::new::<SysmonProc>();
    let ps = Rc::new_cyclic(|weak: &Weak<Procs>| {
        let weak = weak.clone();
        let filter = gtk::CustomFilter::new(move |item| weak.upgrade().is_none_or(|ps| ps.matches(item)));
        let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
        let sorted = gtk::SortListModel::new(Some(filtered), view.sorter());
        let selection = gtk::SingleSelection::new(Some(sorted));
        selection.set_autoselect(false);
        selection.set_can_unselect(true);
        Procs {
            store: store.clone(),
            by_pid: RefCell::default(),
            selection,
            filter,
            query: RefCell::new(None),
            view: view.clone(),
            page_size: Cell::new(sysstat_page_size()),
            generation: Cell::new(0),
        }
    });
    view.set_model(Some(&ps.selection));
    view.sort_by_column(Some(&cpu), gtk::SortType::Descending);
    attach_list(app, &view, &ps.selection);

    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
    scroll.set_hexpand(true);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&view));
    let scroll: gtk::Widget = scroll.upcast();
    set_rust_data(&scroll, PROCS_KEY, ps);
    scroll
}

/// The column view inside, to focus
pub fn sysmon_procs_view(procs: &gtk::Widget) -> Option<gtk::Widget> {
    procs_of(procs).map(|ps| ps.view.clone().upcast())
}

/// Show only the processes whose name, user or PID hold every word of text
/// (any case); None or blank: every process
pub fn sysmon_procs_set_filter(procs: &gtk::Widget, text: Option<&[u8]>) {
    let Some(ps) = procs_of(procs) else { return };
    ps.query.replace(text.and_then(proc_query::parse));
    {
        let query = ps.query.borrow();
        for item in ps.store.iter::<SysmonProc>().flatten() {
            let mut p = item.d().borrow_mut();
            rate_values(query.as_ref(), &mut p, true);
            p.pinnable = false;
        }
    }
    ps.filter.changed(gtk::FilterChange::Different);
}

/// Rows shown (after the filter) and processes listed
pub fn sysmon_procs_counts(procs: &gtk::Widget) -> (u32, u32) {
    procs_of(procs).map_or((0, 0), |ps| (ps.selection.n_items(), ps.store.n_items()))
}

/// A filter is set
pub fn sysmon_procs_filtered(procs: &gtk::Widget) -> bool {
    procs_of(procs).is_some_and(|ps| ps.query.borrow().is_some())
}

impl ProcData {
    /// Copy a reading into a row: true when a value changed; *renamed set when
    /// the name or the user changed (the filter looks at them)
    fn fill_proc(&mut self, sp: &SysProc, page_size: u64, renamed: &mut bool) -> bool {
        let name = sp.name.as_bytes();
        let user = sp.user.as_bytes();
        let rss = sp.rss_pages.wrapping_mul(page_size);
        let mut changed = false;
        if self.name != name {
            self.name = name.to_vec();
            changed = true;
            *renamed = true;
        }
        if self.user != user {
            self.user = user.to_vec();
            changed = true;
            *renamed = true;
        }
        if self.cpu != sp.cpu_percent || self.rss != rss || self.threads != sp.threads || self.state != sp.state {
            self.cpu = sp.cpu_percent;
            self.rss = rss;
            self.threads = sp.threads;
            self.state = sp.state;
            changed = true;
        }
        changed
    }
}

/// Is the row at pos of the sorted list in order with its neighbours?
fn in_order(sorted: &gio::ListModel, sorter: &gtk::Sorter, pos: u32, item: &glib::Object) -> bool {
    let n = sorted.n_items();
    let mut ok = true;
    if pos > 0 {
        if let Some(prev) = sorted.item(pos - 1) {
            ok = sorter.compare(&prev, item) != gtk::Ordering::Larger;
        }
    }
    if ok && pos + 1 < n {
        if let Some(next) = sorted.item(pos + 1) {
            ok = sorter.compare(item, &next) != gtk::Ordering::Larger;
        }
    }
    ok
}

/// Replace item by itself in the store: the models above place it again
fn replace_itself(store: &gio::ListStore, item: &SysmonProc) {
    if let Some(pos) = store.find(item) {
        store.splice(pos, 1, std::slice::from_ref(item));
    }
}

impl Procs {
    /// Move the changed rows whose place changed, and only them: each one is
    /// replaced by itself in the store, which the sorted list inserts at its
    /// new place (a resort of the whole list would rebuild every row widget,
    /// the rows that did not move too). Unchanged rows stay in order between
    /// them, so the list is sorted once every changed row is in order with its
    /// neighbours; a few passes, then a resort if it still is not.
    fn reorder(&self, updated: &[SysmonProc]) {
        if updated.is_empty() {
            return;
        }
        let Some(sorter) = self.view.sorter() else { return };
        let Some(sorted) = self.selection.model() else { return };
        let changed: HashSet<SysmonProc> = updated.iter().cloned().collect();
        let mut moving: Vec<SysmonProc> = Vec::new();
        for _pass in 0..4 {
            moving.clear();
            for pos in 0..sorted.n_items() {
                let Some(item) = sorted.item(pos) else { continue };
                if let Some(p) = proc_of(&item) {
                    if changed.contains(p) && !in_order(&sorted, &sorter, pos, &item) {
                        moving.push(p.clone());
                    }
                }
            }
            for item in &moving {
                replace_itself(&self.store, item);
            }
            if moving.is_empty() {
                break;
            }
        }
        if !moving.is_empty() {
            sorter.changed(gtk::SorterChange::Different);
        }
    }
}

/// Memory page size of the machine shown (its rss_pages are in pages)
pub fn sysmon_procs_set_page_size(procs: &gtk::Widget, page_size: u64) {
    if let Some(ps) = procs_of(procs) {
        if page_size > 0 {
            ps.page_size.set(page_size);
        }
    }
}

/// Show these processes (read only). The rows stay from one update to the
/// next (found by PID): only the cells whose text changes are set, and the
/// sorted list moves only the rows whose place changes (the selection and
/// the scroll position follow)
pub fn sysmon_procs_update(procs: &gtk::Widget, list: Option<&[SysProc]>) {
    let Some(ps) = procs_of(procs) else { return };
    let Some(list) = list else { return };
    let gen = ps.generation.get().wrapping_add(1);
    ps.generation.set(gen);
    let page_size = ps.page_size.get();

    let mut added: Vec<SysmonProc> = Vec::new();
    let mut updated: Vec<SysmonProc> = Vec::new();
    let mut refilter: Vec<SysmonProc> = Vec::new(); // rows the filter now shows or hides
    let selected = ps.selection.selected_item();
    let mut renamed = false;
    {
        let query = ps.query.borrow();
        let mut by_pid = ps.by_pid.borrow_mut();
        for sp in list {
            let existing = by_pid.get(&sp.pid).cloned();
            if existing.as_ref().is_some_and(|p| p.d().borrow().seen == gen) {
                continue; // listed twice
            }
            let p = match existing {
                None => {
                    let p: SysmonProc = glib::Object::new();
                    {
                        let mut d = p.d().borrow_mut();
                        d.pid = sp.pid;
                        let mut unused = false;
                        d.fill_proc(sp, page_size, &mut unused);
                        rate_values(query.as_ref(), &mut d, true);
                    }
                    by_pid.insert(sp.pid, p.clone());
                    added.push(p.clone());
                    p
                }
                Some(p) => {
                    let mut d = p.d().borrow_mut();
                    if d.fill_proc(sp, page_size, &mut renamed) {
                        updated.push(p.clone());
                    }
                    // Shown or hidden by its values, or kept only while it was selected
                    if rate_values(query.as_ref(), &mut d, false)
                        || (d.pinned && selected.as_ref() != Some(p.upcast_ref::<glib::Object>()))
                    {
                        refilter.push(p.clone());
                    }
                    drop(d);
                    p
                }
            };
            p.d().borrow_mut().seen = gen;
        }
    }

    // The processes gone, then the new ones, a row at a time: rows removed
    // or added together would be scattered in the sorted list, which would
    // report one change spanning them all and rebuild every row between
    let mut i = ps.store.n_items();
    while i > 0 {
        if let Some(item) = ps.store.item(i - 1).and_downcast::<SysmonProc>() {
            let (seen, pid) = {
                let d = item.d().borrow();
                (d.seen, d.pid)
            };
            if seen != gen {
                ps.by_pid.borrow_mut().remove(&pid);
                ps.store.remove(i - 1);
            }
        }
        i -= 1;
    }
    if ps.store.n_items() == 0 {
        // first reading: in one go
        ps.store.splice(0, 0, &added);
    } else {
        for p in &added {
            ps.store.append(p);
        }
    }

    // A row renamed may now match the filter, or no longer; the rows shown
    // or hidden by their values are replaced by themselves in the store,
    // which the filter looks at again (a row at a time, as above)
    let filtered = ps.query.borrow().is_some();
    if renamed && filtered {
        ps.filter.changed(gtk::FilterChange::Different);
    } else if filtered {
        for p in &refilter {
            replace_itself(&ps.store, p);
        }
    }

    // New values: the cells shown, then the order
    for p in &updated {
        p.emit_by_name::<()>("changed", &[]);
    }
    ps.reorder(&updated);
}
