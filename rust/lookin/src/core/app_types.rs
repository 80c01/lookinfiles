//! The shared application state of core/app_types.rs (AppData, its
//! editor tabs and workspace layouts) for the Rust modules of stage 3, while
//! the C modules share it: the C layout, field by field. The structures of
//! other modules that AppData points to are opaque here (`c_void`).

use crate::core::settings_store::Settings;
use crate::glib::Gboolean;
use gtk4::ffi::{GtkTextBuffer, GtkTextMark, GtkWidget, GtkWindow};
use gtk4::gio::ffi::GCancellable;
use gtk4::glib::ffi::{GHashTable, GList, GMainLoop, GPtrArray};
use std::ffi::{c_char, c_int, c_void};

/// Above 512 KB: preview only
pub const PREVIEW_THRESHOLD: i64 = 512 * 1024;

/// First 64 KB loaded
pub const PREVIEW_BYTES: usize = 64 * 1024;

/// Minimap width in pixels
pub const MINIMAP_WIDTH: c_int = 110;

/// Text viewer padding in pixels for text/code preview
pub const PREVIEW_TEXT_PADDING_X: c_int = 10;
pub const PREVIEW_TEXT_PADDING_Y: c_int = 6;
pub const SIDEBAR_VIEW_FILES: c_int = 0;
pub const SIDEBAR_VIEW_BOOKMARKS: c_int = 1;
pub const SIDEBAR_VIEW_NOTES: c_int = 2;
pub const SIDEBAR_VIEW_REMOTE: c_int = 3;

/// App_types.h
pub const SIDEBAR_VIEW_GAMES: c_int = 4;

/// EditorMode
pub const EDITOR_MODE_NOTEPAD: c_int = 0;
pub const EDITOR_MODE_VIM: c_int = 1;
pub const EDITOR_MODE_EMACS: c_int = 2;
pub const EDITOR_MODE_ORGMODE: c_int = 3;
pub use crate::explorer::dir_scan::{SORT_COUNT, SORT_DATE, SORT_EXT, SORT_NAME, SORT_SIZE};
pub const TEXT_SCROLLBAR_CLEARANCE: c_int = 14;

/// MAX_VIRTUAL_LAYOUTS
pub const MAX_VIRTUAL_LAYOUTS: usize = 8;

/// EditorMode
pub type EditorMode = c_int;
/// GtkOrientation
pub type Orientation = c_int;

/// EditorTab: one file open for editing, a notebook tab
#[repr(C)]
pub struct EditorTab {
    pub path: *mut c_char,
    pub name: *mut c_char,
    pub is_buffer: Gboolean,
    pub container: *mut GtkWidget,
    pub scroll: *mut GtkWidget,
    pub view: *mut GtkWidget,
    pub window: *mut GtkWidget,
    pub buffer: *mut GtkTextBuffer,
    pub tab_label: *mut GtkWidget,
    pub minimap: *mut GtkWidget,
    pub tagbar: *mut c_void, // struct Tagbar
    pub nb: *mut GtkWidget,
    pub app: *mut AppData,
    pub mode: EditorMode,
    pub text_mode: Gboolean,
    pub status_bar: *mut GtkWidget,
    pub status_text: *mut c_char,
    pub mode_state: *mut c_void, // struct EditorModeState
    pub line_ending: *const c_char,
    pub final_break: *const c_char,
    pub view_insert: *mut GtkTextMark,
    pub view_bound: *mut GtkTextMark,
    pub view_passive: Gboolean,
    pub preview_paused: Gboolean,
}

/// VirtualLayout: a workspace while another one is shown
#[repr(C)]
pub struct VirtualLayout {
    pub files_vis: Gboolean,
    pub preview_vis: Gboolean,
    pub term_vis: Gboolean,
    pub editor_dedicated: Gboolean,
    pub editor_first: Gboolean,
    pub right_orient: Orientation,
    pub main_frac: f64,
    pub right_frac: f64,
    pub editor_frac: f64,
    pub base_dir: *mut c_char,
    pub expanded_paths: *mut GHashTable,
    pub selected_path: *mut c_char,
    pub show_hidden: Gboolean,
    pub sidebar_view: c_int,
    pub sort_mode: c_int,
    pub notebook_page: c_int,
    pub editors: *mut GList,
    pub editor_panel: *mut GtkWidget,
    pub render_raw: Gboolean,
    pub preview_tagbar: Gboolean,
    pub preview_minimap: Gboolean,
    pub remote_id: *mut c_char,
    pub tree_state: *mut c_void,     // ExplorerTreeState
    pub git_state: *mut c_void,      // GitState
    pub dir_history: *mut c_void,    // struct FolderHistory
    pub layout_history: *mut c_void, // struct LayoutHistory
    pub search_state: *mut c_void,   // struct WsSearch
    pub help_page: *mut GtkWidget,
    pub sysmon_page: *mut GtkWidget,
    pub diagnostics_page: *mut GtkWidget,
    pub welcome_page: *mut GtkWidget,
    pub disk_usage_page: *mut GtkWidget,
    pub refs_page: *mut GtkWidget,
    pub build_page: *mut GtkWidget,
    pub problems_page: *mut GtkWidget,
    pub deep_search_page: *mut GtkWidget,
    pub debug_page: *mut GtkWidget,
    pub browser_pages: *mut GPtrArray,
    pub launcher_pages: *mut GPtrArray,
    pub canvas_pages: *mut GPtrArray,
    pub video_pages: *mut GPtrArray,
    pub ipynb_pages: *mut GPtrArray,
    pub diff_pages: *mut GPtrArray,
    pub game_pages: *mut GPtrArray,
    pub games_unlocked: Gboolean,
    #[cfg(have_vte)]
    pub term: *mut c_void, // struct TermWorkspace
}

/// AppData: the shared application state
#[repr(C)]
pub struct AppData {
    pub buffer: *mut GtkTextBuffer,
    pub base_dir: *mut c_char,
    pub start_dir: *mut c_char,
    pub tree: *mut c_void, // ExplorerTree
    pub tree_view: *mut GtkWidget,
    pub text_view: *mut GtkWidget,
    pub selection_changed_id: std::ffi::c_ulong,
    pub search: *mut c_void, // struct Search
    pub topbar: *mut c_void, // struct TopBar
    pub left_vbox: *mut GtkWidget,
    pub show_hidden: Gboolean,
    pub sidebar_view: c_int,
    pub bm: *mut c_void, // struct Bookmarks
    pub session_save_ws: c_int,
    pub session_open_target: *mut c_char,
    pub deep_search_open_target: *mut c_char,
    pub deep_search_request: *const c_void, // DeepSearchRequest
    pub bookmark_add_target: *mut c_char,
    pub bookmark_add_name: *mut c_char,
    pub preview_request_path: *mut c_char,
    pub preview_request_line: c_int,
    pub edit_request_path: *mut c_char,
    pub notes_mgr: *mut c_void, // struct NotesManager
    pub events: *mut c_void,    // struct AppEvents
    pub sort_mode: c_int,
    pub nav_prefix: c_int,
    pub nav_recenter_step: c_int,
    pub preview_state: *mut c_void, // struct PreviewState
    pub text_chunks: *mut c_void,   // struct TextChunks
    pub preview_full: *mut c_void,  // struct PreviewFull
    pub preview_busy: *mut c_void,  // struct PreviewBusy
    pub expanded_paths: *mut GHashTable,

    pub fs_watch: *mut c_void,     // struct FsWatch
    pub editor_watch: *mut c_void, // struct EditorWatch
    pub git_state: *mut c_void,    // GitState
    pub dir_cancellable: *mut GCancellable,
    pub preview_cancellable: *mut GCancellable,
    pub file_dirty: Gboolean,

    pub term_scroll: *mut GtkWidget,
    #[cfg(have_vte)]
    pub terminal: *mut c_void, // struct Terminal

    pub notebook: *mut GtkWidget,
    pub editor_notebook: *mut GtkWidget,
    pub editor_box: *mut GtkWidget,
    pub editor_paned: *mut GtkWidget,
    pub editor_dedicated: Gboolean,
    pub editors: *mut GList,
    pub last_focused_editor: *mut EditorTab,
    pub code_nav: *mut c_void,   // struct CodeNav
    pub code_intel: *mut c_void, // struct CodeIntel
    pub code_diag: *mut c_void,  // struct CodeDiag
    pub debug: *mut c_void,      // struct DebugSession
    pub debug_page: *mut GtkWidget,
    pub debug_session_page: *mut GtkWidget,
    pub debug_parked_page: *mut GtkWidget,
    pub refs_page: *mut GtkWidget,
    pub search_page: *mut GtkWidget,
    pub problems_page: *mut GtkWidget,
    pub latex_build: *mut c_void, // struct LatexBuild
    pub latex_saved_path: *mut c_char,
    pub latex_sync: *mut c_void, // struct LatexSync
    pub build_page: *mut GtkWidget,
    pub task_run: *mut c_void, // struct TaskRun
    pub canvas_pages: *mut GPtrArray,
    pub video_pages: *mut GPtrArray,
    pub ipynb_pages: *mut GPtrArray,
    pub diff_pages: *mut GPtrArray,
    pub help_page: *mut GtkWidget,
    pub sysmon_page: *mut GtkWidget,
    pub diagnostics_page: *mut GtkWidget,
    pub welcome_page: *mut GtkWidget,
    pub disk_usage_page: *mut GtkWidget,
    pub deep_search_page: *mut GtkWidget,

    pub preview_stack: *mut GtkWidget,
    pub video: *mut c_void, // struct VideoPreview
    pub audio: *mut c_void, // struct AudioPreview

    pub git: *mut c_void, // struct GitTab
    pub help_window: *mut GtkWidget,
    pub workspace_hbox: *mut GtkWidget,

    pub window: *mut GtkWindow,
    pub main_loop: *mut GMainLoop,

    pub panels: *mut c_void, // struct Panels

    pub viewer_minimap: *mut GtkWidget,

    pub viewer_box: *mut GtkWidget,
    pub main_paned: *mut GtkWidget,
    pub right_paned: *mut GtkWidget,

    pub workspaces: [VirtualLayout; MAX_VIRTUAL_LAYOUTS],
    pub num_workspaces: c_int,
    pub current_ws: c_int,
    pub switching_ws: Gboolean,
    pub dir_scan_pending: Gboolean,
    pub workspace_view: *mut c_void,       // struct WorkspaceView
    pub layout_history_state: *mut c_void, // struct LayoutHistoryState
    pub layouts_btn: *mut GtkWidget,

    pub sidebar_header: *mut c_void, // struct SidebarHeader
    pub status_bars: *mut c_void,    // struct StatusBars
    pub game_mode_unlocked: Gboolean,
    pub game_mode_just_unlocked: Gboolean,
    pub remote_store: *mut c_void, // struct RemoteStore
    pub current_remote_id: *mut c_char,
    pub org_fold: *mut c_void,         // struct OrgFold
    pub preview_folding: *mut c_void,  // struct PreviewFolding
    pub preview_location: *mut c_void, // struct PreviewLocation
    pub preview_sync: *mut c_void,     // struct PreviewSync
    pub default_editor_mode: EditorMode,
    pub settings: Settings,
    pub editor_tagbar_width: c_int,
    pub preview_tagbar_state: *mut c_void, // struct PreviewTagbar
    pub file_undo: *mut c_void,            // struct FileUndo
}

/// How a file of an area shows in the results: its title, its detail (in
/// place of its path) and the file name of its type icon
pub struct AreaFile {
    pub title: Vec<u8>,
    pub detail: Vec<u8>,
    pub icon: Vec<u8>,
}

/// How a file of an area shows (None: as a file)
pub type AreaDescribe = std::rc::Rc<dyn Fn(&std::ffi::CStr) -> Option<AreaFile>>;
/// Open a file of an area at a line and byte column (false: as a file)
pub type AreaOpen = std::rc::Rc<dyn Fn(&std::ffi::CStr, c_int, c_int) -> bool>;

/// A folder searched in its own way (the notes)
#[derive(Clone)]
pub struct SearchArea {
    pub exclude: &'static [u8],          // path_globs list of the files skipped
    pub xml_name: Option<&'static [u8]>, // its files shown without markup
    pub describe: Option<AreaDescribe>,
    pub open: Option<AreaOpen>,
}

/// The application's fields, read (None for NULL), for the modules below
/// editor/ (editor_defs::app_ref() above it)
pub fn app_data<'a>(app: *const AppData) -> Option<&'a AppData> {
    // SAFETY: NULL or the application's data, alive while its widgets are,
    // used on the GTK thread (AppData stays raw until step 6)
    unsafe { app.as_ref() }
}

/// The application's fields, to change (None for NULL; as app_data())
pub fn app_data_mut<'a>(app: *mut AppData) -> Option<&'a mut AppData> {
    // SAFETY: as in app_data(); changed on the GTK thread only
    unsafe { app.as_mut() }
}

impl AppData {
    /// The current folder (base_dir; None: none)
    pub fn base_dir_bytes(&self) -> Option<Vec<u8>> {
        // SAFETY: base_dir is NULL or a C string of the application
        unsafe { crate::glib::cstr(self.base_dir) }.map(<[u8]>::to_vec)
    }
}
