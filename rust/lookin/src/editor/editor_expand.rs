//! Expand / shrink the selection of an editor tab (editor/editor_expand.rs,
//! docs/code-nav.md, "Expanding the selection"): to the next syntax node
//! around it, as a ready language server gives them
//! (textDocument/selectionRange), else word, string, brackets, line, whole
//! text (selection_ranges). Shrinking goes back through the selections
//! expanded from; an edit or another selection starts afresh. Notepad
//! Shift+Alt+Right / Left, Emacs C-= / C--, Vim an / in.

use crate::code::code_intel::{code_intel_byte_index, code_intel_provides, code_intel_request, code_intel_server_column,
                              CODE_INTEL_READY};
use crate::editor::editor_modes::editor_mode_message;
use crate::formats::json_view::JsonValue;
use crate::code::code_symbol::code_lang_from_name;
use crate::code::lsp_selection::{lsp_selection_params, lsp_selection_parse};
use crate::code::selection_ranges::{selection_ranges_compute, SelectionRange};
use crate::core::app_types::{AppData, EditorTab};
use crate::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use crate::editor::editor_modes_private::{connect, mode_state};
use crate::gettext::tr_static;
use crate::glib::{array_items, Gboolean, FALSE, TRUE};
use crate::vim::vim_engine::{vim_engine_feed, vim_engine_get_cursor, VimEngine};
use crate::vim::vim_engine_visual::{vim_engine_select, vim_engine_visual_range};
use gtk4::ffi as gtk;
use gtk4::ffi::GtkTextIter;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CStr};
use std::ptr::null_mut;

const EXPAND_KEY: &CStr = c"editor-expand";
use crate::vim::vim_keys::VIM_KEY_ESC;

#[derive(Clone, Copy, PartialEq)]
struct Span {
    start: c_int,
    end: c_int, // character offsets, end excluded
}

const NO_SPAN: Span = Span { start: -1, end: -1 };

struct Expand {
    tab: *mut EditorTab,
    ranges: Option<Vec<Span>>, // around the place asked, smallest first
    history: Vec<Span>,        // selected before each growth
    applied: Span,             // the selection set last (NO_SPAN: none)
    pending: c_int,            // growths waiting for the server
    serial: c_uint,            // of the latest server lookup
    changed_id: c_ulong,
}

struct Lookup {
    view: gobject::GWeakRef,
    serial: c_uint,
    line: c_int,
    index: c_int, // where it was asked (byte index)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct LspSelection {
    line: c_int,
    column: c_int,
    end_line: c_int,
    end_column: c_int,
}

unsafe fn it0() -> GtkTextIter {
    std::mem::zeroed()
}

unsafe extern "C" fn expand_free(p: *mut c_void) {
    let x = Box::from_raw(p as *mut Expand);
    if x.changed_id != 0 && !(*x.tab).buffer.is_null() {
        gobject::g_signal_handler_disconnect((*x.tab).buffer.cast(), x.changed_id);
    }
}

fn reset(x: &mut Expand) {
    x.ranges = None;
    x.history.clear();
    x.applied = NO_SPAN;
    x.pending = 0;
    x.serial = x.serial.wrapping_add(1);
}

unsafe extern "C" fn on_changed(_buffer: *mut gtk::GtkTextBuffer, data: *mut c_void) {
    reset(&mut *(data as *mut Expand));
}

unsafe fn expand_of(tab: *mut EditorTab, create: bool) -> *mut Expand {
    if tab.is_null() || (*tab).view.is_null() || (*tab).buffer.is_null() {
        return null_mut();
    }
    let x = gobject::g_object_get_data((*tab).view.cast(), EXPAND_KEY.as_ptr()) as *mut Expand;
    if !x.is_null() || !create {
        return x;
    }
    let x = Box::into_raw(Box::new(Expand {
        tab,
        ranges: None,
        history: Vec::new(),
        applied: NO_SPAN,
        pending: 0,
        serial: 0,
        changed_id: 0,
    }));
    (*x).changed_id = connect((*tab).buffer.cast(), c"changed", on_changed as *const (), x.cast(), 0);
    gobject::g_object_set_data_full((*tab).view.cast(), EXPAND_KEY.as_ptr(), x.cast(), Some(expand_free));
    x
}

unsafe fn vim_of(tab: *mut EditorTab) -> *mut VimEngine {
    let st = mode_state(tab);
    if (*tab).mode == EDITOR_MODE_VIM && !st.is_null() {
        (*st).vim.cast()
    } else {
        null_mut()
    }
}

/// The selection now (a point when there is none)
unsafe fn current(tab: *mut EditorTab) -> Span {
    let mut s = it0();
    let mut e = it0();
    let vim = vim_of(tab);
    if !vim.is_null() {
        if vim_engine_visual_range(vim, &mut s, &mut e) == 0 {
            vim_engine_get_cursor(vim, &mut s);
            e = s;
        }
    } else if gtk::gtk_text_buffer_get_selection_bounds((*tab).buffer, &mut s, &mut e) == 0 {
        gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut s, gtk::gtk_text_buffer_get_insert((*tab).buffer));
        e = s;
    }
    Span { start: gtk::gtk_text_iter_get_offset(&s), end: gtk::gtk_text_iter_get_offset(&e) }
}

unsafe fn apply(x: &mut Expand, span: Span) {
    let tab = x.tab;
    let mut s = it0();
    let mut e = it0();
    gtk::gtk_text_buffer_get_iter_at_offset((*tab).buffer, &mut s, span.start);
    gtk::gtk_text_buffer_get_iter_at_offset((*tab).buffer, &mut e, span.end);
    let vim = vim_of(tab);
    if !vim.is_null() {
        vim_engine_select(vim, &s, &e);
    } else {
        gtk::gtk_text_buffer_select_range((*tab).buffer, &e, &s);
    }
    gtk::gtk_text_view_scroll_mark_onscreen((*tab).view.cast(), gtk::gtk_text_buffer_get_insert((*tab).buffer));
    x.applied = current(tab); // as the mode shows it
}

/// Grow count times through x.ranges; FALSE when it could not grow once
unsafe fn grow(x: &mut Expand, count: c_int) -> bool {
    let mut any = false;
    for _ in 0..count {
        let cur = current(x.tab);
        let next = x.ranges.as_ref().and_then(|ranges| {
            ranges.iter().copied().find(|r| r.start <= cur.start && r.end >= cur.end && (r.start != cur.start || r.end != cur.end))
        });
        let Some(next) = next else { break };
        x.history.push(cur);
        apply(x, next);
        any = true;
    }
    any
}

/// Byte ranges of a text as Spans; the text starts at character 0
unsafe fn spans_of_bytes(text: *const c_char, ranges: &[SelectionRange]) -> Vec<Span> {
    ranges
        .iter()
        .map(|r| Span {
            start: glib::g_utf8_pointer_to_offset(text, text.add(r.start)) as c_int,
            end: glib::g_utf8_pointer_to_offset(text, text.add(r.end)) as c_int,
        })
        .collect()
}

/// The built-in ranges around character offset at
unsafe fn builtin_ranges(tab: *mut EditorTab, at: c_int) -> Vec<Span> {
    let mut s = it0();
    let mut e = it0();
    gtk::gtk_text_buffer_get_bounds((*tab).buffer, &mut s, &mut e);
    let text = gtk::gtk_text_buffer_get_text((*tab).buffer, &s, &e, TRUE);
    let byte = glib::g_utf8_offset_to_pointer(text, at as _).offset_from(text) as usize;
    let len = CStr::from_ptr(text).to_bytes().len();
    let bytes = selection_ranges_compute(text, len, byte, code_lang_from_name(crate::glib::cstr((*tab).path).unwrap_or_default()));
    let out = spans_of_bytes(text, array_items::<SelectionRange>(bytes));
    glib::g_array_unref(bytes.cast());
    glib::g_free(text.cast());
    out
}

unsafe extern "C" fn lookup_free(p: *mut c_void) {
    let mut l = Box::from_raw(p as *mut Lookup);
    gobject::g_weak_ref_clear(&mut l.view);
}

/// A position of the server in the buffer, as a character offset
unsafe fn offset_at(app: *mut AppData, tab: *mut EditorTab, line: c_int, column: c_int, utf8: Gboolean) -> c_int {
    let mut it = it0();
    if line >= gtk::gtk_text_buffer_get_line_count((*tab).buffer) {
        gtk::gtk_text_buffer_get_end_iter((*tab).buffer, &mut it);
        return gtk::gtk_text_iter_get_offset(&it);
    }
    gtk::gtk_text_buffer_get_iter_at_line((*tab).buffer, &mut it, line);
    let mut end = it;
    if gtk::gtk_text_iter_ends_line(&end) == 0 {
        gtk::gtk_text_iter_forward_to_line_end(&mut end);
    }
    let index = code_intel_byte_index(app, (*tab).path, line, column, utf8);
    let hi = gtk::gtk_text_iter_get_line_index(&end);
    let index = if index > hi { hi } else if index < 0 { 0 } else { index };
    gtk::gtk_text_buffer_get_iter_at_line_index((*tab).buffer, &mut it, line, index);
    gtk::gtk_text_iter_get_offset(&it)
}

unsafe extern "C" fn on_server_ranges(app: *mut AppData, tab: *mut EditorTab, result: *const JsonValue, utf8: Gboolean,
                                      data: *mut c_void) {
    let l = &mut *(data as *mut Lookup);
    let view = gobject::g_weak_ref_get(&mut l.view);
    if view.is_null() {
        return;
    }
    let x = gobject::g_object_get_data(view, EXPAND_KEY.as_ptr()) as *mut Expand;
    gobject::g_object_unref(view);
    if x.is_null() || (*x).tab != tab || (*x).serial != l.serial || (*x).pending == 0 {
        return;
    }
    let x = &mut *x;
    let found = lsp_selection_parse(result);
    let mut at = it0();
    gtk::gtk_text_buffer_get_iter_at_line_index((*tab).buffer, &mut at, l.line, l.index);
    if found.is_null() {
        x.ranges = Some(builtin_ranges(tab, gtk::gtk_text_iter_get_offset(&at))); // the server failed
    } else {
        let mut ranges = Vec::new();
        for s in array_items::<LspSelection>(found) {
            let span =
                Span { start: offset_at(app, tab, s.line, s.column, utf8), end: offset_at(app, tab, s.end_line, s.end_column, utf8) };
            if span.start < span.end {
                ranges.push(span);
            }
        }
        ranges.push(Span { start: 0, end: gtk::gtk_text_buffer_get_char_count((*tab).buffer) });
        x.ranges = Some(ranges);
        glib::g_array_unref(found.cast());
    }
    let count = x.pending;
    x.pending = 0;
    if !grow(x, count) {
        editor_mode_message(tab, tr_static("No larger selection"));
    }
}

unsafe extern "C" fn lookup_params(app: *mut AppData, _tab: *mut EditorTab, path: *const c_char, utf8: Gboolean,
                                   data: *mut c_void) -> *mut c_char {
    let l = &*(data as *const Lookup);
    lsp_selection_params(path, l.line, code_intel_server_column(app, path, l.line, l.index, utf8))
}

/// Grow (FALSE: shrink) the selection of tab count times; FALSE when there
/// is nothing to grow to or to shrink back to
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn editor_expand_run(tab: *mut EditorTab, grow_it: Gboolean, count: c_int) -> Gboolean {
    let x = expand_of(tab, true);
    if x.is_null() || (*tab).mode == EDITOR_MODE_ORGMODE {
        return FALSE;
    }
    let x = &mut *x;
    let count = count.max(1);
    let cur = current(tab);
    if cur != x.applied {
        reset(x);
    }
    if grow_it == 0 {
        if x.pending > 0 {
            x.pending = (x.pending - count).max(0);
            return TRUE;
        }
        if x.history.is_empty() {
            return FALSE;
        }
        let mut i = 0;
        while i < count {
            let Some(back) = x.history.pop() else { break };
            if back.start == back.end {
                // Back to no selection: the cursor where it was
                let mut it = it0();
                gtk::gtk_text_buffer_get_iter_at_offset((*tab).buffer, &mut it, back.start);
                let vim = vim_of(tab);
                if !vim.is_null() {
                    vim_engine_feed(vim, VIM_KEY_ESC); // leaves Visual mode
                }
                gtk::gtk_text_buffer_place_cursor((*tab).buffer, &it);
                x.applied = current(tab);
            } else {
                apply(x, back);
            }
            i += 1;
        }
        return TRUE;
    }
    if x.pending > 0 {
        x.pending += count;
        return TRUE;
    }
    if x.ranges.is_some() {
        return grow(x, count) as Gboolean;
    }
    // The ranges around the start of the selection
    let mut at = it0();
    gtk::gtk_text_buffer_get_iter_at_offset((*tab).buffer, &mut at, cur.start);
    let app = (*tab).app;
    if code_intel_provides(app, tab, CODE_INTEL_READY, c"selectionRangeProvider".as_ptr()) != 0 {
        let l = Box::into_raw(Box::new(Lookup {
            view: std::mem::zeroed(),
            serial: x.serial,
            line: gtk::gtk_text_iter_get_line(&at),
            index: gtk::gtk_text_iter_get_line_index(&at),
        }));
        gobject::g_weak_ref_init(&mut (*l).view, (*tab).view.cast());
        x.pending = count;
        x.applied = cur;
        if code_intel_request(app, tab, CODE_INTEL_READY, c"selectionRangeProvider".as_ptr(),
                              c"textDocument/selectionRange".as_ptr(), Some(lookup_params), Some(on_server_ranges),
                              l.cast(), Some(lookup_free))
            != 0
        {
            return TRUE;
        }
        x.pending = 0;
    }
    x.ranges = Some(builtin_ranges(tab, cur.start));
    grow(x, count) as Gboolean
}

/// The expand / shrink key of the tab's mode (Notepad Shift+Alt+Left /
/// Right, Emacs C-= / C--)
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn editor_expand_claims_key(tab: *mut EditorTab, keyval: c_uint, state: gdk::GdkModifierType)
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
pub unsafe extern "C" fn editor_expand_handle_key(tab: *mut EditorTab, keyval: c_uint, state: gdk::GdkModifierType)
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
