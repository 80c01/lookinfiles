//! The cells of a Jupyter notebook tab (see ipynb_tab_private.rs): each cell
//! built from the notebook (its head: prompt, type, run time, actions; its
//! source view; a Markdown cell's rendered view; a code cell's outputs),
//! shown again after a run, built again after a change of their number,
//! order or type, the scroll position kept across that

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::jupyter::ipynb_doc::CellKind;
use crate::jupyter::ipynb_outline::ipynb_outline_cell_level;
use crate::jupyter::ipynb_tab_private::*;
use crate::markup::markdown::{ensure_markdown_tags, render_markdown_to_buffer};
use crate::theme::icons::icon_button;
use crate::theme::text_style::{buffer_language, view_monospace};
use crate::theme::text_tags::{text_tag_create, TagVal};
use gtk4::gdk;
use gtk4::gdk::ModifierType;
use gtk4::glib;
use gtk4::prelude::*;

const MAX_OUTPUT_LINES: u32 = 200;

/// The parts of a cell shown again after a run, kept with its view (Views)
#[derive(Clone, Default)]
pub struct CellParts {
    pub rendered: Option<gtk4::TextView>, // a Markdown cell's rendered view
    pub prompt: Option<gtk4::Label>,      // a code cell's In [n] label
    pub time: Option<gtk4::Label>,        // a code cell's run time label
    pub outputs: Option<gtk4::Box>,       // a code cell's outputs box
}

impl IpynbTab {
    /// Build the cells again once the signal being handled is over (after a
    /// change of their number, order or type), then focus the cell at focus
    pub fn queue_rebuild(&self, focus: u32) {
        self.focus_after.set(focus);
        if self.rebuild_source.is_set() {
            return;
        }
        let weak = self.weak();
        self.rebuild_source.set(glib::idle_add_local_once(move || {
            let Some(t) = weak.upgrade() else { return };
            t.rebuild_source.forget();
            if !t.closed.get() {
                t.rebuild();
            }
        }));
    }

    /// Build every cell again (the kernel's language changed)
    pub fn rebuild_cells(&self) {
        self.queue_rebuild(self.current.get());
    }

    /// The rendered view of the Markdown cell at index when it is shown
    fn shown_rendered(&self, index: u32) -> Option<gtk4::TextView> {
        self.views.parts(index)?.rendered.filter(|r| r.get_visible())
    }

    /// Focus the cell at index (the last past the end): its rendered view, the
    /// note of its folded code or its source
    pub fn focus_cell(&self, index: u32) {
        let n = self.views.len();
        if n == 0 {
            return;
        }
        let index = index.min(n - 1);
        self.reveal_cell(index);
        let target = self
            .shown_rendered(index)
            .map(|r| r.upcast::<gtk4::Widget>())
            .or_else(|| self.source_fold_note(index))
            .or_else(|| self.views.at(index as usize));
        if let Some(w) = target {
            w.grab_focus();
        }
    }
}

// --- Rendered Markdown cells ---

impl IpynbTab {
    /// Show the Markdown cell at index rendered, or as its source (focused)
    fn show_markdown(&self, index: u32, render: bool) {
        let Some(view) = self.views.at(index as usize) else { return };
        let Some(rendered) = self.views.parts(index).and_then(|p| p.rendered) else { return };
        let key = self.doc.borrow().cell_key(index);
        let source = self.doc.borrow().cell_markdown(index);
        let source = &source[..source.iter().position(|&c| c == 0).unwrap_or(source.len())];
        let valid = crate::glib::make_valid(source);
        // An empty cell has nothing to show: it stays as source
        let render = render && !valid.iter().all(|&c| crate::glib::is_space(c));
        if render {
            self.editing.remove(key);
            let buffer = rendered.buffer();
            let path = self.path.string();
            render_markdown_to_buffer(
                &buffer,
                Some(&rendered),
                &valid,
                path.as_deref().map(str::as_bytes),
                false,
                None,
                0,
            );
            // A heading on the first line: no space above it, under the cell bar
            let start = buffer.start_iter();
            let mut end = start;
            end.forward_to_line_end();
            buffer.apply_tag_by_name("ipynb_first_line", &start, &end);
            self.apply_fold(); // its headings may have changed
        } else {
            self.editing.add(key);
        }
        let had_focus = view.has_focus() || rendered.has_focus();
        view.set_visible(!render);
        rendered.set_visible(render);
        if let Some(frame) = rendered.parent() {
            frame.set_visible(render);
        }
        if had_focus || !render {
            if render {
                rendered.grab_focus();
            } else {
                view.grab_focus();
            }
        }
    }

    /// Show the Markdown cell at index rendered (it was run)
    pub fn render_cell(&self, index: u32) {
        self.show_markdown(index, true);
    }
}

/// The modifiers of the keys of the tab
pub(crate) fn key_mods(state: ModifierType) -> ModifierType {
    state & (ModifierType::CONTROL_MASK | ModifierType::ALT_MASK | ModifierType::SHIFT_MASK | ModifierType::SUPER_MASK)
}

impl IpynbTab {
    /// Enter on a rendered cell: edit its source; Tab: fold its section,
    /// Shift+Tab: every section
    fn on_rendered_key(&self, index: u32, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        let mods = state
            & (gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SHIFT_MASK
                | gdk::ModifierType::SUPER_MASK);
        if keyval == gdk::Key::ISO_Left_Tab || (keyval == gdk::Key::Tab && mods == gdk::ModifierType::SHIFT_MASK) {
            self.cycle_folds();
            return glib::Propagation::Stop;
        }
        if keyval == gdk::Key::Tab && mods.is_empty() {
            if ipynb_outline_cell_level(Some(&self.doc.borrow()), index) == 0 {
                return glib::Propagation::Proceed;
            }
            self.toggle_section(index);
            return glib::Propagation::Stop;
        }
        if !matches!(keyval, gdk::Key::Return | gdk::Key::KP_Enter) || !mods.is_empty() {
            return glib::Propagation::Proceed;
        }
        self.show_markdown(index, false);
        glib::Propagation::Stop
    }

    /// Insert a cell (the cells are built again, then it has the focus)
    pub fn insert_cell(&self, at: u32, kind: CellKind) {
        let index = self.doc.borrow_mut().insert_cell(at, kind);
        self.mark_changed();
        self.queue_rebuild(index);
    }

    fn set_current(&self, index: u32) {
        self.current.set(index);
        self.show_selection();
        for i in 0..self.views.len() {
            let Some(cell) = self.views.at(i as usize).and_then(|v| v.parent()) else { continue };
            if i == index {
                cell.add_css_class("ipynb-current");
            } else {
                cell.remove_css_class("ipynb-current");
            }
        }
        self.tagbar_cursor_moved();
    }

    /// widget (of the cell at index) focused: that cell is the current one
    pub fn track_focus(&self, widget: &impl IsA<gtk4::Widget>, index: u32) {
        let focus = gtk4::EventControllerFocus::new();
        let weak = self.weak();
        focus.connect_enter(move |_| {
            let Some(t) = weak.upgrade() else { return };
            // Another cell focused, not to extend the selection: it is dropped
            if !t.extending.get() && index != t.current.get() {
                t.anchor.set(0);
            }
            t.set_current(index);
        });
        widget.add_controller(focus);
    }

    /// The wheel over a rendered cell scrolls the cells: its own scrolled window
    /// (horizontal only) would take the vertical wheel for itself (Shift+wheel
    /// goes on, to a wide table)
    fn on_rendered_scroll(&self, ctrl: &gtk4::EventControllerScroll, dy: f64) -> glib::Propagation {
        let Some(scroll) = self.scroll.opt() else { return glib::Propagation::Proceed };
        if dy == 0.0 || ctrl.current_event_state().contains(gdk::ModifierType::SHIFT_MASK) {
            return glib::Propagation::Proceed;
        }
        let adj = scroll.vadjustment();
        // As GtkScrolledWindow does: a wheel step scrolls page^(2/3)
        let step = if ctrl.unit() == gdk::ScrollUnit::Wheel { adj.page_size().powf(2.0 / 3.0) } else { 1.0 };
        adj.set_value(adj.value() + dy * step);
        glib::Propagation::Stop
    }

    /// The rendered view of a Markdown cell (read only, focusable for the keys),
    /// in a GtkScrolledWindow (its parent, hidden with it) that scrolls it
    /// horizontally without a scrollbar: the tables of the Markdown renderer
    /// follow the width of that window (markdown_table.c), so the view never
    /// holds the cells wider than the tab; returns the window and the view
    fn rendered_view_new(&self, index: u32) -> (gtk4::ScrolledWindow, gtk4::TextView) {
        let rendered = gtk4::TextView::new();
        rendered.add_css_class("ipynb-rendered");
        rendered.set_editable(false);
        rendered.set_cursor_visible(false);
        rendered.set_wrap_mode(gtk4::WrapMode::WordChar);
        rendered.set_left_margin(12);
        rendered.set_right_margin(12);
        rendered.set_top_margin(8);
        rendered.set_bottom_margin(8);
        view_monospace(&rendered, false);
        let buffer = rendered.buffer();
        ensure_markdown_tags(&buffer);
        // Created after the Markdown tags: it wins over their space above
        text_tag_create(&buffer, Some("ipynb_first_line"), true, &[("pixels-above-lines", TagVal::I(0))]);
        rendered.set_tooltip_text(Some(&tr("Double-click or Enter to edit the Markdown")));
        self.track_focus(&rendered, index);
        // Capture: before the view's own double click (select a word)
        let click = gtk4::GestureClick::new();
        click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = self.weak();
        click.connect_pressed(move |gesture, n_press, _, _| {
            if n_press != 2 {
                return;
            }
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            if let Some(t) = weak.upgrade() {
                t.show_markdown(index, false);
            }
        });
        rendered.add_controller(click);
        let keys = gtk4::EventControllerKey::new();
        let weak = self.weak();
        keys.connect_key_pressed(move |_, keyval, _, state| match weak.upgrade() {
            Some(t) => t.on_rendered_key(index, keyval, state),
            None => glib::Propagation::Proceed,
        });
        rendered.add_controller(keys);
        rendered.set_visible(false);
        let frame = gtk4::ScrolledWindow::new();
        frame.set_policy(gtk4::PolicyType::External, gtk4::PolicyType::Never);
        frame.set_propagate_natural_height(true);
        frame.set_child(Some(&rendered));
        let wheel = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        wheel.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = self.weak();
        wheel.connect_scroll(move |ctrl, _, dy| match weak.upgrade() {
            Some(t) => t.on_rendered_scroll(ctrl, dy),
            None => glib::Propagation::Proceed,
        });
        frame.add_controller(wheel);
        frame.set_visible(false);
        (frame, rendered)
    }

    /// The type of a cell: a menu button like the kernel one of the bar
    fn type_menu_new(&self, index: u32, current: CellKind) -> gtk4::MenuButton {
        let types = [(CellKind::Code, tr("Code")), (CellKind::Markdown, tr("Markdown")), (CellKind::Raw, tr("Raw"))];
        let button = gtk4::MenuButton::new();
        button.set_has_frame(false);
        button.set_always_show_arrow(true);
        button.set_focusable(false);
        button.set_tooltip_text(Some(&tr("Cell Type")));
        let popover = gtk4::Popover::new();
        popover.set_has_arrow(false);
        let menu = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
        for (kind, name) in types {
            if kind == current {
                button.set_label(&name);
            }
            let item = gtk4::Button::with_label(&name);
            item.add_css_class("flat");
            if kind == current {
                item.add_css_class("menu-item-current");
            }
            if let Some(text) = item.child().and_downcast::<gtk4::Label>() {
                text.set_xalign(0.0);
            }
            let weak = self.weak();
            item.connect_clicked(move |item| {
                if let Some(popover) = item.ancestor(gtk4::Popover::static_type()).and_downcast::<gtk4::Popover>() {
                    popover.popdown();
                }
                if let Some(t) = weak.upgrade() {
                    t.set_selected_type(index, kind);
                }
            });
            menu.append(&item);
        }
        popover.set_child(Some(&menu));
        button.set_popover(Some(&popover));
        button
    }

    /// A button of the cell's actions: run applied to the cell at index
    fn cell_button(&self, index: u32, icon: &str, tooltip: &str, run: fn(&IpynbTab, u32)) -> gtk4::Button {
        let b = icon_button(icon, Some(tooltip));
        let weak = self.weak();
        b.connect_clicked(move |_| {
            if let Some(t) = weak.upgrade() {
                run(&t, index);
            }
        });
        b
    }

    /// The file name the source is highlighted as: the kernel's extension, or
    /// one for its language
    fn code_name(&self) -> String {
        const KNOWN: [(&str, &str); 12] = [
            ("python", ".py"),
            ("r", ".r"),
            ("julia", ".jl"),
            ("javascript", ".js"),
            ("typescript", ".ts"),
            ("ruby", ".rb"),
            ("bash", ".sh"),
            ("c++", ".cpp"),
            ("rust", ".rs"),
            ("scala", ".scala"),
            ("haskell", ".hs"),
            ("octave", ".m"),
        ];
        let doc = self.doc.borrow();
        let ext = doc.file_extension().map(|e| e.to_string()).or_else(|| {
            let lang = doc.language()?.as_bytes();
            KNOWN.iter().find(|(l, _)| l.as_bytes().eq_ignore_ascii_case(lang)).map(|(_, e)| (*e).to_owned())
        });
        let ext = ext.unwrap_or_else(|| ".py".to_owned()); // most notebooks
        format!("cell{}{ext}", if ext.starts_with('.') { "" } else { "." })
    }

    /// Fill box (emptied first) with the outputs of the code cell at index,
    /// under their Out [n] head (ipynb_fold.rs); hidden without outputs, or
    /// when folded
    fn fill_outputs(&self, index: u32, bx: &gtk4::Box) {
        while let Some(child) = bx.first_child() {
            bx.remove(&child);
        }
        let outputs = self.doc.borrow().cell_outputs(index, MAX_OUTPUT_LINES);
        let path = self.path.bytes();
        let Some(root) = self.root.widget() else { return };
        let widgets: Vec<gtk4::Widget> = outputs.iter().map(|o| o.widget(&root, path.as_deref())).collect();
        for w in &widgets {
            bx.append(w);
        }
        self.refresh_outputs_fold(index, widgets.len() as u32);
    }

    /// The In [n] prompt of the code cell at index: [*] while it runs or waits
    fn set_prompt(&self, index: u32, label: &gtk4::Label) {
        let (count, key) = {
            let doc = self.doc.borrow();
            (doc.execution_count(index), doc.cell_key(index))
        };
        let prompt = if self.running.contains(key) {
            "In [*]:".to_owned()
        } else if let Some(count) = count {
            format!("In [{count}]:")
        } else {
            "In [ ]:".to_owned()
        };
        label.set_text(&prompt);
    }
}

/// The colour of each run state (IpynbRunState order)
const RUN_CLASSES: [&str; 5] = ["", "ipynb-run-waiting", "ipynb-run-running", "ipynb-run-ok", "ipynb-run-error"];

fn set_run_class(label: &gtk4::Label, state: IpynbRunState) {
    for (i, class) in RUN_CLASSES.iter().enumerate().skip(1) {
        if i == state as usize {
            label.add_css_class(class);
        } else {
            label.remove_css_class(class);
        }
    }
}

impl IpynbTab {
    /// Show the run state of the code cell at index again (its prompt's colour,
    /// the time in its head)
    pub fn refresh_time(&self, index: u32) {
        let Some(parts) = self.views.parts(index) else { return };
        let Some(label) = parts.time else { return };
        let (state, text) = self.run_state(index);
        label.set_text(text.as_deref().unwrap_or_default());
        label.set_visible(text.is_some());
        set_run_class(&label, state);
        if let Some(prompt) = parts.prompt {
            set_run_class(&prompt, state);
        }
    }

    /// Show the prompt and outputs of the cell at index again (after a run),
    /// leaving its source and the other cells as they are
    pub fn refresh_cell(&self, index: u32) {
        let Some(parts) = self.views.parts(index) else { return };
        if let Some(prompt) = &parts.prompt {
            self.set_prompt(index, prompt);
        }
        if let Some(outputs) = &parts.outputs {
            self.fill_outputs(index, outputs);
        }
        self.refresh_time(index);
    }
}

/// The source buffer and view of a cell, highlighted with GtkSourceView
#[cfg(have_gsv)]
fn source_view() -> (gtk4::TextBuffer, gtk4::TextView) {
    let buffer = sourceview5::Buffer::new(None);
    let view = sourceview5::View::with_buffer(&buffer);
    crate::theme::text_style::vscode_scheme(buffer.upcast_ref(), &view);
    (buffer.upcast(), view.upcast())
}

#[cfg(not(have_gsv))]
fn source_view() -> (gtk4::TextBuffer, gtk4::TextView) {
    let buffer = gtk4::TextBuffer::new(None);
    let view = gtk4::TextView::with_buffer(&buffer);
    (buffer, view)
}

impl IpynbTab {
    /// The cell at index
    fn build_cell(&self, index: u32) -> gtk4::Box {
        let kind = self.doc.borrow().cell_type(index);
        let cell = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        cell.add_css_class("ipynb-cell");
        let mut parts = CellParts::default();

        // Head: prompt, type, actions
        let head = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        head.add_css_class("ipynb-cell-head");
        if kind == CellKind::Code {
            let prompt = gtk4::Label::new(None);
            self.set_prompt(index, &prompt);
            head.append(&prompt);
            parts.prompt = Some(prompt);
        }
        head.append(&self.type_menu_new(index, kind));
        let spacer = gtk4::Label::new(None);
        spacer.set_hexpand(true);
        head.append(&spacer);
        if kind == CellKind::Code {
            let time = gtk4::Label::new(None);
            time.add_css_class("ipynb-time");
            time.set_tooltip_text(Some(&tr("Time the Last Run Took")));
            head.append(&time);
            parts.time = Some(time);
        }
        // The actions, spaced as the explorer's toolbar buttons (sidebar-icon-btn)
        let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        actions.add_css_class("ipynb-cell-actions");
        if kind == CellKind::Code {
            actions.append(&self.cell_button(index, "go-next", &tr("Run Cell (Ctrl+Enter)"), IpynbTab::run_range));
            actions.append(&self.cell_button(
                index,
                "cell-run-below",
                &tr("Run This Cell and the Ones Below"),
                IpynbTab::run_from,
            ));
        }
        actions.append(&self.cell_button(index, "pan-up", &tr("Move Cell Up (Alt+Up)"), |t, i| t.move_selected(i, -1)));
        actions.append(
            &self.cell_button(index, "pan-down", &tr("Move Cell Down (Alt+Down)"), |t, i| t.move_selected(i, 1)),
        );
        actions.append(&self.cell_button(
            index,
            "cell-add-above",
            &tr("Insert Code Cell Above (Alt+Shift+Enter)"),
            |t, i| t.insert_cell(i, CellKind::Code),
        ));
        actions.append(&self.cell_button(
            index,
            "cell-add-below",
            &tr("Insert Code Cell Below (Alt+Enter)"),
            |t, i| t.insert_cell(i.wrapping_add(1), CellKind::Code),
        ));
        actions.append(&self.cell_button(
            index,
            "user-trash",
            &tr("Delete Cell (Alt+Delete)"),
            IpynbTab::delete_selected,
        ));
        head.append(&actions);
        self.add_select_head(index, head.upcast_ref());
        self.attach_menu(index, &head);
        cell.append(&head);

        // Source
        let (buffer, view) = source_view();
        if kind != CellKind::Raw {
            let name = if kind == CellKind::Code { self.code_name() } else { "cell.md".to_owned() };
            buffer_language(&buffer, Some(name.as_bytes()), false);
        }
        let source = self.doc.borrow().cell_markdown(index);
        let source = &source[..source.iter().position(|&c| c == 0).unwrap_or(source.len())];
        let valid = String::from_utf8(crate::glib::make_valid(source)).unwrap_or_default();
        self.building.set(true);
        buffer.set_text(&valid);
        self.building.set(false);
        buffer.set_modified(false);
        let weak = self.weak();
        buffer.connect_changed(move |buffer| {
            let Some(t) = weak.upgrade() else { return };
            if t.building.get() || t.closed.get() {
                return;
            }
            let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
            t.doc.borrow_mut().set_source(index, text.as_bytes());
            t.mark_changed();
        });
        // A text view outside a scrolled window takes the height of its lines
        // once they are laid out: measured again when it shows and as it changes,
        // else an empty cell stays without height
        let weak_view = view.downgrade();
        buffer.connect_changed(move |_| {
            if let Some(view) = weak_view.upgrade() {
                view.queue_resize();
            }
        });
        view.connect_map(|view| {
            let view = view.clone();
            glib::idle_add_local_full(glib::Priority::DEFAULT_IDLE, move || {
                view.queue_resize();
                glib::ControlFlow::Break
            });
        });

        view.add_css_class("ipynb-source");
        view.set_wrap_mode(gtk4::WrapMode::WordChar);
        view.set_left_margin(10);
        view.set_right_margin(10);
        view.set_top_margin(6);
        view.set_bottom_margin(6);
        view_monospace(&view, true);
        self.track_focus(&view, index);
        self.add_text_menu(index, &view);
        cell.append(&view);
        self.views.push(view.upcast_ref());

        if kind == CellKind::Markdown {
            let (frame, rendered) = self.rendered_view_new(index);
            cell.append(&frame);
            parts.rendered = Some(rendered);
            self.views.set_parts(index, parts.clone());
            self.add_heading_fold(index, &head, &cell);
            let key = self.doc.borrow().cell_key(index);
            if !self.editing.contains(key) {
                self.show_markdown(index, true);
            }
        }

        if kind == CellKind::Code {
            self.attach_complete(&view);
            self.add_source_fold(index, view.upcast_ref(), &head, &cell);
            let outputs = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
            let area = self.wrap_outputs(index, outputs.upcast_ref());
            cell.append(&area);
            self.fill_outputs(index, &outputs);
            parts.outputs = Some(outputs);
            self.views.set_parts(index, parts);
            self.refresh_time(index);
        }
        cell
    }
}

// --- The scroll position across a rebuild ---

impl IpynbTab {
    pub(crate) fn stop_keeping_scroll(&self) {
        let Some((clock, handler)) = self.scroll_clock.take() else { return };
        // (gone already when the clock's window went: its handlers with it)
        crate::gtk_glue::disconnect_if_connected(&clock, handler);
    }

    /// The new cells laid out (before they are painted): the view back where it
    /// was, then moved just enough to show the cell with the focus. Removing
    /// the cells had taken it to the top, and the focus given to a cell not yet
    /// laid out does not scroll to it. Done again at each layout until the
    /// height of the cells stays the same (a text view takes the height of its
    /// lines a frame after it shows, on_view_map()).
    fn on_rebuilt_layout(&self) {
        let (Some(scroll), Some(cells)) = (self.scroll.opt(), self.cells_box.opt()) else { return };
        let adj = scroll.vadjustment();
        let upper = adj.upper();
        self.scroll_layouts.set(self.scroll_layouts.get() + 1);
        if (self.scroll_layouts.get() > 3 && upper == self.scroll_upper.get()) || self.scroll_layouts.get() > 30 {
            self.stop_keeping_scroll();
            return;
        }
        self.scroll_upper.set(upper);
        let mut value = self.scroll_keep.get();
        let page = adj.page_size();
        let cell = self.views.at(self.current.get() as usize).and_then(|v| v.parent());
        if let Some(b) = cell.filter(|c| c.get_visible()).and_then(|c| c.compute_bounds(&cells)) {
            let top = b.y() as f64;
            let bottom = b.y() as f64 + b.height() as f64;
            if bottom > value + page {
                value = bottom - page;
            }
            if top < value {
                value = top; // a cell taller than the view: its top
            }
        }
        adj.set_value(value);
    }

    fn keep_scroll(&self) {
        self.stop_keeping_scroll();
        let Some(scroll) = self.scroll.opt() else { return };
        let Some(clock) = scroll.frame_clock() else { return }; // not shown yet: nothing to keep
        self.scroll_keep.set(scroll.vadjustment().value());
        self.scroll_layouts.set(0);
        self.scroll_upper.set(-1.0);
        // After GtkWindow's own handler, which lays out the widgets
        let weak = self.weak();
        let handler = clock.connect_layout(move |_| {
            if let Some(t) = weak.upgrade() {
                t.on_rebuilt_layout();
            }
        });
        self.scroll_clock.replace(Some((clock, handler)));
    }

    pub(crate) fn rebuild(&self) {
        self.rebuild_source.remove();
        self.hide_complete();
        self.keep_scroll();
        let Some(cells) = self.cells_box.opt() else { return };
        // A focused cell view must lose the focus before it goes: on Windows its
        // IME context otherwise keeps a message filter on the freed context
        // (Gtk-CRITICAL gtk_im_context_ime_message_filter, then a crash)
        if let Some(root) = cells.root() {
            if root.focus().is_some_and(|f| f.is_ancestor(&cells)) {
                root.set_focus(None::<&gtk4::Widget>);
            }
        }
        while let Some(child) = cells.first_child() {
            cells.remove(&child);
        }
        self.views.clear();
        let mut i = 0;
        while i < self.doc.borrow().n_cells() as u32 {
            let cell = self.build_cell(i);
            cells.append(&cell);
            i += 1;
        }
        self.apply_fold();
        self.update_info();
        let n = self.views.len();
        let focus = self.focus_after.get().min(n.saturating_sub(1));
        self.set_current(focus);
        // SAFETY: the tab, alive (borrowed)
        if self.on_shown() && self.root.widget().is_some_and(|r| r.is_mapped()) {
            self.focus_cell(focus);
        }
    }
}
