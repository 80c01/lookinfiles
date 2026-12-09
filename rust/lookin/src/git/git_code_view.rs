//! The Languages section of the Statistics view of the Git tab
//! (src/git/git_code_view.h): the files of HEAD counted by language
//! (git_code_stats), a summary, a bar of the share of each language's lines
//! (palette colours, a tooltip on each part) and a table: files, lines,
//! non-blank lines, size and share. Read on a worker thread while the
//! section is on screen; read again on a reload only when the tree of HEAD
//! changed.
//!
//! Written on the C API of GTK, as the C was.

use crate::cmacros::{max, min};
use crate::gettext::{ntr, tr, tr_static};
use crate::git::git_code_stats::{git_code_stats_free, git_code_stats_read, GitCodeStats, GitLangStats};
use crate::glib::ptr_array_items;
use crate::theme::palette::{palette_rgb, PAL_BG_BLOCK, PAL_ICON_BLUE, PAL_ICON_GREEN, PAL_ICON_GREY_LIGHT,
                            PAL_ICON_ORANGE, PAL_ICON_PINK, PAL_ICON_PURPLE, PAL_ICON_RED, PAL_ICON_YELLOW,
                            PAL_SYN_STRING, PAL_SYN_TYPE, PAL_SYN_VARIABLE};
use crate::theme::theme::theme_add_css;
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

/// Languages listed at most (the others are summed in a last row)
const LANGS_SHOWN: usize = 15;
const BAR_H: f64 = 12.0;
const SWATCH: c_int = 10;
/// Data of the section's widget: the GitCodeView, freed with it
const CODE_VIEW_KEY: &CStr = c"lookin-git-code-view";

/// Colours of the languages, in their order (the others: the last one)
const COLORS: [usize; 10] = [PAL_ICON_BLUE, PAL_ICON_ORANGE, PAL_ICON_GREEN, PAL_ICON_PURPLE, PAL_ICON_YELLOW,
                             PAL_ICON_RED, PAL_ICON_PINK, PAL_SYN_TYPE, PAL_SYN_STRING, PAL_SYN_VARIABLE];
const OTHER_COLOR: usize = PAL_ICON_GREY_LIGHT;

/// A row of the table and a part of the bar
struct Part {
    name: *mut c_char,
    files: c_uint,
    lines: u64,
    nonblank: u64,
    bytes: u64,
    color: usize,
}

impl Drop for Part {
    fn drop(&mut self) {
        // SAFETY: a string of g_malloc(), owned
        unsafe { glib::g_free(self.name.cast()) };
    }
}

pub struct GitCodeView {
    /// the section (owns this struct)
    widget: *mut Widget,
    summary: *mut Widget,
    /// GtkDrawingArea
    bar: *mut Widget,
    /// GtkGrid
    table: *mut Widget,
    /// in the order of the table
    parts: Vec<Part>,
    /// of all the parts
    lines: u64,
    /// shown, or NULL
    stats: *mut GitCodeStats,
    root: *mut c_char,
    cancellable: *mut gio::GCancellable,
    /// read when the section is shown
    stale: bool,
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
        theme_add_css(c".git-code-head { color: @fg_subtle; font-weight: 600; }.git-code-cell { color: @fg_text; font-feature-settings: \"tnum\"; }.git-code-dim { color: @fg_subtle; font-feature-settings: \"tnum\"; }".as_ptr());
    }
}

/// g_signal_connect() of a handler of any signature
unsafe fn connect<F>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) {
    let handler: unsafe extern "C" fn() = std::mem::transmute_copy(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn cancel_read(v: &mut GitCodeView) {
    if !v.cancellable.is_null() {
        gio::g_cancellable_cancel(v.cancellable);
        gobject::g_object_unref(v.cancellable.cast());
        v.cancellable = null_mut();
    }
}

fn share_of(v: &GitCodeView, lines: u64) -> f64 {
    if v.lines > 0 {
        100.0 * lines as f64 / v.lines as f64
    } else {
        0.0
    }
}

unsafe fn count_text(n: u64) -> *mut c_char {
    glib::g_strdup_printf(c"%lu".as_ptr(), n as c_ulong)
}

/// The parts of stats: the first languages, then the others summed, the
/// files of no known language last
unsafe fn fill_parts(v: &mut GitCodeView, s: *const GitCodeStats) {
    v.parts.clear();
    v.lines = 0;
    if s.is_null() {
        return;
    }
    let mut rest = Part { name: null_mut(), files: 0, lines: 0, nonblank: 0, bytes: 0, color: OTHER_COLOR };
    let mut rest_langs: c_uint = 0;
    let mut unknown: *const GitLangStats = null();
    for &l in ptr_array_items::<GitLangStats>((*s).languages) {
        let l: &GitLangStats = &*l;
        if l.name.is_null() {
            unknown = l;
        } else if v.parts.len() < LANGS_SHOWN {
            let k = v.parts.len();
            v.parts.push(Part { name: glib::g_strdup(l.name), files: l.files, lines: l.lines, nonblank: l.nonblank,
                                bytes: l.bytes, color: if k < COLORS.len() { COLORS[k] } else { OTHER_COLOR } });
        } else {
            rest_langs += 1;
            rest.files = rest.files.wrapping_add(l.files);
            rest.lines = rest.lines.wrapping_add(l.lines);
            rest.nonblank = rest.nonblank.wrapping_add(l.nonblank);
            rest.bytes = rest.bytes.wrapping_add(l.bytes);
        }
    }
    if rest_langs > 0 {
        let format = ntr("%u other language", "%u other languages", rest_langs as u64);
        rest.name = glib::g_strdup_printf(format.as_ptr(), rest_langs);
        v.parts.push(rest);
    }
    if !unknown.is_null() {
        let u = &*unknown;
        v.parts.push(Part { name: glib::g_strdup(tr_static("Other files")), files: u.files, lines: u.lines,
                            nonblank: u.nonblank, bytes: u.bytes, color: OTHER_COLOR });
    }
    for p in &v.parts {
        v.lines = v.lines.wrapping_add(p.lines);
    }
}

unsafe fn set_color(cr: *mut cairo::cairo_t, role: usize) {
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    palette_rgb(role as c_int, &mut r, &mut g, &mut b);
    cairo::cairo_set_source_rgb(cr, r, g, b);
}

/// Left edge and width of part i in a bar width wide
fn part_span(v: &GitCodeView, i: usize, width: f64) -> (f64, f64) {
    let mut before: u64 = 0;
    for p in &v.parts[..i] {
        before = before.wrapping_add(p.lines);
    }
    let total = max(v.lines, 1) as f64;
    (width * before as f64 / total, width * v.parts[i].lines as f64 / total)
}

unsafe extern "C" fn draw_bar(_area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int, height: c_int,
                              data: *mut c_void) {
    let v = &*(data as *const GitCodeView);
    let y = (height as f64 - BAR_H) / 2.0;
    if v.lines == 0 {
        set_color(cr, PAL_BG_BLOCK);
        cairo::cairo_rectangle(cr, 0.0, y, width as f64, BAR_H);
        cairo::cairo_fill(cr);
        return;
    }
    for i in 0..v.parts.len() {
        let (x, w) = part_span(v, i, width as f64);
        if w <= 0.0 {
            continue;
        }
        set_color(cr, v.parts[i].color);
        // A thin gap between parts wide enough to keep one
        cairo::cairo_rectangle(cr, x, y, if w > 3.0 { w - 1.0 } else { w }, BAR_H);
        cairo::cairo_fill(cr);
    }
}

unsafe extern "C" fn on_bar_tooltip(widget: *mut Widget, x: c_int, _y: c_int, keyboard: Gboolean,
                                    tooltip: *mut gtk::GtkTooltip, data: *mut c_void) -> Gboolean {
    let v = &*(data as *const GitCodeView);
    if keyboard != FALSE || v.lines == 0 {
        return FALSE;
    }
    let width = gtk::gtk_widget_get_width(widget) as f64;
    for i in 0..v.parts.len() {
        let (px, pw) = part_span(v, i, width);
        let x = x as f64;
        if x < px || x >= px + pw {
            continue;
        }
        let p = &v.parts[i];
        let lines = count_text(p.lines);
        // TRANSLATORS: tooltip of a part of the languages bar: "C: 1200 lines (85.2 %)"
        let format = tr("%s: %s lines (%.1f %%)");
        let tip = glib::g_strdup_printf(format.as_ptr(), p.name, lines, share_of(v, p.lines));
        gtk::gtk_tooltip_set_text(tooltip, tip);
        glib::g_free(tip.cast());
        glib::g_free(lines.cast());
        return TRUE;
    }
    FALSE
}

unsafe extern "C" fn draw_swatch(_area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int,
                                 height: c_int, data: *mut c_void) {
    set_color(cr, data as usize);
    cairo::cairo_rectangle(cr, 0.0, (height - SWATCH) as f64 / 2.0, min(width, SWATCH) as f64, SWATCH as f64);
    cairo::cairo_fill(cr);
}

unsafe fn cell(grid: *mut Widget, text: *const c_char, css_class: &CStr, col: c_int, row: c_int, right: bool)
               -> *mut Widget {
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(label.cast(), if right { 1.0 } else { 0.0 });
    gtk::gtk_widget_add_css_class(label, css_class.as_ptr());
    gtk::gtk_grid_attach(grid.cast(), label, col, row, 1, 1);
    label
}

unsafe fn count_cell(grid: *mut Widget, n: u64, css_class: &CStr, col: c_int, row: c_int) {
    let text = count_text(n);
    cell(grid, text, css_class, col, row, true);
    glib::g_free(text.cast());
}

unsafe fn show_table(v: &GitCodeView) {
    loop {
        let child = gtk::gtk_widget_get_first_child(v.table);
        if child.is_null() {
            break;
        }
        gtk::gtk_grid_remove(v.table.cast(), child);
    }
    if v.parts.is_empty() {
        return;
    }
    cell(v.table, tr_static("Language"), c"git-code-head", 1, 0, false);
    cell(v.table, tr_static("Files"), c"git-code-head", 2, 0, true);
    cell(v.table, tr_static("Lines"), c"git-code-head", 3, 0, true);
    cell(v.table, tr_static("Non-Blank"), c"git-code-head", 4, 0, true);
    cell(v.table, tr_static("Size"), c"git-code-head", 5, 0, true);
    cell(v.table, tr_static("Share"), c"git-code-head", 6, 0, true);
    for (i, p) in v.parts.iter().enumerate() {
        let row = i as c_int + 1;
        let swatch = gtk::gtk_drawing_area_new();
        gtk::gtk_widget_set_size_request(swatch, SWATCH, SWATCH);
        gtk::gtk_drawing_area_set_draw_func(swatch.cast(), Some(draw_swatch), p.color as *mut c_void, None);
        gtk::gtk_grid_attach(v.table.cast(), swatch, 0, row, 1, 1);
        let name = cell(v.table, p.name, c"git-code-cell", 1, row, false);
        gtk::gtk_label_set_ellipsize(name.cast(), pango::PANGO_ELLIPSIZE_END);
        gtk::gtk_label_set_max_width_chars(name.cast(), 28);
        count_cell(v.table, p.files as u64, c"git-code-cell", 2, row);
        count_cell(v.table, p.lines, c"git-code-cell", 3, row);
        count_cell(v.table, p.nonblank, c"git-code-dim", 4, row);
        let size = glib::g_format_size(p.bytes);
        cell(v.table, size, c"git-code-dim", 5, row, true);
        glib::g_free(size.cast());
        let share = glib::g_strdup_printf(c"%.1f %%".as_ptr(), share_of(v, p.lines));
        cell(v.table, share, c"git-code-dim", 6, row, true);
        glib::g_free(share.cast());
    }
}

unsafe fn show_summary(v: &GitCodeView) {
    let s = v.stats;
    if s.is_null() {
        return;
    }
    let s = &*s;
    if s.tree.is_null() {
        gtk::gtk_label_set_text(v.summary.cast(), tr_static("No commits in this repository."));
        return;
    }
    let format = ntr("%u file", "%u files", s.files as u64);
    let files = glib::g_strdup_printf(format.as_ptr(), s.files);
    let count = count_text(s.lines);
    let format = ntr("%s line", "%s lines", min(s.lines, c_ulong::MAX as u64) as c_ulong as u64);
    let lines = glib::g_strdup_printf(format.as_ptr(), count);
    let size = glib::g_format_size(s.bytes);
    // TRANSLATORS: summary of the Languages section: "120 files", "4000 lines", a size
    let text = glib::g_string_new(null());
    let format = tr("%s, %s, %s at HEAD");
    glib::g_string_printf(text, format.as_ptr(), files, lines, size);
    let out = s.binary.wrapping_add(s.generated).wrapping_add(s.large);
    if out > 0 {
        glib::g_string_append(text, c"\n".as_ptr());
        let format = ntr("%u file left out (binary, generated, vendored or too large)",
                         "%u files left out (binary, generated, vendored or too large)", out as u64);
        glib::g_string_append_printf(text, format.as_ptr(), out);
    }
    gtk::gtk_label_set_text(v.summary.cast(), (*text).str);
    glib::g_string_free(text, TRUE);
    glib::g_free(size.cast());
    glib::g_free(lines.cast());
    glib::g_free(count.cast());
    glib::g_free(files.cast());
}

/// Show stats (taken; NULL: nothing)
unsafe fn show_stats(v: &mut GitCodeView, stats: *mut GitCodeStats) {
    git_code_stats_free(v.stats);
    v.stats = stats;
    fill_parts(v, stats);
    show_table(v);
    show_summary(v);
    gtk::gtk_widget_set_visible(v.bar, (v.lines > 0) as Gboolean);
    gtk::gtk_widget_queue_draw(v.bar);
}

struct ReadTask {
    root: *mut c_char,
    unless_tree: *mut c_char,
    unchanged: Gboolean,
    stats: *mut GitCodeStats,
}

unsafe extern "C" fn read_task_free(data: *mut c_void) {
    let td = Box::from_raw(data as *mut ReadTask);
    glib::g_free(td.root.cast());
    glib::g_free(td.unless_tree.cast());
    git_code_stats_free(td.stats);
}

unsafe extern "C" fn read_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 cancellable: *mut gio::GCancellable) {
    let td = &mut *(data as *mut ReadTask);
    td.stats = git_code_stats_read(td.root, td.unless_tree, &mut td.unchanged, cancellable.cast());
    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        return;
    }
    gio::g_task_return_boolean(task, TRUE);
}

/// The task reaches its view through its callback data: it is cancelled
/// before the view is freed, and a cancelled task's callback returns first
unsafe extern "C" fn on_read_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, data: *mut c_void) {
    let task: *mut gio::GTask = res.cast();
    if gio::g_task_propagate_boolean(task, null_mut()) == FALSE {
        return; // cancelled: a newer read, or exit
    }
    let v = &mut *(data as *mut GitCodeView);
    let td = &mut *(gio::g_task_get_task_data(task) as *mut ReadTask);
    if td.unchanged != FALSE {
        return; // the tree shown
    }
    if td.stats.is_null() {
        show_stats(v, null_mut());
        gtk::gtk_label_set_text(v.summary.cast(), tr_static("The files of this repository cannot be read."));
        return;
    }
    let stats = std::mem::replace(&mut td.stats, null_mut());
    show_stats(v, stats);
}

unsafe fn start_read(v: &mut GitCodeView) {
    cancel_read(v);
    v.stale = false;
    v.cancellable = gio::g_cancellable_new();
    let td = Box::into_raw(Box::new(ReadTask {
        root: glib::g_strdup(v.root),
        unless_tree: if v.stats.is_null() { null_mut() } else { glib::g_strdup((*v.stats).tree) },
        unchanged: FALSE,
        stats: null_mut(),
    }));
    if v.stats.is_null() {
        gtk::gtk_label_set_text(v.summary.cast(), tr_static("Counting the files…"));
    }
    let task = gio::g_task_new(null_mut(), v.cancellable, Some(on_read_ready), (v as *mut GitCodeView).cast());
    gio::g_task_set_task_data(task, td.cast(), Some(read_task_free));
    gio::g_task_run_in_thread(task, Some(read_thread));
    gobject::g_object_unref(task.cast());
}

/// Count the files of the repository at root (NULL: none); reload: again
/// even when root is the one shown (commits were made)
///
/// # Safety
/// `v` is NULL or a section; `root` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_code_view_set_root(v: *mut GitCodeView, root: *const c_char, reload: Gboolean) {
    if v.is_null() {
        return;
    }
    let v = &mut *v;
    if glib::g_strcmp0(v.root, root) != 0 {
        cancel_read(v);
        glib::g_free(v.root.cast());
        v.root = glib::g_strdup(root);
        show_stats(v, null_mut());
        gtk::gtk_label_set_text(v.summary.cast(), c"".as_ptr());
    } else if reload == FALSE {
        return;
    }
    if v.root.is_null() {
        return;
    }
    v.stale = gtk::gtk_widget_get_mapped(v.widget) == FALSE;
    if !v.stale {
        start_read(v);
    }
}

unsafe extern "C" fn on_view_map(_widget: *mut Widget, data: *mut c_void) {
    let v = &mut *(data as *mut GitCodeView);
    if v.stale && !v.root.is_null() {
        start_read(v);
    }
}

/// Cancel the read running (at exit)
///
/// # Safety
/// `v` is NULL or a section.
#[no_mangle]
pub unsafe extern "C" fn git_code_view_cancel(v: *mut GitCodeView) {
    if !v.is_null() {
        cancel_read(&mut *v);
    }
}

unsafe extern "C" fn git_code_view_free(data: *mut c_void) {
    let mut v = Box::from_raw(data as *mut GitCodeView);
    cancel_read(&mut v);
    git_code_stats_free(v.stats);
    v.parts.clear();
    glib::g_free(v.root.cast());
}

/// A new section; freed with its widget
#[no_mangle]
pub extern "C" fn git_code_view_new() -> *mut GitCodeView {
    ensure_css();
    // SAFETY: GTK calls on new widgets; the view lives with its widget
    unsafe {
        let v = Box::into_raw(Box::new(GitCodeView { widget: null_mut(), summary: null_mut(), bar: null_mut(),
                                                     table: null_mut(), parts: Vec::new(), lines: 0,
                                                     stats: null_mut(), root: null_mut(),
                                                     cancellable: null_mut(), stale: false }));
        let vp: *mut c_void = v.cast();
        let v = &mut *v;

        let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 8);
        v.summary = gtk::gtk_label_new(null());
        gtk::gtk_label_set_xalign(v.summary.cast(), 0.0);
        gtk::gtk_label_set_wrap(v.summary.cast(), TRUE);
        gtk::gtk_widget_add_css_class(v.summary, c"git-stats-summary".as_ptr());
        gtk::gtk_box_append(bx.cast(), v.summary);

        v.bar = gtk::gtk_drawing_area_new();
        gtk::gtk_drawing_area_set_content_height(v.bar.cast(), BAR_H as c_int + 4);
        gtk::gtk_widget_set_hexpand(v.bar, TRUE);
        gtk::gtk_drawing_area_set_draw_func(v.bar.cast(), Some(draw_bar), vp, None);
        gtk::gtk_widget_set_has_tooltip(v.bar, TRUE);
        connect(v.bar.cast(), c"query-tooltip", on_bar_tooltip as unsafe extern "C" fn(_, _, _, _, _, _) -> _, vp);
        gtk::gtk_widget_set_visible(v.bar, FALSE);
        gtk::gtk_box_append(bx.cast(), v.bar);

        v.table = gtk::gtk_grid_new();
        gtk::gtk_grid_set_column_spacing(v.table.cast(), 16);
        gtk::gtk_grid_set_row_spacing(v.table.cast(), 2);
        gtk::gtk_widget_set_halign(v.table, gtk::GTK_ALIGN_START);
        gtk::gtk_box_append(bx.cast(), v.table);

        v.widget = bx;
        gobject::g_object_set_data_full(bx.cast(), CODE_VIEW_KEY.as_ptr(), vp, Some(git_code_view_free));
        connect(bx.cast(), c"map", on_view_map as unsafe extern "C" fn(_, _), vp);
        v
    }
}

/// # Safety
/// `v` is NULL or a section.
#[no_mangle]
pub unsafe extern "C" fn git_code_view_widget(v: *mut GitCodeView) -> *mut Widget {
    if v.is_null() {
        null_mut()
    } else {
        (*v).widget
    }
}
