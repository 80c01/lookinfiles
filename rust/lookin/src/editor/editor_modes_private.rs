//! What the files of the editor modes share (editor/editor_modes_private.rs):
//! the mode state of a tab, its prefixes, and the functions of the mode
//! files. The editor_block_cursor suite (rust/lookin/tests/unit) checks
//! editor_mode_state_rust_offset() against the layout of EditorModeState.

use crate::core::app_types::{AppData, EditorTab};
use crate::glib::Gboolean;
use gtk4::ffi::{GtkTextMark, GtkWidget};
use gtk4::prelude::Cast as _;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::mem::{offset_of, size_of};

/// EmacsPrefix
pub type EmacsPrefix = c_int;
pub const EMACS_PREFIX_NONE: EmacsPrefix = 0;
pub const EMACS_PREFIX_CTRL_X: EmacsPrefix = 1;
pub const EMACS_PREFIX_META_G: EmacsPrefix = 2;
pub const EMACS_PREFIX_CTRL_H: EmacsPrefix = 3;

/// EmacsMiniMode
pub type EmacsMiniMode = c_int;
pub const EMACS_MINI_NONE: EmacsMiniMode = 0;
pub const EMACS_MINI_ISEARCH_FWD: EmacsMiniMode = 1;
pub const EMACS_MINI_ISEARCH_BWD: EmacsMiniMode = 2;
pub const EMACS_MINI_QUERY_REPLACE_FIND: EmacsMiniMode = 3;
pub const EMACS_MINI_QUERY_REPLACE_REP: EmacsMiniMode = 4;
pub const EMACS_MINI_WRITE_FILE: EmacsMiniMode = 5;
pub const EMACS_MINI_GOTO_LINE: EmacsMiniMode = 6;
pub const EMACS_MINI_MX: EmacsMiniMode = 7;
pub const EMACS_MINI_CALLBACK: EmacsMiniMode = 8;

/// OrgPrefix
pub type OrgPrefix = c_int;
pub const ORG_PREFIX_NONE: OrgPrefix = 0;
pub const ORG_PREFIX_C_C: OrgPrefix = 1;
pub const ORG_PREFIX_C_C_C_X: OrgPrefix = 2;
pub const ORG_PREFIX_SPARSE: OrgPrefix = 3;
pub const ORG_PREFIX_PRIORITY: OrgPrefix = 4;

/// EmacsPromptFunc: answer of emacs_prompt(): text typed, data given to
/// emacs_prompt()
pub type EmacsPromptFunc = Option<unsafe extern "C" fn(tab: *mut EditorTab, text: *const c_char, data: *mut c_char)>;

pub use crate::vim::vim_engine::VimEngine;

/// One step of the incremental search, for DEL (emacs_is_steps)
pub struct EmacsIsearchStep {
    pub query: String,
    pub ms: c_int,
    pub me: c_int,
    pub has: Gboolean,
    pub failing: Gboolean,
    pub wrapped: Gboolean,
    pub forward: Gboolean,
}

/// EditorModeState: mode-specific data for one EditorTab
#[repr(C)]
pub struct EditorModeState {
    pub tab: *mut EditorTab,
    pub app: *mut AppData,

    pub tags_initialized: Gboolean,

    // --- Notepad UI & State ---
    pub np_box: *mut GtkWidget,
    pub np_find_bar: *mut GtkWidget,
    pub np_find_entry: *mut GtkWidget,
    pub np_replace_entry: *mut GtkWidget,
    pub np_replace_box: *mut GtkWidget,
    pub np_file_label: *mut GtkWidget,
    pub np_status_label: *mut GtkWidget,
    pub np_info_label: *mut GtkWidget,
    pub np_save_bar: *mut GtkWidget,
    pub np_save_entry: *mut GtkWidget,
    pub np_goto_bar: *mut GtkWidget,
    pub np_goto_entry: *mut GtkWidget,
    pub np_chord_k: Gboolean,
    pub np_ms: c_int,
    pub np_me: c_int,
    pub np_origin: c_int,
    pub np_setting: Gboolean,
    pub np_replacing: Gboolean,

    // --- Emacs UI & State ---
    pub emacs_box: *mut GtkWidget,
    pub emacs_modeline: *mut GtkWidget,
    pub emacs_ml_status: *mut GtkWidget,
    pub emacs_ml_bufname: *mut GtkWidget,
    pub emacs_ml_modes: *mut GtkWidget,
    pub emacs_ml_pos: *mut GtkWidget,
    pub emacs_ml_linecol: *mut GtkWidget,
    pub emacs_ml_vc: *mut GtkWidget,
    pub emacs_minibuffer: *mut GtkWidget,
    pub emacs_mb_prompt: *mut GtkWidget,
    pub emacs_mb_entry: *mut GtkWidget,
    pub emacs_mb_echo: *mut GtkWidget,

    pub emacs_prefix: EmacsPrefix,
    pub emacs_mini_mode: EmacsMiniMode,
    pub emacs_mark_active: Gboolean,
    pub emacs_mark: *mut GtkTextMark,
    pub emacs_last_search: *mut c_char,
    pub emacs_qr_find: *mut c_char,
    pub emacs_qr_rep: *mut c_char,
    pub emacs_qr_count: c_int,
    pub emacs_search_start_mark: *mut GtkTextMark,
    pub emacs_is_steps: Option<Vec<EmacsIsearchStep>>,
    pub emacs_is_origin: c_int,
    pub emacs_is_ms: c_int,
    pub emacs_is_me: c_int,
    pub emacs_is_has: Gboolean,
    pub emacs_is_failing: Gboolean,
    pub emacs_is_wrapped: Gboolean,
    pub emacs_is_forward: Gboolean,
    pub emacs_is_setting: Gboolean,
    pub emacs_block_on: Gboolean,
    pub emacs_block_eol: *mut GtkWidget,
    pub emacs_block_view: *mut GtkWidget,
    pub emacs_block_tick: c_uint,
    pub emacs_block_frames: c_int,
    pub emacs_prompt_cb: EmacsPromptFunc,
    pub emacs_prompt_data: *mut c_char,
    pub emacs_completions: Option<Vec<String>>,
    pub emacs_complete_word: Gboolean,
    pub emacs_universal_arg: Gboolean,
    pub emacs_last_set_mark: Gboolean,
    pub emacs_recenter_step: c_int,
    pub emacs_auto_revert: Gboolean,

    // --- Org-mode (editor_org.c) ---
    pub org_prefix: OrgPrefix,
    pub org_revealing: Gboolean,

    // --- Vim UI & State ---
    pub vim_box: *mut GtkWidget,
    pub vim_statusline: *mut GtkWidget,
    pub vim_sl_mode: *mut GtkWidget,
    pub vim_sl_file: *mut GtkWidget,
    pub vim_sl_ruler: *mut GtkWidget,
    pub vim_sl_info: *mut GtkWidget,
    pub vim_commandline: *mut GtkWidget,
    pub vim_cl_prompt: *mut GtkWidget,
    pub vim_cl_entry: *mut GtkWidget,
    pub vim_cl_echo: *mut GtkWidget,

    pub vim_sl_showcmd: *mut GtkWidget,
    pub vim: Option<std::rc::Rc<VimEngine>>, // None while zeroed (g_malloc0)
    pub vim_cl_setting: Gboolean,
    pub vim_cl_ctrl_r: Gboolean,
    pub vim_echo_sticky: Gboolean,
    pub vim_ctrl_w: Gboolean,
    pub vim_hist_prefix: *mut c_char,
    pub vim_wild_label: *mut GtkWidget,
    pub vim_wild: *mut *mut c_char,
    pub vim_wild_orig: *mut c_char,
    pub vim_wild_at: usize,
    pub vim_wild_index: c_int,
    pub vim_wild_first: c_int,
    pub vim_cursor_placed: Gboolean,
    pub diag_shown: Gboolean,
}

/// The mode state of tab, or NULL
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn mode_state(tab: *mut EditorTab) -> *mut EditorModeState {
    if tab.is_null() {
        std::ptr::null_mut()
    } else {
        (*tab).mode_state.cast()
    }
}

/// The mode state of tab, to read or change (None for NULL or no state).
/// Short-lived: not kept across a call that may reach the state again
pub fn mode_state_mut<'a>(tab: *mut EditorTab) -> Option<&'a mut EditorModeState> {
    // SAFETY: NULL or an editor tab, its mode state NULL or its own (alive
    // with the tab)
    unsafe { mode_state(tab).as_mut() }
}

/// The Vim engine of a tab in Vim mode (tab NULL or an editor tab)
pub fn tab_vim(tab: *mut EditorTab) -> Option<std::rc::Rc<VimEngine>> {
    // SAFETY: NULL or an editor tab, its mode state NULL or its own
    unsafe {
        let st = mode_state(tab);
        if !st.is_null() && (*tab).mode == crate::editor::editor_defs::EDITOR_MODE_VIM {
            (*st).vim.clone()
        } else {
            None
        }
    }
}

// ---- Layout, for the unit tests ----

fn pointee_size<T>(_: *const T) -> usize {
    size_of::<T>()
}

macro_rules! fields {
    ($t:ty; $($f:ident),* $(,)?) => {{
        let value = std::mem::MaybeUninit::<$t>::uninit();
        let base = value.as_ptr();
        // SAFETY: addr_of! takes the address of a field without reading it
        vec![$((stringify!($f), offset_of!($t, $f), pointee_size(unsafe { std::ptr::addr_of!((*base).$f) }))),*]
    }};
}

fn layout() -> Vec<(&'static str, usize, usize)> {
    fields!(EditorModeState; tab, app, tags_initialized, np_box, np_find_bar, np_find_entry, np_replace_entry,
        np_replace_box, np_file_label, np_status_label, np_info_label, np_save_bar, np_save_entry, np_goto_bar,
        np_goto_entry, np_chord_k, np_ms, np_me, np_origin, np_setting, np_replacing, emacs_box, emacs_modeline,
        emacs_ml_status, emacs_ml_bufname, emacs_ml_modes, emacs_ml_pos, emacs_ml_linecol, emacs_ml_vc,
        emacs_minibuffer, emacs_mb_prompt, emacs_mb_entry, emacs_mb_echo, emacs_prefix, emacs_mini_mode,
        emacs_mark_active, emacs_mark, emacs_last_search, emacs_qr_find, emacs_qr_rep, emacs_qr_count,
        emacs_search_start_mark, emacs_is_steps, emacs_is_origin, emacs_is_ms, emacs_is_me, emacs_is_has,
        emacs_is_failing, emacs_is_wrapped, emacs_is_forward, emacs_is_setting, emacs_block_on, emacs_block_eol,
        emacs_block_view, emacs_block_tick, emacs_block_frames, emacs_prompt_cb, emacs_prompt_data,
        emacs_completions, emacs_complete_word, emacs_universal_arg, emacs_last_set_mark, emacs_recenter_step,
        emacs_auto_revert, org_prefix, org_revealing, vim_box, vim_statusline, vim_sl_mode, vim_sl_file,
        vim_sl_ruler, vim_sl_info, vim_commandline, vim_cl_prompt, vim_cl_entry, vim_cl_echo, vim_sl_showcmd, vim,
        vim_cl_setting, vim_cl_ctrl_r, vim_echo_sticky, vim_ctrl_w, vim_hist_prefix, vim_wild_label, vim_wild,
        vim_wild_orig, vim_wild_at, vim_wild_index, vim_wild_first, vim_cursor_placed, diag_shown)
}

/// The offset of a field of EditorModeState in the Rust mirror, -1 if it
/// has none; with field NULL, the size of the structure
///
/// # Safety
/// `field` is NULL or a C string.
pub unsafe extern "C" fn editor_mode_state_rust_offset(field: *const c_char) -> isize {
    if field.is_null() {
        return size_of::<EditorModeState>() as isize;
    }
    let name = CStr::from_ptr(field).to_bytes();
    layout().iter().find(|(n, ..)| n.as_bytes() == name).map_or(-1, |&(_, o, _)| o as isize)
}

/// The number of fields of EditorModeState in the Rust mirror
pub extern "C" fn editor_mode_state_rust_fields() -> usize {
    layout().len()
}

// ---- Helpers of the Rust editor modules ----

/// The object of a raw pointer of the C-shaped structures (EditorTab,
/// EditorModeState), None for NULL or another type. A plain reference: a
/// floating widget stays floating, where from_glib_none() would sink it
///
/// # Safety
/// `p` is NULL or a live GObject.
pub unsafe fn obj_ref<T: gtk4::glib::object::ObjectType + gtk4::prelude::IsA<gtk4::glib::Object>>(p: *mut c_void) -> Option<T> {
    if p.is_null() {
        return None;
    }
    let o: gtk4::glib::Object = gtk4::glib::translate::from_glib_full(gtk4::glib::gobject_ffi::g_object_ref(p.cast()));
    gtk4::prelude::Cast::downcast(o).ok()
}

thread_local! {
    /// The handlers (closures) of each tab on its buffer and other objects,
    /// disconnected when the tab is released (editor_view_release())
    static TAB_HANDLERS: std::cell::RefCell<Vec<(*mut EditorTab, gtk4::glib::WeakRef<gtk4::glib::Object>, gtk4::glib::SignalHandlerId)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Keep a handler of tab on object, disconnected when the tab is released
pub fn tab_keep_handler<O: gtk4::prelude::IsA<gtk4::glib::Object>>(tab: *mut EditorTab, object: &O, id: gtk4::glib::SignalHandlerId) {
    let weak = gtk4::prelude::ObjectExt::downgrade(object.upcast_ref::<gtk4::glib::Object>());
    TAB_HANDLERS.with_borrow_mut(|v| v.push((tab, weak, id)));
}

/// Disconnect the handlers tab_keep_handler() kept for tab
pub fn tab_release_handlers(tab: *mut EditorTab) {
    let mine: Vec<_> = TAB_HANDLERS.with_borrow_mut(|v| {
        let (mine, rest) = std::mem::take(v).into_iter().partition(|(t, ..)| *t == tab);
        *v = rest;
        mine
    });
    for (_, weak, id) in mine {
        if let Some(o) = weak.upgrade() {
            gtk4::prelude::ObjectExt::disconnect(&o, id);
        }
    }
}

/// g_signal_connect_data() of a handler of any signature (cast to a plain
/// function pointer, as G_CALLBACK() does); flags: G_CONNECT_AFTER...
///
/// # Safety
/// `object` is a GObject, `handler` a function of the signal's signature.
pub unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void, flags: c_uint)
                      -> std::ffi::c_ulong {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gtk4::glib::gobject_ffi::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, flags)
}

/// text_tag_create() (ensure FALSE) or text_tag_ensure() with string
/// properties (role values such as "@bg_view")
///
/// # Safety
/// `buffer` is a text buffer.
pub unsafe fn tag_strings(buffer: *mut gtk4::ffi::GtkTextBuffer, name: &CStr, ensure: bool, props: &[(&CStr, &CStr)])
                          -> *mut gtk4::ffi::GtkTextTag {
    let props: Vec<(&CStr, crate::theme::text_tags::TagVal)> = props.iter().map(|&(n, v)| (n, crate::theme::text_tags::TagVal::S(v))).collect();
    gtk4::glib::object::ObjectType::as_ptr(&crate::theme::text_tags::text_tag_create(&gtk4::glib::translate::from_glib_none(buffer), Some(name), ensure, &props))
}
