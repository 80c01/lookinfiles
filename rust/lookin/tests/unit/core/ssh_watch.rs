//! ssh_watch: the source is ready while the socket is readable / writable,
//! and quiet once someone else drained it.

use crate::support::Suite;
use glib::ffi::{G_IO_IN, G_IO_OUT};
use lookin::core::ssh_watch::SocketWatch;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "ssh_watch",
    display: false,
    cases: &[
        ("readable_until_drained", readable_until_drained),
        ("writable_and_hangup", writable_and_hangup),
        ("change_condition", change_condition),
    ],
    ..Suite::BASE
};

type Count = Arc<AtomicU32>;

/// Run the context without blocking a few times; how many calls
fn spin(ctx: &glib::MainContext, c: &Count) -> u32 {
    c.store(0, Ordering::SeqCst);
    for _ in 0..5 {
        ctx.iteration(false);
    }
    c.load(Ordering::SeqCst)
}

/// Two connected TCP sockets on the loopback
fn pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    (a, listener.accept().unwrap().0)
}

#[cfg(unix)]
fn socket(s: &TcpStream) -> i64 {
    std::os::fd::AsRawFd::as_raw_fd(s).into()
}

#[cfg(windows)]
fn socket(s: &TcpStream) -> i64 {
    std::os::windows::io::AsRawSocket::as_raw_socket(s) as i64
}

/// A watch of s for cond, counting its calls
fn watch(s: &TcpStream, cond: u32, c: &Count, ctx: &glib::MainContext) -> SocketWatch {
    let c = c.clone();
    SocketWatch::new(socket(s), cond, ctx, move || {
        c.fetch_add(1, Ordering::SeqCst);
    })
    .unwrap()
}

fn readable_until_drained() {
    let (mut a, mut b) = pair();
    let (ctx, c) = (glib::MainContext::new(), Count::default());
    let w = watch(&b, G_IO_IN, &c, &ctx);
    assert_eq!(spin(&ctx, &c), 0); // nothing to read
    a.write_all(b"hello").unwrap();
    std::thread::sleep(Duration::from_millis(20));
    assert!(spin(&ctx, &c) > 0); // data waiting
    assert_eq!(b.read(&mut [0u8; 16]).unwrap(), 5); // another reader drains it
    assert_eq!(spin(&ctx, &c), 0); // quiet again: no busy loop
    a.write_all(b"more").unwrap();
    std::thread::sleep(Duration::from_millis(20));
    drop(w);
    assert_eq!(spin(&ctx, &c), 0); // no call once it is dropped
    assert_eq!(Arc::strong_count(&c), 1); // its function freed too
    assert!(SocketWatch::new(-1, G_IO_IN, &ctx, || ()).is_none());
}

fn writable_and_hangup() {
    let (a, b) = pair();
    let (ctx, c) = (glib::MainContext::new(), Count::default());
    let w = watch(&b, G_IO_OUT, &c, &ctx);
    assert!(spin(&ctx, &c) > 0); // an idle socket is writable
    drop(w);

    let w = watch(&b, G_IO_IN, &c, &ctx);
    drop(a); // the peer goes away
    std::thread::sleep(Duration::from_millis(20));
    assert!(spin(&ctx, &c) > 0);
    drop(w);
    assert!(b.local_addr().is_ok()); // never closed by the watch
}

fn change_condition() {
    let (_a, b) = pair();
    let (ctx, c) = (glib::MainContext::new(), Count::default());
    let w = watch(&b, G_IO_IN, &c, &ctx);
    assert_eq!(spin(&ctx, &c), 0); // idle, nothing to read
    w.set_condition(G_IO_IN | G_IO_OUT);
    assert!(spin(&ctx, &c) > 0); // writable now asked
    assert!(w.state() & G_IO_OUT != 0);
    w.set_condition(G_IO_IN);
    assert_eq!(spin(&ctx, &c), 0); // quiet again
}
