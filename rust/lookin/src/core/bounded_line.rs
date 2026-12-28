//! A line of a connection whose other end is not known yet
//! (core/bounded_line.rs): read without keeping more than a limit.

#![forbid(unsafe_code)]

use gtk4::gio::{self, prelude::*};
use gtk4::glib;

/// The next line of input (without its end, None at the end of the stream);
/// an error once it is longer than max. Every call on input gives the same max
pub fn read_line_bounded(
    input: &gio::DataInputStream,
    max: usize,
    cancel: Option<&gio::Cancellable>,
    done: impl FnOnce(Result<Option<Vec<u8>>, glib::Error>) + 'static,
) {
    if input.buffer_size() < max {
        input.set_buffer_size(max);
    }
    let kept = input.peek_buffer();
    if kept.contains(&b'\n') {
        done(line_kept(input, cancel));
        return;
    }
    if kept.len() >= max {
        done(Err(glib::Error::new(gio::IOErrorEnum::MessageTooLarge, "line too long")));
        return;
    }
    let (input2, cancel2) = (input.clone(), cancel.cloned());
    input.fill_async(-1, glib::Priority::DEFAULT, cancel, move |res| match res {
        Err(e) => done(Err(e)),
        Ok(0) => done(line_kept(&input2, cancel2.as_ref())), // the end: what is left
        Ok(_) => read_line_bounded(&input2, max, cancel2.as_ref(), done),
    });
}

/// The line in the buffer: nothing to wait for
fn line_kept(input: &gio::DataInputStream, cancel: Option<&gio::Cancellable>) -> Result<Option<Vec<u8>>, glib::Error> {
    input.read_line(cancel).map(|line| line.map(|l| l.to_vec()))
}
