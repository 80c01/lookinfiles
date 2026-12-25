//! ssh_relay and ssh_relay_helper against the in-process libssh test server
//! (support/ssh_test_server.rs). The relay program is this test binary
//! again, through a small script that adds the suite's -p: the suite's
//! init() then runs ssh_relay_helper_main(), so every end-to-end case
//! exercises real subprocess spawning, ticket file handling, framing, flow
//! control, real PTY raw mode/resize, and exit status propagation.

#![allow(clippy::missing_transmute_annotations, clippy::while_immutable_condition)] // set by the C callbacks

use crate::support::Suite;

#[cfg(have_libssh)]
pub const SUITE: Suite = Suite {
    name: "ssh_relay",
    display: false,
    init: Some(t::init),
    fini: Some(t::fini),
    cases: &[
        ("is_helper", t::is_helper),
        ("helper_fake_instance", t::helper_fake_instance),
        ("roundtrip_status_stderr_and_ticket_file", t::roundtrip_status_stderr_and_ticket_file),
        ("ticket_refusals_and_cleanup", t::ticket_refusals_and_cleanup),
        ("pty_shell_and_resize", t::pty_shell_and_resize),
        ("pty_helper_end_to_end", t::pty_helper_end_to_end),
        ("pty_exec_with_command", t::pty_exec_with_command),
        ("pty_slow_reader_does_not_stall_sibling", t::pty_slow_reader_does_not_stall_sibling),
        ("slow_reader_does_not_stall_sibling", t::slow_reader_does_not_stall_sibling),
        ("link_lost_exits_255", t::link_lost_exits_255),
        ("session_argv_dispatch", t::session_argv_dispatch),
    ],
};

#[cfg(not(have_libssh))]
pub const SUITE: Suite = Suite { name: "ssh_relay", display: false, cases: &[], ..Suite::BASE };

#[cfg(have_libssh)]
mod t {
    use crate::support::ssh_test_server::*;
    use crate::support::{cstr, owned, setenv, tmp_dir};
    use gio::ffi as gi;
    use glib::ffi as gl;
    use glib::gobject_ffi as go;
    use lookin::core::ssh_link::*;
    use lookin::core::ssh_relay::*;
    use lookin::core::ssh_relay_helper::{ssh_relay_helper_main, ssh_relay_is_helper};
    use lookin::core::ssh_session::{ssh_session_argv, ssh_session_on_master_missing, SshTarget};
    use std::cell::Cell;
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    // SshLinkAskKind (src/core/ssh_link.h)
    const SSH_LINK_ASK_CONFIRM: c_int = 1;
    const SSH_LINK_ASK_NOTICE: c_int = 2;
    // SshArgvFlags (core/ssh_session.rs)
    const SSH_ARGV_TTY: c_int = 1 << 0;
    const SSH_ARGV_NO_MUX: c_int = 1 << 2;
    // GSubprocessFlags (gio/gioenums.h)
    const PIPES: gi::GSubprocessFlags =
        gi::G_SUBPROCESS_FLAGS_STDIN_PIPE | gi::G_SUBPROCESS_FLAGS_STDOUT_PIPE | gi::G_SUBPROCESS_FLAGS_STDERR_PIPE;

    /// The relay program: a script running this binary for this suite
    static SELF_EXE: OnceLock<String> = OnceLock::new();
    static RUNTIME_ROOT: OnceLock<PathBuf> = OnceLock::new();

    fn self_exe() -> &'static str {
        SELF_EXE.get().unwrap()
    }

    pub fn init() {
        // Helper mode: spawned by the cases as the relay executable (the
        // script's "-p /ssh_relay" taken out of its arguments)
        let args: Vec<String> = std::env::args().collect();
        let rest: Vec<String> = match args.iter().position(|a| a == "-p") {
            Some(i) if args.get(i + 1).map(String::as_str) == Some("/ssh_relay") => {
                args[..i].iter().chain(args[i + 2..].iter()).cloned().collect()
            }
            _ => args.clone(),
        };
        let owned_args: Vec<CString> = rest.iter().map(|a| CString::new(a.as_str()).unwrap()).collect();
        let mut argv: Vec<*mut c_char> = owned_args.iter().map(|a| a.as_ptr().cast_mut()).collect();
        argv.push(null_mut());
        // SAFETY: argc/argv as main() receives them
        unsafe {
            if ssh_relay_is_helper(rest.len() as c_int, argv.as_mut_ptr()) != 0 {
                std::process::exit(ssh_relay_helper_main(rest.len() as c_int, argv.as_mut_ptr()));
            }
        }
        let root = tmp_dir("ssh-relay-run-XXXXXX");
        setenv("XDG_RUNTIME_DIR", root.to_str().unwrap());
        setenv("LOOKINFILES_SSH_LIBSSH", "1");
        let exe = std::fs::read_link("/proc/self/exe").unwrap_or_else(|_| std::env::current_exe().unwrap());
        let script = root.join("relay-as-test");
        std::fs::write(&script, format!("#!/bin/sh\nexec '{}' -p /ssh_relay \"$@\"\n", exe.display())).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        SELF_EXE.set(script.to_str().unwrap().to_owned()).unwrap();
        RUNTIME_ROOT.set(root).unwrap();
    }

    pub fn fini() {
        rm_rf(RUNTIME_ROOT.get().unwrap());
    }

    struct AskCtx {
        accept_hostkey: bool,
        secret: CString,
    }

    unsafe extern "C" fn on_ask(ask: *mut SshLinkAsk, kind: c_int, _prompt: *const c_char, data: *mut c_void) {
        // SAFETY: data is the AskCtx of connect_link()
        unsafe {
            let ctx = &*(data as *const AskCtx);
            if kind == SSH_LINK_ASK_NOTICE {
                return;
            }
            if kind == SSH_LINK_ASK_CONFIRM {
                ssh_link_reply(ask, if ctx.accept_hostkey { c"yes".as_ptr() } else { null() });
            } else {
                ssh_link_reply(ask, ctx.secret.as_ptr());
            }
        }
    }

    struct ConnectWait {
        done: bool,
        ok: bool,
        main_loop: *mut gl::GMainLoop,
    }

    unsafe extern "C" fn on_ready(_link: *mut SshLink, ok: c_int, _error_text: *const c_char, data: *mut c_void) {
        // SAFETY: data is the ConnectWait of connect_link()
        unsafe {
            let w = &mut *(data as *mut ConnectWait);
            w.done = true;
            w.ok = ok != 0;
            gl::g_main_loop_quit(w.main_loop);
        }
    }

    fn connect_link(t: &SshTarget, secret: &str) -> *mut SshLink {
        let mut ask = AskCtx { accept_hostkey: true, secret: cstr(secret) };
        // SAFETY: t, ask and w live through the loop
        unsafe {
            let mut w = ConnectWait { done: false, ok: false, main_loop: gl::g_main_loop_new(null_mut(), 0) };
            let link = ssh_link_connect(
                t,
                Some(on_ask),
                (&mut ask as *mut AskCtx).cast(),
                Some(on_ready),
                (&mut w as *mut ConnectWait).cast(),
            );
            while !w.done {
                gl::g_main_loop_run(w.main_loop);
            }
            gl::g_main_loop_unref(w.main_loop);
            assert!(w.ok);
            link
        }
    }

    fn rm_rf(path: &Path) {
        let _ = std::process::Command::new("rm").arg("-rf").arg(path).status();
    }

    fn read_be32(p: &[u8]) -> u32 {
        u32::from_be_bytes([p[0], p[1], p[2], p[3]])
    }

    /// The words of a command line
    fn strings(argv: Vec<Vec<u8>>) -> Vec<String> {
        argv.into_iter().map(|a| String::from_utf8(a).unwrap()).collect()
    }

    fn has_arg(argv: &[String], arg: &str) -> bool {
        argv.iter().any(|a| a == arg)
    }

    struct Fixture {
        tmp: PathBuf,
        _kh: CString,
        srv: Option<Srv>,
        target: SshTarget,
        link: *mut SshLink,
    }

    fn fixture_setup(user: &str, pw: &str) -> Fixture {
        let tmp = tmp_dir("ssh-relay-test-XXXXXX");
        let kh = cstr(tmp.join("known_hosts").to_str().unwrap());
        let exe = cstr(self_exe());
        // SAFETY: C strings, copied
        unsafe {
            ssh_link_set_test_options(c"".as_ptr(), kh.as_ptr(), 0, 0);
            ssh_link_set_keepalive_ms(0);
            ssh_relay_set_ticket_ttl_ms(0);
            ssh_relay_set_program(exe.as_ptr());
            let mut err: *mut c_void = null_mut();
            assert!(ssh_relay_serve((&mut err as *mut *mut c_void).cast()) != 0);
            assert!(err.is_null());
        }
        let srv = ssh_test_server_start(user, Some(pw));
        let target = SshTarget::new(b"127.0.0.1", Some(user.as_bytes()), srv.port, None);
        let link = connect_link(&target, pw);
        Fixture { tmp, _kh: kh, srv: Some(srv), target, link }
    }

    fn fixture_teardown(mut f: Fixture) {
        ssh_relay_stop();
        // SAFETY: NULL resets the program; the fixture's link
        unsafe {
            ssh_relay_set_program(null());
            ssh_relay_set_ticket_ttl_ms(0);
            if !f.link.is_null() {
                ssh_link_close(f.link);
                ssh_link_unref(f.link);
            }
        }
        if let Some(srv) = f.srv.take() {
            ssh_test_server_stop(srv);
        }
        // SAFETY: NULL resets the options
        unsafe { ssh_link_set_test_options(null(), null(), 1, 1) };
        rm_rf(&f.tmp);
    }

    fn session_argv(t: &SshTarget, flags: c_int) -> Vec<String> {
        strings(ssh_session_argv(t, flags))
    }

    unsafe fn bytes<'a>(b: *mut gl::GBytes) -> &'a [u8] {
        unsafe {
            let mut n: usize = 0;
            let d = gl::g_bytes_get_data(b, &mut n);
            if n == 0 || d.is_null() {
                &[]
            } else {
                std::slice::from_raw_parts(d as *const u8, n)
            }
        }
    }

    fn assert_no_error(err: *mut gl::GError) {
        if !err.is_null() {
            // SAFETY: a GError
            panic!("unexpected error: {:?}", unsafe { CStr::from_ptr((*err).message) });
        }
    }

    /// argv run with its three pipes, input given whole: status, stdout, stderr
    fn spawn_communicate(argv: &[String], input: &[u8]) -> (bool, c_int, Vec<u8>, Vec<u8>) {
        let owned_args: Vec<CString> = argv.iter().map(|a| CString::new(a.as_str()).unwrap()).collect();
        let mut ptrs: Vec<*const c_char> = owned_args.iter().map(|a| a.as_ptr()).collect();
        ptrs.push(null());
        // SAFETY: the process and bytes of the call
        unsafe {
            let mut err: *mut gl::GError = null_mut();
            let l = gi::g_subprocess_launcher_new(PIPES);
            let proc_ = gi::g_subprocess_launcher_spawnv(l, ptrs.as_ptr(), &mut err);
            go::g_object_unref(l.cast());
            assert_no_error(err);
            assert!(!proc_.is_null());
            let inb = gl::g_bytes_new(input.as_ptr().cast(), input.len());
            let mut out: *mut gl::GBytes = null_mut();
            let mut serr: *mut gl::GBytes = null_mut();
            let ok = gi::g_subprocess_communicate(proc_, inb, null_mut(), &mut out, &mut serr, &mut err);
            gl::g_bytes_unref(inb);
            assert_no_error(err);
            assert!(ok != 0);
            let exited = gi::g_subprocess_get_if_exited(proc_) != 0;
            let status = gi::g_subprocess_get_exit_status(proc_);
            go::g_object_unref(proc_.cast());
            let (o, e) = (bytes(out).to_vec(), bytes(serr).to_vec());
            gl::g_bytes_unref(out);
            gl::g_bytes_unref(serr);
            (exited, status, o, e)
        }
    }

    /// Spawn a relay command via ssh_session_argv(), communicate input,
    /// return status/out/err
    fn run_relay_cmd(t: &SshTarget, extra_args: &[&str], input: &[u8]) -> (c_int, Vec<u8>, Vec<u8>) {
        let mut argv = session_argv(t, 0);
        assert_eq!(argv.len(), 4);
        assert_eq!(argv[0], self_exe());
        assert_eq!(argv[1], "--ssh-channel");
        argv.extend(extra_args.iter().map(|s| s.to_string()));
        let (exited, status, out, err) = spawn_communicate(&argv, input);
        assert!(exited);
        (status, out, err)
    }

    fn runtime_dir() -> Option<PathBuf> {
        lookin::core::app_paths::app_runtime_path()
    }

    // --- Tests ---

    pub fn is_helper() {
        fn check(args: &[&str]) -> bool {
            let owned_args: Vec<CString> = args.iter().map(|a| cstr(a)).collect();
            let mut argv: Vec<*mut c_char> = owned_args.iter().map(|a| a.as_ptr().cast_mut()).collect();
            argv.push(null_mut());
            // SAFETY: a NULL-terminated argv of args.len() strings
            unsafe { ssh_relay_is_helper(args.len() as c_int, argv.as_mut_ptr()) != 0 }
        }
        assert!(check(&["lookinfiles", "--ssh-channel", "1234", "1-1"]));
        assert!(check(&["lookinfiles", "--ssh-channel", "1234", "1-1", "ls"]));
        assert!(!check(&["lookinfiles"]));
        assert!(!check(&["lookinfiles", "--ssh-channel", "1234"]));
        assert!(!check(&["lookinfiles", "--version", "1234", "1-1"]));
    }

    pub fn roundtrip_status_stderr_and_ticket_file() {
        let f = fixture_setup("alice", "pw1");

        // Verify ticket file permissions (0600) before spawn and deletion after use
        let mut argv = session_argv(&f.target, 0);
        assert_eq!(argv.len(), 4);
        let tpath = runtime_dir().unwrap().join("relay").join(&argv[3]);
        let md = std::fs::metadata(&tpath).unwrap();
        assert_eq!(md.permissions().mode() & 0o777, 0o600);

        argv.push("hello".into());
        let (_, status, out, serr) = spawn_communicate(&argv, b"");
        assert_eq!(status, 0);
        // Stdout and stderr kept apart
        assert_eq!(out, b"hello stdout\n");
        assert_eq!(serr, b"hello stderr\n");
        // Ticket file deleted after use
        assert!(!tpath.exists());

        // Non-zero exit status propagated
        let (st42, out, serr) = run_relay_cmd(&f.target, &["exit42"], b"");
        assert_eq!(st42, 42);
        assert_eq!(out, b"bye");
        assert_eq!(serr.len(), 0);

        // Bidirectional multi-frame binary echo (> 64 KiB, with NUL bytes)
        let payload: Vec<u8> = (0..80 * 1024).map(|i: usize| (i % 251) as u8).collect();
        let (est, out, serr) = run_relay_cmd(&f.target, &["echo"], &payload);
        assert_eq!(est, 0);
        assert_eq!(serr.len(), 0);
        let differs = out.iter().zip(&payload).position(|(a, b)| a != b);
        assert!(out == payload, "{} bytes of {}, first difference at {differs:?}", out.len(), payload.len());

        // Multi-line & multi-word command (like ipynb_bridge.py + --list)
        let (mst, out, _) = run_relay_cmd(&f.target, &["echo-cmd:line1\nline2 'q' \"dq\" \\bs", "--list"], b"");
        assert_eq!(mst, 0);
        assert_eq!(out, b"line1\nline2 'q' \"dq\" \\bs --list");

        fixture_teardown(f);
    }

    /// Connect, send text, read the reply line; the connection and its
    /// reader kept when asked
    unsafe fn raw_handshake(
        port: u16,
        text: &str,
        keep: bool,
    ) -> (Option<String>, *mut gi::GSocketConnection, *mut gi::GDataInputStream) {
        unsafe {
            let client = gi::g_socket_client_new();
            gi::g_socket_client_set_enable_proxy(client, 0);
            let conn = gi::g_socket_client_connect_to_host(client, c"127.0.0.1".as_ptr(), port, null_mut(), null_mut());
            go::g_object_unref(client.cast());
            assert!(!conn.is_null());
            let out = gi::g_io_stream_get_output_stream(conn.cast());
            assert!(
                gi::g_output_stream_write_all(
                    out,
                    text.as_ptr().cast_mut().cast(),
                    text.len(),
                    null_mut(),
                    null_mut(),
                    null_mut()
                ) != 0
            );
            let input = gi::g_data_input_stream_new(gi::g_io_stream_get_input_stream(conn.cast()));
            gi::g_data_input_stream_set_newline_type(input, gi::G_DATA_STREAM_NEWLINE_TYPE_LF);
            let line = owned(gi::g_data_input_stream_read_line(input, null_mut(), null_mut(), null_mut()).cast());
            if keep {
                return (line, conn, input);
            }
            go::g_object_unref(input.cast());
            gi::g_io_stream_close(conn.cast(), null_mut(), null_mut());
            go::g_object_unref(conn.cast());
            (line, null_mut(), null_mut())
        }
    }

    fn handshake(port: u16, text: &str) -> Option<String> {
        // SAFETY: a connection of the call, closed there
        unsafe { raw_handshake(port, text, false).0 }
    }

    /// The ticket path and secret of a new relay argv on link
    fn new_ticket(link: *mut SshLink, tty: bool) -> (PathBuf, String) {
        // SAFETY: a live link
        let argv = unsafe { ssh_relay_argv(link, tty) };
        let name = strings(argv.expect("a relay"))[3].clone();
        let tpath = runtime_dir().unwrap().join("relay").join(name);
        let secret = std::fs::read_to_string(&tpath).unwrap().trim().to_owned();
        (tpath, secret)
    }

    pub fn ticket_refusals_and_cleanup() {
        let f = fixture_setup("bob", "pw2");
        let port = ssh_relay_port();
        assert!(port > 0);

        // 1. Wrong protocol line
        let r = handshake(port, "NOT-RELAY 99\n");
        assert!(r.unwrap().starts_with("ERR "));

        // 2. Wrong ticket
        let r = handshake(port, "LOOKIN-RELAY 1\n00000000000000000000000000000000\n0 0\nhello\n");
        assert!(r.unwrap().starts_with("ERR "));

        // 3. Ticket used twice: first OK, second ERR; ticket file deleted by instance
        let (tpath, secret) = new_ticket(f.link, false);
        let hs = format!("LOOKIN-RELAY 1\n{secret}\n0 0\nhello\n");
        assert_eq!(handshake(port, &hs).as_deref(), Some("OK"));
        assert!(!tpath.exists());
        // Replay of the same ticket must be refused
        assert!(handshake(port, &hs).unwrap().starts_with("ERR "));

        // 4. Expired ticket refused and file removed
        ssh_relay_set_ticket_ttl_ms(40);
        let (tpath, secret) = new_ticket(f.link, false);
        std::thread::sleep(Duration::from_millis(80));
        let hs = format!("LOOKIN-RELAY 1\n{secret}\n0 0\nhello\n");
        assert!(handshake(port, &hs).unwrap().starts_with("ERR "));
        assert!(!tpath.exists());

        // 5. Unused ticket file cleaned up at ssh_relay_stop()
        ssh_relay_set_ticket_ttl_ms(0);
        let (tpath, _) = new_ticket(f.link, false);
        assert!(tpath.exists());
        ssh_relay_stop();
        assert!(!tpath.exists());

        fixture_teardown(f);
    }

    unsafe fn read_all(input: *mut gi::GInputStream, buf: &mut [u8]) -> usize {
        let mut got: usize = 0;
        unsafe {
            assert!(
                gi::g_input_stream_read_all(
                    input,
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                    &mut got,
                    null_mut(),
                    null_mut()
                ) != 0
            )
        };
        got
    }

    /// One 'O' frame read from input: its body
    unsafe fn read_o_frame(input: *mut gi::GInputStream) -> Vec<u8> {
        unsafe {
            let mut hdr = [0u8; 5];
            assert_eq!(read_all(input, &mut hdr), 5);
            assert_eq!(hdr[0], b'O');
            let len = read_be32(&hdr[1..]) as usize;
            let mut body = vec![0u8; len];
            read_all(input, &mut body);
            body
        }
    }

    pub fn pty_shell_and_resize() {
        let f = fixture_setup("carol", "pw3");
        let port = ssh_relay_port();
        let (_, secret) = new_ticket(f.link, true);

        // Empty command -> login shell with PTY 30x100
        let hs = format!("LOOKIN-RELAY 1\n{secret}\n30 100\n\n");
        // SAFETY: the connection and streams of the case
        unsafe {
            let (reply, conn, input) = raw_handshake(port, &hs, true);
            assert_eq!(reply.as_deref(), Some("OK tty"));

            // Read 'O' frame with "pty:100x30\n"
            assert_eq!(read_o_frame(input.cast()), b"pty:100x30\n");

            // Send 'W' frame: rows=40, cols=120
            let mut wframe = [0u8; 9];
            wframe[0] = b'W';
            wframe[1..5].copy_from_slice(&4u32.to_be_bytes());
            wframe[5..7].copy_from_slice(&40u16.to_be_bytes());
            wframe[7..9].copy_from_slice(&120u16.to_be_bytes());
            let out = gi::g_io_stream_get_output_stream(conn.cast());
            assert!(
                gi::g_output_stream_write_all(
                    out,
                    wframe.as_ptr().cast_mut().cast(),
                    wframe.len(),
                    null_mut(),
                    null_mut(),
                    null_mut()
                ) != 0
            );

            // Read 'O' frame with "resize:120x40\n"
            assert_eq!(read_o_frame(input.cast()), b"resize:120x40\n");

            go::g_object_unref(input.cast());
            gi::g_io_stream_close(conn.cast(), null_mut(), null_mut());
            go::g_object_unref(conn.cast());
        }
        fixture_teardown(f);
    }

    unsafe fn spawn_pipes(argv: &[String]) -> *mut gi::GSubprocess {
        let owned_args: Vec<CString> = argv.iter().map(|a| CString::new(a.as_str()).unwrap()).collect();
        let mut ptrs: Vec<*const c_char> = owned_args.iter().map(|a| a.as_ptr()).collect();
        ptrs.push(null());
        unsafe {
            let mut err: *mut gl::GError = null_mut();
            let l = gi::g_subprocess_launcher_new(PIPES);
            let p = gi::g_subprocess_launcher_spawnv(l, ptrs.as_ptr(), &mut err);
            go::g_object_unref(l.cast());
            assert_no_error(err);
            p
        }
    }

    unsafe fn communicate(p: *mut gi::GSubprocess) -> (Vec<u8>, Vec<u8>) {
        unsafe {
            let mut err: *mut gl::GError = null_mut();
            let empty = gl::g_bytes_new(null(), 0);
            let mut out: *mut gl::GBytes = null_mut();
            let mut serr: *mut gl::GBytes = null_mut();
            assert!(gi::g_subprocess_communicate(p, empty, null_mut(), &mut out, &mut serr, &mut err) != 0);
            gl::g_bytes_unref(empty);
            assert_no_error(err);
            let r = (bytes(out).to_vec(), bytes(serr).to_vec());
            gl::g_bytes_unref(out);
            gl::g_bytes_unref(serr);
            r
        }
    }

    pub fn slow_reader_does_not_stall_sibling() {
        let f = fixture_setup("dave", "pw4");

        // Start a flood relay (2 MiB) and intentionally DO NOT read its stdout
        let mut argv = session_argv(&f.target, 0);
        argv.push("flood".into());
        // SAFETY: the process of the case
        unsafe {
            let flood = spawn_pipes(&argv);

            // Give flood time to fill the pipe and relay outq (>= 256 KiB)
            std::thread::sleep(Duration::from_millis(120));

            // Meanwhile, sibling commands on the SAME SshLink must complete promptly
            for _ in 0..3 {
                let (st, out, _) = run_relay_cmd(&f.target, &["hello"], b"");
                assert_eq!(st, 0);
                assert_eq!(out, b"hello stdout\n");
            }

            // Now drain flood and verify every byte
            let (out, _) = communicate(flood);
            assert_eq!(gi::g_subprocess_get_exit_status(flood), 0);
            go::g_object_unref(flood.cast());
            assert_eq!(out.len(), FLOOD_TOTAL as usize);
            for i in 0..FLOOD_TOTAL {
                assert_eq!(out[i as usize], flood_byte(i), "byte {i}");
            }
        }
        fixture_teardown(f);
    }

    pub fn link_lost_exits_255() {
        let f = fixture_setup("eve", "pw5");
        let mut argv = session_argv(&f.target, 0);
        argv.push("hang".into());
        // SAFETY: the process of the case
        unsafe {
            let p = spawn_pipes(&argv);
            // Wait briefly for hang channel to be open, then drop the SSH connection
            std::thread::sleep(Duration::from_millis(80));
            ssh_test_server_drop_connection(f.srv.as_ref().unwrap());

            let (_, serr) = communicate(p);
            assert!(gi::g_subprocess_get_if_exited(p) != 0);
            assert_eq!(gi::g_subprocess_get_exit_status(p), 255);
            go::g_object_unref(p.cast());
            let text = String::from_utf8_lossy(&serr);
            assert!(text.contains("lookinfiles relay: connection lost"), "{text}");
        }
        fixture_teardown(f);
    }

    /// argv run on a new pseudo-terminal of cols x rows: (pid, master)
    fn spawn_on_pty(argv: &[String], cols: u16, rows: u16) -> (libc::pid_t, c_int) {
        // SAFETY: plain POSIX calls; the child only calls async-signal-safe ones
        unsafe {
            let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
            assert!(master >= 0);
            assert_eq!(libc::grantpt(master), 0);
            assert_eq!(libc::unlockpt(master), 0);
            let sname = libc::ptsname(master);
            assert!(!sname.is_null());
            let slave = CStr::from_ptr(sname).to_owned();
            let ws = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
            assert_eq!(libc::ioctl(master, libc::TIOCSWINSZ, &ws), 0);
            libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC);

            let owned_args: Vec<CString> = argv.iter().map(|a| CString::new(a.as_str()).unwrap()).collect();
            let mut ptrs: Vec<*const c_char> = owned_args.iter().map(|a| a.as_ptr()).collect();
            ptrs.push(null());
            let pid = libc::fork();
            assert!(pid >= 0);
            if pid == 0 {
                libc::setsid();
                let fd = libc::open(slave.as_ptr(), libc::O_RDWR);
                if fd < 0 {
                    libc::_exit(127);
                }
                libc::ioctl(fd, libc::TIOCSCTTY, 0);
                libc::dup2(fd, 0);
                libc::dup2(fd, 1);
                libc::dup2(fd, 2);
                if fd > 2 {
                    libc::close(fd);
                }
                libc::execv(ptrs[0], ptrs.as_ptr());
                libc::_exit(127);
            }
            let fl = libc::fcntl(master, libc::F_GETFL, 0);
            if fl >= 0 {
                libc::fcntl(master, libc::F_SETFL, fl | libc::O_NONBLOCK);
            }
            (pid, master)
        }
    }

    fn errno() -> c_int {
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
    }

    fn pty_read_expect(master: c_int, expected: &[u8], timeout_ms: u64) {
        let mut acc: Vec<u8> = Vec::new();
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while acc.len() < expected.len() {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let rem_ms = (deadline - now).as_millis().min(100) as c_int;
            let mut pfd = libc::pollfd { fd: master, events: libc::POLLIN, revents: 0 };
            // SAFETY: one pollfd
            let pr = unsafe { libc::poll(&mut pfd, 1, rem_ms) };
            if pr <= 0 {
                continue;
            }
            let mut buf = [0u8; 256];
            let want = buf.len().min(expected.len() - acc.len());
            // SAFETY: want bytes of buf
            let n = unsafe { libc::read(master, buf.as_mut_ptr().cast(), want) };
            if n > 0 {
                acc.extend_from_slice(&buf[..n as usize]);
            } else if n == 0 || (n < 0 && errno() != libc::EAGAIN && errno() != libc::EINTR) {
                break;
            }
        }
        assert_eq!(acc, expected);
    }

    fn wait_exit(pid: libc::pid_t) -> c_int {
        let mut wstatus: c_int = 0;
        // SAFETY: our own child
        assert_eq!(unsafe { libc::waitpid(pid, &mut wstatus, 0) }, pid);
        assert!(libc::WIFEXITED(wstatus));
        libc::WEXITSTATUS(wstatus)
    }

    pub fn pty_helper_end_to_end() {
        let f = fixture_setup("grace", "pw7");
        let argv = session_argv(&f.target, SSH_ARGV_TTY | SSH_ARGV_NO_MUX);
        assert_eq!(argv.len(), 4);
        assert_eq!(argv[0], self_exe());
        assert_eq!(argv[1], "--ssh-channel");

        let (pid, master) = spawn_on_pty(&argv, 100, 30);

        // Initial PTY size from helper_get_winsize() -> login shell
        pty_read_expect(master, b"pty:100x30\n", 5000);

        // Raw mode: Ctrl+C (0x03) is not swallowed by ISIG and UTF-8 passes intact
        let raw_in = b"\x03caf\xc3\xa9\n";
        // SAFETY: the master side of our pty
        assert_eq!(unsafe { libc::write(master, raw_in.as_ptr().cast(), raw_in.len()) }, raw_in.len() as isize);
        pty_read_expect(master, raw_in, 5000);

        // Dynamic resize: TIOCSWINSZ -> SIGWINCH -> 'W' frame -> ssh_channel_resize_pty
        let ws = libc::winsize { ws_row: 40, ws_col: 120, ws_xpixel: 0, ws_ypixel: 0 };
        // SAFETY: as above
        assert_eq!(unsafe { libc::ioctl(master, libc::TIOCSWINSZ, &ws) }, 0);
        pty_read_expect(master, b"resize:120x40\n", 5000);

        // Ctrl+D (0x04) ends the test shell cleanly with status 0
        let eot: u8 = 0x04;
        // SAFETY: as above
        assert_eq!(unsafe { libc::write(master, (&eot as *const u8).cast(), 1) }, 1);
        assert_eq!(wait_exit(pid), 0);

        // SAFETY: our descriptor
        unsafe { libc::close(master) };
        fixture_teardown(f);
    }

    pub fn pty_exec_with_command() {
        let f = fixture_setup("heidi", "pw8");
        // Like terminal.c with remote_path: SSH_ARGV_TTY | SSH_ARGV_NO_MUX + command
        let mut argv = session_argv(&f.target, SSH_ARGV_TTY | SSH_ARGV_NO_MUX);
        assert_eq!(argv.len(), 4);
        argv.push("pty-cmd:cd /proj; exec sh".into());
        let (pid, master) = spawn_on_pty(&argv, 90, 28);
        pty_read_expect(master, b"pty-exec:90x28:cd /proj; exec sh\n", 5000);
        assert_eq!(wait_exit(pid), 0);
        // SAFETY: our descriptor
        unsafe { libc::close(master) };
        fixture_teardown(f);
    }

    pub fn pty_slow_reader_does_not_stall_sibling() {
        let f = fixture_setup("ivan", "pw9");

        // A remote terminal whose PTY is not read must never stall sibling channels
        let mut argv = session_argv(&f.target, SSH_ARGV_TTY | SSH_ARGV_NO_MUX);
        argv.push("flood".into());
        let (mut pid, master) = spawn_on_pty(&argv, 80, 24);

        std::thread::sleep(Duration::from_millis(120));

        for _ in 0..3 {
            let (st, out, _) = run_relay_cmd(&f.target, &["hello"], b"");
            assert_eq!(st, 0);
            assert_eq!(out, b"hello stdout\n");
        }

        // Drain the PTY until the helper exits
        let mut total: usize = 0;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let mut pfd = libc::pollfd { fd: master, events: libc::POLLIN, revents: 0 };
            // SAFETY: one pollfd
            let pr = unsafe { libc::poll(&mut pfd, 1, 50) };
            if pr > 0 {
                let mut buf = vec![0u8; 32768];
                // SAFETY: buf's bytes
                let n = unsafe { libc::read(master, buf.as_mut_ptr().cast(), buf.len()) };
                if n > 0 {
                    total += n as usize;
                    continue;
                }
                if n == 0 || (n < 0 && errno() != libc::EAGAIN && errno() != libc::EINTR) {
                    break;
                }
            }
            let mut wstatus: c_int = 0;
            // SAFETY: our own child
            let r = unsafe { libc::waitpid(pid, &mut wstatus, libc::WNOHANG) };
            if r == pid {
                assert!(libc::WIFEXITED(wstatus));
                assert_eq!(libc::WEXITSTATUS(wstatus), 0);
                pid = -1;
                break;
            }
            assert!(Instant::now() < deadline);
        }
        if pid > 0 {
            assert_eq!(wait_exit(pid), 0);
        }
        assert_eq!(total, FLOOD_TOTAL as usize);

        // SAFETY: our descriptor
        unsafe { libc::close(master) };
        fixture_teardown(f);
    }

    thread_local! {
        static MISSING_HITS: Cell<u32> = const { Cell::new(0) };
    }

    fn on_missing(_t: &SshTarget) {
        MISSING_HITS.set(MISSING_HITS.get() + 1);
    }

    fn drain_context() {
        // SAFETY: the default context, main thread
        while crate::support::iterate(false) {}
    }

    pub fn session_argv_dispatch() {
        let f = fixture_setup("frank", "pw6");

        // 1. Open link + flags=0 -> relay argv
        let argv = session_argv(&f.target, 0);
        assert_eq!(argv.len(), 4);
        assert_eq!(argv[0], self_exe());
        assert_eq!(argv[1], "--ssh-channel");

        // 2. Terminal flags (SSH_ARGV_TTY | SSH_ARGV_NO_MUX) also use the relay with an open link
        let argv = session_argv(&f.target, SSH_ARGV_TTY | SSH_ARGV_NO_MUX);
        assert_eq!(argv.len(), 4);
        assert_eq!(argv[0], self_exe());
        assert_eq!(argv[1], "--ssh-channel");

        // 3. Missing link -> reports missing and returns ssh argv with
        // BatchMode=yes (for both non-tty and tty)
        MISSING_HITS.set(0);
        ssh_session_on_master_missing(Some(on_missing));
        let other = SshTarget::new(b"no-such-host", Some(b"frank"), 2222, None);
        let argv = session_argv(&other, 0);
        drain_context();
        assert_eq!(MISSING_HITS.get(), 1);
        assert_eq!(argv[0], "ssh");
        assert!(has_arg(&argv, "BatchMode=yes"));

        let argv = session_argv(&other, SSH_ARGV_TTY | SSH_ARGV_NO_MUX);
        drain_context();
        assert_eq!(MISSING_HITS.get(), 2);
        assert_eq!(argv[0], "ssh");
        assert!(has_arg(&argv, "-t"));
        assert!(has_arg(&argv, "BatchMode=yes"));
        ssh_session_on_master_missing(None);

        // 4. Non-private runtime directory (app_runtime_path() returns None)
        // -> falls back to ssh; non-tty keeps BatchMode=yes (restart loops
        // must not prompt), tty falls back to interactive ssh
        let rdir = runtime_dir().unwrap();
        std::fs::set_permissions(&rdir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(runtime_dir().is_none());
        let argv = session_argv(&f.target, 0);
        assert_eq!(argv[0], "ssh");
        assert!(has_arg(&argv, "BatchMode=yes"));
        let argv = session_argv(&f.target, SSH_ARGV_TTY | SSH_ARGV_NO_MUX);
        assert_eq!(argv[0], "ssh");
        assert!(has_arg(&argv, "-t"));
        assert!(!has_arg(&argv, "BatchMode=yes"));
        std::fs::set_permissions(&rdir, std::fs::Permissions::from_mode(0o700)).unwrap();

        fixture_teardown(f);
    }

    // --- A fake instance for the helper alone ---

    /// Reads the handshake, replies, reads the helper's frames up to E,
    /// then sends frames and closes
    #[derive(Default)]
    struct FakeResult {
        handshake: String,
        input: Vec<u8>,
    }

    struct Listener(*mut gi::GSocketListener);
    // SAFETY: the listener is used by the fake instance thread while the
    // case waits for it
    unsafe impl Send for Listener {}

    fn fake_instance_thread(listener: Listener, reply: String, frames: Vec<u8>) -> FakeResult {
        let mut fr = FakeResult::default();
        // SAFETY: the accepted connection and its streams, of this thread
        unsafe {
            let conn = gi::g_socket_listener_accept(listener.0, null_mut(), null_mut(), null_mut());
            assert!(!conn.is_null());
            let input = gi::g_data_input_stream_new(gi::g_io_stream_get_input_stream(conn.cast()));
            gi::g_data_input_stream_set_newline_type(input, gi::G_DATA_STREAM_NEWLINE_TYPE_LF);
            for _ in 0..4 {
                let line = owned(gi::g_data_input_stream_read_line(input, null_mut(), null_mut(), null_mut()).cast());
                fr.handshake.push_str(&line.expect("a handshake line"));
                fr.handshake.push('\n');
            }
            let out = gi::g_io_stream_get_output_stream(conn.cast());
            assert!(
                gi::g_output_stream_write_all(
                    out,
                    reply.as_ptr().cast_mut().cast(),
                    reply.len(),
                    null_mut(),
                    null_mut(),
                    null_mut()
                ) != 0
            );
            if reply.starts_with("OK") {
                loop {
                    let mut hdr = [0u8; 5];
                    let mut body = vec![0u8; 65536];
                    let mut got: usize = 0;
                    if gi::g_input_stream_read_all(
                        input.cast(),
                        hdr.as_mut_ptr().cast(),
                        5,
                        &mut got,
                        null_mut(),
                        null_mut(),
                    ) == 0
                        || got < 5
                    {
                        break;
                    }
                    let len = read_be32(&hdr[1..]) as usize;
                    assert!(len <= body.len());
                    assert!(
                        gi::g_input_stream_read_all(
                            input.cast(),
                            body.as_mut_ptr().cast(),
                            len,
                            &mut got,
                            null_mut(),
                            null_mut()
                        ) != 0
                            && got == len
                    );
                    if hdr[0] == b'E' {
                        break;
                    }
                    if hdr[0] == b'I' {
                        fr.input.extend_from_slice(&body[..len]);
                    }
                }
                gi::g_output_stream_write_all(
                    out,
                    frames.as_ptr().cast_mut().cast(),
                    frames.len(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                );
            }
            go::g_object_unref(input.cast());
            gi::g_io_stream_close(conn.cast(), null_mut(), null_mut());
            go::g_object_unref(conn.cast());
        }
        fr
    }

    /// Run the helper with args (port_text None: the fake instance's port)
    /// against reply and frames: the exit status, its output, its errors
    fn run_helper_fake(port_text: Option<&str>, reply: &str, frames: &[u8]) -> (c_int, String, String, FakeResult) {
        // SAFETY: the listener, process and bytes of the call
        unsafe {
            let listener = gi::g_socket_listener_new();
            let port = gi::g_socket_listener_add_any_inet_port(listener, null_mut(), null_mut());
            assert!(port > 0);
            let port_arg = port_text.map_or_else(|| port.to_string(), str::to_owned);
            let argv: Vec<String> =
                vec![self_exe().into(), "--ssh-channel".into(), port_arg, "9-9".into(), "a b".into(), "c\"d".into()];
            let owned_args: Vec<CString> = argv.iter().map(|a| CString::new(a.as_str()).unwrap()).collect();
            let mut ptrs: Vec<*const c_char> = owned_args.iter().map(|a| a.as_ptr()).collect();
            ptrs.push(null());
            let p = gi::g_subprocess_newv(ptrs.as_ptr(), PIPES, null_mut());
            assert!(!p.is_null());
            let th = if port_text.is_none() {
                let (l, r, fr) = (Listener(listener), reply.to_owned(), frames.to_vec());
                Some(
                    std::thread::Builder::new()
                        .name("fake-instance".into())
                        .spawn(move || fake_instance_thread(l, r, fr))
                        .unwrap(),
                )
            } else {
                None
            };
            let inb = gl::g_bytes_new_static(c"hello".as_ptr().cast(), 5);
            let mut bo: *mut gl::GBytes = null_mut();
            let mut be: *mut gl::GBytes = null_mut();
            assert!(gi::g_subprocess_communicate(p, inb, null_mut(), &mut bo, &mut be, null_mut()) != 0);
            let fr = th.map(|t| t.join().unwrap()).unwrap_or_default();
            let out = String::from_utf8_lossy(bytes(bo)).into_owned();
            let err = String::from_utf8_lossy(bytes(be)).into_owned();
            let status = gi::g_subprocess_get_exit_status(p);
            gl::g_bytes_unref(inb);
            gl::g_bytes_unref(bo);
            gl::g_bytes_unref(be);
            go::g_object_unref(p.cast());
            gi::g_socket_listener_close(listener);
            go::g_object_unref(listener.cast());
            (status, out, err, fr)
        }
    }

    fn write_helper_ticket(text: &str) -> PathBuf {
        let dir = runtime_dir().unwrap().join("relay");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        let path = dir.join("9-9");
        std::fs::write(&path, text).unwrap();
        path
    }

    /// The helper's side of the protocol against a fake instance: handshake
    /// text (ticket stripped, command escaped), input, output, a negative
    /// exit status, an oversized frame, a refusal, a bad port
    pub fn helper_fake_instance() {
        let frames: &[u8] = &[
            b'O', 0, 0, 0, 3, b'o', b'u', b't', b'R', 0, 0, 0, 3, b'e', b'r', b'r', b'X', 0, 0, 0, 4, 0xff, 0xff, 0xff,
            0xff,
        ];
        let ticket = write_helper_ticket("  tk \n");
        let (status, out, err, fi) = run_helper_fake(None, "OK\n", frames);
        assert_eq!(status, 255);
        assert_eq!(fi.handshake, "LOOKIN-RELAY 1\ntk\n0 0\na b c\\\"d\n");
        assert_eq!(fi.input, b"hello");
        assert_eq!(out, "out");
        assert_eq!(err, "err");
        assert!(!ticket.exists());

        // A frame over 32768 bytes ends the session (its body sent whole)
        let mut big = vec![b'x'; 5 + 32769];
        big[..5].copy_from_slice(b"O\0\0\x80\x01");
        write_helper_ticket("tk");
        let (status, out, err, _) = run_helper_fake(None, "OK\n", &big);
        assert_eq!(status, 255);
        assert_eq!(out, "");
        assert_eq!(err, "lookinfiles relay: connection lost\n");

        write_helper_ticket("tk");
        let (status, _, err, _) = run_helper_fake(None, "ERR nope\n", &big);
        assert_eq!(status, 255);
        assert_eq!(err, "lookinfiles relay: nope\n");

        // A bad port: the ticket stays unread
        let ticket = write_helper_ticket("tk");
        let (status, _, err, _) = run_helper_fake(Some("0"), "OK\n", &[]);
        assert_eq!(status, 255);
        assert_eq!(err, "lookinfiles relay: bad port\n");
        assert!(ticket.exists());
        let _ = std::fs::remove_file(&ticket);
    }
}
