//! editor_layout on the real editor modules (editor tabs, notebooks,
//! splits) and terminal panel (VTE terminals, their "shell" a fake that
//! waits): the panel's shape captured as text (files marker, terminal and
//! tool tabs, splits, "" when not dedicated), the tool pages' places, the
//! counts, the shape applied (tabs spread over the files panes by their
//! source pane, the split's share kept on the paned, a terminal from spare,
//! two views of a file in one pane: one closed), the tool pages placed in
//! the preview (its front tab kept), snapshots restored (splits, notebooks,
//! order, current pages, last focused tab) and compared (same_panes), file
//! tabs back in the pane of their rank, spare terminals taken in order.
//! Needs a display and VTE: skipped without.

use crate::support::Suite;
#[cfg(have_vte)]
use vte_cases::*;

pub const SUITE: Suite = Suite {
    name: "editor_layout",
    display: true,
    #[cfg(have_vte)]
    cases: &[
        ("capture", capture),
        ("apply", apply),
        ("two_views", two_views),
        ("place_tools", place_tools),
        ("snapshot", snapshot),
        ("ranks_spares_order", ranks_spares_order),
    ],
    #[cfg(not(have_vte))]
    cases: &[],
    #[cfg(have_vte)]
    init: Some(crate::support::panels_app::init),
    #[cfg(have_vte)]
    fini: Some(crate::support::panels_app::fini),
    ..Suite::BASE
};

#[cfg(have_vte)]
mod vte_cases {
    use crate::support::app::{label_page, notebook as preview_of, spin};
    use crate::support::display::no_display;
    use crate::support::editor::is_tab;
    use crate::support::gui::{ancestor, first, to};
    use crate::support::panels_app::{self, app, teardown, Panels};
    use gtk4::prelude::*;
    use gtk4::{glib, Notebook, Widget};
    use lookin::core::app_types::Tab;
    use lookin::editor::editor::{add_view, open_untitled};
    use lookin::editor::editor_defs::EDITOR_MODE_NOTEPAD;
    use lookin::editor::editor_notebooks as nbs;
    use lookin::terminal::term_layout::terminal_detach_tab;
    use lookin::terminal::terminal::terminal_add_tab;
    use lookin::widgets::pane_geometry::{PANE_ZONE_BOTTOM, PANE_ZONE_RIGHT};
    use lookin::workspace::editor_layout::*;
    use std::ffi::{c_int, CStr};

    fn setup() {
        panels_app::setup(&Panels { workspaces: 1, ..Panels::BASE });
    }

    /// The editor's first notebook, the preview's
    fn root() -> Notebook {
        to(app().editor_notebook.get().unwrap())
    }

    fn preview() -> Notebook {
        preview_of(app())
    }

    fn tab_in(nb: &Notebook) -> Tab {
        open_untitled(app(), Some(nb), EDITOR_MODE_NOTEPAD, None).expect("a tab")
    }

    // The key is kept, not copied (a static string)
    fn tool_page(nb: &Notebook, key: &'static CStr) -> Widget {
        let name = key.to_str().unwrap();
        let p: Widget = label_page(nb, name, name).upcast();
        nbs::page_set_movable(&p);
        nbs::page_set_layout_key(&p, key);
        p
    }

    fn capture_panel() -> String {
        String::from_utf8(editor_layout_capture(app())).unwrap()
    }

    fn capture_tools() -> String {
        String::from_utf8(editor_layout_capture_tools(app())).unwrap()
    }

    #[track_caller]
    fn assert_shape(pattern: &str) {
        let got = capture_panel();
        let (compile, run) = (glib::RegexCompileFlags::empty(), glib::RegexMatchFlags::empty());
        assert!(glib::Regex::match_simple(pattern, got.as_str(), compile, run), "capture {got}, not {pattern}");
    }

    /// The notebook holding page
    fn holder(page: &Widget) -> Option<Notebook> {
        page.parent().and_then(ancestor)
    }

    /// The notebook holding a tab
    fn pane(tab: &Tab) -> Notebook {
        holder(&container(tab)).expect("a notebook")
    }

    fn container(tab: &Tab) -> Widget {
        tab.container.get().expect("a tab's page")
    }

    fn split(nb: &Notebook, side: c_int) -> Notebook {
        nbs::split(app(), nb, side).expect("a new notebook")
    }

    fn add_terminal(nb: &Notebook) -> Widget {
        terminal_add_tab(app(), nb)
    }

    fn apply_text(text: &str) {
        editor_layout_apply(app(), text.as_bytes());
        spin(30);
    }

    fn apply_spare(text: &str, spare: Option<&mut Vec<Widget>>, tools: &str) {
        editor_layout_apply_spare(app(), text.as_bytes(), spare, tools.as_bytes());
        spin(30);
    }

    /// What the editor's box holds: a notebook, or the outer split
    fn top() -> Widget {
        first(app().editor_box.get().unwrap())
    }

    /// The outer split and its two sides
    fn top_split() -> (gtk4::Paned, Widget, Widget) {
        let top: gtk4::Paned = to(top());
        let (start, end) = (top.start_child().unwrap(), top.end_child().unwrap());
        (top, start, end)
    }

    fn n_editors() -> usize {
        app().editors.borrow().len()
    }

    pub fn capture() {
        if no_display() {
            return;
        }
        setup();
        assert_eq!(capture_panel(), ""); // nothing in the panel
        tab_in(&root());
        let right = split(&root(), PANE_ZONE_RIGHT);
        add_terminal(&root());
        tool_page(&right, c"build");
        tab_in(&right);
        tool_page(&preview(), c"problems");
        spin(50);
        assert_shape("^H:0\\.[0-9]{3}\\(\\[0,t\\],\\[0,o\\]\\)$");
        assert_eq!(capture_tools(), "problems=p;build=e1");
        assert_eq!(editor_layout_file_count(app()), 2);
        assert_eq!(editor_layout_terminal_count(app()), 1);
        // A canvas-like page counts as a file, a fixed page not at all
        nbs::page_set_movable(label_page(&preview(), "canvas", "Canvas").upcast_ref());
        label_page(&right, "fixed", "Fixed");
        assert_eq!(editor_layout_file_count(app()), 3);
        app().editor_dedicated.set(false);
        assert_eq!(capture_panel(), "");
        assert_eq!(capture_tools(), "problems=p"); // the panel is not shown
        assert_eq!(editor_layout_wanted_terminals(b"H:0.500([t,t],V:0.300([0,t],[o]))"), 3);
        assert_eq!(editor_layout_wanted_terminals(b""), 0);
        assert_eq!(editor_layout_wanted_terminals(b"garbage("), 0);
        teardown();
    }

    pub fn apply() {
        if no_display() {
            return;
        }
        setup();
        let (a, b, c) = (tab_in(&root()), tab_in(&root()), tab_in(&root()));
        let vte = add_terminal(&root());
        spin(30);
        // Three files panes: each takes a tab (not the current one first)
        apply_text("H:0.300([0],V:0.600([0],[0,t]))");
        let (outer, _, inner) = top_split();
        let frac = lookin::gtk_glue::paned_frac_data(&outer).expect("the share");
        assert!((frac - 0.3).abs() < 1e-9);
        assert!(pane(&a) != pane(&b) && pane(&b) != pane(&c) && pane(&a) != pane(&c));
        assert!(a.nb.get().as_ref() == Some(pane(&a).upcast_ref()));
        assert!(holder(&vte).map(Cast::upcast) == to::<gtk4::Paned>(inner).end_child());
        assert_eq!(editor_layout_terminal_count(app()), 1);
        // Back to one pane: everything in it, the terminal stacked after the files
        apply_text("[0]");
        assert!(top().is::<Notebook>());
        assert!(holder(&vte) == Some(pane(&a)));
        assert!(pane(&a) == pane(&b) && pane(&b) == pane(&c));
        assert!(a.nb.get().as_ref() == Some(pane(&a).upcast_ref()));
        assert_eq!(pane(&a).n_pages(), 4);
        // A terminal tab wanted: one from spare first
        let held = terminal_detach_tab(&vte).expect("the terminal");
        let mut spare = vec![held.clone()];
        apply_spare("V:0.500([0],[t])", Some(&mut spare), "");
        assert!(spare.is_empty());
        assert!(holder(&held).is_some_and(|nb| nb != pane(&a)));
        // Invalid text: nothing changes
        apply_text("garbage(");
        assert!(top().is::<gtk4::Paned>());
        teardown();
    }

    pub fn two_views() {
        if no_display() {
            return;
        }
        setup();
        let a = tab_in(&root());
        let right = split(&root(), PANE_ZONE_RIGHT);
        let v = add_view(app(), &a, &right).expect("a tab");
        assert_eq!(n_editors(), 2);
        app().set_last_focused(Some(&v));
        // With spare (a preview): both stay
        apply_spare("[0]", Some(&mut Vec::new()), "");
        assert_eq!(n_editors(), 2);
        // Applied: the second view of the file closes, the focus goes to the first
        apply_text("[0]");
        assert_eq!(n_editors(), 1);
        assert!(is_tab(app().last_focused(), &a));
        teardown();
    }

    pub fn place_tools() {
        if no_display() {
            return;
        }
        setup();
        label_page(&preview(), "front", "Front");
        preview().set_current_page(Some(1));
        tab_in(&root());
        let p = tool_page(&root(), c"problems");
        let q = tool_page(&root(), c"build");
        editor_layout_place_tools(app(), b"problems=p;build=e0");
        assert!(holder(&p) == Some(preview()));
        assert!(holder(&q) == Some(root()));
        assert_eq!(preview().current_page(), Some(1));
        assert_eq!(preview().page_num(&p), Some(2));
        // Applied with tools: the preview's tool page goes to its pane
        apply_spare("H:0.500([0],[o])", None, "problems=e1");
        let (_, _, end) = top_split();
        assert!(holder(&p).map(Cast::upcast).as_ref() == Some(&end));
        editor_layout_place_tools(app(), b"");
        assert!(holder(&p).map(Cast::upcast).as_ref() == Some(&end));
        teardown();
    }

    fn snap() -> EditorSnapshot {
        editor_layout_snapshot(app())
    }

    fn restore(s: &EditorSnapshot, spare: Option<&mut Vec<Widget>>) {
        editor_layout_restore(app(), s, spare);
    }

    use editor_snapshot_same_panes as same;

    pub fn snapshot() {
        if no_display() {
            return;
        }
        setup();
        let (a, b) = (tab_in(&root()), tab_in(&root()));
        let right = split(&root(), PANE_ZONE_BOTTOM);
        let c = tab_in(&right);
        let vte = add_terminal(&right);
        let d = tab_in(&preview());
        root().set_current_page(Some(0));
        right.set_current_page(Some(0));
        app().set_last_focused(Some(&b));
        spin(30);
        let s0 = snap();
        assert!(same(&s0, &snap()));
        assert!(same(&s0, &s0));
        // Everything in one pane, reordered
        apply_text("[0,t]");
        nbs::move_tab(app(), &d, &root(), 0, false);
        app().set_last_focused(Some(&c));
        assert!(!same(&s0, &snap()));
        // Put back as taken
        restore(&s0, None);
        spin(30);
        let (outer, start, end) = top_split();
        assert_eq!(outer.orientation(), gtk4::Orientation::Vertical);
        let (first, second): (Notebook, Notebook) = (to(start), to(end));
        assert!(pane(&a) == first && pane(&b) == first);
        assert_eq!(first.page_num(&container(&a)), Some(0));
        assert_eq!(first.page_num(&container(&b)), Some(1));
        assert_eq!(first.current_page(), Some(0));
        assert!(pane(&c) == second && holder(&vte).as_ref() == Some(&second));
        assert!(pane(&d) == preview());
        assert!(is_tab(app().last_focused(), &b));
        assert!(same(&s0, &snap()));
        // A terminal not in the snapshot goes to spare with one
        let extra = add_terminal(&first);
        let mut spare = Vec::new();
        restore(&s0, Some(&mut spare));
        assert!(spare == [extra.clone()]);
        assert!(extra.parent().is_none());
        teardown();
    }

    /// Each file tab goes back to the pane of its rank; the spare terminals
    /// are taken first to last; a snapshot puts the order of a notebook's
    /// tabs back
    pub fn ranks_spares_order() {
        if no_display() {
            return;
        }
        setup();
        let a = tab_in(&root());
        let right = split(&root(), PANE_ZONE_RIGHT);
        let (b, c) = (tab_in(&right), tab_in(&right));
        apply_text("H:0.500([0],[0])");
        let (_, start, end) = top_split();
        let (first, second): (Notebook, Notebook) = (to(start), to(end));
        assert!(pane(&a) == first);
        assert!(pane(&b) == second && pane(&c) == second);
        // Two terminals out of a snapshot go to spare, then come back in that order
        let s0 = snap();
        let (x, y) = (add_terminal(&first), add_terminal(&first));
        let mut spare = Vec::new();
        restore(&s0, Some(&mut spare));
        assert_eq!(spare.len(), 2);
        let (taken, left) = (spare[0].clone(), spare[1].clone());
        assert!((taken == x && left == y) || (taken == y && left == x));
        apply_spare("[0,t]", Some(&mut spare), "");
        assert!(spare == [left]);
        assert!(taken.parent().is_some());
        // The order of the preview's tabs put back
        let (d, e) = (tab_in(&preview()), tab_in(&preview()));
        let pv = preview();
        let (pd, pe) = (pv.page_num(&container(&d)), pv.page_num(&container(&e)));
        assert!(pd < pe);
        let s1 = snap();
        pv.reorder_child(&container(&e), Some(0));
        let later = label_page(&pv, "later", "Later"); // not in the snapshot: after its pages
        restore(&s1, None);
        spin(30);
        assert_eq!(pv.page_num(&later), Some(pv.n_pages() - 1));
        assert_eq!(pv.page_num(&container(&d)), pd);
        assert_eq!(pv.page_num(&container(&e)), pe);
        teardown();
    }
}
