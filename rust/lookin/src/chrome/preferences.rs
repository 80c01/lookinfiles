//! The Preferences dialog (src/chrome/preferences.h): sections listed on
//! the left (Appearance, Editor, Window, Layouts, Clock, Code navigation,
//! Remote machines), Apply keeps every change, Cancel restores them all.
//! The values are kept in settings.ini (settings_store).
//!
//! Written on the C API of GTK, as the C was.

use crate::workspace::workspace::{workspace_set_preview_minimap, workspace_set_preview_tagbar};
use crate::chrome::themes::{
    themes_page_finish, themes_page_focus, themes_page_free, themes_page_handle, themes_page_new, themes_page_widget,
    ThemesPage,
};
use crate::chrome::topbar::{topbar_set_clock, topbar_set_timer, topbar_set_timer_expiry};
use crate::core::app_events::{app_emit, APP_EVENT_CHROME_CHANGED};
use crate::core::app_paths::app_config_dir;
use crate::core::app_types::AppData;
use crate::core::settings_store::{settings_store_load, settings_store_path, settings_store_save, Settings};
use crate::core::ssh_session::{ssh_session_choose_libssh, ssh_session_has_libssh, ssh_session_transport};
use crate::editor::editor::{editor_open_file, editor_set_all_preview_paused};
use crate::editor::editor_tagbar::editor_tagbar_set_shown;
use crate::gettext::{tr, tr_static};
use crate::jupyter::ipynb_tab::ipynb_tab_set_tagbar_shown;
use crate::search::search::search_mode_changed;
use crate::widgets::color_column::color_column_set;
use crate::widgets::diff_gutter::diff_gutter_get_line_numbers;
use crate::widgets::dialog::{
    app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area, app_dialog_is_open, app_dialog_new_empty,
    app_dialog_response, app_dialog_run, app_dialog_set_default_response, app_dialog_set_width,
};
use crate::widgets::minimap::minimap_set_enabled;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const EDITOR_MODE_NOTEPAD: c_int = 0;
const EDITOR_MODE_VIM: c_int = 1;
const EDITOR_MODE_EMACS: c_int = 2;
const EDITOR_MODE_ORGMODE: c_int = 3;
const NAV_PREFIX_NONE: c_int = 0;

// SettingsEditor, SettingsPanel, SettingsPlace, SettingsExpiry, SettingsSsh
const SETTINGS_EDITOR_NOTEPAD: c_int = 0;
const SETTINGS_EDITOR_VIM: c_int = 1;
const SETTINGS_EDITOR_EMACS: c_int = 2;
const SETTINGS_PANEL_KEEP: c_int = 0;
const SETTINGS_PANEL_SHOW: c_int = 1;
const SETTINGS_PANEL_HIDE: c_int = 2;
const SETTINGS_PLACE_KEEP: c_int = 0;
const SETTINGS_PLACE_BELOW: c_int = 1;
const SETTINGS_PLACE_BESIDE: c_int = 2;
const SETTINGS_EXPIRY_RESTART: c_int = 0;
const SETTINGS_EXPIRY_STOP: c_int = 1;
const SETTINGS_EXPIRY_COUNT_ON: c_int = 2;
const SETTINGS_SSH_AUTO: c_int = 0;
const SETTINGS_SSH_LIBSSH: c_int = 1;
const SETTINGS_SSH_OPENSSH: c_int = 2;
const SETTINGS_MIN_WIDTH: c_int = 400;
const SETTINGS_MIN_HEIGHT: c_int = 300;
const SETTINGS_MAX_SIZE: c_int = 16384;
const SETTINGS_MAX_COLUMN: c_int = 1000;
const SETTINGS_MAX_TIMER_MINUTES: c_int = 1440;
const SSH_TRANSPORT_LIBSSH: c_int = 2;

const APP_RESPONSE_OK: c_int = -5;
const APP_RESPONSE_CANCEL: c_int = -6;

/// Responses of the page buttons other than the Appearance ones (themes.h)
const RESPONSE_EDIT_LSP: c_int = 20;
const RESPONSE_CURRENT_SIZE: c_int = 21;

const PREFERENCES_APPEARANCE: &CStr = c"appearance";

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
    static LAST_SECTION: Cell<*mut c_char> = const { Cell::new(null_mut()) };
}

struct Preferences {
    app: *mut AppData,
    dialog: *mut c_void,
    stack: *mut gtk::GtkStack,
    themes: *mut ThemesPage,
    mode: *mut Widget, // GtkDropDown: Notepad, Vim, Emacs
    line_numbers: *mut Widget,
    wrap: *mut Widget,
    update_preview: *mut Widget,
    task_save_first: *mut Widget,
    latex_on_save: *mut Widget,
    tagbar: *mut Widget,
    preview_tagbar: *mut Widget,
    minimap: *mut Widget,
    ruler: *mut Widget,        // GtkCheckButton: vertical line at a column
    ruler_column: *mut Widget, // GtkSpinButton
    width: *mut Widget,
    height: *mut Widget,
    welcome: *mut Widget,       // the Welcome tab at every startup
    clock_shown: *mut Widget,   // the top bar shows the time
    clock_format: *mut Widget,  // GtkDropDown: 24-hour, 12-hour
    clock_seconds: *mut Widget,
    timers: *mut Widget,        // the top bar has timers
    timer: *mut Widget,         // GtkSpinButton: minutes of the top bar timer
    timer_expiry: *mut Widget,  // GtkDropDown (EXPIRIES)
    auto_terminal: *mut Widget, // GtkDropDown (PANEL_CHOICES)
    auto_preview: *mut Widget,
    auto_tagbar: *mut Widget,
    auto_place: *mut Widget, // GtkDropDown (PLACE_CHOICES)
    ssh: *mut Widget,        // GtkDropDown (SSH_CHOICES)
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) -> c_ulong {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0)
}

unsafe fn append(b: *mut Widget, child: *mut Widget) {
    gtk::gtk_box_append(b.cast(), child);
}

/// # Safety
/// None.
#[no_mangle]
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
unsafe fn choice_selected(drop: *mut Widget, choices: &[c_int; 3], fallback: c_int) -> c_int {
    let i = gtk::gtk_drop_down_get_selected(drop.cast()) as usize;
    if i < choices.len() {
        choices[i]
    } else {
        fallback
    }
}

#[no_mangle]
pub extern "C" fn preferences_apply_ssh(ssh: c_int) {
    ssh_session_choose_libssh(match ssh {
        SETTINGS_SSH_LIBSSH => 1,
        SETTINGS_SSH_OPENSSH => 0,
        _ => -1,
    });
}

/// # Safety
/// `app` is an AppData, `settings` Settings.
#[no_mangle]
pub unsafe extern "C" fn preferences_apply_startup(app: *mut AppData, settings: *const Settings) {
    std::ptr::copy_nonoverlapping(settings, &mut (*app).settings, 1);
    minimap_set_enabled((*settings).minimap);
}

// ---------------------------------------------------------------------------
// Pages
// ---------------------------------------------------------------------------

unsafe fn page_box() -> *mut Widget {
    let b = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 8);
    gtk::gtk_widget_set_margin_top(b, 14);
    gtk::gtk_widget_set_margin_bottom(b, 14);
    gtk::gtk_widget_set_margin_start(b, 16);
    gtk::gtk_widget_set_margin_end(b, 16);
    b
}

unsafe fn hint_label(text: *const c_char) -> *mut Widget {
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_wrap(label.cast(), TRUE);
    gtk::gtk_label_set_max_width_chars(label.cast(), 56);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_add_css_class(label, c"dim-label".as_ptr());
    label
}

unsafe extern "C" fn on_page_button_clicked(button: *mut gtk::GtkButton, data: glib::gpointer) {
    let response = gobject::g_object_get_data(button.cast(), c"response".as_ptr()) as isize as c_int;
    app_dialog_response(data, response);
}

unsafe fn response_button(p: *mut Preferences, label: *const c_char, response: c_int, tooltip: *const c_char)
                          -> *mut Widget {
    let button = gtk::gtk_button_new_with_mnemonic(label);
    gtk::gtk_widget_set_tooltip_text(button, tooltip);
    gtk::gtk_widget_set_halign(button, gtk::GTK_ALIGN_START);
    gobject::g_object_set_data(button.cast(), c"response".as_ptr(), response as isize as glib::gpointer);
    connect(button.cast(), c"clicked", on_page_button_clicked as *const (), (*p).dialog);
    button
}

/// A check button with a mnemonic, active, its tooltip (NULL: none)
unsafe fn check(label: *const c_char, active: Gboolean, tooltip: *const c_char) -> *mut Widget {
    let b = gtk::gtk_check_button_new_with_mnemonic(label);
    gtk::gtk_check_button_set_active(b.cast(), active);
    if !tooltip.is_null() {
        gtk::gtk_widget_set_tooltip_text(b, tooltip);
    }
    b
}

unsafe fn active(w: *mut Widget) -> Gboolean {
    gtk::gtk_check_button_get_active(w.cast())
}

unsafe fn spin_value(w: *mut Widget) -> c_int {
    gtk::gtk_spin_button_get_value_as_int(w.cast())
}

unsafe fn editor_page(p: *mut Preferences) -> *mut Widget {
    let b = page_box();
    let s = &(*(*p).app).settings;
    append(b, hint_label(tr_static("For editor tabs opened from now on; the tabs already open keep theirs, except \
                                    for the column line, the tagbar and the minimap. Org files always open in \
                                    Org-mode.")));

    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    let label = gtk::gtk_label_new_with_mnemonic(tr_static("_Mode"));
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(label, TRUE);
    let names: [*const c_char; 4] = [c"Notepad".as_ptr(), c"Vim".as_ptr(), c"Emacs".as_ptr(), null()];
    (*p).mode = gtk::gtk_drop_down_new_from_strings(names.as_ptr());
    gtk::gtk_label_set_mnemonic_widget(label.cast(), (*p).mode);
    gtk::gtk_widget_set_tooltip_text((*p).mode, tr_static("Keys of new editor tabs, and of the explorer and preview \
                                                           (the global mode of the status bar; -e on the command \
                                                           line)"));
    let current = settings_editor_of((*(*p).app).default_editor_mode);
    for (i, &m) in MODES.iter().enumerate() {
        if m == current {
            gtk::gtk_drop_down_set_selected((*p).mode.cast(), i as c_uint);
        }
    }
    append(row, label);
    append(row, (*p).mode);
    append(b, row);

    (*p).line_numbers = check(tr_static("Show _line numbers"), s.line_numbers,
                              tr_static("A tab can still show or hide them from its right-click menu"));
    append(b, (*p).line_numbers);
    (*p).wrap = check(tr_static("_Wrap long lines"), s.wrap,
                      tr_static("Long lines continue on the next line instead of scrolling sideways"));
    append(b, (*p).wrap);
    (*p).update_preview = check(tr_static("_Update the preview from the editor"), s.update_preview,
                                tr_static("Saving a file, selecting its tab or clicking into it shows it in the \
                                           preview, in every tab, the tabs already open too (a tab: Update Preview \
                                           in its right-click menu)"));
    append(b, (*p).update_preview);
    (*p).task_save_first = check(tr_static("Save the project's files _before a task (F7)"), s.task_save_first,
                                 tr_static("F7 and Shift+F7 first save the edited tabs of files under the task's \
                                            project, so that it builds what you see"));
    append(b, (*p).task_save_first);
    (*p).latex_on_save = check(tr_static("Compile LaTeX documents when sa_ved"), s.latex_on_save,
                               tr_static("Saving a .tex file compiles its main document, as F7 does, and shows its \
                                          PDF in the preview; the errors go to the Build tab"));
    append(b, (*p).latex_on_save);
    (*p).tagbar = check(tr_static("Show the _tagbar"), s.tagbar,
                        tr_static("Symbols of code files and headings of Markdown files beside the text, in every \
                                   tab, the tabs already open too (Notepad: Ctrl+K Ctrl+O, Emacs: M-x imenu-list, \
                                   Vim: :TagbarToggle)"));
    append(b, (*p).tagbar);
    (*p).preview_tagbar = check(tr_static("Show the tagbar in the _preview"), s.preview_tagbar,
                                tr_static("Headings of Markdown, HTML, Org, Word, OpenDocument and EPUB previews, PDF \
                                           bookmarks, beside the text (in the preview: o or Ctrl+K Ctrl+O)"));
    append(b, (*p).preview_tagbar);
    (*p).minimap = check(tr_static("Show the mi_nimap"), s.minimap,
                         tr_static("Overview of a long text beside it, in every editor tab, the tabs already open \
                                    too, in the preview and in Help (hidden: the scrollbar)"));
    append(b, (*p).minimap);

    // Vim's colorcolumn: the line at the left edge of that column
    let ruler_row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    (*p).ruler = check(tr_static("Show a vertical line at _column"), (s.color_column > 0) as Gboolean,
                       tr_static("A line before this column in every editor tab, the tabs already open too, and in \
                                  code previews (Vim: :set colorcolumn=81)"));
    gtk::gtk_widget_set_hexpand((*p).ruler, TRUE);
    (*p).ruler_column = gtk::gtk_spin_button_new_with_range(1.0, SETTINGS_MAX_COLUMN as f64, 1.0);
    gtk::gtk_spin_button_set_value((*p).ruler_column.cast(),
                                   if s.color_column > 0 { s.color_column } else { 81 } as f64);
    gtk::gtk_widget_set_tooltip_text((*p).ruler_column, tr_static("81: the line follows the 80th character"));
    gobject::g_object_bind_property((*p).ruler.cast(), c"active".as_ptr(), (*p).ruler_column.cast(),
                                    c"sensitive".as_ptr(), gobject::G_BINDING_SYNC_CREATE);
    append(ruler_row, (*p).ruler);
    append(ruler_row, (*p).ruler_column);
    append(b, ruler_row);
    b
}

/// The column line of the code preview and of every editor tab, in every
/// workspace (the preview shows line numbers for code only)
unsafe fn apply_color_column(app: *mut AppData) {
    let column = (*app).settings.color_column;
    if !(*app).text_view.is_null() && diff_gutter_get_line_numbers((*app).text_view) != FALSE {
        color_column_set((*app).text_view, column);
    }
    let set_all = |mut l: *mut glib::GList| {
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

unsafe fn size_spin(min: c_int, value: c_int) -> *mut Widget {
    let spin = gtk::gtk_spin_button_new_with_range(min as f64, SETTINGS_MAX_SIZE as f64, 10.0);
    gtk::gtk_spin_button_set_value(spin.cast(), value as f64);
    spin
}

unsafe fn grid_new() -> *mut Widget {
    let grid = gtk::gtk_grid_new();
    gtk::gtk_grid_set_row_spacing(grid.cast(), 6);
    gtk::gtk_grid_set_column_spacing(grid.cast(), 8);
    grid
}

unsafe fn mnemonic_label(text: *const c_char, widget: *mut Widget) -> *mut Widget {
    let label = gtk::gtk_label_new_with_mnemonic(text);
    gtk::gtk_label_set_mnemonic_widget(label.cast(), widget);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    label
}

unsafe fn window_page(p: *mut Preferences, s: *const Settings) -> *mut Widget {
    let b = page_box();
    append(b, hint_label(tr_static("Size of the window at the next launch, in pixels (--size on the command line \
                                    wins).")));
    let grid = grid_new();
    (*p).width = size_spin(SETTINGS_MIN_WIDTH, (*s).width);
    (*p).height = size_spin(SETTINGS_MIN_HEIGHT, (*s).height);
    let wl = mnemonic_label(tr_static("Wi_dth"), (*p).width);
    let hl = mnemonic_label(tr_static("_Height"), (*p).height);
    gtk::gtk_grid_attach(grid.cast(), wl, 0, 0, 1, 1);
    gtk::gtk_grid_attach(grid.cast(), (*p).width, 1, 0, 1, 1);
    gtk::gtk_grid_attach(grid.cast(), hl, 0, 1, 1, 1);
    gtk::gtk_grid_attach(grid.cast(), (*p).height, 1, 1, 1, 1);
    append(b, grid);
    append(b, response_button(p, tr_static("Use the _current size"), RESPONSE_CURRENT_SIZE,
                              tr_static("Fill in the size the window has now")));
    (*p).welcome = check(tr_static("Show the _Welcome tab at startup"), (*s).welcome,
                         tr_static("The tab of the first launch: where to choose the theme and the editor keys, and \
                                    the essential shortcuts"));
    gtk::gtk_widget_set_margin_top((*p).welcome, 8);
    append(b, (*p).welcome);
    b
}

/// A labelled drop-down of names, at row of grid, selecting selected
unsafe fn grid_choice(grid: *mut Widget, row: c_int, label_text: *const c_char, tooltip: *const c_char,
                      names: &[*const c_char], selected: c_uint) -> *mut Widget {
    let mut list: Vec<*const c_char> = names.to_vec();
    list.push(null());
    let drop = gtk::gtk_drop_down_new_from_strings(list.as_ptr());
    gtk::gtk_drop_down_set_selected(drop.cast(), selected);
    gtk::gtk_widget_set_tooltip_text(drop, tooltip);
    let label = mnemonic_label(label_text, drop);
    gtk::gtk_grid_attach(grid.cast(), label, 0, row, 1, 1);
    gtk::gtk_grid_attach(grid.cast(), drop, 1, row, 1, 1);
    drop
}

/// The format and the seconds only matter while the time shows
unsafe extern "C" fn on_clock_shown_toggled(check: *mut gtk::GtkCheckButton, data: glib::gpointer) {
    let p = data.cast::<Preferences>();
    let shown = gtk::gtk_check_button_get_active(check);
    gtk::gtk_widget_set_sensitive((*p).clock_format, shown);
    gtk::gtk_widget_set_sensitive((*p).clock_seconds, shown);
}

/// Timer 1 only matters while the top bar has timers
unsafe extern "C" fn on_timers_toggled(check: *mut gtk::GtkCheckButton, data: glib::gpointer) {
    let p = data.cast::<Preferences>();
    let on = gtk::gtk_check_button_get_active(check);
    gtk::gtk_widget_set_sensitive(gtk::gtk_widget_get_parent((*p).timer), on); // the grid of timer 1
}

unsafe fn remote_page(p: *mut Preferences, s: *const Settings) -> *mut Widget {
    let b = page_box();
    append(b, hint_label(tr_static("How LookinFiles connects to remote machines. A change takes effect at the next \
                                    launch.")));
    let grid = grid_new();
    let names = [tr_static("Automatic (libssh on Windows, the ssh program elsewhere)"), tr_static("Built-in libssh"),
                 tr_static("The ssh program (OpenSSH)")];
    (*p).ssh = grid_choice(grid, 0, tr_static("SSH _connection"),
                           tr_static("Built-in libssh: one connection per machine for files, commands, notebooks, \
                                      language servers and terminals, one password. The ssh program: OpenSSH, with \
                                      one shared connection where it can multiplex (not on Windows)."),
                           &names, choice_index(&SSH_CHOICES, (*s).ssh));
    gtk::gtk_widget_set_hexpand(gtk::gtk_grid_get_child_at(grid.cast(), 0, 0), TRUE);
    append(b, grid);
    let env = glib::g_getenv(c"LOOKINFILES_SSH_LIBSSH".as_ptr());
    if ssh_session_has_libssh() == FALSE {
        gtk::gtk_widget_set_sensitive((*p).ssh, FALSE);
        append(b, hint_label(tr_static("This build has no libssh: the ssh program is used.")));
    } else if !env.is_null() && *env != 0 {
        append(b, hint_label(tr_static("LOOKINFILES_SSH_LIBSSH is set: it wins over this choice.")));
    }
    let libssh = ssh_session_transport(null()) == SSH_TRANSPORT_LIBSSH;
    let now = glib::g_strdup_printf(tr("In use now: %s").as_ptr(),
                                    if libssh { tr_static("built-in libssh") } else { tr_static("the ssh program") });
    append(b, hint_label(now));
    glib::g_free(now.cast());
    b
}

unsafe fn clock_page(p: *mut Preferences, s: *const Settings) -> *mut Widget {
    let b = page_box();
    append(b, hint_label(tr_static("Click the clock or a timer to set up three timers; right-click a timer to pause \
                                    it. A timer's last minute is shown in reverse colours and its last ten seconds \
                                    blink.")));
    (*p).clock_shown = check(tr_static("Sho_w the time"), (*s).clock_shown,
                             tr_static("When hidden, an icon opens the timers while none runs (if the timers are \
                                        shown)"));
    append(b, (*p).clock_shown);

    let grid = grid_new();
    let formats = [tr_static("24-hour (14:05)"), tr_static("12-hour (2:05 PM)")];
    (*p).clock_format = grid_choice(grid, 0, tr_static("Time _format"), tr_static("How the top bar shows the time"),
                                    &formats, if (*s).clock_12h != FALSE { 1 } else { 0 });
    gtk::gtk_widget_set_hexpand(gtk::gtk_grid_get_child_at(grid.cast(), 0, 0), TRUE);
    append(b, grid);
    (*p).clock_seconds = check(tr_static("Show the _seconds"), (*s).clock_seconds, null());
    append(b, (*p).clock_seconds);
    connect((*p).clock_shown.cast(), c"toggled", on_clock_shown_toggled as *const (), p.cast());
    on_clock_shown_toggled((*p).clock_shown.cast(), p.cast());

    (*p).timers = check(tr_static("Show the ti_mers"), (*s).timers_shown,
                        tr_static("When off, the top bar shows no timer and a click on the clock does nothing"));
    gtk::gtk_widget_set_margin_top((*p).timers, 12);
    append(b, (*p).timers);

    let timer_grid = grid_new();
    let label = gtk::gtk_label_new_with_mnemonic(tr_static("_Timer 1 duration at launch (minutes)"));
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(label, TRUE);
    (*p).timer = gtk::gtk_spin_button_new_with_range(0.0, SETTINGS_MAX_TIMER_MINUTES as f64, 5.0);
    gtk::gtk_spin_button_set_value((*p).timer.cast(), (*s).timer_minutes as f64);
    gtk::gtk_widget_set_tooltip_text((*p).timer, tr_static("0: no timer. Applying a new duration restarts the timer"));
    gtk::gtk_label_set_mnemonic_widget(label.cast(), (*p).timer);
    gtk::gtk_grid_attach(timer_grid.cast(), label, 0, 0, 1, 1);
    gtk::gtk_grid_attach(timer_grid.cast(), (*p).timer, 1, 0, 1, 1);
    let expiries = [tr_static("Restart"), tr_static("Stop at 0:00"), tr_static("Count on below 0:00")];
    (*p).timer_expiry = grid_choice(timer_grid, 1, tr_static("When timer 1 _expires"),
                                    tr_static("Restart at once, stay at 0:00 or count on below 0:00 (-0:01, \
                                               -0:02…)"),
                                    &expiries, choice_index(&EXPIRIES, (*s).timer_expiry));
    append(b, timer_grid);
    connect((*p).timers.cast(), c"toggled", on_timers_toggled as *const (), p.cast());
    on_timers_toggled((*p).timers.cast(), p.cast());
    b
}

/// A drop-down choosing what the Auto layout does with a panel
unsafe fn panel_choice(grid: *mut Widget, row: c_int, label_text: *const c_char, tooltip: *const c_char,
                       value: c_int) -> *mut Widget {
    let names = [tr_static("As it is"), tr_static("Shown"), tr_static("Hidden")];
    grid_choice(grid, row, label_text, tooltip, &names, choice_index(&PANEL_CHOICES, value))
}

unsafe fn layouts_page(p: *mut Preferences, s: *const Settings) -> *mut Widget {
    let b = page_box();
    append(b, hint_label(tr_static("The Auto layout (Alt+L) puts the open files in a grid in the editor panel; it \
                                    can also show or hide the terminal, the preview and the tagbar, and place the \
                                    terminal.")));
    let grid = grid_new();
    (*p).auto_terminal = panel_choice(grid, 0, tr_static("_Terminal"), tr_static("Terminal panel with the Auto layout"),
                                      (*s).auto_terminal);
    (*p).auto_preview = panel_choice(grid, 1, tr_static("_Preview"), tr_static("Preview panel with the Auto layout"),
                                     (*s).auto_preview);
    let places = [tr_static("Where it is"), tr_static("Below"), tr_static("On the right")];
    (*p).auto_place = grid_choice(grid, 2, tr_static("Terminal p_lace"),
                                  tr_static("Terminal below the preview and the editor panel, or on their right, with \
                                             the Auto layout (as Ctrl+Shift+L does)"),
                                  &places, choice_index(&PLACE_CHOICES, (*s).auto_terminal_place));
    (*p).auto_tagbar = panel_choice(grid, 3, tr_static("Tag_bar"),
                                    tr_static("Tagbar of code and Markdown editor tabs with the Auto layout"),
                                    (*s).auto_tagbar);
    append(b, grid);
    b
}

unsafe fn lsp_ini_path() -> *mut c_char {
    let dir = app_config_dir();
    let path = glib::g_build_filename(dir, c"lsp.ini".as_ptr(), null::<c_char>());
    glib::g_free(dir.cast());
    path
}

unsafe fn code_page(p: *mut Preferences) -> *mut Widget {
    let b = page_box();
    let path = lsp_ini_path();
    let text = glib::g_strdup_printf(tr("Code navigation starts the language server installed for the file's \
                                         language (clangd, pylsp, gopls, rust-analyzer...). %s replaces a server's \
                                         command or turns it off; it is read at the next launch.").as_ptr(), path);
    glib::g_free(path.cast());
    append(b, hint_label(text));
    glib::g_free(text.cast());
    append(b, response_button(p, tr_static("Edit _lsp.ini"), RESPONSE_EDIT_LSP,
                              tr_static("Open lsp.ini in an editor tab (created with an example if missing)")));
    b
}

// ---------------------------------------------------------------------------
// Dialog
// ---------------------------------------------------------------------------

/// lsp.ini, created with a commented example when missing (caller frees)
unsafe fn ensure_lsp_ini() -> *mut c_char {
    let path = lsp_ini_path();
    if glib::g_file_test(path, glib::G_FILE_TEST_EXISTS) == FALSE {
        const EXAMPLE: &CStr = c"# Language server commands (see docs/configuration.md).\n\
# Keys are languages: c, cpp, python, javascript, go, rust...\n\
# A command replaces the default one, \"none\" turns the server off.\n\
[servers]\n\
# c=clangd --background-index\n\
# python=pyright-langserver --stdio\n\
# rust=none\n";
        let dir = glib::g_path_get_dirname(path);
        glib::g_mkdir_with_parents(dir, 0o700);
        glib::g_free(dir.cast());
        let mut error: *mut glib::GError = null_mut();
        if glib::g_file_set_contents(path, EXAMPLE.as_ptr().cast(), -1, &mut error) == FALSE {
            glib::g_printerr(c"[ lsp.ini not created: %s ]\n".as_ptr(), (*error).message);
            glib::g_clear_error(&mut error);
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

unsafe fn save_settings(p: *mut Preferences) {
    let path = settings_store_path();
    let mut s: Settings = std::mem::zeroed();
    settings_store_load(path, &mut s);
    s.editor = choice_selected((*p).mode, &MODES, MODES[0]);
    s.line_numbers = active((*p).line_numbers);
    s.wrap = active((*p).wrap);
    s.update_preview = active((*p).update_preview);
    s.task_save_first = active((*p).task_save_first);
    s.latex_on_save = active((*p).latex_on_save);
    s.tagbar = active((*p).tagbar);
    s.preview_tagbar = active((*p).preview_tagbar);
    s.minimap = active((*p).minimap);
    s.color_column = if active((*p).ruler) != FALSE { spin_value((*p).ruler_column) } else { 0 };
    s.width = spin_value((*p).width);
    s.height = spin_value((*p).height);
    s.welcome = active((*p).welcome);
    s.timer_minutes = spin_value((*p).timer);
    s.timer_expiry = choice_selected((*p).timer_expiry, &EXPIRIES, SETTINGS_EXPIRY_RESTART);
    s.clock_shown = active((*p).clock_shown);
    s.clock_12h = (gtk::gtk_drop_down_get_selected((*p).clock_format.cast()) == 1) as Gboolean;
    s.clock_seconds = active((*p).clock_seconds);
    s.timers_shown = active((*p).timers);
    s.auto_terminal = choice_selected((*p).auto_terminal, &PANEL_CHOICES, SETTINGS_PANEL_KEEP);
    s.auto_preview = choice_selected((*p).auto_preview, &PANEL_CHOICES, SETTINGS_PANEL_KEEP);
    s.auto_tagbar = choice_selected((*p).auto_tagbar, &PANEL_CHOICES, SETTINGS_PANEL_KEEP);
    s.auto_terminal_place = choice_selected((*p).auto_place, &PLACE_CHOICES, SETTINGS_PLACE_KEEP);
    // Read at the next launch: the machines connected now keep their transport
    s.ssh = choice_selected((*p).ssh, &SSH_CHOICES, SETTINGS_SSH_AUTO);
    let mut error: *mut glib::GError = null_mut();
    if settings_store_save(path, &s, (&mut error as *mut *mut glib::GError).cast()) == FALSE {
        glib::g_printerr(c"[ Preferences not saved: %s ]\n".as_ptr(), (*error).message);
        glib::g_clear_error(&mut error);
    }
    glib::g_free(path.cast());

    let app = (*p).app;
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

unsafe fn remember_section(p: *mut Preferences) {
    let name = gtk::gtk_stack_get_visible_child_name((*p).stack);
    if !name.is_null() {
        let copy = glib::g_strdup(name);
        LAST_SECTION.with(|l| glib::g_free(l.replace(copy).cast()));
    }
}

/// Widget to focus on the visible page
unsafe fn page_focus(p: *mut Preferences) -> *mut Widget {
    let name = gtk::gtk_stack_get_visible_child_name((*p).stack);
    if name.is_null() {
        return null_mut();
    }
    match CStr::from_ptr(name).to_bytes() {
        b"appearance" => themes_page_focus((*p).themes),
        b"editor" => (*p).mode,
        b"window" => (*p).width,
        b"layouts" => (*p).auto_terminal,
        b"clock" => (*p).clock_shown,
        b"remote" => (*p).ssh,
        _ => null_mut(),
    }
}

/// # Safety
/// `app` is NULL or an AppData with a window; `section` NULL or a string.
#[no_mangle]
pub unsafe extern "C" fn preferences_show(app: *mut AppData, section: *const c_char) {
    if app.is_null() || app_dialog_is_open((*app).window) != FALSE {
        return;
    }
    let mut prefs: Preferences = std::mem::zeroed();
    let p: *mut Preferences = &mut prefs;
    (*p).app = app;
    let dlg = app_dialog_new_empty(tr_static("Preferences"), (*app).window);
    app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    app_dialog_add_button(dlg.cast(), tr_static("_Apply"), APP_RESPONSE_OK);
    (*p).dialog = dlg.cast();
    app_dialog_set_default_response((*p).dialog, APP_RESPONSE_OK);
    app_dialog_set_width((*p).dialog, 680);

    let settings_path = settings_store_path();
    let mut s: Settings = std::mem::zeroed();
    settings_store_load(settings_path, &mut s);
    glib::g_free(settings_path.cast());

    let stack = gtk::gtk_stack_new();
    (*p).stack = stack.cast();
    gtk::gtk_widget_set_hexpand(stack, TRUE);
    (*p).themes = themes_page_new(app, (*p).dialog);
    let appearance = page_box();
    append(appearance, themes_page_widget((*p).themes));
    gtk::gtk_stack_add_titled((*p).stack, appearance, PREFERENCES_APPEARANCE.as_ptr(), tr_static("Appearance"));
    gtk::gtk_stack_add_titled((*p).stack, editor_page(p), c"editor".as_ptr(), tr_static("Editor"));
    gtk::gtk_stack_add_titled((*p).stack, window_page(p, &s), c"window".as_ptr(), tr_static("Window"));
    gtk::gtk_stack_add_titled((*p).stack, layouts_page(p, &s), c"layouts".as_ptr(), tr_static("Layouts"));
    gtk::gtk_stack_add_titled((*p).stack, clock_page(p, &s), c"clock".as_ptr(), tr_static("Clock"));
    gtk::gtk_stack_add_titled((*p).stack, code_page(p), c"code".as_ptr(), tr_static("Code navigation"));
    gtk::gtk_stack_add_titled((*p).stack, remote_page(p, &s), c"remote".as_ptr(), tr_static("Remote machines"));
    let show = if section.is_null() { LAST_SECTION.with(|l| l.get()) as *const c_char } else { section };
    if !show.is_null() && !gtk::gtk_stack_get_child_by_name((*p).stack, show).is_null() {
        gtk::gtk_stack_set_visible_child_name((*p).stack, show);
    }

    let sidebar = gtk::gtk_stack_sidebar_new();
    gtk::gtk_stack_sidebar_set_stack(sidebar.cast(), (*p).stack);
    gtk::gtk_widget_set_name(sidebar, c"preferences-sections".as_ptr());
    let body = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_set_name(body, c"preferences-body".as_ptr());
    append(body, sidebar);
    append(body, stack);
    append(app_dialog_get_content_area((*p).dialog), body);

    let keep;
    let mut lsp_to_edit: *mut c_char = null_mut();
    loop {
        let resp = app_dialog_run((*p).dialog, page_focus(p));
        let mut close = FALSE;
        if themes_page_handle((*p).themes, resp, &mut close) != FALSE {
            if close != FALSE {
                keep = true;
                break;
            }
        } else if resp == RESPONSE_CURRENT_SIZE {
            gtk::gtk_spin_button_set_value((*p).width.cast(), gtk::gtk_widget_get_width((*app).window.cast()) as f64);
            gtk::gtk_spin_button_set_value((*p).height.cast(), gtk::gtk_widget_get_height((*app).window.cast()) as f64);
        } else if resp == RESPONSE_EDIT_LSP {
            lsp_to_edit = ensure_lsp_ini();
            keep = true;
            break;
        } else {
            keep = resp == APP_RESPONSE_OK;
            break;
        }
    }
    remember_section(p);
    themes_page_finish((*p).themes, keep as Gboolean);
    if keep {
        save_settings(p);
    }
    app_dialog_destroy((*p).dialog);
    themes_page_free((*p).themes);
    if !lsp_to_edit.is_null() {
        editor_open_file(app, c"lsp.ini".as_ptr(), lsp_to_edit);
        glib::g_free(lsp_to_edit.cast());
    }
}
