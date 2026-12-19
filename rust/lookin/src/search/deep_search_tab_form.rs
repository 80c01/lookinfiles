//! The form of the Deep Search tab (search/deep_search_tab.rs): its
//! fields, the criteria read from them (errors shown) or filled from a
//! saved search, the options, the category and extensions that exclude
//! each other, the folder buttons and the page's keys. The tab itself is
//! in deep_search_tab.rs.

use crate::core::app_types::AppData;
use crate::core::file_types::{file_family_name, FILE_FAMILY_OTHER};
use crate::core::remote_path::remote_path_parse;
use crate::explorer::folder_suggest::{folder_suggest_attach, folder_suggest_is_open};
use crate::gettext::tr;
use crate::glib::{printf_s, Gboolean, FALSE};
use crate::search::deep_query::{deep_query_check, deep_query_parse_date, deep_query_parse_size, DeepQuery};
use crate::search::deep_search_date::deep_search_calendar_button;
use crate::search::deep_search_store::SavedDeepSearch;
use crate::search::deep_search_tab::{set_label, small_label, start_search, stop_search, DeepSearchTab};
use crate::search::text_search::text_search_check;
use crate::theme::icons::icon_button;
use gtk4::gdk;
use gtk4::glib::{self, Propagation};
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint, CStr, CString};
use std::rc::Weak;

/// The option toggles of the content, and their keys (with Alt), as in
/// Search in Files
pub(crate) const OPT_CASE: usize = 0;
pub(crate) const OPT_WORD: usize = 1;
pub(crate) const OPT_REGEX: usize = 2;
pub(crate) const OPT_FUZZY: usize = 3;
pub(crate) const OPT_COUNT: usize = 4;
const OPTION_KEYS: [gdk::Key; OPT_COUNT] = [gdk::Key::m, gdk::Key::w, gdk::Key::r, gdk::Key::l];

/// The widgets of the form
pub(crate) struct Form {
    pub(crate) folder: gtk4::Entry,
    pub(crate) use_current: gtk4::Button, // shown when the folder is not the explorer's
    pub(crate) name: gtk4::Entry,
    pub(crate) extensions: gtk4::Entry,
    pub(crate) family: gtk4::DropDown, // any, then the FileFamily values
    pub(crate) content: gtk4::Entry,
    pub(crate) options: [gtk4::ToggleButton; OPT_COUNT],
    pub(crate) kind: gtk4::DropDown, // DeepKind
    pub(crate) min_size: gtk4::Entry,
    pub(crate) max_size: gtk4::Entry,
    pub(crate) after: gtk4::Entry,
    pub(crate) before: gtk4::Entry,
    pub(crate) exclude: gtk4::Entry,
    pub(crate) depth: gtk4::Entry,
    pub(crate) hidden: gtk4::CheckButton,
    pub(crate) one_fs: gtk4::CheckButton,
    pub(crate) error: gtk4::Label, // why the criteria cannot run
}

impl Form {
    pub(crate) fn option_on(&self, opt: usize) -> bool {
        self.options[opt].is_active()
    }

    /// The fields that take text
    fn fields(&self) -> [&gtk4::Entry; 10] {
        [&self.folder, &self.name, &self.extensions, &self.content, &self.min_size, &self.max_size, &self.after,
         &self.before, &self.exclude, &self.depth]
    }
}

/// The text of a field, as bytes
pub(crate) fn field_text(entry: &gtk4::Entry) -> Vec<u8> {
    entry.text().as_bytes().to_vec()
}

fn widget(w: &impl IsA<gtk4::Widget>) -> &gtk4::Widget {
    w.upcast_ref()
}

// The form

/// The error under the form (None: hidden); field gets the error look and
/// the focus
pub(crate) fn show_error(f: &Form, field: Option<&gtk4::Widget>, text: Option<Vec<u8>>) {
    f.error.set_visible(text.is_some());
    set_label(&f.error, text.as_deref().unwrap_or(b""));
    if let Some(field) = field {
        field.add_css_class("error");
        field.grab_focus();
    }
}

pub(crate) fn clear_errors(f: &Form) {
    for e in [&f.folder, &f.content, &f.min_size, &f.max_size, &f.after, &f.before, &f.depth] {
        e.remove_css_class("error");
    }
    show_error(f, None, None);
}

fn read_size(f: &Form, field: &gtk4::Entry, out: &mut i64) -> bool {
    *out = -1;
    let text = field_text(field);
    if let Some(size) = deep_query_parse_size(&text) {
        *out = size;
        return true;
    }
    // TRANSLATORS: %s is the size typed
    show_error(f, Some(widget(field)), Some(printf_s(&tr("Not a size: %s (sizes look like 42, 500k, 10M, 2G)"), &text)));
    false
}

fn read_date(f: &Form, field: &gtk4::Entry, now: &glib::DateTime, end_of_day: bool, out: &mut i64) -> bool {
    *out = 0;
    let text = field_text(field);
    if let Some(date) = deep_query_parse_date(&text, now, end_of_day) {
        *out = date;
        return true;
    }
    // TRANSLATORS: %s is the date typed; keep today, yesterday and the units in English, they are what is read
    show_error(f, Some(widget(field)), Some(printf_s(&tr("Not a date: %s (dates look like 2026-11-01, today, yesterday, 7d, 3h, 2w, 6m, 1y)"),
                                                     &text)));
    false
}

/// The criteria of the form into q; false (the error shown) when one is
/// wrong
pub(crate) fn read_form(f: &Form, q: &mut DeepQuery) -> bool {
    *q = DeepQuery::default();
    q.name = Some(field_text(&f.name));
    q.extensions = Some(field_text(&f.extensions));
    q.family = (f.family.selected() as c_int).wrapping_sub(1); // 0: any
    q.exclude = Some(field_text(&f.exclude));
    let content = field_text(&f.content);
    if !content.is_empty() {
        q.content = Some(content);
    }
    q.content_opts.match_case = f.option_on(OPT_CASE) as Gboolean;
    q.content_opts.whole_word = f.option_on(OPT_WORD) as Gboolean;
    q.content_opts.regex = f.option_on(OPT_REGEX) as Gboolean;
    q.content_opts.fuzzy = f.option_on(OPT_FUZZY) as Gboolean;
    q.kind = f.kind.selected() as c_int;
    q.hidden = f.hidden.is_active();
    q.one_filesystem = f.one_fs.is_active();
    if !read_size(f, &f.min_size, &mut q.min_size) || !read_size(f, &f.max_size, &mut q.max_size) {
        return false;
    }
    let Ok(now) = glib::DateTime::now_local() else { return false };
    let dates = read_date(f, &f.after, &now, false, &mut q.after) && read_date(f, &f.before, &now, true, &mut q.before);
    if !dates {
        return false;
    }
    let depth = field_text(&f.depth);
    let depth = crate::glib::strip(&depth);
    let levels: Option<i64> = if depth.is_empty() {
        Some(0)
    } else {
        std::str::from_utf8(depth).ok().and_then(|d| d.parse::<i64>().ok()).filter(|l| (1..=10000).contains(l))
    };
    let Some(levels) = levels else {
        show_error(f, Some(widget(&f.depth)),
                   Some(tr("The depth is a number of levels: 1 for the folder's own entries").to_bytes().to_vec()));
        return false;
    };
    q.max_depth = levels as c_int;
    if let Some(content) = &q.content {
        if let Some(why) = text_search_check(content, &q.content_opts) {
            // TRANSLATORS: %s is the error of the regular expression
            show_error(f, Some(widget(&f.content)), Some(printf_s(&tr("Invalid regular expression: %s"), &why)));
            return false;
        }
    }
    if let Some(why) = deep_query_check(q) {
        // the sizes or the dates in the wrong order
        show_error(f, None, Some(why));
        return false;
    }
    true
}

/// The folder typed, '~' expanded and canonical, None when empty
pub(crate) fn folder_path(app: *mut AppData, f: &Form) -> Option<Vec<u8>> {
    let typed = field_text(&f.folder);
    let path = crate::glib::strip(&typed);
    let c = crate::glib::cstring(path);
    let mut local: *mut std::ffi::c_char = std::ptr::null_mut();
    // SAFETY: the application's data (alive as long as its pages); a C
    // string; local, set or not, is a new string taken here
    if unsafe { remote_path_parse(app, c.as_ptr(), &mut local) } != FALSE {
        // "machine:path": where it is seen here (None: outside the
        // machine's folder)
        return unsafe { crate::glib::take(local) };
    }
    let mut path = path.to_vec();
    if path.first() == Some(&b'~') && (path.len() == 1 || path[1] == b'/') {
        let home = glib::home_dir();
        path = crate::glib::build_filename(home.to_string_lossy().as_bytes(), &path[1..]);
    }
    (!path.is_empty()).then(|| crate::glib::canonicalize_filename(&path, None))
}

// Buttons and keys

pub(crate) fn set_entry(e: &gtk4::Entry, text: &[u8]) {
    e.set_text(&String::from_utf8_lossy(text));
}

/// set_entry() of a field of a saved search
fn set_entry_opt(e: &gtk4::Entry, text: &Option<CString>) {
    set_entry(e, text.as_deref().map_or(b"", CStr::to_bytes));
}

/// A copy of text (stripped), None when empty
pub(crate) fn dup_nonempty(text: &[u8], strip: bool) -> Option<CString> {
    let s = if strip { crate::glib::strip(text) } else { text };
    let s = crate::glib::until_nul(s);
    (!s.is_empty()).then(|| crate::glib::cstring(s))
}

/// Fill the criteria widgets from s (without touching the folder)
pub(crate) fn apply_form(f: &Form, s: &SavedDeepSearch) {
    set_entry_opt(&f.name, &s.name);
    let family = if s.family >= 0 && s.family < FILE_FAMILY_OTHER { (s.family + 1) as c_uint } else { 0 };
    f.family.set_selected(family);
    if s.family >= 0 {
        set_entry(&f.extensions, b"");
    } else {
        set_entry_opt(&f.extensions, &s.extensions);
    }
    set_entry_opt(&f.content, &s.content);
    f.options[OPT_CASE].set_active(s.content_opts.match_case != FALSE);
    f.options[OPT_WORD].set_active(s.content_opts.whole_word != FALSE);
    f.options[OPT_REGEX].set_active(s.content_opts.regex != FALSE);
    f.options[OPT_FUZZY].set_active(s.content_opts.regex == FALSE && s.content_opts.fuzzy != FALSE);
    f.kind.set_selected(s.kind as c_uint);
    set_entry_opt(&f.min_size, &s.min_size);
    set_entry_opt(&f.max_size, &s.max_size);
    set_entry_opt(&f.after, &s.after);
    set_entry_opt(&f.before, &s.before);
    set_entry_opt(&f.exclude, &s.exclude);
    set_entry_opt(&f.depth, &s.depth);
    f.hidden.set_active(s.hidden);
    f.one_fs.set_active(s.one_filesystem);
}

/// The explorer's folder, when there is one
fn base_dir(app: *mut AppData) -> Option<Vec<u8>> {
    // SAFETY: the application's data, alive as long as its pages
    unsafe { crate::glib::cstr((*app).base_dir).map(<[u8]>::to_vec) }
}

pub(crate) fn sync_use_current(app: *mut AppData, f: &Form) {
    let mut differs = false;
    if let Some(base) = base_dir(app).filter(|b| !b.is_empty()) {
        differs = folder_path(app, f) != Some(crate::glib::canonicalize_filename(&base, None));
    }
    f.use_current.set_visible(differs);
}

/// Regex and letters in order exclude each other
fn on_option_toggled(f: &Form, button: &gtk4::ToggleButton) {
    if button.is_active() {
        if button == &f.options[OPT_REGEX] {
            f.options[OPT_FUZZY].set_active(false);
        } else if button == &f.options[OPT_FUZZY] {
            f.options[OPT_REGEX].set_active(false);
        }
    }
    f.options[OPT_WORD].set_sensitive(!f.option_on(OPT_FUZZY));
}

/// Extensions or a category, not both: a category empties and dims the
/// extensions; a click in them (or typing) sets "Any category" back
fn on_family_changed(f: &Form) {
    if f.family.selected() > 0 {
        f.extensions.set_text("");
        f.extensions.add_css_class("ds-off");
    } else {
        f.extensions.remove_css_class("ds-off");
    }
}

fn clear_family(f: &Form) {
    if f.family.selected() > 0 {
        f.family.set_selected(0);
    }
}

fn is_field(f: &Form, w: Option<&gtk4::Widget>) -> bool {
    let Some(w) = w else { return false };
    f.fields().iter().any(|&e| w == widget(e) || w.is_ancestor(e))
}

pub(crate) fn on_page_key(dt: &DeepSearchTab, keyval: gdk::Key, state: gdk::ModifierType) -> Propagation {
    let f = &dt.form;
    let mods = state & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK);
    // Alt+M / W / R / L: the content options
    if mods == gdk::ModifierType::ALT_MASK {
        let key = keyval.to_lower();
        for (i, &k) in OPTION_KEYS.iter().enumerate() {
            if key != k {
                continue;
            }
            if f.options[i].is_sensitive() {
                f.options[i].set_active(!f.option_on(i));
            }
            return Propagation::Stop;
        }
        return Propagation::Proceed;
    }
    // SAFETY: a live entry
    if !mods.is_empty() || unsafe { folder_suggest_is_open(widget(&f.folder).as_ptr().cast()) } != FALSE {
        return Propagation::Proceed; // the suggestions' keys
    }
    if keyval == gdk::Key::F5 {
        start_search(dt);
        return Propagation::Stop;
    }
    if keyval == gdk::Key::Escape && dt.is_running() {
        stop_search(dt);
        return Propagation::Stop;
    }
    // Down in a field: to the results
    let focus = dt.page().and_then(|p| p.root()).and_then(|r| r.focus());
    if (keyval == gdk::Key::Down || keyval == gdk::Key::KP_Down) && is_field(f, focus.as_ref()) && dt.results().count() > 0
    {
        dt.results().view().grab_focus();
        return Propagation::Stop;
    }
    Propagation::Proceed
}

/// The tab of a handler, while it lives
fn with_tab(tab: &Weak<DeepSearchTab>, run: impl FnOnce(&DeepSearchTab)) {
    if let Some(dt) = tab.upgrade() {
        run(&dt);
    }
}

fn field_new(tab: &Weak<DeepSearchTab>, placeholder: &CStr, tooltip: &CStr, chars: c_int) -> gtk4::Entry {
    let e = gtk4::Entry::new();
    e.set_placeholder_text(Some(&placeholder.to_string_lossy()));
    e.set_tooltip_text(Some(&tooltip.to_string_lossy()));
    // A small minimum: the form fits a narrow preview panel
    e.set_width_chars(if chars > 0 { chars } else { 6 });
    if chars <= 0 {
        e.set_hexpand(true);
    }
    let tab = tab.clone();
    e.connect_activate(move |_| with_tab(&tab, start_search));
    e
}

/// A label of the form, its fields on its right (a box)
fn form_row(grid: &gtk4::Grid, row: c_int, col: c_int, label: &CStr, width: c_int) -> gtk4::Box {
    let l = gtk4::Label::new(Some(&label.to_string_lossy()));
    l.set_xalign(1.0);
    l.add_css_class("ds-field");
    grid.attach(&l, col, row, 1, 1);
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bx.set_hexpand(true);
    grid.attach(&bx, col + 1, row, width, 1);
    bx
}

fn option_new(tab: &Weak<DeepSearchTab>, label: &str, tooltip: &CStr) -> gtk4::ToggleButton {
    let b = gtk4::ToggleButton::with_label(label);
    b.set_tooltip_text(Some(&tooltip.to_string_lossy()));
    b.set_focus_on_click(false);
    let tab = tab.clone();
    b.connect_toggled(move |b| with_tab(&tab, |dt| on_option_toggled(&dt.form, b)));
    b
}

fn between_label(text: &CStr) -> gtk4::Label {
    let l = gtk4::Label::new(Some(&text.to_string_lossy()));
    l.add_css_class("ds-field");
    l
}

fn drop_down(items: &[&str]) -> gtk4::DropDown {
    gtk4::DropDown::from_strings(items)
}

/// The form, appended to page; its handlers reach the tab through tab
pub(crate) fn build_form(app: *mut AppData, page: &gtk4::Box, tab: &Weak<DeepSearchTab>) -> Form {
    let grid = gtk4::Grid::new();
    grid.add_css_class("ds-form");
    grid.set_row_spacing(6);
    grid.set_column_spacing(8);

    let bx = form_row(&grid, 0, 0, &tr("Folder"), 3);
    let folder = field_new(tab, &tr("Folder to search"), &tr("The folder searched, with everything below it"), 0);
    bx.append(&folder);
    // SAFETY: a live entry with its parent; the application's data
    unsafe { folder_suggest_attach(widget(&folder).as_ptr().cast(), app) };
    let parent = icon_button(c"pan-up", Some(&tr("Parent Folder")));
    let weak_folder = folder.downgrade();
    parent.connect_clicked(move |_| {
        if let Some(folder) = weak_folder.upgrade() {
            let path = field_text(&folder);
            let parent = crate::glib::dirname(crate::glib::strip(&path));
            set_entry(&folder, &parent);
        }
    });
    bx.append(&parent);
    let use_current = icon_button(c"folder", Some(&tr("Use the Explorer's Folder")));
    let weak_folder = folder.downgrade();
    use_current.connect_clicked(move |_| {
        if let (Some(folder), Some(base)) = (weak_folder.upgrade(), base_dir(app)) {
            set_entry(&folder, &base);
        }
    });
    bx.append(&use_current);
    let t = tab.clone();
    folder.connect_changed(move |_| with_tab(&t, |dt| sync_use_current(dt.app, &dt.form)));

    let bx = form_row(&grid, 1, 0, &tr("Name"), 1);
    let name = field_new(tab, &tr("Part of the name, or *.jpg"),
                         &tr("A part of the name, any case; with * or ? a pattern of the whole name (IMG_????.jpg)"), 0);
    bx.append(&name);
    let bx = form_row(&grid, 1, 2, &tr("Extensions"), 1);
    let extensions = field_new(tab, &tr("c, h, md"), &tr("Extensions separated by commas, any case"), 0);
    let press = gtk4::GestureClick::new();
    press.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let t = tab.clone();
    press.connect_pressed(move |_, _, _, _| with_tab(&t, |dt| clear_family(&dt.form)));
    extensions.add_controller(press);
    let t = tab.clone();
    extensions.connect_changed(move |e| {
        if !e.text().is_empty() {
            with_tab(&t, |dt| clear_family(&dt.form));
        }
    });
    bx.append(&extensions);
    // TRANSLATORS: between the extensions and the category of file
    bx.append(&between_label(&tr("or")));
    let any = tr("Any category").to_string_lossy().into_owned();
    let mut families = vec![any];
    for f in 0..FILE_FAMILY_OTHER {
        families.push(file_family_name(f).to_string_lossy().into_owned());
    }
    let family = drop_down(&families.iter().map(String::as_str).collect::<Vec<_>>());
    family.set_tooltip_text(Some(&tr("A category of files, from their extension, instead of extensions").to_string_lossy()));
    let t = tab.clone();
    family.connect_selected_notify(move |_| with_tab(&t, |dt| on_family_changed(&dt.form)));
    bx.append(&family);

    let bx = form_row(&grid, 2, 0, &tr("Contains"), 1);
    let content = field_new(tab, &tr("Text in the file"), &tr("A text the file holds (files only; binary files are skipped)"), 0);
    bx.append(&content);
    let toggles = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    toggles.add_css_class("linked");
    let options = [
        option_new(tab, "Aa", &tr("Match Case (Alt+M)")),
        option_new(tab, "ab", &tr("Whole Word (Alt+W)")),
        option_new(tab, ".*", &tr("Regular Expression, PCRE Syntax (Alt+R)")),
        option_new(tab, "a\u{2026}z", &tr("Letters in Order, Not Next to Each Other: edvim Finds editor_vim (Alt+L)")),
    ];
    for o in &options {
        toggles.append(o);
    }
    bx.append(&toggles);
    let bx = form_row(&grid, 2, 2, &tr("Type"), 1);
    let (k0, k1, k2) = (tr("Files and folders"), tr("Files"), tr("Folders"));
    let kind = drop_down(&[&k0.to_string_lossy(), &k1.to_string_lossy(), &k2.to_string_lossy()]);
    kind.set_tooltip_text(Some(&tr("The kind of entries found (links count as files)").to_string_lossy()));
    bx.append(&kind);

    let size_tip = tr("In bytes, or with k, M, G (powers of 1024); both ends included; files only");
    let bx = form_row(&grid, 3, 0, &tr("Size"), 1);
    let min_size = field_new(tab, &tr("any"), &size_tip, 8);
    bx.append(&min_size);
    bx.append(&between_label(&tr("to")));
    let max_size = field_new(tab, &tr("any"), &size_tip, 8);
    bx.append(&max_size);
    let date_tip = tr("A day (2026-11-01, 2026-11-01 14:30, today, yesterday) or a time ago (30min, 3h, 7d, 2w, 6m, 1y); a day given as the second date is included");
    let bx = form_row(&grid, 3, 2, &tr("Last change"), 1);
    let after = field_new(tab, &tr("any"), &date_tip, 10);
    bx.append(&after);
    bx.append(&deep_search_calendar_button(&after));
    bx.append(&between_label(&tr("to")));
    let before = field_new(tab, &tr("any"), &date_tip, 10);
    bx.append(&before);
    bx.append(&deep_search_calendar_button(&before));

    let bx = form_row(&grid, 4, 0, &tr("Exclude"), 1);
    let exclude = field_new(tab, &tr("node_modules, .git, build/"),
                            &tr("Patterns separated by commas: node_modules (a name at any depth), src/build (from the folder searched), build/ (folders only); the folders left out are not entered"), 0);
    bx.append(&exclude);
    let bx = form_row(&grid, 4, 2, &tr("Depth"), 1);
    let depth = field_new(tab, &tr("any"), &tr("Levels below the folder: 1 for its own entries only"), 5);
    bx.append(&depth);
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    grid.attach(&bx, 1, 5, 3, 1);
    let hidden = gtk4::CheckButton::with_label(&tr("Hidden entries").to_string_lossy());
    hidden.set_tooltip_text(Some(&tr("Also the names starting with a dot").to_string_lossy()));
    bx.append(&hidden);
    let one_fs = gtk4::CheckButton::with_label(&tr("This filesystem only").to_string_lossy());
    one_fs.set_tooltip_text(Some(&tr("Do not enter the other filesystems mounted below the folder").to_string_lossy()));
    one_fs.set_active(true);
    bx.append(&one_fs);
    // Scrolled sideways in a panel narrower than the form
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Never);
    scroll.set_propagate_natural_height(true);
    scroll.set_child(Some(&grid));
    page.append(&scroll);

    let error = small_label("ds-error");
    error.set_wrap(true);
    error.set_visible(false);
    page.append(&error);
    Form {
        folder, use_current, name, extensions, family, content, options, kind, min_size, max_size, after, before,
        exclude, depth, hidden, one_fs, error,
    }
}
