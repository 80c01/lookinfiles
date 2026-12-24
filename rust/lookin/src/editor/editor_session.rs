//! The editor tabs of a workspace saved with the session and reopened at
//! the same place (editor/editor_session.rs): notebooks, splits and
//! their sizes, current pages, view last focused (text format:
//! tab_tree.rs). Browser tabs are kept too, by their address (an entry of
//! files with a scheme), reopened without WebKit history. Other pages that
//! name their file (editor_page_set_file(): Jupyter notebooks, videos) are
//! kept by that file.

#![forbid(unsafe_code)]

use std::rc::Rc;
use std::rc::Weak;
use crate::core::app_types::Tab;
use crate::preview::browser::{browser_available, browser_open_in, browser_page_uri};
use crate::canvas::canvas_view::{canvas_view_open_dir, canvas_view_page_dir_of};
use crate::editor::editor::{add_view, editor_open, editor_tab_of_path};
use crate::editor::editor_notebooks::{editor_remove_empty_notebooks, move_page, move_tab, new_notebook, notebook_in, page_file, panel_notebooks, split};
use crate::editor::editor_view::editor_view_watch_scroll;
#[cfg(have_vte)]
use crate::terminal::terminal::{terminal_add_tab_to, terminal_workspace_preview_tab_count};
use crate::core::app_types::{App, EditorTab};
use crate::gtk_glue::{paned_frac_data, set_paned_frac_data, widget_array};
use crate::widgets::pane_geometry::{PANE_ZONE_BOTTOM, PANE_ZONE_RIGHT};
use crate::workspace::tab_tree::{
    tab_tree_notebook_add, tab_tree_notebook_new, tab_tree_parse, tab_tree_split_new, tab_tree_to_string, TabTreeNode,
};
use gtk4::glib::translate::IntoGlib;
use gtk4::prelude::*;
use gtk4::{Notebook, Paned, Widget};
use std::cell::RefCell;
use std::ffi::{c_int, c_uint};

use crate::workspace::tab_tree::TAB_TREE_TERMINAL;

/// The notebook holding page, or None
fn notebook_of(page: &Widget) -> Option<Notebook> {
    page.parent()?.ancestor(Notebook::static_type())?.downcast().ok()
}

// --- Capture ---

/// An editor tab as the capture sees it
struct TabInfo {
    container: Option<Widget>,
    path: Option<Vec<u8>>,
    focused: bool,
}

struct Capture {
    files: RefCell<Vec<Vec<u8>>>, // those of the list, then those added
    tabs: Vec<TabInfo>,
}

/// The tabs of a list of the application, a snapshot
fn tabs_of(editors: &std::cell::RefCell<Vec<crate::core::app_types::Tab>>) -> Vec<Tab> {
    editors.borrow().clone()
}

/// A browser tab's entry in the list of files: its address (a scheme,
/// where a file is an absolute path)
fn is_web_entry(entry: &[u8]) -> bool {
    gtk4::glib::Uri::peek_scheme(&String::from_utf8_lossy(entry)).is_some()
}

/// Index of path (a file, the directory of a Canvas note, or the address
/// of a browser tab) in the list, added when new; -1 when it is not saved
/// (in-memory buffers)
fn file_index(c: &Capture, path: Option<&[u8]>) -> c_int {
    let Some(path) = path.filter(|p| crate::glib::path_from_bytes(p).is_absolute() || is_web_entry(p)) else {
        return -1;
    };
    let mut files = c.files.borrow_mut();
    if let Some(i) = files.iter().position(|f| f == path) {
        return i as c_int;
    }
    files.push(path.to_vec());
    files.len() as c_int - 1
}

fn add_path(c: &Capture, node: &mut TabTreeNode, path: Option<&[u8]>, current: bool, focused: bool) {
    let index = file_index(c, path);
    if index < 0 {
        return;
    }
    let pos = tab_tree_notebook_add(node, index as c_uint) as c_int;
    if current {
        node.current = pos;
    }
    if focused {
        node.focused = pos;
    }
}

fn add_tab(c: &Capture, node: &mut TabTreeNode, tab: &TabInfo, current: bool) {
    add_path(c, node, tab.path.as_deref(), current, tab.focused);
}

#[cfg(have_vte)]
fn add_terminal(node: &mut TabTreeNode, current: bool) {
    let pos = tab_tree_notebook_add(node, TAB_TREE_TERMINAL) as c_int;
    if current {
        node.current = pos;
    }
}

/// None when it holds no saved tab
fn finish_notebook(node: TabTreeNode) -> Option<TabTreeNode> {
    (!node.tabs.is_empty()).then_some(node)
}

/// The file a page of the preview or an editor notebook saves: a browser
/// tab's address, a Canvas note's folder, a page's file
fn page_entry(page: &Widget) -> Option<Vec<u8>> {
    browser_page_uri(page).or_else(|| canvas_dir(page)).or_else(|| page_file(page))
}

/// The folder of a Canvas note's page
fn canvas_dir(page: &Widget) -> Option<Vec<u8>> {
    canvas_view_page_dir_of(page).map(|d| crate::glib::path_bytes(&d).into_owned())
}

fn capture_notebook(c: &Capture, nb: &Notebook) -> Option<TabTreeNode> {
    let mut node = tab_tree_notebook_new();
    let current = nb.current_page();
    for p in 0..nb.n_pages() {
        let Some(page) = nb.nth_page(Some(p)) else { continue };
        let is_current = current == Some(p);
        // A terminal: VTE's or the built-in one, both "VteTerminal" (none before the type exists)
        #[cfg(have_vte)]
        if gtk4::glib::Type::from_name("VteTerminal").is_some_and(|t| page.type_().is_a(t)) {
            add_terminal(&mut node, is_current);
            continue;
        }
        match c.tabs.iter().find(|t| t.container.as_ref() == Some(&page)) {
            Some(tab) => add_tab(c, &mut node, tab, is_current),
            None => add_path(c, &mut node, page_entry(&page).as_deref(), is_current, false),
        }
    }
    finish_notebook(node)
}

fn paned_frac(paned: &Paned) -> f64 {
    let len = if paned.orientation() == gtk4::Orientation::Vertical { paned.height() } else { paned.width() };
    if len > 40 {
        return paned.position() as f64 / len as f64;
    }
    paned_frac_data(paned).unwrap_or(0.5) // the fraction it was built with
}

fn capture_widget(c: &Capture, w: Option<Widget>) -> Option<TabTreeNode> {
    let w = w?;
    if let Some(nb) = w.downcast_ref::<Notebook>() {
        return capture_notebook(c, nb);
    }
    let paned = w.downcast_ref::<Paned>()?;
    let first = capture_widget(c, paned.start_child());
    let second = capture_widget(c, paned.end_child());
    let vertical = paned.orientation() == gtk4::Orientation::Vertical;
    tab_tree_split_new(vertical, paned_frac(paned), first, second)
}

fn tree_text(node: Option<TabTreeNode>) -> Option<Vec<u8>> {
    node.map(|n| tab_tree_to_string(Some(&n)))
}

/// Describe workspace ws's editor tabs: appends their files and browser
/// tab addresses to files (each once) and returns the tabs of the preview
/// notebook and those of the dedicated editor panel as tree texts, None
/// when there are none.
pub fn editor_session_capture(app: App, ws: c_int, files: &mut Vec<Vec<u8>>) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    if ws < 0 || ws >= app.num_workspaces.get() {
        return (None, None);
    }
    let shown = ws == app.current_ws.get();
    let w = &app.workspaces[ws as usize];
    let editors = tabs_of(if shown { &app.editors } else { &w.editors });
    let focused = if shown { app.last_focused() } else { None };
    let info = |t: &Tab| TabInfo {
        container: t.container.get(),
        path: t.path.get(),
        focused: focused.as_ref().is_some_and(|f| Rc::ptr_eq(t, f)),
    };
    let c = Capture {
        files: RefCell::new(std::mem::take(files)),
        tabs: editors.iter().map(info).collect(),
    };

    // The preview notebook: its pages when shown; otherwise its editor
    // tabs, taken out in order, are those of the workspace's list
    let notebook = notebook_in(&app.notebook);
    let preview = if shown {
        notebook.and_then(|nb| capture_notebook(&c, &nb))
    } else {
        let mut nb = tab_tree_notebook_new();
        for t in &editors {
            if t.nb.is_set() && notebook_in(&t.nb) == notebook {
                add_tab(&c, &mut nb, &info(t), false);
            }
        }
        // set aside with the workspace: Canvas notes, browser, video and
        // Jupyter tabs
        for page in widget_array(&w.canvas_pages) {
            add_path(&c, &mut nb, canvas_dir(&page).as_deref(), false, false);
        }
        for page in widget_array(&w.browser_pages) {
            add_path(&c, &mut nb, browser_page_uri(&page).as_deref(), false, false);
        }
        for page in widget_array(&w.video_pages).into_iter().chain(widget_array(&w.ipynb_pages)) {
            add_path(&c, &mut nb, page_file(&page).as_deref(), false, false);
        }
        #[cfg(have_vte)]
        {
            let terms = terminal_workspace_preview_tab_count(w); // set aside with the workspace
            for _ in 0..terms {
                add_terminal(&mut nb, false);
            }
        }
        finish_notebook(nb)
    };

    let panel = if shown { app.editor_box.get().and_then(|b| b.first_child()) } else { w.editor_panel.get() };
    let panel = capture_widget(&c, panel);
    *files = c.files.into_inner(); // with those added, in order
    (tree_text(preview), tree_text(panel))
}

// --- Restore ---

/// Opens a file as a page of its own in a notebook, or gives None
pub type EditorSessionPageHook = Option<fn(app: App, path: &[u8], nb: &Notebook) -> Option<Widget>>;

static PAGE_HOOK: std::sync::Mutex<EditorSessionPageHook> = std::sync::Mutex::new(None);

/// Opens path as a page of its own in nb (a video tab) when it takes that
/// file, else gives None: the restore tries it before an editor tab
pub fn editor_session_set_page_hook(hook: EditorSessionPageHook) {
    *PAGE_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = hook;
}

/// The directory of a Canvas note (canvas_doc.rs: "<title>.canvas/")
fn is_canvas_dir(path: &[u8]) -> bool {
    path.ends_with(b".canvas") && crate::glib::path_from_bytes(path).is_dir()
}

/// The Canvas note in dir as a page of nb
fn place_canvas(app: App, dir: &[u8], nb: &Notebook) -> Option<Widget> {
    let base = crate::glib::basename(dir);
    let title = String::from_utf8_lossy(&base[..base.len() - ".canvas".len()]);
    let page = canvas_view_open_dir(app, &crate::glib::path_from_bytes(dir), Some(&title))?;
    if notebook_of(&page).as_ref() != Some(nb) {
        move_page(app, &page, nb, -1);
    }
    Some(page)
}

/// The page of nb editing path (page_file()), or None
fn notebook_file_page(nb: &Notebook, path: &[u8]) -> Option<Widget> {
    (0..nb.n_pages()).filter_map(|i| nb.nth_page(Some(i))).find(|page| page_file(page).as_deref() == Some(path))
}

/// The page opened for path in place of an editor tab (a Jupyter
/// notebook), moved to nb; None when there is none
fn place_file_page(app: App, path: &[u8], nb: &Notebook) -> Option<Widget> {
    let page = notebook_in(&app.notebook)
        .and_then(|p| notebook_file_page(&p, path))
        .or_else(|| panel_notebooks(app).iter().find_map(|n| notebook_file_page(n, path)))?;
    if notebook_file_page(nb, path).as_ref() != Some(&page) {
        move_page(app, &page, nb, -1);
    }
    Some(page)
}

struct Restore {
    app: App,
    files: Vec<Vec<u8>>,
    usable: Vec<bool>,         // per file: a regular file or a Canvas note now
    currents: Vec<Widget>,     // the current page of each notebook
    focused: Weak<EditorTab>,
}

/// A view of path in nb (an editor notebook or the preview notebook): the
/// file opened and its tab moved there, or a second view of it when it is
/// already open in another editor notebook. None when it cannot be edited.
fn place_view(app: App, path: &[u8], nb: &Notebook) -> Option<Tab> {
    let in_nb = |t: &Tab| notebook_in(&t.nb).as_ref() == Some(nb);
    let Some(open) = editor_tab_of_path(app, path) else {
        editor_open(app, crate::glib::basename(path), path);
        let tab = editor_tab_of_path(app, path)?;
        if !in_nb(&tab) {
            move_tab(app, &tab, nb, -1, false); // the notebooks still empty stay
        }
        editor_view_watch_scroll(&tab, true); // the layout settles under it
        return Some(tab);
    };
    if let Some(t) = tabs_of(&app.editors)
        .into_iter()
        .find(|t| in_nb(t) && t.path.get().as_deref() == open.path.get().as_deref())
    {
        return Some(t); // one view of a file per notebook
    }
    // The preview notebook has no split views
    if notebook_in(&app.notebook).as_ref() != Some(nb) {
        add_view(app, &open, nb)
    } else {
        None
    }
}

fn restore_notebook(r: &mut Restore, node: &TabTreeNode, nb: &Notebook) {
    let mut current: Option<Widget> = None;
    for (i, &index) in node.tabs.iter().enumerate() {
        let is_current = i as c_int == node.current;
        if index == TAB_TREE_TERMINAL {
            #[cfg(have_vte)]
            {
                let vte = Some(terminal_add_tab_to(r.app, nb));
                if is_current {
                    current = vte;
                }
            }
            continue;
        }
        if index as usize >= r.files.len() || !r.usable[index as usize] {
            continue;
        }
        let file = r.files[index as usize].clone();
        if is_web_entry(&file) {
            let page = browser_open_in(r.app, &file, nb);
            if page.is_some() && is_current {
                current = page;
            }
            continue;
        }
        if is_canvas_dir(&file) {
            let page = place_canvas(r.app, &file, nb);
            if page.is_some() && is_current {
                current = page;
            }
            continue;
        }
        let hook = *PAGE_HOOK.lock().unwrap_or_else(|e| e.into_inner());
        let own = hook.and_then(|hook| hook(r.app, &file, nb));
        if own.is_some() {
            if is_current {
                current = own;
            }
            continue;
        }
        let tab = place_view(r.app, &file, nb);
        if let Some(tab) = tab.as_ref().filter(|_| is_current) {
            current = tab.container.get();
        }
        let other = if tab.is_none() { place_file_page(r.app, &file, nb) } else { None };
        if other.is_some() && is_current {
            current = other;
        }
        if let Some(tab) = tab.as_ref().filter(|_| i as c_int == node.focused) {
            r.focused = Rc::downgrade(tab);
        }
    }
    if let Some(current) = current {
        r.currents.push(current);
    }
}

fn restore_tree(r: &mut Restore, node: Option<&TabTreeNode>, nb: &Notebook) {
    let Some(node) = node else { return };
    if node.is_notebook {
        restore_notebook(r, node, nb);
        return;
    }
    let side = if node.vertical { PANE_ZONE_BOTTOM } else { PANE_ZONE_RIGHT };
    let Some(second) = split(r.app, nb, side) else {
        restore_tree(r, node.first.as_deref(), nb);
        restore_tree(r, node.second.as_deref(), nb);
        return;
    };
    if let Some(paned) = second.parent() {
        set_paned_frac_data(&paned, node.frac);
    }
    restore_tree(r, node.first.as_deref(), nb);
    restore_tree(r, node.second.as_deref(), &second);
}

/// The notebook the dedicated panel starts from
fn panel_notebook(app: App) -> Option<Notebook> {
    let editor_box = app.editor_box.get()?;
    if editor_box.first_child().is_none() {
        let nb = new_notebook(app);
        if let Some(b) = editor_box.downcast_ref::<gtk4::Box>() {
            b.append(&nb);
        }
        app.editor_notebook.set(Some(nb.upcast_ref()));
    }
    panel_notebooks(app).into_iter().next()
}

/// Diagnostic (LOOKIN_DEBUG_VIEWS=1): state of every editor view some time
/// after a restore
fn dump_views(app: App) {
    for t in tabs_of(&app.editors) {
        let Some(v) = t.view.get().and_downcast::<gtk4::TextView>() else { continue };
        let a = v.vadjustment();
        let vis = v.visible_rect();
        let buffer = v.buffer();
        let ins = buffer.iter_at_mark(&buffer.get_insert());
        let (y, h) = v.line_yrange(&ins);
        let scroll = t.scroll.get();
        let same = scroll
            .as_ref()
            .and_then(|s| s.downcast_ref::<gtk4::ScrolledWindow>())
            .is_some_and(|s| a.as_ref() == Some(&s.vadjustment()));
        let adj = |f: fn(&gtk4::Adjustment) -> f64| a.as_ref().map_or(0.0, f);
        eprint!(
            "view {}: mapped={} view={}x{} scroll={}x{} wrap={} lines={} cursor_line={} cursor_y={}+{} \
             vadj(v={:.0} lo={:.0} up={:.0} page={:.0}) visible(y={} h={}) vadj_same_as_scroll={}\n",
            String::from_utf8_lossy(t.path.get().as_deref().unwrap_or(b"?")),
            v.is_mapped() as c_int,
            v.width(),
            v.height(),
            scroll.as_ref().map_or(-1, |s| s.width()),
            scroll.as_ref().map_or(-1, |s| s.height()),
            v.wrap_mode().into_glib(),
            buffer.line_count(),
            ins.line(),
            y,
            h,
            adj(|a| a.value()),
            adj(|a| a.lower()),
            adj(|a| a.upper()),
            adj(|a| a.page_size()),
            vis.y(),
            vis.height(),
            same as c_int
        );
    }
    eprint!("--\n");
}

/// Reopen files in the current workspace where editor_session_capture()
/// saw them; files missing or not editable are skipped, browser tabs too
/// when built without WebKit.
pub fn editor_session_restore(app: App, files: &[&[u8]], preview_tabs: Option<&[u8]>, editor_tabs: Option<&[u8]>) {
    let list: Vec<Vec<u8>> = files.iter().map(|f| f.to_vec()).collect();
    let usable = list
        .iter()
        .map(|f| {
            if is_web_entry(f) {
                browser_available() != 0
            } else {
                crate::glib::path_from_bytes(f).is_file() || is_canvas_dir(f)
            }
        })
        .collect();
    let mut r = Restore { app, files: list, usable, currents: Vec::new(), focused: Weak::new() };
    let preview = tab_tree_parse(preview_tabs.unwrap_or_default());
    let panel = tab_tree_parse(editor_tabs.unwrap_or_default());
    if preview.is_none() && panel.is_none() {
        // Older session files: the files only, opened in order
        for (f, &usable) in r.files.iter().zip(&r.usable) {
            if usable && !is_canvas_dir(f) && !is_web_entry(f) {
                editor_open(app, crate::glib::basename(f), f);
            }
        }
    }
    if let Some(first) = panel.as_ref().and_then(|_| panel_notebook(app)) {
        restore_tree(&mut r, panel.as_ref(), &first);
        editor_remove_empty_notebooks(app);
    }
    if let (Some(preview), Some(nb)) = (preview.as_ref(), notebook_in(&app.notebook)) {
        restore_notebook(&mut r, preview, &nb);
        if preview.current < 0 {
            nb.set_current_page(Some(0)); // the preview
        }
    }
    for page in &r.currents {
        if let Some(nb) = notebook_of(page) {
            nb.set_current_page(nb.page_num(page));
        }
    }
    if let Some(focused) = r.focused.upgrade() {
        app.set_last_focused(Some(&focused)); // new files open beside it
    }
    if std::env::var_os("LOOKIN_DEBUG_VIEWS").is_some() {
        for ms in [1500, 5000] {
            gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(ms), move || {
                dump_views(app)
            });
        }
    }
}
