//! The connection to remote machines (explorer/remote_session.rs): one
//! master SSH connection per machine (ssh_session) for its files over SFTP
//! (vfs) and its remote commands; the password and passphrase prompts of
//! ssh shown as dialogs (ssh_askpass).

use crate::core::app_types::AppData;
use crate::core::ssh_askpass::{ssh_askpass_reply, ssh_askpass_serve, ssh_askpass_stop, AskFunc, Request};
#[cfg(have_libssh)]
use crate::core::ssh_link::{ssh_link_close, ssh_link_connect, ssh_link_enabled, ssh_link_is_up, ssh_link_reply,
                            ssh_link_unref, SshLink, SshLinkAsk};
#[cfg(have_libssh)]
use crate::core::ssh_relay::{ssh_relay_serve, ssh_relay_set_program, ssh_relay_stop};
use crate::core::ssh_session::{ssh_master_is_up, ssh_master_start, ssh_master_stop, ssh_session_cleanup_stale,
                               ssh_session_on_master_missing, ssh_session_shares_connection, SshMaster, SshTarget};
use crate::core::vfs::{vfs_error_is_connection, vfs_mount, vfs_shutdown, vfs_stat, vfs_unmount, VfsEntry};
use crate::explorer::remote_store::{find_machine, machine_ref, remote_machine_mount_nth, remote_machine_target,
                                    remote_machines, RemoteMachine};
use crate::gettext::tr;
use crate::glib::{Gboolean, FALSE};
use crate::widgets::dialog::AppDialog;
use gtk4::glib;
use gtk4::glib::ffi as gffi;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};

use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_NO, APP_RESPONSE_OK, APP_RESPONSE_YES};
/// SSH_ASKPASS_SECRET / CONFIRM / NOTICE and SSH_LINK_ASK_* (same order)
const ASK_CONFIRM: c_int = 1;
const ASK_NOTICE: c_int = 2;

/// The master connection of a machine
/// (its machine id is its key in Session.masters)
struct MasterEntry {
    /// the machine's name, for the messages
    label: Vec<u8>,
    master: *mut SshMaster,
    #[cfg(have_libssh)]
    link: *mut SshLink,
    starting: bool,
    /// refused or failed: opened again only by the next connect
    failed: bool,
    /// why it failed
    error: Option<Vec<u8>>,
    /// main loops of remote_session_connect() calls waiting for it
    waiters: Vec<glib::MainLoop>,
}

// No borrow of MASTERS or CONNECTING is held across a call out of this
// module: the callbacks of ssh and of the main loop come back here
thread_local! {
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    /// machine id -> MasterEntry (boxed: ready() holds a pointer to it)
    static MASTERS: RefCell<HashMap<Vec<u8>, Box<MasterEntry>>> = RefCell::new(HashMap::new());
    /// ids of the machines being connected
    static CONNECTING: RefCell<HashSet<Vec<u8>>> = RefCell::new(HashSet::new());
}

/// The entry of a machine, borrowed until it is removed
fn master_of(id: &[u8]) -> Option<*mut MasterEntry> {
    MASTERS.with_borrow_mut(|m| m.get_mut(id).map(|b| &mut **b as *mut MasterEntry))
}

unsafe fn bytes<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        b""
    } else {
        CStr::from_ptr(p).to_bytes()
    }
}

#[cfg(have_libssh)]
fn use_libssh() -> bool {
    ssh_link_enabled() != FALSE
}

// ---- ssh prompts --------------------------------------------------------

/// Where the answer of a prompt goes (once): ssh_askpass or a libssh link
enum Reply {
    Askpass(Option<Box<Request>>),
    #[cfg(have_libssh)]
    Link(*mut SshLinkAsk),
}

impl Reply {
    /// Answer (None: refused)
    fn send(self, answer: Option<&CStr>) {
        match self {
            Reply::Askpass(request) => {
                if let Some(request) = request {
                    ssh_askpass_reply(request, answer);
                }
            }
            #[cfg(have_libssh)]
            // SAFETY: the ask of on_link_ask(), answered once
            Reply::Link(ask) => unsafe { ssh_link_reply(ask, answer.map_or(null(), CStr::as_ptr)) },
        }
    }
}

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// The main window of the application
fn app_window(app: *mut AppData) -> Option<gtk4::Window> {
    // SAFETY: NULL or the application (step 6); NULL or its window
    let w: Option<gtk4::Widget> = unsafe { app.as_ref().and_then(|a| from_glib_none(a.window.cast::<gtk4::ffi::GtkWidget>())) };
    w.and_then(|w| w.downcast().ok())
}

fn notice(app: *mut AppData, msg: Option<&[u8]>) {
    crate::core::app_events::notice(app, msg, false);
}

/// Shared prompt dialog for ssh_askpass (ask) and ssh_link (on_link_ask)
fn show_prompt_dialog(app: *mut AppData, notice_only: bool, confirm: bool, prompt: &[u8], reply: Reply) {
    let text = crate::glib::strip(&crate::glib::make_valid(prompt)).to_vec();
    if notice_only {
        notice(app, Some(&text));
        return;
    }
    let Some(window) = app_window(app) else {
        reply.send(None);
        return;
    };
    let dlg = if confirm {
        let d = AppDialog::new(Some(&tr_text("SSH Confirmation")), Some(&window));
        d.add_button(&tr_text("_No"), APP_RESPONSE_NO);
        d.add_button(&tr_text("_Yes"), APP_RESPONSE_YES);
        d
    } else {
        let d = AppDialog::new(Some(&tr_text("SSH Authentication")), Some(&window));
        d.add_button(&tr_text("_Cancel"), APP_RESPONSE_CANCEL);
        d.add_button(&tr_text("_OK"), APP_RESPONSE_OK);
        d
    };
    dlg.set_default_response(if confirm { APP_RESPONSE_YES } else { APP_RESPONSE_OK });
    dlg.set_width(440);
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    bx.set_margin_top(14);
    bx.set_margin_bottom(14);
    bx.set_margin_start(16);
    bx.set_margin_end(16);
    dlg.content_area().append(&bx);
    let label = gtk4::Label::new(Some(&String::from_utf8_lossy(&text)));
    label.set_wrap(true);
    label.set_xalign(0.0);
    label.set_selectable(true); // a host key fingerprint can be copied
    bx.append(&label);

    let entry = (!confirm).then(|| {
        let e = gtk4::PasswordEntry::new();
        e.set_show_peek_icon(true);
        e.set_activates_default(true);
        bx.append(&e);
        e
    });
    let reply = RefCell::new(Some(reply));
    dlg.connect_response(glib::clone!(#[strong] entry, move |dlg, response| {
        let Some(reply) = reply.take() else { return };
        match &entry {
            None => reply.send((response == APP_RESPONSE_YES).then_some(c"yes")),
            Some(e) => {
                let secret = (response == APP_RESPONSE_OK).then(|| crate::glib::cstring(e.text().as_bytes()));
                reply.send(secret.as_deref());
                e.set_text(""); // the secret is not kept
            }
        }
        dlg.destroy();
    }));
    dlg.present();
    if let Some(e) = &entry {
        e.grab_focus();
    }
}

#[cfg(have_libssh)]
unsafe extern "C" fn on_link_ask(ask: *mut SshLinkAsk, kind: c_int, prompt: *const c_char, data: *mut c_void) {
    show_prompt_dialog(data.cast(), kind == ASK_NOTICE, kind == ASK_CONFIRM, bytes(prompt), Reply::Link(ask));
}

/// This program's path for SSH_ASKPASS and the SSH channel relay, None
/// when unknown
fn program_path(argv0: Option<&[u8]>) -> Option<Vec<u8>> {
    #[cfg(windows)]
    let exe = std::env::current_exe().ok().map(|p| crate::glib::path_bytes(&p).into_owned());
    #[cfg(not(windows))]
    let exe = std::fs::read_link("/proc/self/exe").ok().map(|p| crate::glib::path_bytes(&p).into_owned());
    exe.or_else(|| {
        let argv0 = argv0?;
        let p = crate::glib::path_from_bytes(argv0);
        // g_path_is_absolute(): a root ("/", "\\", "C:\\")
        if p.has_root() {
            Some(argv0.to_vec())
        } else if argv0.contains(&(std::path::MAIN_SEPARATOR as u8)) {
            Some(crate::glib::canonicalize_filename(argv0, None))
        } else {
            glib::find_program_in_path(&p).map(|f| crate::glib::path_bytes(&f).into_owned())
        }
    })
}

/// Listen for ssh prompts (argv0: how this program was started) and remove
/// the sockets of crashed sessions. Once, at start-up.
pub fn remote_session_init(app: *mut AppData, argv0: Option<&[u8]>) {
    APP.set(app);
    let exe = program_path(argv0);
    let exe_c = exe.as_deref().map(crate::glib::cstring);
    // SAFETY: main thread; the application lives as long as the program; a
    // C string or NULL (copied)
    unsafe {
        ssh_session_cleanup_stale();
        ssh_session_on_master_missing(Some(on_master_missing), app.cast());
        #[cfg(have_libssh)]
        ssh_relay_set_program(exe_c.as_ref().map_or(null(), |c| c.as_ptr()));
    }
    // A prompt of ssh (in English, as ssh writes it): a dialog over the window
    let ask: AskFunc = std::rc::Rc::new(move |request, kind, prompt| {
        show_prompt_dialog(app, kind == ASK_NOTICE, kind == ASK_CONFIRM, prompt.to_bytes(), Reply::Askpass(request));
    });
    let served = match &exe_c {
        None => Err(None),
        Some(exe) => ssh_askpass_serve(exe, Some(ask)).map_err(Some),
    };
    if let Err(e) = served {
        // ssh can still use keys and the agent; a password just cannot be asked
        let why = e.map_or_else(|| "program path unknown".to_owned(), |e| e.message().to_owned());
        glib::g_debug!(None::<&str>, "ssh prompts not available: {}", why);
    }
}

/// Close every master connection; at exit
pub fn remote_session_shutdown() {
    vfs_shutdown(); // its SFTP sessions went through the masters
    // SAFETY: main thread
    unsafe { ssh_session_on_master_missing(None, null_mut()) };
    for (_, e) in MASTERS.take() {
        entry_free(e);
    }
    CONNECTING.take();
    #[cfg(have_libssh)]
    // SAFETY: main thread
    unsafe {
        ssh_relay_stop();
        ssh_relay_set_program(null());
    }
    ssh_askpass_stop();
}

// ---- Connecting ---------------------------------------------------------

fn wake_waiters(e: &mut MasterEntry) {
    for l in e.waiters.drain(..) {
        l.quit();
    }
}

fn entry_is_up(e: Option<&MasterEntry>) -> bool {
    let Some(e) = e else { return false };
    // SAFETY: the entry's link or master, NULL or live
    unsafe {
        #[cfg(have_libssh)]
        if use_libssh() {
            return ssh_link_is_up(e.link) != FALSE;
        }
        ssh_master_is_up(e.master) != FALSE
    }
}

fn entry_free(mut e: Box<MasterEntry>) {
    // SAFETY: the entry's master and link, ours, NULL or live
    unsafe {
        if !e.master.is_null() {
            ssh_master_stop(e.master); // no ready() after this
        }
        #[cfg(have_libssh)]
        if !e.link.is_null() {
            ssh_link_close(e.link); // leaves the registry at once; no ready() after this
            ssh_link_unref(e.link);
        }
    }
    wake_waiters(&mut e);
}

fn entry_finish_ready(e: &mut MasterEntry, ok: bool, text: &[u8]) {
    e.starting = false;
    if !ok {
        e.failed = true; // not opened again in the background: that would ask again and again
        e.error = Some(text.to_vec());
        let app = APP.get();
        if e.waiters.is_empty() && !app.is_null() {
            // opened in the background
            let error = e.error.as_deref().unwrap_or_default();
            let msg = crate::glib::printf_strs(&tr("Cannot open the SSH connection to %s: %s"), &[&e.label, error]);
            notice(app, Some(&msg));
        }
    }
    wake_waiters(e);
}

unsafe extern "C" fn on_master_ready(m: *mut SshMaster, ok: Gboolean, text: *const c_char, data: *mut c_void) {
    let e = &mut *(data as *mut MasterEntry);
    if ok == FALSE {
        e.master = null_mut();
        ssh_master_stop(m);
    }
    entry_finish_ready(e, ok != FALSE, bytes(text));
}

#[cfg(have_libssh)]
fn maybe_stop_relay() {
    if MASTERS.with_borrow(|m| m.values().any(|e| !e.link.is_null())) {
        return;
    }
    ssh_relay_stop();
}

#[cfg(have_libssh)]
unsafe extern "C" fn on_link_ready(link: *mut SshLink, ok: Gboolean, text: *const c_char, data: *mut c_void) {
    let e = &mut *(data as *mut MasterEntry);
    if ok == FALSE {
        e.link = null_mut();
        ssh_link_close(link);
        ssh_link_unref(link);
        maybe_stop_relay();
    }
    entry_finish_ready(e, ok != FALSE, bytes(text));
}

/// The name of a machine, else its host
fn machine_name(rm: &RemoteMachine) -> Vec<u8> {
    rm.name_bytes().filter(|n| !n.is_empty()).or_else(|| rm.host_bytes()).unwrap_or_default()
}

/// The master connection (or libssh link) of rm, being opened unless it is
/// open (or, when not explicit, unless its last opening failed); the entry
/// stays in MASTERS (boxed) until it is removed
fn open_master(rm: &RemoteMachine, explicit: bool) -> *mut MasterEntry {
    let id = rm.id_bytes().unwrap_or_default();
    let e = MASTERS.with_borrow_mut(|masters| {
        let e = masters.entry(id).or_insert_with(|| {
            Box::new(MasterEntry {
                label: Vec::new(),
                master: null_mut(),
                #[cfg(have_libssh)]
                link: null_mut(),
                starting: false,
                failed: false,
                error: None,
                waiters: Vec::new(),
            })
        });
        &mut **e as *mut MasterEntry
    });
    // SAFETY: the boxed entry, alive in MASTERS; MASTERS is not borrowed
    // while it is used
    let e = unsafe { &mut *e };
    e.label = machine_name(rm);
    if e.starting || entry_is_up(Some(e)) || (e.failed && !explicit) {
        return e;
    }
    e.failed = false;
    e.error = None;
    e.starting = true;
    let ep: *mut MasterEntry = e;
    // SAFETY: the machine's target borrows its strings for the calls; the
    // entry given to ready() stays until entry_free(), which stops it first
    unsafe {
        let t = remote_machine_target(rm);
        #[cfg(have_libssh)]
        if use_libssh() {
            if !e.link.is_null() {
                ssh_link_close(e.link); // it dropped
                ssh_link_unref(e.link);
            }
            let mut rerr: *mut gffi::GError = null_mut();
            if ssh_relay_serve((&mut rerr as *mut *mut gffi::GError).cast()) == FALSE {
                let rerr: Option<glib::Error> = glib::translate::from_glib_full(rerr);
                glib::g_debug!(None::<&str>, "ssh relay not available: {}", rerr.as_ref().map_or("", |e| e.message()));
            }
            e.link = ssh_link_connect((&t as *const SshTarget).cast(), Some(on_link_ask), APP.get().cast(),
                                      Some(on_link_ready), ep.cast());
            return e;
        }
        if !e.master.is_null() {
            ssh_master_stop(e.master); // it dropped
        }
        e.master = ssh_master_start(&t, Some(on_master_ready), ep.cast()); // ready() comes from the main loop
    }
    e
}

/// A background command (kernel, System Monitor) found no master: open it
/// once for the connected machine it is for
unsafe extern "C" fn on_master_missing(t: *const SshTarget, data: *mut c_void) {
    let app = data as *mut AppData;
    let t = &*t;
    for rm in remote_machines(app) {
        let Some(m) = machine_ref(rm) else { continue };
        if m.is_connected == FALSE
            || m.host_bytes().as_deref() != crate::glib::cstr(t.host)
            || m.port != t.port
            || m.user_bytes().unwrap_or_default() != bytes(t.user)
        {
            continue;
        }
        open_master(m, false);
        return;
    }
}

/// Open the master connection of rm in the background unless it is open
pub fn remote_session_open_master(rm: &RemoteMachine) {
    // Without multiplexing or libssh there is no shared connection: the
    // files' session opens again by itself (vfs.rs)
    if rm.id_bytes().is_some() && ssh_session_shares_connection() {
        open_master(rm, true);
    }
}

/// vfs_mount() of local at root of the machine
fn mount(rm: &RemoteMachine, local: &[u8], root: Option<&[u8]>) {
    let (local, root) = (crate::glib::cstring(local), root.map(crate::glib::cstring));
    // SAFETY: the machine's target borrows its strings for the call; C
    // strings (copied)
    unsafe {
        let t = remote_machine_target(rm);
        vfs_mount(local.as_ptr(), &t, root.as_ref().map_or(null(), |r| r.as_ptr()));
    }
}

/// The connection error of a stat of path (worker thread); None when the
/// server answered, even about a missing folder: it is connected
fn probe(path: &[u8]) -> Option<Vec<u8>> {
    let path = crate::glib::cstring(path);
    // SAFETY: a C string, an entry and an error location of ours (the
    // entry's strings and the error freed)
    unsafe {
        let mut e: VfsEntry = std::mem::zeroed();
        let mut err: *mut c_void = null_mut();
        if vfs_stat(path.as_ptr(), &mut e, null_mut(), &mut err) != FALSE {
            gffi::g_free(e.name.cast());
            return None;
        }
        let connection = vfs_error_is_connection(err) != FALSE;
        let err: Option<glib::Error> = glib::translate::from_glib_full(err.cast::<gffi::GError>());
        connection.then(|| err.map(|e| e.message().as_bytes().to_vec()).unwrap_or_default())
    }
}

/// The files of rm at mount_dir over a session of their own (without
/// multiplexing: the session logs in on a worker, the password dialog shown
/// by the main loop, which runs meanwhile); Ok when it opened, else the
/// error text
fn connect_files(rm: &RemoteMachine, mount_dir: &[u8]) -> Result<(), Vec<u8>> {
    mount(rm, mount_dir, rm.remote_path_bytes().as_deref());
    let main_loop = glib::MainLoop::new(None, false);
    let result = std::rc::Rc::new(RefCell::new(None));
    let path = mount_dir.to_vec();
    let worker = gtk4::gio::spawn_blocking(move || probe(&path));
    glib::MainContext::default().spawn_local(glib::clone!(#[strong] main_loop, #[strong] result, async move {
        *result.borrow_mut() = Some(worker.await.unwrap_or(None));
        main_loop.quit();
    }));
    while result.borrow().is_none() {
        main_loop.run(); // the vfs call is bounded
    }
    let error = result.take().flatten();
    match error {
        None => Ok(()),
        Some(error) => {
            vfs_unmount(mount_dir);
            Err(error)
        }
    }
}

/// Open the master connection of rm (asking for a password if needed);
/// without multiplexing, the SFTP session of its files at mount_dir
/// instead. Ok when connected; else the error text, or None when rm is
/// already being connected.
pub fn remote_session_connect(app: *mut AppData, rm: &RemoteMachine, mount_dir: &[u8]) -> Result<(), Option<Vec<u8>>> {
    let Some(id) = rm.id_bytes() else { return Err(None) }; // rm may be edited while waiting
    if !CONNECTING.with_borrow_mut(|c| c.insert(id.clone())) {
        return Err(None); // Enter pressed again meanwhile
    }
    notice(app, Some(&crate::glib::printf_s(&tr("Connecting to %s…"), &machine_name(rm))));

    let mut result;
    if ssh_session_shares_connection() {
        let e = open_master(rm, true);
        // SAFETY: the boxed entry, alive in MASTERS until removed
        if unsafe { (*e).starting } {
            let l = glib::MainLoop::new(None, false);
            // SAFETY: as above
            unsafe { (*e).waiters.push(l.clone()) };
            l.run();
        }
        // gone if the application quit
        // SAFETY: the boxed entry of id, alive in MASTERS, read at once
        let e = master_of(&id).map(|e| unsafe { &*e });
        result = if entry_is_up(e) {
            Ok(())
        } else {
            Err(Some(e.and_then(|e| e.error.clone()).unwrap_or_default()))
        };
    } else {
        // No master to share (Windows): a check of its own would ask for
        // the password once more, and the main thread must never wait for
        // a login (vfs.rs), so the files' session is the connection
        result = connect_files(rm, mount_dir).map_err(Some);
    }
    if result.is_ok() && find_machine(app, &id).is_null() {
        result = Err(None); // deleted while waiting
    }
    notice(app, None);
    CONNECTING.with_borrow_mut(|c| c.remove(&id));
    result
}

/// The mounts of rm: (local folder, remote root), its own first, then its
/// disks'
fn mounts(rm: &RemoteMachine) -> Vec<(Vec<u8>, Option<Vec<u8>>)> {
    let mut out = Vec::new();
    let (mut local, mut root): (*const c_char, *const c_char) = (null(), null());
    let mut i = 0;
    // SAFETY: a live machine; the strings are its own, copied at once
    unsafe {
        while remote_machine_mount_nth(rm, i, &mut local, &mut root) != FALSE {
            out.push((bytes(local).to_vec(), crate::glib::cstr(root).map(<[u8]>::to_vec)));
            i += 1;
        }
    }
    out
}

/// Close the SFTP session and the master connection of rm
pub fn remote_session_close(rm: &RemoteMachine) {
    for (local, _) in mounts(rm) {
        vfs_unmount(&local);
    }
    if let Some(id) = rm.id_bytes() {
        let e = MASTERS.with_borrow_mut(|m| m.remove(&id));
        if let Some(e) = e {
            entry_free(e);
        }
    }
    #[cfg(have_libssh)]
    maybe_stop_relay();
}

/// Read the files of rm, seen at rm->mount_point (and its disks at their
/// mounts), over SFTP through its master connection
pub fn remote_session_files_open(rm: &RemoteMachine) {
    if rm.mount_point.is_null() || rm.host.is_null() {
        return;
    }
    for (local, root) in mounts(rm) {
        mount(rm, &local, root.as_deref());
    }
}
