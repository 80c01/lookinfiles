//! Occurrences of the identifier at the cursor (code/code_highlight.rs,
//! docs/code-nav.md): 250 ms after the cursor stops on an identifier, its
//! other places in the file are marked (tag "code-occurrence"); a ready
//! server giving documentHighlightProvider says which ones, otherwise (or
//! when it fails) the same whole word. An edit clears them.

#![forbid(unsafe_code)]

use crate::code::code_intel::IntelState;
use crate::code::code_intel::{
    code_intel_byte_index, code_intel_cancel, code_intel_provides, code_intel_request_with, code_intel_server_column,
};
use crate::code::code_nav::code_nav_is_code;
use crate::code::code_symbol::CodeLang;
use crate::code::code_symbol::{code_is_word_char, code_lang_from_name, code_word_at};
use crate::code::lsp_highlight::lsp_highlight_parse;
use crate::code::lsp_protocol::lsp_params_position;
use crate::core::app_types::Tab;
use crate::core::app_types::{App, EditorTab};
use crate::editor::editor_defs::{tab_buffer, tab_path, tab_view};
use crate::formats::json_view::JsonValue;
use crate::gtk_glue::{rust_data, set_rust_data, take_rust_data};
use crate::theme::text_tags::{text_tag_create, TagVal};
use gtk4::prelude::*;
use gtk4::{glib, TextBuffer, TextIter};
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, CStr};
use std::rc::{Rc, Weak};
use std::time::Duration;

const HIGHLIGHT_KEY: &str = "code-highlight";
const HIGHLIGHT_DELAY: Duration = Duration::from_millis(250);
const HIGHLIGHT_MAX_CHARS: c_int = 2 * 1024 * 1024;
const HIGHLIGHT_TAG: &CStr = c"code-occurrence";
const PROVIDER: &CStr = c"documentHighlightProvider";

struct Highlight {
    app: App,
    tab: Weak<EditorTab>,
    buffer: TextBuffer,
    timer: Option<glib::SourceId>,
    serial: c_uint, // of the latest lookup: older answers are dropped
    request: i64,   // the server request running, or 0
    shown: bool,    // the tag is applied
    line: c_int,    // the word last looked up (byte indexes), line -1: none
    start: c_int,
    end: c_int,
    handlers: Vec<glib::SignalHandlerId>,           // on the buffer
    destroy_handler: Option<glib::SignalHandlerId>, // on the view
}

type H = Rc<RefCell<Highlight>>;

/// The view of tab, if it has one
fn view_of(tab: &Tab) -> Option<gtk4::Widget> {
    tab_view(tab).map(|v| v.upcast())
}

/// The Highlight of a view
fn highlight_of(view: &gtk4::Widget) -> Option<H> {
    rust_data::<_, RefCell<Highlight>>(view, HIGHLIGHT_KEY)
}

fn cancel_request(h: &mut Highlight) {
    if let Some(tab) = h.tab.upgrade().filter(|_| h.request != 0) {
        code_intel_cancel(h.app, &tab, h.request);
    }
    h.request = 0;
}

/// Forget the lookup; unmark (without a borrow: the buffer emits signals)
fn clear(h: &H) {
    let buf = {
        let mut hm = h.borrow_mut();
        hm.serial = hm.serial.wrapping_add(1);
        cancel_request(&mut hm);
        hm.line = -1;
        if !hm.shown {
            return;
        }
        hm.shown = false;
        hm.buffer.clone()
    };
    let (s, e) = buf.bounds();
    buf.remove_tag_by_name(HIGHLIGHT_TAG.to_str().unwrap_or_default(), &s, &e);
}

fn ensure_tag(buf: &TextBuffer) {
    if buf.tag_table().lookup(HIGHLIGHT_TAG.to_str().unwrap_or_default()).is_none() {
        text_tag_create(buf, Some(HIGHLIGHT_TAG), false, &[(c"background", TagVal::S(c"@editor_occurrence"))]);
    }
}

/// Every whole word equal to word; whether one was marked
fn highlight_words(buf: &TextBuffer, lang: CodeLang, word: &str) -> bool {
    ensure_tag(buf);
    let mut shown = false;
    let mut from = buf.start_iter();
    while let Some((ms, me)) = from.forward_search(word, gtk4::TextSearchFlags::TEXT_ONLY, None) {
        let mut before = ms;
        let start_ok = !before.backward_char() || !code_is_word_char(lang, before.char() as u32);
        let end_ok = me.is_end() || !code_is_word_char(lang, me.char() as u32);
        if start_ok && end_ok {
            buf.apply_tag_by_name(HIGHLIGHT_TAG.to_str().unwrap_or_default(), &ms, &me);
            shown = true;
        }
        from = me;
    }
    shown
}

/// The iter at a byte index of line, clamped to the line; None past the end
fn iter_at(buf: &TextBuffer, line: c_int, index: c_int) -> Option<TextIter> {
    if line >= buf.line_count() {
        return None;
    }
    let mut end = buf.iter_at_line(line)?;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    buf.iter_at_line_index(line, index.clamp(0, end.line_index()))
}

/// The language of the file of tab
fn lang_of(tab: &Tab) -> CodeLang {
    code_lang_from_name(&tab_path(tab).unwrap_or_default())
}

fn on_server_highlights(
    app: App,
    tab: &Tab,
    result: Option<&JsonValue>,
    utf8: bool,
    weak: &Weak<RefCell<Highlight>>,
    serial: c_uint,
    word: &str,
) {
    let Some(h) = weak.upgrade() else { return };
    let buf = {
        let mut hm = h.borrow_mut();
        if !std::ptr::eq(hm.tab.as_ptr(), Rc::as_ptr(tab)) || serial != hm.serial {
            return;
        }
        hm.request = 0;
        hm.buffer.clone()
    };
    let Some(places) = lsp_highlight_parse(result) else {
        // The server failed: whole words
        let shown = highlight_words(&buf, lang_of(tab), word);
        h.borrow_mut().shown |= shown;
        return;
    };
    ensure_tag(&buf);
    for p in &places {
        let path = tab_path(tab).unwrap_or_default();
        let byte = |line, column| code_intel_byte_index(app, &path, line, column, utf8);
        let (Some(s), Some(e)) =
            (iter_at(&buf, p.line, byte(p.line, p.column)), iter_at(&buf, p.end_line, byte(p.end_line, p.end_column)))
        else {
            continue;
        };
        if s >= e {
            continue;
        }
        buf.apply_tag_by_name(HIGHLIGHT_TAG.to_str().unwrap_or_default(), &s, &e);
        h.borrow_mut().shown = true;
    }
}

/// The identifier at the cursor: (line, start, end, word)
fn word_at_cursor(h: &Highlight) -> Option<(c_int, c_int, c_int, String)> {
    let buf = &h.buffer;
    let it = buf.iter_at_mark(&buf.get_insert());
    let tab = h.tab.upgrade()?;
    if buf.has_selection() || buf.char_count() >= HIGHLIGHT_MAX_CHARS || !code_nav_is_code(&tab) {
        return None;
    }
    let mut s = it;
    s.set_line_offset(0);
    let mut e = s;
    if !e.ends_line() {
        e.forward_to_line_end();
    }
    let text = s.slice(&e);
    let (ws, we) = code_word_at(text.as_bytes(), it.line_index(), lang_of(&tab))?;
    Some((it.line(), ws, we, text[ws as usize..we as usize].to_string()))
}

fn on_timer(h: &H) {
    let (found, line) = {
        let mut hm = h.borrow_mut();
        hm.timer = None;
        let line = hm.buffer.iter_at_mark(&hm.buffer.get_insert()).line();
        (word_at_cursor(&hm), line)
    };
    // Still in the word looked up, with no edit since: nothing changes
    if let Some((_, ws, we, _)) = &found {
        let hm = h.borrow();
        if hm.line == line && hm.start == *ws && hm.end == *we {
            return;
        }
    }
    clear(h);
    let Some((_, ws, we, word)) = found else { return };
    let (app, tab, serial, buf) = {
        let mut hm = h.borrow_mut();
        hm.line = line;
        hm.start = ws;
        hm.end = we;
        (hm.app, hm.tab.upgrade(), hm.serial, hm.buffer.clone())
    };
    let Some(tab) = tab else { return };
    let tab = &tab;
    let mut request = 0;
    if code_intel_provides(app, tab, IntelState::Ready, Some(PROVIDER)) {
        let params = |path: &CStr, utf8: bool| {
            let column = code_intel_server_column(app, path.to_bytes(), line, ws, utf8);
            Some(lsp_params_position(path.to_bytes(), line, column, -1))
        };
        let weak = Rc::downgrade(h);
        let looked_up = word.clone();
        // code_intel answers with the app and an open tab
        let func = Box::new(move |app, tab: &Tab, result: Option<&JsonValue>, utf8| {
            on_server_highlights(app, tab, result, utf8, &weak, serial, &looked_up)
        });
        request = code_intel_request_with(
            app,
            tab,
            IntelState::Ready,
            Some(PROVIDER),
            c"textDocument/documentHighlight",
            params,
            func,
        );
        h.borrow_mut().request = request;
    }
    if request == 0 {
        let shown = highlight_words(&buf, lang_of(tab), &word);
        h.borrow_mut().shown |= shown;
    }
}

fn schedule(h: &H) {
    let weak = Rc::downgrade(h);
    let timer = glib::timeout_add_local_once(HIGHLIGHT_DELAY, move || {
        if let Some(h) = weak.upgrade() {
            // the tab lives as long as its view (and its Highlight)
            on_timer(&h);
        }
    });
    let old = h.borrow_mut().timer.replace(timer);
    if let Some(old) = old {
        old.remove();
    }
}

/// An edit may make or break occurrences, and moves them: look again
fn on_edit(h: &H) {
    let idle = {
        let hm = h.borrow();
        hm.line < 0 && !hm.shown
    };
    if idle {
        return;
    }
    clear(h);
    schedule(h);
}

/// The view is going: stop, disconnect, forget its Highlight
fn on_view_destroy(view: &gtk4::Widget) {
    let Some(h) = take_rust_data::<_, RefCell<Highlight>>(view, HIGHLIGHT_KEY) else { return };
    let mut hm = h.borrow_mut();
    if let Some(timer) = hm.timer.take() {
        timer.remove();
    }
    cancel_request(&mut hm);
    hm.serial = hm.serial.wrapping_add(1);
    for id in std::mem::take(&mut hm.handlers) {
        hm.buffer.disconnect(id);
    }
    if let Some(id) = hm.destroy_handler.take() {
        view.disconnect(id);
    }
}

/// Stop marking the occurrences in tab (its view is going)
pub fn code_highlight_detach(tab: &Tab) {
    if let Some(view) = view_of(tab) {
        on_view_destroy(&view);
    }
}

/// Mark the occurrences of the identifier at the cursor of tab (once per
/// view)
pub fn code_highlight_attach(app: App, tab: &Tab) {
    let Some(view) = view_of(tab) else { return };
    let Some(buffer) = tab_buffer(tab) else { return };
    if highlight_of(&view).is_some() {
        return;
    }
    let h: H = Rc::new(RefCell::new(Highlight {
        app,
        tab: Rc::downgrade(tab),
        buffer: buffer.clone(),
        timer: None,
        serial: 0,
        request: 0,
        shown: false,
        line: -1,
        start: 0,
        end: 0,
        handlers: Vec::new(),
        destroy_handler: None,
    }));
    set_rust_data(&view, HIGHLIGHT_KEY, h.clone());
    let destroy = view.connect_destroy(on_view_destroy);
    let edited = |h: &H| {
        let weak = Rc::downgrade(h);
        move |_: &[glib::Value]| -> Option<glib::Value> {
            if let Some(h) = weak.upgrade() {
                // the tab lives as long as its view (and its Highlight)
                on_edit(&h);
            }
            None
        }
    };
    let inserted = buffer.connect_local("insert-text", true, edited(&h));
    let deleted = buffer.connect_local("delete-range", true, edited(&h));
    let weak = Rc::downgrade(&h);
    let moved = buffer.connect_cursor_position_notify(move |_| {
        let Some(h) = weak.upgrade() else { return };
        // the tab lives as long as its view (and its Highlight)
        let tab = h.borrow().tab.upgrade();
        if tab.is_none_or(|t| t.view_passive.get()) {
            return; // another view of the split file moved it
        }
        schedule(&h);
    });
    let mut hm = h.borrow_mut();
    hm.handlers = vec![inserted, deleted, moved];
    hm.destroy_handler = Some(destroy);
}
