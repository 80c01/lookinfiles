//! Side-by-side and unified Diff tabs (preview/diff_tab.rs): movable
//! notebook pages tracked per workspace, read-only with syntax
//! highlighting, synchronized scrolling, intra-line change spans, real
//! source line numbers, hunk navigation and one-key jump to the editor.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_events::app_notice;
use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::file_types::file_content_is_text;
use crate::core::text_encoding;
use crate::core::vfs::{vfs_is_remote, vfs_read};
use crate::editor::editor::editor_open_at;
use crate::editor::editor_notebooks::{editor_add_page_like_file, editor_page_set_movable, editor_remove_page};
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::explorer::nav_keys::{nav_keys_lookup, PANEL_NEXT, PANEL_PREV, PENDING, PREFIX_NONE, TAB_CLOSE, TAB_NEXT,
                                TAB_PREV};
use crate::formats::side_diff::{side_diff_compute, SideDiffDoc, SideDiffRow};
use crate::gettext::{tr, tr_static};
use crate::git::git_mirror::git_mirror_head_blob;
use crate::git::git_utils::git_read_head_blob;
use crate::glib::{cstr, printf_s, strdup};
use crate::preview::diff_tab_render::{diff_gutter_pane_init, diff_render_split, diff_render_unified, DiffGutterPane};
use crate::theme::icons::{icon_button_new, icon_image_new};
use crate::theme::palette::{palette_color, PAL_DIFF_ADDED_FG, PAL_DIFF_REMOVED_FG, PAL_FG_SUBTLE};
#[cfg(have_gsv)]
use crate::theme::text_style::apply_vscode_scheme;
use crate::theme::text_style::{apply_buffer_language, set_view_monospace, set_view_text_padding};
use crate::widgets::focus_route::{focus_route_mark_focus, focus_route_panel_action, focus_route_return,
                                  focus_route_return_target};
use crate::widgets::panels::{app_nav_style, paned_use_thin_handle};
use gtk4::ffi as gtk;
use gtk4::ffi::{GtkTextBuffer, GtkWidget};
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, Ordering};

type Gboolean = glib::gboolean;

const DIFF_TAB_KEY: &CStr = c"diff-tab";
const DIFF_MAX_BYTES: u64 = 4 * 1024 * 1024;
const DIFF_TAB_MAX_CHARS: c_int = 24;
use crate::core::file_types::FILE_SNIFF_BYTES;

/// DiffSourceKind
const DIFF_SRC_FILES: c_int = 0;
const DIFF_SRC_HEAD: c_int = 1;
const DIFF_SRC_TEXTS: c_int = 2;

// GDK key values and modifiers (gdkkeysyms.h, gdkenums.h)
const KEY_C: c_uint = gtk4::gdk::ffi::GDK_KEY_c as c_uint;
const KEY_N: c_uint = gtk4::gdk::ffi::GDK_KEY_n as c_uint;
const KEY_P: c_uint = gtk4::gdk::ffi::GDK_KEY_p as c_uint;
const KEY_BRACKETLEFT: c_uint = 0x05b;
const KEY_BRACKETRIGHT: c_uint = 0x05d;
const KEY_UP: c_uint = 0xff52;
const KEY_DOWN: c_uint = 0xff54;
const KEY_F5: c_uint = gtk4::gdk::ffi::GDK_KEY_F5 as c_uint;
const KEY_RETURN: c_uint = 0xff0d;
const KEY_KP_ENTER: c_uint = 0xff8d;
use gtk4::gdk::ffi::GDK_SHIFT_MASK as SHIFT_MASK;
use gtk4::gdk::ffi::GDK_CONTROL_MASK as CONTROL_MASK;
use gtk4::gdk::ffi::GDK_ALT_MASK as ALT_MASK;

#[cfg(have_gsv)]
extern "C" {
    fn gtk_source_buffer_new(table: *mut gtk::GtkTextTagTable) -> *mut GtkTextBuffer;
    fn gtk_source_view_new_with_buffer(buffer: *mut GtkTextBuffer) -> *mut GtkWidget;
}

struct DiffTab {
    app: *mut AppData,
    root: *mut GtkWidget,
    tab_label: *mut GtkWidget,
    stats_label: *mut GtkWidget,
    hunk_label: *mut GtkWidget,
    prev_btn: *mut GtkWidget,
    next_btn: *mut GtkWidget,
    split_btn: *mut GtkWidget,
    unified_btn: *mut GtkWidget,
    swap_btn: *mut GtkWidget,
    refresh_btn: *mut GtkWidget,
    edit_btn: *mut GtkWidget,
    stack: *mut GtkWidget,

    // Split view
    paned: *mut GtkWidget,
    left_hdr: *mut GtkWidget,
    right_hdr: *mut GtkWidget,
    left_scroll: *mut GtkWidget,
    right_scroll: *mut GtkWidget,
    left_view: *mut GtkWidget,
    right_view: *mut GtkWidget,
    left_buf: *mut GtkTextBuffer,
    right_buf: *mut GtkTextBuffer,
    left_gutter: DiffGutterPane,
    right_gutter: DiffGutterPane,
    syncing_scroll: bool,

    // Unified view
    unified_scroll: *mut GtkWidget,
    unified_view: *mut GtkWidget,
    unified_buf: *mut GtkTextBuffer,
    /// guint line indices in unified_buf
    unified_hunks: *mut glib::GArray,
    /// gint 1-based right (else left) source lines
    unified_src_lines: *mut glib::GArray,
    /// gboolean: TRUE if right side, FALSE if left
    unified_src_right: *mut glib::GArray,

    // Source configuration
    src_kind: c_int,
    left_label: *mut c_char,
    right_label: *mut c_char,
    left_path: *mut c_char,
    right_path: *mut c_char,
    left_text_init: *mut c_char,
    right_text_init: *mut c_char,
    lang_hint: *mut c_char,
    swapped: bool,

    // Computed diff & state
    doc: *mut SideDiffDoc,
    /// 0-based index into doc->hunks, or -1
    current_hunk: c_int,
    cancellable: *mut gio::GCancellable,
    closed: bool,
    /// '[' or ']' for Vim [c / ]c
    pending_key: c_uint,
    nav_prefix: c_int,
}

/// g_signal_connect() of a handler of any signature
unsafe fn connect<F: Copy>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) {
    assert!(std::mem::size_of::<F>() == std::mem::size_of::<unsafe extern "C" fn()>());
    let h = std::mem::transmute_copy::<F, unsafe extern "C" fn()>(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(h), data, None, 0);
}

unsafe fn array<'a, T>(a: *mut glib::GArray) -> &'a [T] {
    if a.is_null() || (*a).len == 0 {
        return &[];
    }
    std::slice::from_raw_parts((*a).data as *const T, (*a).len as usize)
}

unsafe fn doc_rows<'a>(doc: *mut SideDiffDoc) -> &'a [SideDiffRow] {
    &(*doc).rows
}

/// Frees a diff of side_diff_new() (NULL allowed)
unsafe fn side_diff_free(doc: *mut SideDiffDoc) {
    if !doc.is_null() {
        drop(Box::from_raw(doc));
    }
}

/// A diff on the heap, for the tab and its gutters
fn side_diff_new(left: &[u8], right: &[u8]) -> *mut SideDiffDoc {
    Box::into_raw(Box::new(side_diff_compute(left, right)))
}

unsafe fn basename(path: *const c_char) -> Vec<u8> {
    let b = glib::g_path_get_basename(path);
    let v = cstr(b).unwrap_or_default().to_vec();
    glib::g_free(b.cast());
    v
}

// ---------------------------------------------------------------------------
// Selected file for "Select for Compare" (one per application)
// ---------------------------------------------------------------------------

static COMPARE_SELECTED: AtomicPtr<c_char> = AtomicPtr::new(null_mut());

/// # Safety
/// `app` NULL or the application, `path` NULL or a C string.
pub unsafe extern "C" fn diff_tab_select_for_compare(app: *mut AppData, path: *const c_char) {
    let new = if !path.is_null() && *path != 0 { glib::g_strdup(path) } else { null_mut() };
    let old = COMPARE_SELECTED.swap(new, Ordering::Relaxed);
    glib::g_free(old.cast());
    if !app.is_null() && !new.is_null() {
        let msg = printf_s(&tr("Selected “%s” for compare"), &basename(new));
        let msg = strdup(&msg);
        app_notice(app, msg, glib::GFALSE);
        glib::g_free(msg.cast());
    }
}

/// # Safety
/// Any app pointer (unused).
pub unsafe extern "C" fn diff_tab_selected_for_compare(_app: *mut AppData) -> *const c_char {
    COMPARE_SELECTED.load(Ordering::Relaxed)
}

/// # Safety
/// Any app pointer (unused).
pub unsafe extern "C" fn diff_tab_free(_app: *mut AppData) {
    let old = COMPARE_SELECTED.swap(null_mut(), Ordering::Relaxed);
    glib::g_free(old.cast());
}

unsafe fn tab_of(page: *mut GtkWidget) -> *mut DiffTab {
    if page.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(page.cast(), DIFF_TAB_KEY.as_ptr()).cast()
    }
}

unsafe fn notebook_of(page: *mut GtkWidget) -> *mut gtk::GtkNotebook {
    let p = gtk::gtk_widget_get_parent(page);
    if !p.is_null() && gobject::g_type_check_instance_is_a(p.cast(), gtk::gtk_notebook_get_type()) != 0 {
        p.cast()
    } else {
        null_mut()
    }
}

unsafe fn close_tab(dt: *mut DiffTab) {
    if dt.is_null() || (*dt).closed {
        return;
    }
    (*dt).closed = true;
    if !(*dt).cancellable.is_null() {
        gio::g_cancellable_cancel((*dt).cancellable);
    }
    let app = (*dt).app;
    let root = (*dt).root;
    let focus_back = focus_route_return_target(app, root);
    gobject::g_object_ref(root.cast());
    editor_remove_page(app, root);
    focus_route_return(app, focus_back, root);
    gobject::g_object_unref(root.cast());
}

unsafe extern "C" fn on_close_page(child: *mut GtkWidget, _data: *mut c_void) {
    close_tab(tab_of(child));
}

unsafe extern "C" fn on_tab_right_click(gesture: *mut gtk::GtkGestureClick, _n: c_int, _x: c_double, _y: c_double,
                                        data: *mut c_void) {
    let dt: *mut DiffTab = data.cast();
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    editor_page_show_context_menu((*dt).app, (*dt).root, (*dt).tab_label, Some(on_close_page), null_mut());
}

unsafe extern "C" fn on_tab_middle_click(gesture: *mut gtk::GtkGestureClick, _n: c_int, _x: c_double, _y: c_double,
                                         data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    close_tab(data.cast());
}

unsafe extern "C" fn on_root_destroy(widget: *mut GtkWidget, data: *mut c_void) {
    let dt: *mut DiffTab = data.cast();
    if dt.is_null() {
        return;
    }
    if !(*dt).cancellable.is_null() {
        gio::g_cancellable_cancel((*dt).cancellable);
    }
    if !(*dt).app.is_null() && !(*(*dt).app).diff_pages.is_null() {
        glib::g_ptr_array_remove((*(*dt).app).diff_pages, widget.cast());
    }
}

unsafe extern "C" fn tab_free(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let dt = Box::from_raw(data.cast::<DiffTab>());
    if !dt.cancellable.is_null() {
        gio::g_cancellable_cancel(dt.cancellable);
        gobject::g_object_unref(dt.cancellable.cast());
    }
    if !dt.doc.is_null() {
        side_diff_free(dt.doc);
    }
    glib::g_array_unref(dt.unified_hunks);
    glib::g_array_unref(dt.unified_src_lines);
    glib::g_array_unref(dt.unified_src_right);
    if !dt.tab_label.is_null() {
        gobject::g_object_unref(dt.tab_label.cast());
    }
    for p in [dt.left_label, dt.right_label, dt.left_path, dt.right_path, dt.left_text_init, dt.right_text_init,
              dt.lang_hint] {
        glib::g_free(p.cast());
    }
}

// ---------------------------------------------------------------------------
// Synchronized scrolling
// ---------------------------------------------------------------------------

unsafe fn sync_adj(from: *mut gtk::GtkAdjustment, to: *mut gtk::GtkAdjustment, dt: *mut DiffTab) {
    if (*dt).syncing_scroll {
        return;
    }
    (*dt).syncing_scroll = true;
    let val = gtk::gtk_adjustment_get_value(from);
    let lower = gtk::gtk_adjustment_get_lower(to);
    let up = gtk::gtk_adjustment_get_upper(to) - gtk::gtk_adjustment_get_page_size(to);
    let max_v = if lower > up { lower } else { up };
    // CLAMP(val, lower, max_v)
    let v = if val > max_v {
        max_v
    } else if val < lower {
        lower
    } else {
        val
    };
    gtk::gtk_adjustment_set_value(to, v);
    (*dt).syncing_scroll = false;
}

unsafe extern "C" fn on_left_vscroll(adj: *mut gtk::GtkAdjustment, data: *mut c_void) {
    let dt: *mut DiffTab = data.cast();
    sync_adj(adj, gtk::gtk_scrolled_window_get_vadjustment((*dt).right_scroll.cast()), dt);
}

unsafe extern "C" fn on_right_vscroll(adj: *mut gtk::GtkAdjustment, data: *mut c_void) {
    let dt: *mut DiffTab = data.cast();
    sync_adj(adj, gtk::gtk_scrolled_window_get_vadjustment((*dt).left_scroll.cast()), dt);
}

unsafe extern "C" fn on_left_hscroll(adj: *mut gtk::GtkAdjustment, data: *mut c_void) {
    let dt: *mut DiffTab = data.cast();
    sync_adj(adj, gtk::gtk_scrolled_window_get_hadjustment((*dt).right_scroll.cast()), dt);
}

unsafe extern "C" fn on_right_hscroll(adj: *mut gtk::GtkAdjustment, data: *mut c_void) {
    let dt: *mut DiffTab = data.cast();
    sync_adj(adj, gtk::gtk_scrolled_window_get_hadjustment((*dt).left_scroll.cast()), dt);
}

unsafe fn is_unified_mode(dt: *mut DiffTab) -> bool {
    let name = gtk::gtk_stack_get_visible_child_name((*dt).stack.cast());
    cstr(name) == Some(b"unified".as_slice())
}

/// The hunks of the mode shown (none without a diff in split mode)
unsafe fn shown_hunks<'a>(dt: *mut DiffTab, unified: bool) -> &'a [c_uint] {
    if unified {
        array::<c_uint>((*dt).unified_hunks)
    } else if !(*dt).doc.is_null() {
        &(*(*dt).doc).hunks
    } else {
        &[]
    }
}

unsafe fn set_text(label: *mut GtkWidget, text: &[u8]) {
    let s = crate::glib::cstring(text);
    gtk::gtk_label_set_text(label.cast(), s.as_ptr());
}

unsafe fn update_hunk_ui(dt: *mut DiffTab) {
    let hunks = shown_hunks(dt, is_unified_mode(dt));
    let total = hunks.len() as c_uint;
    gtk::gtk_widget_set_sensitive((*dt).prev_btn, (total > 0) as Gboolean);
    gtk::gtk_widget_set_sensitive((*dt).next_btn, (total > 0) as Gboolean);
    if total == 0 {
        gtk::gtk_label_set_text((*dt).hunk_label.cast(), c"".as_ptr());
    } else if (*dt).current_hunk >= 0 && ((*dt).current_hunk as c_uint) < total {
        set_text((*dt).hunk_label, format!("{}/{}", (*dt).current_hunk + 1, total).as_bytes());
    } else {
        set_text((*dt).hunk_label, format!("0/{}", total).as_bytes());
    }
}

unsafe fn jump_to_hunk(dt: *mut DiffTab, idx: c_int) {
    let unified = is_unified_mode(dt);
    let hunks = shown_hunks(dt, unified);
    if hunks.is_empty() {
        return;
    }
    let n = hunks.len() as c_int;
    let mut idx = idx;
    if idx < 0 {
        idx = n - 1;
    }
    if idx >= n {
        idx = 0;
    }
    (*dt).current_hunk = idx;

    let row = hunks[idx as usize];
    let buf = if unified { (*dt).unified_buf } else { (*dt).right_buf };
    let view = if unified { (*dt).unified_view } else { (*dt).right_view };
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_line(buf, &mut it, row as c_int);
    gtk::gtk_text_buffer_place_cursor(buf, &it);
    gtk::gtk_text_view_scroll_to_iter(view.cast(), &mut it, 0.0, glib::GTRUE, 0.0, 0.25);
    if !unified {
        let mut lit: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_line((*dt).left_buf, &mut lit, row as c_int);
        gtk::gtk_text_buffer_place_cursor((*dt).left_buf, &lit);
    }
    update_hunk_ui(dt);
}

unsafe fn step_hunk(dt: *mut DiffTab, dir: c_int) {
    let hunks = shown_hunks(dt, is_unified_mode(dt));
    if hunks.is_empty() {
        return;
    }
    let next = if (*dt).current_hunk < 0 {
        if dir > 0 {
            0
        } else {
            hunks.len() as c_int - 1
        }
    } else {
        (*dt).current_hunk + dir
    };
    jump_to_hunk(dt, next);
}

unsafe fn update_headers(dt: *mut DiffTab) {
    let (l, r) = if (*dt).swapped {
        ((*dt).right_label, (*dt).left_label)
    } else {
        ((*dt).left_label, (*dt).right_label)
    };
    gtk::gtk_label_set_text((*dt).left_hdr.cast(), if l.is_null() { c"".as_ptr() } else { l });
    gtk::gtk_label_set_text((*dt).right_hdr.cast(), if r.is_null() { c"".as_ptr() } else { r });

    let edit_target = if (*dt).swapped {
        if !(*dt).left_path.is_null() { (*dt).left_path } else { (*dt).right_path }
    } else if !(*dt).right_path.is_null() {
        (*dt).right_path
    } else {
        (*dt).left_path
    };
    gtk::gtk_widget_set_visible((*dt).edit_btn, (!edit_target.is_null()) as Gboolean);
    gtk::gtk_widget_set_visible((*dt).refresh_btn, ((*dt).src_kind != DIFF_SRC_TEXTS) as Gboolean);
}

unsafe fn apply_diff_result(dt: *mut DiffTab, doc: *mut SideDiffDoc, error_msg: *const c_char) {
    if !(*dt).doc.is_null() {
        side_diff_free((*dt).doc);
        (*dt).doc = null_mut();
    }
    (*dt).current_hunk = -1;
    update_headers(dt);

    if !error_msg.is_null() {
        gtk::gtk_label_set_text((*dt).stats_label.cast(), error_msg);
        gtk::gtk_text_buffer_set_text((*dt).left_buf, error_msg, -1);
        gtk::gtk_text_buffer_set_text((*dt).right_buf, error_msg, -1);
        gtk::gtk_text_buffer_set_text((*dt).unified_buf, error_msg, -1);
        glib::g_array_set_size((*dt).unified_hunks, 0);
        update_hunk_ui(dt);
        return;
    }

    (*dt).doc = doc;
    let n_hunks = (*doc).hunks.len() as c_uint;
    if n_hunks == 0 {
        gtk::gtk_label_set_text((*dt).stats_label.cast(), tr_static("Files are identical"));
    } else {
        let markup = glib::g_markup_printf_escaped(
            c"<span foreground=\"%s\">+%u</span>  <span foreground=\"%s\">-%u</span>  <span foreground=\"%s\">· %u %s%s</span>"
                .as_ptr(),
            palette_color(PAL_DIFF_ADDED_FG as c_int).as_ptr(),
            (*doc).added,
            palette_color(PAL_DIFF_REMOVED_FG as c_int).as_ptr(),
            (*doc).removed,
            palette_color(PAL_FG_SUBTLE as c_int).as_ptr(),
            n_hunks,
            if n_hunks == 1 { tr_static("hunk") } else { tr_static("hunks") },
            if (*doc).truncated { tr_static(" (truncated)") } else { c"".as_ptr() },
        );
        gtk::gtk_label_set_markup((*dt).stats_label.cast(), markup);
        glib::g_free(markup.cast());
    }

    if !(*dt).lang_hint.is_null() {
        apply_buffer_language((*dt).left_buf, (*dt).lang_hint, 0);
        apply_buffer_language((*dt).right_buf, (*dt).lang_hint, 0);
    }
    diff_render_split((*dt).doc, (*dt).left_buf, (*dt).right_buf, &mut (*dt).left_gutter, &mut (*dt).right_gutter);
    diff_render_unified((*dt).doc, (*dt).unified_buf, (*dt).unified_hunks.cast(), (*dt).unified_src_lines.cast(),
                        (*dt).unified_src_right.cast());
    update_hunk_ui(dt);
    if n_hunks > 0 {
        jump_to_hunk(dt, 0);
    }
}

// ---------------------------------------------------------------------------
// Worker task: read files / HEAD blob and compute SideDiffDoc
// ---------------------------------------------------------------------------

struct DiffTaskData {
    src_kind: c_int,
    left_path: *mut c_char,
    right_path: *mut c_char,
    left_text: *mut c_char,
    right_text: *mut c_char,
    swapped: bool,
    doc: *mut SideDiffDoc,
    error: *mut c_char,
}

unsafe extern "C" fn diff_task_data_free(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let td = Box::from_raw(data.cast::<DiffTaskData>());
    for p in [td.left_path, td.right_path, td.left_text, td.right_text, td.error] {
        glib::g_free(p.cast());
    }
    if !td.doc.is_null() {
        side_diff_free(td.doc);
    }
}

/// The bytes of path, NUL-terminated (over SFTP for a remote machine's
/// file); NULL when it cannot be read or is larger than DIFF_MAX_BYTES
/// (*too_large then)
unsafe fn load_bytes(path: *const c_char, len: &mut usize, too_large: &mut bool) -> *mut c_char {
    *too_large = false;
    if vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()) {
        let mut size: u64 = 0;
        let bytes: *mut glib::GBytes = vfs_read(path, DIFF_MAX_BYTES + 1, &mut size, null_mut(), null_mut()).cast();
        if bytes.is_null() {
            return null_mut();
        }
        let mut n: usize = 0;
        let data = glib::g_bytes_get_data(bytes, &mut n);
        *too_large = size > DIFF_MAX_BYTES || n as u64 > DIFF_MAX_BYTES;
        let mut raw: *mut c_char = null_mut();
        if !*too_large {
            raw = glib::g_malloc(n + 1).cast();
            if n > 0 {
                std::ptr::copy_nonoverlapping(data as *const u8, raw as *mut u8, n);
            }
            *raw.add(n) = 0;
        }
        glib::g_bytes_unref(bytes);
        *len = n;
        return raw;
    }
    let mut st: libc::stat = std::mem::zeroed();
    if libc::stat(path, &mut st) != 0 {
        return null_mut();
    }
    *too_large = st.st_size as i64 > DIFF_MAX_BYTES as i64;
    let mut raw: *mut c_char = null_mut();
    if *too_large || glib::g_file_get_contents(path, (&mut raw as *mut *mut c_char).cast(), len, null_mut()) == 0 {
        return null_mut();
    }
    raw
}

unsafe fn read_text_file(path: *const c_char, out_len: &mut usize, err_out: &mut *mut c_char) -> *mut c_char {
    let mut len: usize = 0;
    let mut too_large = false;
    let mut raw = load_bytes(path, &mut len, &mut too_large);
    if raw.is_null() {
        let base = basename(path);
        let msg = if too_large {
            printf_s(&tr("%s is too large to compare"), &base)
        } else {
            printf_s(&tr("Cannot read %s"), &base)
        };
        *err_out = strdup(&msg);
        return null_mut();
    }
    if glib::g_utf8_validate(raw as *const u8, len as isize, null_mut()) == 0 {
        if !file_content_is_text(std::slice::from_raw_parts(raw as *const u8, len.min(FILE_SNIFF_BYTES))) {
            glib::g_free(raw.cast());
            let base = basename(path);
            *err_out = strdup(&printf_s(&tr("%s is a binary file: cannot compare as text"), &base));
            return null_mut();
        }
        let utf8 = text_encoding::to_utf8(std::slice::from_raw_parts(raw.cast(), len)).0;
        let utf8 = gtk4::glib::translate::IntoGlibPtr::into_glib_ptr(utf8);
        glib::g_free(raw.cast());
        raw = utf8;
        len = libc::strlen(raw);
    }
    *out_len = len;
    raw
}

unsafe extern "C" fn diff_worker(task: *mut gio::GTask, _source: *mut gobject::GObject, task_data: *mut c_void,
                                 cancellable: *mut gio::GCancellable) {
    let td: *mut DiffTaskData = task_data.cast();
    if gio::g_cancellable_is_cancelled(cancellable) != 0 {
        gio::g_task_return_boolean(task, glib::GFALSE);
        return;
    }

    let mut l_text: *mut c_char;
    let mut r_text: *mut c_char = null_mut();
    let mut l_len: usize = 0;
    let mut r_len: usize = 0;

    if (*td).src_kind == DIFF_SRC_FILES {
        l_text = read_text_file((*td).left_path, &mut l_len, &mut (*td).error);
        if !l_text.is_null() && gio::g_cancellable_is_cancelled(cancellable) == 0 {
            r_text = read_text_file((*td).right_path, &mut r_len, &mut (*td).error);
        }
    } else if (*td).src_kind == DIFF_SRC_HEAD {
        // A remote machine's file: from the copy of its repository's .git
        l_text = if vfs_is_remote(crate::glib::cstr((*td).right_path).unwrap_or_default()) {
            let cancel: Option<gtk4::gio::Cancellable> = gtk4::glib::translate::from_glib_none(cancellable);
            match git_mirror_head_blob(crate::glib::cstr((*td).right_path).unwrap_or_default(), cancel.as_ref()) {
                Some(blob) => {
                    l_len = blob.len();
                    crate::glib::strdup(&blob)
                }
                None => null_mut(),
            }
        } else {
            match git_read_head_blob(crate::glib::cstr((*td).right_path).unwrap_or_default()) {
                Some(blob) => {
                    l_len = blob.len();
                    crate::glib::strdup(&blob)
                }
                None => null_mut(),
            }
        };
        if l_text.is_null() {
            l_text = glib::g_strdup(c"".as_ptr());
            l_len = 0;
        }
        if gio::g_cancellable_is_cancelled(cancellable) == 0 {
            if !(*td).right_text.is_null() {
                r_text = glib::g_strdup((*td).right_text);
                r_len = libc::strlen(r_text);
            } else {
                r_text = read_text_file((*td).right_path, &mut r_len, &mut (*td).error);
            }
        }
    } else {
        l_text = glib::g_strdup(if (*td).left_text.is_null() { c"".as_ptr() } else { (*td).left_text });
        r_text = glib::g_strdup(if (*td).right_text.is_null() { c"".as_ptr() } else { (*td).right_text });
        l_len = libc::strlen(l_text);
        r_len = libc::strlen(r_text);
    }

    if (*td).error.is_null() && gio::g_cancellable_is_cancelled(cancellable) == 0 {
        let bytes = |p: *const c_char, n: usize| if p.is_null() || n == 0 { &[][..] } else { std::slice::from_raw_parts(p.cast::<u8>(), n) };
        let (l, r) = (bytes(l_text, l_len), bytes(r_text, r_len));
        (*td).doc = if (*td).swapped { side_diff_new(r, l) } else { side_diff_new(l, r) };
    }
    glib::g_free(l_text.cast());
    glib::g_free(r_text.cast());
    gio::g_task_return_boolean(task, ((*td).error.is_null() && !(*td).doc.is_null()) as Gboolean);
}

unsafe extern "C" fn on_diff_done(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, data: *mut c_void) {
    let task: *mut gio::GTask = res.cast();
    // The cancellable first: a tab destroyed while its worker ran cancelled
    // it and is freed (the C read dt->closed of the freed tab first)
    if gio::g_cancellable_is_cancelled(gio::g_task_get_cancellable(task)) != 0 {
        return;
    }
    let dt: *mut DiffTab = data.cast();
    if (*dt).closed {
        return;
    }
    let td: *mut DiffTaskData = gio::g_task_get_task_data(task).cast();
    let doc = (*td).doc;
    (*td).doc = null_mut();
    apply_diff_result(dt, doc, (*td).error);
}

unsafe fn start_diff_load(dt: *mut DiffTab) {
    if !(*dt).cancellable.is_null() {
        gio::g_cancellable_cancel((*dt).cancellable);
        gobject::g_object_unref((*dt).cancellable.cast());
    }
    (*dt).cancellable = gio::g_cancellable_new();
    gtk::gtk_label_set_text((*dt).stats_label.cast(), tr_static("Comparing…"));

    let td = Box::into_raw(Box::new(DiffTaskData {
        src_kind: (*dt).src_kind,
        left_path: glib::g_strdup((*dt).left_path),
        right_path: glib::g_strdup((*dt).right_path),
        left_text: glib::g_strdup((*dt).left_text_init),
        right_text: glib::g_strdup((*dt).right_text_init),
        swapped: (*dt).swapped,
        doc: null_mut(),
        error: null_mut(),
    }));

    let task = gio::g_task_new(null_mut(), (*dt).cancellable, Some(on_diff_done), dt.cast());
    gio::g_task_set_task_data(task, td.cast(), Some(diff_task_data_free));
    gio::g_task_run_in_thread(task, Some(diff_worker));
    gobject::g_object_unref(task.cast());
}

// ---------------------------------------------------------------------------
// Actions & keyboard navigation
// ---------------------------------------------------------------------------

unsafe fn open_current_in_editor(dt: *mut DiffTab) {
    if dt.is_null() || (*dt).app.is_null() {
        return;
    }
    let (lpath, rpath) = if (*dt).swapped {
        ((*dt).right_path, (*dt).left_path)
    } else {
        ((*dt).left_path, (*dt).right_path)
    };
    let mut target: *const c_char = null_mut();
    let mut line: c_int = 0;

    if is_unified_mode(dt) {
        let mut it: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_mark((*dt).unified_buf, &mut it, gtk::gtk_text_buffer_get_insert((*dt).unified_buf));
        let uline = gtk::gtk_text_iter_get_line(&it) as c_uint as usize;
        let lines = array::<c_int>((*dt).unified_src_lines);
        if uline < lines.len() {
            let sl = lines[uline];
            let sr = array::<Gboolean>((*dt).unified_src_right).get(uline).copied().unwrap_or(0);
            target = if sr != 0 && !rpath.is_null() {
                rpath
            } else if !lpath.is_null() {
                lpath
            } else {
                rpath
            };
            line = (sl - 1).max(0);
        }
    } else if !(*dt).doc.is_null() && !doc_rows((*dt).doc).is_empty() {
        let rows = doc_rows((*dt).doc);
        let focus = gtk::gtk_window_get_focus((*(*dt).app).window);
        let on_left = focus == (*dt).left_view;
        let buf = if on_left { (*dt).left_buf } else { (*dt).right_buf };
        let mut it: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut it, gtk::gtk_text_buffer_get_insert(buf));
        let row_idx = (gtk::gtk_text_iter_get_line(&it) as c_uint as usize).min(rows.len() - 1);
        let r = &rows[row_idx];
        if on_left && !lpath.is_null() {
            target = lpath;
            line = if r.left_line > 0 { r.left_line - 1 } else { (r.right_line - 1).max(0) };
        } else if !rpath.is_null() {
            target = rpath;
            line = if r.right_line > 0 { r.right_line - 1 } else { (r.left_line - 1).max(0) };
        } else if !lpath.is_null() {
            target = lpath;
            line = if r.left_line > 0 { r.left_line - 1 } else { 0 };
        }
    }
    if target.is_null() {
        target = if !rpath.is_null() { rpath } else { lpath };
    }
    if !target.is_null() {
        editor_open_at((*dt).app, target, line, 0);
    }
}

unsafe extern "C" fn on_prev_hunk_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    step_hunk(data.cast(), -1);
}

unsafe extern "C" fn on_next_hunk_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    step_hunk(data.cast(), 1);
}

unsafe extern "C" fn on_mode_toggled(btn: *mut gtk::GtkToggleButton, data: *mut c_void) {
    let dt: *mut DiffTab = data.cast();
    if gtk::gtk_toggle_button_get_active(btn) == 0 {
        return;
    }
    let unified = btn.cast::<GtkWidget>() == (*dt).unified_btn;
    gtk::gtk_stack_set_visible_child_name((*dt).stack.cast(),
                                          if unified { c"unified".as_ptr() } else { c"split".as_ptr() });
    (*dt).current_hunk = -1;
    update_hunk_ui(dt);
    gtk::gtk_widget_grab_focus(if unified { (*dt).unified_view } else { (*dt).right_view });
}

unsafe extern "C" fn on_swap_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    let dt: *mut DiffTab = data.cast();
    (*dt).swapped = !(*dt).swapped;
    start_diff_load(dt);
}

unsafe extern "C" fn on_refresh_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    start_diff_load(data.cast());
}

unsafe extern "C" fn on_edit_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    open_current_in_editor(data.cast());
}

unsafe extern "C" fn on_view_double_click(_g: *mut gtk::GtkGestureClick, n_press: c_int, _x: c_double, _y: c_double,
                                          data: *mut c_void) {
    if n_press == 2 {
        open_current_in_editor(data.cast());
    }
}

unsafe extern "C" fn on_key_pressed(_ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                    state: c_uint, data: *mut c_void) -> Gboolean {
    let dt: *mut DiffTab = data.cast();
    let ctrl_m = state & CONTROL_MASK != 0;
    let alt_m = state & ALT_MASK != 0;
    let shift_m = state & SHIFT_MASK != 0;

    // Vim ]c / [c hunk navigation
    if (*dt).pending_key != 0 {
        let prev = (*dt).pending_key;
        (*dt).pending_key = 0;
        if !ctrl_m && !alt_m && keyval == KEY_C {
            step_hunk(dt, if prev == KEY_BRACKETRIGHT { 1 } else { -1 });
            return glib::GTRUE;
        }
    }
    if !ctrl_m && !alt_m && (keyval == KEY_BRACKETRIGHT || keyval == KEY_BRACKETLEFT) {
        (*dt).pending_key = keyval;
        return glib::GTRUE;
    }

    // Alt+Down / Alt+Up (every mode), Emacs M-n / M-p
    if alt_m && !ctrl_m && !shift_m {
        if keyval == KEY_DOWN || keyval == KEY_N {
            step_hunk(dt, 1);
            return glib::GTRUE;
        }
        if keyval == KEY_UP || keyval == KEY_P {
            step_hunk(dt, -1);
            return glib::GTRUE;
        }
    }

    if !ctrl_m && !alt_m && !shift_m {
        if keyval == KEY_F5 && (*dt).src_kind != DIFF_SRC_TEXTS {
            start_diff_load(dt);
            return glib::GTRUE;
        }
        if keyval == KEY_RETURN || keyval == KEY_KP_ENTER {
            open_current_in_editor(dt);
            return glib::GTRUE;
        }
    }

    // Panel/tab navigation keys from the global mode
    let style = app_nav_style((*dt).app);
    let mut next_pref = PREFIX_NONE;
    let act = nav_keys_lookup(style, (*dt).nav_prefix, keyval, state, Some(&mut next_pref));
    (*dt).nav_prefix = next_pref;
    if act == PENDING {
        return glib::GTRUE;
    }
    if act == PANEL_NEXT || act == PANEL_PREV || act == TAB_CLOSE || act == TAB_NEXT || act == TAB_PREV {
        focus_route_panel_action((*dt).app, (*dt).root, act);
        return glib::GTRUE;
    }
    glib::GFALSE
}

// ---------------------------------------------------------------------------
// Widget construction & tab creation
// ---------------------------------------------------------------------------

unsafe fn make_diff_view(out_buf: &mut *mut GtkTextBuffer, dt: *mut DiffTab) -> *mut GtkWidget {
    #[cfg(have_gsv)]
    let (buf, view) = {
        let buf = gtk_source_buffer_new(null_mut());
        (buf, gtk_source_view_new_with_buffer(buf))
    };
    #[cfg(not(have_gsv))]
    let (buf, view) = {
        let buf = gtk::gtk_text_buffer_new(null_mut());
        (buf, gtk::gtk_text_view_new_with_buffer(buf))
    };
    gtk::gtk_text_view_set_editable(view.cast(), glib::GFALSE);
    gtk::gtk_text_view_set_cursor_visible(view.cast(), glib::GTRUE);
    gtk::gtk_text_view_set_wrap_mode(view.cast(), gtk::GTK_WRAP_NONE);
    set_view_monospace(view, 1);
    set_view_text_padding(view);
    #[cfg(have_gsv)]
    apply_vscode_scheme(buf, view);
    let click = gtk::gtk_gesture_click_new();
    connect(click.cast(), c"pressed", on_view_double_click as unsafe extern "C" fn(_, _, _, _, _), dt.cast());
    gtk::gtk_widget_add_controller(view, click.cast());
    *out_buf = buf;
    view
}

unsafe fn tab_label_new(dt: *mut DiffTab, title: *const c_char) -> *mut GtkWidget {
    let hbox = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    let icon = icon_image_new(c"view-dual".as_ptr());
    gtk::gtk_box_append(hbox.cast(), icon);

    let lbl = gtk::gtk_label_new(title);
    gtk::gtk_label_set_ellipsize(lbl.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_max_width_chars(lbl.cast(), DIFF_TAB_MAX_CHARS);
    // As wide as the title (up to DIFF_TAB_MAX_CHARS) even when tabs are crowded
    let chars = glib::g_utf8_strlen(title, -1);
    gtk::gtk_label_set_width_chars(lbl.cast(), chars.min(DIFF_TAB_MAX_CHARS as std::ffi::c_long) as c_int);
    gtk::gtk_box_append(hbox.cast(), lbl);
    gtk::gtk_widget_set_tooltip_text(hbox, title);

    let rclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(rclick.cast(), gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as c_uint);
    connect(rclick.cast(), c"pressed", on_tab_right_click as unsafe extern "C" fn(_, _, _, _, _), dt.cast());
    gtk::gtk_widget_add_controller(hbox, rclick.cast());

    let mclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(mclick.cast(), gtk4::gdk::ffi::GDK_BUTTON_MIDDLE as c_uint);
    connect(mclick.cast(), c"released", on_tab_middle_click as unsafe extern "C" fn(_, _, _, _, _), dt.cast());
    gtk::gtk_widget_add_controller(hbox, mclick.cast());

    gobject::g_object_ref_sink(hbox.cast()).cast()
}

unsafe fn header_new(text: *const c_char) -> *mut GtkWidget {
    let hdr = gtk::gtk_label_new(text);
    gtk::gtk_widget_add_css_class(hdr, c"diff-pane-header".as_ptr());
    gtk::gtk_label_set_xalign(hdr.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(hdr.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_START);
    hdr
}

unsafe fn scroll_new(child: *mut GtkWidget) -> *mut GtkWidget {
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_widget_set_hexpand(scroll, glib::GTRUE);
    gtk::gtk_widget_set_vexpand(scroll, glib::GTRUE);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), child);
    scroll
}

unsafe fn bar_button(icon: &CStr, tip: *const c_char, handler: unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void),
                     dt: *mut DiffTab) -> *mut GtkWidget {
    let b = icon_button_new(icon.as_ptr(), tip);
    gtk::gtk_widget_set_focusable(b, glib::GFALSE);
    connect(b.cast(), c"clicked", handler, dt.cast());
    b
}

#[allow(clippy::too_many_arguments)]
unsafe fn diff_tab_create(app: *mut AppData, kind: c_int, title: *const c_char, left_label: *const c_char,
                          left_path: *const c_char, left_text: *const c_char, right_label: *const c_char,
                          right_path: *const c_char, right_text: *const c_char, lang_hint: *const c_char) {
    let empty_gutter = || DiffGutterPane {
        doc_ptr: std::ptr::null(),
        is_right: 0,
        area: null_mut(),
        view: null_mut(),
        buf: null_mut(),
        vadj: null_mut(),
        width: 0,
    };
    let dt = Box::into_raw(Box::new(DiffTab {
        app,
        root: null_mut(),
        tab_label: null_mut(),
        stats_label: null_mut(),
        hunk_label: null_mut(),
        prev_btn: null_mut(),
        next_btn: null_mut(),
        split_btn: null_mut(),
        unified_btn: null_mut(),
        swap_btn: null_mut(),
        refresh_btn: null_mut(),
        edit_btn: null_mut(),
        stack: null_mut(),
        paned: null_mut(),
        left_hdr: null_mut(),
        right_hdr: null_mut(),
        left_scroll: null_mut(),
        right_scroll: null_mut(),
        left_view: null_mut(),
        right_view: null_mut(),
        left_buf: null_mut(),
        right_buf: null_mut(),
        left_gutter: empty_gutter(),
        right_gutter: empty_gutter(),
        syncing_scroll: false,
        unified_scroll: null_mut(),
        unified_view: null_mut(),
        unified_buf: null_mut(),
        unified_hunks: glib::g_array_new(0, 0, std::mem::size_of::<c_uint>() as c_uint),
        unified_src_lines: glib::g_array_new(0, 0, std::mem::size_of::<c_int>() as c_uint),
        unified_src_right: glib::g_array_new(0, 0, std::mem::size_of::<Gboolean>() as c_uint),
        src_kind: kind,
        left_label: glib::g_strdup(left_label),
        right_label: glib::g_strdup(right_label),
        left_path: glib::g_strdup(left_path),
        right_path: glib::g_strdup(right_path),
        left_text_init: glib::g_strdup(left_text),
        right_text_init: glib::g_strdup(right_text),
        lang_hint: glib::g_strdup(lang_hint),
        swapped: false,
        doc: null_mut(),
        current_hunk: -1,
        cancellable: null_mut(),
        closed: false,
        pending_key: 0,
        nav_prefix: PREFIX_NONE,
    }));
    let d = &mut *dt;

    let root = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_hexpand(root, glib::GTRUE);
    gtk::gtk_widget_set_vexpand(root, glib::GTRUE);
    d.root = root;

    // Top toolbar
    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_add_css_class(bar, c"diff-tab-bar".as_ptr());

    d.stats_label = gtk::gtk_label_new(tr_static("Comparing…"));
    gtk::gtk_label_set_xalign(d.stats_label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(d.stats_label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(d.stats_label, glib::GTRUE);
    gtk::gtk_box_append(bar.cast(), d.stats_label);

    d.hunk_label = gtk::gtk_label_new(c"".as_ptr());
    gtk::gtk_widget_add_css_class(d.hunk_label, c"dim-label".as_ptr());
    gtk::gtk_box_append(bar.cast(), d.hunk_label);

    let nav_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_add_css_class(nav_box, c"linked".as_ptr());
    d.prev_btn = bar_button(c"go-previous", tr_static("Previous Hunk (Alt+Up / [c)"), on_prev_hunk_clicked, dt);
    d.next_btn = bar_button(c"go-next", tr_static("Next Hunk (Alt+Down / ]c)"), on_next_hunk_clicked, dt);
    gtk::gtk_box_append(nav_box.cast(), d.prev_btn);
    gtk::gtk_box_append(nav_box.cast(), d.next_btn);
    gtk::gtk_box_append(bar.cast(), nav_box);

    let mode_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_add_css_class(mode_box, c"linked".as_ptr());
    d.split_btn = gtk::gtk_toggle_button_new_with_label(tr_static("Split"));
    d.unified_btn = gtk::gtk_toggle_button_new_with_label(tr_static("Unified"));
    gtk::gtk_toggle_button_set_group(d.unified_btn.cast(), d.split_btn.cast());
    gtk::gtk_toggle_button_set_active(d.split_btn.cast(), glib::GTRUE);
    gtk::gtk_widget_set_focusable(d.split_btn, glib::GFALSE);
    gtk::gtk_widget_set_focusable(d.unified_btn, glib::GFALSE);
    connect(d.split_btn.cast(), c"toggled", on_mode_toggled as unsafe extern "C" fn(_, _), dt.cast());
    connect(d.unified_btn.cast(), c"toggled", on_mode_toggled as unsafe extern "C" fn(_, _), dt.cast());
    gtk::gtk_box_append(mode_box.cast(), d.split_btn);
    gtk::gtk_box_append(mode_box.cast(), d.unified_btn);
    gtk::gtk_box_append(bar.cast(), mode_box);

    d.swap_btn = bar_button(c"swap-horizontal", tr_static("Swap Left and Right Sides"), on_swap_clicked, dt);
    gtk::gtk_box_append(bar.cast(), d.swap_btn);
    d.refresh_btn = bar_button(c"view-refresh", tr_static("Refresh Comparison (F5)"), on_refresh_clicked, dt);
    gtk::gtk_box_append(bar.cast(), d.refresh_btn);
    d.edit_btn = bar_button(c"document-edit", tr_static("Edit File at Current Line (Enter)"), on_edit_clicked, dt);
    gtk::gtk_box_append(bar.cast(), d.edit_btn);

    gtk::gtk_box_append(root.cast(), bar);

    // Stack: Split vs Unified
    d.stack = gtk::gtk_stack_new();
    gtk::gtk_widget_set_hexpand(d.stack, glib::GTRUE);
    gtk::gtk_widget_set_vexpand(d.stack, glib::GTRUE);

    // Split page
    d.paned = gtk::gtk_paned_new(gtk::GTK_ORIENTATION_HORIZONTAL);
    paned_use_thin_handle(d.paned);
    gtk::gtk_paned_set_resize_start_child(d.paned.cast(), glib::GTRUE);
    gtk::gtk_paned_set_resize_end_child(d.paned.cast(), glib::GTRUE);
    gtk::gtk_paned_set_shrink_start_child(d.paned.cast(), glib::GTRUE);
    gtk::gtk_paned_set_shrink_end_child(d.paned.cast(), glib::GTRUE);

    let doc_ptr: *const *mut SideDiffDoc = &d.doc;
    let lbox = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    d.left_hdr = header_new(left_label);
    gtk::gtk_box_append(lbox.cast(), d.left_hdr);
    d.left_view = make_diff_view(&mut d.left_buf, dt);
    d.left_scroll = scroll_new(d.left_view);
    gtk::gtk_box_append(lbox.cast(), d.left_scroll);
    diff_gutter_pane_init(&mut d.left_gutter, doc_ptr, d.left_view, d.left_buf, d.left_scroll, glib::GFALSE);

    let rbox = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    d.right_hdr = header_new(right_label);
    gtk::gtk_box_append(rbox.cast(), d.right_hdr);
    d.right_view = make_diff_view(&mut d.right_buf, dt);
    d.right_scroll = scroll_new(d.right_view);
    gtk::gtk_box_append(rbox.cast(), d.right_scroll);
    diff_gutter_pane_init(&mut d.right_gutter, doc_ptr, d.right_view, d.right_buf, d.right_scroll, glib::GTRUE);

    type Scroll = unsafe extern "C" fn(*mut gtk::GtkAdjustment, *mut c_void);
    connect(gtk::gtk_scrolled_window_get_vadjustment(d.left_scroll.cast()).cast(), c"value-changed",
            on_left_vscroll as Scroll, dt.cast());
    connect(gtk::gtk_scrolled_window_get_vadjustment(d.right_scroll.cast()).cast(), c"value-changed",
            on_right_vscroll as Scroll, dt.cast());
    connect(gtk::gtk_scrolled_window_get_hadjustment(d.left_scroll.cast()).cast(), c"value-changed",
            on_left_hscroll as Scroll, dt.cast());
    connect(gtk::gtk_scrolled_window_get_hadjustment(d.right_scroll.cast()).cast(), c"value-changed",
            on_right_hscroll as Scroll, dt.cast());

    gtk::gtk_paned_set_start_child(d.paned.cast(), lbox);
    gtk::gtk_paned_set_end_child(d.paned.cast(), rbox);
    gtk::gtk_stack_add_named(d.stack.cast(), d.paned, c"split".as_ptr());

    // Unified page
    d.unified_view = make_diff_view(&mut d.unified_buf, dt);
    d.unified_scroll = scroll_new(d.unified_view);
    gtk::gtk_stack_add_named(d.stack.cast(), d.unified_scroll, c"unified".as_ptr());

    gtk::gtk_stack_set_visible_child_name(d.stack.cast(), c"split".as_ptr());
    gtk::gtk_box_append(root.cast(), d.stack);

    focus_route_mark_focus(d.right_view);
    editor_page_set_movable(root);

    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", on_key_pressed as unsafe extern "C" fn(_, _, _, _, _) -> _, dt.cast());
    gtk::gtk_widget_add_controller(root, keys);

    d.tab_label = tab_label_new(dt, title);
    gobject::g_object_set_data_full(root.cast(), DIFF_TAB_KEY.as_ptr(), dt.cast(), Some(tab_free));
    connect(root.cast(), c"destroy", on_root_destroy as unsafe extern "C" fn(_, _), dt.cast());

    if (*app).diff_pages.is_null() {
        (*app).diff_pages = glib::g_ptr_array_new();
    }
    glib::g_ptr_array_add((*app).diff_pages, root.cast());

    editor_add_page_like_file(app, root, d.tab_label);
    let nb = notebook_of(root);
    if !nb.is_null() {
        gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, root));
    }
    gtk::gtk_widget_grab_focus(d.right_view);
    update_headers(dt);
    start_diff_load(dt);
}

// ---------------------------------------------------------------------------
// Public entry points
// ---------------------------------------------------------------------------

/// # Safety
/// `app` NULL or the application; paths NULL or C strings.
pub unsafe extern "C" fn diff_tab_open_files(app: *mut AppData, left_path: *const c_char, right_path: *const c_char) {
    if app.is_null() || left_path.is_null() || right_path.is_null() || (*app).notebook.is_null() {
        return;
    }
    let lbase = basename(left_path);
    let rbase = basename(right_path);
    let mut title = lbase;
    title.extend_from_slice(" ↔ ".as_bytes());
    title.extend_from_slice(&rbase);
    let title = strdup(&title);
    let rbase = strdup(&rbase);
    diff_tab_create(app, DIFF_SRC_FILES, title, left_path, left_path, null_mut(), right_path, right_path, null_mut(),
                    rbase);
    glib::g_free(title.cast());
    glib::g_free(rbase.cast());
}

/// # Safety
/// `app` NULL or the application; `path`, `right_text` NULL or C strings.
pub unsafe extern "C" fn diff_tab_open_head(app: *mut AppData, path: *const c_char, right_text: *const c_char) {
    if app.is_null() || path.is_null() || (*app).notebook.is_null() {
        return;
    }
    let base = basename(path);
    let title = strdup(&printf_s(&tr("%s (HEAD)"), &base));
    let llabel = strdup(&printf_s(&tr("%s (HEAD)"), &base));
    let rlabel = if !right_text.is_null() {
        strdup(&printf_s(&tr("%s (Buffer)"), &base))
    } else {
        strdup(&printf_s(&tr("%s (Working Tree)"), &base))
    };
    let cbase = strdup(&base);
    diff_tab_create(app, DIFF_SRC_HEAD, title, llabel, null_mut(), null_mut(), rlabel, path, right_text, cbase);
    for p in [rlabel, llabel, title, cbase] {
        glib::g_free(p.cast());
    }
}

/// # Safety
/// `app` NULL or the application; the strings NULL or C strings.
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn diff_tab_open_texts(app: *mut AppData, title: *const c_char, left_label: *const c_char,
                                             left_path: *const c_char, left_text: *const c_char,
                                             right_label: *const c_char, right_path: *const c_char,
                                             right_text: *const c_char, lang_hint: *const c_char) {
    if app.is_null() || (*app).notebook.is_null() {
        return;
    }
    diff_tab_create(app, DIFF_SRC_TEXTS, if title.is_null() { tr_static("Diff") } else { title },
                    if left_label.is_null() { tr_static("Left") } else { left_label }, left_path, left_text,
                    if right_label.is_null() { tr_static("Right") } else { right_label }, right_path, right_text,
                    lang_hint);
}

unsafe fn focused_diff_tab(app: *mut AppData) -> *mut DiffTab {
    if app.is_null() || (*app).window.is_null() {
        return null_mut();
    }
    let mut w = gtk::gtk_window_get_focus((*app).window);
    while !w.is_null() {
        let dt = tab_of(w);
        if !dt.is_null() {
            return dt;
        }
        w = gtk::gtk_widget_get_parent(w);
    }
    null_mut()
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn diff_tab_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return glib::GFALSE;
    }
    let mut dt = focused_diff_tab(app);
    if dt.is_null() && !(*app).notebook.is_null() {
        let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
        let cur = gtk::gtk_notebook_get_current_page(nb);
        dt = if cur >= 0 { tab_of(gtk::gtk_notebook_get_nth_page(nb, cur)) } else { null_mut() };
        if !dt.is_null() && gtk::gtk_widget_get_mapped((*dt).root) == 0 {
            dt = null_mut();
        }
    }
    if dt.is_null() || (*dt).closed {
        return glib::GFALSE;
    }
    close_tab(dt);
    glib::GTRUE
}

unsafe extern "C" fn unref_page(data: *mut c_void) {
    gobject::g_object_unref(data.cast());
}

/// # Safety
/// `app` NULL or the application; `ws` NULL or one of its workspaces.
pub unsafe extern "C" fn diff_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let mut i = gtk::gtk_notebook_get_n_pages(nb) - 1;
    while i >= 0 {
        let page = gtk::gtk_notebook_get_nth_page(nb, i);
        if !tab_of(page).is_null() {
            if (*ws).diff_pages.is_null() {
                (*ws).diff_pages = glib::g_ptr_array_new_with_free_func(Some(unref_page));
            }
            glib::g_ptr_array_insert((*ws).diff_pages, 0, gobject::g_object_ref(page.cast()).cast());
            gtk::gtk_notebook_remove_page(nb, i);
        }
        i -= 1;
    }
}

/// # Safety
/// As diff_tab_workspace_hidden().
pub unsafe extern "C" fn diff_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).diff_pages.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let pages = (*ws).diff_pages;
    for i in 0..(*pages).len as usize {
        let root: *mut GtkWidget = (*(*pages).pdata.add(i)).cast();
        let dt = tab_of(root);
        if dt.is_null() {
            continue;
        }
        gtk::gtk_notebook_append_page(nb, root, (*dt).tab_label);
        gtk::gtk_notebook_set_tab_reorderable(nb, root, glib::GTRUE);
        gtk::gtk_notebook_set_tab_detachable(nb, root, glib::GTRUE);
    }
    (*ws).diff_pages = null_mut();
    glib::g_ptr_array_unref(pages);
}

/// # Safety
/// As diff_tab_workspace_hidden().
pub unsafe extern "C" fn diff_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let cur = (*app).current_ws;
    if cur >= 0 && cur < (*app).num_workspaces && (cur as usize) < (&(*app).workspaces).len()
        && std::ptr::eq(ws, &(&(*app).workspaces)[cur as usize])
    {
        diff_tab_workspace_hidden(app, ws);
    }
    if !(*ws).diff_pages.is_null() {
        let pages = (*ws).diff_pages;
        (*ws).diff_pages = null_mut();
        glib::g_ptr_array_unref(pages);
    }
}
