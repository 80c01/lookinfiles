//! Editor tabs (editor/editor.rs): opening files, buffers and untitled
//! tabs, the current tab, split views, closing, the workspaces' tabs, the
//! dedicated editor panel, saving and the preview the saves update.

use crate::latex::latex_build::{latex_build_saved, latex_build_show_pdf};
use crate::preview::preview_state::{preview_state_kind, preview_state_path, preview_state_set_file,
                                 preview_state_set_from_editor, preview_state_set_raw, preview_state_set_zoom};
use crate::core::app_events::{app_emit, app_layout_begin, notice, APP_EVENT_CHROME_CHANGED, APP_EVENT_FILES_CHANGED,
                              APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{app_static, App, tab_ptrs, AppData, EditorMode, EditorTab, Tab, VirtualLayout};
use crate::core::file_types::{file_content_is_text, file_kind_from_name, file_kind_is_media, file_kind_is_renderable,
                              file_kind_of_path, is_org_file};
use crate::core::text_encoding;
use crate::core::vfs::{vfs_file_test, vfs_is_remote};
use crate::editor::editor_defs::{tab_share, app_mut, app_ref, app_window, tab_buffer, tab_container, tab_minimap, tab_ref, tab_name, tab_path, tab_view, widget_of, EditorMoveDirection, EDITOR_MODE_ORGMODE};
use crate::editor::editor_modes::{editor_modes_apply_mode, editor_modes_free_tab, editor_modes_update_status,
                                  editor_tab_file_text, editor_tab_label_update};
use crate::editor::editor_notebooks::{after_current_removed, cleanup_notebook, move_other_pages, move_tab_dedicated, nbk,
                                      notebook_of_page, page_is_movable, page_set_draggable, panel_notebooks, split,
                                      tab_notebook, target_notebook, update_panel_visibilities};
use crate::editor::editor_remote::editor_remote_open;
use crate::editor::editor_tab_menu::editor_tab_label_connect;
use crate::editor::editor_view::{editor_view_active, editor_view_build, editor_view_keep_handler, editor_view_release,
                                 editor_view_twin};
use crate::editor::editor_watch::{editor_watch_before_save, editor_watch_is_reloading, editor_watch_record,
                                  editor_watch_sync_view, EDITOR_WATCH_SAVE_OK, EDITOR_WATCH_SAVE_RELOADED};
use crate::editor::file_save::file_save_text;
use crate::explorer::explorer_tree::explorer_tree_get_selected;
use crate::explorer::fs_watch::monitor_file;
use crate::explorer::nav_history::nav_history_file_opened;
use crate::gettext::tr;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::theme::icons::file_type_label;
use crate::widgets::dialog::AppDialog;
use crate::widgets::diff_gutter;
use crate::widgets::focus_route;
use crate::widgets::minimap::{self, minimap_update_visibility};
use gtk4::ffi::{GtkNotebook, GtkTextBuffer, GtkWidget};
use gtk4::glib::ffi as glib;
use gtk4::glib::translate::{from_glib_full, from_glib_none, IntoGlibPtr};
use gtk4::prelude::*;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;
use std::rc::Rc;
use crate::core::app_events::APP_EVENT_PREVIEW_STALE;


pub use crate::editor::editor_defs::{EDITOR_MOVE_DOWN, EDITOR_MOVE_LEFT, EDITOR_MOVE_RIGHT, EDITOR_MOVE_UP, TAB_ACTION_CLOSE, TAB_ACTION_COMPARE_HEAD, TAB_ACTION_COMPARE_SAVED, TAB_ACTION_COMPARE_SELECT, TAB_ACTION_COMPARE_WITH, TAB_ACTION_COPY_NAME, TAB_ACTION_COPY_PATH, TAB_ACTION_COPY_RELATIVE, TAB_ACTION_LINE_NUMBERS, TAB_ACTION_MINIMAP, TAB_ACTION_MODE_EMACS, TAB_ACTION_MODE_NOTEPAD, TAB_ACTION_MODE_VIM, TAB_ACTION_MOVE_DOWN, TAB_ACTION_MOVE_LEFT, TAB_ACTION_MOVE_RIGHT, TAB_ACTION_MOVE_UP, TAB_ACTION_PAGE_EXTRA, TAB_ACTION_PREVIEW_UPDATES, TAB_ACTION_RELOAD, TAB_ACTION_SPLIT_DOWN, TAB_ACTION_SPLIT_RIGHT, TAB_ACTION_TAGBAR, TAB_ACTION_WRAP};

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

thread_local! {
    /// A status bar refresh is pending after a page switch
    static STATUS_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

// ---- Boundaries with AppData, EditorTab and the modules still raw ----

/// The bytes of a C string, None for NULL
fn bytes_of(s: *const c_char) -> Option<Vec<u8>> {
    // SAFETY: NULL or a C string of the application (a tab, the preview)
    unsafe { crate::glib::cstr(s) }.map(<[u8]>::to_vec)
}

/// "(null)" for a missing name, as printf's "%s"
fn or_null(s: Option<&[u8]>) -> &[u8] {
    s.unwrap_or(b"(null)")
}

/// The path the preview shows
fn preview_path(app: App) -> Option<Vec<u8>> {
    // SAFETY: the application
    bytes_of(unsafe { preview_state_path(app) })
}

/// The preview shows path (named name)
fn preview_set_file(app: App, path: &[u8], name: Option<&[u8]>) {
    let path = cstring(path);
    let name = name.map(cstring);
    // SAFETY: the application, C strings
    unsafe { preview_state_set_file(app.as_raw(), path.as_ptr(), name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr())) };
}

/// The path of the row selected in the explorer
fn selected_path(app: App) -> Option<Vec<u8>> {
    let tree: crate::explorer::explorer_tree::Tree = app_ref(app)?.tree.ptr().cast();
    if tree.is_null() {
        return None;
    }
    // SAFETY: the explorer tree of the application; its row NULL or live
    unsafe { explorer_tree_get_selected(tree).as_ref().and_then(|r| bytes_of(r.path)) }
}

/// The preview's minimap follows the layout
fn viewer_minimap_update(app: App) {
    // SAFETY: NULL or the application
    unsafe { minimap_update_visibility(app) };
}

/// The minimap of tab follows its view
fn tab_minimap_update(tab: *mut EditorTab) {
    if let Some(m) = tab_minimap(tab) {
        minimap::update_visibility(&m);
    }
}

/// The view of the tab's file in use (split: the one focused last)
fn view_active(tab: *mut EditorTab) -> *mut EditorTab {
    // SAFETY: NULL or a live tab
    unsafe { editor_view_active(tab) }
}

/// Another view of tab's file, or NULL
fn view_twin(app: App, tab: *mut EditorTab) -> *mut EditorTab {
    // SAFETY: NULL or the application and one of its tabs
    unsafe { editor_view_twin(app.as_raw(), tab) }
}

/// The tab's label shows its name and state
fn label_update(tab: *mut EditorTab) {
    // SAFETY: a live tab
    unsafe { editor_tab_label_update(tab) };
}

/// The mode line of tab
fn status_update(tab: *mut EditorTab) {
    // SAFETY: a live tab
    unsafe { editor_modes_update_status(tab) };
}

/// A new tab, every field NULL or 0, owned by nobody until editors_update()
/// lists it (the returned Tab keeps it alive meanwhile)
fn tab_alloc(app: *mut AppData) -> (Tab, *mut EditorTab) {
    let mut tab = EditorTab::new_tab();
    if let Some(t) = std::rc::Rc::get_mut(&mut tab) {
        t.app = app; // before any pointer to the tab is taken
    }
    let raw = EditorTab::as_raw(&tab);
    (tab, raw)
}

/// Close tab's own state (its widgets released): the memory goes with the
/// last Tab
fn tab_finish(tab: *mut EditorTab) {
    // SAFETY: a live tab, used no more once closed
    unsafe {
        editor_modes_free_tab(tab);
        (*tab).path.clear();
        (*tab).name.clear();
    }
}

/// A new reference to w, a widget of a tab (kept by the tab)
fn keep(w: &impl IsA<gtk4::Widget>) {
    std::mem::forget(w.clone()); // the tab's own reference, released by drop_kept()
}

/// Release the reference keep() took
fn drop_kept(w: *mut GtkWidget) {
    if !w.is_null() {
        // SAFETY: a reference the tab holds (keep()), given up here
        let _: gtk4::Widget = unsafe { from_glib_full(w) };
    }
}

/// app->editors with tab appended (add) or removed
fn editors_update(app: App, tab: *mut EditorTab, add: bool) {
    if let Some(a) = app_ref(app) {
        if add {
            // SAFETY: a tab kept alive by its creator until now
            a.editors.borrow_mut().extend(unsafe { EditorTab::from_raw(tab) });
        } else {
            a.editors.borrow_mut().retain(|t| !std::ptr::eq(Rc::as_ptr(t), tab.cast_const()));
        }
    }
}

/// The text buffer of a raw pointer (app->buffer)
fn buffer_of(b: *mut GtkTextBuffer) -> Option<gtk4::TextBuffer> {
    // SAFETY: NULL or a live text buffer of the application
    unsafe { (!b.is_null()).then(|| from_glib_none(b)) }
}

/// tab as its handlers hold it (NULL: never upgrades)
fn weak_of(tab: *mut EditorTab) -> std::rc::Weak<EditorTab> {
    tab_share(tab).as_ref().map_or_else(std::rc::Weak::new, Rc::downgrade)
}

/// The view of tab, built (with its focus, splits and mode)
fn view_build(app: App, tab: *mut EditorTab, buffer: &gtk4::TextBuffer) {
    // SAFETY: the application, a new tab and a text buffer
    unsafe { editor_view_build(app.as_raw(), tab, buffer.as_ptr()) };
}

/// A C string of bytes (cut at a NUL)
fn cstring(b: &[u8]) -> std::ffi::CString {
    crate::glib::cstring(b)
}

/// A new text buffer, a GtkSourceBuffer with GtkSourceView
fn new_buffer() -> gtk4::TextBuffer {
    crate::gtk_glue::adopt();
    #[cfg(have_gsv)]
    let buffer = gtk4::prelude::Cast::upcast::<gtk4::TextBuffer>(sourceview5::Buffer::new(None));
    #[cfg(not(have_gsv))]
    let buffer = gtk4::TextBuffer::new(None);
    buffer
}

/// The tabs of app->editors
fn tabs(app: App) -> Vec<*mut EditorTab> {
    crate::editor::editor_defs::app_tabs(app)
}

/// The tab whose container is child, or NULL
fn tab_of_child(app: App, child: &impl IsA<gtk4::Widget>) -> *mut EditorTab {
    let child = child.upcast_ref::<gtk4::Widget>().as_ptr();
    tabs(app).into_iter().find(|&t| tab_ref(t).is_some_and(|t| t.container.ptr() == child)).unwrap_or(null_mut())
}

/// The workspace shown
fn current_ws<'a>(app: App) -> Option<&'a mut VirtualLayout> {
    let a = app_mut(app.as_raw())?;
    (a.current_ws.get() >= 0 && a.current_ws.get() < a.num_workspaces.get()).then(|| &mut a.workspaces[a.current_ws.get() as usize])
}

fn set_last_focused(app: App, tab: *mut EditorTab) {
    if let Some(a) = app_mut(app.as_raw()) {
        a.set_last_focused(tab);
    }
}

/// A widget field of the application
fn app_widget(app: App, f: impl Fn(&AppData) -> *mut GtkWidget) -> Option<gtk4::Widget> {
    widget_of(app_ref(app).map_or(null_mut(), f))
}

/// The preview notebook (app->notebook)
fn preview_notebook(app: App) -> Option<gtk4::Notebook> {
    nbk(app_ref(app).map_or(null_mut(), |a| a.notebook.ptr()))
}

/// Whether nb is the preview notebook
fn is_preview(app: App, nb: &gtk4::Notebook) -> bool {
    app_ref(app).is_some_and(|a| a.notebook.ptr() == nb.upcast_ref::<gtk4::Widget>().as_ptr())
}

/// Show box (the editor panel or the viewer) when hidden
fn show_box(app: App, b: Option<gtk4::Widget>, dedicated: bool) {
    let Some(b) = b.filter(|b| !b.get_visible()) else { return };
    app_layout_begin(app);
    b.set_visible(true);
    if dedicated {
        if let Some(a) = app_mut(app.as_raw()) {
            a.editor_dedicated.set(true);
        }
        if let Some(ws) = current_ws(app) {
            ws.editor_dedicated.set(true);
        }
    }
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    app_emit(app, APP_EVENT_LAYOUT_REBUILT);
}

/// The panel a new tab goes to shows
fn show_target_panel(app: App) {
    if app_ref(app).is_some_and(|a| a.editor_dedicated.get()) {
        show_box(app, app_widget(app, |a| a.editor_box.ptr()), true);
    } else {
        show_box(app, app_widget(app, |a| a.viewer_box.ptr()), false);
    }
}

/// Switch to t, an open tab (its panel shown, focused)
fn switch_to(app: App, t: *mut EditorTab) -> *mut EditorTab {
    let t = view_active(t); // split: the view in use
    let t_nb = tab_notebook(app.as_raw(), t);
    if !t_nb.as_ref().is_some_and(|nb| is_preview(app, nb)) {
        show_box(app, app_widget(app, |a| a.editor_box.ptr()), false);
    } else {
        show_box(app, app_widget(app, |a| a.viewer_box.ptr()), false);
    }
    if let (Some(nb), Some(c)) = (&t_nb, tab_container(t)) {
        if let Some(page) = nb.page_num(&c) {
            nb.set_current_page(Some(page));
        }
    }
    if let Some(v) = tab_view(t) {
        v.grab_focus();
    }
    set_last_focused(app, t);
    t
}

/// Show or hide the line numbers of tab (NULL: the current editor tab)
pub extern "C" fn editor_toggle_line_numbers(app: *mut AppData, tab: *mut EditorTab) {
    let tab = if tab.is_null() { editor_current(app) } else { tab };
    let Some(view) = tab_view(tab) else { return };
    let shown = diff_gutter::line_numbers(&view);
    diff_gutter::set_line_numbers(&view, if shown { -1 } else { 0 });
}

/// The current editor tab: the one focused last, else the one shown in the
/// editor panel or the preview notebook, else the first one (NULL: none)
pub fn editor_current(app: *mut AppData) -> *mut EditorTab {
    if app.is_null() {
        return std::ptr::null_mut();
    }
    let Some(a) = app_ref(app) else { return null_mut() };
    if a.editors.borrow().is_empty() {
        return null_mut();
    }
    let all = tabs(app_static(app));
    let last = a.last_focused();
    if !last.is_null() {
        if all.contains(&last) {
            return last;
        }
        set_last_focused(app_static(app), null_mut());
    }

    for &t in &all {
        if tab_view(t).is_some_and(|v| v.has_focus()) {
            set_last_focused(app_static(app), t);
            return t;
        }
    }

    let shown_tab = |nb: &gtk4::Notebook| {
        let child = nb.current_page().and_then(|p| nb.nth_page(Some(p)))?;
        Some(tab_of_child(app_static(app), &child)).filter(|t| !t.is_null())
    };
    if app_widget(app_static(app), |a| a.editor_box.ptr()).is_some_and(|b| b.get_visible()) {
        if let Some(t) = panel_notebooks(app).iter().find_map(&shown_tab) {
            return t;
        }
    }

    // Pages other than editor tabs (Preview, Git, References) match no tab
    if let Some(t) = preview_notebook(app_static(app)).as_ref().and_then(shown_tab) {
        return t;
    }

    all.first().copied().unwrap_or(null_mut())
}

/// editor_current()
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_current_tab(app: *mut AppData) -> *mut EditorTab {
    editor_current(app)
}

/// The buffer of tab changed its modified flag: a buffer of a file of
/// ~/.config is saved at once, the tab label and mode line follow
pub fn on_editor_modified_changed(tab: *mut EditorTab) {
    let Some(t) = tab_ref(tab) else {
        return; // (the C crashed: the handler always has its tab)
    };
    if let Some(buffer) = tab_buffer(tab) {
        if t.is_buffer.get() && buffer.is_modified() && !editor_watch_is_reloading(&buffer) {
            if let Some(path) = tab_path(tab) {
                // Automatically back buffer to ~/.config file so user doesn't lose changes
                let _ = tab_write(tab, &path);
            }
            buffer.set_modified(false);
        }
    }
    label_update(tab);
    // Mode line flags (Emacs -U:**-, Vim [+]) follow saves right away
    status_update(tab);
}

/// # Safety
/// `buffer` a GtkSourceBuffer (with GtkSourceView), `name` NULL or a string.
pub unsafe extern "C" fn editor_apply_language(buffer: *mut GtkTextBuffer, name: *const c_char) {
    if let Some(buffer) = buffer_of(buffer) {
        apply_language(&buffer, crate::glib::cstr(name));
    }
}

/// The language of a file named name (its content type guessed from the
/// name) set on buffer, highlighted when one is found
#[cfg(have_gsv)]
fn apply_language(buffer: &gtk4::TextBuffer, name: Option<&[u8]>) {
    use sourceview5::prelude::*;
    let Some(buffer) = buffer.downcast_ref::<sourceview5::Buffer>() else { return };
    let name = name.map(crate::glib::path_from_bytes);
    let (ctype, _) = gtk4::gio::content_type_guess(name.as_deref(), None);
    let lang = sourceview5::LanguageManager::default().guess_language(name.as_deref(), Some(ctype.as_str()));
    buffer.set_language(lang.as_ref());
    buffer.set_highlight_syntax(lang.is_some());
}

#[cfg(not(have_gsv))]
fn apply_language(_buffer: &gtk4::TextBuffer, _name: Option<&[u8]>) {}

/// # Safety
/// Called from the interface thread.
pub unsafe extern "C" fn editor_set_open_hook(hook: EditorOpenHook) {
    *OPEN_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = hook;
}

/// The hook opens full (not open in an editor tab) in a page of its own
fn open_by_hook(app: App, name: Option<&[u8]>, full: &[u8], dedicated: bool) -> bool {
    let Some(hook) = *OPEN_HOOK.lock().unwrap_or_else(|e| e.into_inner()) else { return false };
    if !editor_tab_of_path(app.as_raw(), full).is_null() {
        return false;
    }
    let (name, full) = (name.map(cstring), cstring(full));
    // SAFETY: the hook takes the application and C strings
    unsafe { hook(app.as_raw(), name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()), full.as_ptr(), dedicated as Gboolean) != FALSE }
}

/// Open full in the editor panel (keep_focus: the widget keeping the focus)
pub fn open_dedicated(app: *mut AppData, name: Option<&[u8]>, full: Option<&[u8]>, keep_focus: Option<gtk4::Widget>)
                      -> *mut EditorTab {
    let Some(full) = full.filter(|_| !app.is_null()) else { return null_mut() };
    if open_by_hook(app_static(app), name, full, true) {
        if let Some(k) = &keep_focus {
            k.grab_focus();
        }
        return null_mut(); // a page of its own, not an editor tab
    }
    open_text_file(app, name, Some(full));
    let tab = editor_tab_of_path(app, full);
    if tab.is_null() {
        return null_mut(); // media, too large, unreadable: previewed only
    }
    if tab_notebook(app, tab).is_some_and(|n| is_preview(app_static(app), &n)) {
        move_tab_dedicated(app, tab);
    }
    if let Some(k) = &keep_focus {
        k.grab_focus();
    } else if let Some(v) = tab_view(tab) {
        v.grab_focus();
        set_last_focused(app_static(app), tab);
    }
    tab
}

/// # Safety
/// `app` NULL or the application, `name` / `full` NULL or strings,
/// `keep_focus` NULL or a widget.
pub unsafe extern "C" fn editor_open_dedicated(app: *mut AppData, name: *const c_char, full: *const c_char,
                                               keep_focus: *mut GtkWidget) -> *mut EditorTab {
    open_dedicated(app, crate::glib::cstr(name), crate::glib::cstr(full), widget_of(keep_focus))
}

/// The tab of a file whose saves update the preview, selected or focused,
/// shows its file there (as saved; a LaTeX document: its PDF when built)
fn show_tab_in_preview(app: App, tab: *mut EditorTab) {
    let Some(path) = tab_path(tab) else { return };
    if app_ref(app).is_none_or(|a| a.switching_ws.get())
       || editor_tab_updates_preview(tab) == FALSE
       || editor_preview_paused(app.as_raw(), Some(&path))
       || preview_path(app).as_deref() == Some(&path)
    {
        return;
    }
    if path.ends_with(b".tex") {
        let path = cstring(&path);
        // SAFETY: the application, a C string
        unsafe { latex_build_show_pdf(app.as_raw(), path.as_ptr()) };
    } else {
        update_preview_after_save(app, tab);
    }
}

/// tab's view, which shows its file in the preview when focused (from the
/// explorer: no tab switch)
fn build_view(app: App, tab: *mut EditorTab, buffer: &gtk4::TextBuffer) {
    view_build(app, tab, buffer);
    let paused = app_ref(app).is_some_and(|a| a.settings.get().update_preview == FALSE); // Preferences → Editor
    if let Some(t) = tab_ref(tab) {
        t.preview_paused.set(paused);
    }
    let focus = gtk4::EventControllerFocus::new();
    let held = weak_of(tab);
    focus.connect_enter(move |_| {
        if let Some(tab) = held.upgrade() {
            show_tab_in_preview(app_static(tab.app), EditorTab::as_raw(&tab));
        }
    });
    if let Some(view) = tab_view(tab) {
        view.add_controller(focus);
    }
}

/// Give tab (its view built) a page with a title in target_nb, make it
/// current and focus it
fn editor_tab_add_page(app: App, tab: *mut EditorTab, target_nb: &gtk4::Notebook) {
    let name = cstring(&tab_name(tab).unwrap_or_default());
    let label = file_type_label(&name, Some(c""));
    if let Some(t) = tab_ref(tab) {
        // SAFETY: a live object
        unsafe { t.tab_label.set_ptr(label.upcast_ref::<gtk4::Widget>().as_ptr()) };
    }
    label_update(tab);

    // SAFETY: a live tab, its label set
    unsafe { editor_tab_label_connect(tab) };

    let Some(container) = tab_container(tab) else { return };
    let page = target_nb.append_page(&container, Some(&label));
    page_set_draggable(target_nb, &container);
    // The tab's own references, released when it closes
    keep(&container);
    keep(&label);
    target_nb.set_current_page(Some(page));
    if let Some(v) = tab_view(tab) {
        v.grab_focus();
    }

    tab_minimap_update(tab);

    if let Some(buffer) = tab_buffer(tab) {
        let held = weak_of(tab);
        let id = buffer.connect_modified_changed(move |_| {
            if let Some(tab) = held.upgrade() {
                on_editor_modified_changed(EditorTab::as_raw(&tab));
            }
        });
        editor_view_keep_handler(tab, &buffer, id);
    }

    editors_update(app, tab, true);
    set_last_focused(app, tab);
    if let Some(b) = app_widget(app, |a| a.editor_box.ptr()).filter(|_| app_ref(app).is_some_and(|a| a.editor_dedicated.get())) {
        b.set_visible(true);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    if let Some(ws) = current_ws(app) {
        ws.notebook_page.set(page as c_int);
    }
    viewer_minimap_update(app);
    app_emit(app, APP_EVENT_CHROME_CHANGED); // the split button shows with a tab
}

/// Open full (named name): a page of its own (the hook), else a tab
fn open_file(app: *mut AppData, name: Option<&[u8]>, full: Option<&[u8]>) {
    if let Some(full) = full.filter(|_| !app.is_null()) {
        if open_by_hook(app_static(app), name, full, false) {
            return;
        }
    }
    open_text_file(app, name, full);
}

/// # Safety
/// `app` NULL or the application, `name` / `full` NULL or strings.
pub unsafe extern "C" fn editor_open_file(app: *mut AppData, name: *const c_char, full: *const c_char) {
    open_file(app, crate::glib::cstr(name), crate::glib::cstr(full));
}

/// Set the text of the main viewer's buffer to msg
fn viewer_message(app: App, msg: &[u8]) {
    if let Some(b) = buffer_of(app_ref(app).map_or(null_mut(), |a| a.buffer.ptr())) {
        b.set_text(&String::from_utf8_lossy(msg));
    }
}

/// "[ <what> <name> ]" in the main viewer
fn viewer_cannot_read(app: App, name: Option<&[u8]>) {
    let mut m = b"[ Cannot read: ".to_vec();
    m.extend_from_slice(or_null(name));
    m.extend_from_slice(b" ]");
    viewer_message(app, &m);
}

/// Open full (named name) in an editor tab, or switch to its tab; media
/// are previewed only
pub fn open_text_file(app: *mut AppData, name: Option<&[u8]>, full: Option<&[u8]>) {
    if app.is_null() {
        return;
    }
    let kind = if full.map(<[u8]>::to_vec) == preview_path(app_static(app)) {
        // SAFETY: the application
        unsafe { preview_state_kind(app) }
    } else {
        file_kind_of_path(full.unwrap_or_default(), name.unwrap_or_default())
    };
    if file_kind_is_media(kind) {
        // Images, PDFs, Videos, and Audio are previewed in the main viewer tab
        if let Some(v) = app_widget(app_static(app), |a| a.viewer_box.ptr()).filter(|v| !v.get_visible()) {
            app_layout_begin(app_static(app));
            v.set_visible(true);
            app_emit(app_static(app), APP_EVENT_CHROME_CHANGED);
            app_emit(app_static(app), APP_EVENT_LAYOUT_REBUILT);
        }
        if let Some(nb) = preview_notebook(app_static(app)) {
            nb.set_current_page(Some(0));
        }
        return;
    }

    if target_notebook(app).is_none() {
        return;
    }
    nav_history_file_opened(app_static(app), full);

    // Already open: switch to its existing tab
    for t in tabs(app_static(app)) {
        if tab_path(t).as_deref() == full {
            switch_to(app_static(app), t);
            return;
        }
    }

    if vfs_is_remote(full.unwrap_or_default()) {
        // read over SFTP, off the interface thread
        editor_remote_open(app, name.unwrap_or_default(), full.unwrap_or_default());
        return;
    }
    let Some(meta) = full.and_then(|f| std::fs::metadata(crate::glib::path_from_bytes(f)).ok()) else {
        viewer_cannot_read(app_static(app), name);
        return;
    };
    if meta.len() as i64 > EDIT_MAX_BYTES {
        let mut m = b"[ ".to_vec();
        m.extend_from_slice(or_null(name));
        m.extend_from_slice(format!(" is too large to edit ({} bytes, limit {}) ]", meta.len() as i64, EDIT_MAX_BYTES)
                            .as_bytes());
        viewer_message(app_static(app), &m);
        return;
    }

    let full = full.unwrap_or_default();
    match gtk4::glib::file_get_contents(crate::glib::path_from_bytes(full)) {
        Ok(contents) => open_contents(app_static(app), name, full, &contents),
        Err(_) => viewer_cannot_read(app_static(app), name),
    }
}

/// # Safety
/// `app` the application, `name` / `full` NULL or strings.
pub unsafe extern "C" fn editor_open_text_file(app: *mut AppData, name: *const c_char, full: *const c_char) {
    open_text_file(app, crate::glib::cstr(name), crate::glib::cstr(full));
}

/// Open contents (valid or not as UTF-8) as the text of full
fn open_contents(app: App, name: Option<&[u8]>, full: &[u8], contents: &[u8]) {
    let Some(target_nb) = target_notebook(app.as_raw()) else { return };
    // A text buffer takes valid UTF-8 only: binary files are not edited (an
    // empty buffer saved would erase them), other encodings are converted
    let converted;
    let mut text = contents;
    if !crate::glib::utf8_valid(contents) {
        if !file_content_is_text(&contents[..contents.len().min(FILE_SNIFF_BYTES)]) {
            let mut m = or_null(name).to_vec();
            m.extend_from_slice(b" is a binary file: previewed, not edited");
            notice(app, Some(&m), false);
            return;
        }
        let (utf8, encoding) = text_encoding::to_utf8(contents);
        converted = utf8;
        text = crate::glib::until_nul(converted.as_bytes());
        let mut m = or_null(name).to_vec();
        m.extend_from_slice(b" read as ");
        m.extend_from_slice(encoding.to_bytes());
        m.extend_from_slice(b": saving writes UTF-8");
        notice(app, Some(&m), false);
    }

    show_target_panel(app);

    let (_keep, tab) = tab_alloc(app.as_raw());
    let line_ending = text_encoding::line_ending_detect(text);
    // The buffer holds the lines without the final break: a text view would
    // show it as one more, empty, line
    let final_break = text_encoding::final_break(text);
    let cfg = gtk4::glib::user_config_dir();
    let is_buffer = full.starts_with(&crate::glib::path_bytes(&cfg));
    let mode = if is_org_file(name.unwrap_or_default()) {
        EDITOR_MODE_ORGMODE
    } else {
        app_ref(app).map_or(0, |a| a.default_editor_mode.get())
    };
    if let Some(t) = tab_ref(tab) {
        t.path.set(Some(full));
        t.name.set(name);
        // SAFETY: a live widget
        unsafe { t.nb.set_ptr(target_nb.upcast_ref::<gtk4::Widget>().as_ptr()) };
        t.line_ending.set(Some(line_ending));
        t.final_break.set(Some(final_break));
        t.is_buffer.set(is_buffer);
        t.mode.set(mode);
    }
    let text = &text[..text.len() - final_break.to_bytes().len()];
    let buffer = new_buffer();
    buffer.set_text(&String::from_utf8_lossy(text));
    // set_text leaves the cursor at the end: start editing at the top
    buffer.place_cursor(&buffer.start_iter());
    let base = crate::glib::basename(full);
    let detect_name = if base.is_empty() { name } else { Some(base) };
    apply_language(&buffer, detect_name);
    build_view(app, tab, &buffer);
    buffer.set_modified(false);
    editor_tab_add_page(app, tab, &target_nb);
    editor_watch_record(tab);
}

/// Open the buffer named name (a tab without a file), or switch to it
pub fn open_buffer(app: *mut AppData, name: &[u8], mode: EditorMode) -> *mut EditorTab {
    if app.is_null() {
        return std::ptr::null_mut();
    }
    let Some(target_nb) = target_notebook(app) else { return null_mut() };

    for t in tabs(app_static(app)) {
        if tab_ref(t).is_some_and(|r| r.is_buffer.get() && !r.path.is_set()) && tab_name(t).as_deref() == Some(name) {
            return switch_to(app_static(app), t);
        }
    }

    show_target_panel(app_static(app));

    let (_keep, tab) = tab_alloc(app);
    if let Some(t) = tab_ref(tab) {
        t.name.set(Some(name));
        t.is_buffer.set(true);
        // SAFETY: a live widget
        unsafe { t.nb.set_ptr(target_nb.upcast_ref::<gtk4::Widget>().as_ptr()) };
        t.line_ending.set(Some(c"Unix (LF)"));
        t.final_break.set(Some(c"\n"));
        t.mode.set(mode);
    }
    let buffer = new_buffer();
    build_view(app_static(app), tab, &buffer);
    buffer.set_modified(false);
    editor_tab_add_page(app_static(app), tab, &target_nb);
    tab
}

/// # Safety
/// `app` NULL or the application, `name` NULL or a string.
pub unsafe extern "C" fn editor_open_buffer(app: *mut AppData, name: *const c_char, mode: EditorMode) -> *mut EditorTab {
    match crate::glib::cstr(name) {
        Some(name) if !app.is_null() => open_buffer(app, name, mode),
        _ => null_mut(),
    }
}

/// # Safety
/// `app` NULL or the application, `nb` NULL or a notebook.
pub unsafe extern "C" fn editor_open_untitled(app: *mut AppData, nb: *mut GtkNotebook, mode: EditorMode) -> *mut EditorTab {
    open_untitled(app, nbk(nb).as_ref(), mode, None)
}

/// A new tab without a file in nb, "Untitled-N" (with extension: highlighted
/// as its kind)
pub fn open_untitled(app: *mut AppData, nb: Option<&gtk4::Notebook>, mode: EditorMode, extension: Option<&[u8]>)
                     -> *mut EditorTab {
    let Some(nb) = nb.filter(|_| !app.is_null()) else { return null_mut() };
    // The first "Untitled-N" no open tab without a file has
    let fmt = tr("Untitled-%d");
    let taken = |name: &[u8]| tabs(app_static(app)).into_iter().any(|t| tab_path(t).is_none() && tab_name(t).as_deref() == Some(name));
    let mut n: c_int = 1;
    let name = loop {
        let mut name = crate::glib::printf(&fmt, &[crate::glib::Arg::D(n)]);
        name.extend_from_slice(extension.unwrap_or_default());
        if !taken(&name) {
            break name;
        }
        n += 1;
    };
    let (_keep, tab) = tab_alloc(app);
    if let Some(t) = tab_ref(tab) {
        t.name.set(Some(&name));
        // SAFETY: a live widget
        unsafe { t.nb.set_ptr(nb.upcast_ref::<gtk4::Widget>().as_ptr()) };
        t.line_ending.set(Some(c"Unix (LF)"));
        t.final_break.set(Some(c"\n"));
        t.mode.set(mode);
    }
    let buffer = new_buffer();
    if extension.is_some() {
        apply_language(&buffer, Some(&name)); // highlighted as its kind
    }
    build_view(app_static(app), tab, &buffer);
    buffer.set_modified(false);
    editor_tab_add_page(app_static(app), tab, nb);
    tab
}

/// # Safety
/// `app` NULL or the application, `nb` NULL or a notebook, `extension` NULL
/// or a string.
pub unsafe extern "C" fn editor_open_untitled_as(app: *mut AppData, nb: *mut GtkNotebook, mode: EditorMode,
                                                 extension: *const c_char) -> *mut EditorTab {
    open_untitled(app, nbk(nb).as_ref(), mode, crate::glib::cstr(extension))
}

/// Split the editor panel's notebook of tab (NULL: the current one) in
/// direction dir, a second view of the file in the new half
pub fn editor_split_tab(app: *mut AppData, tab: *mut EditorTab, dir: EditorMoveDirection) {
    if app.is_null() {
        return;
    }
    let tab = if tab.is_null() { editor_current(app) } else { tab };
    if tab_buffer(tab).is_none() || tab_view(tab).is_none() {
        return;
    }
    // The preview notebook does not split: the dedicated panel does
    if tab_notebook(app, tab).is_some_and(|n| is_preview(app_static(app), &n)) {
        move_tab_dedicated(app, tab);
    }
    let Some(nb) = tab_notebook(app, tab).filter(|n| !is_preview(app_static(app), n)) else { return };
    let side = if dir == EDITOR_MOVE_LEFT {
        PANE_ZONE_LEFT
    } else if dir == EDITOR_MOVE_UP {
        PANE_ZONE_TOP
    } else if dir == EDITOR_MOVE_DOWN {
        PANE_ZONE_BOTTOM
    } else {
        PANE_ZONE_RIGHT
    };
    if let Some(new_nb) = split(app, &nb, side) {
        add_view(app, tab, &new_nb);
    }
}

/// A second view of tab's file in nb, an editor notebook: the new tab
pub fn add_view(app: *mut AppData, tab: *mut EditorTab, nb: &gtk4::Notebook) -> *mut EditorTab {
    if app.is_null() {
        return std::ptr::null_mut();
    }
    let (Some(t), Some(buffer)) = (tab_ref(tab), tab_buffer(tab)) else { return null_mut() };
    let (_keep, twin) = tab_alloc(app);
    if let Some(w) = tab_ref(twin) {
        w.path.set(tab_path(tab).as_deref());
        w.name.set(tab_name(tab).as_deref());
        // SAFETY: a live widget
        unsafe { w.nb.set_ptr(nb.upcast_ref::<gtk4::Widget>().as_ptr()) };
        w.is_buffer.set(t.is_buffer.get());
        w.line_ending.set(t.line_ending.get());
        w.final_break.set(t.final_break.get());
        w.mode.set(t.mode.get());
        w.text_mode.set(t.text_mode.get());
    }
    build_view(app_static(app), twin, &buffer);
    if let Some(w) = tab_ref(twin) {
        w.preview_paused.set(t.preview_paused.get()); // the views of one file share it
    }
    // The view looks like the one it was split from
    if let (Some(from), Some(to)) = (tab_view(tab), tab_view(twin)) {
        diff_gutter::set_line_numbers(&to, if diff_gutter::line_numbers(&from) { 0 } else { -1 });
        to.set_wrap_mode(from.wrap_mode());
    }
    if let Some(to) = tab_minimap(twin) {
        minimap::set_view_enabled(&to, tab_minimap(tab).is_some_and(|m| minimap::view_enabled(&m)));
    }
    editor_tab_add_page(app_static(app), twin, nb);
    editor_watch_sync_view(twin);
    update_panel_visibilities(app);
    // Both views share the cursor: show it
    if let Some(v) = tab_view(twin) {
        v.scroll_to_mark(&buffer.get_insert(), 0.0, true, 0.0, 0.3);
    }
    status_update(twin);
    twin
}

/// # Safety
/// `app` the application, `tab` one of its tabs, `nb` an editor notebook.
pub unsafe extern "C" fn editor_add_view(app: *mut AppData, tab: *mut EditorTab, nb: *mut GtkNotebook) -> *mut EditorTab {
    match nbk(nb) {
        Some(nb) => add_view(app, tab, &nb),
        None => null_mut(),
    }
}

/// Close the other views of tab's file: how many closed
pub fn editor_close_other_views(app: *mut AppData, tab: *mut EditorTab) -> c_int {
    if app.is_null() || tab.is_null() {
        return 0;
    }
    let mut closed = 0;
    let mut t = view_twin(app_static(app), tab);
    while !t.is_null() {
        editor_close(app, t); // no question: tab keeps the changes
        closed += 1;
        t = view_twin(app_static(app), tab);
    }
    if closed > 0 {
        if let Some(v) = tab_view(tab) {
            set_last_focused(app_static(app), tab);
            v.grab_focus();
        }
    }
    closed
}

/// The tab of path (split: the view in use), NULL when not open
pub fn editor_tab_of_path(app: *mut AppData, path: &[u8]) -> *mut EditorTab {
    if app.is_null() {
        return null_mut();
    }
    let want = crate::glib::canonicalize_filename(path, None);
    for t in tabs(app_static(app)) {
        let Some(have) = tab_path(t) else { continue };
        if crate::glib::canonicalize_filename(&have, None) == want {
            return view_active(t); // split: the view in use
        }
    }
    null_mut()
}

/// # Safety
/// `app` NULL or the application, `path` NULL or a string.
pub unsafe extern "C" fn editor_find_tab(app: *mut AppData, path: *const c_char) -> *mut EditorTab {
    crate::glib::cstr(path).map_or(null_mut(), |p| editor_tab_of_path(app, p))
}

/// Centre tab's view on its cursor
pub extern "C" fn editor_center_cursor(tab: *mut EditorTab) {
    let (Some(view), Some(buffer)) = (tab_view(tab), tab_buffer(tab)) else { return };
    // scroll_to_mark waits for line validation: works for a tab just opened
    view.scroll_to_mark(&buffer.get_insert(), 0.0, true, 0.0, 0.5);
    // Centre again once the current event is handled: a later
    // scroll_mark_onscreen() (the Vim mode after a command) would otherwise
    // replace the pending scroll and leave the line at the bottom. Before
    // the next layout (GDK_PRIORITY_REDRAW).
    gtk4::glib::idle_add_local_full(gtk4::glib::Priority::HIGH_IDLE, move || {
        let buffer = view.buffer();
        view.scroll_to_mark(&buffer.get_insert(), 0.0, true, 0.0, 0.5);
        gtk4::glib::ControlFlow::Break
    });
}

/// Open path (when it is not open) with the cursor at line, index (bytes
/// into the line): the tab, NULL when it cannot be edited
pub fn editor_goto(app: *mut AppData, path: &[u8], line: c_int, index: c_int) -> *mut EditorTab {
    if app.is_null() {
        return null_mut();
    }
    let mut tab = editor_tab_of_path(app, path);
    if !tab.is_null() {
        open_file(app, tab_name(tab).as_deref(), tab_path(tab).as_deref());
    } else {
        if !vfs_file_test(path, glib::G_FILE_TEST_IS_REGULAR as c_int) {
            return null_mut();
        }
        open_file(app, Some(crate::glib::basename(path)), Some(path));
        tab = editor_tab_of_path(app, path);
    }
    let Some(buffer) = tab_buffer(tab) else { return null_mut() };

    let lines = buffer.line_count();
    let line = line.max(0).min(lines - 1);
    let mut it = buffer.iter_at_line(line).unwrap_or_else(|| buffer.end_iter());
    // Clamp to the line content, newline excluded
    let mut end = it.clone();
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    let mut index = index.max(0).min(end.line_index());
    // Inside a UTF-8 character: its start (the C gave GTK that index: an
    // assertion, the program aborted)
    let text = it.text(&end);
    let bytes = text.as_bytes();
    while index > 0 && (index as usize) < bytes.len() && (bytes[index as usize] & 0xC0) == 0x80 {
        index -= 1;
    }
    it.set_line_index(index);
    buffer.place_cursor(&it);
    if let Some(v) = tab_view(tab) {
        v.grab_focus();
    }
    set_last_focused(app_static(app), tab);
    status_update(tab);
    editor_center_cursor(tab);
    tab
}

/// # Safety
/// `app` NULL or the application, `path` NULL or a string.
pub unsafe extern "C" fn editor_open_at(app: *mut AppData, path: *const c_char, line: c_int, index: c_int) -> *mut EditorTab {
    crate::glib::cstr(path).map_or(null_mut(), |p| editor_goto(app, p, line, index))
}

/// A page of notebook (an editor notebook or the preview) is shown
pub fn editor_switch_page(app: *mut AppData, notebook: &gtk4::Notebook, page_num: c_uint) {
    if app.is_null() {
        return;
    }
    let Some(a) = app_ref(app) else { return };
    let switching = a.switching_ws.get();

    if !switching {
        if let Some(ws) = current_ws(app_static(app)) {
            ws.notebook_page.set(page_num as c_int);
        }
    }

    let viewed = preview_path(app_static(app));
    if is_preview(app_static(app), notebook) && page_num == 0 && viewed.is_some() {
        for t in tabs(app_static(app)) {
            if tab_path(t) != viewed {
                continue;
            }
            if let Some(buffer) = tab_buffer(t) {
                if tab_ref(t).is_some_and(|r| r.is_buffer.get()) || buffer.is_modified() {
                    if let Some(path) = &viewed {
                        let _ = tab_write(t, path);
                    }
                    buffer.set_modified(false);
                    label_update(t);
                }
            }
            if let Some(a) = app_mut(app) {
                a.file_dirty.set(false);
            }
            if !editor_preview_paused(app, viewed.as_deref()) {
                app_emit(app_static(app), APP_EVENT_PREVIEW_STALE);
            }
            break;
        }
    }

    if let Some(cur_child) = notebook.nth_page(Some(page_num)) {
        let t = tab_of_child(app_static(app), &cur_child);
        if !t.is_null() {
            set_last_focused(app_static(app), t);
            show_tab_in_preview(app_static(app), t);
            tab_minimap_update(t);
            status_update(t);
        }
    }
    // Also on the preview page: the bar then shows the default editor mode.
    // "switch-page" runs before the notebook changes its current page and
    // moves the focus, so refresh once the switch is done.
    if !STATUS_PENDING.get() {
        STATUS_PENDING.set(true);
        // The application outlives its main loop
        gtk4::glib::idle_add_local_once(move || {
            STATUS_PENDING.set(false);
            app_emit(app_static(app), APP_EVENT_STATUS_CHANGED);
        });
    }
    viewer_minimap_update(app_static(app));
}

/// # Safety
/// `notebook` a notebook, `data` NULL or the application.
pub unsafe extern "C" fn on_editor_switch_page_changed(notebook: *mut GtkNotebook, _page: *mut GtkWidget, page_num: c_uint,
                                                       data: *mut c_void) {
    if let Some(nb) = nbk(notebook) {
        editor_switch_page(data.cast(), &nb, page_num);
    }
}

/// Whether tab may close: no unsaved change, or the user said so
pub fn editor_confirm_discard(app: *mut AppData, tab: *mut EditorTab) -> bool {
    let Some(t) = tab_ref(tab) else { return true };
    if t.is_buffer.get() || !tab_buffer(tab).is_some_and(|b| b.is_modified()) {
        return true;
    }
    if !view_twin(app_static(app), tab).is_null() {
        return true; // another view of the file keeps the changes
    }
    let window = app_window(app_static(app));
    let dlg = AppDialog::new(Some(&tr("Unsaved Changes").to_string_lossy()), window.as_ref());
    let cancel = dlg.add_button(&tr("_Cancel").to_string_lossy(), APP_RESPONSE_CANCEL);
    dlg.add_button(&tr("Close _Without Saving").to_string_lossy(), APP_RESPONSE_OK);
    let message = crate::glib::printf_s(&tr("%s has unsaved changes. Close anyway?"), or_null(tab_name(tab).as_deref()));
    let label = gtk4::Label::new(Some(&String::from_utf8_lossy(&message)));
    label.set_wrap(true);
    label.set_max_width_chars(60);
    label.set_xalign(0.0);
    label.set_margin_top(14);
    label.set_margin_bottom(14);
    label.set_margin_start(16);
    label.set_margin_end(16);
    dlg.content_area().append(&label);
    // Destructive choice: Enter keeps the changes
    dlg.set_default_response(APP_RESPONSE_CANCEL);

    let response = dlg.run(Some(&cancel));
    dlg.destroy();
    response == APP_RESPONSE_OK
}

/// Close tab (asked first when it has unsaved changes) and free it
pub fn editor_close(app: *mut AppData, tab: *mut EditorTab) {
    if app.is_null() || tab.is_null() {
        return;
    }
    // This Tab keeps the tab's memory until the end of the close
    let _keep = app_ref(app).and_then(|a| a.tab_of(tab));
    if !editor_confirm_discard(app, tab) {
        return;
    }

    if let Some(buffer) = tab_buffer(tab) {
        if let Some(path) = tab_path(tab).filter(|_| tab_ref(tab).is_some_and(|t| t.is_buffer.get())) {
            let _ = tab_write(tab, &path);
            buffer.set_modified(false);
        }
    }

    let closed_path = tab_path(tab);

    // SAFETY: a live tab, closing
    unsafe { editor_view_release(tab) };

    // The focus goes back to the pane used before this tab
    let container = tab_container(tab);
    let focus_back = container.as_ref().and_then(|c| focus_route::return_target(app_static(app), c));

    let tab_nb = tab_ref(tab).map_or(null_mut(), |t| t.nb.ptr());
    let nb = if !tab_nb.is_null() { nbk(tab_nb) } else { target_notebook(app) };
    if let (Some(nb), Some(c)) = (&nb, &container) {
        if let Some(page_idx) = nb.page_num(c) {
            let was_current = nb.current_page() == Some(page_idx);
            nb.remove_page(Some(page_idx));
            after_current_removed(app, nb, was_current);
        }
    }

    editors_update(app_static(app), tab, false);
    if app_ref(app).is_some_and(|a| a.last_focused() == tab) {
        set_last_focused(app_static(app), null_mut());
    }

    if let Some(nb) = nb.as_ref().filter(|nb| !is_preview(app_static(app), nb) && nb.n_pages() == 0) {
        cleanup_notebook(app, nb.upcast_ref());
    }

    update_panel_visibilities(app);
    if let (Some(back), Some(c)) = (focus_back, &container) {
        focus_route::return_focus(app_static(app), Some(back), c);
    }

    if current_ws(app_static(app)).is_some() {
        let editor_nb = nbk(app_ref(app).map_or(null_mut(), |a| a.editor_notebook.ptr()));
        let cur = match editor_nb {
            Some(enb) if app_widget(app_static(app), |a| a.editor_box.ptr()).is_some_and(|b| b.get_visible()) => num(enb.current_page()),
            _ => preview_notebook(app_static(app)).map_or(0, |p| num(p.current_page())),
        };
        if let Some(ws) = current_ws(app_static(app)) {
            ws.notebook_page.set(cur.max(0));
        }
    }
    if let Some(t) = tab_ref(tab) {
        drop_kept(t.container.ptr());
        drop_kept(t.tab_label.ptr());
    }
    drop(container);
    tab_finish(tab);
    viewer_minimap_update(app_static(app));

    if let Some(closed_path) = closed_path {
        let is_viewed = preview_path(app_static(app)).as_deref() == Some(&closed_path);
        let is_selected = selected_path(app_static(app)).as_deref() == Some(&closed_path);

        if is_viewed || is_selected {
            if !is_viewed {
                preview_set_file(app_static(app), &closed_path, Some(crate::glib::basename(&closed_path)));
            }
            if let Some(a) = app_mut(app) {
                a.file_dirty.set(false);
            }
            app_emit(app_static(app), APP_EVENT_PREVIEW_STALE);
        }
    }
}

/// A page number of GTK (-1 for none)
fn num(n: Option<u32>) -> c_int {
    n.map_or(-1, |n| n as c_int)
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs (freed).
pub unsafe extern "C" fn editor_close_tab(app: *mut AppData, tab: *mut EditorTab) {
    editor_close(app, tab);
}

/// Close the tab of page number page of the notebook new tabs go to
pub fn editor_close_page(app: *mut AppData, page: c_int) {
    if app.is_null() {
        return;
    }
    if page < 0 {
        return;
    }
    let Some(child) = target_notebook(app).and_then(|nb| nb.nth_page(Some(page as u32))) else { return };
    let t = tab_of_child(app_static(app), &child);
    if !t.is_null() {
        editor_close(app, t);
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_close_current(app: *mut AppData) {
    let cur = editor_current(app);
    if !cur.is_null() {
        editor_close(app, cur);
    }
}

/// The editor tabs leave the window (their workspace is hidden): the
/// content of the editor panel, returned
fn detach_tabs(app: App) -> Option<gtk4::Widget> {
    let window = app_ref(app)?.window.ptr();
    // At exit the window is gone with the panels AppData still points to
    let alive = window.is_null() || gtk4::Window::list_toplevels().iter().any(|w| w.as_ptr().cast() == window);
    if !alive {
        park_tabs(app);
        return None;
    }
    if let Some(nb) = preview_notebook(app) {
        // Only the editor tabs leave: Preview, Git and References stay
        for p in (0..nb.n_pages()).rev() {
            if nb.nth_page(Some(p)).is_some_and(|child| !tab_of_child(app, &child).is_null()) {
                nb.remove_page(Some(p));
            }
        }
    }
    // The dedicated panel keeps its notebooks, splits and tabs: the whole
    // content leaves the panel and belongs to the workspace until it returns
    let mut panel = None;
    if let Some(editor_box) = app_widget(app, |a| a.editor_box.ptr()).and_then(|b| b.downcast::<gtk4::Box>().ok()) {
        if let Some(child) = editor_box.first_child() {
            if let Some(root) = child.root() {
                if root.focus().is_some_and(|f| f.is_ancestor(&child)) {
                    root.set_focus(None::<&gtk4::Widget>);
                }
            }
            editor_box.remove(&child);
            panel = Some(child);
        }
    }
    park_tabs(app);
    panel
}

/// The tabs of the application leave it for the workspace shown, which owns
/// them while it is hidden
fn park_tabs(app: App) {
    let Some(a) = app_ref(app) else { return };
    a.editor_notebook.clear();
    let tabs = std::mem::take(&mut *a.editors.borrow_mut());
    if a.current_ws.get() >= 0 && a.current_ws.get() < a.num_workspaces.get() {
        *a.workspaces[a.current_ws.get() as usize].editors.borrow_mut() = tabs;
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_detach_tabs(app: *mut AppData) -> *mut GtkWidget {
    if app.is_null() {
        return std::ptr::null_mut();
    }
    detach_tabs(app_static(app)).map_or(null_mut(), |p| p.into_glib_ptr())
}

/// The tabs of a workspace (editors, a GList taken) and its editor panel
/// content come back
fn attach_tabs(app: *mut AppData, editors: Vec<Tab>, panel: Option<gtk4::Widget>) {
    if app.is_null() {
        return;
    }
    if let Some(panel) = &panel {
        if let Some(b) = app_widget(app_static(app), |a| a.editor_box.ptr()).and_then(|b| b.downcast::<gtk4::Box>().ok()) {
            b.append(panel);
        }
        // A page closed while the workspace was hidden (a canvas) may have
        // left a notebook empty
        for nb in panel_notebooks(app) {
            if nb.n_pages() == 0 {
                cleanup_notebook(app, nb.upcast_ref());
            }
        }
    }
    drop(panel);
    let first = panel_notebooks(app).into_iter().next();
    if let Some(a) = app_mut(app) {
        // SAFETY: a live widget
        unsafe { a.editor_notebook.set_ptr(first.map_or(null_mut(), |n| n.upcast_ref::<gtk4::Widget>().as_ptr())) };
    }

    let preview = app_ref(app).map_or(null_mut(), |a| a.notebook.ptr());
    for tab in editors.iter().map(EditorTab::as_raw) {
        let Some(t) = tab_ref(tab) else { continue };
        if !t.tab_label.ptr().is_null() && t.nb.ptr() == preview {
            if let (Some(nb), Some(c)) = (nbk(preview), tab_container(tab)) {
                nb.append_page(&c, widget_of::<gtk4::Widget>(t.tab_label.ptr()).as_ref());
                page_set_draggable(&nb, &c);
            }
        }
        tab_minimap_update(tab);
    }
    if let Some(a) = app_ref(app) {
        *a.editors.borrow_mut() = editors;
    }
    update_panel_visibilities(app);
}

/// # Safety
/// `app` NULL or the application, `panel` NULL or a widget (its reference
/// taken).
pub unsafe fn editor_attach_tabs(app: *mut AppData, editors: Vec<Tab>, panel: *mut GtkWidget) {
    let panel: Option<gtk4::Widget> = (!panel.is_null()).then(|| from_glib_full(panel));
    attach_tabs(app, editors, panel);
}

/// Whether the tabs of a workspace (editors) may close: asked for each file
/// with unsaved changes
pub fn confirm_discard_tabs(app: *mut AppData, editors: &[*mut EditorTab]) -> bool {
    for (i, &tab) in editors.iter().enumerate() {
        let buffer = tab_ref(tab).map_or(null_mut(), |t| t.buffer.ptr());
        // the file of a split view: asked once
        let seen = !tab.is_null() && editors[..i].iter().any(|&p| tab_ref(p).is_some_and(|p| p.buffer.ptr() == buffer));
        if !seen && tab_buffer(tab).is_some_and(|b| b.is_modified()) && !editor_confirm_discard(app, tab) {
            return false;
        }
    }
    true
}

/// # Safety
/// `app` NULL or the application.
pub unsafe fn editor_confirm_discard_workspace(app: *mut AppData, editors: &std::cell::RefCell<Vec<Tab>>) -> Gboolean {
    confirm_discard_tabs(app, &tab_ptrs(editors)) as Gboolean
}

/// # Safety
/// `app` NULL or the application; `editors` are the tabs to close (their
/// last owner).
pub unsafe fn editor_free_tabs(app: *mut AppData, editors: Vec<Tab>, detach_first: Gboolean) {
    if app.is_null() {
        return;
    }
    if detach_first != FALSE {
        drop(detach_tabs(app_static(app)));
    }
    // At exit the current workspace's tabs are also the application's: each
    // tab leaves its list before it is released, so what walks it while the
    // next tabs are closed (a split's twin, the fold timers) never meets a
    // closed tab
    for tab_rc in editors {
        let tab = EditorTab::as_raw(&tab_rc);
        // No pointer to a closed tab may stay behind
        if app_ref(app).is_some_and(|a| a.last_focused() == tab) {
            set_last_focused(app_static(app), null_mut());
        }
        editor_view_release(tab);
        if let Some(t) = tab_ref(tab) {
            drop_kept(t.container.ptr());
            t.container.clear();
            drop_kept(t.tab_label.ptr());
            t.tab_label.clear();
        }
        editors_update(app_static(app), tab, false);
        tab_finish(tab);
    }
}

/// Put tab (NULL: none) in an editing mode
pub fn editor_set_mode(app: *mut AppData, tab: *mut EditorTab, mode: EditorMode) {
    if tab.is_null() {
        return;
    }
    // SAFETY: NULL or the application, a live tab
    unsafe { editor_modes_apply_mode(app, tab, mode) };
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or a tab.
pub unsafe extern "C" fn editor_set_tab_mode(app: *mut AppData, tab: *mut EditorTab, mode: EditorMode) {
    editor_set_mode(app, tab, mode);
}

/// The movable page shown in nb, None if none (the preview itself)
fn movable_current_page(nb: Option<&gtk4::Notebook>) -> Option<gtk4::Widget> {
    let nb = nb?;
    nb.current_page().and_then(|p| nb.nth_page(Some(p))).filter(page_is_movable)
}

/// The tab that a dock / undock (dedicated: the one to come) must keep in
/// front: the one shown in the notebook that has the focus, else the one
/// shown in the preview notebook (dock) or the editor tab used last
fn dock_page_to_keep(app: App, dedicated: bool) -> Option<gtk4::Widget> {
    let nb = focus_route::get(app).notebook;
    if let Some(nb) = &nb {
        let from_panel = app_widget(app, |a| a.editor_box.ptr()).is_some_and(|b| nb.is_ancestor(&b));
        if if dedicated { is_preview(app, nb) } else { from_panel } {
            if let Some(page) = movable_current_page(Some(nb)) {
                return Some(page);
            }
        }
    }
    if dedicated {
        if let Some(page) = movable_current_page(preview_notebook(app).as_ref()) {
            return Some(page);
        }
    }
    tab_container(editor_current(app.as_raw()))
}

/// Move the editor tabs and movable pages to the editor panel (dedicated)
/// or to the preview notebook
pub fn set_dedicated(app: *mut AppData, dedicated: bool) {
    if app.is_null() {
        return;
    }
    let Some(preview) = app_ref(app).map(|a| a.notebook.ptr()).filter(|n| !n.is_null()) else { return };
    app_emit(app_static(app), APP_EVENT_LAYOUT_CHANGED);
    // Each move makes the moved tab current: keep the current one instead
    let keep_page = dock_page_to_keep(app_static(app), dedicated);
    let keep_ptr = keep_page.as_ref().map_or(null_mut(), |p| p.as_ptr());
    let keep = tabs(app_static(app)).into_iter().filter(|&t| !keep_ptr.is_null() && tab_ref(t).is_some_and(|t| t.container.ptr() == keep_ptr))
                        .last().unwrap_or(null_mut());

    let to_move: Vec<*mut EditorTab> =
        tabs(app_static(app)).into_iter().filter(|&t| tab_ref(t).is_some_and(|t| (t.nb.ptr() == preview) == dedicated)).collect();
    for t in to_move {
        move_tab_dedicated(app, t);
    }
    // Canvas, terminal and video tabs go with them
    move_other_pages(app, dedicated);

    let keep_nb = keep_page.as_ref().and_then(notebook_of_page);
    if let (Some(nb), Some(p)) = (&keep_nb, &keep_page) {
        if let Some(page) = nb.page_num(p) {
            nb.set_current_page(Some(page));
        }
    }
    if !keep.is_null() {
        set_last_focused(app_static(app), keep);
    }

    update_panel_visibilities(app);
    app_emit(app_static(app), APP_EVENT_LAYOUT_REBUILT);
    viewer_minimap_update(app_static(app));

    match (&keep_nb, &keep_page) {
        (Some(_), Some(p)) => {
            focus_route::focus_page(app_static(app), p);
            if !keep.is_null() {
                tab_minimap_update(keep);
            }
        }
        _ => {
            let cur = editor_current(app);
            if let Some(v) = tab_view(cur) {
                v.grab_focus();
                tab_minimap_update(cur);
            }
        }
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_set_dedicated(app: *mut AppData, dedicated: Gboolean) {
    set_dedicated(app, dedicated != FALSE);
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_toggle_dedicated(app: *mut AppData) {
    if let Some(a) = app_ref(app) {
        set_dedicated(app, !a.editor_dedicated.get());
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_save_all_buffers(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    for tab in tabs(app_static(app)) {
        if tab_ref(tab).is_none_or(|t| !t.is_buffer.get()) {
            continue;
        }
        if let (Some(path), Some(buffer)) = (tab_path(tab), tab_buffer(tab)) {
            let _ = tab_write(tab, &path);
            buffer.set_modified(false);
        }
    }
}

/// A save updates the preview of the file, unless its tab says not to (tab
/// menu: Update Preview unchecked). A file with a rendered preview is then
/// shown there even when the preview showed another file (a LaTeX document:
/// its PDF once built).
fn update_preview_after_save(app: App, tab: *mut EditorTab) {
    let path = tab_path(tab);
    if editor_preview_paused(app.as_raw(), path.as_deref()) {
        return;
    }
    let cpath = path.as_deref().map(cstring);
    let cpath = cpath.as_ref().map_or(std::ptr::null(), |p| p.as_ptr());
    if preview_path(app) != path {
        if editor_tab_updates_preview(tab) == FALSE || path.as_ref().is_some_and(|p| p.ends_with(b".tex")) {
            // SAFETY: the application, NULL or a C string
            unsafe { latex_build_saved(app.as_raw(), cpath) };
            return;
        }
        let name = tab_name(tab).map(|n| cstring(&n));
        // SAFETY: the application, NULL or C strings
        unsafe {
            preview_state_set_raw(app.as_raw(), FALSE);
            preview_state_set_zoom(app.as_raw(), 1.0);
            preview_state_set_file(app.as_raw(), cpath, name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()));
            preview_state_set_from_editor(app.as_raw());
            monitor_file(app, cpath);
        }
    }
    if let Some(a) = app_mut(app.as_raw()) {
        a.file_dirty.set(false);
    }
    app_emit(app, APP_EVENT_PREVIEW_STALE);
    app_emit(app, APP_EVENT_STATUS_CHANGED);
    // SAFETY: the application, NULL or a C string
    unsafe { latex_build_saved(app.as_raw(), cpath) };
}

fn save_current_impl(app: App, check_disk: bool) -> bool {
    let tab = editor_current(app.as_raw());
    let Some(path) = tab_path(tab) else { return false };
    if check_disk {
        let act = editor_watch_before_save(app.as_raw(), tab);
        if act != EDITOR_WATCH_SAVE_OK {
            if let Some(v) = tab_view(tab) {
                v.grab_focus();
            }
            return act == EDITOR_WATCH_SAVE_RELOADED;
        }
    }
    match tab_write(tab, &path) {
        Err(e) => {
            let msg = crate::glib::printf_strs(&tr("Cannot save %s: %s"),
                                               &[or_null(tab_name(tab).as_deref()), e.message().as_bytes()]);
            notice(app, Some(&msg), false);
        }
        Ok(()) => {
            if let Some(b) = tab_buffer(tab) {
                b.set_modified(false);
            }
            label_update(tab);
            app_emit(app, APP_EVENT_FILES_CHANGED);
            update_preview_after_save(app, tab);
            if let Some(v) = tab_view(tab) {
                v.grab_focus();
            }
        }
    }
    true
}

/// Save the current tab, its file checked on the disk first: whether a
/// tab with a file was there
pub fn editor_save(app: *mut AppData) -> bool {
    if app.is_null() {
        return false;
    }
    save_current_impl(app_static(app), true)
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_save_current(app: *mut AppData) -> Gboolean {
    editor_save(app) as Gboolean
}

/// Save the current tab without checking the disk (:w!)
pub fn editor_save_current_force(app: *mut AppData) -> bool {
    if app.is_null() {
        return false;
    }
    save_current_impl(app_static(app), false)
}

/// Whether saving tab updates the preview (a file the preview renders)
pub extern "C" fn editor_tab_updates_preview(tab: *const EditorTab) -> Gboolean {
    let Some(path) = tab_path(tab).filter(|_| tab_ref(tab).is_some_and(|t| !t.is_buffer.get())) else { return FALSE };
    let name = tab_name(tab).unwrap_or_else(|| path.clone());
    (path.ends_with(b".tex") || file_kind_is_renderable(file_kind_from_name(&name))) as Gboolean
}

/// Whether a tab of path paused its preview updates
pub fn editor_preview_paused(app: *mut AppData, path: Option<&[u8]>) -> bool {
    if app.is_null() {
        return false;
    }
    let Some(path) = path else { return false };
    tabs(app_static(app)).into_iter().any(|t| tab_ref(t).is_some_and(|r| r.preview_paused.get()) && tab_path(t).as_deref() == Some(path))
}

/// Pause (or not) the preview updates of tab's file
pub fn editor_set_preview_paused(app: *mut AppData, tab: *mut EditorTab, paused: bool) {
    let Some(path) = tab_path(tab).filter(|_| !app.is_null()) else { return };
    // The views of one file share the choice
    for t in tabs(app_static(app)) {
        if tab_path(t).as_deref() == Some(&path) {
            if let Some(t) = tab_ref(t) {
                t.preview_paused.set(paused);
            }
        }
    }
    // Back to the saved file: what was saved meanwhile is shown
    if !paused {
        update_preview_after_save(app_static(app), tab);
    }
}

/// Pause (or not) the preview updates of every tab
pub extern "C" fn editor_set_all_preview_paused(app: *mut AppData, paused: Gboolean) {
    if app.is_null() {
        return;
    }
    for t in tabs(app_static(app)) {
        if let Some(t) = tab_ref(t) {
            t.preview_paused.set(paused != 0);
        }
    }
}

/// Write the text of tab to path (its file: recorded as saved)
pub fn tab_write(tab: *mut EditorTab, path: &[u8]) -> Result<(), gtk4::glib::Error> {
    // SAFETY: a live tab
    let text = unsafe { crate::glib::take(editor_tab_file_text(tab)) }.unwrap_or_default();
    file_save_text(path, &text)?;
    if tab_path(tab).as_deref() == Some(path) {
        editor_watch_record(tab);
    }
    Ok(())
}

/// # Safety
/// `tab` a tab, `path` a string, `error` NULL or a place for an error.
pub unsafe extern "C" fn editor_tab_write(tab: *mut EditorTab, path: *const c_char, error: *mut *mut glib::GError) -> Gboolean {
    let Some(path) = crate::glib::cstr(path) else { return FALSE };
    match tab_write(tab, path) {
        Ok(()) => TRUE,
        Err(e) => {
            crate::glib::set_gerror(error.cast(), e);
            FALSE
        }
    }
}

// Safe Rust twins of the C-ABI entry points, for the Rust callers
// (AppData and EditorTab stay raw pointers until step 6)

/// editor_open_file() of Rust strings
pub fn editor_open(app: *mut AppData, name: &[u8], full: &[u8]) {
    open_file(app, Some(name), Some(full));
}

/// editor_open_text_file() of Rust strings
pub fn editor_open_text(app: *mut AppData, name: &[u8], full: &[u8]) {
    if app.is_null() {
        return;
    }
    open_text_file(app, Some(name), Some(full));
}

/// editor_open_contents() of contents (copied)
pub fn editor_open_bytes(app: *mut AppData, name: &[u8], full: &[u8], contents: &[u8]) {
    if app.is_null() {
        return;
    }
    open_contents(app_static(app), Some(name), full, contents);
}
