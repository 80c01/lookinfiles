//! Completion by the kernel in the code cells of a Jupyter notebook tab
//! (see ipynb_tab_private.rs): Tab after a word, or Ctrl+Space, asks the
//! running kernel for the completions at the cursor (as JupyterLab does);
//! one match is put in at once, several show in a list under the word,
//! filtered as you type. The list is a popover on the tab's root that never
//! takes the focus: the source view keeps it, and the tab's key handler
//! gives the list its keys first (ipynb_complete_key()).
//!
//! Written on the C API of GTK, as the C was.

use crate::gettext::tr_static;
use crate::glib::Gboolean;
use crate::jupyter::ipynb_kernel::IpynbKernel;
use crate::jupyter::ipynb_tab_private::*;
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::mem::MaybeUninit;
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;

/// Matches in the list (an empty word can give thousands)
const MAX_SHOWN: c_uint = 200;

/// IpynbKernelState
const KERNEL_IDLE: c_int = 2;
const KERNEL_BUSY: c_int = 3;

/// IpynbComplete, field for field as the C had it
#[repr(C)]
pub struct IpynbComplete {
    popover: *mut Widget,
    list: *mut Widget,
    shown: *mut gtk::GtkStringList, // the matches in the list
    selection: *mut gtk::GtkSingleSelection,
    view: *mut Widget, // the source view asked from (weak), or NULL
    serial: c_uint,    // the last request
    waiting: c_uint,   // the request answered next, 0: none
    request_cursor: c_int, // where the cursor was then (characters)
    request_chars: c_int,  // how long the code was then
    visible: Gboolean,
    applying: Gboolean, // putting a match in: not a change to follow
    matches: *mut *mut c_char, // the kernel's answer
    kinds: *mut gl::GHashTable, // match -> its kind ("function"...)
    start: c_int,               // the code it replaces, when asked
    end: c_int,
}

static CSS_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

unsafe fn ensure_css() {
    if CSS_DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    theme_add_css(
        concat!(
            "popover.ipynb-complete > contents { padding: 2px; background-color: @bg_raised;",
            " border: 1px solid @border_strong; }",
            ".ipynb-complete-name { font-family: @font_code; font-size: @size_code; }",
            ".ipynb-complete-kind { font-family: @font_code; font-size: @size_small; color: @accent_fg;",
            " background-color: @bg_block; border-radius: 3px; padding: 0 4px; }\0"
        )
        .as_ptr()
        .cast(),
    );
}

unsafe fn complete_ptr(t: &IpynbTab) -> *mut IpynbComplete {
    let t = std::ptr::from_ref(t).cast_mut();
    (*t).complete.get().cast()
}

unsafe fn complete_of(t: &IpynbTab) -> *mut IpynbComplete {
    let t = std::ptr::from_ref(t).cast_mut();
    if (*t).complete.get().is_null() {
        let c = gl::g_malloc0(std::mem::size_of::<IpynbComplete>()) as *mut IpynbComplete;
        (*c).kinds = gl::g_hash_table_new_full(Some(gl::g_str_hash), Some(gl::g_str_equal), Some(gl::g_free),
                                               Some(gl::g_free));
        (*t).complete.set(c.cast());
    }
    complete_ptr(&*t)
}

unsafe fn view_buffer(c: *mut IpynbComplete) -> *mut gtk::GtkTextBuffer {
    if (*c).view.is_null() {
        null_mut()
    } else {
        gtk::gtk_text_view_get_buffer((*c).view.cast())
    }
}

unsafe fn set_view(c: *mut IpynbComplete, view: *mut Widget) {
    if (*c).view == view {
        return;
    }
    let slot = std::ptr::addr_of_mut!((*c).view) as *mut *mut c_void;
    if !(*c).view.is_null() {
        gobject::g_object_remove_weak_pointer((*c).view.cast(), slot);
    }
    (*c).view = view;
    if !view.is_null() {
        gobject::g_object_add_weak_pointer(view.cast(), slot);
    }
}

/// Hide the list (an answer still awaited is dropped)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_complete_hide(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    let c = complete_ptr(&*t);
    if c.is_null() {
        return;
    }
    (*c).waiting = 0;
    if (*c).visible != 0 && !(*c).popover.is_null() {
        gtk::gtk_popover_popdown((*c).popover.cast());
    }
    (*c).visible = 0;
}

/// Free it all (the tab is closing)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_complete_release(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    let c = complete_ptr(&*t);
    if c.is_null() {
        return;
    }
    (*t).complete.set(null_mut());
    set_view(c, null_mut());
    if !(*c).popover.is_null() {
        gtk::gtk_widget_unparent((*c).popover);
    }
    if !(*c).selection.is_null() {
        gobject::g_object_unref((*c).selection.cast());
        (*c).selection = null_mut();
    }
    gl::g_strfreev((*c).matches);
    gl::g_hash_table_unref((*c).kinds);
    gl::g_free(c.cast());
}

/// The short tag of a kind, as the editor's completion shows it
fn kind_tag(kind: Option<&[u8]>) -> Option<&'static CStr> {
    const TAGS: [(&[u8], &CStr); 10] = [
        (b"function", c"fn"),
        (b"class", c"cls"),
        (b"module", c"mod"),
        (b"instance", c"var"),
        (b"keyword", c"kw"),
        (b"statement", c"var"),
        (b"param", c"par"),
        (b"property", c"prop"),
        (b"path", c"path"),
        (b"magic", c"mag"),
    ];
    let kind = kind?;
    TAGS.iter().find(|(k, _)| *k == kind).map(|(_, tag)| *tag)
}

unsafe fn insert_iter(buffer: *mut gtk::GtkTextBuffer) -> gtk::GtkTextIter {
    let mut it = MaybeUninit::<gtk::GtkTextIter>::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, it.as_mut_ptr(), gtk::gtk_text_buffer_get_insert(buffer));
    it.assume_init()
}

unsafe fn offset_iter(buffer: *mut gtk::GtkTextBuffer, offset: c_int) -> gtk::GtkTextIter {
    let mut it = MaybeUninit::<gtk::GtkTextIter>::zeroed();
    gtk::gtk_text_buffer_get_iter_at_offset(buffer, it.as_mut_ptr(), offset);
    it.assume_init()
}

/// Put the match in place of the word (and of what was typed since)
unsafe fn apply_match(t: &IpynbTab, m: *const c_char) {
    let t = std::ptr::from_ref(t).cast_mut();
    let c = complete_ptr(&*t);
    let buffer = view_buffer(c);
    if buffer.is_null() || m.is_null() {
        ipynb_complete_hide(&*t);
        return;
    }
    let grown = gtk::gtk_text_buffer_get_char_count(buffer).wrapping_sub((*c).request_chars);
    let mut start = offset_iter(buffer, (*c).start);
    let mut end = offset_iter(buffer, (*c).end.wrapping_add(grown).max((*c).start));
    let cursor = insert_iter(buffer);
    if gtk::gtk_text_iter_compare(&cursor, &end) > 0 {
        end = cursor;
    }
    if gtk::gtk_text_iter_compare(&end, &start) < 0 {
        end = start;
    }
    let valid = gl::g_utf8_make_valid(m, -1);
    (*c).applying = 1;
    gtk::gtk_text_buffer_begin_user_action(buffer);
    gtk::gtk_text_buffer_delete(buffer, &mut start, &mut end);
    gtk::gtk_text_buffer_insert(buffer, &mut start, valid, -1);
    gtk::gtk_text_buffer_end_user_action(buffer);
    (*c).applying = 0;
    gl::g_free(valid.cast());
    ipynb_complete_hide(&*t);
}

unsafe fn apply_selected(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    let c = complete_ptr(&*t);
    let pos = gtk::gtk_single_selection_get_selected((*c).selection);
    let m = if pos != gtk::GTK_INVALID_LIST_POSITION { gtk::gtk_string_list_get_string((*c).shown, pos) } else { null() };
    apply_match(&*t, m);
}

unsafe extern "C" fn on_row_activate(_list: *mut gtk::GtkListView, pos: c_uint, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    gtk::gtk_single_selection_set_selected((*complete_ptr(&*t)).selection, pos);
    apply_selected(&*t);
}

unsafe extern "C" fn on_setup(_factory: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                              _data: *mut c_void) {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_set_margin_start(bx, 4);
    gtk::gtk_widget_set_margin_end(bx, 6);
    let kind = gtk::gtk_label_new(null());
    gtk::gtk_widget_add_css_class(kind, c"ipynb-complete-kind".as_ptr());
    gtk::gtk_label_set_width_chars(kind.cast(), 4);
    gtk::gtk_box_append(bx.cast(), kind);
    let name = gtk::gtk_label_new(null());
    gtk::gtk_widget_add_css_class(name, c"ipynb-complete-name".as_ptr());
    gtk::gtk_label_set_xalign(name.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(name.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(name, 1);
    gtk::gtk_box_append(bx.cast(), name);
    gtk::gtk_list_item_set_child(item, bx);
}

unsafe extern "C" fn on_bind(_factory: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                             data: *mut c_void) {
    let t = data as *mut IpynbTab;
    let bx = gtk::gtk_list_item_get_child(item);
    let kind = gtk::gtk_widget_get_first_child(bx);
    let name = gtk::gtk_widget_get_last_child(bx);
    let m = gtk::gtk_string_object_get_string(gtk::gtk_list_item_get_item(item).cast());
    gtk::gtk_label_set_text(name.cast(), m);
    let c = complete_ptr(&*t);
    let tag = if c.is_null() {
        None
    } else {
        let k = gl::g_hash_table_lookup((*c).kinds, m.cast()) as *const c_char;
        kind_tag(if k.is_null() { None } else { Some(CStr::from_ptr(k).to_bytes()) })
    };
    gtk::gtk_label_set_text(kind.cast(), tag.map_or(c"".as_ptr(), |s| s.as_ptr()));
    gtk::gtk_widget_set_visible(kind, tag.is_some() as Gboolean);
}

unsafe fn ensure_popover(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    let c = complete_ptr(&*t);
    if !(*c).popover.is_null() {
        return;
    }
    ensure_css();
    let popover = gtk::gtk_popover_new();
    (*c).popover = popover;
    gtk::gtk_widget_add_css_class(popover, c"ipynb-complete".as_ptr());
    gtk::gtk_popover_set_autohide(popover.cast(), 0);
    gtk::gtk_popover_set_has_arrow(popover.cast(), 0);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    gtk::gtk_widget_set_halign(popover, gtk::GTK_ALIGN_START); // under the word, not centred on it
    gtk::gtk_widget_set_can_focus(popover, 0);
    gtk::gtk_widget_set_parent(popover, (*t).root.get());
    (*c).shown = gtk::gtk_string_list_new(null());
    (*c).selection = gtk::gtk_single_selection_new((*c).shown.cast()); // takes it
    let factory = gtk::gtk_signal_list_item_factory_new();
    type Item = unsafe extern "C" fn(*mut gtk::GtkSignalListItemFactory, *mut gtk::GtkListItem, *mut c_void);
    connect(factory.cast(), c"setup", on_setup as Item, null_mut());
    connect(factory.cast(), c"bind", on_bind as Item, t.cast());
    let list = gtk::gtk_list_view_new(gobject::g_object_ref((*c).selection.cast()).cast(), factory);
    (*c).list = list;
    gtk::gtk_list_view_set_single_click_activate(list.cast(), 1);
    gtk::gtk_widget_set_can_focus(list, 0);
    type Activate = unsafe extern "C" fn(*mut gtk::GtkListView, c_uint, *mut c_void);
    connect(list.cast(), c"activate", on_row_activate as Activate, t.cast());
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_propagate_natural_height(scroll.cast(), 1);
    gtk::gtk_scrolled_window_set_max_content_height(scroll.cast(), 240);
    gtk::gtk_widget_set_size_request(scroll, 320, -1);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), list);
    gtk::gtk_popover_set_child(popover.cast(), scroll);
}

/// Show the list under the start of the word
unsafe fn place(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    let c = complete_ptr(&*t);
    let buffer = view_buffer(c);
    let at = offset_iter(buffer, (*c).start);
    let mut r = gdk::GdkRectangle { x: 0, y: 0, width: 0, height: 0 };
    gtk::gtk_text_view_get_iter_location((*c).view.cast(), &at, &mut r);
    let (mut wx, mut wy) = (0, 0);
    gtk::gtk_text_view_buffer_to_window_coords((*c).view.cast(), gtk::GTK_TEXT_WINDOW_WIDGET, r.x, r.y, &mut wx,
                                               &mut wy);
    let point = gtk4::graphene::ffi::graphene_point_t { x: wx as f32, y: wy as f32 };
    let mut p = MaybeUninit::<gtk4::graphene::ffi::graphene_point_t>::zeroed();
    if gtk::gtk_widget_compute_point((*c).view, (*t).root.get(), &point, p.as_mut_ptr()) == 0 {
        ipynb_complete_hide(&*t);
        return;
    }
    let p = p.assume_init();
    let rect = gdk::GdkRectangle { x: p.x as c_int, y: p.y as c_int, width: r.width.max(1), height: r.height.max(1) };
    gtk::gtk_popover_set_pointing_to((*c).popover.cast(), &rect);
    if (*c).visible == 0 {
        (*c).visible = 1;
        gtk::gtk_popover_popup((*c).popover.cast());
    }
}

/// The list again for the word typed so far (from the start of the
/// replaced code to the cursor); hidden when the cursor left the word
unsafe fn refilter(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    let c = complete_ptr(&*t);
    let buffer = view_buffer(c);
    if buffer.is_null() || (*c).matches.is_null() {
        ipynb_complete_hide(&*t);
        return;
    }
    let cursor = insert_iter(buffer);
    let start = offset_iter(buffer, (*c).start);
    if gtk::gtk_text_iter_compare(&cursor, &start) < 0 {
        ipynb_complete_hide(&*t);
        return;
    }
    let typed = gtk::gtk_text_iter_get_slice(&start, &cursor);
    // A slice of the buffer: valid UTF-8
    let space = CStr::from_ptr(typed)
        .to_str()
        .map_or(false, |s| s.chars().any(|ch| gl::g_unichar_isspace(ch as u32) != 0));
    if space {
        gl::g_free(typed.cast());
        ipynb_complete_hide(&*t);
        return;
    }
    // Nothing typed since the request: every match (a kernel may complete
    // what does not start with the word, a dictionary key, a path)
    let all = gtk::gtk_text_iter_get_offset(&cursor) == (*c).request_cursor;
    let low = gl::g_utf8_casefold(typed, -1);
    let low_bytes = CStr::from_ptr(low).to_bytes();
    let mut kept: Vec<*const c_char> = Vec::new();
    let mut i = 0;
    while !(*(*c).matches.add(i)).is_null() && (kept.len() as c_uint) < MAX_SHOWN {
        let entry = *(*c).matches.add(i);
        let m = gl::g_utf8_casefold(entry, -1);
        if all || CStr::from_ptr(m).to_bytes().starts_with(low_bytes) {
            kept.push(entry);
        }
        gl::g_free(m.cast());
        i += 1;
    }
    gl::g_free(low.cast());
    gl::g_free(typed.cast());
    if kept.is_empty() {
        ipynb_complete_hide(&*t);
        return;
    }
    ensure_popover(&*t);
    kept.push(null());
    gtk::gtk_string_list_splice((*c).shown, 0, gio::g_list_model_get_n_items((*c).shown.cast()), kept.as_ptr());
    gtk::gtk_single_selection_set_selected((*c).selection, 0);
    gtk::gtk_list_view_scroll_to((*c).list.cast(), 0, gtk::GTK_LIST_SCROLL_NONE, null_mut());
    place(&*t);
}

/// The kernel's answer to a request (ipynb_kernel.rs)
///
/// # Safety
/// `t` is a notebook tab; `matches` and `kinds` NULL-terminated, `kinds` as
/// long as `matches`.
pub unsafe fn ipynb_complete_reply(t: &IpynbTab, request: c_uint, matches: *const *const c_char,
                                              kinds: *const *const c_char, start: c_int, end: c_int) {
    let t = std::ptr::from_ref(t).cast_mut();
    let c = complete_ptr(&*t);
    if c.is_null() || request == 0 || request != (*c).waiting {
        return;
    }
    (*c).waiting = 0;
    let buffer = view_buffer(c);
    if buffer.is_null() || gtk::gtk_widget_has_focus((*c).view) == 0 {
        return;
    }
    if (*matches).is_null() {
        ipynb_tab_set_status(&*t, tr_static("No completions"), 0);
        return;
    }
    gl::g_strfreev((*c).matches);
    (*c).matches = gl::g_strdupv(matches as *mut *mut c_char);
    gl::g_hash_table_remove_all((*c).kinds);
    let mut i = 0;
    while !(*matches.add(i)).is_null() {
        let kind = *kinds.add(i);
        if !kind.is_null() && *kind != 0 {
            gl::g_hash_table_replace((*c).kinds, gl::g_strdup(*matches.add(i)).cast(), gl::g_strdup(kind).cast());
        }
        i += 1;
    }
    (*c).start = start.min((*c).request_cursor);
    (*c).end = end.max((*c).start);
    // One match, and nothing typed since: put it in, as JupyterLab does
    let cursor = insert_iter(buffer);
    if (*matches.add(1)).is_null() && gtk::gtk_text_iter_get_offset(&cursor) == (*c).request_cursor {
        apply_match(&*t, *matches);
        return;
    }
    refilter(&*t);
}

/// The source view of a code cell with the focus, or NULL
unsafe fn focused_code_view(t: &IpynbTab) -> *mut Widget {
    let t = std::ptr::from_ref(t).cast_mut();
    let root = gtk::gtk_widget_get_root((*t).root.get());
    let focus = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
    if focus.is_null() {
        return null_mut();
    }
    let Some(index) = (0..n_views(&*t)).find(|&i| view_index(&*t, i) == focus) else {
        return null_mut();
    };
    if (*t).doc.borrow().cell_type(index) == IPYNB_CELL_CODE {
        focus
    } else {
        null_mut()
    }
}

unsafe fn kernel_ready(t: &IpynbTab) -> bool {
    let t = std::ptr::from_ref(t).cast_mut();
    let Some(k) = (*t).kernel.get().cast::<IpynbKernel>().as_ref() else { return false };
    let state = k.state();
    state == KERNEL_IDLE || state == KERNEL_BUSY
}

/// Tab completes after a word, not at the start of a line or after a space
/// (it indents there), nor with a selection
unsafe fn tab_completes(buffer: *mut gtk::GtkTextBuffer) -> bool {
    if gtk::gtk_text_buffer_get_has_selection(buffer) != 0 {
        return false;
    }
    let cursor = insert_iter(buffer);
    if gtk::gtk_text_iter_starts_line(&cursor) != 0 {
        return false;
    }
    let mut before = cursor;
    gtk::gtk_text_iter_backward_char(&mut before);
    gl::g_unichar_isspace(gtk::gtk_text_iter_get_char(&before)) == 0
}

unsafe fn request(t: &IpynbTab, view: *mut Widget) {
    let t = std::ptr::from_ref(t).cast_mut();
    let c = complete_of(&*t);
    ipynb_complete_hide(&*t);
    set_view(c, view);
    let buffer = gtk::gtk_text_view_get_buffer(view.cast());
    let mut start = MaybeUninit::<gtk::GtkTextIter>::zeroed();
    let mut end = MaybeUninit::<gtk::GtkTextIter>::zeroed();
    gtk::gtk_text_buffer_get_bounds(buffer, start.as_mut_ptr(), end.as_mut_ptr());
    let cursor = insert_iter(buffer);
    let code = gtk::gtk_text_buffer_get_text(buffer, start.as_ptr(), end.as_ptr(), 1);
    (*c).request_cursor = gtk::gtk_text_iter_get_offset(&cursor);
    (*c).request_chars = gtk::gtk_text_buffer_get_char_count(buffer);
    (*c).serial = (*c).serial.wrapping_add(1);
    (*c).waiting = (*c).serial;
    if (*c).serial == 0 {
        (*c).serial = 1;
        (*c).waiting = 1;
    }
    if let Some(k) = (*t).kernel.get().cast::<IpynbKernel>().as_ref() {
        k.complete((*c).waiting, crate::glib::cstr(code).unwrap_or_default(), (*c).request_cursor);
    }
    gl::g_free(code.cast());
}

fn key(k: c_int) -> c_uint {
    k as c_uint
}

/// The completion keys (Tab, Ctrl+Space; while the list shows: Up, Down,
/// Page Up / Down, Enter or Tab to put the match in, Esc); TRUE when key
/// is taken. Called by the tab's key handler before its own keys.
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_complete_key(t: &IpynbTab, keyval: c_uint, mods: gdk::GdkModifierType) -> Gboolean {
    let t = std::ptr::from_ref(t).cast_mut();
    let c = complete_ptr(&*t);
    if !c.is_null() && (*c).visible != 0 {
        if mods == 0 {
            let n = gio::g_list_model_get_n_items((*c).shown.cast());
            let pos = gtk::gtk_single_selection_get_selected((*c).selection);
            let step: c_int = match keyval {
                k if k == key(gdk::GDK_KEY_Up) => -1,
                k if k == key(gdk::GDK_KEY_Down) => 1,
                k if k == key(gdk::GDK_KEY_Page_Up) => -8,
                k if k == key(gdk::GDK_KEY_Page_Down) => 8,
                k if k == key(gdk::GDK_KEY_Return) || k == key(gdk::GDK_KEY_KP_Enter) || k == key(gdk::GDK_KEY_Tab) => {
                    apply_selected(&*t);
                    return 1;
                }
                k if k == key(gdk::GDK_KEY_Escape) => {
                    ipynb_complete_hide(&*t);
                    return 1;
                }
                k if k == key(gdk::GDK_KEY_Left)
                    || k == key(gdk::GDK_KEY_Right)
                    || k == key(gdk::GDK_KEY_Home)
                    || k == key(gdk::GDK_KEY_End) =>
                {
                    ipynb_complete_hide(&*t);
                    return 0;
                }
                _ => return 0, // typed: the change filters the list
            };
            if n > 0 {
                let from = if pos == gtk::GTK_INVALID_LIST_POSITION { 0 } else { pos as c_int };
                let to = from.wrapping_add(step).clamp(0, n as c_int - 1);
                gtk::gtk_single_selection_set_selected((*c).selection, to as c_uint);
                gtk::gtk_list_view_scroll_to((*c).list.cast(), to as c_uint, gtk::GTK_LIST_SCROLL_NONE, null_mut());
            }
            return 1;
        }
        // A capital typed filters; Shift+Enter (run) and the other
        // shortcuts hide the list and do what they do
        let enter = keyval == key(gdk::GDK_KEY_Return)
            || keyval == key(gdk::GDK_KEY_KP_Enter)
            || keyval == key(gdk::GDK_KEY_ISO_Left_Tab);
        if mods == gdk::GDK_SHIFT_MASK && !enter {
            return 0;
        }
        ipynb_complete_hide(&*t);
    }
    let tab = keyval == key(gdk::GDK_KEY_Tab) && mods == 0;
    let space = keyval == key(gdk::GDK_KEY_space) && mods == gdk::GDK_CONTROL_MASK;
    if !tab && !space {
        return 0;
    }
    let view = focused_code_view(&*t);
    if view.is_null() {
        return 0;
    }
    if tab && !tab_completes(gtk::gtk_text_view_get_buffer(view.cast())) {
        return 0;
    }
    if !kernel_ready(&*t) {
        if tab {
            return 0; // indents, as without a kernel in JupyterLab
        }
        ipynb_tab_set_status(&*t, tr_static("Completion asks the kernel: run a cell to start it"), 0);
        return 1;
    }
    request(&*t, view);
    1
}

unsafe extern "C" fn on_buffer_changed(buffer: *mut gtk::GtkTextBuffer, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    let c = complete_ptr(&*t);
    if c.is_null() || (*c).applying != 0 || buffer != view_buffer(c) {
        return;
    }
    if (*c).visible != 0 {
        refilter(&*t);
    } else if (*c).waiting != 0 && gtk::gtk_text_buffer_get_char_count(buffer) < (*c).request_chars {
        (*c).waiting = 0; // erased while waiting: the answer is for other code
    }
}

unsafe extern "C" fn on_cursor_moved(buffer: *mut gtk::GtkTextBuffer, _pspec: *mut gobject::GParamSpec,
                                     data: *mut c_void) {
    let t = data as *mut IpynbTab;
    let c = complete_ptr(&*t);
    if !c.is_null() && (*c).visible != 0 && (*c).applying == 0 && buffer == view_buffer(c) {
        refilter(&*t);
    }
}

unsafe extern "C" fn on_focus_leave(ctrl: *mut gtk::GtkEventControllerFocus, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    let c = complete_ptr(&*t);
    if !c.is_null() && (*c).view == gtk::gtk_event_controller_get_widget(ctrl.cast()) {
        ipynb_complete_hide(&*t);
    }
}

/// Completion in the source view of a code cell
///
/// # Safety
/// `t` is a notebook tab, `view` a GtkTextView.
pub unsafe fn ipynb_complete_attach(t: &IpynbTab, view: *mut Widget) {
    let t = std::ptr::from_ref(t).cast_mut();
    let buffer = gtk::gtk_text_view_get_buffer(view.cast());
    type Changed = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut c_void);
    type Notify = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut gobject::GParamSpec, *mut c_void);
    type Leave = unsafe extern "C" fn(*mut gtk::GtkEventControllerFocus, *mut c_void);
    connect(buffer.cast(), c"changed", on_buffer_changed as Changed, t.cast());
    connect(buffer.cast(), c"notify::cursor-position", on_cursor_moved as Notify, t.cast());
    let focus = gtk::gtk_event_controller_focus_new();
    connect(focus.cast(), c"leave", on_focus_leave as Leave, t.cast());
    gtk::gtk_widget_add_controller(view, focus);
}
