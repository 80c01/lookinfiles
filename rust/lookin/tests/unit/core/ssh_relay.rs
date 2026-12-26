//! ssh_relay and ssh_relay_helper against the in-process libssh test server
//! (support/ssh_test_server.rs). The relay program is this test binary
//! again, through a small script that adds the suite's -p: the suite's
//! init() then runs ssh_relay_helper_main(), so every end-to-end case
//! exercises real subprocess spawning, ticket file handling, framing, flow
//! control, real PTY raw mode/resize, and exit status propagation.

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
    use crate::support::{cstr, setenv, tmp_dir};
    use lookin::core::ssh_link::*;
    use lookin::core::ssh_relay::*;
    use lookin::core::ssh_relay_helper::{ssh_relay_helper_main, ssh_relay_is_helper};
    use lookin::core::ssh_session::SshArgv;
    use lookin::core::ssh_session::{ssh_session_on_master_missing, SshTarget};
    use std::cell::Cell;
    use std::ffi::{c_char, c_int, CStr, CString, OsStr};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};
    use std::sync::{mpsc, Arc, OnceLock};
    use std::time::{Duration, Instant};

    // SshArgvFlags (core/ssh_session.rs)
    fn pipes() -> gio::SubprocessFlags {
        gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE
    }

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

    fn connect_link(t: &SshTarget, secret: &'static str) -> SshLink {
        let on_ask = move |kind, _prompt: &str, ask: Option<SshLinkAsk>| {
            if let Some(ask) = ask {
                ask.reply(Some(if kind == AskKind::Confirm { b"yes" } else { secret.as_bytes() }));
            }
        };
        let (tx, rx) = mpsc::channel();
        let link = SshLink::connect(t, Some(Arc::new(on_ask)), move |outcome| tx.send(outcome).unwrap()).unwrap();
        loop {
            if let Ok(outcome) = rx.try_recv() {
                outcome.unwrap();
                return link;
            }
            drain_context();
            std::thread::sleep(Duration::from_millis(1));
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
        link: SshLink,
    }

    fn fixture_setup(user: &str, pw: &'static str) -> Fixture {
        let tmp = tmp_dir("ssh-relay-test-XXXXXX");
        let kh = cstr(tmp.join("known_hosts").to_str().unwrap());
        ssh_link_set_test_options(Some(c""), Some(&kh), false, false);
        ssh_link_set_keepalive_ms(0);
        ssh_relay_set_ticket_ttl_ms(0);
        ssh_relay_set_program(Some(self_exe().as_bytes()));
        ssh_relay_serve().unwrap();
        let srv = ssh_test_server_start(user, Some(pw));
        let target = SshTarget::new(b"127.0.0.1", Some(user.as_bytes()), srv.port, None);
        let link = connect_link(&target, pw);
        Fixture { tmp, _kh: kh, srv: Some(srv), target, link }
    }

    fn fixture_teardown(mut f: Fixture) {
        ssh_relay_stop();
        ssh_relay_set_program(None);
        ssh_relay_set_ticket_ttl_ms(0);
        f.link.close();
        if let Some(srv) = f.srv.take() {
            ssh_test_server_stop(srv);
        }
        ssh_link_set_test_options(None, None, true, true);
        rm_rf(&f.tmp);
    }

    fn session_argv(t: &SshTarget, flags: SshArgv) -> Vec<String> {
        strings(t.argv(flags))
    }

    fn spawn_pipes(argv: &[String]) -> gio::Subprocess {
        let argv: Vec<&OsStr> = argv.iter().map(OsStr::new).collect();
        gio::Subprocess::newv(&argv, pipes()).unwrap()
    }

    /// Give a process its whole input: its stdout and stderr
    fn communicate(p: &gio::Subprocess, input: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let (out, err) = p.communicate(Some(&glib::Bytes::from(input)), gio::Cancellable::NONE).unwrap();
        (out.unwrap().to_vec(), err.unwrap().to_vec())
    }

    /// argv run with its three pipes, input given whole: status, stdout, stderr
    fn spawn_communicate(argv: &[String], input: &[u8]) -> (bool, c_int, Vec<u8>, Vec<u8>) {
        let p = spawn_pipes(argv);
        let (out, err) = communicate(&p, input);
        (p.has_exited(), p.exit_status(), out, err)
    }

    /// Spawn a relay command via SshTarget::argv(), communicate input,
    /// return status/out/err
    fn run_relay_cmd(t: &SshTarget, extra_args: &[&str], input: &[u8]) -> (c_int, Vec<u8>, Vec<u8>) {
        let mut argv = session_argv(t, SshArgv::empty());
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
        let mut argv = session_argv(&f.target, SshArgv::empty());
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

    /// Connect, send text, read the reply line
    fn raw_handshake(port: u16, text: &str) -> (Option<String>, BufReader<TcpStream>) {
        let mut conn = TcpStream::connect(("127.0.0.1", port)).unwrap();
        conn.write_all(text.as_bytes()).unwrap();
        let mut input = BufReader::new(conn);
        let mut line = String::new();
        let n = input.read_line(&mut line).unwrap_or(0);
        ((n > 0).then(|| line.trim_end_matches('\n').to_owned()), input)
    }

    fn handshake(port: u16, text: &str) -> Option<String> {
        raw_handshake(port, text).0
    }

    /// The ticket path and secret of a new relay argv on link
    fn new_ticket(link: &SshLink, tty: bool) -> (PathBuf, String) {
        let name = strings(link.relay_argv(tty).expect("a relay"))[3].clone();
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
        let (tpath, secret) = new_ticket(&f.link, false);
        let hs = format!("LOOKIN-RELAY 1\n{secret}\n0 0\nhello\n");
        assert_eq!(handshake(port, &hs).as_deref(), Some("OK"));
        assert!(!tpath.exists());
        // Replay of the same ticket must be refused
        assert!(handshake(port, &hs).unwrap().starts_with("ERR "));

        // 4. Expired ticket refused and file removed
        ssh_relay_set_ticket_ttl_ms(40);
        let (tpath, secret) = new_ticket(&f.link, false);
        std::thread::sleep(Duration::from_millis(80));
        let hs = format!("LOOKIN-RELAY 1\n{secret}\n0 0\nhello\n");
        assert!(handshake(port, &hs).unwrap().starts_with("ERR "));
        assert!(!tpath.exists());

        // 5. Unused ticket file cleaned up at ssh_relay_stop()
        ssh_relay_set_ticket_ttl_ms(0);
        let (tpath, _) = new_ticket(&f.link, false);
        assert!(tpath.exists());
        ssh_relay_stop();
        assert!(!tpath.exists());

        fixture_teardown(f);
    }

    /// One 'O' frame read from input: its body
    fn read_o_frame(input: &mut impl Read) -> Vec<u8> {
        let mut hdr = [0u8; 5];
        input.read_exact(&mut hdr).unwrap();
        assert_eq!(hdr[0], b'O');
        let mut body = vec![0u8; read_be32(&hdr[1..]) as usize];
        input.read_exact(&mut body).unwrap();
        body
    }

    pub fn pty_shell_and_resize() {
        let f = fixture_setup("carol", "pw3");
        let port = ssh_relay_port();
        let (_, secret) = new_ticket(&f.link, true);

        // Empty command -> login shell with PTY 30x100
        let hs = format!("LOOKIN-RELAY 1\n{secret}\n30 100\n\n");
        let (reply, mut conn) = raw_handshake(port, &hs);
        assert_eq!(reply.as_deref(), Some("OK tty"));

        // Read 'O' frame with "pty:100x30\n"
        assert_eq!(read_o_frame(&mut conn), b"pty:100x30\n");

        // Send 'W' frame: rows=40, cols=120
        let mut wframe = [0u8; 9];
        wframe[0] = b'W';
        wframe[1..5].copy_from_slice(&4u32.to_be_bytes());
        wframe[5..7].copy_from_slice(&40u16.to_be_bytes());
        wframe[7..9].copy_from_slice(&120u16.to_be_bytes());
        conn.get_mut().write_all(&wframe).unwrap();

        // Read 'O' frame with "resize:120x40\n"
        assert_eq!(read_o_frame(&mut conn), b"resize:120x40\n");
        drop(conn);
        fixture_teardown(f);
    }

    pub fn slow_reader_does_not_stall_sibling() {
        let f = fixture_setup("dave", "pw4");

        // Start a flood relay (2 MiB) and intentionally DO NOT read its stdout
        let mut argv = session_argv(&f.target, SshArgv::empty());
        argv.push("flood".into());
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
        let (out, _) = communicate(&flood, b"");
        assert_eq!(flood.exit_status(), 0);
        assert_eq!(out.len(), FLOOD_TOTAL as usize);
        for i in 0..FLOOD_TOTAL {
            assert_eq!(out[i as usize], flood_byte(i), "byte {i}");
        }
        fixture_teardown(f);
    }

    pub fn link_lost_exits_255() {
        let f = fixture_setup("eve", "pw5");
        let mut argv = session_argv(&f.target, SshArgv::empty());
        argv.push("hang".into());
        let p = spawn_pipes(&argv);
        // Wait briefly for hang channel to be open, then drop the SSH connection
        std::thread::sleep(Duration::from_millis(80));
        ssh_test_server_drop_connection(f.srv.as_ref().unwrap());

        let (_, serr) = communicate(&p, b"");
        assert!(p.has_exited());
        assert_eq!(p.exit_status(), 255);
        let text = String::from_utf8_lossy(&serr);
        assert!(text.contains("lookinfiles relay: connection lost"), "{text}");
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
        let argv = session_argv(&f.target, SshArgv::TTY | SshArgv::NO_MUX);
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
        // Like terminal.c with remote_path: SshArgv::TTY | SshArgv::NO_MUX + command
        let mut argv = session_argv(&f.target, SshArgv::TTY | SshArgv::NO_MUX);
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
        let mut argv = session_argv(&f.target, SshArgv::TTY | SshArgv::NO_MUX);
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
        while glib::MainContext::default().iteration(false) {}
    }

    pub fn session_argv_dispatch() {
        let f = fixture_setup("frank", "pw6");

        // 1. Open link + flags=0 -> relay argv
        let argv = session_argv(&f.target, SshArgv::empty());
        assert_eq!(argv.len(), 4);
        assert_eq!(argv[0], self_exe());
        assert_eq!(argv[1], "--ssh-channel");

        // 2. Terminal flags (SshArgv::TTY | SshArgv::NO_MUX) also use the relay with an open link
        let argv = session_argv(&f.target, SshArgv::TTY | SshArgv::NO_MUX);
        assert_eq!(argv.len(), 4);
        assert_eq!(argv[0], self_exe());
        assert_eq!(argv[1], "--ssh-channel");

        // 3. Missing link -> reports missing and returns ssh argv with
        // BatchMode=yes (for both non-tty and tty)
        MISSING_HITS.set(0);
        ssh_session_on_master_missing(Some(on_missing));
        let other = SshTarget::new(b"no-such-host", Some(b"frank"), 2222, None);
        let argv = session_argv(&other, SshArgv::empty());
        drain_context();
        assert_eq!(MISSING_HITS.get(), 1);
        assert_eq!(argv[0], "ssh");
        assert!(has_arg(&argv, "BatchMode=yes"));

        let argv = session_argv(&other, SshArgv::TTY | SshArgv::NO_MUX);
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
        let argv = session_argv(&f.target, SshArgv::empty());
        assert_eq!(argv[0], "ssh");
        assert!(has_arg(&argv, "BatchMode=yes"));
        let argv = session_argv(&f.target, SshArgv::TTY | SshArgv::NO_MUX);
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

    fn fake_instance_thread(listener: TcpListener, reply: String, frames: Vec<u8>) -> FakeResult {
        let mut fr = FakeResult::default();
        let mut input = BufReader::new(listener.accept().unwrap().0);
        for _ in 0..4 {
            assert!(input.read_line(&mut fr.handshake).unwrap() > 0);
        }
        input.get_mut().write_all(reply.as_bytes()).unwrap();
        if reply.starts_with("OK") {
            loop {
                let mut hdr = [0u8; 5];
                if input.read_exact(&mut hdr).is_err() {
                    break;
                }
                let mut body = vec![0u8; read_be32(&hdr[1..]) as usize];
                assert!(body.len() <= 65536);
                input.read_exact(&mut body).unwrap();
                match hdr[0] {
                    b'E' => break,
                    b'I' => fr.input.extend_from_slice(&body),
                    _ => {}
                }
            }
            let _ = input.get_mut().write_all(&frames); // the helper may leave before the end
        }
        fr
    }

    /// Run the helper with args (port_text None: the fake instance's port)
    /// against reply and frames: the exit status, its output, its errors
    fn run_helper_fake(port_text: Option<&str>, reply: &str, frames: &[u8]) -> (c_int, String, String, FakeResult) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = port_text.map_or_else(|| listener.local_addr().unwrap().port().to_string(), str::to_owned);
        let p =
            spawn_pipes(&[self_exe().into(), "--ssh-channel".into(), port, "9-9".into(), "a b".into(), "c\"d".into()]);
        let th = port_text.is_none().then(|| {
            let (r, fr) = (reply.to_owned(), frames.to_vec());
            std::thread::Builder::new()
                .name("fake-instance".into())
                .spawn(move || fake_instance_thread(listener, r, fr))
                .unwrap()
        });
        let (out, err) = communicate(&p, b"hello");
        let fr = th.map(|t| t.join().unwrap()).unwrap_or_default();
        let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
        (p.exit_status(), text(out), text(err), fr)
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
