//! Why a content cannot be read: the error of the readers of formats

use crate::glib;
use std::fmt;

/// A message for the user, already translated. Empty: the content is not of
/// the format, and there is nothing to say about it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParseError(String);

impl ParseError {
    pub fn message(&self) -> &str {
        &self.0
    }
}

impl From<String> for ParseError {
    fn from(message: String) -> Self {
        Self(message)
    }
}

/// A message holding text of the content: it may not be UTF-8, and ends at
/// a NUL
impl From<Vec<u8>> for ParseError {
    fn from(message: Vec<u8>) -> Self {
        Self(glib::lossy(glib::until_nul(&message)))
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ParseError {}

impl From<ParseError> for gtk4::glib::Error {
    fn from(e: ParseError) -> Self {
        glib::io_error(gtk4::gio::IOErrorEnum::InvalidData, e.0.as_bytes())
    }
}
