//! Vim engine: modes, registers, marks, undo grouping, recording, lifecycle
//! and key feeding (vim/vim_engine.rs). Motions, Insert mode, operators,
//! Normal and Visual commands are in vim_engine_*.rs; Ex commands and search
//! in vim_engine_ex.rs and vim_engine_ex_cmds.rs.
//!
//! The engine's state is in Cells and RefCells reached through a shared
//! reference: the buffer's signals and the host call back into it while it
//! edits the buffer, so no borrow is held across a buffer edit or a host
//! call.

use super::vim_engine_ex::{cmdline_cancel, cmdline_submit, highlight_search, word_under_cursor};
use super::vim_engine_insert::{insert_key, leave_insert, start_insert};
use super::vim_engine_motions::{do_motion, move_cursor, Motion};
use super::vim_engine_normal::{exec_simple, open_cmdline_for, start_recording_dot};
use super::vim_engine_ops::{apply_operator, exec_operator, exec_operator_lines, motion_range};
use super::vim_engine_visual::{enter_visual, exec_visual, exit_visual, update_visual};
use super::vim_keys::{ctrl, is_ctrl, is_special, to_display, vim_key_normalize, KEY_BS, KEY_CR, KEY_ESC, KEY_NL, KEY_TAB};
use super::vim_motion::{clamp_normal, first_nonblank, line_end, vcol};
use super::vim_parse::{parse, VimCmd};
use super::vim_text::{at_line, at_mark, at_offset, buf_slice, find_prev_char, get_char, next, push_char, It};
use crate::glib::{cstr, cstring, strdup, until_nul, Gboolean};
pub use super::vim_engine_state::*;
use crate::theme::text_tags::{text_tag_create, TagVal};
use gtk4::ffi as gtk;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void};
use std::rc::Rc;
use gtk4::glib::clone;
use std::ptr::null_mut;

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

pub type E = *mut VimEngine;
pub type Gpointer = *mut c_void;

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

const PARSE_INCOMPLETE: c_int = 0;
const PARSE_INVALID: c_int = 1;

pub const VIM_MAXCOL: c_int = c_int::MAX;

pub const REG_CHAR: c_int = 0;
pub const REG_LINE: c_int = 1;
pub const REG_BLOCK: c_int = 2;

pub const REG_YANK: c_int = 0;
pub const REG_DELETE: c_int = 1;

/// The callbacks of the host (VimHost of vim_engine.rs)
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VimHost {
    pub message: Option<unsafe extern "C" fn(Gpointer, *const c_char, Gboolean)>,
    pub state_changed: Option<unsafe extern "C" fn(Gpointer)>,
    pub cmdline_open: Option<unsafe extern "C" fn(Gpointer, u32, *const c_char)>,
    pub ex_command: Option<unsafe extern "C" fn(Gpointer, *const c_char, Gboolean, *const c_char, *mut *mut c_char) -> Gboolean>,
    pub scroll: Option<unsafe extern "C" fn(Gpointer, c_int, c_int)>,
    pub visible_lines: Option<unsafe extern "C" fn(Gpointer, *mut c_int, *mut c_int) -> Gboolean>,
    pub clipboard_set: Option<unsafe extern "C" fn(Gpointer, *const c_char)>,
    pub file_name: Option<unsafe extern "C" fn(Gpointer) -> *const c_char>,
    pub goto_definition: Option<unsafe extern "C" fn(Gpointer, *const c_char, Gboolean) -> Gboolean>,
    pub jump_history: Option<unsafe extern "C" fn(Gpointer, Gboolean) -> Gboolean>,
    pub keyword_help: Option<unsafe extern "C" fn(Gpointer, *const c_char) -> Gboolean>,
    pub references: Option<unsafe extern "C" fn(Gpointer) -> Gboolean>,
    pub diagnostic_step: Option<unsafe extern "C" fn(Gpointer, Gboolean) -> Gboolean>,
    pub match_pair: Option<unsafe extern "C" fn(Gpointer, *mut gtk::GtkTextIter) -> Gboolean>,
    pub select_node: Option<unsafe extern "C" fn(Gpointer, Gboolean, c_int) -> Gboolean>,
    pub goto_implementation: Option<unsafe extern "C" fn(Gpointer, Gboolean) -> Gboolean>,
    pub fold: Option<unsafe extern "C" fn(Gpointer, u32) -> Gboolean>,
}

/// VimOptions of vim_engine.rs (vim_engine_options() hands it to C)
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VimOptions {
    pub ignorecase: Gboolean,
    pub smartcase: Gboolean,
    pub hlsearch: Gboolean,
    pub incsearch: Gboolean,
    pub wrapscan: Gboolean,
    pub expandtab: Gboolean,
    pub autoindent: Gboolean,
    pub autoread: Gboolean,
    pub unnamedplus: Gboolean,
    pub shiftwidth: c_int,
    pub tabstop: c_int,
    pub softtabstop: c_int,
    pub textwidth: c_int,
    pub fixendofline: Gboolean,
}

/// A C string kept by the engine: the bytes and their NUL (pointers to it
/// go to C: vim_engine_register())
#[derive(Clone, Default)]
pub struct Z(Vec<u8>);

impl Z {
    /// g_strdup(): the bytes up to a NUL
    pub fn new(b: &[u8]) -> Z {
        let mut v = until_nul(b).to_vec();
        v.push(0);
        Z(v)
    }
    pub fn b(&self) -> &[u8] {
        &self.0[..self.0.len() - 1]
    }
    pub fn ptr(&self) -> *const c_char {
        self.0.as_ptr().cast()
    }
}

/// A register: text (None: empty) and type
#[derive(Clone, Default)]
pub struct Reg {
    pub text: Option<Z>,
    pub ty: c_int,
}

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
}

pub struct VimEngine {
    handlers: RefCell<Vec<gtk4::glib::SignalHandlerId>>,
    pub buf: gtk4::TextBuffer, // held by the engine
    pub host: Cell<VimHost>,
    pub hd: Cell<Gpointer>,
    pub opt: Cell<VimOptions>,
    pub mode: Cell<c_int>,

    pub pending: RefCell<Vec<u32>>, // keys of the command being typed

    // Command line
    pub cl_prompt: Cell<u32>,       // ':' '/' '?' (0: closed)
    pub cl_internal: Cell<bool>,    // typed through vim_engine_feed (replay)
    pub cl_text: RefCell<Vec<u8>>,     // internal command line text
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
    pub blk_append: Cell<bool>,
    pub blk_eol: Cell<bool>,

    // Dot repeat
    pub dot: RefCell<Vec<u8>>, // keys without count and register
    pub dot_count: Cell<c_int>,
    pub dot_reg: Cell<u32>,
    pub dot_visual: Cell<bool>,
    pub dot_vis_mode: Cell<c_int>,
    pub dot_vis_lines: Cell<c_int>, // lines - 1
    pub dot_vis_cols: Cell<c_int>,  // chars (single line) / end column / block width
    pub dot_pending: RefCell<Option<Vec<u8>>>, // command that entered Insert mode, waiting for Esc
    pub dot_pending_visual: Cell<bool>,
    pub replaying: Cell<c_int>, // > 0 while keys are replayed

    // Registers, marks, jumps
    pub regs: RefCell<Vec<Reg>>,              // 128
    pub clip_own: RefCell<Option<Vec<u8>>>,   // text we put on the clipboard ourselves
    pub marks: RefCell<Vec<Option<gtk4::TextMark>>>,
    pub jumps: RefCell<Vec<gtk4::TextMark>>,
    pub jump_pos: Cell<c_int>,

    // Search
    pub last_pat: RefCell<Option<Z>>,
    pub last_fwd: Cell<bool>,
    pub hl_active: Cell<bool>,    // hlsearch shown (until :noh)
    pub buffer_dirty: Cell<bool>, // buffer changed since the highlight
    pub sub_pat: RefCell<Option<Vec<u8>>>,
    pub sub_rep: RefCell<Option<Vec<u8>>>,
    pub sub_flags: RefCell<Option<Vec<u8>>>,
    pub find_char: Cell<u32>,
    pub find_kind: Cell<u32>, // f F t T

    // Macros
    pub rec_reg: Cell<u32>,
    pub rec: RefCell<Vec<u8>>,
    pub rec_started: Cell<bool>, // the key that started recording is not recorded
    pub last_macro: Cell<u32>,
    pub last_ex: RefCell<Option<Z>>,
    pub macro_depth: Cell<c_int>,

    pub hist_cmd: RefCell<Vec<Vec<u8>>>,
    pub hist_search: RefCell<Vec<Vec<u8>>>,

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

/// The host's file name ("%" register, Ctrl-G), None when it has none
pub fn host_file_name(e: &VimEngine) -> Option<Vec<u8>> {
    match e.host.get().file_name {
        // SAFETY: the host's callback; it returns NULL or a C string
        Some(f) => unsafe { cstr(f(e.hd.get())) }.map(<[u8]>::to_vec),
        None => None,
    }
}

/// The host's visible lines: (known, first, last) with the given defaults
pub fn host_visible_lines(e: &VimEngine, first: c_int, last: c_int) -> (bool, c_int, c_int) {
    let (mut f, mut l) = (first, last);
    let known = match e.host.get().visible_lines {
        // SAFETY: the host's callback with its data and two ints
        Some(v) => (unsafe { v(e.hd.get(), &mut f, &mut l) }) != 0,
        None => false,
    };
    (known, f, l)
}

/// host.ex_command(name, bang, args, error): None when the host has none;
/// Some((handled, error message))
pub fn host_ex(e: &VimEngine, name: &[u8], bang: bool, args: &[u8], want_err: bool) -> Option<(bool, Option<Vec<u8>>)> {
    let f = e.host.get().ex_command?;
    let (n, a) = (cstring(name), cstring(args));
    let mut err: *mut c_char = null_mut();
    // SAFETY: the host's callback with its data, C strings and an out string
    let handled = unsafe { f(e.hd.get(), n.as_ptr(), bang as Gboolean, a.as_ptr(), if want_err { &mut err } else { null_mut() }) } != 0;
    // SAFETY: err is NULL or a string the host allocated for us
    Some((handled, unsafe { crate::glib::take(err) }))
}

pub fn state_changed(e: &VimEngine) {
    if let Some(f) = e.host.get().state_changed {
        // SAFETY: the host's callback with its data
        unsafe { f(e.hd.get()) };
    }
}

/// A message in the command line area (error: the command failed)
pub fn message(e: &VimEngine, error: bool, text: &[u8]) {
    if error {
        e.beeped.set(true);
    }
    if let Some(f) = e.host.get().message {
        let t = cstring(text);
        // SAFETY: the host's callback with its data and a C string
        unsafe { f(e.hd.get(), t.as_ptr(), error as Gboolean) };
    }
}

pub fn beep(e: &VimEngine) {
    e.beeped.set(true);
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

/// # Safety
/// `buffer` is a GtkTextBuffer; `host` NULL or a VimHost.
pub unsafe extern "C" fn vim_engine_new(buffer: *mut gtk::GtkTextBuffer, host: *const VimHost, host_data: Gpointer) -> E {
    // SAFETY: buffer is a GtkTextBuffer (caller's contract); not floating
    let buf: gtk4::TextBuffer = gtk4::glib::translate::from_glib_none(buffer);
    let host = if host.is_null() { VimHost::default() } else { *host };
    Rc::into_raw(VimEngine::new(&buf, host, host_data)) as E
}

impl VimEngine {
    /// A new engine on buf, with the host's callbacks
    pub fn new(buf: &gtk4::TextBuffer, host: VimHost, host_data: Gpointer) -> Rc<VimEngine> {
    let e = Rc::new(VimEngine {
        handlers: RefCell::new(Vec::new()),
        tag_visual: ensure_tag(buf, c"vim-visual", c"@editor_selection"),
        tag_search: ensure_tag(buf, c"vim-search", c"@editor_match"),
        tag_incsearch: ensure_tag(buf, c"vim-incsearch", c"@editor_match_current"),
        buf: buf.clone(),
        host: Cell::new(host),
        hd: Cell::new(host_data),
        opt: Cell::new(VimOptions {
            ignorecase: 1,
            smartcase: 1,
            hlsearch: 1,
            incsearch: 1,
            wrapscan: 1,
            expandtab: 1,
            autoindent: 1,
            autoread: 1,
            fixendofline: 1,
            unnamedplus: 1,
            shiftwidth: 4,
            tabstop: 8,
            softtabstop: -1,
            textwidth: 79,
        }),
        mode: Cell::new(MODE_NORMAL),
        pending: RefCell::new(Vec::new()),
        cl_prompt: Cell::new(0),
        cl_internal: Cell::new(false),
        cl_text: RefCell::new(Vec::new()),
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
        blk_append: Cell::new(false),
        blk_eol: Cell::new(false),
        dot: RefCell::new(Vec::new()),
        dot_count: Cell::new(0),
        dot_reg: Cell::new(0),
        dot_visual: Cell::new(false),
        dot_vis_mode: Cell::new(MODE_NORMAL),
        dot_vis_lines: Cell::new(0),
        dot_vis_cols: Cell::new(0),
        dot_pending: RefCell::new(None),
        dot_pending_visual: Cell::new(false),
        replaying: Cell::new(0),
        regs: RefCell::new(vec![Reg::default(); 128]),
        clip_own: RefCell::new(None),
        marks: RefCell::new(vec![None; 128]),
        jumps: RefCell::new(Vec::new()),
        jump_pos: Cell::new(0),
        last_pat: RefCell::new(None),
        last_fwd: Cell::new(true),
        hl_active: Cell::new(false),
        buffer_dirty: Cell::new(false),
        sub_pat: RefCell::new(None),
        sub_rep: RefCell::new(None),
        sub_flags: RefCell::new(None),
        find_char: Cell::new(0),
        find_kind: Cell::new(0),
        rec_reg: Cell::new(0),
        rec: RefCell::new(Vec::new()),
        rec_started: Cell::new(false),
        last_macro: Cell::new(0),
        last_ex: RefCell::new(None),
        macro_depth: Cell::new(0),
        hist_cmd: RefCell::new(Vec::new()),
        hist_search: RefCell::new(Vec::new()),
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

    /// Stop following the buffer and remove the engine's marks and tags
    pub fn close(&self) {
        let e = self;
        end_change(e);
        for id in e.handlers.take() {
            e.buf.disconnect(id);
        }
        remove_tag_everywhere(e, &e.tag_visual);
        remove_tag_everywhere(e, &e.tag_search);
        remove_tag_everywhere(e, &e.tag_incsearch);
        let marks: Vec<gtk4::TextMark> = e.marks.take().into_iter().flatten().collect();
        for m in marks.iter().chain(e.jumps.take().iter()) {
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

/// # Safety
/// `e` is NULL or an engine.
pub unsafe extern "C" fn vim_engine_set_host_data(e: E, host_data: Gpointer) {
    // SAFETY: e is NULL or a live engine (caller's contract)
    if let Some(e) = unsafe { e.as_ref() } {
        e.hd.set(host_data);
    }
}

/// # Safety
/// `e` is NULL or an engine.
pub unsafe extern "C" fn vim_engine_get_host_data(e: E) -> Gpointer {
    // SAFETY: e is NULL or a live engine (caller's contract)
    unsafe { e.as_ref() }.map_or(null_mut(), |e| e.hd.get())
}

/// # Safety
/// `e` is NULL or an engine, not used afterwards.
pub unsafe extern "C" fn vim_engine_free(e: E) {
    if e.is_null() {
        return;
    }
    // SAFETY: e came from vim_engine_new() (caller's contract)
    let e = unsafe { Rc::from_raw(e as *const VimEngine) };
    e.close();
    drop(e); // and its reference to the buffer
}

/// # Safety
/// `e` is an engine.
pub unsafe extern "C" fn vim_engine_options(e: E) -> *mut VimOptions {
    // SAFETY: e is a live engine (caller's contract)
    let e = unsafe { &*e };
    e.opt.as_ptr()
}

/// # Safety
/// `e` is an engine.
pub unsafe extern "C" fn vim_engine_mode(e: E) -> c_int {
    // SAFETY: e is a live engine (caller's contract)
    let e = unsafe { &*e };
    if e.mode.get() == MODE_NORMAL && !e.pending.borrow().is_empty() && e.pending.borrow().iter().any(|&k| b"dcy<>=".iter().any(|&o| k == o as u32)) {
        return MODE_OPERATOR_PENDING;
    }
    e.mode.get()
}

/// # Safety
/// `e` is an engine.
pub unsafe extern "C" fn vim_engine_mode_label(e: E) -> *const c_char {
    // SAFETY: e is a live engine (caller's contract)
    let e = unsafe { &*e };
    let s: &'static std::ffi::CStr = match e.mode.get() {
        MODE_INSERT => {
            if e.ins_ctrl_o.get() {
                c"-- (insert) --"
            } else {
                c"-- INSERT --"
            }
        }
        MODE_REPLACE => c"-- REPLACE --",
        MODE_VISUAL => c"-- VISUAL --",
        MODE_VISUAL_LINE => c"-- VISUAL LINE --",
        MODE_VISUAL_BLOCK => c"-- VISUAL BLOCK --",
        MODE_CMDLINE => c"COMMAND",
        _ => {
            if e.ins_ctrl_o.get() {
                c"-- (insert) --"
            } else {
                c"NORMAL"
            }
        }
    };
    s.as_ptr()
}

/// # Safety
/// `e` is an engine.
pub unsafe extern "C" fn vim_engine_pending_keys(e: E) -> *mut c_char {
    // SAFETY: e is a live engine (caller's contract)
    let e = unsafe { &*e };
    let mut raw = Vec::new();
    for &k in e.pending.borrow().iter() {
        push_char(&mut raw, k);
    }
    strdup(&to_display(&raw))
}

/// # Safety
/// `e` is an engine.
pub unsafe extern "C" fn vim_engine_recording(e: E) -> u32 {
    // SAFETY: e is a live engine (caller's contract)
    let e = unsafe { &*e };
    e.rec_reg.get()
}

/// # Safety
/// `e` is an engine; `iter` a GtkTextIter.
pub unsafe extern "C" fn vim_engine_get_cursor(e: E, iter: *mut gtk::GtkTextIter) {
    // SAFETY: e is a live engine (caller's contract)
    let e = unsafe { &*e };
    *iter = cursor(e).raw();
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
    if !is_insert(e.mode.get()) && e.mode.get() != MODE_CMDLINE {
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
    if e.buffer_dirty.get() && e.hl_active.get() && !is_insert(e.mode.get()) {
        e.buffer_dirty.set(false);
        highlight_search(e);
    }
    e.last_cursor_off.set(cursor(e).off());
    state_changed(e);
}

pub fn after_command(e: &VimEngine) {
    finish_key(e, true);
}

/// Ask the host for the definition of the word under the cursor; the jump
/// list remembers where it started. FALSE when the host does not look up.
pub fn host_goto_definition(e: &VimEngine, declaration: bool) -> bool {
    let Some(f) = e.host.get().goto_definition else { return false };
    let Some((ws, we)) = word_under_cursor(e) else { return false };
    let word = cstring(&ws.slice(&we));
    // The lookup is asynchronous: the cursor has not moved yet
    // SAFETY: the host's callback with its data and a C string
    let handled = unsafe { f(e.hd.get(), word.as_ptr(), declaration as Gboolean) } != 0;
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
                exec_operator_lines(e, cmd);
                if cmd.op[0] != b'y' as u32 {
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
        let mut extra = e.last_pat.borrow().as_ref().map(|z| z.b().to_vec()).unwrap_or_default();
        push_char(&mut extra, KEY_CR);
        start_recording_dot(e, &cmd, Some(&extra));
    }
    after_command(e);
}

fn feed_key(e: &VimEngine, key: u32) -> bool {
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
                if !is_special(key) {
                    push_char(&mut e.cl_text.borrow_mut(), key);
                } else if key == KEY_TAB {
                    e.cl_text.borrow_mut().push(b'\t');
                }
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
    let st = parse(&e.pending.borrow(), is_visual(e.mode.get()), e.rec_reg.get() != 0, &mut cmd);
    if st == PARSE_INCOMPLETE {
        state_changed(e);
        return true;
    }
    let npending = e.pending.borrow().len();
    e.pending.borrow_mut().clear();
    if st == PARSE_INVALID {
        state_changed(e);
        // A lone key Vim does not use (Ctrl+S...) goes to the application
        return !(npending == 1 && is_ctrl(key));
    }
    e.beeped.set(false);
    exec_command(e, &cmd);
    true
}

/// # Safety
/// `e` is an engine.
pub unsafe extern "C" fn vim_engine_feed(e: E, key: u32) -> Gboolean {
    // SAFETY: e is a live engine (caller's contract)
    feed(unsafe { &*e }, key) as Gboolean
}

/// Feed one key (a gunichar or a VIM_KEY_*); false: the text view handles it
pub fn feed(e: &VimEngine, key: u32) -> bool {
    let key = vim_key_normalize(key);
    if key == 0 {
        return false;
    }
    let handled = feed_key(e, key);
    if e.rec_reg.get() != 0 && e.replaying.get() == 0 {
        if e.rec_started.get() {
            e.rec_started.set(false);
        } else if handled {
            push_char(&mut e.rec.borrow_mut(), key);
        }
    }
    handled
}

pub fn feed_internal(e: &VimEngine, keys: &[u8]) {
    e.replaying.set(e.replaying.get() + 1);
    for k in chars(keys) {
        feed(e, k);
    }
    e.replaying.set(e.replaying.get() - 1);
}

/// # Safety
/// `e` is an engine; `keys` NULL or a C string.
pub unsafe extern "C" fn vim_engine_feed_keys(e: E, keys: *const c_char) {
    // SAFETY: e is a live engine (caller's contract)
    let e = unsafe { &*e };
    feed_internal(e, cstr(keys).unwrap_or_default());
}

/// # Safety
/// `e` is NULL or an engine.
pub unsafe extern "C" fn vim_engine_undoing(e: E) -> Gboolean {
    // SAFETY: e is NULL or a live engine (caller's contract)
    unsafe { e.as_ref() }.is_some_and(|e| e.undoing.get()) as Gboolean
}

/// # Safety
/// `e` is NULL or an engine.
pub unsafe extern "C" fn vim_engine_cancel_pending(e: E) -> Gboolean {
    // SAFETY: e is NULL or a live engine (caller's contract)
    let Some(e) = (unsafe { e.as_ref() }) else { return 0 };
    if e.pending.borrow().is_empty() {
        return 0;
    }
    e.pending.borrow_mut().clear();
    state_changed(e);
    1
}

/// # Safety
/// `e` is an engine.
pub unsafe extern "C" fn vim_engine_reset(e: E) {
    // SAFETY: e is a live engine (caller's contract)
    reset(unsafe { &*e });
}

/// Back to Normal mode, nothing pending
pub fn reset(e: &VimEngine) {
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

pub use super::vim_engine_ex::{vim_engine_cmdline_cancel, vim_engine_cmdline_submit};
