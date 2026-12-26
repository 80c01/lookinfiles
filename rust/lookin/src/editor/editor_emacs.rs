//! Emacs editor mode (editor/editor_modes_private.rs), a visual clone:
//! modeline, minibuffer, prefix keys and commands.

#![forbid(unsafe_code)]

use crate::code::code_nav::{code_nav_back, code_nav_forward, code_nav_goto_definition, CodeNavMessageFunc};
use crate::code::code_problems::{code_problems_show, code_problems_step};
use crate::code::code_refs_find::code_refs_find;
use crate::code::code_symbols::code_symbols_show;
use crate::code::code_workspace_symbols::code_workspace_symbols_show;
use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_types::App;
use crate::core::app_types::EditorTab;
use crate::core::app_types::Tab;
use crate::core::nav_keys;
use crate::core::nav_keys::NavAction;
use crate::core::vfs::vfs_file_test;
use crate::core::view_modes::EditorMode;
use crate::editor::editor::{
    editor_close, editor_close_other_views, editor_set_mode, editor_split_tab, editor_toggle_line_numbers,
};
use crate::editor::editor_defs::{tab_alive, EditorMoveDirection};
use crate::editor::editor_emacs_area::places;
use crate::editor::editor_emacs_base::*;
use crate::editor::editor_emacs_commands::{command_names, key_name, run_bound, run_named};
use crate::editor::editor_emacs_edit::{delete_chars, insert_repeated};
use crate::editor::editor_emacs_history::{history_add, history_step};
use crate::editor::editor_emacs_isearch::{
    isearch_key, isearch_query, isearch_start, isearch_typed, run_motion, IsearchKey,
};
use crate::editor::editor_emacs_macro::{
    macro_abort, macro_play, macro_played, macro_record, macro_recording, macro_start, macro_stop, KeyPress,
};
use crate::editor::editor_emacs_move::{leave_mark, line_indent, move_step};
use crate::editor::editor_emacs_rect_mode::{jump_point, rectangle_after_key, rectangle_key, rectangle_show};
use crate::editor::editor_emacs_replace::{
    replace_ask, replace_find_typed, replace_forget, replace_key, replace_rep_typed,
};
use crate::editor::editor_modes::{bar_clip, editor_modes_handle_key, editor_save_tab_as};
use crate::editor::editor_modes_private::{EditorModeState, EmacsMiniMode, EmacsPrefix};
use crate::editor::editor_mx::editor_mx_is_code;
use crate::editor::editor_save::{editor_named_path, editor_save_soon};
use crate::editor::editor_watch::{editor_watch_check_tab, editor_watch_reload_tab};
use crate::games::editor_dunnet::editor_dunnet_open;
use crate::gdk::ascii;
use crate::search::quick_open::quick_open_show;
use gtk4::ffi as gtk;
use gtk4::gdk::{Key, ModifierType};
use gtk4::glib::translate::IntoGlib;
use gtk4::prelude::*;
use std::rc::Rc;

/// C-u 0 C-x e plays it no more than that
const MACRO_MAX: i32 = 10_000;

fn message_fn() -> CodeNavMessageFunc {
    Some(EditorTab::mode_message)
}

/// The file name of a tab as shown (its name, else its path)
fn name_or_path(tab: &Tab) -> String {
    tab.name().or_else(|| tab.path()).map(|n| String::from_utf8_lossy(&n).into_owned()).unwrap_or_default()
}

/// M-x command names offered by Tab completion, with those of
/// editor_emacs_commands
const MX_COMMANDS: [&str; 31] = [
    "auto-revert-mode",
    "display-line-numbers-mode",
    "dunnet",
    "flymake-show-buffer-diagnostics",
    "goto-line",
    "imenu-list",
    "isearch-backward-regexp",
    "isearch-forward-regexp",
    "lsp-execute-code-action",
    "lsp-find-implementation",
    "lsp-find-type-definition",
    "lsp-format-buffer",
    "lsp-format-region",
    "lsp-rename",
    "notepad-mode",
    "org-mode",
    "query-replace",
    "query-replace-regexp",
    "redo",
    "revert-buffer",
    "save-buffer",
    "set-justification-center",
    "set-justification-full",
    "set-justification-left",
    "set-justification-right",
    "text-mode",
    "toggle-truncate-lines",
    "undo",
    "vim-mode",
    "visual-line-mode",
    "write-file",
];

/// M-x: the command names completed
fn emacs_ask_command(tab: &Tab) {
    tab.emacs_open_minibuffer(EmacsMiniMode::Mx, "M-x ", "");
    let mut names: Vec<String> = MX_COMMANDS.iter().copied().chain(command_names()).map(str::to_string).collect();
    tab.org_add_command_names(&mut names);
    names.sort(); // byte order, as g_strcmp0()
    tab.emacs_prompt_set_completions(names, false);
}

/// C-x C-w: the file name asked, the buffer's file as the user knows it
/// ("server:~/a.txt" on a mounted machine)
fn emacs_ask_write_file(tab: &Tab) {
    let shown = tab
        .path()
        .zip(tab.app.get())
        .map(|(p, app)| String::from_utf8_lossy(&crate::core::remote_path::display(app, &p)).into_owned());
    tab.emacs_open_minibuffer(EmacsMiniMode::WriteFile, "Write file: ", &shown.unwrap_or_default());
}

/// Answered yes: the first character after blanks is y or Y
fn answered_yes(text: Option<&str>) -> bool {
    matches!(text.unwrap_or_default().trim_start_matches([' ', '\t']).chars().next(), Some('y' | 'Y'))
}

/// Save the tab's file (the last focused editor) and say so once written
fn save_now(tab: &Tab) {
    let Some(app) = tab.app.get() else { return };
    app.set_last_focused(Some(tab));
    let path = tab.path().map(|p| String::from_utf8_lossy(&p).into_owned()).unwrap_or_default();
    let wrote = format!("Wrote {path}");
    editor_save_soon(app, false, move |tab, ok| {
        tab.emacs_echo(if ok { &wrote } else { "Not saved" });
    });
    if tab.watch_is_saving() {
        tab.emacs_echo(&format!("Saving file {path}..."));
    }
}

fn emacs_confirm_save_cb(tab: &Tab, text: Option<&str>, _data: Option<&str>) {
    if answered_yes(text) {
        save_now(tab);
    } else {
        tab.emacs_echo("Save cancelled");
    }
}

/// Save the tab as path, which it now edits (a failure is said)
fn save_as(tab: &Tab, path: &str) {
    let Some(app) = tab.app.get() else { return };
    editor_save_tab_as(app, tab, path.as_bytes());
}

/// C-x C-w answered: another file that exists is not overwritten unasked
fn write_file(tab: &Tab, name: &str) {
    let Some(app) = tab.app.get().filter(|_| !name.is_empty()) else { return };
    let path = editor_named_path(app, tab, name.as_bytes());
    // One this program cannot name (or a remote folder not opened): as typed, the save says why
    let Some(path) = path.and_then(|p| String::from_utf8(p).ok()) else { return save_as(tab, name) };
    let exists = vfs_file_test(path.as_bytes(), gtk4::glib::ffi::G_FILE_TEST_EXISTS as i32);
    if exists && tab.path().as_deref() != Some(path.as_bytes()) {
        let answered: Rc<dyn Fn(&Tab, Option<&str>, Option<&str>)> = Rc::new(|tab, text, path| match path {
            Some(path) if answered_yes(text) => save_as(tab, path),
            _ => tab.emacs_echo("Canceled"),
        });
        tab.emacs_prompt(&format!("File {name} exists; overwrite? (y/n) "), "", Some(answered), Some(path));
        return;
    }
    save_as(tab, &path);
}

fn emacs_save_buffer(tab: &Tab) {
    if tab.path().is_none() {
        tab.emacs_open_minibuffer(EmacsMiniMode::WriteFile, "Write file: ", "");
        return;
    }
    let mut removed = false;
    if tab.watch_disk_changed(Some(&mut removed)) {
        let name = name_or_path(tab);
        let prompt = if removed {
            format!("{name} removed on disk; really save the buffer? (y/n) ")
        } else {
            format!("{name} changed on disk; really save the buffer? (y/n) ")
        };
        tab.emacs_prompt(&prompt, "", Some(std::rc::Rc::new(emacs_confirm_save_cb)), None);
        return;
    }
    save_now(tab);
}

fn reload(tab: &Tab) {
    let Some(app) = tab.app.get() else { return };
    if let Err(err) = editor_watch_reload_tab(app, tab, true) {
        tab.emacs_echo(&err);
    }
}

fn emacs_confirm_revert_cb(tab: &Tab, text: Option<&str>, _data: Option<&str>) {
    if answered_yes(text) {
        reload(tab);
    } else {
        tab.emacs_echo("Revert cancelled");
    }
}

fn emacs_revert_buffer(tab: &Tab) {
    if tab.path().is_none() {
        tab.emacs_echo("Buffer does not seem to be associated with any file");
        return;
    }
    if tab.is_unsaved() {
        let prompt = format!("Revert buffer from file {}? (y/n) ", name_or_path(tab));
        tab.emacs_prompt(&prompt, "", Some(std::rc::Rc::new(emacs_confirm_revert_cb)), None);
        return;
    }
    reload(tab);
}

fn align(tab: &Tab, just: gtk::GtkJustification, msg: &str) {
    tab.align_text(just, 80);
    tab.emacs_echo(msg);
    tab.emacs_close_minibuffer();
}

/// M-x: the command typed (lower case, stripped)
fn run_mx(tab: &Tab, text: &str) {
    let lower = text.to_ascii_lowercase();
    let cmd = lower.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')); // g_strstrip()
    let Some(app) = tab.app.get() else { return };
    if cmd == "dunnet" {
        tab.emacs_close_minibuffer();
        editor_dunnet_open(app);
    } else if cmd == "org-mode" || cmd == "text-mode" {
        // Major modes: Org-mode, or plain Emacs editing even for a .org file
        let org = cmd.starts_with('o');
        tab.text_mode.set(!org);
        editor_set_mode(app, tab, if org { EditorMode::Orgmode } else { EditorMode::Emacs });
        tab.org_reset_visibility();
        tab.emacs_echo(if org { "Org-mode enabled" } else { "Text mode enabled" });
    } else if editor_mx_is_code(cmd.as_bytes()) {
        tab.emacs_close_minibuffer();
        tab.mx_run_code(cmd.as_bytes());
    } else if cmd == "goto-line" {
        tab.emacs_open_minibuffer(EmacsMiniMode::GotoLine, "Goto line: ", "");
    } else if cmd == "query-replace" || cmd == "query-replace-regexp" {
        replace_ask(tab, cmd.ends_with("regexp"));
    } else if cmd == "isearch-forward-regexp" || cmd == "isearch-backward-regexp" {
        tab.emacs_close_minibuffer();
        isearch_start(tab, cmd.contains("forward"), true);
    } else if cmd == "save-buffer" {
        tab.emacs_close_minibuffer();
        emacs_save_buffer(tab);
    } else if cmd == "revert-buffer" {
        tab.emacs_close_minibuffer();
        emacs_revert_buffer(tab);
    } else if cmd == "auto-revert-mode" {
        let on = get(tab, |s| {
            s.emacs_auto_revert = !s.emacs_auto_revert;
            s.emacs_auto_revert
        });
        tab.emacs_close_minibuffer();
        tab.emacs_echo(if on {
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
    } else if cmd.starts_with("org-") && tab.is_org() {
        tab.emacs_close_minibuffer();
        if !tab.org_command(cmd) {
            tab.emacs_echo(&format!("[Undefined command: {cmd}]"));
        }
    } else if cmd == "visual-line-mode" || cmd == "toggle-truncate-lines" {
        let wrap = tab.toggle_wrap();
        tab.emacs_echo(if wrap { "Visual-Line mode enabled" } else { "Visual-Line mode disabled" });
        tab.emacs_close_minibuffer();
    } else if cmd == "display-line-numbers-mode" {
        // display-line-numbers-mode
        editor_toggle_line_numbers(app, Some(tab));
        tab.emacs_close_minibuffer();
    } else if cmd == "undo" {
        if let Some(b) = tab.buffer() {
            b.undo();
        }
        tab.emacs_echo("Undo!");
        tab.emacs_close_minibuffer();
    } else if cmd == "redo" || cmd == "undo-redo" {
        if let Some(b) = tab.buffer() {
            b.redo();
        }
        tab.emacs_echo("Redo!");
        tab.emacs_close_minibuffer();
    } else if command_names().any(|n| n == cmd) {
        tab.emacs_close_minibuffer();
        run_named(tab, cmd);
    } else {
        tab.emacs_echo(&format!("[Undefined command: {text}]"));
        tab.emacs_close_minibuffer();
    }
}

fn on_emacs_mb_entry_activate(tab: &Tab) {
    let text = isearch_query(tab);
    if let Some(p) = mb_prompt(tab).filter(|_| !is_isearch(tab)) {
        history_add(&p.text(), &text);
    }
    match get(tab, |s| s.emacs_mini_mode) {
        EmacsMiniMode::Callback => {
            // Take the callback before closing: it may open another prompt
            let (cb, data) = get(tab, |s| (s.emacs_prompt_cb.take(), s.emacs_prompt_data.take()));
            tab.emacs_close_minibuffer();
            if let Some(cb) = cb {
                cb(tab, Some(&text), data.as_deref());
            }
        }
        EmacsMiniMode::IsearchFwd | EmacsMiniMode::IsearchBwd => tab.emacs_isearch_exit(true),
        EmacsMiniMode::WriteFile => {
            tab.emacs_close_minibuffer();
            write_file(tab, &text);
        }
        EmacsMiniMode::GotoLine => {
            goto_line(tab, crate::glib::atoi(text.as_bytes()));
            tab.emacs_close_minibuffer();
        }
        EmacsMiniMode::QueryReplaceFind => replace_find_typed(tab, &text),
        EmacsMiniMode::QueryReplaceRep => replace_rep_typed(tab, &text),
        EmacsMiniMode::Mx => run_mx(tab, &text),
        _ => tab.emacs_close_minibuffer(),
    }
}

fn on_emacs_mb_entry_changed(tab: &Tab) {
    if is_isearch(tab) {
        isearch_typed(tab);
        return;
    }
    if get(tab, |s| s.emacs_mini_mode) != EmacsMiniMode::None {
        if let Some(echo) = mb_echo(tab) {
            echo.set_visible(false); // typing hides the completion list
        }
    }
}

/// Tab in the minibuffer: complete to the longest common prefix of the
/// candidates and list them when several remain
fn emacs_complete(tab: &Tab) {
    let (all, word) = get(tab, |s| (s.emacs_completions.clone().unwrap_or_default(), s.emacs_complete_word));
    if all.is_empty() {
        tab.emacs_minibuffer_hint("[No completions]");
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
        tab.emacs_minibuffer_hint("[No match]");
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
        tab.emacs_minibuffer_hint("[Sole completion]");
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
        tab.emacs_minibuffer_hint(&String::from_utf8_lossy(&list));
    }
}

/// Keys of the minibuffer entry: Tab completes (GTK would move the focus
/// away), C-g / Escape quit
fn on_emacs_mb_key_press(tab: &Tab, keyval: Key, state: ModifierType) -> bool {
    macro_record(keyval, state);
    let ctrl = state.contains(ModifierType::CONTROL_MASK);
    if is_isearch(tab) {
        return match isearch_key(tab, keyval, state) {
            IsearchKey::Used => true,
            IsearchKey::Entry => false,
            IsearchKey::Run(_) if ctrl && keyval.to_lower() == Key::u => {
                set(tab, |s| s.emacs_universal_arg = true);
                argument_start(tab);
                true
            }
            IsearchKey::Run(motion) => {
                if !tab.emacs_handle_key(keyval, state) && motion {
                    run_motion(tab, keyval, false);
                }
                true
            }
        };
    }
    if get(tab, |s| s.emacs_mini_mode) == EmacsMiniMode::Query {
        // Any other command key ends the replacement and runs
        return if replace_key(tab, keyval, state) { true } else { tab.emacs_handle_key(keyval, state) };
    }
    if keyval == Key::Escape || (ctrl && (keyval == Key::g || keyval == Key::G)) {
        tab.emacs_close_minibuffer();
        tab.emacs_echo("Quit");
        return true;
    }
    // M-p / M-n, Up / Down: the answers given before
    let alt = state.contains(ModifierType::ALT_MASK);
    let older = (alt && keyval.to_lower() == Key::p) || keyval == Key::Up;
    if older || (alt && keyval.to_lower() == Key::n) || keyval == Key::Down {
        if let (Some(p), Some(entry)) = (mb_prompt(tab), mb_entry(tab)) {
            if let Some(answer) = history_step(&p.text(), &entry.text(), older) {
                entry.set_text(&answer);
                entry.set_position(-1);
            }
        }
        return true;
    }
    if keyval == Key::Tab || keyval == Key::ISO_Left_Tab || keyval == Key::KP_Tab {
        if !ctrl && !state.contains(ModifierType::ALT_MASK) {
            emacs_complete(tab);
        }
        return true;
    }
    false
}

// ---------------------------------------------------------------------------
// The bars
// ---------------------------------------------------------------------------

fn label_with_class(text: &str, class: &str) -> gtk4::Label {
    let l = gtk4::Label::new(Some(text));
    l.add_css_class(class);
    l
}

impl EditorTab {
    /// Build the Emacs bars of tab (an editor tab), stored in st, its mode
    /// state
    pub fn emacs_build_ui(self: &Rc<Self>, st: &mut EditorModeState) {
        use gtk4::pango::EllipsizeMode;
        crate::gtk_glue::adopt();
        let emacs_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);

        // Modeline
        let modeline = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        modeline.add_css_class("emacs-modeline");

        let status = label_with_class("-U:--- ", "emacs-modeline-status");
        let name = self.name().map_or("*scratch*".into(), |n| String::from_utf8_lossy(&n).into_owned());
        let bufname = label_with_class(&name, "emacs-modeline-bufname");

        let modes = label_with_class("  (Text Fill)  ", "emacs-modeline-mode");
        modes.set_cursor_from_name(Some("pointer"));
        let ml_click = gtk4::GestureClick::new();
        let weak = Rc::downgrade(self);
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

        let ml_dash =
            gtk4::Label::new(Some("--------------------------------------------------------------------------------"));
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
            if weak.upgrade().is_some_and(|tab| on_emacs_mb_key_press(&tab, keyval, state)) {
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
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

/// C-l (recenter-top-bottom): put the cursor line in the middle of the
/// window, then at the top, then at the bottom on repeated presses
fn emacs_recenter(tab: &Tab) {
    let (Some(view), Some(b)) = (tab.view(), tab.buffer()) else { return };
    let Some(adj) = tab.scroll().map(|s| s.vadjustment()) else { return };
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
    set(tab, |s| s.emacs_universal_arg = false);
    argument_end(tab);
    let (Some(keys), Some(b)) = (macro_play(), tab.buffer()) else {
        return tab.emacs_echo("No kbd macro has been defined");
    };
    // One undo step, unless the macro undoes (C-/ C-_ C-? M-_, C-x u)
    let undoes = keys.iter().any(|&(k, state)| {
        state.intersects(ModifierType::CONTROL_MASK | ModifierType::ALT_MASK)
            && matches!(key_char(k), Some('/' | '_' | '?'))
    }) || keys.windows(2).any(|k| {
        k[0].0.to_lower() == Key::x
            && k[0].1.contains(ModifierType::CONTROL_MASK)
            && k[1].0.to_lower() == Key::u
            && !k[1].1.contains(ModifierType::CONTROL_MASK)
    });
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
fn play_key(tab: &Tab, (keyval, state): KeyPress) {
    let plain = !state.intersects(ModifierType::CONTROL_MASK | ModifierType::ALT_MASK);
    let typed = key_char(keyval).filter(|_| plain);
    if let (true, Some(entry)) = (get(tab, |s| s.emacs_mini_mode) != EmacsMiniMode::None, mb_entry(tab)) {
        if on_emacs_mb_key_press(tab, keyval, state) {
            return;
        }
        let mut at = entry.position();
        if typed == Some('\n') {
            on_emacs_mb_entry_activate(tab);
        } else if let Some(c) = typed {
            entry.insert_text(&c.to_string(), &mut at);
            entry.set_position(at);
        } else if keyval == Key::BackSpace && at > 0 {
            entry.delete_text(at - 1, at);
        }
        return;
    }
    let (Some(app), Some(view)) = (tab.app.get(), tab.view()) else { return };
    if editor_modes_handle_key(app, tab, keyval, 0, state) {
        return;
    }
    let shift = state.contains(ModifierType::SHIFT_MASK);
    if typed == Some('\n') {
        let auto = view.has_property("auto-indent") && view.property::<bool>("auto-indent");
        let indent = if auto { line_indent(tab) } else { String::new() };
        view.emit_insert_at_cursor(&format!("\n{indent}"));
    } else if let Some(c) = typed {
        view.emit_insert_at_cursor(&c.to_string());
    } else if keyval == Key::BackSpace {
        view.emit_backspace();
    } else if keyval == Key::Delete {
        view.emit_delete_from_cursor(gtk4::DeleteType::Chars, 1);
    } else {
        run_motion(tab, keyval, shift);
    }
}

/// The C-x keys
fn ctrl_x_key(tab: &Tab, keyval: Key, state: ModifierType, ctrl: bool, alt: bool) -> bool {
    tab.emacs_echo("");
    match key_char(keyval).filter(|_| !ctrl && !alt) {
        Some('(') => macro_start(tab),
        Some(')') => macro_stop(tab, 2),
        Some('e') => play_macro(tab, 2),
        Some('r') => {
            set(tab, |s| s.emacs_prefix = EmacsPrefix::CtrlXR);
            tab.emacs_echo("C-x r-");
        }
        _ => return ctrl_x_command(tab, keyval, state, ctrl, alt),
    }
    true
}

fn ctrl_x_command(tab: &Tab, keyval: Key, state: ModifierType, ctrl: bool, alt: bool) -> bool {
    let is_key = |a: Key, b: Key| keyval == a || keyval == b;
    let Some(app) = tab.app.get() else { return false };
    if run_bound(tab, &format!("C-x {}", key_name(keyval, state))) {
        return true;
    }
    if ctrl && is_key(Key::s, Key::S) && tab.path().is_some() {
        emacs_save_buffer(tab);
        return true;
    } // C-x C-s without a file: asks for one, as C-x C-w
    if ctrl && (is_key(Key::w, Key::W) || is_key(Key::s, Key::S)) {
        emacs_ask_write_file(tab);
        return true;
    }
    if is_key(Key::u, Key::U) {
        if let Some(b) = tab.buffer() {
            b.undo();
        }
        tab.emacs_echo("Undo!");
        return true;
    }
    if is_key(Key::h, Key::H) {
        if let Some(b) = tab.buffer() {
            let (s, e) = b.bounds();
            set_mark(tab, &e);
            set(tab, |s| s.emacs_mark_active = true);
            move_point(tab, &s);
        }
        tab.emacs_echo("Mark set (buffer)");
        return true;
    }
    if ctrl && is_key(Key::c, Key::C) {
        editor_close(app, tab);
        return true;
    }
    // Windows: split below / to the right (a second view of the file),
    // delete this one, keep only this one (the other views of the file)
    if !ctrl && !alt && is_key(Key::_2, Key::_3) {
        tab.emacs_echo("");
        editor_split_tab(
            app,
            Some(tab),
            if keyval == Key::_3 { EditorMoveDirection::Right } else { EditorMoveDirection::Down },
        );
        return true;
    }
    if !ctrl && !alt && keyval == Key::_0 {
        editor_close(app, tab);
        return true;
    }
    if !ctrl && !alt && keyval == Key::_1 {
        tab.emacs_echo("");
        editor_close_other_views(app, tab);
        return true;
    }
    let action = nav_keys::nav_keys_ctrl_x(keyval, state);
    match action {
        NavAction::PanelNext => {
            // other-window: the next panel
            app_emit(app, AppEvent::FocusNextPanel);
            return true;
        }
        NavAction::TabNext | NavAction::TabPrev => {
            // next-buffer / previous-buffer: the tabs of the notebook
            tab.emacs_echo("");
            tab.step_mode(if action == NavAction::TabNext { 1 } else { -1 });
            return true;
        }
        NavAction::QuickOpen => {
            // find-file: a file of the project
            quick_open_show(app);
            return true;
        }
        _ => {}
    }
    if !ctrl && !alt && is_key(Key::k, Key::K) {
        editor_close(app, tab); // kill-buffer
        return true;
    }
    tab.emacs_echo(&format!("C-x {} is undefined", key_name(keyval, state)));
    true
}

/// M-g g: past the last line, the end; the mark stays where point was
fn goto_line(tab: &Tab, line: i32) {
    let (Some(b), Some(view)) = (tab.buffer(), tab.view()) else { return };
    leave_mark(tab, &b.iter_at_mark(&b.get_insert()));
    let line = line.max(1) - 1;
    let mut to = b.iter_at_line(line).filter(|_| line < b.line_count()).unwrap_or_else(|| b.end_iter());
    jump_point(tab, &to);
    view.scroll_to_iter(&mut to, 0.2, true, 0.0, 0.5);
    tab.update_mode_status();
}

/// The M-g keys
fn meta_g_key(tab: &Tab, keyval: Key, state: ModifierType) -> bool {
    let is_key = |a: Key, b: Key| keyval == a || keyval == b;
    let Some(app) = tab.app.get() else { return false };
    if let (true, Some(n)) = (is_key(Key::g, Key::G), argument(tab)) {
        tab.emacs_echo("");
        goto_line(tab, n);
    } else if is_key(Key::g, Key::G) {
        tab.emacs_open_minibuffer(EmacsMiniMode::GotoLine, "Goto line: ", "");
    } else if is_key(Key::i, Key::I) {
        // imenu: the symbols of the buffer
        code_symbols_show(app, tab, message_fn());
    } else if is_key(Key::s, Key::S) {
        code_workspace_symbols_show(app, Some(tab), message_fn());
    } else if is_key(Key::n, Key::N) {
        code_problems_step(app, tab, true, message_fn());
    } else if is_key(Key::p, Key::P) {
        code_problems_step(app, tab, false, message_fn());
    } else {
        tab.emacs_echo(&format!("M-g {} is undefined", key_name(keyval, state)));
    }
    true
}

impl EditorTab {
    /// The Emacs keys of the view: true when used (tab: an editor tab whose
    /// Emacs widgets are built)
    pub fn emacs_handle_key(self: &Rc<Self>, keyval: Key, state: ModifierType) -> bool {
        // Ctrl / Alt / Shift pressed alone: a prefix (C-x, M-g) waits for the
        // real key (C-x, release Ctrl, then C-s)
        if is_modifier(keyval) {
            return false;
        }
        let plain = !state.intersects(ModifierType::CONTROL_MASK | ModifierType::ALT_MASK);
        if get(self, |s| s.emacs_prefix) == EmacsPrefix::None && argument_key(self, key_char(keyval).filter(|_| plain))
        {
            return true;
        }
        next_command(self);
        let Some(b) = self.buffer().filter(|_| get(self, |s| s.emacs_mark_active)) else {
            return run_key(self, keyval, state);
        };
        // The region is active: a command that changes the text ends it
        let mut used = false;
        if changes_text(&b, || used = run_active_key(self, keyval, state)) {
            self.emacs_deactivate_mark();
        } else if !used {
            let text = !state.intersects(ModifierType::CONTROL_MASK | ModifierType::ALT_MASK);
            if keyval == Key::BackSpace || keyval == Key::Delete {
                if rectangle(self).is_some() {
                    self.emacs_deactivate_mark(); // of no size: one character
                }
                set(self, |s| s.emacs_mark_active = false); // GTK deletes the region, as Emacs
            } else if text && !is_function_key(keyval) {
                self.emacs_deactivate_mark(); // typed at point, not over the region
            }
        }
        used
    }
}

/// run_key() while the region is active: in rectangle-mark-mode it goes by
/// columns
fn run_active_key(tab: &Tab, keyval: Key, state: ModifierType) -> bool {
    let was_on = rectangle(tab).is_some();
    let first = get(tab, |s| s.emacs_prefix) == EmacsPrefix::None; // not the end of C-x C-t
    let name = if first { key_name(keyval, state) } else { String::new() };
    let before = places(tab);
    rectangle_set_moving(tab, true);
    let used = was_on && !state.contains(ModifierType::SHIFT_MASK) && rectangle_key(tab, keyval, &name);
    let used = if used {
        true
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
fn is_function_key(keyval: Key) -> bool {
    let insert = [Key::Tab, Key::ISO_Left_Tab, Key::Return, Key::KP_Enter];
    (0xfe00..=0xffff).contains(&keyval.into_glib())
        && !insert.contains(&keyval)
        && !(Key::dead_grave..=Key::dead_longsolidusoverlay).contains(&keyval)
        && !(Key::KP_Multiply..=Key::KP_9).contains(&keyval)
}

/// A prefix key (C-x, M-g, C-h), or the key after one or after M-z; None:
/// neither, the key is a command of its own
fn prefix_key(tab: &Tab, keyval: Key, state: ModifierType) -> Option<bool> {
    let ctrl = state.contains(ModifierType::CONTROL_MASK);
    let alt = state.contains(ModifierType::ALT_MASK);
    let is_key = |a: Key, b: Key| keyval == a || keyval == b;

    // The character M-z or quoted-insert waits for (C-j, C-l...: the control character)
    if get(tab, |s| s.emacs_prefix) == EmacsPrefix::Read {
        let control = ascii(keyval.to_lower()).filter(|c| ctrl && c.is_ascii_lowercase()).map(|c| char::from(c - 0x60));
        char_read(tab, control.or(key_char(keyval).filter(|_| !ctrl && !alt)));
        return Some(true);
    }

    // Emacs Prefix C-x
    if ctrl && is_key(Key::x, Key::X) && get(tab, |s| s.emacs_prefix) != EmacsPrefix::CtrlX {
        set(tab, |s| s.emacs_prefix = EmacsPrefix::CtrlX);
        tab.emacs_echo("C-x-");
        return Some(true);
    }

    // Emacs Prefix M-g
    if alt && is_key(Key::g, Key::G) {
        set(tab, |s| s.emacs_prefix = EmacsPrefix::MetaG);
        tab.emacs_echo("M-g-");
        return Some(true);
    }

    // Emacs Prefix C-h (help)
    if ctrl && !alt && is_key(Key::h, Key::H) && get(tab, |s| s.emacs_prefix) == EmacsPrefix::None {
        set(tab, |s| s.emacs_prefix = EmacsPrefix::CtrlH);
        tab.emacs_echo("C-h-");
        return Some(true);
    }
    if get(tab, |s| s.emacs_prefix) == EmacsPrefix::CtrlH {
        set(tab, |s| s.emacs_prefix = EmacsPrefix::None);
        if keyval == Key::period {
            // display-local-help: what the identifier at point is
            tab.code_help_show();
        } else {
            tab.emacs_echo("C-h: no help command for this key (C-h . describes the symbol at point)");
        }
        return Some(true);
    }

    // Resolve C-x combinations
    if get(tab, |s| s.emacs_prefix) == EmacsPrefix::CtrlX {
        set(tab, |s| s.emacs_prefix = EmacsPrefix::None);
        return Some(ctrl_x_key(tab, keyval, state, ctrl, alt));
    }

    if get(tab, |s| s.emacs_prefix) == EmacsPrefix::CtrlXR {
        set(tab, |s| s.emacs_prefix = EmacsPrefix::None);
        tab.emacs_echo("");
        let name = format!("C-x r {}", key_name(keyval, state));
        if !run_bound(tab, &name) {
            tab.emacs_echo(&format!("{name} is undefined"));
        }
        return Some(true);
    }

    // Resolve M-g combinations
    if get(tab, |s| s.emacs_prefix) == EmacsPrefix::MetaG {
        set(tab, |s| s.emacs_prefix = EmacsPrefix::None);
        return Some(meta_g_key(tab, keyval, state));
    }
    None
}

/// The keyboard macro: F3 records, F4 ends or plays, e plays it again
fn macro_key(tab: &Tab, keyval: Key) -> bool {
    if keyval == Key::F3 {
        macro_start(tab);
        return true;
    }
    if keyval == Key::F4 {
        if macro_recording() {
            macro_stop(tab, 1)
        } else {
            play_macro(tab, 1)
        }
        return true;
    }
    if keyval == Key::e && last_command(tab) == Command::Macro {
        play_macro(tab, 1);
        return true;
    }
    false
}

/// Plain arrows, Home and End extend the region while the mark is active
/// (GtkTextView would otherwise drop the selection)
fn region_key(tab: &Tab, b: &gtk4::TextBuffer, keyval: Key) -> bool {
    let keys = [Key::Left, Key::Right, Key::Up, Key::Down, Key::Home, Key::End, Key::Page_Up, Key::Page_Down];
    if !get(tab, |s| s.emacs_mark_active) || !keys.contains(&keyval) {
        return false;
    }
    let mut it = b.iter_at_mark(&b.get_insert());
    match keyval {
        Key::Left => {
            it.backward_cursor_position();
        }
        Key::Right => {
            it.forward_cursor_position();
        }
        Key::Up | Key::Down => {
            move_step(tab, gtk4::MovementStep::DisplayLines, if keyval == Key::Down { 1 } else { -1 });
            return true;
        }
        Key::Page_Up | Key::Page_Down => {
            move_step(tab, gtk4::MovementStep::Pages, if keyval == Key::Page_Down { 1 } else { -1 });
            return true;
        }
        Key::Home => it.set_line_offset(0),
        _ => {
            if !it.ends_line() {
                it.forward_to_line_end();
            }
        }
    }
    move_point(tab, &it);
    true
}

/// xref: M-. definition (C-u M-. declaration), M-? references, M-, back,
/// C-M-, forward; completion
fn code_key(app: App, tab: &Tab, keyval: Key, state: ModifierType) -> bool {
    let ctrl = state.contains(ModifierType::CONTROL_MASK);
    let alt = state.contains(ModifierType::ALT_MASK);
    let is_key = |a: Key, b: Key| keyval == a || keyval == b;
    if alt && keyval == Key::period {
        code_nav_goto_definition(app, tab, get(tab, |s| s.emacs_universal_arg), message_fn());
        return true;
    }
    if alt && keyval == Key::question {
        // xref-find-references
        code_refs_find(app, tab, message_fn());
        return true;
    }
    if (alt && !ctrl && keyval == Key::slash) || (alt && ctrl && is_key(Key::i, Key::I)) {
        // completion-at-point (C-M-i) / dabbrev-expand (M-/)
        tab.code_complete_trigger();
        return true;
    }
    if alt && keyval == Key::comma {
        if ctrl {
            code_nav_forward(app, tab, message_fn());
        } else {
            code_nav_back(app, tab, message_fn());
        }
        return true;
    }
    false
}

/// C-SPC: the mark set at point; C-u C-SPC goes back to the mark before
fn set_mark_key(tab: &Tab, b: &gtk4::TextBuffer) {
    if get(tab, |s| s.emacs_universal_arg) {
        pop_mark(tab);
        return;
    }
    // C-SPC right after C-SPC toggles the mark without moving it
    if get(tab, |s| s.emacs_last_set_mark && s.emacs_mark.is_some()) {
        if get(tab, |s| s.emacs_mark_active) {
            tab.emacs_deactivate_mark();
            tab.emacs_echo("Mark deactivated");
        } else {
            set(tab, |s| s.emacs_mark_active = true);
            move_point(tab, &b.iter_at_mark(&b.get_insert()));
            tab.emacs_echo("Mark activated");
        }
        return;
    }
    set(tab, |s| s.emacs_last_set_mark = true);
    let it = b.iter_at_mark(&b.get_insert());
    set_mark(tab, &it);
    set(tab, |s| s.emacs_mark_active = true);
    move_point(tab, &it);
    tab.emacs_echo("Mark set");
}

fn run_key(tab: &Tab, keyval: Key, state: ModifierType) -> bool {
    let ctrl = state.contains(ModifierType::CONTROL_MASK);
    let alt = state.contains(ModifierType::ALT_MASK);
    let shift = state.contains(ModifierType::SHIFT_MASK);
    let is_key = |a: Key, b: Key| keyval == a || keyval == b;
    let Some(app) = tab.app.get() else { return false };
    let Some(b) = tab.buffer() else { return false };

    // Handle Emacs minibuffer cancel / quit
    if ctrl && is_key(Key::g, Key::G) {
        set(tab, |s| s.emacs_prefix = EmacsPrefix::None);
        if get(tab, |s| s.emacs_mark_active) {
            tab.emacs_deactivate_mark();
        }
        tab.emacs_echo("Quit");
        tab.emacs_close_minibuffer();
        replace_forget(tab);
        macro_abort();
        return true;
    }

    if let Some(taken) = prefix_key(tab, keyval, state) {
        return taken;
    }

    // *dungeon* buffer (M-x dunnet): RET runs the prompt line, C-a
    // stops after the prompt, Backspace/Delete cannot erase earlier output
    if (!alt || !is_key(Key::x, Key::X)) && tab.dunnet_is_dungeon() && tab.dunnet_handle_key(keyval, state) {
        return true;
    }

    if !ctrl && !alt && !shift && macro_key(tab, keyval) {
        return true;
    }

    // The commands by key
    if (ctrl || alt) && run_bound(tab, &key_name(keyval, state)) {
        return true;
    }
    if let (Some(n), false) = (argument(tab), ctrl || alt) {
        if keyval == Key::BackSpace {
            delete_chars(tab, -n, true);
            return true;
        }
        if let Some(c) = key_char(keyval) {
            insert_repeated(tab, c, n);
            return true;
        }
    }

    if !ctrl && !alt && !shift && region_key(tab, &b, keyval) {
        return true;
    }
    if code_key(app, tab, keyval, state) {
        return true;
    }
    if ctrl && is_key(Key::l, Key::L) {
        emacs_recenter(tab);
        return true;
    }

    if ctrl && is_key(Key::space, Key::at) {
        set_mark_key(tab, &b);
        return true;
    }
    // Undo & Redo
    if ctrl && (keyval == Key::slash || (keyval == Key::underscore && !alt)) {
        b.undo();
        tab.emacs_echo("Undo!");
        return true;
    }
    if (alt && keyval == Key::underscore) || (ctrl && keyval == Key::question) {
        b.redo();
        tab.emacs_echo("Redo!");
        return true;
    }

    // Find & Replace (I-search / Query Replace)
    if ctrl && (is_key(Key::s, Key::S) || is_key(Key::r, Key::R)) {
        let fwd = is_key(Key::s, Key::S);
        isearch_start(tab, fwd, alt || argument(tab).is_some());
        return true;
    }
    if alt && (keyval == Key::percent || (shift && keyval == Key::_5)) {
        replace_ask(tab, ctrl);
        return true;
    }

    // M-x Command Prompt
    if alt && is_key(Key::x, Key::X) {
        emacs_ask_command(tab);
        return true;
    }

    false
}

impl EditorTab {
    /// Keys of the window an Emacs tab needs: after a prefix (C-x C-t), and
    /// C-t, M-t (a new terminal, the Preferences elsewhere)
    pub fn emacs_claims_key(self: &Rc<Self>, keyval: Key, state: ModifierType) -> bool {
        let mods = state & (ModifierType::CONTROL_MASK | ModifierType::ALT_MASK | ModifierType::SHIFT_MASK);
        get(self, |s| s.emacs_prefix) != EmacsPrefix::None
            || (keyval.to_lower() == Key::t && (mods == ModifierType::CONTROL_MASK || mods == ModifierType::ALT_MASK))
    }
}
