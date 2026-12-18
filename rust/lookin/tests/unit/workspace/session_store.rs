//! session_store: session and recent places.

use crate::support::garray::{ptr_item, ptr_len, ptr_str};
use crate::support::saved_layout::{fields, set_str};
use crate::support::{borrowed, cstr, owned, tmp_dir, CStrv, Suite};
use glib::ffi::{g_free, g_strdup, g_strv_length, GError};
use lookin::workspace::layout_store::saved_layout_new;
use lookin::workspace::session_store::*;
use std::ffi::{c_char, c_void};
use std::path::Path;
use std::ptr::{null, null_mut};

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

fn c(p: &Path) -> std::ffi::CString {
    cstr(p.to_str().unwrap())
}

/// String i of a NULL-terminated vector the struct keeps
///
/// # Safety
/// v is a live GStrv with more than i strings
unsafe fn at<'a>(v: *mut *mut c_char, i: usize) -> Option<&'a str> {
    unsafe { borrowed(*v.add(i)) }
}

/// Workspace i of a session
///
/// # Safety
/// s is a live Session
unsafe fn ws<'a>(s: *mut Session, i: usize) -> &'a SessionWorkspace {
    unsafe { ptr_item::<SessionWorkspace>((*s).workspaces.cast(), i) }
}

fn session_round_trip() {
    let dir = tmp_dir("session_XXXXXX");
    let path = dir.join("session.ini");
    let p = c(&path);
    // SAFETY: valid paths and vectors; the sessions are freed once read
    unsafe {
        assert!(session_load(p.as_ptr()).is_null()); // no file yet

        let s = session_new();
        let expanded = CStrv::new(&["/w/src", "/w/odd;name"]);
        let tabs = CStrv::new(&["/w/src/a.c", "/w/README.md"]);
        (*session_add_workspace(s, c"/w".as_ptr(), expanded.as_ptr(), c"/w/src/a.c".as_ptr(), 1, 2, tabs.as_ptr())).view = 2;
        session_add_workspace(s, c"/home/u".as_ptr(), null(), null(), 0, 0, null());
        (*s).current = 1;
        let mut err: *mut GError = null_mut();
        assert!(session_save(s, p.as_ptr(), (&mut err as *mut *mut GError).cast::<*mut c_void>()) != 0);
        assert!(err.is_null());
        session_free(s);

        let s = session_load(p.as_ptr());
        assert!(!s.is_null());
        assert_eq!(ptr_len((*s).workspaces.cast()), 2);
        assert_eq!((*s).current, 1);
        let w = ws(s, 0);
        assert_eq!(borrowed(w.dir), Some("/w"));
        assert_eq!(g_strv_length(w.expanded), 2);
        assert_eq!(at(w.expanded, 1), Some("/w/odd;name")); // separators survive
        assert_eq!(borrowed(w.selected), Some("/w/src/a.c"));
        assert!(w.show_hidden != 0);
        assert_eq!(w.sort_mode, 2);
        assert_eq!(w.view, 2);
        assert_eq!(g_strv_length(w.tabs), 2);
        assert_eq!(at(w.tabs, 0), Some("/w/src/a.c"));
        let w = ws(s, 1);
        assert_eq!(w.view, 0); // the files
        assert!(w.selected.is_null());
        assert_eq!(g_strv_length(w.expanded), 0);
        assert_eq!(g_strv_length(w.tabs), 0);
        session_free(s);

        // The current index stays in range
        std::fs::write(&path, "[Session]\nworkspaces=1\ncurrent=9\n[Workspace 1]\ndir=/x\n").unwrap();
        let s = session_load(p.as_ptr());
        assert!(!s.is_null());
        assert_eq!((*s).current, 0);
        session_free(s);
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn session_layout() {
    let dir = tmp_dir("session_XXXXXX");
    let path = dir.join("session.ini");
    let p = c(&path);
    // SAFETY: valid paths and vectors; the layout is handed to the workspace
    unsafe {
        let s = session_new();
        let tabs = CStrv::new(&["/w/a.c", "/w/b.c"]);
        let w = session_add_workspace(s, c"/w".as_ptr(), null(), null(), 0, 0, tabs.as_ptr());
        (*w).preview_tabs = g_strdup(c"[1*]".as_ptr());
        (*w).editor_tabs = g_strdup(c"H:0.400([0*!],[0])".as_ptr());
        (*w).panels = saved_layout_new(c"Session".as_ptr());
        let l = fields((*w).panels);
        l.files_vis = 0;
        l.term_vis = 1;
        l.main_frac = 0.3;
        set_str(&mut l.terminals, "H:0.500(T,T2)");
        session_add_workspace(s, c"/old".as_ptr(), null(), null(), 0, 0, tabs.as_ptr()); // nothing more saved
        assert!(session_save(s, p.as_ptr(), null_mut()) != 0);
        session_free(s);

        let s = session_load(p.as_ptr());
        assert!(!s.is_null());
        let w = ws(s, 0);
        assert_eq!(borrowed(w.preview_tabs), Some("[1*]"));
        assert_eq!(borrowed(w.editor_tabs), Some("H:0.400([0*!],[0])"));
        assert!(!w.panels.is_null());
        let l = fields(w.panels);
        assert!(l.files_vis == 0);
        assert!(l.preview_vis != 0);
        assert!(l.term_vis != 0);
        assert!((l.main_frac - 0.3).abs() <= 1e-9);
        assert_eq!(borrowed(l.terminals), Some("H:0.500(T,T2)"));
        let w = ws(s, 1);
        assert!(w.preview_tabs.is_null());
        assert!(w.editor_tabs.is_null());
        assert!(w.panels.is_null());
        assert_eq!(g_strv_length(w.tabs), 2);
        session_free(s);
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn target_id(t: Option<&std::ffi::CStr>) -> Option<String> {
    // SAFETY: NULL or a C string; the id points into it, copied at once
    unsafe { borrowed(session_target_id(t.map_or(null(), |t| t.as_ptr()))).map(str::to_string) }
}

fn snapshot_target() {
    // SAFETY: C strings; results g_malloc'd, freed by owned()
    unsafe {
        let t = session_target_make(c"0123abcd".as_ptr());
        assert_eq!(borrowed(t), Some("lookinfiles-session://0123abcd"));
        assert_eq!(borrowed(session_target_id(t)), Some("0123abcd"));
        g_free(t.cast());
        assert!(session_target_make(c"../etc".as_ptr()).is_null());
        assert!(session_target_make(c"ABCD".as_ptr()).is_null());
        assert!(session_target_make(c"".as_ptr()).is_null());
        assert_eq!(target_id(None), None);
        assert_eq!(target_id(Some(c"https://example.org")), None);
        assert_eq!(target_id(Some(c"lookinfiles-session://")), None);
        assert_eq!(target_id(Some(c"lookinfiles-session://../../x")), None);
        assert_eq!(target_id(Some(c"lookinfiles-session://ab/cd")), None);

        let id = session_snapshot_new_id();
        let made = session_target_make(id); // a generated id is always valid
        assert!(!made.is_null());
        assert_eq!(borrowed(session_target_id(made)), borrowed(id));
        g_free(made.cast());
        let path = owned(session_snapshot_path(id));
        let path = path.expect("snapshot path");
        assert!(path.ends_with(".ini"));
        assert!(path.contains("/sessions/"));
        assert!(session_snapshot_path(c"a/b".as_ptr()).is_null());
        session_snapshot_remove(c"a/b".as_ptr()); // ignored
        session_snapshot_remove(id); // missing file is fine
        g_free(id.cast());
    }
}

fn add(list: *mut lookin::glib::GPtrArray, path: &str) {
    let p = cstr(path);
    // SAFETY: a list of a RecentList, a C string (copied)
    unsafe { recent_list_add(list, p.as_ptr()) };
}

fn recent() {
    // SAFETY: the lists are live until freed
    unsafe {
        let r = recent_list_new();
        add((*r).folders, "/a");
        add((*r).folders, "/b");
        add((*r).folders, "/a"); // moves first, no duplicate
        assert_eq!(ptr_len((*r).folders.cast()), 2);
        assert_eq!(ptr_str((*r).folders.cast(), 0), "/a");
        assert_eq!(ptr_str((*r).folders.cast(), 1), "/b");
        for i in 0..RECENT_MAX + 5 {
            add((*r).files, &format!("/f{i}"));
        }
        assert_eq!(ptr_len((*r).files.cast()), RECENT_MAX);

        let dir = tmp_dir("recent_XXXXXX");
        let path = dir.join("recent.ini");
        let p = c(&path);
        assert!(recent_list_save(r, p.as_ptr(), null_mut()) != 0);
        recent_list_free(r);
        let r = recent_list_load(p.as_ptr());
        assert_eq!(ptr_len((*r).folders.cast()), 2);
        assert_eq!(ptr_len((*r).files.cast()), RECENT_MAX);
        assert_eq!(ptr_str((*r).files.cast(), 0), format!("/f{}", RECENT_MAX + 4));
        recent_list_free(r);

        let r = recent_list_load(c"/nonexistent/recent.ini".as_ptr());
        assert_eq!(ptr_len((*r).folders.cast()), 0);
        recent_list_free(r);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}
