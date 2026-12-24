//! What the files of the editor modes share (editor/editor_modes_private.rs):
//! the mode state of a tab, its prefixes, and the functions of the mode
//! files.

use crate::core::app_types::Tab;
use crate::core::app_types::App;
use crate::core::app_types::EditorTab;
use crate::glib::Gboolean;
use gtk4::ffi::GtkWidget;
use gtk4::prelude::Cast as _;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, c_void, CStr};
use std::rc::Rc;

/// EmacsPrefix
pub type EmacsPrefix = c_int;
pub const EMACS_PREFIX_NONE: EmacsPrefix = 0;
pub const EMACS_PREFIX_CTRL_X: EmacsPrefix = 1;
pub const EMACS_PREFIX_META_G: EmacsPrefix = 2;
pub const EMACS_PREFIX_CTRL_H: EmacsPrefix = 3;
pub const EMACS_PREFIX_CTRL_X_R: EmacsPrefix = 5; // rectangles and registers
pub const EMACS_PREFIX_READ: EmacsPrefix = 4; // a command waits for a character (M-z, quoted-insert)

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
pub const EMACS_MINI_QUERY: EmacsMiniMode = 9; // M-%: a match shown, each key an answer

/// OrgPrefix
pub type OrgPrefix = c_int;
pub const ORG_PREFIX_NONE: OrgPrefix = 0;
pub const ORG_PREFIX_C_C: OrgPrefix = 1;
pub const ORG_PREFIX_C_C_C_X: OrgPrefix = 2;
pub const ORG_PREFIX_SPARSE: OrgPrefix = 3;
pub const ORG_PREFIX_PRIORITY: OrgPrefix = 4;

/// EmacsPromptFunc: answer of emacs_prompt(): text typed (None: no
/// answer), data given to emacs_prompt()
pub type EmacsPromptFunc = Option<std::rc::Rc<dyn Fn(&Tab, Option<&str>, Option<&str>)>>;

pub use crate::vim::vim_engine::VimEngine;

/// One step of the incremental search, for DEL (emacs_is_steps)
pub struct EmacsIsearchStep {
    pub base: c_int,
    pub query: String,
    pub ms: c_int,
    pub me: c_int,
    pub has: Gboolean,
    pub failing: Gboolean,
    pub wrapped: Gboolean,
    pub forward: Gboolean,
}

/// EditorModeState: mode-specific data for one EditorTab, owned by the tab
/// (editor_modes_init_tab() boxes it, editor_modes_free_tab() drops it)
pub struct EditorModeState {
    pub tab: std::rc::Weak<EditorTab>,
    pub app: Option<App>,

    pub tags_initialized: Gboolean,

    // --- Notepad UI & State ---
    pub np_box: Option<gtk4::Box>,
    pub np_find_bar: Option<gtk4::Box>,
    pub np_find_entry: Option<gtk4::Entry>,
    pub np_replace_entry: Option<gtk4::Entry>,
    pub np_replace_box: Option<gtk4::Box>,
    pub np_file_label: Option<gtk4::Label>,
    pub np_status_label: Option<gtk4::Label>,
    pub np_info_label: Option<gtk4::Label>,
    pub np_save_bar: Option<gtk4::Box>,
    pub np_save_entry: Option<gtk4::Entry>,
    pub np_goto_bar: Option<gtk4::Box>,
    pub np_goto_entry: Option<gtk4::Entry>,
    pub np_chord_k: Gboolean,
    pub np_ms: c_int,
    pub np_me: c_int,
    pub np_origin: c_int,
    pub np_setting: Gboolean,
    pub np_replacing: Gboolean,

    // --- Emacs UI & State ---
    pub emacs_box: Option<gtk4::Box>,
    pub emacs_modeline: Option<gtk4::Box>,
    pub emacs_ml_status: Option<gtk4::Label>,
    pub emacs_ml_bufname: Option<gtk4::Label>,
    pub emacs_ml_modes: Option<gtk4::Label>,
    pub emacs_ml_pos: Option<gtk4::Label>,
    pub emacs_ml_linecol: Option<gtk4::Label>,
    pub emacs_ml_vc: Option<gtk4::Label>,
    pub emacs_minibuffer: Option<gtk4::Box>,
    pub emacs_mb_prompt: Option<gtk4::Label>,
    pub emacs_mb_entry: Option<gtk4::Entry>,
    pub emacs_mb_echo: Option<gtk4::Label>,

    pub emacs_prefix: EmacsPrefix,
    pub emacs_mini_mode: EmacsMiniMode,
    pub emacs_mark_active: Gboolean,
    pub emacs_mark: Option<gtk4::TextMark>,
    pub emacs_last_search: Option<String>,
    pub emacs_last_regexp: Option<String>, // of C-M-s
    pub emacs_is_regexp: Gboolean,
    pub emacs_is_base: c_int, // where an expression is looked for from, typed further
    pub emacs_qr_find: Option<String>,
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
    pub emacs_block_eol: Option<gtk4::Widget>,
    pub emacs_block_view: Option<gtk4::glib::WeakRef<gtk4::Widget>>, // forgotten when the view goes
    pub emacs_block_tick: c_uint,
    pub emacs_block_frames: c_int,
    pub emacs_prompt_cb: EmacsPromptFunc,
    pub emacs_prompt_data: Option<String>,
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
    pub vim_box: Option<gtk4::Box>,
    pub vim_statusline: Option<gtk4::Box>,
    pub vim_sl_mode: Option<gtk4::Label>,
    pub vim_sl_file: Option<gtk4::Label>,
    pub vim_sl_ruler: Option<gtk4::Label>,
    pub vim_sl_info: Option<gtk4::Label>,
    pub vim_commandline: Option<gtk4::Box>,
    pub vim_cl_prompt: Option<gtk4::Label>,
    pub vim_cl_entry: Option<gtk4::Entry>,
    pub vim_cl_echo: Option<gtk4::Label>,

    pub vim_sl_showcmd: Option<gtk4::Label>,
    pub vim: Option<std::rc::Rc<VimEngine>>,
    pub vim_cl_setting: Gboolean,
    pub vim_cl_ctrl_r: Gboolean,
    pub vim_echo_sticky: Gboolean,
    pub vim_ctrl_w: Gboolean,
    pub vim_hist_prefix: Option<String>,
    pub vim_wild_label: Option<gtk4::Label>,
    pub vim_wild: Option<Vec<Vec<u8>>>,
    pub vim_wild_orig: Option<Vec<u8>>,
    pub vim_wild_at: usize,
    pub vim_wild_index: c_int,
    pub vim_wild_first: c_int,
    pub vim_cursor_placed: Gboolean,
    pub diag_shown: Gboolean,
}

impl Default for EditorModeState {
    fn default() -> Self {
        Self {
            tab: Default::default(),
            app: None,
            tags_initialized: Default::default(),
            np_box: Default::default(),
            np_find_bar: Default::default(),
            np_find_entry: Default::default(),
            np_replace_entry: Default::default(),
            np_replace_box: Default::default(),
            np_file_label: Default::default(),
            np_status_label: Default::default(),
            np_info_label: Default::default(),
            np_save_bar: Default::default(),
            np_save_entry: Default::default(),
            np_goto_bar: Default::default(),
            np_goto_entry: Default::default(),
            np_chord_k: Default::default(),
            np_ms: Default::default(),
            np_me: Default::default(),
            np_origin: Default::default(),
            np_setting: Default::default(),
            np_replacing: Default::default(),
            emacs_box: Default::default(),
            emacs_modeline: Default::default(),
            emacs_ml_status: Default::default(),
            emacs_ml_bufname: Default::default(),
            emacs_ml_modes: Default::default(),
            emacs_ml_pos: Default::default(),
            emacs_ml_linecol: Default::default(),
            emacs_ml_vc: Default::default(),
            emacs_minibuffer: Default::default(),
            emacs_mb_prompt: Default::default(),
            emacs_mb_entry: Default::default(),
            emacs_mb_echo: Default::default(),
            emacs_prefix: Default::default(),
            emacs_mini_mode: Default::default(),
            emacs_mark_active: Default::default(),
            emacs_mark: Default::default(),
            emacs_last_search: Default::default(),
            emacs_last_regexp: Default::default(),
            emacs_is_regexp: Default::default(),
            emacs_is_base: Default::default(),
            emacs_qr_find: Default::default(),
            emacs_is_steps: Default::default(),
            emacs_is_origin: Default::default(),
            emacs_is_ms: Default::default(),
            emacs_is_me: Default::default(),
            emacs_is_has: Default::default(),
            emacs_is_failing: Default::default(),
            emacs_is_wrapped: Default::default(),
            emacs_is_forward: Default::default(),
            emacs_is_setting: Default::default(),
            emacs_block_on: Default::default(),
            emacs_block_eol: Default::default(),
            emacs_block_view: Default::default(),
            emacs_block_tick: Default::default(),
            emacs_block_frames: Default::default(),
            emacs_prompt_cb: Default::default(),
            emacs_prompt_data: Default::default(),
            emacs_completions: Default::default(),
            emacs_complete_word: Default::default(),
            emacs_universal_arg: Default::default(),
            emacs_last_set_mark: Default::default(),
            emacs_recenter_step: Default::default(),
            emacs_auto_revert: Default::default(),
            org_prefix: Default::default(),
            org_revealing: Default::default(),
            vim_box: Default::default(),
            vim_statusline: Default::default(),
            vim_sl_mode: Default::default(),
            vim_sl_file: Default::default(),
            vim_sl_ruler: Default::default(),
            vim_sl_info: Default::default(),
            vim_commandline: Default::default(),
            vim_cl_prompt: Default::default(),
            vim_cl_entry: Default::default(),
            vim_cl_echo: Default::default(),
            vim_sl_showcmd: Default::default(),
            vim: Default::default(),
            vim_cl_setting: Default::default(),
            vim_cl_ctrl_r: Default::default(),
            vim_echo_sticky: Default::default(),
            vim_ctrl_w: Default::default(),
            vim_hist_prefix: Default::default(),
            vim_wild_label: Default::default(),
            vim_wild: Default::default(),
            vim_wild_orig: Default::default(),
            vim_wild_at: Default::default(),
            vim_wild_index: Default::default(),
            vim_wild_first: Default::default(),
            vim_cursor_placed: Default::default(),
            diag_shown: Default::default(),
        }
    }
}

/// The raw pointer of a widget field of EditorModeState (NULL for None),
/// for the C-shaped code not moved to gtk4-rs yet. Borrowed: valid while
/// the state holds the widget
pub trait WidgetPtr {
    fn p(&self) -> *mut GtkWidget;
}

impl<T: gtk4::prelude::IsA<gtk4::Widget>> WidgetPtr for Option<T> {
    fn p(&self) -> *mut GtkWidget {
        self.as_ref().map_or(std::ptr::null_mut(), |w| gtk4::glib::object::ObjectType::as_ptr(w.upcast_ref::<gtk4::Widget>()))
    }
}

/// The mode state of a tab, shared by its Ext slot and whoever uses it
pub type ModeState = Rc<RefCell<EditorModeState>>;

/// A new mode state of tab in app (mode_state_put() gives it to the tab)
pub fn mode_state_new(tab: &Tab, app: App) -> ModeState {
    let tab = Rc::downgrade(tab);
    Rc::new(RefCell::new(EditorModeState { tab, app: Some(app), ..Default::default() }))
}

/// The mode state of a tab, in its Ext (editor_modes_init_tab() to
/// editor_modes_free_tab())
#[derive(Default)]
struct ModeSlot(RefCell<Option<ModeState>>);

fn slot_state(tab: &Tab) -> Option<ModeState> {
    let slot = tab.ext.get::<ModeSlot>();
    slot.and_then(|s| s.0.borrow().clone())
}

/// The mode state of tab, or NULL: valid while the tab holds it
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn mode_state(tab: &Tab) -> *mut EditorModeState {
    slot_state(tab).map_or(std::ptr::null_mut(), |s| s.as_ptr())
}

/// Make st the mode state of tab (the one it replaces is dropped)
pub fn mode_state_put(tab: &EditorTab, st: ModeState) {
    let old = tab.ext.get_or_init::<ModeSlot>().0.replace(Some(st));
    drop(old); // with no borrow of the slot held
}

/// Take the mode state from tab (None: none)
pub fn mode_state_take(tab: &EditorTab) -> Option<ModeState> {
    tab.ext.take::<ModeSlot>().and_then(|s| s.0.take())
}

/// The mode state of tab, to read or change (None for NULL or no state).
/// Short-lived: not kept across a call that may reach the state again
pub fn mode_state_mut<'a>(tab: &Tab) -> Option<&'a mut EditorModeState> {
    // SAFETY: NULL or an editor tab, its mode state NULL or its own (alive
    // with the tab)
    unsafe { mode_state(tab).as_mut() }
}

/// f with the mode state of tab (None for NULL or no state). f calls
/// nothing that may reach the state again (no widget call, no signal): a
/// call made while f runs finds no state
pub fn with_state<T>(tab: &Tab, f: impl FnOnce(&mut EditorModeState) -> T) -> Option<T> {
    let state = slot_state(tab)?;
    let mut st = state.try_borrow_mut().ok()?;
    Some(f(&mut st))
}

/// The Vim engine of a tab in Vim mode (tab NULL or an editor tab)
pub fn tab_vim(tab: &Tab) -> Option<std::rc::Rc<VimEngine>> {
    // SAFETY: NULL or an editor tab, its mode state NULL or its own
    unsafe {
        let st = mode_state(tab);
        if !st.is_null() && tab.mode.get() == crate::editor::editor_defs::EDITOR_MODE_VIM {
            (*st).vim.clone()
        } else {
            None
        }
    }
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
    static TAB_HANDLERS: std::cell::RefCell<Vec<(std::rc::Weak<EditorTab>, gtk4::glib::WeakRef<gtk4::glib::Object>, gtk4::glib::SignalHandlerId)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Keep a handler of tab on object, disconnected when the tab is released
pub fn tab_keep_handler<O: gtk4::prelude::IsA<gtk4::glib::Object>>(tab: &Tab, object: &O, id: gtk4::glib::SignalHandlerId) {
    let weak = gtk4::prelude::ObjectExt::downgrade(object.upcast_ref::<gtk4::glib::Object>());
    TAB_HANDLERS.with_borrow_mut(|v| v.push((Rc::downgrade(tab), weak, id)));
}

/// Disconnect the handlers tab_keep_handler() kept for tab
pub fn tab_release_handlers(tab: &Tab) {
    let mine: Vec<_> = TAB_HANDLERS.with_borrow_mut(|v| {
        let (mine, rest) = std::mem::take(v).into_iter().partition(|(t, ..)| std::ptr::eq(t.as_ptr(), Rc::as_ptr(tab)));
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
