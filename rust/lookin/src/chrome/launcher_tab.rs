//! The Applications tab: the applications a new tab can hold
//! (src/chrome/launcher_tab.h).
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_types::{AppData, VirtualLayout};
use crate::editor::editor::{editor_open_untitled, editor_open_untitled_as};
use crate::editor::editor_notebooks::{editor_move_page_to, editor_remove_page};
use crate::gettext::{tr_static, N_};
use crate::jupyter::ipynb_tab::ipynb_tab_new_untitled;
use crate::notes::notes_actions::notes_new_canvas;
use crate::preview::browser::{browser_available, browser_new_tab_in};
use crate::theme::icons::{file_type_image_new, file_type_image_set, glyph_image_new, glyph_image_set, glyph_label_new};
use crate::theme::theme::theme_add_css;
use crate::widgets::focus_route::{focus_route_mark_focus, focus_route_return, focus_route_return_target};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const LAUNCHER_KEY: &CStr = c"lookin-launcher-tab";
const DOMAIN: &CStr = c"lookinfiles";

// EditorMode
const EDITOR_MODE_NOTEPAD: c_int = 0;
const EDITOR_MODE_VIM: c_int = 1;
const EDITOR_MODE_EMACS: c_int = 2;
const EDITOR_MODE_ORGMODE: c_int = 3;

extern "C" {
    fn g_dgettext(domain: *const c_char, msgid: *const c_char) -> *const c_char;
}

/// _() of a string marked with N_()
unsafe fn gettext_of(s: &CStr) -> *const c_char {
    g_dgettext(DOMAIN.as_ptr(), s.as_ptr())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LaunchKind {
    Web,
    Jupyter,
    Canvas,
    Org,
    Markdown,
    Vim,
    Emacs,
    Notepad,
}

struct LauncherApp {
    id: &'static CStr,
    kind: LaunchKind,
    label: &'static CStr,             // N_()
    desc: &'static CStr,              // N_()
    glyph: Option<&'static CStr>,     // glyph_image_set(), or None
    file_icon: Option<&'static CStr>, // file name of a file-type icon, or None
    missing: Option<&'static CStr>,   // N_(): why it is not available
}

static APPS: [LauncherApp; 8] = [
    LauncherApp { id: c"web", kind: LaunchKind::Web, label: N_(c"Web Browser"), desc: N_(c"Web pages in a tab"),
                  glyph: Some(c"globe"), file_icon: None,
                  missing: Some(N_(c"Needs WebKitGTK 6.0 (WebView2 on Windows)")) },
    LauncherApp { id: c"jupyter", kind: LaunchKind::Jupyter, label: N_(c"Jupyter Notebook"),
                  desc: N_(c"A new notebook in memory, run cell by cell"), glyph: None,
                  file_icon: Some(c"notebook.ipynb"), missing: None },
    LauncherApp { id: c"canvas", kind: LaunchKind::Canvas, label: N_(c"Canvas"),
                  desc: N_(c"A new Canvas note: text boxes and pictures on a page"), glyph: Some(c"canvas"),
                  file_icon: None, missing: None },
    LauncherApp { id: c"org", kind: LaunchKind::Org, label: N_(c"Org-mode"), desc: N_(c"An empty Org-mode document"),
                  glyph: None, file_icon: Some(c"notes.org"), missing: None },
    LauncherApp { id: c"markdown", kind: LaunchKind::Markdown, label: N_(c"Markdown"),
                  desc: N_(c"An empty Markdown document"), glyph: None, file_icon: Some(c"README.md"), missing: None },
    LauncherApp { id: c"vim", kind: LaunchKind::Vim, label: N_(c"Vim"), desc: N_(c"An empty editor tab with the Vim keys"),
                  glyph: Some(c"document-edit"), file_icon: None, missing: None },
    LauncherApp { id: c"emacs", kind: LaunchKind::Emacs, label: N_(c"Emacs"),
                  desc: N_(c"An empty editor tab with the Emacs keys"), glyph: Some(c"document-edit"), file_icon: None,
                  missing: None },
    LauncherApp { id: c"notepad", kind: LaunchKind::Notepad, label: N_(c"Notepad"),
                  desc: N_(c"An empty editor tab with the usual keys"), glyph: Some(c"text-x-generic"),
                  file_icon: None, missing: None },
];

struct LauncherTab {
    app: *mut AppData,
    page: *mut Widget,
    label: *mut Widget, // the tab header, kept while its workspace is hidden
    hidden_at: c_int,   // its position in the preview notebook when hidden
    entry: *mut Widget,
    list: *mut Widget,
    empty: *mut Widget,
    filter: *mut gtk::GtkCustomFilter,
    sel: *mut gtk::GtkSingleSelection,
    query: *mut c_char, // casefolded search text, NULL when empty
}

unsafe fn app_of_id(id: *const c_char) -> Option<&'static LauncherApp> {
    APPS.iter().find(|a| gffi::g_strcmp0(a.id.as_ptr(), id) == 0)
}

fn app_available(a: &LauncherApp) -> bool {
    match a.kind {
        LaunchKind::Web => browser_available() != 0,
        _ => true,
    }
}

unsafe fn app_of_item(item: *mut c_void) -> Option<&'static LauncherApp> {
    if item.is_null() {
        None
    } else {
        app_of_id(gtk::gtk_string_object_get_string(item.cast()))
    }
}

unsafe fn tab_of(page: *mut Widget) -> *mut LauncherTab {
    if page.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(page.cast(), LAUNCHER_KEY.as_ptr()).cast()
    }
}

unsafe extern "C" fn tab_free(data: *mut c_void) {
    let lt = Box::from_raw(data as *mut LauncherTab);
    if !lt.label.is_null() {
        gobject::g_object_unref(lt.label.cast());
    }
    gffi::g_free(lt.query.cast());
}

unsafe fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    theme_add_css(
        c".launcher { background-color: @bg_view; }\
.launcher listview { background: none; }\
.launcher row { padding: 6px 10px; border-radius: 6px; }\
.launcher .launcher-title { color: @fg_strong; }\
.launcher .launcher-desc { color: @fg_subtle; font-size: @size_small; }\
.launcher .launcher-empty { color: @fg_subtle; }"
            .as_ptr(),
    );
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type EntryHandler = unsafe extern "C" fn(*mut gtk::GtkSearchEntry, *mut c_void);
type ActivateHandler = unsafe extern "C" fn(*mut gtk::GtkListView, c_uint, *mut c_void);
type KeyHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType, *mut c_void) -> Gboolean;
type FactoryHandler = unsafe extern "C" fn(*mut gtk::GtkSignalListItemFactory, *mut gtk::GtkListItem, *mut c_void);
type GestureHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, c_double, c_double, *mut c_void);

// --- Closing ---

unsafe fn notebook_of(page: *mut Widget) -> *mut gtk::GtkNotebook {
    gtk::gtk_widget_get_ancestor(page, gtk::gtk_notebook_get_type()).cast()
}

/// Take the page out of its notebook; give_back: the focus goes where it
/// was before the tab (Ctrl+W), else it is left to the tab opened instead
unsafe fn close_page(lt: *mut LauncherTab, give_back: bool) {
    let app = (*lt).app;
    let page: *mut Widget = gobject::g_object_ref((*lt).page.cast()).cast();
    if !notebook_of(page).is_null() {
        let root = gtk::gtk_widget_get_root(page);
        let focus = if !root.is_null() { gtk::gtk_root_get_focus(root) } else { null_mut() };
        let back = if give_back { focus_route_return_target(app, page) } else { null_mut() };
        if !focus.is_null() && gtk::gtk_widget_is_ancestor(focus, page) != 0 {
            gtk::gtk_root_set_focus(root, null_mut());
        }
        editor_remove_page(app, page); // an editor notebook left empty goes
        if give_back {
            focus_route_return(app, back, page);
        }
    }
    gobject::g_object_unref(page.cast());
}

// --- Opening an application ---

unsafe fn open_app(lt: *mut LauncherTab, a: Option<&LauncherApp>) {
    let Some(a) = a else { return };
    if !app_available(a) {
        return;
    }
    let app = (*lt).app;
    let nb = notebook_of((*lt).page);
    if nb.is_null() {
        return;
    }
    gobject::g_object_ref(nb.cast());
    let at = gtk::gtk_notebook_page_num(nb, (*lt).page);
    match a.kind {
        LaunchKind::Web => browser_new_tab_in(app, nb),
        LaunchKind::Jupyter => ipynb_tab_new_untitled(app, nb),
        LaunchKind::Canvas => {
            let canvas = notes_new_canvas(app);
            if !canvas.is_null() {
                editor_move_page_to(app, canvas, nb, -1);
            }
        }
        LaunchKind::Org => {
            editor_open_untitled(app, nb, EDITOR_MODE_ORGMODE);
        }
        LaunchKind::Markdown => {
            editor_open_untitled_as(app, nb, (*app).default_editor_mode, c".md".as_ptr());
        }
        LaunchKind::Vim => {
            editor_open_untitled(app, nb, EDITOR_MODE_VIM);
        }
        LaunchKind::Emacs => {
            editor_open_untitled(app, nb, EDITOR_MODE_EMACS);
        }
        LaunchKind::Notepad => {
            editor_open_untitled(app, nb, EDITOR_MODE_NOTEPAD);
        }
    }
    // The new tab takes the place of this one
    let cur = gtk::gtk_notebook_get_current_page(nb);
    let mut opened = if cur >= 0 { gtk::gtk_notebook_get_nth_page(nb, cur) } else { null_mut() };
    if opened == (*lt).page {
        opened = null_mut(); // nothing opened
    }
    if !opened.is_null() {
        gobject::g_object_ref(opened.cast());
    }
    if !opened.is_null() && at >= 0 {
        gtk::gtk_notebook_reorder_child(nb, opened, at);
    }
    gobject::g_object_unref(nb.cast());
    close_page(lt, false); // lt is freed
    let root = if !opened.is_null() { gtk::gtk_widget_get_root(opened) } else { null_mut() };
    if !root.is_null() && gtk::gtk_root_get_focus(root).is_null() {
        gtk::gtk_widget_child_focus(opened, gtk::GTK_DIR_TAB_FORWARD);
    }
    if !opened.is_null() {
        gobject::g_object_unref(opened.cast());
    }
}

unsafe fn open_selected(lt: *mut LauncherTab) {
    open_app(lt, app_of_item(gtk::gtk_single_selection_get_selected_item((*lt).sel).cast()));
}

// --- The list ---

unsafe fn contains_folded(text: *const c_char, query: *const c_char) -> bool {
    let folded = gffi::g_utf8_casefold(text, -1);
    let found = !libc::strstr(folded, query).is_null();
    gffi::g_free(folded.cast());
    found
}

unsafe extern "C" fn filter_func(item: *mut gobject::GObject, data: *mut c_void) -> Gboolean {
    let lt = data as *mut LauncherTab;
    let Some(a) = app_of_item(item.cast()) else { return FALSE };
    if (*lt).query.is_null() {
        return TRUE;
    }
    let q = (*lt).query;
    (contains_folded(gettext_of(a.label), q) || contains_folded(gettext_of(a.desc), q) || contains_folded(a.id.as_ptr(), q))
        as Gboolean
}

unsafe extern "C" fn on_search_changed(entry: *mut gtk::GtkSearchEntry, data: *mut c_void) {
    let lt = data as *mut LauncherTab;
    let text = gtk::gtk_editable_get_text(entry.cast());
    let stripped = gffi::g_strchomp(gffi::g_strchug(gffi::g_strdup(if text.is_null() { c"".as_ptr() } else { text })));
    gffi::g_free((*lt).query.cast());
    (*lt).query = null_mut();
    if *stripped != 0 {
        (*lt).query = gffi::g_utf8_casefold(stripped, -1);
    }
    gffi::g_free(stripped.cast());
    gtk::gtk_filter_changed((*lt).filter.cast(), gtk::GTK_FILTER_CHANGE_DIFFERENT);
    let n = gio::g_list_model_get_n_items((*lt).sel.cast());
    gtk::gtk_widget_set_visible((*lt).empty, (n == 0) as Gboolean);
    if n > 0 {
        gtk::gtk_single_selection_set_selected((*lt).sel, 0);
        gtk::gtk_list_view_scroll_to((*lt).list.cast(), 0, gtk::GTK_LIST_SCROLL_NONE, null_mut());
    }
}

unsafe extern "C" fn on_entry_activate(_entry: *mut gtk::GtkSearchEntry, data: *mut c_void) {
    open_selected(data.cast());
}

unsafe extern "C" fn on_list_activate(_list: *mut gtk::GtkListView, position: c_uint, data: *mut c_void) {
    let lt = data as *mut LauncherTab;
    let item = gio::g_list_model_get_item((*lt).sel.cast(), position);
    let a = app_of_item(item.cast());
    if !item.is_null() {
        gobject::g_object_unref(item.cast()); // the string list keeps it
    }
    open_app(lt, a);
}

/// Up / Down / Page Up / Page Down from the search field move in the list,
/// Escape closes the tab
unsafe extern "C" fn on_entry_key(_ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                  state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let lt = data as *mut LauncherTab;
    if state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK) != 0 {
        return FALSE;
    }
    if keyval == gdk::GDK_KEY_Escape as c_uint {
        close_page(lt, true);
        return TRUE;
    }
    let step: c_int = match keyval as c_int {
        gdk::GDK_KEY_Down | gdk::GDK_KEY_KP_Down => 1,
        gdk::GDK_KEY_Up | gdk::GDK_KEY_KP_Up => -1,
        gdk::GDK_KEY_Page_Down | gdk::GDK_KEY_KP_Page_Down => 5,
        gdk::GDK_KEY_Page_Up | gdk::GDK_KEY_KP_Page_Up => -5,
        _ => return FALSE,
    };
    let n = gio::g_list_model_get_n_items((*lt).sel.cast()) as c_int;
    if n == 0 {
        return TRUE;
    }
    let sel = gtk::gtk_single_selection_get_selected((*lt).sel);
    let pos = if sel == gtk::GTK_INVALID_LIST_POSITION { 0 } else { sel as c_int + step };
    let pos = pos.clamp(0, n - 1);
    gtk::gtk_single_selection_set_selected((*lt).sel, pos as c_uint);
    gtk::gtk_list_view_scroll_to((*lt).list.cast(), pos as c_uint, gtk::GTK_LIST_SCROLL_NONE, null_mut());
    TRUE
}

unsafe extern "C" fn on_row_setup(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, _data: *mut c_void) {
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 10);
    let glyph = glyph_image_new(c"text-x-generic".as_ptr());
    let file_icon = file_type_image_new();
    gtk::gtk_widget_set_valign(glyph, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_valign(file_icon, gtk::GTK_ALIGN_CENTER);
    let texts = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    let title = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(title.cast(), 0.0);
    gtk::gtk_widget_add_css_class(title, c"launcher-title".as_ptr());
    let desc = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(desc.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(desc.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_add_css_class(desc, c"launcher-desc".as_ptr());
    gtk::gtk_box_append(texts.cast(), title);
    gtk::gtk_box_append(texts.cast(), desc);
    gtk::gtk_box_append(row.cast(), glyph);
    gtk::gtk_box_append(row.cast(), file_icon);
    gtk::gtk_box_append(row.cast(), texts);
    gobject::g_object_set_data(row.cast(), c"glyph".as_ptr(), glyph.cast());
    gobject::g_object_set_data(row.cast(), c"file-icon".as_ptr(), file_icon.cast());
    gobject::g_object_set_data(row.cast(), c"title".as_ptr(), title.cast());
    gobject::g_object_set_data(row.cast(), c"desc".as_ptr(), desc.cast());
    gtk::gtk_list_item_set_child(item, row);
}

unsafe fn row_child(row: *mut Widget, key: &CStr) -> *mut Widget {
    gobject::g_object_get_data(row.cast(), key.as_ptr()).cast()
}

unsafe extern "C" fn on_row_bind(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, _data: *mut c_void) {
    let row = gtk::gtk_list_item_get_child(item);
    let a = app_of_item(gtk::gtk_list_item_get_item(item).cast());
    let Some(a) = a else { return };
    if row.is_null() {
        return;
    }
    let glyph = row_child(row, c"glyph");
    let file_icon = row_child(row, c"file-icon");
    if let Some(f) = a.file_icon {
        file_type_image_set(file_icon, f.as_ptr(), FALSE);
    } else {
        glyph_image_set(glyph, a.glyph.map_or(null(), CStr::as_ptr));
    }
    gtk::gtk_widget_set_visible(file_icon, a.file_icon.is_some() as Gboolean);
    gtk::gtk_widget_set_visible(glyph, a.file_icon.is_none() as Gboolean);
    let available = app_available(a);
    gtk::gtk_label_set_text(row_child(row, c"title").cast(), gettext_of(a.label));
    let desc = match a.missing {
        Some(m) if !available => gettext_of(m),
        _ => gettext_of(a.desc),
    };
    gtk::gtk_label_set_text(row_child(row, c"desc").cast(), desc);
    gtk::gtk_widget_set_sensitive(row, available as Gboolean);
}

// --- The tab ---

unsafe extern "C" fn on_label_middle_click(gesture: *mut gtk::GtkGestureClick, _n: c_int, _x: c_double, _y: c_double,
                                           data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    let lt = tab_of(data.cast());
    if !lt.is_null() {
        close_page(lt, true);
    }
}

/// # Safety
/// `app` NULL or the application, `nb` NULL or a notebook.
#[no_mangle]
pub unsafe extern "C" fn launcher_tab_open(app: *mut AppData, nb: *mut gtk::GtkNotebook) {
    if app.is_null() || nb.is_null() {
        return;
    }
    ensure_css();
    let lt = Box::into_raw(Box::new(LauncherTab {
        app,
        page: null_mut(),
        label: null_mut(),
        hidden_at: 0,
        entry: null_mut(),
        list: null_mut(),
        empty: null_mut(),
        filter: null_mut(),
        sel: null_mut(),
        query: null_mut(),
    }));

    let page = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 8);
    gtk::gtk_widget_add_css_class(page, c"launcher".as_ptr());
    gtk::gtk_widget_set_hexpand(page, TRUE);
    gtk::gtk_widget_set_vexpand(page, TRUE);
    (*lt).page = page;
    gobject::g_object_set_data_full(page.cast(), LAUNCHER_KEY.as_ptr(), lt.cast(), Some(tab_free));

    let entry = gtk::gtk_search_entry_new();
    gtk::gtk_search_entry_set_search_delay(entry.cast(), 0);
    gtk::gtk_search_entry_set_placeholder_text(entry.cast(), tr_static("Search the applications"));
    gtk::gtk_widget_set_margin_top(entry, 12);
    gtk::gtk_widget_set_margin_start(entry, 12);
    gtk::gtk_widget_set_margin_end(entry, 12);
    (*lt).entry = entry;
    connect(entry.cast(), c"search-changed", on_search_changed as EntryHandler as *const (), lt.cast());
    connect(entry.cast(), c"activate", on_entry_activate as EntryHandler as *const (), lt.cast());
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", on_entry_key as KeyHandler as *const (), lt.cast());
    gtk::gtk_widget_add_controller(entry, keys);
    gtk::gtk_box_append(page.cast(), entry);

    let ids = gtk::gtk_string_list_new(null());
    for a in APPS.iter() {
        gtk::gtk_string_list_append(ids, a.id.as_ptr());
    }
    (*lt).filter = gtk::gtk_custom_filter_new(Some(filter_func), lt.cast(), None);
    let filtered = gtk::gtk_filter_list_model_new(ids.cast(), (*lt).filter.cast());
    (*lt).sel = gtk::gtk_single_selection_new(filtered.cast());
    gtk::gtk_single_selection_set_autoselect((*lt).sel, TRUE);
    let factory = gtk::gtk_signal_list_item_factory_new();
    connect(factory.cast(), c"setup", on_row_setup as FactoryHandler as *const (), lt.cast());
    connect(factory.cast(), c"bind", on_row_bind as FactoryHandler as *const (), lt.cast());
    let list = gtk::gtk_list_view_new((*lt).sel.cast(), factory);
    gtk::gtk_list_view_set_single_click_activate(list.cast(), TRUE);
    gtk::gtk_widget_set_focusable(list, FALSE);
    (*lt).list = list;
    connect(list.cast(), c"activate", on_list_activate as ActivateHandler as *const (), lt.cast());

    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), list);
    gtk::gtk_widget_set_vexpand(scroll, TRUE);
    gtk::gtk_widget_set_margin_start(scroll, 6);
    gtk::gtk_widget_set_margin_end(scroll, 6);
    gtk::gtk_box_append(page.cast(), scroll);

    let empty = gtk::gtk_label_new(tr_static("No application matches"));
    (*lt).empty = empty;
    gtk::gtk_widget_add_css_class(empty, c"launcher-empty".as_ptr());
    gtk::gtk_widget_set_visible(empty, FALSE);
    gtk::gtk_widget_set_margin_bottom(empty, 12);
    gtk::gtk_box_append(page.cast(), empty);

    // Tab header: icon and name; closed with Ctrl+W or a middle click
    let label = glyph_label_new(c"view-grid".as_ptr(), tr_static("Applications"));
    let mclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(mclick.cast(), gdk::GDK_BUTTON_MIDDLE as c_uint);
    connect(mclick.cast(), c"released", on_label_middle_click as GestureHandler as *const (), page.cast());
    gtk::gtk_widget_add_controller(label, mclick.cast());
    (*lt).label = gobject::g_object_ref(label.cast()).cast();

    let idx = gtk::gtk_notebook_append_page(nb, page, label);
    gtk::gtk_notebook_set_tab_reorderable(nb, page, TRUE);
    gtk::gtk_notebook_set_tab_detachable(nb, page, TRUE);
    gtk::gtk_notebook_set_current_page(nb, idx);
    focus_route_mark_focus(entry);
    gtk::gtk_widget_grab_focus(entry);
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn launcher_tab_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return FALSE;
    }
    let mut lt: *mut LauncherTab = null_mut();
    let focus = if !(*app).window.is_null() { gtk::gtk_window_get_focus((*app).window.cast()) } else { null_mut() };
    let mut w = focus;
    while !w.is_null() && lt.is_null() {
        lt = tab_of(w);
        w = gtk::gtk_widget_get_parent(w);
    }
    if lt.is_null() && !(*app).notebook.is_null() {
        let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
        let cur = gtk::gtk_notebook_get_current_page(nb);
        let page = if cur >= 0 { gtk::gtk_notebook_get_nth_page(nb, cur) } else { null_mut() };
        lt = tab_of(page);
        if !lt.is_null() && gtk::gtk_widget_get_mapped(page) == 0 {
            lt = null_mut();
        }
    }
    if lt.is_null() {
        return FALSE;
    }
    close_page(lt, true);
    TRUE
}

/// The Applications tabs of the preview notebook, in their order
unsafe fn preview_pages(app: *mut AppData) -> Vec<*mut Widget> {
    let mut pages = Vec::new();
    if (*app).notebook.is_null() {
        return pages;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    for i in 0..gtk::gtk_notebook_get_n_pages(nb) {
        let page = gtk::gtk_notebook_get_nth_page(nb, i);
        if !tab_of(page).is_null() {
            pages.push(page);
        }
    }
    pages
}

/// Take the page out of the preview notebook: an owned ref
unsafe fn detach_page(lt: *mut LauncherTab) -> *mut Widget {
    let page: *mut Widget = gobject::g_object_ref((*lt).page.cast()).cast();
    let nb = notebook_of(page);
    if !nb.is_null() {
        let root = gtk::gtk_widget_get_root(page);
        let focus = if !root.is_null() { gtk::gtk_root_get_focus(root) } else { null_mut() };
        if !focus.is_null() && gtk::gtk_widget_is_ancestor(focus, page) != 0 {
            gtk::gtk_root_set_focus(root, null_mut());
        }
        (*lt).hidden_at = gtk::gtk_notebook_page_num(nb, page);
        gtk::gtk_notebook_remove_page(nb, (*lt).hidden_at);
    }
    page
}

unsafe extern "C" fn unref(p: *mut c_void) {
    gobject::g_object_unref(p.cast());
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
#[no_mangle]
pub unsafe extern "C" fn launcher_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let pages = preview_pages(app);
    if !pages.is_empty() && (*ws).launcher_pages.is_null() {
        (*ws).launcher_pages = gffi::g_ptr_array_new_with_free_func(Some(unref)).cast();
    }
    for page in pages {
        gffi::g_ptr_array_add((*ws).launcher_pages.cast(), detach_page(tab_of(page)).cast());
    }
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
#[no_mangle]
pub unsafe extern "C" fn launcher_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).launcher_pages.is_null() {
        return;
    }
    let pages: *mut gffi::GPtrArray = (*ws).launcher_pages.cast();
    (*ws).launcher_pages = null_mut();
    if !(*app).notebook.is_null() {
        let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
        for i in 0..(*pages).len {
            let page = *(*pages).pdata.add(i as usize) as *mut Widget;
            let lt = tab_of(page);
            if lt.is_null() || (*lt).label.is_null() {
                continue;
            }
            let at = (*lt).hidden_at.min(gtk::gtk_notebook_get_n_pages(nb));
            gtk::gtk_notebook_insert_page(nb, page, (*lt).label, at);
            gtk::gtk_notebook_set_tab_reorderable(nb, page, TRUE);
            gtk::gtk_notebook_set_tab_detachable(nb, page, TRUE);
        }
    }
    gffi::g_ptr_array_unref(pages);
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
#[no_mangle]
pub unsafe extern "C" fn launcher_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    if (*app).current_ws >= 0
        && (*app).current_ws < (*app).num_workspaces
        && ws == std::ptr::addr_of_mut!((&mut (*app).workspaces)[(*app).current_ws as usize])
    {
        for page in preview_pages(app) {
            gobject::g_object_unref(detach_page(tab_of(page)).cast());
        }
    }
    if !(*ws).launcher_pages.is_null() {
        let p = (*ws).launcher_pages;
        (*ws).launcher_pages = null_mut();
        gffi::g_ptr_array_unref(p.cast());
    }
}
