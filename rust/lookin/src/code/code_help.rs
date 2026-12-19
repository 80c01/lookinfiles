//! Help cards in editor tabs (code/code_help.rs, docs/code-nav.md): what
//! the identifier at the cursor (or under the mouse, after a short rest)
//! is — signature, documentation, location — and the signature of the call
//! being typed, with the current parameter in bold. A language server
//! answers when one serves the file (code_intel), else the built-in index
//! (code_nav_find()).
//!
//! Cards are GtkPopovers on the text view that never take the focus. A
//! help card closes on the next key, a click or when the mouse leaves the
//! word; the signature card follows the typing and closes outside the
//! call, on Escape or when the view loses the focus. In Emacs mode the
//! signature goes to the echo area (eldoc).

use crate::code::code_intel::{code_intel_hover, code_intel_signature, code_intel_signature_triggers};
use crate::code::code_nav::{code_nav_find, code_nav_is_code, CodeNavMessageFunc};
use crate::markup::markdown::{ensure_markdown_tags, render_markdown_to_buffer};
use crate::code::code_diag::code_diag_at;
use crate::code::code_highlight::{code_highlight_attach, code_highlight_detach};
use crate::code::code_index::CodeMatch;
use crate::code::code_lint::code_lint_source_name;
use crate::code::code_scan::{code_scan_call_at, code_scan_parameter_range};
use crate::code::code_symbol::{code_lang_from_name, code_symbol_kind_name, code_word_at};
use crate::code::lsp_protocol::LspSignature;
use crate::core::app_types::{AppData, EditorTab};
use crate::gettext::{tr, tr_static};
use crate::glib as g;
use crate::glib::Arg;
use crate::theme::theme::theme_add_css;
use gtk4::gdk;
use gtk4::gdk::ffi as gdkffi;
use gtk4::glib;
use gtk4::glib::translate::from_glib_none;
use gtk4::graphene;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, CStr, CString};
use std::rc::{Rc, Weak};
use std::time::Duration;

const HOVER_DELAY_MS: u64 = 800;
const SIGNATURE_DELAY_MS: u64 = 120;
const CARD_MAX_WIDTH: c_int = 620;
const CARD_MIN_WIDTH: c_int = 160;
const CARD_MAX_HEIGHT: c_int = 320;
const HELP_KEY: &str = "code-help";
use crate::core::app_types::{EDITOR_MODE_EMACS, EDITOR_MODE_ORGMODE};

#[derive(Clone, Copy, PartialEq, Eq)]
enum CardKind {
    None,
    Help,  // asked from the keyboard
    Mouse, // mouse rest
    Signature,
}

/// The widgets of the card
#[derive(Clone)]
struct Card {
    popover: gtk4::Popover,
    scroll: gtk4::ScrolledWindow,
    text: gtk4::TextView,
}

struct CodeHelp {
    app: *mut AppData,
    tab: *mut EditorTab,
    message: CodeNavMessageFunc,
    card: RefCell<Option<Card>>,
    showing: Cell<CardKind>,  // card on screen
    asked: Cell<CardKind>,    // kind of the latest request
    serial: Cell<c_uint>,     // of the latest request: older answers are dropped
    anchor_line: Cell<c_int>, // where the card points (word start)
    anchor_index: Cell<c_int>,
    word: RefCell<CString>,   // identifier of a help request
    call: RefCell<CString>,   // function of a signature request
    argument: Cell<c_int>,    // argument under the cursor in that call
    mouse_rect: Cell<(c_int, c_int, c_int, c_int)>, // word under the mouse (widget coordinates)
    mouse_x: Cell<f64>,
    mouse_y: Cell<f64>,
    hover_timer: RefCell<Option<glib::SourceId>>,
    signature_timer: RefCell<Option<glib::SourceId>>,
    diagnostics: RefCell<Option<Vec<u8>>>, // diagnostics at the place of the help request (Markdown)
    buffer: glib::WeakRef<gtk4::TextBuffer>, // followed by the handlers below
    buffer_handlers: RefCell<Vec<glib::SignalHandlerId>>,
    destroy_handler: RefCell<Option<glib::SignalHandlerId>>,
}

type H = Rc<CodeHelp>;

/// The view of a tab
///
/// # Safety
/// `tab` is NULL or an editor tab.
unsafe fn view_of(tab: *mut EditorTab) -> Option<gtk4::TextView> {
    if tab.is_null() || (*tab).view.is_null() {
        return None;
    }
    Some(from_glib_none((*tab).view.cast::<gtk4::ffi::GtkTextView>()))
}

/// The buffer of a tab
///
/// # Safety
/// `tab` is an editor tab with a buffer.
unsafe fn buffer_of(tab: *mut EditorTab) -> gtk4::TextBuffer {
    from_glib_none((*tab).buffer)
}

fn help_of_view(view: &gtk4::TextView) -> Option<H> {
    // SAFETY: only code_help_attach() sets this key, to an H
    unsafe { view.data::<H>(HELP_KEY).map(|h| h.as_ref().clone()) }
}

/// The help of a tab
///
/// # Safety
/// `tab` is NULL or an editor tab.
unsafe fn help_of(tab: *mut EditorTab) -> Option<H> {
    view_of(tab).and_then(|v| help_of_view(&v))
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    // SAFETY: a C string
    unsafe {
        theme_add_css(c"popover.code-help > contents { background-color: @bg_raised; padding: 0; border: 1px solid @border_strong; border-radius: 4px; }popover.code-help textview, popover.code-help textview text { background-color: @bg_raised; color: @fg; }".as_ptr());
    }
}

/// g_unichar_isspace()
fn unichar_isspace(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\x0c' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}'
             | '\u{202f}' | '\u{205f}' | '\u{3000}')
}

/// The line of an iterator, from its start to its end
fn line_text(it: &gtk4::TextIter) -> glib::GString {
    let mut s = *it;
    s.set_line_offset(0);
    let mut e = s;
    if !e.ends_line() {
        e.forward_to_line_end();
    }
    s.slice(&e)
}

impl CodeHelp {
    fn say(&self, text: &CStr) {
        if let Some(f) = self.message {
            // SAFETY: the help's tab, as message wants it
            unsafe { f(self.tab, text.as_ptr()) };
        }
    }

    fn say_static(&self, text: *const c_char) {
        if let Some(f) = self.message {
            // SAFETY: the help's tab; a translated string
            unsafe { f(self.tab, text) };
        }
    }

    fn is_emacs(&self) -> bool {
        // SAFETY: the help's tab, alive with its view
        let mode = unsafe { (*self.tab).mode };
        mode == EDITOR_MODE_EMACS || mode == EDITOR_MODE_ORGMODE
    }

    /// Whether the tab is code the index knows
    fn is_code(&self) -> bool {
        // SAFETY: the help's tab
        unsafe { code_nav_is_code(self.tab) != 0 }
    }

    fn lang(&self) -> c_int {
        // SAFETY: the help's tab
        code_lang_from_name(unsafe { g::cstr((*self.tab).path) }.unwrap_or_default())
    }

    /// The tab's text view
    fn view(&self) -> Option<gtk4::TextView> {
        // SAFETY: the help's tab
        unsafe { view_of(self.tab) }
    }

    /// The cursor of the tab's buffer
    fn cursor(&self) -> gtk4::TextIter {
        // SAFETY: the help's tab, with a buffer
        let buffer = unsafe { buffer_of(self.tab) };
        buffer.iter_at_mark(&buffer.get_insert())
    }

    /// Close any card
    fn hide(&self) {
        self.asked.set(CardKind::None);
        self.serial.set(self.serial.get().wrapping_add(1));
        let popover = self.card.borrow().as_ref().map(|c| c.popover.clone());
        if let Some(p) = popover.filter(|_| self.showing.get() != CardKind::None) {
            p.popdown();
        }
        self.showing.set(CardKind::None);
    }

    fn hide_kind(&self, kind: CardKind) {
        if self.showing.get() == kind || self.asked.get() == kind {
            self.hide();
        }
    }

    fn ensure_card(&self) -> Option<Card> {
        if let Some(c) = self.card.borrow().as_ref() {
            return Some(c.clone());
        }
        // SAFETY: the help's tab
        let container: gtk4::Widget = unsafe {
            if (*self.tab).container.is_null() {
                return None;
            }
            from_glib_none((*self.tab).container)
        };
        ensure_css();
        let popover = gtk4::Popover::new();
        popover.add_css_class("code-help");
        popover.set_autohide(false);
        popover.set_has_arrow(false);
        popover.set_position(gtk4::PositionType::Top);
        popover.set_can_focus(false);
        // Not the text view: GtkTextView only accepts its own children
        popover.set_parent(&container);
        let scroll = gtk4::ScrolledWindow::new();
        scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(CARD_MAX_HEIGHT);
        let text = gtk4::TextView::new();
        text.set_editable(false);
        text.set_cursor_visible(false);
        text.set_wrap_mode(gtk4::WrapMode::WordChar);
        text.set_left_margin(10);
        text.set_right_margin(10);
        text.set_top_margin(6);
        text.set_bottom_margin(6);
        text.set_can_focus(false);
        scroll.set_child(Some(&text));
        popover.set_child(Some(&scroll));
        let card = Card { popover, scroll, text };
        self.card.replace(Some(card.clone()));
        Some(card)
    }

    /// Show markdown in a card of kind; diag_itself: markdown is the
    /// diagnostics
    fn show_card(&self, kind: CardKind, markdown_in: &[u8], diag_itself: bool) {
        let Some(view) = self.view() else { return };
        if markdown_in.is_empty() || !view.is_mapped() {
            return;
        }
        let mut markdown = flatten_headings(markdown_in);
        if (kind == CardKind::Help || kind == CardKind::Mouse) && !diag_itself {
            if let Some(diagnostics) = self.diagnostics.borrow().as_ref() {
                // Problems first, like VS Code
                let mut both = diagnostics.clone();
                both.extend_from_slice(b"\n\n---\n\n");
                both.extend_from_slice(&markdown);
                markdown = both;
            }
        }
        let Some(card) = self.ensure_card() else { return };
        let buf = card.text.buffer();
        ensure_markdown_tags(&buf);
        buf.set_text("");
        render_markdown_to_buffer(&buf, None, g::until_nul(&markdown), None, false, None, 0);
        // No empty line at the end
        let mut end = buf.end_iter();
        let mut back = end;
        while back.backward_char() && unichar_isspace(back.char()) {}
        if !back.is_start() || !unichar_isspace(back.char()) {
            back.forward_char();
        }
        buf.delete(&mut back, &mut end);
        // Nor at the start (block gaps)
        let mut start = buf.start_iter();
        let mut first = start;
        while !first.is_end() && first.char() == '\n' {
            first.forward_char();
        }
        buf.delete(&mut start, &mut first);
        card.scroll.set_size_request(card_width(&card.text, &buf), -1);

        // SAFETY: the help's tab, with a buffer and a container
        let (tbuf, container): (gtk4::TextBuffer, gtk4::Widget) =
            unsafe { (buffer_of(self.tab), from_glib_none((*self.tab).container)) };
        let lines = tbuf.line_count();
        let mut it = tbuf.iter_at_line(self.anchor_line.get().clamp(0, lines - 1)).unwrap_or_else(|| tbuf.end_iter());
        let mut eol = it;
        if !eol.ends_line() {
            eol.forward_to_line_end();
        }
        it.set_line_index(self.anchor_index.get().clamp(0, eol.line_index()));
        let r = view.iter_location(&it);
        let (wx, wy) = view.buffer_to_window_coords(gtk4::TextWindowType::Widget, r.x(), r.y());
        let Some(at) = view.compute_point(&container, &graphene::Point::new(wx as f32, wy as f32)) else { return };
        card.popover.set_pointing_to(Some(&gdk::Rectangle::new(at.x() as c_int, at.y() as c_int, r.width().max(1),
                                                                 r.height().max(1))));
        self.showing.set(kind);
        card.popover.popup();
    }

    fn cancel_hover(&self) {
        if let Some(id) = self.hover_timer.take() {
            id.remove();
        }
    }

    /// The view is going: no more card nor buffer handlers
    fn view_destroyed(&self) {
        self.cancel_hover();
        if let Some(id) = self.signature_timer.take() {
            id.remove();
        }
        if let Some(card) = self.card.take() {
            card.popover.unparent();
        }
        let handlers: Vec<_> = self.buffer_handlers.take();
        if let Some(buffer) = self.buffer.upgrade() {
            for id in handlers {
                buffer.disconnect(id);
            }
        }
    }
}

/// Width for the longest rendered line of the card (the text wraps beyond)
fn card_width(text: &gtk4::TextView, buf: &gtk4::TextBuffer) -> c_int {
    let mut longest = 0;
    let mut it = buf.start_iter();
    loop {
        let mut e = it;
        if !e.ends_line() {
            e.forward_to_line_end();
        }
        longest = longest.max(e.line_offset());
        if !it.forward_line() {
            break;
        }
    }
    let m = text.pango_context().metrics(None, None);
    let char_w = m.approximate_char_width() / gtk4::pango::SCALE;
    // Code blocks use a wider monospace font and an indent
    (longest * char_w.max(6) * 13 / 10 + 48).clamp(CARD_MIN_WIDTH, CARD_MAX_WIDTH)
}

/// Close any card of the tab
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_help_hide(tab: *mut EditorTab) {
    if let Some(h) = help_of(tab) {
        h.hide();
    }
}

/// Headings of server documentation as bold lines: a card is small
fn flatten_headings(markdown: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(markdown.len());
    let lines: Vec<&[u8]> = markdown.split(|&c| c == b'\n').collect();
    let mut fence = false;
    for (i, l) in lines.iter().enumerate() {
        if l.starts_with(b"```") {
            fence = !fence;
        }
        if !fence && l.first() == Some(&b'#') {
            let t = &l[l.iter().take_while(|&&c| c == b'#').count()..];
            if t.first() == Some(&b' ') {
                out.extend_from_slice(b"**");
                out.extend_from_slice(strip(t));
                out.extend_from_slice(b"**");
            } else {
                out.extend_from_slice(l);
            }
        } else {
            out.extend_from_slice(l);
        }
        if i + 1 < lines.len() {
            out.push(b'\n');
        }
    }
    out
}

/// g_strstrip(): the ASCII spaces of g_ascii_isspace() at both ends
fn strip(s: &[u8]) -> &[u8] {
    let sp = |c: &u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c);
    let start = s.iter().position(|c| !sp(c)).unwrap_or(s.len());
    let end = s.iter().rposition(|c| !sp(c)).map_or(start, |e| e + 1);
    &s[start..end]
}


/// Markdown special characters escaped
fn append_escaped(out: &mut Vec<u8>, s: &[u8]) {
    for &c in s {
        if b"\\`*_[]<>#|".contains(&c) {
            out.push(b'\\');
        }
        out.push(c);
    }
}

// ---------------------------------------------------------------------------
// Help card
// ---------------------------------------------------------------------------

/// A declaration line as a signature: no body or terminator
fn clean_declaration(text: &[u8]) -> Vec<u8> {
    let mut s = strip(text).to_vec();
    while let Some(&c) = s.last() {
        if c == b'{' || c == b';' || c == b' ' || c == b':' {
            s.pop();
        } else {
            break;
        }
    }
    s
}

/// The C's "%.*s[%.*s]%s" of the signature with the parameter s..e
fn bracketed(sig: &[u8], s: usize, e: usize) -> Vec<u8> {
    let mut out = sig[..s].to_vec();
    out.push(b'[');
    out.extend_from_slice(&sig[s..e]);
    out.push(b']');
    out.extend_from_slice(&sig[e..]);
    out
}

/// The signature in Markdown, the parameter s..e (when s >= 0) in bold
fn bold_parameter(md: &mut Vec<u8>, sig: &[u8], range: Option<(usize, usize)>) {
    match range {
        Some((s, e)) => {
            append_escaped(md, &sig[..s]);
            md.extend_from_slice(b"**");
            append_escaped(md, &sig[s..e]);
            md.extend_from_slice(b"**");
            append_escaped(md, &sig[e..]);
        }
        None => append_escaped(md, sig),
    }
}

fn shown_path<'a>(path: &'a [u8], root: Option<&CStr>) -> &'a [u8] {
    let root = root.map_or(&[][..], CStr::to_bytes);
    let n = root.len();
    if n > 0 && path.len() > n && path.starts_with(root) && path[n] == b'/' {
        return &path[n + 1..];
    }
    path
}

/// The index's answer: the card (or the echo area line) of the symbol
fn on_found(h: &CodeHelp, m: Option<&CodeMatch>, doc: Option<&CStr>, root: Option<&CStr>) {
    if h.asked.get() == CardKind::Signature {
        let Some(m) = m else {
            h.hide_kind(CardKind::Signature);
            return;
        };
        let sym = &m.symbol;
        let sig = match &sym.signature {
            Some(s) => s.as_bytes().to_vec(),
            None => clean_declaration(sym.text.as_bytes()),
        };
        let range = code_scan_parameter_range(&sig, h.argument.get()).map(|(s, e)| (s as usize, e as usize));
        if h.is_emacs() {
            let line = match range {
                Some((s, e)) => bracketed(&sig, s, e),
                None => sig,
            };
            h.say(&g::cstring(&line));
        } else {
            let mut md = Vec::new();
            bold_parameter(&mut md, &sig, range);
            if let Some(doc) = doc {
                md.extend_from_slice(b"\n\n");
                append_escaped(&mut md, doc.to_bytes());
            }
            h.show_card(CardKind::Signature, &md, false);
        }
        return;
    }
    let kind = h.asked.get();
    let Some(m) = m else {
        let diagnostics = h.diagnostics.borrow().clone();
        if let Some(d) = diagnostics {
            h.show_card(kind, &d, true);
        } else if kind == CardKind::Help && h.message.is_some() {
            let word = h.word.borrow().clone();
            h.say(&g::cstring(&g::printf(&tr("No information found for %s"), &[Arg::S(word.to_bytes())])));
        }
        return;
    };
    // Like VS Code: the declaration, its documentation, then what and where
    let sym = &m.symbol;
    let mut md = b"```\n".to_vec();
    match &sym.signature {
        Some(s) => md.extend_from_slice(s.as_bytes()),
        None => md.extend_from_slice(&clean_declaration(sym.text.as_bytes())),
    }
    md.extend_from_slice(b"\n```\n\n");
    if let Some(doc) = doc {
        append_escaped(&mut md, doc.to_bytes());
        md.extend_from_slice(b"\n\n");
    }
    let kind_name = code_symbol_kind_name(sym.kind).to_bytes();
    // TRANSLATORS: %s is a symbol kind, e.g. "function"
    let what = if sym.declaration { g::printf(&tr("%s declaration"), &[Arg::S(kind_name)]) } else { kind_name.to_vec() };
    md.push(b'*');
    md.extend_from_slice(&what);
    md.extend_from_slice("* · ".as_bytes());
    md.extend_from_slice(shown_path(m.path.as_bytes(), root));
    md.extend_from_slice(format!(":{}", sym.line + 1).as_bytes());
    h.show_card(kind, &md, false);
}

fn index_lookup(hp: &H, name: &CStr) {
    let (weak, serial) = (Rc::downgrade(hp), hp.serial.get());
    let func = Box::new(move |_app, _tab, m: Option<&CodeMatch>, doc: Option<&CStr>, root: Option<&CStr>| {
        if let Some(h) = weak.upgrade().filter(|h| h.serial.get() == serial) {
            on_found(&h, m, doc, root);
        }
    });
    // SAFETY: the help's application and tab; a C string
    let found = unsafe { code_nav_find(hp.app, hp.tab, name.as_ptr(), Some(func)) } != 0;
    if !found && hp.asked.get() == CardKind::Help {
        hp.say_static(tr_static("No code information for this file type"));
    }
}

/// Only diagnostics to show at it: the card of them
fn show_diagnostics(h: &CodeHelp, it: &gtk4::TextIter, kind: CardKind, diagnostics: Vec<u8>) {
    h.hide();
    h.diagnostics.replace(Some(diagnostics.clone()));
    h.asked.set(kind);
    h.anchor_line.set(it.line());
    h.anchor_index.set(it.line_index());
    h.show_card(kind, &diagnostics, true);
}

/// Help for the identifier at it (from the keyboard, or under the mouse)
fn request_help(hp: &H, it: &gtk4::TextIter, kind: CardKind) {
    // SAFETY: the help's application and tab
    let diagnostics = unsafe { g::take(code_diag_at(hp.app, hp.tab, it.line(), it.line_index())) };
    if !hp.is_code() {
        if let Some(d) = diagnostics {
            show_diagnostics(hp, it, kind, d);
        } else if kind == CardKind::Help {
            hp.say_static(tr_static("No code information for this file type"));
        }
        return;
    }
    let line = line_text(it);
    let Some((ws, we)) = code_word_at(line.as_bytes(), it.line_index(), hp.lang()) else {
        if let Some(d) = diagnostics {
            // Only a problem here (punctuation, end of line)
            show_diagnostics(hp, it, kind, d);
        } else if kind == CardKind::Help {
            hp.say_static(tr_static("No identifier under the cursor"));
        }
        return;
    };
    hp.hide();
    hp.diagnostics.replace(diagnostics);
    hp.asked.set(kind);
    hp.word.replace(g::cstring(&line.as_bytes()[ws as usize..we as usize]));
    hp.anchor_line.set(it.line());
    hp.anchor_index.set(ws);
    let (weak, serial) = (Rc::downgrade(hp), hp.serial.get());
    let func = Box::new(move |_app, _tab, markdown: Option<&CStr>| {
        let Some(h) = weak.upgrade().filter(|h| h.serial.get() == serial) else { return };
        match markdown {
            Some(md) => h.show_card(h.asked.get(), md.to_bytes(), false),
            None => {
                let word = h.word.borrow().clone();
                index_lookup(&h, &word);
            }
        }
    });
    // SAFETY: the help's application and tab
    if unsafe { code_intel_hover(hp.app, hp.tab, hp.anchor_line.get(), ws, func) } == 0 {
        let word = hp.word.borrow().clone();
        index_lookup(hp, &word);
    }
}

/// Help card for the identifier at the cursor
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_help_show(_app: *mut AppData, tab: *mut EditorTab) {
    if let Some(h) = help_of(tab) {
        request_help(&h, &h.cursor(), CardKind::Help);
    }
}

// ---------------------------------------------------------------------------
// Signature help
// ---------------------------------------------------------------------------

fn on_signature(hp: &H, sig: Option<&LspSignature>) {
    let Some(sig) = sig.filter(|s| !s.label.is_empty()) else {
        let call = hp.call.borrow().clone();
        index_lookup(hp, &call);
        return;
    };
    let label = sig.label.as_bytes();
    let (s, e) = (sig.param_start, sig.param_end);
    let range = if s >= 0 && e >= s && e as usize <= label.len() { Some((s as usize, e as usize)) } else { None };
    if hp.is_emacs() {
        let line = match range {
            Some((s, e)) => bracketed(label, s, e),
            None => label.to_vec(),
        };
        hp.say(&g::cstring(&line));
        return;
    }
    let mut md = Vec::new();
    bold_parameter(&mut md, label, range);
    if sig.count > 1 {
        md.extend_from_slice(format!("  (1 of {})", sig.count).as_bytes());
    }
    if let Some(documentation) = &sig.documentation {
        md.extend_from_slice(b"\n\n");
        md.extend_from_slice(documentation.as_bytes());
    }
    hp.show_card(CardKind::Signature, &md, false);
}

/// Signature of the call at the cursor; explicit: asked by a key
fn request_signature(hp: &H, explicit: bool) {
    if !hp.is_code() {
        if explicit {
            hp.say_static(tr_static("No code information for this file type"));
        }
        return;
    }
    let it = hp.cursor();
    let line = line_text(&it);
    let index = it.line_index();
    let Some((ns, ne, arg)) = code_scan_call_at(line.as_bytes(), index, hp.lang()) else {
        hp.hide_kind(CardKind::Signature);
        if explicit {
            hp.say_static(tr_static("The cursor is not in a function call"));
        }
        return;
    };
    if hp.showing.get() != CardKind::Signature {
        hp.hide();
    }
    hp.serial.set(hp.serial.get().wrapping_add(1));
    hp.asked.set(CardKind::Signature);
    hp.call.replace(g::cstring(&line.as_bytes()[ns as usize..ne as usize]));
    hp.argument.set(arg);
    hp.anchor_line.set(it.line());
    hp.anchor_index.set(ns);
    let (weak, serial) = (Rc::downgrade(hp), hp.serial.get());
    let func = Box::new(move |_app, _tab, sig: Option<&LspSignature>| {
        if let Some(h) = weak.upgrade().filter(|h| h.serial.get() == serial) {
            on_signature(&h, sig);
        }
    });
    // SAFETY: the help's application and tab
    if unsafe { code_intel_signature(hp.app, hp.tab, hp.anchor_line.get(), index, func) } == 0 {
        let call = hp.call.borrow().clone();
        index_lookup(hp, &call);
    }
}

/// Signature help for the call at the cursor
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_help_signature(_app: *mut AppData, tab: *mut EditorTab) {
    if let Some(h) = help_of(tab) {
        request_signature(&h, true);
    }
}

fn schedule_signature(hp: &H) {
    if let Some(id) = hp.signature_timer.take() {
        id.remove();
    }
    let weak = Rc::downgrade(hp);
    let id = glib::timeout_add_local_once(Duration::from_millis(SIGNATURE_DELAY_MS), move || {
        if let Some(h) = weak.upgrade() {
            h.signature_timer.take();
            request_signature(&h, false);
        }
    });
    hp.signature_timer.replace(Some(id));
}

fn on_insert_text(hp: &H, text: &[u8], len: c_int) {
    if !hp.view().is_some_and(|v| v.has_focus()) {
        return;
    }
    let open_card = hp.showing.get() == CardKind::Signature || hp.asked.get() == CardKind::Signature;
    let c = text.first().copied().unwrap_or(0);
    // SAFETY: the help's application and tab; NULL or a C string
    let triggers = unsafe { g::cstr(code_intel_signature_triggers(hp.app, hp.tab)) }.unwrap_or_default();
    // strchr() finds the terminating NUL too
    let trigger = len == 1 && (c == 0 || triggers.contains(&c) || c == b')');
    if trigger {
        if c != b')' || open_card {
            schedule_signature(hp);
        }
    } else if open_card {
        schedule_signature(hp);
    }
}

fn on_cursor_moved(hp: &H) {
    // SAFETY: the help's tab
    if unsafe { (*hp.tab).view_passive } != 0 {
        return; // another view of the split file moved it
    }
    if hp.showing.get() == CardKind::Signature {
        schedule_signature(hp);
    } else if hp.showing.get() == CardKind::Help {
        // The keyboard card belongs to the place it was asked
        if hp.cursor().line() != hp.anchor_line.get() {
            hp.hide();
        }
    }
}

// ---------------------------------------------------------------------------
// Mouse, keys, focus
// ---------------------------------------------------------------------------

fn on_hover_timer(hp: &H) {
    // SAFETY: the help's tab
    let path = unsafe { g::cstr((*hp.tab).path) }.unwrap_or_default();
    if (!hp.is_code() && code_lint_source_name(path).is_none()) || hp.showing.get() == CardKind::Signature {
        return;
    }
    let Some(view) = hp.view() else { return };
    let (bx, by) = view.window_to_buffer_coords(gtk4::TextWindowType::Widget, hp.mouse_x.get() as c_int,
                                                hp.mouse_y.get() as c_int);
    let Some(it) = view.iter_at_location(bx, by) else { return };
    // Only over the text itself, not the empty space after a line
    let r = view.iter_location(&it);
    if bx < r.x() - 1 || bx > r.x() + r.width().max(8) + 1 {
        return;
    }
    let (wx, wy) = view.buffer_to_window_coords(gtk4::TextWindowType::Widget, r.x(), r.y());
    hp.mouse_rect.set((wx - 40, wy - 4, r.width() + 80, r.height() + 8));
    request_help(hp, &it, CardKind::Mouse);
}

fn on_motion(hp: &H, mods: gdk::ModifierType, x: f64, y: f64) {
    if hp.showing.get() == CardKind::Mouse || hp.asked.get() == CardKind::Mouse {
        let (rx, ry, rw, rh) = hp.mouse_rect.get();
        if x < rx as f64 || x > (rx + rw) as f64 || y < ry as f64 || y > (ry + rh) as f64 {
            hp.hide();
        }
    }
    hp.cancel_hover();
    hp.mouse_x.set(x);
    hp.mouse_y.set(y);
    let buttons = gdk::ModifierType::BUTTON1_MASK | gdk::ModifierType::BUTTON2_MASK | gdk::ModifierType::BUTTON3_MASK;
    if !mods.intersects(buttons) && hp.showing.get() != CardKind::Mouse {
        let weak = Rc::downgrade(hp);
        let id = glib::timeout_add_local_once(Duration::from_millis(HOVER_DELAY_MS), move || {
            if let Some(h) = weak.upgrade() {
                h.hover_timer.take();
                on_hover_timer(&h);
            }
        });
        hp.hover_timer.replace(Some(id));
    }
}

fn is_modifier(keyval: c_uint) -> bool {
    matches!(keyval as c_int,
             gdkffi::GDK_KEY_Shift_L | gdkffi::GDK_KEY_Shift_R | gdkffi::GDK_KEY_Control_L | gdkffi::GDK_KEY_Control_R
             | gdkffi::GDK_KEY_Alt_L | gdkffi::GDK_KEY_Alt_R | gdkffi::GDK_KEY_Meta_L | gdkffi::GDK_KEY_Meta_R
             | gdkffi::GDK_KEY_Super_L | gdkffi::GDK_KEY_Super_R | gdkffi::GDK_KEY_ISO_Level3_Shift
             | gdkffi::GDK_KEY_Caps_Lock)
}

/// A key reached the tab (before the mode): help cards close, Escape
/// closes the signature card too
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_help_on_key(tab: *mut EditorTab, keyval: c_uint) {
    let Some(h) = help_of(tab) else { return };
    h.cancel_hover();
    if is_modifier(keyval) {
        return;
    }
    let (showing, asked) = (h.showing.get(), h.asked.get());
    if (keyval as c_int == gdkffi::GDK_KEY_Escape || showing == CardKind::Help || showing == CardKind::Mouse
        || asked == CardKind::Help || asked == CardKind::Mouse)
       && (showing != CardKind::None || asked != CardKind::None)
    {
        h.hide();
    }
}

/// Stop following tab's buffer (shared by a split view): the tab is closing
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_help_detach(tab: *mut EditorTab) {
    let Some(view) = view_of(tab) else { return };
    let Some(h) = help_of_view(&view) else { return };
    if let Some(id) = h.destroy_handler.take() {
        view.disconnect(id);
    }
    h.view_destroyed();
    code_highlight_detach(tab);
}

/// Install the mouse, key and buffer handlers on a new tab (once); message
/// shows one-line messages of the tab's mode
///
/// # Safety
/// `app` is the application's data; `tab` NULL or an editor tab.
pub unsafe extern "C" fn code_help_attach(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) {
    let Some(view) = view_of(tab) else { return };
    if help_of_view(&view).is_some() {
        return;
    }
    let buffer = buffer_of(tab);
    let h: H = Rc::new(CodeHelp {
        app,
        tab,
        message,
        card: RefCell::new(None),
        showing: Cell::new(CardKind::None),
        asked: Cell::new(CardKind::None),
        serial: Cell::new(0),
        anchor_line: Cell::new(0),
        anchor_index: Cell::new(0),
        word: RefCell::new(CString::default()),
        call: RefCell::new(CString::default()),
        argument: Cell::new(0),
        mouse_rect: Cell::new((0, 0, 0, 0)),
        mouse_x: Cell::new(0.0),
        mouse_y: Cell::new(0.0),
        hover_timer: RefCell::new(None),
        signature_timer: RefCell::new(None),
        diagnostics: RefCell::new(None),
        buffer: buffer.downgrade(),
        buffer_handlers: RefCell::new(Vec::new()),
        destroy_handler: RefCell::new(None),
    });
    view.set_data(HELP_KEY, h.clone());
    let weak: Weak<CodeHelp> = Rc::downgrade(&h);
    let id = view.connect_destroy(glib::clone!(#[strong] weak, move |_| {
        if let Some(h) = weak.upgrade() {
            h.view_destroyed();
        }
    }));
    h.destroy_handler.replace(Some(id));

    let motion = gtk4::EventControllerMotion::new();
    motion.connect_motion(glib::clone!(#[strong] weak, move |ctrl, x, y| {
        if let Some(h) = weak.upgrade() {
            on_motion(&h, ctrl.current_event_state(), x, y);
        }
    }));
    motion.connect_leave(glib::clone!(#[strong] weak, move |_| {
        if let Some(h) = weak.upgrade() {
            h.cancel_hover();
            h.hide_kind(CardKind::Mouse);
        }
    }));
    view.add_controller(motion);

    let press = gtk4::GestureClick::new();
    press.set_button(0);
    press.set_propagation_phase(gtk4::PropagationPhase::Capture);
    press.connect_pressed(glib::clone!(#[strong] weak, move |_, _, _, _| {
        if let Some(h) = weak.upgrade() {
            h.cancel_hover();
            h.hide_kind(CardKind::Mouse);
            h.hide_kind(CardKind::Help);
        }
    }));
    view.add_controller(press);

    let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
    scroll.connect_scroll(glib::clone!(#[strong] weak, move |_, _, _| {
        if let Some(h) = weak.upgrade() {
            h.cancel_hover();
            if h.showing.get() != CardKind::None {
                h.hide();
            }
        }
        glib::Propagation::Proceed
    }));
    view.add_controller(scroll);

    let focus = gtk4::EventControllerFocus::new();
    focus.connect_leave(glib::clone!(#[strong] weak, move |_| {
        if let Some(h) = weak.upgrade() {
            h.cancel_hover();
            h.hide();
        }
    }));
    view.add_controller(focus);

    // Before the default handler (the C ran after it): it only starts a
    // timer, and gtk4-rs gives the text with its length here
    let inserted = buffer.connect_insert_text(glib::clone!(#[strong] weak, move |_, _, text| {
        if let Some(h) = weak.upgrade() {
            on_insert_text(&h, text.as_bytes(), text.len() as c_int);
        }
    }));
    let deleted = buffer.connect_local("delete-range", true, glib::clone!(#[strong] weak, move |_| {
        if let Some(h) = weak.upgrade().filter(|h| h.showing.get() == CardKind::Signature) {
            schedule_signature(&h);
        }
        None
    }));
    let moved = buffer.connect_cursor_position_notify(glib::clone!(#[strong] weak, move |_| {
        if let Some(h) = weak.upgrade() {
            on_cursor_moved(&h);
        }
    }));
    h.buffer_handlers.replace(vec![inserted, deleted, moved]);
    code_highlight_attach(app, tab);
}
