//! Quick open (search/quick_open.rs): Ctrl+P; Emacs C-x C-f. An
//! AppDialog listing every file of the project (its git repository, else
//! the explorer's directory), read in a worker thread with
//! code_index_all_files(), filtered by fuzzy matching as you type; with
//! nothing typed, the recently opened files come first. Enter shows the
//! file in the explorer (preview), Ctrl+Enter opens it in an editor tab.
//! Alt+R: the recent folders, then the recent files, in the same dialog.
//!
//! Written on the C API of GTK, as the C was.

use crate::editor::editor::editor_open_file;
use crate::explorer::file_list_nav::{reload_directory, reveal_path_in_tree};
use crate::explorer::nav_history::{nav_history_file_opened, nav_history_recent};
use crate::core::remote_path::remote_path_display_name;
use crate::explorer::tree_nav::explorer_set_view;
use crate::workspace::session_store::RecentList;
use crate::code::code_index::{code_index_all_files, code_index_project_root};
use crate::core::app_events::{app_emit, app_layout_begin, app_notice, APP_EVENT_CHROME_CHANGED,
                              APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::AppData;
use crate::core::vfs::{vfs_file_test, vfs_is_remote};
use crate::gettext::tr_static;
use crate::glib::{cstr, printf_s, printf_u, strdup};
use crate::search::fuzzy_match::{fuzzy_match_positions, fuzzy_match_score};
use crate::search::remote_search::remote_search_all_files;
use crate::theme::icons::{file_type_image_new, file_type_image_set};
use crate::theme::palette::{color_bytes, PAL_ACCENT_FG, PAL_FG_SUBTLE};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_is_open, app_dialog_new_empty, app_dialog_present, app_dialog_response,
                             app_dialog_set_default_response, app_dialog_set_width};
use crate::widgets::focus_route::focus_route_focus_page;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const RESPONSE_SHOW: c_int = 1;
const RESPONSE_EDIT: c_int = 2;
const MAX_SHOWN: usize = 200;
// AppResponse of dialog.h
use crate::widgets::dialog::APP_RESPONSE_CANCEL;
use crate::core::app_types::SIDEBAR_VIEW_FILES;
const G_FILE_TEST_EXISTS: c_int = gtk4::glib::ffi::G_FILE_TEST_EXISTS as c_int;
use crate::code::code_index::CODE_INDEX_MAX_FILES;

struct Picker {
    app: *mut AppData,
    dialog: *mut Widget,
    entry: *mut Widget,
    list: *mut Widget,
    note: *mut Widget,
    shown: *mut gtk::GtkStringList, // relative paths of the best matches
    selection: *mut gtk::GtkSingleSelection,
    cancellable: *mut gio::GCancellable,
    root: *mut c_char,
    files: Option<Vec<CString>>, // relative paths (recent: absolute), None while loading
    truncated: bool,
    query: CString,
    recent_mode: bool,                   // Alt+R: recent folders and files
    folders: Option<HashSet<Vec<u8>>>,   // recent mode: the entries that are folders
    recent_rank: Option<HashMap<Vec<u8>, c_int>>, // project mode: relative path -> 1 + rank in the recent files
}

/// A C string of bytes taken from a C string (no NUL inside)
fn cs(b: &[u8]) -> CString {
    CString::new(b).unwrap_or_default()
}

unsafe extern "C" fn picker_free(data: *mut c_void) {
    let p = Box::from_raw(data as *mut Picker);
    gio::g_cancellable_cancel(p.cancellable);
    gobject::g_object_unref(p.cancellable.cast());
    gffi::g_free(p.root.cast());
}

unsafe fn update_note(p: &Picker, matches: c_uint) {
    let text: Vec<u8> = match &p.files {
        None => cstr(tr_static("Listing the project files…")).unwrap_or_default().to_vec(),
        Some(files) if p.recent_mode => printf_u(
            CStr::from_ptr(tr_static("%1$u of %2$u recent places · Enter opens a folder or shows a file, \
                                      Ctrl+Enter edits a file")),
            &[matches, files.len() as u32],
        ),
        Some(files) => printf_u(
            CStr::from_ptr(if p.truncated {
                tr_static("%1$u of %2$u files (list cut) · Enter shows it, Ctrl+Enter edits it")
            } else {
                tr_static("%1$u of %2$u files · Enter shows it, Ctrl+Enter edits it")
            }),
            &[matches, files.len() as u32],
        ),
    };
    let text = strdup(&text);
    gtk::gtk_label_set_text(p.note.cast(), text);
    gffi::g_free(text.cast());
}

/// Best matches of the query, best first
unsafe fn refilter(p: &mut Picker) {
    let Some(files) = &p.files else {
        update_note(p, 0);
        return;
    };
    let empty = p.query.as_bytes().is_empty();
    let mut scored: Vec<(c_int, usize)> = Vec::new();
    for (i, path) in files.iter().enumerate() {
        let mut score = fuzzy_match_score(p.query.as_bytes(), path.as_bytes());
        if score < 0 {
            continue;
        }
        if empty && p.recent_mode {
            score = 0; // most recent first: the list order
        } else if empty {
            if let Some(ranks) = &p.recent_rank {
                // Nothing typed: the recently opened files first
                let rank = ranks.get(path.as_bytes()).copied().unwrap_or(0);
                if rank > 0 {
                    score = c_int::MAX / 2 - rank;
                }
            }
        }
        scored.push((score, i));
    }
    // compare_scored: the best score first, then the order of the list (a total order: stable)
    scored.sort_by(|x, y| y.0.cmp(&x.0).then(x.1.cmp(&y.1)));
    let n = scored.len().min(MAX_SHOWN);
    let mut paths: Vec<*const c_char> = scored[..n].iter().map(|&(_, i)| files[i].as_ptr()).collect();
    paths.push(std::ptr::null());
    let old = gio::g_list_model_get_n_items(p.shown.cast());
    gtk::gtk_string_list_splice(p.shown, 0, old, paths.as_ptr());
    if n > 0 {
        gtk::gtk_single_selection_set_selected(p.selection, 0);
        gtk::gtk_list_view_scroll_to(p.list.cast(), 0, gtk::GTK_LIST_SCROLL_NONE, null_mut());
    }
    update_note(p, scored.len() as c_uint);
}

unsafe extern "C" fn on_search_changed(entry: *mut gtk::GtkSearchEntry, data: *mut c_void) {
    let p = &mut *(data as *mut Picker);
    p.query = cs(cstr(gtk::gtk_editable_get_text(entry.cast())).unwrap_or_default());
    refilter(p);
}

// Listing the project in a worker

struct Listing {
    picker: *mut Picker, // only touched when not cancelled
    cancellable: *mut gio::GCancellable,
    root: *mut c_char,
    files: Option<Vec<CString>>,
    truncated: Gboolean,
}

unsafe extern "C" fn listing_free(data: *mut c_void) {
    let l = Box::from_raw(data as *mut Listing);
    gobject::g_object_unref(l.cancellable.cast());
    gffi::g_free(l.root.cast());
}

unsafe extern "C" fn listing_thread(_task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                    cancellable: *mut gio::GCancellable) {
    let l = &mut *(data as *mut Listing);
    // A remote machine's files: listed there (git ls-files or find)
    let mut abs = if vfs_is_remote(cstr(l.root).unwrap_or_default()) {
        let cancel: Option<gtk4::gio::Cancellable> = gtk4::glib::translate::from_glib_none(cancellable);
        match remote_search_all_files(cstr(l.root).unwrap_or_default(), CODE_INDEX_MAX_FILES, cancel.as_ref()) {
            Ok((paths, truncated)) => {
                l.truncated = truncated as Gboolean;
                crate::glib::ptr_array_from(&paths.iter().map(|p| strdup(p)).collect::<Vec<_>>(), gffi::g_free)
                    .cast::<gffi::GPtrArray>()
            }
            Err(_) => null_mut(),
        }
    } else {
        code_index_all_files(l.root, cancellable.cast(), &mut l.truncated) as *mut gffi::GPtrArray
    };
    if abs.is_null() {
        abs = gffi::g_ptr_array_new_with_free_func(Some(gffi::g_free)); // could not run: nothing to pick
    }
    let root = cstr(l.root).unwrap_or_default();
    let n = root.len();
    let mut files = Vec::with_capacity((*abs).len as usize);
    for i in 0..(*abs).len as usize {
        let path = cstr(*(*abs).pdata.add(i) as *const c_char).unwrap_or_default();
        let under = path.len() > n && path.starts_with(root) && path[n] == b'/';
        files.push(cs(if under { &path[n + 1..] } else { path }));
    }
    gffi::g_ptr_array_unref(abs);
    l.files = Some(files);
}

unsafe extern "C" fn listing_done(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let l = &mut *(gio::g_task_get_task_data(res.cast()) as *mut Listing);
    if gio::g_cancellable_is_cancelled(l.cancellable) != 0 {
        return; // the dialog is gone
    }
    let p = &mut *l.picker;
    p.files = l.files.take();
    p.truncated = l.truncated != 0;
    // Recent files of this project, by rank
    let mut ranks = HashMap::new();
    let recent = &*nav_history_recent(p.app);
    let root = cstr(p.root).unwrap_or_default();
    let n = root.len();
    for i in 0..(*recent.files).len as usize {
        let path = cstr(*(*recent.files).pdata.add(i) as *const c_char).unwrap_or_default();
        if path.len() > n && path.starts_with(root) && path[n] == b'/' {
            ranks.insert(path[n + 1..].to_vec(), i as c_int + 1);
        }
    }
    p.recent_rank = Some(ranks);
    refilter(p);
}

// Rows

/// text[from..to) as markup, the bytes at positions in bold accent
unsafe fn append_highlighted(out: &mut Vec<u8>, text: &[u8], from: usize, to: usize, positions: Option<&[usize]>) {
    let accent = color_bytes(PAL_ACCENT_FG);
    let mut c = from;
    while c < to {
        // g_utf8_find_next_char(), bounded by to
        let mut next = c + 1;
        while next < to && (text[next] & 0xc0) == 0x80 {
            next += 1;
        }
        let hit = positions.unwrap_or_default().iter().any(|&q| q >= c && q < next);
        let esc = gffi::g_markup_escape_text(text.as_ptr().add(c).cast(), (next - c) as isize);
        let esc_b = cstr(esc).unwrap_or_default();
        if hit {
            out.extend_from_slice(b"<span foreground=\"");
            out.extend_from_slice(&accent);
            out.extend_from_slice(b"\"><b>");
            out.extend_from_slice(esc_b);
            out.extend_from_slice(b"</b></span>");
        } else {
            out.extend_from_slice(esc_b);
        }
        gffi::g_free(esc.cast());
        c = next;
    }
}

unsafe extern "C" fn on_setup(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, _data: *mut c_void) {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_set_margin_start(bx, 6);
    gtk::gtk_widget_set_margin_end(bx, 6);
    gtk::gtk_box_append(bx.cast(), file_type_image_new());
    let label = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_START);
    gtk::gtk_widget_set_hexpand(label, TRUE);
    gtk::gtk_box_append(bx.cast(), label);
    gtk::gtk_list_item_set_child(item, bx);
}

/// File-type icon, then "name  folder", the matched characters
/// highlighted. Folders get the folder glyph: in this flat list they need
/// one.
unsafe extern "C" fn on_bind(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, data: *mut c_void) {
    let p = &*(data as *const Picker);
    let rel_p = gtk::gtk_string_object_get_string(gtk::gtk_list_item_get_item(item).cast());
    let rel = cstr(rel_p).unwrap_or_default();
    let pos = if !p.query.as_bytes().is_empty() { fuzzy_match_positions(p.query.as_bytes(), rel) } else { None };
    let base = rel.iter().rposition(|&c| c == b'/').map_or(0, |i| i + 1);
    let len = rel.len();

    let row = gtk::gtk_list_item_get_child(item);
    let is_folder = p.folders.as_ref().is_some_and(|f| f.contains(rel));
    file_type_image_set(gtk::gtk_widget_get_first_child(row), rel_p.add(base), is_folder as c_int);
    let mut markup = Vec::new();
    append_highlighted(&mut markup, rel, base, len, pos.as_deref());
    if base > 0 {
        markup.extend_from_slice(b"  <span foreground=\"");
        markup.extend_from_slice(&color_bytes(PAL_FG_SUBTLE));
        markup.extend_from_slice(b"\">");
        append_highlighted(&mut markup, rel, 0, base - 1, pos.as_deref());
        markup.extend_from_slice(b"</span>");
    }
    let m = strdup(&markup);
    gtk::gtk_label_set_markup(gtk::gtk_widget_get_last_child(row).cast(), m);
    gffi::g_free(m.cast());
}

// Choosing

/// Show the preview panel if hidden, switch to its Preview tab and focus it
unsafe fn focus_preview_tab(app: *mut AppData) {
    let a = &mut *app;
    if !a.viewer_box.is_null() && gtk::gtk_widget_get_visible(a.viewer_box) == 0 {
        app_layout_begin(app);
        gtk::gtk_widget_set_visible(a.viewer_box, TRUE);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    if a.notebook.is_null() {
        return;
    }
    gtk::gtk_notebook_set_current_page(a.notebook.cast(), 0);
    focus_route_focus_page(app, gtk::gtk_notebook_get_nth_page(a.notebook.cast(), 0));
}

unsafe fn choose(pp: *mut Picker, edit: bool) {
    let p = &*pp;
    let obj = gtk::gtk_single_selection_get_selected_item(p.selection);
    if obj.is_null() {
        return;
    }
    let rel_p = gtk::gtk_string_object_get_string(obj.cast());
    let path = if gffi::g_path_is_absolute(rel_p) != 0 || p.root.is_null() {
        gffi::g_strdup(rel_p)
    } else {
        gffi::g_build_filename(p.root, rel_p, std::ptr::null::<c_char>())
    };
    let app = p.app;
    let is_folder = p.folders.as_ref().is_some_and(|f| f.contains(cstr(rel_p).unwrap_or_default()));
    app_dialog_destroy(p.dialog.cast()); // frees p, and rel
    if !vfs_file_test(crate::glib::cstr(path).unwrap_or_default(), G_FILE_TEST_EXISTS) {
        let msg = strdup(&printf_s(CStr::from_ptr(tr_static("“%s” no longer exists")), cstr(path).unwrap_or_default()));
        app_notice(app, msg, FALSE);
        gffi::g_free(msg.cast());
        gffi::g_free(path.cast());
        return;
    }
    if is_folder {
        // A recent folder becomes the explorer's folder
        explorer_set_view(app, SIDEBAR_VIEW_FILES);
        reload_directory(app, path);
        if !(*app).tree_view.is_null() {
            gtk::gtk_widget_grab_focus((*app).tree_view);
        }
        gffi::g_free(path.cast());
        return;
    }
    nav_history_file_opened(app, path);
    reveal_path_in_tree(app, path);
    if edit {
        let name = gffi::g_path_get_basename(path);
        editor_open_file(app, name, path);
        gffi::g_free(name.cast());
    } else {
        focus_preview_tab(app);
    }
    gffi::g_free(path.cast());
}

unsafe extern "C" fn on_response(dialog: *mut c_void, response: c_int, data: *mut c_void) {
    if response == RESPONSE_SHOW || response == RESPONSE_EDIT {
        choose(data as *mut Picker, response == RESPONSE_EDIT);
        return;
    }
    app_dialog_destroy(dialog);
}

unsafe extern "C" fn on_activate_row(_view: *mut gtk::GtkListView, position: c_uint, data: *mut c_void) {
    let p = data as *mut Picker;
    gtk::gtk_single_selection_set_selected((*p).selection, position);
    choose(p, false);
}

unsafe fn move_selection(p: &Picker, delta: c_int) {
    let n = gio::g_list_model_get_n_items(p.shown.cast());
    if n == 0 {
        return;
    }
    let cur = gtk::gtk_single_selection_get_selected(p.selection);
    let next = if cur == gtk::GTK_INVALID_LIST_POSITION { 0 } else { (cur as c_int).wrapping_add(delta) };
    let next = next.clamp(0, n as c_int - 1);
    gtk::gtk_single_selection_set_selected(p.selection, next as c_uint);
    gtk::gtk_list_view_scroll_to(p.list.cast(), next as c_uint, gtk::GTK_LIST_SCROLL_NONE, null_mut());
}

/// Keys of the entry: Up / Down (also Ctrl+N / Ctrl+P, Ctrl+J / Ctrl+K),
/// Page Up / Down move in the list; Enter shows, Ctrl+Enter edits; Escape
/// cancels (the search entry would otherwise swallow it)
unsafe extern "C" fn on_entry_key(_ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                  state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let pp = data as *mut Picker;
    let p = &*pp;
    let ctrl_down = (state & gdk::GDK_CONTROL_MASK) != 0;
    match keyval as c_int {
        gdk::GDK_KEY_Down | gdk::GDK_KEY_KP_Down => {
            move_selection(p, 1);
            return TRUE;
        }
        gdk::GDK_KEY_Up | gdk::GDK_KEY_KP_Up => {
            move_selection(p, -1);
            return TRUE;
        }
        gdk::GDK_KEY_Page_Down | gdk::GDK_KEY_KP_Page_Down => {
            move_selection(p, 10);
            return TRUE;
        }
        gdk::GDK_KEY_Page_Up | gdk::GDK_KEY_KP_Page_Up => {
            move_selection(p, -10);
            return TRUE;
        }
        gdk::GDK_KEY_Return | gdk::GDK_KEY_KP_Enter | gdk::GDK_KEY_ISO_Enter => {
            choose(pp, ctrl_down);
            return TRUE;
        }
        gdk::GDK_KEY_Escape => {
            app_dialog_response(p.dialog.cast(), APP_RESPONSE_CANCEL);
            return TRUE;
        }
        _ => {}
    }
    if ctrl_down {
        match gdk::gdk_keyval_to_lower(keyval) as c_int {
            gdk::GDK_KEY_n | gdk::GDK_KEY_j => {
                move_selection(p, 1);
                return TRUE;
            }
            gdk::GDK_KEY_p | gdk::GDK_KEY_k => {
                move_selection(p, -1);
                return TRUE;
            }
            _ => {}
        }
    }
    FALSE
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type SearchHandler = unsafe extern "C" fn(*mut gtk::GtkSearchEntry, *mut c_void);
type KeyHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType,
                                       *mut c_void) -> Gboolean;
type FactoryHandler = unsafe extern "C" fn(*mut gtk::GtkSignalListItemFactory, *mut gtk::GtkListItem, *mut c_void);
type ActivateHandler = unsafe extern "C" fn(*mut gtk::GtkListView, c_uint, *mut c_void);
type ResponseHandler = unsafe extern "C" fn(*mut c_void, c_int, *mut c_void);

/// The dialog, its list empty
unsafe fn picker_new(app: *mut AppData, title: *const c_char, placeholder: *const c_char) -> *mut Picker {
    let pp = Box::into_raw(Box::new(Picker {
        app,
        dialog: null_mut(),
        entry: null_mut(),
        list: null_mut(),
        note: null_mut(),
        shown: null_mut(),
        selection: null_mut(),
        cancellable: gio::g_cancellable_new(),
        root: null_mut(),
        files: None,
        truncated: false,
        query: CString::default(),
        recent_mode: false,
        folders: None,
        recent_rank: None,
    }));
    let p = &mut *pp;
    p.dialog = app_dialog_new_empty(title, (*app).window);
    app_dialog_add_button(p.dialog.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    app_dialog_add_button(p.dialog.cast(), tr_static("_Edit"), RESPONSE_EDIT);
    app_dialog_add_button(p.dialog.cast(), tr_static("_Open"), RESPONSE_SHOW);
    app_dialog_set_width(p.dialog.cast(), 640);
    app_dialog_set_default_response(p.dialog.cast(), RESPONSE_SHOW);
    let area = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_margin_top(area, 14);
    gtk::gtk_widget_set_margin_bottom(area, 14);
    gtk::gtk_widget_set_margin_start(area, 16);
    gtk::gtk_widget_set_margin_end(area, 16);
    gtk::gtk_box_append(app_dialog_get_content_area(p.dialog.cast()).cast(), area);

    p.entry = gtk::gtk_search_entry_new();
    gtk::gtk_search_entry_set_placeholder_text(p.entry.cast(), placeholder);
    gtk::gtk_search_entry_set_search_delay(p.entry.cast(), 60);
    connect(p.entry.cast(), c"search-changed",
            std::mem::transmute::<SearchHandler, unsafe extern "C" fn()>(on_search_changed), pp.cast());
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", std::mem::transmute::<KeyHandler, unsafe extern "C" fn()>(on_entry_key),
            pp.cast());
    gtk::gtk_widget_add_controller(p.entry, keys);
    gtk::gtk_box_append(area.cast(), p.entry);

    p.shown = gtk::gtk_string_list_new(std::ptr::null());
    p.selection = gtk::gtk_single_selection_new(p.shown.cast()); // takes p.shown
    let factory = gtk::gtk_signal_list_item_factory_new();
    connect(factory.cast(), c"setup", std::mem::transmute::<FactoryHandler, unsafe extern "C" fn()>(on_setup),
            pp.cast());
    connect(factory.cast(), c"bind", std::mem::transmute::<FactoryHandler, unsafe extern "C" fn()>(on_bind),
            pp.cast());
    p.list = gtk::gtk_list_view_new(p.selection.cast(), factory);
    connect(p.list.cast(), c"activate",
            std::mem::transmute::<ActivateHandler, unsafe extern "C" fn()>(on_activate_row), pp.cast());
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_widget_set_size_request(scroll, -1, 340);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), p.list);
    gtk::gtk_widget_add_css_class(scroll, c"dialog-list".as_ptr());
    gtk::gtk_widget_set_margin_top(scroll, 6);
    gtk::gtk_box_append(area.cast(), scroll);

    p.note = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_widget_add_css_class(p.note, c"dim-label".as_ptr());
    gtk::gtk_label_set_xalign(p.note.cast(), 0.0);
    gtk::gtk_widget_set_margin_top(p.note, 4);
    gtk::gtk_box_append(area.cast(), p.note);
    update_note(p, 0);

    connect(p.dialog.cast(), c"response",
            std::mem::transmute::<ResponseHandler, unsafe extern "C" fn()>(on_response), pp.cast());
    gobject::g_object_set_data_full(p.dialog.cast(), c"picker".as_ptr(), pp.cast(), Some(picker_free));
    app_dialog_present(p.dialog.cast());
    gtk::gtk_widget_grab_focus(p.entry);
    pp
}

pub unsafe extern "C" fn quick_open_show(app: *mut AppData) {
    if app.is_null() || (*app).window.is_null() || (*app).base_dir.is_null() || app_dialog_is_open((*app).window) != 0 {
        return;
    }
    let root = code_index_project_root((*app).base_dir);
    let root_name = remote_path_display_name(app, root); // the machine's name for its folder
    let title = strdup(&printf_s(CStr::from_ptr(tr_static("Go to File in %s")), cstr(root_name).unwrap_or_default()));
    let pp = picker_new(app, title, tr_static("Type part of a file name or path"));
    (*pp).root = root;
    gffi::g_free(title.cast());
    gffi::g_free(root_name.cast());

    let l = Box::into_raw(Box::new(Listing {
        picker: pp,
        cancellable: gobject::g_object_ref((*pp).cancellable.cast()).cast(),
        root: gffi::g_strdup((*pp).root),
        files: None,
        truncated: FALSE,
    }));
    let task = gio::g_task_new(null_mut(), (*pp).cancellable, Some(listing_done), null_mut());
    gio::g_task_set_task_data(task, l.cast(), Some(listing_free));
    gio::g_task_run_in_thread(task, Some(listing_thread));
    gobject::g_object_unref(task.cast());
}

pub unsafe extern "C" fn quick_open_show_recent(app: *mut AppData) {
    if app.is_null() || (*app).window.is_null() || app_dialog_is_open((*app).window) != 0 {
        return;
    }
    let pp = picker_new(app, tr_static("Recent Folders and Files"), tr_static("Type part of a folder or file name"));
    let p = &mut *pp;
    p.recent_mode = true;
    let mut folders = HashSet::new();
    let mut files = Vec::new();
    let recent: &RecentList = &*nav_history_recent(app);
    let base = cstr((*app).base_dir);
    for i in 0..(*recent.folders).len as usize {
        let dir = cstr(*(*recent.folders).pdata.add(i) as *const c_char).unwrap_or_default();
        if Some(dir) == base {
            continue; // the folder shown
        }
        files.push(cs(dir));
        folders.insert(dir.to_vec());
    }
    for i in 0..(*recent.files).len as usize {
        files.push(cs(cstr(*(*recent.files).pdata.add(i) as *const c_char).unwrap_or_default()));
    }
    p.folders = Some(folders);
    p.files = Some(files);
    refilter(p);
}
