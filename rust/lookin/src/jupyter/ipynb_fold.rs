//! Folding in the Jupyter notebook tab (see ipynb_tab_private.rs): the
//! sections under the Markdown headings, and the outputs of the code cells.
//! What is folded is kept in the cells' metadata as JupyterLab keeps it
//! (ipynb_doc_cell_flag()), so it is saved with the notebook.
//!
//! Written on the C API of GTK, as the C was.

use crate::gettext::{ntr, tr_static};
use crate::glib::Gboolean;
use crate::jupyter::ipynb_doc::*;
use crate::jupyter::ipynb_menu::ipynb_menu_attach;
use crate::jupyter::ipynb_outline::{ipynb_outline_cell_level, ipynb_outline_hidden, ipynb_outline_section_end};
use crate::jupyter::ipynb_tab_private::*;
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Clicked = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);

const FOLD_INDEX_KEY: &CStr = c"lookin-ipynb-fold-index"; // on an arrow or a note: its cell
const FOLD_ARROW_KEY: &CStr = c"lookin-ipynb-fold-arrow"; // on a Markdown cell's view: its section arrow
const FOLD_NOTE_KEY: &CStr = c"lookin-ipynb-fold-note"; // on a Markdown cell's view: "n cells hidden"
const OUT_HEAD_KEY: &CStr = c"lookin-ipynb-out-head"; // on a code cell's view: the head of its outputs
const OUT_ARROW_KEY: &CStr = c"lookin-ipynb-out-arrow"; // on a code cell's view: the arrow of that head
const OUT_PROMPT_KEY: &CStr = c"lookin-ipynb-out-prompt"; // on a code cell's view: Out [n] in that head
const OUT_NOTE_KEY: &CStr = c"lookin-ipynb-out-note"; // on a code cell's view: "n outputs hidden" in it
const OUT_AREA_KEY: &CStr = c"lookin-ipynb-out-area"; // on a code cell's view: the head and the outputs
const OUT_BOX_KEY: &CStr = c"lookin-ipynb-out-box"; // on a code cell's view: the outputs
const SRC_ARROW_KEY: &CStr = c"lookin-ipynb-src-arrow"; // on a code cell's view: its code arrow
const SRC_NOTE_KEY: &CStr = c"lookin-ipynb-src-note"; // on a code cell's view: shown for its folded code
const SRC_FIRST_KEY: &CStr = c"lookin-ipynb-src-first"; // on a code cell's view: the first line in that note
const SRC_MORE_KEY: &CStr = c"lookin-ipynb-src-more"; // on a code cell's view: "… n more lines" in it
const OUT_COUNT_KEY: &CStr = c"lookin-ipynb-out-count"; // on a code cell's view: how many outputs it shows

static CSS_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

unsafe fn ensure_css() {
    if CSS_DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    // The arrows: the icons and colour of the explorer's tree expanders
    theme_add_css(concat!(
        ".ipynb-tab button.ipynb-fold { padding: 0; min-width: 16px; min-height: 16px; border: none;",
        " background: none; box-shadow: none; color: @fg; }",
        ".ipynb-tab button.ipynb-fold:hover { color: @fg_bright; }",
        ".ipynb-tab button.ipynb-fold-note { padding: 2px 10px 4px 10px; border: none; background: none;",
        " box-shadow: none; color: @fg_muted; font-style: italic; }",
        ".ipynb-tab button.ipynb-fold-note:hover { color: @fg_text; }",
        // The head of the outputs: a strip like the cell's head, a line under it
        ".ipynb-tab button.ipynb-out-head { padding: 4px 4px 3px 8px; min-height: 23px; border: none;",
        " border-radius: 0; border-bottom: 1px solid @border; background: none; box-shadow: none; }",
        ".ipynb-tab button.ipynb-out-head.ipynb-folded { border-bottom: none; }",
        ".ipynb-tab .ipynb-out-box { padding: 6px 10px; }",
        ".ipynb-tab .ipynb-fold-arrow { color: @fg; }",
        ".ipynb-tab button.ipynb-out-head:hover .ipynb-fold-arrow,",
        " .ipynb-tab button.ipynb-out-head:hover .ipynb-out-prompt { color: @fg_bright; }",
        ".ipynb-tab .ipynb-out-note { color: @fg_muted; font-style: italic; }",
        // Folded code: its first line where the code was
        ".ipynb-tab button.ipynb-src-note { padding: 6px 10px; border: none; border-radius: 0;",
        " background-color: @bg_block; box-shadow: none; }",
        ".ipynb-tab .ipynb-src-first { color: @fg_text; font-family: @font_code; font-size: @size_code; }",
        ".ipynb-tab .ipynb-src-more { color: @fg_muted; font-style: italic; }",
        ".ipynb-tab button.ipynb-src-note:hover .ipynb-src-more { color: @fg_text; }\0"
    )
    .as_ptr()
    .cast());
}

unsafe fn doc(t: &IpynbTab) -> *mut IpynbDoc {
    let t = std::ptr::from_ref(t).cast_mut();
    (*t).doc.get().cast()
}

unsafe fn view_at(t: &IpynbTab, index: c_uint) -> *mut Widget {
    let t = std::ptr::from_ref(t).cast_mut();
    if index < n_views(&*t) { view_index(&*t, index) } else { null_mut() }
}

unsafe fn fold_index(widget: *mut Widget) -> c_uint {
    get_data(widget.cast(), FOLD_INDEX_KEY) as usize as c_uint
}

unsafe fn data_widget(object: *mut Widget, key: &CStr) -> *mut Widget {
    get_data(object.cast(), key) as *mut Widget
}

unsafe fn set_text_counted(set: unsafe fn(*mut Widget, *const c_char), w: *mut Widget, one: &str, more: &str,
                           n: c_uint) {
    let format = ntr(one, more, n as u64);
    let text = CString::new(crate::glib::printf_u(&format, &[n])).unwrap_or_default();
    set(w, text.as_ptr());
}

unsafe fn button_set_label(w: *mut Widget, text: *const c_char) {
    gtk::gtk_button_set_label(w.cast(), text);
}

unsafe fn label_set_text(w: *mut Widget, text: *const c_char) {
    gtk::gtk_label_set_text(w.cast(), text);
}

/// A flat button for the cell at index: a note (text), or an arrow when
/// text is NULL
unsafe fn fold_button(index: c_uint, text: *const c_char, css_class: &CStr) -> *mut Widget {
    let b = if !text.is_null() { gtk::gtk_button_new_with_label(text) } else { gtk::gtk_button_new() };
    if text.is_null() {
        gtk::gtk_button_set_child(b.cast(), gtk::gtk_image_new());
    }
    gtk::gtk_widget_add_css_class(b, css_class.as_ptr());
    gtk::gtk_widget_set_focus_on_click(b, 0);
    gtk::gtk_widget_set_valign(b, gtk::GTK_ALIGN_START);
    set_data(b.cast(), FOLD_INDEX_KEY, index as usize as *mut c_void);
    b
}

/// Point an arrow (a GtkImage, or a button showing one) right (folded) or
/// down, with the icons GTK's tree expanders use (built into GTK; the right
/// one mirrored right to left)
unsafe fn set_arrow(arrow: *mut Widget, folded: bool) {
    let image = if is_a(arrow.cast(), gtk::gtk_button_get_type()) { gtk::gtk_button_get_child(arrow.cast()) } else { arrow };
    gtk::gtk_image_set_from_icon_name(image.cast(),
                                      if folded { c"pan-end-symbolic".as_ptr() } else { c"pan-down-symbolic".as_ptr() });
}

// --- Sections ---

/// The level of each cell and which cells are hidden (n_cells of each)
unsafe fn section_state(t: &IpynbTab) -> (Vec<c_uint>, Vec<Gboolean>) {
    let t = std::ptr::from_ref(t).cast_mut();
    let n = (*t).doc.borrow().n_cells() as c_uint;
    let size = n.max(1) as usize;
    let mut levels = vec![0 as c_uint; size];
    let mut collapsed = vec![0 as Gboolean; size];
    let mut hidden = vec![0 as Gboolean; size];
    for i in 0..n {
        levels[i as usize] = ipynb_outline_cell_level((*t).doc.get().cast::<crate::jupyter::ipynb_doc::IpynbDoc>().as_ref(), i);
        collapsed[i as usize] = (*t).doc.borrow().cell_flag(i, IPYNB_FLAG_HEADING_COLLAPSED) as Gboolean;
    }
    let n = n as usize;
    ipynb_outline_hidden(&levels[..n], &collapsed[..n], &mut hidden[..n]);
    (levels, hidden)
}

/// Show or hide the cells of the folded sections, the arrows and notes
/// (once every cell is built)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_fold_apply(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    let n = (*t).doc.borrow().n_cells() as c_uint;
    if n_views(&*t) != n {
        return; // being built
    }
    let (levels, hidden) = section_state(&*t);
    for i in 0..n {
        let view = view_at(&*t, i);
        gtk::gtk_widget_set_visible(gtk::gtk_widget_get_parent(view), (hidden[i as usize] == 0) as Gboolean);
        let arrow = data_widget(view, FOLD_ARROW_KEY);
        let note = data_widget(view, FOLD_NOTE_KEY);
        if arrow.is_null() || note.is_null() {
            continue;
        }
        let level = levels[i as usize];
        let folded = level > 0 && (*t).doc.borrow().cell_flag(i, IPYNB_FLAG_HEADING_COLLAPSED);
        gtk::gtk_widget_set_visible(arrow, (level > 0) as Gboolean);
        set_arrow(arrow, folded);
        gtk::gtk_widget_set_tooltip_text(arrow, if folded { tr_static("Unfold Section (Tab)") } else { tr_static("Fold Section (Tab)") });
        let count = if folded { ipynb_outline_section_end(&levels[..n as usize], i).wrapping_sub(i).wrapping_sub(1) } else { 0 };
        gtk::gtk_widget_set_visible(note, (count > 0) as Gboolean);
        if count > 0 {
            set_text_counted(button_set_label, note, "%u cell hidden", "%u cells hidden", count);
        }
    }
}

unsafe fn cell_hidden(t: &IpynbTab, index: c_uint) -> bool {
    let t = std::ptr::from_ref(t).cast_mut();
    let view = view_at(&*t, index);
    !view.is_null() && gtk::gtk_widget_get_visible(gtk::gtk_widget_get_parent(view)) == 0
}

unsafe fn set_collapsed(t: &IpynbTab, index: c_uint, on: bool) {
    let t = std::ptr::from_ref(t).cast_mut();
    if (*t).doc.borrow_mut().set_cell_flag(index, IPYNB_FLAG_HEADING_COLLAPSED, on) {
        ipynb_tab_mark_changed(&*t);
    }
}

/// Fold or unfold the section of the Markdown cell at index (Tab)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_fold_toggle_section(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    if ipynb_outline_cell_level((*t).doc.get().cast::<crate::jupyter::ipynb_doc::IpynbDoc>().as_ref(), index) == 0 {
        return;
    }
    let collapsed = (*t).doc.borrow().cell_flag(index, IPYNB_FLAG_HEADING_COLLAPSED);
    set_collapsed(&*t, index, !collapsed);
    ipynb_fold_apply(&*t);
    // The current cell folded away: the heading takes the focus
    if cell_hidden(&*t, (*t).current.get()) {
        ipynb_tab_focus_cell(&*t, index);
    }
}

/// Fold every section, or unfold them all when all are folded (Shift+Tab)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_fold_cycle_all(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    let n = (*t).doc.borrow().n_cells() as c_uint;
    let mut all = true;
    let mut any = false;
    for i in 0..n {
        if ipynb_outline_cell_level((*t).doc.get().cast::<crate::jupyter::ipynb_doc::IpynbDoc>().as_ref(), i) == 0 {
            continue;
        }
        any = true;
        if !(*t).doc.borrow().cell_flag(i, IPYNB_FLAG_HEADING_COLLAPSED) {
            all = false;
        }
    }
    if !any {
        return;
    }
    for i in 0..n {
        if ipynb_outline_cell_level((*t).doc.get().cast::<crate::jupyter::ipynb_doc::IpynbDoc>().as_ref(), i) > 0 {
            set_collapsed(&*t, i, !all);
        }
    }
    ipynb_fold_apply(&*t);
    // Folded: the current cell goes to the heading still shown above it
    let mut at = (*t).current.get();
    while at > 0 && cell_hidden(&*t, at) {
        at -= 1;
    }
    if at != (*t).current.get() {
        ipynb_tab_focus_cell(&*t, at);
    }
}

/// Unfold the sections hiding the cell at index; TRUE if it was hidden
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_fold_reveal(t: &IpynbTab, index: c_uint) -> Gboolean {
    let t = std::ptr::from_ref(t).cast_mut();
    let n = (*t).doc.borrow().n_cells() as c_uint;
    if index >= n || !cell_hidden(&*t, index) {
        return 0;
    }
    let (levels, _hidden) = section_state(&*t);
    for i in 0..index {
        if levels[i as usize] > 0 && ipynb_outline_section_end(&levels[..n as usize], i) > index {
            set_collapsed(&*t, i, false);
        }
    }
    ipynb_fold_apply(&*t);
    1
}

/// The next cell shown after index (step 1) or before it (step -1), or
/// index when there is none
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_fold_step(t: &IpynbTab, index: c_uint, step: c_int) -> c_uint {
    let t = std::ptr::from_ref(t).cast_mut();
    let n = n_views(&*t) as c_int;
    let mut i = (index as c_int).wrapping_add(step);
    while i >= 0 && i < n {
        if !cell_hidden(&*t, i as c_uint) {
            return i as c_uint;
        }
        i = i.wrapping_add(step);
    }
    index
}

unsafe extern "C" fn on_section_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    ipynb_fold_toggle_section(&*(data.cast()), fold_index(button.cast()));
}

/// The fold arrow of a Markdown cell (shown while it has headings), first in
/// its head, and the note of the cells its folded section hides, at the
/// bottom of the cell; view is the cell's source view
///
/// # Safety
/// `t` is a notebook tab, the widgets those of its cell at index.
pub unsafe fn ipynb_fold_add_heading(t: &IpynbTab, index: c_uint, view: *mut Widget, head: *mut Widget,
                                                cell: *mut Widget) {
    let t = std::ptr::from_ref(t).cast_mut();
    ensure_css();
    let arrow = fold_button(index, null(), c"ipynb-fold");
    gtk::gtk_widget_set_valign(arrow, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_visible(arrow, 0);
    connect(arrow.cast(), c"clicked", on_section_clicked as Clicked, t.cast());
    gtk::gtk_box_prepend(head.cast(), arrow);
    let note = fold_button(index, c"".as_ptr(), c"ipynb-fold-note");
    gtk::gtk_widget_set_halign(note, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_tooltip_text(note, tr_static("Unfold Section (Tab)"));
    gtk::gtk_widget_set_visible(note, 0);
    connect(note.cast(), c"clicked", on_section_clicked as Clicked, t.cast());
    gtk::gtk_box_append(cell.cast(), note);
    set_data(view.cast(), FOLD_ARROW_KEY, arrow.cast());
    set_data(view.cast(), FOLD_NOTE_KEY, note.cast());
}

// --- Code ---
// The arrow first in a code cell's head folds its source: its first line
// stays in its place, with how many lines follow it.

unsafe fn blank(line: *const c_char) -> bool {
    CStr::from_ptr(line).to_bytes().iter().all(|&c| matches!(c, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r'))
}

/// Show the code of the code cell at index, or its note when folded
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_fold_refresh_source(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    let view = view_at(&*t, index);
    let note = if !view.is_null() { data_widget(view, SRC_NOTE_KEY) } else { null_mut() };
    if note.is_null() {
        return;
    }
    let folded = (*t).doc.borrow().cell_flag(index, IPYNB_FLAG_SOURCE_HIDDEN);
    let arrow = data_widget(view, SRC_ARROW_KEY);
    set_arrow(arrow, folded);
    gtk::gtk_widget_set_tooltip_text(arrow, if folded { tr_static("Show Code") } else { tr_static("Hide Code") });
    let had_focus = gtk::gtk_widget_has_focus(view) != 0;
    gtk::gtk_widget_set_visible(view, (!folded) as Gboolean);
    gtk::gtk_widget_set_visible(note, folded as Gboolean);
    if had_focus && folded {
        gtk::gtk_widget_grab_focus(note);
    }
    if !folded {
        return;
    }
    // The first line that is not blank, and the lines after it
    let source = ipynb_doc_cell_source(doc(&*t), index);
    let valid = gl::g_utf8_make_valid(if !source.is_null() { source } else { c"".as_ptr() }, -1);
    gl::g_free(source.cast());
    gl::g_strchomp(valid);
    let lines = gl::g_strsplit(valid, c"\n".as_ptr(), -1);
    let n = gl::g_strv_length(lines);
    let mut first: c_uint = 0;
    while first < n && blank(*lines.add(first as usize)) {
        first += 1;
    }
    let first_label = data_widget(view, SRC_FIRST_KEY);
    let more = data_widget(view, SRC_MORE_KEY);
    gtk::gtk_label_set_text(first_label.cast(), if first < n { *lines.add(first as usize) } else { c"".as_ptr() });
    let rest = if first < n { n - first - 1 } else { 0 };
    if rest > 0 {
        set_text_counted(label_set_text, more, "… %u more line", "… %u more lines", rest);
    } else if first < n {
        gtk::gtk_label_set_text(more.cast(), c"…".as_ptr());
    } else {
        gtk::gtk_label_set_text(more.cast(), tr_static("(empty)"));
    }
    gl::g_strfreev(lines);
    gl::g_free(valid.cast());
}

/// The note of the code cell at index while its code is folded (it takes
/// the focus in place of the code), else NULL
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_fold_source_note(t: &IpynbTab, index: c_uint) -> *mut Widget {
    let t = std::ptr::from_ref(t).cast_mut();
    let view = view_at(&*t, index);
    let note = if !view.is_null() { data_widget(view, SRC_NOTE_KEY) } else { null_mut() };
    if !note.is_null() && gtk::gtk_widget_get_visible(note) != 0 { note } else { null_mut() }
}

unsafe extern "C" fn on_source_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    let index = fold_index(button.cast());
    let view = view_at(&*t, index);
    let note = data_widget(view, SRC_NOTE_KEY);
    let folded = (*t).doc.borrow().cell_flag(index, IPYNB_FLAG_SOURCE_HIDDEN);
    if !(*t).doc.borrow_mut().set_cell_flag(index, IPYNB_FLAG_SOURCE_HIDDEN, !folded) {
        return;
    }
    ipynb_tab_mark_changed(&*t);
    let to_code = folded && (button as *mut Widget == note || gtk::gtk_widget_has_focus(note) != 0);
    ipynb_fold_refresh_source(&*t, index);
    // Unfolded from its note (a click, Enter): typing goes on in the code
    if to_code {
        gtk::gtk_widget_grab_focus(view);
    }
}

/// The arrow folding the code of a code cell, first in its head, and the
/// note shown in place of the folded code (its first line), after view
///
/// # Safety
/// `t` is a notebook tab, the widgets those of its cell at index.
pub unsafe fn ipynb_fold_add_source(t: &IpynbTab, index: c_uint, view: *mut Widget, head: *mut Widget,
                                               cell: *mut Widget) {
    let t = std::ptr::from_ref(t).cast_mut();
    ensure_css();
    let arrow = fold_button(index, null(), c"ipynb-fold");
    gtk::gtk_widget_set_valign(arrow, gtk::GTK_ALIGN_CENTER);
    connect(arrow.cast(), c"clicked", on_source_clicked as Clicked, t.cast());
    gtk::gtk_box_prepend(head.cast(), arrow);
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    let first = gtk::gtk_label_new(null());
    gtk::gtk_label_set_ellipsize(first.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_xalign(first.cast(), 0.0);
    gtk::gtk_widget_add_css_class(first, c"ipynb-src-first".as_ptr());
    gtk::gtk_box_append(row.cast(), first);
    let more = gtk::gtk_label_new(null());
    gtk::gtk_widget_add_css_class(more, c"ipynb-src-more".as_ptr());
    gtk::gtk_box_append(row.cast(), more);
    let note = fold_button(index, null(), c"ipynb-src-note");
    gtk::gtk_button_set_child(note.cast(), row);
    gtk::gtk_widget_set_tooltip_text(note, tr_static("Show Code"));
    gtk::gtk_widget_set_visible(note, 0);
    connect(note.cast(), c"clicked", on_source_clicked as Clicked, t.cast());
    gtk::gtk_box_insert_child_after(cell.cast(), note, view);
    ipynb_tab_track_focus(&*t, note, index);
    ipynb_menu_attach(&*t, index, &*gtk4::glib::translate::from_glib_borrow::<_, gtk4::Widget>(note));
    set_data(view.cast(), SRC_ARROW_KEY, arrow.cast());
    set_data(view.cast(), SRC_NOTE_KEY, note.cast());
    set_data(view.cast(), SRC_FIRST_KEY, first.cast());
    set_data(view.cast(), SRC_MORE_KEY, more.cast());
    ipynb_fold_refresh_source(&*t, index);
}

// --- Outputs ---
// A head over the outputs of a code cell, "▾ Out [n]:", folds them: then
// it reads "▸ Out [n]: 3 outputs hidden" and the outputs are hidden.

/// The code cell at index shows n_outputs outputs: shown, folded, or
/// nothing at all without outputs
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_fold_refresh_outputs(t: &IpynbTab, index: c_uint, n_outputs: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    let view = view_at(&*t, index);
    let area = if !view.is_null() { data_widget(view, OUT_AREA_KEY) } else { null_mut() };
    if area.is_null() {
        return;
    }
    let head = data_widget(view, OUT_HEAD_KEY);
    let arrow = data_widget(view, OUT_ARROW_KEY);
    let prompt = data_widget(view, OUT_PROMPT_KEY);
    let bx = data_widget(view, OUT_BOX_KEY);
    let note = data_widget(view, OUT_NOTE_KEY);
    let folded = (*t).doc.borrow().cell_flag(index, IPYNB_FLAG_OUTPUTS_HIDDEN);
    gtk::gtk_widget_set_visible(area, (n_outputs > 0) as Gboolean);
    gtk::gtk_widget_set_visible(bx, (!folded) as Gboolean);
    gtk::gtk_widget_set_visible(note, folded as Gboolean);
    if folded {
        gtk::gtk_widget_add_css_class(head, c"ipynb-folded".as_ptr());
    } else {
        gtk::gtk_widget_remove_css_class(head, c"ipynb-folded".as_ptr());
    }
    set_arrow(arrow, folded);
    gtk::gtk_widget_set_tooltip_text(head, if folded { tr_static("Show Outputs") } else { tr_static("Hide Outputs") });
    let count = (*t).doc.borrow().execution_count(index);
    let text = if count >= 0 { CString::new(format!("Out [{count}]:")).unwrap_or_default() } else { c"Out:".into() };
    gtk::gtk_label_set_text(prompt.cast(), text.as_ptr());
    if folded {
        set_text_counted(label_set_text, note, "%u output hidden", "%u outputs hidden", n_outputs);
    }
    set_data(view.cast(), OUT_COUNT_KEY, n_outputs as usize as *mut c_void);
}

unsafe extern "C" fn on_outputs_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    let index = fold_index(button.cast());
    let folded = (*t).doc.borrow().cell_flag(index, IPYNB_FLAG_OUTPUTS_HIDDEN);
    if !(*t).doc.borrow_mut().set_cell_flag(index, IPYNB_FLAG_OUTPUTS_HIDDEN, !folded) {
        return;
    }
    ipynb_tab_mark_changed(&*t);
    let count = get_data(view_at(&*t, index).cast(), OUT_COUNT_KEY) as usize as c_uint;
    ipynb_fold_refresh_outputs(&*t, index, count);
}

/// Put the outputs box of a code cell beside an arrow that hides them (a
/// note in their place); returns the widget to add to the cell
///
/// # Safety
/// `t` is a notebook tab, the widgets those of its cell at index.
pub unsafe fn ipynb_fold_outputs_wrap(t: &IpynbTab, index: c_uint, view: *mut Widget,
                                                 outputs: *mut Widget) -> *mut Widget {
    let t = std::ptr::from_ref(t).cast_mut();
    ensure_css();
    let area = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class(area, c"ipynb-outputs".as_ptr());
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 4);
    gtk::gtk_widget_set_halign(row, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_valign(row, gtk::GTK_ALIGN_CENTER);
    let arrow = gtk::gtk_image_new();
    gtk::gtk_widget_add_css_class(arrow, c"ipynb-fold-arrow".as_ptr());
    gtk::gtk_box_append(row.cast(), arrow);
    let prompt = gtk::gtk_label_new(null());
    gtk::gtk_widget_add_css_class(prompt, c"ipynb-out-prompt".as_ptr());
    gtk::gtk_box_append(row.cast(), prompt);
    let note = gtk::gtk_label_new(null());
    gtk::gtk_widget_add_css_class(note, c"ipynb-out-note".as_ptr());
    gtk::gtk_box_append(row.cast(), note);
    let head = fold_button(index, null(), c"ipynb-out-head");
    gtk::gtk_button_set_child(head.cast(), row);
    connect(head.cast(), c"clicked", on_outputs_clicked as Clicked, t.cast());
    gtk::gtk_box_append(area.cast(), head);
    gtk::gtk_widget_add_css_class(outputs, c"ipynb-out-box".as_ptr());
    gtk::gtk_box_append(area.cast(), outputs);
    set_data(view.cast(), OUT_AREA_KEY, area.cast());
    set_data(view.cast(), OUT_HEAD_KEY, head.cast());
    ipynb_menu_attach(&*t, index, &*gtk4::glib::translate::from_glib_borrow::<_, gtk4::Widget>(head));
    set_data(view.cast(), OUT_ARROW_KEY, arrow.cast());
    set_data(view.cast(), OUT_PROMPT_KEY, prompt.cast());
    set_data(view.cast(), OUT_BOX_KEY, outputs.cast());
    set_data(view.cast(), OUT_NOTE_KEY, note.cast());
    area
}
