//! The DAP structures as C sees them (debug/dap_protocol.rs): the Rust
//! structs keep their fields to their crate, the suites read them through
//! these mirrors of the same repr(C) layouts.

use std::ffi::{c_char, c_int, c_void};

/// DapMessage (dap_protocol.rs)
#[repr(C)]
pub struct Message {
    pub text: *mut c_char,
    pub root: *mut c_void,
    pub kind: c_int,
    pub seq: i64,
    pub request_seq: i64,
    pub success: c_int,
    pub command: *mut c_char,
    pub event: *mut c_char,
    pub message: *mut c_char,
    pub body: *const c_void,
    pub arguments: *const c_void,
}

/// DapCapabilities (dap_protocol.rs)
#[repr(C)]
#[derive(Default)]
pub struct Capabilities {
    pub configuration_done: c_int,
    pub conditional_breakpoints: c_int,
    pub terminate: c_int,
    pub evaluate_for_hovers: c_int,
}

/// DapThread (dap_protocol.rs)
#[repr(C)]
pub struct Thread {
    pub id: i64,
    pub name: *mut c_char,
}

/// DapFrame (dap_protocol.rs)
#[repr(C)]
pub struct Frame {
    pub id: i64,
    pub name: *mut c_char,
    pub path: *mut c_char,
    pub line: c_int,
    pub column: c_int,
}

/// DapScope (dap_protocol.rs)
#[repr(C)]
pub struct Scope {
    pub name: *mut c_char,
    pub reference: i64,
    pub expensive: c_int,
}

/// DapVariable (dap_protocol.rs)
#[repr(C)]
pub struct Variable {
    pub name: *mut c_char,
    pub value: *mut c_char,
    pub kind: *mut c_char,
    pub reference: i64,
}

/// DapStopped (dap_protocol.rs)
#[repr(C)]
pub struct Stopped {
    pub reason: *mut c_char,
    pub text: *mut c_char,
    pub thread_id: i64,
    pub all_threads: c_int,
}

impl Default for Stopped {
    fn default() -> Self {
        Stopped { reason: std::ptr::null_mut(), text: std::ptr::null_mut(), thread_id: 0, all_threads: 0 }
    }
}

/// The message behind a DapMessage pointer
///
/// # Safety
/// m is a live DapMessage
pub unsafe fn message<'a>(m: *const lookin::debug::dap_protocol::DapMessage) -> &'a Message {
    unsafe { &*(m as *const Message) }
}
