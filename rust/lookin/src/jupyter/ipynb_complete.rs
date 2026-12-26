//! Completion by the kernel in the code cells of a Jupyter notebook tab
//! (see ipynb_tab_private.rs): Tab after a word, or Ctrl+Space, asks the
//! running kernel for the completions at the cursor (as JupyterLab does);
//! one match is put in at once, several show in a list under the word,
//! filtered as you type. The list is a popover on the tab's root that never
//! takes the focus: the source view keeps it, and the tab's key handler
//! gives the list its keys first (IpynbTab::complete_key()).
#![forbid(unsafe_code)]

use crate::gettext::tr_static;
use crate::jupyter::ipynb_kernel::IpynbKernel;
use crate::jupyter::ipynb_kernel::KernelState;
use crate::jupyter::ipynb_tab_private::*;
use crate::theme::theme::theme_add_css_str;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// Matches in the list (an empty word can give thousands)
const MAX_SHOWN: usize = 200;

/// The widgets of the list, made at its first showing
#[derive(Clone)]
struct Ui {
    popover: gtk4::Popover,
    list: gtk4::ListView,
    shown: gtk4::StringList, // the matches in the list
    selection: gtk4::SingleSelection,
}

/// The completion state of a tab (t->complete), made at its first request
#[derive(Default)]
pub struct IpynbComplete {
    ui: RefCell<Option<Ui>>,
    view: glib::WeakRef<gtk4::TextView>, // the source view asked from
    serial: Cell<u32>,                   // the last request
    waiting: Cell<u32>,                  // the request answered next, 0: none
    request_cursor: Cell<i32>,           // where the cursor was then (characters)
    request_chars: Cell<i32>,            // how long the code was then
    visible: Cell<bool>,
    applying: Cell<bool>,                    // putting a match in: not a change to follow
    matches: RefCell<Option<Vec<String>>>,   // the kernel's answer
    kinds: RefCell<HashMap<String, String>>, // match -> its kind ("function"...)
    start: Cell<i32>,                        // the code it replaces, when asked
    end: Cell<i32>,
}

static CSS_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn ensure_css() {
    if CSS_DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    theme_add_css_str(
        "\
popover.ipynb-complete > contents { padding: 2px; background-color: @bg_raised; \
border: 1px solid @border_strong; }\
.ipynb-complete-name { font-family: @font_code; font-size: @size_code; }\
.ipynb-complete-kind { font-family: @font_code; font-size: @size_small; color: @accent_fg; \
background-color: @bg_block; border-radius: 3px; padding: 0 4px; }",
    );
}

impl IpynbTab {
    fn complete(&self) -> Option<Rc<IpynbComplete>> {
        self.complete.borrow().clone().and_then(|c| c.downcast::<IpynbComplete>().ok())
    }

    fn ensure_complete(&self) -> Rc<IpynbComplete> {
        if let Some(c) = self.complete() {
            return c;
        }
        let c = Rc::<IpynbComplete>::default();
        self.complete.replace(Some(c.clone()));
        c
    }
}

impl IpynbComplete {
    fn view_buffer(&self) -> Option<(gtk4::TextView, gtk4::TextBuffer)> {
        let view = self.view.upgrade()?;
        let buffer = view.buffer();
        Some((view, buffer))
    }
}

impl IpynbTab {
    /// Hide the list (an answer still awaited is dropped)
    pub fn hide_complete(&self) {
        let Some(c) = self.complete() else { return };
        c.waiting.set(0);
        let ui = c.ui.borrow().clone();
        if c.visible.get() {
            if let Some(ui) = ui {
                ui.popover.popdown();
            }
        }
        c.visible.set(false);
    }

    /// Free it all (the tab is closing)
    pub fn release_complete(&self) {
        let Some(c) = self.complete.take().and_then(|c| c.downcast::<IpynbComplete>().ok()) else { return };
        c.view.set(None);
        let ui = c.ui.take();
        if let Some(ui) = ui {
            ui.popover.unparent();
        }
    }
}

/// The short tag of a kind, as the editor's completion shows it
fn kind_tag(kind: Option<&str>) -> Option<&'static str> {
    const TAGS: [(&str, &str); 10] = [
        ("function", "fn"),
        ("class", "cls"),
        ("module", "mod"),
        ("instance", "var"),
        ("keyword", "kw"),
        ("statement", "var"),
        ("param", "par"),
        ("property", "prop"),
        ("path", "path"),
        ("magic", "mag"),
    ];
    let kind = kind?;
    TAGS.iter().find(|(k, _)| *k == kind).map(|(_, tag)| *tag)
}

fn insert_iter(buffer: &gtk4::TextBuffer) -> gtk4::TextIter {
    buffer.iter_at_mark(&buffer.get_insert())
}

impl IpynbTab {
    /// Put the match in place of the word (and of what was typed since)
    fn apply_match(&self, m: Option<&str>) {
        let Some(c) = self.complete() else { return };
        let (Some((_, buffer)), Some(m)) = (c.view_buffer(), m) else {
            self.hide_complete();
            return;
        };
        let grown = buffer.char_count().wrapping_sub(c.request_chars.get());
        let mut start = buffer.iter_at_offset(c.start.get());
        let mut end = buffer.iter_at_offset(c.end.get().wrapping_add(grown).max(c.start.get()));
        let cursor = insert_iter(&buffer);
        if cursor > end {
            end = cursor;
        }
        if end < start {
            end = start;
        }
        c.applying.set(true);
        buffer.begin_user_action();
        buffer.delete(&mut start, &mut end);
        buffer.insert(&mut start, m);
        buffer.end_user_action();
        c.applying.set(false);
        self.hide_complete();
    }

    fn apply_selected(&self) {
        let Some(ui) = self.complete().and_then(|c| c.ui.borrow().clone()) else { return };
        let pos = ui.selection.selected();
        let m = if pos != gtk4::INVALID_LIST_POSITION { ui.shown.string(pos) } else { None };
        self.apply_match(m.as_deref());
    }

    fn ensure_popover(&self, c: &IpynbComplete) -> Option<Ui> {
        if let Some(ui) = c.ui.borrow().clone() {
            return Some(ui);
        }
        let root = self.root.widget()?;
        ensure_css();
        let popover = gtk4::Popover::new();
        popover.add_css_class("ipynb-complete");
        popover.set_autohide(false);
        popover.set_has_arrow(false);
        popover.set_position(gtk4::PositionType::Bottom);
        popover.set_halign(gtk4::Align::Start); // under the word, not centred on it
        popover.set_can_focus(false);
        popover.set_parent(&root);
        let shown = gtk4::StringList::new(&[]);
        let selection = gtk4::SingleSelection::new(Some(shown.clone()));
        let factory = gtk4::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            let Some(item) = item.downcast_ref::<gtk4::ListItem>() else { return };
            let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            bx.set_margin_start(4);
            bx.set_margin_end(6);
            let kind = gtk4::Label::new(None);
            kind.add_css_class("ipynb-complete-kind");
            kind.set_width_chars(4);
            bx.append(&kind);
            let name = gtk4::Label::new(None);
            name.add_css_class("ipynb-complete-name");
            name.set_xalign(0.0);
            name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            name.set_hexpand(true);
            bx.append(&name);
            item.set_child(Some(&bx));
        });
        let weak = self.weak();
        factory.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk4::ListItem>() else { return };
            let Some(bx) = item.child() else { return };
            let (Some(kind), Some(name)) =
                (bx.first_child().and_downcast::<gtk4::Label>(), bx.last_child().and_downcast::<gtk4::Label>())
            else {
                return;
            };
            let m = item.item().and_downcast::<gtk4::StringObject>().map(|o| o.string()).unwrap_or_default();
            name.set_text(&m);
            let tag = weak
                .upgrade()
                .and_then(|t| t.complete())
                .and_then(|c| kind_tag(c.kinds.borrow().get(m.as_str()).map(String::as_str)));
            kind.set_text(tag.unwrap_or(""));
            kind.set_visible(tag.is_some());
        });
        let list = gtk4::ListView::new(Some(selection.clone()), Some(factory));
        list.set_single_click_activate(true);
        list.set_can_focus(false);
        let weak = self.weak();
        list.connect_activate(move |_, pos| {
            let Some(t) = weak.upgrade() else { return };
            let ui = t.complete().and_then(|c| c.ui.borrow().clone());
            if let Some(ui) = ui {
                ui.selection.set_selected(pos);
            }
            t.apply_selected();
        });
        let scroll = gtk4::ScrolledWindow::new();
        scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(240);
        scroll.set_size_request(320, -1);
        scroll.set_child(Some(&list));
        popover.set_child(Some(&scroll));
        let ui = Ui { popover, list, shown, selection };
        c.ui.replace(Some(ui.clone()));
        Some(ui)
    }

    /// Show the list under the start of the word
    fn place_complete(&self, c: &IpynbComplete, ui: &Ui) {
        let (Some((view, buffer)), Some(root)) = (c.view_buffer(), self.root.widget()) else { return };
        let at = buffer.iter_at_offset(c.start.get());
        let r = view.iter_location(&at);
        let (wx, wy) = view.buffer_to_window_coords(gtk4::TextWindowType::Widget, r.x(), r.y());
        let Some(p) = view.compute_point(&root, &gtk4::graphene::Point::new(wx as f32, wy as f32)) else {
            self.hide_complete();
            return;
        };
        let rect = gdk::Rectangle::new(p.x() as i32, p.y() as i32, r.width().max(1), r.height().max(1));
        ui.popover.set_pointing_to(Some(&rect));
        if !c.visible.get() {
            c.visible.set(true);
            ui.popover.popup();
        }
    }

    /// The list again for the word typed so far (from the start of the
    /// replaced code to the cursor); hidden when the cursor left the word
    fn refilter_complete(&self) {
        let Some(c) = self.complete() else { return };
        let Some((_, buffer)) = c.view_buffer() else {
            self.hide_complete();
            return;
        };
        if c.matches.borrow().is_none() {
            self.hide_complete();
            return;
        }
        let cursor = insert_iter(&buffer);
        let start = buffer.iter_at_offset(c.start.get());
        if cursor < start {
            self.hide_complete();
            return;
        }
        let typed = start.slice(&cursor);
        if typed.chars().any(|ch| crate::glib::unichar_isspace(ch as u32)) {
            self.hide_complete();
            return;
        }
        // Nothing typed since the request: every match (a kernel may complete
        // what does not start with the word, a dictionary key, a path)
        let all = cursor.offset() == c.request_cursor.get();
        let low = glib::casefold(typed.as_str());
        let kept: Vec<String> = c
            .matches
            .borrow()
            .iter()
            .flatten()
            .filter(|m| all || glib::casefold(m.as_str()).starts_with(low.as_str()))
            .take(MAX_SHOWN)
            .cloned()
            .collect();
        if kept.is_empty() {
            self.hide_complete();
            return;
        }
        let Some(ui) = self.ensure_popover(&c) else { return };
        let kept: Vec<&str> = kept.iter().map(String::as_str).collect();
        ui.shown.splice(0, ui.shown.n_items(), &kept);
        ui.selection.set_selected(0);
        ui.list.scroll_to(0, gtk4::ListScrollFlags::NONE, None);
        self.place_complete(&c, &ui);
    }
}

/// Bytes of the kernel as text (up to a NUL)
fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]).into_owned()
}

impl IpynbTab {
    /// The kernel's answer to a request (ipynb_kernel.rs): matches, their
    /// kinds (as many, "" for none) and the code they replace
    pub fn complete_reply(&self, request: u32, matches: &[Vec<u8>], kinds: &[Vec<u8>], start: i32, end: i32) {
        let Some(c) = self.complete() else { return };
        if request == 0 || request != c.waiting.get() {
            return;
        }
        c.waiting.set(0);
        let Some((view, buffer)) = c.view_buffer() else { return };
        if !view.has_focus() {
            return;
        }
        if matches.is_empty() {
            self.set_status(tr_static("No completions"), false);
            return;
        }
        let matches: Vec<String> = matches.iter().map(|m| text(m)).collect();
        {
            let mut table = c.kinds.borrow_mut();
            table.clear();
            for (m, kind) in matches.iter().zip(kinds) {
                let kind = text(kind);
                if !kind.is_empty() {
                    table.insert(m.clone(), kind);
                }
            }
        }
        c.start.set(start.min(c.request_cursor.get()));
        c.end.set(end.max(c.start.get()));
        let one = (matches.len() == 1).then(|| matches[0].clone());
        c.matches.replace(Some(matches));
        // One match, and nothing typed since: put it in, as JupyterLab does
        if one.is_some() && insert_iter(&buffer).offset() == c.request_cursor.get() {
            self.apply_match(one.as_deref());
            return;
        }
        self.refilter_complete();
    }

    /// The source view of a code cell with the focus
    fn focused_code_view(&self) -> Option<gtk4::TextView> {
        let focus = self.root.widget()?.root()?.focus()?;
        let index = self.views.index_of(&focus)? as u32;
        if self.doc.borrow().cell_type(index) != CellKind::Code {
            return None;
        }
        focus.downcast().ok()
    }

    /// The tab's kernel, while it has one
    fn with_kernel<R>(&self, f: impl FnOnce(&IpynbKernel) -> R) -> Option<R> {
        let k = self.kernel.borrow().clone();
        k.as_deref().map(f)
    }

    fn kernel_ready(&self) -> bool {
        self.with_kernel(|k| k.state()).is_some_and(|state| state == KernelState::Idle || state == KernelState::Busy)
    }
}

/// Tab completes after a word, not at the start of a line or after a space
/// (it indents there), nor with a selection
fn tab_completes(buffer: &gtk4::TextBuffer) -> bool {
    if buffer.has_selection() {
        return false;
    }
    let cursor = insert_iter(buffer);
    if cursor.starts_line() {
        return false;
    }
    let mut before = cursor;
    before.backward_char();
    !crate::glib::unichar_isspace(before.char() as u32)
}

impl IpynbTab {
    fn request_complete(&self, view: &gtk4::TextView) {
        let c = self.ensure_complete();
        self.hide_complete();
        c.view.set(Some(view));
        let buffer = view.buffer();
        let (start, end) = buffer.bounds();
        let cursor = insert_iter(&buffer);
        let code = buffer.text(&start, &end, true);
        c.request_cursor.set(cursor.offset());
        c.request_chars.set(buffer.char_count());
        c.serial.set(c.serial.get().wrapping_add(1));
        if c.serial.get() == 0 {
            c.serial.set(1);
        }
        c.waiting.set(c.serial.get());
        self.with_kernel(|k| k.complete(c.waiting.get(), code.as_bytes(), c.request_cursor.get()));
    }

    /// The completion keys (Tab, Ctrl+Space; while the list shows: Up, Down,
    /// Page Up / Down, Enter or Tab to put the match in, Esc); true when key
    /// is taken. Called by the tab's key handler before its own keys.
    pub fn complete_key(&self, keyval: gdk::Key, mods: gdk::ModifierType) -> bool {
        use gdk::Key;
        if let Some(c) = self.complete().filter(|c| c.visible.get()) {
            if mods.is_empty() {
                let step: i32 = match keyval {
                    Key::Up => -1,
                    Key::Down => 1,
                    Key::Page_Up => -8,
                    Key::Page_Down => 8,
                    Key::Return | Key::KP_Enter | Key::Tab => {
                        self.apply_selected();
                        return true;
                    }
                    Key::Escape => {
                        self.hide_complete();
                        return true;
                    }
                    Key::Left | Key::Right | Key::Home | Key::End => {
                        self.hide_complete();
                        return false;
                    }
                    _ => return false, // typed: the change filters the list
                };
                let ui = c.ui.borrow().clone();
                if let Some(ui) = ui {
                    let n = ui.shown.n_items();
                    let pos = ui.selection.selected();
                    if n > 0 {
                        let from = if pos == gtk4::INVALID_LIST_POSITION { 0 } else { pos as i32 };
                        let to = from.wrapping_add(step).clamp(0, n as i32 - 1) as u32;
                        ui.selection.set_selected(to);
                        ui.list.scroll_to(to, gtk4::ListScrollFlags::NONE, None);
                    }
                }
                return true;
            }
            // A capital typed filters; Shift+Enter (run) and the other
            // shortcuts hide the list and do what they do
            let enter = matches!(keyval, Key::Return | Key::KP_Enter | Key::ISO_Left_Tab);
            if mods == gdk::ModifierType::SHIFT_MASK && !enter {
                return false;
            }
            self.hide_complete();
        }
        let tab = keyval == Key::Tab && mods.is_empty();
        let space = keyval == Key::space && mods == gdk::ModifierType::CONTROL_MASK;
        if !tab && !space {
            return false;
        }
        let Some(view) = self.focused_code_view() else { return false };
        if tab && !tab_completes(&view.buffer()) {
            return false;
        }
        if !self.kernel_ready() {
            if tab {
                return false; // indents, as without a kernel in JupyterLab
            }
            self.set_status(tr_static("Completion asks the kernel: run a cell to start it"), false);
            return true;
        }
        self.request_complete(&view);
        true
    }

    /// The completion of t when buffer is the one it was asked from (not
    /// while a match is put in)
    fn asked_from(&self, buffer: &gtk4::TextBuffer) -> Option<Rc<IpynbComplete>> {
        let c = self.complete()?;
        let asked = c.view_buffer().is_some_and(|(_, b)| b == *buffer);
        (asked && !c.applying.get()).then_some(c)
    }

    /// Completion in the source view of a code cell
    pub fn attach_complete(&self, view: &gtk4::TextView) {
        let buffer = view.buffer();
        let weak = self.weak();
        buffer.connect_changed(move |buffer| {
            let Some(t) = weak.upgrade() else { return };
            let Some(c) = t.asked_from(buffer) else { return };
            if c.visible.get() {
                t.refilter_complete();
            } else if c.waiting.get() != 0 && buffer.char_count() < c.request_chars.get() {
                c.waiting.set(0); // erased while waiting: the answer is for other code
            }
        });
        let weak = self.weak();
        buffer.connect_notify_local(Some("cursor-position"), move |buffer, _| {
            let Some(t) = weak.upgrade() else { return };
            if t.asked_from(buffer).is_some_and(|c| c.visible.get()) {
                t.refilter_complete();
            }
        });
        let focus = gtk4::EventControllerFocus::new();
        let weak = self.weak();
        focus.connect_leave(move |ctrl| {
            let Some(t) = weak.upgrade() else { return };
            let Some(c) = t.complete() else { return };
            let asked = c.view.upgrade().is_some_and(|v| ctrl.widget().is_some_and(|w| w == v));
            if asked {
                t.hide_complete();
            }
        });
        view.add_controller(focus);
    }
}
