//! The command palette (src/chrome/command_palette.h, Ctrl+Shift+P, as in
//! VS Code): an AppDialog listing the commands of the application and of
//! the current editor tab with their keys, filtered as you type
//! (fuzzy_match), the last ones run first; Enter runs the one selected.
//!
//! Written on the C API of GTK, as the C was.

use crate::chrome::preferences::preferences_show;
use crate::code::code_actions::{code_actions_format, code_actions_show};
use crate::code::code_goto::code_goto_implementation;
use crate::code::code_help::{code_help_show, code_help_signature};
use crate::code::code_nav::{code_nav_back, code_nav_forward, code_nav_goto_definition, CodeNavMessageFunc};
use crate::code::code_problems::{code_problems_show, code_problems_step};
use crate::code::code_refs_find::code_refs_find;
use crate::code::code_rename::code_rename_start;
use crate::code::code_symbols::code_symbols_show;
use crate::code::code_workspace_symbols::code_workspace_symbols_show;
use crate::core::app_events::{app_emit, app_notice};
use crate::core::app_types::{AppData, EditorTab};
use crate::debug::debug_session::{debug_choose_and_start, debug_start_or_continue, debug_stop, debug_toggle_breakpoint};
use crate::editor::editor::{
    editor_close_current, editor_current_tab, editor_save_all_buffers, editor_save_current, editor_toggle_line_numbers,
};
use crate::editor::editor_expand::editor_expand_run;
use crate::editor::editor_fold::editor_fold_run;
use crate::editor::editor_lines::{
    editor_lines_delete, editor_lines_duplicate, editor_lines_move, editor_lines_toggle_comment,
};
use crate::editor::editor_modes::{
    editor_mode_change_case, editor_mode_indent_selection, editor_mode_message, editor_mode_toggle_wrap,
};
use crate::editor::editor_tagbar::editor_tagbar_toggle;
use crate::gettext::{tr_static, N_};
use crate::search::fuzzy_match::{fuzzy_match_positions, fuzzy_match_score};
use crate::search::project_search::project_search_show;
use crate::search::quick_open::{quick_open_show, quick_open_show_recent};
use crate::tasks::task_run::{task_run_again, task_run_choose, task_run_stop};
use crate::terminal::terminal::terminal_open;
use crate::theme::palette::{palette_color, PAL_ACCENT_FG};
use crate::widgets::dialog::{
    app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area, app_dialog_is_open, app_dialog_new_empty,
    app_dialog_present, app_dialog_response, app_dialog_set_default_response, app_dialog_set_width,
};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CStr};
use std::ptr::{null, null_mut};
use crate::core::app_events::APP_EVENT_QUIT;

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const RESPONSE_RUN: c_int = 1;
const RECENT_MAX: usize = 8;
use crate::widgets::dialog::APP_RESPONSE_CANCEL;
use crate::core::app_types::EDITOR_MODE_NOTEPAD;
// EditorFoldAction
use crate::editor::editor_fold::{EDITOR_FOLD_CLOSE, EDITOR_FOLD_CLOSE_EVERYTHING, EDITOR_FOLD_OPEN,
                                 EDITOR_FOLD_OPEN_EVERYTHING};
// ChangeCase
use crate::editor::editor_modes::{CASE_LOWER, CASE_UPPER};

/// A command: run on the app, and on the current editor tab when it needs
/// one (tab: NULL otherwise)
type CommandFunc = unsafe fn(app: *mut AppData, tab: *mut EditorTab);

struct Command {
    id: &'static str,      // kept in the recent list
    label: &'static CStr,  // N_(): translated when shown
    keys: Option<&'static CStr>, // in Notepad mode or globally
    needs_tab: bool,
    run: CommandFunc,
}

unsafe extern "C" fn msg(tab: *mut EditorTab, text: *const c_char) {
    editor_mode_message(tab, text);
}

const MSG: CodeNavMessageFunc = Some(msg);

unsafe fn c_format(a: *mut AppData, t: *mut EditorTab) {
    code_actions_format(a, t, TRUE, MSG);
}
unsafe fn c_format_sel(a: *mut AppData, t: *mut EditorTab) {
    code_actions_format(a, t, FALSE, MSG);
}
unsafe fn c_actions(a: *mut AppData, t: *mut EditorTab) {
    code_actions_show(a, t, MSG);
}
unsafe fn c_rename(a: *mut AppData, t: *mut EditorTab) {
    code_rename_start(a, t, MSG);
}
unsafe fn c_definition(a: *mut AppData, t: *mut EditorTab) {
    code_nav_goto_definition(a, t, FALSE, MSG);
}
unsafe fn c_declaration(a: *mut AppData, t: *mut EditorTab) {
    code_nav_goto_definition(a, t, TRUE, MSG);
}
unsafe fn c_references(a: *mut AppData, t: *mut EditorTab) {
    code_refs_find(a, t, MSG);
}
unsafe fn c_expand(_a: *mut AppData, t: *mut EditorTab) {
    if editor_expand_run(t, TRUE, 1) == FALSE {
        msg(t, tr_static("No larger selection"));
    }
}
unsafe fn c_shrink(_a: *mut AppData, t: *mut EditorTab) {
    if editor_expand_run(t, FALSE, 1) == FALSE {
        msg(t, tr_static("No smaller selection"));
    }
}
unsafe fn c_implementation(a: *mut AppData, t: *mut EditorTab) {
    code_goto_implementation(a, t, FALSE, MSG);
}
unsafe fn c_type_definition(a: *mut AppData, t: *mut EditorTab) {
    code_goto_implementation(a, t, TRUE, MSG);
}
unsafe fn fold(t: *mut EditorTab, action: c_int) {
    if editor_fold_run(t, action) == FALSE {
        msg(t, tr_static("No fold here"));
    }
}
unsafe fn c_fold(_a: *mut AppData, t: *mut EditorTab) {
    fold(t, EDITOR_FOLD_CLOSE);
}
unsafe fn c_unfold(_a: *mut AppData, t: *mut EditorTab) {
    fold(t, EDITOR_FOLD_OPEN);
}
unsafe fn c_fold_all(_a: *mut AppData, t: *mut EditorTab) {
    fold(t, EDITOR_FOLD_CLOSE_EVERYTHING);
}
unsafe fn c_unfold_all(_a: *mut AppData, t: *mut EditorTab) {
    fold(t, EDITOR_FOLD_OPEN_EVERYTHING);
}
unsafe fn c_back(a: *mut AppData, t: *mut EditorTab) {
    code_nav_back(a, t, MSG);
}
unsafe fn c_forward(a: *mut AppData, t: *mut EditorTab) {
    code_nav_forward(a, t, MSG);
}
unsafe fn c_symbols(a: *mut AppData, t: *mut EditorTab) {
    code_symbols_show(a, t, MSG);
}
unsafe fn c_ws_symbols(a: *mut AppData, t: *mut EditorTab) {
    code_workspace_symbols_show(a, t, MSG);
}
unsafe fn c_problems(a: *mut AppData, t: *mut EditorTab) {
    code_problems_show(a, t);
}
unsafe fn c_next_problem(a: *mut AppData, t: *mut EditorTab) {
    code_problems_step(a, t, TRUE, MSG);
}
unsafe fn c_prev_problem(a: *mut AppData, t: *mut EditorTab) {
    code_problems_step(a, t, FALSE, MSG);
}
unsafe fn c_help(a: *mut AppData, t: *mut EditorTab) {
    code_help_show(a, t);
}
unsafe fn c_signature(a: *mut AppData, t: *mut EditorTab) {
    code_help_signature(a, t);
}
unsafe fn c_tagbar(a: *mut AppData, t: *mut EditorTab) {
    editor_tagbar_toggle(a, t, MSG);
}
unsafe fn c_comment(_a: *mut AppData, t: *mut EditorTab) {
    if editor_lines_toggle_comment(t) == FALSE {
        msg(t, tr_static("No comments known for this file type"));
    }
}
unsafe fn c_move_up(_a: *mut AppData, t: *mut EditorTab) {
    editor_lines_move(t, -1);
}
unsafe fn c_move_down(_a: *mut AppData, t: *mut EditorTab) {
    editor_lines_move(t, 1);
}
unsafe fn c_copy_up(_a: *mut AppData, t: *mut EditorTab) {
    editor_lines_duplicate(t, -1);
}
unsafe fn c_copy_down(_a: *mut AppData, t: *mut EditorTab) {
    editor_lines_duplicate(t, 1);
}
unsafe fn c_delete_line(_a: *mut AppData, t: *mut EditorTab) {
    editor_lines_delete(t);
}
unsafe fn c_indent(_a: *mut AppData, t: *mut EditorTab) {
    editor_mode_indent_selection(t, FALSE);
}
unsafe fn c_unindent(_a: *mut AppData, t: *mut EditorTab) {
    editor_mode_indent_selection(t, TRUE);
}
unsafe fn c_upper(_a: *mut AppData, t: *mut EditorTab) {
    editor_mode_change_case(t, CASE_UPPER);
}
unsafe fn c_lower(_a: *mut AppData, t: *mut EditorTab) {
    editor_mode_change_case(t, CASE_LOWER);
}
unsafe fn c_wrap(_a: *mut AppData, t: *mut EditorTab) {
    editor_mode_toggle_wrap(t);
}
unsafe fn c_numbers(a: *mut AppData, t: *mut EditorTab) {
    editor_toggle_line_numbers(a, t);
}
unsafe fn c_save(a: *mut AppData, _t: *mut EditorTab) {
    editor_save_current(a);
}
unsafe fn c_save_all(a: *mut AppData, _t: *mut EditorTab) {
    editor_save_all_buffers(a);
}
unsafe fn c_close(a: *mut AppData, _t: *mut EditorTab) {
    editor_close_current(a);
}
unsafe fn c_debug(a: *mut AppData, t: *mut EditorTab) {
    debug_start_or_continue(a, t);
}
unsafe fn c_debug_stop(a: *mut AppData, _t: *mut EditorTab) {
    debug_stop(a);
}
unsafe fn c_debug_choose(a: *mut AppData, t: *mut EditorTab) {
    debug_choose_and_start(a, t);
}
unsafe fn c_breakpoint(a: *mut AppData, t: *mut EditorTab) {
    debug_toggle_breakpoint(a, t);
}
unsafe fn c_quick_open(a: *mut AppData, _t: *mut EditorTab) {
    quick_open_show(a);
}
unsafe fn c_recent(a: *mut AppData, _t: *mut EditorTab) {
    quick_open_show_recent(a);
}
unsafe fn c_search(a: *mut AppData, _t: *mut EditorTab) {
    project_search_show(a);
}
unsafe fn c_task(a: *mut AppData, _t: *mut EditorTab) {
    task_run_again(a);
}
unsafe fn c_task_choose(a: *mut AppData, _t: *mut EditorTab) {
    task_run_choose(a);
}
unsafe fn c_task_stop(a: *mut AppData, _t: *mut EditorTab) {
    if task_run_stop(a) == FALSE {
        app_notice(a, tr_static("No task is running"), FALSE);
    }
}
unsafe fn c_terminal(a: *mut AppData, _t: *mut EditorTab) {
    terminal_open(a, FALSE, null());
}
unsafe fn c_terminal_below(a: *mut AppData, _t: *mut EditorTab) {
    terminal_open(a, TRUE, null());
}
unsafe fn c_preferences(a: *mut AppData, _t: *mut EditorTab) {
    preferences_show(a, null());
}
unsafe fn c_themes(a: *mut AppData, _t: *mut EditorTab) {
    preferences_show(a, c"appearance".as_ptr());
}
unsafe fn c_quit(a: *mut AppData, _t: *mut EditorTab) {
    app_emit(a, APP_EVENT_QUIT);
}

macro_rules! cmd {
    ($id:literal, $label:expr, None, $tab:literal, $run:ident) => {
        Command { id: $id, label: $label, keys: None, needs_tab: $tab, run: $run }
    };
    ($id:literal, $label:expr, $keys:literal, $tab:literal, $run:ident) => {
        Command { id: $id, label: $label, keys: Some($keys), needs_tab: $tab, run: $run }
    };
}

static COMMANDS: [Command; 55] = [
    cmd!("format", N_(c"Format Document"), c"Shift+Alt+F", true, c_format),
    cmd!("format-selection", N_(c"Format Selection"), c"Ctrl+K Ctrl+F", true, c_format_sel),
    cmd!("code-actions", N_(c"Code Actions…"), c"Ctrl+.", true, c_actions),
    cmd!("rename", N_(c"Rename Symbol…"), c"Shift+F2", true, c_rename),
    cmd!("definition", N_(c"Go to Definition"), c"F12", true, c_definition),
    cmd!("declaration", N_(c"Go to Declaration"), c"Ctrl+F12", true, c_declaration),
    cmd!("references", N_(c"Find All References"), c"Shift+F12", true, c_references),
    cmd!("implementation", N_(c"Go to Implementations"), c"Ctrl+Shift+F12", true, c_implementation),
    cmd!("type-definition", N_(c"Go to Type Definition"), None, true, c_type_definition),
    cmd!("back", N_(c"Go Back"), c"Ctrl+Alt+-", true, c_back),
    cmd!("forward", N_(c"Go Forward"), c"Ctrl+Shift+-", true, c_forward),
    cmd!("symbols", N_(c"Go to Symbol in File…"), c"Ctrl+Shift+O", true, c_symbols),
    cmd!("workspace-symbols", N_(c"Go to Symbol in Project…"), c"Ctrl+Alt+O", true, c_ws_symbols),
    cmd!("problems", N_(c"Show Problems"), c"Ctrl+Shift+M", true, c_problems),
    cmd!("next-problem", N_(c"Go to Next Problem"), c"F8", true, c_next_problem),
    cmd!("previous-problem", N_(c"Go to Previous Problem"), c"Shift+F8", true, c_prev_problem),
    cmd!("help", N_(c"Show Help Card"), c"Ctrl+K Ctrl+I", true, c_help),
    cmd!("signature", N_(c"Show Signature"), c"Ctrl+Shift+Space", true, c_signature),
    cmd!("tagbar", N_(c"Toggle Tagbar"), c"Ctrl+K Ctrl+O", true, c_tagbar),
    cmd!("expand-selection", N_(c"Expand Selection"), c"Shift+Alt+Right", true, c_expand),
    cmd!("shrink-selection", N_(c"Shrink Selection"), c"Shift+Alt+Left", true, c_shrink),
    cmd!("fold", N_(c"Fold"), c"Ctrl+Shift+[", true, c_fold),
    cmd!("unfold", N_(c"Unfold"), c"Ctrl+Shift+]", true, c_unfold),
    cmd!("fold-all", N_(c"Fold All"), c"Ctrl+K Ctrl+0", true, c_fold_all),
    cmd!("unfold-all", N_(c"Unfold All"), c"Ctrl+K Ctrl+J", true, c_unfold_all),
    cmd!("comment", N_(c"Toggle Line Comment"), c"Ctrl+/", true, c_comment),
    cmd!("move-up", N_(c"Move Line Up"), c"Alt+Up", true, c_move_up),
    cmd!("move-down", N_(c"Move Line Down"), c"Alt+Down", true, c_move_down),
    cmd!("copy-up", N_(c"Copy Line Up"), c"Shift+Alt+Up", true, c_copy_up),
    cmd!("copy-down", N_(c"Copy Line Down"), c"Shift+Alt+Down", true, c_copy_down),
    cmd!("delete-line", N_(c"Delete Line"), c"Ctrl+Shift+K", true, c_delete_line),
    cmd!("indent", N_(c"Indent Lines"), c"Tab", true, c_indent),
    cmd!("unindent", N_(c"Outdent Lines"), c"Shift+Tab", true, c_unindent),
    cmd!("upper", N_(c"Transform to Uppercase"), None, true, c_upper),
    cmd!("lower", N_(c"Transform to Lowercase"), None, true, c_lower),
    cmd!("wrap", N_(c"Toggle Word Wrap"), None, true, c_wrap),
    cmd!("line-numbers", N_(c"Toggle Line Numbers"), c"Ctrl+Alt+N", true, c_numbers),
    cmd!("debug", N_(c"Start Debugging or Continue"), c"F5", true, c_debug),
    cmd!("debug-choose", N_(c"Choose the Program and Start Debugging…"), c"Ctrl+F5", true, c_debug_choose),
    cmd!("debug-stop", N_(c"Stop Debugging"), c"Shift+F5", false, c_debug_stop),
    cmd!("breakpoint", N_(c"Toggle Breakpoint"), c"F9", true, c_breakpoint),
    cmd!("save", N_(c"Save"), c"Ctrl+S", true, c_save),
    cmd!("save-all", N_(c"Save All"), None, true, c_save_all),
    cmd!("close", N_(c"Close Editor"), c"Ctrl+W", true, c_close),
    cmd!("quick-open", N_(c"Go to File…"), c"Ctrl+P", false, c_quick_open),
    cmd!("recent", N_(c"Open Recent…"), c"Alt+R", false, c_recent),
    cmd!("search", N_(c"Search in Files…"), c"Ctrl+Shift+F", false, c_search),
    cmd!("task", N_(c"Run Task"), c"F7", false, c_task),
    cmd!("task-choose", N_(c"Choose and Run Task…"), c"Shift+F7", false, c_task_choose),
    cmd!("task-stop", N_(c"Stop Task"), c"Ctrl+F7", false, c_task_stop),
    cmd!("terminal", N_(c"New Terminal"), c"Ctrl+T", false, c_terminal),
    cmd!("terminal-below", N_(c"New Terminal Below"), c"Ctrl+Shift+T", false, c_terminal_below),
    cmd!("preferences", N_(c"Preferences…"), c"Ctrl+,", false, c_preferences),
    cmd!("themes", N_(c"Themes and Fonts…"), c"Alt+T", false, c_themes),
    cmd!("quit", N_(c"Quit"), c"Ctrl+Q", false, c_quit),
];

extern "C" {
    fn g_dgettext(domain: *const c_char, msgid: *const c_char) -> *const c_char;
}

/// The translated label of a command, _(c->label)
fn label_of(c: &Command) -> *const c_char {
    // SAFETY: C strings; the result is the label or a string of the catalog
    unsafe { g_dgettext(c"lookinfiles".as_ptr(), c.label.as_ptr()) }
}

thread_local! {
    /// The ids of the commands run last, most recent first (this session)
    static RECENT_IDS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

fn recent_rank(id: &str) -> Option<usize> {
    RECENT_IDS.with(|r| r.borrow().iter().position(|&x| x == id))
}

fn remember(id: &'static str) {
    RECENT_IDS.with(|r| {
        let mut r = r.borrow_mut();
        if let Some(at) = r.iter().position(|&x| x == id) {
            r.remove(at);
        }
        r.insert(0, id);
        r.truncate(RECENT_MAX);
    });
}

// --- The dialog ---

struct Palette {
    app: *mut AppData,
    tab: *mut EditorTab, // current editor tab when opened, or NULL
    dialog: *mut Widget,
    entry: *mut Widget,
    list: *mut Widget,
    shown: *mut gtk::GtkStringList, // the labels listed
    shown_index: Vec<usize>,        // their indexes in COMMANDS
    selection: *mut gtk::GtkSingleSelection,
    query: *mut c_char,
}

unsafe extern "C" fn palette_free(data: glib::gpointer) {
    let p = Box::from_raw(data.cast::<Palette>());
    glib::g_free(p.query.cast());
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) -> c_ulong {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0)
}

fn available(p: &Palette, c: &Command) -> bool {
    !c.needs_tab || !p.tab.is_null()
}

unsafe fn refilter(p: *mut Palette) {
    let empty = (*p).query.is_null() || *(*p).query == 0;
    let mut scored: Vec<(c_int, usize)> = Vec::new();
    for (i, c) in COMMANDS.iter().enumerate() {
        if !available(&*p, c) {
            continue;
        }
        let mut score = fuzzy_match_score((*p).query, label_of(c));
        if score < 0 {
            continue;
        }
        let rank = recent_rank(c.id);
        if empty {
            // the last run first, then the table
            score = match rank {
                Some(r) => c_int::MAX / 2 - r as c_int,
                None => 0,
            };
        } else if let Some(r) = rank {
            score += (RECENT_MAX - r) as c_int; // ties go to the recent ones
        }
        scored.push((score, i));
    }
    scored.sort_by(|x, y| y.0.cmp(&x.0).then(x.1.cmp(&y.1)));
    let mut labels: Vec<*const c_char> = scored.iter().map(|&(_, i)| label_of(&COMMANDS[i])).collect();
    labels.push(null());
    (*p).shown_index = scored.iter().map(|&(_, i)| i).collect();
    gtk::gtk_string_list_splice((*p).shown, 0, gio::g_list_model_get_n_items((*p).shown.cast()), labels.as_ptr());
    if !scored.is_empty() {
        gtk::gtk_single_selection_set_selected((*p).selection, 0);
        gtk::gtk_list_view_scroll_to((*p).list.cast(), 0, gtk::GTK_LIST_SCROLL_NONE, null_mut());
    }
}

unsafe extern "C" fn on_search_changed(entry: *mut gtk::GtkSearchEntry, data: glib::gpointer) {
    let p = data.cast::<Palette>();
    glib::g_free((*p).query.cast());
    (*p).query = glib::g_strdup(gtk::gtk_editable_get_text(entry.cast()));
    refilter(p);
}

unsafe fn run_selected(p: *mut Palette) {
    let pos = gtk::gtk_single_selection_get_selected((*p).selection);
    if pos == gtk::GTK_INVALID_LIST_POSITION || pos as usize >= (*p).shown_index.len() {
        return;
    }
    let c = &COMMANDS[(&(*p).shown_index)[pos as usize]];
    let app = (*p).app;
    let tab = (*p).tab;
    app_dialog_destroy((*p).dialog.cast()); // frees p; the focus goes back
    if c.needs_tab && (tab.is_null() || glib::g_list_find((*app).editors, tab.cast()).is_null()) {
        return;
    }
    remember(c.id);
    (c.run)(app, if c.needs_tab { tab } else { null_mut() });
}

unsafe extern "C" fn on_response(dialog: *mut c_void, response: c_int, data: glib::gpointer) {
    if response == RESPONSE_RUN {
        run_selected(data.cast());
        return;
    }
    app_dialog_destroy(dialog);
}

unsafe extern "C" fn on_activate_row(_view: *mut gtk::GtkListView, position: c_uint, data: glib::gpointer) {
    let p = data.cast::<Palette>();
    gtk::gtk_single_selection_set_selected((*p).selection, position);
    run_selected(p);
}

unsafe fn move_selection(p: *mut Palette, delta: c_int) {
    let n = gio::g_list_model_get_n_items((*p).shown.cast());
    if n == 0 {
        return;
    }
    let cur = gtk::gtk_single_selection_get_selected((*p).selection);
    let next = if cur == gtk::GTK_INVALID_LIST_POSITION { 0 } else { (cur as c_int + delta).clamp(0, n as c_int - 1) };
    gtk::gtk_single_selection_set_selected((*p).selection, next as c_uint);
    gtk::gtk_list_view_scroll_to((*p).list.cast(), next as c_uint, gtk::GTK_LIST_SCROLL_NONE, null_mut());
}

/// Up / Down (Ctrl+N / Ctrl+P, Ctrl+J / Ctrl+K), Page Up / Down move in the
/// list, Enter runs, Escape cancels
#[allow(non_upper_case_globals)] // GDK_KEY_ names in the patterns
unsafe extern "C" fn on_entry_key(_ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                  state: gdk::GdkModifierType, data: glib::gpointer) -> Gboolean {
    use gdk::*;
    let p = data.cast::<Palette>();
    match keyval as c_int {
        GDK_KEY_Down | GDK_KEY_KP_Down => move_selection(p, 1),
        GDK_KEY_Up | GDK_KEY_KP_Up => move_selection(p, -1),
        GDK_KEY_Page_Down | GDK_KEY_KP_Page_Down => move_selection(p, 10),
        GDK_KEY_Page_Up | GDK_KEY_KP_Page_Up => move_selection(p, -10),
        GDK_KEY_Return | GDK_KEY_KP_Enter | GDK_KEY_ISO_Enter => run_selected(p),
        GDK_KEY_Escape => app_dialog_response((*p).dialog.cast(), APP_RESPONSE_CANCEL),
        _ => {
            if state & GDK_CONTROL_MASK != 0 {
                match gdk_keyval_to_lower(keyval) as c_int {
                    GDK_KEY_n | GDK_KEY_j => move_selection(p, 1),
                    GDK_KEY_p | GDK_KEY_k => move_selection(p, -1),
                    _ => return FALSE,
                }
                return TRUE;
            }
            return FALSE;
        }
    }
    TRUE
}

unsafe extern "C" fn on_setup(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                              _data: glib::gpointer) {
    let b = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    gtk::gtk_widget_set_margin_start(b, 6);
    gtk::gtk_widget_set_margin_end(b, 6);
    let label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(label, TRUE);
    gtk::gtk_box_append(b.cast(), label);
    let keys = gtk::gtk_label_new(null());
    gtk::gtk_widget_add_css_class(keys, c"dim-label".as_ptr());
    gtk::gtk_box_append(b.cast(), keys);
    gtk::gtk_list_item_set_child(item, b);
}

/// The label, the characters matched highlighted, and its keys
unsafe extern "C" fn on_bind(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                             data: glib::gpointer) {
    let p = data.cast::<Palette>();
    let pos = gtk::gtk_list_item_get_position(item) as usize;
    if pos >= (*p).shown_index.len() {
        return;
    }
    let c = &COMMANDS[(&(*p).shown_index)[pos]];
    let label = label_of(c);
    let hits = if !(*p).query.is_null() && *(*p).query != 0 {
        fuzzy_match_positions((*p).query, label)
    } else {
        null_mut()
    };
    let markup = glib::g_string_new(null());
    let accent = palette_color(PAL_ACCENT_FG as c_int);
    let mut ch = label;
    while *ch != 0 {
        let next = glib::g_utf8_find_next_char(ch, null()); // g_utf8_next_char(): the labels are UTF-8
        let (from, to) = (ch.offset_from(label) as usize, next.offset_from(label) as usize);
        let mut hit = false;
        let mut q = hits;
        while !q.is_null() && *q != usize::MAX {
            if *q >= from && *q < to {
                hit = true;
            }
            q = q.add(1);
        }
        let esc = glib::g_markup_escape_text(ch, next.offset_from(ch));
        if hit {
            glib::g_string_append_printf(markup, c"<span foreground=\"%s\"><b>%s</b></span>".as_ptr(), accent, esc);
        } else {
            glib::g_string_append(markup, esc);
        }
        glib::g_free(esc.cast());
        ch = next;
    }
    glib::g_free(hits.cast());
    let row = gtk::gtk_list_item_get_child(item);
    gtk::gtk_label_set_markup(gtk::gtk_widget_get_first_child(row).cast(), (*markup).str);
    glib::g_string_free(markup, TRUE);
    // Keys: those of Notepad mode, and of the window (an editor command in
    // Vim or Emacs mode has keys of its own: see the help)
    let notepad = (*p).tab.is_null() || (*(*p).tab).mode == EDITOR_MODE_NOTEPAD;
    let keys = match c.keys {
        Some(k) if notepad || !c.needs_tab => k.as_ptr(),
        _ => c"".as_ptr(),
    };
    gtk::gtk_label_set_text(gtk::gtk_widget_get_last_child(row).cast(), keys);
}

/// # Safety
/// `app` is NULL or an AppData; main thread.
pub unsafe extern "C" fn command_palette_show(app: *mut AppData) {
    if app.is_null() || (*app).window.is_null() || app_dialog_is_open((*app).window) != FALSE {
        return;
    }
    let p = Box::into_raw(Box::new(Palette {
        app,
        tab: editor_current_tab(app),
        dialog: null_mut(),
        entry: null_mut(),
        list: null_mut(),
        shown: null_mut(),
        shown_index: Vec::new(),
        selection: null_mut(),
        query: glib::g_strdup(c"".as_ptr()),
    }));
    (*p).dialog = app_dialog_new_empty(tr_static("Commands"), (*app).window);
    app_dialog_add_button((*p).dialog.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    app_dialog_add_button((*p).dialog.cast(), tr_static("_Run"), RESPONSE_RUN);
    app_dialog_set_width((*p).dialog.cast(), 560);
    app_dialog_set_default_response((*p).dialog.cast(), RESPONSE_RUN);
    let area = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_margin_top(area, 14);
    gtk::gtk_widget_set_margin_bottom(area, 14);
    gtk::gtk_widget_set_margin_start(area, 16);
    gtk::gtk_widget_set_margin_end(area, 16);
    gtk::gtk_box_append(app_dialog_get_content_area((*p).dialog.cast()).cast(), area);

    (*p).entry = gtk::gtk_search_entry_new();
    gtk::gtk_search_entry_set_placeholder_text((*p).entry.cast(), tr_static("Type part of a command"));
    gtk::gtk_search_entry_set_search_delay((*p).entry.cast(), 30);
    connect((*p).entry.cast(), c"search-changed", on_search_changed as *const (), p.cast());
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", on_entry_key as *const (), p.cast());
    gtk::gtk_widget_add_controller((*p).entry, keys);
    gtk::gtk_box_append(area.cast(), (*p).entry);

    (*p).shown = gtk::gtk_string_list_new(null());
    (*p).selection = gtk::gtk_single_selection_new((*p).shown.cast()); // takes p->shown
    let factory = gtk::gtk_signal_list_item_factory_new();
    connect(factory.cast(), c"setup", on_setup as *const (), p.cast());
    connect(factory.cast(), c"bind", on_bind as *const (), p.cast());
    (*p).list = gtk::gtk_list_view_new((*p).selection.cast(), factory);
    connect((*p).list.cast(), c"activate", on_activate_row as *const (), p.cast());
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_widget_set_size_request(scroll, -1, 340);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), (*p).list);
    gtk::gtk_widget_add_css_class(scroll, c"dialog-list".as_ptr());
    gtk::gtk_widget_set_margin_top(scroll, 6);
    gtk::gtk_box_append(area.cast(), scroll);

    connect((*p).dialog.cast(), c"response", on_response as *const (), p.cast());
    gobject::g_object_set_data_full((*p).dialog.cast(), c"palette".as_ptr(), p.cast(), Some(palette_free));
    refilter(p);
    app_dialog_present((*p).dialog.cast());
    gtk::gtk_widget_grab_focus((*p).entry);
}
