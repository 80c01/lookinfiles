//! The main window of the entry point (src/main.c until its port): the
//! panels built and wired once AppData exists, the event subscriptions,
//! then the window presented. The only top-level window of the program:
//! every other prompt is an AppDialog drawn over its content.
//!
//! Written on the C API of GTK, as the C was.

use crate::chrome::ui;
use crate::workspace::workspace;
use crate::chrome::topbar;
use crate::workspace::{layout_history, layout_switcher, session_bookmark};
use crate::chrome::help::create_help_panel;
use crate::chrome::new_tab_menu::{new_tab_menu_attach, new_tab_menu_init};
use crate::chrome::sidebar::create_sidebar_header;
use crate::chrome::status_bar::{create_explorer_bar, create_preview_bar, status_bar_show_location, update_status_bar};
use crate::chrome::themes::themes_on_files_changed;
use crate::chrome::welcome_tab::welcome_tab_show;
use crate::code::code_nav::code_nav_attach_preview;
use crate::code::code_problems::{code_problems_folder_changed, code_problems_refresh};
use crate::core::app_events::{app_emit, app_events_subscribe, AppEventHandler};
use crate::core::app_types::AppData;
use crate::core::profile;
use crate::core::settings_store::Settings;
use crate::debug::debug_session::debug_init;
use crate::editor::editor::{editor_set_open_hook, on_editor_switch_page_changed};
use crate::editor::editor_modes::{
    editor_modes_init_watch_hooks, editor_modes_refresh_bars, editor_modes_refresh_git,
};
use crate::editor::editor_notebooks::{
    editor_notebook_enable_tab_drop, on_notebook_page_reordered,
};
use crate::editor::editor_request::editor_edit_requested;
use crate::editor::editor_session::editor_session_set_page_hook;
use crate::editor::editor_watch::editor_watch_check_all;
use crate::explorer::bookmarks::{bookmarks_add_requested, bookmarks_init};
use crate::explorer::bookmarks_menu::bookmarks_attach_context_menu;
use crate::explorer::explorer_keys::on_tree_key_press;
use crate::explorer::explorer_tree::{explorer_tree_get_selected, explorer_tree_get_widget, explorer_tree_new};
use crate::explorer::file_list::{on_tree_row_toggled, populate_tree, refresh_git_status_in_place};
use crate::explorer::file_list_nav::on_row_activated;
use crate::explorer::file_list_nav::refresh_listing;
use crate::explorer::files_menu::files_menu_attach;
use crate::explorer::fs_watch::{fs_watch_git_changed, monitor_directory};
use crate::explorer::remote_menu::remote_attach_context_menu;
use crate::explorer::remote_mounts::remote_mounts_cleanup_stale;
use crate::explorer::remote_session::remote_session_init;
use crate::explorer::remote_store::remote_init;
use crate::games::games::games_init;
use crate::git::git_tab::git_tab_init;
use crate::jupyter::ipynb_tab::ipynb_tab_open;
use crate::latex::latex_sync::{latex_sync_attach_preview, latex_sync_init};
use crate::media::audio::audio_preview_init;
use crate::media::image_preview::{image_preview_attach_menu, image_preview_attach_zoom};
use crate::media::video::video_preview_init;
use crate::media::video_tab::video_tab_open_in;
use crate::notes::notes::{notes_attach_context_menu, notes_init};
use crate::org::orgmode::{orgmode_handle_click, orgmode_install_gtksourceview_spec};
use crate::preview::dir_preview::dir_preview_wrap;
use crate::preview::preview_busy::{preview_busy_attach, preview_busy_wrap};
use crate::preview::preview_folding::preview_folding_click;
use crate::preview::preview_full::preview_full_wrap;
use crate::preview::preview_menu::preview_menu_attach;
use crate::preview::preview_show::preview_show_requested;
use crate::preview::preview_source::preview_source_use_for_images;
use crate::preview::preview_tagbar::preview_tagbar_wrap;
use crate::preview::text_chunks::text_chunks_attach;
use crate::preview::viewer::{
    on_selection_changed, on_viewer_key_press, viewer_explorer_focused, viewer_reload_preview, viewer_show_preview_page,
};
use crate::search::deep_search_bookmark::{deep_search_bookmark_open, deep_search_bookmark_save};
use crate::search::deep_search_request::deep_search_request_run;
use crate::search::deep_search_tab::deep_search_tab_sync_folder;
use crate::search::search::{search_bar_new, search_init};
use crate::theme::icons::{icon_button, icon_label};
use crate::theme::theme::apply_panel_borders;
use crate::widgets::color_column;
use crate::widgets::dialog;
use crate::widgets::diff_gutter;
use crate::widgets::focus_route::{self, focus_route_attach_notebook};
use crate::widgets::frame_watch;
use crate::widgets::minimap::minimap_viewer_new;
use crate::widgets::panels::{panels_size_popup_attach, wire_paned_controllers};
use gtk4::ffi as gtk;
use gtk4::prelude::*;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use crate::core::app_events::{APP_EVENT_ADD_BOOKMARK, APP_EVENT_CHROME_CHANGED, APP_EVENT_CLOSE_TAB, APP_EVENT_DIAGNOSTICS_CHANGED, APP_EVENT_EDIT_PATH, APP_EVENT_FILES_CHANGED, APP_EVENT_FOCUS_NEXT_PANEL, APP_EVENT_FOCUS_PREV_PANEL, APP_EVENT_GIT_STATUS_CHANGED, APP_EVENT_LATEX_SAVED, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT, APP_EVENT_OPEN_SEARCH_BOOKMARK, APP_EVENT_OPEN_WORKSPACE_BOOKMARK, APP_EVENT_PREVIEW_LOCATION, APP_EVENT_PREVIEW_PATH, APP_EVENT_PREVIEW_STALE, APP_EVENT_QUIT, APP_EVENT_RUN_DEEP_SEARCH, APP_EVENT_SAVE_SEARCH_BOOKMARK, APP_EVENT_SAVE_WORKSPACE_BOOKMARK, APP_EVENT_SHOW_WELCOME, APP_EVENT_STATUS_CHANGED};

type Widget = gtk::GtkWidget;
const TRUE: c_int = 1;
const FALSE: c_int = 0;

pub(crate) use crate::core::app_paths::APP_NAME;
use crate::core::app_paths::APP_ID;
/// APP_VERSION: the release version the Makefile passes (tools/version.sh),
/// else the one of core/app_paths.h (rust/lookin/build.rs)
pub(crate) const APP_VERSION: &str = env!("LOOKIN_APP_VERSION");

use crate::core::app_types::{PREVIEW_TEXT_PADDING_X, PREVIEW_TEXT_PADDING_Y, SORT_NAME,
                             TEXT_SCROLLBAR_CLEARANCE};
const GDK_BUTTON_PRIMARY: c_uint = gtk4::gdk::ffi::GDK_BUTTON_PRIMARY as c_uint;


#[cfg(have_vte)]
use crate::terminal::terminal::terminal_init;
use crate::tasks::task_run::task_run_latex_saved;

#[cfg(have_gsv)]
extern "C" {
    fn gtk_source_view_new() -> *mut Widget;
    fn gtk_source_buffer_set_highlight_syntax(buffer: *mut c_void, highlight: c_int);
}

/// g_signal_connect() of a handler of any signature
unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) -> std::ffi::c_ulong {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0)
}

/// g_signal_connect_swapped()
unsafe fn connect_swapped(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, gobject::G_CONNECT_SWAPPED);
}

unsafe fn subscribe(app: *mut AppData, event: c_int, handler: AppEventHandler) {
    app_events_subscribe(app, event, Some(handler));
}

unsafe extern "C" fn on_window_destroy(_widget: *mut Widget, data: *mut c_void) {
    let main_loop = data as *mut gffi::GMainLoop;
    if !main_loop.is_null() && gffi::g_main_loop_is_running(main_loop) != 0 {
        gffi::g_main_loop_quit(main_loop);
    }
}

unsafe extern "C" fn on_window_active_changed(object: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec,
                                              user_data: *mut c_void) {
    let app = user_data as *mut AppData;
    if !app.is_null() && gtk::gtk_window_is_active(object.cast()) != 0 {
        fs_watch_git_changed(app);
        editor_watch_check_all(app);
    }
}

unsafe extern "C" fn on_tree_click_pressed(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: f64, _y: f64,
                                           user_data: *mut c_void) {
    let app = user_data as *mut AppData;
    if !app.is_null() && !(*app).tree_view.is_null() {
        gtk::gtk_widget_grab_focus((*app).tree_view);
    }
    if !app.is_null() && !(*app).tree.is_null() {
        gobject::g_object_set_data(gesture.cast(), c"pressed-row".as_ptr(),
                                   explorer_tree_get_selected((*app).tree).cast());
    }
}

/// A click on the row already selected changes no selection: bring the
/// preview back in front all the same
unsafe extern "C" fn on_tree_click_released(gesture: *mut gtk::GtkGestureClick, n_press: c_int, _x: f64, _y: f64,
                                            user_data: *mut c_void) {
    let app = user_data as *mut AppData;
    let pressed = gobject::g_object_get_data(gesture.cast(), c"pressed-row".as_ptr());
    if n_press != 1 || app.is_null() || (*app).tree.is_null() || pressed.is_null() {
        return;
    }
    if explorer_tree_get_selected((*app).tree) as *mut c_void == pressed {
        viewer_show_preview_page(app);
    }
}

unsafe extern "C" fn on_viewer_click_pressed(_gesture: *mut gtk::GtkGestureClick, n_press: c_int, x: f64, y: f64,
                                             user_data: *mut c_void) {
    let app = user_data as *mut AppData;
    if !app.is_null() && !(n_press == 1 && preview_folding_click(app, x, y) != 0) {
        orgmode_handle_click(app, x, y);
    }
}

/// HEAD or files changed: re-read the committed versions behind the change bars
unsafe extern "C" fn refresh_diff_gutters(_app: *mut AppData) {
    diff_gutter::refresh_all();
}

/// Top-bar gear button
unsafe extern "C" fn on_preferences_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    crate::chrome::preferences::preferences_show(data as *mut AppData, std::ptr::null());
}

unsafe fn expand(w: *mut Widget) {
    gtk::gtk_widget_set_hexpand(w, TRUE);
    gtk::gtk_widget_set_vexpand(w, TRUE);
}

unsafe fn named_scroll(name: &CStr) -> *mut Widget {
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_widget_set_name(scroll, name.as_ptr());
    gtk::gtk_widget_set_vexpand(scroll, TRUE);
    gtk::gtk_widget_set_hexpand(scroll, TRUE);
    scroll
}

/// What lookin_main goes on with once the window is presented
pub(crate) struct MainWindow {
    pub app: *mut AppData,
    pub window: *mut Widget,
    pub tree_view: *mut Widget,
}

/// Build the window, AppData and every panel, wire them, then present the
/// window (lines of lookin_main from the main loop to gtk_window_present)
pub(crate) unsafe fn main_window_build(win_width: c_int, win_height: c_int, start_dir: *const c_char,
                                       default_editor_mode: c_int, prefs: *const Settings, argv0: *const c_char)
                                       -> MainWindow {
    let main_loop = gffi::g_main_loop_new(null_mut(), FALSE);

    let window = gtk::gtk_window_new();
    frame_watch::attach(&*crate::gtk_glue::borrow_c(window)); // LOOKIN_PROFILE: frame timings
    connect(window.cast(), c"destroy", on_window_destroy as *const (), main_loop.cast());
    let title = crate::glib::cstring(format!("{} {APP_VERSION}", APP_NAME.to_string_lossy()).as_bytes());
    gtk::gtk_window_set_title(window.cast(), title.as_ptr());
    gtk::gtk_window_set_default_icon_name(APP_ID.as_ptr());
    gtk::gtk_window_set_default_size(window.cast(), win_width, win_height);

    // Left pane: explorer tree (files, bookmarks, notes, remote views)
    let explorer = explorer_tree_new();
    let tree_view = explorer_tree_get_widget(explorer);
    gtk::gtk_widget_set_name(tree_view, c"file-tree".as_ptr());

    let left_scroll = named_scroll(c"left-scroll");
    gtk::gtk_scrolled_window_set_policy(left_scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(left_scroll.cast(), tree_view);

    // Right pane: text viewer (read-only preview)
    #[cfg(have_gsv)]
    let text_view = gtk_source_view_new();
    #[cfg(not(have_gsv))]
    let text_view = gtk::gtk_text_view_new();
    let tv = text_view as *mut gtk::GtkTextView;
    gtk::gtk_text_view_set_editable(tv, FALSE);
    gtk::gtk_text_view_set_cursor_visible(tv, FALSE);
    gtk::gtk_text_view_set_left_margin(tv, PREVIEW_TEXT_PADDING_X);
    gtk::gtk_text_view_set_right_margin(tv, PREVIEW_TEXT_PADDING_X + TEXT_SCROLLBAR_CLEARANCE);
    gtk::gtk_text_view_set_top_margin(tv, PREVIEW_TEXT_PADDING_Y);
    gtk::gtk_text_view_set_bottom_margin(tv, PREVIEW_TEXT_PADDING_Y + TEXT_SCROLLBAR_CLEARANCE);

    diff_gutter::attach(&crate::gtk_glue::borrow_c(text_view).clone().downcast::<gtk4::TextView>().expect("a GtkTextView"), false);

    #[cfg(have_gsv)]
    gtk_source_buffer_set_highlight_syntax(gtk::gtk_text_view_get_buffer(tv).cast(), TRUE);
    let right_scroll = named_scroll(c"right-scroll");
    gtk::gtk_scrolled_window_set_policy(right_scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(right_scroll.cast(), text_view);

    // Viewer zone: notebook (page 0 is preview stack, additional pages are editor tabs)
    let preview_stack = gtk::gtk_stack_new();
    gtk::gtk_widget_set_name(preview_stack, c"preview-stack".as_ptr());
    expand(preview_stack);
    // Filled once AppData exists: column line, minimap and tagbar around the text
    let text_page = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_stack_add_named(preview_stack.cast(), text_page, c"text".as_ptr());

    let notebook = gtk::gtk_notebook_new();
    expand(notebook);
    gtk::gtk_notebook_set_scrollable(notebook.cast(), TRUE);
    gtk::gtk_notebook_set_group_name(notebook.cast(), c"editor-tabs".as_ptr());
    let preview_page = preview_busy_wrap(preview_stack);
    gtk::gtk_notebook_append_page(notebook.cast(), preview_page,
                                  crate::gtk_glue::to_c(icon_label(c"document-print-preview", Some(&crate::gettext::tr("Preview")))));

    // Preview panel: notebook, its search bar below it
    let viewer_row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    expand(viewer_row);
    gtk::gtk_box_append(viewer_row.cast(), notebook);
    let viewer_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_name(viewer_box, c"viewer-box".as_ptr());
    expand(viewer_box);
    gtk::gtk_box_append(viewer_box.cast(), viewer_row);

    // Dedicated editor panel (when tabs moved right of preview)
    let editor_notebook = gtk::gtk_notebook_new();
    gtk::gtk_widget_set_name(editor_notebook, c"editor-notebook".as_ptr());
    expand(editor_notebook);
    gtk::gtk_notebook_set_scrollable(editor_notebook.cast(), TRUE);
    gtk::gtk_notebook_set_group_name(editor_notebook.cast(), c"editor-tabs".as_ptr());

    let editor_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_name(editor_box, c"editor-panel".as_ptr());
    expand(editor_box);
    gtk::gtk_widget_set_size_request(editor_box, 150, -1);
    gtk::gtk_box_append(editor_box.cast(), editor_notebook);
    gtk::gtk_widget_set_visible(editor_box, FALSE);

    let editor_paned = gtk::gtk_paned_new(gtk::GTK_ORIENTATION_HORIZONTAL);
    gtk::gtk_widget_set_name(editor_paned, c"editor-paned".as_ptr());
    expand(editor_paned);
    let ep = editor_paned as *mut gtk::GtkPaned;
    gtk::gtk_paned_set_start_child(ep, viewer_box);
    gtk::gtk_paned_set_resize_start_child(ep, TRUE);
    gtk::gtk_paned_set_shrink_start_child(ep, TRUE);
    gtk::gtk_paned_set_end_child(ep, editor_box);
    gtk::gtk_paned_set_resize_end_child(ep, TRUE);
    gtk::gtk_paned_set_shrink_end_child(ep, TRUE);
    gtk::gtk_widget_set_size_request(viewer_box, 150, -1);

    // Terminal panel container
    let term_scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_widget_set_name(term_scroll, c"term-scroll".as_ptr());
    expand(term_scroll);
    #[cfg(have_vte)]
    gtk::gtk_scrolled_window_set_policy(term_scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_NEVER);
    #[cfg(not(have_vte))]
    gtk::gtk_scrolled_window_set_policy(term_scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_widget_set_visible(term_scroll, FALSE);
    #[cfg(not(have_vte))]
    {
        let term_stub = gtk::gtk_label_new(
            crate::gettext::tr("Terminal panel disabled:\ninstall libvte-2.91-gtk4-dev then rebuild (make).").as_ptr());
        gtk::gtk_widget_set_halign(term_stub, gtk::GTK_ALIGN_CENTER);
        gtk::gtk_widget_set_valign(term_stub, gtk::GTK_ALIGN_CENTER);
        gtk::gtk_scrolled_window_set_child(term_scroll.cast(), term_stub);
    }

    profile::mark("base widgets");

    // Allocate and wire AppData
    let app = gffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;

    // Event subscriptions: before any code can emit (see app_events.rs)
    subscribe(app, APP_EVENT_CHROME_CHANGED, topbar::update_path_label);
    subscribe(app, APP_EVENT_CHROME_CHANGED, deep_search_tab_sync_folder);
    subscribe(app, APP_EVENT_STATUS_CHANGED, update_status_bar);
    subscribe(app, APP_EVENT_PREVIEW_LOCATION, status_bar_show_location);
    subscribe(app, APP_EVENT_PREVIEW_PATH, preview_show_requested);
    subscribe(app, APP_EVENT_EDIT_PATH, editor_edit_requested);
    subscribe(app, APP_EVENT_STATUS_CHANGED, editor_modes_refresh_bars);
    subscribe(app, APP_EVENT_DIAGNOSTICS_CHANGED, code_problems_refresh);
    subscribe(app, APP_EVENT_CHROME_CHANGED, code_problems_folder_changed);
    subscribe(app, APP_EVENT_GIT_STATUS_CHANGED, editor_modes_refresh_git);
    subscribe(app, APP_EVENT_LAYOUT_CHANGED, workspace::workspace_save_current);
    subscribe(app, APP_EVENT_LAYOUT_CHANGED, layout_history::layout_history_on_change);
    subscribe(app, APP_EVENT_LAYOUT_REBUILT, workspace::workspace_apply_positions);
    subscribe(app, APP_EVENT_LAYOUT_REBUILT, layout_history::layout_history_on_change);
    subscribe(app, APP_EVENT_FILES_CHANGED, refresh_listing);
    subscribe(app, APP_EVENT_PREVIEW_STALE, viewer_reload_preview);
    subscribe(app, APP_EVENT_GIT_STATUS_CHANGED, refresh_git_status_in_place);
    subscribe(app, APP_EVENT_GIT_STATUS_CHANGED, refresh_diff_gutters);
    subscribe(app, APP_EVENT_FILES_CHANGED, refresh_diff_gutters);
    subscribe(app, APP_EVENT_FILES_CHANGED, themes_on_files_changed);
    subscribe(app, APP_EVENT_FILES_CHANGED, editor_watch_check_all);
    subscribe(app, APP_EVENT_GIT_STATUS_CHANGED, editor_watch_check_all);
    editor_modes_init_watch_hooks();
    subscribe(app, APP_EVENT_FOCUS_NEXT_PANEL, ui::focus_next_panel);
    subscribe(app, APP_EVENT_FOCUS_PREV_PANEL, ui::focus_prev_panel);
    subscribe(app, APP_EVENT_CLOSE_TAB, ui::close_shown_tab);
    subscribe(app, APP_EVENT_QUIT, ui::ui_quit);
    subscribe(app, APP_EVENT_LATEX_SAVED, task_run_latex_saved);
    subscribe(app, APP_EVENT_SAVE_WORKSPACE_BOOKMARK, session_bookmark::session_bookmark_save);
    subscribe(app, APP_EVENT_OPEN_WORKSPACE_BOOKMARK, session_bookmark::session_bookmark_open);
    subscribe(app, APP_EVENT_SAVE_SEARCH_BOOKMARK, deep_search_bookmark_save);
    subscribe(app, APP_EVENT_OPEN_SEARCH_BOOKMARK, deep_search_bookmark_open);
    subscribe(app, APP_EVENT_SHOW_WELCOME, welcome_tab_show);
    subscribe(app, APP_EVENT_RUN_DEEP_SEARCH, deep_search_request_run);
    subscribe(app, APP_EVENT_ADD_BOOKMARK, bookmarks_add_requested);
    (*app).window = window.cast();
    (*app).main_loop = main_loop;
    (*app).buffer = gtk::gtk_text_view_get_buffer(tv);
    latex_sync_init(app);
    #[cfg(have_gsv)]
    crate::theme::text_style::vscode_scheme(
        &gtk4::glib::translate::from_glib_borrow::<_, gtk4::TextBuffer>((*app).buffer),
        &*crate::gtk_glue::borrow_c(text_view),
    );
    (*app).default_editor_mode = default_editor_mode;
    crate::chrome::preferences::preferences_apply_startup(app, prefs);
    (*app).base_dir = gffi::g_strdup(start_dir);
    (*app).start_dir = gffi::g_canonicalize_filename(start_dir, std::ptr::null());
    (*app).term_scroll = term_scroll;
    #[cfg(have_vte)]
    {
        terminal_init(app, term_scroll);
        profile::mark("terminal");
    }
    workspace::workspaces_init(app);
    // Held until the top bar holds it
    let ws_minimap_obj = crate::workspace::workspace_minimap::create_workspace_minimap(app);
    let layouts_btn = crate::gtk_glue::to_c(icon_button(c"view-grid", Some(&crate::gettext::tr("Workspace Layouts (Alt+L)"))));
    gtk::gtk_widget_add_css_class(layouts_btn, c"status-pill".as_ptr());
    connect_swapped(layouts_btn.cast(), c"clicked", layout_switcher::layout_switcher_show as *const (), app.cast());
    (*app).layouts_btn = layouts_btn;
    let prefs_btn = crate::gtk_glue::to_c(icon_button(c"applications-system", Some(&crate::gettext::tr("Preferences (Ctrl+,)"))));
    gtk::gtk_widget_add_css_class(prefs_btn, c"status-pill".as_ptr());
    connect(prefs_btn.cast(), c"clicked", on_preferences_clicked as *const (), app.cast());
    (*app).tree = explorer;
    (*app).tree_view = tree_view;
    (*app).expanded_paths = gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal),
                                                        Some(gffi::g_free), None);
    connect(window.cast(), c"notify::is-active", on_window_active_changed as *const (), app.cast());
    search_init(app);
    bookmarks_init(app);
    bookmarks_attach_context_menu(app);
    notes_init(app);
    notes_attach_context_menu(app);
    remote_mounts_cleanup_stale(); // mounts a crashed session left
    remote_init(app);
    remote_session_init(app, crate::glib::cstr(argv0)); // ssh password prompts
    remote_attach_context_menu(app);
    games_init(app);
    files_menu_attach(app);
    orgmode_install_gtksourceview_spec();
    profile::mark("explorer views");
    populate_tree(app, start_dir, FALSE, SORT_NAME);
    profile::mark("tree");
    (*app).text_view = text_view;
    gobject::g_object_set_data(text_view.cast(), c"app".as_ptr(), app.cast());
    code_nav_attach_preview(app, Some(crate::editor::editor_modes::mode_message)); // Ctrl+Click in source previews
    latex_sync_attach_preview(app); // Ctrl+Click in a LaTeX PDF
    let top_row_w = topbar::topbar_new(app, gtk4::prelude::Cast::upcast_ref(&ws_minimap_obj),
                                       &gtk4::glib::translate::from_glib_borrow::<_, gtk4::Widget>(layouts_btn),
                                       &gtk4::glib::translate::from_glib_borrow::<_, gtk4::Widget>(prefs_btn)); // held until appended
    let top_row = gtk4::prelude::ObjectType::as_ptr(&top_row_w);
    // Left-aligned action widget inside preview notebook tab header: Split/Dock button
    gtk::gtk_notebook_set_action_widget(notebook.cast(), gtk4::prelude::ObjectType::as_ptr(&topbar::topbar_split_button_new(app)), gtk::GTK_PACK_START);
    // Right end of the tab bars: the + button and its menu of new tabs
    new_tab_menu_attach(app, notebook.cast());
    new_tab_menu_attach(app, editor_notebook.cast());
    new_tab_menu_init();
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    profile::mark("top bar");

    (*app).notebook = notebook;
    focus_route_attach_notebook(app, notebook);
    (*app).preview_stack = preview_stack;
    preview_busy_attach(app, preview_page);
    // Column line over code previews; minimap then headings beside the
    // text, as in editors
    let text_row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    expand(text_row);
    let viewer_view = crate::gtk_glue::borrow_c(text_view).clone().downcast::<gtk4::TextView>().expect("a GtkTextView");
    let wrapped = dir_preview_wrap(app, color_column::wrap(&*crate::gtk_glue::borrow_c(right_scroll), &viewer_view).upcast_ref::<gtk4::Widget>());
    gtk::gtk_box_append(text_row.cast(), gtk4::glib::translate::ToGlibPtr::<*mut gtk::GtkWidget>::to_glib_none(gtk4::prelude::Cast::upcast_ref::<gtk4::Widget>(&wrapped)).0);
    gtk::gtk_box_append(text_row.cast(), minimap_viewer_new(app));
    gtk::gtk_box_append(text_page.cast(), preview_tagbar_wrap(app, crate::gtk_glue::to_c(preview_full_wrap(app, &crate::gtk_glue::borrow_c(text_row))), text_view));
    color_column::hide_on_change(&viewer_view);
    video_preview_init(app);
    audio_preview_init(app);
    git_tab_init(app);
    debug_init(app);
    profile::mark("media and git");
    editor_set_open_hook(Some(ipynb_tab_open)); // Jupyter notebooks: a tab of their own
    preview_source_use_for_images(); // pictures of remote documents: copies
    editor_session_set_page_hook(Some(video_tab_open_in)); // videos: restored as Video tabs
    connect(notebook.cast(), c"switch-page", on_editor_switch_page_changed as *const (), app.cast());
    connect(editor_notebook.cast(), c"switch-page", on_editor_switch_page_changed as *const (), app.cast());
    connect(notebook.cast(), c"page-reordered", on_notebook_page_reordered as *const (), app.cast());
    connect(editor_notebook.cast(), c"page-reordered", on_notebook_page_reordered as *const (), app.cast());
    editor_notebook_enable_tab_drop(app, notebook);
    editor_notebook_enable_tab_drop(app, editor_notebook);

    create_help_panel(window.cast(), app);

    let win_key_ctrl = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(win_key_ctrl, gtk::GTK_PHASE_CAPTURE);
    connect(win_key_ctrl.cast(), c"key-pressed", ui::on_window_key_press as *const (), app.cast());
    gtk::gtk_widget_add_controller(window, win_key_ctrl);

    monitor_directory(app);

    (*app).selection_changed_id = connect((*app).tree, c"selection-changed", on_selection_changed as *const (), app.cast());
    connect((*app).tree, c"row-toggled", on_tree_row_toggled as *const (), app.cast());
    connect((*app).tree, c"row-activated", on_row_activated as *const (), app.cast());

    let tree_key_ctrl = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(tree_key_ctrl, gtk::GTK_PHASE_CAPTURE);
    connect(tree_key_ctrl.cast(), c"key-pressed", on_tree_key_press as *const (), app.cast());
    gtk::gtk_widget_add_controller(tree_view, tree_key_ctrl);
    focus_route::mark_nav(&*crate::gtk_glue::borrow_c(tree_view));

    let tree_focus_ctrl = gtk::gtk_event_controller_focus_new();
    connect_swapped(tree_focus_ctrl.cast(), c"enter", viewer_explorer_focused as *const (), app.cast());
    gtk::gtk_widget_add_controller(tree_view, tree_focus_ctrl);

    let tree_click_ctrl = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(tree_click_ctrl.cast(), GDK_BUTTON_PRIMARY);
    gtk::gtk_event_controller_set_propagation_phase(tree_click_ctrl.cast(), gtk::GTK_PHASE_CAPTURE);
    connect(tree_click_ctrl.cast(), c"pressed", on_tree_click_pressed as *const (), app.cast());
    connect(tree_click_ctrl.cast(), c"released", on_tree_click_released as *const (), app.cast());
    gtk::gtk_widget_add_controller(tree_view, tree_click_ctrl.cast());

    let viewer_key_ctrl = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(viewer_key_ctrl, gtk::GTK_PHASE_CAPTURE);
    connect(viewer_key_ctrl.cast(), c"key-pressed", on_viewer_key_press as *const (), app.cast());
    gtk::gtk_widget_add_controller(text_view, viewer_key_ctrl);
    focus_route::mark_nav(&*crate::gtk_glue::borrow_c(text_view));
    {
        let view: gtk4::TextView = gtk4::glib::translate::from_glib_none(text_view.cast::<gtk::GtkTextView>());
        image_preview_attach_zoom(app, view.upcast_ref());
        image_preview_attach_menu(app, &view);
    }
    preview_menu_attach(app);
    text_chunks_attach(app);

    let viewer_click_ctrl = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(viewer_click_ctrl.cast(), GDK_BUTTON_PRIMARY);
    connect(viewer_click_ctrl.cast(), c"pressed", on_viewer_click_pressed as *const (), app.cast());
    gtk::gtk_widget_add_controller(text_view, viewer_click_ctrl.cast());

    // Search bars at the bottom of the explorer and of the preview
    gtk::gtk_box_append(viewer_box.cast(), search_bar_new(app, TRUE));
    gtk::gtk_box_append(viewer_box.cast(), gtk4::prelude::ObjectType::as_ptr(&create_preview_bar(app)));

    let left_vbox = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_name(left_vbox, c"left-sidebar".as_ptr());
    expand(left_vbox);
    gtk::gtk_box_append(left_vbox.cast(), create_sidebar_header(app));
    gtk::gtk_box_append(left_vbox.cast(), left_scroll);
    gtk::gtk_box_append(left_vbox.cast(), search_bar_new(app, FALSE));
    gtk::gtk_box_append(left_vbox.cast(), gtk4::prelude::ObjectType::as_ptr(&create_explorer_bar(app)));

    let main_paned = gtk::gtk_paned_new(gtk::GTK_ORIENTATION_HORIZONTAL);
    expand(main_paned);
    let mp = main_paned as *mut gtk::GtkPaned;
    gtk::gtk_paned_set_start_child(mp, left_vbox);
    gtk::gtk_paned_set_resize_start_child(mp, FALSE);
    gtk::gtk_paned_set_shrink_start_child(mp, TRUE);
    gtk::gtk_widget_set_size_request(left_vbox, 80, -1);

    for p in [main_paned, editor_paned] {
        let p = crate::gtk_glue::borrow_c(p).clone().downcast::<gtk4::Paned>().expect("a GtkPaned");
        wire_paned_controllers(&p, app);
    }
    ui::wire_focus_tracking(app);

    (*app).left_vbox = left_vbox;
    (*app).main_paned = main_paned;
    (*app).viewer_box = viewer_box;
    (*app).editor_paned = editor_paned;
    (*app).editor_box = editor_box;
    (*app).editor_notebook = editor_notebook;
    focus_route_attach_notebook(app, editor_notebook);
    (*app).editor_dedicated = FALSE;
    ui::layout_build(app, gtk::GTK_ORIENTATION_HORIZONTAL);
    app_emit(app, APP_EVENT_CHROME_CHANGED);

    // Overlay badge for pane resize dimensions feedback
    let overlay = gtk::gtk_overlay_new();
    expand(overlay);
    gtk::gtk_overlay_set_child(overlay.cast(), main_paned);

    panels_size_popup_attach(app, overlay.cast());

    let workspace_hbox = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    expand(workspace_hbox);
    gtk::gtk_box_append(workspace_hbox.cast(), overlay);
    gtk::gtk_box_append(workspace_hbox.cast(), (*app).help_window);
    (*app).workspace_hbox = workspace_hbox;

    let outer_vbox = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_box_append(outer_vbox.cast(), top_row);
    gtk::gtk_box_append(outer_vbox.cast(), workspace_hbox);
    app_emit(app, APP_EVENT_STATUS_CHANGED);

    // Dialogs are drawn over the window content, never in their own window
    let overlay = dialog::window_overlay_new(Some(&crate::gtk_glue::borrow_c(outer_vbox)));
    gtk::gtk_window_set_child(window.cast(), crate::gtk_glue::to_c(overlay));
    apply_panel_borders();
    profile::mark("window built");
    gtk::gtk_window_present(window.cast());
    profile::mark("window presented");

    MainWindow { app, window, tree_view }
}
