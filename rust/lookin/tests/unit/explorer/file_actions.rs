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

use crate::support::app::{app_new, new_tree, new_window, spin, while_ticking};
use crate::support::display::no_display;
use crate::support::gui::{all_of, children, has_class};
use crate::support::sftp_test_server::{server_main, Server};
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::ResponseType;
use gtk4::{Button, Entry, Label, Widget, Window};
use lookin::core::app_events::app_events_free;
use lookin::core::app_types::App;
use lookin::core::ssh_session::{ssh_session_set_program, SshTarget};
use lookin::core::vfs::{vfs_mount, vfs_unmount};
use lookin::core::view_modes::SidebarView;
use lookin::editor::editor::editor_set_open_hook;
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::explorer_tree::ExplorerTreeObj;
use lookin::explorer::file_actions::*;
use lookin::widgets::dialog::{dismiss_top, window_overlay_new, AppDialog};
use std::cell::{Cell, RefCell};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::sync::OnceLock;

pub const SUITE: Suite = Suite {
    name: "file_actions",
    display: true,
    cases: &[("create", create), ("rename", rename), ("trash", trash), ("remote", remote)],
    init: Some(init),
    fini: Some(fini),
};

const HOST: &str = "file-actions-test-host";
const REMOTE: &str = "/virtual/fa";

static ROOT: OnceLock<String> = OnceLock::new();

/// An answer: the texts typed (None: as they are) and the response
/// (0: OK, 1: Cancel, 2: dismissed)
type Answer = (Option<&'static str>, Option<&'static str>, i32);

thread_local! {
    /// The dialogs and the files opened
    static SEEN: RefCell<String> = const { RefCell::new(String::new()) };
    static WIN: RefCell<Option<Window>> = const { RefCell::new(None) };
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
    ssh_session_set_program(Some(program.to_str().unwrap().as_bytes()));
    editor_set_open_hook(Some(on_open));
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

/// The editor's open hook (a file without a tab): the file opened
fn on_open(_app: App, name: Option<&[u8]>, full: &[u8], _dedicated: bool) -> bool {
    let full = std::str::from_utf8(full).unwrap();
    let name = String::from_utf8_lossy(name.unwrap_or_default());
    seen_push(&format!("[open {name} {}]", full.strip_prefix(root()).unwrap_or(full)));
    true
}

fn find_dialog() -> Option<AppDialog> {
    all_of(win()).pop()
}

fn describe(w: &Widget, out: &mut String) {
    if w.is::<Entry>() {
        return;
    }
    if let Some(button) = w.downcast_ref::<Button>() {
        let star = if has_class(button, "default") { "*" } else { "" };
        out.push_str(&format!(" <{}{star}>", button.label().unwrap_or_default()));
        return;
    }
    if let Some(label) = w.downcast_ref::<Label>() {
        let t = label.text();
        out.push_str(&format!(" '{}'", if t.starts_with(root()) { "<root>" } else { &t }));
    }
    for c in children(w) {
        describe(&c, out);
    }
}

fn win() -> Window {
    WIN.with_borrow(Clone::clone).expect("the window")
}

fn drive() {
    let Some(dialog) = find_dialog() else { return };
    let mut out = String::from("[");
    describe(dialog.upcast_ref(), &mut out);
    let entries = all_of::<Entry>(&dialog);
    for e in &entries {
        // The selection as the dialog opens (a focus grabbed again later
        // selects or not by the focus GTK thinks the entry had)
        let (start, end) = if NEXT.get() == 0 { e.selection_bounds().unwrap_or_default() } else { (0, 0) };
        let error = if has_class(e, "error") { " error" } else { "" };
        out.push_str(&format!(" {{{} {start}-{end}{error}}}", e.text()));
    }
    out.push(']');
    seen_push(&out);
    let Some((name, parent, how)) = ANSWERS.with_borrow(|v| v.get(NEXT.get()).copied()) else {
        dialog.response(ResponseType::Cancel);
        return;
    };
    NEXT.set(NEXT.get() + 1);
    if let (Some(name), Some(e)) = (name, entries.first()) {
        e.set_text(name);
    }
    if let (Some(parent), Some(e)) = (parent, entries.get(1)) {
        e.set_text(parent);
    }
    match how {
        0 => dialog.response(ResponseType::Ok),
        1 => dialog.response(ResponseType::Cancel),
        _ => dismiss_top(&win()),
    }
}

type Action = fn(App) -> Option<Vec<u8>>;

/// Run an action with its dialogs answered; an error dialog shown after it
/// described and closed. The path returned, relative to root, and what was
/// seen.
fn act(app: App, action: Action, list: &[Answer]) -> (Option<String>, String) {
    ANSWERS.set(list.to_vec());
    NEXT.set(0);
    SEEN.with_borrow_mut(String::clear);
    let path = while_ticking(10, drive, || action(app)).map(|p| String::from_utf8(p).unwrap());
    spin(40);
    if let Some(error) = find_dialog() {
        let mut out = String::from("[after");
        describe(error.upcast_ref(), &mut out);
        out.push(']');
        seen_push(&out);
        dismiss_top(&win());
        spin(40);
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
    app: App,
    tree: ExplorerTreeObj,
}

fn world_new() -> World {
    let app = app_new();
    let tree = new_tree(app);
    let win = new_window(app);
    win.set_default_size(600, 500);
    let scroll = gtk4::ScrolledWindow::builder().child(&tree.widget()).build();
    win.set_child(Some(&window_overlay_new(Some(scroll.upcast_ref()))));
    win.present();
    WIN.set(Some(win));
    app.explorer.view.set(SidebarView::Files);
    app.explorer.base_dir.set(Some(at("w").as_bytes()));
    spin(40);
    World { app, tree }
}

fn world_free(w: &World) {
    WIN.take().unwrap().destroy();
    w.app.explorer.expanded_paths.borrow_mut().clear();
    w.app.explorer.base_dir.clear();
    app_events_free(w.app);
}

fn set_base_dir(w: &World, dir: &str) {
    w.app.explorer.base_dir.set(Some(dir.as_bytes()));
}

fn row(w: &World, ty: &'static str, rel: &str) -> RowObj {
    let p = if rel.starts_with('/') { rel.to_string() } else { at(rel) };
    let name = std::path::Path::new(&p).file_name().map_or(p.clone(), |n| n.to_str().unwrap().to_string());
    w.tree.root().append(ty, &name, &name, &p).expect("a container")
}

fn select(w: &World, r: &RowObj) {
    w.tree.select(r);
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
    w.app.explorer.expanded_paths.borrow().contains(at(rel).as_bytes())
}

fn expanded_size(w: &World) -> u32 {
    w.app.explorer.expanded_paths.borrow().len() as u32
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
    assert_eq!(
        dialogs,
        "[ 'New File' 'Name' 'Parent folder' <_Cancel> <_Create*> { 0-0} {~/w 0-0}][open n.txt /w/n.txt]"
    );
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
    select(&w, &row(&w, "dir", "w/d"));
    let (got, dialogs) = act(
        w.app,
        file_action_new_folder,
        &[
            (Some("a/b"), None, 0),
            (Some(".."), None, 0),
            (Some("sub"), Some("~/w/missing"), 0),
            (None, Some("~/w/f.txt"), 0),
            (None, Some("d"), 0),
        ],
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
    w.app.explorer.expanded_paths.borrow_mut().clear();
    select(&w, &row(&w, "file", "w/d/sub"));
    let (got, dialogs) = act(w.app, file_action_new_file, &[(Some("top.md"), Some("~"), 0)]);
    assert_eq!(got.as_deref(), Some("/top.md"));
    assert!(
        dialogs.starts_with("[ 'New File' 'Name' 'Parent folder' <_Cancel> <_Create*> { 0-0} {~/w/d 0-0}]"),
        "{dialogs}"
    );
    assert!(expanded(&w, "")); // root: not base_dir
                               // "~" only before a separator: a sibling of HOME as it is
    let sibling = format!("{}2/f", root());
    select(&w, &row(&w, "file", &sibling));
    let (_, dialogs) = act(w.app, file_action_new_file, &[(None, None, 1)]);
    assert_eq!(
        dialogs,
        format!("[ 'New File' 'Name' 'Parent folder' <_Cancel> <_Create*> {{ 0-0}} {{{}2 0-0}}]", root())
    );
    select(&w, &row(&w, "file", "w/d/sub"));
    // Cancel, dismissed, no app: nothing
    let (got, _) = act(w.app, file_action_new_folder, &[(Some("never"), None, 1)]);
    assert_eq!(got, None);
    assert!(!there("w/d/sub/never"));
    let (got, _) = act(w.app, file_action_new_file, &[(Some("never"), None, 2)]);
    assert_eq!(got, None);
    // A base_dir row selected (its path empty): base_dir
    select(&w, &row(&w, "dir", "w"));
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
    select(&w, &row(&w, "file", "r/f.txt"));
    let (got, dialogs) = act(w.app, file_action_rename_selected, &[(Some("g.txt"), None, 0)]);
    assert_eq!(got.as_deref(), Some("/r/g.txt"));
    assert_eq!(dialogs, "[ 'Rename File' 'Rename “f.txt” to:' <_Cancel> <_Rename*> {f.txt 0-1}]");
    assert!(there("r/g.txt"));
    assert!(!there("r/f.txt"));
    // The last extension only; a leading dot, a folder: all of it
    select(&w, &row(&w, "file", "r/c d.tar.gz"));
    let (got, dialogs) = act(w.app, file_action_rename_selected, &[(None, None, 1)]);
    assert_eq!(got, None);
    assert_eq!(dialogs, "[ 'Rename File' 'Rename “c d.tar.gz” to:' <_Cancel> <_Rename*> {c d.tar.gz 0-7}]");
    select(&w, &row(&w, "file", "r/.hidden"));
    let (_, dialogs) = act(w.app, file_action_rename_selected, &[(None, None, 1)]);
    assert_eq!(dialogs, "[ 'Rename File' 'Rename “.hidden” to:' <_Cancel> <_Rename*> {.hidden 0-7}]");
    select(&w, &row(&w, "dir", "r/folder.d"));
    let (got, dialogs) = act(w.app, file_action_rename_selected, &[(Some("  folder.d  "), None, 0)]); // the same, trimmed: nothing
    assert_eq!(got, None);
    assert_eq!(dialogs, "[ 'Rename Folder' 'Rename “folder.d” to:' <_Cancel> <_Rename*> {folder.d 0-8}]");
    // Refused: a path, a name taken; blank: nothing
    let (got, dialogs) = act(w.app, file_action_rename_selected, &[(Some("x/y"), None, 0)]);
    assert_eq!(got, None);
    assert!(
        dialogs.ends_with("[after 'Cannot Rename' 'A name cannot contain “/” or be “.” or “..”.' <_Close>]"),
        "{dialogs}"
    );
    let (got, dialogs) = act(w.app, file_action_rename_selected, &[(Some("taken"), None, 0)]);
    assert_eq!(got, None);
    assert!(
        dialogs.ends_with("[after 'Cannot Rename' '“taken” already exists in this folder.' <_Close>]"),
        "{dialogs}"
    );
    let (got, dialogs) = act(w.app, file_action_rename_selected, &[(Some("   "), None, 0)]);
    assert_eq!(got, None);
    assert_eq!(dialogs, "[ 'Rename Folder' 'Rename “folder.d” to:' <_Cancel> <_Rename*> {folder.d 0-8}]");
    assert!(there("r/folder.d"));
    let (got, dialogs) = act(w.app, file_action_rename_selected, &[(Some("x\\y"), None, 0)]);
    assert_eq!(got, None);
    assert!(
        dialogs.ends_with("[after 'Cannot Rename' 'A name cannot contain “/” or be “.” or “..”.' <_Close>]"),
        "{dialogs}"
    );
    assert!(there("r/folder.d"));
    // Not a file of the files view, base_dir: no dialog
    select(&w, &row(&w, "bookmark", "r/taken"));
    let (got, dialogs) = act(w.app, file_action_rename_selected, &[(Some("z"), None, 0)]);
    assert_eq!(got, None);
    assert_eq!(dialogs, "");
    select(&w, &row(&w, "dir", "r"));
    let (_, dialogs) = act(w.app, file_action_rename_selected, &[(Some("z"), None, 0)]);
    assert_eq!(dialogs, "");
    select(&w, &row(&w, "file", "r/taken"));
    w.app.explorer.view.set(SidebarView::Bookmarks);
    let (_, dialogs) = act(w.app, file_action_trash_selected, &[(None, None, 0)]);
    assert_eq!(dialogs, "");
    w.app.explorer.view.set(SidebarView::Files);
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
    select(&w, &row(&w, "file", "t/bin.txt"));
    let (got, dialogs) = act(w.app, file_action_trash_selected, &[(None, None, 1)]);
    assert_eq!(got, None);
    assert_eq!(dialogs, "[ 'Delete File' 'Move the file “bin.txt” to the trash?' <_Cancel*> <_Move to Trash>]");
    assert!(there("t/bin.txt"));
    let (got, _) = act(w.app, file_action_trash_selected, &[(None, None, 0)]);
    assert_eq!(got.as_deref(), Some("/t"));
    assert!(!there("t/bin.txt"));
    select(&w, &row(&w, "dir", "t/dir"));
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
    let target = SshTarget::new(HOST.as_bytes(), None, 0, None);
    let sock = target.control_path().expect("control path");
    std::fs::write(&sock, "").unwrap(); // the master is "up"
    make("rmt/old.txt", false);
    make("rmt/olddir", true);
    let real = at("rmt");
    vfs_mount(REMOTE.as_bytes(), &target, Some(real.as_bytes()));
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
    select(&w, &row(&w, "file", &format!("{REMOTE}/old.txt")));
    let (got, dialogs) = act(w.app, file_action_trash_selected, &[(None, None, 0)]);
    assert_eq!(got.as_deref(), Some(REMOTE));
    assert_eq!(
        dialogs,
        "[ 'Delete File' 'Delete the file “old.txt” for good? A remote machine has no trash: this cannot be undone.' <_Cancel*> <_Delete>]"
    );
    assert!(!there("rmt/old.txt"));
    select(&w, &row(&w, "dir", &format!("{REMOTE}/olddir")));
    let (got, dialogs) = act(w.app, file_action_trash_selected, &[(None, None, 0)]);
    assert_eq!(got.as_deref(), Some(REMOTE));
    assert!(dialogs.starts_with("[ 'Delete Folder' 'Delete the folder “olddir” and everything in it"), "{dialogs}");
    assert!(!there("rmt/olddir"));
    world_free(&w);
    vfs_unmount(REMOTE.as_bytes());
    let _ = std::fs::remove_file(&sock);
}
