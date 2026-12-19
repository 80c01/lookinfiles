//! Folding in the Jupyter notebook tab (see ipynb_tab_private.rs): the
//! sections under the Markdown headings, and the outputs of the code cells.
//! What is folded is kept in the cells' metadata as JupyterLab keeps it
//! (ipynb_doc_cell_flag()), so it is saved with the notebook.

use crate::gettext::{ntr, tr};
use crate::jupyter::ipynb_doc::*;
use crate::jupyter::ipynb_menu::ipynb_menu_attach;
use crate::jupyter::ipynb_outline::{ipynb_outline_cell_level, ipynb_outline_hidden, ipynb_outline_section_end};
use crate::jupyter::ipynb_tab_private::*;
use crate::theme::theme::theme_add_css_str;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint};

/// The folding widgets of a cell, kept with its view (Views): its section
/// arrow and note (a Markdown cell), or its code arrow and note and the head
/// of its outputs (a code cell)
#[derive(Default)]
pub struct CellFold {
    heading: RefCell<Option<Heading>>,
    source: RefCell<Option<SourceFold>>,
    outputs: RefCell<Option<OutputsFold>>,
    out_count: Cell<c_uint>, // how many outputs the cell shows
}

#[derive(Clone)]
struct Heading {
    arrow: gtk4::Button,
    note: gtk4::Button, // "n cells hidden"
}

#[derive(Clone)]
struct SourceFold {
    arrow: gtk4::Button,
    note: gtk4::Button,  // shown for the folded code
    first: gtk4::Label,  // the first line in that note
    more: gtk4::Label,   // "… n more lines" in it
}

#[derive(Clone)]
struct OutputsFold {
    area: gtk4::Box,       // the head and the outputs
    head: gtk4::Button,
    arrow: gtk4::Image,    // in that head
    prompt: gtk4::Label,   // Out [n] in it
    note: gtk4::Label,     // "n outputs hidden" in it
    outputs: gtk4::Widget,
}

static CSS_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn ensure_css() {
    if CSS_DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    // The arrows: the icons and colour of the explorer's tree expanders
    theme_add_css_str(c"\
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
.ipynb-tab button.ipynb-src-note:hover .ipynb-src-more { color: @fg_text; }");
}

fn s(text: std::ffi::CString) -> String {
    text.to_string_lossy().into_owned()
}

/// one or more with n for %u
fn counted(one: &str, more: &str, n: c_uint) -> String {
    let format = ntr(one, more, n as u64);
    String::from_utf8_lossy(&crate::glib::printf_u(&format, &[n])).into_owned()
}

fn heading_level(t: &IpynbTab, index: c_uint) -> c_uint {
    ipynb_outline_cell_level(Some(&t.doc.borrow()), index)
}

fn flag(t: &IpynbTab, index: c_uint, which: c_int) -> bool {
    t.doc.borrow().cell_flag(index, which)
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

/// The level of each cell and which cells are hidden (n_cells of each)
fn section_state(t: &IpynbTab) -> (Vec<c_uint>, Vec<bool>) {
    let doc = t.doc.borrow();
    let n = doc.n_cells() as usize;
    let levels: Vec<c_uint> = (0..n as c_uint).map(|i| ipynb_outline_cell_level(Some(&doc), i)).collect();
    let collapsed: Vec<i32> =
        (0..n as c_uint).map(|i| doc.cell_flag(i, IPYNB_FLAG_HEADING_COLLAPSED) as i32).collect();
    let mut hidden = vec![0; n];
    ipynb_outline_hidden(&levels, &collapsed, &mut hidden);
    (levels, hidden.into_iter().map(|h| h != 0).collect())
}

/// Show or hide the cells of the folded sections, the arrows and notes
/// (once every cell is built)
pub fn ipynb_fold_apply(t: &IpynbTab) {
    let n = t.doc.borrow().n_cells() as c_uint;
    if t.views.len() != n {
        return; // being built
    }
    let (levels, hidden) = section_state(t);
    for i in 0..n {
        let Some(view) = t.views.at(i as usize) else { continue };
        if let Some(cell) = view.parent() {
            cell.set_visible(!hidden[i as usize]);
        }
        let Some(parts) = t.views.fold(i).and_then(|f| f.heading.borrow().clone()) else { continue };
        let level = levels[i as usize];
        let folded = level > 0 && flag(t, i, IPYNB_FLAG_HEADING_COLLAPSED);
        parts.arrow.set_visible(level > 0);
        point_button(&parts.arrow, folded);
        parts.arrow.set_tooltip_text(Some(&s(if folded { tr("Unfold Section (Tab)") } else { tr("Fold Section (Tab)") })));
        let count = if folded { ipynb_outline_section_end(&levels, i).wrapping_sub(i).wrapping_sub(1) } else { 0 };
        parts.note.set_visible(count > 0);
        if count > 0 {
            parts.note.set_label(&counted("%u cell hidden", "%u cells hidden", count));
        }
    }
}

fn cell_hidden(t: &IpynbTab, index: c_uint) -> bool {
    t.views.at(index as usize).and_then(|v| v.parent()).is_some_and(|cell| !cell.is_visible())
}

fn set_collapsed(t: &IpynbTab, index: c_uint, on: bool) {
    let changed = t.doc.borrow_mut().set_cell_flag(index, IPYNB_FLAG_HEADING_COLLAPSED, on);
    if changed {
        ipynb_tab_mark_changed(t);
    }
}

fn focus_cell(t: &IpynbTab, index: c_uint) {
    // SAFETY: the tab, alive (borrowed)
    unsafe { ipynb_tab_focus_cell(t, index) };
}

/// Fold or unfold the section of the Markdown cell at index (Tab)
pub fn ipynb_fold_toggle_section(t: &IpynbTab, index: c_uint) {
    if heading_level(t, index) == 0 {
        return;
    }
    let collapsed = flag(t, index, IPYNB_FLAG_HEADING_COLLAPSED);
    set_collapsed(t, index, !collapsed);
    ipynb_fold_apply(t);
    // The current cell folded away: the heading takes the focus
    if cell_hidden(t, t.current.get()) {
        focus_cell(t, index);
    }
}

/// Fold every section, or unfold them all when all are folded (Shift+Tab)
pub fn ipynb_fold_cycle_all(t: &IpynbTab) {
    let n = t.doc.borrow().n_cells() as c_uint;
    let headings: Vec<c_uint> = (0..n).filter(|&i| heading_level(t, i) > 0).collect();
    if headings.is_empty() {
        return;
    }
    let all = headings.iter().all(|&i| flag(t, i, IPYNB_FLAG_HEADING_COLLAPSED));
    for i in headings {
        set_collapsed(t, i, !all);
    }
    ipynb_fold_apply(t);
    // Folded: the current cell goes to the heading still shown above it
    let mut at = t.current.get();
    while at > 0 && cell_hidden(t, at) {
        at -= 1;
    }
    if at != t.current.get() {
        focus_cell(t, at);
    }
}

/// Unfold the sections hiding the cell at index; true if it was hidden
pub fn ipynb_fold_reveal(t: &IpynbTab, index: c_uint) -> bool {
    let n = t.doc.borrow().n_cells() as c_uint;
    if index >= n || !cell_hidden(t, index) {
        return false;
    }
    let (levels, _hidden) = section_state(t);
    for i in 0..index {
        if levels[i as usize] > 0 && ipynb_outline_section_end(&levels, i) > index {
            set_collapsed(t, i, false);
        }
    }
    ipynb_fold_apply(t);
    true
}

/// The next cell shown after index (step 1) or before it (step -1), or
/// index when there is none
pub fn ipynb_fold_step(t: &IpynbTab, index: c_uint, step: c_int) -> c_uint {
    let n = t.views.len() as c_int;
    let mut i = (index as c_int).wrapping_add(step);
    while i >= 0 && i < n {
        if !cell_hidden(t, i as c_uint) {
            return i as c_uint;
        }
        i = i.wrapping_add(step);
    }
    index
}

/// A click toggles the section of the cell at index
fn on_section_click(t: &IpynbTab, button: &gtk4::Button, index: c_uint) {
    let weak = t.weak();
    button.connect_clicked(move |_| {
        if let Some(t) = weak.upgrade() {
            ipynb_fold_toggle_section(&t, index);
        }
    });
}

/// The fold arrow of a Markdown cell (shown while it has headings), first in
/// its head, and the note of the cells its folded section hides, at the
/// bottom of the cell; the parts kept with the cell's view
pub fn ipynb_fold_add_heading(t: &IpynbTab, index: c_uint, head: &gtk4::Box, cell: &gtk4::Box) {
    ensure_css();
    let arrow = fold_button(None, "ipynb-fold");
    arrow.set_valign(gtk4::Align::Center);
    arrow.set_visible(false);
    on_section_click(t, &arrow, index);
    head.prepend(&arrow);
    let note = fold_button(Some(""), "ipynb-fold-note");
    note.set_halign(gtk4::Align::Start);
    note.set_tooltip_text(Some(&s(tr("Unfold Section (Tab)"))));
    note.set_visible(false);
    on_section_click(t, &note, index);
    cell.append(&note);
    if let Some(fold) = t.views.fold(index) {
        fold.heading.replace(Some(Heading { arrow, note }));
    }
}

// --- Code ---
// The arrow first in a code cell's head folds its source: its first line
// stays in its place, with how many lines follow it.

fn blank(line: &str) -> bool {
    line.bytes().all(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r'))
}

/// The first line of source that is not blank and how many lines follow
/// it, None when every line is blank (g_strchomp() first, as the C did)
fn first_line(source: &[u8]) -> Option<(String, c_uint)> {
    let source = &source[..source.iter().position(|&c| c == 0).unwrap_or(source.len())];
    let valid = String::from_utf8(crate::glib::make_valid(source)).unwrap_or_default();
    let chomped = valid.trim_end_matches(|c: char| c.is_ascii_whitespace() || c == '\x0b');
    let lines: Vec<&str> = chomped.split('\n').collect();
    let first = lines.iter().position(|l| !blank(l))?;
    Some((lines[first].to_owned(), (lines.len() - first - 1) as c_uint))
}

/// Show the code of the code cell at index, or its note when folded
pub fn ipynb_fold_refresh_source(t: &IpynbTab, index: c_uint) {
    let Some(view) = t.views.at(index as usize) else { return };
    let Some(parts) = t.views.fold(index).and_then(|f| f.source.borrow().clone()) else { return };
    let folded = flag(t, index, IPYNB_FLAG_SOURCE_HIDDEN);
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
    let source = t.doc.borrow().source(index);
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
pub fn ipynb_fold_source_note(t: &IpynbTab, index: c_uint) -> Option<gtk4::Widget> {
    let note = t.views.fold(index)?.source.borrow().as_ref()?.note.clone();
    note.is_visible().then(|| note.upcast())
}

/// A click (or Enter) on the arrow or the note folds or unfolds the code
fn on_source_click(t: &IpynbTab, button: &gtk4::Button, index: c_uint) {
    let weak = t.weak();
    button.connect_clicked(move |button| {
        let Some(t) = weak.upgrade() else { return };
        let Some(view) = t.views.at(index as usize) else { return };
        let Some(parts) = t.views.fold(index).and_then(|f| f.source.borrow().clone()) else { return };
        let folded = flag(&t, index, IPYNB_FLAG_SOURCE_HIDDEN);
        let changed = t.doc.borrow_mut().set_cell_flag(index, IPYNB_FLAG_SOURCE_HIDDEN, !folded);
        if !changed {
            return;
        }
        ipynb_tab_mark_changed(&t);
        let to_code = folded && (*button == parts.note || parts.note.has_focus());
        ipynb_fold_refresh_source(&t, index);
        // Unfolded from its note (a click, Enter): typing goes on in the code
        if to_code {
            view.grab_focus();
        }
    });
}

/// The arrow folding the code of a code cell, first in its head, and the
/// note shown in place of the folded code (its first line), after view
pub fn ipynb_fold_add_source(t: &IpynbTab, index: c_uint, view: &gtk4::Widget, head: &gtk4::Box,
                             cell: &gtk4::Box) {
    ensure_css();
    let arrow = fold_button(None, "ipynb-fold");
    arrow.set_valign(gtk4::Align::Center);
    on_source_click(t, &arrow, index);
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
    on_source_click(t, &note, index);
    cell.insert_child_after(&note, Some(view));
    // SAFETY: the tab, alive (borrowed), and a widget of its cell at index
    unsafe { ipynb_tab_track_focus(t, note.upcast_ref::<gtk4::Widget>().as_ptr(), index) };
    ipynb_menu_attach(t, index, &note);
    if let Some(fold) = t.views.fold(index) {
        fold.source.replace(Some(SourceFold { arrow, note, first, more }));
    }
    ipynb_fold_refresh_source(t, index);
}

// --- Outputs ---
// A head over the outputs of a code cell, "▾ Out [n]:", folds them: then
// it reads "▸ Out [n]: 3 outputs hidden" and the outputs are hidden.

/// The code cell at index shows n_outputs outputs: shown, folded, or
/// nothing at all without outputs
pub fn ipynb_fold_refresh_outputs(t: &IpynbTab, index: c_uint, n_outputs: c_uint) {
    let Some(fold) = t.views.fold(index) else { return };
    let Some(parts) = fold.outputs.borrow().clone() else { return };
    let folded = flag(t, index, IPYNB_FLAG_OUTPUTS_HIDDEN);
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
    let count = t.doc.borrow().execution_count(index);
    parts.prompt.set_text(&if count >= 0 { format!("Out [{count}]:") } else { "Out:".to_owned() });
    if folded {
        parts.note.set_text(&counted("%u output hidden", "%u outputs hidden", n_outputs));
    }
    fold.out_count.set(n_outputs);
}

/// Put the outputs box of a code cell beside an arrow that hides them (a
/// note in their place); returns the widget to add to the cell
pub fn ipynb_fold_outputs_wrap(t: &IpynbTab, index: c_uint, outputs: &gtk4::Widget) -> gtk4::Box {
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
    let weak = t.weak();
    head.connect_clicked(move |_| {
        let Some(t) = weak.upgrade() else { return };
        let folded = flag(&t, index, IPYNB_FLAG_OUTPUTS_HIDDEN);
        let changed = t.doc.borrow_mut().set_cell_flag(index, IPYNB_FLAG_OUTPUTS_HIDDEN, !folded);
        if !changed {
            return;
        }
        ipynb_tab_mark_changed(&t);
        let count = t.views.fold(index).map_or(0, |f| f.out_count.get());
        ipynb_fold_refresh_outputs(&t, index, count);
    });
    area.append(&head);
    outputs.add_css_class("ipynb-out-box");
    area.append(outputs);
    ipynb_menu_attach(t, index, &head);
    if let Some(fold) = t.views.fold(index) {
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
