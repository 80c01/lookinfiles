//! What the files of the editor modes share (editor/editor_modes_private.rs):
//! the mode state of a tab, its prefixes, and the functions of the mode
//! files.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::core::app_types::EditorTab;
use crate::core::app_types::Tab;
use crate::core::view_modes::EditorMode;
use gtk4::prelude::Cast as _;
use std::cell::RefCell;
use std::rc::Rc;

/// The first keys typed of an Emacs key sequence
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmacsPrefix {
    #[default]
    None,
    CtrlX,
    MetaG,
    CtrlH,
    Read,   // a command waits for a character (M-z, quoted-insert)
    CtrlXR, // rectangles and registers
}

/// What the minibuffer asks
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmacsMiniMode {
    #[default]
    None,
    IsearchFwd,
    IsearchBwd,
    QueryReplaceFind,
    QueryReplaceRep,
    WriteFile,
    GotoLine,
    Mx,
    Callback,
    Query, // M-%: a match shown, each key an answer
}

/// The first keys typed of an Org key sequence
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OrgPrefix {
    #[default]
    None,
    CtrlC,
    CtrlCCtrlX,
    Sparse,
    Priority,
}

/// EmacsPromptFunc: answer of EditorTab::emacs_prompt(): text typed (None: no
/// answer), data given to EditorTab::emacs_prompt()
pub type EmacsPromptFunc = Option<std::rc::Rc<dyn Fn(&Tab, Option<&str>, Option<&str>)>>;

pub use crate::vim::vim_engine::VimEngine;

/// One step of the incremental search, for DEL (emacs_is_steps)
pub struct EmacsIsearchStep {
    pub base: i32,
    pub query: String,
    pub ms: i32,
    pub me: i32,
    pub has: bool,
    pub failing: bool,
    pub wrapped: bool,
    pub forward: bool,
}

/// EditorModeState: mode-specific data for one EditorTab, owned by the tab
/// (editor_modes_init_tab() boxes it, EditorTab::free_modes() drops it)
#[derive(Default)]
pub struct EditorModeState {
    pub tab: std::rc::Weak<EditorTab>,
    pub app: Option<App>,

    pub tags_initialized: bool,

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
    pub np_chord_k: bool,
    pub np_ms: i32,
    pub np_me: i32,
    pub np_origin: i32,
    pub np_setting: bool,
    pub np_replacing: bool,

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
    pub emacs_mark_active: bool,
    pub emacs_mark: Option<gtk4::TextMark>,
    pub emacs_last_search: Option<String>,
    pub emacs_last_regexp: Option<String>, // of C-M-s
    pub emacs_is_regexp: bool,
    pub emacs_is_base: i32, // where an expression is looked for from, typed further
    pub emacs_qr_find: Option<String>,
    pub emacs_is_steps: Option<Vec<EmacsIsearchStep>>,
    pub emacs_is_origin: i32,
    pub emacs_is_ms: i32,
    pub emacs_is_me: i32,
    pub emacs_is_has: bool,
    pub emacs_is_failing: bool,
    pub emacs_is_wrapped: bool,
    pub emacs_is_forward: bool,
    pub emacs_is_setting: bool,
    pub emacs_block_on: bool,
    pub emacs_block_eol: Option<gtk4::Widget>,
    pub emacs_block_view: Option<gtk4::glib::WeakRef<gtk4::Widget>>, // forgotten when the view goes
    pub emacs_block_tick: u32,
    pub emacs_block_frames: i32,
    pub emacs_prompt_cb: EmacsPromptFunc,
    pub emacs_prompt_data: Option<String>,
    pub emacs_completions: Option<Vec<String>>,
    pub emacs_complete_word: bool,
    pub emacs_universal_arg: bool,
    pub emacs_last_set_mark: bool,
    pub emacs_recenter_step: i32,
    pub emacs_auto_revert: bool,

    // --- Org-mode (editor_org.c) ---
    pub org_prefix: OrgPrefix,
    pub org_revealing: bool,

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
    pub vim_cl_setting: bool,
    pub vim_cl_ctrl_r: bool,
    pub vim_echo_sticky: bool,
    pub vim_ctrl_w: bool,
    pub vim_hist_prefix: Option<String>,
    pub vim_wild_label: Option<gtk4::Label>,
    pub vim_wild: Option<Vec<Vec<u8>>>,
    pub vim_wild_orig: Option<Vec<u8>>,
    pub vim_wild_at: usize,
    pub vim_wild_index: i32,
    pub vim_wild_first: i32,
    pub vim_cursor_placed: bool,
    pub diag_shown: bool,
}

/// The mode state of a tab, shared by its Ext slot and whoever uses it
pub type ModeState = Rc<RefCell<EditorModeState>>;

impl EditorTab {
    /// A new mode state of tab in app (EditorTab::mode_state_put() gives it to the tab)
    pub fn mode_state_new(self: &Rc<Self>, app: App) -> ModeState {
        let tab = Rc::downgrade(self);
        Rc::new(RefCell::new(EditorModeState { tab, app: Some(app), ..Default::default() }))
    }
}

/// The mode state of a tab, in its Ext (editor_modes_init_tab() to
/// EditorTab::free_modes())
#[derive(Default)]
struct ModeSlot(RefCell<Option<ModeState>>);

impl EditorTab {
    /// The mode state of tab, shared (None: no state). To read or change it,
    /// use EditorTab::with_mode_state()
    pub fn mode_state(self: &Rc<Self>) -> Option<ModeState> {
        let slot = self.ext.get::<ModeSlot>();
        slot.and_then(|s| s.0.borrow().clone())
    }

    /// Make st the mode state of tab (the one it replaces is dropped)
    pub fn mode_state_put(&self, st: ModeState) {
        let old = self.ext.get_or_init::<ModeSlot>().0.replace(Some(st));
        drop(old); // with no borrow of the slot held
    }

    /// Take the mode state from tab (None: none)
    pub fn mode_state_take(&self) -> Option<ModeState> {
        self.ext.take::<ModeSlot>().and_then(|s| s.0.take())
    }

    /// f with the mode state of tab (None for NULL or no state). f calls
    /// nothing that may reach the state again (no widget call, no signal): a
    /// call made while f runs finds no state
    pub fn with_mode_state<T>(self: &Rc<Self>, f: impl FnOnce(&mut EditorModeState) -> T) -> Option<T> {
        let state = self.mode_state()?;
        let mut st = state.try_borrow_mut().ok()?;
        Some(f(&mut st))
    }

    /// The Vim engine of a tab in Vim mode
    pub fn vim(self: &Rc<Self>) -> Option<std::rc::Rc<VimEngine>> {
        if self.mode.get() != EditorMode::Vim {
            return None;
        }
        self.with_mode_state(|s| s.vim.clone()).flatten()
    }
}

// ---- Helpers of the Rust editor modules ----

thread_local! {
    /// The handlers (closures) of each tab on its buffer and other objects,
    /// disconnected when the tab is released (EditorTab::release_view())
    static TAB_HANDLERS: std::cell::RefCell<Vec<(std::rc::Weak<EditorTab>, gtk4::glib::WeakRef<gtk4::glib::Object>, gtk4::glib::SignalHandlerId)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Keep a handler of tab on object, disconnected when the tab is released
pub fn tab_keep_handler<O: gtk4::prelude::IsA<gtk4::glib::Object>>(
    tab: &Tab,
    object: &O,
    id: gtk4::glib::SignalHandlerId,
) {
    let weak = gtk4::prelude::ObjectExt::downgrade(object.upcast_ref::<gtk4::glib::Object>());
    TAB_HANDLERS.with_borrow_mut(|v| v.push((Rc::downgrade(tab), weak, id)));
}

impl EditorTab {
    /// Disconnect the handlers tab_keep_handler() kept for tab
    pub fn release_handlers(self: &Rc<Self>) {
        let mine: Vec<_> = TAB_HANDLERS.with_borrow_mut(|v| {
            let (mine, rest) =
                std::mem::take(v).into_iter().partition(|(t, ..)| std::ptr::eq(t.as_ptr(), Rc::as_ptr(self)));
            *v = rest;
            mine
        });
        for (_, weak, id) in mine {
            if let Some(o) = weak.upgrade() {
                gtk4::prelude::ObjectExt::disconnect(&o, id);
            }
        }
    }
}
