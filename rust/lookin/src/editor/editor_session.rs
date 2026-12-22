//! The editor tabs of a workspace saved with the session and reopened at
//! the same place (editor/editor_session.rs): notebooks, splits and
//! their sizes, current pages, view last focused (text format:
//! tab_tree.rs). Browser tabs are kept too, by their address (an entry of
//! files with a scheme), reopened without WebKit history. Other pages that
//! name their file (editor_page_set_file(): Jupyter notebooks, videos) are
//! kept by that file.

use crate::preview::browser::{browser_available, browser_open_in, browser_page_uri};
use crate::canvas::canvas_view::{canvas_view_open_dir, canvas_view_page_dir_of};
use crate::editor::editor::{add_view, editor_open, editor_tab_of_path};
use crate::editor::editor_notebooks::{editor_get_all_notebooks, editor_move_page_to, editor_move_tab_to, editor_notebook_new, editor_notebook_split, editor_page_file, editor_remove_empty_notebooks};
use crate::editor::editor_view::editor_view_watch_scroll;
#[cfg(have_vte)]
use crate::terminal::terminal::{terminal_add_tab_to, terminal_workspace_preview_tab_count};
use crate::core::app_types::{app_static, App, EditorTab};
use crate::glib::{cstr, cstring, Gboolean, FALSE};
use crate::gtk_glue::{get_data_ptr, set_data_full, widget_array, widget_array_raw};
use crate::workspace::tab_tree::{
    tab_tree_notebook_add, tab_tree_notebook_new, tab_tree_parse, tab_tree_split_new, tab_tree_to_string, TabTreeNode,
};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::translate::{FromGlibPtrNone, IntoGlib, ToGlibPtr};
use gtk4::prelude::*;
use gtk4::{Notebook, Paned, Widget};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, CStr};
use std::ptr::null_mut;

/// Share of a split's first child, kept on the GtkPaned by panels.c and
/// applied by workspace.c (also used by the terminal panes)
const PANED_FRAC_KEY: &CStr = c"term-paned-frac";
use crate::workspace::tab_tree::TAB_TREE_TERMINAL;

fn raw<W: IsA<Widget>>(w: &W) -> *mut gtk::GtkWidget {
    w.upcast_ref::<Widget>().as_ptr()
}

/// A widget of another module (NULL: None)
///
/// # Safety
/// `w` is NULL or a live widget.
unsafe fn widget(w: *mut gtk::GtkWidget) -> Option<Widget> {
    (!w.is_null()).then(|| Widget::from_glib_none(w))
}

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

/// The tabs of a list of the application (EditorTab*)
fn tabs_of(editors: &std::cell::RefCell<Vec<crate::core::app_types::Tab>>) -> Vec<*mut EditorTab> {
    crate::core::app_types::tab_ptrs(editors)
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
    let p = raw(page);
    let canvas = || canvas_view_page_dir_of(page).map(|d| crate::glib::path_bytes(&d).into_owned());
    // SAFETY: a live widget; the strings are those of its data
    unsafe { cstr(browser_page_uri(p)).map(<[u8]>::to_vec).or_else(canvas).or_else(|| cstr(editor_page_file(p)).map(<[u8]>::to_vec)) }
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

/// The fraction a split was built with (PANED_FRAC_KEY: a g_malloc'ed
/// double, as panels and workspace read it)
fn saved_frac(paned: &Paned) -> Option<f64> {
    let p = get_data_ptr(paned, PANED_FRAC_KEY) as *const f64;
    // SAFETY: NULL or the double of restore_tree() (or of panels)
    unsafe { p.as_ref().copied() }
}

fn paned_frac(paned: &Paned) -> f64 {
    let len = if paned.orientation() == gtk4::Orientation::Vertical { paned.height() } else { paned.width() };
    if len > 40 {
        return paned.position() as f64 / len as f64;
    }
    saved_frac(paned).unwrap_or(0.5)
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

fn tree_text(node: Option<TabTreeNode>) -> *mut c_char {
    node.map_or(null_mut(), |n| crate::glib::strdup(&tab_tree_to_string(Some(&n))))
}

/// Describe workspace ws's editor tabs: appends their files and browser
/// tab addresses to files (gchar*, each once) and sets *preview_tabs (the
/// tabs of the preview notebook) and *editor_tabs (the dedicated editor
/// panel) to their tree text, NULL when there are none (caller frees).
///
/// # Safety
/// `app` NULL or the application; `files` a GPtrArray of strings; the
/// outputs writable.
pub unsafe fn editor_session_capture(app: App, ws: c_int, files: *mut glib::GPtrArray,
                                     preview_tabs: *mut *mut c_char, editor_tabs: *mut *mut c_char) {
    *preview_tabs = null_mut();
    *editor_tabs = null_mut();
    if ws < 0 || ws >= app.num_workspaces.get() {
        return;
    }
    let shown = ws == app.current_ws.get();
    let w = &app.workspaces[ws as usize];
    let editors = tabs_of(if shown { &app.editors } else { &w.editors });
    let focused = if shown { app.last_focused() } else { null_mut() };
    let info = |t: *mut EditorTab| TabInfo {
        container: widget((*t).container.ptr()),
        path: (*t).path.get(),
        focused: t == focused,
    };
    let known: Vec<Vec<u8>> = (0..(*files).len)
        .map(|i| cstr(*(*files).pdata.add(i as usize) as *const c_char).unwrap_or_default().to_vec())
        .collect();
    let n_known = (*files).len as usize;
    let c = Capture {
        files: RefCell::new(known),
        tabs: editors.iter().filter(|t| !t.is_null()).map(|&t| info(t)).collect(),
    };

    // The preview notebook: its pages when shown; otherwise its editor
    // tabs, taken out in order, are those of the workspace's list
    let mut preview: Option<TabTreeNode> = None;
    let notebook = widget(app.notebook.ptr()).and_then(|w| w.downcast::<Notebook>().ok());
    if shown {
        if let Some(nb) = &notebook {
            preview = capture_notebook(&c, nb);
        }
    } else {
        let mut nb = tab_tree_notebook_new();
        for &t in &editors {
            if !t.is_null() && !(*t).nb.ptr().is_null() && (*t).nb.ptr() == app.notebook.ptr() {
                add_tab(&c, &mut nb, &info(t), false);
            }
        }
        // set aside with the workspace: Canvas notes, browser, video and
        // Jupyter tabs
        for page in widget_array(&w.canvas_pages) {
            let dir = canvas_view_page_dir_of(&page).map(|d| crate::glib::path_bytes(&d).into_owned());
            add_path(&c, &mut nb, dir.as_deref(), false, false);
        }
        for page in widget_array(&w.browser_pages) {
            add_path(&c, &mut nb, cstr(browser_page_uri(raw(&page))), false, false);
        }
        for page in widget_array(&w.video_pages).into_iter().chain(widget_array(&w.ipynb_pages)) {
            add_path(&c, &mut nb, cstr(editor_page_file(raw(&page))), false, false);
        }
        #[cfg(have_vte)]
        {
            let terms = terminal_workspace_preview_tab_count(w); // set aside with the workspace
            for _ in 0..terms {
                add_terminal(&mut nb, false);
            }
        }
        preview = finish_notebook(nb);
    }
    *preview_tabs = tree_text(preview);

    let panel = if shown { widget(app.editor_box.ptr()).and_then(|b| b.first_child()) } else { widget(w.editor_panel.ptr()) };
    *editor_tabs = tree_text(capture_widget(&c, panel));
    // The files added, in order
    for f in &c.files.borrow()[n_known..] {
        glib::g_ptr_array_add(files, crate::glib::strdup(f).cast());
    }
}

// --- Restore ---

/// EditorSessionPageHook
pub type EditorSessionPageHook =
    Option<unsafe fn(app: App, path: *const c_char, nb: *mut gtk::GtkNotebook) -> *mut gtk::GtkWidget>;

static PAGE_HOOK: std::sync::Mutex<EditorSessionPageHook> = std::sync::Mutex::new(None);

/// Opens path as a page of its own in nb (a video tab) when it takes that
/// file, else returns NULL: the restore tries it before an editor tab
///
/// # Safety
/// Called on the main thread.
pub fn editor_session_set_page_hook(hook: EditorSessionPageHook) {
    *PAGE_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = hook;
}

/// The directory of a Canvas note (canvas_doc.rs: "<title>.canvas/")
fn is_canvas_dir(path: &[u8]) -> bool {
    path.ends_with(b".canvas") && crate::glib::path_from_bytes(path).is_dir()
}

/// The Canvas note in dir as a page of nb
fn place_canvas(app: App, dir: &[u8], nb: &Notebook) -> Option<Widget> {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let base = crate::glib::basename(dir);
        let title = String::from_utf8_lossy(&base[..base.len() - ".canvas".len()]);
        let page = canvas_view_open_dir(app, &crate::glib::path_from_bytes(dir), Some(&title))?;
        if notebook_of(&page).as_ref() != Some(nb) {
            editor_move_page_to(app, raw(&page), nb.to_glib_none().0, -1);
        }
        Some(page)
    }
}

/// The page of nb editing path (editor_page_file()), or None
unsafe fn notebook_file_page(nb: &Notebook, path: &[u8]) -> Option<Widget> {
    (0..nb.n_pages()).filter_map(|i| nb.nth_page(Some(i))).find(|page| cstr(editor_page_file(raw(page))) == Some(path))
}

/// The editor notebooks of the application
fn all_notebooks(app: App) -> Vec<Notebook> {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let nbs = editor_get_all_notebooks(app);
        let out = widget_array_raw(nbs).into_iter().filter_map(|w| w.downcast().ok()).collect();
        glib::g_ptr_array_unref(nbs);
        out
    }
}

/// The page opened for path in place of an editor tab (a Jupyter
/// notebook), moved to nb; None when there is none
fn place_file_page(app: App, path: &[u8], nb: &Notebook) -> Option<Widget> {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let preview = widget(app.notebook.ptr()).and_then(|w| w.downcast::<Notebook>().ok());
        let page = preview
            .and_then(|p| notebook_file_page(&p, path))
            .or_else(|| all_notebooks(app).iter().find_map(|n| notebook_file_page(n, path)))?;
        if notebook_file_page(nb, path).as_ref() != Some(&page) {
            editor_move_page_to(app, raw(&page), nb.to_glib_none().0, -1);
        }
        Some(page)
    }
}

struct Restore {
    app: App,
    files: Vec<Vec<u8>>,
    usable: Vec<bool>,         // per file: a regular file or a Canvas note now
    currents: Vec<Widget>,     // the current page of each notebook
    focused: *mut EditorTab,
}

/// A view of path in nb (an editor notebook or the preview notebook): the
/// file opened and its tab moved there, or a second view of it when it is
/// already open in another editor notebook. NULL when it cannot be edited.
unsafe fn place_view(app: App, path: &[u8], nb: &Notebook) -> *mut EditorTab {
    let nbp: *mut gtk::GtkNotebook = nb.to_glib_none().0;
    let open = editor_tab_of_path(app, path);
    if open.is_null() {
        editor_open(app, crate::glib::basename(path), path);
        let tab = editor_tab_of_path(app, path);
        if !tab.is_null() && (*tab).nb.ptr() != nbp.cast() {
            editor_move_tab_to(app, tab, nbp, -1, FALSE); // the notebooks still empty stay
        }
        if !tab.is_null() {
            editor_view_watch_scroll(tab, true); // the layout settles under it
        }
        return tab;
    }
    if let Some(t) = tabs_of(&app.editors)
        .into_iter()
        .find(|&t| (*t).nb.ptr() == nbp.cast() && (*t).path.get().as_deref() == (*open).path.get().as_deref())
    {
        return t; // one view of a file per notebook
    }
    // The preview notebook has no split views
    if nbp.cast() != app.notebook.ptr() {
        add_view(app, open, nb)
    } else {
        null_mut()
    }
}

unsafe fn restore_notebook(r: &mut Restore, node: &TabTreeNode, nb: &Notebook) {
    let mut current: Option<Widget> = None;
    for (i, &index) in node.tabs.iter().enumerate() {
        let is_current = i as c_int == node.current;
        if index == TAB_TREE_TERMINAL {
            #[cfg(have_vte)]
            {
                let vte = Some(terminal_add_tab_to(app_static(r.app.as_raw()), nb));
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
        let cfile = cstring(&file);
        if is_web_entry(&file) {
            let page = widget(browser_open_in(app_static(r.app.as_raw()), cfile.as_ptr(), nb.to_glib_none().0));
            if page.is_some() && is_current {
                current = page;
            }
            continue;
        }
        if is_canvas_dir(&file) {
            let page = place_canvas(app_static(r.app.as_raw()), &file, nb);
            if page.is_some() && is_current {
                current = page;
            }
            continue;
        }
        let hook = *PAGE_HOOK.lock().unwrap_or_else(|e| e.into_inner());
        let own = match hook {
            Some(hook) => widget(hook(app_static(r.app.as_raw()), cfile.as_ptr(), nb.to_glib_none().0)),
            None => None,
        };
        if own.is_some() {
            if is_current {
                current = own;
            }
            continue;
        }
        let tab = place_view(app_static(r.app.as_raw()), &file, nb);
        if !tab.is_null() && is_current {
            current = widget((*tab).container.ptr());
        }
        let other = if tab.is_null() { place_file_page(app_static(r.app.as_raw()), &file, nb) } else { None };
        if other.is_some() && is_current {
            current = other;
        }
        if !tab.is_null() && i as c_int == node.focused {
            r.focused = tab;
        }
    }
    if let Some(current) = current {
        r.currents.push(current);
    }
}

unsafe fn restore_tree(r: &mut Restore, node: Option<&TabTreeNode>, nb: &Notebook) {
    let Some(node) = node else { return };
    if node.is_notebook {
        restore_notebook(r, node, nb);
        return;
    }
    let second = widget(editor_notebook_split(app_static(r.app.as_raw()), nb.to_glib_none().0, node.vertical as Gboolean).cast())
        .and_then(|w| w.downcast::<Notebook>().ok());
    let Some(second) = second else {
        restore_tree(r, node.first.as_deref(), nb);
        restore_tree(r, node.second.as_deref(), nb);
        return;
    };
    if let Some(paned) = second.parent() {
        let frac = glib::g_malloc(std::mem::size_of::<f64>()) as *mut f64;
        *frac = node.frac;
        set_data_full(&paned, PANED_FRAC_KEY, frac.cast(), Some(glib::g_free));
    }
    restore_tree(r, node.first.as_deref(), nb);
    restore_tree(r, node.second.as_deref(), &second);
}

/// The notebook the dedicated panel starts from
fn panel_notebook(app: App) -> Option<Notebook> {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let editor_box = widget(app.editor_box.ptr())?;
        if editor_box.first_child().is_none() {
            let nb = editor_notebook_new(app);
            if let Some(b) = editor_box.downcast_ref::<gtk4::Box>() {
                b.append(&crate::gtk_glue::take_c(nb));
            }
            app.editor_notebook.set_ptr(nb);
        }
        all_notebooks(app).into_iter().next()
    }
}

/// Diagnostic (LOOKIN_DEBUG_VIEWS=1): state of every editor view some time
/// after a restore
fn dump_views(app: App) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        for t in tabs_of(&app.editors) {
            let Some(v) = widget((*t).view.ptr()).and_then(|w| w.downcast::<gtk4::TextView>().ok()) else { continue };
            let a = v.vadjustment();
            let vis = v.visible_rect();
            let buffer = v.buffer();
            let ins = buffer.iter_at_mark(&buffer.get_insert());
            let (y, h) = v.line_yrange(&ins);
            let scroll = widget((*t).scroll.ptr());
            let same = scroll
                .as_ref()
                .and_then(|s| s.downcast_ref::<gtk4::ScrolledWindow>())
                .is_some_and(|s| a.as_ref() == Some(&s.vadjustment()));
            let adj = |f: fn(&gtk4::Adjustment) -> f64| a.as_ref().map_or(0.0, f);
            eprint!(
                "view {}: mapped={} view={}x{} scroll={}x{} wrap={} lines={} cursor_line={} cursor_y={}+{} \
                 vadj(v={:.0} lo={:.0} up={:.0} page={:.0}) visible(y={} h={}) vadj_same_as_scroll={}\n",
                String::from_utf8_lossy((*t).path.get().as_deref().unwrap_or(b"?")),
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
}

/// Reopen files in the current workspace where editor_session_capture()
/// saw them; files missing or not editable are skipped, browser tabs too
/// when built without WebKit.
///
/// # Safety
/// `app` NULL or the application; `files` NULL or a NULL-terminated array;
/// the texts NULL or C strings.
pub unsafe fn editor_session_restore(app: App, files: *const *const c_char, preview_tabs: *const c_char,
                                     editor_tabs: *const c_char) {
    if files.is_null() {
        return;
    }
    let mut list = Vec::new();
    while let Some(f) = cstr(*files.add(list.len())) {
        list.push(f.to_vec());
    }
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
    let mut r = Restore { app: app, files: list, usable, currents: Vec::new(), focused: null_mut() };
    let preview = tab_tree_parse(cstr(preview_tabs).unwrap_or_default());
    let panel = tab_tree_parse(cstr(editor_tabs).unwrap_or_default());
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
    let notebook = widget(app.notebook.ptr()).and_then(|w| w.downcast::<Notebook>().ok());
    if let (Some(preview), Some(nb)) = (preview.as_ref(), notebook) {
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
    if !r.focused.is_null() {
        app.set_last_focused(r.focused); // new files open beside it
    }
    if std::env::var_os("LOOKIN_DEBUG_VIEWS").is_some() {
        for ms in [1500, 5000] {
            gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(ms), move || {
                dump_views(app)
            });
        }
    }
}
