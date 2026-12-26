//! The outline of an editor tab (code/code_outline.rs,
//! docs/code-nav.md), shared by the tagbar (editor_tagbar.rs) and the
//! symbol picker (code_symbols): the language server's document symbols,
//! else the built-in scanner on the buffer, or the headings of a Markdown
//! file. Scans run in a worker thread on a copy of the text.

#![forbid(unsafe_code)]

use crate::code::code_intel::{code_intel_document_symbols, code_intel_server_label};
use crate::code::code_nav::code_nav_is_code;
use crate::code::code_outline_tree::{code_outline_markdown, code_outline_sort, CodeOutlineEntry};
use crate::code::code_scan::code_scan_text;
use crate::code::code_scan_tex::code_outline_tex;
use crate::code::code_symbol::code_lang_from_name;
use crate::code::lsp_protocol::LspSymbol;
use crate::core::app_types::App;
use crate::core::app_types::EditorTab;
use crate::core::app_types::Tab;
use crate::core::file_types::is_markdown_file;
use crate::editor::editor_defs::{tab_buffer, tab_name, tab_open_anywhere, tab_path};
use crate::gettext::tr;
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::cell::RefCell;
use std::ffi::{c_int, CStr};
use std::rc::Rc;
use std::rc::Weak;
use std::time::Duration;

/// CODE_LANG_NONE, CODE_LANG_LATEX
const LANG_NONE: c_int = 0;
const LANG_LATEX: c_int = 26;

/// A server that has not answered by then (starting, indexing, hung) is
/// not waited for: the built-in scanner answers instead
const SERVER_WAIT: Duration = Duration::from_millis(2500);

/// CodeOutlineFunc: entries sorted by line; source: "clangd", "built-in
/// scanner", "Markdown headings". Called once at most, dropped with the
/// request (when no answer can come any more).
pub type CodeOutlineFunc = Box<dyn Fn(&Rc<Vec<CodeOutlineEntry>>, &CStr)>;

/// A request, held by what can still answer it: the server's answer, the
/// wait for it, the scan
struct Request {
    app: App,
    tab: Weak<EditorTab>,
    cancellable: Option<gio::Cancellable>,
    func: Option<CodeOutlineFunc>,
    wait_source: Option<glib::SourceId>, // the SERVER_WAIT timeout, None once over
    scanning: bool,                      // the built-in scanner was started
    answered: bool,                      // func was called: later answers are dropped
}

type Req = Rc<RefCell<Request>>;

fn is_markdown(tab: &Tab) -> bool {
    tab_name(tab).is_some_and(|n| is_markdown_file(&n))
}

/// Whether tab has an outline: source code of a known language, or
/// Markdown
pub fn code_outline_supported(tab: &Tab) -> bool {
    tab_buffer(tab).is_some() && (is_markdown(tab) || code_nav_is_code(tab))
}

/// The request can still answer: not answered yet nor cancelled, its tab
/// open
fn request_live(r: &Req) -> bool {
    let q = r.borrow();
    if q.answered || q.cancellable.as_ref().is_some_and(|c| c.is_cancelled()) {
        return false;
    }
    q.tab.upgrade().is_some_and(|t| tab_open_anywhere(q.app, &t))
}

fn answer(r: &Req, entries: Vec<CodeOutlineEntry>, source: &CStr) {
    if !request_live(r) {
        return;
    }
    // Called without a borrow (it may start another request); kept until
    // the request goes
    let func = {
        let mut q = r.borrow_mut();
        q.answered = true;
        q.func.take()
    };
    if let Some(func) = func.as_ref() {
        func(&Rc::new(entries), source);
    }
    r.borrow_mut().func = func;
}

// ---------------------------------------------------------------------------
// Built-in scanner and Markdown headings, in a worker
// ---------------------------------------------------------------------------

/// The outline of text: its Markdown headings, or its symbols of lang
fn scan(text: &[u8], markdown: bool, lang: c_int) -> Vec<CodeOutlineEntry> {
    let mut entries = if markdown {
        code_outline_markdown(text)
    } else if lang == LANG_LATEX {
        code_outline_tex(text)
    } else {
        code_scan_text(text, lang, None)
            .into_iter()
            .map(|s| {
                let name = s.name.to_string_lossy();
                let detail = s.signature.as_ref().map(|c| c.to_string_lossy());
                let mut e = CodeOutlineEntry::new(&name, detail.as_deref(), None, s.kind, s.line, s.column);
                e.declaration = s.declaration;
                e
            })
            .collect()
    };
    code_outline_sort(&mut entries);
    entries
}

/// Takes one reference of r. Started from code_outline_collect(), the tab
/// may not be in the editor list yet (the tagbar reads it while the tab is
/// built): the caller vouches for it, only later starts check it.
fn start_scan(r: Req, check_tab: bool) {
    let over = {
        let q = r.borrow();
        q.scanning || q.answered
    };
    if over || (check_tab && !request_live(&r)) {
        return;
    }
    let tab = r.borrow().tab.upgrade();
    let Some(tab) = tab else { return };
    let tab = &tab;
    let Some(buffer) = tab_buffer(tab) else { return };
    r.borrow_mut().scanning = true;
    let (s, e) = buffer.bounds();
    let text = buffer.text(&s, &e, true).as_bytes().to_vec();
    let markdown = is_markdown(tab);
    let lang = if markdown { LANG_NONE } else { code_lang_from_name(&tab_path(tab).unwrap_or_default()) };
    // The worker only scans the copy of the text
    glib::MainContext::default().spawn_local(async move {
        let entries = gio::spawn_blocking(move || scan(&text, markdown, lang)).await;
        if let Ok(entries) = entries {
            let source = if markdown { tr("Markdown headings") } else { tr("built-in scanner") };
            answer(&r, entries, &source);
        }
    });
}

// ---------------------------------------------------------------------------
// Language server
// ---------------------------------------------------------------------------

fn on_server_symbols(r: Req, symbols: Option<&[LspSymbol]>) {
    // Answered in time: the wait goes (with its reference)
    let wait = r.borrow_mut().wait_source.take();
    if let Some(wait) = wait {
        wait.remove();
    }
    if !request_live(&r) {
        return;
    }
    let Some(symbols) = symbols.filter(|s| !s.is_empty()) else {
        start_scan(r, true);
        return;
    };
    let text = |p: &CStr| String::from_utf8_lossy(p.to_bytes()).into_owned();
    let mut entries: Vec<CodeOutlineEntry> = symbols
        .iter()
        .map(|s| {
            CodeOutlineEntry::new(
                &text(&s.name),
                s.detail.as_deref().map(text).as_deref(),
                s.container.as_deref().map(text).as_deref(),
                s.kind,
                s.line,
                s.column,
            )
        })
        .collect();
    code_outline_sort(&mut entries);
    let (app, tab) = {
        let q = r.borrow();
        (q.app, q.tab.upgrade())
    };
    let Some(tab) = tab else { return };
    let source = code_intel_server_label(app, &tab)
        .map_or_else(|| tr("language server"), |s| crate::glib::cstring(s.as_bytes()));
    answer(&r, entries, &source);
}

/// Collect the outline of tab and call func on the UI thread, unless tab
/// was closed or cancellable cancelled meanwhile
pub fn code_outline_collect(app: App, tab: &Tab, cancellable: Option<&gio::Cancellable>, func: CodeOutlineFunc) {
    let r = Rc::new(RefCell::new(Request {
        app,
        tab: Rc::downgrade(tab),
        cancellable: cancellable.cloned(),
        func: Some(func),
        wait_source: None,
        scanning: false,
        answered: false,
    }));
    if !code_outline_supported(tab) {
        return;
    }
    if is_markdown(tab) {
        start_scan(r, false);
        return;
    }
    let server = r.clone();
    let func = Box::new(move |_app, _tab: &Tab, symbols: Option<&[LspSymbol]>| on_server_symbols(server, symbols));
    if !code_intel_document_symbols(app, tab, func) {
        start_scan(r, false);
        return;
    }
    let wait = r.clone();
    let id = glib::timeout_add_local_once(SERVER_WAIT, move || {
        wait.borrow_mut().wait_source = None;
        start_scan(wait, true);
    });
    r.borrow_mut().wait_source = Some(id);
}
