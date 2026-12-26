//! The shared application state (AppData, its editor tabs and workspace
//! layouts). The structures
//! of other modules that AppData points to are opaque here (`c_void`).

#![forbid(unsafe_code)]

use crate::core::app_slots::{Bytes, Ext, Held, PageList, Slot};
use crate::core::nav_keys::NavPrefix;
use crate::core::settings_store::Settings;
use crate::core::view_modes::{EditorMode, SidebarView, SortMode};
use gtk4::gio::prelude::CancellableExt;
use gtk4::gio::Cancellable;
use gtk4::glib::MainLoop;
use gtk4::glib::Object;
use gtk4::{TextBuffer, TextMark, Widget, Window};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};

/// The expanded directories of the explorer (a workspace keeps its own;
/// switching swaps them)
pub type ExpandedPaths = Rc<RefCell<HashSet<Vec<u8>>>>;

/// Above 512 KB: preview only
pub const PREVIEW_THRESHOLD: i64 = 512 * 1024;

/// First 64 KB loaded
pub const PREVIEW_BYTES: usize = 64 * 1024;

/// Minimap width in pixels
pub const MINIMAP_WIDTH: i32 = 110;

/// Text viewer padding in pixels for text/code preview
pub const PREVIEW_TEXT_PADDING_X: i32 = 10;
pub const PREVIEW_TEXT_PADDING_Y: i32 = 6;
pub const TEXT_SCROLLBAR_CLEARANCE: i32 = 14;

/// MAX_VIRTUAL_LAYOUTS
pub const MAX_VIRTUAL_LAYOUTS: usize = 8;

/// EditorTab: one file open for editing, a notebook tab
#[derive(Default)]
pub struct EditorTab {
    pub path: Bytes,
    pub name: Bytes,
    pub is_buffer: Cell<bool>,
    pub container: Slot<Widget>,
    pub scroll: Slot<gtk4::ScrolledWindow>,
    pub view: Slot<gtk4::TextView>,
    pub window: Slot<Widget>,
    pub buffer: Slot<TextBuffer>,
    pub tab_label: Slot<Widget>,
    pub minimap: Slot<Widget>,
    pub nb: Slot<gtk4::Notebook>,
    /// None: a tab made without one (the tests')
    pub app: Cell<Option<App>>,
    pub mode: Cell<EditorMode>,
    pub text_mode: Cell<bool>,
    pub status_bar: Slot<Widget>,
    pub line_ending: Cell<Option<&'static str>>, // None: unknown
    pub final_break: Cell<Option<&'static str>>, // None: unknown
    pub view_insert: Slot<TextMark>,
    pub view_bound: Slot<TextMark>,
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
    pub right_orient: Cell<gtk4::Orientation>,
    pub main_frac: Cell<f64>,
    pub right_frac: Cell<f64>,
    pub editor_frac: Cell<f64>,
    pub base_dir: Bytes,
    pub expanded_paths: RefCell<HashSet<Vec<u8>>>,
    pub selected_path: Bytes,
    pub show_hidden: Cell<bool>,
    pub sidebar_view: Cell<SidebarView>,
    pub sort_mode: Cell<SortMode>,
    pub notebook_page: Cell<i32>,
    pub editors: RefCell<Vec<Tab>>,
    pub editor_panel: Held<Widget>,
    pub render_raw: Cell<bool>,
    pub preview_tagbar: Cell<bool>,
    pub preview_minimap: Cell<bool>,
    pub remote_id: Bytes,
    pub help_page: Held<Widget>,
    pub sysmon_page: Held<Widget>,
    pub diagnostics_page: Held<Widget>,
    pub welcome_page: Held<Widget>,
    pub disk_usage_page: Held<Widget>,
    pub refs_page: Held<Widget>,
    pub build_page: Held<Widget>,
    pub problems_page: Held<Widget>,
    pub deep_search_page: Held<Widget>,
    pub debug_page: Held<Widget>,
    pub browser_pages: PageList<Widget>,
    pub launcher_pages: PageList<Widget>,
    pub canvas_pages: PageList<Widget>,
    pub video_pages: PageList<Widget>,
    pub ipynb_pages: PageList<Widget>,
    pub diff_pages: PageList<Widget>,
    pub game_pages: PageList<Widget>,
    pub games_unlocked: Cell<bool>,
    /// The states of modules for this workspace
    pub ext: Ext,
}

/// A Deep Search asked by another tab (AppEvent::RunDeepSearch): the files
/// below folder within the criteria given
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeepSearchRequest {
    pub folder: Option<Vec<u8>>,
    pub extensions: Option<String>,
    pub min_size: Option<String>,
    pub max_size: Option<String>,
    pub after: Option<String>,
    pub before: Option<String>,
    pub exclude: Option<String>,
}

/// The explorer panel: the folder shown and how
#[derive(Default)]
pub struct Explorer {
    pub base_dir: Bytes,
    pub start_dir: Bytes,
    /// the ExplorerTree
    pub tree: Slot<Object>,
    pub tree_view: Slot<Widget>,
    pub selection_changed_id: RefCell<Option<gtk4::glib::SignalHandlerId>>,
    pub panel: Slot<Widget>,
    pub show_hidden: Cell<bool>,
    pub view: Cell<SidebarView>,
    pub sort_mode: Cell<SortMode>,
    pub expanded_paths: ExpandedPaths,
    pub cancellable: Held<Cancellable>,
    pub scan_pending: Cell<bool>,
    pub remote_id: Bytes,
    /// The states of its modules
    pub ext: Ext,
}

/// The preview panel
#[derive(Default)]
pub struct Preview {
    pub panel: Slot<Widget>,
    pub stack: Slot<gtk4::Stack>,
    pub buffer: Slot<TextBuffer>,
    pub text_view: Slot<gtk4::TextView>,
    pub minimap: Slot<Widget>,
    pub cancellable: Held<Cancellable>,
    pub file_dirty: Cell<bool>,
    /// The states of its modules
    pub ext: Ext,
}

/// The editor panel and the files open for editing in the workspace shown
#[derive(Default)]
pub struct Editors {
    pub panel: Slot<Widget>,
    pub paned: Slot<gtk4::Paned>,
    pub notebook: Slot<gtk4::Notebook>,
    pub dedicated: Cell<bool>,
    pub tabs: RefCell<Vec<Tab>>,
    /// The tab focused last (dead once closed)
    pub last_focused_tab: RefCell<Weak<EditorTab>>,
    pub default_mode: Cell<EditorMode>,
    pub tagbar_width: Cell<i32>,
}

/// The workspaces; what the one shown holds is in the other domains
#[derive(Default)]
pub struct Workspaces {
    pub layouts: [VirtualLayout; MAX_VIRTUAL_LAYOUTS],
    pub count: Cell<i32>,
    pub current: Cell<i32>,
    pub switching: Cell<bool>,
    pub button: Slot<Widget>,
    /// The states of its modules
    pub ext: Ext,
}

/// The window and its large parts
#[derive(Default)]
pub struct Frame {
    pub window: Slot<Window>,
    pub main_loop: Held<MainLoop>,
    pub hbox: Slot<Widget>,
    pub main_paned: Slot<gtk4::Paned>,
    pub right_paned: Slot<gtk4::Paned>,
    pub notebook: Slot<gtk4::Notebook>,
    pub terminal: Slot<Widget>,
    pub help_window: Slot<Widget>,
    /// The states of its modules
    pub ext: Ext,
}

/// The pages of the notebook made once, and the lists of the others
#[derive(Default)]
pub struct Pages {
    pub debug: Slot<Widget>,
    pub debug_session: Slot<Widget>,
    pub debug_parked: Held<Widget>,
    pub refs: Slot<Widget>,
    pub search: Slot<Widget>,
    pub problems: Slot<Widget>,
    pub build: Slot<Widget>,
    pub help: Slot<Widget>,
    pub sysmon: Slot<Widget>,
    pub diagnostics: Slot<Widget>,
    pub welcome: Slot<Widget>,
    pub disk_usage: Slot<Widget>,
    pub deep_search: Slot<Widget>,
    pub canvas: PageList<Widget>,
    pub video: PageList<Widget>,
    pub ipynb: PageList<Widget>,
    pub diff: PageList<Widget>,
}

/// What an event asks for (app_events), set by who emits it and taken by who answers
#[derive(Default)]
pub struct Requests {
    pub session_save: Cell<i32>,
    pub session_open: Bytes,
    pub deep_search_open: Bytes,
    pub deep_search: RefCell<Option<DeepSearchRequest>>,
    pub bookmark_target: Bytes,
    pub bookmark_name: Bytes,
    pub preview_path: Bytes,
    pub preview_line: Cell<i32>,
    pub edit_path: Bytes,
    pub latex_saved: Bytes,
}

/// The keys of a sequence typed in a list or a panel
#[derive(Default)]
pub struct NavKeys {
    pub prefix: Cell<NavPrefix>,
    pub recenter_step: Cell<i32>,
}

/// The hidden games
#[derive(Default)]
pub struct GameMode {
    pub unlocked: Cell<bool>,
    pub just_unlocked: Cell<bool>,
}

/// AppData: the shared application state, by domain. A function that needs one
/// domain is a method of it, or takes it, rather than the whole App
pub struct AppData {
    pub explorer: Explorer,
    pub preview: Preview,
    pub editors: Editors,
    pub workspaces: Workspaces,
    pub frame: Frame,
    pub pages: Pages,
    pub requests: Requests,
    pub nav: NavKeys,
    pub games: GameMode,
    pub settings: Cell<Settings>,
    /// The states of the other modules, and the git state of the folder shown
    pub ext: Ext,
}

impl VirtualLayout {
    /// Exchange the contents of two workspaces, field by field (none may be
    /// borrowed, and other must not be self)
    pub fn swap(&self, other: &VirtualLayout) {
        // Destructured whole: a new field cannot be forgotten
        let VirtualLayout {
            files_vis,
            preview_vis,
            term_vis,
            editor_dedicated,
            editor_first,
            right_orient,
            main_frac,
            right_frac,
            editor_frac,
            base_dir,
            expanded_paths,
            selected_path,
            show_hidden,
            sidebar_view,
            sort_mode,
            notebook_page,
            editors,
            editor_panel,
            render_raw,
            preview_tagbar,
            preview_minimap,
            remote_id,
            help_page,
            sysmon_page,
            diagnostics_page,
            welcome_page,
            disk_usage_page,
            refs_page,
            build_page,
            problems_page,
            deep_search_page,
            debug_page,
            browser_pages,
            launcher_pages,
            canvas_pages,
            video_pages,
            ipynb_pages,
            diff_pages,
            game_pages,
            games_unlocked,
            ext,
        } = self;
        files_vis.swap(&other.files_vis);
        preview_vis.swap(&other.preview_vis);
        term_vis.swap(&other.term_vis);
        editor_dedicated.swap(&other.editor_dedicated);
        editor_first.swap(&other.editor_first);
        right_orient.swap(&other.right_orient);
        main_frac.swap(&other.main_frac);
        right_frac.swap(&other.right_frac);
        editor_frac.swap(&other.editor_frac);
        base_dir.swap(&other.base_dir);
        expanded_paths.swap(&other.expanded_paths);
        selected_path.swap(&other.selected_path);
        show_hidden.swap(&other.show_hidden);
        sidebar_view.swap(&other.sidebar_view);
        sort_mode.swap(&other.sort_mode);
        notebook_page.swap(&other.notebook_page);
        editors.swap(&other.editors);
        editor_panel.swap(&other.editor_panel);
        render_raw.swap(&other.render_raw);
        preview_tagbar.swap(&other.preview_tagbar);
        preview_minimap.swap(&other.preview_minimap);
        remote_id.swap(&other.remote_id);
        help_page.swap(&other.help_page);
        sysmon_page.swap(&other.sysmon_page);
        diagnostics_page.swap(&other.diagnostics_page);
        welcome_page.swap(&other.welcome_page);
        disk_usage_page.swap(&other.disk_usage_page);
        refs_page.swap(&other.refs_page);
        build_page.swap(&other.build_page);
        problems_page.swap(&other.problems_page);
        deep_search_page.swap(&other.deep_search_page);
        debug_page.swap(&other.debug_page);
        browser_pages.swap(&other.browser_pages);
        launcher_pages.swap(&other.launcher_pages);
        canvas_pages.swap(&other.canvas_pages);
        video_pages.swap(&other.video_pages);
        ipynb_pages.swap(&other.ipynb_pages);
        diff_pages.swap(&other.diff_pages);
        game_pages.swap(&other.game_pages);
        games_unlocked.swap(&other.games_unlocked);
        ext.swap(&other.ext);
    }

    /// Back to the default, through a shared reference. The old values are
    /// dropped once every field has its default, in the fields' order
    pub fn reset(&self) {
        let old = VirtualLayout::default();
        self.swap(&old);
        drop(old);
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
            right_orient: Cell::new(gtk4::Orientation::Horizontal),
            main_frac: Cell::new(0.0),
            right_frac: Cell::new(0.0),
            editor_frac: Cell::new(0.0),
            base_dir: Bytes::default(),
            expanded_paths: Default::default(),
            selected_path: Bytes::default(),
            show_hidden: Cell::new(false),
            sidebar_view: Cell::new(SidebarView::Files),
            sort_mode: Cell::new(SortMode::Name),
            notebook_page: Cell::new(0),
            editors: Default::default(),
            editor_panel: Default::default(),
            render_raw: Cell::new(false),
            preview_tagbar: Cell::new(false),
            preview_minimap: Cell::new(false),
            remote_id: Bytes::default(),
            help_page: Default::default(),
            sysmon_page: Default::default(),
            diagnostics_page: Default::default(),
            welcome_page: Default::default(),
            disk_usage_page: Default::default(),
            refs_page: Default::default(),
            build_page: Default::default(),
            problems_page: Default::default(),
            deep_search_page: Default::default(),
            debug_page: Default::default(),
            browser_pages: Default::default(),
            launcher_pages: Default::default(),
            canvas_pages: Default::default(),
            video_pages: Default::default(),
            ipynb_pages: Default::default(),
            diff_pages: Default::default(),
            game_pages: Default::default(),
            games_unlocked: Cell::new(false),
            ext: Ext::default(),
        }
    }
}

impl Default for AppData {
    fn default() -> Self {
        AppData {
            explorer: Default::default(),
            preview: Default::default(),
            editors: Default::default(),
            workspaces: Default::default(),
            frame: Default::default(),
            pages: Default::default(),
            requests: Default::default(),
            nav: Default::default(),
            games: Default::default(),
            settings: Cell::new(Settings::ZERO),
            ext: Ext::default(),
        }
    }
}

/// The handle of the application's data: built once by AppData::new(),
/// never freed (main_app frees its members, in order, at exit)
pub type App = &'static AppData;

impl Preview {
    /// Cancel the task that fills the preview, if any
    pub fn cancel(&self) {
        if let Some(c) = self.cancellable.take() {
            c.cancel();
        }
    }

    /// The Cancellable of a new task, the one before cancelled
    pub fn new_cancellable(&self) -> Cancellable {
        self.cancel();
        let c = Cancellable::new();
        self.cancellable.set(Some(c.clone()));
        c
    }

    /// The task of cancellable is still the one that fills the preview
    pub fn is_current(&self, cancellable: &Cancellable) -> bool {
        !cancellable.is_cancelled() && self.cancellable.get().as_ref() == Some(cancellable)
    }

    /// The buffer of the preview's text view, there as long as the window
    pub fn shown_buffer(&self) -> TextBuffer {
        self.buffer.get().expect("the preview's buffer")
    }

    /// The preview's text view, there as long as the window
    pub fn shown_view(&self) -> gtk4::TextView {
        self.text_view.get().expect("the preview's text view")
    }
}

impl Workspaces {
    /// How many there are, and the index of the one shown
    pub fn counts(&self) -> (i32, i32) {
        (self.count.get(), self.current.get())
    }

    /// The layout of a workspace (0..count)
    pub fn at(&self, index: i32) -> &VirtualLayout {
        &self.layouts[index as usize]
    }
}

impl Frame {
    /// The widget of the window that has the focus
    pub fn focus(&self) -> Option<Widget> {
        self.window.get().and_then(|w| gtk4::prelude::GtkWindowExt::focus(&w))
    }
}

impl Editors {
    /// The tab focused last, None when none or closed
    pub fn last_focused(&self) -> Option<Tab> {
        self.last_focused_tab.borrow().upgrade()
    }
}

impl AppData {
    /// A new AppData, every field NULL, 0 or FALSE (as g_malloc0 gave),
    /// leaked: it lives as long as the program
    pub fn new() -> App {
        Box::leak(Box::default())
    }
}

/// An open editor tab: the lists of tabs own it, everything else is lent
/// it (&Tab) or keeps a Weak
pub type Tab = Rc<EditorTab>;

impl EditorTab {
    /// A new tab, every field NULL, 0 or false, owned by nobody yet: put it
    /// in a list of tabs (editors) or keep it alive through the Tab
    pub fn new_tab() -> Tab {
        Rc::new(EditorTab::default())
    }
}

impl AppData {
    /// The tabs of workspace i (a snapshot). Those of the workspace shown are
    /// in `editors.tabs`, its own list is empty until it is left: never read
    /// `workspaces.layouts[i].editors` alone to reach every open tab
    pub fn workspace_tabs(&self, i: usize) -> Vec<Tab> {
        let mut tabs = self.workspaces.layouts.get(i).map_or_else(Vec::new, |w| w.editors.borrow().clone());
        if usize::try_from(self.workspaces.current.get()) == Ok(i) {
            tabs.extend(self.editors.tabs.borrow().iter().cloned());
        }
        tabs
    }

    /// Whether a list of the application owns tab
    fn owns(&self, tab: &Tab) -> bool {
        let open = |l: &RefCell<Vec<Tab>>| l.borrow().iter().any(|t| Rc::ptr_eq(t, tab));
        open(&self.editors.tabs) || self.workspaces.layouts.iter().any(|w| open(&w.editors))
    }

    /// The tab focused last (None, or a tab no list owns: none)
    pub fn set_last_focused(&self, tab: Option<&Tab>) {
        *self.editors.last_focused_tab.borrow_mut() =
            tab.filter(|t| self.owns(t)).map_or_else(Weak::new, Rc::downgrade);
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
pub type AreaDescribe = std::rc::Rc<dyn Fn(&[u8]) -> Option<AreaFile>>;
/// Open a file of an area at a line and byte column (false: as a file)
pub type AreaOpen = std::rc::Rc<dyn Fn(&[u8], i32, i32) -> bool>;

/// A folder searched in its own way (the notes)
#[derive(Clone)]
pub struct SearchArea {
    pub exclude: &'static [u8],          // path_globs list of the files skipped
    pub xml_name: Option<&'static [u8]>, // its files shown without markup
    pub describe: Option<AreaDescribe>,
    pub open: Option<AreaOpen>,
}

impl AppData {
    /// Change the settings through f (a copy, then set back)
    pub fn settings_update(&self, f: impl FnOnce(&mut Settings)) {
        let mut s = self.settings.get();
        f(&mut s);
        self.settings.set(s);
    }
}
