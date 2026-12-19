//! Expand / shrink the selection of an editor tab (editor/editor_expand.rs,
//! docs/code-nav.md, "Expanding the selection"): to the next syntax node
//! around it, as a ready language server gives them
//! (textDocument/selectionRange), else word, string, brackets, line, whole
//! text (selection_ranges). Shrinking goes back through the selections
//! expanded from; an edit or another selection starts afresh. Notepad
//! Shift+Alt+Right / Left, Emacs C-= / C--, Vim an / in.

use crate::code::code_intel::{code_intel_byte_index, code_intel_request_with, code_intel_server_column,
                              CODE_INTEL_READY};
use crate::editor::editor_modes::editor_mode_message;
use crate::code::code_symbol::code_lang_from_name;
use crate::code::lsp_selection::{lsp_selection_params, lsp_selection_parse};
use crate::code::selection_ranges::{selection_ranges_compute, SelectionRange};
use crate::core::app_types::{AppData, EditorTab};
use crate::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use crate::editor::editor_modes_private::mode_state;
use crate::gettext::tr_static;
use crate::glib::{cstr, Gboolean, FALSE, TRUE};
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::vim::vim_engine::{vim_engine_feed, vim_engine_get_cursor, VimEngine};
use crate::vim::vim_engine_visual::{vim_engine_select, vim_engine_visual_range};
use gtk4::gdk::ffi as gdk;
use gtk4::glib;
use gtk4::glib::translate::{FromGlibPtrNone, ToGlibPtr, ToGlibPtrMut};
use gtk4::prelude::*;
use gtk4::{TextBuffer, TextView};
use std::cell::RefCell;
use std::ffi::{c_int, c_uint};
use std::ptr::null_mut;

const EXPAND_KEY: &str = "editor-expand";
use crate::vim::vim_keys::VIM_KEY_ESC;

#[derive(Clone, Copy, PartialEq)]
struct Span {
    start: c_int,
    end: c_int, // character offsets, end excluded
}

const NO_SPAN: Span = Span { start: -1, end: -1 };

/// The state of a view (its data EXPAND_KEY); borrowed only between calls
/// out of the module
struct Expand {
    tab: *mut EditorTab,
    buffer: glib::WeakRef<TextBuffer>,
    ranges: Option<Vec<Span>>, // around the place asked, smallest first
    history: Vec<Span>,        // selected before each growth
    applied: Span,             // the selection set last (NO_SPAN: none)
    pending: c_int,            // growths waiting for the server
    serial: c_uint,            // of the latest server lookup
    changed_id: Option<glib::SignalHandlerId>,
}

type X = RefCell<Expand>;

impl Drop for Expand {
    fn drop(&mut self) {
        if let (Some(id), Some(buffer)) = (self.changed_id.take(), self.buffer.upgrade()) {
            buffer.disconnect(id);
        }
    }
}

fn reset(x: &mut Expand) {
    x.ranges = None;
    x.history.clear();
    x.applied = NO_SPAN;
    x.pending = 0;
    x.serial = x.serial.wrapping_add(1);
}

/// What the module needs of a tab
#[derive(Clone)]
struct Tab {
    tab: *mut EditorTab,
    view: TextView,
    buffer: TextBuffer,
}

/// The view and buffer of tab (None: no tab, view or buffer)
///
/// # Safety
/// `tab` is NULL or an editor tab.
unsafe fn tab_of(tab: *mut EditorTab) -> Option<Tab> {
    if tab.is_null() || (*tab).view.is_null() || (*tab).buffer.is_null() {
        return None;
    }
    let view = gtk4::Widget::from_glib_none((*tab).view).downcast().ok()?;
    Some(Tab { tab, view, buffer: TextBuffer::from_glib_none((*tab).buffer) })
}

fn expand_of(t: &Tab, create: bool) -> Option<std::rc::Rc<X>> {
    let x = rust_data::<_, X>(&t.view, EXPAND_KEY);
    if x.is_some() || !create {
        return x;
    }
    let x = std::rc::Rc::new(RefCell::new(Expand {
        tab: t.tab,
        buffer: t.buffer.downgrade(),
        ranges: None,
        history: Vec::new(),
        applied: NO_SPAN,
        pending: 0,
        serial: 0,
        changed_id: None,
    }));
    let weak = std::rc::Rc::downgrade(&x);
    let id = t.buffer.connect_changed(move |_| {
        if let Some(x) = weak.upgrade() {
            reset(&mut x.borrow_mut());
        }
    });
    x.borrow_mut().changed_id = Some(id);
    set_rust_data(&t.view, EXPAND_KEY, x.clone());
    Some(x)
}

fn vim_of(t: &Tab) -> *mut VimEngine {
    // SAFETY: t.tab is an editor tab (tab_of()), its mode state NULL or its own
    unsafe {
        let st = mode_state(t.tab);
        if (*t.tab).mode == EDITOR_MODE_VIM && !st.is_null() {
            (*st).vim
        } else {
            null_mut()
        }
    }
}

/// The selection now (a point when there is none)
fn current(t: &Tab) -> Span {
    let vim = vim_of(t);
    let (s, e) = if !vim.is_null() {
        let mut s = t.buffer.start_iter();
        let mut e = s;
        // SAFETY: the tab's engine; the iters are of its buffer
        unsafe {
            if vim_engine_visual_range(vim, s.to_glib_none_mut().0, e.to_glib_none_mut().0) == 0 {
                vim_engine_get_cursor(vim, s.to_glib_none_mut().0);
                e = s;
            }
        }
        (s, e)
    } else {
        t.buffer.selection_bounds().unwrap_or_else(|| {
            let c = t.buffer.iter_at_mark(&t.buffer.get_insert());
            (c, c)
        })
    };
    Span { start: s.offset(), end: e.offset() }
}

fn apply(t: &Tab, x: &X, span: Span) {
    let s = t.buffer.iter_at_offset(span.start);
    let e = t.buffer.iter_at_offset(span.end);
    let vim = vim_of(t);
    if !vim.is_null() {
        // SAFETY: the tab's engine; iters of its buffer
        unsafe { vim_engine_select(vim, s.to_glib_none().0, e.to_glib_none().0) };
    } else {
        t.buffer.select_range(&e, &s);
    }
    t.view.scroll_mark_onscreen(&t.buffer.get_insert());
    x.borrow_mut().applied = current(t); // as the mode shows it
}

/// Grow count times through x.ranges; FALSE when it could not grow once
fn grow(t: &Tab, x: &X, count: c_int) -> bool {
    let mut any = false;
    for _ in 0..count {
        let cur = current(t);
        let next = x.borrow().ranges.as_ref().and_then(|ranges| {
            ranges.iter().copied().find(|r| r.start <= cur.start && r.end >= cur.end && (r.start != cur.start || r.end != cur.end))
        });
        let Some(next) = next else { break };
        x.borrow_mut().history.push(cur);
        apply(t, x, next);
        any = true;
    }
    any
}

/// The character offset of a byte index of text
fn char_offset(text: &str, byte: usize) -> c_int {
    let byte = byte.min(text.len());
    String::from_utf8_lossy(&text.as_bytes()[..byte]).chars().count() as c_int
}

/// Byte ranges of a text as Spans; the text starts at character 0
fn spans_of_bytes(text: &str, ranges: &[SelectionRange]) -> Vec<Span> {
    ranges.iter().map(|r| Span { start: char_offset(text, r.start), end: char_offset(text, r.end) }).collect()
}

/// The built-in ranges around character offset at
fn builtin_ranges(t: &Tab, at: c_int) -> Vec<Span> {
    let (s, e) = t.buffer.bounds();
    let text = t.buffer.text(&s, &e, true);
    let byte = text.char_indices().nth(at.max(0) as usize).map_or(text.len(), |(i, _)| i);
    // SAFETY: an editor tab (tab_of())
    let lang = code_lang_from_name(unsafe { cstr((*t.tab).path) }.unwrap_or_default());
    let bytes = selection_ranges_compute(text.as_bytes(), byte, lang);
    spans_of_bytes(&text, &bytes)
}

/// A position of the server in the buffer, as a character offset
fn offset_at(app: *mut AppData, t: &Tab, line: c_int, column: c_int, utf8: bool) -> c_int {
    if line >= t.buffer.line_count() {
        return t.buffer.end_iter().offset();
    }
    let Some(it) = t.buffer.iter_at_line(line) else { return t.buffer.end_iter().offset() };
    let mut end = it;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    // SAFETY: the application and an editor tab's path
    let index = unsafe { code_intel_byte_index(app, (*t.tab).path, line, column, utf8 as Gboolean) };
    let index = index.clamp(0, end.line_index().max(0));
    t.buffer.iter_at_line_index(line, index).map_or(it.offset(), |i| i.offset())
}

/// Where a lookup was asked: its view, serial and byte position
struct Lookup {
    view: glib::WeakRef<TextView>,
    serial: c_uint,
    line: c_int,
    index: c_int,
}

fn on_server_ranges(app: *mut AppData, tab: *mut EditorTab, result: Option<&crate::formats::json_view::JsonValue>,
                    utf8: bool, l: Lookup) {
    let Some(view) = l.view.upgrade() else { return };
    let Some(x) = rust_data::<_, X>(&view, EXPAND_KEY) else { return };
    {
        let x = x.borrow();
        if x.tab != tab || x.serial != l.serial || x.pending == 0 {
            return;
        }
    }
    // SAFETY: the tab of the view's state, alive with the view
    let Some(t) = (unsafe { tab_of(tab) }) else { return };
    let at = t.buffer.iter_at_line_index(l.line, l.index).map_or(0, |i| i.offset());
    let ranges = match lsp_selection_parse(result) {
        Some(found) => {
            let mut ranges = Vec::new();
            for s in &found {
                let span = Span { start: offset_at(app, &t, s.line, s.column, utf8),
                                  end: offset_at(app, &t, s.end_line, s.end_column, utf8) };
                if span.start < span.end {
                    ranges.push(span);
                }
            }
            ranges.push(Span { start: 0, end: t.buffer.char_count() });
            ranges
        }
        None => builtin_ranges(&t, at), // the server failed
    };
    let count = {
        let mut x = x.borrow_mut();
        x.ranges = Some(ranges);
        std::mem::take(&mut x.pending)
    };
    if !grow(&t, &x, count) {
        // SAFETY: an editor tab
        unsafe { editor_mode_message(tab, tr_static("No larger selection")) };
    }
}

/// Grow (FALSE: shrink) the selection of tab count times; FALSE when there
/// is nothing to grow to or to shrink back to
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn editor_expand_run(tab: *mut EditorTab, grow_it: Gboolean, count: c_int) -> Gboolean {
    let Some(t) = tab_of(tab) else { return FALSE };
    let Some(x) = expand_of(&t, true) else { return FALSE };
    if (*tab).mode == EDITOR_MODE_ORGMODE {
        return FALSE;
    }
    expand_run(&t, &x, grow_it != FALSE, count.max(1)) as Gboolean
}

fn expand_run(t: &Tab, x: &X, grow_it: bool, count: c_int) -> bool {
    let cur = current(t);
    if cur != x.borrow().applied {
        reset(&mut x.borrow_mut());
    }
    let pending = x.borrow().pending;
    if !grow_it {
        if pending > 0 {
            x.borrow_mut().pending = (pending - count).max(0);
            return true;
        }
        if x.borrow().history.is_empty() {
            return false;
        }
        for _ in 0..count {
            let Some(back) = x.borrow_mut().history.pop() else { break };
            if back.start == back.end {
                // Back to no selection: the cursor where it was
                let it = t.buffer.iter_at_offset(back.start);
                let vim = vim_of(t);
                if !vim.is_null() {
                    // SAFETY: the tab's engine
                    unsafe { vim_engine_feed(vim, VIM_KEY_ESC) }; // leaves Visual mode
                }
                t.buffer.place_cursor(&it);
                x.borrow_mut().applied = current(t);
            } else {
                apply(t, x, back);
            }
        }
        return true;
    }
    if pending > 0 {
        x.borrow_mut().pending += count;
        return true;
    }
    if x.borrow().ranges.is_some() {
        return grow(t, x, count);
    }
    // The ranges around the start of the selection
    let at = t.buffer.iter_at_offset(cur.start);
    // SAFETY: an editor tab, its application
    let app = unsafe { (*t.tab).app };
    let lookup = Lookup { view: t.view.downgrade(), serial: x.borrow().serial, line: at.line(), index: at.line_index() };
    let (line, index) = (lookup.line, lookup.index);
    let applied = {
        let mut x = x.borrow_mut();
        x.pending = count;
        std::mem::replace(&mut x.applied, cur)
    };
    // SAFETY: the application and one of its tabs
    let sent = unsafe {
        code_intel_request_with(app, t.tab, CODE_INTEL_READY, Some(c"selectionRangeProvider"),
                                c"textDocument/selectionRange",
                                |path, utf8| {
                                    let column = code_intel_server_column(app, path.as_ptr(), line, index, utf8 as Gboolean);
                                    Some(lsp_selection_params(path.to_bytes(), line, column))
                                },
                                Box::new(move |app, tab, result, utf8| on_server_ranges(app, tab, result, utf8, lookup)))
    };
    if sent != 0 {
        return true;
    }
    {
        // Not sent (no server for it): as before the request
        let mut x = x.borrow_mut();
        x.pending = 0;
        x.applied = applied;
        x.ranges = Some(builtin_ranges(t, cur.start));
    }
    grow(t, x, count)
}

/// The expand / shrink key of the tab's mode (Notepad Shift+Alt+Left /
/// Right, Emacs C-= / C--)
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn editor_expand_claims_key(tab: *mut EditorTab, keyval: c_uint, state: gdk::GdkModifierType)
                                                  -> Gboolean {
    if tab.is_null() || (*tab).mode_state.is_null() {
        return FALSE;
    }
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let alt = state & gdk::GDK_ALT_MASK != 0;
    let shift = state & gdk::GDK_SHIFT_MASK != 0;
    if (*tab).mode == EDITOR_MODE_NOTEPAD {
        return (alt && shift && !ctrl && (keyval == gdk::GDK_KEY_Left as c_uint || keyval == gdk::GDK_KEY_Right as c_uint))
            as Gboolean;
    }
    if (*tab).mode == EDITOR_MODE_EMACS {
        return (ctrl && !alt && !shift && (keyval == gdk::GDK_KEY_equal as c_uint || keyval == gdk::GDK_KEY_minus as c_uint))
            as Gboolean;
    }
    FALSE
}

/// Expand / shrink selection keys
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn editor_expand_handle_key(tab: *mut EditorTab, keyval: c_uint, state: gdk::GdkModifierType)
                                                  -> Gboolean {
    if editor_expand_claims_key(tab, keyval, state) == 0 {
        return FALSE;
    }
    let grow_it = keyval == gdk::GDK_KEY_Right as c_uint || keyval == gdk::GDK_KEY_equal as c_uint;
    if editor_expand_run(tab, grow_it as Gboolean, 1) == 0 {
        editor_mode_message(tab, if grow_it { tr_static("No larger selection") } else { tr_static("No smaller selection") });
    }
    TRUE
}
