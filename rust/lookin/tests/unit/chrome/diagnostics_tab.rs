//! diagnostics_tab, on the real checks (diagnostics.rs) with a PATH of fake
//! programs, the real remote store and a fake ssh: the tab goes after the
//! result pages, shows the viewer box, checks this computer in a thread
//! (header: the system, its package manager, the count of missing checks),
//! selects the check asked for (unfolding its section), folds the language
//! servers and compilers the folder does not use, copies an install
//! command; a remote machine not connected, connected (one ssh command,
//! its reply applied) or refusing; workspaces hidden, shown and removed;
//! close_shown. Needs a display: skipped without one.

use crate::support::app::{app_new, notebook, notice, spin, viewer_box};
use crate::support::display::no_display;
use crate::support::gui::{
    all, child, click, controllers, find, first, label_text, last, release, sensitive, tooltip, visible, window,
};
use crate::support::{poll, setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{Button, DropDown, Label, ListView, Notebook, SingleSelection, StringObject, Widget, Window};
use lookin::chrome::diagnostics_tab::*;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::{App, VirtualLayout};
use lookin::core::ssh_session::ssh_session_control_path;
use lookin::explorer::remote_store::{add_machine, remote_free, RemoteMachine};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;

pub const SUITE: Suite = Suite {
    name: "diagnostics_tab",
    display: true,
    cases: &[("local", local), ("remote", remote), ("workspaces", workspaces)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static OLD_PATH: RefCell<Option<String>> = const { RefCell::new(None) };
    static CHROME_EVENTS: Cell<u32> = const { Cell::new(0) };
}

fn on_chrome(_app: App) {
    CHROME_EVENTS.set(CHROME_EVENTS.get() + 1);
}

fn dir() -> PathBuf {
    DIR.with(|d| d.borrow().clone()).unwrap()
}

fn write_script(name: &str, text: &str) {
    let path = dir().join("bin").join(name);
    let _ = std::fs::write(&path, text);
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
}

/// setup_env() of the C test, before GLib reads the folders
fn init() {
    setenv("LANGUAGE", "C");
    let d = tmp_dir("test-diagnostics-tab-XXXXXX");
    let bin = d.join("bin");
    let _ = std::fs::create_dir_all(&bin);
    DIR.with(|x| *x.borrow_mut() = Some(d.clone()));
    write_script("ctags", "#!/bin/sh\necho 'Universal Ctags 6.0.0'\n");
    write_script("gcc", "#!/bin/sh\necho 'gcc (GCC) 14.1.1'\n");
    write_script(
        "ssh",
        "#!/bin/sh\n\
         case \"$*\" in\n\
         *hgood*) printf '@@os\\nID=fedora\\nPRETTY_NAME=\"Fedora Linux 40\"\\n@@versions\\n\
         gcc\\t/usr/bin/gcc\\tgcc 14\\n@@path\\ngit\\t/usr/bin/git\\n@@end\\n';;\n\
         *) echo ' Permission denied (publickey). ' >&2; exit 255;;\n\
         esac\n",
    );
    OLD_PATH.with(|p| *p.borrow_mut() = std::env::var("PATH").ok());
    setenv("PATH", bin.to_str().unwrap());
    let proj = d.join("proj");
    let _ = std::fs::create_dir_all(&proj);
    let _ = std::fs::write(proj.join("main.c"), "int main;\n");
    let run = d.join("run");
    let _ = std::fs::create_dir_all(&run);
    setenv("XDG_RUNTIME_DIR", run.to_str().unwrap());
    setenv("LOOKINFILES_SSH_LIBSSH", "0");
    setenv("XDG_CONFIG_HOME", d.join("config").to_str().unwrap()); // no lsp.ini of the user's
}

fn fini() {
    if let Some(d) = DIR.with(|x| x.borrow_mut().take()) {
        if let Some(p) = OLD_PATH.with(|p| p.borrow_mut().take()) {
            setenv("PATH", &p);
        }
        let ok = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("rm -rf '{}'", d.display()))
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            eprintln!("{} not removed", d.display());
        }
    }
}

fn page_of(app: App) -> Widget {
    app.diagnostics_page.get().expect("the Diagnostics page")
}

fn header(app: App) -> Widget {
    first(page_of(app))
}

/// The header's text (the label after the title)
fn info_text(app: App) -> String {
    label_text(child(header(app), 1))
}

fn check_button(app: App) -> Widget {
    last(header(app)).prev_sibling().unwrap()
}

fn close_button(app: App) -> Widget {
    last(header(app))
}

fn main_list(app: App) -> ListView {
    find(last(page_of(app))).expect("the list")
}

/// Until the checks are done (the header no longer "Checking…")
fn wait_checked(app: App) {
    assert!(poll(|| info_text(app) != "Checking…"));
    spin(100);
}

/// The widgets of w shown, w first
fn shown(w: &Widget) -> Vec<Widget> {
    all(w)
        .into_iter()
        .filter(|c| std::iter::successors(Some(c.clone()), |p| p.parent().filter(|p| p != w)).all(visible))
        .collect()
}

/// The shown labels of the list, '|' between them
fn list_text(app: App) -> String {
    let shown = shown(main_list(app).upcast_ref());
    shown.iter().filter_map(|w| w.downcast_ref::<Label>()).map(|l| format!("{}|", l.text())).collect()
}

/// The shown button of the list whose label starts with prefix
fn list_button(app: App, prefix: &str) -> Option<Button> {
    let shown = shown(main_list(app).upcast_ref());
    shown
        .into_iter()
        .filter_map(|w| w.downcast::<Button>().ok())
        .find(|b| b.label().is_some_and(|l| l.starts_with(prefix)))
}

struct World {
    app: App,
    win: Window,
}

fn world_new() -> World {
    let app = app_new();
    app.base_dir.set(Some(dir().join("proj").as_os_str().as_encoded_bytes()));
    app_events_subscribe(app, AppEvent::ChromeChanged, Some(on_chrome));
    let viewer = viewer_box(app);
    let nb = notebook(app);
    let page = |text: &str| Label::new(Some(text));
    nb.append_page(&page("preview"), None::<&Widget>);
    let refs = page("refs");
    nb.append_page(&refs, None::<&Widget>);
    app.refs_page.set(Some(refs.upcast_ref()));
    let help = page("help");
    nb.append_page(&help, None::<&Widget>);
    app.help_page.set(Some(help.upcast_ref()));
    nb.append_page(&page("other"), None::<&Widget>);
    viewer.set_visible(false);
    viewer.set_size_request(900, 900);
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    bx.append(&gtk4::Entry::new());
    bx.append(&viewer);
    let win = window(&bx);
    app.window.set(Some(&win));
    app.num_workspaces.set(2);
    World { app, win }
}

fn world_free(w: World) {
    let app = w.app;
    for ws in &app.workspaces[..2] {
        ws.diagnostics_page.clear();
    }
    w.win.destroy();
    drop(w);
    spin(50);
    remote_free(app);
    app_events_free(app);
}

fn show(app: App, id: Option<&str>) {
    diagnostics_tab_show(app, id.map(str::as_bytes));
}

fn is_open(app: App) -> bool {
    diagnostics_tab_is_open(app)
}

fn close_shown(app: App) -> bool {
    diagnostics_tab_close_shown(app)
}

fn local() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let nb: Notebook = notebook(app);
    assert!(!is_open(app));
    assert!(!close_shown(app));
    CHROME_EVENTS.set(0);
    show(app, Some("c"));
    assert!(is_open(app));
    assert!(visible(app.viewer_box.get().unwrap()));
    assert_eq!(CHROME_EVENTS.get(), 2); // inserted, then the viewer shown
                                        // After the References and Help pages
    assert_eq!(nb.page_num(&page_of(app)), Some(3));
    assert_eq!(nb.current_page(), Some(3));
    assert_eq!(info_text(app), "Checking…");
    wait_checked(app);
    // gcc and ctags found, the rest missing; the C compiler asked for
    let info = info_text(app);
    assert!(info.ends_with(" missing") || info.contains("nothing missing"));
    assert!(info.contains(" · "));
    let t = list_text(app);
    assert!(t.contains("Programs|"));
    assert!(t.contains("Code outline and Go to Definition without a language server|"));
    assert!(t.contains("/bin/ctags|"));
    assert!(t.contains("Compilers and Build Tools|C and C++|"));
    assert!(t.contains("gcc 14.1.1"));
    assert!(t.contains("Language Servers|"));
    assert!(t.contains("Not found: gs"));
    let sel: SingleSelection = main_list(app).model().and_downcast().unwrap();
    assert_ne!(sel.selected(), gtk4::INVALID_LIST_POSITION);

    // The language servers of other languages are folded; unfolded,
    // then folded again
    let more = list_button(app, "Show ").expect("the servers folded");
    let label = more.label().unwrap();
    assert!(label.ends_with(" other languages") || label.ends_with(" other tools"));
    let rows = sel.n_items();
    click(more);
    assert!(sel.n_items() > rows);
    spin(100);
    click(list_button(app, "Hide the other").expect("the servers unfolded"));
    assert_eq!(sel.n_items(), rows);

    // Copy: the install command to the clipboard, a notice
    spin(100);
    click(list_button(app, "Copy").expect("a command to copy"));
    assert!(notice(app).unwrap().starts_with("Copied: "));

    // A check asked for once open: selected (folded: unfolded)
    show(app, Some("lsp-haskell"));
    assert_ne!(sel.selected(), gtk4::INVALID_LIST_POSITION);
    assert!(sel.selected_item().is_some());
    assert!(list_button(app, "Hide the other languages").is_some());

    // Check Again
    click(check_button(app));
    assert_eq!(info_text(app), "Checking…");
    wait_checked(app);

    // Ctrl+W: only when it is the current page
    nb.set_current_page(Some(0));
    assert!(!close_shown(app));
    nb.set_current_page(Some(3));
    spin(100);
    assert!(close_shown(app));
    assert!(!app.diagnostics_page.is_set());
    assert!(!is_open(app));
    assert_eq!(nb.n_pages(), 4);
    world_free(w);
}

fn machine(app: App, id: &str, host: &str, connected: bool) {
    let mut rm = RemoteMachine::new();
    rm.set_id(Some(id.as_bytes()));
    rm.set_name(Some(b"Box"));
    rm.set_host(Some(host.as_bytes()));
    rm.is_connected = connected;
    if connected {
        // its master connection: the control socket's path
        let path = ssh_session_control_path(&rm.target()).expect("a control path");
        let _ = std::fs::write(path, "");
    }
    add_machine(app, rm);
}

fn set_remote(app: App, id: &str) {
    app.current_remote_id.set(Some(id.as_bytes()));
}

fn drop_down(app: App) -> DropDown {
    find(header(app)).expect("the machines")
}

fn remote() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    machine(app, "m1", "hgood", false);
    set_remote(app, "m1"); // the workspace's machine is checked first
    show(app, None);
    wait_checked(app);
    assert_eq!(info_text(app), "Box is not connected: connect to it in the remote view, then Check Again");
    assert_eq!(list_text(app), "Connection|SSH transport|OpenSSH (shared master connection)|");
    let dd = drop_down(app);
    assert!(visible(&dd));
    assert_eq!(dd.selected(), 1);
    let names = dd.model().unwrap();
    assert_eq!(names.n_items(), 2);
    assert_eq!(names.item(0).and_downcast::<StringObject>().unwrap().string(), "This computer");
    close_shown(app);

    // Connected: the reply of its one command
    machine(app, "m2", "hgood", true);
    set_remote(app, "m2");
    show(app, None);
    wait_checked(app);
    assert_eq!(info_text(app), "Box · OpenSSH (shared) · Fedora Linux 40 · dnf · 4 missing");
    let t = list_text(app);
    assert!(t.contains("Git tab and Git badges|/usr/bin/git|"));
    assert!(t.contains("C and C++|"));
    // The terminals open on that machine: the command typed as it is
    if let Some(term) = list_button(app, "Open in Terminal") {
        assert!(sensitive(&term));
        assert_eq!(tooltip(&term).as_deref(), Some("Type the Install Command in a New Terminal (Not Run)"));
    }
    close_shown(app);

    // Refused
    machine(app, "m3", "hbad", true);
    set_remote(app, "m3");
    show(app, None);
    wait_checked(app);
    assert_eq!(info_text(app), "Cannot check Box: Permission denied (publickey).");
    // Back to this computer from the dropdown
    drop_down(app).set_selected(0);
    assert_eq!(info_text(app), "Checking…");
    wait_checked(app);
    assert!(!info_text(app).contains("Box"));
    world_free(w);
}

fn ws(app: App, i: usize) -> &'static VirtualLayout {
    &app.workspaces[i]
}

fn workspaces() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let nb = notebook(app);
    show(app, None);
    wait_checked(app);
    let page = page_of(app);
    app.current_ws.set(0);
    diagnostics_tab_workspace_hidden(app, ws(app, 0));
    assert!(!app.diagnostics_page.is_set());
    assert!(ws(app, 0).diagnostics_page.get().as_ref() == Some(&page));
    assert_eq!(nb.page_num(&page), None);
    assert!(!is_open(app));
    diagnostics_tab_workspace_shown(app, ws(app, 1)); // none there
    assert!(!app.diagnostics_page.is_set());
    diagnostics_tab_workspace_shown(app, ws(app, 0));
    assert!(page_of(app) == page);
    assert!(!ws(app, 0).diagnostics_page.is_set());
    assert_eq!(nb.page_num(&page), Some(3));
    // Another workspace removed: the tab stays; the shown one: it goes
    diagnostics_tab_workspace_removed(app, ws(app, 1));
    assert!(page_of(app) == page);
    drop(page);
    diagnostics_tab_workspace_removed(app, ws(app, 0));
    assert!(!app.diagnostics_page.is_set());
    assert_eq!(nb.n_pages(), 4);
    // The close button and the label's middle click
    show(app, None);
    wait_checked(app);
    click(close_button(app));
    assert!(!app.diagnostics_page.is_set());
    show(app, None);
    wait_checked(app);
    let label = nb.tab_label(&page_of(app)).unwrap();
    for gesture in controllers::<gtk4::GestureClick>(label) {
        release(&gesture, 1, 2.0, 2.0);
    }
    assert!(!app.diagnostics_page.is_set());
    world_free(w);
}
