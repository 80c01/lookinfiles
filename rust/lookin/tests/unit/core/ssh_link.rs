//! ssh_link (and SFTP over SshLink via Sftp::open()): host key
//! verification, password / pubkey / keyboard-interactive auth, registry,
//! keep-alive, connection loss, SFTP, exec and spawn over the link, against
//! the in-process libssh server (support/ssh_test_server.rs).

use crate::support::Suite;

#[cfg(have_libssh)]
pub const SUITE: Suite = Suite {
    name: "ssh_link",
    display: false,
    init: Some(init),
    cases: &[
        ("unknown_then_known_host_key", t::unknown_then_known_host_key),
        ("changed_host_key_refused", t::changed_host_key_refused),
        ("password_once_many_channels", t::password_once_many_channels),
        ("wrong_password", t::wrong_password),
        ("pubkey_auth", t::pubkey_auth),
        ("kbdint_auth", t::kbdint_auth),
        ("sftp_over_link", t::sftp_over_link),
        ("keepalive_alive_and_lost", t::keepalive_alive_and_lost),
        ("connection_lost_fails_channels", t::connection_lost_fails_channels),
        ("exec_over_link", t::exec_over_link),
        ("spawn_over_link", t::spawn_over_link),
    ],
    ..Suite::BASE
};

#[cfg(not(have_libssh))]
pub const SUITE: Suite = Suite { name: "ssh_link", display: false, cases: &[], ..Suite::BASE };

#[cfg(have_libssh)]
fn init() {
    crate::support::setenv("LOOKINFILES_SSH_LIBSSH", "1"); // before any thread
}

#[cfg(have_libssh)]
mod t {
    use crate::support::ssh_test_server::*;
    use crate::support::{cstr, tmp_dir};
    use gtk4::prelude::*;
    use lookin::core::sftp_client::Sftp;
    use lookin::core::ssh_channel::{ChannelKind, SshChannel};
    use lookin::core::ssh_link::*;
    use lookin::core::ssh_link_exec::ssh_link_exec;
    use lookin::core::ssh_process::Process;
    use lookin::core::ssh_session::{ssh_exec_async, ssh_exec_sync, ssh_spawn, SshReply, SshTarget};
    use std::cell::RefCell;
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};
    use std::rc::Rc;
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::{Duration, Instant};

    // libssh/libssh.h
    const SSH_OK: c_int = 0;

    extern "C" {
        fn ssh_pki_export_privkey_file(
            key: Key,
            passphrase: *const c_char,
            auth_fn: *const c_void,
            auth_data: *mut c_void,
            filename: *const c_char,
        ) -> c_int;
        fn ssh_pki_export_pubkey_file(key: Key, filename: *const c_char) -> c_int;
        fn ssh_pki_generate(kind: c_int, parameter: c_int, pkey: *mut Key) -> c_int;
        fn ssh_key_free(k: Key);
    }

    #[derive(Clone, Default)]
    struct AskFixture {
        accept_hostkey: bool,
        secret: Option<&'static CStr>,
        secret2: Option<&'static CStr>,
        cancel_after_first_secret: bool,
        confirm_count: u32,
        secret_count: u32,
        last_confirm_prompt: Option<String>,
        last_secret_prompt: Option<String>,
    }

    fn on_test_ask(f: &mut AskFixture, kind: AskKind, prompt: &str, ask: Option<SshLinkAsk>) {
        // Must always arrive on the default main context (main thread)
        assert!(glib::MainContext::default().is_owner());
        let Some(ask) = ask else {
            assert_eq!(kind, AskKind::Notice);
            return;
        };
        if kind == AskKind::Confirm {
            f.confirm_count += 1;
            f.last_confirm_prompt = Some(prompt.to_owned());
            ask.reply(f.accept_hostkey.then_some(b"yes"));
            return;
        }
        f.secret_count += 1;
        f.last_secret_prompt = Some(prompt.to_owned());
        if f.cancel_after_first_secret && f.secret_count > 1 {
            drop(ask); // as reply(None)
        } else {
            ask.reply(f.secret2.filter(|_| f.secret_count == 2).or(f.secret).map(CStr::to_bytes));
        }
    }

    /// Connect: the link, whether it is up, else why not; ask then says
    /// what was asked
    fn connect_wait(t: &SshTarget, ask: &mut AskFixture) -> (SshLink, bool, Option<String>) {
        let shared = Arc::new(Mutex::new(ask.clone()));
        let (s, (tx, rx)) = (shared.clone(), mpsc::channel());
        let on_ask = move |kind, prompt: &str, a| on_test_ask(&mut s.lock().unwrap(), kind, prompt, a);
        let link = SshLink::connect(t, Some(Arc::new(on_ask)), move |outcome| {
            assert!(glib::MainContext::default().is_owner());
            tx.send(outcome).unwrap();
        });
        let outcome = wait(rx);
        *ask = shared.lock().unwrap().clone();
        (link.unwrap(), outcome.is_ok(), outcome.err())
    }

    /// The value sent by another thread, the main loop running meanwhile
    fn wait<T>(rx: mpsc::Receiver<T>) -> T {
        loop {
            if let Ok(v) = rx.try_recv() {
                return v;
            }
            while glib::MainContext::default().iteration(false) {}
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn rm_rf(path: &Path) {
        let _ = std::process::Command::new("rm").arg("-rf").arg(path).status();
    }

    /// A temporary folder, known_hosts in it, the test options set
    fn setup(name: &str, keepalive_ms: u32) -> (PathBuf, CString) {
        let tmp = tmp_dir(&format!("ssh-link-{name}-XXXXXX"));
        let kh = cstr(tmp.join("known_hosts").to_str().unwrap());
        ssh_link_set_test_options(Some(c""), Some(&kh), false, false);
        ssh_link_set_keepalive_ms(keepalive_ms);
        (tmp, kh)
    }

    fn teardown(srv: Srv, tmp: &Path) {
        ssh_test_server_stop(srv);
        ssh_link_set_test_options(None, None, true, true);
        rm_rf(tmp);
    }

    fn target(user: &'static CStr, port: c_int) -> SshTarget {
        SshTarget::new(b"127.0.0.1", Some(user.to_bytes()), port, None)
    }

    fn lookup(t: &SshTarget) -> Option<SshLink> {
        SshLink::lookup(t)
    }

    fn close(link: SshLink) {
        link.close();
    }

    fn auth_count(srv: &Srv) -> u32 {
        srv.mu.lock().unwrap().auth_success_count
    }

    pub fn unknown_then_known_host_key() {
        let (tmp, _kh) = setup("kh", 0);
        let kh = tmp.join("known_hosts");
        let srv = ssh_test_server_start("alice", Some("pw123"));
        let t = target(c"alice", srv.port);

        // 1. Refuse unknown host key -> fails, not saved
        let mut ask = AskFixture { accept_hostkey: false, secret: Some(c"pw123"), ..Default::default() };
        let (l0, ok, err) = connect_wait(&t, &mut ask);
        assert!(!ok);
        assert!(err.is_some());
        assert_eq!(ask.confirm_count, 1);
        assert!(ask.last_confirm_prompt.as_deref().unwrap().contains("SHA256:"));
        assert_eq!(ask.secret_count, 0);
        assert!(!l0.is_up());
        assert!(lookup(&t).is_none());
        close(l0);

        // 2. Accept unknown host key -> succeeds and writes known_hosts
        let mut ask = AskFixture { accept_hostkey: true, secret: Some(c"pw123"), ..Default::default() };
        let (l1, ok, err) = connect_wait(&t, &mut ask);
        assert!(ok);
        assert!(err.is_none());
        assert_eq!(ask.confirm_count, 1);
        assert_eq!(ask.secret_count, 1);
        assert!(l1.is_up());
        assert!(kh.is_file());
        close(l1);

        // 3. Reconnect -> host is now known, ZERO host key confirmations
        let mut ask = AskFixture { accept_hostkey: false, secret: Some(c"pw123"), ..Default::default() }; // would fail if asked
        let (l2, ok, err) = connect_wait(&t, &mut ask);
        assert!(ok);
        assert!(err.is_none());
        assert_eq!(ask.confirm_count, 0);
        assert_eq!(ask.secret_count, 1);
        close(l2);

        teardown(srv, &tmp);
    }

    pub fn changed_host_key_refused() {
        let (tmp, _kh) = setup("chg", 0);
        let srv = ssh_test_server_start("alice", Some("pw123"));
        let t = target(c"alice", srv.port);

        let mut ask = AskFixture { accept_hostkey: true, secret: Some(c"pw123"), ..Default::default() };
        let (l1, ok, _) = connect_wait(&t, &mut ask);
        assert!(ok);
        close(l1);

        // Rotate server host key on the same port -> MUST refuse without prompting
        ssh_test_server_rotate_host_key(&srv);
        let mut ask = AskFixture { accept_hostkey: true, secret: Some(c"pw123"), ..Default::default() };
        let (l2, ok, err) = connect_wait(&t, &mut ask);
        assert!(!ok);
        assert!(err.as_deref().unwrap().contains("CHANGED"));
        assert_eq!(ask.confirm_count, 0);
        assert_eq!(ask.secret_count, 0);
        assert!(!l2.is_up());
        close(l2);

        teardown(srv, &tmp);
    }

    fn open_exec(link: &SshLink, cmd: &CStr) -> SshChannel {
        let (tx, rx) = mpsc::channel();
        link.open_channel_async(ChannelKind::Exec(cmd.into()), None, None, move |ch| tx.send(ch).unwrap());
        wait(rx).unwrap()
    }

    type Got = Rc<RefCell<Option<Result<Vec<u8>, glib::Error>>>>;

    /// Up to max bytes of the output of a channel, or all of it
    fn read(ch: &SshChannel, max: usize, all: bool) -> Got {
        let got = Got::default();
        let g = got.clone();
        let (buf, no) = (vec![0u8; max], gio::Cancellable::NONE);
        if all {
            ch.stdout().read_all_async(buf, glib::Priority::DEFAULT, no, move |r| {
                g.replace(Some(r.map_err(|(_, e)| e).and_then(|(b, n, e)| e.map_or(Ok(b[..n].to_vec()), Err))));
            });
        } else {
            ch.stdout().read_async(buf, glib::Priority::DEFAULT, no, move |r| {
                g.replace(Some(r.map(|(b, n)| b[..n].to_vec()).map_err(|(_, e)| e)));
            });
        }
        got
    }

    fn wait_read(got: Got) -> Result<Vec<u8>, glib::Error> {
        while got.borrow().is_none() {
            glib::MainContext::default().iteration(true);
        }
        got.take().unwrap()
    }

    /// The error of a read once the connection is lost
    fn assert_lost(got: Got) {
        // G_IO_ERROR_CONNECTION_CLOSED is G_IO_ERROR_BROKEN_PIPE
        assert!(wait_read(got).unwrap_err().matches(gio::IOErrorEnum::BrokenPipe));
    }

    pub fn password_once_many_channels() {
        let (tmp, _kh) = setup("pw", 0);
        let srv = ssh_test_server_start("bob", Some("hunter2"));
        let t = target(c"bob", srv.port);
        let mut ask = AskFixture { accept_hostkey: true, secret: Some(c"hunter2"), ..Default::default() };
        let (link, ok, _) = connect_wait(&t, &mut ask);
        assert!(ok);
        assert_eq!(ask.secret_count, 1);

        // Registry lookup finds the link
        assert!(lookup(&t).unwrap() == link);

        // Open 5 exec channels on the same link -> password still asked only once
        for _ in 0..5 {
            let ch = open_exec(&link, c"hello");
            assert_eq!(wait_read(read(&ch, 63, true)).unwrap(), b"hello stdout\n");
        }
        assert_eq!(ask.secret_count, 1);
        assert_eq!(auth_count(&srv), 1);

        // Closed link leaves the registry at once
        link.close();
        assert!(!link.is_up());
        assert!(lookup(&t).is_none());
        // and opens nothing more
        assert!(link.open_channel(ChannelKind::Shell, None).err().unwrap().matches(gio::IOErrorEnum::NotConnected));

        teardown(srv, &tmp);
    }

    pub fn wrong_password() {
        let (tmp, _kh) = setup("badpw", 0);
        let srv = ssh_test_server_start("bob", Some("correct"));
        let t = target(c"bob", srv.port);
        let mut ask = AskFixture { accept_hostkey: true, secret: Some(c"wrong"), ..Default::default() };
        let (link, ok, err) = connect_wait(&t, &mut ask);
        assert!(!ok);
        assert!(err.is_some());
        assert_eq!(ask.secret_count, 3);
        assert!(!link.is_up());
        assert!(lookup(&t).is_none());
        close(link);
        teardown(srv, &tmp);
    }

    pub fn pubkey_auth() {
        let tmp = tmp_dir("ssh-link-pk-XXXXXX");
        let kh = cstr(tmp.join("known_hosts").to_str().unwrap());
        let key_plain = cstr(tmp.join("id_plain").to_str().unwrap());
        let key_plain_pub = cstr(tmp.join("id_plain.pub").to_str().unwrap());
        let key_enc = cstr(tmp.join("id_enc").to_str().unwrap());
        let key_enc_pub = cstr(tmp.join("id_enc.pub").to_str().unwrap());

        let mut k: Key = null_mut();
        // SAFETY: a key out, then written to the files
        unsafe {
            assert_eq!(ssh_pki_generate(SSH_KEYTYPE_ED25519, 0, &mut k), SSH_OK);
            assert_eq!(ssh_pki_export_privkey_file(k, null(), null(), null_mut(), key_plain.as_ptr()), SSH_OK);
            assert_eq!(ssh_pki_export_pubkey_file(k, key_plain_pub.as_ptr()), SSH_OK);
            assert_eq!(
                ssh_pki_export_privkey_file(k, c"my-passphrase".as_ptr(), null(), null_mut(), key_enc.as_ptr()),
                SSH_OK
            );
            assert_eq!(ssh_pki_export_pubkey_file(k, key_enc_pub.as_ptr()), SSH_OK);
        }
        ssh_link_set_test_options(Some(c""), Some(&kh), false, false);
        ssh_link_set_keepalive_ms(0);
        let srv = ssh_test_server_start("carol", None);
        // SAFETY: the key, copied by the server, then freed
        unsafe {
            ssh_test_server_set_pubkey(&srv, k);
            ssh_key_free(k);
        }

        // 1. Unencrypted key -> 0 secret prompts
        let with_key = |k: &CString| SshTarget::new(b"127.0.0.1", Some(b"carol"), srv.port, Some(k.to_bytes()));
        let t1 = with_key(&key_plain);
        let mut ask = AskFixture { accept_hostkey: true, ..Default::default() };
        let (l1, ok, _) = connect_wait(&t1, &mut ask);
        assert!(ok);
        assert_eq!(ask.secret_count, 0);
        close(l1);

        // 2. Encrypted key -> asks passphrase via SSH_LINK_ASK_SECRET
        let t2 = with_key(&key_enc);
        let mut ask = AskFixture { secret: Some(c"my-passphrase"), ..Default::default() };
        let (l2, ok, _) = connect_wait(&t2, &mut ask);
        assert!(ok);
        assert_eq!(ask.secret_count, 1);
        assert!(ask.last_secret_prompt.as_deref().unwrap().contains("passphrase"));
        close(l2);

        teardown(srv, &tmp);
    }

    pub fn kbdint_auth() {
        let (tmp, _kh) = setup("ki", 0);
        let srv = ssh_test_server_start("dave", None);
        ssh_test_server_set_kbdint(&srv, Some("111111"), Some("222222"));
        let t = target(c"dave", srv.port);
        let mut ask = AskFixture {
            accept_hostkey: true,
            secret: Some(c"111111"),
            secret2: Some(c"222222"),
            ..Default::default()
        };
        let (link, ok, _) = connect_wait(&t, &mut ask);
        assert!(ok);
        assert_eq!(ask.secret_count, 2);
        close(link);
        teardown(srv, &tmp);
    }

    type Replied<T> = Rc<RefCell<Option<Result<T, glib::Error>>>>;

    /// What an SFTP call gives
    fn wait_reply<T: 'static>(call: impl FnOnce(Box<dyn FnOnce(Result<T, glib::Error>)>)) -> Result<T, glib::Error> {
        let slot: Replied<T> = Rc::default();
        let s = Rc::clone(&slot);
        call(Box::new(move |r| {
            s.replace(Some(r));
        }));
        while slot.borrow().is_none() {
            glib::MainContext::default().iteration(true);
        }
        slot.take().unwrap()
    }

    pub fn sftp_over_link() {
        let (tmp, _kh) = setup("sftp", 0);
        let root = tmp.join("files");
        std::fs::create_dir(&root).unwrap();
        let srv = ssh_test_server_start_with_sftp("eve", Some("sftp-pw"));
        let t = target(c"eve", srv.port);
        let mut ask = AskFixture { accept_hostkey: true, secret: Some(c"sftp-pw"), ..Default::default() };
        let (link, ok, _) = connect_wait(&t, &mut ask);
        assert!(ok);
        assert_eq!(ask.secret_count, 1);

        // Sftp::open() discovers the SshLink in the registry and opens a
        // subsystem sftp channel without spawning ssh or asking again
        let c1 = Sftp::open(&t).expect("a client");
        let file = cstr(root.join("payload.bin").to_str().unwrap());
        let payload: Vec<u8> = (0..200 * 1024 + 13).map(|i: usize| ((i * 11 + 3) & 0xff) as u8).collect();
        let sent = glib::Bytes::from(&payload);
        wait_reply(|done| c1.write(&file, &sent, 0o644, done)).unwrap();

        // Second SFTP client on the same SshLink reads back the file & lists folder
        let c2 = Sftp::open(&t).expect("a client");
        let (back, size) = wait_reply(|done| c2.read(&file, 0, u64::MAX, None, done)).unwrap();
        assert_eq!(size, payload.len() as u64);
        assert!(back[..] == payload[..]);

        let folder = cstr(root.to_str().unwrap());
        let list = wait_reply(|done| c2.list(&folder, done)).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].0, b"payload.bin");

        assert_eq!(ask.secret_count, 1);
        assert_eq!(auth_count(&srv), 1);

        drop((c1, c2));
        for _ in 0..20 {
            glib::MainContext::default().iteration(false);
        }
        close(link);
        // No link: refused at once, never an ssh program logging in
        assert!(Sftp::open(&t).err().unwrap().matches(gio::IOErrorEnum::NotConnected));
        teardown(srv, &tmp);
    }

    pub fn keepalive_alive_and_lost() {
        let (tmp, _kh) = setup("ka", 80);
        let srv = ssh_test_server_start("frank", Some("pw"));
        let t = target(c"frank", srv.port);
        let mut ask = AskFixture { accept_hostkey: true, secret: Some(c"pw"), ..Default::default() };
        let (link, ok, _) = connect_wait(&t, &mut ask);
        assert!(ok);

        // Wait ~450 ms (> 5 keep-alive intervals) while server answers
        // keepalives: link MUST stay alive and keepalive_count MUST advance past 3.
        let until = Instant::now() + Duration::from_millis(450);
        while Instant::now() < until {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(link.is_up());
        let ka = {
            let mut st = srv.mu.lock().unwrap();
            let ka = st.keepalive_count;
            st.drop_keepalive = true; // now stop answering keepalives
            ka
        };
        assert!(ka >= 3, "{ka}");

        // Open a channel that hangs; 3 missed keepalives must fail it
        let ch = open_exec(&link, c"hang");
        assert_lost(read(&ch, 32, false));
        assert!(!link.is_up());
        assert!(lookup(&t).is_none());
        drop(ch);
        close(link);

        ssh_link_set_keepalive_ms(0);
        teardown(srv, &tmp);
    }

    pub fn connection_lost_fails_channels() {
        let (tmp, _kh) = setup("drop", 0);
        let srv = ssh_test_server_start("grace", Some("pw"));
        let t = target(c"grace", srv.port);
        let mut ask = AskFixture { accept_hostkey: true, secret: Some(c"pw"), ..Default::default() };
        let (link, ok, _) = connect_wait(&t, &mut ask);
        assert!(ok);

        let (ch1, ch2) = (open_exec(&link, c"hang"), open_exec(&link, c"hang"));
        let (r1, r2) = (read(&ch1, 16, false), read(&ch2, 16, false));
        ssh_test_server_drop_connection(&srv);
        assert_lost(r1);
        assert_lost(r2);
        assert!(!link.is_up());
        assert!(lookup(&t).is_none());
        drop((ch1, ch2));
        close(link);
        teardown(srv, &tmp);
    }

    fn exec(link: &SshLink, command: &CStr, input: &[u8]) -> Result<(c_int, Vec<u8>, Vec<u8>), glib::Error> {
        ssh_link_exec(link, command, input, None)
    }

    pub fn exec_over_link() {
        let (tmp, _kh) = setup("exec", 0);
        let srv = ssh_test_server_start("bob", Some("hunter2"));
        let t = target(c"bob", srv.port);
        let mut ask = AskFixture { accept_hostkey: true, secret: Some(c"hunter2"), ..Default::default() };
        let (link, ok, _) = connect_wait(&t, &mut ask);
        assert!(ok);

        // From the main thread: stdout and stderr apart, the exit status
        assert_eq!(exec(&link, c"hello", b"").unwrap(), (0, b"hello stdout\n".to_vec(), b"hello stderr\n".to_vec()));
        assert_eq!(exec(&link, c"exit42", b"").unwrap().0, 42);
        assert!(exec(&link, c"no-such-command", b"").is_err());

        // From a worker: an input larger than the channel window, echoed
        // back while it is still being written
        let big = 3 * 1024 * 1024;
        let data: Vec<u8> = (0..big).map(|i: usize| i.wrapping_mul(7) as u8).collect();
        let (l, sent) = (link.clone(), data.clone());
        let th = std::thread::Builder::new().name("echo".into()).spawn(move || exec(&l, c"echo", &sent));
        let (status, out, _) = th.unwrap().join().unwrap().unwrap();
        assert_eq!(status, 0);
        assert!(out == data);

        // Through ssh_session (libssh on, see init()): the link's channel
        assert_eq!(ssh_exec_sync(&t, b"exit42", None, None).unwrap().1, 42);
        let reply: Rc<RefCell<Option<SshReply>>> = Rc::default();
        let r2 = reply.clone();
        ssh_exec_async(&t, b"hello", b"", None, move |r| {
            assert!(glib::MainContext::default().is_owner());
            r2.replace(Some(r));
        });
        assert!(reply.borrow().is_none()); // never before it returns
        while reply.borrow().is_none() {
            glib::MainContext::default().iteration(true);
        }
        let r = reply.take().unwrap();
        assert!(r.error.is_none());
        assert_eq!((r.status, &r.out[..], &r.err[..]), (0, &b"hello stdout\n"[..], &b"hello stderr\n"[..]));

        // Cancelled: the error, whatever the command did
        let cancel = gio::Cancellable::new();
        cancel.cancel();
        let r2 = reply.clone();
        ssh_exec_async(&t, b"hello", b"", Some(&cancel), move |r| {
            r2.replace(Some(r));
        });
        while reply.borrow().is_none() {
            glib::MainContext::default().iteration(true);
        }
        let r = reply.take().unwrap();
        assert_eq!(r.status, -1);
        assert!(r.error.unwrap().matches(gio::IOErrorEnum::Cancelled));
        let logins = auth_count(&srv);

        close(link);
        // No link: refused at once, never an ssh program logging in
        assert!(ssh_exec_sync(&t, b"hello", None, None).unwrap_err().matches(gio::IOErrorEnum::NotConnected));
        assert_eq!(auth_count(&srv), logins);
        teardown(srv, &tmp);
    }

    #[derive(Default)]
    struct SpawnRun {
        ok: bool,
        status: c_int,
        got: usize,
        same: bool,
    }

    struct Stream(gio::OutputStream);
    // SAFETY: a stream given to the feeding thread, used there only
    unsafe impl Send for Stream {}

    const NO: Option<&gio::Cancellable> = None;

    /// Up to max bytes of a process's output
    fn output(p: &Process, max: usize) -> Vec<u8> {
        let mut buf = vec![0u8; max];
        let (n, error) = p.stdout().read_all(&mut buf, NO).unwrap();
        assert!(error.is_none());
        buf.truncate(n);
        buf
    }

    /// On a worker, as git_mirror: stdin fed by a thread while stdout is read
    fn spawn_worker(t: &SshTarget) -> SpawnRun {
        let mut r = SpawnRun::default();
        let big = 1024 * 1024 + 17;
        let sent: Vec<u8> = (0..big).map(|i: usize| i.wrapping_mul(13) as u8).collect();
        let Ok(mut p) = ssh_spawn(t, b"echo") else { return r };
        r.ok = true;
        let (stdin, data) = (Stream(p.stdin()), sent.clone());
        let feed = std::thread::Builder::new()
            .name("feed".into())
            .spawn(move || {
                let s = stdin;
                s.0.write_all(&data, NO).unwrap();
                s.0.close(NO).unwrap();
            })
            .unwrap();
        let back = output(&p, big + 1);
        feed.join().unwrap();
        r.got = back.len();
        r.same = back == sent;
        r.status = p.wait();
        drop(p);

        // stderr is dropped, stdout still read whole
        let mut p = ssh_spawn(t, b"hello").unwrap();
        p.stdin().close(NO).unwrap();
        r.same = r.same && output(&p, 63) == b"hello stdout\n" && p.wait() == 0;
        drop(p);

        // Stopped before the end, from another thread too
        ssh_spawn(t, b"hang").unwrap().force_exit();
        let mut p = ssh_spawn(t, b"hang").unwrap();
        let stopper = p.stopper();
        let stop = std::thread::spawn(move || stopper.stop());
        r.same = r.same && p.wait() != 0;
        stop.join().unwrap();
        r
    }

    pub fn spawn_over_link() {
        let (tmp, _kh) = setup("spawn", 0);
        let srv = ssh_test_server_start("bob", Some("hunter2"));
        let t = target(c"bob", srv.port);
        let mut ask = AskFixture { accept_hostkey: true, secret: Some(c"hunter2"), ..Default::default() };
        let (link, ok, _) = connect_wait(&t, &mut ask);
        assert!(ok);

        let t2 = t.clone();
        let r =
            std::thread::Builder::new().name("spawn".into()).spawn(move || spawn_worker(&t2)).unwrap().join().unwrap();
        assert!(r.ok);
        assert_eq!(r.got, 1024 * 1024 + 17);
        assert!(r.same);
        assert_eq!(r.status, 0);
        assert_eq!(auth_count(&srv), 1); // never a login of its own

        // The main thread (owning the default context, as in its main loop)
        // is refused: the streams block
        let main = glib::MainContext::default();
        let guard = main.acquire().unwrap();
        assert!(ssh_spawn(&t, b"hello").err().unwrap().matches(gio::IOErrorEnum::WouldBlock));
        drop(guard);

        close(link);
        teardown(srv, &tmp);
    }
}
