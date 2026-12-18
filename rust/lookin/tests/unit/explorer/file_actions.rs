//! Unit tests of file_actions (rust/lookin/src/explorer/file_actions.rs) on
//! a folder of the test (HOME), with the dialogs answered from a timeout:
//! new file and new folder (the parent folder shown with '~', from the
//! selected folder or the selected file's folder, a name refused with '/'
//! or "..", a parent refused when missing or a file, relative to base_dir,
//! a file kept when it exists, the folders expanded, the file opened);
//! rename (the name selected without its extension, the same name, a name
//! refused, a name taken, the error dialogs); trash (the confirmation,
//! Cancel by default); only a file or folder of the files view, not
//! base_dir; on a remote machine (this program is the ssh it runs, through
//! a small script that adds the suite's -p; SFTP served from a folder of
//! the test, support/sftp_test_server.rs): new file and folder over SFTP, a
//! delete for good. The files opened are seen by the editor's open hook.
//! Needs a display: skipped without one.

use crate::support::app::{app_new, gstr};
use crate::support::display::no_display;
use crate::support::sftp_test_server::{server_main, Server};
use crate::support::{borrowed, cstr, iterate, owned, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::app_events_free;
use lookin::core::app_types::AppData;
use lookin::core::ssh_session::{ssh_session_control_path, ssh_session_set_program, SshTarget};
use lookin::core::vfs::{vfs_mount, vfs_unmount};
use lookin::editor::editor::editor_set_open_hook;
use lookin::explorer::explorer_row::{explorer_row_append, ExplorerRow};
use lookin::explorer::explorer_tree::*;
use lookin::explorer::file_actions::*;
use lookin::widgets::dialog::{app_dialog_dismiss_top, app_dialog_get_type, app_dialog_response, app_dialog_window_overlay_new};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "file_actions",
    display: true,
    cases: &[("create", create), ("rename", rename), ("trash", trash), ("remote", remote)],
    init: Some(init),
    fini: Some(fini),
};

// APP_RESPONSE_* (widgets/dialog.h)
const APP_RESPONSE_OK: c_int = -5;
const APP_RESPONSE_CANCEL: c_int = -6;
// SidebarView (core/app_types.h)
const SIDEBAR_VIEW_FILES: c_int = 0;
const SIDEBAR_VIEW_BOOKMARKS: c_int = 1;

const HOST: &str = "file-actions-test-host";
const REMOTE: &str = "/virtual/fa";

type Row = *mut ExplorerRow;
type W = *mut GtkWidget;

static ROOT: OnceLock<String> = OnceLock::new();

/// An answer: the texts typed (None: as they are) and the response
/// (0: OK, 1: Cancel, 2: dismissed)
type Answer = (Option<&'static str>, Option<&'static str>, i32);

thread_local! {
    /// The dialogs and the files opened
    static SEEN: RefCell<String> = const { RefCell::new(String::new()) };
    static WIN: Cell<W> = const { Cell::new(null_mut()) };
    static ANSWERS: RefCell<Vec<Answer>> = const { RefCell::new(Vec::new()) };
    static NEXT: Cell<usize> = const { Cell::new(0) };
}

fn root() -> &'static str {
    ROOT.get().unwrap()
}

/// Called as ssh: an argument names the test's host
fn is_ssh_call(args: &[String]) -> bool {
    let n = args.len();
    (1..n.saturating_sub(1)).any(|i| args[i].contains(HOST))
}

fn init() {
    let args: Vec<String> = std::env::args().collect();
    if is_ssh_call(&args) {
        let n = args.len();
        if args[n - 1] == "sftp" && args[n - 3] == "-s" {
            server_main(Server { fd: 0, out_fd: 1, ..Server::default() });
            std::process::exit(0);
        }
        let e = std::process::Command::new("/bin/sh").arg("-c").arg(&args[n - 1]).exec();
        eprintln!("{e}");
        std::process::exit(127);
    }
    let root: PathBuf = tmp_dir("test-file-actions-XXXXXX");
    setenv("HOME", root.to_str().unwrap());
    setenv("XDG_DATA_HOME", root.join(".data").to_str().unwrap());
    // This program again, for this suite (its init then serves); kept out
    // of root, whose listings the cases check
    let program = PathBuf::from(format!("{}-ssh", root.display()));
    let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
    std::fs::write(&program, format!("#!/bin/sh\nexec '{}' -p /file_actions \"$@\"\n", exe.display())).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let p = cstr(program.to_str().unwrap());
    // SAFETY: a C string, copied; a hook of the right signature
    unsafe {
        ssh_session_set_program(p.as_ptr());
        editor_set_open_hook(Some(on_open));
    }
    ROOT.set(root.to_str().unwrap().to_string()).unwrap();
}

fn fini() {
    if std::fs::remove_dir_all(root()).is_err() {
        eprintln!("cannot remove {}", root());
    }
    let _ = std::fs::remove_file(format!("{}-ssh", root()));
}

fn seen_push(s: &str) {
    SEEN.with_borrow_mut(|seen| seen.push_str(s));
}

fn s(p: *const c_char) -> &'static str {
    // SAFETY: NULL or a live C string
    unsafe { borrowed(p) }.unwrap_or("")
}

/// The editor's open hook (a file without a tab): the file opened
unsafe extern "C" fn on_open(_app: *mut AppData, name: *const c_char, full: *const c_char, _dedicated: c_int) -> c_int {
    let full = s(full);
    seen_push(&format!("[open {} {}]", s(name), full.strip_prefix(root()).unwrap_or(full)));
    1
}

fn is_a(w: W, t: gffi::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn children(w: W) -> Vec<W> {
    crate::support::widget_tree::children(w)
}

fn find_dialog(w: W) -> W {
    let mut found = if is_a(w, app_dialog_get_type()) { w } else { null_mut() };
    for c in children(w) {
        let inner = find_dialog(c);
        if !inner.is_null() {
            found = inner;
        }
    }
    found
}

fn describe(w: W, out: &mut String, entries: &mut Vec<W>) {
    // SAFETY: live widgets
    unsafe {
        if is_a(w, g::gtk_entry_get_type()) {
            entries.push(w);
            return;
        }
        if is_a(w, g::gtk_button_get_type()) {
            let star = if g::gtk_widget_has_css_class(w, c"default".as_ptr()) != 0 { "*" } else { "" };
            out.push_str(&format!(" <{}{}>", s(g::gtk_button_get_label(w.cast())), star));
            return;
        }
        if is_a(w, g::gtk_label_get_type()) {
            let t = s(g::gtk_label_get_text(w.cast()));
            out.push_str(&format!(" '{}'", if t.starts_with(root()) { "<root>" } else { t }));
        }
    }
    for c in children(w) {
        describe(c, out, entries);
    }
}

fn win_child() -> W {
    // SAFETY: the test window
    unsafe { g::gtk_window_get_child(WIN.get().cast()) }
}

unsafe extern "C" fn drive(_data: *mut c_void) -> gffi::gboolean {
    let dialog = find_dialog(win_child());
    if dialog.is_null() {
        return gffi::GTRUE;
    }
    let mut out = String::from("[");
    let mut entries = Vec::new();
    describe(dialog, &mut out, &mut entries);
    // SAFETY: the dialog's entries
    unsafe {
        for &e in &entries {
            let (mut start, mut end) = (0, 0);
            // The selection as the dialog opens (a focus grabbed again later
            // selects or not by the focus GTK thinks the entry had)
            if NEXT.get() == 0 {
                g::gtk_editable_get_selection_bounds(e.cast(), &mut start, &mut end);
            }
            let error = if g::gtk_widget_has_css_class(e, c"error".as_ptr()) != 0 { " error" } else { "" };
            out.push_str(&format!(" {{{} {}-{}{}}}", s(g::gtk_editable_get_text(e.cast())), start, end, error));
        }
    }
    out.push(']');
    seen_push(&out);
    let n = ANSWERS.with_borrow(Vec::len);
    // SAFETY: the dialog and its entries, the test window
    unsafe {
        if NEXT.get() >= n {
            app_dialog_response(dialog.cast(), APP_RESPONSE_CANCEL);
            return gffi::GTRUE;
        }
        let a = ANSWERS.with_borrow(|v| v[NEXT.get()]);
        NEXT.set(NEXT.get() + 1);
        if let (Some(name), Some(&e)) = (a.0, entries.first()) {
            let t = cstr(name);
            g::gtk_editable_set_text(e.cast(), t.as_ptr());
        }
        if let (Some(parent), true) = (a.1, entries.len() >= 2) {
            let t = cstr(parent);
            g::gtk_editable_set_text(entries[1].cast(), t.as_ptr());
        }
        match a.2 {
            0 => app_dialog_response(dialog.cast(), APP_RESPONSE_OK),
            1 => app_dialog_response(dialog.cast(), APP_RESPONSE_CANCEL),
            _ => app_dialog_dismiss_top(WIN.get().cast()),
        }
    }
    gffi::GTRUE
}

fn settle() {
    let end = Instant::now() + Duration::from_millis(40);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

type Action = unsafe extern "C" fn(*mut AppData) -> *mut c_char;

/// Run an action with its dialogs answered; an error dialog shown after it
/// described and closed. The path returned, relative to root, and what was
/// seen.
fn act(app: *mut AppData, action: Action, list: &[Answer]) -> (Option<String>, String) {
    ANSWERS.set(list.to_vec());
    NEXT.set(0);
    SEEN.with_borrow_mut(String::clear);
    // SAFETY: a callback of a timeout's signature; the app of the case
    let path = unsafe {
        let id = gffi::g_timeout_add(10, Some(drive), null_mut());
        let path = owned(action(app));
        gffi::g_source_remove(id);
        path
    };
    settle();
    let err = find_dialog(win_child());
    if !err.is_null() {
        let mut out = String::from("[after");
        let mut entries = Vec::new();
        describe(err, &mut out, &mut entries);
        out.push(']');
        seen_push(&out);
        // SAFETY: the test window
        unsafe { app_dialog_dismiss_top(WIN.get().cast()) };
        settle();
    }
    let seen = SEEN.with_borrow(String::clone);
    let rel = path.map(|p| p.strip_prefix(root()).map(str::to_string).unwrap_or(p));
    (rel, seen)
}

fn at(rel: &str) -> String {
    if rel.is_empty() {
        root().to_string()
    } else {
        format!("{}/{}", root(), rel)
    }
}

fn there(rel: &str) -> bool {
    std::path::Path::new(&at(rel)).exists()
}

struct World {
    app: *mut AppData,
    tree: Tree,
}

fn world_new() -> World {
    let app = app_new();
    // SAFETY: GTK started; a zeroed AppData
    unsafe {
        let tree = explorer_tree_new();
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 600, 500);
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), explorer_tree_get_widget(tree).cast());
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(scroll));
        g::gtk_window_present(win.cast());
        WIN.set(win);
        (*app).window = win.cast();
        (*app).tree = tree;
        (*app).sidebar_view = SIDEBAR_VIEW_FILES;
        (*app).base_dir = gstr(&at("w"));
        (*app).expanded_paths = gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free), None).cast();
        settle();
        World { app, tree }
    }
}

fn world_free(w: &World) {
    // SAFETY: the world's window, tree and app
    unsafe {
        g::gtk_window_destroy(WIN.get().cast());
        WIN.set(null_mut());
        gobject::g_object_unref(w.tree.cast());
        gffi::g_hash_table_destroy((*w.app).expanded_paths.cast());
        gffi::g_free((*w.app).base_dir.cast());
        app_events_free(w.app);
        gffi::g_free(w.app.cast());
    }
}

fn set_base_dir(w: &World, dir: &str) {
    // SAFETY: the world's app
    unsafe {
        gffi::g_free((*w.app).base_dir.cast());
        (*w.app).base_dir = gstr(dir);
    }
}

fn row(w: &World, ty: &str, rel: &str) -> Row {
    let p = if rel.starts_with('/') { rel.to_string() } else { at(rel) };
    let name = std::path::Path::new(&p).file_name().map_or(p.clone(), |n| n.to_str().unwrap().to_string());
    let (t, n, pc) = (cstr(ty), cstr(&name), cstr(&p));
    // SAFETY: the world's tree, C strings
    unsafe { explorer_row_append(explorer_tree_get_root(w.tree), t.as_ptr(), n.as_ptr(), n.as_ptr(), pc.as_ptr()) }
}

fn select(w: &World, r: Row) {
    // SAFETY: the world's tree, a row of it
    unsafe { explorer_tree_select(w.tree, r) };
}

fn make(rel: &str, dir: bool) {
    let p = at(rel);
    if dir {
        std::fs::create_dir_all(&p).unwrap();
    } else {
        std::fs::create_dir_all(std::path::Path::new(&p).parent().unwrap()).unwrap();
        std::fs::write(&p, "x").unwrap();
    }
}

fn expanded(w: &World, rel: &str) -> bool {
    let p = cstr(&at(rel));
    // SAFETY: the world's table
    unsafe { gffi::g_hash_table_contains((*w.app).expanded_paths.cast(), p.as_ptr().cast()) != 0 }
}

fn expanded_size(w: &World) -> u32 {
    // SAFETY: the world's table
    unsafe { gffi::g_hash_table_size((*w.app).expanded_paths.cast()) }
}

fn create() {
    if no_display() {
        return;
    }
    make("w/d", true);
    make("w/f.txt", false);
    let w = world_new();
    // Nothing selected: in base_dir, shown with '~'; the name trimmed
    let (got, dialogs) = act(w.app, file_action_new_file, &[(Some("  n.txt  "), None, 0)]);
    assert_eq!(got.as_deref(), Some("/w/n.txt"));
    assert_eq!(dialogs, "[ 'New File' 'Name' 'Parent folder' <_Cancel> <_Create*> { 0-0} {~/w 0-0}][open n.txt /w/n.txt]");
    assert!(there("w/n.txt"));
    assert_eq!(expanded_size(&w), 0); // base_dir: not expanded
    // A file there already: kept as it is
    let f = at("w/f.txt");
    std::fs::write(&f, "keep").unwrap();
    let (got, _) = act(w.app, file_action_new_file, &[(Some("f.txt"), None, 0)]);
    assert_eq!(got.as_deref(), Some("/w/f.txt"));
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "keep");
    // A folder selected: in it; a name refused, then a parent refused
    // (missing, then a file), then one relative to base_dir
    select(&w, row(&w, "dir", "w/d"));
    let (got, dialogs) = act(
        w.app,
        file_action_new_folder,
        &[(Some("a/b"), None, 0), (Some(".."), None, 0), (Some("sub"), Some("~/w/missing"), 0), (None, Some("~/w/f.txt"), 0), (None, Some("d"), 0)],
    );
    assert_eq!(got.as_deref(), Some("/w/d/sub"));
    assert_eq!(
        dialogs,
        concat!(
            "[ 'New Folder' 'Name' 'Parent folder' <_Cancel> <_Create*> {folder 0-6} {~/w/d 0-0}]",
            "[ 'New Folder' 'Name' 'Parent folder' <_Cancel> <_Create*> {a/b 0-0 error} {~/w/d 0-0}]",
            "[ 'New Folder' 'Name' 'Parent folder' <_Cancel> <_Create*> {.. 0-0 error} {~/w/d 0-0}]",
            "[ 'New Folder' 'Name' 'Parent folder' <_Cancel> <_Create*> {sub 0-0} {~/w/missing 0-0 error}]",
            "[ 'New Folder' 'Name' 'Parent folder' <_Cancel> <_Create*> {sub 0-0} {~/w/f.txt 0-0 error}]"
        )
    );
    assert!(std::path::Path::new(&f).is_file());
    assert!(there("w/d/sub"));
    assert!(expanded(&w, "w/d"));
    assert!(expanded(&w, "w/d/sub"));
    // A file selected: in its folder; "~" alone for HOME
    // SAFETY: the world's table
    unsafe { gffi::g_hash_table_remove_all((*w.app).expanded_paths.cast()) };
    select(&w, row(&w, "file", "w/d/sub"));
    let (got, dialogs) = act(w.app, file_action_new_file, &[(Some("top.md"), Some("~"), 0)]);
    assert_eq!(got.as_deref(), Some("/top.md"));
    assert!(dialogs.starts_with("[ 'New File' 'Name' 'Parent folder' <_Cancel> <_Create*> { 0-0} {~/w/d 0-0}]"), "{dialogs}");
    assert!(expanded(&w, "")); // root: not base_dir
    // "~" only before a separator: a sibling of HOME as it is
    let sibling = format!("{}2/f", root());
    select(&w, row(&w, "file", &sibling));
    let (_, dialogs) = act(w.app, file_action_new_file, &[(None, None, 1)]);
    assert_eq!(dialogs, format!("[ 'New File' 'Name' 'Parent folder' <_Cancel> <_Create*> {{ 0-0}} {{{}2 0-0}}]", root()));
    select(&w, row(&w, "file", "w/d/sub"));
    // Cancel, dismissed, no app: nothing
    let (got, _) = act(w.app, file_action_new_folder, &[(Some("never"), None, 1)]);
    assert_eq!(got, None);
    assert!(!there("w/d/sub/never"));
    let (got, _) = act(w.app, file_action_new_file, &[(Some("never"), None, 2)]);
    assert_eq!(got, None);
    // SAFETY: NULL app: refused
    unsafe {
        assert!(file_action_new_file(null_mut()).is_null());
        assert!(file_action_new_folder(null_mut()).is_null());
    }
    // A base_dir row selected (its path empty): base_dir
    select(&w, row(&w, "dir", "w"));
    let (got, _) = act(w.app, file_action_new_folder, &[(Some("inw"), None, 0)]);
    assert_eq!(got.as_deref(), Some("/w/inw"));
    world_free(&w);
}

fn rename() {
    if no_display() {
        return;
    }
    make("r/f.txt", false);
    make("r/c d.tar.gz", false);
    make("r/.hidden", false);
    make("r/folder.d", true);
    make("r/taken", false);
    let w = world_new();
    set_base_dir(&w, &at("r"));
    // A file: its name without the extension selected
    select(&w, row(&w, "file", "r/f.txt"));
    let (got, dialogs) = act(w.app, file_action_rename_selected, &[(Some("g.txt"), None, 0)]);
    assert_eq!(got.as_deref(), Some("/r/g.txt"));
    assert_eq!(dialogs, "[ 'Rename File' 'Rename “f.txt” to:' <_Cancel> <_Rename*> {f.txt 0-1}]");
    assert!(there("r/g.txt"));
    assert!(!there("r/f.txt"));
    // The last extension only; a leading dot, a folder: all of it
    select(&w, row(&w, "file", "r/c d.tar.gz"));
    let (got, dialogs) = act(w.app, file_action_rename_selected, &[(None, None, 1)]);
    assert_eq!(got, None);
    assert_eq!(dialogs, "[ 'Rename File' 'Rename “c d.tar.gz” to:' <_Cancel> <_Rename*> {c d.tar.gz 0-7}]");
    select(&w, row(&w, "file", "r/.hidden"));
    let (_, dialogs) = act(w.app, file_action_rename_selected, &[(None, None, 1)]);
    assert_eq!(dialogs, "[ 'Rename File' 'Rename “.hidden” to:' <_Cancel> <_Rename*> {.hidden 0-7}]");
    select(&w, row(&w, "dir", "r/folder.d"));
    let (got, dialogs) = act(w.app, file_action_rename_selected, &[(Some("  folder.d  "), None, 0)]); // the same, trimmed: nothing
    assert_eq!(got, None);
    assert_eq!(dialogs, "[ 'Rename Folder' 'Rename “folder.d” to:' <_Cancel> <_Rename*> {folder.d 0-8}]");
    // Refused: a path, a name taken; blank: nothing
    let (got, dialogs) = act(w.app, file_action_rename_selected, &[(Some("x/y"), None, 0)]);
    assert_eq!(got, None);
    assert!(dialogs.ends_with("[after 'Cannot Rename' 'A name cannot contain “/” or be “.” or “..”.' <_Close>]"), "{dialogs}");
    let (got, dialogs) = act(w.app, file_action_rename_selected, &[(Some("taken"), None, 0)]);
    assert_eq!(got, None);
    assert!(dialogs.ends_with("[after 'Cannot Rename' '“taken” already exists in this folder.' <_Close>]"), "{dialogs}");
    let (got, dialogs) = act(w.app, file_action_rename_selected, &[(Some("   "), None, 0)]);
    assert_eq!(got, None);
    assert_eq!(dialogs, "[ 'Rename Folder' 'Rename “folder.d” to:' <_Cancel> <_Rename*> {folder.d 0-8}]");
    assert!(there("r/folder.d"));
    let (got, dialogs) = act(w.app, file_action_rename_selected, &[(Some("x\\y"), None, 0)]);
    assert_eq!(got, None);
    assert!(dialogs.ends_with("[after 'Cannot Rename' 'A name cannot contain “/” or be “.” or “..”.' <_Close>]"), "{dialogs}");
    assert!(there("r/folder.d"));
    // Not a file of the files view, base_dir: no dialog
    select(&w, row(&w, "bookmark", "r/taken"));
    let (got, dialogs) = act(w.app, file_action_rename_selected, &[(Some("z"), None, 0)]);
    assert_eq!(got, None);
    assert_eq!(dialogs, "");
    select(&w, row(&w, "dir", "r"));
    let (_, dialogs) = act(w.app, file_action_rename_selected, &[(Some("z"), None, 0)]);
    assert_eq!(dialogs, "");
    select(&w, row(&w, "file", "r/taken"));
    // SAFETY: the world's app
    unsafe { (*w.app).sidebar_view = SIDEBAR_VIEW_BOOKMARKS };
    let (_, dialogs) = act(w.app, file_action_trash_selected, &[(None, None, 0)]);
    assert_eq!(dialogs, "");
    // SAFETY: the world's app; NULL app: refused
    unsafe {
        (*w.app).sidebar_view = SIDEBAR_VIEW_FILES;
        assert!(file_action_rename_selected(null_mut()).is_null());
        assert!(file_action_trash_selected(null_mut()).is_null());
    }
    world_free(&w);
}

fn trash() {
    if no_display() {
        return;
    }
    make("t/bin.txt", false);
    make("t/dir", true);
    let w = world_new();
    set_base_dir(&w, &at("t"));
    select(&w, row(&w, "file", "t/bin.txt"));
    let (got, dialogs) = act(w.app, file_action_trash_selected, &[(None, None, 1)]);
    assert_eq!(got, None);
    assert_eq!(dialogs, "[ 'Delete File' 'Move the file “bin.txt” to the trash?' <_Cancel*> <_Move to Trash>]");
    assert!(there("t/bin.txt"));
    let (got, _) = act(w.app, file_action_trash_selected, &[(None, None, 0)]);
    assert_eq!(got.as_deref(), Some("/t"));
    assert!(!there("t/bin.txt"));
    select(&w, row(&w, "dir", "t/dir"));
    let (got, dialogs) = act(w.app, file_action_trash_selected, &[(None, None, 0)]);
    assert_eq!(got.as_deref(), Some("/t"));
    assert_eq!(dialogs, "[ 'Delete Folder' 'Move the folder “dir” to the trash?' <_Cancel*> <_Move to Trash>]");
    assert!(!there("t/dir"));
    world_free(&w);
}

fn remote() {
    if no_display() {
        return;
    }
    setenv("LOOKINFILES_SSH_LIBSSH", "0"); // the ssh program
    let host = cstr(HOST);
    let target = SshTarget { host: host.as_ptr(), user: null(), port: 0, identity_file: null() };
    // SAFETY: a valid target; the path is g_malloc'd
    let sock = unsafe { owned(ssh_session_control_path(&target)) }.expect("control path");
    std::fs::write(&sock, "").unwrap(); // the master is "up"
    make("rmt/old.txt", false);
    make("rmt/olddir", true);
    let real = at("rmt");
    let (local, remote_root) = (cstr(REMOTE), cstr(&real));
    // SAFETY: valid strings and target (copied by vfs_mount)
    unsafe { vfs_mount(local.as_ptr(), &target, remote_root.as_ptr()) };
    let w = world_new();
    set_base_dir(&w, REMOTE);
    // New file and folder there, over SFTP
    let (got, dialogs) = act(w.app, file_action_new_file, &[(Some("made.txt"), None, 0)]);
    assert_eq!(got.as_deref(), Some(format!("{REMOTE}/made.txt").as_str()));
    assert_eq!(
        dialogs,
        format!("[ 'New File' 'Name' 'Parent folder' <_Cancel> <_Create*> {{ 0-0}} {{{REMOTE} 0-0}}][open made.txt {REMOTE}/made.txt]")
    );
    assert!(there("rmt/made.txt"));
    let (got, _) = act(w.app, file_action_new_folder, &[(Some("madedir"), None, 0)]);
    assert_eq!(got.as_deref(), Some(format!("{REMOTE}/madedir").as_str()));
    assert!(std::path::Path::new(&real).is_dir());
    assert!(there("rmt/madedir"));
    // No trash there: deleted for good
    select(&w, row(&w, "file", &format!("{REMOTE}/old.txt")));
    let (got, dialogs) = act(w.app, file_action_trash_selected, &[(None, None, 0)]);
    assert_eq!(got.as_deref(), Some(REMOTE));
    assert_eq!(
        dialogs,
        "[ 'Delete File' 'Delete the file “old.txt” for good? A remote machine has no trash: this cannot be undone.' <_Cancel*> <_Delete>]"
    );
    assert!(!there("rmt/old.txt"));
    select(&w, row(&w, "dir", &format!("{REMOTE}/olddir")));
    let (got, dialogs) = act(w.app, file_action_trash_selected, &[(None, None, 0)]);
    assert_eq!(got.as_deref(), Some(REMOTE));
    assert!(dialogs.starts_with("[ 'Delete Folder' 'Delete the folder “olddir” and everything in it"), "{dialogs}");
    assert!(!there("rmt/olddir"));
    world_free(&w);
    // SAFETY: the mount of this case
    unsafe { vfs_unmount(local.as_ptr()) };
    let _ = std::fs::remove_file(&sock);
}
