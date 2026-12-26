//! vt_pty: programs run on a pseudo-terminal.

#[cfg(not(windows))]
use crate::support::wait_for;
use crate::support::Suite;
use gtk4::glib::ffi::G_SPAWN_ERROR_NOENT;
use lookin::terminal::vt_pty::Pty;
#[cfg(not(windows))]
use lookin::terminal::vt_pty::{close_pid, PtyOutput};
#[cfg(not(windows))]
use std::{
    cell::{Cell, RefCell},
    ffi::CStr,
    rc::Rc,
    time::Duration,
};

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
pub const SUITE: Suite =
    Suite { name: "vt_pty", display: false, cases: &[("missing_program", missing_program)], ..Suite::BASE };

/// What the program wrote
#[cfg(not(windows))]
type Output = Rc<RefCell<Vec<u8>>>;

/// The output appended to out
#[cfg(not(windows))]
fn on_output(out: &Output) -> PtyOutput {
    let out = out.clone();
    Box::new(move |data: &[u8]| out.borrow_mut().extend_from_slice(data))
}

fn missing_program() {
    let r = Pty::spawn(&[c"no-such-program-lookin"], None, None, true, 80, 24, Box::new(|_: &[u8]| {}));
    let Err(Some(error)) = r else { panic!("no error") };
    assert_eq!(error.domain().as_str(), "g-exec-error-quark");
    assert_eq!(error.code(), G_SPAWN_ERROR_NOENT);
}

/// Set once the program ended
#[cfg(not(windows))]
fn watch_exit(pid: glib::Pid) -> Rc<Cell<bool>> {
    let exited = Rc::new(Cell::new(false));
    let seen = exited.clone();
    glib::child_watch_add_local(pid, move |pid, _status| {
        close_pid(pid.0);
        seen.set(true);
    });
    exited
}

#[cfg(not(windows))]
fn text(out: &Output) -> String {
    String::from_utf8_lossy(&out.borrow()).into_owned()
}

/// Waits for text in the output (or the timeout)
#[cfg(not(windows))]
fn wait_text(out: &Output, want: &str) -> bool {
    wait_for(Duration::from_secs(10), || text(out).contains(want))
}

#[cfg(not(windows))]
fn output_input_and_size() {
    let out = Output::default();
    let a: [&CStr; 3] = [c"sh", c"-c", c"stty size; echo \"term=$TERM\"; read line; echo \"got:$line\""];
    let (pty, pid) = Pty::spawn(&a, Some(c"/"), None, true, 100, 30, on_output(&out)).expect("spawned");
    let exited = watch_exit(glib::Pid(pid));
    assert!(wait_text(&out, "term=xterm-256color"));
    assert!(text(&out).contains("30 100"));
    pty.write(b"hello\r");
    assert!(wait_text(&out, "got:hello"));
    assert!(wait_for(Duration::from_secs(10), || exited.get()));
}

#[cfg(not(windows))]
fn free_hangs_up() {
    let out = Output::default();
    let argv = [c"sh", c"-c", c"echo ready; sleep 30"];
    let (pty, pid) = Pty::spawn(&argv, None, None, true, 80, 24, on_output(&out)).expect("spawned");
    let exited = watch_exit(glib::Pid(pid));
    assert!(wait_text(&out, "ready"));
    drop(pty);
    assert!(wait_for(Duration::from_secs(10), || exited.get()));
}
