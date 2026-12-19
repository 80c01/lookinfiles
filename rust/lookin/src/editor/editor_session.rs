//! The editor tabs of a workspace saved with the session and reopened at
//! the same place (editor/editor_session.rs): notebooks, splits and
//! their sizes, current pages, view last focused (text format:
//! tab_tree.rs). Browser tabs are kept too, by their address (an entry of
//! files with a scheme), reopened without WebKit history. Other pages that
//! name their file (editor_page_set_file(): Jupyter notebooks, videos) are
//! kept by that file.

use crate::preview::browser::{browser_available, browser_open_in, browser_page_uri};
use crate::canvas::canvas_view::{canvas_view_open, canvas_view_page_dir};
use crate::editor::editor::{editor_add_view, editor_find_tab, editor_open_file};
use crate::editor::editor_notebooks::{editor_get_all_notebooks, editor_move_page_to, editor_move_tab_to, editor_notebook_new, editor_notebook_split, editor_page_file, editor_remove_empty_notebooks};
use crate::editor::editor_view::editor_view_watch_scroll;
#[cfg(have_vte)]
use crate::terminal::terminal::{terminal_add_tab, terminal_workspace_preview_tab_count};
use crate::core::app_types::{AppData, EditorTab, VirtualLayout};
use crate::glib::{cstr, Gboolean, FALSE, TRUE};
use crate::workspace::tab_tree::{
    tab_tree_notebook_add, tab_tree_notebook_new, tab_tree_parse, tab_tree_split_new, tab_tree_to_string, TabTreeNode,
};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

/// Share of a split's first child, kept on the GtkPaned by panels.c and
/// applied by workspace.c (also used by the terminal panes)
const PANED_FRAC_KEY: &CStr = c"term-paned-frac";
use crate::workspace::tab_tree::TAB_TREE_TERMINAL;


unsafe fn is_a(w: *mut gtk::GtkWidget, t: glib::GType) -> bool {
    !w.is_null() && gobject::g_type_check_instance_is_a(w.cast(), t) != 0
}

// --- Capture ---

struct Capture {
    files: *mut glib::GPtrArray,
    editors: *mut glib::GList,
    focused: *mut EditorTab,
}

unsafe fn tab_of_page(editors: *mut glib::GList, child: *mut gtk::GtkWidget) -> *mut EditorTab {
    let mut l = editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && (*t).container == child {
            return t;
        }
        l = (*l).next;
    }
    null_mut()
}

/// A browser tab's entry in the list of files: its address (a scheme,
/// where a file is an absolute path)
unsafe fn is_web_entry(entry: *const c_char) -> bool {
    !entry.is_null() && !glib::g_uri_peek_scheme(entry).is_null()
}

/// Index of path (a file, the directory of a Canvas note, or the address
/// of a browser tab) in the list, added when new; -1 when it is not saved
/// (in-memory buffers)
unsafe fn file_index(c: &Capture, path: *const c_char) -> c_int {
    if path.is_null() || (glib::g_path_is_absolute(path) == 0 && !is_web_entry(path)) {
        return -1;
    }
    let files = c.files;
    for i in 0..(*files).len {
        if glib::g_strcmp0(*(*files).pdata.add(i as usize) as *const c_char, path) == 0 {
            return i as c_int;
        }
    }
    glib::g_ptr_array_add(files, glib::g_strdup(path).cast());
    (*files).len as c_int - 1
}

unsafe fn add_path(c: &Capture, node: &mut TabTreeNode, path: *const c_char, current: bool, focused: bool) {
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

unsafe fn add_tab(c: &Capture, node: &mut TabTreeNode, tab: *mut EditorTab, current: bool) {
    if !tab.is_null() {
        add_path(c, node, (*tab).path, current, tab == c.focused);
    }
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

unsafe fn capture_notebook(c: &Capture, nb: *mut gtk::GtkNotebook) -> Option<TabTreeNode> {
    let mut node = tab_tree_notebook_new();
    let current = gtk::gtk_notebook_get_current_page(nb);
    let mut p = 0;
    while p < gtk::gtk_notebook_get_n_pages(nb) {
        let page = gtk::gtk_notebook_get_nth_page(nb, p);
        // A terminal: VTE's or the built-in one, both "VteTerminal" (none before the type exists)
        #[cfg(have_vte)]
        if gtk4::glib::Type::from_name("VteTerminal").is_some_and(|t| is_a(page, gtk4::glib::translate::IntoGlib::into_glib(t))) {
            add_terminal(&mut node, p == current);
            p += 1;
            continue;
        }
        let tab = tab_of_page(c.editors, page);
        let uri = browser_page_uri(page);
        if !tab.is_null() {
            add_tab(c, &mut node, tab, p == current);
        } else if !uri.is_null() {
            add_path(c, &mut node, uri, p == current, false);
        } else {
            let dir = canvas_view_page_dir(page);
            add_path(c, &mut node, if dir.is_null() { editor_page_file(page) } else { dir }, p == current, false);
        }
        p += 1;
    }
    finish_notebook(node)
}

unsafe fn paned_frac(paned: *mut gtk::GtkWidget) -> f64 {
    let o = gtk::gtk_orientable_get_orientation(paned.cast());
    let len = if o == gtk::GTK_ORIENTATION_VERTICAL {
        gtk::gtk_widget_get_height(paned)
    } else {
        gtk::gtk_widget_get_width(paned)
    };
    let saved = gobject::g_object_get_data(paned.cast(), PANED_FRAC_KEY.as_ptr()) as *const f64;
    if len > 40 {
        return gtk::gtk_paned_get_position(paned.cast()) as f64 / len as f64;
    }
    if saved.is_null() {
        0.5
    } else {
        *saved
    }
}

unsafe fn capture_widget(c: &Capture, w: *mut gtk::GtkWidget) -> Option<TabTreeNode> {
    if w.is_null() {
        return None;
    }
    if is_a(w, gtk::gtk_notebook_get_type()) {
        return capture_notebook(c, w.cast());
    }
    if !is_a(w, gtk::gtk_paned_get_type()) {
        return None;
    }
    let first = capture_widget(c, gtk::gtk_paned_get_start_child(w.cast()));
    let second = capture_widget(c, gtk::gtk_paned_get_end_child(w.cast()));
    let vertical = gtk::gtk_orientable_get_orientation(w.cast()) == gtk::GTK_ORIENTATION_VERTICAL;
    tab_tree_split_new(vertical, paned_frac(w), first, second)
}

fn tree_text(node: Option<TabTreeNode>) -> *mut c_char {
    node.map_or(null_mut(), |n| crate::glib::strdup(&tab_tree_to_string(Some(&n))))
}

unsafe fn workspace(app: *mut AppData, ws: c_int) -> *mut VirtualLayout {
    std::ptr::addr_of_mut!((*app).workspaces).cast::<VirtualLayout>().add(ws as usize)
}

unsafe fn ptr_items<'a>(a: *mut glib::GPtrArray) -> &'a [*mut c_void] {
    if a.is_null() || (*a).len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts((*a).pdata as *const *mut c_void, (*a).len as usize)
    }
}

/// Describe workspace ws's editor tabs: appends their files and browser
/// tab addresses to files (gchar*, each once) and sets *preview_tabs (the
/// tabs of the preview notebook) and *editor_tabs (the dedicated editor
/// panel) to their tree text, NULL when there are none (caller frees).
///
/// # Safety
/// `app` NULL or the application; `files` a GPtrArray of strings; the
/// outputs writable.
pub unsafe extern "C" fn editor_session_capture(app: *mut AppData, ws: c_int, files: *mut glib::GPtrArray,
                                                preview_tabs: *mut *mut c_char, editor_tabs: *mut *mut c_char) {
    *preview_tabs = null_mut();
    *editor_tabs = null_mut();
    if app.is_null() || ws < 0 || ws >= (*app).num_workspaces {
        return;
    }
    let shown = ws == (*app).current_ws;
    let w = workspace(app, ws);
    let c = Capture {
        files,
        editors: if shown { (*app).editors } else { (*w).editors },
        focused: if shown { (*app).last_focused_editor } else { null_mut() },
    };

    // The preview notebook: its pages when shown; otherwise its editor
    // tabs, taken out in order, are those of the workspace's list
    let mut preview: Option<TabTreeNode> = None;
    if shown && !(*app).notebook.is_null() {
        preview = capture_notebook(&c, (*app).notebook.cast());
    } else if !shown {
        let mut nb = tab_tree_notebook_new();
        let mut l = c.editors;
        while !l.is_null() {
            let t = (*l).data as *mut EditorTab;
            if !t.is_null() && !(*t).nb.is_null() && (*t).nb == (*app).notebook {
                add_tab(&c, &mut nb, t, false);
            }
            l = (*l).next;
        }
        for &page in ptr_items((*w).canvas_pages) {
            // set aside with the workspace
            add_path(&c, &mut nb, canvas_view_page_dir(page.cast()), false, false);
        }
        for &page in ptr_items((*w).browser_pages) {
            // browser tabs, set aside too
            add_path(&c, &mut nb, browser_page_uri(page.cast()), false, false);
        }
        for &page in ptr_items((*w).video_pages) {
            // Video tabs, set aside too
            add_path(&c, &mut nb, editor_page_file(page.cast()), false, false);
        }
        for &page in ptr_items((*w).ipynb_pages) {
            // Jupyter tabs, set aside too
            add_path(&c, &mut nb, editor_page_file(page.cast()), false, false);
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

    let panel = if shown {
        if (*app).editor_box.is_null() {
            null_mut()
        } else {
            gtk::gtk_widget_get_first_child((*app).editor_box)
        }
    } else {
        (*w).editor_panel
    };
    *editor_tabs = tree_text(capture_widget(&c, panel));
}

// --- Restore ---

/// EditorSessionPageHook
pub type EditorSessionPageHook =
    Option<unsafe extern "C" fn(app: *mut AppData, path: *const c_char, nb: *mut gtk::GtkNotebook) -> *mut gtk::GtkWidget>;

static PAGE_HOOK: std::sync::Mutex<EditorSessionPageHook> = std::sync::Mutex::new(None);

/// Opens path as a page of its own in nb (a video tab) when it takes that
/// file, else returns NULL: the restore tries it before an editor tab
///
/// # Safety
/// Called on the main thread.
pub unsafe extern "C" fn editor_session_set_page_hook(hook: EditorSessionPageHook) {
    *PAGE_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = hook;
}

/// The directory of a Canvas note (canvas_doc.rs: "<title>.canvas/")
unsafe fn is_canvas_dir(path: *const c_char) -> bool {
    glib::g_str_has_suffix(path, c".canvas".as_ptr()) != 0 && glib::g_file_test(path, glib::G_FILE_TEST_IS_DIR) != 0
}

/// The Canvas note in dir as a page of nb
unsafe fn place_canvas(app: *mut AppData, dir: *const c_char, nb: *mut gtk::GtkNotebook) -> *mut gtk::GtkWidget {
    let title = glib::g_path_get_basename(dir);
    let n = libc::strlen(title);
    *title.add(n - ".canvas".len()) = 0;
    let page = canvas_view_open(app, dir, title);
    glib::g_free(title.cast());
    let parent = if page.is_null() { null_mut() } else { gtk::gtk_widget_get_parent(page) };
    let inside = if parent.is_null() { null_mut() } else { gtk::gtk_widget_get_ancestor(parent, gtk::gtk_notebook_get_type()) };
    if !page.is_null() && inside != nb.cast() {
        editor_move_page_to(app, page, nb, -1);
    }
    page
}

/// The page of nb editing path (editor_page_file()), or NULL
unsafe fn notebook_file_page(nb: *mut gtk::GtkNotebook, path: *const c_char) -> *mut gtk::GtkWidget {
    for i in 0..gtk::gtk_notebook_get_n_pages(nb) {
        let page = gtk::gtk_notebook_get_nth_page(nb, i);
        if glib::g_strcmp0(editor_page_file(page), path) == 0 {
            return page;
        }
    }
    null_mut()
}

/// The page opened for path in place of an editor tab (a Jupyter
/// notebook), moved to nb; NULL when there is none
unsafe fn place_file_page(app: *mut AppData, path: *const c_char, nb: *mut gtk::GtkNotebook) -> *mut gtk::GtkWidget {
    let mut page =
        if (*app).notebook.is_null() { null_mut() } else { notebook_file_page((*app).notebook.cast(), path) };
    let nbs = editor_get_all_notebooks(app);
    let mut i = 0;
    while page.is_null() && i < (*nbs).len {
        page = notebook_file_page(*(*nbs).pdata.add(i as usize) as *mut gtk::GtkNotebook, path);
        i += 1;
    }
    glib::g_ptr_array_unref(nbs);
    if !page.is_null() && notebook_file_page(nb, path) != page {
        editor_move_page_to(app, page, nb, -1);
    }
    page
}

struct Restore {
    app: *mut AppData,
    files: *const *const c_char,
    usable: Vec<bool>, // per file: a regular file or a Canvas note now
    n_files: c_uint,
    currents: Vec<*mut gtk::GtkWidget>, // the current page of each notebook
    focused: *mut EditorTab,
}

/// A view of path in nb (an editor notebook or the preview notebook): the
/// file opened and its tab moved there, or a second view of it when it is
/// already open in another editor notebook. NULL when it cannot be edited.
unsafe fn place_view(app: *mut AppData, path: *const c_char, nb: *mut gtk::GtkNotebook) -> *mut EditorTab {
    let open = editor_find_tab(app, path);
    if open.is_null() {
        let name = glib::g_path_get_basename(path);
        editor_open_file(app, name, path);
        glib::g_free(name.cast());
        let tab = editor_find_tab(app, path);
        if !tab.is_null() && (*tab).nb != nb.cast() {
            editor_move_tab_to(app, tab, nb, -1, FALSE); // the notebooks still empty stay
        }
        if !tab.is_null() {
            editor_view_watch_scroll(tab, TRUE); // the layout settles under it
        }
        return tab;
    }
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if (*t).nb == nb.cast() && glib::g_strcmp0((*t).path, (*open).path) == 0 {
            return t; // one view of a file per notebook
        }
        l = (*l).next;
    }
    // The preview notebook has no split views
    if nb.cast() != (*app).notebook {
        editor_add_view(app, open, nb)
    } else {
        null_mut()
    }
}

unsafe fn restore_notebook(r: &mut Restore, node: &TabTreeNode, nb: *mut gtk::GtkNotebook) {
    let mut current: *mut gtk::GtkWidget = null_mut();
    for (i, &index) in node.tabs.iter().enumerate() {
        let is_current = i as c_int == node.current;
        if index == TAB_TREE_TERMINAL {
            #[cfg(have_vte)]
            {
                let vte = terminal_add_tab(r.app, nb);
                if is_current {
                    current = vte;
                }
            }
            continue;
        }
        if index >= r.n_files || !r.usable[index as usize] {
            continue;
        }
        let file = *r.files.add(index as usize);
        if is_web_entry(file) {
            let page = browser_open_in(r.app, file, nb);
            if !page.is_null() && is_current {
                current = page;
            }
            continue;
        }
        if is_canvas_dir(file) {
            let page = place_canvas(r.app, file, nb);
            if !page.is_null() && is_current {
                current = page;
            }
            continue;
        }
        let hook = *PAGE_HOOK.lock().unwrap_or_else(|e| e.into_inner());
        let own = match hook {
            Some(hook) => hook(r.app, file, nb),
            None => null_mut(),
        };
        if !own.is_null() {
            if is_current {
                current = own;
            }
            continue;
        }
        let tab = place_view(r.app, file, nb);
        if !tab.is_null() && is_current {
            current = (*tab).container;
        }
        let other = if tab.is_null() { place_file_page(r.app, file, nb) } else { null_mut() };
        if !other.is_null() && is_current {
            current = other;
        }
        if !tab.is_null() && i as c_int == node.focused {
            r.focused = tab;
        }
    }
    if !current.is_null() {
        r.currents.push(current);
    }
}

unsafe fn restore_tree(r: &mut Restore, node: Option<&TabTreeNode>, nb: *mut gtk::GtkNotebook) {
    let Some(node) = node else { return };
    if node.is_notebook {
        restore_notebook(r, node, nb);
        return;
    }
    let second = editor_notebook_split(r.app, nb, node.vertical as Gboolean);
    if second.is_null() {
        restore_tree(r, node.first.as_deref(), nb);
        restore_tree(r, node.second.as_deref(), nb);
        return;
    }
    let frac = glib::g_malloc(std::mem::size_of::<f64>()) as *mut f64;
    *frac = node.frac;
    gobject::g_object_set_data_full(gtk::gtk_widget_get_parent(second).cast(), PANED_FRAC_KEY.as_ptr(), frac.cast(),
                                    Some(glib::g_free));
    restore_tree(r, node.first.as_deref(), nb);
    restore_tree(r, node.second.as_deref(), second.cast());
}

/// The notebook the dedicated panel starts from
unsafe fn panel_notebook(app: *mut AppData) -> *mut gtk::GtkNotebook {
    if (*app).editor_box.is_null() {
        return null_mut();
    }
    if gtk::gtk_widget_get_first_child((*app).editor_box).is_null() {
        let nb = editor_notebook_new(app);
        gtk::gtk_box_append((*app).editor_box.cast(), nb);
        (*app).editor_notebook = nb;
    }
    let nbs = editor_get_all_notebooks(app);
    let nb = if (*nbs).len > 0 { *(*nbs).pdata as *mut gtk::GtkNotebook } else { null_mut() };
    glib::g_ptr_array_unref(nbs);
    nb
}

/// Diagnostic (LOOKIN_DEBUG_VIEWS=1): state of every editor view some time
/// after a restore
unsafe extern "C" fn dump_views(data: *mut c_void) -> Gboolean {
    let app = data as *mut AppData;
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        l = (*l).next;
        if (*t).view.is_null() {
            continue;
        }
        let v = (*t).view as *mut gtk::GtkTextView;
        let a = gtk::gtk_scrollable_get_vadjustment(v.cast());
        let mut vis: gtk4::gdk::ffi::GdkRectangle = std::mem::zeroed();
        gtk::gtk_text_view_get_visible_rect(v, &mut vis);
        let mut ins: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_mark((*t).buffer, &mut ins, gtk::gtk_text_buffer_get_insert((*t).buffer));
        let (mut y, mut h) = (0, 0);
        gtk::gtk_text_view_get_line_yrange(v, &ins, &mut y, &mut h);
        let scroll = (*t).scroll;
        let text = format!(
            "view {}: mapped={} view={}x{} scroll={}x{} wrap={} lines={} cursor_line={} cursor_y={}+{} \
             vadj(v={:.0} lo={:.0} up={:.0} page={:.0}) visible(y={} h={}) vadj_same_as_scroll={}\n",
            String::from_utf8_lossy(cstr((*t).path).unwrap_or(b"?")),
            gtk::gtk_widget_get_mapped((*t).view),
            gtk::gtk_widget_get_width((*t).view),
            gtk::gtk_widget_get_height((*t).view),
            if scroll.is_null() { -1 } else { gtk::gtk_widget_get_width(scroll) },
            if scroll.is_null() { -1 } else { gtk::gtk_widget_get_height(scroll) },
            gtk::gtk_text_view_get_wrap_mode(v),
            gtk::gtk_text_buffer_get_line_count((*t).buffer),
            gtk::gtk_text_iter_get_line(&ins),
            y,
            h,
            gtk::gtk_adjustment_get_value(a),
            gtk::gtk_adjustment_get_lower(a),
            gtk::gtk_adjustment_get_upper(a),
            gtk::gtk_adjustment_get_page_size(a),
            vis.y,
            vis.height,
            (!scroll.is_null() && a == gtk::gtk_scrolled_window_get_vadjustment(scroll.cast())) as c_int
        );
        let text = crate::glib::cstring(text.as_bytes());
        glib::g_printerr(c"%s".as_ptr(), text.as_ptr());
    }
    glib::g_printerr(c"%s".as_ptr(), c"--\n".as_ptr());
    glib::G_SOURCE_REMOVE
}

/// Reopen files in the current workspace where editor_session_capture()
/// saw them; files missing or not editable are skipped, browser tabs too
/// when built without WebKit.
///
/// # Safety
/// `app` NULL or the application; `files` NULL or a NULL-terminated array;
/// the texts NULL or C strings.
pub unsafe extern "C" fn editor_session_restore(app: *mut AppData, files: *const *const c_char,
                                                preview_tabs: *const c_char, editor_tabs: *const c_char) {
    if app.is_null() || files.is_null() {
        return;
    }
    let n_files = glib::g_strv_length(files as *mut *mut c_char);
    let mut r = Restore { app, files, usable: Vec::new(), n_files, currents: Vec::new(), focused: null_mut() };
    for i in 0..n_files as usize {
        let f = *files.add(i);
        r.usable.push(if is_web_entry(f) {
            browser_available() != 0
        } else {
            glib::g_file_test(f, glib::G_FILE_TEST_IS_REGULAR) != 0 || is_canvas_dir(f)
        });
    }
    let preview = tab_tree_parse(crate::glib::cstr(preview_tabs).unwrap_or_default());
    let panel = tab_tree_parse(crate::glib::cstr(editor_tabs).unwrap_or_default());
    if preview.is_none() && panel.is_none() {
        // Older session files: the files only, opened in order
        for i in 0..n_files as usize {
            let f = *files.add(i);
            if r.usable[i] && !is_canvas_dir(f) && !is_web_entry(f) {
                let name = glib::g_path_get_basename(f);
                editor_open_file(app, name, f);
                glib::g_free(name.cast());
            }
        }
    }
    let first = if panel.is_none() { null_mut() } else { panel_notebook(app) };
    if !first.is_null() {
        restore_tree(&mut r, panel.as_ref(), first);
        editor_remove_empty_notebooks(app);
    }
    if let Some(preview) = preview.as_ref().filter(|_| !(*app).notebook.is_null()) {
        restore_notebook(&mut r, preview, (*app).notebook.cast());
        if preview.current < 0 {
            gtk::gtk_notebook_set_current_page((*app).notebook.cast(), 0); // the preview
        }
    }
    for &page in &r.currents {
        let nb = gtk::gtk_widget_get_ancestor(gtk::gtk_widget_get_parent(page), gtk::gtk_notebook_get_type());
        if !nb.is_null() {
            gtk::gtk_notebook_set_current_page(nb.cast(), gtk::gtk_notebook_page_num(nb.cast(), page));
        }
    }
    if !r.focused.is_null() {
        (*app).last_focused_editor = r.focused; // new files open beside it
    }
    if !glib::g_getenv(c"LOOKIN_DEBUG_VIEWS".as_ptr()).is_null() {
        glib::g_timeout_add(1500, Some(dump_views), app.cast());
        glib::g_timeout_add(5000, Some(dump_views), app.cast());
    }
}
