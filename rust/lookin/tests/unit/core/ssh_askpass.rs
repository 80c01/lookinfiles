//! ssh_askpass: prompts of the helper relayed to the instance over loopback
//! TCP. The helper side runs in a thread, the instance in the main loop.

use crate::support::{cstr, setenv, unsetenv, Suite};
use lookin::core::ssh_askpass::{
    ssh_askpass_address, ssh_askpass_is_helper, ssh_askpass_reply, ssh_askpass_request, ssh_askpass_serve,
    ssh_askpass_stop, Request, SSH_ASKPASS_CONFIRM, SSH_ASKPASS_NOTICE, SSH_ASKPASS_SECRET,
};
use std::cell::RefCell;
use std::ffi::{c_int, CStr, CString};

pub const SUITE: Suite = Suite {
    name: "ssh_askpass",
    display: false,
    // is_helper first: sets variables before any thread
    cases: &[("is_helper", is_helper), ("roundtrip", roundtrip)],
    ..Suite::BASE
};

// core/ssh_askpass.rs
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
                let answer = ssh_askpass_request(a.address.as_bytes(), a.kind, a.prompt.as_bytes());
                a.ok = answer.is_ok();
                a.answer = answer.ok().map(|s| String::from_utf8(s.as_bytes().to_vec()).unwrap());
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

fn on_ask(req: Option<Box<Request>>, kind: c_int, prompt: &CStr) {
    let p = prompt.to_str().ok().map(str::to_string);
    let next = LAST.with_borrow_mut(|l| {
        l.prompt = p;
        l.kind = kind;
        l.request_null = req.is_none();
        l.next_answer
    });
    if let Some(req) = req {
        let n = next.map(cstr);
        ssh_askpass_reply(req, n.as_deref());
    }
}

fn address() -> Option<String> {
    ssh_askpass_address().map(|a| a.into_string().unwrap())
}

fn roundtrip() {
    assert!(ssh_askpass_serve(c"/opt/lookinfiles", Some(std::rc::Rc::new(on_ask))).is_ok());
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

    ssh_askpass_stop();
    assert!(address().is_none());
}

fn is_helper() {
    // The arguments themselves are not looked at: their number is
    let helper = |argc: c_int| ssh_askpass_is_helper(argc);
    unsetenv(SSH_ASKPASS_ENV);
    assert!(!helper(2));
    setenv(SSH_ASKPASS_ENV, "1234:abcd");
    assert!(helper(2));
    assert!(!helper(1));
    unsetenv(SSH_ASKPASS_ENV);
}
