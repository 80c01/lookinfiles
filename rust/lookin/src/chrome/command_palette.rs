//! The command palette (chrome/command_palette.rs, Ctrl+Shift+P, as in
//! VS Code): an AppDialog listing the commands of the application and of
//! the current editor tab with their keys, filtered as you type
//! (fuzzy_match), the last ones run first; Enter runs the one selected.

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
use crate::core::app_types::{AppData, EditorTab, App, app_static};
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
    editor_mode_change_case, editor_mode_indent_selection, editor_mode_toggle_wrap,
};
use crate::editor::editor_tagbar::editor_tagbar_toggle;
use crate::gettext::{tr, tr_found, tr_static, N_};
use crate::search::fuzzy_match::{fuzzy_match_positions, fuzzy_match_score};
use crate::search::project_search::project_search_show;
use crate::search::quick_open::{quick_open_show, quick_open_show_recent};
use crate::tasks::task_run::{task_run_again, task_run_choose, task_run_stop};
use crate::terminal::terminal::terminal_open;
use crate::theme::palette::{palette_color, PAL_ACCENT_FG};
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::widgets::dialog::{self as app_dialog, AppDialog};
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib::{self, translate::from_glib_borrow};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_int, CStr};
use std::ptr::null;
use std::rc::{Rc, Weak};
use crate::core::app_events::APP_EVENT_QUIT;

type Gboolean = glib::ffi::gboolean;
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

fn msg(tab: *mut EditorTab, text: &CStr) {
    crate::editor::editor_modes::mode_message(tab, text);
}

const MSG: CodeNavMessageFunc = Some(msg);

unsafe fn c_format(a: *mut AppData, t: *mut EditorTab) {
    code_actions_format(app_static(a), t, true, MSG);
}
unsafe fn c_format_sel(a: *mut AppData, t: *mut EditorTab) {
    code_actions_format(app_static(a), t, false, MSG);
}
unsafe fn c_actions(a: *mut AppData, t: *mut EditorTab) {
    code_actions_show(app_static(a), t, MSG);
}
unsafe fn c_rename(a: *mut AppData, t: *mut EditorTab) {
    code_rename_start(app_static(a), t, MSG);
}
unsafe fn c_definition(a: *mut AppData, t: *mut EditorTab) {
    code_nav_goto_definition(app_static(a), t, false, MSG);
}
unsafe fn c_declaration(a: *mut AppData, t: *mut EditorTab) {
    code_nav_goto_definition(app_static(a), t, true, MSG);
}
unsafe fn c_references(a: *mut AppData, t: *mut EditorTab) {
    code_refs_find(app_static(a), t, MSG);
}
unsafe fn c_expand(_a: *mut AppData, t: *mut EditorTab) {
    if editor_expand_run(t, TRUE, 1) == FALSE {
        msg(t, &tr("No larger selection"));
    }
}
unsafe fn c_shrink(_a: *mut AppData, t: *mut EditorTab) {
    if editor_expand_run(t, FALSE, 1) == FALSE {
        msg(t, &tr("No smaller selection"));
    }
}
unsafe fn c_implementation(a: *mut AppData, t: *mut EditorTab) {
    code_goto_implementation(app_static(a), t, false, MSG);
}
unsafe fn c_type_definition(a: *mut AppData, t: *mut EditorTab) {
    code_goto_implementation(app_static(a), t, true, MSG);
}
unsafe fn fold(t: *mut EditorTab, action: c_int) {
    if editor_fold_run(t, action) == FALSE {
        msg(t, &tr("No fold here"));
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
    code_nav_back(app_static(a), t, MSG);
}
unsafe fn c_forward(a: *mut AppData, t: *mut EditorTab) {
    code_nav_forward(app_static(a), t, MSG);
}
unsafe fn c_symbols(a: *mut AppData, t: *mut EditorTab) {
    code_symbols_show(app_static(a), t, MSG);
}
unsafe fn c_ws_symbols(a: *mut AppData, t: *mut EditorTab) {
    code_workspace_symbols_show(app_static(a), t, MSG);
}
unsafe fn c_problems(a: *mut AppData, t: *mut EditorTab) {
    code_problems_show(app_static(a), t);
}
unsafe fn c_next_problem(a: *mut AppData, t: *mut EditorTab) {
    code_problems_step(app_static(a), t, true, MSG);
}
unsafe fn c_prev_problem(a: *mut AppData, t: *mut EditorTab) {
    code_problems_step(app_static(a), t, false, MSG);
}
unsafe fn c_help(a: *mut AppData, t: *mut EditorTab) {
    code_help_show(app_static(a), t);
}
unsafe fn c_signature(a: *mut AppData, t: *mut EditorTab) {
    code_help_signature(app_static(a), t);
}
unsafe fn c_tagbar(a: *mut AppData, t: *mut EditorTab) {
    editor_tagbar_toggle(app_static(a), t, MSG);
}
unsafe fn c_comment(_a: *mut AppData, t: *mut EditorTab) {
    if editor_lines_toggle_comment(t) == FALSE {
        msg(t, &tr("No comments known for this file type"));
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
    editor_toggle_line_numbers(app_static(a), t);
}
unsafe fn c_save(a: *mut AppData, _t: *mut EditorTab) {
    editor_save_current(app_static(a));
}
unsafe fn c_save_all(a: *mut AppData, _t: *mut EditorTab) {
    editor_save_all_buffers(app_static(a));
}
unsafe fn c_close(a: *mut AppData, _t: *mut EditorTab) {
    editor_close_current(app_static(a));
}
unsafe fn c_debug(a: *mut AppData, t: *mut EditorTab) {
    debug_start_or_continue(app_static(a), t);
}
unsafe fn c_debug_stop(a: *mut AppData, _t: *mut EditorTab) {
    debug_stop(app_static(a));
}
unsafe fn c_debug_choose(a: *mut AppData, t: *mut EditorTab) {
    debug_choose_and_start(app_static(a), t);
}
unsafe fn c_breakpoint(a: *mut AppData, t: *mut EditorTab) {
    debug_toggle_breakpoint(app_static(a), t);
}
unsafe fn c_quick_open(a: *mut AppData, _t: *mut EditorTab) {
    quick_open_show(app_static(a));
}
unsafe fn c_recent(a: *mut AppData, _t: *mut EditorTab) {
    quick_open_show_recent(app_static(a));
}
unsafe fn c_search(a: *mut AppData, _t: *mut EditorTab) {
    project_search_show(app_static(a));
}
unsafe fn c_task(a: *mut AppData, _t: *mut EditorTab) {
    task_run_again(app_static(a));
}
unsafe fn c_task_choose(a: *mut AppData, _t: *mut EditorTab) {
    task_run_choose(app_static(a));
}
unsafe fn c_task_stop(a: *mut AppData, _t: *mut EditorTab) {
    if task_run_stop(app_static(a)) == FALSE {
        app_notice(app_static(a), tr_static("No task is running"), FALSE);
    }
}
unsafe fn c_terminal(a: *mut AppData, _t: *mut EditorTab) {
    terminal_open(app_static(a), false, None);
}
unsafe fn c_terminal_below(a: *mut AppData, _t: *mut EditorTab) {
    terminal_open(app_static(a), true, None);
}
unsafe fn c_preferences(a: *mut AppData, _t: *mut EditorTab) {
    preferences_show(a, null());
}
unsafe fn c_themes(a: *mut AppData, _t: *mut EditorTab) {
    preferences_show(a, c"appearance".as_ptr());
}
unsafe fn c_quit(a: *mut AppData, _t: *mut EditorTab) {
    app_emit(app_static(a), APP_EVENT_QUIT);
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

/// The translated label of a command, _(c->label)
fn label_of(c: &Command) -> String {
    tr_found(c.label.to_bytes()).as_deref().unwrap_or(c.label).to_string_lossy().into_owned()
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
    app: App,
    tab: Weak<EditorTab>, // current editor tab when opened, if any
    dialog: glib::WeakRef<AppDialog>,
    list: gtk::ListView,
    shown: gtk::StringList,           // the labels listed
    shown_index: RefCell<Vec<usize>>, // their indexes in COMMANDS
    selection: gtk::SingleSelection,
    query: RefCell<String>,
}

const PALETTE_KEY: &str = "palette";

fn available(p: &Palette, c: &Command) -> bool {
    !c.needs_tab || p.tab.upgrade().is_some()
}

fn refilter(p: &Palette) {
    let query = p.query.borrow().clone();
    let empty = query.is_empty();
    let mut scored: Vec<(c_int, usize)> = Vec::new();
    for (i, c) in COMMANDS.iter().enumerate() {
        if !available(p, c) {
            continue;
        }
        let mut score = fuzzy_match_score(query.as_bytes(), label_of(c).as_bytes());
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
    let labels: Vec<String> = scored.iter().map(|&(_, i)| label_of(&COMMANDS[i])).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    p.shown_index.replace(scored.iter().map(|&(_, i)| i).collect());
    p.shown.splice(0, p.shown.n_items(), &labels);
    if !scored.is_empty() {
        p.selection.set_selected(0);
        p.list.scroll_to(0, gtk::ListScrollFlags::NONE, None);
    }
}

/// True when tab is still one of the application's editor tabs
fn tab_alive(app: App, tab: *mut EditorTab) -> bool {
    !tab.is_null() && app.editors.borrow().iter().any(|t| std::ptr::eq(std::rc::Rc::as_ptr(t), tab.cast_const()))
}

fn run_selected(p: &Palette) {
    let pos = p.selection.selected();
    let Some(index) = p.shown_index.borrow().get(pos as usize).copied() else { return };
    let c = &COMMANDS[index];
    let app = p.app;
    let held = p.tab.upgrade();
    let tab = held.as_ref().map_or(std::ptr::null_mut(), EditorTab::as_raw);
    if let Some(d) = p.dialog.upgrade() {
        d.destroy(); // the focus goes back
    }
    if c.needs_tab && !tab_alive(app, tab) {
        return;
    }
    remember(c.id);
    // SAFETY: the application and, for the commands that need one, its
    // current editor tab (still open)
    unsafe { (c.run)(app.as_raw(), if c.needs_tab { tab } else { std::ptr::null_mut() }) };
}

fn move_selection(p: &Palette, delta: c_int) {
    let n = p.shown.n_items();
    if n == 0 {
        return;
    }
    let cur = p.selection.selected();
    let next = if cur == gtk::INVALID_LIST_POSITION { 0 } else { (cur as c_int + delta).clamp(0, n as c_int - 1) };
    p.selection.set_selected(next as u32);
    p.list.scroll_to(next as u32, gtk::ListScrollFlags::NONE, None);
}

/// Up / Down (Ctrl+N / Ctrl+P, Ctrl+J / Ctrl+K), Page Up / Down move in the
/// list, Enter runs, Escape cancels
fn on_entry_key(p: &Palette, keyval: gdk::Key, state: gdk::ModifierType) -> bool {
    use gdk::Key;
    match keyval {
        Key::Down | Key::KP_Down => move_selection(p, 1),
        Key::Up | Key::KP_Up => move_selection(p, -1),
        Key::Page_Down | Key::KP_Page_Down => move_selection(p, 10),
        Key::Page_Up | Key::KP_Page_Up => move_selection(p, -10),
        Key::Return | Key::KP_Enter | Key::ISO_Enter => run_selected(p),
        Key::Escape => {
            if let Some(d) = p.dialog.upgrade() {
                d.response(APP_RESPONSE_CANCEL);
            }
        }
        _ => {
            if state.contains(gdk::ModifierType::CONTROL_MASK) {
                match keyval.to_lower() {
                    Key::n | Key::j => move_selection(p, 1),
                    Key::p | Key::k => move_selection(p, -1),
                    _ => return false,
                }
                return true;
            }
            return false;
        }
    }
    true
}

fn on_setup(item: &gtk::ListItem) {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    b.set_margin_start(6);
    b.set_margin_end(6);
    let label = gtk::Label::new(None);
    label.set_xalign(0.0);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_hexpand(true);
    b.append(&label);
    let keys = gtk::Label::new(None);
    keys.add_css_class("dim-label");
    b.append(&keys);
    item.set_child(Some(&b));
}

/// The label, the characters matched highlighted, and its keys
fn on_bind(p: &Palette, item: &gtk::ListItem) {
    let pos = item.position() as usize;
    let Some(index) = p.shown_index.borrow().get(pos).copied() else { return };
    let c = &COMMANDS[index];
    let label = label_of(c);
    let hits = {
        let query = p.query.borrow();
        if query.is_empty() { None } else { fuzzy_match_positions(query.as_bytes(), label.as_bytes()) }
    };
    let accent = palette_color(PAL_ACCENT_FG as c_int);
    let accent = accent.to_string_lossy();
    let mut markup = String::new();
    for (from, ch) in label.char_indices() {
        let to = from + ch.len_utf8();
        let hit = hits.iter().flatten().any(|&q| q >= from && q < to);
        let esc = glib::markup_escape_text(&label[from..to]);
        if hit {
            markup.push_str(&format!("<span foreground=\"{accent}\"><b>{esc}</b></span>"));
        } else {
            markup.push_str(&esc);
        }
    }
    let Some(row) = item.child() else { return };
    if let Some(l) = row.first_child().and_downcast::<gtk::Label>() {
        l.set_markup(&markup);
    }
    // Keys: those of Notepad mode, and of the window (an editor command in
    // Vim or Emacs mode has keys of its own: see the help)
    // SAFETY: NULL or the current editor tab when the palette opened
    let notepad = p.tab.upgrade().is_none_or(|t| t.mode.get() == EDITOR_MODE_NOTEPAD);
    let keys = match c.keys {
        Some(k) if notepad || !c.needs_tab => k.to_str().unwrap_or(""),
        _ => "",
    };
    if let Some(l) = row.last_child().and_downcast::<gtk::Label>() {
        l.set_text(keys);
    }
}

/// The palette of dialog
fn palette_of(dialog: &AppDialog) -> Option<Rc<Palette>> {
    rust_data::<_, Palette>(dialog, PALETTE_KEY)
}

/// Show the palette over the application's window
pub fn show(app: *mut AppData) {
    // SAFETY: NULL or the application
    let Some(a) = (unsafe { app.as_ref() }) else { return };
    if a.window.ptr().is_null() {
        return;
    }
    // SAFETY: the main window, alive (borrowed, then referenced)
    let window: gtk::Window = (*unsafe { from_glib_borrow::<_, gtk::Window>(a.window.ptr()) }).clone();
    if app_dialog::is_open(&window) {
        return;
    }
    // SAFETY: the application
    let tab = editor_current_tab(app_static(app));
    let dialog = AppDialog::new(Some(&tr("Commands").to_string_lossy()), Some(&window));
    dialog.add_button(&tr("_Cancel").to_string_lossy(), APP_RESPONSE_CANCEL);
    dialog.add_button(&tr("_Run").to_string_lossy(), RESPONSE_RUN);
    dialog.set_width(560);
    dialog.set_default_response(RESPONSE_RUN);
    let area = gtk::Box::new(gtk::Orientation::Vertical, 0);
    area.set_margin_top(14);
    area.set_margin_bottom(14);
    area.set_margin_start(16);
    area.set_margin_end(16);
    dialog.content_area().append(&area);

    let entry = gtk::SearchEntry::new();
    entry.set_placeholder_text(Some(&tr("Type part of a command").to_string_lossy()));
    entry.set_search_delay(30);
    area.append(&entry);

    let shown = gtk::StringList::new(&[]);
    let selection = gtk::SingleSelection::new(Some(shown.clone()));
    let factory = gtk::SignalListItemFactory::new();
    let list = gtk::ListView::new(Some(selection.clone()), Some(factory.clone()));
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_size_request(-1, 340);
    scroll.set_child(Some(&list));
    scroll.add_css_class("dialog-list");
    scroll.set_margin_top(6);
    area.append(&scroll);

    let p = Rc::new(Palette {
        app: app_static(app),
        tab: crate::editor::editor_defs::tab_share(tab).as_ref().map_or_else(Weak::new, Rc::downgrade),
        dialog: dialog.downgrade(),
        list: list.clone(),
        shown,
        shown_index: RefCell::new(Vec::new()),
        selection,
        query: RefCell::new(String::new()),
    });
    set_rust_data(&dialog, PALETTE_KEY, p.clone());
    let weak = Rc::downgrade(&p);
    entry.connect_search_changed(glib::clone!(#[strong] weak, move |entry| {
        if let Some(p) = weak.upgrade() {
            p.query.replace(entry.text().to_string());
            refilter(&p);
        }
    }));
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(#[strong] weak, move |_, keyval, _, state| {
        if weak.upgrade().is_some_and(|p| on_entry_key(&p, keyval, state)) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    }));
    entry.add_controller(keys);
    factory.connect_setup(|_, obj| {
        if let Some(item) = obj.downcast_ref::<gtk::ListItem>() {
            on_setup(item);
        }
    });
    factory.connect_bind(glib::clone!(#[strong] weak, move |_, obj| {
        if let (Some(p), Some(item)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) {
            on_bind(&p, item);
        }
    }));
    list.connect_activate(move |_, position| {
        if let Some(p) = weak.upgrade() {
            p.selection.set_selected(position);
            run_selected(&p);
        }
    });
    dialog.connect_response(|d, response| {
        if response == RESPONSE_RUN {
            if let Some(p) = palette_of(d) {
                run_selected(&p);
            }
            return;
        }
        d.destroy();
    });
    refilter(&p);
    drop(p);
    dialog.present();
    entry.grab_focus();
}

/// # Safety
/// `app` is NULL or an AppData; main thread.
pub unsafe extern "C" fn command_palette_show(app: *mut AppData) {
    crate::gtk_glue::adopt();
    show(app);
}
