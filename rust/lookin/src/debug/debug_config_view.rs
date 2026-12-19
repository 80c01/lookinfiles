//! The Configuration section of the Debug tab (debug/debug_config_view.rs,
//! docs/debugger.md): the debug configuration (debug_config) of the project
//! of the current editor tab, shown and changed in place: program or
//! script, Python module, arguments, folder, environment, Python, stop at
//! entry, build first, just my code (the fields of the file's kind only).
//! A change is kept at once (the next F5 takes it) and written to debug.ini
//! shortly after.
//!
//! Written on the C API of GTK, as the C was.

use crate::editor::editor::editor_current_tab;
use crate::code::code_index::code_index_project_root;
use crate::core::app_events::app_notice;
use crate::core::app_types::AppData;
use crate::core::vfs::vfs_is_remote;
use crate::debug::debug_config::{debug_config_split_args, debug_config_split_env, DebugConfig, DebugConfigShared};
use crate::debug::debug_launch::{debug_find_in_path, debug_launch_kind, debug_launch_programs, debug_launch_python};
use crate::gettext::{tr, tr_static};
use crate::jupyter::ipynb_python;
use crate::theme::theme::theme_add_css;
use crate::widgets::path_suggest::{path_suggest_attach, path_suggest_set_extra};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const SAVE_DELAY_MS: c_uint = 600;
const VIEW_KEY: &CStr = c"lookin-debug-config-view";
const FIELD_KEY: &CStr = c"debug-field";
const MAX_FOUND: u32 = 30;
use crate::widgets::path_suggest::{PATH_SUGGEST_FOLDERS, PATH_SUGGEST_MAX, PATH_SUGGEST_PROGRAMS};
use crate::debug::debug_launch::{DEBUG_KIND_NONE, DEBUG_KIND_PYTHON};

thread_local! {
    static STORE: std::cell::RefCell<Option<DebugConfigShared>> = const { std::cell::RefCell::new(None) };
    static SAVE_SOURCE: Cell<c_uint> = const { Cell::new(0) };
    /// for the notice of a failure
    static SAVE_APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn store() -> Option<DebugConfigShared> {
    STORE.with(|s| s.borrow().clone())
}

/// The store the sections show (the session's; None at exit)
pub fn debug_config_view_set_store(s: Option<DebugConfigShared>) {
    let source = SAVE_SOURCE.with(|c| c.get());
    if source != 0 {
        // the changes written first
        // SAFETY: the source of save_soon(), still there
        unsafe {
            glib::g_source_remove(source);
            save_now(null_mut());
        }
    }
    STORE.with(|c| *c.borrow_mut() = s);
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
enum Field {
    Program = 0,
    Module,
    Args,
    Cwd,
    Env,
    Python,
}
const N_FIELDS: usize = 6;
const FIELDS: [Field; N_FIELDS] = [Field::Program, Field::Module, Field::Args, Field::Cwd, Field::Env, Field::Python];

struct View {
    app: *mut AppData,
    expander: *mut Widget,
    title: *mut Widget, // the expander's label
    empty: *mut Widget, // why there is no configuration
    grid: *mut Widget,
    labels: [*mut Widget; N_FIELDS],
    entries: [*mut Widget; N_FIELDS],
    stop_on_entry: *mut Widget,
    build_first: *mut Widget,
    just_my_code: *mut Widget,
    root: *mut c_char, // the project shown, or NULL
    kind: c_int,
    programs: *mut glib::GPtrArray, // suggestions of the program field (field texts)
    pythons: *mut glib::GPtrArray,  // of the Python field
    loading: bool,                  // the fields set from the configuration
}

// --- Saving ---

unsafe extern "C" fn save_now(_data: *mut c_void) -> Gboolean {
    SAVE_SOURCE.with(|c| c.set(0));
    let saved = store().map(|s| s.borrow().save());
    if let Some(Err(err)) = saved {
        let format = tr("The debug configuration was not saved: %s");
        let message = crate::glib::cstring(err.message().as_bytes());
        let text = glib::g_strdup_printf(format.as_ptr(), message.as_ptr());
        let app = SAVE_APP.with(|c| c.get());
        if !app.is_null() {
            app_notice(app, text, FALSE);
        }
        glib::g_free(text.cast());
    }
    glib::G_SOURCE_REMOVE
}

unsafe fn save_soon(v: *mut View) {
    SAVE_APP.with(|c| c.set((*v).app));
    let source = SAVE_SOURCE.with(|c| c.get());
    if source != 0 {
        glib::g_source_remove(source);
    }
    let id = glib::g_timeout_add(SAVE_DELAY_MS, Some(save_now), null_mut());
    SAVE_SOURCE.with(|c| c.set(id));
}

unsafe fn save_pending() {
    let source = SAVE_SOURCE.with(|c| c.get());
    if source == 0 {
        return;
    }
    glib::g_source_remove(source);
    save_now(null_mut());
}

/// Change the configuration of the project shown (none: nothing done);
/// whether there was one
unsafe fn with_config(v: *mut View, change: impl FnOnce(&mut DebugConfig)) -> bool {
    let Some(s) = store() else { return false };
    let Some(root) = crate::glib::cstr((*v).root) else { return false };
    change(s.borrow_mut().get(&String::from_utf8_lossy(root)));
    true
}

fn field_slot(c: &mut DebugConfig, f: Field) -> &mut String {
    match f {
        Field::Program => &mut c.program,
        Field::Module => &mut c.module,
        Field::Args => &mut c.args,
        Field::Cwd => &mut c.cwd,
        Field::Env => &mut c.env,
        Field::Python => &mut c.python,
    }
}

fn field_of(n: c_int) -> Field {
    FIELDS[(n as usize).min(N_FIELDS - 1)]
}

/// The field's text can be used (its quotes close, its pairs are pairs)
fn field_valid(f: Field, text: &str) -> bool {
    match f {
        Field::Args => debug_config_split_args(text).is_ok(),
        Field::Env => debug_config_split_env(text).is_ok(),
        _ => true,
    }
}

unsafe extern "C" fn on_entry_changed(entry: *mut gtk::GtkEditable, data: *mut c_void) {
    let v = data as *mut View;
    let f = field_of(gobject::g_object_get_data(entry.cast(), FIELD_KEY.as_ptr()) as isize as c_int);
    let text = gtk::gtk_editable_get_text(entry);
    let value = String::from_utf8_lossy(crate::glib::cstr(text).unwrap_or_default()).into_owned();
    if field_valid(f, &value) {
        gtk::gtk_widget_remove_css_class(entry.cast(), c"error".as_ptr());
    } else {
        gtk::gtk_widget_add_css_class(entry.cast(), c"error".as_ptr());
    }
    if (*v).loading {
        return;
    }
    let mut changed = false;
    with_config(v, |c| {
        let slot = field_slot(c, f);
        if *slot != value {
            *slot = value.clone();
            changed = true;
        }
    });
    if !changed {
        return;
    }
    if f == Field::Module {
        // A module is run instead of the script
        gtk::gtk_widget_set_sensitive((*v).entries[Field::Program as usize], (*text == 0) as Gboolean);
    }
    save_soon(v);
}

unsafe extern "C" fn on_check_toggled(check: *mut gtk::GtkCheckButton, data: *mut c_void) {
    let v = data as *mut View;
    if (*v).loading {
        return;
    }
    let on = gtk::gtk_check_button_get_active(check) != FALSE;
    let w = check as *mut Widget;
    let (stop, build, mine) = ((*v).stop_on_entry, (*v).build_first, (*v).just_my_code);
    let known = with_config(v, |c| {
        if w == stop {
            c.stop_on_entry = on;
        } else if w == build {
            c.build_first = on;
        } else if w == mine {
            c.just_my_code = on;
        }
    });
    if known {
        save_soon(v);
    }
}

// --- Suggestions ---

/// The texts of found for text: all of them for no text, those going on
/// from a path typed, else those holding it
unsafe fn add_found(text: *const c_char, is_path: bool, out: *mut glib::GPtrArray, found: *mut glib::GPtrArray) {
    let needle = glib::g_utf8_casefold(text, -1);
    let n = if found.is_null() { 0 } else { (*found).len };
    for i in 0..n {
        let item = *(*found).pdata.add(i as usize) as *const c_char;
        let show = if *text == 0 {
            true
        } else if is_path {
            glib::g_str_has_prefix(item, text) != FALSE && libc::strcmp(item, text) != 0
        } else {
            let hay = glib::g_utf8_casefold(item, -1);
            let found = !libc::strstr(hay, needle).is_null();
            glib::g_free(hay.cast());
            found
        };
        if show && (*out).len < PATH_SUGGEST_MAX {
            glib::g_ptr_array_add(out, glib::g_strdup(item).cast());
        }
    }
    glib::g_free(needle.cast());
}

/// A path shown relative to root when it is in it, else with ~
unsafe fn shown_path(root: *const c_char, path: *const c_char) -> *mut c_char {
    let n = if root.is_null() { 0 } else { libc::strlen(root) };
    if n > 0 && libc::strncmp(path, root, n) == 0 && *path.add(n) == b'/' as c_char {
        return glib::g_strdup(path.add(n + 1));
    }
    let home = crate::glib::cstr(glib::g_get_home_dir());
    crate::glib::strdup(&crate::core::folder_complete::tilde(crate::glib::cstr(path).unwrap_or_default(), home))
}

unsafe extern "C" fn compare_strings(a: glib::gconstpointer, b: glib::gconstpointer) -> c_int {
    glib::g_strcmp0(*(a as *const *const c_char), *(b as *const *const c_char))
}

/// The scripts of the project's folder (not recursive), for a Python program
unsafe fn python_scripts(root: *const c_char) -> *mut glib::GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
    let d = glib::g_dir_open(root, 0, null_mut());
    while !d.is_null() && (*out).len < MAX_FOUND {
        let name = glib::g_dir_read_name(d);
        if name.is_null() {
            break;
        }
        if *name != b'.' as c_char && glib::g_str_has_suffix(name, c".py".as_ptr()) != FALSE {
            glib::g_ptr_array_add(out, glib::g_strdup(name).cast());
        }
    }
    if !d.is_null() {
        glib::g_dir_close(d);
    }
    glib::g_ptr_array_sort(out, Some(compare_strings));
    out
}

unsafe extern "C" fn on_program_extra(text: *const c_char, is_path: c_int, out: *mut glib::GPtrArray,
                                      data: *mut c_void) {
    let v = data as *mut View;
    if (*v).root.is_null() {
        return;
    }
    if (*v).programs.is_null() {
        if (*v).kind == DEBUG_KIND_PYTHON {
            (*v).programs = python_scripts((*v).root);
        } else {
            let found = debug_launch_programs(crate::glib::cstr((*v).root), MAX_FOUND);
            (*v).programs = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
            for path in found {
                let path = crate::glib::cstring(&path);
                glib::g_ptr_array_add((*v).programs, shown_path((*v).root, path.as_ptr()).cast());
            }
        }
    }
    add_found(text, is_path != 0, out, (*v).programs);
}

unsafe fn choices_file() -> *mut c_char {
    let dir = crate::glib::strdup(&crate::glib::path_bytes(&crate::core::app_paths::app_config_path()));
    let file = glib::g_build_filename(dir, c"jupyter.ini".as_ptr(), null_mut::<c_char>());
    glib::g_free(dir.cast());
    file
}

unsafe extern "C" fn on_python_extra(text: *const c_char, is_path: c_int, out: *mut glib::GPtrArray,
                                     data: *mut c_void) {
    let v = data as *mut View;
    if (*v).root.is_null() {
        return;
    }
    if (*v).pythons.is_null() {
        let home = crate::glib::cstr(glib::g_get_home_dir());
        let found = ipynb_python::found(crate::glib::cstr((*v).root), home, crate::glib::cstr(glib::g_getenv(c"PATH".as_ptr())));
        (*v).pythons = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
        for path in found {
            let path = crate::glib::cstring(&path);
            glib::g_ptr_array_add((*v).pythons, shown_path((*v).root, path.as_ptr()).cast());
        }
    }
    add_found(text, is_path != 0, out, (*v).pythons);
}

// --- Showing a project ---

unsafe fn set_text(entry: *mut Widget, text: *const c_char) {
    if glib::g_strcmp0(gtk::gtk_editable_get_text(entry.cast()), text) != 0 {
        gtk::gtk_editable_set_text(entry.cast(), text);
    }
}

unsafe fn show_field(v: *mut View, f: Field, shown: bool) {
    gtk::gtk_widget_set_visible((*v).labels[f as usize], shown as Gboolean);
    gtk::gtk_widget_set_visible((*v).entries[f as usize], shown as Gboolean);
}

/// The Python a Python program would get with no Python configured
unsafe fn automatic_python(v: *mut View, file: *const c_char) -> *mut c_char {
    let dir = glib::g_path_get_dirname(file);
    let choices = choices_file();
    let python = debug_launch_python(None, crate::glib::cstr((*v).root), crate::glib::cstr(dir),
                                     crate::glib::cstr(choices), &debug_find_in_path);
    glib::g_free(choices.cast());
    glib::g_free(dir.cast());
    match python {
        None => glib::g_strdup(c"python3".as_ptr()),
        Some(p) => shown_path((*v).root, crate::glib::cstring(&p).as_ptr()),
    }
}

unsafe fn set_title_markup(v: *mut View, markup: *mut c_char) {
    gtk::gtk_label_set_markup((*v).title.cast(), markup);
    glib::g_free(markup.cast());
}

unsafe fn show_empty(v: *mut View, why: *const c_char) {
    save_pending();
    glib::g_free((*v).root.cast());
    (*v).root = null_mut();
    gtk::gtk_label_set_text((*v).empty.cast(), why);
    gtk::gtk_widget_set_visible((*v).empty, TRUE);
    gtk::gtk_widget_set_visible((*v).grid, FALSE);
    set_title_markup(v, glib::g_markup_printf_escaped(c"<b>%s</b>".as_ptr(), tr_static("Configuration")));
}

unsafe fn refresh(v: *mut View) {
    let tab = editor_current_tab((*v).app);
    if tab.is_null() || (*tab).path.is_null() {
        show_empty(v, tr_static("Open a file of the program to debug: its project's configuration shows here."));
        return;
    }
    let path = (*tab).path;
    if vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()) {
        show_empty(v, tr_static("Debugging on a remote machine is not supported yet"));
        return;
    }
    let kind = debug_launch_kind(crate::glib::cstr(path).unwrap_or_default());
    if kind == DEBUG_KIND_NONE {
        show_empty(v, tr_static("No debugger for this kind of file"));
        return;
    }
    let root = code_index_project_root(crate::glib::cstr(path).unwrap_or_default()).map_or(std::ptr::null_mut(), |r| crate::glib::strdup(&r));
    let s = store();
    if root.is_null() || s.is_none() {
        glib::g_free(root.cast());
        show_empty(v, tr_static("Open a file of the program to debug: its project's configuration shows here."));
        return;
    }
    if glib::g_strcmp0(root, (*v).root) != 0 || kind != (*v).kind {
        save_pending();
        if !(*v).programs.is_null() {
            glib::g_ptr_array_unref((*v).programs);
            (*v).programs = null_mut();
        }
        if !(*v).pythons.is_null() {
            glib::g_ptr_array_unref((*v).pythons);
            (*v).pythons = null_mut();
        }
    }
    glib::g_free((*v).root.cast());
    (*v).root = root;
    (*v).kind = kind;
    let python = kind == DEBUG_KIND_PYTHON;
    let c = s.map(|s| s.borrow_mut().get(&String::from_utf8_lossy(crate::glib::cstr(root).unwrap_or_default())).clone())
             .unwrap_or_default();

    let base = glib::g_path_get_basename(root);
    set_title_markup(v, glib::g_markup_printf_escaped(c"<b>%s</b>  %s".as_ptr(), tr_static("Configuration"), base));
    gtk::gtk_widget_set_tooltip_text((*v).title, root);
    glib::g_free(base.cast());

    (*v).loading = true;
    let mut c = c;
    for f in FIELDS {
        let text = crate::glib::cstring(field_slot(&mut c, f).as_bytes());
        set_text((*v).entries[f as usize], text.as_ptr());
    }
    gtk::gtk_check_button_set_active((*v).stop_on_entry.cast(), c.stop_on_entry as Gboolean);
    gtk::gtk_check_button_set_active((*v).build_first.cast(), c.build_first as Gboolean);
    gtk::gtk_check_button_set_active((*v).just_my_code.cast(), c.just_my_code as Gboolean);
    (*v).loading = false;

    gtk::gtk_label_set_text((*v).labels[Field::Program as usize].cast(),
                            if python { tr_static("Script") } else { tr_static("Program") });
    let file = glib::g_path_get_basename(path);
    let placeholder = if python {
        let format = tr("The file of the tab (%s)");
        glib::g_strdup_printf(format.as_ptr(), file)
    } else {
        glib::g_strdup(tr_static("Asked at the first F5"))
    };
    gtk::gtk_entry_set_placeholder_text((*v).entries[Field::Program as usize].cast(), placeholder);
    glib::g_free(placeholder.cast());
    glib::g_free(file.cast());
    gtk::gtk_widget_set_sensitive((*v).entries[Field::Program as usize],
                                  (!python || c.module.is_empty()) as Gboolean);
    if python {
        let auto_python = automatic_python(v, path);
        let format = tr("Automatic (%s)");
        let text = glib::g_strdup_printf(format.as_ptr(), auto_python);
        gtk::gtk_entry_set_placeholder_text((*v).entries[Field::Python as usize].cast(), text);
        glib::g_free(text.cast());
        glib::g_free(auto_python.cast());
    }
    show_field(v, Field::Module, python);
    show_field(v, Field::Python, python);
    gtk::gtk_widget_set_visible((*v).build_first, (!python) as Gboolean);
    gtk::gtk_widget_set_visible((*v).just_my_code, python as Gboolean);
    gtk::gtk_widget_set_visible((*v).empty, FALSE);
    gtk::gtk_widget_set_visible((*v).grid, TRUE);
}

/// Show the configuration of the current editor tab's project again (the
/// section also does it when it is shown or unfolded)
///
/// # Safety
/// `view` is NULL or a widget.
pub unsafe extern "C" fn debug_config_view_refresh(view: *mut Widget) {
    let v = if view.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(view.cast(), VIEW_KEY.as_ptr()) as *mut View
    };
    if !v.is_null() {
        refresh(v);
    }
}

unsafe extern "C" fn on_expanded(expander: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    if gtk::gtk_expander_get_expanded(expander.cast()) != FALSE {
        refresh(data.cast());
    }
}

unsafe extern "C" fn on_map(_widget: *mut Widget, data: *mut c_void) {
    refresh(data.cast());
}

unsafe extern "C" fn view_free(data: *mut c_void) {
    let v = Box::from_raw(data as *mut View);
    save_pending();
    glib::g_free(v.root.cast());
    if !v.programs.is_null() {
        glib::g_ptr_array_unref(v.programs);
    }
    if !v.pythons.is_null() {
        glib::g_ptr_array_unref(v.pythons);
    }
}

// --- Building ---

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    // SAFETY: a C string
    unsafe {
        theme_add_css(c".debug-config { padding: 2px 8px 6px 8px; }.debug-config entry { font-family: @font_code; }"
                          .as_ptr());
    }
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn add_field(v: *mut View, f: Field, row: c_int, label: *const c_char, placeholder: *const c_char,
                    tooltip: *const c_char) -> *mut Widget {
    let l = gtk::gtk_label_new(label); // no mnemonic: Alt+letter is the window's
    gtk::gtk_label_set_xalign(l.cast(), 0.0);
    let e = gtk::gtk_entry_new();
    gtk::gtk_widget_set_hexpand(e, TRUE);
    if !placeholder.is_null() {
        gtk::gtk_entry_set_placeholder_text(e.cast(), placeholder);
    }
    if !tooltip.is_null() {
        gtk::gtk_widget_set_tooltip_text(e, tooltip);
    }
    gobject::g_object_set_data(e.cast(), FIELD_KEY.as_ptr(), f as isize as *mut c_void);
    type Changed = unsafe extern "C" fn(*mut gtk::GtkEditable, *mut c_void);
    connect(e.cast(), c"changed", on_entry_changed as Changed as *const (), v.cast());
    gtk::gtk_grid_attach((*v).grid.cast(), l, 0, row, 1, 1);
    gtk::gtk_grid_attach((*v).grid.cast(), e, 1, row, 1, 1);
    (*v).labels[f as usize] = l;
    (*v).entries[f as usize] = e;
    e
}

unsafe fn add_check(v: *mut View, bx: *mut Widget, label: *const c_char, tooltip: *const c_char) -> *mut Widget {
    let c = gtk::gtk_check_button_new_with_label(label);
    gtk::gtk_widget_set_tooltip_text(c, tooltip);
    type Toggled = unsafe extern "C" fn(*mut gtk::GtkCheckButton, *mut c_void);
    connect(c.cast(), c"toggled", on_check_toggled as Toggled as *const (), v.cast());
    gtk::gtk_box_append(bx.cast(), c);
    c
}

/// A section, folded
///
/// # Safety
/// `app` is the application's data, alive as long as the section.
pub unsafe extern "C" fn debug_config_view_new(app: *mut AppData) -> *mut Widget {
    ensure_css();
    let v = Box::into_raw(Box::new(View {
        app,
        expander: null_mut(),
        title: null_mut(),
        empty: null_mut(),
        grid: null_mut(),
        labels: [null_mut(); N_FIELDS],
        entries: [null_mut(); N_FIELDS],
        stop_on_entry: null_mut(),
        build_first: null_mut(),
        just_my_code: null_mut(),
        root: null_mut(),
        kind: DEBUG_KIND_NONE,
        programs: null_mut(),
        pythons: null_mut(),
        loading: false,
    }));
    (*v).expander = gtk::gtk_expander_new(std::ptr::null());
    gtk::gtk_widget_add_css_class((*v).expander, c"debug-config".as_ptr());
    (*v).title = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_label_set_xalign((*v).title.cast(), 0.0);
    gtk::gtk_label_set_ellipsize((*v).title.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_expander_set_label_widget((*v).expander.cast(), (*v).title);

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 6);
    gtk::gtk_widget_set_margin_top(bx, 6);
    (*v).empty = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_label_set_xalign((*v).empty.cast(), 0.0);
    gtk::gtk_label_set_wrap((*v).empty.cast(), TRUE);
    gtk::gtk_widget_add_css_class((*v).empty, c"dim-label".as_ptr());
    gtk::gtk_box_append(bx.cast(), (*v).empty);

    (*v).grid = gtk::gtk_grid_new();
    gtk::gtk_grid_set_row_spacing((*v).grid.cast(), 4);
    gtk::gtk_grid_set_column_spacing((*v).grid.cast(), 10);
    let program = add_field(v, Field::Program, 0, tr_static("Program"), std::ptr::null(),
                            tr_static("Relative to the project folder or absolute"));
    path_suggest_attach(program, PATH_SUGGEST_PROGRAMS);
    path_suggest_set_extra(program, Some(on_program_extra), v.cast());
    add_field(v, Field::Module, 1, tr_static("Module"), tr_static("None: the script runs"),
              tr_static("Run as python -m module, in place of the script"));
    add_field(v, Field::Args, 2, tr_static("Arguments"), tr_static("None"), tr_static("Split as a shell would split them"));
    let cwd = add_field(v, Field::Cwd, 3, tr_static("Folder"), tr_static("The project folder"),
                        tr_static("The folder the program runs in"));
    path_suggest_attach(cwd, PATH_SUGGEST_FOLDERS);
    add_field(v, Field::Env, 4, tr_static("Environment"), c"NAME=value NAME2=\"a b\"".as_ptr(),
              tr_static("Variables set for the program, NAME=value pairs split as a shell would split them"));
    let python = add_field(v, Field::Python, 5, tr_static("Python"), std::ptr::null(),
                           tr_static("The Python that runs the program: a path, a virtual environment's folder or a name in the PATH"));
    path_suggest_attach(python, PATH_SUGGEST_PROGRAMS);
    path_suggest_set_extra(python, Some(on_python_extra), v.cast());

    let checks = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    (*v).stop_on_entry = add_check(v, checks, tr_static("Stop at Entry"), tr_static("Pause at the start of the program"));
    (*v).build_first = add_check(v, checks, tr_static("Build First"), tr_static("Run the project's task (F7) before debugging"));
    (*v).just_my_code = add_check(v, checks, tr_static("Just My Code"),
                                  tr_static("Do not step into the libraries and the standard library"));
    gtk::gtk_grid_attach((*v).grid.cast(), checks, 1, 6, 1, 1);
    let note = gtk::gtk_label_new(tr_static("Kept for the project; the next start (F5) uses it."));
    gtk::gtk_label_set_xalign(note.cast(), 0.0);
    gtk::gtk_label_set_wrap(note.cast(), TRUE);
    gtk::gtk_widget_add_css_class(note, c"dim-label".as_ptr());
    gtk::gtk_grid_attach((*v).grid.cast(), note, 1, 7, 1, 1);
    gtk::gtk_box_append(bx.cast(), (*v).grid);
    gtk::gtk_expander_set_child((*v).expander.cast(), bx);

    gobject::g_object_set_data_full((*v).expander.cast(), VIEW_KEY.as_ptr(), v.cast(), Some(view_free));
    type Notify = unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void);
    connect((*v).expander.cast(), c"notify::expanded", on_expanded as Notify as *const (), v.cast());
    type Map = unsafe extern "C" fn(*mut Widget, *mut c_void);
    connect((*v).expander.cast(), c"map", on_map as Map as *const (), v.cast());
    show_empty(v, c"".as_ptr());
    (*v).expander
}
