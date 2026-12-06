//! The shared application state of src/core/app_types.h (AppData, its
//! editor tabs and workspace layouts) for the Rust modules of stage 3, while
//! the C modules share it: the C layout, field by field. The structures of
//! other modules that AppData points to are opaque here (`c_void`).
//! tests/test_app_types.c checks every offset and size against the C
//! (app_types_rust_offset(), app_types_rust_field_size(), app_types_rust_size(),
//! app_types_rust_fields()).

use crate::core::settings_store::Settings;
use crate::glib::Gboolean;
use gtk4::ffi::{GtkTextBuffer, GtkTextMark, GtkWidget, GtkWindow};
use gtk4::gio::ffi::GCancellable;
use gtk4::glib::ffi::{GHashTable, GList, GMainLoop, GPtrArray};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::mem::{offset_of, size_of};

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

// ---- Layout, for tests/test_app_types.c ----

/// The size of what a pointer points to
fn pointee_size<T>(_: *const T) -> usize {
    size_of::<T>()
}

/// (name, offset, size) of fields of a structure
macro_rules! fields {
    ($t:ty; $($f:ident),* $(,)?) => {{
        let value = std::mem::MaybeUninit::<$t>::uninit();
        let base = value.as_ptr();
        // SAFETY: addr_of! takes the address of a field without reading it
        vec![$((stringify!($f), offset_of!($t, $f), pointee_size(unsafe { std::ptr::addr_of!((*base).$f) }))),*]
    }};
}

type Field = (&'static str, usize, usize);

/// The fields of a structure (name, offset, size), and its size
fn layout(structure: &[u8]) -> Option<(Vec<Field>, usize)> {
    match structure {
        b"EditorTab" => Some((
            fields!(EditorTab; path, name, is_buffer, container, scroll, view, window, buffer, tab_label, minimap, tagbar, nb, app, mode,
                text_mode, status_bar, status_text, mode_state, line_ending, final_break, view_insert, view_bound, view_passive,
                preview_paused),
            size_of::<EditorTab>(),
        )),
        b"VirtualLayout" => {
            #[allow(unused_mut)]
            let mut f = fields!(VirtualLayout; files_vis, preview_vis, term_vis, editor_dedicated, editor_first, right_orient,
                main_frac, right_frac, editor_frac, base_dir, expanded_paths, selected_path, show_hidden, sidebar_view, sort_mode,
                notebook_page, editors, editor_panel, render_raw, preview_tagbar, preview_minimap, remote_id, tree_state, git_state,
                dir_history, layout_history, search_state, help_page, sysmon_page, diagnostics_page, welcome_page, disk_usage_page,
                refs_page, build_page, problems_page, deep_search_page, debug_page, browser_pages, launcher_pages, canvas_pages,
                video_pages, ipynb_pages, diff_pages, game_pages, games_unlocked);
            #[cfg(have_vte)]
            f.extend(fields!(VirtualLayout; term));
            Some((f, size_of::<VirtualLayout>()))
        }
        b"AppData" => {
            let mut f = fields!(AppData; buffer, base_dir, start_dir, tree, tree_view, text_view, selection_changed_id, search,
                topbar, left_vbox, show_hidden, sidebar_view, bm, session_save_ws, session_open_target, deep_search_open_target,
                deep_search_request, bookmark_add_target, bookmark_add_name, preview_request_path, preview_request_line,
                edit_request_path, notes_mgr, events, sort_mode, nav_prefix, nav_recenter_step, preview_state, text_chunks,
                preview_full, preview_busy, expanded_paths, fs_watch, editor_watch, git_state, dir_cancellable,
                preview_cancellable, file_dirty, term_scroll);
            #[cfg(have_vte)]
            f.extend(fields!(AppData; terminal));
            f.extend(fields!(AppData; notebook, editor_notebook, editor_box, editor_paned, editor_dedicated, editors,
                last_focused_editor, code_nav, code_intel, code_diag, debug, debug_page, debug_session_page, debug_parked_page,
                refs_page, search_page, problems_page, latex_build, latex_saved_path, latex_sync, build_page, task_run,
                canvas_pages, video_pages, ipynb_pages, diff_pages, help_page, sysmon_page, diagnostics_page, welcome_page,
                disk_usage_page, deep_search_page, preview_stack, video, audio, git, help_window, workspace_hbox, window,
                main_loop, panels, viewer_minimap, viewer_box, main_paned, right_paned, workspaces, num_workspaces, current_ws,
                switching_ws, dir_scan_pending, workspace_view, layout_history_state, layouts_btn, sidebar_header, status_bars,
                game_mode_unlocked, game_mode_just_unlocked, remote_store, current_remote_id, org_fold, preview_folding,
                preview_location, preview_sync, default_editor_mode, settings, editor_tagbar_width, preview_tagbar_state,
                file_undo));
            Some((f, size_of::<AppData>()))
        }
        _ => None,
    }
}

unsafe fn name<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        b""
    } else {
        CStr::from_ptr(p).to_bytes()
    }
}

/// The offset of a field of a structure (AppData, EditorTab, VirtualLayout)
/// in the Rust mirror, -1 if it has no such field
///
/// # Safety
/// `structure` and `field` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn app_types_rust_offset(structure: *const c_char, field: *const c_char) -> isize {
    let field = name(field);
    layout(name(structure))
        .and_then(|(f, _)| f.iter().find(|(n, ..)| n.as_bytes() == field).map(|&(_, o, _)| o as isize))
        .unwrap_or(-1)
}

/// The size of a field of a structure in the Rust mirror, 0 if it has no
/// such field
///
/// # Safety
/// `structure` and `field` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn app_types_rust_field_size(structure: *const c_char, field: *const c_char) -> usize {
    let field = name(field);
    layout(name(structure)).and_then(|(f, _)| f.iter().find(|(n, ..)| n.as_bytes() == field).map(|&(.., s)| s)).unwrap_or(0)
}

/// The size of a structure in the Rust mirror, 0 if unknown
///
/// # Safety
/// `structure` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn app_types_rust_size(structure: *const c_char) -> usize {
    layout(name(structure)).map_or(0, |(_, s)| s)
}

/// The number of fields of a structure in the Rust mirror, 0 if unknown
///
/// # Safety
/// `structure` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn app_types_rust_fields(structure: *const c_char) -> usize {
    layout(name(structure)).map_or(0, |(f, _)| f.len())
}
