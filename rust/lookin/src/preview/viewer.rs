//! The viewer (preview/viewer.rs): its keys and scrolling, the preview
//! following the explorer's selection (rows without file content get a
//! summary, folders their overview, files their preview, viewer_text.rs).

#![forbid(unsafe_code)]

use crate::canvas::canvas_preview::canvas_preview_show;
use crate::chrome::help::toggle_help_panel;
use crate::core::app_events::{
    app_emit, APP_EVENT_CLOSE_TAB, APP_EVENT_FOCUS_NEXT_PANEL, APP_EVENT_FOCUS_PREV_PANEL, APP_EVENT_LAYOUT_CHANGED,
    APP_EVENT_STATUS_CHANGED,
};
use crate::core::app_types::App;
use crate::core::file_types::{file_kind_is_media, file_kind_is_renderable};
use crate::core::path_kind::path_kind_lookup;
use crate::core::vfs::vfs_file_test;
use crate::editor::editor::{editor_open, editor_save_note, open_dedicated};
use crate::explorer::archive_tree::{archive_tree_is_entry, archive_tree_resolve};
use crate::explorer::bookmark_icons::bookmark_target_is_uri;
use crate::explorer::bookmarks::bookmarks_add_from_context;
use crate::explorer::explorer_row::RowObj;
use crate::explorer::explorer_tree::ExplorerTreeObj;
use crate::explorer::file_list_nav::{toggle_bookmarks_view, toggle_notes_view};
use crate::explorer::fs_watch::watch_file;
use crate::explorer::local_machine::{local_machine_disk, local_machine_is_current};
use crate::explorer::machine_containers::machine_containers_selected;
use crate::explorer::machine_disks::{machine_disks_find, machine_disks_selected_machine};
use crate::explorer::machine_wsl::machine_wsl_find;
use crate::explorer::nav_keys::{self, nav_keys_lookup};
use crate::explorer::remote_store::machine_copy;
use crate::explorer::tree_nav::tree_nav_selected_row;
use crate::games::games::games_preview_summary;
use crate::gettext::tr;
use crate::glib::{basename, path_bytes, path_from_bytes, printf_strs, Gboolean, FALSE, TRUE};
use crate::media::audio::audio_preview_toggle_play;
use crate::media::image_preview::image_preview_zoom_key;
use crate::media::image_utils::{image_from_data_uri, image_from_file};
use crate::media::inline_animation::inline_image;
use crate::media::video::{video_preview_seek_key, video_preview_toggle_play};
use crate::notes::note_types::note_type_from_filename;
use crate::org::orgmode::orgmode_handle_viewer_key;
use crate::preview::dir_preview::dir_preview_show;
use crate::preview::pdf::{pdf_preview_jump, pdf_preview_key};
use crate::preview::preview_folding::preview_folding_key;
use crate::preview::preview_full::preview_full_reset;
use crate::preview::preview_location::preview_location_key;
use crate::preview::preview_media::preview_media_leave_players;
use crate::preview::preview_state::{
    self, preview_state_from_editor, preview_state_kind, preview_state_page, preview_state_pages, preview_state_raw,
    preview_state_set_page, preview_state_set_raw, preview_state_set_zoom,
};
use crate::preview::preview_summary::{
    preview_summary_container_info_lines, preview_summary_container_lines, preview_summary_disk_lines,
    preview_summary_local_lines, preview_summary_remote_disk_lines, preview_summary_remote_lines,
    preview_summary_to_text, preview_summary_wsl_lines, PreviewSummaryLines,
};
use crate::preview::preview_table::{preview_table_key, preview_table_reset};
use crate::preview::preview_tagbar::preview_tagbar_key;
use crate::preview::summary_view::summary_view_render;
use crate::preview::text_chunks::text_chunks_stop;
use crate::preview::viewer_text::load_file_content;
use crate::search::search::{do_viewer_search, show_search};
use crate::theme::text_style::{view_monospace, view_text_padding, viewer_language};
use crate::widgets::after_frame::{after_frame, FrameWait};
use crate::widgets::focus_route;
use crate::widgets::panels::{app_nav_style, fullscreen_toggle};
use gtk4::gdk::ffi as gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint};

use crate::core::file_types::{FILE_KIND_AUDIO, FILE_KIND_VIDEO};
/// G_FILE_TEST_IS_DIR
const G_FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;
use crate::core::app_types::SIDEBAR_VIEW_GAMES;
use crate::core::path_kind::{PATH_KIND_DIR, PATH_KIND_FILE, PATH_KIND_UNKNOWN};
use crate::media::image_utils::FIT_IMAGE_MAX_WIDTH;
use crate::notes::note_types::NOTE_TYPE_CANVAS;

/// The preview's text view
fn text_view_of(app: App) -> gtk4::TextView {
    app.text_view.get().and_downcast::<gtk4::TextView>().expect("the preview's text view")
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

/// The next (1) or previous (-1) tab of the preview notebook, with the focus
fn step_tab(app: App, step: c_int) {
    if let Some(nb) = app.notebook.get().and_downcast::<gtk4::Notebook>() {
        focus_route::step_tab(app, &nb, step, true);
    }
}

/// Navigation keys of the global mode (nav_keys.rs) in the viewer
fn run_viewer_nav(app: App, action: c_int) {
    match action {
        nav_keys::DOWN => viewer_scroll_lines(app, 1),
        nav_keys::UP => viewer_scroll_lines(app, -1),
        nav_keys::FIRST => viewer_goto(app, TRUE),
        nav_keys::LAST => viewer_goto(app, FALSE),
        nav_keys::PAGE_DOWN => viewer_scroll_page(app, 1),
        nav_keys::PAGE_UP => viewer_scroll_page(app, -1),
        nav_keys::SEARCH => show_search(app, true, false),
        nav_keys::SEARCH_BACKWARD => show_search(app, true, true),
        nav_keys::SEARCH_NEXT => do_viewer_search(app, 1),
        nav_keys::SEARCH_PREV => do_viewer_search(app, -1),
        nav_keys::PANEL_NEXT => app_emit(app, APP_EVENT_FOCUS_NEXT_PANEL),
        nav_keys::PANEL_PREV => app_emit(app, APP_EVENT_FOCUS_PREV_PANEL),
        nav_keys::TAB_CLOSE => app_emit(app, APP_EVENT_CLOSE_TAB),
        nav_keys::OPEN_DEDICATED | nav_keys::DISPLAY_DEDICATED => {
            // The previewed file, in the dedicated editor panel
            if let (Some(name), Some(full)) = (preview_state::name(app), preview_state::path(app)) {
                let keep = app.text_view.get().filter(|_| action == nav_keys::DISPLAY_DEDICATED);
                open_dedicated(app, Some(&name), Some(&full), keep.and_upcast());
            }
        }
        nav_keys::TAB_NEXT => step_tab(app, 1),
        nav_keys::TAB_PREV => step_tab(app, -1),
        _ => {} // prefixes, cancel, row scrolling (explorer only)
    }
}

/// The viewer's keys
pub fn on_viewer_key_press(app: App, keyval: c_uint, state: gdk::GdkModifierType) -> Gboolean {
    let prefix = app.nav_prefix.get();

    // The key after C-x / Ctrl+W / M-g belongs to the prefix, whatever it is
    if prefix == nav_keys::PREFIX_CTRL_X || prefix == nav_keys::PREFIX_CTRL_W || prefix == nav_keys::PREFIX_META_G {
        if prefix == nav_keys::PREFIX_META_G && pdf_preview_key(app, keyval, state, true) {
            app.nav_prefix.set(nav_keys::PREFIX_NONE);
            return TRUE;
        }
        let mut next = nav_keys::PREFIX_NONE;
        let action = nav_keys_lookup(app_nav_style(app), prefix, keyval, state, Some(&mut next));
        app.nav_prefix.set(next);
        run_viewer_nav(app, action);
        return TRUE;
    }

    if preview_tagbar_key(app, keyval, state) != FALSE {
        return TRUE;
    }

    if orgmode_handle_viewer_key(app, keyval, state) != FALSE
        || preview_folding_key(app, keyval, state) != FALSE
        || preview_table_key(app, keyval, ::gtk4::gdk::ModifierType::from_bits_truncate(state))
        || preview_location_key(app, keyval, state) != FALSE
        || pdf_preview_key(app, keyval, state, false)
    {
        return TRUE;
    }

    let plain = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK) == 0;
    if plain && image_preview_zoom_key(app, keyval) {
        return TRUE;
    }

    let paging = keyval == gdk::GDK_KEY_Page_Down as c_uint || keyval == gdk::GDK_KEY_Page_Up as c_uint;
    // PgDn / PgUp step through PDF pages (Ctrl+PgDn / Ctrl+PgUp switch tabs)
    if paging && plain && pdf_preview_jump(app, if keyval == gdk::GDK_KEY_Page_Down as c_uint { 1 } else { -1 }) {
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
    if app.nav_prefix.get() == nav_keys::PREFIX_NONE && video_preview_seek_key(app, keyval, state) {
        return TRUE;
    }

    let mut next = nav_keys::PREFIX_NONE;
    let action = nav_keys_lookup(app_nav_style(app), app.nav_prefix.get(), keyval, state, Some(&mut next));
    app.nav_prefix.set(next);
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
            fullscreen_toggle(app);
            TRUE
        }
        gdk::GDK_KEY_p | gdk::GDK_KEY_P | gdk::GDK_KEY_space => {
            if preview_state::name(app).is_some() && preview_state_raw(app) == FALSE {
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
            if preview_state::name(app).is_some() && file_kind_is_renderable(preview_state_kind(app)) {
                preview_state_set_raw(app, (preview_state_raw(app) == FALSE) as Gboolean);
                app_emit(app, APP_EVENT_LAYOUT_CHANGED);
                if let Some(path) = preview_state::path(app) {
                    load_file_content(app, &preview_state::name(app).unwrap_or_default(), &path);
                }
                return TRUE;
            }
            FALSE
        }
        gdk::GDK_KEY_e | gdk::GDK_KEY_E => {
            if let (Some(name), Some(path)) = (preview_state::name(app), preview_state::path(app)) {
                if vfs_file_test(&path, G_FILE_TEST_IS_DIR) || file_kind_is_media(preview_state_kind(app)) {
                    return FALSE;
                }
                editor_open(app, &name, &path);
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
            if app.help_window.get().is_some_and(|w| w.get_visible()) {
                toggle_help_panel(app);
                return TRUE;
            }
            focus_route::preview_back(app) as Gboolean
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
    let Some(path) = preview_state::path(app) else {
        // A folder: its overview again (git counts, theme); other rows
        // without a file (notebook, trash, canvas note, bookmark folder):
        // their summary
        if let Some(row) = tree_nav_selected_row(app).filter(|r| !r.path_is("")) {
            if row.is("dir") {
                dir_preview_show(app, &row.name_bytes(), &row.path_bytes());
            } else {
                reload_selected_row(app);
            }
        }
        return;
    };
    let name = preview_state::name(app).unwrap_or_else(|| basename(&path).to_vec());
    load_file_content(app, &name, &path);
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
    row: Option<RowObj>,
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
fn run_pending_selection() {
    let (app, row) = PENDING.with(|p| {
        let mut p = p.borrow_mut();
        p.wait = None; // ends with this run
        (p.app, p.row.take())
    });
    let Some(app) = app else { return };
    // Moved since without a preview (blocked handler) or view switched: the
    // preview is not this row's any more
    if let Some(row) = row {
        if tree_nav_selected_row(app) == Some(row) {
            show_selected_row(app);
        }
    }
}

/// The explorer's selection changed: preview its row once the explorer has
/// drawn it
pub fn on_selection_changed(app: App, tree: &ExplorerTreeObj) {
    let row = tree.selected();
    crate::core::memory_trim::soon(); // the previous previews' memory, once browsing stops
                                      // A workspace switch previews its selection at once (it sets
                                      // switching_ws around it)
    let Some(row) = row.filter(|_| !app.switching_ws.get()) else {
        pending_selection_clear();
        show_selected_row(app);
        return;
    };
    let waiting = PENDING.with(|p| {
        let mut p = p.borrow_mut();
        p.app = Some(app);
        p.row = Some(row);
        p.wait.is_some()
    });
    if waiting {
        return; // already waiting: the latest row is previewed
    }
    let tree_view = app.tree_view.get().expect("the explorer's view");
    let wait = after_frame(&tree_view, SELECTION_FRAME_WAIT_MS, run_pending_selection);
    match wait {
        Some(wait) => PENDING.with(|p| p.borrow_mut().wait = Some(wait)),
        None => {
            pending_selection_clear(); // explorer not realized: preview now
            show_selected_row(app);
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
    if RELOADING_SELECTION.with(|r| r.get()) {
        return;
    }
    if let Some(nb) = app.notebook.get().and_downcast::<gtk4::Notebook>() {
        nb.set_current_page(Some(0));
    }
}

/// Bring the Preview page in front (unless the selected row is re-rendered)
pub fn viewer_show_preview_page(app: App) {
    bring_preview_forward(app);
}

/// Cancel the preview's work in progress
fn cancel_preview(app: App) {
    if let Some(old) = app.preview_cancellable.take() {
        old.cancel();
    }
}

/// What a row without file content shows
enum Summary {
    /// Lines drawn by summary_view
    Lines(PreviewSummaryLines),
    Text(Vec<u8>),
    /// Nothing known of it: the preview keeps its text
    Unknown,
}

/// A row without file content: its summary in the preview
fn show_summary(app: App, summary: &Summary, canvas: bool, full: &[u8]) {
    preview_media_leave_players(app);
    cancel_preview(app);
    if let Some(buffer) = app.buffer.get() {
        let view = text_view_of(app);
        match summary {
            Summary::Lines(lines) => {
                viewer_language(Some(&buffer), None, None);
                view_monospace(&view, false);
                view.set_wrap_mode(gtk4::WrapMode::WordChar);
                view_text_padding(&view);
                summary_view_render(&view, Some(lines));
            }
            Summary::Text(text) => {
                viewer_language(Some(&buffer), None, None);
                view.set_wrap_mode(gtk4::WrapMode::None);
                view_text_padding(&view);
                view_monospace(&view, true); // summary columns are space-aligned
                                             // A canvas: the page as the Canvas tab draws it; else the
                                             // text summary with its pictures
                if canvas && canvas_preview_show(app, Some(full)) == FALSE {
                    render_canvas_summary(&buffer, &view, text, Some(full));
                } else {
                    buffer.set_text(&String::from_utf8_lossy(text));
                }
            }
            Summary::Unknown => {}
        }
    }
    preview_state::set_file(app, None, None);
    watch_file(app, None);
    app_emit(app, APP_EVENT_STATUS_CHANGED);
}

/// This computer: its system, name, user and home folder
fn local_machine_lines(app: App) -> PreviewSummaryLines {
    let (host, user, home) = (glib::host_name(), glib::user_name(), glib::home_dir());
    let system = glib::os_info("PRETTY_NAME");
    preview_summary_local_lines(
        Some(host.as_bytes()),
        Some(&path_bytes(user.as_ref())),
        Some(&path_bytes(&home)),
        system.as_ref().map(|s| s.as_bytes()),
        local_machine_is_current(app),
    )
}

/// The summary of a row without file content (games, remote machine,
/// notebook, bookmark folder, notes trash...), None for other rows
fn row_summary(app: App, row: &RowObj, type_: &str, name: &[u8], full: &[u8], canvas: bool) -> Option<Summary> {
    if matches!(type_, "game" | "game_folder") || app.sidebar_view.get() == SIDEBAR_VIEW_GAMES {
        return Some(Summary::Text(games_preview_summary(row).as_bytes().to_vec()));
    }
    let lines = match type_ {
        "remote" | "remote_hint" => preview_summary_remote_lines(machine_copy(app, full).as_ref()),
        "container" => machine_containers_selected(app).as_ref().and_then(|(c, engine, machine)| {
            preview_summary_container_info_lines(Some(engine.to_bytes()), machine.as_deref(), Some(c))
        }),
        "container_hint" => return Some(Summary::Text([name, b"\n"].concat())),
        "wsl_distro" => preview_summary_wsl_lines(machine_wsl_find(full).as_ref()),
        "remote_disk" => {
            let id = machine_disks_selected_machine(app).unwrap_or_default();
            let machine = machine_copy(app, &id).and_then(|m| m.name_bytes().or_else(|| m.host_bytes()));
            preview_summary_remote_disk_lines(machine.as_deref(), machine_disks_find(&id, full).as_ref())
        }
        "local_machine" => Some(local_machine_lines(app)),
        "disk" => preview_summary_disk_lines(local_machine_disk(full).as_ref()),
        _ => {
            let lines = preview_summary_container_lines(row);
            if canvas {
                return lines.map(|l| Summary::Text(preview_summary_to_text(&l)));
            }
            lines
        }
    };
    lines.map(Summary::Lines)
}

/// Preview the selected row now
fn show_selected_row(app: App) {
    let Some(selected) = tree_nav_selected_row(app) else { return };
    bring_preview_forward(app);
    let path = selected.path_bytes();
    if !preview_state::is_path(app, &path) {
        text_chunks_stop(app); // another entry: no more chunks of the previous file
        preview_full_reset(app, Some(&path_from_bytes(&path)));
        preview_table_reset(app, Some(&path));
    }

    let mut name = selected.name_bytes();
    let type_ = selected.type_name();
    let type_: &str = &type_;
    // Inside an archive: folders have no preview, files are previewed from
    // their extracted copy (extracted in the background on first selection)
    let full = if archive_tree_is_entry(&selected) {
        let Some(cached) = archive_tree_resolve(app, &selected) else {
            app_emit(app, APP_EVENT_STATUS_CHANGED);
            return;
        };
        cached
    } else {
        path
    };

    // Rows without file content (games, remote machine, notebook, bookmark
    // folder, notes trash): show a text summary instead of keeping the
    // previous preview
    let no_content = matches!(
        type_,
        "remote"
            | "remote_hint"
            | "remote_disk"
            | "wsl_distro"
            | "container"
            | "container_hint"
            | "local_machine"
            | "disk"
    );
    let canvas = note_type_from_filename(&full) == NOTE_TYPE_CANVAS;
    let mut summary = row_summary(app, &selected, type_, &name, &full, canvas);
    // A bookmark's target is never read here (a slow mount would freeze the
    // window): its kind comes from bookmark_icon_check(), which selects the
    // row again once known
    let bookmark = type_ == "bookmark";
    let bm_kind = if bookmark { path_kind_lookup(&full) } else { PATH_KIND_UNKNOWN };
    let has_lines = matches!(summary, Some(Summary::Lines(_))); // a saved search
    if bookmark && bm_kind == PATH_KIND_UNKNOWN && !has_lines && !bookmark_target_is_uri(&full) {
        summary = Some(Summary::Text(printf_strs(&tr("%s\n%s\n\n(waiting for the file system…)\n"), &[&name, &full])));
    }
    if no_content || summary.is_some() {
        show_summary(app, &summary.unwrap_or(Summary::Unknown), canvas, &full);
        return;
    }

    // Placeholders, URL bookmarks and bookmarks to missing locations have no preview
    if matches!(type_, "-" | "buffer_create") || (bookmark && bm_kind != PATH_KIND_DIR && bm_kind != PATH_KIND_FILE) {
        app_emit(app, APP_EVENT_STATUS_CHANGED);
        return;
    }
    if type_ == "dir" || (bookmark && bm_kind == PATH_KIND_DIR) {
        preview_media_leave_players(app);
        dir_preview_show(app, &name, &full);
        preview_state::set_file(app, None, None);
        watch_file(app, None);
    } else {
        if bookmark || matches!(type_, "note" | "trash_note") {
            // Detect the file type from its real name
            name = basename(&full).to_vec();
        }
        // A note being edited is saved first; the changes of another file
        // wait for the user
        let tabs = app.editors.borrow().clone();
        if let Some(t) = tabs.iter().find(|t| t.path.get().as_deref() == Some(&full[..])) {
            if editor_save_note(app, t) {
                app.file_dirty.set(true);
            }
        }

        let kind = preview_state_kind(app);
        if preview_state::is_path(app, &full)
            && !app.file_dirty.get()
            && (kind == FILE_KIND_VIDEO
                || kind == FILE_KIND_AUDIO
                || app.buffer.get().is_some_and(|b| b.char_count() > 0))
        {
            if !app.switching_ws.get() {
                app_emit(app, APP_EVENT_LAYOUT_CHANGED);
            }
            return;
        }
        if !app.switching_ws.get() && preview_state::name(app).as_ref() != Some(&name) {
            preview_state_set_raw(app, FALSE);
            preview_state_set_zoom(app, 1.0);
        }
        app.file_dirty.set(false);
        load_file_content(app, &name, &full);
        preview_state::set_file(app, Some(&full), Some(&name));
        watch_file(app, Some(&full));
    }

    if !app.switching_ws.get() {
        app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    }
    app_emit(app, APP_EVENT_STATUS_CHANGED);
}
