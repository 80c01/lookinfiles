//! The C modules not ported yet that ported modules call, through their
//! header (a module ported later replaces its bindings here with a `use`)

/// src/preview/preview_doc.h: ported (preview/preview_doc.rs); these
/// bindings call its functions by name
pub mod preview_doc {
    use std::ffi::{c_char, c_int, c_uint, c_void};

    /// PreviewDoc (opaque)
    pub type PreviewDoc = c_void;
    /// PREVIEW_FOLD_MARK_OPEN, PREVIEW_FOLD_MARK_CLOSED
    pub const FOLD_MARK_OPEN: &str = "\u{25be}";
    pub const FOLD_MARK_CLOSED: &str = "\u{25b8}";
    /// PREVIEW_FOLD_AUTO, PREVIEW_FOLD_OPEN
    pub const FOLD_AUTO: c_int = 0;
    pub const FOLD_OPEN: c_int = c_int::MAX;

    /// The first fields of PreviewDoc
    #[repr(C)]
    struct PreviewDocHead {
        format: c_int,
        text: *mut c_void,
        n_chars: c_int,
        spans: *mut c_void,
        images: *mut c_void,
        monospace: crate::glib::Gboolean,
        wrap: crate::glib::Gboolean,
    }

    /// doc->monospace and doc->wrap
    ///
    /// # Safety
    /// `doc` is a PreviewDoc.
    pub unsafe fn set_layout(doc: *mut PreviewDoc, monospace: bool, wrap: bool) {
        let head = doc as *mut PreviewDocHead;
        (*head).monospace = monospace as crate::glib::Gboolean;
        (*head).wrap = wrap as crate::glib::Gboolean;
    }

    /// PreviewSpan
    #[repr(C)]
    pub struct PreviewSpan {
        pub start: c_int,
        pub end: c_int,
        pub style: c_int,
        pub arg: *mut c_char,
    }

    /// doc->text
    ///
    /// # Safety
    /// `doc` is a PreviewDoc, not changed while the result is used.
    pub unsafe fn text<'a>(doc: *mut PreviewDoc) -> &'a [u8] {
        let t = (*(doc as *mut PreviewDocHead)).text as *const crate::glib::GString;
        if (*t).len == 0 {
            &[]
        } else {
            std::slice::from_raw_parts((*t).str.cast(), (*t).len)
        }
    }

    /// doc->spans
    ///
    /// # Safety
    /// `doc` is a PreviewDoc, not changed while the result is used.
    pub unsafe fn spans<'a>(doc: *mut PreviewDoc) -> &'a [PreviewSpan] {
        crate::glib::array_items((*(doc as *mut PreviewDocHead)).spans as *const crate::glib::GArray)
    }

    /// doc->monospace only (wrap kept)
    ///
    /// # Safety
    /// `doc` is a PreviewDoc.
    pub unsafe fn set_monospace(doc: *mut PreviewDoc) {
        (*(doc as *mut PreviewDocHead)).monospace = 1;
    }

    /// PreviewTable (opaque)
    pub type PreviewTable = c_void;

    /// PreviewFold
    #[repr(C)]
    pub struct PreviewFold {
        pub level: c_int,
        pub toggled: *mut crate::glib::GHashTable,
    }

    // PreviewStyle
    pub const STYLE_PLAIN: c_int = 0;
    pub const STYLE_TITLE: c_int = 1;
    pub const STYLE_DIM: c_int = 2;
    pub const STYLE_SECTION: c_int = 3;
    pub const STYLE_BOLD: c_int = 4;
    pub const STYLE_ITALIC: c_int = 5;
    pub const STYLE_INDENT: c_int = 30;
    pub const STYLE_INDENT2: c_int = 31;
    pub const STYLE_INDENT3: c_int = 32;
    pub const STYLE_KEY: c_int = 11;
    pub const STYLE_COMMENT: c_int = 15;
    pub const STYLE_ADDED: c_int = 16;
    pub const STYLE_REMOVED: c_int = 17;
    pub const STYLE_HUNK: c_int = 18;
    pub const STYLE_FILE: c_int = 19;
    pub const STYLE_ERROR: c_int = 20;
    pub const STYLE_WARNING: c_int = 21;
    pub const STYLE_INFO: c_int = 22;
    pub const STYLE_SUCCESS: c_int = 23;
    pub const STYLE_OUTLINE1: c_int = 42;

    extern "C" {
        pub fn preview_doc_offset(doc: *mut PreviewDoc) -> c_int;
        pub fn preview_doc_append_len(doc: *mut PreviewDoc, text: *const c_char, len: isize);
        pub fn preview_doc_add_span(doc: *mut PreviewDoc, start: c_int, end: c_int, style: c_int);
        pub fn preview_cell_is_number(cell: *const c_char) -> crate::glib::Gboolean;
        pub fn preview_doc_new() -> *mut PreviewDoc;
        pub fn preview_doc_free(doc: *mut PreviewDoc);
        pub fn preview_doc_title(doc: *mut PreviewDoc, title: *const c_char, subtitle: *const c_char);
        pub fn preview_doc_field(doc: *mut PreviewDoc, label: *const c_char, value: *const c_char);
        pub fn preview_doc_note(doc: *mut PreviewDoc, text: *const c_char);
        pub fn preview_doc_add_table(doc: *mut PreviewDoc, table: *const PreviewTable);
        pub fn preview_table_new(n_cols: c_uint) -> *mut PreviewTable;
        pub fn preview_table_free(table: *mut PreviewTable);
        pub fn preview_table_set_header(table: *mut PreviewTable, cells: *const *const c_char);
        pub fn preview_table_add_row(table: *mut PreviewTable, cells: *const *const c_char, n_cells: c_uint);
        pub fn preview_doc_section(doc: *mut PreviewDoc, title: *const c_char);
        pub fn preview_table_set_right_aligned(table: *mut PreviewTable, col: c_uint);
        pub fn preview_table_set_max_cell_width(table: *mut PreviewTable, width: c_uint);
        pub fn preview_doc_add_fold(doc: *mut PreviewDoc, start: c_int, end: c_int, id: *const c_char, folded: crate::glib::Gboolean);
        pub fn preview_doc_add_path(doc: *mut PreviewDoc, start: c_int, path: *const c_char);
        pub fn preview_doc_append(doc: *mut PreviewDoc, style: c_int, text: *const c_char);
        pub fn preview_text_width(text: *const c_char) -> c_uint;
        pub fn preview_fold_is_folded(fold: *const PreviewFold, id: *const c_char, depth: c_int, level: c_int) -> crate::glib::Gboolean;
    }

    /// Appends bytes (valid UTF-8 or not: the document checks)
    ///
    /// # Safety
    /// `doc` is a PreviewDoc.
    pub unsafe fn append(doc: *mut PreviewDoc, text: &[u8]) {
        preview_doc_append_len(doc, text.as_ptr().cast(), text.len() as isize);
    }
}

/// src/core/vfs.h and src/core/vfs_watch.h
pub mod vfs {
    use crate::glib::Gboolean;
    use std::ffi::{c_char, c_void};

    extern "C" {
        pub fn vfs_is_remote(path: *const c_char) -> Gboolean;
        pub fn vfs_write(path: *const c_char, contents: *mut c_void, mode: u32, error: *mut *mut c_void) -> Gboolean;
        pub fn vfs_watch_stamp(path: *const c_char, exists: *mut Gboolean, size: *mut i64, mtime: *mut i64) -> Gboolean;
    }
}

/// src/tasks/task_def.h
pub mod task_def {
    use crate::glib::Gboolean;
    use std::ffi::c_char;

    /// TaskDef
    #[repr(C)]
    pub struct TaskDef {
        pub label: *mut c_char,
        pub detail: *mut c_char,
        pub argv: *mut *mut c_char,
        pub dir: *mut c_char,
        pub env: *mut *mut c_char,
        pub matcher: *mut c_char,
        pub shell: Gboolean,
        pub tex_root: *mut c_char,
    }

    extern "C" {
        pub fn task_def_new(label: *const c_char, argv: *const *const c_char, dir: *const c_char) -> *mut TaskDef;
        pub fn task_def_free(def: *mut TaskDef);
    }
}

/// src/code/code_symbol.h
pub mod code_symbol {
    use std::ffi::c_int;

    // CodeLang
    pub const LANG_C: c_int = 1;
    pub const LANG_CPP: c_int = 2;
    pub const LANG_JAVA: c_int = 3;
    pub const LANG_CSHARP: c_int = 4;
    pub const LANG_PYTHON: c_int = 5;
    pub const LANG_SHELL: c_int = 6;
    pub const LANG_JS: c_int = 7;
    pub const LANG_GO: c_int = 8;
    pub const LANG_RUST: c_int = 9;
    pub const LANG_LUA: c_int = 10;
    pub const LANG_RUBY: c_int = 11;
    pub const LANG_OBJC: c_int = 13;
    pub const LANG_PHP: c_int = 14;
    pub const LANG_PERL: c_int = 15;
    pub const LANG_KOTLIN: c_int = 16;
    pub const LANG_SWIFT: c_int = 17;
    pub const LANG_SCALA: c_int = 18;
    pub const LANG_DART: c_int = 19;
    pub const LANG_HASKELL: c_int = 20;
    pub const LANG_ELIXIR: c_int = 21;
    pub const LANG_ERLANG: c_int = 22;
    pub const LANG_LATEX: c_int = 26;

    extern "C" {
        pub fn code_lang_family(lang: c_int) -> c_int;
    }
}

/// src/workspace/layout_store.h (Rust)
pub mod layout_store {
    pub use crate::workspace::layout_store::{saved_layout_free, saved_layout_read, saved_layout_write, SavedLayout};
}

/// src/core/sysstat.h (Rust)
pub mod sysstat {
    pub use crate::core::sysstat::{
        sysstat_parse_cpu, sysstat_parse_diskstats, sysstat_parse_loadavg, sysstat_parse_meminfo, sysstat_parse_mounts,
        sysstat_parse_netdev, sysstat_parse_pid_stat, sysstat_proc_free, sysstat_sample_free, KeepFn, SysCpuTimes,
        SysMemInfo, SysMount, SysProc, SysSample, MOUNTS, PROCS,
    };
}

/// src/formats/json_view.h: reading JSON values
pub mod json_value {
    use std::ffi::{c_char, c_int, c_uint, c_void};

    /// JsonValue (opaque)
    pub type JsonValue = c_void;
    pub const OBJECT: c_int = 0;
    pub const ARRAY: c_int = 1;
    pub const STRING: c_int = 2;
    pub const NUMBER: c_int = 3;
    pub const KEYWORD: c_int = 4;

    extern "C" {
        pub fn json_value_parse(text: *const c_char, len: usize, error: *mut *mut c_void) -> *mut JsonValue;
        pub fn json_value_free(value: *mut JsonValue);
        pub fn json_value_get_type(value: *const JsonValue) -> c_int;
        pub fn json_value_get(value: *const JsonValue, key: *const c_char) -> *const JsonValue;
        pub fn json_value_get_length(value: *const JsonValue) -> c_uint;
        pub fn json_value_get_item(value: *const JsonValue, index: c_uint) -> *const JsonValue;
        pub fn json_value_dup_key(member: *const JsonValue) -> *mut c_char;
        pub fn json_value_dup_string(value: *const JsonValue) -> *mut c_char;
        pub fn json_value_dup_text(value: *const JsonValue) -> *mut c_char;
        pub fn json_value_get_number(value: *const JsonValue) -> f64;
    }

    /// The member key of v (NULL when v is NULL or has none)
    ///
    /// # Safety
    /// `v` is NULL or a JsonValue.
    pub unsafe fn member(v: *const JsonValue, key: &std::ffi::CStr) -> *const JsonValue {
        if v.is_null() {
            std::ptr::null()
        } else {
            json_value_get(v, key.as_ptr())
        }
    }

    /// A whole number >= 0 member of v, or -1
    ///
    /// # Safety
    /// `v` is NULL or a JsonValue.
    pub unsafe fn whole_member(v: *const JsonValue, key: &std::ffi::CStr) -> c_int {
        let m = member(v, key);
        if m.is_null() || json_value_get_type(m) != NUMBER {
            return -1;
        }
        let d = json_value_get_number(m);
        if d >= 0.0 && d < c_int::MAX as f64 {
            d as c_int
        } else {
            -1
        }
    }
}

/// src/office/ole_props.h: ported (office/ole_props.rs)
pub mod ole_props {
    pub use crate::office::ole_props::*;
}

/// src/mail/mail_msg.h, mail_view.h and mail_message.h
pub mod mail {
    use super::preview_doc::PreviewDoc;
    /// OleReader of office/ole_reader.rs (opaque here)
    type OleReader = std::ffi::c_void;
    use std::ffi::{c_char, c_void};

    /// MailMessage (opaque)
    pub type MailMessage = c_void;
    /// MAIL_VIEW_MAX_PART
    pub const MAIL_VIEW_MAX_PART: usize = 8 * 1024 * 1024;

    extern "C" {
        pub fn mail_msg_read(ole: *mut OleReader, max_part: usize, error: *mut *mut crate::glib::GErrorHead) -> *mut MailMessage;
        pub fn mail_message_free(msg: *mut MailMessage);
        pub fn mail_view_message(msg: *const MailMessage, subtitle: *const c_char) -> *mut PreviewDoc;
    }
}

/// src/office/doc_reader.h, xls_reader.h, ppt_reader.h and slide_render.h
pub mod office_readers {
    use super::preview_doc::PreviewDoc;
    use crate::glib::{GErrorHead as GError, GPtrArray, Gboolean};
    /// OleReader of office/ole_reader.rs (opaque here)
    type OleReader = std::ffi::c_void;
    use crate::office::spreadsheet::Workbook;
    use std::ffi::{c_char, c_double, c_uint};

    /// The first fields of SlideDeck
    #[repr(C)]
    pub struct SlideDeck {
        pub width: c_double,
        pub height: c_double,
        pub font: *mut c_char,
        pub slides: *mut GPtrArray, // Slide*
    }

    extern "C" {
        pub fn doc_reader_preview(ole: *mut OleReader, title: *const c_char, subtitle: *const c_char, max_text: usize, pages: Gboolean, zoom: c_double, encrypted: *mut Gboolean, error: *mut *mut GError) -> *mut PreviewDoc;
        pub fn xls_reader_read(ole: *mut OleReader, max_sheets: c_uint, max_rows: c_uint, encrypted: *mut Gboolean, error: *mut *mut GError) -> *mut Workbook;
        pub fn ppt_reader_read(ole: *mut OleReader, encrypted: *mut Gboolean, error: *mut *mut GError) -> *mut SlideDeck;
        pub fn slide_deck_free(deck: *mut SlideDeck);
        pub fn slide_deck_preview(deck: *const SlideDeck, title: *const c_char, subtitle: *const c_char, max_drawn: c_uint, zoom: c_double) -> *mut PreviewDoc;
    }
}

/// src/preview/preview_state.h
pub mod preview_state {
    use crate::core::app_types::AppData;
    use crate::glib::Gboolean;
    use std::ffi::c_int;

    extern "C" {
        pub fn preview_state_kind(app: *const AppData) -> c_int;
        pub fn preview_state_raw(app: *const AppData) -> Gboolean;
        pub fn preview_state_path(app: *const AppData) -> *const std::ffi::c_char;
        pub fn preview_state_zoom(app: *const AppData) -> f64;
        pub fn preview_state_set_zoom(app: *mut AppData, zoom: f64);
        pub fn preview_state_slides(app: *const AppData) -> Gboolean;
        pub fn preview_state_name(app: *const AppData) -> *const std::ffi::c_char;
        pub fn preview_state_set_file(app: *mut AppData, path: *const std::ffi::c_char, name: *const std::ffi::c_char);
        pub fn preview_state_set_raw(app: *mut AppData, raw: Gboolean);
    }
}

/// src/chrome/help.h (C)
pub mod help {
    use crate::core::app_types::AppData;

    extern "C" {
        pub fn toggle_help_panel(app: *mut AppData);
    }
}

/// src/editor/editor.h, src/editor/editor_modes.h (C)
pub mod editor {
    use crate::core::app_types::{AppData, EditorMode, EditorTab};
    use crate::glib::Gboolean;
    use gtk4::ffi::GtkWidget;
    use std::ffi::{c_char, c_int, c_void};

    pub type EditorPageCloseFunc = unsafe extern "C" fn(child: *mut GtkWidget, data: *mut c_void);

    extern "C" {
        pub fn editor_open_buffer(app: *mut AppData, name: *const c_char, mode: EditorMode) -> *mut EditorTab;
        pub fn editor_open_dedicated(app: *mut AppData, name: *const c_char, full: *const c_char,
                                     keep_focus: *mut GtkWidget) -> *mut EditorTab;
        pub fn editor_set_tab_mode(app: *mut AppData, tab: *mut EditorTab, mode: EditorMode);
        pub fn editor_modes_update_status(tab: *mut EditorTab);
        pub fn editor_modes_init_tab(app: *mut AppData, tab: *mut EditorTab);
        pub fn editor_modes_handle_key(app: *mut AppData, tab: *mut EditorTab, keyval: std::ffi::c_uint,
                                       keycode: std::ffi::c_uint, state: std::ffi::c_uint) -> Gboolean;
        pub fn editor_mode_message(tab: *mut EditorTab, msg: *const c_char);
        pub fn editor_open_file(app: *mut AppData, name: *const c_char, full: *const c_char);
        pub fn editor_current_tab(app: *mut AppData) -> *mut crate::core::app_types::EditorTab;
        pub fn editor_find_tab(app: *mut AppData, path: *const c_char) -> *mut EditorTab;
        pub fn editor_open_at(app: *mut AppData, path: *const c_char, line: c_int, index: c_int) -> *mut EditorTab;
        pub fn editor_tab_label_update(tab: *mut EditorTab);
        pub fn editor_apply_language(buffer: *mut gtk4::ffi::GtkTextBuffer, name: *const c_char);
        pub fn editor_save_current(app: *mut AppData) -> Gboolean;
        pub fn editor_remove_page(app: *mut AppData, child: *mut GtkWidget);
        pub fn editor_add_page(app: *mut AppData, child: *mut GtkWidget, label: *mut GtkWidget);
        pub fn editor_add_page_like_file(app: *mut AppData, child: *mut GtkWidget, label: *mut GtkWidget);
        pub fn editor_add_page_to(app: *mut AppData, nb: *mut gtk4::ffi::GtkNotebook, child: *mut GtkWidget,
                                  label: *mut GtkWidget);
        pub fn editor_page_set_movable(page: *mut GtkWidget);
        pub fn editor_page_set_layout_key(page: *mut GtkWidget, key: *const c_char);
        pub fn editor_close_tab(app: *mut AppData, tab: *mut EditorTab);
        pub fn editor_move_tab_direction(app: *mut AppData, tab: *mut EditorTab,
                                         dir: crate::editor::editor_defs::EditorMoveDirection);
        pub fn editor_split_tab(app: *mut AppData, tab: *mut EditorTab, dir: crate::editor::editor_defs::EditorMoveDirection);
        pub fn editor_move_page_direction(app: *mut AppData, child: *mut GtkWidget,
                                          dir: crate::editor::editor_defs::EditorMoveDirection) -> Gboolean;
        pub fn editor_toggle_line_numbers(app: *mut AppData, tab: *mut EditorTab);
        pub fn editor_tab_updates_preview(tab: *const EditorTab) -> Gboolean;
        pub fn editor_preview_paused(app: *mut AppData, path: *const c_char) -> Gboolean;
        pub fn editor_set_preview_paused(app: *mut AppData, tab: *mut EditorTab, paused: Gboolean);
        pub fn editor_tab_notebook(app: *mut AppData, tab: *mut EditorTab) -> *mut gtk4::ffi::GtkNotebook;
        pub fn editor_neighbor_notebook(app: *mut AppData, cur_nb: *mut gtk4::ffi::GtkNotebook,
                                        dir: crate::editor::editor_defs::EditorMoveDirection) -> *mut GtkWidget;
        pub fn editor_notebook_of_page(child: *mut GtkWidget) -> *mut gtk4::ffi::GtkNotebook;
        pub fn editor_open_text_file(app: *mut AppData, name: *const c_char, full: *const c_char);
        pub fn editor_page_set_file(page: *mut gtk4::ffi::GtkWidget, path: *const c_char);
        pub fn editor_open_contents(app: *mut AppData, name: *const c_char, full: *const c_char, contents: *mut c_char,
                                    len: usize);
        pub fn editor_center_cursor(tab: *mut EditorTab);
        pub fn editor_get_all_notebooks(app: *mut AppData) -> *mut gtk4::glib::ffi::GPtrArray;
        pub fn editor_add_view(app: *mut AppData, tab: *mut EditorTab, nb: *mut gtk4::ffi::GtkNotebook) -> *mut EditorTab;
        pub fn editor_notebook_new(app: *mut AppData) -> *mut GtkWidget;
        pub fn editor_notebook_split(app: *mut AppData, nb: *mut gtk4::ffi::GtkNotebook, vertical: Gboolean)
                                     -> *mut GtkWidget;
        pub fn editor_move_tab_to(app: *mut AppData, tab: *mut EditorTab, new_nb: *mut gtk4::ffi::GtkNotebook,
                                  target_pos: c_int, focus: Gboolean);
        pub fn editor_remove_empty_notebooks(app: *mut AppData);
        pub fn editor_page_file(page: *mut GtkWidget) -> *const c_char;
        pub fn editor_move_page_to(app: *mut AppData, child: *mut GtkWidget, to: *mut gtk4::ffi::GtkNotebook,
                                   index: c_int);
    }
}

/// src/editor/editor_modes.h (C)
pub mod editor_modes {
    use crate::core::app_types::EditorTab;
    use crate::glib::Gboolean;

    extern "C" {
        pub fn editor_mode_toggle_wrap(tab: *mut EditorTab) -> Gboolean;
        pub fn editor_mode_get_wrap(tab: *mut EditorTab) -> Gboolean;
        pub fn editor_save_tab_as(app: *mut crate::core::app_types::AppData, tab: *mut EditorTab,
                                  new_path: *const std::ffi::c_char) -> Gboolean;
        pub fn editor_mode_align_text(tab: *mut EditorTab, just: gtk4::ffi::GtkJustification,
                                      target_width: std::ffi::c_int);
        pub fn editor_mode_goto_line(tab: *mut EditorTab, line: std::ffi::c_int);
        pub fn editor_bar_label_shrinkable(label: *mut gtk4::ffi::GtkWidget, mode: gtk4::pango::ffi::PangoEllipsizeMode);
    }
}

/// src/editor/editor_emacs.c (C, editor_modes_private.h)
pub mod editor_emacs {
    use crate::core::app_types::EditorTab;
    use crate::editor::editor_modes_private::EmacsPromptFunc;
    use crate::glib::Gboolean;
    use gtk4::glib::ffi::GPtrArray;
    use std::ffi::c_char;

    extern "C" {
        pub fn emacs_prompt(tab: *mut EditorTab, prompt: *const c_char, initial: *const c_char, cb: EmacsPromptFunc,
                            data: *mut c_char);
        pub fn emacs_prompt_set_completions(tab: *mut EditorTab, candidates: *mut GPtrArray, last_word: Gboolean);
        pub fn emacs_echo(tab: *mut EditorTab, msg: *const c_char);
    }
}

/// src/editor/editor_vim.c (C, editor_modes_private.h)
pub mod editor_vim {
    use crate::core::app_types::EditorTab;
    use crate::glib::Gboolean;

    extern "C" {
        pub fn vim_is_inserting(tab: *mut EditorTab) -> Gboolean;
        pub fn vim_echo(tab: *mut EditorTab, msg: *const std::ffi::c_char);
    }
}

/// src/search/deep_search_tab.h (C)
pub mod deep_search_tab {
    use crate::core::app_types::AppData;
    use crate::glib::Gboolean;
    use crate::search::deep_search_store::SavedDeepSearch;

    extern "C" {
        pub fn deep_search_tab_run_saved(app: *mut AppData, saved: *const SavedDeepSearch);
        pub fn deep_search_tab_show(app: *mut AppData, path: *const std::ffi::c_char);
        pub fn deep_search_tab_read_saved(app: *mut AppData, out: *mut SavedDeepSearch) -> Gboolean;
    }
}

/// src/search/deep_search_list.h (C)
pub mod deep_search_list {
    use gtk4::ffi::GtkWidget;
    use std::ffi::c_uint;

    extern "C" {
        pub fn deep_search_list_view(list: *mut GtkWidget) -> *mut GtkWidget;
        pub fn deep_search_list_preview_selected(list: *mut GtkWidget);
        pub fn deep_search_list_count(list: *mut GtkWidget) -> c_uint;
    }
}

/// src/terminal/terminal.h (C)
pub mod terminal {
    use crate::core::app_types::{AppData, VirtualLayout};
    use crate::glib::Gboolean;
    use gtk4::ffi::{GtkNotebook, GtkWidget};
    use std::ffi::{c_char, c_uint};

    extern "C" {
        pub fn terminal_open(app: *mut AppData, new_row: Gboolean, cwd: *const c_char);
        pub fn terminal_open_command(app: *mut AppData, argv: *const *const c_char, cwd: *const c_char);
        pub fn terminal_open_remote(app: *mut AppData, machine_id: *const c_char);
        pub fn terminal_workspace_preview_tab_count(ws: *const VirtualLayout) -> c_uint;
        pub fn terminal_add_tab(app: *mut AppData, nb: *mut GtkNotebook) -> *mut GtkWidget;
    }
}

/// src/media/audio.h, src/media/video.h, src/media/video_tab.h (C)
pub mod media {
    use crate::core::app_types::AppData;
    use std::ffi::c_char;

    extern "C" {
        pub fn audio_preview_stop(app: *mut AppData);
        pub fn video_preview_stop(app: *mut AppData);
        pub fn video_tab_open(app: *mut AppData, name: *const c_char, path: *const c_char);
        pub fn video_preview_toggle_play(app: *mut AppData);
        pub fn video_preview_seek_key(app: *mut AppData, keyval: std::ffi::c_uint, state: std::ffi::c_uint)
                                      -> crate::glib::Gboolean;
        pub fn audio_preview_toggle_play(app: *mut AppData);
    }
}

/// src/media/media_player.h (C)
pub mod media_player {
    use gtk4::ffi::GtkMediaStream;
    use std::ffi::{c_char, c_int, c_void};

    /// MediaTrackKind
    pub const MEDIA_TRACK_AUDIO: c_int = 0;
    pub const MEDIA_TRACK_SUBTITLE: c_int = 1;

    extern "C" {
        pub fn media_player_track_labels(stream: *mut GtkMediaStream, kind: c_int) -> *mut *mut c_char;
        pub fn media_player_get_track(stream: *mut GtkMediaStream, kind: c_int) -> c_int;
        pub fn media_player_set_track(stream: *mut GtkMediaStream, kind: c_int, index: c_int);
        pub fn media_player_connect_tracks_changed(stream: *mut GtkMediaStream, callback: Option<unsafe extern "C" fn()>,
                                                   object: *mut c_void);
    }
}

/// What task_run calls in C: src/editor/editor.h, src/editor/editor_modes.h,
/// src/editor/editor_watch.h, src/latex/latex_build.h
pub mod task_run {
    use crate::core::app_types::{AppData, EditorTab};
    use gtk4::glib::ffi::GError;
    use std::ffi::{c_char, c_int, c_void};

    pub const TASK_RUN_NO_TASK: c_int = 0;
    pub const TASK_RUN_OK: c_int = 1;
    pub const TASK_RUN_FAILED: c_int = 2;
    pub type TaskRunDoneFunc = unsafe extern "C" fn(app: *mut AppData, result: c_int, data: *mut c_void);

    extern "C" {
        pub fn editor_tab_write(tab: *mut EditorTab, path: *const c_char, error: *mut *mut GError) -> c_int;
        pub fn editor_tab_label_update(tab: *mut EditorTab);
        pub fn latex_build_show_built(app: *mut AppData, pdf: *const c_char);
        pub fn task_run_build_then(app: *mut AppData, done: Option<TaskRunDoneFunc>, data: *mut c_void);
    }
}

/// src/canvas/canvas_view.h (C)
pub mod canvas_view {
    use crate::core::app_types::AppData;
    use crate::glib::Gboolean;
    use gtk4::ffi::GtkWidget;
    use std::ffi::c_char;

    extern "C" {
        pub fn canvas_view_ensure_css();
        pub fn canvas_view_open(app: *mut AppData, dir: *const c_char, title: *const c_char) -> *mut GtkWidget;
        pub fn canvas_view_page_dir(page: *mut GtkWidget) -> *const c_char;
        pub fn canvas_view_save(app: *mut AppData);
        pub fn canvas_view_close_path(app: *mut AppData, path: *const c_char) -> Gboolean;
        pub fn canvas_view_path_moved(app: *mut AppData, old_path: *const c_char, new_path: *const c_char,
                                      title: *const c_char);
    }
}

/// src/preview/viewer.h (C)
pub mod viewer {
    use crate::core::app_types::AppData;
    use std::ffi::c_char;

    extern "C" {
        pub fn load_file_content(app: *mut AppData, name: *const c_char, full: *const c_char);
    }
}

/// src/media/jpeg_decode.h (C)
pub mod jpeg_decode {
    use gtk4::gdk_pixbuf::ffi::GdkPixbuf;
    use gtk4::gio::ffi::GCancellable;
    use std::ffi::{c_char, c_int};

    extern "C" {
        pub fn jpeg_decode_file(path: *const c_char, width: c_int, height: c_int, cancellable: *mut GCancellable)
                                -> *mut GdkPixbuf;
    }
}

/// src/search/search.h (C)
pub mod search {
    use crate::core::app_types::AppData;

    extern "C" {
        pub fn search_forget_viewer_match(app: *mut AppData);
        pub fn search_clear_explorer(app: *mut AppData);
        pub fn show_search(app: *mut AppData, from_viewer: crate::glib::Gboolean, backward: crate::glib::Gboolean);
        pub fn do_search(app: *mut AppData, direction: std::ffi::c_int);
    }
}

/// src/preview/preview_doc_view.h (C)
pub mod preview_doc_view {
    use gtk4::ffi::GtkTextView;
    use std::ffi::c_char;

    extern "C" {
        pub fn preview_doc_keep_top(view: *mut GtkTextView, path: *const c_char);
    }
}

/// src/code/code_intel.h (C)
pub mod code_intel {
    use crate::capi::json_value::JsonValue;
    use crate::core::app_types::{AppData, EditorTab};
    use crate::glib::Gboolean;
    use gtk4::glib::ffi::{GDestroyNotify, GPtrArray};
    use std::ffi::{c_char, c_int, c_uint, c_void};

    /// CodeIntelWhen
    pub const CODE_INTEL_START: c_int = 0;
    pub const CODE_INTEL_RUNNING: c_int = 1;
    pub const CODE_INTEL_READY: c_int = 2;
    /// CodeIntelFeature
    pub const CODE_INTEL_FORMAT: c_int = 0;
    pub const CODE_INTEL_FORMAT_RANGE: c_int = 1;
    pub const CODE_INTEL_CODE_ACTIONS: c_int = 2;

    pub type CodeIntelLocationsFunc =
        Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab, locations: *mut GPtrArray, data: *mut c_void)>;
    pub type CodeIntelTextFunc =
        Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab, markdown: *const c_char, data: *mut c_void)>;
    pub type CodeIntelSignatureFunc =
        Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab, sig: *const c_void, data: *mut c_void)>;
    pub type CodeIntelSymbolsFunc =
        Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab, symbols: *mut GPtrArray, data: *mut c_void)>;
    pub type CodeIntelCompletionFunc =
        Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab, list: *const c_void, data: *mut c_void)>;
    pub type CodeIntelPrepareRenameFunc =
        Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab, ok: Gboolean, placeholder: *const c_char,
                                    start_line: c_int, start_col: c_int, end_line: c_int, end_col: c_int,
                                    data: *mut c_void)>;
    pub type CodeIntelWorkspaceEditFunc =
        Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab, edit: *mut c_void, data: *mut c_void)>;
    pub type CodeIntelEditsFunc = Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab, answered: Gboolean,
                                                              edits: *const GPtrArray, utf8: Gboolean, data: *mut c_void)>;
    pub type CodeIntelActionsFunc = Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab,
                                                                actions: *mut GPtrArray, utf8: Gboolean, data: *mut c_void)>;
    pub type CodeIntelActionFunc = Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab,
                                                               action: *const c_void, utf8: Gboolean, data: *mut c_void)>;
    pub type CodeIntelParamsFunc = Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab, path: *const c_char,
                                                               utf8: Gboolean, data: *mut c_void) -> *mut c_char>;
    pub type CodeIntelResultFunc = Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab,
                                                               result: *const JsonValue, utf8: Gboolean, data: *mut c_void)>;

    extern "C" {
        pub fn code_intel_definition(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                     declaration: Gboolean, func: CodeIntelLocationsFunc, data: *mut c_void) -> Gboolean;
        pub fn code_intel_references(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                     func: CodeIntelLocationsFunc, data: *mut c_void) -> Gboolean;
        pub fn code_intel_hover(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int, func: CodeIntelTextFunc,
                                data: *mut c_void) -> Gboolean;
        pub fn code_intel_signature(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                    func: CodeIntelSignatureFunc, data: *mut c_void) -> Gboolean;
        pub fn code_intel_document_symbols(app: *mut AppData, tab: *mut EditorTab, func: CodeIntelSymbolsFunc,
                                           data: *mut c_void) -> Gboolean;
        pub fn code_intel_workspace_symbols(app: *mut AppData, tab: *mut EditorTab, query: *const c_char,
                                            func: CodeIntelSymbolsFunc, data: *mut c_void) -> i64;
        pub fn code_intel_completion(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                     trigger_char: *const c_char, func: CodeIntelCompletionFunc, data: *mut c_void) -> i64;
        pub fn code_intel_cancel(app: *mut AppData, tab: *mut EditorTab, req_id: i64);
        pub fn code_intel_supports_rename(app: *mut AppData, tab: *mut EditorTab) -> Gboolean;
        pub fn code_intel_utf8_positions(app: *mut AppData, tab: *mut EditorTab) -> Gboolean;
        pub fn code_intel_prepare_rename(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                         func: CodeIntelPrepareRenameFunc, data: *mut c_void) -> Gboolean;
        pub fn code_intel_rename(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                 new_name: *const c_char, func: CodeIntelWorkspaceEditFunc, data: *mut c_void) -> Gboolean;
        pub fn code_intel_provides(app: *mut AppData, tab: *mut EditorTab, when: c_int, provider: *const c_char) -> Gboolean;
        pub fn code_intel_request(app: *mut AppData, tab: *mut EditorTab, when: c_int, provider: *const c_char,
                                  method: *const c_char, params: CodeIntelParamsFunc, func: CodeIntelResultFunc,
                                  data: *mut c_void, destroy: GDestroyNotify) -> i64;
        pub fn code_intel_server_column(app: *mut AppData, path: *const c_char, line: c_int, index: c_int, utf8: Gboolean)
                                        -> c_int;
        pub fn code_intel_byte_index(app: *mut AppData, path: *const c_char, line: c_int, column: c_int, utf8: Gboolean)
                                     -> c_int;
        pub fn code_intel_supports(app: *mut AppData, tab: *mut EditorTab, feature: c_int) -> Gboolean;
        pub fn code_intel_format(app: *mut AppData, tab: *mut EditorTab, start_line: c_int, start_index: c_int,
                                 end_line: c_int, end_index: c_int, tab_size: c_int, insert_spaces: Gboolean,
                                 func: CodeIntelEditsFunc, data: *mut c_void) -> Gboolean;
        pub fn code_intel_code_actions(app: *mut AppData, tab: *mut EditorTab, start_line: c_int, start_index: c_int,
                                       end_line: c_int, end_index: c_int, func: CodeIntelActionsFunc, data: *mut c_void)
                                       -> Gboolean;
        pub fn code_intel_resolve_action(app: *mut AppData, tab: *mut EditorTab, action: *const c_void,
                                         func: CodeIntelActionFunc, data: *mut c_void) -> Gboolean;
        pub fn code_intel_execute_command(app: *mut AppData, tab: *mut EditorTab, command: *const c_char,
                                          arguments: *const c_char) -> Gboolean;
        pub fn code_intel_signature_triggers(app: *mut AppData, tab: *mut EditorTab) -> *const c_char;
        pub fn code_intel_completion_triggers(app: *mut AppData, tab: *mut EditorTab) -> *const c_char;
        pub fn code_intel_server_label(app: *mut AppData, tab: *mut EditorTab) -> *mut c_char;
        pub fn code_intel_server_status(app: *mut AppData, tab: *mut EditorTab, errors: *mut c_uint, warnings: *mut c_uint)
                                        -> *mut c_char;
    }
}

/// src/markup/markdown.h (C)
pub mod markdown {
    use crate::glib::Gboolean;
    use gtk4::ffi::{GtkTextBuffer, GtkTextView};
    use std::ffi::c_char;

    extern "C" {
        pub fn ensure_markdown_tags(buffer: *mut GtkTextBuffer);
        pub fn render_markdown_to_buffer(buffer: *mut GtkTextBuffer, view: *mut GtkTextView, markdown_text: *const c_char,
                                         doc_path: *const c_char, is_preview: Gboolean, file_name: *const c_char,
                                         total_size: i64);
    }
}

/// src/canvas/canvas_page_private.h (C: canvas_page.c)
pub mod canvas_page {
    use crate::canvas::canvas_doc::CanvasDoc;
    use crate::canvas::canvas_page_private::{CanvasItem, CanvasPage, CanvasTool};
    use crate::glib::{GPtrArray, Gboolean};
    use gtk4::ffi::GtkWidget;
    use std::ffi::{c_char, c_int, c_uint};

    // (the page holds a CanvasHistory, a Rust struct, by pointer)
    #[allow(improper_ctypes)]
    extern "C" {
        pub fn canvas_page_current_item(p: *mut CanvasPage) -> *mut CanvasItem;
        pub fn canvas_page_selected_doc(p: *mut CanvasPage) -> *mut CanvasDoc;
        pub fn canvas_page_add_copies(p: *mut CanvasPage, doc: *mut CanvasDoc, dx: c_int, dy: c_int,
                                      from_dir: *const c_char)
                                      -> c_uint;
        pub fn canvas_page_remove_selected(p: *mut CanvasPage);
        pub fn canvas_page_new_text_box(p: *mut CanvasPage, x: c_int, y: c_int, text: *const c_char)
                                        -> *mut CanvasItem;
        pub fn canvas_page_new_picture(p: *mut CanvasPage, src: *const c_char, x: c_int, y: c_int, width: c_int,
                                       height: c_int)
                                       -> *mut CanvasItem;
        pub fn canvas_page_deselect(p: *mut CanvasPage);
        pub fn canvas_page_selected(p: *mut CanvasPage) -> *mut GPtrArray;
        pub fn canvas_page_is_selected(p: *mut CanvasPage, it: *mut CanvasItem) -> Gboolean;
        pub fn canvas_page_selected_movable(p: *mut CanvasPage) -> *mut GPtrArray;
        pub fn canvas_page_select_alone(p: *mut CanvasPage, it: *mut CanvasItem);
        pub fn canvas_page_select_toggle(p: *mut CanvasPage, it: *mut CanvasItem);
        pub fn canvas_page_select_box(p: *mut CanvasPage, x: c_int, y: c_int, w: c_int, h: c_int, extend: Gboolean);
        pub fn canvas_page_item_box(it: *mut CanvasItem, x: *mut c_int, y: *mut c_int, w: *mut c_int, h: *mut c_int);
        pub fn canvas_page_state(p: *mut CanvasPage) -> *mut c_char;
        pub fn canvas_page_update_extent(p: *mut CanvasPage);
        pub fn canvas_page_schedule_save(p: *mut CanvasPage);
        pub fn canvas_page_remove_item(it: *mut CanvasItem);
        pub fn canvas_page_new_shape(p: *mut CanvasPage, x: c_int, y: c_int, w: c_int, h: c_int, shape: c_int)
                                     -> *mut CanvasItem;
        pub fn canvas_page_new_table(p: *mut CanvasPage, x: c_int, y: c_int, rows: c_int, cols: c_int)
                                     -> *mut CanvasItem;
        pub fn canvas_page_open_crop(p: *mut CanvasPage, it: *mut CanvasItem);
        pub fn canvas_page_set_tool(p: *mut CanvasPage, tool: CanvasTool);
        pub fn canvas_page_focused_widget(p: *mut CanvasPage) -> *mut GtkWidget;
        pub fn canvas_page_focused_item(p: *mut CanvasPage) -> *mut CanvasItem;
        pub fn canvas_page_focus_next(p: *mut CanvasPage, from: *mut CanvasItem, step: c_int);
        pub fn canvas_page_toggle_lock(p: *mut CanvasPage);
        pub fn canvas_page_group_selected(p: *mut CanvasPage);
        pub fn canvas_page_ungroup_selected(p: *mut CanvasPage);
        pub fn canvas_page_select_all(p: *mut CanvasPage);
        pub fn canvas_page_undo(p: *mut CanvasPage, redo: Gboolean);
        pub fn canvas_page_move_selected(p: *mut CanvasPage, dx: c_int, dy: c_int);
        pub fn canvas_page_reorder_selected(p: *mut CanvasPage, place: c_int);
        pub fn canvas_page_new_position(p: *mut CanvasPage, at_pointer: Gboolean, x: *mut c_int, y: *mut c_int);
        pub fn canvas_page_update_format(p: *mut CanvasPage);
    }
}

/// src/preview/diff_tab.h (C)
pub mod diff_tab {
    use crate::core::app_types::AppData;
    use std::ffi::c_char;

    extern "C" {
        pub fn diff_tab_open_files(app: *mut AppData, left_path: *const c_char, right_path: *const c_char);
        pub fn diff_tab_open_head(app: *mut AppData, path: *const c_char, right_text: *const c_char);
        pub fn diff_tab_select_for_compare(app: *mut AppData, path: *const c_char);
        pub fn diff_tab_selected_for_compare(app: *mut AppData) -> *const c_char;
        #[allow(clippy::too_many_arguments)]
        pub fn diff_tab_open_texts(app: *mut AppData, title: *const c_char, left_label: *const c_char,
                                   left_path: *const c_char, left_text: *const c_char, right_label: *const c_char,
                                   right_path: *const c_char, right_text: *const c_char, lang_hint: *const c_char);
    }
}

/// src/preview/browser.h (C)
pub mod browser {
    use crate::core::app_types::AppData;
    use crate::glib::Gboolean;
    use gtk4::ffi::{GtkNotebook, GtkWidget};
    use std::ffi::c_char;

    extern "C" {
        pub fn browser_available() -> Gboolean;
        pub fn browser_open(app: *mut AppData, uri: *const c_char);
        pub fn browser_page_uri(page: *mut GtkWidget) -> *const c_char;
        pub fn browser_open_in(app: *mut AppData, uri: *const c_char, nb: *mut GtkNotebook) -> *mut GtkWidget;
    }
}

