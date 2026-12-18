//! In-editor autocompletion popover (code/code_complete.rs,
//! docs/code-nav.md): LSP textDocument/completion when a language server
//! serves the tab, with a lightweight fallback over buffer identifiers
//! otherwise. Non-focus-stealing GtkPopover anchored at the cursor.
//!
//! Written on the C API of GTK, as the C was; an item is a GObject type of
//! its own (CodeCompItem), its data read through a raw pointer.

use crate::code::code_intel::{code_intel_cancel, code_intel_completion, code_intel_completion_triggers};
use crate::code::code_nav::code_nav_is_code;
use crate::code::code_symbol::{code_is_word_char, code_lang_from_name};
use crate::code::lsp_edit::lsp_edit_buffer_identifiers;
use crate::code::lsp_protocol::{LspCompletionItem, LspCompletionList};
use crate::core::app_types::{AppData, EditorTab};
use crate::theme::palette::{palette_color, PAL_FG_SUBTLE};
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::prelude::*;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::{from_glib_borrow, Borrowed, IntoGlib, IntoGlibPtr};
use std::cell::{Cell, UnsafeCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const COMPLETE_KEY: &CStr = c"code-complete-state";
const AUTO_DELAY_MS: c_uint = 150;
const TRIGGER_DELAY_MS: c_uint = 40;
const MAX_COMP_ITEMS: c_uint = 60;
/// CODE_LANG_NONE, CODE_LANG_C
const LANG_NONE: c_int = 0;
const LANG_C: c_int = 1;
/// CODE_SYM_VARIABLE
const SYM_VARIABLE: c_int = 5;
/// EDITOR_MODE_ORGMODE
const MODE_ORGMODE: c_int = 3;

/// CodeCompleteCanAutoFunc
pub type CodeCompleteCanAutoFunc = Option<unsafe extern "C" fn(tab: *mut EditorTab) -> Gboolean>;

// --- One item ---

struct ItemData {
    label: *mut c_char,
    detail: *mut c_char,
    documentation: *mut c_char,
    insert_text: *mut c_char,
    filter_text: *mut c_char,
    sort_text: *mut c_char,
    kind: c_int,
    has_edit: bool,
    edit_start_line: c_int,
    edit_start_col: c_int,
    edit_end_line: c_int,
    edit_end_col: c_int,
    edit_text: *mut c_char,
}

impl Default for ItemData {
    fn default() -> Self {
        ItemData { label: null_mut(), detail: null_mut(), documentation: null_mut(), insert_text: null_mut(),
                   filter_text: null_mut(), sort_text: null_mut(), kind: 0, has_edit: false, edit_start_line: 0,
                   edit_start_col: 0, edit_end_line: 0, edit_end_col: 0, edit_text: null_mut() }
    }
}

impl Drop for ItemData {
    fn drop(&mut self) {
        // SAFETY: strings of g_strdup()
        unsafe {
            for p in [self.label, self.detail, self.documentation, self.insert_text, self.filter_text, self.sort_text,
                      self.edit_text]
            {
                gffi::g_free(p.cast());
            }
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct CodeCompItem {
        pub(super) d: UnsafeCell<ItemData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CodeCompItem {
        const NAME: &'static str = "CodeCompItem";
        type Type = super::CodeCompItem;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for CodeCompItem {}
}

glib::wrapper! {
    pub struct CodeCompItem(ObjectSubclass<imp::CodeCompItem>);
}

/// The data of an item (alive as long as it)
unsafe fn item_of<'a>(v: *mut c_void) -> &'a mut ItemData {
    let obj: Borrowed<CodeCompItem> = from_glib_borrow(v as *mut <CodeCompItem as ObjectType>::GlibType);
    &mut *obj.imp().d.get()
}

/// A new item (a full reference)
fn item_new() -> *mut c_void {
    let obj: CodeCompItem = glib::Object::new();
    IntoGlibPtr::<*mut <CodeCompItem as ObjectType>::GlibType>::into_glib_ptr(obj).cast()
}

struct CodeComplete {
    app: *mut AppData,
    tab: *mut EditorTab,
    can_auto: CodeCompleteCanAutoFunc,
    popover: *mut Widget,
    list: *mut Widget,
    doc_label: *mut Widget,
    store: *mut gio::GListStore,
    selection: *mut gtk::GtkSingleSelection,
    all_items: *mut gffi::GPtrArray, // owned CodeCompItem* (raw unfiltered set)
    incomplete: bool,
    visible: bool,
    applying: bool,
    anchor_line: c_int,
    prefix_start_col: c_int, // byte offset of prefix start on anchor_line
    timer_id: c_uint,
    pending_trigger: *mut c_char,
    lsp_req_id: i64,
    serial: c_uint,
}

unsafe fn comp_of(tab: *mut EditorTab) -> *mut CodeComplete {
    if tab.is_null() || (*tab).view.is_null() {
        return null_mut();
    }
    gobject::g_object_get_data((*tab).view.cast(), COMPLETE_KEY.as_ptr()) as *mut CodeComplete
}

fn kind_short(k: c_int) -> &'static CStr {
    match k {
        0 => c"fn",
        1 => c"mtd",
        2 => c"mac",
        3 => c"typ",
        4 => c"cls",
        5 => c"var",
        6 => c"cst",
        7 => c"fld",
        8 => c"mod",
        9 => c"tgt",
        10 => c"lbl",
        11 => c"bib",
        _ => c"sym",
    }
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    const CSS: &CStr = c"popover.code-complete-popover > contents {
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
    // SAFETY: a C string
    unsafe { theme_add_css(CSS.as_ptr()) };
}

unsafe fn cancel_pending(cc: &mut CodeComplete) {
    if cc.timer_id != 0 {
        gffi::g_source_remove(cc.timer_id);
        cc.timer_id = 0;
    }
    gffi::g_free(cc.pending_trigger.cast());
    cc.pending_trigger = null_mut();
    if cc.lsp_req_id > 0 {
        code_intel_cancel(cc.app, cc.tab, cc.lsp_req_id);
        cc.lsp_req_id = 0;
    }
}

/// Dismiss the completion popover if visible
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_complete_hide(tab: *mut EditorTab) {
    let cc = comp_of(tab);
    if cc.is_null() {
        return;
    }
    let cc = &mut *cc;
    cancel_pending(cc);
    cc.serial = cc.serial.wrapping_add(1);
    if cc.visible && !cc.popover.is_null() {
        gtk::gtk_popover_popdown(cc.popover.cast());
    }
    cc.visible = false;
}

/// The word before the cursor: its line, its start and the cursor (byte
/// indexes)
unsafe fn current_prefix(tab: *mut EditorTab, out_line: &mut c_int, out_start_col: &mut c_int, out_cur_col: &mut c_int)
                         -> *mut c_char {
    let buf = (*tab).buffer;
    let mut cur: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut cur, gtk::gtk_text_buffer_get_insert(buf));
    let line = gtk::gtk_text_iter_get_line(&cur);
    let col = gtk::gtk_text_iter_get_line_index(&cur);
    let mut ls = cur;
    gtk::gtk_text_iter_set_line_offset(&mut ls, 0);
    let text = gtk::gtk_text_iter_get_slice(&ls, &cur);
    let mut lang = if !(*tab).path.is_null() { code_lang_from_name(crate::glib::cstr((*tab).path).unwrap_or_default()) } else { LANG_C };
    if lang == LANG_NONE {
        lang = LANG_C;
    }
    let mut start = col;
    while start > 0 && code_is_word_char(lang, u32::from(*text.add(start as usize - 1) as u8)) {
        start -= 1;
    }
    let pfx = gffi::g_strndup(text.add(start as usize), (col - start) as usize);
    gffi::g_free(text.cast());
    *out_line = line;
    *out_start_col = start;
    *out_cur_col = col;
    pfx
}

unsafe fn update_doc_footer(cc: &CodeComplete) {
    if cc.doc_label.is_null() {
        return;
    }
    let obj = gtk::gtk_single_selection_get_selected_item(cc.selection);
    let doc = if obj.is_null() { null_mut() } else { item_of(obj.cast()).documentation };
    if !doc.is_null() && *doc != 0 {
        let flat = gffi::g_strdup(doc);
        let mut p = flat;
        while *p != 0 {
            if *p == b'\n' as c_char || *p == b'\r' as c_char {
                *p = b' ' as c_char;
            }
            p = p.add(1);
        }
        gffi::g_strchomp(gffi::g_strchug(flat));
        gtk::gtk_label_set_text(cc.doc_label.cast(), flat);
        gtk::gtk_widget_set_visible(cc.doc_label, (*flat != 0) as Gboolean);
        gffi::g_free(flat.cast());
    } else {
        gtk::gtk_widget_set_visible(cc.doc_label, FALSE);
    }
}

unsafe extern "C" fn on_selection_changed(_sel: *mut gtk::GtkSingleSelection, _ps: *mut gobject::GParamSpec,
                                          data: *mut c_void) {
    update_doc_footer(&*(data as *const CodeComplete));
}

/// The text iter at a byte index of line (both clamped)
unsafe fn clamped_iter(buf: *mut gtk::GtkTextBuffer, it: &mut gtk::GtkTextIter, line: c_int, col: c_int, lines: c_int) {
    gtk::gtk_text_buffer_get_iter_at_line(buf, it, line.clamp(0, lines - 1));
    let mut eol = *it;
    if gtk::gtk_text_iter_ends_line(&eol) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut eol);
    }
    gtk::gtk_text_iter_set_line_index(it, col.clamp(0, gtk::gtk_text_iter_get_line_index(&eol)));
}

unsafe fn apply_selected(cc: *mut CodeComplete) {
    if cc.is_null() || !(*cc).visible || (*cc).tab.is_null() || (*(*cc).tab).buffer.is_null() {
        return;
    }
    let cc = &mut *cc;
    let obj = gtk::gtk_single_selection_get_selected_item(cc.selection);
    if obj.is_null() {
        code_complete_hide(cc.tab);
        return;
    }
    let it = item_of(obj.cast());
    let buf = (*cc.tab).buffer;
    cc.applying = true;
    gtk::gtk_text_buffer_begin_user_action(buf);

    if it.has_edit && !it.edit_text.is_null() {
        let lines = gtk::gtk_text_buffer_get_line_count(buf);
        let mut s: gtk::GtkTextIter = std::mem::zeroed();
        let mut e: gtk::GtkTextIter = std::mem::zeroed();
        clamped_iter(buf, &mut s, it.edit_start_line, it.edit_start_col, lines);
        // Extend end to current cursor if user typed extra characters since request
        let mut cur: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut cur, gtk::gtk_text_buffer_get_insert(buf));
        clamped_iter(buf, &mut e, it.edit_end_line, it.edit_end_col, lines);
        if gtk::gtk_text_iter_get_line(&cur) == gtk::gtk_text_iter_get_line(&e) && gtk::gtk_text_iter_compare(&cur, &e) > 0 {
            e = cur;
        }
        gtk::gtk_text_buffer_delete(buf, &mut s, &mut e);
        gtk::gtk_text_buffer_insert(buf, &mut s, it.edit_text, -1);
    } else {
        let (mut line, mut pfx_start, mut cur_col) = (0, 0, 0);
        let pfx = current_prefix(cc.tab, &mut line, &mut pfx_start, &mut cur_col);
        gffi::g_free(pfx.cast());
        let mut s: gtk::GtkTextIter = std::mem::zeroed();
        let mut e: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_line(buf, &mut s, line);
        gtk::gtk_text_iter_set_line_index(&mut s, pfx_start);
        gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut e, gtk::gtk_text_buffer_get_insert(buf));
        let ins = if !it.insert_text.is_null() && *it.insert_text != 0 { it.insert_text } else { it.label };
        gtk::gtk_text_buffer_delete(buf, &mut s, &mut e);
        gtk::gtk_text_buffer_insert(buf, &mut s, ins, -1);
    }

    gtk::gtk_text_buffer_end_user_action(buf);
    cc.applying = false;
    code_complete_hide(cc.tab);
}

unsafe extern "C" fn on_row_activate(_view: *mut gtk::GtkListView, pos: c_uint, data: *mut c_void) {
    let cc = data as *mut CodeComplete;
    gtk::gtk_single_selection_set_selected((*cc).selection, pos);
    apply_selected(cc);
}

unsafe extern "C" fn on_setup(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, _data: *mut c_void) {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_set_margin_start(bx, 4);
    gtk::gtk_widget_set_margin_end(bx, 6);
    gtk::gtk_widget_set_margin_top(bx, 1);
    gtk::gtk_widget_set_margin_bottom(bx, 1);

    let kind = gtk::gtk_label_new(null());
    gtk::gtk_widget_add_css_class(kind, c"code-complete-kind".as_ptr());
    gtk::gtk_label_set_width_chars(kind.cast(), 3);
    gtk::gtk_box_append(bx.cast(), kind);

    let label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(label, TRUE);
    gtk::gtk_box_append(bx.cast(), label);

    let detail = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(detail.cast(), 1.0);
    gtk::gtk_label_set_ellipsize(detail.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_max_width_chars(detail.cast(), 26);
    gtk::gtk_box_append(bx.cast(), detail);

    gtk::gtk_list_item_set_child(item, bx);
}

unsafe extern "C" fn on_bind(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, _data: *mut c_void) {
    let it = item_of(gtk::gtk_list_item_get_item(item).cast());
    let bx = gtk::gtk_list_item_get_child(item);
    let kind = gtk::gtk_widget_get_first_child(bx);
    let label = gtk::gtk_widget_get_next_sibling(kind);
    let detail = gtk::gtk_widget_get_last_child(bx);

    gtk::gtk_label_set_text(kind.cast(), kind_short(it.kind).as_ptr());
    gtk::gtk_label_set_text(label.cast(), if it.label.is_null() { c"".as_ptr() } else { it.label });
    if !it.detail.is_null() && *it.detail != 0 {
        let m = gffi::g_markup_printf_escaped(c"<span foreground=\"%s\">%s</span>".as_ptr(),
                                              palette_color(PAL_FG_SUBTLE as c_int).as_ptr(), it.detail);
        gtk::gtk_label_set_markup(detail.cast(), m);
        gffi::g_free(m.cast());
        gtk::gtk_widget_set_visible(detail, TRUE);
    } else {
        gtk::gtk_widget_set_visible(detail, FALSE);
    }
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void, after: bool) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None,
                                   if after { gobject::G_CONNECT_AFTER } else { 0 });
}

type NotifyHandler = unsafe extern "C" fn(*mut gtk::GtkSingleSelection, *mut gobject::GParamSpec, *mut c_void);
type FactoryHandler = unsafe extern "C" fn(*mut gtk::GtkSignalListItemFactory, *mut gtk::GtkListItem, *mut c_void);
type ActivateHandler = unsafe extern "C" fn(*mut gtk::GtkListView, c_uint, *mut c_void);

unsafe fn ensure_popover(ccp: *mut CodeComplete) {
    let cc = &mut *ccp;
    if !cc.popover.is_null() {
        return;
    }
    ensure_css();

    cc.popover = gtk::gtk_popover_new();
    gtk::gtk_widget_add_css_class(cc.popover, c"code-complete-popover".as_ptr());
    gtk::gtk_popover_set_autohide(cc.popover.cast(), FALSE);
    gtk::gtk_popover_set_has_arrow(cc.popover.cast(), FALSE);
    gtk::gtk_popover_set_position(cc.popover.cast(), gtk::GTK_POS_BOTTOM);
    gtk::gtk_widget_set_can_focus(cc.popover, FALSE);
    gtk::gtk_widget_set_parent(cc.popover, (*cc.tab).container);

    let vbox = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    cc.store = gio::g_list_store_new(CodeCompItem::static_type().into_glib());
    gobject::g_object_ref(cc.store.cast());
    cc.selection = gtk::gtk_single_selection_new(cc.store.cast());
    connect(cc.selection.cast(), c"notify::selected-item", on_selection_changed as NotifyHandler as *const (),
            ccp.cast(), false);

    let factory = gtk::gtk_signal_list_item_factory_new();
    connect(factory.cast(), c"setup", on_setup as FactoryHandler as *const (), null_mut(), false);
    connect(factory.cast(), c"bind", on_bind as FactoryHandler as *const (), null_mut(), false);

    cc.list = gtk::gtk_list_view_new(cc.selection.cast(), factory);
    gtk::gtk_widget_set_can_focus(cc.list, FALSE);
    connect(cc.list.cast(), c"activate", on_row_activate as ActivateHandler as *const (), ccp.cast(), false);

    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_propagate_natural_height(scroll.cast(), TRUE);
    gtk::gtk_scrolled_window_set_max_content_height(scroll.cast(), 240);
    gtk::gtk_widget_set_size_request(scroll, 360, -1);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), cc.list);
    gtk::gtk_box_append(vbox.cast(), scroll);

    cc.doc_label = gtk::gtk_label_new(null());
    gtk::gtk_widget_add_css_class(cc.doc_label, c"code-complete-doc".as_ptr());
    gtk::gtk_label_set_xalign(cc.doc_label.cast(), 0.0);
    gtk::gtk_label_set_wrap(cc.doc_label.cast(), TRUE);
    gtk::gtk_label_set_lines(cc.doc_label.cast(), 2);
    gtk::gtk_label_set_ellipsize(cc.doc_label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_max_width_chars(cc.doc_label.cast(), 50);
    gtk::gtk_widget_set_visible(cc.doc_label, FALSE);
    gtk::gtk_box_append(vbox.cast(), cc.doc_label);

    gtk::gtk_popover_set_child(cc.popover.cast(), vbox);
}

unsafe fn position_and_show(cc: &mut CodeComplete) {
    let tab = cc.tab;
    if tab.is_null() || (*tab).view.is_null() || (*tab).container.is_null() {
        return;
    }
    let view = (*tab).view as *mut gtk::GtkTextView;
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut it, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    let mut r: gdk::GdkRectangle = std::mem::zeroed();
    gtk::gtk_text_view_get_iter_location(view, &it, &mut r);
    let (mut wx, mut wy) = (0, 0);
    gtk::gtk_text_view_buffer_to_window_coords(view, gtk::GTK_TEXT_WINDOW_WIDGET, r.x, r.y, &mut wx, &mut wy);
    let in_view = gtk4::graphene::ffi::graphene_point_t { x: wx as f32, y: wy as f32 };
    let mut in_parent = gtk4::graphene::ffi::graphene_point_t { x: 0.0, y: 0.0 };
    if gtk::gtk_widget_compute_point((*tab).view, (*tab).container, &in_view, &mut in_parent) == FALSE {
        code_complete_hide(tab);
        return;
    }
    let at = gdk::GdkRectangle { x: in_parent.x as c_int, y: in_parent.y as c_int, width: r.width.max(1),
                                 height: r.height.max(1) };
    gtk::gtk_popover_set_pointing_to(cc.popover.cast(), &at);
    if !cc.visible {
        cc.visible = true;
        gtk::gtk_popover_popup(cc.popover.cast());
    }
}

/// The text an item is sorted by
unsafe fn sort_key(it: &ItemData) -> *const c_char {
    if !it.sort_text.is_null() { it.sort_text } else { it.label }
}

unsafe fn refilter_and_present(ccp: *mut CodeComplete, prefix: *const c_char) {
    let cc = &mut *ccp;
    if cc.all_items.is_null() || (*cc.all_items).len == 0 {
        code_complete_hide(cc.tab);
        return;
    }
    ensure_popover(ccp);
    let plen = if prefix.is_null() { 0 } else { libc::strlen(prefix) };
    let plow = gffi::g_ascii_strdown(if prefix.is_null() { c"".as_ptr() } else { prefix }, plen as isize);
    let mut ranked: Vec<(*mut c_void, c_int)> = Vec::new();

    for i in 0..(*cc.all_items).len as usize {
        let obj = *(*cc.all_items).pdata.add(i);
        let it = item_of(obj);
        let f = if !it.filter_text.is_null() && *it.filter_text != 0 { it.filter_text } else { it.label };
        let mut rank = -1;
        if plen == 0 || libc::strncmp(f, prefix, plen) == 0 {
            rank = 0;
        } else {
            let flow = gffi::g_ascii_strdown(f, -1);
            if libc::strncmp(flow, plow, plen) == 0 {
                rank = 1;
            } else if !libc::strstr(flow, plow).is_null() {
                rank = 2;
            }
            gffi::g_free(flow.cast());
        }
        if rank >= 0 {
            ranked.push((obj, rank));
        }
    }
    gffi::g_free(plow.cast());

    if ranked.is_empty() {
        code_complete_hide(cc.tab);
        return;
    }

    ranked.sort_by(|x, y| {
        if x.1 != y.1 {
            return x.1.cmp(&y.1);
        }
        // SAFETY: items of all_items, alive
        let c = unsafe { gffi::g_strcmp0(sort_key(item_of(x.0)), sort_key(item_of(y.0))) };
        c.cmp(&0)
    });
    gio::g_list_store_remove_all(cc.store);
    for &(obj, _) in ranked.iter().take(MAX_COMP_ITEMS as usize) {
        gio::g_list_store_append(cc.store, obj.cast());
    }

    gtk::gtk_single_selection_set_selected(cc.selection, 0);
    update_doc_footer(cc);
    position_and_show(cc);
}

unsafe extern "C" fn object_unref(p: *mut c_void) {
    gobject::g_object_unref(p.cast());
}

unsafe fn show_buffer_fallback(ccp: *mut CodeComplete, prefix: *const c_char) {
    let cc = &mut *ccp;
    if cc.tab.is_null() || (*cc.tab).buffer.is_null() {
        return;
    }
    let buf = (*cc.tab).buffer;
    let mut s: gtk::GtkTextIter = std::mem::zeroed();
    let mut e: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_bounds(buf, &mut s, &mut e);
    let text = gtk::gtk_text_buffer_get_text(buf, &s, &e, TRUE);
    let mut lang = if !(*cc.tab).path.is_null() { code_lang_from_name(crate::glib::cstr((*cc.tab).path).unwrap_or_default()) } else { LANG_C };
    if lang == LANG_NONE {
        lang = LANG_C;
    }
    let words = lsp_edit_buffer_identifiers(text, libc::strlen(text), lang, prefix, MAX_COMP_ITEMS);
    gffi::g_free(text.cast());

    if !cc.all_items.is_null() {
        gffi::g_ptr_array_unref(cc.all_items);
    }
    cc.all_items = gffi::g_ptr_array_new_with_free_func(Some(object_unref));
    cc.incomplete = false;
    for i in 0..(*words).len as usize {
        let obj = item_new();
        let it = item_of(obj);
        it.label = gffi::g_strdup(*(*words).pdata.add(i) as *const c_char);
        it.kind = SYM_VARIABLE;
        gffi::g_ptr_array_add(cc.all_items, obj);
    }
    gffi::g_ptr_array_unref(words.cast());
    refilter_and_present(ccp, prefix);
}

struct CompReq {
    cc: *mut CodeComplete,
    serial: c_uint,
    manual: bool,
}

unsafe extern "C" fn on_lsp_completions(_app: *mut AppData, tab: *mut EditorTab, list: *const c_void, data: *mut c_void) {
    let req = Box::from_raw(data as *mut CompReq);
    let ccp = req.cc;
    if ccp.is_null() || comp_of(tab) != ccp || req.serial != (*ccp).serial {
        return;
    }
    let cc = &mut *ccp;
    cc.lsp_req_id = 0;
    if gtk::gtk_widget_has_focus((*tab).view) == FALSE {
        return;
    }
    let (mut line, mut pfx_start, mut cur_col) = (0, 0, 0);
    let pfx = current_prefix(tab, &mut line, &mut pfx_start, &mut cur_col);
    if line != cc.anchor_line {
        gffi::g_free(pfx.cast());
        code_complete_hide(tab);
        return;
    }
    let list = list as *const LspCompletionList;
    if list.is_null() || (*list).items.is_null() || (*(*list).items).len == 0 {
        if req.manual && *pfx != 0 {
            show_buffer_fallback(ccp, pfx);
        } else {
            code_complete_hide(tab);
        }
        gffi::g_free(pfx.cast());
        return;
    }

    if !cc.all_items.is_null() {
        gffi::g_ptr_array_unref(cc.all_items);
    }
    cc.all_items = gffi::g_ptr_array_new_with_free_func(Some(object_unref));
    cc.incomplete = (*list).incomplete != FALSE;
    let items = (*list).items;
    for i in 0..(*items).len as usize {
        let src = &*(*(*items).pdata.add(i) as *const LspCompletionItem);
        let obj = item_new();
        let it = item_of(obj);
        it.label = gffi::g_strdup(src.label);
        it.detail = gffi::g_strdup(src.detail);
        it.documentation = gffi::g_strdup(src.documentation);
        it.insert_text = gffi::g_strdup(src.insert_text);
        it.filter_text = gffi::g_strdup(src.filter_text);
        it.sort_text = gffi::g_strdup(src.sort_text);
        it.kind = src.kind;
        it.has_edit = src.has_edit != FALSE;
        it.edit_start_line = src.edit_start_line;
        it.edit_start_col = src.edit_start_col;
        it.edit_end_line = src.edit_end_line;
        it.edit_end_col = src.edit_end_col;
        it.edit_text = gffi::g_strdup(src.edit_text);
        gffi::g_ptr_array_add(cc.all_items, obj);
    }

    refilter_and_present(ccp, pfx);
    gffi::g_free(pfx.cast());
}

unsafe fn start_completion(ccp: *mut CodeComplete, trigger_char: *const c_char, manual: bool) {
    if ccp.is_null() || (*ccp).tab.is_null() || (*(*ccp).tab).buffer.is_null() {
        return;
    }
    let cc = &mut *ccp;
    cancel_pending(cc);
    cc.serial = cc.serial.wrapping_add(1);

    let (mut line, mut pfx_start, mut cur_col) = (0, 0, 0);
    let pfx = current_prefix(cc.tab, &mut line, &mut pfx_start, &mut cur_col);
    cc.anchor_line = line;
    cc.prefix_start_col = pfx_start;

    let req = Box::into_raw(Box::new(CompReq { cc: ccp, serial: cc.serial, manual }));
    let id = code_intel_completion(cc.app, cc.tab, line, cur_col, trigger_char, Some(on_lsp_completions), req.cast());
    if id > 0 {
        cc.lsp_req_id = id;
    } else {
        drop(Box::from_raw(req));
        if trigger_char.is_null() && (manual || libc::strlen(pfx) >= 2) {
            show_buffer_fallback(ccp, pfx);
        }
    }
    gffi::g_free(pfx.cast());
}

unsafe extern "C" fn on_auto_timer(data: *mut c_void) -> Gboolean {
    let ccp = data as *mut CodeComplete;
    let cc = &mut *ccp;
    cc.timer_id = 0;
    let trig = cc.pending_trigger;
    cc.pending_trigger = null_mut();
    if !cc.tab.is_null() && !(*cc.tab).view.is_null() && gtk::gtk_widget_has_focus((*cc.tab).view) != FALSE {
        start_completion(ccp, trig, false);
    }
    gffi::g_free(trig.cast());
    gffi::G_SOURCE_REMOVE
}

/// Manually trigger completion at the cursor (Ctrl+Space, C-M-i / M-/)
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_complete_trigger(_app: *mut AppData, tab: *mut EditorTab) {
    let cc = comp_of(tab);
    if cc.is_null() || tab.is_null() || (*tab).buffer.is_null() || (*tab).mode == MODE_ORGMODE {
        return;
    }
    start_completion(cc, null(), true);
}

/// Handle navigation / accept / dismiss keys while the popover is
/// visible: TRUE if the key was consumed
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_complete_handle_key(tab: *mut EditorTab, keyval: c_uint, state: gdk::GdkModifierType)
                                                  -> Gboolean {
    let ccp = comp_of(tab);
    if ccp.is_null() || !(*ccp).visible || (*ccp).store.is_null() {
        return FALSE;
    }
    let cc = &mut *ccp;
    let n = gio::g_list_model_get_n_items(cc.store.cast());
    if n == 0 {
        return FALSE;
    }
    let ctrl = (state & gdk::GDK_CONTROL_MASK) != 0;
    let key = keyval as c_int;

    if key == gdk::GDK_KEY_Escape {
        code_complete_hide(tab);
        return TRUE;
    }
    if (key == gdk::GDK_KEY_Tab || key == gdk::GDK_KEY_ISO_Left_Tab || key == gdk::GDK_KEY_Return
        || key == gdk::GDK_KEY_KP_Enter)
       && !ctrl
    {
        apply_selected(ccp);
        return TRUE;
    }
    let invalid = gtk::GTK_INVALID_LIST_POSITION;
    if key == gdk::GDK_KEY_Down || (ctrl && (key == gdk::GDK_KEY_n || key == gdk::GDK_KEY_N)) {
        let cur = gtk::gtk_single_selection_get_selected(cc.selection);
        let next = if cur == invalid || cur + 1 >= n { 0 } else { cur + 1 };
        gtk::gtk_single_selection_set_selected(cc.selection, next);
        gtk::gtk_list_view_scroll_to(cc.list.cast(), next, gtk::GTK_LIST_SCROLL_NONE, null_mut());
        return TRUE;
    }
    if key == gdk::GDK_KEY_Up || (ctrl && (key == gdk::GDK_KEY_p || key == gdk::GDK_KEY_P)) {
        let cur = gtk::gtk_single_selection_get_selected(cc.selection);
        let prev = if cur == invalid || cur == 0 { n - 1 } else { cur - 1 };
        gtk::gtk_single_selection_set_selected(cc.selection, prev);
        gtk::gtk_list_view_scroll_to(cc.list.cast(), prev, gtk::GTK_LIST_SCROLL_NONE, null_mut());
        return TRUE;
    }
    if key == gdk::GDK_KEY_Page_Down || key == gdk::GDK_KEY_Page_Up {
        let mut cur = gtk::gtk_single_selection_get_selected(cc.selection);
        if cur == invalid {
            cur = 0;
        }
        let next = if key == gdk::GDK_KEY_Page_Down {
            cur.wrapping_add(5).min(n - 1)
        } else if cur > 5 {
            cur - 5
        } else {
            0
        };
        gtk::gtk_single_selection_set_selected(cc.selection, next);
        gtk::gtk_list_view_scroll_to(cc.list.cast(), next, gtk::GTK_LIST_SCROLL_NONE, null_mut());
        return TRUE;
    }
    FALSE
}

unsafe fn is_trigger_char(cc: &CodeComplete, text: *const c_char, len: c_int) -> bool {
    if len != 1 {
        return false;
    }
    let srv = code_intel_completion_triggers(cc.app, cc.tab);
    !srv.is_null() && !libc::strchr(srv, *text as c_int).is_null()
}

unsafe extern "C" fn on_insert_text_after(_buf: *mut gtk::GtkTextBuffer, _loc: *mut gtk::GtkTextIter, text: *mut c_char,
                                          len: c_int, data: *mut c_void) {
    let ccp = data as *mut CodeComplete;
    let cc = &mut *ccp;
    if cc.applying || (*cc.tab).view_passive != FALSE || gtk::gtk_widget_has_focus((*cc.tab).view) == FALSE {
        return;
    }
    if (*cc.tab).mode == MODE_ORGMODE || code_nav_is_code(cc.tab) == FALSE {
        return;
    }
    if let Some(can_auto) = cc.can_auto {
        if can_auto(cc.tab) == FALSE {
            return;
        }
    }
    if len <= 0 || len > 4 || !libc::memchr(text.cast(), b'\n' as c_int, len as usize).is_null() {
        code_complete_hide(cc.tab);
        return;
    }

    if is_trigger_char(cc, text, len) {
        cancel_pending(cc);
        cc.pending_trigger = gffi::g_strndup(text, len as usize);
        cc.timer_id = gffi::g_timeout_add(TRIGGER_DELAY_MS, Some(on_auto_timer), data);
        return;
    }

    let (mut line, mut pfx_start, mut cur_col) = (0, 0, 0);
    let pfx = current_prefix(cc.tab, &mut line, &mut pfx_start, &mut cur_col);
    if cc.visible && !cc.incomplete && line == cc.anchor_line && pfx_start == cc.prefix_start_col && *pfx != 0 {
        refilter_and_present(ccp, pfx);
    } else if libc::strlen(pfx) >= 2 {
        cancel_pending(cc);
        cc.timer_id = gffi::g_timeout_add(AUTO_DELAY_MS, Some(on_auto_timer), data);
    } else if cc.visible {
        code_complete_hide(cc.tab);
    }
    gffi::g_free(pfx.cast());
}

unsafe extern "C" fn on_delete_range_after(_buf: *mut gtk::GtkTextBuffer, _start: *mut gtk::GtkTextIter,
                                           _end: *mut gtk::GtkTextIter, data: *mut c_void) {
    let ccp = data as *mut CodeComplete;
    let cc = &mut *ccp;
    if cc.applying || !cc.visible {
        return;
    }
    let (mut line, mut pfx_start, mut cur_col) = (0, 0, 0);
    let pfx = current_prefix(cc.tab, &mut line, &mut pfx_start, &mut cur_col);
    if line != cc.anchor_line || pfx_start != cc.prefix_start_col || *pfx == 0 {
        code_complete_hide(cc.tab);
    } else {
        refilter_and_present(ccp, pfx);
    }
    gffi::g_free(pfx.cast());
}

unsafe extern "C" fn on_cursor_moved(_buf: *mut gobject::GObject, _ps: *mut gobject::GParamSpec, data: *mut c_void) {
    let cc = &mut *(data as *mut CodeComplete);
    if cc.applying || !cc.visible {
        return;
    }
    if let Some(can_auto) = cc.can_auto {
        if can_auto(cc.tab) == FALSE {
            code_complete_hide(cc.tab);
            return;
        }
    }
    let buf = (*cc.tab).buffer;
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut it, gtk::gtk_text_buffer_get_insert(buf));
    if gtk::gtk_text_iter_get_line(&it) != cc.anchor_line {
        code_complete_hide(cc.tab);
    }
}

unsafe extern "C" fn on_focus_leave(_ctrl: *mut gtk::GtkEventControllerFocus, data: *mut c_void) {
    code_complete_hide((*(data as *mut CodeComplete)).tab);
}

unsafe extern "C" fn on_click_press(_g: *mut gtk::GtkGestureClick, _n: c_int, _x: f64, _y: f64, data: *mut c_void) {
    let cc = &*(data as *mut CodeComplete);
    if cc.visible {
        code_complete_hide(cc.tab);
    }
}

unsafe extern "C" fn on_view_destroy(_view: *mut Widget, data: *mut c_void) {
    let cc = &mut *(data as *mut CodeComplete);
    cancel_pending(cc);
    if !cc.popover.is_null() {
        gtk::gtk_widget_unparent(cc.popover);
        cc.popover = null_mut();
    }
    if !cc.tab.is_null() && !(*cc.tab).buffer.is_null() {
        gobject::g_signal_handlers_disconnect_matched((*cc.tab).buffer.cast(), gobject::G_SIGNAL_MATCH_DATA, 0, 0,
                                                      null_mut(), null_mut(), data);
    }
}

unsafe extern "C" fn comp_free(data: *mut c_void) {
    let mut cc = Box::from_raw(data as *mut CodeComplete);
    cancel_pending(&mut cc);
    if !cc.all_items.is_null() {
        gffi::g_ptr_array_unref(cc.all_items);
    }
    if !cc.store.is_null() {
        gobject::g_object_unref(cc.store.cast());
    }
}

/// Stop completing in tab (its view is going)
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_complete_detach(tab: *mut EditorTab) {
    let cc = comp_of(tab);
    if cc.is_null() {
        return;
    }
    gobject::g_signal_handlers_disconnect_matched((*tab).view.cast(),
                                                  gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA, 0, 0,
                                                  null_mut(), on_view_destroy as *mut c_void, cc.cast());
    on_view_destroy((*tab).view, cc.cast());
}

type DestroyHandler = unsafe extern "C" fn(*mut Widget, *mut c_void);
type LeaveHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerFocus, *mut c_void);
type PressHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);
type InsertHandler = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut gtk::GtkTextIter, *mut c_char, c_int, *mut c_void);
type DeleteHandler = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut gtk::GtkTextIter, *mut gtk::GtkTextIter, *mut c_void);
type MovedHandler = unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void);

/// Complete in tab: as it is typed (when can_auto says so, may be NULL)
/// and on demand
///
/// # Safety
/// `app` is the application's data; `tab` NULL or an editor tab.
pub unsafe extern "C" fn code_complete_attach(app: *mut AppData, tab: *mut EditorTab, can_auto: CodeCompleteCanAutoFunc) {
    if tab.is_null() || (*tab).view.is_null() || (*tab).buffer.is_null() || !comp_of(tab).is_null() {
        return;
    }
    let cc = Box::into_raw(Box::new(CodeComplete { app,
                                                   tab,
                                                   can_auto,
                                                   popover: null_mut(),
                                                   list: null_mut(),
                                                   doc_label: null_mut(),
                                                   store: null_mut(),
                                                   selection: null_mut(),
                                                   all_items: null_mut(),
                                                   incomplete: false,
                                                   visible: false,
                                                   applying: false,
                                                   anchor_line: 0,
                                                   prefix_start_col: 0,
                                                   timer_id: 0,
                                                   pending_trigger: null_mut(),
                                                   lsp_req_id: 0,
                                                   serial: 0 }));
    let view = (*tab).view;
    gobject::g_object_set_data_full(view.cast(), COMPLETE_KEY.as_ptr(), cc.cast(), Some(comp_free));
    connect(view.cast(), c"destroy", on_view_destroy as DestroyHandler as *const (), cc.cast(), false);

    let focus = gtk::gtk_event_controller_focus_new();
    connect(focus.cast(), c"leave", on_focus_leave as LeaveHandler as *const (), cc.cast(), false);
    gtk::gtk_widget_add_controller(view, focus);

    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), 0);
    gtk::gtk_event_controller_set_propagation_phase(click.cast(), gtk::GTK_PHASE_CAPTURE);
    connect(click.cast(), c"pressed", on_click_press as PressHandler as *const (), cc.cast(), false);
    gtk::gtk_widget_add_controller(view, click.cast());

    let buf = (*tab).buffer;
    connect(buf.cast(), c"insert-text", on_insert_text_after as InsertHandler as *const (), cc.cast(), true);
    connect(buf.cast(), c"delete-range", on_delete_range_after as DeleteHandler as *const (), cc.cast(), true);
    connect(buf.cast(), c"notify::cursor-position", on_cursor_moved as MovedHandler as *const (), cc.cast(), false);
}
