//! bounded_line: lines in one piece or several, the last one without its
//! end, a line longer than the limit

use crate::support::{wait_for, Suite};
use gtk4::gio::{self, prelude::*};
use gtk4::glib;
use lookin::core::bounded_line::read_line_bounded;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

pub const SUITE: Suite =
    Suite { name: "bounded_line", display: false, cases: &[("lines", lines), ("long", long)], ..Suite::BASE };

type Line = Result<Option<Vec<u8>>, glib::Error>;

fn stream(parts: &[&[u8]]) -> gio::DataInputStream {
    let memory = gio::MemoryInputStream::new();
    parts.iter().for_each(|p| memory.add_bytes(&glib::Bytes::from(*p)));
    gio::DataInputStream::new(&memory)
}

fn next(input: &gio::DataInputStream) -> Line {
    let got: Rc<RefCell<Option<Line>>> = Rc::default();
    let to = got.clone();
    read_line_bounded(input, 8192, None, move |line| *to.borrow_mut() = Some(line));
    wait_for(Duration::from_secs(10), || got.borrow().is_some());
    got.take().expect("an answer")
}

fn lines() {
    let input = stream(&[b"on", b"e\n\ntw", b"o\nend"]);
    for want in [&b"one"[..], b"", b"two", b"end"] {
        assert_eq!(next(&input).unwrap().as_deref(), Some(want));
    }
    assert!(next(&input).unwrap().is_none());
}

fn long() {
    assert!(next(&stream(&[&[b'a'; 9000], b"\n"])).is_err());
    assert_eq!(next(&stream(&[&[b'a'; 8000], b"\n"])).unwrap().map(|l| l.len()), Some(8000));
}
