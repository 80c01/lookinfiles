//! In-editor autocompletion popover (code/code_complete.rs,
//! docs/code-nav.md): LSP textDocument/completion when a language server
//! serves the tab, with a lightweight fallback over buffer identifiers
//! otherwise. Non-focus-stealing GtkPopover anchored at the cursor.
//!
//! The rows are BoxedAnyObjects of Item; the state is an Rc in the data of
//! the tab's view.

use crate::code::code_intel::{code_intel_cancel, code_intel_completion, code_intel_completion_triggers};
use crate::code::code_symbol::code_lang_from_name;
use crate::code::code_symbol::CodeLang;
use crate::code::code_symbol::SymbolKind;
use crate::code::lsp_edit::lsp_edit_buffer_identifiers;
use crate::code::lsp_protocol::LspCompletionList;
use crate::core::app_types::App;
use crate::core::app_types::EditorTab;
use crate::core::app_types::Tab;
use crate::core::view_modes::EditorMode;
use crate::glib as g;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::theme::palette::{palette_color, PAL_FG_SUBTLE};
use crate::theme::theme::theme_add_css_str;
use gtk4::gdk;
use gtk4::gdk::{Key, ModifierType};
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::translate::ToGlibPtr;
use gtk4::graphene;
use gtk4::prelude::*;
use std::cell::{Cell, Ref, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

const COMPLETE_KEY: &str = "code-complete-state";
const AUTO_DELAY_MS: u64 = 150;
const TRIGGER_DELAY_MS: u64 = 40;
const MAX_COMP_ITEMS: u32 = 60;

/// CodeCompleteCanAutoFunc
pub type CodeCompleteCanAutoFunc = Option<fn(tab: &Tab) -> bool>;

// --- One item ---

#[derive(Default)]
struct Item {
    label: String,
    detail: Option<String>,
    documentation: Option<String>,
    insert_text: Option<String>,
    filter_text: Option<String>,
    sort_text: Option<String>,
    kind: SymbolKind,
    has_edit: bool,
    edit_start_line: i32,
    edit_start_col: i32,
    edit_end_line: i32,
    edit_end_col: i32,
    edit_text: Option<String>,
}

impl Item {
    /// The text an item is sorted by
    fn sort_key(&self) -> &str {
        self.sort_text.as_deref().unwrap_or(&self.label)
    }
}

fn item_of(obj: &glib::Object) -> Ref<'_, Item> {
    obj.downcast_ref::<glib::BoxedAnyObject>().expect("a completion item").borrow::<Item>()
}

/// A text, None when empty
fn nonempty(s: &Option<String>) -> Option<&str> {
    s.as_deref().filter(|s| !s.is_empty())
}

/// The widgets of the popover
#[derive(Clone)]
struct Ui {
    popover: gtk4::Popover,
    list: gtk4::ListView,
    doc_label: gtk4::Label,
    store: gio::ListStore,
    selection: gtk4::SingleSelection,
}

struct CodeComplete {
    app: App,
    tab: Weak<EditorTab>,
    can_auto: CodeCompleteCanAutoFunc,
    ui: RefCell<Option<Ui>>,
    all_items: RefCell<Vec<glib::BoxedAnyObject>>, // raw unfiltered set
    incomplete: Cell<bool>,
    visible: Cell<bool>,
    applying: Cell<bool>,
    anchor_line: Cell<i32>,
    prefix_start_col: Cell<i32>, // byte offset of prefix start on anchor_line
    timer: RefCell<Option<glib::SourceId>>,
    pending_trigger: RefCell<Option<String>>,
    lsp_req_id: Cell<i64>,
    serial: Cell<u32>,
    buffer: glib::WeakRef<gtk4::TextBuffer>,
    buffer_handlers: RefCell<Vec<glib::SignalHandlerId>>,
    destroy_handler: RefCell<Option<glib::SignalHandlerId>>,
}

type C = Rc<CodeComplete>;

/// The view of a tab
fn view_of(tab: &Tab) -> Option<gtk4::TextView> {
    tab.view()
}

fn comp_of_view(view: &gtk4::TextView) -> Option<C> {
    rust_data::<_, CodeComplete>(view, COMPLETE_KEY)
}

/// The completion state of a tab
fn comp_of(tab: &Tab) -> Option<C> {
    view_of(tab).and_then(|v| comp_of_view(&v))
}

impl SymbolKind {
    fn short_name(self) -> &'static str {
        match self {
            SymbolKind::Function => "fn",
            SymbolKind::Method => "mtd",
            SymbolKind::Macro => "mac",
            SymbolKind::Type => "typ",
            SymbolKind::Class => "cls",
            SymbolKind::Variable => "var",
            SymbolKind::Constant => "cst",
            SymbolKind::Field => "fld",
            SymbolKind::Module => "mod",
            SymbolKind::Target => "tgt",
            SymbolKind::Label => "lbl",
            SymbolKind::Reference => "bib",
        }
    }
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    const CSS: &str = "popover.code-complete-popover > contents {
  padding: 2px;
  background-color: @bg_raised;
  border: 1px solid @border_strong;
}
.code-complete-kind {
  font-family: @font_code;
  font-size: @size_small;
  color: @accent_fg;
  background-color: @bg_block;
  border-radius: 3px;
  padding: 0px 4px;
}
.code-complete-doc {
  font-size: @size_small;
  color: @fg_muted;
  border-top: 1px solid @border;
  padding: 4px 6px;
}
";
    theme_add_css_str(CSS);
}

/// The word before the cursor: its line, its start and the cursor (byte
/// indexes)
struct Prefix {
    text: Vec<u8>,
    line: i32,
    start_col: i32,
    cur_col: i32,
}

impl CodeComplete {
    /// The tab served (None: closed)
    fn tab(&self) -> Option<Tab> {
        self.tab.upgrade()
    }

    /// The tab's buffer
    fn buffer(&self) -> Option<gtk4::TextBuffer> {
        (*self.tab()?).buffer()
    }

    fn view(&self) -> Option<gtk4::TextView> {
        view_of(&self.tab()?)
    }

    fn has_focus(&self) -> bool {
        self.view().is_some_and(|v| v.has_focus())
    }

    fn lang(&self) -> CodeLang {
        let lang = self.tab().and_then(|t| t.path()).map_or(CodeLang::C, |p| code_lang_from_name(&p));
        if lang == CodeLang::None {
            CodeLang::C
        } else {
            lang
        }
    }

    /// Whether can_auto lets it complete as typed
    fn auto_allowed(&self) -> bool {
        self.can_auto.is_none_or(|f| self.tab().is_some_and(|t| f(&t)))
    }

    fn current_prefix(&self, buf: &gtk4::TextBuffer) -> Prefix {
        let cur = buf.iter_at_mark(&buf.get_insert());
        let line = cur.line();
        let col = cur.line_index();
        let mut ls = cur;
        ls.set_line_offset(0);
        let text = ls.slice(&cur);
        let text = text.as_bytes();
        let lang = self.lang();
        let mut start = col.min(text.len() as i32);
        while start > 0 && lang.is_word_char(u32::from(text[start as usize - 1])) {
            start -= 1;
        }
        Prefix { text: text[start as usize..].to_vec(), line, start_col: start, cur_col: col }
    }

    fn cancel_pending(&self) {
        if let Some(id) = self.timer.take() {
            id.remove();
        }
        self.pending_trigger.take();
        let id = self.lsp_req_id.replace(0);
        if let Some(tab) = self.tab().filter(|_| id > 0) {
            code_intel_cancel(self.app, &tab, id);
        }
    }

    fn hide(&self) {
        self.cancel_pending();
        self.serial.set(self.serial.get().wrapping_add(1));
        let popover = self.ui.borrow().as_ref().map(|u| u.popover.clone());
        if let Some(p) = popover.filter(|_| self.visible.get()) {
            p.popdown();
        }
        self.visible.set(false);
    }

    fn ui(&self) -> Option<Ui> {
        self.ui.borrow().clone()
    }

    fn update_doc_footer(&self) {
        let Some(ui) = self.ui() else { return };
        let doc = ui.selection.selected_item().and_then(|obj| item_of(&obj).documentation.clone());
        match doc.filter(|d| !d.is_empty()) {
            Some(doc) => {
                let flat: Vec<u8> =
                    doc.as_bytes().iter().map(|&c| if c == b'\n' || c == b'\r' { b' ' } else { c }).collect();
                let flat = g::strip(&flat);
                ui.doc_label.set_text(&String::from_utf8_lossy(flat));
                ui.doc_label.set_visible(!flat.is_empty());
            }
            None => ui.doc_label.set_visible(false),
        }
    }
}

/// The text iter at a byte index of line (both clamped)
fn clamped_iter(buf: &gtk4::TextBuffer, line: i32, col: i32, lines: i32) -> gtk4::TextIter {
    let mut it = buf.iter_at_line(line.clamp(0, lines - 1)).unwrap_or_else(|| buf.end_iter());
    let mut eol = it;
    if !eol.ends_line() {
        eol.forward_to_line_end();
    }
    it.set_line_index(col.clamp(0, eol.line_index()));
    it
}

impl CodeComplete {
    fn apply_selected(self: &Rc<Self>) {
        if !self.visible.get() {
            return;
        }
        let Some(buf) = self.buffer() else { return };
        let Some(obj) = self.ui().and_then(|ui| ui.selection.selected_item()) else {
            self.hide();
            return;
        };
        let (edit, text) = {
            let it = item_of(&obj);
            match (&it.edit_text, it.has_edit) {
                (Some(t), true) => {
                    (Some((it.edit_start_line, it.edit_start_col, it.edit_end_line, it.edit_end_col)), t.clone())
                }
                _ => (None, nonempty(&it.insert_text).unwrap_or(&it.label).to_owned()),
            }
        };
        let text = String::from_utf8_lossy(text.as_bytes()).into_owned();
        self.applying.set(true);
        buf.begin_user_action();
        if let Some((sl, sc, el, ec)) = edit {
            let lines = buf.line_count();
            let mut s = clamped_iter(&buf, sl, sc, lines);
            // Extend end to current cursor if user typed extra characters since request
            let cur = buf.iter_at_mark(&buf.get_insert());
            let mut e = clamped_iter(&buf, el, ec, lines);
            if cur.line() == e.line() && cur > e {
                e = cur;
            }
            buf.delete(&mut s, &mut e);
            buf.insert(&mut s, &text);
        } else {
            let p = self.current_prefix(&buf);
            let mut s = buf.iter_at_line(p.line).unwrap_or_else(|| buf.end_iter());
            s.set_line_index(p.start_col);
            let mut e = buf.iter_at_mark(&buf.get_insert());
            buf.delete(&mut s, &mut e);
            buf.insert(&mut s, &text);
        }
        buf.end_user_action();
        self.applying.set(false);
        self.hide();
    }
}

/// The rows: kind, label, detail
fn factory() -> gtk4::SignalListItemFactory {
    let factory = gtk4::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        bx.set_margin_start(4);
        bx.set_margin_end(6);
        bx.set_margin_top(1);
        bx.set_margin_bottom(1);
        let kind = gtk4::Label::new(None);
        kind.add_css_class("code-complete-kind");
        kind.set_width_chars(3);
        bx.append(&kind);
        let label = gtk4::Label::new(None);
        label.set_xalign(0.0);
        label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        label.set_hexpand(true);
        bx.append(&label);
        let detail = gtk4::Label::new(None);
        detail.set_xalign(1.0);
        detail.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        detail.set_max_width_chars(26);
        bx.append(&detail);
        item.downcast_ref::<gtk4::ListItem>().expect("a list item").set_child(Some(&bx));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk4::ListItem>().expect("a list item");
        let (Some(obj), Some(bx)) = (item.item(), item.child()) else { return };
        let Some(kind) = bx.first_child().and_downcast::<gtk4::Label>() else { return };
        let Some(label) = kind.next_sibling().and_downcast::<gtk4::Label>() else { return };
        let Some(detail) = bx.last_child().and_downcast::<gtk4::Label>() else { return };
        let it = item_of(&obj);
        kind.set_text(it.kind.short_name());
        label.set_text(it.label.as_str());
        match nonempty(&it.detail) {
            Some(d) => {
                let esc = |s: &str| glib::markup_escape_text(s);
                detail.set_markup(&format!(
                    "<span foreground=\"{}\">{}</span>",
                    esc(palette_color(PAL_FG_SUBTLE as i32).as_str()),
                    esc(d)
                ));
                detail.set_visible(true);
            }
            None => detail.set_visible(false),
        }
    });
    factory
}

impl CodeComplete {
    fn ensure_popover(self: &Rc<Self>) -> Option<Ui> {
        if let Some(ui) = self.ui() {
            return Some(ui);
        }
        let container = (*self.tab()?).container()?;
        ensure_css();

        let popover = gtk4::Popover::new();
        popover.add_css_class("code-complete-popover");
        popover.set_autohide(false);
        popover.set_has_arrow(false);
        popover.set_position(gtk4::PositionType::Bottom);
        popover.set_can_focus(false);
        popover.set_parent(&container);

        let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk4::SingleSelection::new(Some(store.clone()));
        let weak = Rc::downgrade(self);
        selection.connect_selected_item_notify(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(cc) = weak.upgrade() {
                    cc.update_doc_footer();
                }
            }
        ));

        let list = gtk4::ListView::new(Some(selection.clone()), Some(factory()));
        list.set_can_focus(false);
        list.connect_activate(glib::clone!(
            #[strong]
            weak,
            move |_, pos| {
                if let Some(cc) = weak.upgrade() {
                    if let Some(ui) = cc.ui() {
                        ui.selection.set_selected(pos);
                    }
                    cc.apply_selected();
                }
            }
        ));

        let scroll = gtk4::ScrolledWindow::new();
        scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(240);
        scroll.set_size_request(360, -1);
        scroll.set_child(Some(&list));
        vbox.append(&scroll);

        let doc_label = gtk4::Label::new(None);
        doc_label.add_css_class("code-complete-doc");
        doc_label.set_xalign(0.0);
        doc_label.set_wrap(true);
        doc_label.set_lines(2);
        doc_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        doc_label.set_max_width_chars(50);
        doc_label.set_visible(false);
        vbox.append(&doc_label);

        popover.set_child(Some(&vbox));
        let ui = Ui { popover, list, doc_label, store, selection };
        self.ui.replace(Some(ui.clone()));
        Some(ui)
    }

    fn position_and_show(self: &Rc<Self>, ui: &Ui) {
        let (Some(view), Some(buf)) = (self.view(), self.buffer()) else { return };
        let Some(container) = self.tab().and_then(|t| t.container()) else { return };
        let it = buf.iter_at_mark(&buf.get_insert());
        let r = view.iter_location(&it);
        let (wx, wy) = view.buffer_to_window_coords(gtk4::TextWindowType::Widget, r.x(), r.y());
        let Some(at) = view.compute_point(&container, &graphene::Point::new(wx as f32, wy as f32)) else {
            self.hide();
            return;
        };
        ui.popover.set_pointing_to(Some(&gdk::Rectangle::new(
            at.x() as i32,
            at.y() as i32,
            r.width().max(1),
            r.height().max(1),
        )));
        if !self.visible.get() {
            self.visible.set(true);
            ui.popover.popup();
        }
    }

    fn refilter_and_present(self: &Rc<Self>, prefix: &[u8]) {
        if self.all_items.borrow().is_empty() {
            self.hide();
            return;
        }
        let Some(ui) = self.ensure_popover() else { return };
        let plow = prefix.to_ascii_lowercase();
        let mut ranked: Vec<(glib::BoxedAnyObject, i32)> = Vec::new();
        for obj in self.all_items.borrow().iter() {
            let it = item_of(obj.upcast_ref());
            let f = nonempty(&it.filter_text).unwrap_or(&it.label).as_bytes();
            let rank = if prefix.is_empty() || f.starts_with(prefix) {
                0
            } else {
                let flow = f.to_ascii_lowercase();
                if flow.starts_with(&plow) {
                    1
                } else if flow.windows(plow.len()).any(|w| w == &plow[..]) {
                    2
                } else {
                    -1
                }
            };
            drop(it);
            if rank >= 0 {
                ranked.push((obj.clone(), rank));
            }
        }
        if ranked.is_empty() {
            self.hide();
            return;
        }
        ranked.sort_by(|x, y| {
            x.1.cmp(&y.1).then_with(|| item_of(x.0.upcast_ref()).sort_key().cmp(item_of(y.0.upcast_ref()).sort_key()))
        });
        ui.store.remove_all();
        for (obj, _) in ranked.iter().take(MAX_COMP_ITEMS as usize) {
            ui.store.append(obj);
        }
        ui.selection.set_selected(0);
        self.update_doc_footer();
        self.position_and_show(&ui);
    }

    fn show_buffer_fallback(self: &Rc<Self>, prefix: &[u8]) {
        let Some(buf) = self.buffer() else { return };
        let (s, e) = buf.bounds();
        let text = buf.text(&s, &e, true);
        let words = lsp_edit_buffer_identifiers(text.as_bytes(), self.lang(), prefix, MAX_COMP_ITEMS);
        self.incomplete.set(false);
        let items = words
            .iter()
            .map(|w| {
                glib::BoxedAnyObject::new(Item { label: g::lossy(w), kind: SymbolKind::Variable, ..Default::default() })
            })
            .collect();
        self.all_items.replace(items);
        self.refilter_and_present(prefix);
    }

    fn on_lsp_completions(self: &Rc<Self>, list: Option<&LspCompletionList>, manual: bool) {
        self.lsp_req_id.set(0);
        if !self.has_focus() {
            return;
        }
        let Some(buf) = self.buffer() else { return };
        let p = self.current_prefix(&buf);
        if p.line != self.anchor_line.get() {
            self.hide();
            return;
        }
        let Some(list) = list.filter(|l| !l.items.is_empty()) else {
            if manual && !p.text.is_empty() {
                self.show_buffer_fallback(&p.text);
            } else {
                self.hide();
            }
            return;
        };
        self.incomplete.set(list.incomplete);
        let items = list
            .items
            .iter()
            .map(|src| {
                glib::BoxedAnyObject::new(Item {
                    label: src.label.clone(),
                    detail: src.detail.clone(),
                    documentation: src.documentation.clone(),
                    insert_text: src.insert_text.clone(),
                    filter_text: src.filter_text.clone(),
                    sort_text: src.sort_text.clone(),
                    kind: src.kind,
                    has_edit: src.has_edit,
                    edit_start_line: src.edit_start_line,
                    edit_start_col: src.edit_start_col,
                    edit_end_line: src.edit_end_line,
                    edit_end_col: src.edit_end_col,
                    edit_text: src.edit_text.clone(),
                })
            })
            .collect();
        self.all_items.replace(items);
        self.refilter_and_present(&p.text);
    }

    fn start(self: &Rc<Self>, trigger_char: Option<&str>, manual: bool) {
        let Some(buf) = self.buffer() else { return };
        self.cancel_pending();
        self.serial.set(self.serial.get().wrapping_add(1));

        let p = self.current_prefix(&buf);
        self.anchor_line.set(p.line);
        self.prefix_start_col.set(p.start_col);

        let (weak, serial) = (Rc::downgrade(self), self.serial.get());
        let func = Box::new(move |_app, _tab: &Tab, list: Option<&LspCompletionList>| {
            if let Some(cc) = weak.upgrade().filter(|c| c.serial.get() == serial) {
                cc.on_lsp_completions(list, manual);
            }
        });
        let id = self.tab().map_or(0, |t| code_intel_completion(self.app, &t, p.line, p.cur_col, trigger_char, func));
        if id > 0 {
            self.lsp_req_id.set(id);
        } else if trigger_char.is_none() && (manual || p.text.len() >= 2) {
            self.show_buffer_fallback(&p.text);
        }
    }

    fn schedule(self: &Rc<Self>, delay: u64) {
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(Duration::from_millis(delay), move || {
            let Some(cc) = weak.upgrade() else { return };
            cc.timer.take();
            let trig = cc.pending_trigger.take();
            if cc.has_focus() {
                cc.start(trig.as_deref(), false);
            }
        });
        self.timer.replace(Some(id));
    }
}

impl EditorTab {
    /// Dismiss the completion popover if visible
    pub fn code_complete_hide(self: &Rc<Self>) {
        if let Some(cc) = comp_of(self) {
            cc.hide();
        }
    }

    /// Manually trigger completion at the cursor (Ctrl+Space, C-M-i / M-/)
    pub fn code_complete_trigger(self: &Rc<Self>) {
        let Some(cc) = comp_of(self) else { return };
        if self.buffer().is_none() || self.mode.get() == EditorMode::Orgmode {
            return;
        }
        cc.start(None, true);
    }

    /// Handle navigation / accept / dismiss keys while the popover is
    /// visible: true if the key was consumed
    pub fn code_complete_handle_key(self: &Rc<Self>, keyval: Key, state: ModifierType) -> bool {
        let Some(cc) = comp_of(self).filter(|c| c.visible.get()) else { return false };
        let Some(ui) = cc.ui() else { return false };
        let n = ui.store.n_items();
        if n == 0 {
            return false;
        }
        let ctrl = state.contains(ModifierType::CONTROL_MASK);
        let key = keyval;

        if key == Key::Escape {
            cc.hide();
            return true;
        }
        if (key == Key::Tab || key == Key::ISO_Left_Tab || key == Key::Return || key == Key::KP_Enter) && !ctrl {
            cc.apply_selected();
            return true;
        }
        let invalid = gtk4::INVALID_LIST_POSITION;
        let cur = ui.selection.selected();
        let next = if key == Key::Down || (ctrl && (key == Key::n || key == Key::N)) {
            if cur == invalid || cur + 1 >= n {
                0
            } else {
                cur + 1
            }
        } else if key == Key::Up || (ctrl && (key == Key::p || key == Key::P)) {
            if cur == invalid || cur == 0 {
                n - 1
            } else {
                cur - 1
            }
        } else if key == Key::Page_Down || key == Key::Page_Up {
            let cur = if cur == invalid { 0 } else { cur };
            if key == Key::Page_Down {
                cur.wrapping_add(5).min(n - 1)
            } else {
                cur.saturating_sub(5)
            }
        } else {
            return false;
        };
        ui.selection.set_selected(next);
        ui.list.scroll_to(next, gtk4::ListScrollFlags::NONE, None);
        true
    }
}

impl CodeComplete {
    fn is_trigger_char(&self, text: &[u8]) -> bool {
        if text.len() != 1 {
            return false;
        }
        let Some(srv) = self.tab().and_then(|t| code_intel_completion_triggers(self.app, &t)) else { return false };
        // strchr() finds the terminating NUL too
        text[0] == 0 || srv.contains(&text[0])
    }

    fn on_insert_text_after(self: &Rc<Self>, text: &[u8]) {
        let Some(tab) = self.tab() else { return };
        let (passive, mode) = (tab.view_passive.get(), tab.mode.get());
        if self.applying.get() || passive || !self.has_focus() {
            return;
        }
        if mode == EditorMode::Orgmode || !tab.code_nav_is_code() {
            return;
        }
        if !self.auto_allowed() {
            return;
        }
        if text.is_empty() || text.len() > 4 || text.contains(&b'\n') {
            self.hide();
            return;
        }

        if self.is_trigger_char(text) {
            self.cancel_pending();
            self.pending_trigger.replace(Some(g::lossy(text)));
            self.schedule(TRIGGER_DELAY_MS);
            return;
        }

        let Some(buf) = self.buffer() else { return };
        let p = self.current_prefix(&buf);
        if self.visible.get()
            && !self.incomplete.get()
            && p.line == self.anchor_line.get()
            && p.start_col == self.prefix_start_col.get()
            && !p.text.is_empty()
        {
            self.refilter_and_present(&p.text);
        } else if p.text.len() >= 2 {
            self.cancel_pending();
            self.schedule(AUTO_DELAY_MS);
        } else if self.visible.get() {
            self.hide();
        }
    }

    fn on_delete_range_after(self: &Rc<Self>) {
        if self.applying.get() || !self.visible.get() {
            return;
        }
        let Some(buf) = self.buffer() else { return };
        let p = self.current_prefix(&buf);
        if p.line != self.anchor_line.get() || p.start_col != self.prefix_start_col.get() || p.text.is_empty() {
            self.hide();
        } else {
            self.refilter_and_present(&p.text);
        }
    }

    fn on_cursor_moved(self: &Rc<Self>) {
        if self.applying.get() || !self.visible.get() {
            return;
        }
        if !self.auto_allowed() {
            self.hide();
            return;
        }
        let Some(buf) = self.buffer() else { return };
        if buf.iter_at_mark(&buf.get_insert()).line() != self.anchor_line.get() {
            self.hide();
        }
    }

    /// The view is going: no popover nor buffer handlers
    fn view_destroyed(&self) {
        self.cancel_pending();
        if let Some(ui) = self.ui.take() {
            ui.popover.unparent();
        }
        let handlers: Vec<_> = self.buffer_handlers.take();
        if let Some(buffer) = self.buffer.upgrade() {
            for id in handlers {
                buffer.disconnect(id);
            }
        }
    }
}

impl Drop for CodeComplete {
    fn drop(&mut self) {
        self.cancel_pending();
    }
}

impl EditorTab {
    /// Stop completing in tab (its view is going)
    pub fn code_complete_detach(self: &Rc<Self>) {
        let Some(view) = view_of(self) else { return };
        let Some(cc) = comp_of_view(&view) else { return };
        if let Some(id) = cc.destroy_handler.take() {
            view.disconnect(id);
        }
        cc.view_destroyed();
    }
}

/// Complete in tab: as it is typed (when can_auto says so, may be NULL)
/// and on demand
pub fn code_complete_attach(app: App, tab: &Tab, can_auto: CodeCompleteCanAutoFunc) {
    let Some(view) = view_of(tab) else { return };
    let Some(buffer) = tab.buffer() else { return };
    if comp_of_view(&view).is_some() {
        return;
    }
    let cc: C = Rc::new(CodeComplete {
        app,
        tab: Rc::downgrade(tab),
        can_auto,
        ui: RefCell::new(None),
        all_items: RefCell::new(Vec::new()),
        incomplete: Cell::new(false),
        visible: Cell::new(false),
        applying: Cell::new(false),
        anchor_line: Cell::new(0),
        prefix_start_col: Cell::new(0),
        timer: RefCell::new(None),
        pending_trigger: RefCell::new(None),
        lsp_req_id: Cell::new(0),
        serial: Cell::new(0),
        buffer: buffer.downgrade(),
        buffer_handlers: RefCell::new(Vec::new()),
        destroy_handler: RefCell::new(None),
    });
    set_rust_data(&view, COMPLETE_KEY, cc.clone());
    let weak: Weak<CodeComplete> = Rc::downgrade(&cc);
    let id = view.connect_destroy(glib::clone!(
        #[strong]
        weak,
        move |_| {
            if let Some(cc) = weak.upgrade() {
                cc.view_destroyed();
            }
        }
    ));
    cc.destroy_handler.replace(Some(id));

    let focus = gtk4::EventControllerFocus::new();
    focus.connect_leave(glib::clone!(
        #[strong]
        weak,
        move |_| {
            if let Some(cc) = weak.upgrade() {
                cc.hide();
            }
        }
    ));
    view.add_controller(focus);

    let click = gtk4::GestureClick::new();
    click.set_button(0);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    click.connect_pressed(glib::clone!(
        #[strong]
        weak,
        move |_, _, _, _| {
            if let Some(cc) = weak.upgrade().filter(|c| c.visible.get()) {
                cc.hide();
            }
        }
    ));
    view.add_controller(click);

    // After the default handler: the prefix is read with the text in
    let inserted = buffer.connect_local(
        "insert-text",
        true,
        glib::clone!(
            #[strong]
            weak,
            move |args| {
                let len = args.get(3).and_then(|v| v.get::<i32>().ok()).unwrap_or(0).max(0) as usize;
                let text: &[u8] = match args.get(2) {
                    // SAFETY: the text of insert-text holds len bytes (not
                    // NUL-terminated there)
                    Some(v) => unsafe {
                        let p = glib::gobject_ffi::g_value_get_string(v.to_glib_none().0);
                        if p.is_null() {
                            &[]
                        } else {
                            std::slice::from_raw_parts(p.cast::<u8>(), len)
                        }
                    },
                    None => &[],
                };
                if let Some(cc) = weak.upgrade() {
                    cc.on_insert_text_after(text);
                }
                None
            }
        ),
    );
    let deleted = buffer.connect_local(
        "delete-range",
        true,
        glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(cc) = weak.upgrade() {
                    cc.on_delete_range_after();
                }
                None
            }
        ),
    );
    let moved = buffer.connect_cursor_position_notify(glib::clone!(
        #[strong]
        weak,
        move |_| {
            if let Some(cc) = weak.upgrade() {
                cc.on_cursor_moved();
            }
        }
    ));
    cc.buffer_handlers.replace(vec![inserted, deleted, moved]);
}
