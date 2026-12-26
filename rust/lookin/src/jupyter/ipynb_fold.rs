//! Folding in the Jupyter notebook tab (see ipynb_tab_private.rs): the
//! sections under the Markdown headings, and the outputs of the code cells.
//! What is folded is kept in the cells' metadata as JupyterLab keeps it
//! (ipynb_doc_cell_flag()), so it is saved with the notebook.
#![forbid(unsafe_code)]

use crate::gettext::{ntr, tr};
use crate::jupyter::ipynb_doc::CellFlag;
use crate::jupyter::ipynb_outline::{ipynb_outline_cell_level, ipynb_outline_hidden, ipynb_outline_section_end};
use crate::jupyter::ipynb_tab_private::*;
use crate::theme::theme::theme_add_css_str;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};

/// The folding widgets of a cell, kept with its view (Views): its section
/// arrow and note (a Markdown cell), or its code arrow and note and the head
/// of its outputs (a code cell)
#[derive(Default)]
pub struct CellFold {
    heading: RefCell<Option<Heading>>,
    source: RefCell<Option<SourceFold>>,
    outputs: RefCell<Option<OutputsFold>>,
    out_count: Cell<u32>, // how many outputs the cell shows
}

#[derive(Clone)]
struct Heading {
    arrow: gtk4::Button,
    note: gtk4::Button, // "n cells hidden"
}

#[derive(Clone)]
struct SourceFold {
    arrow: gtk4::Button,
    note: gtk4::Button, // shown for the folded code
    first: gtk4::Label, // the first line in that note
    more: gtk4::Label,  // "… n more lines" in it
}

#[derive(Clone)]
struct OutputsFold {
    area: gtk4::Box, // the head and the outputs
    head: gtk4::Button,
    arrow: gtk4::Image,  // in that head
    prompt: gtk4::Label, // Out [n] in it
    note: gtk4::Label,   // "n outputs hidden" in it
    outputs: gtk4::Widget,
}

static CSS_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn ensure_css() {
    if CSS_DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    // The arrows: the icons and colour of the explorer's tree expanders
    theme_add_css_str(
        "\
.ipynb-tab button.ipynb-fold { padding: 0; min-width: 16px; min-height: 16px; border: none; \
background: none; box-shadow: none; color: @fg; }\
.ipynb-tab button.ipynb-fold:hover { color: @fg_bright; }\
.ipynb-tab button.ipynb-fold-note { padding: 2px 10px 4px 10px; border: none; background: none; \
box-shadow: none; color: @fg_muted; font-style: italic; }\
.ipynb-tab button.ipynb-fold-note:hover { color: @fg_text; }\
.ipynb-tab button.ipynb-out-head { padding: 4px 4px 3px 8px; min-height: 23px; border: none; \
border-radius: 0; border-bottom: 1px solid @border; background: none; box-shadow: none; }\
.ipynb-tab button.ipynb-out-head.ipynb-folded { border-bottom: none; }\
.ipynb-tab .ipynb-out-box { padding: 6px 10px; }\
.ipynb-tab .ipynb-fold-arrow { color: @fg; }\
.ipynb-tab button.ipynb-out-head:hover .ipynb-fold-arrow, \
.ipynb-tab button.ipynb-out-head:hover .ipynb-out-prompt { color: @fg_bright; }\
.ipynb-tab .ipynb-out-note { color: @fg_muted; font-style: italic; }\
.ipynb-tab button.ipynb-src-note { padding: 6px 10px; border: none; border-radius: 0; \
background-color: @bg_block; box-shadow: none; }\
.ipynb-tab .ipynb-src-first { color: @fg_text; font-family: @font_code; font-size: @size_code; }\
.ipynb-tab .ipynb-src-more { color: @fg_muted; font-style: italic; }\
.ipynb-tab button.ipynb-src-note:hover .ipynb-src-more { color: @fg_text; }",
    );
}

fn s(text: String) -> String {
    text.to_string()
}

/// one or more with n for %u
fn counted(one: &str, more: &str, n: u32) -> String {
    let format = ntr(one, more, n as u64);
    String::from_utf8_lossy(&crate::glib::printf_u(&format, &[n])).into_owned()
}

impl IpynbTab {
    fn heading_level(&self, index: u32) -> u32 {
        ipynb_outline_cell_level(Some(&self.doc.borrow()), index)
    }

    fn fold_flag(&self, index: u32, which: CellFlag) -> bool {
        self.doc.borrow().cell_flag(index, which)
    }
}

/// A flat button for the cell at index: a note (text), or an arrow when
/// text is None
fn fold_button(text: Option<&str>, css_class: &str) -> gtk4::Button {
    let b = match text {
        Some(text) => gtk4::Button::with_label(text),
        None => {
            let b = gtk4::Button::new();
            b.set_child(Some(&gtk4::Image::new()));
            b
        }
    };
    b.add_css_class(css_class);
    b.set_focus_on_click(false);
    b.set_valign(gtk4::Align::Start);
    b
}

/// Point an arrow right (folded) or down, with the icons GTK's tree
/// expanders use (built into GTK; the right one mirrored right to left)
fn point(image: &gtk4::Image, folded: bool) {
    image.set_icon_name(Some(if folded { "pan-end-symbolic" } else { "pan-down-symbolic" }));
}

fn point_button(arrow: &gtk4::Button, folded: bool) {
    if let Some(image) = arrow.child().and_downcast::<gtk4::Image>() {
        point(&image, folded);
    }
}

// --- Sections ---

impl IpynbTab {
    /// The level of each cell and which cells are hidden (n_cells of each)
    fn section_state(&self) -> (Vec<u32>, Vec<bool>) {
        let doc = self.doc.borrow();
        let n = doc.n_cells();
        let levels: Vec<u32> = (0..n as u32).map(|i| ipynb_outline_cell_level(Some(&doc), i)).collect();
        let collapsed: Vec<bool> = (0..n as u32).map(|i| doc.cell_flag(i, CellFlag::HeadingCollapsed)).collect();
        let mut hidden = vec![false; n];
        ipynb_outline_hidden(&levels, &collapsed, &mut hidden);
        (levels, hidden)
    }

    /// Show or hide the cells of the folded sections, the arrows and notes
    /// (once every cell is built)
    pub fn apply_fold(&self) {
        let n = self.doc.borrow().n_cells() as u32;
        if self.views.len() != n {
            return; // being built
        }
        let (levels, hidden) = self.section_state();
        for i in 0..n {
            let Some(view) = self.views.at(i as usize) else { continue };
            if let Some(cell) = view.parent() {
                cell.set_visible(!hidden[i as usize]);
            }
            let Some(parts) = self.views.fold(i).and_then(|f| f.heading.borrow().clone()) else { continue };
            let level = levels[i as usize];
            let folded = level > 0 && self.fold_flag(i, CellFlag::HeadingCollapsed);
            parts.arrow.set_visible(level > 0);
            point_button(&parts.arrow, folded);
            parts.arrow.set_tooltip_text(Some(&s(if folded {
                tr("Unfold Section (Tab)")
            } else {
                tr("Fold Section (Tab)")
            })));
            let count = if folded { ipynb_outline_section_end(&levels, i).wrapping_sub(i).wrapping_sub(1) } else { 0 };
            parts.note.set_visible(count > 0);
            if count > 0 {
                parts.note.set_label(&counted("%u cell hidden", "%u cells hidden", count));
            }
        }
    }

    fn cell_hidden(&self, index: u32) -> bool {
        self.views.at(index as usize).and_then(|v| v.parent()).is_some_and(|cell| !cell.get_visible())
    }

    fn set_collapsed(&self, index: u32, on: bool) {
        let changed = self.doc.borrow_mut().set_cell_flag(index, CellFlag::HeadingCollapsed, on);
        if changed {
            self.mark_changed();
        }
    }

    /// Fold or unfold the section of the Markdown cell at index (Tab)
    pub fn toggle_section(&self, index: u32) {
        if self.heading_level(index) == 0 {
            return;
        }
        let collapsed = self.fold_flag(index, CellFlag::HeadingCollapsed);
        self.set_collapsed(index, !collapsed);
        self.apply_fold();
        // The current cell folded away: the heading takes the focus
        if self.cell_hidden(self.current.get()) {
            self.focus_cell(index);
        }
    }

    /// Fold every section, or unfold them all when all are folded (Shift+Tab)
    pub fn cycle_folds(&self) {
        let n = self.doc.borrow().n_cells() as u32;
        let headings: Vec<u32> = (0..n).filter(|&i| self.heading_level(i) > 0).collect();
        if headings.is_empty() {
            return;
        }
        let all = headings.iter().all(|&i| self.fold_flag(i, CellFlag::HeadingCollapsed));
        for i in headings {
            self.set_collapsed(i, !all);
        }
        self.apply_fold();
        // Folded: the current cell goes to the heading still shown above it
        let mut at = self.current.get();
        while at > 0 && self.cell_hidden(at) {
            at -= 1;
        }
        if at != self.current.get() {
            self.focus_cell(at);
        }
    }

    /// Unfold the sections hiding the cell at index; true if it was hidden
    pub fn reveal_cell(&self, index: u32) -> bool {
        let n = self.doc.borrow().n_cells() as u32;
        if index >= n || !self.cell_hidden(index) {
            return false;
        }
        let (levels, _hidden) = self.section_state();
        for i in 0..index {
            if levels[i as usize] > 0 && ipynb_outline_section_end(&levels, i) > index {
                self.set_collapsed(i, false);
            }
        }
        self.apply_fold();
        true
    }

    /// The next cell shown after index (step 1) or before it (step -1), or
    /// index when there is none
    pub fn step_section(&self, index: u32, step: i32) -> u32 {
        let n = self.views.len() as i32;
        let mut i = (index as i32).wrapping_add(step);
        while i >= 0 && i < n {
            if !self.cell_hidden(i as u32) {
                return i as u32;
            }
            i = i.wrapping_add(step);
        }
        index
    }

    /// A click toggles the section of the cell at index
    fn on_section_click(&self, button: &gtk4::Button, index: u32) {
        let weak = self.weak();
        button.connect_clicked(move |_| {
            if let Some(t) = weak.upgrade() {
                t.toggle_section(index);
            }
        });
    }

    /// The fold arrow of a Markdown cell (shown while it has headings), first in
    /// its head, and the note of the cells its folded section hides, at the
    /// bottom of the cell; the parts kept with the cell's view
    pub fn add_heading_fold(&self, index: u32, head: &gtk4::Box, cell: &gtk4::Box) {
        ensure_css();
        let arrow = fold_button(None, "ipynb-fold");
        arrow.set_valign(gtk4::Align::Center);
        arrow.set_visible(false);
        self.on_section_click(&arrow, index);
        head.prepend(&arrow);
        let note = fold_button(Some(""), "ipynb-fold-note");
        note.set_halign(gtk4::Align::Start);
        note.set_tooltip_text(Some(&s(tr("Unfold Section (Tab)"))));
        note.set_visible(false);
        self.on_section_click(&note, index);
        cell.append(&note);
        if let Some(fold) = self.views.fold(index) {
            fold.heading.replace(Some(Heading { arrow, note }));
        }
    }
}

// --- Code ---
// The arrow first in a code cell's head folds its source: its first line
// stays in its place, with how many lines follow it.

fn blank(line: &str) -> bool {
    line.bytes().all(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r'))
}

/// The first line of source that is not blank and how many lines follow
/// it, None when every line is blank (its end is stripped first)
fn first_line(source: &[u8]) -> Option<(String, u32)> {
    let source = &source[..source.iter().position(|&c| c == 0).unwrap_or(source.len())];
    let valid = String::from_utf8(crate::glib::make_valid(source)).unwrap_or_default();
    let chomped = valid.trim_end_matches(|c: char| c.is_ascii_whitespace() || c == '\x0b');
    let lines: Vec<&str> = chomped.split('\n').collect();
    let first = lines.iter().position(|l| !blank(l))?;
    Some((lines[first].to_owned(), (lines.len() - first - 1) as u32))
}

impl IpynbTab {
    /// Show the code of the code cell at index, or its note when folded
    pub fn refresh_source_fold(&self, index: u32) {
        let Some(view) = self.views.at(index as usize) else { return };
        let Some(parts) = self.views.fold(index).and_then(|f| f.source.borrow().clone()) else { return };
        let folded = self.fold_flag(index, CellFlag::SourceHidden);
        point_button(&parts.arrow, folded);
        parts.arrow.set_tooltip_text(Some(&s(if folded { tr("Show Code") } else { tr("Hide Code") })));
        let had_focus = view.has_focus();
        view.set_visible(!folded);
        parts.note.set_visible(folded);
        if had_focus && folded {
            parts.note.grab_focus();
        }
        if !folded {
            return;
        }
        let source = self.doc.borrow().source(index);
        match first_line(&source) {
            Some((first, rest)) => {
                parts.first.set_text(&first);
                if rest > 0 {
                    parts.more.set_text(&counted("… %u more line", "… %u more lines", rest));
                } else {
                    parts.more.set_text("…");
                }
            }
            None => {
                parts.first.set_text("");
                parts.more.set_text(&s(tr("(empty)")));
            }
        }
    }

    /// The note of the code cell at index while its code is folded (it takes
    /// the focus in place of the code), else None
    pub fn source_fold_note(&self, index: u32) -> Option<gtk4::Widget> {
        let note = self.views.fold(index)?.source.borrow().as_ref()?.note.clone();
        note.get_visible().then(|| note.upcast())
    }

    /// A click (or Enter) on the arrow or the note folds or unfolds the code
    fn on_source_click(&self, button: &gtk4::Button, index: u32) {
        let weak = self.weak();
        button.connect_clicked(move |button| {
            let Some(t) = weak.upgrade() else { return };
            let Some(view) = t.views.at(index as usize) else { return };
            let Some(parts) = t.views.fold(index).and_then(|f| f.source.borrow().clone()) else { return };
            let folded = t.fold_flag(index, CellFlag::SourceHidden);
            let changed = t.doc.borrow_mut().set_cell_flag(index, CellFlag::SourceHidden, !folded);
            if !changed {
                return;
            }
            t.mark_changed();
            let to_code = folded && (*button == parts.note || parts.note.has_focus());
            t.refresh_source_fold(index);
            // Unfolded from its note (a click, Enter): typing goes on in the code
            if to_code {
                view.grab_focus();
            }
        });
    }

    /// The arrow folding the code of a code cell, first in its head, and the
    /// note shown in place of the folded code (its first line), after view
    pub fn add_source_fold(&self, index: u32, view: &gtk4::Widget, head: &gtk4::Box, cell: &gtk4::Box) {
        ensure_css();
        let arrow = fold_button(None, "ipynb-fold");
        arrow.set_valign(gtk4::Align::Center);
        self.on_source_click(&arrow, index);
        head.prepend(&arrow);
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let first = gtk4::Label::new(None);
        first.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        first.set_xalign(0.0);
        first.add_css_class("ipynb-src-first");
        row.append(&first);
        let more = gtk4::Label::new(None);
        more.add_css_class("ipynb-src-more");
        row.append(&more);
        let note = fold_button(None, "ipynb-src-note");
        note.set_child(Some(&row));
        note.set_tooltip_text(Some(&s(tr("Show Code"))));
        note.set_visible(false);
        self.on_source_click(&note, index);
        cell.insert_child_after(&note, Some(view));
        self.track_focus(&note, index);
        self.attach_menu(index, &note);
        if let Some(fold) = self.views.fold(index) {
            fold.source.replace(Some(SourceFold { arrow, note, first, more }));
        }
        self.refresh_source_fold(index);
    }
}

// --- Outputs ---
// A head over the outputs of a code cell, "▾ Out [n]:", folds them: then
// it reads "▸ Out [n]: 3 outputs hidden" and the outputs are hidden.

impl IpynbTab {
    /// The code cell at index shows n_outputs outputs: shown, folded, or
    /// nothing at all without outputs
    pub fn refresh_outputs_fold(&self, index: u32, n_outputs: u32) {
        let Some(fold) = self.views.fold(index) else { return };
        let Some(parts) = fold.outputs.borrow().clone() else { return };
        let folded = self.fold_flag(index, CellFlag::OutputsHidden);
        parts.area.set_visible(n_outputs > 0);
        parts.outputs.set_visible(!folded);
        parts.note.set_visible(folded);
        if folded {
            parts.head.add_css_class("ipynb-folded");
        } else {
            parts.head.remove_css_class("ipynb-folded");
        }
        point(&parts.arrow, folded);
        parts.head.set_tooltip_text(Some(&s(if folded { tr("Show Outputs") } else { tr("Hide Outputs") })));
        let count = self.doc.borrow().execution_count(index);
        parts.prompt.set_text(&count.map_or_else(|| "Out:".to_owned(), |n| format!("Out [{n}]:")));
        if folded {
            parts.note.set_text(&counted("%u output hidden", "%u outputs hidden", n_outputs));
        }
        fold.out_count.set(n_outputs);
    }

    /// Put the outputs box of a code cell beside an arrow that hides them (a
    /// note in their place); returns the widget to add to the cell
    pub fn wrap_outputs(&self, index: u32, outputs: &gtk4::Widget) -> gtk4::Box {
        ensure_css();
        let area = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        area.add_css_class("ipynb-outputs");
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        row.set_halign(gtk4::Align::Start);
        row.set_valign(gtk4::Align::Center);
        let arrow = gtk4::Image::new();
        arrow.add_css_class("ipynb-fold-arrow");
        row.append(&arrow);
        let prompt = gtk4::Label::new(None);
        prompt.add_css_class("ipynb-out-prompt");
        row.append(&prompt);
        let note = gtk4::Label::new(None);
        note.add_css_class("ipynb-out-note");
        row.append(&note);
        let head = fold_button(None, "ipynb-out-head");
        head.set_child(Some(&row));
        let weak = self.weak();
        head.connect_clicked(move |_| {
            let Some(t) = weak.upgrade() else { return };
            let folded = t.fold_flag(index, CellFlag::OutputsHidden);
            let changed = t.doc.borrow_mut().set_cell_flag(index, CellFlag::OutputsHidden, !folded);
            if !changed {
                return;
            }
            t.mark_changed();
            let count = t.views.fold(index).map_or(0, |f| f.out_count.get());
            t.refresh_outputs_fold(index, count);
        });
        area.append(&head);
        outputs.add_css_class("ipynb-out-box");
        area.append(outputs);
        self.attach_menu(index, &head);
        if let Some(fold) = self.views.fold(index) {
            fold.outputs.replace(Some(OutputsFold {
                area: area.clone(),
                head,
                arrow,
                prompt,
                note,
                outputs: outputs.clone(),
            }));
        }
        area
    }
}
