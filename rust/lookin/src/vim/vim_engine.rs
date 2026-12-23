//! Vim engine: modes, registers, marks, undo grouping, recording, lifecycle
//! and key feeding (vim/vim_engine.rs). Motions, Insert mode, operators,
//! Normal and Visual commands are in vim_engine_*.rs; Ex commands and search
//! in vim_engine_ex.rs and vim_engine_ex_cmds.rs.
//!
//! The engine's state is in Cells and RefCells reached through a shared
//! reference: the buffer's signals and the host call back into it while it
//! edits the buffer, so no borrow is held across a buffer edit or a host
//! call.

#![forbid(unsafe_code)]

use super::vim_engine_ex::{confirm_end, confirm_key, cmdline_cancel, cmdline_submit, highlight_changes, highlight_search, word_under_cursor};
use super::vim_engine_insert::{insert_key, leave_insert, start_insert};
use super::vim_engine_motions::{do_motion, move_cursor, Motion};
use super::vim_engine_normal::{exec_simple, open_cmdline_for, start_recording_dot};
use super::vim_engine_ops::{apply_operator, exec_operator, exec_operator_lines, motion_range};
use super::vim_engine_surround::exec_surround;
use super::vim_engine_visual::{enter_visual, exec_visual, exit_visual, update_visual};
use super::vim_keys::{ctrl, is_ctrl, to_display, vim_key_normalize, KEY_BS, KEY_CR, KEY_ESC, KEY_NL};
use super::vim_motion::{clamp_normal, first_nonblank, line_end, vcol};
use super::vim_parse::{parse, VimCmd};
use super::vim_text::{at_line, at_mark, at_offset, buf_slice, find_prev_char, get_char, next, push_char, It};
use crate::glib::until_nul;
pub use super::vim_engine_state::*;
pub use super::vim_text::Z;
use super::vim_engine_map::{cmdline_key, drop_held, map_key};
pub use super::vim_shared::VimOptions;
use super::vim_shared::{file_mark_elsewhere, Options, VimShared};
use crate::theme::text_tags::{text_tag_create, TagVal};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::rc::Rc;
use gtk4::glib::clone;

/// VimMode
pub const VIM_MODE_NORMAL: c_int = 0;
pub const VIM_MODE_INSERT: c_int = 1;
pub const VIM_MODE_REPLACE: c_int = 2;
pub const VIM_MODE_VISUAL: c_int = 3;
pub const VIM_MODE_VISUAL_LINE: c_int = 4;
pub const VIM_MODE_VISUAL_BLOCK: c_int = 5;
pub const VIM_MODE_CMDLINE: c_int = 6;
pub const VIM_MODE_OPERATOR_PENDING: c_int = 7;

/// VimScroll
pub const VIM_SCROLL_CURSOR_CENTER: c_int = 0;
pub const VIM_SCROLL_CURSOR_TOP: c_int = 1;
pub const VIM_SCROLL_CURSOR_BOTTOM: c_int = 2;
pub const VIM_SCROLL_LINES: c_int = 3;


pub const MODE_NORMAL: c_int = 0;
pub const MODE_INSERT: c_int = 1;
pub const MODE_REPLACE: c_int = 2;
pub const MODE_VISUAL: c_int = 3;
pub const MODE_VISUAL_LINE: c_int = 4;
pub const MODE_VISUAL_BLOCK: c_int = 5;
pub const MODE_CMDLINE: c_int = 6;
pub const MODE_OPERATOR_PENDING: c_int = 7;

pub const SCROLL_CURSOR_CENTER: c_int = 0;
pub const SCROLL_CURSOR_TOP: c_int = 1;
pub const SCROLL_CURSOR_BOTTOM: c_int = 2;
pub const SCROLL_LINES: c_int = 3;

pub const CMD_MOTION: c_int = 0;
pub const CMD_OPERATOR: c_int = 1;
pub const CMD_OPERATOR_LINES: c_int = 2;
pub const CMD_VISUAL_OP: c_int = 3;
pub const CMD_TEXTOBJ: c_int = 4;
pub const CMD_SIMPLE: c_int = 5;
pub const CMD_SURROUND: c_int = 6;

const PARSE_INCOMPLETE: c_int = 0;
const PARSE_INVALID: c_int = 1;

pub const VIM_MAXCOL: c_int = c_int::MAX;

pub const REG_CHAR: c_int = 0;
pub const REG_LINE: c_int = 1;
pub const REG_BLOCK: c_int = 2;

pub const REG_YANK: c_int = 0;
pub const REG_DELETE: c_int = 1;

/// What the engine asks of its host (the editor tab). Each method has a
/// default: the host does not do it. The engine calls them while it runs,
/// so a host may call back into the engine.
pub trait VimHost {
    /// A message in the command line area (error: the command failed)
    fn message(&self, _text: &[u8], _error: bool) {}
    /// Mode, pending keys or recording changed
    fn state_changed(&self) {}
    /// Open the host's command line with prompt (':' '/' '?') and text;
    /// false: the host has none (the engine reads the keys itself)
    fn cmdline_open(&self, _prompt: u32, _text: &[u8]) -> bool {
        false
    }
    /// The cursor of that command line goes back n characters
    fn cmdline_left(&self, _n: c_int) {}
    /// Keys that may start a mapping wait (or no longer): call
    /// vim_engine_map::map_timeout() after 'timeoutlen'
    fn map_wait(&self, _on: bool) {}
    /// An Ex command the engine does not know: None when the host has no
    /// commands, else Some((handled, error message if want_err; empty: the
    /// host showed it))
    fn ex_command(&self, _name: &[u8], _bang: bool, _args: &[u8], _want_err: bool) -> Option<(bool, Option<Vec<u8>>)> {
        None
    }
    /// Write the lines l1 to l2 (from 0), a part of the text, into the file
    /// name (empty: none given); the error message
    fn write_lines(&self, _l1: c_int, _l2: c_int, _name: &[u8], _bang: bool) -> Result<(), Vec<u8>> {
        Err(b"E492: Not an editor command".to_vec())
    }
    /// Scroll the view (VIM_SCROLL_*; lines for VIM_SCROLL_LINES)
    fn scroll(&self, _how: c_int, _lines: c_int) {}
    /// The first and last lines on screen (None: unknown)
    fn visible_lines(&self) -> Option<(c_int, c_int)> {
        None
    }
    /// Put text on the system clipboard
    fn clipboard_set(&self, _text: &[u8]) {}
    /// The file name ("%" register, Ctrl-G), None when there is none
    fn file_name(&self) -> Option<Vec<u8>> {
        None
    }
    /// Look up the definition (or declaration) of word; false: no lookup
    fn goto_definition(&self, _word: &[u8], _declaration: bool) -> bool {
        false
    }
    /// Go back (older) or forward in the history across files
    fn jump_history(&self, _older: bool) -> bool {
        false
    }
    /// Show help on word (K)
    fn keyword_help(&self, _word: &[u8]) -> bool {
        false
    }
    /// Show the references of the word under the cursor (gr)
    fn references(&self) -> bool {
        false
    }
    /// Go to the next (or previous) diagnostic (]d [d)
    fn diagnostic_step(&self, _next: bool) -> bool {
        false
    }
    /// Move it to the bracket matching the one at it (%)
    fn match_pair(&self, _it: &mut gtk4::TextIter) -> bool {
        false
    }
    /// Select the syntax node around the selection (grow) or back (an / in)
    fn select_node(&self, _grow: bool, _count: c_int) -> bool {
        false
    }
    /// Go to the implementations (or the type definition) (gi gy)
    fn goto_implementation(&self, _type_definition: bool) -> bool {
        false
    }
    /// Show a file at a line (byte index), for a mark set in it
    fn jump_file(&self, _path: &[u8], _line: c_int, _index: c_int) -> bool {
        false
    }
    /// Open a file named in the text, from the folder of this one; at a line
    /// (from 1), else where its tab is. false: not found
    fn open_file(&self, _name: &[u8], _line: Option<c_int>) -> bool {
        false
    }
    /// Lines commented, or uncommented when all are (None: the comments of the
    /// file are not known)
    fn toggle_comment(&self, _text: &[u8]) -> Option<Vec<u8>> {
        None
    }
    /// The mark of a line comment in the file, empty when its language has
    /// none (None: prose, not code)
    fn comment_mark(&self) -> Option<Vec<u8>> {
        None
    }
    /// A fold command (z + command)
    fn fold(&self, _command: u32) -> bool {
        false
    }
}

/// The host of an engine that has none
struct NoHost;
impl VimHost for NoHost {}

/// One buffer change, for the engine's own undo list
pub struct UndoOp {
    pub insert: bool,
    pub offset: c_int, // char offset
    pub chars: c_int,  // length in chars
    pub text: Vec<u8>,
}

/// Changes of one Vim command (an Insert session is one step)
#[derive(Default)]
pub struct UndoStep {
    pub ops: Vec<UndoOp>,
    pub cursor: (c_int, c_int), // line and column before the first change
}

/// A match of :s and its replacement
pub struct SubEdit {
    pub start: c_int, // char offsets before any replacement, [start, end)
    pub end: c_int,
    pub line: c_int, // of the range, from 0
    pub text: Vec<u8>,
}

/// A :s with the c flag, asking about each match
#[derive(Default)]
pub struct Confirm {
    pub edits: Vec<SubEdit>,
    pub at: usize,           // the match asked about
    pub delta: c_int,        // chars added by the replacements done
    pub done: c_int,         // replacements done
    pub lines: c_int,        // lines they changed
    pub last_line: c_int,    // line of the last one (-1: none)
    pub last: Option<c_int>, // its offset
    pub next: Vec<u8>,       // the commands after "|", run once answered
}

/// A range of text an operator applies to
#[derive(Clone, Copy, Default)]
pub struct VimRange {
    pub start: c_int, // char offsets, [start, end)
    pub end: c_int,
    pub ty: c_int, // charwise, linewise (whole lines) or blockwise
    pub line1: c_int,
    pub line2: c_int, // lines (block and linewise)
    pub vcol1: c_int,
    pub vcol2: c_int, // block columns, inclusive (vcol2 VIM_MAXCOL: to the line end)
    pub cursor: c_int, // offset where the cursor goes (charwise and linewise)
}

pub struct VimEngine {
    handlers: RefCell<Vec<gtk4::glib::SignalHandlerId>>,
    pub buf: gtk4::TextBuffer, // held by the engine
    host: RefCell<Rc<dyn VimHost>>,
    pub opt: Options,
    pub held: RefCell<Vec<u32>>, // keys that may start a mapping
    pub nomap: Cell<c_int>,      // > 0: keys are not mapped (., :normal)
    pub sourcing: Cell<bool>,    // running a vimrc: errors go to source_error
    pub source_error: RefCell<Option<Vec<u8>>>,
    pub id: u32,             // its number among the engines
    pub shared: Rc<VimShared>, // registers, macros, searches... of all the files
    pub mode: Cell<c_int>,

    pub pending: RefCell<Vec<u32>>, // keys of the command being typed

    // Command line
    pub cl_prompt: Cell<u32>,       // ':' '/' '?' (0: closed)
    pub cl_internal: Cell<bool>,    // typed through feed() (replay)
    pub cl_text: RefCell<Vec<u8>>,     // internal command line text
    pub cl_left: Cell<c_int>,          // its cursor, in characters from the end
    pub cl_return_mode: Cell<c_int>, // mode under the command line
    pub cl_has_op: Cell<bool>,      // operator waiting for a / ? motion
    pub cl_op: Cell<VimCmd>,
    pub cl_origin: Cell<c_int>, // cursor offset when the command line opened
    pub hist_pos: Cell<c_int>,
    pub cl_prefill: RefCell<Option<Vec<u8>>>, // text the command line opened with ('<,'>)
    pub global_depth: Cell<c_int>,         // :global running

    // Visual mode
    pub vis_anchor: RefCell<Option<gtk4::TextMark>>,
    pub vis_eol: Cell<bool>, // $ in Visual block mode
    pub last_vis_mode: Cell<c_int>,
    pub last_vis_eol: Cell<bool>,
    pub last_vis_cursor_off: Cell<c_int>, // offsets for gv (marks '< '> hold the range)
    pub last_vis_anchor_off: Cell<c_int>,

    // Column memory for j / k
    pub curswant: Cell<c_int>,
    pub want_eol: Cell<bool>,
    pub last_cursor_off: Cell<c_int>, // cursor after the last command (-1: unknown)

    // Undo grouping and Insert session
    pub change_open: Cell<bool>,
    pub ins_keys: RefCell<Vec<u8>>, // what was typed in this Insert session
    pub ins_count: Cell<c_int>,
    pub ins_kind: Cell<u32>,
    pub ins_start: RefCell<Option<gtk4::TextMark>>,
    pub ins_ctrl_o: Cell<bool>,     // Ctrl-O: back to Insert after one command
    pub ins_ctrl_r: Cell<bool>,     // Ctrl-R: next key names a register
    pub ins_ctrl_v: Cell<bool>,     // Ctrl-V: next key is inserted literally
    pub ins_indented: Cell<bool>,   // the line holds only the indent put by autoindent
    pub ins_repeating: Cell<bool>,  // replaying the session for a count
    pub replace_stack: RefCell<Vec<u8>>, // Replace mode: characters overwritten (0x1: appended)
    // Keyword completion (Ctrl-N / Ctrl-P)
    pub compl_words: RefCell<Option<Vec<Vec<u8>>>>,
    pub compl_index: Cell<c_int>,
    pub compl_prefix: RefCell<Option<Vec<u8>>>,
    pub compl_start: Cell<c_int>, // offset where the completed word starts

    // Block insert (Visual block I / A / c)
    pub blk_active: Cell<bool>,
    pub blk_first: Cell<c_int>,
    pub blk_last: Cell<c_int>,
    pub blk_vcol: Cell<c_int>,
    pub blk_left: Cell<c_int>, // column the cursor goes back to (-1: it stays)
    pub blk_append: Cell<bool>,
    pub blk_eol: Cell<bool>,

    pub dot_pending: RefCell<Option<Vec<u8>>>, // command that entered Insert mode, waiting for Esc
    pub dot_pending_visual: Cell<bool>,
    pub replaying: Cell<c_int>, // > 0 while keys are replayed

    // Marks, jumps
    pub marks: RefCell<Vec<Option<gtk4::TextMark>>>,
    pub jumps: RefCell<Vec<gtk4::TextMark>>,
    pub jump_pos: Cell<c_int>,
    pub changes: RefCell<Vec<gtk4::TextMark>>, // the places changed (g;)
    pub change_pos: Cell<c_int>,

    // Search
    pub hl_active: Cell<bool>,    // hlsearch shown (until :noh)
    pub buffer_dirty: Cell<bool>, // buffer changed since the highlight
    pub changed: Cell<Option<(c_int, c_int)>>, // between these offsets
    pub highlight_all: Cell<bool>, // to do again in the whole text
    pub confirm: RefCell<Option<Confirm>>, // :s///c waiting for an answer
    pub confirm_stale: Cell<bool>,         // the text changed under it

    // Macros
    pub macro_depth: Cell<c_int>,


    pub tag_visual: gtk4::TextTag,
    pub tag_search: gtk4::TextTag,
    pub tag_incsearch: gtk4::TextTag,
    pub self_edit: Cell<c_int>,           // > 0: changes made by the engine are not recorded
    pub undo_steps: RefCell<Vec<UndoStep>>,  // steps [0, undo_pos) are applied
    pub undo_pos: Cell<c_int>,
    pub undo_cur: RefCell<Option<UndoStep>>, // step being recorded
    pub undoing: Cell<bool>,              // applying undo / redo: not recorded
    pub ext_action: Cell<bool>,           // a user action of someone else (Org command, paste) is open
    pub saved_pos: Cell<c_int>,           // undo_pos when the buffer was saved (-1: none)
    pub beeped: Cell<bool>,               // the last command failed (stops a running macro)
    pub updating_visual: Cell<bool>,      // re-entrancy guard of the Visual highlight
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

/// Concatenation of byte strings (and of the texts of numbers)
#[macro_export]
macro_rules! vim_cat {
    ($($x:expr),* $(,)?) => {{
        let mut v: Vec<u8> = Vec::new();
        $( v.extend_from_slice(AsRef::<[u8]>::as_ref(&$x)); )*
        v
    }};
}

pub fn is_blank_char(c: u32) -> bool {
    c == b' ' as u32 || c == b'\t' as u32
}

pub fn is_insert(m: c_int) -> bool {
    m == MODE_INSERT || m == MODE_REPLACE
}

pub fn is_visual(m: c_int) -> bool {
    m == MODE_VISUAL || m == MODE_VISUAL_LINE || m == MODE_VISUAL_BLOCK
}

pub fn count1(cmd: &VimCmd) -> c_int {
    if cmd.count > 0 {
        cmd.count
    } else {
        1
    }
}

/// The UTF-8 bytes of a key / character
pub fn utf8(c: u32) -> Vec<u8> {
    let mut v = Vec::new();
    push_char(&mut v, c);
    v
}

/// Run a closure on every character of a C-style string (g_utf8_get_char /
/// g_utf8_next_char up to the first NUL)
pub fn chars(s: &[u8]) -> Vec<u32> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() && s[i] != 0 {
        out.push(get_char(s, i));
        i = next(s, i);
    }
    out
}

pub fn iter_at(e: &VimEngine, offset: c_int) -> It {
    at_offset(&e.buf, offset)
}

pub fn iter_line(e: &VimEngine, line: c_int) -> It {
    at_line(&e.buf, line)
}

pub fn place_cursor(e: &VimEngine, it: &It) {
    e.buf.place_cursor(&it.0);
}

pub fn move_mark(e: &VimEngine, mark: &gtk4::TextMark, it: &It) {
    e.buf.move_mark(mark, &it.0);
}

pub fn create_mark(e: &VimEngine, it: &It) -> gtk4::TextMark {
    e.buf.create_mark(None, &it.0, true)
}

pub fn delete_mark(e: &VimEngine, mark: &gtk4::TextMark) {
    e.buf.delete_mark(mark);
}

/// The iterator at a mark of the engine's buffer
pub fn mark_iter(e: &VimEngine, mark: &gtk4::TextMark) -> It {
    at_mark(&e.buf, mark)
}

/// Move a mark held in a field to it (created the first time)
pub fn set_field_mark(e: &VimEngine, field: &RefCell<Option<gtk4::TextMark>>, it: &It) {
    let old = field.borrow().clone();
    match old {
        Some(m) => move_mark(e, &m, it),
        None => {
            let m = create_mark(e, it);
            *field.borrow_mut() = Some(m);
        }
    }
}

/// The iterator at a mark held in a field (the cursor when it has none)
pub fn field_mark_iter(e: &VimEngine, field: &RefCell<Option<gtk4::TextMark>>) -> It {
    opt_mark_iter(e, field).unwrap_or_else(|| cursor(e))
}

/// The iterator at a mark held in a field (None: no mark)
pub fn opt_mark_iter(e: &VimEngine, mark: &RefCell<Option<gtk4::TextMark>>) -> Option<It> {
    let m = mark.borrow().clone();
    m.map(|m| at_mark(&e.buf, &m))
}

pub fn char_count(e: &VimEngine) -> c_int {
    e.buf.char_count()
}

pub fn bounds(e: &VimEngine) -> (It, It) {
    let (s, t) = e.buf.bounds();
    (It(s), It(t))
}

pub fn remove_tag_everywhere(e: &VimEngine, tag: &gtk4::TextTag) {
    let (s, t) = bounds(e);
    e.buf.remove_tag(tag, &s.0, &t.0);
}

pub fn begin_user_action(e: &VimEngine) {
    e.buf.begin_user_action();
}

pub fn end_user_action(e: &VimEngine) {
    e.buf.end_user_action();
}

pub fn modified(e: &VimEngine) -> bool {
    e.buf.is_modified()
}

/// The host (a clone: it may replace itself while it runs)
pub fn host(e: &VimEngine) -> Rc<dyn VimHost> {
    e.host.borrow().clone()
}

/// The host's file name ("%" register, Ctrl-G), None when it has none
pub fn host_file_name(e: &VimEngine) -> Option<Vec<u8>> {
    host(e).file_name()
}

/// The host's visible lines: (known, first, last) with the given defaults
pub fn host_visible_lines(e: &VimEngine, first: c_int, last: c_int) -> (bool, c_int, c_int) {
    match host(e).visible_lines() {
        Some((f, l)) => (true, f, l),
        None => (false, first, last),
    }
}

/// host.ex_command(name, bang, args, error): None when the host has none;
/// Some((handled, error message))
pub fn host_ex(e: &VimEngine, name: &[u8], bang: bool, args: &[u8], want_err: bool) -> Option<(bool, Option<Vec<u8>>)> {
    host(e).ex_command(until_nul(name), bang, until_nul(args), want_err)
}

pub fn state_changed(e: &VimEngine) {
    host(e).state_changed();
}

/// A message in the command line area (error: the command failed)
pub fn message(e: &VimEngine, error: bool, text: &[u8]) {
    if error {
        e.beeped.set(true);
    }
    if e.sourcing.get() {
        if error {
            e.source_error.borrow_mut().get_or_insert_with(|| text.to_vec());
        }
        return;
    }
    host(e).message(until_nul(text), error);
}

pub fn beep(e: &VimEngine) {
    e.beeped.set(true);
}

/// The error of a host command (empty: the host showed it)
pub fn host_error(e: &VimEngine, err: &[u8]) {
    if err.is_empty() {
        beep(e);
    } else {
        message(e, true, err);
    }
}

/// The engine's buffer, borrowed as a gtk4-rs object
pub fn gbuf(e: &VimEngine) -> &gtk4::TextBuffer {
    &e.buf
}

pub fn cursor(e: &VimEngine) -> It {
    It(e.buf.iter_at_mark(&e.buf.get_insert()))
}

pub fn cursor_line(e: &VimEngine) -> c_int {
    cursor(e).line()
}

pub fn last_line(e: &VimEngine) -> c_int {
    e.buf.line_count() - 1
}

pub fn set_cursor(e: &VimEngine, it: &It) {
    place_cursor(e, it);
    if is_visual(e.mode.get()) {
        update_visual(e);
    }
}

pub fn remember_column(e: &VimEngine) {
    let it = cursor(e);
    e.curswant.set(vcol(&it, e.opt.get().tabstop));
    e.want_eol.set(false);
}

pub fn set_cursor_line(e: &VimEngine, mut line: c_int, nonblank: bool) {
    if line < 0 {
        line = 0;
    }
    if line > last_line(e) {
        line = last_line(e);
    }
    let mut it = iter_line(e, line);
    if nonblank {
        first_nonblank(&mut it);
    }
    if !is_insert(e.mode.get()) {
        clamp_normal(&mut it);
    }
    set_cursor(e, &it);
    remember_column(e);
}

pub fn clamp_cursor(e: &VimEngine) {
    let it = cursor(e);
    let mut c = it;
    clamp_normal(&mut c);
    if !c.same(&it) {
        place_cursor(e, &c);
    }
}

pub fn line_text(e: &VimEngine, line: c_int) -> Vec<u8> {
    let s = iter_line(e, line);
    let mut t = s;
    line_end(&mut t);
    buf_slice(&e.buf, &s, &t)
}

pub fn slice(e: &VimEngine, a: c_int, b: c_int) -> Vec<u8> {
    let s = iter_at(e, a);
    let t = iter_at(e, b);
    buf_slice(&e.buf, &s, &t)
}

/// Insert text at `at` (moved after it), not recorded as typed
pub fn insert_text(e: &VimEngine, at: &mut It, text: &[u8]) {
    let text = until_nul(text);
    if text.is_empty() {
        return;
    }
    // GTK takes valid UTF-8 only (it refuses the rest)
    let Ok(text) = std::str::from_utf8(text) else { return };
    e.self_edit.set(e.self_edit.get() + 1);
    e.buf.insert(&mut at.0, text);
    e.self_edit.set(e.self_edit.get() - 1);
}

/// Delete [s, t) (both left at the deletion point)
pub fn delete(e: &VimEngine, s: &mut It, t: &mut It) {
    if s.same(t) {
        return;
    }
    e.self_edit.set(e.self_edit.get() + 1);
    e.buf.delete(&mut s.0, &mut t.0);
    e.self_edit.set(e.self_edit.get() - 1);
}

pub fn insert_at_cursor(e: &VimEngine, text: &[u8]) {
    let mut it = cursor(e);
    insert_text(e, &mut it, text);
    place_cursor(e, &it);
}

fn make_indent(e: &VimEngine, mut width: c_int) -> Vec<u8> {
    let mut s = Vec::new();
    if width < 0 {
        width = 0;
    }
    if e.opt.get().expandtab == 0 && e.opt.get().tabstop > 0 {
        for _ in 0..width / e.opt.get().tabstop {
            s.push(b'\t');
        }
        width %= e.opt.get().tabstop;
    }
    for _ in 0..width {
        s.push(b' ');
    }
    s
}

/// Leading white space of a line as text
pub fn line_indent_text(e: &VimEngine, line: c_int) -> Vec<u8> {
    let s = iter_line(e, line);
    let mut t = s;
    first_nonblank(&mut t);
    buf_slice(&e.buf, &s, &t)
}

pub fn set_line_indent(e: &VimEngine, line: c_int, width: c_int) {
    let mut s = iter_line(e, line);
    let mut t = s;
    first_nonblank(&mut t);
    let old = buf_slice(&e.buf, &s, &t);
    let ind = make_indent(e, width);
    if old != ind {
        delete(e, &mut s, &mut t);
        insert_text(e, &mut s, &ind);
    }
}

// ---------------------------------------------------------------------------
// Lifecycle
// ---------------------------------------------------------------------------

fn ensure_tag(buf: &gtk4::TextBuffer, name: &std::ffi::CStr, bg: &'static std::ffi::CStr) -> gtk4::TextTag {
    // bg: a palette role ("@editor_selection"), followed on theme changes
    let tag = text_tag_create(buf, Some(name), true, &[(c"background", TagVal::S(bg))]);
    tag.set_priority(buf.tag_table().size() - 1);
    tag
}

impl VimEngine {
    /// A new engine on buf, asking host (None: nothing is asked)
    pub fn new(buf: &gtk4::TextBuffer, host: Option<Rc<dyn VimHost>>) -> Rc<VimEngine> {
        VimEngine::with_shared(buf, host, VimShared::new())
    }

    /// The same, with the registers... of other engines
    pub fn with_shared(buf: &gtk4::TextBuffer, host: Option<Rc<dyn VimHost>>, shared: Rc<VimShared>) -> Rc<VimEngine> {
    let host = host.unwrap_or_else(|| Rc::new(NoHost));
    let e = Rc::new(VimEngine {
        handlers: RefCell::new(Vec::new()),
        tag_visual: ensure_tag(buf, c"vim-visual", c"@editor_selection"),
        tag_search: ensure_tag(buf, c"vim-search", c"@editor_match"),
        tag_incsearch: ensure_tag(buf, c"vim-incsearch", c"@editor_match_current"),
        buf: buf.clone(),
        id: shared.new_id(),
        opt: Options::new(&shared),
        shared,
        held: RefCell::new(Vec::new()),
        nomap: Cell::new(0),
        sourcing: Cell::new(false),
        source_error: RefCell::new(None),
        host: RefCell::new(host),
        mode: Cell::new(MODE_NORMAL),
        pending: RefCell::new(Vec::new()),
        cl_prompt: Cell::new(0),
        cl_internal: Cell::new(false),
        cl_text: RefCell::new(Vec::new()),
        cl_left: Cell::new(0),
        cl_return_mode: Cell::new(MODE_NORMAL),
        cl_has_op: Cell::new(false),
        cl_op: Cell::new(VimCmd::default()),
        cl_origin: Cell::new(0),
        hist_pos: Cell::new(0),
        cl_prefill: RefCell::new(None),
        global_depth: Cell::new(0),
        vis_anchor: RefCell::new(None),
        vis_eol: Cell::new(false),
        last_vis_mode: Cell::new(MODE_NORMAL),
        last_vis_eol: Cell::new(false),
        last_vis_cursor_off: Cell::new(0),
        last_vis_anchor_off: Cell::new(0),
        curswant: Cell::new(0),
        want_eol: Cell::new(false),
        last_cursor_off: Cell::new(-1),
        change_open: Cell::new(false),
        ins_keys: RefCell::new(Vec::new()),
        ins_count: Cell::new(0),
        ins_kind: Cell::new(0),
        ins_start: RefCell::new(None),
        ins_ctrl_o: Cell::new(false),
        ins_ctrl_r: Cell::new(false),
        ins_ctrl_v: Cell::new(false),
        ins_indented: Cell::new(false),
        ins_repeating: Cell::new(false),
        replace_stack: RefCell::new(Vec::new()),
        compl_words: RefCell::new(None),
        compl_index: Cell::new(0),
        compl_prefix: RefCell::new(None),
        compl_start: Cell::new(0),
        blk_active: Cell::new(false),
        blk_first: Cell::new(0),
        blk_last: Cell::new(0),
        blk_vcol: Cell::new(0),
        blk_left: Cell::new(-1),
        blk_append: Cell::new(false),
        blk_eol: Cell::new(false),
        dot_pending: RefCell::new(None),
        dot_pending_visual: Cell::new(false),
        replaying: Cell::new(0),
        marks: RefCell::new(vec![None; 128]),
        jumps: RefCell::new(Vec::new()),
        jump_pos: Cell::new(0),
        changes: RefCell::new(Vec::new()),
        change_pos: Cell::new(0),
        hl_active: Cell::new(false),
        buffer_dirty: Cell::new(false),
        changed: Cell::new(None),
        highlight_all: Cell::new(false),
        confirm: RefCell::new(None),
        confirm_stale: Cell::new(false),
        macro_depth: Cell::new(0),
        self_edit: Cell::new(0),
        undo_steps: RefCell::new(Vec::new()),
        undo_pos: Cell::new(0),
        undo_cur: RefCell::new(None),
        undoing: Cell::new(false),
        ext_action: Cell::new(false),
        saved_pos: Cell::new(0),
        beeped: Cell::new(false),
        updating_visual: Cell::new(false),
    });
    let w = Rc::downgrade(&e);
    let ids = vec![
        buf.connect_insert_text(clone!(#[strong] w, move |_, loc, text| {
            if let Some(e) = w.upgrade() {
                on_insert_text(&e, &It(*loc), text.as_bytes());
            }
        })),
        buf.connect_delete_range(clone!(#[strong] w, move |_, s, t| {
            if let Some(e) = w.upgrade() {
                on_delete_range(&e, &It(*s), &It(*t));
            }
        })),
        buf.connect_mark_set(clone!(#[strong] w, move |b, _, mark| {
            if let Some(e) = w.upgrade() {
                on_mark_set(&e, b, mark);
            }
        })),
        buf.connect_modified_changed(clone!(#[strong] w, move |b| {
            if let Some(e) = w.upgrade() {
                on_modified_changed(&e, b);
            }
        })),
        buf.connect_begin_user_action(clone!(#[strong] w, move |_| {
            if let Some(e) = w.upgrade() {
                on_begin_user_action(&e);
            }
        })),
        buf.connect_end_user_action(clone!(#[strong] w, move |_| {
            if let Some(e) = w.upgrade() {
                on_end_user_action(&e);
            }
        })),
    ];
    *e.handlers.borrow_mut() = ids;
    e.saved_pos.set(if modified(&e) { -1 } else { 0 });
    let mut it = cursor(&e);
    clamp_normal(&mut it);
    place_cursor(&e, &it);
    e
    }

    /// Ask another host from now on
    pub fn set_host(&self, host: Rc<dyn VimHost>) {
        *self.host.borrow_mut() = host;
    }

    /// Stop following the buffer and remove the engine's marks and tags
    fn close(&self) {
        let e = self;
        end_change(e);
        for id in e.handlers.take() {
            e.buf.disconnect(id);
        }
        remove_tag_everywhere(e, &e.tag_visual);
        remove_tag_everywhere(e, &e.tag_search);
        remove_tag_everywhere(e, &e.tag_incsearch);
        close_file_marks(e);
        let marks: Vec<gtk4::TextMark> = e.marks.take().into_iter().flatten().collect();
        for m in marks.iter().chain(e.jumps.take().iter()).chain(e.changes.take().iter()) {
            delete_mark(e, m);
        }
        if let Some(m) = e.vis_anchor.take() {
            delete_mark(e, &m);
        }
        if let Some(m) = e.ins_start.take() {
            delete_mark(e, &m);
        }
    }
}

impl Drop for VimEngine {
    fn drop(&mut self) {
        self.close(); // the buffer stays: the engine only held a reference
    }
}

/// The mode (Operator-pending while an operator waits for its motion)
pub fn mode(e: &VimEngine) -> c_int {
    if e.mode.get() == MODE_NORMAL && !e.pending.borrow().is_empty() && e.pending.borrow().iter().any(|&k| b"dcy<>=".iter().any(|&o| k == o as u32)) {
        return MODE_OPERATOR_PENDING;
    }
    e.mode.get()
}

/// The mode as the status line shows it
pub fn mode_label(e: &VimEngine) -> &'static str {
    match e.mode.get() {
        MODE_INSERT => {
            if e.ins_ctrl_o.get() {
                "-- (insert) --"
            } else {
                "-- INSERT --"
            }
        }
        MODE_REPLACE => "-- REPLACE --",
        MODE_VISUAL => "-- VISUAL --",
        MODE_VISUAL_LINE => "-- VISUAL LINE --",
        MODE_VISUAL_BLOCK => "-- VISUAL BLOCK --",
        MODE_CMDLINE => "COMMAND",
        _ => {
            if e.ins_ctrl_o.get() {
                "-- (insert) --"
            } else {
                "NORMAL"
            }
        }
    }
}

/// The keys of the command being typed, as shown (Vim's showcmd)
pub fn pending_keys(e: &VimEngine) -> Vec<u8> {
    let mut raw = Vec::new();
    for &k in e.pending.borrow().iter().chain(e.held.borrow().iter()) {
        push_char(&mut raw, k);
    }
    to_display(&raw)
}

// ---------------------------------------------------------------------------
// Feeding keys
// ---------------------------------------------------------------------------

pub fn set_mode(e: &VimEngine, mode: c_int) {
    if e.mode.get() == mode {
        return;
    }
    e.mode.set(mode);
    state_changed(e);
}

/// A selection made with the mouse starts Visual mode
fn sync_mouse_selection(e: &VimEngine) {
    let ins = cursor(e);
    if ins.off() != e.last_cursor_off.get() {
        // Moved by a click or by the application: j / k start from here
        e.curswant.set(vcol(&ins, e.opt.get().tabstop));
        e.want_eol.set(false);
    }
    let bound = at_mark(&e.buf, &e.buf.selection_bound());
    if ins.same(&bound) {
        if e.mode.get() == MODE_NORMAL {
            clamp_cursor(e);
        }
        return;
    }
    if e.mode.get() != MODE_NORMAL && !is_visual(e.mode.get()) {
        return;
    }
    let mut cur = ins;
    if ins.cmp(&bound) > 0 {
        cur.back();
    }
    e.updating_visual.set(true);
    place_cursor(e, &bound);
    e.updating_visual.set(false);
    if !is_visual(e.mode.get()) {
        enter_visual(e, MODE_VISUAL);
    } else {
        set_field_mark(e, &e.vis_anchor, &bound);
    }
    place_cursor(e, &cur);
    update_visual(e);
}

/// Common end of a key: undo step, cursor, highlight. resume_insert: a
/// Normal command ran, so a pending Ctrl-O goes back to Insert mode.
fn finish_key(e: &VimEngine, resume_insert: bool) {
    if !is_insert(e.mode.get()) && e.mode.get() != MODE_CMDLINE && !confirm_pending(e) {
        end_change(e);
    }
    if e.mode.get() == MODE_NORMAL && !e.ins_ctrl_o.get() {
        clamp_cursor(e);
    }
    if resume_insert && e.ins_ctrl_o.get() && e.mode.get() == MODE_NORMAL {
        e.ins_ctrl_o.set(false);
        if e.want_eol.get() {
            // <C-o>$ goes after the last character
            let mut it = cursor(e);
            line_end(&mut it);
            place_cursor(e, &it);
        }
        start_insert(e, b'i' as u32, 1, MODE_INSERT);
        *e.dot_pending.borrow_mut() = Some(b"i".to_vec());
    }
    refresh_highlight(e);
    e.last_cursor_off.set(cursor(e).off());
    state_changed(e);
}

/// The matches highlighted follow the changes, once the macro is done
pub fn refresh_highlight(e: &VimEngine) {
    if e.replaying.get() > 0 || is_insert(e.mode.get()) {
        return;
    }
    if e.highlight_all.get() {
        highlight_search(e);
    } else if e.buffer_dirty.get() && e.hl_active.get() {
        highlight_changes(e);
    }
}

pub fn after_command(e: &VimEngine) {
    finish_key(e, true);
}

/// Ask the host for the definition of the word under the cursor; the jump
/// list remembers where it started. FALSE when the host does not look up.
pub fn host_goto_definition(e: &VimEngine, declaration: bool) -> bool {
    let Some((ws, we)) = word_under_cursor(e) else { return false };
    let word = ws.slice(&we);
    // The lookup is asynchronous: the cursor has not moved yet
    let handled = host(e).goto_definition(until_nul(&word), declaration);
    if handled {
        push_jump(e);
    }
    handled
}

fn exec_command(e: &VimEngine, cmd: &VimCmd) {
    begin_change(e);
    if is_visual(e.mode.get()) {
        exec_visual(e, cmd);
    } else {
        match cmd.kind {
            CMD_MOTION => 'motion: {
                if cmd.key[0] == b'/' as u32 || cmd.key[0] == b'?' as u32 {
                    open_cmdline_for(e, cmd.key[0], None);
                    break 'motion;
                }
                // gd / gD in a code file: the host's definition lookup
                if cmd.key[0] == b'g' as u32
                    && (cmd.key[1] == b'd' as u32 || cmd.key[1] == b'D' as u32)
                    && host_goto_definition(e, cmd.key[1] == b'D' as u32)
                {
                    break 'motion;
                }
                // 'A in another file: the host shows it
                if cmd.key[0] == b'\'' as u32 || cmd.key[0] == b'`' as u32 {
                    let here = get_mark(e, cmd.arg).is_some();
                    if let Some(m) = file_mark_elsewhere(&e.shared, e.id, cmd.arg).filter(|_| !here) {
                        push_jump(e);
                        let index = if cmd.key[0] == b'`' as u32 { m.index } else { 0 };
                        if !host(e).jump_file(&m.path, m.line, index) {
                            message(e, true, b"E20: Mark not set");
                        }
                        break 'motion;
                    }
                }
                let cur = cursor(e);
                match do_motion(e, cmd, false, &cur) {
                    Some(m) => move_cursor(e, &m),
                    None => beep(e),
                }
            }
            CMD_OPERATOR => {
                if cmd.key[0] == b'/' as u32 || cmd.key[0] == b'?' as u32 {
                    open_cmdline_for(e, cmd.key[0], Some(cmd));
                } else {
                    exec_operator(e, cmd);
                    if cmd.op[0] != b'y' as u32 && !e.beeped.get() {
                        start_recording_dot(e, cmd, None);
                    }
                }
            }
            CMD_OPERATOR_LINES => {
                if exec_operator_lines(e, cmd) && cmd.op[0] != b'y' as u32 {
                    start_recording_dot(e, cmd, None);
                }
            }
            CMD_SIMPLE => exec_simple(e, cmd),
            _ => {}
        }
    }
    after_command(e);
}

/// After a / or ? typed for an operator: apply it up to the match
pub fn run_motion_after_search(e: &VimEngine, target: &It) {
    let cur = cursor(e);
    if !e.cl_has_op.get() {
        let m = Motion { pos: *target, jump: true, ..Motion::new(target) };
        move_cursor(e, &m);
        return;
    }
    e.cl_has_op.set(false);
    let cmd = e.cl_op.get();
    let m = Motion { pos: *target, numbered: true, ..Motion::new(target) };
    push_jump(e);
    begin_change(e);
    let mut r = motion_range(e, &cmd, &m, &cur);
    apply_operator(e, &cmd, &mut r, true);
    if cmd.op[0] != b'y' as u32 {
        let mut extra = e.shared.last_pat.borrow().as_ref().map(|z| z.b().to_vec()).unwrap_or_default();
        push_char(&mut extra, KEY_CR);
        start_recording_dot(e, &cmd, Some(&extra));
    }
    after_command(e);
}

/// A :s with the c flag waits for an answer
pub fn confirm_pending(e: &VimEngine) -> bool {
    e.confirm.borrow().is_some()
}

fn feed_key(e: &VimEngine, key: u32) -> bool {
    if confirm_pending(e) {
        if !e.confirm_stale.get() {
            return confirm_key(e, key);
        }
        confirm_end(e); // its matches moved: the key is a plain one
    }
    if e.mode.get() == MODE_CMDLINE {
        if !e.cl_internal.get() {
            return true;
        }
        match key {
            KEY_CR | KEY_NL => {
                let text = e.cl_text.borrow().clone();
                cmdline_submit(e, &text);
            }
            KEY_ESC => cmdline_cancel(e),
            _ if key == ctrl(b'c') => cmdline_cancel(e),
            KEY_BS => {
                if e.cl_text.borrow().is_empty() {
                    cmdline_cancel(e);
                } else {
                    let last = find_prev_char(&e.cl_text.borrow(), e.cl_text.borrow().len()).unwrap_or(0);
                    e.cl_text.borrow_mut().truncate(last);
                }
            }
            _ => {
                cmdline_key(e, key);
            }
        }
        return true;
    }
    if is_insert(e.mode.get()) {
        let handled = insert_key(e, key);
        if !is_insert(e.mode.get()) {
            finish_key(e, false);
        }
        return handled;
    }
    sync_mouse_selection(e);
    if e.pending.borrow().is_empty() && (key == KEY_ESC || key == ctrl(b'c')) && !is_visual(e.mode.get()) {
        return true;
    }
    e.pending.borrow_mut().push(key);
    let mut cmd = VimCmd::default();
    let st = parse(&e.pending.borrow(), is_visual(e.mode.get()), e.shared.rec_reg.get() != 0, &mut cmd);
    if st == PARSE_INCOMPLETE {
        state_changed(e);
        return true;
    }
    let keys = e.pending.take();
    let npending = keys.len();
    if st == PARSE_INVALID {
        state_changed(e);
        // A lone key Vim does not use (Ctrl+S...) goes to the application
        return !(npending == 1 && is_ctrl(key));
    }
    e.beeped.set(false);
    if cmd.kind == CMD_SURROUND {
        begin_change(e);
        exec_surround(e, &cmd, &keys);
        after_command(e);
        return true;
    }
    exec_command(e, &cmd);
    true
}

/// Feed one key (a gunichar or a VIM_KEY_*); false: the text view handles it
pub fn feed(e: &VimEngine, key: u32) -> bool {
    let key = vim_key_normalize(key);
    if key == 0 {
        return false;
    }
    map_key(e, key) || feed_plain(e, key)
}

/// A key, not mapped
pub fn feed_plain(e: &VimEngine, key: u32) -> bool {
    let handled = feed_key(e, key);
    if e.shared.rec_reg.get() != 0 && e.replaying.get() == 0 {
        if e.shared.rec_started.get() {
            e.shared.rec_started.set(false);
        } else if handled {
            push_key(e, key);
        }
    }
    handled
}

/// Record a key of the macro
pub fn push_key(e: &VimEngine, key: u32) {
    push_char(&mut e.shared.rec.borrow_mut(), key);
}

pub fn feed_internal(e: &VimEngine, keys: &[u8]) {
    e.nomap.set(e.nomap.get() + 1);
    e.replaying.set(e.replaying.get() + 1);
    for k in chars(keys) {
        feed(e, k);
    }
    e.nomap.set(e.nomap.get() - 1);
    e.replaying.set(e.replaying.get() - 1);
}

/// Drop the keys of a command being typed; false: there were none
pub fn cancel_pending(e: &VimEngine) -> bool {
    if confirm_pending(e) {
        confirm_end(e);
        return true;
    }
    if drop_held(e) {
        return true;
    }
    if e.pending.borrow().is_empty() {
        return false;
    }
    e.pending.borrow_mut().clear();
    state_changed(e);
    true
}

/// Back to Normal mode, nothing pending
pub fn reset(e: &VimEngine) {
    confirm_end(e);
    drop_held(e);
    e.pending.borrow_mut().clear();
    if e.mode.get() == MODE_CMDLINE {
        cmdline_cancel(e);
    }
    if is_insert(e.mode.get()) {
        leave_insert(e, true);
    }
    if is_visual(e.mode.get()) {
        exit_visual(e);
    }
    e.ins_ctrl_o.set(false);
    end_change(e);
    set_mode(e, MODE_NORMAL);
    clamp_cursor(e);
    state_changed(e);
}

