//! editor_notebooks in a window made by hand: the explorer box, the preview
//! box and the editor panel in a GtkPaned, a terminal box; editor tabs (a
//! box with a text view and a tab label) and movable pages; the editor's
//! current tab and switch-page handler are real. The page data; the
//! notebook tree; new notebooks (their setup, the hook, the tab drop); the
//! target notebook; splits on each side; the cleanup of an empty notebook
//! (in a box, in a paned in a box or a paned, the focus kept); the panel's
//! visibility (the explorer brought back, the workspace flags, the events);
//! the page-reordered handler; the Git tab left; moves of tabs (to a
//! notebook, to the panel and back, in each direction: a neighbour, the
//! preview, a split, nothing) and of pages (the same, from the terminal
//! panel never); pages added, moved out, removed; the drops of tabs and
//! pages dragged with the module's own drag (LOOKIN_INTERNAL_TAB_DRAG=1):
//! into a notebook, on the tab bar, near an edge (a split), the notebook
//! left empty removed after the drop.

use crate::support::app::{app_new, keep, new_notebook, notebook, spin};
use crate::support::display::no_display;
use crate::support::editor::{is_tab, list_push, list_remove, list_set};
use crate::support::gui::{controllers, first, focus, is, parent, to, visible, window};
use crate::support::{setenv, wait_for, Suite};
use gtk4::prelude::*;
use gtk4::{glib, graphene, Button, GestureDrag, Label, Notebook, Orientation, Paned, TextView, Widget, Window};
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_subscribe, app_layout_held, app_layout_release};
use lookin::core::app_slots::Slot;
use lookin::core::app_types::{App, Tab};
use lookin::editor::editor_defs::EditorMoveDirection;
use lookin::editor::editor_notebooks::*;
use lookin::git::git_tab::{git_tab_init, git_tab_page};
use lookin::gtk_glue::get_data_ptr;
use lookin::widgets::pane_geometry::PaneZone;
use std::cell::RefCell;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "editor_notebooks",
    display: true,
    cases: &[
        ("page_data", page_data),
        ("notebooks", notebooks),
        ("target", target),
        ("split", split),
        ("cleanup", cleanup),
        ("visibility", visibility),
        ("reordered", reordered),
        ("git_page", git_page),
        ("move_tab", move_tab),
        ("dedicated", dedicated),
        ("directions", directions),
        ("pages", pages),
        ("other_pages", other_pages),
        ("page_directions", page_directions),
        ("drops", drops),
    ],
    init: Some(init),
    ..Suite::BASE
};

// PaneZone (widgets/pane_geometry.rs)

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    /// the notebooks given to hook()
    static HOOKED: RefCell<Vec<Notebook>> = const { RefCell::new(Vec::new()) };
    /// a page put into this notebook right at the drop
    static REFILL: RefCell<Option<Notebook>> = const { RefCell::new(None) };
}

fn init() {
    setenv("LANGUAGE", "C");
    setenv("LOOKIN_INTERNAL_TAB_DRAG", "1");
}

fn warnings_not_fatal() {
    glib::log_set_always_fatal(glib::LogLevels::LEVEL_ERROR | glib::LogLevels::LEVEL_CRITICAL);
}

fn log_push(s: &str) {
    LOG.with(|l| l.borrow_mut().push_str(s));
}

fn log_clear() {
    LOG.with(|l| l.borrow_mut().clear());
}

fn log_now() -> String {
    LOG.with(|l| l.borrow().clone())
}

fn on_chrome(_app: App) {
    log_push("chrome;");
}

fn on_layout(_app: App) {
    log_push("layout;");
}

fn on_rebuilt(_app: App) {
    log_push("rebuilt;");
}

fn hook(_app: App, nb: &Notebook) {
    HOOKED.with_borrow_mut(|h| h.push(nb.clone()));
}

struct World {
    app: App,
    win: Window,
    term_nb: Notebook,
}

fn label_new(text: &str) -> Label {
    Label::new(Some(text))
}

/// A page that is not movable
fn fixed_page(name: &str) -> Widget {
    let page = label_new(name);
    page.set_widget_name(name);
    page.upcast()
}

/// The widget of a slot of the app or of a tab
fn slot<W: IsA<Widget>>(s: &Slot<W>) -> Widget {
    s.widget().expect("a widget")
}

/// The notebook of a tab
fn nb_of(t: &Tab) -> Notebook {
    to(slot(&t.nb))
}

/// The panel's notebook in use
fn panel_nb(app: App) -> Notebook {
    to(slot(&app.editors.notebook))
}

fn add_to(app: App, nb: &Notebook, page: &Widget, label: &str) {
    add_page_to(app, nb, page, Some(label_new(label).upcast_ref()));
}

fn add(app: App, page: &Widget, label: &str) {
    panel_add_page(app, page, Some(label_new(label).upcast_ref()));
}

fn add_like(app: App, page: &Widget, label: &str) {
    add_like_file(app, page, Some(label_new(label).upcast_ref()));
}

fn world_new() -> World {
    warnings_not_fatal();
    let app = app_new();
    app.workspaces.count.set(2);
    app.workspaces.current.set(0);
    app_events_subscribe(app, AppEvent::ChromeChanged, Some(on_chrome));
    app_events_subscribe(app, AppEvent::LayoutChanged, Some(on_layout));
    app_events_subscribe(app, AppEvent::LayoutRebuilt, Some(on_rebuilt));
    let vbox = || gtk4::Box::new(Orientation::Vertical, 0);
    let root = gtk4::Box::new(Orientation::Horizontal, 0);
    let (left, tree) = (vbox(), Button::with_label("tree"));
    left.append(&tree);
    root.append(&left);
    let paned = Paned::new(Orientation::Horizontal);
    paned.set_hexpand(true);
    root.append(&paned);
    let viewer = vbox();
    let preview = new_notebook(app);
    preview.set_vexpand(true);
    preview.set_size_request(300, 300);
    preview.set_group_name(Some("editor-tabs"));
    preview.append_page(&fixed_page("preview"), None::<&Widget>);
    viewer.append(&preview);
    let editors = vbox();
    editors.set_hexpand(true);
    editors.set_size_request(400, 300);
    paned.set_start_child(Some(&viewer));
    paned.set_end_child(Some(&editors));
    let terms = vbox();
    let term_nb = Notebook::new();
    term_nb.set_group_name(Some("editor-tabs"));
    terms.append(&term_nb);
    root.append(&terms);
    app.explorer.panel.set(Some(left.upcast_ref()));
    app.explorer.tree_view.set(Some(tree.upcast_ref()));
    app.editors.paned.set(Some(&paned));
    app.preview.panel.set(Some(viewer.upcast_ref()));
    app.editors.panel.set(Some(editors.upcast_ref()));
    app.frame.terminal.set(Some(terms.upcast_ref()));
    let overlay = gtk4::Overlay::new();
    overlay.set_child(Some(&root));
    let win = window(&overlay);
    win.set_default_size(1100, 500);
    app.frame.window.set(Some(&win));
    enable_tab_drop(app, &preview);
    enable_tab_drop(app, &term_nb); // as the terminal panel's
    log_clear();
    spin(50);
    World { app, win, term_nb }
}

fn world_free(w: &World) {
    w.app.editors.tabs.borrow_mut().clear();
    w.app.set_last_focused(None);
    w.win.destroy();
    spin(20);
    // app and tabs leak: an idle may still hold them
}

fn tab_new(app: App, name: &str, nb: &Notebook) -> Tab {
    let t = crate::support::editor::tab_new(app, None);
    t.name.set(Some(name.as_bytes()));
    let container = keep(gtk4::Box::new(Orientation::Vertical, 0));
    container.set_widget_name(name);
    t.container.set(Some(container.upcast_ref()));
    let view = TextView::new();
    container.append(&view);
    t.view.set(Some(&view));
    let label = keep(label_new(name));
    t.tab_label.set(Some(label.upcast_ref()));
    nb.append_page(&container, Some(&label));
    page_set_draggable(nb, container.upcast_ref());
    t.nb.set(Some(nb));
    list_push(&app.editors.tabs, &t);
    t
}

fn page_new(name: &str) -> Widget {
    let p = Button::with_label(name);
    p.set_widget_name(name);
    page_set_movable(p.upcast_ref());
    p.upcast()
}

/// Such a page in nb
fn page_in(name: &str, nb: &Notebook) -> Widget {
    let p = page_new(name);
    nb.append_page(&p, Some(&label_new(name)));
    page_set_draggable(nb, &p);
    p
}

fn pages_of(nb: &Notebook) -> String {
    let name = |i| {
        let current = if Some(i) == nb.current_page() { "*" } else { "" };
        format!("{}{current}", nb.nth_page(Some(i)).unwrap().widget_name())
    };
    (0..nb.n_pages()).map(name).collect::<Vec<_>>().join(" ")
}

#[track_caller]
fn assert_pages(nb: &Notebook, expected: &str) {
    assert_eq!(pages_of(nb), expected);
}

#[track_caller]
fn assert_log(expected: &str) {
    assert_eq!(log_now(), expected);
    log_clear();
}

fn panel_notebook(app: App) -> Notebook {
    let nb = notebook_new(app);
    slot(&app.editors.panel).downcast::<gtk4::Box>().unwrap().append(&nb);
    nb
}

fn n_notebooks(app: App) -> usize {
    app.editors.notebooks().len()
}

fn is_paned(w: &Widget) -> bool {
    is::<Paned>(w)
}

fn start_child(p: &Widget) -> Widget {
    to::<Paned>(p).start_child().expect("a start child")
}

fn end_child(p: &Widget) -> Widget {
    to::<Paned>(p).end_child().expect("an end child")
}

fn orientation(p: &Widget) -> Orientation {
    to::<Paned>(p).orientation()
}

/// The focus is on widget
fn focused(w: &World, widget: &impl IsA<Widget>) -> bool {
    focus(&w.win).as_ref() == Some(widget.upcast_ref())
}

fn split_off(app: App, nb: &Notebook, side: PaneZone) -> Notebook {
    split_notebook(app, nb, side).expect("a notebook")
}

fn current(nb: &Notebook) -> u32 {
    nb.current_page().expect("a page")
}

fn set_current(nb: &Notebook, i: u32) {
    nb.set_current_page(Some(i));
}

fn remove_tab(app: App, t: &Tab) {
    list_remove(&app.editors.tabs, t);
}

// ---------------------------------------------------------------------------

fn page_data() {
    if no_display() {
        return;
    }
    let p = &label_new("p").upcast::<Widget>();
    assert!(!page_is_movable(p));
    page_set_movable(p);
    assert!(page_is_movable(p));
    assert!(page_file(p).is_none());
    page_set_file(p, Some(b"/a/b.c"));
    assert_eq!(page_file(p).as_deref(), Some(&b"/a/b.c"[..]));
    page_set_file(p, None);
    assert!(page_file(p).is_none());
    assert!(page_layout_key(p).is_none());
    page_set_layout_key(p, "problems");
    assert_eq!(page_layout_key(p), Some("problems"));
    #[cfg(have_vte)]
    assert!(page_is_movable(&crate::support::vte_terminal::terminal_new())); // a terminal always moves
                                                                             // The notebook of a page: not of a widget inside one
    let nb = Notebook::new();
    let page = gtk4::Box::new(Orientation::Vertical, 0);
    let inner = label_new("inner");
    page.append(&inner);
    nb.append_page(&page, None::<&Widget>);
    assert_eq!(notebook_of_page(page.upcast_ref()), Some(nb));
    assert!(notebook_of_page(inner.upcast_ref()).is_none());
}

fn notebooks() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    assert_eq!(n_notebooks(app), 0);
    // A new notebook: its setup, the hook, the tab drop
    editor_set_notebook_hook(Some(hook));
    HOOKED.take();
    let nb = panel_notebook(app);
    assert_eq!(nb.widget_name(), "editor-notebook");
    assert!(nb.hexpands() && nb.vexpands());
    assert!(nb.is_scrollable());
    assert_eq!(nb.group_name().as_deref(), Some("editor-tabs"));
    assert_eq!(HOOKED.take(), std::slice::from_ref(&nb));
    assert!(!get_data_ptr(&nb, c"tab-drop").is_null());
    assert!(!get_data_ptr(&notebook(app), c"tab-drop").is_null());
    editor_set_notebook_hook(None);
    notebook_new(app);
    assert!(HOOKED.take().is_empty());
    // The switch-page handler connected (the real one: the tab shown is the
    // last focused one)
    page_in("x", &nb);
    let ty = tab_new(app, "y", &nb);
    app.set_last_focused(None);
    log_clear();
    set_current(&nb, 1);
    assert!(is_tab(app.editors.last_focused(), &ty));
    assert_log("");
    nb.remove_page(Some(1));
    remove_tab(app, &ty);
    app.set_last_focused(None);
    page_in("y", &nb);
    // The tree: boxes and paneds walked, in order
    let (a, b) = (Notebook::new(), Notebook::new());
    let paned = Paned::new(Orientation::Horizontal);
    paned.set_start_child(Some(&a));
    paned.set_end_child(Some(&b));
    let bx = gtk4::Box::new(Orientation::Vertical, 0);
    bx.append(&label_new("not one"));
    bx.append(&paned);
    to::<gtk4::Box>(slot(&app.editors.panel)).append(&bx);
    assert_eq!(app.editors.notebooks(), [nb.clone(), a.clone(), b]);
    // Pages inside a notebook's page are not walked
    a.append_page(&Notebook::new(), None::<&Widget>);
    assert_eq!(n_notebooks(app), 3);
    // notebook_of_page
    let x = nb.nth_page(Some(0)).unwrap();
    assert!(notebook_of_page(&x).as_ref() == Some(&nb));
    assert!(notebook_of_page(&slot(&app.explorer.tree_view)).is_none());
    assert!(notebook_of_page(&slot(&app.explorer.panel)).is_none()); // no notebook above
    let loose = label_new("loose").upcast::<Widget>();
    assert!(notebook_of_page(&loose).is_none());
    world_free(&w);
}

fn target() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    assert!(target_notebook(app).as_ref() == Some(&notebook(app)));
    let a = panel_notebook(app);
    let b = panel_notebook(app);
    assert!(target_notebook(app).as_ref() == Some(&a)); // the first
    app.editors.notebook.set(Some(&b));
    assert!(target_notebook(app).as_ref() == Some(&b));
    slot(&app.editors.panel).set_visible(false); // hidden: the preview
    assert!(target_notebook(app).as_ref() == Some(&notebook(app)));
    slot(&app.editors.panel).set_visible(true);
    // The tab last focused, while open
    let t = tab_new(app, "t", &a);
    app.set_last_focused(Some(&t));
    assert!(target_notebook(app).as_ref() == Some(&a));
    assert!(tab_notebook(app, &t).as_ref() == Some(&a));
    t.nb.clear(); // no notebook: not it, kept
    assert!(target_notebook(app).as_ref() == Some(&b));
    assert!(is_tab(app.editors.last_focused(), &t));
    assert!(tab_notebook(app, &t).as_ref() == Some(&b));
    t.nb.set(Some(&a));
    remove_tab(app, &t); // closed: forgotten
    assert!(target_notebook(app).as_ref() == Some(&b));
    assert!(app.editors.last_focused().is_none());
    app.editors.notebook.clear();
    assert!(target_notebook(app).as_ref() == Some(&a));
    let preview = notebook(app);
    to::<gtk4::Box>(slot(&app.editors.panel)).remove(&a);
    to::<gtk4::Box>(slot(&app.editors.panel)).remove(&b);
    app.frame.notebook.clear();
    assert!(target_notebook(app).is_none());
    app.frame.notebook.set(Some(&preview));
    world_free(&w);
}

fn split() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let nb = panel_notebook(app);
    let sides: [(PaneZone, Orientation, bool); 5] = [
        (PaneZone::Right, Orientation::Horizontal, false),
        (PaneZone::Left, Orientation::Horizontal, true),
        (PaneZone::Bottom, Orientation::Vertical, false),
        (PaneZone::Top, Orientation::Vertical, true),
        (PaneZone::Center, Orientation::Vertical, true),
    ];
    for (i, (side, orient, new_first)) in sides.into_iter().enumerate() {
        let par = parent(&nb);
        let was_start = is_paned(&par) && start_child(&par) == nb;
        let made = split_off(app, &nb, side);
        assert_eq!(made.widget_name(), "editor-notebook");
        let paned = parent(&nb);
        assert!(is_paned(&paned));
        assert!(parent(&made) == paned);
        assert!(paned.hexpands() && paned.vexpands());
        assert_eq!(orientation(&paned), orient);
        let p = to::<Paned>(&paned);
        let (first, second) = if new_first { (&made, &nb) } else { (&nb, &made) };
        assert!(start_child(&paned) == *first && end_child(&paned) == *second);
        assert!(p.resizes_start_child() && p.resizes_end_child());
        assert!(p.shrinks_start_child() && p.shrinks_end_child());
        // the paned took nb's place
        if i == 0 {
            assert!(parent(&paned) == slot(&app.editors.panel));
        } else if was_start {
            assert!(start_child(&par) == paned);
        } else {
            assert!(end_child(&par) == paned);
        }
    }
    assert_eq!(n_notebooks(app), 6);
    split_off(app, &nb, PaneZone::Bottom);
    assert_eq!(orientation(&parent(&nb)), Orientation::Vertical);
    assert!(start_child(&parent(&nb)) == nb);
    split_off(app, &nb, PaneZone::Right);
    assert_eq!(orientation(&parent(&nb)), Orientation::Horizontal);
    // In no parent: nothing
    let loose = Notebook::new();
    assert!(split_notebook(app, &loose, PaneZone::Right).is_none());
    world_free(&w);
}

fn cleanup() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // Ignored: the preview, no parent
    cleanup_notebook(app, notebook(app).upcast_ref());
    assert!(parent(notebook(app)) == slot(&app.preview.panel));
    let loose = Notebook::new();
    cleanup_notebook(app, loose.upcast_ref());
    // In the box: removed, editors.notebook cleared
    let a = panel_notebook(app);
    app.editors.notebook.set(Some(&a));
    cleanup_notebook(app, a.upcast_ref());
    assert!(slot(&app.editors.panel).first_child().is_none());
    assert!(!app.editors.notebook.is_set());
    // In a paned in the box: the sibling takes the paned's place; the
    // focus kept; editors.notebook the first one left
    let a = panel_notebook(app);
    let t = tab_new(app, "t", &a);
    let b = split_off(app, &a, PaneZone::Right);
    let c = split_off(app, &b, PaneZone::Bottom);
    spin(30);
    slot(&t.view).grab_focus();
    app.editors.notebook.set(Some(&b));
    cleanup_notebook(app, b.upcast_ref()); // in a paned in a paned
    let top = first(slot(&app.editors.panel));
    assert!(is_paned(&top));
    assert!(start_child(&top) == a);
    assert!(end_child(&top) == c);
    assert!(panel_nb(app) == a);
    assert!(focused(&w, &slot(&t.view)));
    // the start child going, as the end child: the other kept
    let d = split_off(app, &c, PaneZone::Top);
    cleanup_notebook(app, d.upcast_ref());
    assert!(end_child(&top) == c);
    app.editors.notebook.set(Some(&c));
    cleanup_notebook(app, a.upcast_ref());
    assert!(first(slot(&app.editors.panel)) == c);
    assert!(c.next_sibling().is_none());
    assert!(panel_nb(app) == c); // not the one removed
                                 // The focus in the notebook removed: none after
    let x = tab_new(app, "x", &c);
    spin(20);
    slot(&x.view).grab_focus();
    assert!(focused(&w, &slot(&x.view)));
    let _e = split_off(app, &c, PaneZone::Right);
    cleanup_notebook(app, c.upcast_ref());
    assert!(focus(&w.win).is_none());
    world_free(&w);
}

fn visibility() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // Nothing in the panel: hidden
    editor_update_panel_visibilities(app);
    assert!(!visible(slot(&app.editors.panel)));
    assert!(!app.editors.dedicated.get());
    assert!(!app.workspaces.layouts[0].editor_dedicated.get());
    assert!(visible(slot(&app.editors.paned))); // the preview shows
    assert_log("chrome;rebuilt;");
    // A tab there: shown
    let nb = panel_notebook(app);
    let t = tab_new(app, "t", &nb);
    editor_update_panel_visibilities(app);
    assert!(visible(slot(&app.editors.panel)));
    assert!(app.editors.dedicated.get());
    assert!(app.workspaces.layouts[0].editor_dedicated.get());
    assert!(!app.workspaces.layouts[1].editor_dedicated.get());
    // a tab of the preview does not count
    t.nb.set(app.frame.notebook.get().as_ref());
    editor_update_panel_visibilities(app);
    assert!(visible(slot(&app.editors.panel))); // its page is still there
    nb.remove_page(Some(0));
    t.nb.clear();
    editor_update_panel_visibilities(app);
    assert!(!visible(slot(&app.editors.panel)));
    // A page other than a tab keeps it
    page_in("term", &nb);
    editor_update_panel_visibilities(app);
    assert!(visible(slot(&app.editors.panel)));
    nb.remove_page(Some(0));
    // A tab in a notebook outside the box counts
    t.nb.set(Some(&w.term_nb));
    app.workspaces.layouts[0].editor_dedicated.set(false);
    app.workspaces.current.set(2); // no such workspace (two): its flags untouched
    editor_update_panel_visibilities(app);
    assert!(app.editors.dedicated.get());
    assert!(!app.workspaces.layouts[0].editor_dedicated.get());
    assert!(!app.workspaces.layouts[2].editor_dedicated.get());
    t.nb.clear();
    app.workspaces.current.set(-1);
    editor_update_panel_visibilities(app);
    assert!(!app.editors.dedicated.get());
    app.workspaces.current.set(0);
    // The panel was all that showed: the explorer back, focused
    slot(&app.explorer.panel).set_visible(false);
    slot(&app.preview.panel).set_visible(false);
    slot(&app.frame.terminal).set_visible(false);
    log_clear();
    GtkWindowExt::set_focus(&w.win, None::<&Widget>);
    editor_update_panel_visibilities(app);
    assert!(visible(slot(&app.explorer.panel)));
    assert!(app.workspaces.layouts[0].files_vis.get());
    assert!(!app.workspaces.layouts[1].files_vis.get());
    assert!(app_layout_held(app));
    assert!(focused(&w, &slot(&app.explorer.tree_view)));
    app_layout_release(app);
    spin(20);
    assert!(!visible(slot(&app.editors.paned))); // neither preview nor panel
    assert_log("chrome;rebuilt;");
    // Not while a workspace switches; not when another panel shows
    let cases: [(bool, bool, bool, bool); 4] = [
        (true, false, false, false),
        (false, true, false, false),
        (false, false, true, false),
        (false, false, false, true),
    ];
    for (switching, viewer, terms, left) in cases {
        slot(&app.explorer.panel).set_visible(left);
        app.workspaces.layouts[0].files_vis.set(false);
        app.workspaces.switching.set(switching);
        slot(&app.preview.panel).set_visible(viewer);
        slot(&app.frame.terminal).set_visible(terms);
        editor_update_panel_visibilities(app);
        assert_eq!(visible(slot(&app.explorer.panel)), left);
        assert!(!app.workspaces.layouts[0].files_vis.get());
        assert!(!app_layout_held(app));
        assert_eq!(visible(slot(&app.editors.paned)), viewer);
    }
    app.workspaces.switching.set(false);
    // Without the boxes: no crash; the explorer box alone
    let viewer = slot(&app.preview.panel);
    let terms = slot(&app.frame.terminal);
    let tree = slot(&app.explorer.tree_view);
    app.preview.panel.clear();
    app.frame.terminal.clear();
    app.explorer.tree_view.clear();
    editor_update_panel_visibilities(app);
    assert!(visible(slot(&app.explorer.panel)));
    app.preview.panel.set(Some(&viewer));
    app.frame.terminal.set(Some(&terms));
    app.explorer.tree_view.set(Some(&tree));
    world_free(&w);
}

fn reordered() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let nb = panel_notebook(app);
    let a = tab_new(app, "a", &nb);
    let b = tab_new(app, "b", &nb);
    a.nb.clear();
    b.nb.set(app.frame.notebook.get().as_ref());
    nb.reorder_child(&slot(&a.container), Some(1));
    assert!(nb_of(&a) == nb);
    assert!(nb_of(&b) == nb);
    // No tabs: nothing
    a.nb.clear();
    assert!(!a.nb.is_set());
    let editors = std::mem::take(&mut *app.editors.tabs.borrow_mut());
    app.editors.page_reordered(&nb);
    assert!(!a.nb.is_set());
    *app.editors.tabs.borrow_mut() = editors;
    world_free(&w);
}

fn git_page() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let nb = notebook(app);
    after_current_removed(app, &nb, true); // no Git tab
    git_tab_init(app);
    let git = git_tab_page(app).expect("the Git tab").upcast::<Widget>();
    git.set_visible(true); // (hidden without a repository)
    page_in("x", &notebook(app));
    let gp = nb.page_num(&git).unwrap();
    set_current(&nb, gp);
    after_current_removed(app, &nb, false);
    assert_eq!(current(&nb), gp);
    let other = panel_notebook(app);
    after_current_removed(app, &other, true);
    assert_eq!(current(&nb), gp);
    after_current_removed(app, &nb, true); // the Git tab came in front: the first page
    assert_eq!(current(&nb), 0);
    set_current(&nb, 2);
    after_current_removed(app, &nb, true);
    assert_eq!(current(&nb), 2);
    // Removing the current page in front of the Git tab
    let x = nb.nth_page(Some(2)).unwrap();
    set_current(&nb, 2);
    take_out_page(app, &x);
    assert_eq!(current(&nb), 0);
    // Moving the current tab away from in front of it: the same
    let t = tab_new(app, "t", &notebook(app));
    set_current(&nb, nb.page_num(&slot(&t.container)).unwrap());
    move_tab_to(app, &t, &panel_notebook(app), -1, true);
    assert_eq!(current(&nb), 0);
    world_free(&w);
}

fn move_tab() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let a = panel_notebook(app);
    let b = panel_notebook(app);
    let t = tab_new(app, "t", &a);
    let u = tab_new(app, "u", &a);
    let v = tab_new(app, "v", &b);
    spin(30);
    move_tab_to(app, &t, &a, -1, true);
    assert_pages(&a, "t* u");
    log_clear();
    // Into b at 0: current there, focused, last focused; draggable
    set_current(&a, 0);
    move_tab_to(app, &t, &b, 0, true);
    assert_pages(&a, "u*");
    assert_pages(&b, "t* v");
    assert!(nb_of(&t) == b);
    assert!(is_tab(app.editors.last_focused(), &t));
    assert!(b.tab_label(&slot(&t.container)) == t.tab_label.get());
    assert!(b.tab_is_reorderable(&slot(&t.container)));
    assert!(b.tab_is_detachable(&slot(&t.container)));
    spin(20);
    assert!(focused(&w, &slot(&t.view)));
    assert!(log_now().ends_with("chrome;rebuilt;"));
    // Appended; the notebook left empty goes (cleanup)
    move_tab_to(app, &u, &b, -1, true);
    assert_pages(&b, "t v u*");
    assert_eq!(n_notebooks(app), 1);
    // Left empty without cleanup: kept
    let c = panel_notebook(app);
    move_tab_to(app, &v, &c, -1, false);
    move_tab_to(app, &t, &c, -1, false);
    move_tab_to(app, &u, &c, -1, false);
    assert_eq!(n_notebooks(app), 2);
    assert_pages(&b, "");
    assert_pages(&c, "v t u*");
    // The preview left empty of tabs is never removed
    move_tab_to(app, &t, &notebook(app), -1, true);
    move_tab_to(app, &t, &c, 1, true);
    assert!(parent(notebook(app)) == slot(&app.preview.panel));
    assert_pages(&c, "v t* u");
    // Its notebook wrong: found in the preview
    set_current(&c, 0);
    move_tab_to(app, &v, &notebook(app), -1, true);
    v.nb.set(Some(c.upcast_ref()));
    move_tab_to(app, &v, &b, -1, true);
    assert_pages(&b, "v*");
    assert_eq!(notebook(app).page_num(&slot(&v.container)), None);
    // Not in its notebook nor the preview: nothing
    v.nb.set(Some(c.upcast_ref()));
    move_tab_to(app, &v, &notebook(app), -1, true);
    assert_pages(&b, "v*");
    v.nb.set(Some(b.upcast_ref()));
    // A tab not detachable is removed the same
    b.set_tab_detachable(&slot(&v.container), false);
    move_tab_to(app, &v, &c, -1, true);
    assert_pages(&c, "t u v*");
    assert_eq!(n_notebooks(app), 1);
    world_free(&w);
}

fn dedicated() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let t = tab_new(app, "t", &notebook(app));
    let u = tab_new(app, "u", &notebook(app));
    let editors = std::mem::take(&mut *app.editors.tabs.borrow_mut());
    editor_move_tab_dedicated(app, None); // no current tab (no tab at all)
    *app.editors.tabs.borrow_mut() = editors;
    assert_eq!(n_notebooks(app), 0);
    // To the panel: its notebook made, the preview back on its first page;
    // the current tab (the real editor_current_tab(): the last focused)
    app.set_last_focused(Some(&t));
    editor_move_tab_dedicated(app, None);
    assert!(app.editors.notebook.is_set());
    assert!(parent(panel_nb(app)) == slot(&app.editors.panel));
    assert_pages(&panel_nb(app), "t*");
    assert_pages(&notebook(app), "preview* u");
    assert!(visible(slot(&app.editors.panel)));
    // The panel's first notebook when editors.notebook is unset
    let first = panel_nb(app);
    app.editors.notebook.clear();
    editor_move_tab_dedicated(app, Some(&u));
    assert_pages(&first, "t u*");
    assert!(!app.editors.notebook.is_set());
    app.editors.notebook.set(Some(&first));
    // Back to the preview; the empty notebook goes
    editor_move_tab_dedicated(app, Some(&u));
    editor_move_tab_dedicated(app, Some(&t));
    assert_pages(&notebook(app), "preview u t*");
    assert_eq!(n_notebooks(app), 0);
    assert!(!visible(slot(&app.editors.panel)));
    // No notebook at all: nothing
    t.nb.clear();
    let preview = notebook(app);
    app.frame.notebook.clear();
    editor_move_tab_dedicated(app, Some(&t));
    app.frame.notebook.set(Some(&preview));
    world_free(&w);
}

fn directions() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let t = tab_new(app, "t", &notebook(app));
    let u = tab_new(app, "u", &notebook(app));
    spin(30);
    let editors = std::mem::take(&mut *app.editors.tabs.borrow_mut());
    editor_move_tab_direction(app, None, EditorMoveDirection::Right); // no current tab
    *app.editors.tabs.borrow_mut() = editors;
    // From the preview: toward it nothing, else the panel
    editor_move_tab_direction(app, Some(&t), EditorMoveDirection::Left);
    assert!(nb_of(&t) == notebook(app));
    app.set_last_focused(Some(&t));
    editor_move_tab_direction(app, None, EditorMoveDirection::Up);
    let a = panel_nb(app);
    assert!(nb_of(&t) == a);
    // A lone tab of a notebook with no neighbour: no split
    editor_move_tab_direction(app, Some(&t), EditorMoveDirection::Right);
    editor_move_tab_direction(app, Some(&t), EditorMoveDirection::Down);
    assert!(nb_of(&t) == a);
    assert!(parent(&a) == slot(&app.editors.panel));
    // Two tabs: split right, then the neighbour back left
    editor_move_tab_direction(app, Some(&u), EditorMoveDirection::Right);
    assert!(nb_of(&u) == a);
    editor_move_tab_direction(app, Some(&t), EditorMoveDirection::Right);
    let b = nb_of(&t);
    assert!(b != a);
    let paned = parent(&a);
    assert!(end_child(&paned) == b);
    assert_eq!(orientation(&paned), Orientation::Horizontal);
    spin(50);
    assert!(app.editors.neighbor_notebook(&a, EditorMoveDirection::Right).as_ref() == Some(&b));
    assert!(app.editors.neighbor_notebook(&b, EditorMoveDirection::Left).as_ref() == Some(&a));
    assert!(app.editors.neighbor_notebook(&a, EditorMoveDirection::Left).is_none());
    assert!(app.editors.neighbor_notebook(&a, EditorMoveDirection::Up).is_none());
    assert!(app.editors.neighbor_notebook(&a, EditorMoveDirection::Down).is_none());
    assert!(app.editors.neighbor_notebook(&notebook(app), EditorMoveDirection::Right).as_ref() == Some(&a)); // from outside
                                                                                                             // Up and down: splits of b, the neighbours above and below
    let v = tab_new(app, "v", &b);
    editor_move_tab_direction(app, Some(&v), EditorMoveDirection::Up);
    let c = nb_of(&v);
    let vp = parent(&c);
    assert_eq!(orientation(&vp), Orientation::Vertical);
    assert!(start_child(&vp) == c);
    spin(50);
    assert!(app.editors.neighbor_notebook(&b, EditorMoveDirection::Up).as_ref() == Some(&c));
    assert!(app.editors.neighbor_notebook(&c, EditorMoveDirection::Down).as_ref() == Some(&b));
    editor_move_tab_direction(app, Some(&v), EditorMoveDirection::Down); // to the neighbour; c goes
    assert!(nb_of(&v) == b);
    assert_eq!(n_notebooks(app), 2);
    editor_move_tab_direction(app, Some(&v), EditorMoveDirection::Down); // split below
    let d = nb_of(&v);
    assert!(end_child(&parent(&d)) == d);
    // Left past the last pane: into the preview
    spin(50);
    editor_move_tab_direction(app, Some(&u), EditorMoveDirection::Left);
    assert!(nb_of(&u) == notebook(app));
    // The preview on the right (swapped): right goes to it, left splits
    app.workspaces.layouts[0].editor_first.set(true);
    editor_move_tab_direction(app, Some(&u), EditorMoveDirection::Right);
    assert!(nb_of(&u) == notebook(app));
    editor_move_tab_direction(app, Some(&u), EditorMoveDirection::Left);
    assert!(nb_of(&u) != notebook(app));
    world_free(&w);
}

fn pages() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // Added: to a notebook (the preview's without the layout event)
    let p = page_new("p");
    log_clear();
    add_to(app, &notebook(app), &p, "p");
    assert_pages(&notebook(app), "preview p*");
    assert!(notebook(app).tab_is_detachable(&p));
    assert_log("chrome;rebuilt;"); // (no switch handler on this preview)
    let q = fixed_page("q");
    let nb = panel_notebook(app);
    add_to(app, &nb, &q, "q");
    assert!(page_is_movable(&q)); // made movable
    assert!(log_now().starts_with("layout;"));
    // add_page: the panel's notebook (of the tab last used, else the
    // first, made when there is none)
    let r = page_new("r");
    add(app, &r, "r");
    assert_pages(&nb, "q r*");
    assert!(panel_nb(app) == nb);
    let nb2 = split_off(app, &nb, PaneZone::Right);
    let t = tab_new(app, "t", &nb2);
    app.set_last_focused(Some(&t));
    add(app, &page_new("s"), "s");
    assert_pages(&nb2, "t s*");
    t.nb.set(app.frame.notebook.get().as_ref()); // in the preview: not that one
    add(app, &page_new("s2"), "s2");
    assert_pages(&nb, "q r s2*");
    remove_tab(app, &t); // closed: not that one
    t.nb.set(Some(&nb2));
    app.editors.notebook.clear();
    add(app, &page_new("s3"), "s3");
    assert_pages(&nb, "q r s2 s3*");
    list_push(&app.editors.tabs, &t);
    // add_page_like_file: the target notebook; the preview shown
    app.set_last_focused(None);
    app.editors.notebook.clear();
    let f = page_new("f");
    add_like(app, &f, "f");
    assert_pages(&nb, "q r s2 s3 f*"); // the panel's first
    slot(&app.editors.panel).set_visible(false);
    slot(&app.preview.panel).set_visible(false);
    log_clear();
    let gp = page_new("g");
    add_like(app, &gp, "g");
    assert_pages(&notebook(app), "preview p g*");
    assert!(visible(slot(&app.preview.panel)));
    assert!(app_layout_held(app));
    app_layout_release(app);
    assert!(log_now().ends_with("layout;chrome;rebuilt;"));
    assert!(visible(slot(&app.editors.panel))); // the panel's pages shown again
    slot(&app.editors.panel).set_visible(false);
    log_clear();
    add_like(app, &page_new("h"), "h");
    assert_eq!(log_now(), "chrome;rebuilt;"); // the preview shown already
                                              // No editor box: nothing
    let bx = slot(&app.editors.panel);
    app.editors.panel.clear();
    let none = page_new("none");
    add(app, &none, "none");
    add_like(app, &none, "none");
    assert!(none.parent().is_none());
    app.editors.panel.set(Some(&bx));
    slot(&app.editors.panel).set_visible(true);
    // Moved: with its label, current, draggable
    let label = notebook(app).tab_label(&gp);
    move_page(app, &gp, &nb2, 0);
    assert_pages(&nb2, "g* t s");
    assert!(nb2.tab_label(&gp) == label);
    assert!(nb2.tab_is_reorderable(&gp));
    move_page(app, &gp, &nb2, -1); // the same notebook: nothing
    move_page(app, &none, &nb2, -1); // in no notebook
    assert_pages(&nb2, "g* t s");
    nb2.set_tab_detachable(&gp, false);
    move_page(app, &gp, &notebook(app), -1);
    assert_pages(&notebook(app), "preview p h g*");
    // Removed: the notebook left empty goes
    take_out_page(app, &none);
    take_out_page(app, &gp);
    assert_pages(&notebook(app), "preview p h*");
    nb.set_tab_detachable(&q, false);
    take_out_page(app, &q);
    assert_pages(&nb, "r s2 s3 f*");
    let only = page_new("only");
    let nb3 = split_off(app, &nb2, PaneZone::Bottom);
    add_to(app, &nb3, &only, "o");
    assert_eq!(n_notebooks(app), 3);
    take_out_page(app, &only);
    assert_eq!(n_notebooks(app), 2);
    notebook(app).remove_page(Some(2));
    notebook(app).remove_page(Some(1));
    take_out_page(app, &notebook(app).nth_page(Some(0)).unwrap());
    assert!(parent(notebook(app)) == slot(&app.preview.panel)); // the preview stays
    world_free(&w);
}

fn other_pages() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    assert!(!editor_has_dockable_tabs(app));
    let fixed = fixed_page("fixed");
    notebook(app).append_page(&fixed, None::<&Widget>); // not movable
    assert!(!editor_has_dockable_tabs(app));
    let t = tab_new(app, "t", &notebook(app));
    assert!(editor_has_dockable_tabs(app)); // a tab
    app.editors.tabs.borrow_mut().clear();
    assert!(!editor_has_dockable_tabs(app)); // no tabs: its page is not movable
    page_in("a", &notebook(app));
    page_in("b", &notebook(app));
    assert!(editor_has_dockable_tabs(app));
    list_set(&app.editors.tabs, std::slice::from_ref(&t));
    page_set_movable(&slot(&t.container)); // still a tab: never taken
                                           // To the panel: the pages but the tabs; the preview on its first page
    set_current(&notebook(app), 2);
    editor_move_other_pages(app, true);
    let nb = panel_nb(app);
    assert_pages(&nb, "a b*");
    assert_pages(&notebook(app), "preview* fixed t");
    app.editors.tabs.borrow_mut().clear();
    assert!(editor_has_dockable_tabs(app)); // in the panel
    list_set(&app.editors.tabs, &[t]);
    // Back: the panel's notebooks left empty go
    let nb2 = split_off(app, &nb, PaneZone::Right);
    page_in("c", &nb2);
    let u = tab_new(app, "u", &nb2);
    editor_move_other_pages(app, false);
    assert_pages(&notebook(app), "preview fixed t a b c*");
    assert_eq!(n_notebooks(app), 1);
    assert!(nb_of(&u) == nb2);
    // Nothing to move: the preview's page kept
    set_current(&notebook(app), 1);
    editor_move_other_pages(app, false);
    move_tab_to(app, &u, &notebook(app), -1, true);
    set_current(&notebook(app), 1);
    notebook(app).remove_page(Some(5));
    notebook(app).remove_page(Some(4));
    notebook(app).remove_page(Some(3));
    editor_move_other_pages(app, true);
    assert_eq!(current(&notebook(app)), 1);
    // No editor box: nothing
    page_in("d", &notebook(app));
    let bx = slot(&app.editors.panel);
    app.editors.panel.clear();
    editor_move_other_pages(app, true);
    app.editors.panel.set(Some(&bx));
    assert_eq!(notebook(app).n_pages(), 5);
    world_free(&w);
}

fn page_directions() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let p = page_in("p", &notebook(app));
    let t = tab_new(app, "t", &notebook(app));
    let term = page_in("term", &w.term_nb);
    let fixed = fixed_page("fixed");
    notebook(app).append_page(&fixed, None::<&Widget>);
    spin(30);
    // Refused: a tab, not movable, in no notebook, the terminal panel
    assert!(!move_page_direction(app, &slot(&t.container), EditorMoveDirection::Right));
    page_set_movable(&slot(&t.container));
    assert!(!move_page_direction(app, &slot(&t.container), EditorMoveDirection::Right));
    assert!(!move_page_direction(app, &fixed, EditorMoveDirection::Right));
    let loose = page_new("loose");
    assert!(!move_page_direction(app, &loose, EditorMoveDirection::Right));
    assert!(!move_page_direction(app, &term, EditorMoveDirection::Right));
    let bx = slot(&app.editors.panel);
    app.editors.panel.clear();
    assert!(!move_page_direction(app, &term, EditorMoveDirection::Right));
    app.editors.panel.set(Some(&bx));
    log_clear();
    // From the preview: toward it nothing (but handled)
    assert!(move_page_direction(app, &p, EditorMoveDirection::Left));
    assert_pages(&notebook(app), "preview* p t fixed");
    assert!(log_now().starts_with("layout;"));
    // Else into the panel, the preview on its first page (not the next)
    set_current(&notebook(app), 1);
    assert!(move_page_direction(app, &p, EditorMoveDirection::Up));
    let a = panel_nb(app);
    assert_pages(&a, "p*");
    assert_pages(&notebook(app), "preview* t fixed");
    spin(20);
    assert!(focused(&w, &p));
    // Alone: no split; toward the preview: back into it, its notebook gone
    assert!(move_page_direction(app, &p, EditorMoveDirection::Right));
    assert_pages(&a, "p*");
    assert!(move_page_direction(app, &p, EditorMoveDirection::Left));
    assert_pages(&notebook(app), "preview t fixed p*");
    assert_eq!(n_notebooks(app), 0);
    assert!(!visible(slot(&app.editors.panel)));
    // Two pages: splits, then to the neighbours
    assert!(move_page_direction(app, &p, EditorMoveDirection::Down));
    let a = panel_nb(app);
    let q = page_in("q", &a);
    assert!(move_page_direction(app, &q, EditorMoveDirection::Right));
    let b = notebook_of_page(&q).unwrap();
    assert!(b != a);
    assert_eq!(orientation(&parent(&b)), Orientation::Horizontal);
    page_in("r", &b);
    assert!(move_page_direction(app, &q, EditorMoveDirection::Up));
    let c = notebook_of_page(&q).unwrap();
    assert!(start_child(&parent(&c)) == c);
    spin(50);
    assert!(move_page_direction(app, &q, EditorMoveDirection::Down)); // the neighbour; c goes
    assert!(notebook_of_page(&q).as_ref() == Some(&b));
    assert_eq!(n_notebooks(app), 2);
    assert!(move_page_direction(app, &q, EditorMoveDirection::Down)); // a split below
    let d = notebook_of_page(&q).unwrap();
    assert!(end_child(&parent(&d)) == d);
    spin(50);
    assert!(move_page_direction(app, &q, EditorMoveDirection::Left)); // the neighbour a
    assert!(notebook_of_page(&q).as_ref() == Some(&a));
    // No preview notebook: left stays
    let preview = notebook(app);
    app.frame.notebook.clear();
    spin(50);
    assert!(move_page_direction(app, &q, EditorMoveDirection::Left));
    assert!(notebook_of_page(&q).as_ref() == Some(&a));
    app.frame.notebook.set(Some(&preview));
    world_free(&w);
}

// ---------------------------------------------------------------------------
// Drops (the module's own tab drag)
// ---------------------------------------------------------------------------

fn drag(from: &Notebook, child: &Widget, to: &Notebook, fx: f64, fy: f64) {
    let gesture = controllers::<GestureDrag>(from).swap_remove(0);
    let tab = from.tab_label(child).expect("a tab");
    // A page just added or moved: wait for its tab's layout (slow under load)
    wait_for(Duration::from_secs(5), || tab.width() > 0 && to.height() > 0 && tab.is_mapped());
    let middle = graphene::Point::new(tab.width() as f32 / 2.0, tab.height() as f32 / 2.0);
    let start = tab.compute_point(from, &middle).expect("a place");
    let y = if fy < 0.0 { 10.0 } else { (fy * to.height() as f64) as f32 };
    let at = to.compute_point(from, &graphene::Point::new((fx * to.width() as f64) as f32, y)).expect("a place");
    let emit = |signal: &str, x: f64, y: f64| gesture.emit_by_name::<()>(signal, &[&x, &y]);
    let (dx, dy) = ((at.x() - start.x()) as f64, (at.y() - start.y()) as f64);
    emit("drag-begin", start.x() as f64, start.y() as f64);
    emit("drag-update", 0.0, 2.0);
    emit("drag-update", 0.0, 150.0); // away from the tab bar: the drag starts
    emit("drag-update", dx, dy);
    spin(20);
    emit("drag-end", dx, dy);
    if let Some(refill) = REFILL.take() {
        page_in("refill", &refill);
    }
    spin(20);
}

fn drops() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let t = tab_new(app, "t", &notebook(app));
    tab_new(app, "u", &notebook(app));
    let a = panel_notebook(app);
    let v = tab_new(app, "v", &a);
    spin(80);
    // A tab onto a notebook's page: moved into it
    drag(&notebook(app), &slot(&t.container), &a, 0.5, 0.5);
    assert_pages(&a, "v t*");
    assert!(nb_of(&t) == a);
    // Onto the tab bar of its own notebook: reordered there
    drag(&a, &slot(&t.container), &a, 0.02, -1.0);
    assert_pages(&a, "t* v");
    // Near an edge of the panel's notebook: a split, the tab in it
    drag(&a, &slot(&v.container), &a, 0.97, 0.5);
    let b = nb_of(&v);
    assert!(b != a);
    assert!(end_child(&parent(&a)) == b);
    spin(50);
    // The last tab of a notebook dropped elsewhere: that notebook goes
    // after the drop
    drag(&b, &slot(&v.container), &a, 0.5, 0.5);
    assert_pages(&a, "t v*");
    spin(50);
    assert_eq!(n_notebooks(app), 1);
    assert!(parent(&a) == slot(&app.editors.panel));
    // Its only tab near its own edge: nothing
    let c = split_off(app, &a, PaneZone::Bottom);
    move_tab_to(app, &v, &c, -1, true);
    spin(50);
    drag(&c, &slot(&v.container), &c, 0.97, 0.5);
    assert!(nb_of(&v) == c);
    assert_eq!(n_notebooks(app), 2);
    // Onto the preview: into it (no splits there)
    drag(&c, &slot(&v.container), &notebook(app), 0.97, 0.5);
    assert!(nb_of(&v) == notebook(app));
    spin(50);
    assert_eq!(n_notebooks(app), 1);
    // A movable page: into a notebook, near an edge (a split), back on its
    // own tab bar; the source left empty goes
    let p = page_in("p", &w.term_nb); // the terminal panel's: accepted
    spin(30);
    drag(&w.term_nb, &p, &a, 0.5, 0.5);
    assert_pages(&a, "t p*");
    assert!(focused(&w, &p));
    drag(&a, &p, &a, 0.5, 0.97);
    let d = notebook_of_page(&p).unwrap();
    assert!(d != a);
    assert!(end_child(&parent(&d)) == d);
    spin(50);
    drag(&d, &p, &d, 0.5, 0.97); // alone: nothing
    assert!(notebook_of_page(&p).as_ref() == Some(&d));
    page_in("q", &d);
    spin(30);
    drag(&d, &p, &d, 0.9, -1.0); // the tab bar of its own: reordered
    assert_pages(&d, "q p*");
    drag(&d, &p, &notebook(app), 0.5, 0.5);
    assert_pages(&notebook(app), "preview u v p*");
    let q = d.nth_page(Some(0)).unwrap();
    REFILL.set(Some(d.clone())); // not empty any more when its cleanup comes: kept
    drag(&d, &q, &notebook(app), 0.5, 0.5);
    spin(50);
    assert_eq!(n_notebooks(app), 2);
    let r = d.nth_page(Some(0)).unwrap();
    drag(&d, &r, &notebook(app), 0.5, 0.5);
    spin(50);
    assert_eq!(n_notebooks(app), 1);
    // A page neither a tab nor movable: not taken by another group, stays
    let fixed = fixed_page("fixed");
    let other = Notebook::new();
    other.set_group_name(Some("other"));
    to::<gtk4::Box>(slot(&app.frame.terminal)).append(&other);
    other.append_page(&fixed, Some(&label_new("fixed")));
    other.append_page(&label_new("second"), Some(&label_new("2")));
    other.set_tab_detachable(&fixed, true);
    enable_tab_drop(app, &other);
    spin(50);
    drag(&other, &fixed, &a, 0.5, 0.5);
    assert!(notebook_of_page(&fixed).as_ref() == Some(&other));
    world_free(&w);
}
