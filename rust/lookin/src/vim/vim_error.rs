//! Why a Vim command failed

use std::fmt;

/// The message as Vim gives it ("E20: Mark not set"). Empty: only a beep.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VimError(String);

impl VimError {
    pub fn message(&self) -> &str {
        &self.0
    }
}

impl From<&str> for VimError {
    fn from(message: &str) -> Self {
        Self(message.to_owned())
    }
}

impl From<String> for VimError {
    fn from(message: String) -> Self {
        Self(message)
    }
}

/// A message holding text typed or a file name, which may not be UTF-8
impl From<Vec<u8>> for VimError {
    fn from(message: Vec<u8>) -> Self {
        Self(String::from_utf8_lossy(&message).into_owned())
    }
}

impl fmt::Display for VimError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for VimError {}
