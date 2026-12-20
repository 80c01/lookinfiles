//! Editor tabs (editor/editor.rs): opening files, buffers and untitled
//! tabs, the current tab, split views, closing, the workspaces' tabs, the
//! dedicated editor panel, saving and the preview the saves update.

use crate::latex::latex_build::{latex_build_saved, latex_build_show_pdf};
use crate::preview::preview_state::{preview_state_kind, preview_state_path, preview_state_set_file,
                                 preview_state_set_from_editor, preview_state_set_raw, preview_state_set_zoom};
use crate::core::app_events::{app_emit, app_layout_begin, app_notice, APP_EVENT_CHROME_CHANGED,
                              APP_EVENT_FILES_CHANGED, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT,
                              APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{AppData, EditorMode, EditorTab};
use crate::core::file_types::{file_content_is_text, file_kind_from_name, file_kind_is_media, file_kind_is_renderable,
                              file_kind_of_path, is_org_file};
use crate::core::text_encoding;
use crate::core::vfs::{vfs_file_test, vfs_is_remote};
use crate::editor::editor_defs::{EditorMoveDirection, EDITOR_MODE_ORGMODE};
use crate::editor::editor_modes::{editor_modes_apply_mode, editor_modes_free_tab, editor_modes_update_status,
                                  editor_tab_file_text, editor_tab_label_update};
use crate::editor::editor_notebooks::{after_current_removed, cleanup_notebook, editor_get_all_notebooks,
                                      editor_move_other_pages, editor_move_tab_dedicated, editor_page_is_movable,
                                      editor_update_panel_visibilities, nbk, notebook_of_page, page_set_draggable,
                                      split_notebook, tab_notebook, target_notebook, wid};
use crate::editor::editor_remote::editor_remote_open;
use crate::editor::editor_tab_menu::editor_tab_label_connect;
use crate::editor::editor_view::{editor_view_active, editor_view_build, editor_view_release, editor_view_twin};
use crate::editor::editor_watch::{editor_watch_before_save, editor_watch_is_reloading, editor_watch_record,
                                  editor_watch_sync_view, EDITOR_WATCH_SAVE_OK, EDITOR_WATCH_SAVE_RELOADED};
use crate::editor::file_save::file_save_text;
use crate::explorer::explorer_tree::explorer_tree_get_selected;
use crate::explorer::fs_watch::monitor_file;
use crate::explorer::nav_history::nav_history_file_opened;
use crate::gettext::tr;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::theme::icons::file_type_label_new;
use crate::widgets::dialog::{window_of, AppDialog};
use crate::gtk_glue::borrow_c;
use crate::widgets::diff_gutter::{diff_gutter_get_line_numbers, diff_gutter_set_line_numbers};
use crate::widgets::focus_route::{focus_route_focus_page, focus_route_get, focus_route_return,
                                  focus_route_return_target, FocusInfo};
use crate::widgets::minimap::{minimap_update_visibility, minimap_view_enabled, minimap_view_set_enabled,
                              minimap_view_update_visibility};
use gtk4::ffi as gtk;
use gtk4::ffi::{GtkNotebook, GtkTextBuffer, GtkWidget};
use gtk4::glib::translate::IntoGlibPtr;
use gtk4::prelude::ObjectType as _;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use crate::core::app_events::APP_EVENT_PREVIEW_STALE;

pub use crate::editor::editor_defs::{EDITOR_MOVE_DOWN, EDITOR_MOVE_LEFT, EDITOR_MOVE_RIGHT, EDITOR_MOVE_UP,
                                     TAB_ACTION_CLOSE, TAB_ACTION_COMPARE_HEAD, TAB_ACTION_COMPARE_SAVED,
                                     TAB_ACTION_COMPARE_SELECT, TAB_ACTION_COMPARE_WITH, TAB_ACTION_COPY_NAME,
                                     TAB_ACTION_COPY_PATH, TAB_ACTION_COPY_RELATIVE, TAB_ACTION_LINE_NUMBERS,
                                     TAB_ACTION_MINIMAP, TAB_ACTION_MODE_EMACS, TAB_ACTION_MODE_NOTEPAD,
                                     TAB_ACTION_MODE_VIM, TAB_ACTION_MOVE_DOWN, TAB_ACTION_MOVE_LEFT,
                                     TAB_ACTION_MOVE_RIGHT, TAB_ACTION_MOVE_UP, TAB_ACTION_PAGE_EXTRA,
                                     TAB_ACTION_PREVIEW_UPDATES, TAB_ACTION_RELOAD, TAB_ACTION_SPLIT_DOWN,
                                     TAB_ACTION_SPLIT_RIGHT, TAB_ACTION_TAGBAR, TAB_ACTION_WRAP};

pub use crate::editor::editor_defs::EDIT_MAX_BYTES;
use crate::core::file_types::FILE_SNIFF_BYTES;
use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};
// PaneZone (pane_geometry.rs)
use crate::widgets::pane_geometry::{PANE_ZONE_BOTTOM, PANE_ZONE_LEFT, PANE_ZONE_RIGHT, PANE_ZONE_TOP};

/// Opens a file in a page of its own (editor.rs)
pub type EditorOpenHook =
    Option<unsafe extern "C" fn(app: *mut AppData, name: *const c_char, full: *const c_char, dedicated: Gboolean) -> Gboolean>;

/// The close (or extra item) callback of a movable page's tab menu (editor.rs)
pub type EditorPageCloseFunc = unsafe extern "C" fn(child: *mut GtkWidget, data: *mut c_void);

static OPEN_HOOK: std::sync::Mutex<EditorOpenHook> = std::sync::Mutex::new(None);
/// Pending status bar refresh after a page switch
static STATUS_IDLE_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

unsafe fn iter() -> gtk::GtkTextIter {
    std::mem::zeroed()
}

/// The bytes of a C string
unsafe fn bytes<'a>(s: *const c_char) -> &'a [u8] {
    if s.is_null() {
        b""
    } else {
        CStr::from_ptr(s).to_bytes()
    }
}

/// A C string of bytes (without NUL in them)
fn cstring(b: Vec<u8>) -> std::ffi::CString {
    std::ffi::CString::new(b).unwrap_or_default()
}

unsafe fn has_suffix(s: *const c_char, suffix: &CStr) -> bool {
    !s.is_null() && glib::g_str_has_suffix(s, suffix.as_ptr()) != FALSE
}

/// A new text buffer, a GtkSourceBuffer with GtkSourceView (its one
/// reference handed over)
fn new_buffer() -> *mut GtkTextBuffer {
    crate::gtk_glue::adopt();
    #[cfg(have_gsv)]
    let buffer = gtk4::prelude::Cast::upcast::<gtk4::TextBuffer>(sourceview5::Buffer::new(None));
    #[cfg(not(have_gsv))]
    let buffer = gtk4::TextBuffer::new(None);
    buffer.into_glib_ptr()
}

/// The tabs of app->editors
unsafe fn tabs(app: *mut AppData) -> Vec<*mut EditorTab> {
    let mut v = Vec::new();
    let mut l = (*app).editors;
    while !l.is_null() {
        v.push((*l).data as *mut EditorTab);
        l = (*l).next;
    }
    v
}

/// The tab whose container is child, or NULL
unsafe fn tab_of_child(app: *mut AppData, child: *mut GtkWidget) -> *mut EditorTab {
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && (*t).container == child {
            return t;
        }
        l = (*l).next;
    }
    null_mut()
}

unsafe fn current_ws_valid(app: *mut AppData) -> bool {
    (*app).current_ws >= 0 && (*app).current_ws < (*app).num_workspaces
}

/// Show box (the editor panel or the viewer) when hidden
unsafe fn show_box(app: *mut AppData, b: *mut GtkWidget, dedicated: bool) {
    if !b.is_null() && gtk::gtk_widget_get_visible(b) == FALSE {
        app_layout_begin(app);
        gtk::gtk_widget_set_visible(b, TRUE);
        if dedicated {
            (*app).editor_dedicated = TRUE;
            if current_ws_valid(app) {
                (*app).workspaces[(*app).current_ws as usize].editor_dedicated = TRUE;
            }
        }
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
}

/// The panel a new tab goes to shows
unsafe fn show_target_panel(app: *mut AppData) {
    if (*app).editor_dedicated != FALSE {
        show_box(app, (*app).editor_box, true);
    } else {
        show_box(app, (*app).viewer_box, false);
    }
}

/// Switch to t, an open tab (its panel shown, focused)
unsafe fn switch_to(app: *mut AppData, t: *mut EditorTab) -> *mut EditorTab {
    let t = editor_view_active(t); // split: the view in use
    let t_nb = tab_notebook(app, t).map_or(null_mut(), |n| n.as_ptr());
    if t_nb.cast() != (*app).notebook {
        show_box(app, (*app).editor_box, false);
    } else {
        show_box(app, (*app).viewer_box, false);
    }
    let target_page = gtk::gtk_notebook_page_num(t_nb, (*t).container);
    if target_page >= 0 {
        gtk::gtk_notebook_set_current_page(t_nb, target_page);
    }
    if !(*t).view.is_null() {
        gtk::gtk_widget_grab_focus((*t).view);
    }
    (*app).last_focused_editor = t;
    t
}

/// Show or hide the line numbers of tab (NULL: the current editor tab)
///
/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs.
pub unsafe extern "C" fn editor_toggle_line_numbers(app: *mut AppData, tab: *mut EditorTab) {
    let tab = if tab.is_null() { editor_current_tab(app) } else { tab };
    if tab.is_null() || (*tab).view.is_null() {
        return;
    }
    let shown = diff_gutter_get_line_numbers((*tab).view);
    diff_gutter_set_line_numbers((*tab).view, if shown != FALSE { -1 } else { 0 });
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_current_tab(app: *mut AppData) -> *mut EditorTab {
    if app.is_null() || (*app).editors.is_null() {
        return null_mut();
    }
    if !(*app).last_focused_editor.is_null() {
        if tabs(app).contains(&(*app).last_focused_editor) {
            return (*app).last_focused_editor;
        }
        (*app).last_focused_editor = null_mut();
    }

    for t in tabs(app) {
        if !t.is_null() && !(*t).view.is_null() && gtk::gtk_widget_has_focus((*t).view) != FALSE {
            (*app).last_focused_editor = t;
            return t;
        }
    }

    if !(*app).editor_box.is_null() && gtk::gtk_widget_get_visible((*app).editor_box) != FALSE {
        let nbs = editor_get_all_notebooks(app);
        for i in 0..(*nbs).len {
            let nb = *(*nbs).pdata.add(i as usize) as *mut GtkNotebook;
            let p = gtk::gtk_notebook_get_current_page(nb);
            if p >= 0 {
                let child = gtk::gtk_notebook_get_nth_page(nb, p);
                let t = tab_of_child(app, child);
                if !t.is_null() {
                    glib::g_ptr_array_unref(nbs);
                    return t;
                }
            }
        }
        glib::g_ptr_array_unref(nbs);
    }

    if !(*app).notebook.is_null() {
        // Pages other than editor tabs (Preview, Git, References) match no tab
        let p = gtk::gtk_notebook_get_current_page((*app).notebook.cast());
        if p >= 0 {
            let child = gtk::gtk_notebook_get_nth_page((*app).notebook.cast(), p);
            let t = tab_of_child(app, child);
            if !t.is_null() {
                return t;
            }
        }
    }

    (*(*app).editors).data as *mut EditorTab
}

/// # Safety
/// `data` NULL or an editor tab.
pub unsafe extern "C" fn on_editor_modified_changed(_buffer: *mut GtkTextBuffer, data: *mut c_void) {
    let tab = data as *mut EditorTab;
    if tab.is_null() {
        return; // (the C crashed: the handler always has its tab)
    }
    if (*tab).is_buffer != FALSE
       && gtk::gtk_text_buffer_get_modified((*tab).buffer) != FALSE
       && !crate::editor::editor_defs::tab_buffer(tab).is_some_and(|b| editor_watch_is_reloading(&b))
    {
        if !(*tab).path.is_null() {
            // Automatically back buffer to ~/.config file so user doesn't lose changes
            editor_tab_write(tab, (*tab).path, null_mut());
        }
        gtk::gtk_text_buffer_set_modified((*tab).buffer, FALSE);
    }
    editor_tab_label_update(tab);
    // Mode line flags (Emacs -U:**-, Vim [+]) follow saves right away
    editor_modes_update_status(tab);
}

/// # Safety
/// `buffer` a GtkSourceBuffer (with GtkSourceView), `name` NULL or a string.
pub unsafe extern "C" fn editor_apply_language(buffer: *mut GtkTextBuffer, name: *const c_char) {
    #[cfg(have_gsv)]
    {
        let buffer: gtk4::glib::translate::Borrowed<gtk4::TextBuffer> = gtk4::glib::translate::from_glib_borrow(buffer);
        apply_language(&buffer, crate::glib::cstr(name));
    }
    #[cfg(not(have_gsv))]
    {
        let _ = (buffer, name);
    }
}

/// The language of a file named name (its content type guessed from the
/// name) set on buffer, highlighted when one is found
#[cfg(have_gsv)]
fn apply_language(buffer: &gtk4::TextBuffer, name: Option<&[u8]>) {
    use gtk4::prelude::*;
    use sourceview5::prelude::*;
    let Some(buffer) = buffer.downcast_ref::<sourceview5::Buffer>() else { return };
    let name = name.map(|n| crate::glib::path_from_bytes(n));
    let (ctype, _) = gtk4::gio::content_type_guess(name.as_deref(), None);
    let lang = sourceview5::LanguageManager::default().guess_language(name.as_deref(), Some(ctype.as_str()));
    buffer.set_language(lang.as_ref());
    buffer.set_highlight_syntax(lang.is_some());
}

/// # Safety
/// Called from the interface thread.
pub unsafe extern "C" fn editor_set_open_hook(hook: EditorOpenHook) {
    *OPEN_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = hook;
}

/// The hook opens full (not open in an editor tab) in a page of its own
unsafe fn open_by_hook(app: *mut AppData, name: *const c_char, full: *const c_char, dedicated: bool) -> bool {
    let Some(hook) = *OPEN_HOOK.lock().unwrap_or_else(|e| e.into_inner()) else { return false };
    if !editor_find_tab(app, full).is_null() {
        return false;
    }
    hook(app, name, full, dedicated as Gboolean) != FALSE
}

/// # Safety
/// `app` NULL or the application, `name` / `full` NULL or strings,
/// `keep_focus` NULL or a widget.
pub unsafe extern "C" fn editor_open_dedicated(app: *mut AppData, name: *const c_char, full: *const c_char,
                                               keep_focus: *mut GtkWidget) -> *mut EditorTab {
    if app.is_null() || full.is_null() {
        return null_mut();
    }
    if open_by_hook(app, name, full, true) {
        if !keep_focus.is_null() {
            gtk::gtk_widget_grab_focus(keep_focus);
        }
        return null_mut(); // a page of its own, not an editor tab
    }
    editor_open_text_file(app, name, full);
    let tab = editor_find_tab(app, full);
    if tab.is_null() {
        return null_mut(); // media, too large, unreadable: previewed only
    }
    if tab_notebook(app, tab).is_some_and(|n| n.as_ptr().cast::<GtkWidget>() == (*app).notebook) {
        editor_move_tab_dedicated(app, tab);
    }
    if !keep_focus.is_null() {
        gtk::gtk_widget_grab_focus(keep_focus);
    } else if !(*tab).view.is_null() {
        gtk::gtk_widget_grab_focus((*tab).view);
        (*app).last_focused_editor = tab;
    }
    tab
}

/// The tab of a file whose saves update the preview, selected or focused,
/// shows its file there (as saved; a LaTeX document: its PDF when built)
unsafe fn show_tab_in_preview(app: *mut AppData, tab: *mut EditorTab) {
    if (*app).switching_ws != FALSE
       || editor_tab_updates_preview(tab) == FALSE
       || editor_preview_paused(app, (*tab).path) != FALSE
       || glib::g_strcmp0(preview_state_path(app), (*tab).path) == 0
    {
        return;
    }
    if has_suffix((*tab).path, c".tex") {
        latex_build_show_pdf(app, (*tab).path);
    } else {
        update_preview_after_save(app, tab);
    }
}

/// tab's view, which shows its file in the preview when focused (from the
/// explorer: no tab switch)
unsafe fn build_view(app: *mut AppData, tab: *mut EditorTab, buffer: *mut GtkTextBuffer) {
    editor_view_build(app, tab, buffer);
    (*tab).preview_paused = ((*app).settings.update_preview == FALSE) as Gboolean; // Preferences → Editor
    let focus = gtk4::EventControllerFocus::new();
    // SAFETY: the tab of the view, which it outlives (the controller goes
    // with the view)
    focus.connect_enter(move |_| unsafe { show_tab_in_preview((*tab).app, tab) });
    // SAFETY: the tab's view, a live widget (not floating)
    let view: gtk4::Widget = gtk4::glib::translate::from_glib_none((*tab).view);
    gtk4::prelude::WidgetExt::add_controller(&view, focus);
}

unsafe extern "C" fn on_modified_changed_cb(buffer: *mut GtkTextBuffer, data: *mut c_void) {
    on_editor_modified_changed(buffer, data);
}

/// Give tab (its view built) a page with a title in target_nb, make it
/// current and focus it
unsafe fn editor_tab_add_page(app: *mut AppData, tab: *mut EditorTab, target_nb: *mut GtkNotebook) {
    (*tab).tab_label = file_type_label_new((*tab).name, c"".as_ptr());
    editor_tab_label_update(tab);

    editor_tab_label_connect(tab);

    let page = gtk::gtk_notebook_append_page(target_nb, (*tab).container, (*tab).tab_label);
    if let (Some(n), Some(c)) = (nbk(target_nb), wid((*tab).container)) {
        page_set_draggable(&n, &c);
    }
    gobject::g_object_ref((*tab).container.cast());
    gobject::g_object_ref((*tab).tab_label.cast());
    gtk::gtk_notebook_set_current_page(target_nb, page);
    gtk::gtk_widget_grab_focus((*tab).view);

    minimap_view_update_visibility((*tab).minimap);

    let cb: unsafe extern "C" fn(*mut GtkTextBuffer, *mut c_void) = on_modified_changed_cb;
    gobject::g_signal_connect_data((*tab).buffer.cast(), c"modified-changed".as_ptr(),
                                   Some(std::mem::transmute::<_, unsafe extern "C" fn()>(cb)), tab.cast(), None, 0);

    (*app).editors = glib::g_list_append((*app).editors, tab.cast());
    (*app).last_focused_editor = tab;
    if (*app).editor_dedicated != FALSE && !(*app).editor_box.is_null() {
        gtk::gtk_widget_set_visible((*app).editor_box, TRUE);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    if current_ws_valid(app) {
        let ws = &mut (*app).workspaces[(*app).current_ws as usize];
        ws.editors = (*app).editors;
        ws.notebook_page = page;
    }
    minimap_update_visibility(app);
    app_emit(app, APP_EVENT_CHROME_CHANGED); // the split button shows with a tab
}

/// # Safety
/// `app` NULL or the application, `name` / `full` NULL or strings.
pub unsafe extern "C" fn editor_open_file(app: *mut AppData, name: *const c_char, full: *const c_char) {
    if !app.is_null() && !full.is_null() && open_by_hook(app, name, full, false) {
        return;
    }
    editor_open_text_file(app, name, full);
}

/// Set the text of the main viewer's buffer to msg
unsafe fn viewer_message(app: *mut AppData, msg: Vec<u8>) {
    let msg = cstring(msg);
    gtk::gtk_text_buffer_set_text((*app).buffer, msg.as_ptr(), -1);
}

/// # Safety
/// `app` the application, `name` / `full` NULL or strings.
pub unsafe extern "C" fn editor_open_text_file(app: *mut AppData, name: *const c_char, full: *const c_char) {
    let kind = if glib::g_strcmp0(full, preview_state_path(app)) == 0 {
        preview_state_kind(app)
    } else {
        file_kind_of_path(crate::glib::cstr(full).unwrap_or_default(), crate::glib::cstr(name).unwrap_or_default())
    };
    if file_kind_is_media(kind) {
        // Images, PDFs, Videos, and Audio are previewed in the main viewer tab
        if !(*app).viewer_box.is_null() && gtk::gtk_widget_get_visible((*app).viewer_box) == FALSE {
            app_layout_begin(app);
            gtk::gtk_widget_set_visible((*app).viewer_box, TRUE);
            app_emit(app, APP_EVENT_CHROME_CHANGED);
            app_emit(app, APP_EVENT_LAYOUT_REBUILT);
        }
        if !(*app).notebook.is_null() {
            gtk::gtk_notebook_set_current_page((*app).notebook.cast(), 0);
        }
        return;
    }

    let target_nb = target_notebook(app).map_or(null_mut(), |n| n.as_ptr());
    if target_nb.is_null() {
        return;
    }
    nav_history_file_opened(app, crate::glib::cstr(full));

    // Already open: switch to its existing tab
    for t in tabs(app) {
        if glib::g_strcmp0((*t).path, full) == 0 {
            switch_to(app, t);
            return;
        }
    }

    if vfs_is_remote(crate::glib::cstr(full).unwrap_or_default()) {
        // read over SFTP, off the interface thread
        editor_remote_open(app, bytes(name), bytes(full));
        return;
    }
    let mut st: libc::stat = std::mem::zeroed();
    if full.is_null() || libc::stat(full, &mut st) != 0 {
        let mut m = b"[ Cannot read: ".to_vec();
        m.extend_from_slice(if name.is_null() { b"(null)" } else { bytes(name) });
        m.extend_from_slice(b" ]");
        viewer_message(app, m);
        return;
    }
    if st.st_size as i64 > EDIT_MAX_BYTES {
        let mut m = b"[ ".to_vec();
        m.extend_from_slice(if name.is_null() { b"(null)" } else { bytes(name) });
        m.extend_from_slice(format!(" is too large to edit ({} bytes, limit {}) ]", st.st_size as i64, EDIT_MAX_BYTES)
                            .as_bytes());
        viewer_message(app, m);
        return;
    }

    let mut contents: *mut c_char = null_mut();
    let mut len: usize = 0;
    if glib::g_file_get_contents(full, (&mut contents as *mut *mut c_char).cast(), &mut len, null_mut()) == FALSE {
        let mut m = b"[ Cannot read: ".to_vec();
        m.extend_from_slice(if name.is_null() { b"(null)" } else { bytes(name) });
        m.extend_from_slice(b" ]");
        viewer_message(app, m);
        return;
    }
    editor_open_contents(app, name, full, contents, len);
}

/// Open contents (taken, valid or not as UTF-8) as the text of full
///
/// # Safety
/// `app` the application, `name` / `full` strings, `contents` (len bytes and
/// a NUL) allocated with g_malloc, taken.
pub unsafe extern "C" fn editor_open_contents(app: *mut AppData, name: *const c_char, full: *const c_char,
                                              mut contents: *mut c_char, mut len: usize) {
    let target_nb = target_notebook(app).map_or(null_mut(), |n| n.as_ptr());
    if target_nb.is_null() {
        glib::g_free(contents.cast());
        return;
    }
    // A text buffer takes valid UTF-8 only: binary files are not edited (an
    // empty buffer saved would erase them), other encodings are converted
    if glib::g_utf8_validate(contents as *const u8, len as isize, null_mut()) == FALSE {
        if !file_content_is_text(std::slice::from_raw_parts(contents as *const u8, len.min(FILE_SNIFF_BYTES))) {
            glib::g_free(contents.cast());
            let mut m = bytes_or_null(name);
            m.extend_from_slice(b" is a binary file: previewed, not edited");
            let m = cstring(m);
            app_notice(app, m.as_ptr(), FALSE);
            return;
        }
        let (utf8, encoding) = text_encoding::to_utf8(std::slice::from_raw_parts(contents.cast(), len));
        glib::g_free(contents.cast());
        contents = gtk4::glib::translate::IntoGlibPtr::into_glib_ptr(utf8);
        len = libc::strlen(contents);
        let mut m = bytes_or_null(name);
        m.extend_from_slice(b" read as ");
        m.extend_from_slice(encoding.to_bytes());
        m.extend_from_slice(b": saving writes UTF-8");
        let m = cstring(m);
        app_notice(app, m.as_ptr(), FALSE);
    }

    show_target_panel(app);

    let tab: *mut EditorTab = glib::g_malloc0(std::mem::size_of::<EditorTab>()).cast();
    (*tab).path = glib::g_strdup(full);
    (*tab).name = glib::g_strdup(name);
    (*tab).app = app;
    (*tab).nb = target_nb.cast();
    let text = std::slice::from_raw_parts(contents.cast(), len);
    (*tab).line_ending = text_encoding::line_ending_detect(text).as_ptr();
    // The buffer holds the lines without the final break: a text view would
    // show it as one more, empty, line
    (*tab).final_break = text_encoding::final_break(text).as_ptr();
    *contents.add(len - libc::strlen((*tab).final_break)) = 0;
    let cfg = glib::g_get_user_config_dir();
    (*tab).is_buffer = (!cfg.is_null() && glib::g_str_has_prefix(full, cfg) != FALSE) as Gboolean;
    (*tab).mode = if is_org_file(crate::glib::cstr(name).unwrap_or_default()) { EDITOR_MODE_ORGMODE } else { (*app).default_editor_mode };
    let buffer = new_buffer();
    gtk::gtk_text_buffer_set_text(buffer, contents, -1);
    // set_text leaves the cursor at the end: start editing at the top
    let mut start = iter();
    gtk::gtk_text_buffer_get_start_iter(buffer, &mut start);
    gtk::gtk_text_buffer_place_cursor(buffer, &start);
    let mut detect_name = glib::g_path_get_basename(full);
    if detect_name.is_null() || *detect_name == 0 {
        glib::g_free(detect_name.cast());
        detect_name = glib::g_strdup(name);
    }
    editor_apply_language(buffer, detect_name);
    glib::g_free(detect_name.cast());
    build_view(app, tab, buffer);
    gtk::gtk_text_buffer_set_modified((*tab).buffer, FALSE);
    editor_tab_add_page(app, tab, target_nb);
    editor_watch_record(tab);
    glib::g_free(contents.cast());
}

/// The bytes of a C string, "(null)" for NULL (as printf's "%s")
unsafe fn bytes_or_null(s: *const c_char) -> Vec<u8> {
    if s.is_null() {
        b"(null)".to_vec()
    } else {
        bytes(s).to_vec()
    }
}

/// # Safety
/// `app` NULL or the application, `name` NULL or a string.
pub unsafe extern "C" fn editor_open_buffer(app: *mut AppData, name: *const c_char, mode: EditorMode) -> *mut EditorTab {
    if app.is_null() || name.is_null() {
        return null_mut();
    }
    let target_nb = target_notebook(app).map_or(null_mut(), |n| n.as_ptr());
    if target_nb.is_null() {
        return null_mut();
    }

    for t in tabs(app) {
        if !t.is_null() && (*t).is_buffer != FALSE && (*t).path.is_null() && glib::g_strcmp0((*t).name, name) == 0 {
            return switch_to(app, t);
        }
    }

    show_target_panel(app);

    let tab: *mut EditorTab = glib::g_malloc0(std::mem::size_of::<EditorTab>()).cast();
    (*tab).path = null_mut();
    (*tab).name = glib::g_strdup(name);
    (*tab).is_buffer = TRUE;
    (*tab).app = app;
    (*tab).nb = target_nb.cast();
    (*tab).line_ending = c"Unix (LF)".as_ptr();
    (*tab).final_break = c"\n".as_ptr();
    (*tab).mode = mode;
    let buffer = new_buffer();
    build_view(app, tab, buffer);
    gtk::gtk_text_buffer_set_modified((*tab).buffer, FALSE);
    editor_tab_add_page(app, tab, target_nb);
    tab
}

/// # Safety
/// `app` NULL or the application, `nb` NULL or a notebook.
pub unsafe extern "C" fn editor_open_untitled(app: *mut AppData, nb: *mut GtkNotebook, mode: EditorMode) -> *mut EditorTab {
    editor_open_untitled_as(app, nb, mode, null_mut())
}

/// # Safety
/// `app` NULL or the application, `nb` NULL or a notebook, `extension` NULL
/// or a string.
pub unsafe extern "C" fn editor_open_untitled_as(app: *mut AppData, nb: *mut GtkNotebook, mode: EditorMode,
                                                 extension: *const c_char) -> *mut EditorTab {
    if app.is_null() || nb.is_null() {
        return null_mut();
    }
    // The first "Untitled-N" no open tab without a file has
    let fmt = tr("Untitled-%d");
    let mut name: *mut c_char = null_mut();
    let mut n: c_int = 1;
    while name.is_null() {
        let base = glib::g_strdup_printf(fmt.as_ptr(), n);
        name = if extension.is_null() {
            glib::g_strdup(base)
        } else {
            glib::g_strconcat(base, extension, std::ptr::null::<c_char>())
        };
        glib::g_free(base.cast());
        for t in tabs(app) {
            if !t.is_null() && (*t).path.is_null() && glib::g_strcmp0((*t).name, name) == 0 {
                glib::g_free(name.cast());
                name = null_mut();
                break;
            }
        }
        n += 1;
    }
    let tab: *mut EditorTab = glib::g_malloc0(std::mem::size_of::<EditorTab>()).cast();
    (*tab).name = name;
    (*tab).app = app;
    (*tab).nb = nb.cast();
    (*tab).line_ending = c"Unix (LF)".as_ptr();
    (*tab).final_break = c"\n".as_ptr();
    (*tab).mode = mode;
    let buffer = new_buffer();
    if !extension.is_null() {
        editor_apply_language(buffer, name); // highlighted as its kind
    }
    build_view(app, tab, buffer);
    gtk::gtk_text_buffer_set_modified((*tab).buffer, FALSE);
    editor_tab_add_page(app, tab, nb);
    tab
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs.
pub unsafe extern "C" fn editor_split_tab(app: *mut AppData, tab: *mut EditorTab, dir: EditorMoveDirection) {
    if app.is_null() {
        return;
    }
    let tab = if tab.is_null() { editor_current_tab(app) } else { tab };
    if tab.is_null() || (*tab).buffer.is_null() || (*tab).view.is_null() {
        return;
    }
    // The preview notebook does not split: the dedicated panel does
    if tab_notebook(app, tab).is_some_and(|n| n.as_ptr().cast::<GtkWidget>() == (*app).notebook) {
        editor_move_tab_dedicated(app, tab);
    }
    let nb = tab_notebook(app, tab).map_or(null_mut(), |n| n.as_ptr());
    if nb.is_null() || nb.cast() == (*app).notebook {
        return;
    }
    let side = if dir == EDITOR_MOVE_LEFT {
        PANE_ZONE_LEFT
    } else if dir == EDITOR_MOVE_UP {
        PANE_ZONE_TOP
    } else if dir == EDITOR_MOVE_DOWN {
        PANE_ZONE_BOTTOM
    } else {
        PANE_ZONE_RIGHT
    };
    if let Some(new_nb) = nbk(nb).and_then(|nb| split_notebook(app, &nb, side)) {
        editor_add_view(app, tab, new_nb.as_ptr());
    }
}

/// # Safety
/// `app` the application, `tab` one of its tabs, `nb` an editor notebook.
pub unsafe extern "C" fn editor_add_view(app: *mut AppData, tab: *mut EditorTab, nb: *mut GtkNotebook) -> *mut EditorTab {
    let twin: *mut EditorTab = glib::g_malloc0(std::mem::size_of::<EditorTab>()).cast();
    (*twin).path = glib::g_strdup((*tab).path);
    (*twin).name = glib::g_strdup((*tab).name);
    (*twin).app = app;
    (*twin).nb = nb.cast();
    (*twin).is_buffer = (*tab).is_buffer;
    (*twin).line_ending = (*tab).line_ending;
    (*twin).final_break = (*tab).final_break;
    (*twin).mode = (*tab).mode;
    (*twin).text_mode = (*tab).text_mode;
    build_view(app, twin, (*tab).buffer);
    (*twin).preview_paused = (*tab).preview_paused; // the views of one file share it
    // The view looks like the one it was split from
    diff_gutter_set_line_numbers((*twin).view, if diff_gutter_get_line_numbers((*tab).view) != FALSE { 0 } else { -1 });
    gtk::gtk_text_view_set_wrap_mode((*twin).view.cast(), gtk::gtk_text_view_get_wrap_mode((*tab).view.cast()));
    minimap_view_set_enabled((*twin).minimap, minimap_view_enabled((*tab).minimap));
    editor_tab_add_page(app, twin, nb);
    editor_watch_sync_view(twin);
    editor_update_panel_visibilities(app);
    // Both views share the cursor: show it
    gtk::gtk_text_view_scroll_to_mark((*twin).view.cast(), gtk::gtk_text_buffer_get_insert((*twin).buffer), 0.0, TRUE,
                                      0.0, 0.3);
    editor_modes_update_status(twin);
    twin
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs.
pub unsafe extern "C" fn editor_close_other_views(app: *mut AppData, tab: *mut EditorTab) -> c_int {
    if app.is_null() || tab.is_null() {
        return 0;
    }
    let mut closed = 0;
    let mut t = editor_view_twin(app, tab);
    while !t.is_null() {
        editor_close_tab(app, t); // no question: tab keeps the changes
        closed += 1;
        t = editor_view_twin(app, tab);
    }
    if closed > 0 && !(*tab).view.is_null() {
        (*app).last_focused_editor = tab;
        gtk::gtk_widget_grab_focus((*tab).view);
    }
    closed
}

/// # Safety
/// `app` NULL or the application, `path` NULL or a string.
pub unsafe extern "C" fn editor_find_tab(app: *mut AppData, path: *const c_char) -> *mut EditorTab {
    if app.is_null() || path.is_null() {
        return null_mut();
    }
    let want = glib::g_canonicalize_filename(path, null_mut());
    let mut found: *mut EditorTab = null_mut();
    for t in tabs(app) {
        if (*t).path.is_null() {
            continue;
        }
        let have = glib::g_canonicalize_filename((*t).path, null_mut());
        if glib::g_strcmp0(have, want) == 0 {
            found = editor_view_active(t); // split: the view in use
        }
        glib::g_free(have.cast());
        if !found.is_null() {
            break;
        }
    }
    glib::g_free(want.cast());
    found
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_center_cursor(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).view.is_null() || (*tab).buffer.is_null() {
        return;
    }
    // scroll_to_mark waits for line validation: works for a tab just opened
    gtk::gtk_text_view_scroll_to_mark((*tab).view.cast(), gtk::gtk_text_buffer_get_insert((*tab).buffer), 0.0, TRUE,
                                      0.0, 0.5);
    // Centre again once the current event is handled: a later
    // scroll_mark_onscreen() (the Vim mode after a command) would otherwise
    // replace the pending scroll and leave the line at the bottom. Before
    // the next layout (GDK_PRIORITY_REDRAW).
    // SAFETY: the tab's view, a GtkTextView (not floating)
    let view: gtk4::TextView = gtk4::glib::translate::from_glib_none((*tab).view.cast::<gtk::GtkTextView>());
    gtk4::glib::idle_add_local_full(gtk4::glib::Priority::HIGH_IDLE, move || {
        use gtk4::prelude::*;
        let buffer = view.buffer();
        view.scroll_to_mark(&buffer.get_insert(), 0.0, true, 0.0, 0.5);
        gtk4::glib::ControlFlow::Break
    });
}

/// # Safety
/// `app` NULL or the application, `path` NULL or a string.
pub unsafe extern "C" fn editor_open_at(app: *mut AppData, path: *const c_char, line: c_int, index: c_int) -> *mut EditorTab {
    if app.is_null() || path.is_null() {
        return null_mut();
    }
    let mut tab = editor_find_tab(app, path);
    if !tab.is_null() {
        editor_open_file(app, (*tab).name, (*tab).path);
    } else {
        if !vfs_file_test(crate::glib::cstr(path).unwrap_or_default(), glib::G_FILE_TEST_IS_REGULAR as c_int) {
            return null_mut();
        }
        let name = glib::g_path_get_basename(path);
        editor_open_file(app, name, path);
        glib::g_free(name.cast());
        tab = editor_find_tab(app, path);
    }
    if tab.is_null() || (*tab).buffer.is_null() {
        return null_mut();
    }

    let lines = gtk::gtk_text_buffer_get_line_count((*tab).buffer);
    let line = line.max(0).min(lines - 1);
    let mut it = iter();
    gtk::gtk_text_buffer_get_iter_at_line((*tab).buffer, &mut it, line);
    // Clamp to the line content, newline excluded
    let mut end = it;
    if gtk::gtk_text_iter_ends_line(&end) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut end);
    }
    let mut index = index.max(0).min(gtk::gtk_text_iter_get_line_index(&end));
    // Inside a UTF-8 character: its start (the C gave GTK that index: an
    // assertion, the program aborted)
    let text = gtk::gtk_text_iter_get_text(&it, &end);
    if !text.is_null() {
        let bytes = CStr::from_ptr(text).to_bytes();
        while index > 0 && (index as usize) < bytes.len() && (bytes[index as usize] & 0xC0) == 0x80 {
            index -= 1;
        }
        glib::g_free(text.cast());
    }
    gtk::gtk_text_iter_set_line_index(&mut it, index);
    gtk::gtk_text_buffer_place_cursor((*tab).buffer, &it);
    if !(*tab).view.is_null() {
        gtk::gtk_widget_grab_focus((*tab).view);
    }
    (*app).last_focused_editor = tab;
    editor_modes_update_status(tab);
    editor_center_cursor(tab);
    tab
}

unsafe extern "C" fn emit_status_changed_idle(data: *mut c_void) -> Gboolean {
    STATUS_IDLE_ID.store(0, std::sync::atomic::Ordering::Relaxed);
    app_emit(data.cast(), APP_EVENT_STATUS_CHANGED);
    FALSE
}

/// # Safety
/// `notebook` a notebook, `data` NULL or the application.
pub unsafe extern "C" fn on_editor_switch_page_changed(notebook: *mut GtkNotebook, _page: *mut GtkWidget, page_num: c_uint,
                                                       data: *mut c_void) {
    let app = data as *mut AppData;
    if app.is_null() {
        return;
    }

    if (*app).switching_ws == FALSE && current_ws_valid(app) {
        (*app).workspaces[(*app).current_ws as usize].notebook_page = page_num as c_int;
    }

    if notebook.cast() == (*app).notebook && page_num == 0 && !preview_state_path(app).is_null() {
        for t in tabs(app) {
            if !t.is_null() && glib::g_strcmp0((*t).path, preview_state_path(app)) == 0 {
                if !(*t).buffer.is_null()
                   && ((*t).is_buffer != FALSE || gtk::gtk_text_buffer_get_modified((*t).buffer) != FALSE)
                {
                    editor_tab_write(t, (*t).path, null_mut());
                    gtk::gtk_text_buffer_set_modified((*t).buffer, FALSE);
                    editor_tab_label_update(t);
                }
                (*app).file_dirty = FALSE;
                if editor_preview_paused(app, (*t).path) == FALSE {
                    app_emit(app, APP_EVENT_PREVIEW_STALE);
                }
                break;
            }
        }
    }

    let cur_child = gtk::gtk_notebook_get_nth_page(notebook, page_num as c_int);
    if !cur_child.is_null() {
        let t = tab_of_child(app, cur_child);
        if !t.is_null() {
            (*app).last_focused_editor = t;
            show_tab_in_preview(app, t);
            minimap_view_update_visibility((*t).minimap);
            editor_modes_update_status(t);
        }
    }
    // Also on the preview page: the bar then shows the default editor mode.
    // "switch-page" runs before the notebook changes its current page and
    // moves the focus, so refresh once the switch is done.
    if STATUS_IDLE_ID.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        STATUS_IDLE_ID.store(glib::g_idle_add(Some(emit_status_changed_idle), app.cast()), std::sync::atomic::Ordering::Relaxed);
    }
    minimap_update_visibility(app);
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs.
pub unsafe extern "C" fn editor_confirm_discard(app: *mut AppData, tab: *mut EditorTab) -> Gboolean {
    if tab.is_null() || (*tab).is_buffer != FALSE || gtk::gtk_text_buffer_get_modified((*tab).buffer) == FALSE {
        return TRUE;
    }
    if !editor_view_twin(app, tab).is_null() {
        return TRUE; // another view of the file keeps the changes
    }
    let window = if app.is_null() { None } else { window_of((*app).window) };
    let dlg = AppDialog::new(Some(&tr("Unsaved Changes").to_string_lossy()), window.as_deref());
    let cancel = dlg.add_button(&tr("_Cancel").to_string_lossy(), APP_RESPONSE_CANCEL);
    dlg.add_button(&tr("Close _Without Saving").to_string_lossy(), APP_RESPONSE_OK);
    let message = glib::g_strdup_printf(tr("%s has unsaved changes. Close anyway?").as_ptr(), (*tab).name);
    let label = gtk::gtk_label_new(message);
    glib::g_free(message.cast());
    gtk::gtk_label_set_wrap(label.cast(), TRUE);
    gtk::gtk_label_set_max_width_chars(label.cast(), 60);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_set_margin_top(label, 14);
    gtk::gtk_widget_set_margin_bottom(label, 14);
    gtk::gtk_widget_set_margin_start(label, 16);
    gtk::gtk_widget_set_margin_end(label, 16);
    gtk4::prelude::BoxExt::append(&dlg.content_area(), &*borrow_c(label));
    // Destructive choice: Enter keeps the changes
    dlg.set_default_response(APP_RESPONSE_CANCEL);

    let response = dlg.run(Some(&cancel));
    dlg.destroy();
    (response == APP_RESPONSE_OK) as Gboolean
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs (freed).
pub unsafe extern "C" fn editor_close_tab(app: *mut AppData, tab: *mut EditorTab) {
    if app.is_null() || tab.is_null() {
        return;
    }
    if editor_confirm_discard(app, tab) == FALSE {
        return;
    }

    if !(*tab).buffer.is_null() && (*tab).is_buffer != FALSE && !(*tab).path.is_null() {
        editor_tab_write(tab, (*tab).path, null_mut());
        gtk::gtk_text_buffer_set_modified((*tab).buffer, FALSE);
    }

    let closed_path = glib::g_strdup((*tab).path);

    editor_view_release(tab);

    // The focus goes back to the pane used before this tab
    let focus_back = focus_route_return_target(app, (*tab).container);

    let nb_widget: *mut GtkWidget = if !(*tab).nb.is_null() { (*tab).nb } else { target_notebook(app).map_or(null_mut(), |n| n.as_ptr()).cast() };
    let nb: *mut GtkNotebook = nb_widget.cast();
    if !nb.is_null() {
        let page_idx = gtk::gtk_notebook_page_num(nb, (*tab).container);
        if page_idx >= 0 {
            let was_current = (gtk::gtk_notebook_get_current_page(nb) == page_idx) as Gboolean;
            gtk::gtk_notebook_remove_page(nb, page_idx);
            if let Some(n) = nbk(nb) {
                after_current_removed(app, &n, was_current != FALSE);
            }
        }
    }

    (*app).editors = glib::g_list_remove((*app).editors, tab.cast());
    if (*app).last_focused_editor == tab {
        (*app).last_focused_editor = null_mut();
    }

    if !nb_widget.is_null() && nb_widget != (*app).notebook && gtk::gtk_notebook_get_n_pages(nb) == 0 {
        if let Some(w) = wid(nb_widget) {
            cleanup_notebook(app, &w);
        }
    }

    editor_update_panel_visibilities(app);
    focus_route_return(app, focus_back, (*tab).container);

    if current_ws_valid(app) {
        (*app).workspaces[(*app).current_ws as usize].editors = (*app).editors;
        let cur = if !(*app).editor_notebook.is_null() && gtk::gtk_widget_get_visible((*app).editor_box) != FALSE {
            gtk::gtk_notebook_get_current_page((*app).editor_notebook.cast())
        } else if !(*app).notebook.is_null() {
            gtk::gtk_notebook_get_current_page((*app).notebook.cast())
        } else {
            0
        };
        (*app).workspaces[(*app).current_ws as usize].notebook_page = cur.max(0);
    }
    gobject::g_object_unref((*tab).container.cast());
    gobject::g_object_unref((*tab).tab_label.cast());
    editor_modes_free_tab(tab);
    glib::g_free((*tab).path.cast());
    glib::g_free((*tab).name.cast());
    glib::g_free(tab.cast());
    minimap_update_visibility(app);

    if !closed_path.is_null() {
        let viewed = preview_state_path(app);
        let is_viewed = !viewed.is_null() && glib::g_strcmp0(viewed, closed_path) == 0;
        let sel_row = if !(*app).tree.is_null() { explorer_tree_get_selected((*app).tree) } else { null_mut() };
        let is_selected = !sel_row.is_null() && glib::g_strcmp0((*sel_row).path, closed_path) == 0;

        if is_viewed || is_selected {
            if !is_viewed {
                let closed_name = glib::g_path_get_basename(closed_path);
                preview_state_set_file(app, closed_path, closed_name);
                glib::g_free(closed_name.cast());
            }
            (*app).file_dirty = FALSE;
            app_emit(app, APP_EVENT_PREVIEW_STALE);
        }
        glib::g_free(closed_path.cast());
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_close_page(app: *mut AppData, page: c_int) {
    if app.is_null() || page < 0 {
        return;
    }
    let nb = target_notebook(app).map_or(null_mut(), |n| n.as_ptr());
    if nb.is_null() {
        return;
    }
    let child = gtk::gtk_notebook_get_nth_page(nb, page);
    if child.is_null() {
        return;
    }
    let t = tab_of_child(app, child);
    if !t.is_null() {
        editor_close_tab(app, t);
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_close_current(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let cur = editor_current_tab(app);
    if !cur.is_null() {
        editor_close_tab(app, cur);
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_detach_tabs(app: *mut AppData) -> *mut GtkWidget {
    if app.is_null() {
        return null_mut();
    }
    if !(*app).notebook.is_null() {
        // Only the editor tabs leave: Preview, Git and References stay
        let nb: *mut GtkNotebook = (*app).notebook.cast();
        let mut p = gtk::gtk_notebook_get_n_pages(nb) - 1;
        while p >= 0 {
            let child = gtk::gtk_notebook_get_nth_page(nb, p);
            if !tab_of_child(app, child).is_null() {
                gtk::gtk_notebook_remove_page(nb, p);
            }
            p -= 1;
        }
    }
    // The dedicated panel keeps its notebooks, splits and tabs: the whole
    // content leaves the panel and belongs to the workspace until it returns
    let mut panel: *mut GtkWidget = null_mut();
    if !(*app).editor_box.is_null() {
        let child = gtk::gtk_widget_get_first_child((*app).editor_box);
        if !child.is_null() {
            let root = gtk::gtk_widget_get_root(child);
            let focus = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
            if !focus.is_null() && gtk::gtk_widget_is_ancestor(focus, child) != FALSE {
                gtk::gtk_root_set_focus(root, null_mut());
            }
            panel = gobject::g_object_ref(child.cast()).cast();
            gtk::gtk_box_remove((*app).editor_box.cast(), child);
        }
    }
    (*app).editor_notebook = null_mut();
    (*app).editors = null_mut();
    panel
}

/// # Safety
/// `app` NULL or the application, `editors` a list of tabs (taken), `panel`
/// NULL or a widget (its reference taken).
pub unsafe extern "C" fn editor_attach_tabs(app: *mut AppData, editors: *mut glib::GList, panel: *mut GtkWidget) {
    if app.is_null() {
        if !panel.is_null() {
            gobject::g_object_unref(panel.cast());
        }
        return;
    }
    if !panel.is_null() && !(*app).editor_box.is_null() {
        gtk::gtk_box_append((*app).editor_box.cast(), panel);
    }
    if !panel.is_null() {
        gobject::g_object_unref(panel.cast());
        // A page closed while the workspace was hidden (a canvas) may have
        // left a notebook empty
        let nbs = editor_get_all_notebooks(app);
        for i in 0..(*nbs).len {
            let nb = *(*nbs).pdata.add(i as usize) as *mut GtkWidget;
            if gtk::gtk_notebook_get_n_pages(nb.cast()) == 0 {
                if let Some(w) = wid(nb) {
                    cleanup_notebook(app, &w);
                }
            }
        }
        glib::g_ptr_array_unref(nbs);
    }
    let arr = editor_get_all_notebooks(app);
    (*app).editor_notebook = if (*arr).len > 0 { *(*arr).pdata as *mut GtkWidget } else { null_mut() };
    glib::g_ptr_array_unref(arr);

    let mut l = editors;
    while !l.is_null() {
        let tab = (*l).data as *mut EditorTab;
        if !tab.is_null()
           && !(*tab).container.is_null()
           && !(*tab).tab_label.is_null()
           && (*tab).nb == (*app).notebook
           && !(*app).notebook.is_null()
        {
            let nb: *mut GtkNotebook = (*app).notebook.cast();
            gtk::gtk_notebook_append_page(nb, (*tab).container, (*tab).tab_label);
            if let (Some(n), Some(c)) = (nbk(nb), wid((*tab).container)) {
                page_set_draggable(&n, &c);
            }
        }
        if !tab.is_null() {
            minimap_view_update_visibility((*tab).minimap);
        }
        l = (*l).next;
    }
    (*app).editors = editors;
    editor_update_panel_visibilities(app);
}

/// # Safety
/// `app` NULL or the application, `editors` a list of tabs.
pub unsafe extern "C" fn editor_confirm_discard_workspace(app: *mut AppData, editors: *mut glib::GList) -> Gboolean {
    let mut l = editors;
    while !l.is_null() {
        let tab = (*l).data as *mut EditorTab;
        let mut seen = false; // the file of a split view: asked once
        let mut p = editors;
        while p != l && !seen {
            seen = !tab.is_null() && (*((*p).data as *mut EditorTab)).buffer == (*tab).buffer;
            p = (*p).next;
        }
        if !tab.is_null() && !seen && !(*tab).buffer.is_null() && gtk::gtk_text_buffer_get_modified((*tab).buffer) != FALSE
           && editor_confirm_discard(app, tab) == FALSE
        {
            return FALSE;
        }
        l = (*l).next;
    }
    TRUE
}

/// # Safety
/// `app` NULL or the application, `editors` a list of tabs (freed with them).
pub unsafe extern "C" fn editor_free_tabs(app: *mut AppData, editors: *mut glib::GList, detach_first: Gboolean) {
    if detach_first != FALSE && !app.is_null() {
        let panel = editor_detach_tabs(app);
        if !panel.is_null() {
            gobject::g_object_unref(panel.cast());
        }
    }
    let mut l = editors;
    while !l.is_null() {
        let tab = (*l).data as *mut EditorTab;
        l = (*l).next;
        if tab.is_null() {
            continue;
        }
        // No pointer to a freed tab may stay behind
        if !app.is_null() && (*app).last_focused_editor == tab {
            (*app).last_focused_editor = null_mut();
        }
        editor_view_release(tab);
        if !(*tab).container.is_null() {
            gobject::g_object_unref((*tab).container.cast());
            (*tab).container = null_mut();
        }
        if !(*tab).tab_label.is_null() {
            gobject::g_object_unref((*tab).tab_label.cast());
            (*tab).tab_label = null_mut();
        }
        editor_modes_free_tab(tab);
        glib::g_free((*tab).path.cast());
        glib::g_free((*tab).name.cast());
        glib::g_free(tab.cast());
    }
    glib::g_list_free(editors);
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or a tab.
pub unsafe extern "C" fn editor_set_tab_mode(app: *mut AppData, tab: *mut EditorTab, mode: EditorMode) {
    if tab.is_null() {
        return;
    }
    editor_modes_apply_mode(app, tab, mode);
}

/// The movable page shown in nb, NULL if none (the preview itself)
unsafe fn movable_current_page(nb: *mut GtkNotebook) -> *mut GtkWidget {
    let p = if nb.is_null() { -1 } else { gtk::gtk_notebook_get_current_page(nb) };
    let child = if p >= 0 { gtk::gtk_notebook_get_nth_page(nb, p) } else { null_mut() };
    if !child.is_null() && editor_page_is_movable(child) != FALSE {
        child
    } else {
        null_mut()
    }
}

/// The tab that a dock / undock (dedicated: the one to come) must keep in
/// front: the one shown in the notebook that has the focus, else the one
/// shown in the preview notebook (dock) or the editor tab used last
unsafe fn dock_page_to_keep(app: *mut AppData, dedicated: bool) -> *mut GtkWidget {
    let mut info: FocusInfo = std::mem::zeroed();
    focus_route_get(app, &mut info);
    let nb: *mut GtkWidget = info.notebook.cast();
    let from_panel =
        !nb.is_null() && !(*app).editor_box.is_null() && gtk::gtk_widget_is_ancestor(nb, (*app).editor_box) != FALSE;
    if !nb.is_null() && (if dedicated { nb == (*app).notebook } else { from_panel }) {
        let page = movable_current_page(nb.cast());
        if !page.is_null() {
            return page;
        }
    }
    if dedicated {
        let page = movable_current_page((*app).notebook.cast());
        if !page.is_null() {
            return page;
        }
    }
    let tab = editor_current_tab(app);
    if tab.is_null() {
        null_mut()
    } else {
        (*tab).container
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_set_dedicated(app: *mut AppData, dedicated: Gboolean) {
    if app.is_null() || (*app).notebook.is_null() {
        return;
    }
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    // Each move makes the moved tab current: keep the current one instead
    let keep_page = dock_page_to_keep(app, dedicated != FALSE);
    if !keep_page.is_null() {
        gobject::g_object_ref(keep_page.cast());
    }
    let mut keep: *mut EditorTab = null_mut();
    if !keep_page.is_null() {
        for t in tabs(app) {
            if !t.is_null() && (*t).container == keep_page {
                keep = t;
            }
        }
    }

    let to_move: Vec<*mut EditorTab> = tabs(app)
        .into_iter()
        .filter(|&t| !t.is_null() && (((*t).nb == (*app).notebook) == (dedicated != FALSE)))
        .collect();
    for t in to_move {
        editor_move_tab_dedicated(app, t);
    }
    // Canvas, terminal and video tabs go with them
    editor_move_other_pages(app, dedicated);

    let keep_nb = wid(keep_page).and_then(|p| notebook_of_page(&p)).map_or(null_mut(), |n| n.as_ptr());
    if !keep_nb.is_null() {
        let page = gtk::gtk_notebook_page_num(keep_nb, keep_page);
        if page >= 0 {
            gtk::gtk_notebook_set_current_page(keep_nb, page);
        }
    }
    if !keep.is_null() {
        (*app).last_focused_editor = keep;
    }

    editor_update_panel_visibilities(app);
    app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    minimap_update_visibility(app);

    if !keep_nb.is_null() {
        focus_route_focus_page(app, keep_page);
        if !keep.is_null() {
            minimap_view_update_visibility((*keep).minimap);
        }
    } else {
        let cur = editor_current_tab(app);
        if !cur.is_null() && !(*cur).view.is_null() {
            gtk::gtk_widget_grab_focus((*cur).view);
            minimap_view_update_visibility((*cur).minimap);
        }
    }
    if !keep_page.is_null() {
        gobject::g_object_unref(keep_page.cast());
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_toggle_dedicated(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    editor_set_dedicated(app, ((*app).editor_dedicated == FALSE) as Gboolean);
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_save_all_buffers(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    for tab in tabs(app) {
        if !tab.is_null() && (*tab).is_buffer != FALSE && !(*tab).path.is_null() && !(*tab).buffer.is_null() {
            editor_tab_write(tab, (*tab).path, null_mut());
            gtk::gtk_text_buffer_set_modified((*tab).buffer, FALSE);
        }
    }
}

/// A save updates the preview of the file, unless its tab says not to (tab
/// menu: Update Preview unchecked). A file with a rendered preview is then
/// shown there even when the preview showed another file (a LaTeX document:
/// its PDF once built).
unsafe fn update_preview_after_save(app: *mut AppData, tab: *mut EditorTab) {
    if editor_preview_paused(app, (*tab).path) != FALSE {
        return;
    }
    if glib::g_strcmp0(preview_state_path(app), (*tab).path) != 0 {
        if editor_tab_updates_preview(tab) == FALSE || has_suffix((*tab).path, c".tex") {
            latex_build_saved(app, (*tab).path);
            return;
        }
        preview_state_set_raw(app, FALSE);
        preview_state_set_zoom(app, 1.0);
        preview_state_set_file(app, (*tab).path, (*tab).name);
        preview_state_set_from_editor(app);
        monitor_file(app, (*tab).path);
    }
    (*app).file_dirty = FALSE;
    app_emit(app, APP_EVENT_PREVIEW_STALE);
    app_emit(app, APP_EVENT_STATUS_CHANGED);
    latex_build_saved(app, (*tab).path);
}

unsafe fn save_current_impl(app: *mut AppData, check_disk: bool) -> Gboolean {
    let tab = editor_current_tab(app);
    if tab.is_null() || (*tab).path.is_null() {
        return FALSE;
    }
    if check_disk {
        let act = editor_watch_before_save(app, tab);
        if act != EDITOR_WATCH_SAVE_OK {
            if !(*tab).view.is_null() {
                gtk::gtk_widget_grab_focus((*tab).view);
            }
            return (act == EDITOR_WATCH_SAVE_RELOADED) as Gboolean;
        }
    }
    let mut error: *mut glib::GError = null_mut();
    if editor_tab_write(tab, (*tab).path, &mut error) == FALSE {
        let msg = glib::g_strdup_printf(tr("Cannot save %s: %s").as_ptr(), (*tab).name, (*error).message);
        app_notice(app, msg, FALSE);
        glib::g_free(msg.cast());
        glib::g_error_free(error);
    } else {
        gtk::gtk_text_buffer_set_modified((*tab).buffer, FALSE);
        editor_tab_label_update(tab);
        app_emit(app, APP_EVENT_FILES_CHANGED);
        update_preview_after_save(app, tab);
        if !(*tab).view.is_null() {
            gtk::gtk_widget_grab_focus((*tab).view);
        }
    }
    TRUE
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_save_current(app: *mut AppData) -> Gboolean {
    save_current_impl(app, true)
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_save_current_force(app: *mut AppData) -> Gboolean {
    save_current_impl(app, false)
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_tab_updates_preview(tab: *const EditorTab) -> Gboolean {
    if tab.is_null() || (*tab).path.is_null() || (*tab).is_buffer != FALSE {
        return FALSE;
    }
    (has_suffix((*tab).path, c".tex")
     || file_kind_is_renderable(file_kind_from_name(crate::glib::cstr(if (*tab).name.is_null() { (*tab).path } else { (*tab).name }).unwrap_or_default()))) as Gboolean
}

/// # Safety
/// `app` NULL or the application, `path` NULL or a string.
pub unsafe extern "C" fn editor_preview_paused(app: *mut AppData, path: *const c_char) -> Gboolean {
    if app.is_null() || path.is_null() {
        return FALSE;
    }
    for t in tabs(app) {
        if !t.is_null() && (*t).preview_paused != FALSE && glib::g_strcmp0((*t).path, path) == 0 {
            return TRUE;
        }
    }
    FALSE
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or a tab.
pub unsafe extern "C" fn editor_set_preview_paused(app: *mut AppData, tab: *mut EditorTab, paused: Gboolean) {
    if app.is_null() || tab.is_null() || (*tab).path.is_null() {
        return;
    }
    // The views of one file share the choice
    for t in tabs(app) {
        if !t.is_null() && glib::g_strcmp0((*t).path, (*tab).path) == 0 {
            (*t).preview_paused = paused;
        }
    }
    // Back to the saved file: what was saved meanwhile is shown
    if paused == FALSE {
        update_preview_after_save(app, tab);
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_set_all_preview_paused(app: *mut AppData, paused: Gboolean) {
    if app.is_null() {
        return;
    }
    for t in tabs(app) {
        if !t.is_null() {
            (*t).preview_paused = paused;
        }
    }
}

/// # Safety
/// `tab` a tab, `path` a string, `error` NULL or a place for an error.
pub unsafe extern "C" fn editor_tab_write(tab: *mut EditorTab, path: *const c_char, error: *mut *mut glib::GError) -> Gboolean {
    let text = editor_tab_file_text(tab);
    let ok = match crate::glib::cstr(path).zip(crate::glib::cstr(text)).map(|(p, t)| file_save_text(p, t)) {
        Some(Ok(())) => TRUE,
        Some(Err(e)) => {
            crate::glib::set_gerror(error.cast(), e);
            FALSE
        }
        None => FALSE,
    };
    glib::g_free(text.cast());
    if ok != FALSE && !(*tab).path.is_null() && glib::g_strcmp0(path, (*tab).path) == 0 {
        editor_watch_record(tab);
    }
    ok
}

// Safe Rust twins of the C-ABI entry points, for the Rust callers
// (AppData and EditorTab stay raw pointers until step 6)

/// editor_open_file() of Rust strings
pub fn editor_open(app: *mut AppData, name: &[u8], full: &[u8]) {
    let (name, full) = (cstring(name.to_vec()), cstring(full.to_vec()));
    // SAFETY: app is NULL or the application; two C strings
    unsafe { editor_open_file(app, name.as_ptr(), full.as_ptr()) }
}

/// editor_open_text_file() of Rust strings
pub fn editor_open_text(app: *mut AppData, name: &[u8], full: &[u8]) {
    if app.is_null() {
        return;
    }
    let (name, full) = (cstring(name.to_vec()), cstring(full.to_vec()));
    // SAFETY: the application; two C strings
    unsafe { editor_open_text_file(app, name.as_ptr(), full.as_ptr()) }
}

/// editor_open_contents() of contents (copied)
pub fn editor_open_bytes(app: *mut AppData, name: &[u8], full: &[u8], contents: &[u8]) {
    if app.is_null() {
        return;
    }
    let (name, full) = (cstring(name.to_vec()), cstring(full.to_vec()));
    let len = contents.len();
    // SAFETY: the application, two C strings, a NUL-terminated block of
    // g_malloc() of len bytes handed over
    unsafe {
        let block = glib::g_malloc(len + 1).cast::<u8>();
        std::ptr::copy_nonoverlapping(contents.as_ptr(), block, len);
        *block.add(len) = 0;
        editor_open_contents(app, name.as_ptr(), full.as_ptr(), block.cast(), len);
    }
}

/// editor_open_at() of a Rust path: the tab, NULL when it cannot be edited
pub fn editor_goto(app: *mut AppData, path: &[u8], line: c_int, index: c_int) -> *mut EditorTab {
    let path = cstring(path.to_vec());
    // SAFETY: app is NULL or the application; a C string
    unsafe { editor_open_at(app, path.as_ptr(), line, index) }
}

/// editor_find_tab() of a Rust path
pub fn editor_tab_of_path(app: *mut AppData, path: &[u8]) -> *mut EditorTab {
    let path = cstring(path.to_vec());
    // SAFETY: app is NULL or the application; a C string
    unsafe { editor_find_tab(app, path.as_ptr()) }
}

/// editor_current_tab()
pub fn editor_current(app: *mut AppData) -> *mut EditorTab {
    // SAFETY: app is NULL or the application
    unsafe { editor_current_tab(app) }
}
