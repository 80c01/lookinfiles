//! The shared application state (AppData, its editor tabs and workspace
//! layouts). No C code reads these structures (Rust layout). The structures
//! of other modules that AppData points to are opaque here (`c_void`).

use crate::core::app_slots::{Ext, Held, Slot};
use crate::core::settings_store::Settings;
use gtk4::ffi::{GtkTextBuffer, GtkTextMark, GtkWidget, GtkWindow};
use gtk4::gio::ffi::GCancellable;
use gtk4::glib::ffi::{GHashTable, GList, GMainLoop, GPtrArray};
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};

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
pub struct EditorTab {
    pub path: *mut c_char,
    pub name: *mut c_char,
    pub is_buffer: Cell<bool>,
    pub container: *mut GtkWidget,
    pub scroll: *mut GtkWidget,
    pub view: *mut GtkWidget,
    pub window: *mut GtkWidget,
    pub buffer: *mut GtkTextBuffer,
    pub tab_label: *mut GtkWidget,
    pub minimap: *mut GtkWidget,
    pub nb: *mut GtkWidget,
    pub app: *mut AppData,
    pub mode: Cell<EditorMode>,
    pub text_mode: Cell<bool>,
    pub status_bar: *mut GtkWidget,
    pub line_ending: *const c_char,
    pub final_break: *const c_char,
    pub view_insert: *mut GtkTextMark,
    pub view_bound: *mut GtkTextMark,
    pub view_passive: Cell<bool>,
    pub preview_paused: Cell<bool>,
    /// The states of modules for this tab
    pub ext: Ext,
}

/// VirtualLayout: a workspace while another one is shown
pub struct VirtualLayout {
    pub files_vis: Cell<bool>,
    pub preview_vis: Cell<bool>,
    pub term_vis: Cell<bool>,
    pub editor_dedicated: Cell<bool>,
    pub editor_first: Cell<bool>,
    pub right_orient: Cell<Orientation>,
    pub main_frac: Cell<f64>,
    pub right_frac: Cell<f64>,
    pub editor_frac: Cell<f64>,
    pub base_dir: *mut c_char,
    pub expanded_paths: *mut GHashTable,
    pub selected_path: *mut c_char,
    pub show_hidden: Cell<bool>,
    pub sidebar_view: Cell<c_int>,
    pub sort_mode: Cell<c_int>,
    pub notebook_page: Cell<c_int>,
    pub editors: *mut GList,
    pub editor_panel: *mut GtkWidget,
    pub render_raw: Cell<bool>,
    pub preview_tagbar: Cell<bool>,
    pub preview_minimap: Cell<bool>,
    pub remote_id: *mut c_char,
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
    pub games_unlocked: Cell<bool>,
    /// The states of modules for this workspace
    pub ext: Ext,
}

/// AppData: the shared application state
pub struct AppData {
    pub buffer: *mut GtkTextBuffer,
    pub base_dir: *mut c_char,
    pub start_dir: *mut c_char,
    pub tree: *mut c_void, // ExplorerTree
    pub tree_view: *mut GtkWidget,
    pub text_view: *mut GtkWidget,
    pub selection_changed_id: Cell<std::ffi::c_ulong>,
    pub left_vbox: *mut GtkWidget,
    pub show_hidden: Cell<bool>,
    pub sidebar_view: Cell<c_int>,
    pub session_save_ws: Cell<c_int>,
    pub session_open_target: *mut c_char,
    pub deep_search_open_target: *mut c_char,
    pub deep_search_request: *const c_void, // DeepSearchRequest
    pub bookmark_add_target: *mut c_char,
    pub bookmark_add_name: *mut c_char,
    pub preview_request_path: *mut c_char,
    pub preview_request_line: Cell<c_int>,
    pub edit_request_path: *mut c_char,
    pub sort_mode: Cell<c_int>,
    pub nav_prefix: Cell<c_int>,
    pub nav_recenter_step: Cell<c_int>,
    pub expanded_paths: *mut GHashTable,

    pub dir_cancellable: *mut GCancellable,
    pub preview_cancellable: *mut GCancellable,
    pub file_dirty: Cell<bool>,

    pub term_scroll: *mut GtkWidget,

    pub notebook: *mut GtkWidget,
    pub editor_notebook: *mut GtkWidget,
    pub editor_box: *mut GtkWidget,
    pub editor_paned: *mut GtkWidget,
    pub editor_dedicated: Cell<bool>,
    pub editors: *mut GList,
    pub last_focused_editor: *mut EditorTab,
    pub debug_page: *mut GtkWidget,
    pub debug_session_page: *mut GtkWidget,
    pub debug_parked_page: *mut GtkWidget,
    pub refs_page: *mut GtkWidget,
    pub search_page: *mut GtkWidget,
    pub problems_page: *mut GtkWidget,
    pub latex_saved_path: *mut c_char,
    pub build_page: *mut GtkWidget,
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

    pub help_window: *mut GtkWidget,
    pub workspace_hbox: *mut GtkWidget,

    pub window: *mut GtkWindow,
    pub main_loop: *mut GMainLoop,


    pub viewer_minimap: *mut GtkWidget,

    pub viewer_box: *mut GtkWidget,
    pub main_paned: *mut GtkWidget,
    pub right_paned: *mut GtkWidget,

    pub workspaces: [VirtualLayout; MAX_VIRTUAL_LAYOUTS],
    pub num_workspaces: Cell<c_int>,
    pub current_ws: Cell<c_int>,
    pub switching_ws: Cell<bool>,
    pub dir_scan_pending: Cell<bool>,
    pub layouts_btn: *mut GtkWidget,

    pub game_mode_unlocked: Cell<bool>,
    pub game_mode_just_unlocked: Cell<bool>,
    pub current_remote_id: *mut c_char,
    pub default_editor_mode: Cell<EditorMode>,
    pub settings: Cell<Settings>,
    pub editor_tagbar_width: Cell<c_int>,
    /// The states of modules
    pub ext: Ext,
}

impl Default for EditorTab {
    fn default() -> Self {
        EditorTab {
            path: null_mut(),
            name: null_mut(),
            is_buffer: Cell::new(false),
            container: null_mut(),
            scroll: null_mut(),
            view: null_mut(),
            window: null_mut(),
            buffer: null_mut(),
            tab_label: null_mut(),
            minimap: null_mut(),
            nb: null_mut(),
            app: null_mut(),
            mode: Cell::new(0),
            text_mode: Cell::new(false),
            status_bar: null_mut(),
            line_ending: null(),
            final_break: null(),
            view_insert: null_mut(),
            view_bound: null_mut(),
            view_passive: Cell::new(false),
            preview_paused: Cell::new(false),
            ext: Ext::default(),
        }
    }
}

impl Default for VirtualLayout {
    fn default() -> Self {
        VirtualLayout {
            files_vis: Cell::new(false),
            preview_vis: Cell::new(false),
            term_vis: Cell::new(false),
            editor_dedicated: Cell::new(false),
            editor_first: Cell::new(false),
            right_orient: Cell::new(0),
            main_frac: Cell::new(0.0),
            right_frac: Cell::new(0.0),
            editor_frac: Cell::new(0.0),
            base_dir: null_mut(),
            expanded_paths: null_mut(),
            selected_path: null_mut(),
            show_hidden: Cell::new(false),
            sidebar_view: Cell::new(0),
            sort_mode: Cell::new(0),
            notebook_page: Cell::new(0),
            editors: null_mut(),
            editor_panel: null_mut(),
            render_raw: Cell::new(false),
            preview_tagbar: Cell::new(false),
            preview_minimap: Cell::new(false),
            remote_id: null_mut(),
            help_page: null_mut(),
            sysmon_page: null_mut(),
            diagnostics_page: null_mut(),
            welcome_page: null_mut(),
            disk_usage_page: null_mut(),
            refs_page: null_mut(),
            build_page: null_mut(),
            problems_page: null_mut(),
            deep_search_page: null_mut(),
            debug_page: null_mut(),
            browser_pages: null_mut(),
            launcher_pages: null_mut(),
            canvas_pages: null_mut(),
            video_pages: null_mut(),
            ipynb_pages: null_mut(),
            diff_pages: null_mut(),
            game_pages: null_mut(),
            games_unlocked: Cell::new(false),
            ext: Ext::default(),
        }
    }
}

impl Default for AppData {
    fn default() -> Self {
        AppData {
            buffer: null_mut(),
            base_dir: null_mut(),
            start_dir: null_mut(),
            tree: null_mut(),
            tree_view: null_mut(),
            text_view: null_mut(),
            selection_changed_id: Cell::new(0),
            left_vbox: null_mut(),
            show_hidden: Cell::new(false),
            sidebar_view: Cell::new(0),
            session_save_ws: Cell::new(0),
            session_open_target: null_mut(),
            deep_search_open_target: null_mut(),
            deep_search_request: null(),
            bookmark_add_target: null_mut(),
            bookmark_add_name: null_mut(),
            preview_request_path: null_mut(),
            preview_request_line: Cell::new(0),
            edit_request_path: null_mut(),
            sort_mode: Cell::new(0),
            nav_prefix: Cell::new(0),
            nav_recenter_step: Cell::new(0),
            expanded_paths: null_mut(),
            dir_cancellable: null_mut(),
            preview_cancellable: null_mut(),
            file_dirty: Cell::new(false),
            term_scroll: null_mut(),
            notebook: null_mut(),
            editor_notebook: null_mut(),
            editor_box: null_mut(),
            editor_paned: null_mut(),
            editor_dedicated: Cell::new(false),
            editors: null_mut(),
            last_focused_editor: null_mut(),
            debug_page: null_mut(),
            debug_session_page: null_mut(),
            debug_parked_page: null_mut(),
            refs_page: null_mut(),
            search_page: null_mut(),
            problems_page: null_mut(),
            latex_saved_path: null_mut(),
            build_page: null_mut(),
            canvas_pages: null_mut(),
            video_pages: null_mut(),
            ipynb_pages: null_mut(),
            diff_pages: null_mut(),
            help_page: null_mut(),
            sysmon_page: null_mut(),
            diagnostics_page: null_mut(),
            welcome_page: null_mut(),
            disk_usage_page: null_mut(),
            deep_search_page: null_mut(),
            preview_stack: null_mut(),
            help_window: null_mut(),
            workspace_hbox: null_mut(),
            window: null_mut(),
            main_loop: null_mut(),
            viewer_minimap: null_mut(),
            viewer_box: null_mut(),
            main_paned: null_mut(),
            right_paned: null_mut(),
            workspaces: std::array::from_fn(|_| VirtualLayout::default()),
            num_workspaces: Cell::new(0),
            current_ws: Cell::new(0),
            switching_ws: Cell::new(false),
            dir_scan_pending: Cell::new(false),
            layouts_btn: null_mut(),
            game_mode_unlocked: Cell::new(false),
            game_mode_just_unlocked: Cell::new(false),
            current_remote_id: null_mut(),
            default_editor_mode: Cell::new(0),
            settings: Cell::new(Settings::ZERO),
            editor_tagbar_width: Cell::new(0),
            ext: Ext::default(),
        }
    }
}

/// The handle of the application's data: built once by AppData::new(),
/// never freed (main_app frees its members, in order, at exit)
pub type App = &'static AppData;

impl AppData {
    /// A new AppData, every field NULL, 0 or FALSE (as g_malloc0 gave),
    /// leaked: it lives as long as the program
    pub fn new() -> App {
        Box::leak(Box::default())
    }

    /// As new(), as the raw pointer the modules still take (step 6
    /// transition): writes through it are sound, unlike through a pointer
    /// cast from an App
    pub fn new_raw() -> *mut AppData {
        Box::into_raw(Box::default())
    }

    /// The raw pointer of the application's data, for the modules that
    /// still take one (step 6 transition: deleted in 6.5)
    pub fn as_raw(&self) -> *mut AppData {
        std::ptr::from_ref(self).cast_mut()
    }
}

/// The App of the raw pointer the modules still take (step 6 transition:
/// deleted in 6.5, the only bridge from `*mut AppData`); panics on NULL
pub fn app_static(app: *mut AppData) -> App {
    // SAFETY: every AppData comes from AppData::new() / new_raw() (leaked,
    // never freed: 'static) and is used on the GTK thread only
    unsafe { app.as_ref() }.expect("app_static: a NULL AppData")
}

impl<T: gtk4::glib::object::ObjectType> Slot<T> {
    /// Point at the object of a raw pointer (NULL: unset), for the modules
    /// that still have one (step 6 transition: deleted in 6.5)
    ///
    /// # Safety
    /// p is NULL or a live object of type T
    pub unsafe fn set_ptr(&self, p: *mut T::GlibType)
    where
        T: gtk4::glib::translate::FromGlibPtrNone<*mut T::GlibType>,
    {
        // SAFETY: NULL or a live T (the caller's contract), a new reference
        let obj: Option<T> = (!p.is_null()).then(|| unsafe { gtk4::glib::translate::from_glib_none(p) });
        self.set(obj.as_ref());
    }
}

impl<T: gtk4::glib::object::ObjectType> Held<T> {
    /// Hold a new reference to the object of a raw pointer (NULL: unset),
    /// for the modules that still have one (step 6 transition: deleted in
    /// 6.5)
    ///
    /// # Safety
    /// p is NULL or a live object of type T
    pub unsafe fn set_ptr(&self, p: *mut T::GlibType)
    where
        T: gtk4::glib::translate::FromGlibPtrNone<*mut T::GlibType>,
    {
        // SAFETY: NULL or a live T (the caller's contract), a new reference
        self.set((!p.is_null()).then(|| unsafe { gtk4::glib::translate::from_glib_none(p) }));
    }
}

impl EditorTab {
    /// A new tab, every field NULL, 0 or FALSE (freed by free_raw())
    pub fn new_raw() -> *mut EditorTab {
        Box::into_raw(Box::default())
    }

    /// Free a tab of new_raw() (its strings and widgets released by the
    /// caller)
    ///
    /// # Safety
    /// tab comes from new_raw() and is used no more
    pub unsafe fn free_raw(tab: *mut EditorTab) {
        // SAFETY: a Box of new_raw(), given back once (the caller's contract)
        drop(unsafe { Box::from_raw(tab) });
    }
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
    /// Change the settings through f (a copy, then set back)
    pub fn settings_update(&self, f: impl FnOnce(&mut Settings)) {
        let mut s = self.settings.get();
        f(&mut s);
        self.settings.set(s);
    }

    /// The current folder (base_dir; None: none)
    pub fn base_dir_bytes(&self) -> Option<Vec<u8>> {
        // SAFETY: base_dir is NULL or a C string of the application
        unsafe { crate::glib::cstr(self.base_dir) }.map(<[u8]>::to_vec)
    }
}
