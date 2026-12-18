//! The connection to remote machines (explorer/remote_session.rs): one
//! master SSH connection per machine (ssh_session) for its files over SFTP
//! (vfs) and its remote commands; the password and passphrase prompts of
//! ssh shown as dialogs (ssh_askpass).

use crate::core::app_events::app_notice;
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
use crate::explorer::remote_store::{remote_find_by_id, remote_machine_list, remote_machine_mount_nth, remote_machine_target,
                                    RemoteMachine};
use crate::gettext::{tr, tr_static};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area, app_dialog_new_empty,
                             app_dialog_present, app_dialog_set_default_response, app_dialog_set_width};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::{null, null_mut};

use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_NO, APP_RESPONSE_OK, APP_RESPONSE_YES};
/// SSH_ASKPASS_SECRET / CONFIRM / NOTICE and SSH_LINK_ASK_* (same order)
const ASK_CONFIRM: c_int = 1;
const ASK_NOTICE: c_int = 2;

/// The master connection of a machine
/// (its machine id is its key in Session.masters)
struct MasterEntry {
    /// the machine's name, for the messages
    label: CString,
    master: *mut SshMaster,
    #[cfg(have_libssh)]
    link: *mut SshLink,
    starting: bool,
    /// refused or failed: opened again only by the next connect
    failed: bool,
    /// why it failed
    error: Option<CString>,
    /// GMainLoop* of remote_session_connect() calls waiting for it
    waiters: Vec<*mut gffi::GMainLoop>,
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

type PromptReplyFunc = unsafe fn(*mut c_void, *const c_char);

struct Prompt {
    request: *mut c_void,
    reply: PromptReplyFunc,
    confirm: bool,
    /// the secret typed, NULL for a question
    entry: *mut gtk::GtkWidget,
}

unsafe extern "C" fn on_prompt_response(dlg: *mut c_void, response: c_int, data: *mut c_void) {
    let p = Box::from_raw(data as *mut Prompt);
    if p.confirm {
        (p.reply)(p.request, if response == APP_RESPONSE_YES { c"yes".as_ptr() } else { null() });
    } else {
        let secret = if response == APP_RESPONSE_OK { gtk::gtk_editable_get_text(p.entry.cast()) } else { null() };
        (p.reply)(p.request, secret);
        gtk::gtk_editable_set_text(p.entry.cast(), c"".as_ptr()); // the secret is not kept
    }
    app_dialog_destroy(dlg);
}

/// Shared prompt dialog body for ssh_askpass (on_ask) and ssh_link (on_link_ask)
unsafe fn show_prompt_dialog(app: *mut AppData, notice: bool, confirm: bool, prompt: *const c_char, request: *mut c_void,
                             reply: PromptReplyFunc) {
    let text = gffi::g_utf8_make_valid(if prompt.is_null() { c"".as_ptr() } else { prompt }, -1);
    gffi::g_strchomp(gffi::g_strchug(text));
    if notice {
        app_notice(app, text, FALSE);
        gffi::g_free(text.cast());
        return;
    }
    if app.is_null() || (*app).window.is_null() {
        reply(request, null());
        gffi::g_free(text.cast());
        return;
    }
    let dlg = if confirm {
        let d = app_dialog_new_empty(tr_static("SSH Confirmation"), (*app).window);
        app_dialog_add_button(d.cast(), tr_static("_No"), APP_RESPONSE_NO);
        app_dialog_add_button(d.cast(), tr_static("_Yes"), APP_RESPONSE_YES);
        d
    } else {
        let d = app_dialog_new_empty(tr_static("SSH Authentication"), (*app).window);
        app_dialog_add_button(d.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
        app_dialog_add_button(d.cast(), tr_static("_OK"), APP_RESPONSE_OK);
        d
    };
    app_dialog_set_default_response(dlg.cast(), if confirm { APP_RESPONSE_YES } else { APP_RESPONSE_OK });
    app_dialog_set_width(dlg.cast(), 440);
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 8);
    gtk::gtk_widget_set_margin_top(bx, 14);
    gtk::gtk_widget_set_margin_bottom(bx, 14);
    gtk::gtk_widget_set_margin_start(bx, 16);
    gtk::gtk_widget_set_margin_end(bx, 16);
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), bx);
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_wrap(label.cast(), TRUE);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_label_set_selectable(label.cast(), TRUE); // a host key fingerprint can be copied
    gtk::gtk_box_append(bx.cast(), label);

    let mut p = Box::new(Prompt { request, reply, confirm, entry: null_mut() });
    if !confirm {
        p.entry = gtk::gtk_password_entry_new();
        gtk::gtk_password_entry_set_show_peek_icon(p.entry.cast(), TRUE);
        gobject::g_object_set(p.entry.cast(), c"activates-default".as_ptr(), TRUE, null::<c_char>());
        gtk::gtk_box_append(bx.cast(), p.entry);
    }
    let entry = p.entry;
    let handler = std::mem::transmute::<unsafe extern "C" fn(*mut c_void, c_int, *mut c_void), unsafe extern "C" fn()>(
        on_prompt_response,
    );
    gobject::g_signal_connect_data(dlg.cast(), c"response".as_ptr(), Some(handler), Box::into_raw(p).cast(), None, 0);
    app_dialog_present(dlg.cast());
    if !entry.is_null() {
        gtk::gtk_widget_grab_focus(entry);
    }
    gffi::g_free(text.cast());
}

/// `request` a Request of on_ask() (Box::into_raw()), answered once
unsafe fn reply_askpass(request: *mut c_void, answer: *const c_char) {
    if !request.is_null() {
        ssh_askpass_reply(Box::from_raw(request.cast::<Request>()), (!answer.is_null()).then(|| CStr::from_ptr(answer)));
    }
}


#[cfg(have_libssh)]
unsafe fn reply_link(request: *mut c_void, answer: *const c_char) {
    ssh_link_reply(request.cast(), answer);
}

#[cfg(have_libssh)]
unsafe extern "C" fn on_link_ask(ask: *mut SshLinkAsk, kind: c_int, prompt: *const c_char, data: *mut c_void) {
    show_prompt_dialog(data.cast(), kind == ASK_NOTICE, kind == ASK_CONFIRM, prompt, ask.cast(), reply_link);
}

/// This program's path for SSH_ASKPASS and the SSH channel relay, NULL when
/// unknown. Caller frees.
unsafe fn program_path(argv0: *const c_char) -> *mut c_char {
    #[cfg(windows)]
    let mut exe: *mut c_char = std::env::current_exe()
        .ok()
        .and_then(|p| CString::new(p.to_string_lossy().into_owned()).ok())
        .map_or(null_mut(), |c| gffi::g_strdup(c.as_ptr()));
    #[cfg(not(windows))]
    let mut exe: *mut c_char = gffi::g_file_read_link(c"/proc/self/exe".as_ptr(), null_mut());
    if exe.is_null() && !argv0.is_null() {
        exe = if gffi::g_path_is_absolute(argv0) != FALSE {
            gffi::g_strdup(argv0)
        } else if bytes(argv0).contains(&(std::path::MAIN_SEPARATOR as u8)) {
            gffi::g_canonicalize_filename(argv0, null())
        } else {
            gffi::g_find_program_in_path(argv0)
        };
    }
    exe
}

/// Listen for ssh prompts (argv0: how this program was started) and remove
/// the sockets of crashed sessions. Once, at start-up.
///
/// # Safety
/// `app` the application, `argv0` NULL or a C string.
pub unsafe extern "C" fn remote_session_init(app: *mut AppData, argv0: *const c_char) {
    APP.set(app);
    ssh_session_cleanup_stale();
    ssh_session_on_master_missing(Some(on_master_missing), app.cast());
    let exe = program_path(argv0);
    #[cfg(have_libssh)]
    ssh_relay_set_program(exe);
    // A prompt of ssh (in English, as ssh writes it): a dialog over the window
    let ask: AskFunc = std::rc::Rc::new(move |request, kind, prompt| {
        let request = request.map_or(null_mut(), Box::into_raw);
        // SAFETY: the application lives as long as the prompts; the request
        // goes back to reply_askpass()
        unsafe { show_prompt_dialog(app, kind == ASK_NOTICE, kind == ASK_CONFIRM, prompt.as_ptr(), request.cast(), reply_askpass) }
    });
    let served = if exe.is_null() { Err(None) } else { ssh_askpass_serve(CStr::from_ptr(exe), Some(ask)).map_err(Some) };
    if let Err(e) = served {
        // ssh can still use keys and the agent; a password just cannot be asked
        let why = e.map_or_else(|| c"program path unknown".to_owned(), |e| crate::glib::cstring(e.message().as_bytes()));
        gffi::g_log(null(), gffi::G_LOG_LEVEL_DEBUG, c"ssh prompts not available: %s".as_ptr(), why.as_ptr());
    }
    gffi::g_free(exe.cast());
}

/// Close every master connection; at exit
pub extern "C" fn remote_session_shutdown() {
    // SAFETY: main thread
    unsafe {
        vfs_shutdown(); // its SFTP sessions went through the masters
        ssh_session_on_master_missing(None, null_mut());
        for (_, e) in MASTERS.take() {
            entry_free(e);
        }
        CONNECTING.take();
        #[cfg(have_libssh)]
        {
            ssh_relay_stop();
            ssh_relay_set_program(null());
        }
        ssh_askpass_stop();
    }
}

// ---- Connecting ---------------------------------------------------------

unsafe fn wake_waiters(e: &mut MasterEntry) {
    for &l in &e.waiters {
        gffi::g_main_loop_quit(l);
    }
    e.waiters.clear();
}

unsafe fn entry_is_up(e: Option<&MasterEntry>) -> bool {
    let Some(e) = e else { return false };
    #[cfg(have_libssh)]
    if use_libssh() {
        return ssh_link_is_up(e.link) != FALSE;
    }
    ssh_master_is_up(e.master) != FALSE
}

unsafe fn entry_free(mut e: Box<MasterEntry>) {
    if !e.master.is_null() {
        ssh_master_stop(e.master); // no ready() after this
    }
    #[cfg(have_libssh)]
    if !e.link.is_null() {
        ssh_link_close(e.link); // leaves the registry at once; no ready() after this
        ssh_link_unref(e.link);
    }
    wake_waiters(&mut e);
}

unsafe fn entry_finish_ready(e: &mut MasterEntry, ok: bool, text: *const c_char) {
    e.starting = false;
    if !ok {
        e.failed = true; // not opened again in the background: that would ask again and again
        e.error = Some(CStr::from_ptr(if text.is_null() { c"".as_ptr() } else { text }).to_owned());
        let app = APP.get();
        if e.waiters.is_empty() && !app.is_null() {
            // opened in the background
            let error = e.error.as_deref().unwrap_or_default();
            let msg = gffi::g_strdup_printf(tr("Cannot open the SSH connection to %s: %s").as_ptr(), e.label.as_ptr(),
                                            error.as_ptr());
            app_notice(app, msg, FALSE);
            gffi::g_free(msg.cast());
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
    entry_finish_ready(e, ok != FALSE, text);
}

#[cfg(have_libssh)]
unsafe fn maybe_stop_relay() {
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
    entry_finish_ready(e, ok != FALSE, text);
}

unsafe fn machine_name(rm: *const RemoteMachine) -> *const c_char {
    if !(*rm).name.is_null() && *(*rm).name != 0 {
        (*rm).name
    } else {
        (*rm).host
    }
}

/// The master connection (or libssh link) of rm, being opened unless it is
/// open (or, when not explicit, unless its last opening failed)
unsafe fn open_master(rm: *mut RemoteMachine, explicit: bool) -> *mut MasterEntry {
    let e = MASTERS.with_borrow_mut(|masters| {
        let e = masters.entry(bytes((*rm).id).to_vec()).or_insert_with(|| {
            Box::new(MasterEntry {
                label: CString::default(),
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
    let e = &mut *e;
    let name = machine_name(rm);
    e.label = CStr::from_ptr(if name.is_null() { c"".as_ptr() } else { name }).to_owned();
    if e.starting || entry_is_up(Some(e)) || (e.failed && !explicit) {
        return e;
    }
    e.failed = false;
    e.error = None;
    e.starting = true;
    let t = remote_machine_target(rm);
    #[cfg(have_libssh)]
    if use_libssh() {
        if !e.link.is_null() {
            ssh_link_close(e.link); // it dropped
            ssh_link_unref(e.link);
        }
        let mut rerr: *mut gffi::GError = null_mut();
        if ssh_relay_serve((&mut rerr as *mut *mut gffi::GError).cast()) == FALSE {
            let why = if rerr.is_null() { c"".as_ptr() } else { (*rerr).message as *const c_char };
            gffi::g_log(null(), gffi::G_LOG_LEVEL_DEBUG, c"ssh relay not available: %s".as_ptr(), why);
            if !rerr.is_null() {
                gffi::g_error_free(rerr);
            }
        }
        let ep: *mut MasterEntry = e;
        e.link = ssh_link_connect((&t as *const SshTarget).cast(), Some(on_link_ask), APP.get().cast(), Some(on_link_ready), ep.cast());
        return e;
    }
    if !e.master.is_null() {
        ssh_master_stop(e.master); // it dropped
    }
    let ep: *mut MasterEntry = e;
    e.master = ssh_master_start(&t, Some(on_master_ready), ep.cast()); // ready() comes from the main loop
    e
}

/// A background command (kernel, System Monitor) found no master: open it
/// once for the connected machine it is for
unsafe extern "C" fn on_master_missing(t: *const SshTarget, data: *mut c_void) {
    let app = data as *mut AppData;
    let mut l = remote_machine_list(app);
    while !l.is_null() {
        let rm = (*l).data as *mut RemoteMachine;
        l = (*l).next;
        let mt = remote_machine_target(rm);
        if (*rm).is_connected == FALSE
            || gffi::g_strcmp0(mt.host, (*t).host) != 0
            || mt.port != (*t).port
            || bytes(mt.user) != bytes((*t).user)
        {
            continue;
        }
        open_master(rm, false);
        return;
    }
}

/// Open the master connection of rm in the background unless it is open
///
/// # Safety
/// `rm` NULL or a machine.
pub unsafe extern "C" fn remote_session_open_master(rm: *mut RemoteMachine) {
    // Without multiplexing or libssh there is no shared connection: the
    // files' session opens again by itself (vfs.rs)
    if !rm.is_null() && !(*rm).id.is_null() && ssh_session_shares_connection() != FALSE {
        open_master(rm, true);
    }
}

/// Without multiplexing: the SFTP session opened by a worker (it logs in,
/// the password dialog shown by the main loop, which runs meanwhile)
struct Probe {
    path: CString,
    /// None: connected
    error: Option<CString>,
    done: bool,
    loop_: *mut gffi::GMainLoop,
}

unsafe extern "C" fn probe_thread(_task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                  _cancel: *mut gio::GCancellable) {
    let p = &mut *(data as *mut Probe);
    let mut e: VfsEntry = std::mem::zeroed();
    let mut err: *mut c_void = null_mut();
    if vfs_stat(p.path.as_ptr(), &mut e, null_mut(), &mut err) == FALSE {
        // The server's answer about the folder (missing...) still says it is connected
        if vfs_error_is_connection(err) != FALSE {
            p.error = Some(CStr::from_ptr((*(err as *mut gffi::GError)).message).to_owned());
        }
        gffi::g_error_free(err.cast());
    }
}

unsafe extern "C" fn on_probe_done(_source: *mut gobject::GObject, _res: *mut gio::GAsyncResult, data: *mut c_void) {
    let p = &mut *(data as *mut Probe);
    p.done = true;
    gffi::g_main_loop_quit(p.loop_);
}

/// The files of rm at mount_dir over a session of their own; Ok when it
/// opened, else the error text
unsafe fn connect_files(rm: *mut RemoteMachine, mount_dir: *const c_char) -> Result<(), CString> {
    let t = remote_machine_target(rm);
    vfs_mount(mount_dir, (&t as *const SshTarget).cast(), (*rm).remote_path);
    let mut p = Probe {
        path: CStr::from_ptr(mount_dir).to_owned(),
        error: None,
        done: false,
        loop_: gffi::g_main_loop_new(null_mut(), FALSE),
    };
    let pp: *mut Probe = &mut p;
    let task = gio::g_task_new(null_mut(), null_mut(), Some(on_probe_done), pp.cast());
    gio::g_task_set_task_data(task, pp.cast(), None);
    gio::g_task_run_in_thread(task, Some(probe_thread));
    gobject::g_object_unref(task.cast());
    while !(*pp).done {
        gffi::g_main_loop_run((*pp).loop_); // the vfs call is bounded
    }
    gffi::g_main_loop_unref(p.loop_);
    match p.error.take() {
        None => Ok(()),
        Some(error) => {
            vfs_unmount(crate::glib::cstr(mount_dir).unwrap_or_default());
            Err(error)
        }
    }
}

/// Open the master connection of rm (asking for a password if needed);
/// without multiplexing, the SFTP session of its files at mount_dir
/// instead. TRUE when connected; else FALSE with *error_text (caller
/// frees) or, when rm is already being connected, NULL.
///
/// # Safety
/// `app` the application, `rm` NULL or a machine, `mount_dir` a C string,
/// `error_text` writable.
pub unsafe extern "C" fn remote_session_connect(app: *mut AppData, rm: *mut RemoteMachine, mount_dir: *const c_char,
                                                error_text: *mut *mut c_char) -> Gboolean {
    *error_text = null_mut();
    if rm.is_null() || (*rm).id.is_null() {
        return FALSE;
    }
    let id = CStr::from_ptr((*rm).id).to_owned(); // rm may be edited while waiting
    if !CONNECTING.with_borrow_mut(|c| c.insert(id.to_bytes().to_vec())) {
        return FALSE; // Enter pressed again meanwhile
    }
    let notice = gffi::g_strdup_printf(tr("Connecting to %s…").as_ptr(), machine_name(rm));
    app_notice(app, notice, FALSE);
    gffi::g_free(notice.cast());

    let mut ok;
    if ssh_session_shares_connection() != FALSE {
        let e = open_master(rm, true);
        if (*e).starting {
            let l = gffi::g_main_loop_new(null_mut(), FALSE);
            (*e).waiters.push(l);
            gffi::g_main_loop_run(l);
            gffi::g_main_loop_unref(l);
        }
        // gone if the application quit
        let e = master_of(id.to_bytes()).map(|e| &*e);
        ok = entry_is_up(e);
        if !ok {
            let error = e.and_then(|e| e.error.as_deref()).unwrap_or_default();
            *error_text = gffi::g_strdup(error.as_ptr());
        }
    } else {
        // No master to share (Windows): a check of its own would ask for
        // the password once more, and the main thread must never wait for
        // a login (vfs.rs), so the files' session is the connection
        ok = match connect_files(rm, mount_dir) {
            Ok(()) => true,
            Err(error) => {
                *error_text = gffi::g_strdup(error.as_ptr());
                false
            }
        };
    }
    if ok && remote_find_by_id(app, id.as_ptr()).is_null() {
        ok = false; // deleted while waiting
    }
    app_notice(app, null(), FALSE);
    CONNECTING.with_borrow_mut(|c| c.remove(id.to_bytes()));
    ok as Gboolean
}

/// Close the SFTP session and the master connection of rm
///
/// # Safety
/// `rm` NULL or a machine.
pub unsafe extern "C" fn remote_session_close(rm: *mut RemoteMachine) {
    let mut local: *const c_char = null();
    let mut i = 0;
    while remote_machine_mount_nth(rm, i, &mut local, null_mut()) != FALSE {
        vfs_unmount(crate::glib::cstr(local).unwrap_or_default());
        i += 1;
    }
    if !rm.is_null() && !(*rm).id.is_null() {
        let e = MASTERS.with_borrow_mut(|m| m.remove(bytes((*rm).id)));
        if let Some(e) = e {
            entry_free(e);
        }
    }
    #[cfg(have_libssh)]
    maybe_stop_relay();
}

/// Read the files of rm, seen at rm->mount_point (and its disks at their
/// mounts), over SFTP through its master connection
///
/// # Safety
/// `rm` NULL or a machine.
pub unsafe extern "C" fn remote_session_files_open(rm: *mut RemoteMachine) {
    if rm.is_null() || (*rm).mount_point.is_null() || (*rm).host.is_null() {
        return;
    }
    let t = remote_machine_target(rm);
    let (mut local, mut root): (*const c_char, *const c_char) = (null(), null());
    let mut i = 0;
    while remote_machine_mount_nth(rm, i, &mut local, &mut root) != FALSE {
        vfs_mount(local, (&t as *const SshTarget).cast(), root);
        i += 1;
    }
}
