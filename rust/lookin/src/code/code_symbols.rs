//! Symbols of the current file (code/code_symbols.rs, docs/code-nav.md):
//! an AppDialog listing the functions, types, fields... of the editor tab,
//! or the headings of a Markdown file (code_outline.rs), with a filter
//! entry. Enter, a double click or "Go To" jumps there (remembered in the
//! code navigation history).

#![forbid(unsafe_code)]

use crate::code::code_kind_drop::{code_kind_drop_hint_new, code_kind_drop_new, CodeKindDrop};
use crate::code::code_nav::{code_nav_jump, CodeNavMessageFunc};
use crate::code::code_outline::code_outline_collect;
use crate::code::code_outline_tree::CodeOutlineEntry;
use crate::code::code_symbol::code_lang_from_name;
use crate::code::code_symbol::SymbolKind;
use crate::core::app_types::Tab;
use crate::core::app_types::{App, EditorTab};
use crate::editor::editor_defs::app_window;
use crate::gettext::{ctr, ntr, tr};
use crate::glib::{printf, utf8_strdown, Arg};
use crate::theme::palette::{palette_color, PAL_FG_SUBTLE};
use crate::widgets::dialog::{is_open, AppDialog};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::ResponseType;
use std::cell::{Cell, Ref, RefCell};
use std::rc::{Rc, Weak};

const RESPONSE_GO: ResponseType = ResponseType::Other(1);

thread_local! {
    /// Kind chosen last, kept for the next picker
    static LAST_KIND_ROW: Rc<Cell<u32>> = Rc::new(Cell::new(0));
}

fn last_kind_row() -> Rc<Cell<u32>> {
    LAST_KIND_ROW.with(Rc::clone)
}

// --- One symbol ---

struct Item {
    name: String,
    detail: Option<String>, // signature / type / container
    kind: String,           // "function", "heading"...
    kind_id: SymbolKind,
    heading: bool, // Markdown heading: not a kind of the drop-down
    line: i32,
    column: i32,
}

/// The symbol of a row of the store
fn item_of(obj: &glib::Object) -> Ref<'_, Item> {
    obj.downcast_ref::<glib::BoxedAnyObject>().expect("a symbol").borrow::<Item>()
}

/// The items of a list model
fn items(model: &impl IsA<gio::ListModel>) -> impl Iterator<Item = glib::Object> + '_ {
    (0..model.n_items()).filter_map(move |i| model.item(i))
}

// --- Dialog ---

struct Picker {
    app: App,
    tab: Weak<EditorTab>,
    dialog: glib::WeakRef<AppDialog>, // owns the picker (its response handler)
    list: gtk4::ListView,
    store: gio::ListStore,
    kinds: Option<CodeKindDrop>, // None when the file has only headings
    filter: gtk4::CustomFilter,
    filtered: gtk4::FilterListModel,
    selection: gtk4::SingleSelection,
    needle: RefCell<Vec<u8>>, // filter text, lower case
}

/// true when the name of it holds the filter text
fn name_matches(needle: &[u8], it: &Item) -> bool {
    needle.is_empty() || utf8_strdown(it.name.as_bytes()).windows(needle.len()).any(|w| w == needle)
}

impl Picker {
    fn keeps(&self, it: &Item) -> bool {
        name_matches(&self.needle.borrow(), it)
            && (it.heading || self.kinds.as_ref().is_none_or(|k| it.kind_id.is_in(k.kinds())))
    }

    /// How many symbols of each kind match the filter text, in the drop-down
    fn update_counts(&self) {
        let Some(kinds) = &self.kinds else { return };
        let mut counts = [0 as u32; SymbolKind::COUNT];
        let needle = self.needle.borrow();
        for obj in items(&self.store) {
            let it = item_of(&obj);
            if !it.heading && name_matches(&needle, &it) {
                counts[it.kind_id as usize] += 1;
            }
        }
        drop(needle);
        kinds.set_counts(&counts);
    }

    /// The filter changed: the list again, its first row selected
    fn refilter(&self) {
        self.filter.changed(gtk4::FilterChange::Different);
        if self.filtered.n_items() > 0 {
            self.selection.set_selected(0);
            self.list.scroll_to(0, gtk4::ListScrollFlags::NONE, None);
        }
    }

    fn destroy_dialog(&self) {
        if let Some(d) = self.dialog.upgrade() {
            d.destroy();
        }
    }

    fn go_to_selected(&self) {
        let Some(obj) = self.selection.selected_item() else { return };
        let (line, col) = {
            let it = item_of(&obj);
            (it.line, it.column)
        };
        let (app, tab) = (self.app, self.tab.upgrade());
        // The picker's tab is open while its dialog is; the dialog is
        // destroyed (the picker with it), then the jump made
        let path = tab.as_ref().and_then(|t| t.path()).unwrap_or_default();
        self.destroy_dialog();
        if let Some(tab) = tab {
            code_nav_jump(app, Some(&tab), &path, line, col);
        }
    }
}

/// Rows a key of the entry moves in the list: Up / Down one, Page Up /
/// Page Down ten (as in Quick Open); 0 for the entry's own keys
fn list_key_delta(keyval: gdk::Key) -> i32 {
    match keyval {
        gdk::Key::Down | gdk::Key::KP_Down => 1,
        gdk::Key::Up | gdk::Key::KP_Up => -1,
        gdk::Key::Page_Down | gdk::Key::KP_Page_Down => 10,
        gdk::Key::Page_Up | gdk::Key::KP_Page_Up => -10,
        _ => 0,
    }
}

impl Picker {
    fn on_entry_key(&self, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        // Alt+K / Alt+Shift+K: next / previous kind
        if self.kinds.as_ref().is_some_and(|k| k.key(keyval, state)) {
            return glib::Propagation::Stop;
        }
        // Escape closes the picker (the search entry would only clear its text)
        if keyval == gdk::Key::Escape {
            if let Some(d) = self.dialog.upgrade() {
                d.response(ResponseType::Cancel);
            }
            return glib::Propagation::Stop;
        }
        let delta = list_key_delta(keyval);
        if delta == 0 {
            return glib::Propagation::Proceed;
        }
        let n = self.filtered.n_items();
        if n == 0 {
            return glib::Propagation::Stop;
        }
        let cur = self.selection.selected();
        let next = if cur == gtk4::INVALID_LIST_POSITION { 0 } else { (cur as i32 + delta).clamp(0, n as i32 - 1) };
        self.selection.set_selected(next as u32);
        self.list.scroll_to(next as u32, gtk4::ListScrollFlags::NONE, None);
        glib::Propagation::Stop
    }
}

/// The rows: the name in bold, then the kind, the detail and the line
fn factory() -> gtk4::SignalListItemFactory {
    let factory = gtk4::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let label = gtk4::Label::new(None);
        label.set_xalign(0.0);
        label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        label.set_margin_start(6);
        label.set_margin_end(6);
        item.downcast_ref::<gtk4::ListItem>().expect("a list item").set_child(Some(&label));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk4::ListItem>().expect("a list item");
        let Some(obj) = item.item() else { return };
        let it = item_of(&obj);
        let esc = |s: &str| glib::markup_escape_text(s);
        let color = palette_color(PAL_FG_SUBTLE as i32);
        let markup = format!(
            "<b>{}</b>  <span foreground=\"{}\">{}{}{} · {}</span>",
            esc(&it.name),
            esc(color.as_str()),
            esc(&it.kind),
            if it.detail.is_some() { " · " } else { "" },
            esc(it.detail.as_deref().unwrap_or_default()),
            it.line + 1
        );
        if let Some(label) = item.child().and_downcast::<gtk4::Label>() {
            label.set_markup(&markup);
        }
    });
    factory
}

impl Picker {
    /// The keys and the changes of its field and its list
    fn connect_widgets(self: &Rc<Self>, entry: &gtk4::SearchEntry) {
        let weak = Rc::downgrade(self);
        entry.connect_search_changed(glib::clone!(
            #[strong]
            weak,
            move |entry| {
                let Some(p) = weak.upgrade() else { return };
                p.needle.replace(utf8_strdown(entry.text().as_bytes()));
                p.update_counts();
                p.refilter();
            }
        ));
        entry.connect_activate(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(p) = weak.upgrade() {
                    p.go_to_selected();
                }
            }
        ));
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[strong]
            weak,
            move |_, keyval, _, state| {
                weak.upgrade().map_or(glib::Propagation::Proceed, |p| p.on_entry_key(keyval, state))
            }
        ));
        entry.add_controller(keys);
        self.list.connect_activate(glib::clone!(
            #[strong]
            weak,
            move |_, position| {
                if let Some(p) = weak.upgrade() {
                    p.selection.set_selected(position);
                    p.go_to_selected();
                }
            }
        ));
    }
}

/// The dialog over the symbols of store
fn show_picker(app: App, tab: &Tab, store: gio::ListStore, source: &str) {
    let title = printf(&tr("Symbols of %s"), &[Arg::S(&tab.name().unwrap_or_else(|| b"(null)".to_vec()))]);
    let window = app_window(app);
    let dialog = AppDialog::new(Some(&String::from_utf8_lossy(crate::glib::until_nul(&title))), window.as_ref());
    dialog.add_button(&tr("_Cancel"), ResponseType::Cancel);
    dialog.add_button(&tr("_Go To"), RESPONSE_GO);
    dialog.set_width(560);
    dialog.set_default_response(RESPONSE_GO);
    // Same margins as the other dialogs
    let area = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    area.set_margin_top(14);
    area.set_margin_bottom(14);
    area.set_margin_start(16);
    area.set_margin_end(16);
    dialog.content_area().append(&area);

    let entry = gtk4::SearchEntry::new();
    entry.set_placeholder_text(Some(&tr("Filter the symbols by name")));
    entry.set_hexpand(true);

    // The kinds, unless the file has only headings (Markdown)
    let has_kinds = items(&store).any(|obj| !item_of(&obj).heading);
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    row.append(&entry);

    let p = Rc::new_cyclic(|weak: &Weak<Picker>| {
        let kinds = has_kinds.then(|| {
            let weak = weak.clone();
            code_kind_drop_new(
                Some(last_kind_row()),
                Some(Box::new(move || {
                    if let Some(p) = weak.upgrade() {
                        p.refilter();
                    }
                })),
            )
        });
        let filter = gtk4::CustomFilter::new(glib::clone!(
            #[strong]
            weak,
            move |obj| weak.upgrade().is_none_or(|p| p.keeps(&item_of(obj)))
        ));
        let filtered = gtk4::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
        let selection = gtk4::SingleSelection::new(Some(filtered.clone()));
        let list = gtk4::ListView::new(Some(selection.clone()), Some(factory()));
        Picker {
            app,
            tab: Rc::downgrade(tab),
            dialog: dialog.downgrade(),
            list,
            store: store.clone(),
            kinds,
            filter,
            filtered,
            selection,
            needle: RefCell::default(),
        }
    });
    if let Some(kinds) = &p.kinds {
        row.append(kinds.widget());
    }
    area.append(&row);

    p.connect_widgets(&entry);
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_size_request(-1, 320);
    scroll.set_child(Some(&p.list));
    scroll.add_css_class("dialog-list");
    scroll.set_margin_top(6);
    area.append(&scroll);

    let n = store.n_items();
    // TRANSLATORS: %2$s is where the symbols come from, e.g. "built-in scanner"
    let format = ntr("%1$u symbol (%2$s)", "%1$u symbols (%2$s)", n as u64);
    let hint = printf(&format, &[Arg::U(n), Arg::S(source.as_bytes())]);
    let note = gtk4::Label::new(Some(&String::from_utf8_lossy(&hint)));
    note.add_css_class("dim-label");
    note.set_xalign(0.0);
    note.set_hexpand(true);
    note.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    let foot = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    foot.set_margin_top(4);
    foot.append(&note);
    if p.kinds.is_some() {
        foot.append(&code_kind_drop_hint_new());
    }
    area.append(&foot);
    p.update_counts();

    // The symbol at or before the cursor is selected first (among the kind
    // chosen)
    let Some(buffer) = tab.buffer() else { return };
    let cursor_line = buffer.iter_at_mark(&buffer.get_insert()).line();
    let mut best: u32 = 0;
    for (i, obj) in items(&p.filtered).enumerate() {
        if item_of(&obj).line <= cursor_line {
            best = i as u32;
        }
    }
    p.selection.set_selected(best);

    // The dialog owns the picker
    dialog.connect_response(glib::clone!(
        #[strong]
        p,
        move |dialog, response| {
            if response == RESPONSE_GO {
                p.go_to_selected();
            } else {
                dialog.destroy();
            }
        }
    ));
    dialog.present();
    entry.grab_focus();
    p.list.scroll_to(best, gtk4::ListScrollFlags::NONE, None);
}

/// The outline collected: the picker, or a message when there is none
fn on_outline(app: App, tab: &Tab, entries: &[CodeOutlineEntry], source: &str, message: CodeNavMessageFunc) {
    if app_window(app).is_some_and(|w| is_open(&w)) {
        return;
    }
    if entries.is_empty() {
        if let Some(message) = message {
            let scanned = tab.code_nav_is_code() && !code_lang_from_name(&tab.path().unwrap_or_default()).has_scanner();
            let text =
                if scanned { tr("No symbol scanner for this language") } else { tr("No symbols found in this file") };
            message(tab, &text);
        }
        return;
    }
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let heading = ctr("symbol kind", "heading");
    for e in entries {
        fn s(s: &Option<String>) -> Option<&[u8]> {
            s.as_deref().map(str::as_bytes)
        }
        let detail = if e.declaration {
            Some(tr("declaration").as_bytes().to_vec())
        } else if let (Some(d), Some(k)) = (s(&e.detail), s(&e.container)) {
            Some(printf(&tr("%1$s · in %2$s"), &[Arg::S(d), Arg::S(k)]))
        } else if let Some(k) = s(&e.container) {
            Some(printf(&tr("in %s"), &[Arg::S(k)]))
        } else {
            s(&e.detail).map(<[u8]>::to_vec)
        };
        let heading_row = e.level > 0;
        store.append(&glib::BoxedAnyObject::new(Item {
            name: e.name.clone(),
            detail: detail.filter(|d| !d.is_empty()).map(|d| String::from_utf8_lossy(&d).into_owned()),
            kind: if heading_row { heading.clone() } else { e.kind.name().to_string() },
            kind_id: e.kind,
            heading: heading_row,
            line: e.line,
            column: e.column,
        }));
    }
    show_picker(app, tab, store, source);
}

pub fn code_symbols_show(app: App, tab: &Tab, message: CodeNavMessageFunc) {
    if tab.buffer().is_none() || app_window(app).is_none() {
        return;
    }
    if !tab.code_outline_supported() {
        if let Some(message) = message {
            message(tab, &tr("No code navigation for this file type"));
        }
        return;
    }
    // The outline answers while app and tab live
    let weak = Rc::downgrade(tab);
    code_outline_collect(
        app,
        tab,
        None,
        Box::new(move |entries, source| {
            if let Some(tab) = weak.upgrade() {
                on_outline(app, &tab, entries, source, message);
            }
        }),
    );
}
