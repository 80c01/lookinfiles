//! The Configuration section of the Debug tab (debug/debug_config_view.rs,
//! docs/debugger.md): the debug configuration (debug_config) of the project
//! of the current editor tab, shown and changed in place: program or
//! script, Python module, arguments, folder, environment, Python, stop at
//! entry, build first, just my code (the fields of the file's kind only).
//! A change is kept at once (the next F5 takes it) and written to debug.ini
//! shortly after.
#![forbid(unsafe_code)]

use crate::code::code_index::code_index_project_root;
use crate::core::app_events::notice;
use crate::core::app_types::App;
use crate::core::vfs::vfs_is_remote;
use crate::debug::debug_config::{debug_config_split_args, debug_config_split_env, DebugConfig, DebugConfigShared};
use crate::debug::debug_launch::DebugKind;
use crate::debug::debug_launch::{debug_find_in_path, debug_launch_kind, debug_launch_programs, debug_launch_python};
use crate::editor::editor::editor_current_tab;
use crate::gettext::tr;
use crate::glib as g;
use crate::glib::Arg;
use crate::jupyter::ipynb_python;
use crate::theme::theme::theme_add_css_str;
use crate::widgets::path_suggest;
use crate::widgets::path_suggest::{PathSuggest, PATH_SUGGEST_MAX};
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

const SAVE_DELAY_MS: u64 = 600;
const MAX_FOUND: u32 = 30;

thread_local! {
    static STORE: RefCell<Option<DebugConfigShared>> = const { RefCell::new(None) };
    static SAVE_SOURCE: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
    /// for the notice of a failure
    static SAVE_APP: Cell<Option<App>> = const { Cell::new(None) };
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
    /// Every section and its state (the section owns it)
    static VIEWS: RefCell<Vec<(glib::WeakRef<gtk4::Widget>, Weak<View>)>> = const { RefCell::new(Vec::new()) };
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
    app: App,
    title: gtk4::Label, // the expander's label
    empty: gtk4::Label, // why there is no configuration
    grid: gtk4::Grid,
    labels: [gtk4::Label; N_FIELDS],
    entries: [gtk4::Entry; N_FIELDS],
    stop_on_entry: gtk4::CheckButton,
    build_first: gtk4::CheckButton,
    just_my_code: gtk4::CheckButton,
    root: RefCell<Option<Vec<u8>>>, // the project shown
    kind: Cell<DebugKind>,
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
        let text = g::printf(&tr("The debug configuration was not saved: %s"), &[Arg::S(err.message().as_bytes())]);
        let app = SAVE_APP.with(|c| c.get());
        if let Some(app) = app {
            notice(app, Some(&text), false); // the application of the last change, alive
        }
    }
}

fn save_soon(app: App) {
    SAVE_APP.with(|c| c.set(Some(app)));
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

impl View {
    /// Change the configuration of the project shown (none: nothing done);
    /// whether there was one
    fn with_config(&self, change: impl FnOnce(&mut DebugConfig)) -> bool {
        let Some(s) = store() else { return false };
        let Some(root) = self.root.borrow().clone() else { return false };
        change(s.borrow_mut().get(&String::from_utf8_lossy(&root)));
        true
    }
}

impl DebugConfig {
    fn slot(&mut self, f: Field) -> &mut String {
        match f {
            Field::Program => &mut self.program,
            Field::Module => &mut self.module,
            Field::Args => &mut self.args,
            Field::Cwd => &mut self.cwd,
            Field::Env => &mut self.env,
            Field::Python => &mut self.python,
        }
    }
}

impl Field {
    /// The field's text can be used (its quotes close, its pairs are pairs)
    fn is_valid(self, text: &str) -> bool {
        match self {
            Field::Args => debug_config_split_args(text).is_ok(),
            Field::Env => debug_config_split_env(text).is_ok(),
            _ => true,
        }
    }
}

impl View {
    fn on_entry_changed(&self, f: Field, entry: &gtk4::Entry) {
        let value = entry.text().to_string();
        if f.is_valid(&value) {
            entry.remove_css_class("error");
        } else {
            entry.add_css_class("error");
        }
        if self.loading.get() {
            return;
        }
        let mut changed = false;
        self.with_config(|c| {
            let slot = c.slot(f);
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
            self.entries[Field::Program as usize].set_sensitive(value.is_empty());
        }
        save_soon(self.app);
    }

    fn on_check_toggled(&self, check: &gtk4::CheckButton) {
        if self.loading.get() {
            return;
        }
        let on = check.is_active();
        let known = self.with_config(|c| {
            if check == &self.stop_on_entry {
                c.stop_on_entry = on;
            } else if check == &self.build_first {
                c.build_first = on;
            } else if check == &self.just_my_code {
                c.just_my_code = on;
            }
        });
        if known {
            save_soon(self.app);
        }
    }
}

// --- Suggestions ---

/// The texts of found for text: all of them for no text, those going on
/// from a path typed, else those holding it
///
/// # Safety
/// `out` is a GPtrArray of g_free()'d strings.
fn add_found(text: &[u8], is_path: bool, out: &mut Vec<Vec<u8>>, found: &[Vec<u8>]) {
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
        if show && out.len() < PATH_SUGGEST_MAX as usize {
            out.push(item.clone());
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

impl View {
    fn on_program_extra(&self, text: &[u8], is_path: bool) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let Some(root) = self.root.borrow().clone() else { return out };
        if self.programs.borrow().is_none() {
            let programs = if self.kind.get() == DebugKind::Python {
                python_scripts(&root)
            } else {
                debug_launch_programs(Some(&root), MAX_FOUND).iter().map(|p| shown_path(&root, p)).collect()
            };
            self.programs.replace(Some(programs));
        }
        add_found(text, is_path, &mut out, self.programs.borrow().as_deref().unwrap_or_default());
        out
    }
}

fn choices_file() -> Vec<u8> {
    g::build_filename(&g::path_bytes(&crate::core::app_paths::app_config_path()), b"jupyter.ini")
}

impl View {
    fn on_python_extra(&self, text: &[u8], is_path: bool) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let Some(root) = self.root.borrow().clone() else { return out };
        if self.pythons.borrow().is_none() {
            let path = std::env::var_os("PATH").map(|p| g::path_bytes(std::path::Path::new(&p)).into_owned());
            let found = ipynb_python::found(Some(&root), Some(&home()), path.as_deref());
            self.pythons.replace(Some(found.iter().map(|p| shown_path(&root, p)).collect()));
        }
        add_found(text, is_path, &mut out, self.pythons.borrow().as_deref().unwrap_or_default());
        out
    }
}

// --- Showing a project ---

fn set_text(entry: &gtk4::Entry, text: &str) {
    if entry.text() != text {
        entry.set_text(text);
    }
}

impl View {
    fn show_field(&self, f: Field, shown: bool) {
        self.labels[f as usize].set_visible(shown);
        self.entries[f as usize].set_visible(shown);
    }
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

impl View {
    fn set_title(&self, extra: Option<&[u8]>) {
        let mut m = format!("<b>{}</b>", glib::markup_escape_text(&tr("Configuration")));
        if let Some(extra) = extra {
            m.push_str("  ");
            m.push_str(&glib::markup_escape_text(&String::from_utf8_lossy(extra)));
        }
        self.title.set_markup(&m);
    }

    fn show_empty(&self, why: &str) {
        save_pending();
        self.root.replace(None);
        self.empty.set_text(why);
        self.empty.set_visible(true);
        self.grid.set_visible(false);
        self.set_title(None);
    }

    fn refresh(&self) {
        let path = editor_current_tab(self.app).and_then(|t| t.path.get());
        let Some(path) = path else {
            self.show_empty(&tr("Open a file of the program to debug: its project's configuration shows here."));
            return;
        };
        if vfs_is_remote(&path) {
            self.show_empty(&tr("Debugging on a remote machine is not supported yet"));
            return;
        }
        let kind = debug_launch_kind(&path);
        if kind == DebugKind::None {
            self.show_empty(&tr("No debugger for this kind of file"));
            return;
        }
        let (Some(root), Some(s)) = (code_index_project_root(&path), store()) else {
            self.show_empty(&tr("Open a file of the program to debug: its project's configuration shows here."));
            return;
        };
        if self.root.borrow().as_deref() != Some(&root[..]) || kind != self.kind.get() {
            save_pending();
            self.programs.replace(None);
            self.pythons.replace(None);
        }
        self.root.replace(Some(root.clone()));
        self.kind.set(kind);
        let python = kind == DebugKind::Python;
        let mut c = s.borrow_mut().get(&String::from_utf8_lossy(&root)).clone();

        self.set_title(Some(g::basename(&root)));
        self.title.set_tooltip_text(Some(&String::from_utf8_lossy(&root)));

        self.loading.set(true);
        for f in FIELDS {
            set_text(&self.entries[f as usize], c.slot(f));
        }
        self.stop_on_entry.set_active(c.stop_on_entry);
        self.build_first.set_active(c.build_first);
        self.just_my_code.set_active(c.just_my_code);
        self.loading.set(false);

        self.labels[Field::Program as usize].set_text(if python { tr("Script") } else { tr("Program") }.as_str());
        let file = g::basename(&path);
        let placeholder = if python {
            g::printf(&tr("The file of the tab (%s)"), &[Arg::S(file)])
        } else {
            tr("Asked at the first F5").as_bytes().to_vec()
        };
        let program = &self.entries[Field::Program as usize];
        program.set_placeholder_text(Some(&String::from_utf8_lossy(&placeholder)));
        program.set_sensitive(!python || c.module.is_empty());
        if python {
            let text = g::printf(&tr("Automatic (%s)"), &[Arg::S(&automatic_python(&root, &path))]);
            self.entries[Field::Python as usize].set_placeholder_text(Some(&String::from_utf8_lossy(&text)));
        }
        self.show_field(Field::Module, python);
        self.show_field(Field::Python, python);
        self.build_first.set_visible(!python);
        self.just_my_code.set_visible(python);
        self.empty.set_visible(false);
        self.grid.set_visible(true);
    }
}

fn view_of(widget: &gtk4::Widget) -> Option<Rc<View>> {
    VIEWS.with(|views| {
        let mut views = views.borrow_mut();
        views.retain(|(w, v)| w.upgrade().is_some() && v.strong_count() > 0);
        views.iter().find(|(w, _)| w.upgrade().as_ref() == Some(widget)).and_then(|(_, v)| v.upgrade())
    })
}

/// Show the configuration of the current editor tab's project again (the
/// section also does it when it is shown or unfolded)
pub fn debug_config_view_refresh(view: &gtk4::Widget) {
    if let Some(v) = view_of(view) {
        v.refresh();
    }
}

// --- Building ---

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(".debug-config { padding: 2px 8px 6px 8px; }.debug-config entry { font-family: @font_code; }");
}

/// A field's label and entry (no mnemonic: Alt+letter is the window's)
fn field_widgets(label: &str, placeholder: Option<&str>, tooltip: &str) -> (gtk4::Label, gtk4::Entry) {
    let l = gtk4::Label::new(Some(label));
    l.set_xalign(0.0);
    let e = gtk4::Entry::new();
    e.set_hexpand(true);
    if let Some(p) = placeholder {
        e.set_placeholder_text(Some(p));
    }
    e.set_tooltip_text(Some(tooltip));
    (l, e)
}

fn check(label: &str, tooltip: &str) -> gtk4::CheckButton {
    let c = gtk4::CheckButton::with_label(label);
    c.set_tooltip_text(Some(tooltip));
    c
}

/// A section, folded (`app` the application's data, alive as long as the
/// section)
pub fn debug_config_view_new(app: App) -> gtk4::Widget {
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
        field_widgets(
            &tr("Module"),
            Some(&tr("None: the script runs")),
            &tr("Run as python -m module, in place of the script"),
        ),
        field_widgets(&tr("Arguments"), Some(&tr("None")), &tr("Split as a shell would split them")),
        field_widgets(&tr("Folder"), Some(&tr("The project folder")), &tr("The folder the program runs in")),
        field_widgets(
            &tr("Environment"),
            Some("NAME=value NAME2=\"a b\""),
            &tr("Variables set for the program, NAME=value pairs split as a shell would split them"),
        ),
        field_widgets(
            &tr("Python"),
            None,
            &tr("The Python that runs the program: a path, a virtual environment's folder or a name in the PATH"),
        ),
    ];
    for (row, (l, e)) in fields.iter().enumerate() {
        grid.attach(l, 0, row as i32, 1, 1);
        grid.attach(e, 1, row as i32, 1, 1);
    }
    let checks = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    let stop_on_entry = check(&tr("Stop at Entry"), &tr("Pause at the start of the program"));
    let build_first = check(&tr("Build First"), &tr("Run the project's task (F7) before debugging"));
    let just_my_code = check(&tr("Just My Code"), &tr("Do not step into the libraries and the standard library"));
    for c in [&stop_on_entry, &build_first, &just_my_code] {
        checks.append(c);
    }
    grid.attach(&checks, 1, 6, 1, 1);
    let note = gtk4::Label::new(Some(&tr("Kept for the project; the next start (F5) uses it.")));
    note.set_xalign(0.0);
    note.set_wrap(true);
    note.add_css_class("dim-label");
    grid.attach(&note, 1, 7, 1, 1);
    bx.append(&grid);
    expander.set_child(Some(&bx));

    let v = Rc::new(View {
        app,
        title,
        empty,
        grid,
        labels: fields.clone().map(|(l, _)| l),
        entries: fields.map(|(_, e)| e),
        stop_on_entry,
        build_first,
        just_my_code,
        root: RefCell::new(None),
        kind: Cell::new(DebugKind::None),
        programs: RefCell::new(None),
        pythons: RefCell::new(None),
        loading: Cell::new(false),
    });
    let weak = Rc::downgrade(&v);
    for f in FIELDS {
        v.entries[f as usize].connect_changed(glib::clone!(
            #[strong]
            weak,
            move |e| {
                if let Some(v) = weak.upgrade() {
                    v.on_entry_changed(f, e);
                }
            }
        ));
    }
    for c in [&v.stop_on_entry, &v.build_first, &v.just_my_code] {
        c.connect_toggled(glib::clone!(
            #[strong]
            weak,
            move |c| {
                if let Some(v) = weak.upgrade() {
                    v.on_check_toggled(c);
                }
            }
        ));
    }
    let entry = |f: Field| &v.entries[f as usize];
    // The View holds the entries: the extras hold it weakly
    let extra = |f: fn(&View, &[u8], bool) -> Vec<Vec<u8>>| -> path_suggest::ExtraFn {
        let weak = weak.clone();
        Rc::new(move |text, is_path| weak.upgrade().map_or_else(Vec::new, |v| f(&v, text, is_path)))
    };
    path_suggest::attach(entry(Field::Program), PathSuggest::Programs);
    path_suggest::set_extra(entry(Field::Program), Some(extra(View::on_program_extra)));
    path_suggest::attach(entry(Field::Cwd), PathSuggest::Folders);
    path_suggest::attach(entry(Field::Python), PathSuggest::Programs);
    path_suggest::set_extra(entry(Field::Python), Some(extra(View::on_python_extra)));

    VIEWS.with(|views| views.borrow_mut().push((expander.upcast_ref::<gtk4::Widget>().downgrade(), weak.clone())));
    // The section owns its state: this handler holds it, dropped with the
    // section's handlers
    expander.connect_expanded_notify(move |e| {
        if e.is_expanded() {
            v.refresh();
        }
    });
    expander.connect_map(glib::clone!(
        #[strong]
        weak,
        move |_| {
            if let Some(v) = weak.upgrade() {
                v.refresh();
            }
        }
    ));
    if let Some(v) = weak.upgrade() {
        v.show_empty("");
    }
    expander.upcast()
}
