//! Project-wide symbol search dialog (code/code_workspace_symbols.rs,
//! docs/code-nav.md): LSP workspace/symbol when supported by a running
//! server, else ctags or the built-in scanners in a worker thread. A
//! worker's answer for a picker closed meanwhile is dropped by its
//! cancelled cancellable.

#![forbid(unsafe_code)]

use crate::code::code_index::{
    code_index_all_files, code_index_project_files, code_index_project_root, code_index_search_symbols, CodeMatch,
    CodeTexts,
};
use crate::code::code_intel::{code_intel_cancel, code_intel_server_label, code_intel_workspace_symbols};
use crate::code::code_kind_drop::{code_kind_drop_hint_new, code_kind_drop_new, CodeKindDrop};
use crate::code::code_nav::{code_nav_jump, CodeNavMessageFunc};
use crate::code::code_symbol::code_lang_from_name;
use crate::code::code_symbol::CodeLang;
use crate::code::code_symbol::SymbolKind;
use crate::code::code_tags::{code_tags_program, CodeTagsIndex};
use crate::code::lsp_protocol::LspSymbol;
use crate::core::app_types::Tab;
use crate::core::app_types::{App, EditorTab};
use crate::editor::editor_defs::{app_base_dir, app_tabs, app_window, tab_alive};
use crate::gettext::{ntr, tr};
use crate::glib::{build_filename, canonicalize_filename, path_bytes, printf, Arg};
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
const DEBOUNCE_MS: u64 = 120;
const MAX_RESULTS: u32 = 200;

thread_local! {
    /// Kind chosen last, kept for the next picker
    static LAST_KIND_ROW: Rc<Cell<u32>> = Rc::new(Cell::new(0));
}

// --- One symbol ---

struct Sym {
    name: String,
    detail: Option<String>,
    kind: String,
    path: Vec<u8>,
    rel_path: String,
    line: i32,
    column: i32,
}

/// The symbol of a row of the store
fn sym_of(obj: &glib::Object) -> Ref<'_, Sym> {
    obj.downcast_ref::<glib::BoxedAnyObject>().expect("a symbol").borrow::<Sym>()
}

struct WsPicker {
    app: App,
    tab: Weak<EditorTab>,
    root: Vec<u8>,
    lang: CodeLang,
    dialog: glib::WeakRef<AppDialog>, // owns the picker (its response handler)
    entry: gtk4::SearchEntry,
    kinds: CodeKindDrop,
    list: gtk4::ListView,
    note: gtk4::Label,
    store: gio::ListStore,
    selection: gtk4::SingleSelection,
    debounce: RefCell<Option<glib::SourceId>>,
    serial: Cell<u32>,
    lsp_req_id: Cell<i64>,
    cancellable: RefCell<Option<gio::Cancellable>>,
}

/// path relative to root when inside it
fn rel_of<'a>(root: &[u8], path: &'a [u8]) -> &'a [u8] {
    let mut n = root.len();
    while n > 1 && root[n - 1] == b'/' {
        n -= 1;
    }
    if n > 0 && path.len() > n && path[..n] == root[..n] && path[n] == b'/' {
        return &path[n + 1..];
    }
    path
}

impl WsPicker {
    /// The picker's tab, while it is still open
    fn open_tab(&self) -> Option<Tab> {
        self.tab.upgrade().filter(|t| tab_alive(self.app, t))
    }

    /// The search waiting or running dropped
    fn cancel_pending(&self) {
        if let Some(id) = self.debounce.take() {
            id.remove();
        }
        let id = self.lsp_req_id.replace(0);
        if let Some(tab) = self.open_tab().filter(|_| id > 0) {
            code_intel_cancel(self.app, &tab, id);
        }
        if let Some(c) = self.cancellable.take() {
            c.cancel();
        }
    }

    fn add_row(&self, name: &str, detail: Option<&[u8]>, kind: &str, path: &[u8], line: i32, column: i32) {
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        self.store.append(&glib::BoxedAnyObject::new(Sym {
            name: name.to_string(),
            detail: detail.filter(|d| !d.is_empty()).map(text),
            kind: kind.to_string(),
            path: path.to_vec(),
            rel_path: text(rel_of(&self.root, path)),
            line,
            column,
        }));
    }

    fn update_note(&self, source: &[u8], truncated: bool) {
        let n = self.store.n_items();
        let format = ntr("%1$u symbol (%2$s)", "%1$u symbols (%2$s)", n as u64);
        let base = printf(&format, &[Arg::U(n), Arg::S(source)]);
        let text = if truncated { printf(&tr("%s — partial search"), &[Arg::S(&base)]) } else { base };
        self.note.set_text(&String::from_utf8_lossy(&text));
        if n > 0 {
            self.selection.set_selected(0);
        }
    }

    /// The worker's matches in the list
    fn show_matches(&self, matches: &[CodeMatch], counts: &[u32; SymbolKind::COUNT], source: &[u8], truncated: bool) {
        self.store.remove_all();
        for m in matches {
            let s = &m.symbol;
            let declaration = tr("declaration");
            let detail =
                if s.declaration { Some(declaration.as_bytes()) } else { s.signature.as_deref().map(str::as_bytes) };
            self.add_row(&s.name, detail, s.kind.name(), &m.path, s.line, s.column);
        }
        self.kinds.set_counts(counts);
        self.update_note(source, truncated);
    }

    fn go_to_selected(&self) {
        let Some(obj) = self.selection.selected_item() else { return };
        let (path, line, col) = {
            let it = sym_of(&obj);
            if it.path.is_empty() {
                return;
            }
            (it.path.clone(), it.line, it.column)
        };
        let (app, tab) = (self.app, self.tab.upgrade());
        // The picker's dialog destroyed (the picker with it), then the jump
        // made from the tab
        if let Some(d) = self.dialog.upgrade() {
            d.destroy();
        }
        code_nav_jump(app, tab.as_ref(), &path, line, col);
    }
}

impl Drop for WsPicker {
    fn drop(&mut self) {
        self.cancel_pending();
    }
}

// --- Worker fallback: ctags (when installed) or built-in scanners ---

/// What the worker finds
struct Found {
    matches: Vec<CodeMatch>,
    counts: [u32; SymbolKind::COUNT],
    tags: bool,
    truncated: bool,
}

struct SearchJob {
    root: Vec<u8>,
    query: Vec<u8>,
    kinds: u32,
    lang: CodeLang,
    texts: CodeTexts, // open buffer snapshots
    cache_path: Vec<u8>,
}

impl SearchJob {
    fn run(self, cancel: &gio::Cancellable) -> Option<Found> {
        if cancel.is_cancelled() {
            return None;
        }
        let family = self.lang.family();
        let (files, files_truncated) = if family != CodeLang::None {
            code_index_project_files(Some(&self.root), family, Some(cancel))
        } else {
            code_index_all_files(Some(&self.root), Some(cancel))
        };
        let prog = code_tags_program();
        let tags =
            (prog.is_some() && !self.lang.prefers_scan()).then(|| CodeTagsIndex::new(prog, Some(&self.cache_path)));
        let mut counts = [0; SymbolKind::COUNT];
        let (matches, scan_trunc) = code_index_search_symbols(
            &self.query,
            self.kinds,
            self.lang,
            tags.as_ref(),
            Some(&self.texts),
            Some(&files),
            MAX_RESULTS,
            Some(cancel),
            Some(&mut counts),
        );
        let found = Found { matches, counts, tags: tags.is_some(), truncated: files_truncated || scan_trunc };
        (!cancel.is_cancelled()).then_some(found)
    }
}

/// The texts of the open files
fn snapshot_open_buffers(app: App) -> CodeTexts {
    let mut texts = CodeTexts::new();
    for t in app_tabs(app) {
        if t.is_buffer.get() {
            continue;
        }
        let (Some(path), Some(buffer)) = (t.path(), t.buffer()) else { continue };
        let (s, e) = buffer.bounds();
        texts.insert(canonicalize_filename(&path, None), buffer.text(&s, &e, true).as_bytes().to_vec());
    }
    texts
}

fn start_worker_search(pp: &Rc<WsPicker>, query: &[u8]) {
    let sum = glib::Checksum::new(glib::ChecksumType::Sha256).and_then(|mut c| {
        c.update(&pp.root);
        c.string()
    });
    let cache_dir = path_bytes(&crate::core::app_paths::app_cache_path()).into_owned();
    let cache_path = build_filename(&build_filename(&cache_dir, b"tags"), sum.unwrap_or_default().as_bytes());
    let job = SearchJob {
        root: pp.root.clone(),
        query: query.to_vec(),
        kinds: pp.kinds.kinds(),
        lang: pp.lang,
        texts: snapshot_open_buffers(pp.app),
        cache_path,
    };
    let cancel = gio::Cancellable::new();
    pp.cancellable.replace(Some(cancel.clone()));
    let (weak, serial) = (Rc::downgrade(pp), pp.serial.get());
    glib::MainContext::default().spawn_local(async move {
        let worker_cancel = cancel.clone();
        let found = gio::spawn_blocking(move || job.run(&worker_cancel)).await;
        // A picker closed or searching again cancelled the job
        if cancel.is_cancelled() {
            return;
        }
        let (Some(p), Ok(Some(found))) = (weak.upgrade(), found) else { return };
        if serial != p.serial.get() {
            return;
        }
        let source = if found.tags { "ctags".to_owned() } else { tr("built-in index") };
        p.show_matches(&found.matches, &found.counts, source.as_bytes(), found.truncated);
    });
}

fn on_lsp_symbols(p: &Rc<WsPicker>, tab: &Tab, symbols: Option<&[LspSymbol]>, query: &[u8]) {
    p.lsp_req_id.set(0);
    let Some(syms) = symbols else {
        // Server failed or gave no answer: fall back to index
        start_worker_search(p, query);
        return;
    };
    p.store.remove_all();
    let mut counts = [0 as u32; SymbolKind::COUNT];
    for s in syms {
        counts[s.kind as usize] += 1;
    }
    p.kinds.set_counts(&counts);
    let kinds = p.kinds.kinds();
    let mut taken: u32 = 0;
    let mut more = false;
    for s in syms {
        if !s.kind.is_in(kinds) {
            continue;
        }
        if taken == MAX_RESULTS {
            more = true;
            break;
        }
        taken += 1;
        let tab_path = tab.path();
        let path = s.path.as_deref().or(tab_path.as_deref()).unwrap_or_default();
        let detail = match (&s.detail, &s.container) {
            (Some(d), Some(c)) => Some(printf(&tr("%1$s · in %2$s"), &[Arg::S(d.as_bytes()), Arg::S(c.as_bytes())])),
            (None, Some(c)) => Some(printf(&tr("in %s"), &[Arg::S(c.as_bytes())])),
            (d, None) => d.as_ref().map(|d| d.as_bytes().to_vec()),
        };
        p.add_row(&s.name, detail.as_deref(), s.kind.name(), path, s.line, s.column);
    }
    let srv = code_intel_server_label(p.app, tab);
    p.update_note(srv.as_deref().map_or(&b"LSP"[..], str::as_bytes), more);
}

fn run_search(pp: &Rc<WsPicker>) {
    pp.cancel_pending();
    pp.serial.set(pp.serial.get().wrapping_add(1));

    let query = pp.entry.text().as_bytes().to_vec();
    pp.note.set_text(&tr("Searching…"));

    if let Some(tab) = pp.open_tab() {
        let (weak, serial, q) = (Rc::downgrade(pp), pp.serial.get(), query.clone());
        let func = Box::new(move |_app, tab: &Tab, symbols: Option<&[LspSymbol]>| {
            if let Some(p) = weak.upgrade().filter(|p| p.serial.get() == serial) {
                on_lsp_symbols(&p, tab, symbols, &q);
            }
        });
        let id = code_intel_workspace_symbols(pp.app, &tab, &query, func);
        if id > 0 {
            pp.lsp_req_id.set(id);
            return;
        }
    }
    start_worker_search(pp, &query);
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

impl WsPicker {
    fn on_entry_key(&self, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        // Alt+K / Alt+Shift+K: next / previous kind
        if self.kinds.key(keyval, state) {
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
        let n = self.store.n_items();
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

/// The rows: the name in bold, then the kind, the detail and the place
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
        let it = sym_of(&obj);
        let esc = |s: &str| glib::markup_escape_text(s);
        let color = palette_color(PAL_FG_SUBTLE as i32);
        let markup = format!(
            "<b>{}</b>  <span foreground=\"{}\">{}{}{} · {}:{}</span>",
            esc(&it.name),
            esc(color.as_str()),
            esc(&it.kind),
            if it.detail.is_some() { " · " } else { "" },
            esc(it.detail.as_deref().unwrap_or_default()),
            esc(&it.rel_path),
            it.line + 1
        );
        if let Some(label) = item.child().and_downcast::<gtk4::Label>() {
            label.set_markup(&markup);
        }
    });
    factory
}

impl WsPicker {
    /// The keys and the changes of its field and its list
    fn connect_widgets(self: &Rc<Self>) {
        let (entry, list, weak) = (&self.entry, &self.list, Rc::downgrade(self));
        entry.connect_search_changed(glib::clone!(
            #[strong]
            weak,
            move |_| {
                let Some(p) = weak.upgrade() else { return };
                if let Some(id) = p.debounce.take() {
                    id.remove();
                }
                let id = glib::timeout_add_local_once(
                    std::time::Duration::from_millis(DEBOUNCE_MS),
                    glib::clone!(
                        #[strong]
                        weak,
                        move || {
                            if let Some(p) = weak.upgrade() {
                                p.debounce.take();
                                run_search(&p);
                            }
                        }
                    ),
                );
                p.debounce.replace(Some(id));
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

        list.connect_activate(glib::clone!(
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

/// Open the Workspace Symbols picker for the project (git root, else the
/// folder) of tab's file, or of app.explorer.base_dir when tab is NULL or has no
/// file. message may be NULL.
pub fn code_workspace_symbols_show(app: App, tab: Option<&Tab>, message: CodeNavMessageFunc) {
    let Some(window) = app_window(app) else { return };
    if is_open(&window) {
        return;
    }
    let Some(root) =
        code_index_project_root(&tab.and_then(|t| t.path()).or_else(|| app_base_dir(app)).unwrap_or_default())
    else {
        if let (Some(message), Some(tab)) = (message, tab) {
            message(tab, &tr("No project folder open"));
        }
        return;
    };

    let dialog = AppDialog::new(Some(&tr("Workspace Symbols")), Some(&window));
    dialog.add_button(&tr("_Cancel"), ResponseType::Cancel);
    dialog.add_button(&tr("_Go To"), RESPONSE_GO);
    dialog.set_width(620);
    dialog.set_default_response(RESPONSE_GO);

    let area = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    area.set_margin_top(14);
    area.set_margin_bottom(14);
    area.set_margin_start(16);
    area.set_margin_end(16);
    dialog.content_area().append(&area);

    let entry = gtk4::SearchEntry::new();
    entry.set_placeholder_text(Some(&tr("Search project symbols by name…")));
    entry.set_hexpand(true);
    let note = gtk4::Label::new(Some(&tr("Searching…")));
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let selection = gtk4::SingleSelection::new(Some(store.clone()));
    let list = gtk4::ListView::new(Some(selection.clone()), Some(factory()));

    let pp = Rc::new_cyclic(|weak: &Weak<WsPicker>| {
        let weak = weak.clone();
        let kinds = code_kind_drop_new(
            Some(LAST_KIND_ROW.with(Rc::clone)),
            Some(Box::new(move || {
                if let Some(p) = weak.upgrade() {
                    if let Some(id) = p.debounce.take() {
                        id.remove();
                    }
                    run_search(&p);
                }
            })),
        );
        WsPicker {
            app,
            tab: tab.map_or_else(Weak::new, Rc::downgrade),
            root,
            lang: tab.and_then(|t| t.path()).map_or(CodeLang::None, |p| code_lang_from_name(&p)),
            dialog: dialog.downgrade(),
            entry: entry.clone(),
            kinds,
            list: list.clone(),
            note: note.clone(),
            store,
            selection,
            debounce: RefCell::new(None),
            serial: Cell::new(0),
            lsp_req_id: Cell::new(0),
            cancellable: RefCell::new(None),
        }
    });
    pp.connect_widgets();

    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    row.append(&entry);
    row.append(pp.kinds.widget());
    area.append(&row);

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_size_request(-1, 340);
    scroll.set_child(Some(&list));
    scroll.add_css_class("dialog-list");
    scroll.set_margin_top(6);
    area.append(&scroll);

    note.add_css_class("dim-label");
    note.set_xalign(0.0);
    note.set_hexpand(true);
    note.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    let foot = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    foot.set_margin_top(4);
    foot.append(&note);
    foot.append(&code_kind_drop_hint_new());
    area.append(&foot);

    // The dialog owns the picker
    dialog.connect_response(glib::clone!(
        #[strong]
        pp,
        move |dialog, response| {
            if response == RESPONSE_GO {
                pp.go_to_selected();
            } else {
                dialog.destroy();
            }
        }
    ));
    dialog.present();
    entry.grab_focus();
    run_search(&pp);
}
