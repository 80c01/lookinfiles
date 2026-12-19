//! The Preferences dialog (chrome/preferences.rs): sections listed on
//! the left (Appearance, Editor, Window, Layouts, Clock, Code navigation,
//! Remote machines), Apply keeps every change, Cancel restores them all.
//! The values are kept in settings.ini (settings_store).

use crate::workspace::workspace::{workspace_set_preview_minimap, workspace_set_preview_tagbar};
use crate::chrome::themes::{
    themes_page_finish, themes_page_focus, themes_page_free, themes_page_handle, themes_page_new, themes_page_widget,
    ThemesPage,
};
use crate::chrome::topbar::{topbar_set_clock, topbar_set_timer, topbar_set_timer_expiry};
use crate::core::app_events::{app_emit, APP_EVENT_CHROME_CHANGED};
use crate::core::app_types::AppData;
use crate::core::settings_store::{settings_store_load, settings_store_path, settings_store_save, Settings};
use crate::core::ssh_session::{ssh_session_choose_libssh, ssh_session_has_libssh, ssh_session_transport};
use crate::editor::editor::{editor_open_file, editor_set_all_preview_paused};
use crate::editor::editor_tagbar::editor_tagbar_set_shown;
use crate::gettext::{tr, tr_static_cstr};
use crate::jupyter::ipynb_tab::ipynb_tab_set_tagbar_shown;
use crate::search::search::search_mode_changed;
use crate::widgets::color_column::color_column_set;
use crate::widgets::diff_gutter::diff_gutter_get_line_numbers;
use crate::widgets::dialog::{self as app_dialog, AppDialog};
use crate::widgets::minimap::minimap_set_enabled;
use gtk4 as gtk;
use gtk4::glib::{self, translate::from_glib_borrow};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, CStr};

type Gboolean = glib::ffi::gboolean;
const FALSE: Gboolean = 0;

use crate::core::app_types::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use crate::explorer::nav_keys::NAV_PREFIX_NONE;

// SettingsEditor, SettingsPanel, SettingsPlace, SettingsExpiry, SettingsSsh
use crate::core::settings_store::{SETTINGS_EDITOR_EMACS, SETTINGS_EDITOR_NOTEPAD, SETTINGS_EDITOR_VIM,
                                  SETTINGS_EXPIRY_COUNT_ON, SETTINGS_EXPIRY_RESTART, SETTINGS_EXPIRY_STOP,
                                  SETTINGS_MAX_COLUMN, SETTINGS_MAX_SIZE, SETTINGS_MAX_TIMER_MINUTES,
                                  SETTINGS_MIN_HEIGHT, SETTINGS_MIN_WIDTH, SETTINGS_PANEL_HIDE,
                                  SETTINGS_PANEL_KEEP, SETTINGS_PANEL_SHOW, SETTINGS_PLACE_BELOW,
                                  SETTINGS_PLACE_BESIDE, SETTINGS_PLACE_KEEP, SETTINGS_SSH_AUTO,
                                  SETTINGS_SSH_LIBSSH, SETTINGS_SSH_OPENSSH};
use crate::core::ssh_session::SSH_TRANSPORT_LIBSSH;

use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};

/// Responses of the page buttons other than the Appearance ones (themes.rs)
const RESPONSE_EDIT_LSP: c_int = 20;
const RESPONSE_CURRENT_SIZE: c_int = 21;

pub const PREFERENCES_APPEARANCE: &CStr = c"appearance";

/// Drop-down order of the SSH transports
const SSH_CHOICES: [c_int; 3] = [SETTINGS_SSH_AUTO, SETTINGS_SSH_LIBSSH, SETTINGS_SSH_OPENSSH];
/// Drop-down order of the panel rules of the Auto layout
const PANEL_CHOICES: [c_int; 3] = [SETTINGS_PANEL_KEEP, SETTINGS_PANEL_SHOW, SETTINGS_PANEL_HIDE];
/// Drop-down order of the terminal places of the Auto layout
const PLACE_CHOICES: [c_int; 3] = [SETTINGS_PLACE_KEEP, SETTINGS_PLACE_BELOW, SETTINGS_PLACE_BESIDE];
/// Drop-down order of the expiry actions of timer 1
const EXPIRIES: [c_int; 3] = [SETTINGS_EXPIRY_RESTART, SETTINGS_EXPIRY_STOP, SETTINGS_EXPIRY_COUNT_ON];
/// Drop-down order of the editor modes
const MODES: [c_int; 3] = [SETTINGS_EDITOR_NOTEPAD, SETTINGS_EDITOR_VIM, SETTINGS_EDITOR_EMACS];

thread_local! {
    /// Section shown by preferences_show(app, NULL)
    static LAST_SECTION: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The widgets of the dialog read when it is applied
struct Preferences {
    app: *mut AppData,
    dialog: AppDialog,
    stack: gtk::Stack,
    themes: *mut ThemesPage,
    mode: gtk::DropDown, // Notepad, Vim, Emacs
    line_numbers: gtk::CheckButton,
    wrap: gtk::CheckButton,
    update_preview: gtk::CheckButton,
    task_save_first: gtk::CheckButton,
    latex_on_save: gtk::CheckButton,
    tagbar: gtk::CheckButton,
    preview_tagbar: gtk::CheckButton,
    minimap: gtk::CheckButton,
    ruler: gtk::CheckButton,          // vertical line at a column
    ruler_column: gtk::SpinButton,
    width: gtk::SpinButton,
    height: gtk::SpinButton,
    welcome: gtk::CheckButton,       // the Welcome tab at every startup
    clock_shown: gtk::CheckButton,   // the top bar shows the time
    clock_format: gtk::DropDown,     // 24-hour, 12-hour
    clock_seconds: gtk::CheckButton,
    timers: gtk::CheckButton,        // the top bar has timers
    timer: gtk::SpinButton,          // minutes of the top bar timer
    timer_expiry: gtk::DropDown,     // EXPIRIES
    auto_terminal: gtk::DropDown,    // PANEL_CHOICES
    auto_preview: gtk::DropDown,
    auto_tagbar: gtk::DropDown,
    auto_place: gtk::DropDown,       // PLACE_CHOICES
    ssh: gtk::DropDown,              // SSH_CHOICES
}

/// A widget of the themes page, or None
fn widget_of(w: *mut gtk::ffi::GtkWidget) -> Option<gtk::Widget> {
    // SAFETY: NULL or a live widget (borrowed, then referenced: a floating
    // one is not sunk)
    (!w.is_null()).then(|| (*unsafe { from_glib_borrow::<_, gtk::Widget>(w) }).clone())
}

/// A translated string (tr_static_cstr()) as a &str
fn s(text: &'static CStr) -> &'static str {
    text.to_str().unwrap_or_default()
}

/// # Safety
/// None.
pub extern "C" fn preferences_editor_mode(editor: c_int) -> c_int {
    match editor {
        SETTINGS_EDITOR_VIM => EDITOR_MODE_VIM,
        SETTINGS_EDITOR_EMACS => EDITOR_MODE_EMACS,
        _ => EDITOR_MODE_NOTEPAD,
    }
}

fn settings_editor_of(mode: c_int) -> c_int {
    match mode {
        EDITOR_MODE_VIM => SETTINGS_EDITOR_VIM,
        EDITOR_MODE_EMACS | EDITOR_MODE_ORGMODE => SETTINGS_EDITOR_EMACS,
        _ => SETTINGS_EDITOR_NOTEPAD,
    }
}

/// The index of value in choices (0 if missing)
fn choice_index(choices: &[c_int; 3], value: c_int) -> c_uint {
    let mut selected = 0;
    for (i, &c) in choices.iter().enumerate() {
        if c == value {
            selected = i as c_uint;
        }
    }
    selected
}

/// The choice at the drop-down's selection (fallback past the end)
fn choice_selected(drop: &gtk::DropDown, choices: &[c_int; 3], fallback: c_int) -> c_int {
    choices.get(drop.selected() as usize).copied().unwrap_or(fallback)
}

pub extern "C" fn preferences_apply_ssh(ssh: c_int) {
    ssh_session_choose_libssh(match ssh {
        SETTINGS_SSH_LIBSSH => 1,
        SETTINGS_SSH_OPENSSH => 0,
        _ => -1,
    });
}

/// # Safety
/// `app` is an AppData, `settings` Settings.
pub unsafe extern "C" fn preferences_apply_startup(app: *mut AppData, settings: *const Settings) {
    std::ptr::copy_nonoverlapping(settings, &mut (*app).settings, 1);
    minimap_set_enabled((*settings).minimap);
}

// ---------------------------------------------------------------------------
// Pages
// ---------------------------------------------------------------------------

fn page_box() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 8);
    b.set_margin_top(14);
    b.set_margin_bottom(14);
    b.set_margin_start(16);
    b.set_margin_end(16);
    b
}

fn hint_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_wrap(true);
    label.set_max_width_chars(56);
    label.set_xalign(0.0);
    label.add_css_class("dim-label");
    label
}

fn response_button(dialog: &AppDialog, label: &str, response: c_int, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::with_mnemonic(label);
    button.set_tooltip_text(Some(tooltip));
    button.set_halign(gtk::Align::Start);
    let weak = dialog.downgrade();
    button.connect_clicked(move |_| {
        if let Some(d) = weak.upgrade() {
            d.response(response);
        }
    });
    button
}

/// A check button with a mnemonic, active, its tooltip (None: none)
fn check(label: &str, active: Gboolean, tooltip: Option<&str>) -> gtk::CheckButton {
    let b = gtk::CheckButton::with_mnemonic(label);
    b.set_active(active != FALSE);
    if let Some(t) = tooltip {
        b.set_tooltip_text(Some(t));
    }
    b
}

fn active(w: &gtk::CheckButton) -> Gboolean {
    w.is_active() as Gboolean
}

/// The editor page: (page, mode, the check buttons in order, ruler, its column)
#[allow(clippy::type_complexity)]
fn editor_page(app: &AppData) -> (gtk::Box, gtk::DropDown, [gtk::CheckButton; 8], gtk::CheckButton, gtk::SpinButton) {
    let b = page_box();
    let st = &app.settings;
    b.append(&hint_label(s(tr_static_cstr("For editor tabs opened from now on; the tabs already open keep theirs, except for the column line, the tagbar and the minimap. Org files always open in Org-mode."))));

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let label = gtk::Label::with_mnemonic(s(tr_static_cstr("_Mode")));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    let mode = gtk::DropDown::from_strings(&["Notepad", "Vim", "Emacs"]);
    label.set_mnemonic_widget(Some(&mode));
    mode.set_tooltip_text(Some(s(tr_static_cstr("Keys of new editor tabs, and of the explorer and preview (the global mode of the status bar; -e on the command line)"))));
    let current = settings_editor_of(app.default_editor_mode);
    for (i, &m) in MODES.iter().enumerate() {
        if m == current {
            mode.set_selected(i as c_uint);
        }
    }
    row.append(&label);
    row.append(&mode);
    b.append(&row);

    let checks = [
        check(s(tr_static_cstr("Show _line numbers")), st.line_numbers,
              Some(s(tr_static_cstr("A tab can still show or hide them from its right-click menu")))),
        check(s(tr_static_cstr("_Wrap long lines")), st.wrap,
              Some(s(tr_static_cstr("Long lines continue on the next line instead of scrolling sideways")))),
        check(s(tr_static_cstr("_Update the preview from the editor")), st.update_preview,
              Some(s(tr_static_cstr("Saving a file, selecting its tab or clicking into it shows it in the preview, in every tab, the tabs already open too (a tab: Update Preview in its right-click menu)")))),
        check(s(tr_static_cstr("Save the project's files _before a task (F7)")), st.task_save_first,
              Some(s(tr_static_cstr("F7 and Shift+F7 first save the edited tabs of files under the task's project, so that it builds what you see")))),
        check(s(tr_static_cstr("Compile LaTeX documents when sa_ved")), st.latex_on_save,
              Some(s(tr_static_cstr("Saving a .tex file compiles its main document, as F7 does, and shows its PDF in the preview; the errors go to the Build tab")))),
        check(s(tr_static_cstr("Show the _tagbar")), st.tagbar,
              Some(s(tr_static_cstr("Symbols of code files and headings of Markdown files beside the text, in every tab, the tabs already open too (Notepad: Ctrl+K Ctrl+O, Emacs: M-x imenu-list, Vim: :TagbarToggle)")))),
        check(s(tr_static_cstr("Show the tagbar in the _preview")), st.preview_tagbar,
              Some(s(tr_static_cstr("Headings of Markdown, HTML, Org, Word, OpenDocument and EPUB previews, PDF bookmarks, beside the text (in the preview: o or Ctrl+K Ctrl+O)")))),
        check(s(tr_static_cstr("Show the mi_nimap")), st.minimap,
              Some(s(tr_static_cstr("Overview of a long text beside it, in every editor tab, the tabs already open too, in the preview and in Help (hidden: the scrollbar)")))),
    ];
    for c in &checks {
        b.append(c);
    }

    // Vim's colorcolumn: the line at the left edge of that column
    let ruler_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let ruler = check(s(tr_static_cstr("Show a vertical line at _column")), (st.color_column > 0) as Gboolean,
                      Some(s(tr_static_cstr("A line before this column in every editor tab, the tabs already open too, and in code previews (Vim: :set colorcolumn=81)"))));
    ruler.set_hexpand(true);
    let ruler_column = gtk::SpinButton::with_range(1.0, SETTINGS_MAX_COLUMN as f64, 1.0);
    ruler_column.set_value(if st.color_column > 0 { st.color_column } else { 81 } as f64);
    ruler_column.set_tooltip_text(Some(s(tr_static_cstr("81: the line follows the 80th character"))));
    ruler.bind_property("active", &ruler_column, "sensitive").sync_create().build();
    ruler_row.append(&ruler);
    ruler_row.append(&ruler_column);
    b.append(&ruler_row);
    (b, mode, checks, ruler, ruler_column)
}

/// The column line of the code preview and of every editor tab, in every
/// workspace (the preview shows line numbers for code only)
unsafe fn apply_color_column(app: *mut AppData) {
    let column = (*app).settings.color_column;
    if !(*app).text_view.is_null() && diff_gutter_get_line_numbers((*app).text_view) != FALSE {
        color_column_set((*app).text_view, column);
    }
    let set_all = |mut l: *mut glib::ffi::GList| {
        while !l.is_null() {
            let tab = (*l).data.cast::<crate::core::app_types::EditorTab>();
            color_column_set((*tab).view, column);
            l = (*l).next;
        }
    };
    set_all((*app).editors);
    for i in 0..(*app).num_workspaces {
        if i == (*app).current_ws {
            continue;
        }
        set_all((*app).workspaces[i as usize].editors);
    }
}

fn size_spin(min: c_int, value: c_int) -> gtk::SpinButton {
    let spin = gtk::SpinButton::with_range(min as f64, SETTINGS_MAX_SIZE as f64, 10.0);
    spin.set_value(value as f64);
    spin
}

fn grid_new() -> gtk::Grid {
    let grid = gtk::Grid::new();
    grid.set_row_spacing(6);
    grid.set_column_spacing(8);
    grid
}

fn mnemonic_label(text: &str, widget: &impl IsA<gtk::Widget>) -> gtk::Label {
    let label = gtk::Label::with_mnemonic(text);
    label.set_mnemonic_widget(Some(widget));
    label.set_xalign(0.0);
    label
}

/// The window page: (page, width, height, welcome)
fn window_page(dialog: &AppDialog, st: &Settings) -> (gtk::Box, gtk::SpinButton, gtk::SpinButton, gtk::CheckButton) {
    let b = page_box();
    b.append(&hint_label(s(tr_static_cstr("Size of the window at the next launch, in pixels (--size on the command line wins)."))));
    let grid = grid_new();
    let width = size_spin(SETTINGS_MIN_WIDTH, st.width);
    let height = size_spin(SETTINGS_MIN_HEIGHT, st.height);
    let wl = mnemonic_label(s(tr_static_cstr("Wi_dth")), &width);
    let hl = mnemonic_label(s(tr_static_cstr("_Height")), &height);
    grid.attach(&wl, 0, 0, 1, 1);
    grid.attach(&width, 1, 0, 1, 1);
    grid.attach(&hl, 0, 1, 1, 1);
    grid.attach(&height, 1, 1, 1, 1);
    b.append(&grid);
    b.append(&response_button(dialog, s(tr_static_cstr("Use the _current size")), RESPONSE_CURRENT_SIZE,
                              s(tr_static_cstr("Fill in the size the window has now"))));
    let welcome = check(s(tr_static_cstr("Show the _Welcome tab at startup")), st.welcome,
                        Some(s(tr_static_cstr("The tab of the first launch: where to choose the theme and the editor keys, and the essential shortcuts"))));
    welcome.set_margin_top(8);
    b.append(&welcome);
    (b, width, height, welcome)
}

/// A labelled drop-down of names, at row of grid, selecting selected
fn grid_choice(grid: &gtk::Grid, row: c_int, label_text: &str, tooltip: &str, names: &[&str], selected: c_uint)
               -> gtk::DropDown {
    let drop = gtk::DropDown::from_strings(names);
    drop.set_selected(selected);
    drop.set_tooltip_text(Some(tooltip));
    let label = mnemonic_label(label_text, &drop);
    grid.attach(&label, 0, row, 1, 1);
    grid.attach(&drop, 1, row, 1, 1);
    drop
}

fn remote_page(st: &Settings) -> (gtk::Box, gtk::DropDown) {
    let b = page_box();
    b.append(&hint_label(s(tr_static_cstr("How LookinFiles connects to remote machines. A change takes effect at the next launch."))));
    let grid = grid_new();
    let names = [s(tr_static_cstr("Automatic (libssh on Windows, the ssh program elsewhere)")), s(tr_static_cstr("Built-in libssh")),
                 s(tr_static_cstr("The ssh program (OpenSSH)"))];
    let ssh = grid_choice(&grid, 0, s(tr_static_cstr("SSH _connection")),
                          s(tr_static_cstr("Built-in libssh: one connection per machine for files, commands, notebooks, language servers and terminals, one password. The ssh program: OpenSSH, with one shared connection where it can multiplex (not on Windows).")),
                          &names, choice_index(&SSH_CHOICES, st.ssh));
    if let Some(label) = grid.child_at(0, 0) {
        label.set_hexpand(true);
    }
    b.append(&grid);
    let env = glib::getenv("LOOKINFILES_SSH_LIBSSH");
    if !ssh_session_has_libssh() {
        ssh.set_sensitive(false);
        b.append(&hint_label(s(tr_static_cstr("This build has no libssh: the ssh program is used."))));
    } else if env.is_some_and(|e| !e.is_empty()) {
        b.append(&hint_label(s(tr_static_cstr("LOOKINFILES_SSH_LIBSSH is set: it wins over this choice."))));
    }
    let libssh = ssh_session_transport() == SSH_TRANSPORT_LIBSSH;
    let transport = if libssh { s(tr_static_cstr("built-in libssh")) } else { s(tr_static_cstr("the ssh program")) };
    let now = tr("In use now: %s").to_string_lossy().replacen("%s", transport, 1);
    b.append(&hint_label(&now));
    (b, ssh)
}

/// The clock page: (page, clock shown, format, seconds, timers, timer 1, its expiry)
#[allow(clippy::type_complexity)]
fn clock_page(st: &Settings) -> (gtk::Box, gtk::CheckButton, gtk::DropDown, gtk::CheckButton, gtk::CheckButton,
                                 gtk::SpinButton, gtk::DropDown) {
    let b = page_box();
    b.append(&hint_label(s(tr_static_cstr("Click the clock or a timer to set up three timers; right-click a timer to pause it. A timer's last minute is shown in reverse colours and its last ten seconds blink."))));
    let clock_shown = check(s(tr_static_cstr("Sho_w the time")), st.clock_shown,
                            Some(s(tr_static_cstr("When hidden, an icon opens the timers while none runs (if the timers are shown)"))));
    b.append(&clock_shown);

    let grid = grid_new();
    let formats = [s(tr_static_cstr("24-hour (14:05)")), s(tr_static_cstr("12-hour (2:05 PM)"))];
    let clock_format = grid_choice(&grid, 0, s(tr_static_cstr("Time _format")), s(tr_static_cstr("How the top bar shows the time")),
                                   &formats, if st.clock_12h != FALSE { 1 } else { 0 });
    if let Some(label) = grid.child_at(0, 0) {
        label.set_hexpand(true);
    }
    b.append(&grid);
    let clock_seconds = check(s(tr_static_cstr("Show the _seconds")), st.clock_seconds, None);
    b.append(&clock_seconds);
    // The format and the seconds only matter while the time shows
    let on_clock_shown = glib::clone!(#[weak] clock_format, #[weak] clock_seconds, move |c: &gtk::CheckButton| {
        clock_format.set_sensitive(c.is_active());
        clock_seconds.set_sensitive(c.is_active());
    });
    on_clock_shown(&clock_shown);
    clock_shown.connect_toggled(on_clock_shown);

    let timers = check(s(tr_static_cstr("Show the ti_mers")), st.timers_shown,
                       Some(s(tr_static_cstr("When off, the top bar shows no timer and a click on the clock does nothing"))));
    timers.set_margin_top(12);
    b.append(&timers);

    let timer_grid = grid_new();
    let label = gtk::Label::with_mnemonic(s(tr_static_cstr("_Timer 1 duration at launch (minutes)")));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    let timer = gtk::SpinButton::with_range(0.0, SETTINGS_MAX_TIMER_MINUTES as f64, 5.0);
    timer.set_value(st.timer_minutes as f64);
    timer.set_tooltip_text(Some(s(tr_static_cstr("0: no timer. Applying a new duration restarts the timer"))));
    label.set_mnemonic_widget(Some(&timer));
    timer_grid.attach(&label, 0, 0, 1, 1);
    timer_grid.attach(&timer, 1, 0, 1, 1);
    let expiries = [s(tr_static_cstr("Restart")), s(tr_static_cstr("Stop at 0:00")), s(tr_static_cstr("Count on below 0:00"))];
    let timer_expiry = grid_choice(&timer_grid, 1, s(tr_static_cstr("When timer 1 _expires")),
                                   s(tr_static_cstr("Restart at once, stay at 0:00 or count on below 0:00 (-0:01, -0:02…)")),
                                   &expiries, choice_index(&EXPIRIES, st.timer_expiry));
    b.append(&timer_grid);
    // Timer 1 only matters while the top bar has timers
    let on_timers = glib::clone!(#[weak] timer_grid, move |c: &gtk::CheckButton| {
        timer_grid.set_sensitive(c.is_active());
    });
    on_timers(&timers);
    timers.connect_toggled(on_timers);
    (b, clock_shown, clock_format, clock_seconds, timers, timer, timer_expiry)
}

/// A drop-down choosing what the Auto layout does with a panel
fn panel_choice(grid: &gtk::Grid, row: c_int, label_text: &str, tooltip: &str, value: c_int) -> gtk::DropDown {
    let names = [s(tr_static_cstr("As it is")), s(tr_static_cstr("Shown")), s(tr_static_cstr("Hidden"))];
    grid_choice(grid, row, label_text, tooltip, &names, choice_index(&PANEL_CHOICES, value))
}

/// The layouts page: (page, terminal, preview, place, tagbar)
fn layouts_page(st: &Settings) -> (gtk::Box, gtk::DropDown, gtk::DropDown, gtk::DropDown, gtk::DropDown) {
    let b = page_box();
    b.append(&hint_label(s(tr_static_cstr("The Auto layout (Alt+L) puts the open files in a grid in the editor panel; it can also show or hide the terminal, the preview and the tagbar, and place the terminal."))));
    let grid = grid_new();
    let auto_terminal = panel_choice(&grid, 0, s(tr_static_cstr("_Terminal")), s(tr_static_cstr("Terminal panel with the Auto layout")),
                                     st.auto_terminal);
    let auto_preview = panel_choice(&grid, 1, s(tr_static_cstr("_Preview")), s(tr_static_cstr("Preview panel with the Auto layout")),
                                    st.auto_preview);
    let places = [s(tr_static_cstr("Where it is")), s(tr_static_cstr("Below")), s(tr_static_cstr("On the right"))];
    let auto_place = grid_choice(&grid, 2, s(tr_static_cstr("Terminal p_lace")),
                                 s(tr_static_cstr("Terminal below the preview and the editor panel, or on their right, with the Auto layout (as Ctrl+Shift+L does)")),
                                 &places, choice_index(&PLACE_CHOICES, st.auto_terminal_place));
    let auto_tagbar = panel_choice(&grid, 3, s(tr_static_cstr("Tag_bar")),
                                   s(tr_static_cstr("Tagbar of code and Markdown editor tabs with the Auto layout")),
                                   st.auto_tagbar);
    b.append(&grid);
    (b, auto_terminal, auto_preview, auto_place, auto_tagbar)
}

fn lsp_ini_path() -> std::path::PathBuf {
    crate::core::app_paths::app_config_path().join("lsp.ini")
}

fn code_page(dialog: &AppDialog) -> gtk::Box {
    let b = page_box();
    let path = lsp_ini_path();
    let text = tr("Code navigation starts the language server installed for the file's language (clangd, pylsp, gopls, rust-analyzer...). %s replaces a server's command or turns it off; it is read at the next launch.")
        .to_string_lossy()
        .replacen("%s", &path.to_string_lossy(), 1);
    b.append(&hint_label(&text));
    b.append(&response_button(dialog, s(tr_static_cstr("Edit _lsp.ini")), RESPONSE_EDIT_LSP,
                              s(tr_static_cstr("Open lsp.ini in an editor tab (created with an example if missing)"))));
    b
}

// ---------------------------------------------------------------------------
// Dialog
// ---------------------------------------------------------------------------

/// lsp.ini, created with a commented example when missing
fn ensure_lsp_ini() -> std::path::PathBuf {
    let path = lsp_ini_path();
    if !path.exists() {
        const EXAMPLE: &str = "# Language server commands (see docs/configuration.md).\n\
# Keys are languages: c, cpp, python, javascript, go, rust...\n\
# A command replaces the default one, \"none\" turns the server off.\n\
[servers]\n\
# c=clangd --background-index\n\
# python=pyright-langserver --stdio\n\
# rust=none\n";
        if let Some(dir) = path.parent() {
            let mut builder = std::fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            let _ = builder.create(dir);
        }
        if let Err(e) = glib::file_set_contents(&path, EXAMPLE.as_bytes()) {
            eprint!("[ lsp.ini not created: {} ]\n", e.message());
        }
    }
    path
}

/// The global mode and the mode of new editor tabs become mode
unsafe fn apply_editor_mode(app: *mut AppData, mode: c_int) {
    if mode == (*app).default_editor_mode {
        return;
    }
    // Same as picking the global mode in the top bar
    (*app).default_editor_mode = mode;
    (*app).nav_prefix = NAV_PREFIX_NONE;
    (*app).nav_recenter_step = 0;
    search_mode_changed(app);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

/// Save the choices and apply those that apply at once
fn save_settings(p: &Preferences) {
    let path = settings_store_path();
    let mut s = settings_store_load(&path);
    s.editor = choice_selected(&p.mode, &MODES, MODES[0]);
    s.line_numbers = active(&p.line_numbers);
    s.wrap = active(&p.wrap);
    s.update_preview = active(&p.update_preview);
    s.task_save_first = active(&p.task_save_first);
    s.latex_on_save = active(&p.latex_on_save);
    s.tagbar = active(&p.tagbar);
    s.preview_tagbar = active(&p.preview_tagbar);
    s.minimap = active(&p.minimap);
    s.color_column = if p.ruler.is_active() { p.ruler_column.value_as_int() } else { 0 };
    s.width = p.width.value_as_int();
    s.height = p.height.value_as_int();
    s.welcome = active(&p.welcome);
    s.timer_minutes = p.timer.value_as_int();
    s.timer_expiry = choice_selected(&p.timer_expiry, &EXPIRIES, SETTINGS_EXPIRY_RESTART);
    s.clock_shown = active(&p.clock_shown);
    s.clock_12h = (p.clock_format.selected() == 1) as Gboolean;
    s.clock_seconds = active(&p.clock_seconds);
    s.timers_shown = active(&p.timers);
    s.auto_terminal = choice_selected(&p.auto_terminal, &PANEL_CHOICES, SETTINGS_PANEL_KEEP);
    s.auto_preview = choice_selected(&p.auto_preview, &PANEL_CHOICES, SETTINGS_PANEL_KEEP);
    s.auto_tagbar = choice_selected(&p.auto_tagbar, &PANEL_CHOICES, SETTINGS_PANEL_KEEP);
    s.auto_terminal_place = choice_selected(&p.auto_place, &PLACE_CHOICES, SETTINGS_PLACE_KEEP);
    // Read at the next launch: the machines connected now keep their transport
    s.ssh = choice_selected(&p.ssh, &SSH_CHOICES, SETTINGS_SSH_AUTO);
    if let Err(e) = settings_store_save(&path, &s) {
        eprint!("[ Preferences not saved: {} ]\n", e.message());
    }

    let app = p.app;
    // SAFETY: the application; the calls below take it and its widgets
    unsafe {
        let old = &(*app).settings;
        if s.tagbar != old.tagbar {
            editor_tagbar_set_shown(app, s.tagbar); // every tab: only when changed
            ipynb_tab_set_tagbar_shown(app, s.tagbar);
        }
        if s.update_preview != old.update_preview {
            editor_set_all_preview_paused(app, (s.update_preview == FALSE) as Gboolean); // every tab: only when changed
        }
        if s.preview_tagbar != old.preview_tagbar {
            workspace_set_preview_tagbar(app, s.preview_tagbar); // every workspace: only when changed
        }
        if s.minimap != old.minimap {
            minimap_set_enabled(s.minimap); // every tab: only when changed
            workspace_set_preview_minimap(app, s.minimap);
        }
        if s.timer_expiry != old.timer_expiry {
            topbar_set_timer_expiry(app, s.timer_expiry); // before a restart, which keeps it
        }
        if s.timer_minutes != old.timer_minutes {
            topbar_set_timer(app, s.timer_minutes); // restarts it: only when changed
        }
        if s.clock_shown != old.clock_shown || s.clock_12h != old.clock_12h || s.clock_seconds != old.clock_seconds
            || s.timers_shown != old.timers_shown
        {
            topbar_set_clock(app, &s);
        }
        let column_changed = s.color_column != old.color_column;
        let editor = s.editor;
        (*app).settings = s;
        if column_changed {
            apply_color_column(app);
        }
        apply_editor_mode(app, preferences_editor_mode(editor));
    }
}

fn remember_section(p: &Preferences) {
    if let Some(name) = p.stack.visible_child_name() {
        LAST_SECTION.with(|l| l.replace(Some(name.to_string())));
    }
}

/// Widget to focus on the visible page
fn page_focus(p: &Preferences) -> Option<gtk::Widget> {
    let name = p.stack.visible_child_name()?;
    match name.as_str() {
        // SAFETY: the themes page of this dialog
        "appearance" => widget_of(unsafe { themes_page_focus(p.themes) }),
        "editor" => Some(p.mode.clone().upcast()),
        "window" => Some(p.width.clone().upcast()),
        "layouts" => Some(p.auto_terminal.clone().upcast()),
        "clock" => Some(p.clock_shown.clone().upcast()),
        "remote" => Some(p.ssh.clone().upcast()),
        _ => None,
    }
}

/// Show the dialog (section: the page shown, None: the last one) and wait
/// for its answer
pub fn show(app: *mut AppData, section: Option<&str>) {
    // SAFETY: NULL or the application
    let Some(a) = (unsafe { app.as_ref() }) else { return };
    if a.window.is_null() {
        return;
    }
    // SAFETY: the main window, alive (borrowed, then referenced)
    let window: gtk::Window = (*unsafe { from_glib_borrow::<_, gtk::Window>(a.window.cast()) }).clone();
    if app_dialog::is_open(&window) {
        return;
    }
    let dialog = AppDialog::new(Some(s(tr_static_cstr("Preferences"))), Some(&window));
    dialog.add_button(s(tr_static_cstr("_Cancel")), APP_RESPONSE_CANCEL);
    dialog.add_button(s(tr_static_cstr("_Apply")), APP_RESPONSE_OK);
    dialog.set_default_response(APP_RESPONSE_OK);
    dialog.set_width(680);

    let st = settings_store_load(&settings_store_path());

    let stack = gtk::Stack::new();
    stack.set_hexpand(true);
    // SAFETY: the application and this dialog (an AppDialog)
    let themes = unsafe { themes_page_new(app, dialog.as_ptr().cast()) };
    let appearance = page_box();
    // SAFETY: the page just made
    if let Some(w) = widget_of(unsafe { themes_page_widget(themes) }) {
        appearance.append(&w);
    }
    stack.add_titled(&appearance, Some(s(PREFERENCES_APPEARANCE)), s(tr_static_cstr("Appearance")));
    let (editor, mode, checks, ruler, ruler_column) = editor_page(a);
    stack.add_titled(&editor, Some("editor"), s(tr_static_cstr("Editor")));
    let (window_box, width, height, welcome) = window_page(&dialog, &st);
    stack.add_titled(&window_box, Some("window"), s(tr_static_cstr("Window")));
    let (layouts, auto_terminal, auto_preview, auto_place, auto_tagbar) = layouts_page(&st);
    stack.add_titled(&layouts, Some("layouts"), s(tr_static_cstr("Layouts")));
    let (clock, clock_shown, clock_format, clock_seconds, timers, timer, timer_expiry) = clock_page(&st);
    stack.add_titled(&clock, Some("clock"), s(tr_static_cstr("Clock")));
    stack.add_titled(&code_page(&dialog), Some("code"), s(tr_static_cstr("Code navigation")));
    let (remote, ssh) = remote_page(&st);
    stack.add_titled(&remote, Some("remote"), s(tr_static_cstr("Remote machines")));
    let shown = section.map(str::to_string).or_else(|| LAST_SECTION.with(|l| l.borrow().clone()));
    if let Some(name) = shown.filter(|n| stack.child_by_name(n).is_some()) {
        stack.set_visible_child_name(&name);
    }

    let sidebar = gtk::StackSidebar::new();
    sidebar.set_stack(&stack);
    sidebar.set_widget_name("preferences-sections");
    let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    body.set_widget_name("preferences-body");
    body.append(&sidebar);
    body.append(&stack);
    dialog.content_area().append(&body);

    let [line_numbers, wrap, update_preview, task_save_first, latex_on_save, tagbar, preview_tagbar, minimap] = checks;
    let p = Preferences {
        app, dialog, stack, themes, mode, line_numbers, wrap, update_preview, task_save_first, latex_on_save,
        tagbar, preview_tagbar, minimap, ruler, ruler_column, width, height, welcome, clock_shown, clock_format,
        clock_seconds, timers, timer, timer_expiry, auto_terminal, auto_preview, auto_tagbar, auto_place, ssh,
    };

    let keep;
    let mut lsp_to_edit = None;
    loop {
        let resp = p.dialog.run(page_focus(&p).as_ref());
        let mut close = FALSE;
        // SAFETY: the themes page of this dialog
        if unsafe { themes_page_handle(p.themes, resp, &mut close) } != FALSE {
            if close != FALSE {
                keep = true;
                break;
            }
        } else if resp == RESPONSE_CURRENT_SIZE {
            p.width.set_value(window.width() as f64);
            p.height.set_value(window.height() as f64);
        } else if resp == RESPONSE_EDIT_LSP {
            lsp_to_edit = Some(ensure_lsp_ini());
            keep = true;
            break;
        } else {
            keep = resp == APP_RESPONSE_OK;
            break;
        }
    }
    remember_section(&p);
    // SAFETY: the themes page of this dialog
    unsafe { themes_page_finish(p.themes, keep as Gboolean) };
    if keep {
        save_settings(&p);
    }
    p.dialog.destroy();
    // SAFETY: the themes page, not used after
    unsafe { themes_page_free(p.themes) };
    if let Some(path) = lsp_to_edit {
        let full = crate::glib::cstring(crate::glib::path_bytes(&path).as_ref());
        // SAFETY: the application; C strings
        unsafe { editor_open_file(app, c"lsp.ini".as_ptr(), full.as_ptr()) };
    }
}

/// # Safety
/// `app` is NULL or an AppData with a window; `section` NULL or a string.
pub unsafe extern "C" fn preferences_show(app: *mut AppData, section: *const c_char) {
    crate::gtk_glue::adopt();
    let section = (!section.is_null()).then(|| CStr::from_ptr(section).to_string_lossy().into_owned());
    show(app, section.as_deref());
}
