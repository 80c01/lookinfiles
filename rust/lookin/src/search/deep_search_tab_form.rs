//! The form of the Deep Search tab (search/deep_search_tab.rs): its
//! fields, the criteria read from them (errors shown) or filled from a
//! saved search, the options, the category and extensions that exclude
//! each other, the folder buttons and the page's keys. The tab itself is
//! in deep_search_tab.rs.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::file_types::file_family_name;
use crate::core::remote_path::remote_path_parse;
use crate::explorer::folder_suggest::{folder_suggest_attach, folder_suggest_is_open};
use crate::gettext::tr;
use crate::glib::{cstr, printf_s, Gboolean, FALSE, TRUE};
use crate::search::deep_query::{deep_query_check, deep_query_parse_date, deep_query_parse_size, DeepQuery};
use crate::search::deep_search_date::deep_search_calendar_button;
use crate::search::deep_search_list::{deep_search_list_count, deep_search_list_view};
use crate::search::deep_search_store::SavedDeepSearch;
use crate::search::deep_search_tab::{connect, set_label, small_label, start_search, stop_search, DeepSearchTab,
                                     Widget};
use crate::search::text_search::text_search_check;
use crate::theme::icons::icon_button_new;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};

/// The option toggles of the content, and their keys (with Alt), as in
/// Search in Files
pub(crate) const OPT_CASE: usize = 0;
pub(crate) const OPT_WORD: usize = 1;
pub(crate) const OPT_REGEX: usize = 2;
pub(crate) const OPT_FUZZY: usize = 3;
pub(crate) const OPT_COUNT: usize = 4;
/// GDK_KEY_m, w, r, l
const OPTION_KEYS: [c_uint; OPT_COUNT] = [0x06d, 0x077, 0x072, 0x06c];
const KEY_F5: c_uint = gtk4::gdk::ffi::GDK_KEY_F5 as c_uint;
const KEY_ESCAPE: c_uint = 0xff1b;
const KEY_DOWN: c_uint = 0xff54;
const KEY_KP_DOWN: c_uint = 0xff99;
use crate::core::file_types::FILE_FAMILY_OTHER;

extern "C" {
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
}

pub(crate) unsafe fn field_text<'a>(entry: *mut Widget) -> &'a [u8] {
    cstr(gtk::gtk_editable_get_text(entry.cast())).unwrap_or(b"")
}

unsafe fn field_ptr(entry: *mut Widget) -> *const c_char {
    gtk::gtk_editable_get_text(entry.cast())
}

pub(crate) unsafe fn option_on(dt: &DeepSearchTab, opt: usize) -> bool {
    gtk::gtk_toggle_button_get_active(dt.options[opt].cast()) != FALSE
}

// The form

/// The error under the form (None: hidden); field gets the error look and
/// the focus
pub(crate) unsafe fn show_error(dt: &DeepSearchTab, field: *mut Widget, text: Option<Vec<u8>>) {
    gtk::gtk_widget_set_visible(dt.error, text.is_some() as Gboolean);
    set_label(dt.error, crate::glib::strdup(text.as_deref().unwrap_or(b"")));
    if !field.is_null() {
        gtk::gtk_widget_add_css_class(field, c"error".as_ptr());
        gtk::gtk_widget_grab_focus(field);
    }
}

pub(crate) unsafe fn clear_errors(dt: &DeepSearchTab) {
    let fields = [dt.folder, dt.content, dt.min_size, dt.max_size, dt.after, dt.before, dt.depth];
    for f in fields {
        gtk::gtk_widget_remove_css_class(f, c"error".as_ptr());
    }
    show_error(dt, null_mut(), None);
}

unsafe fn read_size(dt: &DeepSearchTab, field: *mut Widget, out: &mut i64) -> bool {
    *out = -1;
    if let Some(size) = deep_query_parse_size(field_text(field)) {
        *out = size;
        return true;
    }
    // TRANSLATORS: %s is the size typed
    show_error(dt, field, Some(printf_s(&tr("Not a size: %s (sizes look like 42, 500k, 10M, 2G)"), field_text(field))));
    false
}

unsafe fn read_date(dt: &DeepSearchTab, field: *mut Widget, now: &gtk4::glib::DateTime, end_of_day: bool,
                    out: &mut i64) -> bool {
    *out = 0;
    if let Some(date) = deep_query_parse_date(field_text(field), now, end_of_day) {
        *out = date;
        return true;
    }
    // TRANSLATORS: %s is the date typed; keep today, yesterday and the units in English, they are what is read
    show_error(dt, field, Some(printf_s(&tr("Not a date: %s (dates look like 2026-11-01, today, yesterday, 7d, 3h, 2w, 6m, 1y)"),
                                        field_text(field))));
    false
}

/// The criteria of the form into q; false (the error shown) when one is
/// wrong
pub(crate) unsafe fn read_form(dt: &DeepSearchTab, q: &mut DeepQuery) -> bool {
    *q = DeepQuery::default();
    q.name = Some(field_text(dt.name).to_vec());
    q.extensions = Some(field_text(dt.extensions).to_vec());
    q.family = (gtk::gtk_drop_down_get_selected(dt.family.cast()) as c_int).wrapping_sub(1); // 0: any
    q.exclude = Some(field_text(dt.exclude).to_vec());
    if !field_text(dt.content).is_empty() {
        q.content = Some(field_text(dt.content).to_vec());
    }
    q.content_opts.match_case = option_on(dt, OPT_CASE) as Gboolean;
    q.content_opts.whole_word = option_on(dt, OPT_WORD) as Gboolean;
    q.content_opts.regex = option_on(dt, OPT_REGEX) as Gboolean;
    q.content_opts.fuzzy = option_on(dt, OPT_FUZZY) as Gboolean;
    q.kind = gtk::gtk_drop_down_get_selected(dt.kind.cast()) as c_int;
    q.hidden = gtk::gtk_check_button_get_active(dt.hidden.cast()) != FALSE;
    q.one_filesystem = gtk::gtk_check_button_get_active(dt.one_fs.cast()) != FALSE;
    if !read_size(dt, dt.min_size, &mut q.min_size) || !read_size(dt, dt.max_size, &mut q.max_size) {
        return false;
    }
    let Ok(now) = gtk4::glib::DateTime::now_local() else { return false };
    let dates = read_date(dt, dt.after, &now, false, &mut q.after) && read_date(dt, dt.before, &now, true, &mut q.before);
    if !dates {
        return false;
    }
    let depth = gffi::g_strdup(field_ptr(dt.depth));
    gffi::g_strchomp(gffi::g_strchug(depth));
    let mut end: *mut c_char = null_mut();
    let levels: i64 = if *depth != 0 { gffi::g_ascii_strtoll(depth, &mut end, 10) } else { 0 };
    let depth_ok = *depth == 0 || (!end.is_null() && *end == 0 && (1..=10000).contains(&levels));
    gffi::g_free(depth.cast());
    if !depth_ok {
        show_error(dt, dt.depth, Some(tr("The depth is a number of levels: 1 for the folder's own entries").to_bytes().to_vec()));
        return false;
    }
    q.max_depth = levels as c_int;
    if let Some(content) = &q.content {
        if let Some(why) = text_search_check(content, &q.content_opts) {
            // TRANSLATORS: %s is the error of the regular expression
            show_error(dt, dt.content, Some(printf_s(&tr("Invalid regular expression: %s"), &why)));
            return false;
        }
    }
    if let Some(why) = deep_query_check(q) {
        // the sizes or the dates in the wrong order
        show_error(dt, null_mut(), Some(why));
        return false;
    }
    true
}

/// The folder typed, '~' expanded and canonical (newly allocated), NULL
/// when empty
pub(crate) unsafe fn folder_path(dt: &DeepSearchTab) -> *mut c_char {
    let mut path = gffi::g_strdup(field_ptr(dt.folder));
    gffi::g_strchomp(gffi::g_strchug(path));
    let mut local: *mut c_char = null_mut();
    if remote_path_parse(dt.app, path, &mut local) != FALSE {
        // "machine:path": where it is seen here
        gffi::g_free(path.cast());
        return local; // NULL: outside the machine's folder
    }
    if *path == b'~' as c_char && (*path.add(1) == 0 || *path.add(1) == b'/' as c_char) {
        let home = g_build_filename(gffi::g_get_home_dir(), path.add(1), null::<c_char>());
        gffi::g_free(path.cast());
        path = home;
    }
    let canon = if *path != 0 { gffi::g_canonicalize_filename(path, null()) } else { null_mut() };
    gffi::g_free(path.cast());
    canon
}

// Buttons and keys

pub(crate) unsafe fn set_entry(e: *mut Widget, text: *const c_char) {
    gtk::gtk_editable_set_text(e.cast(), if text.is_null() { c"".as_ptr() } else { text });
}

/// set_entry() of a field of a saved search
pub(crate) unsafe fn set_entry_opt(e: *mut Widget, text: &Option<CString>) {
    set_entry(e, text.as_deref().map_or(null(), CStr::as_ptr));
}

/// A g_malloc'd string (NULL: none) as a field of a saved search, freed
pub(crate) unsafe fn take_cstring(p: *mut c_char) -> Option<CString> {
    crate::glib::take(p).map(|v| crate::glib::cstring(&v))
}

/// A copy of text (stripped), NULL when empty
pub(crate) unsafe fn dup_nonempty(text: &[u8], strip: bool) -> *mut c_char {
    if text.is_empty() {
        return null_mut();
    }
    let s = crate::glib::strdup(text);
    if strip {
        gffi::g_strchomp(gffi::g_strchug(s));
    }
    if *s == 0 {
        gffi::g_free(s.cast());
        return null_mut();
    }
    s
}

/// Fill the criteria widgets from s (without touching the folder)
pub(crate) unsafe fn apply_form(dt: &DeepSearchTab, s: &SavedDeepSearch) {
    set_entry_opt(dt.name, &s.name);
    let family = if s.family >= 0 && s.family < FILE_FAMILY_OTHER { (s.family + 1) as c_uint } else { 0 };
    gtk::gtk_drop_down_set_selected(dt.family.cast(), family);
    if s.family >= 0 {
        set_entry(dt.extensions, c"".as_ptr());
    } else {
        set_entry_opt(dt.extensions, &s.extensions);
    }
    set_entry_opt(dt.content, &s.content);
    gtk::gtk_toggle_button_set_active(dt.options[OPT_CASE].cast(), s.content_opts.match_case);
    gtk::gtk_toggle_button_set_active(dt.options[OPT_WORD].cast(), s.content_opts.whole_word);
    gtk::gtk_toggle_button_set_active(dt.options[OPT_REGEX].cast(), s.content_opts.regex);
    gtk::gtk_toggle_button_set_active(dt.options[OPT_FUZZY].cast(),
                                      (s.content_opts.regex == FALSE && s.content_opts.fuzzy != FALSE) as Gboolean);
    gtk::gtk_drop_down_set_selected(dt.kind.cast(), s.kind as c_uint);
    set_entry_opt(dt.min_size, &s.min_size);
    set_entry_opt(dt.max_size, &s.max_size);
    set_entry_opt(dt.after, &s.after);
    set_entry_opt(dt.before, &s.before);
    set_entry_opt(dt.exclude, &s.exclude);
    set_entry_opt(dt.depth, &s.depth);
    gtk::gtk_check_button_set_active(dt.hidden.cast(), s.hidden as Gboolean);
    gtk::gtk_check_button_set_active(dt.one_fs.cast(), s.one_filesystem as Gboolean);
}

unsafe extern "C" fn on_entry_activate(_entry: *mut gtk::GtkEntry, data: *mut c_void) {
    start_search(&mut *(data as *mut DeepSearchTab));
}

unsafe extern "C" fn on_parent_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let dt = &*(data as *mut DeepSearchTab);
    let path = gffi::g_strdup(field_ptr(dt.folder));
    gffi::g_strchomp(gffi::g_strchug(path));
    let parent = gffi::g_path_get_dirname(path);
    gtk::gtk_editable_set_text(dt.folder.cast(), parent);
    gffi::g_free(parent.cast());
    gffi::g_free(path.cast());
}

pub(crate) unsafe fn sync_use_current(dt: &DeepSearchTab) {
    let base = (*dt.app).base_dir;
    let mut differs = false;
    if !base.is_null() && *base != 0 {
        let path = folder_path(dt);
        let canon = gffi::g_canonicalize_filename(base, null());
        differs = gffi::g_strcmp0(path, canon) != 0;
        gffi::g_free(canon.cast());
        gffi::g_free(path.cast());
    }
    gtk::gtk_widget_set_visible(dt.use_current, differs as Gboolean);
}

unsafe extern "C" fn on_folder_changed(data: *mut c_void, _folder: *mut gtk::GtkEditable) {
    sync_use_current(&*(data as *mut DeepSearchTab));
}

unsafe extern "C" fn on_use_current_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let dt = &*(data as *mut DeepSearchTab);
    if !(*dt.app).base_dir.is_null() {
        gtk::gtk_editable_set_text(dt.folder.cast(), (*dt.app).base_dir);
    }
}

/// Regex and letters in order exclude each other
unsafe extern "C" fn on_option_toggled(button: *mut gtk::GtkToggleButton, data: *mut c_void) {
    let dt = &*(data as *mut DeepSearchTab);
    if gtk::gtk_toggle_button_get_active(button) != FALSE {
        if button.cast::<Widget>() == dt.options[OPT_REGEX] {
            gtk::gtk_toggle_button_set_active(dt.options[OPT_FUZZY].cast(), FALSE);
        } else if button.cast::<Widget>() == dt.options[OPT_FUZZY] {
            gtk::gtk_toggle_button_set_active(dt.options[OPT_REGEX].cast(), FALSE);
        }
    }
    gtk::gtk_widget_set_sensitive(dt.options[OPT_WORD], (!option_on(dt, OPT_FUZZY)) as Gboolean);
}

/// Extensions or a category, not both: a category empties and dims the
/// extensions; a click in them (or typing) sets "Any category" back
unsafe extern "C" fn on_family_changed(drop_down: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec,
                                       data: *mut c_void) {
    let dt = &*(data as *mut DeepSearchTab);
    let category = gtk::gtk_drop_down_get_selected(drop_down.cast()) > 0;
    if category {
        gtk::gtk_editable_set_text(dt.extensions.cast(), c"".as_ptr());
        gtk::gtk_widget_add_css_class(dt.extensions, c"ds-off".as_ptr());
    } else {
        gtk::gtk_widget_remove_css_class(dt.extensions, c"ds-off".as_ptr());
    }
}

unsafe fn clear_family(dt: &DeepSearchTab) {
    if gtk::gtk_drop_down_get_selected(dt.family.cast()) > 0 {
        gtk::gtk_drop_down_set_selected(dt.family.cast(), 0);
    }
}

unsafe extern "C" fn on_extensions_pressed(_gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: c_double,
                                           _y: c_double, data: *mut c_void) {
    clear_family(&*(data as *mut DeepSearchTab));
}

unsafe extern "C" fn on_extensions_changed(editable: *mut gtk::GtkEditable, data: *mut c_void) {
    if *gtk::gtk_editable_get_text(editable) != 0 {
        clear_family(&*(data as *mut DeepSearchTab));
    }
}

unsafe fn is_field(dt: &DeepSearchTab, w: *mut Widget) -> bool {
    let fields = [dt.folder, dt.name, dt.extensions, dt.content, dt.min_size, dt.max_size, dt.after, dt.before,
                  dt.exclude, dt.depth];
    fields.iter().any(|&f| w == f || (!w.is_null() && gtk::gtk_widget_is_ancestor(w, f) != FALSE))
}

pub(crate) unsafe extern "C" fn on_page_key(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint,
                                            _keycode: c_uint, state: gdk::GdkModifierType, data: *mut c_void)
                                            -> Gboolean {
    let dt = &mut *(data as *mut DeepSearchTab);
    let mods = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK);
    // Alt+M / W / R / L: the content options
    if mods == gdk::GDK_ALT_MASK {
        let key = gdk::gdk_keyval_to_lower(keyval);
        for (i, &k) in OPTION_KEYS.iter().enumerate() {
            if key != k {
                continue;
            }
            if gtk::gtk_widget_get_sensitive(dt.options[i]) != FALSE {
                gtk::gtk_toggle_button_set_active(dt.options[i].cast(), (!option_on(dt, i)) as Gboolean);
            }
            return TRUE;
        }
        return FALSE;
    }
    if mods != 0 || folder_suggest_is_open(dt.folder) != FALSE {
        return FALSE; // the suggestions' keys
    }
    if keyval == KEY_F5 {
        start_search(dt);
        return TRUE;
    }
    if keyval == KEY_ESCAPE && !dt.running.is_null() {
        stop_search(dt);
        return TRUE;
    }
    // Down in a field: to the results
    let focus = gtk::gtk_root_get_focus(gtk::gtk_widget_get_root(dt.page));
    if (keyval == KEY_DOWN || keyval == KEY_KP_DOWN) && is_field(dt, focus) && deep_search_list_count(dt.list) > 0 {
        gtk::gtk_widget_grab_focus(deep_search_list_view(dt.list));
        return TRUE;
    }
    FALSE
}

type ActivateHandler = unsafe extern "C" fn(*mut gtk::GtkEntry, *mut c_void);
type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type SwappedHandler = unsafe extern "C" fn(*mut c_void, *mut gtk::GtkEditable);
type ChangedHandler = unsafe extern "C" fn(*mut gtk::GtkEditable, *mut c_void);
type ToggledHandler = unsafe extern "C" fn(*mut gtk::GtkToggleButton, *mut c_void);
type NotifyHandler = unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void);
type GestureHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, c_double, c_double, *mut c_void);

/// G_CONNECT_SWAPPED
use gtk4::glib::gobject_ffi::G_CONNECT_SWAPPED as CONNECT_SWAPPED;

unsafe fn field_new(dt: *mut DeepSearchTab, placeholder: &CStr, tooltip: *const c_char, chars: c_int) -> *mut Widget {
    let e = gtk::gtk_entry_new();
    gtk::gtk_entry_set_placeholder_text(e.cast(), placeholder.as_ptr());
    gtk::gtk_widget_set_tooltip_text(e, tooltip);
    // A small minimum: the form fits a narrow preview panel
    gtk::gtk_editable_set_width_chars(e.cast(), if chars > 0 { chars } else { 6 });
    if chars <= 0 {
        gtk::gtk_widget_set_hexpand(e, TRUE);
    }
    connect(e.cast(), c"activate", on_entry_activate as ActivateHandler as *const (), dt.cast(), 0);
    e
}

/// A label of the form, its fields on its right (a box)
unsafe fn form_row(grid: *mut gtk::GtkGrid, row: c_int, col: c_int, label: &CStr, width: c_int) -> *mut Widget {
    let l = gtk::gtk_label_new(label.as_ptr());
    gtk::gtk_label_set_xalign(l.cast(), 1.0);
    gtk::gtk_widget_add_css_class(l, c"ds-field".as_ptr());
    gtk::gtk_grid_attach(grid, l, col, row, 1, 1);
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_set_hexpand(bx, TRUE);
    gtk::gtk_grid_attach(grid, bx, col + 1, row, width, 1);
    bx
}

unsafe fn option_new(dt: *mut DeepSearchTab, opt: usize, label: &CStr, tooltip: &CStr) -> *mut Widget {
    let b = gtk::gtk_toggle_button_new_with_label(label.as_ptr());
    gtk::gtk_widget_set_tooltip_text(b, tooltip.as_ptr());
    gtk::gtk_widget_set_focus_on_click(b, FALSE);
    connect(b.cast(), c"toggled", on_option_toggled as ToggledHandler as *const (), dt.cast(), 0);
    (*dt).options[opt] = b;
    b
}

unsafe fn between_label(text: &CStr) -> *mut Widget {
    let l = gtk::gtk_label_new(text.as_ptr());
    gtk::gtk_widget_add_css_class(l, c"ds-field".as_ptr());
    l
}

unsafe fn append(bx: *mut Widget, child: *mut Widget) {
    gtk::gtk_box_append(bx.cast(), child);
}

/// deep_search_calendar_button() of an entry, appended to bx
unsafe fn append_calendar(bx: *mut Widget, entry: *mut Widget) {
    use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
    use gtk4::prelude::*;
    let entry: gtk4::Entry = from_glib_none(entry.cast::<gtk::GtkEntry>());
    let button = deep_search_calendar_button(&entry);
    append(bx, button.upcast_ref::<gtk4::Widget>().to_glib_none().0);
}

pub(crate) unsafe fn build_form(dt: &mut DeepSearchTab, page: *mut Widget) {
    let d: *mut DeepSearchTab = dt;
    let data = d.cast::<c_void>();
    let grid = gtk::gtk_grid_new();
    gtk::gtk_widget_add_css_class(grid, c"ds-form".as_ptr());
    let g = grid as *mut gtk::GtkGrid;
    gtk::gtk_grid_set_row_spacing(g, 6);
    gtk::gtk_grid_set_column_spacing(g, 8);

    let bx = form_row(g, 0, 0, &tr("Folder"), 3);
    (*d).folder = field_new(d, &tr("Folder to search"), tr("The folder searched, with everything below it").as_ptr(), 0);
    append(bx, (*d).folder);
    folder_suggest_attach((*d).folder, (*d).app);
    let parent = icon_button_new(c"pan-up".as_ptr(), tr("Parent Folder").as_ptr());
    connect(parent.cast(), c"clicked", on_parent_clicked as ClickedHandler as *const (), data, 0);
    append(bx, parent);
    (*d).use_current = icon_button_new(c"folder".as_ptr(), tr("Use the Explorer's Folder").as_ptr());
    connect((*d).use_current.cast(), c"clicked", on_use_current_clicked as ClickedHandler as *const (), data, 0);
    append(bx, (*d).use_current);
    connect((*d).folder.cast(), c"changed", on_folder_changed as SwappedHandler as *const (), data, CONNECT_SWAPPED);

    let bx = form_row(g, 1, 0, &tr("Name"), 1);
    (*d).name = field_new(d, &tr("Part of the name, or *.jpg"),
                          tr("A part of the name, any case; with * or ? a pattern of the whole name (IMG_????.jpg)").as_ptr(), 0);
    append(bx, (*d).name);
    let bx = form_row(g, 1, 2, &tr("Extensions"), 1);
    (*d).extensions = field_new(d, &tr("c, h, md"), tr("Extensions separated by commas, any case").as_ptr(), 0);
    let press = gtk::gtk_gesture_click_new();
    gtk::gtk_event_controller_set_propagation_phase(press.cast(), gtk::GTK_PHASE_CAPTURE);
    connect(press.cast(), c"pressed", on_extensions_pressed as GestureHandler as *const (), data, 0);
    gtk::gtk_widget_add_controller((*d).extensions, press.cast());
    connect((*d).extensions.cast(), c"changed", on_extensions_changed as ChangedHandler as *const (), data, 0);
    append(bx, (*d).extensions);
    // TRANSLATORS: between the extensions and the category of file
    append(bx, between_label(&tr("or")));
    let any = tr("Any category");
    let mut families: Vec<*const c_char> = vec![any.as_ptr()];
    for f in 0..FILE_FAMILY_OTHER {
        families.push(file_family_name(f).as_ptr());
    }
    families.push(null());
    (*d).family = gtk::gtk_drop_down_new_from_strings(families.as_ptr());
    gtk::gtk_widget_set_tooltip_text((*d).family, tr("A category of files, from their extension, instead of extensions").as_ptr());
    connect((*d).family.cast(), c"notify::selected", on_family_changed as NotifyHandler as *const (), data, 0);
    append(bx, (*d).family);

    let bx = form_row(g, 2, 0, &tr("Contains"), 1);
    (*d).content = field_new(d, &tr("Text in the file"),
                             tr("A text the file holds (files only; binary files are skipped)").as_ptr(), 0);
    append(bx, (*d).content);
    let toggles = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_add_css_class(toggles, c"linked".as_ptr());
    append(toggles, option_new(d, OPT_CASE, c"Aa", &tr("Match Case (Alt+M)")));
    append(toggles, option_new(d, OPT_WORD, c"ab", &tr("Whole Word (Alt+W)")));
    append(toggles, option_new(d, OPT_REGEX, c".*", &tr("Regular Expression, PCRE Syntax (Alt+R)")));
    append(toggles, option_new(d, OPT_FUZZY, c"a\xe2\x80\xa6z",
                               &tr("Letters in Order, Not Next to Each Other: edvim Finds editor_vim (Alt+L)")));
    append(bx, toggles);
    let bx = form_row(g, 2, 2, &tr("Type"), 1);
    let (k0, k1, k2) = (tr("Files and folders"), tr("Files"), tr("Folders"));
    let kinds = [k0.as_ptr(), k1.as_ptr(), k2.as_ptr(), null()];
    (*d).kind = gtk::gtk_drop_down_new_from_strings(kinds.as_ptr());
    gtk::gtk_widget_set_tooltip_text((*d).kind, tr("The kind of entries found (links count as files)").as_ptr());
    append(bx, (*d).kind);

    let size_tip = tr("In bytes, or with k, M, G (powers of 1024); both ends included; files only");
    let bx = form_row(g, 3, 0, &tr("Size"), 1);
    (*d).min_size = field_new(d, &tr("any"), size_tip.as_ptr(), 8);
    append(bx, (*d).min_size);
    append(bx, between_label(&tr("to")));
    (*d).max_size = field_new(d, &tr("any"), size_tip.as_ptr(), 8);
    append(bx, (*d).max_size);
    let date_tip = tr("A day (2026-11-01, 2026-11-01 14:30, today, yesterday) or a time ago (30min, 3h, 7d, 2w, 6m, 1y); a day given as the second date is included");
    let bx = form_row(g, 3, 2, &tr("Last change"), 1);
    (*d).after = field_new(d, &tr("any"), date_tip.as_ptr(), 10);
    append(bx, (*d).after);
    append_calendar(bx, (*d).after);
    append(bx, between_label(&tr("to")));
    (*d).before = field_new(d, &tr("any"), date_tip.as_ptr(), 10);
    append(bx, (*d).before);
    append_calendar(bx, (*d).before);

    let bx = form_row(g, 4, 0, &tr("Exclude"), 1);
    (*d).exclude = field_new(d, &tr("node_modules, .git, build/"),
                             tr("Patterns separated by commas: node_modules (a name at any depth), src/build (from the folder searched), build/ (folders only); the folders left out are not entered").as_ptr(), 0);
    append(bx, (*d).exclude);
    let bx = form_row(g, 4, 2, &tr("Depth"), 1);
    (*d).depth = field_new(d, &tr("any"), tr("Levels below the folder: 1 for its own entries only").as_ptr(), 5);
    append(bx, (*d).depth);
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    gtk::gtk_grid_attach(g, bx, 1, 5, 3, 1);
    (*d).hidden = gtk::gtk_check_button_new_with_label(tr("Hidden entries").as_ptr());
    gtk::gtk_widget_set_tooltip_text((*d).hidden, tr("Also the names starting with a dot").as_ptr());
    append(bx, (*d).hidden);
    (*d).one_fs = gtk::gtk_check_button_new_with_label(tr("This filesystem only").as_ptr());
    gtk::gtk_widget_set_tooltip_text((*d).one_fs, tr("Do not enter the other filesystems mounted below the folder").as_ptr());
    gtk::gtk_check_button_set_active((*d).one_fs.cast(), TRUE);
    append(bx, (*d).one_fs);
    // Scrolled sideways in a panel narrower than the form
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_NEVER);
    gtk::gtk_scrolled_window_set_propagate_natural_height(scroll.cast(), TRUE);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), grid);
    append(page, scroll);

    (*d).error = small_label(c"ds-error");
    gtk::gtk_label_set_wrap((*d).error.cast(), TRUE);
    gtk::gtk_widget_set_visible((*d).error, FALSE);
    append(page, (*d).error);
}
