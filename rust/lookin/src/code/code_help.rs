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
//!
//! Written on the C API of GTK, as the C was.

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
use crate::gettext::tr_static;
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::graphene::ffi as graphene;
use gtk4::pango::ffi as pango;
use std::cell::Cell;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const HOVER_DELAY_MS: c_uint = 800;
const SIGNATURE_DELAY_MS: c_uint = 120;
const CARD_MAX_WIDTH: c_int = 620;
const CARD_MIN_WIDTH: c_int = 160;
const CARD_MAX_HEIGHT: c_int = 320;
const HELP_KEY: &CStr = c"code-help";
use crate::core::app_types::{EDITOR_MODE_EMACS, EDITOR_MODE_ORGMODE};

#[derive(Clone, Copy, PartialEq, Eq)]
enum CardKind {
    None,
    Help,  // asked from the keyboard
    Mouse, // mouse rest
    Signature,
}

struct CodeHelp {
    app: *mut AppData,
    tab: *mut EditorTab,
    message: CodeNavMessageFunc,
    popover: *mut Widget,
    scroll: *mut Widget,
    text: *mut Widget,
    showing: CardKind,     // card on screen
    asked: CardKind,       // kind of the latest request
    serial: c_uint,        // of the latest request: older answers are dropped
    anchor_line: c_int,    // where the card points (word start)
    anchor_index: c_int,
    word: *mut c_char,     // identifier of a help request
    call: *mut c_char,     // function of a signature request
    argument: c_int,       // argument under the cursor in that call
    mouse_rect: gdk::GdkRectangle, // word under the mouse (widget coordinates)
    mouse_x: c_double,
    mouse_y: c_double,
    hover_timer: c_uint,
    signature_timer: c_uint,
    diagnostics: *mut c_char, // diagnostics at the place of the help request (Markdown), or NULL
}

unsafe fn help_of(tab: *mut EditorTab) -> *mut CodeHelp {
    if tab.is_null() || (*tab).view.is_null() {
        return null_mut();
    }
    gobject::g_object_get_data((*tab).view.cast(), HELP_KEY.as_ptr()).cast()
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

unsafe fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css(c"popover.code-help > contents { background-color: @bg_raised; padding: 0; border: 1px solid @border_strong; border-radius: 4px; }popover.code-help textview, popover.code-help textview text { background-color: @bg_raised; color: @fg; }".as_ptr());
}

unsafe fn message(h: &CodeHelp, text: *const c_char) {
    if let Some(f) = h.message {
        f(h.tab, text);
    }
}

// ---------------------------------------------------------------------------
// The card
// ---------------------------------------------------------------------------

/// Close any card of the tab
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_help_hide(tab: *mut EditorTab) {
    let h = help_of(tab);
    if h.is_null() {
        return;
    }
    let h = &mut *h;
    h.asked = CardKind::None;
    h.serial = h.serial.wrapping_add(1);
    if !h.popover.is_null() && h.showing != CardKind::None {
        gtk::gtk_popover_popdown(h.popover.cast());
    }
    h.showing = CardKind::None;
}

unsafe fn hide_kind(h: *mut CodeHelp, kind: CardKind) {
    if (*h).showing == kind || (*h).asked == kind {
        code_help_hide((*h).tab);
    }
}

unsafe fn ensure_popover(h: &mut CodeHelp) {
    if !h.popover.is_null() {
        return;
    }
    ensure_css();
    h.popover = gtk::gtk_popover_new();
    gtk::gtk_widget_add_css_class(h.popover, c"code-help".as_ptr());
    gtk::gtk_popover_set_autohide(h.popover.cast(), FALSE);
    gtk::gtk_popover_set_has_arrow(h.popover.cast(), FALSE);
    gtk::gtk_popover_set_position(h.popover.cast(), gtk::GTK_POS_TOP);
    gtk::gtk_widget_set_can_focus(h.popover, FALSE);
    // Not the text view: GtkTextView only accepts its own children
    gtk::gtk_widget_set_parent(h.popover, (*h.tab).container);
    h.scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(h.scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_propagate_natural_height(h.scroll.cast(), TRUE);
    gtk::gtk_scrolled_window_set_max_content_height(h.scroll.cast(), CARD_MAX_HEIGHT);
    h.text = gtk::gtk_text_view_new();
    let tv: *mut gtk::GtkTextView = h.text.cast();
    gtk::gtk_text_view_set_editable(tv, FALSE);
    gtk::gtk_text_view_set_cursor_visible(tv, FALSE);
    gtk::gtk_text_view_set_wrap_mode(tv, gtk::GTK_WRAP_WORD_CHAR);
    gtk::gtk_text_view_set_left_margin(tv, 10);
    gtk::gtk_text_view_set_right_margin(tv, 10);
    gtk::gtk_text_view_set_top_margin(tv, 6);
    gtk::gtk_text_view_set_bottom_margin(tv, 6);
    gtk::gtk_widget_set_can_focus(h.text, FALSE);
    gtk::gtk_scrolled_window_set_child(h.scroll.cast(), h.text);
    gtk::gtk_popover_set_child(h.popover.cast(), h.scroll);
}

/// Width for the longest rendered line of the card (the text wraps beyond)
unsafe fn card_width(h: &CodeHelp, buf: *mut gtk::GtkTextBuffer) -> c_int {
    let mut longest = 0;
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_start_iter(buf, &mut it);
    loop {
        let mut e = it;
        if gtk::gtk_text_iter_ends_line(&e) == FALSE {
            gtk::gtk_text_iter_forward_to_line_end(&mut e);
        }
        longest = longest.max(gtk::gtk_text_iter_get_line_offset(&e));
        if gtk::gtk_text_iter_forward_line(&mut it) == FALSE {
            break;
        }
    }
    let ctx = gtk::gtk_widget_get_pango_context(h.text);
    let m = pango::pango_context_get_metrics(ctx, null(), null_mut());
    let char_w = pango::pango_font_metrics_get_approximate_char_width(m) / pango::PANGO_SCALE;
    pango::pango_font_metrics_unref(m);
    // Code blocks use a wider monospace font and an indent
    (longest * char_w.max(6) * 13 / 10 + 48).clamp(CARD_MIN_WIDTH, CARD_MAX_WIDTH)
}

/// Headings of server documentation as bold lines: a card is small
unsafe fn flatten_headings(markdown: &[u8]) -> Vec<u8> {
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

fn cstring(v: Vec<u8>) -> std::ffi::CString {
    // The bytes come from C strings: no NUL inside
    std::ffi::CString::new(v).unwrap_or_default()
}

unsafe fn show_card(hp: *mut CodeHelp, kind: CardKind, markdown_in: *const c_char) {
    let h = &mut *hp;
    if markdown_in.is_null() || *markdown_in == 0 || (*h.tab).view.is_null()
       || gtk::gtk_widget_get_mapped((*h.tab).view) == FALSE
    {
        return;
    }
    let mut markdown = flatten_headings(CStr::from_ptr(markdown_in).to_bytes());
    if (kind == CardKind::Help || kind == CardKind::Mouse) && !h.diagnostics.is_null()
       && markdown_in as *const c_char != h.diagnostics as *const c_char
    {
        // Problems first, like VS Code
        let mut both = CStr::from_ptr(h.diagnostics).to_bytes().to_vec();
        both.extend_from_slice(b"\n\n---\n\n");
        both.extend_from_slice(&markdown);
        markdown = both;
    }
    let markdown = cstring(markdown);
    ensure_popover(h);
    let buf = gtk::gtk_text_view_get_buffer(h.text.cast());
    ensure_markdown_tags(&gtk4::glib::translate::from_glib_none(buf));
    gtk::gtk_text_buffer_set_text(buf, c"".as_ptr(), 0);
    render_markdown_to_buffer(&gtk4::glib::translate::from_glib_none(buf), None, markdown.to_bytes(), None, false, None, 0);
    // No empty line at the end
    let mut end: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_end_iter(buf, &mut end);
    let mut back = end;
    while gtk::gtk_text_iter_backward_char(&mut back) != FALSE
          && gffi::g_unichar_isspace(gtk::gtk_text_iter_get_char(&back)) != FALSE
    {}
    if gtk::gtk_text_iter_is_start(&back) == FALSE || gffi::g_unichar_isspace(gtk::gtk_text_iter_get_char(&back)) == FALSE {
        gtk::gtk_text_iter_forward_char(&mut back);
    }
    gtk::gtk_text_buffer_delete(buf, &mut back, &mut end);
    // Nor at the start (block gaps)
    let mut start: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_start_iter(buf, &mut start);
    let mut first = start;
    while gtk::gtk_text_iter_is_end(&first) == FALSE && gtk::gtk_text_iter_get_char(&first) == '\n' as u32 {
        gtk::gtk_text_iter_forward_char(&mut first);
    }
    gtk::gtk_text_buffer_delete(buf, &mut start, &mut first);
    gtk::gtk_widget_set_size_request(h.scroll, card_width(h, buf), -1);

    let view: *mut gtk::GtkTextView = (*h.tab).view.cast();
    let tbuf = (*h.tab).buffer;
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    let lines = gtk::gtk_text_buffer_get_line_count(tbuf);
    gtk::gtk_text_buffer_get_iter_at_line(tbuf, &mut it, h.anchor_line.clamp(0, lines - 1));
    let mut eol = it;
    if gtk::gtk_text_iter_ends_line(&eol) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut eol);
    }
    gtk::gtk_text_iter_set_line_index(&mut it, h.anchor_index.clamp(0, gtk::gtk_text_iter_get_line_index(&eol)));
    let mut r: gdk::GdkRectangle = std::mem::zeroed();
    gtk::gtk_text_view_get_iter_location(view, &it, &mut r);
    let (mut wx, mut wy) = (0, 0);
    gtk::gtk_text_view_buffer_to_window_coords(view, gtk::GTK_TEXT_WINDOW_WIDGET, r.x, r.y, &mut wx, &mut wy);
    let in_view = graphene::graphene_point_t { x: wx as f32, y: wy as f32 };
    let mut in_parent = graphene::graphene_point_t { x: 0.0, y: 0.0 };
    if gtk::gtk_widget_compute_point((*h.tab).view, (*h.tab).container, &in_view, &mut in_parent) == FALSE {
        return;
    }
    let at = gdk::GdkRectangle { x: in_parent.x as c_int, y: in_parent.y as c_int, width: r.width.max(1),
                                 height: r.height.max(1) };
    gtk::gtk_popover_set_pointing_to(h.popover.cast(), &at);
    h.showing = kind;
    gtk::gtk_popover_popup(h.popover.cast());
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

/// The C string as bytes ("" for NULL)
unsafe fn bytes<'a>(s: *const c_char) -> &'a [u8] {
    if s.is_null() {
        b""
    } else {
        CStr::from_ptr(s).to_bytes()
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

unsafe fn shown_path<'a>(path: &'a [u8], root: *const c_char) -> &'a [u8] {
    let root = bytes(root);
    let n = root.len();
    if n > 0 && path.len() > n && path.starts_with(root) && path[n] == b'/' {
        return &path[n + 1..];
    }
    path
}

unsafe extern "C" fn on_found(_app: *mut AppData, tab: *mut EditorTab, m: *const CodeMatch, doc: *const c_char,
                              root: *const c_char, data: *mut c_void) {
    let hp = help_of(tab);
    if hp.is_null() || data as usize as c_uint != (*hp).serial {
        return;
    }
    let h = &mut *hp;
    if h.asked == CardKind::Signature {
        if m.is_null() {
            hide_kind(hp, CardKind::Signature);
            return;
        }
        let sym = &*(*m).symbol;
        let sig = match &sym.signature {
            Some(s) => s.as_bytes().to_vec(),
            None => clean_declaration(sym.text.as_bytes()),
        };
        let sig_c = cstring(sig.clone());
        let (mut s, mut e) = (-1, -1);
        code_scan_parameter_range(sig_c.as_ptr(), h.argument, &mut s, &mut e);
        let range = if s >= 0 { Some((s as usize, e as usize)) } else { None };
        if (*tab).mode == EDITOR_MODE_EMACS || (*tab).mode == EDITOR_MODE_ORGMODE {
            let line = match range {
                Some((s, e)) => bracketed(&sig, s, e),
                None => sig,
            };
            let line = cstring(line);
            message(h, line.as_ptr());
        } else {
            let mut md = Vec::new();
            bold_parameter(&mut md, &sig, range);
            if !doc.is_null() {
                md.extend_from_slice(b"\n\n");
                append_escaped(&mut md, bytes(doc));
            }
            let md = cstring(md);
            show_card(hp, CardKind::Signature, md.as_ptr());
        }
        return;
    }
    let kind = h.asked;
    if m.is_null() && !h.diagnostics.is_null() {
        show_card(hp, kind, h.diagnostics);
        return;
    }
    if m.is_null() {
        if kind == CardKind::Help && h.message.is_some() {
            let msg = gffi::g_strdup_printf(tr_static("No information found for %s"), h.word);
            message(h, msg);
            gffi::g_free(msg.cast());
        }
        return;
    }
    // Like VS Code: the declaration, its documentation, then what and where
    let sym = &*(*m).symbol;
    let mut md = b"```\n".to_vec();
    match &sym.signature {
        Some(s) => md.extend_from_slice(s.as_bytes()),
        None => md.extend_from_slice(&clean_declaration(sym.text.as_bytes())),
    }
    md.extend_from_slice(b"\n```\n\n");
    if !doc.is_null() {
        append_escaped(&mut md, bytes(doc));
        md.extend_from_slice(b"\n\n");
    }
    let kind_name = code_symbol_kind_name(sym.kind).as_ptr();
    // TRANSLATORS: %s is a symbol kind, e.g. "function"
    let what = if sym.declaration {
        gffi::g_strdup_printf(tr_static("%s declaration"), kind_name)
    } else {
        gffi::g_strdup(kind_name)
    };
    let tail = gffi::g_strdup_printf(c"*%s* · %s:%d".as_ptr(), what,
                                     cstring(shown_path(bytes((*m).path), root).to_vec()).as_ptr(), sym.line + 1);
    md.extend_from_slice(bytes(tail));
    gffi::g_free(tail.cast());
    gffi::g_free(what.cast());
    let md = cstring(md);
    show_card(hp, kind, md.as_ptr());
}

unsafe fn index_lookup(h: *mut CodeHelp, name: *const c_char) {
    if code_nav_find((*h).app, (*h).tab, name, Some(on_found), (*h).serial as usize as *mut c_void) == FALSE
       && (*h).asked == CardKind::Help
    {
        message(&*h, tr_static("No code information for this file type"));
    }
}

unsafe extern "C" fn on_hover(_app: *mut AppData, tab: *mut EditorTab, markdown: *const c_char, data: *mut c_void) {
    let h = help_of(tab);
    if h.is_null() || data as usize as c_uint != (*h).serial {
        return;
    }
    if !markdown.is_null() {
        show_card(h, (*h).asked, markdown);
    } else {
        index_lookup(h, (*h).word);
    }
}

/// Only diagnostics to show at it: the card of them
unsafe fn show_diagnostics(hp: *mut CodeHelp, it: &gtk::GtkTextIter, kind: CardKind, diagnostics: *mut c_char) {
    code_help_hide((*hp).tab);
    let h = &mut *hp;
    gffi::g_free(h.diagnostics.cast());
    h.diagnostics = diagnostics;
    h.asked = kind;
    h.anchor_line = gtk::gtk_text_iter_get_line(it);
    h.anchor_index = gtk::gtk_text_iter_get_line_index(it);
    show_card(hp, kind, diagnostics);
}

/// Help for the identifier at it (from the keyboard, or under the mouse)
unsafe fn request_help(hp: *mut CodeHelp, it: &gtk::GtkTextIter, kind: CardKind) {
    let diagnostics = code_diag_at((*hp).app, (*hp).tab, gtk::gtk_text_iter_get_line(it),
                                   gtk::gtk_text_iter_get_line_index(it));
    if code_nav_is_code((*hp).tab) == FALSE {
        if !diagnostics.is_null() {
            show_diagnostics(hp, it, kind, diagnostics);
            return;
        }
        if kind == CardKind::Help {
            message(&*hp, tr_static("No code information for this file type"));
        }
        return;
    }
    let mut s = *it;
    gtk::gtk_text_iter_set_line_offset(&mut s, 0);
    let mut e = s;
    if gtk::gtk_text_iter_ends_line(&e) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut e);
    }
    let line = gtk::gtk_text_iter_get_slice(&s, &e);
    let (mut ws, mut we) = (0, 0);
    let lang = code_lang_from_name(crate::glib::cstr((*(*hp).tab).path).unwrap_or_default());
    if !code_word_at(crate::glib::cstr(line).unwrap_or_default(), gtk::gtk_text_iter_get_line_index(it), lang).map(|(s, e)| { ws = s; we = e; }).is_some() {
        gffi::g_free(line.cast());
        if !diagnostics.is_null() {
            // Only a problem here (punctuation, end of line)
            show_diagnostics(hp, it, kind, diagnostics);
            return;
        }
        if kind == CardKind::Help {
            message(&*hp, tr_static("No identifier under the cursor"));
        }
        return;
    }
    code_help_hide((*hp).tab);
    let h = &mut *hp;
    gffi::g_free(h.diagnostics.cast());
    h.diagnostics = diagnostics;
    h.asked = kind;
    gffi::g_free(h.word.cast());
    h.word = gffi::g_strndup(line.add(ws as usize), (we - ws) as usize);
    h.anchor_line = gtk::gtk_text_iter_get_line(it);
    h.anchor_index = ws;
    gffi::g_free(line.cast());
    if code_intel_hover(h.app, h.tab, h.anchor_line, ws, Some(on_hover), h.serial as usize as *mut c_void) == FALSE {
        index_lookup(hp, (*hp).word);
    }
}

/// Help card for the identifier at the cursor
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_help_show(_app: *mut AppData, tab: *mut EditorTab) {
    let h = help_of(tab);
    if h.is_null() {
        return;
    }
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut it, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    request_help(h, &it, CardKind::Help);
}

// ---------------------------------------------------------------------------
// Signature help
// ---------------------------------------------------------------------------

unsafe extern "C" fn on_signature(_app: *mut AppData, tab: *mut EditorTab, sig: *const c_void, data: *mut c_void) {
    let hp = help_of(tab);
    if hp.is_null() || data as usize as c_uint != (*hp).serial {
        return;
    }
    let sig = sig as *const LspSignature;
    if sig.is_null() || *(*sig).label == 0 {
        index_lookup(hp, (*hp).call);
        return;
    }
    let sig = &*sig;
    let label = bytes(sig.label);
    let (s, e) = (sig.param_start, sig.param_end);
    let range = if s >= 0 && e >= s && e as usize <= label.len() { Some((s as usize, e as usize)) } else { None };
    if (*tab).mode == EDITOR_MODE_EMACS || (*tab).mode == EDITOR_MODE_ORGMODE {
        let line = match range {
            Some((s, e)) => bracketed(label, s, e),
            None => label.to_vec(),
        };
        let line = cstring(line);
        message(&*hp, line.as_ptr());
        return;
    }
    let mut md = Vec::new();
    bold_parameter(&mut md, label, range);
    if sig.count > 1 {
        md.extend_from_slice(format!("  (1 of {})", sig.count).as_bytes());
    }
    if !sig.documentation.is_null() {
        md.extend_from_slice(b"\n\n");
        md.extend_from_slice(bytes(sig.documentation));
    }
    let md = cstring(md);
    show_card(hp, CardKind::Signature, md.as_ptr());
}

/// Signature of the call at the cursor; explicit: asked by a key
unsafe fn request_signature(hp: *mut CodeHelp, explicit: bool) {
    let tab = (*hp).tab;
    if code_nav_is_code(tab) == FALSE {
        if explicit {
            message(&*hp, tr_static("No code information for this file type"));
        }
        return;
    }
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut it, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    let mut s = it;
    gtk::gtk_text_iter_set_line_offset(&mut s, 0);
    let mut e = s;
    if gtk::gtk_text_iter_ends_line(&e) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut e);
    }
    let line = gtk::gtk_text_iter_get_slice(&s, &e);
    let index = gtk::gtk_text_iter_get_line_index(&it);
    let (mut ns, mut ne, mut arg) = (0, 0, 0);
    let lang = code_lang_from_name(crate::glib::cstr((*tab).path).unwrap_or_default());
    if code_scan_call_at(line, -1, index, lang, &mut ns, &mut ne, &mut arg) == FALSE {
        gffi::g_free(line.cast());
        hide_kind(hp, CardKind::Signature);
        if explicit {
            message(&*hp, tr_static("The cursor is not in a function call"));
        }
        return;
    }
    if (*hp).showing != CardKind::Signature {
        code_help_hide(tab);
    }
    let h = &mut *hp;
    h.serial = h.serial.wrapping_add(1);
    h.asked = CardKind::Signature;
    gffi::g_free(h.call.cast());
    h.call = gffi::g_strndup(line.add(ns as usize), (ne - ns) as usize);
    h.argument = arg;
    h.anchor_line = gtk::gtk_text_iter_get_line(&it);
    h.anchor_index = ns;
    gffi::g_free(line.cast());
    if code_intel_signature(h.app, tab, h.anchor_line, index, Some(on_signature), h.serial as usize as *mut c_void) == FALSE {
        index_lookup(hp, (*hp).call);
    }
}

/// Signature help for the call at the cursor
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_help_signature(_app: *mut AppData, tab: *mut EditorTab) {
    let h = help_of(tab);
    if !h.is_null() {
        request_signature(h, true);
    }
}

unsafe extern "C" fn on_signature_timer(data: *mut c_void) -> Gboolean {
    let h: *mut CodeHelp = data.cast();
    (*h).signature_timer = 0;
    request_signature(h, false);
    gffi::G_SOURCE_REMOVE
}

unsafe fn schedule_signature(h: *mut CodeHelp) {
    if (*h).signature_timer != 0 {
        gffi::g_source_remove((*h).signature_timer);
    }
    (*h).signature_timer = gffi::g_timeout_add(SIGNATURE_DELAY_MS, Some(on_signature_timer), h.cast());
}

unsafe extern "C" fn on_insert_text(_buffer: *mut gtk::GtkTextBuffer, _at: *mut gtk::GtkTextIter, text: *mut c_char,
                                    len: c_int, data: *mut c_void) {
    let h: *mut CodeHelp = data.cast();
    let view = (*(*h).tab).view;
    if view.is_null() || gtk::gtk_widget_has_focus(view) == FALSE {
        return;
    }
    let open_card = (*h).showing == CardKind::Signature || (*h).asked == CardKind::Signature;
    let c = *text as u8;
    // strchr() finds the terminating NUL too
    let trigger = len == 1 && (c == 0 || bytes(code_intel_signature_triggers((*h).app, (*h).tab)).contains(&c) || c == b')');
    if trigger {
        if c != b')' || open_card {
            schedule_signature(h);
        }
    } else if open_card {
        schedule_signature(h);
    }
}

unsafe extern "C" fn on_delete_range(_buffer: *mut gtk::GtkTextBuffer, _s: *mut gtk::GtkTextIter,
                                     _e: *mut gtk::GtkTextIter, data: *mut c_void) {
    let h: *mut CodeHelp = data.cast();
    if (*h).showing == CardKind::Signature {
        schedule_signature(h);
    }
}

unsafe extern "C" fn on_cursor_moved(_buffer: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    let h: *mut CodeHelp = data.cast();
    let tab = (*h).tab;
    if (*tab).view_passive != FALSE {
        return; // another view of the split file moved it
    }
    if (*h).showing == CardKind::Signature {
        schedule_signature(h);
    } else if (*h).showing == CardKind::Help {
        // The keyboard card belongs to the place it was asked
        let mut it: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut it, gtk::gtk_text_buffer_get_insert((*tab).buffer));
        if gtk::gtk_text_iter_get_line(&it) != (*h).anchor_line {
            code_help_hide(tab);
        }
    }
}

// ---------------------------------------------------------------------------
// Mouse, keys, focus
// ---------------------------------------------------------------------------

unsafe fn cancel_hover(h: *mut CodeHelp) {
    if (*h).hover_timer != 0 {
        gffi::g_source_remove((*h).hover_timer);
        (*h).hover_timer = 0;
    }
}

unsafe extern "C" fn on_hover_timer(data: *mut c_void) -> Gboolean {
    let hp: *mut CodeHelp = data.cast();
    let h = &mut *hp;
    h.hover_timer = 0;
    if (code_nav_is_code(h.tab) == FALSE && code_lint_source_name((*h.tab).path).is_null())
       || h.showing == CardKind::Signature
    {
        return gffi::G_SOURCE_REMOVE;
    }
    let view: *mut gtk::GtkTextView = (*h.tab).view.cast();
    let (mut bx, mut by) = (0, 0);
    gtk::gtk_text_view_window_to_buffer_coords(view, gtk::GTK_TEXT_WINDOW_WIDGET, h.mouse_x as c_int,
                                               h.mouse_y as c_int, &mut bx, &mut by);
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    if gtk::gtk_text_view_get_iter_at_location(view, &mut it, bx, by) == FALSE {
        return gffi::G_SOURCE_REMOVE;
    }
    // Only over the text itself, not the empty space after a line
    let mut r: gdk::GdkRectangle = std::mem::zeroed();
    gtk::gtk_text_view_get_iter_location(view, &it, &mut r);
    if bx < r.x - 1 || bx > r.x + r.width.max(8) + 1 {
        return gffi::G_SOURCE_REMOVE;
    }
    let (mut wx, mut wy) = (0, 0);
    gtk::gtk_text_view_buffer_to_window_coords(view, gtk::GTK_TEXT_WINDOW_WIDGET, r.x, r.y, &mut wx, &mut wy);
    h.mouse_rect = gdk::GdkRectangle { x: wx - 40, y: wy - 4, width: r.width + 80, height: r.height + 8 };
    request_help(hp, &it, CardKind::Mouse);
    gffi::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_motion(ctrl: *mut gtk::GtkEventControllerMotion, x: c_double, y: c_double, data: *mut c_void) {
    let h: *mut CodeHelp = data.cast();
    let mods = gtk::gtk_event_controller_get_current_event_state(ctrl.cast());
    if (*h).showing == CardKind::Mouse || (*h).asked == CardKind::Mouse {
        let r = (*h).mouse_rect;
        if x < r.x as c_double || x > (r.x + r.width) as c_double || y < r.y as c_double
           || y > (r.y + r.height) as c_double
        {
            code_help_hide((*h).tab);
        }
    }
    cancel_hover(h);
    (*h).mouse_x = x;
    (*h).mouse_y = y;
    if mods & (gdk::GDK_BUTTON1_MASK | gdk::GDK_BUTTON2_MASK | gdk::GDK_BUTTON3_MASK) == 0
       && (*h).showing != CardKind::Mouse
    {
        (*h).hover_timer = gffi::g_timeout_add(HOVER_DELAY_MS, Some(on_hover_timer), h.cast());
    }
}

unsafe extern "C" fn on_leave(_ctrl: *mut gtk::GtkEventControllerMotion, data: *mut c_void) {
    let h: *mut CodeHelp = data.cast();
    cancel_hover(h);
    hide_kind(h, CardKind::Mouse);
}

unsafe extern "C" fn on_press(_gesture: *mut gtk::GtkGestureClick, _n: c_int, _x: c_double, _y: c_double,
                              data: *mut c_void) {
    let h: *mut CodeHelp = data.cast();
    cancel_hover(h);
    hide_kind(h, CardKind::Mouse);
    hide_kind(h, CardKind::Help);
}

unsafe extern "C" fn on_scroll(_ctrl: *mut gtk::GtkEventControllerScroll, _dx: c_double, _dy: c_double,
                               data: *mut c_void) -> Gboolean {
    let h: *mut CodeHelp = data.cast();
    cancel_hover(h);
    if (*h).showing != CardKind::None {
        code_help_hide((*h).tab);
    }
    FALSE
}

fn is_modifier(keyval: c_uint) -> bool {
    matches!(keyval as c_int,
             gdk::GDK_KEY_Shift_L | gdk::GDK_KEY_Shift_R | gdk::GDK_KEY_Control_L | gdk::GDK_KEY_Control_R
             | gdk::GDK_KEY_Alt_L | gdk::GDK_KEY_Alt_R | gdk::GDK_KEY_Meta_L | gdk::GDK_KEY_Meta_R
             | gdk::GDK_KEY_Super_L | gdk::GDK_KEY_Super_R | gdk::GDK_KEY_ISO_Level3_Shift | gdk::GDK_KEY_Caps_Lock)
}

/// A key reached the tab (before the mode): help cards close, Escape
/// closes the signature card too
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_help_on_key(tab: *mut EditorTab, keyval: c_uint) {
    let h = help_of(tab);
    if h.is_null() {
        return;
    }
    cancel_hover(h);
    if is_modifier(keyval) {
        return;
    }
    let h = &*h;
    if (keyval as c_int == gdk::GDK_KEY_Escape || h.showing == CardKind::Help || h.showing == CardKind::Mouse
        || h.asked == CardKind::Help || h.asked == CardKind::Mouse)
       && (h.showing != CardKind::None || h.asked != CardKind::None)
    {
        code_help_hide(h.tab);
    }
}

unsafe extern "C" fn on_focus_leave(_ctrl: *mut gtk::GtkEventControllerFocus, data: *mut c_void) {
    let h: *mut CodeHelp = data.cast();
    cancel_hover(h);
    code_help_hide((*h).tab);
}

unsafe extern "C" fn on_view_destroy(_view: *mut Widget, data: *mut c_void) {
    let h: *mut CodeHelp = data.cast();
    cancel_hover(h);
    if (*h).signature_timer != 0 {
        gffi::g_source_remove((*h).signature_timer);
    }
    (*h).signature_timer = 0;
    if !(*h).popover.is_null() {
        gtk::gtk_widget_unparent((*h).popover);
        (*h).popover = null_mut();
    }
    gobject::g_signal_handlers_disconnect_matched((*(*h).tab).buffer.cast(), gobject::G_SIGNAL_MATCH_DATA, 0, 0,
                                                  null_mut(), null_mut(), h.cast());
}

type DestroyHandler = unsafe extern "C" fn(*mut Widget, *mut c_void);

/// Stop following tab's buffer (shared by a split view): the tab is closing
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_help_detach(tab: *mut EditorTab) {
    let h = help_of(tab);
    if h.is_null() {
        return;
    }
    gobject::g_signal_handlers_disconnect_matched((*tab).view.cast(),
                                                  gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA, 0, 0,
                                                  null_mut(), on_view_destroy as DestroyHandler as *mut c_void,
                                                  h.cast());
    on_view_destroy((*tab).view, h.cast());
    code_highlight_detach(tab);
}

unsafe extern "C" fn help_free(p: *mut c_void) {
    let h = Box::from_raw(p as *mut CodeHelp);
    gffi::g_free(h.word.cast());
    gffi::g_free(h.call.cast());
    gffi::g_free(h.diagnostics.cast());
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void, after: bool) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None,
                                   if after { gobject::G_CONNECT_AFTER } else { 0 });
}

type MotionHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerMotion, c_double, c_double, *mut c_void);
type LeaveHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerMotion, *mut c_void);
type PressHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, c_double, c_double, *mut c_void);
type ScrollHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerScroll, c_double, c_double, *mut c_void) -> Gboolean;
type FocusHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerFocus, *mut c_void);
type InsertHandler = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut gtk::GtkTextIter, *mut c_char, c_int, *mut c_void);
type DeleteHandler = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut gtk::GtkTextIter, *mut gtk::GtkTextIter, *mut c_void);
type NotifyHandler = unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void);

/// Install the mouse, key and buffer handlers on a new tab (once); message
/// shows one-line messages of the tab's mode
///
/// # Safety
/// `app` is the application's data; `tab` NULL or an editor tab.
pub unsafe extern "C" fn code_help_attach(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) {
    if tab.is_null() || (*tab).view.is_null() || !help_of(tab).is_null() {
        return;
    }
    let h = Box::into_raw(Box::new(CodeHelp {
        app,
        tab,
        message,
        popover: null_mut(),
        scroll: null_mut(),
        text: null_mut(),
        showing: CardKind::None,
        asked: CardKind::None,
        serial: 0,
        anchor_line: 0,
        anchor_index: 0,
        word: null_mut(),
        call: null_mut(),
        argument: 0,
        mouse_rect: gdk::GdkRectangle { x: 0, y: 0, width: 0, height: 0 },
        mouse_x: 0.0,
        mouse_y: 0.0,
        hover_timer: 0,
        signature_timer: 0,
        diagnostics: null_mut(),
    }));
    let view = (*tab).view;
    gobject::g_object_set_data_full(view.cast(), HELP_KEY.as_ptr(), h.cast(), Some(help_free));
    connect(view.cast(), c"destroy", on_view_destroy as DestroyHandler as *const (), h.cast(), false);

    let motion = gtk::gtk_event_controller_motion_new();
    connect(motion.cast(), c"motion", on_motion as MotionHandler as *const (), h.cast(), false);
    connect(motion.cast(), c"leave", on_leave as LeaveHandler as *const (), h.cast(), false);
    gtk::gtk_widget_add_controller(view, motion);

    let press = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(press.cast(), 0);
    gtk::gtk_event_controller_set_propagation_phase(press.cast(), gtk::GTK_PHASE_CAPTURE);
    connect(press.cast(), c"pressed", on_press as PressHandler as *const (), h.cast(), false);
    gtk::gtk_widget_add_controller(view, press.cast());

    let scroll = gtk::gtk_event_controller_scroll_new(gtk::GTK_EVENT_CONTROLLER_SCROLL_BOTH_AXES);
    connect(scroll.cast(), c"scroll", on_scroll as ScrollHandler as *const (), h.cast(), false);
    gtk::gtk_widget_add_controller(view, scroll);

    let focus = gtk::gtk_event_controller_focus_new();
    connect(focus.cast(), c"leave", on_focus_leave as FocusHandler as *const (), h.cast(), false);
    gtk::gtk_widget_add_controller(view, focus);

    let buffer = (*tab).buffer;
    connect(buffer.cast(), c"insert-text", on_insert_text as InsertHandler as *const (), h.cast(), true);
    connect(buffer.cast(), c"delete-range", on_delete_range as DeleteHandler as *const (), h.cast(), true);
    connect(buffer.cast(), c"notify::cursor-position", on_cursor_moved as NotifyHandler as *const (), h.cast(), false);
    code_highlight_attach(app, tab);
}
