//! editor_latex: the LaTeX files taken (.tex, .TEX, .sty..., not .bib /
//! .BIB, not other files); commands wrapped around the selection or empty
//! (Notepad Ctrl+B / I, Emacs C-c C-f C-b / i / e / t); environments
//! inserted (empty with the line broken around them, around selected
//! lines, indented) from Vim :Env, the Emacs prompts and the Notepad
//! dialogs (Ctrl+K Ctrl+E / W), with the last names offered again; Enter
//! after an open \begin; Emacs C-c ] and the other C-c keys (C-g, @,
//! misses), C-M-a / C-M-e; Notepad Ctrl+Shift+\ and
//! editor_latex_match_pair(); keys left alone (prefixes, minibuffer,
//! modifiers, Vim outside Insert mode); the linked names of a \begin and
//! its \end (renamed while typing, the link ended by an edit elsewhere or
//! a broken name, one undo step for both, undo and redo not renaming
//! again, Vim's own undo, two views). The messages are the texts the real
//! message_str() puts in the mode's message label (the
//! gtk_label_set_text hook logs them; not the Notepad chord's "Ctrl+K" and
//! its clearing); the Emacs minibuffer is real; Vim's Insert mode is the
//! engine's.

use crate::support::app::app_new;
use crate::support::display::no_display;
use crate::support::editor::tab_new;
use crate::support::gui::{all_of, buffer_text, emit, find, visible, window};
use crate::support::mode_state::Planted;
use crate::support::{iterate, setenv, Suite};
use gtk4::gdk::ffi as gd;
use gtk4::glib::{self, ControlFlow};
use gtk4::prelude::*;
use gtk4::{Entry, Label, ScrolledWindow, TextBuffer, TextIter, TextView, Window};
use lookin::core::app_types::{App, Tab};
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use lookin::editor::editor_emacs::{emacs_build_ui, emacs_close_minibuffer};
use lookin::editor::editor_latex::{
    editor_latex_attach, editor_latex_env_command, editor_latex_handle_key, editor_latex_match_pair,
};
use lookin::editor::editor_modes_private::{
    mode_state_take, ModeState, EMACS_MINI_CALLBACK, EMACS_MINI_NONE, EMACS_PREFIX_CTRL_X, EMACS_PREFIX_NONE,
};
use lookin::gtk_glue::{get_data_ptr, set_data_ptr};
use lookin::test_hooks;
use lookin::vim::vim_engine::{feed as vim_feed, feed_internal as vim_feed_keys, reset as vim_reset, VimEngine};
use lookin::widgets::dialog::{dismiss_top, window_overlay_new, AppDialog};
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_void, CStr};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "editor_latex",
    display: true,
    cases: &[
        ("files", files),
        ("commands", commands),
        ("env_command", env_command),
        ("enter", enter),
        ("emacs", emacs),
        ("emacs_prompts", emacs_prompts),
        ("notepad_dialogs", notepad_dialogs),
        ("moves", moves),
        ("linked", linked),
        ("linked_vim_and_views", linked_vim_and_views),
        ("edited_after", edited_after),
    ],
    init: Some(init),
    ..Suite::BASE
};

// src/widgets/dialog.h
use lookin::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    /// The mode state of the world open
    static CUR: RefCell<Option<ModeState>> = const { RefCell::new(None) };
    static DIALOG_TYPED: Cell<Option<&'static str>> = const { Cell::new(None) };
    static DIALOG_ANSWER: Cell<i32> = const { Cell::new(0) }; // 0 OK, 1 Cancel, 2 Enter in the entry, 3 Escape
    static DIALOG_SEEN: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn init() {
    setenv("LANGUAGE", "C");
    test_hooks::LABEL_SET_TEXT.set(Some(label_set_text));
}

fn events_push(s: &str) {
    EVENTS.with(|e| e.borrow_mut().push_str(s));
}

fn events_clear() {
    EVENTS.with(|e| e.borrow_mut().clear());
}

/// The modes' message labels (Notepad's status, Emacs' echo, Vim's command
/// line) are marked: each text put there is logged
fn label_set_text(label: &gtk4::Label, text: &str) {
    label.set_text(text);
    // (not Notepad's chord: its "Ctrl+K" shown, then cleared)
    let chord = !get_data_ptr(label, c"test-chord").is_null() && (text.is_empty() || text.starts_with("Ctrl+K"));
    if !get_data_ptr(label, c"test-message").is_null() && !chord {
        events_push(&format!("[{text}]"));
    }
}

// ---------------------------------------------------------------------------

struct World {
    app: App,
    buffer: TextBuffer,
    tab: Tab,
    st: Planted,
    win: Window,
    main_win: Window,
    vim: Rc<VimEngine>,
}

fn wait_ms(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        iterate(false);
    }
}

/// text: '|' marks the cursor, a second '|' the selection's other end
fn set_text(b: &TextBuffer, text: &str) {
    let mut t = String::new();
    let mut marks = [-1i32, -1];
    let mut n = 0;
    for ch in text.chars() {
        if ch == '|' && n < 2 {
            marks[n] = t.chars().count() as i32;
            n += 1;
        } else {
            t.push(ch);
        }
    }
    b.set_text(&t);
    let cursor = marks[0].max(0);
    let bound = if marks[1] < 0 { cursor } else { marks[1] };
    b.select_range(&b.iter_at_offset(bound), &b.iter_at_offset(cursor));
}

fn get_text(b: &TextBuffer) -> String {
    let co = b.iter_at_mark(&b.get_insert()).offset() as usize;
    let so = b.iter_at_mark(&b.selection_bound()).offset() as usize;
    let (hi, lo) = (co.max(so), co.min(so));
    let mut chars: Vec<char> = b.slice(&b.start_iter(), &b.end_iter(), true).chars().collect();
    chars.insert(hi, '|');
    if hi != lo {
        chars.insert(lo, '|');
    }
    chars.into_iter().collect()
}

#[track_caller]
fn assert_text(w: &World, expected: &str) {
    assert_eq!(get_text(&w.buffer), expected);
}

#[track_caller]
fn assert_plain(w: &World, expected: &str) {
    assert_eq!(buffer_text(&w.buffer, true), expected);
}

fn mark(w: &Label, key: &CStr) {
    set_data_ptr(w, key, 1usize as *mut c_void);
}

fn world_new(text: &str, path: Option<&str>, mode: c_int) -> World {
    let app = app_new();
    let main_win = Window::new();
    main_win.set_default_size(500, 300);
    main_win.set_child(Some(&window_overlay_new(Some(Label::new(Some("main")).upcast_ref()))));
    main_win.present();
    app.window.set(Some(&main_win));
    let buffer = TextBuffer::new(None);
    let vim = VimEngine::new(&buffer, None);
    let (tab, st) = (tab_new(app, path), Planted::new());
    tab.buffer.set(Some(&buffer));
    tab.mode.set(mode);
    st.plant(&tab);
    let view = TextView::with_buffer(&buffer);
    tab.view.set(Some(view.upcast_ref()));
    let sw = ScrolledWindow::new();
    sw.set_child(Some(&view));
    sw.set_size_request(360, 200);
    let win = window(&sw);
    let (status, vim_echo) = (Label::new(Some("Ctrl+K")), Label::new(None));
    mark(&status, c"test-message");
    mark(&status, c"test-chord");
    mark(&vim_echo, c"test-message");
    st.edit(|s| {
        s.tab = Rc::downgrade(&tab);
        s.vim = Some(vim.clone());
        s.np_status_label = Some(status);
        emacs_build_ui(&tab, s);
        s.vim_cl_echo = Some(vim_echo);
        mark(s.emacs_mb_echo.as_ref().unwrap(), c"test-message");
    });
    CUR.set(Some(st.state()));
    editor_latex_attach(&tab);
    set_text(&buffer, text);
    events_clear();
    World { app, buffer, tab, st, win, main_win, vim }
}

fn world_free(w: &World) {
    w.win.destroy();
    w.main_win.destroy();
    w.st.edit(|s| {
        s.vim = None;
        s.emacs_prompt_data = None;
        s.emacs_completions = None;
    });
    w.tab.path.clear();
    CUR.set(None);
    wait_ms(10);
}

fn key(w: &World, keyval: i32, state: gd::GdkModifierType) -> bool {
    editor_latex_handle_key(&w.tab, keyval as u32, state) != 0
}

fn flush_prompt() {
    let Some(st) = CUR.with_borrow(Clone::clone) else { return };
    let prompt = st.borrow().emacs_mb_prompt.clone().expect("the prompt");
    let text = prompt.text();
    if st.borrow().emacs_mini_mode != EMACS_MINI_CALLBACK || text.is_empty() {
        return;
    }
    events_push(&format!("[prompt {}|{}]", text, st.borrow().emacs_mb_entry.as_ref().unwrap().text()));
    prompt.set_text("");
}

fn answer_prompt(text: Option<&str>) {
    flush_prompt();
    let st = CUR.with_borrow(Clone::clone).expect("a world");
    assert_eq!(st.borrow().emacs_mini_mode, EMACS_MINI_CALLBACK);
    assert!(st.borrow().emacs_prompt_cb.is_some());
    let Some(text) = text else {
        let cb = st.borrow_mut().emacs_prompt_cb.take().expect("a callback");
        let data = st.borrow_mut().emacs_prompt_data.take();
        let tab = st.borrow().tab.upgrade().expect("the tab");
        emacs_close_minibuffer(&tab);
        cb(&tab, None, data.as_deref());
        return;
    };
    let entry = st.borrow().emacs_mb_entry.clone().unwrap();
    entry.set_text(text);
    emit(&entry, "activate");
    assert_ne!(st.borrow().emacs_mini_mode, EMACS_MINI_CALLBACK);
}

fn events_are(expected: &str) {
    flush_prompt();
    EVENTS.with(|e| {
        assert_eq!(*e.borrow(), expected);
        e.borrow_mut().clear();
    });
}

const CTL: gd::GdkModifierType = gd::GDK_CONTROL_MASK;
const ALT: gd::GdkModifierType = gd::GDK_ALT_MASK;
const SHF: gd::GdkModifierType = gd::GDK_SHIFT_MASK;

fn buf(w: &World) -> &TextBuffer {
    &w.buffer
}

fn env(w: &World, args: Option<&str>, error: Option<&mut Option<String>>) -> bool {
    let r = editor_latex_env_command(&w.tab, args.unwrap_or_default().as_bytes());
    if let Some(e) = error {
        *e = r.err().map(str::to_string);
    }
    r.is_ok()
}

fn match_pair(t: &Tab, it: &mut TextIter) -> bool {
    editor_latex_match_pair(t, it)
}

fn offset(it: &TextIter) -> i32 {
    it.offset()
}

fn plain_set(b: &TextBuffer, text: &str) {
    b.set_text(text);
}

const MODS: [i32; 12] = [
    gd::GDK_KEY_Control_L,
    gd::GDK_KEY_Control_R,
    gd::GDK_KEY_Shift_L,
    gd::GDK_KEY_Shift_R,
    gd::GDK_KEY_Alt_L,
    gd::GDK_KEY_Alt_R,
    gd::GDK_KEY_Meta_L,
    gd::GDK_KEY_Meta_R,
    gd::GDK_KEY_Super_L,
    gd::GDK_KEY_Super_R,
    gd::GDK_KEY_ISO_Level3_Shift,
    gd::GDK_KEY_Caps_Lock,
];

// ---------------------------------------------------------------------------

fn files() {
    if no_display() {
        return;
    }
    let files: [(Option<&str>, bool); 11] = [
        (Some("/p/a.tex"), true),
        (Some("/p/a.TEX"), true),
        (Some("/p/a.sty"), true),
        (Some("/p/a.cls"), true),
        (Some("/p/a.ltx"), true),
        (Some("/p/a.bib"), false),
        (Some("/p/A.BIB"), false),
        (Some("/p/a.Bib"), false),
        (Some("/p/a.txt"), false),
        (Some("/p/a.c"), false),
        (None, false),
    ];
    for (path, latex) in files {
        let w = &world_new("x|", path, EDITOR_MODE_NOTEPAD);
        assert_eq!(key(w, gd::GDK_KEY_b, CTL), latex);
        assert_text(w, if latex { "x\\textbf{|}" } else { "x|" });
        plain_set(buf(w), "\\begin{a}\\end{a}");
        let mut it = buf(w).start_iter();
        assert_eq!(match_pair(&w.tab, &mut it), latex);
        assert_eq!(offset(&it), if latex { 9 } else { 0 });
        let mut error = None;
        assert_eq!(env(w, Some("x"), Some(&mut error)), latex);
        assert_eq!(error.as_deref(), if latex { None } else { Some(":Env works in LaTeX files only") });
        world_free(w);
    }
    // No mode state, no buffer: nothing
    let w = &world_new("x|", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    mode_state_take(&w.tab);
    assert!(!key(w, gd::GDK_KEY_b, CTL));
    w.st.plant(&w.tab);
    w.tab.buffer.clear();
    assert!(!key(w, gd::GDK_KEY_b, CTL));
    w.tab.buffer.set(Some(&w.buffer));
    assert_text(w, "x|");
    // Org-mode: nothing
    w.tab.mode.set(EDITOR_MODE_ORGMODE);
    assert!(!key(w, gd::GDK_KEY_b, CTL));
    assert!(!key(w, gd::GDK_KEY_Return, 0));
    world_free(w);
}

fn commands() {
    if no_display() {
        return;
    }
    let w = &world_new("a |bold| c", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    assert!(key(w, gd::GDK_KEY_B, CTL)); // Caps Lock
    assert_text(w, "a \\textbf{bold}| c");
    // One undo step
    buf(w).undo();
    let t = get_text(buf(w));
    assert!(!t.contains("textbf"));
    assert!(t.contains("bold"));
    set_text(buf(w), "x|");
    assert!(key(w, gd::GDK_KEY_i, CTL));
    assert_text(w, "x\\textit{|}");
    // Not with Shift or Alt
    assert!(!key(w, gd::GDK_KEY_b, CTL | SHF));
    assert!(!key(w, gd::GDK_KEY_i, CTL | ALT));
    assert!(!key(w, gd::GDK_KEY_b, 0));
    // Modifiers alone
    w.st.edit(|s| s.np_chord_k = 1);
    for m in MODS {
        assert!(!key(w, m, CTL));
    }
    assert_ne!(w.st.np_chord_k, 0);
    w.st.edit(|s| s.np_chord_k = 0);
    world_free(w);
}

fn env_command() {
    if no_display() {
        return;
    }
    let w = &world_new("|", Some("/p/a.tex"), EDITOR_MODE_VIM);
    let mut error = None;
    // Empty line: no break around
    assert!(env(w, Some(" figure "), Some(&mut error)));
    assert!(error.is_none());
    assert_text(w, "\\begin{figure}\n    |\n\\end{figure}");
    // Inside a line: broken before and after, its indentation kept
    set_text(buf(w), "  ab|cd");
    assert!(env(w, Some("align*"), None));
    assert_text(w, "  ab\n  \\begin{align*}\n      |\n  \\end{align*}\n  cd");
    // Blank before only, and after only
    set_text(buf(w), "\t|cd");
    assert!(env(w, Some(""), None)); // the last one
    assert_text(w, "\t\\begin{align*}\n\t    |\n\t\\end{align*}\n\tcd");
    set_text(buf(w), "ab|  ");
    assert!(env(w, Some("x"), None));
    assert_text(w, "ab\n\\begin{x}\n    |\n\\end{x}  ");
    // Selected lines (ending at a line start): indented, blank lines not; the
    // cursor at the end of the \begin line
    set_text(buf(w), "  o|ne\n\ntwo\n|three");
    assert!(env(w, Some("quote"), None));
    assert_text(w, "  \\begin{quote}|\n      one\n\n    two\n  \\end{quote}\nthree");
    // A selection inside one line: the whole line
    set_text(buf(w), "a|b|c\nd");
    assert!(env(w, Some("q"), None));
    assert_text(w, "\\begin{q}|\n    abc\n\\end{q}\nd");
    // Invalid names
    set_text(buf(w), "x|");
    assert!(!env(w, Some("bad name"), Some(&mut error)));
    assert_eq!(error.as_deref(), Some("E474: Invalid argument"));
    assert!(!env(w, Some("\\emph"), None)); // no backslash for environments
    events_are("[Not an environment name][Not an environment name]");
    assert_text(w, "x|");
    // NULL: the last name
    set_text(buf(w), "|");
    assert!(env(w, None, None));
    assert_text(w, "\\begin{q}\n    |\n\\end{q}");
    // One undo step
    buf(w).undo();
    assert_text(w, "|");
    world_free(w);
}

fn enter() {
    if no_display() {
        return;
    }
    let w = &world_new("  \\begin{itemize}|", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    assert!(key(w, gd::GDK_KEY_Return, 0));
    assert_text(w, "  \\begin{itemize}\n      |\n  \\end{itemize}");
    // Tabs indent with a tab
    set_text(buf(w), "\t\\begin{a}|");
    assert!(key(w, gd::GDK_KEY_KP_Enter, 0));
    assert_text(w, "\t\\begin{a}\n\t\t|\n\t\\end{a}");
    // Closed already, a selection, modifiers: not
    set_text(buf(w), "\\begin{a}|\n\\end{a}");
    assert!(!key(w, gd::GDK_KEY_Return, 0));
    set_text(buf(w), "\\begin{a}|x|");
    assert!(!key(w, gd::GDK_KEY_Return, 0));
    set_text(buf(w), "|\\begin{a}|"); // the cursor after the \begin, a selection
    assert!(!key(w, gd::GDK_KEY_Return, 0));
    set_text(buf(w), "\\begin{a}|");
    assert!(!key(w, gd::GDK_KEY_Return, SHF));
    assert!(!key(w, gd::GDK_KEY_Return, CTL));
    assert!(!key(w, gd::GDK_KEY_Return, ALT));
    assert_text(w, "\\begin{a}|");
    // Emacs
    w.tab.mode.set(EDITOR_MODE_EMACS);
    assert!(key(w, gd::GDK_KEY_Return, 0));
    assert_text(w, "\\begin{a}\n    |\n\\end{a}");
    // Vim: in Insert mode only
    w.tab.mode.set(EDITOR_MODE_VIM);
    set_text(buf(w), "\\begin{a}|");
    assert!(!key(w, gd::GDK_KEY_Return, 0));
    vim_feed(&w.vim, 'A' as u32); // Insert mode, at the line end
    assert!(!key(w, gd::GDK_KEY_Return, SHF));
    assert!(!key(w, gd::GDK_KEY_b, CTL));
    assert!(key(w, gd::GDK_KEY_Return, 0));
    assert_text(w, "\\begin{a}\n    |\n\\end{a}");
    vim_reset(&w.vim); // Insert mode left: its change closed
    buf(w).undo();
    assert_text(w, "\\begin{a}|");
    world_free(w);
}

fn fold_prefix(w: &World) -> isize {
    get_data_ptr(&w.tab.view.get().unwrap(), c"editor-fold-prefix") as isize
}

fn emacs() {
    if no_display() {
        return;
    }
    let w = &world_new("  \\begin{a}\n  x\n    |", Some("/p/a.tex"), EDITOR_MODE_EMACS);
    // C-c ]: on a blank line, the indentation replaced
    assert!(key(w, gd::GDK_KEY_c, CTL));
    events_are("[C-c-]");
    assert!(key(w, gd::GDK_KEY_bracketright, 0));
    assert_text(w, "  \\begin{a}\n  x\n  \\end{a}|");
    // After text: a new line
    set_text(buf(w), "\\begin{b}\nx|");
    key(w, gd::GDK_KEY_c, CTL);
    key(w, gd::GDK_KEY_bracketright, 0);
    assert_text(w, "\\begin{b}\nx\n\\end{b}|");
    // Nothing open
    key(w, gd::GDK_KEY_c, CTL);
    events_clear();
    key(w, gd::GDK_KEY_bracketright, 0);
    events_are("[No open environment here]");
    // With a modifier: not C-c ]
    key(w, gd::GDK_KEY_c, CTL);
    events_clear();
    assert!(key(w, gd::GDK_KEY_bracketright, CTL));
    events_are("[C-c: this key is not a LaTeX command]");
    key(w, gd::GDK_KEY_c, CTL);
    assert!(key(w, gd::GDK_KEY_bracketright, ALT));
    // The prefix is spent: ] alone is not taken
    assert!(!key(w, gd::GDK_KEY_bracketright, 0));
    events_clear();
    // C-c C-g, C-c x, C-c g
    key(w, gd::GDK_KEY_c, CTL);
    key(w, gd::GDK_KEY_g, CTL);
    key(w, gd::GDK_KEY_c, CTL);
    key(w, gd::GDK_KEY_g, 0);
    events_are("[C-c-][Quit][C-c-][C-c: this key is not a LaTeX command]");
    // C-c @: the fold prefix; with Ctrl or Alt not
    key(w, gd::GDK_KEY_c, CTL);
    assert!(key(w, gd::GDK_KEY_at, 0));
    assert_ne!(fold_prefix(w), 0);
    set_data_ptr(&w.tab.view.get().unwrap(), c"editor-fold-prefix", std::ptr::null_mut());
    key(w, gd::GDK_KEY_c, CTL);
    key(w, gd::GDK_KEY_at, CTL);
    key(w, gd::GDK_KEY_c, CTL);
    key(w, gd::GDK_KEY_at, ALT);
    assert_eq!(fold_prefix(w), 0);
    events_clear();
    // C-c C-f: fonts
    let fonts: [(i32, &str); 4] =
        [(gd::GDK_KEY_b, "textbf"), (gd::GDK_KEY_i, "textit"), (gd::GDK_KEY_e, "emph"), (gd::GDK_KEY_T, "texttt")];
    for (k, name) in fonts {
        set_text(buf(w), "|");
        key(w, gd::GDK_KEY_c, CTL);
        assert!(key(w, gd::GDK_KEY_f, CTL));
        assert!(key(w, k, CTL));
        assert_text(w, &format!("\\{name}{{|}}"));
    }
    events_are("[C-c-][C-c C-f-][C-c-][C-c C-f-][C-c-][C-c C-f-][C-c-][C-c C-f-]");
    key(w, gd::GDK_KEY_c, CTL);
    key(w, gd::GDK_KEY_f, CTL);
    assert!(key(w, gd::GDK_KEY_g, CTL));
    key(w, gd::GDK_KEY_c, CTL);
    key(w, gd::GDK_KEY_f, CTL);
    assert!(key(w, gd::GDK_KEY_b, 0));
    key(w, gd::GDK_KEY_c, CTL);
    key(w, gd::GDK_KEY_f, CTL);
    assert!(key(w, gd::GDK_KEY_g, 0));
    events_are(
        "[C-c-][C-c C-f-][Quit][C-c-][C-c C-f-][C-c C-f: C-b, C-i, C-e or C-t][C-c-][C-c C-f-]\
                [C-c C-f: C-b, C-i, C-e or C-t]",
    );
    assert_text(w, "\\texttt{|}");
    // C-M-c is not C-c; another prefix or the minibuffer: nothing
    assert!(!key(w, gd::GDK_KEY_c, CTL | ALT));
    w.st.edit(|s| s.emacs_prefix = EMACS_PREFIX_CTRL_X);
    assert!(!key(w, gd::GDK_KEY_c, CTL));
    w.st.edit(|s| s.emacs_prefix = EMACS_PREFIX_NONE);
    key(w, gd::GDK_KEY_c, CTL);
    w.st.edit(|s| s.emacs_mini_mode = EMACS_MINI_CALLBACK);
    assert!(!key(w, gd::GDK_KEY_bracketright, 0));
    w.st.edit(|s| s.emacs_mini_mode = EMACS_MINI_NONE);
    for m in MODS {
        assert!(!key(w, m, 0)); // modifiers alone
    }
    // the prefix is still there
    set_text(buf(w), "\\begin{z}\n|");
    assert!(key(w, gd::GDK_KEY_bracketright, 0));
    assert_text(w, "\\begin{z}\n\\end{z}|");
    events_are("[C-c-]");
    world_free(w);
}

/// The names offered are the last ones (of every tab): itemize and emph again
fn prime(w: &World) {
    assert!(env(w, Some("itemize"), None));
    let mode = w.tab.mode.get();
    w.tab.mode.set(EDITOR_MODE_EMACS);
    key(w, gd::GDK_KEY_c, CTL);
    key(w, gd::GDK_KEY_m, CTL);
    answer_prompt(Some("emph"));
    w.tab.mode.set(mode);
    set_text(buf(w), "|");
    events_clear();
}

fn emacs_prompts() {
    if no_display() {
        return;
    }
    let w = &world_new("|", Some("/p/a.tex"), EDITOR_MODE_EMACS);
    prime(w);
    key(w, gd::GDK_KEY_c, CTL);
    assert!(key(w, gd::GDK_KEY_e, CTL));
    events_are("[C-c-][prompt Environment type (default itemize): |]");
    answer_prompt(Some(""));
    assert_text(w, "\\begin{itemize}\n    |\n\\end{itemize}");
    set_text(buf(w), "|");
    key(w, gd::GDK_KEY_c, CTL);
    key(w, gd::GDK_KEY_E, CTL);
    events_are("[C-c-][prompt Environment type (default itemize): |]");
    answer_prompt(Some("center"));
    key(w, gd::GDK_KEY_c, CTL);
    key(w, gd::GDK_KEY_e, CTL);
    events_are("[C-c-][prompt Environment type (default center): |]");
    answer_prompt(Some("\\bad"));
    events_are("[Not an environment name]");
    key(w, gd::GDK_KEY_c, CTL);
    key(w, gd::GDK_KEY_e, CTL);
    events_are("[C-c-][prompt Environment type (default center): |]");
    answer_prompt(None);
    set_text(buf(w), "x|");
    key(w, gd::GDK_KEY_c, CTL);
    assert!(key(w, gd::GDK_KEY_m, CTL));
    events_are("[C-c-][prompt Macro (default emph): |]");
    answer_prompt(Some("  \\underline "));
    assert_text(w, "x\\underline{|}");
    set_text(buf(w), "x|");
    key(w, gd::GDK_KEY_c, CTL);
    key(w, gd::GDK_KEY_m, CTL);
    events_are("[C-c-][prompt Macro (default underline): |]");
    answer_prompt(Some("\\"));
    assert_text(w, "x\\underline{|}");
    key(w, gd::GDK_KEY_c, CTL);
    key(w, gd::GDK_KEY_m, CTL);
    answer_prompt(Some("x y"));
    events_are("[C-c-][prompt Macro (default underline): |][Not a command name]");
    // :Env took the environment's default too
    set_text(buf(w), "|");
    assert!(env(w, Some(""), None));
    assert_text(w, "\\begin{center}\n    |\n\\end{center}");
    world_free(w);
}

fn labels(w: &AppDialog) -> String {
    all_of::<Label>(w).iter().filter(|l| visible(l)).map(|l| format!("[{}]", l.label())).collect()
}

fn drive(win: &Window) -> ControlFlow {
    let Some(dialog) = win.child().and_then(find::<AppDialog>) else { return ControlFlow::Continue };
    let entry = find::<Entry>(&dialog).expect("an entry");
    DIALOG_SEEN.set(Some(format!("{} entry {}", labels(&dialog), entry.text())));
    if let Some(typed) = DIALOG_TYPED.get() {
        entry.set_text(typed);
    }
    match DIALOG_ANSWER.get() {
        0 => dialog.response(APP_RESPONSE_OK),
        1 => dialog.response(APP_RESPONSE_CANCEL),
        2 => emit(&find::<gtk4::Text>(&entry).unwrap(), "activate"), // Enter
        3 => dismiss_top(win),
        _ => {}
    }
    ControlFlow::Break
}

fn dialog_seen() -> Option<String> {
    DIALOG_SEEN.with(|d| d.borrow().clone())
}

fn chord(w: &World, keyval: i32, state: gd::GdkModifierType, typed: Option<&'static str>, answer: i32) -> bool {
    w.st.edit(|s| s.np_chord_k = 1);
    w.st.np_status_label.as_ref().unwrap().set_text("Ctrl+K");
    DIALOG_TYPED.set(typed);
    DIALOG_ANSWER.set(answer);
    DIALOG_SEEN.set(None);
    let win = w.main_win.clone();
    let id = glib::timeout_add_local(Duration::from_millis(5), move || drive(&win));
    let handled = key(w, keyval, state);
    if dialog_seen().is_none() {
        id.remove();
    }
    handled
}

fn status_text(w: &World) -> String {
    w.st.np_status_label.as_ref().unwrap().text().into()
}

fn notepad_dialogs() {
    if no_display() {
        return;
    }
    let w = &world_new("|", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    prime(w);
    assert!(chord(w, gd::GDK_KEY_e, CTL, None, 0));
    assert_eq!(w.st.np_chord_k, 0);
    assert_eq!(status_text(w), "");
    assert_eq!(
        dialog_seen().as_deref(),
        Some("[Insert Environment][Environment name (itemize, figure, align*...)][_Cancel][_Insert] entry itemize")
    );
    assert_text(w, "\\begin{itemize}\n    |\n\\end{itemize}");
    // Enter in the entry: the default response
    set_text(buf(w), "|");
    assert!(chord(w, gd::GDK_KEY_E, CTL, Some("table"), 2));
    assert_text(w, "\\begin{table}\n    |\n\\end{table}");
    // Cancel, Escape: nothing; the name is offered still
    set_text(buf(w), "|");
    assert!(chord(w, gd::GDK_KEY_e, CTL, Some("other"), 1));
    assert!(chord(w, gd::GDK_KEY_e, CTL, Some("other"), 3));
    assert_text(w, "|");
    assert!(chord(w, gd::GDK_KEY_e, CTL, Some("bad name"), 0));
    assert_eq!(
        dialog_seen().as_deref(),
        Some("[Insert Environment][Environment name (itemize, figure, align*...)][_Cancel][_Insert] entry table")
    );
    events_are("[Not an environment name]");
    assert_text(w, "|");
    // Ctrl+K Ctrl+W: a command
    set_text(buf(w), "|word|");
    assert!(chord(w, gd::GDK_KEY_w, CTL, Some("\\textsc"), 0));
    assert_eq!(
        dialog_seen().as_deref(),
        Some(
            "[Wrap in Command][Command name, without the backslash (emph, textbf, underline...)][_Cancel]\
                     [_Wrap] entry emph"
        )
    );
    assert_text(w, "\\textsc{word}|");
    set_text(buf(w), "|");
    assert!(chord(w, gd::GDK_KEY_W, CTL | SHF, None, 0));
    let seen = dialog_seen().expect("a dialog");
    assert_eq!(&seen[seen.len() - 6..], "textsc");
    assert_text(w, "\\textsc{|}");
    // Other second keys stay the chord's
    assert!(!chord(w, gd::GDK_KEY_e, 0, None, 0));
    assert!(!chord(w, gd::GDK_KEY_e, CTL | ALT, None, 0));
    assert!(!chord(w, gd::GDK_KEY_x, CTL, None, 0));
    assert!(!chord(w, gd::GDK_KEY_b, CTL, None, 0));
    assert!(!chord(w, gd::GDK_KEY_Return, 0, None, 0));
    assert!(dialog_seen().is_none());
    assert_ne!(w.st.np_chord_k, 0);
    assert_eq!(status_text(w), "Ctrl+K");
    world_free(w);
    DIALOG_SEEN.with(|d| *d.borrow_mut() = None);
}

fn moves() {
    if no_display() {
        return;
    }
    //                           0          11      19         30
    let w = &world_new("\\begin{a}\n\\begin{b}\nx|\n\\end{b}\n\\end{a}\n", Some("/p/a.tex"), EDITOR_MODE_EMACS);
    // C-M-a: the \begin around; again: the outer one
    assert!(key(w, gd::GDK_KEY_a, CTL | ALT));
    assert_text(w, "\\begin{a}\n|\\begin{b}\nx\n\\end{b}\n\\end{a}\n");
    // At a \begin: its own environment is the enclosing one (latex_edit)
    set_text(buf(w), "\\begin{a}\n\\begin{b}\nx|\n\\end{b}\n\\end{a}\n");
    assert!(key(w, gd::GDK_KEY_e, CTL | ALT));
    assert_text(w, "\\begin{a}\n\\begin{b}\nx\n\\end{b}|\n\\end{a}\n");
    // Again: the end of the one around
    assert!(key(w, gd::GDK_KEY_E, CTL | ALT));
    assert_text(w, "\\begin{a}\n\\begin{b}\nx\n\\end{b}\n\\end{a}|\n");
    // Nothing around
    set_text(buf(w), "x|");
    key(w, gd::GDK_KEY_e, CTL | ALT);
    key(w, gd::GDK_KEY_a, CTL | ALT);
    events_are("[No closed environment here][No environment here]");
    // Unclosed: C-M-a goes, C-M-e does not
    set_text(buf(w), "\\begin{a}\nx|");
    key(w, gd::GDK_KEY_e, CTL | ALT);
    events_are("[No closed environment here]");
    key(w, gd::GDK_KEY_a, CTL | ALT);
    assert_text(w, "|\\begin{a}\nx");
    // Inside a closed one at its end, the outer not closed
    set_text(buf(w), "\\begin{a}\n\\begin{b}\\end{b}|");
    key(w, gd::GDK_KEY_e, CTL | ALT);
    events_are("[No closed environment here]");
    // C-a, C-e alone are not taken
    assert!(!key(w, gd::GDK_KEY_a, CTL));
    assert!(!key(w, gd::GDK_KEY_e, ALT));
    // Notepad Ctrl+Shift+\ / |: the partner, else the \begin around
    w.tab.mode.set(EDITOR_MODE_NOTEPAD);
    set_text(buf(w), "\\begin{a}\nx\n\\e|nd{a}");
    assert!(key(w, gd::GDK_KEY_bar, CTL | SHF));
    assert_text(w, "|\\begin{a}\nx\n\\end{a}");
    assert!(key(w, gd::GDK_KEY_backslash, CTL | SHF));
    assert_text(w, "\\begin{a}\nx\n|\\end{a}");
    set_text(buf(w), "\\begin{a}\nx|\n\\end{a}");
    assert!(key(w, gd::GDK_KEY_bar, CTL | SHF));
    assert_text(w, "|\\begin{a}\nx\n\\end{a}");
    // A token with no partner: nothing, even inside another
    set_text(buf(w), "\\begin{a}\n\\end{b|}\n\\end{a}");
    assert!(key(w, gd::GDK_KEY_bar, CTL | SHF));
    events_are("[No environment here]");
    assert!(!key(w, gd::GDK_KEY_backslash, CTL));
    assert!(!key(w, gd::GDK_KEY_bar, CTL | SHF | ALT));
    // editor_latex_match_pair(): the partner of the token at pos, a picture before
    plain_set(buf(w), "x\\begin{ab}\n\\end{ab}");
    buf(w).insert_paintable(&mut buf(w).start_iter(), &gtk4::gdk::Paintable::new_empty(1, 1));
    let mut it = buf(w).iter_at_offset(9);
    assert!(match_pair(&w.tab, &mut it));
    assert_eq!(offset(&it), 13);
    assert!(match_pair(&w.tab, &mut it));
    assert_eq!(offset(&it), 2);
    it = buf(w).iter_at_offset(1);
    assert!(!match_pair(&w.tab, &mut it));
    assert_eq!(offset(&it), 1);
    // Folded (invisible) text before: offsets still those of the buffer
    plain_set(buf(w), "hidden\n\\begin{ab}\n\\end{ab}");
    let tag = buf(w).create_tag(None, &[("invisible", &true)]).unwrap();
    buf(w).apply_tag(&tag, &buf(w).iter_at_offset(0), &buf(w).iter_at_offset(7));
    it = buf(w).iter_at_offset(9);
    assert!(match_pair(&w.tab, &mut it));
    assert_eq!(offset(&it), 18);
    world_free(w);
}

fn type_text(w: &World, text: &str) {
    w.buffer.begin_user_action();
    w.buffer.insert_at_cursor(text);
    w.buffer.end_user_action();
}

fn backspace(w: &World) {
    let mut c = w.buffer.iter_at_mark(&w.buffer.get_insert());
    let mut p = c;
    p.backward_char();
    w.buffer.begin_user_action();
    w.buffer.delete(&mut p, &mut c);
    w.buffer.end_user_action();
}

fn cursor_at(w: &World, offset: i32) {
    w.buffer.place_cursor(&w.buffer.iter_at_offset(offset));
}

fn iter_at(w: &World, offset: i32) -> TextIter {
    w.buffer.iter_at_offset(offset)
}

fn insert(w: &World, it: &mut TextIter, text: &str) {
    w.buffer.insert(it, text);
}

fn linked() {
    if no_display() {
        return;
    }
    let w = &world_new("\\begin{ab}\nx\n\\end{ab}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    cursor_at(w, 9); // \begin{ab|}
    type_text(w, "c");
    assert_text(w, "\\begin{abc|}\nx\n\\end{abc}");
    backspace(w);
    backspace(w);
    backspace(w);
    assert_text(w, "\\begin{|}\nx\n\\end{}");
    type_text(w, "q*");
    assert_text(w, "\\begin{q*|}\nx\n\\end{q*}");
    // One undo step for both names; undo and redo do not rename again
    buf(w).undo();
    assert_text(w, "\\begin{|}\nx\n\\end{}");
    buf(w).redo();
    assert_plain(w, "\\begin{q*}\nx\n\\end{q*}");
    buf(w).undo();
    assert_plain(w, "\\begin{}\nx\n\\end{}");
    world_free(w);

    // From the \end; the cursor at the name's end stays linked
    let w = &world_new("\\begin{ab}\n\\end{ab}", Some("/p/a.tex"), EDITOR_MODE_EMACS);
    cursor_at(w, 18); // \end{ab|}
    type_text(w, "x");
    type_text(w, "y");
    assert_text(w, "\\begin{abxy}\n\\end{abxy|}");
    // An invalid name ends the link
    type_text(w, "!");
    type_text(w, "k");
    assert_text(w, "\\begin{abxy}\n\\end{abxy!k|}");
    world_free(w);

    // An edit in the partner (not at the cursor) ends the link: not undone
    let w = &world_new("\\begin{ab}\nxx\n\\end{ab}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    cursor_at(w, 8);
    let mut it = iter_at(w, 21);
    insert(w, &mut it, "z");
    assert_text(w, "\\begin{a|b}\nxx\n\\end{abz}");
    // Names that differ are not partners: no link
    cursor_at(w, 0);
    cursor_at(w, 8);
    type_text(w, "c");
    assert_text(w, "\\begin{ac|b}\nxx\n\\end{abz}");
    world_free(w);

    // The name broken (a brace typed) ends the link
    let w = &world_new("\\begin{ab}\nxx\n\\end{ab}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    cursor_at(w, 8);
    type_text(w, "}");
    type_text(w, "d");
    assert_text(w, "\\begin{a}d|b}\nxx\n\\end{ab}");
    world_free(w);

    // A line without \begin or \end: no link; two names on one line
    let w = &world_new("\\begin{a}\\end{a} \\begin{b} x\n\\end{b}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    cursor_at(w, 25); // \begin{b|}
    type_text(w, "b");
    assert_text(w, "\\begin{a}\\end{a} \\begin{bb|} x\n\\end{bb}");
    cursor_at(w, 15); // \end{a|}
    type_text(w, "a");
    assert_text(w, "\\begin{aa}\\end{aa|} \\begin{bb} x\n\\end{bb}");
    world_free(w);

    // The caller's iterator is valid after the partner changed
    let w = &world_new("\\begin{a}\n\\end{a}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    cursor_at(w, 16); // \end{a|}
    let mut it = iter_at(w, 16);
    insert(w, &mut it, "bc");
    assert_eq!(offset(&it), 20);
    assert_eq!(it.char(), '}');
    assert_text(w, "\\begin{abc}\n\\end{abc|}");
    // A deletion too
    let mut a = iter_at(w, 18);
    let mut b = iter_at(w, 20);
    buf(w).delete(&mut a, &mut b);
    assert_eq!(offset(&a), 16);
    assert_eq!(offset(&b), 16);
    assert_text(w, "\\begin{a}\n\\end{a|}");
    world_free(w);

    // The { before the name deleted: the link ends
    let w = &world_new("\\begin{ab}\n\\end{ab}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    cursor_at(w, 7); // \begin{|ab}
    backspace(w);
    type_text(w, "x");
    assert_text(w, "\\beginx|ab}\n\\end{ab}");
    world_free(w);
    // The } after it deleted: the link ends
    let w = &world_new("\\begin{ab}\n\\end{ab}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    cursor_at(w, 9); // \begin{ab|}
    let mut a = iter_at(w, 9);
    let mut b = iter_at(w, 10);
    buf(w).delete(&mut a, &mut b);
    type_text(w, "x");
    assert_text(w, "\\begin{abx|\n\\end{ab}");
    world_free(w);
    // The cursor moved off the name (to a line without \begin / \end): an
    // edit in the name afterwards is not mirrored
    let w = &world_new("\\begin{ab}\nx\n\\end{ab}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    cursor_at(w, 8);
    cursor_at(w, 11);
    let mut it = iter_at(w, 8);
    insert(w, &mut it, "z");
    assert_text(w, "\\begin{azb}\n|x\n\\end{ab}");
    // Only the name links: the cursor on "\begin" does not
    cursor_at(w, 2);
    let mut it = iter_at(w, 8);
    insert(w, &mut it, "y");
    assert_text(w, "\\b|egin{ayzb}\nx\n\\end{ab}");
    world_free(w);

    // Not LaTeX: no link
    let w = &world_new("\\begin{a}\n\\end{a}", Some("/p/a.bib"), EDITOR_MODE_NOTEPAD);
    cursor_at(w, 8);
    type_text(w, "b");
    assert_text(w, "\\begin{ab|}\n\\end{a}");
    world_free(w);
}

fn linked_vim_and_views() {
    if no_display() {
        return;
    }
    let w = &world_new("\\begin{a}\n\\end{a}", Some("/p/a.tex"), EDITOR_MODE_VIM);
    // Vim's own undo replays edits: their partners come with them
    vim_feed_keys(&w.vim, b"lllllllaxy\x1b");
    assert_text(w, "\\begin{ax|y}\n\\end{axy}" /* Escape: back one */);
    vim_feed_keys(&w.vim, b"u");
    assert_plain(w, "\\begin{a}\n\\end{a}");
    world_free(w);

    // Two views of the buffer: each renames once
    let w = &world_new("\\begin{a}\n\\end{a}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    let tab2 = tab_new(w.app, w.tab.path.get().map(|p| String::from_utf8(p).unwrap()).as_deref());
    tab2.mode.set(w.tab.mode.get());
    tab2.buffer.set(Some(&w.buffer));
    let st2 = Planted::new();
    st2.reset(&tab2);
    st2.plant(&tab2);
    // Its own view
    let view2 = TextView::with_buffer(&w.buffer);
    tab2.view.set(Some(view2.upcast_ref()));
    editor_latex_attach(&tab2);
    editor_latex_attach(&tab2);
    cursor_at(w, 8);
    type_text(w, "b");
    assert_text(w, "\\begin{ab|}\n\\end{ab}");
    buf(w).undo();
    assert_text(w, "\\begin{a|}\n\\end{a}");
    // The second view gone: the first still renames
    drop(view2);
    cursor_at(w, 0);
    cursor_at(w, 8);
    type_text(w, "c");
    assert_text(w, "\\begin{ac|}\n\\end{ac}");
    world_free(w);
}

/// gtk_glue's connect_edited_after(): run after each edit with its place, the
/// iterator of whoever edits set by the handler, nothing once the owner is gone
fn edited_after() {
    if no_display() {
        return;
    }
    let buffer = gtk4::TextBuffer::new(None);
    let owner = gtk4::TextBuffer::new(None);
    let log = Rc::new(RefCell::new(Vec::new()));
    let kept = log.clone();
    lookin::gtk_glue::connect_edited_after(&buffer, &owner, move |b, at| {
        let text = b.text(&b.start_iter(), &b.end_iter(), true).to_string();
        kept.borrow_mut().push((text, at.offset()));
        *at = b.start_iter();
    });
    let mut it = buffer.end_iter();
    buffer.insert(&mut it, "abcd");
    assert_eq!(it.offset(), 0);
    let (mut s, mut e) = (buffer.iter_at_offset(1), buffer.iter_at_offset(3));
    buffer.delete(&mut s, &mut e);
    assert_eq!((s.offset(), e.offset()), (0, 0));
    assert_eq!(*log.borrow(), [("abcd".to_string(), 4), ("ad".to_string(), 1)]);
    // The handler and what it holds go with the owner
    assert_eq!(Rc::strong_count(&log), 2);
    drop(owner);
    assert_eq!(Rc::strong_count(&log), 1);
    buffer.insert(&mut buffer.end_iter(), "x");
    assert_eq!(log.borrow().len(), 2);
}
