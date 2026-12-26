//! ssh_channel: stdout/stderr/exit status, large bidirectional echo, slow
//! reader backpressure isolation across channels, cancellation,
//! worker-thread sync API, and PTY shell resize, against the in-process
//! libssh server (support/ssh_test_server.rs).

use crate::support::Suite;

#[cfg(have_libssh)]
pub const SUITE: Suite = Suite {
    name: "ssh_channel",
    display: false,
    cases: &[
        ("exec_stdout_stderr_exit", t::exec_stdout_stderr_exit),
        ("stdin_echo_large", t::stdin_echo_large),
        ("slow_reader_does_not_stall_peer", t::slow_reader_does_not_stall_peer),
        ("cancel_read", t::cancel_read),
        ("sync_worker_thread", t::sync_worker_thread),
        ("shell_pty_resize", t::shell_pty_resize),
    ],
    ..Suite::BASE
};

#[cfg(not(have_libssh))]
pub const SUITE: Suite = Suite { name: "ssh_channel", display: false, cases: &[], ..Suite::BASE };

#[cfg(have_libssh)]
mod t {
    use crate::support::ssh_test_server::{flood_byte, ssh_test_server_start, ssh_test_server_stop, Srv, FLOOD_TOTAL};
    use crate::support::{cstr, tmp_dir};
    use gtk4::prelude::*;
    use lookin::core::ssh_channel::{ChannelKind, PtySize, SshChannel};
    use lookin::core::ssh_link::*;
    use lookin::core::ssh_session::SshTarget;
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::{mpsc, Arc};
    use std::time::{Duration, Instant};

    const NO: Option<&gio::Cancellable> = None;

    struct Fixture {
        srv: Srv,
        link: SshLink,
        tmp: PathBuf,
    }

    fn iterate() {
        glib::MainContext::default().iteration(true);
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

    fn on_ask_auto(kind: AskKind, _prompt: &str, ask: Option<SshLinkAsk>) {
        if let Some(ask) = ask {
            ask.reply(Some(if kind == AskKind::Confirm { b"yes" } else { b"chan-pw" }));
        }
    }

    fn fixture_new() -> Fixture {
        let tmp = tmp_dir("ssh-chan-XXXXXX");
        let kh = cstr(tmp.join("known_hosts").to_str().unwrap());
        ssh_link_set_test_options(Some(c""), Some(&kh), false, false);
        ssh_link_set_keepalive_ms(0);
        let srv = ssh_test_server_start("tester", Some("chan-pw"));
        let t = SshTarget::new(b"127.0.0.1", Some(b"tester"), srv.port, None);
        let (tx, rx) = mpsc::channel();
        let link = SshLink::connect(&t, Some(Arc::new(on_ask_auto)), move |outcome| tx.send(outcome).unwrap()).unwrap();
        wait(rx).unwrap();
        Fixture { srv, link, tmp }
    }

    fn fixture_free(f: Fixture) {
        f.link.close();
        ssh_test_server_stop(f.srv);
        ssh_link_set_test_options(None, None, true, true);
        let _ = std::process::Command::new("rm").arg("-rf").arg(&f.tmp).status();
    }

    fn open(link: &SshLink, kind: ChannelKind, size: Option<PtySize>) -> SshChannel {
        let (tx, rx) = mpsc::channel();
        link.open_channel_async(kind, size, None, move |ch| tx.send(ch).unwrap());
        wait(rx).unwrap()
    }

    fn open_exec(link: &SshLink, cmd: &str) -> SshChannel {
        open(link, ChannelKind::Exec(cstr(cmd)), None)
    }

    fn exit_of(ch: &SshChannel) -> mpsc::Receiver<Result<i32, glib::Error>> {
        let (tx, rx) = mpsc::channel();
        ch.wait_exit_async(None, move |r| tx.send(r).unwrap());
        rx
    }

    /// A whole stream read asynchronously until its end
    #[derive(Default)]
    struct Drain {
        buf: RefCell<Vec<u8>>,
        done: RefCell<Option<Result<(), glib::Error>>>,
    }

    impl Drain {
        fn start(input: gio::InputStream) -> Rc<Drain> {
            let d = Rc::<Drain>::default();
            d.clone().next(input);
            d
        }

        fn next(self: Rc<Self>, input: gio::InputStream) {
            let from = input.clone();
            input.read_async(vec![0u8; 16384], glib::Priority::DEFAULT, NO, move |res| match res {
                Ok((buf, n)) if n > 0 => {
                    self.buf.borrow_mut().extend_from_slice(&buf[..n]);
                    self.next(from);
                }
                Ok(_) => drop(self.done.replace(Some(Ok(())))),
                Err((_, e)) => drop(self.done.replace(Some(Err(e)))),
            });
        }

        fn wait(&self) -> Vec<u8> {
            while self.done.borrow().is_none() {
                iterate();
            }
            self.done.take().unwrap().unwrap();
            self.buf.take()
        }
    }

    pub fn exec_stdout_stderr_exit() {
        let f = fixture_new();
        // "hello" -> stdout, stderr, exit 0
        let ch = open_exec(&f.link, "hello");
        let (out, err, exit) = (Drain::start(ch.stdout()), Drain::start(ch.stderr()), exit_of(&ch));
        assert_eq!(out.wait(), b"hello stdout\n");
        assert_eq!(err.wait(), b"hello stderr\n");
        assert_eq!(wait(exit).unwrap(), 0);
        assert_eq!(ch.exit_status(), Some(0));
        drop(ch);

        // "exit42" -> stdout "bye", exit 42
        let ch = open_exec(&f.link, "exit42");
        let (out, exit) = (Drain::start(ch.stdout()), exit_of(&ch));
        assert_eq!(out.wait(), b"bye");
        assert_eq!(wait(exit).unwrap(), 42);
        drop(ch);
        fixture_free(f);
    }

    /// Write data then close, asynchronously
    fn write_all(out: gio::OutputStream, data: Vec<u8>) -> Rc<RefCell<Option<Result<(), glib::Error>>>> {
        let done = Rc::<RefCell<Option<Result<(), glib::Error>>>>::default();
        let (d, to) = (done.clone(), out.clone());
        out.write_all_async(data, glib::Priority::DEFAULT, NO, move |res| match res {
            Ok((_, _, None)) => to.close_async(glib::Priority::DEFAULT, NO, move |r| drop(d.replace(Some(r)))),
            Ok((_, _, Some(e))) | Err((_, e)) => drop(d.replace(Some(Err(e)))),
        });
        done
    }

    fn echo(ch: &SshChannel, payload: Vec<u8>) {
        let (sent, back) = (write_all(ch.stdin(), payload.clone()), Drain::start(ch.stdout()));
        while sent.borrow().is_none() {
            iterate();
        }
        sent.take().unwrap().unwrap();
        assert!(back.wait() == payload);
    }

    pub fn stdin_echo_large() {
        let f = fixture_new();
        let ch = open_exec(&f.link, "echo");
        let exit = exit_of(&ch);
        echo(&ch, (0..256 * 1024 + 37).map(|i: usize| ((i * 29 + i / 131) & 0xff) as u8).collect());
        assert_eq!(wait(exit).unwrap(), 0);
        drop(ch);
        fixture_free(f);
    }

    /// Channel A receives 2 MiB while nobody reads it (slow reader); Channel
    /// B echoes 128 KiB and Channel C runs "hello" without stalling. Then
    /// Channel A drains all 2 MiB cleanly.
    pub fn slow_reader_does_not_stall_peer() {
        let f = fixture_new();
        let slow = open_exec(&f.link, "flood");
        // Let the server fill slow's SSH receive window completely
        let until = Instant::now() + Duration::from_millis(150);
        while Instant::now() < until {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }

        // Channel B: 128 KiB round-trip echo must complete cleanly while slow sits unread
        let fast = open_exec(&f.link, "echo");
        echo(&fast, (0..128 * 1024 + 5).map(|i: usize| ((i * 5 + 1) & 0xff) as u8).collect());
        drop(fast);

        // Channel C: "hello" also completes while slow is still unread
        let hello = open_exec(&f.link, "hello");
        assert_eq!(Drain::start(hello.stdout()).wait(), b"hello stdout\n");
        drop(hello);

        // Now drain the slow channel: every byte of the 2 MiB flood must arrive intact
        let all = Drain::start(slow.stdout()).wait();
        assert_eq!(all.len(), FLOOD_TOTAL as usize);
        for i in 0..FLOOD_TOTAL {
            assert_eq!(all[i as usize], flood_byte(i), "byte {i}");
        }
        drop(slow);
        fixture_free(f);
    }

    pub fn cancel_read() {
        let f = fixture_new();
        let ch = open_exec(&f.link, "hang");
        let cancel = gio::Cancellable::new();
        let got: Rc<RefCell<Option<Result<usize, glib::Error>>>> = Rc::default();
        let g = got.clone();
        ch.stdout().read_async(vec![0u8; 32], glib::Priority::DEFAULT, Some(&cancel), move |r| {
            g.replace(Some(r.map(|(_, n)| n).map_err(|(_, e)| e)));
        });
        cancel.cancel();
        while got.borrow().is_none() {
            iterate();
        }
        assert!(got.take().unwrap().unwrap_err().matches(gio::IOErrorEnum::Cancelled));
        drop(ch);

        // Link stays healthy after channel cancellation
        let ch2 = open_exec(&f.link, "hello");
        assert_eq!(Drain::start(ch2.stdout()).wait(), b"hello stdout\n");
        drop(ch2);

        // Cancelled while it opens, or before: the error, no channel
        for before in [true, false] {
            let cancel = gio::Cancellable::new();
            if before {
                cancel.cancel();
            }
            let (tx, rx) = mpsc::channel();
            f.link.open_channel_async(ChannelKind::Exec(c"hang".into()), None, Some(&cancel), move |r| {
                tx.send(r.err()).unwrap()
            });
            cancel.cancel();
            // (it may have opened before the cancellation arrived)
            assert!(wait(rx).map_or(!before, |e| e.matches(gio::IOErrorEnum::Cancelled)));
        }
        fixture_free(f);
    }

    fn worker_sync_main(link: SshLink) {
        let ch = link.open_channel_sync(ChannelKind::Exec(c"echo".into()), None, None).unwrap();
        let msg = b"sync-worker-payload";
        let (written, error) = ch.stdin().write_all(msg, NO).unwrap();
        assert!(error.is_none());
        assert_eq!(written, msg.len());
        ch.stdin().close(NO).unwrap();

        let mut buf = [0u8; 63];
        let (got, error) = ch.stdout().read_all(&mut buf, NO).unwrap();
        assert!(error.is_none());
        assert_eq!(&buf[..got], msg);
        assert_eq!(ch.wait_exit(None).unwrap(), 0);
        // Once it ended: the same status, and no more bytes either way
        assert_eq!(ch.wait_exit(None).unwrap(), 0);
        assert_eq!(ch.stdout().read(&mut buf[..], NO).unwrap(), 0);
        assert!(ch.stdin().write(b"x", NO).is_err());
    }

    pub fn sync_worker_thread() {
        let f = fixture_new();
        let link = f.link.clone();
        let worker =
            std::thread::Builder::new().name("sync-worker".into()).spawn(move || worker_sync_main(link)).unwrap();
        worker.join().unwrap();

        // The main thread is refused, rather than frozen
        let ch = open_exec(&f.link, "hang");
        let main = glib::MainContext::default();
        let guard = main.acquire().unwrap();
        assert!(ch.wait_exit(None).unwrap_err().matches(gio::IOErrorEnum::WouldBlock));
        assert!(ch.stdout().read(&mut [0u8; 4][..], NO).unwrap_err().matches(gio::IOErrorEnum::WouldBlock));
        assert!(f.link.open_channel_sync(ChannelKind::Shell, None, None).is_err());
        drop(guard);
        drop(ch);
        fixture_free(f);
    }

    /// Exactly n bytes of a stream
    fn read_exactly(input: gio::InputStream, n: usize) -> Vec<u8> {
        let got: Rc<RefCell<Option<Vec<u8>>>> = Rc::default();
        let g = got.clone();
        input.read_all_async(vec![0u8; n], glib::Priority::DEFAULT, NO, move |r| {
            let (mut buf, n, error) = r.unwrap();
            assert!(error.is_none());
            buf.truncate(n);
            g.replace(Some(buf));
        });
        while got.borrow().is_none() {
            iterate();
        }
        got.take().unwrap()
    }

    pub fn shell_pty_resize() {
        let f = fixture_new();
        let ch = open(&f.link, ChannelKind::Shell, Some(PtySize { cols: 80, rows: 24 }));
        assert_eq!(read_exactly(ch.stdout(), 10), b"pty:80x24\n");
        ch.resize_pty(PtySize { cols: 120, rows: 40 });
        assert_eq!(read_exactly(ch.stdout(), 14), b"resize:120x40\n");
        ch.force_close();
        drop(ch);
        fixture_free(f);
    }
}
