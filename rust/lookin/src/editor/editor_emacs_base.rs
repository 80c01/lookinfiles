//! The base of the Emacs mode (editor/editor_emacs.rs): its state, the echo
//! area, the minibuffer opened and closed, point and the mark.
#![forbid(unsafe_code)]

use crate::core::app_types::EditorTab;
use crate::core::app_types::Tab;
use crate::editor::editor_emacs_history::history_start;
use crate::editor::editor_info::editor_info_clear_diag_classes;
use crate::editor::editor_modes_private::{EditorModeState, EmacsMiniMode, EmacsPrefix, EmacsPromptFunc};
use gtk4::gdk::Key;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

pub const ISEARCH_TAG: &str = "emacs_isearch";
pub const ISEARCH_LAZY_TAG: &str = "emacs_isearch_lazy";

pub fn is_modifier(keyval: Key) -> bool {
    (keyval >= Key::Shift_L && keyval <= Key::Hyper_R) || keyval == Key::ISO_Level3_Shift
}

/// A value of the mode state of tab (the default without one)
pub fn get<T: Default>(tab: &Tab, f: impl FnOnce(&mut EditorModeState) -> T) -> T {
    tab.with_mode_state(f).unwrap_or_default()
}

/// Change the mode state of tab (nothing without one)
pub fn set(tab: &Tab, f: impl FnOnce(&mut EditorModeState)) {
    tab.with_mode_state(f);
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

pub const RECTANGLE_TAG: &str = "emacs_rectangle";
pub const COLUMN_MAX: i32 = 10_000;

/// The columns of rectangle-mark-mode (editor_emacs_rect_mode), of point and
/// of the mark: they may be past the end of the line
#[derive(Default, Clone, Copy)]
pub struct Rectangle {
    pub column: i32,
    pub mark_column: i32,
    /// The line and column C-x C-x left point at, and how it went there
    pub corner: Option<(i32, i32)>,
    pub sideways: bool,
}

/// What takes the answer of EditorTab::emacs_prompt()
pub type EmacsAnswer = std::rc::Rc<dyn Fn(&Tab, Option<&str>, Option<&str>)>;

/// What the character read is for: the tab, it, the argument
pub type ReadFn = fn(&Tab, char, i32);

/// The argument being typed: C-u C-u, C-u 12, C-u - 3
#[derive(Default, Clone, Copy)]
struct Argument {
    times: u32, // C-u pressed
    digits: Option<i32>,
    minus: bool,
    keys: usize,   // pressed for it
    goes_on: bool, // the last key was one of it
}

const ARGUMENT_MAX: i32 = 1_000_000;

/// The mark and the commands of a tab
#[derive(Default)]
struct Past {
    last: Command,
    failed: bool,
    this: Command,
    marks: Vec<gtk4::TextMark>, // the older marks, for C-u C-SPC; the last one last
    arg: Argument,
    rectangle: Option<(Rectangle, gtk4::glib::SignalHandlerId)>, // C-x SPC
    moving: bool,                                                // a key of the mode runs
    reading: Option<(i32, ReadFn, Command)>, // the command waiting for a character, its argument, the one before it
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
    let Some(b) = tab.buffer() else { return };
    b.disconnect(watch);
    if let Some(tag) = b.tag_table().lookup(RECTANGLE_TAG) {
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
    get(tab, |s| s.emacs_mark.clone().filter(|_| s.emacs_mark_active)).filter(|_| rectangle(tab).is_none())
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
    PROSE.set(is_prose(&tab.path_or_name().unwrap_or_default()));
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
pub fn argument(tab: &Tab) -> Option<i32> {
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
    tab.emacs_echo(&argument_text(tab));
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
                let n = a.digits.unwrap_or(0).saturating_mul(10).saturating_add(c as i32 - '0' as i32);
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
        tab.emacs_echo("");
    }
    past(tab, |p| p.arg = Argument::default());
}

/// The next character typed is for f (M-z, quoted-insert)
pub fn read_char(tab: &Tab, prompt: &str, n: i32, f: ReadFn) {
    past(tab, |p| p.reading = Some((n, f, p.last)));
    set(tab, |s| s.emacs_prefix = EmacsPrefix::Read);
    tab.emacs_echo(prompt);
}

/// The character read_char() waited for (None: a key that is none)
pub fn char_read(tab: &Tab, c: Option<char>) {
    set(tab, |s| s.emacs_prefix = EmacsPrefix::None);
    tab.emacs_echo("");
    if let (Some((n, f, last)), Some(c)) = (past(tab, |p| p.reading.take()), c) {
        past(tab, |p| p.last = last); // its two keys are one command
        f(tab, c, n);
    }
}

/// The character a key types
pub fn key_char(keyval: Key) -> Option<char> {
    let c = match keyval {
        Key::Return | Key::KP_Enter => return Some('\n'),
        Key::Tab => return Some('\t'),
        _ => keyval.to_unicode(),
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
    let Some(b) = tab.buffer() else { return };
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
    if let Some(b) = tab.buffer() {
        move_mark(tab, &b, it);
    }
}

/// C-u C-SPC: point goes to the mark, the mark to the one before it
pub fn pop_mark(tab: &Tab) {
    let Some(b) = tab.buffer() else { return };
    let Some(mark) = get(tab, |s| s.emacs_mark.clone()) else {
        tab.emacs_echo("No mark set in this buffer");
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
    set(tab, |s| s.emacs_mark_active = false);
    move_point(tab, &to);
}

/// C-x C-x: point and the mark change places, the region active
pub fn exchange_mark(tab: &Tab) {
    let Some(b) = tab.buffer() else { return };
    let Some(mark) = get(tab, |s| s.emacs_mark.clone()) else {
        tab.emacs_echo("No mark set in this buffer");
        return;
    };
    let (to, point) = (b.iter_at_mark(&mark), b.iter_at_mark(&b.get_insert()));
    move_mark(tab, &b, &point);
    set(tab, |s| s.emacs_mark_active = true);
    move_point(tab, &to);
}

impl EditorTab {
    /// Show msg in the echo area
    pub fn emacs_echo(self: &Rc<Self>, msg: &str) {
        let Some(echo) = self.with_mode_state(|s| {
            s.diag_shown = false;
            s.emacs_mb_echo.clone()
        }) else {
            return;
        };
        if let Some(echo) = echo {
            editor_info_clear_diag_classes(echo.upcast_ref());
            crate::test_hooks::label_set_text(&echo, msg);
        }
    }
}

pub fn is_isearch(tab: &Tab) -> bool {
    matches!(get(tab, |s| s.emacs_mini_mode), EmacsMiniMode::IsearchFwd | EmacsMiniMode::IsearchBwd)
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
pub fn isearch_tag(b: &gtk4::TextBuffer, name: &str, bg: &str) -> gtk4::TextTag {
    let t = crate::theme::text_tags::text_tag_create(
        b,
        Some(name),
        true,
        &[("background", crate::theme::text_tags::TagVal::S(bg))],
    );
    // Above the syntax highlighting and the selection-like tags
    t.set_priority(b.tag_table().size() - 1);
    t
}

pub fn isearch_clear_highlight(buffer: &gtk4::TextBuffer) {
    let (s, e) = buffer.bounds();
    for name in [ISEARCH_TAG, ISEARCH_LAZY_TAG] {
        if let Some(t) = buffer.tag_table().lookup(name) {
            buffer.remove_tag(&t, &s, &e);
        }
    }
}

pub fn isearch_end(tab: &Tab) {
    if let Some(b) = tab.buffer() {
        isearch_clear_highlight(&b);
    }
    set(tab, |s| {
        if let Some(v) = s.emacs_is_steps.as_mut() {
            v.clear();
        }
    });
}

impl EditorTab {
    /// Close the minibuffer (tab: an editor tab whose Emacs widgets are built)
    pub fn emacs_close_minibuffer(self: &Rc<Self>) {
        if is_isearch(self) {
            isearch_end(self);
        } else if get(self, |s| s.emacs_mini_mode) == EmacsMiniMode::Query {
            if let Some(b) = self.buffer() {
                isearch_clear_highlight(&b);
            }
        }
        set(self, |s| {
            s.emacs_mini_mode = EmacsMiniMode::None;
            s.emacs_prefix = EmacsPrefix::None;
            s.emacs_prompt_cb = None;
            s.emacs_prompt_data = None;
            s.emacs_completions = None;
        });
        if let Some(w) = mb_prompt(self) {
            w.set_visible(false);
        }
        if let Some(w) = mb_entry(self) {
            w.set_visible(false);
        }
        if let Some(w) = mb_echo(self) {
            w.set_visible(true);
        }
        if let Some(v) = self.view() {
            v.grab_focus();
        }
    }

    /// The candidates Tab completes the minibuffer's text to (of its last word
    /// with last_word; tab an editor tab)
    pub fn emacs_prompt_set_completions(self: &Rc<Self>, candidates: Vec<String>, last_word: bool) {
        set(self, |s| {
            s.emacs_completions = Some(candidates);
            s.emacs_complete_word = last_word;
        });
    }

    pub fn emacs_open_minibuffer(self: &Rc<Self>, mode: EmacsMiniMode, prompt: &str, default_val: &str) {
        set(self, |s| {
            s.emacs_mini_mode = mode;
            s.emacs_completions = None;
        });
        let (Some(p), Some(entry), Some(echo)) = (mb_prompt(self), mb_entry(self), mb_echo(self)) else { return };
        p.set_text(prompt);
        history_start(prompt);
        // The text of the last prompt goes: not a step of the search that starts
        set(self, |s| s.emacs_is_setting = true);
        entry.set_text(default_val);
        set(self, |s| s.emacs_is_setting = false);
        p.set_visible(true);
        entry.set_visible(true);
        echo.set_visible(false);
        entry.grab_focus();
    }

    /// Ask with prompt in the minibuffer (initial: the text it starts with);
    /// cb gets the answer and data (tab: an editor tab whose Emacs widgets are
    /// built)
    pub fn emacs_prompt(self: &Rc<Self>, prompt: &str, initial: &str, cb: EmacsPromptFunc, data: Option<String>) {
        set(self, |s| s.emacs_prompt_data = None);
        self.emacs_open_minibuffer(EmacsMiniMode::Callback, prompt, initial);
        set(self, |s| {
            s.emacs_prompt_cb = cb;
            s.emacs_prompt_data = data;
        });
        if let Some(e) = mb_entry(self) {
            e.set_position(-1);
        }
    }
}

/// Move point; while the mark is active the region between mark and point
/// is the selection, so only the insert mark moves.
pub fn move_point(tab: &Tab, it: &gtk4::TextIter) {
    let Some(b) = tab.buffer() else { return };
    match selection_mark(tab) {
        Some(mark) => b.select_range(it, &b.iter_at_mark(&mark)),
        None => b.place_cursor(it),
    }
    if let Some(v) = tab.view() {
        v.scroll_mark_onscreen(&b.get_insert());
    }
}

impl EditorTab {
    /// Deactivate the mark and drop the visible region, keeping point.
    pub fn emacs_deactivate_mark(self: &Rc<Self>) {
        set(self, |s| s.emacs_mark_active = false);
        rectangle_end(self);
        if let Some(b) = self.buffer() {
            b.place_cursor(&b.iter_at_mark(&b.get_insert()));
        }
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

impl EditorTab {
    /// Show a hint (completions, "[No match]") beside the minibuffer entry
    pub fn emacs_minibuffer_hint(self: &Rc<Self>, hint: &str) {
        if let Some(echo) = mb_echo(self) {
            echo.set_text(hint);
            echo.set_visible(true);
        }
    }
}
