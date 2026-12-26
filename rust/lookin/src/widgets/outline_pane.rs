//! A tagbar beside some content (widgets/outline_pane.rs,
//! docs/code-nav.md): a resizable pane listing an outline
//! (code_outline_tree), symbols grouped by kind or in file order, or
//! headings nested by level. The owner gives the entries and the line of
//! its cursor; the pane builds the tree, keeps the rows the user collapsed,
//! follows the cursor and calls back to go to an entry. The list takes the
//! navigation keys of the owner's mode, and searches the names in a bar
//! (outline_keys.rs).
//!
//! The pane is an `OutlinePane` (a shared handle on its state); its
//! GtkPaned holds the state too, so the pane lives as long as its widget.
//! A row's item is a GObject type of its own (OutlineItem).

#![forbid(unsafe_code)]

use crate::code::code_outline_tree::OutlineSort;
use crate::code::code_outline_tree::{
    code_outline_entry_at_line, code_outline_tree, CodeOutlineEntry, CodeOutlineNode,
};
use crate::code::code_symbol::SymbolKind;
use crate::core::nav_keys::NavAction;
use crate::core::nav_keys::NavPrefix;
use crate::core::nav_keys::NavStyle;
use crate::gettext::tr;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::theme::icons::{icon_button, icon_button_content};
use crate::widgets::panels::use_thin_handle;
use gtk4 as gtk;
use gtk4::gio;
use gtk4::glib::{self, SourceId};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};

const DEFAULT_WIDTH: i32 = 180;
const MIN_WIDTH: i32 = 120;

// --- One row: a group of symbols or an entry -------------------------------

#[derive(Default)]
pub(super) struct ItemData {
    pub name: String,
    pub detail: Option<String>,
    pub key: String, // path of names, to keep a row collapsed across refreshes
    pub group: bool,
    pub kind: SymbolKind, // of the symbol, or of a group's symbols
    pub level: i32,       // heading level, 0 for a symbol
    pub declaration: bool,
    pub entry: i32,                       // index in the entries, -1 for a group
    pub children: Option<gio::ListStore>, // OutlineItem
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct OutlineItem {
        pub(super) d: OnceCell<ItemData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for OutlineItem {
        const NAME: &'static str = "OutlineItem";
        type Type = super::OutlineItem;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for OutlineItem {}
}

glib::wrapper! {
    pub struct OutlineItem(ObjectSubclass<imp::OutlineItem>);
}

impl OutlineItem {
    fn new(d: ItemData) -> Self {
        let obj: OutlineItem = glib::Object::new();
        let _ = obj.imp().d.set(d);
        obj
    }

    /// The data of the item (set when it is made)
    pub(super) fn data(&self) -> &ItemData {
        self.imp().d.get_or_init(ItemData::default)
    }
}

fn store_of(nodes: &[CodeOutlineNode], entries: &[CodeOutlineEntry], parent_key: &str) -> gio::ListStore {
    let store = gio::ListStore::new::<OutlineItem>();
    for node in nodes {
        let mut d = ItemData { entry: -1, ..Default::default() };
        if node.entry < 0 {
            d.group = true;
            d.kind = node.group;
            d.name = node.group.group_label().to_string();
        } else {
            let e = &entries[node.entry as usize];
            d.name = e.name.clone();
            d.detail = e.detail.clone();
            d.kind = e.kind;
            d.level = e.level;
            d.declaration = e.declaration;
            d.entry = node.entry;
        }
        d.key = format!("{parent_key}/{}{}", if d.group { "=" } else { "" }, d.name);
        if !node.children.is_empty() {
            d.children = Some(store_of(&node.children, entries, &d.key));
        }
        store.append(&OutlineItem::new(d));
    }
    store
}

/// The item of a row of the tree
pub(super) fn row_item(row: &gtk::TreeListRow) -> Option<OutlineItem> {
    row.item().and_downcast::<OutlineItem>()
}

// --- State -----------------------------------------------------------------

/// What the pane asks its owner (each one optional)
#[derive(Default)]
pub struct OutlinePaneCallbacks {
    /// Go to an entry (Enter or a click on its row)
    pub go_to: Option<Box<dyn Fn(&CodeOutlineEntry)>>,
    /// The line of the owner's cursor (-1: before every entry)
    pub cursor_line: Option<Box<dyn Fn() -> i32>>,
    /// Escape in the list: back to the content
    pub escape: Option<Box<dyn Fn()>>,
    /// Hide the tagbar (q, the close button)
    pub close: Option<Box<dyn Fn()>>,
    /// The NavStyle whose keys the list takes
    pub nav_style: Option<Box<dyn Fn() -> NavStyle>>,
    /// A panel key of the mode (NavAction: next / previous panel or tab...)
    pub panel_action: Option<Box<dyn Fn(NavAction)>>,
    /// The sort changed (s, the sort button)
    pub sort_changed: Option<Box<dyn Fn()>>,
}

pub(super) struct Inner {
    cb: RefCell<Option<Rc<OutlinePaneCallbacks>>>, // None once detached
    pub(super) detached: Cell<bool>,
    get_width: Box<dyn Fn() -> i32>,
    set_width: Box<dyn Fn(i32)>,
    paned: glib::WeakRef<gtk::Paned>, // it holds the state
    panel: gtk::Box,
    title: gtk::Label,
    pub(super) sort_button: gtk::Button,
    collapse_button: gtk::Button,
    collapse_shown: Cell<bool>,               // the collapse button shows "Collapse All"
    collapse_idle: RefCell<Option<SourceId>>, // pending update of the collapse button
    stack: gtk::Stack,                        // "list" or "empty"
    empty: gtk::Label,
    pub(super) list: gtk::ListView,
    pub(super) selection: gtk::SingleSelection,
    tree: RefCell<Option<gtk::TreeListModel>>,
    pub(super) entries: RefCell<Option<Rc<Vec<CodeOutlineEntry>>>>, // the entries of the rows, None before the first outline
    jumped: Cell<i32>,                                              // entry last gone to
    sort: Cell<OutlineSort>,
    collapsed: RefCell<HashSet<String>>,   // keys of the rows the user collapsed
    placing: Cell<bool>,                   // the paned position is being set by the code
    pub(super) prefix: Cell<NavPrefix>,    // Vim g / z / Ctrl+W, Emacs C-x typed in the list
    pub(super) recenter_step: Cell<usize>, // Emacs C-l: center, top, bottom in turn
    pub(super) search_bar: gtk::Box,       // at the bottom, shown while searching
    pub(super) search_prompt: gtk::Label,
    pub(super) search_entry: gtk::Entry,
    pub(super) search_echo: gtk::Label,
    pub(super) search_style: Cell<NavStyle>, // of the open search
    pub(super) search_backward: Cell<bool>,
    pub(super) search_setting: Cell<bool>, // the entry text is being set by the code
    pub(super) search_term: RefCell<Option<String>>, // last text searched
    pub(super) search_origin: RefCell<Option<OutlineItem>>, // selected when the search started
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(id) = self.collapse_idle.take() {
            id.remove();
        }
        // The search bar may be in the owner's command line
        if let Some(parent) = self.search_bar.parent().filter(|p| p != self.panel.upcast_ref::<gtk::Widget>()) {
            if let Some(b) = parent.downcast_ref::<gtk::Box>() {
                b.remove(&self.search_bar);
            }
        }
    }
}

impl Inner {
    /// The owner's callbacks, None once detached (cloned: no borrow held
    /// while they run)
    pub(super) fn callbacks(&self) -> Option<Rc<OutlinePaneCallbacks>> {
        self.cb.borrow().clone()
    }

    fn width(&self) -> i32 {
        let w = (self.get_width)();
        if w >= MIN_WIDTH {
            w
        } else {
            DEFAULT_WIDTH
        }
    }

    pub(super) fn tree(&self) -> Option<gtk::TreeListModel> {
        self.tree.borrow().clone()
    }

    fn n_rows(&self) -> u32 {
        self.tree().map_or(0, |t| t.n_items())
    }

    pub(super) fn row_at(&self, i: u32) -> Option<gtk::TreeListRow> {
        self.tree()?.item(i).and_downcast::<gtk::TreeListRow>()
    }

    /// Its buttons, the rows and the keys of its list, its search and its width
    fn connect_widgets(self: &Rc<Self>, close: &gtk::Button, factory: &gtk::SignalListItemFactory, paned: &gtk::Paned) {
        let weak = Rc::downgrade(self);
        self.update_sort_button();
        self.sort_button.connect_clicked(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(p) = weak.upgrade() {
                    p.toggle_sort();
                }
            }
        ));
        self.update_collapse_button();
        self.collapse_button.connect_clicked(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(p) = weak.upgrade() {
                    p.toggle_collapse_all();
                }
            }
        ));
        close.connect_clicked(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(p) = weak.upgrade().filter(|p| !p.detached.get()) {
                    p.call_close();
                }
            }
        ));
        factory.connect_setup(glib::clone!(
            #[strong]
            weak,
            move |_, obj| {
                if let Some(item) = obj.downcast_ref::<gtk::ListItem>() {
                    on_setup(&weak, item);
                }
            }
        ));
        factory.connect_bind(glib::clone!(
            #[strong]
            weak,
            move |_, obj| {
                if let (Some(p), Some(item)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) {
                    p.on_bind(item);
                }
            }
        ));
        factory.connect_unbind(|_, obj| {
            if let Some(item) = obj.downcast_ref::<gtk::ListItem>() {
                on_unbind(item);
            }
        });
        self.list.connect_activate(glib::clone!(
            #[strong]
            weak,
            move |_, position| {
                let Some(p) = weak.upgrade() else { return };
                if let Some(row) = p.row_at(position) {
                    p.activate_row(&row);
                }
            }
        ));
        // Before the list's own keys: the mode decides what the arrows do
        add_keys(&self.list, &weak, Inner::on_list_key);
        let focus = gtk::EventControllerFocus::new();
        focus.connect_enter(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(p) = weak.upgrade() {
                    p.on_list_focus_enter();
                }
            }
        ));
        self.list.add_controller(focus);
        self.search_entry.connect_changed(glib::clone!(
            #[strong]
            weak,
            move |entry| {
                if let Some(p) = weak.upgrade() {
                    p.on_search_changed(entry);
                }
            }
        ));
        add_keys(&self.search_entry, &weak, Inner::on_search_key);
        paned.connect_max_position_notify(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(p) = weak.upgrade() {
                    p.place_handle();
                }
            }
        ));
        paned.connect_position_notify(glib::clone!(
            #[strong]
            weak,
            move |paned| {
                if let Some(p) = weak.upgrade() {
                    p.on_position(paned);
                }
            }
        ));
    }
}

/// A tagbar: a shared handle on its state
#[derive(Clone)]
pub struct OutlinePane(Rc<Inner>);

// --- Width: kept when the window is resized --------------------------------

impl Inner {
    /// The panel cannot shrink, so GTK takes its minimum width off
    /// max-position: the far end of the paned is max-position + that minimum
    fn paned_end(&self) -> i32 {
        let Some(paned) = self.paned.upgrade() else { return 0 };
        let max: i32 = paned.property("max-position");
        // G_MAXINT until the paned is allocated
        if max <= 0 || max == i32::MAX {
            return 0;
        }
        let (min, _, _, _) = self.panel.measure(gtk::Orientation::Horizontal, -1);
        max + min
    }

    fn place_handle(&self) {
        if !self.panel.get_visible() {
            return;
        }
        let end = self.paned_end();
        if end <= 0 {
            return;
        }
        let Some(paned) = self.paned.upgrade() else { return };
        self.placing.set(true);
        paned.set_position((end - self.width()).max(0));
        self.placing.set(false);
    }

    fn on_position(&self, paned: &gtk::Paned) {
        if self.placing.get() || !self.panel.get_visible() || !paned.is_mapped() {
            return;
        }
        // Before the first Inner::place_handle(), GTK picks a position of its own
        if !paned.is_position_set() {
            return;
        }
        let end = self.paned_end();
        let width = end - paned.position();
        if end > 0 && width >= MIN_WIDTH {
            (self.set_width)(width);
        }
    }
}

// --- Outline ---------------------------------------------------------------

impl Inner {
    /// Select the row of the entry the owner's cursor is in (none when it is
    /// hidden in a collapsed row)
    fn follow_cursor(&self) {
        if self.detached.get() || self.tree.borrow().is_none() {
            return;
        }
        let Some(entries) = self.entries.borrow().clone() else { return };
        let line = self.callbacks().and_then(|cb| cb.cursor_line.as_ref().map(|f| f())).unwrap_or(-1);
        let mut entry = code_outline_entry_at_line(&entries, line);
        // Several entries on one line: the one gone to, not the last one
        let jumped = self.jumped.get();
        if entry >= 0 && jumped >= 0 && (jumped as usize) < entries.len() {
            let at = &entries[entry as usize];
            let gone = &entries[jumped as usize];
            if gone.line == at.line {
                entry = jumped;
            }
        }
        let n = self.n_rows();
        let mut found = gtk::INVALID_LIST_POSITION;
        let mut i = 0;
        while entry >= 0 && i < n && found == gtk::INVALID_LIST_POSITION {
            if self.row_at(i).and_then(|r| row_item(&r)).is_some_and(|it| it.data().entry == entry) {
                found = i;
            }
            i += 1;
        }
        if found == self.selection.selected() {
            return;
        }
        self.selection.set_selected(found);
        if found != gtk::INVALID_LIST_POSITION {
            self.list.scroll_to(found, gtk::ListScrollFlags::NONE, None);
        }
    }
}

// --- Collapse / expand all -------------------------------------------------

impl Inner {
    /// Whether a row can be expanded; whether one is expanded
    fn scan_expanders(&self) -> (bool, bool) {
        let (mut expandable, mut expanded) = (false, false);
        let n = self.n_rows();
        let mut i = 0;
        while i < n && !expanded {
            if let Some(row) = self.row_at(i) {
                if row.is_expandable() {
                    expandable = true;
                    if row.is_expanded() {
                        expanded = true;
                    }
                }
            }
            i += 1;
        }
        (expandable, expanded)
    }

    /// The button shows what a click does: pan-up "Collapse All" while a row
    /// is expanded, else pan-down "Expand All" (like the explorer toolbars)
    fn update_collapse_button(&self) {
        let (expandable, expanded) = self.scan_expanders();
        self.collapse_button.set_sensitive(expandable);
        if self.collapse_shown.get() == expanded && self.collapse_button.tooltip_text().is_some() {
            return;
        }
        self.collapse_shown.set(expanded);
        icon_button_content(&self.collapse_button, if expanded { "pan-up" } else { "pan-down" }, None);
        let tip = if expanded { tr("Collapse All (c)") } else { tr("Expand All (c)") };
        self.collapse_button.set_tooltip_text(Some(tip.as_str()));
    }

    pub(super) fn queue_collapse_button(self: &Rc<Self>) {
        if self.collapse_idle.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        let id = glib::idle_add_local(move || {
            if let Some(p) = weak.upgrade() {
                p.collapse_idle.take();
                p.update_collapse_button();
            }
            glib::ControlFlow::Break
        });
        self.collapse_idle.replace(Some(id));
    }

    fn remember(&self, it: &OutlineItem, expanded: bool) {
        let key = &it.data().key;
        if expanded {
            self.collapsed.borrow_mut().remove(key);
        } else {
            self.collapsed.borrow_mut().insert(key.clone());
        }
    }

    /// Expand or collapse a row and remember it (Inner::on_row_expanded() only
    /// watches the rows shown so far)
    pub(super) fn set_row_expanded(&self, row: &gtk::TreeListRow, expanded: bool) {
        let Some(it) = row_item(row) else { return };
        self.remember(&it, expanded);
        row.set_expanded(expanded);
    }

    /// Collapse every row if one is expanded, else expand them all. Collapsing
    /// runs from the end (a collapsed row only hides the rows after it) and
    /// expanding from the start (the new children come next), so every level
    /// is reached.
    pub(super) fn toggle_collapse_all(&self) {
        let (expandable, expanded) = self.scan_expanders();
        if !expandable {
            return;
        }
        if expanded {
            let mut i = self.n_rows();
            while i > 0 {
                if let Some(row) = self.row_at(i - 1) {
                    if row.is_expanded() {
                        self.set_row_expanded(&row, false);
                    }
                }
                i -= 1;
            }
        } else {
            let mut i = 0;
            while i < self.n_rows() {
                if let Some(row) = self.row_at(i).filter(|r| r.is_expandable()) {
                    self.set_row_expanded(&row, true);
                }
                i += 1;
            }
        }
        self.update_collapse_button();
    }

    fn collapse_remembered(&self) {
        let mut i = 0;
        while i < self.n_rows() {
            if let Some(row) = self.row_at(i) {
                let collapse = row_item(&row).is_some_and(|it| {
                    let d = it.data();
                    d.children.is_some() && self.collapsed.borrow().contains(&d.key)
                });
                if collapse {
                    row.set_expanded(false);
                }
            }
            i += 1;
        }
    }

    fn rebuild(&self) {
        let Some(entries) = self.entries.borrow().clone() else { return };
        let roots = code_outline_tree(&entries, self.sort.get());
        let store = store_of(&roots, &entries, "");
        let tree = gtk::TreeListModel::new(store, false, true, |obj| {
            obj.downcast_ref::<OutlineItem>().and_then(|it| it.data().children.clone()).map(|s| s.upcast())
        });
        self.tree.replace(Some(tree.clone()));
        self.collapse_remembered();
        self.selection.set_model(Some(&tree));
        self.selection.set_selected(gtk::INVALID_LIST_POSITION);
        self.follow_cursor();
        self.update_collapse_button();
    }
}

// --- Rows ------------------------------------------------------------------

impl ItemData {
    /// CSS class of a name (colours in theme.c, so they follow theme changes)
    fn name_class(&self) -> &'static str {
        if self.group || self.level > 0 {
            return "tagbar-strong";
        }
        match self.kind {
            SymbolKind::Function | SymbolKind::Method => "tagbar-function",
            SymbolKind::Type | SymbolKind::Class => "tagbar-type",
            SymbolKind::Macro | SymbolKind::Label | SymbolKind::Constant => "tagbar-constant",
            SymbolKind::Variable | SymbolKind::Field => "tagbar-variable",
            SymbolKind::Module | SymbolKind::Reference | SymbolKind::Target => "tagbar-keyword",
        }
    }
}

impl Inner {
    /// Enter on a row, or a click: go to the entry, open or close a group
    fn activate_row(&self, row: &gtk::TreeListRow) {
        let Some(it) = row_item(row) else { return };
        let d = it.data();
        if d.group {
            row.set_expanded(!row.is_expanded());
            return;
        }
        let entries = self.entries.borrow().clone();
        if let Some(entries) = entries.filter(|e| !self.detached.get() && d.entry >= 0 && (d.entry as usize) < e.len())
        {
            self.jumped.set(d.entry);
            if let Some(f) = self.callbacks().as_ref().and_then(|cb| cb.go_to.as_ref()) {
                // The entries kept alive while the owner goes there
                f(&entries[d.entry as usize]);
            }
        }
    }

    fn on_row_expanded(self: &Rc<Self>, row: &gtk::TreeListRow) {
        let Some(it) = row_item(row) else { return };
        // The rows of a tree replaced (rebuild()) collapse as it goes away
        if self.row_at(row.position()).as_ref() != Some(row) {
            return;
        }
        self.remember(&it, row.is_expanded());
        self.queue_collapse_button();
    }
}

fn ellipsized_label() -> gtk::Label {
    let l = gtk::Label::new(None);
    l.set_xalign(0.0);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l
}

fn on_setup(weak: &Weak<Inner>, item: &gtk::ListItem) {
    let expander = gtk::TreeExpander::new();
    expander.set_indent_for_icon(true);
    let bx = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    bx.append(&ellipsized_label());
    let detail = ellipsized_label();
    detail.set_hexpand(true);
    detail.add_css_class("tagbar-detail");
    bx.append(&detail);
    let click = gtk::GestureClick::new();
    click.set_button(gtk::gdk::BUTTON_PRIMARY);
    let weak = weak.clone();
    click.connect_released(move |gesture, _, _, _| {
        let Some(p) = weak.upgrade() else { return };
        // The row bound to the expander holding the box
        let row =
            gesture.widget().and_then(|bx| bx.parent()).and_downcast::<gtk::TreeExpander>().and_then(|e| e.list_row());
        if let Some(row) = row {
            p.activate_row(&row);
        }
    });
    bx.add_controller(click);
    expander.set_child(Some(&bx));
    item.set_child(Some(&expander));
}

impl Inner {
    /// The detail of a symbol: its kind in file order, then "declaration" or
    /// its detail
    fn symbol_detail(&self, d: &ItemData) -> Option<String> {
        let kind = (self.sort.get() == OutlineSort::Line).then(|| d.kind.name().to_string());
        let extra = if d.declaration { Some(tr("declaration")) } else { d.detail.clone() };
        match (kind, extra) {
            (Some(k), Some(e)) => Some(format!("{k} · {e}")),
            (k, e) => k.or(e),
        }
    }

    fn on_bind(self: &Rc<Self>, item: &gtk::ListItem) {
        let Some(row) = item.item().and_downcast::<gtk::TreeListRow>() else { return };
        let Some(expander) = item.child().and_downcast::<gtk::TreeExpander>() else { return };
        expander.set_list_row(Some(&row));
        let Some(bx) = expander.child() else { return };
        if rust_data::<_, ()>(&row, "outline-watched").is_none() {
            set_rust_data(&row, "outline-watched", Rc::new(()));
            let weak = Rc::downgrade(self);
            row.connect_expanded_notify(move |row| {
                if let Some(p) = weak.upgrade() {
                    p.on_row_expanded(row);
                }
            });
        }
        let Some(it) = row_item(&row) else { return };
        let d = it.data();
        let strong = d.group || (d.level > 0 && d.level <= 2);
        let Some(name) = bx.first_child().and_downcast::<gtk::Label>() else { return };
        let mut classes = vec!["tagbar-name", d.name_class()];
        if strong {
            classes.push("tagbar-bold");
        }
        name.set_css_classes(&classes);
        name.set_text(&d.name);
        let detail = if d.group {
            Some(d.children.as_ref().map_or(0, |c| c.n_items()).to_string())
        } else if d.level > 0 {
            None
        } else {
            self.symbol_detail(d)
        };
        if let Some(label) = name.next_sibling().and_downcast::<gtk::Label>() {
            label.set_text(detail.as_deref().unwrap_or(""));
        }
        let tip = if d.group { None } else { Some(d.detail.as_deref().unwrap_or(&d.name)) };
        bx.set_tooltip_text(tip);
    }
}

fn on_unbind(item: &gtk::ListItem) {
    if let Some(expander) = item.child().and_downcast::<gtk::TreeExpander>() {
        expander.set_list_row(None);
    }
}

// --- Header and keys -------------------------------------------------------

impl Inner {
    fn update_sort_button(&self) {
        let by_kind = self.sort.get() == OutlineSort::Kind;
        icon_button_content(&self.sort_button, if by_kind { "view-list-ordered" } else { "view-list-bullet" }, None);
        let tip = if by_kind { tr("Sort By Line (s)") } else { tr("Group By Kind (s)") };
        self.sort_button.set_tooltip_text(Some(tip.as_str()));
    }

    pub(super) fn toggle_sort(&self) {
        self.sort.set(if self.sort.get() == OutlineSort::Kind { OutlineSort::Line } else { OutlineSort::Kind });
        self.update_sort_button();
        let focused = self.list.focus_child().is_some() || self.list.has_focus();
        self.rebuild();
        if focused {
            // The arrows go on from the symbol selected, not from the first row
            self.select_pos(self.selection.selected(), true);
        }
        if !self.detached.get() {
            if let Some(f) = self.callbacks().as_ref().and_then(|cb| cb.sort_changed.as_ref()) {
                f();
            }
        }
    }

    pub(super) fn call_close(&self) {
        if let Some(f) = self.callbacks().as_ref().and_then(|cb| cb.close.as_ref()) {
            f();
        }
    }
}

// --- Moving: the navigation keys of the mode -------------------------------

impl Inner {
    /// Select the row at pos and scroll to it; with focus, the keyboard focus
    /// goes to it too (not while typing in the search bar)
    pub(super) fn select_pos(&self, pos: u32, focus: bool) {
        self.selection.set_selected(pos);
        if pos == gtk::INVALID_LIST_POSITION {
            return;
        }
        self.list.scroll_to(pos, if focus { gtk::ListScrollFlags::FOCUS } else { gtk::ListScrollFlags::NONE }, None);
    }

    /// The item of the selected row
    pub(super) fn selected_item(&self) -> Option<OutlineItem> {
        self.selection.selected_item().and_downcast::<gtk::TreeListRow>().and_then(|r| row_item(&r))
    }

    /// Position of the row showing item, or GTK_INVALID_LIST_POSITION
    pub(super) fn row_of(&self, item: Option<&OutlineItem>) -> u32 {
        let Some(item) = item else { return gtk::INVALID_LIST_POSITION };
        if self.tree.borrow().is_none() {
            return gtk::INVALID_LIST_POSITION;
        }
        let n = self.n_rows();
        for i in 0..n {
            if self.row_at(i).and_then(|r| row_item(&r)).is_some_and(|it| &it == item) {
                return i;
            }
        }
        gtk::INVALID_LIST_POSITION
    }
}

// --- Public ----------------------------------------------------------------

/// A capture-phase key controller on widget calling handler(pane, keyval, state)
fn add_keys(
    widget: &impl IsA<gtk::Widget>,
    weak: &Weak<Inner>,
    handler: fn(&Rc<Inner>, gtk::gdk::Key, gtk::gdk::ModifierType) -> bool,
) {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = weak.clone();
    keys.connect_key_pressed(move |_, keyval, _, state| {
        let handled = weak.upgrade().is_some_and(|p| handler(&p, keyval, state));
        if handled {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    widget.add_controller(keys);
}

impl OutlinePane {
    /// Put content and a hidden tagbar side by side. get_width / set_width
    /// read and keep the tagbar width (shared by every pane using it; kept
    /// when the window is resized, updated when the user drags the handle);
    /// loading is the text shown before the first outline. Returns the
    /// pane and its GtkPaned, to add to the owner's container: the pane
    /// lives as long as it.
    pub fn new(
        content: &impl IsA<gtk::Widget>,
        get_width: impl Fn() -> i32 + 'static,
        set_width: impl Fn(i32) + 'static,
        loading: &str,
        callbacks: OutlinePaneCallbacks,
    ) -> (OutlinePane, gtk::Paned) {
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
        panel.add_css_class("tagbar");
        panel.set_size_request(MIN_WIDTH, -1);
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        header.add_css_class("tagbar-header");
        let title = gtk::Label::new(Some(&tr("Symbols")));
        title.add_css_class("tagbar-title");
        title.set_xalign(0.0);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_hexpand(true);
        header.append(&title);
        let sort_button = icon_button("view-list-ordered", None);
        header.append(&sort_button);
        let collapse_button = icon_button("pan-up", None);
        header.append(&collapse_button);
        let close = icon_button("window-close", Some(&tr("Hide Tagbar (q)")));
        header.append(&close);
        panel.append(&header);

        let selection = gtk::SingleSelection::new(None::<gio::ListModel>);
        selection.set_autoselect(false);
        selection.set_can_unselect(true);
        let factory = gtk::SignalListItemFactory::new();
        let list = gtk::ListView::new(Some(selection.clone()), Some(factory.clone()));
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_child(Some(&list));
        let empty = gtk::Label::new(Some(loading));
        empty.add_css_class("dim-label");
        empty.set_wrap(true);
        empty.set_valign(gtk::Align::Start);
        empty.set_margin_top(12);
        let stack = gtk::Stack::new();
        stack.set_vexpand(true);
        stack.add_named(&scroll, Some("list"));
        stack.add_named(&empty, Some("empty"));
        stack.set_visible_child_name("empty");
        panel.append(&stack);

        // Search bar: prompt and text, the message below
        let search_bar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let search_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let search_prompt = gtk::Label::new(None);
        search_row.append(&search_prompt);
        let search_entry = gtk::Entry::new();
        search_entry.set_hexpand(true);
        search_row.append(&search_entry);
        search_bar.append(&search_row);
        let search_echo = ellipsized_label();
        search_echo.set_visible(false);
        search_bar.append(&search_echo);
        search_bar.set_visible(false);
        panel.append(&search_bar);
        panel.set_visible(false);

        let paned = gtk::Paned::new(gtk::Orientation::Horizontal);
        paned.set_hexpand(true);
        paned.set_vexpand(true);
        use_thin_handle(&paned);
        paned.set_start_child(Some(content));
        paned.set_resize_start_child(true);
        paned.set_shrink_start_child(false);
        paned.set_end_child(Some(&panel));
        paned.set_resize_end_child(false);
        paned.set_shrink_end_child(false);

        let p = Rc::new(Inner {
            cb: RefCell::new(Some(Rc::new(callbacks))),
            detached: Cell::new(false),
            get_width: Box::new(get_width),
            set_width: Box::new(set_width),
            paned: paned.downgrade(),
            panel,
            title,
            sort_button,
            collapse_button,
            collapse_shown: Cell::new(false),
            collapse_idle: RefCell::new(None),
            stack,
            empty,
            list,
            selection,
            tree: RefCell::new(None),
            entries: RefCell::new(None),
            jumped: Cell::new(-1),
            sort: Cell::new(OutlineSort::Kind),
            collapsed: RefCell::new(HashSet::new()),
            placing: Cell::new(false),
            prefix: Cell::new(NavPrefix::None),
            recenter_step: Cell::new(0),
            search_bar,
            search_prompt,
            search_entry,
            search_echo,
            search_style: Cell::new(NavStyle::Notepad),
            search_backward: Cell::new(false),
            search_setting: Cell::new(false),
            search_term: RefCell::new(None),
            search_origin: RefCell::new(None),
        });
        p.connect_widgets(&close, &factory, &paned);
        set_rust_data(&paned, "outline-pane", p.clone());
        (OutlinePane(p), paned)
    }

    /// The GtkPaned to add to the owner's container, while it lives
    pub fn widget(&self) -> Option<gtk::Paned> {
        self.0.paned.upgrade()
    }

    /// Select the row of the entry the owner's cursor is in (none when it
    /// is hidden in a collapsed row)
    pub fn follow_cursor(&self) {
        self.0.follow_cursor();
    }

    /// Show the outline: entries (sorted by line, shared) are headings
    /// (title "Headings", no sort button) or symbols read by source (the
    /// tooltip of the title)
    pub fn set_entries(&self, entries: Rc<Vec<CodeOutlineEntry>>, headings: bool, source: Option<&str>) {
        let p = &self.0;
        let any = !entries.is_empty();
        p.entries.replace(Some(entries));
        p.jumped.set(-1);
        let title = if headings { tr("Headings") } else { tr("Symbols") };
        p.title.set_text(title.as_str());
        // The scanner name is a tooltip so the header stays narrow
        p.title.set_tooltip_text(if headings { None } else { source });
        p.sort_button.set_visible(!headings);
        let empty = if headings { tr("No headings in this file") } else { tr("No symbols in this file") };
        p.empty.set_text(empty.as_str());
        p.stack.set_visible_child_name(if any { "list" } else { "empty" });
        p.rebuild();
    }

    /// True once entries were given
    pub fn has_entries(&self) -> bool {
        self.0.entries.borrow().is_some()
    }

    /// Stop calling back (the owner is gone; the widget may live a little
    /// longer)
    pub fn detach(&self) {
        self.0.detached.set(true);
        self.0.cb.replace(None);
    }

    pub fn set_shown(&self, shown: bool) {
        let p = &self.0;
        if shown == p.panel.get_visible() {
            return;
        }
        p.panel.set_visible(shown);
        if shown {
            p.place_handle();
        }
    }

    /// Move the handle to the shared width (after it changed elsewhere)
    pub fn place(&self) {
        if !self.0.detached.get() {
            self.0.place_handle();
        }
    }

    pub fn shown(&self) -> bool {
        self.0.panel.get_visible()
    }

    /// Focus the list
    pub fn focus(&self) {
        self.0.list.grab_focus();
    }

    /// The list (the widget focused by focus())
    pub fn list(&self) -> gtk::ListView {
        self.0.list.clone()
    }

    /// Whether the list has the focus
    pub fn has_focus(&self) -> bool {
        let list = &self.0.list;
        let focus = list.root().and_then(|root| root.focus());
        focus.is_some_and(|f| &f == list.upcast_ref::<gtk::Widget>() || f.is_ancestor(list))
    }

    /// True when the symbols are grouped by kind, false in file order (and
    /// for headings)
    pub fn grouped(&self) -> bool {
        self.0.sort.get() == OutlineSort::Kind && self.0.sort_button.get_visible()
    }

    /// Put footer at the bottom of the tagbar, under the list (a status line)
    pub fn set_footer(&self, footer: &impl IsA<gtk::Widget>) {
        self.0.panel.append(footer);
    }

    /// The search bar (shown while searching)
    pub fn search_bar(&self) -> gtk::Box {
        self.0.search_bar.clone()
    }

    /// The box the search bar is in: host (a box of the owner, its command
    /// line area) or, for None, the bottom of the tagbar. A search being
    /// typed is closed.
    pub fn set_search_host(&self, host: Option<&gtk::Box>) {
        let p = &self.0;
        let target: &gtk::Box = host.unwrap_or(&p.panel);
        let parent = p.search_bar.parent();
        if parent.as_ref() == Some(target.upcast_ref::<gtk::Widget>()) {
            return;
        }
        p.search_close(true);
        if let Some(parent) = parent.and_downcast::<gtk::Box>() {
            parent.remove(&p.search_bar);
        }
        match host {
            Some(h) => h.append(&p.search_bar),
            None => p.panel.insert_child_after(&p.search_bar, Some(&p.stack)),
        }
    }
}
