//! The cells of a Jupyter notebook tab (see ipynb_tab_private.rs): each cell
//! built from the notebook (its head: prompt, type, run time, actions; its
//! source view; a Markdown cell's rendered view; a code cell's outputs),
//! shown again after a run, built again after a change of their number,
//! order or type, the scroll position kept across that

use crate::gettext::tr;
use crate::jupyter::ipynb_complete::{ipynb_complete_attach, ipynb_complete_hide};
use crate::jupyter::ipynb_doc::*;
use crate::jupyter::ipynb_doc_outputs::ipynb_doc_cell_outputs;
use crate::jupyter::ipynb_fold::{ipynb_fold_add_heading, ipynb_fold_add_source, ipynb_fold_apply,
                                 ipynb_fold_cycle_all, ipynb_fold_outputs_wrap, ipynb_fold_refresh_outputs,
                                 ipynb_fold_reveal, ipynb_fold_source_note, ipynb_fold_toggle_section};
use crate::jupyter::ipynb_menu::{ipynb_menu_add_text, ipynb_menu_attach};
use crate::jupyter::ipynb_outline::ipynb_outline_cell_level;
use crate::jupyter::ipynb_output::{ipynb_output_new, IpynbOutput};
use crate::jupyter::ipynb_run::{ipynb_run_from, ipynb_run_range, ipynb_run_state};
use crate::jupyter::ipynb_select::{ipynb_select_add_head, ipynb_select_delete, ipynb_select_move,
                                   ipynb_select_set_type, ipynb_select_show};
use crate::jupyter::ipynb_tab::{ipynb_tab_update_info, tab_shown};
use crate::jupyter::ipynb_tab_private::*;
use crate::jupyter::ipynb_tagbar::ipynb_tagbar_cursor_moved;
use crate::markup::markdown::{ensure_markdown_tags, render_markdown_to_buffer};
use crate::theme::icons::icon_button;
use crate::theme::text_style::{buffer_language, view_monospace};
use crate::theme::text_tags::{text_tag_create, TagVal};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint, CStr};

const MAX_OUTPUT_LINES: c_uint = 200;

/// The parts of a cell shown again after a run, kept with its view (Views)
#[derive(Clone, Default)]
pub struct CellParts {
    pub rendered: Option<gtk4::TextView>, // a Markdown cell's rendered view
    pub prompt: Option<gtk4::Label>,      // a code cell's In [n] label
    pub time: Option<gtk4::Label>,        // a code cell's run time label
    pub outputs: Option<gtk4::Box>,       // a code cell's outputs box
}

fn tr_s(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// Build the cells again once the signal being handled is over (after a
/// change of their number, order or type), then focus the cell at focus
pub fn ipynb_tab_queue_rebuild(t: &IpynbTab, focus: c_uint) {
    t.focus_after.set(focus);
    if t.rebuild_source.is_set() {
        return;
    }
    let weak = t.weak();
    t.rebuild_source.set(glib::idle_add_local_once(move || {
        let Some(t) = weak.upgrade() else { return };
        t.rebuild_source.forget();
        if t.closed.get() == 0 {
            rebuild(&t);
        }
    }));
}

/// Build every cell again (the kernel's language changed)
pub fn ipynb_tab_rebuild_cells(t: &IpynbTab) {
    ipynb_tab_queue_rebuild(t, t.current.get());
}

/// The rendered view of the Markdown cell at index when it is shown
fn shown_rendered(t: &IpynbTab, index: c_uint) -> Option<gtk4::TextView> {
    t.views.parts(index)?.rendered.filter(|r| r.is_visible())
}

/// Focus the cell at index (the last past the end): its rendered view, the
/// note of its folded code or its source
pub fn ipynb_tab_focus_cell(t: &IpynbTab, index: c_uint) {
    let n = t.views.len();
    if n == 0 {
        return;
    }
    let index = index.min(n - 1);
    ipynb_fold_reveal(t, index);
    let target = shown_rendered(t, index)
        .map(|r| r.upcast::<gtk4::Widget>())
        .or_else(|| ipynb_fold_source_note(t, index))
        .or_else(|| t.views.at(index as usize));
    if let Some(w) = target {
        w.grab_focus();
    }
}

// --- Rendered Markdown cells ---

/// Show the Markdown cell at index rendered, or as its source (focused)
fn show_markdown(t: &IpynbTab, index: c_uint, render: bool) {
    let Some(view) = t.views.at(index as usize) else { return };
    let Some(rendered) = t.views.parts(index).and_then(|p| p.rendered) else { return };
    let key = t.doc.borrow().cell_key(index);
    let source = t.doc.borrow().cell_markdown(index);
    let source = &source[..source.iter().position(|&c| c == 0).unwrap_or(source.len())];
    let valid = crate::glib::make_valid(source);
    // An empty cell has nothing to show: it stays as source
    let render = render && !valid.iter().all(|&c| crate::glib::is_space(c));
    if render {
        t.editing.remove(key);
        let buffer = rendered.buffer();
        let path = t.path.string();
        render_markdown_to_buffer(&buffer, Some(&rendered), &valid, path.as_deref().map(str::as_bytes), false, None,
                                  0);
        // A heading on the first line: no space above it, under the cell bar
        let start = buffer.start_iter();
        let mut end = start;
        end.forward_to_line_end();
        buffer.apply_tag_by_name("ipynb_first_line", &start, &end);
        ipynb_fold_apply(t); // its headings may have changed
    } else {
        t.editing.add(key);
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
pub fn ipynb_tab_render_cell(t: &IpynbTab, index: c_uint) {
    show_markdown(t, index, true);
}

/// The modifiers of the keys of the tab
pub(crate) fn key_mods(state: gdk::ffi::GdkModifierType) -> gdk::ffi::GdkModifierType {
    state & (gdk::ffi::GDK_CONTROL_MASK | gdk::ffi::GDK_ALT_MASK | gdk::ffi::GDK_SHIFT_MASK | gdk::ffi::GDK_SUPER_MASK)
}

/// Enter on a rendered cell: edit its source; Tab: fold its section,
/// Shift+Tab: every section
fn on_rendered_key(t: &IpynbTab, index: c_uint, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    let mods = state
        & (gdk::ModifierType::CONTROL_MASK
            | gdk::ModifierType::ALT_MASK
            | gdk::ModifierType::SHIFT_MASK
            | gdk::ModifierType::SUPER_MASK);
    if keyval == gdk::Key::ISO_Left_Tab || (keyval == gdk::Key::Tab && mods == gdk::ModifierType::SHIFT_MASK) {
        ipynb_fold_cycle_all(t);
        return glib::Propagation::Stop;
    }
    if keyval == gdk::Key::Tab && mods.is_empty() {
        if ipynb_outline_cell_level(Some(&t.doc.borrow()), index) == 0 {
            return glib::Propagation::Proceed;
        }
        ipynb_fold_toggle_section(t, index);
        return glib::Propagation::Stop;
    }
    if !matches!(keyval, gdk::Key::Return | gdk::Key::KP_Enter) || !mods.is_empty() {
        return glib::Propagation::Proceed;
    }
    show_markdown(t, index, false);
    glib::Propagation::Stop
}

/// Insert a cell (the cells are built again, then it has the focus)
pub fn ipynb_tab_insert_cell(t: &IpynbTab, at: c_uint, kind: c_int) {
    let index = t.doc.borrow_mut().insert_cell(at, kind);
    ipynb_tab_mark_changed(t);
    ipynb_tab_queue_rebuild(t, index);
}

fn set_current(t: &IpynbTab, index: c_uint) {
    t.current.set(index);
    ipynb_select_show(t);
    for i in 0..t.views.len() {
        let Some(cell) = t.views.at(i as usize).and_then(|v| v.parent()) else { continue };
        if i == index {
            cell.add_css_class("ipynb-current");
        } else {
            cell.remove_css_class("ipynb-current");
        }
    }
    // SAFETY: the tab, alive (borrowed)
    unsafe { ipynb_tagbar_cursor_moved(t) };
}

/// widget (of the cell at index) focused: that cell is the current one
pub fn ipynb_tab_track_focus(t: &IpynbTab, widget: &impl IsA<gtk4::Widget>, index: c_uint) {
    let focus = gtk4::EventControllerFocus::new();
    let weak = t.weak();
    focus.connect_enter(move |_| {
        let Some(t) = weak.upgrade() else { return };
        // Another cell focused, not to extend the selection: it is dropped
        if t.extending.get() == 0 && index != t.current.get() {
            t.anchor.set(0);
        }
        set_current(&t, index);
    });
    widget.add_controller(focus);
}

/// The wheel over a rendered cell scrolls the cells: its own scrolled window
/// (horizontal only) would take the vertical wheel for itself (Shift+wheel
/// goes on, to a wide table)
fn on_rendered_scroll(t: &IpynbTab, ctrl: &gtk4::EventControllerScroll, dy: f64) -> glib::Propagation {
    let Some(scroll) = t.scroll.opt() else { return glib::Propagation::Proceed };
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
fn rendered_view_new(t: &IpynbTab, index: c_uint) -> (gtk4::ScrolledWindow, gtk4::TextView) {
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
    text_tag_create(&buffer, Some(c"ipynb_first_line"), true, &[(c"pixels-above-lines", TagVal::I(0))]);
    rendered.set_tooltip_text(Some(&tr_s("Double-click or Enter to edit the Markdown")));
    ipynb_tab_track_focus(t, &rendered, index);
    // Capture: before the view's own double click (select a word)
    let click = gtk4::GestureClick::new();
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = t.weak();
    click.connect_pressed(move |gesture, n_press, _, _| {
        if n_press != 2 {
            return;
        }
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        if let Some(t) = weak.upgrade() {
            show_markdown(&t, index, false);
        }
    });
    rendered.add_controller(click);
    let keys = gtk4::EventControllerKey::new();
    let weak = t.weak();
    keys.connect_key_pressed(move |_, keyval, _, state| match weak.upgrade() {
        Some(t) => on_rendered_key(&t, index, keyval, state),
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
    let weak = t.weak();
    wheel.connect_scroll(move |ctrl, _, dy| match weak.upgrade() {
        Some(t) => on_rendered_scroll(&t, ctrl, dy),
        None => glib::Propagation::Proceed,
    });
    frame.add_controller(wheel);
    frame.set_visible(false);
    (frame, rendered)
}

/// The type of a cell: a menu button like the kernel one of the bar
fn type_menu_new(t: &IpynbTab, index: c_uint, current: c_int) -> gtk4::MenuButton {
    let types = [(IPYNB_CELL_CODE, tr_s("Code")), (IPYNB_CELL_MARKDOWN, tr_s("Markdown")), (IPYNB_CELL_RAW, tr_s("Raw"))];
    let button = gtk4::MenuButton::new();
    button.set_has_frame(false);
    button.set_always_show_arrow(true);
    button.set_focusable(false);
    button.set_tooltip_text(Some(&tr_s("Cell Type")));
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
        let weak = t.weak();
        item.connect_clicked(move |item| {
            if let Some(popover) = item.ancestor(gtk4::Popover::static_type()).and_downcast::<gtk4::Popover>() {
                popover.popdown();
            }
            if let Some(t) = weak.upgrade() {
                ipynb_select_set_type(&t, index, kind);
            }
        });
        menu.append(&item);
    }
    popover.set_child(Some(&menu));
    button.set_popover(Some(&popover));
    button
}

/// A button of the cell's actions: run applied to the cell at index
fn cell_button(t: &IpynbTab, index: c_uint, icon: &CStr, tooltip: &str, run: fn(&IpynbTab, c_uint)) -> gtk4::Button {
    let tooltip = std::ffi::CString::new(tooltip).unwrap_or_default();
    let b = icon_button(icon, Some(&tooltip));
    let weak = t.weak();
    b.connect_clicked(move |_| {
        if let Some(t) = weak.upgrade() {
            run(&t, index);
        }
    });
    b
}

/// The file name the source is highlighted as: the kernel's extension, or
/// one for its language
fn code_name(t: &IpynbTab) -> String {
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
    let doc = t.doc.borrow();
    let ext = doc.file_extension().map(|e| e.to_string_lossy().into_owned()).or_else(|| {
        let lang = doc.language()?.to_bytes();
        KNOWN.iter().find(|(l, _)| l.as_bytes().eq_ignore_ascii_case(lang)).map(|(_, e)| (*e).to_owned())
    });
    let ext = ext.unwrap_or_else(|| ".py".to_owned()); // most notebooks
    format!("cell{}{ext}", if ext.starts_with('.') { "" } else { "." })
}

/// Fill box (emptied first) with the outputs of the code cell at index,
/// under their Out [n] head (ipynb_fold.rs); hidden without outputs, or
/// when folded
fn fill_outputs(t: &IpynbTab, index: c_uint, bx: &gtk4::Box) {
    while let Some(child) = bx.first_child() {
        bx.remove(&child);
    }
    let widgets: Vec<gtk4::Widget> = {
        let doc = t.doc.borrow();
        let path = t.path.get();
        // SAFETY: the tab's doc; the array holds IpynbOutputs, freed with it;
        // the root a live widget and the path NULL or a C string
        unsafe {
            let outputs = ipynb_doc_cell_outputs(&*doc, index, MAX_OUTPUT_LINES);
            let n = (*outputs).len as usize;
            let w = (0..n)
                .map(|i| ipynb_output_new(*(*outputs).pdata.add(i) as *const IpynbOutput, t.root.get(), path))
                .collect();
            glib::ffi::g_ptr_array_unref(outputs.cast());
            w
        }
    };
    for w in &widgets {
        bx.append(w);
    }
    ipynb_fold_refresh_outputs(t, index, widgets.len() as c_uint);
}

/// The In [n] prompt of the code cell at index: [*] while it runs or waits
fn set_prompt(t: &IpynbTab, index: c_uint, label: &gtk4::Label) {
    let (count, key) = {
        let doc = t.doc.borrow();
        (doc.execution_count(index), doc.cell_key(index))
    };
    let prompt = if t.running.contains(key) {
        "In [*]:".to_owned()
    } else if count >= 0 {
        format!("In [{count}]:")
    } else {
        "In [ ]:".to_owned()
    };
    label.set_text(&prompt);
}

/// The colour of each run state (IpynbRunState order)
const RUN_CLASSES: [&str; 5] = ["", "ipynb-run-waiting", "ipynb-run-running", "ipynb-run-ok", "ipynb-run-error"];

fn set_run_class(label: &gtk4::Label, state: IpynbRunState) {
    for (i, class) in RUN_CLASSES.iter().enumerate().skip(1) {
        if i as IpynbRunState == state {
            label.add_css_class(class);
        } else {
            label.remove_css_class(class);
        }
    }
}

/// Show the run state of the code cell at index again (its prompt's colour,
/// the time in its head)
pub fn ipynb_tab_refresh_time(t: &IpynbTab, index: c_uint) {
    let Some(parts) = t.views.parts(index) else { return };
    let Some(label) = parts.time else { return };
    let mut text = std::ptr::null_mut();
    // SAFETY: the tab, alive (borrowed); text taken (g_free) below
    let (state, text) = unsafe {
        let state = ipynb_run_state(t, index, &mut text);
        (state, crate::glib::take(text))
    };
    label.set_text(&String::from_utf8_lossy(text.as_deref().unwrap_or_default()));
    label.set_visible(text.is_some());
    set_run_class(&label, state);
    if let Some(prompt) = parts.prompt {
        set_run_class(&prompt, state);
    }
}

/// Show the prompt and outputs of the cell at index again (after a run),
/// leaving its source and the other cells as they are
pub fn ipynb_tab_refresh_cell(t: &IpynbTab, index: c_uint) {
    let Some(parts) = t.views.parts(index) else { return };
    if let Some(prompt) = &parts.prompt {
        set_prompt(t, index, prompt);
    }
    if let Some(outputs) = &parts.outputs {
        fill_outputs(t, index, outputs);
    }
    ipynb_tab_refresh_time(t, index);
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

/// The cell at index
fn build_cell(t: &IpynbTab, index: c_uint) -> gtk4::Box {
    let kind = t.doc.borrow().cell_type(index);
    let cell = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    cell.add_css_class("ipynb-cell");
    let mut parts = CellParts::default();

    // Head: prompt, type, actions
    let head = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    head.add_css_class("ipynb-cell-head");
    if kind == IPYNB_CELL_CODE {
        let prompt = gtk4::Label::new(None);
        set_prompt(t, index, &prompt);
        head.append(&prompt);
        parts.prompt = Some(prompt);
    }
    head.append(&type_menu_new(t, index, kind));
    let spacer = gtk4::Label::new(None);
    spacer.set_hexpand(true);
    head.append(&spacer);
    if kind == IPYNB_CELL_CODE {
        let time = gtk4::Label::new(None);
        time.add_css_class("ipynb-time");
        time.set_tooltip_text(Some(&tr_s("Time the Last Run Took")));
        head.append(&time);
        parts.time = Some(time);
    }
    // The actions, spaced as the explorer's toolbar buttons (sidebar-icon-btn)
    let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    actions.add_css_class("ipynb-cell-actions");
    // SAFETY (the two run actions): the tab, alive (upgraded)
    if kind == IPYNB_CELL_CODE {
        actions.append(&cell_button(t, index, c"go-next", &tr_s("Run Cell (Ctrl+Enter)"), |t, i| unsafe {
            ipynb_run_range(t, i)
        }));
        actions.append(&cell_button(t, index, c"cell-run-below", &tr_s("Run This Cell and the Ones Below"), |t, i| unsafe {
            ipynb_run_from(t, i)
        }));
    }
    actions.append(&cell_button(t, index, c"pan-up", &tr_s("Move Cell Up (Alt+Up)"), |t, i| ipynb_select_move(t, i, -1)));
    actions.append(&cell_button(t, index, c"pan-down", &tr_s("Move Cell Down (Alt+Down)"), |t, i| {
        ipynb_select_move(t, i, 1)
    }));
    actions.append(&cell_button(t, index, c"cell-add-above", &tr_s("Insert Code Cell Above (Alt+Shift+Enter)"), |t, i| {
        ipynb_tab_insert_cell(t, i, IPYNB_CELL_CODE)
    }));
    actions.append(&cell_button(t, index, c"cell-add-below", &tr_s("Insert Code Cell Below (Alt+Enter)"), |t, i| {
        ipynb_tab_insert_cell(t, i.wrapping_add(1), IPYNB_CELL_CODE)
    }));
    actions.append(&cell_button(t, index, c"user-trash", &tr_s("Delete Cell (Alt+Delete)"), ipynb_select_delete));
    head.append(&actions);
    ipynb_select_add_head(t, index, head.upcast_ref());
    ipynb_menu_attach(t, index, &head);
    cell.append(&head);

    // Source
    let (buffer, view) = source_view();
    if kind != IPYNB_CELL_RAW {
        let name = if kind == IPYNB_CELL_CODE { code_name(t) } else { "cell.md".to_owned() };
        buffer_language(&buffer, Some(name.as_bytes()), false);
    }
    let source = t.doc.borrow().cell_markdown(index);
    let source = &source[..source.iter().position(|&c| c == 0).unwrap_or(source.len())];
    let valid = String::from_utf8(crate::glib::make_valid(source)).unwrap_or_default();
    t.building.set(1);
    buffer.set_text(&valid);
    t.building.set(0);
    buffer.set_modified(false);
    let weak = t.weak();
    buffer.connect_changed(move |buffer| {
        let Some(t) = weak.upgrade() else { return };
        if t.building.get() != 0 || t.closed.get() != 0 {
            return;
        }
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
        t.doc.borrow_mut().set_source(index, text.as_bytes());
        ipynb_tab_mark_changed(&t);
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
    ipynb_tab_track_focus(t, &view, index);
    ipynb_menu_add_text(t, index, &view);
    cell.append(&view);
    t.views.push(view.upcast_ref());

    if kind == IPYNB_CELL_MARKDOWN {
        let (frame, rendered) = rendered_view_new(t, index);
        cell.append(&frame);
        parts.rendered = Some(rendered);
        t.views.set_parts(index, parts.clone());
        ipynb_fold_add_heading(t, index, &head, &cell);
        let key = t.doc.borrow().cell_key(index);
        if !t.editing.contains(key) {
            show_markdown(t, index, true);
        }
    }

    if kind == IPYNB_CELL_CODE {
        ipynb_complete_attach(t, &view);
        ipynb_fold_add_source(t, index, view.upcast_ref(), &head, &cell);
        let outputs = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let area = ipynb_fold_outputs_wrap(t, index, outputs.upcast_ref());
        cell.append(&area);
        fill_outputs(t, index, &outputs);
        parts.outputs = Some(outputs);
        t.views.set_parts(index, parts);
        ipynb_tab_refresh_time(t, index);
    }
    cell
}

// --- The scroll position across a rebuild ---

pub(crate) fn stop_keeping_scroll(t: &IpynbTab) {
    let Some((clock, handler)) = t.scroll_clock.take() else { return };
    // (gone already when the clock's window went: its handlers with it)
    // SAFETY: a live frame clock (held) and one of its handler ids
    let connected = unsafe {
        glib::gobject_ffi::g_signal_handler_is_connected(clock.as_ptr().cast(), handler.as_raw()) != 0
    };
    if connected {
        clock.disconnect(handler);
    }
}

/// The new cells laid out (before they are painted): the view back where it
/// was, then moved just enough to show the cell with the focus. Removing
/// the cells had taken it to the top, and the focus given to a cell not yet
/// laid out does not scroll to it. Done again at each layout until the
/// height of the cells stays the same (a text view takes the height of its
/// lines a frame after it shows, on_view_map()).
fn on_rebuilt_layout(t: &IpynbTab) {
    let (Some(scroll), Some(cells)) = (t.scroll.opt(), t.cells_box.opt()) else { return };
    let adj = scroll.vadjustment();
    let upper = adj.upper();
    t.scroll_layouts.set(t.scroll_layouts.get() + 1);
    if (t.scroll_layouts.get() > 3 && upper == t.scroll_upper.get()) || t.scroll_layouts.get() > 30 {
        stop_keeping_scroll(t);
        return;
    }
    t.scroll_upper.set(upper);
    let mut value = t.scroll_keep.get();
    let page = adj.page_size();
    let cell = t.views.at(t.current.get() as usize).and_then(|v| v.parent());
    if let Some(b) = cell.filter(|c| c.is_visible()).and_then(|c| c.compute_bounds(&cells)) {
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

fn keep_scroll(t: &IpynbTab) {
    stop_keeping_scroll(t);
    let Some(scroll) = t.scroll.opt() else { return };
    let Some(clock) = scroll.frame_clock() else { return }; // not shown yet: nothing to keep
    t.scroll_keep.set(scroll.vadjustment().value());
    t.scroll_layouts.set(0);
    t.scroll_upper.set(-1.0);
    // After GtkWindow's own handler, which lays out the widgets
    let weak = t.weak();
    let handler = clock.connect_layout(move |_| {
        if let Some(t) = weak.upgrade() {
            on_rebuilt_layout(&t);
        }
    });
    t.scroll_clock.replace(Some((clock, handler)));
}

pub(crate) fn rebuild(t: &IpynbTab) {
    t.rebuild_source.remove();
    ipynb_complete_hide(t);
    keep_scroll(t);
    let Some(cells) = t.cells_box.opt() else { return };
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
    t.views.clear();
    let mut i = 0;
    while i < t.doc.borrow().n_cells() as c_uint {
        let cell = build_cell(t, i);
        cells.append(&cell);
        i += 1;
    }
    ipynb_fold_apply(t);
    // SAFETY: the tab, alive (borrowed)
    unsafe { ipynb_tab_update_info(t) };
    let n = t.views.len();
    let focus = t.focus_after.get().min(n.saturating_sub(1));
    set_current(t, focus);
    // SAFETY: the tab, alive (borrowed)
    if unsafe { tab_shown(t) } && t.root.widget().is_some_and(|r| r.is_mapped()) {
        ipynb_tab_focus_cell(t, focus);
    }
}
