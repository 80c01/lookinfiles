//! Symbols of the current file (code/code_symbols.rs, docs/code-nav.md):
//! an AppDialog listing the functions, types, fields... of the editor tab,
//! or the headings of a Markdown file (code_outline.rs), with a filter
//! entry. Enter, a double click or "Go To" jumps there (remembered in the
//! code navigation history).
//!
//! Written on the C API of GTK, as the C was; a symbol is a GObject type of
//! its own (CodeSymbolItem), its data read through a raw pointer.

use crate::code::code_nav::{code_nav_is_code, code_nav_jump, CodeNavMessageFunc};
use crate::code::code_outline::{code_outline_collect, code_outline_supported};
use crate::code::code_kind_drop::{code_kind_drop_hint_new, code_kind_drop_new, CodeKindDrop};
use gtk4::glib::translate::ToGlibPtr;
use crate::code::code_outline_tree::CodeOutlineEntry;
use crate::code::code_scan::code_scan_supported;
use crate::code::code_symbol::{code_lang_from_name, code_symbol_kind_in, code_symbol_kind_name};
use crate::core::app_types::{AppData, EditorTab};
use crate::gettext::{ctr_static, ntr, tr_static};
use crate::theme::palette::{palette_color, PAL_FG_SUBTLE};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area, app_dialog_is_open,
                             app_dialog_new_empty, app_dialog_present, app_dialog_response, app_dialog_set_default_response,
                             app_dialog_set_width};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio_ffi;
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
/// CODE_SYM_N_KINDS
const N_KINDS: usize = 12;

thread_local! {
    /// Kind chosen last, kept for the next picker
    static LAST_KIND_ROW: std::rc::Rc<Cell<c_uint>> = std::rc::Rc::new(Cell::new(0));
}

fn last_kind_row() -> std::rc::Rc<Cell<c_uint>> {
    LAST_KIND_ROW.with(std::rc::Rc::clone)
}

// --- One symbol ---

struct ItemData {
    name: *mut c_char,
    detail: *mut c_char,  // signature / type / container, or NULL
    kind: *const c_char,  // "function", "heading"... (static)
    kind_id: c_int,
    heading: bool,        // Markdown heading: not a kind of the drop-down
    line: c_int,
    column: c_int,
}

impl Default for ItemData {
    fn default() -> Self {
        ItemData { name: null_mut(), detail: null_mut(), kind: null(), kind_id: 0, heading: false, line: 0, column: 0 }
    }
}

impl Drop for ItemData {
    fn drop(&mut self) {
        // SAFETY: strings of g_strdup()
        unsafe {
            gffi::g_free(self.name.cast());
            gffi::g_free(self.detail.cast());
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct CodeSymbolItem {
        pub(super) d: UnsafeCell<ItemData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CodeSymbolItem {
        const NAME: &'static str = "CodeSymbolItem";
        type Type = super::CodeSymbolItem;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for CodeSymbolItem {}
}

glib::wrapper! {
    pub struct CodeSymbolItem(ObjectSubclass<imp::CodeSymbolItem>);
}

/// The data of an item (alive as long as it)
unsafe fn item_of<'a>(v: *mut c_void) -> &'a ItemData {
    let obj: Borrowed<CodeSymbolItem> = from_glib_borrow(v as *mut <CodeSymbolItem as ObjectType>::GlibType);
    &*obj.imp().d.get()
}

unsafe fn add_item(store: *mut gio_ffi::GListStore, name: *const c_char, detail: *const c_char, kind: c_int,
                   heading: bool, line: c_int, column: c_int) {
    let obj: CodeSymbolItem = glib::Object::new();
    let v: *mut c_void = IntoGlibPtr::<*mut <CodeSymbolItem as ObjectType>::GlibType>::into_glib_ptr(obj).cast();
    let d = &mut *{
        let obj: Borrowed<CodeSymbolItem> = from_glib_borrow(v as *mut <CodeSymbolItem as ObjectType>::GlibType);
        obj.imp().d.get()
    };
    d.name = gffi::g_strdup(name);
    d.detail = if !detail.is_null() && *detail != 0 { gffi::g_strdup(detail) } else { null_mut() };
    d.kind = if heading { ctr_static("symbol kind", "heading") } else { code_symbol_kind_name(kind).as_ptr() };
    d.kind_id = kind;
    d.heading = heading;
    d.line = line;
    d.column = column;
    gio_ffi::g_list_store_append(store, v.cast());
    gobject::g_object_unref(v.cast());
}

// --- Dialog ---

struct Picker {
    app: *mut AppData,
    tab: *mut EditorTab,
    dialog: *mut Widget,
    entry: *mut Widget,
    list: *mut Widget,
    store: *mut gio_ffi::GListStore,
    kinds: Option<CodeKindDrop>, // None when the file has only headings
    filter: *mut gtk::GtkCustomFilter,
    filtered: *mut gtk::GtkFilterListModel,
    selection: *mut gtk::GtkSingleSelection,
    needle: *mut c_char, // filter text, lower case
}

unsafe extern "C" fn picker_free(data: *mut c_void) {
    let p = Box::from_raw(data as *mut Picker);
    if !p.store.is_null() {
        gobject::g_object_unref(p.store.cast());
    }
    gffi::g_free(p.needle.cast());
}

/// TRUE when the name of it holds the filter text
unsafe fn name_matches(p: &Picker, it: &ItemData) -> bool {
    if p.needle.is_null() || *p.needle == 0 {
        return true;
    }
    let low = gffi::g_utf8_strdown(it.name, -1);
    let found = !libc::strstr(low, p.needle).is_null();
    gffi::g_free(low.cast());
    found
}

unsafe extern "C" fn filter_func(item: *mut gobject::GObject, data: *mut c_void) -> Gboolean {
    let p = &*(data as *const Picker);
    let it = item_of(item.cast());
    if !name_matches(p, it) {
        return FALSE;
    }
    (it.heading || p.kinds.as_ref().is_none_or(|k| code_symbol_kind_in(it.kind_id, k.kinds()))) as Gboolean
}

/// How many symbols of each kind match the filter text, in the drop-down
unsafe fn update_counts(p: &Picker) {
    let Some(kinds) = &p.kinds else { return };
    let mut counts = [0 as c_uint; N_KINDS];
    let n = gio_ffi::g_list_model_get_n_items(p.store.cast());
    for i in 0..n {
        let obj = gio_ffi::g_list_model_get_item(p.store.cast(), i);
        let it = item_of(obj.cast());
        if !it.heading && (it.kind_id as c_uint as usize) < N_KINDS && name_matches(p, it) {
            counts[it.kind_id as usize] += 1;
        }
        gobject::g_object_unref(obj.cast());
    }
    kinds.set_counts(&counts);
}

/// The filter changed: the list again, its first row selected
unsafe fn refilter(p: &Picker) {
    gtk::gtk_filter_changed(p.filter.cast(), gtk::GTK_FILTER_CHANGE_DIFFERENT);
    if gio_ffi::g_list_model_get_n_items(p.filtered.cast()) > 0 {
        gtk::gtk_single_selection_set_selected(p.selection, 0);
        gtk::gtk_list_view_scroll_to(p.list.cast(), 0, gtk::GTK_LIST_SCROLL_NONE, null_mut());
    }
}

unsafe extern "C" fn on_search_changed(entry: *mut gtk::GtkSearchEntry, data: *mut c_void) {
    let p = &mut *(data as *mut Picker);
    gffi::g_free(p.needle.cast());
    p.needle = gffi::g_utf8_strdown(gtk::gtk_editable_get_text(entry.cast()), -1);
    update_counts(p);
    refilter(p);
}

unsafe extern "C" fn on_kind_changed(data: *mut c_void) {
    refilter(&*(data as *const Picker));
}

unsafe fn go_to_selected(p: *mut Picker) {
    let obj = gtk::gtk_single_selection_get_selected_item((*p).selection);
    if obj.is_null() {
        return;
    }
    let it = item_of(obj.cast());
    let path = gffi::g_strdup((*(*p).tab).path);
    let (line, col) = (it.line, it.column);
    let app = (*p).app;
    let tab = (*p).tab;
    app_dialog_destroy((*p).dialog.cast()); // frees p
    code_nav_jump(app, tab, path, line, col);
    gffi::g_free(path.cast());
}

unsafe extern "C" fn on_response(dialog: *mut Widget, response: c_int, data: *mut c_void) {
    if response == RESPONSE_GO {
        go_to_selected(data as *mut Picker);
        return;
    }
    app_dialog_destroy(dialog.cast());
}

unsafe extern "C" fn on_activate_row(_view: *mut gtk::GtkListView, position: c_uint, data: *mut c_void) {
    let p = data as *mut Picker;
    gtk::gtk_single_selection_set_selected((*p).selection, position);
    go_to_selected(p);
}

unsafe extern "C" fn on_entry_activate(_entry: *mut gtk::GtkSearchEntry, data: *mut c_void) {
    go_to_selected(data as *mut Picker);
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
    let p = &*(data as *const Picker);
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
    let n = gio_ffi::g_list_model_get_n_items(p.filtered.cast());
    if n == 0 {
        return TRUE;
    }
    let cur = gtk::gtk_single_selection_get_selected(p.selection);
    let next = if cur == gtk::GTK_INVALID_LIST_POSITION { 0 } else { (cur as c_int + delta).clamp(0, n as c_int - 1) };
    gtk::gtk_single_selection_set_selected(p.selection, next as c_uint);
    gtk::gtk_list_view_scroll_to(p.list.cast(), next as c_uint, gtk::GTK_LIST_SCROLL_NONE, null_mut());
    TRUE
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
    let it = item_of(gtk::gtk_list_item_get_item(item).cast());
    let has_detail = !it.detail.is_null();
    let markup = gffi::g_markup_printf_escaped(c"<b>%s</b>  <span foreground=\"%s\">%s%s%s · %d</span>".as_ptr(),
                                               it.name,
                                               palette_color(PAL_FG_SUBTLE as c_int).as_ptr(),
                                               it.kind,
                                               if has_detail { c" · ".as_ptr() } else { c"".as_ptr() },
                                               if has_detail { it.detail as *const c_char } else { c"".as_ptr() },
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

/// The dialog over the symbols of store (taken)
unsafe fn show_picker(app: *mut AppData, tab: *mut EditorTab, store: *mut gio_ffi::GListStore, source: *const c_char) {
    let pp = Box::into_raw(Box::new(Picker { app,
                                             tab,
                                             dialog: null_mut(),
                                             entry: null_mut(),
                                             list: null_mut(),
                                             store: null_mut(),
                                             kinds: None,
                                             filter: null_mut(),
                                             filtered: null_mut(),
                                             selection: null_mut(),
                                             needle: null_mut() }));
    let p = &mut *pp;
    let title = gffi::g_strdup_printf(tr_static("Symbols of %s"), (*tab).name);
    p.dialog = app_dialog_new_empty(title, (*app).window);
    app_dialog_add_button(p.dialog.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    app_dialog_add_button(p.dialog.cast(), tr_static("_Go To"), RESPONSE_GO);
    gffi::g_free(title.cast());
    app_dialog_set_width(p.dialog.cast(), 560);
    app_dialog_set_default_response(p.dialog.cast(), RESPONSE_GO);
    // Same margins as the other dialogs
    let area = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_margin_top(area, 14);
    gtk::gtk_widget_set_margin_bottom(area, 14);
    gtk::gtk_widget_set_margin_start(area, 16);
    gtk::gtk_widget_set_margin_end(area, 16);
    gtk::gtk_box_append(app_dialog_get_content_area(p.dialog.cast()).cast(), area);

    p.entry = gtk::gtk_search_entry_new();
    gtk::gtk_search_entry_set_placeholder_text(p.entry.cast(), tr_static("Filter the symbols by name"));
    connect(p.entry.cast(), c"search-changed", on_search_changed as EntryHandler as *const (), pp.cast());
    connect(p.entry.cast(), c"activate", on_entry_activate as EntryHandler as *const (), pp.cast());
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", on_entry_key as KeyHandler as *const (), pp.cast());
    gtk::gtk_widget_add_controller(p.entry, keys);
    gtk::gtk_widget_set_hexpand(p.entry, TRUE);
    p.store = store; // taken

    // The kinds, unless the file has only headings (Markdown)
    let mut has_kinds = false;
    let mut i = 0;
    while i < gio_ffi::g_list_model_get_n_items(store.cast()) && !has_kinds {
        let obj = gio_ffi::g_list_model_get_item(store.cast(), i);
        has_kinds = !item_of(obj.cast()).heading;
        gobject::g_object_unref(obj.cast());
        i += 1;
    }
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_box_append(row.cast(), p.entry);
    if has_kinds {
        // SAFETY: the picker owns the drop-down
        let kinds = code_kind_drop_new(Some(last_kind_row()), Some(Box::new(move || unsafe { on_kind_changed(pp.cast()) })));
        gtk::gtk_box_append(row.cast(), kinds.widget().upcast_ref::<gtk4::Widget>().to_glib_none().0);
        p.kinds = Some(kinds);
    }
    gtk::gtk_box_append(area.cast(), row);

    let filter_fn = std::mem::transmute::<unsafe extern "C" fn(*mut gobject::GObject, *mut c_void) -> Gboolean,
                                          unsafe extern "C" fn(*mut gobject::GObject, gffi::gpointer) -> Gboolean>(filter_func);
    p.filter = gtk::gtk_custom_filter_new(Some(filter_fn), pp.cast(), None);
    // The filter model takes a reference of its own (transfer full)
    gobject::g_object_ref(store.cast());
    p.filtered = gtk::gtk_filter_list_model_new(store.cast(), p.filter.cast());
    p.selection = gtk::gtk_single_selection_new(p.filtered.cast());
    let factory = gtk::gtk_signal_list_item_factory_new();
    connect(factory.cast(), c"setup", on_setup as FactoryHandler as *const (), null_mut());
    connect(factory.cast(), c"bind", on_bind as FactoryHandler as *const (), null_mut());
    p.list = gtk::gtk_list_view_new(p.selection.cast(), factory);
    connect(p.list.cast(), c"activate", on_activate_row as ActivateHandler as *const (), pp.cast());
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_widget_set_size_request(scroll, -1, 320);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), p.list);
    gtk::gtk_widget_add_css_class(scroll, c"dialog-list".as_ptr());
    gtk::gtk_widget_set_margin_top(scroll, 6);
    gtk::gtk_box_append(area.cast(), scroll);

    let n = gio_ffi::g_list_model_get_n_items(store.cast());
    // TRANSLATORS: %2$s is where the symbols come from, e.g. "built-in scanner"
    let format = ntr("%1$u symbol (%2$s)", "%1$u symbols (%2$s)", n as u64);
    let hint = gffi::g_strdup_printf(format.as_ptr(), n, source);
    let note = gtk::gtk_label_new(hint);
    gffi::g_free(hint.cast());
    gtk::gtk_widget_add_css_class(note, c"dim-label".as_ptr());
    gtk::gtk_label_set_xalign(note.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(note, TRUE);
    gtk::gtk_label_set_ellipsize(note.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    let foot = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    gtk::gtk_widget_set_margin_top(foot, 4);
    gtk::gtk_box_append(foot.cast(), note);
    if p.kinds.is_some() {
        gtk::gtk_box_append(foot.cast(), code_kind_drop_hint_new().upcast_ref::<gtk4::Widget>().to_glib_none().0);
    }
    gtk::gtk_box_append(area.cast(), foot);
    update_counts(p);

    // The symbol at or before the cursor is selected first (among the kind
    // chosen)
    let mut cur: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut cur, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    let cursor_line = gtk::gtk_text_iter_get_line(&cur);
    let mut best: c_uint = 0;
    let mut i = 0;
    while i < gio_ffi::g_list_model_get_n_items(p.filtered.cast()) {
        let obj = gio_ffi::g_list_model_get_item(p.filtered.cast(), i);
        if item_of(obj.cast()).line <= cursor_line {
            best = i;
        }
        gobject::g_object_unref(obj.cast());
        i += 1;
    }
    gtk::gtk_single_selection_set_selected(p.selection, best);

    connect(p.dialog.cast(), c"response", on_response as ResponseHandler as *const (), pp.cast());
    gobject::g_object_set_data_full(p.dialog.cast(), c"picker".as_ptr(), pp.cast(), Some(picker_free));
    app_dialog_present(p.dialog.cast());
    gtk::gtk_widget_grab_focus(p.entry);
    gtk::gtk_list_view_scroll_to(p.list.cast(), best, gtk::GTK_LIST_SCROLL_NONE, null_mut());
}

unsafe fn on_outline(app: *mut AppData, tab: *mut EditorTab, entries: &[CodeOutlineEntry], source: *const c_char,
                     message: CodeNavMessageFunc) {
    if app_dialog_is_open((*app).window) != FALSE {
        return;
    }
    if entries.is_empty() {
        if let Some(message) = message {
            let scanned = code_nav_is_code(tab) != FALSE && !code_scan_supported(code_lang_from_name(crate::glib::cstr((*tab).path).unwrap_or_default()));
            message(tab,
                    if scanned { tr_static("No symbol scanner for this language") } else { tr_static("No symbols found in this file") });
        }
        return;
    }
    let store = gio_ffi::g_list_store_new(CodeSymbolItem::static_type().into_glib());
    for e in entries {
        let c = |s: &Option<String>| s.as_ref().map(|s| crate::glib::cstring(s.as_bytes()));
        let (detail_c, container_c) = (c(&e.detail), c(&e.container));
        let detail = if e.declaration {
            gffi::g_strdup(tr_static("declaration"))
        } else if let (Some(d), Some(k)) = (&detail_c, &container_c) {
            gffi::g_strdup_printf(tr_static("%1$s · in %2$s"), d.as_ptr(), k.as_ptr())
        } else if let Some(k) = &container_c {
            gffi::g_strdup_printf(tr_static("in %s"), k.as_ptr())
        } else {
            detail_c.as_ref().map_or(null_mut(), |d| gffi::g_strdup(d.as_ptr()))
        };
        let name = crate::glib::cstring(e.name.as_bytes());
        add_item(store, name.as_ptr(), detail, e.kind, e.level > 0, e.line, e.column);
        gffi::g_free(detail.cast());
    }
    show_picker(app, tab, store, source);
}

/// # Safety
/// `app` and `tab` are NULL or the application's data and one of its tabs.
pub unsafe extern "C" fn code_symbols_show(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() || (*app).window.is_null() {
        return;
    }
    if code_outline_supported(tab) == FALSE {
        if let Some(message) = message {
            message(tab, tr_static("No code navigation for this file type"));
        }
        return;
    }
    // SAFETY (the closure): the outline answers while app and tab live
    code_outline_collect(app, tab, null_mut(),
                         Box::new(move |entries, source| unsafe { on_outline(app, tab, entries, source.as_ptr(), message) }));
}
