//! Terminal panes: notebooks of terminal tabs, split by GtkPaned, and the
//! workspaces' boxes of them (a part of terminal.rs)
//!
//! Each workspace's term_box holds one terminal notebook, or a tree of
//! GtkPaned whose leaves are terminal notebooks. Their tabs (one terminal
//! each) are reordered and dragged between notebooks with the mouse (see
//! tab_drop.h); a drop near a page edge splits that notebook.

use super::*;

unsafe fn collect_notebooks(widget: *mut Widget, out: *mut CPtrArray) {
    if widget.is_null() {
        return;
    }
    if is_a(widget, gtk::gtk_notebook_get_type()) {
        gffi::g_ptr_array_add(out, widget.cast());
        return;
    }
    if is_a(widget, gtk::gtk_paned_get_type()) {
        collect_notebooks(gtk::gtk_paned_get_start_child(widget.cast()), out);
        collect_notebooks(gtk::gtk_paned_get_end_child(widget.cast()), out);
        return;
    }
    if is_a(widget, gtk::gtk_box_get_type()) {
        let mut c = gtk::gtk_widget_get_first_child(widget);
        while !c.is_null() {
            collect_notebooks(c, out);
            c = gtk::gtk_widget_get_next_sibling(c);
        }
    }
}

/// Every terminal under box (a workspace's term_box): notebooks in tree
/// order, tabs in order
unsafe fn panes_in(box_: *mut Widget) -> *mut CPtrArray {
    let nbs = gffi::g_ptr_array_new();
    collect_notebooks(box_, nbs);
    let panes = gffi::g_ptr_array_new();
    for i in 0..(*nbs).len {
        let nb = index(nbs, i) as *mut Notebook;
        for p in 0..gtk::gtk_notebook_get_n_pages(nb) {
            gffi::g_ptr_array_add(panes, gtk::gtk_notebook_get_nth_page(nb, p).cast());
        }
    }
    gffi::g_ptr_array_unref(nbs);
    panes
}

/// Every terminal of the shown workspace's panes, in order
#[no_mangle]
pub unsafe extern "C" fn term_all_panes(app: *mut AppData) -> *mut CPtrArray {
    panes_in(cur_box(app))
}

/// The terminal shown by each notebook (its current tab)
#[no_mangle]
pub unsafe extern "C" fn term_visible_panes(app: *mut AppData) -> *mut CPtrArray {
    let nbs = gffi::g_ptr_array_new();
    collect_notebooks(cur_box(app), nbs);
    let panes = gffi::g_ptr_array_new();
    for i in 0..(*nbs).len {
        let nb = index(nbs, i) as *mut Notebook;
        let cur = gtk::gtk_notebook_get_current_page(nb);
        if cur >= 0 && gtk::gtk_widget_get_visible(nb.cast()) != 0 {
            gffi::g_ptr_array_add(panes, gtk::gtk_notebook_get_nth_page(nb, cur).cast());
        }
    }
    gffi::g_ptr_array_unref(nbs);
    panes
}

/// The terminal notebook holding vte as a page, or NULL
#[no_mangle]
pub unsafe extern "C" fn term_notebook_of(vte: *mut Widget) -> *mut Notebook {
    let parent = gtk::gtk_widget_get_parent(vte);
    let nb = if parent.is_null() { null_mut() } else { gtk::gtk_widget_get_ancestor(parent, gtk::gtk_notebook_get_type()) };
    if !nb.is_null() && gtk::gtk_notebook_page_num(nb.cast(), vte) >= 0 {
        return nb.cast();
    }
    null_mut()
}

/// The workspace term_box w is in, or NULL
unsafe fn term_root_box(app: *mut AppData, mut w: *mut Widget) -> *mut Widget {
    while !w.is_null() {
        let parent = gtk::gtk_widget_get_parent(w);
        if !parent.is_null() && parent == term_stack(app) {
            return w;
        }
        w = parent;
    }
    null_mut()
}

/// Tab label: the title the shell sets (xterm title), else "Terminal"
unsafe fn term_update_tab_label(term: *mut VteTerminal) {
    let nb = term_notebook_of(term.cast());
    let label = if nb.is_null() { null_mut() } else { gtk::gtk_notebook_get_tab_label(nb, term.cast()) };
    if label.is_null() || !is_a(label, gtk::gtk_label_get_type()) {
        return;
    }
    let title = match termprop_string() {
        Some(get) => get(term, VTE_PROPERTY_ID_XTERM_TITLE, null_mut()),
        None => null(),
    };
    let text = if !title.is_null() && *title != 0 {
        gffi::g_utf8_make_valid(title, -1)
    } else {
        gffi::g_strdup(c"Terminal".as_ptr())
    };
    gtk::gtk_label_set_text(label.cast(), text);
    gtk::gtk_widget_set_tooltip_text(label, text);
    gffi::g_free(text.cast());
}

unsafe extern "C" fn on_term_title_changed(term: *mut VteTerminal, _prop: *const c_char, _data: *mut c_void) {
    term_update_tab_label(term);
}

unsafe fn term_tab_label_new() -> *mut Widget {
    let label = gtk::gtk_label_new(c"Terminal".as_ptr());
    gtk::gtk_label_set_ellipsize(label.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_width_chars(label.cast(), 12); // minimum width when tabs are crowded
    gtk::gtk_label_set_max_width_chars(label.cast(), 24);
    label
}

/// Put vte in nb at pos (-1: append) as the current tab; label NULL: a new one
#[no_mangle]
pub unsafe extern "C" fn term_notebook_add(nb: *mut Notebook, vte: *mut Widget, label: *mut Widget, pos: c_int) {
    let label = if label.is_null() { term_tab_label_new() } else { label };
    let page = if pos < 0 {
        gtk::gtk_notebook_append_page(nb, vte, label)
    } else {
        gtk::gtk_notebook_insert_page(nb, vte, label, pos)
    };
    gtk::gtk_notebook_set_tab_reorderable(nb, vte, TRUE);
    gtk::gtk_notebook_set_tab_detachable(nb, vte, TRUE);
    gtk::gtk_notebook_set_current_page(nb, page);
    term_update_tab_label(vte.cast());
}

/// Move vte, a tab of from, into to at index (-1: append)
unsafe fn term_move_page(from: *mut Notebook, to: *mut Notebook, vte: *mut Widget, index: c_int) {
    let label = gtk::gtk_notebook_get_tab_label(from, vte);
    gobject::g_object_ref(vte.cast());
    gobject::g_object_ref(label.cast());
    if gtk::gtk_notebook_get_tab_detachable(from, vte) != 0 {
        gtk::gtk_notebook_detach_tab(from, vte);
    } else {
        gtk::gtk_notebook_remove_page(from, gtk::gtk_notebook_page_num(from, vte));
    }
    term_notebook_add(to, vte, label, index);
    gobject::g_object_unref(label.cast());
    gobject::g_object_unref(vte.cast());
}

unsafe fn is_box(w: *mut Widget) -> bool {
    is_a(w, gtk::gtk_box_get_type())
}

unsafe fn is_paned(w: *mut Widget) -> bool {
    is_a(w, gtk::gtk_paned_get_type())
}

/// Put `added` on the `side` half of cur's place (PANE_ZONE_LEFT/RIGHT/TOP/BOTTOM)
unsafe fn term_split_beside(app: *mut AppData, cur: *mut Widget, added: *mut Widget, side: c_int) {
    let parent = gtk::gtk_widget_get_parent(cur);
    if parent.is_null() {
        return;
    }
    let orient = if side == PANE_ZONE_RIGHT || side == PANE_ZONE_LEFT {
        gtk::GTK_ORIENTATION_HORIZONTAL
    } else {
        gtk::GTK_ORIENTATION_VERTICAL
    };
    let paned = gtk::gtk_paned_new(orient);
    gtk::gtk_widget_set_hexpand(paned, TRUE);
    gtk::gtk_widget_set_vexpand(paned, TRUE);
    wire_paned_controllers(paned, app);

    gobject::g_object_ref(cur.cast());
    if is_box(parent) {
        gtk::gtk_box_remove(parent.cast(), cur);
        gtk::gtk_box_append(parent.cast(), paned);
    } else if is_paned(parent) {
        if gtk::gtk_paned_get_start_child(parent.cast()) == cur {
            gtk::gtk_paned_set_start_child(parent.cast(), paned);
        } else {
            gtk::gtk_paned_set_end_child(parent.cast(), paned);
        }
    }
    let after = side == PANE_ZONE_RIGHT || side == PANE_ZONE_BOTTOM;
    gtk::gtk_paned_set_start_child(paned.cast(), if after { cur } else { added });
    gtk::gtk_paned_set_end_child(paned.cast(), if after { added } else { cur });
    gtk::gtk_paned_set_resize_start_child(paned.cast(), TRUE);
    gtk::gtk_paned_set_shrink_start_child(paned.cast(), TRUE);
    gtk::gtk_paned_set_resize_end_child(paned.cast(), TRUE);
    gtk::gtk_paned_set_shrink_end_child(paned.cast(), TRUE);
    gobject::g_object_unref(cur.cast());
}

/// Take w out of the pane tree; the split that held it gives way to its sibling
unsafe fn term_remove_leaf(w: *mut Widget) {
    let parent = gtk::gtk_widget_get_parent(w);
    if parent.is_null() {
        return;
    }
    // A GtkPaned losing the child it last focused warns when the window
    // focus is elsewhere: clear the focus meanwhile, then restore it
    let root = gtk::gtk_widget_get_root(w);
    let focus = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
    if !focus.is_null() {
        gobject::g_object_ref(focus.cast());
        gtk::gtk_root_set_focus(root, null_mut());
    }
    if is_box(parent) {
        gtk::gtk_box_remove(parent.cast(), w);
    } else if is_paned(parent) {
        let paned = parent as *mut gtk::GtkPaned;
        let sibling = if gtk::gtk_paned_get_start_child(paned) == w {
            gtk::gtk_paned_get_end_child(paned)
        } else {
            gtk::gtk_paned_get_start_child(paned)
        };
        let grandparent = gtk::gtk_widget_get_parent(parent);
        if !sibling.is_null() {
            gobject::g_object_ref(sibling.cast());
        }
        gtk::gtk_paned_set_start_child(paned, null_mut());
        gtk::gtk_paned_set_end_child(paned, null_mut());
        if is_box(grandparent) {
            gtk::gtk_box_remove(grandparent.cast(), parent);
            if !sibling.is_null() {
                gtk::gtk_box_append(grandparent.cast(), sibling);
            }
        } else if is_paned(grandparent) {
            if gtk::gtk_paned_get_start_child(grandparent.cast()) == parent {
                gtk::gtk_paned_set_start_child(grandparent.cast(), sibling);
            } else {
                gtk::gtk_paned_set_end_child(grandparent.cast(), sibling);
            }
        }
        if !sibling.is_null() {
            gobject::g_object_unref(sibling.cast());
        }
    }
    if !focus.is_null() {
        if gtk::gtk_widget_get_root(focus) == root {
            gtk::gtk_root_set_focus(root, focus);
        }
        gobject::g_object_unref(focus.cast());
    }
}

unsafe fn visible(w: *mut Widget) -> bool {
    !w.is_null() && gtk::gtk_widget_get_visible(w) != 0
}

/// The last terminal of the shown workspace is gone: hide the panel
unsafe fn term_panel_closed(app: *mut AppData) {
    // The focus moves only if it was in the panel (not on a terminal that
    // went to the editor area)
    let focus = if (*app).window.is_null() { null_mut() } else { gtk::gtk_window_get_focus((*app).window.cast()) };
    let move_focus = focus.is_null() || gtk::gtk_widget_is_ancestor(focus, (*app).term_scroll) != 0;
    app_layout_begin(app);
    gtk::gtk_widget_set_visible((*app).term_scroll, FALSE);
    let files_vis = visible((*app).left_vbox);
    let mut preview_vis = visible((*app).viewer_box);
    let editor_vis = (*app).editor_dedicated != 0 && visible((*app).editor_box);
    if !files_vis && !preview_vis && !editor_vis && !(*app).viewer_box.is_null() {
        gtk::gtk_widget_set_visible((*app).viewer_box, TRUE);
        preview_vis = true;
    }
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    if !move_focus {
        return;
    }
    if files_vis {
        gtk::gtk_widget_grab_focus((*app).tree_view.cast());
    } else if preview_vis {
        gtk::gtk_widget_grab_focus((*app).text_view);
    }
}

/// Close the panel if the shown workspace has no terminal left (they all
/// went to the editor area)
unsafe fn term_close_panel_if_empty(app: *mut AppData) {
    if cur_box(app).is_null() || !visible((*app).term_scroll) {
        return;
    }
    let panes = panes_in(cur_box(app));
    let empty = (*panes).len == 0;
    gffi::g_ptr_array_unref(panes);
    if empty {
        term_panel_closed(app);
    }
}

unsafe extern "C" fn term_close_if_empty_idle(data: *mut c_void) -> Gboolean {
    CLOSE_IF_EMPTY_ID.set(0);
    term_close_panel_if_empty(data.cast());
    gffi::GFALSE
}

/// A terminal notebook left without tabs: its last terminal may have gone to
/// the editor area. The panel closes now, not when the tab drag ends: GTK may
/// report that late or not at all.
unsafe extern "C" fn on_term_page_removed(nb: *mut Notebook, _child: *mut Widget, _num: c_uint, data: *mut c_void) {
    if gtk::gtk_notebook_get_n_pages(nb) == 0 && CLOSE_IF_EMPTY_ID.get() == 0 {
        CLOSE_IF_EMPTY_ID.set(gffi::g_idle_add(Some(term_close_if_empty_idle), data));
    }
}

unsafe extern "C" fn on_vte_focus_enter(ctrl: *mut gtk::GtkEventControllerFocus, data: *mut c_void) {
    let app = data as *mut AppData;
    let widget = gtk::gtk_event_controller_get_widget(ctrl.cast());
    if !widget.is_null() {
        set_focus(app, widget);
        update_active_panel_highlight(app);
    }
}

/// After a click on a tab GTK leaves the focus on the tab bar: give it to
/// the terminal shown
unsafe extern "C" fn term_focus_page_idle(data: *mut c_void) -> Gboolean {
    let nb = data as *mut Notebook;
    let root = gtk::gtk_widget_get_root(nb.cast());
    let focus = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
    if !focus.is_null()
        && (focus == nb.cast() || (gtk::gtk_widget_is_ancestor(focus, nb.cast()) != 0 && !is_vte(focus)))
    {
        let cur = gtk::gtk_notebook_get_current_page(nb);
        if cur >= 0 {
            gtk::gtk_widget_grab_focus(gtk::gtk_notebook_get_nth_page(nb, cur));
        }
    }
    gobject::g_object_unref(nb.cast());
    gffi::GFALSE
}

unsafe extern "C" fn on_term_switch_page(nb: *mut Notebook, page: *mut Widget, _num: c_uint, data: *mut c_void) {
    let app = data as *mut AppData;
    if term_root_box(app, nb.cast()) == cur_box(app) && is_vte(page) {
        set_focus(app, page);
    }
    gffi::g_idle_add(Some(term_focus_page_idle), gobject::g_object_ref(nb.cast()).cast());
}

/// Terminal notebooks take terminal tabs, from the editor notebooks too
unsafe extern "C" fn term_accepts_tab(_target: *mut Notebook, _source: *mut Notebook, child: *mut Widget,
                                      _data: *mut c_void) -> Gboolean {
    is_vte(child) as Gboolean
}

unsafe fn is_term_notebook(nb: *mut Notebook) -> bool {
    gffi::g_strcmp0(gtk::gtk_notebook_get_group_name(nb), TERM_TABS_GROUP.as_ptr()) == 0
}

/// The + of a terminal pane: a new terminal tab in that pane, focused
unsafe extern "C" fn on_term_plus_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let nb = gtk::gtk_widget_get_ancestor(button.cast(), gtk::gtk_notebook_get_type());
    if !nb.is_null() {
        gtk::gtk_widget_grab_focus(terminal_add_tab(data.cast(), nb.cast()));
    }
}

/// New empty terminal notebook (a pane of the panel)
#[no_mangle]
pub unsafe extern "C" fn term_notebook_new(app: *mut AppData) -> *mut Widget {
    let nb = gtk::gtk_notebook_new();
    let plus = add_button_new(tr_static("New Terminal (Ctrl+T)"));
    gtk::gtk_widget_set_name(plus, c"tab-new-btn".as_ptr());
    gtk::gtk_widget_set_focusable(plus, FALSE);
    connect(plus.cast(), c"clicked", on_term_plus_clicked as *const (), app.cast(), false);
    gtk::gtk_notebook_set_action_widget(nb.cast(), plus, gtk::GTK_PACK_END);
    gtk::gtk_widget_set_name(nb, c"term-notebook".as_ptr());
    gtk::gtk_widget_set_hexpand(nb, TRUE);
    gtk::gtk_widget_set_vexpand(nb, TRUE);
    gtk::gtk_notebook_set_scrollable(nb.cast(), TRUE);
    gtk::gtk_notebook_set_show_border(nb.cast(), FALSE);
    gtk::gtk_notebook_set_group_name(nb.cast(), TERM_TABS_GROUP.as_ptr());
    connect(nb.cast(), c"switch-page", on_term_switch_page as *const (), app.cast(), true);
    connect(nb.cast(), c"page-removed", on_term_page_removed as *const (), app.cast(), false);
    tab_drop_attach(nb.cast(), TRUE, Some(on_term_tab_dropped), Some(on_term_tab_drag_done), app.cast());
    tab_drop_set_accept(nb.cast(), Some(term_accepts_tab));
    nb
}

/// A terminal tab dragged with the mouse was dropped on target (tab_drop.h)
unsafe extern "C" fn on_term_tab_dropped(target: *mut Notebook, child: *mut Widget, zone: c_int, index: c_int,
                                         data: *mut c_void) {
    let app = data as *mut AppData;
    let source = if is_vte(child) { term_notebook_of(child) } else { null_mut() };
    if source.is_null() {
        return;
    }
    let mut layout_changed = false;
    if zone == PANE_ZONE_CENTER {
        if source == target {
            gtk::gtk_notebook_reorder_child(target, child, index);
            gtk::gtk_notebook_set_current_page(target, gtk::gtk_notebook_page_num(target, child));
        } else {
            term_move_page(source, target, child, index);
            layout_changed = true;
        }
    } else {
        if source == target && gtk::gtk_notebook_get_n_pages(target) <= 1 {
            return;
        }
        let nb = term_notebook_new(app);
        term_split_beside(app, target.cast(), nb, zone);
        term_move_page(source, nb.cast(), child, -1);
        layout_changed = true;
    }
    set_focus(app, child);
    gtk::gtk_widget_grab_focus(child);
    if layout_changed {
        app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    }
}

unsafe extern "C" fn term_drag_done_idle(data: *mut c_void) -> Gboolean {
    let source = data as *mut Notebook;
    let app = get_data(source.cast(), c"app") as *mut AppData;
    let w = source as *mut Widget;
    if !app.is_null() && !gtk::gtk_widget_get_parent(w).is_null() && gtk::gtk_notebook_get_n_pages(source) == 0 {
        term_remove_leaf(w);
        term_close_panel_if_empty(app);
        app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    }
    gobject::g_object_unref(source.cast());
    gffi::GFALSE
}

/// The drag of a tab out of source has ended: remove source if left empty
unsafe extern "C" fn on_term_tab_drag_done(source: *mut Notebook, data: *mut c_void) {
    let w = source as *mut Widget;
    if gtk::gtk_widget_get_parent(w).is_null() || gtk::gtk_notebook_get_n_pages(source) > 0 {
        return;
    }
    set_data(source.cast(), c"app", data);
    gffi::g_idle_add(Some(term_drag_done_idle), gobject::g_object_ref(source.cast()).cast());
}

/// Notebook new terminals go to: the one of the terminal focused last, else
/// the last one; NULL without terminals
unsafe fn term_target_notebook(app: *mut AppData) -> *mut Notebook {
    let panes = term_all_panes(app);
    let mut target: *mut Widget = null_mut();
    let mut i = 0;
    while i < (*panes).len && !cur_focus(app).is_null() {
        if index(panes, i) == cur_focus(app) {
            target = cur_focus(app);
        }
        i += 1;
    }
    if target.is_null() && (*panes).len > 0 {
        target = index(panes, (*panes).len - 1);
    }
    gffi::g_ptr_array_unref(panes);
    if target.is_null() {
        null_mut()
    } else {
        term_notebook_of(target)
    }
}

/// Ctrl+Shift+C / Ctrl+Shift+V: copy the selection, paste the clipboard.
/// On a failed terminal kept open to show its error, Enter / Esc / Ctrl+D /
/// Ctrl+W closes the tab (never swallowing Ctrl+Q or Ctrl+Shift+C).
unsafe extern "C" fn on_term_copy_paste_key(ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                            state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    use gdk::*;
    let term = gtk::gtk_event_controller_get_widget(ctrl.cast()) as *mut VteTerminal;
    let mods = state & (GDK_CONTROL_MASK | GDK_SHIFT_MASK | GDK_ALT_MASK);
    if mods == (GDK_CONTROL_MASK | GDK_SHIFT_MASK) {
        if keyval == GDK_KEY_C as c_uint || keyval == GDK_KEY_c as c_uint {
            vte_terminal_copy_clipboard_format(term, VTE_FORMAT_TEXT);
            return TRUE;
        }
        if keyval == GDK_KEY_V as c_uint || keyval == GDK_KEY_v as c_uint {
            vte_terminal_paste_clipboard(term);
            return TRUE;
        }
        return FALSE;
    }
    if !get_data(term.cast(), EXITED_KEY).is_null() {
        let k = |v: c_int| keyval == v as c_uint;
        let plain = mods == 0 && (k(GDK_KEY_Return) || k(GDK_KEY_KP_Enter) || k(GDK_KEY_ISO_Enter) || k(GDK_KEY_Escape));
        let ctrl_close = mods == GDK_CONTROL_MASK && (k(GDK_KEY_d) || k(GDK_KEY_D) || k(GDK_KEY_w) || k(GDK_KEY_W));
        if plain || ctrl_close {
            set_data(term.cast(), EXITED_KEY, null_mut());
            term_close_pane(data.cast(), term.cast());
            return TRUE;
        }
    }
    FALSE
}

/// New terminal widget running a shell (not placed yet)
#[no_mangle]
pub unsafe extern "C" fn term_new_pane(app: *mut AppData, cwd: *const c_char) -> *mut Widget {
    let vte = vte_terminal_new();
    gtk::gtk_widget_set_hexpand(vte, TRUE);
    gtk::gtk_widget_set_vexpand(vte, TRUE);
    apply_terminal_theme(vte.cast());
    if ALL_TERMINALS.get().is_null() {
        ALL_TERMINALS.set(gffi::g_ptr_array_new());
    }
    gffi::g_ptr_array_add(ALL_TERMINALS.get(), vte.cast());
    gobject::g_object_weak_ref(vte.cast(), Some(on_terminal_finalized), app.cast());
    connect(vte.cast(), c"child-exited", on_term_child_exited as *const (), app.cast(), false);
    connect(vte.cast(), c"realize", on_vte_realize as *const (), app.cast(), false);
    if termprop_string().is_some() {
        connect(vte.cast(), c"termprop-changed::xterm.title", on_term_title_changed as *const (), null_mut(), false);
    }

    let focus_ctrl = gtk::gtk_event_controller_focus_new();
    connect(focus_ctrl.cast(), c"enter", on_vte_focus_enter as *const (), app.cast(), false);
    gtk::gtk_widget_add_controller(vte, focus_ctrl);

    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", on_term_copy_paste_key as *const (), app.cast(), false);
    gtk::gtk_widget_add_controller(vte, keys);

    spawn_shell(app, vte.cast(), cwd);
    vte
}

/// A new terminal: a tab of the target notebook, or (new_row) a notebook of
/// its own below it
pub(crate) unsafe fn term_spawn_pane_in(app: *mut AppData, new_row: bool, cwd: *const c_char) -> *mut Widget {
    let vte = term_new_pane(app, cwd);
    let mut target = term_target_notebook(app);
    if target.is_null() || new_row {
        let nb = term_notebook_new(app);
        if target.is_null() {
            // No terminal left: drop the empty notebooks a tab drag left
            let mut c = gtk::gtk_widget_get_first_child(cur_box(app));
            while !c.is_null() {
                gtk::gtk_box_remove(cur_box(app).cast(), c);
                c = gtk::gtk_widget_get_first_child(cur_box(app));
            }
            gtk::gtk_box_append(cur_box(app).cast(), nb);
        } else {
            term_split_beside(app, target.cast(), nb, PANE_ZONE_BOTTOM);
        }
        target = nb.cast();
    }
    term_notebook_add(target, vte, null_mut(), -1);
    set_focus(app, vte);
    if new_row {
        app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    }
    vte
}

/// New terminal: a tab beside the focused one, or (new_row) a pane below it
#[no_mangle]
pub unsafe extern "C" fn term_spawn_pane(app: *mut AppData, new_row: Gboolean) {
    term_spawn_pane_in(app, new_row != 0, null());
}

/// New shell as the last tab of nb, an editor notebook or the preview
/// notebook; returns it
#[no_mangle]
pub unsafe extern "C" fn terminal_add_tab(app: *mut AppData, nb: *mut Notebook) -> *mut Widget {
    let vte = term_new_pane(app, null());
    term_notebook_add(nb, vte, null_mut(), -1);
    vte
}

/// Move vte, a terminal tab of a notebook, to the end of nb (keeping its tab label)
#[no_mangle]
pub unsafe extern "C" fn terminal_move_tab(vte: *mut Widget, nb: *mut Notebook) {
    let from = if vte.is_null() { null_mut() } else { term_notebook_of(vte) };
    if !from.is_null() && !nb.is_null() {
        term_move_page(from, nb, vte, -1);
    }
}

/// Focus in a terminal: show and focus the next (step 1) or previous (-1)
/// tab of its pane. FALSE if the focus is not in a pane with two tabs.
#[no_mangle]
pub unsafe extern "C" fn terminal_step_tab(app: *mut AppData, step: c_int) -> Gboolean {
    let focus = if (*app).window.is_null() { null_mut() } else { gtk::gtk_window_get_focus((*app).window.cast()) };
    let vte = if focus.is_null() { null_mut() } else { gtk::gtk_widget_get_ancestor(focus, vte_terminal_get_type()) };
    let nb = if vte.is_null() { null_mut() } else { term_notebook_of(vte) };
    // In the editor area too: the next tab may be an editor tab
    (!nb.is_null() && focus_route_step_tab(app, nb, step, TRUE) != 0) as Gboolean
}

unsafe fn term_close_pane(app: *mut AppData, term_w: *mut Widget) {
    terminal_forget(app, term_w);
    let nb = term_notebook_of(term_w);
    if nb.is_null() {
        return;
    }
    if !is_term_notebook(nb) {
        editor_remove_page(app, term_w); // a terminal moved to the editor area
        return;
    }
    let box_ = term_root_box(app, nb.cast());
    gtk::gtk_notebook_remove_page(nb, gtk::gtk_notebook_page_num(nb, term_w));
    let nb_left = gtk::gtk_notebook_get_n_pages(nb) > 0;
    if !nb_left {
        term_remove_leaf(nb.cast());
    }
    if box_.is_null() || box_ != cur_box(app) {
        return;
    }
    let panes = term_visible_panes(app);
    if (*panes).len == 0 {
        term_panel_closed(app);
    } else if nb_left {
        gtk::gtk_widget_grab_focus(gtk::gtk_notebook_get_nth_page(nb, gtk::gtk_notebook_get_current_page(nb)));
    } else {
        gtk::gtk_widget_grab_focus(index(panes, 0));
        app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    }
    gffi::g_ptr_array_unref(panes);
}

#[no_mangle]
pub unsafe extern "C" fn on_term_child_exited(term: *mut VteTerminal, status: c_int, data: *mut c_void) {
    let app = data as *mut AppData;
    #[cfg(windows)]
    let code = status;
    #[cfg(not(windows))]
    let code = if libc::WIFEXITED(status) { libc::WEXITSTATUS(status) } else { -1 };
    let remote = get_data(term.cast(), REMOTE_LABEL_KEY) as *const c_char;
    if !remote.is_null() {
        #[cfg(have_libssh)]
        trace(gffi::g_strdup_printf(c"terminal: remote=%s exited status=%d code=%d".as_ptr(), remote, status, code));
        if code == 255 {
            // SSH / relay failure: keep the terminal open so its error message
            // stays readable, and show a notice in the status bar.
            if !app.is_null() {
                let msg = gffi::g_strdup_printf(tr_static("Remote terminal on %s closed (SSH error)"), remote);
                app_notice(app, msg, FALSE);
                gffi::g_free(msg.cast());
            }
            feed_close_hint(term);
            return;
        }
    }
    term_close_pane(app, term.cast());
}

// ---------------------------------------------------------------------------
// Terminal tabs of the preview notebook, kept by their workspace
// ---------------------------------------------------------------------------

const TAB_LABEL_KEY: &CStr = c"term-tab-label";

/// The workspace is hidden: its terminal tabs of the preview notebook leave with it
#[no_mangle]
pub unsafe extern "C" fn terminal_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    let t = ws_term(ws);
    if (*app).notebook.is_null() || t.is_null() {
        return;
    }
    let nb = (*app).notebook as *mut Notebook;
    let mut p = gtk::gtk_notebook_get_n_pages(nb) - 1;
    while p >= 0 {
        let page = gtk::gtk_notebook_get_nth_page(nb, p);
        if is_vte(page) {
            if (*t).preview_tabs.is_null() {
                (*t).preview_tabs = gffi::g_ptr_array_new_with_free_func(Some(unref));
            }
            gobject::g_object_set_data_full(page.cast(), TAB_LABEL_KEY.as_ptr(),
                                            gobject::g_object_ref(gtk::gtk_notebook_get_tab_label(nb, page).cast()).cast(),
                                            Some(unref));
            gffi::g_ptr_array_insert((*t).preview_tabs, 0, gobject::g_object_ref(page.cast()).cast());
            gtk::gtk_notebook_remove_page(nb, p);
        }
        p -= 1;
    }
}

/// The workspace is shown: its panes in the panel, its terminal tabs back
#[no_mangle]
pub unsafe extern "C" fn terminal_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    let t = ws_term(ws);
    if t.is_null() {
        return;
    }
    if !term_stack(app).is_null() && !(*t).box_.is_null() {
        gtk::gtk_stack_set_visible_child(term_stack(app).cast(), (*t).box_);
    }
    if (*t).preview_tabs.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb = (*app).notebook as *mut Notebook;
    for i in 0..(*(*t).preview_tabs).len {
        let vte = index((*t).preview_tabs, i);
        let label = get_data(vte.cast(), TAB_LABEL_KEY) as *mut Widget;
        gtk::gtk_notebook_append_page(nb, vte, label);
        gtk::gtk_notebook_set_tab_reorderable(nb, vte, TRUE);
        gtk::gtk_notebook_set_tab_detachable(nb, vte, TRUE);
        set_data(vte.cast(), TAB_LABEL_KEY, null_mut());
    }
    gffi::g_ptr_array_unref((*t).preview_tabs);
    (*t).preview_tabs = null_mut();
}

unsafe fn term_workspace_free(ws: *mut VirtualLayout) {
    let t = ws_term(ws);
    if t.is_null() {
        return;
    }
    // Their shells end with the widgets
    if !(*t).preview_tabs.is_null() {
        gffi::g_ptr_array_unref((*t).preview_tabs);
    }
    drop(Box::from_raw(t));
    (*ws).term = null_mut();
}

/// The workspace is closed: its panes and its state go
#[no_mangle]
pub unsafe extern "C" fn terminal_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    let t = ws_term(ws);
    if t.is_null() {
        return;
    }
    if (*app).current_ws >= 0
        && (*app).current_ws < (*app).num_workspaces
        && std::ptr::eq(ws, &(&(*app).workspaces)[(*app).current_ws as usize])
    {
        terminal_workspace_hidden(app, ws);
    }
    if !term_stack(app).is_null() && !(*t).box_.is_null() {
        gtk::gtk_stack_remove(term_stack(app).cast(), (*t).box_);
    }
    term_workspace_free(ws);
}

/// Build the terminal panel's stack into panel (a GtkScrolledWindow, app->term_scroll)
#[no_mangle]
pub unsafe extern "C" fn terminal_init(app: *mut AppData, panel: *mut Widget) {
    let stack = gtk::gtk_stack_new();
    (*app).terminal = Box::into_raw(Box::new(Terminal { stack })).cast();
    gtk::gtk_widget_set_name(stack, c"term-box".as_ptr());
    gtk::gtk_widget_set_hexpand(stack, TRUE);
    gtk::gtk_widget_set_vexpand(stack, TRUE);
    gtk::gtk_scrolled_window_set_child(panel.cast(), stack);
}

/// Free the terminal state of every workspace (at exit)
#[no_mangle]
pub unsafe extern "C" fn terminal_free(app: *mut AppData) {
    for i in 0..(*app).num_workspaces.max(0) as usize {
        term_workspace_free(&mut (&mut (*app).workspaces)[i]);
    }
    let t = (*app).terminal as *mut Terminal;
    if !t.is_null() {
        drop(Box::from_raw(t));
    }
    (*app).terminal = null_mut();
}

/// Terminal state of a new workspace: its own box of panes in the panel
#[no_mangle]
pub unsafe extern "C" fn terminal_workspace_init(app: *mut AppData, ws: *mut VirtualLayout) {
    let t = Box::into_raw(Box::new(TermWorkspace { box_: null_mut(), last_focused: null_mut(), preview_tabs: null_mut() }));
    (*ws).term = t.cast();
    if !term_stack(app).is_null() {
        let box_ = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
        gtk::gtk_widget_set_hexpand(box_, TRUE);
        gtk::gtk_widget_set_vexpand(box_, TRUE);
        gtk::gtk_stack_add_child(term_stack(app).cast(), box_);
        (*t).box_ = box_;
    }
}

/// Root box of a workspace's panes, or NULL
#[no_mangle]
pub unsafe extern "C" fn terminal_workspace_box(ws: *const VirtualLayout) -> *mut Widget {
    let t = ws_term(ws);
    if t.is_null() {
        null_mut()
    } else {
        (*t).box_
    }
}

/// Terminal tabs of the preview notebook set aside with a hidden workspace
#[no_mangle]
pub unsafe extern "C" fn terminal_workspace_preview_tab_count(ws: *const VirtualLayout) -> c_uint {
    let t = ws_term(ws);
    if !t.is_null() && !(*t).preview_tabs.is_null() {
        (*(*t).preview_tabs).len
    } else {
        0
    }
}

/// Last focused terminal pane of the shown workspace, or NULL
#[no_mangle]
pub unsafe extern "C" fn terminal_last_focused(app: *mut AppData) -> *mut Widget {
    cur_focus(app)
}

/// vte is closed or leaves the panel: no workspace keeps it as last focused
#[no_mangle]
pub unsafe extern "C" fn terminal_forget(app: *mut AppData, vte: *mut Widget) {
    for i in 0..(*app).num_workspaces.max(0) as usize {
        let t = ws_term(&(&(*app).workspaces)[i]);
        if !t.is_null() && (*t).last_focused == vte {
            (*t).last_focused = null_mut();
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn on_vte_realize(term: *mut Widget, _data: *mut c_void) {
    gtk::gtk_widget_grab_focus(term);
}

/// Typed once the shell runs (on_spawn_result()), at once if it already
/// does (the built-in terminal starts it synchronously)
pub(crate) unsafe fn type_text(vte: *mut Widget, text: *const c_char) {
    if !get_data(vte.cast(), SPAWNED_KEY).is_null() {
        vte_terminal_feed_child(vte.cast(), text, -1);
    } else {
        gobject::g_object_set_data_full(vte.cast(), TYPED_KEY.as_ptr(), gffi::g_strdup(text).cast(), Some(gffi::g_free));
    }
}

/// GDestroyNotify of the arrays of terminals (owned refs)
unsafe extern "C" fn unref(p: *mut c_void) {
    gobject::g_object_unref(p.cast());
}
