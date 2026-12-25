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

use crate::support::raw_slots::SetPtr;
use lookin::core::app_types::App;
use crate::support::mode_state::Planted;
use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, owned, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::{GtkTextBuffer, GtkWidget};
use gtk4::gdk::ffi as gdk;
use lookin::editor::editor_modes_private::mode_state_take;
use lookin::editor::editor_modes_private::WidgetPtr;
use lookin::core::app_types::{EditorTab, Tab};
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use lookin::editor::editor_emacs::{emacs_build_ui, emacs_close_minibuffer};
use lookin::editor::editor_latex::{
    editor_latex_attach, editor_latex_env_command, editor_latex_handle_key, editor_latex_match_pair,
};
use lookin::editor::editor_modes_private::{
    EMACS_MINI_CALLBACK, EMACS_MINI_NONE, EMACS_PREFIX_CTRL_X, EMACS_PREFIX_NONE,
};
use lookin::test_hooks;
use lookin::vim::vim_engine::{feed as vim_feed, feed_internal as vim_feed_keys, reset as vim_reset, VimEngine};
use std::rc::Rc;
use lookin::widgets::dialog::app_dialog_get_type;
use crate::support::dialog::{app_dialog_dismiss_top, app_dialog_response, app_dialog_window_overlay_new};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;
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
    static CUR: Cell<*mut World> = const { Cell::new(null_mut()) };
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
unsafe fn label_set_text(label: *mut c_void, text: *const c_char) {
    // SAFETY: as gtk_label_set_text()
    unsafe {
        g::gtk_label_set_text(label.cast(), text);
        // (not Notepad's chord: its "Ctrl+K" shown, then cleared)
        if glib::gobject_ffi::g_object_get_data(label.cast(), c"test-message".as_ptr()).is_null() {
            return;
        }
        let t = borrowed(text).unwrap_or("");
        if !glib::gobject_ffi::g_object_get_data(label.cast(), c"test-chord".as_ptr()).is_null()
            && (t.is_empty() || t.starts_with("Ctrl+K"))
        {
            return;
        }
        events_push(&format!("[{t}]"));
    }
}

// ---------------------------------------------------------------------------

#[repr(C)]
struct World {
    app: App,
    buffer: *mut GtkTextBuffer,
    tab: Tab,
    st: Planted,
    win: *mut GtkWidget,
    main_win: *mut GtkWidget,
    vim: Option<Rc<VimEngine>>,
}

fn wait_ms(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        iterate(false);
    }
}

fn iter() -> g::GtkTextIter {
    // SAFETY: a plain struct, filled by GTK before use
    unsafe { std::mem::zeroed() }
}

/// text: '|' marks the cursor, a second '|' the selection's other end
fn set_text(b: *mut GtkTextBuffer, text: &str) {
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
    let c = cstr(&t);
    // SAFETY: a buffer
    unsafe {
        g::gtk_text_buffer_set_text(b, c.as_ptr(), -1);
        let (mut a, mut cc) = (iter(), iter());
        g::gtk_text_buffer_get_iter_at_offset(b, &mut a, if marks[0] < 0 { 0 } else { marks[0] });
        g::gtk_text_buffer_get_iter_at_offset(b, &mut cc,
                                              if marks[1] < 0 { if marks[0] < 0 { 0 } else { marks[0] } } else { marks[1] });
        g::gtk_text_buffer_select_range(b, &cc, &a);
    }
}

/// The text with '|' at the cursor (and at the selection bound when there is one)
fn get_text(b: *mut GtkTextBuffer) -> String {
    // SAFETY: a buffer
    unsafe {
        let (mut s, mut e, mut c, mut sb) = (iter(), iter(), iter(), iter());
        g::gtk_text_buffer_get_bounds(b, &mut s, &mut e);
        g::gtk_text_buffer_get_iter_at_mark(b, &mut c, g::gtk_text_buffer_get_insert(b));
        g::gtk_text_buffer_get_iter_at_mark(b, &mut sb, g::gtk_text_buffer_get_selection_bound(b));
        let text = owned(g::gtk_text_buffer_get_slice(b, &s, &e, 1)).unwrap_or_default();
        let co = g::gtk_text_iter_get_offset(&c) as usize;
        let so = g::gtk_text_iter_get_offset(&sb) as usize;
        let (hi, lo) = (co.max(so), co.min(so));
        let mut chars: Vec<char> = text.chars().collect();
        chars.insert(hi, '|');
        if hi != lo {
            chars.insert(lo, '|');
        }
        chars.into_iter().collect()
    }
}

fn assert_text(w: *mut World, expected: &str) {
    // SAFETY: a world
    assert_eq!(get_text(unsafe { (*w).buffer }), expected);
}

/// The text alone
fn assert_plain(w: *mut World, expected: &str) {
    // SAFETY: a world's buffer
    unsafe {
        let (mut s, mut e) = (iter(), iter());
        g::gtk_text_buffer_get_bounds((*w).buffer, &mut s, &mut e);
        let got = owned(g::gtk_text_buffer_get_slice((*w).buffer, &s, &e, 1)).unwrap_or_default();
        assert_eq!(got, expected);
    }
}

fn mark(w: *mut GtkWidget, key: &std::ffi::CStr) {
    // SAFETY: a widget
    unsafe { glib::gobject_ffi::g_object_set_data(w.cast(), key.as_ptr(), 1usize as *mut c_void) };
}

fn world_new(text: &str, path: Option<&str>, mode: c_int) -> *mut World {
    // SAFETY: a zeroed World (valid zeroed), GTK started; the Vim host lives
    // as long as the program
    unsafe {
        let w = Box::into_raw(Box::new(World { app: crate::support::app::app_new(), buffer: std::ptr::null_mut(), tab: EditorTab::new_tab(), st: Planted::new(),
                                              win: std::ptr::null_mut(), main_win: std::ptr::null_mut(), vim: None }));
        (*w).main_win = g::gtk_window_new();
        g::gtk_window_set_default_size((*w).main_win.cast(), 500, 300);
        g::gtk_window_set_child((*w).main_win.cast(),
                                app_dialog_window_overlay_new(g::gtk_label_new(c"main".as_ptr())));
        g::gtk_window_present((*w).main_win.cast());
        (*(*w).app).window.set_ptr((*w).main_win.cast());
        (*w).buffer = g::gtk_text_buffer_new(null_mut());
        // (from_glib_none) the world's buffer, a GObject
        (*w).vim = Some(lookin::vim::vim_engine::VimEngine::new(&gtk4::glib::translate::from_glib_none((*w).buffer), None));
        (*w).tab = crate::support::editor::tab_new((*w).app, None);
        let t = (*w).tab.clone();
        (*t).path.set(lookin::glib::take(path.map_or(null_mut(), crate::support::app::gstr)).as_deref());
        (*t).buffer.set_ptr((*w).buffer);
        (*t).mode.set(mode);
        (*w).st.plant(&*t);
        (&mut (*w).st).tab = std::rc::Rc::downgrade(&(*w).tab);
        (&mut (*w).st).vim = (*w).vim.clone();
        (&mut (*w).st).np_status_label = Some(gtk4::Label::new(Some("Ctrl+K")));
        (*t).view.set_ptr(g::gtk_text_view_new_with_buffer((*w).buffer));
        let sw = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(sw.cast(), (*t).view.ptr());
        g::gtk_widget_set_size_request(sw, 360, 200);
        (*w).win = window(sw);
        emacs_build_ui(&t, &mut (*w).st);
        (&mut (*w).st).vim_cl_echo = Some(gtk4::Label::new(None));
        mark((&(*w).st).np_status_label.p(), c"test-message");
        mark((&(*w).st).np_status_label.p(), c"test-chord");
        mark((&(*w).st).emacs_mb_echo.p(), c"test-message");
        mark((&(*w).st).vim_cl_echo.p(), c"test-message");
        CUR.set(w);
        editor_latex_attach(&t);
        set_text((*w).buffer, text);
        events_clear();
        w
    }
}

fn world_free(w: *mut World) {
    // SAFETY: a world of world_new(), freed once
    unsafe {
        g::gtk_window_destroy((*w).win.cast());
        g::gtk_window_destroy((*w).main_win.cast());
        (&mut (*w).st).vim = None;
        (*w).vim = None; // the engine goes
        (&(*w).tab).path.clear();
        glib::gobject_ffi::g_object_unref((*w).buffer.cast());
        (&mut (*w).st).emacs_prompt_data = None;
        (&mut (*w).st).emacs_completions = None;
        drop(Box::from_raw(w));
    }
    CUR.set(null_mut());
    wait_ms(10);
}

fn tabp(w: *mut World) -> Tab {
    // SAFETY: a world
    unsafe { (*w).tab.clone() }
}

fn key(w: *mut World, keyval: i32, state: gdk::GdkModifierType) -> bool {
    editor_latex_handle_key(&tabp(w), keyval as c_uint, state as c_uint) != 0
}

/// The prompt opened since the last look, as an event: emacs_prompt() sets
/// the prompt label, emptied here once seen
fn flush_prompt() {
    let cur = CUR.get();
    if cur.is_null() {
        return;
    }
    // SAFETY: the current world's minibuffer
    unsafe {
        let st = &mut (*cur).st;
        let l = st.emacs_mb_prompt.p();
        let text = borrowed(g::gtk_label_get_text(l.cast())).unwrap_or("").to_string();
        if st.emacs_mini_mode != EMACS_MINI_CALLBACK || text.is_empty() {
            return;
        }
        events_push(&format!("[prompt {}|{}]", text,
                             borrowed(g::gtk_editable_get_text(st.emacs_mb_entry.p().cast())).unwrap_or("")));
        g::gtk_label_set_text(l.cast(), c"".as_ptr());
    }
}

/// The answer typed in the minibuffer (RET); None goes to the callback as is
fn answer_prompt(text: Option<&str>) {
    flush_prompt();
    let cur = CUR.get();
    // SAFETY: the current world's minibuffer; the prompt's data is ours once
    // taken
    unsafe {
        let st = (*cur).st.ptr();
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_CALLBACK);
        assert!((*st).emacs_prompt_cb.is_some());
        let Some(text) = text else {
            let cb = (*st).emacs_prompt_cb.take().expect("a callback");
            let data = (*st).emacs_prompt_data.take();
            (*st).emacs_prompt_cb = None;
            emacs_close_minibuffer(&(*cur).tab);
            cb(&(*cur).tab, None, data.as_deref());
            return;
        };
        let c = cstr(text);
        g::gtk_editable_set_text((*st).emacs_mb_entry.p().cast(), c.as_ptr());
        glib::gobject_ffi::g_signal_emit_by_name((*st).emacs_mb_entry.p().cast(), c"activate".as_ptr());
        assert_ne!((*st).emacs_mini_mode, EMACS_MINI_CALLBACK);
    }
}

fn events_are(expected: &str) {
    flush_prompt();
    EVENTS.with(|e| {
        assert_eq!(*e.borrow(), expected);
        e.borrow_mut().clear();
    });
}

const CTL: gdk::GdkModifierType = gdk::GDK_CONTROL_MASK;
const ALT: gdk::GdkModifierType = gdk::GDK_ALT_MASK;
const SHF: gdk::GdkModifierType = gdk::GDK_SHIFT_MASK;

fn buf(w: *mut World) -> *mut GtkTextBuffer {
    // SAFETY: a world
    unsafe { (*w).buffer }
}

fn env(w: *mut World, args: Option<&str>, error: Option<&mut Option<String>>) -> bool {
    let r = editor_latex_env_command(&tabp(w), args.unwrap_or_default().as_bytes());
    if let Some(e) = error {
        *e = r.err().map(str::to_string);
    }
    r.is_ok()
}

fn match_pair(t: &Tab, it: &mut g::GtkTextIter) -> bool {
    // SAFETY: an iterator of the tab's buffer
    editor_latex_match_pair(t, unsafe { gtk4::TextIter::from_glib_ptr_borrow_mut(it) })
}

fn offset(it: &g::GtkTextIter) -> i32 {
    // SAFETY: an iterator
    unsafe { g::gtk_text_iter_get_offset(it) }
}

fn plain_set(b: *mut GtkTextBuffer, text: &str) {
    let c = cstr(text);
    // SAFETY: a buffer
    unsafe { g::gtk_text_buffer_set_text(b, c.as_ptr(), -1) };
}

const MODS: [i32; 12] = [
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
        let w = world_new("x|", path, EDITOR_MODE_NOTEPAD);
        assert_eq!(key(w, gdk::GDK_KEY_b, CTL), latex);
        assert_text(w, if latex { "x\\textbf{|}" } else { "x|" });
        plain_set(buf(w), "\\begin{a}\\end{a}");
        let mut it = iter();
        // SAFETY: the world's buffer
        unsafe { g::gtk_text_buffer_get_start_iter(buf(w), &mut it) };
        assert_eq!(match_pair(&tabp(w), &mut it), latex);
        assert_eq!(offset(&it), if latex { 9 } else { 0 });
        let mut error = None;
        assert_eq!(env(w, Some("x"), Some(&mut error)), latex);
        assert_eq!(error.as_deref(), if latex { None } else { Some(":Env works in LaTeX files only") });
        world_free(w);
    }
    // No mode state, no buffer: nothing
    let w = world_new("x|", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    // SAFETY: the world's tab
    unsafe {
        mode_state_take(&(*w).tab);
        assert!(!key(w, gdk::GDK_KEY_b, CTL));
        (*w).st.plant(&(*w).tab);
        (&(*w).tab).buffer.clear();
        assert!(!key(w, gdk::GDK_KEY_b, CTL));
        (&(*w).tab).buffer.set_ptr((*w).buffer);
        let mut it = iter();
        g::gtk_text_buffer_get_start_iter(buf(w), &mut it);
        assert_text(w, "x|");
        // Org-mode: nothing
        (&(*w).tab).mode.set(EDITOR_MODE_ORGMODE);
    }
    assert!(!key(w, gdk::GDK_KEY_b, CTL));
    assert!(!key(w, gdk::GDK_KEY_Return, 0));
    world_free(w);
}

fn commands() {
    if no_display() {
        return;
    }
    let w = world_new("a |bold| c", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    assert!(key(w, gdk::GDK_KEY_B, CTL)); // Caps Lock
    assert_text(w, "a \\textbf{bold}| c");
    // One undo step
    // SAFETY: the world's buffer
    unsafe { g::gtk_text_buffer_undo(buf(w)) };
    let t = get_text(buf(w));
    assert!(!t.contains("textbf"));
    assert!(t.contains("bold"));
    set_text(buf(w), "x|");
    assert!(key(w, gdk::GDK_KEY_i, CTL));
    assert_text(w, "x\\textit{|}");
    // Not with Shift or Alt
    assert!(!key(w, gdk::GDK_KEY_b, CTL | SHF));
    assert!(!key(w, gdk::GDK_KEY_i, CTL | ALT));
    assert!(!key(w, gdk::GDK_KEY_b, 0));
    // Modifiers alone
    // SAFETY: the world's state
    unsafe {
        (&mut (*w).st).np_chord_k = 1;
        for m in MODS {
            assert!(!key(w, m, CTL));
        }
        assert_ne!((&(*w).st).np_chord_k, 0);
        (&mut (*w).st).np_chord_k = 0;
    }
    world_free(w);
}

fn env_command() {
    if no_display() {
        return;
    }
    let w = world_new("|", Some("/p/a.tex"), EDITOR_MODE_VIM);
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
    // SAFETY: the world's buffer
    unsafe { g::gtk_text_buffer_undo(buf(w)) };
    assert_text(w, "|");
    world_free(w);
}

fn enter() {
    if no_display() {
        return;
    }
    let w = world_new("  \\begin{itemize}|", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    assert!(key(w, gdk::GDK_KEY_Return, 0));
    assert_text(w, "  \\begin{itemize}\n      |\n  \\end{itemize}");
    // Tabs indent with a tab
    set_text(buf(w), "\t\\begin{a}|");
    assert!(key(w, gdk::GDK_KEY_KP_Enter, 0));
    assert_text(w, "\t\\begin{a}\n\t\t|\n\t\\end{a}");
    // Closed already, a selection, modifiers: not
    set_text(buf(w), "\\begin{a}|\n\\end{a}");
    assert!(!key(w, gdk::GDK_KEY_Return, 0));
    set_text(buf(w), "\\begin{a}|x|");
    assert!(!key(w, gdk::GDK_KEY_Return, 0));
    set_text(buf(w), "|\\begin{a}|"); // the cursor after the \begin, a selection
    assert!(!key(w, gdk::GDK_KEY_Return, 0));
    set_text(buf(w), "\\begin{a}|");
    assert!(!key(w, gdk::GDK_KEY_Return, SHF));
    assert!(!key(w, gdk::GDK_KEY_Return, CTL));
    assert!(!key(w, gdk::GDK_KEY_Return, ALT));
    assert_text(w, "\\begin{a}|");
    // SAFETY: the world's tab and Vim engine
    unsafe {
        // Emacs
        (&(*w).tab).mode.set(EDITOR_MODE_EMACS);
        assert!(key(w, gdk::GDK_KEY_Return, 0));
        assert_text(w, "\\begin{a}\n    |\n\\end{a}");
        // Vim: in Insert mode only
        (&(*w).tab).mode.set(EDITOR_MODE_VIM);
        set_text(buf(w), "\\begin{a}|");
        assert!(!key(w, gdk::GDK_KEY_Return, 0));
        vim_feed((*w).vim.as_ref().unwrap(), 'A' as u32); // Insert mode, at the line end
        assert!(!key(w, gdk::GDK_KEY_Return, SHF));
        assert!(!key(w, gdk::GDK_KEY_b, CTL));
        assert!(key(w, gdk::GDK_KEY_Return, 0));
        assert_text(w, "\\begin{a}\n    |\n\\end{a}");
        vim_reset((*w).vim.as_ref().unwrap()); // Insert mode left: its change closed
        g::gtk_text_buffer_undo(buf(w));
    }
    assert_text(w, "\\begin{a}|");
    world_free(w);
}

fn fold_prefix(w: *mut World) -> isize {
    // SAFETY: a world's view
    unsafe { glib::gobject_ffi::g_object_get_data((&(*w).tab).view.ptr().cast(), c"editor-fold-prefix".as_ptr()) as isize }
}

fn emacs() {
    if no_display() {
        return;
    }
    let w = world_new("  \\begin{a}\n  x\n    |", Some("/p/a.tex"), EDITOR_MODE_EMACS);
    // C-c ]: on a blank line, the indentation replaced
    assert!(key(w, gdk::GDK_KEY_c, CTL));
    events_are("[C-c-]");
    assert!(key(w, gdk::GDK_KEY_bracketright, 0));
    assert_text(w, "  \\begin{a}\n  x\n  \\end{a}|");
    // After text: a new line
    set_text(buf(w), "\\begin{b}\nx|");
    key(w, gdk::GDK_KEY_c, CTL);
    key(w, gdk::GDK_KEY_bracketright, 0);
    assert_text(w, "\\begin{b}\nx\n\\end{b}|");
    // Nothing open
    key(w, gdk::GDK_KEY_c, CTL);
    events_clear();
    key(w, gdk::GDK_KEY_bracketright, 0);
    events_are("[No open environment here]");
    // With a modifier: not C-c ]
    key(w, gdk::GDK_KEY_c, CTL);
    events_clear();
    assert!(key(w, gdk::GDK_KEY_bracketright, CTL));
    events_are("[C-c: this key is not a LaTeX command]");
    key(w, gdk::GDK_KEY_c, CTL);
    assert!(key(w, gdk::GDK_KEY_bracketright, ALT));
    // The prefix is spent: ] alone is not taken
    assert!(!key(w, gdk::GDK_KEY_bracketright, 0));
    events_clear();
    // C-c C-g, C-c x, C-c g
    key(w, gdk::GDK_KEY_c, CTL);
    key(w, gdk::GDK_KEY_g, CTL);
    key(w, gdk::GDK_KEY_c, CTL);
    key(w, gdk::GDK_KEY_g, 0);
    events_are("[C-c-][Quit][C-c-][C-c: this key is not a LaTeX command]");
    // C-c @: the fold prefix; with Ctrl or Alt not
    key(w, gdk::GDK_KEY_c, CTL);
    assert!(key(w, gdk::GDK_KEY_at, 0));
    assert_ne!(fold_prefix(w), 0);
    // SAFETY: the world's view
    unsafe { glib::gobject_ffi::g_object_set_data((&(*w).tab).view.ptr().cast(), c"editor-fold-prefix".as_ptr(), null_mut()) };
    key(w, gdk::GDK_KEY_c, CTL);
    key(w, gdk::GDK_KEY_at, CTL);
    key(w, gdk::GDK_KEY_c, CTL);
    key(w, gdk::GDK_KEY_at, ALT);
    assert_eq!(fold_prefix(w), 0);
    events_clear();
    // C-c C-f: fonts
    let fonts: [(i32, &str); 4] = [
        (gdk::GDK_KEY_b, "textbf"),
        (gdk::GDK_KEY_i, "textit"),
        (gdk::GDK_KEY_e, "emph"),
        (gdk::GDK_KEY_T, "texttt"),
    ];
    for (k, name) in fonts {
        set_text(buf(w), "|");
        key(w, gdk::GDK_KEY_c, CTL);
        assert!(key(w, gdk::GDK_KEY_f, CTL));
        assert!(key(w, k, CTL));
        assert_text(w, &format!("\\{name}{{|}}"));
    }
    events_are("[C-c-][C-c C-f-][C-c-][C-c C-f-][C-c-][C-c C-f-][C-c-][C-c C-f-]");
    key(w, gdk::GDK_KEY_c, CTL);
    key(w, gdk::GDK_KEY_f, CTL);
    assert!(key(w, gdk::GDK_KEY_g, CTL));
    key(w, gdk::GDK_KEY_c, CTL);
    key(w, gdk::GDK_KEY_f, CTL);
    assert!(key(w, gdk::GDK_KEY_b, 0));
    key(w, gdk::GDK_KEY_c, CTL);
    key(w, gdk::GDK_KEY_f, CTL);
    assert!(key(w, gdk::GDK_KEY_g, 0));
    events_are("[C-c-][C-c C-f-][Quit][C-c-][C-c C-f-][C-c C-f: C-b, C-i, C-e or C-t][C-c-][C-c C-f-]\
                [C-c C-f: C-b, C-i, C-e or C-t]");
    assert_text(w, "\\texttt{|}");
    // C-M-c is not C-c; another prefix or the minibuffer: nothing
    assert!(!key(w, gdk::GDK_KEY_c, CTL | ALT));
    // SAFETY: the world's state
    unsafe {
        (&mut (*w).st).emacs_prefix = EMACS_PREFIX_CTRL_X;
        assert!(!key(w, gdk::GDK_KEY_c, CTL));
        (&mut (*w).st).emacs_prefix = EMACS_PREFIX_NONE;
        key(w, gdk::GDK_KEY_c, CTL);
        (&mut (*w).st).emacs_mini_mode = EMACS_MINI_CALLBACK;
        assert!(!key(w, gdk::GDK_KEY_bracketright, 0));
        (&mut (*w).st).emacs_mini_mode = EMACS_MINI_NONE;
    }
    for m in MODS {
        assert!(!key(w, m, 0)); // modifiers alone
    }
    // the prefix is still there
    set_text(buf(w), "\\begin{z}\n|");
    assert!(key(w, gdk::GDK_KEY_bracketright, 0));
    assert_text(w, "\\begin{z}\n\\end{z}|");
    events_are("[C-c-]");
    world_free(w);
}

/// The names offered are the last ones (of every tab): itemize and emph again
fn prime(w: *mut World) {
    assert!(env(w, Some("itemize"), None));
    // SAFETY: the world's tab
    unsafe {
        let mode = (&(*w).tab).mode.get();
        (&(*w).tab).mode.set(EDITOR_MODE_EMACS);
        key(w, gdk::GDK_KEY_c, CTL);
        key(w, gdk::GDK_KEY_m, CTL);
        answer_prompt(Some("emph"));
        (&(*w).tab).mode.set(mode);
    }
    set_text(buf(w), "|");
    events_clear();
}

fn emacs_prompts() {
    if no_display() {
        return;
    }
    let w = world_new("|", Some("/p/a.tex"), EDITOR_MODE_EMACS);
    prime(w);
    key(w, gdk::GDK_KEY_c, CTL);
    assert!(key(w, gdk::GDK_KEY_e, CTL));
    events_are("[C-c-][prompt Environment type (default itemize): |]");
    answer_prompt(Some(""));
    assert_text(w, "\\begin{itemize}\n    |\n\\end{itemize}");
    set_text(buf(w), "|");
    key(w, gdk::GDK_KEY_c, CTL);
    key(w, gdk::GDK_KEY_E, CTL);
    events_are("[C-c-][prompt Environment type (default itemize): |]");
    answer_prompt(Some("center"));
    key(w, gdk::GDK_KEY_c, CTL);
    key(w, gdk::GDK_KEY_e, CTL);
    events_are("[C-c-][prompt Environment type (default center): |]");
    answer_prompt(Some("\\bad"));
    events_are("[Not an environment name]");
    key(w, gdk::GDK_KEY_c, CTL);
    key(w, gdk::GDK_KEY_e, CTL);
    events_are("[C-c-][prompt Environment type (default center): |]");
    answer_prompt(None);
    set_text(buf(w), "x|");
    key(w, gdk::GDK_KEY_c, CTL);
    assert!(key(w, gdk::GDK_KEY_m, CTL));
    events_are("[C-c-][prompt Macro (default emph): |]");
    answer_prompt(Some("  \\underline "));
    assert_text(w, "x\\underline{|}");
    set_text(buf(w), "x|");
    key(w, gdk::GDK_KEY_c, CTL);
    key(w, gdk::GDK_KEY_m, CTL);
    events_are("[C-c-][prompt Macro (default underline): |]");
    answer_prompt(Some("\\"));
    assert_text(w, "x\\underline{|}");
    key(w, gdk::GDK_KEY_c, CTL);
    key(w, gdk::GDK_KEY_m, CTL);
    answer_prompt(Some("x y"));
    events_are("[C-c-][prompt Macro (default underline): |][Not a command name]");
    // :Env took the environment's default too
    set_text(buf(w), "|");
    assert!(env(w, Some(""), None));
    assert_text(w, "\\begin{center}\n    |\n\\end{center}");
    world_free(w);
}

fn find_type(w: *mut GtkWidget, t: glib::ffi::GType) -> *mut GtkWidget {
    // SAFETY: a widget tree
    unsafe {
        if glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), t) != 0 {
            return w;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = find_type(c, t);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn labels(w: *mut GtkWidget, s: &mut String) {
    // SAFETY: a widget tree
    unsafe {
        if glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), g::gtk_label_get_type()) != 0
            && g::gtk_widget_get_visible(w) != 0
        {
            s.push_str(&format!("[{}]", borrowed(g::gtk_label_get_label(w.cast())).unwrap_or("")));
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            labels(c, s);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

/// The dialog answered from the loop
unsafe extern "C" fn drive(data: *mut c_void) -> c_int {
    let w = data as *mut World;
    let overlay = g::gtk_window_get_child((*w).main_win.cast());
    let dialog = find_type(overlay, app_dialog_get_type());
    if dialog.is_null() {
        return glib::ffi::GTRUE; // G_SOURCE_CONTINUE
    }
    let entry = find_type(dialog, g::gtk_entry_get_type());
    let mut s = String::new();
    labels(dialog, &mut s);
    s.push_str(&format!(" entry {}", borrowed(g::gtk_editable_get_text(entry.cast())).unwrap_or("")));
    DIALOG_SEEN.with(|d| *d.borrow_mut() = Some(s));
    if let Some(typed) = DIALOG_TYPED.get() {
        let c = cstr(typed);
        g::gtk_editable_set_text(entry.cast(), c.as_ptr());
    }
    match DIALOG_ANSWER.get() {
        0 => app_dialog_response(dialog.cast(), APP_RESPONSE_OK),
        1 => app_dialog_response(dialog.cast(), APP_RESPONSE_CANCEL),
        2 => glib::gobject_ffi::g_signal_emit_by_name(find_type(entry, g::gtk_text_get_type()).cast(),
                                                      c"activate".as_ptr()), // Enter
        3 => app_dialog_dismiss_top((*w).main_win.cast()),
        _ => {}
    }
    glib::ffi::GFALSE // G_SOURCE_REMOVE
}

fn dialog_seen() -> Option<String> {
    DIALOG_SEEN.with(|d| d.borrow().clone())
}

fn chord(w: *mut World, keyval: i32, state: gdk::GdkModifierType, typed: Option<&'static str>, answer: i32) -> bool {
    // SAFETY: the world's state and label; the source runs while the world lives
    unsafe {
        (&mut (*w).st).np_chord_k = 1;
        g::gtk_label_set_text((&(*w).st).np_status_label.p().cast(), c"Ctrl+K".as_ptr());
        DIALOG_TYPED.set(typed);
        DIALOG_ANSWER.set(answer);
        DIALOG_SEEN.with(|d| *d.borrow_mut() = None);
        let id = glib::ffi::g_timeout_add(5, Some(drive), w.cast());
        let handled = key(w, keyval, state);
        if dialog_seen().is_none() {
            glib::ffi::g_source_remove(id);
        }
        handled
    }
}

fn status_text(w: *mut World) -> String {
    // SAFETY: the world's label
    unsafe { borrowed(g::gtk_label_get_text((&(*w).st).np_status_label.p().cast())).unwrap_or("").to_string() }
}

fn notepad_dialogs() {
    if no_display() {
        return;
    }
    let w = world_new("|", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    prime(w);
    assert!(chord(w, gdk::GDK_KEY_e, CTL, None, 0));
    // SAFETY: the world's state
    assert_eq!(unsafe { (&(*w).st).np_chord_k }, 0);
    assert_eq!(status_text(w), "");
    assert_eq!(dialog_seen().as_deref(),
               Some("[Insert Environment][Environment name (itemize, figure, align*...)][_Cancel][_Insert] entry itemize"));
    assert_text(w, "\\begin{itemize}\n    |\n\\end{itemize}");
    // Enter in the entry: the default response
    set_text(buf(w), "|");
    assert!(chord(w, gdk::GDK_KEY_E, CTL, Some("table"), 2));
    assert_text(w, "\\begin{table}\n    |\n\\end{table}");
    // Cancel, Escape: nothing; the name is offered still
    set_text(buf(w), "|");
    assert!(chord(w, gdk::GDK_KEY_e, CTL, Some("other"), 1));
    assert!(chord(w, gdk::GDK_KEY_e, CTL, Some("other"), 3));
    assert_text(w, "|");
    assert!(chord(w, gdk::GDK_KEY_e, CTL, Some("bad name"), 0));
    assert_eq!(dialog_seen().as_deref(),
               Some("[Insert Environment][Environment name (itemize, figure, align*...)][_Cancel][_Insert] entry table"));
    events_are("[Not an environment name]");
    assert_text(w, "|");
    // Ctrl+K Ctrl+W: a command
    set_text(buf(w), "|word|");
    assert!(chord(w, gdk::GDK_KEY_w, CTL, Some("\\textsc"), 0));
    assert_eq!(dialog_seen().as_deref(),
               Some("[Wrap in Command][Command name, without the backslash (emph, textbf, underline...)][_Cancel]\
                     [_Wrap] entry emph"));
    assert_text(w, "\\textsc{word}|");
    set_text(buf(w), "|");
    assert!(chord(w, gdk::GDK_KEY_W, CTL | SHF, None, 0));
    let seen = dialog_seen().expect("a dialog");
    assert_eq!(&seen[seen.len() - 6..], "textsc");
    assert_text(w, "\\textsc{|}");
    // Other second keys stay the chord's
    assert!(!chord(w, gdk::GDK_KEY_e, 0, None, 0));
    assert!(!chord(w, gdk::GDK_KEY_e, CTL | ALT, None, 0));
    assert!(!chord(w, gdk::GDK_KEY_x, CTL, None, 0));
    assert!(!chord(w, gdk::GDK_KEY_b, CTL, None, 0));
    assert!(!chord(w, gdk::GDK_KEY_Return, 0, None, 0));
    assert!(dialog_seen().is_none());
    // SAFETY: the world's state
    assert_ne!(unsafe { (&(*w).st).np_chord_k }, 0);
    assert_eq!(status_text(w), "Ctrl+K");
    world_free(w);
    DIALOG_SEEN.with(|d| *d.borrow_mut() = None);
}

fn moves() {
    if no_display() {
        return;
    }
    //                           0          11      19         30
    let w = world_new("\\begin{a}\n\\begin{b}\nx|\n\\end{b}\n\\end{a}\n", Some("/p/a.tex"), EDITOR_MODE_EMACS);
    // C-M-a: the \begin around; again: the outer one
    assert!(key(w, gdk::GDK_KEY_a, CTL | ALT));
    assert_text(w, "\\begin{a}\n|\\begin{b}\nx\n\\end{b}\n\\end{a}\n");
    // At a \begin: its own environment is the enclosing one (latex_edit)
    set_text(buf(w), "\\begin{a}\n\\begin{b}\nx|\n\\end{b}\n\\end{a}\n");
    assert!(key(w, gdk::GDK_KEY_e, CTL | ALT));
    assert_text(w, "\\begin{a}\n\\begin{b}\nx\n\\end{b}|\n\\end{a}\n");
    // Again: the end of the one around
    assert!(key(w, gdk::GDK_KEY_E, CTL | ALT));
    assert_text(w, "\\begin{a}\n\\begin{b}\nx\n\\end{b}\n\\end{a}|\n");
    // Nothing around
    set_text(buf(w), "x|");
    key(w, gdk::GDK_KEY_e, CTL | ALT);
    key(w, gdk::GDK_KEY_a, CTL | ALT);
    events_are("[No closed environment here][No environment here]");
    // Unclosed: C-M-a goes, C-M-e does not
    set_text(buf(w), "\\begin{a}\nx|");
    key(w, gdk::GDK_KEY_e, CTL | ALT);
    events_are("[No closed environment here]");
    key(w, gdk::GDK_KEY_a, CTL | ALT);
    assert_text(w, "|\\begin{a}\nx");
    // Inside a closed one at its end, the outer not closed
    set_text(buf(w), "\\begin{a}\n\\begin{b}\\end{b}|");
    key(w, gdk::GDK_KEY_e, CTL | ALT);
    events_are("[No closed environment here]");
    // C-a, C-e alone are not taken
    assert!(!key(w, gdk::GDK_KEY_a, CTL));
    assert!(!key(w, gdk::GDK_KEY_e, ALT));
    // Notepad Ctrl+Shift+\ / |: the partner, else the \begin around
    // SAFETY: the world's tab
    unsafe { (&(*w).tab).mode.set(EDITOR_MODE_NOTEPAD) };
    set_text(buf(w), "\\begin{a}\nx\n\\e|nd{a}");
    assert!(key(w, gdk::GDK_KEY_bar, CTL | SHF));
    assert_text(w, "|\\begin{a}\nx\n\\end{a}");
    assert!(key(w, gdk::GDK_KEY_backslash, CTL | SHF));
    assert_text(w, "\\begin{a}\nx\n|\\end{a}");
    set_text(buf(w), "\\begin{a}\nx|\n\\end{a}");
    assert!(key(w, gdk::GDK_KEY_bar, CTL | SHF));
    assert_text(w, "|\\begin{a}\nx\n\\end{a}");
    // A token with no partner: nothing, even inside another
    set_text(buf(w), "\\begin{a}\n\\end{b|}\n\\end{a}");
    assert!(key(w, gdk::GDK_KEY_bar, CTL | SHF));
    events_are("[No environment here]");
    assert!(!key(w, gdk::GDK_KEY_backslash, CTL));
    assert!(!key(w, gdk::GDK_KEY_bar, CTL | SHF | ALT));
    // editor_latex_match_pair(): the partner of the token at pos, a picture before
    plain_set(buf(w), "x\\begin{ab}\n\\end{ab}");
    let mut it = iter();
    // SAFETY: the world's buffer
    unsafe {
        g::gtk_text_buffer_get_start_iter(buf(w), &mut it);
        g::gtk_text_buffer_insert_paintable(buf(w), &mut it, gdk::gdk_paintable_new_empty(1, 1));
        g::gtk_text_buffer_get_iter_at_offset(buf(w), &mut it, 9);
    }
    assert!(match_pair(&tabp(w), &mut it));
    assert_eq!(offset(&it), 13);
    assert!(match_pair(&tabp(w), &mut it));
    assert_eq!(offset(&it), 2);
    // SAFETY: the world's buffer
    unsafe { g::gtk_text_buffer_get_iter_at_offset(buf(w), &mut it, 1) };
    assert!(!match_pair(&tabp(w), &mut it));
    assert_eq!(offset(&it), 1);
    // Folded (invisible) text before: offsets still those of the buffer
    plain_set(buf(w), "hidden\n\\begin{ab}\n\\end{ab}");
    // SAFETY: the world's buffer
    unsafe {
        let tag = g::gtk_text_buffer_create_tag(buf(w), null_mut(), c"invisible".as_ptr(), 1 as c_int,
                                                std::ptr::null::<c_char>());
        let (mut s0, mut s1) = (iter(), iter());
        g::gtk_text_buffer_get_iter_at_offset(buf(w), &mut s0, 0);
        g::gtk_text_buffer_get_iter_at_offset(buf(w), &mut s1, 7);
        g::gtk_text_buffer_apply_tag(buf(w), tag, &s0, &s1);
        g::gtk_text_buffer_get_iter_at_offset(buf(w), &mut it, 9);
    }
    assert!(match_pair(&tabp(w), &mut it));
    assert_eq!(offset(&it), 18);
    world_free(w);
}

/// Typed at the cursor, as a key would
fn type_text(w: *mut World, text: &str) {
    let c = cstr(text);
    // SAFETY: the world's buffer
    unsafe {
        g::gtk_text_buffer_begin_user_action(buf(w));
        g::gtk_text_buffer_insert_at_cursor(buf(w), c.as_ptr(), -1);
        g::gtk_text_buffer_end_user_action(buf(w));
    }
}

fn backspace(w: *mut World) {
    // SAFETY: the world's buffer
    unsafe {
        let mut c = iter();
        g::gtk_text_buffer_get_iter_at_mark(buf(w), &mut c, g::gtk_text_buffer_get_insert(buf(w)));
        let mut p = c;
        g::gtk_text_iter_backward_char(&mut p);
        g::gtk_text_buffer_begin_user_action(buf(w));
        g::gtk_text_buffer_delete(buf(w), &mut p, &mut c);
        g::gtk_text_buffer_end_user_action(buf(w));
    }
}

fn cursor_at(w: *mut World, offset: i32) {
    // SAFETY: the world's buffer
    unsafe {
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_offset(buf(w), &mut it, offset);
        g::gtk_text_buffer_place_cursor(buf(w), &it);
    }
}

fn iter_at(w: *mut World, offset: i32) -> g::GtkTextIter {
    let mut it = iter();
    // SAFETY: the world's buffer
    unsafe { g::gtk_text_buffer_get_iter_at_offset(buf(w), &mut it, offset) };
    it
}

fn insert(w: *mut World, it: &mut g::GtkTextIter, text: &str) {
    let c = cstr(text);
    // SAFETY: the world's buffer and one of its iterators
    unsafe { g::gtk_text_buffer_insert(buf(w), it, c.as_ptr(), -1) };
}

fn linked() {
    if no_display() {
        return;
    }
    let w = world_new("\\begin{ab}\nx\n\\end{ab}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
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
    // SAFETY: the world's buffer
    unsafe {
        g::gtk_text_buffer_undo(buf(w));
        assert_text(w, "\\begin{|}\nx\n\\end{}");
        g::gtk_text_buffer_redo(buf(w));
        assert_plain(w, "\\begin{q*}\nx\n\\end{q*}");
        g::gtk_text_buffer_undo(buf(w));
    }
    assert_plain(w, "\\begin{}\nx\n\\end{}");
    world_free(w);

    // From the \end; the cursor at the name's end stays linked
    let w = world_new("\\begin{ab}\n\\end{ab}", Some("/p/a.tex"), EDITOR_MODE_EMACS);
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
    let w = world_new("\\begin{ab}\nxx\n\\end{ab}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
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
    let w = world_new("\\begin{ab}\nxx\n\\end{ab}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    cursor_at(w, 8);
    type_text(w, "}");
    type_text(w, "d");
    assert_text(w, "\\begin{a}d|b}\nxx\n\\end{ab}");
    world_free(w);

    // A line without \begin or \end: no link; two names on one line
    let w = world_new("\\begin{a}\\end{a} \\begin{b} x\n\\end{b}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    cursor_at(w, 25); // \begin{b|}
    type_text(w, "b");
    assert_text(w, "\\begin{a}\\end{a} \\begin{bb|} x\n\\end{bb}");
    cursor_at(w, 15); // \end{a|}
    type_text(w, "a");
    assert_text(w, "\\begin{aa}\\end{aa|} \\begin{bb} x\n\\end{bb}");
    world_free(w);

    // The caller's iterator is valid after the partner changed
    let w = world_new("\\begin{a}\n\\end{a}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    cursor_at(w, 16); // \end{a|}
    let mut it = iter_at(w, 16);
    insert(w, &mut it, "bc");
    assert_eq!(offset(&it), 20);
    // SAFETY: an iterator
    assert_eq!(unsafe { g::gtk_text_iter_get_char(&it) }, '}' as u32);
    assert_text(w, "\\begin{abc}\n\\end{abc|}");
    // A deletion too
    let mut a = iter_at(w, 18);
    let mut b = iter_at(w, 20);
    // SAFETY: the world's buffer and two of its iterators
    unsafe { g::gtk_text_buffer_delete(buf(w), &mut a, &mut b) };
    assert_eq!(offset(&a), 16);
    assert_eq!(offset(&b), 16);
    assert_text(w, "\\begin{a}\n\\end{a|}");
    world_free(w);

    // The { before the name deleted: the link ends
    let w = world_new("\\begin{ab}\n\\end{ab}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    cursor_at(w, 7); // \begin{|ab}
    backspace(w);
    type_text(w, "x");
    assert_text(w, "\\beginx|ab}\n\\end{ab}");
    world_free(w);
    // The } after it deleted: the link ends
    let w = world_new("\\begin{ab}\n\\end{ab}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    cursor_at(w, 9); // \begin{ab|}
    let mut a = iter_at(w, 9);
    let mut b = iter_at(w, 10);
    // SAFETY: the world's buffer and two of its iterators
    unsafe { g::gtk_text_buffer_delete(buf(w), &mut a, &mut b) };
    type_text(w, "x");
    assert_text(w, "\\begin{abx|\n\\end{ab}");
    world_free(w);
    // The cursor moved off the name (to a line without \begin / \end): an
    // edit in the name afterwards is not mirrored
    let w = world_new("\\begin{ab}\nx\n\\end{ab}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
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
    let w = world_new("\\begin{a}\n\\end{a}", Some("/p/a.bib"), EDITOR_MODE_NOTEPAD);
    cursor_at(w, 8);
    type_text(w, "b");
    assert_text(w, "\\begin{ab|}\n\\end{a}");
    world_free(w);
}

fn linked_vim_and_views() {
    if no_display() {
        return;
    }
    let w = world_new("\\begin{a}\n\\end{a}", Some("/p/a.tex"), EDITOR_MODE_VIM);
    // Vim's own undo replays edits: their partners come with them
    // SAFETY: the world's Vim engine
    unsafe { vim_feed_keys((*w).vim.as_ref().unwrap(), b"lllllllaxy\x1b") };
    assert_text(w, "\\begin{ax|y}\n\\end{axy}" /* Escape: back one */);
    // SAFETY: the world's Vim engine
    unsafe { vim_feed_keys((*w).vim.as_ref().unwrap(), b"u") };
    assert_plain(w, "\\begin{a}\n\\end{a}");
    world_free(w);

    // Two views of the buffer: each renames once
    let w = world_new("\\begin{a}\n\\end{a}", Some("/p/a.tex"), EDITOR_MODE_NOTEPAD);
    // SAFETY: a second tab like the world's and a copy of its state (as C
    // copies the structs), alive until the case ends
    unsafe {
        let tab2 = crate::support::editor::tab_new((*w).app, None);
        tab2.path.set((&(*w).tab).path.get().as_deref());
        tab2.mode.set((&(*w).tab).mode.get());
        tab2.buffer.set_ptr((*w).buffer);
        let mut st2 = Planted::new();
        std::ptr::write(st2.ptr(), std::ptr::read((*w).st.ptr()));
        // Written over the copy's link, which holds no count of its own
        std::ptr::write(&mut st2.tab, std::rc::Rc::downgrade(&tab2));
        st2.plant(&tab2);
        // Its own view
        tab2.view.set_ptr(g::gtk_text_view_new_with_buffer((*w).buffer));
        glib::gobject_ffi::g_object_ref_sink(tab2.view.ptr().cast());
        editor_latex_attach(&tab2);
        editor_latex_attach(&tab2);
        cursor_at(w, 8);
        type_text(w, "b");
        assert_text(w, "\\begin{ab|}\n\\end{ab}");
        g::gtk_text_buffer_undo(buf(w));
        assert_text(w, "\\begin{a|}\n\\end{a}");
        // The second view gone: the first still renames
        glib::gobject_ffi::g_object_unref(tab2.view.ptr().cast());
        cursor_at(w, 0);
        cursor_at(w, 8);
        type_text(w, "c");
        assert_text(w, "\\begin{ac|}\n\\end{ac}");
        std::mem::forget(st2);
        std::mem::forget(tab2);
    }
    world_free(w);
}

/// gtk_glue's connect_edited_after(): run after each edit with its place, the
/// iterator of whoever edits set by the handler, nothing once the owner is gone
fn edited_after() {
    use gtk4::prelude::*;
    use std::{cell::RefCell, rc::Rc};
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
