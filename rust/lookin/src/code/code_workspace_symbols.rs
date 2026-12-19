//! Project-wide symbol search dialog (code/code_workspace_symbols.rs,
//! docs/code-nav.md): LSP workspace/symbol when supported by a running
//! server, else ctags or the built-in scanners in a worker thread. A
//! worker's answer for a picker closed meanwhile is dropped by its
//! cancelled cancellable.

use crate::code::code_index::{code_index_all_files, code_index_project_files, code_index_project_root,
                              code_index_search_symbols, CodeMatch, CodeTexts};
use crate::code::code_intel::{code_intel_cancel, code_intel_server_label, code_intel_workspace_symbols};
use crate::code::code_kind_drop::{code_kind_drop_hint_new, code_kind_drop_new, CodeKindDrop};
use crate::code::code_nav::{code_nav_jump, CodeNavMessageFunc};
use crate::code::code_scan::code_scan_preferred;
use crate::code::code_symbol::{code_lang_family, code_lang_from_name, code_symbol_kind_in, code_symbol_kind_name};
use crate::code::code_tags::{code_tags_program, CodeTagsIndex};
use crate::code::lsp_protocol::LspSymbol;
use crate::core::app_types::{AppData, EditorTab};
use crate::gettext::{ntr, tr};
use crate::glib::{build_filename, canonicalize_filename, cstr, cstring, path_bytes, printf, take, Arg};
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
const DEBOUNCE_MS: u64 = 120;
const MAX_RESULTS: c_uint = 200;
/// CODE_SYM_N_KINDS
const N_KINDS: usize = 12;
/// CODE_LANG_NONE
const LANG_NONE: c_int = 0;

thread_local! {
    /// Kind chosen last, kept for the next picker
    static LAST_KIND_ROW: Rc<Cell<c_uint>> = Rc::new(Cell::new(0));
}

// --- One symbol ---

struct Sym {
    name: String,
    detail: Option<String>,
    kind: String,
    path: Vec<u8>,
    rel_path: String,
    line: c_int,
    column: c_int,
}

/// The symbol of a row of the store
fn sym_of(obj: &glib::Object) -> Ref<'_, Sym> {
    obj.downcast_ref::<glib::BoxedAnyObject>().expect("a symbol").borrow::<Sym>()
}

struct WsPicker {
    app: *mut AppData,
    tab: *mut EditorTab,
    root: Vec<u8>,
    lang: c_int,
    dialog: *mut Widget,
    entry: gtk4::SearchEntry,
    kinds: CodeKindDrop,
    list: gtk4::ListView,
    note: gtk4::Label,
    store: gio::ListStore,
    selection: gtk4::SingleSelection,
    debounce: RefCell<Option<glib::SourceId>>,
    serial: Cell<c_uint>,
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
    /// Whether the picker's tab is still open
    fn tab_open(&self) -> bool {
        // SAFETY: the application's data outlives its dialogs
        !self.tab.is_null() && unsafe { !glib::ffi::g_list_find((*self.app).editors, self.tab.cast()).is_null() }
    }

    /// The search waiting or running dropped
    fn cancel_pending(&self) {
        if let Some(id) = self.debounce.take() {
            id.remove();
        }
        let id = self.lsp_req_id.replace(0);
        if id > 0 && self.tab_open() {
            // SAFETY: an open tab of the application
            unsafe { code_intel_cancel(self.app, self.tab, id) };
        }
        if let Some(c) = self.cancellable.take() {
            c.cancel();
        }
    }

    fn add_row(&self, name: &CStr, detail: Option<&[u8]>, kind: &CStr, path: &[u8], line: c_int, column: c_int) {
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        self.store.append(&glib::BoxedAnyObject::new(Sym {
            name: name.to_string_lossy().into_owned(),
            detail: detail.filter(|d| !d.is_empty()).map(text),
            kind: kind.to_string_lossy().into_owned(),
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
    fn show_matches(&self, matches: &[CodeMatch], counts: &[c_uint; N_KINDS], source: &[u8], truncated: bool) {
        self.store.remove_all();
        for m in matches {
            let s = &m.symbol;
            let declaration = tr("declaration");
            let detail = if s.declaration { Some(declaration.as_bytes()) } else { s.signature.as_deref().map(CStr::to_bytes) };
            self.add_row(&s.name, detail, code_symbol_kind_name(s.kind), m.path.as_bytes(), s.line, s.column);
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
            (cstring(&it.path), it.line, it.column)
        };
        let (app, tab) = (self.app, self.tab);
        // SAFETY: the picker's dialog, destroyed (the picker with it), then
        // the jump made from the tab (code_nav_jump() checks it)
        unsafe {
            app_dialog_destroy(self.dialog.cast());
            code_nav_jump(app, tab, path.as_ptr(), line, col);
        }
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
    counts: [c_uint; N_KINDS],
    tags: bool,
    truncated: bool,
}

struct SearchJob {
    root: Vec<u8>,
    query: Vec<u8>,
    kinds: c_uint,
    lang: c_int,
    texts: CodeTexts, // open buffer snapshots
    cache_path: Vec<u8>,
}

fn search_worker(j: SearchJob, cancel: &gio::Cancellable) -> Option<Found> {
    if cancel.is_cancelled() {
        return None;
    }
    let family = code_lang_family(j.lang);
    let (files, files_truncated) = if family != LANG_NONE {
        code_index_project_files(Some(&j.root), family, Some(cancel))
    } else {
        code_index_all_files(Some(&j.root), Some(cancel))
    };
    let prog = code_tags_program();
    let tags = (prog.is_some() && !code_scan_preferred(j.lang)).then(|| CodeTagsIndex::new(prog, Some(&j.cache_path)));
    let mut counts = [0; N_KINDS];
    let (matches, scan_trunc) = code_index_search_symbols(&j.query, j.kinds, j.lang, tags.as_ref(), Some(&j.texts),
                                                          Some(&files), MAX_RESULTS, Some(cancel), Some(&mut counts));
    let found = Found { matches, counts, tags: tags.is_some(), truncated: files_truncated || scan_trunc };
    (!cancel.is_cancelled()).then_some(found)
}

/// The texts of the open files
///
/// # Safety
/// `app` is the application's data.
unsafe fn snapshot_open_buffers(app: *mut AppData) -> CodeTexts {
    let mut texts = CodeTexts::new();
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        l = (*l).next;
        if t.is_null() || (*t).path.is_null() || (*t).buffer.is_null() || (*t).is_buffer != 0 {
            continue;
        }
        let buffer: gtk4::TextBuffer = from_glib_none((*t).buffer);
        let (s, e) = buffer.bounds();
        texts.insert(canonicalize_filename(cstr((*t).path).unwrap_or_default(), None),
                     buffer.text(&s, &e, true).as_bytes().to_vec());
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
    let job = SearchJob { root: pp.root.clone(),
                          query: query.to_vec(),
                          kinds: pp.kinds.kinds(),
                          lang: pp.lang,
                          // SAFETY: the picker's application
                          texts: unsafe { snapshot_open_buffers(pp.app) },
                          cache_path };
    let cancel = gio::Cancellable::new();
    pp.cancellable.replace(Some(cancel.clone()));
    let (weak, serial) = (Rc::downgrade(pp), pp.serial.get());
    glib::MainContext::default().spawn_local(async move {
        let worker_cancel = cancel.clone();
        let found = gio::spawn_blocking(move || search_worker(job, &worker_cancel)).await;
        // A picker closed or searching again cancelled the job
        if cancel.is_cancelled() {
            return;
        }
        let (Some(p), Ok(Some(found))) = (weak.upgrade(), found) else { return };
        if serial != p.serial.get() {
            return;
        }
        let source = if found.tags { c"ctags".to_owned() } else { tr("built-in index") };
        p.show_matches(&found.matches, &found.counts, source.to_bytes(), found.truncated);
    });
}

fn on_lsp_symbols(p: &Rc<WsPicker>, tab: *mut EditorTab, symbols: Option<&[LspSymbol]>, query: &[u8]) {
    p.lsp_req_id.set(0);
    let Some(syms) = symbols else {
        // Server failed or gave no answer: fall back to index
        start_worker_search(p, query);
        return;
    };
    p.store.remove_all();
    let mut counts = [0 as c_uint; N_KINDS];
    for s in syms {
        if (s.kind as c_uint as usize) < N_KINDS {
            counts[s.kind as usize] += 1;
        }
    }
    p.kinds.set_counts(&counts);
    let kinds = p.kinds.kinds();
    let mut taken: c_uint = 0;
    let mut more = false;
    for s in syms {
        if !code_symbol_kind_in(s.kind, kinds) {
            continue;
        }
        if taken == MAX_RESULTS {
            more = true;
            break;
        }
        taken += 1;
        // SAFETY: NULL or the answering tab
        let tab_path = if tab.is_null() { None } else { unsafe { cstr((*tab).path) } };
        let path = s.path.as_deref().map(CStr::to_bytes).or(tab_path).unwrap_or_default();
        let detail = match (&s.detail, &s.container) {
            (Some(d), Some(c)) => Some(printf(&tr("%1$s · in %2$s"), &[Arg::S(d.as_bytes()), Arg::S(c.as_bytes())])),
            (None, Some(c)) => Some(printf(&tr("in %s"), &[Arg::S(c.as_bytes())])),
            (d, None) => d.as_ref().map(|d| d.as_bytes().to_vec()),
        };
        p.add_row(&s.name, detail.as_deref(), code_symbol_kind_name(s.kind), path, s.line, s.column);
    }
    // SAFETY: the answering application and tab
    let srv = unsafe { take(code_intel_server_label(p.app, tab)) };
    p.update_note(srv.as_deref().unwrap_or(b"LSP"), more);
}

fn run_search(pp: &Rc<WsPicker>) {
    pp.cancel_pending();
    pp.serial.set(pp.serial.get().wrapping_add(1));

    let query = pp.entry.text().as_bytes().to_vec();
    pp.note.set_text(&tr("Searching…").to_string_lossy());

    if pp.tab_open() {
        let (weak, serial, q) = (Rc::downgrade(pp), pp.serial.get(), query.clone());
        let func = Box::new(move |_app, tab, symbols: Option<&[LspSymbol]>| {
            if let Some(p) = weak.upgrade().filter(|p| p.serial.get() == serial) {
                on_lsp_symbols(&p, tab, symbols, &q);
            }
        });
        let query_c = cstring(&query);
        // SAFETY: an open tab of the application; a C string
        let id = unsafe { code_intel_workspace_symbols(pp.app, pp.tab, query_c.as_ptr(), func) };
        if id > 0 {
            pp.lsp_req_id.set(id);
            return;
        }
    }
    start_worker_search(pp, &query);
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

fn on_entry_key(p: &WsPicker, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    // Alt+K / Alt+Shift+K: next / previous kind
    if p.kinds.key(keyval.into_glib(), state) {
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
    let n = p.store.n_items();
    if n == 0 {
        return glib::Propagation::Stop;
    }
    let cur = p.selection.selected();
    let next = if cur == gtk4::INVALID_LIST_POSITION { 0 } else { (cur as c_int + delta).clamp(0, n as c_int - 1) };
    p.selection.set_selected(next as c_uint);
    p.list.scroll_to(next as c_uint, gtk4::ListScrollFlags::NONE, None);
    glib::Propagation::Stop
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
        let color = palette_color(PAL_FG_SUBTLE as c_int);
        let markup = format!("<b>{}</b>  <span foreground=\"{}\">{}{}{} · {}:{}</span>", esc(&it.name),
                             esc(&color.to_string_lossy()), esc(&it.kind), if it.detail.is_some() { " · " } else { "" },
                             esc(it.detail.as_deref().unwrap_or_default()), esc(&it.rel_path), it.line + 1);
        if let Some(label) = item.child().and_downcast::<gtk4::Label>() {
            label.set_markup(&markup);
        }
    });
    factory
}

/// Open the Workspace Symbols picker for the project (git root, else the
/// folder) of tab's file, or of app->base_dir when tab is NULL or has no
/// file. message may be NULL.
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and one of its tabs.
pub unsafe extern "C" fn code_workspace_symbols_show(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) {
    if app.is_null() || (*app).window.is_null() || app_dialog_is_open((*app).window) != 0 {
        return;
    }
    let tab_path = if tab.is_null() { None } else { cstr((*tab).path) };
    let Some(root) = code_index_project_root(tab_path.or(cstr((*app).base_dir)).unwrap_or_default()) else {
        if let (Some(message), false) = (message, tab.is_null()) {
            message(tab, tr("No project folder open").as_ptr());
        }
        return;
    };

    let dialog = app_dialog_new_empty(tr("Workspace Symbols").as_ptr(), (*app).window);
    app_dialog_add_button(dialog.cast(), tr("_Cancel").as_ptr(), APP_RESPONSE_CANCEL);
    app_dialog_add_button(dialog.cast(), tr("_Go To").as_ptr(), RESPONSE_GO);
    app_dialog_set_width(dialog.cast(), 620);
    app_dialog_set_default_response(dialog.cast(), RESPONSE_GO);

    let area = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    area.set_margin_top(14);
    area.set_margin_bottom(14);
    area.set_margin_start(16);
    area.set_margin_end(16);
    let content: gtk4::Box = from_glib_none(app_dialog_get_content_area(dialog.cast()).cast::<gtk4::ffi::GtkBox>());
    content.append(&area);

    let entry = gtk4::SearchEntry::new();
    entry.set_placeholder_text(Some(&tr("Search project symbols by name…").to_string_lossy()));
    entry.set_hexpand(true);
    let note = gtk4::Label::new(Some(&tr("Searching…").to_string_lossy()));
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let selection = gtk4::SingleSelection::new(Some(store.clone()));
    let list = gtk4::ListView::new(Some(selection.clone()), Some(factory()));

    let pp = Rc::new_cyclic(|weak: &Weak<WsPicker>| {
        let weak = weak.clone();
        let kinds = code_kind_drop_new(Some(LAST_KIND_ROW.with(Rc::clone)), Some(Box::new(move || {
            if let Some(p) = weak.upgrade() {
                if let Some(id) = p.debounce.take() {
                    id.remove();
                }
                run_search(&p);
            }
        })));
        WsPicker { app,
                   tab,
                   root,
                   lang: tab_path.map_or(LANG_NONE, code_lang_from_name),
                   dialog,
                   entry: entry.clone(),
                   kinds,
                   list: list.clone(),
                   note: note.clone(),
                   store,
                   selection,
                   debounce: RefCell::new(None),
                   serial: Cell::new(0),
                   lsp_req_id: Cell::new(0),
                   cancellable: RefCell::new(None) }
    });
    let weak = Rc::downgrade(&pp);

    entry.connect_search_changed(glib::clone!(#[strong] weak, move |_| {
        let Some(p) = weak.upgrade() else { return };
        if let Some(id) = p.debounce.take() {
            id.remove();
        }
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(DEBOUNCE_MS), glib::clone!(#[strong] weak, move || {
            if let Some(p) = weak.upgrade() {
                p.debounce.take();
                run_search(&p);
            }
        }));
        p.debounce.replace(Some(id));
    }));
    entry.connect_activate(glib::clone!(#[strong] weak, move |_| {
        if let Some(p) = weak.upgrade() {
            p.go_to_selected();
        }
    }));
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(#[strong] weak, move |_, keyval, _, state| {
        weak.upgrade().map_or(glib::Propagation::Proceed, |p| on_entry_key(&p, keyval, state))
    }));
    entry.add_controller(keys);

    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    row.append(&entry);
    row.append(pp.kinds.widget());
    area.append(&row);

    list.connect_activate(glib::clone!(#[strong] weak, move |_, position| {
        if let Some(p) = weak.upgrade() {
            p.selection.set_selected(position);
            p.go_to_selected();
        }
    }));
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
    let widget: gtk4::Widget = from_glib_none(dialog);
    widget.connect_local("response", false, glib::clone!(#[strong] pp, move |args| {
        let response = args.get(1).and_then(|v| v.get::<c_int>().ok()).unwrap_or(0);
        if response == RESPONSE_GO {
            pp.go_to_selected();
        } else {
            // SAFETY: the dialog emitting the signal
            unsafe { app_dialog_destroy(pp.dialog.cast()) };
        }
        None
    }));
    app_dialog_present(dialog.cast());
    entry.grab_focus();
    run_search(&pp);
}

