//! The viewer (preview/viewer.rs): its keys and scrolling, the preview
//! following the explorer's selection (rows without file content get a
//! summary, folders their overview, files their preview, viewer_text.rs).
//!
//! Written on the C API of GTK, as the C was (src/preview/viewer.c).

use crate::core::app_types::{app_static, App, EditorTab};
use crate::canvas::canvas_preview::canvas_preview_show;
use crate::chrome::help::toggle_help_panel;
use crate::core::app_events::{app_emit, APP_EVENT_CLOSE_TAB, APP_EVENT_FOCUS_NEXT_PANEL, APP_EVENT_FOCUS_PREV_PANEL,
                              APP_EVENT_LAYOUT_CHANGED, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::AppData;
use crate::core::file_types::{file_kind_is_media, file_kind_is_renderable};
use crate::core::path_kind::path_kind_lookup;
use crate::core::vfs::vfs_file_test;
use crate::editor::editor::{editor_open_dedicated, editor_open_file, editor_tab_write};
use crate::editor::editor_modes::editor_tab_label_update;
use crate::explorer::archive_tree::{archive_tree_is_entry, archive_tree_resolve};
use crate::explorer::bookmark_icons::bookmark_target_is_uri;
use crate::explorer::bookmarks::bookmarks_add_from_context;
use crate::explorer::explorer_row::{explorer_row_is, ExplorerRow, RowObj};
use crate::explorer::explorer_tree::explorer_tree_get_selected;
use crate::explorer::file_list_nav::{toggle_bookmarks_view, toggle_notes_view};
use crate::explorer::fs_watch::monitor_file;
use crate::explorer::local_machine::{local_machine_disk, local_machine_is_current};
use crate::explorer::machine_containers::machine_containers_selected;
use crate::explorer::machine_disks::{machine_disks_find, machine_disks_selected_machine};
use crate::explorer::machine_wsl::machine_wsl_find;
use crate::explorer::nav_keys::{self, nav_keys_lookup};
use crate::explorer::remote_store::machine_copy;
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
use crate::widgets::after_frame::{after_frame, FrameWait};
use crate::widgets::focus_route::{focus_route_preview_back, focus_route_step_tab};
use crate::widgets::panels::{app_nav_style, toggle_fullscreen};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use std::cell::{Cell, RefCell};
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use crate::glib::cstr;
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

/// The preview's text view
fn text_view_of(app: App) -> gtk4::TextView {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        from_glib_none(app.text_view.ptr().cast::<gtk::GtkTextView>())
    }
}

/// Scroll the viewer by lines (of the height of its first line)
pub fn viewer_scroll_lines(app: App, lines: c_int) {
    let view = text_view_of(app);
    let Some(adj) = view.vadjustment() else { return };
    let rect = view.iter_location(&view.buffer().start_iter());
    let line_h = if rect.height() > 0 { rect.height() as f64 } else { 14.0 };
    adj.set_value(adj.value() + lines as f64 * line_h);
}

/// Scroll the viewer a page down (direction 1) or up (-1)
pub fn viewer_scroll_page(app: App, direction: c_int) {
    let Some(adj) = text_view_of(app).vadjustment() else { return };
    adj.set_value(adj.value() + direction as f64 * adj.page_size());
}

/// Scroll the viewer to its top or its end
pub fn viewer_goto(app: App, top: Gboolean) {
    let view = text_view_of(app);
    let buffer = view.buffer();
    let mut it = if top != FALSE { buffer.start_iter() } else { buffer.end_iter() };
    view.scroll_to_iter(&mut it, 0.0, false, 0.0, if top != FALSE { 0.0 } else { 1.0 });
}

/// Navigation keys of the global mode (nav_keys.rs) in the viewer
fn run_viewer_nav(app: App, action: c_int) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        match action {
            nav_keys::DOWN => viewer_scroll_lines(app, 1),
            nav_keys::UP => viewer_scroll_lines(app, -1),
            nav_keys::FIRST => viewer_goto(app, TRUE),
            nav_keys::LAST => viewer_goto(app, FALSE),
            nav_keys::PAGE_DOWN => viewer_scroll_page(app, 1),
            nav_keys::PAGE_UP => viewer_scroll_page(app, -1),
            nav_keys::SEARCH => show_search(app.as_raw(), true, false),
            nav_keys::SEARCH_BACKWARD => show_search(app.as_raw(), true, true),
            nav_keys::SEARCH_NEXT => do_viewer_search(app.as_raw(), 1),
            nav_keys::SEARCH_PREV => do_viewer_search(app.as_raw(), -1),
            nav_keys::PANEL_NEXT => app_emit(app, APP_EVENT_FOCUS_NEXT_PANEL),
            nav_keys::PANEL_PREV => app_emit(app, APP_EVENT_FOCUS_PREV_PANEL),
            nav_keys::TAB_CLOSE => app_emit(app, APP_EVENT_CLOSE_TAB),
            nav_keys::OPEN_DEDICATED | nav_keys::DISPLAY_DEDICATED => {
                // The previewed file, in the dedicated editor panel
                if !preview_state_path(app).is_null() && !preview_state_name(app).is_null() {
                    let name = glib::g_strdup(preview_state_name(app));
                    let full = glib::g_strdup(preview_state_path(app));
                    let keep = if action == nav_keys::DISPLAY_DEDICATED { app.text_view.ptr() } else { null_mut() };
                    editor_open_dedicated(app, name, full, keep);
                    glib::g_free(name.cast());
                    glib::g_free(full.cast());
                }
            }
            nav_keys::TAB_NEXT => {
                focus_route_step_tab(app, app.notebook.ptr().cast(), 1, TRUE);
            }
            nav_keys::TAB_PREV => {
                focus_route_step_tab(app, app.notebook.ptr().cast(), -1, TRUE);
            }
            _ => {} // prefixes, cancel, row scrolling (explorer only)
        }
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
    let prefix = (*app).nav_prefix.get();

    // The key after C-x / Ctrl+W / M-g belongs to the prefix, whatever it is
    if prefix == nav_keys::PREFIX_CTRL_X || prefix == nav_keys::PREFIX_CTRL_W || prefix == nav_keys::PREFIX_META_G {
        let mut next = nav_keys::PREFIX_NONE;
        let action = nav_keys_lookup(app_nav_style(app_static(app)), prefix, keyval, state, Some(&mut next));
        (*app).nav_prefix.set(next);
        run_viewer_nav(app_static(app), action);
        return TRUE;
    }

    if preview_tagbar_key(app_static(app), keyval, state) != FALSE {
        return TRUE;
    }

    if orgmode_handle_viewer_key(app_static(app), keyval, state) != FALSE || preview_folding_key(app_static(app), keyval, state) != FALSE
        || preview_location_key(app_static(app), keyval, state) != FALSE
    {
        return TRUE;
    }

    let plain = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK) == 0;
    if plain && image_preview_zoom_key(app_static(app), keyval) {
        return TRUE;
    }

    let paging = keyval == gdk::GDK_KEY_Page_Down as c_uint || keyval == gdk::GDK_KEY_Page_Up as c_uint;
    // PgDn / PgUp step through PDF pages (Ctrl+PgDn / Ctrl+PgUp switch tabs)
    if paging && plain
        && pdf_preview_jump(app_static(app), if keyval == gdk::GDK_KEY_Page_Down as c_uint { 1 } else { -1 })
    {
        return TRUE;
    }
    // Paged previews (mailbox messages): PgDn / PgUp step through the pages
    let pages = preview_state_pages(app_static(app));
    if paging && pages > 0 && preview_state_raw(app_static(app)) == FALSE && plain {
        let mut page = preview_state_page(app_static(app));
        if keyval == gdk::GDK_KEY_Page_Down as c_uint && page < pages {
            page += 1;
        } else if keyval == gdk::GDK_KEY_Page_Up as c_uint && page > 0 {
            page -= 1;
        }
        if page != preview_state_page(app_static(app)) {
            preview_state_set_page(app_static(app), page, pages);
            viewer_reload_preview(app_static(app));
        }
        return TRUE;
    }

    // Video preview: Left / Right seek 5 s
    if (*app).nav_prefix.get() == nav_keys::PREFIX_NONE && video_preview_seek_key(app_static(app), keyval, state) {
        return TRUE;
    }

    let mut next = nav_keys::PREFIX_NONE;
    let action = nav_keys_lookup(app_nav_style(app_static(app)), (*app).nav_prefix.get(), keyval, state, Some(&mut next));
    (*app).nav_prefix.set(next);
    match action {
        nav_keys::NONE => {}
        nav_keys::FORWARD | nav_keys::BACKWARD => return FALSE, // the text view's own Left / Right
        _ => {
            run_viewer_nav(app_static(app), action);
            return TRUE;
        }
    }

    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    match keyval as i32 {
        gdk::GDK_KEY_d | gdk::GDK_KEY_D => {
            if ctrl {
                bookmarks_add_from_context(app_static(app));
                return TRUE;
            }
            FALSE
        }
        gdk::GDK_KEY_a | gdk::GDK_KEY_A => {
            if ctrl {
                toggle_bookmarks_view(app_static(app));
                return TRUE;
            }
            FALSE
        }
        gdk::GDK_KEY_u | gdk::GDK_KEY_U => {
            if ctrl {
                toggle_notes_view(app_static(app));
                return TRUE;
            }
            FALSE
        }
        gdk::GDK_KEY_f => {
            if ctrl {
                return FALSE;
            }
            toggle_fullscreen((*app).window.ptr());
            TRUE
        }
        gdk::GDK_KEY_p | gdk::GDK_KEY_P | gdk::GDK_KEY_space => {
            if !preview_state_name(app_static(app)).is_null() && preview_state_raw(app_static(app)) == FALSE {
                if preview_state_kind(app_static(app)) == FILE_KIND_VIDEO {
                    video_preview_toggle_play(app_static(app));
                    return TRUE;
                } else if preview_state_kind(app_static(app)) == FILE_KIND_AUDIO {
                    audio_preview_toggle_play(app_static(app));
                    return TRUE;
                }
            }
            FALSE
        }
        gdk::GDK_KEY_m | gdk::GDK_KEY_M => {
            if !preview_state_name(app_static(app)).is_null() && file_kind_is_renderable(preview_state_kind(app_static(app))) {
                preview_state_set_raw(app_static(app), (preview_state_raw(app_static(app)) == FALSE) as Gboolean);
                app_emit(app_static(app), APP_EVENT_LAYOUT_CHANGED);
                if !preview_state_path(app_static(app)).is_null() {
                    load_file_content(app_static(app), preview_state_name(app_static(app)), preview_state_path(app_static(app)));
                }
                return TRUE;
            }
            FALSE
        }
        gdk::GDK_KEY_e | gdk::GDK_KEY_E => {
            if !preview_state_path(app_static(app)).is_null() && !preview_state_name(app_static(app)).is_null() {
                if vfs_file_test(crate::glib::cstr(preview_state_path(app_static(app))).unwrap_or_default(), G_FILE_TEST_IS_DIR) {
                    return FALSE;
                }
                if file_kind_is_media(preview_state_kind(app_static(app))) {
                    return FALSE;
                }
                editor_open_file(app_static(app), preview_state_name(app_static(app)), preview_state_path(app_static(app)));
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
            if !(*app).help_window.ptr().is_null() && gtk::gtk_widget_get_visible((*app).help_window.ptr()) != FALSE {
                toggle_help_panel(app);
                return TRUE;
            }
            focus_route_preview_back(app_static(app))
        }
        _ => FALSE,
    }
}

thread_local! {
    /// Set while the preview re-renders the selected row: the current tab
    /// stays in front
    static RELOADING_SELECTION: Cell<bool> = const { Cell::new(false) };
}

/// Longest wait for the explorer's frame (window hidden: none comes)
const SELECTION_FRAME_WAIT_MS: c_uint = 50;

/// Show the selected row with the current page left in front
fn reload_selected_row(app: App) {
    RELOADING_SELECTION.with(|r| r.set(true));
    show_selected_row(app);
    RELOADING_SELECTION.with(|r| r.set(false));
}

/// Re-render the file currently shown in the preview (APP_EVENT_PREVIEW_STALE)
pub fn viewer_reload_preview(app: App) {
    // SAFETY: the widgets of the application's fields, used on the GTK thread
    unsafe {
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
}

/// A Canvas note's text summary with its pictures (![alt](url)) drawn
fn render_canvas_summary(buffer: &gtk4::TextBuffer, view: &gtk4::TextView, summary: &[u8], canvas_dir: Option<&[u8]>) {
    buffer.set_text("");
    if summary.is_empty() {
        return;
    }
    let mut iter = buffer.start_iter();
    let insert = |iter: &mut gtk4::TextIter, text: &[u8]| buffer.insert(iter, &String::from_utf8_lossy(text));
    let find = |from: usize, what: &[u8]| summary[from..].windows(what.len()).position(|w| w == what).map(|i| from + i);
    let mut p = 0;
    while p < summary.len() {
        let Some(img) = find(p, b"![") else {
            insert(&mut iter, &summary[p..]);
            break;
        };
        if img > p {
            insert(&mut iter, &summary[p..img]);
        }
        let alt_end = find(img + 2, b"]");
        if let Some(alt_end) = alt_end.filter(|&e| summary.get(e + 1) == Some(&b'(')) {
            if let Some(url_end) = find(alt_end + 2, b")") {
                let mut url = crate::glib::strip(&summary[alt_end + 2..url_end]); // g_strstrip()
                if let Some(rest) = url.strip_prefix(b"<") {
                    url = &rest[..rest.iter().position(|&c| c == b'>').unwrap_or(rest.len())];
                }
                let data = url.starts_with(b"data:");
                let img_path = if crate::glib::path_is_absolute(url) {
                    Some(url.to_vec())
                } else {
                    canvas_dir.map(|dir| crate::glib::build_filename(dir, url))
                };
                let mut pix = None;
                if let Some(path) = img_path.filter(|p| !data && crate::glib::path_from_bytes(p).exists()) {
                    pix = image_from_file(&path, FIT_IMAGE_MAX_WIDTH);
                } else if data {
                    pix = image_from_data_uri(url, FIT_IMAGE_MAX_WIDTH);
                }
                if let Some(pix) = pix {
                    let fit = inline_image(&pix, Some(view));
                    buffer.insert_paintable(&mut iter, &fit);
                } else {
                    insert(&mut iter, &summary[img..url_end + 1]);
                }
                p = url_end + 1;
                continue;
            }
        }
        insert(&mut iter, b"![");
        p = img + 2;
    }
}

/// The row whose preview waits for the explorer's frame
struct PendingSelection {
    app: Option<App>,
    /// Selected when scheduled
    row: Option<gtk4::glib::Object>,
    /// The explorer's next frame waited for
    wait: Option<FrameWait>,
}

thread_local! {
    /// The preview follows a new selection once the explorer has drawn it:
    /// the row is highlighted at once, however long the preview takes to
    /// build, and rows passed over quickly (a held arrow key) are never
    /// previewed.
    static PENDING: RefCell<PendingSelection> = const { RefCell::new(PendingSelection { app: None, row: None, wait: None }) };
}

fn pending_selection_clear() {
    let (wait, row) = PENDING.with(|p| {
        let mut p = p.borrow_mut();
        (p.wait.take(), p.row.take())
    });
    if let Some(wait) = wait {
        wait.cancel();
    }
    drop(row);
}

/// The explorer's frame is drawn: preview the row waiting, if still selected
///
/// # Safety
/// The app of PENDING is the application's data.
unsafe fn run_pending_selection() {
    let (app, row) = PENDING.with(|p| {
        let mut p = p.borrow_mut();
        p.wait = None; // ends with this run
        (p.app, p.row.take())
    });
    let Some(app) = app else { return };
    // Moved since without a preview (blocked handler) or view switched: the
    // preview is not this row's any more
    if let Some(row) = row {
        if !(*app).tree.ptr().is_null() && explorer_tree_get_selected((*app).tree.ptr().cast()).cast() == row.as_ptr() {
            show_selected_row(app);
        }
    }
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
    if row.is_null() || (*app).switching_ws.get() {
        pending_selection_clear();
        show_selected_row(app_static(app));
        return;
    }
    // SAFETY: the selected row, a GObject
    let row_obj: gtk4::glib::Object = from_glib_none(row.cast::<gtk4::glib::gobject_ffi::GObject>());
    let waiting = PENDING.with(|p| {
        let mut p = p.borrow_mut();
        p.app = Some(app_static(app));
        p.row = Some(row_obj);
        p.wait.is_some()
    });
    if waiting {
        return; // already waiting: the latest row is previewed
    }
    let tree_view: gtk4::Widget = from_glib_none((*app).tree_view.ptr());
    let wait = after_frame(&tree_view, SELECTION_FRAME_WAIT_MS, || {
        // SAFETY: the application's data outlives its explorer
        unsafe { run_pending_selection() }
    });
    match wait {
        Some(wait) => PENDING.with(|p| p.borrow_mut().wait = Some(wait)),
        None => {
            pending_selection_clear(); // explorer not realized: preview now
            show_selected_row(app_static(app));
        }
    }
}

/// The explorer got the focus back: the preview follows its row again if
/// the editor had taken it
pub fn viewer_explorer_focused(app: App) {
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
fn bring_preview_forward(app: App) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if !RELOADING_SELECTION.with(|r| r.get()) && !app.notebook.ptr().is_null() {
            gtk::gtk_notebook_set_current_page(app.notebook.ptr().cast(), 0);
        }
    }
}

/// Bring the Preview page in front (unless the selected row is re-rendered)
pub fn viewer_show_preview_page(app: App) {
    bring_preview_forward(app);
}

unsafe fn is(s: *const c_char, what: &CStr) -> bool {
    glib::g_strcmp0(s, what.as_ptr()) == 0
}

/// Cancel the preview's work in progress
fn cancel_preview(app: App) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if !app.preview_cancellable.ptr().is_null() {
            gtk4::gio::ffi::g_cancellable_cancel(app.preview_cancellable.ptr());
            app.preview_cancellable.clear();
        }
    }
}

/// A row without file content: its summary lines (drawn by summary_view) or
/// text summary in the preview
unsafe fn show_summary(app: App, summary: *const c_char, lines: Option<&PreviewSummaryLines>, canvas: bool,
                       full: *const c_char) {
    preview_media_leave_players(app);
    cancel_preview(app);
    if let Some(lines) = lines.filter(|_| !app.buffer.ptr().is_null()) {
        apply_viewer_language(app.as_raw(), null(), null());
        set_view_monospace(app.text_view.ptr(), FALSE);
        gtk::gtk_text_view_set_wrap_mode(app.text_view.ptr().cast(), gtk::GTK_WRAP_WORD_CHAR);
        set_view_text_padding(app.text_view.ptr());
        summary_view_render(&gtk4::glib::translate::from_glib_none(app.text_view.ptr().cast::<gtk::GtkTextView>()), Some(lines));
    } else if !summary.is_null() && !app.buffer.ptr().is_null() {
        apply_viewer_language(app.as_raw(), null(), null());
        gtk::gtk_text_view_set_wrap_mode(app.text_view.ptr().cast(), gtk::GTK_WRAP_NONE);
        set_view_text_padding(app.text_view.ptr());
        set_view_monospace(app.text_view.ptr(), TRUE); // summary columns are space-aligned
        if canvas {
            // The page as the Canvas tab draws it; else the text summary
            // with its pictures
            if canvas_preview_show(app.as_raw(), crate::glib::cstr(full)) != FALSE {
                gtk::gtk_text_buffer_set_text(app.buffer.ptr(), summary, -1);
            } else {
                let buffer: gtk4::TextBuffer = from_glib_none(app.buffer.ptr());
                let view: gtk4::TextView = from_glib_none(app.text_view.ptr().cast::<gtk::GtkTextView>());
                render_canvas_summary(&buffer, &view, cstr(summary).unwrap_or_default(), cstr(full));
            }
        } else {
            gtk::gtk_text_buffer_set_text(app.buffer.ptr(), summary, -1);
        }
    }
    preview_state_set_file(app, null(), null());
    monitor_file(app, null());
    app_emit(app, APP_EVENT_STATUS_CHANGED);
}

/// The summary of a row without file content (games, remote machine,
/// notebook, bookmark folder, notes trash...): (text, lines), both NULL for
/// other rows
unsafe fn row_summary(app: App, row: *mut ExplorerRow, type_: *const c_char, name: *const c_char,
                      full: *const c_char, canvas: bool) -> (*mut c_char, Option<PreviewSummaryLines>) {
    let mut summary: *mut c_char = null_mut();
    let mut lines: Option<PreviewSummaryLines> = None;
    if is(type_, c"game") || is(type_, c"game_folder") || app.sidebar_view.get() == SIDEBAR_VIEW_GAMES {
        summary = games_get_preview_summary(row.cast());
    } else if is(type_, c"remote") || is(type_, c"remote_hint") {
        lines = preview_summary_remote_lines(crate::glib::cstr(full).and_then(|id| machine_copy(app, id)).as_ref());
    } else if is(type_, c"container") {
        let sel = machine_containers_selected(app);
        lines = sel.as_ref().and_then(|(c, engine, machine)| {
            preview_summary_container_info_lines(Some(engine.to_bytes()), machine.as_deref(), Some(c))
        });
    } else if is(type_, c"container_hint") {
        summary = glib::g_strdup_printf(c"%s\n".as_ptr(), name);
    } else if is(type_, c"wsl_distro") {
        lines = preview_summary_wsl_lines(machine_wsl_find(crate::glib::cstr(full).unwrap_or_default()).as_ref());
    } else if is(type_, c"remote_disk") {
        let id = machine_disks_selected_machine(app).unwrap_or_default();
        let machine = machine_copy(app, &id).and_then(|m| m.name_bytes().or_else(|| m.host_bytes()));
        let disk = machine_disks_find(&id, crate::glib::cstr(full).unwrap_or_default());
        lines = preview_summary_remote_disk_lines(machine.as_deref(), disk.as_ref());
    } else if is(type_, c"local_machine") {
        let system = g_get_os_info(c"PRETTY_NAME".as_ptr());
        lines = Some(preview_summary_local_lines(crate::glib::cstr(glib::g_get_host_name()),
                                                 crate::glib::cstr(glib::g_get_user_name()),
                                                 crate::glib::cstr(glib::g_get_home_dir()), crate::glib::cstr(system),
                                                 local_machine_is_current(app)));
        glib::g_free(system.cast());
    } else if is(type_, c"disk") {
        lines = preview_summary_disk_lines(local_machine_disk(crate::glib::cstr(full).unwrap_or_default()).as_ref());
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
fn show_selected_row(app: App) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let row = explorer_tree_get_selected(app.tree.ptr().cast());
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
        if let Some(entry) = RowObj::from_raw(row).filter(archive_tree_is_entry) {
            let Some(cached) = archive_tree_resolve(app, &entry) else {
                free_all(name, type_, full);
                app_emit(app, APP_EVENT_STATUS_CHANGED);
                return;
            };
            glib::g_free(full.cast());
            full = crate::glib::strdup(&cached);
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
            let tabs = app.editors.borrow().clone();
            for t in &tabs {
                if glib::g_strcmp0(t.path.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr), full) == 0 {
                    if !t.buffer.ptr().is_null()
                        && (t.is_buffer.get() || gtk::gtk_text_buffer_get_modified(t.buffer.ptr()) != FALSE)
                    {
                        editor_tab_write(EditorTab::as_raw(t), t.path.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr), null_mut());
                        gtk::gtk_text_buffer_set_modified(t.buffer.ptr(), FALSE);
                        editor_tab_label_update(EditorTab::as_raw(t));
                        app.file_dirty.set(true);
                    }
                    break;
                }
            }

            if glib::g_strcmp0(full, preview_state_path(app)) == 0 && !app.file_dirty.get()
                && (preview_state_kind(app) == FILE_KIND_VIDEO || preview_state_kind(app) == FILE_KIND_AUDIO
                    || gtk::gtk_text_buffer_get_char_count(app.buffer.ptr()) > 0)
            {
                if !app.switching_ws.get() {
                    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
                }
                free_all(name, type_, full);
                return;
            }
            if !app.switching_ws.get() && glib::g_strcmp0(name, preview_state_name(app)) != 0 {
                preview_state_set_raw(app, FALSE);
                preview_state_set_zoom(app, 1.0);
            }
            app.file_dirty.set(false);
            load_file_content(app, name, full);
        }

        if as_dir {
            preview_state_set_file(app, null(), null());
            monitor_file(app, null());
        } else {
            preview_state_set_file(app, full, name);
            monitor_file(app, full);
        }

        if !app.switching_ws.get() {
            app_emit(app, APP_EVENT_LAYOUT_CHANGED);
        }
        app_emit(app, APP_EVENT_STATUS_CHANGED);
        free_all(name, type_, full);
    }
}
