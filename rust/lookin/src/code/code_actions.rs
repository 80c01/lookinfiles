//! Formatting and code actions of a language server
//! (code/code_actions.rs, docs/code-nav.md): the file or the selection
//! formatted (one undo step), the code actions at the cursor in a popover
//! (1-9 apply them; resolved when the server sends their edit later; the
//! edit then the command).

use crate::code::code_edits::{code_edits_apply, code_edits_apply_buffer};
use crate::code::code_intel::{code_intel_code_actions, code_intel_execute_command, code_intel_format,
                              code_intel_resolve_action, code_intel_supports, CODE_INTEL_CODE_ACTIONS, CODE_INTEL_FORMAT,
                              CODE_INTEL_FORMAT_RANGE};
use crate::code::code_nav::CodeNavMessageFunc;
use crate::code::lsp_actions::LspCodeAction;
use crate::code::lsp_protocol::LspTextEdit;
use crate::core::app_types::{AppData, EditorTab};
use crate::gettext::{ntr, tr};
use crate::glib::{cstring, printf, Arg};
use crate::theme::theme::theme_add_css;
use gtk4::gdk;
use gtk4::glib;
use gtk4::glib::translate::{from_glib_none, IntoGlib};
use gtk4::prelude::*;
use std::cell::Cell;
use std::ffi::{c_int, c_uint, CStr};
use std::ptr::null;
use std::rc::Rc;

type Gboolean = glib::ffi::gboolean;

const ACTIONS_MAX: c_uint = 9; // listed: 1-9 apply them

/// Where a request came from: the tab told how it went
#[derive(Clone, Copy)]
struct Job {
    app: *mut AppData,
    tab: *mut EditorTab,
    message: CodeNavMessageFunc,
    range: bool,
}

impl Job {
    /// Whether the tab is still open
    fn alive(&self) -> bool {
        // SAFETY: a job's app is the application's data, alive as long as
        // the program
        unsafe { !self.app.is_null() && !self.tab.is_null() && !glib::ffi::g_list_find((*self.app).editors, self.tab.cast()).is_null() }
    }

    /// Tell text to the tab while it is open
    fn say(&self, text: &CStr) {
        if let Some(message) = self.message {
            if self.alive() {
                // SAFETY: an open tab and a C string
                unsafe { message(self.tab, text.as_ptr()) };
            }
        }
    }

    /// The buffer and view of the tab (open)
    fn widgets(&self) -> (gtk4::TextBuffer, Option<gtk4::TextView>, Option<gtk4::Widget>) {
        // SAFETY: an open tab: its buffer, and its view and container or NULL
        unsafe {
            let t = &*self.tab;
            let view = (!t.view.is_null()).then(|| from_glib_none(t.view.cast::<gtk4::ffi::GtkTextView>()));
            let container = (!t.container.is_null()).then(|| from_glib_none(t.container));
            (from_glib_none(t.buffer), view, container)
        }
    }
}

/// The indentation of a text: tabs when a line of its start is indented
/// with one, else spaces (4); and the width
pub fn code_actions_indent_spaces(buffer: Option<&gtk4::TextBuffer>) -> (bool, c_int) {
    let mut spaces = true;
    if let Some(buffer) = buffer {
        for l in 0..buffer.line_count().min(400) {
            if buffer.iter_at_line(l).is_some_and(|it| it.char() == '\t') {
                spaces = false;
                break;
            }
        }
    }
    (spaces, if spaces { 4 } else { 8 })
}

// --- Formatting ---

fn on_formatted(j: Job, answered: bool, edits: Option<&[LspTextEdit]>, utf8: bool) {
    let edits = edits.unwrap_or_default();
    if !answered {
        j.say(&tr("The language server could not format the file"));
    } else if edits.is_empty() {
        j.say(&tr(if j.range { "The selection is formatted already" } else { "The file is formatted already" }));
    } else {
        // The cursor stays on its line and column as far as they still exist
        let (buf, view, _) = j.widgets();
        let cur = buf.iter_at_mark(&buf.get_insert());
        let line = cur.line();
        let offset = cur.line_offset();
        let n = code_edits_apply_buffer(&buf, edits, utf8);
        let lines = buf.line_count();
        let mut cur = buf.iter_at_line(line.min(lines - 1)).unwrap_or_else(|| buf.end_iter());
        let mut chars = cur.chars_in_line();
        if !cur.ends_line() {
            chars -= 1; // not past the newline
        }
        cur.set_line_offset(offset.clamp(0, chars.max(0)));
        buf.place_cursor(&cur);
        if let Some(view) = view {
            view.scroll_mark_onscreen(&buf.get_insert());
        }
        let text = printf(&ntr("Formatted: %u change", "Formatted: %u changes", n as u64), &[Arg::U(n)]);
        j.say(&cstring(&text));
    }
}

/// Format the selection of tab when there is one (and the server formats
/// ranges), else the whole file (whole: always)
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and one of its tabs.
pub unsafe extern "C" fn code_actions_format(app: *mut AppData, tab: *mut EditorTab, whole: Gboolean,
                                             message: CodeNavMessageFunc) {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() {
        return;
    }
    let mut j = Job { app, tab, message, range: false };
    let (buffer, _, _) = j.widgets();
    let bounds = if whole == 0 { buffer.selection_bounds() } else { None };
    let selection = bounds.is_some();
    let range = selection && code_intel_supports(app, tab, CODE_INTEL_FORMAT_RANGE) != 0;
    let cannot = "Formatting requires a running language server that formats this file";
    if !range && code_intel_supports(app, tab, CODE_INTEL_FORMAT) == 0 {
        if let Some(message) = message {
            let text = if selection && code_intel_supports(app, tab, CODE_INTEL_FORMAT) != 0 {
                tr("The language server formats whole files only")
            } else {
                tr(cannot)
            };
            message(tab, text.as_ptr());
        }
        return;
    }
    let (spaces, size) = code_actions_indent_spaces(Some(&buffer));
    j.range = range;
    let answer = Box::new(move |_app, _tab, answered, edits: Option<&[LspTextEdit]>, utf8| {
        on_formatted(j, answered, edits, utf8)
    });
    let sent = match bounds.filter(|_| range) {
        Some((s, e)) => code_intel_format(app, tab, s.line(), s.line_index(), e.line(), e.line_index(), size,
                                          spaces as Gboolean, answer),
        None => code_intel_format(app, tab, -1, 0, 0, 0, size, spaces as Gboolean, answer),
    };
    if sent == 0 {
        if let Some(message) = message {
            message(tab, tr(cannot).as_ptr());
        }
    }
}

// --- Code actions ---

/// The popover of the actions of a tab
struct Menu {
    job: Job,
    utf8: bool,
    actions: Vec<LspCodeAction>, // listed
    popover: glib::WeakRef<gtk4::Popover>,
}

/// The edit, then the command of action
fn apply_action(from: Job, action: &LspCodeAction, utf8: bool) {
    if !from.alive() {
        return;
    }
    from.say(&cstring(&printf(&tr("Applied: %s"), &[Arg::S(action.title.as_bytes())])));
    if let Some(edit) = &action.edit {
        let done = Box::new(move |_app, _edits, _files, failed: c_uint| {
            if failed > 0 {
                let format = ntr("%u file could not be changed", "%u files could not be changed", failed as u64);
                from.say(&cstring(&printf(&format, &[Arg::U(failed)])));
            }
        });
        // SAFETY: the application of an open tab
        unsafe { code_edits_apply(from.app, edit, utf8, Some(done)) };
    }
    if let Some(command) = &action.command {
        let arguments = action.arguments.as_ref().map_or(null(), |a| a.as_ptr());
        // SAFETY: an open tab; C strings
        if unsafe { code_intel_execute_command(from.app, from.tab, command.as_ptr(), arguments) } == 0 {
            from.say(&tr("The language server does not run the commands of its actions"));
        }
    }
}

fn choose(m: &Menu, index: c_uint) {
    let Some(a) = m.actions.get(index as usize) else { return };
    let j = m.job;
    if let Some(disabled) = &a.disabled {
        let text = if !disabled.is_empty() {
            cstring(&printf(&tr("Not available: %s"), &[Arg::S(disabled.as_bytes())]))
        } else {
            tr("This action is not available here")
        };
        j.say(&text);
    } else if a.edit.is_none() && a.command.is_none() {
        let answer = Box::new(move |_app, _tab, action: Option<&LspCodeAction>, utf8| match action {
            Some(action) if action.edit.is_some() || action.command.is_some() => apply_action(j, action, utf8),
            _ => j.say(&tr("The language server gave no change for this action")),
        });
        // SAFETY: the job's application and tab (code_intel checks the tab)
        if unsafe { code_intel_resolve_action(j.app, j.tab, Some(a), answer) } == 0 {
            j.say(&tr("The language server gave no change for this action"));
        }
    } else {
        apply_action(j, a, m.utf8);
    }
    if let Some(popover) = m.popover.upgrade() {
        popover.popdown();
    }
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
        theme_add_css(c"popover.code-actions label.code-action-key { color: @fg_subtle; font-family: @font_code; }popover.code-actions label.code-action-kind { color: @fg_subtle; }popover.code-actions button.code-action-preferred label.code-action-title { font-weight: bold; }".as_ptr());
    }
}

/// The rectangle of the cursor of the view in container
fn cursor_rect(buffer: &gtk4::TextBuffer, view: &gtk4::TextView, container: &gtk4::Widget) -> Option<gdk::Rectangle> {
    let it = buffer.iter_at_mark(&buffer.get_insert());
    let r = view.iter_location(&it);
    let (wx, wy) = view.buffer_to_window_coords(gtk4::TextWindowType::Widget, r.x(), r.y());
    let p = view.compute_point(container, &gtk4::graphene::Point::new(wx as f32, wy as f32))?;
    Some(gdk::Rectangle::new(p.x() as c_int, p.y() as c_int, r.width().max(1), r.height().max(1)))
}

fn show_menu(job: Job, utf8: bool, actions: Vec<LspCodeAction>) {
    let (buffer, Some(view), Some(container)) = job.widgets() else { return };
    ensure_css();
    let popover = gtk4::Popover::new();
    popover.add_css_class("code-actions");
    popover.set_has_arrow(false);
    popover.set_position(gtk4::PositionType::Bottom);
    popover.set_halign(gtk4::Align::Start);
    popover.set_parent(&container); // not the text view: it takes its own children only
    let m = Rc::new(Menu { job, utf8, actions, popover: popover.downgrade() });
    if let Some(at) = cursor_rect(&buffer, &view, &container) {
        popover.set_pointing_to(Some(&at));
    }

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    for (i, a) in m.actions.iter().enumerate().take(ACTIONS_MAX as usize) {
        let btn = gtk4::Button::new();
        btn.set_has_frame(false);
        if a.preferred {
            btn.add_css_class("code-action-preferred");
        }
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        let key = gtk4::Label::new(Some(&(i + 1).to_string()));
        key.add_css_class("code-action-key");
        row.append(&key);
        let title = gtk4::Label::new(Some(&a.title.to_string_lossy()));
        title.set_xalign(0.0);
        title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        title.set_max_width_chars(70);
        title.set_hexpand(true);
        title.add_css_class("code-action-title");
        row.append(&title);
        if let Some(kind) = a.kind.as_ref().filter(|k| !k.is_empty()) {
            let kind = gtk4::Label::new(Some(&kind.to_string_lossy()));
            kind.add_css_class("code-action-kind");
            row.append(&kind);
        }
        btn.set_child(Some(&row));
        if let Some(disabled) = &a.disabled {
            btn.add_css_class("dim-label");
            if !disabled.is_empty() {
                btn.set_tooltip_text(Some(&disabled.to_string_lossy()));
            }
        }
        btn.connect_clicked(glib::clone!(#[strong] m, move |_| choose(&m, i as c_uint)));
        bx.append(&btn);
    }
    popover.set_child(Some(&bx));
    let keys = gtk4::EventControllerKey::new();
    // 1-9 apply the action of that number
    keys.connect_key_pressed(glib::clone!(#[strong] m, move |_, keyval, _, state| {
        if state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK) {
            return glib::Propagation::Proceed;
        }
        let keyval = keyval.into_glib();
        let (k1, k9) = (gdk::Key::_1.into_glib(), gdk::Key::_9.into_glib());
        let (p1, p9) = (gdk::Key::KP_1.into_glib(), gdk::Key::KP_9.into_glib());
        let n = if (k1..=k9).contains(&keyval) {
            keyval - k1
        } else if (p1..=p9).contains(&keyval) {
            keyval - p1
        } else {
            return glib::Propagation::Proceed;
        };
        choose(&m, n);
        glib::Propagation::Stop
    }));
    popover.add_controller(keys);
    popover.connect_closed(glib::clone!(#[strong] m, move |popover| {
        if m.job.alive() {
            if let (_, Some(view), _) = m.job.widgets() {
                view.grab_focus();
            }
        }
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    }));
    popover.popup();
    if let Some(first) = bx.first_child() {
        first.grab_focus();
    }
}

/// The code actions at the cursor (or the selection) of tab
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and one of its tabs.
pub unsafe extern "C" fn code_actions_show(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() || (*tab).view.is_null() || (*tab).container.is_null() {
        return;
    }
    let cannot = "Code actions require a running language server";
    if code_intel_supports(app, tab, CODE_INTEL_CODE_ACTIONS) == 0 {
        if let Some(message) = message {
            message(tab, tr(cannot).as_ptr());
        }
        return;
    }
    let job = Job { app, tab, message, range: false };
    let (buf, _, _) = job.widgets();
    let (s, e) = buf.selection_bounds().unwrap_or_else(|| {
        let s = buf.iter_at_mark(&buf.get_insert());
        (s, s)
    });
    let answer = Box::new(move |_app, _tab, actions: Option<&[LspCodeAction]>, utf8| {
        match actions.filter(|a| !a.is_empty()) {
            None => job.say(&tr("No code actions here")),
            Some(actions) => show_menu(job, utf8, actions.to_vec()),
        }
    });
    if code_intel_code_actions(app, tab, s.line(), s.line_index(), e.line(), e.line_index(), answer) == 0 {
        if let Some(message) = message {
            message(tab, tr(cannot).as_ptr());
        }
    }
}
