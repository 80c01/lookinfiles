//! References of a symbol (src/code/code_refs.h, docs/code-nav.md): the
//! language server's references when one serves the file, else every
//! whole-word occurrence in the project (code_index_references(), in a
//! worker). They are listed in a "References" tab of the preview notebook,
//! after the Git tab: one row per file then one per occurrence (line
//! number, line, the name in bold). Enter or a double click opens the
//! location in an editor tab; the tab's close button removes it. The
//! Search page (text search results, Ctrl+Shift+F) works the same way, in
//! its own tab next to References.
//!
//! Written on the C API of GTK, as the C was; the rows are a GObject
//! subclass of the C type name (CodeRefItem). The lookups (the server's
//! references, the index in a worker, code_refs_find()) are in
//! code_refs_find.rs.

use crate::code::code_nav::{code_nav_remember, CodeNavMessageFunc};
use crate::git::git_tab::git_tab_page;
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::editor::editor::editor_open_at;
use crate::editor::editor_notebooks::{editor_page_set_layout_key, editor_page_set_movable, editor_remove_page};
use crate::core::remote_path::remote_path_display_name;
use crate::code::code_index::CodeReference;
use crate::core::app_types::{AppData, EditorTab, VirtualLayout};
use crate::gettext::{ntr, tr_static};
use crate::search::project_search::SearchArea;
use crate::theme::icons::{file_type_image_new, file_type_image_set, icon_button_new, icon_label_new};
use crate::theme::palette::{palette_color, PAL_EDITOR_MATCH, PAL_FG_SUBTLE, PAL_WARNING};
use crate::theme::theme::theme_add_css;
use crate::widgets::focus_route::{focus_route_attach_list, focus_route_return, focus_route_return_target};
use crate::widgets::panels::app_nav_style;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::{from_glib_borrow, Borrowed, IntoGlib, IntoGlibPtr};
use gtk4::pango::ffi as pango;
use std::cell::{Cell, UnsafeCell};
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

/// NavStyle (nav_keys.h)
const NAV_STYLE_VIM: c_int = 1;
const NAV_STYLE_EMACS: c_int = 2;
/// NAV_PREFIX_NONE
const NAV_PREFIX_NONE: c_int = 0;

type DescribeFunc =
    unsafe extern "C" fn(*mut AppData, *const c_char, *mut *mut c_char, *mut *mut c_char, *mut *mut c_char) -> Gboolean;
type OpenFunc = unsafe extern "C" fn(*mut AppData, *const c_char, c_int, c_int) -> Gboolean;

// ---------------------------------------------------------------------------
// One row: a file header or an occurrence
// ---------------------------------------------------------------------------

struct RefData {
    header: bool,           // file row
    path: *mut c_char,
    shown: *mut c_char,     // path shown (relative to the project; SearchArea: the detail)
    title: *mut c_char,     // header: bold name (NULL: the file name)
    icon_name: *mut c_char, // header: file name of its type icon (NULL: the file's)
    line: c_int,            // occurrence: line and byte column of the name
    column: c_int,
    length: c_int,          // bytes of the name
    text: *mut c_char,      // occurrence: the line; header: NULL
    count: c_uint,          // header: occurrences in the file
}

impl Default for RefData {
    fn default() -> Self {
        RefData { header: false, path: null_mut(), shown: null_mut(), title: null_mut(), icon_name: null_mut(), line: 0,
                  column: 0, length: 0, text: null_mut(), count: 0 }
    }
}

impl Drop for RefData {
    fn drop(&mut self) {
        // SAFETY: strings of g_strdup(), owned
        unsafe {
            gffi::g_free(self.path.cast());
            gffi::g_free(self.shown.cast());
            gffi::g_free(self.title.cast());
            gffi::g_free(self.icon_name.cast());
            gffi::g_free(self.text.cast());
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct CodeRefItem {
        pub(super) d: UnsafeCell<RefData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CodeRefItem {
        const NAME: &'static str = "CodeRefItem";
        type Type = super::CodeRefItem;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for CodeRefItem {}
}

glib::wrapper! {
    pub struct CodeRefItem(ObjectSubclass<imp::CodeRefItem>);
}

/// The data of a CodeRefItem (alive as long as it)
unsafe fn item_of<'a>(item: *mut c_void) -> &'a mut RefData {
    let obj: Borrowed<CodeRefItem> = from_glib_borrow(item as *mut <CodeRefItem as glib::object::ObjectType>::GlibType);
    &mut *obj.imp().d.get()
}

fn item_type() -> gffi::GType {
    use glib::prelude::StaticType;
    CodeRefItem::static_type().into_glib()
}

/// A new item (one reference, the caller's)
unsafe fn item_new(d: RefData) -> *mut gobject::GObject {
    let obj: CodeRefItem = glib::Object::new();
    *obj.imp().d.get() = d;
    let p: *mut <CodeRefItem as glib::object::ObjectType>::GlibType = obj.into_glib_ptr();
    p.cast()
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

struct RefsPage {
    app: *mut AppData,
    slot: *mut *mut Widget, // &app->refs_page or &app->search_page
    page: *mut Widget,
    label: *mut Widget, // tab label (owned ref: kept while the page is detached)
    header: *mut Widget,
    list: *mut Widget,
    store: *mut gio::GListStore,
    selection: *mut gtk::GtkSingleSelection,
    area: *const SearchArea, // how its files show and open (NULL: as files)
    origin: *mut c_char,     // References: where the lookup started (NULL: unknown)
    origin_line: c_int,
    origin_column: c_int,
}

const PAGE_KEY: &CStr = c"code-refs-page";

unsafe fn page_state(page: *mut Widget) -> *mut RefsPage {
    if page.is_null() {
        return null_mut();
    }
    gobject::g_object_get_data(page.cast(), PAGE_KEY.as_ptr()).cast()
}

/// The References page, or NULL when it is not open
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn code_refs_page(app: *mut AppData) -> *mut Widget {
    if app.is_null() {
        null_mut()
    } else {
        (*app).refs_page
    }
}

/// The Search page, or NULL when it is not open
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn code_refs_search_page(app: *mut AppData) -> *mut Widget {
    if app.is_null() {
        null_mut()
    } else {
        (*app).search_page
    }
}

/// A translated sentence with %s and %u arguments put in Pango markup: the
/// sentence is escaped, the arguments are markup already (bold names,
/// count_markup()) or numbers
macro_rules! markup_sentence {
    ($translated:expr, $($arg:expr),*) => {{
        let format = gffi::g_markup_escape_text($translated, -1);
        let out = gffi::g_strdup_printf(format, $($arg),*);
        gffi::g_free(format.cast());
        out
    }};
}

/// "3 files", translated and escaped for markup
unsafe fn count_markup(translated: *const c_char, n: c_uint) -> *mut c_char {
    let text = gffi::g_strdup_printf(translated, n);
    let out = gffi::g_markup_escape_text(text, -1);
    gffi::g_free(text.cast());
    out
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
    static REFS_SERIAL: Cell<c_uint> = const { Cell::new(0) };
}

pub(crate) fn refs_serial() -> c_uint {
    REFS_SERIAL.with(Cell::get)
}

pub(crate) fn next_refs_serial() -> c_uint {
    REFS_SERIAL.with(|c| {
        c.set(c.get().wrapping_add(1));
        c.get()
    })
}

unsafe fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css(c".code-refs { background-color: @bg_view; }.code-refs listview { background-color: @bg_view; }.code-refs .refs-header { padding: 6px 10px; color: @fg; }.code-refs .ref-line { font-family: @font_code; padding: 1px 10px 1px 28px; }.code-refs .ref-file { padding: 4px 10px 1px 10px; }".as_ptr());
}

unsafe extern "C" fn on_setup(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, _data: *mut c_void) {
    // File-type icon (file headers only), then the text
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_box_append(bx.cast(), file_type_image_new());
    let label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(label.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_single_line_mode(label.cast(), TRUE);
    gtk::gtk_widget_set_hexpand(label, TRUE);
    gtk::gtk_box_append(bx.cast(), label);
    gtk::gtk_list_item_set_child(item, bx);
}

/// Bytes of a result's line shown around the match
const SHOWN_BEFORE_BYTES: c_int = 120;
const SHOWN_MATCH_BYTES: c_int = 200;
const SHOWN_AFTER_BYTES: c_int = 240;

fn continuation(b: u8) -> bool {
    b & 0xC0 == 0x80
}

unsafe extern "C" fn on_bind(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, _data: *mut c_void) {
    let bx = gtk::gtk_list_item_get_child(item);
    let icon = gtk::gtk_widget_get_first_child(bx);
    let label = gtk::gtk_widget_get_last_child(bx);
    let it = item_of(gtk::gtk_list_item_get_item(item).cast());
    gtk::gtk_widget_remove_css_class(bx, if it.header { c"ref-line" } else { c"ref-file" }.as_ptr());
    gtk::gtk_widget_add_css_class(bx, if it.header { c"ref-file" } else { c"ref-line" }.as_ptr());
    gtk::gtk_widget_set_visible(icon, it.header as Gboolean);
    let markup = if it.header {
        let base = gffi::g_path_get_basename(it.path);
        file_type_image_set(icon, if it.icon_name.is_null() { base } else { it.icon_name }, FALSE);
        let m = gffi::g_markup_printf_escaped(c"<b>%s</b>  <span foreground=\"%s\">%s · %u</span>".as_ptr(),
                                              if it.title.is_null() { base } else { it.title },
                                              palette_color(PAL_FG_SUBTLE as c_int), it.shown, it.count);
        gffi::g_free(base.cast());
        m
    } else {
        // Leading spaces dropped, the name in bold on a highlight; a long
        // line (minified code) cut around it: a label lays out all it holds
        let t = CStr::from_ptr(it.text).to_bytes();
        let mut skip = 0usize;
        while skip < t.len() && t[skip] == b' ' && (skip as c_int) < it.column {
            skip += 1;
        }
        let line = &t[skip..];
        let line_len = line.len() as c_int;
        let col = (it.column - skip as c_int).clamp(0, line_len);
        let len = it.length.clamp(0, line_len - col).min(SHOWN_MATCH_BYTES);
        let mut from = (col - SHOWN_BEFORE_BYTES).max(0) as usize;
        while from > 0 && from < line.len() && continuation(line[from]) {
            from -= 1; // a character's start
        }
        let hit = col as usize;
        let mut hit_end = hit + len as usize;
        while hit_end < line.len() && continuation(line[hit_end]) {
            hit_end += 1; // whole characters
        }
        let mut to = hit_end + (line_len - hit_end as c_int).min(SHOWN_AFTER_BYTES) as usize;
        while to < line.len() && continuation(line[to]) {
            to += 1;
        }
        let before = gffi::g_strndup(line[from..].as_ptr().cast(), hit.saturating_sub(from));
        let name = gffi::g_strndup(line[hit..].as_ptr().cast(), hit_end - hit);
        let after = gffi::g_strndup(line[hit_end..].as_ptr().cast(), to - hit_end);
        let m = gffi::g_markup_printf_escaped(
            c"<span foreground=\"%s\">%5d</span>  %s%s<span background=\"%s\"><b>%s</b></span>%s%s".as_ptr(),
            palette_color(PAL_FG_SUBTLE as c_int), it.line + 1, if from > 0 { c"…".as_ptr() } else { c"".as_ptr() },
            before, palette_color(PAL_EDITOR_MATCH as c_int), name, after,
            if to < line.len() { c"…".as_ptr() } else { c"".as_ptr() });
        gffi::g_free(after.cast());
        gffi::g_free(name.cast());
        gffi::g_free(before.cast());
        m
    };
    gtk::gtk_label_set_markup(label.cast(), markup);
    gffi::g_free(markup.cast());
}

/// An occurrence: the area's way first, else in an editor tab
unsafe fn open_at(rp: &RefsPage, path: *const c_char, line: c_int, column: c_int) {
    if !rp.area.is_null() && !(*rp.area).open.is_null() {
        let open = std::mem::transmute::<*const c_void, OpenFunc>((*rp.area).open);
        if open(rp.app, path, line, column) != FALSE {
            return;
        }
    }
    // The jump starts where the lookup did: back (Ctrl-O...) returns there
    if !editor_open_at(rp.app, path, line, column).is_null() && !rp.origin.is_null() {
        code_nav_remember(rp.app, rp.origin, rp.origin_line, rp.origin_column);
    }
}

/// The back key of the global mode: Vim Ctrl-O, Emacs M-, Notepad Ctrl+Alt+-
fn is_back_key(style: c_int, keyval: c_uint, state: gdk::GdkModifierType) -> bool {
    let mods = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK);
    let k = keyval as c_int;
    match style {
        NAV_STYLE_VIM => mods == gdk::GDK_CONTROL_MASK && (k == gdk::GDK_KEY_o || k == gdk::GDK_KEY_O),
        NAV_STYLE_EMACS => mods == gdk::GDK_ALT_MASK && k == gdk::GDK_KEY_comma,
        _ => mods == (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK) && (k == gdk::GDK_KEY_minus || k == gdk::GDK_KEY_KP_Subtract),
    }
}

/// The back key in the list: to the tab and place of the lookup
unsafe extern "C" fn on_list_key(_c: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                 state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let rp = &*(data as *const RefsPage);
    if rp.origin.is_null() || !is_back_key(app_nav_style(rp.app), keyval, state) {
        return FALSE;
    }
    (*rp.app).nav_prefix = NAV_PREFIX_NONE;
    editor_open_at(rp.app, rp.origin, rp.origin_line, rp.origin_column);
    TRUE
}

unsafe fn open_item(rp: &RefsPage, item: *mut gobject::GObject) {
    if item.is_null() {
        return;
    }
    let it = item_of(item.cast());
    if it.header {
        // The file's first occurrence
        let n = gio::g_list_model_get_n_items(rp.store.cast());
        for i in 0..n {
            let x = gio::g_list_model_get_item(rp.store.cast(), i);
            let found = x.cast() == item && i + 1 < n;
            gobject::g_object_unref(x.cast());
            if found {
                let next = gio::g_list_model_get_item(rp.store.cast(), i + 1);
                let nd = item_of(next.cast());
                open_at(rp, nd.path, nd.line, nd.column);
                gobject::g_object_unref(next.cast());
                return;
            }
        }
        return;
    }
    open_at(rp, it.path, it.line, it.column);
}

unsafe extern "C" fn on_activate(_view: *mut gtk::GtkListView, position: c_uint, data: *mut c_void) {
    let rp = &*(data as *const RefsPage);
    let it = gio::g_list_model_get_item(rp.store.cast(), position);
    open_item(rp, it.cast());
    if !it.is_null() {
        gobject::g_object_unref(it.cast());
    }
}

/// The notebook holding page (the preview notebook, an editor notebook or
/// a terminal pane), or NULL when it is out of every notebook
unsafe fn page_notebook(page: *mut Widget) -> *mut gtk::GtkNotebook {
    let parent = if page.is_null() { null_mut() } else { gtk::gtk_widget_get_parent(page) };
    let nb = if parent.is_null() { null_mut() } else { gtk::gtk_widget_get_ancestor(parent, gtk::gtk_notebook_get_type()) };
    if !nb.is_null() && gtk::gtk_notebook_page_num(nb.cast(), page) >= 0 {
        nb.cast()
    } else {
        null_mut()
    }
}

/// Take page out of the notebook holding it (an editor notebook left
/// empty goes)
unsafe fn remove_page(app: *mut AppData, page: *mut Widget) {
    let nb = page_notebook(page);
    if nb.is_null() {
        return;
    }
    if nb.cast() == (*app).notebook {
        gtk::gtk_notebook_remove_page(nb, gtk::gtk_notebook_page_num(nb, page));
    } else {
        editor_remove_page(app, page);
    }
}

unsafe extern "C" fn on_close_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let rp = data as *mut RefsPage;
    let app = (*rp).app;
    let slot = (*rp).slot;
    if (*slot).is_null() || (*app).notebook.is_null() {
        return;
    }
    let closed = *slot;
    let focus_back = focus_route_return_target(app, closed);
    gobject::g_object_ref(closed.cast());
    *slot = null_mut();
    remove_page(app, closed);
    focus_route_return(app, focus_back, closed);
    gobject::g_object_unref(closed.cast()); // frees rp
}

unsafe extern "C" fn on_label_middle_click(gesture: *mut gtk::GtkGestureClick, _n: c_int, _x: c_double, _y: c_double,
                                           data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    on_close_clicked(null_mut(), data);
}

unsafe extern "C" fn on_menu_close(_child: *mut Widget, data: *mut c_void) {
    on_close_clicked(null_mut(), data);
}

/// The tab menu, as for an editor tab: move, close
unsafe extern "C" fn on_label_right_click(gesture: *mut gtk::GtkGestureClick, _n: c_int, _x: c_double, _y: c_double,
                                          data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    let rp = data as *mut RefsPage;
    editor_page_show_context_menu((*rp).app, (*rp).page, (*rp).label, Some(on_menu_close), rp.cast());
}

unsafe extern "C" fn page_free(p: *mut c_void) {
    let rp = Box::from_raw(p as *mut RefsPage);
    if !rp.slot.is_null() && *rp.slot == rp.page {
        *rp.slot = null_mut();
    }
    gobject::g_object_unref(rp.store.cast());
    if !rp.label.is_null() {
        gobject::g_object_unref(rp.label.cast());
    }
    gffi::g_free(rp.origin.cast());
}

/// Put the page in the notebook, right after the Git tab and the other
/// result page (editor tabs follow); it moves from there like an editor tab
unsafe fn insert_page(app: *mut AppData, rp: &RefsPage) {
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let git_page = git_tab_page(app);
    let mut after = if git_page.is_null() { 0 } else { gtk::gtk_notebook_page_num(nb, git_page) };
    let other = if std::ptr::eq(rp.slot, &(*app).refs_page) { (*app).search_page } else { (*app).refs_page };
    if !other.is_null() {
        after = after.max(gtk::gtk_notebook_page_num(nb, other));
    }
    gtk::gtk_notebook_insert_page(nb, rp.page, rp.label, after + 1);
    gtk::gtk_notebook_set_tab_reorderable(nb, rp.page, TRUE);
    gtk::gtk_notebook_set_tab_detachable(nb, rp.page, TRUE);
    *rp.slot = rp.page;
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type FactoryHandler = unsafe extern "C" fn(*mut gtk::GtkSignalListItemFactory, *mut gtk::GtkListItem, *mut c_void);
type ActivateHandler = unsafe extern "C" fn(*mut gtk::GtkListView, c_uint, *mut c_void);
type GestureHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, c_double, c_double, *mut c_void);
type KeyHandler =
    unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType, *mut c_void) -> Gboolean;

/// The References or Search page (slot), made when missing: right after
/// the Git tab, or after the other result page
unsafe fn ensure_page(app: *mut AppData, slot: *mut *mut Widget, title: *const c_char) -> *mut RefsPage {
    let found = page_state(*slot);
    if !found.is_null() {
        return found;
    }
    if (*app).notebook.is_null() {
        return null_mut();
    }
    ensure_css();
    let rpp = Box::into_raw(Box::new(RefsPage {
        app,
        slot,
        page: null_mut(),
        label: null_mut(),
        header: null_mut(),
        list: null_mut(),
        store: gio::g_list_store_new(item_type()),
        selection: null_mut(),
        area: null(),
        origin: null_mut(),
        origin_line: 0,
        origin_column: 0,
    }));
    let rp = &mut *rpp;

    let page = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class(page, c"code-refs".as_ptr());
    gtk::gtk_widget_set_hexpand(page, TRUE);
    gtk::gtk_widget_set_vexpand(page, TRUE);

    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_add_css_class(bar, c"refs-header".as_ptr());
    rp.header = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(rp.header.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(rp.header.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(rp.header, TRUE);
    gtk::gtk_box_append(bar.cast(), rp.header);
    let tip = gffi::g_strdup_printf(tr_static("Close %s"), title);
    let close = icon_button_new(c"window-close".as_ptr(), tip);
    gffi::g_free(tip.cast());
    connect(close.cast(), c"clicked", on_close_clicked as ClickedHandler as *const (), rpp.cast());
    gtk::gtk_box_append(bar.cast(), close);
    gtk::gtk_box_append(page.cast(), bar);

    let factory = gtk::gtk_signal_list_item_factory_new();
    connect(factory.cast(), c"setup", on_setup as FactoryHandler as *const (), null_mut());
    connect(factory.cast(), c"bind", on_bind as FactoryHandler as *const (), null_mut());
    rp.selection = gtk::gtk_single_selection_new(gobject::g_object_ref(rp.store.cast()).cast());
    rp.list = gtk::gtk_list_view_new(rp.selection.cast(), factory);
    connect(rp.list.cast(), c"activate", on_activate as ActivateHandler as *const (), rpp.cast());
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", on_list_key as KeyHandler as *const (), rpp.cast());
    gtk::gtk_widget_add_controller(rp.list, keys);
    focus_route_attach_list(app, rp.list, rp.selection);
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_widget_set_vexpand(scroll, TRUE);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), rp.list);
    gtk::gtk_box_append(page.cast(), scroll);

    rp.page = page;
    gobject::g_object_set_data_full(page.cast(), PAGE_KEY.as_ptr(), rpp.cast(), Some(page_free));
    rp.label = gobject::g_object_ref(icon_label_new(c"edit-find".as_ptr(), title).cast()).cast();
    let mclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(mclick.cast(), gdk::GDK_BUTTON_MIDDLE as c_uint);
    connect(mclick.cast(), c"released", on_label_middle_click as GestureHandler as *const (), rpp.cast());
    gtk::gtk_widget_add_controller(rp.label, mclick.cast());
    let rclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(rclick.cast(), gdk::GDK_BUTTON_SECONDARY as c_uint);
    connect(rclick.cast(), c"pressed", on_label_right_click as GestureHandler as *const (), rpp.cast());
    gtk::gtk_widget_add_controller(rp.label, rclick.cast());
    editor_page_set_movable(page);
    editor_page_set_layout_key(page,
                               if std::ptr::eq(slot, &(*app).refs_page) { c"references" } else { c"search" }.as_ptr());
    insert_page(app, rp);
    rpp
}

unsafe fn refs_of<'a>(refs: *const gffi::GPtrArray) -> &'a [*mut CodeReference] {
    if refs.is_null() || (*refs).len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts((*refs).pdata as *const *mut CodeReference, (*refs).len as usize)
    }
}

/// Fill the page: a header row per file then the occurrences
/// (CodeReference*, grouped by file), their length (else length) bytes
/// highlighted. Returns the files.
unsafe fn fill_page(rp: &mut RefsPage, refs: *mut gffi::GPtrArray, root: *const c_char, length: usize,
                    area: *const SearchArea) -> c_uint {
    gio::g_list_store_remove_all(rp.store);
    rp.area = area;
    let mut files = 0;
    let mut header_path: *const c_char = null();
    let list = refs_of(refs);
    for (i, &r) in list.iter().enumerate() {
        let r = &*r;
        if header_path.is_null() || libc::strcmp(header_path, r.path) != 0 {
            // Count first: rows are drawn as soon as they are added
            let count = list[i..].iter().take_while(|&&x| libc::strcmp((*x).path, r.path) == 0).count() as c_uint;
            let mut d = RefData { header: true, path: gffi::g_strdup(r.path), count, ..Default::default() };
            let n = if root.is_null() { 0 } else { libc::strlen(root) };
            let mut detail: *mut c_char = null_mut();
            let described = !area.is_null() && !(*area).describe.is_null() && {
                let describe = std::mem::transmute::<*const c_void, DescribeFunc>((*area).describe);
                describe(rp.app, r.path, &mut d.title, &mut detail, &mut d.icon_name) != FALSE
            };
            if described {
                d.shown = if detail.is_null() { gffi::g_strdup(c"".as_ptr()) } else { detail };
            } else {
                let rel = n > 0 && libc::strncmp(r.path, root, n) == 0 && *r.path.add(n) == b'/' as c_char;
                d.shown = gffi::g_strdup(if rel { r.path.add(n + 1) } else { r.path });
            }
            let header = item_new(d);
            gio::g_list_store_append(rp.store, header.cast());
            gobject::g_object_unref(header);
            header_path = r.path;
            files += 1;
        }
        let it = item_new(RefData { path: gffi::g_strdup(r.path), line: r.line, column: r.column,
                                    length: if r.length > 0 { r.length } else { length as c_int },
                                    text: gffi::g_strdup(r.text), ..Default::default() });
        gio::g_list_store_append(rp.store, it.cast());
        gobject::g_object_unref(it.cast());
    }
    files
}

/// Show the page with its first occurrence selected and the focus in it
unsafe fn present_page(app: *mut AppData, rp: &RefsPage, any: bool) {
    let nb = page_notebook(rp.page);
    if nb.is_null() {
        return;
    }
    // The preview panel shows when the tab is there and the panel hidden
    if nb.cast() == (*app).notebook && !(*app).viewer_box.is_null()
       && gtk::gtk_widget_get_visible((*app).viewer_box) == FALSE
    {
        gtk::gtk_widget_set_visible((*app).viewer_box, TRUE);
    }
    gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, rp.page));
    if any {
        gtk::gtk_single_selection_set_selected(rp.selection, 1);
    }
    gtk::gtk_widget_grab_focus(rp.list);
}

unsafe fn tab_listed(app: *mut AppData, tab: *mut EditorTab) -> bool {
    !gffi::g_list_find((*app).editors, tab.cast()).is_null()
}

/// Show the references (CodeReference*) of name
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn show_references(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc, name: *const c_char,
                          refs: *mut gffi::GPtrArray, root: *const c_char, source: *const c_char, truncated: bool,
                          implementations: bool) {
    let rpp = ensure_page(app, &mut (*app).refs_page, tr_static("References"));
    if rpp.is_null() {
        return;
    }
    let rp = &mut *rpp;
    gffi::g_free(rp.origin.cast());
    rp.origin = null_mut();
    if !tab.is_null() && tab_listed(app, tab) && !(*tab).path.is_null() && !(*tab).buffer.is_null() {
        let mut it: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut it, gtk::gtk_text_buffer_get_insert((*tab).buffer));
        rp.origin = gffi::g_strdup((*tab).path);
        rp.origin_line = gtk::gtk_text_iter_get_line(&it);
        rp.origin_column = gtk::gtk_text_iter_get_line_index(&it);
    }
    let files = fill_page(rp, refs, root, libc::strlen(name), null());
    let n = (*refs).len;
    let bold = gffi::g_markup_printf_escaped(c"<b>%s</b>".as_ptr(), name);
    let (mut sentence, hint);
    if n == 0 {
        sentence = markup_sentence!(tr_static("No references to %s found"), bold);
        hint = gffi::g_strdup(source);
    } else {
        let in_files = count_markup(ntr("%u file", "%u files", files as u64).as_ptr(), files);
        // TRANSLATORS: "References to NAME: 12 in 3 files"
        sentence = if implementations {
            markup_sentence!(tr_static("Implementations of %1$s: %2$u in %3$s"), bold, n, in_files)
        } else {
            markup_sentence!(tr_static("References to %1$s: %2$u in %3$s"), bold, n, in_files)
        };
        gffi::g_free(in_files.cast());
        if truncated {
            let cut = gffi::g_markup_escape_text(tr_static(", list cut"), -1);
            let joined = gffi::g_strconcat(sentence, cut, null::<c_char>());
            gffi::g_free(sentence.cast());
            gffi::g_free(cut.cast());
            sentence = joined;
        }
        hint = gffi::g_strdup_printf(tr_static("%s; Enter opens"), source);
    }
    let tail = gffi::g_markup_printf_escaped(c" <span foreground=\"%s\">(%s)</span>".as_ptr(),
                                             palette_color(PAL_FG_SUBTLE as c_int), hint);
    let markup = gffi::g_strconcat(sentence, tail, null::<c_char>());
    gffi::g_free(tail.cast());
    gffi::g_free(sentence.cast());
    gffi::g_free(hint.cast());
    gffi::g_free(bold.cast());
    gtk::gtk_label_set_markup(rp.header.cast(), markup);
    gffi::g_free(markup.cast());
    present_page(app, rp, n > 0);
    if let Some(message) = message {
        if !tab.is_null() && tab_listed(app, tab) {
            let format = if implementations {
                ntr("%1$u implementation of %2$s (References tab)", "%1$u implementations of %2$s (References tab)",
                    n as u64)
            } else {
                ntr("%1$u reference to %2$s (References tab)", "%1$u references to %2$s (References tab)", n as u64)
            };
            let msg = gffi::g_strdup_printf(format.as_ptr(), n, name);
            message(tab, msg);
            gffi::g_free(msg.cast());
        }
    }
}

/// Show the Search page, emptied, while query is searched for under root
///
/// # Safety
/// `app` is the application's data; `query` and `root` C strings.
#[no_mangle]
pub unsafe extern "C" fn code_refs_show_searching(app: *mut AppData, query: *const c_char, root: *const c_char) {
    let rpp = ensure_page(app, &mut (*app).search_page, tr_static("Search"));
    if rpp.is_null() {
        return;
    }
    let rp = &*rpp;
    gio::g_list_store_remove_all(rp.store);
    let base = remote_path_display_name(app, root); // a machine's name, not its folder's
    let bold = gffi::g_markup_printf_escaped(c"<b>%s</b>".as_ptr(), query);
    let where_ = gffi::g_markup_escape_text(base, -1);
    let markup = markup_sentence!(tr_static("Searching for %1$s in %2$s…"), bold, where_);
    gffi::g_free(where_.cast());
    gffi::g_free(bold.cast());
    gtk::gtk_label_set_markup(rp.header.cast(), markup);
    gtk::gtk_widget_set_tooltip_text(rp.header, null());
    gffi::g_free(markup.cast());
    gffi::g_free(base.cast());
    present_page(app, rp, false);
}

/// Fill the Search page with the results, without showing it
unsafe fn set_search(rp: &mut RefsPage, query: *const c_char, refs: *mut gffi::GPtrArray, root: *const c_char,
                     how: *const c_char, note: *const c_char, area: *const SearchArea) {
    let files = fill_page(rp, refs, root, libc::strlen(query), area);
    let n = (*refs).len;
    // Why the search stopped early first: the header is ellipsized
    let warn = if note.is_null() {
        gffi::g_strdup(c"".as_ptr())
    } else {
        gffi::g_markup_printf_escaped(c" <span foreground=\"%s\">· %s</span>".as_ptr(), palette_color(PAL_WARNING as c_int),
                                      note)
    };
    let bold = gffi::g_markup_printf_escaped(c"<b>%s</b>".as_ptr(), query);
    let markup = if n == 0 {
        markup_sentence!(tr_static("No results for %s"), bold)
    } else {
        let in_files = count_markup(ntr("%u file", "%u files", files as u64).as_ptr(), files);
        // TRANSLATORS: "QUERY: 12 results in 3 files"
        let format = ntr("%1$s: %2$u result in %3$s", "%1$s: %2$u results in %3$s", n as u64);
        let m = markup_sentence!(format.as_ptr(), bold, n, in_files);
        gffi::g_free(in_files.cast());
        m
    };
    gffi::g_free(bold.cast());
    let hint = if n > 0 { gffi::g_strdup_printf(tr_static("%s; Enter opens"), how) } else { gffi::g_strdup(how) };
    let tail = gffi::g_markup_printf_escaped(c" <span foreground=\"%s\">(%s)</span>".as_ptr(),
                                             palette_color(PAL_FG_SUBTLE as c_int), hint);
    gffi::g_free(hint.cast());
    let all = gffi::g_strconcat(markup, warn, tail, null::<c_char>());
    gtk::gtk_label_set_markup(rp.header.cast(), all);
    gtk::gtk_widget_set_tooltip_markup(rp.header, all);
    gffi::g_free(all.cast());
    gffi::g_free(tail.cast());
    gffi::g_free(markup.cast());
    gffi::g_free(warn.cast());
}

/// Show the occurrences of query (CodeReference*, grouped by file)
///
/// # Safety
/// `app` is the application's data; the strings C strings (note may be
/// NULL); `refs` an array of CodeReference; `area` NULL or a static table.
#[no_mangle]
pub unsafe extern "C" fn code_refs_show_search(app: *mut AppData, query: *const c_char, refs: *mut gffi::GPtrArray,
                                               root: *const c_char, how: *const c_char, note: *const c_char,
                                               area: *const SearchArea) {
    let rpp = ensure_page(app, &mut (*app).search_page, tr_static("Search"));
    if rpp.is_null() {
        return;
    }
    set_search(&mut *rpp, query, refs, root, how, note, area);
    present_page(app, &*rpp, (*refs).len > 0);
}

/// The same results put in a Search page that is not shown
///
/// # Safety
/// As code_refs_show_search(), `page` NULL or a Search page.
#[no_mangle]
pub unsafe extern "C" fn code_refs_set_search(page: *mut Widget, query: *const c_char, refs: *mut gffi::GPtrArray,
                                              root: *const c_char, how: *const c_char, note: *const c_char,
                                              area: *const SearchArea) {
    let rp = page_state(page);
    if !rp.is_null() {
        set_search(&mut *rp, query, refs, root, how, note, area);
    }
}

/// The page of slot for the workspace left, an owned ref (or NULL): taken
/// out of the preview notebook with its tab; in the editor panel or a
/// terminal pane, it already left with them (editor_detach_tabs())
unsafe fn detach_slot(app: *mut AppData, slot: *mut *mut Widget) -> *mut Widget {
    let page = *slot;
    if page_state(page).is_null() || (*app).notebook.is_null() {
        return null_mut();
    }
    let root = gtk::gtk_widget_get_root(page);
    let focus = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
    if !focus.is_null() && gtk::gtk_widget_is_ancestor(focus, page) != FALSE {
        gtk::gtk_root_set_focus(root, null_mut());
    }
    gobject::g_object_ref(page.cast());
    *slot = null_mut();
    let nb = page_notebook(page);
    if !nb.is_null() && nb.cast() == (*app).notebook {
        gtk::gtk_notebook_remove_page(nb, gtk::gtk_notebook_page_num(nb, page));
    }
    page
}

/// Put back a page taken by detach_slot() (takes the ref)
unsafe fn attach_slot(app: *mut AppData, slot: *mut *mut Widget, page: *mut Widget) {
    let rp = page_state(page);
    if !rp.is_null() && !(*app).notebook.is_null() && (*slot).is_null() {
        if !page_notebook(page).is_null() {
            *slot = page; // back with the editor panel or the terminal panes
        } else {
            insert_page(app, &*rp);
        }
    }
    if !page.is_null() {
        gobject::g_object_unref(page.cast());
    }
}

/// The Search page taken out of the notebook with its tab (an owned ref,
/// or NULL when it is not open)
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn code_refs_detach_search(app: *mut AppData) -> *mut Widget {
    if app.is_null() {
        null_mut()
    } else {
        detach_slot(app, &mut (*app).search_page)
    }
}

/// The Search page put back (takes the ref)
///
/// # Safety
/// `app` is NULL or the application's data; `page` NULL or a Search page.
#[no_mangle]
pub unsafe extern "C" fn code_refs_attach_search(app: *mut AppData, page: *mut Widget) {
    if !app.is_null() {
        attach_slot(app, &mut (*app).search_page, page);
    } else if !page.is_null() {
        gobject::g_object_unref(page.cast());
    }
}

/// The References page of the workspace left, set aside in ws (a lookup
/// still running is dropped)
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
#[no_mangle]
pub unsafe extern "C" fn code_refs_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    next_refs_serial(); // a lookup still running is for the workspace left: dropped
    let page = detach_slot(app, &mut (*app).refs_page);
    if page.is_null() {
        return;
    }
    if !(*ws).refs_page.is_null() {
        gobject::g_object_unref((*ws).refs_page.cast());
    }
    (*ws).refs_page = page;
}

/// The References page of ws put back
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
#[no_mangle]
pub unsafe extern "C" fn code_refs_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).refs_page.is_null() {
        return;
    }
    let page = (*ws).refs_page;
    (*ws).refs_page = null_mut();
    attach_slot(app, &mut (*app).refs_page, page);
}

/// The References page of ws dropped with it
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
#[no_mangle]
pub unsafe extern "C" fn code_refs_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let a = &mut *app;
    if a.current_ws >= 0 && a.current_ws < a.num_workspaces && std::ptr::eq(ws, &a.workspaces[a.current_ws as usize]) {
        let page = detach_slot(app, &mut a.refs_page);
        if !page.is_null() {
            remove_page(app, page); // still in the editor panel shown
            gobject::g_object_unref(page.cast());
        }
    }
    if !(*ws).refs_page.is_null() {
        gobject::g_object_unref((*ws).refs_page.cast());
        (*ws).refs_page = null_mut();
    }
}

/// page has the focus, or is the current page of the preview notebook,
/// and shows
unsafe fn page_shown(app: *mut AppData, page: *mut Widget) -> bool {
    if page.is_null() || (*app).notebook.is_null() {
        return false;
    }
    let focus = if (*app).window.is_null() { null_mut() } else { gtk::gtk_window_get_focus((*app).window.cast()) };
    let focused = !focus.is_null() && (focus == page || gtk::gtk_widget_is_ancestor(focus, page) != FALSE);
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    if !focused && gtk::gtk_notebook_get_current_page(nb) != gtk::gtk_notebook_page_num(nb, page) {
        return false;
    }
    gtk::gtk_widget_get_mapped(page) != FALSE
}

/// Close the References or Search tab if it has the focus or is the
/// current page of app->notebook (Ctrl+W); TRUE when closed
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn code_refs_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return FALSE;
    }
    for page in [(*app).refs_page, (*app).search_page] {
        let rp = page_state(page);
        if !rp.is_null() && page_shown(app, page) {
            on_close_clicked(null_mut(), rp.cast());
            return TRUE;
        }
    }
    FALSE
}

/// The References (search FALSE) or Search page, opened empty where it
/// goes when closed, not shown nor focused; NULL without a preview
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn code_refs_open(app: *mut AppData, search: Gboolean) -> *mut Widget {
    if app.is_null() {
        return null_mut();
    }
    let slot: *mut *mut Widget = if search != FALSE { &mut (*app).search_page } else { &mut (*app).refs_page };
    let fresh = (*slot).is_null();
    let rp = ensure_page(app, slot, if search != FALSE { tr_static("Search") } else { tr_static("References") });
    if rp.is_null() {
        return null_mut();
    }
    if fresh {
        let empty = if search != FALSE {
            tr_static("No search yet — press Ctrl+Shift+F to search in files")
        } else {
            tr_static("No references yet — press Shift+F12 on a name in an editor tab")
        };
        let markup = gffi::g_markup_printf_escaped(c"<span foreground=\"%s\">%s</span>".as_ptr(),
                                                   palette_color(PAL_FG_SUBTLE as c_int), empty);
        gtk::gtk_label_set_markup((*rp).header.cast(), markup);
        gffi::g_free(markup.cast());
    }
    (*rp).page
}

/// Close the References or Search page when open
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn code_refs_close(app: *mut AppData, search: Gboolean) {
    if app.is_null() {
        return;
    }
    let rp = page_state(if search != FALSE { (*app).search_page } else { (*app).refs_page });
    if !rp.is_null() {
        on_close_clicked(null_mut(), rp.cast());
    }
}
