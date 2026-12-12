//! Problems panel (LSP diagnostics across open/analyzed files) and next /
//! previous diagnostic stepping in an editor tab
//! (src/code/code_problems.h, docs/code-nav.md).
//!
//! Written on the C API of GTK, as the C was; the list items are a GObject
//! subclass of the C type name (CodeProbItem).

use crate::code::code_nav::CodeNavMessageFunc;
use crate::git::git_tab::git_tab_page;
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::editor::editor::editor_open_at;
use crate::editor::editor_notebooks::{editor_page_set_layout_key, editor_page_set_movable, editor_remove_page};
use crate::code::code_diag::{code_diag_all, code_diag_step, CodeDiagEntry};
use crate::code::code_index::code_index_project_root;
use crate::code::lsp_protocol::{lsp_diagnostic_free, LspDiagnostic};
use crate::core::app_types::{AppData, EditorTab, VirtualLayout};
use crate::gettext::{ntr, tr_static};
use crate::theme::icons::{file_type_image_new, file_type_image_set, icon_button_new, icon_label_new};
use crate::theme::palette::{palette_color, PAL_ERROR, PAL_FG_MUTED, PAL_FG_SUBTLE, PAL_LINK, PAL_WARNING};
use crate::theme::theme::theme_add_css;
use crate::widgets::focus_route::{focus_route_attach_list, focus_route_return, focus_route_return_target};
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

const PAGE_KEY: &CStr = c"code-problems-page";
/// LSP_SEVERITY_ERROR, LSP_SEVERITY_WARNING, LSP_SEVERITY_INFO
const SEVERITY_ERROR: c_int = 1;
const SEVERITY_WARNING: c_int = 2;
const SEVERITY_INFO: c_int = 3;

/// The data of a CodeProbItem
struct ProbData {
    header: bool,
    path: *mut c_char,
    shown: *mut c_char,   // relative path for header
    message: *mut c_char, // single-line diagnostic text
    source: *mut c_char,  // e.g. "clang"
    severity: c_int,
    line: c_int,          // 0-based
    column: c_int,        // byte index
    count: c_uint,        // header item count
}

impl Default for ProbData {
    fn default() -> Self {
        ProbData { header: false, path: null_mut(), shown: null_mut(), message: null_mut(), source: null_mut(),
                   severity: 0, line: 0, column: 0, count: 0 }
    }
}

impl Drop for ProbData {
    fn drop(&mut self) {
        // SAFETY: strings of g_strdup(), owned
        unsafe {
            gffi::g_free(self.path.cast());
            gffi::g_free(self.shown.cast());
            gffi::g_free(self.message.cast());
            gffi::g_free(self.source.cast());
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct CodeProbItem {
        pub(super) d: UnsafeCell<ProbData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CodeProbItem {
        const NAME: &'static str = "CodeProbItem";
        type Type = super::CodeProbItem;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for CodeProbItem {}
}

glib::wrapper! {
    pub struct CodeProbItem(ObjectSubclass<imp::CodeProbItem>);
}

/// The data of a CodeProbItem (alive as long as it)
unsafe fn item_of<'a>(item: *mut c_void) -> &'a mut ProbData {
    let obj: Borrowed<CodeProbItem> =
        from_glib_borrow(item as *mut <CodeProbItem as glib::object::ObjectType>::GlibType);
    &mut *obj.imp().d.get()
}

fn item_type() -> gffi::GType {
    use glib::prelude::StaticType;
    CodeProbItem::static_type().into_glib()
}

/// A new item (one reference, the caller's)
unsafe fn item_new(d: ProbData) -> *mut gobject::GObject {
    let obj: CodeProbItem = glib::Object::new();
    *obj.imp().d.get() = d;
    let p: *mut <CodeProbItem as glib::object::ObjectType>::GlibType = obj.into_glib_ptr();
    p.cast()
}

struct ProblemsPage {
    app: *mut AppData,
    page: *mut Widget,
    label: *mut Widget, // tab label, owned ref
    summary: *mut Widget,
    btn_err: *mut Widget,
    btn_warn: *mut Widget,
    btn_info: *mut Widget,
    filter_entry: *mut Widget,
    list: *mut Widget,
    store: *mut gio::GListStore,
    selection: *mut gtk::GtkSingleSelection,
    show_errors: bool,
    show_warnings: bool,
    show_info: bool,
    needle: *mut c_char,
    base_dir: *mut c_char, // workspace folder the list was built for
}

unsafe fn page_state(page: *mut Widget) -> *mut ProblemsPage {
    if page.is_null() {
        return null_mut();
    }
    gobject::g_object_get_data(page.cast(), PAGE_KEY.as_ptr()).cast()
}

/// The notebook holding page (the preview notebook, an editor notebook or a
/// terminal pane), or NULL when it is out of every notebook
unsafe fn page_notebook(page: *mut Widget) -> *mut gtk::GtkNotebook {
    let parent = if page.is_null() { null_mut() } else { gtk::gtk_widget_get_parent(page) };
    let nb = if parent.is_null() { null_mut() } else { gtk::gtk_widget_get_ancestor(parent, gtk::gtk_notebook_get_type()) };
    if !nb.is_null() && gtk::gtk_notebook_page_num(nb.cast(), page) >= 0 {
        nb.cast()
    } else {
        null_mut()
    }
}

/// Take page out of the notebook holding it (an editor notebook left empty
/// goes)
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

unsafe fn close_page(pp: *mut ProblemsPage) {
    if pp.is_null() || (*pp).app.is_null() || (*pp).page.is_null() {
        return;
    }
    let app = (*pp).app;
    let page = (*pp).page;
    let focus_back = focus_route_return_target(app, page);
    gobject::g_object_ref(page.cast());
    if (*app).problems_page == page {
        (*app).problems_page = null_mut();
    }
    remove_page(app, page);
    focus_route_return(app, focus_back, page);
    gobject::g_object_unref(page.cast()); // frees pp
}

unsafe extern "C" fn on_close_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    close_page(data.cast());
}

unsafe extern "C" fn on_label_middle_click(_g: *mut gtk::GtkGestureClick, _n: c_int, _x: c_double, _y: c_double,
                                           data: *mut c_void) {
    close_page(data.cast());
}

unsafe extern "C" fn on_menu_close(_child: *mut Widget, data: *mut c_void) {
    close_page(data.cast());
}

/// The tab menu, as for an editor tab: move, close
unsafe extern "C" fn on_label_right_click(g: *mut gtk::GtkGestureClick, _n: c_int, _x: c_double, _y: c_double,
                                          data: *mut c_void) {
    gtk::gtk_gesture_set_state(g.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    let pp = data as *mut ProblemsPage;
    editor_page_show_context_menu((*pp).app, (*pp).page, (*pp).label, Some(on_menu_close), pp.cast());
}

unsafe extern "C" fn page_free(data: *mut c_void) {
    let pp = Box::from_raw(data as *mut ProblemsPage);
    if !pp.app.is_null() && (*pp.app).problems_page == pp.page {
        (*pp.app).problems_page = null_mut();
    }
    gobject::g_object_unref(pp.store.cast());
    if !pp.label.is_null() {
        gobject::g_object_unref(pp.label.cast());
    }
    gffi::g_free(pp.needle.cast());
    gffi::g_free(pp.base_dir.cast());
}

/// Flatten newlines in diagnostic messages for single-line display
unsafe fn one_line_message(msg: *const c_char) -> *mut c_char {
    if msg.is_null() {
        return gffi::g_strdup(c"".as_ptr());
    }
    let mut s: Vec<u8> = Vec::new();
    let mut prev_space = false;
    for &c in CStr::from_ptr(msg).to_bytes() {
        if c == b'\n' || c == b'\r' || c == b'\t' {
            if !prev_space && !s.is_empty() {
                s.push(b' ');
            }
            prev_space = true;
        } else {
            s.push(c);
            prev_space = c == b' ';
        }
    }
    crate::glib::strdup(&s)
}

fn severity_visible(pp: &ProblemsPage, sev: c_int) -> bool {
    if sev == SEVERITY_ERROR {
        return pp.show_errors;
    }
    if sev == SEVERITY_WARNING {
        return pp.show_warnings;
    }
    pp.show_info
}

/// Whether the lowered text holds the needle
unsafe fn lowered_has(text: *const c_char, needle: *const c_char) -> bool {
    let low = gffi::g_utf8_strdown(text, -1);
    let hit = !libc::strstr(low, needle).is_null();
    gffi::g_free(low.cast());
    hit
}

unsafe fn matches_filter(pp: &ProblemsPage, e: &CodeDiagEntry) -> bool {
    if !severity_visible(pp, e.diag.severity) {
        return false;
    }
    if pp.needle.is_null() || *pp.needle == 0 {
        return true;
    }
    let msg = if e.diag.message.is_null() { c"".as_ptr() } else { e.diag.message as *const c_char };
    let path = if e.path.is_null() { c"".as_ptr() } else { e.path as *const c_char };
    lowered_has(msg, pp.needle) || lowered_has(path, pp.needle)
    || (!e.diag.source.is_null() && lowered_has(e.diag.source, pp.needle))
}

/// path after dir and a '/' (dir without its trailing slashes but one
/// character), or NULL
unsafe fn after_dir(path: *const c_char, dir: *const c_char) -> *const c_char {
    let mut n = libc::strlen(dir);
    while n > 1 && *dir.add(n - 1) == b'/' as c_char {
        n -= 1;
    }
    if n > 0 && libc::strncmp(path, dir, n) == 0 && *path.add(n) == b'/' as c_char {
        path.add(n + 1)
    } else {
        null()
    }
}

unsafe fn rel_path_for(app: *mut AppData, path: *const c_char) -> *mut c_char {
    if path.is_null() {
        return gffi::g_strdup(c"".as_ptr());
    }
    let base = if app.is_null() { null() } else { (*app).base_dir as *const c_char };
    if !base.is_null() {
        let rel = after_dir(path, base);
        if !rel.is_null() {
            return gffi::g_strdup(rel);
        }
    }
    let root = code_index_project_root(path);
    if !root.is_null() {
        let rel = after_dir(path, root);
        let out = if rel.is_null() { null_mut() } else { gffi::g_strdup(rel) };
        gffi::g_free(root.cast());
        if !out.is_null() {
            return out;
        }
    }
    gffi::g_strdup(path)
}

/// TRUE when path is dir or inside it
unsafe fn path_under(dir: *const c_char, path: *const c_char) -> bool {
    let mut n = libc::strlen(dir);
    while n > 0 && *dir.add(n - 1) == b'/' as c_char {
        n -= 1;
    }
    if n == 0 {
        return true; // "/"
    }
    libc::strncmp(path, dir, n) == 0 && (*path.add(n) == b'/' as c_char || *path.add(n) == 0)
}

/// Files open in the editor tabs of the shown workspace (canonical paths,
/// as the diagnostics are keyed)
unsafe fn workspace_open_paths(app: *mut AppData) -> *mut gffi::GHashTable {
    let set = gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free), None);
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && !(*t).path.is_null() {
            gffi::g_hash_table_add(set, gffi::g_canonicalize_filename((*t).path, null()).cast());
        }
        l = (*l).next;
    }
    set
}

unsafe fn in_workspace(base: *const c_char, open: *mut gffi::GHashTable, path: *const c_char) -> bool {
    if path.is_null() {
        return false;
    }
    if !base.is_null() && path_under(base, path) {
        return true;
    }
    gffi::g_hash_table_contains(open, path.cast()) != FALSE
}

unsafe fn populate(pp: *mut ProblemsPage) {
    if pp.is_null() || (*pp).app.is_null() {
        return;
    }
    let pp = &mut *pp;
    let all = code_diag_all(pp.app);
    let (mut total_err, mut total_warn, mut total_info, mut total) = (0u32, 0u32, 0u32, 0u32);
    let mut kept: Vec<*const CodeDiagEntry> = Vec::new();

    gffi::g_free(pp.base_dir.cast());
    pp.base_dir = gffi::g_strdup((*pp.app).base_dir);
    let base = if !pp.base_dir.is_null() && gffi::g_path_is_absolute(pp.base_dir) != FALSE {
        gffi::g_canonicalize_filename(pp.base_dir, null())
    } else {
        null_mut()
    };
    let open = workspace_open_paths(pp.app);

    for i in 0..(*all).len as usize {
        let e = &*(*(*all).pdata.add(i) as *const CodeDiagEntry);
        if !in_workspace(base, open, e.path) {
            continue;
        }
        total += 1;
        if e.diag.severity == SEVERITY_ERROR {
            total_err += 1;
        } else if e.diag.severity == SEVERITY_WARNING {
            total_warn += 1;
        } else {
            total_info += 1;
        }
        if matches_filter(pp, e) {
            kept.push(e);
        }
    }

    gio::g_list_store_remove_all(pp.store);
    let mut cur_path: *const c_char = null();
    for (i, &e) in kept.iter().enumerate() {
        let e = &*e;
        if cur_path.is_null() || gffi::g_strcmp0(cur_path, e.path) != 0 {
            let count = kept[i..].iter().take_while(|&&k| gffi::g_strcmp0((*k).path, e.path) == 0).count() as c_uint;
            let hdr = item_new(ProbData { header: true, path: gffi::g_strdup(e.path), shown: rel_path_for(pp.app, e.path),
                                          count, ..Default::default() });
            gio::g_list_store_append(pp.store, hdr.cast());
            gobject::g_object_unref(hdr);
            cur_path = e.path;
        }
        let it = item_new(ProbData { path: gffi::g_strdup(e.path), message: one_line_message(e.diag.message),
                                     source: gffi::g_strdup(e.diag.source), severity: e.diag.severity,
                                     line: e.diag.line, column: e.diag.column, ..Default::default() });
        gio::g_list_store_append(pp.store, it.cast());
        gobject::g_object_unref(it);
    }

    gffi::g_free(base.cast());
    gffi::g_hash_table_destroy(open);

    let m = if total == 0 {
        gffi::g_markup_printf_escaped(c"<span foreground=\"%s\">%s</span>".as_ptr(), palette_color(PAL_FG_SUBTLE as c_int),
                                      tr_static("No problems detected in this workspace's files"))
    } else {
        let es = gffi::g_strdup_printf(ntr("%u error", "%u errors", total_err as u64).as_ptr(), total_err);
        let ws = gffi::g_strdup_printf(ntr("%u warning", "%u warnings", total_warn as u64).as_ptr(), total_warn);
        let err_role = if total_err > 0 { PAL_ERROR } else { PAL_FG_SUBTLE };
        let warn_role = if total_warn > 0 { PAL_WARNING } else { PAL_FG_SUBTLE };
        let m = if total_info > 0 {
            let is = gffi::g_strdup_printf(ntr("%u info", "%u infos", total_info as u64).as_ptr(), total_info);
            let m = gffi::g_markup_printf_escaped(
                c"<span foreground=\"%s\"><b>%s</b></span> · <span foreground=\"%s\"><b>%s</b></span> · <span foreground=\"%s\">%s</span>".as_ptr(),
                palette_color(err_role as c_int), es, palette_color(warn_role as c_int), ws,
                palette_color(PAL_LINK as c_int), is);
            gffi::g_free(is.cast());
            m
        } else {
            gffi::g_markup_printf_escaped(
                c"<span foreground=\"%s\"><b>%s</b></span> · <span foreground=\"%s\"><b>%s</b></span>".as_ptr(),
                palette_color(err_role as c_int), es, palette_color(warn_role as c_int), ws)
        };
        gffi::g_free(es.cast());
        gffi::g_free(ws.cast());
        m
    };
    gtk::gtk_label_set_markup(pp.summary.cast(), m);
    gffi::g_free(m.cast());
    gffi::g_ptr_array_unref(all);
}

unsafe extern "C" fn on_filter_toggled(_btn: *mut gtk::GtkToggleButton, data: *mut c_void) {
    let pp = data as *mut ProblemsPage;
    (*pp).show_errors = gtk::gtk_toggle_button_get_active((*pp).btn_err.cast()) != FALSE;
    (*pp).show_warnings = gtk::gtk_toggle_button_get_active((*pp).btn_warn.cast()) != FALSE;
    (*pp).show_info = gtk::gtk_toggle_button_get_active((*pp).btn_info.cast()) != FALSE;
    populate(pp);
}

unsafe extern "C" fn on_search_changed(entry: *mut gtk::GtkSearchEntry, data: *mut c_void) {
    let pp = data as *mut ProblemsPage;
    gffi::g_free((*pp).needle.cast());
    (*pp).needle = gffi::g_utf8_strdown(gtk::gtk_editable_get_text(entry.cast()), -1);
    populate(pp);
}

unsafe extern "C" fn on_activate(_view: *mut gtk::GtkListView, position: c_uint, data: *mut c_void) {
    let pp = data as *mut ProblemsPage;
    let it = gio::g_list_model_get_item((*pp).store.cast(), position);
    if it.is_null() {
        return;
    }
    let d = item_of(it.cast());
    if !d.header && !d.path.is_null() {
        editor_open_at((*pp).app, d.path, d.line, d.column);
    }
    gobject::g_object_unref(it.cast());
}

unsafe extern "C" fn on_setup(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, _data: *mut c_void) {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    let icon = file_type_image_new();
    gtk::gtk_box_append(bx.cast(), icon);
    let label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(label.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(label, TRUE);
    gtk::gtk_box_append(bx.cast(), label);
    gtk::gtk_list_item_set_child(item, bx);
}

/// The name and the palette role of a severity
fn sev_tag(sev: c_int) -> (*const c_char, usize) {
    match sev {
        SEVERITY_ERROR => (tr_static("error"), PAL_ERROR),
        SEVERITY_WARNING => (tr_static("warning"), PAL_WARNING),
        SEVERITY_INFO => (tr_static("info"), PAL_LINK),
        _ => (tr_static("hint"), PAL_FG_MUTED),
    }
}

unsafe extern "C" fn on_bind(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, _data: *mut c_void) {
    let it = item_of(gtk::gtk_list_item_get_item(item).cast());
    let bx = gtk::gtk_list_item_get_child(item);
    let icon = gtk::gtk_widget_get_first_child(bx);
    let label = gtk::gtk_widget_get_last_child(bx);
    let m = if it.header {
        gtk::gtk_widget_set_margin_start(bx, 6);
        gtk::gtk_widget_set_margin_end(bx, 6);
        gtk::gtk_widget_set_visible(icon, TRUE);
        file_type_image_set(icon, it.shown, FALSE);
        gffi::g_markup_printf_escaped(c"<b>%s</b>  <span foreground=\"%s\">(%u)</span>".as_ptr(), it.shown,
                                      palette_color(PAL_FG_SUBTLE as c_int), it.count)
    } else {
        gtk::gtk_widget_set_margin_start(bx, 22);
        gtk::gtk_widget_set_margin_end(bx, 6);
        gtk::gtk_widget_set_visible(icon, FALSE);
        let (tag, role) = sev_tag(it.severity);
        let src = if !it.source.is_null() && *it.source != 0 {
            gffi::g_strdup_printf(c" [%s]".as_ptr(), it.source)
        } else {
            gffi::g_strdup(c"".as_ptr())
        };
        let m = gffi::g_markup_printf_escaped(
            c"<span foreground=\"%s\"><b>%s</b></span>  %s  <span foreground=\"%s\">%s (%d:%d)</span>".as_ptr(),
            palette_color(role as c_int), tag, it.message, palette_color(PAL_FG_SUBTLE as c_int), src, it.line + 1,
            it.column + 1);
        gffi::g_free(src.cast());
        m
    };
    gtk::gtk_label_set_markup(label.cast(), m);
    gffi::g_free(m.cast());
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

unsafe fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css(c".code-problems { background-color: @bg_view; }
.code-problems listview { background-color: @bg_view; }
.code-problems-bar {
  background-color: @bg_bar;
  border-bottom: 1px solid @border;
  padding: 4px 8px;
}
.code-problems-bar label {
  font-size: @size_bar;
}
".as_ptr());
}

/// Put the page in app->notebook, after the Git, References and Search
/// tabs; it moves from there like an editor tab (drag, tab menu)
unsafe fn insert_page(app: *mut AppData, pp: &ProblemsPage) {
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let git_page = git_tab_page(app);
    let mut after = if git_page.is_null() { 0 } else { gtk::gtk_notebook_page_num(nb, git_page) };
    if !(*app).refs_page.is_null() {
        after = after.max(gtk::gtk_notebook_page_num(nb, (*app).refs_page));
    }
    if !(*app).search_page.is_null() {
        after = after.max(gtk::gtk_notebook_page_num(nb, (*app).search_page));
    }
    gtk::gtk_notebook_insert_page(nb, pp.page, pp.label, after + 1);
    gtk::gtk_notebook_set_tab_reorderable(nb, pp.page, TRUE);
    gtk::gtk_notebook_set_tab_detachable(nb, pp.page, TRUE);
    (*app).problems_page = pp.page;
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type ToggledHandler = unsafe extern "C" fn(*mut gtk::GtkToggleButton, *mut c_void);
type SearchHandler = unsafe extern "C" fn(*mut gtk::GtkSearchEntry, *mut c_void);
type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type FactoryHandler = unsafe extern "C" fn(*mut gtk::GtkSignalListItemFactory, *mut gtk::GtkListItem, *mut c_void);
type ActivateHandler = unsafe extern "C" fn(*mut gtk::GtkListView, c_uint, *mut c_void);
type GestureHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, c_double, c_double, *mut c_void);

unsafe fn filter_button(pp: *mut ProblemsPage, bar: *mut Widget, label: *const c_char) -> *mut Widget {
    let b = gtk::gtk_toggle_button_new_with_label(label);
    gtk::gtk_toggle_button_set_active(b.cast(), TRUE);
    gtk::gtk_widget_add_css_class(b, c"flat".as_ptr());
    connect(b.cast(), c"toggled", on_filter_toggled as ToggledHandler as *const (), pp.cast());
    gtk::gtk_box_append(bar.cast(), b);
    b
}

unsafe fn ensure_page(app: *mut AppData) -> *mut ProblemsPage {
    let found = page_state((*app).problems_page);
    if !found.is_null() {
        return found;
    }
    if (*app).notebook.is_null() {
        return null_mut();
    }
    ensure_css();

    let pp = Box::into_raw(Box::new(ProblemsPage {
        app,
        page: null_mut(),
        label: null_mut(),
        summary: null_mut(),
        btn_err: null_mut(),
        btn_warn: null_mut(),
        btn_info: null_mut(),
        filter_entry: null_mut(),
        list: null_mut(),
        store: gio::g_list_store_new(item_type()),
        selection: null_mut(),
        show_errors: true,
        show_warnings: true,
        show_info: true,
        needle: null_mut(),
        base_dir: null_mut(),
    }));
    let p = &mut *pp;

    let page = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class(page, c"code-problems".as_ptr());
    gtk::gtk_widget_set_hexpand(page, TRUE);
    gtk::gtk_widget_set_vexpand(page, TRUE);

    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_add_css_class(bar, c"code-problems-bar".as_ptr());

    p.summary = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(p.summary.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(p.summary.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(p.summary, TRUE);
    gtk::gtk_box_append(bar.cast(), p.summary);

    p.btn_err = filter_button(pp, bar, tr_static("Errors"));
    p.btn_warn = filter_button(pp, bar, tr_static("Warnings"));
    p.btn_info = filter_button(pp, bar, tr_static("Info"));

    p.filter_entry = gtk::gtk_search_entry_new();
    gtk::gtk_search_entry_set_placeholder_text(p.filter_entry.cast(), tr_static("Filter…"));
    gtk::gtk_editable_set_width_chars(p.filter_entry.cast(), 14);
    connect(p.filter_entry.cast(), c"search-changed", on_search_changed as SearchHandler as *const (), pp.cast());
    gtk::gtk_box_append(bar.cast(), p.filter_entry);

    let close = icon_button_new(c"window-close".as_ptr(), tr_static("Close Problems"));
    connect(close.cast(), c"clicked", on_close_clicked as ClickedHandler as *const (), pp.cast());
    gtk::gtk_box_append(bar.cast(), close);

    gtk::gtk_box_append(page.cast(), bar);

    let factory = gtk::gtk_signal_list_item_factory_new();
    connect(factory.cast(), c"setup", on_setup as FactoryHandler as *const (), null_mut());
    connect(factory.cast(), c"bind", on_bind as FactoryHandler as *const (), null_mut());
    p.selection = gtk::gtk_single_selection_new(gobject::g_object_ref(p.store.cast()).cast());
    p.list = gtk::gtk_list_view_new(p.selection.cast(), factory);
    connect(p.list.cast(), c"activate", on_activate as ActivateHandler as *const (), pp.cast());
    focus_route_attach_list(app, p.list, p.selection);

    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_widget_set_vexpand(scroll, TRUE);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), p.list);
    gtk::gtk_box_append(page.cast(), scroll);

    p.page = page;
    gobject::g_object_set_data_full(page.cast(), PAGE_KEY.as_ptr(), pp.cast(), Some(page_free));
    // No close button on the tab header (ui-conventions.md)
    p.label = gobject::g_object_ref_sink(icon_label_new(c"dialog-warning".as_ptr(), tr_static("Problems")).cast()).cast();
    let mclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(mclick.cast(), gdk::GDK_BUTTON_MIDDLE as c_uint);
    connect(mclick.cast(), c"released", on_label_middle_click as GestureHandler as *const (), pp.cast());
    gtk::gtk_widget_add_controller(p.label, mclick.cast());
    let rclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(rclick.cast(), gdk::GDK_BUTTON_SECONDARY as c_uint);
    connect(rclick.cast(), c"pressed", on_label_right_click as GestureHandler as *const (), pp.cast());
    gtk::gtk_widget_add_controller(p.label, rclick.cast());
    editor_page_set_movable(page);
    editor_page_set_layout_key(page, c"problems".as_ptr());

    insert_page(app, p);
    pp
}

/// Open and focus the Problems tab in the preview notebook
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn code_problems_show(app: *mut AppData, _tab: *mut EditorTab) {
    if app.is_null() {
        return;
    }
    let pp = ensure_page(app);
    if pp.is_null() {
        return;
    }
    populate(pp);
    let nb = page_notebook((*pp).page);
    if nb.is_null() {
        return;
    }
    // The preview panel shows when the tab is there and the panel hidden
    if nb.cast() == (*app).notebook && !(*app).viewer_box.is_null()
       && gtk::gtk_widget_get_visible((*app).viewer_box) == FALSE
    {
        gtk::gtk_widget_set_visible((*app).viewer_box, TRUE);
    }
    gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, (*pp).page));
    if gio::g_list_model_get_n_items((*pp).store.cast()) > 1 {
        gtk::gtk_single_selection_set_selected((*pp).selection, 1);
    }
    gtk::gtk_widget_grab_focus((*pp).list);
}

/// Refresh the Problems tab if it is open
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn code_problems_refresh(app: *mut AppData) {
    if app.is_null() || (*app).problems_page.is_null() {
        return;
    }
    let pp = page_state((*app).problems_page);
    if !pp.is_null() {
        populate(pp);
    }
}

/// Rebuild the Problems tab if the workspace folder changed since it was
/// built
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn code_problems_folder_changed(app: *mut AppData) {
    if app.is_null() || (*app).problems_page.is_null() {
        return;
    }
    let pp = page_state((*app).problems_page);
    if !pp.is_null() && gffi::g_strcmp0((*pp).base_dir, (*app).base_dir) != 0 {
        populate(pp);
    }
}

/// The page of the workspace left, an owned ref (or NULL): taken out of
/// the preview notebook with its tab; in the editor panel or a terminal
/// pane, it already left with them (editor_detach_tabs())
unsafe fn detach_page(app: *mut AppData) -> *mut Widget {
    let page = (*app).problems_page;
    if page.is_null() {
        return null_mut();
    }
    let root = gtk::gtk_widget_get_root(page);
    let focus = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
    if !focus.is_null() && gtk::gtk_widget_is_ancestor(focus, page) != FALSE {
        gtk::gtk_root_set_focus(root, null_mut());
    }
    gobject::g_object_ref(page.cast());
    (*app).problems_page = null_mut();
    let nb = page_notebook(page);
    if !nb.is_null() && nb.cast() == (*app).notebook {
        gtk::gtk_notebook_remove_page(nb, gtk::gtk_notebook_page_num(nb, page));
    }
    page
}

/// The Problems tab of the workspace left, set aside in ws
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
#[no_mangle]
pub unsafe extern "C" fn code_problems_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let page = detach_page(app);
    if page.is_null() {
        return;
    }
    if !(*ws).problems_page.is_null() {
        gobject::g_object_unref((*ws).problems_page.cast());
    }
    (*ws).problems_page = page;
}

/// The Problems tab of ws put back (refreshed)
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
#[no_mangle]
pub unsafe extern "C" fn code_problems_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).problems_page.is_null() {
        return;
    }
    let page = (*ws).problems_page;
    (*ws).problems_page = null_mut();
    let pp = page_state(page);
    if !pp.is_null() && !(*app).notebook.is_null() && (*app).problems_page.is_null() {
        if !page_notebook(page).is_null() {
            (*app).problems_page = page; // back with the editor panel or the terminal panes
        } else {
            insert_page(app, &*pp);
        }
        populate(pp);
    }
    gobject::g_object_unref(page.cast());
}

/// The Problems tab of ws dropped with it
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
#[no_mangle]
pub unsafe extern "C" fn code_problems_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let a = &mut *app;
    if a.current_ws >= 0 && a.current_ws < a.num_workspaces && std::ptr::eq(ws, &a.workspaces[a.current_ws as usize]) {
        let page = detach_page(app);
        if !page.is_null() {
            remove_page(app, page); // still in the editor panel shown
            gobject::g_object_unref(page.cast());
        }
    }
    if !(*ws).problems_page.is_null() {
        gobject::g_object_unref((*ws).problems_page.cast());
        (*ws).problems_page = null_mut();
    }
}

/// Close the Problems tab if it has the focus or is the current page of
/// app->notebook (Ctrl+W); TRUE when closed
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn code_problems_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() || (*app).notebook.is_null() || (*app).problems_page.is_null() {
        return FALSE;
    }
    let page = (*app).problems_page;
    let focus = if (*app).window.is_null() { null_mut() } else { gtk::gtk_window_get_focus((*app).window.cast()) };
    let focused = !focus.is_null() && (focus == page || gtk::gtk_widget_is_ancestor(focus, page) != FALSE);
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    if !focused && gtk::gtk_notebook_get_current_page(nb) != gtk::gtk_notebook_page_num(nb, page) {
        return FALSE;
    }
    if gtk::gtk_widget_get_mapped(page) == FALSE {
        return FALSE;
    }
    close_page(page_state(page));
    TRUE
}

/// Jump to the next (forward) or previous diagnostic in tab and report its
/// message via message(); TRUE if a diagnostic was jumped to
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and an editor tab.
#[no_mangle]
pub unsafe extern "C" fn code_problems_step(app: *mut AppData, tab: *mut EditorTab, forward: Gboolean,
                                            message: CodeNavMessageFunc) -> Gboolean {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() || (*tab).view.is_null() {
        return FALSE;
    }
    let buffer = (*tab).buffer;
    let mut cur: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut cur, gtk::gtk_text_buffer_get_insert(buffer));
    let line = gtk::gtk_text_iter_get_line(&cur);
    let idx = gtk::gtk_text_iter_get_line_index(&cur);

    let (mut target_line, mut target_idx) = (0, 0);
    let mut diag: *mut LspDiagnostic = null_mut();
    if code_diag_step(app, tab, line, idx, forward, &mut target_line, &mut target_idx, &mut diag) == FALSE {
        if let Some(m) = message {
            m(tab, tr_static("No diagnostics in this file"));
        }
        return FALSE;
    }

    let lines = gtk::gtk_text_buffer_get_line_count(buffer);
    let mut dst: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_line(buffer, &mut dst, target_line.clamp(0, lines - 1));
    let mut eol = dst;
    if gtk::gtk_text_iter_ends_line(&eol) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut eol);
    }
    gtk::gtk_text_iter_set_line_index(&mut dst, target_idx.clamp(0, gtk::gtk_text_iter_get_line_index(&eol)));
    gtk::gtk_text_buffer_place_cursor(buffer, &dst);
    gtk::gtk_text_view_scroll_to_mark((*tab).view.cast(), gtk::gtk_text_buffer_get_insert(buffer), 0.15, FALSE, 0.0, 0.3);

    if let Some(m) = message {
        if !diag.is_null() {
            let (tag, _) = sev_tag((*diag).severity);
            let flat = one_line_message((*diag).message);
            let msg = gffi::g_strdup_printf(c"[%s] %s (%d:%d)".as_ptr(), tag, flat, target_line + 1, target_idx + 1);
            m(tab, msg);
            gffi::g_free(msg.cast());
            gffi::g_free(flat.cast());
        }
    }
    lsp_diagnostic_free(diag);
    TRUE
}

/// The Problems tab, opened where code_problems_show() puts it when
/// closed, not shown nor focused; NULL without a preview
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn code_problems_open(app: *mut AppData) -> *mut Widget {
    if app.is_null() {
        return null_mut();
    }
    let pp = ensure_page(app);
    if pp.is_null() {
        return null_mut();
    }
    populate(pp);
    (*pp).page
}

/// Close the Problems tab if it is open
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn code_problems_close(app: *mut AppData) {
    if !app.is_null() {
        close_page(page_state((*app).problems_page));
    }
}
