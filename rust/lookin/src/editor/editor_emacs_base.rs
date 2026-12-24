//! The base of the Emacs mode (editor/editor_emacs.rs): its state, the echo
//! area, the minibuffer opened and closed, point and the mark.
#![forbid(unsafe_code)]

use crate::core::app_types::Tab;
use crate::editor::editor_defs::{tab_buffer, tab_path_or_name, tab_view};
use crate::editor::editor_emacs_history::history_start;
use crate::editor::editor_info::editor_info_clear_diag_classes;
use crate::editor::editor_modes_private::{with_state, EditorModeState, EmacsMiniMode, EmacsPromptFunc, EMACS_MINI_CALLBACK,
                                          EMACS_MINI_ISEARCH_BWD, EMACS_MINI_ISEARCH_FWD, EMACS_MINI_NONE, EMACS_MINI_QUERY,
                                          EMACS_PREFIX_NONE, EMACS_PREFIX_READ};
pub use crate::gdk::to_lower as lower;
use crate::gdk::to_unicode;
use crate::glib::{Gboolean, FALSE, TRUE};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, CStr};

pub const ISEARCH_TAG: &CStr = c"emacs_isearch";
pub const ISEARCH_LAZY_TAG: &CStr = c"emacs_isearch_lazy";

pub fn key(k: c_int) -> c_uint {
    k as c_uint
}

pub fn is_modifier(keyval: c_uint) -> bool {
    (keyval >= key(gdk::GDK_KEY_Shift_L) && keyval <= key(gdk::GDK_KEY_Hyper_R))
    || keyval == key(gdk::GDK_KEY_ISO_Level3_Shift)
}

/// A value of the mode state of tab (the default without one)
pub fn get<T: Default>(tab: &Tab, f: impl FnOnce(&mut EditorModeState) -> T) -> T {
    with_state(tab, f).unwrap_or_default()
}

/// Change the mode state of tab (nothing without one)
pub fn set(tab: &Tab, f: impl FnOnce(&mut EditorModeState)) {
    with_state(tab, f);
}

pub fn mb_entry(tab: &Tab) -> Option<gtk4::Entry> {
    get(tab, |s| s.emacs_mb_entry.clone())
}

pub fn mb_prompt(tab: &Tab) -> Option<gtk4::Label> {
    get(tab, |s| s.emacs_mb_prompt.clone())
}

pub fn mb_echo(tab: &Tab) -> Option<gtk4::Label> {
    get(tab, |s| s.emacs_mb_echo.clone())
}

/// What the command before was, for those that go on with it
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    #[default]
    Other,
    Kill,
    Yank,
    Macro,
}

const MARKS_MAX: usize = 16;

pub const RECTANGLE_TAG: &CStr = c"emacs_rectangle";
pub const COLUMN_MAX: c_int = 10_000;

/// The columns of rectangle-mark-mode (editor_emacs_rect_mode), of point and
/// of the mark: they may be past the end of the line
#[derive(Default, Clone, Copy)]
pub struct Rectangle {
    pub column: c_int,
    pub mark_column: c_int,
    /// The line and column C-x C-x left point at, and how it went there
    pub corner: Option<(c_int, c_int)>,
    pub sideways: bool,
}

/// What takes the answer of emacs_prompt()
pub type EmacsAnswer = std::rc::Rc<dyn Fn(&Tab, Option<&str>, Option<&str>)>;

/// What the character read is for: the tab, it, the argument
pub type ReadFn = fn(&Tab, char, c_int);

/// The argument being typed: C-u C-u, C-u 12, C-u - 3
#[derive(Default, Clone, Copy)]
struct Argument {
    times: u32, // C-u pressed
    digits: Option<c_int>,
    minus: bool,
    keys: usize, // pressed for it
    goes_on: bool, // the last key was one of it
}

const ARGUMENT_MAX: c_int = 1_000_000;

/// The mark and the commands of a tab
#[derive(Default)]
struct Past {
    last: Command,
    failed: bool,
    this: Command,
    marks: Vec<gtk4::TextMark>, // the older marks, for C-u C-SPC; the last one last
    arg: Argument,
    rectangle: Option<(Rectangle, gtk4::glib::SignalHandlerId)>, // C-x SPC
    moving: bool, // a key of the mode runs
    reading: Option<(c_int, ReadFn, Command)>, // the command waiting for a character, its argument, the one before it
}

fn past<R>(tab: &Tab, f: impl FnOnce(&mut Past) -> R) -> R {
    f(&mut tab.ext.get_or_init::<RefCell<Past>>().borrow_mut())
}

/// The rectangle of rectangle-mark-mode (None: not in it)
pub fn rectangle(tab: &Tab) -> Option<Rectangle> {
    past(tab, |p| p.rectangle.as_ref().map(|r| r.0))
}

/// The mode starts; watch: its handler on the buffer
pub fn rectangle_start(tab: &Tab, r: Rectangle, watch: gtk4::glib::SignalHandlerId) {
    past(tab, |p| p.rectangle = Some((r, watch)));
}

pub fn rectangle_set(tab: &Tab, r: Rectangle) {
    past(tab, |p| {
        if let Some(old) = p.rectangle.as_mut() {
            old.0 = r;
        }
    });
}

/// The mode ends (nothing when it is not on)
pub fn rectangle_end(tab: &Tab) {
    let Some((_, watch)) = past(tab, |p| p.rectangle.take()) else { return };
    let Some(b) = tab_buffer(tab) else { return };
    b.disconnect(watch);
    if let Some(tag) = b.tag_table().lookup(RECTANGLE_TAG.to_str().unwrap_or_default()) {
        b.remove_tag(&tag, &b.start_iter(), &b.end_iter());
    }
}

/// Whether a key moves point now
pub fn rectangle_moving(tab: &Tab) -> bool {
    past(tab, |p| p.moving)
}

pub fn rectangle_set_moving(tab: &Tab, moving: bool) {
    past(tab, |p| p.moving = moving);
}

/// The mark the selection goes from (None: not active, or a rectangle)
pub fn selection_mark(tab: &Tab) -> Option<gtk4::TextMark> {
    get(tab, |s| s.emacs_mark.clone().filter(|_| s.emacs_mark_active != FALSE)).filter(|_| rectangle(tab).is_none())
}

/// The command could do nothing (the end of the text, no match): a keyboard
/// macro stops there
pub fn fail(tab: &Tab) {
    past(tab, |p| p.failed = true);
}

/// Whether a command failed since asked last
pub fn take_failure(tab: &Tab) -> bool {
    past(tab, |p| std::mem::take(&mut p.failed))
}

thread_local! {
    static PROSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a file is written in a language of people, by its name
fn is_prose(name: &[u8]) -> bool {
    const TEXTS: [&[u8]; 8] = [b"txt", b"text", b"md", b"markdown", b"org", b"rst", b"adoc", b"tex"];
    let extension = name.rsplit(|&c| c == b'.' || c == b'/').next().unwrap_or_default().to_ascii_lowercase();
    name.contains(&b'.') && TEXTS.contains(&extension.as_slice())
}

/// Whether the running command is in a text, not in code or data: there an
/// apostrophe is part of a word, and quotes delimit nothing (text-mode)
pub fn in_prose() -> bool {
    PROSE.get()
}

/// A command starts
pub fn next_command(tab: &Tab) {
    PROSE.set(is_prose(&tab_path_or_name(tab).unwrap_or_default()));
    past(tab, |p| p.last = std::mem::take(&mut p.this));
}

pub fn last_command(tab: &Tab) -> Command {
    past(tab, |p| p.last)
}

/// What the running command is
pub fn set_command(tab: &Tab, command: Command) {
    past(tab, |p| p.this = command);
}

/// The numeric argument of the running command (None: there is none)
pub fn argument(tab: &Tab) -> Option<c_int> {
    let a = past(tab, |p| p.arg);
    if a.times == 0 {
        return None;
    }
    let n = a.digits.unwrap_or(if a.minus { 1 } else { 4_i32.saturating_pow(a.times).min(ARGUMENT_MAX) });
    Some(if a.minus { -n } else { n })
}

/// The argument as the echo area shows it
fn argument_text(tab: &Tab) -> String {
    let a = past(tab, |p| p.arg);
    let mut shown = "C-u".to_string();
    if a.digits.is_none() {
        shown.push_str(&" C-u".repeat(a.times.saturating_sub(1) as usize));
    }
    if a.minus {
        shown.push_str(" -");
    }
    if let Some(n) = a.digits {
        shown.push_str(&format!(" {n}"));
    }
    shown + "-"
}

fn argument_shown(tab: &Tab) {
    emacs_echo(tab, &argument_text(tab));
}

/// C-u: an argument, four times larger with each
pub fn argument_start(tab: &Tab) {
    past(tab, |p| {
        p.arg.times = (p.arg.times + 1).min(20);
        p.arg.goes_on = true;
        p.arg.keys += 1;
    });
    argument_shown(tab);
}

/// A digit or "-" after C-u; false: another key, the command to run
pub fn argument_key(tab: &Tab, c: Option<char>) -> bool {
    let used = past(tab, |p| {
        let a = &mut p.arg;
        match c {
            _ if a.times == 0 => return false,
            Some('-') if a.digits.is_none() && !a.minus => a.minus = true,
            Some(c) if c.is_ascii_digit() => {
                let n = a.digits.unwrap_or(0).saturating_mul(10).saturating_add(c as c_int - '0' as c_int);
                a.digits = Some(n.min(ARGUMENT_MAX));
            }
            _ => return false,
        }
        a.goes_on = true;
        a.keys += 1;
        true
    });
    if used {
        argument_shown(tab);
    }
    used
}

/// Whether the key just run was one of the argument (asked once a key)
pub fn argument_goes_on(tab: &Tab) -> bool {
    past(tab, |p| std::mem::take(&mut p.arg.goes_on))
}

/// How many keys it took
pub fn argument_keys(tab: &Tab) -> usize {
    past(tab, |p| p.arg.keys)
}

pub fn argument_end(tab: &Tab) {
    // The command said nothing: the argument no longer shows
    let shown = get(tab, |s| s.emacs_mb_echo.as_ref().map(|l| l.text()));
    if argument(tab).is_some() && shown.is_some_and(|t| t == argument_text(tab)) {
        emacs_echo(tab, "");
    }
    past(tab, |p| p.arg = Argument::default());
}

/// The next character typed is for f (M-z, quoted-insert)
pub fn read_char(tab: &Tab, prompt: &str, n: c_int, f: ReadFn) {
    past(tab, |p| p.reading = Some((n, f, p.last)));
    set(tab, |s| s.emacs_prefix = EMACS_PREFIX_READ);
    emacs_echo(tab, prompt);
}

/// The character read_char() waited for (None: a key that is none)
pub fn char_read(tab: &Tab, c: Option<char>) {
    set(tab, |s| s.emacs_prefix = EMACS_PREFIX_NONE);
    emacs_echo(tab, "");
    if let (Some((n, f, last)), Some(c)) = (past(tab, |p| p.reading.take()), c) {
        past(tab, |p| p.last = last); // its two keys are one command
        f(tab, c, n);
    }
}

/// The character a key types
pub fn key_char(keyval: c_uint) -> Option<char> {
    let c = match keyval as c_int {
        gdk::GDK_KEY_Return | gdk::GDK_KEY_KP_Enter => return Some('\n'),
        gdk::GDK_KEY_Tab => return Some('\t'),
        _ => char::from_u32(to_unicode(keyval)),
    };
    c.filter(|c| !c.is_control())
}

fn move_mark(tab: &Tab, b: &gtk4::TextBuffer, it: &gtk4::TextIter) {
    match get(tab, |s| s.emacs_mark.clone()) {
        Some(m) => b.move_mark(&m, it),
        None => {
            let m = b.create_mark(Some("emacs_mark"), it, true);
            set(tab, |s| s.emacs_mark = Some(m));
        }
    }
}

/// Set the mark of C-SPC at it (left gravity); C-u C-SPC goes back to the
/// one before
pub fn set_mark(tab: &Tab, it: &gtk4::TextIter) {
    let Some(b) = tab_buffer(tab) else { return };
    if let Some(old) = get(tab, |s| s.emacs_mark.clone()) {
        let old = b.create_mark(None, &b.iter_at_mark(&old), true);
        let gone = past(tab, |p| {
            p.marks.push(old);
            (p.marks.len() > MARKS_MAX).then(|| p.marks.remove(0))
        });
        if let Some(gone) = gone {
            b.delete_mark(&gone);
        }
    }
    move_mark(tab, &b, it);
}

/// Move the mark, the one before it staying the same
pub fn replace_mark(tab: &Tab, it: &gtk4::TextIter) {
    if let Some(b) = tab_buffer(tab) {
        move_mark(tab, &b, it);
    }
}

/// C-u C-SPC: point goes to the mark, the mark to the one before it
pub fn pop_mark(tab: &Tab) {
    let Some(b) = tab_buffer(tab) else { return };
    let Some(mark) = get(tab, |s| s.emacs_mark.clone()) else {
        emacs_echo(tab, "No mark set in this buffer");
        return;
    };
    let to = b.iter_at_mark(&mark);
    if let Some(before) = past(tab, |p| p.marks.pop()) {
        // The mark left goes last in turn
        let left = b.create_mark(None, &to, true);
        past(tab, |p| p.marks.insert(0, left));
        move_mark(tab, &b, &b.iter_at_mark(&before));
        b.delete_mark(&before);
    }
    set(tab, |s| s.emacs_mark_active = FALSE);
    move_point(tab, &to);
}

/// C-x C-x: point and the mark change places, the region active
pub fn exchange_mark(tab: &Tab) {
    let Some(b) = tab_buffer(tab) else { return };
    let Some(mark) = get(tab, |s| s.emacs_mark.clone()) else {
        emacs_echo(tab, "No mark set in this buffer");
        return;
    };
    let (to, point) = (b.iter_at_mark(&mark), b.iter_at_mark(&b.get_insert()));
    move_mark(tab, &b, &point);
    set(tab, |s| s.emacs_mark_active = TRUE);
    move_point(tab, &to);
}

/// Show msg in the echo area (tab NULL or an editor tab)
pub fn emacs_echo(tab: &Tab, msg: &str) {
    let Some(echo) = with_state(tab, |s| {
        s.diag_shown = FALSE;
        s.emacs_mb_echo.clone()
    }) else {
        return;
    };
    if let Some(echo) = echo {
        editor_info_clear_diag_classes(echo.upcast_ref());
        crate::test_hooks::label_set_text(&echo, msg);
    }
}

pub fn is_isearch(tab: &Tab) -> bool {
    matches!(get(tab, |s| s.emacs_mini_mode), EMACS_MINI_ISEARCH_FWD | EMACS_MINI_ISEARCH_BWD)
}

/// Case-insensitive unless the query has an upper-case letter
pub fn isearch_flags(q: &str) -> gtk4::TextSearchFlags {
    if q.chars().any(char::is_uppercase) {
        gtk4::TextSearchFlags::TEXT_ONLY
    } else {
        gtk4::TextSearchFlags::TEXT_ONLY | gtk4::TextSearchFlags::CASE_INSENSITIVE
    }
}

/// bg: a palette role ("@editor_match")
pub fn isearch_tag(b: &gtk4::TextBuffer, name: &CStr, bg: &CStr) -> gtk4::TextTag {
    let t = crate::theme::text_tags::text_tag_create(b, Some(name), true,
                                                      &[(c"background", crate::theme::text_tags::TagVal::S(bg))]);
    // Above the syntax highlighting and the selection-like tags
    t.set_priority(b.tag_table().size() - 1);
    t
}

pub fn isearch_clear_highlight(buffer: &gtk4::TextBuffer) {
    let (s, e) = buffer.bounds();
    for name in [ISEARCH_TAG, ISEARCH_LAZY_TAG] {
        if let Some(t) = buffer.tag_table().lookup(name.to_str().unwrap_or_default()) {
            buffer.remove_tag(&t, &s, &e);
        }
    }
}

pub fn isearch_end(tab: &Tab) {
    if let Some(b) = tab_buffer(tab) {
        isearch_clear_highlight(&b);
    }
    set(tab, |s| {
        if let Some(v) = s.emacs_is_steps.as_mut() {
            v.clear();
        }
    });
}

/// Close the minibuffer (tab: an editor tab whose Emacs widgets are built)
pub fn emacs_close_minibuffer(tab: &Tab) {
    if is_isearch(tab) {
        isearch_end(tab);
    } else if get(tab, |s| s.emacs_mini_mode) == EMACS_MINI_QUERY {
        if let Some(b) = tab_buffer(tab) {
            isearch_clear_highlight(&b);
        }
    }
    set(tab, |s| {
        s.emacs_mini_mode = EMACS_MINI_NONE;
        s.emacs_prefix = EMACS_PREFIX_NONE;
        s.emacs_prompt_cb = None;
        s.emacs_prompt_data = None;
        s.emacs_completions = None;
    });
    if let Some(w) = mb_prompt(tab) {
        w.set_visible(false);
    }
    if let Some(w) = mb_entry(tab) {
        w.set_visible(false);
    }
    if let Some(w) = mb_echo(tab) {
        w.set_visible(true);
    }
    if let Some(v) = tab_view(tab) {
        v.grab_focus();
    }
}

/// The candidates Tab completes the minibuffer's text to (of its last word
/// with last_word; tab an editor tab)
pub fn emacs_prompt_set_completions(tab: &Tab, candidates: Vec<String>, last_word: bool) {
    set(tab, |s| {
        s.emacs_completions = Some(candidates);
        s.emacs_complete_word = last_word as Gboolean;
    });
}

pub fn emacs_open_minibuffer(tab: &Tab, mode: EmacsMiniMode, prompt: &str, default_val: &str) {
    set(tab, |s| {
        s.emacs_mini_mode = mode;
        s.emacs_completions = None;
    });
    let (Some(p), Some(entry), Some(echo)) = (mb_prompt(tab), mb_entry(tab), mb_echo(tab)) else { return };
    p.set_text(prompt);
    history_start(prompt);
    // The text of the last prompt goes: not a step of the search that starts
    set(tab, |s| s.emacs_is_setting = TRUE);
    entry.set_text(default_val);
    set(tab, |s| s.emacs_is_setting = FALSE);
    p.set_visible(true);
    entry.set_visible(true);
    echo.set_visible(false);
    entry.grab_focus();
}

/// Ask with prompt in the minibuffer (initial: the text it starts with);
/// cb gets the answer and data (tab: an editor tab whose Emacs widgets are
/// built)
pub fn emacs_prompt(tab: &Tab, prompt: &str, initial: &str, cb: EmacsPromptFunc, data: Option<String>) {
    set(tab, |s| s.emacs_prompt_data = None);
    emacs_open_minibuffer(tab, EMACS_MINI_CALLBACK, prompt, initial);
    set(tab, |s| {
        s.emacs_prompt_cb = cb;
        s.emacs_prompt_data = data;
    });
    if let Some(e) = mb_entry(tab) {
        e.set_position(-1);
    }
}

/// Move point; while the mark is active the region between mark and point
/// is the selection, so only the insert mark moves.
pub fn move_point(tab: &Tab, it: &gtk4::TextIter) {
    let Some(b) = tab_buffer(tab) else { return };
    match selection_mark(tab) {
        Some(mark) => b.select_range(it, &b.iter_at_mark(&mark)),
        None => b.place_cursor(it),
    }
    if let Some(v) = tab_view(tab) {
        v.scroll_mark_onscreen(&b.get_insert());
    }
}

/// Deactivate the mark and drop the visible region, keeping point.
pub fn emacs_deactivate_mark(tab: &Tab) {
    set(tab, |s| s.emacs_mark_active = FALSE);
    rectangle_end(tab);
    if let Some(b) = tab_buffer(tab) {
        b.place_cursor(&b.iter_at_mark(&b.get_insert()));
    }
}

/// Run f; whether it changed the text (inserted, deleted, even the same)
pub fn changes_text(b: &gtk4::TextBuffer, f: impl FnOnce()) -> bool {
    let changed = std::rc::Rc::new(std::cell::Cell::new(false));
    let handler = b.connect_changed({
        let changed = changed.clone();
        move |_| changed.set(true)
    });
    f();
    b.disconnect(handler);
    changed.get()
}

/// Show a hint (completions, "[No match]") beside the minibuffer entry
pub fn emacs_minibuffer_hint(tab: &Tab, hint: &str) {
    if let Some(echo) = mb_echo(tab) {
        echo.set_text(hint);
        echo.set_visible(true);
    }
}
