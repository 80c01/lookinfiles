#ifndef APP_TYPES_H
#define APP_TYPES_H

#include <gtk/gtk.h>
#include <gio/gio.h>
#include <pango/pangocairo.h>
#include <string.h>
#include <sys/stat.h>
#include <glib/gstdio.h>
#include <ctype.h>

#include "explorer/explorer_tree.h"
#include "core/file_types.h"
#include "git/git_state.h"
#include "notes/note_types.h"
#include "core/settings_store.h"

#ifdef HAVE_BUILTIN_TERM
#include "terminal/term_widget.h" /* VTE API on the built-in terminal (Windows) */
#elif defined(HAVE_VTE)
#include <vte/vte.h>
#endif

#ifdef HAVE_GSV
/* Silence deprecated GTimeVal warnings inside library headers */
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wdeprecated-declarations"
#include <gtksourceview/gtksource.h>
#pragma GCC diagnostic pop
#include <gio/gio.h>
#endif

/* Sort modes cycled with 'o' */
enum { SORT_NAME, SORT_DATE, SORT_SIZE, SORT_EXT, SORT_COUNT };

/* Large file preview thresholds */
#define PREVIEW_THRESHOLD (512 * 1024)  /* above 512 KB: preview only */
#define PREVIEW_BYTES     (64 * 1024)   /* first 64 KB loaded */

/* Minimap width in pixels */
#define MINIMAP_WIDTH 110

/* Text viewer padding in pixels for text/code preview */
#define PREVIEW_TEXT_PADDING_X 10
#define PREVIEW_TEXT_PADDING_Y 6
/* Extra right / bottom margin so the overlay scrollbars (about 12 px wide when
 * hovered) never cover the end of a line or the last line of the file */
#define TEXT_SCROLLBAR_CLEARANCE 14

/* Sidebar explorer view mode */
enum {
    SIDEBAR_VIEW_FILES = 0,
    SIDEBAR_VIEW_BOOKMARKS,
    SIDEBAR_VIEW_NOTES,
    SIDEBAR_VIEW_REMOTE,
    SIDEBAR_VIEW_GAMES
};

/* Editor modes */
typedef enum {
    EDITOR_MODE_NOTEPAD = 0, /* Default simple editor */
    EDITOR_MODE_VIM,         /* Vim-like modal editor */
    EDITOR_MODE_EMACS,       /* Emacs-style editor */
    EDITOR_MODE_ORGMODE      /* Org-mode focused emacs style */
} EditorMode;

/* One open-for-editing file: a notebook tab in the viewer zone */
typedef struct {
    gchar* path;          /* absolute file path */
    gchar* name;          /* display name (file basename) */
    gboolean is_buffer;   /* TRUE if backing file is a buffer in ~/.config */
    GtkWidget* container; /* notebook page container (scroll + minimap) */
    GtkWidget* scroll;    /* scrolled window holding view */
    GtkWidget* view;      /* the editable text view */
    GtkWidget* window;    /* view and minimap, and in Vim mode their status
                           * line: Vim's window, beside the tagbar */
    GtkTextBuffer* buffer;
    GtkWidget* tab_label; /* tab title, with a bullet when unsaved */
    GtkWidget* minimap;   /* minimap_new_for_view() of view */
    struct Tagbar* tagbar; /* symbols beside the view (editor_tagbar.c), or NULL */
    GtkWidget* nb;        /* GtkNotebook containing this tab */
    struct AppData* app;  /* the application */
    EditorMode mode;      /* current editor mode */
    gboolean text_mode;   /* M-x text-mode: no Org-mode, even for a .org file */
    GtkWidget* status_bar; /* status line for this editor tab */
    gchar* status_text;   /* status message */
    struct EditorModeState* mode_state; /* mode-specific state (editor_modes_private.h) */
    const gchar* line_ending; /* "Unix (LF)"... detected at load (static) */
    const gchar* final_break; /* break the file ended with, kept out of the
                               * buffer and written back at save (static) */
    /* Cursor and selection of the view while another view of its buffer (a
     * split view) has them: the buffer has one cursor, given to the view in use */
    GtkTextMark* view_insert;
    GtkTextMark* view_bound;
    gboolean view_passive; /* another view of the buffer has its cursor */
    gboolean preview_paused; /* saves leave the preview of the file as it is */
} EditorTab;

/* Virtual workspace layout state (dynamic workspaces like Ubuntu) */
#define MAX_VIRTUAL_LAYOUTS 8

typedef struct {
    gboolean files_vis;
    gboolean preview_vis;
    gboolean term_vis;
    gboolean editor_dedicated;
    gboolean editor_first; /* editor panel left of the preview (editor_swap.h) */
    GtkOrientation right_orient;
    gdouble main_frac; /* explorer width / workspace width; 0: its default width
                        * (panels_explorer_default_width()), until laid out */
    gdouble right_frac;
    gdouble editor_frac;
    gchar* base_dir;
    GHashTable* expanded_paths;
    gchar* selected_path;
    gboolean show_hidden;
    gint sidebar_view;   /* SIDEBAR_VIEW_FILES / BOOKMARKS / NOTES */
    gint sort_mode;
    gint notebook_page;
    GList* editors;
    GtkWidget* editor_panel; /* dedicated editor panel content while another workspace is shown (owned ref) */
    gboolean render_raw;
    gboolean preview_tagbar;  /* the preview's tagbar shown in this workspace (preview_tagbar_wanted()) */
    gboolean preview_minimap; /* the preview's minimap shown in this workspace (minimap_viewer_enabled()) */
    gchar* remote_id;    /* ID of remote machine if workspace is connected to remote */
    ExplorerTreeState* tree_state; /* explorer rows while another workspace is shown (owned) */
    GitState* git_state;           /* git badges and counts while another workspace is shown (owned) */
    struct FolderHistory* dir_history; /* folders shown, for back / forward (private to nav_history.c) */
    struct LayoutHistory* layout_history; /* panel layouts shown, for back / forward (private to layout_history.c) */
    struct WsSearch* search_state; /* last search in files and its Search tab (project_search.c) */
    GtkWidget* help_page;          /* its Help tab while another workspace is shown (owned ref, help_guide.c) */
    GtkWidget* sysmon_page;        /* its System Monitor tab while another workspace is shown (owned ref, sysmon_tab.c) */
    GtkWidget* diagnostics_page;   /* its Diagnostics tab while another workspace is shown (owned ref, diagnostics_tab.c) */
    GtkWidget* welcome_page;       /* its Welcome tab while another workspace is shown (owned ref, welcome_tab.c) */
    GtkWidget* disk_usage_page;    /* its Disk Usage tab while another workspace is shown (owned ref, disk_usage_tab.c) */
    GtkWidget* refs_page;          /* its References tab while another workspace is shown (owned ref, code_refs.c) */
    GtkWidget* build_page;         /* its Build tab while another workspace is shown (owned ref, task_page.c) */
    GtkWidget* problems_page;      /* its Problems tab while another workspace is shown (owned ref, code_problems.c) */
    GtkWidget* deep_search_page;   /* its Deep Search tab while another workspace is shown (owned ref, deep_search_tab.c) */
    GtkWidget* debug_page;         /* its Debug tab while another workspace is shown (owned ref, debug_tab.c) */
    GPtrArray* browser_pages;      /* its browser tabs while another workspace is shown (owned refs, browser.rs) */
    GPtrArray* launcher_pages;     /* its Applications tabs of the preview notebook while another workspace is shown (owned refs, launcher_tab.c) */
    GPtrArray* canvas_pages;       /* its Canvas tabs of the preview notebook while another workspace is shown (owned refs, canvas_view.c) */
    GPtrArray* video_pages;        /* its Video tabs of the preview notebook while another workspace is shown (owned refs, video_tab.c) */
    GPtrArray* ipynb_pages;        /* its Jupyter notebook tabs of the preview notebook while another workspace is shown (owned refs, ipynb_tab.c) */
    GPtrArray* diff_pages;         /* its Diff tabs of the preview notebook while another workspace is shown (owned refs, diff_tab.c) */
    GPtrArray* game_pages;         /* its game tabs of the preview notebook while another workspace is shown (owned refs, games.c) */
    gboolean games_unlocked;       /* Game Mode unlocked in this workspace (Games view and its button) */
#ifdef HAVE_VTE
    struct TermWorkspace* term; /* its terminal panes, last focused pane and set-aside tabs (terminal.c) */
#endif
} VirtualLayout;

/* A Deep Search asked by another tab (APP_EVENT_RUN_DEEP_SEARCH): the
 * files below folder that meet the criteria, written as typed in the form
 * of the Deep Search tab (NULL: none), hidden entries included, on the
 * filesystem of the folder only */
typedef struct {
    const gchar* folder;
    const gchar* extensions; /* "c, h" */
    const gchar* min_size;   /* "1024" */
    const gchar* max_size;
    const gchar* after;      /* "7d" */
    const gchar* before;
    const gchar* exclude;    /* path_globs.h: "/build, /a/b.c" */
} DeepSearchRequest;

/* A folder searched in its own way (Ctrl+Shift+F on the Notes page): the
 * files never searched, the XML files of which only the text is searched,
 * and how the files of the results are shown and opened (describe: title
 * in bold, detail after it, icon_name a file name for its type icon; both
 * return FALSE to treat the file as a plain one). A static table. */
typedef struct {
    const gchar* exclude;  /* path_globs.h */
    const gchar* xml_name; /* files of this name: their text, not their markup */
    gboolean (*describe)(struct AppData* app, const gchar* path, gchar** title, gchar** detail, gchar** icon_name);
    gboolean (*open)(struct AppData* app, const gchar* path, gint line, gint column);
} SearchArea;

/* Shared application state */
typedef struct AppData {
    GtkTextBuffer* buffer;
    gchar* base_dir;
    gchar* start_dir;       /* directory opened at launch: new workspaces start there */
    ExplorerTree* tree;     /* explorer rows, selection and expansion (explorer_tree.h) */
    GtkWidget* tree_view;   /* the explorer GtkListView (explorer_tree_get_widget(tree)) */
    GtkWidget* text_view; /* right pane viewer (Alt+Left/Right cycling) */
    gulong selection_changed_id; /* preview handler on tree "selection-changed" (main.c), 0 = not connected */
    struct Search* search;  /* search bars and the open or last search (search.c), NULL before search_init() */
    struct TopBar* topbar;  /* top bar widgets (topbar.c), NULL before topbar_new() */
    GtkWidget* left_vbox;
    gboolean show_hidden; /* hidden files (dot-prefixed) */ /* bookmarks view active in explorer panel */
    gint sidebar_view;       /* SIDEBAR_VIEW_FILES / BOOKMARKS / NOTES */
    struct Bookmarks* bm;    /* bookmark tree and counters (bookmarks.c), NULL outside bookmarks_init() / bookmarks_free() */
    gint session_save_ws;       /* workspace to save on APP_EVENT_SAVE_WORKSPACE_BOOKMARK */
    gchar* session_open_target; /* saved-workspace target to open on APP_EVENT_OPEN_WORKSPACE_BOOKMARK */
    gchar* deep_search_open_target; /* saved-search target to open on APP_EVENT_OPEN_SEARCH_BOOKMARK */
    const DeepSearchRequest* deep_search_request; /* search to run on APP_EVENT_RUN_DEEP_SEARCH (borrowed while it runs) */
    gchar* bookmark_add_target; /* link to bookmark on APP_EVENT_ADD_BOOKMARK */
    gchar* bookmark_add_name;   /* its proposed name, or NULL */
    gchar* preview_request_path; /* file or folder to preview on APP_EVENT_PREVIEW_PATH (taken by the handler) */
    gint preview_request_line;   /* its line to open on (0-based), or -1 */
    gchar* edit_request_path;    /* file to open in an editor tab on APP_EVENT_EDIT_PATH (taken by the handler) */
    struct NotesManager* notes_mgr; /* notes and notebooks (notes.c) */
    struct AppEvents* events; /* subscriptions and app_notice() message (app_events.c) */
    gint sort_mode;       /* SORT_NAME / DATE / SIZE / EXT */
    gint nav_prefix;      /* NavPrefix (nav_keys.h): explorer / viewer prefix key waiting (gg, zz, C-x o) */
    gint nav_recenter_step; /* next Emacs C-l position: 0 center, 1 top, 2 bottom */
    struct PreviewState* preview_state; /* file shown, kind, raw view, zoom, page (preview_state.c), NULL until first set */
    struct TextChunks* text_chunks; /* large text loaded on scroll (text_chunks.c) */
    struct PreviewFull* preview_full; /* "Load Whole File" bar of the preview (preview_full.c) */
    struct PreviewBusy* preview_busy; /* "Rendering…" notice of the preview (preview_busy.c) */
    GHashTable* expanded_paths; /* set of full_path strings for expanded directories */

    /* File monitors & async I/O cancellation */
    struct FsWatch* fs_watch;          /* file monitors and pending refresh (fs_watch.c), NULL until first used */
    struct EditorWatch* editor_watch;  /* external-change watch of open editor tabs (editor_watch.c), NULL until first used */
    GitState* git_state;               /* git badges and upstream counts of base_dir (git_state.h, owned), or NULL */
    GCancellable* dir_cancellable;     /* active left-pane directory scan GTask */
    GCancellable* preview_cancellable; /* active right-pane preview GTask */
    gboolean file_dirty;         /* the preview must be read again (file changed, raw/rendered toggled) */

    /* Embedded terminal panel (Ctrl+T) */
    GtkWidget* term_scroll;
#ifdef HAVE_VTE
    struct Terminal* terminal; /* the panel's stack of per-workspace panes (terminal.c), NULL before terminal_init() */
#endif

    /* Editor tabs (double-click / Enter on a file in the list) */
    GtkWidget* notebook;        /* preview notebook (page 0 = read-only preview; page 1+ = docked tabs) */
    GtkWidget* editor_notebook; /* dedicated editor notebook (when editor tabs moved to dedicated panel) */
    GtkWidget* editor_box;      /* dedicated editor panel container beside the preview */
    GtkWidget* editor_paned;    /* resizable paned divider between preview_box and editor_box */
    gboolean editor_dedicated;  /* TRUE when editor tabs are in dedicated panel beside the preview */
    GList* editors;             /* EditorTab*, order matching tab order */
    EditorTab* last_focused_editor; /* last focused editor tab */
    struct CodeNav* code_nav;       /* code navigation state (code_nav.c), created on first use */
    struct CodeIntel* code_intel;   /* language servers (code_intel.c), created on first use */
    struct CodeDiag* code_diag;     /* diagnostics of the files (code_diag.c), created on first use */
    struct DebugSession* debug;     /* the debugger: session and breakpoints (debug_session.c) */
    GtkWidget* debug_page;          /* Debug page of the current workspace (debug_tab.c), or NULL */
    GtkWidget* debug_session_page;  /* the Debug page the session writes to, maybe of a hidden workspace (not owned) */
    GtkWidget* debug_parked_page;   /* that page while its tab is closed: reopened as it was (owned ref) */
    GtkWidget* refs_page;           /* References page of the preview notebook (code_refs.c), or NULL */
    GtkWidget* search_page;         /* Search page (text search results, code_refs.c), or NULL */
    GtkWidget* problems_page;       /* Problems page (LSP diagnostics, code_problems.c), or NULL */
    struct LatexBuild* latex_build; /* the PDF of LaTeX documents in the preview (latex_build.c), or NULL */
    gchar* latex_saved_path;        /* the .tex file of APP_EVENT_LATEX_SAVED (taken by the handler) */
    struct LatexSync* latex_sync;   /* PDF preview following a LaTeX source (latex_sync.c), or NULL */
    GtkWidget* build_page;          /* Build page (output and messages of a task, task_page.c), or NULL */
    struct TaskRun* task_run;       /* build and test tasks (task_run.c), or NULL */
    GPtrArray* canvas_pages;        /* Canvas tabs of every workspace (roots, not referenced; canvas_view.c), or NULL */
    GPtrArray* video_pages;         /* Video tabs of every workspace (roots, not referenced; video_tab.c), or NULL */
    GPtrArray* ipynb_pages;         /* Jupyter notebook tabs of every workspace (roots, not referenced; ipynb_tab.c), or NULL */
    GPtrArray* diff_pages;          /* Diff tabs of every workspace (roots, not referenced; diff_tab.c), or NULL */
    GtkWidget* help_page;           /* Help page (the user guide, help_guide.c), or NULL */
    GtkWidget* sysmon_page;         /* System Monitor page (sysmon_tab.c), or NULL */
    GtkWidget* diagnostics_page;    /* Diagnostics page (diagnostics_tab.c), or NULL */
    GtkWidget* welcome_page;        /* Welcome page (welcome_tab.c), or NULL */
    GtkWidget* disk_usage_page;     /* Disk Usage page (disk_usage_tab.c), or NULL */
    GtkWidget* deep_search_page;    /* Deep Search page (deep_search_tab.c), or NULL */

    /* Media previews */
    GtkWidget* preview_stack;   /* GtkStack: "text" (text_view), "video" (video_player), or "audio" (audio_player) */
    struct VideoPreview* video; /* video player state (video.c), NULL before video_preview_init() */
    struct AudioPreview* audio; /* audio player state (audio.c), NULL before audio_preview_init() */


    struct GitTab* git;           /* Git commits tab state (git_tab.c), NULL before git_tab_init() */
    /* Floating key-binding cheat sheet (toggled by '?') */
    GtkWidget* help_window;
    GtkWidget* workspace_hbox;

    /* Main window: 'f' toggles fullscreen */
    GtkWindow* window;
    GMainLoop* main_loop;

    /* Focused panel and split-handle drag (panels.c), NULL until first used */
    struct Panels* panels;

    /* Minimap right of the preview (minimap_viewer_new(), minimap.c), or NULL */
    GtkWidget* viewer_minimap;

    /* Layout of the viewer/terminal pair (Ctrl+Shift+L) */
    GtkWidget* viewer_box;   /* right pane content: viewer + minimap */
    GtkWidget* main_paned;   /* list | rest (fixed split) */
    GtkWidget* right_paned;  /* viewer | terminal (rebuilt on toggle) */

    /* Virtual workspace layouts & top-bar workspace minimap */
    VirtualLayout workspaces[MAX_VIRTUAL_LAYOUTS];
    gint num_workspaces;
    gint current_ws;
    gboolean switching_ws;
    gboolean dir_scan_pending;
    struct WorkspaceView* workspace_view; /* minimap and layout being applied (workspace.c), or NULL */
    struct LayoutHistoryState* layout_history_state; /* layout history timer & flags (layout_history.c) */
    GtkWidget* layouts_btn;       /* top-bar button: anchor of the Alt+L layout switcher */

    /* VS Code-style chrome: explorer panel header and bottom status bar */
    struct SidebarHeader* sidebar_header; /* explorer panel header widgets (sidebar.c), NULL before create_sidebar_header() */
    struct StatusBars* status_bars;       /* explorer, top-bar notice and preview bar widgets (status_bar.c), or NULL */
    gboolean game_mode_unlocked;      /* current workspace's Game Mode, unlocked via secret sequence in help panel */
    gboolean game_mode_just_unlocked; /* TRUE right after unlocking until next key, consumes trailing Enter */
    struct RemoteStore* remote_store; /* remote machines and their folders (remote_store.c), or NULL */
    gchar* current_remote_id;         /* active remote machine ID for the current workspace */
    struct OrgFold* org_fold;         /* folding of the Org preview (org_fold.c), NULL until first used */
    struct PreviewFolding* preview_folding; /* folds of structured previews (preview_folding.c), or NULL */
    struct PreviewLocation* preview_location; /* path at the cursor of data previews (preview_location.c), or NULL */
    struct PreviewSync* preview_sync; /* preview kept on the line edited (preview_sync.c), or NULL */
    EditorMode default_editor_mode; /* mode of new non-Org editor tabs (-e / --editor) */
    Settings settings;            /* settings.ini as loaded or saved (settings_store.h): line numbers,
                                   * wrap, color column, tagbars; the live mode is default_editor_mode */
    gint editor_tagbar_width;     /* tagbar width, shared by the tabs and the preview */
    struct PreviewTagbar* preview_tagbar_state; /* headings beside the preview (preview_tagbar.c), or NULL */
    struct FileUndo* file_undo;   /* last trash or move, for undo (file_moves.c) */
} AppData;

/* The layout of the Rust mirror of AppData, EditorTab and VirtualLayout
 * (rust/lookin/src/core/app_types.rs), checked by tests/test_app_types.c:
 * the offset of a field (-1: none) and its size (0: none), the size of a
 * structure and its number of fields (0: unknown structure) */
gssize app_types_rust_offset(const gchar* structure, const gchar* field);
gsize app_types_rust_field_size(const gchar* structure, const gchar* field);
gsize app_types_rust_size(const gchar* structure);
gsize app_types_rust_fields(const gchar* structure);

#endif /* APP_TYPES_H */
