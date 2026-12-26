//! The window's keys, the panel focus cycle, quitting and the
//! preview/terminal pane pair (chrome/ui.rs).

#![forbid(unsafe_code)]

use crate::canvas::canvas_view::{canvas_view_claims_key, canvas_view_close_shown, canvas_view_save};
use crate::chrome::command_palette::command_palette_show;
use crate::chrome::diagnostics_tab::diagnostics_tab_close_shown;
use crate::chrome::help_guide::{help_guide_close_shown, help_guide_show};
use crate::chrome::launcher_tab::launcher_tab_close_shown;
use crate::chrome::preferences::preferences_show;
use crate::chrome::themes::themes_zoom;
use crate::chrome::welcome_tab::welcome_tab_close_shown;
use crate::code::code_problems::code_problems_close_shown;
use crate::code::code_refs::code_refs_close_shown;
use crate::code::code_workspace_symbols::code_workspace_symbols_show;
use crate::core::app_events::{
    app_emit, notice, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT, APP_EVENT_STATUS_CHANGED,
};
use crate::core::app_types::App;
use crate::debug::debug_session::debug_handle_key;
use crate::debug::debug_tab::{debug_tab_close_shown, debug_tab_has_focus};
use crate::diskuse::disk_usage_tab::disk_usage_tab_close_shown;
use crate::editor::editor::{
    editor_close_tab, editor_confirm_discard_workspace, editor_current_tab, editor_toggle_line_numbers,
};
use crate::editor::editor_defs::{
    EditorMoveDirection, EDITOR_MOVE_DOWN, EDITOR_MOVE_LEFT, EDITOR_MOVE_RIGHT, EDITOR_MOVE_UP,
};
use crate::editor::editor_modes::{editor_modes_cancel_pending, editor_modes_claims_key};
use crate::editor::editor_notebooks::{editor_move_tab_direction, move_page_direction, panel_notebooks};
use crate::editor::editor_save::editor_save_soon;
use crate::editor::editor_swap::editor_swap_active;
use crate::editor::editor_tagbar::editor_tagbar_list;
use crate::explorer::file_list_nav::toggle_remote_view;
use crate::explorer::nav_keys::nav_keys_lookup;
use crate::games::games::games_tab_close_shown;
use crate::gettext::tr;
use crate::jupyter::ipynb_save::ipynb_tab_confirm_quit;
use crate::jupyter::ipynb_tab::{
    ipynb_tab_close_shown, ipynb_tab_save_all, ipynb_tab_save_focused, ipynb_tab_tagbar_list,
};
use crate::media::video_tab::video_tab_close_shown;
use crate::notes::notes::notes_root_dir;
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
use crate::widgets::dialog;
use crate::widgets::focus_route::{self, FOCUS_AREA_EDITOR, FOCUS_AREA_PAGE};
use crate::widgets::panels::{app_nav_style, update_active_panel_highlight, wire_paned_controllers};
use crate::workspace::layout_history::{layout_history_back, layout_history_forward};
use crate::workspace::layout_switcher::layout_switcher_show;
use crate::workspace::session::session_save_now;
use crate::workspace::workspace::{workspace_add, workspace_minimap_redraw, workspace_remove, workspace_switch};
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::translate::IntoGlib;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint};

const TRUE: gffi::gboolean = 1;
const FALSE: gffi::gboolean = 0;

use crate::chrome::preferences::PREFERENCES_APPEARANCE;
use crate::core::app_types::{EDITOR_MODE_EMACS, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM, SIDEBAR_VIEW_NOTES};
use crate::explorer::nav_keys::{
    NAV_NONE, NAV_PANEL_NEXT, NAV_PANEL_PREV, NAV_PREFIX_CTRL_W, NAV_PREFIX_NONE, NAV_QUICK_OPEN, NAV_STYLE_VIM,
    NAV_TAB_CLOSE, NAV_TAB_NEXT, NAV_TAB_PREV, NAV_WORKSPACE_SYMBOLS,
};

const CONTROL: u32 = gdk::GDK_CONTROL_MASK;
const ALT: u32 = gdk::GDK_ALT_MASK;
const SHIFT: u32 = gdk::GDK_SHIFT_MASK;

/// The focused widget of the window
fn window_focus(app: App) -> Option<gtk4::Widget> {
    app.window.get().and_then(|w| GtkWindowExt::focus(&w))
}

fn on_window_notify_focus_widget(app: App) {
    // A key sequence started elsewhere does not carry over (g, C-x, Ctrl+W)
    focus_route::focus_changed(app);
    let focus = window_focus(app);
    let open = app.editors.borrow().clone(); // no borrow held in the loop
    for t in open {
        if t.container.get().is_some_and(|c| !focus.as_ref().is_some_and(|f| f.is_ancestor(&c))) {
            editor_modes_cancel_pending(&t);
        }
    }
    // The editor mode shown in the status bar follows the focused panel
    if update_active_panel_highlight(app) != FALSE {
        app_emit(app, APP_EVENT_STATUS_CHANGED);
    }
}

pub fn wire_focus_tracking(app: App) {
    let Some(window) = app.window.get() else { return };
    window.connect_notify_local(Some("focus-widget"), move |_, _| on_window_notify_focus_widget(app));
    update_active_panel_highlight(app);
}

/// The tagbar list on screen in page (editor tab, notebook tab or preview)
fn page_tagbar(app: App, page: &gtk4::Widget) -> Option<gtk4::Widget> {
    let list = match focus_route::page_tab(app, page) {
        Some(tab) => editor_tagbar_list(&tab).map(|l| l.upcast()),
        None => ipynb_tab_tagbar_list(page).or_else(|| preview_tagbar_list(app).map(|l| l.upcast())),
    };
    list.filter(|l| l.is_mapped() && l.is_ancestor(page))
}

/// Panels in focus order: the explorer list, the page shown in each notebook
/// (in screen order: the preview notebook first, last when the editor panel
/// is left of it) followed by its tagbar when shown, the terminal
/// panes. Pages get the focus with focus_page() (editor view,
/// preview text, list of a list page).
pub fn focus_adjacent_panel(step: c_int, app: App) {
    let shown = |w: Option<gtk4::Widget>| w.is_none_or(|w| w.get_visible()); // or not there
    let mut panels: Vec<gtk4::Widget> = Vec::new();
    let mut pages: Vec<gtk4::Widget> = Vec::new(); // the panels that are notebook pages

    if shown(app.left_vbox.get()) {
        panels.extend(app.tree_view.get());
    }
    let mut nbs: Vec<gtk4::Notebook> = Vec::new();
    if app.editor_box.get().is_some_and(|b| b.get_visible()) {
        nbs.extend(panel_notebooks(app));
    }
    if shown(app.viewer_box.get()) {
        if let Some(nb) = app.notebook.get().and_downcast::<gtk4::Notebook>() {
            let at = if editor_swap_active(app) != FALSE { nbs.len() } else { 0 };
            nbs.insert(at, nb);
        }
    }
    for nb in &nbs {
        if let Some(page) = nb.current_page().and_then(|p| nb.nth_page(Some(p))) {
            let tagbar = page_tagbar(app, &page);
            pages.push(page.clone());
            panels.push(page);
            panels.extend(tagbar);
        }
    }
    #[cfg(have_vte)]
    if app.term_scroll.get().is_some_and(|w| w.get_visible()) {
        panels.extend(crate::terminal::terminal::visible_panes(app).into_iter().map(|p| p.upcast()));
    }
    let count = panels.len() as c_int;
    if count == 0 {
        return;
    }

    // Which panel owns the focus? The tagbar inside a page first; a focused
    // tab bar counts as its page
    let info = focus_route::get(app);
    let panel_of = |mut w: Option<gtk4::Widget>| {
        while let Some(widget) = w {
            if let Some(i) = panels.iter().position(|p| *p == widget) {
                return Some(i as c_int);
            }
            w = widget.parent();
        }
        None
    };
    // (unknown focus: count as first panel)
    let current = panel_of(info.focus).or_else(|| panel_of(info.page)).unwrap_or(0);

    let target = &panels[((current + step + count) % count) as usize];
    if pages.contains(target) {
        focus_route::focus_page(app, target);
    } else {
        target.grab_focus();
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
    let info = focus_route::get(app);
    let focused = info.tab.filter(|_| info.area == FOCUS_AREA_EDITOR);
    if focused.is_none() {
        if launcher_tab_close_shown(app) != FALSE
            || canvas_view_close_shown(app) != FALSE
            || video_tab_close_shown(app) != FALSE
            || ipynb_tab_close_shown(app) != FALSE
            || diff_tab_close_shown(app) != FALSE
            || help_guide_close_shown(app)
            || sysmon_tab_close_shown(app) != FALSE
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
    let t = focused.or_else(|| editor_current_tab(app));
    if let Some(t) = t.filter(|t| t.container.get().is_some_and(|c| c.is_mapped())) {
        editor_close_tab(app, &t);
    }
}

/// The keyboard focus is in a terminal (its pane or a tab of the editor area)
fn focus_in_terminal(app: App) -> bool {
    #[cfg(have_vte)]
    {
        // No VteTerminal type registered: no terminal was made
        let vte = gtk4::glib::Type::from_name("VteTerminal");
        let focus = window_focus(app);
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
        if !editor_confirm_discard_workspace(app, i) {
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
    if ui_confirm_quit(app) != FALSE {
        if let Some(main_loop) = app.main_loop.get().filter(|l| l.is_running()) {
            main_loop.quit();
        }
    }
}

fn is_key(keyval: c_uint, keys: &[c_uint]) -> bool {
    keys.contains(&keyval)
}

/// A key pressed in the window, before its widgets; TRUE when taken
pub fn on_window_key_press(app: App, keyval: c_uint, state: gdk::GdkModifierType) -> gffi::gboolean {
    use gdk::*;
    // A dialog is open: its keys only (window shortcuts would act behind it)
    if app.window.get().is_some_and(|w| dialog::is_open(&w)) {
        return FALSE;
    }

    // Ctrl+Q: quit
    if state & CONTROL != 0 && is_key(keyval, &[GDK_KEY_q as c_uint, GDK_KEY_Q as c_uint]) {
        ui_quit(app);
        return TRUE;
    }

    // Keys the focused editor tab needs (Org-mode C-c prefixes, Alt+arrows)
    if editor_modes_claims_key(app, keyval, state) != FALSE {
        return FALSE;
    }

    // Ctrl+= / Ctrl+- / Ctrl+0 zoom the focused Canvas page
    if canvas_view_claims_key(app, keyval, state) != FALSE {
        return FALSE;
    }

    // Where the focus is decides what the keys below do
    let mut info = focus_route::get(app);

    // The focus in an editor tab (or on its tab) of a mode with its own keys
    let cur_mode = info.tab.take().filter(|_| info.area == FOCUS_AREA_EDITOR).map(|t| t.mode.get());
    let is_modal_tab = matches!(cur_mode, Some(EDITOR_MODE_EMACS | EDITOR_MODE_ORGMODE | EDITOR_MODE_VIM));

    // Emacs and Org-mode tabs keep C-r (search backward), C-S-f / C-S-b
    // (select forward / backward) and M-l (downcase word)
    let is_emacs_tab = matches!(cur_mode, Some(EDITOR_MODE_EMACS | EDITOR_MODE_ORGMODE));

    // Vim Ctrl+W window commands (c, w, W, h, l...) in a page whose focused
    // widget has no navigation keys of its own (a text view such as the
    // Build output or the Debug console, a field, a button, an empty list):
    // taken here, so that Ctrl+W waits for its second key instead of
    // closing the tab at once, and that key never reaches the widget
    if info.area == FOCUS_AREA_PAGE && !info.nav_keys && app_nav_style(app) == NAV_STYLE_VIM {
        let ctrl_w =
            state & (CONTROL | ALT | SHIFT) == CONTROL && is_key(keyval, &[GDK_KEY_w as c_uint, GDK_KEY_W as c_uint]);
        if ctrl_w || app.nav_prefix.get() == NAV_PREFIX_CTRL_W {
            let mut next = NAV_PREFIX_NONE;
            let action = nav_keys_lookup(NAV_STYLE_VIM, app.nav_prefix.get(), keyval, state, Some(&mut next));
            app.nav_prefix.set(next);
            match action {
                NAV_PANEL_NEXT | NAV_PANEL_PREV | NAV_TAB_CLOSE | NAV_TAB_NEXT | NAV_TAB_PREV => {
                    focus_route::panel_action(app, info.focus.as_ref(), action)
                }
                _ => {}
            }
            return TRUE;
        }
    }

    // F1: the user guide (Help tab), from anywhere
    if keyval == GDK_KEY_F1 as c_uint && state & (CONTROL | ALT | SHIFT) == 0 {
        help_guide_show(app, None);
        return TRUE;
    }

    // F7: run the project's task again, Shift+F7: choose one, Ctrl+F7:
    // stop it; F8 / Shift+F8: next / previous message of the Build tab (an
    // editor tab steps through its diagnostics when the tab is closed).
    // Terminals keep their function keys.
    if is_key(keyval, &[GDK_KEY_F7 as c_uint, GDK_KEY_F8 as c_uint]) && state & ALT == 0 && !focus_in_terminal(app) {
        let ctrl = state & CONTROL != 0;
        let shift = state & SHIFT != 0;
        if keyval == GDK_KEY_F7 as c_uint {
            if ctrl && !shift {
                if task_run_stop(app) == FALSE {
                    notice(app, Some(tr("No task is running").to_bytes()), false);
                }
            } else if shift && !ctrl {
                task_run_choose(app);
            } else if !ctrl {
                task_run_again(app);
            }
            return TRUE;
        }
        if !ctrl && task_page_step(app, (!shift) as gffi::gboolean) != FALSE {
            return TRUE;
        }
    }

    // Ctrl+PgDn / Ctrl+PgUp in a terminal: its pane's next / previous tab
    #[cfg(have_vte)]
    if state & (CONTROL | SHIFT | ALT) == CONTROL
        && is_key(keyval, &[GDK_KEY_Page_Down as c_uint, GDK_KEY_Page_Up as c_uint])
        && crate::terminal::terminal::terminal_step_tab(app, if keyval == GDK_KEY_Page_Down as c_uint { 1 } else { -1 })
            != FALSE
    {
        return TRUE;
    }

    // Ctrl+Shift+F: search the files of the project, on the Notes page the
    // notes (Search tab); before the navigation keys: Vim's Ctrl+F pages
    // down whatever Shift
    if !is_emacs_tab
        && state & CONTROL != 0
        && state & SHIFT != 0
        && state & ALT == 0
        && is_key(keyval, &[GDK_KEY_f as c_uint, GDK_KEY_F as c_uint])
    {
        if app.sidebar_view.get() == SIDEBAR_VIEW_NOTES {
            project_search_show_notes(app, Some(&notes_root_dir()), notes_search_area(app));
        } else {
            project_search_show(app);
        }
        return TRUE;
    }

    // Quick open: Emacs C-x C-f in the explorer, the viewer and the list pages
    if info.nav_keys && nav_keys_lookup(app_nav_style(app), app.nav_prefix.get(), keyval, state, None) == NAV_QUICK_OPEN
    {
        app.nav_prefix.set(NAV_PREFIX_NONE);
        quick_open_show(app);
        return TRUE;
    }

    // Symbols of the project: Emacs M-g s in the explorer, the viewer and the list pages
    if info.nav_keys
        && nav_keys_lookup(app_nav_style(app), app.nav_prefix.get(), keyval, state, None) == NAV_WORKSPACE_SYMBOLS
    {
        app.nav_prefix.set(NAV_PREFIX_NONE);
        code_workspace_symbols_show(app, None, None);
        return TRUE;
    }

    // Navigation keys of the global mode go to the explorer, the viewer and
    // the list pages (Emacs C-s / C-r search there, Vim Ctrl+W starts a
    // window command)
    if info.nav_keys && nav_keys_lookup(app_nav_style(app), app.nav_prefix.get(), keyval, state, None) != NAV_NONE {
        return FALSE;
    }

    // Ctrl+= / Ctrl+- / Ctrl+0: interface and code fonts larger, smaller,
    // back to the theme's sizes (Ctrl+Shift+- is Notepad's forward)
    if state & CONTROL != 0 && state & ALT == 0 {
        let shift = state & SHIFT != 0;
        if is_key(keyval, &[GDK_KEY_equal as c_uint, GDK_KEY_plus as c_uint, GDK_KEY_KP_Add as c_uint]) {
            themes_zoom(app, 1);
            return TRUE;
        }
        if !shift && is_key(keyval, &[GDK_KEY_minus as c_uint, GDK_KEY_KP_Subtract as c_uint]) {
            themes_zoom(app, -1);
            return TRUE;
        }
        if !shift && is_key(keyval, &[GDK_KEY_0 as c_uint, GDK_KEY_KP_0 as c_uint]) {
            themes_zoom(app, 0);
            return TRUE;
        }
        // Ctrl+,: Preferences, on the last section shown
        if !shift && keyval == GDK_KEY_comma as c_uint {
            preferences_show(app, None);
            return TRUE;
        }
    }

    // Alt+Shift+Left / Alt+Shift+Right: previous / next layout in this workspace's history;
    // Alt+Left / Alt+Right: panel focus cycling (Ctrl+Alt+Arrows move editor tabs)
    if state & ALT != 0 && state & CONTROL == 0 && is_key(keyval, &[GDK_KEY_Left as c_uint, GDK_KEY_Right as c_uint]) {
        if state & SHIFT != 0 {
            if keyval == GDK_KEY_Left as c_uint {
                layout_history_back(app);
            } else {
                layout_history_forward(app);
            }
            return TRUE;
        }
        focus_adjacent_panel(if keyval == GDK_KEY_Right as c_uint { 1 } else { -1 }, app);
        return TRUE;
    }

    // Alt+1 .. Alt+8: switch virtual workspace; Alt++ / Alt+-: add/remove workspace
    // (not with Ctrl: Ctrl+Alt+- goes back in the code navigation history)
    if state & ALT != 0 && state & CONTROL == 0 {
        if keyval >= GDK_KEY_1 as c_uint && keyval <= GDK_KEY_8 as c_uint {
            let idx = (keyval - GDK_KEY_1 as c_uint) as c_int;
            if idx < app.num_workspaces.get() {
                workspace_switch(app, idx);
            }
            return TRUE;
        }
        if is_key(keyval, &[GDK_KEY_plus as c_uint, GDK_KEY_equal as c_uint, GDK_KEY_KP_Add as c_uint]) {
            workspace_add(app);
            return TRUE;
        }
        if is_key(keyval, &[GDK_KEY_minus as c_uint, GDK_KEY_KP_Subtract as c_uint]) {
            workspace_remove(app, app.current_ws.get());
            return TRUE;
        }
        // Alt+T: Preferences on Appearance (themes and fonts)
        if is_key(keyval, &[GDK_KEY_t as c_uint, GDK_KEY_T as c_uint]) && state & CONTROL == 0 {
            preferences_show(app, PREFERENCES_APPEARANCE.to_str().ok());
            return TRUE;
        }
        // Alt+R: recent folders and files
        if is_key(keyval, &[GDK_KEY_r as c_uint, GDK_KEY_R as c_uint]) {
            quick_open_show_recent(app);
            return TRUE;
        }
        // Alt+L: workspace layout switcher (Ctrl+Alt+L moves editor tabs;
        // Emacs tabs keep M-l)
        if !is_emacs_tab && is_key(keyval, &[GDK_KEY_l as c_uint, GDK_KEY_L as c_uint]) && state & CONTROL == 0 {
            layout_switcher_show(app);
            return TRUE;
        }
    }

    // Ctrl+Shift+L: stack the panels or restore side-by-side layout.
    // Shift makes the keyval uppercase, so accept both l and L.
    if state & CONTROL != 0 && state & SHIFT != 0 && is_key(keyval, &[GDK_KEY_l as c_uint, GDK_KEY_L as c_uint]) {
        layout_toggle(app);
        return TRUE;
    }

    // Ctrl+Shift+B: a new browser tab (Emacs tabs keep it: C-S-b selects
    // backward)
    if !is_emacs_tab
        && state & CONTROL != 0
        && state & SHIFT != 0
        && state & ALT == 0
        && is_key(keyval, &[GDK_KEY_b as c_uint, GDK_KEY_B as c_uint])
    {
        browser_open(app, None);
        return TRUE;
    }

    // The debugger's keys in the Debug and Build tabs (editor tabs take them
    // themselves)
    let focused = window_focus(app);
    let in_build = app.build_page.get().is_some_and(|b| focused.is_some_and(|f| f.is_ancestor(&b)));
    if (debug_tab_has_focus(app) || in_build) && debug_handle_key(app, editor_current_tab(app).as_ref(), keyval, state)
    {
        return TRUE;
    }

    // Ctrl+Shift+P: the command palette (a terminal keeps it)
    if state & CONTROL != 0
        && state & SHIFT != 0
        && state & ALT == 0
        && is_key(keyval, &[GDK_KEY_p as c_uint, GDK_KEY_P as c_uint])
        && !focus_in_terminal(app)
    {
        command_palette_show(app);
        return TRUE;
    }

    // Ctrl+P: quick open (Vim and Emacs tabs keep Ctrl+P; Emacs C-p in the
    // explorer is a navigation key, handled above)
    // A terminal keeps Ctrl+P (the shell's previous command)
    if !is_modal_tab
        && state & CONTROL != 0
        && state & (SHIFT | ALT) == 0
        && is_key(keyval, &[GDK_KEY_p as c_uint, GDK_KEY_P as c_uint])
        && !focus_in_terminal(app)
    {
        quick_open_show(app);
        return TRUE;
    }

    // Ctrl+Alt+O: symbols of the project of the explorer's folder (editor
    // tabs have their own key, for the project of their file; a terminal
    // keeps it)
    if info.area != FOCUS_AREA_EDITOR
        && state & CONTROL != 0
        && state & ALT != 0
        && state & SHIFT == 0
        && is_key(keyval, &[GDK_KEY_o as c_uint, GDK_KEY_O as c_uint])
        && !focus_in_terminal(app)
    {
        code_workspace_symbols_show(app, None, None);
        return TRUE;
    }

    if !is_modal_tab {
        // Ctrl+S: save current editor tab; Ctrl+W: close current editor tab
        // A terminal keeps Ctrl+S (the shell's forward history search)
        if state & CONTROL != 0
            && state & SHIFT == 0
            && is_key(keyval, &[GDK_KEY_s as c_uint, GDK_KEY_S as c_uint])
            && !focus_in_terminal(app)
        {
            if ipynb_tab_save_focused(app) != FALSE {
                return TRUE;
            }
            return editor_save_soon(app, true, |_, _| ()) as gffi::gboolean;
        }
        // A terminal keeps Ctrl+W (the shell erases the word before)
        if state & CONTROL != 0
            && is_key(keyval, &[GDK_KEY_w as c_uint, GDK_KEY_W as c_uint])
            && !focus_in_terminal(app)
        {
            close_shown_tab(app);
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
        if dir >= 0 && !focus_in_terminal(app) {
            let info = focus_route::get(app);
            if info.tab.is_none() && info.page.is_some_and(|p| move_page_direction(app, &p, dir)) {
                return TRUE;
            }
        }
        if right {
            editor_move_tab_direction(app, None, EDITOR_MOVE_RIGHT);
            return TRUE;
        }
        if left {
            editor_move_tab_direction(app, None, EDITOR_MOVE_LEFT);
            return TRUE;
        }
        if down {
            editor_move_tab_direction(app, None, EDITOR_MOVE_DOWN);
            return TRUE;
        }
        if up {
            editor_move_tab_direction(app, None, EDITOR_MOVE_UP);
            return TRUE;
        }
        // Ctrl+Alt+N: line numbers of the current editor tab
        if is_key(keyval, &[GDK_KEY_n as c_uint, GDK_KEY_N as c_uint]) {
            editor_toggle_line_numbers(app, None);
            return TRUE;
        }
    }

    // Ctrl+Shift+R: toggle Remote (SSH) view
    if state & CONTROL != 0 && state & SHIFT != 0 && is_key(keyval, &[GDK_KEY_r as c_uint, GDK_KEY_R as c_uint]) {
        toggle_remote_view(app);
        return TRUE;
    }

    // Ctrl+R or F2: rename current note / notebook if notes view is active
    if (!is_emacs_tab
        && state & CONTROL != 0
        && state & SHIFT == 0
        && is_key(keyval, &[GDK_KEY_r as c_uint, GDK_KEY_R as c_uint]))
        || (keyval == GDK_KEY_F2 as c_uint && state & SHIFT == 0 && state & CONTROL == 0)
    {
        if app.sidebar_view.get() == SIDEBAR_VIEW_NOTES {
            notes_edit_selected(app);
            return TRUE;
        }
    }

    // Ctrl+T: new terminal tab; Ctrl+Shift+T: new terminal pane below the
    // focused one
    if state & CONTROL == 0 || !is_key(keyval, &[GDK_KEY_t as c_uint, GDK_KEY_T as c_uint]) {
        return FALSE;
    }

    terminal_open(app, keyval == GDK_KEY_T as c_uint /* new row below? */, None);
    TRUE
}

/// Restore saved split proportion once new paned is laid out
///
pub fn layout_position_idle(app: App) -> gffi::gboolean {
    app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    FALSE
}

/// The viewer side of the terminal split shrinks below its minimum size only
/// beside the terminal. Stacked over it, GtkPaned would otherwise give it,
/// when the window measures its width for its minimum height, less height
/// than its pages need (GTK warns), as it counts a side that may shrink as 0.
fn sync_viewer_shrink(right_paned: &gtk4::Paned) {
    right_paned.set_shrink_start_child(right_paned.orientation() == gtk4::Orientation::Horizontal);
}

/// The pane pair of the viewer and the terminal, once built
fn right_paned(app: App) -> Option<gtk4::Paned> {
    app.right_paned.get().and_downcast()
}

/// Assemble viewer and terminal into a pane pair with given orientation
pub fn layout_build(app: App, orientation: gtk4::Orientation) {
    if let Some(paned) = right_paned(app) {
        paned.set_orientation(orientation);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
        return;
    }

    let paned = gtk4::Paned::new(orientation);
    paned.set_hexpand(true);
    paned.set_vexpand(true);
    let center_child = app.editor_paned.get().or_else(|| app.viewer_box.get());
    paned.set_start_child(center_child.as_ref());
    paned.set_resize_start_child(false);
    sync_viewer_shrink(&paned);
    paned.connect_orientation_notify(sync_viewer_shrink);
    let term_scroll = app.term_scroll.get();
    paned.set_end_child(term_scroll.as_ref());
    paned.set_resize_end_child(true);
    paned.set_shrink_end_child(true);

    // Min sizes valid for both orientations
    if let Some(term_scroll) = &term_scroll {
        term_scroll.set_size_request(120, 80);
    }

    app.right_paned.set(Some(paned.upcast_ref())); // held by main_paned below

    wire_paned_controllers(&paned, app);

    if let Some(main_paned) = app.main_paned.get().and_downcast::<gtk4::Paned>() {
        main_paned.set_end_child(Some(&paned));
        main_paned.set_resize_end_child(true);
        main_paned.set_shrink_end_child(true);
    }

    // Restore saved split proportions
    app_emit(app, APP_EVENT_LAYOUT_REBUILT);
}

/// Ctrl+Shift+L: stack terminal pane under viewer or place it beside it
pub fn layout_toggle(app: App) {
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    let next_orient = if right_paned(app).is_some_and(|p| p.orientation() == gtk4::Orientation::Horizontal) {
        gtk4::Orientation::Vertical
    } else {
        gtk4::Orientation::Horizontal
    };
    if app.current_ws.get() >= 0 && app.current_ws.get() < app.num_workspaces.get() {
        app.workspaces[app.current_ws.get() as usize].right_orient.set(next_orient.into_glib());
    }
    layout_build(app, next_orient);
    workspace_minimap_redraw(app);
}
