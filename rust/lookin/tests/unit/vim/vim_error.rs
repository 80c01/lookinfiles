//! vim_error (rust/lookin/src/vim/vim_error.rs): the error of a Vim command.

use crate::support::Suite;
use lookin::vim::vim_error::VimError;

pub const SUITE: Suite = Suite { name: "vim_error", display: false, cases: &[("message", message)], ..Suite::BASE };

fn message() {
    let e = VimError::from("E20: Mark not set");
    assert_eq!(e.message(), "E20: Mark not set");
    assert_eq!(e.to_string(), e.message());
    assert_eq!(VimError::from("E1: x".to_string()).message(), "E1: x");
    assert_eq!(VimError::from(b"E486: \xff".to_vec()).message(), "E486: \u{fffd}");
    assert_eq!(VimError::default().message(), "");
}
