//! Vim engine: modes, registers, marks, undo grouping, recording, lifecycle
//! and key feeding (vim/vim_engine.rs). Motions, Insert mode, operators,
//! Normal and Visual commands are in vim_engine_*.rs; Ex commands and search
//! in vim_engine_ex.rs and vim_engine_ex_cmds.rs.
//!
//! The engine is reached through a raw pointer (E) everywhere, as the C
//! did: the buffer's signals call back into it while it edits the buffer.

use super::vim_engine_ex::{highlight_search, word_under_cursor};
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
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};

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
    pub buf: *mut gtk::GtkTextBuffer,
    pub host: VimHost,
    pub hd: Gpointer,
    pub opt: VimOptions,
    pub mode: c_int,

    pub pending: Vec<u32>, // keys of the command being typed

    // Command line
    pub cl_prompt: u32,       // ':' '/' '?' (0: closed)
    pub cl_internal: bool,    // typed through vim_engine_feed (replay)
    pub cl_text: Vec<u8>,     // internal command line text
    pub cl_return_mode: c_int, // mode under the command line
    pub cl_has_op: bool,      // operator waiting for a / ? motion
    pub cl_op: VimCmd,
    pub cl_origin: c_int, // cursor offset when the command line opened
    pub hist_pos: c_int,
    pub cl_prefill: Option<Vec<u8>>, // text the command line opened with ('<,'>)
    pub global_depth: c_int,         // :global running

    // Visual mode
    pub vis_anchor: *mut gtk::GtkTextMark,
    pub vis_eol: bool, // $ in Visual block mode
    pub last_vis_mode: c_int,
    pub last_vis_eol: bool,
    pub last_vis_cursor_off: c_int, // offsets for gv (marks '< '> hold the range)
    pub last_vis_anchor_off: c_int,

    // Column memory for j / k
    pub curswant: c_int,
    pub want_eol: bool,
    pub last_cursor_off: c_int, // cursor after the last command (-1: unknown)

    // Undo grouping and Insert session
    pub change_open: bool,
    pub ins_keys: Vec<u8>, // what was typed in this Insert session
    pub ins_count: c_int,
    pub ins_kind: u32,
    pub ins_start: *mut gtk::GtkTextMark,
    pub ins_ctrl_o: bool,     // Ctrl-O: back to Insert after one command
    pub ins_ctrl_r: bool,     // Ctrl-R: next key names a register
    pub ins_ctrl_v: bool,     // Ctrl-V: next key is inserted literally
    pub ins_repeating: bool,  // replaying the session for a count
    pub replace_stack: Vec<u8>, // Replace mode: characters overwritten (0x1: appended)
    // Keyword completion (Ctrl-N / Ctrl-P)
    pub compl_words: Option<Vec<Vec<u8>>>,
    pub compl_index: c_int,
    pub compl_prefix: Option<Vec<u8>>,
    pub compl_start: c_int, // offset where the completed word starts

    // Block insert (Visual block I / A / c)
    pub blk_active: bool,
    pub blk_first: c_int,
    pub blk_last: c_int,
    pub blk_vcol: c_int,
    pub blk_append: bool,
    pub blk_eol: bool,

    // Dot repeat
    pub dot: Vec<u8>, // keys without count and register
    pub dot_count: c_int,
    pub dot_reg: u32,
    pub dot_visual: bool,
    pub dot_vis_mode: c_int,
    pub dot_vis_lines: c_int, // lines - 1
    pub dot_vis_cols: c_int,  // chars (single line) / end column / block width
    pub dot_pending: Option<Vec<u8>>, // command that entered Insert mode, waiting for Esc
    pub dot_pending_visual: bool,
    pub replaying: c_int, // > 0 while keys are replayed

    // Registers, marks, jumps
    pub regs: Vec<Reg>,              // 128
    pub clip_own: Option<Vec<u8>>,   // text we put on the clipboard ourselves
    pub marks: [*mut gtk::GtkTextMark; 128],
    pub jumps: Vec<*mut gtk::GtkTextMark>,
    pub jump_pos: c_int,

    // Search
    pub last_pat: Option<Z>,
    pub last_fwd: bool,
    pub hl_active: bool,    // hlsearch shown (until :noh)
    pub buffer_dirty: bool, // buffer changed since the highlight
    pub sub_pat: Option<Vec<u8>>,
    pub sub_rep: Option<Vec<u8>>,
    pub sub_flags: Option<Vec<u8>>,
    pub find_char: u32,
    pub find_kind: u32, // f F t T

    // Macros
    pub rec_reg: u32,
    pub rec: Vec<u8>,
    pub rec_started: bool, // the key that started recording is not recorded
    pub last_macro: u32,
    pub last_ex: Option<Z>,
    pub macro_depth: c_int,

    pub hist_cmd: Vec<Vec<u8>>,
    pub hist_search: Vec<Vec<u8>>,

    pub tag_visual: *mut gtk::GtkTextTag,
    pub tag_search: *mut gtk::GtkTextTag,
    pub tag_incsearch: *mut gtk::GtkTextTag,
    pub self_edit: c_int,           // > 0: changes made by the engine are not recorded
    pub undo_steps: Vec<UndoStep>,  // steps [0, undo_pos) are applied
    pub undo_pos: c_int,
    pub undo_cur: Option<UndoStep>, // step being recorded
    pub undoing: bool,              // applying undo / redo: not recorded
    pub ext_action: bool,           // a user action of someone else (Org command, paste) is open
    pub saved_pos: c_int,           // undo_pos when the buffer was saved (-1: none)
    pub beeped: bool,               // the last command failed (stops a running macro)
    pub updating_visual: bool,      // re-entrancy guard of the Visual highlight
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

/// # Safety (every function taking an E)
/// `e` is a live engine.
pub unsafe fn iter_at(e: E, offset: c_int) -> It {
    at_offset((*e).buf, offset)
}

pub unsafe fn iter_line(e: E, line: c_int) -> It {
    at_line((*e).buf, line)
}

pub unsafe fn place_cursor(e: E, it: &It) {
    gtk::gtk_text_buffer_place_cursor((*e).buf, it.p());
}

pub unsafe fn move_mark(e: E, mark: *mut gtk::GtkTextMark, it: &It) {
    gtk::gtk_text_buffer_move_mark((*e).buf, mark, it.p());
}

pub unsafe fn create_mark(e: E, it: &It) -> *mut gtk::GtkTextMark {
    gtk::gtk_text_buffer_create_mark((*e).buf, null(), it.p(), 1)
}

pub unsafe fn delete_mark(e: E, mark: *mut gtk::GtkTextMark) {
    gtk::gtk_text_buffer_delete_mark((*e).buf, mark);
}

pub unsafe fn char_count(e: E) -> c_int {
    gtk::gtk_text_buffer_get_char_count((*e).buf)
}

pub unsafe fn bounds(e: E) -> (It, It) {
    let (mut s, mut t) = (It::zero(), It::zero());
    gtk::gtk_text_buffer_get_bounds((*e).buf, s.m(), t.m());
    (s, t)
}

pub unsafe fn remove_tag_everywhere(e: E, tag: *mut gtk::GtkTextTag) {
    let (s, t) = bounds(e);
    gtk::gtk_text_buffer_remove_tag((*e).buf, tag, s.p(), t.p());
}

pub unsafe fn begin_user_action(e: E) {
    gtk::gtk_text_buffer_begin_user_action((*e).buf);
}

pub unsafe fn end_user_action(e: E) {
    gtk::gtk_text_buffer_end_user_action((*e).buf);
}

pub unsafe fn modified(e: E) -> bool {
    gtk::gtk_text_buffer_get_modified((*e).buf) != 0
}

/// The host's file name ("%" register, Ctrl-G), None when it has none
pub unsafe fn host_file_name(e: E) -> Option<Vec<u8>> {
    match (*e).host.file_name {
        Some(f) => cstr(f((*e).hd)).map(<[u8]>::to_vec),
        None => None,
    }
}

/// The host's visible lines: (known, first, last) with the given defaults
pub unsafe fn host_visible_lines(e: E, first: c_int, last: c_int) -> (bool, c_int, c_int) {
    let (mut f, mut l) = (first, last);
    let known = match (*e).host.visible_lines {
        Some(v) => v((*e).hd, &mut f, &mut l) != 0,
        None => false,
    };
    (known, f, l)
}

/// host.ex_command(name, bang, args, error): None when the host has none;
/// Some((handled, error message))
pub unsafe fn host_ex(e: E, name: &[u8], bang: bool, args: &[u8], want_err: bool) -> Option<(bool, Option<Vec<u8>>)> {
    let f = (*e).host.ex_command?;
    let (n, a) = (cstring(name), cstring(args));
    let mut err: *mut c_char = null_mut();
    let handled = f((*e).hd, n.as_ptr(), bang as Gboolean, a.as_ptr(), if want_err { &mut err } else { null_mut() }) != 0;
    Some((handled, crate::glib::take(err)))
}

pub unsafe fn state_changed(e: E) {
    if let Some(f) = (*e).host.state_changed {
        f((*e).hd);
    }
}

/// A message in the command line area (error: the command failed)
pub unsafe fn message(e: E, error: bool, text: &[u8]) {
    if error {
        (*e).beeped = true;
    }
    if let Some(f) = (*e).host.message {
        let t = cstring(text);
        f((*e).hd, t.as_ptr(), error as Gboolean);
    }
}

pub unsafe fn beep(e: E) {
    (*e).beeped = true;
}

/// The engine's buffer, borrowed as a gtk4-rs object
pub unsafe fn gbuf(e: E) -> gtk4::glib::translate::Borrowed<gtk4::TextBuffer> {
    gtk4::glib::translate::from_glib_borrow((*e).buf)
}

/// A tag of the engine, borrowed as a gtk4-rs object
pub unsafe fn gtag(tag: *mut gtk::GtkTextTag) -> gtk4::glib::translate::Borrowed<gtk4::TextTag> {
    gtk4::glib::translate::from_glib_borrow(tag)
}

pub unsafe fn cursor(e: E) -> It {
    at_mark((*e).buf, gtk::gtk_text_buffer_get_insert((*e).buf))
}

pub unsafe fn cursor_line(e: E) -> c_int {
    cursor(e).line()
}

pub unsafe fn last_line(e: E) -> c_int {
    gtk::gtk_text_buffer_get_line_count((*e).buf) - 1
}

pub unsafe fn set_cursor(e: E, it: &It) {
    place_cursor(e, it);
    if is_visual((*e).mode) {
        update_visual(e);
    }
}

pub unsafe fn remember_column(e: E) {
    let it = cursor(e);
    (*e).curswant = vcol(&it, (*e).opt.tabstop);
    (*e).want_eol = false;
}

pub unsafe fn set_cursor_line(e: E, mut line: c_int, nonblank: bool) {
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
    if !is_insert((*e).mode) {
        clamp_normal(&mut it);
    }
    set_cursor(e, &it);
    remember_column(e);
}

pub unsafe fn clamp_cursor(e: E) {
    let it = cursor(e);
    let mut c = it;
    clamp_normal(&mut c);
    if !c.same(&it) {
        place_cursor(e, &c);
    }
}

pub unsafe fn line_text(e: E, line: c_int) -> Vec<u8> {
    let s = iter_line(e, line);
    let mut t = s;
    line_end(&mut t);
    buf_slice((*e).buf, &s, &t)
}

pub unsafe fn slice(e: E, a: c_int, b: c_int) -> Vec<u8> {
    let s = iter_at(e, a);
    let t = iter_at(e, b);
    buf_slice((*e).buf, &s, &t)
}

/// Insert text at `at` (moved after it), not recorded as typed
pub unsafe fn insert_text(e: E, at: &mut It, text: &[u8]) {
    let text = until_nul(text);
    if text.is_empty() {
        return;
    }
    (*e).self_edit += 1;
    gtk::gtk_text_buffer_insert((*e).buf, at.m(), text.as_ptr().cast(), text.len() as c_int);
    (*e).self_edit -= 1;
}

/// Delete [s, t) (both left at the deletion point)
pub unsafe fn delete(e: E, s: &mut It, t: &mut It) {
    if s.same(t) {
        return;
    }
    (*e).self_edit += 1;
    gtk::gtk_text_buffer_delete((*e).buf, s.m(), t.m());
    (*e).self_edit -= 1;
}

pub unsafe fn insert_at_cursor(e: E, text: &[u8]) {
    let mut it = cursor(e);
    insert_text(e, &mut it, text);
    place_cursor(e, &it);
}

unsafe fn make_indent(e: E, mut width: c_int) -> Vec<u8> {
    let mut s = Vec::new();
    if width < 0 {
        width = 0;
    }
    if (*e).opt.expandtab == 0 && (*e).opt.tabstop > 0 {
        for _ in 0..width / (*e).opt.tabstop {
            s.push(b'\t');
        }
        width %= (*e).opt.tabstop;
    }
    for _ in 0..width {
        s.push(b' ');
    }
    s
}

/// Leading white space of a line as text
pub unsafe fn line_indent_text(e: E, line: c_int) -> Vec<u8> {
    let s = iter_line(e, line);
    let mut t = s;
    first_nonblank(&mut t);
    buf_slice((*e).buf, &s, &t)
}

pub unsafe fn set_line_indent(e: E, line: c_int, width: c_int) {
    let mut s = iter_line(e, line);
    let mut t = s;
    first_nonblank(&mut t);
    let old = buf_slice((*e).buf, &s, &t);
    let ind = make_indent(e, width);
    if old != ind {
        delete(e, &mut s, &mut t);
        insert_text(e, &mut s, &ind);
    }
}

// ---------------------------------------------------------------------------
// Lifecycle
// ---------------------------------------------------------------------------

unsafe fn ensure_tag(buf: *mut gtk::GtkTextBuffer, name: &std::ffi::CStr, bg: &'static std::ffi::CStr) -> *mut gtk::GtkTextTag {
    let table = gtk::gtk_text_buffer_get_tag_table(buf);
    // bg: a palette role ("@editor_selection"), followed on theme changes
    let tag = gtk4::glib::object::ObjectType::as_ptr(&text_tag_create(&gtk4::glib::translate::from_glib_none(buf), Some(name), true, &[(c"background", TagVal::S(bg))]));
    gtk::gtk_text_tag_set_priority(tag, gtk::gtk_text_tag_table_get_size(table) - 1);
    tag
}

unsafe fn connect(buf: *mut gtk::GtkTextBuffer, signal: &std::ffi::CStr, handler: unsafe extern "C" fn(), e: E) -> std::ffi::c_ulong {
    gobject::g_signal_connect_data(buf.cast(), signal.as_ptr(), Some(handler), e.cast(), None, 0)
}

type Buf2 = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, Gpointer);
type InsertH = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut gtk::GtkTextIter, *mut c_char, c_int, Gpointer);
type DeleteH = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut gtk::GtkTextIter, *mut gtk::GtkTextIter, Gpointer);
type MarkH = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut gtk::GtkTextIter, *mut gtk::GtkTextMark, Gpointer);

/// # Safety
/// `buffer` is a GtkTextBuffer; `host` NULL or a VimHost.
pub unsafe extern "C" fn vim_engine_new(buffer: *mut gtk::GtkTextBuffer, host: *const VimHost, host_data: Gpointer) -> E {
    gobject::g_object_ref(buffer.cast());
    let e = Box::into_raw(Box::new(VimEngine {
        buf: buffer,
        host: if host.is_null() { VimHost::default() } else { *host },
        hd: host_data,
        opt: VimOptions {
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
        },
        mode: MODE_NORMAL,
        pending: Vec::new(),
        cl_prompt: 0,
        cl_internal: false,
        cl_text: Vec::new(),
        cl_return_mode: MODE_NORMAL,
        cl_has_op: false,
        cl_op: VimCmd::default(),
        cl_origin: 0,
        hist_pos: 0,
        cl_prefill: None,
        global_depth: 0,
        vis_anchor: null_mut(),
        vis_eol: false,
        last_vis_mode: MODE_NORMAL,
        last_vis_eol: false,
        last_vis_cursor_off: 0,
        last_vis_anchor_off: 0,
        curswant: 0,
        want_eol: false,
        last_cursor_off: -1,
        change_open: false,
        ins_keys: Vec::new(),
        ins_count: 0,
        ins_kind: 0,
        ins_start: null_mut(),
        ins_ctrl_o: false,
        ins_ctrl_r: false,
        ins_ctrl_v: false,
        ins_repeating: false,
        replace_stack: Vec::new(),
        compl_words: None,
        compl_index: 0,
        compl_prefix: None,
        compl_start: 0,
        blk_active: false,
        blk_first: 0,
        blk_last: 0,
        blk_vcol: 0,
        blk_append: false,
        blk_eol: false,
        dot: Vec::new(),
        dot_count: 0,
        dot_reg: 0,
        dot_visual: false,
        dot_vis_mode: MODE_NORMAL,
        dot_vis_lines: 0,
        dot_vis_cols: 0,
        dot_pending: None,
        dot_pending_visual: false,
        replaying: 0,
        regs: vec![Reg::default(); 128],
        clip_own: None,
        marks: [null_mut(); 128],
        jumps: Vec::new(),
        jump_pos: 0,
        last_pat: None,
        last_fwd: true,
        hl_active: false,
        buffer_dirty: false,
        sub_pat: None,
        sub_rep: None,
        sub_flags: None,
        find_char: 0,
        find_kind: 0,
        rec_reg: 0,
        rec: Vec::new(),
        rec_started: false,
        last_macro: 0,
        last_ex: None,
        macro_depth: 0,
        hist_cmd: Vec::new(),
        hist_search: Vec::new(),
        tag_visual: null_mut(),
        tag_search: null_mut(),
        tag_incsearch: null_mut(),
        self_edit: 0,
        undo_steps: Vec::new(),
        undo_pos: 0,
        undo_cur: None,
        undoing: false,
        ext_action: false,
        saved_pos: 0,
        beeped: false,
        updating_visual: false,
    }));
    (*e).tag_visual = ensure_tag(buffer, c"vim-visual", c"@editor_selection");
    (*e).tag_search = ensure_tag(buffer, c"vim-search", c"@editor_match");
    (*e).tag_incsearch = ensure_tag(buffer, c"vim-incsearch", c"@editor_match_current");
    connect(buffer, c"insert-text", std::mem::transmute::<InsertH, unsafe extern "C" fn()>(on_insert_text), e);
    connect(buffer, c"delete-range", std::mem::transmute::<DeleteH, unsafe extern "C" fn()>(on_delete_range), e);
    connect(buffer, c"mark-set", std::mem::transmute::<MarkH, unsafe extern "C" fn()>(on_mark_set), e);
    connect(buffer, c"modified-changed", std::mem::transmute::<Buf2, unsafe extern "C" fn()>(on_modified_changed), e);
    connect(buffer, c"begin-user-action", std::mem::transmute::<Buf2, unsafe extern "C" fn()>(on_begin_user_action), e);
    connect(buffer, c"end-user-action", std::mem::transmute::<Buf2, unsafe extern "C" fn()>(on_end_user_action), e);
    (*e).saved_pos = if modified(e) { -1 } else { 0 };
    let mut it = cursor(e);
    clamp_normal(&mut it);
    place_cursor(e, &it);
    e
}

/// # Safety
/// `e` is NULL or an engine.
pub unsafe extern "C" fn vim_engine_set_host_data(e: E, host_data: Gpointer) {
    if !e.is_null() {
        (*e).hd = host_data;
    }
}

/// # Safety
/// `e` is NULL or an engine.
pub unsafe extern "C" fn vim_engine_get_host_data(e: E) -> Gpointer {
    if e.is_null() {
        null_mut()
    } else {
        (*e).hd
    }
}

/// # Safety
/// `e` is NULL or an engine, not used afterwards.
pub unsafe extern "C" fn vim_engine_free(e: E) {
    if e.is_null() {
        return;
    }
    end_change(e);
    gobject::g_signal_handlers_disconnect_matched((*e).buf.cast(), gobject::G_SIGNAL_MATCH_DATA, 0, 0, null_mut(), null_mut(), e.cast());
    remove_tag_everywhere(e, (*e).tag_visual);
    remove_tag_everywhere(e, (*e).tag_search);
    remove_tag_everywhere(e, (*e).tag_incsearch);
    for i in 0..128 {
        if !(*e).marks[i].is_null() {
            delete_mark(e, (*e).marks[i]);
        }
    }
    for i in 0..(*e).jumps.len() {
        delete_mark(e, (&(*e).jumps)[i]);
    }
    if !(*e).vis_anchor.is_null() {
        delete_mark(e, (*e).vis_anchor);
    }
    if !(*e).ins_start.is_null() {
        delete_mark(e, (*e).ins_start);
    }
    let buf = (*e).buf;
    drop(Box::from_raw(e));
    gobject::g_object_unref(buf.cast());
}

/// # Safety
/// `e` is an engine.
pub unsafe extern "C" fn vim_engine_options(e: E) -> *mut VimOptions {
    &mut (*e).opt
}

/// # Safety
/// `e` is an engine.
pub unsafe extern "C" fn vim_engine_mode(e: E) -> c_int {
    if (*e).mode == MODE_NORMAL && !(*e).pending.is_empty() && (*e).pending.iter().any(|&k| b"dcy<>=".iter().any(|&o| k == o as u32)) {
        return MODE_OPERATOR_PENDING;
    }
    (*e).mode
}

/// # Safety
/// `e` is an engine.
pub unsafe extern "C" fn vim_engine_mode_label(e: E) -> *const c_char {
    let s: &'static std::ffi::CStr = match (*e).mode {
        MODE_INSERT => {
            if (*e).ins_ctrl_o {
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
            if (*e).ins_ctrl_o {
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
    let mut raw = Vec::new();
    for &k in &(*e).pending {
        push_char(&mut raw, k);
    }
    strdup(&to_display(&raw))
}

/// # Safety
/// `e` is an engine.
pub unsafe extern "C" fn vim_engine_recording(e: E) -> u32 {
    (*e).rec_reg
}

/// # Safety
/// `e` is an engine; `iter` a GtkTextIter.
pub unsafe extern "C" fn vim_engine_get_cursor(e: E, iter: *mut gtk::GtkTextIter) {
    *iter = cursor(e).raw();
}

// ---------------------------------------------------------------------------
// Feeding keys
// ---------------------------------------------------------------------------

pub unsafe fn set_mode(e: E, mode: c_int) {
    if (*e).mode == mode {
        return;
    }
    (*e).mode = mode;
    state_changed(e);
}

/// A selection made with the mouse starts Visual mode
unsafe fn sync_mouse_selection(e: E) {
    let ins = cursor(e);
    if ins.off() != (*e).last_cursor_off {
        // Moved by a click or by the application: j / k start from here
        (*e).curswant = vcol(&ins, (*e).opt.tabstop);
        (*e).want_eol = false;
    }
    let bound = at_mark((*e).buf, gtk::gtk_text_buffer_get_selection_bound((*e).buf));
    if ins.same(&bound) {
        if (*e).mode == MODE_NORMAL {
            clamp_cursor(e);
        }
        return;
    }
    if (*e).mode != MODE_NORMAL && !is_visual((*e).mode) {
        return;
    }
    let mut cur = ins;
    if ins.cmp(&bound) > 0 {
        cur.back();
    }
    (*e).updating_visual = true;
    place_cursor(e, &bound);
    (*e).updating_visual = false;
    if !is_visual((*e).mode) {
        enter_visual(e, MODE_VISUAL);
    } else {
        move_mark(e, (*e).vis_anchor, &bound);
    }
    place_cursor(e, &cur);
    update_visual(e);
}

/// Common end of a key: undo step, cursor, highlight. resume_insert: a
/// Normal command ran, so a pending Ctrl-O goes back to Insert mode.
unsafe fn finish_key(e: E, resume_insert: bool) {
    if !is_insert((*e).mode) && (*e).mode != MODE_CMDLINE {
        end_change(e);
    }
    if (*e).mode == MODE_NORMAL && !(*e).ins_ctrl_o {
        clamp_cursor(e);
    }
    if resume_insert && (*e).ins_ctrl_o && (*e).mode == MODE_NORMAL {
        (*e).ins_ctrl_o = false;
        if (*e).want_eol {
            // <C-o>$ goes after the last character
            let mut it = cursor(e);
            line_end(&mut it);
            place_cursor(e, &it);
        }
        start_insert(e, b'i' as u32, 1, MODE_INSERT);
        (*e).dot_pending = Some(b"i".to_vec());
    }
    if (*e).buffer_dirty && (*e).hl_active && !is_insert((*e).mode) {
        (*e).buffer_dirty = false;
        highlight_search(e);
    }
    (*e).last_cursor_off = cursor(e).off();
    state_changed(e);
}

pub unsafe fn after_command(e: E) {
    finish_key(e, true);
}

/// Ask the host for the definition of the word under the cursor; the jump
/// list remembers where it started. FALSE when the host does not look up.
pub unsafe fn host_goto_definition(e: E, declaration: bool) -> bool {
    let Some(f) = (*e).host.goto_definition else { return false };
    let Some((ws, we)) = word_under_cursor(e) else { return false };
    let word = cstring(&ws.slice(&we));
    // The lookup is asynchronous: the cursor has not moved yet
    let handled = f((*e).hd, word.as_ptr(), declaration as Gboolean) != 0;
    if handled {
        push_jump(e);
    }
    handled
}

unsafe fn exec_command(e: E, cmd: &VimCmd) {
    begin_change(e);
    if is_visual((*e).mode) {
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
                    if cmd.op[0] != b'y' as u32 && !(*e).beeped {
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
pub unsafe fn run_motion_after_search(e: E, target: &It) {
    let cur = cursor(e);
    if !(*e).cl_has_op {
        let m = Motion { pos: *target, jump: true, ..Motion::new(target) };
        move_cursor(e, &m);
        return;
    }
    (*e).cl_has_op = false;
    let cmd = (*e).cl_op;
    let m = Motion { pos: *target, numbered: true, ..Motion::new(target) };
    push_jump(e);
    begin_change(e);
    let mut r = motion_range(e, &cmd, &m, &cur);
    apply_operator(e, &cmd, &mut r, true);
    if cmd.op[0] != b'y' as u32 {
        let mut extra = (*e).last_pat.as_ref().map(|z| z.b().to_vec()).unwrap_or_default();
        push_char(&mut extra, KEY_CR);
        start_recording_dot(e, &cmd, Some(&extra));
    }
    after_command(e);
}

unsafe fn feed_key(e: E, key: u32) -> bool {
    if (*e).mode == MODE_CMDLINE {
        if !(*e).cl_internal {
            return true;
        }
        match key {
            KEY_CR | KEY_NL => {
                let text = cstring(&(*e).cl_text);
                vim_engine_cmdline_submit(e, text.as_ptr());
            }
            KEY_ESC => vim_engine_cmdline_cancel(e),
            _ if key == ctrl(b'c') => vim_engine_cmdline_cancel(e),
            KEY_BS => {
                if (*e).cl_text.is_empty() {
                    vim_engine_cmdline_cancel(e);
                } else {
                    let last = find_prev_char(&(*e).cl_text, (*e).cl_text.len()).unwrap_or(0);
                    (*e).cl_text.truncate(last);
                }
            }
            _ => {
                if !is_special(key) {
                    push_char(&mut (*e).cl_text, key);
                } else if key == KEY_TAB {
                    (*e).cl_text.push(b'\t');
                }
            }
        }
        return true;
    }
    if is_insert((*e).mode) {
        let handled = insert_key(e, key);
        if !is_insert((*e).mode) {
            finish_key(e, false);
        }
        return handled;
    }
    sync_mouse_selection(e);
    if (*e).pending.is_empty() && (key == KEY_ESC || key == ctrl(b'c')) && !is_visual((*e).mode) {
        return true;
    }
    (*e).pending.push(key);
    let mut cmd = VimCmd::default();
    let st = parse(&(*e).pending, is_visual((*e).mode), (*e).rec_reg != 0, &mut cmd);
    if st == PARSE_INCOMPLETE {
        state_changed(e);
        return true;
    }
    let npending = (*e).pending.len();
    (*e).pending.clear();
    if st == PARSE_INVALID {
        state_changed(e);
        // A lone key Vim does not use (Ctrl+S...) goes to the application
        return !(npending == 1 && is_ctrl(key));
    }
    (*e).beeped = false;
    exec_command(e, &cmd);
    true
}

/// # Safety
/// `e` is an engine.
pub unsafe extern "C" fn vim_engine_feed(e: E, key: u32) -> Gboolean {
    let key = vim_key_normalize(key);
    if key == 0 {
        return 0;
    }
    let handled = feed_key(e, key);
    if (*e).rec_reg != 0 && (*e).replaying == 0 {
        if (*e).rec_started {
            (*e).rec_started = false;
        } else if handled {
            push_char(&mut (*e).rec, key);
        }
    }
    handled as Gboolean
}

pub unsafe fn feed_internal(e: E, keys: &[u8]) {
    (*e).replaying += 1;
    for k in chars(keys) {
        vim_engine_feed(e, k);
    }
    (*e).replaying -= 1;
}

/// # Safety
/// `e` is an engine; `keys` NULL or a C string.
pub unsafe extern "C" fn vim_engine_feed_keys(e: E, keys: *const c_char) {
    feed_internal(e, cstr(keys).unwrap_or_default());
}

/// # Safety
/// `e` is NULL or an engine.
pub unsafe extern "C" fn vim_engine_undoing(e: E) -> Gboolean {
    (!e.is_null() && (*e).undoing) as Gboolean
}

/// # Safety
/// `e` is NULL or an engine.
pub unsafe extern "C" fn vim_engine_cancel_pending(e: E) -> Gboolean {
    if e.is_null() || (*e).pending.is_empty() {
        return 0;
    }
    (*e).pending.clear();
    state_changed(e);
    1
}

/// # Safety
/// `e` is an engine.
pub unsafe extern "C" fn vim_engine_reset(e: E) {
    (*e).pending.clear();
    if (*e).mode == MODE_CMDLINE {
        vim_engine_cmdline_cancel(e);
    }
    if is_insert((*e).mode) {
        leave_insert(e, true);
    }
    if is_visual((*e).mode) {
        exit_visual(e);
    }
    (*e).ins_ctrl_o = false;
    end_change(e);
    set_mode(e, MODE_NORMAL);
    clamp_cursor(e);
    state_changed(e);
}

pub use super::vim_engine_ex::{vim_engine_cmdline_cancel, vim_engine_cmdline_submit};
