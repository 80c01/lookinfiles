//! ipynb_tab (ipynb_tab.rs and ipynb_tab_cells.rs): notebook tabs in a
//! window made by hand (an AppData with the preview notebook and an editor
//! panel, hidden while empty; the real editor notebooks place the pages).
//! Opening (not a notebook, not JSON, empty, the same file again, a name
//! given), the cells built (prompts, Markdown rendered, the cell with the
//! focus), shown again after a run, rendered or edited, typed in, inserted;
//! the tab's keys (Alt+Enter, Alt+Delete, Ctrl+Down, Ctrl+K Ctrl+O); new
//! notebooks named as Jupyter does; the workspaces; the tagbars; saving and
//! closing. Needs a display.

use lookin::core::app_types::app_static;
use gtk4::glib::object::ObjectType as _;
use crate::support::display::no_display;
use crate::support::ipynb_test_tab::{gtk_str, spin, take_calls, IPYNB_TEST_DOC};
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use gio::ffi as gi;
use glib::ffi as gl;
use glib::gobject_ffi as go;
use gtk4::gdk::ffi as gd;
use gtk4::ffi as g;
use lookin::core::app_types::AppData;
use lookin::editor::editor_notebooks::editor_page_is_movable;
use lookin::jupyter::ipynb_tab::*;
use lookin::jupyter::ipynb_tab_cells::{ipynb_tab_focus_cell, ipynb_tab_insert_cell, ipynb_tab_refresh_cell, ipynb_tab_refresh_time, ipynb_tab_render_cell};
use lookin::jupyter::ipynb_tab_private::IpynbTab;
use lookin::jupyter::ipynb_tagbar::ipynb_tagbar_shown;
use crate::support::dialog::app_dialog_window_overlay_new;
use std::cell::{Cell, RefCell};
use std::ffi::{c_uint, c_void};
use std::path::PathBuf;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "ipynb_tab",
    display: true,
    cases: &[("open", open), ("cells", cells), ("keys", keys), ("untitled", untitled), ("save", save)],
    ..Suite::BASE
};

// IpynbCellType of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::{IPYNB_CELL_CODE, IPYNB_CELL_MARKDOWN};

thread_local! {
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static WIN: Cell<*mut g::GtkWidget> = const { Cell::new(null_mut()) };
    static FOLDER: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn app() -> *mut AppData {
    APP.get()
}

fn folder() -> PathBuf {
    FOLDER.with_borrow(|f| f.clone().expect("folder"))
}

fn is_a(w: *mut c_void, t: glib::ffi::GType) -> bool {
    // SAFETY: a live instance
    unsafe { go::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

/// The notebook holding child as a page, or NULL
unsafe fn page_notebook(child: *mut g::GtkWidget) -> *mut g::GtkNotebook {
    unsafe {
        let parent = g::gtk_widget_get_parent(child);
        let nb = if parent.is_null() { null_mut() } else { g::gtk_widget_get_ancestor(parent, g::gtk_notebook_get_type()) };
        if !nb.is_null() && g::gtk_notebook_page_num(nb.cast(), child) >= 0 {
            nb.cast()
        } else {
            null_mut()
        }
    }
}

/// t's page is the current, movable page of nb (the real editor notebooks)
unsafe fn assert_page_in(t: *mut IpynbTab, nb: *mut g::GtkNotebook) {
    unsafe {
        assert!(!nb.is_null());
        assert!(page_notebook((*t).root.get()) == nb);
        assert_eq!(g::gtk_notebook_get_current_page(nb), g::gtk_notebook_page_num(nb, (*t).root.get()));
        assert!(editor_page_is_movable((*t).root.get()) != 0);
    }
}

fn assert_calls(expected: &str) {
    assert_eq!(take_calls(), expected);
}

fn file_in(name: &str) -> String {
    folder().join(name).to_str().unwrap().to_string()
}

fn write_file(name: &str, text: &str) {
    std::fs::write(file_in(name), text).unwrap();
}

unsafe fn setup() {
    setenv("LANGUAGE", "C");
    FOLDER.set(Some(tmp_dir("test-ipynb-tab-XXXXXX")));
    write_file("doc.ipynb", IPYNB_TEST_DOC);
    write_file("bad.ipynb", "{not json");
    write_file("empty.ipynb", " \n");
    write_file("text.txt", "text");
    write_file("notebook.json", IPYNB_TEST_DOC);
    unsafe {
        let app = crate::support::app::app_new();
        APP.set(app);
        let dir = cstr(folder().to_str().unwrap());
        (*app).base_dir.set(lookin::glib::take(gl::g_strdup(dir.as_ptr())).as_deref());
        (*app).editor_tagbar_width.set(180);
        (*app).num_workspaces.set(2);
        let win = g::gtk_window_new();
        WIN.set(win);
        g::gtk_window_set_default_size(win.cast(), 800, 600);
        (*app).window.set_ptr(win.cast());
        crate::support::app::with_notebook(app);
        // (its tabs left empty warn under Xvfb: GtkGizmo's min height -3)
        g::gtk_notebook_set_show_tabs((*app).notebook.ptr().cast(), 0);
        (*app).editor_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0));
        g::gtk_widget_set_visible((*app).editor_box.ptr(), 0);
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_box_append(bx.cast(), (*app).notebook.ptr());
        g::gtk_box_append(bx.cast(), (*app).editor_box.ptr());
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(bx));
        g::gtk_window_present(win.cast());
    }
    spin(30);
}

fn teardown() {
    // SAFETY: the window of the case
    unsafe { g::gtk_window_destroy(WIN.get().cast()) };
    spin(30);
    take_calls();
    // (the folder holds files only)
    let _ = std::fs::remove_dir_all(folder());
    FOLDER.set(None);
    // app kept: a timer may still hold it
}

fn open_file(name: &str, given: Option<&str>, dedicated: bool, expect: bool) -> *mut IpynbTab {
    let path = cstr(&file_in(name));
    let given = given.map(cstr);
    // SAFETY: the case's AppData; C strings
    let t = unsafe {
        assert_eq!(ipynb_tab_open(app_static(app()), given.as_ref().map_or(std::ptr::null(), |g| g.as_ptr()), path.as_ptr(), dedicated.into()) != 0, expect);
        ipynb_tab_find(app_static(app()), path.as_ptr())
    };
    spin(50);
    t
}

/// The In [n] prompt of the cell at index, None without one
unsafe fn prompt_of(t: *mut IpynbTab, i: c_uint) -> Option<String> {
    unsafe { (*t).views.parts(i).and_then(|p| p.prompt).map(|l| l.text().to_string()) }
}

/// The run time label of the cell at index
unsafe fn time_of(t: *mut IpynbTab, i: c_uint) -> *mut g::GtkWidget {
    unsafe { (*t).views.parts(i).and_then(|p| p.time).map_or(std::ptr::null_mut(), |l| glib::object::ObjectType::as_ptr(&l).cast()) }
}

unsafe fn view_of(t: *mut IpynbTab, i: c_uint) -> *mut g::GtkWidget {
    unsafe {
        assert!(i < (*t).views.len());
        (*t).views.raw(i as usize)
    }
}

unsafe fn rendered_of(t: *mut IpynbTab, i: c_uint) -> *mut g::GtkWidget {
    unsafe { (*t).views.parts(i).and_then(|p| p.rendered).map_or(std::ptr::null_mut(), |r| glib::object::ObjectType::as_ptr(&r).cast()) }
}

unsafe fn send_key(w: *mut g::GtkWidget, capture: bool, keyval: i32, mods: gd::GdkModifierType) -> bool {
    unsafe {
        let list = g::gtk_widget_observe_controllers(w);
        let mut ctrl: *mut g::GtkEventController = null_mut();
        let mut i = 0;
        while ctrl.is_null() && i < gi::g_list_model_get_n_items(list) {
            let c = gi::g_list_model_get_item(list, i) as *mut g::GtkEventController;
            if is_a(c.cast(), g::gtk_event_controller_key_get_type())
                && (g::gtk_event_controller_get_propagation_phase(c) == g::GTK_PHASE_CAPTURE) == capture
            {
                ctrl = c;
            }
            go::g_object_unref(c.cast());
            i += 1;
        }
        go::g_object_unref(list.cast());
        assert!(!ctrl.is_null());
        let mut taken: gl::gboolean = 0;
        go::g_signal_emit_by_name(ctrl.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, mods, &mut taken as *mut gl::gboolean);
        taken != 0
    }
}

fn label<'a>(w: *mut g::GtkWidget) -> Option<&'a str> {
    // SAFETY: a live label
    gtk_str(unsafe { g::gtk_label_get_text(w.cast()) })
}

fn visible(w: *mut g::GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn has_class(w: *mut g::GtkWidget, c: &std::ffi::CStr) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_has_css_class(w, c.as_ptr()) != 0 }
}

fn has_focus(w: *mut g::GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_has_focus(w) != 0 }
}

unsafe fn n_pages(nb: *mut g::GtkWidget) -> i32 {
    unsafe { g::gtk_notebook_get_n_pages(nb.cast()) }
}

unsafe fn key_of(t: *mut IpynbTab, i: c_uint) -> *mut c_void {
    unsafe { (*t).doc.borrow().cell_key(i) as usize as *mut c_void }
}

fn open() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; the AppData and tabs of the case
    unsafe {
        setup();
        let app = app();
        // Not a notebook (even holding one), not JSON: edited as text
        open_file("text.txt", None, false, false);
        open_file("notebook.json", None, false, false);
        open_file("bad.ipynb", None, false, false);
        let missing = cstr(&file_in("missing.ipynb"));
        assert_eq!(ipynb_tab_open(app_static(app), std::ptr::null(), missing.as_ptr(), 0), 0);
        assert_calls("");
        assert_eq!(n_pages((*app).notebook.ptr()), 0);
        // A notebook: its cells, in a page like a file's
        let t = open_file("doc.ipynb", None, false, true);
        assert!(!t.is_null());
        assert_calls("");
        assert_page_in(t, (*app).notebook.ptr().cast()); // the editor panel is hidden
        assert!(ipynb_tab_of(g::gtk_notebook_get_nth_page((*app).notebook.ptr().cast(), 0)) == t);
        assert_eq!((*t).views.len(), 4);
        assert_eq!(label((*t).status.get()), Some("Saved"));
        assert_eq!(label((*t).info.get()), Some("4 cells"));
        assert_eq!(label((*t).label_text.get()), Some("doc.ipynb"));
        let path = file_in("doc.ipynb");
        assert_eq!(gtk_str(g::gtk_widget_get_tooltip_text((*t).tab_label.get())), Some(path.as_str()));
        assert_eq!(borrowed((*t).path.get()), Some(path.as_str()));
        assert_eq!(borrowed((*t).dir.get()), folder().to_str());
        assert_eq!(prompt_of(t, 1).as_deref(), Some("In [3]:"));
        assert_eq!(prompt_of(t, 3).as_deref(), Some("In [ ]:"));
        assert!(prompt_of(t, 0).is_none());
        // Markdown rendered, its source hidden; the first cell current
        assert!(visible(rendered_of(t, 0)));
        assert!(!visible(view_of(t, 0)));
        assert!(rendered_of(t, 1).is_null());
        assert_eq!((*t).current.get(), 0);
        assert!(has_class(g::gtk_widget_get_parent(view_of(t, 0)), c"ipynb-current"));
        assert!(!has_class(g::gtk_widget_get_parent(view_of(t, 1)), c"ipynb-current"));
        // Opened again: the same tab
        let p = cstr(&path);
        assert!(ipynb_tab_open(app_static(app), std::ptr::null(), p.as_ptr(), 1) != 0);
        spin(20);
        assert_calls("");
        assert_eq!(n_pages((*app).notebook.ptr()), 1);
        // A blank file: a new notebook; the name given, a page of its own
        let e = open_file("empty.ipynb", Some("Given.ipynb"), true, true);
        assert!(!e.is_null());
        assert_calls("");
        assert_page_in(e, (*app).editor_notebook.ptr().cast()); // in the editor panel, then shown
        assert!(g::gtk_widget_get_parent((*app).editor_notebook.ptr()) == (*app).editor_box.ptr());
        assert!(visible((*app).editor_box.ptr()));
        assert!((*app).editor_dedicated.get());
        assert_eq!((*e).views.len(), 1); // one empty code cell
        assert_eq!(label((*e).info.get()), Some("1 cell"));
        assert_eq!(n_pages((*app).notebook.ptr()), 1);
        // Another one like a file: now the editor panel shows, there
        write_file("empty2.ipynb", "");
        let e2 = open_file("empty2.ipynb", None, false, true);
        assert_page_in(e2, (*app).editor_notebook.ptr().cast());
        assert_eq!(n_pages((*app).editor_notebook.ptr()), 2);
        assert_eq!((*app).ipynb_pages.len(), 3);
    }
    teardown();
}

fn cells() {
    if no_display() {
        return;
    }
    // SAFETY: as in open()
    unsafe {
        setup();
        let t = open_file("doc.ipynb", None, false, true);
        // Shown again after a run: count, running
        (*t).doc.borrow_mut().set_execution_count(3, 7);
        ipynb_tab_refresh_cell(&*t, 3);
        assert_eq!(prompt_of(t, 3).as_deref(), Some("In [7]:"));
        (*t).running.add(key_of(t, 3) as usize as u32);
        ipynb_tab_refresh_cell(&*t, 3);
        assert_eq!(prompt_of(t, 3).as_deref(), Some("In [*]:"));
        let time = time_of(t, 3);
        assert!(visible(time));
        assert_eq!(label(time), Some("waiting"));
        assert!(has_class(time, c"ipynb-run-waiting"));
        (*t).running.clear();
        ipynb_tab_refresh_time(&*t, 3);
        assert!(!visible(time));
        assert!(!has_class(time, c"ipynb-run-waiting"));
        ipynb_tab_refresh_cell(&*t, 9); // out of range: nothing
        // Enter on a rendered cell: its source, focused; rendered again
        assert!(send_key(rendered_of(t, 2), false, gd::GDK_KEY_Return, 0));
        assert!(visible(view_of(t, 2)));
        assert!(!visible(rendered_of(t, 2)));
        assert!((*t).editing.contains(key_of(t, 2) as usize as u32));
        spin(30);
        assert!(has_focus(view_of(t, 2)));
        assert_eq!((*t).current.get(), 2);
        assert!(!send_key(rendered_of(t, 2), false, gd::GDK_KEY_a, 0));
        ipynb_tab_render_cell(&*t, 2);
        assert!(!visible(view_of(t, 2)));
        assert!(visible(rendered_of(t, 2)));
        assert_eq!((*t).editing.len() as u32, 0);
        // Typing: the notebook changed
        let b = g::gtk_text_view_get_buffer(view_of(t, 3).cast());
        let mut start: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_start_iter(b, &mut start);
        g::gtk_text_buffer_insert(b, &mut start, c"z = 3\n".as_ptr(), -1);
        assert_eq!(Some(String::from_utf8((*t).doc.borrow().source(3)).unwrap()).as_deref(), Some("z = 3\nx = 1\ny = 2"));
        assert!((*t).dirty.get() != 0);
        assert_eq!(label((*t).status.get()), Some("Modified"));
        // A cell inserted: built again once idle, the new cell current
        ipynb_tab_insert_cell(&*t, 1, IPYNB_CELL_MARKDOWN as i32);
        assert_eq!(((*t).doc.borrow().n_cells() as u32), 5);
        assert_ne!((*t).rebuild_source.get(), 0);
        assert_eq!((*t).views.len(), 4);
        spin(60);
        assert_eq!((*t).rebuild_source.get(), 0);
        assert_eq!((*t).views.len(), 5);
        assert_eq!((*t).current.get(), 1);
        assert_eq!(label((*t).info.get()), Some("5 cells"));
        // An empty Markdown cell stays as its source
        assert!(visible(view_of(t, 1)));
        assert!(!visible(rendered_of(t, 1)));
        assert!(has_focus(view_of(t, 1)));
        // focus_cell: past the last, the last
        ipynb_tab_focus_cell(&*t, 99);
        spin(30);
        assert!(has_focus(view_of(t, 4)));
        assert_eq!((*t).current.get(), 4);
    }
    teardown();
}

fn keys() {
    if no_display() {
        return;
    }
    // SAFETY: as in open()
    unsafe {
        setup();
        let t = open_file("doc.ipynb", None, false, true);
        ipynb_tab_focus_cell(&*t, 1);
        spin(30);
        // Alt+Enter: a code cell below
        assert!(send_key((*t).root.get(), true, gd::GDK_KEY_Return, gd::GDK_ALT_MASK));
        spin(60);
        assert_eq!((*t).views.len(), 5);
        assert_eq!((*t).doc.borrow().cell_type(2), (IPYNB_CELL_CODE as i32));
        assert_eq!((*t).current.get(), 2);
        // Alt+Shift+Enter: above
        assert!(send_key((*t).root.get(), true, gd::GDK_KEY_KP_Enter, gd::GDK_ALT_MASK | gd::GDK_SHIFT_MASK));
        spin(60);
        assert_eq!((*t).views.len(), 6);
        assert_eq!((*t).current.get(), 2);
        // Alt+Delete: the cell goes
        assert!(send_key((*t).root.get(), true, gd::GDK_KEY_Delete, gd::GDK_ALT_MASK));
        spin(60);
        assert_eq!((*t).views.len(), 5);
        // Ctrl+Down: the next cell
        ipynb_tab_focus_cell(&*t, 0);
        spin(30);
        assert!(send_key((*t).root.get(), true, gd::GDK_KEY_Down, gd::GDK_CONTROL_MASK));
        spin(30);
        assert_eq!((*t).current.get(), 1);
        // Ctrl+K Ctrl+O: the headings; Ctrl+K then another key: that key
        assert_eq!(ipynb_tagbar_shown(&*t), 0);
        assert!(send_key((*t).root.get(), true, gd::GDK_KEY_k, gd::GDK_CONTROL_MASK));
        assert!((*t).chord_k.get() != 0);
        assert!(send_key((*t).root.get(), true, gd::GDK_KEY_O, gd::GDK_CONTROL_MASK));
        assert_eq!((*t).chord_k.get(), 0);
        assert!(ipynb_tagbar_shown(&*t) != 0);
        assert!(send_key((*t).root.get(), true, gd::GDK_KEY_K, gd::GDK_CONTROL_MASK));
        assert!(!send_key((*t).root.get(), true, gd::GDK_KEY_x, 0));
        assert_eq!((*t).chord_k.get(), 0);
        assert!(ipynb_tagbar_shown(&*t) != 0);
        // Other keys go on; a closed tab takes none
        assert!(!send_key((*t).root.get(), true, gd::GDK_KEY_a, gd::GDK_ALT_MASK));
        (*t).closed.set(1);
        assert!(!send_key((*t).root.get(), true, gd::GDK_KEY_Return, gd::GDK_ALT_MASK));
        (*t).closed.set(0);
    }
    teardown();
}

unsafe fn tab_at(nb: *mut g::GtkNotebook, i: i32) -> *mut IpynbTab {
    unsafe { ipynb_tab_of(g::gtk_notebook_get_nth_page(nb, i)) }
}

fn untitled() {
    if no_display() {
        return;
    }
    // SAFETY: as in open()
    unsafe {
        setup();
        let app = app();
        let nb: *mut g::GtkNotebook = (*app).notebook.ptr().cast();
        ipynb_tab_new_untitled(app_static(app), nb);
        ipynb_tab_new_untitled(app_static(app), nb);
        write_file("Untitled2.ipynb", "");
        ipynb_tab_new_untitled(app_static(app), nb);
        spin(30);
        assert_calls("");
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 3);
        let names = ["Untitled.ipynb", "Untitled1.ipynb", "Untitled3.ipynb"];
        for (i, name) in names.iter().enumerate() {
            let u = tab_at(nb, i as i32);
            assert_eq!(borrowed((*u).name.get()), Some(*name));
            assert!(editor_page_is_movable((*u).root.get()) != 0);
        }
        assert_eq!(g::gtk_notebook_get_current_page(nb), 2);
        assert!(!visible((*app).editor_box.ptr())); // the preview notebook's: no panel
        let t = tab_at(nb, 0);
        assert!((*t).path.get().is_null());
        assert_eq!(borrowed((*t).dir.get()), folder().to_str());
        assert_eq!(label((*t).status.get()), Some("Not saved yet (Ctrl+S to choose a file)"));
        assert!(g::gtk_widget_get_tooltip_text((*t).tab_label.get()).is_null());
        assert_eq!((*t).views.len(), 1);
        // Workspaces: the tabs kept while another shows
        let ws = std::ptr::addr_of_mut!((*app).workspaces[0]);
        ipynb_tab_workspace_hidden(app_static(app), &*ws);
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 0);
        assert_eq!((*ws).ipynb_pages.len(), 3);
        assert!(ipynb_tab_of((*ws).ipynb_pages.snapshot()[0].as_ptr().cast()) == t);
        ipynb_tab_workspace_shown(app_static(app), &*ws);
        assert!((*ws).ipynb_pages.is_empty());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 3);
        assert!(tab_at(nb, 0) == t);
        // The tagbars
        ipynb_tab_set_tagbar_shown(app_static(app), 1);
        assert!(ipynb_tagbar_shown(&*t) != 0);
        assert!(!ipynb_tab_tagbar_list((*t).root.get()).is_null());
        assert!(ipynb_tab_tagbar_list((*app).notebook.ptr()).is_null());
        ipynb_tab_set_tagbar_shown(app_static(app), 0);
        assert_eq!(ipynb_tagbar_shown(&*t), 0);
        // Closing the page shown (nothing to save)
        g::gtk_notebook_set_current_page(nb, 1);
        spin(30);
        assert!(ipynb_tab_close_shown(app_static(app)) != 0);
        assert_calls("");
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 2);
        assert_eq!(borrowed((*tab_at(nb, 0)).name.get()), Some("Untitled.ipynb"));
        assert_eq!(borrowed((*tab_at(nb, 1)).name.get()), Some("Untitled3.ipynb"));
        assert_eq!((*app).ipynb_pages.len(), 2);
        // A workspace removed: its tabs go
        ipynb_tab_workspace_removed(app_static(app), &*ws);
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 0);
        assert!((*ws).ipynb_pages.is_empty());
        spin(30);
        assert_eq!((*app).ipynb_pages.len(), 0);
        assert_eq!(ipynb_tab_close_shown(app_static(app)), 0);
    }
    teardown();
}

fn save() {
    if no_display() {
        return;
    }
    // SAFETY: as in open()
    unsafe {
        setup();
        let app = app();
        let t = open_file("doc.ipynb", None, false, true);
        assert_calls("");
        assert_page_in(t, (*app).notebook.ptr().cast());
        // No focus in a tab: not this one's Ctrl+S
        g::gtk_root_set_focus(WIN.get().cast(), null_mut());
        assert_eq!(ipynb_tab_save_focused(app_static(app)), 0);
        let b = g::gtk_text_view_get_buffer(view_of(t, 3).cast());
        g::gtk_text_buffer_set_text(b, c"saved = 1".as_ptr(), -1);
        assert!((*t).dirty.get() != 0);
        g::gtk_widget_grab_focus(view_of(t, 3));
        spin(30);
        assert!(ipynb_tab_save_focused(app_static(app)) != 0);
        assert_eq!((*t).dirty.get(), 0);
        assert_eq!(label((*t).status.get()), Some("Saved"));
        let path = file_in("doc.ipynb");
        assert!(std::fs::read_to_string(&path).unwrap().contains("saved = 1"));
        // save_all: every tab's changes
        g::gtk_text_buffer_set_text(b, c"again = 2".as_ptr(), -1);
        ipynb_tab_save_all(app_static(app));
        assert_eq!((*t).dirty.get(), 0);
        assert!(std::fs::read_to_string(&path).unwrap().contains("again = 2"));
        // Closed with the focus in it: gone, found no more
        assert!(ipynb_tab_close_shown(app_static(app)) != 0);
        assert_calls("");
        let p = cstr(&path);
        assert!(ipynb_tab_find(app_static(app), p.as_ptr()).is_null());
        assert_eq!(n_pages((*app).notebook.ptr()), 0);
    }
    teardown();
}
