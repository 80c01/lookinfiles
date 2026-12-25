//! Symbols of a source code preview (preview/preview_symbols.rs): the
//! text shown is scanned in a thread (code_scan) and its symbols listed by
//! the tag bar (preview_tagbar_set_outline()) while that preview is still
//! the one shown.

#![forbid(unsafe_code)]

use crate::code::code_outline_tree::{code_outline_sort, CodeOutlineEntry};
use crate::code::code_scan::{code_scan_supported, code_scan_text};
use crate::code::code_symbol::code_lang_detect;
use crate::code::code_symbol::CodeLang;
use crate::core::app_types::App;
use crate::preview::preview_tagbar::preview_tagbar_set_outline;
use gtk4::gio;
use gtk4::gio::prelude::*;
use gtk4::glib;
use std::ffi::c_int;
use std::rc::Rc;

/// The symbols of text (lang), at their lines moved by first_line, sorted;
/// None when the preview was cancelled before the scan
fn scan(text: &[u8], lang: CodeLang, first_line: c_int, cancel: &gio::Cancellable) -> Option<Vec<CodeOutlineEntry>> {
    if cancel.is_cancelled() {
        return None;
    }
    let syms = code_scan_text(text, lang, None);
    let mut entries = Vec::new();
    for s in syms.iter().take_while(|_| !cancel.is_cancelled()) {
        let detail = s.signature.as_ref().map(|c| c.to_string_lossy());
        let mut e = CodeOutlineEntry::new(
            &s.name.to_string_lossy(),
            detail.as_deref(),
            None,
            s.kind,
            s.line + first_line,
            s.column,
        );
        e.declaration = s.declaration;
        entries.push(e);
    }
    code_outline_sort(&mut entries);
    Some(entries)
}

/// Scan text (the preview of name, its first line first_line) for symbols,
/// listed by the tag bar while the preview's cancellable is the same
pub fn preview_symbols_start(app: App, name: &[u8], text: Option<&[u8]>, first_line: c_int) {
    let Some(text) = text else { return };
    let Some(owner) = app.preview_cancellable.get() else { return };
    let lang = code_lang_detect(name, Some(text));
    if !code_scan_supported(lang) {
        return;
    }
    let text = text.to_vec();
    let cancel = owner.clone();
    let worker = gio::spawn_blocking(move || scan(&text, lang, first_line, &cancel));
    glib::MainContext::default().spawn_local(async move {
        let Ok(Some(entries)) = worker.await else { return };
        if app.preview_cancellable.get().as_ref() == Some(&owner) && !owner.is_cancelled() {
            preview_tagbar_set_outline(app, Some(&owner), Some(Rc::new(entries)));
        }
    });
}
