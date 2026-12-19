//! The Configuration section of the Debug tab (debug/debug_config_view.rs,
//! docs/debugger.md): the debug configuration (debug_config) of the project
//! of the current editor tab, shown and changed in place: program or
//! script, Python module, arguments, folder, environment, Python, stop at
//! entry, build first, just my code (the fields of the file's kind only).
//! A change is kept at once (the next F5 takes it) and written to debug.ini
//! shortly after.

use crate::editor::editor::editor_current_tab;
use crate::code::code_index::code_index_project_root;
use crate::core::app_events::app_notice;
use crate::core::app_types::AppData;
use crate::core::vfs::vfs_is_remote;
use crate::debug::debug_config::{debug_config_split_args, debug_config_split_env, DebugConfig, DebugConfigShared};
use crate::debug::debug_launch::{debug_find_in_path, debug_launch_kind, debug_launch_programs, debug_launch_python};
use crate::gettext::tr;
use crate::glib as g;
use crate::glib::Arg;
use crate::jupyter::ipynb_python;
use crate::theme::theme::theme_add_css;
use crate::widgets::path_suggest::{path_suggest_attach, path_suggest_set_extra};
use gtk4::glib;
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;
use std::rc::Rc;
use std::time::Duration;

type Widget = gtk4::ffi::GtkWidget;

const SAVE_DELAY_MS: u64 = 600;
const VIEW_KEY: &str = "lookin-debug-config-view";
const MAX_FOUND: u32 = 30;
use crate::widgets::path_suggest::{PATH_SUGGEST_FOLDERS, PATH_SUGGEST_MAX, PATH_SUGGEST_PROGRAMS};
use crate::debug::debug_launch::{DEBUG_KIND_NONE, DEBUG_KIND_PYTHON};

thread_local! {
    static STORE: RefCell<Option<DebugConfigShared>> = const { RefCell::new(None) };
    static SAVE_SOURCE: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
    /// for the notice of a failure
    static SAVE_APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn store() -> Option<DebugConfigShared> {
    STORE.with(|s| s.borrow().clone())
}

/// The store the sections show (the session's; None at exit)
pub fn debug_config_view_set_store(s: Option<DebugConfigShared>) {
    save_pending(); // the changes written first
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
    title: gtk4::Label, // the expander's label
    empty: gtk4::Label, // why there is no configuration
    grid: gtk4::Grid,
    labels: [gtk4::Label; N_FIELDS],
    entries: [gtk4::Entry; N_FIELDS],
    stop_on_entry: gtk4::CheckButton,
    build_first: gtk4::CheckButton,
    just_my_code: gtk4::CheckButton,
    root: RefCell<Option<Vec<u8>>>, // the project shown
    kind: Cell<c_int>,
    programs: RefCell<Option<Vec<Vec<u8>>>>, // suggestions of the program field (field texts)
    pythons: RefCell<Option<Vec<Vec<u8>>>>,  // of the Python field
    loading: Cell<bool>,                     // the fields set from the configuration
}

impl Drop for View {
    fn drop(&mut self) {
        save_pending();
    }
}

// --- Saving ---

fn save_now() {
    SAVE_SOURCE.with(|c| c.take());
    let saved = store().map(|s| s.borrow().save());
    if let Some(Err(err)) = saved {
        let text = g::cstring(&g::printf(&tr("The debug configuration was not saved: %s"), &[Arg::S(err.message().as_bytes())]));
        let app = SAVE_APP.with(|c| c.get());
        if !app.is_null() {
            // SAFETY: the application of the last change, alive
            unsafe { app_notice(app, text.as_ptr(), 0) };
        }
    }
}

fn save_soon(app: *mut AppData) {
    SAVE_APP.with(|c| c.set(app));
    if let Some(id) = SAVE_SOURCE.with(|c| c.take()) {
        id.remove();
    }
    let id = glib::timeout_add_local_once(Duration::from_millis(SAVE_DELAY_MS), save_now);
    SAVE_SOURCE.with(|c| c.replace(Some(id)));
}

fn save_pending() {
    let Some(id) = SAVE_SOURCE.with(|c| c.take()) else { return };
    id.remove();
    save_now();
}

/// Change the configuration of the project shown (none: nothing done);
/// whether there was one
fn with_config(v: &View, change: impl FnOnce(&mut DebugConfig)) -> bool {
    let Some(s) = store() else { return false };
    let Some(root) = v.root.borrow().clone() else { return false };
    change(s.borrow_mut().get(&String::from_utf8_lossy(&root)));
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

/// The field's text can be used (its quotes close, its pairs are pairs)
fn field_valid(f: Field, text: &str) -> bool {
    match f {
        Field::Args => debug_config_split_args(text).is_ok(),
        Field::Env => debug_config_split_env(text).is_ok(),
        _ => true,
    }
}

fn on_entry_changed(v: &View, f: Field, entry: &gtk4::Entry) {
    let value = entry.text().to_string();
    if field_valid(f, &value) {
        entry.remove_css_class("error");
    } else {
        entry.add_css_class("error");
    }
    if v.loading.get() {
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
        v.entries[Field::Program as usize].set_sensitive(value.is_empty());
    }
    save_soon(v.app);
}

fn on_check_toggled(v: &View, check: &gtk4::CheckButton) {
    if v.loading.get() {
        return;
    }
    let on = check.is_active();
    let known = with_config(v, |c| {
        if check == &v.stop_on_entry {
            c.stop_on_entry = on;
        } else if check == &v.build_first {
            c.build_first = on;
        } else if check == &v.just_my_code {
            c.just_my_code = on;
        }
    });
    if known {
        save_soon(v.app);
    }
}

// --- Suggestions ---

/// The texts of found for text: all of them for no text, those going on
/// from a path typed, else those holding it
///
/// # Safety
/// `out` is a GPtrArray of g_free()'d strings.
unsafe fn add_found(text: &[u8], is_path: bool, out: *mut glib::ffi::GPtrArray, found: &[Vec<u8>]) {
    let needle = g::casefold(text);
    for item in found {
        let show = if text.is_empty() {
            true
        } else if is_path {
            item.starts_with(text) && item[..] != *text
        } else {
            let hay = g::casefold(item);
            hay.windows(needle.len()).any(|w| w == &needle[..])
        };
        if show && (*out).len < PATH_SUGGEST_MAX {
            glib::ffi::g_ptr_array_add(out, g::strdup(item).cast());
        }
    }
}

fn home() -> Vec<u8> {
    g::path_bytes(&glib::home_dir()).into_owned()
}

/// A path shown relative to root when it is in it, else with ~
fn shown_path(root: &[u8], path: &[u8]) -> Vec<u8> {
    let n = root.len();
    if n > 0 && path.starts_with(root) && path.get(n) == Some(&b'/') {
        return path[n + 1..].to_vec();
    }
    crate::core::folder_complete::tilde(path, Some(&home()))
}

/// The scripts of the project's folder (not recursive), for a Python program
fn python_scripts(root: &[u8]) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = Vec::new();
    if let Ok(dir) = std::fs::read_dir(g::path_from_bytes(root)) {
        for entry in dir.flatten() {
            if out.len() >= MAX_FOUND as usize {
                break;
            }
            let name = g::path_bytes(std::path::Path::new(&entry.file_name())).into_owned();
            if name.first() != Some(&b'.') && name.ends_with(b".py") {
                out.push(name);
            }
        }
    }
    out.sort();
    out
}

/// The View of a path_suggest extra's data
///
/// # Safety
/// `data` is the pointer of a View's Rc, alive with its section.
unsafe fn view_of_data<'a>(data: *mut c_void) -> &'a View {
    &*(data as *const View)
}

unsafe extern "C" fn on_program_extra(text: *const c_char, is_path: c_int, out: *mut glib::ffi::GPtrArray,
                                      data: *mut c_void) {
    let v = view_of_data(data);
    let Some(root) = v.root.borrow().clone() else { return };
    if v.programs.borrow().is_none() {
        let programs = if v.kind.get() == DEBUG_KIND_PYTHON {
            python_scripts(&root)
        } else {
            debug_launch_programs(Some(&root), MAX_FOUND).iter().map(|p| shown_path(&root, p)).collect()
        };
        v.programs.replace(Some(programs));
    }
    add_found(g::cstr(text).unwrap_or_default(), is_path != 0, out, v.programs.borrow().as_deref().unwrap_or_default());
}

fn choices_file() -> Vec<u8> {
    g::build_filename(&g::path_bytes(&crate::core::app_paths::app_config_path()), b"jupyter.ini")
}

unsafe extern "C" fn on_python_extra(text: *const c_char, is_path: c_int, out: *mut glib::ffi::GPtrArray,
                                     data: *mut c_void) {
    let v = view_of_data(data);
    let Some(root) = v.root.borrow().clone() else { return };
    if v.pythons.borrow().is_none() {
        let path = std::env::var_os("PATH").map(|p| g::path_bytes(std::path::Path::new(&p)).into_owned());
        let found = ipynb_python::found(Some(&root), Some(&home()), path.as_deref());
        v.pythons.replace(Some(found.iter().map(|p| shown_path(&root, p)).collect()));
    }
    add_found(g::cstr(text).unwrap_or_default(), is_path != 0, out, v.pythons.borrow().as_deref().unwrap_or_default());
}

// --- Showing a project ---

fn set_text(entry: &gtk4::Entry, text: &str) {
    if entry.text() != text {
        entry.set_text(text);
    }
}

fn show_field(v: &View, f: Field, shown: bool) {
    v.labels[f as usize].set_visible(shown);
    v.entries[f as usize].set_visible(shown);
}

/// The Python a Python program would get with no Python configured
fn automatic_python(root: &[u8], file: &[u8]) -> Vec<u8> {
    let dir = g::dirname(file);
    let python = debug_launch_python(None, Some(root), Some(&dir), Some(&choices_file()), &debug_find_in_path);
    match python {
        None => b"python3".to_vec(),
        Some(p) => shown_path(root, &p),
    }
}

fn set_title(v: &View, extra: Option<&[u8]>) {
    let mut m = format!("<b>{}</b>", glib::markup_escape_text(&tr("Configuration").to_string_lossy()));
    if let Some(extra) = extra {
        m.push_str("  ");
        m.push_str(&glib::markup_escape_text(&String::from_utf8_lossy(extra)));
    }
    v.title.set_markup(&m);
}

fn show_empty(v: &View, why: &CStr) {
    save_pending();
    v.root.replace(None);
    v.empty.set_text(&why.to_string_lossy());
    v.empty.set_visible(true);
    v.grid.set_visible(false);
    set_title(v, None);
}

fn refresh(v: &View) {
    // SAFETY: the section's application, alive as long as it
    let tab = unsafe { editor_current_tab(v.app) };
    // SAFETY: NULL or an editor tab
    let Some(path) = (unsafe { if tab.is_null() { None } else { g::cstr((*tab).path).map(<[u8]>::to_vec) } }) else {
        show_empty(v, &tr("Open a file of the program to debug: its project's configuration shows here."));
        return;
    };
    if vfs_is_remote(&path) {
        show_empty(v, &tr("Debugging on a remote machine is not supported yet"));
        return;
    }
    let kind = debug_launch_kind(&path);
    if kind == DEBUG_KIND_NONE {
        show_empty(v, &tr("No debugger for this kind of file"));
        return;
    }
    let (Some(root), Some(s)) = (code_index_project_root(&path), store()) else {
        show_empty(v, &tr("Open a file of the program to debug: its project's configuration shows here."));
        return;
    };
    if v.root.borrow().as_deref() != Some(&root[..]) || kind != v.kind.get() {
        save_pending();
        v.programs.replace(None);
        v.pythons.replace(None);
    }
    v.root.replace(Some(root.clone()));
    v.kind.set(kind);
    let python = kind == DEBUG_KIND_PYTHON;
    let mut c = s.borrow_mut().get(&String::from_utf8_lossy(&root)).clone();

    set_title(v, Some(g::basename(&root)));
    v.title.set_tooltip_text(Some(&String::from_utf8_lossy(&root)));

    v.loading.set(true);
    for f in FIELDS {
        set_text(&v.entries[f as usize], field_slot(&mut c, f));
    }
    v.stop_on_entry.set_active(c.stop_on_entry);
    v.build_first.set_active(c.build_first);
    v.just_my_code.set_active(c.just_my_code);
    v.loading.set(false);

    v.labels[Field::Program as usize].set_text(&if python { tr("Script") } else { tr("Program") }.to_string_lossy());
    let file = g::basename(&path);
    let placeholder = if python {
        g::printf(&tr("The file of the tab (%s)"), &[Arg::S(file)])
    } else {
        tr("Asked at the first F5").to_bytes().to_vec()
    };
    let program = &v.entries[Field::Program as usize];
    program.set_placeholder_text(Some(&String::from_utf8_lossy(&placeholder)));
    program.set_sensitive(!python || c.module.is_empty());
    if python {
        let text = g::printf(&tr("Automatic (%s)"), &[Arg::S(&automatic_python(&root, &path))]);
        v.entries[Field::Python as usize].set_placeholder_text(Some(&String::from_utf8_lossy(&text)));
    }
    show_field(v, Field::Module, python);
    show_field(v, Field::Python, python);
    v.build_first.set_visible(!python);
    v.just_my_code.set_visible(python);
    v.empty.set_visible(false);
    v.grid.set_visible(true);
}

fn view_of(widget: &gtk4::Widget) -> Option<Rc<View>> {
    // SAFETY: only debug_config_view_new() sets this key, to an Rc<View>
    unsafe { widget.data::<Rc<View>>(VIEW_KEY).map(|v| v.as_ref().clone()) }
}

/// Show the configuration of the current editor tab's project again (the
/// section also does it when it is shown or unfolded)
///
/// # Safety
/// `view` is NULL or a widget.
pub unsafe extern "C" fn debug_config_view_refresh(view: *mut Widget) {
    if view.is_null() {
        return;
    }
    if let Some(v) = view_of(&from_glib_none(view)) {
        refresh(&v);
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

/// A field's label and entry (no mnemonic: Alt+letter is the window's)
fn field_widgets(label: &CStr, placeholder: Option<&CStr>, tooltip: &CStr) -> (gtk4::Label, gtk4::Entry) {
    let l = gtk4::Label::new(Some(&label.to_string_lossy()));
    l.set_xalign(0.0);
    let e = gtk4::Entry::new();
    e.set_hexpand(true);
    if let Some(p) = placeholder {
        e.set_placeholder_text(Some(&p.to_string_lossy()));
    }
    e.set_tooltip_text(Some(&tooltip.to_string_lossy()));
    (l, e)
}

fn check(label: &CStr, tooltip: &CStr) -> gtk4::CheckButton {
    let c = gtk4::CheckButton::with_label(&label.to_string_lossy());
    c.set_tooltip_text(Some(&tooltip.to_string_lossy()));
    c
}

/// A section, folded
///
/// # Safety
/// `app` is the application's data, alive as long as the section.
pub unsafe extern "C" fn debug_config_view_new(app: *mut AppData) -> *mut Widget {
    ensure_css();
    let expander = gtk4::Expander::new(None);
    expander.add_css_class("debug-config");
    let title = gtk4::Label::new(None);
    title.set_xalign(0.0);
    title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    expander.set_label_widget(Some(&title));

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    bx.set_margin_top(6);
    let empty = gtk4::Label::new(None);
    empty.set_xalign(0.0);
    empty.set_wrap(true);
    empty.add_css_class("dim-label");
    bx.append(&empty);

    let grid = gtk4::Grid::new();
    grid.set_row_spacing(4);
    grid.set_column_spacing(10);
    let fields = [
        field_widgets(&tr("Program"), None, &tr("Relative to the project folder or absolute")),
        field_widgets(&tr("Module"), Some(&tr("None: the script runs")), &tr("Run as python -m module, in place of the script")),
        field_widgets(&tr("Arguments"), Some(&tr("None")), &tr("Split as a shell would split them")),
        field_widgets(&tr("Folder"), Some(&tr("The project folder")), &tr("The folder the program runs in")),
        field_widgets(&tr("Environment"), Some(c"NAME=value NAME2=\"a b\""),
                      &tr("Variables set for the program, NAME=value pairs split as a shell would split them")),
        field_widgets(&tr("Python"), None,
                      &tr("The Python that runs the program: a path, a virtual environment's folder or a name in the PATH")),
    ];
    for (row, (l, e)) in fields.iter().enumerate() {
        grid.attach(l, 0, row as c_int, 1, 1);
        grid.attach(e, 1, row as c_int, 1, 1);
    }
    let checks = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    let stop_on_entry = check(&tr("Stop at Entry"), &tr("Pause at the start of the program"));
    let build_first = check(&tr("Build First"), &tr("Run the project's task (F7) before debugging"));
    let just_my_code = check(&tr("Just My Code"), &tr("Do not step into the libraries and the standard library"));
    for c in [&stop_on_entry, &build_first, &just_my_code] {
        checks.append(c);
    }
    grid.attach(&checks, 1, 6, 1, 1);
    let note = gtk4::Label::new(Some(&tr("Kept for the project; the next start (F5) uses it.").to_string_lossy()));
    note.set_xalign(0.0);
    note.set_wrap(true);
    note.add_css_class("dim-label");
    grid.attach(&note, 1, 7, 1, 1);
    bx.append(&grid);
    expander.set_child(Some(&bx));

    let v = Rc::new(View { app,
                           title,
                           empty,
                           grid,
                           labels: fields.clone().map(|(l, _)| l),
                           entries: fields.map(|(_, e)| e),
                           stop_on_entry,
                           build_first,
                           just_my_code,
                           root: RefCell::new(None),
                           kind: Cell::new(DEBUG_KIND_NONE),
                           programs: RefCell::new(None),
                           pythons: RefCell::new(None),
                           loading: Cell::new(false) });
    let weak = Rc::downgrade(&v);
    for f in FIELDS {
        v.entries[f as usize].connect_changed(glib::clone!(#[strong] weak, move |e| {
            if let Some(v) = weak.upgrade() {
                on_entry_changed(&v, f, e);
            }
        }));
    }
    for c in [&v.stop_on_entry, &v.build_first, &v.just_my_code] {
        c.connect_toggled(glib::clone!(#[strong] weak, move |c| {
            if let Some(v) = weak.upgrade() {
                on_check_toggled(&v, c);
            }
        }));
    }
    let entry_ptr = |f: Field| -> *mut Widget { v.entries[f as usize].upcast_ref::<gtk4::Widget>().to_glib_none().0 };
    let data = Rc::as_ptr(&v) as *mut c_void; // alive with the expander
    path_suggest_attach(entry_ptr(Field::Program), PATH_SUGGEST_PROGRAMS);
    path_suggest_set_extra(entry_ptr(Field::Program), Some(on_program_extra), data);
    path_suggest_attach(entry_ptr(Field::Cwd), PATH_SUGGEST_FOLDERS);
    path_suggest_attach(entry_ptr(Field::Python), PATH_SUGGEST_PROGRAMS);
    path_suggest_set_extra(entry_ptr(Field::Python), Some(on_python_extra), data);

    expander.set_data(VIEW_KEY, v.clone());
    expander.connect_expanded_notify(glib::clone!(#[strong] weak, move |e| {
        if let Some(v) = weak.upgrade().filter(|_| e.is_expanded()) {
            refresh(&v);
        }
    }));
    expander.connect_map(glib::clone!(#[strong] weak, move |_| {
        if let Some(v) = weak.upgrade() {
            refresh(&v);
        }
    }));
    show_empty(&v, c"");
    expander.upcast_ref::<gtk4::Widget>().to_glib_full()
}
