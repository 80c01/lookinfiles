//! Jupyter notebook tabs of the editor area (see ipynb_tab.rs): the tab, its
//! keys, opening, closing and the workspaces; its cells are in
//! ipynb_tab_cells.rs
//!
//! Written on the C API of GTK, as the C was.

use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::editor::editor_notebooks::{editor_add_page, editor_add_page_like_file, editor_add_page_to, editor_page_set_file, editor_remove_page};
use crate::core::remote_path::remote_path_display;
use crate::core::vfs::vfs_is_remote;
use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::vfs::{vfs_file_test, vfs_read};
use crate::gettext::{ntr, tr_static};
use crate::glib::{g_strdup_printf, Gboolean};
use crate::jupyter::ipynb_bar::ipynb_bar_new;
use crate::jupyter::ipynb_complete::{ipynb_complete_key, ipynb_complete_release};
use crate::jupyter::ipynb_doc::*;
use crate::jupyter::ipynb_run::{ipynb_run_advance, ipynb_run_input_row_new, ipynb_run_range, ipynb_run_stop};
use crate::jupyter::ipynb_save::ipynb_save_may_close;
use crate::jupyter::ipynb_select::{ipynb_select_count, ipynb_select_drop_deleted, ipynb_select_key};
use crate::jupyter::ipynb_tab_cells::{key_mods, rebuild, stop_keeping_scroll};
use crate::jupyter::ipynb_tab_private::*;
use crate::jupyter::ipynb_tagbar::{ipynb_tagbar_has_focus, ipynb_tagbar_list, ipynb_tagbar_release,
                                   ipynb_tagbar_set_shown, ipynb_tagbar_toggle, ipynb_tagbar_wrap};
use crate::theme::icons::{file_type_image_new, file_type_image_set};
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;

const MAX_NOTEBOOK_BYTES: u64 = 64 * 1024 * 1024;
const FILE_TEST_EXISTS: c_int = gtk4::glib::ffi::G_FILE_TEST_EXISTS as c_int;

static CSS_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

unsafe fn ensure_css() {
    if CSS_DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    theme_add_css(
        concat!(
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
            " font-size: @size_code; }\0"
        )
        .as_ptr()
        .cast(),
    );
}

unsafe fn doc(t: *mut IpynbTab) -> *mut IpynbDoc {
    (*t).doc.get().cast()
}

unsafe fn pages(app: *mut AppData) -> *mut gl::GPtrArray {
    (*app).ipynb_pages.cast()
}

unsafe fn page_at(array: *mut gl::GPtrArray, i: c_uint) -> *mut Widget {
    *(*array).pdata.add(i as usize) as *mut Widget
}

/// The tab of a notebook page, or NULL
///
/// # Safety
/// `root` is NULL or a GObject.
pub unsafe extern "C" fn ipynb_tab_of(root: *mut Widget) -> *mut IpynbTab {
    tab_of_raw(root)
}

/// The notebook holding page, or NULL
unsafe fn notebook_of(page: *mut Widget) -> *mut gtk::GtkNotebook {
    let parent = gtk::gtk_widget_get_parent(page);
    let nb = if parent.is_null() { null_mut() } else { gtk::gtk_widget_get_ancestor(parent, gtk::gtk_notebook_get_type()) };
    if !nb.is_null() && gtk::gtk_notebook_page_num(nb.cast(), page) >= 0 {
        nb.cast()
    } else {
        null_mut()
    }
}

/// In the window: a tab of the workspace shown
pub(crate) unsafe fn tab_shown(t: *mut IpynbTab) -> bool {
    let window = (*(*t).app.get()).window;
    !window.is_null() && gtk::gtk_widget_get_root((*t).root.get()) == window.cast()
}

/// The open tab of the notebook at path (any workspace), or NULL
///
/// # Safety
/// `app` is the application, `path` NULL or a C string.
pub unsafe extern "C" fn ipynb_tab_find(app: *mut AppData, path: *const c_char) -> *mut IpynbTab {
    let array = pages(app);
    let mut i = 0;
    while !array.is_null() && i < (*array).len {
        let t = ipynb_tab_of(page_at(array, i));
        if !t.is_null() && (*t).closed.get() == 0 && !(*t).path.get().is_null() && gl::g_strcmp0((*t).path.get(), path) == 0 {
            return t;
        }
        i += 1;
    }
    null_mut()
}

/// The tab holding the keyboard focus, or NULL
unsafe fn focused_tab(app: *mut AppData) -> *mut IpynbTab {
    let f = if (*app).window.is_null() { null_mut() } else { gtk::gtk_window_get_focus((*app).window) };
    let array = pages(app);
    let mut i = 0;
    while !f.is_null() && !array.is_null() && i < (*array).len {
        let root = page_at(array, i);
        if f == root || gtk::gtk_widget_is_ancestor(f, root) != 0 {
            return ipynb_tab_of(root);
        }
        i += 1;
    }
    null_mut()
}

// --- Saving ---

/// # Safety
/// `t` is a notebook tab, `text` a C string.
pub unsafe extern "C" fn ipynb_tab_set_status(t: *mut IpynbTab, text: *const c_char, error: Gboolean) {
    gtk::gtk_label_set_text((*t).status.get().cast(), text);
    if error != 0 {
        gtk::gtk_widget_add_css_class((*t).status.get(), c"ipynb-error".as_ptr());
    } else {
        gtk::gtk_widget_remove_css_class((*t).status.get(), c"ipynb-error".as_ptr());
    }
}

/// # Safety
/// `t` is a notebook tab.
pub unsafe extern "C" fn ipynb_tab_update_info(t: *mut IpynbTab) {
    let n = ipynb_doc_n_cells(doc(t));
    let selected = ipynb_select_count(t);
    let mut cells = g_strdup_printf(ntr("%u cell", "%u cells", n as u64).as_ptr(), n);
    if selected > 1 {
        let both = g_strdup_printf(ntr("%s, %u selected", "%s, %u selected", selected as u64).as_ptr(), cells, selected);
        gl::g_free(cells.cast());
        cells = both;
    }
    gtk::gtk_label_set_text((*t).info.get().cast(), cells);
    gl::g_free(cells.cast());
    let kernel = ipynb_doc_kernel(doc(t));
    gtk::gtk_menu_button_set_label(
        (*t).kernel_button.get().cast(),
        if kernel.is_null() { tr_static("Choose a Kernel") } else { kernel },
    );
}

// --- Keys ---

fn key(k: c_int) -> c_uint {
    k as c_uint
}

unsafe extern "C" fn on_key(ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                            state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let t = data as *mut IpynbTab;
    if (*t).closed.get() != 0 {
        return 0;
    }
    let mods = key_mods(state);
    // Ctrl+K Ctrl+O: tagbar, as in the editor tabs (from the tagbar too);
    // another key after Ctrl+K does what it does alone
    let event = gtk::gtk_event_controller_get_current_event(ctrl.cast());
    if (*t).chord_k.get() != 0 && !event.is_null() && gdk::gdk_key_event_is_modifier(event.cast()) != 0 {
        return 0;
    }
    if (*t).chord_k.get() != 0 {
        (*t).chord_k.set(0);
        if mods == gdk::GDK_CONTROL_MASK && (keyval == key(gdk::GDK_KEY_o) || keyval == key(gdk::GDK_KEY_O)) {
            ipynb_tagbar_toggle(t);
            return 1;
        }
    } else if mods == gdk::GDK_CONTROL_MASK && (keyval == key(gdk::GDK_KEY_k) || keyval == key(gdk::GDK_KEY_K)) {
        (*t).chord_k.set(1);
        return 1;
    }
    // The tagbar takes its other keys (Alt+Up would move a cell)
    if ipynb_tagbar_has_focus(t) != 0 {
        return 0;
    }
    if ipynb_complete_key(t, keyval, mods) != 0 {
        return 1;
    }
    if mods == gdk::GDK_CONTROL_MASK && (keyval == key(gdk::GDK_KEY_Up) || keyval == key(gdk::GDK_KEY_Down)) {
        ipynb_select_clear(t);
        ipynb_tab_focus_cell(t, ipynb_fold_step(t, (*t).current.get(), if keyval == key(gdk::GDK_KEY_Up) { -1 } else { 1 }));
        return 1;
    }
    if ipynb_select_key(t, keyval, mods) != 0 {
        return 1;
    }
    let enter = keyval == key(gdk::GDK_KEY_Return) || keyval == key(gdk::GDK_KEY_KP_Enter);
    if enter && (mods == gdk::GDK_SHIFT_MASK || mods == gdk::GDK_CONTROL_MASK) {
        if mods == gdk::GDK_SHIFT_MASK {
            ipynb_run_advance(t);
        } else {
            ipynb_run_range(t, (*t).current.get());
        }
        return 1;
    }
    if enter && mods == (gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK) {
        ipynb_tab_insert_cell(t, (*t).current.get(), IPYNB_CELL_CODE);
        return 1;
    }
    if mods != gdk::GDK_ALT_MASK {
        return 0;
    }
    match keyval {
        k if k == key(gdk::GDK_KEY_Up) => {
            ipynb_select_move(t, (*t).current.get(), -1);
            1
        }
        k if k == key(gdk::GDK_KEY_Down) => {
            ipynb_select_move(t, (*t).current.get(), 1);
            1
        }
        k if k == key(gdk::GDK_KEY_Return) || k == key(gdk::GDK_KEY_KP_Enter) => {
            ipynb_tab_insert_cell(t, (*t).current.get().wrapping_add(1), IPYNB_CELL_CODE);
            1
        }
        k if k == key(gdk::GDK_KEY_Delete) || k == key(gdk::GDK_KEY_KP_Delete) => {
            ipynb_select_delete(t, (*t).current.get());
            1
        }
        _ => 0,
    }
}

// --- The tab ---

/// Take the tab out of its notebook, or of the hidden workspace keeping it
unsafe fn close_tab(t: *mut IpynbTab) {
    let app = (*t).app.get();
    ipynb_run_stop(t);
    ipynb_tagbar_release(t);
    ipynb_tab_save_now(t);
    (*t).closed.set(1);
    let root = gobject::g_object_ref((*t).root.get().cast()) as *mut Widget;
    if !pages(app).is_null() {
        gl::g_ptr_array_remove(pages(app), root.cast());
    }
    let nb = notebook_of(root);
    if !nb.is_null() && tab_shown(t) {
        editor_remove_page(app, root);
    } else if !nb.is_null() {
        // In the editor panel of a hidden workspace: a notebook left empty
        // goes when the workspace shows again
        gtk::gtk_notebook_remove_page(nb, gtk::gtk_notebook_page_num(nb, root));
    } else {
        for i in 0..(*app).num_workspaces.max(0) as usize {
            let kept = (*app).workspaces[i].ipynb_pages as *mut gl::GPtrArray;
            if !kept.is_null() {
                gl::g_ptr_array_remove(kept, root.cast());
            }
        }
    }
    gobject::g_object_unref(root.cast());
}

unsafe extern "C" fn on_label_middle_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: c_double,
                                           _y: c_double, data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    let t = data as *mut IpynbTab;
    if (*t).closed.get() == 0 && ipynb_save_may_close(t) != 0 {
        close_tab(t);
    }
}

unsafe extern "C" fn on_menu_close(child: *mut Widget, _data: *mut c_void) {
    let t = ipynb_tab_of(child);
    if !t.is_null() && (*t).closed.get() == 0 && ipynb_save_may_close(t) != 0 {
        close_tab(t);
    }
}

/// The tab menu, as for an editor tab: move, close
unsafe extern "C" fn on_label_right_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: c_double,
                                          _y: c_double, data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    let t = data as *mut IpynbTab;
    if (*t).closed.get() == 0 {
        editor_page_show_context_menu((*t).app.get(), (*t).root.get(), (*t).tab_label.get(), Some(on_menu_close), null_mut());
    }
}

unsafe fn on_root_destroy(widget: *mut Widget, t: *mut IpynbTab) {
    ipynb_run_stop(t);
    ipynb_complete_release(t);
    ipynb_tagbar_release(t);
    // Closed first: its bar and labels may be gone already (a root destroyed
    // after its children), nothing shown
    (*t).closed.set(1);
    ipynb_tab_save_now(t); // destroyed with its window or workspace: the last changes
    if (*t).rebuild_source.get() != 0 {
        gl::g_source_remove((*t).rebuild_source.get());
        (*t).rebuild_source.set(0);
    }
    if !pages((*t).app.get()).is_null() {
        gl::g_ptr_array_remove(pages((*t).app.get()), widget.cast());
    }
}

/// The tab's raw resources freed (its Drop)
pub(crate) unsafe fn tab_free(t: *mut IpynbTab) {
    if (*t).save_source.get() != 0 {
        gl::g_source_remove((*t).save_source.get());
    }
    if (*t).rebuild_source.get() != 0 {
        gl::g_source_remove((*t).rebuild_source.get());
    }
    stop_keeping_scroll(t);
    if !(*t).tab_label.get().is_null() {
        gobject::g_object_unref((*t).tab_label.get().cast());
        (*t).tab_label.set(null_mut());
    }
    ipynb_select_drop_deleted(t);
    gl::g_ptr_array_unref((*t).deleted.get().cast());
    ipynb_doc_free(doc(t));
    gl::g_ptr_array_unref((*t).views.get().cast());
    gl::g_hash_table_unref((*t).running.get());
    gl::g_hash_table_unref((*t).editing.get());
    if !(*t).stale.get().is_null() {
        gl::g_hash_table_unref((*t).stale.get());
    }
    for s in [(*t).path.get(), (*t).name.get(), (*t).dir.get(), (*t).kernel_host.get(), (*t).kernel_python.get(), (*t).kernel_env.get(), (*t).kernel_error.get(),
              (*t).kernel_details.get()] {
        gl::g_free(s.cast());
    }
}

unsafe fn tab_label_new(t: *mut IpynbTab) -> *mut Widget {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    let image = file_type_image_new();
    file_type_image_set(image, (*t).name.get(), 0);
    gtk::gtk_box_append(bx.cast(), image);
    let text = gtk::gtk_label_new((*t).name.get());
    (*t).label_text.set(text);
    gtk::gtk_label_set_ellipsize(text.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_max_width_chars(text.cast(), IPYNB_TAB_MAX_CHARS as c_int);
    // As wide as the name (up to IPYNB_TAB_MAX_CHARS) even when tabs are crowded
    let chars = gl::g_utf8_strlen((*t).name.get(), -1).min(IPYNB_TAB_MAX_CHARS as std::ffi::c_long);
    gtk::gtk_label_set_width_chars(text.cast(), chars as c_int);
    gtk::gtk_box_append(bx.cast(), text);
    let shown = if (*t).path.get().is_null() { null_mut() } else { remote_path_display((*t).app.get(), (*t).path.get()) };
    gtk::gtk_widget_set_tooltip_text(bx, shown);
    gl::g_free(shown.cast());

    type Pressed = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, c_double, c_double, *mut c_void);
    let mclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(mclick.cast(), gdk::GDK_BUTTON_MIDDLE as c_uint);
    connect(mclick.cast(), c"released", on_label_middle_click as Pressed, t.cast());
    gtk::gtk_widget_add_controller(bx, mclick.cast());
    let rclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(rclick.cast(), gdk::GDK_BUTTON_SECONDARY as c_uint);
    connect(rclick.cast(), c"pressed", on_label_right_click as Pressed, t.cast());
    gtk::gtk_widget_add_controller(bx, rclick.cast());
    gobject::g_object_ref_sink(bx.cast()).cast()
}

/// A new tab editing doc (taken), in no notebook yet: the file at path, or
/// (NULL) a notebook in memory of folder dir
unsafe fn tab_new(app: *mut AppData, name: *const c_char, path: *const c_char, dir: *const c_char,
                  d: *mut IpynbDoc) -> *mut IpynbTab {
    ensure_css();
    let tab = std::rc::Rc::new(IpynbTab::new());
    let t = std::rc::Rc::as_ptr(&tab) as *mut IpynbTab;
    (*t).app.set(app);
    (*t).path.set(gl::g_strdup(path));
    (*t).name.set(gl::g_strdup(name));
    (*t).dir.set(if !path.is_null() { gl::g_path_get_dirname(path) } else { gl::g_strdup(dir) });
    (*t).doc.set(d.cast());
    (*t).views.set(gl::g_ptr_array_new().cast());
    (*t).deleted.set(gl::g_ptr_array_new().cast());
    (*t).running.set(gl::g_hash_table_new(None, None));
    (*t).editing.set(gl::g_hash_table_new(None, None));

    let weak = std::rc::Rc::downgrade(&tab);
    let root = ipynb_page_new_floating(tab); // owns the tab from now on
    gtk::gtk_widget_add_css_class(root, c"ipynb-tab".as_ptr());
    gtk::gtk_widget_set_hexpand(root, 1);
    gtk::gtk_widget_set_vexpand(root, 1);

    gtk::gtk_box_append(root.cast(), gtk4::glib::prelude::ObjectType::as_ptr(&ipynb_bar_new(t)).cast()); // top: actions, kernel, headings
    gtk::gtk_box_append(root.cast(), ipynb_run_input_row_new(t));

    (*t).cells_box.set(gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 10));
    gtk::gtk_widget_add_css_class((*t).cells_box.get(), c"ipynb-cells".as_ptr());
    let scroll = gtk::gtk_scrolled_window_new();
    // Cells wider than a narrow pane scroll: the tagbar keeps its place
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), (*t).cells_box.get());
    gtk::gtk_widget_set_hexpand(scroll, 1);
    (*t).scroll.set(scroll);
    let paned = ipynb_tagbar_wrap(t, scroll);
    gtk::gtk_widget_set_vexpand(paned, 1);
    gtk::gtk_box_append(root.cast(), paned);

    // Status bar (bottom): kernel state, save or run message, cell count
    let status_bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    gtk::gtk_widget_add_css_class(status_bar, c"ipynb-bar".as_ptr());
    gtk::gtk_widget_add_css_class(status_bar, c"ipynb-statusbar".as_ptr());
    gtk::gtk_box_append(status_bar.cast(), (*t).kernel_state.get());
    (*t).status.set(gtk::gtk_label_new(null()));
    gtk::gtk_label_set_ellipsize((*t).status.get().cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_xalign((*t).status.get().cast(), 0.0);
    gtk::gtk_widget_set_hexpand((*t).status.get(), 1);
    gtk::gtk_box_append(status_bar.cast(), (*t).status.get());
    (*t).info.set(gtk::gtk_label_new(null()));
    gtk::gtk_widget_set_tooltip_text((*t).info.get(), tr_static("Shift+Enter: run the cell and go to the next; Ctrl+Enter: run it; Double-click or Enter: edit a rendered Markdown cell; Ctrl+Up / Ctrl+Down: previous / next cell; Alt+Up / Alt+Down: move the cell; Alt+Enter: new code cell; Alt+Delete: delete the cell; Ctrl+Shift+Up / Ctrl+Shift+Down, Shift+click on a cell's head: select cells; Ctrl+Shift+C / X / V: copy, cut, paste cells; Ctrl+Shift+M: merge cells; Tab after a word or Ctrl+Space: complete it (by the kernel)"));
    gtk::gtk_box_append(status_bar.cast(), (*t).info.get());
    gtk::gtk_box_append(root.cast(), status_bar);

    // Capture: the text views would take Ctrl+Up and the Alt keys first
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    type KeyPressed =
        unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType, *mut c_void) -> Gboolean;
    connect(keys.cast(), c"key-pressed", on_key as KeyPressed, t.cast());
    gtk::gtk_widget_add_controller(root, keys);

    (*t).tab_label.set(tab_label_new(t));
    {
        // SAFETY: the page just made, floating: borrowed
        let page: gtk4::glib::translate::Borrowed<gtk4::Widget> = gtk4::glib::translate::from_glib_borrow(root);
        gtk4::prelude::WidgetExt::connect_destroy(&*page, move |w| {
            if let Some(t) = weak.upgrade() {
                // SAFETY: the tab is alive (upgraded) and w its page
                unsafe { on_root_destroy(gtk4::glib::translate::ToGlibPtr::to_glib_none(w).0, std::rc::Rc::as_ptr(&t) as *mut IpynbTab) };
            }
        });
    }
    if (*app).ipynb_pages.is_null() {
        (*app).ipynb_pages = gl::g_ptr_array_new().cast();
    }
    gl::g_ptr_array_add(pages(app), root.cast());
    editor_page_set_file(root, path);

    (*t).focus_after.set(0);
    rebuild(t);
    // Shown as in a new editor tab (Preferences → Editor)
    ipynb_tagbar_set_shown(t, (*app).settings.tagbar);
    ipynb_tab_set_status(
        t,
        if !path.is_null() { tr_static("Saved") } else { tr_static("Not saved yet (Ctrl+S to choose a file)") },
        0,
    );
    t
}

/// The notebook at path, or NULL when the tab cannot edit it (too large,
/// not a notebook, nbformat 3); an empty file is a new notebook
unsafe fn load(path: *const c_char) -> *mut IpynbDoc {
    let mut text: *mut c_char = null_mut();
    let mut len: usize = 0;
    if vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()) {
        // Over SFTP (the local folder of a machine stays empty)
        let mut size: u64 = 0;
        let bytes = vfs_read(path, MAX_NOTEBOOK_BYTES + 1, &mut size, null_mut(), null_mut()) as *mut gl::GBytes;
        if bytes.is_null() {
            return null_mut();
        }
        if size > MAX_NOTEBOOK_BYTES || gl::g_bytes_get_size(bytes) as u64 > MAX_NOTEBOOK_BYTES {
            gl::g_bytes_unref(bytes);
            return null_mut();
        }
        text = gl::g_bytes_unref_to_data(bytes, &mut len).cast();
    } else {
        let mut st: libc::stat = std::mem::zeroed();
        if libc::stat(path, &mut st) != 0
            || (st.st_mode as u32 & libc::S_IFMT as u32) != libc::S_IFREG as u32
            || st.st_size as u64 > MAX_NOTEBOOK_BYTES
        {
            return null_mut();
        }
        if gl::g_file_get_contents(path, (&mut text as *mut *mut c_char).cast(), &mut len, null_mut()) == 0 {
            return null_mut();
        }
    }
    let bytes = std::slice::from_raw_parts(text as *const u8, len);
    let blank = bytes.iter().all(|&c| crate::glib::is_space(c));
    let d = if blank { ipynb_doc_new() } else { ipynb_doc_parse(text, len, null_mut()) };
    gl::g_free(text.cast());
    d
}

/// Open the notebook at full in a tab (FALSE: not a notebook the tab can
/// edit, open it as text)
///
/// # Safety
/// `app` is NULL or the application, `name` and `full` NULL or C strings.
pub unsafe extern "C" fn ipynb_tab_open(app: *mut AppData, name: *const c_char, full: *const c_char,
                                        dedicated: Gboolean) -> Gboolean {
    if app.is_null() || full.is_null() || (*app).notebook.is_null() {
        return 0;
    }
    let lower = gl::g_ascii_strdown(full, -1);
    let notebook = gl::g_str_has_suffix(lower, c".ipynb".as_ptr()) != 0;
    gl::g_free(lower.cast());
    if !notebook {
        return 0;
    }

    let mut t = ipynb_tab_find(app, full);
    if !t.is_null() && !tab_shown(t) {
        // Open in another workspace: it moves to this one
        close_tab(t);
        t = null_mut();
    }
    if t.is_null() {
        let d = load(full);
        if d.is_null() {
            return 0; // edited as text
        }
        let base = if !name.is_null() { gl::g_strdup(name) } else { gl::g_path_get_basename(full) };
        t = tab_new(app, base, full, null(), d);
        gl::g_free(base.cast());
        if dedicated != 0 {
            editor_add_page(app, (*t).root.get(), (*t).tab_label.get());
        } else {
            editor_add_page_like_file(app, (*t).root.get(), (*t).tab_label.get());
        }
    }
    let nb = notebook_of((*t).root.get());
    if !nb.is_null() {
        gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, (*t).root.get()));
    }
    ipynb_tab_focus_cell(t, (*t).current.get());
    1
}

/// A new notebook in memory, in the notebook nb
///
/// # Safety
/// `app` is NULL or the application, `nb` NULL or a GtkNotebook.
pub unsafe extern "C" fn ipynb_tab_new_untitled(app: *mut AppData, nb: *mut gtk::GtkNotebook) {
    if app.is_null() || nb.is_null() {
        return;
    }
    let dir = if !(*app).base_dir.is_null() { (*app).base_dir as *const c_char } else { gl::g_get_home_dir() };
    // Named as Jupyter names them: the first name no tab and no file has
    let mut name: *mut c_char = null_mut();
    let mut n: c_uint = 0;
    while name.is_null() {
        name = if n == 0 {
            gl::g_strdup(c"Untitled.ipynb".as_ptr())
        } else {
            g_strdup_printf(c"Untitled%u.ipynb".as_ptr(), n)
        };
        let path = gl::g_build_filename(dir, name, null::<c_char>());
        let mut taken = vfs_file_test(crate::glib::cstr(path).unwrap_or_default(), FILE_TEST_EXISTS);
        let array = pages(app);
        let mut i = 0;
        while !taken && !array.is_null() && i < (*array).len {
            let o = ipynb_tab_of(page_at(array, i));
            taken = !o.is_null() && (*o).closed.get() == 0 && gl::g_strcmp0((*o).name.get(), name) == 0;
            i += 1;
        }
        gl::g_free(path.cast());
        if taken {
            gl::g_free(name.cast());
            name = null_mut();
        }
        n = n.wrapping_add(1);
    }
    let t = tab_new(app, name, null(), dir, ipynb_doc_new());
    gl::g_free(name.cast());
    editor_add_page_to(app, nb, (*t).root.get(), (*t).tab_label.get());
    ipynb_tab_focus_cell(t, 0);
}

/// Ctrl+S in a notebook tab: FALSE when the focus is not in one
///
/// # Safety
/// `app` is NULL or the application.
pub unsafe extern "C" fn ipynb_tab_save_focused(app: *mut AppData) -> Gboolean {
    let t = if app.is_null() { null_mut() } else { focused_tab(app) };
    if t.is_null() || (*t).closed.get() != 0 {
        return 0;
    }
    if (*t).path.get().is_null() {
        ipynb_save_as(t);
        return 1;
    }
    if (*t).dirty.get() == 0 {
        // Nothing new: written again all the same, as editors do
        (*t).dirty.set(1);
    }
    ipynb_tab_save_now(t);
    1
}

/// # Safety
/// `app` is NULL or the application.
pub unsafe extern "C" fn ipynb_tab_save_all(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let mut i = 0;
    while !pages(app).is_null() && i < (*pages(app)).len {
        let t = ipynb_tab_of(page_at(pages(app), i));
        if !t.is_null() && (*t).closed.get() == 0 {
            ipynb_tab_save_now(t);
        }
        i += 1;
    }
}

/// # Safety
/// `app` is NULL or the application.
pub unsafe extern "C" fn ipynb_tab_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return 0;
    }
    let mut t = focused_tab(app);
    if t.is_null() && !(*app).notebook.is_null() {
        // Else the current page of the preview notebook
        let nb = (*app).notebook as *mut gtk::GtkNotebook;
        let cur = gtk::gtk_notebook_get_current_page(nb);
        t = if cur >= 0 { ipynb_tab_of(gtk::gtk_notebook_get_nth_page(nb, cur)) } else { null_mut() };
        if !t.is_null() && gtk::gtk_widget_get_mapped((*t).root.get()) == 0 {
            t = null_mut();
        }
    }
    if t.is_null() || (*t).closed.get() != 0 {
        return 0;
    }
    if ipynb_save_may_close(t) != 0 {
        close_tab(t);
    }
    1
}

unsafe extern "C" fn object_unref(data: *mut c_void) {
    gobject::g_object_unref(data.cast());
}

/// # Safety
/// `app` is NULL or the application, `ws` NULL or a workspace.
pub unsafe extern "C" fn ipynb_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb = (*app).notebook as *mut gtk::GtkNotebook;
    let mut i = gtk::gtk_notebook_get_n_pages(nb) - 1;
    while i >= 0 {
        let page = gtk::gtk_notebook_get_nth_page(nb, i);
        if !ipynb_tab_of(page).is_null() {
            if (*ws).ipynb_pages.is_null() {
                (*ws).ipynb_pages = gl::g_ptr_array_new_with_free_func(Some(object_unref)).cast();
            }
            gl::g_ptr_array_insert((*ws).ipynb_pages.cast(), 0, gobject::g_object_ref(page.cast()).cast());
            gtk::gtk_notebook_remove_page(nb, i);
        }
        i -= 1;
    }
}

/// # Safety
/// `app` is NULL or the application, `ws` NULL or a workspace.
pub unsafe extern "C" fn ipynb_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).ipynb_pages.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb = (*app).notebook as *mut gtk::GtkNotebook;
    let kept = (*ws).ipynb_pages as *mut gl::GPtrArray;
    for i in 0..(*kept).len {
        let root = page_at(kept, i);
        let t = ipynb_tab_of(root);
        if t.is_null() {
            continue;
        }
        gtk::gtk_notebook_append_page(nb, root, (*t).tab_label.get());
        gtk::gtk_notebook_set_tab_reorderable(nb, root, 1);
        gtk::gtk_notebook_set_tab_detachable(nb, root, 1);
    }
    gl::g_ptr_array_unref(kept);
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
    if app.is_null() {
        return;
    }
    let mut i = 0;
    while !pages(app).is_null() && i < (*pages(app)).len {
        let t = ipynb_tab_of(page_at(pages(app), i));
        if !t.is_null() && (*t).closed.get() == 0 {
            ipynb_tagbar_set_shown(t, shown);
        }
        i += 1;
    }
}

/// # Safety
/// `page` is NULL or a widget.
pub unsafe extern "C" fn ipynb_tab_tagbar_list(page: *mut Widget) -> *mut Widget {
    let t = if page.is_null() { null_mut() } else { ipynb_tab_of(page) };
    if !t.is_null() && (*t).closed.get() == 0 {
        ipynb_tagbar_list(t)
    } else {
        null_mut()
    }
}
