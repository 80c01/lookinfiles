//! Unit tests of remote (rust/lookin/src/explorer/remote.rs and
//! remote_menu.rs) with the configuration in a folder of the test: the
//! Machines rows (folders with their count or "(empty)", machines with
//! their address, the top level, nothing yet), a folder expanded or
//! collapsed saved, collapse / expand all keeping a visible row selected,
//! the dialogs answered (a machine added with its fields checked, in the
//! folder selected or Save & Connect; edited and moved; removed; a folder
//! made, renamed, deleted with its machines moved to the top level), a
//! machine connected (its files opened, the workspace on it) and
//! disconnected, a refused connection's message, the keys of the view and
//! the right-click menu. This test program is also the ssh the module runs
//! (through a small script that adds the suite's -p: its master and its
//! SFTP server, support/sftp_test_server.rs); the disks are fakes
//! (support/fake_volumes.rs, none); the terminals are real
//! (support/terminal_spy.rs: a local one's shell logs its folder, a remote
//! one's ssh, this program, its host). Needs a display: skipped without
//! one.

use crate::support::app::{app_new, keep, new_window, spin, text_view, with_tree};
use crate::support::display::no_display;
use crate::support::fake_volumes as fake;
use crate::support::gui::{all_of, children, click, click_of, markup_text, nth, press, visible};
use crate::support::sftp_test_server::{server_main, Server};
use crate::support::{gdk_key, gdk_mods};
use crate::support::{setenv, terminal_spy, text, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::ResponseType;
use gtk4::{glib, Button, DropDown, Entry, Label, Popover, Window};
use lookin::core::app_events::app_events_subscribe;
use lookin::core::app_events::AppEvent;
use lookin::core::app_types::App;
use lookin::core::ssh_session::ssh_session_set_program;
use lookin::core::view_modes::SidebarView;
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::explorer_tree::ExplorerTreeObj;
use lookin::explorer::remote::*;
use lookin::explorer::remote_menu::*;
use lookin::explorer::remote_session::remote_session_shutdown;
use lookin::explorer::remote_store::{
    find_machine, remote_folders, remote_free, remote_init, remote_machines, MachineRef,
};
use lookin::explorer::tree_nav::{tree_nav_select, tree_nav_selected_row, tree_nav_tree};
use lookin::widgets::dialog::{window_overlay_new, AppDialog};
use std::cell::{Cell, RefCell};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::parent_id;
use std::sync::OnceLock;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "remote",
    display: true,
    cases: &[
        ("rows", rows),
        ("collapse", collapse),
        ("dialogs", dialogs),
        ("connect", connect),
        ("keys_and_menu", keys_and_menu),
    ],
    init: Some(init),
    fini: Some(fini),
};

const PREFIX: &str = "rtest-";

struct Dirs {
    /// The folder of the test
    root: String,
}

static DIRS: OnceLock<Dirs> = OnceLock::new();

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    static APP: Cell<Option<App>> = const { Cell::new(None) };
    /// The next dialogs' answers: "o" OK, "a" Save & Connect, "c" Cancel;
    /// text typed first in the entry n with "e<n>=<text>;", a folder chosen
    /// with "f<index>;". Each dialog's title is noted in calls, a message's
    /// text too.
    static SCRIPT: RefCell<String> = const { RefCell::new(String::new()) };
}

fn root() -> &'static str {
    &DIRS.get().unwrap().root
}

fn app() -> App {
    APP.get().expect("the application")
}

fn tree() -> ExplorerTreeObj {
    tree_nav_tree(app()).expect("a tree")
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

fn calls_clear() {
    CALLS.with_borrow_mut(String::clear);
}

fn calls_push(s: &str) {
    CALLS.with_borrow_mut(|c| c.push_str(s));
}

fn set_script(s: &str) {
    SCRIPT.set(s.to_string());
}

fn host_name() -> String {
    glib::host_name().to_string()
}

// ---- the fake ssh ----------------------------------------------------------

fn ssh_host(args: &[String]) -> Option<&str> {
    args[1..].iter().find_map(|a| a.find(PREFIX).map(|i| &a[i..]))
}

/// args: as the C test's argv (this program, then ssh's arguments)
fn fake_ssh(args: &[String]) -> ! {
    let host = ssh_host(args).unwrap().to_string();
    let n = args.len();
    let master = args[1..].iter().any(|a| a == "ControlMaster=yes");
    let control = args[1..].iter().find_map(|a| a.strip_prefix("ControlPath=")).map(str::to_string);
    let sftp = n >= 4 && args[n - 1] == "sftp" && args[n - 3] == "-s";
    if !master && !sftp && args[1..n - 1].iter().any(|a| a == "-t") {
        // a terminal: its host logged
        let log = std::env::var("SSH_TERM_LOG").unwrap_or_default();
        let t = format!("{log}.new");
        let _ = std::fs::write(&t, &host);
        let _ = std::fs::rename(&t, &log);
    }
    if !master && !sftp {
        std::process::exit(1); // no command here
    }
    if host[PREFIX.len()..].starts_with("bad") {
        eprint!("ssh: connect to host {host} port 22: Connection refused\r\n");
        std::process::exit(255);
    }
    if sftp {
        server_main(Server { fd: 0, out_fd: 1, ..Server::default() });
        std::process::exit(0);
    }
    if let Some(c) = &control {
        let _ = std::fs::write(c, "");
    }
    let parent = parent_id();
    while parent_id() == parent {
        std::thread::sleep(Duration::from_millis(50));
    }
    if let Some(c) = &control {
        let _ = std::fs::remove_file(c);
    }
    std::process::exit(0);
}

fn init() {
    let all: Vec<String> = std::env::args().collect();
    // Run through the script: this program, -p /remote, then ssh's
    // arguments
    if all.len() >= 3 && all[1] == "-p" && all[2] == "/remote" {
        let args: Vec<String> = std::iter::once(all[0].clone()).chain(all[3..].iter().cloned()).collect();
        if ssh_host(&args).is_some() {
            fake_ssh(&args);
        }
    }
    setenv("LANGUAGE", "C");
    setenv("LOOKINFILES_SSH_LIBSSH", "0");
    setenv("PATH", "/usr/bin:/bin"); // no container engine
    let root = tmp_dir("remote-XXXXXX").to_str().unwrap().to_string();
    setenv("HOME", &root);
    setenv("XDG_DATA_HOME", &format!("{root}/data"));
    setenv("XDG_CONFIG_HOME", &format!("{root}/data"));
    let run = format!("{root}/run");
    std::fs::create_dir_all(&run).unwrap();
    setenv("XDG_RUNTIME_DIR", &run);
    setenv("SSH_TERM_LOG", &format!("{run}/ssh-term.log"));
    std::fs::create_dir_all(format!("{root}/rmt/sub")).unwrap();
    let program = format!("{run}/ssh-as-test");
    let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
    std::fs::write(&program, format!("#!/bin/sh\nexec '{}' -p /remote \"$@\"\n", exe.display())).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    ssh_session_set_program(Some(program.as_bytes()));
    fake::install(); // no disk
    let _ = DIRS.set(Dirs { root });
}

fn fini() {
    if APP.get().is_some() {
        remote_session_shutdown();
    }
    if let Some(d) = DIRS.get() {
        let _ = std::process::Command::new("rm").args(["-rf", &d.root]).status();
    }
}

fn on_chrome(_app: App) {
    calls_push("[chrome]");
}

/// The terminal opened last, recorded: "[terminal <folder>]" for a local
/// shell, "[ssh terminal <host>]" for a remote one (fake_ssh() logs the
/// host of an ssh with -t to SSH_TERM_LOG); waited for up to 10 s
#[cfg(have_vte)]
fn took_terminal(remote: bool) {
    use crate::support::iterate;
    use std::time::Instant;
    if !remote {
        let inn = terminal_spy::next();
        calls_push(&format!("[terminal {}]", inn.as_deref().unwrap_or("-")));
        return;
    }
    let log = std::env::var("SSH_TERM_LOG").unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    let mut text = std::fs::read_to_string(&log).ok();
    while text.is_none() && Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
        text = std::fs::read_to_string(&log).ok();
    }
    let _ = std::fs::remove_file(&log);
    // its ssh ended (no command here): the terminal closed with the panel
    while visible(app().frame.terminal.get().unwrap()) && Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    spin(50);
    calls_push(&format!("[ssh terminal {}]", text.as_deref().unwrap_or("-")));
}

/// The dialog shown answered as SCRIPT tells
fn answer(win: &Window) {
    let script = SCRIPT.with_borrow(String::clone);
    let Some(dialog) = all_of::<AppDialog>(win).into_iter().find(|d| visible(d)) else { return };
    if script.is_empty() {
        return;
    }
    calls_push(&format!("[dialog {}", nth::<Label>(&dialog, 0).text()));
    let message = nth::<Label>(&dialog, 1);
    if message.wraps() {
        calls_push(&format!(": {}", message.text()));
    }
    calls_push("]");
    let mut rest = script.as_str();
    while rest.starts_with(['e', 'f']) {
        let (typed, after) = rest.split_once(';').unwrap();
        let arg = &typed[1..];
        if typed.starts_with('e') {
            let (n, text) = arg.split_once('=').unwrap();
            nth::<Entry>(&dialog, n.parse().unwrap()).set_text(text);
        } else {
            nth::<DropDown>(&dialog, 0).set_selected(arg.parse().unwrap());
        }
        rest = after;
    }
    let resp = match rest.as_bytes()[0] {
        b'o' => ResponseType::Ok,
        b'a' => ResponseType::Apply,
        _ => ResponseType::Cancel,
    };
    SCRIPT.set(rest[1..].to_string());
    dialog.response(resp);
}

fn config_file(name: &str) -> String {
    let dir = lookin::core::app_paths::app_config_path().to_str().unwrap().to_string();
    std::fs::create_dir_all(&dir).unwrap();
    format!("{dir}/{name}")
}

fn read_config(name: &str) -> String {
    std::fs::read_to_string(config_file(name)).unwrap_or_else(|_| "(none)".to_string())
}

fn row_is(r: &RowObj, ty: &str) -> bool {
    r.is(ty)
}

/// The rows: " label" (the local machine "L", a folder "label/", a badge in
/// "<...>" as plain text, expanded "+{...}"; the machines' subtrees left out)
fn rows_text(out: &mut String, parent: &RowObj) {
    for i in 0..parent.n_children() {
        let c = parent.child(i).expect("a child");
        if row_is(&c, "local_machine") {
            out.push_str(" L");
            continue;
        }
        if !row_is(&c, "remote") && !row_is(&c, "remote_folder") && !row_is(&c, "-") {
            continue;
        }
        out.push_str(&format!(" {}{}", c.label(), if row_is(&c, "remote_folder") { "/" } else { "" }));
        if !c.badge().is_empty() {
            out.push_str(&format!("<{}>", markup_text(&c.badge())));
        }
        if row_is(&c, "remote") && c.glyph() == "remote-connected" {
            out.push('*');
        }
        if row_is(&c, "remote_folder") && tree().is_expanded(&c) {
            out.push_str("+{");
            rows_text(out, &c);
            out.push_str(" }");
        }
    }
}

fn assert_rows(expected: &str) {
    let mut out = String::new();
    rows_text(&mut out, &tree().root());
    assert_eq!(out, expected);
}

fn find_in(parent: &RowObj, label: &str) -> Option<RowObj> {
    parent.find(&mut |c| c.label() == label)
}

fn top() -> RowObj {
    tree().root()
}

fn row_of(label: &str) -> RowObj {
    find_in(&top(), label).unwrap_or_else(|| panic!("no row {label}"))
}

fn select_label(label: &str) {
    tree_nav_select(app(), &row_of(label));
}

fn selected() -> String {
    tree_nav_selected_row(app()).map_or("-".to_string(), |row| row.label())
}

fn glyph(r: &RowObj) -> String {
    r.glyph()
}

fn path(r: &RowObj) -> String {
    r.path()
}

fn xml() -> String {
    let root = root();
    format!(
        "<remotes>\n\
         \x20 <folder id=\"rfold_1\" name=\"Prod\" icon=\"starred\" expanded=\"true\"/>\n\
         \x20 <folder id=\"rfold_2\" name=\"Spare\" icon=\"folder\" expanded=\"false\"/>\n\
         \x20 <machine id=\"rem_a\" name=\"Alpha\" host=\"{PREFIX}ok\" user=\"u\" port=\"22\" path=\"{root}/rmt\" key=\"\" folder=\"rfold_1\"/>\n\
         \x20 <machine id=\"rem_b\" name=\"Beta\" host=\"{PREFIX}bad\" user=\"\" port=\"2222\" path=\"~\" key=\"\" folder=\"\"/>\n\
         \x20 <machine id=\"rem_c\" name=\"\" host=\"{PREFIX}ok\" user=\"\" port=\"22\" path=\"{root}/rmt\" key=\"\" folder=\"\"/>\n\
         </remotes>\n"
    )
}

/// The view on remotes.xml (none when !sample), no ~/.ssh/config
fn setup(sample: bool) {
    if APP.get().is_none() {
        let app = app_new();
        APP.set(Some(app));
        app.workspaces.count.set(2);
        app.workspaces.current.set(1);
        with_tree(app);
        tree().connect_row_toggled(move |_, row, open| {
            remote_handle_row_toggled(app, row, open);
        });
        keep(text_view(app));
        let scroll = gtk4::ScrolledWindow::builder().child(&tree().widget()).build();
        let win = new_window(app);
        win.set_default_size(600, 900);
        win.set_child(Some(&window_overlay_new(Some(scroll.upcast_ref()))));
        win.present();
        app_events_subscribe(app, AppEvent::ChromeChanged, Some(on_chrome));
        remote_attach_context_menu(app);
        glib::timeout_add_local(Duration::from_millis(20), move || {
            answer(&win);
            glib::ControlFlow::Continue
        });
        terminal_spy::setup(app);
    }
    let app = app();
    for rm in remote_machines(app) {
        let m = rm.borrow().clone();
        if m.is_connected {
            m.close_session();
        }
    }
    tree().unselect_all();
    remote_free(app);
    let p = config_file("remotes.xml");
    if sample {
        std::fs::write(&p, xml()).unwrap();
    } else {
        let _ = std::fs::remove_file(&p);
    }
    let _ = std::fs::remove_file(format!("{}/.ssh/config", root()));
    app.explorer.base_dir.set(Some(root().as_bytes()));
    app.explorer.view.set(SidebarView::Remote);
    remote_init(app);
    remote_refresh(app);
    spin(50);
    calls_clear();
}

fn sample() -> String {
    format!(" L Prod/<1>+{{ Alpha<u@{PREFIX}ok:22> }} Spare/ Beta<{PREFIX}bad:2222> <{PREFIX}ok:22>")
}

fn any_expanded(app: App) -> bool {
    remote_any_expanded(app)
}

fn toggled(app: App, row: &RowObj, expanded: bool) -> bool {
    remote_handle_row_toggled(app, row, expanded)
}

fn refresh() {
    remote_refresh(app());
}

fn set_view(view: SidebarView) {
    app().explorer.view.set(view);
}

fn view() -> SidebarView {
    app().explorer.view.get()
}

fn sel_machine() -> MachineRef {
    remote_get_selected(app()).expect("a selected machine")
}

fn expand(row: &RowObj, yes: bool) {
    tree().set_expanded(row, yes);
}

fn is_expanded(row: &RowObj) -> bool {
    tree().is_expanded(row)
}

fn rows() {
    if no_display() {
        return;
    }
    setup(false);
    assert_rows(" L No remote machines yet — press a to add one");
    assert!(!(any_expanded(app()) && !any_expanded(app())));
    setup(true);
    assert_rows(&sample());
    assert_eq!(glyph(&row_of("Prod")), "starred");
    assert_eq!(path(&row_of("Alpha")), "rem_a");
    assert_eq!(path(&row_of("Prod")), "rfold_1");
    // "(empty)" under an empty folder
    expand(&row_of("Spare"), true);
    assert_rows(&format!(
        " L Prod/<1>+{{ Alpha<u@{PREFIX}ok:22> }} Spare/+{{   (empty) }} Beta<{PREFIX}bad:2222> <{PREFIX}ok:22>"
    ));
    let saved = read_config("remotes.xml");
    assert!(saved.contains("name=\"Spare\" icon=\"folder\" expanded=\"true\""), "{saved}");
    // The selection kept by a refresh, by its type and id
    select_label("Beta");
    assert_eq!(sel_machine().borrow().id_bytes().as_deref(), Some(&b"rem_b"[..]));
    refresh();
    assert_eq!(selected(), "Beta");
    assert!(calls().contains("[chrome]"));
    select_label("Prod");
    assert!(remote_get_selected(app()).is_none());
    // Not the Machines view: nothing redrawn
    set_view(SidebarView::Files);
    calls_clear();
    refresh();
    assert_eq!(calls(), "");
    set_view(SidebarView::Remote);
    // A machine's row: its disks' module's; another row: not the view's
    assert!(toggled(app(), &row_of("Beta"), true));
    assert!(!toggled(app(), &row_of("  (empty)"), true));
}

fn toggle_all(app: App) {
    remote_toggle_collapse_expand(app);
}

fn collapse() {
    if no_display() {
        return;
    }
    setup(true);
    assert!(any_expanded(app()));
    // A machine in a folder selected: the folder selected once collapsed
    select_label("Alpha");
    toggle_all(app());
    assert!(!any_expanded(app()));
    assert_rows(&format!(" L Prod/<1> Spare/ Beta<{PREFIX}bad:2222> <{PREFIX}ok:22>"));
    assert_eq!(selected(), "Prod");
    assert!(!is_expanded(&top().child(0).expect("a child")));
    let saved = read_config("remotes.xml");
    assert!(saved.contains("name=\"Prod\" icon=\"starred\" expanded=\"false\""), "{saved}");
    toggle_all(app());
    assert!(any_expanded(app()));
    assert_rows(&format!(
        " L Prod/<1>+{{ Alpha<u@{PREFIX}ok:22> }} Spare/+{{   (empty) }} Beta<{PREFIX}bad:2222> <{PREFIX}ok:22>"
    ));
    assert_eq!(selected(), "Prod");
    // The local machine's Disks selected: the local machine once collapsed
    select_label("Disks");
    toggle_all(app());
    assert_eq!(selected(), host_name());
}

fn call(f: fn(App)) {
    f(app());
}

fn dialogs() {
    if no_display() {
        return;
    }
    setup(true);
    // Added in the selected folder: the fields checked, the name the host,
    // a bad port 22
    select_label("Spare");
    set_script(&format!("e0=;e1={PREFIX}new;e2=;e3=x9;e4=;e5=~/.ssh/k;o"));
    call(remote_add_dialog);
    assert_eq!(calls(), "[dialog Add Remote Machine (SSH)][chrome]");
    assert_rows(&format!(
        " L Prod/<1>+{{ Alpha<u@{PREFIX}ok:22> }} Spare/<1>+{{ {PREFIX}new<{PREFIX}new:22> }} Beta<{PREFIX}bad:2222> <{PREFIX}ok:22>"
    ));
    assert_eq!(selected(), format!("{PREFIX}new"));
    let rm = sel_machine().borrow().clone();
    assert!(rm.id_bytes().unwrap().starts_with(b"rem_"));
    assert_eq!(rm.user_bytes().as_deref(), Some(&b""[..]));
    assert_eq!(rm.port, 22);
    assert_eq!(rm.remote_path_bytes().as_deref(), Some(&b"~"[..]));
    assert_eq!(rm.identity_file_bytes().as_deref(), Some(&b"~/.ssh/k"[..]));
    assert!(!rm.from_ssh_config);
    let saved = read_config("remotes.xml");
    assert!(
        saved.contains(&format!(
            "host=\"{PREFIX}new\" user=\"\" port=\"22\" path=\"~\" key=\"~/.ssh/k\" folder=\"rfold_2\""
        )),
        "{saved}"
    );
    // No host: nothing added; Cancel: nothing
    calls_clear();
    set_script("e1=;o");
    call(remote_add_dialog);
    set_script("e1=x;c");
    call(remote_add_dialog);
    assert_eq!(calls(), "[dialog Add Remote Machine (SSH)][dialog Add Remote Machine (SSH)]");
    assert_eq!(remote_machines(app()).len(), 4);
    // Edited: renamed, its port, moved to the top level
    set_script("e0=Gamma;e3=2200;f0;o");
    call(remote_edit_dialog);
    assert_rows(&format!(
        " L Prod/<1>+{{ Alpha<u@{PREFIX}ok:22> }} Spare/+{{   (empty) }} Beta<{PREFIX}bad:2222> <{PREFIX}ok:22> Gamma<{PREFIX}new:2200>"
    ));
    assert_eq!(selected(), "Gamma");
    // Removed, after Cancel then Delete
    calls_clear();
    set_script("c");
    call(remote_delete_selected);
    assert_eq!(
        calls(),
        format!(
            "[dialog Remove Remote Machine: Are you sure you want to remove remote machine 'Gamma' ({PREFIX}new)?]"
        )
    );
    set_script("o");
    call(remote_delete_selected);
    assert!(find_in(&top(), "Gamma").is_none());
    // A folder made (its name stripped), renamed, deleted: its machine to the top level
    set_script("e0=  Box  ;o");
    call(remote_new_folder_dialog);
    assert_eq!(selected(), "Box");
    assert_eq!(glyph(&row_of("Box")), "folder");
    set_script("e0=   ;o");
    call(remote_new_folder_dialog);
    assert_eq!(remote_folders(app()).len(), 3);
    select_label("Prod");
    set_script("e0=Live;o");
    call(remote_edit_dialog);
    assert_eq!(selected(), "Live");
    assert_eq!(glyph(&row_of("Live")), "starred");
    calls_clear();
    set_script("o");
    call(remote_delete_selected);
    assert_eq!(
        calls(),
        "[dialog Delete Remote Folder: Delete the folder “Live”? Its 1 machine moves to the top level.][chrome]"
    );
    assert_rows(&format!(
        " L Spare/+{{   (empty) }} Box/+{{   (empty) }} Alpha<u@{PREFIX}ok:22> Beta<{PREFIX}bad:2222> <{PREFIX}ok:22>"
    ));
    assert_eq!(selected(), host_name());
    select_label("Box");
    calls_clear();
    set_script("c");
    call(remote_delete_folder_selected);
    assert_eq!(calls(), "[dialog Delete Remote Folder: Delete the empty folder “Box”?]");
    set_script("");
}

fn key(app: App, keyval: i32, state: u32) -> bool {
    remote_handle_key(app, gdk_key(keyval as u32), gdk_mods(state))
}

fn connect() {
    if no_display() {
        return;
    }
    setup(true);
    let app = app();
    // c: connected, staying in the view
    select_label("Alpha");
    assert!(key(app, gdk::GDK_KEY_c, 0));
    spin(300);
    assert_eq!(view(), SidebarView::Remote);
    assert!(sel_machine().borrow().is_connected);
    assert!(row_of("Alpha").badge().contains("Connected"));
    assert_eq!(glyph(&row_of("Alpha")), "remote-connected");
    assert!(!app.explorer.remote_id.is_set());
    // Enter: its files opened, the workspace on it
    let rm = sel_machine();
    call(remote_activate_selected);
    spin(300);
    assert_eq!(view(), SidebarView::Files);
    assert_eq!(text(&app.explorer.remote_id).as_deref(), Some("rem_a"));
    assert_eq!(text(&app.workspaces.layouts[1].remote_id).as_deref(), Some("rem_a"));
    assert_eq!(text(&app.explorer.base_dir).as_deref().map(str::as_bytes), rm.borrow().mount_point_bytes().as_deref());
    // Disconnected: back home
    assert!(remote_disconnect_machine(app, b"rem_a"));
    assert!(!rm.borrow().is_connected);
    assert!(!app.explorer.remote_id.is_set());
    assert!(!app.workspaces.layouts[1].remote_id.is_set());
    assert_eq!(text(&app.explorer.base_dir).as_deref(), glib::home_dir().to_str());
    assert!(!remote_disconnect_machine(app, b"rem_none"));
    // Refused: its message
    set_view(SidebarView::Remote);
    refresh();
    select_label("Beta");
    calls_clear();
    set_script("o");
    call(remote_toggle_connect_selected);
    let c = calls();
    assert!(c.starts_with(&format!("[dialog Connection Failed: Could not connect to 'Beta' ({PREFIX}bad):")), "{c}");
    assert!(c.contains("Connection refused"), "{c}");
    assert!(!sel_machine().borrow().is_connected);
    // Save & Connect: added then connected and opened
    calls_clear();
    set_script(&format!("e0=Delta;e1={PREFIX}ok;a"));
    call(remote_add_dialog);
    spin(300);
    assert_eq!(view(), SidebarView::Files);
    let id = text(&app.explorer.remote_id).as_deref().unwrap().to_owned();
    let rm = find_machine(app, id.as_bytes()).unwrap();
    assert_eq!(rm.borrow().name_bytes().as_deref(), Some(&b"Delta"[..]));
    assert!(rm.borrow().is_connected);
    // Already connected: opened again
    set_view(SidebarView::Remote);
    app.explorer.base_dir.set(Some(root().as_bytes()));
    assert!(remote_connect_machine(app, id.as_bytes()));
    assert_eq!(text(&app.explorer.base_dir).as_deref().map(str::as_bytes), rm.borrow().mount_point_bytes().as_deref());
    assert!(!remote_connect_machine(app, b"rem_none"));
    // c on a connected machine: disconnected
    set_view(SidebarView::Remote);
    refresh();
    select_label("Delta");
    call(remote_toggle_connect_selected);
    assert!(!rm.borrow().is_connected);
    set_script("");
}

fn popovers() -> Vec<Popover> {
    children(app().explorer.tree_view.get().unwrap()).into_iter().filter_map(|c| c.downcast().ok()).collect()
}

fn find_popover() -> Popover {
    popovers().into_iter().rfind(|p| p.is_visible()).expect("the menu")
}

/// The menu (a click below the rows) and its entries "label (key)", the
/// menu left open
fn menu_text() -> String {
    press(&click_of(app().explorer.tree_view.get().unwrap(), gdk::GDK_BUTTON_SECONDARY), 1, 10.0, 880.0); // below the rows
    spin(30);
    let entries = all_of::<Button>(find_popover()).into_iter().map(|b| {
        let labels = all_of::<Label>(b);
        let key = labels.get(1).map_or(String::new(), |k| format!(" ({})", k.text()));
        format!("{}{key}", labels[0].text())
    });
    entries.collect::<Vec<_>>().join("|")
}

fn click_menu(n: usize) {
    click(nth::<Button>(find_popover(), n));
    spin(30);
}

fn keys_and_menu() {
    if no_display() {
        return;
    }
    setup(true);
    let app = app();
    select_label("Beta");
    // Ctrl: not the view's; another view: nothing
    assert!(!key(app, gdk::GDK_KEY_a, gdk::GDK_CONTROL_MASK));
    assert!(!key(app, gdk::GDK_KEY_x, 0));
    set_view(SidebarView::Files);
    assert!(!key(app, gdk::GDK_KEY_t, 0));
    set_view(SidebarView::Remote);
    assert!(key(app, gdk::GDK_KEY_t, 0));
    #[cfg(have_vte)]
    {
        calls_clear();
        took_terminal(true);
        assert!(calls().ends_with(&format!("[ssh terminal {PREFIX}bad]")), "{}", calls());
    }
    // r, d, a, A with their dialogs (Cancel)
    calls_clear();
    set_script("cccc");
    assert!(key(app, gdk::GDK_KEY_r, 0));
    assert!(key(app, gdk::GDK_KEY_Delete, 0));
    assert!(key(app, gdk::GDK_KEY_a, 0));
    assert!(key(app, gdk::GDK_KEY_A, 0));
    assert_eq!(
        calls(),
        format!(
            "[dialog Edit Remote Machine][dialog Remove Remote Machine: Are you sure you want to remove remote machine 'Beta' ({PREFIX}bad)?]\
             [dialog Add Remote Machine (SSH)][dialog New Remote Folder]"
        )
    );
    // F5 (even with Ctrl): ~/.ssh/config read again
    let dir = format!("{}/.ssh", root());
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = format!("{dir}/config");
    std::fs::write(&cfg, format!("Host cfghost\n  HostName {PREFIX}cfg\n  User v\n")).unwrap(); // a host not known yet
    assert!(key(app, gdk::GDK_KEY_F5, gdk::GDK_CONTROL_MASK));
    assert!(find_in(&top(), "cfghost").is_some());
    assert_eq!(selected(), "Beta");
    let _ = std::fs::remove_file(&cfg);
    // Enter on a folder: expanded or collapsed
    select_label("Spare");
    assert!(key(app, gdk::GDK_KEY_Return, 0));
    assert!(is_expanded(&row_of("Spare")));
    // Enter on nothing: the add dialog
    tree().unselect_all();
    calls_clear();
    set_script("c");
    call(remote_activate_selected);
    assert_eq!(calls(), "[dialog Add Remote Machine (SSH)]");
    // The menus: a machine, a folder, the local machine, nothing
    select_label("Beta");
    assert_eq!(
        menu_text(),
        "Connect (Browse Files) (Enter)|Connect (c)|Open SSH Terminal (t)|Edit Machine… (F2)|\
         Delete Machine (Delete)|Add Remote Machine… (a)|New Folder… (Shift+A)|Re-scan ~/.ssh/config (F5)|\
         Collapse / Expand All"
    );
    calls_clear();
    click_menu(2);
    #[cfg(have_vte)]
    {
        calls_clear();
        took_terminal(true);
        assert!(calls().ends_with(&format!("[ssh terminal {PREFIX}bad]")), "{}", calls());
    }
    select_label("Spare");
    assert_eq!(
        menu_text(),
        "Expand / Collapse (Enter)|Edit Folder… (F2)|Delete Folder (Delete)|Add Machine Here… (a)|\
         New Folder… (Shift+A)|Re-scan ~/.ssh/config (F5)|Collapse / Expand All"
    );
    click_menu(0);
    assert!(!is_expanded(&row_of("Spare")));
    select_label(&host_name());
    assert_eq!(
        menu_text(),
        "Open in Explorer (Enter)|Open Terminal (t)|Add Remote Machine… (a)|New Folder… (Shift+A)|\
         Re-scan ~/.ssh/config (F5)|Collapse / Expand All"
    );
    calls_clear();
    click_menu(1);
    #[cfg(have_vte)]
    {
        took_terminal(false);
        let expected = format!("[terminal {}]", root()); // the home folder
        assert!(calls().contains(&expected), "{}", calls());
    }
    tree().unselect_all();
    assert_eq!(
        menu_text(),
        "Add Remote Machine… (a)|New Folder… (Shift+A)|Re-scan ~/.ssh/config (F5)|Collapse / Expand All"
    );
    click_menu(3);
    assert!(!any_expanded(app));
    // The menus closed go away (one popover left per right-click before)
    spin(50);
    assert_eq!(popovers().len(), 0);
    set_script("");
}
