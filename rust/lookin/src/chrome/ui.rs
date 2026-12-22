//! The window's keys, the panel focus cycle, quitting and the
//! preview/terminal pane pair (chrome/ui.rs).
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_types::{tab_ptrs, app_static, App};
use crate::canvas::canvas_view::{canvas_view_claims_key, canvas_view_close_shown, canvas_view_save};
use crate::chrome::help_guide::{help_guide_close_shown, help_guide_show};
use crate::chrome::command_palette::command_palette_show;
use crate::chrome::diagnostics_tab::diagnostics_tab_close_shown;
use crate::chrome::launcher_tab::launcher_tab_close_shown;
use crate::chrome::preferences::preferences_show;
use crate::chrome::themes::themes_zoom;
use crate::chrome::welcome_tab::welcome_tab_close_shown;
use crate::code::code_problems::code_problems_close_shown;
use crate::code::code_refs::code_refs_close_shown;
use crate::code::code_workspace_symbols::code_workspace_symbols_show;
use crate::core::app_events::{app_emit, app_notice, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT,
                              APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{AppData};
use crate::debug::debug_session::debug_handle_key;
use crate::debug::debug_tab::{debug_tab_close_shown, debug_tab_has_focus};
use crate::diskuse::disk_usage_tab::disk_usage_tab_close_shown;
use crate::editor::editor::{editor_close_tab, editor_confirm_discard_workspace, editor_current_tab, editor_save_current,
                            editor_toggle_line_numbers};
use crate::editor::editor_defs::{EditorMoveDirection, EDITOR_MOVE_DOWN, EDITOR_MOVE_LEFT, EDITOR_MOVE_RIGHT, EDITOR_MOVE_UP};
use crate::editor::editor_modes::{editor_modes_cancel_pending, editor_modes_claims_key};
use crate::editor::editor_notebooks::{editor_get_all_notebooks, editor_move_page_direction, editor_move_tab_direction};
use crate::editor::editor_swap::editor_swap_active;
use crate::editor::editor_tagbar::editor_tagbar_list;
use crate::explorer::file_list_nav::toggle_remote_view;
use crate::explorer::nav_keys::nav_keys_lookup;
use crate::games::games::games_tab_close_shown;
use crate::gettext::tr;
use crate::jupyter::ipynb_save::ipynb_tab_confirm_quit;
use crate::jupyter::ipynb_tab::{ipynb_tab_close_shown, ipynb_tab_save_all, ipynb_tab_save_focused, ipynb_tab_tagbar_list};
use crate::media::video_tab::video_tab_close_shown;
use crate::notes::notes::notes_get_root_dir;
use crate::notes::notes_actions::notes_edit_selected;
use crate::notes::notes_search::notes_search_area;
use crate::preview::browser::{browser_close_shown, browser_open};
use crate::preview::diff_tab::diff_tab_close_shown;
use crate::preview::preview_tagbar::preview_tagbar_list;
use crate::search::deep_search_tab::deep_search_tab_close_shown;
use crate::search::project_search::{project_search_show, project_search_show_notes};
use crate::search::quick_open::{quick_open_show, quick_open_show_recent};
use crate::sysmon::sysmon_tab::sysmon_tab_close_shown;
use crate::tasks::task_page::{task_page_close_shown, task_page_step};
use crate::tasks::task_run::{task_run_again, task_run_choose, task_run_stop};
use crate::terminal::terminal::terminal_open;
use crate::widgets::dialog::app_dialog_is_open;
use crate::widgets::focus_route::{self, focus_route_focus_page, focus_route_get, FocusInfo, FOCUS_AREA_EDITOR,
                                  FOCUS_AREA_PAGE};
use crate::widgets::panels::{app_nav_style, update_active_panel_highlight, wire_paned_controllers};
use crate::workspace::layout_history::{layout_history_back, layout_history_forward};
use crate::workspace::layout_switcher::layout_switcher_show;
use crate::workspace::session::session_save_now;
use crate::workspace::workspace::{workspace_add, workspace_minimap_redraw, workspace_remove, workspace_switch};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::translate::{from_glib, from_glib_borrow};
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint, c_void};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
const TRUE: gffi::gboolean = 1;
const FALSE: gffi::gboolean = 0;

use crate::core::app_types::{EDITOR_MODE_EMACS, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM, SIDEBAR_VIEW_NOTES};
use crate::explorer::nav_keys::{NAV_NONE, NAV_PANEL_NEXT, NAV_PANEL_PREV, NAV_PREFIX_CTRL_W, NAV_PREFIX_NONE,
                                NAV_QUICK_OPEN, NAV_STYLE_VIM, NAV_TAB_CLOSE, NAV_TAB_NEXT, NAV_TAB_PREV,
                                NAV_WORKSPACE_SYMBOLS};
use crate::chrome::preferences::PREFERENCES_APPEARANCE;

const CONTROL: u32 = gdk::GDK_CONTROL_MASK;
const ALT: u32 = gdk::GDK_ALT_MASK;
const SHIFT: u32 = gdk::GDK_SHIFT_MASK;

fn widget_of(w: *mut Widget) -> Option<gtk4::Widget> {
    // SAFETY: NULL or a live widget of the application (maybe floating:
    // borrowed, then referenced)
    (!w.is_null()).then(|| (*unsafe { from_glib_borrow::<_, gtk4::Widget>(w) }).clone())
}

/// The focused widget of the window, NULL if none
fn window_focus(app: App) -> *mut Widget {
    let window = widget_of(app.window.ptr().cast()).and_downcast::<gtk4::Window>();
    // The window holds the focus widget: the pointer stays valid after the
    // value goes
    window.and_then(|w| GtkWindowExt::focus(&w)).map_or(null_mut(), |f| f.as_ptr())
}

unsafe fn ptr_array_items<'a>(arr: *mut gffi::GPtrArray) -> &'a [*mut c_void] {
    if (*arr).len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts((*arr).pdata.cast(), (*arr).len as usize)
    }
}

fn on_window_notify_focus_widget(app: App) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        // A key sequence started elsewhere does not carry over (g, C-x, Ctrl+W)
        focus_route::focus_changed(app);
        let focus = window_focus(app);
        for t in tab_ptrs(&app.editors) {
            if !t.is_null() && !(*t).container.ptr().is_null() && (focus.is_null() || gtk::gtk_widget_is_ancestor(focus, (*t).container.ptr()) == FALSE) {
                editor_modes_cancel_pending(t);
            }
        }
        // The editor mode shown in the status bar follows the focused panel
        if update_active_panel_highlight(app) != FALSE {
            app_emit(app, APP_EVENT_STATUS_CHANGED);
        }
    }
}

pub fn wire_focus_tracking(app: App) {
    if app.window.ptr().is_null() {
        return;
    }
    if let Some(window) = widget_of(app.window.ptr().cast()) {
        // SAFETY: the application outlives its window
        window.connect_notify_local(Some("focus-widget"), move |_, _| on_window_notify_focus_widget(app));
    }
    update_active_panel_highlight(app);
}

/// The tagbar list on screen in page (editor tab, notebook tab or preview),
/// or NULL
unsafe fn page_tagbar(app: App, page: *mut Widget) -> *mut Widget {
    let tab = widget_of(page).map_or(std::ptr::null_mut(), |p| focus_route::page_tab(app, &p));
    let mut list = if tab.is_null() { ipynb_tab_tagbar_list(page) } else { editor_tagbar_list(tab) };
    if list.is_null() && tab.is_null() {
        list = preview_tagbar_list(app);
    }
    if list.is_null() || gtk::gtk_widget_get_mapped(list) == FALSE || gtk::gtk_widget_is_ancestor(list, page) == FALSE {
        return null_mut();
    }
    list
}

/// Panels in focus order: the explorer list, the page shown in each notebook
/// (in screen order: the preview notebook first, last when the editor panel
/// is left of it) followed by its tagbar when shown, the terminal
/// panes. Pages get the focus with focus_route_focus_page() (editor view,
/// preview text, list of a list page).
pub fn focus_adjacent_panel(step: c_int, app: App) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let mut panels: Vec<*mut Widget> = Vec::new();
        let mut pages: Vec<*mut Widget> = Vec::new(); // the panels that are notebook pages
        let mut current: c_int = -1;

        if app.left_vbox.ptr().is_null() || gtk::gtk_widget_get_visible(app.left_vbox.ptr()) != FALSE {
            panels.push(app.tree_view.ptr());
        }
        let mut nbs: Vec<*mut Widget> = Vec::new();
        if !app.editor_box.ptr().is_null() && gtk::gtk_widget_get_visible(app.editor_box.ptr()) != FALSE {
            let arr = editor_get_all_notebooks(app).cast::<gffi::GPtrArray>();
            for &nb in ptr_array_items(arr) {
                nbs.push(nb.cast());
            }
            gffi::g_ptr_array_unref(arr);
        }
        if app.viewer_box.ptr().is_null() || gtk::gtk_widget_get_visible(app.viewer_box.ptr()) != FALSE {
            if editor_swap_active(app) != FALSE {
                nbs.push(app.notebook.ptr());
            } else {
                nbs.insert(0, app.notebook.ptr());
            }
        }
        for &nb in &nbs {
            let p = gtk::gtk_notebook_get_current_page(nb.cast());
            let page = if p >= 0 { gtk::gtk_notebook_get_nth_page(nb.cast(), p) } else { null_mut() };
            if !page.is_null() {
                panels.push(page);
                pages.push(page);
                let tagbar = page_tagbar(app, page);
                if !tagbar.is_null() {
                    panels.push(tagbar);
                }
            }
        }
        #[cfg(have_vte)]
        if gtk::gtk_widget_get_visible(app.term_scroll.ptr()) != FALSE {
            for p in crate::terminal::terminal::visible_panes(app) {
                panels.push(gtk4::prelude::ObjectType::as_ptr(&p).cast());
            }
        }
        let count = panels.len() as c_int;
        if count == 0 {
            return;
        }

        // Which panel owns the focus? The tagbar inside a page first; a focused
        // tab bar counts as its page
        let mut info: FocusInfo = std::mem::zeroed();
        focus_route_get(app, &mut info);
        let mut pass = 0;
        while pass < 2 && current < 0 {
            let mut w = if pass == 0 { info.focus } else { info.page };
            while !w.is_null() && current < 0 {
                if let Some(i) = panels.iter().position(|&p| p == w) {
                    current = i as c_int;
                    break;
                }
                w = gtk::gtk_widget_get_parent(w);
            }
            pass += 1;
        }
        if current < 0 {
            current = 0; // unknown focus: count as first panel
        }

        let target = panels[((current + step + count) % count) as usize];
        if pages.contains(&target) {
            focus_route_focus_page(app, target);
        } else {
            gtk::gtk_widget_grab_focus(target);
        }
    }
}

/// APP_EVENT_FOCUS_NEXT_PANEL subscriber
pub fn focus_next_panel(app: App) {
    focus_adjacent_panel(1, app);
}

/// APP_EVENT_FOCUS_PREV_PANEL subscriber
pub fn focus_prev_panel(app: App) {
    focus_adjacent_panel(-1, app);
}

/// Close the focused editor tab, else the current one if it is on screen
/// (never a tab hidden behind Git or References)
pub fn close_shown_tab(app: App) {
    // SAFETY: the widgets of the application's fields, used on the GTK thread
    unsafe {
        let mut info: FocusInfo = std::mem::zeroed();
        focus_route_get(app, &mut info);
        if !(info.area == FOCUS_AREA_EDITOR && !info.tab.is_null()) {
            if launcher_tab_close_shown(app) != FALSE
               || canvas_view_close_shown(app) != FALSE
               || video_tab_close_shown(app) != FALSE
               || ipynb_tab_close_shown(app) != FALSE
               || diff_tab_close_shown(app) != FALSE
               || help_guide_close_shown(app)
               || sysmon_tab_close_shown(app.as_raw()) != FALSE
               || diagnostics_tab_close_shown(app)
               || welcome_tab_close_shown(app) != FALSE
               || disk_usage_tab_close_shown(app) != FALSE
               || deep_search_tab_close_shown(app)
               || browser_close_shown(app) != FALSE
               || games_tab_close_shown(app)
            {
                return;
            }
            if code_problems_close_shown(app) != FALSE
               || code_refs_close_shown(app) != FALSE
               || task_page_close_shown(app) != FALSE
               || debug_tab_close_shown(app)
            {
                return;
            }
        }
        let t = if info.area == FOCUS_AREA_EDITOR && !info.tab.is_null() { info.tab } else { editor_current_tab(app) };
        if !t.is_null() && !(*t).container.ptr().is_null() && gtk::gtk_widget_get_mapped((*t).container.ptr()) != FALSE {
            editor_close_tab(app, t);
        }
    }
}

/// The keyboard focus is in a terminal (its pane or a tab of the editor area)
fn focus_in_terminal(app: App) -> bool {
    #[cfg(have_vte)]
    {
        // No VteTerminal type registered: no terminal was made
        let vte = gtk4::glib::Type::from_name("VteTerminal");
        let focus = widget_of(window_focus(app));
        vte.is_some_and(|vte| focus.is_some_and(|f| f.ancestor(vte).is_some()))
    }
    #[cfg(not(have_vte))]
    {
        let _ = app;
        false
    }
}

/// Before quitting (Ctrl+Q, window closed): confirm unsaved changes of every
/// workspace, then save canvases and the session. FALSE when the user cancels.
pub fn ui_confirm_quit(app: App) -> gffi::gboolean {
    for i in 0..app.num_workspaces.get() as usize {
        if editor_confirm_discard_workspace(app, &(&app.workspaces)[i].editors) == FALSE {
            return FALSE;
        }
    }
    if ipynb_tab_confirm_quit(app) == FALSE {
        return FALSE;
    }
    canvas_view_save(app);
    ipynb_tab_save_all(app);
    session_save_now(app);
    TRUE
}

/// Ctrl+Q: ui_confirm_quit(), then leave the main loop (APP_EVENT_QUIT subscriber)
pub fn ui_quit(app: App) {
    // SAFETY: the widgets of the application's fields, used on the GTK thread
    unsafe {
        if ui_confirm_quit(app) != FALSE && !app.main_loop.is_null() && gffi::g_main_loop_is_running(app.main_loop) != FALSE {
            gffi::g_main_loop_quit(app.main_loop);
        }
    }
}

fn is_key(keyval: c_uint, keys: &[c_uint]) -> bool {
    keys.contains(&keyval)
}

/// # Safety
/// `data` the application.
pub unsafe extern "C" fn on_window_key_press(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                             state: gdk::GdkModifierType, data: gffi::gpointer) -> gffi::gboolean {
    use gdk::*;
    let app = data as *mut AppData;

    // A dialog is open: its keys only (window shortcuts would act behind it)
    if app_dialog_is_open((*app).window.ptr()) != 0 {
        return FALSE;
    }

    // Ctrl+Q: quit
    if state & CONTROL != 0 && is_key(keyval, &[GDK_KEY_q as c_uint, GDK_KEY_Q as c_uint]) {
        ui_quit(app_static(app));
        return TRUE;
    }

    // Keys the focused editor tab needs (Org-mode C-c prefixes, Alt+arrows)
    if editor_modes_claims_key(app_static(app), keyval, state) != FALSE {
        return FALSE;
    }

    // Ctrl+= / Ctrl+- / Ctrl+0 zoom the focused Canvas page
    if canvas_view_claims_key(app_static(app), keyval, state) != FALSE {
        return FALSE;
    }

    // Where the focus is decides what the keys below do
    let mut info: FocusInfo = std::mem::zeroed();
    focus_route_get(app_static(app), &mut info);

    // The focus in an editor tab (or on its tab) of a mode with its own keys
    let cur_tab = if info.area == FOCUS_AREA_EDITOR { info.tab } else { null_mut() };
    let is_modal_tab = !cur_tab.is_null()
                       && ((*cur_tab).mode.get() == EDITOR_MODE_EMACS || (*cur_tab).mode.get() == EDITOR_MODE_ORGMODE
                           || (*cur_tab).mode.get() == EDITOR_MODE_VIM);

    // Emacs and Org-mode tabs keep C-r (search backward), C-S-f / C-S-b
    // (select forward / backward) and M-l (downcase word)
    let is_emacs_tab = is_modal_tab && ((*cur_tab).mode.get() == EDITOR_MODE_EMACS || (*cur_tab).mode.get() == EDITOR_MODE_ORGMODE);

    // Vim Ctrl+W window commands (c, w, W, h, l...) in a page whose focused
    // widget has no navigation keys of its own (a text view such as the
    // Build output or the Debug console, a field, a button, an empty list):
    // taken here, so that Ctrl+W waits for its second key instead of
    // closing the tab at once, and that key never reaches the widget
    if info.area == FOCUS_AREA_PAGE && info.nav_keys == FALSE && app_nav_style(app_static(app)) == NAV_STYLE_VIM {
        let ctrl_w = state & (CONTROL | ALT | SHIFT) == CONTROL && gdk_keyval_to_lower(keyval) == GDK_KEY_w as c_uint;
        if ctrl_w || (*app).nav_prefix.get() == NAV_PREFIX_CTRL_W {
            let mut next = NAV_PREFIX_NONE;
            let action = nav_keys_lookup(NAV_STYLE_VIM, (*app).nav_prefix.get(), keyval, state, Some(&mut next));
            (*app).nav_prefix.set(next);
            match action {
                NAV_PANEL_NEXT | NAV_PANEL_PREV | NAV_TAB_CLOSE | NAV_TAB_NEXT | NAV_TAB_PREV => {
                    focus_route::panel_action(app_static(app), widget_of(info.focus).as_ref(), action)
                }
                _ => {}
            }
            return TRUE;
        }
    }

    // F1: the user guide (Help tab), from anywhere
    if keyval == GDK_KEY_F1 as c_uint && state & (CONTROL | ALT | SHIFT) == 0 {
        help_guide_show(app_static(app), None);
        return TRUE;
    }

    // F7: run the project's task again, Shift+F7: choose one, Ctrl+F7:
    // stop it; F8 / Shift+F8: next / previous message of the Build tab (an
    // editor tab steps through its diagnostics when the tab is closed).
    // Terminals keep their function keys.
    if is_key(keyval, &[GDK_KEY_F7 as c_uint, GDK_KEY_F8 as c_uint]) && state & ALT == 0 && !focus_in_terminal(app_static(app)) {
        let ctrl = state & CONTROL != 0;
        let shift = state & SHIFT != 0;
        if keyval == GDK_KEY_F7 as c_uint {
            if ctrl && !shift {
                if task_run_stop(app_static(app)) == FALSE {
                    let msg = tr("No task is running");
                    app_notice(app_static(app), msg.as_ptr(), FALSE);
                }
            } else if shift && !ctrl {
                task_run_choose(app_static(app));
            } else if !ctrl {
                task_run_again(app_static(app));
            }
            return TRUE;
        }
        if !ctrl && task_page_step(app_static(app), (!shift) as gffi::gboolean) != FALSE {
            return TRUE;
        }
    }

    // Ctrl+PgDn / Ctrl+PgUp in a terminal: its pane's next / previous tab
    #[cfg(have_vte)]
    if state & (CONTROL | SHIFT | ALT) == CONTROL
       && is_key(keyval, &[GDK_KEY_Page_Down as c_uint, GDK_KEY_Page_Up as c_uint])
       && crate::terminal::terminal::terminal_step_tab(app_static(app), if keyval == GDK_KEY_Page_Down as c_uint { 1 } else { -1 }) != FALSE
    {
        return TRUE;
    }

    // Ctrl+Shift+F: search the files of the project, on the Notes page the
    // notes (Search tab); before the navigation keys: Vim's Ctrl+F pages
    // down whatever Shift
    if !is_emacs_tab && state & CONTROL != 0 && state & SHIFT != 0 && state & ALT == 0
       && is_key(keyval, &[GDK_KEY_f as c_uint, GDK_KEY_F as c_uint])
    {
        if (*app).sidebar_view.get() == SIDEBAR_VIEW_NOTES {
            let root = notes_get_root_dir();
            project_search_show_notes(app_static(app), crate::glib::cstr(root), notes_search_area(app_static(app)));
            gffi::g_free(root.cast());
        } else {
            project_search_show(app_static(app));
        }
        return TRUE;
    }

    // Quick open: Emacs C-x C-f in the explorer, the viewer and the list pages
    if info.nav_keys != FALSE && nav_keys_lookup(app_nav_style(app_static(app)), (*app).nav_prefix.get(), keyval, state, None) == NAV_QUICK_OPEN {
        (*app).nav_prefix.set(NAV_PREFIX_NONE);
        quick_open_show(app_static(app));
        return TRUE;
    }

    // Symbols of the project: Emacs M-g s in the explorer, the viewer and the list pages
    if info.nav_keys != FALSE
       && nav_keys_lookup(app_nav_style(app_static(app)), (*app).nav_prefix.get(), keyval, state, None) == NAV_WORKSPACE_SYMBOLS
    {
        (*app).nav_prefix.set(NAV_PREFIX_NONE);
        code_workspace_symbols_show(app_static(app), null_mut(), None);
        return TRUE;
    }

    // Navigation keys of the global mode go to the explorer, the viewer and
    // the list pages (Emacs C-s / C-r search there, Vim Ctrl+W starts a
    // window command)
    if info.nav_keys != FALSE && nav_keys_lookup(app_nav_style(app_static(app)), (*app).nav_prefix.get(), keyval, state, None) != NAV_NONE {
        return FALSE;
    }

    // Ctrl+= / Ctrl+- / Ctrl+0: interface and code fonts larger, smaller,
    // back to the theme's sizes (Ctrl+Shift+- is Notepad's forward)
    if state & CONTROL != 0 && state & ALT == 0 {
        let shift = state & SHIFT != 0;
        if is_key(keyval, &[GDK_KEY_equal as c_uint, GDK_KEY_plus as c_uint, GDK_KEY_KP_Add as c_uint]) {
            themes_zoom(app_static(app), 1);
            return TRUE;
        }
        if !shift && is_key(keyval, &[GDK_KEY_minus as c_uint, GDK_KEY_KP_Subtract as c_uint]) {
            themes_zoom(app_static(app), -1);
            return TRUE;
        }
        if !shift && is_key(keyval, &[GDK_KEY_0 as c_uint, GDK_KEY_KP_0 as c_uint]) {
            themes_zoom(app_static(app), 0);
            return TRUE;
        }
        // Ctrl+,: Preferences, on the last section shown
        if !shift && keyval == GDK_KEY_comma as c_uint {
            preferences_show(app_static(app), std::ptr::null());
            return TRUE;
        }
    }

    // Alt+Shift+Left / Alt+Shift+Right: previous / next layout in this workspace's history;
    // Alt+Left / Alt+Right: panel focus cycling (Ctrl+Alt+Arrows move editor tabs)
    if state & ALT != 0 && state & CONTROL == 0 && is_key(keyval, &[GDK_KEY_Left as c_uint, GDK_KEY_Right as c_uint]) {
        if state & SHIFT != 0 {
            if keyval == GDK_KEY_Left as c_uint {
                layout_history_back(app_static(app));
            } else {
                layout_history_forward(app_static(app));
            }
            return TRUE;
        }
        focus_adjacent_panel(if keyval == GDK_KEY_Right as c_uint { 1 } else { -1 }, app_static(app));
        return TRUE;
    }

    // Alt+1 .. Alt+8: switch virtual workspace; Alt++ / Alt+-: add/remove workspace
    // (not with Ctrl: Ctrl+Alt+- goes back in the code navigation history)
    if state & ALT != 0 && state & CONTROL == 0 {
        if keyval >= GDK_KEY_1 as c_uint && keyval <= GDK_KEY_8 as c_uint {
            let idx = (keyval - GDK_KEY_1 as c_uint) as c_int;
            if idx < (*app).num_workspaces.get() {
                workspace_switch(app_static(app), idx);
            }
            return TRUE;
        }
        if is_key(keyval, &[GDK_KEY_plus as c_uint, GDK_KEY_equal as c_uint, GDK_KEY_KP_Add as c_uint]) {
            workspace_add(app_static(app));
            return TRUE;
        }
        if is_key(keyval, &[GDK_KEY_minus as c_uint, GDK_KEY_KP_Subtract as c_uint]) {
            workspace_remove(app_static(app), (*app).current_ws.get());
            return TRUE;
        }
        // Alt+T: Preferences on Appearance (themes and fonts)
        if is_key(keyval, &[GDK_KEY_t as c_uint, GDK_KEY_T as c_uint]) && state & CONTROL == 0 {
            preferences_show(app_static(app), PREFERENCES_APPEARANCE.as_ptr());
            return TRUE;
        }
        // Alt+R: recent folders and files
        if is_key(keyval, &[GDK_KEY_r as c_uint, GDK_KEY_R as c_uint]) {
            quick_open_show_recent(app_static(app));
            return TRUE;
        }
        // Alt+L: workspace layout switcher (Ctrl+Alt+L moves editor tabs;
        // Emacs tabs keep M-l)
        if !is_emacs_tab && is_key(keyval, &[GDK_KEY_l as c_uint, GDK_KEY_L as c_uint]) && state & CONTROL == 0 {
            layout_switcher_show(app_static(app));
            return TRUE;
        }
    }

    // Ctrl+Shift+L: stack the panels or restore side-by-side layout.
    // Shift makes the keyval uppercase, so accept both l and L.
    if state & CONTROL != 0 && state & SHIFT != 0 && is_key(keyval, &[GDK_KEY_l as c_uint, GDK_KEY_L as c_uint]) {
        layout_toggle(app_static(app));
        return TRUE;
    }

    // Ctrl+Shift+B: a new browser tab (Emacs tabs keep it: C-S-b selects
    // backward)
    if !is_emacs_tab && state & CONTROL != 0 && state & SHIFT != 0 && state & ALT == 0
       && is_key(keyval, &[GDK_KEY_b as c_uint, GDK_KEY_B as c_uint])
    {
        browser_open(app_static(app), std::ptr::null());
        return TRUE;
    }

    // The debugger's keys in the Debug and Build tabs (editor tabs take them
    // themselves)
    let focused = window_focus(app_static(app));
    let in_build = !(*app).build_page.ptr().is_null() && !focused.is_null() && gtk::gtk_widget_is_ancestor(focused, (*app).build_page.ptr()) != FALSE;
    if (debug_tab_has_focus(app_static(app)) || in_build) && debug_handle_key(app_static(app), editor_current_tab(app_static(app)), keyval, state) {
        return TRUE;
    }

    // Ctrl+Shift+P: the command palette (a terminal keeps it)
    if state & CONTROL != 0 && state & SHIFT != 0 && state & ALT == 0
       && is_key(keyval, &[GDK_KEY_p as c_uint, GDK_KEY_P as c_uint]) && !focus_in_terminal(app_static(app))
    {
        command_palette_show(app_static(app));
        return TRUE;
    }

    // Ctrl+P: quick open (Vim and Emacs tabs keep Ctrl+P; Emacs C-p in the
    // explorer is a navigation key, handled above)
    // A terminal keeps Ctrl+P (the shell's previous command)
    if !is_modal_tab && state & CONTROL != 0 && state & (SHIFT | ALT) == 0
       && is_key(keyval, &[GDK_KEY_p as c_uint, GDK_KEY_P as c_uint]) && !focus_in_terminal(app_static(app))
    {
        quick_open_show(app_static(app));
        return TRUE;
    }

    // Ctrl+Alt+O: symbols of the project of the explorer's folder (editor
    // tabs have their own key, for the project of their file; a terminal
    // keeps it)
    if info.area != FOCUS_AREA_EDITOR && state & CONTROL != 0 && state & ALT != 0 && state & SHIFT == 0
       && is_key(keyval, &[GDK_KEY_o as c_uint, GDK_KEY_O as c_uint]) && !focus_in_terminal(app_static(app))
    {
        code_workspace_symbols_show(app_static(app), null_mut(), None);
        return TRUE;
    }

    if !is_modal_tab {
        // Ctrl+S: save current editor tab; Ctrl+W: close current editor tab
        // A terminal keeps Ctrl+S (the shell's forward history search)
        if state & CONTROL != 0 && state & SHIFT == 0 && is_key(keyval, &[GDK_KEY_s as c_uint, GDK_KEY_S as c_uint])
           && !focus_in_terminal(app_static(app))
        {
            if ipynb_tab_save_focused(app_static(app)) != FALSE {
                return TRUE;
            }
            return editor_save_current(app_static(app));
        }
        // A terminal keeps Ctrl+W (the shell erases the word before)
        if state & CONTROL != 0 && is_key(keyval, &[GDK_KEY_w as c_uint, GDK_KEY_W as c_uint]) && !focus_in_terminal(app_static(app)) {
            close_shown_tab(app_static(app));
            return TRUE;
        }
    }

    // Ctrl+Alt+Arrow / Ctrl+Alt+HJKL: move the editor tab, or the Canvas tab
    // with the focus
    if state & CONTROL != 0 && state & ALT != 0 {
        let right = is_key(keyval, &[GDK_KEY_Right as c_uint, GDK_KEY_l as c_uint, GDK_KEY_L as c_uint]);
        let left = is_key(keyval, &[GDK_KEY_Left as c_uint, GDK_KEY_h as c_uint, GDK_KEY_H as c_uint]);
        let down = is_key(keyval, &[GDK_KEY_Down as c_uint, GDK_KEY_j as c_uint, GDK_KEY_J as c_uint]);
        let up = is_key(keyval, &[GDK_KEY_Up as c_uint, GDK_KEY_k as c_uint, GDK_KEY_K as c_uint]);
        let dir: EditorMoveDirection = if right {
            EDITOR_MOVE_RIGHT
        } else if left {
            EDITOR_MOVE_LEFT
        } else if down {
            EDITOR_MOVE_DOWN
        } else if up {
            EDITOR_MOVE_UP
        } else {
            -1
        };
        if dir >= 0 && !focus_in_terminal(app_static(app)) {
            let mut info: FocusInfo = std::mem::zeroed();
            focus_route_get(app_static(app), &mut info);
            if info.tab.is_null() && !info.page.is_null() && editor_move_page_direction(app_static(app), info.page, dir) != FALSE {
                return TRUE;
            }
        }
        if right {
            editor_move_tab_direction(app_static(app), null_mut(), EDITOR_MOVE_RIGHT);
            return TRUE;
        }
        if left {
            editor_move_tab_direction(app_static(app), null_mut(), EDITOR_MOVE_LEFT);
            return TRUE;
        }
        if down {
            editor_move_tab_direction(app_static(app), null_mut(), EDITOR_MOVE_DOWN);
            return TRUE;
        }
        if up {
            editor_move_tab_direction(app_static(app), null_mut(), EDITOR_MOVE_UP);
            return TRUE;
        }
        // Ctrl+Alt+N: line numbers of the current editor tab
        if is_key(keyval, &[GDK_KEY_n as c_uint, GDK_KEY_N as c_uint]) {
            editor_toggle_line_numbers(app_static(app), null_mut());
            return TRUE;
        }
    }

    // Ctrl+Shift+R: toggle Remote (SSH) view
    if state & CONTROL != 0 && state & SHIFT != 0 && is_key(keyval, &[GDK_KEY_r as c_uint, GDK_KEY_R as c_uint]) {
        toggle_remote_view(app_static(app));
        return TRUE;
    }

    // Ctrl+R or F2: rename current note / notebook if notes view is active
    if (!is_emacs_tab && state & CONTROL != 0 && state & SHIFT == 0 && is_key(keyval, &[GDK_KEY_r as c_uint, GDK_KEY_R as c_uint]))
       || (keyval == GDK_KEY_F2 as c_uint && state & SHIFT == 0 && state & CONTROL == 0)
    {
        if (*app).sidebar_view.get() == SIDEBAR_VIEW_NOTES {
            notes_edit_selected(app_static(app));
            return TRUE;
        }
    }

    // Ctrl+T: new terminal tab; Ctrl+Shift+T: new terminal pane below the
    // focused one
    if state & CONTROL == 0 || !is_key(keyval, &[GDK_KEY_t as c_uint, GDK_KEY_T as c_uint]) {
        return FALSE;
    }

    terminal_open(app_static(app), keyval == GDK_KEY_T as c_uint /* new row below? */, None);
    TRUE
}

/// Restore saved split proportion once new paned is laid out
///
/// # Safety
/// `data` the application.
pub unsafe extern "C" fn layout_position_idle(data: gffi::gpointer) -> gffi::gboolean {
    app_emit(app_static(data.cast()), APP_EVENT_LAYOUT_REBUILT);
    FALSE
}

/// The viewer side of the terminal split shrinks below its minimum size only
/// beside the terminal. Stacked over it, GtkPaned would otherwise give it,
/// when the window measures its width for its minimum height, less height
/// than its pages need (GTK warns), as it counts a side that may shrink as 0.
fn sync_viewer_shrink(right_paned: &gtk4::Paned) {
    right_paned.set_shrink_start_child(right_paned.orientation() == gtk4::Orientation::Horizontal);
}

/// Assemble viewer and terminal into a pane pair with given orientation
pub fn layout_build(app: App, orientation: gtk::GtkOrientation) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if !app.right_paned.ptr().is_null() {
            gtk::gtk_orientable_set_orientation(app.right_paned.ptr().cast(), orientation);
            app_emit(app, APP_EVENT_LAYOUT_REBUILT);
            return;
        }

        let paned = gtk4::Paned::new(from_glib(orientation));
        paned.set_hexpand(true);
        paned.set_vexpand(true);
        let center_child = widget_of(if app.editor_paned.ptr().is_null() { app.viewer_box.ptr() } else { app.editor_paned.ptr() });
        paned.set_start_child(center_child.as_ref());
        paned.set_resize_start_child(false);
        sync_viewer_shrink(&paned);
        paned.connect_orientation_notify(sync_viewer_shrink);
        let term_scroll = widget_of(app.term_scroll.ptr());
        paned.set_end_child(term_scroll.as_ref());
        paned.set_resize_end_child(true);
        paned.set_shrink_end_child(true);

        // Min sizes valid for both orientations
        if let Some(term_scroll) = &term_scroll {
            term_scroll.set_size_request(120, 80);
        }

        let right_paned: *mut Widget = paned.upcast_ref::<gtk4::Widget>().as_ptr(); // held by main_paned below
        app.right_paned.set_ptr(right_paned);

        wire_paned_controllers(&paned, app);

        gtk::gtk_paned_set_end_child(app.main_paned.ptr().cast(), right_paned);
        gtk::gtk_paned_set_resize_end_child(app.main_paned.ptr().cast(), TRUE);
        gtk::gtk_paned_set_shrink_end_child(app.main_paned.ptr().cast(), TRUE);

        // Restore saved split proportions
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
}

/// Ctrl+Shift+L: stack terminal pane under viewer or place it beside it
pub fn layout_toggle(app: App) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        app_emit(app, APP_EVENT_LAYOUT_CHANGED);
        let next_orient = if gtk::gtk_orientable_get_orientation(app.right_paned.ptr().cast()) == gtk::GTK_ORIENTATION_HORIZONTAL {
            gtk::GTK_ORIENTATION_VERTICAL
        } else {
            gtk::GTK_ORIENTATION_HORIZONTAL
        };
        if app.current_ws.get() >= 0 && app.current_ws.get() < app.num_workspaces.get() {
            app.workspaces[app.current_ws.get() as usize].right_orient.set(next_orient);
        }
        layout_build(app, next_orient);
        workspace_minimap_redraw(app);
    }
}
