//! Terminal panes: notebooks of terminal tabs, split by GtkPaned, and the
//! workspaces' boxes of them (a part of terminal.rs)
//!
//! Each workspace's term_box holds one terminal notebook, or a tree of
//! GtkPaned whose leaves are terminal notebooks. Their tabs (one terminal
//! each) are reordered and dragged between notebooks with the mouse (see
//! tab_drop.rs); a drop near a page edge splits that notebook.

use super::*;

fn collect_notebooks(widget: &Widget, out: &mut Vec<Notebook>) {
    if let Some(nb) = widget.downcast_ref::<Notebook>() {
        out.push(nb.clone());
        return;
    }
    if let Some(paned) = widget.downcast_ref::<gtk4::Paned>() {
        if let Some(c) = paned.start_child() {
            collect_notebooks(&c, out);
        }
        if let Some(c) = paned.end_child() {
            collect_notebooks(&c, out);
        }
        return;
    }
    if widget.is::<gtk4::Box>() {
        let mut c = widget.first_child();
        while let Some(w) = c {
            collect_notebooks(&w, out);
            c = w.next_sibling();
        }
    }
}

fn notebooks_in(box_: Option<&gtk4::Box>) -> Vec<Notebook> {
    let mut nbs = Vec::new();
    if let Some(b) = box_ {
        collect_notebooks(b.upcast_ref(), &mut nbs);
    }
    nbs
}

fn pages(nb: &Notebook) -> Vec<Widget> {
    (0..nb.n_pages()).filter_map(|p| nb.nth_page(Some(p))).collect()
}

/// Every terminal under box (a workspace's term_box): notebooks in tree
/// order, tabs in order
fn panes_in(box_: Option<&gtk4::Box>) -> Vec<Widget> {
    notebooks_in(box_).iter().flat_map(pages).collect()
}

/// Every terminal of the shown workspace's panes, in order
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn term_all_panes(app: *mut AppData) -> Vec<Widget> {
    panes_in(cur_box(app).as_ref())
}

/// The terminal shown by each notebook (its current tab)
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn term_visible_panes(app: *mut AppData) -> Vec<Widget> {
    notebooks_in(cur_box(app).as_ref())
        .iter()
        .filter(|nb| nb.is_visible())
        .filter_map(|nb| nb.current_page().and_then(|cur| nb.nth_page(Some(cur))))
        .collect()
}

/// The notebook holding vte as a page
pub(crate) fn notebook_of(vte: &Widget) -> Option<Notebook> {
    let nb = vte.parent()?.ancestor(Notebook::static_type())?.downcast::<Notebook>().ok()?;
    nb.page_num(vte).is_some().then_some(nb)
}

/// The terminal notebook holding vte as a page, or NULL
///
/// # Safety
/// `vte` is NULL or a widget.
pub unsafe fn term_notebook_of(vte: *mut CWidget) -> *mut CNotebook {
    widget(vte).and_then(|v| notebook_of(&v)).map_or(null_mut(), |nb| nb.as_ptr())
}

/// The workspace term_box w is in
unsafe fn term_root_box(app: *mut AppData, w: &Widget) -> Option<Widget> {
    let stack = term_stack(app)?;
    let mut w = Some(w.clone());
    while let Some(c) = w {
        let parent = c.parent();
        if parent.as_ref() == Some(stack.upcast_ref::<Widget>()) {
            return Some(c);
        }
        w = parent;
    }
    None
}

/// Tab label: the title the shell sets (xterm title), else "Terminal"
fn term_update_tab_label(term: &Term) {
    let Some(nb) = notebook_of(term.upcast_ref()) else { return };
    let Some(label) = nb.tab_label(term).and_then(|l| l.downcast::<gtk4::Label>().ok()) else { return };
    let text = match xterm_title(term) {
        Some(title) if !title.is_empty() => crate::glib::make_valid(&title),
        _ => b"Terminal".to_vec(),
    };
    let text = String::from_utf8_lossy(&text);
    label.set_text(&text);
    label.set_tooltip_text(Some(&text));
}

fn term_tab_label_new() -> Widget {
    let label = gtk4::Label::new(Some("Terminal"));
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    label.set_width_chars(12); // minimum width when tabs are crowded
    label.set_max_width_chars(24);
    label.upcast()
}

/// Put vte in nb at pos (-1: append) as the current tab; label None: a new one
pub(crate) fn notebook_add(nb: &Notebook, vte: &Widget, label: Option<Widget>, pos: c_int) {
    let label = label.unwrap_or_else(term_tab_label_new);
    let page = nb.insert_page(vte, Some(&label), (pos >= 0).then_some(pos as u32));
    nb.set_tab_reorderable(vte, true);
    nb.set_tab_detachable(vte, true);
    nb.set_current_page(Some(page));
    if let Some(t) = vte.downcast_ref::<Term>() {
        term_update_tab_label(t);
    }
}

/// Put vte in nb at pos (-1: append) as the current tab; label NULL: a new one
///
/// # Safety
/// `nb` a notebook, `vte` a widget, `label` NULL or a widget.
pub unsafe fn term_notebook_add(nb: *mut CNotebook, vte: *mut CWidget, label: *mut CWidget, pos: c_int) {
    let nb: Borrowed<Notebook> = from_glib_borrow(nb);
    notebook_add(&nb, &borrow_c(vte), widget(label).map(|l| l.clone()), pos);
}

/// Move vte, a tab of from, into to at index (-1: append)
fn term_move_page(from: &Notebook, to: &Notebook, vte: &Widget, index: c_int) {
    let label = from.tab_label(vte);
    let vte = vte.clone(); // held while it moves
    if from.tab_is_detachable(&vte) {
        from.detach_tab(&vte);
    } else {
        from.remove_page(from.page_num(&vte));
    }
    notebook_add(to, &vte, label, index);
}

/// Put `added` on the `side` half of cur's place (PANE_ZONE_LEFT/RIGHT/TOP/BOTTOM)
unsafe fn term_split_beside(app: *mut AppData, cur: &Widget, added: &Widget, side: c_int) {
    let Some(parent) = cur.parent() else { return };
    let orient = if side == PANE_ZONE_RIGHT || side == PANE_ZONE_LEFT {
        gtk4::Orientation::Horizontal
    } else {
        gtk4::Orientation::Vertical
    };
    let paned = gtk4::Paned::new(orient);
    paned.set_hexpand(true);
    paned.set_vexpand(true);
    wire_paned_controllers(raw(&paned), app);

    let cur = cur.clone(); // held while it moves
    if let Some(b) = parent.downcast_ref::<gtk4::Box>() {
        b.remove(&cur);
        b.append(&paned);
    } else if let Some(p) = parent.downcast_ref::<gtk4::Paned>() {
        if p.start_child().as_ref() == Some(&cur) {
            p.set_start_child(Some(&paned));
        } else {
            p.set_end_child(Some(&paned));
        }
    }
    let after = side == PANE_ZONE_RIGHT || side == PANE_ZONE_BOTTOM;
    paned.set_start_child(Some(if after { &cur } else { added }));
    paned.set_end_child(Some(if after { added } else { &cur }));
    paned.set_resize_start_child(true);
    paned.set_shrink_start_child(true);
    paned.set_resize_end_child(true);
    paned.set_shrink_end_child(true);
}

/// Take w out of the pane tree; the split that held it gives way to its sibling
fn term_remove_leaf(w: &Widget) {
    let Some(parent) = w.parent() else { return };
    // A GtkPaned losing the child it last focused warns when the window
    // focus is elsewhere: clear the focus meanwhile, then restore it
    let root = w.root();
    let focus = root.as_ref().and_then(|r| r.focus());
    if let (Some(r), Some(_)) = (&root, &focus) {
        r.set_focus(None::<&Widget>);
    }
    if let Some(b) = parent.downcast_ref::<gtk4::Box>() {
        b.remove(w);
    } else if let Some(paned) = parent.downcast_ref::<gtk4::Paned>() {
        let sibling = if paned.start_child().as_ref() == Some(w) { paned.end_child() } else { paned.start_child() };
        let grandparent = paned.parent();
        paned.set_start_child(None::<&Widget>);
        paned.set_end_child(None::<&Widget>);
        if let Some(gb) = grandparent.as_ref().and_then(|g| g.downcast_ref::<gtk4::Box>()) {
            gb.remove(paned);
            if let Some(s) = &sibling {
                gb.append(s);
            }
        } else if let Some(gp) = grandparent.as_ref().and_then(|g| g.downcast_ref::<gtk4::Paned>()) {
            if gp.start_child().as_ref() == Some(paned.upcast_ref::<Widget>()) {
                gp.set_start_child(sibling.as_ref());
            } else {
                gp.set_end_child(sibling.as_ref());
            }
        }
    }
    if let (Some(r), Some(f)) = (&root, &focus) {
        if f.root().as_ref() == Some(r) {
            r.set_focus(Some(f));
        }
    }
}

/// The focus of the main window
unsafe fn window_focus(app: *mut AppData) -> Option<Widget> {
    if (*app).window.is_null() {
        return None;
    }
    let window: Borrowed<gtk4::Window> = from_glib_borrow((*app).window);
    gtk4::prelude::GtkWindowExt::focus(&*window)
}

unsafe fn visible(w: *mut CWidget) -> bool {
    widget(w).is_some_and(|w| w.is_visible())
}

/// The last terminal of the shown workspace is gone: hide the panel
unsafe fn term_panel_closed(app: *mut AppData) {
    // The focus moves only if it was in the panel (not on a terminal that
    // went to the editor area)
    let focus = window_focus(app);
    let move_focus = match &focus {
        None => true,
        Some(f) => widget((*app).term_scroll).is_some_and(|ts| f.is_ancestor(&*ts)),
    };
    app_layout_begin(app);
    if let Some(ts) = widget((*app).term_scroll) {
        ts.set_visible(false);
    }
    let files_vis = visible((*app).left_vbox);
    let mut preview_vis = visible((*app).viewer_box);
    let editor_vis = (*app).editor_dedicated != 0 && visible((*app).editor_box);
    if !files_vis && !preview_vis && !editor_vis {
        if let Some(vb) = widget((*app).viewer_box) {
            vb.set_visible(true);
            preview_vis = true;
        }
    }
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    if !move_focus {
        return;
    }
    if files_vis {
        if let Some(tv) = widget((*app).tree_view.cast()) {
            tv.grab_focus();
        }
    } else if preview_vis {
        if let Some(tv) = widget((*app).text_view) {
            tv.grab_focus();
        }
    }
}

/// Close the panel if the shown workspace has no terminal left (they all
/// went to the editor area)
unsafe fn term_close_panel_if_empty(app: *mut AppData) {
    let Some(b) = cur_box(app) else { return };
    if !visible((*app).term_scroll) {
        return;
    }
    if panes_in(Some(&b)).is_empty() {
        term_panel_closed(app);
    }
}

/// A terminal notebook left without tabs: its last terminal may have gone to
/// the editor area. The panel closes now, not when the tab drag ends: GTK may
/// report that late or not at all.
unsafe fn on_term_page_removed(app: *mut AppData, nb: &Notebook) {
    if nb.n_pages() == 0 && !CLOSE_IF_EMPTY_PENDING.get() {
        CLOSE_IF_EMPTY_PENDING.set(true);
        glib::idle_add_local_once(move || {
            CLOSE_IF_EMPTY_PENDING.set(false);
            // SAFETY: the application outlives its main loop
            unsafe { term_close_panel_if_empty(app) };
        });
    }
}

/// After a click on a tab GTK leaves the focus on the tab bar: give it to
/// the terminal shown
fn term_focus_page_idle(nb: &Notebook) {
    let focus = nb.root().and_then(|r| r.focus());
    if let Some(f) = focus {
        if &f == nb.upcast_ref::<Widget>() || (f.is_ancestor(nb) && !is_term(&f)) {
            if let Some(page) = nb.current_page().and_then(|cur| nb.nth_page(Some(cur))) {
                page.grab_focus();
            }
        }
    }
}

unsafe fn on_term_switch_page(app: *mut AppData, nb: &Notebook, page: &Widget) {
    if term_root_box(app, nb.upcast_ref()).as_ref() == cur_box(app).as_ref().map(|b| b.upcast_ref::<Widget>()) && is_term(page) {
        set_focus(app, page);
    }
    let nb = nb.clone();
    glib::idle_add_local_once(move || term_focus_page_idle(&nb));
}

/// Terminal notebooks take terminal tabs, from the editor notebooks too
unsafe extern "C" fn term_accepts_tab(_target: *mut CNotebook, _source: *mut CNotebook, child: *mut CWidget,
                                      _data: *mut c_void) -> Gboolean {
    widget(child).is_some_and(|c| is_term(&c)) as Gboolean
}

fn is_term_notebook(nb: &Notebook) -> bool {
    nb.group_name().is_some_and(|g| g.as_str().as_bytes() == TERM_TABS_GROUP.to_bytes())
}

/// New empty terminal notebook (a pane of the panel)
pub(crate) unsafe fn notebook_new(app: *mut AppData) -> Notebook {
    adopt();
    let nb = Notebook::new();
    let plus = crate::gtk_glue::take_c(add_button_new(tr("New Terminal (Ctrl+T)").as_ptr()));
    plus.set_widget_name("tab-new-btn");
    plus.set_focusable(false);
    if let Some(button) = plus.downcast_ref::<gtk4::Button>() {
        // The + of a terminal pane: a new terminal tab in that pane, focused
        button.connect_clicked(move |b| {
            if let Some(nb) = b.ancestor(Notebook::static_type()).and_then(|n| n.downcast::<Notebook>().ok()) {
                // SAFETY: the application outlives its widgets
                unsafe { add_tab(app, &nb).grab_focus() };
            }
        });
    }
    nb.set_action_widget(&plus, gtk4::PackType::End);
    nb.set_widget_name("term-notebook");
    nb.set_hexpand(true);
    nb.set_vexpand(true);
    nb.set_scrollable(true);
    nb.set_show_border(false);
    nb.set_group_name(Some(TERM_TABS_GROUP.to_str().unwrap_or_default()));
    // After the default handler, as the C connected it
    nb.connect_local("switch-page", true, move |args| {
        let nb = args.first().and_then(|v| v.get::<Notebook>().ok());
        let page = args.get(1).and_then(|v| v.get::<Widget>().ok());
        if let (Some(nb), Some(page)) = (nb, page) {
            // SAFETY: the application outlives its widgets
            unsafe { on_term_switch_page(app, &nb, &page) };
        }
        None
    });
    // SAFETY: the application outlives its widgets
    nb.connect_page_removed(move |nb, _, _| unsafe { on_term_page_removed(app, nb) });
    tab_drop_attach(nb.as_ptr(), TRUE, Some(on_term_tab_dropped), Some(on_term_tab_drag_done), app.cast());
    tab_drop_set_accept(nb.as_ptr(), Some(term_accepts_tab));
    nb
}

/// New empty terminal notebook (a pane of the panel), floating as C makes it
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn term_notebook_new(app: *mut AppData) -> *mut CWidget {
    to_c(notebook_new(app))
}

/// A terminal tab dragged with the mouse was dropped on target (tab_drop.rs)
unsafe extern "C" fn on_term_tab_dropped(target: *mut CNotebook, child: *mut CWidget, zone: c_int, index: c_int,
                                         data: *mut c_void) {
    let app = data as *mut AppData;
    let target: Notebook = from_glib_borrow::<_, Notebook>(target).clone();
    let child: Widget = borrow_c(child).clone();
    let Some(source) = is_term(&child).then(|| notebook_of(&child)).flatten() else { return };
    let mut layout_changed = false;
    if zone == PANE_ZONE_CENTER {
        if source == target {
            target.reorder_child(&child, (index >= 0).then_some(index as u32));
            target.set_current_page(target.page_num(&child));
        } else {
            term_move_page(&source, &target, &child, index);
            layout_changed = true;
        }
    } else {
        if source == target && target.n_pages() <= 1 {
            return;
        }
        let nb = notebook_new(app);
        term_split_beside(app, target.upcast_ref(), nb.upcast_ref(), zone);
        term_move_page(&source, &nb, &child, -1);
        layout_changed = true;
    }
    set_focus(app, &child);
    child.grab_focus();
    if layout_changed {
        app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    }
}

/// The drag of a tab out of source has ended: remove source if left empty
unsafe extern "C" fn on_term_tab_drag_done(source: *mut CNotebook, data: *mut c_void) {
    let app = data as *mut AppData;
    let source: Notebook = from_glib_borrow::<_, Notebook>(source).clone();
    if source.parent().is_none() || source.n_pages() > 0 {
        return;
    }
    glib::idle_add_local_once(move || {
        if !app.is_null() && source.parent().is_some() && source.n_pages() == 0 {
            term_remove_leaf(source.upcast_ref());
            // SAFETY: the application outlives its main loop
            unsafe {
                term_close_panel_if_empty(app);
                app_emit(app, APP_EVENT_LAYOUT_CHANGED);
            }
        }
    });
}

/// Notebook new terminals go to: the one of the terminal focused last, else
/// the last one; None without terminals
unsafe fn term_target_notebook(app: *mut AppData) -> Option<Notebook> {
    let panes = term_all_panes(app);
    let focus = cur_focus(app);
    let target = focus.filter(|f| panes.contains(f)).or_else(|| panes.last().cloned());
    target.and_then(|t| notebook_of(&t))
}

/// Ctrl+Shift+C / Ctrl+Shift+V: copy the selection, paste the clipboard.
/// On a failed terminal kept open to show its error, Enter / Esc / Ctrl+D /
/// Ctrl+W closes the tab (never swallowing Ctrl+Q or Ctrl+Shift+C).
unsafe fn on_term_copy_paste_key(app: *mut AppData, term: &Term, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    use gdk::{Key, ModifierType as M};
    let mods = state & (M::CONTROL_MASK | M::SHIFT_MASK | M::ALT_MASK);
    if mods == (M::CONTROL_MASK | M::SHIFT_MASK) {
        if keyval == Key::C || keyval == Key::c {
            term.copy_clipboard_format(Format::Text);
            return glib::Propagation::Stop;
        }
        if keyval == Key::V || keyval == Key::v {
            term.paste_clipboard();
            return glib::Propagation::Stop;
        }
        return glib::Propagation::Proceed;
    }
    if has_data(term, EXITED_KEY) {
        let plain = mods.is_empty() && [Key::Return, Key::KP_Enter, Key::ISO_Enter, Key::Escape].contains(&keyval);
        let ctrl_close = mods == M::CONTROL_MASK && [Key::d, Key::D, Key::w, Key::W].contains(&keyval);
        if plain || ctrl_close {
            set_data_ptr(term, EXITED_KEY, null_mut());
            term_close_pane(app, term.upcast_ref());
            return glib::Propagation::Stop;
        }
    }
    glib::Propagation::Proceed
}

/// New terminal widget running a shell (not placed yet)
pub(crate) unsafe fn new_pane(app: *mut AppData, cwd: Option<&[u8]>) -> Term {
    adopt();
    let term = Term::new();
    term.set_hexpand(true);
    term.set_vexpand(true);
    apply_terminal_theme(&term);
    ALL_TERMINALS.with_borrow_mut(|all| all.push(term.downgrade()));
    // SAFETY (the closures): the application outlives its terminals
    term.connect_local("child-exited", false, move |args| {
        let term = args.first().and_then(|v| v.get::<Term>().ok());
        let status = args.get(1).and_then(|v| v.get::<i32>().ok()).unwrap_or(0);
        if let Some(t) = term {
            unsafe { on_term_child_exited(app, &t, status) };
        }
        None
    });
    term.connect_realize(|t| {
        t.grab_focus();
    });
    if has_termprops() {
        term.connect_local("termprop-changed::xterm.title", false, |args| {
            if let Some(t) = args.first().and_then(|v| v.get::<Term>().ok()) {
                term_update_tab_label(&t);
            }
            None
        });
    }

    let focus_ctrl = gtk4::EventControllerFocus::new();
    focus_ctrl.connect_enter(move |ctrl| {
        if let Some(w) = ctrl.widget() {
            unsafe {
                set_focus(app, &w);
                update_active_panel_highlight(app);
            }
        }
    });
    term.add_controller(focus_ctrl);

    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = term.downgrade();
    keys.connect_key_pressed(move |_, keyval, _, state| match weak.upgrade() {
        Some(t) => unsafe { on_term_copy_paste_key(app, &t, keyval, state) },
        None => glib::Propagation::Proceed,
    });
    term.add_controller(keys);

    spawn_shell(app, &term, cwd);
    term
}

/// New terminal widget running a shell (not placed yet), floating as C makes it
///
/// # Safety
/// `app` is the application's data; `cwd` NULL or a C string.
pub unsafe fn term_new_pane(app: *mut AppData, cwd: *const c_char) -> *mut CWidget {
    to_c(new_pane(app, cstr(cwd)))
}

/// A new terminal: a tab of the target notebook, or (new_row) a notebook of
/// its own below it
pub(crate) unsafe fn term_spawn_pane_in(app: *mut AppData, new_row: bool, cwd: Option<&[u8]>) -> Option<Widget> {
    let vte: Widget = new_pane(app, cwd).upcast();
    let mut target = term_target_notebook(app);
    if target.is_none() || new_row {
        let nb = notebook_new(app);
        match &target {
            None => {
                // No terminal left: drop the empty notebooks a tab drag left
                if let Some(b) = cur_box(app) {
                    while let Some(c) = b.first_child() {
                        b.remove(&c);
                    }
                    b.append(&nb);
                }
            }
            Some(t) => term_split_beside(app, t.upcast_ref(), nb.upcast_ref(), PANE_ZONE_BOTTOM),
        }
        target = Some(nb);
    }
    if let Some(t) = &target {
        notebook_add(t, &vte, None, -1);
    }
    set_focus(app, &vte);
    if new_row {
        app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    }
    Some(vte)
}

/// New terminal: a tab beside the focused one, or (new_row) a pane below it
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn term_spawn_pane(app: *mut AppData, new_row: Gboolean) {
    term_spawn_pane_in(app, new_row != 0, None);
}

unsafe fn add_tab(app: *mut AppData, nb: &Notebook) -> Widget {
    let vte: Widget = new_pane(app, None).upcast();
    notebook_add(nb, &vte, None, -1);
    vte
}

/// New shell as the last tab of nb, an editor notebook or the preview
/// notebook; returns it
///
/// # Safety
/// `app` is the application's data, `nb` a notebook.
pub unsafe fn terminal_add_tab(app: *mut AppData, nb: *mut CNotebook) -> *mut CWidget {
    raw(&add_tab(app, &from_glib_borrow(nb)))
}

/// Move vte, a terminal tab of a notebook, to the end of nb (keeping its tab label)
///
/// # Safety
/// `vte` and `nb` NULL or widgets.
pub unsafe fn terminal_move_tab(vte: *mut CWidget, nb: *mut CNotebook) {
    let Some(vte) = widget(vte) else { return };
    if nb.is_null() {
        return;
    }
    if let Some(from) = notebook_of(&vte) {
        term_move_page(&from, &from_glib_borrow(nb), &vte, -1);
    }
}

/// Focus in a terminal: show and focus the next (step 1) or previous (-1)
/// tab of its pane. FALSE if the focus is not in a pane with two tabs.
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn terminal_step_tab(app: *mut AppData, step: c_int) -> Gboolean {
    let focus = window_focus(app);
    let nb = focus.and_then(|f| f.ancestor(Term::static_type())).and_then(|v| notebook_of(&v));
    // In the editor area too: the next tab may be an editor tab
    nb.is_some_and(|nb| focus_route_step_tab(app, nb.as_ptr(), step, TRUE) != 0) as Gboolean
}

unsafe fn term_close_pane(app: *mut AppData, term_w: &Widget) {
    forget(app, term_w);
    let Some(nb) = notebook_of(term_w) else { return };
    if !is_term_notebook(&nb) {
        editor_remove_page(app, raw(term_w)); // a terminal moved to the editor area
        return;
    }
    let box_ = term_root_box(app, nb.upcast_ref());
    nb.remove_page(nb.page_num(term_w));
    let nb_left = nb.n_pages() > 0;
    if !nb_left {
        term_remove_leaf(nb.upcast_ref());
    }
    let shown = cur_box(app);
    if box_.is_none() || box_.as_ref() != shown.as_ref().map(|b| b.upcast_ref::<Widget>()) {
        return;
    }
    let panes = term_visible_panes(app);
    if panes.is_empty() {
        term_panel_closed(app);
    } else if nb_left {
        if let Some(page) = nb.current_page().and_then(|cur| nb.nth_page(Some(cur))) {
            page.grab_focus();
        }
    } else {
        panes[0].grab_focus();
        app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    }
}

unsafe fn on_term_child_exited(app: *mut AppData, term: &Term, status: c_int) {
    #[cfg(windows)]
    let code = status;
    #[cfg(not(windows))]
    let code = if libc::WIFEXITED(status) { libc::WEXITSTATUS(status) } else { -1 };
    if let Some(remote) = data_string(term, REMOTE_LABEL_KEY) {
        #[cfg(have_libssh)]
        trace(&format!("terminal: remote={} exited status={status} code={code}", String::from_utf8_lossy(&remote)));
        if code == 255 {
            // SSH / relay failure: keep the terminal open so its error message
            // stays readable, and show a notice in the status bar.
            if !app.is_null() {
                let msg = crate::glib::printf_strs(&tr("Remote terminal on %s closed (SSH error)"), &[&remote]);
                app_notice(app, cstring(&msg).as_ptr(), FALSE);
            }
            feed_close_hint(term);
            return;
        }
    }
    term_close_pane(app, term.upcast_ref());
}

// ---------------------------------------------------------------------------
// Terminal tabs of the preview notebook, kept by their workspace
// ---------------------------------------------------------------------------

/// The preview notebook
unsafe fn preview_notebook(app: *mut AppData) -> Option<Notebook> {
    widget((*app).notebook.cast()).and_then(|w| w.downcast_ref::<Notebook>().cloned())
}

/// The workspace is hidden: its terminal tabs of the preview notebook leave with it
///
/// # Safety
/// `app` is the application's data, `ws` a workspace.
pub unsafe fn terminal_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    let (Some(nb), Some(t)) = (preview_notebook(app), ws_term(ws)) else { return };
    let mut p = nb.n_pages() as i32 - 1;
    while p >= 0 {
        if let Some(page) = nb.nth_page(Some(p as u32)).filter(is_term) {
            if let Some(label) = nb.tab_label(&page) {
                t.preview_tabs.get_or_insert_with(Vec::new).insert(0, (page, label));
            }
            nb.remove_page(Some(p as u32));
        }
        p -= 1;
    }
}

/// The workspace is shown: its panes in the panel, its terminal tabs back
///
/// # Safety
/// `app` is the application's data, `ws` a workspace.
pub unsafe fn terminal_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    let Some(t) = ws_term(ws) else { return };
    if let (Some(stack), Some(b)) = (term_stack(app), &t.box_) {
        stack.set_visible_child(b);
    }
    let Some(nb) = preview_notebook(app) else { return };
    let Some(tabs) = t.preview_tabs.take() else { return };
    for (vte, label) in &tabs {
        nb.append_page(vte, Some(label));
        nb.set_tab_reorderable(vte, true);
        nb.set_tab_detachable(vte, true);
    }
}

/// # Safety
/// `ws` is a workspace.
unsafe fn term_workspace_free(ws: *mut VirtualLayout) {
    if !(*ws).term.is_null() {
        // Detached first: the terminals dropped with it may report their
        // end (child-exited), which looks through the workspaces
        let t = Box::from_raw((*ws).term as *mut TermWorkspace);
        (*ws).term = null_mut();
        drop(t); // their shells end with the widgets
    }
}

/// The workspace is closed: its panes and its state go
///
/// # Safety
/// `app` is the application's data, `ws` one of its workspaces.
pub unsafe fn terminal_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if ws_term(ws).is_none() {
        return;
    }
    if (*app).current_ws >= 0
        && (*app).current_ws < (*app).num_workspaces
        && std::ptr::eq(ws, &(&(*app).workspaces)[(*app).current_ws as usize])
    {
        terminal_workspace_hidden(app, ws);
    }
    if let (Some(stack), Some(b)) = (term_stack(app), ws_term(ws).and_then(|t| t.box_.clone())) {
        stack.remove(&b);
    }
    term_workspace_free(ws);
}

/// Build the terminal panel's stack into panel (a GtkScrolledWindow, app->term_scroll)
///
/// # Safety
/// `app` is the application's data, `panel` a GtkScrolledWindow.
pub unsafe fn terminal_init(app: *mut AppData, panel: *mut CWidget) {
    adopt();
    let stack = gtk4::Stack::new();
    stack.set_widget_name("term-box");
    stack.set_hexpand(true);
    stack.set_vexpand(true);
    if let Some(sw) = borrow_c(panel).downcast_ref::<gtk4::ScrolledWindow>() {
        sw.set_child(Some(&stack));
    }
    (*app).terminal = Box::into_raw(Box::new(Terminal { stack })).cast();
}

/// Free the terminal state of every workspace (at exit)
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn terminal_free(app: *mut AppData) {
    for i in 0..(*app).num_workspaces.max(0) as usize {
        term_workspace_free(&mut (&mut (*app).workspaces)[i]);
    }
    if !(*app).terminal.is_null() {
        let t = Box::from_raw((*app).terminal as *mut Terminal);
        (*app).terminal = null_mut();
        drop(t);
    }
}

/// Terminal state of a new workspace: its own box of panes in the panel
///
/// # Safety
/// `app` is the application's data, `ws` a workspace.
pub unsafe fn terminal_workspace_init(app: *mut AppData, ws: *mut VirtualLayout) {
    let box_ = term_stack(app).map(|stack| {
        let b = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        b.set_hexpand(true);
        b.set_vexpand(true);
        stack.add_child(&b);
        b
    });
    let t = TermWorkspace { box_, last_focused: WeakRef::new(), preview_tabs: None };
    (*ws).term = Box::into_raw(Box::new(t)).cast();
}

/// Root box of a workspace's panes, or NULL
///
/// # Safety
/// `ws` is a workspace.
pub unsafe fn terminal_workspace_box(ws: *const VirtualLayout) -> *mut CWidget {
    ws_term(ws).and_then(|t| t.box_.as_ref().map(raw)).unwrap_or(null_mut())
}

/// Terminal tabs of the preview notebook set aside with a hidden workspace
///
/// # Safety
/// `ws` is a workspace.
pub unsafe fn terminal_workspace_preview_tab_count(ws: *const VirtualLayout) -> c_uint {
    ws_term(ws).and_then(|t| t.preview_tabs.as_ref()).map_or(0, |v| v.len() as c_uint)
}

/// Last focused terminal pane of the shown workspace, or NULL
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn terminal_last_focused(app: *mut AppData) -> *mut CWidget {
    cur_focus(app).map_or(null_mut(), |w| raw(&w))
}

pub(crate) unsafe fn forget(app: *mut AppData, vte: &Widget) {
    for i in 0..(*app).num_workspaces.max(0) as usize {
        if let Some(t) = ws_term(&(&(*app).workspaces)[i]) {
            if t.last_focused.upgrade().as_ref() == Some(vte) {
                t.last_focused.set(None);
            }
        }
    }
}

/// vte is closed or leaves the panel: no workspace keeps it as last focused
///
/// # Safety
/// `app` is the application's data, `vte` NULL or a widget.
pub unsafe fn terminal_forget(app: *mut AppData, vte: *mut CWidget) {
    if let Some(v) = widget(vte) {
        forget(app, &v);
    }
}

/// Typed once the shell runs (on_spawn_result()), at once if it already
/// does (the built-in terminal starts it synchronously)
pub(crate) fn type_text(vte: &Widget, text: &[u8]) {
    let Some(term) = vte.downcast_ref::<Term>() else { return };
    if has_data(term, SPAWNED_KEY) {
        term.feed_child(text);
    } else {
        set_data_string(term, TYPED_KEY, Some(text));
    }
}
