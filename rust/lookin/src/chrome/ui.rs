//! The window's keys, the panel focus cycle, quitting and the
//! preview/terminal pane pair (chrome/ui.rs).

#![forbid(unsafe_code)]

use crate::canvas::canvas_view::{canvas_view_claims_key, canvas_view_close_shown, canvas_view_confirm_close};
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
use crate::core::app_events::AppEvent;
use crate::core::app_events::{app_emit, notice};
use crate::core::app_types::App;
use crate::core::nav_keys::NavAction;
use crate::core::nav_keys::NavPrefix;
use crate::core::nav_keys::NavStyle;
use crate::core::view_modes::EditorMode;
use crate::core::view_modes::SidebarView;
use crate::debug::debug_session::debug_handle_key;
use crate::debug::debug_tab::{debug_tab_close_shown, debug_tab_has_focus};
use crate::diskuse::disk_usage_tab::disk_usage_tab_close_shown;
use crate::editor::editor::{
    editor_close_tab, editor_confirm_discard_workspace, editor_current_tab, editor_toggle_line_numbers,
};
use crate::editor::editor_defs::EditorMoveDirection;
use crate::editor::editor_modes::editor_modes_claims_key;
use crate::editor::editor_notebooks::{editor_move_tab_direction, move_page_direction, panel_notebooks};
use crate::editor::editor_save::editor_save_soon;
use crate::editor::editor_swap::editor_swap_active;
use crate::explorer::file_list_nav::toggle_remote_view;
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
use crate::widgets::focus_route::FocusArea;
use crate::widgets::focus_route::{self};
use crate::widgets::panels::{app_nav_style, update_active_panel_highlight, wire_paned_controllers};
use crate::workspace::layout_history::{layout_history_back, layout_history_forward};
use crate::workspace::layout_switcher::layout_switcher_show;
use crate::workspace::session::session_save_now;
use crate::workspace::workspace::{workspace_add, workspace_minimap_redraw, workspace_remove, workspace_switch};
use gtk4::gdk::{Key, ModifierType};
use gtk4::prelude::*;

use crate::chrome::preferences::PREFERENCES_APPEARANCE;

const CONTROL: ModifierType = ModifierType::CONTROL_MASK;
const ALT: ModifierType = ModifierType::ALT_MASK;
const SHIFT: ModifierType = ModifierType::SHIFT_MASK;

/// The focused widget of the window
fn window_focus(app: App) -> Option<gtk4::Widget> {
    app.frame.window.get().and_then(|w| GtkWindowExt::focus(&w))
}

fn on_window_notify_focus_widget(app: App) {
    // A key sequence started elsewhere does not carry over (g, C-x, Ctrl+W)
    focus_route::focus_changed(app);
    let focus = window_focus(app);
    let open = app.editors.tabs.borrow().clone(); // no borrow held in the loop
    for t in open {
        if t.container.get().is_some_and(|c| !focus.as_ref().is_some_and(|f| f.is_ancestor(&c))) {
            t.cancel_pending_keys();
        }
    }
    // The editor mode shown in the status bar follows the focused panel
    if update_active_panel_highlight(app) {
        app_emit(app, AppEvent::StatusChanged);
    }
}

pub fn wire_focus_tracking(app: App) {
    let Some(window) = app.frame.window.get() else { return };
    window.connect_notify_local(Some("focus-widget"), move |_, _| on_window_notify_focus_widget(app));
    update_active_panel_highlight(app);
}

/// The tagbar list on screen in page (editor tab, notebook tab or preview)
fn page_tagbar(app: App, page: &gtk4::Widget) -> Option<gtk4::Widget> {
    let list = match focus_route::page_tab(app, page) {
        Some(tab) => tab.tagbar_list().map(|l| l.upcast()),
        None => ipynb_tab_tagbar_list(page).or_else(|| preview_tagbar_list(app).map(|l| l.upcast())),
    };
    list.filter(|l| l.is_mapped() && l.is_ancestor(page))
}

/// Panels in focus order: the explorer list, the page shown in each notebook
/// (in screen order: the preview notebook first, last when the editor panel
/// is left of it) followed by its tagbar when shown, the terminal
/// panes. Pages get the focus with focus_page() (editor view,
/// preview text, list of a list page).
pub fn focus_adjacent_panel(step: i32, app: App) {
    let shown = |w: Option<gtk4::Widget>| w.is_none_or(|w| w.get_visible()); // or not there
    let mut panels: Vec<gtk4::Widget> = Vec::new();
    let mut pages: Vec<gtk4::Widget> = Vec::new(); // the panels that are notebook pages

    if shown(app.explorer.panel.get()) {
        panels.extend(app.explorer.tree_view.get());
    }
    let mut nbs: Vec<gtk4::Notebook> = Vec::new();
    if app.editors.panel.get().is_some_and(|b| b.get_visible()) {
        nbs.extend(panel_notebooks(app));
    }
    if shown(app.preview.panel.get()) {
        if let Some(nb) = app.frame.notebook.get() {
            let at = if editor_swap_active(app) { nbs.len() } else { 0 };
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
    if app.frame.terminal.get().is_some_and(|w| w.get_visible()) {
        panels.extend(crate::terminal::terminal::visible_panes(app).into_iter().map(|p| p.upcast()));
    }
    let count = panels.len() as i32;
    if count == 0 {
        return;
    }

    // Which panel owns the focus? The tagbar inside a page first; a focused
    // tab bar counts as its page
    let info = focus_route::get(app);
    let panel_of = |mut w: Option<gtk4::Widget>| {
        while let Some(widget) = w {
            if let Some(i) = panels.iter().position(|p| *p == widget) {
                return Some(i as i32);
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

/// AppEvent::FocusNextPanel subscriber
pub fn focus_next_panel(app: App) {
    focus_adjacent_panel(1, app);
}

/// AppEvent::FocusPrevPanel subscriber
pub fn focus_prev_panel(app: App) {
    focus_adjacent_panel(-1, app);
}

/// Close the focused editor tab, else the current one if it is on screen
/// (never a tab hidden behind Git or References)
pub fn close_shown_tab(app: App) {
    let info = focus_route::get(app);
    let focused = info.tab.filter(|_| info.area == FocusArea::Editor);
    if focused.is_none() {
        if launcher_tab_close_shown(app)
            || canvas_view_close_shown(app)
            || video_tab_close_shown(app)
            || ipynb_tab_close_shown(app)
            || diff_tab_close_shown(app)
            || help_guide_close_shown(app)
            || sysmon_tab_close_shown(app)
            || diagnostics_tab_close_shown(app)
            || welcome_tab_close_shown(app)
            || disk_usage_tab_close_shown(app)
            || deep_search_tab_close_shown(app)
            || browser_close_shown(app)
            || games_tab_close_shown(&app.frame.notebook)
        {
            return;
        }
        if code_problems_close_shown(app)
            || code_refs_close_shown(app)
            || task_page_close_shown(app)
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
/// workspace, then save canvases and the session. false when the user cancels.
pub fn ui_confirm_quit(app: App) -> bool {
    for i in 0..app.workspaces.count.get() as usize {
        if !editor_confirm_discard_workspace(app, i) {
            return false;
        }
    }
    if !ipynb_tab_confirm_quit(&app.pages.ipynb) {
        return false;
    }
    if !canvas_view_confirm_close(app) {
        return false;
    }
    ipynb_tab_save_all(app);
    session_save_now(app);
    true
}

/// Ctrl+Q: ui_confirm_quit(), then leave the main loop (AppEvent::Quit subscriber)
pub fn ui_quit(app: App) {
    if ui_confirm_quit(app) {
        if let Some(main_loop) = app.frame.main_loop.get().filter(|l| l.is_running()) {
            main_loop.quit();
        }
    }
}

fn is_key(keyval: Key, keys: &[Key]) -> bool {
    keys.contains(&keyval)
}

/// Vim's Ctrl+W commands in a page without navigation keys
fn vim_window_key(app: App, keyval: Key, state: ModifierType, info: &focus_route::Focus) -> bool {
    // Vim Ctrl+W window commands (c, w, W, h, l...) in a page whose focused
    // widget has no navigation keys of its own (a text view such as the
    // Build output or the Debug console, a field, a button, an empty list):
    // taken here, so that Ctrl+W waits for its second key instead of
    // closing the tab at once, and that key never reaches the widget
    if info.area == FocusArea::Page && !info.nav_keys && app_nav_style(app) == NavStyle::Vim {
        let ctrl_w = state & (CONTROL | ALT | SHIFT) == CONTROL && is_key(keyval, &[Key::w, Key::W]);
        if ctrl_w || app.nav.prefix.get() == NavPrefix::CtrlW {
            let mut next = NavPrefix::None;
            let action = NavStyle::Vim.lookup(app.nav.prefix.get(), keyval, state, Some(&mut next));
            app.nav.prefix.set(next);
            match action {
                NavAction::PanelNext
                | NavAction::PanelPrev
                | NavAction::TabClose
                | NavAction::TabNext
                | NavAction::TabPrev => focus_route::panel_action(app, info.focus.as_ref(), action),
                _ => {}
            }
            return true;
        }
    }
    false
}

/// The keys of the tasks and of the messages of the Build tab
fn task_key(app: App, keyval: Key, state: ModifierType) -> bool {
    // F7: run the project's task again, Shift+F7: choose one, Ctrl+F7:
    // stop it; F8 / Shift+F8: next / previous message of the Build tab (an
    // editor tab steps through its diagnostics when the tab is closed).
    // Terminals keep their function keys.
    if is_key(keyval, &[Key::F7, Key::F8]) && !state.contains(ALT) && !focus_in_terminal(app) {
        let ctrl = state.contains(CONTROL);
        let shift = state.contains(SHIFT);
        if keyval == Key::F7 {
            if ctrl && !shift {
                if !task_run_stop(app) {
                    notice(app, Some(tr("No task is running").as_bytes()), false);
                }
            } else if shift && !ctrl {
                task_run_choose(app);
            } else if !ctrl {
                task_run_again(app);
            }
            return true;
        }
        if !ctrl && task_page_step(app, !shift) {
            return true;
        }
    }
    false
}

/// The size of the fonts and the Preferences
fn zoom_key(app: App, keyval: Key, state: ModifierType) -> bool {
    // Ctrl+= / Ctrl+- / Ctrl+0: interface and code fonts larger, smaller,
    // back to the theme's sizes (Ctrl+Shift+- is Notepad's forward)
    if state.contains(CONTROL) && !state.contains(ALT) {
        let shift = state.contains(SHIFT);
        if is_key(keyval, &[Key::equal, Key::plus, Key::KP_Add]) {
            themes_zoom(app, 1);
            return true;
        }
        if !shift && is_key(keyval, &[Key::minus, Key::KP_Subtract]) {
            themes_zoom(app, -1);
            return true;
        }
        if !shift && is_key(keyval, &[Key::_0, Key::KP_0]) {
            themes_zoom(app, 0);
            return true;
        }
        // Ctrl+,: Preferences, on the last section shown
        if !shift && keyval == Key::comma {
            preferences_show(app, None);
            return true;
        }
    }
    false
}

/// The Alt keys: panels, workspaces, layouts, recent files
fn alt_key(app: App, keyval: Key, state: ModifierType, is_emacs_tab: bool) -> bool {
    // Alt+Shift+Left / Alt+Shift+Right: previous / next layout in this workspace's history;
    // Alt+Left / Alt+Right: panel focus cycling (Ctrl+Alt+Arrows move editor tabs)
    if state.contains(ALT) && !state.contains(CONTROL) && is_key(keyval, &[Key::Left, Key::Right]) {
        if state.contains(SHIFT) {
            if keyval == Key::Left {
                layout_history_back(app);
            } else {
                layout_history_forward(app);
            }
            return true;
        }
        focus_adjacent_panel(if keyval == Key::Right { 1 } else { -1 }, app);
        return true;
    }

    // Alt+1 .. Alt+8: switch virtual workspace; Alt++ / Alt+-: add/remove workspace
    // (not with Ctrl: Ctrl+Alt+- goes back in the code navigation history)
    if state.contains(ALT) && !state.contains(CONTROL) {
        if let Some(digit) = crate::gdk::ascii(keyval).filter(|c| (b'1'..=b'8').contains(c)) {
            let idx = i32::from(digit - b'1');
            if idx < app.workspaces.count.get() {
                workspace_switch(app, idx);
            }
            return true;
        }
        if is_key(keyval, &[Key::plus, Key::equal, Key::KP_Add]) {
            workspace_add(app);
            return true;
        }
        if is_key(keyval, &[Key::minus, Key::KP_Subtract]) {
            workspace_remove(app, app.workspaces.current.get());
            return true;
        }
        // Alt+T: Preferences on Appearance (themes and fonts)
        if is_key(keyval, &[Key::t, Key::T]) && !state.contains(CONTROL) {
            preferences_show(app, Some(PREFERENCES_APPEARANCE));
            return true;
        }
        // Alt+R: recent folders and files
        if is_key(keyval, &[Key::r, Key::R]) {
            quick_open_show_recent(app);
            return true;
        }
        // Alt+L: workspace layout switcher (Ctrl+Alt+L moves editor tabs;
        // Emacs tabs keep M-l)
        if !is_emacs_tab && is_key(keyval, &[Key::l, Key::L]) && !state.contains(CONTROL) {
            layout_switcher_show(app);
            return true;
        }
    }
    false
}

/// The keys of the debugger, the command palette, the quick open and the symbols
fn open_key(app: App, keyval: Key, state: ModifierType, area: FocusArea, is_modal_tab: bool) -> bool {
    // The debugger's keys in the Debug and Build tabs (editor tabs take them
    // themselves)
    let focused = window_focus(app);
    let in_build = app.pages.build.get().is_some_and(|b| focused.is_some_and(|f| f.is_ancestor(&b)));
    if (debug_tab_has_focus(app) || in_build) && debug_handle_key(app, editor_current_tab(app).as_ref(), keyval, state)
    {
        return true;
    }

    // Ctrl+Shift+P: the command palette (a terminal keeps it)
    if state.contains(CONTROL)
        && state.contains(SHIFT)
        && !state.contains(ALT)
        && is_key(keyval, &[Key::p, Key::P])
        && !focus_in_terminal(app)
    {
        command_palette_show(app);
        return true;
    }

    // Ctrl+P: quick open (Vim and Emacs tabs keep Ctrl+P; Emacs C-p in the
    // explorer is a navigation key, handled above)
    // A terminal keeps Ctrl+P (the shell's previous command)
    if !is_modal_tab
        && state.contains(CONTROL)
        && !state.intersects(SHIFT | ALT)
        && is_key(keyval, &[Key::p, Key::P])
        && !focus_in_terminal(app)
    {
        quick_open_show(app);
        return true;
    }

    // Ctrl+Alt+O: symbols of the project of the explorer's folder (editor
    // tabs have their own key, for the project of their file; a terminal
    // keeps it)
    if area != FocusArea::Editor
        && state.contains(CONTROL)
        && state.contains(ALT)
        && !state.contains(SHIFT)
        && is_key(keyval, &[Key::o, Key::O])
        && !focus_in_terminal(app)
    {
        code_workspace_symbols_show(app, None, None);
        return true;
    }
    false
}

/// The Ctrl+Alt keys: the tab moved, its line numbers
fn move_tab_key(app: App, keyval: Key, state: ModifierType) -> bool {
    // Ctrl+Alt+Arrow / Ctrl+Alt+HJKL: move the editor tab, or the Canvas tab
    // with the focus
    if state.contains(CONTROL) && state.contains(ALT) {
        let right = is_key(keyval, &[Key::Right, Key::l, Key::L]);
        let left = is_key(keyval, &[Key::Left, Key::h, Key::H]);
        let down = is_key(keyval, &[Key::Down, Key::j, Key::J]);
        let up = is_key(keyval, &[Key::Up, Key::k, Key::K]);
        let dir = if right {
            Some(EditorMoveDirection::Right)
        } else if left {
            Some(EditorMoveDirection::Left)
        } else if down {
            Some(EditorMoveDirection::Down)
        } else if up {
            Some(EditorMoveDirection::Up)
        } else {
            None
        };
        if let Some(dir) = dir.filter(|_| !focus_in_terminal(app)) {
            let info = focus_route::get(app);
            if info.tab.is_none() && info.page.is_some_and(|p| move_page_direction(app, &p, dir)) {
                return true;
            }
        }
        if right {
            editor_move_tab_direction(app, None, EditorMoveDirection::Right);
            return true;
        }
        if left {
            editor_move_tab_direction(app, None, EditorMoveDirection::Left);
            return true;
        }
        if down {
            editor_move_tab_direction(app, None, EditorMoveDirection::Down);
            return true;
        }
        if up {
            editor_move_tab_direction(app, None, EditorMoveDirection::Up);
            return true;
        }
        // Ctrl+Alt+N: line numbers of the current editor tab
        if is_key(keyval, &[Key::n, Key::N]) {
            editor_toggle_line_numbers(app, None);
            return true;
        }
    }
    false
}

/// The searches of the project: its files, a file to open, its symbols
fn search_key(app: App, keyval: Key, state: ModifierType, info: &focus_route::Focus, is_emacs_tab: bool) -> bool {
    // Ctrl+Shift+F: search the files of the project, on the Notes page the
    // notes (Search tab); before the navigation keys: Vim's Ctrl+F pages
    // down whatever Shift
    if !is_emacs_tab
        && state.contains(CONTROL)
        && state.contains(SHIFT)
        && !state.contains(ALT)
        && is_key(keyval, &[Key::f, Key::F])
    {
        if app.explorer.view.get() == SidebarView::Notes {
            project_search_show_notes(app, Some(&notes_root_dir()), notes_search_area(app));
        } else {
            project_search_show(app);
        }
        return true;
    }

    // Quick open: Emacs C-x C-f in the explorer, the viewer and the list pages
    if info.nav_keys && app_nav_style(app).lookup(app.nav.prefix.get(), keyval, state, None) == NavAction::QuickOpen {
        app.nav.prefix.set(NavPrefix::None);
        quick_open_show(app);
        return true;
    }

    // Symbols of the project: Emacs M-g s in the explorer, the viewer and the list pages
    if info.nav_keys
        && app_nav_style(app).lookup(app.nav.prefix.get(), keyval, state, None) == NavAction::WorkspaceSymbols
    {
        app.nav.prefix.set(NavPrefix::None);
        code_workspace_symbols_show(app, None, None);
        return true;
    }
    false
}

/// A key pressed in the window, before its widgets; true when taken
pub fn on_window_key_press(app: App, keyval: Key, state: ModifierType) -> bool {
    // A dialog is open: its keys only (window shortcuts would act behind it)
    if app.frame.window.get().is_some_and(|w| dialog::is_open(&w)) {
        return false;
    }

    // Ctrl+Q: quit
    if state.contains(CONTROL) && is_key(keyval, &[Key::q, Key::Q]) {
        ui_quit(app);
        return true;
    }

    // Keys the focused editor tab needs (Org-mode C-c prefixes, Alt+arrows)
    if editor_modes_claims_key(app, keyval, state) {
        return false;
    }

    // Ctrl+= / Ctrl+- / Ctrl+0 zoom the focused Canvas page
    if canvas_view_claims_key(app, keyval, state) {
        return false;
    }

    // Where the focus is decides what the keys below do
    let mut info = focus_route::get(app);

    // The focus in an editor tab (or on its tab) of a mode with its own keys
    let cur_mode = info.tab.take().filter(|_| info.area == FocusArea::Editor).map(|t| t.mode.get());
    let is_modal_tab = matches!(cur_mode, Some(EditorMode::Emacs | EditorMode::Orgmode | EditorMode::Vim));

    // Emacs and Org-mode tabs keep C-r (search backward), C-S-f / C-S-b
    // (select forward / backward) and M-l (downcase word)
    let is_emacs_tab = matches!(cur_mode, Some(EditorMode::Emacs | EditorMode::Orgmode));

    if vim_window_key(app, keyval, state, &info) {
        return true;
    }

    // F1: the user guide (Help tab), from anywhere
    if keyval == Key::F1 && !state.intersects(CONTROL | ALT | SHIFT) {
        help_guide_show(app, None);
        return true;
    }

    if task_key(app, keyval, state) {
        return true;
    }

    // Ctrl+PgDn / Ctrl+PgUp in a terminal: its pane's next / previous tab
    #[cfg(have_vte)]
    if state & (CONTROL | SHIFT | ALT) == CONTROL
        && is_key(keyval, &[Key::Page_Down, Key::Page_Up])
        && crate::terminal::terminal::terminal_step_tab(app, if keyval == Key::Page_Down { 1 } else { -1 })
    {
        return true;
    }

    if search_key(app, keyval, state, &info, is_emacs_tab) {
        return true;
    }

    // Navigation keys of the global mode go to the explorer, the viewer and
    // the list pages (Emacs C-s / C-r search there, Vim Ctrl+W starts a
    // window command)
    if info.nav_keys && app_nav_style(app).lookup(app.nav.prefix.get(), keyval, state, None) != NavAction::None {
        return false;
    }

    if zoom_key(app, keyval, state) {
        return true;
    }

    if alt_key(app, keyval, state, is_emacs_tab) {
        return true;
    }

    // Ctrl+Shift+L: stack the panels or restore side-by-side layout.
    // Shift makes the keyval uppercase, so accept both l and L.
    if state.contains(CONTROL) && state.contains(SHIFT) && is_key(keyval, &[Key::l, Key::L]) {
        layout_toggle(app);
        return true;
    }

    // Ctrl+Shift+B: a new browser tab (Emacs tabs keep it: C-S-b selects
    // backward)
    if !is_emacs_tab
        && state.contains(CONTROL)
        && state.contains(SHIFT)
        && !state.contains(ALT)
        && is_key(keyval, &[Key::b, Key::B])
    {
        browser_open(app, None);
        return true;
    }

    if open_key(app, keyval, state, info.area, is_modal_tab) {
        return true;
    }

    if !is_modal_tab {
        // Ctrl+S: save current editor tab; Ctrl+W: close current editor tab
        // A terminal keeps Ctrl+S (the shell's forward history search)
        if state.contains(CONTROL)
            && !state.contains(SHIFT)
            && is_key(keyval, &[Key::s, Key::S])
            && !focus_in_terminal(app)
        {
            if ipynb_tab_save_focused(app) {
                return true;
            }
            return editor_save_soon(app, true, |_, _| ());
        }
        // A terminal keeps Ctrl+W (the shell erases the word before)
        if state.contains(CONTROL) && is_key(keyval, &[Key::w, Key::W]) && !focus_in_terminal(app) {
            close_shown_tab(app);
            return true;
        }
    }

    if move_tab_key(app, keyval, state) {
        return true;
    }

    // Ctrl+Shift+R: toggle Remote (SSH) view
    if state.contains(CONTROL) && state.contains(SHIFT) && is_key(keyval, &[Key::r, Key::R]) {
        toggle_remote_view(app);
        return true;
    }

    // Ctrl+R or F2: rename current note / notebook if notes view is active
    if (!is_emacs_tab && state.contains(CONTROL) && !state.contains(SHIFT) && is_key(keyval, &[Key::r, Key::R]))
        || (keyval == Key::F2 && !state.contains(SHIFT) && !state.contains(CONTROL))
    {
        if app.explorer.view.get() == SidebarView::Notes {
            notes_edit_selected(app);
            return true;
        }
    }

    // Ctrl+T: new terminal tab; Ctrl+Shift+T: new terminal pane below the
    // focused one
    if !state.contains(CONTROL) || !is_key(keyval, &[Key::t, Key::T]) {
        return false;
    }

    terminal_open(app, keyval == Key::T /* new row below? */, None);
    true
}

/// Restore saved split proportion once new paned is laid out
///
pub fn layout_position_idle(app: App) -> bool {
    app_emit(app, AppEvent::LayoutRebuilt);
    false
}

/// The viewer side of the terminal split shrinks below its minimum size only
/// beside the terminal. Stacked over it, GtkPaned would otherwise give it,
/// when the window measures its width for its minimum height, less height
/// than its pages need (GTK warns), as it counts a side that may shrink as 0.
fn sync_viewer_shrink(right_paned: &gtk4::Paned) {
    right_paned.set_shrink_start_child(right_paned.orientation() == gtk4::Orientation::Horizontal);
}

/// Assemble viewer and terminal into a pane pair with given orientation
pub fn layout_build(app: App, orientation: gtk4::Orientation) {
    if let Some(paned) = app.frame.right_paned.get() {
        paned.set_orientation(orientation);
        app_emit(app, AppEvent::LayoutRebuilt);
        return;
    }

    let paned = gtk4::Paned::new(orientation);
    paned.set_hexpand(true);
    paned.set_vexpand(true);
    let center_child = app.editors.paned.widget().or_else(|| app.preview.panel.get());
    paned.set_start_child(center_child.as_ref());
    paned.set_resize_start_child(false);
    sync_viewer_shrink(&paned);
    paned.connect_orientation_notify(sync_viewer_shrink);
    let term_scroll = app.frame.terminal.get();
    paned.set_end_child(term_scroll.as_ref());
    paned.set_resize_end_child(true);
    paned.set_shrink_end_child(true);

    // Min sizes valid for both orientations
    if let Some(term_scroll) = &term_scroll {
        term_scroll.set_size_request(120, 80);
    }

    app.frame.right_paned.set(Some(&paned)); // held by main_paned below

    wire_paned_controllers(&paned, app);

    if let Some(main_paned) = app.frame.main_paned.get() {
        main_paned.set_end_child(Some(&paned));
        main_paned.set_resize_end_child(true);
        main_paned.set_shrink_end_child(true);
    }

    // Restore saved split proportions
    app_emit(app, AppEvent::LayoutRebuilt);
}

/// Ctrl+Shift+L: stack terminal pane under viewer or place it beside it
pub fn layout_toggle(app: App) {
    app_emit(app, AppEvent::LayoutChanged);
    let next_orient = if app.frame.right_paned.get().is_some_and(|p| p.orientation() == gtk4::Orientation::Horizontal) {
        gtk4::Orientation::Vertical
    } else {
        gtk4::Orientation::Horizontal
    };
    if app.workspaces.current.get() >= 0 && app.workspaces.current.get() < app.workspaces.count.get() {
        app.workspaces.layouts[app.workspaces.current.get() as usize].right_orient.set(next_orient);
    }
    layout_build(app, next_orient);
    workspace_minimap_redraw(app);
}
