//! The text of the byte strings the safe parsers return, for assertions:
//! `utf8(&info.name) == Some("...")`.

use std::ffi::{CStr, CString};

/// A byte string, or none
pub trait AsUtf8 {
    fn as_utf8(&self) -> Option<&str>;
}

impl AsUtf8 for [u8] {
    fn as_utf8(&self) -> Option<&str> {
        Some(std::str::from_utf8(self).expect("UTF-8"))
    }
}

impl AsUtf8 for Vec<u8> {
    fn as_utf8(&self) -> Option<&str> {
        self[..].as_utf8()
    }
}

impl AsUtf8 for CStr {
    fn as_utf8(&self) -> Option<&str> {
        self.to_bytes().as_utf8()
    }
}

impl AsUtf8 for CString {
    fn as_utf8(&self) -> Option<&str> {
        self.as_bytes().as_utf8()
    }
}

impl AsUtf8 for str {
    fn as_utf8(&self) -> Option<&str> {
        Some(self)
    }
}

impl AsUtf8 for String {
    fn as_utf8(&self) -> Option<&str> {
        Some(self)
    }
}

impl<T: AsUtf8 + ?Sized> AsUtf8 for &T {
    fn as_utf8(&self) -> Option<&str> {
        (**self).as_utf8()
    }
}

impl<T: AsUtf8> AsUtf8 for Option<T> {
    fn as_utf8(&self) -> Option<&str> {
        self.as_ref().and_then(T::as_utf8)
    }
}

/// The text of v (it must be UTF-8), None for None
pub fn utf8<T: AsUtf8 + ?Sized>(v: &T) -> Option<&str> {
    v.as_utf8()
}
