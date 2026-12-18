//! ssh_link (and SFTP over SshLink via sftp_client_spawn()): host key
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
    use crate::support::{cstr, owned, tmp_dir};
    use gio::ffi as gi;
    use glib::ffi as gl;
    use glib::gobject_ffi as go;
    use lookin::core::sftp_client::*;
    use lookin::core::ssh_link::*;
    use lookin::core::ssh_link_exec::ssh_link_exec;
    use lookin::core::ssh_process::*;
    use lookin::core::ssh_session::{ssh_exec_async, ssh_exec_sync, ssh_spawn, SshTarget};
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};
    use std::time::{Duration, Instant};

    // SshLinkAskKind (src/core/ssh_link.h)
    const SSH_LINK_ASK_CONFIRM: c_int = 1;
    const SSH_LINK_ASK_NOTICE: c_int = 2;
    // SshChannelKind (src/core/ssh_channel.h)
    const SSH_CHANNEL_KIND_EXEC: c_int = 0;
    // GIOErrorEnum (gio/gioenums.h)
    use gtk4::gio::ffi::G_IO_ERROR_WOULD_BLOCK;
    use gtk4::gio::ffi::G_IO_ERROR_CONNECTION_CLOSED;
    use gtk4::gio::ffi::G_IO_ERROR_NOT_CONNECTED;
    // libssh/libssh.h
    const SSH_OK: c_int = 0;

    extern "C" {
        fn ssh_pki_export_privkey_file(key: Key, passphrase: *const c_char, auth_fn: *const c_void, auth_data: *mut c_void,
                                       filename: *const c_char) -> c_int;
        fn ssh_pki_export_pubkey_file(key: Key, filename: *const c_char) -> c_int;
        fn ssh_pki_generate(kind: c_int, parameter: c_int, pkey: *mut Key) -> c_int;
        fn ssh_key_free(k: Key);
    }

    type Err = *mut c_void;

    #[derive(Default)]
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

    fn c_or_null(s: Option<&CStr>) -> *const c_char {
        s.map_or(null(), |s| s.as_ptr())
    }

    unsafe extern "C" fn on_test_ask(ask: *mut SshLinkAsk, kind: c_int, prompt: *const c_char, data: *mut c_void) {
        // SAFETY: data is the case's AskFixture; prompt a C string
        unsafe {
            let f = &mut *(data as *mut AskFixture);
            // Must always arrive on the default main context (main thread)
            assert!(gl::g_main_context_is_owner(gl::g_main_context_default()) != 0);
            if kind == SSH_LINK_ASK_NOTICE {
                assert!(ask.is_null());
                return;
            }
            let p = if prompt.is_null() { None } else { Some(CStr::from_ptr(prompt).to_string_lossy().into_owned()) };
            if kind == SSH_LINK_ASK_CONFIRM {
                f.confirm_count += 1;
                f.last_confirm_prompt = p;
                ssh_link_reply(ask, if f.accept_hostkey { c"yes".as_ptr() } else { null() });
                return;
            }
            f.secret_count += 1;
            f.last_secret_prompt = p;
            if f.cancel_after_first_secret && f.secret_count > 1 {
                ssh_link_reply(ask, null());
            } else if f.secret_count == 2 && f.secret2.is_some() {
                ssh_link_reply(ask, c_or_null(f.secret2));
            } else {
                ssh_link_reply(ask, c_or_null(f.secret));
            }
        }
    }

    struct ConnectWait {
        done: bool,
        ok: bool,
        err: Option<String>,
        main_loop: *mut gl::GMainLoop,
    }

    unsafe extern "C" fn on_ready(_link: *mut SshLink, ok: c_int, error_text: *const c_char, data: *mut c_void) {
        // SAFETY: data is the ConnectWait of connect_wait()
        unsafe {
            assert!(gl::g_main_context_is_owner(gl::g_main_context_default()) != 0);
            let w = &mut *(data as *mut ConnectWait);
            w.done = true;
            w.ok = ok != 0;
            w.err = if error_text.is_null() { None } else { Some(CStr::from_ptr(error_text).to_string_lossy().into_owned()) };
            gl::g_main_loop_quit(w.main_loop);
        }
    }

    fn connect_wait(t: &SshTarget, ask: &mut AskFixture) -> (*mut SshLink, bool, Option<String>) {
        // SAFETY: t, ask and w live through the loop
        unsafe {
            let mut w = ConnectWait { done: false, ok: false, err: None, main_loop: gl::g_main_loop_new(null_mut(), 0) };
            let link = ssh_link_connect((t as *const SshTarget).cast(), Some(on_test_ask), (ask as *mut AskFixture).cast(),
                                        Some(on_ready), (&mut w as *mut ConnectWait).cast());
            while !w.done {
                gl::g_main_loop_run(w.main_loop);
            }
            gl::g_main_loop_unref(w.main_loop);
            (link, w.ok, w.err)
        }
    }

    unsafe extern "C" fn on_async_done(_src: *mut go::GObject, res: *mut gi::GAsyncResult, data: *mut c_void) {
        // SAFETY: data is a result slot
        unsafe { *(data as *mut *mut c_void) = go::g_object_ref(res.cast()).cast() };
    }

    fn done() -> gi::GAsyncReadyCallback {
        Some(on_async_done)
    }

    /// The same callback for the modules' own signatures
    fn done_c() -> Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void)> {
        // SAFETY: the same C ABI, pointer arguments only
        Some(unsafe { std::mem::transmute::<unsafe extern "C" fn(*mut go::GObject, *mut gi::GAsyncResult, *mut c_void), _>(on_async_done) })
    }

    fn slot_ptr(slot: &mut *mut c_void) -> *mut c_void {
        (slot as *mut *mut c_void).cast()
    }

    /// The result the callback puts in slot (the slot is read afresh each
    /// time: the callback writes it behind Rust's back)
    fn wait_async(slot: *mut *mut c_void) -> *mut c_void {
        // SAFETY: slot is a live result slot of the caller, written by the
        // callback on this thread only
        unsafe {
            while std::ptr::read_volatile(slot).is_null() {
                gl::g_main_context_iteration(null_mut(), 1);
            }
            std::ptr::replace(slot, null_mut())
        }
    }

    fn rm_rf(path: &Path) {
        let _ = std::process::Command::new("rm").arg("-rf").arg(path).status();
    }

    fn assert_no_error(err: Err) {
        if !err.is_null() {
            // SAFETY: a GError
            panic!("unexpected error: {:?}", unsafe { CStr::from_ptr((*(err as *mut gl::GError)).message) });
        }
    }

    fn assert_error(err: Err, code: c_int) {
        assert!(!err.is_null(), "an error expected");
        let e = err as *mut gl::GError;
        // SAFETY: a GError
        unsafe {
            assert_eq!((*e).domain, gi::g_io_error_quark());
            assert_eq!((*e).code, code, "{:?}", CStr::from_ptr((*e).message));
        }
    }

    fn clear_error(err: &mut Err) {
        if !err.is_null() {
            // SAFETY: an owned GError
            unsafe { gl::g_error_free(err.cast()) };
            *err = null_mut();
        }
    }

    /// A temporary folder, known_hosts in it, the test options set
    fn setup(name: &str, keepalive_ms: u32) -> (PathBuf, CString) {
        let tmp = tmp_dir(&format!("ssh-link-{name}-XXXXXX"));
        let kh = cstr(tmp.join("known_hosts").to_str().unwrap());
        // SAFETY: C strings, copied
        unsafe { ssh_link_set_test_options(c"".as_ptr(), kh.as_ptr(), 0, 0) };
        ssh_link_set_keepalive_ms(keepalive_ms);
        (tmp, kh)
    }

    fn teardown(srv: Srv, tmp: &Path) {
        ssh_test_server_stop(srv);
        // SAFETY: NULL resets the options
        unsafe { ssh_link_set_test_options(null(), null(), 1, 1) };
        rm_rf(tmp);
    }

    fn target(user: &'static CStr, port: c_int) -> SshTarget {
        SshTarget { host: c"127.0.0.1".as_ptr(), user: user.as_ptr(), port, identity_file: null() }
    }

    fn is_up(link: *mut SshLink) -> bool {
        // SAFETY: a link of the case
        unsafe { ssh_link_is_up(link) != 0 }
    }

    fn lookup(t: &SshTarget) -> *mut SshLink {
        // SAFETY: a valid target
        unsafe { ssh_link_lookup((t as *const SshTarget).cast()) }
    }

    fn close(link: *mut SshLink) {
        // SAFETY: a link of the case, released here
        unsafe {
            ssh_link_close(link);
            ssh_link_unref(link);
        }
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
        assert!(!is_up(l0));
        assert!(lookup(&t).is_null());
        close(l0);

        // 2. Accept unknown host key -> succeeds and writes known_hosts
        let mut ask = AskFixture { accept_hostkey: true, secret: Some(c"pw123"), ..Default::default() };
        let (l1, ok, err) = connect_wait(&t, &mut ask);
        assert!(ok);
        assert!(err.is_none());
        assert_eq!(ask.confirm_count, 1);
        assert_eq!(ask.secret_count, 1);
        assert!(is_up(l1));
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
        assert!(!is_up(l2));
        close(l2);

        teardown(srv, &tmp);
    }

    unsafe fn input(ch: *mut c_void) -> *mut gi::GInputStream {
        unsafe { gi::g_io_stream_get_input_stream(ch.cast()) }
    }

    unsafe fn open_exec(link: *mut SshLink, cmd: &CStr) -> (*mut c_void, Err) {
        unsafe {
            let mut slot: *mut c_void = null_mut();
            ssh_link_open_channel_async(link, SSH_CHANNEL_KIND_EXEC, cmd.as_ptr(), 0, 0, null_mut(), done_c(), slot_ptr(&mut slot));
            let r = wait_async(&mut slot);
            let mut err: Err = null_mut();
            let ch = ssh_link_open_channel_finish(link, r, (&mut err as *mut Err).cast());
            go::g_object_unref(r.cast());
            (ch.cast(), err)
        }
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
        let found = lookup(&t);
        assert!(found == link);
        // SAFETY: the reference lookup gave
        unsafe { ssh_link_unref(found) };

        // Open 5 exec channels on the same link -> password still asked only once
        for _ in 0..5 {
            // SAFETY: the channel and buffer of the iteration
            unsafe {
                let (ch, mut err) = open_exec(link, c"hello");
                assert_no_error(err);
                assert!(!ch.is_null());
                let mut buf = [0u8; 64];
                let mut slot: *mut c_void = null_mut();
                gi::g_input_stream_read_all_async(input(ch), buf.as_mut_ptr().cast(), buf.len() - 1, gl::G_PRIORITY_DEFAULT,
                                                  null_mut(), done(), slot_ptr(&mut slot));
                let r = wait_async(&mut slot);
                let mut n: usize = 0;
                assert!(gi::g_input_stream_read_all_finish(input(ch), r.cast(), &mut n, (&mut err as *mut Err).cast()) != 0);
                go::g_object_unref(r.cast());
                assert_no_error(err);
                assert_eq!(CStr::from_ptr(buf.as_ptr().cast()).to_bytes(), b"hello stdout\n");
                go::g_object_unref(ch.cast());
            }
        }
        assert_eq!(ask.secret_count, 1);
        assert_eq!(auth_count(&srv), 1);

        // Closed link leaves the registry at once
        // SAFETY: the case's link
        unsafe { ssh_link_close(link) };
        assert!(!is_up(link));
        assert!(lookup(&t).is_null());
        // SAFETY: the last reference
        unsafe { ssh_link_unref(link) };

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
        assert!(!is_up(link));
        assert!(lookup(&t).is_null());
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
            assert_eq!(ssh_pki_export_privkey_file(k, c"my-passphrase".as_ptr(), null(), null_mut(), key_enc.as_ptr()), SSH_OK);
            assert_eq!(ssh_pki_export_pubkey_file(k, key_enc_pub.as_ptr()), SSH_OK);
            ssh_link_set_test_options(c"".as_ptr(), kh.as_ptr(), 0, 0);
        }
        ssh_link_set_keepalive_ms(0);
        let srv = ssh_test_server_start("carol", None);
        // SAFETY: the key, copied by the server, then freed
        unsafe {
            ssh_test_server_set_pubkey(&srv, k);
            ssh_key_free(k);
        }

        // 1. Unencrypted key -> 0 secret prompts
        let mut t1 = target(c"carol", srv.port);
        t1.identity_file = key_plain.as_ptr();
        let mut ask = AskFixture { accept_hostkey: true, ..Default::default() };
        let (l1, ok, _) = connect_wait(&t1, &mut ask);
        assert!(ok);
        assert_eq!(ask.secret_count, 0);
        close(l1);

        // 2. Encrypted key -> asks passphrase via SSH_LINK_ASK_SECRET
        let mut t2 = target(c"carol", srv.port);
        t2.identity_file = key_enc.as_ptr();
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
        let mut ask = AskFixture { accept_hostkey: true, secret: Some(c"111111"), secret2: Some(c"222222"), ..Default::default() };
        let (link, ok, _) = connect_wait(&t, &mut ask);
        assert!(ok);
        assert_eq!(ask.secret_count, 2);
        close(link);
        teardown(srv, &tmp);
    }

    /// SftpEntry of src/core/sftp_client.h (its Rust fields are crate-private)
    #[repr(C)]
    struct Entry {
        name: *mut c_char,
        attrs: lookin::core::sftp_proto::SftpAttrs,
    }

    unsafe fn bytes<'a>(b: *mut c_void) -> &'a [u8] {
        unsafe {
            let mut n: usize = 0;
            let d = gl::g_bytes_get_data(b.cast(), &mut n);
            if n == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(d as *const u8, n)
            }
        }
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

        // SAFETY: the clients, bytes and lists of the case
        unsafe {
            // sftp_client_spawn() discovers the SshLink in the registry and
            // opens a subsystem sftp channel without spawning ssh or asking again
            let mut err: Err = null_mut();
            let c1 = sftp_client_spawn(&t, (&mut err as *mut Err).cast());
            assert_no_error(err);
            assert!(!c1.is_null());

            let file = cstr(root.join("payload.bin").to_str().unwrap());
            let payload_len = 200 * 1024 + 13;
            let raw: Vec<u8> = (0..payload_len).map(|i: usize| ((i * 11 + 3) & 0xff) as u8).collect();
            let payload = gl::g_bytes_new(raw.as_ptr().cast(), payload_len);

            let mut slot: *mut c_void = null_mut();
            sftp_client_write_async(c1, file.as_ptr(), payload.cast(), 0o644, null_mut(), done_c(), slot_ptr(&mut slot));
            let r = wait_async(&mut slot);
            assert!(sftp_client_finish(r, (&mut err as *mut Err).cast()) != 0);
            go::g_object_unref(r.cast());
            assert_no_error(err);

            // Second SFTP client on the same SshLink reads back the file & lists folder
            let c2 = sftp_client_spawn(&t, (&mut err as *mut Err).cast());
            assert_no_error(err);
            assert!(!c2.is_null());

            sftp_client_read_async(c2, file.as_ptr(), u64::MAX, null_mut(), done_c(), slot_ptr(&mut slot));
            let r = wait_async(&mut slot);
            let mut size: u64 = 0;
            let back = sftp_client_read_finish(r, &mut size, (&mut err as *mut Err).cast());
            go::g_object_unref(r.cast());
            assert_no_error(err);
            assert_eq!(size, payload_len as u64);
            assert!(bytes(back) == bytes(payload.cast()));
            gl::g_bytes_unref(back.cast());

            let rootc = cstr(root.to_str().unwrap());
            sftp_client_list_async(c2, rootc.as_ptr(), null_mut(), done_c(), slot_ptr(&mut slot));
            let r = wait_async(&mut slot);
            let list = sftp_client_list_finish(r, (&mut err as *mut Err).cast()) as *mut gl::GPtrArray;
            go::g_object_unref(r.cast());
            assert_no_error(err);
            assert_eq!((*list).len, 1);
            let e = &*(*(*list).pdata as *const Entry);
            assert_eq!(CStr::from_ptr(e.name).to_bytes(), b"payload.bin");
            gl::g_ptr_array_unref(list);

            assert_eq!(ask.secret_count, 1);
            assert_eq!(auth_count(&srv), 1);

            sftp_client_free(c1);
            sftp_client_free(c2);
            for _ in 0..20 {
                gl::g_main_context_iteration(null_mut(), 0);
            }
            close(link);
            gl::g_bytes_unref(payload);
        }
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
            // SAFETY: the default context, main thread
            unsafe { gl::g_main_context_iteration(null_mut(), 0) };
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(is_up(link));
        let ka = {
            let mut st = srv.mu.lock().unwrap();
            let ka = st.keepalive_count;
            st.drop_keepalive = true; // now stop answering keepalives
            ka
        };
        assert!(ka >= 3, "{ka}");

        // Open a channel that hangs; 3 missed keepalives must fail it
        // SAFETY: the channel and buffer of the case
        unsafe {
            let (ch, mut err) = open_exec(link, c"hang");
            assert_no_error(err);
            let mut buf = [0u8; 32];
            let mut slot: *mut c_void = null_mut();
            gi::g_input_stream_read_async(input(ch), buf.as_mut_ptr().cast(), buf.len(), gl::G_PRIORITY_DEFAULT, null_mut(), done(),
                                          slot_ptr(&mut slot));
            let r = wait_async(&mut slot);
            let n = gi::g_input_stream_read_finish(input(ch), r.cast(), (&mut err as *mut Err).cast());
            go::g_object_unref(r.cast());
            assert_eq!(n, -1);
            assert_error(err, G_IO_ERROR_CONNECTION_CLOSED);
            clear_error(&mut err);
            assert!(!is_up(link));
            assert!(lookup(&t).is_null());
            go::g_object_unref(ch.cast());
        }
        close(link);

        ssh_test_server_stop(srv);
        ssh_link_set_keepalive_ms(0);
        // SAFETY: NULL resets the options
        unsafe { ssh_link_set_test_options(null(), null(), 1, 1) };
        rm_rf(&tmp);
    }

    pub fn connection_lost_fails_channels() {
        let (tmp, _kh) = setup("drop", 0);
        let srv = ssh_test_server_start("grace", Some("pw"));
        let t = target(c"grace", srv.port);
        let mut ask = AskFixture { accept_hostkey: true, secret: Some(c"pw"), ..Default::default() };
        let (link, ok, _) = connect_wait(&t, &mut ask);
        assert!(ok);

        // SAFETY: the channels and buffers of the case
        unsafe {
            let (ch1, err) = open_exec(link, c"hang");
            assert_no_error(err);
            let (ch2, mut err) = open_exec(link, c"hang");
            assert_no_error(err);

            let mut b1 = [0u8; 16];
            let mut b2 = [0u8; 16];
            let mut r1: *mut c_void = null_mut();
            let mut r2: *mut c_void = null_mut();
            gi::g_input_stream_read_async(input(ch1), b1.as_mut_ptr().cast(), b1.len(), gl::G_PRIORITY_DEFAULT, null_mut(), done(),
                                          slot_ptr(&mut r1));
            gi::g_input_stream_read_async(input(ch2), b2.as_mut_ptr().cast(), b2.len(), gl::G_PRIORITY_DEFAULT, null_mut(), done(),
                                          slot_ptr(&mut r2));

            ssh_test_server_drop_connection(&srv);

            let res1 = wait_async(&mut r1);
            let res2 = wait_async(&mut r2);
            assert_eq!(gi::g_input_stream_read_finish(input(ch1), res1.cast(), (&mut err as *mut Err).cast()), -1);
            assert_error(err, G_IO_ERROR_CONNECTION_CLOSED);
            clear_error(&mut err);
            assert_eq!(gi::g_input_stream_read_finish(input(ch2), res2.cast(), (&mut err as *mut Err).cast()), -1);
            assert_error(err, G_IO_ERROR_CONNECTION_CLOSED);
            clear_error(&mut err);
            go::g_object_unref(res1.cast());
            go::g_object_unref(res2.cast());

            assert!(!is_up(link));
            assert!(lookup(&t).is_null());
            go::g_object_unref(ch1.cast());
            go::g_object_unref(ch2.cast());
        }
        close(link);
        teardown(srv, &tmp);
    }

    struct EchoRun {
        link: *mut SshLink,
        input: *mut gl::GBytes,
        ok: bool,
        status: c_int,
        out: *mut c_void,
    }

    // SAFETY: the run moves to the worker and back; the link is made for workers
    unsafe impl Send for EchoRun {}

    fn echo_worker(mut e: EchoRun) -> EchoRun {
        // SAFETY: the link's exec on a worker
        e.ok = unsafe {
            ssh_link_exec(e.link.cast(), c"echo".as_ptr(), e.input.cast(), null_mut(), &mut e.status, &mut e.out, null_mut(), null_mut())
        } != 0;
        e
    }

    #[derive(Default)]
    struct AsyncExec {
        done: bool,
        status: c_int,
        out: Option<String>,
        err: Option<String>,
    }

    unsafe extern "C" fn on_exec_async(status: c_int, out: *const c_char, err: *const c_char, error: *const c_void, data: *mut c_void) {
        // SAFETY: data is the case's AsyncExec; out and err NULL or C strings
        unsafe {
            assert!(gl::g_main_context_is_owner(gl::g_main_context_default()) != 0);
            assert_no_error(error.cast_mut());
            let a = &mut *(data as *mut AsyncExec);
            a.status = status;
            a.out = owned(gl::g_strdup(out));
            a.err = owned(gl::g_strdup(err));
            a.done = true;
        }
    }

    pub fn exec_over_link() {
        let (tmp, _kh) = setup("exec", 0);
        let srv = ssh_test_server_start("bob", Some("hunter2"));
        let t = target(c"bob", srv.port);
        let mut ask = AskFixture { accept_hostkey: true, secret: Some(c"hunter2"), ..Default::default() };
        let (link, ok, _) = connect_wait(&t, &mut ask);
        assert!(ok);

        // SAFETY: the link, bytes and errors of the case
        unsafe {
            // From the main thread: stdout and stderr apart, the exit status
            let mut status: c_int = -1;
            let mut out: *mut c_void = null_mut();
            let mut err: *mut c_void = null_mut();
            let mut error: Err = null_mut();
            let ep = (&mut error as *mut Err).cast();
            assert!(ssh_link_exec(link.cast(), c"hello".as_ptr(), null_mut(), null_mut(), &mut status, &mut out, &mut err, ep) != 0);
            assert_no_error(error);
            assert_eq!(status, 0);
            assert_eq!(bytes(out), b"hello stdout\n");
            assert_eq!(bytes(err), b"hello stderr\n");
            gl::g_bytes_unref(out.cast());
            gl::g_bytes_unref(err.cast());
            assert!(ssh_link_exec(link.cast(), c"exit42".as_ptr(), null_mut(), null_mut(), &mut status, &mut out, null_mut(), ep) != 0);
            assert_eq!(status, 42);
            gl::g_bytes_unref(out.cast());
            assert_eq!(ssh_link_exec(link.cast(), c"no-such-command".as_ptr(), null_mut(), null_mut(), &mut status, &mut out, null_mut(), ep), 0);
            assert!(!error.is_null());
            assert!(out.is_null());
            clear_error(&mut error);

            // From a worker: an input larger than the channel window, echoed
            // back while it is still being written
            let big = 3 * 1024 * 1024;
            let data: Vec<u8> = (0..big).map(|i: usize| i.wrapping_mul(7) as u8).collect();
            let e = EchoRun { link, input: gl::g_bytes_new(data.as_ptr().cast(), big), ok: false, status: 0, out: null_mut() };
            let th = std::thread::Builder::new().name("echo".into()).spawn(move || echo_worker(e)).unwrap();
            let e = th.join().unwrap();
            assert!(e.ok);
            assert_eq!(e.status, 0);
            assert!(gl::g_bytes_equal(e.out, e.input.cast()) != 0);
            gl::g_bytes_unref(e.out.cast());
            gl::g_bytes_unref(e.input);

            // Through ssh_session (libssh on, see init()): the link's channel
            assert!(ssh_exec_sync(&t, c"exit42".as_ptr(), null_mut(), null_mut(), &mut status, &mut out, ep) != 0);
            assert_no_error(error);
            assert_eq!(status, 42);
            gl::g_bytes_unref(out.cast());
            let mut a = AsyncExec::default();
            ssh_exec_async(&t, c"hello".as_ptr(), null(), null_mut(), Some(on_exec_async), (&mut a as *mut AsyncExec).cast());
            while !a.done {
                gl::g_main_context_iteration(null_mut(), 1);
            }
            assert_eq!(a.status, 0);
            assert_eq!(a.out.as_deref(), Some("hello stdout\n"));
            assert_eq!(a.err.as_deref(), Some("hello stderr\n"));
            let logins = auth_count(&srv);

            close(link);
            // No link: refused at once, never an ssh program logging in
            assert_eq!(ssh_exec_sync(&t, c"hello".as_ptr(), null_mut(), null_mut(), &mut status, &mut out, ep), 0);
            assert_error(error, G_IO_ERROR_NOT_CONNECTED);
            clear_error(&mut error);
            assert_eq!(auth_count(&srv), logins);
        }
        teardown(srv, &tmp);
    }

    #[derive(Default)]
    struct SpawnRun {
        ok: bool,
        status: c_int,
        got: usize,
        same: bool,
    }

    struct Ptr(*mut c_void);
    // SAFETY: a stream given to the feeding thread, used there only
    unsafe impl Send for Ptr {}

    /// On a worker, as git_mirror: stdin fed by a thread while stdout is read
    fn spawn_worker(t: &SshTarget) -> SpawnRun {
        let mut r = SpawnRun::default();
        let big = 1024 * 1024 + 17;
        let sent: Vec<u8> = (0..big).map(|i: usize| i.wrapping_mul(13) as u8).collect();
        // SAFETY: the process and streams of the worker
        unsafe {
            let p = ssh_spawn(t, c"echo".as_ptr(), null_mut()) as *mut SshProcess;
            r.ok = !p.is_null();
            if p.is_null() {
                return r;
            }
            let stdin = Ptr(ssh_process_get_stdin(p));
            let data = sent.clone();
            let feed = std::thread::Builder::new()
                .name("feed".into())
                .spawn(move || {
                    let s = stdin;
                    gi::g_output_stream_write_all(s.0.cast(), data.as_ptr().cast_mut().cast(), data.len(), null_mut(), null_mut(), null_mut());
                    gi::g_output_stream_close(s.0.cast(), null_mut(), null_mut());
                })
                .unwrap();
            let mut back = vec![0u8; big + 1];
            gi::g_input_stream_read_all(ssh_process_get_stdout(p).cast(), back.as_mut_ptr().cast(), big + 1, &mut r.got, null_mut(),
                                        null_mut());
            feed.join().unwrap();
            r.same = r.got == big && back[..big] == sent[..];
            r.status = ssh_process_wait(p);
            ssh_process_free(p);

            // stderr is dropped, stdout still read whole
            let p = ssh_spawn(t, c"hello".as_ptr(), null_mut()) as *mut SshProcess;
            let mut out = [0u8; 64];
            let mut n: usize = 0;
            gi::g_output_stream_close(ssh_process_get_stdin(p).cast(), null_mut(), null_mut());
            gi::g_input_stream_read_all(ssh_process_get_stdout(p).cast(), out.as_mut_ptr().cast(), out.len() - 1, &mut n, null_mut(),
                                        null_mut());
            r.same = r.same && CStr::from_ptr(out.as_ptr().cast()).to_bytes() == b"hello stdout\n" && ssh_process_wait(p) == 0;
            ssh_process_free(p);

            // Stopped before the end
            let p = ssh_spawn(t, c"hang".as_ptr(), null_mut()) as *mut SshProcess;
            ssh_process_force_exit(p);
            ssh_process_free(p);
        }
        r
    }

    struct TargetPtr(*const SshTarget);
    // SAFETY: the target outlives the joined worker
    unsafe impl Send for TargetPtr {}

    pub fn spawn_over_link() {
        let (tmp, _kh) = setup("spawn", 0);
        let srv = ssh_test_server_start("bob", Some("hunter2"));
        let t = target(c"bob", srv.port);
        let mut ask = AskFixture { accept_hostkey: true, secret: Some(c"hunter2"), ..Default::default() };
        let (link, ok, _) = connect_wait(&t, &mut ask);
        assert!(ok);

        let tp = TargetPtr(&t);
        let r = std::thread::Builder::new()
            .name("spawn".into())
            .spawn(move || {
                let tp = tp;
                // SAFETY: t lives until the join below
                spawn_worker(unsafe { &*tp.0 })
            })
            .unwrap()
            .join()
            .unwrap();
        assert!(r.ok);
        assert_eq!(r.got, 1024 * 1024 + 17);
        assert!(r.same);
        assert_eq!(r.status, 0);
        assert_eq!(auth_count(&srv), 1); // never a login of its own

        // The main thread (owning the default context, as in its main loop)
        // is refused: the streams block
        let mut error: Err = null_mut();
        // SAFETY: the default context; a valid target
        unsafe {
            assert!(gl::g_main_context_acquire(null_mut()) != 0);
            assert!(ssh_spawn(&t, c"hello".as_ptr(), (&mut error as *mut Err).cast()).is_null());
            gl::g_main_context_release(null_mut());
        }
        assert_error(error, G_IO_ERROR_WOULD_BLOCK);
        clear_error(&mut error);

        close(link);
        teardown(srv, &tmp);
    }
}
