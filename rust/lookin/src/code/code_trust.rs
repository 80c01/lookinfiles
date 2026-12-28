//! The question asked before the language server of a project starts
//! (code/code_trust.rs): a bar above the text of its editor tabs, which
//! waits for an answer without stopping the work, and a dialog (command
//! palette) to answer from the keyboard or to change the answer. The
//! answers: project_trust; without a yes, the index serves the tabs.

#![forbid(unsafe_code)]

use crate::code::code_intel::{code_intel_project, code_intel_start, code_intel_stop_project, code_intel_trust};
use crate::core::app_events::notice;
use crate::core::app_types::{App, Tab};
use crate::core::project_trust::Trusted;
use crate::gettext::tr;
use crate::glib::printf_s;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::widgets::dialog::AppDialog;
use crate::widgets::trust_dialog::project_trust;
use gtk4::prelude::*;
use gtk4::ResponseType;
use std::rc::Rc;

const BAR_KEY: &str = "code-trust-bar";

fn question(root: &[u8]) -> String {
    let text = printf_s(&tr("Start the language server in %s? It can run programs of this project."), root);
    String::from_utf8_lossy(&text).into_owned()
}

/// Keep the answer for the project at root: its server started for the open
/// tabs, or stopped
fn answer(app: App, root: &[u8], trusted: bool) {
    let saved = project_trust(app).borrow_mut().set(root, Trusted::LanguageServer, trusted);
    if let Err(e) = saved {
        notice(app, Some(&printf_s(&tr("Answer not saved: %s"), e.message().as_bytes())), false);
    }
    if trusted {
        for tab in app.editors.open_tabs() {
            if code_intel_project(app, &tab).as_deref() == Some(root) {
                code_intel_start(app, &tab);
            }
        }
    } else {
        code_intel_stop_project(app, root);
    }
    code_trust_refresh(app);
}

fn bar_button(bar: &gtk4::Box, tab: &Tab, label: &str, tip: &str, trusted: bool) {
    let b = gtk4::Button::with_label(label);
    b.set_focusable(false);
    b.set_tooltip_text(Some(tip));
    let tab = Rc::downgrade(tab);
    b.connect_clicked(move |_| {
        let Some(tab) = tab.upgrade() else { return };
        let Some(app) = tab.app.get() else { return };
        if let Some(root) = code_intel_project(app, &tab) {
            answer(app, &root, trusted);
        }
        if let Some(view) = tab.view() {
            view.grab_focus();
        }
    });
    bar.append(&b);
}

fn bar_new(tab: &Tab) -> gtk4::Box {
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    bar.add_css_class("editor-watch-bar");
    let label = gtk4::Label::new(None);
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    label.set_hexpand(true);
    bar.append(&label);
    bar_button(&bar, tab, &tr("Start"), &tr("Start the Language Server of This Project"), true);
    bar_button(&bar, tab, &tr("Do Not Start"), &tr("Use the Index Only in This Project"), false);
    bar
}

/// Show the question above the tabs whose project has no answer yet, take
/// it away from the others
pub fn code_trust_refresh(app: App) {
    for tab in app.editors.open_tabs() {
        let Some(container) = tab.container().and_downcast::<gtk4::Box>() else { continue };
        let root = code_intel_project(app, &tab).filter(|r| code_intel_trust(app, r).is_none());
        let bar = rust_data::<_, gtk4::Box>(&container, BAR_KEY);
        let Some(root) = root else {
            if let Some(bar) = bar {
                bar.set_visible(false);
            }
            continue;
        };
        let bar = bar.unwrap_or_else(|| {
            let bar = Rc::new(bar_new(&tab));
            container.prepend(&*bar);
            set_rust_data(&container, BAR_KEY, bar.clone());
            bar
        });
        if let Some(label) = bar.first_child().and_downcast::<gtk4::Label>() {
            label.set_text(&question(&root));
        }
        bar.set_visible(true);
    }
}

/// Ask about the project of tab, whatever was answered before
pub fn code_trust_ask(app: App, tab: &Tab) {
    let Some(root) = code_intel_project(app, tab) else {
        notice(app, Some(tr("No language server for this file").as_bytes()), false);
        return;
    };
    let dlg = AppDialog::new(Some(&tr("Language Server of This Project")), app.frame.window.get().as_ref());
    dlg.add_button(&tr("_Cancel"), ResponseType::Cancel);
    dlg.add_button(&tr("_Do Not Start"), ResponseType::No);
    dlg.add_button(&tr("_Start"), ResponseType::Yes);
    dlg.set_default_response(ResponseType::Cancel);
    let label = gtk4::Label::new(Some(&question(&root)));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    label.set_max_width_chars(70);
    dlg.content_area().append(&label);
    dlg.connect_response(move |dlg, response| {
        dlg.destroy();
        match response {
            ResponseType::Yes => answer(app, &root, true),
            ResponseType::No => answer(app, &root, false),
            _ => {}
        }
    });
    dlg.present();
}
