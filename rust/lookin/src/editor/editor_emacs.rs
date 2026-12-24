//! Emacs editor mode (editor/editor_modes_private.rs), a visual clone:
//! modeline, minibuffer, prefix keys and commands.

use std::rc::Rc;
use crate::editor::editor::{editor_close, editor_close_other_views, editor_set_mode, editor_split_tab, editor_toggle_line_numbers};
use crate::core::vfs::vfs_file_test;
use crate::editor::editor_save::{editor_named_path, editor_save_soon};
use crate::editor::editor_modes::{bar_clip, editor_mode_align_text, editor_mode_toggle_wrap, editor_modes_update_status,
                                editor_modes_handle_key,
                                editor_modes_step_tab, editor_save_tab_as};
use crate::code::code_complete::code_complete_trigger;
use crate::code::code_help::code_help_show;
use crate::code::code_nav::{code_nav_back, code_nav_forward, code_nav_goto_definition, CodeNavMessageFunc};
use crate::code::code_problems::{code_problems_show, code_problems_step};
use crate::code::code_refs_find::code_refs_find;
use crate::code::code_symbols::code_symbols_show;
use crate::code::code_workspace_symbols::code_workspace_symbols_show;
use crate::core::app_events::{app_emit, APP_EVENT_FOCUS_NEXT_PANEL};
use crate::core::app_types::Tab;
use crate::editor::editor_defs::{tab_alive, tab_buffer, tab_name, tab_path, tab_scroll, tab_view, EDITOR_MODE_EMACS, EDITOR_MODE_ORGMODE, EDITOR_MOVE_DOWN, EDITOR_MOVE_RIGHT};
pub use crate::editor::editor_emacs_base::{emacs_close_minibuffer, emacs_echo, emacs_prompt, emacs_prompt_set_completions};
use crate::editor::editor_emacs_area::places;
use crate::editor::editor_emacs_base::*;
pub use crate::editor::editor_emacs_isearch::emacs_isearch_exit;
use crate::editor::editor_emacs_isearch::{isearch_key, isearch_query, run_motion, isearch_start, isearch_typed, IsearchKey};
use crate::editor::editor_emacs_commands::{command_names, key_name, run_bound, run_named};
use crate::editor::editor_emacs_edit::{delete_chars, insert_repeated};
use crate::editor::editor_emacs_history::{history_add, history_step};
use crate::editor::editor_emacs_macro::{macro_abort, macro_play, macro_played, macro_record, macro_recording, macro_start, macro_stop, Key};
use crate::editor::editor_emacs_move::{leave_mark, line_indent, move_step};
use crate::editor::editor_emacs_rect_mode::{jump_point, rectangle_after_key, rectangle_key, rectangle_show};
use crate::editor::editor_emacs_replace::{replace_ask, replace_find_typed, replace_forget, replace_key, replace_rep_typed};
use crate::editor::editor_modes_private::{EditorModeState,
                                          EMACS_MINI_CALLBACK, EMACS_MINI_GOTO_LINE, EMACS_MINI_ISEARCH_BWD,
                                          EMACS_MINI_ISEARCH_FWD, EMACS_MINI_MX, EMACS_MINI_NONE, EMACS_MINI_QUERY,
                                          EMACS_MINI_QUERY_REPLACE_FIND, EMACS_MINI_QUERY_REPLACE_REP,
                                          EMACS_MINI_WRITE_FILE, EMACS_PREFIX_CTRL_H, EMACS_PREFIX_CTRL_X, EMACS_PREFIX_CTRL_X_R,
                                          EMACS_PREFIX_META_G, EMACS_PREFIX_NONE, EMACS_PREFIX_READ};
use crate::editor::editor_mx::{editor_mx_is_code, editor_mx_run_code};
use crate::editor::editor_org::{orgmode_editor_add_command_names, orgmode_editor_command, orgmode_editor_is_org,
                                orgmode_editor_reset_visibility};
use crate::editor::editor_watch::{editor_watch_check_tab, editor_watch_disk_changed, editor_watch_is_saving, editor_watch_reload_tab};
use crate::explorer::nav_keys;
use crate::games::editor_dunnet::{editor_dunnet_handle_key, editor_dunnet_is_dungeon, editor_dunnet_open};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::search::quick_open::quick_open_show;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::translate::IntoGlib;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint};

/// C-u 0 C-x e plays it no more than that
const MACRO_MAX: c_int = 10_000;

fn message_fn() -> CodeNavMessageFunc {
    Some(crate::editor::editor_modes::mode_message)
}

/// The file name of a tab as shown (its name, else its path)
fn name_or_path(tab: &Tab) -> String {
    tab_name(tab).or_else(|| tab_path(tab))
        .map(|n| String::from_utf8_lossy(&n).into_owned()).unwrap_or_default()
}

/// M-x command names offered by Tab completion, with those of
/// editor_emacs_commands
const MX_COMMANDS: [&str; 31] = [
    "auto-revert-mode", "display-line-numbers-mode", "dunnet",
    "flymake-show-buffer-diagnostics", "goto-line",
    "imenu-list", "isearch-backward-regexp", "isearch-forward-regexp", "lsp-execute-code-action", "lsp-find-implementation", "lsp-find-type-definition",
    "lsp-format-buffer", "lsp-format-region", "lsp-rename", "notepad-mode", "org-mode", "query-replace",
    "query-replace-regexp", "redo",
    "revert-buffer", "save-buffer", "set-justification-center", "set-justification-full",
    "set-justification-left", "set-justification-right", "text-mode", "toggle-truncate-lines", "undo",
    "vim-mode", "visual-line-mode", "write-file",
];

/// M-x: the command names completed
fn emacs_ask_command(tab: &Tab) {
    emacs_open_minibuffer(tab, EMACS_MINI_MX, "M-x ", "");
    let mut names: Vec<String> = MX_COMMANDS.iter().copied().chain(command_names()).map(str::to_string).collect();
    orgmode_editor_add_command_names(tab, &mut names);
    names.sort(); // byte order, as g_strcmp0()
    emacs_prompt_set_completions(tab, names, false);
}

/// C-x C-w: the file name asked, the buffer's file as the user knows it
/// ("server:~/a.txt" on a mounted machine)
fn emacs_ask_write_file(tab: &Tab) {
    let shown = tab_path(tab)
        .zip(tab.app.get())
        .map(|(p, app)| String::from_utf8_lossy(&crate::core::remote_path::display(app, &p)).into_owned());
    emacs_open_minibuffer(tab, EMACS_MINI_WRITE_FILE, "Write file: ", &shown.unwrap_or_default());
}

/// Answered yes: the first character after blanks is y or Y
fn answered_yes(text: Option<&str>) -> bool {
    matches!(text.unwrap_or_default().trim_start_matches([' ', '\t']).chars().next(), Some('y' | 'Y'))
}

/// Save the tab's file (the last focused editor) and say so once written
fn save_now(tab: &Tab) {
    let Some(app) = tab.app.get() else { return };
    app.set_last_focused(Some(tab));
    let path = tab_path(tab).map(|p| String::from_utf8_lossy(&p).into_owned()).unwrap_or_default();
    let wrote = format!("Wrote {path}");
    editor_save_soon(app, false, move |tab, ok| {
        emacs_echo(tab, if ok { &wrote } else { "Not saved" });
    });
    if editor_watch_is_saving(tab) {
        emacs_echo(tab, &format!("Saving file {path}..."));
    }
}

fn emacs_confirm_save_cb(tab: &Tab, text: Option<&str>, _data: Option<&str>) {
    if answered_yes(text) {
        save_now(tab);
    } else {
        emacs_echo(tab, "Save cancelled");
    }
}

/// Save the tab as path, which it now edits (a failure is said)
fn save_as(tab: &Tab, path: &str) {
    let Some(app) = tab.app.get() else { return };
    let path = crate::glib::cstring(path.as_bytes());
    // SAFETY: a live tab of the application, a C string
    unsafe { editor_save_tab_as(app, tab, path.as_ptr()) };
}

/// C-x C-w answered: another file that exists is not overwritten unasked
fn write_file(tab: &Tab, name: &str) {
    let Some(app) = tab.app.get().filter(|_| !name.is_empty()) else { return };
    let path = editor_named_path(app, tab, name.as_bytes());
    // One this program cannot name (or a remote folder not opened): as typed, the save says why
    let Some(path) = path.and_then(|p| String::from_utf8(p).ok()) else { return save_as(tab, name) };
    let exists = vfs_file_test(path.as_bytes(), gtk4::glib::ffi::G_FILE_TEST_EXISTS as c_int);
    if exists && tab_path(tab).as_deref() != Some(path.as_bytes()) {
        let answered: Rc<dyn Fn(&Tab, Option<&str>, Option<&str>)> = Rc::new(|tab, text, path| match path {
            Some(path) if answered_yes(text) => save_as(tab, path),
            _ => emacs_echo(tab, "Canceled"),
        });
        emacs_prompt(tab, &format!("File {name} exists; overwrite? (y/n) "), "", Some(answered), Some(path));
        return;
    }
    save_as(tab, &path);
}

fn emacs_save_buffer(tab: &Tab) {
    if tab_path(tab).is_none() {
        emacs_open_minibuffer(tab, EMACS_MINI_WRITE_FILE, "Write file: ", "");
        return;
    }
    let mut removed = false;
    if editor_watch_disk_changed(tab, Some(&mut removed)) {
        let name = name_or_path(tab);
        let prompt = if removed {
            format!("{name} removed on disk; really save the buffer? (y/n) ")
        } else {
            format!("{name} changed on disk; really save the buffer? (y/n) ")
        };
        emacs_prompt(tab, &prompt, "", Some(std::rc::Rc::new(emacs_confirm_save_cb)), None);
        return;
    }
    save_now(tab);
}

fn reload(tab: &Tab) {
    let Some(app) = tab.app.get() else { return };
    if let Err(err) = editor_watch_reload_tab(app, tab, true) {
        emacs_echo(tab, &err);
    }
}

fn emacs_confirm_revert_cb(tab: &Tab, text: Option<&str>, _data: Option<&str>) {
    if answered_yes(text) {
        reload(tab);
    } else {
        emacs_echo(tab, "Revert cancelled");
    }
}

fn emacs_revert_buffer(tab: &Tab) {
    if tab_path(tab).is_none() {
        emacs_echo(tab, "Buffer does not seem to be associated with any file");
        return;
    }
    let is_buffer = tab.is_buffer.get();
    if tab_buffer(tab).is_some_and(|b| b.is_modified()) && !is_buffer {
        let prompt = format!("Revert buffer from file {}? (y/n) ", name_or_path(tab));
        emacs_prompt(tab, &prompt, "", Some(std::rc::Rc::new(emacs_confirm_revert_cb)), None);
        return;
    }
    reload(tab);
}

fn align(tab: &Tab, just: gtk::GtkJustification, msg: &str) {
    editor_mode_align_text(tab, just, 80);
    emacs_echo(tab, msg);
    emacs_close_minibuffer(tab);
}

/// M-x: the command typed (lower case, stripped)
fn run_mx(tab: &Tab, text: &str) {
    let lower = text.to_ascii_lowercase();
    let cmd = lower.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')); // g_strstrip()
    let Some(app) = tab.app.get() else { return };
    if cmd == "dunnet" {
        emacs_close_minibuffer(tab);
        // SAFETY: the application of a live tab
        unsafe { editor_dunnet_open(app) };
    } else if cmd == "org-mode" || cmd == "text-mode" {
        // Major modes: Org-mode, or plain Emacs editing even for a .org file
        let org = cmd.starts_with('o');
        tab.text_mode.set(!org);
        editor_set_mode(app, tab, if org { EDITOR_MODE_ORGMODE } else { EDITOR_MODE_EMACS });
        orgmode_editor_reset_visibility(tab);
        emacs_echo(tab, if org { "Org-mode enabled" } else { "Text mode enabled" });
    } else if editor_mx_is_code(cmd.as_bytes()) {
        emacs_close_minibuffer(tab);
        editor_mx_run_code(tab, cmd.as_bytes());
    } else if cmd == "goto-line" {
        emacs_open_minibuffer(tab, EMACS_MINI_GOTO_LINE, "Goto line: ", "");
    } else if cmd == "query-replace" || cmd == "query-replace-regexp" {
        replace_ask(tab, cmd.ends_with("regexp"));
    } else if cmd == "isearch-forward-regexp" || cmd == "isearch-backward-regexp" {
        emacs_close_minibuffer(tab);
        isearch_start(tab, cmd.contains("forward"), true);
    } else if cmd == "save-buffer" {
        emacs_close_minibuffer(tab);
        emacs_save_buffer(tab);
    } else if cmd == "revert-buffer" {
        emacs_close_minibuffer(tab);
        emacs_revert_buffer(tab);
    } else if cmd == "auto-revert-mode" {
        let on = get(tab, |s| {
            s.emacs_auto_revert = (s.emacs_auto_revert == FALSE) as Gboolean;
            s.emacs_auto_revert != FALSE
        });
        emacs_close_minibuffer(tab);
        emacs_echo(tab, if on {
                       "Auto-Revert mode enabled in current buffer"
                   } else {
                       "Auto-Revert mode disabled in current buffer"
                   });
        if on {
            editor_watch_check_tab(app, tab, false);
        }
    } else if cmd == "write-file" {
        emacs_ask_write_file(tab);
    } else if cmd == "set-justification-center" {
        align(tab, gtk::GTK_JUSTIFY_CENTER, "Center justified");
    } else if cmd == "set-justification-left" {
        align(tab, gtk::GTK_JUSTIFY_LEFT, "Left justified");
    } else if cmd == "set-justification-right" {
        align(tab, gtk::GTK_JUSTIFY_RIGHT, "Right justified");
    } else if cmd == "set-justification-full" {
        align(tab, gtk::GTK_JUSTIFY_FILL, "Full justified");
    } else if cmd.starts_with("org-") && orgmode_editor_is_org(tab) != FALSE {
        emacs_close_minibuffer(tab);
        let name = crate::glib::cstring(cmd.as_bytes());
        // SAFETY: a live tab, a C string
        if unsafe { orgmode_editor_command(tab, name.as_ptr()) } == FALSE {
            emacs_echo(tab, &format!("[Undefined command: {cmd}]"));
        }
    } else if cmd == "visual-line-mode" || cmd == "toggle-truncate-lines" {
        let wrap = editor_mode_toggle_wrap(tab) != FALSE;
        emacs_echo(tab, if wrap { "Visual-Line mode enabled" } else { "Visual-Line mode disabled" });
        emacs_close_minibuffer(tab);
    } else if cmd == "display-line-numbers-mode" {
        // display-line-numbers-mode
        editor_toggle_line_numbers(app, Some(tab));
        emacs_close_minibuffer(tab);
    } else if cmd == "undo" {
        if let Some(b) = tab_buffer(tab) {
            b.undo();
        }
        emacs_echo(tab, "Undo!");
        emacs_close_minibuffer(tab);
    } else if cmd == "redo" || cmd == "undo-redo" {
        if let Some(b) = tab_buffer(tab) {
            b.redo();
        }
        emacs_echo(tab, "Redo!");
        emacs_close_minibuffer(tab);
    } else if command_names().any(|n| n == cmd) {
        emacs_close_minibuffer(tab);
        run_named(tab, cmd);
    } else {
        emacs_echo(tab, &format!("[Undefined command: {text}]"));
        emacs_close_minibuffer(tab);
    }
}

fn on_emacs_mb_entry_activate(tab: &Tab) {
    let text = isearch_query(tab);
    if let Some(p) = mb_prompt(tab).filter(|_| !is_isearch(tab)) {
        history_add(&p.text(), &text);
    }
    match get(tab, |s| s.emacs_mini_mode) {
        EMACS_MINI_CALLBACK => {
            // Take the callback before closing: it may open another prompt
            let (cb, data) = get(tab, |s| (s.emacs_prompt_cb.take(), s.emacs_prompt_data.take()));
            emacs_close_minibuffer(tab);
            if let Some(cb) = cb {
                cb(tab, Some(&text), data.as_deref());
            }
        }
        EMACS_MINI_ISEARCH_FWD | EMACS_MINI_ISEARCH_BWD => emacs_isearch_exit(tab, TRUE),
        EMACS_MINI_WRITE_FILE => {
            emacs_close_minibuffer(tab);
            write_file(tab, &text);
        }
        EMACS_MINI_GOTO_LINE => {
            goto_line(tab, crate::glib::atoi(text.as_bytes()));
            emacs_close_minibuffer(tab);
        }
        EMACS_MINI_QUERY_REPLACE_FIND => replace_find_typed(tab, &text),
        EMACS_MINI_QUERY_REPLACE_REP => replace_rep_typed(tab, &text),
        EMACS_MINI_MX => run_mx(tab, &text),
        _ => emacs_close_minibuffer(tab),
    }
}

fn on_emacs_mb_entry_changed(tab: &Tab) {
    if is_isearch(tab) {
        isearch_typed(tab);
        return;
    }
    if get(tab, |s| s.emacs_mini_mode) != EMACS_MINI_NONE {
        if let Some(echo) = mb_echo(tab) {
            echo.set_visible(false); // typing hides the completion list
        }
    }
}

/// Tab in the minibuffer: complete to the longest common prefix of the
/// candidates and list them when several remain
fn emacs_complete(tab: &Tab) {
    let (all, word) = get(tab, |s| (s.emacs_completions.clone().unwrap_or_default(), s.emacs_complete_word != FALSE));
    if all.is_empty() {
        emacs_minibuffer_hint(tab, "[No completions]");
        return;
    }
    let Some(entry) = mb_entry(tab) else { return };
    let text = entry.text();
    let bytes = text.as_bytes();
    let mut start = 0;
    if word {
        for (i, &c) in bytes.iter().enumerate() {
            if c == b':' || c == b' ' {
                start = i + 1;
            }
        }
    }
    let prefix = &bytes[start..];
    let matches: Vec<&[u8]> = all.iter().map(|c| c.as_bytes()).filter(|c| c.starts_with(prefix)).collect();
    if matches.is_empty() {
        emacs_minibuffer_hint(tab, "[No match]");
        return;
    }
    // Longest common prefix of the matches
    let first = matches[0];
    let mut common = first.len();
    for c in &matches[1..] {
        let mut k = 0;
        while k < common && k < c.len() && c[k] == first[k] {
            k += 1;
        }
        common = k;
    }
    while common > 0 && common < first.len() && (first[common] & 0xC0) == 0x80 {
        common -= 1;
    }
    let mut completed: Vec<u8> = bytes[..start].to_vec();
    completed.extend_from_slice(&first[..common]);
    if completed.len() > bytes.len() {
        entry.set_text(&String::from_utf8_lossy(&completed));
        entry.set_position(-1);
    }
    if matches.len() == 1 {
        emacs_minibuffer_hint(tab, "[Sole completion]");
    } else {
        let mut list = b"{".to_vec();
        for (i, m) in matches.iter().enumerate().take(30) {
            if i > 0 {
                list.extend_from_slice(b" | ");
            }
            list.extend_from_slice(m);
        }
        if matches.len() > 30 {
            list.extend_from_slice(b" | ...");
        }
        list.push(b'}');
        emacs_minibuffer_hint(tab, &String::from_utf8_lossy(&list));
    }
}

/// Keys of the minibuffer entry: Tab completes (GTK would move the focus
/// away), C-g / Escape quit
fn on_emacs_mb_key_press(tab: &Tab, keyval: c_uint, state: c_uint) -> Gboolean {
    macro_record(keyval, state);
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    if is_isearch(tab) {
        return match isearch_key(tab, keyval, state) {
            IsearchKey::Used => TRUE,
            IsearchKey::Entry => FALSE,
            IsearchKey::Run(_) if ctrl && lower(keyval) == key(gdk::GDK_KEY_u) => {
                set(tab, |s| s.emacs_universal_arg = TRUE);
                argument_start(tab);
                TRUE
            }
            IsearchKey::Run(motion) => {
                if emacs_handle_key(tab, keyval, state) == FALSE && motion {
                    run_motion(tab, keyval, false);
                }
                TRUE
            }
        };
    }
    if get(tab, |s| s.emacs_mini_mode) == EMACS_MINI_QUERY {
        // Any other command key ends the replacement and runs
        return if replace_key(tab, keyval, state) { TRUE } else { emacs_handle_key(tab, keyval, state) };
    }
    if keyval == key(gdk::GDK_KEY_Escape) || (ctrl && (keyval == key(gdk::GDK_KEY_g) || keyval == key(gdk::GDK_KEY_G))) {
        emacs_close_minibuffer(tab);
        emacs_echo(tab, "Quit");
        return TRUE;
    }
    // M-p / M-n, Up / Down: the answers given before
    let alt = state & gdk::GDK_ALT_MASK != 0;
    let older = (alt && lower(keyval) == key(gdk::GDK_KEY_p)) || keyval == key(gdk::GDK_KEY_Up);
    if older || (alt && lower(keyval) == key(gdk::GDK_KEY_n)) || keyval == key(gdk::GDK_KEY_Down) {
        if let (Some(p), Some(entry)) = (mb_prompt(tab), mb_entry(tab)) {
            if let Some(answer) = history_step(&p.text(), &entry.text(), older) {
                entry.set_text(&answer);
                entry.set_position(-1);
            }
        }
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_Tab) || keyval == key(gdk::GDK_KEY_ISO_Left_Tab) || keyval == key(gdk::GDK_KEY_KP_Tab) {
        if !ctrl && state & gdk::GDK_ALT_MASK == 0 {
            emacs_complete(tab);
        }
        return TRUE;
    }
    FALSE
}

// ---------------------------------------------------------------------------
// The bars
// ---------------------------------------------------------------------------

fn label_with_class(text: &str, class: &str) -> gtk4::Label {
    let l = gtk4::Label::new(Some(text));
    l.add_css_class(class);
    l
}

/// Build the Emacs bars of tab (an editor tab), stored in st, its mode
/// state
pub fn emacs_build_ui(tab: &Tab, st: &mut EditorModeState) {
    use gtk4::pango::EllipsizeMode;
    crate::gtk_glue::adopt();
    let emacs_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);

    // Modeline
    let modeline = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    modeline.add_css_class("emacs-modeline");

    let status = label_with_class("-U:--- ", "emacs-modeline-status");
    let name = tab_name(tab).map_or("*scratch*".into(), |n| String::from_utf8_lossy(&n).into_owned());
    let bufname = label_with_class(&name, "emacs-modeline-bufname");

    let modes = label_with_class("  (Text Fill)  ", "emacs-modeline-mode");
    modes.set_cursor_from_name(Some("pointer"));
    let ml_click = gtk4::GestureClick::new();
    let weak = Rc::downgrade(tab);
    let held = weak.clone();
    ml_click.connect_released(move |_, _, _, _| {
        let Some(tab) = held.upgrade() else { return };
        if let Some(app) = tab.app.get() {
            code_problems_show(app, &tab);
        }
    });
    modes.add_controller(ml_click);

    let pos = label_with_class("Top", "emacs-modeline-pos");
    let linecol = label_with_class("L1 C1", "emacs-modeline-pos");
    let vc = label_with_class("", "emacs-modeline-pos");
    vc.set_ellipsize(EllipsizeMode::End);
    modes.set_ellipsize(EllipsizeMode::End);

    let ml_dash = gtk4::Label::new(Some("--------------------------------------------------------------------------------"));
    ml_dash.set_hexpand(true);
    ml_dash.set_xalign(0.0);
    ml_dash.add_css_class("emacs-modeline-pos");

    bufname.set_ellipsize(EllipsizeMode::Middle);
    for l in [&status, &bufname, &pos, &linecol, &vc, &modes] {
        modeline.append(l);
    }
    modeline.append(&bar_clip(ml_dash.upcast_ref()));

    // Minibuffer. No spacing: the typed text follows the prompt as in Emacs
    let minibuffer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    minibuffer.add_css_class("emacs-minibuffer");

    let prompt = label_with_class("", "emacs-minibuffer-prompt");
    prompt.set_visible(false);

    let entry = gtk4::Entry::new();
    entry.add_css_class("emacs-minibuffer-entry");
    entry.add_css_class("flat");
    entry.set_margin_end(8); // before the match count or completions
    entry.set_hexpand(true);
    entry.set_visible(false);

    let echo = gtk4::Label::new(Some("Emacs mode ready"));
    echo.set_ellipsize(EllipsizeMode::End);
    echo.set_xalign(0.0);
    echo.set_hexpand(true);
    echo.add_css_class("emacs-minibuffer-echo");

    let held = weak.clone();
    entry.connect_activate(move |_| {
        if let Some(tab) = held.upgrade() {
            on_emacs_mb_entry_activate(&tab);
        }
    });
    let held = weak.clone();
    entry.connect_changed(move |_| {
        if let Some(tab) = held.upgrade() {
            on_emacs_mb_entry_changed(&tab);
        }
    });
    let mb_keys = gtk4::EventControllerKey::new();
    mb_keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    mb_keys.connect_key_pressed(move |_, keyval, _, state| {
        if weak.upgrade().is_some_and(|tab| on_emacs_mb_key_press(&tab, keyval.into_glib(), state.bits()) != FALSE) {
            gtk4::glib::Propagation::Stop
        } else {
            gtk4::glib::Propagation::Proceed
        }
    });
    entry.add_controller(mb_keys);

    minibuffer.append(&prompt);
    minibuffer.append(&entry);
    minibuffer.append(&echo);
    emacs_box.append(&modeline);
    emacs_box.append(&minibuffer);

    st.emacs_ml_status = Some(status);
    st.emacs_ml_bufname = Some(bufname);
    st.emacs_ml_modes = Some(modes);
    st.emacs_ml_pos = Some(pos);
    st.emacs_ml_linecol = Some(linecol);
    st.emacs_ml_vc = Some(vc);
    st.emacs_modeline = Some(modeline);
    st.emacs_mb_prompt = Some(prompt);
    st.emacs_mb_entry = Some(entry);
    st.emacs_mb_echo = Some(echo);
    st.emacs_minibuffer = Some(minibuffer);
    st.emacs_box = Some(emacs_box);
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

/// C-l (recenter-top-bottom): put the cursor line in the middle of the
/// window, then at the top, then at the bottom on repeated presses
fn emacs_recenter(tab: &Tab) {
    let (Some(view), Some(b)) = (tab_view(tab), tab_buffer(tab)) else { return };
    let Some(adj) = tab_scroll(tab).map(|s| s.vadjustment()) else { return };
    let (y, h) = view.line_yrange(&b.iter_at_mark(&b.get_insert()));
    let vis = view.visible_rect();
    let top = match get(tab, |s| s.emacs_recenter_step) {
        1 => y,
        2 => y + h - vis.height(),
        _ => y + h / 2 - vis.height() / 2,
    };
    // The adjustment clamps at both ends of the buffer, like Emacs at its start
    adj.set_value(adj.value() + (top - vis.y()) as f64);
    set(tab, |s| s.emacs_recenter_step = (s.emacs_recenter_step + 1) % 3);
}

/// C-x e, F4: play the macro (the one being recorded ends here: typed keys
/// said so) as many times as the argument says, 0: until it fails
fn play_macro(tab: &Tab, typed: usize) {
    if macro_recording() {
        macro_stop(tab, typed + argument_keys(tab));
    }
    let times = match argument(tab) {
        Some(0) => MACRO_MAX,
        n => n.unwrap_or(1).clamp(0, MACRO_MAX),
    };
    set_command(tab, Command::Macro);
    // Its keys have no argument from here
    set(tab, |s| s.emacs_universal_arg = FALSE);
    argument_end(tab);
    let (Some(keys), Some(b)) = (macro_play(), tab_buffer(tab)) else {
        return emacs_echo(tab, "No kbd macro has been defined");
    };
    // One undo step, unless the macro undoes (C-/ C-_ C-? M-_, C-x u)
    let undoes = keys.iter().any(|&(k, state)| {
        state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK) != 0 && matches!(key_char(k), Some('/' | '_' | '?'))
    }) || keys.windows(2).any(|k| lower(k[0].0) == key(gdk::GDK_KEY_x) && k[0].1 & gdk::GDK_CONTROL_MASK != 0
                              && lower(k[1].0) == key(gdk::GDK_KEY_u) && k[1].1 & gdk::GDK_CONTROL_MASK == 0);
    if !undoes {
        b.begin_user_action();
    }
    'all: for _ in 0..times {
        take_failure(tab);
        let place = || (b.iter_at_mark(&b.get_insert()).offset(), b.char_count());
        let was = place();
        for &key in &keys {
            play_key(tab, key);
            // Nothing found, the end of the text, the tab closed
            if take_failure(tab) || !tab.app.get().is_some_and(|app| tab_alive(app, tab)) {
                break 'all;
            }
        }
        if times == MACRO_MAX && place() == was {
            break;
        }
    }
    if !undoes {
        b.end_user_action();
    }
    macro_played();
    next_command(tab);
    set_command(tab, Command::Macro);
}

/// A key of the macro, as if pressed: GTK is given no key event, what the
/// entry and the view do with one is done here
fn play_key(tab: &Tab, (keyval, state): Key) {
    let plain = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK) == 0;
    let typed = key_char(keyval).filter(|_| plain);
    if let (true, Some(entry)) = (get(tab, |s| s.emacs_mini_mode) != EMACS_MINI_NONE, mb_entry(tab)) {
        if on_emacs_mb_key_press(tab, keyval, state) != FALSE {
            return;
        }
        let mut at = entry.position();
        if typed == Some('\n') {
            on_emacs_mb_entry_activate(tab);
        } else if let Some(c) = typed {
            entry.insert_text(&c.to_string(), &mut at);
            entry.set_position(at);
        } else if keyval == key(gdk::GDK_KEY_BackSpace) && at > 0 {
            entry.delete_text(at - 1, at);
        }
        return;
    }
    let (Some(app), Some(view)) = (tab.app.get(), tab_view(tab)) else { return };
    if editor_modes_handle_key(app, tab, keyval, 0, state) != FALSE {
        return;
    }
    let shift = state & gdk::GDK_SHIFT_MASK != 0;
    if typed == Some('\n') {
        let auto = view.has_property("auto-indent") && view.property::<bool>("auto-indent");
        let indent = if auto { line_indent(tab) } else { String::new() };
        view.emit_insert_at_cursor(&format!("\n{indent}"));
    } else if let Some(c) = typed {
        view.emit_insert_at_cursor(&c.to_string());
    } else if keyval == key(gdk::GDK_KEY_BackSpace) {
        view.emit_backspace();
    } else if keyval == key(gdk::GDK_KEY_Delete) {
        view.emit_delete_from_cursor(gtk4::DeleteType::Chars, 1);
    } else {
        run_motion(tab, keyval, shift);
    }
}

/// The C-x keys
fn ctrl_x_key(tab: &Tab, keyval: c_uint, state: c_uint, ctrl: bool, alt: bool) -> Gboolean {
    emacs_echo(tab, "");
    match key_char(keyval).filter(|_| !ctrl && !alt) {
        Some('(') => macro_start(tab),
        Some(')') => macro_stop(tab, 2),
        Some('e') => play_macro(tab, 2),
        Some('r') => {
            set(tab, |s| s.emacs_prefix = EMACS_PREFIX_CTRL_X_R);
            emacs_echo(tab, "C-x r-");
        }
        _ => return ctrl_x_command(tab, keyval, state, ctrl, alt),
    }
    TRUE
}

fn ctrl_x_command(tab: &Tab, keyval: c_uint, state: c_uint, ctrl: bool, alt: bool) -> Gboolean {
    let is_key = |a: c_int, b: c_int| keyval == key(a) || keyval == key(b);
    let Some(app) = tab.app.get() else { return FALSE };
    if run_bound(tab, &format!("C-x {}", key_name(keyval, state))) {
        return TRUE;
    }
    if ctrl && is_key(gdk::GDK_KEY_s, gdk::GDK_KEY_S) && tab_path(tab).is_some() {
        emacs_save_buffer(tab);
        return TRUE;
    } // C-x C-s without a file: asks for one, as C-x C-w
    if ctrl && (is_key(gdk::GDK_KEY_w, gdk::GDK_KEY_W) || is_key(gdk::GDK_KEY_s, gdk::GDK_KEY_S)) {
        emacs_ask_write_file(tab);
        return TRUE;
    }
    if is_key(gdk::GDK_KEY_u, gdk::GDK_KEY_U) {
        if let Some(b) = tab_buffer(tab) {
            b.undo();
        }
        emacs_echo(tab, "Undo!");
        return TRUE;
    }
    if is_key(gdk::GDK_KEY_h, gdk::GDK_KEY_H) {
        if let Some(b) = tab_buffer(tab) {
            let (s, e) = b.bounds();
            set_mark(tab, &e);
            set(tab, |s| s.emacs_mark_active = TRUE);
            move_point(tab, &s);
        }
        emacs_echo(tab, "Mark set (buffer)");
        return TRUE;
    }
    if ctrl && is_key(gdk::GDK_KEY_c, gdk::GDK_KEY_C) {
        editor_close(app, tab);
        return TRUE;
    }
    // Windows: split below / to the right (a second view of the file),
    // delete this one, keep only this one (the other views of the file)
    if !ctrl && !alt && is_key(gdk::GDK_KEY_2, gdk::GDK_KEY_3) {
        emacs_echo(tab, "");
        editor_split_tab(app, Some(tab),
            if keyval == key(gdk::GDK_KEY_3) { EDITOR_MOVE_RIGHT } else { EDITOR_MOVE_DOWN });
        return TRUE;
    }
    if !ctrl && !alt && keyval == key(gdk::GDK_KEY_0) {
        editor_close(app, tab);
        return TRUE;
    }
    if !ctrl && !alt && keyval == key(gdk::GDK_KEY_1) {
        emacs_echo(tab, "");
        editor_close_other_views(app, tab);
        return TRUE;
    }
    let action = nav_keys::nav_keys_ctrl_x(keyval, state);
    match action {
        nav_keys::PANEL_NEXT => {
            // other-window: the next panel
            app_emit(app, APP_EVENT_FOCUS_NEXT_PANEL);
            return TRUE;
        }
        nav_keys::TAB_NEXT | nav_keys::TAB_PREV => {
            // next-buffer / previous-buffer: the tabs of the notebook
            emacs_echo(tab, "");
            editor_modes_step_tab(tab, if action == nav_keys::TAB_NEXT { 1 } else { -1 });
            return TRUE;
        }
        nav_keys::QUICK_OPEN => {
            // find-file: a file of the project
            quick_open_show(app);
            return TRUE;
        }
        _ => {}
    }
    if !ctrl && !alt && is_key(gdk::GDK_KEY_k, gdk::GDK_KEY_K) {
        editor_close(app, tab); // kill-buffer
        return TRUE;
    }
    emacs_echo(tab, &format!("C-x {} is undefined", key_name(keyval, state)));
    TRUE
}

/// M-g g: past the last line, the end; the mark stays where point was
fn goto_line(tab: &Tab, line: c_int) {
    let (Some(b), Some(view)) = (tab_buffer(tab), tab_view(tab)) else { return };
    leave_mark(tab, &b.iter_at_mark(&b.get_insert()));
    let line = line.max(1) - 1;
    let mut to = b.iter_at_line(line).filter(|_| line < b.line_count()).unwrap_or_else(|| b.end_iter());
    jump_point(tab, &to);
    view.scroll_to_iter(&mut to, 0.2, true, 0.0, 0.5);
    editor_modes_update_status(tab);
}

/// The M-g keys
fn meta_g_key(tab: &Tab, keyval: c_uint, state: c_uint) -> Gboolean {
    let is_key = |a: c_int, b: c_int| keyval == key(a) || keyval == key(b);
    let Some(app) = tab.app.get() else { return FALSE };
    if let (true, Some(n)) = (is_key(gdk::GDK_KEY_g, gdk::GDK_KEY_G), argument(tab)) {
        emacs_echo(tab, "");
        goto_line(tab, n);
    } else if is_key(gdk::GDK_KEY_g, gdk::GDK_KEY_G) {
        emacs_open_minibuffer(tab, EMACS_MINI_GOTO_LINE, "Goto line: ", "");
    } else if is_key(gdk::GDK_KEY_i, gdk::GDK_KEY_I) {
        // imenu: the symbols of the buffer
        code_symbols_show(app, tab, message_fn());
    } else if is_key(gdk::GDK_KEY_s, gdk::GDK_KEY_S) {
        code_workspace_symbols_show(app, Some(tab), message_fn());
    } else if is_key(gdk::GDK_KEY_n, gdk::GDK_KEY_N) {
        code_problems_step(app, tab, true, message_fn());
    } else if is_key(gdk::GDK_KEY_p, gdk::GDK_KEY_P) {
        code_problems_step(app, tab, false, message_fn());
    } else {
        emacs_echo(tab, &format!("M-g {} is undefined", key_name(keyval, state)));
    }
    TRUE
}

/// The Emacs keys of the view: TRUE when used (tab: an editor tab whose
/// Emacs widgets are built)
pub fn emacs_handle_key(tab: &Tab, keyval: c_uint, state: c_uint) -> Gboolean {
    // Ctrl / Alt / Shift pressed alone: a prefix (C-x, M-g) waits for the
    // real key (C-x, release Ctrl, then C-s)
    if is_modifier(keyval) {
        return FALSE;
    }
    let plain = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK) == 0;
    if get(tab, |s| s.emacs_prefix) == EMACS_PREFIX_NONE && argument_key(tab, key_char(keyval).filter(|_| plain)) {
        return TRUE;
    }
    next_command(tab);
    let Some(b) = tab_buffer(tab).filter(|_| get(tab, |s| s.emacs_mark_active != FALSE)) else {
        return run_key(tab, keyval, state);
    };
    // The region is active: a command that changes the text ends it
    let mut used = FALSE;
    if changes_text(&b, || used = run_active_key(tab, keyval, state)) {
        emacs_deactivate_mark(tab);
    } else if used == FALSE {
        let text = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK) == 0;
        if keyval == key(gdk::GDK_KEY_BackSpace) || keyval == key(gdk::GDK_KEY_Delete) {
            if rectangle(tab).is_some() {
                emacs_deactivate_mark(tab); // of no size: one character
            }
            set(tab, |s| s.emacs_mark_active = FALSE); // GTK deletes the region, as Emacs
        } else if text && !is_function_key(keyval) {
            emacs_deactivate_mark(tab); // typed at point, not over the region
        }
    }
    used
}

/// run_key() while the region is active: in rectangle-mark-mode it goes by
/// columns
fn run_active_key(tab: &Tab, keyval: c_uint, state: c_uint) -> Gboolean {
    let was_on = rectangle(tab).is_some();
    let first = get(tab, |s| s.emacs_prefix) == EMACS_PREFIX_NONE; // not the end of C-x C-t
    let name = if first { key_name(keyval, state) } else { String::new() };
    let before = places(tab);
    rectangle_set_moving(tab, true);
    let used = was_on && state & gdk::GDK_SHIFT_MASK == 0 && rectangle_key(tab, keyval, &name);
    let used = if used {
        TRUE
    } else {
        let used = run_key(tab, keyval, state);
        rectangle_after_key(tab, was_on, &name, keyval, before);
        used
    };
    rectangle_set_moving(tab, false);
    rectangle_show(tab);
    used
}

/// A key that inserts nothing (F1, Page Down, Escape...), Tab and Return
/// apart
fn is_function_key(keyval: c_uint) -> bool {
    let insert = [gdk::GDK_KEY_Tab, gdk::GDK_KEY_ISO_Left_Tab, gdk::GDK_KEY_Return, gdk::GDK_KEY_KP_Enter];
    (0xfe00..=0xffff).contains(&keyval) && !insert.iter().any(|&k| key(k) == keyval)
        && !(0xfe50..=0xfe93).contains(&keyval) // dead keys
        && !(key(gdk::GDK_KEY_KP_Multiply)..=key(gdk::GDK_KEY_KP_9)).contains(&keyval)
}

fn run_key(tab: &Tab, keyval: c_uint, state: c_uint) -> Gboolean {
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let alt = state & gdk::GDK_ALT_MASK != 0;
    let shift = state & gdk::GDK_SHIFT_MASK != 0;
    let is_key = |a: c_int, b: c_int| keyval == key(a) || keyval == key(b);
    let Some(app) = tab.app.get() else { return FALSE };
    let Some(b) = tab_buffer(tab) else { return FALSE };
    let insert = || b.iter_at_mark(&b.get_insert());

    // Handle Emacs minibuffer cancel / quit
    if ctrl && is_key(gdk::GDK_KEY_g, gdk::GDK_KEY_G) {
        set(tab, |s| s.emacs_prefix = EMACS_PREFIX_NONE);
        if get(tab, |s| s.emacs_mark_active != FALSE) {
            emacs_deactivate_mark(tab);
        }
        emacs_echo(tab, "Quit");
        emacs_close_minibuffer(tab);
        replace_forget(tab);
        macro_abort();
        return TRUE;
    }

    // The character M-z or quoted-insert waits for (C-j, C-l...: the control character)
    if get(tab, |s| s.emacs_prefix) == EMACS_PREFIX_READ {
        let control = lower(keyval).checked_sub(0x60).filter(|c| ctrl && (1..=26).contains(c)).and_then(char::from_u32);
        char_read(tab, control.or(key_char(keyval).filter(|_| !ctrl && !alt)));
        return TRUE;
    }

    // 1. Emacs Prefix C-x
    if ctrl && is_key(gdk::GDK_KEY_x, gdk::GDK_KEY_X) && get(tab, |s| s.emacs_prefix) != EMACS_PREFIX_CTRL_X {
        set(tab, |s| s.emacs_prefix = EMACS_PREFIX_CTRL_X);
        emacs_echo(tab, "C-x-");
        return TRUE;
    }

    // 2. Emacs Prefix M-g
    if alt && is_key(gdk::GDK_KEY_g, gdk::GDK_KEY_G) {
        set(tab, |s| s.emacs_prefix = EMACS_PREFIX_META_G);
        emacs_echo(tab, "M-g-");
        return TRUE;
    }

    // 2b. Emacs Prefix C-h (help)
    if ctrl && !alt && is_key(gdk::GDK_KEY_h, gdk::GDK_KEY_H) && get(tab, |s| s.emacs_prefix) == EMACS_PREFIX_NONE {
        set(tab, |s| s.emacs_prefix = EMACS_PREFIX_CTRL_H);
        emacs_echo(tab, "C-h-");
        return TRUE;
    }
    if get(tab, |s| s.emacs_prefix) == EMACS_PREFIX_CTRL_H {
        set(tab, |s| s.emacs_prefix = EMACS_PREFIX_NONE);
        if keyval == key(gdk::GDK_KEY_period) {
            // display-local-help: what the identifier at point is
            code_help_show(app, tab);
        } else {
            emacs_echo(tab,
                "C-h: no help command for this key (C-h . describes the symbol at point)");
        }
        return TRUE;
    }

    // Resolve C-x combinations
    if get(tab, |s| s.emacs_prefix) == EMACS_PREFIX_CTRL_X {
        set(tab, |s| s.emacs_prefix = EMACS_PREFIX_NONE);
        return ctrl_x_key(tab, keyval, state, ctrl, alt);
    }

    if get(tab, |s| s.emacs_prefix) == EMACS_PREFIX_CTRL_X_R {
        set(tab, |s| s.emacs_prefix = EMACS_PREFIX_NONE);
        emacs_echo(tab, "");
        let name = format!("C-x r {}", key_name(keyval, state));
        if !run_bound(tab, &name) {
            emacs_echo(tab, &format!("{name} is undefined"));
        }
        return TRUE;
    }

    // Resolve M-g combinations
    if get(tab, |s| s.emacs_prefix) == EMACS_PREFIX_META_G {
        set(tab, |s| s.emacs_prefix = EMACS_PREFIX_NONE);
        return meta_g_key(tab, keyval, state);
    }

    // 2c. *dungeon* buffer (M-x dunnet): RET runs the prompt line, C-a
    // stops after the prompt, Backspace/Delete cannot erase earlier output
    if (!alt || !is_key(gdk::GDK_KEY_x, gdk::GDK_KEY_X))
       && editor_dunnet_is_dungeon(tab) != FALSE
       && editor_dunnet_handle_key(tab, keyval, state) != FALSE
    {
        return TRUE;
    }

    // The keyboard macro: F3 records, F4 ends or plays, e plays it again
    if !ctrl && !alt && !shift {
        if keyval == key(gdk::GDK_KEY_F3) {
            macro_start(tab);
            return TRUE;
        }
        if keyval == key(gdk::GDK_KEY_F4) {
            if macro_recording() { macro_stop(tab, 1) } else { play_macro(tab, 1) }
            return TRUE;
        }
        if keyval == key(gdk::GDK_KEY_e) && last_command(tab) == Command::Macro {
            play_macro(tab, 1);
            return TRUE;
        }
    }

    // 3. The commands by key
    if (ctrl || alt) && run_bound(tab, &key_name(keyval, state)) {
        return TRUE;
    }
    if let (Some(n), false) = (argument(tab), ctrl || alt) {
        if keyval == key(gdk::GDK_KEY_BackSpace) {
            delete_chars(tab, -n, true);
            return TRUE;
        }
        if let Some(c) = key_char(keyval) {
            insert_repeated(tab, c, n);
            return TRUE;
        }
    }

    // Plain arrows/Home/End extend the region while the mark
    // is active (GtkTextView would otherwise drop the selection).
    if get(tab, |s| s.emacs_mark_active != FALSE)
       && !ctrl
       && !alt
       && !shift
       && [gdk::GDK_KEY_Left, gdk::GDK_KEY_Right, gdk::GDK_KEY_Up, gdk::GDK_KEY_Down, gdk::GDK_KEY_Home, gdk::GDK_KEY_End,
            gdk::GDK_KEY_Page_Up, gdk::GDK_KEY_Page_Down]
           .iter()
           .any(|&k| keyval == key(k))
    {
        let mut it = insert();
        match keyval as c_int {
            gdk::GDK_KEY_Left => {
                it.backward_cursor_position();
            }
            gdk::GDK_KEY_Right => {
                it.forward_cursor_position();
            }
            gdk::GDK_KEY_Up | gdk::GDK_KEY_Down => {
                move_step(tab, gtk4::MovementStep::DisplayLines, if keyval == key(gdk::GDK_KEY_Down) { 1 } else { -1 });
                return TRUE;
            }
            gdk::GDK_KEY_Page_Up | gdk::GDK_KEY_Page_Down => {
                move_step(tab, gtk4::MovementStep::Pages, if keyval == key(gdk::GDK_KEY_Page_Down) { 1 } else { -1 });
                return TRUE;
            }
            gdk::GDK_KEY_Home => it.set_line_offset(0),
            _ => {
                if !it.ends_line() {
                    it.forward_to_line_end();
                }
            }
        }
        move_point(tab, &it);
        return TRUE;
    }
    // xref: M-. definition (C-u M-. declaration), M-, back, C-M-, forward
    if alt && keyval == key(gdk::GDK_KEY_period) {
        code_nav_goto_definition(app, tab, get(tab, |s| s.emacs_universal_arg != 0), message_fn());
        return TRUE;
    }
    if alt && keyval == key(gdk::GDK_KEY_question) {
        // xref-find-references
        code_refs_find(app, tab, message_fn());
        return TRUE;
    }
    if (alt && !ctrl && keyval == key(gdk::GDK_KEY_slash)) || (alt && ctrl && is_key(gdk::GDK_KEY_i, gdk::GDK_KEY_I)) {
        // completion-at-point (C-M-i) / dabbrev-expand (M-/)
        code_complete_trigger(app, tab);
        return TRUE;
    }
    if alt && keyval == key(gdk::GDK_KEY_comma) {
        if ctrl {
            code_nav_forward(app, tab, message_fn());
        } else {
            code_nav_back(app, tab, message_fn());
        }
        return TRUE;
    }
    if ctrl && is_key(gdk::GDK_KEY_l, gdk::GDK_KEY_L) {
        emacs_recenter(tab);
        return TRUE;
    }

    // 4. Edit & Selection: Mark, Cut, Copy, Paste, Delete
    if ctrl && is_key(gdk::GDK_KEY_space, gdk::GDK_KEY_at) {
        if get(tab, |s| s.emacs_universal_arg != FALSE) {
            pop_mark(tab);
            return TRUE;
        }
        // C-SPC right after C-SPC toggles the mark without moving it
        if get(tab, |s| s.emacs_last_set_mark != FALSE && s.emacs_mark.is_some()) {
            if get(tab, |s| s.emacs_mark_active != FALSE) {
                emacs_deactivate_mark(tab);
                emacs_echo(tab, "Mark deactivated");
            } else {
                set(tab, |s| s.emacs_mark_active = TRUE);
                move_point(tab, &insert());
                emacs_echo(tab, "Mark activated");
            }
            return TRUE;
        }
        set(tab, |s| s.emacs_last_set_mark = TRUE);
        let it = insert();
        set_mark(tab, &it);
        set(tab, |s| s.emacs_mark_active = TRUE);
        move_point(tab, &it);
        emacs_echo(tab, "Mark set");
        return TRUE;
    }
    // 5. Undo & Redo
    if ctrl && (keyval == key(gdk::GDK_KEY_slash) || (keyval == key(gdk::GDK_KEY_underscore) && !alt)) {
        b.undo();
        emacs_echo(tab, "Undo!");
        return TRUE;
    }
    if (alt && keyval == key(gdk::GDK_KEY_underscore)) || (ctrl && keyval == key(gdk::GDK_KEY_question)) {
        b.redo();
        emacs_echo(tab, "Redo!");
        return TRUE;
    }

    // 6. Find & Replace (I-search / Query Replace)
    if ctrl && (is_key(gdk::GDK_KEY_s, gdk::GDK_KEY_S) || is_key(gdk::GDK_KEY_r, gdk::GDK_KEY_R)) {
        let fwd = is_key(gdk::GDK_KEY_s, gdk::GDK_KEY_S);
        isearch_start(tab, fwd, alt || argument(tab).is_some());
        return TRUE;
    }
    if alt && (keyval == key(gdk::GDK_KEY_percent) || (shift && keyval == key(gdk::GDK_KEY_5))) {
        replace_ask(tab, ctrl);
        return TRUE;
    }

    // 8. M-x Command Prompt
    if alt && is_key(gdk::GDK_KEY_x, gdk::GDK_KEY_X) {
        emacs_ask_command(tab);
        return TRUE;
    }

    FALSE
}

/// Keys of the window an Emacs tab needs: after a prefix (C-x C-t), and
/// C-t, M-t (a new terminal, the Preferences elsewhere)
pub fn emacs_claims_key(tab: &Tab, keyval: c_uint, state: c_uint) -> bool {
    let mods = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK);
    get(tab, |s| s.emacs_prefix) != EMACS_PREFIX_NONE
        || (lower(keyval) == key(gdk::GDK_KEY_t) && (mods == gdk::GDK_CONTROL_MASK || mods == gdk::GDK_ALT_MASK))
}
