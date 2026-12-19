//! vt_pty: programs run on a pseudo-terminal.

use crate::support::Suite;
use lookin::terminal::vt_pty::{Pty, PtyOutput};
use std::ffi::{c_void, CStr};

#[cfg(not(windows))]
pub const SUITE: Suite = Suite {
    name: "vt_pty",
    display: false,
    cases: &[
        ("missing_program", missing_program),
        ("output_input_and_size", output_input_and_size),
        ("free_hangs_up", free_hangs_up),
    ],
    ..Suite::BASE
};

#[cfg(windows)]
pub const SUITE: Suite = Suite { name: "vt_pty", display: false, cases: &[("missing_program", missing_program)], ..Suite::BASE };

// GSpawnError (glib/gspawn.h)
use gtk4::glib::ffi::G_SPAWN_ERROR_NOENT;

struct Run {
    out: Vec<u8>,
    main_loop: *mut glib::ffi::GMainLoop,
    exited: bool,
}

/// The output appended to the case's Run
fn on_output(run: *mut Run) -> PtyOutput {
    // SAFETY: the Run outlives the pty
    Box::new(move |data: &[u8]| unsafe { (*run).out.extend_from_slice(data) })
}

fn missing_program() {
    let r = Pty::spawn(&[c"no-such-program-lookin"], None, None, true, 80, 24, Box::new(|_: &[u8]| {}));
    let Err(Some(error)) = r else { panic!("no error") };
    let e: *const glib::ffi::GError = glib::translate::ToGlibPtr::to_glib_none(&error).0;
    // SAFETY: the error's fields
    unsafe {
        assert_eq!((*e).domain, glib::ffi::g_spawn_error_quark());
        assert_eq!((*e).code, G_SPAWN_ERROR_NOENT);
    }
}

#[cfg(not(windows))]
unsafe extern "C" fn on_child_exit(pid: glib::ffi::GPid, _status: i32, user_data: *mut c_void) {
    // SAFETY: user_data is the case's Run
    let run = unsafe { &mut *(user_data as *mut Run) };
    unsafe { glib::ffi::g_spawn_close_pid(pid) };
    run.exited = true;
    unsafe { glib::ffi::g_main_loop_quit(run.main_loop) };
}

#[cfg(not(windows))]
unsafe extern "C" fn on_timeout(user_data: *mut c_void) -> glib::ffi::gboolean {
    // SAFETY: user_data is the case's Run
    unsafe { glib::ffi::g_main_loop_quit((*(user_data as *mut Run)).main_loop) };
    glib::ffi::G_SOURCE_CONTINUE // removed by its caller once the wait ends
}

/// Waits for text in the output (or the timeout)
#[cfg(not(windows))]
fn wait_for(run: *const Run, text: &str) -> bool {
    // SAFETY: run is the case's Run, written by on_output on this thread
    let has = || unsafe { String::from_utf8_lossy(&(*run).out).contains(text) };
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !has() && std::time::Instant::now() < end {
        crate::support::iterate(true);
    }
    has()
}

#[cfg(not(windows))]
fn output_input_and_size() {
    // SAFETY: the Run outlives the pty, the watch and the timeout (all
    // ended before it is dropped)
    unsafe {
        let mut run = Box::new(Run { out: Vec::new(), main_loop: glib::ffi::g_main_loop_new(std::ptr::null_mut(), 0), exited: false });
        let rp = &mut *run as *mut Run;
        let a: [&CStr; 3] = [c"sh", c"-c", c"stty size; echo \"term=$TERM\"; read line; echo \"got:$line\""];
        let (pty, pid) = Pty::spawn(&a, Some(c"/"), None, true, 100, 30, on_output(rp)).expect("spawned");
        glib::ffi::g_child_watch_add(pid, Some(on_child_exit), rp.cast());
        assert!(wait_for(rp, "term=xterm-256color"));
        assert!(String::from_utf8_lossy(&(*rp).out).contains("30 100"));
        pty.write(b"hello\r");
        assert!(wait_for(rp, "got:hello"));
        let timeout = glib::ffi::g_timeout_add_seconds(10, Some(on_timeout), rp.cast());
        if !(*rp).exited {
            glib::ffi::g_main_loop_run((*rp).main_loop);
        }
        glib::ffi::g_source_remove(timeout);
        assert!((*rp).exited);
        drop(pty);
        glib::ffi::g_main_loop_unref((*rp).main_loop);
    }
}

#[cfg(not(windows))]
fn free_hangs_up() {
    // SAFETY: as output_input_and_size()
    unsafe {
        let mut run = Box::new(Run { out: Vec::new(), main_loop: glib::ffi::g_main_loop_new(std::ptr::null_mut(), 0), exited: false });
        let rp = &mut *run as *mut Run;
        let (pty, pid) = Pty::spawn(&[c"sh", c"-c", c"echo ready; sleep 30"], None, None, true, 80, 24, on_output(rp))
            .expect("spawned");
        glib::ffi::g_child_watch_add(pid, Some(on_child_exit), rp.cast());
        assert!(wait_for(rp, "ready"));
        drop(pty);
        let timeout = glib::ffi::g_timeout_add_seconds(10, Some(on_timeout), rp.cast());
        glib::ffi::g_main_loop_run((*rp).main_loop);
        glib::ffi::g_source_remove(timeout);
        assert!((*rp).exited);
        glib::ffi::g_main_loop_unref((*rp).main_loop);
    }
}
