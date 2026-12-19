//! The viewer (preview/viewer.rs): its keys and scrolling, the preview
//! following the explorer's selection (rows without file content get a
//! summary, folders their overview, files their preview, viewer_text.rs).
//!
//! Written on the C API of GTK, as the C was (src/preview/viewer.c).

use crate::canvas::canvas_preview::canvas_preview_show;
use crate::chrome::help::toggle_help_panel;
use crate::core::app_events::{app_emit, APP_EVENT_CLOSE_TAB, APP_EVENT_FOCUS_NEXT_PANEL, APP_EVENT_FOCUS_PREV_PANEL,
                              APP_EVENT_LAYOUT_CHANGED, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{AppData, EditorTab};
use crate::core::file_types::{file_kind_is_media, file_kind_is_renderable};
use crate::core::path_kind::path_kind_lookup;
use crate::core::vfs::vfs_file_test;
use crate::editor::editor::{editor_open_dedicated, editor_open_file, editor_tab_write};
use crate::editor::editor_modes::editor_tab_label_update;
use crate::explorer::archive_tree::{archive_tree_is_entry, archive_tree_resolve};
use crate::explorer::bookmark_icons::bookmark_target_is_uri;
use crate::explorer::bookmarks::bookmarks_add_from_context;
use crate::explorer::explorer_row::{explorer_row_is, ExplorerRow};
use crate::explorer::explorer_tree::explorer_tree_get_selected;
use crate::explorer::file_list_nav::{toggle_bookmarks_view, toggle_notes_view};
use crate::explorer::fs_watch::monitor_file;
use crate::explorer::local_machine::{local_machine_disk, local_machine_is_current};
use crate::explorer::machine_containers::machine_containers_selected;
use crate::explorer::machine_disks::{machine_disks_find, machine_disks_selected_machine};
use crate::explorer::machine_wsl::machine_wsl_find;
use crate::explorer::nav_keys::{self, nav_keys_lookup};
use crate::explorer::remote_store::remote_find_by_id;
use crate::explorer::tree_nav::tree_nav_selected;
use crate::games::games::games_get_preview_summary;
use crate::gettext::tr;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::media::audio::audio_preview_toggle_play;
use crate::media::image_preview::image_preview_zoom_key;
use crate::media::image_utils::{image_from_data_uri, image_from_file};
use crate::media::inline_animation::inline_image;
use crate::media::video::{video_preview_seek_key, video_preview_toggle_play};
use crate::notes::note_types::note_type_from_filename;
use crate::org::orgmode::orgmode_handle_viewer_key;
use crate::preview::dir_preview::dir_preview_show;
use crate::preview::pdf::pdf_preview_jump;
use crate::preview::preview_folding::preview_folding_key;
use crate::preview::preview_full::{preview_full_path, preview_full_reset};
use crate::preview::preview_location::preview_location_key;
use crate::preview::preview_media::preview_media_leave_players;
use crate::preview::preview_state::{preview_state_from_editor, preview_state_kind, preview_state_name,
                                    preview_state_page, preview_state_pages, preview_state_path, preview_state_raw,
                                    preview_state_set_file, preview_state_set_page, preview_state_set_raw,
                                    preview_state_set_zoom};
use crate::preview::preview_summary::{preview_summary_container_info_lines, preview_summary_container_lines,
                                      preview_summary_disk_lines, preview_summary_local_lines,
                                      preview_summary_remote_disk_lines, preview_summary_remote_lines,
                                      preview_summary_to_text, preview_summary_wsl_lines, PreviewSummaryLines};
use crate::preview::preview_tagbar::preview_tagbar_key;
use crate::preview::summary_view::summary_view_render;
use crate::preview::text_chunks::text_chunks_stop;
use crate::preview::viewer_text::load_file_content;
use crate::search::search::{do_viewer_search, show_search};
use crate::theme::text_style::{apply_viewer_language, set_view_monospace, set_view_text_padding};
use crate::widgets::after_frame::{after_frame_cancel, after_frame_new, AfterFrame};
use crate::widgets::focus_route::{focus_route_preview_back, focus_route_step_tab};
use crate::widgets::panels::{app_nav_style, toggle_fullscreen};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

use crate::core::file_types::{FILE_KIND_AUDIO, FILE_KIND_VIDEO};
/// G_FILE_TEST_IS_DIR
const G_FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;
use crate::core::app_types::SIDEBAR_VIEW_GAMES;
use crate::core::path_kind::{PATH_KIND_DIR, PATH_KIND_FILE, PATH_KIND_UNKNOWN};
use crate::notes::note_types::NOTE_TYPE_CANVAS;
use crate::media::image_utils::FIT_IMAGE_MAX_WIDTH;

extern "C" {
    fn g_get_os_info(key: *const c_char) -> *mut c_char;
}

/// Scroll the viewer by lines (of the height of its first line)
///
/// # Safety
/// `app` the application's data, its text view set.
pub unsafe extern "C" fn viewer_scroll_lines(app: *mut AppData, lines: c_int) {
    let view = (*app).text_view.cast::<gtk::GtkTextView>();
    let adj = gtk::gtk_scrollable_get_vadjustment(view.cast());
    let mut first: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_start_iter((*app).buffer, &mut first);
    let mut rect = gdk::GdkRectangle { x: 0, y: 0, width: 0, height: 0 };
    gtk::gtk_text_view_get_iter_location(view, &first, &mut rect);
    let line_h = if rect.height > 0 { rect.height as f64 } else { 14.0 };
    gtk::gtk_adjustment_set_value(adj, gtk::gtk_adjustment_get_value(adj) + lines as f64 * line_h);
}

/// Scroll the viewer a page down (direction 1) or up (-1)
///
/// # Safety
/// `app` the application's data, its text view set.
pub unsafe extern "C" fn viewer_scroll_page(app: *mut AppData, direction: c_int) {
    let adj = gtk::gtk_scrollable_get_vadjustment((*app).text_view.cast());
    gtk::gtk_adjustment_set_value(adj, gtk::gtk_adjustment_get_value(adj)
                                  + direction as f64 * gtk::gtk_adjustment_get_page_size(adj));
}

/// Scroll the viewer to its top or its end
///
/// # Safety
/// `app` the application's data, its text view set.
pub unsafe extern "C" fn viewer_goto(app: *mut AppData, top: Gboolean) {
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    if top != FALSE {
        gtk::gtk_text_buffer_get_start_iter((*app).buffer, &mut it);
    } else {
        gtk::gtk_text_buffer_get_end_iter((*app).buffer, &mut it);
    }
    gtk::gtk_text_view_scroll_to_iter((*app).text_view.cast(), &mut it, 0.0, FALSE, 0.0,
                                      if top != FALSE { 0.0 } else { 1.0 });
}

/// Navigation keys of the global mode (nav_keys.rs) in the viewer
unsafe fn run_viewer_nav(app: *mut AppData, action: c_int) {
    match action {
        nav_keys::DOWN => viewer_scroll_lines(app, 1),
        nav_keys::UP => viewer_scroll_lines(app, -1),
        nav_keys::FIRST => viewer_goto(app, TRUE),
        nav_keys::LAST => viewer_goto(app, FALSE),
        nav_keys::PAGE_DOWN => viewer_scroll_page(app, 1),
        nav_keys::PAGE_UP => viewer_scroll_page(app, -1),
        nav_keys::SEARCH => show_search(app, TRUE, FALSE),
        nav_keys::SEARCH_BACKWARD => show_search(app, TRUE, TRUE),
        nav_keys::SEARCH_NEXT => do_viewer_search(app, 1),
        nav_keys::SEARCH_PREV => do_viewer_search(app, -1),
        nav_keys::PANEL_NEXT => app_emit(app, APP_EVENT_FOCUS_NEXT_PANEL),
        nav_keys::PANEL_PREV => app_emit(app, APP_EVENT_FOCUS_PREV_PANEL),
        nav_keys::TAB_CLOSE => app_emit(app, APP_EVENT_CLOSE_TAB),
        nav_keys::OPEN_DEDICATED | nav_keys::DISPLAY_DEDICATED => {
            // The previewed file, in the dedicated editor panel
            if !preview_state_path(app).is_null() && !preview_state_name(app).is_null() {
                let name = glib::g_strdup(preview_state_name(app));
                let full = glib::g_strdup(preview_state_path(app));
                let keep = if action == nav_keys::DISPLAY_DEDICATED { (*app).text_view } else { null_mut() };
                editor_open_dedicated(app, name, full, keep);
                glib::g_free(name.cast());
                glib::g_free(full.cast());
            }
        }
        nav_keys::TAB_NEXT => {
            focus_route_step_tab(app, (*app).notebook.cast(), 1, TRUE);
        }
        nav_keys::TAB_PREV => {
            focus_route_step_tab(app, (*app).notebook.cast(), -1, TRUE);
        }
        _ => {} // prefixes, cancel, row scrolling (explorer only)
    }
}

/// The viewer's keys
///
/// # Safety
/// `data` the application's data.
pub unsafe extern "C" fn on_viewer_key_press(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint,
                                             _keycode: c_uint, state: gdk::GdkModifierType, data: *mut c_void)
                                             -> Gboolean {
    let app = data.cast::<AppData>();
    let prefix = (*app).nav_prefix;

    // The key after C-x / Ctrl+W / M-g belongs to the prefix, whatever it is
    if prefix == nav_keys::PREFIX_CTRL_X || prefix == nav_keys::PREFIX_CTRL_W || prefix == nav_keys::PREFIX_META_G {
        let mut next = nav_keys::PREFIX_NONE;
        let action = nav_keys_lookup(app_nav_style(app), prefix, keyval, state, Some(&mut next));
        (*app).nav_prefix = next;
        run_viewer_nav(app, action);
        return TRUE;
    }

    if preview_tagbar_key(app, keyval, state) != FALSE {
        return TRUE;
    }

    if orgmode_handle_viewer_key(app, keyval, state) != FALSE || preview_folding_key(app, keyval, state) != FALSE
        || preview_location_key(app, keyval, state) != FALSE
    {
        return TRUE;
    }

    let plain = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK) == 0;
    if plain && image_preview_zoom_key(app, keyval) != FALSE {
        return TRUE;
    }

    let paging = keyval == gdk::GDK_KEY_Page_Down as c_uint || keyval == gdk::GDK_KEY_Page_Up as c_uint;
    // PgDn / PgUp step through PDF pages (Ctrl+PgDn / Ctrl+PgUp switch tabs)
    if paging && plain
        && pdf_preview_jump(app, if keyval == gdk::GDK_KEY_Page_Down as c_uint { 1 } else { -1 }) != FALSE
    {
        return TRUE;
    }
    // Paged previews (mailbox messages): PgDn / PgUp step through the pages
    let pages = preview_state_pages(app);
    if paging && pages > 0 && preview_state_raw(app) == FALSE && plain {
        let mut page = preview_state_page(app);
        if keyval == gdk::GDK_KEY_Page_Down as c_uint && page < pages {
            page += 1;
        } else if keyval == gdk::GDK_KEY_Page_Up as c_uint && page > 0 {
            page -= 1;
        }
        if page != preview_state_page(app) {
            preview_state_set_page(app, page, pages);
            viewer_reload_preview(app);
        }
        return TRUE;
    }

    // Video preview: Left / Right seek 5 s
    if (*app).nav_prefix == nav_keys::PREFIX_NONE && video_preview_seek_key(app, keyval, state) != FALSE {
        return TRUE;
    }

    let mut next = nav_keys::PREFIX_NONE;
    let action = nav_keys_lookup(app_nav_style(app), (*app).nav_prefix, keyval, state, Some(&mut next));
    (*app).nav_prefix = next;
    match action {
        nav_keys::NONE => {}
        nav_keys::FORWARD | nav_keys::BACKWARD => return FALSE, // the text view's own Left / Right
        _ => {
            run_viewer_nav(app, action);
            return TRUE;
        }
    }

    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    match keyval as i32 {
        gdk::GDK_KEY_d | gdk::GDK_KEY_D => {
            if ctrl {
                bookmarks_add_from_context(app);
                return TRUE;
            }
            FALSE
        }
        gdk::GDK_KEY_a | gdk::GDK_KEY_A => {
            if ctrl {
                toggle_bookmarks_view(app);
                return TRUE;
            }
            FALSE
        }
        gdk::GDK_KEY_u | gdk::GDK_KEY_U => {
            if ctrl {
                toggle_notes_view(app);
                return TRUE;
            }
            FALSE
        }
        gdk::GDK_KEY_f => {
            if ctrl {
                return FALSE;
            }
            toggle_fullscreen((*app).window);
            TRUE
        }
        gdk::GDK_KEY_p | gdk::GDK_KEY_P | gdk::GDK_KEY_space => {
            if !preview_state_name(app).is_null() && preview_state_raw(app) == FALSE {
                if preview_state_kind(app) == FILE_KIND_VIDEO {
                    video_preview_toggle_play(app);
                    return TRUE;
                } else if preview_state_kind(app) == FILE_KIND_AUDIO {
                    audio_preview_toggle_play(app);
                    return TRUE;
                }
            }
            FALSE
        }
        gdk::GDK_KEY_m | gdk::GDK_KEY_M => {
            if !preview_state_name(app).is_null() && file_kind_is_renderable(preview_state_kind(app)) {
                preview_state_set_raw(app, (preview_state_raw(app) == FALSE) as Gboolean);
                app_emit(app, APP_EVENT_LAYOUT_CHANGED);
                if !preview_state_path(app).is_null() {
                    load_file_content(app, preview_state_name(app), preview_state_path(app));
                }
                return TRUE;
            }
            FALSE
        }
        gdk::GDK_KEY_e | gdk::GDK_KEY_E => {
            if !preview_state_path(app).is_null() && !preview_state_name(app).is_null() {
                if vfs_file_test(crate::glib::cstr(preview_state_path(app)).unwrap_or_default(), G_FILE_TEST_IS_DIR) {
                    return FALSE;
                }
                if file_kind_is_media(preview_state_kind(app)) {
                    return FALSE;
                }
                editor_open_file(app, preview_state_name(app), preview_state_path(app));
                return TRUE;
            }
            FALSE
        }
        gdk::GDK_KEY_question => {
            if !ctrl {
                toggle_help_panel(app);
                return TRUE;
            }
            FALSE
        }
        gdk::GDK_KEY_Escape => {
            if !(*app).help_window.is_null() && gtk::gtk_widget_get_visible((*app).help_window) != FALSE {
                toggle_help_panel(app);
                return TRUE;
            }
            focus_route_preview_back(app)
        }
        _ => FALSE,
    }
}

thread_local! {
    /// Set while the preview re-renders the selected row: the current tab
    /// stays in front
    static RELOADING_SELECTION: Cell<bool> = const { Cell::new(false) };
    /// The preview follows a new selection once the explorer has drawn it:
    /// the row is highlighted at once, however long the preview takes to
    /// build, and rows passed over quickly (a held arrow key) are never
    /// previewed. The app, the row to preview (selected when scheduled, a
    /// reference), the explorer's next frame waited for.
    static PENDING_APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static PENDING_ROW: Cell<*mut ExplorerRow> = const { Cell::new(null_mut()) };
    static PENDING_WAIT: Cell<*mut AfterFrame> = const { Cell::new(null_mut()) };
}

/// Longest wait for the explorer's frame (window hidden: none comes)
const SELECTION_FRAME_WAIT_MS: c_uint = 50;

/// Show the selected row with the current page left in front
unsafe fn reload_selected_row(app: *mut AppData) {
    RELOADING_SELECTION.with(|r| r.set(true));
    show_selected_row(app);
    RELOADING_SELECTION.with(|r| r.set(false));
}

/// Re-render the file currently shown in the preview (APP_EVENT_PREVIEW_STALE)
///
/// # Safety
/// `app` the application's data.
pub unsafe extern "C" fn viewer_reload_preview(app: *mut AppData) {
    let path = preview_state_path(app);
    if path.is_null() {
        // A folder: its overview again (git counts, theme); other rows
        // without a file (notebook, trash, canvas note, bookmark folder):
        // their summary
        let row = tree_nav_selected(app);
        if !row.is_null() && *(*row).path != 0 {
            if explorer_row_is(row, c"dir".as_ptr()) != FALSE {
                dir_preview_show(app, (*row).name, (*row).path);
            } else {
                reload_selected_row(app);
            }
        }
        return;
    }
    let name = preview_state_name(app);
    let fallback = if name.is_null() { glib::g_path_get_basename(path) } else { null_mut() };
    load_file_content(app, if name.is_null() { fallback } else { name }, path);
    glib::g_free(fallback.cast());
}

/// A Canvas note's text summary with its pictures (![alt](url)) drawn
unsafe fn render_canvas_summary(app: *mut AppData, summary: *const c_char, canvas_dir: *const c_char) {
    let buffer = (*app).buffer;
    gtk::gtk_text_buffer_set_text(buffer, c"".as_ptr(), 0);
    if summary.is_null() || *summary == 0 {
        return;
    }
    let mut iter: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_start_iter(buffer, &mut iter);
    let insert = |iter: &mut gtk::GtkTextIter, from: *const c_char, len: c_int| {
        gtk::gtk_text_buffer_insert(buffer, iter, from, len);
    };

    let mut p = summary;
    while *p != 0 {
        let img = libc::strstr(p, c"![".as_ptr()) as *const c_char;
        if img.is_null() {
            insert(&mut iter, p, -1);
            break;
        }
        if img > p {
            insert(&mut iter, p, img.offset_from(p) as c_int);
        }
        let alt_end = libc::strchr(img.add(2), b']' as c_int) as *const c_char;
        if !alt_end.is_null() && *alt_end.add(1) == b'(' as c_char {
            let url_end = libc::strchr(alt_end.add(2), b')' as c_int) as *const c_char;
            if !url_end.is_null() {
                let raw_url = glib::g_strndup(alt_end.add(2), url_end.offset_from(alt_end.add(2)) as usize);
                let mut url = glib::g_strchomp(glib::g_strchug(raw_url)); // g_strstrip()
                if *url == b'<' as c_char {
                    url = url.add(1);
                    let closing = libc::strchr(url, b'>' as c_int);
                    if !closing.is_null() {
                        *closing = 0;
                    }
                }
                let data = CStr::from_ptr(url).to_bytes().starts_with(b"data:");
                let img_path = if glib::g_path_is_absolute(url) != FALSE {
                    glib::g_strdup(url)
                } else if !canvas_dir.is_null() {
                    glib::g_build_filename(canvas_dir, url, null::<c_char>())
                } else {
                    null_mut()
                };
                let mut pix = None;
                if !img_path.is_null() && !data && glib::g_file_test(img_path, glib::G_FILE_TEST_EXISTS) != FALSE {
                    pix = image_from_file(CStr::from_ptr(img_path).to_bytes(), FIT_IMAGE_MAX_WIDTH);
                } else if data {
                    pix = image_from_data_uri(CStr::from_ptr(url).to_bytes(), FIT_IMAGE_MAX_WIDTH);
                }
                if let Some(pix) = pix {
                    let view: gtk4::glib::translate::Borrowed<gtk4::TextView> =
                        gtk4::glib::translate::from_glib_borrow((*app).text_view.cast::<gtk::GtkTextView>());
                    let fit = inline_image(&pix, Some(&*view));
                    gtk::gtk_text_buffer_insert_paintable(buffer, &mut iter, gtk4::glib::object::ObjectType::as_ptr(&fit));
                } else {
                    insert(&mut iter, img, url_end.add(1).offset_from(img) as c_int);
                }
                glib::g_free(img_path.cast());
                glib::g_free(raw_url.cast());
                p = url_end.add(1);
                continue;
            }
        }
        insert(&mut iter, img, 2);
        p = img.add(2);
    }
}

unsafe fn pending_selection_clear() {
    let wait = PENDING_WAIT.with(|w| w.replace(null_mut()));
    after_frame_cancel(wait);
    let row = PENDING_ROW.with(|r| r.replace(null_mut()));
    if !row.is_null() {
        gobject::g_object_unref(row.cast());
    }
}

unsafe extern "C" fn run_pending_selection(_data: *mut c_void) -> Gboolean {
    PENDING_WAIT.with(|w| w.set(null_mut())); // freed after this run
    let app = PENDING_APP.with(|a| a.get());
    let row = PENDING_ROW.with(|r| r.replace(null_mut()));
    // Moved since without a preview (blocked handler) or view switched: the
    // preview is not this row's any more
    if !(*app).tree.is_null() && !row.is_null() && explorer_tree_get_selected((*app).tree) == row {
        show_selected_row(app);
    }
    if !row.is_null() {
        gobject::g_object_unref(row.cast());
    }
    glib::G_SOURCE_REMOVE
}

/// The explorer's selection changed: preview its row once the explorer has
/// drawn it
///
/// # Safety
/// `tree` the explorer's tree; `user_data` the application's data.
pub unsafe extern "C" fn on_selection_changed(tree: *mut c_void, user_data: *mut c_void) {
    let app = user_data.cast::<AppData>();
    let row = explorer_tree_get_selected(tree);
    crate::core::memory_trim::soon(); // the previous previews' memory, once browsing stops
    // A workspace switch previews its selection at once (it sets
    // switching_ws around it)
    if row.is_null() || (*app).switching_ws != FALSE {
        pending_selection_clear();
        show_selected_row(app);
        return;
    }
    PENDING_APP.with(|a| a.set(app));
    let old = PENDING_ROW.with(|r| r.get());
    if old != row {
        gobject::g_object_ref(row.cast());
        PENDING_ROW.with(|r| r.set(row));
        if !old.is_null() {
            gobject::g_object_unref(old.cast());
        }
    }
    if !PENDING_WAIT.with(|w| w.get()).is_null() {
        return; // already waiting: the latest row is previewed
    }
    let wait = after_frame_new((*app).tree_view, SELECTION_FRAME_WAIT_MS, Some(run_pending_selection), null_mut(),
                               None);
    PENDING_WAIT.with(|w| w.set(wait));
    if wait.is_null() {
        pending_selection_clear(); // explorer not realized: preview now
        show_selected_row(app);
    }
}

/// The explorer got the focus back: the preview follows its row again if
/// the editor had taken it
///
/// # Safety
/// `app` the application's data.
pub unsafe extern "C" fn viewer_explorer_focused(app: *mut AppData) {
    if preview_state_from_editor(app) == FALSE {
        return;
    }
    pending_selection_clear();
    reload_selected_row(app); // the editor's page stays in front
}

/// Which page is in front (docs/previews.md, "Which tab is in front"): the
/// user selecting a row, or clicking the selected one, brings the Preview
/// tab back in front of any page of its notebook (editor tab, Disk Usage,
/// System Monitor, Git...); a refresh (reloading_selection, blocked handler,
/// reveal_row_quietly) leaves the current page alone
unsafe fn bring_preview_forward(app: *mut AppData) {
    if !RELOADING_SELECTION.with(|r| r.get()) && !(*app).notebook.is_null() {
        gtk::gtk_notebook_set_current_page((*app).notebook.cast(), 0);
    }
}

/// Bring the Preview page in front (unless the selected row is re-rendered)
///
/// # Safety
/// `app` the application's data, or NULL.
pub unsafe extern "C" fn viewer_show_preview_page(app: *mut AppData) {
    if !app.is_null() {
        bring_preview_forward(app);
    }
}

unsafe fn is(s: *const c_char, what: &CStr) -> bool {
    glib::g_strcmp0(s, what.as_ptr()) == 0
}

/// Cancel the preview's work in progress
unsafe fn cancel_preview(app: *mut AppData) {
    if !(*app).preview_cancellable.is_null() {
        gtk4::gio::ffi::g_cancellable_cancel((*app).preview_cancellable);
        gobject::g_object_unref((*app).preview_cancellable.cast());
        (*app).preview_cancellable = null_mut();
    }
}

/// A row without file content: its summary lines (drawn by summary_view) or
/// text summary in the preview
unsafe fn show_summary(app: *mut AppData, summary: *const c_char, lines: Option<&PreviewSummaryLines>, canvas: bool,
                       full: *const c_char) {
    preview_media_leave_players(app);
    cancel_preview(app);
    if let Some(lines) = lines.filter(|_| !(*app).buffer.is_null()) {
        apply_viewer_language(app, null(), null());
        set_view_monospace((*app).text_view, FALSE);
        gtk::gtk_text_view_set_wrap_mode((*app).text_view.cast(), gtk::GTK_WRAP_WORD_CHAR);
        set_view_text_padding((*app).text_view);
        summary_view_render(&gtk4::glib::translate::from_glib_none((*app).text_view.cast::<gtk::GtkTextView>()), Some(lines));
    } else if !summary.is_null() && !(*app).buffer.is_null() {
        apply_viewer_language(app, null(), null());
        gtk::gtk_text_view_set_wrap_mode((*app).text_view.cast(), gtk::GTK_WRAP_NONE);
        set_view_text_padding((*app).text_view);
        set_view_monospace((*app).text_view, TRUE); // summary columns are space-aligned
        if canvas {
            // The page as the Canvas tab draws it; else the text summary
            // with its pictures
            if canvas_preview_show(app, full) != FALSE {
                gtk::gtk_text_buffer_set_text((*app).buffer, summary, -1);
            } else {
                render_canvas_summary(app, summary, full);
            }
        } else {
            gtk::gtk_text_buffer_set_text((*app).buffer, summary, -1);
        }
    }
    preview_state_set_file(app, null(), null());
    monitor_file(app, null());
    app_emit(app, APP_EVENT_STATUS_CHANGED);
}

/// The summary of a row without file content (games, remote machine,
/// notebook, bookmark folder, notes trash...): (text, lines), both NULL for
/// other rows
unsafe fn row_summary(app: *mut AppData, row: *mut ExplorerRow, type_: *const c_char, name: *const c_char,
                      full: *const c_char, canvas: bool) -> (*mut c_char, Option<PreviewSummaryLines>) {
    let mut summary: *mut c_char = null_mut();
    let mut lines: Option<PreviewSummaryLines> = None;
    if is(type_, c"game") || is(type_, c"game_folder") || (*app).sidebar_view == SIDEBAR_VIEW_GAMES {
        summary = games_get_preview_summary(row.cast());
    } else if is(type_, c"remote") || is(type_, c"remote_hint") {
        lines = preview_summary_remote_lines(remote_find_by_id(app, full));
    } else if is(type_, c"container") {
        let mut engine: *const c_char = null();
        let mut machine: *mut c_char = null_mut();
        let c = machine_containers_selected(app, &mut engine, &mut machine);
        lines = preview_summary_container_info_lines(crate::glib::cstr(engine), crate::glib::cstr(machine), c.as_ref());
        glib::g_free(machine.cast());
    } else if is(type_, c"container_hint") {
        summary = glib::g_strdup_printf(c"%s\n".as_ptr(), name);
    } else if is(type_, c"wsl_distro") {
        lines = preview_summary_wsl_lines(machine_wsl_find(full));
    } else if is(type_, c"remote_disk") {
        let id = machine_disks_selected_machine(app);
        let rm = remote_find_by_id(app, id);
        let machine = if rm.is_null() {
            null()
        } else if !(*rm).name.is_null() {
            (*rm).name as *const c_char
        } else {
            (*rm).host
        };
        lines = preview_summary_remote_disk_lines(crate::glib::cstr(machine), machine_disks_find(id, full).as_ref());
    } else if is(type_, c"local_machine") {
        let system = g_get_os_info(c"PRETTY_NAME".as_ptr());
        lines = Some(preview_summary_local_lines(crate::glib::cstr(glib::g_get_host_name()),
                                                 crate::glib::cstr(glib::g_get_user_name()),
                                                 crate::glib::cstr(glib::g_get_home_dir()), crate::glib::cstr(system),
                                                 local_machine_is_current(app) != FALSE));
        glib::g_free(system.cast());
    } else if is(type_, c"disk") {
        lines = preview_summary_disk_lines(local_machine_disk(full).as_ref());
    } else {
        lines = preview_summary_container_lines(row.cast());
        if canvas {
            if let Some(l) = lines.take() {
                summary = crate::glib::strdup(&preview_summary_to_text(&l));
            }
        }
    }
    (summary, lines)
}

/// Preview the selected row now
unsafe fn show_selected_row(app: *mut AppData) {
    let row = explorer_tree_get_selected((*app).tree);
    if row.is_null() {
        return;
    }
    bring_preview_forward(app);
    if glib::g_strcmp0((*row).path, preview_state_path(app)) != 0 {
        text_chunks_stop(app); // another entry: no more chunks of the previous file
        preview_full_reset(app, preview_full_path((*row).path).as_deref());
    }

    let mut name = glib::g_strdup((*row).name);
    let type_ = glib::g_strdup((*row).type_);
    let mut full = glib::g_strdup((*row).path);
    let free_all = |name: *mut c_char, type_: *mut c_char, full: *mut c_char| {
        glib::g_free(name.cast());
        glib::g_free(type_.cast());
        glib::g_free(full.cast());
    };

    // Inside an archive: folders have no preview, files are previewed from
    // their extracted copy (extracted in the background on first selection)
    if archive_tree_is_entry(row) != FALSE {
        let cached = if explorer_row_is(row, c"arc_file".as_ptr()) != FALSE {
            archive_tree_resolve(app, row)
        } else {
            null_mut()
        };
        if cached.is_null() {
            free_all(name, type_, full);
            app_emit(app, APP_EVENT_STATUS_CHANGED);
            return;
        }
        glib::g_free(full.cast());
        full = cached;
    }

    // Rows without file content (games, remote machine, notebook, bookmark
    // folder, notes trash): show a text summary instead of keeping the
    // previous preview
    let no_content = ["remote", "remote_hint", "remote_disk", "wsl_distro", "container", "container_hint",
                      "local_machine", "disk"]
        .iter()
        .any(|t| !type_.is_null() && CStr::from_ptr(type_).to_bytes() == t.as_bytes());
    let canvas = !full.is_null() && note_type_from_filename(crate::glib::cstr(full).unwrap_or_default()) == NOTE_TYPE_CANVAS;
    let (mut summary, lines) = row_summary(app, row, type_, name, full, canvas);
    // A bookmark's target is never read here (a slow mount would freeze the
    // window): its kind comes from bookmark_icon_check(), which selects the
    // row again once known
    let bookmark = is(type_, c"bookmark");
    let bm_kind = if bookmark { path_kind_lookup(crate::glib::cstr(full).unwrap_or_default()) } else { PATH_KIND_UNKNOWN };
    if bookmark && bm_kind == PATH_KIND_UNKNOWN && !bookmark_target_is_uri(crate::glib::cstr(full).unwrap_or_default()) {
        glib::g_free(summary.cast());
        summary = glib::g_strdup_printf(tr("%s\n%s\n\n(waiting for the file system…)\n").as_ptr(), name, full);
    }
    if no_content || !summary.is_null() || lines.is_some() {
        show_summary(app, summary, lines.as_ref(), canvas, full);
        glib::g_free(summary.cast());
        free_all(name, type_, full);
        return;
    }

    // Placeholders, URL bookmarks and bookmarks to missing locations have no preview
    if name.is_null() || type_.is_null() || is(type_, c"-") || is(type_, c"buffer_create") || full.is_null()
        || (bookmark && bm_kind != PATH_KIND_DIR && bm_kind != PATH_KIND_FILE)
    {
        free_all(name, type_, full);
        app_emit(app, APP_EVENT_STATUS_CHANGED);
        return;
    }
    let as_dir = is(type_, c"dir") || (bookmark && bm_kind == PATH_KIND_DIR);
    if (bookmark || is(type_, c"note") || is(type_, c"trash_note")) && !as_dir {
        // Detect the file type from its real name
        glib::g_free(name.cast());
        name = glib::g_path_get_basename(full);
    }

    if as_dir {
        preview_media_leave_players(app);
        dir_preview_show(app, name, full);
    } else {
        // If there's an open editor tab for this file with modified/buffered
        // content, flush it
        let mut l = (*app).editors;
        while !l.is_null() {
            let t = (*l).data.cast::<EditorTab>();
            if !t.is_null() && glib::g_strcmp0((*t).path, full) == 0 {
                if !(*t).buffer.is_null()
                    && ((*t).is_buffer != FALSE || gtk::gtk_text_buffer_get_modified((*t).buffer) != FALSE)
                {
                    editor_tab_write(t, (*t).path, null_mut());
                    gtk::gtk_text_buffer_set_modified((*t).buffer, FALSE);
                    editor_tab_label_update(t);
                    (*app).file_dirty = TRUE;
                }
                break;
            }
            l = (*l).next;
        }

        if glib::g_strcmp0(full, preview_state_path(app)) == 0 && (*app).file_dirty == FALSE
            && (preview_state_kind(app) == FILE_KIND_VIDEO || preview_state_kind(app) == FILE_KIND_AUDIO
                || gtk::gtk_text_buffer_get_char_count((*app).buffer) > 0)
        {
            if (*app).switching_ws == FALSE {
                app_emit(app, APP_EVENT_LAYOUT_CHANGED);
            }
            free_all(name, type_, full);
            return;
        }
        if (*app).switching_ws == FALSE && glib::g_strcmp0(name, preview_state_name(app)) != 0 {
            preview_state_set_raw(app, FALSE);
            preview_state_set_zoom(app, 1.0);
        }
        (*app).file_dirty = FALSE;
        load_file_content(app, name, full);
    }

    if as_dir {
        preview_state_set_file(app, null(), null());
        monitor_file(app, null());
    } else {
        preview_state_set_file(app, full, name);
        monitor_file(app, full);
    }

    if (*app).switching_ws == FALSE {
        app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    }
    app_emit(app, APP_EVENT_STATUS_CHANGED);
    free_all(name, type_, full);
}
