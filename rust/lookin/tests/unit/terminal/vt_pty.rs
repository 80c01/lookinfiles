//! vt_pty: programs run on a pseudo-terminal.

use crate::support::Suite;
use glib::ffi::{g_error_free, GError};
use lookin::terminal::vt_pty::{vt_pty_free, vt_pty_spawn, vt_pty_write};
use std::ffi::{c_char, c_void, CString};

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

unsafe extern "C" fn on_output(data: *const c_char, len: usize, user_data: *mut c_void) {
    // SAFETY: user_data is the case's Run, data holds len bytes
    let run = unsafe { &mut *(user_data as *mut Run) };
    run.out.extend_from_slice(unsafe { std::slice::from_raw_parts(data as *const u8, len) });
}

/// argv as a NULL-terminated array of C strings (kept with it)
fn argv(items: &[&str]) -> (Vec<CString>, Vec<*mut c_char>) {
    let strings: Vec<CString> = items.iter().map(|s| crate::support::cstr(s)).collect();
    let mut ptrs: Vec<*mut c_char> = strings.iter().map(|s| s.as_ptr() as *mut c_char).collect();
    ptrs.push(std::ptr::null_mut());
    (strings, ptrs)
}

fn missing_program() {
    let (_s, mut a) = argv(&["no-such-program-lookin"]);
    let mut error: *mut GError = std::ptr::null_mut();
    let mut pid = 0;
    // SAFETY: argv NULL-terminated; outputs valid
    unsafe {
        let pty = vt_pty_spawn(
            a.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            1,
            80,
            24,
            Some(on_output),
            std::ptr::null_mut(),
            &mut pid,
            &mut error as *mut *mut GError as *mut *mut c_void,
        );
        assert!(pty.is_null());
        assert!(!error.is_null());
        assert_eq!((*error).domain, glib::ffi::g_spawn_error_quark());
        assert_eq!((*error).code, G_SPAWN_ERROR_NOENT);
        g_error_free(error);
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
    glib::ffi::G_SOURCE_REMOVE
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
        let (_s, mut a) = argv(&["sh", "-c", "stty size; echo \"term=$TERM\"; read line; echo \"got:$line\""]);
        let mut error: *mut GError = std::ptr::null_mut();
        let mut pid = 0;
        let pty = vt_pty_spawn(
            a.as_mut_ptr(),
            c"/".as_ptr(),
            std::ptr::null_mut(),
            1,
            100,
            30,
            Some(on_output),
            rp.cast(),
            &mut pid,
            &mut error as *mut *mut GError as *mut *mut c_void,
        );
        assert!(error.is_null());
        assert!(!pty.is_null());
        glib::ffi::g_child_watch_add(pid, Some(on_child_exit), rp.cast());
        assert!(wait_for(rp, "term=xterm-256color"));
        assert!(String::from_utf8_lossy(&(*rp).out).contains("30 100"));
        vt_pty_write(pty, c"hello\r".as_ptr(), 6);
        assert!(wait_for(rp, "got:hello"));
        let timeout = glib::ffi::g_timeout_add_seconds(10, Some(on_timeout), rp.cast());
        if !(*rp).exited {
            glib::ffi::g_main_loop_run((*rp).main_loop);
        }
        glib::ffi::g_source_remove(timeout);
        assert!((*rp).exited);
        vt_pty_free(pty);
        glib::ffi::g_main_loop_unref((*rp).main_loop);
    }
}

#[cfg(not(windows))]
fn free_hangs_up() {
    // SAFETY: as output_input_and_size()
    unsafe {
        let mut run = Box::new(Run { out: Vec::new(), main_loop: glib::ffi::g_main_loop_new(std::ptr::null_mut(), 0), exited: false });
        let rp = &mut *run as *mut Run;
        let (_s, mut a) = argv(&["sh", "-c", "echo ready; sleep 30"]);
        let mut pid = 0;
        let pty = vt_pty_spawn(
            a.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            1,
            80,
            24,
            Some(on_output),
            rp.cast(),
            &mut pid,
            std::ptr::null_mut(),
        );
        assert!(!pty.is_null());
        glib::ffi::g_child_watch_add(pid, Some(on_child_exit), rp.cast());
        assert!(wait_for(rp, "ready"));
        vt_pty_free(pty);
        let timeout = glib::ffi::g_timeout_add_seconds(10, Some(on_timeout), rp.cast());
        glib::ffi::g_main_loop_run((*rp).main_loop);
        glib::ffi::g_source_remove(timeout);
        assert!((*rp).exited);
        glib::ffi::g_main_loop_unref((*rp).main_loop);
    }
}
