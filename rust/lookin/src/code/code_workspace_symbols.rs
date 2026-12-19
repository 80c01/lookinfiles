//! Project-wide symbol search dialog (code/code_workspace_symbols.rs,
//! docs/code-nav.md): LSP workspace/symbol when supported by a running
//! server, else ctags or the built-in scanners in a worker thread.
//!
//! Written on the C API of GTK, as the C was; a symbol is a GObject type of
//! its own (CodeWsSym), its data read through a raw pointer. A worker's
//! answer for a picker closed meanwhile is dropped by its cancelled
//! cancellable before the picker is looked at (the C read the freed
//! picker).

use crate::code::code_intel::{code_intel_cancel, code_intel_server_label, code_intel_workspace_symbols};
use crate::code::code_nav::{code_nav_jump, CodeNavMessageFunc};
use crate::code::code_index::{code_index_all_files, code_index_project_files, code_index_project_root,
                              code_index_search_symbols, CodeMatch};
use crate::code::code_kind_drop::{code_kind_drop_hint_new, code_kind_drop_new, CodeKindDrop};
use gtk4::glib::translate::ToGlibPtr;
use crate::code::code_scan::code_scan_preferred;
use crate::code::code_symbol::{code_lang_family, code_lang_from_name, code_symbol_kind_in, code_symbol_kind_name};
use crate::code::code_tags::{code_tags_program, CodeTagsIndex};
use crate::code::lsp_protocol::LspSymbol;
use crate::core::app_types::{AppData, EditorTab};
use crate::gettext::{ntr, tr_static};
use crate::theme::palette::{palette_color, PAL_FG_SUBTLE};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area, app_dialog_is_open,
                             app_dialog_new_empty, app_dialog_present, app_dialog_response, app_dialog_set_default_response,
                             app_dialog_set_width};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::prelude::*;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::{from_glib_borrow, Borrowed, IntoGlib, IntoGlibPtr};
use std::cell::{Cell, UnsafeCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const RESPONSE_GO: c_int = 1;
use crate::widgets::dialog::APP_RESPONSE_CANCEL;
const DEBOUNCE_MS: c_uint = 120;
const MAX_RESULTS: c_uint = 200;
/// CODE_SYM_N_KINDS
const N_KINDS: usize = 12;
/// CODE_LANG_NONE
const LANG_NONE: c_int = 0;

thread_local! {
    /// Kind chosen last, kept for the next picker
    static LAST_KIND_ROW: std::rc::Rc<Cell<c_uint>> = std::rc::Rc::new(Cell::new(0));
}

// --- One symbol ---

struct SymData {
    name: *mut c_char,
    detail: *mut c_char,
    kind: *const c_char,
    path: *mut c_char,
    rel_path: *mut c_char,
    line: c_int,
    column: c_int,
}

impl Default for SymData {
    fn default() -> Self {
        SymData { name: null_mut(), detail: null_mut(), kind: null(), path: null_mut(), rel_path: null_mut(), line: 0,
                  column: 0 }
    }
}

impl Drop for SymData {
    fn drop(&mut self) {
        // SAFETY: strings of g_strdup()
        unsafe {
            gffi::g_free(self.name.cast());
            gffi::g_free(self.detail.cast());
            gffi::g_free(self.path.cast());
            gffi::g_free(self.rel_path.cast());
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct CodeWsSym {
        pub(super) d: UnsafeCell<SymData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CodeWsSym {
        const NAME: &'static str = "CodeWsSym";
        type Type = super::CodeWsSym;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for CodeWsSym {}
}

glib::wrapper! {
    pub struct CodeWsSym(ObjectSubclass<imp::CodeWsSym>);
}

/// The data of an item (alive as long as it)
unsafe fn sym_of<'a>(v: *mut c_void) -> &'a mut SymData {
    let obj: Borrowed<CodeWsSym> = from_glib_borrow(v as *mut <CodeWsSym as ObjectType>::GlibType);
    &mut *obj.imp().d.get()
}

struct WsPicker {
    app: *mut AppData,
    tab: *mut EditorTab,
    root: *mut c_char,
    lang: c_int,
    dialog: *mut Widget,
    entry: *mut Widget,
    kinds: Option<CodeKindDrop>,
    list: *mut Widget,
    note: *mut Widget,
    store: *mut gio::GListStore,
    selection: *mut gtk::GtkSingleSelection,
    debounce_id: c_uint,
    serial: c_uint,
    lsp_req_id: i64,
    cancellable: *mut gio::GCancellable,
    closed: bool,
}

unsafe fn rel_of(root: *const c_char, path: *const c_char) -> *const c_char {
    if path.is_null() {
        return c"".as_ptr();
    }
    if root.is_null() {
        return path;
    }
    let r = CStr::from_ptr(root).to_bytes();
    let mut n = r.len();
    while n > 1 && r[n - 1] == b'/' {
        n -= 1;
    }
    let p = CStr::from_ptr(path).to_bytes();
    if n > 0 && p.len() > n && &p[..n] == &r[..n] && p[n] == b'/' {
        return path.add(n + 1);
    }
    path
}

unsafe fn tab_open(app: *mut AppData, tab: *mut EditorTab) -> bool {
    !gffi::g_list_find((*app).editors, tab.cast()).is_null()
}

unsafe fn cancel_pending(p: &mut WsPicker) {
    if p.debounce_id != 0 {
        gffi::g_source_remove(p.debounce_id);
        p.debounce_id = 0;
    }
    if p.lsp_req_id > 0 && !p.tab.is_null() && tab_open(p.app, p.tab) {
        code_intel_cancel(p.app, p.tab, p.lsp_req_id);
    }
    p.lsp_req_id = 0;
    if !p.cancellable.is_null() {
        gio::g_cancellable_cancel(p.cancellable);
        gobject::g_object_unref(p.cancellable.cast());
        p.cancellable = null_mut();
    }
}

unsafe extern "C" fn picker_free(data: *mut c_void) {
    let p = &mut *(data as *mut WsPicker);
    p.closed = true;
    cancel_pending(p);
    if !p.store.is_null() {
        gobject::g_object_unref(p.store.cast());
        p.store = null_mut();
    }
    gffi::g_free(p.root.cast());
    drop(Box::from_raw(data as *mut WsPicker));
}

unsafe fn add_row(p: &WsPicker, name: *const c_char, detail: *const c_char, kind: *const c_char, path: *const c_char,
                  line: c_int, col: c_int) {
    let obj: CodeWsSym = glib::Object::new();
    let v: *mut c_void = IntoGlibPtr::<*mut <CodeWsSym as ObjectType>::GlibType>::into_glib_ptr(obj).cast();
    let it = sym_of(v);
    it.name = gffi::g_strdup(if name.is_null() { c"".as_ptr() } else { name });
    it.detail = if !detail.is_null() && *detail != 0 { gffi::g_strdup(detail) } else { null_mut() };
    it.kind = if kind.is_null() { c"".as_ptr() } else { kind };
    it.path = gffi::g_strdup(if path.is_null() { c"".as_ptr() } else { path });
    it.rel_path = gffi::g_strdup(rel_of(p.root, path));
    it.line = line;
    it.column = col;
    gio::g_list_store_append(p.store, v.cast());
    gobject::g_object_unref(v.cast());
}

unsafe fn update_note(p: &WsPicker, source: *const c_char, truncated: bool) {
    let n = gio::g_list_model_get_n_items(p.store.cast());
    let format = ntr("%1$u symbol (%2$s)", "%1$u symbols (%2$s)", n as u64);
    let base = gffi::g_strdup_printf(format.as_ptr(), n, source);
    if truncated {
        let full = gffi::g_strdup_printf(tr_static("%s — partial search"), base);
        gtk::gtk_label_set_text(p.note.cast(), full);
        gffi::g_free(full.cast());
    } else {
        gtk::gtk_label_set_text(p.note.cast(), base);
    }
    gffi::g_free(base.cast());
    if n > 0 {
        gtk::gtk_single_selection_set_selected(p.selection, 0);
    }
}

// --- Worker fallback: ctags (when installed) or built-in scanners ---

struct SearchJob {
    picker: *mut WsPicker,
    serial: c_uint,
    root: *mut c_char,
    query: *mut c_char,
    kinds: c_uint,
    lang: c_int,
    texts: *mut gffi::GHashTable, // open buffer snapshots
    cache_path: *mut c_char,
    matches: *mut gffi::GPtrArray, // CodeMatch*
    counts: [c_uint; N_KINDS],
    source: *mut c_char,
    truncated: Gboolean,
}

unsafe extern "C" fn search_job_free(data: *mut c_void) {
    let j = Box::from_raw(data as *mut SearchJob);
    gffi::g_free(j.root.cast());
    gffi::g_free(j.query.cast());
    if !j.texts.is_null() {
        gffi::g_hash_table_destroy(j.texts);
    }
    gffi::g_free(j.cache_path.cast());
    if !j.matches.is_null() {
        gffi::g_ptr_array_unref(j.matches);
    }
    gffi::g_free(j.source.cast());
}

unsafe extern "C" fn search_worker(task: *mut gio::GTask, _source: *mut gobject::GObject, task_data: *mut c_void,
                                   cancellable: *mut gio::GCancellable) {
    let j = &mut *(task_data as *mut SearchJob);
    if gio::g_cancellable_is_cancelled(cancellable) != FALSE {
        gio::g_task_return_boolean(task, FALSE);
        return;
    }
    let family = code_lang_family(j.lang);
    let files = if family != LANG_NONE {
        code_index_project_files(j.root, family, cancellable.cast(), &mut j.truncated)
    } else {
        code_index_all_files(j.root, cancellable.cast(), &mut j.truncated)
    };
    let mut tags: *mut CodeTagsIndex = null_mut();
    let prog = code_tags_program();
    if prog.is_some() && !code_scan_preferred(j.lang) {
        tags = Box::into_raw(Box::new(CodeTagsIndex::new(prog, crate::glib::cstr(j.cache_path))));
    }
    let mut scan_trunc: Gboolean = FALSE;
    j.matches = code_index_search_symbols(j.query, j.kinds, j.lang, tags, j.texts.cast(), files, MAX_RESULTS,
                                          cancellable.cast(), &mut scan_trunc, j.counts.as_mut_ptr())
                    .cast();
    if scan_trunc != FALSE {
        j.truncated = TRUE;
    }
    j.source = gffi::g_strdup(if !tags.is_null() { c"ctags".as_ptr() } else { tr_static("built-in index") });
    if !tags.is_null() {
        drop(Box::from_raw(tags));
    }
    if !files.is_null() {
        gffi::g_ptr_array_unref(files.cast());
    }
    gio::g_task_return_boolean(task, (gio::g_cancellable_is_cancelled(cancellable) == FALSE) as Gboolean);
}

unsafe extern "C" fn on_worker_done(_src: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let task = res as *mut gio::GTask;
    let j = gio::g_task_get_task_data(task) as *mut SearchJob;
    // A picker closed or searching again cancelled the job: it may be gone
    let cancellable = gio::g_task_get_cancellable(task);
    if !cancellable.is_null() && gio::g_cancellable_is_cancelled(cancellable) != FALSE {
        return;
    }
    if j.is_null() || (*j).picker.is_null() || (*(*j).picker).closed {
        return;
    }
    let j = &*j;
    let p = &*j.picker;
    if j.serial != p.serial {
        return;
    }
    if gio::g_task_propagate_boolean(task, null_mut()) == FALSE {
        return;
    }
    gio::g_list_store_remove_all(p.store);
    if !j.matches.is_null() {
        for i in 0..(*j.matches).len as usize {
            let m = &*(*(*j.matches).pdata.add(i) as *const CodeMatch);
            let s = &*m.symbol;
            let detail = if s.declaration { tr_static("declaration") } else { s.signature.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()) };
            add_row(p, s.name.as_ptr(), detail, code_symbol_kind_name(s.kind).as_ptr(), m.path, s.line, s.column);
        }
    }
    if let Some(kinds) = &p.kinds {
        kinds.set_counts(&j.counts);
    }
    update_note(p, if !j.source.is_null() { j.source } else { tr_static("built-in index") }, j.truncated != FALSE);
}

unsafe fn snapshot_open_buffers(app: *mut AppData) -> *mut gffi::GHashTable {
    let texts = gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free),
                                            Some(gffi::g_free));
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        l = (*l).next;
        if t.is_null() || (*t).path.is_null() || (*t).buffer.is_null() || (*t).is_buffer != FALSE {
            continue;
        }
        let mut s: gtk::GtkTextIter = std::mem::zeroed();
        let mut e: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_bounds((*t).buffer, &mut s, &mut e);
        gffi::g_hash_table_replace(texts, gffi::g_canonicalize_filename((*t).path, null()).cast(),
                                   gtk::gtk_text_buffer_get_text((*t).buffer, &s, &e, TRUE).cast());
    }
    texts
}

unsafe fn start_worker_search(pp: *mut WsPicker, query: *const c_char) {
    let p = &mut *pp;
    let cdir = crate::glib::strdup(&crate::glib::path_bytes(&crate::core::app_paths::app_cache_path()));
    let sum = gffi::g_compute_checksum_for_string(gffi::G_CHECKSUM_SHA256, p.root, -1);
    let cache_path = gffi::g_build_filename(cdir, c"tags".as_ptr(), sum, null::<c_char>());
    gffi::g_free(sum.cast());
    gffi::g_free(cdir.cast());
    let j = Box::into_raw(Box::new(SearchJob { picker: pp,
                                               serial: p.serial,
                                               root: gffi::g_strdup(p.root),
                                               query: gffi::g_strdup(query),
                                               kinds: p.kinds.as_ref().map_or(0, CodeKindDrop::kinds),
                                               lang: p.lang,
                                               texts: snapshot_open_buffers(p.app),
                                               cache_path,
                                               matches: null_mut(),
                                               counts: [0; N_KINDS],
                                               source: null_mut(),
                                               truncated: FALSE }));
    p.cancellable = gio::g_cancellable_new();
    let task = gio::g_task_new(null_mut(), p.cancellable, Some(on_worker_done), null_mut());
    gio::g_task_set_task_data(task, j.cast(), Some(search_job_free));
    gio::g_task_run_in_thread(task, Some(search_worker));
    gobject::g_object_unref(task.cast());
}

struct LspQuery {
    picker: *mut WsPicker,
    serial: c_uint,
    query: std::ffi::CString,
}

unsafe fn on_lsp_symbols(app: *mut AppData, tab: *mut EditorTab, symbols: Option<&[LspSymbol]>, lq: LspQuery) {
    let pp = lq.picker;
    if pp.is_null() || (*pp).closed || lq.serial != (*pp).serial {
        return;
    }
    let p = &mut *pp;
    p.lsp_req_id = 0;
    let Some(syms) = symbols else {
        // Server failed or gave no answer: fall back to index
        start_worker_search(pp, lq.query.as_ptr());
        return;
    };
    drop(lq);

    gio::g_list_store_remove_all(p.store);
    let mut counts = [0 as c_uint; N_KINDS];
    for s in syms {
        if (s.kind as c_uint as usize) < N_KINDS {
            counts[s.kind as usize] += 1;
        }
    }
    if let Some(kinds) = &p.kinds {
        kinds.set_counts(&counts);
    }
    let kinds = p.kinds.as_ref().map_or(0, CodeKindDrop::kinds);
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
        let path: *const c_char = if let Some(p) = &s.path {
            p.as_ptr()
        } else if !tab.is_null() {
            (*tab).path
        } else {
            null()
        };
        let detail = match (&s.detail, &s.container) {
            (Some(d), Some(c)) => gffi::g_strdup_printf(tr_static("%1$s · in %2$s"), d.as_ptr(), c.as_ptr()),
            (None, Some(c)) => gffi::g_strdup_printf(tr_static("in %s"), c.as_ptr()),
            (d, None) => d.as_ref().map_or(null_mut(), |d| gffi::g_strdup(d.as_ptr())),
        };
        add_row(p, s.name.as_ptr(), detail, code_symbol_kind_name(s.kind).as_ptr(), path, s.line, s.column);
        gffi::g_free(detail.cast());
    }
    let srv = code_intel_server_label(app, tab);
    update_note(p, if srv.is_null() { c"LSP".as_ptr() } else { srv }, more);
    gffi::g_free(srv.cast());
}

unsafe extern "C" fn run_search(data: *mut c_void) -> Gboolean {
    let pp = data as *mut WsPicker;
    let p = &mut *pp;
    p.debounce_id = 0;
    if p.closed {
        return gffi::G_SOURCE_REMOVE;
    }
    cancel_pending(p);
    p.serial = p.serial.wrapping_add(1);

    let query = gtk::gtk_editable_get_text(p.entry.cast());
    gtk::gtk_label_set_text(p.note.cast(), tr_static("Searching…"));

    if !p.tab.is_null() && tab_open(p.app, p.tab) {
        let lq = LspQuery { picker: pp, serial: p.serial, query: CStr::from_ptr(query).to_owned() };
        // SAFETY: the picker cancels its request when it is freed
        let func = Box::new(move |app, tab, symbols: Option<&[LspSymbol]>| unsafe { on_lsp_symbols(app, tab, symbols, lq) });
        let id = code_intel_workspace_symbols(p.app, p.tab, query, func);
        if id > 0 {
            p.lsp_req_id = id;
            return gffi::G_SOURCE_REMOVE;
        }
    }

    start_worker_search(pp, query);
    gffi::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_search_changed(_entry: *mut gtk::GtkSearchEntry, data: *mut c_void) {
    let p = &mut *(data as *mut WsPicker);
    if p.debounce_id != 0 {
        gffi::g_source_remove(p.debounce_id);
    }
    p.debounce_id = gffi::g_timeout_add(DEBOUNCE_MS, Some(run_search), data);
}

unsafe fn go_to_selected(p: *mut WsPicker) {
    let obj = gtk::gtk_single_selection_get_selected_item((*p).selection);
    if obj.is_null() {
        return;
    }
    let it = sym_of(obj.cast());
    if it.path.is_null() || *it.path == 0 {
        return;
    }
    let path = gffi::g_strdup(it.path);
    let (line, col) = (it.line, it.column);
    let app = (*p).app;
    let tab = (*p).tab;
    app_dialog_destroy((*p).dialog.cast());
    code_nav_jump(app, tab, path, line, col);
    gffi::g_free(path.cast());
}

unsafe extern "C" fn on_response(dialog: *mut Widget, response: c_int, data: *mut c_void) {
    if response == RESPONSE_GO {
        go_to_selected(data as *mut WsPicker);
        return;
    }
    app_dialog_destroy(dialog.cast());
}

unsafe extern "C" fn on_activate_row(_view: *mut gtk::GtkListView, position: c_uint, data: *mut c_void) {
    let p = data as *mut WsPicker;
    gtk::gtk_single_selection_set_selected((*p).selection, position);
    go_to_selected(p);
}

unsafe extern "C" fn on_entry_activate(_entry: *mut gtk::GtkSearchEntry, data: *mut c_void) {
    go_to_selected(data as *mut WsPicker);
}

/// Rows a key of the entry moves in the list: Up / Down one, Page Up /
/// Page Down ten (as in Quick Open); 0 for the entry's own keys
fn list_key_delta(keyval: c_uint) -> c_int {
    match keyval as c_int {
        gdk::GDK_KEY_Down | gdk::GDK_KEY_KP_Down => 1,
        gdk::GDK_KEY_Up | gdk::GDK_KEY_KP_Up => -1,
        gdk::GDK_KEY_Page_Down | gdk::GDK_KEY_KP_Page_Down => 10,
        gdk::GDK_KEY_Page_Up | gdk::GDK_KEY_KP_Page_Up => -10,
        _ => 0,
    }
}

unsafe extern "C" fn on_entry_key(_ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                  state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let p = &*(data as *const WsPicker);
    // Alt+K / Alt+Shift+K: next / previous kind
    if p.kinds.as_ref().is_some_and(|k| k.key(keyval, gtk4::gdk::ModifierType::from_bits_truncate(state))) {
        return TRUE;
    }
    // Escape closes the picker (the search entry would only clear its text)
    if keyval == gdk::GDK_KEY_Escape as c_uint {
        app_dialog_response(p.dialog.cast(), APP_RESPONSE_CANCEL);
        return TRUE;
    }
    let delta = list_key_delta(keyval);
    if delta == 0 {
        return FALSE;
    }
    let n = gio::g_list_model_get_n_items(p.store.cast());
    if n == 0 {
        return TRUE;
    }
    let cur = gtk::gtk_single_selection_get_selected(p.selection);
    let next = if cur == gtk::GTK_INVALID_LIST_POSITION { 0 } else { (cur as c_int + delta).clamp(0, n as c_int - 1) };
    gtk::gtk_single_selection_set_selected(p.selection, next as c_uint);
    gtk::gtk_list_view_scroll_to(p.list.cast(), next as c_uint, gtk::GTK_LIST_SCROLL_NONE, null_mut());
    TRUE
}

unsafe extern "C" fn on_kind_changed(data: *mut c_void) {
    let p = &mut *(data as *mut WsPicker);
    if p.debounce_id != 0 {
        gffi::g_source_remove(p.debounce_id);
        p.debounce_id = 0;
    }
    run_search(data);
}

unsafe extern "C" fn on_setup(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, _data: *mut c_void) {
    let label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_margin_start(label, 6);
    gtk::gtk_widget_set_margin_end(label, 6);
    gtk::gtk_list_item_set_child(item, label);
}

unsafe extern "C" fn on_bind(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, _data: *mut c_void) {
    let it = sym_of(gtk::gtk_list_item_get_item(item).cast());
    let has_detail = !it.detail.is_null();
    let markup = gffi::g_markup_printf_escaped(c"<b>%s</b>  <span foreground=\"%s\">%s%s%s · %s:%d</span>".as_ptr(),
                                               it.name,
                                               palette_color(PAL_FG_SUBTLE as c_int).as_ptr(),
                                               it.kind,
                                               if has_detail { c" · ".as_ptr() } else { c"".as_ptr() },
                                               if has_detail { it.detail as *const c_char } else { c"".as_ptr() },
                                               it.rel_path,
                                               it.line + 1);
    gtk::gtk_label_set_markup(gtk::gtk_list_item_get_child(item).cast(), markup);
    gffi::g_free(markup.cast());
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type EntryHandler = unsafe extern "C" fn(*mut gtk::GtkSearchEntry, *mut c_void);
type KeyHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType, *mut c_void)
                                       -> Gboolean;
type FactoryHandler = unsafe extern "C" fn(*mut gtk::GtkSignalListItemFactory, *mut gtk::GtkListItem, *mut c_void);
type ActivateHandler = unsafe extern "C" fn(*mut gtk::GtkListView, c_uint, *mut c_void);
type ResponseHandler = unsafe extern "C" fn(*mut Widget, c_int, *mut c_void);

/// Open the Workspace Symbols picker for the project (git root, else the
/// folder) of tab's file, or of app->base_dir when tab is NULL or has no
/// file. message may be NULL.
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and one of its tabs.
pub unsafe extern "C" fn code_workspace_symbols_show(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) {
    if app.is_null() || (*app).window.is_null() || app_dialog_is_open((*app).window) != FALSE {
        return;
    }
    let root = code_index_project_root(if !tab.is_null() && !(*tab).path.is_null() { (*tab).path } else { (*app).base_dir });
    if root.is_null() {
        if let (Some(message), false) = (message, tab.is_null()) {
            message(tab, tr_static("No project folder open"));
        }
        return;
    }

    let pp = Box::into_raw(Box::new(WsPicker {
        app,
        tab,
        root,
        lang: if !tab.is_null() && !(*tab).path.is_null() { code_lang_from_name(crate::glib::cstr((*tab).path).unwrap_or_default()) } else { LANG_NONE },
        dialog: null_mut(),
        entry: null_mut(),
        kinds: None,
        list: null_mut(),
        note: null_mut(),
        store: gio::g_list_store_new(CodeWsSym::static_type().into_glib()),
        selection: null_mut(),
        debounce_id: 0,
        serial: 0,
        lsp_req_id: 0,
        cancellable: null_mut(),
        closed: false,
    }));
    let p = &mut *pp;

    p.dialog = app_dialog_new_empty(tr_static("Workspace Symbols"), (*app).window);
    app_dialog_add_button(p.dialog.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    app_dialog_add_button(p.dialog.cast(), tr_static("_Go To"), RESPONSE_GO);
    app_dialog_set_width(p.dialog.cast(), 620);
    app_dialog_set_default_response(p.dialog.cast(), RESPONSE_GO);

    let area = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_margin_top(area, 14);
    gtk::gtk_widget_set_margin_bottom(area, 14);
    gtk::gtk_widget_set_margin_start(area, 16);
    gtk::gtk_widget_set_margin_end(area, 16);
    gtk::gtk_box_append(app_dialog_get_content_area(p.dialog.cast()).cast(), area);

    p.entry = gtk::gtk_search_entry_new();
    gtk::gtk_search_entry_set_placeholder_text(p.entry.cast(), tr_static("Search project symbols by name…"));
    connect(p.entry.cast(), c"search-changed", on_search_changed as EntryHandler as *const (), pp.cast());
    connect(p.entry.cast(), c"activate", on_entry_activate as EntryHandler as *const (), pp.cast());
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", on_entry_key as KeyHandler as *const (), pp.cast());
    gtk::gtk_widget_add_controller(p.entry, keys);
    gtk::gtk_widget_set_hexpand(p.entry, TRUE);

    // SAFETY: the picker owns the drop-down
    let kinds = code_kind_drop_new(Some(LAST_KIND_ROW.with(std::rc::Rc::clone)),
                                   Some(Box::new(move || unsafe { on_kind_changed(pp.cast()) })));
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_box_append(row.cast(), p.entry);
    gtk::gtk_box_append(row.cast(), kinds.widget().upcast_ref::<gtk4::Widget>().to_glib_none().0);
    p.kinds = Some(kinds);
    gtk::gtk_box_append(area.cast(), row);

    gobject::g_object_ref(p.store.cast());
    p.selection = gtk::gtk_single_selection_new(p.store.cast());
    let factory = gtk::gtk_signal_list_item_factory_new();
    connect(factory.cast(), c"setup", on_setup as FactoryHandler as *const (), null_mut());
    connect(factory.cast(), c"bind", on_bind as FactoryHandler as *const (), null_mut());
    p.list = gtk::gtk_list_view_new(p.selection.cast(), factory);
    connect(p.list.cast(), c"activate", on_activate_row as ActivateHandler as *const (), pp.cast());

    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_widget_set_size_request(scroll, -1, 340);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), p.list);
    gtk::gtk_widget_add_css_class(scroll, c"dialog-list".as_ptr());
    gtk::gtk_widget_set_margin_top(scroll, 6);
    gtk::gtk_box_append(area.cast(), scroll);

    p.note = gtk::gtk_label_new(tr_static("Searching…"));
    gtk::gtk_widget_add_css_class(p.note, c"dim-label".as_ptr());
    gtk::gtk_label_set_xalign(p.note.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(p.note, TRUE);
    gtk::gtk_label_set_ellipsize(p.note.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    let hint_label = code_kind_drop_hint_new();
    let hint: *mut gtk::GtkWidget = hint_label.upcast_ref::<gtk4::Widget>().to_glib_none().0;
    let foot = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    gtk::gtk_widget_set_margin_top(foot, 4);
    gtk::gtk_box_append(foot.cast(), p.note);
    gtk::gtk_box_append(foot.cast(), hint);
    gtk::gtk_box_append(area.cast(), foot);

    connect(p.dialog.cast(), c"response", on_response as ResponseHandler as *const (), pp.cast());
    gobject::g_object_set_data_full(p.dialog.cast(), c"ws-picker".as_ptr(), pp.cast(), Some(picker_free));
    app_dialog_present(p.dialog.cast());
    gtk::gtk_widget_grab_focus(p.entry);
    run_search(pp.cast());
}
