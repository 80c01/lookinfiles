//! ssh_askpass: prompts of the helper relayed to the instance over loopback
//! TCP. The helper side runs in a thread, the instance in the main loop.

use crate::support::{borrowed, cstr, owned, setenv, unsetenv, Suite};
use lookin::core::ssh_askpass::{
    ssh_askpass_address, ssh_askpass_is_helper, ssh_askpass_reply, ssh_askpass_request, ssh_askpass_serve, ssh_askpass_stop, Request,
    SSH_ASKPASS_CONFIRM, SSH_ASKPASS_NOTICE, SSH_ASKPASS_SECRET,
};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CString};

pub const SUITE: Suite = Suite {
    name: "ssh_askpass",
    display: false,
    // is_helper first: sets variables before any thread
    cases: &[("is_helper", is_helper), ("roundtrip", roundtrip)],
    ..Suite::BASE
};

// src/core/ssh_askpass.h
const SSH_ASKPASS_ENV: &str = "LOOKINFILES_ASKPASS";

struct Ask {
    address: CString,
    kind: c_int,
    prompt: CString,
    ok: bool,
    answer: Option<String>,
    main_loop: *mut glib::ffi::GMainLoop,
}

struct SendPtr(*mut Ask);
// SAFETY: the Ask outlives the thread (run() joins it); the main loop only
// waits while the thread writes it
unsafe impl Send for SendPtr {}

/// Run a request against the instance; the answer is what the ask function gives
fn run(a: &mut Ask) {
    // SAFETY: a main loop of our own, quit from the thread (thread-safe)
    unsafe {
        a.main_loop = glib::ffi::g_main_loop_new(std::ptr::null_mut(), 0);
        let p = SendPtr(a as *mut Ask);
        let th = std::thread::Builder::new()
            .name("askpass-helper".into())
            .spawn(move || {
                let p = p;
                let a = &mut *p.0;
                let mut answer: *mut c_char = std::ptr::null_mut();
                a.ok = ssh_askpass_request(a.address.as_ptr(), a.kind, a.prompt.as_ptr(), &mut answer, std::ptr::null_mut()) != 0;
                a.answer = owned(answer);
                glib::ffi::g_main_loop_quit(a.main_loop); // thread-safe
            })
            .unwrap();
        glib::ffi::g_main_loop_run(a.main_loop);
        th.join().unwrap();
        glib::ffi::g_main_loop_unref(a.main_loop);
    }
}

#[derive(Default)]
struct Last {
    next_answer: Option<&'static str>, // None: cancel
    prompt: Option<String>,
    kind: c_int,
    request_null: bool,
}

thread_local! {
    static LAST: RefCell<Last> = RefCell::new(Last::default());
}

unsafe extern "C" fn on_ask(req: *mut Request, kind: c_int, prompt: *const c_char, _data: *mut c_void) {
    // SAFETY: the prompt is a C string for the call
    let p = unsafe { borrowed(prompt) }.map(str::to_string);
    let next = LAST.with_borrow_mut(|l| {
        l.prompt = p;
        l.kind = kind;
        l.request_null = req.is_null();
        l.next_answer
    });
    if !req.is_null() {
        let n = next.map(cstr);
        // SAFETY: the request of the call; NULL or a C string
        unsafe { ssh_askpass_reply(req, n.as_ref().map_or(std::ptr::null(), |n| n.as_ptr())) };
    }
}

fn address() -> Option<String> {
    // SAFETY: the module's string, read at once
    unsafe { borrowed(ssh_askpass_address()) }.map(str::to_string)
}

fn roundtrip() {
    // SAFETY: a C string, a callback of this suite
    assert!(unsafe { ssh_askpass_serve(c"/opt/lookinfiles".as_ptr(), Some(on_ask), std::ptr::null_mut(), std::ptr::null_mut()) } != 0);
    let addr = address();
    assert!(addr.is_some());
    let addr = addr.unwrap();
    assert!(addr.contains(':'));

    let mut a = Ask {
        address: cstr(&addr),
        kind: SSH_ASKPASS_SECRET,
        prompt: cstr("(me@srv) Password: «é»"),
        ok: false,
        answer: None,
        main_loop: std::ptr::null_mut(),
    };
    LAST.with_borrow_mut(|l| l.next_answer = Some("pa ss\\word é"));
    run(&mut a);
    assert!(a.ok);
    assert_eq!(a.answer.as_deref(), Some("pa ss\\word é"));
    assert_eq!(LAST.with_borrow(|l| l.prompt.clone()).as_deref(), Some("(me@srv) Password: «é»"));
    assert_eq!(LAST.with_borrow(|l| l.kind), SSH_ASKPASS_SECRET);
    a.answer = None;

    // Cancelled
    LAST.with_borrow_mut(|l| l.next_answer = None);
    a.kind = SSH_ASKPASS_CONFIRM;
    run(&mut a);
    assert!(!a.ok);
    assert!(a.answer.is_none());
    assert_eq!(LAST.with_borrow(|l| l.kind), SSH_ASKPASS_CONFIRM);

    // A notice is answered at once
    a.kind = SSH_ASKPASS_NOTICE;
    a.prompt = cstr("Confirm user presence");
    run(&mut a);
    assert!(a.ok);
    assert!(LAST.with_borrow(|l| l.request_null));
    a.answer = None;

    // A wrong token gets nothing, and the ask function is not called
    LAST.with_borrow_mut(|l| l.prompt = None);
    let port = &addr[..addr.find(':').unwrap()];
    a.address = cstr(&format!("{port}:0000"));
    a.kind = SSH_ASKPASS_SECRET;
    LAST.with_borrow_mut(|l| l.next_answer = Some("secret"));
    run(&mut a);
    assert!(!a.ok);
    assert!(LAST.with_borrow(|l| l.prompt.is_none()));

    // SAFETY: the server of this case
    unsafe { ssh_askpass_stop() };
    assert!(address().is_none());
}

fn is_helper() {
    let (a0, a1) = (cstr("lookinfiles"), cstr("Password:"));
    let mut args = [a0.as_ptr() as *mut c_char, a1.as_ptr() as *mut c_char, std::ptr::null_mut()];
    // SAFETY: argc items of argv
    let helper = |argc: c_int, args: &mut [*mut c_char; 3]| unsafe { ssh_askpass_is_helper(argc, args.as_mut_ptr()) != 0 };
    unsetenv(SSH_ASKPASS_ENV);
    assert!(!helper(2, &mut args));
    setenv(SSH_ASKPASS_ENV, "1234:abcd");
    assert!(helper(2, &mut args));
    assert!(!helper(1, &mut args));
    unsetenv(SSH_ASKPASS_ENV);
}
