//! session_store: session and recent places.

#![forbid(unsafe_code)]

use crate::support::utf8::AsUtf8;
use crate::support::{tmp_dir, Suite};
use lookin::core::view_modes::SidebarView;
use lookin::core::view_modes::SortMode;
use lookin::workspace::layout_store::SavedLayout;
use lookin::workspace::session_store::*;
use std::path::Path;

pub const SUITE: Suite = Suite {
    name: "session_store",
    display: false,
    cases: &[
        ("session_round_trip", session_round_trip),
        ("session_layout", session_layout),
        ("snapshot_target", snapshot_target),
        ("recent", recent),
    ],
    ..Suite::BASE
};

/// RECENT_MAX (session_store.rs)
const RECENT_MAX: usize = 30;

fn c(p: &Path) -> Vec<u8> {
    p.to_str().unwrap().into()
}

fn s<T: AsUtf8 + ?Sized>(c: &T) -> &str {
    c.as_utf8().unwrap()
}

fn opt<T: AsUtf8>(c: &Option<T>) -> Option<&str> {
    c.as_ref().and_then(AsUtf8::as_utf8)
}

fn session_round_trip() {
    let dir = tmp_dir("session_XXXXXX");
    let path = dir.join("session.ini");
    let p = c(&path);
    assert!(session_load(&p).is_none()); // no file yet

    let mut ses = Session::new();
    ses.add_workspace(
        b"/w",
        &[b"/w/src", b"/w/odd;name"],
        Some(b"/w/src/a.c"),
        true,
        SortMode::Size,
        &[b"/w/src/a.c", b"/w/README.md"],
    )
    .view = SidebarView::Notes;
    ses.add_workspace(b"/home/u", &[], None, false, SortMode::Name, &[]);
    ses.add_workspace(b"/e", &[], Some(b""), false, SortMode::Name, &[]).view = SidebarView::Bookmarks; // an empty selection is none
    assert!(ses.workspaces[2].selected.is_none());
    ses.workspaces.pop();
    ses.current = 1;
    assert!(session_save(&ses, &p).is_ok());

    let ses = session_load(&p).expect("session");
    assert_eq!(ses.workspaces.len(), 2);
    assert_eq!(ses.current, 1);
    let w = &ses.workspaces[0];
    assert_eq!(s(&w.dir), "/w");
    assert_eq!(w.expanded.len(), 2);
    assert_eq!(s(&w.expanded[1]), "/w/odd;name"); // separators survive
    assert_eq!(opt(&w.selected), Some("/w/src/a.c"));
    assert!(w.show_hidden);
    assert_eq!(w.sort_mode, SortMode::Size);
    assert_eq!(w.view, SidebarView::Notes);
    assert_eq!(w.tabs.len(), 2);
    assert_eq!(s(&w.tabs[0]), "/w/src/a.c");
    let w = &ses.workspaces[1];
    assert_eq!(w.view, SidebarView::Files); // the files
    assert!(w.selected.is_none());
    assert!(w.expanded.is_empty());
    assert!(w.tabs.is_empty());

    // The current index stays in range
    std::fs::write(&path, "[Session]\nworkspaces=1\ncurrent=9\n[Workspace 1]\ndir=/x\n").unwrap();
    assert_eq!(session_load(&p).expect("session").current, 0);
    // A workspace without a folder is skipped; none left is no session
    std::fs::write(&path, "[Session]\nworkspaces=1\n[Workspace 1]\ndir=\n").unwrap();
    assert!(session_load(&p).is_none());
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn session_layout() {
    let dir = tmp_dir("session_XXXXXX");
    let path = dir.join("session.ini");
    let p = c(&path);
    let mut ses = Session::new();
    let tabs: [&[u8]; 2] = [b"/w/a.c", b"/w/b.c"];
    let w = ses.add_workspace(b"/w", &[], None, false, SortMode::Name, &tabs);
    w.preview_tabs = Some(Vec::from("[1*]"));
    w.editor_tabs = Some(Vec::from("H:0.400([0*!],[0])"));
    let mut l = SavedLayout::new(b"Session");
    l.files_vis = false;
    l.term_vis = true;
    l.main_frac = 0.3;
    l.terminals = String::from("H:0.500(T,T2)");
    w.panels = Some(l);
    ses.add_workspace(b"/old", &[], None, false, SortMode::Name, &tabs); // nothing more saved
    assert!(session_save(&ses, &p).is_ok());

    let ses = session_load(&p).expect("session");
    let w = &ses.workspaces[0];
    assert_eq!(opt(&w.preview_tabs), Some("[1*]"));
    assert_eq!(opt(&w.editor_tabs), Some("H:0.400([0*!],[0])"));
    let l = w.panels.as_ref().expect("panels");
    assert!(!l.files_vis);
    assert!(l.preview_vis);
    assert!(l.term_vis);
    assert!((l.main_frac - 0.3).abs() <= 1e-9);
    assert_eq!(s(&l.terminals), "H:0.500(T,T2)");
    let w = &ses.workspaces[1];
    assert!(w.preview_tabs.is_none());
    assert!(w.editor_tabs.is_none());
    assert!(w.panels.is_none());
    assert_eq!(w.tabs.len(), 2);
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn target_id(t: &str) -> Option<&str> {
    session_target_id(t.as_bytes()).map(|i| std::str::from_utf8(i).unwrap())
}

fn snapshot_target() {
    let t = session_target_make(b"0123abcd").expect("target");
    assert_eq!(t, b"lookinfiles-session://0123abcd");
    assert_eq!(session_target_id(&t), Some(&b"0123abcd"[..]));
    assert!(session_target_make(b"../etc").is_none());
    assert!(session_target_make(b"ABCD").is_none());
    assert!(session_target_make(b"").is_none());
    assert_eq!(target_id(""), None);
    assert_eq!(target_id("https://example.org"), None);
    assert_eq!(target_id("lookinfiles-session://"), None);
    assert_eq!(target_id("lookinfiles-session://../../x"), None);
    assert_eq!(target_id("lookinfiles-session://ab/cd"), None);

    let id = session_snapshot_new_id();
    assert_eq!(id.len(), 16);
    let made = session_target_make(&id).expect("a generated id is always valid");
    assert_eq!(session_target_id(&made), Some(&id[..]));
    let path = String::from_utf8(session_snapshot_path(&id).expect("snapshot path")).unwrap();
    assert!(path.ends_with(".ini"));
    assert!(path.contains("/sessions/"));
    assert!(session_snapshot_path(b"a/b").is_none());
    session_snapshot_remove(b"a/b"); // ignored
    session_snapshot_remove(&id); // missing file is fine
}

fn recent() {
    let mut r = RecentList::default();
    recent_list_add(&mut r.folders, b"/a");
    recent_list_add(&mut r.folders, b"/b");
    recent_list_add(&mut r.folders, b"/a"); // moves first, no duplicate
    recent_list_add(&mut r.folders, b""); // ignored
    assert_eq!(r.folders.len(), 2);
    assert_eq!(s(&r.folders[0]), "/a");
    assert_eq!(s(&r.folders[1]), "/b");
    for i in 0..RECENT_MAX + 5 {
        recent_list_add(&mut r.files, format!("/f{i}").as_bytes());
    }
    assert_eq!(r.files.len(), RECENT_MAX);

    let dir = tmp_dir("recent_XXXXXX");
    let path = dir.join("recent.ini");
    let p = c(&path);
    assert!(recent_list_save(&r, &p).is_ok());
    let back = recent_list_load(&p);
    assert_eq!(back, r);
    assert_eq!(back.folders.len(), 2);
    assert_eq!(back.files.len(), RECENT_MAX);
    assert_eq!(s(&back.files[0]), format!("/f{}", RECENT_MAX + 4));

    let r = recent_list_load(b"/nonexistent/recent.ini");
    assert!(r.folders.is_empty());
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}
