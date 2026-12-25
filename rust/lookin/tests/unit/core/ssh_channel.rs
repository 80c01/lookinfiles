//! ssh_channel: stdout/stderr/exit status, large bidirectional echo, slow
//! reader backpressure isolation across channels, cancellation,
//! worker-thread sync API, and PTY shell resize, against the in-process
//! libssh server (support/ssh_test_server.rs).

#![allow(clippy::missing_transmute_annotations, clippy::while_immutable_condition)] // set by the C callbacks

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
    use gio::ffi as gi;
    use glib::ffi as gl;
    use glib::gobject_ffi as go;
    use lookin::core::ssh_channel::*;
    use lookin::core::ssh_link::*;
    use lookin::core::ssh_session::SshTarget;
    use std::ffi::{c_char, c_int, c_void, CStr};
    use std::path::PathBuf;
    use std::ptr::{null, null_mut};
    use std::time::{Duration, Instant};

    // SshLinkAskKind (src/core/ssh_link.h)
    const SSH_LINK_ASK_CONFIRM: c_int = 1;
    const SSH_LINK_ASK_NOTICE: c_int = 2;
    // SshChannelKind (src/core/ssh_channel.h)
    const SSH_CHANNEL_KIND_EXEC: c_int = 0;
    const SSH_CHANNEL_KIND_SHELL: c_int = 2;
    // GIOErrorEnum (gio/gioenums.h)
    use gtk4::gio::ffi::G_IO_ERROR_CANCELLED;

    struct Fixture {
        srv: Srv,
        link: *mut SshLink,
        tmp: PathBuf,
    }

    unsafe extern "C" fn on_ask_auto(ask: *mut SshLinkAsk, kind: c_int, _prompt: *const c_char, _data: *mut c_void) {
        if kind == SSH_LINK_ASK_NOTICE {
            return;
        }
        // SAFETY: a pending question
        unsafe {
            ssh_link_reply(ask, if kind == SSH_LINK_ASK_CONFIRM { c"yes".as_ptr() } else { c"chan-pw".as_ptr() })
        };
    }

    struct ReadyWait {
        done: bool,
        ok: bool,
        main_loop: *mut gl::GMainLoop,
    }

    unsafe extern "C" fn on_ready_auto(_link: *mut SshLink, ok: c_int, _err: *const c_char, data: *mut c_void) {
        // SAFETY: the ReadyWait of fixture_new()
        unsafe {
            let w = &mut *(data as *mut ReadyWait);
            w.done = true;
            w.ok = ok != 0;
            gl::g_main_loop_quit(w.main_loop);
        }
    }

    pub unsafe extern "C" fn on_done(_src: *mut go::GObject, res: *mut gi::GAsyncResult, data: *mut c_void) {
        // SAFETY: data is a result slot
        unsafe { *(data as *mut *mut c_void) = go::g_object_ref(res.cast()).cast() };
    }

    fn done() -> gi::GAsyncReadyCallback {
        Some(on_done)
    }

    /// The same callback for the module's own signatures
    fn done_c() -> Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void)> {
        // SAFETY: the same C ABI, pointer arguments only
        Some(unsafe {
            std::mem::transmute::<unsafe extern "C" fn(*mut go::GObject, *mut gi::GAsyncResult, *mut c_void), _>(
                on_done,
            )
        })
    }

    /// The result the callback puts in slot (the slot is read afresh each
    /// time: the callback writes it behind Rust's back)
    fn wait_res(slot: *mut *mut c_void) -> *mut c_void {
        // SAFETY: slot is a live result slot of the caller, written by the
        // callback on this thread only
        unsafe {
            while std::ptr::read_volatile(slot).is_null() {
                crate::support::iterate(true);
            }
            std::ptr::replace(slot, null_mut())
        }
    }

    fn iterate() {
        // SAFETY: the default context, main thread
        crate::support::iterate(true);
    }

    fn assert_no_error(err: *mut gl::GError) {
        if !err.is_null() {
            // SAFETY: a GError
            panic!("unexpected error: {:?}", unsafe { CStr::from_ptr((*err).message) });
        }
    }

    fn fixture_new() -> Fixture {
        let tmp = tmp_dir("ssh-chan-XXXXXX");
        let kh = cstr(tmp.join("known_hosts").to_str().unwrap());
        // SAFETY: C strings, copied
        unsafe {
            ssh_link_set_test_options(c"".as_ptr(), kh.as_ptr(), 0, 0);
        }
        ssh_link_set_keepalive_ms(0);
        let srv = ssh_test_server_start("tester", Some("chan-pw"));
        let t = SshTarget::new(b"127.0.0.1", Some(b"tester"), srv.port, None);
        // SAFETY: the target and wait live through the loop
        unsafe {
            let mut w = ReadyWait { done: false, ok: false, main_loop: gl::g_main_loop_new(null_mut(), 0) };
            let link = ssh_link_connect(
                &t,
                Some(on_ask_auto),
                null_mut(),
                Some(on_ready_auto),
                (&mut w as *mut ReadyWait).cast(),
            );
            while !w.done {
                gl::g_main_loop_run(w.main_loop);
            }
            gl::g_main_loop_unref(w.main_loop);
            assert!(w.ok);
            Fixture { srv, link, tmp }
        }
    }

    fn fixture_free(f: Fixture) {
        // SAFETY: the fixture's link
        unsafe {
            ssh_link_close(f.link);
            ssh_link_unref(f.link);
        }
        ssh_test_server_stop(f.srv);
        // SAFETY: NULL resets the options
        unsafe { ssh_link_set_test_options(null(), null(), 1, 1) };
        let _ = std::process::Command::new("rm").arg("-rf").arg(&f.tmp).status();
    }

    unsafe fn open_exec(link: *mut SshLink, cmd: &str) -> *mut SshChannel {
        unsafe {
            let mut slot: *mut c_void = null_mut();
            let c = cstr(cmd);
            ssh_link_open_channel_async(
                link,
                SSH_CHANNEL_KIND_EXEC,
                c.as_ptr(),
                0,
                0,
                null_mut(),
                done_c(),
                (&mut slot as *mut *mut c_void).cast(),
            );
            let r = wait_res(&mut slot);
            let mut err: *mut gl::GError = null_mut();
            let ch = ssh_link_open_channel_finish(link, r, (&mut err as *mut *mut gl::GError).cast());
            go::g_object_unref(r.cast());
            assert_no_error(err);
            assert!(!ch.is_null());
            ch
        }
    }

    unsafe fn input(ch: *mut SshChannel) -> *mut gi::GInputStream {
        unsafe { gi::g_io_stream_get_input_stream(ch.cast()) }
    }

    unsafe fn output(ch: *mut SshChannel) -> *mut gi::GOutputStream {
        unsafe { gi::g_io_stream_get_output_stream(ch.cast()) }
    }

    /// Read an entire GInputStream asynchronously until EOF
    struct DrainState {
        input: *mut gi::GInputStream,
        buf: Vec<u8>,
        chunk: [u8; 16384],
        done: bool,
        err: *mut gl::GError,
    }

    fn drain(input: *mut gi::GInputStream) -> Box<DrainState> {
        Box::new(DrainState { input, buf: Vec::new(), chunk: [0; 16384], done: false, err: null_mut() })
    }

    unsafe extern "C" fn on_drain_chunk(src: *mut go::GObject, res: *mut gi::GAsyncResult, data: *mut c_void) {
        // SAFETY: the boxed DrainState, alive until done
        unsafe {
            let d = &mut *(data as *mut DrainState);
            let n = gi::g_input_stream_read_finish(src.cast(), res, &mut d.err);
            if n > 0 {
                d.buf.extend_from_slice(&d.chunk[..n as usize]);
                drain_next(d);
            } else {
                d.done = true;
            }
        }
    }

    unsafe fn drain_next(d: &mut DrainState) {
        unsafe {
            gi::g_input_stream_read_async(
                d.input,
                d.chunk.as_mut_ptr().cast(),
                d.chunk.len(),
                gl::G_PRIORITY_DEFAULT,
                null_mut(),
                Some(on_drain_chunk),
                (d as *mut DrainState).cast(),
            );
        }
    }

    pub fn exec_stdout_stderr_exit() {
        let f = fixture_new();
        // SAFETY: the channels and streams of the case; the states boxed
        unsafe {
            // "hello" -> stdout, stderr, exit 0
            let ch = open_exec(f.link, "hello");
            let mut out = drain(input(ch));
            let mut err_d = drain(ssh_channel_get_stderr(ch).cast());
            let mut exit_slot: *mut c_void = null_mut();
            drain_next(&mut out);
            drain_next(&mut err_d);
            ssh_channel_wait_exit_async(ch, null_mut(), done_c(), (&mut exit_slot as *mut *mut c_void).cast());
            while !out.done || !err_d.done || exit_slot.is_null() {
                iterate();
            }
            assert_no_error(out.err);
            assert_no_error(err_d.err);
            assert_eq!(out.buf, b"hello stdout\n");
            assert_eq!(err_d.buf, b"hello stderr\n");
            let mut err: *mut gl::GError = null_mut();
            let status = ssh_channel_wait_exit_finish(ch, exit_slot, (&mut err as *mut *mut gl::GError).cast());
            go::g_object_unref(exit_slot.cast());
            assert_no_error(err);
            assert_eq!(status, 0);
            let mut st2: c_int = -1;
            assert!(ssh_channel_exit_status(ch, &mut st2) != 0);
            assert_eq!(st2, 0);
            go::g_object_unref(ch.cast());

            // "exit42" -> stdout "bye", exit 42
            let ch = open_exec(f.link, "exit42");
            let mut out2 = drain(input(ch));
            let mut exit_slot: *mut c_void = null_mut();
            drain_next(&mut out2);
            ssh_channel_wait_exit_async(ch, null_mut(), done_c(), (&mut exit_slot as *mut *mut c_void).cast());
            while !out2.done || exit_slot.is_null() {
                iterate();
            }
            assert_no_error(out2.err);
            assert_eq!(out2.buf, b"bye");
            let status = ssh_channel_wait_exit_finish(ch, exit_slot, (&mut err as *mut *mut gl::GError).cast());
            go::g_object_unref(exit_slot.cast());
            assert_no_error(err);
            assert_eq!(status, 42);
            go::g_object_unref(ch.cast());
        }
        fixture_free(f);
    }

    struct WriteAllState {
        out: *mut gi::GOutputStream,
        data: Vec<u8>,
        off: usize,
        done: bool,
        err: *mut gl::GError,
    }

    unsafe extern "C" fn on_close_stdin(src: *mut go::GObject, res: *mut gi::GAsyncResult, data: *mut c_void) {
        // SAFETY: the boxed WriteAllState
        unsafe {
            let w = &mut *(data as *mut WriteAllState);
            gi::g_output_stream_close_finish(src.cast(), res, &mut w.err);
            w.done = true;
        }
    }

    unsafe extern "C" fn on_write_chunk(src: *mut go::GObject, res: *mut gi::GAsyncResult, data: *mut c_void) {
        // SAFETY: the boxed WriteAllState
        unsafe {
            let w = &mut *(data as *mut WriteAllState);
            let n = gi::g_output_stream_write_finish(src.cast(), res, &mut w.err);
            if n < 0 {
                w.done = true;
                return;
            }
            w.off += n as usize;
            write_next(w);
        }
    }

    unsafe fn write_next(w: &mut WriteAllState) {
        unsafe {
            let me = (w as *mut WriteAllState).cast();
            if w.off >= w.data.len() {
                gi::g_output_stream_close_async(w.out, gl::G_PRIORITY_DEFAULT, null_mut(), Some(on_close_stdin), me);
                return;
            }
            gi::g_output_stream_write_async(
                w.out,
                w.data[w.off..].as_ptr().cast_mut().cast(),
                w.data.len() - w.off,
                gl::G_PRIORITY_DEFAULT,
                null_mut(),
                Some(on_write_chunk),
                me,
            );
        }
    }

    fn write_all(out: *mut gi::GOutputStream, data: Vec<u8>) -> Box<WriteAllState> {
        Box::new(WriteAllState { out, data, off: 0, done: false, err: null_mut() })
    }

    pub fn stdin_echo_large() {
        let f = fixture_new();
        // SAFETY: as above
        unsafe {
            let ch = open_exec(f.link, "echo");
            let total = 256 * 1024 + 37;
            let payload: Vec<u8> = (0..total).map(|i: usize| ((i * 29 + i / 131) & 0xff) as u8).collect();
            let mut wr = write_all(output(ch), payload.clone());
            let mut rd = drain(input(ch));
            let mut exit_slot: *mut c_void = null_mut();
            write_next(&mut wr);
            drain_next(&mut rd);
            ssh_channel_wait_exit_async(ch, null_mut(), done_c(), (&mut exit_slot as *mut *mut c_void).cast());
            while !wr.done || !rd.done || exit_slot.is_null() {
                iterate();
            }
            assert_no_error(wr.err);
            assert_no_error(rd.err);
            assert!(rd.buf == payload);
            let mut err: *mut gl::GError = null_mut();
            let status = ssh_channel_wait_exit_finish(ch, exit_slot, (&mut err as *mut *mut gl::GError).cast());
            go::g_object_unref(exit_slot.cast());
            assert_no_error(err);
            assert_eq!(status, 0);
            go::g_object_unref(ch.cast());
        }
        fixture_free(f);
    }

    /// Channel A receives 2 MiB while nobody reads it (slow reader); Channel
    /// B echoes 128 KiB and Channel C runs "hello" without stalling. Then
    /// Channel A drains all 2 MiB cleanly.
    pub fn slow_reader_does_not_stall_peer() {
        let f = fixture_new();
        // SAFETY: as above
        unsafe {
            let slow = open_exec(f.link, "flood");
            // Let the server fill slow's SSH receive window completely
            let until = Instant::now() + Duration::from_millis(150);
            while Instant::now() < until {
                crate::support::iterate(false);
                std::thread::sleep(Duration::from_millis(5));
            }

            // Channel B: 128 KiB round-trip echo must complete cleanly while slow sits unread
            let fast = open_exec(f.link, "echo");
            let fast_len = 128 * 1024 + 5;
            let fast_data: Vec<u8> = (0..fast_len).map(|i: usize| ((i * 5 + 1) & 0xff) as u8).collect();
            let mut wr = write_all(output(fast), fast_data.clone());
            let mut rd = drain(input(fast));
            write_next(&mut wr);
            drain_next(&mut rd);
            while !wr.done || !rd.done {
                iterate();
            }
            assert_no_error(wr.err);
            assert_no_error(rd.err);
            assert!(rd.buf == fast_data);
            go::g_object_unref(fast.cast());

            // Channel C: "hello" also completes while slow is still unread
            let hello = open_exec(f.link, "hello");
            let mut hrd = drain(input(hello));
            drain_next(&mut hrd);
            while !hrd.done {
                iterate();
            }
            assert_no_error(hrd.err);
            assert_eq!(hrd.buf, b"hello stdout\n");
            go::g_object_unref(hello.cast());

            // Now drain the slow channel: every byte of the 2 MiB flood must arrive intact
            let mut srd = drain(input(slow));
            drain_next(&mut srd);
            while !srd.done {
                iterate();
            }
            assert_no_error(srd.err);
            assert_eq!(srd.buf.len(), FLOOD_TOTAL as usize);
            for i in 0..FLOOD_TOTAL {
                assert_eq!(srd.buf[i as usize], flood_byte(i), "byte {i}");
            }
            go::g_object_unref(slow.cast());
        }
        fixture_free(f);
    }

    pub fn cancel_read() {
        let f = fixture_new();
        // SAFETY: as above
        unsafe {
            let ch = open_exec(f.link, "hang");
            let cancel = gi::g_cancellable_new();
            let mut buf = [0u8; 32];
            let mut slot: *mut c_void = null_mut();
            gi::g_input_stream_read_async(
                input(ch),
                buf.as_mut_ptr().cast(),
                buf.len(),
                gl::G_PRIORITY_DEFAULT,
                cancel,
                done(),
                (&mut slot as *mut *mut c_void).cast(),
            );
            gi::g_cancellable_cancel(cancel);
            let r = wait_res(&mut slot);
            let mut err: *mut gl::GError = null_mut();
            let n = gi::g_input_stream_read_finish(input(ch), r.cast(), &mut err);
            go::g_object_unref(r.cast());
            assert_eq!(n, -1);
            assert!(!err.is_null());
            assert_eq!((*err).domain, gi::g_io_error_quark());
            assert_eq!((*err).code, G_IO_ERROR_CANCELLED);
            gl::g_error_free(err);
            go::g_object_unref(cancel.cast());
            go::g_object_unref(ch.cast());

            // Link stays healthy after channel cancellation
            let ch2 = open_exec(f.link, "hello");
            let mut rd = drain(input(ch2));
            drain_next(&mut rd);
            while !rd.done {
                iterate();
            }
            assert_no_error(rd.err);
            assert_eq!(rd.buf, b"hello stdout\n");
            go::g_object_unref(ch2.cast());
        }
        fixture_free(f);
    }

    struct LinkPtr(*mut SshLink);
    // SAFETY: the link's sync API is made for worker threads
    unsafe impl Send for LinkPtr {}

    fn worker_sync_main(link: LinkPtr) {
        let link = link.0;
        // SAFETY: the sync API on a worker thread; the channel is ours
        unsafe {
            let mut err: *mut gl::GError = null_mut();
            let ch = ssh_link_open_channel_sync(
                link,
                SSH_CHANNEL_KIND_EXEC,
                c"echo".as_ptr(),
                0,
                0,
                null_mut(),
                (&mut err as *mut *mut gl::GError).cast(),
            );
            assert_no_error(err);
            assert!(!ch.is_null());

            let msg = b"sync-worker-payload";
            let mut written: usize = 0;
            let ok = gi::g_output_stream_write_all(
                output(ch),
                msg.as_ptr().cast_mut().cast(),
                msg.len(),
                &mut written,
                null_mut(),
                &mut err,
            );
            assert_no_error(err);
            assert!(ok != 0);
            assert_eq!(written, msg.len());
            let ok = gi::g_output_stream_close(output(ch), null_mut(), &mut err);
            assert_no_error(err);
            assert!(ok != 0);

            let mut buf = [0u8; 64];
            let mut got: usize = 0;
            let ok = gi::g_input_stream_read_all(
                input(ch),
                buf.as_mut_ptr().cast(),
                buf.len() - 1,
                &mut got,
                null_mut(),
                &mut err,
            );
            assert_no_error(err);
            assert!(ok != 0);
            assert_eq!(got, msg.len());
            assert_eq!(CStr::from_ptr(buf.as_ptr().cast()).to_bytes(), msg);

            let mut status: c_int = -1;
            let ok = ssh_channel_wait_exit_sync(ch, null_mut(), &mut status, (&mut err as *mut *mut gl::GError).cast());
            assert_no_error(err);
            assert!(ok != 0);
            assert_eq!(status, 0);
            go::g_object_unref(ch.cast());
        }
    }

    pub fn sync_worker_thread() {
        let f = fixture_new();
        let link = LinkPtr(f.link);
        let worker =
            std::thread::Builder::new().name("sync-worker".into()).spawn(move || worker_sync_main(link)).unwrap();
        worker.join().unwrap();
        fixture_free(f);
    }

    pub fn shell_pty_resize() {
        let f = fixture_new();
        // SAFETY: as above
        unsafe {
            let mut slot: *mut c_void = null_mut();
            ssh_link_open_channel_async(
                f.link,
                SSH_CHANNEL_KIND_SHELL,
                c"xterm-256color".as_ptr(),
                80,
                24,
                null_mut(),
                done_c(),
                (&mut slot as *mut *mut c_void).cast(),
            );
            let r = wait_res(&mut slot);
            let mut err: *mut gl::GError = null_mut();
            let ch = ssh_link_open_channel_finish(f.link, r, (&mut err as *mut *mut gl::GError).cast());
            go::g_object_unref(r.cast());
            assert_no_error(err);

            let mut buf = [0u8; 64];
            gi::g_input_stream_read_all_async(
                input(ch),
                buf.as_mut_ptr().cast(),
                10,
                gl::G_PRIORITY_DEFAULT,
                null_mut(),
                done(),
                (&mut slot as *mut *mut c_void).cast(),
            );
            let r = wait_res(&mut slot);
            let mut n: usize = 0;
            assert!(gi::g_input_stream_read_all_finish(input(ch), r.cast(), &mut n, &mut err) != 0);
            go::g_object_unref(r.cast());
            assert_no_error(err);
            assert_eq!(CStr::from_ptr(buf.as_ptr().cast()).to_bytes(), b"pty:80x24\n");

            ssh_channel_resize_pty(ch, 120, 40);
            buf = [0u8; 64];
            gi::g_input_stream_read_all_async(
                input(ch),
                buf.as_mut_ptr().cast(),
                14,
                gl::G_PRIORITY_DEFAULT,
                null_mut(),
                done(),
                (&mut slot as *mut *mut c_void).cast(),
            );
            let r = wait_res(&mut slot);
            assert!(gi::g_input_stream_read_all_finish(input(ch), r.cast(), &mut n, &mut err) != 0);
            go::g_object_unref(r.cast());
            assert_no_error(err);
            assert_eq!(CStr::from_ptr(buf.as_ptr().cast()).to_bytes(), b"resize:120x40\n");

            ssh_channel_force_close(ch);
            go::g_object_unref(ch.cast());
        }
        fixture_free(f);
    }
}
