//! The constants of the editor headers (src/editor/editor.h,
//! src/editor/editor_modes.h, src/core/app_types.h) the Rust editor
//! modules share.

use std::ffi::c_int;

/// EDIT_MAX_BYTES: editing size cap
pub const EDIT_MAX_BYTES: c_int = 2 * 1024 * 1024;

/// EditorMode
pub const EDITOR_MODE_NOTEPAD: c_int = 0;
pub const EDITOR_MODE_VIM: c_int = 1;
pub const EDITOR_MODE_EMACS: c_int = 2;
pub const EDITOR_MODE_ORGMODE: c_int = 3;

/// EditorMoveDirection
pub type EditorMoveDirection = c_int;
pub const EDITOR_MOVE_RIGHT: EditorMoveDirection = 0;
pub const EDITOR_MOVE_LEFT: EditorMoveDirection = 1;
pub const EDITOR_MOVE_UP: EditorMoveDirection = 2;
pub const EDITOR_MOVE_DOWN: EditorMoveDirection = 3;

/// The actions of the tab menu
pub const TAB_ACTION_MOVE_RIGHT: c_int = 0;
pub const TAB_ACTION_MOVE_LEFT: c_int = 1;
pub const TAB_ACTION_MOVE_UP: c_int = 2;
pub const TAB_ACTION_MOVE_DOWN: c_int = 3;
pub const TAB_ACTION_CLOSE: c_int = 4;
pub const TAB_ACTION_MODE_NOTEPAD: c_int = 5;
pub const TAB_ACTION_MODE_EMACS: c_int = 6;
pub const TAB_ACTION_MODE_VIM: c_int = 7;
pub const TAB_ACTION_LINE_NUMBERS: c_int = 8;
pub const TAB_ACTION_WRAP: c_int = 9;
pub const TAB_ACTION_TAGBAR: c_int = 10;
pub const TAB_ACTION_MINIMAP: c_int = 11;
pub const TAB_ACTION_SPLIT_RIGHT: c_int = 12;
pub const TAB_ACTION_SPLIT_DOWN: c_int = 13;
pub const TAB_ACTION_COPY_NAME: c_int = 14;
pub const TAB_ACTION_COPY_RELATIVE: c_int = 15;
pub const TAB_ACTION_COPY_PATH: c_int = 16;
pub const TAB_ACTION_PREVIEW_UPDATES: c_int = 17;
pub const TAB_ACTION_RELOAD: c_int = 18;
pub const TAB_ACTION_COMPARE_SAVED: c_int = 19;
pub const TAB_ACTION_COMPARE_HEAD: c_int = 20;
pub const TAB_ACTION_COMPARE_SELECT: c_int = 21;
pub const TAB_ACTION_COMPARE_WITH: c_int = 22;
pub const TAB_ACTION_PAGE_EXTRA: c_int = 23;

/// Case conversion modes (editor_modes.h)
pub const CASE_LOWER: c_int = 0;
pub const CASE_UPPER: c_int = 1;
pub const CASE_TOGGLE: c_int = 2;
pub const CASE_CAPITALIZE: c_int = 3;
