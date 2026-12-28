//! The connection to remote machines (explorer/remote_session.rs): one
//! master SSH connection per machine (ssh_session) for its files over SFTP
//! (vfs) and its remote commands; the password and passphrase prompts of
//! ssh shown as dialogs (ssh_askpass).

use crate::core::app_types::App;
use crate::core::ssh_askpass::{ssh_askpass_reply, ssh_askpass_serve, ssh_askpass_stop, AskFunc, Request};
#[cfg(have_libssh)]
use crate::core::ssh_link::{ssh_link_enabled, SshLink, SshLinkAsk};
#[cfg(have_libssh)]
use crate::core::ssh_relay::{ssh_relay_serve, ssh_relay_set_program, ssh_relay_stop};
use crate::core::ssh_session::{
    ssh_session_cleanup_stale, ssh_session_on_master_missing, ssh_session_shares_connection, SshMaster, SshTarget,
};
use crate::core::ssh_target::AskKind;
use crate::core::vfs::{vfs_error_is_connection, vfs_mount, vfs_shutdown, vfs_stat, vfs_unmount};
use crate::explorer::remote_store::RemoteMachine;
use crate::gettext::tr;
use crate::widgets::dialog::AppDialog;
use gtk4::glib;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use gtk4::ResponseType;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::CStr;
use std::rc::Rc;

/// The master connection of a machine
/// (its machine id is its key in Session.masters)
#[derive(Default)]
struct MasterEntry {
    /// the machine's name, for the messages
    label: RefCell<Vec<u8>>,
    master: RefCell<Option<SshMaster>>,
    #[cfg(have_libssh)]
    link: RefCell<Option<SshLink>>,
    starting: Cell<bool>,
    /// refused or failed: opened again only by the next connect
    failed: Cell<bool>,
    /// why it failed
    error: RefCell<Option<Vec<u8>>>,
    /// main loops of remote_session_connect() calls waiting for it
    waiters: RefCell<Vec<glib::MainLoop>>,
}

#[cfg(have_libssh)]
impl MasterEntry {
    /// Close its link: it leaves the registry at once; no ready() after this
    fn close_link(&self) {
        let link = self.link.take();
        if let Some(link) = link {
            link.close();
        }
    }
}

// No borrow of MASTERS or CONNECTING is held across a call out of this
// module: the callbacks of ssh and of the main loop come back here
thread_local! {
    static APP: Cell<Option<App>> = const { Cell::new(None) };
    /// machine id -> MasterEntry
    static MASTERS: RefCell<HashMap<Vec<u8>, Rc<MasterEntry>>> = RefCell::new(HashMap::new());
    /// ids of the machines being connected
    static CONNECTING: RefCell<HashSet<Vec<u8>>> = RefCell::new(HashSet::new());
}

/// The entry of a machine, borrowed until it is removed
fn master_of(id: &[u8]) -> Option<Rc<MasterEntry>> {
    MASTERS.with_borrow(|m| m.get(id).cloned())
}

#[cfg(have_libssh)]
fn use_libssh() -> bool {
    ssh_link_enabled()
}

// ---- ssh prompts --------------------------------------------------------

/// Where the answer of a prompt goes (once): ssh_askpass or a libssh link
enum Reply {
    Askpass(Option<Box<Request>>),
    #[cfg(have_libssh)]
    Link(Option<SshLinkAsk>),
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
            Reply::Link(ask) => {
                if let Some(ask) = ask {
                    ask.reply(answer.map(CStr::to_bytes));
                }
            }
        }
    }
}

/// The main window of the application
fn app_window(app: App) -> Option<gtk4::Window> {
    // SAFETY: NULL or the window of the application
    let w: Option<gtk4::Widget> = unsafe { from_glib_none(app.frame.window.ptr().cast::<gtk4::ffi::GtkWidget>()) };
    w.and_then(|w| w.downcast().ok())
}

fn notice(app: App, msg: Option<&[u8]>) {
    crate::core::app_events::notice(app, msg, false);
}

/// Shared prompt dialog for ssh_askpass (ask) and ssh_link (on_link_ask)
fn show_prompt_dialog(app: App, notice_only: bool, confirm: bool, prompt: &[u8], reply: Reply) {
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
        let d = AppDialog::new(Some(&tr("SSH Confirmation")), Some(&window));
        d.add_button(&tr("_No"), ResponseType::No);
        d.add_button(&tr("_Yes"), ResponseType::Yes);
        d
    } else {
        let d = AppDialog::new(Some(&tr("SSH Authentication")), Some(&window));
        d.add_button(&tr("_Cancel"), ResponseType::Cancel);
        d.add_button(&tr("_OK"), ResponseType::Ok);
        d
    };
    // Enter never accepts the key of an unknown machine
    dlg.set_default_response(if confirm { ResponseType::No } else { ResponseType::Ok });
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
    dlg.connect_response(glib::clone!(
        #[strong]
        entry,
        move |dlg, response| {
            let Some(reply) = reply.take() else { return };
            match &entry {
                None => reply.send((response == ResponseType::Yes).then_some(c"yes")),
                Some(e) => {
                    let secret = (response == ResponseType::Ok).then(|| crate::glib::cstring(e.text().as_bytes()));
                    reply.send(secret.as_deref());
                    e.set_text(""); // the secret is not kept
                }
            }
            dlg.destroy();
        }
    ));
    dlg.present();
    if let Some(e) = &entry {
        e.grab_focus();
    }
}

/// A question (or notice) of a link, on the main thread
#[cfg(have_libssh)]
fn on_link_ask(kind: AskKind, prompt: &str, ask: Option<SshLinkAsk>) {
    // without a window, the question is dropped: refused
    if let Some(app) = APP.get() {
        show_prompt_dialog(app, kind == AskKind::Notice, kind == AskKind::Confirm, prompt.as_bytes(), Reply::Link(ask));
    }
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
pub fn remote_session_init(app: App, argv0: Option<&[u8]>) {
    APP.set(Some(app));
    let exe = program_path(argv0);
    let exe_c = exe.as_deref().map(crate::glib::cstring);
    ssh_session_cleanup_stale();
    ssh_session_on_master_missing(Some(on_master_missing));
    #[cfg(have_libssh)]
    ssh_relay_set_program(exe.as_deref());
    // A prompt of ssh (in English, as ssh writes it): a dialog over the window
    let ask: AskFunc = std::rc::Rc::new(move |request, kind, prompt| {
        show_prompt_dialog(
            app,
            kind == AskKind::Notice,
            kind == AskKind::Confirm,
            prompt.to_bytes(),
            Reply::Askpass(request),
        );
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
    ssh_session_on_master_missing(None);
    for (_, e) in MASTERS.take() {
        e.free();
    }
    CONNECTING.take();
    #[cfg(have_libssh)]
    {
        ssh_relay_stop();
        ssh_relay_set_program(None);
    }
    ssh_askpass_stop();
}

// ---- Connecting ---------------------------------------------------------

impl MasterEntry {
    fn wake_waiters(&self) {
        for l in self.waiters.take() {
            l.quit();
        }
    }

    fn is_up(&self) -> bool {
        #[cfg(have_libssh)]
        if use_libssh() {
            return self.link.borrow().as_ref().is_some_and(SshLink::is_up);
        }
        self.master.borrow().as_ref().is_some_and(SshMaster::is_up)
    }

    fn free(&self) {
        self.master.take(); // no ready() after this
        #[cfg(have_libssh)]
        self.close_link();
        self.wake_waiters();
    }

    fn finish_ready(&self, ok: bool, text: &[u8]) {
        self.starting.set(false);
        if !ok {
            self.failed.set(true); // not opened again in the background: that would ask again and again
            self.error.replace(Some(text.to_vec()));
            let waited = !self.waiters.borrow().is_empty();
            if let Some(app) = APP.get().filter(|_| !waited) {
                // opened in the background
                let msg = crate::glib::printf_strs(
                    &tr("Cannot open the SSH connection to %s: %s"),
                    &[&self.label.borrow().clone(), text],
                );
                notice(app, Some(&msg));
            }
        }
        self.wake_waiters();
    }

    fn on_ready(&self, ok: bool, text: &[u8]) {
        if !ok {
            self.master.take();
        }
        self.finish_ready(ok, text);
    }
}

#[cfg(have_libssh)]
fn maybe_stop_relay() {
    if MASTERS.with_borrow(|m| m.values().any(|e| e.link.borrow().is_some())) {
        return;
    }
    ssh_relay_stop();
}

/// The link of a machine is up, or failed; never told once it was closed
#[cfg(have_libssh)]
fn on_link_ready(id: &[u8], outcome: Result<(), String>) {
    let Some(e) = master_of(id) else { return };
    if outcome.is_err() {
        e.close_link();
        maybe_stop_relay();
    }
    e.finish_ready(outcome.is_ok(), outcome.err().unwrap_or_default().as_bytes());
}

impl RemoteMachine {
    /// The name of a machine, else its host
    fn machine_name(&self) -> Vec<u8> {
        self.label().unwrap_or_default()
    }

    /// The master connection (or libssh link) of rm, being opened unless it is
    /// open (or, when not explicit, unless its last opening failed); the entry
    /// stays in MASTERS (boxed) until it is removed
    fn open_master(&self, explicit: bool) -> Rc<MasterEntry> {
        let id = self.id_bytes().unwrap_or_default();
        let e = MASTERS.with_borrow_mut(|masters| Rc::clone(masters.entry(id.clone()).or_default()));
        e.label.replace(self.machine_name());
        if e.starting.get() || e.is_up() || (e.failed.get() && !explicit) {
            return e;
        }
        e.failed.set(false);
        e.error.replace(None);
        e.starting.set(true);
        let t = self.target();
        #[cfg(have_libssh)]
        if use_libssh() {
            e.close_link(); // it dropped
            if let Err(err) = ssh_relay_serve() {
                glib::g_debug!(None::<&str>, "ssh relay not available: {}", err.message());
            }
            let link = SshLink::connect(&t, Some(std::sync::Arc::new(on_link_ask)), move |outcome| {
                on_link_ready(&id, outcome)
            });
            e.link.replace(link); // on_link_ready() comes from the main loop
            return e;
        }
        e.master.take(); // it dropped
        let weak = Rc::downgrade(&e);
        let master = SshMaster::start(&t, move |ok, text| {
            if let Some(e) = weak.upgrade() {
                e.on_ready(ok, text);
            }
        });
        e.master.replace(Some(master)); // ready() comes from the main loop
        e
    }
}

/// A background command (kernel, System Monitor) found no master: open it
/// once for the connected machine it is for
fn on_master_missing(t: &SshTarget) {
    let Some(app) = APP.get() else { return };
    for rm in app.explorer.remote_machines() {
        let m = rm.borrow().clone();
        let mt = m.target();
        if !m.is_connected || mt.host() != t.host() || mt.port() != t.port() || mt.user() != t.user() {
            continue;
        }
        m.open_master(false);
        return;
    }
}

impl RemoteMachine {
    /// Open the master connection of rm in the background unless it is open
    pub fn open_session(&self) {
        // Without multiplexing or libssh there is no shared connection: the
        // files' session opens again by itself (vfs.rs)
        if self.id_bytes().is_some() && ssh_session_shares_connection() {
            self.open_master(true);
        }
    }

    /// vfs_mount() of local at root of the machine
    fn mount(&self, local: &[u8], root: Option<&[u8]>) {
        vfs_mount(local, &self.target(), root);
    }
}

/// The connection error of a stat of path (worker thread); None when the
/// server answered, even about a missing folder: it is connected
fn probe(path: &[u8]) -> Option<Vec<u8>> {
    let error = vfs_stat(path, None).err().filter(vfs_error_is_connection)?;
    Some(error.message().as_bytes().to_vec())
}

impl RemoteMachine {
    /// The files of rm at mount_dir over a session of their own (without
    /// multiplexing: the session logs in on a worker, the password dialog shown
    /// by the main loop, which runs meanwhile); Ok when it opened, else the
    /// error text
    fn connect_files(&self, mount_dir: &[u8]) -> Result<(), Vec<u8>> {
        self.mount(mount_dir, self.remote_path_bytes().as_deref());
        let main_loop = glib::MainLoop::new(None, false);
        let result = std::rc::Rc::new(RefCell::new(None));
        let path = mount_dir.to_vec();
        let worker = gtk4::gio::spawn_blocking(move || probe(&path));
        glib::MainContext::default().spawn_local(glib::clone!(
            #[strong]
            main_loop,
            #[strong]
            result,
            async move {
                *result.borrow_mut() = Some(worker.await.unwrap_or(None));
                main_loop.quit();
            }
        ));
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
}

/// Open the master connection of rm (asking for a password if needed);
/// without multiplexing, the SFTP session of its files at mount_dir
/// instead. Ok when connected; else the error text, or None when rm is
/// already being connected.
pub fn remote_session_connect(app: App, rm: &RemoteMachine, mount_dir: &[u8]) -> Result<(), Option<Vec<u8>>> {
    let Some(id) = rm.id_bytes() else { return Err(None) }; // rm may be edited while waiting
    if !CONNECTING.with_borrow_mut(|c| c.insert(id.clone())) {
        return Err(None); // Enter pressed again meanwhile
    }
    notice(app, Some(&crate::glib::printf_s(&tr("Connecting to %s…"), &rm.machine_name())));

    let mut result;
    if ssh_session_shares_connection() {
        let e = rm.open_master(true);
        if e.starting.get() {
            let l = glib::MainLoop::new(None, false);
            e.waiters.borrow_mut().push(l.clone());
            l.run();
        }
        // gone if the application quit
        let e = master_of(&id);
        result = if e.as_ref().is_some_and(|e| e.is_up()) {
            Ok(())
        } else {
            Err(Some(e.and_then(|e| e.error.borrow().clone()).unwrap_or_default()))
        };
    } else {
        // No master to share (Windows): a check of its own would ask for
        // the password once more, and the main thread must never wait for
        // a login (vfs.rs), so the files' session is the connection
        result = rm.connect_files(mount_dir).map_err(Some);
    }
    if result.is_ok() && app.explorer.find_machine(&id).is_none() {
        result = Err(None); // deleted while waiting
    }
    notice(app, None);
    CONNECTING.with_borrow_mut(|c| c.remove(&id));
    result
}

impl RemoteMachine {
    /// Close the SFTP session and the master connection of rm
    pub fn close_session(&self) {
        for (local, _) in self.mounts() {
            vfs_unmount(&local);
        }
        if let Some(id) = self.id_bytes() {
            let e = MASTERS.with_borrow_mut(|m| m.remove(&id));
            if let Some(e) = e {
                e.free();
            }
        }
        #[cfg(have_libssh)]
        maybe_stop_relay();
    }

    /// Read the files of rm, seen at rm->mount_point (and its disks at their
    /// mounts), over SFTP through its master connection
    pub fn open_files(&self) {
        if self.mount_point_bytes().is_none() || self.host_bytes().is_none() {
            return;
        }
        for (local, root) in self.mounts() {
            self.mount(&local, root.as_deref());
        }
    }
}
