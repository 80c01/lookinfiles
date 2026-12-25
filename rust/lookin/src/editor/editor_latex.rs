//! LaTeX keys of the editor tabs of .tex, .ltx, .sty and .cls files
//! (editor/editor_modes_private.rs, docs/keyboard.md "LaTeX"): commands
//! and environments inserted around the selection, Enter closing an open
//! \begin, moves between \begin and \end, and the linked names of a
//! \begin{name} and its \end{name}.

#![forbid(unsafe_code)]

use crate::code::code_symbol::code_lang_from_name;
use crate::code::code_symbol::CodeLang;
use crate::core::app_types::{EditorTab, Tab};
use crate::core::view_modes::EditorMode;
use crate::editor::editor_defs::{app_window, tab_buffer, tab_path, tab_view};
use crate::editor::editor_emacs::emacs_prompt;
use crate::editor::editor_fold::editor_fold_emacs_prefix;
use crate::editor::editor_modes::mode_message;
use crate::editor::editor_modes_private::{mode_state, with_state, EMACS_MINI_NONE, EMACS_PREFIX_NONE};
use crate::editor::editor_vim::vim_is_inserting;
use crate::gdk::to_lower;
use crate::gettext::tr;
use crate::gtk_glue::{connect_edited_after, rust_data, set_rust_data, take_rust_data};
use crate::latex::latex_edit;
use crate::widgets::dialog::AppDialog;
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{TextBuffer, TextIter, TextMark};
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

const VIEW_KEY: &str = "editor-latex";
/// One level of indentation inside a new environment (as Tab indents)
const INDENT_UNIT: &str = "    ";

use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};

/// The keys typed before a LaTeX command
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum LatexPrefix {
    None,
    /// Emacs C-c
    CtrlC,
    /// Emacs C-c C-f (font commands)
    CtrlCF,
}

/// State of one editor view (its data VIEW_KEY)
struct LatexView {
    tab: Weak<EditorTab>,
    buffer: TextBuffer,
    // The name being typed in a \begin / \end, and its partner's
    own: NameMarks,
    other: NameMarks,
    linked: Cell<bool>,
    prefix: Cell<LatexPrefix>,
}

/// The marks around the name of a \begin or an \end, once made
#[derive(Default)]
struct NameMarks(RefCell<Option<(TextMark, TextMark)>>);

impl NameMarks {
    fn get(&self) -> Option<(TextMark, TextMark)> {
        self.0.borrow().clone()
    }

    /// Put the marks around s and e
    fn set(&self, b: &TextBuffer, s: &TextIter, e: &TextIter) {
        if let Some((start, end)) = self.get() {
            b.move_mark(&start, s);
            b.move_mark(&end, e);
        } else {
            let marks = (b.create_mark(None, s, true), b.create_mark(None, e, false));
            self.0.replace(Some(marks));
        }
    }

    /// Where the name is (None: no marks yet)
    fn range(&self, b: &TextBuffer) -> Option<(TextIter, TextIter)> {
        self.get().map(|(s, e)| (b.iter_at_mark(&s), b.iter_at_mark(&e)))
    }
}

impl Drop for LatexView {
    fn drop(&mut self) {
        for (start, end) in [&self.own, &self.other].into_iter().filter_map(NameMarks::get) {
            for mark in [start, end] {
                if !mark.is_deleted() {
                    self.buffer.delete_mark(&mark);
                }
            }
        }
    }
}

/// The partner is being renamed (the views of a file share its buffer)
static MIRRORING: AtomicBool = AtomicBool::new(false);
/// An undo or a redo replays edits: their partners' edits come with them
static REPLAYING: AtomicI32 = AtomicI32::new(0);
/// Names offered next by the prompts
// The names answered last (the defaults of the next prompts)
static LAST_ENV: std::sync::Mutex<Option<Vec<u8>>> = std::sync::Mutex::new(None);
static LAST_COMMAND: std::sync::Mutex<Option<Vec<u8>>> = std::sync::Mutex::new(None);

fn is_latex(tab: &Tab) -> bool {
    let Some(path) = tab_path(tab) else { return false };
    if code_lang_from_name(&path) != CodeLang::Latex {
        return false;
    }
    let ext = path.iter().rposition(|&c| c == b'.').map(|d| &path[d..]);
    !ext.is_some_and(|e| e.eq_ignore_ascii_case(b".bib"))
}

/// The LaTeX state of the tab's view
fn view_of(tab: &Tab) -> Option<Rc<LatexView>> {
    rust_data(&tab.view.get()?, VIEW_KEY)
}

fn buffer_of(tab: &Tab) -> TextBuffer {
    tab.buffer.get().expect("the tab's buffer")
}

// ---------------------------------------------------------------------------
// Text and places
// ---------------------------------------------------------------------------

/// The whole text, pictures kept (U+FFFC) so that offsets match the iters
fn buffer_text(buffer: &TextBuffer) -> String {
    let (s, e) = buffer.bounds();
    buffer.slice(&s, &e, true).into()
}

/// The byte of text at the character offset of it
fn byte_of(text: &str, it: &TextIter) -> usize {
    text.char_indices().nth(it.offset().max(0) as usize).map_or(text.len(), |(i, _)| i)
}

/// The iterator at the byte of text (characters counted up to it)
fn iter_at_byte(buffer: &TextBuffer, text: &str, byte: usize) -> TextIter {
    let b = &text.as_bytes()[..byte.min(text.len())];
    buffer.iter_at_offset(b.iter().filter(|&&c| c & 0xC0 != 0x80).count() as i32)
}

fn cursor_iter(buffer: &TextBuffer) -> TextIter {
    buffer.iter_at_mark(&buffer.get_insert())
}

/// The white space starting the line of it
fn line_indent(it: &TextIter) -> String {
    let mut s = *it;
    s.set_line_offset(0);
    let mut e = s;
    while !e.ends_line() && (e.char() == ' ' || e.char() == '\t') {
        e.forward_char();
    }
    s.slice(&e).into()
}

/// g_ascii_isspace()
fn ascii_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')
}

fn blank_slice(s: &TextIter, e: &TextIter) -> bool {
    s.slice(e).trim_matches(ascii_space).is_empty()
}

/// Only white space from the start of the line of it up to it
fn blank_before(it: &TextIter) -> bool {
    let mut s = *it;
    s.set_line_offset(0);
    blank_slice(&s, it)
}

fn blank_after(it: &TextIter) -> bool {
    let mut e = *it;
    if !e.ends_line() {
        e.forward_to_line_end();
    }
    blank_slice(it, &e)
}

fn place_cursor(tab: &Tab, it: &TextIter) {
    let b = buffer_of(tab);
    b.place_cursor(it);
    if let Some(view) = tab_view(tab) {
        view.scroll_mark_onscreen(&b.get_insert());
    }
}

fn insert(b: &TextBuffer, it: &mut TextIter, text: &[u8]) {
    b.insert(it, &String::from_utf8_lossy(text));
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// \name{selection}, or \name{} with the cursor between the braces
fn wrap_command(tab: &Tab, name: &[u8]) {
    let b = buffer_of(tab);
    b.begin_user_action();
    if let Some((mut s, mut e)) = b.selection_bounds() {
        let sel = s.slice(&e);
        let mut text = b"\\".to_vec();
        text.extend_from_slice(name);
        text.push(b'{');
        text.extend_from_slice(sel.as_bytes());
        text.push(b'}');
        b.delete(&mut s, &mut e);
        insert(&b, &mut s, &text);
        place_cursor(tab, &s);
    } else {
        let mut s = cursor_iter(&b);
        let mut text = b"\\".to_vec();
        text.extend_from_slice(name);
        text.extend_from_slice(b"{}");
        insert(&b, &mut s, &text);
        s.backward_char();
        place_cursor(tab, &s);
    }
    b.end_user_action();
}

/// The lines of the selection inside \begin{name} ... \end{name}, indented;
/// without a selection, an empty environment at the cursor
fn insert_env(tab: &Tab, name: &[u8]) {
    let b = buffer_of(tab);
    b.begin_user_action();
    if let Some((mut s, mut e)) = b.selection_bounds() {
        s.set_line_offset(0);
        if e.starts_line() && e > s {
            e.backward_char();
        }
        if !e.ends_line() {
            e.forward_to_line_end();
        }
        let indent = line_indent(&s);
        let ind = indent.as_bytes();
        let body = s.slice(&e);
        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(ind);
        out.extend_from_slice(b"\\begin{");
        out.extend_from_slice(name);
        out.extend_from_slice(b"}\n");
        for l in body.as_bytes().split(|&c| c == b'\n') {
            if !l.is_empty() {
                out.extend_from_slice(INDENT_UNIT.as_bytes());
            }
            out.extend_from_slice(l);
            out.push(b'\n');
        }
        out.extend_from_slice(ind);
        out.extend_from_slice(b"\\end{");
        out.extend_from_slice(name);
        out.push(b'}');
        b.delete(&mut s, &mut e);
        let at = b.create_mark(None, &s, true);
        insert(&b, &mut s, &out);
        let mut s = b.iter_at_mark(&at);
        b.delete_mark(&at);
        if !s.ends_line() {
            s.forward_to_line_end();
        }
        place_cursor(tab, &s);
    } else {
        let mut s = cursor_iter(&b);
        let indent = line_indent(&s);
        let ind = indent.as_bytes();
        let break_before = !blank_before(&s);
        let break_after = !blank_after(&s);
        let mut out: Vec<u8> = Vec::new();
        if break_before {
            out.push(b'\n');
            out.extend_from_slice(ind);
        }
        out.extend_from_slice(b"\\begin{");
        out.extend_from_slice(name);
        out.extend_from_slice(b"}\n");
        out.extend_from_slice(ind);
        out.extend_from_slice(INDENT_UNIT.as_bytes());
        let inner = out.len();
        out.push(b'\n');
        out.extend_from_slice(ind);
        out.extend_from_slice(b"\\end{");
        out.extend_from_slice(name);
        out.push(b'}');
        if break_after {
            out.push(b'\n');
            out.extend_from_slice(ind);
        }
        let chars = String::from_utf8_lossy(&out[..inner]).chars().count() as i32;
        let offset = s.offset() + chars;
        insert(&b, &mut s, &out);
        place_cursor(tab, &b.iter_at_offset(offset));
    }
    b.end_user_action();
}

/// Enter after an open \begin{name}: the new line, then \end{name}
fn close_on_enter(tab: &Tab) -> bool {
    let b = buffer_of(tab);
    if b.has_selection() {
        return false;
    }
    let mut cur = cursor_iter(&b);
    let text = buffer_text(&b);
    let Some(name) = latex_edit::env_to_close(text.as_bytes(), byte_of(&text, &cur)) else { return false };
    let indent = line_indent(&cur);
    let ind = indent.as_bytes();
    let mut inner = b"\n".to_vec();
    inner.extend_from_slice(ind);
    inner.extend_from_slice(if ind.contains(&b'\t') { b"\t" } else { INDENT_UNIT.as_bytes() });
    let mut end = b"\n".to_vec();
    end.extend_from_slice(ind);
    end.extend_from_slice(b"\\end{");
    end.extend_from_slice(&name);
    end.push(b'}');
    b.begin_user_action();
    insert(&b, &mut cur, &inner);
    let at = b.create_mark(None, &cur, true);
    insert(&b, &mut cur, &end);
    let cur = b.iter_at_mark(&at);
    b.delete_mark(&at);
    place_cursor(tab, &cur);
    b.end_user_action();
    true
}

/// Emacs C-c ]: \end{name} of the environment left open around the cursor
fn close_env(tab: &Tab) {
    let b = buffer_of(tab);
    let mut cur = cursor_iter(&b);
    let text = buffer_text(&b);
    let all = text.as_bytes();
    let Some((begin, None)) = latex_edit::enclosing_env(all, byte_of(&text, &cur)) else {
        mode_message(tab, c"No open environment here");
        return;
    };
    let indent = line_indent(&iter_at_byte(&b, &text, begin.start));
    b.begin_user_action();
    if blank_before(&cur) {
        let mut ls = cur;
        ls.set_line_offset(0);
        b.delete(&mut ls, &mut cur);
    } else {
        insert(&b, &mut cur, b"\n");
    }
    let mut out = indent.into_bytes();
    out.extend_from_slice(b"\\end{");
    out.extend_from_slice(&all[begin.name_start..begin.name_end]);
    out.push(b'}');
    insert(&b, &mut cur, &out);
    place_cursor(tab, &cur);
    b.end_user_action();
}

#[derive(PartialEq, Clone, Copy)]
enum GoTo {
    Match, // the partner of the \begin / \end at the cursor, else the \begin around it
    Begin, // the \begin around the cursor (again: the one around that)
    End,   // after the \end around the cursor (again: the one around that)
}

fn go_to(tab: &Tab, wher: GoTo) {
    let b = buffer_of(tab);
    let cur = cursor_iter(&b);
    let text = buffer_text(&b);
    let all = text.as_bytes();
    let at = byte_of(&text, &cur);
    let mut dest = None;
    if let Some(tok) = latex_edit::token_at(all, at, false).filter(|_| wher == GoTo::Match) {
        dest = latex_edit::partner(all, &tok).map(|other| other.start);
    } else if let Some((begin, end)) = latex_edit::enclosing_env(all, at) {
        if wher != GoTo::End {
            dest = Some(begin.start);
        } else if end.is_some_and(|e| e.end == at) {
            // Already there: the end of the environment around this one
            if let Some((_, Some(outer))) = latex_edit::enclosing_env(all, begin.start) {
                dest = Some(outer.end);
            }
        } else if let Some(e) = end {
            dest = Some(e.end);
        }
    }
    match dest {
        Some(dest) => place_cursor(tab, &iter_at_byte(&b, &text, dest)),
        None => {
            let msg = if wher == GoTo::End { c"No closed environment here" } else { c"No environment here" };
            mode_message(tab, msg);
        }
    }
}

// ---------------------------------------------------------------------------
// Prompts
// ---------------------------------------------------------------------------

/// The default name of the prompt: the name answered last
fn default_name(env: bool) -> Vec<u8> {
    let (last, fallback): (_, &[u8]) = if env { (&LAST_ENV, b"itemize") } else { (&LAST_COMMAND, b"emph") };
    last.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| fallback.to_vec())
}

/// Use the name answered (the default when empty): true when valid
fn take_answer(tab: &Tab, answer: &[u8], env: bool) -> bool {
    // g_strchug() and g_strchomp()
    let space = |c: &u8| ascii_space(*c as char);
    let first = answer.iter().position(|c| !space(c)).unwrap_or(answer.len());
    let last = answer.iter().rposition(|c| !space(c)).map_or(first, |l| l + 1);
    let trimmed = &answer[first..last];
    let mut name = trimmed.strip_prefix(b"\\").filter(|_| !env).unwrap_or(trimmed).to_vec();
    if name.is_empty() {
        name = default_name(env);
    }
    if !latex_edit::valid_name(&name) {
        let msg = if env { c"Not an environment name" } else { c"Not a command name" };
        mode_message(tab, msg);
        return false;
    }
    if env {
        insert_env(tab, &name);
    } else {
        wrap_command(tab, &name);
    }
    let last = if env { &LAST_ENV } else { &LAST_COMMAND };
    *last.lock().unwrap_or_else(|e| e.into_inner()) = Some(name);
    true
}

fn on_emacs_answer(tab: &Tab, text: Option<&str>, data: Option<&str>) {
    take_answer(tab, text.unwrap_or_default().as_bytes(), data == Some("env"));
}

fn emacs_ask(tab: &Tab, env: bool) {
    let mut text: Vec<u8> = if env { b"Environment type (default ".to_vec() } else { b"Macro (default ".to_vec() };
    text.extend_from_slice(&default_name(env));
    text.extend_from_slice(b"): ");
    emacs_prompt(
        tab,
        &String::from_utf8_lossy(&text),
        "",
        Some(std::rc::Rc::new(on_emacs_answer)),
        Some(if env { "env" } else { "command" }.to_string()),
    );
}

/// tr() as a Rust string
fn trs(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// Notepad: the name in an AppDialog
fn dialog_ask(tab: &Tab, env: bool) {
    let title = if env { tr("Insert Environment") } else { tr("Wrap in Command") };
    let Some(app) = tab.app.get() else { return };
    let dlg = AppDialog::new(Some(&title.to_string_lossy()), app_window(app).as_ref());
    dlg.add_button(&trs("_Cancel"), APP_RESPONSE_CANCEL);
    let ok = dlg.add_button(&if env { trs("_Insert") } else { trs("_Wrap") }, APP_RESPONSE_OK);
    ok.add_css_class("suggested-action");
    dlg.set_default_response(APP_RESPONSE_OK);
    dlg.set_width(380);
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    bx.set_margin_top(14);
    bx.set_margin_bottom(14);
    bx.set_margin_start(16);
    bx.set_margin_end(16);
    dlg.content_area().append(&bx);
    let label = gtk4::Label::new(Some(&if env {
        trs("Environment name (itemize, figure, align*...)")
    } else {
        trs("Command name, without the backslash (emph, textbf, underline...)")
    }));
    label.set_xalign(0.0);
    label.set_wrap(true);
    bx.append(&label);
    let entry = gtk4::Entry::new();
    entry.set_text(&String::from_utf8_lossy(&default_name(env)));
    entry.set_activates_default(true);
    bx.append(&entry);
    let mut answer = None;
    if dlg.run(Some(&entry)) == APP_RESPONSE_OK {
        answer = Some(entry.text());
    }
    dlg.destroy();
    if let Some(answer) = answer {
        take_answer(tab, answer.as_bytes(), env);
    }
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

fn is_enter(keyval: c_uint, state: c_uint) -> bool {
    (keyval == gdk::GDK_KEY_Return as c_uint || keyval == gdk::GDK_KEY_KP_Enter as c_uint)
        && state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK) == 0
}

fn is_letter(keyval: c_uint, lower: c_int) -> bool {
    to_lower(keyval) == lower as c_uint
}

fn notepad_key(tab: &Tab, keyval: c_uint, state: c_uint) -> bool {
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let shift = state & gdk::GDK_SHIFT_MASK != 0;
    let alt = state & gdk::GDK_ALT_MASK != 0;
    if with_state(tab, |s| s.np_chord_k) == Some(true) {
        // Ctrl+K Ctrl+E: environment; Ctrl+K Ctrl+W: command (other second
        // keys stay the chord's)
        if !ctrl || alt || (!is_letter(keyval, gdk::GDK_KEY_e) && !is_letter(keyval, gdk::GDK_KEY_w)) {
            return false;
        }
        let status = with_state(tab, |s| {
            s.np_chord_k = false;
            s.np_status_label.clone()
        });
        if let Some(l) = status.flatten() {
            l.set_text("");
        }
        dialog_ask(tab, is_letter(keyval, gdk::GDK_KEY_e));
        return true;
    }
    if is_enter(keyval, state) {
        return close_on_enter(tab);
    }
    if ctrl && !shift && !alt && (is_letter(keyval, gdk::GDK_KEY_b) || is_letter(keyval, gdk::GDK_KEY_i)) {
        wrap_command(tab, if is_letter(keyval, gdk::GDK_KEY_b) { b"textbf" } else { b"textit" });
        return true;
    }
    if ctrl && shift && !alt && (keyval == gdk::GDK_KEY_backslash as c_uint || keyval == gdk::GDK_KEY_bar as c_uint) {
        go_to(tab, GoTo::Match);
        return true;
    }
    false
}

fn emacs_key(tab: &Tab, keyval: c_uint, state: c_uint) -> bool {
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let alt = state & gdk::GDK_ALT_MASK != 0;
    if with_state(tab, |s| s.emacs_prefix != EMACS_PREFIX_NONE || s.emacs_mini_mode != EMACS_MINI_NONE) != Some(false) {
        return false;
    }
    let lv = view_of(tab);
    let prefix = lv.as_ref().map_or(LatexPrefix::None, |v| v.prefix.replace(LatexPrefix::None));
    let wait_for = |p: LatexPrefix| {
        if let Some(v) = &lv {
            v.prefix.set(p);
        }
    };
    if prefix == LatexPrefix::CtrlC {
        if ctrl && is_letter(keyval, gdk::GDK_KEY_e) {
            emacs_ask(tab, true);
        } else if ctrl && is_letter(keyval, gdk::GDK_KEY_m) {
            emacs_ask(tab, false);
        } else if ctrl && is_letter(keyval, gdk::GDK_KEY_f) {
            wait_for(LatexPrefix::CtrlCF);
            mode_message(tab, c"C-c C-f-");
        } else if !ctrl && !alt && keyval == gdk::GDK_KEY_bracketright as c_uint {
            close_env(tab);
        } else if !ctrl && !alt && keyval == gdk::GDK_KEY_at as c_uint {
            editor_fold_emacs_prefix(tab); // C-c @: hideshow
        } else if ctrl && is_letter(keyval, gdk::GDK_KEY_g) {
            mode_message(tab, c"Quit");
        } else {
            mode_message(tab, c"C-c: this key is not a LaTeX command");
        }
        return true;
    }
    if prefix == LatexPrefix::CtrlCF {
        let name: Option<&[u8]> = if !ctrl {
            None
        } else if is_letter(keyval, gdk::GDK_KEY_b) {
            Some(b"textbf")
        } else if is_letter(keyval, gdk::GDK_KEY_i) {
            Some(b"textit")
        } else if is_letter(keyval, gdk::GDK_KEY_e) {
            Some(b"emph")
        } else if is_letter(keyval, gdk::GDK_KEY_t) {
            Some(b"texttt")
        } else {
            None
        };
        match name {
            Some(name) => wrap_command(tab, name),
            None => {
                let msg =
                    if ctrl && is_letter(keyval, gdk::GDK_KEY_g) { c"Quit" } else { c"C-c C-f: C-b, C-i, C-e or C-t" };
                mode_message(tab, msg);
            }
        }
        return true;
    }
    if is_enter(keyval, state) {
        return close_on_enter(tab);
    }
    if ctrl && !alt && is_letter(keyval, gdk::GDK_KEY_c) && lv.is_some() {
        wait_for(LatexPrefix::CtrlC);
        mode_message(tab, c"C-c-");
        return true;
    }
    if ctrl && alt && (is_letter(keyval, gdk::GDK_KEY_a) || is_letter(keyval, gdk::GDK_KEY_e)) {
        go_to(tab, if is_letter(keyval, gdk::GDK_KEY_a) { GoTo::Begin } else { GoTo::End });
        return true;
    }
    false
}

fn is_modifier(keyval: c_uint) -> bool {
    [
        gdk::GDK_KEY_Control_L,
        gdk::GDK_KEY_Control_R,
        gdk::GDK_KEY_Shift_L,
        gdk::GDK_KEY_Shift_R,
        gdk::GDK_KEY_Alt_L,
        gdk::GDK_KEY_Alt_R,
        gdk::GDK_KEY_Meta_L,
        gdk::GDK_KEY_Meta_R,
        gdk::GDK_KEY_Super_L,
        gdk::GDK_KEY_Super_R,
        gdk::GDK_KEY_ISO_Level3_Shift,
        gdk::GDK_KEY_Caps_Lock,
    ]
    .iter()
    .any(|&k| k as c_uint == keyval)
}

/// LaTeX keys of the tab (false: not one, left to the mode)
pub fn editor_latex_handle_key(tab: &Tab, keyval: c_uint, state: c_uint) -> bool {
    if is_modifier(keyval) || !is_latex(tab) || mode_state(tab).is_none() || !tab.buffer.is_set() {
        return false;
    }

    match tab.mode.get() {
        EditorMode::Notepad => notepad_key(tab, keyval, state),
        EditorMode::Emacs => emacs_key(tab, keyval, state),
        EditorMode::Vim => vim_is_inserting(tab) && is_enter(keyval, state) && close_on_enter(tab),
        _ => false,
    }
}

/// Vim %: the partner of the \begin / \end at pos, moved there (true)
pub fn editor_latex_match_pair(tab: &Tab, pos: &mut TextIter) -> bool {
    if !is_latex(tab) {
        return false;
    }
    let b = buffer_of(tab);
    let text = buffer_text(&b);
    let all = text.as_bytes();
    let other = latex_edit::token_at(all, byte_of(&text, pos), false).and_then(|tok| latex_edit::partner(all, &tok));
    let found = other.is_some();
    if let Some(other) = other {
        *pos = iter_at_byte(&b, &text, other.start);
    }
    found
}

/// Vim :Env [name]; the error to show when it cannot
pub fn editor_latex_env_command(tab: &Tab, args: &[u8]) -> Result<(), &'static str> {
    if !is_latex(tab) {
        return Err(":Env works in LaTeX files only");
    }
    if !take_answer(tab, args, true) {
        return Err("E474: Invalid argument");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Linked names: typing in a \begin{name} or an \end{name} renames the other
// ---------------------------------------------------------------------------

/// The range is still the name of an environment: between { and }
fn between_braces(s: &TextIter, e: &TextIter) -> bool {
    let mut before = *s;
    before.backward_char() && before.char() == '{' && e.char() == '}'
}

fn in_name(at: &TextIter, s: &TextIter, e: &TextIter) -> bool {
    at.in_range(s, e) || at == e
}

fn on_cursor_moved(b: &TextBuffer, lv: &LatexView) {
    if MIRRORING.load(Ordering::Relaxed) {
        return;
    }
    let cur = cursor_iter(b);
    if lv.linked.get() {
        if lv.own.range(b).is_some_and(|(s, e)| in_name(&cur, &s, &e)) {
            return;
        }
        lv.linked.set(false);
    }
    let Some(tab) = lv.tab.upgrade() else { return };
    if !is_latex(&tab) {
        return;
    }
    // Cheap test first: the line holds a \begin or an \end
    let mut s = cur;
    s.set_line_offset(0);
    let mut e = cur;
    if !e.ends_line() {
        e.forward_to_line_end();
    }
    let line = s.slice(&e);
    if !line.contains("\\begin") && !line.contains("\\end") {
        return;
    }
    let text = buffer_text(b);
    let all = text.as_bytes();
    let tok = latex_edit::token_at(all, byte_of(&text, &cur), true);
    if let Some((tok, other)) = tok.and_then(|tok| latex_edit::partner(all, &tok).map(|other| (tok, other))) {
        lv.own.set(b, &iter_at_byte(b, &text, tok.name_start), &iter_at_byte(b, &text, tok.name_end));
        lv.other.set(b, &iter_at_byte(b, &text, other.name_start), &iter_at_byte(b, &text, other.name_end));
        lv.linked.set(true);
    }
}

/// After an edit at the place at (the inserted text's end, the deletion
/// point): the partner gets the name typed. at is the caller's iterator: it
/// is made valid again after the partner changed.
fn mirror(b: &TextBuffer, lv: &LatexView, at: &mut TextIter) {
    if !lv.linked.get() || MIRRORING.load(Ordering::Relaxed) {
        return;
    }
    let Some(tab) = lv.tab.upgrade() else { return };
    let vim_undoing = || with_state(&tab, |s| s.vim.as_ref().is_some_and(|e| e.undoing.get())) == Some(true);
    if REPLAYING.load(Ordering::Relaxed) > 0 || vim_undoing() {
        lv.linked.set(false);
        return;
    }
    let (Some((os, oe)), Some((mut ps, mut pe))) = (lv.own.range(b), lv.other.range(b)) else {
        lv.linked.set(false);
        return;
    };
    // An edit elsewhere, or one that broke either name, ends the link
    if !in_name(at, &os, &oe) || !between_braces(&os, &oe) || !between_braces(&ps, &pe) || (oe > ps && pe > os) {
        lv.linked.set(false);
        return;
    }
    let own = os.slice(&oe);
    let other = ps.slice(&pe);
    if own != other {
        if own.is_empty() || latex_edit::valid_name(own.as_bytes()) {
            MIRRORING.store(true, Ordering::Relaxed);
            let keep = b.create_mark(None, at, false);
            b.delete(&mut ps, &mut pe);
            if let Some((mut ps, _)) = lv.other.range(b) {
                b.insert(&mut ps, &own);
            }
            *at = b.iter_at_mark(&keep);
            b.delete_mark(&keep);
            MIRRORING.store(false, Ordering::Relaxed);
        } else {
            lv.linked.set(false);
        }
    }
}

thread_local! {
    /// The view of each tab with a LaTeX state
    static VIEWS: RefCell<Vec<(usize, gtk4::glib::WeakRef<gtk4::Widget>)>> = const { RefCell::new(Vec::new()) };
}

/// The tab goes away: its view (which may stay alive a while) forgets the
/// LaTeX state, which points to the tab
pub fn editor_latex_detach(tab: &Tab) {
    let views: Vec<_> = VIEWS.with(|v| {
        let mut v = v.borrow_mut();
        let (gone, kept) = v.drain(..).partition(|(t, _)| *t == Rc::as_ptr(tab) as usize);
        *v = kept;
        gone
    });
    for (_, view) in views {
        if let Some(view) = view.upgrade() {
            drop(take_rust_data::<_, LatexView>(&view, VIEW_KEY));
        }
    }
}

/// The LaTeX state of the tab's view (once per view)
pub fn editor_latex_attach(tab: &Tab) {
    let (Some(view), Some(buffer)) = (tab.view.get(), tab_buffer(tab)) else { return };
    if view_of(tab).is_some() {
        return;
    }
    set_rust_data(
        &view,
        VIEW_KEY,
        Rc::new(LatexView {
            tab: Rc::downgrade(tab),
            buffer: buffer.clone(),
            own: NameMarks::default(),
            other: NameMarks::default(),
            linked: Cell::new(false),
            prefix: Cell::new(LatexPrefix::None),
        }),
    );
    VIEWS.with(|v| v.borrow_mut().push((Rc::as_ptr(tab) as usize, view.downgrade())));
    // Disconnected once the view is disposed
    let weak = view.downgrade();
    let state = move || weak.upgrade().and_then(|view| rust_data::<_, LatexView>(&view, VIEW_KEY));
    let moved = state.clone();
    let on_cursor = gtk4::glib::RustClosure::new_local(move |values| {
        if let (Some(b), Some(lv)) = (values.first().and_then(|v| v.get::<TextBuffer>().ok()), moved()) {
            on_cursor_moved(&b, &lv);
        }
        None
    });
    view.watch_closure(&on_cursor);
    buffer.connect_closure("notify::cursor-position", false, on_cursor);
    // After the edit (the caller's iterators are made valid again), inside
    // its user action: one undo step for both names
    connect_edited_after(&buffer, &view, move |b, at| {
        if let Some(lv) = state() {
            mirror(b, &lv, at);
        }
    });
    if rust_data::<_, ()>(&buffer, VIEW_KEY).is_none() {
        // Once per buffer: around GTK's undo and redo (Notepad, Emacs)
        set_rust_data(&buffer, VIEW_KEY, Rc::new(()));
        for signal in ["undo", "redo"] {
            for (after, step) in [(false, 1), (true, -1)] {
                buffer.connect_local(signal, after, move |_| {
                    REPLAYING.fetch_add(step, Ordering::Relaxed);
                    None
                });
            }
        }
    }
}
