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

use super::vim_engine_motions::Motion;
pub use super::vim_engine_state::*;
use super::vim_error::VimError;
use super::vim_ex::join_search;
use super::vim_host::NoHost;
pub use super::vim_host::{ScrollCursor, VimHost, VimMode};
use super::vim_keys::{ctrl, is_ctrl, to_display, vim_key_normalize, KEY_BS, KEY_CR, KEY_ESC, KEY_NL};
use super::vim_parse::{parse, VimCmd};
use super::vim_shared::{Options, VimShared};
pub use super::vim_shared::{RegType, VimOptions};
pub use super::vim_text::Z;
use super::vim_text::{at_line, at_mark, at_offset, buf_slice, find_prev_char, get_char, next, push_char, It};
use crate::glib::until_nul;
use crate::theme::text_tags::{text_tag_create, TagVal};
use crate::vim::vim_parse::CmdKind;
use crate::vim::vim_parse::ParseState;
use crate::vim::vim_text::push_n;
use gtk4::glib::clone;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const VIM_MAXCOL: i32 = i32::MAX;

/// What fills a register
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RegOp {
    Yank,
    Delete,
}

/// One buffer change, for the engine's own undo list
pub struct UndoOp {
    pub insert: bool,
    pub offset: i32, // char offset
    pub chars: i32,  // length in chars
    pub text: Vec<u8>,
}

/// Changes of one Vim command (an Insert session is one step)
#[derive(Default)]
pub struct UndoStep {
    pub ops: Vec<UndoOp>,
    pub cursor: (i32, i32), // line and column before the first change
}

/// A match of :s and its replacement
pub struct SubEdit {
    pub start: i32, // char offsets before any replacement, [start, end)
    pub end: i32,
    pub line: i32, // of the range, from 0
    pub text: Vec<u8>,
}

/// A :s with the c flag, asking about each match
#[derive(Default)]
pub struct Confirm {
    pub edits: Vec<SubEdit>,
    pub at: usize,         // the match asked about
    pub delta: i32,        // chars added by the replacements done
    pub done: i32,         // replacements done
    pub lines: i32,        // lines they changed
    pub last_line: i32,    // line of the last one (-1: none)
    pub last: Option<i32>, // its offset
    pub next: Vec<u8>,     // the commands after "|", run once answered
}

/// A range of text an operator applies to
#[derive(Clone, Copy, Default)]
pub struct VimRange {
    pub start: i32, // char offsets, [start, end)
    pub end: i32,
    pub ty: RegType, // charwise, linewise (whole lines) or blockwise
    pub line1: i32,
    pub line2: i32, // lines (block and linewise)
    pub vcol1: i32,
    pub vcol2: i32,  // block columns, inclusive (vcol2 VIM_MAXCOL: to the line end)
    pub cursor: i32, // offset where the cursor goes (charwise and linewise)
}

pub struct VimEngine {
    handlers: RefCell<Vec<gtk4::glib::SignalHandlerId>>,
    pub buf: gtk4::TextBuffer, // held by the engine
    host: RefCell<Rc<dyn VimHost>>,
    pub opt: Options,
    pub held: RefCell<Vec<u32>>, // keys that may start a mapping
    pub nomap: Cell<i32>,        // > 0: keys are not mapped (., :normal)
    pub sourcing: Cell<bool>,    // running a vimrc: errors go to source_error
    pub source_error: RefCell<Option<Vec<u8>>>,
    pub id: u32,               // its number among the engines
    pub shared: Rc<VimShared>, // registers, macros, searches... of all the files
    pub mode: Cell<VimMode>,

    pub pending: RefCell<Vec<u32>>, // keys of the command being typed

    // Command line
    pub cl_prompt: Cell<u32>,          // ':' '/' '?' (0: closed)
    pub cl_internal: Cell<bool>,       // typed through feed() (replay)
    pub cl_text: RefCell<Vec<u8>>,     // internal command line text
    pub cl_left: Cell<i32>,            // its cursor, in characters from the end
    pub cl_return_mode: Cell<VimMode>, // mode under the command line
    pub cl_has_op: Cell<bool>,         // operator waiting for a / ? motion
    pub cl_op: Cell<VimCmd>,
    pub cl_filter: Cell<Option<VimCmd>>, // the ! operator that opened it
    pub cl_count: Cell<i32>,             // [count]/ (0: none)
    pub cl_origin: Cell<i32>,            // cursor offset when the command line opened
    pub hist_pos: Cell<i32>,
    pub cl_prefill: RefCell<Option<Vec<u8>>>, // text the command line opened with ('<,'>)
    pub global_depth: Cell<i32>,              // :global running

    // Visual mode
    pub vis_anchor: RefCell<Option<gtk4::TextMark>>,
    pub vis_eol: Cell<bool>, // $ in Visual block mode
    pub last_vis_mode: Cell<VimMode>,
    pub last_vis_eol: Cell<bool>,
    pub last_vis_cursor_off: Cell<i32>, // offsets for gv (marks '< '> hold the range)
    pub last_vis_anchor_off: Cell<i32>,

    // Column memory for j / k
    pub curswant: Cell<i32>,
    pub want_eol: Cell<bool>,
    pub last_cursor_off: Cell<i32>, // cursor after the last command (-1: unknown)

    // Undo grouping and Insert session
    pub change_open: Cell<bool>,
    pub ins_keys: RefCell<Vec<u8>>, // what was typed in this Insert session
    pub ins_count: Cell<i32>,
    pub ins_kind: Cell<u32>,
    pub ins_start: RefCell<Option<gtk4::TextMark>>,
    pub ins_ctrl_o: Cell<bool>,          // Ctrl-O: back to Insert after one command
    pub ins_ctrl_r: Cell<bool>,          // Ctrl-R: next key names a register
    pub ins_ctrl_x: Cell<bool>,          // Ctrl-X: next key names a completion
    pub ins_ctrl_v: Cell<bool>,          // Ctrl-V: next key is inserted literally
    pub ins_indented: Cell<bool>,        // the line holds only the indent put by autoindent
    pub ins_repeating: Cell<bool>,       // replaying the session for a count
    pub replace_stack: RefCell<Vec<u8>>, // Replace mode: characters overwritten (0x1: appended)
    // Keyword completion (Ctrl-N / Ctrl-P)
    pub compl_words: RefCell<Option<Vec<Vec<u8>>>>,
    pub compl_index: Cell<i32>,
    pub compl_prefix: RefCell<Option<Vec<u8>>>,
    pub compl_start: Cell<i32>, // offset where the completed word starts

    // Block insert (Visual block I / A / c)
    pub blk_active: Cell<bool>,
    pub blk_first: Cell<i32>,
    pub blk_last: Cell<i32>,
    pub blk_vcol: Cell<i32>,
    pub blk_left: Cell<i32>, // column the cursor goes back to (-1: it stays)
    pub blk_append: Cell<bool>,
    pub blk_eol: Cell<bool>,

    pub dot_pending: RefCell<Option<Vec<u8>>>, // command that entered Insert mode, waiting for Esc
    pub dot_pending_visual: Cell<bool>,
    pub replaying: Cell<i32>, // > 0 while keys are replayed

    // Marks, jumps
    pub marks: RefCell<Vec<Option<gtk4::TextMark>>>,
    pub jumps: RefCell<Vec<gtk4::TextMark>>,
    pub jump_pos: Cell<i32>,
    pub changes: RefCell<Vec<gtk4::TextMark>>, // the places changed (g;)
    pub change_pos: Cell<i32>,

    // Search
    pub hl_active: Cell<bool>,             // hlsearch shown (until :noh)
    pub buffer_dirty: Cell<bool>,          // buffer changed since the highlight
    pub changed: Cell<Option<(i32, i32)>>, // between these offsets
    pub highlight_all: Cell<bool>,         // to do again in the whole text
    pub confirm: RefCell<Option<Confirm>>, // :s///c waiting for an answer
    pub confirm_stale: Cell<bool>,         // the text changed under it

    // Macros
    pub macro_depth: Cell<i32>,

    pub tag_visual: gtk4::TextTag,
    pub tag_search: gtk4::TextTag,
    pub tag_incsearch: gtk4::TextTag,
    pub self_edit: Cell<i32>,               // > 0: changes made by the engine are not recorded
    pub undo_steps: RefCell<Vec<UndoStep>>, // steps [0, undo_pos) are applied
    pub undo_pos: Cell<i32>,
    pub undo_cur: RefCell<Option<UndoStep>>, // step being recorded
    pub undoing: Cell<bool>,                 // applying undo / redo: not recorded
    pub ext_action: Cell<bool>,              // a user action of someone else (Org command, paste) is open
    pub saved_pos: Cell<i32>,                // undo_pos when the buffer was saved (-1: none)
    pub beeped: Cell<bool>,                  // the last command failed (stops a running macro)
    pub updating_visual: Cell<bool>,         // re-entrancy guard of the Visual highlight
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

impl VimMode {
    pub fn is_insert(self) -> bool {
        self == VimMode::Insert || self == VimMode::Replace
    }

    pub fn is_visual(self) -> bool {
        self == VimMode::Visual || self == VimMode::VisualLine || self == VimMode::VisualBlock
    }
}

impl VimCmd {
    pub fn count1(&self) -> i32 {
        if self.count > 0 {
            self.count
        } else {
            1
        }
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

impl VimEngine {
    pub fn iter_at(&self, offset: i32) -> It {
        at_offset(&self.buf, offset)
    }

    pub fn iter_line(&self, line: i32) -> It {
        at_line(&self.buf, line)
    }

    pub fn place_cursor(&self, it: &It) {
        self.buf.place_cursor(&it.0);
    }

    pub fn move_mark(&self, mark: &gtk4::TextMark, it: &It) {
        self.buf.move_mark(mark, &it.0);
    }

    pub fn create_mark(&self, it: &It) -> gtk4::TextMark {
        self.buf.create_mark(None, &it.0, true)
    }

    pub fn delete_mark(&self, mark: &gtk4::TextMark) {
        self.buf.delete_mark(mark);
    }

    /// The iterator at a mark of the engine's buffer
    pub fn mark_iter(&self, mark: &gtk4::TextMark) -> It {
        at_mark(&self.buf, mark)
    }

    /// Move a mark held in a field to it (created the first time)
    pub fn set_field_mark(&self, field: &RefCell<Option<gtk4::TextMark>>, it: &It) {
        let old = field.borrow().clone();
        match old {
            Some(m) => self.move_mark(&m, it),
            None => {
                let m = self.create_mark(it);
                *field.borrow_mut() = Some(m);
            }
        }
    }

    /// The iterator at a mark held in a field (the cursor when it has none)
    pub fn field_mark_iter(&self, field: &RefCell<Option<gtk4::TextMark>>) -> It {
        self.opt_mark_iter(field).unwrap_or_else(|| self.cursor())
    }

    /// The iterator at a mark held in a field (None: no mark)
    pub fn opt_mark_iter(&self, mark: &RefCell<Option<gtk4::TextMark>>) -> Option<It> {
        let m = mark.borrow().clone();
        m.map(|m| at_mark(&self.buf, &m))
    }

    pub fn char_count(&self) -> i32 {
        self.buf.char_count()
    }

    pub fn bounds(&self) -> (It, It) {
        let (s, t) = self.buf.bounds();
        (It(s), It(t))
    }

    pub fn remove_tag_everywhere(&self, tag: &gtk4::TextTag) {
        let (s, t) = self.bounds();
        self.buf.remove_tag(tag, &s.0, &t.0);
    }

    pub fn begin_user_action(&self) {
        self.buf.begin_user_action();
    }

    pub fn end_user_action(&self) {
        self.buf.end_user_action();
    }

    pub fn modified(&self) -> bool {
        self.buf.is_modified()
    }

    /// The host (a clone: it may replace itself while it runs)
    pub fn host(&self) -> Rc<dyn VimHost> {
        self.host.borrow().clone()
    }

    /// The host's file name ("%" register, Ctrl-G), None when it has none
    pub fn host_file_name(&self) -> Option<Vec<u8>> {
        self.host().file_name()
    }

    /// The host's visible lines: (known, first, last) with the given defaults
    pub fn host_visible_lines(&self, first: i32, last: i32) -> (bool, i32, i32) {
        match self.host().visible_lines() {
            Some((f, l)) => (true, f, l),
            None => (false, first, last),
        }
    }

    /// 'scrolloff', at most half of the lines on screen, first to last
    pub fn scroll_margin(&self, first: i32, last: i32) -> i32 {
        self.opt.get().scrolloff.clamp(0, ((last - first) / 2).max(0))
    }
}

/// host.ex_command(name, bang, args, error): None when the host has none;
/// Some((handled, error message))
pub fn host_ex(
    e: &VimEngine,
    name: &[u8],
    bang: bool,
    args: &[u8],
    want_err: bool,
) -> Option<(bool, Option<VimError>)> {
    e.host().ex_command(until_nul(name), bang, until_nul(args), want_err)
}

impl VimEngine {
    pub fn state_changed(&self) {
        self.host().state_changed();
    }

    /// A message in the command line area (error: the command failed)
    pub fn message(&self, error: bool, text: &[u8]) {
        if error {
            self.beeped.set(true);
        }
        if self.sourcing.get() {
            if error {
                self.source_error.borrow_mut().get_or_insert_with(|| text.to_vec());
            }
            return;
        }
        self.host().message(until_nul(text), error);
    }

    pub fn beep(&self) {
        self.beeped.set(true);
    }

    /// The error of a host command (empty: the host showed it)
    pub fn host_error(&self, err: &[u8]) {
        if err.is_empty() {
            self.beep();
        } else {
            self.message(true, err);
        }
    }

    /// The engine's buffer, borrowed as a gtk4-rs object
    pub fn gbuf(&self) -> &gtk4::TextBuffer {
        &self.buf
    }

    pub fn cursor(&self) -> It {
        It(self.buf.iter_at_mark(&self.buf.get_insert()))
    }

    pub fn cursor_line(&self) -> i32 {
        self.cursor().line()
    }

    pub fn last_line(&self) -> i32 {
        self.buf.line_count() - 1
    }

    pub fn set_cursor(&self, it: &It) {
        self.place_cursor(it);
        if self.mode.get().is_visual() {
            self.update_visual();
        }
    }

    pub fn remember_column(&self) {
        let it = self.cursor();
        self.curswant.set(it.vcol(self.opt.get().tabstop));
        self.want_eol.set(false);
    }

    pub fn set_cursor_line(&self, mut line: i32, nonblank: bool) {
        if line < 0 {
            line = 0;
        }
        if line > self.last_line() {
            line = self.last_line();
        }
        let mut it = self.iter_line(line);
        if nonblank {
            it.first_nonblank();
        }
        if !self.mode.get().is_insert() {
            it.clamp_normal();
        }
        self.set_cursor(&it);
        self.remember_column();
    }

    pub fn clamp_cursor(&self) {
        let it = self.cursor();
        let mut c = it;
        c.clamp_normal();
        if !c.same(&it) {
            self.place_cursor(&c);
        }
    }

    pub fn line_text(&self, line: i32) -> Vec<u8> {
        let s = self.iter_line(line);
        let mut t = s;
        t.line_end();
        buf_slice(&self.buf, &s, &t)
    }

    pub fn slice(&self, a: i32, b: i32) -> Vec<u8> {
        let s = self.iter_at(a);
        let t = self.iter_at(b);
        buf_slice(&self.buf, &s, &t)
    }

    /// Insert text at `at` (moved after it), not recorded as typed
    pub fn insert_text(&self, at: &mut It, text: &[u8]) {
        let text = until_nul(text);
        if text.is_empty() {
            return;
        }
        // GTK takes valid UTF-8 only (it refuses the rest)
        let Ok(text) = std::str::from_utf8(text) else { return };
        self.self_edit.set(self.self_edit.get() + 1);
        self.buf.insert(&mut at.0, text);
        self.self_edit.set(self.self_edit.get() - 1);
    }

    /// Delete [s, t) (both left at the deletion point)
    pub fn delete(&self, s: &mut It, t: &mut It) {
        if s.same(t) {
            return;
        }
        self.self_edit.set(self.self_edit.get() + 1);
        self.buf.delete(&mut s.0, &mut t.0);
        self.self_edit.set(self.self_edit.get() - 1);
    }

    pub fn insert_at_cursor(&self, text: &[u8]) {
        let mut it = self.cursor();
        self.insert_text(&mut it, text);
        self.place_cursor(&it);
    }

    fn make_indent(&self, mut width: i32) -> Vec<u8> {
        let mut s = Vec::new();
        if width < 0 {
            width = 0;
        }
        if !self.opt.get().expandtab && self.opt.get().tabstop > 0 {
            push_n(&mut s, b'\t', width / self.opt.get().tabstop);
            width %= self.opt.get().tabstop;
        }
        push_n(&mut s, b' ', width);
        s
    }

    /// Leading white space of a line as text
    pub fn line_indent_text(&self, line: i32) -> Vec<u8> {
        let s = self.iter_line(line);
        let mut t = s;
        t.first_nonblank();
        buf_slice(&self.buf, &s, &t)
    }

    pub fn set_line_indent(&self, line: i32, width: i32) {
        let mut s = self.iter_line(line);
        let mut t = s;
        t.first_nonblank();
        let old = buf_slice(&self.buf, &s, &t);
        let ind = self.make_indent(width);
        if old != ind {
            self.delete(&mut s, &mut t);
            self.insert_text(&mut s, &ind);
        }
    }
}

// ---------------------------------------------------------------------------
// Lifecycle
// ---------------------------------------------------------------------------

fn ensure_tag(buf: &gtk4::TextBuffer, name: &str, bg: &'static str) -> gtk4::TextTag {
    // bg: a palette role ("@editor_selection"), followed on theme changes
    let tag = text_tag_create(buf, Some(name), true, &[("background", TagVal::S(bg))]);
    tag.set_priority(buf.tag_table().size() - 1);
    tag
}

impl VimEngine {
    /// A new engine on buf, asking host (None: nothing is asked)
    pub fn new(buf: &gtk4::TextBuffer, host: Option<Rc<dyn VimHost>>) -> Rc<VimEngine> {
        VimEngine::with_shared(buf, host, VimShared::new())
    }

    /// Follow the changes of the buffer
    fn connect_buffer(self: &Rc<Self>) {
        let buf = &self.buf;
        let w = Rc::downgrade(self);
        let ids = vec![
            buf.connect_insert_text(clone!(
                #[strong]
                w,
                move |_, loc, text| {
                    if let Some(e) = w.upgrade() {
                        e.on_insert_text(&It(*loc), text.as_bytes());
                    }
                }
            )),
            buf.connect_delete_range(clone!(
                #[strong]
                w,
                move |_, s, t| {
                    if let Some(e) = w.upgrade() {
                        e.on_delete_range(&It(*s), &It(*t));
                    }
                }
            )),
            buf.connect_mark_set(clone!(
                #[strong]
                w,
                move |b, _, mark| {
                    if let Some(e) = w.upgrade() {
                        e.on_mark_set(b, mark);
                    }
                }
            )),
            buf.connect_modified_changed(clone!(
                #[strong]
                w,
                move |b| {
                    if let Some(e) = w.upgrade() {
                        e.on_modified_changed(b);
                    }
                }
            )),
            buf.connect_begin_user_action(clone!(
                #[strong]
                w,
                move |_| {
                    if let Some(e) = w.upgrade() {
                        e.on_begin_user_action();
                    }
                }
            )),
            buf.connect_end_user_action(clone!(
                #[strong]
                w,
                move |_| {
                    if let Some(e) = w.upgrade() {
                        e.on_end_user_action();
                    }
                }
            )),
        ];
        *self.handlers.borrow_mut() = ids;
    }

    /// The same, with the registers... of other engines
    pub fn with_shared(buf: &gtk4::TextBuffer, host: Option<Rc<dyn VimHost>>, shared: Rc<VimShared>) -> Rc<VimEngine> {
        let host = host.unwrap_or_else(|| Rc::new(NoHost));
        let e = Rc::new(VimEngine {
            handlers: RefCell::new(Vec::new()),
            tag_visual: ensure_tag(buf, "vim-visual", "@editor_selection"),
            tag_search: ensure_tag(buf, "vim-search", "@editor_match"),
            tag_incsearch: ensure_tag(buf, "vim-incsearch", "@editor_match_current"),
            buf: buf.clone(),
            id: shared.new_id(),
            opt: Options::new(&shared),
            shared,
            held: RefCell::new(Vec::new()),
            nomap: Cell::new(0),
            sourcing: Cell::new(false),
            source_error: RefCell::new(None),
            host: RefCell::new(host),
            mode: Cell::new(VimMode::Normal),
            pending: RefCell::new(Vec::new()),
            cl_prompt: Cell::new(0),
            cl_internal: Cell::new(false),
            cl_text: RefCell::new(Vec::new()),
            cl_left: Cell::new(0),
            cl_return_mode: Cell::new(VimMode::Normal),
            cl_has_op: Cell::new(false),
            cl_op: Cell::new(VimCmd::default()),
            cl_filter: Cell::new(None),
            cl_count: Cell::new(0),
            cl_origin: Cell::new(0),
            hist_pos: Cell::new(0),
            cl_prefill: RefCell::new(None),
            global_depth: Cell::new(0),
            vis_anchor: RefCell::new(None),
            vis_eol: Cell::new(false),
            last_vis_mode: Cell::new(VimMode::Normal),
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
            ins_ctrl_x: Cell::new(false),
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
        e.connect_buffer();
        e.saved_pos.set(if e.modified() { -1 } else { 0 });
        let mut it = e.cursor();
        it.clamp_normal();
        e.place_cursor(&it);
        e
    }

    /// Ask another host from now on
    pub fn set_host(&self, host: Rc<dyn VimHost>) {
        *self.host.borrow_mut() = host;
    }

    /// Stop following the buffer and remove the engine's marks and tags
    fn close(&self) {
        let e = self;
        e.end_change();
        for id in e.handlers.take() {
            e.buf.disconnect(id);
        }
        e.remove_tag_everywhere(&e.tag_visual);
        e.remove_tag_everywhere(&e.tag_search);
        e.remove_tag_everywhere(&e.tag_incsearch);
        e.close_file_marks();
        let marks: Vec<gtk4::TextMark> = e.marks.take().into_iter().flatten().collect();
        for m in marks.iter().chain(e.jumps.take().iter()).chain(e.changes.take().iter()) {
            e.delete_mark(m);
        }
        if let Some(m) = e.vis_anchor.take() {
            e.delete_mark(&m);
        }
        if let Some(m) = e.ins_start.take() {
            e.delete_mark(&m);
        }
    }
}

impl Drop for VimEngine {
    fn drop(&mut self) {
        self.close(); // the buffer stays: the engine only held a reference
    }
}

impl VimEngine {
    /// The mode (Operator-pending while an operator waits for its motion)
    pub fn mode(&self) -> VimMode {
        if self.mode.get() == VimMode::Normal
            && !self.pending.borrow().is_empty()
            && self.pending.borrow().iter().any(|&k| b"dcy<>=!".iter().any(|&o| k == o as u32))
        {
            return VimMode::OperatorPending;
        }
        self.mode.get()
    }

    /// The mode as the status line shows it
    pub fn mode_label(&self) -> &'static str {
        match self.mode.get() {
            VimMode::Insert => {
                if self.ins_ctrl_o.get() {
                    "-- (insert) --"
                } else {
                    "-- INSERT --"
                }
            }
            VimMode::Replace => "-- REPLACE --",
            VimMode::Visual => "-- VISUAL --",
            VimMode::VisualLine => "-- VISUAL LINE --",
            VimMode::VisualBlock => "-- VISUAL BLOCK --",
            VimMode::Cmdline => "COMMAND",
            _ => {
                if self.ins_ctrl_o.get() {
                    "-- (insert) --"
                } else {
                    "NORMAL"
                }
            }
        }
    }

    /// The keys of the command being typed, as shown (Vim's showcmd)
    pub fn pending_keys(&self) -> Vec<u8> {
        let mut raw = Vec::new();
        for &k in self.pending.borrow().iter().chain(self.held.borrow().iter()) {
            push_char(&mut raw, k);
        }
        to_display(&raw)
    }
}

// ---------------------------------------------------------------------------
// Feeding keys
// ---------------------------------------------------------------------------

impl VimEngine {
    pub fn set_mode(&self, mode: VimMode) {
        if self.mode.get() == mode {
            return;
        }
        self.mode.set(mode);
        self.state_changed();
    }

    /// A selection made with the mouse starts Visual mode
    fn sync_mouse_selection(&self) {
        let ins = self.cursor();
        if ins.off() != self.last_cursor_off.get() {
            // Moved by a click or by the application: j / k start from here
            self.curswant.set(ins.vcol(self.opt.get().tabstop));
            self.want_eol.set(false);
        }
        let bound = at_mark(&self.buf, &self.buf.selection_bound());
        if ins.same(&bound) {
            if self.mode.get() == VimMode::Normal {
                self.clamp_cursor();
            }
            return;
        }
        if self.mode.get() != VimMode::Normal && !self.mode.get().is_visual() {
            return;
        }
        let mut cur = ins;
        if ins > bound {
            cur.back();
        }
        self.updating_visual.set(true);
        self.place_cursor(&bound);
        self.updating_visual.set(false);
        if !self.mode.get().is_visual() {
            self.enter_visual(VimMode::Visual);
        } else {
            self.set_field_mark(&self.vis_anchor, &bound);
        }
        self.place_cursor(&cur);
        self.update_visual();
    }

    /// Common end of a key: undo step, cursor, highlight. resume_insert: a
    /// Normal command ran, so a pending Ctrl-O goes back to Insert mode.
    fn finish_key(&self, resume_insert: bool) {
        if !self.mode.get().is_insert() && self.mode.get() != VimMode::Cmdline && !self.confirm_pending() {
            self.end_change();
        }
        if self.mode.get() == VimMode::Normal && !self.ins_ctrl_o.get() {
            self.clamp_cursor();
        }
        if resume_insert && self.ins_ctrl_o.get() && self.mode.get() == VimMode::Normal {
            self.ins_ctrl_o.set(false);
            if self.want_eol.get() {
                // <C-o>$ goes after the last character
                let mut it = self.cursor();
                it.line_end();
                self.place_cursor(&it);
            }
            self.start_insert(b'i' as u32, 1, VimMode::Insert);
            *self.dot_pending.borrow_mut() = Some(b"i".to_vec());
        }
        self.refresh_highlight();
        self.last_cursor_off.set(self.cursor().off());
        self.state_changed();
    }

    /// The matches highlighted follow the changes, once the macro is done
    pub fn refresh_highlight(&self) {
        if self.replaying.get() > 0 || self.mode.get().is_insert() {
            return;
        }
        if self.highlight_all.get() {
            self.highlight_search();
        } else if self.buffer_dirty.get() && self.hl_active.get() {
            self.highlight_changes();
        }
    }

    pub fn after_command(&self) {
        self.finish_key(true);
    }

    /// Ask the host for the definition of the word under the cursor; the jump
    /// list remembers where it started. false when the host does not look up.
    pub fn host_goto_definition(&self, declaration: bool) -> bool {
        let Some((ws, we)) = self.word_under_cursor() else { return false };
        let word = ws.slice(&we);
        // The lookup is asynchronous: the cursor has not moved yet
        let handled = self.host().goto_definition(until_nul(&word), declaration);
        if handled {
            self.push_jump();
        }
        handled
    }
}

impl VimCmd {
    /// Operators . does not repeat: y, and ! before its command is typed
    fn keeps_dot(&self) -> bool {
        self.op[0] == b'y' as u32 || self.op[0] == b'!' as u32
    }
}

impl VimEngine {
    fn exec_command(&self, cmd: &VimCmd) {
        self.begin_change();
        if self.mode.get().is_visual() {
            self.exec_visual(cmd);
        } else {
            match cmd.kind {
                CmdKind::Motion => 'motion: {
                    if cmd.key[0] == b'/' as u32 || cmd.key[0] == b'?' as u32 {
                        self.open_cmdline_for(cmd.key[0], cmd.count, None);
                        break 'motion;
                    }
                    // gd / gD in a code file: the host's definition lookup
                    if cmd.key[0] == b'g' as u32
                        && (cmd.key[1] == b'd' as u32 || cmd.key[1] == b'D' as u32)
                        && self.host_goto_definition(cmd.key[1] == b'D' as u32)
                    {
                        break 'motion;
                    }
                    // 'A in another file: the host shows it
                    if cmd.key[0] == b'\'' as u32 || cmd.key[0] == b'`' as u32 {
                        let here = self.get_mark(cmd.arg).is_some();
                        if let Some(m) = self.shared.file_mark_elsewhere(self.id, cmd.arg).filter(|_| !here) {
                            self.push_jump();
                            let index = if cmd.key[0] == b'`' as u32 { m.index } else { 0 };
                            if !self.host().jump_file(&m.path, m.line, index) {
                                self.message(true, b"E20: Mark not set");
                            }
                            break 'motion;
                        }
                    }
                    let cur = self.cursor();
                    match self.do_motion(cmd, false, &cur) {
                        Some(m) => self.move_cursor(&m),
                        None => self.beep(),
                    }
                }
                CmdKind::Operator => {
                    if cmd.key[0] == b'/' as u32 || cmd.key[0] == b'?' as u32 {
                        self.open_cmdline_for(cmd.key[0], cmd.count, Some(cmd));
                    } else {
                        self.exec_operator(cmd);
                        if !cmd.keeps_dot() && !self.beeped.get() {
                            self.start_recording_dot(cmd, None);
                        }
                    }
                }
                CmdKind::OperatorLines => {
                    if self.exec_operator_lines(cmd) && !cmd.keeps_dot() {
                        self.start_recording_dot(cmd, None);
                    }
                }
                CmdKind::Simple => self.exec_simple(cmd),
                _ => {}
            }
        }
        self.after_command();
    }

    /// After a / or ? typed for an operator: apply it up to the match
    pub fn run_motion_after_search(&self, target: &It) {
        let cur = self.cursor();
        if !self.cl_has_op.get() {
            let m = Motion { pos: *target, jump: true, ..Motion::new(target) };
            self.move_cursor(&m);
            return;
        }
        self.cl_has_op.set(false);
        let cmd = self.cl_op.get();
        let offset = self.shared.last_offset.get();
        let m = Motion {
            pos: *target,
            numbered: true,
            linewise: offset.line,
            inclusive: offset.end,
            ..Motion::new(target)
        };
        self.push_jump();
        self.begin_change();
        let mut r = self.motion_range(&cmd, &m, &cur);
        self.apply_operator(&cmd, &mut r, true);
        if cmd.op[0] != b'y' as u32 {
            let pat = self.shared.last_pat.borrow().as_ref().map(|z| z.b().to_vec()).unwrap_or_default();
            let mut extra = join_search(&pat, offset, cmd.key[0] as u8);
            push_char(&mut extra, KEY_CR);
            self.start_recording_dot(&cmd, Some(&extra));
        }
        self.after_command();
    }

    /// A :s with the c flag waits for an answer
    pub fn confirm_pending(&self) -> bool {
        self.confirm.borrow().is_some()
    }

    fn feed_key(&self, key: u32) -> bool {
        if self.confirm_pending() {
            if !self.confirm_stale.get() {
                return self.confirm_key(key);
            }
            self.confirm_end(); // its matches moved: the key is a plain one
        }
        if self.mode.get() == VimMode::Cmdline {
            if !self.cl_internal.get() {
                return true;
            }
            match key {
                KEY_CR | KEY_NL => {
                    let text = self.cl_text.borrow().clone();
                    self.cmdline_submit(&text);
                }
                KEY_ESC => self.cmdline_cancel(),
                _ if key == ctrl(b'c') => self.cmdline_cancel(),
                KEY_BS => {
                    if self.cl_text.borrow().is_empty() {
                        self.cmdline_cancel();
                    } else {
                        let last = find_prev_char(&self.cl_text.borrow(), self.cl_text.borrow().len()).unwrap_or(0);
                        self.cl_text.borrow_mut().truncate(last);
                    }
                }
                _ => {
                    self.cmdline_key(key);
                }
            }
            return true;
        }
        if self.mode.get().is_insert() {
            let handled = self.insert_key(key);
            if !self.mode.get().is_insert() {
                self.finish_key(false);
            }
            return handled;
        }
        self.sync_mouse_selection();
        if self.pending.borrow().is_empty() && (key == KEY_ESC || key == ctrl(b'c')) && !self.mode.get().is_visual() {
            return true;
        }
        self.pending.borrow_mut().push(key);
        let mut cmd = VimCmd::default();
        let st = parse(&self.pending.borrow(), self.mode.get().is_visual(), self.shared.rec_reg.get() != 0, &mut cmd);
        if st == ParseState::Incomplete {
            self.state_changed();
            return true;
        }
        let keys = self.pending.take();
        let npending = keys.len();
        if st == ParseState::Invalid {
            self.state_changed();
            // A lone key Vim does not use (Ctrl+S...) goes to the application
            return !(npending == 1 && is_ctrl(key));
        }
        self.beeped.set(false);
        if cmd.kind == CmdKind::Surround {
            self.begin_change();
            self.exec_surround(&cmd, &keys);
            self.after_command();
            return true;
        }
        self.exec_command(&cmd);
        true
    }

    /// Feed one key (a gunichar or a VIM_KEY_*); false: the text view handles it
    pub fn feed(&self, key: u32) -> bool {
        let key = vim_key_normalize(key);
        if key == 0 {
            return false;
        }
        self.map_key(key) || self.feed_plain(key)
    }

    /// A key, not mapped
    pub fn feed_plain(&self, key: u32) -> bool {
        let handled = self.feed_key(key);
        if self.shared.rec_reg.get() != 0 && self.replaying.get() == 0 {
            if self.shared.rec_started.get() {
                self.shared.rec_started.set(false);
            } else if handled {
                self.push_key(key);
            }
        }
        handled
    }

    /// Record a key of the macro
    pub fn push_key(&self, key: u32) {
        push_char(&mut self.shared.rec.borrow_mut(), key);
    }

    pub fn feed_internal(&self, keys: &[u8]) {
        self.nomap.set(self.nomap.get() + 1);
        self.replaying.set(self.replaying.get() + 1);
        for k in chars(keys) {
            self.feed(k);
        }
        self.nomap.set(self.nomap.get() - 1);
        self.replaying.set(self.replaying.get() - 1);
    }

    /// Drop the keys of a command being typed; false: there were none
    pub fn cancel_pending(&self) -> bool {
        if self.confirm_pending() {
            self.confirm_end();
            return true;
        }
        if self.drop_held() {
            return true;
        }
        if self.pending.borrow().is_empty() {
            return false;
        }
        self.pending.borrow_mut().clear();
        self.state_changed();
        true
    }

    /// Back to Normal mode, nothing pending
    pub fn reset(&self) {
        self.confirm_end();
        self.drop_held();
        self.pending.borrow_mut().clear();
        if self.mode.get() == VimMode::Cmdline {
            self.cmdline_cancel();
        }
        if self.mode.get().is_insert() {
            self.leave_insert(true);
        }
        if self.mode.get().is_visual() {
            self.exit_visual();
        }
        self.ins_ctrl_o.set(false);
        self.end_change();
        self.set_mode(VimMode::Normal);
        self.clamp_cursor();
        self.state_changed();
    }
}
