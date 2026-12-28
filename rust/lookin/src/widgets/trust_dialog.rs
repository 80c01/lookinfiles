//! The question asked before a project runs a program of its own
//! (widgets/trust_dialog.rs); the answers: core/project_trust.rs

#![forbid(unsafe_code)]

use crate::core::app_events::notice;
use crate::core::app_types::App;
use crate::core::project_trust::{ProjectTrust, Trusted};
use crate::gettext::tr;
use crate::glib::{lossy, printf_s};
use crate::widgets::dialog::AppDialog;
use gtk4::prelude::*;
use gtk4::ResponseType;
use std::cell::RefCell;
use std::rc::Rc;

/// The user's answers about the projects
pub fn project_trust(app: App) -> Rc<RefCell<ProjectTrust>> {
    app.ext.get_or_init()
}

/// The answer about the project at root, asked when there is none yet; false
/// when the question is closed, which is then asked again the next time
pub fn project_trust_ask(app: App, root: &[u8], what: Trusted, title: &str, question: &[u8]) -> bool {
    if let Some(f) = crate::test_hooks::PROJECT_TRUSTED.get() {
        return f(root);
    }
    let answer = project_trust(app).borrow().get(root, what);
    if let Some(answer) = answer {
        return answer;
    }
    let window: Option<gtk4::Window> = app.frame.window.get().and_downcast();
    let Some(window) = window else { return false };
    let dlg = AppDialog::new(Some(title), Some(&window));
    dlg.add_button(&tr("_Do Not Run"), ResponseType::No);
    dlg.add_button(&tr("_Run"), ResponseType::Yes);
    dlg.set_default_response(ResponseType::No);
    let label = gtk4::Label::new(Some(&lossy(question)));
    label.set_wrap(true);
    label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    label.set_max_width_chars(60);
    label.set_xalign(0.0);
    label.set_margin_top(14);
    label.set_margin_bottom(14);
    label.set_margin_start(16);
    label.set_margin_end(16);
    dlg.content_area().append(&label);
    let response = dlg.run(None::<&gtk4::Widget>);
    dlg.destroy();
    if !matches!(response, ResponseType::Yes | ResponseType::No) {
        return false;
    }
    let trusted = response == ResponseType::Yes;
    let saved = project_trust(app).borrow_mut().set(root, what, trusted);
    if let Err(e) = saved {
        notice(app, Some(&printf_s(&tr("Answer not saved: %s"), e.message().as_bytes())), false);
    }
    trusted
}
