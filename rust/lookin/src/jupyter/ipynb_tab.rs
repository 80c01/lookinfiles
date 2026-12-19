//! Jupyter notebook tabs of the editor area (see ipynb_tab.rs): the tab, its
//! keys, opening, closing and the workspaces; its cells are in
//! ipynb_tab_cells.rs

use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::vfs::{vfs_file_test, vfs_is_remote, vfs_read};
use crate::editor::editor_notebooks::{editor_add_page, editor_add_page_like_file, editor_add_page_to, editor_page_set_file,
                                      editor_remove_page};
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::gettext::{ntr, tr};
use crate::glib::Gboolean;
use crate::jupyter::ipynb_bar::ipynb_bar_new;
use crate::jupyter::ipynb_complete::{ipynb_complete_key, ipynb_complete_release};
use crate::jupyter::ipynb_doc::*;
use crate::jupyter::ipynb_run::{ipynb_run_advance, ipynb_run_input_row_new, ipynb_run_range, ipynb_run_stop};
use crate::jupyter::ipynb_save::{ipynb_save_may_close, path_display};
use crate::jupyter::ipynb_select::{ipynb_select_count, ipynb_select_drop_deleted, ipynb_select_key};
use crate::jupyter::ipynb_tab_cells::{key_mods, rebuild, stop_keeping_scroll};
use crate::jupyter::ipynb_tab_private::*;
use crate::jupyter::ipynb_tagbar::{ipynb_tagbar_has_focus, ipynb_tagbar_list, ipynb_tagbar_release,
                                   ipynb_tagbar_set_shown, ipynb_tagbar_toggle, ipynb_tagbar_wrap};
use crate::theme::icons::{file_type_image, file_type_image_update};
use crate::theme::theme::theme_add_css_str;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::translate::{from_glib_none, IntoGlib, ToGlibPtr};
use gtk4::prelude::*;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;
use std::rc::Rc;

type Widget = gtk4::ffi::GtkWidget;

const MAX_NOTEBOOK_BYTES: u64 = 64 * 1024 * 1024;
const FILE_TEST_EXISTS: c_int = gtk4::glib::ffi::G_FILE_TEST_EXISTS as c_int;

static CSS_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn ensure_css() {
    if CSS_DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    const CSS: &str = concat!(
            ".ipynb-tab { background-color: @bg_view; }",
            ".ipynb-tab .ipynb-bar { padding: 3px 8px; background-color: @bg_bar;",
            " border-bottom: 1px solid @border; font-size: @size_bar; }",
            ".ipynb-tab .ipynb-bar button { padding: 0 4px; border: none; min-height: 23px; min-width: 18px; }",
            ".ipynb-tab .ipynb-bar label { color: @fg_muted; }",
            ".ipynb-tab .ipynb-bar .ipynb-error { color: @error; }",
            ".ipynb-tab .ipynb-bar.ipynb-statusbar { border-bottom: none; border-top: 1px solid @border; }",
            ".ipynb-tab .ipynb-input { padding: 4px 8px; background-color: @bg_bar;",
            " border-bottom: 1px solid @border; }",
            ".ipynb-tab .ipynb-cells { padding: 12px 16px 48px 16px; }",
            ".ipynb-tab .ipynb-cell { border: 1px solid @border; border-left: 3px solid @border;",
            " border-radius: 4px; background-color: @bg_view; }",
            ".ipynb-tab .ipynb-cell.ipynb-current { border-left-color: @accent; }",
            ".ipynb-tab .ipynb-cell-head { padding: 4px 4px 3px 8px; color: @fg_subtle; }",
            ".ipynb-tab .ipynb-cell-head label { color: @fg_subtle; font-family: @font_code;",
            " font-size: @size_code; }",
            ".ipynb-tab .ipynb-cell-head button { padding: 0 6px; border: none; min-height: 23px; }",
            ".ipynb-tab .ipynb-cell-head label.ipynb-time { color: @fg_muted; font-family: @font_ui;",
            " font-size: @size_bar; }",
            ".ipynb-tab .ipynb-cell-head label.ipynb-run-waiting { color: @fg_faint; }",
            ".ipynb-tab .ipynb-cell-head label.ipynb-run-running { color: @warning; }",
            ".ipynb-tab .ipynb-cell-head label.ipynb-run-ok { color: @success; }",
            ".ipynb-tab .ipynb-cell-head label.ipynb-run-error { color: @error; }",
            ".ipynb-tab .ipynb-cell-actions button { padding: 0 3px; margin: 0 1px; min-width: 18px; }",
            ".ipynb-tab .ipynb-cell-head menubutton label { color: @fg_muted; font-family: @font_ui;",
            " font-size: @size_bar; }",
            ".ipynb-tab .ipynb-source { background-color: @bg_block; }",
            ".ipynb-tab .ipynb-source text { background-color: @bg_block; }",
            ".ipynb-tab .ipynb-rendered, .ipynb-tab .ipynb-rendered text { background-color: @bg_view;",
            " color: @fg_text; }",
            ".ipynb-tab .ipynb-outputs { border-top: 1px solid @border; }",
            ".ipynb-tab .ipynb-output { color: @fg_text; font-family: @font_code; font-size: @size_code; }",
            ".ipynb-tab .ipynb-output.ipynb-error { color: @error; }",
            ".ipynb-tab .ipynb-out-prompt { color: @fg_subtle; font-family: @font_code;",
            " font-size: @size_code; }"
    );
    theme_add_css_str(&crate::glib::cstring(CSS.as_bytes()));
}

// --- The tabs of the application ---

/// The pages of the notebook tabs (app->ipynb_pages), in order
fn page_list(app: *mut AppData) -> Vec<gtk4::Widget> {
    if app.is_null() {
        return Vec::new();
    }
    // SAFETY: the application (step 6: still raw); its array, when made,
    // holds the live pages of the tabs (removed when they are destroyed)
    unsafe {
        let array = (*app).ipynb_pages;
        if array.is_null() {
            return Vec::new();
        }
        crate::glib::ptr_array_items::<Widget>(array.cast()).iter().map(|&w| from_glib_none(w)).collect()
    }
}

/// The tabs of the application, closed ones too
fn tabs(app: *mut AppData) -> Vec<Rc<IpynbTab>> {
    page_list(app).iter().filter_map(tab_of_widget).collect()
}

/// page (a tab's) added to app->ipynb_pages, not held
fn pages_add(app: *mut AppData, page: &gtk4::Widget) {
    // SAFETY: the application (step 6: still raw); the array made once
    unsafe {
        if (*app).ipynb_pages.is_null() {
            (*app).ipynb_pages = gl::g_ptr_array_new().cast();
        }
        gl::g_ptr_array_add((*app).ipynb_pages.cast(), page.as_ptr().cast());
    }
}

fn pages_remove(app: *mut AppData, page: &gtk4::Widget) {
    // SAFETY: the application (step 6: still raw); its array
    unsafe {
        if !app.is_null() && !(*app).ipynb_pages.is_null() {
            gl::g_ptr_array_remove((*app).ipynb_pages.cast(), page.as_ptr().cast());
        }
    }
}

/// The notebook of the editor area (app->notebook)
fn app_notebook(app: *mut AppData) -> Option<gtk4::Notebook> {
    // SAFETY: the application (step 6: still raw); its notebook, NULL or live
    unsafe {
        let nb = (*app).notebook;
        (!nb.is_null()).then(|| from_glib_none(nb.cast::<gtk4::ffi::GtkNotebook>()))
    }
}

/// The tab of a notebook page, or NULL (tests)
///
/// # Safety
/// `root` is NULL or a GObject.
pub unsafe extern "C" fn ipynb_tab_of(root: *mut Widget) -> *mut IpynbTab {
    tab_of_raw(root)
}

/// The notebook holding page, if any
fn notebook_of(page: &gtk4::Widget) -> Option<gtk4::Notebook> {
    let nb = page.parent()?.ancestor(gtk4::Notebook::static_type())?.downcast::<gtk4::Notebook>().ok()?;
    nb.page_num(page).is_some().then_some(nb)
}

/// In the window: a tab of the workspace shown
pub(crate) fn tab_shown(t: &IpynbTab) -> bool {
    let (Some(window), Some(root)) = (t.window(), t.root.widget()) else { return false };
    root.root().is_some_and(|r| r.upcast_ref::<gtk4::Widget>() == window.upcast_ref::<gtk4::Widget>())
}

/// The open tab of the notebook at path (any workspace)
pub fn ipynb_tab_find_path(app: *mut AppData, path: &[u8]) -> Option<Rc<IpynbTab>> {
    tabs(app).into_iter().find(|t| t.closed.get() == 0 && t.path.bytes().as_deref() == Some(path))
}

/// The open tab of the notebook at path (any workspace), or NULL (tests)
///
/// # Safety
/// `app` is the application, `path` NULL or a C string.
pub unsafe extern "C" fn ipynb_tab_find(app: *mut AppData, path: *const c_char) -> *mut IpynbTab {
    match crate::glib::cstr(path).and_then(|p| ipynb_tab_find_path(app, p)) {
        // Owned by its page, alive while the page is
        Some(t) => Rc::as_ptr(&t).cast_mut(),
        None => null_mut(),
    }
}

/// The tab holding the keyboard focus
fn focused_tab(app: *mut AppData) -> Option<Rc<IpynbTab>> {
    let focus = app_window(app).and_then(|w| GtkWindowExt::focus(&w))?;
    page_list(app).into_iter().find(|root| &focus == root || focus.is_ancestor(root)).and_then(|root| tab_of_widget(&root))
}

// --- The status bar ---

pub fn ipynb_tab_set_status(t: &IpynbTab, text: &str, error: bool) {
    t.set_status(text, error);
}

/// The count of cells (and of those selected) and the kernel's name shown
pub fn ipynb_tab_update_info(t: &IpynbTab) {
    let n = t.doc.borrow().n_cells() as c_uint;
    let selected = ipynb_select_count(t);
    let mut cells = crate::glib::printf_u(&ntr("%u cell", "%u cells", n as u64), &[n]);
    if selected > 1 {
        cells = crate::glib::printf_su(&ntr("%s, %u selected", "%s, %u selected", selected as u64), &cells, &[selected]);
    }
    if let Some(info) = t.info.opt() {
        info.set_text(&String::from_utf8_lossy(&cells));
    }
    let kernel = t.doc.borrow().kernel().map(|k| k.to_string_lossy().into_owned());
    if let Some(button) = t.kernel_button.opt() {
        button.set_label(&kernel.unwrap_or_else(|| tr("Choose a Kernel").to_string_lossy().into_owned()));
    }
}

// --- Keys ---

fn key(k: c_int) -> c_uint {
    k as c_uint
}

fn tagbar_has_focus(t: &IpynbTab) -> bool {
    // SAFETY: the tab, alive (borrowed)
    unsafe { ipynb_tagbar_has_focus(t) != 0 }
}

fn tagbar_toggle(t: &IpynbTab) {
    // SAFETY: the tab, alive (borrowed)
    unsafe { ipynb_tagbar_toggle(t) }
}

fn on_key(t: &IpynbTab, ctrl: &gtk4::EventControllerKey, keyval: gtk4::gdk::Key, state: gtk4::gdk::ModifierType) -> bool {
    if t.closed.get() != 0 {
        return false;
    }
    let keyval_raw = keyval.into_glib();
    let mods = key_mods(state.bits());
    // Ctrl+K Ctrl+O: tagbar, as in the editor tabs (from the tagbar too);
    // another key after Ctrl+K does what it does alone
    let is_modifier = ctrl.current_event().and_then(|e| e.downcast::<gtk4::gdk::KeyEvent>().ok()).is_some_and(|e| e.is_modifier());
    if t.chord_k.get() != 0 && is_modifier {
        return false;
    }
    if t.chord_k.get() != 0 {
        t.chord_k.set(0);
        if mods == gdk::GDK_CONTROL_MASK && (keyval_raw == key(gdk::GDK_KEY_o) || keyval_raw == key(gdk::GDK_KEY_O)) {
            tagbar_toggle(t);
            return true;
        }
    } else if mods == gdk::GDK_CONTROL_MASK && (keyval_raw == key(gdk::GDK_KEY_k) || keyval_raw == key(gdk::GDK_KEY_K)) {
        t.chord_k.set(1);
        return true;
    }
    // The tagbar takes its other keys (Alt+Up would move a cell)
    if tagbar_has_focus(t) {
        return false;
    }
    let modifiers = gtk4::gdk::ModifierType::from_bits_truncate(mods);
    if ipynb_complete_key(t, keyval, modifiers) {
        return true;
    }
    if mods == gdk::GDK_CONTROL_MASK && (keyval_raw == key(gdk::GDK_KEY_Up) || keyval_raw == key(gdk::GDK_KEY_Down)) {
        ipynb_select_clear(t);
        ipynb_tab_focus_cell(t, ipynb_fold_step(t, t.current.get(), if keyval_raw == key(gdk::GDK_KEY_Up) { -1 } else { 1 }));
        return true;
    }
    if ipynb_select_key(t, keyval, modifiers) {
        return true;
    }
    let enter = keyval_raw == key(gdk::GDK_KEY_Return) || keyval_raw == key(gdk::GDK_KEY_KP_Enter);
    if enter && (mods == gdk::GDK_SHIFT_MASK || mods == gdk::GDK_CONTROL_MASK) {
        if mods == gdk::GDK_SHIFT_MASK {
            ipynb_run_advance(t);
        } else {
            ipynb_run_range(t, t.current.get());
        }
        return true;
    }
    if enter && mods == (gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK) {
        ipynb_tab_insert_cell(t, t.current.get(), IPYNB_CELL_CODE);
        return true;
    }
    if mods != gdk::GDK_ALT_MASK {
        return false;
    }
    match keyval_raw {
        k if k == key(gdk::GDK_KEY_Up) => {
            ipynb_select_move(t, t.current.get(), -1);
            true
        }
        k if k == key(gdk::GDK_KEY_Down) => {
            ipynb_select_move(t, t.current.get(), 1);
            true
        }
        k if k == key(gdk::GDK_KEY_Return) || k == key(gdk::GDK_KEY_KP_Enter) => {
            ipynb_tab_insert_cell(t, t.current.get().wrapping_add(1), IPYNB_CELL_CODE);
            true
        }
        k if k == key(gdk::GDK_KEY_Delete) || k == key(gdk::GDK_KEY_KP_Delete) => {
            ipynb_select_delete(t, t.current.get());
            true
        }
        _ => false,
    }
}

// --- The tab ---

/// Take the tab out of its notebook, or of the hidden workspace keeping it
fn close_tab(t: &IpynbTab) {
    let app = t.app();
    ipynb_run_stop(t);
    // SAFETY: the tab, alive (borrowed)
    unsafe { ipynb_tagbar_release(t) };
    ipynb_tab_save_now(t);
    t.closed.set(1);
    let Some(root) = t.root.widget() else { return }; // held to the end
    pages_remove(app, &root);
    let nb = notebook_of(&root);
    if nb.is_some() && tab_shown(t) {
        // SAFETY: the application (step 6: still raw), the page held
        unsafe { editor_remove_page(app, root.as_ptr()) };
    } else if let Some(nb) = nb {
        // In the editor panel of a hidden workspace: a notebook left empty
        // goes when the workspace shows again
        nb.remove_page(nb.page_num(&root));
    } else {
        // SAFETY: the application (step 6: still raw); the arrays of its
        // workspaces hold references on their pages
        unsafe {
            for i in 0..(*app).num_workspaces.max(0) as usize {
                let kept = (*app).workspaces[i].ipynb_pages as *mut gl::GPtrArray;
                if !kept.is_null() {
                    gl::g_ptr_array_remove(kept, root.as_ptr().cast());
                }
            }
        }
    }
}

unsafe extern "C" fn on_menu_close(child: *mut Widget, _data: *mut c_void) {
    let child: gtk4::Widget = from_glib_none(child);
    if let Some(t) = tab_of_widget(&child) {
        if t.closed.get() == 0 && ipynb_save_may_close(&t) {
            close_tab(&t);
        }
    }
}

fn on_root_destroy(widget: &gtk4::Widget, t: &IpynbTab) {
    ipynb_run_stop(t);
    ipynb_complete_release(t);
    // SAFETY: the tab, alive (borrowed)
    unsafe { ipynb_tagbar_release(t) };
    // Closed first: its bar and labels may be gone already (a root destroyed
    // after its children), nothing shown
    t.closed.set(1);
    ipynb_tab_save_now(t); // destroyed with its window or workspace: the last changes
    t.rebuild_source.remove();
    pages_remove(t.app(), widget);
}

/// The tab's resources let go (its Drop)
pub(crate) fn tab_free(t: &IpynbTab) {
    t.save_source.remove();
    t.rebuild_source.remove();
    stop_keeping_scroll(t);
    ipynb_select_drop_deleted(t);
}

fn tab_label_new(t: &IpynbTab) -> gtk4::Box {
    let name = t.name.string().unwrap_or_default();
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let image = file_type_image();
    file_type_image_update(&image, &crate::glib::cstring(name.as_bytes()), false);
    bx.append(&image);
    let text = gtk4::Label::new(Some(&name));
    t.label_text.put(&text);
    text.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    text.set_max_width_chars(IPYNB_TAB_MAX_CHARS as c_int);
    // As wide as the name (up to IPYNB_TAB_MAX_CHARS) even when tabs are crowded
    text.set_width_chars(name.chars().count().min(IPYNB_TAB_MAX_CHARS as usize) as c_int);
    bx.append(&text);
    let shown = t.path.string().map(|p| path_display(t.app(), &p));
    bx.set_tooltip_text(shown.as_deref());

    let mclick = gtk4::GestureClick::new();
    mclick.set_button(gdk::GDK_BUTTON_MIDDLE as c_uint);
    let weak = t.weak();
    mclick.connect_released(move |gesture, _, _, _| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        let Some(t) = weak.upgrade() else { return };
        if t.closed.get() == 0 && ipynb_save_may_close(&t) {
            close_tab(&t);
        }
    });
    bx.add_controller(mclick);
    let rclick = gtk4::GestureClick::new();
    rclick.set_button(gdk::GDK_BUTTON_SECONDARY as c_uint);
    let weak = t.weak();
    rclick.connect_pressed(move |gesture, _, _, _| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        let Some(t) = weak.upgrade() else { return };
        if t.closed.get() == 0 {
            // SAFETY: the application (step 6: still raw), the tab's live
            // page and label
            unsafe {
                editor_page_show_context_menu(t.app(), t.root.get(), t.tab_label.get(), Some(on_menu_close), null_mut());
            }
        }
    });
    bx.add_controller(rclick);
    bx
}

/// A new tab editing doc, in no notebook yet: the file at path, or (None)
/// a notebook in memory of folder dir. The page returned holds the tab:
/// keep it until it is in a notebook.
fn tab_new(app: *mut AppData, name: &[u8], path: Option<&[u8]>, dir: &[u8], d: Box<IpynbDoc>) -> (Rc<IpynbTab>, IpynbPage) {
    ensure_css();
    let tab = Rc::new(IpynbTab::new());
    let t = &*tab;
    t.app.set(app);
    t.path.put_bytes(path);
    t.name.put_bytes(Some(name));
    match path {
        Some(path) => t.dir.put_bytes(Some(&crate::glib::dirname(path))),
        None => t.dir.put_bytes(Some(dir)),
    }
    t.doc.put(d);

    let page = IpynbPage::new(tab.clone()); // owns the tab from now on
    page.add_css_class("ipynb-tab");
    page.set_hexpand(true);
    page.set_vexpand(true);

    // SAFETY: the tab being built, alive (held)
    page.append(&unsafe { ipynb_bar_new(t) }); // top: actions, kernel, headings
    page.append(&ipynb_run_input_row_new(t));

    let cells = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    cells.add_css_class("ipynb-cells");
    t.cells_box.put(&cells);
    let scroll = gtk4::ScrolledWindow::new();
    // Cells wider than a narrow pane scroll: the tagbar keeps its place
    scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    scroll.set_child(Some(&cells));
    scroll.set_hexpand(true);
    t.scroll.put(&scroll);
    // SAFETY: the tab being built; a live widget; the GtkPaned returned
    // (floating) owned from here
    let paned: gtk4::Widget = unsafe { from_glib_none(ipynb_tagbar_wrap(t, scroll.upcast_ref::<gtk4::Widget>().to_glib_none().0)) };
    paned.set_vexpand(true);
    page.append(&paned);

    // Status bar (bottom): kernel state, save or run message, cell count
    let status_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    status_bar.add_css_class("ipynb-bar");
    status_bar.add_css_class("ipynb-statusbar");
    status_bar.append(&t.kernel_state.w());
    let status = gtk4::Label::new(None);
    status.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    status.set_xalign(0.0);
    status.set_hexpand(true);
    status_bar.append(&status);
    t.status.put(&status);
    let info = gtk4::Label::new(None);
    info.set_tooltip_text(Some(&tr("Shift+Enter: run the cell and go to the next; Ctrl+Enter: run it; Double-click or Enter: edit a rendered Markdown cell; Ctrl+Up / Ctrl+Down: previous / next cell; Alt+Up / Alt+Down: move the cell; Alt+Enter: new code cell; Alt+Delete: delete the cell; Ctrl+Shift+Up / Ctrl+Shift+Down, Shift+click on a cell's head: select cells; Ctrl+Shift+C / X / V: copy, cut, paste cells; Ctrl+Shift+M: merge cells; Tab after a word or Ctrl+Space: complete it (by the kernel)").to_string_lossy()));
    status_bar.append(&info);
    t.info.put(&info);
    page.append(&status_bar);

    // Capture: the text views would take Ctrl+Up and the Alt keys first
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = t.weak();
    keys.connect_key_pressed(move |ctrl, keyval, _keycode, state| {
        let stop = weak.upgrade().is_some_and(|t| on_key(&t, ctrl, keyval, state));
        if stop { gtk4::glib::Propagation::Stop } else { gtk4::glib::Propagation::Proceed }
    });
    page.add_controller(keys);

    t.tab_label.put(&tab_label_new(t));
    let weak = t.weak();
    page.connect_destroy(move |w| {
        if let Some(t) = weak.upgrade() {
            on_root_destroy(w.upcast_ref(), &t);
        }
    });
    pages_add(app, page.upcast_ref());
    let path = path.map(crate::glib::cstring);
    // SAFETY: the page, alive (held); NULL or a C string
    unsafe { editor_page_set_file(page.upcast_ref::<gtk4::Widget>().to_glib_none().0, path.as_ref().map_or(std::ptr::null(), |p| p.as_ptr())) };

    t.focus_after.set(0);
    rebuild(t);
    // Shown as in a new editor tab (Preferences → Editor)
    // SAFETY: the application (step 6: still raw); the tab, alive (held)
    unsafe { ipynb_tagbar_set_shown(t, (*app).settings.tagbar) };
    t.set_status(
        &if path.is_some() { tr("Saved") } else { tr("Not saved yet (Ctrl+S to choose a file)") }.to_string_lossy(),
        false,
    );
    (tab, page)
}

/// The notebook at path, or None when the tab cannot edit it (too large,
/// not a notebook, nbformat 3); an empty file is a new notebook
fn load(path: &[u8]) -> Option<Box<IpynbDoc>> {
    let text = if vfs_is_remote(path) {
        // Over SFTP (the local folder of a machine stays empty)
        let c = crate::glib::cstring(path);
        let mut size: u64 = 0;
        // SAFETY: a C string, a size location; the bytes taken
        let bytes: gtk4::glib::Bytes = unsafe {
            let b = vfs_read(c.as_ptr(), MAX_NOTEBOOK_BYTES + 1, &mut size, null_mut(), null_mut()) as *mut gl::GBytes;
            if b.is_null() {
                return None;
            }
            gtk4::glib::translate::from_glib_full(b)
        };
        if size > MAX_NOTEBOOK_BYTES || bytes.len() as u64 > MAX_NOTEBOOK_BYTES {
            return None;
        }
        bytes.to_vec()
    } else {
        let p = crate::glib::path_from_bytes(path);
        let meta = std::fs::metadata(&p).ok()?;
        if !meta.is_file() || meta.len() > MAX_NOTEBOOK_BYTES {
            return None;
        }
        std::fs::read(&p).ok()?
    };
    if text.iter().all(|&c| crate::glib::is_space(c)) {
        Some(IpynbDoc::new())
    } else {
        IpynbDoc::parse(&text).ok()
    }
}

/// The page shown in its notebook, and its current cell focused
fn present(t: &IpynbTab) {
    if let Some(root) = t.root.widget() {
        if let Some(nb) = notebook_of(&root) {
            nb.set_current_page(nb.page_num(&root));
        }
    }
}

/// Open the notebook at full in a tab (FALSE: not a notebook the tab can
/// edit, open it as text)
///
/// # Safety
/// `app` is NULL or the application, `name` and `full` NULL or C strings.
pub unsafe extern "C" fn ipynb_tab_open(app: *mut AppData, name: *const c_char, full: *const c_char,
                                        dedicated: Gboolean) -> Gboolean {
    let Some(full) = crate::glib::cstr(full) else { return 0 };
    if app.is_null() || (*app).notebook.is_null() {
        return 0;
    }
    if !full.to_ascii_lowercase().ends_with(b".ipynb") {
        return 0;
    }

    let mut t = ipynb_tab_find_path(app, full);
    if let Some(open) = t.as_ref().filter(|t| !tab_shown(t)) {
        // Open in another workspace: it moves to this one
        close_tab(open);
        t = None;
    }
    let t = match t {
        Some(t) => t,
        None => {
            let Some(d) = load(full) else {
                return 0; // edited as text
            };
            let base = match crate::glib::cstr(name) {
                Some(name) => name.to_vec(),
                None => crate::glib::basename(full).to_vec(),
            };
            let (t, page) = tab_new(app, &base, Some(full), b"", d);
            let (root, label) = (page.upcast_ref::<gtk4::Widget>().to_glib_none().0, t.tab_label.get());
            if dedicated != 0 {
                editor_add_page(app, root, label);
            } else {
                editor_add_page_like_file(app, root, label);
            }
            t
        }
    };
    present(&t);
    ipynb_tab_focus_cell(&t, t.current.get());
    1
}

/// A new notebook in memory, in the notebook nb
///
/// # Safety
/// `app` is NULL or the application, `nb` NULL or a GtkNotebook.
pub unsafe extern "C" fn ipynb_tab_new_untitled(app: *mut AppData, nb: *mut gtk4::ffi::GtkNotebook) {
    if app.is_null() || nb.is_null() {
        return;
    }
    let dir = match crate::glib::cstr((*app).base_dir) {
        Some(d) => d.to_vec(),
        None => crate::glib::path_bytes(&gtk4::glib::home_dir()).into_owned(),
    };
    // Named as Jupyter names them: the first name no tab and no file has
    let open = tabs(app);
    let mut n: c_uint = 0;
    let name = loop {
        let name = if n == 0 { "Untitled.ipynb".to_string() } else { format!("Untitled{n}.ipynb") };
        let path = crate::glib::build_filename(&dir, name.as_bytes());
        let taken = vfs_file_test(&path, FILE_TEST_EXISTS)
            || open.iter().any(|o| o.closed.get() == 0 && o.name.bytes().as_deref() == Some(name.as_bytes()));
        if !taken {
            break name;
        }
        n = n.wrapping_add(1);
    };
    let (t, page) = tab_new(app, name.as_bytes(), None, &dir, IpynbDoc::new());
    editor_add_page_to(app, nb, page.upcast_ref::<gtk4::Widget>().to_glib_none().0, t.tab_label.get());
    ipynb_tab_focus_cell(&t, 0);
}

/// Ctrl+S in a notebook tab: FALSE when the focus is not in one
///
/// # Safety
/// `app` is NULL or the application.
pub unsafe extern "C" fn ipynb_tab_save_focused(app: *mut AppData) -> Gboolean {
    let Some(t) = (if app.is_null() { None } else { focused_tab(app) }).filter(|t| t.closed.get() == 0) else {
        return 0;
    };
    if t.path.is_none() {
        ipynb_save_as(&t);
        return 1;
    }
    if t.dirty.get() == 0 {
        // Nothing new: written again all the same, as editors do
        t.dirty.set(1);
    }
    ipynb_tab_save_now(&t);
    1
}

/// # Safety
/// `app` is NULL or the application.
pub unsafe extern "C" fn ipynb_tab_save_all(app: *mut AppData) {
    for t in tabs(app) {
        if t.closed.get() == 0 {
            ipynb_tab_save_now(&t);
        }
    }
}

/// # Safety
/// `app` is NULL or the application.
pub unsafe extern "C" fn ipynb_tab_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return 0;
    }
    let mut t = focused_tab(app);
    if t.is_none() {
        // Else the current page of the preview notebook
        t = app_notebook(app)
            .and_then(|nb| nb.nth_page(nb.current_page()))
            .and_then(|page| tab_of_widget(&page))
            .filter(|t| t.root.widget().is_some_and(|r| r.is_mapped()));
    }
    let Some(t) = t.filter(|t| t.closed.get() == 0) else { return 0 };
    if ipynb_save_may_close(&t) {
        close_tab(&t);
    }
    1
}

unsafe extern "C" fn object_unref(data: *mut c_void) {
    gobject::g_object_unref(data.cast());
}

/// # Safety
/// `app` is NULL or the application, `ws` NULL or a workspace.
pub unsafe extern "C" fn ipynb_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let Some(nb) = app_notebook(app) else { return };
    let mut i = nb.n_pages() as c_int - 1;
    while i >= 0 {
        if let Some(page) = nb.nth_page(Some(i as u32)).filter(|p| tab_of_widget(p).is_some()) {
            if (*ws).ipynb_pages.is_null() {
                (*ws).ipynb_pages = gl::g_ptr_array_new_with_free_func(Some(object_unref)).cast();
            }
            // The workspace keeps a reference on the page
            gl::g_ptr_array_insert((*ws).ipynb_pages.cast(), 0, gobject::g_object_ref(page.as_ptr().cast()).cast());
            nb.remove_page(Some(i as u32));
        }
        i -= 1;
    }
}

/// # Safety
/// `app` is NULL or the application, `ws` NULL or a workspace.
pub unsafe extern "C" fn ipynb_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).ipynb_pages.is_null() {
        return;
    }
    let Some(nb) = app_notebook(app) else { return };
    let kept = (*ws).ipynb_pages;
    for &root in crate::glib::ptr_array_items::<Widget>(kept.cast()) {
        let root: gtk4::Widget = from_glib_none(root);
        let Some(t) = tab_of_widget(&root) else { continue };
        nb.append_page(&root, t.tab_label.opt().as_ref());
        nb.set_tab_reorderable(&root, true);
        nb.set_tab_detachable(&root, true);
    }
    gl::g_ptr_array_unref(kept.cast());
    (*ws).ipynb_pages = null_mut();
}

/// # Safety
/// `app` is NULL or the application, `ws` NULL or a workspace.
pub unsafe extern "C" fn ipynb_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    // Its tabs close with it: every change saved first
    ipynb_tab_save_all(app);
    let cur = (*app).current_ws;
    if cur >= 0 && cur < (*app).num_workspaces && ws == std::ptr::addr_of_mut!((*app).workspaces[cur as usize]) {
        ipynb_tab_workspace_hidden(app, ws);
    }
    if !(*ws).ipynb_pages.is_null() {
        gl::g_ptr_array_unref((*ws).ipynb_pages.cast());
        (*ws).ipynb_pages = null_mut();
    }
}

/// # Safety
/// `app` is NULL or the application.
pub unsafe extern "C" fn ipynb_tab_set_tagbar_shown(app: *mut AppData, shown: Gboolean) {
    for t in tabs(app) {
        if t.closed.get() == 0 {
            ipynb_tagbar_set_shown(&t, shown);
        }
    }
}

/// # Safety
/// `page` is NULL or a widget.
pub unsafe extern "C" fn ipynb_tab_tagbar_list(page: *mut Widget) -> *mut Widget {
    if page.is_null() {
        return null_mut();
    }
    let page: gtk4::Widget = from_glib_none(page);
    match tab_of_widget(&page) {
        Some(t) if t.closed.get() == 0 => ipynb_tagbar_list(&t),
        _ => null_mut(),
    }
}
