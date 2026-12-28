//! Where ssh connects for a machine (core/ssh_target.rs): its host, user,
//! port and key.
#![forbid(unsafe_code)]

use crate::glib;
use std::ffi::{c_int, CStr, CString};

/// What ssh asks or says
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskKind {
    /// A password, passphrase or code
    Secret,
    /// Yes (any answer) or no
    Confirm,
    /// Nothing: a text to show
    Notice,
}

/// The strings are empty when not set
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SshTarget {
    host: CString,
    user: CString,
    port: c_int,
    identity_file: CString,
}

impl SshTarget {
    /// A target of a host; `port` 0 is ssh's own choice (22)
    /// (no host when host or user would be an option of ssh)
    pub fn new(host: &[u8], user: Option<&[u8]>, port: c_int, identity_file: Option<&[u8]>) -> SshTarget {
        let option = host.starts_with(b"-") || user.is_some_and(|u| u.starts_with(b"-"));
        let host = if option { b"" } else { host };
        SshTarget {
            host: glib::cstring(host),
            user: glib::cstring(user.unwrap_or_default()),
            port,
            identity_file: glib::cstring(identity_file.unwrap_or_default()),
        }
    }

    pub fn host(&self) -> &[u8] {
        self.host.as_bytes()
    }

    pub fn user(&self) -> &[u8] {
        self.user.as_bytes()
    }

    pub fn port(&self) -> c_int {
        self.port
    }

    /// The user, None when not set
    pub fn user_c(&self) -> Option<&CStr> {
        Some(&*self.user).filter(|u| !u.is_empty())
    }

    /// The key's file, None when not set
    pub fn identity_file(&self) -> Option<&CStr> {
        Some(&*self.identity_file).filter(|i| !i.is_empty())
    }

    /// The port ssh connects to
    pub fn real_port(&self) -> c_int {
        if self.port > 0 {
            self.port
        } else {
            22
        }
    }

    /// "user@host", or "host"
    pub fn destination(&self) -> Vec<u8> {
        if self.host.is_empty() {
            Vec::new()
        } else if self.user.is_empty() {
            self.host().to_vec()
        } else {
            [self.user(), b"@", self.host()].concat()
        }
    }
}
