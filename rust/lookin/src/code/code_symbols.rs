//! Symbols of the current file (code/code_symbols.rs, docs/code-nav.md):
//! an AppDialog listing the functions, types, fields... of the editor tab,
//! or the headings of a Markdown file (code_outline.rs), with a filter
//! entry. Enter, a double click or "Go To" jumps there (remembered in the
//! code navigation history).

use crate::code::code_kind_drop::{code_kind_drop_hint_new, code_kind_drop_new, CodeKindDrop};
use crate::code::code_nav::{code_nav_is_code, code_nav_jump, CodeNavMessageFunc};
use crate::code::code_outline::{code_outline_collect, code_outline_supported};
use crate::code::code_outline_tree::CodeOutlineEntry;
use crate::code::code_scan::code_scan_supported;
use crate::code::code_symbol::{code_lang_from_name, code_symbol_kind_in, code_symbol_kind_name};
use crate::core::app_types::{AppData, EditorTab};
use crate::gettext::{ctr, ntr, tr};
use crate::glib::{cstr, cstring, printf, utf8_strdown, Arg};
use crate::theme::palette::{palette_color, PAL_FG_SUBTLE};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area, app_dialog_is_open,
                             app_dialog_new_empty, app_dialog_present, app_dialog_response, app_dialog_set_default_response,
                             app_dialog_set_width, APP_RESPONSE_CANCEL};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::translate::{from_glib_none, IntoGlib};
use gtk4::prelude::*;
use std::cell::{Cell, Ref, RefCell};
use std::ffi::{c_int, c_uint, CStr};
use std::rc::{Rc, Weak};

type Widget = gtk4::ffi::GtkWidget;

const RESPONSE_GO: c_int = 1;
/// CODE_SYM_N_KINDS
const N_KINDS: usize = 12;

thread_local! {
    /// Kind chosen last, kept for the next picker
    static LAST_KIND_ROW: Rc<Cell<c_uint>> = Rc::new(Cell::new(0));
}

fn last_kind_row() -> Rc<Cell<c_uint>> {
    LAST_KIND_ROW.with(Rc::clone)
}

// --- One symbol ---

struct Item {
    name: String,
    detail: Option<String>, // signature / type / container
    kind: String,           // "function", "heading"...
    kind_id: c_int,
    heading: bool,          // Markdown heading: not a kind of the drop-down
    line: c_int,
    column: c_int,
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
    app: *mut AppData,
    tab: *mut EditorTab,
    dialog: *mut Widget,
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
            && (it.heading || self.kinds.as_ref().is_none_or(|k| code_symbol_kind_in(it.kind_id, k.kinds())))
    }

    /// How many symbols of each kind match the filter text, in the drop-down
    fn update_counts(&self) {
        let Some(kinds) = &self.kinds else { return };
        let mut counts = [0 as c_uint; N_KINDS];
        let needle = self.needle.borrow();
        for obj in items(&self.store) {
            let it = item_of(&obj);
            if !it.heading && (it.kind_id as c_uint as usize) < N_KINDS && name_matches(&needle, &it) {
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

    fn go_to_selected(&self) {
        let Some(obj) = self.selection.selected_item() else { return };
        let (line, col) = {
            let it = item_of(&obj);
            (it.line, it.column)
        };
        let (app, tab) = (self.app, self.tab);
        // SAFETY: the picker's tab is open while its dialog is; the dialog
        // is destroyed (the picker with it), then the jump made
        unsafe {
            let path = cstring(cstr((*tab).path).unwrap_or_default());
            app_dialog_destroy(self.dialog.cast());
            code_nav_jump(app, tab, path.as_ptr(), line, col);
        }
    }
}

/// Rows a key of the entry moves in the list: Up / Down one, Page Up /
/// Page Down ten (as in Quick Open); 0 for the entry's own keys
fn list_key_delta(keyval: gdk::Key) -> c_int {
    match keyval {
        gdk::Key::Down | gdk::Key::KP_Down => 1,
        gdk::Key::Up | gdk::Key::KP_Up => -1,
        gdk::Key::Page_Down | gdk::Key::KP_Page_Down => 10,
        gdk::Key::Page_Up | gdk::Key::KP_Page_Up => -10,
        _ => 0,
    }
}

fn on_entry_key(p: &Picker, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    // Alt+K / Alt+Shift+K: next / previous kind
    if p.kinds.as_ref().is_some_and(|k| k.key(keyval.into_glib(), state)) {
        return glib::Propagation::Stop;
    }
    // Escape closes the picker (the search entry would only clear its text)
    if keyval == gdk::Key::Escape {
        // SAFETY: the picker's dialog, alive while its entry is
        unsafe { app_dialog_response(p.dialog.cast(), APP_RESPONSE_CANCEL) };
        return glib::Propagation::Stop;
    }
    let delta = list_key_delta(keyval);
    if delta == 0 {
        return glib::Propagation::Proceed;
    }
    let n = p.filtered.n_items();
    if n == 0 {
        return glib::Propagation::Stop;
    }
    let cur = p.selection.selected();
    let next = if cur == gtk4::INVALID_LIST_POSITION { 0 } else { (cur as c_int + delta).clamp(0, n as c_int - 1) };
    p.selection.set_selected(next as c_uint);
    p.list.scroll_to(next as c_uint, gtk4::ListScrollFlags::NONE, None);
    glib::Propagation::Stop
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
        let color = palette_color(PAL_FG_SUBTLE as c_int);
        let markup = format!("<b>{}</b>  <span foreground=\"{}\">{}{}{} · {}</span>", esc(&it.name),
                             esc(&color.to_string_lossy()), esc(&it.kind), if it.detail.is_some() { " · " } else { "" },
                             esc(it.detail.as_deref().unwrap_or_default()), it.line + 1);
        if let Some(label) = item.child().and_downcast::<gtk4::Label>() {
            label.set_markup(&markup);
        }
    });
    factory
}

/// The dialog over the symbols of store
///
/// # Safety
/// `app` is the application's data, with a window; `tab` an open tab.
unsafe fn show_picker(app: *mut AppData, tab: *mut EditorTab, store: gio::ListStore, source: &CStr) {
    let title = printf(&tr("Symbols of %s"), &[Arg::S(cstr((*tab).name).unwrap_or(b"(null)"))]);
    let dialog = app_dialog_new_empty(cstring(&title).as_ptr(), (*app).window);
    app_dialog_add_button(dialog.cast(), tr("_Cancel").as_ptr(), APP_RESPONSE_CANCEL);
    app_dialog_add_button(dialog.cast(), tr("_Go To").as_ptr(), RESPONSE_GO);
    app_dialog_set_width(dialog.cast(), 560);
    app_dialog_set_default_response(dialog.cast(), RESPONSE_GO);
    // Same margins as the other dialogs
    let area = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    area.set_margin_top(14);
    area.set_margin_bottom(14);
    area.set_margin_start(16);
    area.set_margin_end(16);
    let content: gtk4::Box = from_glib_none(app_dialog_get_content_area(dialog.cast()).cast::<gtk4::ffi::GtkBox>());
    content.append(&area);

    let entry = gtk4::SearchEntry::new();
    entry.set_placeholder_text(Some(&tr("Filter the symbols by name").to_string_lossy()));
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    entry.set_hexpand(true);

    // The kinds, unless the file has only headings (Markdown)
    let has_kinds = items(&store).any(|obj| !item_of(&obj).heading);
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    row.append(&entry);

    let p = Rc::new_cyclic(|weak: &Weak<Picker>| {
        let kinds = has_kinds.then(|| {
            let weak = weak.clone();
            code_kind_drop_new(Some(last_kind_row()), Some(Box::new(move || {
                if let Some(p) = weak.upgrade() {
                    p.refilter();
                }
            })))
        });
        let filter = gtk4::CustomFilter::new(glib::clone!(#[strong] weak, move |obj| {
            weak.upgrade().is_none_or(|p| p.keeps(&item_of(obj)))
        }));
        let filtered = gtk4::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
        let selection = gtk4::SingleSelection::new(Some(filtered.clone()));
        let list = gtk4::ListView::new(Some(selection.clone()), Some(factory()));
        Picker { app, tab, dialog, list, store: store.clone(), kinds, filter, filtered, selection, needle: RefCell::default() }
    });
    if let Some(kinds) = &p.kinds {
        row.append(kinds.widget());
    }
    area.append(&row);

    let weak = Rc::downgrade(&p);
    entry.connect_search_changed(glib::clone!(#[strong] weak, move |entry| {
        let Some(p) = weak.upgrade() else { return };
        p.needle.replace(utf8_strdown(entry.text().as_bytes()));
        p.update_counts();
        p.refilter();
    }));
    entry.connect_activate(glib::clone!(#[strong] weak, move |_| {
        if let Some(p) = weak.upgrade() {
            p.go_to_selected();
        }
    }));
    keys.connect_key_pressed(glib::clone!(#[strong] weak, move |_, keyval, _, state| {
        weak.upgrade().map_or(glib::Propagation::Proceed, |p| on_entry_key(&p, keyval, state))
    }));
    entry.add_controller(keys);
    p.list.connect_activate(glib::clone!(#[strong] weak, move |_, position| {
        if let Some(p) = weak.upgrade() {
            p.selection.set_selected(position);
            p.go_to_selected();
        }
    }));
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
    let hint = printf(&format, &[Arg::U(n), Arg::S(source.to_bytes())]);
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
    let buffer: gtk4::TextBuffer = from_glib_none((*tab).buffer);
    let cursor_line = buffer.iter_at_mark(&buffer.get_insert()).line();
    let mut best: c_uint = 0;
    for (i, obj) in items(&p.filtered).enumerate() {
        if item_of(&obj).line <= cursor_line {
            best = i as c_uint;
        }
    }
    p.selection.set_selected(best);

    // The dialog owns the picker
    let widget: gtk4::Widget = from_glib_none(dialog);
    widget.connect_local("response", false, glib::clone!(#[strong] p, move |args| {
        let response = args.get(1).and_then(|v| v.get::<c_int>().ok()).unwrap_or(0);
        if response == RESPONSE_GO {
            p.go_to_selected();
        } else {
            // SAFETY: the dialog emitting the signal
            unsafe { app_dialog_destroy(p.dialog.cast()) };
        }
        None
    }));
    app_dialog_present(dialog.cast());
    entry.grab_focus();
    p.list.scroll_to(best, gtk4::ListScrollFlags::NONE, None);
}

/// The outline collected: the picker, or a message when there is none
///
/// # Safety
/// `app` is the application's data; `tab` an open tab of it.
unsafe fn on_outline(app: *mut AppData, tab: *mut EditorTab, entries: &[CodeOutlineEntry], source: &CStr,
                     message: CodeNavMessageFunc) {
    if app_dialog_is_open((*app).window) != 0 {
        return;
    }
    if entries.is_empty() {
        if let Some(message) = message {
            let scanned = code_nav_is_code(tab) != 0 && !code_scan_supported(code_lang_from_name(cstr((*tab).path).unwrap_or_default()));
            let text = tr(if scanned { "No symbol scanner for this language" } else { "No symbols found in this file" });
            message(tab, text.as_ptr());
        }
        return;
    }
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let heading = ctr("symbol kind", "heading").to_string_lossy().into_owned();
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
            kind: if heading_row { heading.clone() } else { code_symbol_kind_name(e.kind).to_string_lossy().into_owned() },
            kind_id: e.kind,
            heading: heading_row,
            line: e.line,
            column: e.column,
        }));
    }
    show_picker(app, tab, store, source);
}

/// # Safety
/// `app` and `tab` are NULL or the application's data and one of its tabs.
pub unsafe extern "C" fn code_symbols_show(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() || (*app).window.is_null() {
        return;
    }
    if code_outline_supported(tab) == 0 {
        if let Some(message) = message {
            message(tab, tr("No code navigation for this file type").as_ptr());
        }
        return;
    }
    // SAFETY (the closure): the outline answers while app and tab live
    code_outline_collect(app, tab, std::ptr::null_mut(),
                         Box::new(move |entries, source| unsafe { on_outline(app, tab, entries, source, message) }));
}
