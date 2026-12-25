//! ssh_watch: the source is ready while the socket is readable / writable,
//! and quiet once someone else drained it.

use crate::support::Suite;
use gio::ffi::{
    g_inet_address_new_loopback, g_inet_socket_address_new, g_socket_accept, g_socket_bind, g_socket_close,
    g_socket_connect, g_socket_get_fd, g_socket_get_local_address, g_socket_listen, g_socket_new, g_socket_receive,
    g_socket_send, GSocket, G_SOCKET_FAMILY_IPV4, G_SOCKET_PROTOCOL_TCP, G_SOCKET_TYPE_STREAM,
};
use glib::ffi::{
    g_main_context_iteration, g_main_context_new, g_main_context_unref, g_source_attach, g_source_destroy,
    g_source_set_callback, g_source_unref, gboolean, gpointer, GError, GMainContext, GSource, G_IO_IN, G_IO_OUT,
};
use glib::gobject_ffi::g_object_unref;
use lookin::core::ssh_watch::{ssh_watch_new, ssh_watch_set_condition, ssh_watch_state};
use std::cell::Cell;
use std::ffi::c_int;
use std::ptr::null_mut;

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

/// A Cell: the callback counts through a pointer while the case holds the
/// Count
struct Count {
    calls: Cell<c_int>,
}

unsafe extern "C" fn on_ready(data: gpointer) -> gboolean {
    // SAFETY: the case's Count
    unsafe { (*(data as *const Count)).calls.set((*(data as *const Count)).calls.get() + 1) };
    glib::ffi::GTRUE // G_SOURCE_CONTINUE
}

/// Run the context without blocking a few times; how many dispatches
fn spin(ctx: *mut GMainContext, c: &Count) -> c_int {
    c.calls.set(0);
    for _ in 0..5 {
        // SAFETY: the case's context
        unsafe { g_main_context_iteration(ctx, glib::ffi::GFALSE) };
    }
    c.calls.get()
}

/// Two connected TCP sockets on the loopback
fn pair() -> (*mut GSocket, *mut GSocket) {
    // SAFETY: GIO calls on objects of ours, unreferenced at the end
    unsafe {
        let mut error: *mut GError = null_mut();
        let listener = g_socket_new(G_SOCKET_FAMILY_IPV4, G_SOCKET_TYPE_STREAM, G_SOCKET_PROTOCOL_TCP, &mut error);
        assert!(error.is_null());
        let lo = g_inet_address_new_loopback(G_SOCKET_FAMILY_IPV4);
        let any = g_inet_socket_address_new(lo, 0);
        assert!(g_socket_bind(listener, any, glib::ffi::GTRUE, &mut error) != 0);
        assert!(g_socket_listen(listener, &mut error) != 0);
        let bound = g_socket_get_local_address(listener, &mut error);
        let a = g_socket_new(G_SOCKET_FAMILY_IPV4, G_SOCKET_TYPE_STREAM, G_SOCKET_PROTOCOL_TCP, &mut error);
        assert!(g_socket_connect(a, bound, null_mut(), &mut error) != 0);
        let b = g_socket_accept(listener, null_mut(), &mut error);
        assert!(error.is_null());
        g_object_unref(bound.cast());
        g_object_unref(any.cast());
        g_object_unref(lo.cast());
        g_object_unref(listener.cast());
        (a, b)
    }
}

/// A watch of b's socket for cond, calling on_ready with c, on ctx
fn watch(b: *mut GSocket, cond: u32, c: &Count, ctx: *mut GMainContext) -> *mut GSource {
    // SAFETY: a live socket; c outlives the source (destroyed in the case)
    unsafe {
        let src = ssh_watch_new(g_socket_get_fd(b) as i64, cond);
        assert!(!src.is_null());
        g_source_set_callback(src, Some(on_ready), (c as *const Count as *mut Count).cast(), None);
        g_source_attach(src, ctx);
        src
    }
}

fn readable_until_drained() {
    let (a, b) = pair();
    // SAFETY: objects of ours, freed at the end
    unsafe {
        let ctx = g_main_context_new();
        let c = Count { calls: Cell::new(0) };
        let src = watch(b, G_IO_IN, &c, ctx);

        assert_eq!(spin(ctx, &c), 0); // nothing to read
        assert_eq!(g_socket_send(a, c"hello".as_ptr().cast(), 5, null_mut(), null_mut()), 5);
        gtk4::glib::usleep(20000);
        assert!(spin(ctx, &c) > 0); // data waiting
        let mut buf = [0 as std::ffi::c_char; 16];
        assert_eq!(g_socket_receive(b, buf.as_mut_ptr().cast(), buf.len(), null_mut(), null_mut()), 5); // another reader drains it
        assert_eq!(spin(ctx, &c), 0); // quiet again: no busy loop

        g_source_destroy(src);
        g_source_unref(src);
        g_main_context_unref(ctx);
        g_object_unref(a.cast());
        g_object_unref(b.cast());
    }
}

fn writable_and_hangup() {
    let (a, b) = pair();
    // SAFETY: objects of ours, freed at the end
    unsafe {
        let ctx = g_main_context_new();
        let c = Count { calls: Cell::new(0) };
        let src = watch(b, G_IO_OUT, &c, ctx);
        assert!(spin(ctx, &c) > 0); // an idle socket is writable
        g_source_destroy(src);
        g_source_unref(src);

        let src = watch(b, G_IO_IN, &c, ctx);
        g_socket_close(a, null_mut()); // the peer goes away
        gtk4::glib::usleep(20000);
        assert!(spin(ctx, &c) > 0);
        g_source_destroy(src);
        g_source_unref(src);

        assert!(g_socket_get_fd(b) >= 0); // never closed by the watch
        g_main_context_unref(ctx);
        g_object_unref(a.cast());
        g_object_unref(b.cast());
    }
}

fn change_condition() {
    let (a, b) = pair();
    // SAFETY: objects of ours, freed at the end
    unsafe {
        let ctx = g_main_context_new();
        let c = Count { calls: Cell::new(0) };
        let src = watch(b, G_IO_IN, &c, ctx);
        assert_eq!(spin(ctx, &c), 0); // idle, nothing to read
        ssh_watch_set_condition(src, G_IO_IN | G_IO_OUT);
        assert!(spin(ctx, &c) > 0); // writable now asked
        assert!(ssh_watch_state(src) & G_IO_OUT != 0);
        ssh_watch_set_condition(src, G_IO_IN);
        assert_eq!(spin(ctx, &c), 0); // quiet again
        g_source_destroy(src);
        g_source_unref(src);
        g_main_context_unref(ctx);
        g_object_unref(a.cast());
        g_object_unref(b.cast());
    }
}
