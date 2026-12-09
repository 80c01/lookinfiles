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
    }
}

/// src/core/remote_path.h (C)
pub mod remote_path {
    use crate::core::app_types::AppData;
    use crate::core::ssh_session::SshTarget;
    use crate::glib::Gboolean;
    use std::ffi::c_char;

    extern "C" {
        pub fn remote_path_active(app: *mut AppData, target: *mut SshTarget, machine: *mut *mut c_char) -> Gboolean;
        pub fn remote_path_display_name(app: *mut AppData, path: *const c_char) -> *mut c_char;
        pub fn remote_path_display(app: *mut AppData, path: *const c_char) -> *mut c_char;
        pub fn remote_path_parse(app: *mut AppData, text: *const c_char, out_local: *mut *mut c_char) -> Gboolean;
        pub fn remote_path_locate(app: *mut AppData, path: *const c_char, target: *mut SshTarget, remote: *mut *mut c_char,
                                  machine: *mut *mut c_char) -> Gboolean;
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
        pub fn editor_set_tab_mode(app: *mut AppData, tab: *mut EditorTab, mode: EditorMode);
        pub fn editor_modes_update_status(tab: *mut EditorTab);
        pub fn editor_mode_message(tab: *mut EditorTab, msg: *const c_char);
        pub fn editor_open_file(app: *mut AppData, name: *const c_char, full: *const c_char);
        pub fn editor_current_tab(app: *mut AppData) -> *mut crate::core::app_types::EditorTab;
        pub fn editor_find_tab(app: *mut AppData, path: *const c_char) -> *mut EditorTab;
        pub fn editor_open_at(app: *mut AppData, path: *const c_char, line: c_int, index: c_int) -> *mut EditorTab;
        pub fn editor_tab_label_update(tab: *mut EditorTab);
        pub fn editor_apply_language(buffer: *mut gtk4::ffi::GtkTextBuffer, name: *const c_char);
        pub fn editor_save_current(app: *mut AppData) -> Gboolean;
        pub fn editor_remove_page(app: *mut AppData, child: *mut GtkWidget);
        pub fn editor_page_set_movable(page: *mut GtkWidget);
        pub fn editor_page_set_layout_key(page: *mut GtkWidget, key: *const c_char);
        pub fn editor_page_show_context_menu(app: *mut AppData, child: *mut GtkWidget, target_widget: *mut GtkWidget,
                                             on_close: Option<EditorPageCloseFunc>, data: *mut c_void);
        pub fn editor_open_text_file(app: *mut AppData, name: *const c_char, full: *const c_char);
        pub fn editor_page_set_file(page: *mut gtk4::ffi::GtkWidget, path: *const c_char);
    }
}

/// src/core/path_copy.h (C)
pub mod path_copy {
    use crate::core::app_types::AppData;
    use std::ffi::{c_char, c_int};

    /// PathCopyKind
    pub const PATH_COPY_ABSOLUTE: c_int = 2;

    extern "C" {
        pub fn path_copy(app: *mut AppData, path: *const c_char, kind: c_int);
    }
}

/// src/search/deep_search_tab.h (C)
pub mod deep_search_tab {
    use crate::core::app_types::AppData;
    use crate::glib::Gboolean;
    use crate::search::deep_search_store::SavedDeepSearch;

    extern "C" {
        pub fn deep_search_tab_run_saved(app: *mut AppData, saved: *const SavedDeepSearch);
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

/// src/explorer/bookmarks.h and bookmark_dialog.h (C)
pub mod bookmarks {
    use crate::core::app_types::AppData;
    use crate::glib::Gboolean;
    use std::ffi::{c_char, c_uint};

    extern "C" {
        pub fn bookmarks_loaded(app: *const AppData) -> Gboolean;
        pub fn bookmarks_folder_names(app: *mut AppData, out_default: *mut c_uint) -> *mut *mut c_char;
        pub fn bookmarks_add_fixed_at(app: *mut AppData, name: *const c_char, target: *const c_char, folder_idx: c_uint);
        pub fn bookmark_display_location(target: *const c_char) -> *mut c_char;
        pub fn bookmark_message(app: *mut AppData, title: *const c_char, message: *const c_char,
                                ok_label: *const c_char, cancel_label: *const c_char) -> Gboolean;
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

/// src/explorer/explorer_tree.h, src/explorer/tree_nav.h (C)
pub mod explorer {
    use crate::core::app_types::AppData;
    use crate::explorer::explorer_row::ExplorerRow;
    use crate::glib::Gboolean;
    use std::ffi::{c_int, c_void};

    extern "C" {
        pub fn explorer_tree_get_root(tree: *mut c_void) -> *mut ExplorerRow;
        pub fn explorer_tree_clear(tree: *mut c_void);
        pub fn explorer_tree_toggle_expanded(tree: *mut c_void, row: *mut ExplorerRow);
        pub fn tree_nav_selected(app: *mut AppData) -> *mut ExplorerRow;
        pub fn reveal_row(app: *mut AppData, row: *mut ExplorerRow) -> Gboolean;
        pub fn select_first_row(app: *mut AppData);
        pub fn explorer_set_view(app: *mut AppData, view: c_int) -> Gboolean;
        pub fn tree_nav_block_selection_handler(app: *mut AppData);
        pub fn tree_nav_unblock_selection_handler(app: *mut AppData);
    }
}

/// src/explorer/nav_history.h (C)
pub mod nav_history {
    use crate::core::app_types::AppData;
    use crate::workspace::session_store::RecentList;
    use std::ffi::c_char;

    extern "C" {
        pub fn nav_history_recent(app: *mut AppData) -> *const RecentList;
        pub fn nav_history_file_opened(app: *mut AppData, path: *const c_char);
    }
}

/// src/explorer/file_list.h (C)
pub mod file_list {
    use crate::core::app_types::AppData;
    use std::ffi::c_char;

    extern "C" {
        pub fn reveal_path_in_tree(app: *mut AppData, path: *const c_char);
        pub fn reload_directory(app: *mut AppData, new_dir: *const c_char);
    }
}

/// src/explorer/tree_nav.h (C)
pub mod tree_nav {
    use crate::core::app_types::AppData;
    use crate::explorer::explorer_row::ExplorerRow;
    use crate::glib::Gboolean;
    use std::ffi::c_int;

    extern "C" {
        pub fn explorer_set_view(app: *mut AppData, view: c_int) -> Gboolean;
        pub fn tree_nav_selected(app: *mut AppData) -> *mut ExplorerRow;
        pub fn select_row(app: *mut AppData, row: *mut ExplorerRow);
        pub fn reveal_row(app: *mut AppData, row: *mut ExplorerRow) -> Gboolean;
        pub fn reveal_row_quietly(app: *mut AppData, row: *mut ExplorerRow) -> Gboolean;
        pub fn select_first_row(app: *mut AppData);
        pub fn tree_nav_block_selection_handler(app: *mut AppData);
        pub fn tree_nav_unblock_selection_handler(app: *mut AppData);
    }
}

/// src/code/code_refs.h (C)
pub mod code_refs {
    use crate::core::app_types::AppData;
    use gtk4::ffi::GtkWidget;
    use gtk4::glib::ffi::GPtrArray;
    use std::ffi::{c_char, c_void};

    extern "C" {
        pub fn code_refs_show_searching(app: *mut AppData, query: *const c_char, root: *const c_char);
        pub fn code_refs_show_search(app: *mut AppData, query: *const c_char, refs: *mut GPtrArray, root: *const c_char,
                                     how: *const c_char, note: *const c_char, area: *const c_void);
        pub fn code_refs_set_search(page: *mut GtkWidget, query: *const c_char, refs: *mut GPtrArray,
                                    root: *const c_char, how: *const c_char, note: *const c_char, area: *const c_void);
        pub fn code_refs_detach_search(app: *mut AppData) -> *mut GtkWidget;
        pub fn code_refs_attach_search(app: *mut AppData, page: *mut GtkWidget);
        pub fn code_refs_show_implementations(app: *mut AppData, tab: *mut crate::core::app_types::EditorTab,
                                              message: crate::capi::code_nav::CodeNavMessageFunc, name: *const c_char,
                                              locations: *mut GPtrArray);
    }
}

/// What disk_usage_tab calls in C: src/core/remote_path.h,
/// src/explorer/file_list.h
pub mod disk_usage_tab {
    use crate::core::app_types::AppData;
    use std::ffi::c_char;

    extern "C" {
        pub fn remote_path_display(app: *mut AppData, path: *const c_char) -> *mut c_char;
        pub fn reveal_path_in_tree(app: *mut AppData, path: *const c_char);
    }
}

/// What task_run calls in C: src/code/code_diag.h, src/editor/editor.h,
/// src/editor/editor_modes.h, src/editor/editor_watch.h, src/latex/latex_build.h
pub mod task_run {
    use crate::code::lsp_protocol::LspDiagnostic;
    use crate::core::app_types::{AppData, EditorTab};
    use gtk4::glib::ffi::{GError, GPtrArray};
    use std::ffi::{c_char, c_int, c_void};

    /// CodeDiagEntry
    #[repr(C)]
    pub struct CodeDiagEntry {
        pub path: *mut c_char,
        pub diag: LspDiagnostic,
    }

    /// EditorWatchSaveAction
    pub const EDITOR_WATCH_SAVE_OK: c_int = 0;

    pub const TASK_RUN_NO_TASK: c_int = 0;
    pub const TASK_RUN_OK: c_int = 1;
    pub const TASK_RUN_FAILED: c_int = 2;
    pub type TaskRunDoneFunc = unsafe extern "C" fn(app: *mut AppData, result: c_int, data: *mut c_void);

    extern "C" {
        pub fn code_diag_entry_free(entry: *mut CodeDiagEntry);
        pub fn code_diag_set_task(app: *mut AppData, entries: *const GPtrArray);
        pub fn editor_watch_before_save(app: *mut AppData, tab: *mut EditorTab) -> c_int;
        pub fn editor_tab_write(tab: *mut EditorTab, path: *const c_char, error: *mut *mut GError) -> c_int;
        pub fn editor_tab_label_update(tab: *mut EditorTab);
        pub fn latex_build_show_built(app: *mut AppData, pdf: *const c_char);
        pub fn task_run_build_then(app: *mut AppData, done: Option<TaskRunDoneFunc>, data: *mut c_void);
    }
}

/// src/explorer/explorer_tree.h (C)
pub mod explorer_tree {
    use crate::explorer::explorer_row::ExplorerRow;
    use crate::glib::Gboolean;
    use std::ffi::{c_double, c_void};

    extern "C" {
        pub fn explorer_tree_get_root(tree: *mut c_void) -> *mut ExplorerRow;
        pub fn explorer_tree_clear(tree: *mut c_void);
        pub fn explorer_tree_set_expanded(tree: *mut c_void, row: *mut ExplorerRow, expanded: Gboolean);
        pub fn explorer_tree_toggle_expanded(tree: *mut c_void, row: *mut ExplorerRow);
        pub fn explorer_tree_row_at(tree: *mut c_void, x: c_double, y: c_double) -> *mut ExplorerRow;
        pub fn explorer_tree_unselect_all(tree: *mut c_void);
    }
}

/// src/canvas/canvas_view.h (C)
pub mod canvas_view {
    use crate::core::app_types::AppData;
    use crate::glib::Gboolean;
    use gtk4::ffi::GtkWidget;
    use std::ffi::c_char;

    extern "C" {
        pub fn canvas_view_open(app: *mut AppData, dir: *const c_char, title: *const c_char) -> *mut GtkWidget;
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
    }
}

/// src/preview/preview_busy.h (C)
pub mod preview_busy {
    use crate::core::app_types::AppData;

    extern "C" {
        pub fn preview_busy_stop(app: *mut AppData);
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

/// src/code/code_nav.h (C)
pub mod code_nav {
    use crate::core::app_types::{AppData, EditorTab};
    use crate::glib::Gboolean;
    use std::ffi::{c_char, c_int};

    /// CodeNavMessageFunc
    pub type CodeNavMessageFunc = Option<unsafe extern "C" fn(tab: *mut EditorTab, message: *const c_char)>;
    /// CodeNavFoundFunc
    pub type CodeNavFoundFunc = Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab,
                                                            m: *const crate::code::code_index::CodeMatch,
                                                            doc: *const c_char, root: *const c_char,
                                                            data: *mut std::ffi::c_void)>;

    extern "C" {
        pub fn code_nav_find(app: *mut AppData, tab: *mut EditorTab, name: *const c_char, func: CodeNavFoundFunc,
                             data: *mut std::ffi::c_void) -> Gboolean;
        pub fn code_nav_is_code(tab: *mut EditorTab) -> Gboolean;
        pub fn code_nav_jump(app: *mut AppData, from: *mut EditorTab, path: *const c_char, line: c_int, index: c_int)
                             -> *mut EditorTab;
    }
}

/// src/code/code_outline.h (C)
pub mod code_outline {
    use crate::core::app_types::{AppData, EditorTab};
    use crate::glib::Gboolean;
    use gtk4::gio::ffi::GCancellable;
    use gtk4::glib::ffi::{GDestroyNotify, GPtrArray};
    use std::ffi::{c_char, c_void};

    /// CodeOutlineFunc
    pub type CodeOutlineFunc = Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab, entries: *mut GPtrArray,
                                                           source: *const c_char, data: *mut c_void)>;

    extern "C" {
        pub fn code_outline_supported(tab: *mut EditorTab) -> Gboolean;
        pub fn code_outline_collect(app: *mut AppData, tab: *mut EditorTab, cancellable: *mut GCancellable,
                                    func: CodeOutlineFunc, data: *mut c_void, destroy: GDestroyNotify);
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

/// src/code/code_edits.h (C)
pub mod code_edits {
    use crate::core::app_types::AppData;
    use crate::glib::Gboolean;
    use gtk4::ffi::GtkTextBuffer;
    use gtk4::glib::ffi::GPtrArray;
    use std::ffi::{c_char, c_int, c_uint, c_void};

    /// CodeEditsDoneFunc
    pub type CodeEditsDoneFunc =
        Option<unsafe extern "C" fn(app: *mut AppData, edits: c_uint, files: c_uint, failed: c_uint, data: *mut c_void)>;

    extern "C" {
        pub fn code_edits_line(buf: *mut GtkTextBuffer, line: c_int) -> *mut c_char;
        pub fn code_edits_apply_buffer(buf: *mut GtkTextBuffer, edits: *const GPtrArray, utf8: Gboolean) -> c_uint;
        pub fn code_edits_apply(app: *mut AppData, edit: *const c_void, utf8: Gboolean, done: CodeEditsDoneFunc,
                                data: *mut c_void);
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
