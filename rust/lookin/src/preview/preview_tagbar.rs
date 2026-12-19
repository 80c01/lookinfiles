//! The tagbar of the preview (preview/preview_tagbar.rs, docs/previews.md):
//! the headings of the rendered preview (Markdown, HTML, Org, documents),
//! or the symbols of source code (preview_symbols.rs), beside the text, read
//! from the heading tags of the buffer (code_outline_heading_tag_level()),
//! so every format that tags its headings has one without a branch of its
//! own; a format whose headings are not in the text (PDF bookmarks) hands
//! them over with preview_tagbar_set_outline(). It follows the scrolling
//! and a click or Enter scrolls to the heading. Shown in previews with
//! headings when turned on; each workspace keeps its own choice, a new one
//! follows the preference (settings.ini: [Preview] tagbar).
//!
//! Written on the C API of GTK, as the C was.

use crate::code::code_outline_tree::{code_outline_heading_tag_level, code_outline_sort, CodeOutlineEntry};
use std::rc::Rc;
use crate::core::app_events::{app_emit, APP_EVENT_LAYOUT_CHANGED};
use crate::core::app_types::AppData;
use crate::core::settings_store::{settings_store_load, settings_store_path, settings_store_save};
use crate::gettext::tr;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::widgets::focus_route;
use crate::widgets::outline_pane::{OutlinePane, OutlinePaneCallbacks};
use gtk4::prelude::*;
use crate::widgets::panels::app_nav_style;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

/// After the last change of the buffer (a render)
const REFRESH_DELAY_MS: c_uint = 120;
/// Scrolling is followed after this pause
const SCROLL_DELAY_MS: c_uint = 80;

/// GDK keys and modifiers
const KEY_SHIFT_L: c_uint = 0xffe1;
const KEY_HYPER_R: c_uint = 0xffee;
const KEY_K_UPPER: c_uint = 0x04b;
const KEY_O_UPPER: c_uint = 0x04f;
const KEY_K: c_uint = gtk4::gdk::ffi::GDK_KEY_k as c_uint;
const KEY_O: c_uint = gtk4::gdk::ffi::GDK_KEY_o as c_uint;
use gtk4::gdk::ffi::GDK_SHIFT_MASK;
use gtk4::gdk::ffi::GDK_CONTROL_MASK;
use gtk4::gdk::ffi::GDK_ALT_MASK;
use gtk4::gdk::ffi::GDK_SUPER_MASK;
use crate::explorer::nav_keys::NAV_PREFIX_NONE;

struct PreviewTagbar {
    app: *mut AppData,
    view: *mut gtk::GtkTextView,
    buffer: *mut gtk::GtkTextBuffer,
    /// Or NULL
    vadj: *mut gtk::GtkAdjustment,
    pane: Option<OutlinePane>, // set right after the tagbar is made
    /// preview_tagbar_set_outline(), or NULL
    outline_owner: *mut gio::GCancellable,
    outline: Option<Rc<Vec<CodeOutlineEntry>>>,
    refresh_source: c_uint,
    scroll_source: c_uint,
    /// Line of the entry gone to, -1
    jump_line: c_int,
    /// The preview it was in (referenced), or NULL
    jump_owner: *mut gio::GCancellable,
    /// Ctrl+K pressed: Ctrl+O comes next
    chord_k: bool,
    /// Shown in the current workspace (when there are entries)
    wanted: bool,
}

type T = *mut PreviewTagbar;

impl PreviewTagbar {
    fn pane(&self) -> &OutlinePane {
        self.pane.as_ref().expect("the pane is set in preview_tagbar_wrap()")
    }
}

unsafe fn state(app: *mut AppData) -> T {
    if app.is_null() { null_mut() } else { (*app).preview_tagbar_state as T }
}

unsafe fn clear_source(id: &mut c_uint) {
    if *id != 0 {
        glib::g_source_remove(*id);
        *id = 0;
    }
}

unsafe fn clear_object<O>(p: &mut *mut O) {
    if !p.is_null() {
        gobject::g_object_unref((*p).cast());
        *p = null_mut();
    }
}

/// Forget object (a weak pointer at *slot), its handlers of pt disconnected
unsafe fn release<O>(pt: T, slot: *mut *mut O) {
    let object = *slot;
    if object.is_null() {
        return;
    }
    gobject::g_signal_handlers_disconnect_matched(object.cast(), gobject::G_SIGNAL_MATCH_DATA, 0, 0, null_mut(),
                                                  null_mut(), pt.cast());
    gobject::g_object_remove_weak_pointer(object.cast(), slot.cast());
    *slot = null_mut();
}

/// Follow object through a weak pointer at *slot
unsafe fn watch<O>(slot: *mut *mut O) {
    if !(*slot).is_null() {
        gobject::g_object_add_weak_pointer((*slot).cast(), slot.cast());
    }
}

unsafe extern "C" fn tagbar_free(data: *mut c_void) {
    let pt = data as T;
    (*pt).pane().detach();
    // The text view and its buffer may go first (the wrap destroyed with
    // them): the C read them freed here
    release(pt, &mut (*pt).buffer);
    release(pt, &mut (*pt).vadj);
    clear_source(&mut (*pt).refresh_source);
    clear_source(&mut (*pt).scroll_source);
    clear_object(&mut (*pt).outline_owner);
    clear_object(&mut (*pt).jump_owner);
    (*pt).outline = None;
    if (*(*pt).app).preview_tagbar_state == pt.cast() {
        (*(*pt).app).preview_tagbar_state = null_mut();
    }
    drop(Box::from_raw(pt));
}

// ---------------------------------------------------------------------------
// Headings of the buffer
// ---------------------------------------------------------------------------

unsafe fn tag_name(tag: *mut gtk::GtkTextTag) -> *mut c_char {
    let mut name: *mut c_char = null_mut();
    gobject::g_object_get(tag.cast(), c"name".as_ptr(), &mut name as *mut *mut c_char, std::ptr::null::<c_char>());
    name
}

unsafe extern "C" fn add_heading_tag(tag: *mut gtk::GtkTextTag, data: *mut c_void) {
    let name = tag_name(tag);
    if crate::glib::cstr(name).map_or(0, code_outline_heading_tag_level) > 0 {
        glib::g_ptr_array_add(data.cast(), tag.cast());
    }
    glib::g_free(name.cast());
}

/// One entry per line of each range of the tag
unsafe fn add_ranges(buffer: *mut gtk::GtkTextBuffer, tag: *mut gtk::GtkTextTag, level: c_int, out: &mut Vec<CodeOutlineEntry>) {
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_start_iter(buffer, &mut it);
    loop {
        if gtk::gtk_text_iter_starts_tag(&it, tag) != 0 {
            let mut end = it;
            gtk::gtk_text_iter_forward_to_tag_toggle(&mut end, tag);
            let mut line = it;
            while gtk::gtk_text_iter_compare(&line, &end) < 0 {
                let mut stop = line;
                if gtk::gtk_text_iter_ends_line(&stop) == 0 {
                    gtk::gtk_text_iter_forward_to_line_end(&mut stop);
                }
                if gtk::gtk_text_iter_compare(&stop, &end) > 0 {
                    stop = end;
                }
                let text = gtk::gtk_text_iter_get_text(&line, &stop);
                let e = CodeOutlineEntry::heading(crate::glib::cstr(text).unwrap_or_default(), level, gtk::gtk_text_iter_get_line(&line));
                glib::g_free(text.cast());
                out.extend(e);
                if gtk::gtk_text_iter_forward_line(&mut line) == 0 {
                    break;
                }
            }
            it = end;
        }
        if gtk::gtk_text_iter_forward_to_tag_toggle(&mut it, tag) == 0 {
            break;
        }
    }
}

unsafe fn items<'a, X>(a: *mut glib::GPtrArray) -> &'a [*mut X] {
    if a.is_null() || (*a).len == 0 {
        return &[];
    }
    std::slice::from_raw_parts((*a).pdata as *const *mut X, (*a).len as usize)
}

unsafe fn collect_entries(pt: T) -> Vec<CodeOutlineEntry> {
    let buffer = (*pt).buffer;
    let mut entries = Vec::new();
    if let Some(outline) = (*pt).outline.as_ref().filter(|_| {
        !(*pt).outline_owner.is_null() && gio::g_cancellable_is_cancelled((*pt).outline_owner) == 0
    }) {
        for e in outline.iter() {
            if e.level > 0 {
                let Some(mut copy) = CodeOutlineEntry::heading(e.name.as_bytes(), e.level, e.line) else { continue };
                copy.column = e.column;
                entries.push(copy);
            } else {
                // A symbol of a code preview (preview_symbols)
                entries.push(e.clone());
            }
        }
    }
    let tags = glib::g_ptr_array_new();
    if !buffer.is_null() {
        // NULL: gone with the text view (the C read it freed)
        gtk::gtk_text_tag_table_foreach(gtk::gtk_text_buffer_get_tag_table(buffer), Some(add_heading_tag),
                                        tags.cast());
    }
    for &tag in items::<gtk::GtkTextTag>(tags) {
        let name = tag_name(tag);
        add_ranges(buffer, tag, crate::glib::cstr(name).map_or(0, code_outline_heading_tag_level), &mut entries);
        glib::g_free(name.cast());
    }
    glib::g_ptr_array_unref(tags);
    code_outline_sort(&mut entries);
    entries
}

unsafe fn refresh_now(pt: T) {
    clear_source(&mut (*pt).refresh_source);
    let entries = Rc::new(collect_entries(pt));
    let symbols = entries.iter().any(|e| e.level == 0);
    let any = !entries.is_empty();
    let source = symbols.then(|| tr("built-in scanner").to_string_lossy().into_owned());
    (*pt).pane().set_entries(entries, !symbols, source.as_deref());
    (*pt).pane().set_shown((*pt).wanted && any);
}

unsafe extern "C" fn on_refresh_timeout(data: *mut c_void) -> Gboolean {
    let pt = data as T;
    (*pt).refresh_source = 0;
    refresh_now(pt);
    glib::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_buffer_changed(_buffer: *mut gtk::GtkTextBuffer, data: *mut c_void) {
    let pt = data as T;
    if !(*pt).wanted {
        return; // read again when turned on
    }
    clear_source(&mut (*pt).refresh_source);
    (*pt).refresh_source = glib::g_timeout_add(REFRESH_DELAY_MS, Some(on_refresh_timeout), pt.cast());
}

// ---------------------------------------------------------------------------
// Pane callbacks
// ---------------------------------------------------------------------------

/// The line at the top of the view: the section being read. After a jump,
/// the line gone to while it is on screen and not above the top: near the
/// end of the text it cannot be scrolled to the top.
unsafe fn top_line(pt: T) -> c_int {
    let mut rect: gtk4::gdk::ffi::GdkRectangle = std::mem::zeroed();
    gtk::gtk_text_view_get_visible_rect((*pt).view, &mut rect);
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_view_get_line_at_y((*pt).view, &mut it, rect.y + 1, null_mut());
    let top = gtk::gtk_text_iter_get_line(&it);
    if (*pt).jump_owner != (*(*pt).app).preview_cancellable.cast() {
        (*pt).jump_line = -1; // another preview
    }
    if (*pt).jump_line >= top {
        gtk::gtk_text_view_get_line_at_y((*pt).view, &mut it, rect.y + rect.height - 1, null_mut());
        if (*pt).jump_line <= gtk::gtk_text_iter_get_line(&it) {
            return (*pt).jump_line;
        }
    }
    (*pt).jump_line = -1;
    clear_object(&mut (*pt).jump_owner);
    top
}

unsafe fn go_to(pt: T, entry: &CodeOutlineEntry) {
    (*pt).jump_line = entry.line;
    // g_set_object()
    let owner = (*(*pt).app).preview_cancellable as *mut gio::GCancellable;
    if owner != (*pt).jump_owner {
        if !owner.is_null() {
            gobject::g_object_ref(owner.cast());
        }
        clear_object(&mut (*pt).jump_owner);
        (*pt).jump_owner = owner;
    }
    let buffer = gtk::gtk_text_view_get_buffer((*pt).view);
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_line(buffer, &mut it, entry.line);
    gtk::gtk_text_buffer_place_cursor(buffer, &it);
    // Vertical scroll only: centred lines (PDF page badges) would also
    // scroll sideways with gtk_text_view_scroll_to_mark()
    let mut rect: gtk4::gdk::ffi::GdkRectangle = std::mem::zeroed();
    gtk::gtk_text_view_get_iter_location((*pt).view, &it, &mut rect);
    if !(*pt).vadj.is_null() {
        let vadj = (*pt).vadj;
        let top = (rect.y as f64).min(gtk::gtk_adjustment_get_upper(vadj) - gtk::gtk_adjustment_get_page_size(vadj));
        gtk::gtk_adjustment_set_value(vadj, top.max(gtk::gtk_adjustment_get_lower(vadj)));
    }
    gtk::gtk_widget_grab_focus((*pt).view.cast());
}

unsafe fn escape(pt: T) {
    gtk::gtk_widget_grab_focus((*pt).view.cast());
}

unsafe fn save_setting(app: *mut AppData) {
    let path = settings_store_path();
    let mut s = settings_store_load(&path);
    s.preview_tagbar = (*app).settings.preview_tagbar;
    if let Err(e) = settings_store_save(&path, &s) {
        let message = crate::glib::cstring(e.message().as_bytes());
        glib::g_printerr(c"[ Tagbar setting not saved: %s ]\n".as_ptr(), message.as_ptr());
    }
}

unsafe fn set_wanted(pt: T, wanted: bool) {
    if (*pt).wanted == wanted {
        return;
    }
    (*pt).wanted = wanted;
    if wanted {
        refresh_now(pt); // the buffer was not followed while off
    } else {
        (*pt).pane().set_shown(false);
    }
}

/// Show / hide in the current workspace, the focus in the tagbar or the
/// text; save: also the preference (settings.ini), as o does
unsafe fn toggle(pt: T, save: bool) {
    set_wanted(pt, !(*pt).wanted);
    if (*pt).pane().shown() {
        (*pt).pane().focus();
    } else {
        gtk::gtk_widget_grab_focus((*pt).view.cast());
    }
    if save {
        (*(*pt).app).settings.preview_tagbar = (*pt).wanted as Gboolean;
        save_setting((*pt).app);
    }
    app_emit((*pt).app, APP_EVENT_LAYOUT_CHANGED);
}

unsafe fn panel_action(pt: T, action: c_int) {
    let list = (*pt).pane().list().upcast::<gtk4::Widget>();
    focus_route::panel_action((*pt).app, Some(&list), action);
}

/// The pane's callbacks on pt
///
/// # Safety
/// `pt` lives as long as the pane calls back: tagbar_free() detaches it.
unsafe fn callbacks(pt: T) -> OutlinePaneCallbacks {
    // SAFETY (each closure): pt is alive while the pane calls back (above)
    OutlinePaneCallbacks {
        go_to: Some(Box::new(move |e| unsafe { go_to(pt, e) })),
        cursor_line: Some(Box::new(move || unsafe { top_line(pt) })),
        escape: Some(Box::new(move || unsafe { escape(pt) })),
        close: Some(Box::new(move || unsafe { toggle(pt, true) })),
        // The navigation keys of the global mode
        nav_style: Some(Box::new(move || unsafe { app_nav_style((*pt).app) })),
        panel_action: Some(Box::new(move |action| unsafe { panel_action(pt, action) })),
        sort_changed: None,
    }
}

unsafe extern "C" fn on_scroll_timeout(data: *mut c_void) -> Gboolean {
    let pt = data as T;
    (*pt).scroll_source = 0;
    if !(*pt).pane().has_focus() {
        (*pt).pane().follow_cursor();
    }
    glib::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_scrolled(_adj: *mut gtk::GtkAdjustment, data: *mut c_void) {
    let pt = data as T;
    if !(*pt).pane().shown() || (*pt).scroll_source != 0 {
        return;
    }
    (*pt).scroll_source = glib::g_timeout_add(SCROLL_DELAY_MS, Some(on_scroll_timeout), pt.cast());
}

unsafe fn connect(object: *mut c_void, signal: &std::ffi::CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

// ---------------------------------------------------------------------------
// Public
// ---------------------------------------------------------------------------

/// Put content (the preview's scrolled text view) and the tagbar side by
/// side; returns the GtkPaned to put in its place
///
/// # Safety
/// `app` the application's data; widgets of GTK (text_view a GtkTextView).
pub unsafe extern "C" fn preview_tagbar_wrap(app: *mut AppData, content: *mut gtk::GtkWidget,
                                             text_view: *mut gtk::GtkWidget) -> *mut gtk::GtkWidget {
    let pt = Box::into_raw(Box::new(PreviewTagbar {
        app,
        view: text_view.cast(),
        buffer: null_mut(),
        vadj: null_mut(),
        pane: None,
        outline_owner: null_mut(),
        outline: None,
        refresh_source: 0,
        scroll_source: 0,
        jump_line: -1,
        jump_owner: null_mut(),
        chord_k: false,
        wanted: (*app).settings.preview_tagbar != 0,
    }));
    (*app).preview_tagbar_state = pt.cast();
    // SAFETY (the width closures): the application outlives the preview
    let (pane, paned) = OutlinePane::new(&*crate::gtk_glue::borrow_c(content), move || unsafe { (*app).editor_tagbar_width },
                                         move |w| unsafe { (*app).editor_tagbar_width = w },
                                         &tr("Reading the headings…").to_string_lossy(), callbacks(pt));
    (*pt).pane = Some(pane);
    crate::gtk_glue::set_data_full(&paned, c"preview-tagbar", pt.cast(), Some(tagbar_free));
    (*pt).buffer = gtk::gtk_text_view_get_buffer((*pt).view);
    connect((*pt).buffer.cast(), c"changed", on_buffer_changed as *const (), pt.cast());
    watch(&mut (*pt).buffer);
    (*pt).vadj = gtk::gtk_scrollable_get_vadjustment(text_view.cast());
    if !(*pt).vadj.is_null() {
        connect((*pt).vadj.cast(), c"value-changed", on_scrolled as *const (), pt.cast());
        watch(&mut (*pt).vadj);
    }
    crate::gtk_glue::to_c(paned)
}

/// o, or Ctrl+K Ctrl+O, in the preview: show / hide the tagbar in the
/// current workspace, and save it as the preference. TRUE when the key was
/// taken.
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_tagbar_key(app: *mut AppData, keyval: c_uint, state_mask: c_uint) -> Gboolean {
    let pt = state(app);
    if pt.is_null() {
        return FALSE;
    }
    let mods = state_mask & (GDK_CONTROL_MASK | GDK_ALT_MASK | GDK_SUPER_MASK | GDK_SHIFT_MASK);
    if (*pt).chord_k {
        // Shift, Control... alone keep the chord waiting
        if (KEY_SHIFT_L..=KEY_HYPER_R).contains(&keyval) {
            return FALSE;
        }
        (*pt).chord_k = false;
        if mods == GDK_CONTROL_MASK && (keyval == KEY_O || keyval == KEY_O_UPPER) {
            toggle(pt, true);
        }
        return TRUE;
    }
    if mods == GDK_CONTROL_MASK && (keyval == KEY_K || keyval == KEY_K_UPPER) {
        (*pt).chord_k = true;
        return TRUE;
    }
    if mods == 0 && keyval == KEY_O && (*app).nav_prefix == NAV_PREFIX_NONE {
        toggle(pt, true);
        return TRUE;
    }
    FALSE
}

/// Headings that are not tagged in the buffer, or symbols (level 0): listed
/// with the tagged ones while owner (referenced) is not cancelled
///
/// # Safety
/// `app` NULL or the application's data; owner NULL or a GCancellable.
pub unsafe fn preview_tagbar_set_outline(app: *mut AppData, owner: *mut gio::GCancellable,
                                         entries: Option<Rc<Vec<CodeOutlineEntry>>>) {
    let pt = state(app);
    if pt.is_null() {
        return;
    }
    clear_object(&mut (*pt).outline_owner);
    (*pt).outline = None;
    if let Some(entries) = entries.filter(|_| !owner.is_null()) {
        (*pt).outline_owner = gobject::g_object_ref(owner.cast()).cast();
        (*pt).outline = Some(entries);
    }
    if !(*pt).wanted {
        return;
    }
    clear_source(&mut (*pt).refresh_source);
    (*pt).refresh_source = glib::g_timeout_add(REFRESH_DELAY_MS, Some(on_refresh_timeout), pt.cast());
}

/// Show the tagbar, the focus in it, or hide it, the focus back in the text,
/// in the current workspace only (not saved)
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_tagbar_toggle(app: *mut AppData) {
    let pt = state(app);
    if !pt.is_null() {
        toggle(pt, false);
    }
}

/// Whether the preview has headings or symbols to list
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_tagbar_available(app: *mut AppData) -> Gboolean {
    let pt = state(app);
    if pt.is_null() {
        return FALSE;
    }
    if (*pt).pane().shown() {
        return TRUE;
    }
    (!collect_entries(pt).is_empty()) as Gboolean
}

/// Whether the tagbar shows
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_tagbar_shown(app: *mut AppData) -> Gboolean {
    let pt = state(app);
    (!pt.is_null() && (*pt).pane().shown()) as Gboolean
}

/// Turn the tagbar on or off, the preference too (not saved, focus unchanged)
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_tagbar_set_shown(app: *mut AppData, shown: Gboolean) {
    if app.is_null() {
        return;
    }
    (*app).settings.preview_tagbar = shown;
    preview_tagbar_set_wanted(app, shown);
}

/// Turn it on or off in the current workspace only (preference unchanged)
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_tagbar_set_wanted(app: *mut AppData, shown: Gboolean) {
    let pt = state(app);
    if !pt.is_null() {
        set_wanted(pt, shown != 0);
    }
}

/// Whether it is on in the current workspace
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_tagbar_wanted(app: *mut AppData) -> Gboolean {
    let pt = state(app);
    if !pt.is_null() {
        return (*pt).wanted as Gboolean;
    }
    (!app.is_null() && (*app).settings.preview_tagbar != 0) as Gboolean
}

/// Move the handle to the shared tagbar width (editor_tagbar_set_width())
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_tagbar_place(app: *mut AppData) {
    let pt = state(app);
    if !pt.is_null() {
        (*pt).pane().place();
    }
}

/// The list of the tagbar, to focus (Alt+Left / Alt+Right), or NULL
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_tagbar_list(app: *mut AppData) -> *mut gtk::GtkWidget {
    let pt = state(app);
    if !pt.is_null() && (*pt).pane().shown() {
        // held by the pane
        (*pt).pane().list().upcast_ref::<gtk4::Widget>().as_ptr()
    } else {
        null_mut()
    }
}
