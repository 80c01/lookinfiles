//! The main window of the entry point (src/main.c until its port): the
//! panels built and wired once AppData exists, the event subscriptions,
//! then the window presented. The only top-level window of the program:
//! every other prompt is an AppDialog drawn over its content.
//!
//! The widgets made here are gtk4-rs objects; AppData stays a raw pointer
//! (step 6), as do the handlers of the modules still on the C API, wired
//! through connect().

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
use crate::core::app_types::{AppData, App, app_static};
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
use crate::gtk_glue::borrow_c;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::translate::{IntoGlibPtr, ToGlibPtr};
use gtk4::prelude::*;
use gtk4::{glib, Orientation, PolicyType};
use std::cell::Cell;
use std::ffi::{c_int, c_void, CStr};
use std::rc::Rc;
use crate::core::app_events::{APP_EVENT_ADD_BOOKMARK, APP_EVENT_CHROME_CHANGED, APP_EVENT_CLOSE_TAB, APP_EVENT_DIAGNOSTICS_CHANGED, APP_EVENT_EDIT_PATH, APP_EVENT_FILES_CHANGED, APP_EVENT_FOCUS_NEXT_PANEL, APP_EVENT_FOCUS_PREV_PANEL, APP_EVENT_GIT_STATUS_CHANGED, APP_EVENT_LATEX_SAVED, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT, APP_EVENT_OPEN_SEARCH_BOOKMARK, APP_EVENT_OPEN_WORKSPACE_BOOKMARK, APP_EVENT_PREVIEW_LOCATION, APP_EVENT_PREVIEW_PATH, APP_EVENT_PREVIEW_STALE, APP_EVENT_QUIT, APP_EVENT_RUN_DEEP_SEARCH, APP_EVENT_SAVE_SEARCH_BOOKMARK, APP_EVENT_SAVE_WORKSPACE_BOOKMARK, APP_EVENT_SHOW_WELCOME, APP_EVENT_STATUS_CHANGED};

type Widget = gtk4::ffi::GtkWidget;
const FALSE: c_int = 0;

pub(crate) use crate::core::app_paths::APP_NAME;
use crate::core::app_paths::APP_ID;
/// APP_VERSION: the release version the Makefile passes (tools/version.sh),
/// else the one of core/app_paths.h (rust/lookin/build.rs)
pub(crate) const APP_VERSION: &str = env!("LOOKIN_APP_VERSION");

use crate::core::app_types::{PREVIEW_TEXT_PADDING_X, PREVIEW_TEXT_PADDING_Y, SORT_NAME,
                             TEXT_SCROLLBAR_CLEARANCE};


#[cfg(have_vte)]
use crate::terminal::terminal::terminal_init_in;
use crate::tasks::task_run::task_run_latex_saved;

/// g_signal_connect() of a C handler of a module still on the C API
///
/// # Safety
/// `object` is a live object, `handler` a C function of the signal's
/// signature taking `data` last.
unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) -> std::ffi::c_ulong {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0)
}

/// The raw pointer of a widget, for AppData and the C-shaped modules (no
/// reference: its parent holds it)
fn raw<W: IsA<gtk4::Widget>>(w: &W) -> *mut Widget {
    w.upcast_ref::<gtk4::Widget>().as_ptr()
}

fn subscribe(app: App, event: c_int, handler: AppEventHandler) {
    app_events_subscribe(app, event, Some(handler));
}

/// HEAD or files changed: re-read the committed versions behind the change bars
fn refresh_diff_gutters(_app: App) {
    diff_gutter::refresh_all();
}

fn expand(w: &impl IsA<gtk4::Widget>) {
    w.set_hexpand(true);
    w.set_vexpand(true);
}

fn named_scroll(name: &str) -> gtk4::ScrolledWindow {
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_widget_name(name);
    expand(&scroll);
    scroll
}

/// A notebook of editor tabs (the preview's or the dedicated panel's)
fn editor_tabs_notebook() -> gtk4::Notebook {
    let nb = gtk4::Notebook::new();
    expand(&nb);
    nb.set_scrollable(true);
    nb.set_group_name(Some("editor-tabs"));
    nb
}

/// A key controller of the capture phase calling a C handler of
/// key-pressed with app
///
/// # Safety
/// `handler` is a key-pressed handler taking the application last.
unsafe fn capture_keys(widget: &impl IsA<gtk4::Widget>, handler: *const (), app: App) {
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    connect(keys.as_ptr().cast(), c"key-pressed", handler, app.as_raw().cast());
    widget.add_controller(keys);
}

/// What lookin_main goes on with once the window is presented
pub(crate) struct MainWindow {
    pub app: App,
    pub window: gtk4::Window,
    pub tree_view: gtk4::Widget,
}

/// Build the window, AppData and every panel, wire them, then present the
/// window (lines of lookin_main from the main loop to gtk_window_present)
///
/// # Safety
/// GTK is initialized; called once, on the main thread.
pub(crate) unsafe fn main_window_build(win_width: c_int, win_height: c_int, start_dir: &[u8], default_editor_mode: c_int,
                                       prefs: &Settings, argv0: Option<&[u8]>) -> MainWindow {
    let main_loop = glib::MainLoop::new(None, false);

    let window = gtk4::Window::new();
    frame_watch::attach(&window); // LOOKIN_PROFILE: frame timings
    window.connect_destroy(glib::clone!(
        #[strong]
        main_loop,
        move |_| {
            if main_loop.is_running() {
                main_loop.quit();
            }
        }
    ));
    window.set_title(Some(&format!("{} {APP_VERSION}", APP_NAME.to_string_lossy())));
    gtk4::Window::set_default_icon_name(&APP_ID.to_string_lossy());
    window.set_default_size(win_width, win_height);

    // Left pane: explorer tree (files, bookmarks, notes, remote views)
    let explorer = explorer_tree_new();
    let tree_view = borrow_c(explorer_tree_get_widget(explorer)).clone();
    tree_view.set_widget_name("file-tree");

    let left_scroll = named_scroll("left-scroll");
    left_scroll.set_policy(PolicyType::Automatic, PolicyType::Automatic);
    left_scroll.set_child(Some(&tree_view));

    // Right pane: text viewer (read-only preview)
    #[cfg(have_gsv)]
    let text_view: gtk4::TextView = sourceview5::View::new().upcast();
    #[cfg(not(have_gsv))]
    let text_view = gtk4::TextView::new();
    text_view.set_editable(false);
    text_view.set_cursor_visible(false);
    text_view.set_left_margin(PREVIEW_TEXT_PADDING_X);
    text_view.set_right_margin(PREVIEW_TEXT_PADDING_X + TEXT_SCROLLBAR_CLEARANCE);
    text_view.set_top_margin(PREVIEW_TEXT_PADDING_Y);
    text_view.set_bottom_margin(PREVIEW_TEXT_PADDING_Y + TEXT_SCROLLBAR_CLEARANCE);

    diff_gutter::attach(&text_view, false);

    #[cfg(have_gsv)]
    if let Some(buffer) = text_view.buffer().downcast_ref::<sourceview5::Buffer>() {
        use sourceview5::prelude::*;
        buffer.set_highlight_syntax(true);
    }
    let right_scroll = named_scroll("right-scroll");
    right_scroll.set_policy(PolicyType::Automatic, PolicyType::Automatic);
    right_scroll.set_child(Some(&text_view));

    // Viewer zone: notebook (page 0 is preview stack, additional pages are editor tabs)
    let preview_stack = gtk4::Stack::new();
    preview_stack.set_widget_name("preview-stack");
    expand(&preview_stack);
    // Filled once AppData exists: column line, minimap and tagbar around the text
    let text_page = gtk4::Box::new(Orientation::Horizontal, 0);
    preview_stack.add_named(&text_page, Some("text"));

    let notebook = editor_tabs_notebook();
    let preview_page = borrow_c(preview_busy_wrap(raw(&preview_stack))).clone();
    notebook.append_page(&preview_page,
                         Some(&icon_label(c"document-print-preview", Some(&crate::gettext::tr("Preview")))));

    // Preview panel: notebook, its search bar below it
    let viewer_row = gtk4::Box::new(Orientation::Horizontal, 0);
    expand(&viewer_row);
    viewer_row.append(&notebook);
    let viewer_box = gtk4::Box::new(Orientation::Vertical, 0);
    viewer_box.set_widget_name("viewer-box");
    expand(&viewer_box);
    viewer_box.append(&viewer_row);

    // Dedicated editor panel (when tabs moved right of preview)
    let editor_notebook = editor_tabs_notebook();
    editor_notebook.set_widget_name("editor-notebook");

    let editor_box = gtk4::Box::new(Orientation::Vertical, 0);
    editor_box.set_widget_name("editor-panel");
    expand(&editor_box);
    editor_box.set_size_request(150, -1);
    editor_box.append(&editor_notebook);
    editor_box.set_visible(false);

    let editor_paned = gtk4::Paned::new(Orientation::Horizontal);
    editor_paned.set_widget_name("editor-paned");
    expand(&editor_paned);
    editor_paned.set_start_child(Some(&viewer_box));
    editor_paned.set_resize_start_child(true);
    editor_paned.set_shrink_start_child(true);
    editor_paned.set_end_child(Some(&editor_box));
    editor_paned.set_resize_end_child(true);
    editor_paned.set_shrink_end_child(true);
    viewer_box.set_size_request(150, -1);

    // Terminal panel container
    let term_scroll = gtk4::ScrolledWindow::new();
    term_scroll.set_widget_name("term-scroll");
    expand(&term_scroll);
    #[cfg(have_vte)]
    term_scroll.set_policy(PolicyType::Never, PolicyType::Never);
    #[cfg(not(have_vte))]
    term_scroll.set_policy(PolicyType::Automatic, PolicyType::Automatic);
    term_scroll.set_visible(false);
    #[cfg(not(have_vte))]
    {
        let term_stub = gtk4::Label::new(Some(
            &crate::gettext::tr("Terminal panel disabled:\ninstall libvte-2.91-gtk4-dev then rebuild (make).").to_string_lossy()));
        term_stub.set_halign(gtk4::Align::Center);
        term_stub.set_valign(gtk4::Align::Center);
        term_scroll.set_child(Some(&term_stub));
    }

    profile::mark("base widgets");

    // Allocate and wire AppData
    let app = AppData::new_raw();

    // Event subscriptions: before any code can emit (see app_events.rs)
    subscribe(app_static(app), APP_EVENT_CHROME_CHANGED, topbar::update_path_label);
    subscribe(app_static(app), APP_EVENT_CHROME_CHANGED, deep_search_tab_sync_folder);
    subscribe(app_static(app), APP_EVENT_STATUS_CHANGED, update_status_bar);
    subscribe(app_static(app), APP_EVENT_PREVIEW_LOCATION, status_bar_show_location);
    subscribe(app_static(app), APP_EVENT_PREVIEW_PATH, preview_show_requested);
    subscribe(app_static(app), APP_EVENT_EDIT_PATH, editor_edit_requested);
    subscribe(app_static(app), APP_EVENT_STATUS_CHANGED, editor_modes_refresh_bars);
    subscribe(app_static(app), APP_EVENT_DIAGNOSTICS_CHANGED, code_problems_refresh);
    subscribe(app_static(app), APP_EVENT_CHROME_CHANGED, code_problems_folder_changed);
    subscribe(app_static(app), APP_EVENT_GIT_STATUS_CHANGED, editor_modes_refresh_git);
    subscribe(app_static(app), APP_EVENT_LAYOUT_CHANGED, workspace::workspace_save_current);
    subscribe(app_static(app), APP_EVENT_LAYOUT_CHANGED, layout_history::layout_history_on_change);
    subscribe(app_static(app), APP_EVENT_LAYOUT_REBUILT, workspace::workspace_apply_positions);
    subscribe(app_static(app), APP_EVENT_LAYOUT_REBUILT, layout_history::layout_history_on_change);
    subscribe(app_static(app), APP_EVENT_FILES_CHANGED, refresh_listing);
    subscribe(app_static(app), APP_EVENT_PREVIEW_STALE, viewer_reload_preview);
    subscribe(app_static(app), APP_EVENT_GIT_STATUS_CHANGED, refresh_git_status_in_place);
    subscribe(app_static(app), APP_EVENT_GIT_STATUS_CHANGED, refresh_diff_gutters);
    subscribe(app_static(app), APP_EVENT_FILES_CHANGED, refresh_diff_gutters);
    subscribe(app_static(app), APP_EVENT_FILES_CHANGED, themes_on_files_changed);
    subscribe(app_static(app), APP_EVENT_FILES_CHANGED, editor_watch_check_all);
    subscribe(app_static(app), APP_EVENT_GIT_STATUS_CHANGED, editor_watch_check_all);
    editor_modes_init_watch_hooks();
    subscribe(app_static(app), APP_EVENT_FOCUS_NEXT_PANEL, ui::focus_next_panel);
    subscribe(app_static(app), APP_EVENT_FOCUS_PREV_PANEL, ui::focus_prev_panel);
    subscribe(app_static(app), APP_EVENT_CLOSE_TAB, ui::close_shown_tab);
    subscribe(app_static(app), APP_EVENT_QUIT, ui::ui_quit);
    subscribe(app_static(app), APP_EVENT_LATEX_SAVED, task_run_latex_saved);
    subscribe(app_static(app), APP_EVENT_SAVE_WORKSPACE_BOOKMARK, session_bookmark::session_bookmark_save);
    subscribe(app_static(app), APP_EVENT_OPEN_WORKSPACE_BOOKMARK, session_bookmark::session_bookmark_open);
    subscribe(app_static(app), APP_EVENT_SAVE_SEARCH_BOOKMARK, deep_search_bookmark_save);
    subscribe(app_static(app), APP_EVENT_OPEN_SEARCH_BOOKMARK, deep_search_bookmark_open);
    subscribe(app_static(app), APP_EVENT_SHOW_WELCOME, welcome_tab_show);
    subscribe(app_static(app), APP_EVENT_RUN_DEEP_SEARCH, deep_search_request_run);
    subscribe(app_static(app), APP_EVENT_ADD_BOOKMARK, bookmarks_add_requested);
    (*app).window.set_ptr(window.as_ptr());
    (*app).main_loop = main_loop.into_glib_ptr(); // unreferenced by lookin_main
    (*app).buffer.set_ptr(text_view.buffer().as_ptr()); // held by the text view
    latex_sync_init(app_static(app));
    #[cfg(have_gsv)]
    crate::theme::text_style::vscode_scheme(&text_view.buffer(), &text_view);
    (*app).default_editor_mode.set(default_editor_mode);
    crate::chrome::preferences::preferences_apply_startup(app_static(app), prefs);
    (*app).base_dir.set(Some(start_dir));
    (*app).start_dir.set(Some(&crate::glib::canonicalize_filename(start_dir, None)));
    (*app).term_scroll.set_ptr(raw(&term_scroll));
    #[cfg(have_vte)]
    {
        terminal_init_in(app_static(app), Some(&term_scroll));
        profile::mark("terminal");
    }
    workspace::workspaces_init(app_static(app));
    // Held until the top bar holds it
    let ws_minimap_obj = crate::workspace::workspace_minimap::create_workspace_minimap(app_static(app));
    let layouts_btn = icon_button(c"view-grid", Some(&crate::gettext::tr("Workspace Layouts (Alt+L)")));
    layouts_btn.add_css_class("status-pill");
    // SAFETY (both buttons): the application, alive as long as its widgets
    layouts_btn.connect_clicked(move |_| layout_switcher::layout_switcher_show(app_static(app)));
    (*app).layouts_btn.set_ptr(raw(&layouts_btn));
    // Top-bar gear button
    let prefs_btn = icon_button(c"applications-system", Some(&crate::gettext::tr("Preferences (Ctrl+,)")));
    prefs_btn.add_css_class("status-pill");
    prefs_btn.connect_clicked(move |_| unsafe { crate::chrome::preferences::preferences_show(app_static(app), std::ptr::null()) });
    (*app).tree.set_ptr(explorer.cast());
    (*app).tree_view.set_ptr(raw(&tree_view));
    window.connect_is_active_notify(move |w| {
        if w.is_active() {
            fs_watch_git_changed(app_static(app));
            editor_watch_check_all(app_static(app));
        }
    });
    search_init(app_static(app));
    bookmarks_init(app_static(app));
    bookmarks_attach_context_menu(app_static(app));
    notes_init(app_static(app));
    notes_attach_context_menu(app_static(app));
    remote_mounts_cleanup_stale(); // mounts a crashed session left
    remote_init(app_static(app));
    remote_session_init(app_static(app), argv0); // ssh password prompts
    remote_attach_context_menu(app_static(app));
    games_init(app_static(app));
    files_menu_attach(app_static(app));
    orgmode_install_gtksourceview_spec();
    profile::mark("explorer views");
    let c_start = crate::glib::cstring(start_dir);
    populate_tree(app_static(app), c_start.as_ptr(), FALSE, SORT_NAME);
    profile::mark("tree");
    (*app).text_view.set_ptr(raw(&text_view));
    crate::gtk_glue::set_data_ptr(&text_view, c"app", app.cast());
    code_nav_attach_preview(app_static(app), Some(crate::editor::editor_modes::mode_message)); // Ctrl+Click in source previews
    latex_sync_attach_preview(app_static(app)); // Ctrl+Click in a LaTeX PDF
    let top_row = topbar::topbar_new(app_static(app), ws_minimap_obj.upcast_ref(), layouts_btn.upcast_ref(), prefs_btn.upcast_ref());
    // Left-aligned action widget inside preview notebook tab header: Split/Dock button
    notebook.set_action_widget(&topbar::topbar_split_button_new(app_static(app)), gtk4::PackType::Start);
    // Right end of the tab bars: the + button and its menu of new tabs
    new_tab_menu_attach(app_static(app), notebook.as_ptr());
    new_tab_menu_attach(app_static(app), editor_notebook.as_ptr());
    new_tab_menu_init();
    app_emit(app_static(app), APP_EVENT_CHROME_CHANGED);
    profile::mark("top bar");

    (*app).notebook.set_ptr(raw(&notebook));
    focus_route_attach_notebook(app_static(app), raw(&notebook));
    (*app).preview_stack.set_ptr(raw(&preview_stack));
    preview_busy_attach(app_static(app), raw(&preview_page));
    // Column line over code previews; minimap then headings beside the
    // text, as in editors
    let text_row = gtk4::Box::new(Orientation::Horizontal, 0);
    expand(&text_row);
    let wrapped = dir_preview_wrap(app_static(app), color_column::wrap(&right_scroll, &text_view).upcast_ref::<gtk4::Widget>());
    text_row.append(&wrapped);
    text_row.append(&*borrow_c(minimap_viewer_new(app_static(app))));
    let full = crate::gtk_glue::to_c(preview_full_wrap(app_static(app), text_row.upcast_ref()));
    text_page.append(&*borrow_c(preview_tagbar_wrap(app_static(app), full, raw(&text_view))));
    color_column::hide_on_change(&text_view);
    video_preview_init(app_static(app));
    audio_preview_init(app_static(app));
    git_tab_init(app_static(app));
    debug_init(app_static(app));
    profile::mark("media and git");
    editor_set_open_hook(Some(ipynb_tab_open)); // Jupyter notebooks: a tab of their own
    preview_source_use_for_images(); // pictures of remote documents: copies
    editor_session_set_page_hook(Some(video_tab_open_in)); // videos: restored as Video tabs
    for nb in [&notebook, &editor_notebook] {
        connect(nb.as_ptr().cast(), c"switch-page", on_editor_switch_page_changed as *const (), app.cast());
    }
    for nb in [&notebook, &editor_notebook] {
        connect(nb.as_ptr().cast(), c"page-reordered", on_notebook_page_reordered as *const (), app.cast());
    }
    editor_notebook_enable_tab_drop(app_static(app), raw(&notebook));
    editor_notebook_enable_tab_drop(app_static(app), raw(&editor_notebook));

    create_help_panel(window.as_ptr(), app_static(app));

    // Ctrl+Q and the other window keys (ui.rs)
    capture_keys(&window, ui::on_window_key_press as *const (), app_static(app));

    monitor_directory(app_static(app));

    (*app).selection_changed_id.set(connect((*app).tree.ptr().cast(), c"selection-changed", on_selection_changed as *const (), app.cast()));
    connect((*app).tree.ptr().cast(), c"row-toggled", on_tree_row_toggled as *const (), app.cast());
    connect((*app).tree.ptr().cast(), c"row-activated", on_row_activated as *const (), app.cast());

    capture_keys(&tree_view, on_tree_key_press as *const (), app_static(app));
    focus_route::mark_nav(&tree_view);

    let tree_focus_ctrl = gtk4::EventControllerFocus::new();
    // SAFETY: the application, alive as long as its widgets
    tree_focus_ctrl.connect_enter(move |_| viewer_explorer_focused(app_static(app)));
    tree_view.add_controller(tree_focus_ctrl);

    let tree_click_ctrl = gtk4::GestureClick::new();
    tree_click_ctrl.set_button(gtk4::gdk::BUTTON_PRIMARY);
    tree_click_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
    // The row selected when the button went down (its address, only compared)
    let pressed_row = Rc::new(Cell::new(0usize));
    tree_click_ctrl.connect_pressed(glib::clone!(
        #[strong]
        pressed_row,
        move |_, _, _, _| {
            // SAFETY: the application, alive as long as its widgets
            unsafe {
                if !(*app).tree_view.ptr().is_null() {
                    borrow_c((*app).tree_view.ptr()).grab_focus();
                }
                if !(*app).tree.ptr().is_null() {
                    pressed_row.set(explorer_tree_get_selected((*app).tree.ptr().cast()) as usize);
                }
            }
        }
    ));
    // A click on the row already selected changes no selection: bring the
    // preview back in front all the same
    tree_click_ctrl.connect_released(move |_, n_press, _, _| {
        // SAFETY: as above
        unsafe {
            let pressed = pressed_row.get();
            if n_press != 1 || (*app).tree.ptr().is_null() || pressed == 0 {
                return;
            }
            if explorer_tree_get_selected((*app).tree.ptr().cast()) as usize == pressed {
                viewer_show_preview_page(app_static(app));
            }
        }
    });
    tree_view.add_controller(tree_click_ctrl);

    capture_keys(&text_view, on_viewer_key_press as *const (), app_static(app));
    focus_route::mark_nav(&text_view);
    image_preview_attach_zoom(app_static(app), text_view.upcast_ref());
    image_preview_attach_menu(app_static(app), &text_view);
    preview_menu_attach(app_static(app));
    text_chunks_attach(app_static(app));

    let viewer_click_ctrl = gtk4::GestureClick::new();
    viewer_click_ctrl.set_button(gtk4::gdk::BUTTON_PRIMARY);
    viewer_click_ctrl.connect_pressed(move |_, n_press, x, y| {
        if !(n_press == 1 && preview_folding_click(app_static(app), x, y) != 0) {
            orgmode_handle_click(app_static(app), x, y);
        }
    });
    text_view.add_controller(viewer_click_ctrl);

    // Search bars at the bottom of the explorer and of the preview
    viewer_box.append(&*borrow_c(search_bar_new(app_static(app), true)));
    viewer_box.append(&create_preview_bar(app_static(app)));

    let left_vbox = gtk4::Box::new(Orientation::Vertical, 0);
    left_vbox.set_widget_name("left-sidebar");
    expand(&left_vbox);
    left_vbox.append(&*borrow_c(create_sidebar_header(app_static(app))));
    left_vbox.append(&left_scroll);
    left_vbox.append(&*borrow_c(search_bar_new(app_static(app), false)));
    left_vbox.append(&create_explorer_bar(app_static(app)));

    let main_paned = gtk4::Paned::new(Orientation::Horizontal);
    expand(&main_paned);
    main_paned.set_start_child(Some(&left_vbox));
    main_paned.set_resize_start_child(false);
    main_paned.set_shrink_start_child(true);
    left_vbox.set_size_request(80, -1);

    for p in [&main_paned, &editor_paned] {
        wire_paned_controllers(p, app_static(app));
    }
    ui::wire_focus_tracking(app_static(app));

    (*app).left_vbox.set_ptr(raw(&left_vbox));
    (*app).main_paned.set_ptr(raw(&main_paned));
    (*app).viewer_box.set_ptr(raw(&viewer_box));
    (*app).editor_paned.set_ptr(raw(&editor_paned));
    (*app).editor_box.set_ptr(raw(&editor_box));
    (*app).editor_notebook.set_ptr(raw(&editor_notebook));
    focus_route_attach_notebook(app_static(app), raw(&editor_notebook));
    (*app).editor_dedicated.set(false);
    ui::layout_build(app_static(app), gtk4::ffi::GTK_ORIENTATION_HORIZONTAL);
    app_emit(app_static(app), APP_EVENT_CHROME_CHANGED);

    // Overlay badge for pane resize dimensions feedback
    let overlay = gtk4::Overlay::new();
    expand(&overlay);
    overlay.set_child(Some(&main_paned));

    panels_size_popup_attach(app_static(app), overlay.to_glib_none().0);

    let workspace_hbox = gtk4::Box::new(Orientation::Horizontal, 0);
    expand(&workspace_hbox);
    workspace_hbox.append(&overlay);
    workspace_hbox.append(&*borrow_c((*app).help_window.ptr()));
    (*app).workspace_hbox.set_ptr(raw(&workspace_hbox));

    let outer_vbox = gtk4::Box::new(Orientation::Vertical, 0);
    outer_vbox.append(&top_row);
    outer_vbox.append(&workspace_hbox);
    app_emit(app_static(app), APP_EVENT_STATUS_CHANGED);

    // Dialogs are drawn over the window content, never in their own window
    let overlay = dialog::window_overlay_new(Some(outer_vbox.upcast_ref()));
    window.set_child(Some(&overlay));
    apply_panel_borders();
    profile::mark("window built");
    window.present();
    profile::mark("window presented");

    MainWindow { app: app_static(app), window, tree_view }
}
