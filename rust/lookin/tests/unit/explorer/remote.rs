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

use crate::support::display::no_display;
use crate::support::fake_volumes as fake;
use crate::support::sftp_test_server::{server_main, Server};
use crate::support::{borrowed, cstr, iterate, owned, setenv, terminal_spy, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_subscribe, APP_EVENT_CHROME_CHANGED};
use lookin::core::app_types::AppData;
use lookin::core::ssh_session::ssh_session_set_program;
use lookin::explorer::explorer_row::*;
use lookin::explorer::explorer_tree::*;
use lookin::explorer::remote::*;
use lookin::explorer::remote_menu::*;
use lookin::explorer::remote_session::{remote_session_close, remote_session_shutdown};
use lookin::explorer::remote_store::{remote_find_by_id, remote_folder_list, remote_free, remote_init, remote_machine_list, RemoteMachine};
use lookin::explorer::tree_nav::{select_row, tree_nav_selected};
use lookin::widgets::dialog::app_dialog_get_type;
use crate::support::dialog::{app_dialog_response, app_dialog_window_overlay_new};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::os::unix::fs::PermissionsExt;
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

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
// APP_RESPONSE_* (widgets/dialog.h)
use lookin::widgets::dialog::{APP_RESPONSE_APPLY, APP_RESPONSE_CANCEL, APP_RESPONSE_OK};
// SidebarView (core/app_types.rs)
use lookin::core::app_types::{SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_REMOTE};
// gdk/gdkkeysyms.h, gdk/gdkenums.h
const GDK_KEY_A: c_uint = gtk4::gdk::ffi::GDK_KEY_A as c_uint;
const GDK_KEY_A_LOWER: c_uint = 0x061;
const GDK_KEY_C: c_uint = gtk4::gdk::ffi::GDK_KEY_c as c_uint;
const GDK_KEY_R: c_uint = gtk4::gdk::ffi::GDK_KEY_r as c_uint;
const GDK_KEY_T: c_uint = gtk4::gdk::ffi::GDK_KEY_t as c_uint;
const GDK_KEY_X: c_uint = gtk4::gdk::ffi::GDK_KEY_x as c_uint;
const GDK_KEY_RETURN: c_uint = 0xff0d;
const GDK_KEY_F5: c_uint = gtk4::gdk::ffi::GDK_KEY_F5 as c_uint;
const GDK_KEY_DELETE: c_uint = 0xffff;
use gtk4::gdk::ffi::GDK_CONTROL_MASK;
const GDK_BUTTON_SECONDARY: c_uint = gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as c_uint;

type Row = *mut ExplorerRow;
type W = *mut GtkWidget;

struct Dirs {
    /// The folder of the test
    root: String,
}

static DIRS: OnceLock<Dirs> = OnceLock::new();

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static TREE: Cell<Tree> = const { Cell::new(null_mut()) };
    static WIN: Cell<W> = const { Cell::new(null_mut()) };
    /// The next dialogs' answers: "o" OK, "a" Save & Connect, "c" Cancel;
    /// text typed first in the entry n with "e<n>=<text>;", a folder chosen
    /// with "f<index>;". Each dialog's title is noted in calls, a message's
    /// text too.
    static SCRIPT: RefCell<String> = const { RefCell::new(String::new()) };
}

fn root() -> &'static str {
    &DIRS.get().unwrap().root
}

fn app() -> *mut AppData {
    APP.get()
}

fn tree() -> Tree {
    TREE.get()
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

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a live C string
    unsafe { borrowed(p) }
}

fn host_name() -> &'static str {
    // SAFETY: a plain GLib call
    s(unsafe { gffi::g_get_host_name() }).unwrap()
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
    // SAFETY: plain libc calls
    let parent = unsafe { libc::getppid() };
    while unsafe { libc::getppid() } == parent {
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
    let p = cstr(&program);
        ssh_session_set_program(Some(p.to_bytes()));
    fake::install(); // no disk
    let _ = DIRS.set(Dirs { root });
}

fn fini() {
    if !app().is_null() {
        remote_session_shutdown();
    }
    if let Some(d) = DIRS.get() {
        let _ = std::process::Command::new("rm").args(["-rf", &d.root]).status();
    }
}

unsafe extern "C" fn on_chrome(_app: *mut AppData) {
    calls_push("[chrome]");
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// The terminal opened last, recorded: "[terminal <folder>]" for a local
/// shell, "[ssh terminal <host>]" for a remote one (fake_ssh() logs the
/// host of an ssh with -t to SSH_TERM_LOG); waited for up to 10 s
#[cfg(have_vte)]
fn took_terminal(remote: bool) {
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
    // SAFETY: the suite's app and its panel
    while unsafe { g::gtk_widget_get_visible((*app()).term_scroll) } != 0 && Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    spin(50);
    calls_push(&format!("[ssh terminal {}]", text.as_deref().unwrap_or("-")));
}

fn is_a(w: W, t: gffi::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn children(w: W) -> Vec<W> {
    crate::support::widget_tree::children(w)
}

fn find_dialog(w: W) -> W {
    if w.is_null() {
        return null_mut();
    }
    // SAFETY: a live widget
    if is_a(w, app_dialog_get_type()) && unsafe { g::gtk_widget_get_visible(w) } != 0 {
        return w;
    }
    for c in children(w) {
        let f = find_dialog(c);
        if !f.is_null() {
            return f;
        }
    }
    null_mut()
}

fn find_all(w: W, t: gffi::GType, out: &mut Vec<W>) {
    if is_a(w, t) {
        out.push(w);
    }
    for c in children(w) {
        find_all(c, t, out);
    }
}

fn nth(w: W, t: gffi::GType, n: usize) -> W {
    let mut all = Vec::new();
    find_all(w, t, &mut all);
    all.get(n).copied().unwrap_or(null_mut())
}

fn label_text(w: W) -> &'static str {
    // SAFETY: a live label
    s(unsafe { g::gtk_label_get_text(w.cast()) }).unwrap_or("")
}

unsafe extern "C" fn answer(_data: *mut c_void) -> gffi::gboolean {
    // SAFETY: the test window
    let dialog = find_dialog(unsafe { g::gtk_window_get_child(WIN.get().cast()) });
    let script = SCRIPT.with_borrow(String::clone);
    if dialog.is_null() || script.is_empty() {
        return gffi::GTRUE;
    }
    // SAFETY: the dialog's widgets
    unsafe {
        let title = nth(dialog, g::gtk_label_get_type(), 0);
        calls_push(&format!("[dialog {}", label_text(title)));
        let message = nth(dialog, g::gtk_label_get_type(), 1);
        if g::gtk_label_get_wrap(message.cast()) != 0 {
            calls_push(&format!(": {}", label_text(message)));
        }
        calls_push("]");
        let mut rest = script.as_str();
        while rest.starts_with('e') || rest.starts_with('f') {
            let end = rest.find(';').unwrap();
            let arg = &rest[1..end];
            if rest.starts_with('e') {
                let (n, text) = arg.split_once('=').unwrap();
                let t = cstr(text);
                g::gtk_editable_set_text(nth(dialog, g::gtk_entry_get_type(), n.parse().unwrap()).cast(), t.as_ptr());
            } else {
                g::gtk_drop_down_set_selected(nth(dialog, g::gtk_drop_down_get_type(), 0).cast(), arg.parse().unwrap());
            }
            rest = &rest[end + 1..];
        }
        let resp = match rest.as_bytes()[0] {
            b'o' => APP_RESPONSE_OK,
            b'a' => APP_RESPONSE_APPLY,
            _ => APP_RESPONSE_CANCEL,
        };
        SCRIPT.set(rest[1..].to_string());
        app_dialog_response(dialog.cast(), resp);
    }
    gffi::GTRUE
}

fn config_file(name: &str) -> String {
    let dir = lookin::core::app_paths::app_config_path().to_str().unwrap().to_string();
    std::fs::create_dir_all(&dir).unwrap();
    format!("{dir}/{name}")
}

fn read_config(name: &str) -> String {
    std::fs::read_to_string(config_file(name)).unwrap_or_else(|_| "(none)".to_string())
}

fn row_is(r: Row, ty: &std::ffi::CStr) -> bool {
    // SAFETY: a live row, a C string
    unsafe { explorer_row_is(r, ty.as_ptr()) != 0 }
}

/// The rows: " label" (the local machine "L", a folder "label/", a badge in
/// "<...>" as plain text, expanded "+{...}"; the machines' subtrees left out)
fn rows_text(out: &mut String, parent: Row) {
    // SAFETY: live rows of the suite's tree
    unsafe {
        for i in 0..explorer_row_n_children(parent) {
            let c = explorer_row_child(parent, i);
            if row_is(c, c"local_machine") {
                out.push_str(" L");
                continue;
            }
            if !row_is(c, c"remote") && !row_is(c, c"remote_folder") && !row_is(c, c"-") {
                continue;
            }
            out.push_str(&format!(" {}{}", s((*c).label).unwrap_or("(null)"), if row_is(c, c"remote_folder") { "/" } else { "" }));
            if !(*c).badge.is_null() && *(*c).badge != 0 {
                let mut plain: *mut c_char = null_mut();
                gtk4::pango::ffi::pango_parse_markup((*c).badge, -1, 0, null_mut(), &mut plain, null_mut(), null_mut());
                out.push_str(&format!("<{}>", owned(plain).unwrap_or_default()));
            }
            if row_is(c, c"remote") && s((*c).glyph) == Some("remote-connected") {
                out.push('*');
            }
            if row_is(c, c"remote_folder") && explorer_tree_is_expanded(tree(), c) != 0 {
                out.push_str("+{");
                rows_text(out, c);
                out.push_str(" }");
            }
        }
    }
}

fn assert_rows(expected: &str) {
    let mut out = String::new();
    // SAFETY: the suite's tree
    rows_text(&mut out, unsafe { explorer_tree_get_root(tree()) });
    assert_eq!(out, expected);
}

fn find_in(parent: Row, label: &str) -> Row {
    // SAFETY: live rows
    unsafe {
        for i in 0..explorer_row_n_children(parent) {
            let c = explorer_row_child(parent, i);
            if s((*c).label) == Some(label) {
                return c;
            }
            let r = find_in(c, label);
            if !r.is_null() {
                return r;
            }
        }
    }
    null_mut()
}

fn top() -> Row {
    // SAFETY: the suite's tree
    unsafe { explorer_tree_get_root(tree()) }
}

fn row_of(label: &str) -> Row {
    let row = find_in(top(), label);
    assert!(!row.is_null(), "no row {label}");
    row
}

fn select_label(label: &str) {
    // SAFETY: the suite's app, a row of its tree
    unsafe { select_row(app(), row_of(label)) };
}

fn selected() -> String {
    // SAFETY: the suite's app
    let row = unsafe { tree_nav_selected(app()) };
    // SAFETY: a live row
    if row.is_null() { "-".to_string() } else { s(unsafe { (*row).label }).unwrap_or("").to_string() }
}

fn glyph(r: Row) -> Option<&'static str> {
    // SAFETY: a live row
    s(unsafe { (*r).glyph })
}

fn path(r: Row) -> Option<&'static str> {
    // SAFETY: a live row
    s(unsafe { (*r).path })
}

unsafe extern "C" fn on_toggled(_t: Tree, row: Row, expanded: c_int, data: *mut c_void) {
    // SAFETY: data is the suite's app, row a row of its tree
    unsafe { remote_handle_row_toggled(data.cast(), row, expanded) };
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
    if app().is_null() {
        let app = crate::support::app::app_new();
        APP.set(app);
        // SAFETY: GTK started; the suite's app; handlers of the signals'
        // and events' signatures
        unsafe {
            (*app).expanded_paths =
                gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free), None).cast();
            (*app).num_workspaces = 2;
            (*app).current_ws = 1;
            let tree = explorer_tree_new();
            TREE.set(tree);
            (*app).tree = tree;
            (*app).tree_view = explorer_tree_get_widget(tree).cast();
            let tog: unsafe extern "C" fn(Tree, Row, c_int, *mut c_void) = on_toggled;
            gobject::g_signal_connect_data(tree.cast(), c"row-toggled".as_ptr(), Some(std::mem::transmute::<_, unsafe extern "C" fn()>(tog)),
                                           app.cast(), None, 0);
            (*app).text_view = g::gtk_text_view_new();
            (*app).buffer = g::gtk_text_view_get_buffer((*app).text_view.cast());
            let scroll = g::gtk_scrolled_window_new();
            g::gtk_scrolled_window_set_child(scroll.cast(), (*app).tree_view);
            let win = g::gtk_window_new();
            WIN.set(win);
            g::gtk_window_set_default_size(win.cast(), 600, 900);
            g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(scroll));
            g::gtk_window_present(win.cast());
            (*app).window = win.cast();
            app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
            remote_attach_context_menu(app);
            gffi::g_timeout_add(20, Some(answer), null_mut());
            terminal_spy::setup(app);
        }
    }
    let app = app();
    // SAFETY: the suite's app, its machines and tree
    unsafe {
        let mut l = remote_machine_list(app);
        while !l.is_null() {
            let rm = (*l).data as *mut RemoteMachine;
            if (*rm).is_connected != 0 {
                remote_session_close(&*rm);
            }
            l = (*l).next;
        }
        explorer_tree_unselect_all(tree());
        remote_free(app);
    }
    let p = config_file("remotes.xml");
    if sample {
        std::fs::write(&p, xml()).unwrap();
    } else {
        let _ = std::fs::remove_file(&p);
    }
    let _ = std::fs::remove_file(format!("{}/.ssh/config", root()));
    // SAFETY: the suite's app
    unsafe {
        gffi::g_free((*app).base_dir.cast());
        (*app).base_dir = crate::support::app::gstr(root());
        (*app).sidebar_view = SIDEBAR_VIEW_REMOTE;
        remote_init(app);
        remote_refresh(app);
    }
    spin(50);
    calls_clear();
}

fn sample() -> String {
    format!(" L Prod/<1>+{{ Alpha<u@{PREFIX}ok:22> }} Spare/ Beta<{PREFIX}bad:2222> <{PREFIX}ok:22>")
}

fn any_expanded(app: *mut AppData) -> bool {
    // SAFETY: NULL or the suite's app
    unsafe { remote_any_expanded(app) != 0 }
}

fn toggled(app: *mut AppData, row: Row, expanded: bool) -> bool {
    // SAFETY: NULL or the suite's app, a live row
    unsafe { remote_handle_row_toggled(app, row, expanded as c_int) != 0 }
}

fn refresh() {
    // SAFETY: the suite's app
    unsafe { remote_refresh(app()) };
}

fn set_view(view: c_int) {
    // SAFETY: the suite's app
    unsafe { (*app()).sidebar_view = view };
}

fn view() -> c_int {
    // SAFETY: the suite's app
    unsafe { (*app()).sidebar_view }
}

fn sel_machine() -> *mut RemoteMachine {
    // SAFETY: the suite's app
    unsafe { remote_get_selected(app()) }
}

fn expand(row: Row, yes: bool) {
    // SAFETY: the suite's tree, a live row
    unsafe { explorer_tree_set_expanded(tree(), row, yes as c_int) };
}

fn is_expanded(row: Row) -> bool {
    // SAFETY: the suite's tree, a live row
    unsafe { explorer_tree_is_expanded(tree(), row) != 0 }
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
    assert_eq!(glyph(row_of("Prod")), Some("starred"));
    assert_eq!(path(row_of("Alpha")), Some("rem_a"));
    assert_eq!(path(row_of("Prod")), Some("rfold_1"));
    // "(empty)" under an empty folder
    expand(row_of("Spare"), true);
    assert_rows(&format!(" L Prod/<1>+{{ Alpha<u@{PREFIX}ok:22> }} Spare/+{{   (empty) }} Beta<{PREFIX}bad:2222> <{PREFIX}ok:22>"));
    let saved = read_config("remotes.xml");
    assert!(saved.contains("name=\"Spare\" icon=\"folder\" expanded=\"true\""), "{saved}");
    // The selection kept by a refresh, by its type and id
    select_label("Beta");
    // SAFETY: the selected machine
    assert_eq!(s(unsafe { (*sel_machine()).id }), Some("rem_b"));
    refresh();
    assert_eq!(selected(), "Beta");
    assert!(calls().contains("[chrome]"));
    select_label("Prod");
    assert!(sel_machine().is_null());
    // Not the Machines view: nothing redrawn
    set_view(SIDEBAR_VIEW_FILES);
    calls_clear();
    refresh();
    assert_eq!(calls(), "");
    set_view(SIDEBAR_VIEW_REMOTE);
    // A machine's row: its disks' module's; another row: not the view's
    assert!(toggled(app(), row_of("Beta"), true));
    assert!(!toggled(app(), row_of("  (empty)"), true));
    assert!(!toggled(null_mut(), row_of("Prod"), true));
}

fn toggle_all(app: *mut AppData) {
    // SAFETY: NULL or the suite's app
    unsafe { remote_toggle_collapse_expand(app) };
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
    // SAFETY: the suite's tree
    assert!(!is_expanded(unsafe { explorer_row_child(top(), 0) }));
    let saved = read_config("remotes.xml");
    assert!(saved.contains("name=\"Prod\" icon=\"starred\" expanded=\"false\""), "{saved}");
    toggle_all(app());
    assert!(any_expanded(app()));
    assert_rows(&format!(" L Prod/<1>+{{ Alpha<u@{PREFIX}ok:22> }} Spare/+{{   (empty) }} Beta<{PREFIX}bad:2222> <{PREFIX}ok:22>"));
    assert_eq!(selected(), "Prod");
    // The local machine's Disks selected: the local machine once collapsed
    select_label("Disks");
    toggle_all(app());
    assert_eq!(selected(), host_name());
    toggle_all(null_mut());
}

fn call(f: unsafe extern "C" fn(*mut AppData)) {
    // SAFETY: the suite's app
    unsafe { f(app()) };
}

fn list_len(l: *mut gffi::GList) -> u32 {
    // SAFETY: a GList of the app
    unsafe { gffi::g_list_length(l) }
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
    let rm = sel_machine();
    // SAFETY: the selected machine
    unsafe {
        assert!(s((*rm).id).unwrap().starts_with("rem_"));
        assert_eq!(s((*rm).user), Some(""));
        assert_eq!((*rm).port, 22);
        assert_eq!(s((*rm).remote_path), Some("~"));
        assert_eq!(s((*rm).identity_file), Some("~/.ssh/k"));
        assert!((*rm).from_ssh_config == 0);
    }
    let saved = read_config("remotes.xml");
    assert!(saved.contains(&format!("host=\"{PREFIX}new\" user=\"\" port=\"22\" path=\"~\" key=\"~/.ssh/k\" folder=\"rfold_2\"")), "{saved}");
    // No host: nothing added; Cancel: nothing
    calls_clear();
    set_script("e1=;o");
    call(remote_add_dialog);
    set_script("e1=x;c");
    call(remote_add_dialog);
    assert_eq!(calls(), "[dialog Add Remote Machine (SSH)][dialog Add Remote Machine (SSH)]");
    // SAFETY: the suite's app
    assert_eq!(list_len(unsafe { remote_machine_list(app()) }), 4);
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
    assert_eq!(calls(), format!("[dialog Remove Remote Machine: Are you sure you want to remove remote machine 'Gamma' ({PREFIX}new)?]"));
    set_script("o");
    call(remote_delete_selected);
    assert!(find_in(top(), "Gamma").is_null());
    // A folder made (its name stripped), renamed, deleted: its machine to the top level
    set_script("e0=  Box  ;o");
    call(remote_new_folder_dialog);
    assert_eq!(selected(), "Box");
    assert_eq!(glyph(row_of("Box")), Some("folder"));
    set_script("e0=   ;o");
    call(remote_new_folder_dialog);
    // SAFETY: the suite's app
    assert_eq!(list_len(unsafe { remote_folder_list(app()) }), 3);
    select_label("Prod");
    set_script("e0=Live;o");
    call(remote_edit_dialog);
    assert_eq!(selected(), "Live");
    assert_eq!(glyph(row_of("Live")), Some("starred"));
    calls_clear();
    set_script("o");
    call(remote_delete_selected);
    assert_eq!(calls(), "[dialog Delete Remote Folder: Delete the folder “Live”? Its 1 machine moves to the top level.][chrome]");
    assert_rows(&format!(" L Spare/+{{   (empty) }} Box/+{{   (empty) }} Alpha<u@{PREFIX}ok:22> Beta<{PREFIX}bad:2222> <{PREFIX}ok:22>"));
    assert_eq!(selected(), host_name());
    select_label("Box");
    calls_clear();
    set_script("c");
    call(remote_delete_folder_selected);
    assert_eq!(calls(), "[dialog Delete Remote Folder: Delete the empty folder “Box”?]");
    set_script("");
}

fn key(app: *mut AppData, keyval: c_uint, state: c_uint) -> bool {
    // SAFETY: NULL or the suite's app
    unsafe { remote_handle_key(app, keyval, state) != 0 }
}

fn connect() {
    if no_display() {
        return;
    }
    setup(true);
    let app = app();
    // c: connected, staying in the view
    select_label("Alpha");
    assert!(key(app, GDK_KEY_C, 0));
    spin(300);
    assert_eq!(view(), SIDEBAR_VIEW_REMOTE);
    // SAFETY: the selected machine, the suite's app
    unsafe {
        assert!((*sel_machine()).is_connected != 0);
        assert!(s((*row_of("Alpha")).badge).unwrap_or("").contains("Connected"));
        assert_eq!(glyph(row_of("Alpha")), Some("remote-connected"));
        assert!((*app).current_remote_id.is_null());
    }
    // Enter: its files opened, the workspace on it
    let rm = sel_machine();
    call(remote_activate_selected);
    spin(300);
    // SAFETY: the suite's app, its machines
    unsafe {
        assert_eq!(view(), SIDEBAR_VIEW_FILES);
        assert_eq!(s((*app).current_remote_id), Some("rem_a"));
        assert_eq!(s((*app).workspaces[1].remote_id), Some("rem_a"));
        assert_eq!(s((*app).base_dir), s((*rm).mount_point));
        // Disconnected: back home
        assert!(remote_disconnect_machine(app, rm) != 0);
        assert!((*rm).is_connected == 0);
        assert!((*app).current_remote_id.is_null());
        assert!((*app).workspaces[1].remote_id.is_null());
        assert_eq!(s((*app).base_dir), s(gffi::g_get_home_dir()));
        assert!(remote_disconnect_machine(app, null_mut()) == 0);
    }
    // Refused: its message
    set_view(SIDEBAR_VIEW_REMOTE);
    refresh();
    select_label("Beta");
    calls_clear();
    set_script("o");
    call(remote_toggle_connect_selected);
    let c = calls();
    assert!(c.starts_with(&format!("[dialog Connection Failed: Could not connect to 'Beta' ({PREFIX}bad):")), "{c}");
    assert!(c.contains("Connection refused"), "{c}");
    // SAFETY: the selected machine
    assert!(unsafe { (*sel_machine()).is_connected } == 0);
    // Save & Connect: added then connected and opened
    calls_clear();
    set_script(&format!("e0=Delta;e1={PREFIX}ok;a"));
    call(remote_add_dialog);
    spin(300);
    assert_eq!(view(), SIDEBAR_VIEW_FILES);
    // SAFETY: the suite's app, its machines
    unsafe {
        let rm = remote_find_by_id(app, (*app).current_remote_id);
        assert_eq!(s((*rm).name), Some("Delta"));
        assert!((*rm).is_connected != 0);
        // Already connected: opened again
        set_view(SIDEBAR_VIEW_REMOTE);
        gffi::g_free((*app).base_dir.cast());
        (*app).base_dir = crate::support::app::gstr(root());
        assert!(remote_connect_machine(app, rm) != 0);
        assert_eq!(s((*app).base_dir), s((*rm).mount_point));
        assert!(remote_connect_machine(app, null_mut()) == 0);
        // c on a connected machine: disconnected
        set_view(SIDEBAR_VIEW_REMOTE);
        refresh();
        select_label("Delta");
        call(remote_toggle_connect_selected);
        assert!((*rm).is_connected == 0);
    }
    set_script("");
}

fn find_popover() -> W {
    let mut found = null_mut();
    // SAFETY: the suite's app and its view
    unsafe {
        for c in children((*app()).tree_view) {
            if is_a(c, g::gtk_popover_get_type()) && g::gtk_widget_get_visible(c) != 0 {
                found = c;
            }
        }
    }
    found
}

/// The menu (a click below the rows) and its entries "label (key)", the
/// menu left open
fn menu_text() -> String {
    // SAFETY: the suite's app, its view and controllers
    unsafe {
        let list = g::gtk_widget_observe_controllers((*app()).tree_view);
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(list) {
            let c = gtk4::gio::ffi::g_list_model_get_item(list, i);
            if is_a(c.cast(), g::gtk_gesture_click_get_type()) && g::gtk_gesture_single_get_button(c.cast()) == GDK_BUTTON_SECONDARY {
                gobject::g_signal_emit_by_name(c.cast(), c"pressed".as_ptr(), 1 as c_int, 10.0f64, 880.0f64); // below the rows
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
    }
    spin(30);
    let pop = find_popover();
    assert!(!pop.is_null());
    let mut buttons = Vec::new();
    // SAFETY: a type function
    find_all(pop, unsafe { g::gtk_button_get_type() }, &mut buttons);
    let mut out = String::new();
    for (i, &b) in buttons.iter().enumerate() {
        // SAFETY: a type function
        let lt = unsafe { g::gtk_label_get_type() };
        let k = nth(b, lt, 1);
        out.push_str(&format!("{}{}", if i > 0 { "|" } else { "" }, label_text(nth(b, lt, 0))));
        if !k.is_null() {
            out.push_str(&format!(" ({})", label_text(k)));
        }
    }
    out
}

fn click_menu(n: usize) {
    let mut buttons = Vec::new();
    // SAFETY: a type function
    find_all(find_popover(), unsafe { g::gtk_button_get_type() }, &mut buttons);
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(buttons[n].cast(), c"clicked".as_ptr()) };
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
    assert!(!key(app, GDK_KEY_A_LOWER, GDK_CONTROL_MASK));
    assert!(!key(app, GDK_KEY_X, 0));
    set_view(SIDEBAR_VIEW_FILES);
    assert!(!key(app, GDK_KEY_T, 0));
    set_view(SIDEBAR_VIEW_REMOTE);
    assert!(!key(null_mut(), GDK_KEY_T, 0));
    assert!(key(app, GDK_KEY_T, 0));
    #[cfg(have_vte)]
    {
        calls_clear();
        took_terminal(true);
        assert!(calls().ends_with(&format!("[ssh terminal {PREFIX}bad]")), "{}", calls());
    }
    // r, d, a, A with their dialogs (Cancel)
    calls_clear();
    set_script("cccc");
    assert!(key(app, GDK_KEY_R, 0));
    assert!(key(app, GDK_KEY_DELETE, 0));
    assert!(key(app, GDK_KEY_A_LOWER, 0));
    assert!(key(app, GDK_KEY_A, 0));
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
    assert!(key(app, GDK_KEY_F5, GDK_CONTROL_MASK));
    assert!(!find_in(top(), "cfghost").is_null());
    assert_eq!(selected(), "Beta");
    let _ = std::fs::remove_file(&cfg);
    // Enter on a folder: expanded or collapsed
    select_label("Spare");
    assert!(key(app, GDK_KEY_RETURN, 0));
    assert!(is_expanded(row_of("Spare")));
    // Enter on nothing: the add dialog
    // SAFETY: the suite's tree
    unsafe { explorer_tree_unselect_all(tree()) };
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
    assert!(!is_expanded(row_of("Spare")));
    select_label(host_name());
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
    // SAFETY: the suite's tree
    unsafe { explorer_tree_unselect_all(tree()) };
    assert_eq!(menu_text(), "Add Remote Machine… (a)|New Folder… (Shift+A)|Re-scan ~/.ssh/config (F5)|Collapse / Expand All");
    click_menu(3);
    assert!(!any_expanded(app));
    // The menus closed go away (one popover left per right-click before)
    spin(50);
    // SAFETY: the suite's app and its view; a type function
    let (view, pt) = unsafe { ((*app).tree_view, g::gtk_popover_get_type()) };
    let left = children(view).into_iter().filter(|&c| is_a(c, pt)).count();
    assert_eq!(left, 0);
    set_script("");
}
