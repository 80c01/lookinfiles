//! The commit box below the list of the Changes view
//! (git/git_commit_box.rs): the message, Amend, the Commit button and
//! what the last commit said. Ctrl+Enter commits what is staged (git_stage,
//! on a worker thread); Esc gives the focus back to the list.

#![forbid(unsafe_code)]

use crate::gettext::{ntr, tr};
use crate::git::git_stage::git_write_async;
use crate::git::git_stage::GitWrite;
use crate::glib::{printf, Arg};
use crate::theme::theme::theme_add_css_str;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib, pango};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

// GitWriteOp

/// After a commit: its short hash
pub type GitCommittedFunc = Box<dyn Fn(&[u8])>;
/// Esc in the message: the focus back to the list
pub type GitCommitLeaveFunc = Box<dyn Fn()>;

#[derive(Default)]
struct State {
    root: Option<Vec<u8>>,
    staged: u32,
    /// a commit is on its way
    running: bool,
    /// the commit or the read of the HEAD message
    cancel: Option<gio::Cancellable>,
}

struct Inner {
    /// the box
    widget: gtk4::Box,
    /// the message
    buffer: gtk4::TextBuffer,
    view: gtk4::TextView,
    /// over the empty message
    placeholder: gtk4::Label,
    amend: gtk4::CheckButton,
    /// Commit
    button: gtk4::Button,
    /// the last commit, or what failed
    status: gtk4::Label,
    state: RefCell<State>,
    committed: GitCommittedFunc,
    leave: GitCommitLeaveFunc,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(c) = self.state.get_mut().cancel.take() {
            c.cancel();
        }
    }
}

/// The commit box (a handle: clones share it)
#[derive(Clone)]
pub struct GitCommitBox(Rc<Inner>);

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(
        "#git-commit-box textview, #git-commit-box textview text { background-color: @bg_input; color: @fg; }#git-commit-box .git-commit-frame { border: 1px solid @border; border-radius: 4px; }#git-commit-box .git-commit-frame:focus-within { border-color: @focus_ring; }#git-commit-box label.git-commit-placeholder { color: @fg_faint; }#git-commit-box label.git-commit-error { color: @error; }#git-commit-box label.git-commit-done { color: @fg_subtle; }",
    );
}

impl Inner {
    fn message_text(&self) -> String {
        let (start, end) = self.buffer.bounds();
        self.buffer.text(&start, &end, false).to_string()
    }

    fn message_empty(&self) -> bool {
        self.message_text().trim_matches(|c: char| c.is_ascii_whitespace() || c == '\x0b').is_empty()
    }

    fn amending(&self) -> bool {
        self.amend.is_active()
    }

    /// The button's label and sensitivity, the placeholder
    fn update(&self) {
        let (has_root, running, staged) = {
            let s = self.state.borrow();
            (s.root.is_some(), s.running, s.staged)
        };
        let label = if self.amending() {
            tr("_Amend Last Commit")
        } else if staged > 0 {
            let format = ntr("_Commit %u File", "_Commit %u Files", staged as u64);
            String::from_utf8_lossy(&printf(&format, &[Arg::U(staged)])).into_owned()
        } else {
            tr("_Commit")
        };
        self.button.set_label(&label);
        let can = has_root && !running && !self.message_empty() && (staged > 0 || self.amending());
        self.button.set_sensitive(can);
        self.widget.set_sensitive(has_root);
        self.placeholder.set_visible(self.buffer.char_count() == 0);
    }

    fn show_status(&self, text: Option<&str>, error: bool) {
        self.status.set_text(text.unwrap_or_default());
        self.status.remove_css_class(if error { "git-commit-done" } else { "git-commit-error" });
        self.status.add_css_class(if error { "git-commit-error" } else { "git-commit-done" });
        self.status.set_visible(text.is_some_and(|t| !t.is_empty()));
    }
}

impl GitCommitBox {
    /// Show text under the message (a write that failed): error colour
    pub fn show_error(&self, text: Option<&str>) {
        self.0.show_status(text, true);
    }
}

impl Inner {
    fn cancel_running(&self) {
        let c = {
            let mut s = self.state.borrow_mut();
            s.running = false;
            s.cancel.take()
        };
        if let Some(c) = c {
            c.cancel();
        }
    }
}

fn cancelled(result: &Result<Vec<u8>, glib::Error>) -> bool {
    result.as_ref().is_err_and(|e| e.matches(gio::IOErrorEnum::Cancelled))
}

fn on_committed(result: Result<Vec<u8>, glib::Error>, b: &Inner) {
    {
        let mut s = b.state.borrow_mut();
        s.cancel = None;
        s.running = false;
    }
    let id = match result {
        Err(e) => {
            b.show_status(Some(e.message()), true);
            b.update();
            return;
        }
        Ok(id) => id,
    };
    let format = tr("Committed %s");
    let text = printf(&format, &[Arg::S(&id)]);
    b.show_status(Some(&String::from_utf8_lossy(&text)), false);
    b.buffer.set_text("");
    b.amend.set_active(false);
    b.update();
    (b.committed)(crate::glib::until_nul(&id));
}

fn commit(b: &Rc<Inner>) {
    if !b.button.is_sensitive() {
        let s = b.state.borrow();
        let nothing = s.root.is_some() && !s.running && s.staged == 0;
        drop(s);
        if nothing && !b.amending() {
            b.show_status(Some(&tr("Nothing is staged to commit: stage files with s")), true);
        }
        return;
    }
    let message = b.message_text();
    b.cancel_running();
    let cancel = gio::Cancellable::new();
    let root = {
        let mut s = b.state.borrow_mut();
        s.running = true;
        s.cancel = Some(cancel.clone());
        s.root.clone().unwrap_or_default()
    };
    b.show_status(Some(&tr("Committing…")), false);
    let weak: Weak<Inner> = Rc::downgrade(b);
    git_write_async(
        &root,
        if b.amending() { GitWrite::Amend } else { GitWrite::Commit },
        &[],
        Some(message.as_bytes()),
        Some(&cancel),
        move |result| {
            if cancelled(&result) {
                return; // the box may be gone
            }
            if let Some(b) = weak.upgrade() {
                on_committed(result, &b);
            }
        },
    );
    b.update();
}

/// Amend checked on an empty message: the message of the commit amended
fn on_head_message(result: Result<Vec<u8>, glib::Error>, b: &Inner) {
    b.state.borrow_mut().cancel = None;
    if let Ok(msg) = &result {
        if b.amending() && b.buffer.char_count() == 0 {
            let valid = crate::glib::make_valid(crate::glib::until_nul(msg));
            b.buffer.set_text(&String::from_utf8_lossy(&valid));
        }
    }
    b.update();
}

fn on_amend_toggled(b: &Rc<Inner>) {
    let (root, running) = {
        let s = b.state.borrow();
        (s.root.clone(), s.running)
    };
    if let (true, Some(root), false, 0) = (b.amending(), root, running, b.buffer.char_count()) {
        b.cancel_running();
        let cancel = gio::Cancellable::new();
        b.state.borrow_mut().cancel = Some(cancel.clone());
        let weak: Weak<Inner> = Rc::downgrade(b);
        git_write_async(&root, GitWrite::HeadMessage, &[], None, Some(&cancel), move |result| {
            if cancelled(&result) {
                return;
            }
            if let Some(b) = weak.upgrade() {
                on_head_message(result, &b);
            }
        });
    }
    b.update();
}

/// Ctrl+Enter commits, Esc leaves; every other key is the text view's
/// (Ctrl+Q goes on to the window)
fn on_key(b: &Rc<Inner>, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    let mods = state & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK);
    if mods == gdk::ModifierType::CONTROL_MASK && (keyval == gdk::Key::Return || keyval == gdk::Key::KP_Enter) {
        commit(b);
        return glib::Propagation::Stop;
    }
    if mods.is_empty() && keyval == gdk::Key::Escape {
        (b.leave)();
        return glib::Propagation::Stop;
    }
    glib::Propagation::Proceed
}

impl GitCommitBox {
    /// The work tree committed to (None: none, the box is insensitive); a new
    /// one empties the message
    pub fn set_root(&self, root: Option<&[u8]>) {
        let b = &self.0;
        let same = b.state.borrow().root.as_deref() == root;
        if !same {
            b.cancel_running();
            b.state.borrow_mut().root = root.map(<[u8]>::to_vec);
            b.buffer.set_text("");
            b.amend.set_active(false);
            b.show_status(None, false);
        }
        b.update();
    }

    /// How many files are staged: the button says it, and is insensitive at 0
    /// (unless amending)
    pub fn set_staged(&self, n: u32) {
        self.0.state.borrow_mut().staged = n;
        self.0.update();
    }

    /// Focus the message
    pub fn focus(&self) {
        self.0.view.grab_focus();
    }

    /// The box's widget
    pub fn widget(&self) -> gtk4::Widget {
        self.0.widget.clone().upcast()
    }
}

/// A new box; committed and leave are called after a commit and on Esc
pub fn git_commit_box_new(committed: impl Fn(&[u8]) + 'static, leave: impl Fn() + 'static) -> GitCommitBox {
    ensure_css();
    let view = gtk4::TextView::new();
    let buffer = view.buffer();
    view.set_wrap_mode(gtk4::WrapMode::WordChar);
    view.set_accepts_tab(false);
    view.set_left_margin(6);
    view.set_right_margin(6);
    view.set_top_margin(4);
    view.set_bottom_margin(4);
    view.set_tooltip_text(Some(&tr("Commit Message (Ctrl+Enter: commit, Esc: back to the list)")));
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    view.add_controller(keys.clone());

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_min_content_height(48);
    scroll.set_max_content_height(140);
    scroll.set_propagate_natural_height(true);
    scroll.set_child(Some(&view));

    let placeholder = gtk4::Label::new(Some(&tr("Message (Ctrl+Enter to commit)")));
    placeholder.add_css_class("git-commit-placeholder");
    placeholder.set_halign(gtk4::Align::Start);
    placeholder.set_valign(gtk4::Align::Start);
    placeholder.set_margin_start(8);
    placeholder.set_margin_top(4);
    placeholder.set_can_target(false);
    let overlay = gtk4::Overlay::new();
    overlay.set_child(Some(&scroll));
    overlay.add_overlay(&placeholder);
    overlay.add_css_class("git-commit-frame");

    let amend = gtk4::CheckButton::with_mnemonic(&tr("A_mend"));
    amend.set_tooltip_text(Some(&tr("Replace the last commit (its message is offered)")));
    let button = gtk4::Button::with_mnemonic(&tr("_Commit"));
    button.set_tooltip_text(Some(&tr("Commit Staged Changes (Ctrl+Enter)")));
    let status = gtk4::Label::new(None);
    status.set_xalign(0.0);
    status.set_ellipsize(pango::EllipsizeMode::End);
    status.set_selectable(true);
    status.set_hexpand(true);
    status.set_visible(false);

    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    row.append(&status);
    let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    row.append(&spacer);
    row.append(&amend);
    row.append(&button);

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    bx.set_widget_name("git-commit-box");
    bx.set_margin_start(8);
    bx.set_margin_end(8);
    bx.set_margin_top(6);
    bx.set_margin_bottom(4);
    bx.append(&overlay);
    bx.append(&row);

    let b = Rc::new(Inner {
        widget: bx,
        buffer,
        view,
        placeholder,
        amend,
        button,
        status,
        state: RefCell::new(State::default()),
        committed: Box::new(committed),
        leave: Box::new(leave),
    });
    let weak = Rc::downgrade(&b);
    b.buffer.connect_changed(move |_| {
        if let Some(b) = weak.upgrade() {
            b.update();
        }
    });
    let weak = Rc::downgrade(&b);
    keys.connect_key_pressed(move |_, keyval, _keycode, state| {
        weak.upgrade().map_or(glib::Propagation::Proceed, |b| on_key(&b, keyval, state))
    });
    let weak = Rc::downgrade(&b);
    b.amend.connect_toggled(move |_| {
        if let Some(b) = weak.upgrade() {
            on_amend_toggled(&b);
        }
    });
    let weak = Rc::downgrade(&b);
    b.button.connect_clicked(move |_| {
        if let Some(b) = weak.upgrade() {
            commit(&b);
        }
    });
    b.update();
    GitCommitBox(b)
}
