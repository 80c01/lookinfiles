//! The form of the Deep Search tab (search/deep_search_tab.rs): its
//! fields, the criteria read from them (errors shown) or filled from a
//! saved search, the options, the category and extensions that exclude
//! each other, the folder buttons and the page's keys. The tab itself is
//! in deep_search_tab.rs.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::core::file_types::FileFamily;
use crate::explorer::folder_suggest::{folder_suggest_attach, folder_suggest_is_open};
use crate::gettext::tr;
use crate::glib::printf_s;
use crate::search::deep_query::EntryFilter;
use crate::search::deep_query::{deep_query_parse_date, deep_query_parse_size, DeepQuery};
use crate::search::deep_search_date::deep_search_calendar_button;
use crate::search::deep_search_store::SavedDeepSearch;
use crate::search::deep_search_tab::{set_label, small_label, DeepSearchTab};
use crate::search::text_search::text_search_check;
use crate::theme::icons::icon_button;
use gtk4::gdk;
use gtk4::glib::{self, Propagation};
use gtk4::prelude::*;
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
    pub(crate) kind: gtk4::DropDown,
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
        [
            &self.folder,
            &self.name,
            &self.extensions,
            &self.content,
            &self.min_size,
            &self.max_size,
            &self.after,
            &self.before,
            &self.exclude,
            &self.depth,
        ]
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

impl Form {
    /// The error under the form (None: hidden); field gets the error look and
    /// the focus
    pub(crate) fn show_error(&self, field: Option<&gtk4::Widget>, text: Option<Vec<u8>>) {
        self.error.set_visible(text.is_some());
        set_label(&self.error, text.as_deref().unwrap_or(b""));
        if let Some(field) = field {
            field.add_css_class("error");
            field.grab_focus();
        }
    }

    pub(crate) fn clear_errors(&self) {
        for e in [&self.folder, &self.content, &self.min_size, &self.max_size, &self.after, &self.before, &self.depth] {
            e.remove_css_class("error");
        }
        self.show_error(None, None);
    }

    fn read_size(&self, field: &gtk4::Entry, out: &mut i64) -> bool {
        *out = -1;
        let text = field_text(field);
        if let Some(size) = deep_query_parse_size(&text) {
            *out = size;
            return true;
        }
        self.show_error(
            Some(widget(field)),
            // TRANSLATORS: %s is the size typed
            Some(printf_s(&tr("Not a size: %s (sizes look like 42, 500k, 10M, 2G)"), &text)),
        );
        false
    }

    fn read_date(&self, field: &gtk4::Entry, now: &glib::DateTime, end_of_day: bool, out: &mut i64) -> bool {
        *out = 0;
        let text = field_text(field);
        if let Some(date) = deep_query_parse_date(&text, now, end_of_day) {
            *out = date;
            return true;
        }
        self.show_error(
            Some(widget(field)),
            // TRANSLATORS: %s is the date typed; keep today, yesterday and the units in English, they are what is read
            Some(printf_s(
                &tr("Not a date: %s (dates look like 2026-11-01, today, yesterday, 7d, 3h, 2w, 6m, 1y)"),
                &text,
            )),
        );
        false
    }

    /// The criteria of the form into q; false (the error shown) when one is
    /// wrong
    pub(crate) fn read_form(&self, q: &mut DeepQuery) -> bool {
        *q = DeepQuery::default();
        q.name = Some(field_text(&self.name));
        q.extensions = Some(field_text(&self.extensions));
        q.family = self.family_chosen();
        q.exclude = Some(field_text(&self.exclude));
        let content = field_text(&self.content);
        if !content.is_empty() {
            q.content = Some(content);
        }
        q.content_opts.match_case = self.option_on(OPT_CASE);
        q.content_opts.whole_word = self.option_on(OPT_WORD);
        q.content_opts.regex = self.option_on(OPT_REGEX);
        q.content_opts.fuzzy = self.option_on(OPT_FUZZY);
        q.kind = EntryFilter::from_index(self.kind.selected());
        q.hidden = self.hidden.is_active();
        q.one_filesystem = self.one_fs.is_active();
        if !self.read_size(&self.min_size, &mut q.min_size) || !self.read_size(&self.max_size, &mut q.max_size) {
            return false;
        }
        let Ok(now) = glib::DateTime::now_local() else { return false };
        let dates = self.read_date(&self.after, &now, false, &mut q.after)
            && self.read_date(&self.before, &now, true, &mut q.before);
        if !dates {
            return false;
        }
        let depth = field_text(&self.depth);
        let depth = crate::glib::strip(&depth);
        let levels: Option<i64> = if depth.is_empty() {
            Some(0)
        } else {
            std::str::from_utf8(depth).ok().and_then(|d| d.parse::<i64>().ok()).filter(|l| (1..=10000).contains(l))
        };
        let Some(levels) = levels else {
            self.show_error(
                Some(widget(&self.depth)),
                Some(tr("The depth is a number of levels: 1 for the folder's own entries").as_bytes().to_vec()),
            );
            return false;
        };
        q.max_depth = levels as i32;
        if let Some(content) = &q.content {
            if let Some(why) = text_search_check(content, &q.content_opts) {
                // TRANSLATORS: %s is the error of the regular expression
                self.show_error(
                    Some(widget(&self.content)),
                    Some(printf_s(&tr("Invalid regular expression: %s"), &why)),
                );
                return false;
            }
        }
        if let Some(why) = q.check() {
            // the sizes or the dates in the wrong order
            self.show_error(None, Some(why));
            return false;
        }
        true
    }
}

/// The folder typed, '~' expanded and canonical, None when empty
pub(crate) fn folder_path(app: App, f: &Form) -> Option<Vec<u8>> {
    let typed = field_text(&f.folder);
    let path = crate::glib::strip(&typed);
    if let Some(local) = crate::core::remote_path::parse(app, path) {
        // "machine:path": where it is seen here (None: outside the
        // machine's folder)
        return local;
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
fn set_entry_opt(e: &gtk4::Entry, text: &Option<String>) {
    set_entry(e, text.as_deref().map_or(b"", str::as_bytes));
}

/// A copy of text (stripped), None when empty
pub(crate) fn dup_nonempty(text: &[u8], strip: bool) -> Option<String> {
    let s = if strip { crate::glib::strip(text) } else { text };
    let s = crate::glib::until_nul(s);
    (!s.is_empty()).then(|| crate::glib::lossy(s))
}

impl Form {
    /// Fill the criteria widgets from s (without touching the folder)
    pub(crate) fn apply_form(&self, s: &SavedDeepSearch) {
        set_entry_opt(&self.name, &s.name);
        let family = s.family.filter(|&f| f != FileFamily::Other).map_or(0, |f| f as u32 + 1);
        self.family.set_selected(family);
        if s.family.is_some() {
            set_entry(&self.extensions, b"");
        } else {
            set_entry_opt(&self.extensions, &s.extensions);
        }
        set_entry_opt(&self.content, &s.content);
        self.options[OPT_CASE].set_active(s.content_opts.match_case);
        self.options[OPT_WORD].set_active(s.content_opts.whole_word);
        self.options[OPT_REGEX].set_active(s.content_opts.regex);
        self.options[OPT_FUZZY].set_active(!s.content_opts.regex && s.content_opts.fuzzy);
        self.kind.set_selected(s.kind as u32);
        set_entry_opt(&self.min_size, &s.min_size);
        set_entry_opt(&self.max_size, &s.max_size);
        set_entry_opt(&self.after, &s.after);
        set_entry_opt(&self.before, &s.before);
        set_entry_opt(&self.exclude, &s.exclude);
        set_entry_opt(&self.depth, &s.depth);
        self.hidden.set_active(s.hidden);
        self.one_fs.set_active(s.one_filesystem);
    }
}

/// The explorer's folder, when there is one
pub(crate) fn base_dir(app: App) -> Option<Vec<u8>> {
    crate::editor::editor_defs::app_base_dir(app)
}

pub(crate) fn sync_use_current(app: App, f: &Form) {
    let mut differs = false;
    if let Some(base) = base_dir(app).filter(|b| !b.is_empty()) {
        differs = folder_path(app, f) != Some(crate::glib::canonicalize_filename(&base, None));
    }
    f.use_current.set_visible(differs);
}

impl Form {
    /// Regex and letters in order exclude each other
    fn on_option_toggled(&self, button: &gtk4::ToggleButton) {
        if button.is_active() {
            if button == &self.options[OPT_REGEX] {
                self.options[OPT_FUZZY].set_active(false);
            } else if button == &self.options[OPT_FUZZY] {
                self.options[OPT_REGEX].set_active(false);
            }
        }
        self.options[OPT_WORD].set_sensitive(!self.option_on(OPT_FUZZY));
    }

    /// Extensions or a category, not both: a category empties and dims the
    /// extensions; a click in them (or typing) sets "Any category" back
    /// The category chosen, None for any
    pub(crate) fn family_chosen(&self) -> Option<FileFamily> {
        let row = self.family.selected() as usize;
        row.checked_sub(1).and_then(|i| FileFamily::ALL.get(i)).copied()
    }

    fn on_family_changed(&self) {
        if self.family.selected() > 0 {
            self.extensions.set_text("");
            self.extensions.add_css_class("ds-off");
        } else {
            self.extensions.remove_css_class("ds-off");
        }
    }

    fn clear_family(&self) {
        if self.family.selected() > 0 {
            self.family.set_selected(0);
        }
    }

    fn is_field(&self, w: Option<&gtk4::Widget>) -> bool {
        let Some(w) = w else { return false };
        self.fields().iter().any(|&e| w == widget(e) || w.is_ancestor(e))
    }
}

impl DeepSearchTab {
    pub(crate) fn on_page_key(&self, keyval: gdk::Key, state: gdk::ModifierType) -> Propagation {
        let f = &self.form;
        let mods =
            state & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK);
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
        if !mods.is_empty() || folder_suggest_is_open(widget(&f.folder)) {
            return Propagation::Proceed; // the suggestions' keys
        }
        if keyval == gdk::Key::F5 {
            self.start_search();
            return Propagation::Stop;
        }
        if keyval == gdk::Key::Escape && self.is_running() {
            self.stop_search();
            return Propagation::Stop;
        }
        // Down in a field: to the results
        let focus = self.page().and_then(|p| p.root()).and_then(|r| r.focus());
        if (keyval == gdk::Key::Down || keyval == gdk::Key::KP_Down)
            && f.is_field(focus.as_ref())
            && self.results().count() > 0
        {
            self.results().view().grab_focus();
            return Propagation::Stop;
        }
        Propagation::Proceed
    }
}

/// The tab of a handler, while it lives
fn with_tab(tab: &Weak<DeepSearchTab>, run: impl FnOnce(&DeepSearchTab)) {
    if let Some(dt) = tab.upgrade() {
        run(&dt);
    }
}

fn field_new(tab: &Weak<DeepSearchTab>, placeholder: &str, tooltip: &str, chars: i32) -> gtk4::Entry {
    let e = gtk4::Entry::new();
    e.set_placeholder_text(Some(placeholder));
    e.set_tooltip_text(Some(tooltip));
    // A small minimum: the form fits a narrow preview panel
    e.set_width_chars(if chars > 0 { chars } else { 6 });
    if chars <= 0 {
        e.set_hexpand(true);
    }
    let tab = tab.clone();
    e.connect_activate(move |_| with_tab(&tab, DeepSearchTab::start_search));
    e
}

/// A label of the form, its fields on its right (a box)
fn form_row(grid: &gtk4::Grid, row: i32, col: i32, label: &str, width: i32) -> gtk4::Box {
    let l = gtk4::Label::new(Some(label));
    l.set_xalign(1.0);
    l.add_css_class("ds-field");
    grid.attach(&l, col, row, 1, 1);
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bx.set_hexpand(true);
    grid.attach(&bx, col + 1, row, width, 1);
    bx
}

fn option_new(tab: &Weak<DeepSearchTab>, label: &str, tooltip: &str) -> gtk4::ToggleButton {
    let b = gtk4::ToggleButton::with_label(label);
    b.set_tooltip_text(Some(tooltip));
    b.set_focus_on_click(false);
    let tab = tab.clone();
    b.connect_toggled(move |b| with_tab(&tab, |dt| dt.form.on_option_toggled(b)));
    b
}

fn between_label(text: &str) -> gtk4::Label {
    let l = gtk4::Label::new(Some(text));
    l.add_css_class("ds-field");
    l
}

/// The folder searched, with its parent and the explorer's one (its button)
fn folder_row(app: App, grid: &gtk4::Grid, tab: &Weak<DeepSearchTab>) -> (gtk4::Entry, gtk4::Button) {
    let bx = form_row(grid, 0, 0, &tr("Folder"), 3);
    let folder = field_new(tab, &tr("Folder to search"), &tr("The folder searched, with everything below it"), 0);
    bx.append(&folder);
    folder_suggest_attach(widget(&folder));
    let parent = icon_button("pan-up", Some(&tr("Parent Folder")));
    let weak_folder = folder.downgrade();
    parent.connect_clicked(move |_| {
        if let Some(folder) = weak_folder.upgrade() {
            let path = field_text(&folder);
            let parent = crate::glib::dirname(crate::glib::strip(&path));
            set_entry(&folder, &parent);
        }
    });
    bx.append(&parent);
    let use_current = icon_button("folder", Some(&tr("Use the Explorer's Folder")));
    let weak_folder = folder.downgrade();
    use_current.connect_clicked(move |_| {
        if let (Some(folder), Some(base)) = (weak_folder.upgrade(), base_dir(app)) {
            set_entry(&folder, &base);
        }
    });
    bx.append(&use_current);
    let t = tab.clone();
    folder.connect_changed(move |_| with_tab(&t, |dt| sync_use_current(dt.app, &dt.form)));
    (folder, use_current)
}

/// The extensions, or a category of files instead
fn extensions_row(grid: &gtk4::Grid, tab: &Weak<DeepSearchTab>) -> (gtk4::Entry, gtk4::DropDown) {
    let bx = form_row(grid, 1, 2, &tr("Extensions"), 1);
    let extensions = field_new(tab, &tr("c, h, md"), &tr("Extensions separated by commas, any case"), 0);
    let press = gtk4::GestureClick::new();
    press.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let t = tab.clone();
    press.connect_pressed(move |_, _, _, _| with_tab(&t, |dt| dt.form.clear_family()));
    extensions.add_controller(press);
    let t = tab.clone();
    extensions.connect_changed(move |e| {
        if !e.text().is_empty() {
            with_tab(&t, |dt| dt.form.clear_family());
        }
    });
    bx.append(&extensions);
    // TRANSLATORS: between the extensions and the category of file
    bx.append(&between_label(&tr("or")));
    let any = tr("Any category");
    let mut families = vec![any];
    for f in FileFamily::ALL.into_iter().filter(|&f| f != FileFamily::Other) {
        families.push(f.name().to_string());
    }
    let family = gtk4::DropDown::from_strings(&families.iter().map(String::as_str).collect::<Vec<_>>());
    family.set_tooltip_text(Some(&tr("A category of files, from their extension, instead of extensions")));
    let t = tab.clone();
    family.connect_selected_notify(move |_| with_tab(&t, |dt| dt.form.on_family_changed()));
    bx.append(&family);
    (extensions, family)
}

/// The form, appended to page; its handlers reach the tab through tab
pub(crate) fn build_form(app: App, page: &gtk4::Box, tab: &Weak<DeepSearchTab>) -> Form {
    let grid = gtk4::Grid::new();
    grid.add_css_class("ds-form");
    grid.set_row_spacing(6);
    grid.set_column_spacing(8);

    let (folder, use_current) = folder_row(app, &grid, tab);

    let bx = form_row(&grid, 1, 0, &tr("Name"), 1);
    let name = field_new(
        tab,
        &tr("Part of the name, or *.jpg"),
        &tr("A part of the name, any case; with * or ? a pattern of the whole name (IMG_????.jpg)"),
        0,
    );
    bx.append(&name);
    let (extensions, family) = extensions_row(&grid, tab);

    let bx = form_row(&grid, 2, 0, &tr("Contains"), 1);
    let content =
        field_new(tab, &tr("Text in the file"), &tr("A text the file holds (files only; binary files are skipped)"), 0);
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
    let kind = gtk4::DropDown::from_strings(&[k0.as_str(), k1.as_str(), k2.as_str()]);
    kind.set_tooltip_text(Some(&tr("The kind of entries found (links count as files)")));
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
    let hidden = gtk4::CheckButton::with_label(&tr("Hidden entries"));
    hidden.set_tooltip_text(Some(&tr("Also the names starting with a dot")));
    bx.append(&hidden);
    let one_fs = gtk4::CheckButton::with_label(&tr("This filesystem only"));
    one_fs.set_tooltip_text(Some(&tr("Do not enter the other filesystems mounted below the folder")));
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
        folder,
        use_current,
        name,
        extensions,
        family,
        content,
        options,
        kind,
        min_size,
        max_size,
        after,
        before,
        exclude,
        depth,
        hidden,
        one_fs,
        error,
    }
}
